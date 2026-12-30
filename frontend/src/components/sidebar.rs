use dioxus::prelude::*;
use dioxus::web::WebEventExt;
use gloo_timers::future::TimeoutFuture;
use super_todo_core::{
    list_open_count, project_progress, view_counts, GithubSyncConfigView, Todo, TodoList, View,
};
use wasm_bindgen::prelude::wasm_bindgen;
use wasm_bindgen::JsCast;

use crate::api::McpStatus;
use crate::components::icons::Icon;
use crate::components::project_tree::ProjectList;
use crate::components::theme_modal::Theme;
use crate::i18n::{current_lang, t, tf, tr};

#[wasm_bindgen]
extern "C" {
    #[wasm_bindgen(js_name = __superTodoSidebarCollapsed)]
    pub(crate) fn sidebar_collapsed() -> bool;

    #[wasm_bindgen(js_name = __superTodoSetSidebarCollapsed)]
    pub(crate) fn save_sidebar_collapsed(collapsed: bool);

    #[wasm_bindgen(js_name = __superTodoSidebarWidth)]
    fn sidebar_width() -> i32;

    #[wasm_bindgen(js_name = __superTodoSetSidebarWidth)]
    fn save_sidebar_width(width: i32);

    #[wasm_bindgen(js_name = __superTodoPinnedProjects)]
    fn stored_pinned_projects() -> String;

    #[wasm_bindgen(js_name = __superTodoSetPinnedProjects)]
    fn save_pinned_projects_json(ids_json: &str);
}

/// Project ids pinned to the sidebar project list. Until the user makes a
/// choice, the default project stays visible.
pub fn load_pinned_projects() -> Vec<i64> {
    let raw = stored_pinned_projects();
    if raw.trim().is_empty() {
        return vec![super_todo_core::INBOX_LIST_ID];
    }
    let mut ids: Vec<i64> = serde_json::from_str(&raw).unwrap_or_default();
    ids.retain(|id| *id > 0);
    ids.sort_unstable();
    ids.dedup();
    ids
}

pub fn save_pinned_projects(ids: &[i64]) {
    if let Ok(json) = serde_json::to_string(ids) {
        save_pinned_projects_json(&json);
    }
}

const DEFAULT_WIDTH: i32 = 320;
const MIN_WIDTH: i32 = 240;
const MAX_WIDTH: i32 = 440;

fn project_list_overflows() -> bool {
    web_sys::window()
        .and_then(|window| window.document())
        .and_then(|document| document.query_selector(".project-list").ok().flatten())
        .is_some_and(|element| element.scroll_width() > element.client_width() + 1)
}

#[component]
fn SidebarResizeHandle(mut width: Signal<i32>) -> Element {
    let mut drag = use_signal(|| None::<(i32, f64, i32)>);
    let label = tr("调整侧栏宽度", "Resize sidebar");
    let class = if drag().is_some() {
        "sidebar-resize is-resizing"
    } else {
        "sidebar-resize"
    };

    rsx! {
        div {
            class: "{class}",
            role: "separator",
            tabindex: "0",
            title: "{label}",
            aria_label: "{label}",
            aria_orientation: "vertical",
            aria_valuemin: "{MIN_WIDTH}",
            aria_valuemax: "{MAX_WIDTH}",
            aria_valuenow: "{width}",
            onpointerdown: move |event| {
                let web_event = event.as_web_event();
                if web_event.button() != 0 || drag().is_some() {
                    return;
                }
                let Some(handle) = web_event.target().and_then(|target| target.dyn_into::<web_sys::Element>().ok()) else {
                    return;
                };
                let pointer_id = web_event.pointer_id();
                if handle.set_pointer_capture(pointer_id).is_ok() {
                    drag.set(Some((pointer_id, event.client_coordinates().x, width())));
                }
            },
            onpointermove: move |event| {
                if let Some((pointer_id, start_x, start_width)) = drag() {
                    if event.as_web_event().pointer_id() == pointer_id {
                        let delta = (event.client_coordinates().x - start_x).round() as i32;
                        width.set((start_width + delta).clamp(MIN_WIDTH, MAX_WIDTH));
                    }
                }
            },
            onpointerup: move |event| {
                if drag().is_some_and(|(id, _, _)| id == event.as_web_event().pointer_id()) {
                    drag.set(None);
                    save_sidebar_width(width());
                }
            },
            onlostpointercapture: move |event| {
                if let Some((pointer_id, _, start_width)) = drag() {
                    if event.as_web_event().pointer_id() == pointer_id {
                        drag.set(None);
                        width.set(start_width);
                    }
                }
            },
            onkeydown: move |event| {
                let next = match event.key() {
                    Key::ArrowLeft => width() - 16,
                    Key::ArrowRight => width() + 16,
                    Key::Home => MIN_WIDTH,
                    Key::End => MAX_WIDTH,
                    _ => return,
                };
                event.prevent_default();
                if drag().is_none() {
                    let next = next.clamp(MIN_WIDTH, MAX_WIDTH);
                    width.set(next);
                    save_sidebar_width(next);
                }
            },
        }
    }
}

#[component]
pub fn Sidebar(
    lists: Vec<TodoList>,
    todos: Vec<Todo>,
    graph_project: i64,
    active_view: View,
    today_iso: String,
    today_label: String,
    sync_config: GithubSyncConfigView,
    sync_running: bool,
    proxy_enabled: bool,
    mcp_status: McpStatus,
    theme: Theme,
    is_collapsed: bool,
    pinned_ids: Vec<i64>,
    running_ai_open: bool,
    running_ai_count: usize,
    on_open_running_ai: EventHandler<()>,
    on_open_projects: EventHandler<()>,
    on_toggle: EventHandler<()>,
    on_select: EventHandler<View>,
    on_select_graph_project: EventHandler<i64>,
    on_edit_list: EventHandler<TodoList>,
    on_delete_list: EventHandler<TodoList>,
    on_reorder_lists: EventHandler<Vec<i64>>,
    on_open_sync: EventHandler<()>,
    on_sync_now: EventHandler<()>,
    on_open_proxy: EventHandler<()>,
    on_open_theme: EventHandler<()>,
    on_open_language: EventHandler<()>,
    on_open_mcp: EventHandler<()>,
    on_open_storage: EventHandler<()>,
    on_open_update: EventHandler<()>,
) -> Element {
    let width = use_signal(|| match sidebar_width() {
        0 => DEFAULT_WIDTH,
        saved => saved.clamp(MIN_WIDTH, MAX_WIDTH),
    });
    let mut config_menu = use_signal(|| false);
    let toggle_label = if is_collapsed {
        tr("展开侧栏", "Expand sidebar")
    } else {
        tr("收起侧栏", "Collapse sidebar")
    };
    let toggle_icon = if is_collapsed {
        "chevron-right"
    } else {
        "chevron-left"
    };
    let counts = view_counts(&todos, &today_iso);
    let graph_task_count = todos
        .iter()
        .filter(|todo| todo.list_id == graph_project)
        .count();
    let in_graph = active_view == View::Graph;
    let progress_project = match active_view {
        View::List(id) => Some(id),
        View::Graph => Some(graph_project),
        _ => None,
    };
    // The sidebar project list only shows projects the user pinned in the
    // project list dialog; drag-reordering them maps back onto every list.
    let pinned_lists: Vec<TodoList> = lists
        .iter()
        .filter(|list| pinned_ids.contains(&list.id))
        .cloned()
        .collect();
    let lists_for_reorder = lists.clone();
    let pinned_for_reorder = pinned_ids.clone();
    let mut projects_overflow = use_signal(|| false);
    let mut projects_menu_open = use_signal(|| false);
    let overflow_key = pinned_lists
        .iter()
        .map(|list| format!("{}:{}", list.id, list.name))
        .collect::<String>();
    // The project strip is a single horizontal row on phones. Detect when its
    // pinned projects no longer fit so the "all projects" button can appear.
    use_effect(use_reactive!(|(overflow_key, is_collapsed)| {
        let _ = (&overflow_key, is_collapsed);
        spawn(async move {
            TimeoutFuture::new(32).await;
            let overflow = project_list_overflows();
            projects_overflow.set(overflow);
            if !overflow {
                projects_menu_open.set(false);
            }
        });
    }));
    // Keep the selected view visible inside the smart-view strip when it is
    // wider than the screen.
    let nav_active = active_view.clone();
    use_effect(use_reactive!(|(nav_active, is_collapsed)| {
        let _ = (&nav_active, is_collapsed);
        spawn(async move {
            let _ = document::eval(
                "requestAnimationFrame(() => { const item = document.querySelector('.sidebar-scroll > .sidebar-section .nav-item.active'); const box = item && item.closest('.sidebar-section'); if (!box || box.scrollWidth <= box.clientWidth + 1) return; const r = item.getBoundingClientRect(), b = box.getBoundingClientRect(); box.scrollLeft += (r.left + r.width / 2) - (b.left + b.width / 2); });",
            )
            .await;
        });
    }));
    // Keep the selected project visible inside its own scroll area, both when
    // it is picked elsewhere (progress, graph) and after the list re-renders.
    use_effect(use_reactive!(|(progress_project, is_collapsed)| {
        let _ = (progress_project, is_collapsed);
        spawn(async move {
            let _ = document::eval(
                "requestAnimationFrame(() => requestAnimationFrame(() => { const row = document.querySelector('.project-list .list-row.active'); const box = row && row.closest('.project-list'); if (!box) return; const r = row.getBoundingClientRect(), b = box.getBoundingClientRect(), pad = 6; if (box.scrollHeight > box.clientHeight + 1) { if (r.top < b.top + pad) box.scrollTop -= b.top + pad - r.top; else if (r.bottom > b.bottom - pad) box.scrollTop += r.bottom - b.bottom + pad; } if (box.scrollWidth > box.clientWidth + 1) { box.scrollLeft += (r.left + r.width / 2) - (b.left + b.width / 2); } }));",
            )
            .await;
        });
    }));

    let (sync_class, sync_button_label, sync_title) = if !sync_config.enabled {
        (
            "sync-idle",
            tr("GitHub 同步", "GitHub sync").to_string(),
            tr("打开 GitHub 同步配置", "Open GitHub sync settings").to_string(),
        )
    } else if sync_running {
        (
            "sync-running",
            tr("正在同步…", "Syncing…").to_string(),
            tr(
                "正在与 GitHub 比较并同步数据库",
                "Comparing and syncing the database with GitHub",
            )
            .to_string(),
        )
    } else if let Some(message) = sync_config.last_sync_error.clone() {
        (
            "sync-error",
            tr("同步失败 · 重试", "Sync failed · Retry").to_string(),
            tf(
                format!("{message} · 点击重试"),
                format!("{message} · click to retry"),
            ),
        )
    } else if let Some(last_sync_at) = sync_config.last_sync_at {
        let when = crate::date::format_sync_time(last_sync_at);
        (
            "sync-ok",
            tr("GitHub 同步", "GitHub sync").to_string(),
            tf(
                format!("上次同步：{when} · 点击立即同步"),
                format!("Last synced: {when} · click to sync now"),
            ),
        )
    } else {
        (
            "sync-idle",
            tr("GitHub 同步", "GitHub sync").to_string(),
            tr("已启用，点击立即同步", "Enabled · click to sync now").to_string(),
        )
    };
    let sync_config_value = if !sync_config.enabled {
        tr("未启用", "Not enabled").to_string()
    } else if let Some(repository) = sync_config
        .repository
        .as_deref()
        .filter(|repository| !repository.is_empty())
    {
        repository.to_string()
    } else {
        tr("已启用", "Enabled").to_string()
    };
    let mcp_value = if mcp_status.enabled {
        tr("运行中", "Running")
    } else {
        tr("未启动", "Not running")
    };
    let nav = [
        (View::All, "all", tr("全部任务", "All tasks"), counts.all),
        (View::Today, "today", tr("今天", "Today"), counts.today),
        (
            View::Upcoming,
            "upcoming",
            tr("即将到来", "Upcoming"),
            counts.upcoming,
        ),
        (
            View::Graph,
            "graph",
            tr("依赖图谱", "Dependency graph"),
            graph_task_count,
        ),
        (
            View::Completed,
            "completed",
            tr("已完成", "Completed"),
            counts.completed,
        ),
    ];
    let running_label = t("ai.running.title");

    let menu_open = config_menu();
    let sidebar_class = match (is_collapsed, menu_open) {
        (true, true) => "sidebar is-collapsed menu-open",
        (true, false) => "sidebar is-collapsed",
        (false, true) => "sidebar menu-open",
        (false, false) => "sidebar",
    };
    let scroll_class = if projects_menu_open() && projects_overflow() {
        "sidebar-scroll projects-menu-open"
    } else {
        "sidebar-scroll"
    };
    rsx! {
        aside { class: "{sidebar_class}", style: "--sidebar-width: {width}px;",
            div { class: "sidebar-glow" }
            if !is_collapsed {
                SidebarResizeHandle { width }
            }

            div { class: "brand",
                div { class: "brand-mark",
                    svg { view_box: "0 0 48 48",
                        rect { x: "5", y: "7", width: "38", height: "38", rx: "12", fill: "#0E0C0B", opacity: "0.35" }
                        rect { x: "5", y: "5", width: "38", height: "38", rx: "12", fill: "#E8663D" }
                        path {
                            d: "M14.5 24.2l6.2 6.2L33.5 17.6",
                            fill: "none",
                            stroke: "#FFF8EE",
                            stroke_width: "4.4",
                            stroke_linecap: "round",
                            stroke_linejoin: "round",
                        }
                        circle { cx: "37", cy: "11", r: "3.2", fill: "#FFF8EE", opacity: "0.9" }
                    }
                }
                div { class: "brand-copy",
                    div { class: "brand-name", "Super Todo" }
                    div { class: "brand-date", "{today_label}" }
                }
                button {
                    class: "icon-btn sidebar-toggle",
                    r#type: "button",
                    title: "{toggle_label}",
                    aria_label: "{toggle_label}",
                    aria_expanded: !is_collapsed,
                    onclick: move |_| {
                        config_menu.set(false);
                        on_toggle.call(());
                    },
                    Icon { name: toggle_icon, size: 18 }
                }
            }

            div { class: "{scroll_class}",
                nav { class: "sidebar-section", aria_label: tr("智能视图", "Smart views"),
                    div { class: "section-caption", {tr("智能视图", "Smart views")} }
                    for item in nav {
                        {
                            let (view, icon, label, count) = item;
                            let is_active = !running_ai_open && active_view == view;
                            let target = view.clone();
                            rsx! {
                                button {
                                    key: "{label}",
                                    class: if is_active { "nav-item active" } else { "nav-item" },
                                    title: "{label}",
                                    aria_label: "{label}",
                                    aria_current: if is_active { "page" } else { "false" },
                                    onclick: move |_| on_select.call(target.clone()),
                                    span { class: "nav-icon", Icon { name: icon, size: 18 } }
                                    span { class: "nav-label", "{label}" }
                                    if count > 0 {
                                        span { class: "nav-count", "{count}" }
                                    }
                                }
                            }
                        }
                    }

                    button {
                        class: if running_ai_open { "nav-item running-entry active" } else { "nav-item running-entry" },
                        r#type: "button",
                        title: "{running_label}",
                        aria_label: "{running_label}",
                        aria_current: if running_ai_open { "page" } else { "false" },
                        onclick: move |_| on_open_running_ai.call(()),
                        span { class: "nav-icon", Icon { name: "sparkle", size: 18 } }
                        if running_ai_count > 0 {
                            span { class: "running-live-dot", aria_hidden: "true" }
                        }
                        span { class: "nav-label", "{running_label}" }
                        if running_ai_count > 0 {
                            span { class: "nav-count live", "{running_ai_count}" }
                        }
                    }
                }

                div { class: "sidebar-section lists-section", id: "sidebar-projects", tabindex: "-1",
                    onresize: move |_| {
                        let overflow = project_list_overflows();
                        projects_overflow.set(overflow);
                        if !overflow {
                            projects_menu_open.set(false);
                        }
                    },
                    div { class: "section-heading",
                        span { class: "section-title",
                            span { class: "section-caption", {tr("我的项目", "My projects")} }
                        }
                        div { class: "section-heading-actions",
                            button {
                                class: "icon-btn sidebar-add sidebar-projects-btn",
                                r#type: "button",
                                title: tr("项目列表", "Project list"),
                                aria_label: tr("项目列表", "Project list"),
                                aria_haspopup: "dialog",
                                onclick: move |_| on_open_projects.call(()),
                                Icon { name: "grid", size: 16 }
                            }
                        }
                    }

                    ProjectList {
                        lists: pinned_lists.clone(),
                        todos: todos.clone(),
                        active_id: progress_project,
                        show_task_shortcut: in_graph,
                        on_select: move |id| {
                            if in_graph {
                                on_select_graph_project.call(id);
                            } else {
                                on_select.call(View::List(id));
                            }
                        },
                        on_open_tasks: move |id| {
                            on_select.call(View::List(id));
                        },
                        on_edit_list: move |list| on_edit_list.call(list),
                        on_delete_list: move |list| on_delete_list.call(list),
                        on_reorder_lists: move |pinned_order: Vec<i64>| {
                            let mut next_pinned = pinned_order.into_iter();
                            let full_order: Vec<i64> = lists_for_reorder
                                .iter()
                                .map(|list| {
                                    if pinned_for_reorder.contains(&list.id) {
                                        next_pinned.next().unwrap_or(list.id)
                                    } else {
                                        list.id
                                    }
                                })
                                .collect();
                            on_reorder_lists.call(full_order);
                        },
                    }
                    if projects_overflow() {
                        {
                            let menu_open = projects_menu_open();
                            rsx! {
                                button {
                                    class: if menu_open { "project-overflow-btn open" } else { "project-overflow-btn" },
                                    r#type: "button",
                                    title: tr("展开全部项目", "Show all projects"),
                                    aria_label: tr("展开全部项目", "Show all projects"),
                                    aria_haspopup: "menu",
                                    aria_expanded: if menu_open { "true" } else { "false" },
                                    onclick: move |_| projects_menu_open.set(!projects_menu_open()),
                                    Icon { name: "chevron-down", size: 16 }
                                }
                            }
                        }
                    }
                    if projects_menu_open() && projects_overflow() {
                        div { class: "config-backdrop", onclick: move |_| projects_menu_open.set(false) }
                        div {
                            class: "project-overflow-menu",
                            role: "menu",
                            aria_label: tr("全部项目", "All projects"),
                            for list in pinned_lists.iter() {
                                {
                                    let id = list.id;
                                    let name = list.name.clone();
                                    let color = list.color.clone();
                                    let is_active = progress_project == Some(id);
                                    let open_count = list_open_count(&todos, id);
                                    let item_class = if is_active {
                                        "project-overflow-item active"
                                    } else {
                                        "project-overflow-item"
                                    };
                                    rsx! {
                                        button {
                                            key: "project-overflow-{id}",
                                            class: "{item_class}",
                                            r#type: "button",
                                            role: "menuitem",
                                            title: "{name}",
                                            onclick: move |_| {
                                                projects_menu_open.set(false);
                                                if in_graph {
                                                    on_select_graph_project.call(id);
                                                } else {
                                                    on_select.call(View::List(id));
                                                }
                                            },
                                            span { class: "list-dot", style: "background: {color};" }
                                            span { class: "project-overflow-name", "{name}" }
                                            if open_count > 0 {
                                                span { class: "project-overflow-count", "{open_count}" }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }

            ProgressCard {
                lists,
                todos,
                default_project: progress_project,
            }

            div { class: "sync-foot-wrap",
                button {
                    class: "config-foot sync-foot {sync_class}",
                    r#type: "button",
                    title: "{sync_title}",
                    aria_label: "{sync_button_label}",
                    disabled: sync_config.enabled && sync_running,
                    onclick: move |_| {
                        config_menu.set(false);
                        on_sync_now.call(());
                    },
                    span { class: "config-foot-icon", aria_hidden: "true", Icon { name: "cloud", size: 15 } }
                    span { class: "config-foot-label", "{sync_button_label}" }
                    span { class: "status-dot", aria_hidden: "true" }
                }
            }

            div { class: "config-foot-wrap",
                    if menu_open {
                        div { class: "config-backdrop", onclick: move |_| config_menu.set(false) }
                    }
                    button {
                        class: if menu_open { "config-foot open" } else { "config-foot" },
                        r#type: "button",
                        title: tr("打开设置", "Open settings"),
                        aria_label: tr("打开设置", "Open settings"),
                        aria_haspopup: "menu",
                        aria_expanded: if menu_open { "true" } else { "false" },
                        aria_controls: "config-menu",
                        onclick: move |_| config_menu.set(!menu_open),
                        span { class: "config-foot-icon", aria_hidden: "true", Icon { name: "settings", size: 15 } }
                        span { class: "config-foot-label", {tr("设置", "Settings")} }
                        span { class: "config-foot-chevron", aria_hidden: "true",
                            Icon { name: "chevron-up", size: 13 }
                        }
                    }
                    if menu_open {
                        div { class: "config-menu", id: "config-menu", role: "menu", aria_label: tr("设置", "Settings"),
                            button {
                                class: "config-item",
                                r#type: "button",
                                role: "menuitem",
                                title: tr("选择 GitHub 或 VS Code 风格", "Choose a GitHub or VS Code theme"),
                                onclick: move |_| {
                                    config_menu.set(false);
                                    on_open_theme.call(());
                                },
                                span { class: "status-dot theme-dot" }
                                span { class: "config-item-copy",
                                    span { class: "config-item-title", {tr("界面风格", "Appearance")} }
                                    span { class: "config-item-value", "{theme.label()}" }
                                }
                                span { class: "config-item-icon", aria_hidden: "true",
                                    Icon { name: "palette", size: 15 }
                                }
                            }
                            button {
                                class: "config-item",
                                r#type: "button",
                                role: "menuitem",
                                title: tr("选择界面语言", "Choose interface language"),
                                onclick: move |_| {
                                    config_menu.set(false);
                                    on_open_language.call(());
                                },
                                span { class: "status-dot lang-dot" }
                                span { class: "config-item-copy",
                                    span { class: "config-item-title", {tr("界面语言", "Language")} }
                                    span { class: "config-item-value", "{current_lang().label()}" }
                                }
                                span { class: "config-item-icon", aria_hidden: "true",
                                    Icon { name: "language", size: 15 }
                                }
                            }
                            button {
                                class: "config-item sync-item {sync_class}",
                                r#type: "button",
                                role: "menuitem",
                                title: tr("打开 GitHub 同步配置", "Open GitHub sync settings"),
                                onclick: move |_| {
                                    config_menu.set(false);
                                    on_open_sync.call(());
                                },
                                span { class: "status-dot" }
                                span { class: "config-item-copy",
                                    span { class: "config-item-title", {tr("GitHub 配置", "GitHub configuration")} }
                                    span { class: "config-item-value", "{sync_config_value}" }
                                }
                                span { class: "config-item-icon", aria_hidden: "true",
                                    Icon { name: "cloud", size: 15 }
                                }
                            }
                            button {
                                class: "config-item",
                                r#type: "button",
                                role: "menuitem",
                                title: t("proxy.sidebar.tooltip"),
                                onclick: move |_| {
                                    config_menu.set(false);
                                    on_open_proxy.call(());
                                },
                                span { class: "status-dot" }
                                span { class: "config-item-copy",
                                    span { class: "config-item-title", {t("proxy.sidebar.title")} }
                                    span { class: "config-item-value",
                                        if proxy_enabled {
                                            {t("proxy.sidebar.on")}
                                        } else {
                                            {t("proxy.sidebar.off")}
                                        }
                                    }
                                }
                                span { class: "config-item-icon", aria_hidden: "true",
                                    Icon { name: "globe", size: 15 }
                                }
                            }
                            if !crate::api::is_mobile() {
                                button {
                                    class: "config-item",
                                    r#type: "button",
                                    role: "menuitem",
                                    title: tr("配置 AI Agent 的 MCP 接入", "Configure MCP for AI agents"),
                                    onclick: move |_| {
                                        config_menu.set(false);
                                        on_open_mcp.call(());
                                    },
                                    span { class: "status-dot" }
                                    span { class: "config-item-copy",
                                        span { class: "config-item-title", {tr("AI Agent 接入", "AI Agent integration")} }
                                        span { class: "config-item-value", "{mcp_value}" }
                                    }
                                    span { class: "config-item-icon", aria_hidden: "true",
                                        Icon { name: "settings", size: 15 }
                                    }
                                }
                                button {
                                    class: "config-item",
                                    r#type: "button",
                                    role: "menuitem",
                                    title: t("storage.sidebar.tooltip"),
                                    onclick: move |_| {
                                        config_menu.set(false);
                                        on_open_storage.call(());
                                    },
                                    span { class: "status-dot" }
                                    span { class: "config-item-copy",
                                        span { class: "config-item-title", {t("storage.sidebar.title")} }
                                        span { class: "config-item-value", {t("storage.sidebar.value")} }
                                    }
                                    span { class: "config-item-icon", aria_hidden: "true",
                                        Icon { name: "folder", size: 15 }
                                    }
                                }
                                button {
                                    class: "config-item",
                                    r#type: "button",
                                    role: "menuitem",
                                    title: t("update.sidebar.tooltip"),
                                    onclick: move |_| {
                                        config_menu.set(false);
                                        on_open_update.call(());
                                    },
                                    span { class: "status-dot" }
                                    span { class: "config-item-copy",
                                        span { class: "config-item-title", {t("update.sidebar.title")} }
                                        span { class: "config-item-value", {t("update.sidebar.value")} }
                                    }
                                    span { class: "config-item-icon", aria_hidden: "true",
                                        Icon { name: "download", size: 15 }
                                    }
                                }
                            }
                        }
                    }
                }
        }
    }
}

#[component]
fn ProgressCard(lists: Vec<TodoList>, todos: Vec<Todo>, default_project: Option<i64>) -> Element {
    let project = default_project.filter(|id| lists.iter().any(|list| list.id == *id));
    let (percent, done, total) = project_progress(&todos, project);
    let scope_name = lists
        .iter()
        .find(|list| Some(list.id) == project)
        .map_or(tr("整体进度", "Overall progress"), |list| {
            list.name.as_str()
        });
    let note = tf(
        format!("已完成 {done} / {total} 项任务"),
        format!(
            "{done} of {total} task{} done",
            if total == 1 { "" } else { "s" }
        ),
    );

    rsx! {
        div { class: "progress-card",
            div { class: "progress-top",
                span { class: "progress-label", title: "{scope_name}",
                    span { class: "progress-scope-name", "{scope_name}" }
                }
                span { class: "progress-percent", aria_hidden: "true", "{percent}%" }
            }
            div {
                class: "progress-track",
                role: "progressbar",
                aria_label: tr("任务完成进度", "Task completion progress"),
                aria_valuenow: "{percent}",
                aria_valuetext: "{note}",
                div { class: "progress-fill", style: "width: {percent}%;" }
            }
            div { class: "progress-note", "{note}" }
        }
    }
}
