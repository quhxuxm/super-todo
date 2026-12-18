use dioxus::prelude::*;
use super_todo_core::TodoList;

use crate::components::icons::Icon;
use crate::focus_selector;
use crate::i18n::{tf, tr};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ProjectDialogMode {
    Select,
    Pin,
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
    selected: Option<i64>,
    pinned: Vec<i64>,
    #[props(default)] all_label: Option<String>,
    on_pick: EventHandler<Option<i64>>,
    on_toggle_pin: EventHandler<i64>,
    on_new_project: EventHandler<()>,
    on_close: EventHandler<()>,
) -> Element {
    let mut query = use_signal(String::new);
    let needle = query().trim().to_lowercase();
    let filtering = !needle.is_empty();
    let filtered: Vec<TodoList> = lists
        .iter()
        .filter(|list| !filtering || list.name.to_lowercase().contains(&needle))
        .cloned()
        .collect();
    let pinned_count = lists
        .iter()
        .filter(|list| pinned.contains(&list.id))
        .count();
    let is_pin = mode == ProjectDialogMode::Pin;
    let eyebrow = if is_pin { "PROJECTS" } else { "CHOOSE PROJECT" };
    let placeholder = tr("搜索项目…", "Search projects…");
    let empty_text = tr("没有匹配的项目", "No matching projects");

    use_effect(move || focus_selector("#project-list-search"));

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

                label { class: "project-dialog-search",
                    Icon { name: "search", size: 16 }
                    input {
                        id: "project-list-search",
                        r#type: "text",
                        autofocus: true,
                        autocomplete: "off",
                        spellcheck: "false",
                        placeholder: "{placeholder}",
                        aria_label: tr("搜索项目", "Search projects"),
                        value: "{query}",
                        oninput: move |event| query.set(event.value()),
                    }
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
                                        span { class: "project-dialog-all-icon", aria_hidden: "true",
                                            Icon { name: "all", size: 15 }
                                        }
                                        span { class: "project-dialog-name", "{label}" }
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
                    if filtered.is_empty() {
                        div { class: "project-dialog-empty", "{empty_text}" }
                    }
                    for list in filtered {
                        {
                            let id = list.id;
                            let is_selected = selected == Some(id);
                            let is_pinned = pinned.contains(&id);
                            let mut class = String::from("project-dialog-row");
                            if is_pin {
                                if is_pinned {
                                    class.push_str(" pinned");
                                }
                            } else if is_selected {
                                class.push_str(" active");
                            }
                            rsx! {
                                button {
                                    key: "{id}",
                                    class: "{class}",
                                    r#type: "button",
                                    role: if is_pin { "checkbox" } else { "option" },
                                    aria_checked: is_pinned,
                                    aria_selected: is_selected,
                                    title: "{list.name}",
                                    onclick: move |_| {
                                        if is_pin {
                                            on_toggle_pin.call(id);
                                        } else {
                                            on_pick.call(Some(id));
                                            on_close.call(());
                                        }
                                    },
                                    span { class: "project-dialog-dot", aria_hidden: "true", style: "background: {list.color};" }
                                    span { class: "project-dialog-name", "{list.name}" }
                                    if is_pin && is_pinned {
                                        span { class: "project-dialog-tag", {tr("已固定", "Pinned")} }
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
                "data-project-menu-trigger": "",
                disabled: lists.is_empty(),
                onclick: move |_| {
                    crate::blur_active_element();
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
                "data-project-menu-trigger": "",
                onclick: move |_| {
                    crate::blur_active_element();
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
