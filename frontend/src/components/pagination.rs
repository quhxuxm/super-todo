use dioxus::prelude::*;

use crate::components::icons::Icon;
use crate::i18n::{t, t_args};

#[component]
pub fn Pagination(
    class_name: String,
    current_page: usize,
    total_pages: usize,
    info: String,
    on_change: EventHandler<usize>,
) -> Element {
    let total_pages = total_pages.max(1);
    let current = current_page.min(total_pages - 1);
    let mut draft = use_signal(|| None::<String>);
    let mut invalid = use_signal(|| false);
    let display = draft().unwrap_or_else(|| (current + 1).to_string());

    let prev_label = t("pagination.prev");
    let next_label = t("pagination.next");
    let jump_aria = t("pagination.jump_aria");
    let invalid_hint = t_args("pagination.jump_invalid", &[total_pages.to_string()]);

    let commit = EventHandler::new(move |_: ()| {
        let raw = draft().unwrap_or_else(|| (current + 1).to_string());
        match raw.trim().parse::<usize>() {
            Ok(value) if value >= 1 && value <= total_pages => {
                invalid.set(false);
                draft.set(None);
                if value - 1 != current {
                    on_change.call(value - 1);
                }
            }
            _ => {
                invalid.set(true);
                draft.set(None);
            }
        }
    });

    rsx! {
        div { class: "{class_name}",
            div { class: "pager-controls",
                button {
                    r#type: "button",
                    class: "pager-btn pager-step-btn",
                    title: "{prev_label}",
                    aria_label: "{prev_label}",
                    disabled: current == 0,
                    onclick: move |_| {
                        if current > 0 {
                            on_change.call(current - 1);
                        }
                    },
                    Icon { name: "chevron-left", size: 14 }
                }
                div { class: "pager-position",
                    input {
                        r#type: "number",
                        class: if invalid() { "pager-jump-input is-invalid" } else { "pager-jump-input" },
                        min: "1",
                        max: "{total_pages}",
                        step: "1",
                        inputmode: "numeric",
                        value: "{display}",
                        aria_label: "{jump_aria}",
                        title: if invalid() { invalid_hint.clone() } else { jump_aria.to_string() },
                        oninput: move |event| {
                            invalid.set(false);
                            draft.set(Some(event.value()));
                        },
                        onkeydown: move |event| {
                            if event.key() == Key::Enter {
                                event.prevent_default();
                                commit.call(());
                            }
                        },
                        onchange: move |_| commit.call(()),
                    }
                    span { class: "pager-total", "/ {total_pages}" }
                }
                button {
                    r#type: "button",
                    class: "pager-btn pager-step-btn",
                    title: "{next_label}",
                    aria_label: "{next_label}",
                    disabled: current + 1 >= total_pages,
                    onclick: move |_| {
                        if current + 1 < total_pages {
                            on_change.call(current + 1);
                        }
                    },
                    Icon { name: "chevron-right", size: 14 }
                }
            }
            span { class: "pager-info", "{info}" }
        }
    }
}
