use dioxus::prelude::*;

use crate::components::icons::Icon;
use crate::i18n::{apply_lang, tr, Lang};

#[component]
pub fn LanguageModal(lang: Lang, on_close: EventHandler<()>) -> Element {
    rsx! {
        div { class: "modal-overlay theme-modal-overlay", role: "presentation",
            div { class: "modal-backdrop", onclick: move |_| on_close.call(()) }
            div {
                class: "modal-card theme-modal language-modal",
                role: "dialog",
                aria_modal: "true",
                aria_label: tr("界面语言设置", "Language settings"),
                div { class: "modal-head",
                    h2 { class: "modal-title", {tr("界面语言", "Language")} }
                    button {
                        class: "icon-btn modal-close",
                        title: tr("关闭", "Close"),
                        aria_label: tr("关闭界面语言设置", "Close language settings"),
                        onclick: move |_| on_close.call(()),
                        Icon { name: "close", size: 17 }
                    }
                }

                p { class: "theme-intro",
                    {tr(
                        "选择界面显示语言。切换会立即应用，并自动记住到下次打开。",
                        "Choose the interface language. Changes apply immediately and are remembered on this device."
                    )}
                }

                div { class: "language-grid", role: "listbox", aria_label: tr("界面语言", "Language"),
                    for option in Lang::ALL {
                        {
                            let selected = option == lang;
                            let class = if selected { "theme-option active" } else { "theme-option" };
                            rsx! {
                                button {
                                    key: "{option.id()}",
                                    class: "{class}",
                                    role: "option",
                                    aria_selected: if selected { "true" } else { "false" },
                                    onclick: move |_| {
                                        apply_lang(option);
                                        on_close.call(());
                                    },
                                    div { class: "theme-option-copy",
                                        div { class: "theme-option-name",
                                            span { "{option.label()}" }
                                        }
                                        p { "{option.description()}" }
                                    }
                                    if selected {
                                        span { class: "theme-option-check", Icon { name: "check", size: 13 } }
                                    }
                                }
                            }
                        }
                    }
                }

                div { class: "theme-actions",
                    button {
                        r#type: "button",
                        class: "btn-secondary",
                        onclick: move |_| on_close.call(()),
                        {tr("完成", "Done")}
                    }
                }
            }
        }
    }
}
