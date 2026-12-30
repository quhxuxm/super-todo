use dioxus::prelude::*;
use super_todo_core::{AiRunStatus, TaskAiRun, Todo};

use crate::components::ai_action_modal::{
    excerpt, run_meta_label, run_time_label, status_class, status_label, trigger_label,
};
use crate::components::icons::Icon;
use crate::components::modals::AiResultDetail;
use crate::components::pagination::Pagination;
use crate::i18n::{t, t_args};

fn duration_label(seconds: i64) -> String {
    let seconds = seconds.max(0);
    format!("{:02}:{:02}", seconds / 60, seconds % 60)
}

#[component]
pub fn RunningAiView(
    runs: Vec<TaskAiRun>,
    todos: Vec<Todo>,
    stopped: Vec<TaskAiRun>,
    finished: Vec<TaskAiRun>,
    stopping_ids: Vec<i64>,
    now_ms: i64,
    on_stop: EventHandler<i64>,
    on_open_task: EventHandler<Todo>,
    on_view_result: EventHandler<AiResultDetail>,
    on_delete_result: EventHandler<i64>,
    on_clear_results: EventHandler<()>,
    page_size: usize,
) -> Element {
    let mut page = use_signal(|| 0usize);
    let page_size = page_size.max(1);
    let finished_total = finished.len();
    let total_pages = if finished_total == 0 {
        1
    } else {
        finished_total.div_ceil(page_size)
    };
    let current_page = page().min(total_pages - 1);
    let page_start = current_page * page_size;
    let page_end = (page_start + page_size).min(finished_total);
    let page_runs: Vec<TaskAiRun> = finished[page_start..page_end].to_vec();
    let page_info = t_args("ai.running.page_info", &[finished_total.to_string()]);
    let active: Vec<TaskAiRun> = runs
        .into_iter()
        .filter(|run| run.status == AiRunStatus::Running)
        .collect();
    let count = active.len();
    let empty_title = t("ai.running.empty");
    let empty_hint = t("ai.running.empty_hint");
    let running_label = t("ai.status.running");
    let stop_label = t("ai.running.stop");
    let stopping_label = t("ai.running.stopping");
    let stop_tooltip = t("ai.running.stop_tooltip");
    let stopped_title = t("ai.running.stopped");
    let stopped_note = t("ai.running.stopped_note");
    let finished_note = t("ai.running.finished_note");
    let open_task_label = t("ai.running.open_task");
    let delete_label = t("ai.running.delete_result");
    let clear_label = t("ai.running.clear_results");
    let clear_tooltip = t("ai.running.clear_results_tooltip");

    rsx! {
        header { class: "topbar topbar-page ai-runs-topbar",
            div { class: "topbar-copy",
                div { class: "eyebrow", {t("ai.running.eyebrow")} }
                h1 { class: "page-title", {t("ai.running.title")} }
                p { class: "page-subtitle", {t("ai.running.subtitle")} }
            }
            if count > 0 {
                div { class: "ai-run-live-pill",
                    span { class: "running-live-dot", aria_hidden: "true" }
                    "{count} {running_label}"
                }
            }
        }

        div { class: "ai-run-section-bar",
            span { class: "group-label", "{running_label}" }
            span { class: "group-count", "{count}" }
            span { class: "group-rule", aria_hidden: "true" }
            if count > 0 {
                span { class: "ai-run-section-note", {t("ai.running.note")} }
            }
        }

        if count == 0 {
            div { class: "ai-run-empty",
                Icon { name: "check", size: 26 }
                span { class: "ai-run-empty-title", "{empty_title}" }
                "{empty_hint}"
            }
        } else {
            for run in active {
                {
                    let run_id = run.id;
                    let stopping = stopping_ids.contains(&run_id);
                    let task = todos.iter().find(|todo| todo.id == run.todo_id).cloned();
                    let task_title = task
                        .as_ref()
                        .map(|todo| todo.title.clone())
                        .unwrap_or_default();
                    let agent = if run.agent.trim().is_empty() {
                        t("ai.agent_unknown").to_string()
                    } else {
                        run.agent.clone()
                    };
                    let elapsed = ((now_ms / 1000) - run.started_at.unwrap_or(run.created_at) / 1000)
                        .max(0);
                    let elapsed_label = t_args("ai.running.elapsed", &[duration_label(elapsed)]);
                    let agent_label = t_args("ai.running.agent", &[agent]);
                    let prompt_preview = excerpt(&run.prompt, 140);
                    rsx! {
                        article {
                            key: "ai-run-{run_id}",
                            class: if stopping { "ai-run-card is-stopping" } else { "ai-run-card" },
                            div { class: "ai-run-card-head",
                                div { style: "flex: 1; min-width: 0;",
                                    if let Some(todo) = task {
                                        button {
                                            r#type: "button",
                                            class: "ai-run-name ai-run-link",
                                            title: "{open_task_label}",
                                            aria_label: "{open_task_label}",
                                            onclick: move |_| on_open_task.call(todo.clone()),
                                            span { class: "ai-run-link-text", "{task_title}" }
                                            Icon { name: "external", size: 13 }
                                        }
                                    } else {
                                        h2 { class: "ai-run-name", "{task_title}" }
                                    }
                                    div { class: "ai-run-chips",
                                        span { class: "ai-run-chip trigger", {trigger_label(run.trigger)} }
                                        span { class: "ai-run-chip", "{agent_label}" }
                                        span { class: "ai-run-chip running", "{running_label}" }
                                    }
                                }
                                button {
                                    class: "ai-run-stop-btn",
                                    r#type: "button",
                                    title: "{stop_tooltip}",
                                    aria_label: "{stop_tooltip}",
                                    disabled: stopping,
                                    onclick: move |_| on_stop.call(run_id),
                                    Icon { name: "stop", size: 12 }
                                    if stopping {
                                        "{stopping_label}"
                                    } else {
                                        "{stop_label}"
                                    }
                                }
                            }
                            if !prompt_preview.is_empty() {
                                div { class: "ai-run-prompt", title: "{prompt_preview}",
                                    "{prompt_preview}"
                                }
                            }
                            div { class: "ai-run-progress", aria_hidden: "true", span {} }
                            div { class: "ai-run-foot",
                                span { class: "ai-run-spinner", aria_hidden: "true" }
                                "{elapsed_label}"
                            }
                        }
                    }
                }
            }
        }

        if !finished.is_empty() {
            div { class: "ai-run-section-bar",
                span { class: "group-label", "{finished_note}" }
                span { class: "group-count", "{finished.len()}" }
                span { class: "group-rule", aria_hidden: "true" }
                button {
                    r#type: "button",
                    class: "ai-run-clear-btn",
                    title: "{clear_tooltip}",
                    aria_label: "{clear_tooltip}",
                    onclick: move |_| on_clear_results.call(()),
                    Icon { name: "trash", size: 11 }
                    "{clear_label}"
                }
            }
            for run in page_runs {
                {
                    let run_id = run.id;
                    let task = todos.iter().find(|todo| todo.id == run.todo_id).cloned();
                    let title = task
                        .as_ref()
                        .map(|todo| todo.title.clone())
                        .unwrap_or_default();
                    let text = if !run.result.trim().is_empty() {
                        run.result.clone()
                    } else if !run.error.trim().is_empty() {
                        run.error.clone()
                    } else {
                        status_label(run.status).to_string()
                    };
                    let summary = excerpt(&text, 160);
                    let status = status_label(run.status).to_string();
                    let status_kind = status_class(run.status);
                    let meta = run_meta_label(&run);
                    let detail = AiResultDetail {
                        todo_title: title.clone(),
                        run: run.clone(),
                    };
                    rsx! {
                        div {
                            key: "ai-run-finished-{run.id}",
                            class: "ai-run-finished-row",
                            div { class: "ai-run-finished-head",
                                div { class: "ai-run-finished-title-wrap",
                                    if let Some(todo) = task {
                                        button {
                                            r#type: "button",
                                            class: "ai-run-stopped-title ai-run-link",
                                            title: "{open_task_label}",
                                            aria_label: "{open_task_label}",
                                            onclick: move |_| on_open_task.call(todo.clone()),
                                            span { class: "ai-run-link-text", "{title}" }
                                            Icon { name: "external", size: 12 }
                                        }
                                    } else {
                                        span { class: "ai-run-stopped-title", "{title}" }
                                    }
                                    span { class: "task-ai-result-status {status_kind}", "{status}" }
                                }
                                div { class: "ai-run-finished-side",
                                    span { class: "ai-run-finished-meta", "{meta}" }
                                    button {
                                        r#type: "button",
                                        class: "ai-run-delete-btn",
                                        title: "{delete_label}",
                                        aria_label: "{delete_label}",
                                        onclick: move |_| on_delete_result.call(run_id),
                                        Icon { name: "trash", size: 13 }
                                    }
                                }
                            }
                            if !summary.is_empty() {
                                div { class: "ai-run-finished-result", title: "{summary}",
                                    "{summary}"
                                }
                            }
                            button {
                                r#type: "button",
                                class: "ai-run-finished-details",
                                onclick: move |_| on_view_result.call(detail.clone()),
                                {t("ai.row.view_details")}
                                Icon { name: "chevron-right", size: 11 }
                            }
                        }
                    }
                }
            }
            if total_pages > 1 {
                Pagination {
                    class_name: "ai-run-pagination".to_string(),
                    current_page,
                    total_pages,
                    info: page_info.clone(),
                    on_change: move |next: usize| page.set(next),
                }
            }
        }

        if !stopped.is_empty() {
            div { class: "ai-run-section-bar",
                span { class: "group-label", "{stopped_note}" }
                span { class: "group-count", "{stopped.len()}" }
                span { class: "group-rule", aria_hidden: "true" }
            }
            for run in stopped.iter().rev() {
                {
                    let run_id = run.id;
                    let task = todos.iter().find(|todo| todo.id == run.todo_id).cloned();
                    let title = task
                        .as_ref()
                        .map(|todo| todo.title.clone())
                        .unwrap_or_default();
                    let when = run
                        .finished_at
                        .map(run_time_label)
                        .unwrap_or_default();
                    rsx! {
                        div {
                            key: "ai-run-stopped-{run.id}",
                            class: "ai-run-stopped-row",
                            if let Some(todo) = task {
                                button {
                                    r#type: "button",
                                    class: "ai-run-stopped-title ai-run-link",
                                    title: "{open_task_label}",
                                    aria_label: "{open_task_label}",
                                    onclick: move |_| on_open_task.call(todo.clone()),
                                    span { class: "ai-run-link-text", "{title}" }
                                    Icon { name: "external", size: 12 }
                                }
                            } else {
                                span { class: "ai-run-stopped-title", "{title}" }
                            }
                            div { class: "ai-run-stopped-side",
                                span { class: "ai-run-stopped-time", "{stopped_title} · {when}" }
                                button {
                                    r#type: "button",
                                    class: "ai-run-delete-btn",
                                    title: "{delete_label}",
                                    aria_label: "{delete_label}",
                                    onclick: move |_| on_delete_result.call(run_id),
                                    Icon { name: "trash", size: 13 }
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}
