use dioxus::prelude::*;
use std::collections::HashMap;

use crate::api::{AiAgentInfo, AiModelOption, McpConfigResult, McpStatus};
use crate::components::icons::Icon;
use crate::components::settings_draft::SettingsDrafts;
use crate::i18n::{t, t_args, tr};

/// Show a search box once the agent list grows past this many entries.
const AGENT_SEARCH_THRESHOLD: usize = 6;

#[component]
pub fn McpModal(
    status: McpStatus,
    results: Vec<McpConfigResult>,
    busy: bool,
    agents: Vec<AiAgentInfo>,
    agent_detecting: bool,
    agent_installing: Option<String>,
    agent_saving: bool,
    agent_error: Option<String>,
    models: HashMap<String, Vec<AiModelOption>>,
    models_loading: bool,
    mut drafts: Signal<SettingsDrafts>,
    on_start: EventHandler<()>,
    on_stop: EventHandler<()>,
    on_detect_agents: EventHandler<()>,
    on_install_agent: EventHandler<String>,
    on_edit: EventHandler<()>,
) -> Element {
    let mut active_tab = use_signal(|| 0usize);
    let mut model_open = use_signal(|| false);
    let mut model_menu_style = use_signal(String::new);
    let mut agent_search = use_signal(String::new);

    let agent_settings = drafts().agent;
    let available_count = agents.iter().filter(|agent| agent.available).count();
    let default_agent = agents
        .iter()
        .find(|agent| agent.available)
        .map(|agent| agent.id.clone())
        .unwrap_or_else(|| "codex".to_string());
    let selected_value = agent_settings.agent.clone();
    // A saved id may no longer exist (e.g. an agent removed in a later build),
    // which would leave no row selected. Fall back to the default in that case.
    let effective_selected = if selected_value.trim().is_empty()
        || !agents.iter().any(|agent| agent.id == selected_value)
    {
        default_agent
    } else {
        selected_value
    };
    let agent_checked = agent_settings.enabled;
    let show_agent_search = agents.len() > AGENT_SEARCH_THRESHOLD;
    let search_query = agent_search();
    let search_needle = if show_agent_search {
        search_query.trim().to_lowercase()
    } else {
        String::new()
    };
    let mut visible_agents: Vec<&AiAgentInfo> = agents
        .iter()
        .filter(|agent| {
            search_needle.is_empty()
                || agent.name.to_lowercase().contains(&search_needle)
                || agent.id.to_lowercase().contains(&search_needle)
        })
        .collect();
    visible_agents.sort_by_key(|agent| !agent.available);
    let visible_available_count = visible_agents
        .iter()
        .filter(|agent| agent.available)
        .count();
    let visible_agent_count = visible_agents.len();
    let state = if status.enabled {
        tr("运行中", "Running").to_string()
    } else {
        tr("未启动", "Not running").to_string()
    };
    let status_value = if status.url.is_empty() {
        state
    } else {
        format!("{state} · {}", status.url)
    };

    let selected_model = agent_settings.model.clone();
    let current_models = models.get(&effective_selected).cloned().unwrap_or_default();
    let current_models_for_menu = current_models.clone();
    let selected_model_label = {
        let id = selected_model.clone();
        if id.is_empty() {
            t("mcp.agent.model_default").to_string()
        } else {
            current_models
                .iter()
                .find(|option| option.id == id)
                .map(|option| option.name.clone())
                .unwrap_or(id)
        }
    };

    let toggle_model_menu = move |_| {
        if model_open() {
            model_open.set(false);
            return;
        }
        model_open.set(true);
        let eval = document::eval(
            r#"
            const el = document.querySelector('.mcp-model-trigger');
            if (!el) { return null; }
            const rect = el.getBoundingClientRect();
            const below = window.innerHeight - rect.bottom;
            const above = rect.top;
            const openUp = below < 280 && above > below;
            const room = openUp ? above : below;
            const maxH = Math.max(80, Math.min(260, room - 12));
            const width = Math.min(rect.width, window.innerWidth - 16);
            const left = Math.max(8, Math.min(rect.left, window.innerWidth - width - 8));
            return {
                top: openUp ? null : rect.bottom + 4,
                bottom: openUp ? (window.innerHeight - rect.top + 4) : null,
                left: left,
                width: width,
                maxH: maxH
            };
            "#,
        );
        spawn(async move {
            let mut style = "left:0;top:0;width:240px;max-height:260px;".to_string();
            if let Ok(pos) = eval.join::<serde_json::Value>().await {
                let left = pos.get("left").and_then(|v| v.as_f64()).unwrap_or(0.0);
                let width = pos.get("width").and_then(|v| v.as_f64()).unwrap_or(240.0);
                let max_h = pos.get("maxH").and_then(|v| v.as_f64()).unwrap_or(260.0);
                style = format!("left:{left:.0}px;width:{width:.0}px;max-height:{max_h:.0}px;");
                if let Some(top) = pos.get("top").and_then(|v| v.as_f64()) {
                    style.push_str(&format!("top:{top:.0}px;bottom:auto;"));
                } else if let Some(bottom) = pos.get("bottom").and_then(|v| v.as_f64()) {
                    style.push_str(&format!("bottom:{bottom:.0}px;top:auto;"));
                }
            }
            model_menu_style.set(style);
        });
    };

    rsx! {
        div { class: "settings-tab-content mcp-modal",
                div { class: "edit-tabs", role: "tablist", aria_label: t("mcp.tabs.aria"),
                    button {
                        r#type: "button",
                        role: "tab",
                        class: if active_tab() == 0 { "edit-tab active" } else { "edit-tab" },
                        aria_selected: if active_tab() == 0 { "true" } else { "false" },
                        onclick: move |_| active_tab.set(0),
                        Icon { name: "settings", size: 14 }
                        span { {t("mcp.tab.mcp")} }
                    }
                    button {
                        r#type: "button",
                        role: "tab",
                        class: if active_tab() == 1 { "edit-tab active" } else { "edit-tab" },
                        aria_selected: if active_tab() == 1 { "true" } else { "false" },
                        onclick: move |_| active_tab.set(1),
                        Icon { name: "sparkle", size: 14 }
                        span { {t("mcp.tab.auto")} }
                    }
                }

                if active_tab() == 0 {
                    p { class: "theme-intro",
                        {tr(
                            "桌面端启动时会自动运行内置 MCP 服务，并把端点写入 codex、opencode、workbuddy 的配置，方便它们通过 AI 管理项目与任务；这里可以重新写入配置或临时停止服务。",
                            "The built-in MCP server and agent registrations start automatically when the desktop app launches. Use this panel to reconfigure codex, opencode and workbuddy, or to stop the server temporarily."
                        )}
                    }

                    div { class: "mcp-status-row",
                        span { class: "mcp-status-label", {tr("服务状态", "Server status")} }
                        span { class: "mcp-status-value", "{status_value}" }
                    }

                    div { class: "mcp-actions",
                        button {
                            class: "btn-primary",
                            r#type: "button",
                            disabled: busy,
                            onclick: move |_| on_start.call(()),
                            {if busy {
                                if status.enabled {
                                    tr("配置中…", "Configuring…")
                                } else {
                                    tr("启动并配置中…", "Starting & configuring…")
                                }
                            } else if status.enabled {
                                tr("重新配置 Agent", "Reconfigure agents")
                            } else {
                                tr("启动并配置 Agent", "Start & configure agents")
                            }}
                        }
                        if status.enabled {
                            button {
                                class: "btn-secondary",
                                r#type: "button",
                                disabled: busy,
                                onclick: move |_| on_stop.call(()),
                                {tr("停止 MCP 服务", "Stop MCP server")}
                            }
                        }
                    }

                    if !results.is_empty() {
                        div { class: "mcp-results",
                            div { class: "mcp-results-title", {tr("配置结果", "Configuration results")} }
                            for result in &results {
                                {
                                    let (status_label, detail_class) = if let Some(error) = &result.error {
                                        (
                                            format!("{}: {error}", tr("写入失败", "Failed")),
                                            "mcp-result-detail mcp-result-error",
                                        )
                                    } else if result.changed {
                                        (
                                            tr("已写入", "configured").to_string(),
                                            "mcp-result-detail",
                                        )
                                    } else {
                                        (
                                            tr("已存在", "already configured").to_string(),
                                            "mcp-result-detail",
                                        )
                                    };
                                    rsx! {
                                        div { class: "mcp-result-row",
                                            span { class: "mcp-result-agent", "{result.agent}" }
                                            span { class: "{detail_class}",
                                                "{status_label} · {result.path}"
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                    p { class: "mcp-footnote",
                        {tr(
                            "支持 Windows、macOS、Linux 的默认配置路径，不会覆盖其他配置；缺失的配置文件会自动创建。也可按 docs/MCP.md 手动配置。",
                            "Supports the default config paths on Windows, macOS and Linux, preserves other settings, and creates missing config files. See docs/MCP.md for manual setup."
                        )}
                    }
                }

                if active_tab() == 1 {
                    div { class: "mcp-agent-section",
                        div { class: "mcp-agent-title", {t("mcp.agent.title")} }
                        p { class: "mcp-agent-intro", {t("mcp.agent.intro")} }
                        if let Some(message) = agent_error.as_ref() {
                            p { class: "update-error", role: "alert", "{message}" }
                        }
                        div { class: "sync-toggle-row",
                            div { class: "sync-toggle-copy",
                                div { class: "sync-toggle-title", {t("mcp.agent.enable")} }
                                div { class: "sync-toggle-desc", {t("mcp.agent.enable_desc")} }
                            }
                            button {
                                r#type: "button",
                                class: if agent_checked { "sync-switch on" } else { "sync-switch" },
                                role: "switch",
                                aria_checked: if agent_checked { "true" } else { "false" },
                                aria_label: t("mcp.agent.enable"),
                                disabled: agent_saving,
                                onclick: move |_| {
                                    let mut next = drafts();
                                    next.agent.enabled = !next.agent.enabled;
                                    drafts.set(next);
                                    on_edit.call(());
                                },
                            }
                        }

                        if show_agent_search {
                            div {
                                class: if search_query.is_empty() { "agent-search" } else { "agent-search has-value" },
                                span { class: "agent-search-icon", Icon { name: "search", size: 14 } }
                                input {
                                    r#type: "text",
                                    id: "mcp-agent-search",
                                    class: "agent-search-input",
                                    placeholder: t("mcp.agent.search_placeholder"),
                                    aria_label: t("mcp.agent.search_placeholder"),
                                    value: "{search_query}",
                                    oninput: move |event| agent_search.set(event.value()),
                                }
                                if !search_query.is_empty() {
                                    button {
                                        r#type: "button",
                                        class: "agent-search-clear",
                                        aria_label: t("mcp.agent.search_clear"),
                                        onclick: move |_| {
                                            agent_search.set(String::new());
                                            let _ = document::eval(
                                                "document.getElementById('mcp-agent-search')?.focus();",
                                            );
                                        },
                                        Icon { name: "close", size: 12 }
                                    }
                                }
                            }
                        }

                        div { class: "mcp-agent-list", role: "radiogroup",
                            aria_label: t("mcp.agent.use"),
                            for agent in visible_agents.iter() {
                                {
                                    let id = agent.id.clone();
                                    let is_active = id == effective_selected;
                                    let available = agent.available;
                                    let item_class = if is_active {
                                        "ai-agent-option active"
                                    } else if available {
                                        "ai-agent-option"
                                    } else {
                                        "ai-agent-option unavailable"
                                    };
                                    let select_id = id.clone();
                                    let scroll_id = id.clone();
                                    rsx! {
                                        button {
                                            key: "agent-option-{id}",
                                            r#type: "button",
                                            role: "radio",
                                            class: "{item_class}",
                                            "data-agent-id": "{id}",
                                            aria_checked: if is_active { "true" } else { "false" },
                                            disabled: !available || agent_saving,
                                            onclick: move |_| {
                                                if available {
                                                    let mut next = drafts();
                                                    next.agent.agent = select_id.clone();
                                                    next.agent.model = String::new();
                                                    drafts.set(next);
                                                    on_edit.call(());
                                                    model_open.set(false);
                                                    let _ = document::eval(&format!(
                                                        "document.querySelector('[data-agent-id=\"{scroll_id}\"]')?.scrollIntoView({{block:'nearest'}});"
                                                    ));
                                                }
                                            },
                                            span { class: "ai-agent-radio", aria_hidden: "true" }
                                            span { class: "ai-agent-copy",
                                                span { class: "ai-agent-name-row",
                                                    span { class: "ai-agent-name", {agent.name.clone()} }
                                                    if available {
                                                        span { class: "ai-agent-state available", {t("mcp.agent.available")} }
                                                    } else {
                                                        span { class: "ai-agent-state", {t("mcp.agent.unavailable")} }
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                        if show_agent_search && visible_agents.is_empty() {
                            div { class: "agent-search-empty",
                                div { class: "mcp-agent-empty-title", {t("mcp.agent.search_empty")} }
                            }
                        }
                        div { class: "mcp-agent-tab-tools",
                            p { class: "field-note",
                                if search_needle.is_empty() {
                                    {t_args("mcp.agent.detected", &[available_count.to_string()])}
                                } else {
                                    {t_args(
                                        "mcp.agent.search_matched",
                                        &[
                                            visible_agent_count.to_string(),
                                            visible_available_count.to_string(),
                                        ],
                                    )}
                                }
                            }
                            button {
                                r#type: "button",
                                class: "ai-link-btn",
                                disabled: agent_detecting,
                                onclick: move |_| on_detect_agents.call(()),
                                if agent_detecting {
                                    {t("mcp.agent.detecting")}
                                } else {
                                    {t("mcp.agent.redetect")}
                                }
                            }
                        }

                        if available_count == 0 {
                            div { class: "mcp-agent-empty",
                                div { class: "mcp-agent-empty-title", {t("mcp.agent.none_title")} }
                                p { {t("mcp.agent.install_hint")} }
                                div { class: "mcp-agent-install-actions",
                                    for agent in agents.iter() {
                                        {
                                            let id = agent.id.clone();
                                            let name = agent.name.clone();
                                            let installing = agent_installing.as_deref() == Some(id.as_str());
                                            let label = if installing {
                                                t("mcp.agent.installing")
                                            } else {
                                                t("mcp.agent.install")
                                            };
                                            rsx! {
                                                button {
                                                    key: "install-agent-{id}",
                                                    r#type: "button",
                                                    class: "mcp-agent-install-btn",
                                                    disabled: agent_installing.is_some(),
                                                    onclick: move |_| on_install_agent.call(id.clone()),
                                                    "{name} · {label}"
                                                }
                                            }
                                        }
                                    }
                                }
                                p { {t("mcp.agent.none_desc")} }
                            }
                        } else {
                            div { class: "mcp-model-field",
                                div { class: "mcp-model-head",
                                    span { class: "field-label", {t("mcp.agent.model")} }
                                    if models_loading {
                                        span { class: "mcp-model-loading", {t("mcp.agent.model_loading")} }
                                    }
                                }
                                button {
                                    r#type: "button",
                                    class: "mcp-model-trigger",
                                    disabled: agent_saving,
                                    onclick: toggle_model_menu,
                                    span { class: "mcp-model-value", "{selected_model_label}" }
                                    Icon { name: "chevron-down", size: 14 }
                                }
                                if current_models.is_empty() && !models_loading && !model_open() {
                                    p { class: "field-note", {t("mcp.agent.model_empty")} }
                                }
                                p { class: "field-note", {t("mcp.agent.model_hint")} }
                            }
                            p { class: "field-note", {t("mcp.agent.auth_hint")} }
                        }

                    }
                }
            if model_open() {
                div { class: "mcp-model-backdrop", onclick: move |_| model_open.set(false) }
                div { class: "mcp-model-menu", style: model_menu_style(),
                    button {
                        r#type: "button",
                        class: if selected_model.is_empty() { "mcp-model-option active" } else { "mcp-model-option" },
                        onclick: {
                            let effective_selected = effective_selected.clone();
                            move |_| {
                                let mut next = drafts();
                                next.agent.agent = effective_selected.clone();
                                next.agent.model = String::new();
                                drafts.set(next);
                                on_edit.call(());
                                model_open.set(false);
                            }
                        },
                        span { class: "mcp-model-check-space" }
                        span { {t("mcp.agent.model_default")} }
                    }
                    for model in current_models_for_menu.iter() {
                        {
                            let model_id = model.id.clone();
                            let active = selected_model == model.id;
                            let credits = model.credits.clone();
                            rsx! {
                                button {
                                    key: "{effective_selected}-{model_id}",
                                    r#type: "button",
                                    class: if active { "mcp-model-option active" } else { "mcp-model-option" },
                                    onclick: {
                                        let effective_selected = effective_selected.clone();
                                        move |_| {
                                            let mut next = drafts();
                                            next.agent.agent = effective_selected.clone();
                                            next.agent.model = model_id.clone();
                                            drafts.set(next);
                                            on_edit.call(());
                                            model_open.set(false);
                                        }
                                    },
                                    if active {
                                        Icon { name: "check", size: 12 }
                                    } else {
                                        span { class: "mcp-model-check-space" }
                                    }
                                    span { class: "mcp-model-option-name", "{model.name}" }
                                    if let Some(credits) = credits {
                                        span { class: "mcp-model-credits", "{credits}" }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}
