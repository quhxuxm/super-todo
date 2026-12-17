use dioxus::prelude::*;
use super_todo_core::{GithubSyncConfigView, GithubSyncSettingsInput};

use crate::components::icons::Icon;
use crate::i18n::{tf, tr};
use crate::{date, focus_selector_if_desktop};

/// Configuration dialog for optional GitHub repository backups. The token field
/// is always rendered empty: the backend never sends a saved token back.
#[component]
pub fn SyncSettingsModal(
    config: GithubSyncConfigView,
    busy: bool,
    running: bool,
    error: Option<String>,
    on_close: EventHandler<()>,
    on_save: EventHandler<GithubSyncSettingsInput>,
) -> Element {
    let saved_enabled = config.enabled;
    let token_configured = config.token_configured;
    let saved_repository = config.repository.clone().unwrap_or_default();
    let saved_branch = config.branch.clone().unwrap_or_else(|| "main".to_string());
    let saved_path = config
        .path
        .clone()
        .unwrap_or_else(|| "super-todo.db.b64".to_string());
    let last_sync_at = config.last_sync_at;
    let last_sync_error = config.last_sync_error.clone();

    let mut enabled = use_signal(|| saved_enabled);
    let mut token = use_signal(String::new);
    let mut repository = use_signal(|| saved_repository.clone());
    let mut branch = use_signal(|| saved_branch.clone());
    let mut path = use_signal(|| saved_path.clone());
    let mut local_error = use_signal(|| None::<String>);

    use_effect(move || focus_selector_if_desktop("#sync-token"));

    let current_enabled = enabled();
    let current_token = token();
    let current_repository = repository();
    let current_branch = branch();
    let current_path = path();
    let current_error = local_error().or(error);
    let locked = busy || running;

    let (status_kind, status_icon, status_title, status_detail) = if running {
        (
            "running",
            "cloud",
            tr("正在同步数据库…", "Syncing database…").to_string(),
            tr(
                "正在比较本机与 GitHub 的版本，请保持应用开启。",
                "Comparing the local and GitHub versions. Keep the app open.",
            )
            .to_string(),
        )
    } else if let Some(message) = last_sync_error.clone() {
        (
            "error",
            "alert",
            tr("上次同步失败", "Last sync failed").to_string(),
            message,
        )
    } else if saved_enabled && last_sync_at.is_some() {
        let when = date::format_sync_time(last_sync_at.unwrap_or_default());
        (
            "ok",
            "check",
            tf(format!("上次同步：{when}"), format!("Last synced: {when}")),
            tf(
                format!("同步文件位于 {}/{}。", saved_repository, saved_path),
                format!("The backup lives at {}/{}.", saved_repository, saved_path),
            ),
        )
    } else if saved_enabled {
        (
            "idle",
            "cloud",
            tr("已启用，尚未同步", "Enabled, not synced yet").to_string(),
            tr(
                "点击侧栏的「GitHub 同步」按钮比较版本：GitHub 较新时获取最新数据，本机较新时更新到 GitHub。",
                "Use the \"GitHub sync\" button in the sidebar to compare versions: newer GitHub data is pulled, newer local data is pushed.",
            )
            .to_string(),
        )
    } else {
        (
            "idle",
            "shield",
            tr("当前仅保存在本机", "Stored on this device only").to_string(),
            tr(
                "开启并保存后，应用启动和本地数据变更时都会自动比较版本，也可用侧栏的「GitHub 同步」按钮手动同步。",
                "When enabled and saved, versions are compared at launch and after local changes, or manually with the \"GitHub sync\" button in the sidebar.",
            )
            .to_string(),
        )
    };

    let submit_label = if busy {
        tr("保存中…", "Saving…")
    } else {
        tr("保存设置", "Save settings")
    };
    let token_placeholder = if token_configured {
        tr(
            "已保存在本机，留空表示不修改",
            "Saved on this device; leave empty to keep it",
        )
    } else {
        tr(
            "ghp_…（需 repo 或 Contents 读写权限）",
            "ghp_… (needs repo or Contents read/write access)",
        )
    };
    let toggle_desc = if current_enabled {
        tr(
            "本机与 GitHub 仓库自动保持同步，以较新的一方为准",
            "Keeps this device and the GitHub repo in sync, newer side wins",
        )
    } else {
        tr(
            "仅使用本地 SQLite，不上传任何数据",
            "Uses local SQLite only; nothing is uploaded",
        )
    };
    let aria_checked = if current_enabled { "true" } else { "false" };

    rsx! {
        div {
            class: "modal-overlay",
            div { class: "modal-backdrop", onclick: move |_| { if !busy { on_close.call(()); } } }

            div { class: "modal-card sync-modal", role: "dialog", aria_label: tr("GitHub 仓库同步", "GitHub repository sync"),
                div { class: "modal-head",
                    div {
                        div { class: "modal-eyebrow", "GITHUB SYNC" }
                        h2 { class: "modal-title", {tr("GitHub 仓库同步", "GitHub repository sync")} }
                    }
                    button {
                        class: "icon-btn modal-close",
                        title: tr("关闭", "Close"),
                        aria_label: tr("关闭", "Close"),
                        onclick: move |_| { if !busy { on_close.call(()); } },
                        Icon { name: "close", size: 18 }
                    }
                }

                form {
                    class: "modal-form",
                    onsubmit: move |event| {
                        event.prevent_default();
                        if busy || running {
                            return;
                        }
                        let want_enabled = enabled();
                        if want_enabled && !(token_configured || !token().trim().is_empty()) {
                            local_error.set(Some(
                                tr(
                                    "启用 GitHub 同步前，请先填写访问令牌",
                                    "Enter an access token before enabling GitHub sync",
                                )
                                .to_string(),
                            ));
                            return;
                        }

                        let mut repo = repository().trim().to_string();
                        for prefix in [
                            "https://github.com/",
                            "http://github.com/",
                            "https://www.github.com/",
                            "github.com/",
                        ] {
                            if let Some(rest) = repo.strip_prefix(prefix) {
                                repo = rest.to_string();
                                break;
                            }
                        }
                        let repo = repo
                            .trim_matches('/')
                            .strip_suffix(".git")
                            .unwrap_or(repo.trim_matches('/'))
                            .to_string();
                        if want_enabled || !repo.is_empty() {
                            let parts: Vec<&str> = repo.split('/').collect();
                            if parts.len() != 2
                                || parts[0].is_empty()
                                || parts[1].is_empty()
                                || parts[0].chars().any(|c| !(c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.')))
                                || parts[1].chars().any(|c| !(c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.')))
                            {
                                local_error.set(Some(
                                    tr(
                                        "请填写仓库，例如 owner/repo",
                                        "Enter a repository such as owner/repo",
                                    )
                                    .to_string(),
                                ));
                                return;
                            }
                        }
                        let current_branch = branch().trim().to_string();
                        if current_branch.contains("..") || current_branch.contains("//") {
                            local_error.set(Some(
                                tr("分支名称格式不正确", "Invalid branch name").to_string(),
                            ));
                            return;
                        }
                        let current_path = path().trim().trim_matches('/').to_string();
                        if current_path.contains("..") {
                            local_error.set(Some(
                                tr("文件路径格式不正确", "Invalid file path").to_string(),
                            ));
                            return;
                        }
                        local_error.set(None);
                        on_save.call(GithubSyncSettingsInput {
                            enabled: want_enabled,
                            token: token().trim().to_string(),
                            repository: repo,
                            branch: current_branch,
                            path: current_path,
                        });
                    },

                    div { class: "sync-toggle-row",
                        div { class: "sync-toggle-copy",
                            div { class: "sync-toggle-title", {tr("使用 GitHub 仓库同步", "Sync with a GitHub repository")} }
                            div { class: "sync-toggle-desc", "{toggle_desc}" }
                        }
                        button {
                            r#type: "button",
                            class: if current_enabled { "sync-switch on" } else { "sync-switch" },
                            role: "switch",
                            aria_checked: "{aria_checked}",
                            aria_label: tr("使用 GitHub 仓库同步", "Sync with a GitHub repository"),
                            disabled: locked,
                            onclick: move |_| {
                                enabled.toggle();
                                local_error.set(None);
                            },
                        }
                    }

                    div { class: "field",
                        label { class: "field-label", r#for: "sync-token", {tr("GitHub 访问令牌", "GitHub access token")} }
                        input {
                            id: "sync-token",
                            class: "text-input",
                            r#type: "password",
                            autocomplete: "off",
                            spellcheck: "false",
                            placeholder: "{token_placeholder}",
                            value: "{current_token}",
                            oninput: move |event| {
                                token.set(event.value());
                                local_error.set(None);
                            },
                        }
                        div { class: "field-note",
                            Icon { name: "shield", size: 13 }
                            span {
                                {tr(
                                    "令牌需要该仓库的 Contents 读写权限（classic token 勾选 repo）。令牌只保存在本机，不会写入 SQLite，也不会随备份上传。",
                                    "The token needs Contents read/write access to the repo (tick repo on a classic token). It stays on this device and is never written to SQLite or uploaded."
                                )}
                            }
                        }
                    }

                    div { class: "field",
                        label { class: "field-label", r#for: "sync-repository", {tr("仓库", "Repository")} }
                        input {
                            id: "sync-repository",
                            class: "text-input",
                            r#type: "text",
                            autocomplete: "off",
                            spellcheck: "false",
                            placeholder: "owner/repo",
                            value: "{current_repository}",
                            oninput: move |event| {
                                repository.set(event.value());
                                local_error.set(None);
                            },
                        }
                        div { class: "field-note",
                            span { {tr(
                                "支持私有仓库；可粘贴 https://github.com/owner/repo 地址。",
                                "Private repositories work too; you can paste https://github.com/owner/repo."
                            )} }
                        }
                    }

                    div { class: "sync-repo-grid",
                        div { class: "field",
                            label { class: "field-label", r#for: "sync-branch", {tr("分支", "Branch")} }
                            input {
                                id: "sync-branch",
                                class: "text-input",
                                r#type: "text",
                                autocomplete: "off",
                                spellcheck: "false",
                                placeholder: "main",
                                value: "{current_branch}",
                                oninput: move |event| {
                                    branch.set(event.value());
                                    local_error.set(None);
                                },
                            }
                        }
                        div { class: "field",
                            label { class: "field-label", r#for: "sync-path", {tr("文件路径", "File path")} }
                            input {
                                id: "sync-path",
                                class: "text-input",
                                r#type: "text",
                                autocomplete: "off",
                                spellcheck: "false",
                                placeholder: "super-todo.db.b64",
                                value: "{current_path}",
                                oninput: move |event| {
                                    path.set(event.value());
                                    local_error.set(None);
                                },
                            }
                        }
                    }

                    div { class: "sync-status-card sync-status-{status_kind}",
                        span { class: "sync-status-icon", Icon { name: status_icon, size: 16 } }
                        div { class: "sync-status-copy",
                            div { class: "sync-status-title", "{status_title}" }
                            div { class: "sync-status-detail", "{status_detail}" }
                            if !saved_repository.is_empty() {
                                div { class: "sync-status-gist", "{saved_repository} · {saved_branch} · {saved_path}" }
                            }
                        }
                    }

                    if let Some(message) = current_error {
                        div { class: "form-error",
                            Icon { name: "alert", size: 15 }
                            span { "{message}" }
                        }
                    }

                    div { class: "modal-foot",
                        span { class: "modal-foot-hint", {tr("这里只保存 GitHub 配置；同步请点击侧栏的「GitHub 同步」按钮", "Saving only updates the GitHub configuration; use the \"GitHub sync\" button in the sidebar to sync")} }
                        div { class: "modal-foot-right",
                            button {
                                r#type: "button",
                                class: "btn-secondary",
                                disabled: busy,
                                onclick: move |_| { if !busy { on_close.call(()); } },
                                {tr("取消", "Cancel")}
                            }
                            button {
                                r#type: "submit",
                                class: "btn-primary",
                                disabled: locked,
                                "{submit_label}"
                            }
                        }
                    }
                }
            }
        }
    }
}
