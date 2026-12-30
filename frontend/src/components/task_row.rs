use dioxus::prelude::*;
use gloo_timers::future::TimeoutFuture;
use super_todo_core::{is_at_risk, AiRunStatus, AiTrigger, Priority, TaskAiRun, Todo, TodoList};

use crate::components::ai_action_modal::{
    excerpt, run_meta_label, status_class, status_label, trigger_icon, trigger_kind_class,
    trigger_label,
};
use crate::components::icons::Icon;
use crate::components::modals::AiResultDetail;
use crate::date;
use crate::i18n::{t, tf, tr};

const AI_RESULT_PREVIEW_CHARS: usize = 420;

#[component]
pub fn TaskRow(
    todo: Todo,
    list: Option<TodoList>,
    today: String,
    show_list: bool,
    blocked_names: Vec<String>,
    prerequisite_count: usize,
    dependent_count: usize,
    ai_latest: Option<TaskAiRun>,
    ai_configured: bool,
    on_toggle: EventHandler<i64>,
    on_edit: EventHandler<Todo>,
    on_view_notes: EventHandler<Todo>,
    on_view_ai_result: EventHandler<AiResultDetail>,
    on_delete: EventHandler<i64>,
) -> Element {
    let id = todo.id;
    let title = todo.title.clone();
    let notes_html = crate::richtext::sanitize(&todo.notes);
    let completed = todo.completed;
    let priority = todo.priority;
    let has_notes = !crate::richtext::plain_text(&todo.notes).trim().is_empty();
    let mut click_token = use_signal(|| 0u64);
    let mut expanded_ai = use_signal(|| std::collections::HashSet::<String>::new());
    let at_risk = is_at_risk(&todo, &today);
    let risk_date = todo.risk_date.clone();
    let risk_label = risk_date
        .as_deref()
        .filter(|_| at_risk)
        .map(|risk| date::risk_pill(risk, &today));

    let is_blocked = !completed && !blocked_names.is_empty();
    let blocked_tip = if is_blocked {
        tf(
            format!("先完成前置任务：{}", blocked_names.join("、")),
            format!(
                "Finish the prerequisites first: {}",
                blocked_names.join(", ")
            ),
        )
    } else {
        String::new()
    };
    let check_title = if completed {
        tr("标记为未完成", "Mark as not done").to_string()
    } else if is_blocked {
        blocked_tip.clone()
    } else {
        tr("标记为已完成", "Mark as done").to_string()
    };
    let check_label = if completed {
        tr("标记为未完成", "Mark as not done")
    } else if is_blocked {
        tr("被前置任务阻塞", "Blocked by prerequisites")
    } else {
        tr("标记为已完成", "Mark as done")
    };

    let (due_label, due_state) = match todo.due_date.as_deref() {
        Some(due) => {
            let (label, state) = date::due_pill(due, &today, completed);
            (Some(label), Some(state))
        }
        None => (None, None),
    };
    let completed_label = if completed {
        todo.completed_at.map(date::format_completed)
    } else {
        None
    };

    let list_name = list.as_ref().map(|item| item.name.clone());
    let list_color = list.as_ref().map(|item| item.color.clone());
    let show_ai = ai_latest.is_some() || ai_configured;
    let ai_status = ai_latest.as_ref().map(|run| run.status);
    let ai_badge_class = ai_latest
        .as_ref()
        .map(|run| status_class(run.status))
        .unwrap_or("ai-configured");
    let ai_badge_label = ai_latest
        .as_ref()
        .map(|run| status_label(run.status))
        .unwrap_or_else(|| t("ai.row.configured"));
    let ai_badge_title = format!("{} · {}", t("ai.title"), ai_badge_label);
    let ai_sections: Vec<(AiTrigger, TaskAiRun)> = ai_latest
        .iter()
        .map(|run| (run.trigger, run.clone()))
        .collect();
    let show_meta = (show_list && list.is_some())
        || todo.external
        || due_label.is_some()
        || priority == Priority::High
        || (priority == Priority::Low && !completed)
        || completed_label.is_some()
        || risk_label.is_some()
        || prerequisite_count > 0
        || dependent_count > 0;

    let todo_for_click = todo.clone();
    let todo_for_edit = todo.clone();
    let todo_for_double_click = todo.clone();
    let row_tip = if has_notes {
        tr(
            "单击查看富文本备注，双击编辑任务",
            "Click to view rich-text notes, double-click to edit the task",
        )
    } else {
        tr("单击编辑任务", "Click to edit the task")
    };
    let mut row_class = if completed {
        "task-row completed"
    } else if at_risk {
        "task-row at-risk"
    } else {
        "task-row"
    }
    .to_string();
    if todo.external {
        row_class.push_str(" external");
    }

    rsx! {
        article {
            id: "task-{id}",
            class: "{row_class}",
            button {
                class: if completed {
                    "task-check checked"
                } else if is_blocked {
                    "task-check blocked"
                } else {
                    "task-check"
                },
                disabled: is_blocked,
                title: "{check_title}",
                aria_label: "{check_label}",
                onclick: move |_| on_toggle.call(id),
                if completed {
                    Icon { name: "check", size: 14 }
                } else if is_blocked {
                    Icon { name: "lock", size: 12 }
                }
            }

            div {
                class: "task-main",
                role: "button",
                tabindex: "0",
                title: "{row_tip}",
                onclick: move |_| {
                    if !has_notes {
                        on_edit.call(todo_for_click.clone());
                        return;
                    }
                    let token = click_token() + 1;
                    click_token.set(token);
                    let todo_for_view = todo_for_click.clone();
                    spawn(async move {
                        TimeoutFuture::new(220).await;
                        if click_token() == token {
                            on_view_notes.call(todo_for_view);
                        }
                    });
                },
                ondoubleclick: move |event| {
                    event.stop_propagation();
                    event.prevent_default();
                    click_token.set(click_token() + 1);
                    on_edit.call(todo_for_double_click.clone());
                },
                onkeydown: move |event| {
                    if event.key() == Key::Enter {
                        on_edit.call(todo_for_edit.clone());
                    }
                },
                div { class: "task-title-row",
                    div { class: "task-title", "{title}" }
                    if show_ai {
                        span { class: "pill ai-pill {ai_badge_class}", title: "{ai_badge_title}",
                            if let Some(status) = ai_status {
                                if status == AiRunStatus::Succeeded {
                                    Icon { name: "check", size: 11 }
                                } else if status == AiRunStatus::Failed {
                                    Icon { name: "alert", size: 11 }
                                } else {
                                    Icon { name: "sparkle", size: 11 }
                                }
                            } else {
                                Icon { name: "sparkle", size: 11 }
                            }
                            "{ai_badge_label}"
                        }
                    }
                }
                if has_notes {
                    div { class: "task-notes notes-rich", dangerous_inner_html: "{notes_html}" }
                }
                if show_meta {
                    div { class: "task-meta",
                        if todo.external {
                            span {
                                class: "pill pill-external",
                                title: tr(
                                    "外部任务：依赖其他人或外部条件",
                                    "External task: waits on other people or outside conditions",
                                ),
                                Icon { name: "external", size: 11 }
                                {tr("外部", "External")}
                            }
                        }
                        if completed {
                            if let Some(label) = completed_label {
                                span { class: "pill pill-done", Icon { name: "check", size: 11 } "{label}" }
                            }
                        }
                        if is_blocked {
                            span { class: "pill dep-blocked", title: "{blocked_tip}",
                                Icon { name: "lock", size: 11 }
                                {tf(
                                    format!("等待 {} 项前置", blocked_names.len()),
                                    format!(
                                        "Waiting on {} prerequisite{}",
                                        blocked_names.len(),
                                        if blocked_names.len() == 1 { "" } else { "s" }
                                    ),
                                )}
                            }
                        } else if !completed && prerequisite_count > 0 {
                            span { class: "pill dep-ready",
                                Icon { name: "check", size: 11 }
                                {tr("前置已就绪", "Prerequisites ready")}
                            }
                        }
                        if dependent_count > 0 {
                            span { class: "pill dep-dependent",
                                Icon { name: "graph", size: 11 }
                                {tf(
                                    format!("被 {dependent_count} 项依赖"),
                                    format!(
                                        "{} dependent{}",
                                        dependent_count,
                                        if dependent_count == 1 { "" } else { "s" }
                                    ),
                                )}
                            }
                        }
                        if let (Some(label), Some(risk)) = (risk_label, risk_date) {
                            span {
                                class: "pill risk-pill",
                                title: tf(format!("风险阈值：{risk}"), format!("Risk threshold: {risk}")),
                                Icon { name: "alert", size: 11 }
                                "{label}"
                            }
                        }
                        if show_list {
                            if let (Some(name), Some(color)) = (list_name, list_color) {
                                span { class: "pill pill-list",
                                    span { class: "pill-dot", style: "background: {color};" }
                                    "{name}"
                                }
                            }
                        }
                        if let (Some(label), Some(state)) = (due_label, due_state) {
                            span { class: "pill due-{state}", Icon { name: "calendar", size: 11 } "{label}" }
                        }
                        if priority == Priority::High {
                            span { class: "pill prio-high", Icon { name: "flag", size: 11 } {tr("高优先", "High")} }
                        }
                        if priority == Priority::Low && !completed {
                            span { class: "pill prio-low", Icon { name: "flag", size: 11 } {tr("低优先", "Low")} }
                        }
                    }
                }
                if !ai_sections.is_empty() {
                    div { class: "task-ai-results",
                        for (trigger, run) in ai_sections.iter() {
                            {
                                let key = trigger.as_str().to_string();
                                let expanded = expanded_ai().contains(&key);
                                let text = if !run.result.trim().is_empty() {
                                    run.result.clone()
                                } else if !run.error.trim().is_empty() {
                                    run.error.clone()
                                } else {
                                    status_label(run.status).to_string()
                                };
                                let summary = excerpt(&text, 90);
                                let (preview_text, truncated) =
                                    crate::markdown::preview(&text, AI_RESULT_PREVIEW_CHARS);
                                let preview_html = crate::markdown::to_html(&preview_text);
                                let detail = AiResultDetail {
                                    todo_title: title.clone(),
                                    run: run.clone(),
                                };
                                let status = status_label(run.status);
                                let class = status_class(run.status);
                                let meta = run_meta_label(run);
                                let icon = trigger_icon(*trigger);
                                let kind_class = trigger_kind_class(*trigger);
                                let toggle_key = key.clone();
                                let chevron_icon = if expanded { "chevron-up" } else { "chevron-down" };
                                let head_title = if expanded {
                                    t("ai.hide_history")
                                } else {
                                    t("ai.row.view_result")
                                };
                                rsx! {
                                    div { key: "task-ai-{key}", class: "task-ai-result {class}",
                                        button {
                                            r#type: "button",
                                            class: "task-ai-result-head",
                                            aria_expanded: if expanded { "true" } else { "false" },
                                            title: head_title,
                                            onclick: move |event| {
                                                event.stop_propagation();
                                                if expanded {
                                                    expanded_ai.write().remove(&toggle_key);
                                                } else {
                                                    expanded_ai.write().insert(toggle_key.clone());
                                                }
                                            },
                                            onkeydown: move |event| event.stop_propagation(),
                                            span { class: "task-ai-result-icon {kind_class}",
                                                Icon { name: icon, size: 11 }
                                            }
                                            span { class: "task-ai-result-trigger", {trigger_label(*trigger)} }
                                            span { class: "task-ai-result-status", "{status}" }
                                            span { class: "task-ai-result-chevron",
                                                Icon { name: chevron_icon, size: 11 }
                                            }
                                        }
                                        if expanded {
                                            div { class: "task-ai-result-body",
                                                div { class: "task-ai-result-meta", "{meta}" }
                                                div { class: "task-ai-result-preview",
                                                    div { class: "task-ai-result-text notes-rich",
                                                        dangerous_inner_html: "{preview_html}",
                                                    }
                                                    if truncated {
                                                        div { class: "task-ai-result-more", "…" }
                                                    }
                                                }
                                                button {
                                                    r#type: "button",
                                                    class: "task-ai-result-details",
                                                    onclick: move |event| {
                                                        event.stop_propagation();
                                                        on_view_ai_result.call(detail.clone());
                                                    },
                                                    onkeydown: move |event| event.stop_propagation(),
                                                    {t("ai.row.view_details")}
                                                    Icon { name: "chevron-right", size: 11 }
                                                }
                                            }
                                        } else {
                                            div { class: "task-ai-result-excerpt", "{summary}" }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }

            div { class: "task-actions",
                button {
                    class: "icon-btn task-action",
                    title: tr("编辑任务", "Edit task"),
                    aria_label: tr("编辑任务", "Edit task"),
                    onclick: move |_| on_edit.call(todo.clone()),
                    Icon { name: "edit", size: 15 }
                }
                button {
                    class: "icon-btn task-action danger",
                    title: tr("删除任务", "Delete task"),
                    aria_label: tr("删除任务", "Delete task"),
                    onclick: move |_| on_delete.call(id),
                    Icon { name: "trash", size: 15 }
                }
            }
        }
    }
}
