use dioxus::prelude::*;
use super_todo_core::{
    date_part, is_valid_datetime, next_ai_repeat_slot, time_part, AiRepeatSchedule, AiRunSource,
    AiRunStatus, AiTrigger, SaveTaskAiActionsInput, TaskAiAction, TaskAiRun, Todo,
    AI_REPEAT_INTERVAL_MAX_MINUTES, AI_REPEAT_INTERVAL_MIN_MINUTES,
};

use crate::components::date_field::DateField;
use crate::components::icons::Icon;
use crate::date;
use crate::i18n::{t, t_args};

/// Finds the configured action for a task and trigger moment.
pub fn find_ai_action<'a>(
    actions: &'a [TaskAiAction],
    todo_id: i64,
    trigger: AiTrigger,
) -> Option<&'a TaskAiAction> {
    actions
        .iter()
        .find(|action| action.todo_id == todo_id && action.trigger == trigger)
}

/// Returns all runs of a task/trigger, newest first.
pub fn runs_for<'a>(
    runs: &'a [TaskAiRun],
    todo_id: i64,
    trigger: AiTrigger,
) -> Vec<&'a TaskAiRun> {
    let mut matched: Vec<&TaskAiRun> = runs
        .iter()
        .filter(|run| run.todo_id == todo_id && run.trigger == trigger)
        .collect();
    matched.sort_by_key(|run| std::cmp::Reverse((run.created_at, run.id)));
    matched
}

pub fn latest_ai_run<'a>(
    runs: &'a [TaskAiRun],
    todo_id: i64,
    trigger: AiTrigger,
) -> Option<&'a TaskAiRun> {
    runs_for(runs, todo_id, trigger).into_iter().next()
}

/// Most recent run across both trigger moments, used by compact previews.
pub fn latest_run_for_task<'a>(runs: &'a [TaskAiRun], todo_id: i64) -> Option<&'a TaskAiRun> {
    runs.iter()
        .filter(|run| run.todo_id == todo_id)
        .max_by_key(|run| (run.created_at, run.id))
}

pub fn trigger_label(trigger: AiTrigger) -> &'static str {
    t(match trigger {
        AiTrigger::Risk => "ai.trigger.risk",
        AiTrigger::Due => "ai.trigger.due",
        AiTrigger::Repeat => "ai.trigger.repeat",
        AiTrigger::Step => "ai.trigger.step",
    })
}

pub fn trigger_kind_class(trigger: AiTrigger) -> &'static str {
    match trigger {
        AiTrigger::Risk => "risk",
        AiTrigger::Due => "due",
        AiTrigger::Repeat => "repeat",
        AiTrigger::Step => "step",
    }
}

pub fn trigger_icon(trigger: AiTrigger) -> &'static str {
    match trigger {
        AiTrigger::Risk => "alert",
        AiTrigger::Due => "calendar",
        AiTrigger::Repeat => "repeat",
        AiTrigger::Step => "sparkle",
    }
}

fn display_minute(value: &str) -> String {
    value.trim().replace('T', " ")
}

pub fn repeat_window_label(action: Option<&TaskAiAction>) -> String {
    let Some(schedule) = action.and_then(AiRepeatSchedule::from_action) else {
        return t("ai.repeat.tab_time").to_string();
    };
    t_args(
        "ai.repeat.window",
        &[
            display_minute(&schedule.start),
            display_minute(&schedule.end),
            schedule.interval_minutes.to_string(),
        ],
    )
}

pub fn trigger_when_label(
    todo: &Todo,
    action: Option<&TaskAiAction>,
    trigger: AiTrigger,
) -> String {
    match trigger {
        AiTrigger::Risk => trigger_date_label(todo.risk_date.as_deref(), trigger),
        AiTrigger::Due => trigger_date_label(todo.due_date.as_deref(), trigger),
        AiTrigger::Repeat => repeat_window_label(action),
        AiTrigger::Step => t("flow.ai.trigger").to_string(),
    }
}

pub fn trigger_date_label(value: Option<&str>, trigger: AiTrigger) -> String {
    match value.map(str::trim).filter(|value| !value.is_empty()) {
        Some(value) => t_args("ai.time", &[value.replace('T', " ")]),
        None => t(match trigger {
            AiTrigger::Risk => "ai.time.unscheduled_risk",
            AiTrigger::Due => "ai.time.unscheduled_due",
            AiTrigger::Repeat => "ai.repeat.tab_time",
            AiTrigger::Step => "flow.ai.trigger",
        })
        .to_string(),
    }
}

pub fn status_label(status: AiRunStatus) -> &'static str {
    t(match status {
        AiRunStatus::Pending => "ai.status.pending",
        AiRunStatus::Running => "ai.status.running",
        AiRunStatus::Succeeded => "ai.status.succeeded",
        AiRunStatus::Failed => "ai.status.failed",
        AiRunStatus::Cancelled => "ai.status.cancelled",
    })
}

pub fn status_class(status: AiRunStatus) -> &'static str {
    match status {
        AiRunStatus::Succeeded => "ai-done",
        AiRunStatus::Failed => "ai-failed",
        AiRunStatus::Pending | AiRunStatus::Running => "ai-pending",
        AiRunStatus::Cancelled => "ai-off",
    }
}

pub fn source_label(source: AiRunSource) -> &'static str {
    t(match source {
        AiRunSource::Trigger => "ai.source.trigger",
        AiRunSource::Manual => "ai.source.manual",
    })
}

pub fn run_time_label(timestamp_ms: i64) -> String {
    date::format_sync_time(timestamp_ms)
}

pub fn excerpt(text: &str, max_chars: usize) -> String {
    let cleaned = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if cleaned.chars().count() <= max_chars {
        cleaned
    } else {
        let mut short: String = cleaned.chars().take(max_chars).collect();
        short.push('…');
        short
    }
}

pub fn run_meta_label(run: &TaskAiRun) -> String {
    let when = run
        .finished_at
        .or(run.started_at)
        .map(run_time_label)
        .or_else(|| run.scheduled_for.clone().map(|value| value.replace('T', " ")))
        .or_else(|| (run.created_at > 0).then(|| run_time_label(run.created_at)))
        .unwrap_or_default();
    let agent = if run.agent.trim().is_empty() {
        t("ai.agent_unknown").to_string()
    } else {
        run.agent.clone()
    };
    t_args("ai.run_meta", &[when, agent])
}

/// Editable AI action values for a task, kept in the parent so the task dialog
/// can save them together with the rest of the task.
#[derive(Clone, Debug, PartialEq)]
pub struct AiActionsDraft {
    pub risk_enabled: bool,
    pub risk_prompt: String,
    pub due_enabled: bool,
    pub due_prompt: String,
    pub repeat_enabled: bool,
    pub repeat_prompt: String,
    pub repeat_start: String,
    pub repeat_end: String,
    pub repeat_interval_minutes: u32,
}

impl AiActionsDraft {
    pub fn from_actions(
        risk: Option<&TaskAiAction>,
        due: Option<&TaskAiAction>,
        repeat: Option<&TaskAiAction>,
    ) -> Self {
        Self {
            risk_enabled: risk.is_some_and(|action| action.enabled),
            risk_prompt: risk.map(|action| action.prompt.clone()).unwrap_or_default(),
            due_enabled: due.is_some_and(|action| action.enabled),
            due_prompt: due.map(|action| action.prompt.clone()).unwrap_or_default(),
            repeat_enabled: repeat.is_some_and(|action| action.enabled),
            repeat_prompt: repeat
                .map(|action| action.prompt.clone())
                .unwrap_or_default(),
            repeat_start: repeat
                .and_then(|action| action.repeat_start.clone())
                .unwrap_or_default(),
            repeat_end: repeat
                .and_then(|action| action.repeat_end.clone())
                .unwrap_or_default(),
            repeat_interval_minutes: repeat
                .and_then(|action| action.interval_minutes)
                .unwrap_or(30),
        }
    }

    pub fn to_input(&self, todo_id: i64) -> SaveTaskAiActionsInput {
        let repeat_start = clean_schedule_input(&self.repeat_start);
        let repeat_end = clean_schedule_input(&self.repeat_end);
        SaveTaskAiActionsInput {
            todo_id,
            risk: super_todo_core::TaskAiActionInput {
                enabled: self.risk_enabled,
                prompt: self.risk_prompt.clone(),
                ..Default::default()
            },
            due: super_todo_core::TaskAiActionInput {
                enabled: self.due_enabled,
                prompt: self.due_prompt.clone(),
                ..Default::default()
            },
            repeat: super_todo_core::TaskAiActionInput {
                enabled: self.repeat_enabled,
                prompt: self.repeat_prompt.clone(),
                repeat_start: (!repeat_start.is_empty()).then_some(repeat_start),
                repeat_end: (!repeat_end.is_empty()).then_some(repeat_end),
                interval_minutes: Some(self.repeat_interval_minutes),
            },
        }
    }

    pub fn repeat_schedule(&self) -> Option<AiRepeatSchedule> {
        let start = clean_schedule_input(&self.repeat_start);
        let end = clean_schedule_input(&self.repeat_end);
        let interval = self.repeat_interval_minutes;
        if !is_valid_datetime(&start)
            || !is_valid_datetime(&end)
            || end <= start
            || !(AI_REPEAT_INTERVAL_MIN_MINUTES..=AI_REPEAT_INTERVAL_MAX_MINUTES).contains(&interval)
        {
            return None;
        }
        Some(AiRepeatSchedule {
            start,
            end,
            interval_minutes: interval,
        })
    }

    pub fn repeat_due_error(&self, due_date: Option<&str>) -> Option<String> {
        let due = clean_schedule_input(due_date?);
        if !is_valid_datetime(&due) {
            return None;
        }
        let start = clean_schedule_input(&self.repeat_start);
        if is_valid_datetime(&start) && start.as_str() > due.as_str() {
            return Some(t("error.ai.repeat_start_after_due").to_string());
        }
        let end = clean_schedule_input(&self.repeat_end);
        if is_valid_datetime(&end) && end.as_str() > due.as_str() {
            return Some(t("error.ai.repeat_end_after_due").to_string());
        }
        None
    }
}

fn clean_schedule_input(value: &str) -> String {
    let normalized = value.trim().replace(' ', "T");
    normalized.get(..16).unwrap_or(&normalized).to_string()
}

#[component]
pub fn AiActionsModal(
    todo: Todo,
    risk_action: Option<TaskAiAction>,
    due_action: Option<TaskAiAction>,
    repeat_action: Option<TaskAiAction>,
    runs: Vec<TaskAiRun>,
    busy: bool,
    error: Option<String>,
    on_save: EventHandler<SaveTaskAiActionsInput>,
    on_run: EventHandler<AiTrigger>,
    on_close: EventHandler<()>,
) -> Element {
    let task_title = todo.title.clone();
    let saved = AiActionsDraft::from_actions(
        risk_action.as_ref(),
        due_action.as_ref(),
        repeat_action.as_ref(),
    );
    let has_saved =
        risk_action.is_some() || due_action.is_some() || repeat_action.is_some();
    let draft = use_signal({
        let initial = saved.clone();
        move || initial
    });
    let dirty = draft() != saved;

    rsx! {
        div { class: "modal-overlay ai-actions-overlay", role: "presentation",
            div {
                class: "modal-backdrop",
                onclick: move |_| {
                    if !busy {
                        on_close.call(());
                    }
                },
            }
            div {
                class: "modal-card ai-actions-modal",
                role: "dialog",
                aria_modal: "true",
                aria_label: t("ai.title"),
                div { class: "modal-head",
                    div {
                        div { class: "modal-eyebrow", {t("ai.eyebrow")} }
                        h2 { class: "modal-title", {t("ai.title")} }
                    }
                    button {
                        class: "icon-btn modal-close",
                        title: t("ai.close"),
                        aria_label: t("ai.close_aria"),
                        disabled: busy,
                        onclick: move |_| { if !busy { on_close.call(()); } },
                        Icon { name: "close", size: 17 }
                    }
                }

                p { class: "ai-intro", {t("ai.intro")} }

                div { class: "ai-task-context",
                    div { class: "ai-task-context-icon", Icon { name: "sparkle", size: 16 } }
                    div { class: "ai-task-context-copy",
                        div { class: "ai-task-context-title", "{task_title}" }
                        div { class: "ai-task-context-meta",
                            {trigger_date_label(todo.due_date.as_deref(), AiTrigger::Due)}
                            " · "
                            {trigger_date_label(todo.risk_date.as_deref(), AiTrigger::Risk)}
                        }
                    }
                }

                AiActionsPanel {
                    todo_id: todo.id,
                    risk_date: todo.risk_date.clone(),
                    due_date: todo.due_date.clone(),
                    draft,
                    runs,
                    busy,
                    error,
                    show_footer: true,
                    show_cancel: true,
                    dirty,
                    has_saved,
                    on_save,
                    on_run,
                    on_cancel: move |_| on_close.call(()),
                }
            }
        }
    }
}

/// Shared AI action editor: used inside the full AI actions dialog and as a
/// tab in the task editor so both places configure actions the same way.
#[component]
pub fn AiActionsPanel(
    todo_id: i64,
    #[props(default)] risk_date: Option<String>,
    #[props(default)] due_date: Option<String>,
    draft: Signal<AiActionsDraft>,
    runs: Vec<TaskAiRun>,
    busy: bool,
    error: Option<String>,
    #[props(default)] show_footer: bool,
    #[props(default)] show_cancel: bool,
    #[props(default)] dirty: bool,
    #[props(default)] has_saved: bool,
    on_save: EventHandler<SaveTaskAiActionsInput>,
    on_run: EventHandler<AiTrigger>,
    on_cancel: EventHandler<()>,
) -> Element {
    let mut draft = draft;
    let mut risk_history = use_signal(|| false);
    let mut due_history = use_signal(|| false);
    let mut repeat_history = use_signal(|| false);
    let mut active_tab = use_signal(|| 0u8);

    let risk_runs: Vec<TaskAiRun> = runs_for(&runs, todo_id, AiTrigger::Risk)
        .into_iter()
        .cloned()
        .collect();
    let due_runs: Vec<TaskAiRun> = runs_for(&runs, todo_id, AiTrigger::Due)
        .into_iter()
        .cloned()
        .collect();
    let repeat_runs: Vec<TaskAiRun> = runs_for(&runs, todo_id, AiTrigger::Repeat)
        .into_iter()
        .cloned()
        .collect();

    let risk_time = trigger_date_label(risk_date.as_deref(), AiTrigger::Risk);
    let due_time = trigger_date_label(due_date.as_deref(), AiTrigger::Due);
    let current_draft = draft();
    let current_repeat_schedule = current_draft.repeat_schedule();
    let repeat_due_error = current_draft.repeat_due_error(due_date.as_deref());
    let repeat_time = current_repeat_schedule
        .as_ref()
        .map(|schedule| {
            t_args(
                "ai.repeat.window",
                &[
                    display_minute(&schedule.start),
                    display_minute(&schedule.end),
                    schedule.interval_minutes.to_string(),
                ],
            )
        })
        .unwrap_or_else(|| t("ai.repeat.tab_time").to_string());
    let repeat_next_label = match current_repeat_schedule.as_ref() {
        Some(schedule) => {
            let now = date::local_now_minute();
            if now < schedule.start {
                t_args("ai.repeat.not_started", &[display_minute(&schedule.start)])
            } else {
                match next_ai_repeat_slot(schedule, &now) {
                    Some(slot) => t_args("ai.repeat.next", &[display_minute(&slot)]),
                    None => t("ai.repeat.next_none").to_string(),
                }
            }
        }
        None => t("ai.repeat.incomplete").to_string(),
    };

    rsx! {
        div { class: "ai-panel",
            if let Some(message) = error.as_ref() {
                p { class: "update-error", role: "alert", "{message}" }
            }

            div { class: "ai-trigger-tabs", role: "tablist", aria_label: t("ai.title"),
                button {
                    r#type: "button",
                    role: "tab",
                    class: if active_tab() == 0 { "ai-trigger-tab active" } else { "ai-trigger-tab" },
                    aria_selected: if active_tab() == 0 { "true" } else { "false" },
                    onclick: move |_| active_tab.set(0),
                    span { class: "ai-kind-icon risk", Icon { name: "alert", size: 15 } }
                    span { class: "ai-trigger-tab-copy",
                        span { class: "ai-trigger-tab-name", {trigger_label(AiTrigger::Risk)} }
                        span { class: "ai-trigger-tab-time", "{risk_time}" }
                    }
                    span { class: if draft().risk_enabled { "ai-trigger-tab-dot on" } else { "ai-trigger-tab-dot" } }
                }
                button {
                    r#type: "button",
                    role: "tab",
                    class: if active_tab() == 1 { "ai-trigger-tab active" } else { "ai-trigger-tab" },
                    aria_selected: if active_tab() == 1 { "true" } else { "false" },
                    onclick: move |_| active_tab.set(1),
                    span { class: "ai-kind-icon due", Icon { name: "calendar", size: 15 } }
                    span { class: "ai-trigger-tab-copy",
                        span { class: "ai-trigger-tab-name", {trigger_label(AiTrigger::Due)} }
                        span { class: "ai-trigger-tab-time", "{due_time}" }
                    }
                    span { class: if draft().due_enabled { "ai-trigger-tab-dot on" } else { "ai-trigger-tab-dot" } }
                }
                button {
                    r#type: "button",
                    role: "tab",
                    class: if active_tab() == 2 { "ai-trigger-tab active" } else { "ai-trigger-tab" },
                    aria_selected: if active_tab() == 2 { "true" } else { "false" },
                    onclick: move |_| active_tab.set(2),
                    span { class: "ai-kind-icon repeat", Icon { name: "repeat", size: 15 } }
                    span { class: "ai-trigger-tab-copy",
                        span { class: "ai-trigger-tab-name", {trigger_label(AiTrigger::Repeat)} }
                        span { class: "ai-trigger-tab-time", "{repeat_time}" }
                    }
                    span { class: if draft().repeat_enabled { "ai-trigger-tab-dot on" } else { "ai-trigger-tab-dot" } }
                }
            }

            if active_tab() == 0 {
                AiActionCard {
                    trigger: AiTrigger::Risk,
                    time_label: risk_time,
                    enabled: draft().risk_enabled,
                    prompt: draft().risk_prompt,
                    runs: risk_runs,
                    busy: busy,
                    history_open: risk_history(),
                    on_toggle: move |_| {
                        let next = !draft().risk_enabled;
                        draft.write().risk_enabled = next;
                    },
                    on_prompt: move |value: String| draft.write().risk_prompt = value,
                    on_run: move |trigger| on_run.call(trigger),
                    on_toggle_history: move |_| risk_history.toggle(),
                    repeat_start: draft().repeat_start,
                    repeat_end: draft().repeat_end,
                    repeat_interval_minutes: draft().repeat_interval_minutes,
                    repeat_hint: String::new(),
                    on_repeat_start: move |_| {},
                    on_repeat_end: move |_| {},
                    on_repeat_interval: move |_| {},
                    repeat_due_error: None,
                }
            } else if active_tab() == 1 {
                AiActionCard {
                    trigger: AiTrigger::Due,
                    time_label: due_time,
                    enabled: draft().due_enabled,
                    prompt: draft().due_prompt,
                    runs: due_runs,
                    busy: busy,
                    history_open: due_history(),
                    on_toggle: move |_| {
                        let next = !draft().due_enabled;
                        draft.write().due_enabled = next;
                    },
                    on_prompt: move |value: String| draft.write().due_prompt = value,
                    on_run: move |trigger| on_run.call(trigger),
                    on_toggle_history: move |_| due_history.toggle(),
                    repeat_start: draft().repeat_start,
                    repeat_end: draft().repeat_end,
                    repeat_interval_minutes: draft().repeat_interval_minutes,
                    repeat_hint: String::new(),
                    on_repeat_start: move |_| {},
                    on_repeat_end: move |_| {},
                    on_repeat_interval: move |_| {},
                    repeat_due_error: None,
                }
            } else {
                AiActionCard {
                    trigger: AiTrigger::Repeat,
                    time_label: repeat_time,
                    enabled: draft().repeat_enabled,
                    prompt: draft().repeat_prompt,
                    runs: repeat_runs,
                    busy: busy,
                    history_open: repeat_history(),
                    on_toggle: move |_| {
                        let next = !draft().repeat_enabled;
                        draft.write().repeat_enabled = next;
                    },
                    on_prompt: move |value: String| draft.write().repeat_prompt = value,
                    on_run: move |trigger| on_run.call(trigger),
                    on_toggle_history: move |_| repeat_history.toggle(),
                    repeat_start: current_draft.repeat_start.clone(),
                    repeat_end: current_draft.repeat_end.clone(),
                    repeat_interval_minutes: current_draft.repeat_interval_minutes,
                    repeat_hint: if current_repeat_schedule.is_some() {
                        repeat_next_label.clone()
                    } else {
                        t("ai.repeat.incomplete").to_string()
                    },
                    on_repeat_start: move |value: String| {
                        draft.write().repeat_start = value;
                    },
                    on_repeat_end: move |value: String| {
                        draft.write().repeat_end = value;
                    },
                    on_repeat_interval: move |value: u32| {
                        draft.write().repeat_interval_minutes = value;
                    },
                    repeat_due_error: repeat_due_error.clone(),
                }
            }

            if show_footer {
            div { class: "ai-modal-actions",
                div { class: "ai-modal-footnote",
                    {t("ai.config_hint")}
                    br {}
                    {t("ai.delete_hint")}
                }
                div { class: "ai-modal-buttons",
                    if show_cancel {
                        button {
                            r#type: "button",
                            class: "btn-secondary",
                            disabled: busy,
                            onclick: move |_| on_cancel.call(()),
                            {t("ai.cancel")}
                        }
                    }
                    button {
                        r#type: "button",
                        class: "btn-primary",
                        disabled: busy || !dirty || repeat_due_error.is_some(),
                        onclick: move |_| {
                            if busy || !dirty || repeat_due_error.is_some() {
                                return;
                            }
                            on_save.call(draft().to_input(todo_id));
                        },
                        if busy {
                            {t("ai.saving")}
                        } else if !dirty && has_saved {
                            {t("ai.saved")}
                        } else {
                            {t("ai.save")}
                        }
                    }
                }
            }
            }
        }
    }
}

#[component]
fn AiActionCard(
    trigger: AiTrigger,
    time_label: String,
    enabled: bool,
    prompt: String,
    runs: Vec<TaskAiRun>,
    busy: bool,
    history_open: bool,
    on_toggle: EventHandler<()>,
    on_prompt: EventHandler<String>,
    on_run: EventHandler<AiTrigger>,
    on_toggle_history: EventHandler<()>,
    repeat_start: String,
    repeat_end: String,
    repeat_interval_minutes: u32,
    repeat_hint: String,
    on_repeat_start: EventHandler<String>,
    on_repeat_end: EventHandler<String>,
    on_repeat_interval: EventHandler<u32>,
    #[props(default)]
    repeat_due_error: Option<String>,
) -> Element {
    let label = trigger_label(trigger);
    let switch_label = t_args("ai.switch_label", &[label.to_string()]);
    let placeholder = match trigger {
        AiTrigger::Risk => t("ai.prompt.placeholder_risk"),
        AiTrigger::Due => t("ai.prompt.placeholder_due"),
        AiTrigger::Repeat => t("ai.prompt.placeholder_repeat"),
        AiTrigger::Step => t("flow.inspector.ai_prompt"),
    };
    let prompt_hint = if enabled {
        t("ai.prompt.hint_enabled")
    } else {
        t("ai.prompt.hint_disabled")
    };
    let kind_class = trigger_kind_class(trigger);
    let icon_name = trigger_icon(trigger);
    let latest = runs.first().cloned();
    let history_count = runs.len();
    let active = latest
        .as_ref()
        .is_some_and(|run| run.status.is_active());
    let card_class = if enabled {
        "ai-action-card enabled"
    } else {
        "ai-action-card disabled"
    };

    rsx! {
        div { class: "{card_class}",
            div { class: "ai-action-head",
                div { class: "ai-kind-icon {kind_class}", Icon { name: icon_name, size: 17 } }
                div { class: "ai-action-heading",
                    div { class: "ai-action-name", "{label}" }
                    div { class: "ai-action-when", "{time_label}" }
                }
                button {
                    r#type: "button",
                    class: if enabled { "switch on" } else { "switch" },
                    role: "switch",
                    aria_checked: if enabled { "true" } else { "false" },
                    aria_label: "{switch_label}",
                    title: "{switch_label}",
                    disabled: busy,
                    onclick: move |_| on_toggle.call(()),
                }
            }

            if trigger == AiTrigger::Repeat {
                div { class: "ai-repeat-schedule",
                    div { class: "ai-repeat-schedule-head",
                        span {
                    class: "ai-repeat-schedule-title",
                    title: t("ai.repeat.schedule_hint"),
                            Icon { name: "repeat", size: 14 }
                            {t("ai.repeat.schedule")}
                        }
                        span { class: "ai-repeat-next", "{repeat_hint}" }
                    }
                    div { class: "ai-repeat-grid",
                        div { class: "ai-repeat-field",
                            span { class: "ai-repeat-label", {t("ai.repeat.start")} }
                            DateField {
                                id: "ai-repeat-start".to_string(),
                                label: t("ai.repeat.start").to_string(),
                                value: repeat_start.clone(),
                                today: date::today_iso(),
                                compact: false,
                                disabled: busy,
                                on_change: move |value| on_repeat_start.call(value),
                            }
                        }
                        div { class: "ai-repeat-field",
                            span { class: "ai-repeat-label", {t("ai.repeat.end")} }
                            DateField {
                                id: "ai-repeat-end".to_string(),
                                label: t("ai.repeat.end").to_string(),
                                value: repeat_end.clone(),
                                today: date::today_iso(),
                                compact: false,
                                disabled: busy,
                                on_change: move |value| on_repeat_end.call(value),
                            }
                        }
                    }
                    div { class: "ai-repeat-interval",
                        span { class: "ai-repeat-label", {t("ai.repeat.interval")} }
                        div { class: "ai-repeat-presets",
                            for minutes in [15u32, 30, 60, 120] {
                                button {
                                    key: "ai-repeat-preset-{minutes}",
                                    r#type: "button",
                                    class: if repeat_interval_minutes == minutes { "ai-repeat-preset active" } else { "ai-repeat-preset" },
                                    disabled: busy,
                                    onclick: move |_| on_repeat_interval.call(minutes),
                                    {t_args("ai.repeat.minutes", &[minutes.to_string()])}
                                }
                            }
                            label { class: if [15u32, 30, 60, 120].contains(&repeat_interval_minutes) { "ai-repeat-custom" } else { "ai-repeat-custom active" },
                                span { {t("ai.repeat.custom")} }
                                input {
                                    class: "ai-repeat-number",
                                    r#type: "number",
                                    min: "{AI_REPEAT_INTERVAL_MIN_MINUTES}",
                                    max: "{AI_REPEAT_INTERVAL_MAX_MINUTES}",
                                    step: "1",
                                    value: "{repeat_interval_minutes}",
                                    disabled: busy,
                                    oninput: move |event| {
                                        if let Ok(value) = event.value().trim().parse::<u32>() {
                                            if (AI_REPEAT_INTERVAL_MIN_MINUTES..=AI_REPEAT_INTERVAL_MAX_MINUTES).contains(&value) {
                                                on_repeat_interval.call(value);
                                            }
                                        }
                                    },
                                }
                                span { {t("ai.repeat.custom_unit")} }
                            }
                        }
                    }
                    if !enabled {
                        p { class: "ai-repeat-hint", {t("ai.repeat.disabled_hint")} }
                    }
                    if let Some(message) = repeat_due_error.as_ref() {
                        p { class: "ai-repeat-hint ai-repeat-due-error", role: "alert", "{message}" }
                    }
                }
            }

            div { class: "ai-prompt-head",
                span { class: "ai-prompt-label", {t("ai.prompt.label")} }
                span { class: "ai-prompt-hint", "{prompt_hint}" }
            }
            textarea {
                class: "ai-prompt-input",
                rows: "3",
                maxlength: "4000",
                spellcheck: "false",
                placeholder: "{placeholder}",
                value: "{prompt}",
                disabled: busy,
                oninput: move |event| on_prompt.call(event.value()),
            }
            div { class: "ai-prompt-tags",
                span { class: "ai-tag", {t("ai.prompt.tag_markdown")} }
                span { class: "ai-tag", {t("ai.prompt.tag_context")} }
            }

            if let Some(run) = latest.as_ref() {
                div { class: "ai-result-box {status_class(run.status)}",
                    div { class: "ai-result-head",
                        span { class: "ai-result-status {status_class(run.status)}",
                            if run.status == AiRunStatus::Succeeded {
                                Icon { name: "check", size: 12 }
                            } else if run.status == AiRunStatus::Failed {
                                Icon { name: "alert", size: 12 }
                            } else {
                                Icon { name: "sparkle", size: 12 }
                            }
                            {status_label(run.status)}
                        }
                        span { class: "ai-result-meta", {run_meta_label(run)} }
                        span { class: "ai-result-recorded", {t("ai.result.recorded")} }
                    }
                    if !run.result.trim().is_empty() {
                        pre { class: "ai-result-text", "{run.result}" }
                    } else if run.status == AiRunStatus::Succeeded {
                        div { class: "ai-result-empty", {t("ai.result.empty")} }
                    }
                    if !run.error.trim().is_empty() {
                        pre { class: "ai-result-error", "{run.error}" }
                    }
                    div { class: "ai-result-foot",
                        div { class: "ai-result-links",
                            if enabled {
                                button {
                                    r#type: "button",
                                    class: "ai-link-btn",
                                    disabled: busy || active,
                                    onclick: move |_| on_run.call(trigger),
                                    if busy || active {
                                        {t("ai.running_now")}
                                    } else {
                                        {t("ai.run_now")}
                                    }
                                }
                            }
                            if history_count > 0 {
                                button {
                                    r#type: "button",
                                    class: "ai-link-btn",
                                    onclick: move |_| on_toggle_history.call(()),
                                    if history_open {
                                        {t("ai.hide_history")}
                                    } else {
                                        {t_args("ai.history", &[history_count.to_string()])}
                                    }
                                }
                            }
                        }
                        span { class: "ai-result-source", {source_label(run.source)} }
                    }

                    if history_open {
                        div { class: "ai-history",
                            div { class: "ai-history-title", {t("ai.history_title")} }
                            div { class: "ai-history-list",
                                for item in runs.iter().take(10) {
                                    div { key: "ai-history-{item.id}", class: "ai-history-row",
                                        span { class: "ai-history-status {status_class(item.status)}",
                                            {status_label(item.status)}
                                        }
                                        span { class: "ai-history-time",
                                            if item.created_at > 0 {
                                                {run_time_label(item.created_at)}
                                            }
                                        }
                                        span { class: "ai-history-excerpt",
                                            {excerpt(
                                                if !item.result.trim().is_empty() { &item.result } else { &item.error },
                                                70
                                            )}
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            } else if enabled {
                div { class: "ai-result-pending",
                    Icon { name: "sparkle", size: 14 }
                    span { {t("ai.result.enabled_waiting")} }
                    button {
                        r#type: "button",
                        class: "ai-link-btn",
                        disabled: busy,
                        onclick: move |_| on_run.call(trigger),
                        {t("ai.run_now")}
                    }
                }
            } else {
                div { class: "ai-result-pending muted",
                    span { {t_args("ai.result.disabled_hint", &[label.to_string()])} }
                }
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Mobile AI actions layout
// ---------------------------------------------------------------------------

fn short_datetime(value: &str) -> String {
    let trimmed = value.trim();
    let normalized = trimmed.replace(' ', "T");
    if is_valid_datetime(&normalized) {
        format!("{} {}", &normalized[5..10], &normalized[11..16])
    } else {
        trimmed.replace('T', " ")
    }
}

fn mobile_trigger_value(value: Option<&str>, trigger: AiTrigger) -> String {
    match value.map(str::trim).filter(|value| !value.is_empty()) {
        Some(value) => value.replace('T', " "),
        None => t(match trigger {
            AiTrigger::Risk => "ai.time.unscheduled_risk",
            AiTrigger::Due => "ai.time.unscheduled_due",
            AiTrigger::Repeat => "ai.repeat.tab_time",
            AiTrigger::Step => "flow.ai.trigger",
        })
        .to_string(),
    }
}

fn short_trigger_summary(value: Option<&str>, fallback_key: &'static str) -> String {
    match value.map(str::trim).filter(|value| !value.is_empty()) {
        Some(value) => short_datetime(value),
        None => t(fallback_key).to_string(),
    }
}

fn short_end_datetime(start: &str, end: &str) -> String {
    if date_part(start) == date_part(end) {
        time_part(end)
            .map(str::to_string)
            .unwrap_or_else(|| short_datetime(end))
    } else {
        short_datetime(end)
    }
}

fn preset_interval_label(minutes: u32) -> String {
    match minutes {
        60 => t_args("ai.repeat.hours", &["1".to_string()]),
        120 => t_args("ai.repeat.hours", &["2".to_string()]),
        _ => t_args("ai.repeat.minutes", &[minutes.to_string()]),
    }
}

#[component]
pub fn MobileAiActionsPanel(
    todo_id: i64,
    #[props(default)] risk_date: Option<String>,
    #[props(default)] due_date: Option<String>,
    draft: Signal<AiActionsDraft>,
    runs: Vec<TaskAiRun>,
    busy: bool,
    error: Option<String>,
    expanded: Signal<u8>,
    on_run: EventHandler<AiTrigger>,
    on_return_to_info: EventHandler<()>,
) -> Element {
    let mut draft = draft;
    let mut expanded = expanded;
    let mut risk_history = use_signal(|| false);
    let mut due_history = use_signal(|| false);
    let mut repeat_history = use_signal(|| false);

    let risk_runs: Vec<TaskAiRun> = runs_for(&runs, todo_id, AiTrigger::Risk)
        .into_iter()
        .cloned()
        .collect();
    let due_runs: Vec<TaskAiRun> = runs_for(&runs, todo_id, AiTrigger::Due)
        .into_iter()
        .cloned()
        .collect();
    let repeat_runs: Vec<TaskAiRun> = runs_for(&runs, todo_id, AiTrigger::Repeat)
        .into_iter()
        .cloned()
        .collect();
    let risk_run_count = risk_runs.len();
    let due_run_count = due_runs.len();
    let repeat_run_count = repeat_runs.len();

    let current_draft = draft();
    let risk_enabled = current_draft.risk_enabled;
    let due_enabled = current_draft.due_enabled;
    let repeat_enabled = current_draft.repeat_enabled;
    let risk_prompt = current_draft.risk_prompt.clone();
    let due_prompt = current_draft.due_prompt.clone();
    let repeat_prompt = current_draft.repeat_prompt.clone();
    let repeat_start = current_draft.repeat_start.clone();
    let repeat_end = current_draft.repeat_end.clone();
    let repeat_interval_minutes = current_draft.repeat_interval_minutes;
    let repeat_schedule = current_draft.repeat_schedule();
    let repeat_due_error = current_draft.repeat_due_error(due_date.as_deref());

    let risk_value = mobile_trigger_value(risk_date.as_deref(), AiTrigger::Risk);
    let due_value = mobile_trigger_value(due_date.as_deref(), AiTrigger::Due);
    let risk_summary = t_args(
        "ai.mobile.risk_summary",
        &[short_trigger_summary(risk_date.as_deref(), "ai.time.unscheduled_risk")],
    );
    let due_summary = t_args(
        "ai.mobile.due_summary",
        &[short_trigger_summary(due_date.as_deref(), "ai.time.unscheduled_due")],
    );

    let (repeat_next_label, repeat_summary, repeat_banner_sub) = match repeat_schedule.as_ref() {
        Some(schedule) => {
            let start_short = short_datetime(&schedule.start);
            let end_short = short_end_datetime(&schedule.start, &schedule.end);
            let interval = schedule.interval_minutes.to_string();
            let summary = t_args(
                "ai.mobile.repeat_summary",
                &[interval.clone(), start_short.clone(), end_short.clone()],
            );
            let banner_sub = t_args(
                "ai.mobile.repeat_banner_sub",
                &[interval, start_short, end_short],
            );
            let now = date::local_now_minute();
            let next = if now < schedule.start {
                t_args(
                    "ai.repeat.not_started",
                    &[short_datetime(&schedule.start)],
                )
            } else {
                match next_ai_repeat_slot(schedule, &now) {
                    Some(slot) => t_args("ai.repeat.next", &[short_datetime(&slot)]),
                    None => t("ai.repeat.next_none").to_string(),
                }
            };
            (next, summary, banner_sub)
        }
        None => (
            t("ai.repeat.incomplete").to_string(),
            t("ai.repeat.tab_time").to_string(),
            String::new(),
        ),
    };

    let expanded_now = expanded();
    let custom_interval = ![15u32, 30, 60, 120].contains(&repeat_interval_minutes);
    let today = date::today_iso();

    let risk_detail = rsx! {
        div { class: "mai-info-strip",
            Icon { name: "clock", size: 15 }
            span { class: "mai-info-label", {t("ai.mobile.trigger_time")} }
            span { class: "mai-info-value", "{risk_value}" }
            button {
                r#type: "button",
                class: "mai-info-link",
                onclick: move |_| on_return_to_info.call(()),
                {t("ai.mobile.edit_in_info")}
            }
        }
        div { class: "mai-section",
            MobileAiPromptField {
                label: t("ai.field.prompt").to_string(),
                trigger: AiTrigger::Risk,
                enabled: risk_enabled,
                prompt: risk_prompt.clone(),
                busy,
                on_prompt: move |value: String| draft.write().risk_prompt = value,
            }
        }
        div { class: "mai-section",
            div { class: "mai-section-head",
                span { class: "mai-section-label", {t("ai.mobile.latest_run")} }
                span { class: "mai-section-hint",
                    if risk_run_count == 0 {
                        {t("ai.mobile.no_history")}
                    } else {
                        {t_args("ai.mobile.history_summary", &[risk_run_count.to_string()])}
                    }
                }
            }
            MobileAiRunBlock {
                trigger: AiTrigger::Risk,
                enabled: risk_enabled,
                runs: risk_runs,
                busy,
                history_open: risk_history(),
                on_run,
                on_toggle_history: move |_| risk_history.toggle(),
            }
        }
    };

    let due_detail = rsx! {
        div { class: "mai-info-strip",
            Icon { name: "clock", size: 15 }
            span { class: "mai-info-label", {t("ai.mobile.trigger_time")} }
            span { class: "mai-info-value", "{due_value}" }
            button {
                r#type: "button",
                class: "mai-info-link",
                onclick: move |_| on_return_to_info.call(()),
                {t("ai.mobile.edit_in_info")}
            }
        }
        div { class: "mai-section",
            MobileAiPromptField {
                label: t("ai.field.prompt").to_string(),
                trigger: AiTrigger::Due,
                enabled: due_enabled,
                prompt: due_prompt.clone(),
                busy,
                on_prompt: move |value: String| draft.write().due_prompt = value,
            }
        }
        div { class: "mai-section",
            div { class: "mai-section-head",
                span { class: "mai-section-label", {t("ai.mobile.latest_run")} }
                span { class: "mai-section-hint",
                    if due_run_count == 0 {
                        {t("ai.mobile.no_history")}
                    } else {
                        {t_args("ai.mobile.history_summary", &[due_run_count.to_string()])}
                    }
                }
            }
            MobileAiRunBlock {
                trigger: AiTrigger::Due,
                enabled: due_enabled,
                runs: due_runs,
                busy,
                history_open: due_history(),
                on_run,
                on_toggle_history: move |_| due_history.toggle(),
            }
        }
    };

    let repeat_detail = rsx! {
        if let Some(_schedule) = repeat_schedule.as_ref() {
            div { class: "mai-next-banner",
                span { class: "mai-next-icon", Icon { name: "clock", size: 18 } }
                span { class: "mai-next-copy",
                    div { class: "mai-next-title", "{repeat_next_label}" }
                    div { class: "mai-next-sub", "{repeat_banner_sub}" }
                }
            }
        } else {
            div { class: "mai-next-banner missing",
                span { class: "mai-next-icon", Icon { name: "repeat", size: 18 } }
                span { class: "mai-next-copy",
                    div { class: "mai-next-title", "{repeat_next_label}" }
                }
            }
        }
        div { class: "mai-section",
            div { class: "mai-time-field",
                div { class: "mai-time-head",
                    span { class: "mai-section-label", {t("ai.repeat.start")} }
                    span { class: "mai-time-hint", {t("ai.mobile.start_hint")} }
                }
                DateField {
                    id: "ai-repeat-start".to_string(),
                    label: t("ai.repeat.start").to_string(),
                    value: repeat_start.clone(),
                    today: today.clone(),
                    compact: false,
                    disabled: busy,
                    on_change: move |value| draft.write().repeat_start = value,
                }
            }
            div { class: "mai-time-field",
                div { class: "mai-time-head",
                    span { class: "mai-section-label", {t("ai.repeat.end")} }
                    span { class: "mai-time-hint", {t("ai.mobile.end_hint")} }
                }
                DateField {
                    id: "ai-repeat-end".to_string(),
                    label: t("ai.repeat.end").to_string(),
                    value: repeat_end.clone(),
                    today: today.clone(),
                    compact: false,
                    disabled: busy,
                    on_change: move |value| draft.write().repeat_end = value,
                }
            }
            p { class: "mai-field-note", {t("ai.mobile.schedule_hint")} }
            if let Some(message) = repeat_due_error.as_ref() {
                p { class: "mai-field-note mai-error-text", role: "alert", "{message}" }
            }
        }
        div { class: "mai-section",
            div { class: "mai-section-head",
                span { class: "mai-section-label", {t("ai.repeat.interval")} }
                span { class: "mai-section-hint", {t_args("ai.repeat.minutes", &[repeat_interval_minutes.to_string()])} }
            }
            div { class: "mai-interval-grid",
                for minutes in [15u32, 30, 60, 120] {
                    button {
                        key: "mai-interval-{minutes}",
                        r#type: "button",
                        class: if repeat_interval_minutes == minutes { "mai-interval-preset active" } else { "mai-interval-preset" },
                        disabled: busy,
                        onclick: move |_| draft.write().repeat_interval_minutes = minutes,
                        {preset_interval_label(minutes)}
                    }
                }
            }
            div { class: if custom_interval { "mai-custom-row active" } else { "mai-custom-row" },
                span { class: "mai-custom-label", {t("ai.mobile.custom_interval")} }
                span { class: "mai-stepper",
                    button {
                        r#type: "button",
                        disabled: busy || repeat_interval_minutes <= AI_REPEAT_INTERVAL_MIN_MINUTES,
                        aria_label: "-",
                        onclick: move |_| {
                            let current = draft().repeat_interval_minutes;
                            let next = current.saturating_sub(15).max(AI_REPEAT_INTERVAL_MIN_MINUTES);
                            draft.write().repeat_interval_minutes = next;
                        },
                        "−"
                    }
                    input {
                        class: "mai-stepper-input",
                        r#type: "number",
                        min: "{AI_REPEAT_INTERVAL_MIN_MINUTES}",
                        max: "{AI_REPEAT_INTERVAL_MAX_MINUTES}",
                        step: "1",
                        value: "{repeat_interval_minutes}",
                        disabled: busy,
                        aria_label: t("ai.repeat.interval"),
                        oninput: move |event| {
                            if let Ok(value) = event.value().trim().parse::<u32>() {
                                if (AI_REPEAT_INTERVAL_MIN_MINUTES..=AI_REPEAT_INTERVAL_MAX_MINUTES).contains(&value) {
                                    draft.write().repeat_interval_minutes = value;
                                }
                            }
                        },
                    }
                    button {
                        r#type: "button",
                        disabled: busy || repeat_interval_minutes >= AI_REPEAT_INTERVAL_MAX_MINUTES,
                        aria_label: "+",
                        onclick: move |_| {
                            let current = draft().repeat_interval_minutes;
                            let next = current.saturating_add(15).min(AI_REPEAT_INTERVAL_MAX_MINUTES);
                            draft.write().repeat_interval_minutes = next;
                        },
                        "+"
                    }
                }
                span { class: "mai-custom-unit", {t("ai.repeat.custom_unit")} }
            }
            if !repeat_enabled {
                p { class: "mai-field-note", {t("ai.repeat.disabled_hint")} }
            }
        }
        div { class: "mai-section",
            MobileAiPromptField {
                label: t("ai.field.prompt").to_string(),
                trigger: AiTrigger::Repeat,
                enabled: repeat_enabled,
                prompt: repeat_prompt.clone(),
                busy,
                on_prompt: move |value: String| draft.write().repeat_prompt = value,
            }
        }
        div { class: "mai-section",
            div { class: "mai-section-head",
                span { class: "mai-section-label", {t("ai.mobile.latest_run")} }
                span { class: "mai-section-hint",
                    if repeat_run_count == 0 {
                        {t("ai.mobile.no_history")}
                    } else {
                        {t_args("ai.mobile.history_summary", &[repeat_run_count.to_string()])}
                    }
                }
            }
            MobileAiRunBlock {
                trigger: AiTrigger::Repeat,
                enabled: repeat_enabled,
                runs: repeat_runs,
                busy,
                history_open: repeat_history(),
                on_run,
                on_toggle_history: move |_| repeat_history.toggle(),
            }
        }
    };

    rsx! {
        div { class: "mai-panel",
            if let Some(message) = error.as_ref() {
                p { class: "mai-error", role: "alert", "{message}" }
            }
            MobileAiActionCard {
                trigger: AiTrigger::Risk,
                summary: risk_summary,
                expanded: expanded_now == 0,
                enabled: risk_enabled,
                busy,
                on_expand: move |_| {
                    expanded.set(if expanded() == 0 { 255 } else { 0 });
                },
                on_toggle: move |_| {
                    let next = !draft().risk_enabled;
                    draft.write().risk_enabled = next;
                },
                detail: risk_detail,
            }
            MobileAiActionCard {
                trigger: AiTrigger::Due,
                summary: due_summary,
                expanded: expanded_now == 1,
                enabled: due_enabled,
                busy,
                on_expand: move |_| {
                    expanded.set(if expanded() == 1 { 255 } else { 1 });
                },
                on_toggle: move |_| {
                    let next = !draft().due_enabled;
                    draft.write().due_enabled = next;
                },
                detail: due_detail,
            }
            MobileAiActionCard {
                trigger: AiTrigger::Repeat,
                summary: repeat_summary,
                expanded: expanded_now == 2,
                enabled: repeat_enabled,
                busy,
                on_expand: move |_| {
                    expanded.set(if expanded() == 2 { 255 } else { 2 });
                },
                on_toggle: move |_| {
                    let next = !draft().repeat_enabled;
                    draft.write().repeat_enabled = next;
                },
                detail: repeat_detail,
            }
        }
    }
}

#[component]
fn MobileAiActionCard(
    trigger: AiTrigger,
    summary: String,
    expanded: bool,
    enabled: bool,
    busy: bool,
    on_expand: EventHandler<()>,
    on_toggle: EventHandler<()>,
    detail: Element,
) -> Element {
    let label = trigger_label(trigger);
    let switch_label = t_args("ai.switch_label", &[label.to_string()]);
    let kind_class = trigger_kind_class(trigger);
    let icon_name = trigger_icon(trigger);
    let mut card_class = format!("mai-card {kind_class}");
    if expanded {
        card_class.push_str(" expanded");
    }
    if !enabled {
        card_class.push_str(" disabled");
    }
    rsx! {
        div { class: "{card_class}",
            div {
                class: "mai-card-head",
                onclick: move |_| on_expand.call(()),
                span { class: "mai-kind-icon {kind_class}", Icon { name: icon_name, size: 19 } }
                span { class: "mai-card-copy",
                    span { class: "mai-card-name", "{label}" }
                    span { class: "mai-card-sub", "{summary}" }
                }
                span { class: "mai-chevron", aria_hidden: "true",
                    Icon { name: "chevron-down", size: 16 }
                }
                button {
                    r#type: "button",
                    class: if enabled { "switch on" } else { "switch" },
                    role: "switch",
                    aria_checked: if enabled { "true" } else { "false" },
                    aria_label: "{switch_label}",
                    title: "{switch_label}",
                    disabled: busy,
                    onclick: move |event| {
                        event.stop_propagation();
                        on_toggle.call(());
                    },
                }
            }
            if expanded {
                div { class: "mai-card-divider" }
                div { class: "mai-card-detail", {detail} }
            }
        }
    }
}

#[component]
fn MobileAiPromptField(
    label: String,
    trigger: AiTrigger,
    enabled: bool,
    prompt: String,
    busy: bool,
    on_prompt: EventHandler<String>,
) -> Element {
    let placeholder = match trigger {
        AiTrigger::Risk => t("ai.prompt.placeholder_risk"),
        AiTrigger::Due => t("ai.prompt.placeholder_due"),
        AiTrigger::Repeat => t("ai.prompt.placeholder_repeat"),
        AiTrigger::Step => t("flow.inspector.ai_prompt"),
    };
    let prompt_hint = if enabled {
        t("ai.prompt.hint_enabled")
    } else {
        t("ai.prompt.hint_disabled")
    };
    rsx! {
        div { class: "ai-prompt-field",
            div { class: "ai-prompt-head",
                span { class: "ai-prompt-label", "{label}" }
                span { class: "ai-prompt-hint", "{prompt_hint}" }
            }
            textarea {
                class: "ai-prompt-input",
                rows: "3",
                maxlength: "4000",
                spellcheck: "false",
                placeholder: "{placeholder}",
                value: "{prompt}",
                disabled: busy,
                oninput: move |event| on_prompt.call(event.value()),
            }
            div { class: "ai-prompt-tags",
                span { class: "ai-tag", {t("ai.prompt.tag_markdown")} }
                span { class: "ai-tag", {t("ai.prompt.tag_context")} }
            }
        }
    }
}

#[component]
fn MobileAiRunBlock(
    trigger: AiTrigger,
    enabled: bool,
    runs: Vec<TaskAiRun>,
    busy: bool,
    history_open: bool,
    on_run: EventHandler<AiTrigger>,
    on_toggle_history: EventHandler<()>,
) -> Element {
    let label = trigger_label(trigger);
    let latest = runs.first().cloned();
    let history_count = runs.len();
    let active = latest.as_ref().is_some_and(|run| run.status.is_active());
    rsx! {
        div { class: "mai-run-block",
            if let Some(run) = latest.as_ref() {
                div { class: "ai-result-box {status_class(run.status)}",
                    div { class: "ai-result-head",
                        span { class: "ai-result-status {status_class(run.status)}",
                            if run.status == AiRunStatus::Succeeded {
                                Icon { name: "check", size: 12 }
                            } else if run.status == AiRunStatus::Failed {
                                Icon { name: "alert", size: 12 }
                            } else {
                                Icon { name: "sparkle", size: 12 }
                            }
                            {status_label(run.status)}
                        }
                        span { class: "ai-result-meta", {run_meta_label(run)} }
                        span { class: "ai-result-recorded", {t("ai.result.recorded")} }
                    }
                    if !run.result.trim().is_empty() {
                        pre { class: "ai-result-text", "{run.result}" }
                    } else if run.status == AiRunStatus::Succeeded {
                        div { class: "ai-result-empty", {t("ai.result.empty")} }
                    }
                    if !run.error.trim().is_empty() {
                        pre { class: "ai-result-error", "{run.error}" }
                    }
                    div { class: "ai-result-foot",
                        div { class: "ai-result-links",
                            if enabled {
                                button {
                                    r#type: "button",
                                    class: "ai-link-btn",
                                    disabled: busy || active,
                                    onclick: move |_| on_run.call(trigger),
                                    if busy || active {
                                        {t("ai.running_now")}
                                    } else {
                                        {t("ai.run_now")}
                                    }
                                }
                            }
                            if history_count > 0 {
                                button {
                                    r#type: "button",
                                    class: "ai-link-btn",
                                    onclick: move |_| on_toggle_history.call(()),
                                    if history_open {
                                        {t("ai.hide_history")}
                                    } else {
                                        {t_args("ai.history", &[history_count.to_string()])}
                                    }
                                }
                            }
                        }
                        span { class: "ai-result-source", {source_label(run.source)} }
                    }
                    if history_open {
                        div { class: "ai-history",
                            div { class: "ai-history-title", {t("ai.history_title")} }
                            div { class: "ai-history-list",
                                for item in runs.iter().take(10) {
                                    div { key: "mai-history-{item.id}", class: "ai-history-row",
                                        span { class: "ai-history-status {status_class(item.status)}",
                                            {status_label(item.status)}
                                        }
                                        span { class: "ai-history-time",
                                            if item.created_at > 0 {
                                                {run_time_label(item.created_at)}
                                            }
                                        }
                                        span { class: "ai-history-excerpt",
                                            {excerpt(
                                                if !item.result.trim().is_empty() { &item.result } else { &item.error },
                                                70
                                            )}
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            } else if enabled {
                div { class: "ai-result-pending",
                    Icon { name: "sparkle", size: 14 }
                    span { {t("ai.result.enabled_waiting")} }
                    button {
                        r#type: "button",
                        class: "ai-link-btn",
                        disabled: busy,
                        onclick: move |_| on_run.call(trigger),
                        {t("ai.run_now")}
                    }
                }
            } else {
                div { class: "ai-result-pending muted",
                    span { {t_args("ai.result.disabled_hint", &[label.to_string()])} }
                }
            }
        }
    }
}
