use std::collections::{BTreeMap, BTreeSet};

use dioxus::prelude::*;
use super_todo_core::{
    clean_todo_fields, critical_path, date_part, direct_dependencies, direct_dependents,
    graph_stats, list_open_count, project_graph_scope, sort_todos, view_anchor_date, AiRunStatus,
    CreateTodoInput, GithubSyncConfigView, Priority, TaskAiRun, Todo, TodoDependency,
    TodoList, INBOX_LIST_ID,
};

use crate::components::ai_action_modal::{latest_run_for_task, status_label};
use crate::components::date_field::DateField;
use crate::components::icons::Icon;
use crate::components::project_menu::ProjectPicker;
use crate::components::theme_modal::Theme;
use crate::date;
use crate::i18n::{current_lang, is_en, priority_label, t, tf, tr};
use crate::richtext;

#[derive(Clone, Copy, PartialEq, Eq)]
enum AndroidTab {
    Tasks,
    Today,
    Graph,
    Profile,
}

#[derive(Clone, PartialEq)]
struct WeekDay {
    iso: String,
    weekday: String,
    number: String,
    has_tasks: bool,
    is_today: bool,
}

fn short_weekday(iso: &str) -> String {
    let label = date::weekday_label(iso);
    if is_en() {
        label.to_string()
    } else {
        label.trim_start_matches('周').to_string()
    }
}

fn weekday_index(iso: &str) -> i64 {
    match date::weekday_label(iso) {
        "周日" | "Sun" => 0,
        "周一" | "Mon" => 1,
        "周二" | "Tue" => 2,
        "周三" | "Wed" => 3,
        "周四" | "Thu" => 4,
        "周五" | "Fri" => 5,
        "周六" | "Sat" => 6,
        _ => 1,
    }
}

fn week_days(today: &str, todos: &[Todo]) -> Vec<WeekDay> {
    let offset = match weekday_index(today) {
        0 => -6,
        index => 1 - index,
    };
    (0..7)
        .map(|index| {
            let iso = date::add_days(today, offset + index);
            let has_tasks = todos.iter().any(|todo| {
                view_anchor_date(todo).is_some_and(|anchor| date_part(anchor) == iso.as_str())
            });
            WeekDay {
                weekday: short_weekday(&iso),
                number: iso
                    .get(8..10)
                    .unwrap_or("")
                    .trim_start_matches('0')
                    .to_string(),
                has_tasks,
                is_today: iso == today,
                iso,
            }
        })
        .collect()
}

fn reset_page_scroll() {
    if let Some(window) = web_sys::window() {
        window.scroll_to_with_x_and_y(0.0, 0.0);
    }
}

fn project_chip_lists(lists: &[TodoList], pinned: &[i64], selected: Option<i64>) -> Vec<TodoList> {
    let mut chips: Vec<TodoList> = pinned
        .iter()
        .filter_map(|id| lists.iter().find(|list| list.id == *id))
        .cloned()
        .collect();
    if let Some(id) = selected {
        if !chips.iter().any(|list| list.id == id) {
            if let Some(list) = lists.iter().find(|list| list.id == id) {
                chips.push(list.clone());
            }
        }
    }
    chips
}

fn theme_palette(theme: Theme) -> (&'static str, &'static str, &'static str, &'static str) {
    match theme {
        Theme::Paper => ("#f5f0e8", "#25211d", "#fffdf9", "#e8663d"),
        Theme::GithubLight => ("#ffffff", "#1f2328", "#f6f8fa", "#1f883d"),
        Theme::GithubDark => ("#0d1117", "#161b22", "#161b22", "#238636"),
        Theme::VscodeLight => ("#f3f3f3", "#1e1e1e", "#ffffff", "#007acc"),
        Theme::VscodeDark => ("#181818", "#0e0e0e", "#1f1f1f", "#0078d4"),
        Theme::NordDark => ("#2e3440", "#272c36", "#3b4252", "#88c0d0"),
    }
}

#[component]
pub fn AndroidShell(
    lists: Vec<TodoList>,
    todos: Vec<Todo>,
    dependencies: Vec<TodoDependency>,
    ai_runs: Vec<TaskAiRun>,
    today: String,
    today_label: String,
    theme: Theme,
    sync_config: GithubSyncConfigView,
    pinned_projects: Vec<i64>,
    search: String,
    on_search: EventHandler<String>,
    on_toggle: EventHandler<i64>,
    on_delete: EventHandler<i64>,
    on_edit: EventHandler<Todo>,
    on_create: EventHandler<CreateTodoInput>,
    on_new_project: EventHandler<()>,
    on_edit_project: EventHandler<TodoList>,
    on_delete_project: EventHandler<TodoList>,
    on_clear_completed: EventHandler<usize>,
    on_theme: EventHandler<Theme>,
    on_open_language: EventHandler<()>,
    on_open_about: EventHandler<()>,
    on_open_sync: EventHandler<()>,
    on_sync_now: EventHandler<()>,
    on_manage_projects: EventHandler<()>,
) -> Element {
    let mut tab = use_signal(|| AndroidTab::Tasks);
    let mut project_filter = use_signal(|| None::<i64>);
    let mut graph_project = use_signal(|| {
        if lists.iter().any(|list| list.id == INBOX_LIST_ID) {
            INBOX_LIST_ID
        } else {
            lists.first().map(|list| list.id).unwrap_or(INBOX_LIST_ID)
        }
    });
    let mut detail_id = use_signal(|| None::<i64>);
    let mut new_open = use_signal(|| false);
    let mut draft_title = use_signal(String::new);
    let mut draft_list = use_signal(|| INBOX_LIST_ID);
    let mut draft_priority = use_signal(|| Priority::Medium);
    let mut draft_due = use_signal(|| date::day_with_default_time(&today));
    let mut draft_risk = use_signal(|| date::day_with_default_time(&today));
    let mut new_error = use_signal(|| None::<String>);
    let mut selected_day = use_signal(|| None::<String>);
    let mut project_picker = use_context::<Signal<Option<ProjectPicker>>>();

    let today_iso = today.clone();
    let today_tasks: Vec<Todo> = {
        let mut items: Vec<Todo> = todos
            .iter()
            .filter(|todo| {
                view_anchor_date(todo)
                    .is_some_and(|anchor| date_part(anchor) <= date_part(&today_iso))
            })
            .cloned()
            .collect();
        sort_todos(&mut items);
        items
    };
    let today_done: Vec<Todo> = today_tasks
        .iter()
        .filter(|todo| todo.completed)
        .cloned()
        .collect();
    let hero_done = today_done.len();
    let hero_total = today_tasks.len();
    let hero_pct = if hero_total == 0 {
        0.0
    } else {
        hero_done as f32 / hero_total as f32
    };
    let ring_offset = 163.36 * (1.0 - hero_pct);
    let hero_done_label = tr("已完成", "done");

    let effective_project = project_filter()
        .filter(|id| lists.iter().any(|list| list.id == *id));
    let q = search.trim().to_lowercase();
    let mut task_items: Vec<Todo> = todos
        .iter()
        .filter(|todo| effective_project.map_or(true, |id| todo.list_id == id))
        .filter(|todo| {
            q.is_empty()
                || todo.title.to_lowercase().contains(&q)
                || richtext::plain_text(&todo.notes)
                    .to_lowercase()
                    .contains(&q)
        })
        .cloned()
        .collect();
    sort_todos(&mut task_items);
    let task_open: Vec<Todo> = task_items
        .iter()
        .filter(|todo| !todo.completed)
        .cloned()
        .collect();
    let task_done: Vec<Todo> = task_items
        .iter()
        .filter(|todo| todo.completed)
        .cloned()
        .collect();
    let all_done_count = todos.iter().filter(|todo| todo.completed).count();

    let effective_day = selected_day().unwrap_or_else(|| today.clone());
    let day_tasks: Vec<Todo> = if effective_day == today {
        today_tasks.clone()
    } else {
        let mut items: Vec<Todo> = todos
            .iter()
            .filter(|todo| {
                view_anchor_date(todo)
                    .is_some_and(|anchor| date_part(anchor) == effective_day.as_str())
            })
            .cloned()
            .collect();
        sort_todos(&mut items);
        items
    };
    let day_open: Vec<Todo> = day_tasks
        .iter()
        .filter(|todo| !todo.completed)
        .cloned()
        .collect();
    let day_done: Vec<Todo> = day_tasks
        .iter()
        .filter(|todo| todo.completed)
        .cloned()
        .collect();
    let day_is_today = effective_day == today;
    let day_section_label = if day_is_today {
        tr("今日待办", "Today's tasks").to_string()
    } else {
        tf(
            format!("{} 的待办", effective_day),
            format!("Tasks for {}", effective_day),
        )
    };
    let day_done_label = if day_is_today {
        tr("今日已完成", "Completed today").to_string()
    } else {
        tr("已完成", "Completed").to_string()
    };

    let effective_graph_project = if lists.iter().any(|list| list.id == graph_project()) {
        graph_project()
    } else {
        lists.first().map(|list| list.id).unwrap_or(INBOX_LIST_ID)
    };
    let graph_project_name = lists
        .iter()
        .find(|list| list.id == effective_graph_project)
        .map(|list| list.name.clone())
        .unwrap_or_else(|| tr("项目", "Project").to_string());

    let task_chip_lists = project_chip_lists(&lists, &pinned_projects, effective_project);
    let graph_chip_lists = project_chip_lists(&lists, &pinned_projects, Some(effective_graph_project));
    let pinned_profile_lists: Vec<TodoList> = lists
        .iter()
        .filter(|list| pinned_projects.contains(&list.id))
        .cloned()
        .collect();

    let default_list_id = effective_project.unwrap_or_else(|| {
        if tab() == AndroidTab::Graph {
            effective_graph_project
        } else {
            INBOX_LIST_ID
        }
    });

    let weeks = week_days(&today, &todos);

    let mut go_tab = move |next: AndroidTab| {
        tab.set(next);
        new_open.set(false);
        detail_id.set(None);
        reset_page_scroll();
    };
    let focus_search = move || {
        spawn(async move {
            let _ = document::eval(
                "const el = document.getElementById('android-search-input'); if (el) { el.focus(); }",
            )
            .await;
        });
    };
    let today_for_open = today.clone();
    let open_new = EventHandler::new(move |_: ()| {
        let today_default = date::day_with_default_time(&today_for_open);
        draft_title.set(String::new());
        draft_list.set(default_list_id);
        draft_priority.set(Priority::Medium);
        draft_due.set(today_default.clone());
        draft_risk.set(today_default);
        new_error.set(None);
        detail_id.set(None);
        new_open.set(true);
    });

    let tab_value = tab();
    let (eyebrow, title) = match tab_value {
        AndroidTab::Tasks => (
            today_label.clone(),
            tr("我的任务", "My tasks").to_string(),
        ),
        AndroidTab::Today => (
            tr("今日聚焦", "Today's focus").to_string(),
            tr("今天", "Today").to_string(),
        ),
        AndroidTab::Graph => (
            tf(
                format!("项目 · {graph_project_name}"),
                format!("Project · {graph_project_name}"),
            ),
            tr("依赖图谱", "Dependency graph").to_string(),
        ),
        AndroidTab::Profile => (
            tr("设置与偏好", "Settings & preferences").to_string(),
            tr("我的", "Me").to_string(),
        ),
    };

    let detail_todo = detail_id().and_then(|id| todos.iter().find(|todo| todo.id == id).cloned());
    let new_open_value = new_open();
    let new_error_value = new_error();
    let selected_day_value = selected_day();
    let draft_title_value = draft_title();
    let draft_list_value = draft_list();
    let draft_priority_value = draft_priority();
    let draft_due_value = draft_due();
    let draft_risk_value = draft_risk();

    let project_filter_value = effective_project;
    let task_lists = lists.clone();
    let task_todos = todos.clone();
    let task_dependencies = dependencies.clone();
    let task_ai_runs = ai_runs.clone();
    let search_value = search.clone();
    let tab_key = match tab_value {
        AndroidTab::Tasks => "tasks",
        AndroidTab::Today => "today",
        AndroidTab::Graph => "graph",
        AndroidTab::Profile => "profile",
    };
    let content_key = format!("android-content-{tab_key}-{}", theme.id());

    rsx! {
        div { class: "android-shell",
            header { class: "a-topbar",
                div { class: "a-topbar-row",
                    div {
                        p { class: "a-eyebrow", "{eyebrow}" }
                        h1 { class: "a-page-title", "{title}" }
                    }
                    div { class: "a-top-actions",
                        if tab_value == AndroidTab::Tasks {
                            button {
                                class: "a-icon-btn",
                                r#type: "button",
                                aria_label: tr("搜索", "Search"),
                                onclick: move |_| focus_search(),
                                Icon { name: "search", size: 19 }
                            }
                        }
                        if tab_value != AndroidTab::Profile {
                            button {
                                class: "a-icon-btn",
                                r#type: "button",
                                aria_label: tr("设置", "Settings"),
                                onclick: move |_| go_tab(AndroidTab::Profile),
                                Icon { name: "settings", size: 19 }
                            }
                        }
                    }
                }
            }

            main { key: "{content_key}", class: "a-content", id: "android-content",
                if tab_value == AndroidTab::Tasks {
                    div { class: "a-page",
                        div { class: "a-hero",
                            div {
                                div { class: "a-hero-label",
                                    Icon { name: "sparkle", size: 13 }
                                    {tr("今日进度", "Today's progress")}
                                }
                                div { class: "a-hero-num",
                                    "{hero_done}"
                                    small { "/ {hero_total} {hero_done_label}" }
                                }
                                div { class: "a-hero-sub",
                                    if hero_total == 0 {
                                        {tr("今天还没有安排任务", "Nothing scheduled for today")}
                                    } else if hero_done >= hero_total {
                                        {tr("今天的任务已全部完成", "Everything for today is done")}
                                    } else {
                                        {tf(
                                            format!("还有 {} 项等待完成", hero_total - hero_done),
                                            format!("{} left to finish", hero_total - hero_done),
                                        )}
                                    }
                                }
                            }
                            div { class: "a-ring-wrap",
                                svg { view_box: "0 0 64 64",
                                    circle { class: "a-ring-bg", cx: "32", cy: "32", r: "26" }
                                    circle {
                                        class: "a-ring-fg",
                                        cx: "32",
                                        cy: "32",
                                        r: "26",
                                        stroke_dasharray: "163.36",
                                        stroke_dashoffset: "{ring_offset:.2}",
                                    }
                                }
                                span { class: "a-ring-pct", "{ (hero_pct * 100.0).round() as u32 }%" }
                            }
                        }

                        div { class: "a-search",
                            Icon { name: "search", size: 18 }
                            input {
                                id: "android-search-input",
                                class: "a-search-input",
                                r#type: "text",
                                placeholder: tr("搜索任务…", "Search tasks…"),
                                autocomplete: "off",
                                value: "{search_value}",
                                oninput: move |event| on_search.call(event.value()),
                            }
                            if !search_value.is_empty() {
                                button {
                                    class: "a-search-clear",
                                    r#type: "button",
                                    aria_label: tr("清空搜索", "Clear search"),
                                    onclick: move |_| on_search.call(String::new()),
                                    Icon { name: "close", size: 13 }
                                }
                            }
                        }

                        div { class: "a-chips-row",
                            div { class: "a-chips",
                                button {
                                    class: if project_filter_value.is_none() { "a-chip active" } else { "a-chip" },
                                    r#type: "button",
                                    onclick: move |_| project_filter.set(None),
                                    Icon { name: "list", size: 15 }
                                    {tr("全部", "All")}
                                    span { class: "a-chip-count",
                                        "{todos.iter().filter(|todo| !todo.completed).count()}"
                                    }
                                }
                                for list in task_chip_lists.iter() {
                                    {
                                        let list_id = list.id;
                                        let list_name = list.name.clone();
                                        let list_color = list.color.clone();
                                        let active = project_filter_value == Some(list_id);
                                        let count = list_open_count(&task_todos, list_id);
                                        rsx! {
                                            button {
                                                key: "chip-{list_id}",
                                                class: if active { "a-chip active" } else { "a-chip" },
                                                r#type: "button",
                                                onclick: move |_| project_filter.set(Some(list_id)),
                                                span { class: "a-dot", style: "background: {list_color}" }
                                                "{list_name}"
                                                span { class: "a-chip-count", "{count}" }
                                            }
                                        }
                                    }
                                }
                            }
                        }

                        if !search_value.trim().is_empty() {
                            div { class: "a-result-line",
                                {tf(
                                    format!("搜索「{}」找到 {} 项任务", search_value.trim(), task_items.len()),
                                    format!("{} tasks found for \"{}\"", task_items.len(), search_value.trim()),
                                )}
                            }
                        }

                        if task_items.is_empty() {
                            if !search_value.trim().is_empty() {
                                AndroidEmpty {
                                    title: tr("没有找到相关任务", "No matching tasks").to_string(),
                                    body: tr(
                                        "换个关键词试试，或者清空搜索查看全部任务。",
                                        "Try another keyword, or clear the search to see everything.",
                                    )
                                    .to_string(),
                                    action_label: tr("清空搜索", "Clear search").to_string(),
                                    action_icon: "close",
                                    on_action: move |_| on_search.call(String::new()),
                                }
                            } else {
                                AndroidEmpty {
                                    title: tr("这里还没有任务", "No tasks here yet").to_string(),
                                    body: t("android.empty.body").to_string(),
                                    action_label: tr("添加任务", "Add task").to_string(),
                                    action_icon: "plus",
                                    on_action: move |_| open_new.call(()),
                                }
                            }
                        } else {
                            if !task_open.is_empty() {
                                AndroidTaskSection {
                                    label: tr("待办", "To do").to_string(),
                                    todos: task_open,
                                    lists: task_lists.clone(),
                                    todos_all: task_todos.clone(),
                                    dependencies: task_dependencies.clone(),
                                    ai_runs: task_ai_runs.clone(),
                                    today: today.clone(),
                                    on_toggle: move |id| on_toggle.call(id),
                                    on_open: move |id| {
                                        new_open.set(false);
                                        detail_id.set(Some(id));
                                    },
                                }
                            }
                            if !task_done.is_empty() {
                                div { class: "a-section-gap" }
                                AndroidTaskSection {
                                    label: tr("已完成", "Completed").to_string(),
                                    todos: task_done,
                                    lists: task_lists.clone(),
                                    todos_all: task_todos.clone(),
                                    dependencies: task_dependencies.clone(),
                                    ai_runs: task_ai_runs.clone(),
                                    today: today.clone(),
                                    action_label: Some(tr("清除", "Clear").to_string()),
                                    action_icon: Some("trash"),
                                    on_action: Some(EventHandler::new(move |_| {
                                        on_clear_completed.call(all_done_count)
                                    })),
                                    on_toggle: move |id| on_toggle.call(id),
                                    on_open: move |id| {
                                        new_open.set(false);
                                        detail_id.set(Some(id));
                                    },
                                }
                            }
                        }
                    }
                } else if tab_value == AndroidTab::Today {
                    div { class: "a-page",
                        div { class: "a-week",
                            for day in weeks.iter() {
                                {
                                    let iso = day.iso.clone();
                                    let is_today = day.is_today;
                                    let active = selected_day_value.as_deref() == Some(iso.as_str())
                                        || (selected_day_value.is_none() && is_today);
                                    let class = if active { "a-day today" } else { "a-day" };
                                    rsx! {
                                        button {
                                            key: "day-{iso}",
                                            class: "{class}",
                                            r#type: "button",
                                            onclick: move |_| {
                                                if is_today {
                                                    selected_day.set(None);
                                                } else {
                                                    selected_day.set(Some(iso.clone()));
                                                }
                                            },
                                            span { "{day.weekday}" }
                                            span { class: "a-day-num", "{day.number}" }
                                            span { class: if day.has_tasks { "a-day-dot" } else { "a-day-dot ghost" } }
                                        }
                                    }
                                }
                            }
                        }
                        div { class: "a-hero",
                            div {
                                div { class: "a-hero-label",
                                    Icon { name: "sparkle", size: 13 }
                                    {tr("今日进度", "Today's progress")}
                                }
                                div { class: "a-hero-num",
                                    "{hero_done}"
                                    small { "/ {hero_total} {hero_done_label}" }
                                }
                                div { class: "a-hero-sub",
                                    if hero_total == 0 {
                                        {tr("今天还没有安排任务", "Nothing scheduled for today")}
                                    } else if hero_done >= hero_total {
                                        {tr("今天的任务已全部完成", "Everything for today is done")}
                                    } else {
                                        {tf(
                                            format!("还有 {} 项等待完成", hero_total - hero_done),
                                            format!("{} left to finish", hero_total - hero_done),
                                        )}
                                    }
                                }
                            }
                            div { class: "a-ring-wrap",
                                svg { view_box: "0 0 64 64",
                                    circle { class: "a-ring-bg", cx: "32", cy: "32", r: "26" }
                                    circle {
                                        class: "a-ring-fg",
                                        cx: "32",
                                        cy: "32",
                                        r: "26",
                                        stroke_dasharray: "163.36",
                                        stroke_dashoffset: "{ring_offset:.2}",
                                    }
                                }
                                span { class: "a-ring-pct", "{ (hero_pct * 100.0).round() as u32 }%" }
                            }
                        }

                        if day_tasks.is_empty() {
                            AndroidEmpty {
                                title: tr("这一天没有安排任务", "Nothing scheduled for this day").to_string(),
                                body: tr(
                                    "给自己留点空白，或者添加一件想完成的小事。",
                                    "Leave some room, or add a small thing to finish.",
                                )
                                .to_string(),
                                action_label: tr("添加任务", "Add task").to_string(),
                                action_icon: "plus",
                                on_action: move |_| open_new.call(()),
                            }
                        } else {
                            if !day_open.is_empty() {
                                AndroidTaskSection {
                                    label: day_section_label.clone(),
                                    todos: day_open,
                                    lists: task_lists.clone(),
                                    todos_all: task_todos.clone(),
                                    dependencies: task_dependencies.clone(),
                                    ai_runs: task_ai_runs.clone(),
                                    today: today.clone(),
                                    on_toggle: move |id| on_toggle.call(id),
                                    on_open: move |id| {
                                        new_open.set(false);
                                        detail_id.set(Some(id));
                                    },
                                }
                            }
                            if !day_done.is_empty() {
                                div { class: "a-section-gap" }
                                AndroidTaskSection {
                                    label: day_done_label.clone(),
                                    todos: day_done,
                                    lists: task_lists.clone(),
                                    todos_all: task_todos.clone(),
                                    dependencies: task_dependencies.clone(),
                                    ai_runs: task_ai_runs.clone(),
                                    today: today.clone(),
                                    on_toggle: move |id| on_toggle.call(id),
                                    on_open: move |id| {
                                        new_open.set(false);
                                        detail_id.set(Some(id));
                                    },
                                }
                            }
                        }
                    }
                } else if tab_value == AndroidTab::Graph {
                    div { class: "a-page",
                        div { class: "a-chips-row",
                            div { class: "a-chips",
                                for list in graph_chip_lists.iter() {
                                    {
                                        let list_id = list.id;
                                        let list_name = list.name.clone();
                                        let list_color = list.color.clone();
                                        let active = effective_graph_project == list_id;
                                        rsx! {
                                            button {
                                                key: "graph-chip-{list_id}",
                                                class: if active { "a-chip active" } else { "a-chip" },
                                                r#type: "button",
                                                onclick: move |_| graph_project.set(list_id),
                                                span { class: "a-dot", style: "background: {list_color}" }
                                                "{list_name}"
                                            }
                                        }
                                    }
                                }
                            }
                        }
                        div { class: "a-graph-toolbar",
                            div { class: "a-graph-summary",
                                {
                                    let (scope_todos, scope_deps) = project_graph_scope(
                                        &todos,
                                        &dependencies,
                                        effective_graph_project,
                                    );
                                    let stats = graph_stats(&scope_todos, &scope_deps);
                                    tf(
                                        format!("{} 个任务 · {} 条依赖", scope_todos.len(), stats.edge_count),
                                        format!(
                                            "{} tasks · {} links",
                                            scope_todos.len(),
                                            stats.edge_count
                                        ),
                                    )
                                }
                            }
                        }
                        AndroidGraph {
                            key: "android-graph-{effective_graph_project}",
                            todos: todos.clone(),
                            dependencies: dependencies.clone(),
                            lists: lists.clone(),
                            project_id: effective_graph_project,
                            today: today.clone(),
                            on_pick_project: move |id| graph_project.set(id),
                            on_edit: move |todo| on_edit.call(todo),
                            on_toggle: move |id| on_toggle.call(id),
                            on_open_detail: move |id| {
                                new_open.set(false);
                                detail_id.set(Some(id));
                            },
                            on_new_task: move |_| open_new.call(()),
                        }
                    }
                } else {
                    div { class: "a-page",
                        div { class: "a-profile-card",
                            div { class: "a-avatar",
                                svg { view_box: "0 0 48 48",
                                    rect { x: "5", y: "7", width: "38", height: "38", rx: "12", fill: "#0E0C0B", opacity: "0.3" }
                                    rect { x: "5", y: "5", width: "38", height: "38", rx: "12", fill: "#fff", opacity: "0.22" }
                                    path {
                                        d: "M14.5 24.2l6.2 6.2L33.5 17.6",
                                        fill: "none",
                                        stroke: "#fff",
                                        stroke_width: "4.4",
                                        stroke_linecap: "round",
                                        stroke_linejoin: "round",
                                    }
                                    circle { cx: "37", cy: "11", r: "3.2", fill: "#fff", opacity: "0.9" }
                                }
                            }
                            div {
                                div { class: "a-profile-name", "Super Todo" }
                                div { class: "a-profile-sub",
                                    Icon { name: "lock", size: 12 }
                                    {tr("数据仅保存在此设备", "Data stays on this device")}
                                }
                            }
                        }

                        div { class: "a-section-label", {tr("界面风格", "Appearance")} }
                        div { class: "a-theme-grid",
                            for option in Theme::ALL {
                                {
                                    let (bg, side, surface, accent) = theme_palette(option);
                                    let selected = theme == option;
                                    let class = if selected { "a-theme-card active" } else { "a-theme-card" };
                                    let name = option.label().to_string();
                                    rsx! {
                                        button {
                                            key: "theme-{option.id()}",
                                            class: "{class}",
                                            r#type: "button",
                                            onclick: move |_| {
                                                on_theme.call(option);
                                                reset_page_scroll();
                                            },
                                            div { class: "a-theme-prev", style: "background: {bg}",
                                                div { class: "a-tp-side", style: "background: {side}",
                                                    span { class: "a-tp-dot", style: "background: {accent}" }
                                                    span { class: "a-tp-line" }
                                                    span { class: "a-tp-line short" }
                                                }
                                                div { class: "a-tp-main",
                                                    span { class: "a-tp-bar" }
                                                    span { class: "a-tp-card", style: "background: {surface}" }
                                                    span { class: "a-tp-btn", style: "background: {accent}" }
                                                }
                                            }
                                            div { class: "a-theme-name",
                                                span { "{name}" }
                                                Icon { name: "check", size: 14 }
                                            }
                                        }
                                    }
                                }
                            }
                        }

                        div { class: "a-section-label", {tr("通用设置", "General")} }
                        div { class: "a-rows",
                            button {
                                class: "a-row",
                                r#type: "button",
                                onclick: move |_| on_open_language.call(()),
                                span { class: "a-row-ic", Icon { name: "language", size: 18 } }
                                span { class: "a-row-body",
                                    div { class: "a-row-title", {tr("界面语言", "Language")} }
                                    div { class: "a-row-sub", {tr("简体中文 / English", "Simplified Chinese / English")} }
                                }
                                span { class: "a-row-end",
                                    "{current_lang().label()}"
                                    Icon { name: "chevron-right", size: 15 }
                                }
                            }
                            button {
                                class: "a-row a-about-row",
                                r#type: "button",
                                onclick: move |_| on_open_about.call(()),
                                span { class: "a-row-ic", Icon { name: "heart", size: 18 } }
                                span { class: "a-row-body",
                                    div { class: "a-row-title", {tr("关于", "About")} }
                                    div { class: "a-row-sub",
                                        {tr("感谢使用，欢迎支持开发者", "Thank you for using it; support is welcome")}
                                    }
                                }
                                span { class: "a-row-end", Icon { name: "chevron-right", size: 15 } }
                            }
                            button {
                                class: "a-row",
                                r#type: "button",
                                onclick: move |_| on_open_sync.call(()),
                                span { class: "a-row-ic", Icon { name: "cloud", size: 18 } }
                                span { class: "a-row-body",
                                    div { class: "a-row-title", {tr("GitHub 仓库同步", "GitHub repository sync")} }
                                    div { class: "a-row-sub",
                                        {tr("把本地数据库备份到指定仓库", "Back up the local database to a repository")}
                                    }
                                }
                                span { class: "a-row-end",
                                    if sync_config.enabled {
                                        {tr("已启用", "Enabled")}
                                    } else {
                                        {tr("未启用", "Off")}
                                    }
                                    Icon { name: "chevron-right", size: 15 }
                                }
                            }
                            if sync_config.enabled {
                                button {
                                    class: "a-row",
                                    r#type: "button",
                                    onclick: move |_| on_sync_now.call(()),
                                    span { class: "a-row-ic", Icon { name: "restore", size: 18 } }
                                    span { class: "a-row-body",
                                        div { class: "a-row-title", {tr("立即同步", "Sync now")} }
                                        div { class: "a-row-sub",
                                            if let Some(at) = sync_config.last_sync_at {
                                                {tf(
                                                    format!("上次同步：{}", date::format_sync_time(at)),
                                                    format!("Last synced: {}", date::format_sync_time(at)),
                                                )}
                                            } else {
                                                {tr("尚未同步", "Not synced yet")}
                                            }
                                        }
                                    }
                                    span { class: "a-row-end", Icon { name: "chevron-right", size: 15 } }
                                }
                            }
                        }

                        div { class: "a-section-label", {tr("项目", "Projects")} }
                        div { class: "a-rows",
                            button {
                                class: "a-row a-manage-projects",
                                r#type: "button",
                                onclick: move |_| on_manage_projects.call(()),
                                span { class: "a-row-ic", Icon { name: "settings", size: 18 } }
                                span { class: "a-row-body",
                                    div { class: "a-row-title", {tr("管理项目列表", "Manage project list")} }
                                    div { class: "a-row-sub",
                                        {tr("选择固定显示在任务页的项目", "Choose projects pinned to the task page")}
                                    }
                                }
                                span { class: "a-row-end", Icon { name: "chevron-right", size: 15 } }
                            }
                            for list in pinned_profile_lists.iter() {
                                {
                                    let list_id = list.id;
                                    let list_name = list.name.clone();
                                    let list_color = list.color.clone();
                                    let list_for_edit = list.clone();
                                    let list_for_delete = list.clone();
                                    let open_count = list_open_count(&todos, list_id);
                                    rsx! {
                                        div { class: "a-row a-project-row", key: "project-row-{list_id}",
                                            span { class: "a-row-ic",
                                                span { class: "a-dot", style: "background: {list_color}" }
                                            }
                                            span { class: "a-row-body",
                                                div { class: "a-row-title", "{list_name}" }
                                                div { class: "a-row-sub",
                                                    {tf(
                                                        format!("{open_count} 件待办"),
                                                        format!("{open_count} open"),
                                                    )}
                                                }
                                            }
                                            span { class: "a-row-actions",
                                                button {
                                                    class: "a-mini-btn",
                                                    r#type: "button",
                                                    aria_label: tr("编辑项目", "Edit project"),
                                                    onclick: move |_| on_edit_project.call(list_for_edit.clone()),
                                                    Icon { name: "edit", size: 15 }
                                                }
                                                if list_id != INBOX_LIST_ID {
                                                    button {
                                                        class: "a-mini-btn danger",
                                                        r#type: "button",
                                                        aria_label: tr("删除项目", "Delete project"),
                                                        onclick: move |_| on_delete_project.call(list_for_delete.clone()),
                                                        Icon { name: "trash", size: 15 }
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                            button {
                                class: "a-row a-add-project",
                                r#type: "button",
                                onclick: move |_| on_new_project.call(()),
                                span { class: "a-row-ic", Icon { name: "plus", size: 18 } }
                                span { class: "a-row-body",
                                    div { class: "a-row-title", {tr("新建项目", "New project")} }
                                    div { class: "a-row-sub", {tr("用项目给任务分组", "Group tasks into projects")} }
                                }
                            }
                        }

                        p { class: "a-foot-note",
                            if crate::api::is_ios() {
                                "Super Todo · iOS"
                            } else {
                                "Super Todo · Android"
                            }
                            br {}
                            {tr("所有数据均保存在本机，不依赖在线服务", "All data stays on this device; no online service required")}
                        }
                    }
                }
            }

            nav { class: "a-bottom-nav", aria_label: tr("主导航", "Main navigation"),
                button {
                    class: if tab_value == AndroidTab::Tasks { "a-nav-item active" } else { "a-nav-item" },
                    r#type: "button",
                    onclick: move |_| go_tab(AndroidTab::Tasks),
                    span { class: "a-nav-ic", Icon { name: "list", size: 21 } }
                    span { {tr("任务", "Tasks")} }
                }
                button {
                    class: if tab_value == AndroidTab::Today { "a-nav-item active" } else { "a-nav-item" },
                    r#type: "button",
                    onclick: move |_| go_tab(AndroidTab::Today),
                    span { class: "a-nav-ic", Icon { name: "today", size: 21 } }
                    span { {tr("今天", "Today")} }
                }
                button {
                    class: "a-fab",
                    r#type: "button",
                    aria_label: tr("新建任务", "New task"),
                    onclick: move |_| open_new.call(()),
                    Icon { name: "plus", size: 26 }
                }
                button {
                    class: if tab_value == AndroidTab::Graph { "a-nav-item active" } else { "a-nav-item" },
                    r#type: "button",
                    onclick: move |_| go_tab(AndroidTab::Graph),
                    span { class: "a-nav-ic", Icon { name: "graph", size: 21 } }
                    span { {tr("图谱", "Graph")} }
                }
                button {
                    class: if tab_value == AndroidTab::Profile { "a-nav-item active" } else { "a-nav-item" },
                    r#type: "button",
                    onclick: move |_| go_tab(AndroidTab::Profile),
                    span { class: "a-nav-ic", Icon { name: "user", size: 21 } }
                    span { {tr("我的", "Me")} }
                }
            }

            if new_open_value {
                div { class: "a-scrim", onclick: move |_| new_open.set(false) }
                section { class: "a-sheet", role: "dialog", aria_modal: "true",
                    div { class: "a-handle" }
                    div { class: "a-sheet-head",
                        h2 { {tr("新建任务", "New task")} }
                        button {
                            class: "a-sheet-close",
                            r#type: "button",
                            aria_label: tr("关闭", "Close"),
                            onclick: move |_| new_open.set(false),
                            Icon { name: "close", size: 16 }
                        }
                    }
                    div { class: "a-field",
                        label { r#for: "android-new-title", {tr("任务标题", "Task title")} }
                        input {
                            id: "android-new-title",
                            class: if new_error_value.is_some() { "a-input shake" } else { "a-input" },
                            r#type: "text",
                            placeholder: tr("想完成什么？", "What do you want to get done?"),
                            autocomplete: "off",
                            value: "{draft_title_value}",
                            oninput: move |event| draft_title.set(event.value()),
                        }
                        if let Some(message) = new_error_value.clone() {
                            p { class: "a-field-error", "{message}" }
                        }
                    }
                    div { class: "a-field",
                        label { {tr("所属项目", "Project")} }
                        {
                            let current_list = lists.iter().find(|list| list.id == draft_list_value);
                            let current_name = current_list
                                .map(|list| list.name.clone())
                                .unwrap_or_else(|| tr("选择项目", "Choose project").to_string());
                            let current_color = current_list
                                .map(|list| list.color.clone())
                                .unwrap_or_else(|| "#A79E91".to_string());
                            rsx! {
                                button {
                                    id: "android-new-project",
                                    class: "a-field-trigger",
                                    r#type: "button",
                                    aria_haspopup: "dialog",
                                    onclick: move |_| {
                                        project_picker.set(Some(ProjectPicker {
                                            trigger_id: "android-new-project".to_string(),
                                            title: tr("所属项目", "Project").to_string(),
                                            selected: Some(draft_list()),
                                            all_label: None,
                                            on_pick: EventHandler::new(move |value: Option<i64>| {
                                                if let Some(id) = value {
                                                    draft_list.set(id);
                                                }
                                            }),
                                        }));
                                    },
                                    span { class: "a-dot", style: "background: {current_color}" }
                                    span { class: "a-field-trigger-name", "{current_name}" }
                                    span { class: "a-field-trigger-end", Icon { name: "chevron-down", size: 16 } }
                                }
                            }
                        }
                    }
                    div { class: "a-field",
                        label { {tr("优先级", "Priority")} }
                        div { class: "a-seg",
                            for priority in Priority::ALL {
                                {
                                    let active = draft_priority_value == priority;
                                    let class = if active { "active" } else { "" };
                                    rsx! {
                                        button {
                                            key: "new-priority-{priority.as_str()}",
                                            class: "{class}",
                                            r#type: "button",
                                            onclick: move |_| draft_priority.set(priority),
                                            {priority_label(priority)}
                                        }
                                    }
                                }
                            }
                        }
                    }
                    div { class: "a-field",
                        label { {tr("截止日期", "Due date")} }
                        DateField {
                            id: "android-new-due".to_string(),
                            label: tr("截止日期", "Due date").to_string(),
                            value: draft_due_value.clone(),
                            today: today.clone(),
                            compact: false,
                            on_change: move |value: String| {
                                let previous_due = draft_due();
                                let previous_risk = draft_risk();
                                draft_due.set(value.clone());
                                if previous_risk.trim().is_empty() || previous_risk == previous_due {
                                    draft_risk.set(value);
                                }
                            },
                        }
                    }
                    div { class: "a-field",
                        label { {tr("风险阈值", "Risk threshold")} }
                        DateField {
                            id: "android-new-risk".to_string(),
                            label: tr("风险阈值", "Risk threshold").to_string(),
                            value: draft_risk_value.clone(),
                            today: today.clone(),
                            compact: false,
                            on_change: move |value: String| draft_risk.set(value),
                        }
                    }
                    button {
                        class: "a-btn-primary",
                        r#type: "button",
                        onclick: move |_| {
                            let due_value = draft_due();
                            let risk_value = draft_risk();
                            let due_date = (!due_value.trim().is_empty()).then_some(due_value.as_str());
                            let risk_date = (!risk_value.trim().is_empty()).then_some(risk_value.as_str());
                            let clean = match clean_todo_fields(
                                &draft_title(),
                                "",
                                due_date,
                                risk_date,
                            ) {
                                Ok(clean) => clean,
                                Err(message) => {
                                    new_error.set(Some(message));
                                    return;
                                }
                            };
                            let list_id = draft_list();
                            on_create.call(CreateTodoInput {
                                title: clean.title,
                                notes: String::new(),
                                priority: draft_priority(),
                                due_date: clean.due_date,
                                risk_date: clean.risk_date,
                                external: false,
                                list_id,
                            });
                            new_open.set(false);
                            new_error.set(None);
                            draft_title.set(String::new());
                            draft_priority.set(Priority::Medium);
                            on_search.call(String::new());
                            project_filter.set(None);
                            if tab() == AndroidTab::Profile || tab() == AndroidTab::Graph {
                                tab.set(AndroidTab::Tasks);
                            }
                            reset_page_scroll();
                        },
                        Icon { name: "plus", size: 18 }
                        {tr("添加任务", "Add task")}
                    }
                }
            }

            if let Some(todo) = detail_todo {
                {
                    let todo_id = todo.id;
                    let todo_title = todo.title.clone();
                    let completed = todo.completed;
                    let list = lists.iter().find(|list| list.id == todo.list_id).cloned();
                    let list_name = list
                        .as_ref()
                        .map(|list| list.name.clone())
                        .unwrap_or_else(|| tr("未分组", "Ungrouped").to_string());
                    let list_color = list
                        .as_ref()
                        .map(|list| list.color.clone())
                        .unwrap_or_else(|| "#A79E91".to_string());
                    let prereq_ids = direct_dependencies(todo_id, &dependencies);
                    let prereq_todos: Vec<Todo> = prereq_ids
                        .iter()
                        .filter_map(|id| todos.iter().find(|item| item.id == *id).cloned())
                        .collect();
                    let blocked_names: Vec<String> = prereq_todos
                        .iter()
                        .filter(|item| !item.completed)
                        .map(|item| item.title.clone())
                        .collect();
                    let blocked = !completed && !blocked_names.is_empty();
                    let dependent_todos: Vec<Todo> = direct_dependents(todo_id, &dependencies)
                        .iter()
                        .filter_map(|id| todos.iter().find(|item| item.id == *id).cloned())
                        .collect();
                    let status_title = if completed {
                        tr("已完成", "Completed")
                    } else if blocked {
                        tr("等待前置任务", "Waiting on prerequisites")
                    } else {
                        tr("标记为已完成", "Mark as done")
                    };
                    let status_sub = if completed {
                        tr("点击可恢复为待办", "Tap to reopen")
                    } else if blocked {
                        tr(
                            "先完成前置任务后才能勾选",
                            "Finish the prerequisites before completing this task",
                        )
                    } else {
                        tr("完成后会自动更新进度", "Progress updates automatically when done")
                    };
                    let (due_label, _) = match todo.due_date.as_deref() {
                        Some(due) => {
                            let (label, state) = date::short_due_pill(due, &today, completed);
                            (label, state)
                        }
                        None => (tr("未设置", "Not set").to_string(), "normal"),
                    };
                    let notes_plain = richtext::plain_text(&todo.notes).trim().to_string();
                    let notes_html = richtext::to_html(&todo.notes);
                    let edit_todo = todo.clone();
                    let dep_todo = todo.clone();
                    let check_class = if completed {
                        "a-check on"
                    } else if blocked {
                        "a-check blocked"
                    } else {
                        "a-check"
                    };
                    rsx! {
                        div { class: "a-scrim", onclick: move |_| detail_id.set(None) }
                        section { class: "a-sheet", role: "dialog", aria_modal: "true",
                            div { class: "a-handle" }
                            div { class: "a-sheet-head",
                                h2 { {tr("任务详情", "Task details")} }
                                button {
                                    class: "a-sheet-close",
                                    r#type: "button",
                                    aria_label: tr("关闭", "Close"),
                                    onclick: move |_| detail_id.set(None),
                                    Icon { name: "close", size: 16 }
                                }
                            }
                            h3 { class: "a-sheet-title-text", "{todo_title}" }
                            div { class: "a-detail-status",
                                button {
                                    class: "{check_class}",
                                    r#type: "button",
                                    aria_label: status_title,
                                    onclick: move |_| on_toggle.call(todo_id),
                                    if completed {
                                        Icon { name: "check", size: 17 }
                                    } else if blocked {
                                        Icon { name: "lock", size: 15 }
                                    }
                                }
                                div {
                                    div { class: "a-detail-status-title", "{status_title}" }
                                    div { class: "a-detail-status-sub", "{status_sub}" }
                                }
                            }
                            div { class: "a-info-grid",
                                div { class: "a-info",
                                    div { class: "a-info-label", {tr("所属项目", "Project")} }
                                    div { class: "a-info-value",
                                        span { class: "a-dot", style: "background: {list_color}" }
                                        "{list_name}"
                                    }
                                }
                                div { class: "a-info",
                                    div { class: "a-info-label", {tr("截止日期", "Due date")} }
                                    div { class: "a-info-value",
                                        Icon { name: "calendar", size: 14 }
                                        "{due_label}"
                                    }
                                }
                                div { class: "a-info",
                                    div { class: "a-info-label", {tr("优先级", "Priority")} }
                                    div { class: "a-info-value",
                                        Icon { name: "flag", size: 14 }
                                        {priority_label(todo.priority)}
                                    }
                                }
                                div { class: "a-info",
                                    div { class: "a-info-label", {tr("当前状态", "Status")} }
                                    div { class: "a-info-value",
                                        if completed {
                                            {tr("已完成", "Done")}
                                        } else if blocked {
                                            {tr("等待前置", "Blocked")}
                                        } else {
                                            {tr("进行中", "In progress")}
                                        }
                                    }
                                }
                            }
                            if !notes_plain.is_empty() {
                                div { class: "a-note-block",
                                    div { class: "a-note-label",
                                        Icon { name: "notes", size: 13 }
                                        {tr("备注", "Notes")}
                                    }
                                    div { class: "a-note-text a-note-rich", dangerous_inner_html: "{notes_html}" }
                                }
                            }
                            if !prereq_todos.is_empty() {
                                div { class: "a-dep-block",
                                    div { class: "a-dep-title", {tr("前置依赖", "Prerequisites")} }
                                    for dep in prereq_todos.iter() {
                                        {
                                            let dep_id = dep.id;
                                            let dep_title = dep.title.clone();
                                            let done = dep.completed;
                                            let class = if done { "a-dep-row done" } else { "a-dep-row pending" };
                                            let dep_icon = if done { "check" } else { "lock" };
                                            rsx! {
                                                button {
                                                    key: "detail-dep-{dep_id}",
                                                    class: "{class}",
                                                    r#type: "button",
                                                    onclick: move |_| detail_id.set(Some(dep_id)),
                                                    Icon { name: dep_icon, size: 14 }
                                                    "{dep_title}"
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                            if !dependent_todos.is_empty() {
                                div { class: "a-dep-block",
                                    div { class: "a-dep-title", {tr("后续任务", "Dependents")} }
                                    for dep in dependent_todos.iter() {
                                        {
                                            let dep_id = dep.id;
                                            let dep_title = dep.title.clone();
                                            let done = dep.completed;
                                            let class = if done { "a-dep-row done" } else { "a-dep-row ready" };
                                            let dep_icon = if done { "check" } else { "arrow-right" };
                                            rsx! {
                                                button {
                                                    key: "detail-dependent-{dep_id}",
                                                    class: "{class}",
                                                    r#type: "button",
                                                    onclick: move |_| detail_id.set(Some(dep_id)),
                                                    Icon { name: dep_icon, size: 14 }
                                                    "{dep_title}"
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                            div { class: "a-sheet-actions",
                                button {
                                    class: "a-btn-ghost",
                                    r#type: "button",
                                    onclick: move |_| {
                                        detail_id.set(None);
                                        on_edit.call(edit_todo.clone());
                                    },
                                    Icon { name: "edit", size: 16 }
                                    {tr("编辑任务", "Edit task")}
                                }
                                button {
                                    class: "a-btn-danger",
                                    r#type: "button",
                                    onclick: move |_| {
                                        on_delete.call(dep_todo.id);
                                        detail_id.set(None);
                                    },
                                    Icon { name: "trash", size: 16 }
                                    {tr("删除任务", "Delete task")}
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
fn AndroidEmpty(
    title: String,
    body: String,
    action_label: String,
    action_icon: &'static str,
    on_action: EventHandler<()>,
) -> Element {
    rsx! {
        div { class: "a-empty",
            div { class: "a-empty-art", Icon { name: "sparkle", size: 36 } }
            h3 { "{title}" }
            p { "{body}" }
            button { class: "a-btn-primary", r#type: "button", onclick: move |_| on_action.call(()),
                Icon { name: action_icon, size: 18 }
                "{action_label}"
            }
        }
    }
}

#[component]
#[allow(clippy::too_many_arguments)]
fn AndroidTaskSection(
    label: String,
    todos: Vec<Todo>,
    lists: Vec<TodoList>,
    todos_all: Vec<Todo>,
    dependencies: Vec<TodoDependency>,
    ai_runs: Vec<TaskAiRun>,
    today: String,
    action_label: Option<String>,
    action_icon: Option<&'static str>,
    on_action: Option<EventHandler<()>>,
    on_toggle: EventHandler<i64>,
    on_open: EventHandler<i64>,
) -> Element {
    let count = todos.len();
    rsx! {
        section { class: "a-task-section",
            div { class: "a-sec-head",
                div { class: "a-sec-title",
                    "{label}"
                    span { class: "a-sec-count", "{count}" }
                }
                if let Some(action_label) = action_label {
                    if let Some(on_action) = on_action {
                        button {
                            class: "a-sec-action",
                            r#type: "button",
                            onclick: move |_| on_action.call(()),
                            if let Some(icon) = action_icon {
                                Icon { name: icon, size: 14 }
                            }
                            "{action_label}"
                        }
                    }
                }
            }
            div { class: "a-task-list",
                for todo in todos {
                    {
                        let row_id = todo.id;
                        let row_list = lists.iter().find(|list| list.id == todo.list_id).cloned();
                        let prerequisite_ids = direct_dependencies(row_id, &dependencies);
                        let blocked_names: Vec<String> = prerequisite_ids
                            .iter()
                            .filter_map(|dep_id| {
                                let dep = todos_all.iter().find(|item| item.id == *dep_id)?;
                                if dep.completed {
                                    None
                                } else {
                                    Some(dep.title.clone())
                                }
                            })
                            .collect();
                        let ai_latest = latest_run_for_task(&ai_runs, row_id).cloned();
                        rsx! {
                            AndroidTaskCard {
                                key: "android-task-{row_id}",
                                todo: todo.clone(),
                                list: row_list,
                                today: today.clone(),
                                blocked_names: blocked_names,
                                prerequisite_count: prerequisite_ids.len(),
                                ai_latest,
                                on_toggle: move |id| on_toggle.call(id),
                                on_open: move |id| on_open.call(id),
                            }
                        }
                    }
                }
            }
        }
    }
}

#[component]
fn AndroidTaskCard(
    todo: Todo,
    list: Option<TodoList>,
    today: String,
    blocked_names: Vec<String>,
    prerequisite_count: usize,
    ai_latest: Option<TaskAiRun>,
    on_toggle: EventHandler<i64>,
    on_open: EventHandler<i64>,
) -> Element {
    let id = todo.id;
    let completed = todo.completed;
    let blocked = !completed && !blocked_names.is_empty();
    let has_notes = !richtext::plain_text(&todo.notes).trim().is_empty();
    let check_class = if completed {
        "a-check on"
    } else if blocked {
        "a-check blocked"
    } else {
        "a-check"
    };
    let check_label = if completed {
        tr("标记为未完成", "Mark as not done")
    } else if blocked {
        tr("被前置任务阻塞", "Blocked by prerequisites")
    } else {
        tr("标记为已完成", "Mark as done")
    };
    let due_info = todo
        .due_date
        .as_deref()
        .map(|due| date::short_due_pill(due, &today, completed));
    let ai_status = ai_latest.as_ref().map(|run| run.status);
    let ai_label = ai_latest.as_ref().map(|run| {
        if run.status == AiRunStatus::Succeeded {
            tr("AI 已完成", "AI done").to_string()
        } else {
            status_label(run.status).to_string()
        }
    });
    let ai_class = match ai_status {
        Some(AiRunStatus::Succeeded) => "a-meta a-chip-ok",
        Some(AiRunStatus::Failed) => "a-meta a-chip-overdue",
        Some(_) => "a-meta a-chip-warn",
        None => "a-meta",
    };

    rsx! {
        article {
            class: if completed { "a-task done" } else { "a-task" },
            onclick: move |_| on_open.call(id),
            button {
                class: "{check_class}",
                r#type: "button",
                aria_label: "{check_label}",
                onclick: move |event| {
                    event.stop_propagation();
                    on_toggle.call(id);
                },
                if completed {
                    Icon { name: "check", size: 15 }
                } else if blocked {
                    Icon { name: "lock", size: 13 }
                }
            }
            div { class: "a-task-body",
                div { class: "a-task-title", "{todo.title}" }
                div { class: "a-task-meta",
                    if let Some(list) = list {
                        span {
                            class: "a-meta a-chip-list",
                            style: "--a-c: {list.color}",
                            span { class: "a-dot", style: "background: {list.color}" }
                            "{list.name}"
                        }
                    }
                    if let Some((label, state)) = due_info {
                        {
                            let class = match state {
                                "today" => "a-meta a-chip-today",
                                "overdue" => "a-meta a-chip-overdue",
                                _ => "a-meta",
                            };
                            rsx! {
                                span { class: "{class}",
                                    Icon { name: "calendar", size: 12 }
                                    "{label}"
                                }
                            }
                        }
                    }
                    if todo.priority == Priority::High && !completed {
                        span { class: "a-meta a-chip-high",
                            Icon { name: "flag", size: 12 }
                            {tr("高优先级", "High priority")}
                        }
                    }
                    if blocked {
                        span { class: "a-meta a-chip-warn",
                            Icon { name: "lock", size: 12 }
                            {tf(
                                format!("等待 {} 项前置", blocked_names.len()),
                                format!(
                                    "{} prerequisite{} pending",
                                    blocked_names.len(),
                                    if blocked_names.len() == 1 { "" } else { "s" }
                                ),
                            )}
                        }
                    } else if prerequisite_count > 0 && !completed {
                        span { class: "a-meta a-chip-ok",
                            Icon { name: "check", size: 12 }
                            {tr("前置已就绪", "Prerequisites ready")}
                        }
                    }
                    if todo.external && !completed {
                        span { class: "a-meta", {tr("外部", "External")} }
                    }
                    if let Some(label) = ai_label {
                        span { class: "{ai_class}",
                            Icon { name: "sparkle", size: 12 }
                            "{label}"
                        }
                    }
                }
            }
            div { class: "a-task-trail",
                if has_notes {
                    span { class: "a-trail-notes", Icon { name: "notes", size: 13 } }
                }
            }
        }
    }
}

#[component]
#[allow(clippy::too_many_arguments)]
fn AndroidGraph(
    todos: Vec<Todo>,
    dependencies: Vec<TodoDependency>,
    lists: Vec<TodoList>,
    project_id: i64,
    today: String,
    on_pick_project: EventHandler<i64>,
    on_edit: EventHandler<Todo>,
    on_toggle: EventHandler<i64>,
    on_open_detail: EventHandler<i64>,
    on_new_task: EventHandler<()>,
) -> Element {
    let _ = (&lists, &on_pick_project, &today);
    let mut selected = use_signal(|| None::<i64>);
    let (scoped_todos, scoped_dependencies) =
        project_graph_scope(&todos, &dependencies, project_id);
    if scoped_todos.is_empty() {
        return rsx! {
            div { class: "a-graph-empty",
                div { class: "a-empty-art", Icon { name: "graph", size: 36 } }
                h3 { {tr("这个项目还没有任务", "This project has no tasks yet")} }
                p { {tr("添加任务并在编辑页设置前置依赖后，这里会自动生成图谱。", "Add tasks and set prerequisites in the editor; the graph appears here automatically.")} }
                button { class: "a-btn-primary", r#type: "button", onclick: move |_| on_new_task.call(()),
                    Icon { name: "plus", size: 18 }
                    {tr("添加任务", "Add task")}
                }
            }
        };
    }

    let todo_by_id: BTreeMap<i64, Todo> = scoped_todos
        .iter()
        .map(|todo| (todo.id, todo.clone()))
        .collect();
    let mut depth: BTreeMap<i64, usize> = scoped_todos
        .iter()
        .map(|todo| (todo.id, 0usize))
        .collect();
    for _ in 0..scoped_todos.len() {
        for edge in &scoped_dependencies {
            if edge.todo_id == edge.depends_on_id {
                continue;
            }
            if !todo_by_id.contains_key(&edge.todo_id)
                || !todo_by_id.contains_key(&edge.depends_on_id)
            {
                continue;
            }
            let Some(base) = depth.get(&edge.depends_on_id).copied() else {
                continue;
            };
            let next = base + 1;
            if let Some(current) = depth.get_mut(&edge.todo_id) {
                if next > *current {
                    *current = next;
                }
            }
            let _ = base;
        }
    }
    let mut columns: BTreeMap<usize, Vec<Todo>> = BTreeMap::new();
    let mut ordered = scoped_todos.clone();
    sort_todos(&mut ordered);
    for todo in ordered {
        let col = depth.get(&todo.id).copied().unwrap_or(0);
        columns.entry(col).or_default().push(todo);
    }
    let column_count = columns.len().max(1);
    let max_rows = columns.values().map(Vec::len).max().unwrap_or(1).max(1);
    let col_width = 158.0_f32;
    let row_height = 104.0_f32;
    let width = (column_count as f32 * col_width).max(360.0);
    let height = (max_rows as f32 * row_height + 72.0).max(300.0);
    let content_height = max_rows as f32 * row_height;
    let top_pad = ((height - content_height) / 2.0).max(20.0);

    let mut positions: BTreeMap<i64, (f32, f32)> = BTreeMap::new();
    for (col_index, (_, group)) in columns.iter().enumerate() {
        for (row_index, todo) in group.iter().enumerate() {
            let x = col_index as f32 * col_width + col_width / 2.0;
            let y = top_pad + row_index as f32 * row_height + row_height / 2.0;
            positions.insert(todo.id, (x, y));
        }
    }

    let selected_id = selected().filter(|id| todo_by_id.contains_key(id));
    let related_ids: BTreeSet<i64> = if let Some(id) = selected_id {
        let mut set = BTreeSet::new();
        set.insert(id);
        for dep in direct_dependencies(id, &scoped_dependencies) {
            set.insert(dep);
        }
        for dep in direct_dependents(id, &scoped_dependencies) {
            set.insert(dep);
        }
        set
    } else {
        BTreeSet::new()
    };

    struct GraphEdgeView {
        key: String,
        d: String,
        class: String,
        marker: &'static str,
    }
    let mut edges: Vec<GraphEdgeView> = Vec::new();
    let mut seen_edges: BTreeSet<(i64, i64)> = BTreeSet::new();
    for edge in &scoped_dependencies {
        if edge.todo_id == edge.depends_on_id || !seen_edges.insert((edge.depends_on_id, edge.todo_id)) {
            continue;
        }
        let (Some(&(x1, y1)), Some(&(x2, y2))) = (
            positions.get(&edge.depends_on_id),
            positions.get(&edge.todo_id),
        ) else {
            continue;
        };
        let start_x = x1 + 64.0;
        let end_x = x2 - 68.0;
        let dx = ((end_x - start_x).max(16.0)) * 0.5;
        let d = format!(
            "M {start_x:.1} {y1:.1} C {:.1} {y1:.1} {:.1} {y2:.1} {end_x:.1} {y2:.1}",
            start_x + dx,
            end_x - dx
        );
        let dependency_done = todo_by_id
            .get(&edge.depends_on_id)
            .is_some_and(|todo| todo.completed);
        let (class, marker) = if let Some(sel) = selected_id {
            if sel == edge.todo_id || sel == edge.depends_on_id {
                (
                    "a-edge hot".to_string(),
                    "a-arrow-hot",
                )
            } else {
                (
                    "a-edge dim".to_string(),
                    "a-arrow-waiting",
                )
            }
        } else if dependency_done {
            ("a-edge done".to_string(), "a-arrow-done")
        } else {
            ("a-edge waiting".to_string(), "a-arrow-waiting")
        };
        edges.push(GraphEdgeView {
            key: format!("edge-{}-{}", edge.depends_on_id, edge.todo_id),
            d,
            class,
            marker,
        });
    }

    struct GraphNodeView {
        id: i64,
        x: f32,
        y: f32,
        class: String,
        title: String,
        meta: String,
    }
    let mut nodes: Vec<GraphNodeView> = Vec::new();
    for todo in scoped_todos.iter() {
        let (x, y) = positions.get(&todo.id).copied().unwrap_or((width / 2.0, height / 2.0));
        let prereqs = direct_dependencies(todo.id, &scoped_dependencies);
        let waiting = prereqs
            .iter()
            .filter_map(|id| todo_by_id.get(id))
            .filter(|dep| !dep.completed)
            .count();
        let (state, meta) = if todo.completed {
            ("done", tr("已完成", "Done").to_string())
        } else if waiting > 0 {
            (
                "waiting",
                tf(
                    format!("等待 {} 项前置", waiting),
                    format!(
                        "{} prerequisite{} pending",
                        waiting,
                        if waiting == 1 { "" } else { "s" }
                    ),
                ),
            )
        } else {
            ("ready", tr("可开始", "Ready").to_string())
        };
        let mut class = format!("a-node {state}");
        if let Some(sel) = selected_id {
            if todo.id == sel {
                class.push_str(" selected");
            } else if related_ids.contains(&todo.id) {
                // Keep connected nodes bright.
            } else {
                class.push_str(" dim");
            }
        }
        nodes.push(GraphNodeView {
            id: todo.id,
            x,
            y,
            class,
            title: todo.title.clone(),
            meta,
        });
    }

    let visible_ids: Vec<i64> = ordered_ids(&todo_by_id, &scoped_todos);
    let path = critical_path(&visible_ids, &scoped_dependencies);
    let path_todos: Vec<Todo> = path
        .todo_ids
        .iter()
        .filter_map(|id| todo_by_id.get(id).cloned())
        .collect();
    let selected_todo = selected_id.and_then(|id| todo_by_id.get(&id).cloned());

    let width_style = format!("width: {width:.0}px; height: {height:.0}px; min-width: 100%;");
    let path_step_label = tr("步", "steps");

    rsx! {
        div { class: "a-graph-card",
            div { class: "a-graph-scroll",
                div { class: "a-graph-canvas", style: "{width_style}",
                    svg {
                        class: "a-graph-edges",
                        view_box: "0 0 {width:.0} {height:.0}",
                        preserve_aspect_ratio: "none",
                        defs {
                            marker {
                                id: "a-arrow-waiting",
                                view_box: "0 0 10 10",
                                ref_x: "8",
                                ref_y: "5",
                                marker_width: "4",
                                marker_height: "4",
                                marker_units: "userSpaceOnUse",
                                orient: "auto",
                                path { d: "M0 0L10 5L0 10z", fill: "var(--a-amber)" }
                            }
                            marker {
                                id: "a-arrow-done",
                                view_box: "0 0 10 10",
                                ref_x: "8",
                                ref_y: "5",
                                marker_width: "4",
                                marker_height: "4",
                                marker_units: "userSpaceOnUse",
                                orient: "auto",
                                path { d: "M0 0L10 5L0 10z", fill: "var(--a-green)" }
                            }
                            marker {
                                id: "a-arrow-hot",
                                view_box: "0 0 10 10",
                                ref_x: "8",
                                ref_y: "5",
                                marker_width: "4.4",
                                marker_height: "4.4",
                                marker_units: "userSpaceOnUse",
                                orient: "auto",
                                path { d: "M0 0L10 5L0 10z", fill: "var(--a-accent)" }
                            }
                        }
                        for edge in edges.iter() {
                            path {
                                key: "{edge.key}",
                                class: "{edge.class}",
                                d: "{edge.d}",
                                marker_end: "url(#{edge.marker})",
                            }
                        }
                    }
                    for node in nodes.iter() {
                        {
                            let node_id = node.id;
                            let style = format!("left: {:.1}px; top: {:.1}px;", node.x, node.y);
                            rsx! {
                                button {
                                    key: "node-{node_id}",
                                    class: "{node.class}",
                                    r#type: "button",
                                    style: "{style}",
                                    onclick: move |_| {
                                        if selected() == Some(node_id) {
                                            selected.set(None);
                                        } else {
                                            selected.set(Some(node_id));
                                        }
                                    },
                                    div { class: "a-node-title", "{node.title}" }
                                    div { class: "a-node-meta",
                                        span { class: "a-dot" }
                                        "{node.meta}"
                                    }
                                }
                            }
                        }
                    }
                }
            }
            div { class: "a-legend",
                span { i { class: "a-legend-dot ready" } {tr("可开始", "Ready")} }
                span { i { class: "a-legend-dot waiting" } {tr("等待前置", "Waiting")} }
                span { i { class: "a-legend-dot done" } {tr("已完成", "Done")} }
                span { class: "a-legend-hint", {tr("轻点节点聚焦链路", "Tap a node to focus")} }
            }
        }

        if let Some(todo) = selected_todo {
            {
                let todo_for_edit = todo.clone();
                let todo_id = todo.id;
                let completed = todo.completed;
                let prereq_todos: Vec<Todo> = direct_dependencies(todo_id, &scoped_dependencies)
                    .iter()
                    .filter_map(|id| todo_by_id.get(id).cloned())
                    .collect();
                let dep_todos: Vec<Todo> = direct_dependents(todo_id, &scoped_dependencies)
                    .iter()
                    .filter_map(|id| todo_by_id.get(id).cloned())
                    .collect();
                let blocked_names: Vec<String> = prereq_todos
                    .iter()
                    .filter(|dep| !dep.completed)
                    .map(|dep| dep.title.clone())
                    .collect();
                let blocked = !completed && !blocked_names.is_empty();
                let completed_icon = if completed { "restore" } else { "check" };
                let status_text = if completed {
                    tr("已完成", "Completed").to_string()
                } else if blocked {
                    tf(
                        format!("等待前置：{}", blocked_names.join("、")),
                        format!("Waiting on: {}", blocked_names.join(", ")),
                    )
                } else if !prereq_todos.is_empty() {
                    tr("前置已全部完成，可以开始", "All prerequisites are done; ready to start").to_string()
                } else {
                    tr("没有前置依赖，可以随时开始", "No prerequisites; ready anytime").to_string()
                };
                rsx! {
                    div { class: "a-focus-card", key: "graph-focus-{todo_id}",
                        div { class: "a-focus-head",
                            div { class: "a-focus-title", "{todo.title}" }
                            button {
                                class: "a-focus-close",
                                r#type: "button",
                                aria_label: tr("取消聚焦", "Clear focus"),
                                onclick: move |_| selected.set(None),
                                Icon { name: "close", size: 14 }
                            }
                        }
                        p { class: "a-focus-status", "{status_text}" }
                        if !prereq_todos.is_empty() {
                            div { class: "a-focus-relations",
                                span { class: "a-focus-label", {tr("前置", "Prerequisites")} }
                                for dep in prereq_todos {
                                    {
                                        let dep_icon = if dep.completed { "check" } else { "lock" };
                                        rsx! {
                                            span {
                                                key: "focus-pre-{dep.id}",
                                                class: if dep.completed { "a-rel-chip done" } else { "a-rel-chip blocked" },
                                                Icon { name: dep_icon, size: 11 }
                                                "{dep.title}"
                                            }
                                        }
                                    }
                                }
                            }
                        }
                        if !dep_todos.is_empty() {
                            div { class: "a-focus-relations",
                                span { class: "a-focus-label", {tr("后续", "Dependents")} }
                                for dep in dep_todos {
                                    {
                                        let dep_icon = if dep.completed { "check" } else { "arrow-right" };
                                        rsx! {
                                            span {
                                                key: "focus-dep-{dep.id}",
                                                class: if dep.completed { "a-rel-chip done" } else { "a-rel-chip" },
                                                Icon { name: dep_icon, size: 11 }
                                                "{dep.title}"
                                            }
                                        }
                                    }
                                }
                            }
                        }
                        div { class: "a-focus-actions",
                            button {
                                class: if blocked { "a-focus-btn primary disabled" } else { "a-focus-btn primary" },
                                r#type: "button",
                                disabled: blocked,
                                onclick: move |_| on_toggle.call(todo_id),
                                Icon { name: completed_icon, size: 14 }
                                if completed {
                                    {tr("恢复为待办", "Reopen")}
                                } else if blocked {
                                    {tr("等待前置完成", "Waiting on prerequisites")}
                                } else {
                                    {tr("标记为完成", "Mark done")}
                                }
                            }
                            button {
                                class: "a-focus-btn",
                                r#type: "button",
                                onclick: move |_| on_open_detail.call(todo_id),
                                Icon { name: "notes", size: 14 }
                                {tr("详情", "Details")}
                            }
                            button {
                                class: "a-focus-btn",
                                r#type: "button",
                                onclick: move |_| on_edit.call(todo_for_edit.clone()),
                                Icon { name: "edit", size: 14 }
                                {tr("编辑", "Edit")}
                            }
                        }
                    }
                }
            }
        } else {
            div { class: "a-keypath",
                div { class: "a-keypath-head",
                    Icon { name: "sparkle", size: 16 }
                    {tr("关键路径", "Critical path")}
                    if !path_todos.is_empty() {
                        em { "{path_todos.len()} {path_step_label}" }
                    }
                }
                if path_todos.is_empty() {
                    p { {tr("暂无依赖链路。在任务编辑页设置前置依赖后，这里会显示最长链路。", "No dependency chain yet. Add prerequisites in the task editor to see the longest chain here.")} }
                } else {
                    div { class: "a-kp-flow",
                        for (index, todo) in path_todos.iter().enumerate() {
                            {
                                let todo_id = todo.id;
                                let todo_title = todo.title.clone();
                                rsx! {
                                    span { key: "kp-item-{index}", class: "a-kp-item",
                                        if index > 0 {
                                            span { class: "a-kp-arrow",
                                                Icon { name: "arrow-right", size: 13 }
                                            }
                                        }
                                        button {
                                            class: "a-kp-step",
                                            r#type: "button",
                                            onclick: move |_| selected.set(Some(todo_id)),
                                            "{todo_title}"
                                        }
                                    }
                                }
                            }
                        }
                    }
                    p { {tr("优先推进最长依赖链路，可以减少后续任务被阻塞的时间。", "Advancing the longest chain first keeps the rest of the project from waiting.")} }
                }
            }
        }
    }
}

fn ordered_ids(todo_by_id: &BTreeMap<i64, Todo>, todos: &[Todo]) -> Vec<i64> {
    let _ = todo_by_id;
    let mut ordered = todos.to_vec();
    sort_todos(&mut ordered);
    ordered.iter().map(|todo| todo.id).collect()
}

