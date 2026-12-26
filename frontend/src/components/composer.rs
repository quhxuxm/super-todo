use dioxus::prelude::*;
use super_todo_core::{Priority, TodoList};

use crate::components::date_field::DateField;
use crate::components::icons::Icon;
use crate::components::project_menu::ProjectField;
use crate::i18n::{priority_label, t, tf, tr};

#[component]
pub fn Composer(
    lists: Vec<TodoList>,
    placeholder: String,
    title: Signal<String>,
    list_id: Signal<i64>,
    priority: Signal<Priority>,
    due_date: Signal<String>,
    risk_date: Signal<String>,
    today: String,
    submitting: bool,
    error: Option<String>,
    on_submit: EventHandler<()>,
) -> Element {
    let mut title = title;
    let mut list_id = list_id;
    let mut priority = priority;
    let mut due_date = due_date;
    let mut risk_date = risk_date;

    let current_title = title();
    let selected_list = list_id();
    let selected_priority = priority();
    let current_due = due_date();
    let current_risk = risk_date();

    rsx! {
        form {
            class: "composer",
            onsubmit: move |event| {
                event.prevent_default();
                on_submit.call(());
            },

            div { class: "composer-main",
                div { class: "composer-plus", aria_hidden: "true", Icon { name: "plus", size: 18 } }
                input {
                    id: "quick-add-input",
                    class: "composer-input",
                    r#type: "text",
                    placeholder: "{placeholder}",
                    autocomplete: "off",
                    maxlength: "200",
                    value: "{current_title}",
                    oninput: move |event| title.set(event.value()),
                }
                span { class: "composer-hint", {t("composer.hint")} }
                button {
                    class: "btn-primary add-btn",
                    r#type: "submit",
                    disabled: submitting,
                    if submitting { {tr("添加中…", "Adding…")} } else { {tr("添加任务", "Add task")} }
                }
            }

            div { class: "composer-options",
                ProjectField {
                    id: "quick-list".to_string(),
                    lists,
                    selected: selected_list,
                    compact: true,
                    on_change: move |id| list_id.set(id),
                }

                div { class: "priority-segmented", role: "group", aria_label: tr("优先级", "Priority"),
                    for level in Priority::ALL {
                        button {
                            key: "{level.as_str()}",
                            r#type: "button",
                            class: if level == selected_priority {
                                format!("prio-btn active {}", level.as_str())
                            } else {
                                format!("prio-btn {}", level.as_str())
                            },
                            title: tf(
                                format!("优先级：{}", priority_label(level)),
                                format!("Priority: {}", priority_label(level)),
                            ),
                            onclick: move |_| priority.set(level),
                            Icon { name: "flag", size: 12 }
                            span { "{priority_label(level)}" }
                        }
                    }
                }

                DateField {
                    id: "quick-due".to_string(),
                    label: tr("截止日期", "Due date").to_string(),
                    value: current_due.clone(),
                    today: today.clone(),
                    compact: false,
                    on_change: move |value: String| {
                        let previous_due = due_date();
                        let previous_risk = risk_date();
                        due_date.set(value.clone());
                        if previous_risk.trim().is_empty() || previous_risk == previous_due {
                            risk_date.set(value);
                        }
                    },
                }

                DateField {
                    id: "quick-risk".to_string(),
                    label: tr("风险阈值", "Risk threshold").to_string(),
                    value: current_risk.clone(),
                    today: today.clone(),
                    compact: false,
                    on_change: move |value| risk_date.set(value),
                }
            }

            if let Some(message) = error {
                div { class: "composer-error",
                    Icon { name: "alert", size: 14 }
                    span { "{message}" }
                }
            }
        }
    }
}
