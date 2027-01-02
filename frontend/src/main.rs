mod api;
mod components;
mod date;
mod i18n;
mod markdown;
mod richtext;

use std::collections::{BTreeMap, BTreeSet};

use dioxus::prelude::*;
use gloo_timers::future::TimeoutFuture;
use super_todo_core::{
    clean_todo_fields, date_part, direct_dependencies, direct_dependents, external_project_links,
    filter_todos, graph_stats, list_open_count, project_graph_scope, view_anchor_date,
    view_counts, would_create_cycle, AiRunStatus, AppSnapshot, CreateListInput, CreateTodoInput,
    GithubSyncConfigView, GithubSyncProfileView, GithubSyncSettingsInput, Priority,
    RestoreCompletionInput,
    RestoreTodoInput, SyncDirection, TaskFlowInput, Todo, TodoCompletionState,
    TodoDependency, TodoList, UpdateListInput, UpdateTodoInput, View, ViewCounts, INBOX_LIST_ID,
};

use components::about_modal::AboutModal;
use components::ai_action_modal::latest_run_for_task;
use components::android::AndroidShell;
use components::composer::Composer;
use components::graph::{
    current_graph_state_json, store_graph_node_at, DependencyChange, GraphHistoryChange, GraphView,
};
use components::icons::Icon;
use components::language_modal::LanguageModal;
use components::mcp_modal::McpModal;
use components::modals::{
    ListFormValues, ModalHost, ModalState, Toast, ToastTone, ToastView, UndoAction,
};
use components::project_menu::{ProjectDialogMode, ProjectListDialog, ProjectPicker};
use components::pagination::Pagination;
use components::proxy_modal::{parse_proxy_settings, ProxyModal};
use components::running_ai::RunningAiView;
use components::settings_draft::{SettingsDrafts, SyncDraft};
use components::sidebar::{
    load_pinned_projects, save_pinned_projects, save_sidebar_collapsed, sidebar_collapsed, Sidebar,
};
use components::storage_modal::StorageModal;
use components::sync_modal::{sync_form_input, SyncSettingsModal};
use components::task_display_modal::TaskDisplayModal;
use components::task_row::TaskRow;
use components::theme_modal::{Theme, ThemeModal};
use components::update_modal::UpdateModal;
use i18n::{current_lang, t, t_args, tf, tr};

static MAIN_CSS: Asset = asset!("/assets/main.css");
static ANDROID_CSS: Asset = asset!("/assets/android.css");
static FLOW_CSS: Asset = asset!("/assets/flow.css");

/// Graph changes that were undone and can be redone. Kept globally so every
/// entry point that records an undo can invalidate stale redo states.
static GRAPH_REDO_STACK: GlobalSignal<Vec<UndoAction>> = Signal::global(|| Vec::new());

const DEFAULT_TASK_PAGE_SIZE: usize = 20;
const DEFAULT_RUNNING_PAGE_SIZE: usize = 10;
const DEFAULT_STOPPED_PAGE_SIZE: usize = 10;
const DEFAULT_RESULT_PAGE_SIZE: usize = 10;
const MIN_PAGE_SIZE: usize = 5;
const MAX_PAGE_SIZE: usize = 200;

#[wasm_bindgen::prelude::wasm_bindgen]
extern "C" {
    #[wasm_bindgen::prelude::wasm_bindgen(js_name = __superTodoTaskPageSize)]
    fn stored_task_page_size() -> i32;

    #[wasm_bindgen::prelude::wasm_bindgen(js_name = __superTodoSetTaskPageSize)]
    fn store_task_page_size(value: i32);

    #[wasm_bindgen::prelude::wasm_bindgen(js_name = __superTodoRunningPageSize)]
    fn stored_running_page_size() -> i32;

    #[wasm_bindgen::prelude::wasm_bindgen(js_name = __superTodoSetRunningPageSize)]
    fn store_running_page_size(value: i32);

    #[wasm_bindgen::prelude::wasm_bindgen(js_name = __superTodoStoppedPageSize)]
    fn stored_stopped_page_size() -> i32;

    #[wasm_bindgen::prelude::wasm_bindgen(js_name = __superTodoSetStoppedPageSize)]
    fn store_stopped_page_size(value: i32);

    #[wasm_bindgen::prelude::wasm_bindgen(js_name = __superTodoResultPageSize)]
    fn stored_result_page_size() -> i32;

    #[wasm_bindgen::prelude::wasm_bindgen(js_name = __superTodoSetResultPageSize)]
    fn store_result_page_size(value: i32);
}

fn load_task_page_size() -> usize {
    let saved = stored_task_page_size();
    let value = if saved > 0 {
        saved as usize
    } else {
        DEFAULT_TASK_PAGE_SIZE
    };
    value.clamp(MIN_PAGE_SIZE, MAX_PAGE_SIZE)
}

fn save_task_page_size(value: usize) {
    store_task_page_size(value.clamp(MIN_PAGE_SIZE, MAX_PAGE_SIZE) as i32);
}

fn load_running_page_size() -> usize {
    let saved = stored_running_page_size();
    let value = if saved > 0 {
        saved as usize
    } else {
        DEFAULT_RUNNING_PAGE_SIZE
    };
    value.clamp(MIN_PAGE_SIZE, MAX_PAGE_SIZE)
}

fn save_running_page_size(value: usize) {
    store_running_page_size(value.clamp(MIN_PAGE_SIZE, MAX_PAGE_SIZE) as i32);
}

fn load_stopped_page_size() -> usize {
    let saved = stored_stopped_page_size();
    let value = if saved > 0 {
        saved as usize
    } else {
        DEFAULT_STOPPED_PAGE_SIZE
    };
    value.clamp(MIN_PAGE_SIZE, MAX_PAGE_SIZE)
}

fn save_stopped_page_size(value: usize) {
    store_stopped_page_size(value.clamp(MIN_PAGE_SIZE, MAX_PAGE_SIZE) as i32);
}

fn load_result_page_size() -> usize {
    let saved = stored_result_page_size();
    let value = if saved > 0 {
        saved as usize
    } else {
        DEFAULT_RESULT_PAGE_SIZE
    };
    value.clamp(MIN_PAGE_SIZE, MAX_PAGE_SIZE)
}

fn save_result_page_size(value: usize) {
    store_result_page_size(value.clamp(MIN_PAGE_SIZE, MAX_PAGE_SIZE) as i32);
}

fn parse_page_size_input(value: &str) -> Result<usize, String> {
    match value.trim().parse::<usize>() {
        Ok(size) if (MIN_PAGE_SIZE..=MAX_PAGE_SIZE).contains(&size) => Ok(size),
        _ => Err(t_args(
            "task.display.invalid",
            &[MIN_PAGE_SIZE.to_string(), MAX_PAGE_SIZE.to_string()],
        )),
    }
}

const HOTKEY_SCRIPT: &str = r#"
    if (!window.__superTodoHotkeys) {
        window.__superTodoHotkeys = true;
        window.addEventListener('keydown', function (event) {
            const target = event.target;
            const tag = target && target.tagName ? target.tagName : '';
            const typing = tag === 'INPUT' || tag === 'TEXTAREA' || tag === 'SELECT' || (target && target.isContentEditable);
            if (event.key === 'Escape') {
                const datePicker = document.querySelector('.date-picker-overlay');
                if (datePicker) {
                    const cancel = datePicker.querySelector('.date-picker-cancel');
                    if (cancel) {
                        event.preventDefault();
                        cancel.click();
                    }
                    return;
                }
                const edgeMenuDismiss = document.getElementById('graph-edge-menu-dismiss');
                if (edgeMenuDismiss) {
                    event.preventDefault();
                    edgeMenuDismiss.click();
                    return;
                }
                const overlays = document.querySelectorAll('.modal-overlay');
                const topOverlay = overlays.length ? overlays[overlays.length - 1] : null;
                const closeButton = topOverlay && topOverlay.querySelector('.modal-close, .confirm-actions .btn-secondary');
                if (closeButton) {
                    event.preventDefault();
                    closeButton.click();
                } else if (!topOverlay) {
                    const projectPicker = document.querySelector('#graph-project-trigger[aria-expanded="true"]');
                    if (projectPicker && projectPicker.getClientRects().length) {
                        event.preventDefault();
                        projectPicker.click();
                    } else if (!document.documentElement.classList.contains('graph-zen')) {
                        const clearFocus = document.getElementById('graph-focus-clear');
                        if (clearFocus) {
                            event.preventDefault();
                            clearFocus.click();
                        }
                    }
                }
                return;
            }
            const isUndo = (event.metaKey || event.ctrlKey) && !event.shiftKey && event.key.toLowerCase() === 'z';
            // The graph view focuses the search box on entry, so `typing` is
            // true even though the user is not editing text. Undoing a graph
            // drag must still work from there. Only suppress the shortcut when
            // a real text editor has focus (a modal input or a contenteditable
            // such as the rich-notes editor).
            const editingText = (target && target.isContentEditable) ||
                (typing && document.querySelector('.modal-overlay'));
            if (isUndo && !editingText && !document.querySelector('.modal-overlay')) {
                const graphUndo = document.getElementById('graph-undo');
                if (graphUndo && !graphUndo.disabled) {
                    event.preventDefault();
                    graphUndo.click();
                    return;
                }
                const undo = document.querySelector('.toast-undo');
                if (undo) {
                    event.preventDefault();
                    undo.click();
                    return;
                }
            }
            const isRedo = (event.metaKey || event.ctrlKey) && !editingText &&
                !document.querySelector('.modal-overlay') &&
                ((event.shiftKey && event.key.toLowerCase() === 'z') || event.key.toLowerCase() === 'y');
            if (isRedo) {
                const graphRedo = document.getElementById('graph-redo');
                if (graphRedo && !graphRedo.disabled) {
                    event.preventDefault();
                    graphRedo.click();
                    return;
                }
            }
            const isDelete = event.key === 'Delete' || event.key === 'Backspace';
            // Delete removes the selected dependency edge. Text fields keep
            // their own Delete/Backspace behaviour, and open pickers/modals
            // suppress it just like they suppress graph undo.
            if (isDelete && !typing && !document.querySelector('.modal-overlay') &&
                !document.querySelector('.date-picker-overlay') &&
                !document.querySelector('.progress-menu, .config-menu')) {
                const deleteEdge = document.getElementById('graph-edge-delete');
                if (deleteEdge) {
                    event.preventDefault();
                    deleteEdge.click();
                    return;
                }
            }
            const isSearch = (event.metaKey || event.ctrlKey) && event.key.toLowerCase() === 'k';
            if (isSearch) {
                const input = document.getElementById('search-input');
                if (input) {
                    event.preventDefault();
                    input.focus();
                    input.select();
                }
                return;
            }
            if (!typing && event.key === '/') {
                const input = document.getElementById('search-input');
                if (input) {
                    event.preventDefault();
                    input.focus();
                }
            }
        });
    }
"#;

fn main() {
    dioxus::launch(App);
}

#[component]
fn App() -> Element {
    let mut snapshot = use_signal(|| None::<AppSnapshot>);
    let mut graph_state_version = use_signal(|| 0u64);
    // Last `graphState` value observed in a database snapshot. Local graph
    // edits are saved asynchronously, so an unrelated mutation's snapshot can
    // still carry the previous value; only a genuinely new database value
    // should be hydrated back into the browser.
    let mut seen_db_graph_state = use_signal(|| None::<String>);
    // Graph canvas state is authored in the browser but lives in SQLite so it
    // survives restarts and travels with backups. Whenever a snapshot arrives
    // (startup, sync pull, undo), seed the browser cache from it.
    use_effect(move || {
        let db_state = snapshot
            .read()
            .as_ref()
            .map(|data| data.graph_state.clone());
        if let Some(json) = db_state {
            if seen_db_graph_state.peek().as_deref() != Some(json.as_str()) {
                seen_db_graph_state.set(Some(json.clone()));
                if components::graph::hydrate_graph_state(&json) {
                    graph_state_version.set(graph_state_version() + 1);
                }
            }
        }
    });
    let mut load_error = use_signal(|| None::<String>);
    // Last change stamp observed from an external MCP write. The initial value
    // is captured at startup so our own writes do not trigger a refresh loop.
    let mut external_stamp = use_signal(String::new);

    let mut active_view = use_signal(|| View::All);
    let mut running_ai_open = use_signal(|| false);
    let mut stopping_ai_runs = use_signal(Vec::<i64>::new);
    let mut rerunning_ai_runs = use_signal(Vec::<i64>::new);
    let mut stopped_ai_run_ids = use_signal(Vec::<i64>::new);
    let mut running_now_ms = use_signal(|| js_sys::Date::now() as i64);
    let mut graph_project = use_signal(|| INBOX_LIST_ID);
    let mut graph_history_version = use_signal(|| 0u64);
    let mut graph_create_position = use_signal(|| None::<(i64, f32, f32)>);
    let mut graph_undo_stack = use_signal(Vec::<UndoAction>::new);
    let graph_undo_busy = use_signal(|| false);
    let mut graph_edit_pending = use_signal(|| false);
    let mut sidebar_is_collapsed = use_signal(sidebar_collapsed);
    let mut pinned_projects = use_signal(load_pinned_projects);
    let mut project_picker = use_signal(|| None::<ProjectPicker>);
    use_context_provider(|| project_picker);
    let mut projects_dialog_open = use_signal(|| false);
    let mut graph_projects_open = use_signal(|| false);
    let mut search = use_signal(String::new);
    let mut collapsed_groups = use_signal(BTreeSet::<String>::new);

    let mut quick_title = use_signal(String::new);
    let mut quick_list = use_signal(|| INBOX_LIST_ID);
    let mut quick_priority = use_signal(|| Priority::Medium);
    let mut quick_due = use_signal(String::new);
    let mut quick_risk = use_signal(String::new);
    let mut composer_error = use_signal(|| None::<String>);
    let mut submitting = use_signal(|| false);

    let mut modal = use_signal(|| None::<ModalState>);
    let mut graph_selected_todo = use_signal(|| None::<i64>);
    let mut modal_busy = use_signal(|| false);
    // Errors returned by the backend while saving the edit modal are shown
    // inline inside that modal instead of as a toast.
    let mut modal_error = use_signal(|| None::<String>);
    let mut toast = use_signal(|| None::<Toast>);

    // Optional GitHub backup state. The token itself stays in the backend's
    // local config file and is never mirrored in this UI state.
    let mut sync_config = use_signal(GithubSyncConfigView::default);
    let mut settings_open = use_signal(|| false);
    let mut settings_tab = use_signal(|| 0usize);
    let mut theme = use_signal(|| Theme::Paper);
    let mut task_page_size = use_signal(load_task_page_size);
    let mut running_page_size = use_signal(load_running_page_size);
    let mut stopped_page_size = use_signal(load_stopped_page_size);
    let mut result_page_size = use_signal(load_result_page_size);
    let mut task_page = use_signal(|| 0usize);
    let mut completed_task_page = use_signal(|| 0usize);
    let mut overdue_task_page = use_signal(|| 0usize);
    let mut task_list_tab = use_signal(|| TaskListTab::Open);
    let mut mcp_status = use_signal(|| api::McpStatus {
        enabled: false,
        port: 0,
        url: String::new(),
    });
    let mut mcp_results = use_signal(Vec::<api::McpConfigResult>::new);
    let mut mcp_busy = use_signal(|| false);
    // Optional CLI execution settings.
    let mut ai_agent_settings = use_signal(api::AiAgentSettings::default);
    let mut ai_agent_settings_loaded = use_signal(|| false);
    let mut ai_agent_saving = use_signal(|| false);
    let mut ai_agent_error = use_signal(|| None::<String>);
    let mut ai_agents = use_signal(Vec::<api::AiAgentInfo>::new);
    let ai_agents_detecting = use_signal(|| false);
    let mut ai_agent_installing = use_signal(|| None::<String>);
    let mut ai_agent_uninstalling = use_signal(|| None::<String>);
    let mut agent_models =
        use_signal(std::collections::HashMap::<String, crate::api::AiAgentModels>::new);
    let agent_models_loading = use_signal(|| false);
    // Desktop auto-update state. The settings dialog opens on the update tab
    // when a startup check finds a newer release.
    let mut update_info = use_signal(|| None::<api::UpdateInfo>);
    let mut update_busy = use_signal(|| false);
    let mut update_installed = use_signal(|| false);
    let mut update_checked = use_signal(|| false);
    let mut update_progress = use_signal(api::DownloadProgress::default);
    let mut update_error = use_signal(|| None::<String>);
    let mut update_saved_path = use_signal(|| None::<String>);
    let mut app_version = use_signal(String::new);
    // Desktop unified storage root settings.
    let mut storage_root_location = use_signal(|| None::<api::StorageRootLocation>);
    let mut storage_busy = use_signal(|| false);
    let mut storage_error = use_signal(|| None::<String>);
    // HTTP / SOCKS5 proxy for all outbound connections.
    let mut proxy_settings = use_signal(api::ProxySettings::default);
    let mut proxy_busy = use_signal(|| false);
    let mut proxy_testing = use_signal(|| false);
    let mut proxy_error = use_signal(|| None::<String>);
    let mut proxy_test_ok = use_signal(|| false);
    let mut sync_modal_error = use_signal(|| None::<String>);
    let mut sync_saving = use_signal(|| false);
    let mut sync_running = use_signal(|| false);
    let mut sync_dirty = use_signal(|| false);
    let mut settings_drafts = use_signal(|| {
        SettingsDrafts::from_applied(
            Theme::Paper,
            current_lang(),
            DEFAULT_TASK_PAGE_SIZE,
            DEFAULT_RUNNING_PAGE_SIZE,
            DEFAULT_STOPPED_PAGE_SIZE,
            DEFAULT_RESULT_PAGE_SIZE,
            &GithubSyncConfigView::default(),
            &api::ProxySettings::default(),
            &api::AiAgentSettings::default(),
            None,
        )
    });
    let mut settings_notice = use_signal(|| false);
    let mut task_page_size_error = use_signal(|| None::<String>);
    let mut running_page_size_error = use_signal(|| None::<String>);
    let mut stopped_page_size_error = use_signal(|| None::<String>);
    let mut result_page_size_error = use_signal(|| None::<String>);
    let mark_settings_edited = EventHandler::new(move |_: ()| {
        settings_notice.set(false);
        task_page_size_error.set(None);
        running_page_size_error.set(None);
        stopped_page_size_error.set(None);
        result_page_size_error.set(None);
        sync_modal_error.set(None);
        proxy_error.set(None);
        proxy_test_ok.set(false);
        storage_error.set(None);
        ai_agent_error.set(None);
    });
    let open_settings = EventHandler::new(move |tab: usize| {
        let drafts = SettingsDrafts::from_applied(
            theme(),
            current_lang(),
            task_page_size(),
            running_page_size(),
            stopped_page_size(),
            result_page_size(),
            &sync_config(),
            &proxy_settings(),
            &ai_agent_settings(),
            storage_root_location().as_ref(),
        );
        settings_drafts.set(drafts);
        settings_notice.set(false);
        task_page_size_error.set(None);
        running_page_size_error.set(None);
        stopped_page_size_error.set(None);
        result_page_size_error.set(None);
        sync_modal_error.set(None);
        proxy_error.set(None);
        proxy_test_ok.set(false);
        storage_error.set(None);
        ai_agent_error.set(None);
        settings_tab.set(tab);
        settings_open.set(true);
    });
    // Graph layout edits are persisted on the canvas and share the automatic
    // GitHub sync with every other mutation.
    let mut applied_graph_save = use_signal(|| components::graph::GRAPH_STATE_SAVED());
    use_effect(move || {
        let version = components::graph::GRAPH_STATE_SAVED();
        if version == applied_graph_save() {
            return;
        }
        applied_graph_save.set(version);
        sync_after_mutation(sync_config, sync_running, sync_dirty, toast, snapshot);
    });

    // Keep backend messages (errors, sync feedback) in the chosen language.
    use_effect(move || {
        let lang = current_lang();
        spawn(async move {
            let _ = api::set_ui_language(lang.id().to_string()).await;
        });
    });

    // Load persisted AI agent selection eagerly so the settings dialog always
    // opens with the saved agent and model.
    use_future(move || async move {
        if api::is_mobile() {
            return;
        }
        if let Ok(settings) = api::ai_get_agent_settings().await {
            ai_agent_settings.set(settings.clone());
            ai_agent_settings_loaded.set(true);
            if settings_open() {
                let mut next = settings_drafts();
                next.agent = settings;
                settings_drafts.set(next);
            }
        }
        if let Ok(agents) = api::ai_detect_agents().await {
            ai_agents.set(agents);
        }
    });

    // General AI context lives in SQLite and travels with GitHub backups, so
    // refresh the local copy whenever the active database snapshot changes.
    use_effect(move || {
        let Some(data) = snapshot() else {
            return;
        };
        if ai_agent_settings.peek().ai_context == data.ai_context {
            return;
        }
        let mut current = ai_agent_settings.peek().clone();
        current.ai_context = data.ai_context.clone();
        ai_agent_settings.set(current);
        if settings_open() {
            let mut next = settings_drafts.peek().clone();
            next.agent.ai_context = data.ai_context;
            settings_drafts.set(next);
        }
    });

    use_future(move || async move {
        match api::bootstrap().await {
            Ok(data) => {
                snapshot.set(Some(data));
                load_error.set(None);
            }
            Err(message) => load_error.set(Some(message)),
        }
        if let Ok(stamp) = api::external_change_stamp().await {
            external_stamp.set(stamp);
        }
        if !api::is_mobile() {
            if let Ok(status) = api::agent_mcp_status().await {
                mcp_status.set(status);
            }
        }
        if let Ok(view) = api::github_sync_get_settings().await {
            let enabled = view.enabled;
            sync_config.set(view);
            if enabled && snapshot.peek().is_some() {
                run_sync_worker(
                    false,
                    sync_config,
                    sync_running,
                    sync_dirty,
                    toast,
                    snapshot,
                    Some(modal),
                );
            }
        }
        if !api::is_mobile() {
            if let Ok(location) = api::storage_get_root().await {
                storage_root_location.set(Some(location));
            }
            if let Ok(settings) = api::proxy_get_settings().await {
                proxy_settings.set(settings);
            }
            if let Ok(version) = api::app_version().await {
                app_version.set(version);
            }
            // Silent startup check: mark the settings entry instead of
            // interrupting the user with a dialog. Network failures are ignored.
            match api::check_update().await {
                Ok(Some(release)) => {
                    update_info.set(Some(release));
                    update_checked.set(true);
                }
                Ok(None) => update_checked.set(true),
                Err(_) => {}
            }
        }
    });

    // Periodically look for new releases in long-running sessions; the result
    // only drives the Settings badge, never an automatic dialog.
    use_future(move || async move {
        loop {
            TimeoutFuture::new(30 * 60 * 1000).await;
            if !api::is_mobile() && !update_installed() {
                if let Ok(Some(release)) = api::check_update().await {
                    update_info.set(Some(release));
                    update_checked.set(true);
                }
            }
        }
    });

    use_effect(move || {
        spawn(async move {
            let _ = document::eval(HOTKEY_SCRIPT).await;
        });
    });

    use_effect(move || {
        spawn(async move {
            let eval = document::eval("return document.documentElement.dataset.theme || 'paper';");
            if let Ok(value) = eval.join::<String>().await {
                theme.set(Theme::from_id(&value));
            }
        });
    });

    // ------------------------------------------------------------- handlers

    let mut open_modal = move |state: ModalState| {
        blur_active_element();
        modal_error.set(None);
        graph_edit_pending.set(false);
        modal.set(Some(state));
    };

    let mut start_mcp = move |_| {
        if mcp_busy() {
            return;
        }
        mcp_busy.set(true);
        spawn(async move {
            match api::agent_mcp_start_and_configure().await {
                Ok((status, results)) => {
                    mcp_status.set(status);
                    mcp_results.set(results);
                    push_toast(
                        toast,
                        tr("MCP 已启动并写入 agent 配置", "MCP started and agents configured").to_string(),
                        ToastTone::Success,
                        None,
                    );
                }
                Err(message) => push_toast(toast, message, ToastTone::Error, None),
            }
            mcp_busy.set(false);
        });
    };

    let mut stop_mcp = move |_| {
        if mcp_busy() {
            return;
        }
        mcp_busy.set(true);
        spawn(async move {
            match api::agent_mcp_stop().await {
                Ok(status) => {
                    mcp_status.set(status);
                    mcp_results.set(Vec::new());
                    push_toast(
                        toast,
                        tr("MCP 服务已停止", "MCP server stopped").to_string(),
                        ToastTone::Info,
                        None,
                    );
                }
                Err(message) => push_toast(toast, message, ToastTone::Error, None),
            }
            mcp_busy.set(false);
        });
    };

    let retry_load = move |_| {
        load_error.set(None);
        spawn(async move {
            match api::bootstrap().await {
                Ok(data) => snapshot.set(Some(data)),
                Err(message) => load_error.set(Some(message)),
            }
            if let Ok(view) = api::github_sync_get_settings().await {
                sync_config.set(view);
            }
        });
    };

    // Called after every successful local mutation; the worker coalesces
    // bursts of edits into at most one queued follow-up sync.
    let auto_sync = move || {
        if !sync_config.peek().enabled {
            return;
        }
        run_sync_worker(
            false,
            sync_config,
            sync_running,
            sync_dirty,
            toast,
            snapshot,
            Some(modal),
        );
    };

    let resolve_sync_conflict = move |choice: String| {
        if sync_running() {
            return;
        }
        sync_running.set(true);
        spawn(async move {
            match api::github_sync_resolve(&choice).await {
                Ok(result) => {
                    modal.set(None);
                    let mut view = sync_config();
                    let url = result.url.clone();
                    view.last_sync_at = Some(result.synced_at);
                    view.last_sync_url = Some(url.clone());
                    view.last_sync_error = None;
                    update_active_profile(&mut view, |profile| {
                        profile.last_sync_at = Some(result.synced_at);
                        profile.last_sync_url = Some(url);
                        profile.last_sync_error = None;
                    });
                    sync_config.set(view);
                    if let Some(restored) = result.restored_snapshot {
                        snapshot.set(Some(restored));
                    }
                    let message = if result.direction == SyncDirection::Pulled {
                        t("sync.conflict.toast_github")
                    } else {
                        t("sync.conflict.toast_local")
                    };
                    toast_now(toast, message, ToastTone::Success);
                }
                Err(message) => {
                    toast_now(toast, message, ToastTone::Error);
                }
            }
            sync_running.set(false);
        });
    };

    // Poll for writes made by the MCP server (or another process) and refresh
    // the whole snapshot when the external change stamp advances. One second
    // keeps the UI near-live without a noticeable polling cost.
    use_future(move || async move {
        loop {
            TimeoutFuture::new(1000).await;
            running_now_ms.set(js_sys::Date::now() as i64);
            let stamp = match api::external_change_stamp().await {
                Ok(stamp) => stamp,
                Err(_) => continue,
            };
            if stamp.is_empty() || stamp == external_stamp.peek().clone() {
                continue;
            }
            external_stamp.set(stamp);
            match api::bootstrap().await {
                Ok(data) => {
                    snapshot.set(Some(data));
                    load_error.set(None);
                }
                Err(message) => load_error.set(Some(message)),
            }
            if let Ok(view) = api::github_sync_get_settings().await {
                sync_config.set(view);
            }
            auto_sync();
        }
    });

    // Poll the backend's download progress while an update is installing.
    use_future(move || async move {
        loop {
            if *update_busy.peek() {
                if let Ok(value) = api::update_progress().await {
                    update_progress.set(value);
                }
            }
            TimeoutFuture::new(200).await;
        }
    });

    let run_update_check = move |_| {
        if update_busy() {
            return;
        }
        update_busy.set(true);
        update_error.set(None);
        update_saved_path.set(None);
        spawn(async move {
            match api::check_update().await {
                Ok(Some(release)) => {
                    update_info.set(Some(release));
                    update_installed.set(false);
                    update_checked.set(true);
                }
                Ok(None) => {
                    update_info.set(None);
                    update_error.set(None);
                    update_checked.set(true);
                }
                Err(message) => {
                    update_checked.set(false);
                    update_error.set(Some(message));
                }
            }
            update_busy.set(false);
        });
    };

    let run_update_install = move |_: ()| {
        if update_busy() {
            return;
        }
        update_busy.set(true);
        update_error.set(None);
        update_saved_path.set(None);
        spawn(async move {
            match api::install_update().await {
                Ok(result) => {
                    update_saved_path.set(result.saved_path);
                    update_installed.set(true);
                }
                Err(message) => update_error.set(Some(message)),
            }
            update_busy.set(false);
        });
    };

    let relaunch_app = move |_| {
        spawn(async move {
            if let Err(message) = api::relaunch_app().await {
                update_error.set(Some(message));
            }
        });
    };

    let mut save_storage_root = move |root: String| {
        if storage_busy() {
            return;
        }
        storage_busy.set(true);
        storage_error.set(None);
        spawn(async move {
            let root = root.trim().to_string();
            let root = if root.is_empty() { None } else { Some(root) };
            match api::storage_save_root(root).await {
                Ok(location) => {
                    let needs_restart = location.restart_required;
                    storage_root_location.set(Some(location));
                    if !needs_restart {
                        toast_now(toast, t("storage.saved_no_restart"), ToastTone::Success);
                    }
                }
                Err(message) => {
                    storage_error.set(Some(message));
                    settings_notice.set(false);
                }
            }
            storage_busy.set(false);
        });
    };

    let mut save_proxy_settings = move |input: api::ProxySettings| {
        if proxy_busy() || proxy_testing() {
            return;
        }
        proxy_busy.set(true);
        proxy_error.set(None);
        proxy_test_ok.set(false);
        spawn(async move {
            match api::proxy_save_settings(input).await {
                Ok(saved) => {
                    proxy_settings.set(saved);
                    toast_now(toast, t("proxy.saved"), ToastTone::Success);
                }
                Err(message) => {
                    proxy_error.set(Some(message));
                    settings_notice.set(false);
                }
            }
            proxy_busy.set(false);
        });
    };

    let test_proxy_settings = move |input: api::ProxySettings| {
        if proxy_busy() || proxy_testing() {
            return;
        }
        proxy_testing.set(true);
        proxy_error.set(None);
        proxy_test_ok.set(false);
        spawn(async move {
            match api::proxy_test(input).await {
                Ok(()) => proxy_test_ok.set(true),
                Err(message) => proxy_error.set(Some(message)),
            }
            proxy_testing.set(false);
        });
    };

    let mut save_sync_settings = move |input: GithubSyncSettingsInput| {
        if sync_saving() {
            return;
        }
        if sync_running() {
            sync_modal_error.set(Some(
                tr(
                    "正在同步中，请稍候再保存",
                    "A sync is running, please save again shortly",
                )
                .to_string(),
            ));
            settings_notice.set(false);
            return;
        }
        let submitted_token = input.token.trim().to_string();
        let previous_target = {
            let current = sync_config.peek();
            (
                current.repository.clone(),
                current.branch.clone(),
                current.path.clone(),
            )
        };
        sync_saving.set(true);
        sync_modal_error.set(None);
        spawn(async move {
            match api::github_sync_save_settings(input).await {
                Ok(view) => {
                    sync_saving.set(false);
                    let target_changed = previous_target
                        != (
                            view.repository.clone(),
                            view.branch.clone(),
                            view.path.clone(),
                        );
                    let should_sync = view.enabled;
                    sync_config.set(view);
                    sync_modal_error.set(None);
                    sync_dirty.set(false);
                    if !submitted_token.is_empty() {
                        let mut next = settings_drafts();
                        if next.sync.token.trim() == submitted_token {
                            next.sync.token.clear();
                            settings_drafts.set(next);
                        }
                    }
                    if target_changed {
                        if let Ok(data) = api::bootstrap().await {
                            snapshot.set(Some(data));
                        }
                        if should_sync {
                            auto_sync();
                        }
                    }
                    toast_now(
                        toast,
                        t("github.ui.settings_saved"),
                        ToastTone::Success,
                    );
                }
                Err(message) => {
                    sync_saving.set(false);
                    sync_modal_error.set(Some(message));
                    settings_notice.set(false);
                }
            }
        });
    };

    let select_sync_profile = move |id: String| {
        if sync_saving() {
            return;
        }
        if sync_running() {
            sync_modal_error.set(Some(
                t("github.ui.syncing_switch")
                .to_string(),
            ));
            settings_notice.set(false);
            return;
        }
        sync_saving.set(true);
        sync_modal_error.set(None);
        spawn(async move {
            match api::github_sync_select_profile(&id).await {
                Ok(view) => {
                    sync_saving.set(false);
                    sync_config.set(view.clone());
                    let mut next = settings_drafts();
                    next.sync = SyncDraft::from_config(&view);
                    settings_drafts.set(next);
                    if let Ok(data) = api::bootstrap().await {
                        snapshot.set(Some(data));
                    }
                    sync_modal_error.set(None);
                    settings_notice.set(false);
                    auto_sync();
                }
                Err(message) => {
                    sync_saving.set(false);
                    sync_modal_error.set(Some(message));
                    settings_notice.set(false);
                }
            }
        });
    };

    let create_sync_profile = move |input: GithubSyncSettingsInput| {
        if sync_saving() {
            return;
        }
        if sync_running() {
            sync_modal_error.set(Some(
                t("github.ui.syncing_add")
                .to_string(),
            ));
            settings_notice.set(false);
            return;
        }
        sync_saving.set(true);
        sync_modal_error.set(None);
        spawn(async move {
            match api::github_sync_create_profile(input).await {
                Ok(view) => {
                    sync_saving.set(false);
                    sync_config.set(view.clone());
                    let mut next = settings_drafts();
                    next.sync = SyncDraft::from_config(&view);
                    settings_drafts.set(next);
                    sync_modal_error.set(None);
                    settings_notice.set(false);
                    if let Ok(data) = api::bootstrap().await {
                        snapshot.set(Some(data));
                    }
                    toast_now(
                        toast,
                        t("github.ui.profile_added"),
                        ToastTone::Success,
                    );
                    auto_sync();
                }
                Err(message) => {
                    sync_saving.set(false);
                    sync_modal_error.set(Some(message));
                    settings_notice.set(false);
                }
            }
        });
    };

    let delete_sync_profile = move |id: String| {
        if sync_saving() {
            return;
        }
        if sync_running() {
            sync_modal_error.set(Some(
                t("github.ui.syncing_delete")
                .to_string(),
            ));
            settings_notice.set(false);
            return;
        }
        let previous_active = sync_config().active_id;
        sync_saving.set(true);
        sync_modal_error.set(None);
        spawn(async move {
            match api::github_sync_delete_profile(&id).await {
                Ok(view) => {
                    sync_saving.set(false);
                    let active_changed = view.active_id != previous_active;
                    sync_config.set(view.clone());
                    if active_changed {
                        let mut next = settings_drafts();
                        next.sync = SyncDraft::from_config(&view);
                        settings_drafts.set(next);
                        if let Ok(data) = api::bootstrap().await {
                            snapshot.set(Some(data));
                        }
                        auto_sync();
                    }
                    sync_modal_error.set(None);
                    settings_notice.set(false);
                    toast_now(
                        toast,
                        t("github.ui.profile_deleted"),
                        ToastTone::Success,
                    );
                }
                Err(message) => {
                    sync_saving.set(false);
                    sync_modal_error.set(Some(message));
                    settings_notice.set(false);
                }
            }
        });
    };

    let pin_sync_profile = move |(id, pinned): (String, bool)| {
        if sync_saving() {
            return;
        }
        if sync_running() {
            sync_modal_error.set(Some(
                t("github.ui.syncing_pin")
                .to_string(),
            ));
            settings_notice.set(false);
            return;
        }
        sync_saving.set(true);
        sync_modal_error.set(None);
        spawn(async move {
            match api::github_sync_set_profile_pinned(&id, pinned).await {
                Ok(view) => {
                    sync_saving.set(false);
                    sync_config.set(view);
                    sync_modal_error.set(None);
                }
                Err(message) => {
                    sync_saving.set(false);
                    sync_modal_error.set(Some(message));
                    settings_notice.set(false);
                }
            }
        });
    };

    let mut apply_theme = move |next: Theme| {
        theme.set(next);
        let id = next.id();
        spawn(async move {
            let _ = document::eval(&format!(
                "window.__superTodoSetTheme ? window.__superTodoSetTheme('{id}') : (document.documentElement.dataset.theme = '{id}', localStorage.setItem('__super_todo_theme_v1', '{id}'));"
            ))
            .await;
        });
    };

    let mut select_view = move |view: View| {
        running_ai_open.set(false);
        graph_projects_open.set(false);
        task_page.set(0);
        completed_task_page.set(0);
        overdue_task_page.set(0);
        task_list_tab.set(TaskListTab::Open);
        let today_now = date::today_iso();
        search.set(String::new());
        composer_error.set(None);
        quick_priority.set(Priority::Medium);
        match &view {
            View::Today => {
                quick_list.set(INBOX_LIST_ID);
                let due = date::day_with_default_time(&today_now);
                quick_due.set(due.clone());
                quick_risk.set(due);
            }
            View::Upcoming => {
                quick_list.set(INBOX_LIST_ID);
                let due = date::day_with_default_time(&date::add_days(&today_now, 1));
                quick_due.set(due.clone());
                quick_risk.set(due);
            }
            View::List(id) => {
                quick_list.set(*id);
                quick_due.set(String::new());
                quick_risk.set(String::new());
                graph_project.set(*id);
            }
            View::All | View::Completed | View::Graph => {
                quick_list.set(INBOX_LIST_ID);
                quick_due.set(String::new());
                quick_risk.set(String::new());
            }
        }
        let focus_search = matches!(view, View::Completed | View::Graph);
        active_view.set(view);
        // On phones/tablets, switching views should not pop up the soft keyboard.
        if focus_search {
            focus_id_if_desktop("search-input");
        } else {
            focus_id_if_desktop("quick-add-input");
        }
    };

    let select_running_ai = move |_| {
        graph_projects_open.set(false);
        running_ai_open.set(true);
        search.set(String::new());
    };

    let open_ai_task = move |todo: Todo| {
        let todo_id = todo.id;
        let list_id = todo.list_id;
        let today_now = date::today_iso();
        let is_overdue = !todo.completed
            && view_anchor_date(&todo)
                .is_some_and(|anchor| date_part(anchor) < date_part(&today_now));
        let target_tab = if todo.completed {
            TaskListTab::Completed
        } else if is_overdue {
            TaskListTab::Overdue
        } else {
            TaskListTab::Open
        };
        running_ai_open.set(false);
        graph_projects_open.set(false);
        search.set(String::new());
        composer_error.set(None);
        quick_list.set(list_id);
        quick_priority.set(Priority::Medium);
        quick_due.set(String::new());
        quick_risk.set(String::new());
        graph_project.set(list_id);
        let group_prefix = format!("list-{list_id}:");
        collapsed_groups
            .write()
            .retain(|key| !key.starts_with(&group_prefix));
        task_list_tab.set(target_tab);
        task_page.set(0);
        completed_task_page.set(0);
        overdue_task_page.set(0);
        let page_size = task_page_size().max(1);
        let target_page = snapshot
            .peek()
            .as_ref()
            .map(|data| {
                filter_todos(&data.todos, &View::List(list_id), "", &today_now)
                    .into_iter()
                    .filter(|task| match target_tab {
                        TaskListTab::Completed => task.completed,
                        TaskListTab::Overdue => {
                            !task.completed
                                && view_anchor_date(task).is_some_and(|anchor| {
                                    date_part(anchor) < date_part(&today_now)
                                })
                        }
                        TaskListTab::Open => {
                            !task.completed
                                && !view_anchor_date(task).is_some_and(|anchor| {
                                    date_part(anchor) < date_part(&today_now)
                                })
                        }
                    })
                    .position(|task| task.id == todo_id)
                    .map(|index| index / page_size)
                    .unwrap_or(0)
            })
            .unwrap_or(0);
        match target_tab {
            TaskListTab::Open => task_page.set(target_page),
            TaskListTab::Overdue => overdue_task_page.set(target_page),
            TaskListTab::Completed => completed_task_page.set(target_page),
        }
        active_view.set(View::List(list_id));
        spawn(async move {
            TimeoutFuture::new(80).await;
            let selector =
                serde_json::to_string(&format!("#task-{todo_id}")).unwrap_or_else(|_| "\"\"".to_string());
            let _ = document::eval(&format!(
                "requestAnimationFrame(() => {{ const el = document.querySelector({selector}); if (el) {{ el.scrollIntoView({{ block: 'center', behavior: 'smooth' }}); el.classList.add('task-row-focus'); window.clearTimeout(el.__focusTimer); el.__focusTimer = window.setTimeout(() => el.classList.remove('task-row-focus'), 1800); }} }});"
            ))
            .await;
        });
    };

    let stop_running_ai = move |run_id: i64| {
        if stopping_ai_runs().contains(&run_id) {
            return;
        }
        let mut ids = stopping_ai_runs();
        ids.push(run_id);
        stopping_ai_runs.set(ids);
        spawn(async move {
            let title = snapshot
                .peek()
                .as_ref()
                .and_then(|data| {
                    let todo_id = data.ai_runs.iter().find(|run| run.id == run_id)?.todo_id;
                    data.todos
                        .iter()
                        .find(|todo| todo.id == todo_id)
                        .map(|todo| todo.title.clone())
                })
                .unwrap_or_default();
            let result = api::ai_stop_run(run_id).await;
            let mut ids = stopping_ai_runs();
            ids.retain(|id| *id != run_id);
            stopping_ai_runs.set(ids);
            match result {
                Ok(data) => {
                    let confirmed = data.ai_runs.iter().any(|run| {
                        run.id == run_id && run.status == super_todo_core::AiRunStatus::Cancelled
                    });
                    if confirmed {
                        let mut stopped = stopped_ai_run_ids();
                        if !stopped.contains(&run_id) {
                            stopped.push(run_id);
                            stopped_ai_run_ids.set(stopped);
                        }
                        toast_now(
                            toast,
                            i18n::t_args("ai.running.toast_stopped", &[title]),
                            ToastTone::Success,
                        );
                    }
                    snapshot.set(Some(data));
                    auto_sync();
                }
                Err(message) => {
                    toast_now(
                        toast,
                        i18n::t_args("ai.running.toast_error", &[message]),
                        ToastTone::Error,
                    );
                }
            }
        });
    };

    let rerun_ai_run = move |run_id: i64| {
        if rerunning_ai_runs().contains(&run_id) {
            return;
        }
        let mut ids = rerunning_ai_runs();
        ids.push(run_id);
        rerunning_ai_runs.set(ids);
        spawn(async move {
            let result = api::ai_rerun_run(run_id).await;
            let mut ids = rerunning_ai_runs();
            ids.retain(|id| *id != run_id);
            rerunning_ai_runs.set(ids);
            match result {
                Ok(data) => {
                    snapshot.set(Some(data));
                    modal.set(None);
                    toast_now(toast, t("ai.running.toast_rerun"), ToastTone::Success);
                    auto_sync();
                }
                Err(message) => {
                    toast_now(
                        toast,
                        i18n::t_args("ai.running.toast_rerun_error", &[message]),
                        ToastTone::Error,
                    );
                }
            }
        });
    };

    let delete_ai_result = move |run_id: i64| {
        spawn(async move {
            match api::ai_delete_run(run_id).await {
                Ok(data) => {
                    let mut ids = stopped_ai_run_ids();
                    ids.retain(|id| *id != run_id);
                    stopped_ai_run_ids.set(ids);
                    snapshot.set(Some(data));
                    auto_sync();
                }
                Err(message) => {
                    toast_now(toast, message, ToastTone::Error);
                }
            }
        });
    };

    let clear_ai_results = move |_| {
        spawn(async move {
            match api::ai_clear_finished_runs().await {
                Ok(data) => {
                    snapshot.set(Some(data));
                    auto_sync();
                }
                Err(message) => {
                    toast_now(toast, message, ToastTone::Error);
                }
            }
        });
    };

    let clear_ai_stopped = move |_| {
        spawn(async move {
            match api::ai_clear_stopped_runs().await {
                Ok(data) => {
                    stopped_ai_run_ids.set(Vec::new());
                    snapshot.set(Some(data));
                    auto_sync();
                }
                Err(message) => {
                    toast_now(toast, message, ToastTone::Error);
                }
            }
        });
    };

    let mut select_graph_project = move |id: i64| {
        graph_project.set(id);
        if graph_projects_open() {
            graph_projects_open.set(false);
            focus_id("graph-project-trigger");
        }
    };

    let mut submit_quick = move |_| {
        if submitting() {
            return;
        }
        let view = active_view();
        let today_now = date::today_iso();
        let mut due = quick_due();
        let mut risk = quick_risk();
        if due.trim().is_empty() {
            match view {
                View::Today => {
                    due = date::day_with_default_time(&today_now);
                    if risk.trim().is_empty() {
                        risk = due.clone();
                    }
                }
                View::Upcoming => {
                    due = date::day_with_default_time(&date::add_days(&today_now, 1));
                    if risk.trim().is_empty() {
                        risk = due.clone();
                    }
                }
                _ => {}
            }
        }
        let due_opt = if due.trim().is_empty() {
            None
        } else {
            Some(due.as_str())
        };
        let risk_opt = if risk.trim().is_empty() {
            None
        } else {
            Some(risk.as_str())
        };
        let clean = match clean_todo_fields(&quick_title(), "", due_opt, risk_opt) {
            Ok(clean) => clean,
            Err(message) => {
                composer_error.set(Some(message));
                return;
            }
        };
        let list_id = {
            let requested = quick_list();
            let exists = snapshot
                .peek()
                .as_ref()
                .is_some_and(|data| data.lists.iter().any(|list| list.id == requested));
            if exists {
                requested
            } else {
                INBOX_LIST_ID
            }
        };
        composer_error.set(None);
        let input = CreateTodoInput {
            title: clean.title,
            notes: String::new(),
            priority: quick_priority(),
            due_date: clean.due_date,
            risk_date: clean.risk_date,
            external: false,
            list_id,
        };
        submitting.set(true);
        spawn(async move {
            let result = api::create_todo(input).await;
            submitting.set(false);
            if apply_result(snapshot, toast, result) {
                quick_title.set(String::new());
                quick_priority.set(Priority::Medium);
                if !matches!(active_view(), View::Today | View::Upcoming) {
                    quick_due.set(String::new());
                    quick_risk.set(String::new());
                }
                focus_id("quick-add-input");
                auto_sync();
            }
        });
    };

    let toggle_todo = move |id: i64| {
        run_toggle_todo(
            id,
            false,
            snapshot,
            toast,
            sync_config,
            sync_running,
            sync_dirty,
            graph_undo_stack,
        );
    };

    // The graph's arrow direction is a persisted preference. Flip it through
    // the backend so it survives restarts and GitHub sync, then adopt the
    // returned snapshot as the single source of truth.
    let toggle_arrow_direction = move |_| {
        let Some(current) = snapshot() else {
            return;
        };
        let previous = current.arrow_direction;
        let next = previous.reversed();
        spawn(async move {
            match api::set_graph_arrow_direction(next.as_str()).await {
                Ok(data) => {
                    snapshot.set(Some(data));
                    let action = UndoAction::ArrowDirection(previous);
                    record_graph_undo(graph_undo_stack, action.clone());
                    push_toast(
                        toast,
                        tr("已反转箭头方向", "Arrow direction reversed").to_string(),
                        ToastTone::Info,
                        Some(action),
                    );
                    auto_sync();
                }
                Err(message) => toast_now(toast, message, ToastTone::Error),
            }
        });
    };

    // Dragging a connection on the graph either adds a dependency, retargets
    // one end of an existing edge, or — when dropped on empty canvas — removes
    // it. Each successful change offers an undo action; the inverse is just
    // another validated relink applied through update_todo.
    let relink_dependency = move |change: DependencyChange| {
        apply_dependency_change(
            snapshot,
            toast,
            sync_config,
            sync_running,
            sync_dirty,
            change,
            true,
            None,
            Some(graph_undo_stack),
        );
    };

    let delete_todo = move |id: i64| {
        // Capture the task and every edge that the delete will cascade away so
        // the undo toast can restore the full picture.
        let undo_input = {
            let current = snapshot.peek();
            current.as_ref().and_then(|data| {
                let todo = data.todos.iter().find(|todo| todo.id == id)?.clone();
                let depends_on_ids = data
                    .dependencies
                    .iter()
                    .filter(|edge| edge.todo_id == id)
                    .map(|edge| edge.depends_on_id)
                    .collect();
                let dependent_ids = data
                    .dependencies
                    .iter()
                    .filter(|edge| edge.depends_on_id == id)
                    .map(|edge| edge.todo_id)
                    .collect();
                Some(RestoreTodoInput {
                    todo,
                    depends_on_ids,
                    dependent_ids,
                })
            })
        };
        let title = undo_input
            .as_ref()
            .map(|input| shorten(&input.todo.title, 18))
            .unwrap_or_else(|| tr("任务", "Task").to_string());
        spawn(async move {
            match api::delete_todo(id).await {
                Ok(data) => {
                    snapshot.set(Some(data));
                    modal.set(None);
                    let deleted = tf(format!("已删除「{title}」"), format!("Deleted \"{title}\""));
                    if let Some(input) = undo_input {
                        toast_with_undo(toast, deleted, input);
                    } else {
                        toast_now(toast, deleted, ToastTone::Info);
                    }
                    auto_sync();
                }
                Err(message) => toast_now(toast, message, ToastTone::Error),
            }
        });
    };

    let mut undo_graph_last = move |_| {
        if graph_undo_busy() {
            return;
        }
        let mut items = graph_undo_stack();
        let Some(action) = items.pop() else {
            return;
        };
        graph_undo_stack.set(items);
        prepare_graph_redo(&action);
        apply_undo_action(
            action,
            snapshot,
            toast,
            sync_config,
            sync_running,
            sync_dirty,
            graph_undo_busy,
            graph_history_version,
        );
    };

    let redo_graph_last = move |_| {
        if graph_undo_busy() {
            return;
        }
        let mut items = GRAPH_REDO_STACK();
        let Some(action) = items.pop() else {
            return;
        };
        *GRAPH_REDO_STACK.write() = items;
        // Undoing the redo must land back on the state we just left.
        if let Some(undo) = capture_graph_state_action(&action) {
            push_graph_undo(graph_undo_stack, undo);
        }
        apply_redo_action(action, toast, graph_history_version);
    };

    let mut save_todo = move |input: UpdateTodoInput| {
        if modal_busy() {
            return;
        }
        let from_graph = graph_edit_pending();
        graph_edit_pending.set(false);
        let edit_before = snapshot.peek().as_ref().and_then(|data| {
            data.todos
                .iter()
                .find(|todo| todo.id == input.id)
                .map(|todo| todo_update_input(todo, &data.dependencies))
        });
        modal_busy.set(true);
        spawn(async move {
            let result = api::update_todo(input).await;
            modal_busy.set(false);
            match result {
                Ok(data) => {
                    snapshot.set(Some(data));
                    modal.set(None);
                    modal_error.set(None);
                    if let Some(before) = edit_before {
                        let action = UndoAction::EditTodo(before);
                        if from_graph {
                            record_graph_undo(graph_undo_stack, action.clone());
                        }
                        push_toast(
                            toast,
                            tr("任务已更新", "Task updated").to_string(),
                            ToastTone::Success,
                            Some(action),
                        );
                    } else {
                        toast_now(toast, tr("任务已更新", "Task updated"), ToastTone::Success);
                    }
                    auto_sync();
                }
                Err(message) => modal_error.set(Some(message)),
            }
        });
    };

    let save_flow = move |input: TaskFlowInput| {
        spawn(async move {
            match api::save_task_flow(input).await {
                Ok(data) => {
                    snapshot.set(Some(data));
                    modal_error.set(None);
                    auto_sync();
                }
                Err(message) => modal_error.set(Some(message)),
            }
        });
    };

    let delete_flow = move |flow_id: i64| {
        spawn(async move {
            match api::delete_task_flow(flow_id).await {
                Ok(data) => {
                    snapshot.set(Some(data));
                    modal_error.set(None);
                    auto_sync();
                }
                Err(message) => modal_error.set(Some(message)),
            }
        });
    };

    let save_progress = move |(todo_id, progress): (i64, i64)| {
        spawn(async move {
            match api::set_task_progress(todo_id, progress).await {
                Ok(data) => {
                    snapshot.set(Some(data));
                    auto_sync();
                }
                Err(message) => modal_error.set(Some(message)),
            }
        });
    };

    let run_flow = move |(todo_id, flow_id): (i64, Option<i64>)| {
        spawn(async move {
            match api::run_task_flow(todo_id, flow_id).await {
                Ok(data) => {
                    snapshot.set(Some(data));
                    auto_sync();
                }
                Err(message) => modal_error.set(Some(message)),
            }
        });
    };

    let mut save_ai_agent_settings = move |input: api::AiAgentSettings| {
        if ai_agent_saving() {
            return;
        }
        ai_agent_saving.set(true);
        ai_agent_error.set(None);
        spawn(async move {
            match api::ai_save_agent_settings(input).await {
                Ok(saved) => {
                    ai_agent_settings.set(saved);
                    toast_now(toast, t("mcp.agent.saved"), ToastTone::Success);
                    auto_sync();
                }
                Err(message) => {
                    ai_agent_error.set(Some(message));
                    settings_notice.set(false);
                }
            }
            ai_agent_saving.set(false);
        });
    };

    let mut install_ai_agent = move |agent_id: String| {
        if ai_agent_installing().is_some() {
            return;
        }
        ai_agent_error.set(None);
        ai_agent_installing.set(Some(agent_id.clone()));
        spawn(async move {
            match api::ai_install_agent(&agent_id).await {
                Ok(message) => {
                    if let Ok(list) = api::ai_detect_agents().await {
                        ai_agents.set(list);
                    }
                    let mut needs_auth = false;
                    if let Ok(entry) = api::ai_list_agent_models(&agent_id).await {
                        needs_auth = entry.needs_auth;
                        let mut models = agent_models.peek().clone();
                        models.insert(agent_id.clone(), entry);
                        agent_models.set(models);
                    }
                    let mut open_error = None;
                    if needs_auth {
                        if let Err(error) = api::ai_open_agent_cli(&agent_id).await {
                            open_error = Some(error);
                        }
                    }
                    if let Some(error) = open_error {
                        toast_now(toast, error, ToastTone::Error);
                    } else {
                        toast_now(toast, message, ToastTone::Success);
                    }
                }
                Err(message) => {
                    ai_agent_error.set(Some(message));
                    settings_notice.set(false);
                }
            }
            ai_agent_installing.set(None);
        });
    };

    let mut uninstall_ai_agent = move |agent_id: String| {
        if ai_agent_uninstalling().is_some() {
            return;
        }
        ai_agent_error.set(None);
        ai_agent_uninstalling.set(Some(agent_id.clone()));
        spawn(async move {
            match api::ai_uninstall_agent(&agent_id).await {
                Ok(message) => {
                    if let Ok(list) = api::ai_detect_agents().await {
                        ai_agents.set(list);
                    }
                    let mut models = agent_models.peek().clone();
                    models.remove(&agent_id);
                    agent_models.set(models);
                    toast_now(toast, message, ToastTone::Success);
                }
                Err(message) => {
                    ai_agent_error.set(Some(message));
                    settings_notice.set(false);
                }
            }
            ai_agent_uninstalling.set(None);
        });
    };

    let mut apply_settings = move |_: ()| {
        let drafts = settings_drafts();
        let mut first_invalid: Option<usize> = None;

        let task_size = match parse_page_size_input(&drafts.task_page_size) {
            Ok(size) => {
                task_page_size_error.set(None);
                Some(size)
            }
            Err(message) => {
                task_page_size_error.set(Some(message));
                first_invalid = Some(2);
                None
            }
        };
        let running_size = match parse_page_size_input(&drafts.running_page_size) {
            Ok(size) => {
                running_page_size_error.set(None);
                Some(size)
            }
            Err(message) => {
                running_page_size_error.set(Some(message));
                first_invalid = Some(first_invalid.map_or(2, |tab| tab.min(2)));
                None
            }
        };
        let stopped_size = match parse_page_size_input(&drafts.stopped_page_size) {
            Ok(size) => {
                stopped_page_size_error.set(None);
                Some(size)
            }
            Err(message) => {
                stopped_page_size_error.set(Some(message));
                first_invalid = Some(first_invalid.map_or(2, |tab| tab.min(2)));
                None
            }
        };
        let result_size = match parse_page_size_input(&drafts.result_page_size) {
            Ok(size) => {
                result_page_size_error.set(None);
                Some(size)
            }
            Err(message) => {
                result_page_size_error.set(Some(message));
                first_invalid = Some(first_invalid.map_or(2, |tab| tab.min(2)));
                None
            }
        };

        let sync_config_value = sync_config();
        let sync_input = match sync_form_input(&drafts.sync, sync_config_value.token_configured) {
            Ok(input) => {
                sync_modal_error.set(None);
                Some(input)
            }
            Err(message) => {
                sync_modal_error.set(Some(message));
                first_invalid = Some(first_invalid.map_or(3, |tab| tab.min(3)));
                None
            }
        };
        let proxy_input = match parse_proxy_settings(&drafts.proxy) {
            Ok(input) => {
                proxy_error.set(None);
                Some(input)
            }
            Err(message) => {
                proxy_error.set(Some(message));
                first_invalid = Some(first_invalid.map_or(4, |tab| tab.min(4)));
                None
            }
        };

        if let Some(tab) = first_invalid {
            settings_tab.set(tab);
            settings_notice.set(false);
            return;
        }

        if drafts.theme != theme() {
            apply_theme(drafts.theme);
        }
        if drafts.lang != current_lang() {
            i18n::apply_lang(drafts.lang);
        }
        if let Some(size) = task_size {
            if size != task_page_size() {
                save_task_page_size(size);
                task_page_size.set(size);
                task_page.set(0);
                completed_task_page.set(0);
                overdue_task_page.set(0);
            }
        }
        if let Some(size) = running_size {
            if size != running_page_size() {
                save_running_page_size(size);
                running_page_size.set(size);
            }
        }
        if let Some(size) = stopped_size {
            if size != stopped_page_size() {
                save_stopped_page_size(size);
                stopped_page_size.set(size);
            }
        }
        if let Some(size) = result_size {
            if size != result_page_size() {
                save_result_page_size(size);
                result_page_size.set(size);
            }
        }

        if let Some(input) = sync_input {
            let base = SyncDraft::from_config(&sync_config_value);
            let draft = &drafts.sync;
            let changed = !draft.token.trim().is_empty()
                || draft.enabled != base.enabled
                || draft.repository.trim() != base.repository.trim()
                || draft.branch.trim() != base.branch.trim()
                || draft.path.trim().trim_matches('/') != base.path.trim().trim_matches('/');
            if changed {
                save_sync_settings(input);
            }
        }

        if let Some(input) = proxy_input {
            if input != proxy_settings() {
                save_proxy_settings(input);
            }
        }

        let current_agent = ai_agent_settings();
        if drafts.agent != current_agent {
            let mut next_agent = drafts.agent.clone();
            if next_agent.agent.trim().is_empty() {
                if let Some(first) = ai_agents().into_iter().find(|agent| agent.available) {
                    next_agent.agent = first.id;
                }
            }
            if next_agent != current_agent {
                save_ai_agent_settings(next_agent);
            }
        }

        if let Some(location) = storage_root_location() {
            if drafts.storage_root.trim() != location.root.trim() {
                save_storage_root(drafts.storage_root.clone());
            }
        }

        settings_notice.set(true);
    };

    use_effect(move || {
        if settings_open() && settings_tab() == 5 && !api::is_mobile() {
            refresh_ai_agents(ai_agents, ai_agents_detecting);
            // Load lazily on first open; later re-detects refresh the models.
            if agent_models.peek().is_empty() {
                refresh_agent_models(agent_models, agent_models_loading);
            }
        }
    });

    let mut save_list = move |values: ListFormValues| {
        if modal_busy() {
            return;
        }
        let editing = match modal() {
            Some(ModalState::EditList(list)) => Some(list.id),
            _ => None,
        };
        modal_busy.set(true);
        let display_name = values.name.clone();
        spawn(async move {
            let result = if let Some(id) = editing {
                api::update_list(UpdateListInput {
                    id,
                    name: values.name,
                    notes: values.notes,
                    color: values.color,
                })
                .await
            } else {
                api::create_list(CreateListInput {
                    name: values.name,
                    notes: values.notes,
                    color: values.color,
                })
                .await
            };
            modal_busy.set(false);
            match result {
                Ok(data) => {
                    let new_list_id = if editing.is_none() {
                        data.lists
                            .iter()
                            .max_by_key(|list| list.id)
                            .map(|list| list.id)
                    } else {
                        None
                    };
                    snapshot.set(Some(data));
                    modal.set(None);
                    if let Some(id) = new_list_id {
                        if !pinned_projects.peek().contains(&id) {
                            let mut next = pinned_projects();
                            next.push(id);
                            pinned_projects.set(next.clone());
                            save_pinned_projects(&next);
                        }
                        active_view.set(View::List(id));
                        quick_list.set(id);
                        quick_priority.set(Priority::Medium);
                        quick_due.set(String::new());
                        quick_risk.set(String::new());
                        search.set(String::new());
                        composer_error.set(None);
                        focus_id("quick-add-input");
                    }
                    if editing.is_some() {
                        toast_now(
                            toast,
                            tr("项目已更新", "Project updated"),
                            ToastTone::Success,
                        );
                    } else {
                        toast_now(
                            toast,
                            tf(
                                format!("已创建项目「{display_name}」"),
                                format!("Created project \"{display_name}\""),
                            ),
                            ToastTone::Success,
                        );
                    }
                    auto_sync();
                }
                Err(message) => toast_now(toast, message, ToastTone::Error),
            }
        });
    };

    let mut confirm_delete_list = move |list: TodoList| {
        if modal_busy() {
            return;
        }
        modal_busy.set(true);
        let list_id = list.id;
        let list_name = list.name.clone();
        spawn(async move {
            let result = api::delete_list(list_id).await;
            modal_busy.set(false);
            match result {
                Ok(data) => {
                    snapshot.set(Some(data));
                    modal.set(None);
                    if active_view() == View::List(list_id) {
                        active_view.set(View::All);
                        search.set(String::new());
                        quick_due.set(String::new());
                        quick_risk.set(String::new());
                        composer_error.set(None);
                    }
                    if quick_list() == list_id {
                        quick_list.set(INBOX_LIST_ID);
                    }
                    if graph_project() == list_id {
                        graph_project.set(INBOX_LIST_ID);
                    }
                    if pinned_projects.peek().contains(&list_id) {
                        let mut next = pinned_projects();
                        next.retain(|id| *id != list_id);
                        pinned_projects.set(next.clone());
                        save_pinned_projects(&next);
                    }
                    toast_now(
                        toast,
                        tf(
                            format!("已删除项目「{list_name}」，其中的任务已移入默认项目"),
                            format!("Deleted project \"{list_name}\"; its tasks moved to the default project"),
                        ),
                        ToastTone::Info,
                    );
                    auto_sync();
                }
                Err(message) => toast_now(toast, message, ToastTone::Error),
            }
        });
    };

    let mut reorder_lists = move |ids: Vec<i64>| {
        if modal_busy() {
            return;
        }
        modal_busy.set(true);
        spawn(async move {
            let result = api::reorder_lists(ids).await;
            modal_busy.set(false);
            match result {
                Ok(data) => {
                    snapshot.set(Some(data));
                    auto_sync();
                }
                Err(message) => toast_now(toast, message, ToastTone::Error),
            }
        });
    };

    let confirm_complete_list = move |list: TodoList| {
        if modal_busy() {
            return;
        }
        modal_busy.set(true);
        let list_id = list.id;
        let list_name = list.name.clone();
        spawn(async move {
            let result = api::complete_list(list_id).await;
            modal_busy.set(false);
            match result {
                Ok(data) => {
                    snapshot.set(Some(data));
                    modal.set(None);
                    toast_now(
                        toast,
                        tf(
                            format!("已把项目「{list_name}」中的任务全部标记为完成"),
                            format!("All tasks in \"{list_name}\" were marked as done"),
                        ),
                        ToastTone::Success,
                    );
                    auto_sync();
                }
                Err(message) => toast_now(toast, message, ToastTone::Error),
            }
        });
    };

    let mut confirm_clear = move |_| {
        if modal_busy() {
            return;
        }
        let count = match modal() {
            Some(ModalState::ClearCompleted(count)) => count,
            _ => 0,
        };
        modal_busy.set(true);
        spawn(async move {
            let result = api::clear_completed().await;
            modal_busy.set(false);
            if apply_result(snapshot, toast, result) {
                modal.set(None);
                if count > 0 {
                    toast_now(
                        toast,
                        tf(
                            format!("已清除 {count} 项已完成任务"),
                            format!(
                                "Cleared {count} completed task{}",
                                if count == 1 { "" } else { "s" }
                            ),
                        ),
                        ToastTone::Info,
                    );
                }
                auto_sync();
            }
        });
    };

    let mut android_apply_theme = move |next: Theme| {
        apply_theme(next);
        toast_now(
            toast,
            tf(
                format!("已切换为「{}」", next.label()),
                format!("Switched to \"{}\"", next.label()),
            ),
            ToastTone::Info,
        );
    };

    let android_create_todo = move |input: CreateTodoInput| {
        spawn(async move {
            let result = api::create_todo(input).await;
            if apply_result(snapshot, toast, result) {
                toast_now(toast, tr("已添加任务", "Task added"), ToastTone::Success);
                auto_sync();
            }
        });
    };

    // ---------------------------------------------------------- derived view

    let today = date::today_iso();
    let today_text = date::today_label();
    let mobile = api::is_mobile();
    let active = active_view();
    let search_value = search();
    let snapshot_value = snapshot();
    let load_error_value = load_error();
    let modal_value = modal();
    let toast_value = toast();
    let settings_open_value = settings_open();
    let raw_settings_tab = settings_tab();
    let settings_tab_value = if api::is_mobile() {
        if raw_settings_tab == 8 {
            8
        } else {
            raw_settings_tab.min(4)
        }
    } else {
        raw_settings_tab.min(8)
    };
    let settings_tabs: Vec<(usize, &'static str, String)> = {
        let mut tabs = vec![
            (0usize, "palette", t("settings.tab.appearance").to_string()),
            (1, "language", t("settings.tab.language").to_string()),
            (2, "list", t("settings.tab.tasks").to_string()),
            (3, "cloud", t("settings.tab.sync").to_string()),
            (4, "globe", t("settings.tab.proxy").to_string()),
        ];
        if !api::is_mobile() {
            tabs.push((5, "settings", t("settings.tab.mcp").to_string()));
            tabs.push((6, "folder", t("settings.tab.storage").to_string()));
            tabs.push((7, "download", t("settings.tab.update").to_string()));
        }
        tabs.push((8, "heart", t("settings.tab.about").to_string()));
        tabs
    };

    let lists = snapshot_value
        .as_ref()
        .map(|data| data.lists.clone())
        .unwrap_or_default();
    let todos = snapshot_value
        .as_ref()
        .map(|data| data.todos.clone())
        .unwrap_or_default();
    let dependencies = snapshot_value
        .as_ref()
        .map(|data| data.dependencies.clone())
        .unwrap_or_default();
    let ai_runs: Vec<_> = snapshot_value
        .as_ref()
        .map(|data| {
            data.ai_runs
                .iter()
                .filter(|run| !run.dismissed)
                .cloned()
                .collect()
        })
        .unwrap_or_default();
    let show_running_ai = running_ai_open();
    let running_ai_runs: Vec<_> = ai_runs
        .iter()
        .filter(|run| run.status == AiRunStatus::Running)
        .cloned()
        .collect();
    let running_ai_count = running_ai_runs.len();
    let stopped_ids = stopped_ai_run_ids();
    let recently_stopped: Vec<_> = ai_runs
        .iter()
        .filter(|run| {
            run.status == AiRunStatus::Cancelled
                && (stopped_ids.contains(&run.id) || !run.error.trim().is_empty())
        })
        .cloned()
        .collect();
    let mut recent_finished: Vec<_> = ai_runs
        .iter()
        .filter(|run| {
            matches!(
                run.status,
                AiRunStatus::Succeeded | AiRunStatus::Failed
            )
        })
        .cloned()
        .collect();
    recent_finished.sort_by_key(|run| std::cmp::Reverse(run.finished_at.unwrap_or(run.created_at)));
    let flows = snapshot_value
        .as_ref()
        .map(|data| data.flows.clone())
        .unwrap_or_default();
    let arrow_direction = snapshot_value
        .as_ref()
        .map(|data| data.arrow_direction)
        .unwrap_or_default();

    let normalized_view = match &active {
        View::List(id) if !lists.iter().any(|list| list.id == *id) => View::All,
        other => other.clone(),
    };
    let graph_project_value = if lists.iter().any(|list| list.id == graph_project()) {
        graph_project()
    } else if lists.iter().any(|list| list.id == INBOX_LIST_ID) {
        INBOX_LIST_ID
    } else {
        lists.first().map(|list| list.id).unwrap_or(INBOX_LIST_ID)
    };
    let in_graph = normalized_view == View::Graph;
    let sidebar_preference = sidebar_is_collapsed();
    let sidebar_temporarily_open = in_graph && graph_projects_open();
    let project_trigger_icon = if sidebar_temporarily_open {
        "chevron-right"
    } else {
        "chevron-left"
    };
    let graph_task_view = View::List(graph_project_value);
    let task_view = if in_graph {
        &graph_task_view
    } else {
        &normalized_view
    };
    let counts = view_counts(&todos, &today);
    let all_visible = filter_todos(&todos, &View::Graph, &search_value, &today);
    let visible: Vec<Todo> = match &normalized_view {
        View::All => all_visible,
        View::Today => all_visible
            .into_iter()
            .filter(|todo| {
                view_anchor_date(todo)
                    .is_some_and(|anchor| date_part(anchor) <= date_part(&today))
            })
            .collect(),
        View::Upcoming => all_visible
            .into_iter()
            .filter(|todo| {
                view_anchor_date(todo)
                    .is_some_and(|anchor| date_part(anchor) > date_part(&today))
            })
            .collect(),
        _ => filter_todos(&todos, task_view, &search_value, &today),
    };
    let search_active = !search_value.trim().is_empty();
    let use_task_tabs = !in_graph
        && matches!(
            normalized_view,
            View::All | View::List(_) | View::Today | View::Upcoming
        );
    let use_overdue_tab = use_task_tabs && !matches!(normalized_view, View::Upcoming);
    let active_task_tab = if use_task_tabs {
        let tab = task_list_tab();
        if tab == TaskListTab::Overdue && !use_overdue_tab {
            TaskListTab::Open
        } else {
            tab
        }
    } else {
        TaskListTab::Open
    };
    let tab_open_tasks: Vec<Todo> = if use_task_tabs {
        visible
            .iter()
            .filter(|todo| !todo.completed)
            .filter(|todo| {
                !use_overdue_tab
                    || !view_anchor_date(todo)
                        .is_some_and(|anchor| date_part(anchor) < date_part(&today))
            })
            .cloned()
            .collect()
    } else {
        Vec::new()
    };
    let tab_overdue_tasks: Vec<Todo> = if use_overdue_tab {
        visible
            .iter()
            .filter(|todo| {
                !todo.completed
                    && view_anchor_date(todo)
                        .is_some_and(|anchor| date_part(anchor) < date_part(&today))
            })
            .cloned()
            .collect()
    } else {
        Vec::new()
    };
    let tab_done_tasks: Vec<Todo> = if use_task_tabs {
        visible
            .iter()
            .filter(|todo| todo.completed)
            .cloned()
            .collect()
    } else {
        Vec::new()
    };
    let tab_open_total = tab_open_tasks.len();
    let tab_overdue_total = tab_overdue_tasks.len();
    let tab_done_total = tab_done_tasks.len();
    let group_scope = match &normalized_view {
        View::All => "all".to_string(),
        View::Today => "today".to_string(),
        View::Upcoming => "upcoming".to_string(),
        View::Completed => "completed".to_string(),
        View::Graph => "graph".to_string(),
        View::List(id) => format!("list-{id}"),
    };
    let collapse_scope = if search_active {
        format!("{group_scope}:search:{}", search_value.trim())
    } else {
        group_scope
    };
    let all_groups = if in_graph || use_task_tabs {
        Vec::new()
    } else {
        build_groups(&normalized_view, &visible, &today, search_active)
    };
    let page_size_value = task_page_size();
    let tab_tasks_for = |tab: TaskListTab| match tab {
        TaskListTab::Open => &tab_open_tasks,
        TaskListTab::Overdue => &tab_overdue_tasks,
        TaskListTab::Completed => &tab_done_tasks,
    };
    let (total_tasks, total_task_pages, current_task_page) = if use_task_tabs {
        let active_tasks = tab_tasks_for(active_task_tab);
        let total = active_tasks.len();
        let pages = if total == 0 {
            1
        } else {
            total.div_ceil(page_size_value.max(1))
        };
        let raw_page = match active_task_tab {
            TaskListTab::Open => task_page(),
            TaskListTab::Overdue => overdue_task_page(),
            TaskListTab::Completed => completed_task_page(),
        };
        let current = if search_active {
            0
        } else {
            raw_page.min(pages - 1)
        };
        (total, pages, current)
    } else {
        let total: usize = all_groups.iter().map(|group| group.todos.len()).sum();
        let pages = if total == 0 {
            1
        } else {
            total.div_ceil(page_size_value.max(1))
        };
        let current = if search_active {
            0
        } else {
            task_page().min(pages - 1)
        };
        (total, pages, current)
    };
    let groups: Vec<TaskGroup> = if use_task_tabs {
        let active_tasks = tab_tasks_for(active_task_tab);
        let paged_tasks: Vec<Todo> = if search_active || total_task_pages <= 1 {
            active_tasks.clone()
        } else {
            let page_start = current_task_page * page_size_value;
            let page_end = (page_start + page_size_value).min(active_tasks.len());
            active_tasks[page_start..page_end].to_vec()
        };
        if paged_tasks.is_empty() {
            Vec::new()
        } else {
            vec![TaskGroup {
                key: match active_task_tab {
                    TaskListTab::Open => "open",
                    TaskListTab::Overdue => "overdue",
                    TaskListTab::Completed => "done",
                }
                .to_string(),
                label: match active_task_tab {
                    TaskListTab::Open => tr("待完成", "Open"),
                    TaskListTab::Overdue => tr("已逾期", "Overdue"),
                    TaskListTab::Completed => tr("已完成", "Completed"),
                }
                .to_string(),
                tone: match active_task_tab {
                    TaskListTab::Open => "default",
                    TaskListTab::Overdue => "overdue",
                    TaskListTab::Completed => "done",
                },
                todos: paged_tasks,
                show_clear: false,
            }]
        }
    } else if search_active || total_task_pages <= 1 {
        all_groups
    } else {
        let page_start = current_task_page * page_size_value;
        let page_end = (page_start + page_size_value).min(total_tasks);
        let mut skip = page_start;
        let mut take = page_end - page_start;
        let mut paged = Vec::new();
        for mut group in all_groups {
            if take == 0 {
                break;
            }
            if skip >= group.todos.len() {
                skip -= group.todos.len();
                continue;
            }
            let start = skip;
            skip = 0;
            let slice_len = take.min(group.todos.len() - start);
            group.todos = group.todos[start..start + slice_len].to_vec();
            take -= slice_len;
            if !group.todos.is_empty() {
                paged.push(group);
            }
        }
        paged
    };
    let task_page_info = t_args("task.page_info", &[total_tasks.to_string()]);
    let show_task_pagination = !in_graph && !search_active && total_task_pages > 1;
    let show_clear_completed = use_task_tabs
        && active_task_tab == TaskListTab::Completed
        && matches!(normalized_view, View::All)
        && !search_active
        && counts.completed > 0;
    let empty_tab_title = match active_task_tab {
        TaskListTab::Completed => {
            if search_active {
                t("task.tab.empty.completed_search")
            } else {
                t("task.tab.empty.completed")
            }
        }
        TaskListTab::Overdue => {
            if search_active {
                t("task.tab.empty.overdue_search")
            } else {
                t("task.tab.empty.overdue")
            }
        }
        TaskListTab::Open => {
            if search_active {
                t("task.tab.empty.open_search")
            } else {
                t("task.tab.empty.open")
            }
        }
    };
    let (eyebrow, page_title, page_subtitle) = view_header(
        &normalized_view,
        &lists,
        &todos,
        &dependencies,
        &counts,
        &today,
        graph_project_value,
    );
    let show_composer = !matches!(normalized_view, View::Completed | View::Graph);
    let edit_modal_open = matches!(
        &modal_value,
        Some(ModalState::EditTodo { .. } | ModalState::CreateTodo { .. })
    );
    let hide_toast = edit_modal_open || settings_open_value;
    let show_list_in_rows = !matches!(normalized_view, View::List(_));
    let placeholder = match &normalized_view {
        View::Today => tr("为今天添加一件小事…", "Add something for today…"),
        View::Upcoming => tr("安排一件未来的事…", "Plan something ahead…"),
        _ => tr("添加一件新任务…", "Add a new task…"),
    };
    let empty_list_name = match &normalized_view {
        View::List(id) => lists
            .iter()
            .find(|list| list.id == *id)
            .map(|list| list.name.clone()),
        _ => None,
    };
    let active_project = match &normalized_view {
        View::List(id) => lists.iter().find(|list| list.id == *id).cloned(),
        _ => None,
    };
    let notes_project = match &normalized_view {
        View::List(id) => lists.iter().find(|list| list.id == *id).cloned(),
        View::Graph => lists.iter().find(|list| list.id == graph_project_value).cloned(),
        _ => None,
    };
    rsx! {
        document::Stylesheet { href: MAIN_CSS }
        document::Stylesheet { href: FLOW_CSS }
        if mobile {
            document::Stylesheet { href: ANDROID_CSS }
        }

        if let Some(message) = load_error_value {
            div { class: "startup-screen",
                div { class: "startup-card",
                    div { class: "startup-mark error", Icon { name: "alert", size: 30 } }
                    div { class: "modal-eyebrow", "SOMETHING WENT WRONG" }
                    h1 { class: "startup-title", {tr("无法打开 Super Todo", "Could not open Super Todo")} }
                    p { class: "startup-message", "{message}" }
                    button { class: "btn-primary", onclick: retry_load,
                        Icon { name: "restore", size: 15 }
                        {tr("重试", "Retry")}
                    }
                }
            }
        } else if snapshot_value.is_none() {
            div { class: "startup-screen",
                div { class: "startup-card",
                    div { class: "startup-mark",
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
                    div { class: "startup-title", "Super Todo" }
                    div { class: "startup-sub", {tr("正在整理你的任务…", "Getting your tasks ready…")} }
                    div { class: "startup-dots", aria_hidden: "true",
                        span {} span {} span {}
                    }
                }
            }
        } else {
            div { class: if mobile { "app-shell android-app" } else { "app-shell" },
                if mobile {
                    AndroidShell {
                        lists: lists.clone(),
                        todos: todos.clone(),
                        dependencies: dependencies.clone(),
                        ai_runs: ai_runs.clone(),
                        today: today.clone(),
                        today_label: today_text.clone(),
                        theme: theme(),
                        sync_config: sync_config(),
                        pinned_projects: pinned_projects(),
                        search: search_value.clone(),
                        on_search: move |value| search.set(value),
                        on_toggle: move |id| toggle_todo(id),
                        on_delete: move |id| delete_todo(id),
                        on_edit: move |todo| open_modal(ModalState::EditTodo { todo, ai_tab: false }),
                        on_create: move |input| android_create_todo(input),
                        on_new_project: move |_| open_modal(ModalState::CreateList),
                        on_edit_project: move |list| open_modal(ModalState::EditList(list)),
                        on_delete_project: move |list| open_modal(ModalState::DeleteList(list)),
                        on_clear_completed: move |count| open_modal(ModalState::ClearCompleted(count)),
                        on_theme: move |next| android_apply_theme(next),
                        on_open_settings: move |_| open_settings.call(0),
                        on_sync_now: move |_| {
                            if sync_config.peek().enabled {
                                run_sync_worker(
                                    true,
                                    sync_config,
                                    sync_running,
                                    sync_dirty,
                                    toast,
                                    snapshot,
                                    Some(modal),
                                );
                            } else {
                                sync_modal_error.set(None);
                                open_settings.call(3);
                            }
                        },
                        on_manage_projects: move |_| projects_dialog_open.set(true),
                    }
                } else {
                Sidebar {
                    lists: lists.clone(),
                    todos: todos.clone(),
                    graph_project: graph_project_value,
                    active_view: normalized_view.clone(),
                    today_iso: today.clone(),
                    today_label: today_text.clone(),
                    sync_config: sync_config(),
                    sync_running: sync_running(),
                    update_available: update_info().is_some(),
                    is_collapsed: sidebar_preference && !sidebar_temporarily_open,
                    pinned_ids: pinned_projects(),
                    running_ai_open: show_running_ai,
                    running_ai_count,
                    on_open_running_ai: select_running_ai,
                    on_open_projects: move |_| projects_dialog_open.set(true),
                    on_toggle: move |_| {
                        if sidebar_temporarily_open {
                            graph_projects_open.set(false);
                            focus_id("graph-project-trigger");
                        } else {
                            let collapsed = !sidebar_is_collapsed();
                            sidebar_is_collapsed.set(collapsed);
                            save_sidebar_collapsed(collapsed);
                        }
                    },
                    on_select: move |view| select_view(view),
                    on_select_graph_project: move |id| select_graph_project(id),
                    on_edit_list: move |list| open_modal(ModalState::EditList(list)),
                    on_delete_list: move |list| open_modal(ModalState::DeleteList(list)),
                    on_reorder_lists: move |ids| reorder_lists(ids),
                    on_open_sync: move |_| {
                        sync_modal_error.set(None);
                        open_settings.call(3);
                    },
                    on_sync_now: move |_| {
                        if sync_config.peek().enabled {
                            run_sync_worker(
                                true,
                                sync_config,
                                sync_running,
                                sync_dirty,
                                toast,
                                snapshot,
                                Some(modal),
                            );
                        } else {
                            sync_modal_error.set(None);
                            open_settings.call(3);
                        }
                    },
                    on_open_settings: move |_| open_settings.call(0),
                }

                if show_running_ai {
                    main { class: "main",
                        div { class: "main-scroll",
                            div { class: "main-inner ai-runs-inner",
                                RunningAiView {
                                    runs: running_ai_runs.clone(),
                                    todos: todos.clone(),
                                    stopped: recently_stopped.clone(),
                                    finished: recent_finished.clone(),
                                    stopping_ids: stopping_ai_runs(),
                                    rerunning_ids: rerunning_ai_runs(),
                                    now_ms: running_now_ms(),
                                    on_stop: stop_running_ai,
                                    on_open_task: open_ai_task,
                                    on_view_result: move |detail| {
                                        open_modal(ModalState::ViewAiResult(detail))
                                    },
                                    on_rerun_result: rerun_ai_run,
                                    on_delete_result: delete_ai_result,
                                    on_clear_results: clear_ai_results,
                                    on_clear_stopped: clear_ai_stopped,
                                    running_page_size: running_page_size(),
                                    stopped_page_size: stopped_page_size(),
                                    result_page_size: result_page_size(),
                                }
                            }
                        }
                    }
                } else {
                main { class: "main",
                    div {
                        class: if in_graph { "main-scroll graph-scroll-mode" } else { "main-scroll" },
                        div {
                            class: if in_graph { "main-inner graph-mode" } else { "main-inner" },
                            header { class: "topbar topbar-page",
                                div { class: "topbar-copy",
                                    if in_graph {
                                        h1 { class: "page-title", title: "{page_title}",
                                            if sidebar_preference {
                                                button {
                                                    id: "graph-project-trigger",
                                                    class: "graph-project-trigger",
                                                    r#type: "button",
                                                    aria_controls: "sidebar-projects",
                                                    aria_expanded: if sidebar_temporarily_open { "true" } else { "false" },
                                                    aria_label: tf(
                                                        format!("{page_title}，在侧栏切换项目"),
                                                        format!("{page_title}, switch projects in the sidebar"),
                                                    ),
                                                    onclick: move |_| {
                                                        let open = !graph_projects_open();
                                                        graph_projects_open.set(open);
                                                        focus_id(if open { "sidebar-projects" } else { "graph-project-trigger" });
                                                    },
                                                    span { class: "graph-title-text", "{page_title}" }
                                                    Icon { name: project_trigger_icon, size: 17 }
                                                }
                                            }
                                            span { class: "graph-title-text graph-title-label", "{page_title}" }
                                        }
                                    } else {
                                        div { class: "eyebrow", "{eyebrow}" }
                                        h1 { class: "page-title", "{page_title}" }
                                    }
                                }
                                div { class: "topbar-actions",
                                    if let Some(list) = active_project.clone() {
                                        button {
                                            r#type: "button",
                                            class: "btn-secondary btn-small project-complete-btn",
                                            title: tr("完成项目", "Finish project"),
                                            onclick: move |_| open_modal(ModalState::CompleteList(list.clone())),
                                            Icon { name: "check", size: 14 }
                                            {tr("完成项目", "Finish project")}
                                        }
                                    }
                                    div { class: if search_active { "search-box has-value" } else { "search-box" },
                                        Icon { name: "search", size: 17 }
                                        input {
                                            id: "search-input",
                                            class: "search-input",
                                            r#type: "text",
                                            placeholder: tr("搜索任务…", "Search tasks…"),
                                            autocomplete: "off",
                                            value: "{search_value}",
                                            oninput: move |event| {
                                                task_page.set(0);
                                                completed_task_page.set(0);
                                                overdue_task_page.set(0);
                                                search.set(event.value());
                                            },
                                        }
                                        if search_active {
                                            button {
                                                class: "search-clear",
                                                title: tr("清空搜索", "Clear search"),
                                                aria_label: tr("清空搜索", "Clear search"),
                                                onclick: move |_| {
                                                    search.set(String::new());
                                                    focus_id("search-input");
                                                },
                                                Icon { name: "close", size: 14 }
                                            }
                                        } else {
                                            kbd { class: "search-kbd", "/" }
                                        }
                                    }
                                }
                                if let Some(list) = notes_project.as_ref() {
                                    if !richtext::plain_text(&list.notes).trim().is_empty() {
                                        ProjectNotesPanel {
                                            key: "{list.id}",
                                            list: list.clone(),
                                            on_open: move |list| open_modal(ModalState::ProjectNotes(list)),
                                        }
                                    }
                                }
                                p { class: "page-subtitle", "{page_subtitle}" }
                            }

                            if show_composer {
                                div { class: "composer-dock",
                                    Composer {
                                        lists: lists.clone(),
                                        placeholder: placeholder.to_string(),
                                        title: quick_title,
                                        list_id: quick_list,
                                        priority: quick_priority,
                                        due_date: quick_due,
                                        risk_date: quick_risk,
                                        today: today.clone(),
                                        submitting: submitting(),
                                        error: composer_error(),
                                        on_submit: move |_| submit_quick(()),
                                    }
                                }
                            }

                            if search_active && !visible.is_empty() {
                                div { class: "result-note",
                                    Icon { name: "search", size: 13 }
                                    {tf(
                                        format!("搜索「{search_value}」找到 {} 项任务", visible.len()),
                                        format!(
                                            "{} task{} found for \"{search_value}\"",
                                            visible.len(),
                                            if visible.len() == 1 { "" } else { "s" }
                                        ),
                                    )}
                                }
                            }

                            if in_graph {
                                if search_active && visible.is_empty() {
                                    EmptyState {
                                        view: normalized_view.clone(),
                                        query: search_value.clone(),
                                        list_name: None,
                                        on_clear_search: move |_| {
                                            search.set(String::new());
                                            focus_id("search-input");
                                        },
                                        on_add: move |_| focus_id("quick-add-input"),
                                    }
                                } else {
                                    GraphView {
                                        key: "graph-{graph_project_value}",
                                        todos: visible.clone(),
                                        all_todos: todos.clone(),
                                        lists: lists.clone(),
                                        dependencies: dependencies.clone(),
                                                        ai_runs: ai_runs.clone(),
                                        flows: flows.clone(),
                                        project_id: graph_project_value,
                                        today: today.clone(),
                                        focus_todo: graph_selected_todo,
                                        arrow_direction,
                                        history_version: graph_history_version,
                                        graph_state_version: graph_state_version,
                                        can_undo: !graph_undo_stack().is_empty() && !graph_undo_busy(),
                                        can_redo: !GRAPH_REDO_STACK().is_empty() && !graph_undo_busy(),
                                        on_history: move |change: GraphHistoryChange| {
                                            let action = UndoAction::GraphState {
                                                project_id: change.project_id,
                                                positions: change.before_positions,
                                                layout_mode: change.before_layout_mode,
                                            };
                                            record_graph_undo(graph_undo_stack, action.clone());
                                            push_toast(
                                                toast,
                                                change.message,
                                                ToastTone::Success,
                                                Some(action),
                                            );
                                        },
                                        on_undo: move |_| undo_graph_last(()),
                                        on_redo: move |_| redo_graph_last(()),
                                        on_toggle_arrow: move |_| toggle_arrow_direction(()),
                                        on_edit: move |todo| {
                                            open_modal(ModalState::EditTodo { todo, ai_tab: false });
                                            graph_edit_pending.set(true);
                                        },
                                        on_toggle: move |id| {
                                            run_toggle_todo(
                                                id,
                                                true,
                                                snapshot,
                                                toast,
                                                sync_config,
                                                sync_running,
                                                sync_dirty,
                                                graph_undo_stack,
                                            );
                                        },
                                        on_open_all: move |_| select_view(View::List(graph_project_value)),
                                        on_open_project: move |id| select_graph_project(id),
                                        on_relink: move |change| relink_dependency(change),
                                        on_export_image: move |result: Result<Option<String>, String>| match result {
                                            Ok(Some(path)) => toast_now(
                                                toast,
                                                tf(format!("已导出图片：{path}"), format!("Image exported: {path}")),
                                                ToastTone::Success,
                                            ),
                                            Ok(None) => {}
                                            Err(message) => toast_now(
                                                toast,
                                                tf(format!("导出图片失败：{message}"), format!("Image export failed: {message}")),
                                                ToastTone::Error,
                                            ),
                                        },
                                        on_create_task: move |point: (f32, f32)| {
                                            graph_create_position.set(Some((
                                                graph_project_value,
                                                point.0,
                                                point.1,
                                            )));
                                            open_modal(ModalState::CreateTodo {
                                                list_id: graph_project_value,
                                            });
                                        },
                                        on_delete_task: move |id| delete_todo(id),
                                        on_view_notes: move |todo: Todo| {
                                            graph_selected_todo.set(Some(todo.id));
                                            open_modal(ModalState::TaskOverview(todo));
                                        },
                                    }
                                }
                            } else if groups.is_empty() && (!use_task_tabs || visible.is_empty()) {
                                EmptyState {
                                    view: normalized_view.clone(),
                                    query: search_value.clone(),
                                    list_name: empty_list_name,
                                    on_clear_search: move |_| {
                                        search.set(String::new());
                                        focus_id("search-input");
                                    },
                                    on_add: move |_| focus_id("quick-add-input"),
                                }
                            } else {
                                if use_task_tabs {
                                    div { class: "ai-runs-toolbar task-runs-toolbar",
                                        div {
                                            class: "ai-runs-tabs",
                                            role: "tablist",
                                            aria_label: t("task.tab.aria"),
                                            button {
                                                id: "task-tab-open",
                                                r#type: "button",
                                                class: if active_task_tab == TaskListTab::Open { "ai-runs-tab active" } else { "ai-runs-tab" },
                                                role: "tab",
                                                aria_selected: if active_task_tab == TaskListTab::Open { "true" } else { "false" },
                                                aria_controls: "task-list-panel",
                                                onclick: move |_| task_list_tab.set(TaskListTab::Open),
                                                span { {tr("待完成", "Open")} }
                                                span { class: "ai-runs-tab-count", "{tab_open_total}" }
                                            }
                                            if use_overdue_tab {
                                                button {
                                                    id: "task-tab-overdue",
                                                    r#type: "button",
                                                    class: if active_task_tab == TaskListTab::Overdue { "ai-runs-tab active" } else { "ai-runs-tab" },
                                                    role: "tab",
                                                    aria_selected: if active_task_tab == TaskListTab::Overdue { "true" } else { "false" },
                                                    aria_controls: "task-list-panel",
                                                    onclick: move |_| task_list_tab.set(TaskListTab::Overdue),
                                                    span { {tr("已逾期", "Overdue")} }
                                                    span { class: "ai-runs-tab-count", "{tab_overdue_total}" }
                                                }
                                            }
                                            button {
                                                id: "task-tab-completed",
                                                r#type: "button",
                                                class: if active_task_tab == TaskListTab::Completed { "ai-runs-tab active" } else { "ai-runs-tab" },
                                                role: "tab",
                                                aria_selected: if active_task_tab == TaskListTab::Completed { "true" } else { "false" },
                                                aria_controls: "task-list-panel",
                                                onclick: move |_| task_list_tab.set(TaskListTab::Completed),
                                                span { {tr("已完成", "Completed")} }
                                                span { class: "ai-runs-tab-count", "{tab_done_total}" }
                                            }
                                        }
                                        if show_clear_completed {
                                            div { class: "ai-runs-toolbar-actions",
                                                button {
                                                    r#type: "button",
                                                    class: "ai-run-clear-btn",
                                                    title: tr("清除已完成", "Clear completed"),
                                                    aria_label: tr("清除已完成", "Clear completed"),
                                                    onclick: move |_| open_modal(ModalState::ClearCompleted(counts.completed)),
                                                    Icon { name: "trash", size: 11 }
                                                    {tr("清除已完成", "Clear completed")}
                                                }
                                            }
                                        }
                                    }
                                }
                                section {
                                    id: "task-list-panel",
                                    class: "ai-runs-panel task-runs-panel",
                                    role: if use_task_tabs { "tabpanel" } else { "region" },
                                    aria_labelledby: "task-list-panel",
                                    if show_task_pagination {
                                        Pagination {
                                            class_name: "ai-run-pagination ai-run-pagination-top".to_string(),
                                            current_page: current_task_page,
                                            total_pages: total_task_pages,
                                            info: task_page_info.clone(),
                                            on_change: move |next: usize| match active_task_tab {
                                                TaskListTab::Open => task_page.set(next),
                                                TaskListTab::Overdue => overdue_task_page.set(next),
                                                TaskListTab::Completed => completed_task_page.set(next),
                                            },
                                        }
                                    }
                                    if groups.is_empty() {
                                        div { class: "ai-run-empty",
                                            Icon { name: "check", size: 26 }
                                            span { class: "ai-run-empty-title", {empty_tab_title} }
                                        }
                                    } else {
                                        for group in groups {
                                            {
                                                let TaskGroup {
                                                    key: group_key,
                                                    label: group_label,
                                                    tone: group_tone,
                                                    todos: group_todos,
                                                    show_clear: group_show_clear,
                                                } = group;
                                                let collapse_key = format!("{collapse_scope}:{group_key}");
                                                let is_collapsed = if use_task_tabs {
                                                    false
                                                } else {
                                                    collapsed_groups.read().contains(&collapse_key)
                                                };
                                                let toggle_key = collapse_key.clone();
                                                let toggle_title = if is_collapsed {
                                                    tr("展开任务", "Expand tasks")
                                                } else {
                                                    tr("折叠任务", "Collapse tasks")
                                                };
                                                rsx! {
                                                    section {
                                                        key: "{group_key}",
                                                        id: "task-group-{group_key}",
                                                        class: if is_collapsed { "task-group is-collapsed" } else { "task-group" },
                                                        if !use_task_tabs {
                                                            div { class: "group-header {group_tone}",
                                                                button {
                                                                    class: "group-toggle",
                                                                    r#type: "button",
                                                                    title: "{toggle_title}",
                                                                    aria_expanded: if is_collapsed { "false" } else { "true" },
                                                                    aria_controls: "task-group-{group_key}",
                                                                    onclick: move |_| {
                                                                        let mut set = collapsed_groups.write();
                                                                        if !set.remove(&toggle_key) {
                                                                            set.insert(toggle_key.clone());
                                                                        }
                                                                    },
                                                                    span { class: "group-chevron", aria_hidden: "true", Icon { name: "chevron-down", size: 14 } }
                                                                    span { class: "group-label", "{group_label}" }
                                                                    span { class: "group-count", "{group_todos.len()}" }
                                                                }
                                                                if group_show_clear {
                                                                    button {
                                                                        class: "group-action",
                                                                        onclick: move |_| open_modal(ModalState::ClearCompleted(counts.completed)),
                                                                        Icon { name: "trash", size: 13 }
                                                                        {tr("清除已完成", "Clear completed")}
                                                                    }
                                                                }
                                                            }
                                                        }
                                                        if !is_collapsed {
                                                            div { class: "task-list",
                                                                for todo in group_todos {
                                                                    {
                                                                        let row_list = lists
                                                                            .iter()
                                                                            .find(|item| item.id == todo.list_id)
                                                                            .cloned();
                                                                        let row_key = format!("task-{}", todo.id);
                                                                        let prerequisite_ids =
                                                                            direct_dependencies(todo.id, &dependencies);
                                                                        let blocked_names: Vec<String> = prerequisite_ids
                                                                            .iter()
                                                                            .filter_map(|dep_id| {
                                                                                let dep = todos.iter().find(|item| item.id == *dep_id)?;
                                                                                if dep.completed {
                                                                                    None
                                                                                } else {
                                                                                    Some(dep.title.clone())
                                                                                }
                                                                            })
                                                                            .collect();
                                                                        let prerequisite_count = prerequisite_ids.len();
                                                                        let dependent_count =
                                                                            direct_dependents(todo.id, &dependencies).len();
                                                                        rsx! {
                                                                            TaskRow {
                                                                                key: "{row_key}",
                                                                                todo: todo.clone(),
                                                                                list: row_list,
                                                                                today: today.clone(),
                                                                                show_list: show_list_in_rows,
                                                                                blocked_names: blocked_names,
                                                                                prerequisite_count: prerequisite_count,
                                                                                dependent_count: dependent_count,
                                                                                ai_latest: latest_run_for_task(&ai_runs, todo.id).cloned(),
                                                                                ai_configured: flows.iter().any(|record| {
                                                                                    record.todo_id == todo.id
                                                                                        && !record.ai_prompt().trim().is_empty()
                                                                                }),
                                                                                on_toggle: move |id| toggle_todo(id),
                                                                                on_edit: move |todo| open_modal(ModalState::EditTodo { todo, ai_tab: false }),
                                                                                on_view_notes: move |todo| open_modal(ModalState::ViewNotes(todo)),
                                                                                on_view_ai_result: move |detail| open_modal(ModalState::ViewAiResult(detail)),
                                                                                on_delete: move |id| delete_todo(id),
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
                                    if show_task_pagination {
                                        Pagination {
                                            class_name: "ai-run-pagination".to_string(),
                                            current_page: current_task_page,
                                            total_pages: total_task_pages,
                                            info: task_page_info.clone(),
                                            on_change: move |next: usize| match active_task_tab {
                                                TaskListTab::Open => task_page.set(next),
                                                TaskListTab::Overdue => overdue_task_page.set(next),
                                                TaskListTab::Completed => completed_task_page.set(next),
                                            },
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
                }

                }

                if let Some(current_modal) = modal_value {
                    ModalHost {
                        modal: current_modal,
                        lists: lists.clone(),
                        todos: todos.clone(),
                        dependencies: dependencies.clone(),
                        today: today.clone(),
                        busy: modal_busy(),
                        server_error: modal_error(),
                        on_close: move |_| {
                            if !modal_busy() {
                                modal.set(None);
                                modal_error.set(None);
                                graph_selected_todo.set(None);
                                graph_edit_pending.set(false);
                                graph_create_position.set(None);
                            }
                        },
                        on_edit_todo: move |todo| open_modal(ModalState::EditTodo { todo, ai_tab: false }),
                        on_open_todo: move |todo: Todo| {
                            graph_selected_todo.set(Some(todo.id));
                            open_modal(ModalState::TaskOverview(todo));
                        },
                        on_save_todo: move |input| save_todo(input),
                        on_delete_todo: move |id| delete_todo(id),
                        on_save_list: move |values| save_list(values),
                        on_confirm_delete_list: move |list| confirm_delete_list(list),
                        on_confirm_complete_list: confirm_complete_list,
                        on_confirm_clear: move |_| confirm_clear(()),
                        on_snapshot: move |data| {
                            snapshot.set(Some(data));
                            auto_sync();
                        },
                        ai_runs: ai_runs.clone(),
                        flows: flows.clone(),
                        on_save_flow: save_flow,
                        on_delete_flow: delete_flow,
                        on_run_flow: run_flow,
                        on_save_progress: save_progress,
                        ai_context: ai_agent_settings().ai_context.clone(),
                        rerunning_ai_run_id: rerunning_ai_runs().first().copied(),
                        on_rerun_ai: rerun_ai_run,
                        on_resolve_sync_conflict: resolve_sync_conflict,
                        on_created_todo: move |new_id| {
                            modal.set(None);
                            modal_error.set(None);
                            if let Some((project_id, x, y)) = graph_create_position() {
                                graph_create_position.set(None);
                                if project_id == graph_project_value {
                                    store_graph_node_at(project_id, new_id, x, y);
                                    graph_history_version.set(graph_history_version() + 1);
                                    // Keep the snapshot returned by create_todo in
                                    // sync with the position we just stored. That
                                    // snapshot was read before this write, so its
                                    // graph state may still hold a different
                                    // viewport/positions; letting it hydrate later
                                    // would drop the new node's click coordinate.
                                    if let Some(data) = snapshot.write().as_mut() {
                                        data.graph_state = current_graph_state_json();
                                    }
                                }
                            }
                        },
                    }
                }

                if let Some(request) = project_picker() {
                    {
                        let ProjectPicker {
                            trigger_id,
                            title,
                            selected,
                            all_label,
                            on_pick,
                        } = request;
                        rsx! {
                            ProjectListDialog {
                                mode: ProjectDialogMode::Select,
                                title,
                                lists: lists.clone(),
                                todos: todos.clone(),
                                selected,
                                pinned: Vec::new(),
                                all_label,
                                on_pick: move |value| on_pick.call(value),
                                on_toggle_pin: move |_| {},
                                on_new_project: move |_| {},
                                on_close: move |_| {
                                    project_picker.set(None);
                                    if !trigger_id.is_empty() {
                                        focus_selector(&format!("#{trigger_id}"));
                                    }
                                },
                            }
                        }
                    }
                }

                if projects_dialog_open() {
                    ProjectListDialog {
                        mode: ProjectDialogMode::Pin,
                        title: tr("项目列表", "Project list").to_string(),
                        lists: lists.clone(),
                        todos: todos.clone(),
                        selected: None,
                        pinned: pinned_projects(),
                        all_label: None,
                        on_pick: move |_| {},
                        on_toggle_pin: move |id| {
                            let mut next = pinned_projects();
                            if let Some(index) = next.iter().position(|item| *item == id) {
                                next.remove(index);
                            } else {
                                next.push(id);
                            }
                            pinned_projects.set(next.clone());
                            save_pinned_projects(&next);
                        },
                        on_new_project: move |_| {
                            projects_dialog_open.set(false);
                            open_modal(ModalState::CreateList);
                        },
                        on_close: move |_| projects_dialog_open.set(false),
                    }
                }

                if settings_open_value {
                    div { class: "modal-overlay settings-overlay", role: "presentation",
                        div { class: "modal-backdrop", onclick: move |_| settings_open.set(false) }
                        div { class: "modal-card settings-card", role: "dialog", aria_modal: "true", aria_label: t("settings.title"),
                            div { class: "settings-head",
                                div { class: "settings-head-copy",
                                    div { class: "modal-eyebrow", "SETTINGS" }
                                    h2 { class: "modal-title", {t("settings.title")} }
                                }
                                button {
                                    class: "icon-btn modal-close",
                                    title: t("settings.close"),
                                    aria_label: t("settings.close"),
                                    onclick: move |_| settings_open.set(false),
                                    Icon { name: "close", size: 18 }
                                }
                            }
                            div { class: "settings-body",
                                nav { class: "settings-nav", aria_label: t("settings.title"),
                                    for (tab_id, icon_name, label) in settings_tabs.iter() {
                                        {
                                            let tab_id = *tab_id;
                                            let icon_name = *icon_name;
                                            let active = settings_tab_value == tab_id;
                                            let class = if active { "settings-nav-item active" } else { "settings-nav-item" };
                                            let update_dot = tab_id == 7 && update_info().is_some();
                                            rsx! {
                                                button {
                                                    key: "settings-tab-{tab_id}",
                                                    r#type: "button",
                                                    class: "{class}",
                                                    aria_current: if active { "page" } else { "false" },
                                                    onclick: move |_| settings_tab.set(tab_id),
                                                    Icon { name: icon_name, size: 15 }
                                                    span { "{label}" }
                                                    if update_dot {
                                                        span { class: "settings-nav-dot", aria_hidden: "true" }
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }
                                div { class: "settings-panel",
                                    {match settings_tab_value {
                                        0 => rsx! {
                                            ThemeModal {
                                                theme: settings_drafts().theme,
                                                on_select: move |next_theme| {
                                                    let mut next = settings_drafts();
                                                    next.theme = next_theme;
                                                    settings_drafts.set(next);
                                                    mark_settings_edited.call(());
                                                },
                                            }
                                        },
                                        1 => rsx! {
                                            LanguageModal {
                                                lang: settings_drafts().lang,
                                                on_select: move |next_lang| {
                                                    let mut next = settings_drafts();
                                                    next.lang = next_lang;
                                                    settings_drafts.set(next);
                                                    mark_settings_edited.call(());
                                                },
                                            }
                                        },
                                        2 => rsx! {
                                            TaskDisplayModal {
                                                task_page_size: settings_drafts().task_page_size,
                                                running_page_size: settings_drafts().running_page_size,
                                                stopped_page_size: settings_drafts().stopped_page_size,
                                                result_page_size: settings_drafts().result_page_size,
                                                task_error: task_page_size_error(),
                                                running_error: running_page_size_error(),
                                                stopped_error: stopped_page_size_error(),
                                                result_error: result_page_size_error(),
                                                on_task_change: move |value| {
                                                    let mut next = settings_drafts();
                                                    next.task_page_size = value;
                                                    settings_drafts.set(next);
                                                    task_page_size_error.set(None);
                                                    mark_settings_edited.call(());
                                                },
                                                on_running_change: move |value| {
                                                    let mut next = settings_drafts();
                                                    next.running_page_size = value;
                                                    settings_drafts.set(next);
                                                    running_page_size_error.set(None);
                                                    mark_settings_edited.call(());
                                                },
                                                on_stopped_change: move |value| {
                                                    let mut next = settings_drafts();
                                                    next.stopped_page_size = value;
                                                    settings_drafts.set(next);
                                                    stopped_page_size_error.set(None);
                                                    mark_settings_edited.call(());
                                                },
                                                on_result_change: move |value| {
                                                    let mut next = settings_drafts();
                                                    next.result_page_size = value;
                                                    settings_drafts.set(next);
                                                    result_page_size_error.set(None);
                                                    mark_settings_edited.call(());
                                                },
                                            }
                                        },
                                        3 => rsx! {
                                            SyncSettingsModal {
                                                config: sync_config(),
                                                busy: sync_saving(),
                                                running: sync_running(),
                                                error: sync_modal_error(),
                                                drafts: settings_drafts,
                                                on_edit: mark_settings_edited,
                                                on_select_profile: select_sync_profile,
                                                on_create_profile: create_sync_profile,
                                                on_delete_profile: delete_sync_profile,
                                                on_pin_profile: pin_sync_profile,
                                            }
                                        },
                                        4 => rsx! {
                                            ProxyModal {
                                                settings: proxy_settings(),
                                                busy: proxy_busy(),
                                                testing: proxy_testing(),
                                                error: proxy_error(),
                                                test_ok: proxy_test_ok(),
                                                drafts: settings_drafts,
                                                on_test: test_proxy_settings,
                                                on_edit: mark_settings_edited,
                                            }
                                        },
                                        5 => rsx! {
                                            McpModal {
                                                status: mcp_status(),
                                                results: mcp_results(),
                                                busy: mcp_busy(),
                                                agents: ai_agents(),
                                                agent_detecting: ai_agents_detecting(),
                                                agent_installing: ai_agent_installing(),
                                                agent_uninstalling: ai_agent_uninstalling(),
                                                agent_saving: ai_agent_saving(),
                                                agent_error: ai_agent_error(),
                                                models: agent_models(),
                                                models_loading: agent_models_loading(),
                                                drafts: settings_drafts,
                                                on_start: move |_| start_mcp(()),
                                                on_stop: move |_| stop_mcp(()),
                                                on_detect_agents: move |_| {
                                                    refresh_ai_agents(ai_agents, ai_agents_detecting);
                                                    refresh_agent_models(agent_models, agent_models_loading);
                                                },
                                                on_install_agent: move |id| install_ai_agent(id),
                                                on_uninstall_agent: move |id: String| uninstall_ai_agent(id),
                                                on_open_cli: move |id: String| {
                                                    spawn(async move {
                                                        if let Err(error) = api::ai_open_agent_cli(&id).await {
                                                            toast_now(toast, error, ToastTone::Error);
                                                        }
                                                    });
                                                },
                                                on_save_agent: EventHandler::new(move |input| save_ai_agent_settings(input)),
                                                on_edit: mark_settings_edited,
                                            }
                                        },
                                        6 => rsx! {
                                            if let Some(location) = storage_root_location() {
                                                StorageModal {
                                                    location,
                                                    busy: storage_busy(),
                                                    error: storage_error(),
                                                    drafts: settings_drafts,
                                                    on_relaunch: relaunch_app,
                                                    on_edit: mark_settings_edited,
                                                }
                                            }
                                        },
                                        8 => rsx! { AboutModal {} },
                                        _ => rsx! {
                                            UpdateModal {
                                                current_version: app_version(),
                                                info: update_info(),
                                                busy: update_busy(),
                                                installed: update_installed(),
                                                checked: update_checked(),
                                                progress: update_progress(),
                                                error: update_error(),
                                                updates_dir: storage_root_location().map(|location| location.updates_dir),
                                                saved_path: update_saved_path(),
                                                on_check: run_update_check,
                                                on_install: run_update_install,
                                                on_relaunch: relaunch_app,
                                                on_open_storage: move |_| settings_tab.set(6),
                                            }
                                        },
                                    }}
                                }
                            }
                            div { class: "settings-foot",
                                div { class: "settings-foot-status",
                                    if settings_notice() {
                                        span { class: "settings-applied", role: "status",
                                            Icon { name: "check", size: 13 }
                                            {t("settings.applied")}
                                        }
                                    }
                                }
                                div { class: "settings-foot-actions",
                                    button {
                                        r#type: "button",
                                        class: "btn-secondary",
                                        onclick: move |_| settings_open.set(false),
                                        {t("settings.close_button")}
                                    }
                                    button {
                                        r#type: "button",
                                        class: "btn-primary",
                                        onclick: move |_| apply_settings(()),
                                        {t("settings.apply")}
                                    }
                                }
                            }
                        }
                    }
                }

                if let Some(current_toast) = toast_value {
                    // Tall modals reach the toast area and show their own errors
                    // inline, so keep toasts out of their way.
                    if !hide_toast {
                        ToastView {
                            toast: current_toast,
                            on_dismiss: move |_| toast.set(None),
                            on_undo: move |action| {
                                prepare_graph_redo(&action);
                                remove_graph_undo_action(graph_undo_stack, &action);
                                apply_undo_action(
                                    action,
                                    snapshot,
                                    toast,
                                    sync_config,
                                    sync_running,
                                    sync_dirty,
                                    graph_undo_busy,
                                    graph_history_version,
                                );
                            },
                        }
                    }
                }
            }
        }
    }
}

#[component]
fn ProjectNotesPanel(list: TodoList, on_open: EventHandler<TodoList>) -> Element {
    let html = richtext::to_html(&list.notes);
    let mut overflowing = use_signal(|| false);
    let preview_key = format!("{}:{}", list.id, html);
    use_effect(use_reactive!(|preview_key| {
        let _ = &preview_key;
        spawn(async move {
            TimeoutFuture::new(32).await;
            overflowing.set(project_notes_preview_overflows());
        });
    }));

    let is_overflowing = overflowing();
    rsx! {
        section { class: "project-notes-panel",
            onresize: move |_| {
                overflowing.set(project_notes_preview_overflows());
            },
            Icon { name: "notes", size: 15 }
            div { class: "project-notes-body",
                div {
                    id: "project-notes-preview",
                    class: if is_overflowing { "project-notes-text notes-rich is-overflowing" } else { "project-notes-text notes-rich" },
                    dangerous_inner_html: "{html}"
                }
                if is_overflowing {
                    div { class: "project-notes-more-wrap",
                        button {
                            class: "project-notes-more",
                            r#type: "button",
                            aria_label: tr("查看更多项目备注", "Show more project notes"),
                            onclick: {
                                let list = list.clone();
                                move |_| on_open.call(list.clone())
                            },
                            {tr("更多", "More")}
                            Icon { name: "chevron-right", size: 14 }
                        }
                    }
                }
            }
        }
    }
}

fn project_notes_preview_overflows() -> bool {
    web_sys::window()
        .and_then(|window| window.document())
        .and_then(|document| document.query_selector("#project-notes-preview").ok().flatten())
        .is_some_and(|element| element.scroll_height() > element.client_height() + 1)
}

// ---------------------------------------------------------------- helpers

fn focus_id(id: &str) {
    focus_selector(&format!("#{id}"));
}

fn focus_id_if_desktop(id: &str) {
    focus_selector_if_desktop(&format!("#{id}"));
}

/// Dismisses the soft keyboard before an overlay (modal, date picker) takes
/// over the screen so it is not covered on Android.
pub(crate) fn blur_active_element() {
    spawn(async move {
        let _ = document::eval(
            "if (document.activeElement && document.activeElement.blur) document.activeElement.blur();",
        )
        .await;
    });
}

fn refresh_agent_models(
    mut models: Signal<std::collections::HashMap<String, api::AiAgentModels>>,
    mut loading: Signal<bool>,
) {
    // Peek instead of tracking so callers inside `use_effect` do not subscribe
    // to the loading/model signals they update.
    if *loading.peek() {
        return;
    }
    loading.set(true);
    spawn(async move {
        if let Ok(result) = api::ai_list_all_models().await {
            models.set(result);
        }
        loading.set(false);
    });
}

fn focus_selector(selector: &str) {
    let selector = serde_json::to_string(selector).unwrap_or_else(|_| "\"\"".to_string());
    spawn(async move {
        let _ = document::eval(&format!(
            "requestAnimationFrame(() => {{ const el = document.querySelector({selector}); if (el) {{ el.focus(); if (el.select) el.select(); }} }});"
        ))
        .await;
    });
}

fn refresh_ai_agents(
    mut agents: Signal<Vec<api::AiAgentInfo>>,
    mut detecting: Signal<bool>,
) {
    // Peek instead of tracking so callers inside `use_effect` only re-run on
    // their own dependencies, not every time the detecting flag changes.
    if *detecting.peek() {
        return;
    }
    detecting.set(true);
    spawn(async move {
        if let Ok(list) = api::ai_detect_agents().await {
            agents.set(list);
        }
        detecting.set(false);
    });
}

fn focus_selector_if_desktop(selector: &str) {
    let selector = serde_json::to_string(selector).unwrap_or_else(|_| "\"\"".to_string());
    spawn(async move {
        let _ = document::eval(&format!(
            "requestAnimationFrame(() => {{ if (window.innerWidth <= 940) return; const el = document.querySelector({selector}); if (el) {{ el.focus(); if (el.select) el.select(); }} }});"
        ))
        .await;
    });
}

fn shorten(text: &str, max_chars: usize) -> String {
    let trimmed = text.trim();
    if trimmed.chars().count() <= max_chars {
        trimmed.to_string()
    } else {
        let mut out: String = trimmed.chars().take(max_chars.saturating_sub(1)).collect();
        out.push('…');
        out
    }
}

const GRAPH_UNDO_LIMIT: usize = 100;

fn record_graph_undo(stack: Signal<Vec<UndoAction>>, action: UndoAction) {
    // A new change makes any previously undone state stale.
    *GRAPH_REDO_STACK.write() = Vec::new();
    push_graph_undo(stack, action);
}

fn push_graph_undo(mut stack: Signal<Vec<UndoAction>>, action: UndoAction) {
    let mut items = stack();
    items.push(action);
    if items.len() > GRAPH_UNDO_LIMIT {
        items.remove(0);
    }
    stack.set(items);
}

/// Captures the current graph state as an undo action, so the state a user is
/// leaving can be restored by redo. Only graph layout changes are redone.
fn capture_graph_state_action(action: &UndoAction) -> Option<UndoAction> {
    let UndoAction::GraphState { project_id, .. } = action else {
        return None;
    };
    Some(UndoAction::GraphState {
        project_id: *project_id,
        positions: components::graph::load_stored_positions(*project_id),
        layout_mode: Some(components::graph::current_graph_layout_mode()),
    })
}

/// Remembers the state being left behind when an undo runs.
fn prepare_graph_redo(action: &UndoAction) {
    let Some(redo) = capture_graph_state_action(action) else {
        *GRAPH_REDO_STACK.write() = Vec::new();
        return;
    };
    let mut items = GRAPH_REDO_STACK();
    items.push(redo);
    if items.len() > GRAPH_UNDO_LIMIT {
        items.remove(0);
    }
    *GRAPH_REDO_STACK.write() = items;
}

fn apply_redo_action(
    action: UndoAction,
    toast: Signal<Option<Toast>>,
    mut graph_history_version: Signal<u64>,
) {
    let UndoAction::GraphState {
        project_id,
        positions,
        layout_mode,
    } = action
    else {
        return;
    };
    components::graph::store_graph_positions(project_id, &positions);
    if let Some(mode) = layout_mode {
        components::graph::store_graph_layout(&mode);
    }
    graph_history_version.set(graph_history_version() + 1);
    toast_now(
        toast,
        tr("已重做图谱更改", "Graph change redone"),
        ToastTone::Success,
    );
}

fn remove_graph_undo_action(mut stack: Signal<Vec<UndoAction>>, action: &UndoAction) {
    let mut items = stack();
    if let Some(index) = items.iter().rposition(|item| item == action) {
        items.remove(index);
        stack.set(items);
    }
}

fn clear_undo_busy(busy: Option<Signal<bool>>) {
    if let Some(mut busy) = busy {
        busy.set(false);
    }
}

fn sync_after_mutation(
    sync_config: Signal<GithubSyncConfigView>,
    sync_running: Signal<bool>,
    sync_dirty: Signal<bool>,
    toast: Signal<Option<Toast>>,
    snapshot: Signal<Option<AppSnapshot>>,
) {
    if sync_config.peek().enabled {
        run_sync_worker(
            false,
            sync_config,
            sync_running,
            sync_dirty,
            toast,
            snapshot,
            None,
        );
    }
}

fn run_toggle_todo(
    id: i64,
    from_graph: bool,
    mut snapshot: Signal<Option<AppSnapshot>>,
    toast: Signal<Option<Toast>>,
    sync_config: Signal<GithubSyncConfigView>,
    sync_running: Signal<bool>,
    sync_dirty: Signal<bool>,
    graph_undo_stack: Signal<Vec<UndoAction>>,
) {
    let completion_before: Vec<TodoCompletionState> = snapshot
        .peek()
        .as_ref()
        .map(|data| {
            data.todos
                .iter()
                .map(|todo| TodoCompletionState {
                    id: todo.id,
                    completed: todo.completed,
                    completed_at: todo.completed_at,
                })
                .collect()
        })
        .unwrap_or_default();
    spawn(async move {
        match api::toggle_todo(id).await {
            Ok(result) => {
                let data = result.snapshot;
                let reopened = result.reopened_dependents;
                let notice = data.todos.iter().find(|todo| todo.id == id).map(|todo| {
                    let title = shorten(&todo.title, 16);
                    if todo.completed {
                        (
                            tf(format!("已完成：{title}"), format!("Done: {title}")),
                            ToastTone::Success,
                        )
                    } else {
                        let message = if reopened == 0 {
                            tf(
                                format!("已恢复为待办：{title}"),
                                format!("Reopened: {title}"),
                            )
                        } else {
                            tf(
                                format!(
                                    "已恢复为待办：{title}，另有 {reopened} 项后续任务一并恢复"
                                ),
                                format!(
                                    "Reopened: {title}, plus {reopened} following task{}",
                                    if reopened == 1 { "" } else { "s" }
                                ),
                            )
                        };
                        (message, ToastTone::Info)
                    }
                });
                snapshot.set(Some(data));
                if let Some((message, tone)) = notice {
                    if completion_before.is_empty() {
                        toast_now(toast, message, tone);
                    } else {
                        let action = UndoAction::ToggleCompletion(completion_before);
                        if from_graph {
                            record_graph_undo(graph_undo_stack, action.clone());
                        }
                        push_toast(toast, message, tone, Some(action));
                    }
                }
                sync_after_mutation(sync_config, sync_running, sync_dirty, toast, snapshot);
            }
            Err(message) => toast_now(toast, message, ToastTone::Error),
        }
    });
}

fn apply_dependency_change(
    mut snapshot: Signal<Option<AppSnapshot>>,
    toast: Signal<Option<Toast>>,
    sync_config: Signal<GithubSyncConfigView>,
    sync_running: Signal<bool>,
    sync_dirty: Signal<bool>,
    change: DependencyChange,
    undoable: bool,
    busy: Option<Signal<bool>>,
    graph_undo_stack: Option<Signal<Vec<UndoAction>>>,
) {
    let Some(data) = snapshot() else {
        clear_undo_busy(busy);
        return;
    };
    let removed = change.removed;
    let added = change.added;
    let inverse = DependencyChange {
        removed: added.clone(),
        added: removed.clone(),
    };

    let build_input = |todo: &Todo, add: &[i64], remove: &[i64]| {
        let mut ids: Vec<i64> = data
            .dependencies
            .iter()
            .filter(|edge| {
                edge.todo_id == todo.id
                    && edge.depends_on_id != todo.id
                    && !remove.contains(&edge.depends_on_id)
            })
            .map(|edge| edge.depends_on_id)
            .collect();
        for id in add {
            if !ids.contains(id) {
                ids.push(*id);
            }
        }
        ids.sort_unstable();
        ids.dedup();
        UpdateTodoInput {
            id: todo.id,
            title: todo.title.clone(),
            notes: todo.notes.clone(),
            priority: todo.priority,
            due_date: todo.due_date.clone(),
            risk_date: todo.risk_date.clone(),
            external: todo.external,
            list_id: todo.list_id,
            depends_on_ids: Some(ids),
        }
    };

    // Removing dependencies: a task-to-task edge removes one link, while a
    // cross-project edge removes every link from the waiting task into that
    // project.
    if added.is_empty() {
        let removed: Vec<(i64, i64)> = removed
            .into_iter()
            .filter(|(prerequisite_id, dependent_id)| {
                data.dependencies.iter().any(|edge| {
                    edge.todo_id == *dependent_id && edge.depends_on_id == *prerequisite_id
                })
            })
            .collect();
        if removed.is_empty() {
            clear_undo_busy(busy);
            return;
        }
        let mut dependent_ids: Vec<i64> = removed.iter().map(|(_, id)| *id).collect();
        dependent_ids.sort_unstable();
        dependent_ids.dedup();
        let mut inputs = Vec::new();
        for dependent_id in &dependent_ids {
            let Some(dependent) = data.todos.iter().find(|todo| todo.id == *dependent_id) else {
                clear_undo_busy(busy);
                return;
            };
            let remove_ids: Vec<i64> = removed
                .iter()
                .filter(|(_, id)| id == dependent_id)
                .map(|(prerequisite_id, _)| *prerequisite_id)
                .collect();
            inputs.push(build_input(dependent, &[], &remove_ids));
        }
        let message = if undoable {
            if removed.len() == 1 {
                let remove_prerequisite_id = removed[0].0;
                let prerequisite_title = data
                    .todos
                    .iter()
                    .find(|todo| todo.id == remove_prerequisite_id)
                    .map(|todo| shorten(&todo.title, 16))
                    .unwrap_or_default();
                tf(
                    format!("已移除前置依赖「{prerequisite_title}」"),
                    format!("Removed prerequisite \"{prerequisite_title}\""),
                )
            } else {
                let project_name = removed
                    .first()
                    .and_then(|(prerequisite_id, _)| {
                        data.todos.iter().find(|todo| todo.id == *prerequisite_id)
                    })
                    .and_then(|todo| data.lists.iter().find(|list| list.id == todo.list_id))
                    .map(|list| shorten(&list.name, 16));
                match project_name {
                    Some(name) => tf(
                        format!("已移除与「{name}」的依赖"),
                        format!("Removed dependencies on \"{name}\""),
                    ),
                    None => tf(
                        format!("已移除 {} 项依赖", removed.len()),
                        format!("Removed {} dependencies", removed.len()),
                    ),
                }
            }
        } else {
            tr("已撤销依赖更改", "Dependency change undone").to_string()
        };
        let undo_action = if undoable {
            Some(UndoAction::Dependency(inverse))
        } else {
            None
        };
        spawn(async move {
            let mut latest = None;
            for input in inputs {
                match api::update_todo(input).await {
                    Ok(data) => latest = Some(data),
                    Err(message) => {
                        toast_now(toast, message, ToastTone::Error);
                        clear_undo_busy(busy);
                        return;
                    }
                }
            }
            let Some(data) = latest else {
                clear_undo_busy(busy);
                return;
            };
            snapshot.set(Some(data));
            if let Some(action) = undo_action {
                if let Some(stack) = graph_undo_stack {
                    record_graph_undo(stack, action.clone());
                }
                push_toast(toast, message, ToastTone::Success, Some(action));
            } else {
                toast_now(toast, message, ToastTone::Success);
            }
            clear_undo_busy(busy);
            sync_after_mutation(sync_config, sync_running, sync_dirty, toast, snapshot);
        });
        return;
    }

    if added.len() > 1 {
        let add_dependent_id = added[0].1;
        if added.iter().any(|(_, dependent_id)| *dependent_id != add_dependent_id) {
            clear_undo_busy(busy);
            return;
        }
        let Some(dependent) = data
            .todos
            .iter()
            .find(|todo| todo.id == add_dependent_id)
            .cloned()
        else {
            clear_undo_busy(busy);
            return;
        };
        let removed_existing: Vec<(i64, i64)> = removed
            .iter()
            .filter(|(prerequisite_id, dependent_id)| {
                data.dependencies.iter().any(|edge| {
                    edge.todo_id == *dependent_id && edge.depends_on_id == *prerequisite_id
                })
            })
            .copied()
            .collect();
        let mut graph: Vec<TodoDependency> = data
            .dependencies
            .iter()
            .filter(|edge| !removed_existing.contains(&(edge.depends_on_id, edge.todo_id)))
            .cloned()
            .collect();
        let mut add_ids: Vec<i64> = Vec::new();
        for &(add_prerequisite_id, add_dependent_id) in &added {
            if add_prerequisite_id == add_dependent_id {
                clear_undo_busy(busy);
                return;
            }
            let Some(prerequisite) = data
                .todos
                .iter()
                .find(|todo| todo.id == add_prerequisite_id)
                .cloned()
            else {
                clear_undo_busy(busy);
                return;
            };
            if graph.iter().any(|edge| {
                edge.todo_id == add_dependent_id && edge.depends_on_id == add_prerequisite_id
            }) {
                continue;
            }
            if dependent.completed && !prerequisite.completed {
                toast_now(
                    toast,
                    tf(
                        format!(
                            "已完成的「{}」不能依赖未完成的任务",
                            shorten(&dependent.title, 16)
                        ),
                        format!(
                            "Completed task \"{}\" cannot depend on an unfinished task",
                            shorten(&dependent.title, 16)
                        ),
                    ),
                    ToastTone::Error,
                );
                clear_undo_busy(busy);
                return;
            }
            if would_create_cycle(add_dependent_id, add_prerequisite_id, &graph) {
                toast_now(
                    toast,
                    tr(
                        "不能添加该依赖：会形成循环依赖",
                        "Cannot add this dependency: it would create a cycle",
                    ),
                    ToastTone::Error,
                );
                clear_undo_busy(busy);
                return;
            }
            graph.push(TodoDependency {
                todo_id: add_dependent_id,
                depends_on_id: add_prerequisite_id,
            });
            if !add_ids.contains(&add_prerequisite_id) {
                add_ids.push(add_prerequisite_id);
            }
        }
        if add_ids.is_empty() {
            clear_undo_busy(busy);
            return;
        }
        let remove_ids: Vec<i64> = removed_existing
            .iter()
            .filter(|(_, dependent_id)| *dependent_id == add_dependent_id)
            .map(|(prerequisite_id, _)| *prerequisite_id)
            .collect();
        let mut old_dependent_ids: Vec<i64> = removed_existing
            .iter()
            .filter(|(_, dependent_id)| *dependent_id != add_dependent_id)
            .map(|(_, dependent_id)| *dependent_id)
            .collect();
        old_dependent_ids.sort_unstable();
        old_dependent_ids.dedup();
        let mut old_inputs = Vec::new();
        for dependent_id in old_dependent_ids {
            let Some(old_dependent) = data
                .todos
                .iter()
                .find(|todo| todo.id == dependent_id)
                .cloned()
            else {
                clear_undo_busy(busy);
                return;
            };
            let old_remove_ids: Vec<i64> = removed_existing
                .iter()
                .filter(|(_, dep)| *dep == dependent_id)
                .map(|(prerequisite_id, _)| *prerequisite_id)
                .collect();
            old_inputs.push(build_input(&old_dependent, &[], &old_remove_ids));
        }
        let input = build_input(&dependent, &add_ids, &remove_ids);
        let message = if undoable {
            tf(
                format!("已添加 {} 项依赖", add_ids.len()),
                format!("Added {} dependencies", add_ids.len()),
            )
        } else {
            tr("已撤销依赖更改", "Dependency change undone").to_string()
        };
        let undo_action = if undoable {
            Some(UndoAction::Dependency(inverse))
        } else {
            None
        };
        spawn(async move {
            for old_input in old_inputs {
                match api::update_todo(old_input).await {
                    Ok(data) => snapshot.set(Some(data)),
                    Err(message) => {
                        toast_now(toast, message, ToastTone::Error);
                        clear_undo_busy(busy);
                        return;
                    }
                }
            }
            match api::update_todo(input).await {
                Ok(data) => {
                    snapshot.set(Some(data));
                    if let Some(action) = undo_action {
                        if let Some(stack) = graph_undo_stack {
                            record_graph_undo(stack, action.clone());
                        }
                        push_toast(toast, message, ToastTone::Success, Some(action));
                    } else {
                        toast_now(toast, message, ToastTone::Success);
                    }
                    clear_undo_busy(busy);
                    sync_after_mutation(sync_config, sync_running, sync_dirty, toast, snapshot);
                }
                Err(message) => {
                    toast_now(toast, message, ToastTone::Error);
                    clear_undo_busy(busy);
                }
            }
        });
        return;
    }

    let (add_prerequisite_id, add_dependent_id) = added[0];
    let removed_existing: Vec<(i64, i64)> = removed
        .iter()
        .filter(|(prerequisite_id, dependent_id)| {
            data.dependencies.iter().any(|edge| {
                edge.todo_id == *dependent_id && edge.depends_on_id == *prerequisite_id
            })
        })
        .copied()
        .collect();
    if add_prerequisite_id == add_dependent_id {
        clear_undo_busy(busy);
        return;
    }
    if removed_existing.contains(&(add_prerequisite_id, add_dependent_id)) {
        clear_undo_busy(busy);
        return;
    }
    let Some(prerequisite) = data
        .todos
        .iter()
        .find(|todo| todo.id == add_prerequisite_id)
        .cloned()
    else {
        clear_undo_busy(busy);
        return;
    };
    let Some(dependent) = data
        .todos
        .iter()
        .find(|todo| todo.id == add_dependent_id)
        .cloned()
    else {
        clear_undo_busy(busy);
        return;
    };
    if data
        .dependencies
        .iter()
        .any(|edge| edge.todo_id == add_dependent_id && edge.depends_on_id == add_prerequisite_id)
    {
        clear_undo_busy(busy);
        return;
    }
    let graph: Vec<TodoDependency> = data
        .dependencies
        .iter()
        .filter(|edge| !removed_existing.contains(&(edge.depends_on_id, edge.todo_id)))
        .cloned()
        .collect();
    if would_create_cycle(add_dependent_id, add_prerequisite_id, &graph) {
        toast_now(
            toast,
            tr(
                "不能添加该依赖：会形成循环依赖",
                "Cannot add this dependency: it would create a cycle",
            ),
            ToastTone::Error,
        );
        clear_undo_busy(busy);
        return;
    }
    if dependent.completed && !prerequisite.completed {
        toast_now(
            toast,
            tf(
                format!(
                    "已完成的「{}」不能依赖未完成的任务",
                    shorten(&dependent.title, 16)
                ),
                format!(
                    "Completed task \"{}\" cannot depend on an unfinished task",
                    shorten(&dependent.title, 16)
                ),
            ),
            ToastTone::Error,
        );
        clear_undo_busy(busy);
        return;
    }

    let removal_from_dependent: Vec<i64> = removed_existing
        .iter()
        .filter(|(_, dependent_id)| *dependent_id == add_dependent_id)
        .map(|(prerequisite_id, _)| *prerequisite_id)
        .collect();
    let mut old_dependent_ids: Vec<i64> = removed_existing
        .iter()
        .filter(|(_, dependent_id)| *dependent_id != add_dependent_id)
        .map(|(_, dependent_id)| *dependent_id)
        .collect();
    old_dependent_ids.sort_unstable();
    old_dependent_ids.dedup();
    let mut old_inputs = Vec::new();
    for dependent_id in old_dependent_ids {
        let Some(old_dependent) = data.todos.iter().find(|todo| todo.id == dependent_id) else {
            clear_undo_busy(busy);
            return;
        };
        let remove_ids: Vec<i64> = removed_existing
            .iter()
            .filter(|(_, dep)| *dep == dependent_id)
            .map(|(prerequisite_id, _)| *prerequisite_id)
            .collect();
        old_inputs.push(build_input(old_dependent, &[], &remove_ids));
    }
    let moved_edge = !removed_existing.is_empty();
    let same_dependent_move = moved_edge && old_inputs.is_empty();
    let next_input = build_input(
        &dependent,
        &[add_prerequisite_id],
        &removal_from_dependent,
    );
    let prerequisite_title = shorten(&prerequisite.title, 16);
    let dependent_title = shorten(&dependent.title, 16);
    let message = if !undoable {
        tr("已撤销依赖更改", "Dependency change undone").to_string()
    } else if !moved_edge {
        tf(
            format!("已添加前置依赖「{prerequisite_title}」"),
            format!("Added prerequisite \"{prerequisite_title}\""),
        )
    } else if same_dependent_move {
        tf(
            format!("已把「{dependent_title}」的前置依赖改为「{prerequisite_title}」"),
            format!("Changed \"{dependent_title}\"'s prerequisite to \"{prerequisite_title}\""),
        )
    } else {
        tf(
            format!("已把前置依赖移到「{dependent_title}」"),
            format!("Moved prerequisite to \"{dependent_title}\""),
        )
    };
    let undo_action = if undoable {
        Some(UndoAction::Dependency(inverse))
    } else {
        None
    };
    spawn(async move {
        for old_input in old_inputs {
            match api::update_todo(old_input).await {
                Ok(data) => snapshot.set(Some(data)),
                Err(message) => {
                    toast_now(toast, message, ToastTone::Error);
                    clear_undo_busy(busy);
                    return;
                }
            }
        }
        match api::update_todo(next_input).await {
            Ok(data) => {
                snapshot.set(Some(data));
                if let Some(action) = undo_action {
                    if let Some(stack) = graph_undo_stack {
                        record_graph_undo(stack, action.clone());
                    }
                    push_toast(toast, message, ToastTone::Success, Some(action));
                } else {
                    toast_now(toast, message, ToastTone::Success);
                }
                clear_undo_busy(busy);
                sync_after_mutation(sync_config, sync_running, sync_dirty, toast, snapshot);
            }
            Err(message) => {
                toast_now(toast, message, ToastTone::Error);
                clear_undo_busy(busy);
            }
        }
    });
}

fn todo_update_input(todo: &Todo, dependencies: &[TodoDependency]) -> UpdateTodoInput {
    let mut depends_on_ids: Vec<i64> = dependencies
        .iter()
        .filter(|edge| edge.todo_id == todo.id)
        .map(|edge| edge.depends_on_id)
        .collect();
    depends_on_ids.sort_unstable();
    depends_on_ids.dedup();
    UpdateTodoInput {
        id: todo.id,
        title: todo.title.clone(),
        notes: todo.notes.clone(),
        priority: todo.priority,
        due_date: todo.due_date.clone(),
        risk_date: todo.risk_date.clone(),
        external: todo.external,
        list_id: todo.list_id,
        depends_on_ids: Some(depends_on_ids),
    }
}

fn apply_undo_action(
    action: UndoAction,
    mut snapshot: Signal<Option<AppSnapshot>>,
    mut toast: Signal<Option<Toast>>,
    sync_config: Signal<GithubSyncConfigView>,
    sync_running: Signal<bool>,
    sync_dirty: Signal<bool>,
    mut busy: Signal<bool>,
    mut graph_history_version: Signal<u64>,
) {
    if busy() {
        return;
    }
    toast.set(None);
    match action {
        UndoAction::RestoreTodo(input) => {
            busy.set(true);
            spawn(async move {
                let result = api::restore_todo(input).await;
                busy.set(false);
                match result {
                    Ok(data) => {
                        snapshot.set(Some(data));
                        toast_now(toast, tr("任务已恢复", "Task restored"), ToastTone::Success);
                        sync_after_mutation(sync_config, sync_running, sync_dirty, toast, snapshot);
                    }
                    Err(message) => toast_now(toast, message, ToastTone::Error),
                }
            });
        }
        UndoAction::Dependency(change) => {
            busy.set(true);
            apply_dependency_change(
                snapshot,
                toast,
                sync_config,
                sync_running,
                sync_dirty,
                change,
                false,
                Some(busy),
                None,
            );
        }
        UndoAction::EditTodo(input) => {
            busy.set(true);
            spawn(async move {
                let result = api::update_todo(input).await;
                busy.set(false);
                match result {
                    Ok(data) => {
                        snapshot.set(Some(data));
                        toast_now(
                            toast,
                            tr("已撤销任务修改", "Task edit undone"),
                            ToastTone::Success,
                        );
                        sync_after_mutation(sync_config, sync_running, sync_dirty, toast, snapshot);
                    }
                    Err(message) => toast_now(toast, message, ToastTone::Error),
                }
            });
        }
        UndoAction::ToggleCompletion(states) => {
            busy.set(true);
            spawn(async move {
                let input = RestoreCompletionInput { states };
                let result = api::restore_todo_completion(input).await;
                busy.set(false);
                match result {
                    Ok(data) => {
                        snapshot.set(Some(data));
                        toast_now(
                            toast,
                            tr("已撤销完成状态更改", "Completion change undone"),
                            ToastTone::Success,
                        );
                        sync_after_mutation(sync_config, sync_running, sync_dirty, toast, snapshot);
                    }
                    Err(message) => toast_now(toast, message, ToastTone::Error),
                }
            });
        }
        UndoAction::ArrowDirection(previous) => {
            busy.set(true);
            spawn(async move {
                let result = api::set_graph_arrow_direction(previous.as_str()).await;
                busy.set(false);
                match result {
                    Ok(data) => {
                        snapshot.set(Some(data));
                        toast_now(
                            toast,
                            tr("已恢复箭头方向", "Arrow direction restored"),
                            ToastTone::Success,
                        );
                        sync_after_mutation(sync_config, sync_running, sync_dirty, toast, snapshot);
                    }
                    Err(message) => toast_now(toast, message, ToastTone::Error),
                }
            });
        }
        UndoAction::GraphState {
            project_id,
            positions,
            layout_mode,
        } => {
            components::graph::store_graph_positions(project_id, &positions);
            if let Some(mode) = layout_mode {
                components::graph::store_graph_layout(&mode);
            }
            let next = graph_history_version() + 1;
            graph_history_version.set(next);
            toast_now(
                toast,
                tr("已撤销图谱更改", "Graph change undone"),
                ToastTone::Success,
            );
        }
    }
}

fn toast_now(toast: Signal<Option<Toast>>, message: impl Into<String>, tone: ToastTone) {
    push_toast(toast, message.into(), tone, None);
}

fn toast_with_undo(
    toast: Signal<Option<Toast>>,
    message: impl Into<String>,
    input: RestoreTodoInput,
) {
    push_toast(
        toast,
        message.into(),
        ToastTone::Info,
        Some(UndoAction::RestoreTodo(input)),
    );
}

fn push_toast(
    mut toast: Signal<Option<Toast>>,
    message: String,
    tone: ToastTone,
    undo: Option<UndoAction>,
) {
    let id = js_sys::Date::now() as u64;
    let delay: u32 = if undo.is_some() {
        6500
    } else if tone == ToastTone::Error {
        4500
    } else {
        2800
    };
    toast.set(Some(Toast {
        id,
        message,
        tone,
        undo,
    }));
    spawn(async move {
        TimeoutFuture::new(delay).await;
        let is_current = matches!(toast.peek().as_ref(), Some(item) if item.id == id);
        if is_current {
            toast.set(None);
        }
    });
}

/// Coalesces edits during a sync into one follow-up run. Automatic failures
/// update the sync status, while manual attempts also show a toast.
fn update_active_profile(
    view: &mut GithubSyncConfigView,
    apply: impl FnOnce(&mut GithubSyncProfileView),
) {
    let Some(active_id) = view.active_id.clone() else {
        return;
    };
    if let Some(profile) = view.profiles.iter_mut().find(|p| p.id == active_id) {
        apply(profile);
    }
}

fn run_sync_worker(
    manual: bool,
    mut sync_config: Signal<GithubSyncConfigView>,
    mut sync_running: Signal<bool>,
    mut sync_dirty: Signal<bool>,
    toast: Signal<Option<Toast>>,
    mut snapshot: Signal<Option<AppSnapshot>>,
    modal: Option<Signal<Option<ModalState>>>,
) {
    if sync_running() {
        sync_dirty.set(true);
        return;
    }
    sync_running.set(true);
    sync_dirty.set(false);
    spawn(async move {
        let mut report_toast = manual;
        loop {
            match api::github_sync_now().await {
                Ok(result) => {
                    let mut view = sync_config();
                    let url = result.url.clone();
                    view.last_sync_at = Some(result.synced_at);
                    view.last_sync_url = Some(url.clone());
                    view.last_sync_error = None;
                    update_active_profile(&mut view, |profile| {
                        profile.last_sync_at = Some(result.synced_at);
                        profile.last_sync_url = Some(url);
                        profile.last_sync_error = None;
                    });
                    sync_config.set(view);
                    let message = match result.direction {
                        SyncDirection::Pulled => tr(
                            "已获取 GitHub 最新数据并更新本机",
                            "Fetched the latest GitHub data and updated this device",
                        ),
                        SyncDirection::Uploaded => tr(
                            "本机数据较新，已更新到 GitHub",
                            "Local data was newer and has been pushed to GitHub",
                        ),
                        SyncDirection::Unchanged => tr(
                            "本机与 GitHub 数据一致，无需更新",
                            "Local and GitHub data already match; nothing to update",
                        ),
                        SyncDirection::Conflict => {
                            if let Some(conflict) = result.conflict {
                                if let Some(mut modal) = modal {
                                    modal.set(Some(ModalState::GithubSyncConflict(conflict)));
                                } else {
                                    toast_now(toast, t("sync.direction.conflict"), ToastTone::Info);
                                }
                            }
                            sync_dirty.set(false);
                            break;
                        }
                    };
                    if let Some(restored) = result.restored_snapshot {
                        snapshot.set(Some(restored));
                        toast_now(toast, message, ToastTone::Success);
                    } else if report_toast {
                        toast_now(toast, message, ToastTone::Success);
                    }
                }
                Err(message) => {
                    let mut view = sync_config();
                    let error_text = message.clone();
                    view.last_sync_error = Some(message.clone());
                    update_active_profile(&mut view, |profile| {
                        profile.last_sync_error = Some(error_text);
                    });
                    sync_config.set(view);
                    if report_toast {
                        toast_now(
                            toast,
                            tf(
                                format!("GitHub 同步失败：{message}"),
                                format!("GitHub sync failed: {message}"),
                            ),
                            ToastTone::Error,
                        );
                    }
                }
            }
            if sync_dirty() {
                sync_dirty.set(false);
                report_toast = false;
                continue;
            }
            break;
        }
        sync_running.set(false);
    });
}

fn apply_result(
    mut snapshot: Signal<Option<AppSnapshot>>,
    toast: Signal<Option<Toast>>,
    result: Result<AppSnapshot, String>,
) -> bool {
    match result {
        Ok(data) => {
            snapshot.set(Some(data));
            true
        }
        Err(message) => {
            toast_now(toast, message, ToastTone::Error);
            false
        }
    }
}

fn view_header(
    view: &View,
    lists: &[TodoList],
    todos: &[Todo],
    dependencies: &[TodoDependency],
    counts: &ViewCounts,
    today: &str,
    graph_project: i64,
) -> (&'static str, String, String) {
    match view {
        View::All => (
            "OVERVIEW",
            tr("全部任务", "All tasks").to_string(),
            if counts.all == 0 {
                tr(
                    "还没有任务，写下第一件想完成的事吧。",
                    "No tasks yet. Write down the first thing you want to get done.",
                )
                .to_string()
            } else {
                tf(
                    format!(
                        "{} 件待办正等着你，分布在 {} 个项目中。",
                        counts.all,
                        lists.len()
                    ),
                    format!(
                        "{} open task{} across {} project{}.",
                        counts.all,
                        if counts.all == 1 { "" } else { "s" },
                        lists.len(),
                        if lists.len() == 1 { "" } else { "s" }
                    ),
                )
            },
        ),
        View::Today => {
            let overdue = todos
                .iter()
                .filter(|todo| {
                    !todo.completed
                        && view_anchor_date(todo)
                            .is_some_and(|anchor| date_part(anchor) < date_part(today))
                })
                .count();
            let due_today = counts.today.saturating_sub(overdue);
            let subtitle = if counts.today == 0 {
                tr(
                    "今天没有待办，享受从容的一天。",
                    "Nothing due today. Enjoy a calm day.",
                )
                .to_string()
            } else if overdue > 0 && due_today > 0 {
                tf(
                    format!("今天到期 {due_today} 件，另有 {overdue} 件已经逾期，先处理最要紧的。"),
                    format!(
                        "{due_today} due today and {overdue} overdue. Tackle the most important one first."
                    ),
                )
            } else if overdue > 0 {
                tf(
                    format!("今天没有新到期的任务，先把 {overdue} 件逾期的补上吧。"),
                    format!(
                        "Nothing new is due today; catch up on the {overdue} overdue task{} first.",
                        if overdue == 1 { "" } else { "s" }
                    ),
                )
            } else {
                tf(
                    format!("今天有 {due_today} 件事要做，一件一件来。"),
                    format!(
                        "{due_today} task{} to do today. One at a time.",
                        if due_today == 1 { "" } else { "s" }
                    ),
                )
            };
            ("TODAY", tr("今天", "Today").to_string(), subtitle)
        }
        View::Upcoming => (
            "UPCOMING",
            tr("即将到来", "Upcoming").to_string(),
            if counts.upcoming == 0 {
                tr(
                    "接下来没有排期，留给未来一点空白。",
                    "Nothing scheduled ahead. Leave some room for the future.",
                )
                .to_string()
            } else {
                tf(
                    format!("未来有 {} 件事在等你，提前安排会更从容。", counts.upcoming),
                    format!(
                        "{} task{} coming up. Planning ahead keeps things calm.",
                        counts.upcoming,
                        if counts.upcoming == 1 { "" } else { "s" }
                    ),
                )
            },
        ),
        View::Completed => (
            "ARCHIVE",
            tr("已完成", "Completed").to_string(),
            if counts.completed == 0 {
                tr(
                    "完成的每一件小事，都会留在这里。",
                    "Every small thing you finish stays here.",
                )
                .to_string()
            } else {
                tf(
                    format!("已经完成 {} 件事，回头看看走过的路。", counts.completed),
                    format!(
                        "{} task{} completed. Take a look back at how far you've come.",
                        counts.completed,
                        if counts.completed == 1 { "" } else { "s" }
                    ),
                )
            },
        ),
        View::Graph => {
            let (scope_todos, scope_dependencies) =
                project_graph_scope(todos, dependencies, graph_project);
            let stats = graph_stats(&scope_todos, &scope_dependencies);
            let external_links =
                external_project_links(&scope_todos, todos, dependencies, graph_project);
            let task_count = scope_todos.len();
            let edge_count = stats.edge_count
                + external_links
                    .iter()
                    .map(|link| link.links.len())
                    .sum::<usize>();
            let title = lists
                .iter()
                .find(|list| list.id == graph_project)
                .map(|list| {
                    tf(
                        format!("依赖图谱 · {}", list.name),
                        format!("Dependency graph · {}", list.name),
                    )
                })
                .unwrap_or_else(|| tr("依赖图谱", "Dependency graph").to_string());
            let subtitle = tf(
                format!("{task_count} 个任务 · {edge_count} 条依赖"),
                format!(
                    "{task_count} task{} · {edge_count} link{}",
                    if task_count == 1 { "" } else { "s" },
                    if edge_count == 1 { "" } else { "s" }
                ),
            );
            ("", title, subtitle)
        }
        View::List(id) => {
            let name = lists
                .iter()
                .find(|list| list.id == *id)
                .map(|list| list.name.clone())
                .unwrap_or_else(|| tr("项目", "Project").to_string());
            let open = list_open_count(todos, *id);
            let done = todos
                .iter()
                .filter(|todo| todo.completed && todo.list_id == *id)
                .count();
            let subtitle = if open == 0 && done == 0 {
                tr(
                    "这个项目还是空的，添加第一件任务吧。",
                    "This project is empty. Add the first task.",
                )
                .to_string()
            } else {
                tf(
                    format!("{open} 件待办 · {done} 件已完成"),
                    format!("{open} open · {done} done"),
                )
            };
            ("PROJECT", name, subtitle)
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum TaskListTab {
    Open,
    Overdue,
    Completed,
}

struct TaskGroup {
    key: String,
    label: String,
    tone: &'static str,
    todos: Vec<Todo>,
    show_clear: bool,
}

fn build_groups(view: &View, visible: &[Todo], today: &str, search_active: bool) -> Vec<TaskGroup> {
    let mut groups = Vec::new();
    if matches!(view, View::Graph) {
        return groups;
    }
    match view {
        View::Today => {
            let overdue: Vec<Todo> = visible
                .iter()
                .filter(|todo| {
                    view_anchor_date(todo)
                        .is_some_and(|anchor| date_part(anchor) < date_part(today))
                })
                .cloned()
                .collect();
            let due_today: Vec<Todo> = visible
                .iter()
                .filter(|todo| {
                    view_anchor_date(todo)
                        .is_some_and(|anchor| date_part(anchor) >= date_part(today))
                })
                .cloned()
                .collect();
            if !overdue.is_empty() {
                groups.push(TaskGroup {
                    key: "overdue".to_string(),
                    label: tr("已逾期", "Overdue").to_string(),
                    tone: "overdue",
                    todos: overdue,
                    show_clear: false,
                });
            }
            if !due_today.is_empty() {
                groups.push(TaskGroup {
                    key: "today".to_string(),
                    label: if search_active {
                        tr("今天 · 搜索结果", "Today · results").to_string()
                    } else {
                        tr("今天", "Today").to_string()
                    },
                    tone: "default",
                    todos: due_today,
                    show_clear: false,
                });
            }
        }
        View::Upcoming => {
            let mut by_due: BTreeMap<String, Vec<Todo>> = BTreeMap::new();
            for todo in visible {
                if let Some(anchor) = view_anchor_date(todo) {
                    by_due.entry(anchor.to_string()).or_default().push(todo.clone());
                }
            }
            for (due, todos) in by_due {
                groups.push(TaskGroup {
                    key: format!("due-{due}"),
                    label: date::upcoming_group_label(&due, today),
                    tone: "default",
                    todos,
                    show_clear: false,
                });
            }
        }
        View::Completed => {
            if !visible.is_empty() {
                groups.push(TaskGroup {
                    key: "completed".to_string(),
                    label: if search_active {
                        tr("已完成 · 搜索结果", "Completed · results").to_string()
                    } else {
                        tr("已完成", "Completed").to_string()
                    },
                    tone: "done",
                    todos: visible.to_vec(),
                    show_clear: !search_active,
                });
            }
        }
        View::All | View::List(_) => {
            let open: Vec<Todo> = visible
                .iter()
                .filter(|todo| !todo.completed)
                .cloned()
                .collect();
            let done: Vec<Todo> = visible
                .iter()
                .filter(|todo| todo.completed)
                .cloned()
                .collect();
            if !open.is_empty() {
                groups.push(TaskGroup {
                    key: "open".to_string(),
                    label: if search_active {
                        tr("待完成 · 搜索结果", "Open · results").to_string()
                    } else {
                        tr("待完成", "Open").to_string()
                    },
                    tone: "default",
                    todos: open,
                    show_clear: false,
                });
            }
            if !done.is_empty() {
                groups.push(TaskGroup {
                    key: "done".to_string(),
                    label: if search_active {
                        tr("已完成 · 搜索结果", "Completed · results").to_string()
                    } else {
                        tr("已完成", "Completed").to_string()
                    },
                    tone: "done",
                    todos: done,
                    show_clear: false,
                });
            }
        }
        View::Graph => {}
    }
    groups
}

#[component]
fn EmptyState(
    view: View,
    query: String,
    list_name: Option<String>,
    on_clear_search: EventHandler<()>,
    on_add: EventHandler<()>,
) -> Element {
    let searching = !query.trim().is_empty();
    let can_add = !matches!(view, View::Completed | View::Graph);

    let tone = match &view {
        View::Today => "amber",
        View::Upcoming => "blue",
        View::Completed => "green",
        View::Graph => "violet",
        View::All | View::List(_) => "coral",
    };
    let icon = match &view {
        View::Today => "today",
        View::Upcoming => "calendar",
        View::Completed => "completed",
        View::Graph => "graph",
        View::All => "sparkle",
        View::List(_) => "list",
    };
    let (title, body) = if searching {
        let term = shorten(&query, 18);
        (
            tr("没有找到相关任务", "No matching tasks").to_string(),
            tf(
                format!("没有与「{term}」匹配的任务，换个关键词试试，或清空搜索查看全部内容。"),
                format!("Nothing matches \"{term}\". Try another keyword or clear the search to see everything."),
            ),
        )
    } else {
        match &view {
            View::All => (
                tr("还没有任务", "No tasks yet").to_string(),
                tr(
                    "把脑海里的第一件事写下来，一切从这里开始。",
                    "Write down the first thing on your mind; everything starts here.",
                )
                .to_string(),
            ),
            View::Today => (
                tr("今天没有待办", "Nothing due today").to_string(),
                tr(
                    "享受片刻从容，或者为今天安排一件想完成的小事。",
                    "Enjoy the calm, or plan one small thing for today.",
                )
                .to_string(),
            ),
            View::Upcoming => (
                tr("接下来一片空白", "Nothing coming up").to_string(),
                tr(
                    "给未来的自己安排一件事，它会带着日期出现在这里。",
                    "Plan something for your future self; it will show up here with its date.",
                )
                .to_string(),
            ),
            View::Completed => (
                tr("还没有完成的任务", "No completed tasks yet").to_string(),
                tr(
                    "完成一件小事后，它会带着时间出现在这里，等你回头看看。",
                    "Once you finish something, it will appear here with its time.",
                )
                .to_string(),
            ),
            View::Graph => (
                tr("还没有依赖关系", "No dependencies yet").to_string(),
                tr(
                    "编辑任意任务并添加前置依赖，项目依赖关系图会自动生成。",
                    "Edit any task and add prerequisites; the project graph is built automatically.",
                )
                .to_string(),
            ),
            View::List(_) => {
                let list_title = match &list_name {
                    Some(name) => tf(
                        format!("「{}」里还没有任务", shorten(name, 12)),
                        format!("No tasks in \"{}\" yet", shorten(name, 12)),
                    ),
                    None => tr("这个项目还是空的", "This project is empty").to_string(),
                };
                (
                    list_title,
                    tr(
                        "在上方写下第一件要完成的事，它会自动归入这个项目。",
                        "Write the first task above; it will be added to this project automatically.",
                    )
                    .to_string(),
                )
            }
        }
    };

    rsx! {
        div { class: "empty",
            div { class: "empty-art empty-{tone}",
                span { class: "empty-orbit orbit-a", aria_hidden: "true" }
                span { class: "empty-orbit orbit-b", aria_hidden: "true" }
                div { class: "empty-icon", Icon { name: icon, size: 34 } }
                span { class: "empty-spark spark-a", aria_hidden: "true", Icon { name: "sparkle", size: 15 } }
                span { class: "empty-spark spark-b", aria_hidden: "true" }
            }
            h3 { class: "empty-title", "{title}" }
            p { class: "empty-body", "{body}" }
            if searching {
                button { class: "btn-secondary", onclick: move |_| on_clear_search.call(()),
                    Icon { name: "close", size: 15 }
                    {tr("清空搜索", "Clear search")}
                }
            } else if can_add {
                button { class: "btn-soft", onclick: move |_| on_add.call(()),
                    Icon { name: "plus", size: 15 }
                    {tr("添加第一个任务", "Add the first task")}
                }
            }
        }
    }
}
