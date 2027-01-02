use dioxus::prelude::*;
use std::collections::HashMap;

use crate::api::{AiAgentInfo, AiAgentModels, McpConfigResult, McpStatus};
use crate::components::icons::Icon;
use crate::components::settings_draft::SettingsDrafts;
use crate::i18n::{t, t_args, tf, tr};

#[component]
pub fn McpModal(
    status: McpStatus,
    results: Vec<McpConfigResult>,
    busy: bool,
    agents: Vec<AiAgentInfo>,
    agent_detecting: bool,
    agent_installing: Option<String>,
    agent_uninstalling: Option<String>,
    agent_saving: bool,
    agent_error: Option<String>,
    models: HashMap<String, AiAgentModels>,
    models_loading: bool,
    mut drafts: Signal<SettingsDrafts>,
    on_start: EventHandler<()>,
    on_stop: EventHandler<()>,
    on_detect_agents: EventHandler<()>,
    on_install_agent: EventHandler<String>,
    on_uninstall_agent: EventHandler<String>,
    on_open_cli: EventHandler<String>,
    on_save_agent: EventHandler<crate::api::AiAgentSettings>,
    on_edit: EventHandler<()>,
) -> Element {
    let mut active_tab = use_signal(|| 0usize);
    let mut model_open = use_signal(|| false);
    let mut uninstall_confirm = use_signal(|| None::<String>);
    let mut model_menu_style = use_signal(String::new);
    let mut agent_search = use_signal(String::new);
    let mut agent_filter = use_signal(|| 0usize);
    let mut details_agent = use_signal(String::new);

    let agent_settings = drafts().agent;
    let available_count = agents.iter().filter(|agent| agent.available).count();
    let default_agent = agents
        .iter()
        .find(|agent| agent.available)
        .map(|agent| agent.id.clone())
        .unwrap_or_else(|| "opencode".to_string());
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
    let search_query = agent_search();
    let search_needle = search_query.trim().to_lowercase();
    let filter = agent_filter();
    let mut visible_agents: Vec<&AiAgentInfo> = agents
        .iter()
        .filter(|agent| match filter {
            1 => agent.available,
            2 => agent.adapter,
            _ => true,
        })
        .filter(|agent| {
            search_needle.is_empty()
                || agent.name.to_lowercase().contains(&search_needle)
                || agent.id.to_lowercase().contains(&search_needle)
                || agent.launch_command.to_lowercase().contains(&search_needle)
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

    let inspected_id = {
        let requested = details_agent();
        if requested.is_empty() || !agents.iter().any(|agent| agent.id == requested) {
            effective_selected.clone()
        } else {
            requested
        }
    };
    let inspected = agents.iter().find(|agent| agent.id == inspected_id);

    let selected_model = agent_settings.model.clone();
    let current_entry = models.get(&effective_selected).cloned().unwrap_or_default();
    let current_models = current_entry.models.clone();
    let model_error = current_entry.error.clone();
    let model_needs_auth = current_entry.needs_auth;
    let current_models_for_menu = current_models.clone();
    let selected_model_credits = current_models
        .iter()
        .find(|option| option.id == selected_model)
        .and_then(|option| option.credits.clone());
    let has_model_credits = current_models.iter().any(|option| option.credits.is_some());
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

    let root_class = if active_tab() == 0 {
        "settings-tab-content mcp-modal"
    } else {
        "settings-tab-content mcp-modal mcp-agent-mode"
    };

    rsx! {
        div { class: "{root_class}",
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
                    button {
                        r#type: "button",
                        role: "tab",
                        class: if active_tab() == 2 { "edit-tab active" } else { "edit-tab" },
                        aria_selected: if active_tab() == 2 { "true" } else { "false" },
                        onclick: move |_| active_tab.set(2),
                        Icon { name: "notes", size: 14 }
                        span { {t("mcp.tab.context")} }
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
                    div { class: "mcp-agent-page",
                        div { class: "mcp-agent-head",
                            div { class: "mcp-agent-head-copy",
                                h3 { class: "mcp-agent-title", {t("mcp.agent.title")} }
                                p { class: "mcp-agent-intro", {t("mcp.agent.intro")} }
                            }
                            div { class: "mcp-agent-enable",
                                span { class: "mcp-agent-enable-label", {t("mcp.agent.enable")} }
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
                        }
                        if let Some(message) = agent_error.as_ref() {
                            p { class: "update-error mcp-agent-error", role: "alert", "{message}" }
                        }
                        if available_count == 0 {
                            div { class: "mcp-agent-empty mcp-agent-empty-banner",
                                div { class: "mcp-agent-empty-title", {t("mcp.agent.none_title")} }
                                p { {tr(
                                    "从 ACP 官方清单中选择任意 Agent，即可查看对应的启动命令、安装命令与配置方法。",
                                    "Pick any agent from the official ACP directory to see its launch command, install command and setup steps."
                                )} }
                                if agent_installing.is_some() {
                                    p { class: "field-note", {t("mcp.agent.installing")} }
                                }
                            }
                        }

                        div { class: "mcp-agent-toolbar",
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

                            div { class: "mcp-agent-filters", role: "tablist",
                                for (index, (zh, en)) in [
                                    (tr("全部", "All"), ""),
                                    (tr("已安装", "Installed"), ""),
                                    (tr("需适配器", "Adapter"), ""),
                                ].into_iter().enumerate() {
                                    {
                                        let label = if index == 0 {
                                            format!("{} ({})", zh, agents.len())
                                        } else if index == 1 {
                                            format!("{} ({})", zh, available_count)
                                        } else {
                                            format!("{} ({})", zh, agents.iter().filter(|a| a.adapter).count())
                                        };
                                        let en_label = if index == 0 {
                                            format!("{} ({})", en, agents.len())
                                        } else if index == 1 {
                                            format!("{} ({})", en, available_count)
                                        } else {
                                            format!("{} ({})", en, agents.iter().filter(|a| a.adapter).count())
                                        };
                                        rsx! {
                                            button {
                                                key: "agent-filter-{index}",
                                                r#type: "button",
                                                role: "tab",
                                                class: if filter == index { "agent-filter-chip active" } else { "agent-filter-chip" },
                                                aria_selected: if filter == index { "true" } else { "false" },
                                                onclick: move |_| agent_filter.set(index),
                                                {tf(label, en_label)}
                                            }
                                        }
                                    }
                                }
                            }

                            button {
                                r#type: "button",
                                class: "mcp-agent-redetect",
                                disabled: agent_detecting,
                                onclick: move |_| on_detect_agents.call(()),
                                Icon { name: "repeat", size: 13 }
                                if agent_detecting {
                                    {t("mcp.agent.detecting")}
                                } else {
                                    {t("mcp.agent.redetect")}
                                }
                            }
                        }

                        div { class: "mcp-agent-workspace",
                            div { class: "mcp-agent-list", role: "radiogroup",
                                aria_label: t("mcp.agent.use"),
                                if visible_agents.is_empty() {
                                    div { class: "mcp-agent-list-empty", {t("mcp.agent.search_empty")} }
                                }
                                for agent in visible_agents.iter() {
                                    {
                                        let id = agent.id.clone();
                                        let is_active = id == effective_selected;
                                        let is_inspected = id == inspected_id;
                                        let available = agent.available;
                                        let item_class = if is_inspected {
                                            "ai-agent-option active"
                                        } else if available {
                                            "ai-agent-option"
                                        } else {
                                            "ai-agent-option unavailable"
                                        };
                                        let select_id = id.clone();
                                        rsx! {
                                            button {
                                                key: "agent-option-{id}",
                                                r#type: "button",
                                                role: "radio",
                                                class: "{item_class}",
                                                "data-agent-id": "{id}",
                                                aria_checked: if is_active { "true" } else { "false" },
                                                disabled: agent_saving,
                                                onclick: move |_| {
                                                    details_agent.set(select_id.clone());
                                                      if available {
                                                        let mut next = drafts();
                                                        next.agent.agent = select_id.clone();
                                                        next.agent.model = String::new();
                                                        let saved = next.agent.clone();
                                                        drafts.set(next);
                                                        on_edit.call(());
                                                        on_save_agent.call(saved);
                                                        model_open.set(false);
                                                    }
                                                },
                                                span { class: "ai-agent-radio", aria_hidden: "true" }
                                                span { class: "ai-agent-name", "{agent.name}" }
                                                if agent.adapter {
                                                    span { class: "ai-agent-tag", {tr("适配器", "Adapter")} }
                                                }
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
                            div { class: "mcp-agent-details",
                                if let Some(agent) = inspected {
                                    {
                                        let setup = tf(agent.setup_zh.clone(), agent.setup_en.clone());
                                        let command = agent.launch_command.clone();
                                        let install = agent.install_command.clone().unwrap_or_default();
                                        let has_install = !install.is_empty();
                                        let docs = agent.docs_url.clone();
                                        let is_active = agent.id == effective_selected;
                                        let copy_cmd = command.clone();
                                        let copy_install = install.clone();
                                        let has_cli = agent.available
                                            && agent.cli_command.as_deref().is_some_and(|cmd| !cmd.is_empty());
                                        let has_uninstall = agent.available
                                            && agent.uninstall_command.as_deref().is_some_and(|cmd| !cmd.is_empty());
                                        let open_cli_header_id = agent.id.clone();
                                        let uninstall_header_id = agent.id.clone();
                                        let uninstall_this = agent_uninstalling.as_deref() == Some(agent.id.as_str());
                                        rsx! {
                                            div { class: "mcp-agent-details-head",
                                                span { class: "mcp-agent-details-name", "{agent.name}" }
                                                div { class: "mcp-agent-badges",
                                                    if agent.adapter {
                                                        span { class: "ai-agent-tag", {tr("适配器", "Adapter")} }
                                                    }
                                                    if agent.available {
                                                        span { class: "ai-agent-state available", {t("mcp.agent.available")} }
                                                    } else {
                                                        span { class: "ai-agent-state", {t("mcp.agent.unavailable")} }
                                                    }
                                                    if agent.available && is_active {
                                                        span { class: "ai-agent-state using", {tr("当前使用", "In use")} }
                                                    }
                                                }
                                                if has_cli || has_uninstall {
                                                    div { class: "mcp-agent-detail-actions",
                                                        if has_cli {
                                                            button {
                                                                r#type: "button",
                                                                class: "mcp-agent-open-cli",
                                                                title: agent.cli_command.clone().unwrap_or_default(),
                                                                onclick: move |_| on_open_cli.call(open_cli_header_id.clone()),
                                                                {tr("进入 CLI", "Open CLI")}
                                                            }
                                                        }
                                                        if has_uninstall {
                                                            button {
                                                                r#type: "button",
                                                                class: "mcp-agent-uninstall-btn",
                                                                disabled: agent_uninstalling.is_some(),
                                                                onclick: move |_| {
                                                                    uninstall_confirm.set(Some(uninstall_header_id.clone()));
                                                                },
                                                                if uninstall_this { {t("mcp.agent.uninstalling")} } else { {t("mcp.agent.uninstall")} }
                                                            }
                                                        }
                                                    }
                                                }
                                            }
                                            if uninstall_confirm() == Some(agent.id.clone()) {
                                                div { class: "mcp-agent-confirm",
                                                    span { {t_args("mcp.agent.uninstall_confirm", &[agent.name.clone()])} }
                                                    div { class: "mcp-agent-confirm-actions",
                                                        button {
                                                            r#type: "button",
                                                            class: "mcp-agent-uninstall-btn danger",
                                                            disabled: agent_uninstalling.is_some(),
                                                            onclick: {
                                                                let id = agent.id.clone();
                                                                move |_| {
                                                                    uninstall_confirm.set(None);
                                                                    on_uninstall_agent.call(id.clone());
                                                                }
                                                            },
                                                            {t("mcp.agent.uninstall")}
                                                        }
                                                        button {
                                                            r#type: "button",
                                                            class: "mcp-agent-cancel-btn",
                                                            disabled: agent_uninstalling.is_some(),
                                                            onclick: move |_| uninstall_confirm.set(None),
                                                            {t("ai.cancel")}
                                                        }
                                                    }
                                                }
                                            }

                                            if agent.available && is_active {
                                                div { class: "mcp-model-field",
                                                    div { class: "mcp-model-head",
                                                        span { class: "mcp-agent-detail-label", {t("mcp.agent.model")} }
                                                        if models_loading {
                                                            span { class: "mcp-model-loading", {t("mcp.agent.model_loading")} }
                                                        }
                                                    }
                                                    button {
                                                        r#type: "button",
                                                        class: "mcp-model-trigger",
                                                        disabled: agent_saving,
                                                        onclick: toggle_model_menu,
                                                        span { class: "mcp-model-trigger-main",
                                                            span { class: "mcp-model-value", "{selected_model_label}" }
                                                            if let Some(credits) = selected_model_credits.clone() {
                                                                span { class: "mcp-model-multiplier", "{credits}" }
                                                            }
                                                        }
                                                        Icon { name: "chevron-down", size: 14 }
                                                    }
                                                    if current_models.is_empty() && !models_loading && !model_open() {
                                                        if let Some(error) = model_error.clone() {
                                                            p { class: "field-note", "{error}" }
                                                        } else {
                                                            p { class: "field-note", {t("mcp.agent.model_empty")} }
                                                        }
                                                        if model_needs_auth && has_cli {
                                                            {
                                                                let auth_cli_id = agent.id.clone();
                                                                rsx! {
                                                                    button {
                                                                        r#type: "button",
                                                                        class: "mcp-agent-install-btn mcp-model-cli-btn",
                                                                        onclick: move |_| on_open_cli.call(auth_cli_id.clone()),
                                                                        {tr("打开 CLI 完成登录", "Open CLI to sign in")}
                                                                    }
                                                                }
                                                            }
                                                        }
                                                    } else if has_model_credits {
                                                        p { class: "field-note mcp-model-note",
                                                            {tr("倍率表示该模型相对基础模型的消耗比例。", "Multiplier shows usage cost relative to the base model.")}
                                                        }
                                                    } else {
                                                        p { class: "field-note mcp-model-note", {t("mcp.agent.model_hint")} }
                                                    }
                                                }
                                            }

                                            div { class: "mcp-agent-divider" }

                                            div { class: "mcp-agent-info-list",
                                                if !command.is_empty() {
                                                    div { class: "mcp-agent-info-row mcp-agent-info-row-command",
                                                        div { class: "mcp-agent-info-key", {tr("启动命令", "Launch")} }
                                                        div { class: "mcp-agent-command",
                                                            code { "{command}" }
                                                            button {
                                                                r#type: "button",
                                                                class: "mcp-agent-copy",
                                                                aria_label: tr("复制命令", "Copy command"),
                                                                onclick: move |_| {
                                                                    let literal = serde_json::to_string(&copy_cmd).unwrap_or_default();
                                                                    let _ = document::eval(&format!(
                                                                        "navigator.clipboard?.writeText({literal});"
                                                                    ));
                                                                },
                                                                Icon { name: "settings", size: 12 }
                                                            }
                                                        }
                                                    }
                                                }
                                                if !install.is_empty() {
                                                    div { class: "mcp-agent-info-row mcp-agent-info-row-command",
                                                        div { class: "mcp-agent-info-key", {tr("安装命令", "Install")} }
                                                        div { class: "mcp-agent-command",
                                                            code { "{install}" }
                                                            button {
                                                                r#type: "button",
                                                                class: "mcp-agent-copy",
                                                                aria_label: tr("复制命令", "Copy command"),
                                                                onclick: move |_| {
                                                                    let literal = serde_json::to_string(&copy_install).unwrap_or_default();
                                                                    let _ = document::eval(&format!(
                                                                        "navigator.clipboard?.writeText({literal});"
                                                                    ));
                                                                },
                                                                Icon { name: "settings", size: 12 }
                                                            }
                                                        }
                                                    }
                                                }
                                                div { class: "mcp-agent-info-row",
                                                    div { class: "mcp-agent-info-key", {tr("配置方法", "Setup")} }
                                                    p { class: "mcp-agent-detail-copy", "{setup}" }
                                                }
                                                if !docs.is_empty() {
                                                    div { class: "mcp-agent-info-row",
                                                        div { class: "mcp-agent-info-key", {tr("官方文档", "Docs")} }
                                                        a {
                                                            class: "mcp-agent-docs",
                                                            href: "{docs}",
                                                            target: "_blank",
                                                            rel: "noopener noreferrer",
                                                            span { {tr("查看官方文档", "Open official docs")} }
                                                            span { " ↗" }
                                                        }
                                                    }
                                                }
                                                if !agent.available {
                                                    div { class: "mcp-agent-info-row",
                                                        div { class: "mcp-agent-info-key", {tr("安装指引", "Guides")} }
                                                        div { class: "mcp-agent-guide",
                                                            p { class: "field-note",
                                                                if has_install {
                                                                    {t("mcp.agent.install_auto_hint")}
                                                                } else {
                                                                    {tr("安装并按上述命令启动后，点击「重新检测」即可选用。", "Install and start it with the command above, then click Re-detect to enable it.")}
                                                                }
                                                            }
                                                            {
                                                                let install_id = agent.id.clone();
                                                                let installing_this = agent_installing.as_deref() == Some(install_id.as_str());
                                                                let click_id = install_id.clone();
                                                                let label = if installing_this {
                                                                    t("mcp.agent.installing").to_string()
                                                                } else if has_install {
                                                                    t("mcp.agent.install").to_string()
                                                                } else {
                                                                    tr("查看安装指引", "Show setup guidance").to_string()
                                                                };
                                                                let class = if has_install { "mcp-agent-install-btn" } else { "ai-link-btn" };
                                                                rsx! {
                                                                    button {
                                                                        r#type: "button",
                                                                        class: "{class}",
                                                                        disabled: has_install && agent_installing.is_some(),
                                                                        onclick: move |_| on_install_agent.call(click_id.clone()),
                                                                        "{label}"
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
                            }
                        }

                        div { class: "mcp-agent-foot",
                            p { class: "field-note mcp-agent-status",
                                if search_needle.is_empty() && filter == 0 {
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
                            p { class: "field-note mcp-agent-auth", {t("mcp.agent.auth_hint")} }
                        }
                    }
                }
                if active_tab() == 2 {
                    div { class: "mcp-context-page",
                        h3 { class: "mcp-agent-title", {t("mcp.context.title")} }
                        p { class: "mcp-agent-intro", {t("mcp.context.intro")} }
                        div { class: "mcp-context-field",
                            label { class: "field-label", r#for: "mcp-ai-context", {t("mcp.context.label")} }
                            textarea {
                                id: "mcp-ai-context",
                                class: "mcp-context-textarea",
                                maxlength: "8000",
                                placeholder: t("mcp.context.placeholder"),
                                value: "{agent_settings.ai_context}",
                                oninput: move |event| {
                                    let value = event.value();
                                    let mut next = drafts();
                                    next.agent.ai_context = value;
                                    drafts.set(next);
                                    on_edit.call(());
                                },
                            }
                        }
                        p { class: "field-note", {t("mcp.context.hint")} }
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
                                let saved = next.agent.clone();
                                drafts.set(next);
                                on_edit.call(());
                                on_save_agent.call(saved);
                                model_open.set(false);
                            }
                        },
                        if selected_model.is_empty() {
                            Icon { name: "check", size: 12 }
                        } else {
                            span { class: "mcp-model-check-space" }
                        }
                        span { class: "mcp-model-option-info",
                            span { class: "mcp-model-option-name", {t("mcp.agent.model_default")} }
                        }
                    }
                    for model in current_models_for_menu.iter() {
                        {
                            let model_id = model.id.clone();
                            let active = selected_model == model.id;
                            let credits = model.credits.clone();
                            let description = model.description.clone();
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
                                            let saved = next.agent.clone();
                                            drafts.set(next);
                                            on_edit.call(());
                                            on_save_agent.call(saved);
                                            model_open.set(false);
                                        }
                                    },
                                    if active {
                                        Icon { name: "check", size: 12 }
                                    } else {
                                        span { class: "mcp-model-check-space" }
                                    }
                                    span { class: "mcp-model-option-info",
                                        span { class: "mcp-model-option-name", "{model.name}" }
                                        if let Some(description) = description {
                                            span { class: "mcp-model-option-desc", "{description}" }
                                        }
                                    }
                                    if let Some(credits) = credits {
                                        span { class: "mcp-model-multiplier", "{credits}" }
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
