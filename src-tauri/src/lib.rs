use std::path::PathBuf;
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

use super_todo_core::{
    AppSnapshot, CreateListInput, CreateTodoInput, GithubSyncConfigView, GithubSyncResult,
    GithubSyncSettingsInput, RestoreTodoInput, SyncDirection, ToggleTodoResult, UpdateListInput,
    UpdateTodoInput,
};
use tauri::{AppHandle, Manager, State};

mod db;
mod github;
#[cfg(test)]
mod ipc_tests;
mod notifications;
#[cfg(desktop)]
mod tray;
use db::{Database, SyncDecision};
use github::GithubSyncStore;
use notifications::NotificationScheduler;

struct AppState {
    db: Mutex<Database>,
    sync: Mutex<GithubSyncStore>,
    /// Serializes sync operations while allowing local edits during network requests.
    sync_gate: tokio::sync::Mutex<()>,
    data_dir: PathBuf,
    /// Used to refresh OS reminders after a mutation. Absent in mock IPC tests.
    app_handle: Option<AppHandle>,
}

fn with_sync<T>(
    state: &State<'_, AppState>,
    action: impl FnOnce(&mut GithubSyncStore) -> Result<T, String>,
) -> Result<T, String> {
    let mut sync = state
        .sync
        .lock()
        .map_err(|_| "同步设置暂时不可用，请重试".to_string())?;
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
            .map_err(|_| "数据库暂时不可用，请重试".to_string())?;
        db.export_snapshot(&destination)
    };
    if let Err(error) = export_result {
        let _ = std::fs::remove_file(&destination);
        return Err(error);
    }

    let bytes = std::fs::read(&destination).map_err(|error| {
        let _ = std::fs::remove_file(&destination);
        format!("读取数据库快照失败：{error}")
    });
    let _ = std::fs::remove_file(&destination);
    let _ = std::fs::remove_file(destination.with_extension("db-wal"));
    let _ = std::fs::remove_file(destination.with_extension("db-shm"));
    bytes
}

fn with_db<T>(
    state: &State<'_, AppState>,
    action: impl FnOnce(&mut Database) -> Result<T, String>,
) -> Result<T, String> {
    let mut db = state
        .db
        .lock()
        .map_err(|_| "数据库暂时不可用，请重试".to_string())?;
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
        .map_err(|_| "正在同步中，请稍候再保存".to_string())?;
    with_sync(&state, |sync| sync.save_settings(input))
}

/// Compares the local and GitHub revisions before replacing either snapshot.
#[tauri::command]
async fn github_sync_now(state: State<'_, AppState>) -> Result<GithubSyncResult, String> {
    let _gate = state.sync_gate.lock().await;
    let target = with_sync(&state, |sync| sync.sync_target())?;
    let transfer = async {
        let client = github::client()?;
        let mut remote = github::remote_sha(&client, &target).await?;
        // A concurrent writer can win between GET and PUT. Recompare with
        // that version before another attempt instead of reusing its new SHA.
        for attempt in 0..3 {
            if let Some(sha) = remote.as_ref() {
                let (outcome, bytes) = github::download_snapshot(&client, &target, sha).await?;
                let decision = with_db(&state, |db| db.reconcile_backup(&state.data_dir, &bytes))?;
                match decision {
                    SyncDecision::Pull(snapshot) => {
                        return Ok((
                            outcome,
                            bytes.len() as u64,
                            Some(snapshot),
                            SyncDirection::Pulled,
                        ))
                    }
                    SyncDecision::Unchanged => {
                        return Ok((outcome, bytes.len() as u64, None, SyncDirection::Unchanged))
                    }
                    SyncDecision::Upload => {}
                }
            }

            let bytes = snapshot_for_sync(&state)?;
            match github::upload_snapshot(&client, &target, &bytes, remote.as_deref()).await {
                Ok(outcome) => {
                    return Ok((outcome, bytes.len() as u64, None, SyncDirection::Uploaded))
                }
                Err(error) if attempt < 2 => match github::remote_sha(&client, &target).await {
                    Ok(current) if current != remote => remote = current,
                    _ => return Err(error),
                },
                Err(error) => return Err(error),
            }
        }
        Err("GitHub 备份正在被其他设备更新，请重试".to_string())
    }
    .await;

    match transfer {
        Ok((outcome, size_bytes, restored_snapshot, direction)) => {
            let synced_at = now_ms();
            let _ = with_sync(&state, |sync| sync.record_sync_success(&outcome, synced_at));
            // A pull may have replaced the whole database; rebuild reminders.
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

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_notification::init())
        .setup(|app| {
            let data_dir = app
                .path()
                .app_data_dir()
                .map_err(|error| std::io::Error::other(error.to_string()))?;
            std::fs::create_dir_all(&data_dir)?;
            let config_dir = app
                .path()
                .app_config_dir()
                .unwrap_or_else(|_| data_dir.clone());
            std::fs::create_dir_all(&config_dir)?;
            let database =
                Database::open(data_dir.join("super-todo.db")).map_err(std::io::Error::other)?;
            let initial_snapshot = database.snapshot().map_err(std::io::Error::other)?;
            let sync = GithubSyncStore::load_or_default(GithubSyncStore::config_path(&config_dir));
            let scheduler = NotificationScheduler::default();
            app.manage(AppState {
                db: Mutex::new(database),
                sync: Mutex::new(sync),
                sync_gate: tokio::sync::Mutex::new(()),
                data_dir,
                app_handle: Some(app.handle().clone()),
            });
            #[cfg(desktop)]
            tray::setup(app.handle())?;
            #[cfg(target_os = "macos")]
            notifications::setup_macos();
            #[cfg(target_os = "android")]
            notifications::setup_android_channel(app.handle());
            scheduler.reschedule(app.handle(), &initial_snapshot);
            app.manage(scheduler);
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
            create_todo,
            update_todo,
            toggle_todo,
            delete_todo,
            restore_todo,
            clear_completed,
            create_list,
            update_list,
            complete_list,
            delete_list,
            github_sync_get_settings,
            github_sync_save_settings,
            github_sync_now
        ])
        .run(tauri::generate_context!())
        .expect("error while running Super Todo");
}
