use dioxus::prelude::*;

use crate::i18n::{t, t_args};

const MIN_PAGE_SIZE: usize = 5;
const MAX_PAGE_SIZE: usize = 200;

#[component]
pub fn TaskDisplayModal(
    task_page_size: String,
    running_page_size: String,
    stopped_page_size: String,
    result_page_size: String,
    task_error: Option<String>,
    running_error: Option<String>,
    stopped_error: Option<String>,
    result_error: Option<String>,
    on_task_change: EventHandler<String>,
    on_running_change: EventHandler<String>,
    on_stopped_change: EventHandler<String>,
    on_result_change: EventHandler<String>,
) -> Element {
    let intro = t("task.display.intro");
    let task_label = t("task.display.input_label");
    let running_label = t("task.display.running_label");
    let stopped_label = t("task.display.stopped_label");
    let result_label = t("task.display.result_label");
    let task_unit = t("task.display.unit");
    let running_unit = t("task.display.running_unit");
    let stopped_unit = t("task.display.stopped_unit");
    let result_unit = t("task.display.result_unit");
    let range_hint = t_args(
        "task.display.range_hint",
        &[MIN_PAGE_SIZE.to_string(), MAX_PAGE_SIZE.to_string()],
    );
    rsx! {
        div { class: "settings-tab-content task-display-modal",
            p { class: "theme-intro", "{intro}" }

            div { class: "task-display-fields",
                div { class: "task-display-field",
                    label { class: "task-display-label", r#for: "task-page-size-input", "{task_label}" }
                    div { class: "task-display-input-row",
                        input {
                            id: "task-page-size-input",
                            class: "task-display-input",
                            r#type: "number",
                            min: "{MIN_PAGE_SIZE}",
                            max: "{MAX_PAGE_SIZE}",
                            step: "1",
                            inputmode: "numeric",
                            value: "{task_page_size}",
                            oninput: move |event| on_task_change.call(event.value()),
                        }
                        span { class: "task-display-unit", "{task_unit}" }
                    }
                    p { class: "task-display-hint", "{range_hint}" }
                    if let Some(message) = task_error {
                        p { class: "task-display-error", role: "alert", "{message}" }
                    }
                }

                div { class: "task-display-field",
                    label { class: "task-display-label", r#for: "running-page-size-input", "{running_label}" }
                    div { class: "task-display-input-row",
                        input {
                            id: "running-page-size-input",
                            class: "task-display-input",
                            r#type: "number",
                            min: "{MIN_PAGE_SIZE}",
                            max: "{MAX_PAGE_SIZE}",
                            step: "1",
                            inputmode: "numeric",
                            value: "{running_page_size}",
                            oninput: move |event| on_running_change.call(event.value()),
                        }
                        span { class: "task-display-unit", "{running_unit}" }
                    }
                    p { class: "task-display-hint", "{range_hint}" }
                    if let Some(message) = running_error {
                        p { class: "task-display-error", role: "alert", "{message}" }
                    }
                }

                div { class: "task-display-field",
                    label { class: "task-display-label", r#for: "stopped-page-size-input", "{stopped_label}" }
                    div { class: "task-display-input-row",
                        input {
                            id: "stopped-page-size-input",
                            class: "task-display-input",
                            r#type: "number",
                            min: "{MIN_PAGE_SIZE}",
                            max: "{MAX_PAGE_SIZE}",
                            step: "1",
                            inputmode: "numeric",
                            value: "{stopped_page_size}",
                            oninput: move |event| on_stopped_change.call(event.value()),
                        }
                        span { class: "task-display-unit", "{stopped_unit}" }
                    }
                    p { class: "task-display-hint", "{range_hint}" }
                    if let Some(message) = stopped_error {
                        p { class: "task-display-error", role: "alert", "{message}" }
                    }
                }

                div { class: "task-display-field",
                    label { class: "task-display-label", r#for: "result-page-size-input", "{result_label}" }
                    div { class: "task-display-input-row",
                        input {
                            id: "result-page-size-input",
                            class: "task-display-input",
                            r#type: "number",
                            min: "{MIN_PAGE_SIZE}",
                            max: "{MAX_PAGE_SIZE}",
                            step: "1",
                            inputmode: "numeric",
                            value: "{result_page_size}",
                            oninput: move |event| on_result_change.call(event.value()),
                        }
                        span { class: "task-display-unit", "{result_unit}" }
                    }
                    p { class: "task-display-hint", "{range_hint}" }
                    if let Some(message) = result_error {
                        p { class: "task-display-error", role: "alert", "{message}" }
                    }
                }
            }
        }
    }
}
