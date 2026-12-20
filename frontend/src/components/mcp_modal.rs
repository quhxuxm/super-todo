use dioxus::prelude::*;
use std::collections::HashMap;

use crate::api::{AiAgentInfo, AiAgentSettings, McpConfigResult, McpStatus};
use crate::components::icons::Icon;
use crate::i18n::{t, t_args, tr};

#[component]
pub fn McpModal(
    status: McpStatus,
    results: Vec<McpConfigResult>,
    busy: bool,
    agents: Vec<AiAgentInfo>,
    agent_detecting: bool,
    agent_settings: AiAgentSettings,
    agent_saving: bool,
    agent_error: Option<String>,
    models: HashMap<String, Vec<String>>,
    models_loading: bool,
    on_start: EventHandler<()>,
    on_stop: EventHandler<()>,
    on_detect_agents: EventHandler<()>,
    on_save_agent: EventHandler<AiAgentSettings>,
    on_close: EventHandler<()>,
) -> Element {
    let mut agent_enabled = use_signal(|| agent_settings.enabled);
    let mut selected_agent = use_signal(|| agent_settings.agent.clone());
    let mut selected_model = use_signal(|| agent_settings.model.clone());
    let mut active_tab = use_signal(|| 0usize);
    let mut model_open = use_signal(|| false);
    let mut model_menu_style = use_signal(String::new);

    let available_count = agents.iter().filter(|agent| agent.available).count();
    let default_agent = agents
        .iter()
        .find(|agent| agent.available)
        .map(|agent| agent.id.clone())
        .unwrap_or_else(|| "codex".to_string());
    let selected_value = selected_agent();
    let effective_selected = if selected_value.trim().is_empty() {
        default_agent
    } else {
        selected_value
    };
    let agent_checked = agent_enabled();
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

    let current_models = models.get(&effective_selected).cloned().unwrap_or_default();
    let current_models_for_menu = current_models.clone();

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
            const maxH = Math.max(120, Math.min(260, room - 12));
            return {
                top: openUp ? null : rect.bottom + 4,
                bottom: openUp ? (window.innerHeight - rect.top + 4) : null,
                left: rect.left,
                width: rect.width,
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
                    style.push_str(&format!("top:{top:.0}px;"));
                } else if let Some(bottom) = pos.get("bottom").and_then(|v| v.as_f64()) {
                    style.push_str(&format!("bottom:{bottom:.0}px;"));
                }
            }
            model_menu_style.set(style);
        });
    };

    rsx! {
        div { class: "modal-overlay theme-modal-overlay", role: "presentation",
            div { class: "modal-backdrop", onclick: move |_| on_close.call(()) }
            div {
                class: "modal-card theme-modal mcp-modal",
                role: "dialog",
                aria_modal: "true",
                aria_label: tr("AI Agent 接入设置", "AI Agent integration"),
                div { class: "modal-head",
                    h2 { class: "modal-title", {tr("AI Agent 接入", "AI Agent integration")} }
                    button {
                        class: "icon-btn modal-close",
                        title: tr("关闭", "Close"),
                        aria_label: tr("关闭 AI Agent 接入设置", "Close AI Agent integration"),
                        onclick: move |_| on_close.call(()),
                        Icon { name: "close", size: 17 }
                    }
                }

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
                            "启动内置 MCP 服务并写入 codex、opencode、workbuddy 的配置，方便它们通过 AI 管理项目与任务。桌面端不会在启动时自动启动该服务，由你在这里控制。",
                            "Start the built-in MCP server and register it with codex, opencode and workbuddy so they can manage projects and tasks. The app never starts it automatically; you control it here."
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
                                tr("处理中…", "Working…")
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
                                onclick: move |_| agent_enabled.toggle(),
                            }
                        }

                        div { class: "mcp-agent-tabs", role: "tablist",
                            aria_label: t("mcp.agent.use"),
                            for agent in agents.iter() {
                                {
                                    let id = agent.id.clone();
                                    let is_active = id == effective_selected;
                                    let available = agent.available;
                                    let tab_class = if is_active {
                                        "edit-tab active"
                                    } else if available {
                                        "edit-tab"
                                    } else {
                                        "edit-tab unavailable"
                                    };
                                    let select_id = id.clone();
                                    rsx! {
                                        button {
                                            key: "agent-tab-{id}",
                                            r#type: "button",
                                            role: "tab",
                                            class: "{tab_class}",
                                            aria_selected: if is_active { "true" } else { "false" },
                                            disabled: !available || agent_saving,
                                            onclick: move |_| {
                                                if available {
                                                    selected_agent.set(select_id.clone());
                                                    selected_model.set(String::new());
                                                    model_open.set(false);
                                                }
                                            },
                                            span { {agent.name.clone()} }
                                            if !available {
                                                span { class: "mcp-agent-tab-off", {t("mcp.agent.unavailable")} }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                        div { class: "mcp-agent-tab-tools",
                            p { class: "field-note",
                                {t_args("mcp.agent.detected", &[available_count.to_string()])}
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
                                    span { class: "mcp-model-value",
                                        if selected_model().is_empty() {
                                            {t("mcp.agent.model_default")}
                                        } else {
                                            "{selected_model()}"
                                        }
                                    }
                                    Icon { name: "chevron-down", size: 14 }
                                }
                                if current_models.is_empty() && !models_loading && !model_open() {
                                    p { class: "field-note", {t("mcp.agent.model_empty")} }
                                }
                                p { class: "field-note", {t("mcp.agent.model_hint")} }
                            }
                            p { class: "field-note", {t("mcp.agent.auth_hint")} }
                        }

                        div { class: "mcp-agent-actions",
                            {
                                let save_agent = effective_selected.clone();
                                rsx! {
                            button {
                                r#type: "button",
                                class: "btn-primary",
                                disabled: agent_saving,
                                onclick: move |_| {
                                    if agent_saving {
                                        return;
                                    }
                                    on_save_agent.call(AiAgentSettings {
                                        enabled: agent_enabled(),
                                        agent: save_agent.clone(),
                                        model: selected_model(),
                                    });
                                },
                                if agent_saving {
                                    {t("mcp.agent.saving")}
                                } else {
                                    {t("mcp.agent.save")}
                                }
                            }
                                }
                            }
                        }
                    }
                }
            }
            if model_open() {
                div { class: "mcp-model-backdrop", onclick: move |_| model_open.set(false) }
                div { class: "mcp-model-menu", style: model_menu_style(),
                    button {
                        r#type: "button",
                        class: if selected_model().is_empty() { "mcp-model-option active" } else { "mcp-model-option" },
                        onclick: move |_| {
                            selected_model.set(String::new());
                            model_open.set(false);
                        },
                        span { class: "mcp-model-check-space" }
                        span { {t("mcp.agent.model_default")} }
                    }
                    for model in current_models_for_menu.iter() {
                        {
                            let model_id = model.clone();
                            let active = selected_model() == model.as_str();
                            rsx! {
                                button {
                                    key: "{effective_selected}-{model}",
                                    r#type: "button",
                                    class: if active { "mcp-model-option active" } else { "mcp-model-option" },
                                    onclick: move |_| {
                                        selected_model.set(model_id.clone());
                                        model_open.set(false);
                                    },
                                    if active {
                                        Icon { name: "check", size: 12 }
                                    } else {
                                        span { class: "mcp-model-check-space" }
                                    }
                                    span { "{model}" }
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}
