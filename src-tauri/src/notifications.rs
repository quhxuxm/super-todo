//! Minute-precise due/risk reminders backed by `tauri-plugin-notification`.
//!
//! macOS and mobile schedule with the operating system. Other desktop
//! platforms use application timers followed by an immediate notification.

#[cfg(all(desktop, not(target_os = "macos")))]
use std::collections::HashMap;
use std::collections::HashSet;
use std::sync::atomic::{AtomicI32, Ordering};
#[cfg(not(target_os = "macos"))]
use std::sync::Mutex;
#[cfg(all(desktop, not(target_os = "macos")))]
use std::time::Duration as StdDuration;

use super_todo_core::AppSnapshot;
use tauri::AppHandle;
#[cfg(not(target_os = "macos"))]
use tauri::{Manager, Wry};
#[cfg(not(target_os = "macos"))]
use tauri_plugin_notification::Notification;

#[cfg(target_os = "macos")]
mod macos;

#[cfg(target_os = "macos")]
pub fn setup_macos() {
    macos::setup();
}

#[cfg(target_os = "android")]
pub const REMINDER_CHANNEL_ID: &str = "super-todo-reminders";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReminderKind {
    Due,
    Risk,
}

impl ReminderKind {
    fn bit(self) -> i64 {
        match self {
            Self::Due => 0,
            Self::Risk => 1,
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Due => super_todo_core::t("notification.kind.due"),
            Self::Risk => super_todo_core::t("notification.kind.risk"),
        }
    }
}

/// One reminder, keyed by a stable id derived from the todo id and its kind.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NotificationPlan {
    pub id: i32,
    pub title: String,
    pub body: String,
    pub at: time::OffsetDateTime,
}

/// Stable across restarts and re-schedules: `todo_id * 2 (+1 for risk)`.
/// Masking to a positive `i32` keeps Android notification ids well-formed.
pub fn reminder_id(todo_id: i64, kind: ReminderKind) -> i32 {
    let raw = todo_id.saturating_mul(2).saturating_add(kind.bit());
    (raw as i32) & 0x7fff_ffff
}

/// Parses a canonical `YYYY-MM-DDTHH:MM` (or legacy space-separated) local
/// value into an absolute instant in the user's current timezone.
pub fn parse_local_datetime(value: &str) -> Option<time::OffsetDateTime> {
    use time::macros::format_description;

    const FORMAT: &[time::format_description::FormatItem<'static>] =
        format_description!("[year]-[month]-[day]T[hour]:[minute]");
    let mut text = value.trim().to_string();
    if text.as_bytes().get(10) == Some(&b' ') {
        text.replace_range(10..11, "T");
    }
    let primitive = time::PrimitiveDateTime::parse(&text, FORMAT).ok()?;
    let offset = time::UtcOffset::local_offset_at(primitive.assume_utc()).ok()?;
    Some(primitive.assume_offset(offset))
}

/// Computes the reminders to schedule: one per kind for every unfinished todo
/// whose date/time is still in the future. Past dates are deliberately skipped
/// so upgrading old data never fires a burst of retroactive notifications.
pub fn compute_plans(snapshot: &AppSnapshot, now: time::OffsetDateTime) -> Vec<NotificationPlan> {
    let mut seen = HashSet::new();
    let mut plans = Vec::new();
    for todo in &snapshot.todos {
        if todo.completed {
            continue;
        }
        for (kind, value) in [
            (ReminderKind::Due, todo.due_date.as_deref()),
            (ReminderKind::Risk, todo.risk_date.as_deref()),
        ] {
            let Some(value) = value else { continue };
            let Some(at) = parse_local_datetime(value) else {
                continue;
            };
            if at <= now {
                continue;
            }
            let id = reminder_id(todo.id, kind);
            if !seen.insert(id) {
                continue;
            }
            plans.push(NotificationPlan {
                id,
                title: super_todo_core::t_args("notification.title", &[kind.label()]),
                body: super_todo_core::t_args(
                    "notification.body",
                    &[todo.title.as_str(), kind.label()],
                ),
                at,
            });
        }
    }
    plans.sort_by_key(|plan| (plan.at, plan.id));
    plans
}

/// Immediate notification shown when a flow's AI execution finishes.
/// `body` carries the execution result (or the failure reason).
static RESULT_NOTIFICATION_ID: AtomicI32 = AtomicI32::new(0x4000_0000);

fn next_result_notification_id() -> i32 {
    RESULT_NOTIFICATION_ID.fetch_add(1, Ordering::Relaxed) & 0x7fff_ffff
}

/// Collapses an AI result into a single notification-friendly line.
pub fn result_excerpt(text: &str, max_chars: usize) -> String {
    let collapsed: String = text
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    let mut chars = collapsed.chars();
    let excerpt: String = chars.by_ref().take(max_chars).collect();
    if chars.next().is_some() {
        format!("{excerpt}…")
    } else {
        excerpt
    }
}

pub fn notify_flow_result(app: &AppHandle, title: String, body: String) {
    let body = result_excerpt(&body, 500);
    if body.is_empty() {
        return;
    }
    let id = next_result_notification_id();
    #[cfg(target_os = "macos")]
    macos::present(&format!("super-todo-ai-result-{id}"), &title, &body);
    #[cfg(not(target_os = "macos"))]
    {
        let Some(notification) = app.try_state::<Notification<Wry>>() else {
            return;
        };
        #[cfg_attr(not(target_os = "android"), allow(unused_mut))]
        let mut builder = notification
            .builder()
            .id(id)
            .title(title)
            .body(body)
            .sound("default");
        #[cfg(target_os = "android")]
        {
            builder = builder.channel_id(REMINDER_CHANNEL_ID);
        }
        if let Err(error) = builder.show() {
            eprintln!("[super-todo] could not show AI result notification: {error}");
        }
    }
    #[cfg(target_os = "macos")]
    let _ = app;
}

/// Tracks the notifications (and desktop timer tasks) currently scheduled so
/// every re-schedule can cancel the old set before installing the new one.
#[derive(Default)]
pub struct NotificationScheduler {
    #[cfg(target_os = "macos")]
    macos: macos::Scheduler,
    #[cfg(not(target_os = "macos"))]
    scheduled: Mutex<Option<HashSet<i32>>>,
    #[cfg(all(desktop, not(target_os = "macos")))]
    tasks: Mutex<HashMap<i32, tauri::async_runtime::JoinHandle<()>>>,
}

impl NotificationScheduler {
    #[cfg(target_os = "macos")]
    pub fn reschedule(&self, _app: &AppHandle, snapshot: &AppSnapshot) {
        self.macos
            .reschedule(compute_plans(snapshot, time::OffsetDateTime::now_utc()));
    }

    #[cfg(not(target_os = "macos"))]
    /// Recomputes and installs the full reminder set from a fresh snapshot.
    /// Missing plugin/state (e.g. in mock IPC tests) is a safe no-op.
    pub fn reschedule(&self, app: &AppHandle, snapshot: &AppSnapshot) {
        #[cfg(mobile)]
        let Some(notification) = app.try_state::<Notification<Wry>>() else {
            return;
        };

        let Ok(mut scheduled) = self.scheduled.lock() else {
            return;
        };
        if let Some(ids) = scheduled.as_ref() {
            let previous: Vec<i32> = ids.iter().copied().collect();
            if !previous.is_empty() {
                #[cfg(all(desktop, not(target_os = "macos")))]
                if let Ok(mut tasks) = self.tasks.lock() {
                    for id in &previous {
                        if let Some(handle) = tasks.remove(id) {
                            handle.abort();
                        }
                    }
                }
                #[cfg(mobile)]
                if let Err(error) = notification.cancel(previous) {
                    eprintln!("取消旧提醒失败：{error}");
                    return;
                }
            }
        } else {
            // The OS may still have alarms scheduled by the previous process.
            #[cfg(mobile)]
            if let Ok(pending) = notification.pending() {
                let ids: Vec<_> = pending.iter().map(|reminder| reminder.id()).collect();
                if !ids.is_empty() {
                    if let Err(error) = notification.cancel(ids) {
                        eprintln!("清理旧提醒失败：{error}");
                    }
                }
            }
        }

        let now =
            time::OffsetDateTime::now_local().unwrap_or_else(|_| time::OffsetDateTime::now_utc());
        let plans = compute_plans(snapshot, now);
        let mut current = HashSet::new();

        for plan in plans {
            #[cfg(all(desktop, not(target_os = "macos")))]
            self.schedule_desktop(app, &plan);
            #[cfg(mobile)]
            self.schedule_mobile(&notification, &plan);
            current.insert(plan.id);
        }

        *scheduled = Some(current);
    }

    #[cfg(all(desktop, not(target_os = "macos")))]
    fn schedule_desktop(&self, app: &AppHandle, plan: &NotificationPlan) {
        let now =
            time::OffsetDateTime::now_local().unwrap_or_else(|_| time::OffsetDateTime::now_utc());
        let delay = (plan.at - now).whole_milliseconds().max(0) as u64;
        let app = app.clone();
        let id = plan.id;
        let title = plan.title.clone();
        let body = plan.body.clone();
        let handle = tauri::async_runtime::spawn(async move {
            tokio::time::sleep(StdDuration::from_millis(delay)).await;
            let Some(notification) = app.try_state::<Notification<Wry>>() else {
                return;
            };
            let _ = notification
                .builder()
                .id(id)
                .title(title)
                .body(body)
                .sound("default")
                .show();
        });
        if let Ok(mut tasks) = self.tasks.lock() {
            tasks.insert(plan.id, handle);
        }
    }

    #[cfg(mobile)]
    fn schedule_mobile(&self, notification: &Notification<Wry>, plan: &NotificationPlan) {
        #[cfg_attr(not(target_os = "android"), allow(unused_mut))]
        let mut builder = notification
            .builder()
            .id(plan.id)
            .title(plan.title.clone())
            .body(plan.body.clone())
            .schedule(tauri_plugin_notification::Schedule::At {
                date: plan.at.to_offset(time::UtcOffset::UTC),
                repeating: false,
                allow_while_idle: true,
            });
        #[cfg(target_os = "android")]
        {
            builder = builder.channel_id(REMINDER_CHANNEL_ID);
        }
        if let Err(error) = builder.show() {
            eprintln!("安排提醒失败（{}）：{error}", plan.title);
        }
    }
}

/// Android 8+ requires a channel; `High` gives a sound and a heads-up popup
/// while using the system default notification sound (no custom res/raw asset).
#[cfg(target_os = "android")]
pub fn setup_android_channel(app: &AppHandle) {
    use tauri_plugin_notification::{Channel, Importance};

    let Some(notification) = app.try_state::<Notification<Wry>>() else {
        return;
    };
    let channel = Channel::builder(
        REMINDER_CHANNEL_ID,
        super_todo_core::t("notification.channel.name"),
    )
    .description(super_todo_core::t("notification.channel.description"))
    .importance(Importance::High)
    .vibration(true)
    .build();
    let _ = notification.create_channel(channel);
    // Permission prompts resolve asynchronously through the Android activity.
    let app = app.clone();
    tauri::async_runtime::spawn_blocking(move || {
        if let Some(notification) = app.try_state::<Notification<Wry>>() {
            let _ = notification.request_permission();
        }
    });
}

/// iOS local notifications require explicit authorization before the system
/// displays them; prompt once at startup like the Android permission flow.
#[cfg(target_os = "ios")]
pub fn setup_ios_permission(app: &AppHandle) {
    if app.try_state::<Notification<Wry>>().is_none() {
        return;
    }
    let app = app.clone();
    tauri::async_runtime::spawn_blocking(move || {
        if let Some(notification) = app.try_state::<Notification<Wry>>() {
            let _ = notification.request_permission();
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use super_todo_core::{Priority, Todo, TodoList};

    fn todo(id: i64, due: Option<&str>, risk: Option<&str>, completed: bool) -> Todo {
        Todo {
            id,
            title: format!("任务 {id}"),
            notes: String::new(),
            completed,
            priority: Priority::Medium,
            due_date: due.map(str::to_string),
            risk_date: risk.map(str::to_string),
            external: false,
            progress: 0,
            list_id: 1,
            created_at: 0,
            updated_at: 0,
            completed_at: None,
        }
    }

    fn snapshot(todos: Vec<Todo>) -> AppSnapshot {
        AppSnapshot {
            lists: vec![TodoList {
                id: 1,
                name: "默认项目".to_string(),
                notes: String::new(),
                color: "#E8663D".to_string(),
                position: 0,
                created_at: 0,
            }],
            todos,
            dependencies: Vec::new(),
            arrow_direction: Default::default(),
            graph_state: String::new(),
            ..Default::default()
        }
    }

    #[test]
    fn ids_are_stable_and_separate_due_from_risk() {
        assert_eq!(
            reminder_id(7, ReminderKind::Due),
            reminder_id(7, ReminderKind::Due)
        );
        assert_ne!(
            reminder_id(7, ReminderKind::Due),
            reminder_id(7, ReminderKind::Risk)
        );
        assert_ne!(
            reminder_id(7, ReminderKind::Due),
            reminder_id(8, ReminderKind::Due)
        );
        assert!(reminder_id(i64::MAX, ReminderKind::Risk) >= 0);
    }

    #[test]
    fn plans_skip_completed_past_and_duplicate_entries() {
        // Use the same local timezone as the parsed values so the assertion
        // is independent of the machine's offset.
        let now = parse_local_datetime("2026-12-15T12:00").expect("local now");
        let data = snapshot(vec![
            todo(1, Some("2026-12-16T09:30"), Some("2026-12-15T18:00"), false),
            // Completed and past-dated tasks must never be scheduled.
            todo(2, Some("2026-12-20T09:00"), Some("2026-12-20T09:00"), true),
            todo(3, Some("2026-12-01T09:00"), Some("2026-12-01T08:00"), false),
            // Duplicate todo id (defensive read) must not create duplicate ids.
            todo(1, Some("2026-12-17T10:00"), None, false),
        ]);
        let plans = compute_plans(&data, now);
        let ids: Vec<i32> = plans.iter().map(|plan| plan.id).collect();
        // Risk (18:00 on the 15th) sorts before due (09:30 on the 16th).
        assert_eq!(
            ids,
            vec![
                reminder_id(1, ReminderKind::Risk),
                reminder_id(1, ReminderKind::Due)
            ]
        );
        assert!(plans.windows(2).all(|pair| pair[0].at <= pair[1].at));
        assert!(plans[0].body.contains("任务 1"));
    }

    #[test]
    fn result_excerpt_collapses_whitespace_and_truncates() {
        assert_eq!(result_excerpt("  第一行\n\n第二行  ", 100), "第一行 第二行");
        let long = "a".repeat(12);
        assert_eq!(result_excerpt(&long, 10), "aaaaaaaaaa…");
        assert_eq!(result_excerpt("  ", 10), "");
    }

    #[test]
    fn parse_local_datetime_accepts_canonical_and_space_separator() {
        let canonical = parse_local_datetime("2026-12-16T09:30").expect("canonical");
        let spaced = parse_local_datetime("2026-12-16 09:30").expect("spaced");
        assert_eq!(canonical, spaced);
        assert_eq!(canonical.hour(), 9);
        assert_eq!(canonical.minute(), 30);
        assert!(parse_local_datetime("2026-12-16").is_none());
    }
}
