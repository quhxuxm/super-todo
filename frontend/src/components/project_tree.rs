use std::cell::RefCell;
use std::collections::HashSet;
use std::rc::Rc;

use dioxus::html::input_data::MouseButton;
use dioxus::prelude::*;
use dioxus::web::WebEventExt;
use super_todo_core::{list_open_count, Todo, TodoList, INBOX_LIST_ID};
use wasm_bindgen::JsCast;

use crate::components::icons::Icon;
use crate::i18n::{tf, tr};

#[derive(Clone, PartialEq, Eq)]
enum DragScope {
    Unit(String),
    Child { group: String, list_id: i64 },
}

impl DragScope {
    fn key(&self) -> String {
        match self {
            Self::Unit(key) => format!("unit:{key}"),
            Self::Child { group, list_id } => format!("child:{group}:{list_id}"),
        }
    }

    fn accepts_drop_from(&self, source: &DragScope) -> bool {
        match (source, self) {
            (Self::Unit(_), Self::Unit(_)) => true,
            (
                Self::Child {
                    group: source_group,
                    ..
                },
                Self::Child {
                    group: target_group,
                    ..
                },
            ) => source_group == target_group,
            _ => false,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum DropPosition {
    Before,
    After,
}

#[derive(Clone, PartialEq, Eq)]
struct DropTarget {
    scope: DragScope,
    position: DropPosition,
}

#[derive(Clone, PartialEq)]
struct ProjectChild {
    list: TodoList,
    label: String,
}

#[derive(Clone, PartialEq)]
enum ProjectUnit {
    Leaf {
        list: TodoList,
    },
    Group {
        name: String,
        parent: Option<TodoList>,
        children: Vec<ProjectChild>,
    },
}

impl ProjectUnit {
    fn key(&self) -> String {
        match self {
            Self::Leaf { list } => format!("leaf:{}", list.id),
            Self::Group { name, .. } => format!("group:{name}"),
        }
    }

    fn members(&self) -> Vec<i64> {
        match self {
            Self::Leaf { list } => vec![list.id],
            Self::Group {
                parent, children, ..
            } => {
                let mut ids = Vec::new();
                if let Some(parent) = parent {
                    ids.push(parent.id);
                }
                ids.extend(children.iter().map(|child| child.list.id));
                ids
            }
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum RowKind {
    Leaf,
    GroupParent,
    Child,
}

#[derive(Clone)]
struct DisplayRow {
    kind: RowKind,
    list: Option<TodoList>,
    list_id: i64,
    full_name: String,
    label: String,
    initial: String,
    color: Option<String>,
    open_count: usize,
    is_active: bool,
    synthetic: bool,
    deletable: bool,
    group_name: Option<String>,
    expanded: bool,
    drag_scope: DragScope,
}

fn split_project_name(name: &str) -> Option<(&str, &str)> {
    let (parent, child) = name.split_once('/')?;
    if parent.is_empty() || child.is_empty() {
        return None;
    }
    Some((parent, child))
}

fn ensure_group<'a>(units: &'a mut Vec<ProjectUnit>, name: &str) -> usize {
    if let Some(index) = units
        .iter()
        .position(|unit| matches!(unit, ProjectUnit::Group { name: group, .. } if group == name))
    {
        return index;
    }
    units.push(ProjectUnit::Group {
        name: name.to_string(),
        parent: None,
        children: Vec::new(),
    });
    units.len() - 1
}

fn build_project_units(lists: &[TodoList]) -> Vec<ProjectUnit> {
    let grouped_prefixes: Vec<String> = lists
        .iter()
        .filter_map(|list| split_project_name(&list.name).map(|(parent, _)| parent.to_string()))
        .fold(Vec::new(), |mut prefixes, parent| {
            if !prefixes.iter().any(|item| item == &parent) {
                prefixes.push(parent);
            }
            prefixes
        });

    let mut units = Vec::new();
    for list in lists {
        if let Some((parent_name, child_label)) = split_project_name(&list.name) {
            let index = ensure_group(&mut units, parent_name);
            if let ProjectUnit::Group { children, .. } = &mut units[index] {
                children.push(ProjectChild {
                    list: list.clone(),
                    label: child_label.to_string(),
                });
            }
        } else if grouped_prefixes.iter().any(|name| name == &list.name) {
            let index = ensure_group(&mut units, &list.name);
            if let ProjectUnit::Group { parent, .. } = &mut units[index] {
                parent.get_or_insert_with(|| list.clone());
            }
        } else {
            units.push(ProjectUnit::Leaf { list: list.clone() });
        }
    }
    units
}

fn reorder_ids(
    units: &[ProjectUnit],
    source: &DragScope,
    target: &DragScope,
    position: DropPosition,
) -> Option<Vec<i64>> {
    if source == target {
        return None;
    }
    match (source, target) {
        (DragScope::Unit(source_key), DragScope::Unit(target_key)) => {
            let mut order: Vec<String> = units.iter().map(ProjectUnit::key).collect();
            let source_index = order.iter().position(|key| key == source_key)?;
            let moved = order.remove(source_index);
            let mut insert_at = order.iter().position(|key| key == target_key)?;
            if matches!(position, DropPosition::After) {
                insert_at += 1;
            }
            order.insert(insert_at, moved);

            let mut ids = Vec::new();
            for key in order {
                let unit = units.iter().find(|unit| unit.key() == key)?;
                ids.extend(unit.members());
            }
            Some(ids)
        }
        (
            DragScope::Child {
                group: source_group,
                list_id: source_id,
            },
            DragScope::Child {
                group: target_group,
                list_id: target_id,
            },
        ) if source_group == target_group && source_id != target_id => {
            let mut reordered = units.to_vec();
            let group_index = reordered.iter().position(
                |unit| matches!(unit, ProjectUnit::Group { name, .. } if name == source_group),
            )?;
            let ProjectUnit::Group { children, .. } = &mut reordered[group_index] else {
                return None;
            };
            let source_index = children
                .iter()
                .position(|child| child.list.id == *source_id)?;
            let moved = children.remove(source_index);
            let mut insert_at = children
                .iter()
                .position(|child| child.list.id == *target_id)?;
            if matches!(position, DropPosition::After) {
                insert_at += 1;
            }
            children.insert(insert_at, moved);
            Some(flatten_unit_members(&reordered))
        }
        _ => None,
    }
}

fn flatten_unit_members(units: &[ProjectUnit]) -> Vec<i64> {
    units.iter().flat_map(ProjectUnit::members).collect()
}

fn rows_for_units(
    units: &[ProjectUnit],
    todos: &[Todo],
    active_id: Option<i64>,
    collapsed_groups: &HashSet<String>,
) -> Vec<DisplayRow> {
    let mut rows = Vec::new();
    for unit in units {
        match unit {
            ProjectUnit::Leaf { list } => {
                let initial = list
                    .name
                    .chars()
                    .next()
                    .map(|ch| ch.to_string())
                    .unwrap_or_default();
                rows.push(DisplayRow {
                    kind: RowKind::Leaf,
                    list: Some(list.clone()),
                    list_id: list.id,
                    full_name: list.name.clone(),
                    label: list.name.clone(),
                    initial,
                    color: Some(list.color.clone()),
                    open_count: list_open_count(todos, list.id),
                    is_active: active_id == Some(list.id),
                    synthetic: false,
                    deletable: list.id != INBOX_LIST_ID,
                    group_name: None,
                    expanded: false,
                    drag_scope: DragScope::Unit(format!("leaf:{}", list.id)),
                });
            }
            ProjectUnit::Group {
                name,
                parent,
                children,
            } => {
                let matching_children: Vec<&ProjectChild> = children.iter().collect();
                if matching_children.is_empty() {
                    continue;
                }
                let expanded = !collapsed_groups.contains(name);
                let synthetic = parent.is_none();
                let initial = name
                    .chars()
                    .next()
                    .map(|ch| ch.to_string())
                    .unwrap_or_default();
                let group_scope = DragScope::Unit(format!("group:{name}"));
                rows.push(DisplayRow {
                    kind: RowKind::GroupParent,
                    list: parent.clone(),
                    list_id: parent.as_ref().map(|list| list.id).unwrap_or(-1),
                    full_name: name.clone(),
                    label: name.clone(),
                    initial,
                    color: parent.as_ref().map(|list| list.color.clone()),
                    open_count: parent
                        .as_ref()
                        .map(|list| list_open_count(todos, list.id))
                        .unwrap_or(0),
                    is_active: parent
                        .as_ref()
                        .is_some_and(|list| active_id == Some(list.id)),
                    synthetic,
                    deletable: parent.as_ref().is_some_and(|list| list.id != INBOX_LIST_ID),
                    group_name: Some(name.clone()),
                    expanded,
                    drag_scope: group_scope,
                });

                if expanded {
                    for child in matching_children {
                        let list = &child.list;
                        let initial = child
                            .label
                            .chars()
                            .next()
                            .map(|ch| ch.to_string())
                            .unwrap_or_default();
                        rows.push(DisplayRow {
                            kind: RowKind::Child,
                            list: Some(list.clone()),
                            list_id: list.id,
                            full_name: list.name.clone(),
                            label: child.label.clone(),
                            initial,
                            color: Some(list.color.clone()),
                            open_count: list_open_count(todos, list.id),
                            is_active: active_id == Some(list.id),
                            synthetic: false,
                            deletable: list.id != INBOX_LIST_ID,
                            group_name: Some(name.clone()),
                            expanded: false,
                            drag_scope: DragScope::Child {
                                group: name.clone(),
                                list_id: list.id,
                            },
                        });
                    }
                }
            }
        }
    }
    rows
}

#[derive(Clone)]
struct PendingDrag {
    scope: DragScope,
    start: (f64, f64),
}

#[derive(Clone)]
struct ProjectMenuState {
    list: TodoList,
    client_x: f64,
    client_y: f64,
}

fn drop_target_at(
    row_scopes: &Rc<RefCell<Vec<DragScope>>>,
    source: &DragScope,
    point: (f64, f64),
) -> Option<DropTarget> {
    let window = web_sys::window()?;
    let document = window.document()?;
    let element = document.element_from_point(point.0 as f32, point.1 as f32)?;
    let row = element
        .closest(".project-list > .list-row")
        .ok()
        .flatten()?;
    let index = row.get_attribute("data-row-index")?.parse::<usize>().ok()?;
    let scope = row_scopes.borrow().get(index)?.clone();
    if scope == *source || !scope.accepts_drop_from(source) {
        return None;
    }
    let rect = row.get_bounding_client_rect();
    let horizontal = window
        .inner_width()
        .ok()
        .and_then(|width| width.as_f64())
        .unwrap_or(1024.0)
        <= 940.0;
    let before = if horizontal {
        point.0 < rect.left() + rect.width() / 2.0
    } else {
        point.1 < rect.top() + rect.height() / 2.0
    };
    Some(DropTarget {
        scope,
        position: if before {
            DropPosition::Before
        } else {
            DropPosition::After
        },
    })
}

#[component]
pub fn ProjectList(
    lists: Vec<TodoList>,
    todos: Vec<Todo>,
    active_id: Option<i64>,
    show_task_shortcut: bool,
    on_select: EventHandler<i64>,
    on_open_tasks: EventHandler<i64>,
    on_edit_list: EventHandler<TodoList>,
    on_view_project: EventHandler<TodoList>,
    on_delete_list: EventHandler<TodoList>,
    on_reorder_lists: EventHandler<Vec<i64>>,
) -> Element {
    let mut collapsed_groups = use_signal(HashSet::<String>::new);
    let mut pending_drag = use_signal(|| None::<PendingDrag>);
    let mut drag_source = use_signal(|| None::<DragScope>);
    let mut drop_target = use_signal(|| None::<DropTarget>);
    let mut suppress_click = use_signal(|| false);
    let mut project_menu = use_signal(|| None::<ProjectMenuState>);

    let active_group = lists
        .iter()
        .find(|list| Some(list.id) == active_id)
        .and_then(|list| split_project_name(&list.name))
        .map(|(group, _)| group.to_string());
    use_effect(use_reactive!(|(active_id, active_group)| {
        let _ = active_id;
        if let Some(group) = active_group {
            if collapsed_groups.peek().contains(&group) {
                collapsed_groups.write().remove(&group);
            }
        }
    }));

    let units = build_project_units(&lists);
    let rows = rows_for_units(&units, &todos, active_id, &collapsed_groups());
    let row_scopes = use_hook(|| Rc::new(RefCell::new(Vec::<DragScope>::new())));
    *row_scopes.borrow_mut() = rows.iter().map(|row| row.drag_scope.clone()).collect();
    let current_drag = drag_source();
    let current_drop = drop_target();

    rsx! {
        div {
            class: "project-list",
            onpointermove: {
                let row_scopes = row_scopes.clone();
                move |event| {
                    let Some(pending) = pending_drag() else {
                        return;
                    };
                    let point = event.client_coordinates();
                    if drag_source().is_none() {
                        let dx = point.x - pending.start.0;
                        let dy = point.y - pending.start.1;
                        if dx * dx + dy * dy < 25.0 {
                            return;
                        }
                        event.prevent_default();
                        suppress_click.set(true);
                        drag_source.set(Some(pending.scope.clone()));
                    }
                    let Some(source) = drag_source() else {
                        return;
                    };
                    drop_target.set(drop_target_at(
                        &row_scopes,
                        &source,
                        (point.x, point.y),
                    ));
                }
            },
            onpointerup: {
                let units = units.clone();
                move |_| {
                    if pending_drag().is_none() {
                        return;
                    }
                    if let (Some(source), Some(target)) = (drag_source(), drop_target()) {
                        if let Some(ids) = reorder_ids(
                            &units,
                            &source,
                            &target.scope,
                            target.position,
                        ) {
                            on_reorder_lists.call(ids);
                        }
                    }
                    pending_drag.set(None);
                    drag_source.set(None);
                    drop_target.set(None);
                }
            },
            onpointercancel: move |_| {
                pending_drag.set(None);
                drag_source.set(None);
                drop_target.set(None);
            },
            if rows.is_empty() {
                div { class: "project-empty", {tr("还没有固定的项目", "No pinned projects yet")} }
            }
            for (row_index, row) in rows.into_iter().enumerate() {
                {
                    let row_key = row.drag_scope.key();
                    let drop_position = current_drop
                        .as_ref()
                        .filter(|target| target.scope == row.drag_scope)
                        .map(|target| target.position);
                    let row_class = {
                        let mut class = String::from("list-row");
                        match row.kind {
                            RowKind::Leaf => {}
                            RowKind::GroupParent => class.push_str(" project-parent"),
                            RowKind::Child => class.push_str(" project-child"),
                        }
                        if row.is_active {
                            class.push_str(" active");
                        }
                        if row.synthetic {
                            class.push_str(" project-synthetic");
                        }
                        if current_drag.as_ref() == Some(&row.drag_scope) {
                            class.push_str(" dragging");
                        }
                        if let Some(position) = drop_position {
                            class.push_str(match position {
                                DropPosition::Before => " drop-before",
                                DropPosition::After => " drop-after",
                            });
                        }
                        class
                    };
                    let main_class = {
                        let mut class = String::from("list-main");
                        if row.kind == RowKind::GroupParent {
                            class.push_str(" project-group-main");
                        }
                        if row.is_active {
                            class.push_str(" active");
                        }
                        class
                    };
                    let synthetic = row.synthetic;
                    let row_list_id = row.list_id;
                    let group_for_click = row.group_name.clone();
                    let drag_scope_start = row.drag_scope.clone();
                    let mut pending_for_down = pending_drag;
                    let mut suppress_for_down = suppress_click;
                    let mut suppress_for_click = suppress_click;
                    let group_for_toggle = row.group_name.clone();
                    let toggle_expanded = row.expanded;
                    let toggle_label = if toggle_expanded {
                        tr("折叠项目组", "Collapse group")
                    } else {
                        tr("展开项目组", "Expand group")
                    };
                    let toggle_icon = if toggle_expanded {
                        "chevron-down"
                    } else {
                        "chevron-right"
                    };
                    let dot_style = match row.color.as_ref() {
                        Some(color) => format!("background: {color};"),
                        None => String::new(),
                    };
                    let menu_list = row.list.clone();
                    let mut pending_for_menu = pending_drag;
                    rsx! {
                        div {
                            key: "{row_key}",
                            class: "{row_class}",
                            "data-row-index": "{row_index}",
                            oncontextmenu: move |event| {
                                let Some(list) = menu_list.clone() else {
                                    return;
                                };
                                event.stop_propagation();
                                event.prevent_default();
                                pending_for_menu.set(None);
                                let point = event.client_coordinates();
                                project_menu.set(Some(ProjectMenuState {
                                    list,
                                    client_x: point.x,
                                    client_y: point.y,
                                }));
                            },
                            if row.kind == RowKind::GroupParent {
                                button {
                                    class: if toggle_expanded { "project-toggle" } else { "project-toggle collapsed" },
                                    r#type: "button",
                                    title: "{toggle_label}",
                                    aria_label: "{toggle_label}",
                                    aria_expanded: if toggle_expanded { "true" } else { "false" },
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
                            }
                            button {
                                class: "{main_class}",
                                r#type: "button",
                                title: "{row.full_name}",
                                aria_label: "{row.full_name}",
                                aria_current: if row.is_active { "page" } else { "false" },
                                onpointerdown: move |event| {
                                    if event.trigger_button() != Some(MouseButton::Primary) {
                                        return;
                                    }
                                    if let Some(web_event) = event.data().try_as_web_event() {
                                        // On phones the project strip is one horizontal
                                        // row: leave touch drags to native scrolling
                                        // instead of starting a reorder gesture.
                                        if web_event.pointer_type() == "touch" {
                                            return;
                                        }
                                        if let Some(target) = web_event
                                            .target()
                                            .and_then(|target| target.dyn_into::<web_sys::Element>().ok())
                                        {
                                            let capture_target = target
                                                .closest(".list-main")
                                                .ok()
                                                .flatten()
                                                .unwrap_or(target);
                                            let _ = capture_target
                                                .set_pointer_capture(web_event.pointer_id());
                                        }
                                    }
                                    let point = event.client_coordinates();
                                    suppress_for_down.set(false);
                                    pending_for_down.set(Some(PendingDrag {
                                        scope: drag_scope_start.clone(),
                                        start: (point.x, point.y),
                                    }));
                                },
                                onclick: move |_| {
                                    if suppress_for_click() {
                                        suppress_for_click.set(false);
                                        return;
                                    }
                                    if synthetic {
                                        if let Some(group) = group_for_click.clone() {
                                            let mut groups = collapsed_groups();
                                            if groups.contains(&group) {
                                                groups.remove(&group);
                                            } else {
                                                groups.insert(group);
                                            }
                                            collapsed_groups.set(groups);
                                        }
                                    } else {
                                        on_select.call(row_list_id);
                                    }
                                },
                                span {
                                    class: if row.color.is_some() { "list-dot" } else { "list-dot project-group-dot" },
                                    style: "{dot_style}",
                                }
                                span { class: "list-initial", aria_hidden: "true", "{row.initial}" }
                                span { class: "list-name", "{row.label}" }
                                if row.open_count > 0 {
                                    span { class: "list-count", "{row.open_count}" }
                                }
                            }
                            if !row.synthetic {
                                div { class: "list-actions",
                                    if show_task_shortcut {
                                        button {
                                            class: "icon-btn list-action list-open-tasks",
                                            r#type: "button",
                                            title: tr("打开任务列表", "Open task list"),
                                            aria_label: tf(
                                                format!("打开「{}」的任务列表", row.full_name),
                                                format!("Open task list for {}", row.full_name),
                                            ),
                                            onclick: move |_| on_open_tasks.call(row_list_id),
                                            Icon { name: "list", size: 13 }
                                        }
                                    }
                                    if let Some(list_value) = row.list.clone() {
                                        button {
                                            class: "icon-btn list-action",
                                            title: tr("编辑项目", "Edit project"),
                                            aria_label: tr("编辑项目", "Edit project"),
                                            onclick: move |_| on_edit_list.call(list_value.clone()),
                                            Icon { name: "edit", size: 13 }
                                        }
                                    }
                                    if row.deletable {
                                        if let Some(list_value) = row.list.clone() {
                                            button {
                                                class: "icon-btn list-action danger",
                                                title: tr("删除项目", "Delete project"),
                                                aria_label: tr("删除项目", "Delete project"),
                                                onclick: move |_| on_delete_list.call(list_value.clone()),
                                                Icon { name: "trash", size: 13 }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }

            if let Some(menu) = project_menu() {
                div {
                    class: "graph-edge-menu-layer",
                    onpointerdown: move |_| project_menu.set(None),
                    oncontextmenu: move |event| {
                        event.stop_propagation();
                        event.prevent_default();
                        project_menu.set(None);
                    },
                    div {
                        class: "graph-edge-menu graph-context-menu",
                        role: "menu",
                        aria_label: tr("项目操作", "Project actions"),
                        style: format!(
                            "left: min({:.1}px, calc(100vw - 196px)); top: min({:.1}px, calc(100vh - 96px));",
                            menu.client_x, menu.client_y
                        ),
                        onpointerdown: move |event| event.stop_propagation(),
                        button {
                            id: "project-menu-overview",
                            class: "graph-edge-menu-item graph-context-menu-item",
                            r#type: "button",
                            role: "menuitem",
                            onmounted: move |_| crate::focus_selector("#project-menu-overview"),
                            onclick: move |_| {
                                project_menu.set(None);
                                on_view_project.call(menu.list.clone());
                            },
                            Icon { name: "notes", size: 14 }
                            span { {tr("项目概况", "Project overview")} }
                        }
                    }
                }
            }
        }
    }
}
