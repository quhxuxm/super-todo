//! Desktop auto-update support backed by `tauri-plugin-updater`.
//!
//! The plugin owns manifest parsing and signature verification. This module
//! exposes a small, strongly typed IPC surface to the Dioxus frontend and
//! tracks download progress in a managed state the UI can poll.

use std::sync::Mutex;

use serde::Serialize;
use super_todo_core::t;
#[cfg(desktop)]
use super_todo_core::t_args;
use tauri::{AppHandle, State};
#[cfg(desktop)]
use tauri::Manager;
use tauri_plugin_updater::UpdaterExt;

/// Update metadata shown in the update dialog.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateInfo {
    /// Version announced by the update manifest.
    pub version: String,
    /// Release notes, when the manifest provides them.
    pub body: Option<String>,
    /// Publish date in RFC 3339 form, when available.
    pub date: Option<String>,
}

/// Download progress snapshot returned to the frontend.
#[derive(Debug, Clone, Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct DownloadProgress {
    /// Bytes downloaded so far.
    pub downloaded: usize,
    /// Total bytes when the server announced a content length.
    pub total: Option<u64>,
}

/// Managed state holding the latest download progress.
#[derive(Debug, Default)]
pub struct UpdateProgressState(pub Mutex<DownloadProgress>);

#[cfg(mobile)]
fn unsupported() -> String {
    t("update.error.mobile").to_string()
}

/// Version of the running app, used by the update dialog.
#[tauri::command]
pub fn app_version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

#[cfg(desktop)]
fn check_failed(error: tauri_plugin_updater::Error) -> String {
    match error {
        tauri_plugin_updater::Error::ReleaseNotFound => t("update.error.no_release").to_string(),
        other => t_args("update.error.check", &[other.to_string()]),
    }
}

/// Checks the configured update endpoint. Returns `None` when already current.
#[tauri::command]
#[cfg_attr(mobile, allow(unused_variables))]
pub async fn check_update(app: AppHandle) -> Result<Option<UpdateInfo>, String> {
    #[cfg(mobile)]
    return Err(unsupported());

    #[cfg(desktop)]
    {
        let update = app
            .updater()
            .map_err(|error| t_args("update.error.init_check", &[error.to_string()]))?
            .check()
            .await
            .map_err(check_failed)?;
        Ok(update.map(|update| UpdateInfo {
            version: update.version.clone(),
            body: update.body.clone(),
            date: update.date.map(|date| date.to_string()),
        }))
    }
}

/// Downloads, verifies and installs the newest release. On Windows the
/// installer exits the app itself; on macOS/Linux the caller should invoke
/// `relaunch_app` afterwards.
#[tauri::command]
#[cfg_attr(mobile, allow(unused_variables))]
pub async fn install_update(app: AppHandle) -> Result<(), String> {
    #[cfg(mobile)]
    return Err(unsupported());

    #[cfg(desktop)]
    {
        let update = app
            .updater()
            .map_err(|error| t_args("update.error.init_install", &[error.to_string()]))?
            .check()
            .await
            .map_err(check_failed)?
            .ok_or_else(|| t("update.error.already_latest").to_string())?;

        let progress = app.state::<UpdateProgressState>();
        if let Ok(mut state) = progress.0.lock() {
            *state = DownloadProgress::default();
        }
        update
            .download_and_install(
                |chunk, total| {
                    if let Ok(mut state) = progress.0.lock() {
                        state.downloaded += chunk;
                        state.total = total;
                    }
                },
                || {},
            )
            .await
            .map_err(|error| t_args("update.error.install", &[error.to_string()]))?;
        Ok(())
    }
}

/// Returns the latest download progress. The UI polls this while installing.
#[tauri::command]
pub fn update_progress(state: State<'_, UpdateProgressState>) -> DownloadProgress {
    state
        .0
        .lock()
        .map(|progress| progress.clone())
        .unwrap_or_default()
}

/// Restarts the app so a newly installed macOS/Linux update takes effect.
#[tauri::command]
pub fn relaunch_app(app: AppHandle) {
    app.restart();
}
