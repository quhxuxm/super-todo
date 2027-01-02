use dioxus::prelude::*;
use std::collections::HashMap;

use super_todo_core::{
    clean_color, clean_list_name, clean_list_notes, clean_todo_fields, direct_dependencies,
    direct_dependents, is_at_risk, would_create_cycle, AppSnapshot, CreateTodoInput,
    GraphArrowDirection, Priority, RestoreTodoInput, TaskAiRun, TaskFlowInput,
    TaskFlowRecord, Todo, TodoCompletionState,
    TodoDependency, TodoList, UpdateTodoInput, LIST_NAME_MAX_CHARS, NOTES_MAX_CHARS,
    TITLE_MAX_CHARS,
};

use crate::api;
use crate::components::ai_action_modal::{
    run_meta_label, status_class, status_label, trigger_label,
};
use crate::components::date_field::DateField;
use crate::components::flow::{records_for, FlowEditorModal, FlowGroup, FlowProgressCard};
use crate::components::graph::DependencyChange;
use crate::components::icons::Icon;
use crate::components::project_menu::{ProjectField, ProjectFilter};
use crate::i18n::{priority_label, t, t_args, tf, tr};
use crate::{date, focus_selector, focus_selector_if_desktop, shorten};

const PALETTE: [&str; 7] = [
    "#E8663D", "#E0A128", "#3F9B72", "#3D9FB8", "#5B7CFA", "#8B62D9", "#D85C7A",
];

#[derive(Clone, Debug, PartialEq)]
pub enum ModalState {
    EditTodo { todo: Todo, ai_tab: bool },
    CreateTodo { list_id: i64 },
    ViewNotes(Todo),
    /// Full Markdown AI execution result opened from a task row.
    ViewAiResult(AiResultDetail),
    /// Local and GitHub backups differ; ask which version should win.
    GithubSyncConflict(super_todo_core::GithubSyncConflict),
    /// Graph-only dialog showing a task's title, notes and both dates.
    TaskOverview(Todo),
    CreateList,
    EditList(TodoList),
    ProjectNotes(TodoList),
    DeleteList(TodoList),
    CompleteList(TodoList),
    ClearCompleted(usize),
}

#[derive(Clone, Debug, PartialEq)]
pub struct AiResultDetail {
    pub todo_title: String,
    pub run: TaskAiRun,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ListFormValues {
    pub name: String,
    pub notes: String,
    pub color: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ToastTone {
    Success,
    Error,
    Info,
}

#[derive(Clone, Debug, PartialEq)]
pub enum UndoAction {
    /// Restores a deleted task together with its removed dependency edges.
    RestoreTodo(RestoreTodoInput),
    /// Applies the inverse dependency change after dragging a connection.
    Dependency(DependencyChange),
    /// Restores task fields and prerequisites before an edit.
    EditTodo(UpdateTodoInput),
    /// Restores completion flags captured before a toggle.
    ToggleCompletion(Vec<TodoCompletionState>),
    /// Restores the arrow direction before it was reversed.
    ArrowDirection(GraphArrowDirection),
    /// Restores manually dragged node positions and optionally the layout mode.
    GraphState {
        project_id: i64,
        positions: HashMap<i64, (f32, f32)>,
        layout_mode: Option<String>,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub struct Toast {
    pub id: u64,
    pub message: String,
    pub tone: ToastTone,
    pub undo: Option<UndoAction>,
}

#[component]
pub fn ToastView(
    toast: Toast,
    on_dismiss: EventHandler<()>,
    on_undo: EventHandler<UndoAction>,
) -> Element {
    let tone_class = match toast.tone {
        ToastTone::Success => "toast toast-success",
        ToastTone::Error => "toast toast-error",
        ToastTone::Info => "toast toast-info",
    };
    let icon = match toast.tone {
        ToastTone::Success => "check",
        ToastTone::Error => "alert",
        ToastTone::Info => "sparkle",
    };
    let message = toast.message.clone();
    let undo_value = toast.undo.clone();

    rsx! {
        div { class: "{tone_class}", role: "status",
            span { class: "toast-icon", Icon { name: icon, size: 16 } }
            span { class: "toast-msg", "{message}" }
            if let Some(input) = undo_value {
                button {
                    class: "toast-undo",
                    onclick: move |_| on_undo.call(input.clone()),
                    {tr("撤销", "Undo")}
                }
            }
            button {
                class: "toast-close",
                aria_label: tr("关闭提示", "Dismiss notification"),
                onclick: move |_| on_dismiss.call(()),
                Icon { name: "close", size: 14 }
            }
        }
    }
}

#[component]
pub fn ModalHost(
    modal: ModalState,
    lists: Vec<TodoList>,
    todos: Vec<Todo>,
    dependencies: Vec<TodoDependency>,
    today: String,
    busy: bool,
    server_error: Option<String>,
    on_close: EventHandler<()>,
    on_edit_todo: EventHandler<Todo>,
    on_open_todo: EventHandler<Todo>,
    on_save_todo: EventHandler<UpdateTodoInput>,
    on_delete_todo: EventHandler<i64>,
    on_save_list: EventHandler<ListFormValues>,
    on_confirm_delete_list: EventHandler<TodoList>,
    on_confirm_complete_list: EventHandler<TodoList>,
    on_confirm_clear: EventHandler<()>,
    on_snapshot: EventHandler<AppSnapshot>,
    on_created_todo: EventHandler<i64>,
    ai_runs: Vec<TaskAiRun>,
    flows: Vec<TaskFlowRecord>,
    on_save_flow: EventHandler<TaskFlowInput>,
    on_delete_flow: EventHandler<i64>,
    on_run_flow: EventHandler<(i64, Option<i64>)>,
    on_save_progress: EventHandler<(i64, i64)>,
    ai_context: String,
    rerunning_ai_run_id: Option<i64>,
    on_rerun_ai: EventHandler<i64>,
    on_resolve_sync_conflict: EventHandler<String>,
) -> Element {
    match modal {
        ModalState::EditTodo { todo, ai_tab } => {
            let key = format!("edit-todo-{}", todo.id);
            rsx! {
                EditTodoModal {
                    key: "{key}",
                    todo: todo,
                    lists: lists,
                    todos: todos,
                    dependencies: dependencies,
                    ai_runs: ai_runs,
                    today: today,
                    busy: busy,
                    initial_ai_tab: ai_tab,
                    server_error: server_error,
                    on_close: on_close,
                    on_save: on_save_todo,
                    on_delete: on_delete_todo,
                    on_snapshot: on_snapshot,
                    flows: flows,
                    on_save_flow: on_save_flow,
                    on_delete_flow: on_delete_flow,
                    on_run_flow: on_run_flow,
                    on_save_progress: on_save_progress,
                    ai_context: ai_context,
                }
            }
        }
        ModalState::CreateTodo { list_id } => {
            let key = "create-todo-modal".to_string();
            rsx! {
            CreateTaskModal {
                key: "{key}",
                lists: lists,
                default_list_id: list_id,
                fixed_list: true,
                today: today,
                on_cancel: on_close,
                on_snapshot: on_snapshot,
                on_created: move |new_id| on_created_todo.call(new_id),
            }
            }
        }
        ModalState::ViewNotes(todo) => {
            let key = format!("view-notes-{}", todo.id);
            let html = todo.notes.clone();
            let todo_for_edit = todo.clone();
            rsx! {
                NotesViewerModal {
                    key: "{key}",
                    eyebrow: "NOTES".to_string(),
                    title: tr("备注", "Notes").to_string(),
                    html: html,
                    edit_label: tr("编辑任务", "Edit task").to_string(),
                    on_close: on_close,
                    on_edit: move |_| on_edit_todo.call(todo_for_edit.clone()),
                }
            }
        }
        ModalState::ViewAiResult(detail) => {
            let rerunning = rerunning_ai_run_id == Some(detail.run.id);
            rsx! {
                AiResultModal {
                    detail,
                    rerunning,
                    on_close: on_close,
                    on_rerun: on_rerun_ai,
                }
            }
        }
        ModalState::GithubSyncConflict(conflict) => rsx! {
            GithubSyncConflictModal {
                conflict,
                on_close: on_close,
                on_resolve: on_resolve_sync_conflict,
            }
        },
        ModalState::TaskOverview(todo) => {
            let key = "task-overview";
            let todo_for_edit = todo.clone();
            rsx! {
                TaskOverviewModal {
                    key: "{key}",
                    todo: todo.clone(),
                    lists: lists.clone(),
                    todos: todos.clone(),
                    dependencies: dependencies.clone(),
                    today: today.clone(),
                    ai_runs: ai_runs.clone(),
                    on_close: on_close,
                    on_edit: move |_| on_edit_todo.call(todo_for_edit.clone()),
                    on_open_todo: on_open_todo,
                }
            }
        }
        ModalState::CreateList => rsx! {
            ListFormModal {
                editing: None,
                busy: busy,
                on_close: on_close,
                on_save: on_save_list,
            }
        },
        ModalState::EditList(list) => {
            let key = format!("edit-list-{}", list.id);
            rsx! {
                ListFormModal {
                    key: "{key}",
                    editing: Some(list),
                    busy: busy,
                    on_close: on_close,
                    on_save: on_save_list,
                }
            }
        }
        ModalState::ProjectNotes(list) => {
            let key = format!("project-notes-{}", list.id);
            rsx! {
                ProjectNotesModal {
                    key: "{key}",
                    list: list,
                    on_close: on_close,
                }
            }
        }
        ModalState::DeleteList(list) => {
            let key = format!("delete-list-{}", list.id);
            let task_count = todos.iter().filter(|todo| todo.list_id == list.id).count();
            let list_for_confirm = list.clone();
            rsx! {
                ConfirmDeleteListModal {
                    key: "{key}",
                    list: list,
                    task_count: task_count,
                    busy: busy,
                    on_close: on_close,
                    on_confirm: move |_| on_confirm_delete_list.call(list_for_confirm.clone()),
                }
            }
        }
        ModalState::CompleteList(list) => {
            let key = format!("complete-list-{}", list.id);
            let open_count = todos
                .iter()
                .filter(|todo| todo.list_id == list.id && !todo.completed)
                .count();
            let list_for_confirm = list.clone();
            rsx! {
                ConfirmCompleteListModal {
                    key: "{key}",
                    list: list,
                    open_count: open_count,
                    busy: busy,
                    on_close: on_close,
                    on_confirm: move |_| on_confirm_complete_list.call(list_for_confirm.clone()),
                }
            }
        }
        ModalState::ClearCompleted(count) => rsx! {
            ConfirmClearCompletedModal {
                count: count,
                busy: busy,
                on_close: on_close,
                on_confirm: move |_| on_confirm_clear.call(()),
            }
        },
    }
}

const RICH_EDITOR_ID: &str = "notes-rich-editor";

fn js_string(value: &str) -> String {
    serde_json::to_string(value).unwrap_or_else(|_| "\"\"".to_string())
}

fn rich_call(action: &str, command: &str, extra: &str) {
    let script = format!(
        "window.__superTodoRichText({}, {}, {}, {});",
        js_string(action),
        js_string(RICH_EDITOR_ID),
        js_string(command),
        js_string(extra)
    );
    spawn(async move {
        let _ = document::eval(&script).await;
    });
}

/// Full-screen notes editor. The task dialog keeps a short preview; writing
/// rich notes happens here so headings, lists and links have room to breathe.
/// Notes can be edited as rich text or as Markdown source.
#[component]
pub(crate) fn RichTextEditorModal(
    initial: String,
    on_done: EventHandler<String>,
    on_cancel: EventHandler<()>,
) -> Element {
    let mut link_open = use_signal(|| false);
    let mut link_url = use_signal(String::new);
    let mut image_open = use_signal(|| false);
    let mut image_url = use_signal(String::new);
    let mut table_open = use_signal(|| false);
    let mut markdown_mode = use_signal(|| false);
    let mut markdown_source = use_signal(String::new);

    let placeholder = tr(
        "在这里写备注，可加粗、列表、插入表格、链接和图片…",
        "Write notes here — bold, lists, tables, links and images…",
    );
    let markdown_placeholder = t("notes.markdown.placeholder");
    use_effect(move || {
        let html = crate::richtext::to_html(&initial);
        let script = format!(
            "if (document.activeElement && document.activeElement.blur) document.activeElement.blur(); window.__superTodoRichText(\"mount\", {}, {}, {});",
            js_string(RICH_EDITOR_ID),
            js_string(&html),
            js_string(placeholder)
        );
        spawn(async move {
            let _ = document::eval(&script).await;
        });
    });

    let open_markdown = move |_| {
        let eval = document::eval(&format!(
            "const el = document.getElementById({id}); if (!el) return \"\"; const md = window.__superTodoRichText(\"to-markdown\", {id}); window.__superTodoRichText(\"destroy\", {id}); return md;",
            id = js_string(RICH_EDITOR_ID)
        ));
        spawn(async move {
            if let Ok(markdown) = eval.join::<String>().await {
                table_open.set(false);
                link_open.set(false);
                image_open.set(false);
                markdown_source.set(markdown);
                markdown_mode.set(true);
                let _ = document::eval(
                    "setTimeout(() => { const field = document.getElementById('notes-rich-markdown'); if (field) field.focus(); }, 0);",
                )
                .await;
            }
        });
    };

    let close_markdown = move |_| {
        let html = crate::markdown::to_html(&markdown_source());
        markdown_mode.set(false);
        spawn(async move {
            let script = format!(
                "setTimeout(() => {{ window.__superTodoRichText(\"mount\", {}, {}, {}); }}, 0);",
                js_string(RICH_EDITOR_ID),
                js_string(&html),
                js_string(&placeholder)
            );
            let _ = document::eval(&script).await;
        });
    };

    let cancel = move |_| on_cancel.call(());
    let done = move |_| {
        if markdown_mode() {
            let clean = crate::markdown::to_html(&markdown_source());
            rich_call("destroy", "", "");
            on_done.call(clean);
            return;
        }
        let eval = document::eval(&format!(
            "return window.__superTodoRichText(\"read\", {});",
            js_string(RICH_EDITOR_ID)
        ));
        let commit = on_done;
        spawn(async move {
            if let Ok(html) = eval.join::<String>().await {
                let clean = crate::richtext::sanitize(&html);
                rich_call("destroy", "", "");
                commit.call(clean);
            }
        });
    };

    rsx! {
        div { class: "modal-overlay notes-editor-overlay",
            div { class: "modal-backdrop", onclick: cancel }
            div { class: "modal-card notes-editor-card", role: "dialog", aria_label: tr("富文本备注", "Rich-text notes"),
                div { class: "modal-head",
                    div {
                        div { class: "modal-eyebrow", "RICH NOTES" }
                        h2 { class: "modal-title", {tr("编辑备注", "Edit notes")} }
                    }
                    button {
                        class: "icon-btn modal-close",
                        title: tr("关闭", "Close"),
                        aria_label: tr("关闭", "Close"),
                        onclick: cancel,
                        Icon { name: "close", size: 18 }
                    }
                }

                if markdown_mode() {
                    div { class: "rich-toolbar",
                        span { class: "rich-md-hint",
                            {t("notes.markdown.hint")}
                        }
                        span { class: "rich-toolbar-spacer" }
                        button { class: "rich-tool rich-md-toggle active", r#type: "button",
                            title: t("notes.markdown.back"),
                            aria_label: t("notes.markdown.back"),
                            aria_pressed: "true",
                            onclick: close_markdown,
                            "MD" }
                    }

                    textarea {
                        id: "notes-rich-markdown",
                        class: "rich-surface rich-markdown-surface",
                        spellcheck: "false",
                        placeholder: "{markdown_placeholder}",
                        aria_label: t("notes.markdown.aria"),
                        value: "{markdown_source}",
                        oninput: move |event| markdown_source.set(event.value()),
                    }
                } else {
                    div { class: "rich-toolbar", onmousedown: move |event| event.prevent_default(),
                        button { class: "rich-tool rich-bold", r#type: "button",
                            title: tr("加粗", "Bold"), aria_label: tr("加粗", "Bold"),
                            onclick: move |_| rich_call("exec", "bold", ""), "B" }
                        button { class: "rich-tool rich-italic", r#type: "button",
                            title: tr("斜体", "Italic"), aria_label: tr("斜体", "Italic"),
                            onclick: move |_| rich_call("exec", "italic", ""), "I" }
                        button { class: "rich-tool rich-underline", r#type: "button",
                            title: tr("下划线", "Underline"), aria_label: tr("下划线", "Underline"),
                            onclick: move |_| rich_call("exec", "underline", ""), "U" }
                        button { class: "rich-tool rich-strike", r#type: "button",
                            title: tr("删除线", "Strikethrough"), aria_label: tr("删除线", "Strikethrough"),
                            onclick: move |_| rich_call("exec", "strikeThrough", ""), "S" }
                        span { class: "rich-color-wrap",
                            span { class: "rich-color-label", "A" }
                            input {
                                r#type: "color",
                                class: "rich-color-input",
                                value: "#c94b2f",
                                title: tr("文字颜色", "Text color"),
                                aria_label: tr("文字颜色", "Text color"),
                                onmousedown: move |event| {
                                    event.stop_propagation();
                                    rich_call("save-range", "", "");
                                },
                                oninput: move |event| rich_call("color", "foreColor", &event.value()),
                            }
                        }
                        span { class: "rich-color-wrap rich-color-bg",
                            span { class: "rich-color-label", "▨" }
                            input {
                                r#type: "color",
                                class: "rich-color-input",
                                value: "#fff1a8",
                                title: tr("文字背景色", "Text highlight"),
                                aria_label: tr("文字背景色", "Text highlight"),
                                onmousedown: move |event| {
                                    event.stop_propagation();
                                    rich_call("save-range", "", "");
                                },
                                oninput: move |event| rich_call("color", "hiliteColor", &event.value()),
                            }
                        }
                        span { class: "rich-sep" }
                        button { class: "rich-tool", r#type: "button",
                            title: tr("二级标题", "Heading"), aria_label: tr("二级标题", "Heading"),
                            onclick: move |_| rich_call("exec", "formatBlock", "h2"), "H2" }
                        button { class: "rich-tool", r#type: "button",
                            title: tr("正文", "Paragraph"), aria_label: tr("正文", "Paragraph"),
                            onclick: move |_| rich_call("exec", "formatBlock", "p"), "¶" }
                        span { class: "rich-sep" }
                        button { class: "rich-tool", r#type: "button",
                            title: tr("无序列表", "Bulleted list"), aria_label: tr("无序列表", "Bulleted list"),
                            onclick: move |_| rich_call("exec", "insertUnorderedList", ""), "• —" }
                        button { class: "rich-tool", r#type: "button",
                            title: tr("有序列表", "Numbered list"), aria_label: tr("有序列表", "Numbered list"),
                            onclick: move |_| rich_call("exec", "insertOrderedList", ""), "1." }
                        button { class: "rich-tool", r#type: "button",
                            title: tr("减少缩进", "Decrease indent"), aria_label: tr("减少缩进", "Decrease indent"),
                            onclick: move |_| rich_call("exec", "outdent", ""),
                            Icon { name: "indent-decrease", size: 16 } }
                        button { class: "rich-tool", r#type: "button",
                            title: tr("增加缩进", "Increase indent"), aria_label: tr("增加缩进", "Increase indent"),
                            onclick: move |_| rich_call("exec", "indent", ""),
                            Icon { name: "indent-increase", size: 16 } }
                        button { class: "rich-tool", r#type: "button",
                            title: tr("引用", "Quote"), aria_label: tr("引用", "Quote"),
                            onclick: move |_| rich_call("exec", "formatBlock", "blockquote"), "❝" }
                        button { class: "rich-tool", r#type: "button",
                            title: tr("代码", "Code"), aria_label: tr("代码", "Code"),
                            onclick: move |_| rich_call("exec", "formatBlock", "pre"), "</>" }
                        button { class: "rich-tool", r#type: "button",
                            title: tr("表格", "Table"), aria_label: tr("表格", "Table"),
                            onclick: move |_| {
                                rich_call("save-range", "", "");
                                table_open.set(!table_open());
                            },
                            Icon { name: "grid", size: 15 } }
                        span { class: "rich-sep" }
                        button { class: "rich-tool", r#type: "button",
                            title: tr("链接", "Link"), aria_label: tr("链接", "Link"),
                            onclick: move |_| {
                                rich_call("save-range", "", "");
                                link_open.set(true);
                            },
                            Icon { name: "external", size: 14 } }
                        button { class: "rich-tool", r#type: "button",
                            title: tr("插入图片", "Insert image"), aria_label: tr("插入图片", "Insert image"),
                            onclick: move |_| {
                                rich_call("save-range", "", "");
                                image_url.set(String::new());
                                image_open.set(!image_open());
                            },
                            Icon { name: "image", size: 15 } }
                        button { class: "rich-tool", r#type: "button",
                            title: tr("移除链接", "Remove link"), aria_label: tr("移除链接", "Remove link"),
                            onclick: move |_| rich_call("exec", "unlink", ""), "⤫" }
                        button { class: "rich-tool", r#type: "button",
                            title: tr("清除格式", "Clear formatting"), aria_label: tr("清除格式", "Clear formatting"),
                            onclick: move |_| rich_call("exec", "removeFormat", ""), "⌫" }
                        span { class: "rich-toolbar-spacer" }
                        button { class: "rich-tool rich-md-toggle", r#type: "button",
                            title: t("notes.markdown.mode"),
                            aria_label: t("notes.markdown.mode"),
                            aria_pressed: "false",
                            onclick: open_markdown,
                            "MD" }
                        button { class: "rich-tool", r#type: "button",
                            title: tr("撤销", "Undo"), aria_label: tr("撤销", "Undo"),
                            onclick: move |_| rich_call("exec", "undo", ""), "↶" }
                        button { class: "rich-tool", r#type: "button",
                            title: tr("重做", "Redo"), aria_label: tr("重做", "Redo"),
                            onclick: move |_| rich_call("exec", "redo", ""), "↷" }
                    }

                    if table_open() {
                        div { class: "rich-table-panel", onmousedown: move |event| event.prevent_default(),
                            div { class: "rich-table-row",
                                span { class: "rich-table-label", {tr("插入表格", "Insert table")} }
                                button { class: "rich-table-btn", r#type: "button",
                                    onclick: move |_| {
                                        rich_call("table", "2x2", "");
                                        table_open.set(false);
                                    }, "2 × 2" }
                                button { class: "rich-table-btn", r#type: "button",
                                    onclick: move |_| {
                                        rich_call("table", "3x3", "");
                                        table_open.set(false);
                                    }, "3 × 3" }
                                button { class: "rich-table-btn", r#type: "button",
                                    onclick: move |_| {
                                        rich_call("table", "4x4", "");
                                        table_open.set(false);
                                    }, "4 × 4" }
                            }
                            div { class: "rich-table-row",
                                span { class: "rich-table-label", {tr("编辑表格", "Edit table")} }
                                button { class: "rich-table-btn", r#type: "button",
                                    onclick: move |_| rich_call("table-op", "row-below", ""),
                                    {tr("添加行", "Add row")} }
                                button { class: "rich-table-btn", r#type: "button",
                                    onclick: move |_| rich_call("table-op", "col-right", ""),
                                    {tr("添加列", "Add column")} }
                                button { class: "rich-table-btn", r#type: "button",
                                    onclick: move |_| rich_call("table-op", "row-delete", ""),
                                    {tr("删除行", "Delete row")} }
                                button { class: "rich-table-btn", r#type: "button",
                                    onclick: move |_| rich_call("table-op", "col-delete", ""),
                                    {tr("删除列", "Delete column")} }
                                button { class: "rich-table-btn danger", r#type: "button",
                                    onclick: move |_| rich_call("table-op", "table-delete", ""),
                                    {tr("删除表格", "Delete table")} }
                            }
                        }
                    }

                    if link_open() {
                        form { class: "rich-link-form",
                            onsubmit: move |event| {
                                event.prevent_default();
                                let url = link_url();
                                if !url.trim().is_empty() {
                                    rich_call("link", "", &url);
                                }
                                link_url.set(String::new());
                                link_open.set(false);
                            },
                            input {
                                class: "text-input rich-link-input",
                                r#type: "text",
                                placeholder: tr("https://example.com", "https://example.com"),
                                value: "{link_url()}",
                                oninput: move |event| link_url.set(event.value()),
                            }
                            button { r#type: "submit", class: "btn-soft", {tr("插入链接", "Insert link")} }
                            button { r#type: "button", class: "btn-secondary",
                                onclick: move |_| link_open.set(false), {tr("取消", "Cancel")} }
                        }
                    }

                    if image_open() {
                        form { class: "rich-link-form",
                            onsubmit: move |event| {
                                event.prevent_default();
                                let url = image_url().trim().to_string();
                                if !url.is_empty() {
                                    rich_call("image", "", &url);
                                }
                                image_url.set(String::new());
                                image_open.set(false);
                            },
                            input {
                                class: "text-input rich-link-input",
                                r#type: "text",
                                placeholder: tr("图片链接 https://…", "Image URL https://…"),
                                value: "{image_url()}",
                                oninput: move |event| image_url.set(event.value()),
                            }
                            label { class: "btn-soft rich-file-label", r#for: "notes-image-input",
                                {tr("本地图片", "Local image")} }
                            button { r#type: "submit", class: "btn-soft", {tr("插入", "Insert")} }
                            button { r#type: "button", class: "btn-secondary",
                                onclick: move |_| image_open.set(false), {tr("取消", "Cancel")} }
                        }
                        input {
                            id: "notes-image-input",
                            class: "rich-file-input",
                            r#type: "file",
                            accept: "image/*",
                            onchange: move |_| image_open.set(false),
                        }
                    }

                    div {
                        id: RICH_EDITOR_ID,
                        class: "rich-surface",
                        contenteditable: "true",
                        role: "textbox",
                        aria_multiline: "true",
                        aria_label: tr("备注内容", "Notes content"),
                    }
                }

                div { class: "rich-footer",
                    span { class: "rich-count-wrap",
                        span { id: format!("{RICH_EDITOR_ID}-count"), class: "rich-count",
                            if markdown_mode() {
                                {super_todo_core::notes_char_count(&crate::markdown::to_html(&markdown_source())).to_string()}
                            } else {
                                "0"
                            }
                        }
                        span { class: "rich-count-max", " / {NOTES_MAX_CHARS}" }
                    }
                    div { class: "rich-footer-actions",
                        button { r#type: "button", class: "btn-secondary", onclick: cancel,
                            {tr("取消", "Cancel")} }
                        button { r#type: "button", class: "btn-primary", onclick: done,
                            {tr("完成", "Done")} }
                    }
                }
            }
        }
    }
}

/// Preview of a task's rich-text notes. Clicking the text opens a read-only
/// viewer when there is content; the explicit action opens the editor.
/// Preview of a note's rich-text content. Clicking the text opens a read-only
/// viewer when there is content; the explicit action opens the editor.
#[component]
fn NotesField(
    id: String,
    notes: String,
    on_edit: EventHandler<()>,
    on_view: EventHandler<()>,
) -> Element {
    let empty = crate::richtext::plain_text(&notes).trim().is_empty();
    let html = crate::richtext::to_html(&notes);
    let preview_label = if empty {
        tr("编辑富文本备注", "Edit rich-text notes").to_string()
    } else {
        tr("查看完整备注", "View full notes").to_string()
    };
    let preview_title = if empty {
        tr("添加备注", "Add notes")
    } else {
        tr("点击查看只读全文", "Click to view read-only notes")
    };
    let edit_label = tr("编辑富文本备注", "Edit rich-text notes");
    rsx! {
        div { class: "notes-field",
            div {
                class: "notes-field-preview",
                id: "{id}",
                role: "button",
                tabindex: "0",
                aria_label: "{preview_label}",
                title: preview_title,
                onclick: move |_| {
                    if empty {
                        on_edit.call(());
                    } else {
                        on_view.call(());
                    }
                },
                onkeydown: move |event| {
                    if event.key() == Key::Enter {
                        event.prevent_default();
                        if empty {
                            on_edit.call(());
                        } else {
                            on_view.call(());
                        }
                    }
                },
                if empty {
                    span { class: "notes-field-placeholder", {tr("补充细节、链接或下一步行动…", "Add details, links or next steps…")} }
                } else {
                    div { class: "notes-rich notes-field-rich", dangerous_inner_html: "{html}" }
                }
            }
            button {
                r#type: "button",
                class: "notes-field-action",
                title: "{edit_label}",
                aria_label: "{edit_label}",
                onclick: move |_| on_edit.call(()),
                Icon { name: "edit", size: 14 }
                {tr("编辑", "Edit")}
            }
        }
    }
}

#[component]
pub(crate) fn NotesViewerModal(
    eyebrow: String,
    title: String,
    html: String,
    edit_label: String,
    on_close: EventHandler<()>,
    on_edit: EventHandler<()>,
) -> Element {
    let clean = crate::richtext::to_html(&html);
    let close = move |_| on_close.call(());
    rsx! {
        div { class: "modal-overlay notes-editor-overlay", role: "dialog", aria_label: "{title}",
            div { class: "modal-backdrop", onclick: close }
            div { class: "modal-card notes-viewer-card",
                div { class: "modal-head",
                    div {
                        div { class: "modal-eyebrow", "{eyebrow}" }
                        h2 { class: "modal-title", "{title}" }
                    }
                    button {
                        class: "icon-btn modal-close",
                        title: tr("关闭", "Close"),
                        aria_label: tr("关闭", "Close"),
                        onclick: close,
                        Icon { name: "close", size: 18 }
                    }
                }

                div {
                    class: "rich-surface notes-viewer-surface",
                    dangerous_inner_html: "{clean}",
                }

                div { class: "rich-footer",
                    span { class: "rich-count-wrap", {tr("只读预览", "Read-only preview")} }
                    div { class: "rich-footer-actions",
                        button { r#type: "button", class: "btn-secondary", onclick: close,
                            {tr("关闭", "Close")} }
                        button { r#type: "button", class: "btn-primary", onclick: move |_| on_edit.call(()),
                            "{edit_label}" }
                    }
                }
            }
        }
    }
}

#[component]
fn AiResultModal(
    detail: AiResultDetail,
    rerunning: bool,
    on_close: EventHandler<()>,
    on_rerun: EventHandler<i64>,
) -> Element {
    let run = detail.run;
    let text = if !run.result.trim().is_empty() {
        run.result.clone()
    } else if !run.error.trim().is_empty() {
        run.error.clone()
    } else {
        status_label(run.status).to_string()
    };
    let html = crate::markdown::to_html(&text);
    let trigger = trigger_label(run.trigger).to_string();
    let status = status_label(run.status).to_string();
    let status_kind = status_class(run.status);
    let meta = run_meta_label(&run);
    let close = move |_| on_close.call(());

    rsx! {
        div { class: "modal-overlay notes-editor-overlay", role: "presentation",
            div { class: "modal-backdrop", onclick: close }
            div { class: "modal-card notes-viewer-card ai-result-modal", role: "dialog",
                aria_modal: "true", aria_label: t("ai.detail.title"),
                div { class: "modal-head",
                    div { class: "ai-result-modal-head-copy",
                        div { class: "modal-eyebrow", "AI RESULT" }
                        h2 { class: "modal-title", {t("ai.detail.title")} }
                        div { class: "ai-result-modal-subtitle", "{detail.todo_title}" }
                    }
                    button {
                        class: "icon-btn modal-close",
                        title: t("ai.detail.close"),
                        aria_label: t("ai.detail.close"),
                        onclick: close,
                        Icon { name: "close", size: 18 }
                    }
                }
                div { class: "ai-result-modal-meta",
                    span { class: "task-ai-result-trigger", "{trigger}" }
                    span { class: "task-ai-result-status {status_kind}", "{status}" }
                    span { class: "task-ai-result-meta", "{meta}" }
                }
                div { class: "rich-surface notes-viewer-surface ai-result-modal-body",
                    dangerous_inner_html: "{html}",
                }
                div { class: "rich-footer",
                    span { class: "rich-count-wrap", {tr("只读预览", "Read-only preview")} }
                    div { class: "rich-footer-actions",
                        button {
                            r#type: "button",
                            class: "btn-primary",
                            disabled: rerunning,
                            onclick: move |_| on_rerun.call(run.id),
                            if rerunning {
                                {t("ai.running.rerunning")}
                            } else {
                                {t("ai.running.rerun")}
                            }
                        }
                        button { r#type: "button", class: "btn-secondary", onclick: close,
                            {t("ai.detail.close")} }
                    }
                }
            }
        }
    }
}

/// Read-only task summary opened from the graph's right-click menu. Shows the
/// title, both dates and the sanitized notes in one place.
#[component]
fn TaskOverviewModal(
    todo: Todo,
    lists: Vec<TodoList>,
    todos: Vec<Todo>,
    dependencies: Vec<TodoDependency>,
    today: String,
    ai_runs: Vec<TaskAiRun>,
    on_close: EventHandler<()>,
    on_edit: EventHandler<()>,
    on_open_todo: EventHandler<Todo>,
) -> Element {
    let todo_id = todo.id;
    let clean = crate::richtext::to_html(&todo.notes);
    let has_notes = !crate::richtext::plain_text(&todo.notes).trim().is_empty();
    let mut active_tab = use_signal(|| 0u8);
    let mut task_runs: Vec<TaskAiRun> = ai_runs
        .iter()
        .filter(|run| !run.dismissed && run.todo_id == todo_id)
        .cloned()
        .collect();
    task_runs.sort_by_key(|run| std::cmp::Reverse((run.created_at, run.id)));

    let prerequisites: Vec<Todo> = direct_dependencies(todo_id, &dependencies)
        .into_iter()
        .filter_map(|id| todos.iter().find(|item| item.id == id).cloned())
        .collect();
    let dependents: Vec<Todo> = direct_dependents(todo_id, &dependencies)
        .into_iter()
        .filter_map(|id| todos.iter().find(|item| item.id == id).cloned())
        .collect();
    let blocked_names: Vec<String> = prerequisites
        .iter()
        .filter(|item| !item.completed)
        .map(|item| item.title.clone())
        .collect();
    let blocked_count = blocked_names.len();
    let status_sentence = if todo.completed {
        let done_at = todo
            .completed_at
            .map(date::format_completed)
            .unwrap_or_else(|| tr("已完成", "Done").to_string());
        if dependents.is_empty() {
            format!("{done_at}.")
        } else {
            tf(
                format!("{done_at}，已解锁 {} 个后续任务。", dependents.len()),
                format!(
                    "{done_at}, unlocking {} following task{}.",
                    dependents.len(),
                    if dependents.len() == 1 { "" } else { "s" }
                ),
            )
        }
    } else if blocked_count > 0 {
        tf(
            format!(
                "还在等待 {blocked_count} 项前置任务：{}。",
                blocked_names.join("、")
            ),
            format!(
                "Still waiting on {blocked_count} prerequisite{}: {}.",
                if blocked_count == 1 { "" } else { "s" },
                blocked_names.join(", ")
            ),
        )
    } else if todo.external {
        tr(
            "外部任务：依赖其他人或外部条件，需要等待对方推进。",
            "External task: waits on other people or outside conditions.",
        )
        .to_string()
    } else if !prerequisites.is_empty() {
        tr(
            "所有前置任务都已完成，可以开始处理。",
            "All prerequisites are done; this task can start.",
        )
        .to_string()
    } else {
        tr(
            "没有前置依赖，可以随时开始。",
            "No prerequisites; it can start anytime.",
        )
        .to_string()
    };
    let at_risk = is_at_risk(&todo, &today);
    let project_name = |list_id: i64| {
        lists
            .iter()
            .find(|list| list.id == list_id)
            .map(|list| list.name.clone())
            .unwrap_or_else(|| tr("未分组", "Ungrouped").to_string())
    };
    let date_label = |value: &Option<String>| {
        value
            .as_deref()
            .filter(|value| !value.trim().is_empty())
            .map(|value| date::date_field_summary(value, &today).0)
            .unwrap_or_else(|| tr("未设置", "Not set").to_string())
    };
    let risk_label = date_label(&todo.risk_date);
    let due_label = date_label(&todo.due_date);
    let close = move |_| on_close.call(());
    rsx! {
        div { class: "modal-overlay notes-editor-overlay",
            div { class: "modal-backdrop", onclick: close }
            div {
                class: "modal-card notes-viewer-card task-overview-card",
                role: "dialog",
                aria_label: tr("任务概况", "Task overview"),
                div { class: "modal-head",
                    div {
                        div { class: "modal-eyebrow", "OVERVIEW" }
                        h2 { class: "modal-title", {tr("任务概况", "Task overview")} }
                    }
                    button {
                        class: "icon-btn modal-close",
                        title: tr("关闭", "Close"),
                        aria_label: tr("关闭", "Close"),
                        onclick: close,
                        Icon { name: "close", size: 18 }
                    }
                }

                div { class: "edit-tabs task-overview-tabs", role: "tablist", aria_label: tr("任务概况分区", "Task overview sections"),
                    button {
                        r#type: "button",
                        role: "tab",
                        class: if active_tab() == 0 { "edit-tab active" } else { "edit-tab" },
                        aria_selected: if active_tab() == 0 { "true" } else { "false" },
                        onclick: move |_| active_tab.set(0),
                        Icon { name: "edit", size: 14 }
                        span { {tr("任务信息", "Details")} }
                    }
                    button {
                        r#type: "button",
                        role: "tab",
                        class: if active_tab() == 1 { "edit-tab active" } else { "edit-tab" },
                        aria_selected: if active_tab() == 1 { "true" } else { "false" },
                        onclick: move |_| active_tab.set(1),
                        Icon { name: "git-branch", size: 14 }
                        span { {tr("状态与依赖", "Status & dependencies")} }
                    }
                    button {
                        r#type: "button",
                        role: "tab",
                        class: if active_tab() == 2 { "edit-tab active" } else { "edit-tab" },
                        aria_selected: if active_tab() == 2 { "true" } else { "false" },
                        onclick: move |_| active_tab.set(2),
                        Icon { name: "sparkle", size: 14 }
                        span { {t("ai.title")} }
                    }
                }

                if active_tab() == 0 {
                div { class: "task-overview-fields",
                    div { class: "task-overview-field",
                        span { class: "task-overview-label", {tr("任务标题", "Title")} }
                        span { class: "task-overview-value", "{todo.title}" }
                    }
                    div { class: "task-overview-dates",
                        div { class: "task-overview-field",
                            span { class: "task-overview-label", {tr("预警时间", "Risk date")} }
                            span { class: "task-overview-value", "{risk_label}" }
                        }
                        div { class: "task-overview-field",
                            span { class: "task-overview-label", {tr("结束时间", "Due date")} }
                            span { class: "task-overview-value", "{due_label}" }
                        }
                    }
                    div { class: "task-overview-field task-overview-notes",
                        span { class: "task-overview-label", {tr("备注", "Notes")} }
                        div {
                            class: if has_notes { "rich-surface notes-viewer-surface" } else { "rich-surface notes-viewer-surface is-empty" },
                            dangerous_inner_html: "{clean}",
                        }
                    }
                }
                }

                if active_tab() == 1 {
                div { class: "task-overview-fields task-overview-deps-fields",
                        div { class: "task-overview-deps-body task-overview-deps-panel",
                            p { class: "inspector-summary task-overview-summary", "{status_sentence}" }
                            if let Some(risk) = todo.risk_date.as_deref().filter(|value| !value.trim().is_empty()) {
                                div { class: if at_risk { "inspector-risk at-risk" } else { "inspector-risk" },
                                    Icon { name: "alert", size: 13 }
                                    span { {tf(format!("风险阈值：{risk}"), format!("Risk threshold: {risk}"))} }
                                    if at_risk {
                                        span { class: "inspector-risk-tag", "{date::risk_pill(risk, &today)}" }
                                    } else {
                                        span { class: "inspector-risk-note", {tr("尚未超期", "Not overdue yet")} }
                                    }
                                }
                            }
                            div { class: "inspector-relations task-overview-relations",
                                div { class: "relation-col",
                                    div { class: "relation-label",
                                        {tf(format!("前置任务 · {}", prerequisites.len()), format!("Prerequisites · {}", prerequisites.len()))}
                                    }
                                    if prerequisites.is_empty() {
                                        span { class: "relation-empty", {tr("无，可直接开始", "None, ready to start")} }
                                    }
                                    for pre in prerequisites {
                                        {
                                            let done = pre.completed;
                                            let other = pre.list_id != todo.list_id;
                                            let project = project_name(pre.list_id);
                                            let class = match (other, done) {
                                                (false, true) => "relation-chip done",
                                                (false, false) => "relation-chip blocked",
                                                (true, true) => "relation-chip external done",
                                                (true, false) => "relation-chip external blocked",
                                            };
                                            let key = format!("overview-pre-{}", pre.id);
                                            let title_attr = if other {
                                                tf(
                                                    format!("{} · 属于「{}」", pre.title, project),
                                                    format!("{} · belongs to \"{}\"", pre.title, project),
                                                )
                                            } else {
                                                pre.title.clone()
                                            };
                                            let short = shorten(&pre.title, 18);
                                            let open_todo = pre.clone();
                                            rsx! {
                                                button {
                                                    key: "{key}",
                                                    r#type: "button",
                                                    class: "{class}",
                                                    title: "{title_attr}",
                                                    onclick: move |_| on_open_todo.call(open_todo.clone()),
                                                    if done {
                                                        Icon { name: "check", size: 11 }
                                                    } else {
                                                        Icon { name: "lock", size: 11 }
                                                    }
                                                    span { class: "relation-chip-title", "{short}" }
                                                    if other {
                                                        span { class: "relation-chip-project", "{project}" }
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }
                                div { class: "relation-divider", Icon { name: "arrow-right", size: 16 } }
                                div { class: "relation-col",
                                    div { class: "relation-label",
                                        {tf(format!("后续任务 · {}", dependents.len()), format!("Dependents · {}", dependents.len()))}
                                    }
                                    if dependents.is_empty() {
                                        span { class: "relation-empty", {tr("暂无任务依赖它", "Nothing depends on it yet")} }
                                    }
                                    for dep in dependents {
                                        {
                                            let done = dep.completed;
                                            let other = dep.list_id != todo.list_id;
                                            let project = project_name(dep.list_id);
                                            let class = match (other, done) {
                                                (false, true) => "relation-chip done",
                                                (false, false) => "relation-chip",
                                                (true, true) => "relation-chip external done",
                                                (true, false) => "relation-chip external",
                                            };
                                            let key = format!("overview-dep-{}", dep.id);
                                            let title_attr = if other {
                                                tf(
                                                    format!("{} · 属于「{}」", dep.title, project),
                                                    format!("{} · belongs to \"{}\"", dep.title, project),
                                                )
                                            } else {
                                                dep.title.clone()
                                            };
                                            let short = shorten(&dep.title, 18);
                                            let open_todo = dep.clone();
                                            rsx! {
                                                button {
                                                    key: "{key}",
                                                    r#type: "button",
                                                    class: "{class}",
                                                    title: "{title_attr}",
                                                    onclick: move |_| on_open_todo.call(open_todo.clone()),
                                                    if done {
                                                        Icon { name: "check", size: 11 }
                                                    } else {
                                                        Icon { name: "arrow-right", size: 11 }
                                                    }
                                                    span { class: "relation-chip-title", "{short}" }
                                                    if other {
                                                        span { class: "relation-chip-project", "{project}" }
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
                if active_tab() == 2 {
                div { class: "task-detail-ai",
                    div { class: "task-detail-ai-head",
                        div {
                            div { class: "task-detail-ai-title",
                                Icon { name: "sparkle", size: 16 }
                                span { {t("ai.title")} }
                                small { {t("ai.section.subtitle")} }
                            }
                        }
                    }
                    if task_runs.is_empty() {
                        div { class: "task-detail-ai-off",
                            span { {tr("暂无 AI 执行记录", "No AI runs yet")} }
                        }
                    }
                    for run in task_runs {
                        {
                            let run_id = run.id;
                            let done = run.status == super_todo_core::AiRunStatus::Succeeded;
                            let status_class_name = status_class(run.status);
                            let status_text = status_label(run.status);
                            let meta = run_meta_label(&run);
                            rsx! {
                                div { key: "overview-run-{run_id}", class: if done { "task-detail-ai-card done" } else { "task-detail-ai-card" },
                                    div { class: "task-detail-ai-card-head",
                                        div { class: "ai-kind-icon step", Icon { name: "sparkle", size: 14 } }
                                        div { class: "task-detail-ai-card-copy",
                                            div { class: "ai-action-name", {trigger_label(run.trigger)} }
                                            div { class: "ai-action-when", "{meta}" }
                                        }
                                        span { class: "pill ai-pill {status_class_name}", "{status_text}" }
                                    }
                                    if !run.result.trim().is_empty() || !run.error.trim().is_empty() {
                                        div { class: "task-detail-ai-result",
                                            if !run.result.trim().is_empty() {
                                                pre { class: "task-detail-ai-text", "{run.result}" }
                                            }
                                            if !run.error.trim().is_empty() {
                                                pre { class: "task-detail-ai-error", "{run.error}" }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
                }

                div { class: "rich-footer",
                    span { class: "rich-count-wrap", {tr("只读预览", "Read-only preview")} }
                    div { class: "rich-footer-actions",
                        button { r#type: "button", class: "btn-secondary", onclick: close,
                            {tr("关闭", "Close")} }
                        button { r#type: "button", class: "btn-primary", onclick: move |_| on_edit.call(()),
                            {tr("编辑任务", "Edit task")} }
                    }
                }
            }
        }
    }
}

#[component]
fn EditTodoModal(
    todo: Todo,
    lists: Vec<TodoList>,
    todos: Vec<Todo>,
    dependencies: Vec<TodoDependency>,
    ai_runs: Vec<TaskAiRun>,
    today: String,
    busy: bool,
    initial_ai_tab: bool,
    server_error: Option<String>,
    on_close: EventHandler<()>,
    on_save: EventHandler<UpdateTodoInput>,
    on_delete: EventHandler<i64>,
    on_snapshot: EventHandler<AppSnapshot>,
    flows: Vec<TaskFlowRecord>,
    on_save_flow: EventHandler<TaskFlowInput>,
    on_delete_flow: EventHandler<i64>,
    on_run_flow: EventHandler<(i64, Option<i64>)>,
    on_save_progress: EventHandler<(i64, i64)>,
    ai_context: String,
) -> Element {
    let todo_id = todo.id;
    let todo_completed = todo.completed;
    let mut title = use_signal(|| todo.title.clone());
    let mut notes = use_signal(|| todo.notes.clone());
    let mut editing_notes = use_signal(|| false);
    let mut viewing_notes = use_signal(|| false);
    let mut priority = use_signal(|| todo.priority);
    let mut external = use_signal(|| todo.external);
    let mut due_date = use_signal(|| todo.due_date.clone().unwrap_or_default());
    let mut risk_date = use_signal(|| {
        todo.risk_date
            .clone()
            .or_else(|| todo.due_date.clone())
            .unwrap_or_default()
    });
    let mut list_id = use_signal(|| todo.list_id);
    let mut depends_on = use_signal(|| {
        let mut ids: Vec<i64> = dependencies
            .iter()
            .filter(|edge| edge.todo_id == todo_id)
            .map(|edge| edge.depends_on_id)
            .collect();
        ids.sort_unstable();
        ids.dedup();
        ids
    });
    let mut dep_search = use_signal(String::new);
    let mut dep_list_filter = use_signal(|| None::<i64>);
    let mut creating_task = use_signal(|| false);
    let mut form_error = use_signal(|| None::<String>);
    let mut confirming_delete = use_signal(|| false);
    let ai_enabled = !crate::api::is_mobile();
    let mut edit_tab = use_signal(|| if initial_ai_tab && ai_enabled { 2u8 } else { 0u8 });
    let mut deps_expanded = use_signal(|| false);
    let mut flow_records = use_signal(|| records_for(&flows, todo_id));
    let mut flow_editor_record = use_signal(|| TaskFlowRecord::new(todo_id, 0));
    let mut flow_editor_open = use_signal(|| false);
    let mut flow_editor_node = use_signal(|| None::<String>);
    let save_flow_local = move |input: TaskFlowInput| {
        let mut records = flow_records();
        if let Some(slot) = records.iter_mut().find(|record| record.id == input.id) {
            slot.name = input.name.clone();
            slot.flow_mode = input.flow_mode;
            slot.description = input.description.clone();
            slot.flow = input.flow.clone();
            slot.trigger = input.trigger.clone();
        }
        flow_records.set(records);
        on_save_flow.call(input);
    };

    use_effect(move || focus_selector_if_desktop("#edit-title"));

    let today_chip = date::day_with_default_time(&today);
    let tomorrow_chip = date::day_with_default_time(&date::add_days(&today, 1));

    let visible_edit_tab = if ai_enabled { edit_tab() } else { edit_tab().min(1) };
    let current_title = title();
    let current_notes = notes();
    let current_priority = priority();
    let current_external = external();
    let current_due = due_date();
    let current_risk = risk_date();
    let current_list = list_id();
    let current_error = form_error().or(server_error);
    let delete_armed = confirming_delete();

    // ------------------------------ dependency picker state
    let selected_deps = depends_on();
    let current_dep_search = dep_search();
    let dep_query = current_dep_search.trim().to_lowercase();
    let current_dep_list_filter = dep_list_filter();
    let list_meta: HashMap<i64, (String, String)> = lists
        .iter()
        .map(|list| (list.id, (list.name.clone(), list.color.clone())))
        .collect();

    let selected_todos: Vec<Todo> = todos
        .iter()
        .filter(|item| selected_deps.contains(&item.id))
        .cloned()
        .collect();

    let dependent_todos: Vec<Todo> = {
        let ids = direct_dependents(todo_id, &dependencies);
        todos
            .iter()
            .filter(|item| ids.contains(&item.id))
            .cloned()
            .collect()
    };
    let dependents_text = dependent_todos
        .iter()
        .map(|item| shorten(&item.title, 14))
        .collect::<Vec<_>>()
        .join("、");

    // Each candidate carries whether it can be picked and, if not, why.
    let candidates: Vec<(Todo, bool, &'static str)> = todos
        .iter()
        .filter(|item| item.id != todo_id && !selected_deps.contains(&item.id))
        .filter(|item| current_dep_list_filter.is_none_or(|list| item.list_id == list))
        .filter(|item| {
            dep_query.is_empty()
                || item.title.to_lowercase().contains(&dep_query)
                || item.notes.to_lowercase().contains(&dep_query)
        })
        .map(|item| {
            let cycle = would_create_cycle(todo_id, item.id, &dependencies);
            let violates_completion = todo_completed && !item.completed;
            let allowed = !cycle && !violates_completion;
            let reason = if cycle {
                tr("会形成循环", "Creates a cycle")
            } else if violates_completion {
                tr("任务未完成", "Task is not done")
            } else {
                ""
            };
            (item.clone(), allowed, reason)
        })
        .collect();

    let selected_count = selected_todos.len();
    let dependents_count = dependent_todos.len();
    let dep_cand_empty_text = if !dep_query.is_empty() {
        tr("没有匹配的任务", "No matching tasks")
    } else if current_dep_list_filter.is_some() {
        tr("该项目没有可添加的任务", "No tasks in this project to add")
    } else {
        tr("没有更多可添加的任务", "No more tasks to add")
    };

    // Clicking this card opens the full task editor for a new prerequisite;
    // saving it adds the new task to the selected prerequisites automatically.
    let create_card_title = if todo_completed {
        tr("新建前置任务", "New prerequisite")
    } else {
        tr("创建依赖任务", "Create prerequisite task")
    };
    let create_card_sub = if todo_completed {
        tr(
            "已完成任务不能新增未完成前置",
            "A completed task cannot add an unfinished prerequisite",
        )
        .to_string()
    } else {
        tr(
            "打开任务编辑框，保存后自动选为前置依赖",
            "Opens the task editor; saving adds it as a prerequisite",
        )
        .to_string()
    };
    let create_card_action = if todo_completed {
        tr("任务已完成", "Task is done")
    } else {
        tr("新建", "New")
    };
    let create_card_class = if todo_completed {
        "dep-candidate dep-create disabled"
    } else {
        "dep-candidate dep-create dep-create-prompt"
    };
    let lists_for_child = lists.clone();
    rsx! {
        div {
            class: "modal-overlay",
            div { class: "modal-backdrop", onclick: move |_| { if !busy { on_close.call(()); } } }

            div {
                class: if visible_edit_tab == 2 {
                    "modal-card edit-modal ai-tab-active"
                } else {
                    "modal-card edit-modal"
                },
                role: "dialog",
                aria_label: tr("编辑任务", "Edit task"),
                div { class: "modal-head",
                    div {
                        div { class: "modal-eyebrow", "EDIT TASK" }
                        h2 { class: "modal-title", {tr("编辑任务", "Edit task")} }
                    }
                    button {
                        class: "icon-btn modal-close",
                        title: tr("关闭", "Close"),
                        aria_label: tr("关闭", "Close"),
                        onclick: move |_| { if !busy { on_close.call(()); } },
                        Icon { name: "close", size: 18 }
                    }
                }

                div { class: "edit-tabs", role: "tablist", aria_label: t("edit.tab.sections"),
                    button {
                        r#type: "button",
                        role: "tab",
                        class: if visible_edit_tab == 0 { "edit-tab active" } else { "edit-tab" },
                        aria_selected: if visible_edit_tab == 0 { "true" } else { "false" },
                        onclick: move |_| edit_tab.set(0),
                        Icon { name: "edit", size: 14 }
                        span { {t("edit.tab.details")} }
                    }
                    button {
                        r#type: "button",
                        role: "tab",
                        class: if visible_edit_tab == 1 { "edit-tab active" } else { "edit-tab" },
                        aria_selected: if visible_edit_tab == 1 { "true" } else { "false" },
                        onclick: move |_| edit_tab.set(1),
                        Icon { name: "graph", size: 14 }
                        span { {t("edit.tab.dependencies")} }
                        if selected_count > 0 {
                            span { class: "edit-tab-count", "{selected_count}" }
                        }
                    }
                    if ai_enabled {
                        button {
                            r#type: "button",
                            role: "tab",
                            class: if visible_edit_tab == 2 { "edit-tab active" } else { "edit-tab" },
                            aria_selected: if visible_edit_tab == 2 { "true" } else { "false" },
                            onclick: move |_| edit_tab.set(2),
                            Icon { name: "sparkle", size: 14 }
                            span { {t("ai.title")} }
                        }
                    }
                }

                form {
                    class: "modal-form",
                    onsubmit: move |event| {
                        event.prevent_default();
                        let due = due_date();
                        let due_opt = if due.trim().is_empty() { None } else { Some(due.as_str()) };
                        let risk = risk_date();
                        let risk_opt = if risk.trim().is_empty() { None } else { Some(risk.as_str()) };
                        match clean_todo_fields(&title(), &notes(), due_opt, risk_opt) {
                            Ok(clean) => {
                                form_error.set(None);
                                on_save.call(UpdateTodoInput {
                                    id: todo_id,
                                    title: clean.title,
                                    notes: clean.notes,
                                    priority: priority(),
                                    due_date: clean.due_date,
                                    risk_date: clean.risk_date,
                                    external: external(),
                                    list_id: list_id(),
                                    depends_on_ids: Some(depends_on()),
                                });
                            }
                            Err(message) => form_error.set(Some(message)),
                        }
                    },

                    if visible_edit_tab == 0 {
                    FlowProgressCard {
                        todo_id,
                        progress: todos
                            .iter()
                            .find(|item| item.id == todo_id)
                            .map(|item| item.progress)
                            .unwrap_or(todo.progress),
                        on_save: on_save_progress,
                    }

                    div { class: "field",
                        label { class: "field-label", r#for: "edit-title", {tr("任务标题", "Title")} }
                        div { class: "title-input-wrap",
                            input {
                                id: "edit-title",
                                class: "text-input title-input",
                                r#type: "text",
                                maxlength: "{TITLE_MAX_CHARS}",
                                autocomplete: "off",
                            autofocus: true,
                                placeholder: tr("想完成什么？", "What needs to be done?"),
                                value: "{current_title}",
                                oninput: move |event| {
                                    title.set(event.value());
                                    form_error.set(None);
                                },
                            }
                            button {
                                r#type: "button",
                                class: if current_external { "external-toggle active" } else { "external-toggle" },
                                role: "switch",
                                aria_checked: if current_external { "true" } else { "false" },
                                aria_label: tr("外部任务", "External task"),
                                title: tr(
                                    "外部任务：依赖其他人或外部条件，自己无法直接推进",
                                    "External task: waits on other people or outside conditions and cannot be pushed directly",
                                ),
                                onclick: move |_| external.toggle(),
                                Icon { name: "external", size: 12 }
                                span { class: "external-toggle-tag", {tr("外部", "External")} }
                            }
                        }
                    }

                    div { class: "field",
                        span { class: "field-label", {tr("备注", "Notes")} }
                        NotesField {
                            id: "edit-notes".to_string(),
                            notes: current_notes.clone(),
                            on_edit: move |_| editing_notes.set(true),
                            on_view: move |_| viewing_notes.set(true),
                        }
                    }

                    div { class: "field-grid field-grid-3",
                        ProjectField {
                            id: "edit-list".to_string(),
                            lists: lists.clone(),
                            selected: current_list,
                            on_change: move |id| list_id.set(id),
                        }

                        div { class: "field",
                            label { class: "field-label", r#for: "edit-due", {tr("截止日期", "Due date")} }
                            DateField {
                                id: "edit-due".to_string(),
                                label: tr("截止日期", "Due date").to_string(),
                                value: current_due.clone(),
                                today: today.clone(),
                                compact: false,
                                on_change: move |value: String| {
                                    let previous_due = due_date();
                                    let previous_risk = risk_date();
                                    due_date.set(value.clone());
                                    if previous_risk.trim().is_empty() || previous_risk == previous_due {
                                        risk_date.set(value);
                                    }
                                },
                            }
                            div { class: "date-chips",
                                button {
                                    r#type: "button",
                                    class: "chip",
                                    onclick: {
                                        let value = today_chip.clone();
                                        move |_| {
                                            let previous_due = due_date();
                                            let previous_risk = risk_date();
                                            due_date.set(value.clone());
                                            if previous_risk.trim().is_empty() || previous_risk == previous_due {
                                                risk_date.set(value.clone());
                                            }
                                        }
                                    },
                                    {tr("今天", "Today")}
                                }
                                button {
                                    r#type: "button",
                                    class: "chip",
                                    onclick: {
                                        let value = tomorrow_chip.clone();
                                        move |_| {
                                            let previous_due = due_date();
                                            let previous_risk = risk_date();
                                            due_date.set(value.clone());
                                            if previous_risk.trim().is_empty() || previous_risk == previous_due {
                                                risk_date.set(value.clone());
                                            }
                                        }
                                    },
                                    {tr("明天", "Tomorrow")}
                                }
                                if !current_due.is_empty() {
                                    button {
                                        r#type: "button",
                                        class: "chip chip-muted",
                                        onclick: move |_| {
                                            let previous_due = due_date();
                                            let previous_risk = risk_date();
                                            due_date.set(String::new());
                                            if previous_risk.trim().is_empty() || previous_risk == previous_due {
                                                risk_date.set(String::new());
                                            }
                                        },
                                        {tr("清除", "Clear")}
                                    }
                                }
                            }
                        }

                        div { class: "field",
                            label { class: "field-label", r#for: "edit-risk", {tr("风险阈值日期", "Risk threshold date")} }
                            DateField {
                                id: "edit-risk".to_string(),
                                label: tr("风险阈值", "Risk threshold").to_string(),
                                value: current_risk.clone(),
                                today: today.clone(),
                                compact: false,
                                on_change: move |value| risk_date.set(value),
                            }
                            div { class: "field-note", {tr("默认同截止日期，超期未完成标风险", "Defaults to the due date; unfinished tasks past it are marked at risk")} }
                        }
                    }

                    div { class: "field",
                        span { class: "field-label", {tr("优先级", "Priority")} }
                        div { class: "priority-picker", role: "group", aria_label: tr("优先级", "Priority"),
                            for level in Priority::ALL {
                                button {
                                    key: "{level.as_str()}",
                                    r#type: "button",
                                    class: if level == current_priority {
                                        format!("prio-option active {}", level.as_str())
                                    } else {
                                        format!("prio-option {}", level.as_str())
                                    },
                                    onclick: move |_| priority.set(level),
                                    Icon { name: "flag", size: 14 }
                                    span { {tf(
                                        format!("{}优先级", priority_label(level)),
                                        format!("{} priority", priority_label(level)),
                                    )} }
                                }
                            }
                        }
                    }
                    }

                    if visible_edit_tab == 1 {
                    div { class: "field deps-field",
                        div { class: "field-label-row",
                            span { class: "field-label",
                                {if selected_count > 0 {
                                    tf(
                                        format!("前置依赖 · {selected_count}"),
                                        format!("Prerequisites · {selected_count}"),
                                    )
                                } else {
                                    tr("前置依赖", "Prerequisites").to_string()
                                }}
                            }
                            div { class: "dep-label-side",
                                span { class: "field-hint", {tr("必须先完成这些任务，当前任务才能完成", "These must be finished before this task can be completed")} }
                                if selected_count > 3 {
                                    button {
                                        r#type: "button",
                                        class: "dep-expand-toggle",
                                        onclick: move |_| deps_expanded.toggle(),
                                        {if deps_expanded() { t("edit.tab.deps_collapse") } else { t("edit.tab.deps_expand") }}
                                    }
                                }
                            }
                        }

                        if !selected_todos.is_empty() {
                            div { class: if deps_expanded() { "dep-selected expanded" } else { "dep-selected" },
                                for dep in selected_todos {
                                {
                                    let dep_id = dep.id;
                                    let dep_title = shorten(&dep.title, 18);
                                    let dep_done = dep.completed;
                                    let chip_key = format!("dep-chip-{dep_id}");
                                    rsx! {
                                        span {
                                            key: "{chip_key}",
                                            class: if dep_done { "dep-chip done" } else { "dep-chip" },
                                            span { class: "dep-chip-state",
                                                if dep_done {
                                                    Icon { name: "check", size: 10 }
                                                }
                                            }
                                            span { class: "dep-chip-title", "{dep_title}" }
                                            button {
                                                r#type: "button",
                                                class: "dep-chip-remove",
                                                title: tr("移除依赖", "Remove prerequisite"),
                                                aria_label: tr("移除依赖", "Remove prerequisite"),
                                                onclick: move |_| {
                                                    let next: Vec<i64> = depends_on()
                                                        .into_iter()
                                                        .filter(|id| *id != dep_id)
                                                        .collect();
                                                    depends_on.set(next);
                                                },
                                                Icon { name: "close", size: 11 }
                                            }
                                        }
                                    }
                                }
                            }
                            }
                        }

                        div { class: "dep-picker",
                            div { class: "dep-toolbar",
                            div { class: "dep-search",
                                Icon { name: "search", size: 14 }
                                input {
                                    id: "dep-search",
                                    r#type: "text",
                                    autocomplete: "off",
                                    placeholder: tr("搜索要添加的任务…", "Search tasks to add…"),
                                    value: "{current_dep_search}",
                                    oninput: move |event| dep_search.set(event.value()),
                                    onkeydown: move |event| {
                                        if event.key() == Key::Enter {
                                            event.prevent_default();
                                        }
                                    },
                                }
                            }
                            div { class: "dep-filter-row",
                                ProjectFilter {
                                    id: "dep-list-filter",
                                    lists: lists.clone(),
                                    selected: current_dep_list_filter,
                                    on_change: move |id: Option<i64>| dep_list_filter.set(id),
                                }
                            }
                            }
                            div { class: "dep-cand-list",
                                button {
                                    r#type: "button",
                                    class: "{create_card_class}",
                                    disabled: todo_completed,
                                    title: if todo_completed {
                                        tr("已完成任务不能新增前置依赖", "A completed task cannot add prerequisites")
                                    } else {
                                        tr("打开任务编辑框创建依赖任务", "Open the task editor to create a prerequisite")
                                    },
                                    onclick: move |_| {
                                        if !todo_completed {
                                            creating_task.set(true);
                                        }
                                    },
                                    span { class: "dep-create-icon", Icon { name: "plus", size: 14 } }
                                    span { class: "dep-create-copy",
                                        span { class: "dep-create-title", "{create_card_title}" }
                                        span { class: "dep-create-sub", "{create_card_sub}" }
                                    }
                                    span { class: "dep-create-action", "{create_card_action}" }
                                }
                                if candidates.is_empty() {
                                    div { class: "dep-cand-empty", "{dep_cand_empty_text}" }
                                }
                                for (candidate, allowed, reason) in candidates {
                                    {
                                        let candidate_id = candidate.id;
                                        let candidate_title = candidate.title.clone();
                                        let candidate_done = candidate.completed;
                                        let candidate_key = format!("cand-{candidate_id}");
                                        let candidate_list = list_meta
                                            .get(&candidate.list_id)
                                            .cloned()
                                            .unwrap_or_default();
                                        rsx! {
                                            button {
                                                key: "{candidate_key}",
                                                r#type: "button",
                                                class: if allowed { "dep-candidate" } else { "dep-candidate disabled" },
                                                disabled: !allowed,
                                                onclick: move |_| {
                                                    let mut next = depends_on();
                                                    if !next.contains(&candidate_id) {
                                                        next.push(candidate_id);
                                                        depends_on.set(next);
                                                    }
                                                },
                                                span { class: if candidate_done { "dep-cand-state done" } else { "dep-cand-state" },
                                                    if candidate_done {
                                                        Icon { name: "check", size: 10 }
                                                    }
                                                }
                                                span { class: "dep-cand-title", "{candidate_title}" }
                                                if !candidate_list.0.is_empty() {
                                                    span { class: "dep-cand-project", title: "{candidate_list.0}",
                                                        span { class: "dep-cand-project-dot", style: "background: {candidate_list.1};" }
                                                        span { class: "dep-cand-project-name", "{candidate_list.0}" }
                                                    }
                                                }
                                                if reason.is_empty() {
                                                    span { class: "dep-cand-add", Icon { name: "plus", size: 13 } }
                                                } else {
                                                    span { class: "dep-cand-reason", "{reason}" }
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        }

                        if dependents_count > 0 {
                            div { class: "dependents-note",
                                Icon { name: "graph", size: 13 }
                                span { {tf(
                                    format!("被 {dependents_count} 个任务依赖：{dependents_text}"),
                                    format!(
                                        "Required by {dependents_count} task{}: {dependents_text}",
                                        if dependents_count == 1 { "" } else { "s" }
                                    ),
                                )} }
                            }
                        }
                    }
                    }
                    if ai_enabled {
                        div {
                            class: if visible_edit_tab == 2 {
                                "ai-tab-panel ai-tab-groups"
                            } else {
                                "ai-tab-panel hidden-panel"
                            },
                            FlowGroup {
                                todo_id,
                                records: flow_records,
                                task_title: current_title.clone(),
                                task_notes: current_notes.clone(),
                                task_due: if current_due.trim().is_empty() { None } else { Some(current_due.clone()) },
                                task_risk: if current_risk.trim().is_empty() { None } else { Some(current_risk.clone()) },
                                project_name: lists
                                    .iter()
                                    .find(|list| list.id == current_list)
                                    .map(|list| list.name.clone())
                                    .unwrap_or_else(|| t("project.default").to_string()),
                                ai_context: ai_context.clone(),
                                on_save: save_flow_local,
                                on_delete: on_delete_flow,
                                on_open_editor: move |(flow_id, node)| {
                                    if let Some(record) = flow_records()
                                        .into_iter()
                                        .find(|record| record.id == flow_id)
                                    {
                                        flow_editor_record.set(record);
                                    }
                                    flow_editor_node.set(node);
                                    flow_editor_open.set(true);
                                },
                                on_run_flow: move |flow_id| on_run_flow.call((todo_id, Some(flow_id))),
                            }
                        }
                    }

                    if let Some(message) = current_error {
                        div { class: "form-error",
                            Icon { name: "alert", size: 15 }
                            span { "{message}" }
                        }
                    }

                    div { class: "modal-foot",
                        button {
                            r#type: "button",
                            class: if delete_armed { "btn-ghost-danger armed" } else { "btn-ghost-danger" },
                            disabled: busy,
                            onclick: move |_| {
                                if confirming_delete() {
                                    on_delete.call(todo_id);
                                } else {
                                    confirming_delete.set(true);
                                }
                            },
                            Icon { name: "trash", size: 15 }
                            if delete_armed { {tr("再次点击确认删除", "Click again to confirm")} } else { {tr("删除任务", "Delete task")} }
                        }
                        div { class: "modal-foot-right",
                            button {
                                r#type: "button",
                                class: "btn-secondary",
                                disabled: busy,
                                onclick: move |_| { if !busy { on_close.call(()); } },
                                {tr("取消", "Cancel")}
                            }
                            button {
                                r#type: "submit",
                                class: "btn-primary",
                                disabled: busy,
                                if busy { {tr("保存中…", "Saving…")} } else { {tr("保存修改", "Save changes")} }
                            }
                        }
                    }
                }
            }
        }

        if flow_editor_open() {
            FlowEditorModal {
                todo_id,
                record: flow_editor_record,
                initial_selected: flow_editor_node(),
                task_title: current_title.clone(),
                task_notes: current_notes.clone(),
                task_due: if current_due.trim().is_empty() { None } else { Some(current_due.clone()) },
                task_risk: if current_risk.trim().is_empty() { None } else { Some(current_risk.clone()) },
                project_name: lists
                    .iter()
                    .find(|list| list.id == current_list)
                    .map(|list| list.name.clone())
                    .unwrap_or_else(|| t("project.default").to_string()),
                ai_context: ai_context.clone(),
                on_save: save_flow_local,
                on_close: move |_| {
                    flow_editor_open.set(false);
                    flow_editor_node.set(None);
                },
            }
        }

        if editing_notes() {
            RichTextEditorModal {
                initial: notes(),
                on_done: move |html| {
                    notes.set(html);
                    editing_notes.set(false);
                },
                on_cancel: move |_| editing_notes.set(false),
            }
        }

        if viewing_notes() {
            NotesViewerModal {
                eyebrow: "NOTES".to_string(),
                title: tr("备注", "Notes").to_string(),
                html: notes(),
                edit_label: tr("编辑备注", "Edit notes").to_string(),
                on_close: move |_| viewing_notes.set(false),
                on_edit: move |_| {
                    viewing_notes.set(false);
                    editing_notes.set(true);
                },
            }
        }

        if creating_task() {
            CreateTaskModal {
                lists: lists_for_child,
                default_list_id: current_list,
                today: today.clone(),
                on_cancel: move |_| creating_task.set(false),
                on_snapshot: on_snapshot,
                on_created: move |new_id| {
                    let mut next = depends_on();
                    if !next.contains(&new_id) {
                        next.push(new_id);
                        depends_on.set(next);
                    }
                    dep_search.set(String::new());
                    creating_task.set(false);
                },
            }
        }
    }
}

#[component]
fn CreateTaskModal(
    lists: Vec<TodoList>,
    default_list_id: i64,
    today: String,
    #[props(default)] fixed_list: bool,
    on_cancel: EventHandler<()>,
    on_snapshot: EventHandler<AppSnapshot>,
    on_created: EventHandler<i64>,
) -> Element {
    let mut title = use_signal(String::new);
    let mut notes = use_signal(String::new);
    let mut editing_notes = use_signal(|| false);
    let mut viewing_notes = use_signal(|| false);
    let mut priority = use_signal(|| Priority::Medium);
    let mut external = use_signal(|| false);
    let mut due_date = use_signal(String::new);
    let mut risk_date = use_signal(String::new);
    let mut list_id = use_signal(|| default_list_id);
    let mut creating = use_signal(|| false);
    let mut form_error = use_signal(|| None::<String>);

    use_effect(move || focus_selector("#create-title"));

    let today_chip = date::day_with_default_time(&today);
    let tomorrow_chip = date::day_with_default_time(&date::add_days(&today, 1));

    let current_title = title();
    let current_notes = notes();
    let current_priority = priority();
    let current_external = external();
    let current_due = due_date();
    let current_risk = risk_date();
    let current_list = list_id();
    let current_error = form_error();
    let busy = creating();
    let fixed_project = lists.iter().find(|list| list.id == default_list_id);
    let fixed_project_name = fixed_project
        .map(|list| list.name.clone())
        .unwrap_or_else(|| tr("未分组", "Ungrouped").to_string());
    let fixed_project_color = fixed_project
        .map(|list| list.color.clone())
        .unwrap_or_else(|| "#A79E91".to_string());
    let heading_eyebrow = if fixed_list { "NEW TASK" } else { "NEW PREREQUISITE" };
    let heading_title = if fixed_list {
        tr("新建任务", "New task")
    } else {
        tr("创建依赖任务", "Create prerequisite task")
    };

    rsx! {
        div {
            class: "modal-overlay modal-overlay-top",

            div { class: "modal-backdrop", onclick: move |_| { if !creating() { on_cancel.call(()); } } }

            div { class: "modal-card create-modal", role: "dialog", aria_label: "{heading_title}",
                div { class: "modal-head",
                    div {
                        div { class: "modal-eyebrow", "{heading_eyebrow}" }
                        h2 { class: "modal-title", "{heading_title}" }
                    }
                    button {
                        class: "icon-btn modal-close",
                        title: tr("关闭", "Close"),
                        aria_label: tr("关闭", "Close"),
                        onclick: move |_| { if !creating() { on_cancel.call(()); } },
                        Icon { name: "close", size: 18 }
                    }
                }

                form {
                    class: "modal-form",
                    onsubmit: move |event| {
                        event.prevent_default();
                        if creating() {
                            return;
                        }
                        let due = due_date();
                        let due_opt = if due.trim().is_empty() { None } else { Some(due.as_str()) };
                        let risk = risk_date();
                        let risk_opt = if risk.trim().is_empty() { None } else { Some(risk.as_str()) };
                        match clean_todo_fields(&title(), &notes(), due_opt, risk_opt) {
                            Ok(clean) => {
                                form_error.set(None);
                                creating.set(true);
                                let input = CreateTodoInput {
                                    title: clean.title,
                                    notes: clean.notes,
                                    priority: priority(),
                                    due_date: clean.due_date,
                                    risk_date: clean.risk_date,
                                    external: external(),
                                    list_id: list_id(),
                                };
                                spawn(async move {
                                    let result = api::create_todo(input).await;
                                    creating.set(false);
                                    match result {
                                        Ok(snapshot) => {
                                            let new_id = snapshot
                                                .todos
                                                .iter()
                                                .map(|todo| todo.id)
                                                .max()
                                                .unwrap_or_default();
                                            on_snapshot.call(snapshot);
                                            on_created.call(new_id);
                                        }
                                        Err(message) => form_error.set(Some(message)),
                                    }
                                });
                            }
                            Err(message) => form_error.set(Some(message)),
                        }
                    },

                    div { class: "sync-intro",
                        span { class: "sync-intro-icon", Icon { name: "graph", size: 20 } }
                        p {
                            if fixed_list {
                                {tr(
                                    "任务将创建在当前项目中，保存后会显示在依赖图谱里。",
                                    "The task is created in the current project and appears on the dependency graph."
                                )}
                            } else {
                                {tr(
                                    "保存后会立即创建任务并自动选为当前任务的前置依赖；回到原任务编辑框后点击「保存修改」即可让依赖生效。",
                                    "Saving creates the task and selects it as a prerequisite; click \"Save changes\" in the original editor to apply it."
                                )}
                            }
                        }
                    }

                    div { class: "field",
                        label { class: "field-label", r#for: "create-title", {tr("任务标题", "Title")} }
                        div { class: "title-input-wrap",
                            input {
                                id: "create-title",
                                class: "text-input title-input",
                                r#type: "text",
                                maxlength: "{TITLE_MAX_CHARS}",
                                autocomplete: "off",
                                placeholder: tr("想完成什么？", "What needs to be done?"),
                                value: "{current_title}",
                                oninput: move |event| {
                                    title.set(event.value());
                                    form_error.set(None);
                                },
                            }
                            button {
                                r#type: "button",
                                class: if current_external { "external-toggle active" } else { "external-toggle" },
                                role: "switch",
                                aria_checked: if current_external { "true" } else { "false" },
                                aria_label: tr("外部任务", "External task"),
                                title: tr(
                                    "外部任务：依赖其他人或外部条件，自己无法直接推进",
                                    "External task: waits on other people or outside conditions and cannot be pushed directly",
                                ),
                                onclick: move |_| external.toggle(),
                                Icon { name: "external", size: 12 }
                                span { class: "external-toggle-tag", {tr("外部", "External")} }
                            }
                        }
                    }

                    div { class: "field",
                        span { class: "field-label", {tr("备注", "Notes")} }
                        NotesField {
                            id: "create-notes".to_string(),
                            notes: current_notes.clone(),
                            on_edit: move |_| editing_notes.set(true),
                            on_view: move |_| viewing_notes.set(true),
                        }
                    }

                    div { class: "field-grid",
                        if fixed_list {
                            div { class: "field project-field",
                                span { class: "field-label", {tr("所属项目", "Project")} }
                                div { class: "option-field project-field-trigger",
                                    span { class: "progress-option-dot", aria_hidden: "true", style: "background: {fixed_project_color};" }
                                    span { class: "progress-scope-name", "{fixed_project_name}" }
                                }
                            }
                        } else {
                            ProjectField {
                                id: "create-list".to_string(),
                                lists: lists.clone(),
                                selected: current_list,
                                on_change: move |id| list_id.set(id),
                            }
                        }

                        div { class: "field",
                            label { class: "field-label", r#for: "create-due", {tr("截止日期", "Due date")} }
                            DateField {
                                id: "create-due".to_string(),
                                label: tr("截止日期", "Due date").to_string(),
                                value: current_due.clone(),
                                today: today.clone(),
                                compact: false,
                                on_change: move |value: String| {
                                    let previous_due = due_date();
                                    let previous_risk = risk_date();
                                    due_date.set(value.clone());
                                    if previous_risk.trim().is_empty() || previous_risk == previous_due {
                                        risk_date.set(value);
                                    }
                                },
                            }
                            div { class: "date-chips",
                                button {
                                    r#type: "button",
                                    class: "chip",
                                    onclick: {
                                        let value = today_chip.clone();
                                        move |_| {
                                            let previous_due = due_date();
                                            let previous_risk = risk_date();
                                            due_date.set(value.clone());
                                            if previous_risk.trim().is_empty() || previous_risk == previous_due {
                                                risk_date.set(value.clone());
                                            }
                                        }
                                    },
                                    {tr("今天", "Today")}
                                }
                                button {
                                    r#type: "button",
                                    class: "chip",
                                    onclick: {
                                        let value = tomorrow_chip.clone();
                                        move |_| {
                                            let previous_due = due_date();
                                            let previous_risk = risk_date();
                                            due_date.set(value.clone());
                                            if previous_risk.trim().is_empty() || previous_risk == previous_due {
                                                risk_date.set(value.clone());
                                            }
                                        }
                                    },
                                    {tr("明天", "Tomorrow")}
                                }
                                if !current_due.is_empty() {
                                    button {
                                        r#type: "button",
                                        class: "chip chip-muted",
                                        onclick: move |_| {
                                            let previous_due = due_date();
                                            let previous_risk = risk_date();
                                            due_date.set(String::new());
                                            if previous_risk.trim().is_empty() || previous_risk == previous_due {
                                                risk_date.set(String::new());
                                            }
                                        },
                                        {tr("清除", "Clear")}
                                    }
                                }
                            }
                        }
                    }

                    div { class: "field",
                        div { class: "field-label-row",
                            label { class: "field-label", r#for: "create-risk", {tr("风险阈值日期", "Risk threshold date")} }
                            span { class: "field-hint", {tr("默认与截止日期一致；超过该日期仍未完成会标记为风险", "Defaults to the due date; unfinished tasks past it are marked at risk")} }
                        }
                        DateField {
                            id: "create-risk".to_string(),
                            label: tr("风险阈值", "Risk threshold").to_string(),
                            value: current_risk.clone(),
                            today: today.clone(),
                            compact: false,
                            on_change: move |value| risk_date.set(value),
                        }
                    }

                    div { class: "field",
                        span { class: "field-label", {tr("优先级", "Priority")} }
                        div { class: "priority-picker", role: "group", aria_label: tr("优先级", "Priority"),
                            for level in Priority::ALL {
                                button {
                                    key: "{level.as_str()}",
                                    r#type: "button",
                                    class: if level == current_priority {
                                        format!("prio-option active {}", level.as_str())
                                    } else {
                                        format!("prio-option {}", level.as_str())
                                    },
                                    onclick: move |_| priority.set(level),
                                    Icon { name: "flag", size: 14 }
                                    span { {tf(
                                        format!("{}优先级", priority_label(level)),
                                        format!("{} priority", priority_label(level)),
                                    )} }
                                }
                            }
                        }
                    }

                    if let Some(message) = current_error {
                        div { class: "form-error",
                            Icon { name: "alert", size: 15 }
                            span { "{message}" }
                        }
                    }

                    div { class: "modal-foot",
                        span { class: "modal-foot-hint",
                            if fixed_list {
                                {tr("创建后会显示在依赖图谱中", "The task appears on the dependency graph")}
                            } else {
                                {tr("保存后自动选为前置依赖", "Saved as a prerequisite automatically")}
                            }
                        }
                        div { class: "modal-foot-right",
                            button {
                                r#type: "button",
                                class: "btn-secondary",
                                disabled: busy,
                                onclick: move |_| { if !busy { on_cancel.call(()); } },
                                {tr("取消", "Cancel")}
                            }
                            button {
                                r#type: "submit",
                                class: "btn-primary",
                                disabled: busy,
                                if busy {
                                    {tr("创建中…", "Creating…")}
                                } else if fixed_list {
                                    {tr("创建任务", "Create task")}
                                } else {
                                    {tr("保存并设为前置", "Save as prerequisite")}
                                }
                            }
                        }
                    }
                }
            }
        }

        if editing_notes() {
            RichTextEditorModal {
                initial: notes(),
                on_done: move |html| {
                    notes.set(html);
                    editing_notes.set(false);
                },
                on_cancel: move |_| editing_notes.set(false),
            }
        }

        if viewing_notes() {
            NotesViewerModal {
                eyebrow: "NOTES".to_string(),
                title: tr("备注", "Notes").to_string(),
                html: notes(),
                edit_label: tr("编辑备注", "Edit notes").to_string(),
                on_close: move |_| viewing_notes.set(false),
                on_edit: move |_| {
                    viewing_notes.set(false);
                    editing_notes.set(true);
                },
            }
        }
    }
}

#[component]
fn ProjectNotesModal(list: TodoList, on_close: EventHandler<()>) -> Element {
    let html = crate::richtext::to_html(&list.notes);
    rsx! {
        div {
            class: "modal-overlay",
            div { class: "modal-backdrop", onclick: move |_| on_close.call(()) }
            div {
                class: "modal-card project-notes-modal-card",
                role: "dialog",
                aria_modal: "true",
                aria_label: tr("项目备注", "Project notes"),
                div { class: "modal-head",
                    div {
                        div { class: "modal-eyebrow", "PROJECT NOTES" }
                        h2 { class: "modal-title", {tr("项目备注", "Project notes")} }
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
                div { class: "project-notes-modal-project", "{list.name}" }
                div { class: "project-notes-modal-body notes-rich", dangerous_inner_html: "{html}" }
            }
        }
    }
}

#[component]
fn ListFormModal(
    editing: Option<TodoList>,
    busy: bool,
    on_close: EventHandler<()>,
    on_save: EventHandler<ListFormValues>,
) -> Element {
    let is_edit = editing.is_some();
    let initial_name = editing
        .as_ref()
        .map(|list| list.name.clone())
        .unwrap_or_default();
    let initial_notes = editing
        .as_ref()
        .map(|list| list.notes.clone())
        .unwrap_or_default();
    let initial_color = editing
        .as_ref()
        .map(|list| list.color.to_ascii_uppercase())
        .unwrap_or_else(|| PALETTE[0].to_string());

    let mut name = use_signal(|| initial_name);
    let mut notes = use_signal(|| initial_notes);
    let mut color = use_signal(|| initial_color);
    let mut form_error = use_signal(|| None::<String>);
    let mut editing_notes = use_signal(|| false);
    let mut viewing_notes = use_signal(|| false);

    use_effect(move || focus_selector("#list-name"));

    let current_name = name();
    let current_notes = notes();
    let current_color = color();
    let current_error = form_error();
    let preview_name = {
        let trimmed = current_name.trim();
        if trimmed.is_empty() {
            tr("新项目", "New project").to_string()
        } else {
            trimmed.to_string()
        }
    };
    let heading = if is_edit {
        tr("编辑项目", "Edit project")
    } else {
        tr("新建项目", "New project")
    };
    let eyebrow = if is_edit {
        "EDIT PROJECT"
    } else {
        "NEW PROJECT"
    };

    rsx! {
        div {
            class: "modal-overlay",
            div { class: "modal-backdrop", onclick: move |_| { if !busy { on_close.call(()); } } }

            div { class: "modal-card list-modal", role: "dialog", aria_label: "{heading}",
                div { class: "modal-head",
                    div {
                        div { class: "modal-eyebrow", "{eyebrow}" }
                        h2 { class: "modal-title", "{heading}" }
                    }
                    button {
                        class: "icon-btn modal-close",
                        title: tr("关闭", "Close"),
                        aria_label: tr("关闭", "Close"),
                        onclick: move |_| { if !busy { on_close.call(()); } },
                        Icon { name: "close", size: 18 }
                    }
                }

                form {
                    class: "modal-form",
                    onsubmit: move |event| {
                        event.prevent_default();
                        let name_result = clean_list_name(&name());
                        let notes_result = clean_list_notes(&notes());
                        let color_result = clean_color(&color());
                        match (name_result, notes_result, color_result) {
                            (Ok(clean_name), Ok(clean_notes), Ok(clean_color)) => {
                                form_error.set(None);
                                on_save.call(ListFormValues {
                                    name: clean_name,
                                    notes: clean_notes,
                                    color: clean_color,
                                });
                            }
                            (Err(message), _, _)
                            | (_, Err(message), _)
                            | (_, _, Err(message)) => form_error.set(Some(message)),
                        }
                    },

                    div { class: "field",
                        label { class: "field-label", r#for: "list-name", {tr("项目名称", "Project name")} }
                        input {
                            id: "list-name",
                            class: "text-input title-input",
                            r#type: "text",
                            maxlength: "{LIST_NAME_MAX_CHARS}",
                            autocomplete: "off",
                            autofocus: true,
                            placeholder: tr("例如：阅读、健身、灵感", "e.g. Reading, Fitness, Ideas"),
                            value: "{current_name}",
                            oninput: move |event| {
                                name.set(event.value());
                                form_error.set(None);
                            },
                        }
                        div { class: "field-note list-name-note",
                            Icon { name: "folder", size: 13 }
                            span {
                                {tr("提示：名称中第一个「/」会在左侧面板折叠分组显示，例如「工作/官网」显示为「工作」下的「官网」。", "Tip: the first \"/\" makes the project appear under a collapsible group in the sidebar, e.g. \"Work/Website\" appears under \"Work\".")}
                            }
                        }
                    }

                    div { class: "field",
                        label { class: "field-label", r#for: "list-notes", {tr("项目备注", "Project notes")} }
                        NotesField {
                            id: "list-notes".to_string(),
                            notes: current_notes.clone(),
                            on_edit: move |_| editing_notes.set(true),
                            on_view: move |_| viewing_notes.set(true),
                        }
                    }

                    div { class: "field",
                        span { class: "field-label", {tr("标识颜色", "Colour")} }
                        div { class: "swatch-row", role: "group", aria_label: tr("项目颜色", "Project colour"),
                            for hex in PALETTE {
                                button {
                                    key: "{hex}",
                                    r#type: "button",
                                    class: if current_color == hex { "swatch active" } else { "swatch" },
                                    style: "background: {hex};",
                                    title: "{hex}",
                                    aria_label: tf(format!("选择颜色 {hex}"), format!("Choose colour {hex}")),
                                    aria_pressed: current_color == hex,
                                    onclick: move |_| color.set(hex.to_string()),
                                    if current_color == hex {
                                        Icon { name: "check", size: 15 }
                                    }
                                }
                            }
                        }
                    }

                    div { class: "list-preview",
                        span { class: "list-dot", style: "background: {current_color};" }
                        span { class: "list-preview-name", "{preview_name}" }
                        span { class: "list-preview-tag", {tr("预览", "Preview")} }
                    }

                    if let Some(message) = current_error {
                        div { class: "form-error",
                            Icon { name: "alert", size: 15 }
                            span { "{message}" }
                        }
                    }

                    div { class: "modal-foot",
                        span { class: "modal-foot-hint", {tr("项目只影响任务的分组，不会改变任务内容。", "Projects only group tasks; task content is not changed.")} }
                        div { class: "modal-foot-right",
                            button {
                                r#type: "button",
                                class: "btn-secondary",
                                disabled: busy,
                                onclick: move |_| { if !busy { on_close.call(()); } },
                                {tr("取消", "Cancel")}
                            }
                            button {
                                r#type: "submit",
                                class: "btn-primary",
                                disabled: busy,
                                if busy {
                                    {tr("保存中…", "Saving…")}
                                } else if is_edit {
                                    {tr("保存修改", "Save changes")}
                                } else {
                                    {tr("创建项目", "Create project")}
                                }
                            }
                        }
                    }
                }
            }
        }
        if editing_notes() {
            RichTextEditorModal {
                initial: notes(),
                on_done: move |html| {
                    notes.set(html);
                    form_error.set(None);
                    editing_notes.set(false);
                },
                on_cancel: move |_| editing_notes.set(false),
            }
        }
        if viewing_notes() {
            NotesViewerModal {
                eyebrow: "NOTES".to_string(),
                title: tr("备注", "Notes").to_string(),
                html: notes(),
                edit_label: tr("编辑备注", "Edit notes").to_string(),
                on_close: move |_| viewing_notes.set(false),
                on_edit: move |_| {
                    viewing_notes.set(false);
                    editing_notes.set(true);
                },
            }
        }
    }
}

#[component]
fn ConfirmDeleteListModal(
    list: TodoList,
    task_count: usize,
    busy: bool,
    on_close: EventHandler<()>,
    on_confirm: EventHandler<()>,
) -> Element {
    let list_name = list.name.clone();
    let detail = if task_count > 0 {
        tf(
            format!("其中的 {task_count} 个任务会被移动到「默认项目」，不会丢失。"),
            format!(
                "Its {task_count} task{} will be moved to \"Default project\" and nothing is lost.",
                if task_count == 1 { "" } else { "s" }
            ),
        )
    } else {
        tr(
            "这个项目目前是空的，删除后无法恢复。",
            "This project is empty. Deleting it cannot be undone.",
        )
        .to_string()
    };

    use_effect(move || focus_selector(".confirm-actions .btn-secondary"));

    rsx! {
        div {
            class: "modal-overlay",
            div { class: "modal-backdrop", onclick: move |_| { if !busy { on_close.call(()); } } }

            div { class: "modal-card confirm-modal", role: "dialog", aria_label: tr("删除项目", "Delete project"),
                div { class: "confirm-art warn", Icon { name: "trash", size: 26 } }
                div { class: "modal-eyebrow", "DELETE PROJECT" }
                h2 { class: "confirm-title", {tf(format!("删除项目「{list_name}」？"), format!("Delete project \"{list_name}\""))} }
                p { class: "confirm-body", "{detail}" }
                div { class: "confirm-actions",
                    button {
                        r#type: "button",
                        class: "btn-secondary",
                        disabled: busy,
                        onclick: move |_| { if !busy { on_close.call(()); } },
                        {tr("取消", "Cancel")}
                    }
                    button {
                        r#type: "button",
                        class: "btn-danger",
                        disabled: busy,
                        onclick: move |_| on_confirm.call(()),
                        if busy { {tr("删除中…", "Deleting…")} } else { {tr("删除项目", "Delete project")} }
                    }
                }
            }
        }
    }
}

#[component]
fn ConfirmCompleteListModal(
    list: TodoList,
    open_count: usize,
    busy: bool,
    on_close: EventHandler<()>,
    on_confirm: EventHandler<()>,
) -> Element {
    let list_name = list.name.clone();
    let detail = if open_count > 0 {
        tf(
            format!("项目中的 {open_count} 个未完成任务会立即标记为已完成，包括仍有未完成前置依赖的任务。"),
            format!(
                "The {open_count} unfinished task{} in this project will be marked as done immediately, including tasks still waiting on prerequisites.",
                if open_count == 1 { "" } else { "s" }
            ),
        )
    } else {
        tr(
            "这个项目目前没有未完成的任务。",
            "This project has no unfinished tasks.",
        )
        .to_string()
    };

    use_effect(move || focus_selector(".confirm-actions .btn-secondary"));

    rsx! {
        div {
            class: "modal-overlay",
            div { class: "modal-backdrop", onclick: move |_| { if !busy { on_close.call(()); } } }

            div { class: "modal-card confirm-modal", role: "dialog", aria_label: tr("完成项目", "Finish project"),
                div { class: "confirm-art success", Icon { name: "check", size: 26 } }
                div { class: "modal-eyebrow", "FINISH PROJECT" }
                h2 { class: "confirm-title", {tf(format!("完成项目「{list_name}」？"), format!("Finish project \"{list_name}\""))} }
                p { class: "confirm-body", "{detail}" }
                div { class: "confirm-actions",
                    button {
                        r#type: "button",
                        class: "btn-secondary",
                        disabled: busy,
                        onclick: move |_| { if !busy { on_close.call(()); } },
                        {tr("取消", "Cancel")}
                    }
                    button {
                        r#type: "button",
                        class: "btn-primary",
                        disabled: busy,
                        onclick: move |_| on_confirm.call(()),
                        if busy { {tr("完成中…", "Finishing…")} } else { {tr("完成项目", "Finish project")} }
                    }
                }
            }
        }
    }
}

#[component]
fn ConfirmClearCompletedModal(
    count: usize,
    busy: bool,
    on_close: EventHandler<()>,
    on_confirm: EventHandler<()>,
) -> Element {
    use_effect(move || focus_selector(".confirm-actions .btn-secondary"));

    rsx! {
        div {
            class: "modal-overlay",
            div { class: "modal-backdrop", onclick: move |_| { if !busy { on_close.call(()); } } }

            div { class: "modal-card confirm-modal", role: "dialog", aria_label: tr("清除已完成任务", "Clear completed tasks"),
                div { class: "confirm-art warn", Icon { name: "trash", size: 26 } }
                div { class: "modal-eyebrow", "CLEAR COMPLETED" }
                h2 { class: "confirm-title", {tf(format!("清除 {count} 项已完成任务？"), format!("Clear {count} completed task{}?", if count == 1 { "" } else { "s" }))} }
                p { class: "confirm-body", {tr("这些记录会被永久删除，未完成的任务不会受到影响。此操作无法撤销。", "These records will be deleted permanently. Unfinished tasks are not affected. This cannot be undone.")} }
                div { class: "confirm-actions",
                    button {
                        r#type: "button",
                        class: "btn-secondary",
                        disabled: busy,
                        onclick: move |_| { if !busy { on_close.call(()); } },
                        {tr("取消", "Cancel")}
                    }
                    button {
                        r#type: "button",
                        class: "btn-danger",
                        disabled: busy,
                        onclick: move |_| on_confirm.call(()),
                        if busy { {tr("清理中…", "Clearing…")} } else { {tr("全部清除", "Clear all")} }
                    }
                }
            }
        }
    }
}

#[component]
fn GithubSyncConflictModal(
    conflict: super_todo_core::GithubSyncConflict,
    on_close: EventHandler<()>,
    on_resolve: EventHandler<String>,
) -> Element {
    let repository = conflict.repository.clone();
    let local_time = crate::date::format_sync_time(conflict.local_revision);
    let remote_time = crate::date::format_sync_time(conflict.remote_revision);
    rsx! {
        div {
            class: "modal-overlay",
            div { class: "modal-backdrop", onclick: move |_| on_close.call(()) }
            div { class: "modal-card confirm-modal", role: "dialog",
                aria_label: t("sync.conflict.title"),
                div { class: "confirm-art warn", Icon { name: "repeat", size: 26 } }
                div { class: "modal-eyebrow", "SYNC CONFLICT" }
                h2 { class: "confirm-title", {t("sync.conflict.title")} }
                p { class: "confirm-body",
                    {t_args("sync.conflict.desc", &[repository])}
                }
                p { class: "confirm-body sync-conflict-revisions",
                    {t_args("sync.conflict.revisions", &[local_time, remote_time])}
                }
                div { class: "sync-conflict-actions",
                    button {
                        r#type: "button",
                        class: "btn-secondary",
                        onclick: move |_| on_close.call(()),
                        {t("sync.conflict.cancel")}
                    }
                    button {
                        r#type: "button",
                        class: "btn-secondary",
                        onclick: move |_| on_resolve.call("local".to_string()),
                        {t("sync.conflict.use_local")}
                    }
                    button {
                        r#type: "button",
                        class: "btn-primary",
                        onclick: move |_| on_resolve.call("github".to_string()),
                        {t("sync.conflict.use_github")}
                    }
                }
            }
        }
    }
}
