use dioxus::prelude::*;
use super_todo_core::{Priority, TodoList};

use crate::components::date_field::DateField;
use crate::components::icons::Icon;

#[component]
pub fn Composer(
    lists: Vec<TodoList>,
    placeholder: String,
    title: Signal<String>,
    list_id: Signal<i64>,
    priority: Signal<Priority>,
    due_date: Signal<String>,
    today: String,
    submitting: bool,
    error: Option<String>,
    on_submit: EventHandler<()>,
) -> Element {
    let mut title = title;
    let mut list_id = list_id;
    let mut priority = priority;
    let mut due_date = due_date;

    let current_title = title();
    let selected_list = list_id();
    let selected_priority = priority();
    let current_due = due_date();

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
                button {
                    class: "btn-primary add-btn",
                    r#type: "submit",
                    disabled: submitting,
                    if submitting { "添加中…" } else { "添加任务" }
                }
            }

            div { class: "composer-options",
                div { class: "option-field",
                    span { class: "option-icon", Icon { name: "list", size: 14 } }
                    select {
                        class: "mini-select",
                        value: "{selected_list}",
                        aria_label: "所属项目",
                        onchange: move |event| {
                            if let Ok(id) = event.value().parse::<i64>() {
                                list_id.set(id);
                            }
                        },
                        for list in lists {
                            option {
                                key: "{list.id}",
                                value: "{list.id}",
                                selected: list.id == selected_list,
                                "{list.name}"
                            }
                        }
                    }
                }

                div { class: "priority-segmented", role: "group", aria_label: "优先级",
                    for level in Priority::ALL {
                        button {
                            key: "{level.as_str()}",
                            r#type: "button",
                            class: if level == selected_priority {
                                format!("prio-btn active {}", level.as_str())
                            } else {
                                format!("prio-btn {}", level.as_str())
                            },
                            title: "优先级：{level.label()}",
                            onclick: move |_| priority.set(level),
                            Icon { name: "flag", size: 12 }
                            span { "{level.label()}" }
                        }
                    }
                }

                DateField {
                    id: "quick-due".to_string(),
                    label: "截止日期".to_string(),
                    value: current_due.clone(),
                    today: today.clone(),
                    compact: true,
                    on_change: move |value| due_date.set(value),
                }

                span { class: "composer-hint", "Enter 快速添加" }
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
