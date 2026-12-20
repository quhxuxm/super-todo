use dioxus::prelude::*;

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
    on_start: EventHandler<()>,
    on_stop: EventHandler<()>,
    on_detect_agents: EventHandler<()>,
    on_save_agent: EventHandler<AiAgentSettings>,
    on_close: EventHandler<()>,
) -> Element {
    let mut agent_enabled = use_signal(|| agent_settings.enabled);
    let mut selected_agent = use_signal(|| agent_settings.agent.clone());
    let available_count = agents.iter().filter(|agent| agent.available).count();
    let default_agent = agents
        .iter()
        .find(|agent| agent.available)
        .map(|agent| agent.id.clone())
        .unwrap_or_default();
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

                    div { class: "mcp-agent-picker",
                        div { class: "mcp-agent-picker-head",
                            span { class: "field-label", {t("mcp.agent.use")} }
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
                        if agents.is_empty() {
                            if agent_detecting {
                                p { class: "mcp-agent-detected", {t("mcp.agent.detecting")} }
                            } else {
                                div { class: "mcp-agent-empty",
                                    div { class: "mcp-agent-empty-title", {t("mcp.agent.none_title")} }
                                    p { {t("mcp.agent.none_desc")} }
                                }
                            }
                        } else {
                            if available_count > 0 {
                                p { class: "mcp-agent-detected",
                                    {t_args("mcp.agent.detected", &[available_count.to_string()])}
                                }
                            }
                            div { class: "ai-agent-options",
                                for agent in agents.iter() {
                                    {
                                        let id = agent.id.clone();
                                        let active = available_count > 0 && effective_selected == id;
                                        let available = agent.available;
                                        let card_class = if active {
                                            "ai-agent-option active"
                                        } else if available {
                                            "ai-agent-option"
                                        } else {
                                            "ai-agent-option unavailable"
                                        };
                                        let select_id = id.clone();
                                        rsx! {
                                            button {
                                                key: "ai-agent-{agent.id}",
                                                r#type: "button",
                                                class: "{card_class}",
                                                disabled: !available || agent_saving,
                                                onclick: move |_| {
                                                    if available {
                                                        selected_agent.set(select_id.clone());
                                                    }
                                                },
                                                span { class: "ai-agent-radio", aria_hidden: "true" }
                                                div { class: "ai-agent-copy",
                                                    div { class: "ai-agent-name-row",
                                                        span { class: "ai-agent-name", "{agent.name}" }
                                                        span { class: if available { "ai-agent-state available" } else { "ai-agent-state" },
                                                            if available { {t("mcp.agent.available")} } else { {t("mcp.agent.unavailable")} }
                                                        }
                                                    }
                                                    if let Some(path) = agent.path.as_ref() {
                                                        div { class: "ai-agent-path", "{path}" }
                                                    }
                                                }
                                                if active {
                                                    Icon { name: "check", size: 14 }
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                            if available_count == 0 {
                                div { class: "mcp-agent-empty",
                                    div { class: "mcp-agent-empty-title", {t("mcp.agent.none_title")} }
                                    p { {t("mcp.agent.none_desc")} }
                                }
                            } else {
                                p { class: "field-note", {t("mcp.agent.selected_hint")} }
                                p { class: "field-note", {t("mcp.agent.auth_hint")} }
                            }
                        }
                    }

                    div { class: "mcp-agent-actions",
                        button {
                            r#type: "button",
                            class: "btn-secondary",
                            disabled: agent_saving,
                            onclick: move |_| {
                                if agent_saving {
                                    return;
                                }
                                on_save_agent.call(AiAgentSettings {
                                    enabled: agent_enabled(),
                                    agent: effective_selected.clone(),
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

                p { class: "mcp-footnote",
                    {tr(
                        "支持 Windows、macOS、Linux 的默认配置路径，不会覆盖其他配置；缺失的配置文件会自动创建。也可按 docs/MCP.md 手动配置。",
                        "Supports the default config paths on Windows, macOS and Linux, preserves other settings, and creates missing config files. See docs/MCP.md for manual setup."
                    )}
                }
            }
        }
    }
}
