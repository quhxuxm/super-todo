use dioxus::prelude::*;
use super_todo_core::{GithubSyncConfigView, GithubSyncSettingsInput, GithubSyncTarget};

use crate::components::icons::Icon;
use crate::{date, focus_selector_if_desktop};

/// Settings dialog for optional GitHub backups. A backup can target a private
/// Gist or a single file in a Git repository. The token field is always rendered
/// empty: the backend never sends a saved token back.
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
    let saved_gist_id = config.gist_id.clone();
    let saved_repository = config.repository.clone().unwrap_or_default();
    let saved_branch = config.branch.clone().unwrap_or_else(|| "main".to_string());
    let saved_path = config
        .path
        .clone()
        .unwrap_or_else(|| "super-todo.db.b64".to_string());
    let last_sync_at = config.last_sync_at;
    let last_sync_error = config.last_sync_error.clone();

    let mut enabled = use_signal(|| saved_enabled);
    let mut target = use_signal(|| config.target);
    let mut token = use_signal(String::new);
    let mut gist_id = use_signal(|| saved_gist_id.clone().unwrap_or_default());
    let mut repository = use_signal(|| saved_repository.clone());
    let mut branch = use_signal(|| saved_branch.clone());
    let mut path = use_signal(|| saved_path.clone());
    let mut local_error = use_signal(|| None::<String>);

    use_effect(move || focus_selector_if_desktop("#sync-token"));

    let current_enabled = enabled();
    let current_target = target();
    let current_token = token();
    let current_gist = gist_id();
    let current_repository = repository();
    let current_branch = branch();
    let current_path = path();
    let is_repository = current_target == GithubSyncTarget::Repository;
    let current_error = local_error().or(error);
    let locked = busy || running;

    let (status_kind, status_icon, status_title, status_detail) = if running {
        (
            "running",
            "cloud",
            "正在上传本地 SQLite…".to_string(),
            "请保持应用开启，完成后会自动更新同步状态。".to_string(),
        )
    } else if let Some(message) = last_sync_error.clone() {
        ("error", "alert", "上次同步失败".to_string(), message)
    } else if saved_enabled && last_sync_at.is_some() {
        let when = date::format_sync_time(last_sync_at.unwrap_or_default());
        (
            "ok",
            "check",
            format!("上次同步：{when}"),
            if saved_enabled && config.target == GithubSyncTarget::Repository {
                format!(
                    "本地 SQLite 已备份到 {}/{}。",
                    config.repository.clone().unwrap_or_default(),
                    config.path.clone().unwrap_or_default()
                )
            } else {
                "本地 SQLite 已备份到你的私有 GitHub Gist。".to_string()
            },
        )
    } else if saved_enabled {
        (
            "idle",
            "cloud",
            "已启用，尚未上传".to_string(),
            "点击「保存并同步」立即上传本地 SQLite。".to_string(),
        )
    } else {
        (
            "idle",
            "shield",
            "当前仅保存在本机".to_string(),
            "开启后，每次数据变更都会自动上传 SQLite 备份。".to_string(),
        )
    };

    let submit_label = if busy {
        "保存中…"
    } else if current_enabled {
        "保存并同步"
    } else {
        "保存设置"
    };
    let token_placeholder = if token_configured {
        "已保存在本机，留空表示不修改"
    } else if is_repository {
        "ghp_…（需 repo 或 Contents 读写权限）"
    } else {
        "ghp_…（classic token，勾选 gist 权限）"
    };
    let toggle_desc = if current_enabled {
        "本地 SQLite 会自动备份到 GitHub"
    } else {
        "仅使用本地 SQLite，不上传任何数据"
    };
    let aria_checked = if current_enabled { "true" } else { "false" };

    rsx! {
        div {
            class: "modal-overlay",
            div { class: "modal-backdrop", onclick: move |_| { if !busy { on_close.call(()); } } }

            div { class: "modal-card sync-modal", role: "dialog", aria_label: "GitHub 远程同步",
                div { class: "modal-head",
                    div {
                        div { class: "modal-eyebrow", "GITHUB SYNC" }
                        h2 { class: "modal-title", "GitHub 远程同步" }
                    }
                    button {
                        class: "icon-btn modal-close",
                        title: "关闭",
                        aria_label: "关闭",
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
                            local_error.set(Some("启用 GitHub 同步前，请先填写访问令牌".to_string()));
                            return;
                        }
                        let target_value = target();
                        let gist = gist_id().trim().to_string();
                        if !gist.is_empty() && !gist.chars().all(|c| c.is_ascii_hexdigit()) {
                            local_error.set(Some("Gist ID 格式不正确，应为十六进制字符".to_string()));
                            return;
                        }
                        let repo = repository().trim().to_string();
                        if target_value == GithubSyncTarget::Repository {
                            let parts: Vec<&str> = repo.split('/').collect();
                            if parts.len() != 2
                                || parts[0].is_empty()
                                || parts[1].is_empty()
                            {
                                local_error.set(Some("请填写仓库，例如 owner/repo".to_string()));
                                return;
                            }
                            if branch().trim().contains("..") {
                                local_error.set(Some("分支名称格式不正确".to_string()));
                                return;
                            }
                            if path().trim().contains("..") {
                                local_error.set(Some("文件路径格式不正确".to_string()));
                                return;
                            }
                        }
                        local_error.set(None);
                        on_save.call(GithubSyncSettingsInput {
                            target: target_value,
                            enabled: want_enabled,
                            token: token().trim().to_string(),
                            gist_id: gist,
                            repository: repo,
                            branch: branch().trim().to_string(),
                            path: path().trim().to_string(),
                        });
                    },

                    div { class: "sync-intro",
                        span { class: "sync-intro-icon", Icon { name: "cloud", size: 20 } }
                        p {
                            if is_repository {
                                "开启后，每次本地数据变更都会自动把 SQLite 备份提交到指定仓库文件；仓库可以是私有仓库。"
                            } else {
                                "开启后，每次本地数据变更都会自动把 SQLite 备份上传到你的私有 GitHub Gist；也可以随时在这里保存并立即同步。"
                            }
                        }
                    }

                    div { class: "sync-toggle-row",
                        div { class: "sync-toggle-copy",
                            div { class: "sync-toggle-title", "使用 GitHub 远程同步" }
                            div { class: "sync-toggle-desc", "{toggle_desc}" }
                        }
                        button {
                            r#type: "button",
                            class: if current_enabled { "sync-switch on" } else { "sync-switch" },
                            role: "switch",
                            aria_checked: "{aria_checked}",
                            aria_label: "使用 GitHub 远程同步",
                            disabled: locked,
                            onclick: move |_| {
                                enabled.toggle();
                                local_error.set(None);
                            },
                        }
                    }

                    div { class: "field",
                        div { class: "field-label", "备份位置" }
                        div { class: "sync-target-picker",
                            button {
                                r#type: "button",
                                class: if !is_repository { "sync-target-option active" } else { "sync-target-option" },
                                disabled: locked,
                                onclick: move |_| {
                                    target.set(GithubSyncTarget::Gist);
                                    local_error.set(None);
                                },
                                Icon { name: "cloud", size: 18 }
                                span { class: "sync-target-name", "私有 Gist" }
                                span { class: "sync-target-desc", "自动创建，无需仓库" }
                            }
                            button {
                                r#type: "button",
                                class: if is_repository { "sync-target-option active" } else { "sync-target-option" },
                                disabled: locked,
                                onclick: move |_| {
                                    target.set(GithubSyncTarget::Repository);
                                    local_error.set(None);
                                },
                                Icon { name: "git-branch", size: 18 }
                                span { class: "sync-target-name", "Git 仓库" }
                                span { class: "sync-target-desc", "同步到指定文件" }
                            }
                        }
                    }

                    div { class: "field",
                        label { class: "field-label", r#for: "sync-token", "GitHub 访问令牌" }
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
                                if is_repository {
                                    "令牌需要该仓库的 Contents 读写权限（classic token 勾选 repo）。令牌只保存在本机，不会写入 SQLite，也不会随备份上传。"
                                } else {
                                    "需要 classic Personal Access Token，仅勾选 gist 权限。令牌只保存在本机配置文件中，不会写入 SQLite，也不会随备份上传。"
                                }
                            }
                        }
                    }

                    if !is_repository {
                        div { class: "field",
                            label { class: "field-label", r#for: "sync-gist", "Gist ID（可选）" }
                            input {
                                id: "sync-gist",
                                class: "text-input",
                                r#type: "text",
                                autocomplete: "off",
                                spellcheck: "false",
                                placeholder: "留空：首次同步自动创建私有 Gist",
                                value: "{current_gist}",
                                oninput: move |event| {
                                    gist_id.set(event.value());
                                    local_error.set(None);
                                },
                            }
                            div { class: "field-note",
                                span {
                                    "已有 Gist 时可填写其 ID 复用；留空或清空会在下次同步时新建私有 Gist。"
                                }
                            }
                        }
                    } else {
                        div { class: "field",
                            label { class: "field-label", r#for: "sync-repository", "仓库" }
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
                                span { "支持私有仓库；可粘贴 https://github.com/owner/repo 地址。" }
                            }
                        }
                        div { class: "sync-repo-grid",
                            div { class: "field",
                                label { class: "field-label", r#for: "sync-branch", "分支" }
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
                                label { class: "field-label", r#for: "sync-path", "文件路径" }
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
                    }

                    div { class: "sync-status-card sync-status-{status_kind}",
                        span { class: "sync-status-icon", Icon { name: status_icon, size: 16 } }
                        div { class: "sync-status-copy",
                            div { class: "sync-status-title", "{status_title}" }
                            div { class: "sync-status-detail", "{status_detail}" }
                            if config.target == GithubSyncTarget::Repository {
                                if !saved_repository.is_empty() {
                                    div { class: "sync-status-gist", "{saved_repository} · {saved_branch} · {saved_path}" }
                                }
                            } else if let Some(gist) = saved_gist_id.clone() {
                                div { class: "sync-status-gist", "Gist ID：{gist}" }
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
                        span { class: "modal-foot-hint", "Windows · macOS · Linux 通用" }
                        div { class: "modal-foot-right",
                            button {
                                r#type: "button",
                                class: "btn-secondary",
                                disabled: busy,
                                onclick: move |_| { if !busy { on_close.call(()); } },
                                "取消"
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
