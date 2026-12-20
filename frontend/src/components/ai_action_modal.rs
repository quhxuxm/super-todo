use dioxus::prelude::*;
use super_todo_core::{
    AiRunSource, AiRunStatus, AiTrigger, SaveTaskAiActionsInput, TaskAiAction, TaskAiRun, Todo,
};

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
    })
}

pub fn trigger_date_label(value: Option<&str>, trigger: AiTrigger) -> String {
    match value.map(str::trim).filter(|value| !value.is_empty()) {
        Some(value) => t_args("ai.time", &[value.replace('T', " ")]),
        None => t(match trigger {
            AiTrigger::Risk => "ai.time.unscheduled_risk",
            AiTrigger::Due => "ai.time.unscheduled_due",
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
}

impl AiActionsDraft {
    pub fn from_actions(risk: Option<&TaskAiAction>, due: Option<&TaskAiAction>) -> Self {
        Self {
            risk_enabled: risk.is_some_and(|action| action.enabled),
            risk_prompt: risk.map(|action| action.prompt.clone()).unwrap_or_default(),
            due_enabled: due.is_some_and(|action| action.enabled),
            due_prompt: due.map(|action| action.prompt.clone()).unwrap_or_default(),
        }
    }

    pub fn to_input(&self, todo_id: i64) -> SaveTaskAiActionsInput {
        SaveTaskAiActionsInput {
            todo_id,
            risk: super_todo_core::TaskAiActionInput {
                enabled: self.risk_enabled,
                prompt: self.risk_prompt.clone(),
            },
            due: super_todo_core::TaskAiActionInput {
                enabled: self.due_enabled,
                prompt: self.due_prompt.clone(),
            },
        }
    }
}

#[component]
pub fn AiActionsModal(
    todo: Todo,
    risk_action: Option<TaskAiAction>,
    due_action: Option<TaskAiAction>,
    runs: Vec<TaskAiRun>,
    busy: bool,
    error: Option<String>,
    on_save: EventHandler<SaveTaskAiActionsInput>,
    on_run: EventHandler<AiTrigger>,
    on_close: EventHandler<()>,
) -> Element {
    let task_title = todo.title.clone();
    let saved = AiActionsDraft::from_actions(risk_action.as_ref(), due_action.as_ref());
    let has_saved = risk_action.is_some() || due_action.is_some();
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
    let mut active_tab = use_signal(|| 0u8);

    let risk_runs: Vec<TaskAiRun> = runs_for(&runs, todo_id, AiTrigger::Risk)
        .into_iter()
        .cloned()
        .collect();
    let due_runs: Vec<TaskAiRun> = runs_for(&runs, todo_id, AiTrigger::Due)
        .into_iter()
        .cloned()
        .collect();

    let risk_time = trigger_date_label(risk_date.as_deref(), AiTrigger::Risk);
    let due_time = trigger_date_label(due_date.as_deref(), AiTrigger::Due);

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
                }
            } else {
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
                        disabled: busy || !dirty,
                        onclick: move |_| {
                            if busy || !dirty {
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
) -> Element {
    let label = trigger_label(trigger);
    let switch_label = t_args("ai.switch_label", &[label.to_string()]);
    let placeholder = match trigger {
        AiTrigger::Risk => t("ai.prompt.placeholder_risk"),
        AiTrigger::Due => t("ai.prompt.placeholder_due"),
    };
    let prompt_hint = if enabled {
        t("ai.prompt.hint_enabled")
    } else {
        t("ai.prompt.hint_disabled")
    };
    let kind_class = match trigger {
        AiTrigger::Risk => "risk",
        AiTrigger::Due => "due",
    };
    let icon_name = match trigger {
        AiTrigger::Risk => "alert",
        AiTrigger::Due => "calendar",
    };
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

            div { class: "ai-prompt-head",
                span { class: "ai-prompt-label", {t("ai.prompt.label")} }
                span { class: "ai-prompt-hint", "{prompt_hint}" }
            }
            textarea {
                class: "ai-prompt-input",
                rows: "4",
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
