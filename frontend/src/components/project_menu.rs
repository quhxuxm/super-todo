use std::collections::{HashMap, HashSet};

use dioxus::prelude::*;
use super_todo_core::{Todo, TodoList};

use crate::components::icons::Icon;
use crate::components::project_tree::{build_project_units, ProjectUnit};
use crate::date;
use crate::focus_selector_if_desktop;
use crate::i18n::{tf, tr};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ProjectDialogMode {
    Select,
    Pin,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ProjectSortColumn {
    Name,
    CreatedAt,
    TaskCount,
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct ProjectSort {
    column: ProjectSortColumn,
    descending: bool,
}

fn toggle_project_sort(mut sort: Signal<Option<ProjectSort>>, column: ProjectSortColumn) {
    let next = match sort() {
        Some(current) if current.column == column => ProjectSort {
            column,
            descending: !current.descending,
        },
        _ => ProjectSort {
            column,
            descending: false,
        },
    };
    sort.set(Some(next));
}

fn project_sort_header(
    column: ProjectSortColumn,
    label: &'static str,
    sort_label: &'static str,
    sort_state: Option<ProjectSort>,
    sort: Signal<Option<ProjectSort>>,
) -> Element {
    let active = sort_state.is_some_and(|state| state.column == column);
    let descending = active && sort_state.is_some_and(|state| state.descending);
    let mut class = String::from("project-dialog-sort");
    if active {
        class.push_str(" active");
    }
    if column == ProjectSortColumn::TaskCount {
        class.push_str(" numeric");
    }
    let icon = if descending {
        "chevron-down"
    } else {
        "chevron-up"
    };
    rsx! {
        button {
            r#type: "button",
            class: "{class}",
            title: "{sort_label}",
            aria_label: "{sort_label}",
            onclick: move |_| toggle_project_sort(sort, column),
            span { "{label}" }
            if active {
                Icon { name: icon, size: 12 }
            }
        }
    }
}


#[derive(Clone)]
struct ProjectDialogRow {
    list: Option<TodoList>,
    label: String,
    full_name: String,
    is_group_parent: bool,
    is_child: bool,
    synthetic: bool,
    group_name: Option<String>,
    expanded: bool,
    member_ids: Vec<i64>,
}

fn prioritize_selected_unit(units: &mut Vec<ProjectUnit>, selected: Option<i64>) {
    let Some(selected_id) = selected else {
        return;
    };
    let Some(index) = units
        .iter()
        .position(|unit| unit.members().contains(&selected_id))
    else {
        return;
    };
    let mut unit = units.remove(index);
    if let ProjectUnit::Group { parent, children, .. } = &mut unit {
        if parent.as_ref().is_none_or(|list| list.id != selected_id) {
            if let Some(child_index) = children
                .iter()
                .position(|child| child.list.id == selected_id)
            {
                let child = children.remove(child_index);
                children.insert(0, child);
            }
        }
    }
    units.insert(0, unit);
}

fn project_dialog_rows(
    units: &[ProjectUnit],
    collapsed_groups: &HashSet<String>,
    filtering: bool,
    selected: Option<i64>,
) -> Vec<ProjectDialogRow> {
    let mut rows = Vec::new();
    for unit in units {
        match unit {
            ProjectUnit::Leaf { list } => rows.push(ProjectDialogRow {
                list: Some(list.clone()),
                label: list.name.clone(),
                full_name: list.name.clone(),
                is_group_parent: false,
                is_child: false,
                synthetic: false,
                group_name: None,
                expanded: false,
                member_ids: vec![list.id],
            }),
            ProjectUnit::Group {
                name,
                parent,
                children,
            } => {
                if children.is_empty() {
                    continue;
                }
                let mut member_ids = Vec::new();
                if let Some(parent) = parent {
                    member_ids.push(parent.id);
                }
                member_ids.extend(children.iter().map(|child| child.list.id));
                let contains_selected = selected.is_some_and(|id| member_ids.contains(&id));
                let expanded =
                    filtering || contains_selected || !collapsed_groups.contains(name);
                rows.push(ProjectDialogRow {
                    list: parent.clone(),
                    label: name.clone(),
                    full_name: name.clone(),
                    is_group_parent: true,
                    is_child: false,
                    synthetic: parent.is_none(),
                    group_name: Some(name.clone()),
                    expanded,
                    member_ids,
                });
                if expanded {
                    for child in children {
                        rows.push(ProjectDialogRow {
                            list: Some(child.list.clone()),
                            label: child.label.clone(),
                            full_name: child.list.name.clone(),
                            is_group_parent: false,
                            is_child: true,
                            synthetic: false,
                            group_name: Some(name.clone()),
                            expanded: false,
                            member_ids: vec![child.list.id],
                        });
                    }
                }
            }
        }
    }
    rows
}

/// A pending single-project pick requested by one `ProjectField`. The app
/// renders the dialog at the root so it centers on the viewport and its
/// backdrop is never clipped by ancestors such as the sticky composer.
#[derive(Clone)]
pub struct ProjectPicker {
    pub trigger_id: String,
    pub title: String,
    pub selected: Option<i64>,
    pub all_label: Option<String>,
    pub on_pick: EventHandler<Option<i64>>,
}

/// Project list dialog with a search box. In `Select` mode it chooses the
/// project for a task; in `Pin` mode it toggles which projects stay fixed in
/// the sidebar project list.
#[component]
pub fn ProjectListDialog(
    mode: ProjectDialogMode,
    title: String,
    lists: Vec<TodoList>,
    todos: Vec<Todo>,
    selected: Option<i64>,
    pinned: Vec<i64>,
    #[props(default)] all_label: Option<String>,
    on_pick: EventHandler<Option<i64>>,
    on_toggle_pin: EventHandler<i64>,
    on_new_project: EventHandler<()>,
    on_close: EventHandler<()>,
) -> Element {
    let mut query = use_signal(String::new);
    let mut collapsed_groups = use_signal(HashSet::<String>::new);
    let sort = use_signal(|| {
        Some(ProjectSort {
            column: ProjectSortColumn::CreatedAt,
            descending: true,
        })
    });
    let needle = query().trim().to_lowercase();
    let filtering = !needle.is_empty();
    let task_counts: HashMap<i64, usize> = todos.iter().fold(HashMap::new(), |mut counts, todo| {
        *counts.entry(todo.list_id).or_insert(0) += 1;
        counts
    });
    let sort_state = sort();
    let mut filtered: Vec<TodoList> = lists
        .iter()
        .filter(|list| !filtering || list.name.to_lowercase().contains(&needle))
        .cloned()
        .collect();
    if let Some(active_sort) = sort_state {
        filtered.sort_by(|a, b| {
            let ordering = match active_sort.column {
                ProjectSortColumn::Name => a.name.to_lowercase().cmp(&b.name.to_lowercase()),
                ProjectSortColumn::CreatedAt => a.created_at.cmp(&b.created_at),
                ProjectSortColumn::TaskCount => {
                    let a_count = task_counts.get(&a.id).copied().unwrap_or(0);
                    let b_count = task_counts.get(&b.id).copied().unwrap_or(0);
                    a_count.cmp(&b_count)
                }
            };
            if active_sort.descending {
                ordering.reverse()
            } else {
                ordering
            }
        });
    }
    let mut units = build_project_units(&filtered);
    let selected_for_order = if mode == ProjectDialogMode::Select {
        selected
    } else {
        None
    };
    prioritize_selected_unit(&mut units, selected_for_order);
    let rows = project_dialog_rows(&units, &collapsed_groups(), filtering, selected_for_order);
    let pinned_count = lists
        .iter()
        .filter(|list| pinned.contains(&list.id))
        .count();
    let is_pin = mode == ProjectDialogMode::Pin;
    let eyebrow = if is_pin { "PROJECTS" } else { "CHOOSE PROJECT" };
    let placeholder = tr("搜索项目…", "Search projects…");
    let empty_text = tr("没有匹配的项目", "No matching projects");

    rsx! {
        div { class: "modal-overlay modal-overlay-top project-dialog-overlay",
            div { class: "modal-backdrop", onclick: move |_| on_close.call(()) }
            div {
                class: "modal-card project-dialog-card",
                role: "dialog",
                aria_modal: "true",
                aria_label: "{title}",
                div { class: "modal-head",
                    div {
                        div { class: "modal-eyebrow", "{eyebrow}" }
                        h2 { class: "modal-title", "{title}" }
                    }
                    button {
                        class: "icon-btn modal-close",
                        r#type: "button",
                        title: tr("关闭", "Close"),
                        aria_label: tr("关闭", "Close"),
                        onclick: move |_| on_close.call(()),
                        Icon { name: "close", size: 18 }
                    }
                }

                div { class: "project-dialog-search",
                    Icon { name: "search", size: 16 }
                    input {
                        id: "project-list-search",
                        r#type: "text",
                        autocomplete: "off",
                        spellcheck: "false",
                        placeholder: "{placeholder}",
                        aria_label: tr("搜索项目", "Search projects"),
                        value: "{query}",
                        onmounted: move |_| focus_selector_if_desktop("#project-list-search"),
                        oninput: move |event| query.set(event.value()),
                    }
                }

                div { class: "project-dialog-table-scroll",
                div { class: "project-dialog-table",
                div { class: "project-dialog-table-head",
                    {project_sort_header(
                        ProjectSortColumn::Name,
                        tr("名字", "Name"),
                        tr("按名字排序", "Sort by name"),
                        sort_state,
                        sort,
                    )}
                    {project_sort_header(
                        ProjectSortColumn::CreatedAt,
                        tr("创建日期", "Created date"),
                        tr("按创建日期排序", "Sort by created date"),
                        sort_state,
                        sort,
                    )}
                    {project_sort_header(
                        ProjectSortColumn::TaskCount,
                        tr("任务数", "Tasks"),
                        tr("按任务数排序", "Sort by tasks"),
                        sort_state,
                        sort,
                    )}
                    span { class: "project-dialog-head-slot", aria_hidden: "true" }
                }

                div {
                    class: "project-dialog-list",
                    role: if is_pin { "group" } else { "listbox" },
                    aria_label: "{title}",
                    if !is_pin && !filtering {
                        if let Some(label) = all_label.clone() {
                            {
                                let active = selected.is_none();
                                let mut class = String::from("project-dialog-row project-dialog-all");
                                if active {
                                    class.push_str(" active");
                                }
                                rsx! {
                                    button {
                                        class: "{class}",
                                        r#type: "button",
                                        role: "option",
                                        aria_selected: active,
                                        title: "{label}",
                                        onclick: move |_| {
                                            on_pick.call(None);
                                            on_close.call(());
                                        },
                                        span { class: "project-dialog-main",
                                            span { class: "project-dialog-all-icon", aria_hidden: "true",
                                                Icon { name: "all", size: 15 }
                                            }
                                            span { class: "project-dialog-name", "{label}" }
                                        }
                                        span { class: "project-dialog-date", aria_hidden: "true", "—" }
                                        span { class: "project-dialog-count", aria_hidden: "true", "—" }
                                        if active {
                                            span { class: "project-dialog-selected-check", aria_hidden: "true",
                                                Icon { name: "check", size: 15 }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                    if rows.is_empty() {
                        div { class: "project-dialog-empty", "{empty_text}" }
                    }
                    for row in rows {
                        {
                            let row_label = row.label.clone();
                            let row_full_name = row.full_name.clone();
                            let is_child = row.is_child;
                            let is_group_parent = row.is_group_parent;
                            let synthetic = row.synthetic;
                            let expanded = row.expanded;
                            let group_for_toggle = row.group_name.clone();
                            let group_for_main = row.group_name.clone();
                            let row_key = match row.list.as_ref() {
                                Some(list) if !is_group_parent || !synthetic => format!("list:{}", list.id),
                                _ => format!("group:{}", row.full_name),
                            };
                            if is_group_parent {
                                let parent_list = row.list.clone();
                                let group_member_ids = row.member_ids.clone();
                                let active = parent_list
                                    .as_ref()
                                    .is_some_and(|list| selected == Some(list.id));
                                let pinned_members = group_member_ids
                                    .iter()
                                    .filter(|id| pinned.contains(id))
                                    .count();
                                let group_pinned = !group_member_ids.is_empty()
                                    && pinned_members == group_member_ids.len();
                                let group_partial = pinned_members > 0 && !group_pinned;
                                let aria_checked = if group_pinned {
                                    "true"
                                } else if group_partial {
                                    "mixed"
                                } else {
                                    "false"
                                };
                                let mut class =
                                    String::from("project-dialog-row project-dialog-parent");
                                if is_pin {
                                    if group_pinned {
                                        class.push_str(" pinned");
                                    } else if group_partial {
                                        class.push_str(" partial");
                                    }
                                } else if !synthetic && active {
                                    class.push_str(" active");
                                }
                                let toggle_label = if expanded {
                                    tr("折叠项目组", "Collapse group")
                                } else {
                                    tr("展开项目组", "Expand group")
                                };
                                let toggle_icon = if expanded {
                                    "chevron-down"
                                } else {
                                    "chevron-right"
                                };
                                let ids_to_toggle: Vec<i64> = if group_pinned {
                                    group_member_ids.clone()
                                } else {
                                    group_member_ids
                                        .iter()
                                        .copied()
                                        .filter(|id| !pinned.contains(id))
                                        .collect()
                                };
                                let ids_main = ids_to_toggle.clone();
                                let ids_check = ids_to_toggle.clone();
                                rsx! {
                                    div { key: "{row_key}", class: "{class}",
                                        div { class: "project-dialog-main",
                                            button {
                                                class: if expanded { "project-dialog-toggle" } else { "project-dialog-toggle collapsed" },
                                                r#type: "button",
                                                title: "{toggle_label}",
                                                aria_label: "{toggle_label}",
                                                aria_expanded: if expanded { "true" } else { "false" },
                                                onclick: move |event| {
                                                    event.stop_propagation();
                                                    if let Some(group) = group_for_toggle.clone() {
                                                        let mut groups = collapsed_groups();
                                                        if groups.contains(&group) {
                                                            groups.remove(&group);
                                                        } else {
                                                            groups.insert(group);
                                                        }
                                                        collapsed_groups.set(groups);
                                                    }
                                                },
                                                Icon { name: toggle_icon, size: 13 }
                                            }
                                            if let Some(list) = parent_list.clone() {
                                                {
                                                    let id = list.id;
                                                    let is_selected = selected == Some(id);
                                                    let pick_ids = ids_main.clone();
                                                    rsx! {
                                                        button {
                                                            class: "project-dialog-parent-main",
                                                            r#type: "button",
                                                            role: if is_pin { "checkbox" } else { "option" },
                                                            aria_checked: aria_checked,
                                                            aria_selected: is_selected,
                                                            title: "{list.name}",
                                                            onclick: move |_| {
                                                                if is_pin {
                                                                    for member_id in pick_ids.clone() {
                                                                        on_toggle_pin.call(member_id);
                                                                    }
                                                                } else {
                                                                    on_pick.call(Some(id));
                                                                    on_close.call(());
                                                                }
                                                            },
                                                            span { class: "project-dialog-dot", aria_hidden: "true", style: "background: {list.color};" }
                                                            span { class: "project-dialog-name", "{row_label}" }
                                                            if is_pin && group_pinned {
                                                                span { class: "project-dialog-tag", {tr("已固定", "Pinned")} }
                                                            }
                                                        }
                                                    }
                                                }
                                            } else if is_pin {
                                                {
                                                    let pick_ids = ids_main.clone();
                                                    rsx! {
                                                        button {
                                                            class: "project-dialog-parent-main project-dialog-synthetic-main",
                                                            r#type: "button",
                                                            role: "checkbox",
                                                            aria_checked: aria_checked,
                                                            title: "{row_full_name}",
                                                            onclick: move |_| {
                                                                for member_id in pick_ids.clone() {
                                                                    on_toggle_pin.call(member_id);
                                                                }
                                                            },
                                                            span { class: "project-dialog-dot project-dialog-group-dot", aria_hidden: "true" }
                                                            span { class: "project-dialog-name", "{row_label}" }
                                                            if group_pinned {
                                                                span { class: "project-dialog-tag", {tr("已固定", "Pinned")} }
                                                            }
                                                        }
                                                    }
                                                }
                                            } else {
                                                {
                                                    let main_toggle_group = group_for_main.clone();
                                                    rsx! {
                                                        button {
                                                            class: "project-dialog-parent-main project-dialog-synthetic-main",
                                                            r#type: "button",
                                                            title: "{row_full_name}",
                                                            aria_expanded: if expanded { "true" } else { "false" },
                                                            onclick: move |_| {
                                                                if let Some(group) = main_toggle_group.clone() {
                                                                    let mut groups = collapsed_groups();
                                                                    if groups.contains(&group) {
                                                                        groups.remove(&group);
                                                                    } else {
                                                                        groups.insert(group);
                                                                    }
                                                                    collapsed_groups.set(groups);
                                                                }
                                                            },
                                                            span { class: "project-dialog-dot project-dialog-group-dot", aria_hidden: "true" }
                                                            span { class: "project-dialog-name", "{row_label}" }
                                                        }
                                                    }
                                                }
                                            }
                                        }
                                        if let Some(list) = parent_list.as_ref() {
                                            {
                                                let id = list.id;
                                                let is_selected = selected == Some(id);
                                                let check_ids = ids_check.clone();
                                                rsx! {
                                                    span { class: "project-dialog-date",
                                                        {date::format_date(list.created_at)}
                                                    }
                                                    span { class: "project-dialog-count",
                                                        {task_counts.get(&id).copied().unwrap_or(0).to_string()}
                                                    }
                                                    if is_pin {
                                                        button {
                                                            class: "project-dialog-check-button",
                                                            r#type: "button",
                                                            title: if group_pinned {
                                                                tr("取消固定", "Unpin").to_string()
                                                            } else {
                                                                tr("固定项目", "Pin project").to_string()
                                                            },
                                                            aria_label: if group_pinned {
                                                                tr("取消固定", "Unpin").to_string()
                                                            } else {
                                                                tr("固定项目", "Pin project").to_string()
                                                            },
                                                            aria_pressed: group_pinned,
                                                            onclick: move |_| {
                                                                for member_id in check_ids.clone() {
                                                                    on_toggle_pin.call(member_id);
                                                                }
                                                            },
                                                            span { class: "project-dialog-check", aria_hidden: "true",
                                                                if group_pinned {
                                                                    Icon { name: "check", size: 13 }
                                                                } else if group_partial {
                                                                    Icon { name: "minus", size: 13 }
                                                                }
                                                            }
                                                        }
                                                    } else if is_selected {
                                                        span { class: "project-dialog-selected-check", aria_hidden: "true",
                                                            Icon { name: "check", size: 15 }
                                                        }
                                                    } else {
                                                        span { class: "project-dialog-head-slot", aria_hidden: "true" }
                                                    }
                                                }
                                            }
                                        } else {
                                            span { class: "project-dialog-date", aria_hidden: "true", "—" }
                                            span { class: "project-dialog-count", aria_hidden: "true", "—" }
                                            if is_pin {
                                                {
                                                    let check_ids = ids_check.clone();
                                                    rsx! {
                                                        button {
                                                            class: "project-dialog-check-button",
                                                            r#type: "button",
                                                            title: if group_pinned {
                                                                tr("取消固定", "Unpin").to_string()
                                                            } else {
                                                                tr("固定项目", "Pin project").to_string()
                                                            },
                                                            aria_label: if group_pinned {
                                                                tr("取消固定", "Unpin").to_string()
                                                            } else {
                                                                tr("固定项目", "Pin project").to_string()
                                                            },
                                                            aria_pressed: group_pinned,
                                                            onclick: move |_| {
                                                                for member_id in check_ids.clone() {
                                                                    on_toggle_pin.call(member_id);
                                                                }
                                                            },
                                                            span { class: "project-dialog-check", aria_hidden: "true",
                                                                if group_pinned {
                                                                    Icon { name: "check", size: 13 }
                                                                } else if group_partial {
                                                                    Icon { name: "minus", size: 13 }
                                                                }
                                                            }
                                                        }
                                                    }
                                                }
                                            } else {
                                                span { class: "project-dialog-head-slot", aria_hidden: "true" }
                                            }
                                        }
                                    }
                                }
                            } else {
                                if let Some(list) = row.list.clone() {
                                let id = list.id;
                                let is_selected = selected == Some(id);
                                let is_pinned = pinned.contains(&id);
                                let mut class = String::from("project-dialog-row");
                                if is_child {
                                    class.push_str(" project-dialog-child");
                                }
                                if is_pin {
                                    if is_pinned {
                                        class.push_str(" pinned");
                                    }
                                } else if is_selected {
                                    class.push_str(" active");
                                }
                                rsx! {
                                    button {
                                        key: "{row_key}",
                                        class: "{class}",
                                        r#type: "button",
                                        role: if is_pin { "checkbox" } else { "option" },
                                        aria_checked: is_pinned,
                                        aria_selected: is_selected,
                                        title: "{row_full_name}",
                                        onclick: move |_| {
                                            if is_pin {
                                                on_toggle_pin.call(id);
                                            } else {
                                                on_pick.call(Some(id));
                                                on_close.call(());
                                            }
                                        },
                                        span { class: "project-dialog-main",
                                            span { class: "project-dialog-dot", aria_hidden: "true", style: "background: {list.color};" }
                                            span { class: "project-dialog-name", "{row_label}" }
                                            if is_pin && is_pinned {
                                                span { class: "project-dialog-tag", {tr("已固定", "Pinned")} }
                                            }
                                        }
                                        span { class: "project-dialog-date",
                                            {date::format_date(list.created_at)}
                                        }
                                        span { class: "project-dialog-count",
                                            {task_counts.get(&id).copied().unwrap_or(0).to_string()}
                                        }
                                        if is_pin {
                                            span { class: "project-dialog-check", aria_hidden: "true",
                                                if is_pinned {
                                                    Icon { name: "check", size: 13 }
                                                }
                                            }
                                        } else if is_selected {
                                            span { class: "project-dialog-selected-check", aria_hidden: "true",
                                                Icon { name: "check", size: 15 }
                                            }
                                        }
                                    }
                                }
                                } else {
                                    {rsx! {}}
                                }
                            }
                        }
                    }
                }
                }
                }

                if is_pin {
                    div { class: "project-dialog-foot",
                        span { class: "project-dialog-hint",
                            {tf(
                                format!("已固定 {pinned_count} 个项目"),
                                format!("{pinned_count} project{} pinned", if pinned_count == 1 { "" } else { "s" }),
                            )}
                        }
                        div { class: "project-dialog-foot-actions",
                            button {
                                class: "btn-secondary project-dialog-new",
                                r#type: "button",
                                onclick: move |_| on_new_project.call(()),
                                Icon { name: "plus", size: 14 }
                                {tr("新建项目", "New project")}
                            }
                            button {
                                class: "btn-primary",
                                r#type: "button",
                                onclick: move |_| on_close.call(()),
                                {tr("完成", "Done")}
                            }
                        }
                    }
                }
            }
        }
    }
}

#[component]
pub fn ProjectField(
    id: String,
    lists: Vec<TodoList>,
    selected: i64,
    #[props(default)] compact: bool,
    on_change: EventHandler<i64>,
) -> Element {
    let mut picker = use_context::<Signal<Option<ProjectPicker>>>();
    let is_open = picker().is_some_and(|request| request.trigger_id == id);
    let current = lists.iter().find(|list| list.id == selected);
    let name = current.map_or(tr("选择项目", "Choose project"), |list| {
        list.name.as_str()
    });
    let trigger_id = id.clone();
    let on_pick = EventHandler::new(move |value: Option<i64>| {
        if let Some(id) = value {
            on_change.call(id);
        }
    });

    rsx! {
        div { class: if compact { "project-field project-field-compact" } else { "field project-field" },
            if !compact {
                label { class: "field-label", r#for: "{id}", {tr("所属项目", "Project")} }
            }
            button {
                id: "{id}",
                class: if compact { "option-field project-field-trigger" } else { "select-input project-field-trigger" },
                r#type: "button",
                aria_label: tf(
                    format!("所属项目，当前：{name}"),
                    format!("Project, current: {name}"),
                ),
                aria_haspopup: "dialog",
                aria_expanded: is_open,
                disabled: lists.is_empty(),
                onclick: move |_| {
                    picker.set(Some(ProjectPicker {
                        trigger_id: trigger_id.clone(),
                        title: tr("所属项目", "Project").to_string(),
                        selected: Some(selected),
                        all_label: None,
                        on_pick,
                    }));
                },
                if let Some(list) = current {
                    span { class: "progress-option-dot", aria_hidden: "true", style: "background: {list.color};" }
                }
                span { class: "progress-scope-name", title: "{name}", "{name}" }
                span { class: "project-field-chevron", aria_hidden: "true",
                    Icon { name: "chevron-down", size: 16 }
                }
            }
        }
    }
}

#[component]
pub fn ProjectFilter(
    id: String,
    lists: Vec<TodoList>,
    selected: Option<i64>,
    on_change: EventHandler<Option<i64>>,
) -> Element {
    let mut picker = use_context::<Signal<Option<ProjectPicker>>>();
    let is_open = picker().is_some_and(|request| request.trigger_id == id);
    let current = selected.and_then(|id| lists.iter().find(|list| list.id == id));
    let name = current.map_or_else(|| tr("全部项目", "All projects"), |list| list.name.as_str());
    let trigger_id = id.clone();

    rsx! {
        div { class: "project-field project-field-compact dep-project-filter",
            button {
                id: "{id}",
                class: "option-field project-field-trigger",
                r#type: "button",
                aria_label: tf(
                    format!("按项目筛选，当前：{name}"),
                    format!("Filter by project, current: {name}"),
                ),
                aria_haspopup: "dialog",
                aria_expanded: is_open,
                onclick: move |_| {
                    picker.set(Some(ProjectPicker {
                        trigger_id: trigger_id.clone(),
                        title: tr("按项目筛选", "Filter by project").to_string(),
                        selected,
                        all_label: Some(tr("全部项目", "All projects").to_string()),
                        on_pick: on_change,
                    }));
                },
                if let Some(list) = current {
                    span { class: "progress-option-dot", aria_hidden: "true", style: "background: {list.color};" }
                } else {
                    span { class: "progress-option-symbol", aria_hidden: "true",
                        Icon { name: "all", size: 14 }
                    }
                }
                span { class: "progress-scope-name", title: "{name}", "{name}" }
                span { class: "project-field-chevron", aria_hidden: "true",
                    Icon { name: "chevron-down", size: 16 }
                }
            }
        }
    }
}
