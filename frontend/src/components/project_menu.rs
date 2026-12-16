use dioxus::prelude::*;
use super_todo_core::TodoList;

use crate::components::icons::Icon;
use crate::focus_selector;
use crate::i18n::{tf, tr};

#[component]
pub fn ProjectMenu(
    id: String,
    label: String,
    lists: Vec<TodoList>,
    selected: Option<i64>,
    include_all: bool,
    #[props(default)] all_label: Option<String>,
    on_select: EventHandler<Option<i64>>,
) -> Element {
    let focus = format!("#{id} [aria-checked='true']");
    rsx! {
        div {
            id: "{id}",
            class: "progress-menu",
            role: "menu",
            aria_label: "{label}",
            onmounted: move |_| focus_selector(&focus),
            if include_all {
                ProjectOption {
                    name: all_label
                        .clone()
                        .unwrap_or_else(|| tr("整体进度", "Overall progress").to_string()),
                    selected: selected.is_none(),
                    on_select: move |_| on_select.call(None),
                }
            }
            for list in lists {
                ProjectOption {
                    key: "{list.id}",
                    name: list.name,
                    color: list.color,
                    selected: selected == Some(list.id),
                    on_select: move |_| on_select.call(Some(list.id)),
                }
            }
        }
    }
}

#[component]
fn ProjectOption(
    name: String,
    color: Option<String>,
    selected: bool,
    on_select: EventHandler<()>,
) -> Element {
    rsx! {
        button {
            class: "progress-option",
            role: "menuitemradio",
            r#type: "button",
            tabindex: "-1",
            title: "{name}",
            aria_checked: selected,
            onclick: move |_| on_select.call(()),
            span { class: "progress-option-symbol", aria_hidden: "true",
                if let Some(color) = color {
                    span { class: "progress-option-dot", style: "background: {color};" }
                } else {
                    Icon { name: "all", size: 14 }
                }
            }
            span { class: "progress-scope-name", "{name}" }
            if selected {
                span { class: "progress-option-check", aria_hidden: "true",
                    Icon { name: "check", size: 15 }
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
    let mut open = use_signal(|| false);
    let is_open = open();
    let menu_id = format!("{id}-menu");
    let current = lists.iter().find(|list| list.id == selected);
    let name = current.map_or(tr("选择项目", "Choose project"), |list| {
        list.name.as_str()
    });
    let focus = format!("#{id}");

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
                aria_haspopup: "menu",
                aria_expanded: is_open,
                aria_controls: "{menu_id}",
                "data-project-menu-trigger": "",
                disabled: lists.is_empty(),
                onclick: move |_| open.set(!is_open),
                if let Some(list) = current {
                    span { class: "progress-option-dot", aria_hidden: "true", style: "background: {list.color};" }
                }
                span { class: "progress-scope-name", title: "{name}", "{name}" }
                span { class: "project-field-chevron", aria_hidden: "true",
                    Icon { name: "chevron-down", size: 16 }
                }
            }
            if is_open {
                ProjectMenu {
                    id: menu_id.clone(),
                    label: tr("所属项目", "Project").to_string(),
                    lists: lists.clone(),
                    selected: Some(selected),
                    include_all: false,
                    on_select: move |id: Option<i64>| {
                        if let Some(id) = id {
                            on_change.call(id);
                        }
                        open.set(false);
                        focus_selector(&focus);
                    },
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
    let mut open = use_signal(|| false);
    let is_open = open();
    let menu_id = format!("{id}-menu");
    let current = selected.and_then(|id| lists.iter().find(|list| list.id == id));
    let name = current.map_or_else(|| tr("全部项目", "All projects"), |list| list.name.as_str());
    let focus = format!("#{id}");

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
                aria_haspopup: "menu",
                aria_expanded: is_open,
                aria_controls: "{menu_id}",
                "data-project-menu-trigger": "",
                onclick: move |_| open.set(!is_open),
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
            if is_open {
                ProjectMenu {
                    id: menu_id.clone(),
                    label: tr("按项目筛选", "Filter by project").to_string(),
                    lists: lists.clone(),
                    selected,
                    include_all: true,
                    all_label: Some(tr("全部项目", "All projects").to_string()),
                    on_select: move |id: Option<i64>| {
                        on_change.call(id);
                        open.set(false);
                        focus_selector(&focus);
                    }
                }
            }
        }
    }
}
