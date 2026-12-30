use dioxus::prelude::*;

use crate::components::icons::Icon;
use crate::i18n::{tr, Lang};

#[component]
pub fn LanguageModal(lang: Lang, on_select: EventHandler<Lang>) -> Element {
    rsx! {
        div { class: "settings-tab-content",
            p { class: "theme-intro",
                {tr(
                    "选择界面显示语言。点击「应用」后生效，并自动记住到下次打开。",
                    "Choose the interface language. Click Apply to use it and remember it on this device."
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
                                r#type: "button",
                                class: "{class}",
                                role: "option",
                                aria_selected: if selected { "true" } else { "false" },
                                onclick: move |_| on_select.call(option),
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
        }
    }
}
