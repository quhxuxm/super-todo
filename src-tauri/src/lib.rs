use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use super_todo_core::{
    AppSnapshot, CreateListInput, CreateTodoInput, GithubSyncConfigView,
    GithubSyncResult, GithubSyncSettingsInput, GraphArrowDirection, RestoreCompletionInput,
    RestoreTodoInput, SyncDirection, TaskFlowInput, ToggleTodoResult,
    UpdateListInput, UpdateTodoInput,
};
use tauri::{AppHandle, Manager, State};
#[cfg(desktop)]
use tauri_plugin_dialog::DialogExt;

mod agent_config;
#[cfg(desktop)]
mod acp;
#[cfg(desktop)]
mod ai_actions;
mod github;
#[cfg(test)]
mod ipc_tests;
mod notifications;
mod proxy;
#[cfg_attr(mobile, allow(dead_code))]
mod storage;
#[cfg(desktop)]
mod tray;
mod updater;
use super_todo_store::Database;
use github::GithubSyncStore;
use notifications::NotificationScheduler;

struct McpRuntime {
    /// Port of the running embedded HTTP endpoint (0 when stopped).
    port: u16,
    /// Token used to stop the HTTP server.
    cancel: Option<tokio_util::sync::CancellationToken>,
}

struct AppState {
    db: Arc<Mutex<Database>>,
    sync: Mutex<GithubSyncStore>,
    /// Serializes sync operations while allowing local edits during network requests.
    sync_gate: tokio::sync::Mutex<()>,
    data_dir: PathBuf,
    /// SQLite file currently backing `db` (either the local file or the active
    /// repository's own folder).
    active_db_path: Mutex<PathBuf>,
    /// Unified root used by the currently running process.
    storage_root: PathBuf,
    /// Default unified root (desktop: app installation directory).
    default_storage_root: PathBuf,
    /// Platform app-data directory used when the default root is read-only.
    fallback_data_dir: PathBuf,
    /// Persisted settings such as the selected unified storage root.
    settings: Mutex<storage::AppSettings>,
    /// Used to refresh OS reminders after a mutation. Absent in mock IPC tests.
    app_handle: Option<AppHandle>,
    /// Runtime state of the embedded MCP HTTP server, started on demand.
    mcp: Mutex<McpRuntime>,
    /// Downloaded versions held while the user decides which side wins.
    sync_conflict: Mutex<Option<PendingSyncConflict>>,
}

#[derive(Clone)]
struct PendingSyncConflict {
    target: github::SyncTarget,
    outcome: github::SyncOutcome,
    sha: String,
    remote_bytes: Vec<u8>,
}

enum SyncTransfer {
    Done {
        outcome: github::SyncOutcome,
        size_bytes: u64,
        restored_snapshot: Option<AppSnapshot>,
        direction: SyncDirection,
        baseline: Option<(String, i64)>,
    },
    Conflict {
        pending: PendingSyncConflict,
        info: super_todo_core::GithubSyncConflict,
    },
}

fn record_sync_baseline(state: &AppState, target: &github::SyncTarget, sha: &str, revision: i64) {
    if let Ok(mut settings) = state.settings.lock() {
        let _ = settings.set_sync_baseline(&target.key(), sha.to_string(), revision);
    }
}

fn profile_data_path(data_dir: &Path, target_key: Option<&str>) -> PathBuf {
    match target_key {
        Some(key) => github::target_db_path(data_dir, key),
        None => storage::db_file(data_dir),
    }
}

struct DbActivation {
    existed: bool,
}

/// Switches the live database connection to the file owned by a repository
/// target. A brand new target folder starts empty unless `migrate_current`
/// asks to move the current local-only database into the first repository.
fn activate_database(
    state: &AppState,
    desired: &Path,
    migrate_current: bool,
) -> Result<DbActivation, String> {
    let current = state
        .active_db_path
        .lock()
        .map_err(|_| super_todo_core::t("error.database.unavailable").to_string())?
        .clone();
    if current == desired {
        return Ok(DbActivation { existed: true });
    }
    let existed = desired.exists();
    if let Some(parent) = desired.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|error| super_todo_core::t_args("storage.error.mkdir_failed", &[error.to_string()]))?;
    }
    let migrated = !existed && migrate_current;
    if migrated {
        let exported = with_db(state, |db| db.export_snapshot(desired));
        if let Err(error) = exported {
            let _ = std::fs::remove_file(desired);
            return Err(error);
        }
    }
    let database = match Database::open(desired) {
        Ok(database) => database,
        Err(error) => {
            if migrated {
                let _ = std::fs::remove_file(desired);
            }
            return Err(error);
        }
    };
    {
        let mut db = state
            .db
            .lock()
            .map_err(|_| super_todo_core::t("error.database.unavailable").to_string())?;
        *db = database;
    }
    if migrated {
        storage::remove_database_files(&current);
    }
    {
        let mut path = state
            .active_db_path
            .lock()
            .map_err(|_| super_todo_core::t("error.database.unavailable").to_string())?;
        *path = desired.to_path_buf();
    }
    reschedule(state);
    Ok(DbActivation { existed })
}

/// Migrates the legacy single database and old per-profile snapshots into one
/// folder per repository before the database is opened at startup.
fn prepare_profile_databases(
    data_dir: &Path,
    sync: &mut GithubSyncStore,
) -> Result<(PathBuf, bool), String> {
    let view = sync.view();
    let active_id = view.active_id.clone();
    let main_db = storage::db_file(data_dir);
    let all_profiles_have_target = !view.profiles.is_empty()
        && view
            .profiles
            .iter()
            .all(|profile| sync.target_key_for(&profile.id).is_some());

    for profile in &view.profiles {
        if active_id.as_deref() == Some(profile.id.as_str()) {
            continue;
        }
        let Some(key) = sync.target_key_for(&profile.id) else {
            continue;
        };
        let destination = github::target_db_path(data_dir, &key);
        if destination.exists() {
            continue;
        }
        let cache = sync.legacy_profile_cache_path(&profile.id);
        if cache.is_file() {
            if let Some(parent) = destination.parent() {
                let _ = std::fs::create_dir_all(parent);
            }
            if std::fs::copy(&cache, &destination).is_ok() {
                let _ = std::fs::remove_file(&cache);
            }
        }
    }

    let Some(key) = active_id
        .as_deref()
        .and_then(|id| sync.target_key_for(id))
    else {
        return Ok((main_db, false));
    };
    let destination = github::target_db_path(data_dir, &key);
    let destination_existed = destination.exists();
    let mut migrated_main = false;
    if !destination_existed {
        if let Some(parent) = destination.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|error| super_todo_core::t_args("storage.error.mkdir_failed", &[error.to_string()]))?;
        }
        let mut migrated = false;
        if main_db.is_file() {
            migrated = Database::open(&main_db)
                .and_then(|db| db.export_snapshot(&destination))
                .is_ok();
            migrated_main = migrated;
            if !migrated {
                let _ = std::fs::remove_file(&destination);
            }
        }
        if !migrated {
            if let Some(id) = active_id.as_deref() {
                let cache = sync.legacy_profile_cache_path(id);
                if cache.is_file() && std::fs::copy(&cache, &destination).is_ok() {
                    let _ = std::fs::remove_file(&cache);
                }
            }
        }
    }
    if !destination.exists() {
        // Nothing existed for this target yet; let the first sync adopt the
        // repository's remote backup instead of uploading an empty snapshot.
        if let Some(id) = active_id.as_deref() {
            let _ = sync.clear_profile_binding(id);
        }
    }
    let remove_legacy_main = migrated_main
        || (destination_existed && all_profiles_have_target && main_db.is_file());
    Ok((destination, remove_legacy_main))
}

/// Moves general AI context saved in legacy `app-settings.json` into SQLite so
/// it becomes part of the GitHub backup for the active repository.
fn migrate_legacy_ai_context(
    db: &mut Database,
    settings: &mut storage::AppSettings,
) -> Result<(), String> {
    let legacy = settings.legacy_ai_context().to_string();
    if legacy.is_empty() {
        return Ok(());
    }
    if db.ai_context()?.is_empty() {
        db.import_ai_context(legacy)?;
    }
    settings.clear_legacy_ai_context()
}

/// When only one side moved since the last successful sync, fast-forward it
/// automatically; otherwise ask the user to pick a winner.
async fn decide_divergence(
    state: &State<'_, AppState>,
    client: &octocrab::Octocrab,
    target: &github::SyncTarget,
    sha: &str,
    outcome: github::SyncOutcome,
    remote_bytes: Vec<u8>,
    local_revision: i64,
    remote_revision: i64,
) -> Result<SyncTransfer, String> {
    let baseline = state
        .settings
        .lock()
        .ok()
        .and_then(|settings| settings.sync_baseline(&target.key()).cloned());
    if let Some(base) = baseline {
        let local_changed = base.revision != local_revision;
        let remote_changed = base.sha != sha;
        if !local_changed && remote_changed {
            let restored =
                with_db(state, |db| db.restore_backup(&state.data_dir, &remote_bytes))?;
            let revision = with_db(state, |db| db.revision())?;
            return Ok(SyncTransfer::Done {
                outcome,
                size_bytes: remote_bytes.len() as u64,
                restored_snapshot: Some(restored),
                direction: SyncDirection::Pulled,
                baseline: Some((sha.to_string(), revision)),
            });
        }
        if local_changed && !remote_changed {
            let bytes = snapshot_for_sync(state)?;
            let outcome = github::upload_snapshot(client, target, &bytes, Some(sha)).await?;
            let new_sha = github::remote_sha(client, target)
                .await?
                .unwrap_or_else(|| sha.to_string());
            return Ok(SyncTransfer::Done {
                outcome,
                size_bytes: bytes.len() as u64,
                restored_snapshot: None,
                direction: SyncDirection::Uploaded,
                baseline: Some((new_sha, local_revision)),
            });
        }
    }
    Ok(SyncTransfer::Conflict {
        pending: PendingSyncConflict {
            target: target.clone(),
            outcome,
            sha: sha.to_string(),
            remote_bytes,
        },
        info: conflict_info(target, local_revision, remote_revision),
    })
}

fn with_sync<T>(
    state: &State<'_, AppState>,
    action: impl FnOnce(&mut GithubSyncStore) -> Result<T, String>,
) -> Result<T, String> {
    let mut sync = state
        .sync
        .lock()
        .map_err(|_| super_todo_core::t("error.sync.unavailable").to_string())?;
    action(&mut sync)
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| elapsed.as_millis() as i64)
        .unwrap_or_default()
}

/// Exports a consistent SQLite copy next to the live database, reads it into
/// memory and removes the temporary file. No database lock is held while the
/// HTTP request runs.
fn snapshot_for_sync(state: &AppState) -> Result<Vec<u8>, String> {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| elapsed.as_nanos())
        .unwrap_or_default();
    let destination = state
        .data_dir
        .join(format!("sync-export-{}-{nanos}.db", std::process::id()));

    let export_result = {
        let db = state
            .db
            .lock()
            .map_err(|_| super_todo_core::t("error.database.unavailable").to_string())?;
        db.export_snapshot(&destination)
    };
    if let Err(error) = export_result {
        let _ = std::fs::remove_file(&destination);
        return Err(error);
    }

    let bytes = std::fs::read(&destination).map_err(|error| {
        let _ = std::fs::remove_file(&destination);
        super_todo_core::t_args("export.snapshot.read_failed", &[error.to_string()])
    });
    let _ = std::fs::remove_file(&destination);
    let _ = std::fs::remove_file(destination.with_extension("db-wal"));
    let _ = std::fs::remove_file(destination.with_extension("db-shm"));
    bytes
}

fn with_db<T>(
    state: &AppState,
    action: impl FnOnce(&mut Database) -> Result<T, String>,
) -> Result<T, String> {
    let mut db = state
        .db
        .lock()
        .map_err(|_| super_todo_core::t("error.database.unavailable").to_string())?;
    action(&mut db)
}

/// Refreshes reminders under the database lock so concurrent edits cannot
/// overwrite the schedule with an older snapshot.
fn reschedule(state: &AppState) {
    let Some(app) = state.app_handle.as_ref() else {
        return;
    };
    if let (Some(scheduler), Ok(db)) = (app.try_state::<NotificationScheduler>(), state.db.lock()) {
        if let Ok(snapshot) = db.snapshot() {
            scheduler.reschedule(app, &snapshot);
        }
    }
}

#[tauri::command]
fn bootstrap(state: State<'_, AppState>) -> Result<AppSnapshot, String> {
    with_db(&state, |db| db.snapshot())
}

/// Opens documentation and AI-result links in the system browser instead of
/// letting the WebView swallow `target="_blank"` navigation.
#[tauri::command]
fn open_external_url(app: AppHandle, url: String) -> Result<(), String> {
    use tauri_plugin_opener::OpenerExt;

    let trimmed = url.trim();
    let lower = trimmed.to_ascii_lowercase();
    if !(lower.starts_with("https://")
        || lower.starts_with("http://")
        || lower.starts_with("mailto:"))
    {
        return Err("unsupported link".to_string());
    }
    app.opener()
        .open_url(trimmed, None::<&str>)
        .map_err(|error| error.to_string())
}

/// Starts the embedded Streamable HTTP MCP endpoint on a background thread.
/// Returns the chosen port, or `None` when no loopback port was available.
fn start_mcp_http(
    db: Arc<Mutex<Database>>,
    db_path: PathBuf,
    cancel: tokio_util::sync::CancellationToken,
) -> Option<u16> {
    for port in super_todo_mcp::MCP_HTTP_PORT..super_todo_mcp::MCP_HTTP_PORT + 20 {
        let addr: std::net::SocketAddr = format!("127.0.0.1:{port}").parse().ok()?;
        if !std::net::TcpListener::bind(addr).is_ok() {
            continue;
        }
        let db = db.clone();
        let db_path = db_path.clone();
        let cancel = cancel.clone();
        std::thread::Builder::new()
            .name("super-todo-mcp-http".to_string())
            .spawn(move || {
                let runtime = match tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                {
                    Ok(runtime) => runtime,
                    Err(error) => {
                        eprintln!("[super-todo] MCP runtime failed: {error}");
                        return;
                    }
                };
                runtime.block_on(async move {
                    if let Err(error) =
                        super_todo_mcp::serve_http(addr, db, db_path, cancel).await
                    {
                        eprintln!("[super-todo] MCP HTTP server stopped: {error}");
                    }
                });
            })
            .ok()?;
        return Some(port);
    }
    None
}

/// Returns the change stamp written by the MCP server after an external write.
/// The frontend polls this and refreshes its snapshot when the stamp changes.
/// Reminders are refreshed here so external edits also update notifications.
#[derive(serde::Serialize, Clone)]
#[serde(rename_all = "camelCase")]
struct McpStatus {
    enabled: bool,
    port: u16,
    url: String,
}

fn current_mcp_status(state: &AppState) -> McpStatus {
    let port = state
        .mcp
        .lock()
        .map(|runtime| runtime.port)
        .unwrap_or(0);
    McpStatus {
        enabled: port > 0,
        port,
        url: if port > 0 {
            super_todo_mcp::mcp_http_url(port)
        } else {
            String::new()
        },
    }
}

#[tauri::command]
fn agent_mcp_status(state: State<'_, AppState>) -> McpStatus {
    current_mcp_status(&state)
}

/// Starts the embedded MCP server on demand and registers its endpoint with
/// every installed agent whose config file already exists. Returns the status
/// and the per-agent configuration results.
fn ensure_mcp_started(state: &AppState) -> Result<u16, String> {
    let mut runtime = state
        .mcp
        .lock()
        .map_err(|_| "MCP state unavailable".to_string())?;
    if runtime.port > 0 {
        return Ok(runtime.port);
    }
    let cancel = tokio_util::sync::CancellationToken::new();
    let Some(port) = start_mcp_http(
        state.db.clone(),
        state.data_dir.join("super-todo.db"),
        cancel.clone(),
    ) else {
        return Err("没有可用的本地端口启动 MCP 服务".to_string());
    };
    runtime.port = port;
    runtime.cancel = Some(cancel);
    Ok(port)
}

#[tauri::command]
fn agent_mcp_start_and_configure(
    state: State<'_, AppState>,
) -> Result<(McpStatus, Vec<agent_config::ConfigResult>), String> {
    let port = ensure_mcp_started(&state)?;
    let results = agent_config::configure_agents(port);
    Ok((current_mcp_status(&state), results))
}

/// Stops the embedded MCP server until it is started again from the panel.
#[tauri::command]
fn agent_mcp_stop(state: State<'_, AppState>) -> Result<McpStatus, String> {
    let cancel = {
        let mut runtime = state
            .mcp
            .lock()
            .map_err(|_| "MCP state unavailable".to_string())?;
        runtime.port = 0;
        runtime.cancel.take()
    };
    if let Some(cancel) = cancel {
        cancel.cancel();
    }
    Ok(current_mcp_status(&state))
}

#[tauri::command]
fn save_task_flow(
    state: State<'_, AppState>,
    input: TaskFlowInput,
) -> Result<AppSnapshot, String> {
    with_db(&state, |db| db.save_task_flow(input))
}

/// Deletes one AI execution flow of a task.
#[tauri::command]
fn delete_task_flow(state: State<'_, AppState>, flow_id: i64) -> Result<AppSnapshot, String> {
    with_db(&state, |db| db.delete_task_flow(flow_id))
}

/// Updates the manually entered task progress percentage.
#[tauri::command]
fn set_task_progress(
    state: State<'_, AppState>,
    todo_id: i64,
    progress: i64,
) -> Result<AppSnapshot, String> {
    with_db(&state, |db| db.set_task_progress(todo_id, progress.clamp(0, 100) as u8))
}

/// Starts a manual AI run from one of a task's flow descriptions or flowcharts.
#[tauri::command]
fn run_task_flow(
    state: State<'_, AppState>,
    todo_id: i64,
    flow_id: Option<i64>,
) -> Result<AppSnapshot, String> {
    with_db(&state, |db| db.run_task_flow(todo_id, flow_id))?;
    #[cfg(desktop)]
    ai_actions::tick_state(&state);
    with_db(&state, |db| db.snapshot())
}

#[tauri::command]
fn external_change_stamp(state: State<'_, AppState>) -> String {
    let path = state.data_dir.join("super-todo.mcp-changed");
    let stamp = std::fs::read_to_string(path).unwrap_or_default();
    if !stamp.is_empty() {
        reschedule(&state);
    }
    stamp
}

#[tauri::command]
fn create_todo(state: State<'_, AppState>, input: CreateTodoInput) -> Result<AppSnapshot, String> {
    let snapshot = with_db(&state, |db| db.create_todo(input))?;
    reschedule(&state);
    Ok(snapshot)
}

#[tauri::command]
fn update_todo(state: State<'_, AppState>, input: UpdateTodoInput) -> Result<AppSnapshot, String> {
    let snapshot = with_db(&state, |db| db.update_todo(input))?;
    reschedule(&state);
    Ok(snapshot)
}

#[tauri::command]
fn toggle_todo(state: State<'_, AppState>, id: i64) -> Result<ToggleTodoResult, String> {
    let result = with_db(&state, |db| db.toggle_todo(id))?;
    reschedule(&state);
    Ok(result)
}

#[tauri::command]
fn restore_todo_completion(
    state: State<'_, AppState>,
    input: RestoreCompletionInput,
) -> Result<AppSnapshot, String> {
    let snapshot = with_db(&state, |db| db.restore_todo_completion(input))?;
    reschedule(&state);
    Ok(snapshot)
}

#[tauri::command]
fn delete_todo(state: State<'_, AppState>, id: i64) -> Result<AppSnapshot, String> {
    let snapshot = with_db(&state, |db| db.delete_todo(id))?;
    reschedule(&state);
    Ok(snapshot)
}

#[tauri::command]
fn restore_todo(
    state: State<'_, AppState>,
    input: RestoreTodoInput,
) -> Result<AppSnapshot, String> {
    let snapshot = with_db(&state, |db| db.restore_todo(input))?;
    reschedule(&state);
    Ok(snapshot)
}

#[tauri::command]
fn clear_completed(state: State<'_, AppState>) -> Result<AppSnapshot, String> {
    let snapshot = with_db(&state, |db| db.clear_completed())?;
    reschedule(&state);
    Ok(snapshot)
}

#[tauri::command]
fn create_list(state: State<'_, AppState>, input: CreateListInput) -> Result<AppSnapshot, String> {
    let snapshot = with_db(&state, |db| db.create_list(input))?;
    reschedule(&state);
    Ok(snapshot)
}

#[tauri::command]
fn update_list(state: State<'_, AppState>, input: UpdateListInput) -> Result<AppSnapshot, String> {
    let snapshot = with_db(&state, |db| db.update_list(input))?;
    reschedule(&state);
    Ok(snapshot)
}

#[tauri::command]
fn reorder_lists(state: State<'_, AppState>, ids: Vec<i64>) -> Result<AppSnapshot, String> {
    let snapshot = with_db(&state, |db| db.reorder_lists(&ids))?;
    reschedule(&state);
    Ok(snapshot)
}

#[tauri::command]
fn complete_list(state: State<'_, AppState>, id: i64) -> Result<AppSnapshot, String> {
    let snapshot = with_db(&state, |db| db.complete_list(id))?;
    reschedule(&state);
    Ok(snapshot)
}

#[tauri::command]
fn delete_list(state: State<'_, AppState>, id: i64) -> Result<AppSnapshot, String> {
    let snapshot = with_db(&state, |db| db.delete_list(id))?;
    reschedule(&state);
    Ok(snapshot)
}

/// Keeps backend messages in the same language as the interface.
#[tauri::command]
fn set_ui_language(lang: String) -> String {
    super_todo_core::set_language(&lang).to_string()
}

/// Changes how dependency arrows are drawn. Visual-only, so reminders do not
/// need to be rescheduled.
#[tauri::command]
fn set_graph_arrow_direction(
    state: State<'_, AppState>,
    direction: String,
) -> Result<AppSnapshot, String> {
    let direction = GraphArrowDirection::from_str(&direction)
        .ok_or_else(|| super_todo_core::t("error.graph.arrow_direction").to_string())?;
    with_db(&state, |db| db.set_graph_arrow_direction(direction))
}

/// Stores the graph canvas state (positions, node sizes, viewport and layout)
/// as JSON so it survives restarts and travels with database backups.
#[tauri::command]
fn save_graph_state(state: State<'_, AppState>, json: String) -> Result<AppSnapshot, String> {
    with_db(&state, |db| db.set_graph_state(json))
}

/// Switches the main window to fullscreen for the graph's Zen mode. Android
/// has no desktop window to resize, so the call is a no-op there.
#[tauri::command]
fn set_graph_fullscreen(app: AppHandle, enabled: bool) -> Result<(), String> {
    #[cfg(desktop)]
    {
        if let Some(window) = app.get_webview_window("main") {
            window
                .set_fullscreen(enabled)
                .map_err(|error| error.to_string())?;
        }
    }
    #[cfg(not(desktop))]
    let _ = (app, enabled);
    Ok(())
}

// -------------------------------------------------------- graph image export

fn sanitize_export_name(file_name: &str) -> String {
    let trimmed = file_name.trim();
    let trimmed = trimmed
        .strip_suffix(".png")
        .or_else(|| trimmed.strip_suffix(".PNG"))
        .unwrap_or(trimmed);
    let mut cleaned = String::new();
    for ch in trimmed.chars() {
        if ch.is_alphanumeric() || matches!(ch, '-' | '_') {
            cleaned.push(ch);
        } else if !cleaned.is_empty() && !cleaned.ends_with('-') {
            cleaned.push('-');
        }
    }
    let cleaned: String = cleaned
        .trim_matches(|ch: char| matches!(ch, '-' | ' ' | '.'))
        .chars()
        .take(80)
        .collect();
    let base = if cleaned.is_empty() {
        "super-todo-graph".to_string()
    } else {
        cleaned
    };
    format!("{base}.png")
}

fn ensure_png_extension(mut path: PathBuf) -> PathBuf {
    let is_png = path
        .extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| extension.eq_ignore_ascii_case("png"));
    if !is_png {
        let mut file_name = path.file_name().unwrap_or_default().to_os_string();
        file_name.push(".png");
        path.set_file_name(file_name);
    }
    path
}

#[cfg(any(test, not(desktop)))]
fn unique_export_path(dir: &std::path::Path, file_name: &str) -> PathBuf {
    let candidate = dir.join(file_name);
    if !candidate.exists() {
        return candidate;
    }
    let stem = file_name.strip_suffix(".png").unwrap_or(file_name);
    for index in 2..10_000 {
        let next = dir.join(format!("{stem}-{index}.png"));
        if !next.exists() {
            return next;
        }
    }
    dir.join(format!("{stem}-{}.png", now_ms()))
}

/// Writes the PNG into the first usable directory and returns the saved path.
#[cfg(any(test, not(desktop)))]
fn write_png_to_dirs(
    candidates: &[PathBuf],
    file_name: &str,
    bytes: &[u8],
) -> Result<String, String> {
    let mut last_error = super_todo_core::t("export.directory.unavailable").to_string();
    for dir in candidates {
        if std::fs::create_dir_all(dir).is_err() {
            continue;
        }
        let target = unique_export_path(dir, file_name);
        match std::fs::write(&target, bytes) {
            Ok(()) => return Ok(target.to_string_lossy().to_string()),
            Err(error) => {
                last_error =
                    super_todo_core::t_args("export.file.write_failed", &[error.to_string()])
            }
        }
    }
    Err(last_error)
}

/// Writes the PNG to an explicit path chosen by the user or the platform.
fn write_export_png_to_path(path: &std::path::Path, bytes: &[u8]) -> Result<String, String> {
    std::fs::write(path, bytes).map_err(|error| {
        super_todo_core::t_args("export.file.write_failed", &[error.to_string()])
    })?;
    Ok(path.to_string_lossy().to_string())
}

#[cfg(desktop)]
fn default_export_dir(app: &AppHandle) -> Option<PathBuf> {
    let path_api = app.path();
    [
        path_api.picture_dir(),
        path_api.download_dir(),
        path_api.home_dir(),
    ]
    .into_iter()
    .flatten()
    .find(|dir| dir.is_dir())
}

/// Shows a native save dialog and writes the PNG to the chosen path. Returns
/// `None` when the user cancels the dialog.
#[cfg(desktop)]
fn export_png_with_dialog(
    app: &AppHandle,
    file_name: &str,
    bytes: &[u8],
) -> Result<Option<String>, String> {
    let dialog = app
        .dialog()
        .file()
        .set_title(super_todo_core::t("export.dialog.title"))
        .set_file_name(file_name)
        .add_filter(super_todo_core::t("export.dialog.filter"), &["png"]);
    let dialog = match default_export_dir(app) {
        Some(dir) => dialog.set_directory(dir),
        None => dialog,
    };
    let Some(path) = dialog.blocking_save_file() else {
        return Ok(None);
    };
    let path = path
        .into_path()
        .map_err(|_| super_todo_core::t("export.path.invalid").to_string())?;
    let path = ensure_png_extension(path);
    write_export_png_to_path(&path, bytes).map(Some)
}

/// Writes the PNG into the app's private exports directory on mobile, where
/// there is no desktop save dialog.
#[cfg(not(desktop))]
fn write_export_png(app: &AppHandle, file_name: &str, bytes: &[u8]) -> Result<String, String> {
    let path_api = app.path();
    let mut candidates: Vec<PathBuf> = Vec::new();
    if let Ok(data_dir) = path_api.app_data_dir() {
        candidates.push(data_dir.join("exports"));
    }
    write_png_to_dirs(&candidates, file_name, bytes)
}

/// Saves a base64 PNG produced by the frontend graph renderer.
#[tauri::command]
async fn export_graph_image(
    app: AppHandle,
    data: String,
    file_name: String,
) -> Result<Option<String>, String> {
    use base64::Engine as _;
    const MAX_BYTES: usize = 24 * 1024 * 1024;
    let encoded = data
        .strip_prefix("data:image/png;base64,")
        .unwrap_or(data.as_str());
    if encoded.len() > MAX_BYTES * 2 {
        return Err(super_todo_core::t("export.image.too_large").to_string());
    }
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(encoded.trim())
        .map_err(|_| super_todo_core::t("export.image.decode_failed").to_string())?;
    if bytes.len() > MAX_BYTES {
        return Err(super_todo_core::t("export.image.too_large").to_string());
    }
    if !bytes.starts_with(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]) {
        return Err(super_todo_core::t("export.image.invalid_png").to_string());
    }
    let file_name = sanitize_export_name(&file_name);
    #[cfg(desktop)]
    {
        export_png_with_dialog(&app, &file_name, &bytes)
    }
    #[cfg(not(desktop))]
    {
        write_export_png(&app, &file_name, &bytes).map(Some)
    }
}

// ------------------------------------------------------------ GitHub backup

#[tauri::command]
fn github_sync_get_settings(state: State<'_, AppState>) -> Result<GithubSyncConfigView, String> {
    with_sync(&state, |sync| Ok(sync.view()))
}

#[tauri::command]
fn github_sync_save_settings(
    state: State<'_, AppState>,
    input: GithubSyncSettingsInput,
) -> Result<GithubSyncConfigView, String> {
    let _gate = state
        .sync_gate
        .try_lock()
        .map_err(|_| super_todo_core::t("sync.busy").to_string())?;
    let before_key = with_sync(&state, |sync| Ok(sync.active_target_key()))?;
    let view = with_sync(&state, |sync| sync.save_settings(input))?;
    let after_key = with_sync(&state, |sync| Ok(sync.active_target_key()))?;
    if before_key != after_key {
        if let Ok(mut pending) = state.sync_conflict.lock() {
            *pending = None;
        }
        let desired = profile_data_path(&state.data_dir, after_key.as_deref());
        let migrate = before_key.is_none() && after_key.is_some();
        let activation = activate_database(&state, &desired, migrate)?;
        if !activation.existed {
            if let Some(active_id) = view.active_id.as_deref() {
                with_sync(&state, |sync| sync.clear_profile_binding(active_id))?;
            }
        }
    }
    Ok(view)
}

#[tauri::command]
fn github_sync_select_profile(
    state: State<'_, AppState>,
    id: String,
) -> Result<GithubSyncConfigView, String> {
    let _gate = state
        .sync_gate
        .try_lock()
        .map_err(|_| super_todo_core::t("sync.busy").to_string())?;
    let previous = with_sync(&state, |sync| Ok(sync.active_id()))?;
    let view = with_sync(&state, |sync| sync.select_profile(&id))?;
    if previous.as_deref() != Some(id.as_str()) {
        let key = with_sync(&state, |sync| Ok(sync.target_key_for(&id)))?;
        let desired = profile_data_path(&state.data_dir, key.as_deref());
        let activation = activate_database(&state, &desired, false)?;
        if !activation.existed {
            with_sync(&state, |sync| sync.clear_profile_binding(&id))?;
        }
        if let Ok(mut pending) = state.sync_conflict.lock() {
            *pending = None;
        }
    }
    Ok(view)
}

#[tauri::command]
fn github_sync_create_profile(
    state: State<'_, AppState>,
    input: GithubSyncSettingsInput,
) -> Result<GithubSyncConfigView, String> {
    let _gate = state
        .sync_gate
        .try_lock()
        .map_err(|_| super_todo_core::t("sync.busy").to_string())?;
    let had_profiles = with_sync(&state, |sync| Ok(!sync.view().profiles.is_empty()))?;
    let view = with_sync(&state, |sync| sync.create_profile(input))?;
    if let Some(new_id) = view.active_id.as_deref() {
        let key = with_sync(&state, |sync| Ok(sync.target_key_for(new_id)))?;
        let desired = profile_data_path(&state.data_dir, key.as_deref());
        let activation = activate_database(&state, &desired, !had_profiles)?;
        if !activation.existed {
            with_sync(&state, |sync| sync.clear_profile_binding(new_id))?;
        }
    }
    if let Ok(mut pending) = state.sync_conflict.lock() {
        *pending = None;
    }
    Ok(view)
}

#[tauri::command]
fn github_sync_delete_profile(
    state: State<'_, AppState>,
    id: String,
) -> Result<GithubSyncConfigView, String> {
    let _gate = state
        .sync_gate
        .try_lock()
        .map_err(|_| super_todo_core::t("sync.busy").to_string())?;
    let was_active = with_sync(&state, |sync| Ok(sync.active_id().as_deref() == Some(id.as_str())))?;
    let view = with_sync(&state, |sync| sync.delete_profile(&id))?;
    if let Ok(cache) = with_sync(&state, |sync| Ok(sync.legacy_profile_cache_path(&id))) {
        let _ = std::fs::remove_file(cache);
    }
    if was_active {
        if let Ok(mut pending) = state.sync_conflict.lock() {
            *pending = None;
        }
        let key = with_sync(&state, |sync| Ok(sync.active_target_key()))?;
        let desired = profile_data_path(&state.data_dir, key.as_deref());
        let activation = activate_database(&state, &desired, false)?;
        if !activation.existed {
            if let Some(next_id) = view.active_id.as_deref() {
                with_sync(&state, |sync| sync.clear_profile_binding(next_id))?;
            }
        }
    }
    Ok(view)
}

#[tauri::command]
fn github_sync_set_profile_pinned(
    state: State<'_, AppState>,
    id: String,
    pinned: bool,
) -> Result<GithubSyncConfigView, String> {
    let _gate = state
        .sync_gate
        .try_lock()
        .map_err(|_| super_todo_core::t("sync.busy").to_string())?;
    with_sync(&state, |sync| sync.set_profile_pinned(&id, pinned))
}

/// Compares the local and GitHub revisions before replacing either snapshot.
fn conflict_info(target: &github::SyncTarget, local_revision: i64, remote_revision: i64) -> super_todo_core::GithubSyncConflict {
    super_todo_core::GithubSyncConflict {
        repository: target.repository.clone(),
        file_name: target.path.clone(),
        local_revision,
        remote_revision,
    }
}

#[tauri::command]
async fn github_sync_now(state: State<'_, AppState>) -> Result<GithubSyncResult, String> {
    if let Ok(mut pending) = state.sync_conflict.lock() {
        *pending = None;
    }
    let _gate = state.sync_gate.lock().await;
    let target = with_sync(&state, |sync| sync.sync_target())?;
    let bound = with_sync(&state, |sync| Ok(sync.is_target_bound(&target)))?;
    let transfer = async {
        let client = github::client(&target.token)?;
        if !bound {
            if let Some(sha) = github::remote_sha(&client, &target).await? {
                let (outcome, remote_bytes) =
                    github::download_snapshot(&client, &target, &sha).await?;
                let (differs, local_revision, remote_revision) =
                    with_db(&state, |db| db.compare_backup(&state.data_dir, &remote_bytes))?;
                if !differs {
                    return Ok(SyncTransfer::Done {
                        outcome,
                        size_bytes: remote_bytes.len() as u64,
                        restored_snapshot: None,
                        direction: SyncDirection::Unchanged,
                        baseline: Some((sha, local_revision)),
                    });
                }
                // A brand-new repository folder is a pristine default database,
                // so adopt the repository's existing backup automatically. Once
                // the folder has local edits, reconcile instead of overwriting.
                if local_revision == 0 {
                    let restored =
                        with_db(&state, |db| db.restore_backup(&state.data_dir, &remote_bytes))?;
                    let revision = with_db(&state, |db| db.revision())?;
                    return Ok(SyncTransfer::Done {
                        outcome,
                        size_bytes: remote_bytes.len() as u64,
                        restored_snapshot: Some(restored),
                        direction: SyncDirection::Pulled,
                        baseline: Some((sha, revision)),
                    });
                }
                return decide_divergence(
                    &state,
                    &client,
                    &target,
                    &sha,
                    outcome,
                    remote_bytes,
                    local_revision,
                    remote_revision,
                )
                .await;
            }
        }
        let bytes = snapshot_for_sync(&state)?;
        github::ensure_remote_ready(&client, &target, &bytes).await?;
        let mut remote = github::remote_sha(&client, &target).await?;
        // A concurrent writer can win between GET and PUT. Recompare with
        // that version before another attempt instead of reusing its new SHA.
        for attempt in 0..3 {
            if let Some(sha) = remote.clone() {
                let (outcome, remote_bytes) =
                    github::download_snapshot(&client, &target, &sha).await?;
                let (differs, local_revision, remote_revision) =
                    with_db(&state, |db| db.compare_backup(&state.data_dir, &remote_bytes))?;
                if !differs {
                    return Ok(SyncTransfer::Done {
                        outcome,
                        size_bytes: remote_bytes.len() as u64,
                        restored_snapshot: None,
                        direction: SyncDirection::Unchanged,
                        baseline: Some((sha, local_revision)),
                    });
                }
                return decide_divergence(
                    &state,
                    &client,
                    &target,
                    &sha,
                    outcome,
                    remote_bytes,
                    local_revision,
                    remote_revision,
                )
                .await;
            }

            match github::upload_snapshot(&client, &target, &bytes, remote.as_deref()).await {
                Ok(outcome) => {
                    let new_sha = github::remote_sha(&client, &target).await?.unwrap_or_default();
                    let revision = with_db(&state, |db| db.revision())?;
                    let baseline = (!new_sha.is_empty()).then_some((new_sha, revision));
                    return Ok(SyncTransfer::Done {
                        outcome,
                        size_bytes: bytes.len() as u64,
                        restored_snapshot: None,
                        direction: SyncDirection::Uploaded,
                        baseline,
                    });
                }
                Err(error) if attempt < 2 => match github::remote_sha(&client, &target).await {
                    Ok(current) if current != remote => remote = current,
                    _ => return Err(error),
                },
                Err(error) => return Err(error),
            }
        }
        Err(super_todo_core::t("sync.conflict").to_string())
    }
    .await;

    match transfer {
        Ok(SyncTransfer::Done {
            outcome,
            size_bytes,
            restored_snapshot,
            direction,
            baseline,
        }) => {
            let synced_at = now_ms();
            let _ = with_sync(&state, |sync| {
                sync.record_sync_success(&target, &outcome, synced_at)
            });
            if let Some((sha, revision)) = baseline {
                record_sync_baseline(&state, &target, &sha, revision);
            }
            if restored_snapshot.is_some() {
                reschedule(&state);
            }
            Ok(GithubSyncResult {
                repository: outcome.repository,
                url: outcome.url,
                synced_at,
                size_bytes,
                file_name: outcome.file_name,
                direction,
                restored_snapshot,
                conflict: None,
            })
        }
        Ok(SyncTransfer::Conflict { pending, info }) => {
            let _ = with_sync(&state, |sync| {
                sync.record_sync_failure(&super_todo_core::t("sync.direction.conflict"));
                Ok(())
            });
            if let Ok(mut slot) = state.sync_conflict.lock() {
                *slot = Some(pending);
            }
            Ok(GithubSyncResult {
                repository: info.repository.clone(),
                url: String::new(),
                synced_at: now_ms(),
                size_bytes: 0,
                file_name: info.file_name.clone(),
                direction: SyncDirection::Conflict,
                restored_snapshot: None,
                conflict: Some(info),
            })
        }
        Err(message) => {
            let _ = with_sync(&state, |sync| {
                sync.record_sync_failure(&message);
                Ok(())
            });
            Err(message)
        }
    }
}

/// Resolves a detected local/GitHub divergence according to the user's choice:
/// `github` replaces the local database, `local` overwrites the GitHub backup.
#[tauri::command]
async fn github_sync_resolve(
    state: State<'_, AppState>,
    choice: String,
) -> Result<GithubSyncResult, String> {
    let pending = state
        .sync_conflict
        .lock()
        .map_err(|_| super_todo_core::t("error.sync.unavailable").to_string())?
        .take()
        .ok_or_else(|| super_todo_core::t("sync.conflict.expired").to_string())?;
    let _gate = state.sync_gate.lock().await;
    let active_matches = with_sync(&state, |sync| {
        Ok(sync.sync_target().ok() == Some(pending.target.clone()))
    })?;
    if !active_matches {
        return Err(super_todo_core::t("sync.conflict.expired").to_string());
    }
    let choice = choice.trim().to_ascii_lowercase();
    let (outcome, size_bytes, restored_snapshot, direction, baseline) = match choice.as_str() {
        "github" => {
            let restored = with_db(&state, |db| {
                db.restore_backup(&state.data_dir, &pending.remote_bytes)
            })?;
            let revision = with_db(&state, |db| db.revision())?;
            (
                pending.outcome,
                pending.remote_bytes.len() as u64,
                Some(restored),
                SyncDirection::Pulled,
                Some((pending.sha.clone(), revision)),
            )
        }
        "local" => {
            let bytes = snapshot_for_sync(&state)?;
            let client = github::client(&pending.target.token)?;
            let outcome = github::upload_snapshot(&client, &pending.target, &bytes, Some(&pending.sha))
                .await
                .map_err(|error| {
                    if let Ok(mut slot) = state.sync_conflict.lock() {
                        *slot = Some(pending.clone());
                    }
                    error
                })?;
            let new_sha = github::remote_sha(&client, &pending.target)
                .await?
                .unwrap_or_else(|| pending.sha.clone());
            let revision = with_db(&state, |db| db.revision())?;
            (
                outcome,
                bytes.len() as u64,
                None,
                SyncDirection::Uploaded,
                Some((new_sha, revision)),
            )
        }
        _ => {
            if let Ok(mut slot) = state.sync_conflict.lock() {
                *slot = Some(pending);
            }
            return Err(super_todo_core::t("sync.conflict.invalid_choice").to_string());
        }
    };
    let synced_at = now_ms();
    let _ = with_sync(&state, |sync| {
        sync.record_sync_success(&pending.target, &outcome, synced_at)
    });
    if let Some((sha, revision)) = baseline {
        record_sync_baseline(&state, &pending.target, &sha, revision);
    }
    if restored_snapshot.is_some() {
        reschedule(&state);
    }
    Ok(GithubSyncResult {
        repository: outcome.repository,
        url: outcome.url,
        synced_at,
        size_bytes,
        file_name: outcome.file_name,
        direction,
        restored_snapshot,
        conflict: None,
    })
}

// -------------------------------------------------------------- AI actions

#[tauri::command]
async fn ai_detect_agents() -> Vec<storage::AgentInfo> {
    #[cfg(desktop)]
    {
        tokio::time::timeout(
            std::time::Duration::from_secs(15),
            tauri::async_runtime::spawn_blocking(ai_actions::detect_agents),
        )
        .await
        .ok()
        .and_then(Result::ok)
        .unwrap_or_default()
    }
    #[cfg(mobile)]
    {
        Vec::new()
    }
}

#[tauri::command]
async fn ai_install_agent(agent_id: String) -> Result<String, String> {
    #[cfg(desktop)]
    {
        tauri::async_runtime::spawn_blocking(move || ai_actions::install_agent(&agent_id))
            .await
            .unwrap_or_else(|error| Err(error.to_string()))
    }
    #[cfg(mobile)]
    {
        let _ = agent_id;
        Err(super_todo_core::t("mcp.agent.install_unsupported").to_string())
    }
}

#[tauri::command]
async fn ai_uninstall_agent(agent_id: String) -> Result<String, String> {
    #[cfg(desktop)]
    {
        tauri::async_runtime::spawn_blocking(move || ai_actions::uninstall_agent(&agent_id))
            .await
            .unwrap_or_else(|error| Err(error.to_string()))
    }
    #[cfg(mobile)]
    {
        let _ = agent_id;
        Err(super_todo_core::t("mcp.agent.uninstall_unsupported").to_string())
    }
}

#[tauri::command]
async fn ai_list_agent_models(agent_id: String) -> storage::AgentModels {
    #[cfg(desktop)]
    {
        ai_actions::fetch_agent_models(&agent_id).await
    }
    #[cfg(mobile)]
    {
        let _ = agent_id;
        storage::AgentModels::default()
    }
}

#[tauri::command]
async fn ai_open_agent_cli(agent_id: String) -> Result<(), String> {
    #[cfg(desktop)]
    {
        tauri::async_runtime::spawn_blocking(move || ai_actions::open_agent_cli(&agent_id))
            .await
            .unwrap_or_else(|error| Err(error.to_string()))
    }
    #[cfg(mobile)]
    {
        let _ = agent_id;
        Err(super_todo_core::t("mcp.agent.cli_unavailable").to_string())
    }
}

#[tauri::command]
async fn ai_list_models(agent_id: String) -> Vec<String> {
    #[cfg(desktop)]
    {
        ai_actions::list_models(&agent_id).await
    }
    #[cfg(mobile)]
    {
        let _ = agent_id;
        Vec::new()
    }
}

#[tauri::command]
async fn ai_list_all_models() -> std::collections::HashMap<String, storage::AgentModels> {
    #[cfg(desktop)]
    {
        let ids: Vec<String> = ai_actions::detect_agents()
            .into_iter()
            .filter(|agent| agent.available)
            .map(|agent| agent.id)
            .collect();
        // Query each installed ACP agent concurrently so one slow agent does
        // not delay the others.
        let handles: Vec<_> = ids
            .into_iter()
            .map(|id| {
                tokio::spawn(async move {
                    let models = ai_actions::fetch_agent_models(&id).await;
                    (id, models)
                })
            })
            .collect();
        let mut result = std::collections::HashMap::new();
        for handle in handles {
            if let Ok((id, models)) = handle.await {
                result.insert(id, models);
            }
        }
        result
    }
    #[cfg(mobile)]
    {
        std::collections::HashMap::new()
    }
}

#[tauri::command]
fn ai_get_agent_settings(state: State<'_, AppState>) -> Result<storage::AiAgentSettings, String> {
    let mut view = {
        let settings = state
            .settings
            .lock()
            .map_err(|_| super_todo_core::t("storage.error.unavailable").to_string())?;
        settings.ai_agent_settings()
    };
    view.ai_context = with_db(&state, |db| db.ai_context())?;
    Ok(view)
}

#[tauri::command]
fn ai_save_agent_settings(
    state: State<'_, AppState>,
    input: storage::AiAgentSettings,
) -> Result<storage::AiAgentSettings, String> {
    let context = input.ai_context.trim().to_string();
    with_db(&state, |db| db.set_ai_context(context.clone()).map(|_| ()))?;
    let mut settings = state
        .settings
        .lock()
        .map_err(|_| super_todo_core::t("storage.error.unavailable").to_string())?;
    let mut local = input;
    local.ai_context = String::new();
    settings.set_ai_agent_settings(local)?;
    let mut view = settings.ai_agent_settings();
    view.ai_context = context;
    Ok(view)
}

#[cfg(desktop)]
#[tauri::command]
fn ai_stop_run(state: State<'_, AppState>, run_id: i64) -> Result<AppSnapshot, String> {
    ai_actions::stop_ai_run(&state, run_id)
}

#[cfg(not(desktop))]
#[tauri::command]
fn ai_stop_run(state: State<'_, AppState>, _run_id: i64) -> Result<AppSnapshot, String> {
    let db = state
        .db
        .lock()
        .map_err(|_| super_todo_core::t("storage.error.unavailable").to_string())?;
    db.snapshot().map_err(|error| error.to_string())
}

#[tauri::command]
fn ai_rerun_run(state: State<'_, AppState>, run_id: i64) -> Result<AppSnapshot, String> {
    with_db(&state, |db| db.rerun_ai_run(run_id).map(|_| ()))?;
    #[cfg(desktop)]
    ai_actions::tick_state(&state);
    with_db(&state, |db| db.snapshot())
}

#[tauri::command]
fn ai_delete_run(state: State<'_, AppState>, run_id: i64) -> Result<AppSnapshot, String> {
    with_db(&state, |db| db.delete_ai_run(run_id))
}

#[tauri::command]
fn ai_clear_finished_runs(state: State<'_, AppState>) -> Result<AppSnapshot, String> {
    with_db(&state, |db| db.clear_finished_ai_runs())
}

#[tauri::command]
fn ai_clear_stopped_runs(state: State<'_, AppState>) -> Result<AppSnapshot, String> {
    with_db(&state, |db| db.clear_stopped_ai_runs())
}

// ---------------------------------------------------------------- proxy

#[tauri::command]
fn proxy_get_settings(state: State<'_, AppState>) -> Result<proxy::ProxySettings, String> {
    let settings = state
        .settings
        .lock()
        .map_err(|_| super_todo_core::t("storage.error.unavailable").to_string())?;
    Ok(settings.proxy_settings())
}

#[tauri::command]
fn proxy_save_settings(
    state: State<'_, AppState>,
    input: proxy::ProxySettings,
) -> Result<proxy::ProxySettings, String> {
    let mut settings = state
        .settings
        .lock()
        .map_err(|_| super_todo_core::t("storage.error.unavailable").to_string())?;
    settings.set_proxy_settings(input)
}

#[tauri::command]
async fn proxy_test(input: proxy::ProxySettings) -> Result<(), String> {
    proxy::test_connection(&input).await
}

// --------------------------------------------------------- storage location

fn storage_root_view(state: &AppState) -> storage::StorageRootView {
    let default_root = storage::normalize_dir(&state.default_storage_root);
    let configured = state
        .settings
        .lock()
        .ok()
        .and_then(|settings| settings.runtime_root().map(str::to_string));
    let selected = storage::resolve_storage_root(&default_root, configured.as_deref());
    let data_dir = storage::data_dir(&selected);
    let active_key = state
        .sync
        .lock()
        .ok()
        .and_then(|sync| sync.active_target_key());
    let db_path = profile_data_path(&data_dir, active_key.as_deref());
    let current_data_dir = storage::normalize_dir(&state.data_dir);
    let current_root = storage::normalize_dir(&state.storage_root);
    storage::StorageRootView {
        root: selected.to_string_lossy().to_string(),
        default_root: default_root.to_string_lossy().to_string(),
        current_root: current_root.to_string_lossy().to_string(),
        data_dir: data_dir.to_string_lossy().to_string(),
        db_path: db_path.to_string_lossy().to_string(),
        node_dir: storage::node_dir(&selected).to_string_lossy().to_string(),
        updates_dir: storage::updates_dir(&selected).to_string_lossy().to_string(),
        current_data_dir: current_data_dir.to_string_lossy().to_string(),
        restart_required: !storage::same_dir(&data_dir, &state.data_dir),
        custom: !storage::same_dir(&selected, &default_root),
    }
}

#[tauri::command]
fn storage_get_root(state: State<'_, AppState>) -> storage::StorageRootView {
    storage_root_view(&state)
}

/// Opens the system folder picker for the unified storage root. Returns
/// `None` when the user cancels.
///
/// Must be `async`: blocking dialogs cannot run on the main thread, otherwise
/// the event loop deadlocks and the app freezes. Async commands run on the
/// async runtime, leaving the main thread free to show the dialog.
#[tauri::command]
#[cfg_attr(mobile, allow(unused_variables))]
async fn storage_choose_root(
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<Option<String>, String> {
    #[cfg(mobile)]
    return Err(super_todo_core::t("storage.error.mobile").to_string());

    #[cfg(desktop)]
    {
        let current = storage_root_view(&state).root;
        let mut dialog = app
            .dialog()
            .file()
            .set_title(super_todo_core::t("storage.root_dialog_title"));
        if Path::new(&current).is_dir() {
            dialog = dialog.set_directory(&current);
        }
        let Some(path) = dialog.blocking_pick_folder() else {
            return Ok(None);
        };
        let path = path
            .into_path()
            .map_err(|_| super_todo_core::t("storage.error.absolute").to_string())?;
        Ok(Some(path.to_string_lossy().to_string()))
    }
}

/// Validates the chosen unified root, copies the live database into its
/// `data` subfolder when needed and remembers the root for the next launch.
/// The running database is not swapped in place; the UI asks the user to
/// restart when needed. Portable Node.js and update folders are moved on a
/// best-effort basis.
#[tauri::command]
#[cfg_attr(mobile, allow(unused_variables))]
fn storage_save_root(
    state: State<'_, AppState>,
    root: Option<String>,
) -> Result<storage::StorageRootView, String> {
    #[cfg(mobile)]
    return Err(super_todo_core::t("storage.error.mobile").to_string());

    #[cfg(desktop)]
    {
        let default_root = storage::normalize_dir(&state.default_storage_root);
        let requested = root.unwrap_or_default().trim().to_string();
        let raw_root = if requested.is_empty() {
            default_root.clone()
        } else {
            PathBuf::from(&requested)
        };
        let prepared = storage::prepare_storage_root(&raw_root).or_else(|error| {
            if requested.is_empty() {
                // A read-only installation directory cannot hold runtime data;
                // keep the app usable by falling back to the platform app-data
                // directory as the effective root.
                storage::prepare_storage_root(&state.fallback_data_dir)
                    .map_err(|_| error)
            } else {
                Err(error)
            }
        })?;

        let target_data_dir = storage::data_dir(&prepared);
        if !storage::same_dir(&target_data_dir, &state.data_dir) {
            let target_file = storage::db_file(&target_data_dir);
            let legacy_root_file = storage::db_file(&prepared);
            let active_key = state
                .sync
                .lock()
                .ok()
                .and_then(|sync| sync.active_target_key());
            let source_active = profile_data_path(&state.data_dir, active_key.as_deref());
            let target_active = profile_data_path(&target_data_dir, active_key.as_deref());
            let target_has_repo_data = storage::has_repo_database(&target_data_dir);
            if target_active.exists() {
                if !target_active.is_file() || !storage::is_sqlite_file(&target_active) {
                    return Err(super_todo_core::t("storage.error.invalid_target").to_string());
                }
            } else if target_file.exists() {
                if !target_file.is_file() || !storage::is_sqlite_file(&target_file) {
                    return Err(super_todo_core::t("storage.error.invalid_target").to_string());
                }
            } else if legacy_root_file.is_file() && !storage::same_dir(legacy_root_file.parent().unwrap_or(Path::new("")), &target_data_dir) {
                if !storage::is_sqlite_file(&legacy_root_file) {
                    return Err(super_todo_core::t("storage.error.invalid_target").to_string());
                }
                std::fs::copy(&legacy_root_file, &target_file).map_err(|error| {
                    super_todo_core::t_args("storage.error.copy_failed", &[error.to_string()])
                })?;
                storage::copy_repo_folders(
                    &state.data_dir,
                    &target_data_dir,
                    active_key.as_ref().map(|_| source_active.as_path()),
                )?;
            } else if !target_has_repo_data {
                let target_export = if active_key.is_some() {
                    target_active.as_path()
                } else {
                    target_file.as_path()
                };
                if let Some(parent) = target_export.parent() {
                    std::fs::create_dir_all(parent)
                        .map_err(|error| super_todo_core::t_args("storage.error.mkdir_failed", &[error.to_string()]))?;
                }
                if let Err(error) = with_db(&state, |db| db.export_snapshot(target_export)) {
                    let _ = std::fs::remove_file(target_export);
                    return Err(super_todo_core::t_args(
                        "storage.error.copy_failed",
                        &[error],
                    ));
                }
                storage::copy_repo_folders(
                    &state.data_dir,
                    &target_data_dir,
                    active_key.as_ref().map(|_| source_active.as_path()),
                )?;
            }
        }

        let old_root = storage::normalize_dir(&state.storage_root);
        storage::migrate_optional_dir(
            &storage::node_dir(&old_root),
            &storage::node_dir(&prepared),
        );
        storage::migrate_optional_dir(
            &storage::updates_dir(&old_root),
            &storage::updates_dir(&prepared),
        );

        let stored = if storage::same_dir(&prepared, &default_root) {
            None
        } else {
            Some(prepared.to_string_lossy().to_string())
        };
        {
            let mut settings = state
                .settings
                .lock()
                .map_err(|_| super_todo_core::t("storage.error.unavailable").to_string())?;
            settings.set_runtime_root(stored)?;
        }
        storage::set_active_runtime_root(prepared);
        Ok(storage_root_view(&state))
    }
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let builder = tauri::Builder::default();
    #[cfg(desktop)]
    let builder = builder.plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
        tray::show_main(app);
    }));
    #[cfg(desktop)]
    let builder = builder.plugin(tauri_plugin_dialog::init());
    builder
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_notification::init())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .setup(|app| {
            let default_data_dir = app
                .path()
                .app_data_dir()
                .map_err(|error| std::io::Error::other(error.to_string()))?;
            let config_dir = app
                .path()
                .app_config_dir()
                .unwrap_or_else(|_| default_data_dir.clone());
            std::fs::create_dir_all(&config_dir)?;
            let mut settings =
                storage::AppSettings::load(storage::AppSettings::config_path(&config_dir));
            #[cfg(desktop)]
            let legacy_root = storage::legacy_runtime_root();
            #[cfg(desktop)]
            storage::migrate_legacy_runtime_root(
                &default_data_dir,
                legacy_root.as_deref(),
                &mut settings,
            )
            .map_err(std::io::Error::other)?;
            if let Err(error) = proxy::configure(&settings.proxy_settings()) {
                eprintln!("[super-todo] invalid proxy settings ignored: {error}");
            }
            #[cfg(desktop)]
            let (storage_root, data_dir) = {
                let default_root = storage::default_runtime_root(&default_data_dir);
                let configured = settings.runtime_root().map(str::to_string);
                let desired = if configured.is_some() {
                    storage::resolve_storage_root(&default_root, configured.as_deref())
                } else {
                    default_root.clone()
                };
                let prepared = storage::prepare_storage_root(&desired)
                    .or_else(|error| {
                        if !storage::same_dir(&desired, &default_root) {
                            storage::prepare_storage_root(&default_root)
                        } else {
                            Err(error)
                        }
                    })
                    .or_else(|_| storage::prepare_storage_root(&default_data_dir))?;
                let data_dir = storage::data_dir(&prepared);
                storage::migrate_legacy_database(
                    &data_dir,
                    &default_data_dir,
                    configured.as_deref().map(Path::new),
                )
                .map_err(std::io::Error::other)?;
                (prepared, data_dir)
            };
            #[cfg(mobile)]
            let (storage_root, data_dir) = {
                std::fs::create_dir_all(&default_data_dir)?;
                (default_data_dir.clone(), default_data_dir.clone())
            };
            #[cfg(desktop)]
            let default_storage_root = storage::default_runtime_root(&default_data_dir);
            #[cfg(mobile)]
            let default_storage_root = default_data_dir.clone();
            storage::set_active_runtime_root(storage_root.clone());
            let mut sync = GithubSyncStore::load_or_default(GithubSyncStore::config_path(&config_dir));
            let (active_db_path, remove_legacy_main) =
                prepare_profile_databases(&data_dir, &mut sync)
                    .map_err(std::io::Error::other)?;
            let mut database = Database::open(&active_db_path)
                .map_err(std::io::Error::other)?;
            migrate_legacy_ai_context(&mut database, &mut settings)
                .map_err(std::io::Error::other)?;
            let database = Arc::new(Mutex::new(database));
            #[cfg(desktop)]
            if let Ok(mut db) = database.lock() {
                if let Err(error) = ai_actions::fail_orphaned_runs(
                    &mut db,
                    &super_todo_core::t("ai.error.interrupted"),
                ) {
                    eprintln!("[super-todo] could not clean up interrupted AI runs: {error}");
                }
            }
            if remove_legacy_main {
                storage::remove_database_files(&storage::db_file(&data_dir));
            }
            let initial_snapshot = database
                .lock()
                .map_err(|_| std::io::Error::other("database lock unavailable"))?
                .snapshot()
                .map_err(std::io::Error::other)?;
            let scheduler = NotificationScheduler::default();

            app.manage(AppState {
                db: database,
                sync: Mutex::new(sync),
                sync_gate: tokio::sync::Mutex::new(()),
                data_dir,
                active_db_path: Mutex::new(active_db_path),
                storage_root,
                default_storage_root,
                fallback_data_dir: default_data_dir,
                settings: Mutex::new(settings),
                sync_conflict: Mutex::new(None),
                app_handle: Some(app.handle().clone()),
                mcp: Mutex::new(McpRuntime {
                    port: 0,
                    cancel: None,
                }),
            });
            #[cfg(desktop)]
            tray::setup(app.handle())?;
            #[cfg(target_os = "macos")]
            notifications::setup_macos();
            #[cfg(target_os = "android")]
            notifications::setup_android_channel(app.handle());
            #[cfg(target_os = "ios")]
            notifications::setup_ios_permission(app.handle());
            scheduler.reschedule(app.handle(), &initial_snapshot);
            app.manage(scheduler);
            app.manage(updater::UpdateProgressState::default());
            #[cfg(desktop)]
            {
                let scheduler_handle = app.handle().clone();
                tauri::async_runtime::spawn(async move {
                    ai_actions::run_scheduler(scheduler_handle).await;
                });
                match ensure_mcp_started(&app.state::<AppState>()) {
                    Ok(port) => {
                        let _ = agent_config::configure_agents(port);
                    }
                    Err(error) => eprintln!("[super-todo] MCP auto-start failed: {error}"),
                }
            }
            Ok(())
        })
        .on_window_event(|window, event| {
            // Closing the window on macOS keeps the app in the menu bar, like
            // minimizing does; Cmd+Q or the tray menu still quits.
            #[cfg(target_os = "macos")]
            if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                if window.label() == "main" {
                    api.prevent_close();
                    tray::hide_main(window.app_handle());
                }
            }
            #[cfg(not(target_os = "macos"))]
            let _ = (window, event);
        })
        .invoke_handler(tauri::generate_handler![
            bootstrap,
            open_external_url,
            external_change_stamp,
            agent_mcp_status,
            agent_mcp_start_and_configure,
            agent_mcp_stop,
            create_todo,
            update_todo,
            toggle_todo,
            delete_todo,
            restore_todo,
            restore_todo_completion,
            clear_completed,
            create_list,
            update_list,
            reorder_lists,
            complete_list,
            delete_list,
            github_sync_get_settings,
            github_sync_save_settings,
            github_sync_select_profile,
            github_sync_create_profile,
            github_sync_delete_profile,
            github_sync_set_profile_pinned,
            github_sync_now,
            github_sync_resolve,
            export_graph_image,
            set_ui_language,
            set_graph_arrow_direction,
            save_graph_state,
            set_graph_fullscreen,
            updater::app_version,
            updater::check_update,
            updater::install_update,
            updater::update_progress,
            updater::relaunch_app,
            storage_get_root,
            storage_save_root,
            storage_choose_root,
            save_task_flow,
            delete_task_flow,
            run_task_flow,
            set_task_progress,
            ai_detect_agents,
            ai_install_agent,
            ai_uninstall_agent,
            ai_open_agent_cli,
            ai_list_agent_models,
            ai_list_models,
            ai_list_all_models,
            ai_get_agent_settings,
            ai_save_agent_settings,
            ai_stop_run,
            ai_rerun_run,
            ai_delete_run,
            ai_clear_finished_runs,
            ai_clear_stopped_runs,
            proxy_get_settings,
            proxy_save_settings,
            proxy_test
        ])
        .build(tauri::generate_context!())
        .expect("error while building Super Todo")
        .run(|app_handle, event| {
            if matches!(event, tauri::RunEvent::Exit) {
                if let Some(state) = app_handle.try_state::<AppState>() {
                    if let Ok(mut runtime) = state.mcp.lock() {
                        if let Some(cancel) = runtime.cancel.take() {
                            cancel.cancel();
                        }
                    }
                }
            }
            #[cfg(target_os = "macos")]
            if let tauri::RunEvent::Reopen {
                has_visible_windows,
                ..
            } = event
            {
                if !has_visible_windows {
                    tray::show_main(app_handle);
                }
            }
            #[cfg(not(target_os = "macos"))]
            let _ = (app_handle, event);
        });
}

#[cfg(test)]
mod export_tests {
    use super::{
        ensure_png_extension, sanitize_export_name, unique_export_path, write_export_png_to_path,
        write_png_to_dirs,
    };
    use std::path::PathBuf;

    #[test]
    fn export_paths_always_end_with_png() {
        assert_eq!(
            ensure_png_extension(PathBuf::from("graph")),
            PathBuf::from("graph.png")
        );
        assert_eq!(
            ensure_png_extension(PathBuf::from("graph.PNG")),
            PathBuf::from("graph.PNG")
        );
        assert_eq!(
            ensure_png_extension(PathBuf::from("my.graph")),
            PathBuf::from("my.graph.png")
        );
    }

    #[test]
    fn export_writes_to_the_chosen_path() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("chosen").with_extension("png");
        let saved = write_export_png_to_path(&target, b"png").unwrap();
        assert_eq!(saved, target.to_string_lossy());
        assert_eq!(std::fs::read(&saved).unwrap(), b"png");
    }

    #[test]
    fn export_names_are_sanitized_and_never_overwrite() {
        assert_eq!(
            sanitize_export_name("依赖图谱/默认项目: 2026?.png"),
            "依赖图谱-默认项目-2026.png"
        );
        assert_eq!(sanitize_export_name("   "), "super-todo-graph.png");
        assert_eq!(sanitize_export_name(".PNG"), "super-todo-graph.png");

        let dir = tempfile::tempdir().unwrap();
        let first = unique_export_path(dir.path(), "graph.png");
        assert_eq!(first.file_name().unwrap(), "graph.png");
        std::fs::write(&first, b"x").unwrap();
        let second = unique_export_path(dir.path(), "graph.png");
        assert_eq!(second.file_name().unwrap(), "graph-2.png");
        std::fs::write(&second, b"x").unwrap();
        let third = unique_export_path(dir.path(), "graph.png");
        assert_eq!(third.file_name().unwrap(), "graph-3.png");
    }

    #[test]
    fn export_writes_into_the_first_usable_directory() {
        let dir = tempfile::tempdir().unwrap();
        // A plain file cannot become a directory, so the first candidate fails.
        let blocked = dir.path().join("blocked");
        std::fs::write(&blocked, b"x").unwrap();
        let unusable = blocked.join("pictures");
        let fallback = dir.path().join("fallback");
        let png = [0x89u8, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 1, 2, 3];
        let saved = write_png_to_dirs(&[unusable, fallback.clone()], "graph.png", &png).unwrap();
        assert!(std::fs::read(&saved).unwrap() == png);
        assert!(saved.starts_with(fallback.to_string_lossy().as_ref()));
        let again = write_png_to_dirs(&[fallback.clone()], "graph.png", &png).unwrap();
        assert!(again.ends_with("graph-2.png"));
    }
}


#[cfg(test)]
mod profile_storage_tests {
    use super::*;
    use super_todo_core::GithubSyncSettingsInput;

    fn add_todo(path: &Path, title: &str) {
        let mut db = Database::open(path).unwrap();
        db.create_todo(CreateTodoInput {
            title: title.to_string(),
            notes: String::new(),
            priority: Default::default(),
            due_date: None,
            risk_date: None,
            external: false,
            list_id: 1,
        })
        .unwrap();
    }

    #[test]
    fn startup_moves_legacy_database_and_profile_caches_into_repo_folders() {
        let dir = tempfile::tempdir().unwrap();
        let data_dir = storage::data_dir(dir.path());
        std::fs::create_dir_all(&data_dir).unwrap();
        let main_db = storage::db_file(&data_dir);
        add_todo(&main_db, "Local legacy");

        let config_path = dir.path().join("github-sync.json");
        let mut sync = GithubSyncStore::new(config_path);
        sync.save_settings(GithubSyncSettingsInput {
            enabled: false,
            token: "ghp_one".into(),
            repository: "acme/one".into(),
            branch: "main".into(),
            path: "one.db.b64".into(),
            name: "One".into(),
        })
        .unwrap();
        let second = sync
            .create_profile(GithubSyncSettingsInput {
                enabled: false,
                token: "ghp_two".into(),
                repository: "acme/two".into(),
                branch: "dev".into(),
                path: "two.db.b64".into(),
                name: "Two".into(),
            })
            .unwrap();
        let second_id = second.active_id.unwrap();
        sync.select_profile("p1").unwrap();

        let second_cache = sync.legacy_profile_cache_path(&second_id);
        std::fs::create_dir_all(second_cache.parent().unwrap()).unwrap();
        add_todo(&second_cache, "From old cache");

        let (active_path, remove_legacy_main) =
            prepare_profile_databases(&data_dir, &mut sync).unwrap();
        assert!(remove_legacy_main);
        storage::remove_database_files(&main_db);
        assert_eq!(
            active_path,
            github::target_db_path(&data_dir, "acme/one|main|one.db.b64")
        );
        let active = Database::open(&active_path).unwrap().snapshot().unwrap();
        assert!(active.todos.iter().any(|todo| todo.title == "Local legacy"));

        let second_path =
            github::target_db_path(&data_dir, "acme/two|dev|two.db.b64");
        let cached = Database::open(&second_path).unwrap().snapshot().unwrap();
        assert!(cached.todos.iter().any(|todo| todo.title == "From old cache"));
        assert!(!second_cache.exists());
        assert!(!main_db.exists());
    }

    #[test]
    fn profile_data_paths_are_isolated_from_local_database() {
        let dir = tempfile::tempdir().unwrap();
        let data_dir = storage::data_dir(dir.path());
        let local = profile_data_path(&data_dir, None);
        let repo = profile_data_path(&data_dir, Some("acme/one|main|super-todo.db.b64"));
        assert_ne!(local, repo);
        assert_eq!(local, storage::db_file(&data_dir));
        assert!(repo.starts_with(data_dir.join("repos")));
    }
    #[test]
    fn legacy_ai_context_migrates_into_database() {
        let dir = tempfile::tempdir().unwrap();
        let config_path = storage::AppSettings::config_path(dir.path());
        std::fs::write(&config_path, r#"{"aiContext":"Be concise."}"#).unwrap();
        let mut settings = storage::AppSettings::load(config_path.clone());
        let db_path = storage::db_file(&storage::data_dir(dir.path()));
        std::fs::create_dir_all(db_path.parent().unwrap()).unwrap();
        let mut db = Database::open(&db_path).unwrap();
        let revision = db.revision().unwrap();

        migrate_legacy_ai_context(&mut db, &mut settings).unwrap();
        assert_eq!(db.ai_context().unwrap(), "Be concise.");
        assert_eq!(db.revision().unwrap(), revision);
        assert!(settings.legacy_ai_context().is_empty());
        assert!(storage::AppSettings::load(config_path.clone())
            .legacy_ai_context()
            .is_empty());

        // An existing database context wins over a stale legacy copy.
        db.set_ai_context("From GitHub backup.".into()).unwrap();
        std::fs::write(&config_path, r#"{"aiContext":"Stale local copy"}"#).unwrap();
        let mut settings = storage::AppSettings::load(config_path);
        migrate_legacy_ai_context(&mut db, &mut settings).unwrap();
        assert_eq!(db.ai_context().unwrap(), "From GitHub backup.");
        assert!(settings.legacy_ai_context().is_empty());
    }
}

