use dioxus::prelude::*;
use super_todo_core::{AiRunStatus, TaskAiRun, Todo};

use crate::components::ai_action_modal::{
    excerpt, run_meta_label, run_time_label, status_class, status_label, trigger_label,
};
use crate::components::icons::Icon;
use crate::components::modals::AiResultDetail;
use crate::components::pagination::Pagination;
use crate::i18n::{t, t_args};

#[derive(Clone, Copy, PartialEq, Eq)]
enum AiRunsTab {
    Running,
    Results,
    Stopped,
}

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
    rerunning_ids: Vec<i64>,
    now_ms: i64,
    on_stop: EventHandler<i64>,
    on_open_task: EventHandler<Todo>,
    on_view_result: EventHandler<AiResultDetail>,
    on_rerun_result: EventHandler<i64>,
    on_delete_result: EventHandler<i64>,
    on_clear_results: EventHandler<()>,
    on_clear_stopped: EventHandler<()>,
    running_page_size: usize,
    stopped_page_size: usize,
    result_page_size: usize,
) -> Element {
    let mut ai_tab = use_signal(|| AiRunsTab::Running);
    let mut running_page = use_signal(|| 0usize);
    let mut results_page = use_signal(|| 0usize);
    let mut stopped_page = use_signal(|| 0usize);

    let active: Vec<TaskAiRun> = runs
        .into_iter()
        .filter(|run| run.status == AiRunStatus::Running)
        .collect();
    let stopped_ordered: Vec<TaskAiRun> = stopped.iter().rev().cloned().collect();
    let results_total = finished.len();

    let running_size = running_page_size.max(1);
    let running_total_pages = if active.is_empty() {
        1
    } else {
        active.len().div_ceil(running_size)
    };
    let running_current = running_page().min(running_total_pages - 1);
    let running_start = running_current * running_size;
    let running_end = (running_start + running_size).min(active.len());
    let running_slice = &active[running_start..running_end];

    let result_size = result_page_size.max(1);
    let results_total_pages = if results_total == 0 {
        1
    } else {
        results_total.div_ceil(result_size)
    };
    let results_current = results_page().min(results_total_pages - 1);
    let results_start = results_current * result_size;
    let results_end = (results_start + result_size).min(results_total);
    let finished_slice = &finished[results_start..results_end];

    let stopped_total = stopped_ordered.len();
    let stopped_size = stopped_page_size.max(1);
    let stopped_total_pages = if stopped_total == 0 {
        1
    } else {
        stopped_total.div_ceil(stopped_size)
    };
    let stopped_current = stopped_page().min(stopped_total_pages - 1);
    let stopped_start = stopped_current * stopped_size;
    let stopped_end = (stopped_start + stopped_size).min(stopped_total);
    let stopped_page_slice = &stopped_ordered[stopped_start..stopped_end];

    let running_page_info =
        t_args("ai.running.running_page_info", &[active.len().to_string()]);
    let results_page_info =
        t_args("ai.running.result_page_info", &[results_total.to_string()]);
    let stopped_page_info =
        t_args("ai.running.stopped_page_info", &[stopped_total.to_string()]);
    let count = active.len();
    let current_tab = ai_tab();
    let running_tab_label = t("ai.running.tab_running");
    let results_tab_label = t("ai.running.tab_results");
    let empty_title = t("ai.running.empty");
    let empty_hint = t("ai.running.empty_hint");
    let empty_results_title = t("ai.running.empty_results");
    let empty_results_hint = t("ai.running.empty_results_hint");
    let empty_stopped_title = t("ai.running.empty_stopped");
    let empty_stopped_hint = t("ai.running.empty_stopped_hint");
    let running_label = t("ai.status.running");
    let stop_label = t("ai.running.stop");
    let stopping_label = t("ai.running.stopping");
    let stop_tooltip = t("ai.running.stop_tooltip");
    let open_task_label = t("ai.running.open_task");
    let delete_label = t("ai.running.delete_result");
    let rerun_label = t("ai.running.rerun_tooltip");
    let clear_label = t("ai.running.clear_results");
    let clear_tooltip = t("ai.running.clear_results_tooltip");
    let clear_stopped_tooltip = t("ai.running.clear_stopped_tooltip");
    let show_clear_results = current_tab == AiRunsTab::Results && !finished.is_empty();
    let show_clear_stopped = current_tab == AiRunsTab::Stopped && stopped_total > 0;
    let tabs_aria = t("ai.running.tabs_aria");
    let stopped_tab_label = t("ai.running.tab_stopped");
    let toolbar_note = match current_tab {
        AiRunsTab::Running => t("ai.running.note"),
        AiRunsTab::Results => t("ai.running.results_toolbar_note"),
        AiRunsTab::Stopped => t("ai.running.stopped_toolbar_note"),
    };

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

        div { class: "ai-runs-toolbar",
            div { class: "ai-runs-tabs", role: "tablist", aria_label: "{tabs_aria}",
                button {
                    id: "ai-runs-tab-running",
                    r#type: "button",
                    class: if current_tab == AiRunsTab::Running { "ai-runs-tab active" } else { "ai-runs-tab" },
                    role: "tab",
                    aria_selected: if current_tab == AiRunsTab::Running { "true" } else { "false" },
                    aria_controls: "ai-runs-panel-running",
                    onclick: move |_| ai_tab.set(AiRunsTab::Running),
                    if count > 0 {
                        span { class: "ai-runs-tab-dot", aria_hidden: "true" }
                    }
                    span { "{running_tab_label}" }
                    span { class: "ai-runs-tab-count", "{count}" }
                }
                button {
                    id: "ai-runs-tab-results",
                    r#type: "button",
                    class: if current_tab == AiRunsTab::Results { "ai-runs-tab active" } else { "ai-runs-tab" },
                    role: "tab",
                    aria_selected: if current_tab == AiRunsTab::Results { "true" } else { "false" },
                    aria_controls: "ai-runs-panel-results",
                    onclick: move |_| ai_tab.set(AiRunsTab::Results),
                    span { "{results_tab_label}" }
                    span { class: "ai-runs-tab-count", "{results_total}" }
                }
                button {
                    id: "ai-runs-tab-stopped",
                    r#type: "button",
                    class: if current_tab == AiRunsTab::Stopped { "ai-runs-tab active" } else { "ai-runs-tab" },
                    role: "tab",
                    aria_selected: if current_tab == AiRunsTab::Stopped { "true" } else { "false" },
                    aria_controls: "ai-runs-panel-stopped",
                    onclick: move |_| ai_tab.set(AiRunsTab::Stopped),
                    span { "{stopped_tab_label}" }
                    span { class: "ai-runs-tab-count", "{stopped_total}" }
                }
            }
            if show_clear_results || show_clear_stopped {
                div { class: "ai-runs-toolbar-actions",
                    span { class: "ai-runs-toolbar-note", "{toolbar_note}" }
                    button {
                        r#type: "button",
                        class: "ai-run-clear-btn",
                        title: if show_clear_results { "{clear_tooltip}" } else { "{clear_stopped_tooltip}" },
                        aria_label: if show_clear_results { "{clear_tooltip}" } else { "{clear_stopped_tooltip}" },
                        onclick: move |_| {
                            if show_clear_results {
                                on_clear_results.call(());
                            } else {
                                on_clear_stopped.call(());
                            }
                        },
                        Icon { name: "trash", size: 11 }
                        "{clear_label}"
                    }
                }
            } else {
                span { class: "ai-runs-toolbar-note", "{toolbar_note}" }
            }
        }

        if current_tab == AiRunsTab::Running {
            section {
                id: "ai-runs-panel-running",
                class: "ai-runs-panel",
                role: "tabpanel",
                aria_labelledby: "ai-runs-tab-running",

                if running_total_pages > 1 {
                    Pagination {
                        class_name: "ai-run-pagination ai-run-pagination-top".to_string(),
                        current_page: running_current,
                        total_pages: running_total_pages,
                        info: running_page_info.clone(),
                        on_change: move |next: usize| running_page.set(next),
                    }
                }

                if active.is_empty() {
                    div { class: "ai-run-empty",
                        Icon { name: "check", size: 26 }
                        span { class: "ai-run-empty-title", "{empty_title}" }
                        "{empty_hint}"
                    }
                } else {
                    for run in running_slice {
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

                if running_total_pages > 1 {
                    Pagination {
                        class_name: "ai-run-pagination".to_string(),
                        current_page: running_current,
                        total_pages: running_total_pages,
                        info: running_page_info.clone(),
                        on_change: move |next: usize| running_page.set(next),
                    }
                }
            }
        }

        if current_tab == AiRunsTab::Results {
            section {
                id: "ai-runs-panel-results",
                class: "ai-runs-panel",
                role: "tabpanel",
                aria_labelledby: "ai-runs-tab-results",

                if results_total_pages > 1 {
                    Pagination {
                        class_name: "ai-run-pagination ai-run-pagination-top".to_string(),
                        current_page: results_current,
                        total_pages: results_total_pages,
                        info: results_page_info.clone(),
                        on_change: move |next: usize| results_page.set(next),
                    }
                }

                if results_total == 0 {
                    div { class: "ai-run-empty",
                        Icon { name: "check", size: 26 }
                        span { class: "ai-run-empty-title", "{empty_results_title}" }
                        "{empty_results_hint}"
                    }
                } else {
                    for run in finished_slice {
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
                            let rerunning = rerunning_ids.contains(&run_id);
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
                                                disabled: rerunning,
                                                title: "{rerun_label}",
                                                aria_label: "{rerun_label}",
                                                onclick: move |_| on_rerun_result.call(run_id),
                                                Icon { name: "repeat", size: 13 }
                                            }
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

                }

                if results_total_pages > 1 {
                    Pagination {
                        class_name: "ai-run-pagination".to_string(),
                        current_page: results_current,
                        total_pages: results_total_pages,
                        info: results_page_info.clone(),
                        on_change: move |next: usize| results_page.set(next),
                    }
                }
            }
        }

        if current_tab == AiRunsTab::Stopped {
            section {
                id: "ai-runs-panel-stopped",
                class: "ai-runs-panel",
                role: "tabpanel",
                aria_labelledby: "ai-runs-tab-stopped",

                if stopped_total_pages > 1 {
                    Pagination {
                        class_name: "ai-run-pagination ai-run-pagination-top".to_string(),
                        current_page: stopped_current,
                        total_pages: stopped_total_pages,
                        info: stopped_page_info.clone(),
                        on_change: move |next: usize| stopped_page.set(next),
                    }
                }

                if stopped_total == 0 {
                    div { class: "ai-run-empty",
                        Icon { name: "stop", size: 26 }
                        span { class: "ai-run-empty-title", "{empty_stopped_title}" }
                        "{empty_stopped_hint}"
                    }
                } else {
                    for run in stopped_page_slice {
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
                            let stopped_time = t_args("ai.running.stopped", &[when]);
                            let rerunning = rerunning_ids.contains(&run_id);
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
                                        span { class: "ai-run-stopped-time", "{stopped_time}" }
                                        button {
                                            r#type: "button",
                                            class: "ai-run-delete-btn",
                                            disabled: rerunning,
                                            title: "{rerun_label}",
                                            aria_label: "{rerun_label}",
                                            onclick: move |_| on_rerun_result.call(run_id),
                                            Icon { name: "repeat", size: 13 }
                                        }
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

                if stopped_total_pages > 1 {
                    Pagination {
                        class_name: "ai-run-pagination".to_string(),
                        current_page: stopped_current,
                        total_pages: stopped_total_pages,
                        info: stopped_page_info.clone(),
                        on_change: move |next: usize| stopped_page.set(next),
                    }
                }
            }
        }
    }
}
