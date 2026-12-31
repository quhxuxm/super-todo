//! Desktop auto-update support backed by `tauri-plugin-updater`.
//!
//! The plugin owns manifest parsing and signature verification. This module
//! exposes a small, strongly typed IPC surface to the Dioxus frontend, tracks
//! download progress in a managed state the UI can poll, and saves a verified
//! copy of the installer package in a user-configurable folder.

#[cfg(desktop)]
use std::fs;
#[cfg(desktop)]
use std::io::Write;
#[cfg(desktop)]
use std::path::Path;
use std::path::PathBuf;
use std::sync::Mutex;

use serde::Serialize;
use super_todo_core::t;
#[cfg(desktop)]
use super_todo_core::t_args;
use tauri::{AppHandle, Manager, State};
#[cfg(desktop)]
use tauri_plugin_dialog::DialogExt;
use tauri_plugin_updater::UpdaterExt;

#[cfg(desktop)]
use crate::{proxy, storage};
use crate::AppState;

#[cfg(desktop)]
fn updater_for(
    app: &AppHandle,
) -> Result<tauri_plugin_updater::Updater, tauri_plugin_updater::Error> {
    let mut builder = app.updater_builder();
    if !proxy::enabled() {
        builder = builder.no_proxy();
    } else if let Some(url) = proxy::url() {
        builder = builder.proxy(reqwest::Url::parse(&url)?);
    }
    builder.build()
}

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

/// Folder shown in the update dialog where installer packages are saved.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateDownloadLocation {
    /// Effective folder for the next update download.
    pub dir: String,
    /// Platform default folder, used when no custom folder is configured.
    pub default_dir: String,
    /// Whether the effective folder is a custom user choice.
    pub custom: bool,
}

/// Result of a successful update installation.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateInstallResult {
    /// Verified installer package kept in the configured folder.
    pub saved_path: Option<String>,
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

#[cfg(desktop)]
pub(crate) fn default_update_download_dir(app: &AppHandle) -> PathBuf {
    let paths = app.path();
    paths
        .download_dir()
        .ok()
        .filter(|dir| !dir.as_os_str().is_empty())
        .or_else(|| paths.app_data_dir().ok().map(|dir| dir.join("updates")))
        .unwrap_or_else(|| std::env::temp_dir().join("super-todo-updates"))
}

#[cfg(mobile)]
pub(crate) fn default_update_download_dir(app: &AppHandle) -> PathBuf {
    app.path()
        .app_data_dir()
        .map(|dir| dir.join("updates"))
        .unwrap_or_else(|_| std::env::temp_dir().join("super-todo-updates"))
}

#[cfg(desktop)]
fn update_download_location_view(state: &AppState) -> UpdateDownloadLocation {
    let default_dir = storage::normalize_dir(&state.default_update_download_dir);
    let configured = state.settings.lock().ok().and_then(|settings| {
        settings
            .update_download_dir()
            .map(|dir| storage::normalize_dir(Path::new(dir)))
    });
    let custom = configured.is_some();
    let dir = configured.unwrap_or_else(|| default_dir.clone());
    UpdateDownloadLocation {
        dir: dir.to_string_lossy().to_string(),
        default_dir: default_dir.to_string_lossy().to_string(),
        custom,
    }
}

/// Validates that the folder is absolute, creatable and writable, then
/// normalizes it for display and persistence.
#[cfg(desktop)]
fn prepare_update_download_dir(dir: &Path) -> Result<PathBuf, String> {
    if !dir.is_absolute() {
        return Err(t("update.error.dir_absolute").to_string());
    }
    if dir.exists() && !dir.is_dir() {
        return Err(t_args(
            "update.error.dir_not_directory",
            &[dir.to_string_lossy().to_string()],
        ));
    }
    fs::create_dir_all(dir)
        .map_err(|error| t_args("update.error.dir_create", &[error.to_string()]))?;
    tempfile::Builder::new()
        .prefix(".super-todo-update-")
        .tempfile_in(dir)
        .map(|_| ())
        .map_err(|error| t_args("update.error.dir_not_writable", &[error.to_string()]))?;
    Ok(storage::normalize_dir(dir))
}

/// Decodes `%XX` escapes in a URL path segment without pulling in another
/// dependency. Invalid escapes are kept as-is.
fn percent_decode(input: &str) -> String {
    fn hex(byte: u8) -> Option<u8> {
        match byte {
            b'0'..=b'9' => Some(byte - b'0'),
            b'a'..=b'f' => Some(byte - b'a' + 10),
            b'A'..=b'F' => Some(byte - b'A' + 10),
            _ => None,
        }
    }

    let bytes = input.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%' && index + 2 < bytes.len() {
            if let (Some(high), Some(low)) = (hex(bytes[index + 1]), hex(bytes[index + 2])) {
                decoded.push(high * 16 + low);
                index += 3;
                continue;
            }
        }
        decoded.push(bytes[index]);
        index += 1;
    }
    String::from_utf8_lossy(&decoded).into_owned()
}

/// Keeps the downloaded package inside the chosen folder and strips path
/// separators or characters that are invalid in Windows file names.
fn sanitize_update_file_name(name: &str) -> Option<String> {
    let cleaned: String = name
        .trim()
        .chars()
        .map(|ch| {
            if ch.is_control() || matches!(ch, '/' | '\\' | '<' | '>' | ':' | '"' | '|' | '?' | '*')
            {
                '_'
            } else {
                ch
            }
        })
        .collect();
    let cleaned = cleaned.trim().trim_end_matches(['.', ' ']).trim();
    if cleaned.is_empty() || cleaned == "." || cleaned == ".." {
        return None;
    }
    let mut file_name: String = cleaned.chars().take(180).collect();
    if cfg!(windows) {
        let stem = file_name
            .split('.')
            .next()
            .unwrap_or_default()
            .trim()
            .to_ascii_uppercase();
        let reserved = matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
            || ((stem.starts_with("COM") || stem.starts_with("LPT"))
                && stem.len() == 4
                && stem.as_bytes()[3].is_ascii_digit());
        if reserved {
            file_name.insert(0, '_');
        }
    }
    Some(file_name)
}

fn package_file_name(segment: Option<&str>, version: &str) -> String {
    let decoded = segment.map(percent_decode).unwrap_or_default();
    if let Some(name) = sanitize_update_file_name(&decoded) {
        return name;
    }
    let fallback = format!("super-todo-{version}-update.bin");
    sanitize_update_file_name(&fallback).unwrap_or_else(|| "super-todo-update.bin".to_string())
}

fn update_package_file_name(update: &tauri_plugin_updater::Update) -> String {
    let segment = update
        .download_url
        .path_segments()
        .and_then(|segments| segments.filter(|segment| !segment.is_empty()).last());
    package_file_name(segment, &update.version)
}

/// Writes the verified bytes to a temporary file next to the destination and
/// atomically renames it, so a failed download never leaves a partial package.
#[cfg(desktop)]
fn write_update_package(dir: &Path, file_name: &str, bytes: &[u8]) -> Result<PathBuf, String> {
    let target = dir.join(file_name);
    let result = (|| -> std::io::Result<()> {
        fs::create_dir_all(dir)?;
        let mut temp = tempfile::Builder::new()
            .prefix(".super-todo-update-")
            .tempfile_in(dir)?;
        temp.write_all(bytes)?;
        temp.flush()?;
        let temp_path = temp.into_temp_path();
        if cfg!(windows) && target.exists() {
            fs::remove_file(&target)?;
        }
        temp_path.persist(&target).map_err(|error| error.error)?;
        Ok(())
    })();
    result.map_err(|error| {
        t_args(
            "update.error.save_package",
            &[format!("{}: {}", target.display(), error)],
        )
    })?;
    Ok(target)
}

/// Checks the configured update endpoint. Returns `None` when already current.
#[tauri::command]
#[cfg_attr(mobile, allow(unused_variables))]
pub async fn check_update(app: AppHandle) -> Result<Option<UpdateInfo>, String> {
    #[cfg(mobile)]
    return Err(unsupported());

    #[cfg(desktop)]
    {
        let update = updater_for(&app)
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

/// Returns the folder where update packages are saved and its default.
#[tauri::command]
#[cfg_attr(mobile, allow(unused_variables))]
pub fn update_get_download_location(
    state: State<'_, AppState>,
) -> Result<UpdateDownloadLocation, String> {
    #[cfg(mobile)]
    return Err(unsupported());

    #[cfg(desktop)]
    {
        Ok(update_download_location_view(&state))
    }
}

/// Opens the system folder picker for the update package folder. Returns
/// `None` when the user cancels.
#[tauri::command]
#[cfg_attr(mobile, allow(unused_variables))]
pub async fn update_choose_download_directory(
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<Option<String>, String> {
    #[cfg(mobile)]
    return Err(unsupported());

    #[cfg(desktop)]
    {
        let current = update_download_location_view(&state).dir;
        let mut dialog = app
            .dialog()
            .file()
            .set_title(t("update.download_dir.dialog_title"));
        if Path::new(&current).is_dir() {
            dialog = dialog.set_directory(&current);
        }
        let Some(path) = dialog.blocking_pick_folder() else {
            return Ok(None);
        };
        let path = path
            .into_path()
            .map_err(|_| t("update.error.dir_absolute").to_string())?;
        Ok(Some(path.to_string_lossy().to_string()))
    }
}

/// Validates and persists the update package folder. An empty value resets to
/// the platform default folder.
#[tauri::command]
#[cfg_attr(mobile, allow(unused_variables))]
pub fn update_save_download_location(
    state: State<'_, AppState>,
    dir: Option<String>,
) -> Result<UpdateDownloadLocation, String> {
    #[cfg(mobile)]
    return Err(unsupported());

    #[cfg(desktop)]
    {
        let requested = dir.unwrap_or_default().trim().to_string();
        let default_dir = storage::normalize_dir(&state.default_update_download_dir);
        let stored = if requested.is_empty() {
            None
        } else {
            let prepared = prepare_update_download_dir(Path::new(&requested))?;
            if storage::same_dir(&prepared, &default_dir) {
                None
            } else {
                Some(prepared.to_string_lossy().to_string())
            }
        };
        {
            let mut settings = state
                .settings
                .lock()
                .map_err(|_| t("update.error.settings_unavailable").to_string())?;
            settings.set_update_download_dir(stored)?;
        }
        Ok(update_download_location_view(&state))
    }
}

/// Downloads, verifies, saves and installs the newest release. On Windows the
/// installer exits the app itself; on macOS/Linux the caller should invoke
/// `relaunch_app` afterwards.
#[tauri::command]
#[cfg_attr(mobile, allow(unused_variables))]
pub async fn install_update(
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<UpdateInstallResult, String> {
    #[cfg(mobile)]
    return Err(unsupported());

    #[cfg(desktop)]
    {
        let update = updater_for(&app)
            .map_err(|error| t_args("update.error.init_install", &[error.to_string()]))?
            .check()
            .await
            .map_err(check_failed)?
            .ok_or_else(|| t("update.error.already_latest").to_string())?;
        let file_name = update_package_file_name(&update);
        let configured = {
            let settings = state
                .settings
                .lock()
                .map_err(|_| t("update.error.settings_unavailable").to_string())?;
            settings.update_download_dir().map(str::to_string)
        };
        let target_dir = match configured {
            Some(dir) => PathBuf::from(dir),
            None => state.default_update_download_dir.clone(),
        };
        let target_dir = prepare_update_download_dir(&target_dir)?;

        let progress = app.state::<UpdateProgressState>();
        if let Ok(mut state) = progress.0.lock() {
            *state = DownloadProgress::default();
        }
        let bytes = update
            .download(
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
        let saved_path = write_update_package(&target_dir, &file_name, &bytes)?;
        // `tauri-plugin-updater` has no API for the Windows installer's
        // working directory: `Update::install` extracts the package into
        // `std::env::temp_dir()` (via `tempfile::tempdir()`) and launches it
        // from there. Restricted Windows environments may deny writes or
        // execution from the system temp folder, so scope the temp variables
        // to the configured folder for the duration of the install call.
        const TEMP_VARS: [&str; 3] = ["TMP", "TEMP", "TMPDIR"];
        let originals: Vec<(&str, Option<std::ffi::OsString>)> = TEMP_VARS
            .iter()
            .map(|&name| (name, std::env::var_os(name)))
            .collect();
        for &name in &TEMP_VARS {
            std::env::set_var(name, &target_dir);
        }
        let install_result = update
            .install(&bytes)
            .map_err(|error| t_args("update.error.install", &[error.to_string()]));
        for (name, original) in originals {
            match original {
                Some(value) => std::env::set_var(name, value),
                None => std::env::remove_var(name),
            }
        }
        install_result?;
        Ok(UpdateInstallResult {
            saved_path: Some(saved_path.to_string_lossy().to_string()),
        })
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn package_names_decode_url_segments_and_strip_unsafe_characters() {
        assert_eq!(
            package_file_name(Some("Super%20Todo_0.2.0_x64-setup.exe"), "0.2.0"),
            "Super Todo_0.2.0_x64-setup.exe"
        );
        assert_eq!(
            package_file_name(Some("..%2F..%2Fevil.exe"), "0.2.0"),
            ".._.._evil.exe"
        );
        assert_eq!(
            package_file_name(Some(".."), "0.2.0"),
            "super-todo-0.2.0-update.bin"
        );
        assert_eq!(
            package_file_name(None, "0.2.0"),
            "super-todo-0.2.0-update.bin"
        );
        assert_eq!(
            package_file_name(None, "../0.2.0"),
            "super-todo-.._0.2.0-update.bin"
        );
    }

    #[test]
    fn prepares_download_dir_and_rejects_invalid_targets() {
        let root = tempfile::tempdir().unwrap();
        let nested = root.path().join("updates").join("packages");
        let prepared = prepare_update_download_dir(&nested).unwrap();
        assert!(prepared.is_dir());
        assert!(prepare_update_download_dir(Path::new("relative/updates")).is_err());

        let file = root.path().join("not-a-folder");
        fs::write(&file, b"x").unwrap();
        assert!(prepare_update_download_dir(&file).is_err());
    }

    #[test]
    fn writes_and_overwrites_the_update_package_atomically() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path().join("packages");
        let first = write_update_package(&dir, "Super Todo_0.2.0.exe", b"first").unwrap();
        assert_eq!(first, dir.join("Super Todo_0.2.0.exe"));
        assert_eq!(fs::read(&first).unwrap(), b"first");

        let second = write_update_package(&dir, "Super Todo_0.2.0.exe", b"second").unwrap();
        assert_eq!(second, first);
        assert_eq!(fs::read(&second).unwrap(), b"second");
        let entries: Vec<_> = fs::read_dir(&dir).unwrap().collect();
        assert_eq!(entries.len(), 1);
    }
}
