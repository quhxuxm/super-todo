use std::cell::Cell;
use std::collections::{HashMap, HashSet};
use std::ptr::NonNull;
use std::sync::{Arc, Mutex};

use block2::{DynBlock, RcBlock};
use objc2::rc::Retained;
use objc2::runtime::{Bool, ProtocolObject};
use objc2::{define_class, AnyThread};
use objc2_foundation::{
    NSArray, NSBundle, NSCalendar, NSCalendarIdentifierGregorian, NSDateComponents, NSError,
    NSObject, NSObjectProtocol, NSString, NSTimeZone,
};
use objc2_user_notifications::{
    UNAuthorizationOptions, UNAuthorizationStatus, UNCalendarNotificationTrigger,
    UNMutableNotificationContent, UNNotification, UNNotificationPresentationOptions,
    UNNotificationRequest, UNNotificationSettings, UNNotificationSound, UNUserNotificationCenter,
    UNUserNotificationCenterDelegate,
};
use time::{OffsetDateTime, UtcOffset};

use super::NotificationPlan;

const REQUEST_PREFIX: &str = "super-todo-reminder-";

define_class!(
    #[unsafe(super(NSObject))]
    #[name = "SuperTodoNotificationDelegate"]
    struct ForegroundDelegate;

    unsafe impl NSObjectProtocol for ForegroundDelegate {}

    unsafe impl UNUserNotificationCenterDelegate for ForegroundDelegate {
        #[unsafe(method(userNotificationCenter:willPresentNotification:withCompletionHandler:))]
        fn present_notification(
            &self,
            _center: &UNUserNotificationCenter,
            _notification: &UNNotification,
            completion: &DynBlock<dyn Fn(UNNotificationPresentationOptions)>,
        ) {
            completion.call((UNNotificationPresentationOptions::Banner
                | UNNotificationPresentationOptions::List
                | UNNotificationPresentationOptions::Sound,));
        }
    }
);

thread_local! {
    // UNUserNotificationCenter holds a weak reference to its delegate.
    static DELEGATE: Cell<Option<Retained<ForegroundDelegate>>> = const { Cell::new(None) };
}

pub(super) fn setup() {
    if NSBundle::mainBundle().bundleIdentifier().is_none() {
        return;
    }
    let delegate: Retained<ForegroundDelegate> =
        unsafe { objc2::msg_send![ForegroundDelegate::alloc(), init] };
    UNUserNotificationCenter::currentNotificationCenter()
        .setDelegate(Some(ProtocolObject::from_ref(&*delegate)));
    DELEGATE.set(Some(delegate));
}

/// Delivers an immediate notification (no calendar trigger) with the flow's
/// execution result. Requests authorization on first use if needed.
pub(super) fn present(identifier: &str, title: &str, body: &str) {
    if NSBundle::mainBundle().bundleIdentifier().is_none() {
        return;
    }
    let identifier = NSString::from_str(identifier);
    let title = NSString::from_str(title);
    let body = NSString::from_str(body);
    let completion = RcBlock::new(move |granted: Bool, error: *mut NSError| {
        log_error(error, "申请 macOS 通知权限失败");
        if granted.as_bool() {
            let content = UNMutableNotificationContent::new();
            content.setTitle(&title);
            content.setBody(&body);
            content.setSound(Some(&UNNotificationSound::defaultSound()));
            let request = UNNotificationRequest::requestWithIdentifier_content_trigger(
                &identifier,
                &content,
                None,
            );
            let done = RcBlock::new(|error: *mut NSError| {
                log_error(error, "发送 macOS 通知失败");
            });
            UNUserNotificationCenter::currentNotificationCenter()
                .addNotificationRequest_withCompletionHandler(&request, Some(&done));
        }
    });
    UNUserNotificationCenter::currentNotificationCenter()
        .requestAuthorizationWithOptions_completionHandler(
        UNAuthorizationOptions::Alert | UNAuthorizationOptions::Sound,
        &completion,
    );
}

#[derive(Default)]
struct ScheduleState {
    desired: Vec<NotificationPlan>,
    submitted: HashMap<i32, NotificationPlan>,
    refreshing: bool,
}

#[derive(Default)]
pub(super) struct Scheduler {
    state: Arc<Mutex<ScheduleState>>,
}

impl Scheduler {
    pub(super) fn reschedule(&self, plans: Vec<NotificationPlan>) {
        // The native API requires a bundle. This also keeps cargo run and Rust
        // tests from attempting to initialize Notification Center unbundled.
        if NSBundle::mainBundle().bundleIdentifier().is_none() {
            return;
        }
        {
            let mut state = self.state.lock().expect("notification schedule lock");
            state.desired = plans;
            if state.refreshing {
                return;
            }
            state.refreshing = true;
        }

        let state = Arc::clone(&self.state);
        let callback = RcBlock::new(move |settings: NonNull<UNNotificationSettings>| {
            // The settings object is borrowed for the duration of this callback.
            let status = unsafe { settings.as_ref() }.authorizationStatus();
            if status == UNAuthorizationStatus::NotDetermined {
                {
                    let mut state = state.lock().expect("notification schedule lock");
                    if state.desired.is_empty() {
                        state.refreshing = false;
                        return;
                    }
                }
                let state = Arc::clone(&state);
                let completion = RcBlock::new(move |granted: Bool, error: *mut NSError| {
                    log_error(error, "申请 macOS 通知权限失败");
                    reconcile_pending(&state, granted.as_bool());
                });
                UNUserNotificationCenter::currentNotificationCenter()
                    .requestAuthorizationWithOptions_completionHandler(
                        UNAuthorizationOptions::Alert | UNAuthorizationOptions::Sound,
                        &completion,
                    );
            } else {
                let authorized = matches!(
                    status,
                    UNAuthorizationStatus::Authorized | UNAuthorizationStatus::Provisional
                );
                reconcile_pending(&state, authorized);
            }
        });
        UNUserNotificationCenter::currentNotificationCenter()
            .getNotificationSettingsWithCompletionHandler(&callback);
    }
}

fn reconcile_pending(state: &Arc<Mutex<ScheduleState>>, authorized: bool) {
    let state = Arc::clone(state);
    let callback = RcBlock::new(move |pending: NonNull<NSArray<UNNotificationRequest>>| {
        // Notification Center retains the array until the callback returns.
        let pending = unsafe { pending.as_ref() };
        let center = UNUserNotificationCenter::currentNotificationCenter();
        let mut state = state.lock().expect("notification schedule lock");
        let now = OffsetDateTime::now_utc();
        let desired: HashSet<_> = state.desired.iter().map(|plan| plan.id).collect();
        let mut pending_ids = HashSet::new();
        let mut stale = Vec::new();

        for request in pending.iter() {
            let identifier = request.identifier();
            let Some(id) = identifier
                .to_string()
                .strip_prefix(REQUEST_PREFIX)
                .and_then(|id| id.parse::<i32>().ok())
            else {
                continue;
            };
            if desired.contains(&id) {
                pending_ids.insert(id);
            } else {
                stale.push(identifier);
            }
        }

        if !stale.is_empty() {
            center.removePendingNotificationRequestsWithIdentifiers(&NSArray::from_retained_slice(
                &stale,
            ));
        }
        if authorized {
            let mut submitted = HashMap::new();
            for plan in state.desired.iter().filter(|plan| plan.at > now) {
                if !pending_ids.contains(&plan.id) || state.submitted.get(&plan.id) != Some(plan) {
                    schedule(&center, plan);
                }
                submitted.insert(plan.id, plan.clone());
            }
            state.submitted = submitted;
        } else {
            state.submitted.clear();
        }
        state.refreshing = false;
    });
    UNUserNotificationCenter::currentNotificationCenter()
        .getPendingNotificationRequestsWithCompletionHandler(&callback);
}

fn schedule(center: &UNUserNotificationCenter, plan: &NotificationPlan) {
    let date = plan.at.to_offset(UtcOffset::UTC);
    let components = NSDateComponents::new();
    let gregorian = NSCalendar::calendarWithIdentifier(unsafe { NSCalendarIdentifierGregorian });
    components.setCalendar(gregorian.as_deref());
    components.setTimeZone(Some(&NSTimeZone::timeZoneForSecondsFromGMT(0)));
    components.setYear(date.year() as isize);
    components.setMonth(u8::from(date.month()).into());
    components.setDay(date.day().into());
    components.setHour(date.hour().into());
    components.setMinute(date.minute().into());
    components.setSecond(date.second().into());
    let trigger = UNCalendarNotificationTrigger::triggerWithDateMatchingComponents_repeats(
        &components,
        false,
    );
    let content = UNMutableNotificationContent::new();
    content.setTitle(&NSString::from_str(&plan.title));
    content.setBody(&NSString::from_str(&plan.body));
    content.setSound(Some(&UNNotificationSound::defaultSound()));

    let identifier = NSString::from_str(&format!("{REQUEST_PREFIX}{}", plan.id));
    let request = UNNotificationRequest::requestWithIdentifier_content_trigger(
        &identifier,
        &content,
        Some(&trigger),
    );
    let completion = RcBlock::new(|error: *mut NSError| log_error(error, "安排 macOS 通知失败"));
    center.addNotificationRequest_withCompletionHandler(&request, Some(&completion));
}

fn log_error(error: *mut NSError, context: &str) {
    // NSError is either null or valid for the duration of the completion.
    if let Some(error) = unsafe { error.as_ref() } {
        eprintln!("{context}：{}", error.localizedDescription());
    }
}
