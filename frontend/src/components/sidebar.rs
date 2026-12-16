use dioxus::prelude::*;
use super_todo_core::{
    graph_stats, list_open_count, project_graph_scope, view_counts, GithubSyncConfigView, Todo,
    TodoDependency, TodoList, View, INBOX_LIST_ID,
};
use wasm_bindgen::prelude::wasm_bindgen;

use crate::components::icons::Icon;
use crate::components::project_menu::ProjectMenu;
use crate::components::theme_modal::Theme;

#[wasm_bindgen]
extern "C" {
    #[wasm_bindgen(js_name = __superTodoSidebarCollapsed)]
    fn sidebar_collapsed() -> bool;

    #[wasm_bindgen(js_name = __superTodoSetSidebarCollapsed)]
    fn save_sidebar_collapsed(collapsed: bool);
}

#[component]
pub fn Sidebar(
    lists: Vec<TodoList>,
    todos: Vec<Todo>,
    dependencies: Vec<TodoDependency>,
    graph_project: i64,
    active_view: View,
    today_iso: String,
    today_label: String,
    sync_config: GithubSyncConfigView,
    sync_running: bool,
    theme: Theme,
    on_select: EventHandler<View>,
    on_new_list: EventHandler<()>,
    on_edit_list: EventHandler<TodoList>,
    on_delete_list: EventHandler<TodoList>,
    on_open_sync: EventHandler<()>,
    on_open_theme: EventHandler<()>,
) -> Element {
    let mut collapsed = use_signal(|| sidebar_collapsed());
    let mut config_menu = use_signal(|| false);
    let mut project_filter = use_signal(String::new);
    let is_collapsed = collapsed();
    let toggle_label = if is_collapsed {
        "展开侧栏"
    } else {
        "收起侧栏"
    };
    let toggle_icon = if is_collapsed {
        "chevron-right"
    } else {
        "chevron-left"
    };
    let counts = view_counts(&todos, &today_iso);
    let (graph_todos, graph_dependencies) =
        project_graph_scope(&todos, &dependencies, graph_project);
    let graph = graph_stats(&graph_todos, &graph_dependencies);
    let progress_project = match active_view {
        View::List(id) => Some(id),
        View::Graph => Some(graph_project),
        _ => None,
    };
    // Long project lists get a filter box and a total count; shorter ones
    // stay a plain list.
    let many_projects = lists.len() > 6;
    let query = project_filter().trim().to_lowercase();
    let visible_lists: Vec<&TodoList> = lists
        .iter()
        .filter(|list| query.is_empty() || list.name.to_lowercase().contains(&query))
        .collect();
    // Keep the selected project visible inside its own scroll area, both when
    // it is picked elsewhere (progress, graph) and after the list re-renders.
    use_effect(use_reactive!(|active_view| {
        let _ = &active_view;
        spawn(async move {
            let _ = document::eval(
                "requestAnimationFrame(() => requestAnimationFrame(() => { const row = document.querySelector('.project-list .list-row.active'); const box = row && row.closest('.project-list'); if (!box) return; const r = row.getBoundingClientRect(), b = box.getBoundingClientRect(), pad = 6; if (box.scrollHeight > box.clientHeight + 1) { if (r.top < b.top + pad) box.scrollTop -= b.top + pad - r.top; else if (r.bottom > b.bottom - pad) box.scrollTop += r.bottom - b.bottom + pad; } if (box.scrollWidth > box.clientWidth + 1) { if (r.left < b.left + pad) box.scrollLeft -= b.left + pad - r.left; else if (r.right > b.right - pad) box.scrollLeft += r.right - b.right + pad; } }));",
            )
            .await;
        });
    }));

    let (sync_class, sync_label, sync_title) = if !sync_config.enabled {
        (
            "sync-idle",
            "仅保存在本机 · 同步设置".to_string(),
            "打开 GitHub 同步设置".to_string(),
        )
    } else if sync_running {
        (
            "sync-running",
            "正在与 GitHub 同步…".to_string(),
            "正在上传本地 SQLite 备份".to_string(),
        )
    } else if let Some(message) = sync_config.last_sync_error.clone() {
        ("sync-error", "GitHub 同步失败 · 查看".to_string(), message)
    } else if sync_config.last_sync_at.is_some() {
        let when = sync_config
            .last_sync_at
            .map(crate::date::format_sync_time)
            .unwrap_or_default();
        (
            "sync-ok",
            "Git 仓库已同步".to_string(),
            format!("上次同步：{when}"),
        )
    } else {
        (
            "sync-idle",
            "GitHub 同步已开启 · 待同步".to_string(),
            "打开同步设置并开始同步".to_string(),
        )
    };
    let nav = [
        (View::All, "all", "全部任务", counts.all),
        (View::Today, "today", "今天", counts.today),
        (View::Upcoming, "upcoming", "即将到来", counts.upcoming),
        (View::Graph, "graph", "依赖图谱", graph.involved_tasks),
        (View::Completed, "completed", "已完成", counts.completed),
    ];

    let menu_open = config_menu();
    rsx! {
        aside { class: if is_collapsed { "sidebar is-collapsed" } else { "sidebar" },
            div { class: "sidebar-glow" }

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
                        let next = !collapsed();
                        collapsed.set(next);
                        config_menu.set(false);
                        save_sidebar_collapsed(next);
                    },
                    Icon { name: toggle_icon, size: 18 }
                }
            }

            div { class: "sidebar-scroll",
                nav { class: "sidebar-section", aria_label: "智能视图",
                    div { class: "section-caption", "智能视图" }
                    for item in nav {
                        {
                            let (view, icon, label, count) = item;
                            let is_active = active_view == view;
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
                }

                div { class: "sidebar-section lists-section",
                    div { class: "section-heading",
                        span { class: "section-title",
                            span { class: "section-caption", "我的项目" }
                            if many_projects {
                                span { class: "section-count", title: "共 {lists.len()} 个项目", "{lists.len()}" }
                            }
                        }
                        button {
                            class: "icon-btn sidebar-add",
                            title: "新建项目",
                            aria_label: "新建项目",
                            onclick: move |_| {
                                project_filter.set(String::new());
                                on_new_list.call(());
                            },
                            Icon { name: "plus", size: 16 }
                        }
                    }

                    if many_projects {
                        label { class: "project-filter",
                            Icon { name: "search", size: 13 }
                            input {
                                r#type: "text",
                                placeholder: "筛选项目",
                                aria_label: "筛选项目",
                                autocomplete: "off",
                                spellcheck: "false",
                                value: "{project_filter}",
                                oninput: move |event| project_filter.set(event.value()),
                            }
                        }
                    }

                    div { class: "project-list",
                    for list in visible_lists.iter().copied() {
                        {
                            let list_id = list.id;
                            let name = list.name.clone();
                            let initial = name.chars().next().map(|c| c.to_string()).unwrap_or_default();
                            let color = list.color.clone();
                            let open_count = list_open_count(&todos, list_id);
                            let can_delete = list_id != INBOX_LIST_ID;
                            let is_active = matches!(&active_view, View::List(id) if *id == list_id);
                            let edit_value = list.clone();
                            let delete_value = list.clone();
                            rsx! {
                                div {
                                    key: "{list_id}",
                                    class: if is_active { "list-row active" } else { "list-row" },
                                    button {
                                        class: if is_active { "list-main active" } else { "list-main" },
                                        title: "{name}",
                                        aria_label: "{name}",
                                        aria_current: if is_active { "page" } else { "false" },
                                        onclick: move |_| {
                                            project_filter.set(String::new());
                                            on_select.call(View::List(list_id));
                                        },
                                        span { class: "list-dot", style: "background: {color};" }
                                        span { class: "list-initial", aria_hidden: "true", "{initial}" }
                                        span { class: "list-name", "{name}" }
                                        if open_count > 0 {
                                            span { class: "list-count", "{open_count}" }
                                        }
                                    }
                                    div { class: "list-actions",
                                        button {
                                            class: "icon-btn list-action",
                                            title: "编辑项目",
                                            aria_label: "编辑项目",
                                            onclick: move |_| on_edit_list.call(edit_value.clone()),
                                            Icon { name: "edit", size: 13 }
                                        }
                                        if can_delete {
                                            button {
                                                class: "icon-btn list-action danger",
                                                title: "删除项目",
                                                aria_label: "删除项目",
                                                onclick: move |_| on_delete_list.call(delete_value.clone()),
                                                Icon { name: "trash", size: 13 }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                    if visible_lists.is_empty() {
                        div { class: "project-empty", "没有匹配的项目" }
                    }
                    }
                }
            }

            ProgressCard {
                lists,
                todos,
                default_project: progress_project,
            }

            div { class: "config-foot-wrap",
                    if menu_open {
                        div { class: "config-backdrop", onclick: move |_| config_menu.set(false) }
                    }
                    button {
                        class: if menu_open { "config-foot open" } else { "config-foot" },
                        r#type: "button",
                        title: "打开设置",
                        aria_label: "打开设置",
                        aria_haspopup: "menu",
                        aria_expanded: if menu_open { "true" } else { "false" },
                        aria_controls: "config-menu",
                        onclick: move |_| config_menu.set(!menu_open),
                        span { class: "config-foot-icon", aria_hidden: "true", Icon { name: "settings", size: 15 } }
                        span { class: "config-foot-label", "设置" }
                        span { class: "config-foot-chevron", aria_hidden: "true",
                            Icon { name: "chevron-up", size: 13 }
                        }
                    }
                    if menu_open {
                        div { class: "config-menu", id: "config-menu", role: "menu", aria_label: "设置",
                            button {
                                class: "config-item",
                                r#type: "button",
                                role: "menuitem",
                                title: "选择 GitHub 或 VS Code 风格",
                                onclick: move |_| {
                                    config_menu.set(false);
                                    on_open_theme.call(());
                                },
                                span { class: "status-dot theme-dot" }
                                span { class: "config-item-copy",
                                    span { class: "config-item-title", "界面风格" }
                                    span { class: "config-item-value", "{theme.label()}" }
                                }
                                span { class: "config-item-icon", aria_hidden: "true",
                                    Icon { name: "palette", size: 15 }
                                }
                            }
                            button {
                                class: "config-item sync-item {sync_class}",
                                r#type: "button",
                                role: "menuitem",
                                title: "{sync_title}",
                                onclick: move |_| {
                                    config_menu.set(false);
                                    on_open_sync.call(());
                                },
                                span { class: "status-dot" }
                                span { class: "config-item-copy",
                                    span { class: "config-item-title", "GitHub 同步" }
                                    span { class: "config-item-value", "{sync_label}" }
                                }
                                span { class: "config-item-icon", aria_hidden: "true",
                                    Icon { name: "cloud", size: 15 }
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
    let mut selected_project = use_signal(|| default_project);
    let mut menu_open = use_signal(|| false);
    use_effect(use_reactive!(|default_project| {
        selected_project.set(default_project);
    }));
    let project = selected_project().filter(|id| lists.iter().any(|list| list.id == *id));
    let (total, done) = todos
        .iter()
        .filter(|todo| project.is_none_or(|id| todo.list_id == id))
        .fold((0, 0), |(total, done), todo| {
            (total + 1, done + usize::from(todo.completed))
        });
    let percent = if total == 0 {
        0
    } else {
        ((done as f64 / total as f64) * 100.0).round() as u32
    };
    let scope_name = lists
        .iter()
        .find(|list| Some(list.id) == project)
        .map_or("整体进度", |list| list.name.as_str());
    let is_open = menu_open();
    let mut choose = move |id| {
        selected_project.set(id);
        menu_open.set(false);
        crate::focus_selector("#progress-scope-trigger");
    };
    let note = format!("已完成 {done} / {total} 项任务");

    rsx! {
        div { class: if is_open { "progress-card menu-open" } else { "progress-card" },
            div { class: "progress-top",
                button {
                    id: "progress-scope-trigger",
                    class: "progress-label",
                    r#type: "button",
                    aria_label: "选择进度范围，当前：{scope_name}",
                    aria_haspopup: "menu",
                    aria_expanded: if is_open { "true" } else { "false" },
                    aria_controls: "progress-scope-menu",
                    "data-project-menu-trigger": "",
                    onclick: move |_| menu_open.set(!is_open),
                    span { class: "progress-scope-name", "{scope_name}" }
                    span { class: "progress-chevron", aria_hidden: "true",
                        Icon { name: "chevron-down", size: 13 }
                    }
                }
                span { class: "progress-percent", aria_hidden: "true", "{percent}%" }
            }
            if is_open {
                ProjectMenu {
                    id: "progress-scope-menu".to_string(),
                    label: "进度范围".to_string(),
                    lists: lists.clone(),
                    selected: project,
                    include_all: true,
                    on_select: move |id| choose(id),
                }
            }
            div {
                class: "progress-track",
                role: "progressbar",
                aria_label: "任务完成进度",
                aria_valuenow: "{percent}",
                aria_valuetext: "{note}",
                div { class: "progress-fill", style: "width: {percent}%;" }
            }
            div { class: "progress-note", "{note}" }
        }
    }
}
