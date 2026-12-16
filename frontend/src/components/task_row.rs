use dioxus::prelude::*;
use super_todo_core::{is_at_risk, Priority, Todo, TodoList};

use crate::components::icons::Icon;
use crate::date;

#[component]
pub fn TaskRow(
    todo: Todo,
    list: Option<TodoList>,
    today: String,
    show_list: bool,
    blocked_names: Vec<String>,
    prerequisite_count: usize,
    dependent_count: usize,
    on_toggle: EventHandler<i64>,
    on_edit: EventHandler<Todo>,
    on_delete: EventHandler<i64>,
) -> Element {
    let id = todo.id;
    let title = todo.title.clone();
    let notes = todo.notes.clone();
    let completed = todo.completed;
    let priority = todo.priority;
    let has_notes = !notes.trim().is_empty();
    let at_risk = is_at_risk(&todo, &today);
    let risk_date = todo.risk_date.clone();
    let risk_label = risk_date
        .as_deref()
        .filter(|_| at_risk)
        .map(|risk| date::risk_pill(risk, &today));

    let is_blocked = !completed && !blocked_names.is_empty();
    let blocked_tip = if is_blocked {
        format!("先完成前置任务：{}", blocked_names.join("、"))
    } else {
        String::new()
    };
    let check_title = if completed {
        "标记为未完成".to_string()
    } else if is_blocked {
        blocked_tip.clone()
    } else {
        "标记为已完成".to_string()
    };
    let check_label = if completed {
        "标记为未完成"
    } else if is_blocked {
        "被前置任务阻塞"
    } else {
        "标记为已完成"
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
    let show_meta = (show_list && list.is_some())
        || todo.external
        || due_label.is_some()
        || priority == Priority::High
        || (priority == Priority::Low && !completed)
        || completed_label.is_some()
        || risk_label.is_some()
        || prerequisite_count > 0
        || dependent_count > 0;

    let todo_for_main = todo.clone();
    let todo_for_edit = todo.clone();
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
                onclick: move |_| on_edit.call(todo_for_main.clone()),
                onkeydown: move |event| {
                    if event.key() == Key::Enter {
                        on_edit.call(todo_for_edit.clone());
                    }
                },
                div { class: "task-title", "{title}" }
                if has_notes {
                    p { class: "task-notes", "{notes}" }
                }
                if show_meta {
                    div { class: "task-meta",
                        if todo.external {
                            span { class: "pill pill-external", title: "外部任务：依赖其他人或外部条件",
                                Icon { name: "external", size: 11 }
                                "外部"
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
                                "等待 {blocked_names.len()} 项前置"
                            }
                        } else if !completed && prerequisite_count > 0 {
                            span { class: "pill dep-ready",
                                Icon { name: "check", size: 11 }
                                "前置已就绪"
                            }
                        }
                        if dependent_count > 0 {
                            span { class: "pill dep-dependent",
                                Icon { name: "graph", size: 11 }
                                "被 {dependent_count} 项依赖"
                            }
                        }
                        if let (Some(label), Some(risk)) = (risk_label, risk_date) {
                            span { class: "pill risk-pill", title: "风险阈值：{risk}",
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
                            span { class: "pill prio-high", Icon { name: "flag", size: 11 } "高优先" }
                        }
                        if priority == Priority::Low && !completed {
                            span { class: "pill prio-low", Icon { name: "flag", size: 11 } "低优先" }
                        }
                    }
                }
            }

            div { class: "task-actions",
                button {
                    class: "icon-btn task-action",
                    title: "编辑任务",
                    aria_label: "编辑任务",
                    onclick: move |_| on_edit.call(todo.clone()),
                    Icon { name: "edit", size: 15 }
                }
                button {
                    class: "icon-btn task-action danger",
                    title: "删除任务",
                    aria_label: "删除任务",
                    onclick: move |_| on_delete.call(id),
                    Icon { name: "trash", size: 15 }
                }
            }
        }
    }
}
