use dioxus::prelude::*;

use crate::api::{McpConfigResult, McpStatus};
use crate::components::icons::Icon;
use crate::i18n::tr;

#[component]
pub fn McpModal(
    status: McpStatus,
    results: Vec<McpConfigResult>,
    busy: bool,
    on_start: EventHandler<()>,
    on_stop: EventHandler<()>,
    on_close: EventHandler<()>,
) -> Element {
    let endpoint = if status.url.is_empty() {
        tr("未启动", "Not running").to_string()
    } else {
        status.url.clone()
    };
    let state = if status.enabled {
        tr("运行中", "Running").to_string()
    } else {
        tr("未启动", "Not running").to_string()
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
                        "启动内置 MCP 服务并写入已安装 AI agent 的配置，让 codex、opencode、workbuddy 等通过 AI 管理项目与任务。桌面端不会在启动时自动启动该服务，由你在这里控制。",
                        "Start the built-in MCP server and register it with installed AI agents (codex, opencode, workbuddy) so they can manage projects and tasks. The app never starts it automatically; you control it here."
                    )}
                }

                div { class: "mcp-status-row",
                    span { class: "mcp-status-label", {tr("服务状态", "Server status")} }
                    span { class: "mcp-status-value", "{state} · {endpoint}" }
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
                                let status_label = if result.changed {
                                    tr("已写入", "configured")
                                } else {
                                    tr("已存在或跳过", "already configured / skipped")
                                };
                                rsx! {
                                    div { class: "mcp-result-row",
                                        span { class: "mcp-result-agent", "{result.agent}" }
                                        span { class: "mcp-result-detail",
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
                        "仅修改已存在的 agent 配置文件，不会覆盖其他配置，也不会重复写入。也可按 docs/MCP.md 手动配置。",
                        "Only existing agent config files are modified; other settings are preserved and entries are not duplicated. See docs/MCP.md for manual setup."
                    )}
                }
            }
        }
    }
}
