use dioxus::prelude::*;

use crate::components::icons::Icon;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Theme {
    Paper,
    GithubLight,
    GithubDark,
    VscodeLight,
    VscodeDark,
}

impl Theme {
    pub const ALL: [Theme; 5] = [
        Theme::Paper,
        Theme::GithubLight,
        Theme::GithubDark,
        Theme::VscodeLight,
        Theme::VscodeDark,
    ];

    pub fn id(self) -> &'static str {
        match self {
            Theme::Paper => "paper",
            Theme::GithubLight => "github-light",
            Theme::GithubDark => "github-dark",
            Theme::VscodeLight => "vscode-light",
            Theme::VscodeDark => "vscode-dark",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Theme::Paper => "暖纸",
            Theme::GithubLight => "GitHub 浅色",
            Theme::GithubDark => "GitHub 深色",
            Theme::VscodeLight => "VS Code 浅色",
            Theme::VscodeDark => "VS Code 深色",
        }
    }

    pub fn kind(self) -> &'static str {
        match self {
            Theme::Paper => "默认",
            Theme::GithubLight | Theme::VscodeLight => "浅色",
            Theme::GithubDark | Theme::VscodeDark => "深色",
        }
    }

    pub fn description(self) -> &'static str {
        match self {
            Theme::Paper => "温暖纸张与珊瑚色，保留最初的手账质感",
            Theme::GithubLight => "清爽灰白、蓝色链接与绿色主按钮",
            Theme::GithubDark => "深蓝夜空底色、蓝色高亮与绿色主按钮",
            Theme::VscodeLight => "纯白工作台、蓝色强调与利落边框",
            Theme::VscodeDark => "经典编辑器深灰、蓝色强调与低对比边框",
        }
    }

    pub fn from_id(value: &str) -> Theme {
        match value {
            "github-light" => Theme::GithubLight,
            "github-dark" => Theme::GithubDark,
            "vscode-light" => Theme::VscodeLight,
            "vscode-dark" => Theme::VscodeDark,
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
                aria_label: "界面风格设置",
                div { class: "modal-head",
                    h2 { class: "modal-title", "界面风格" }
                    button {
                        class: "icon-btn modal-close",
                        title: "关闭",
                        aria_label: "关闭界面风格设置",
                        onclick: move |_| on_close.call(()),
                        Icon { name: "close", size: 17 }
                    }
                }

                p { class: "theme-intro",
                    "选择一套界面配色。切换会立即应用，并自动记住到下次打开。"
                }

                div { class: "theme-grid", role: "listbox", aria_label: "界面风格",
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
                        "完成"
                    }
                }
            }
        }
    }
}
