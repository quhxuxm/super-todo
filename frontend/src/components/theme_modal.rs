use dioxus::prelude::*;

use crate::components::icons::Icon;
use crate::i18n::tr;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Theme {
    Paper,
    GithubLight,
    GithubDark,
    VscodeLight,
    VscodeDark,
    NordDark,
}

impl Theme {
    pub const ALL: [Theme; 6] = [
        Theme::Paper,
        Theme::GithubLight,
        Theme::GithubDark,
        Theme::VscodeLight,
        Theme::VscodeDark,
        Theme::NordDark,
    ];

    pub fn id(self) -> &'static str {
        match self {
            Theme::Paper => "paper",
            Theme::GithubLight => "github-light",
            Theme::GithubDark => "github-dark",
            Theme::VscodeLight => "vscode-light",
            Theme::VscodeDark => "vscode-dark",
            Theme::NordDark => "nord-dark",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Theme::Paper => tr("暖纸", "Warm Paper"),
            Theme::GithubLight => tr("GitHub 浅色", "GitHub Light"),
            Theme::GithubDark => tr("GitHub 深色", "GitHub Dark"),
            Theme::VscodeLight => tr("VS Code 浅色", "VS Code Light"),
            Theme::VscodeDark => tr("VS Code 深色", "VS Code Dark"),
            Theme::NordDark => tr("Nord 深色", "Nord Dark"),
        }
    }

    pub fn kind(self) -> &'static str {
        match self {
            Theme::Paper => tr("默认", "Default"),
            Theme::GithubLight | Theme::VscodeLight => tr("浅色", "Light"),
            Theme::GithubDark | Theme::VscodeDark | Theme::NordDark => tr("深色", "Dark"),
        }
    }

    pub fn description(self) -> &'static str {
        match self {
            Theme::Paper => tr(
                "温暖纸张与珊瑚色，保留最初的手账质感",
                "Warm paper and coral, keeping the original journal feel",
            ),
            Theme::GithubLight => tr(
                "清爽灰白、蓝色链接与绿色主按钮",
                "Crisp grey-white, blue links and green primary buttons",
            ),
            Theme::GithubDark => tr(
                "深蓝夜空底色、蓝色高亮与绿色主按钮",
                "Deep night blue, blue highlights and green primary buttons",
            ),
            Theme::VscodeLight => tr(
                "纯白工作台、蓝色强调与利落边框",
                "Pure white workspace, blue accents and crisp borders",
            ),
            Theme::VscodeDark => tr(
                "经典编辑器深灰、蓝色强调与低对比边框",
                "Classic dark editor grey, blue accents and subtle borders",
            ),
            Theme::NordDark => tr(
                "极地冷蓝底色、冰霜青强调与柔和对比",
                "Polar night blue, frost cyan accents and soft contrast",
            ),
        }
    }

    pub fn from_id(value: &str) -> Theme {
        match value {
            "github-light" => Theme::GithubLight,
            "github-dark" => Theme::GithubDark,
            "vscode-light" => Theme::VscodeLight,
            "vscode-dark" => Theme::VscodeDark,
            "nord-dark" => Theme::NordDark,
            _ => Theme::Paper,
        }
    }
}

#[component]
pub fn ThemeModal(
    theme: Theme,
    on_select: EventHandler<Theme>,
    on_close: EventHandler<()>,
) -> Element {
    rsx! {
        div { class: "modal-overlay theme-modal-overlay", role: "presentation",
            div { class: "modal-backdrop", onclick: move |_| on_close.call(()) }
            div {
                class: "modal-card theme-modal",
                role: "dialog",
                aria_modal: "true",
                aria_label: tr("界面风格设置", "Appearance settings"),
                div { class: "modal-head",
                    h2 { class: "modal-title", {tr("界面风格", "Appearance")} }
                    button {
                        class: "icon-btn modal-close",
                        title: tr("关闭", "Close"),
                        aria_label: tr("关闭界面风格设置", "Close appearance settings"),
                        onclick: move |_| on_close.call(()),
                        Icon { name: "close", size: 17 }
                    }
                }

                p { class: "theme-intro",
                    {tr(
                        "选择一套界面配色。切换会立即应用，并自动记住到下次打开。",
                        "Pick a colour scheme. Changes apply immediately and are remembered on this device."
                    )}
                }

                div { class: "theme-grid", role: "listbox", aria_label: tr("界面风格", "Appearance"),
                    for option in Theme::ALL {
                        {
                            let selected = option == theme;
                            let class = if selected { "theme-option active" } else { "theme-option" };
                            let preview = format!("theme-preview preview-{}", option.id());
                            rsx! {
                                button {
                                    key: "{option.id()}",
                                    class: "{class}",
                                    role: "option",
                                    aria_selected: if selected { "true" } else { "false" },
                                    onclick: move |_| on_select.call(option),
                                    div { class: "{preview}", aria_hidden: "true",
                                        span { class: "theme-preview-sidebar" }
                                        span { class: "theme-preview-main",
                                            span { class: "theme-preview-title" }
                                            span { class: "theme-preview-card" }
                                            span { class: "theme-preview-card short" }
                                            span { class: "theme-preview-accent" }
                                        }
                                    }
                                    div { class: "theme-option-copy",
                                        div { class: "theme-option-name",
                                            span { "{option.label()}" }
                                            span { class: "theme-option-kind", "{option.kind()}" }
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
