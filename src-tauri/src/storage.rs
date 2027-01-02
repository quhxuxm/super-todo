//! Persistent application settings and the SQLite storage location.
//!
//! The selected folder is stored in the platform config directory and read
//! before the database is opened. Moving the folder exports a consistent
//! snapshot there, so the next launch starts with the current data.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

use serde::{Deserialize, Serialize};
use super_todo_core::{t, t_args};

use crate::proxy::{self, ProxySettings};

pub const DB_FILE_NAME: &str = "super-todo.db";
pub const DATA_DIR_NAME: &str = "data";
pub const NODE_DIR_NAME: &str = "node";
pub const UPDATES_DIR_NAME: &str = "updates";
const SETTINGS_FILE_NAME: &str = "app-settings.json";

static ACTIVE_RUNTIME_ROOT: OnceLock<Mutex<Option<PathBuf>>> = OnceLock::new();

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct StoredSettings {
    /// Unified root directory for database, portable Node.js and updates.
    #[serde(default)]
    runtime_root: Option<String>,
    /// Legacy standalone SQLite folder; read once and mapped to `runtime_root`.
    #[serde(default)]
    sqlite_dir: Option<String>,
    /// Legacy standalone update folder; ignored by the unified layout.
    #[serde(default)]
    update_download_dir: Option<String>,
    #[serde(default)]
    ai_agent_enabled: Option<bool>,
    #[serde(default)]
    ai_agent: Option<String>,
    #[serde(default)]
    ai_agent_model: Option<String>,
    /// Legacy command template from earlier builds; migrated into `ai_agent`.
    #[serde(default)]
    ai_agent_command: Option<String>,
    /// Extra context prepended to every AI agent execution prompt.
    #[serde(default)]
    ai_context: Option<String>,
    /// Application-level HTTP / SOCKS5 proxy.
    #[serde(default)]
    proxy: Option<ProxySettings>,
    /// Per-target last synced GitHub SHA and local revision. Kept local so a
    /// device can tell whether only one side changed without extra repo files.
    #[serde(default)]
    sync_baselines: std::collections::HashMap<String, SyncBaseline>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncBaseline {
    pub sha: String,
    pub revision: i64,
}

/// Installed AI agent discovered on this machine.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentInfo {
    pub id: String,
    pub name: String,
    pub available: bool,
    pub path: Option<String>,
    /// ACP launch command shown when this agent is selected.
    pub launch_command: String,
    /// Interactive CLI command for finishing setup or authentication.
    pub cli_command: Option<String>,
    /// Optional copyable install command.
    pub install_command: Option<String>,
    /// Optional uninstall command for packages installed by this app.
    pub uninstall_command: Option<String>,
    /// Setup guidance (bilingual, chosen by the frontend locale).
    pub setup_zh: String,
    pub setup_en: String,
    /// Official ACP documentation URL.
    pub docs_url: String,
    /// True when a separate ACP adapter package is required.
    pub adapter: bool,
}

/// A model option offered by an installed AI agent.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelOption {
    pub id: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub credits: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct AgentModels {
    #[serde(default)]
    pub models: Vec<ModelOption>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(default)]
    pub needs_auth: bool,
}

/// Settings for automatic execution of task AI actions with an installed
/// agent. An empty `agent` means "auto-select the first available agent".
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AiAgentSettings {
    #[serde(default = "default_enabled")]
    pub enabled: bool,
    #[serde(default)]
    pub agent: String,
    #[serde(default)]
    pub model: String,
    /// Extra context included in every prompt sent to an AI agent.
    #[serde(default)]
    pub ai_context: String,
}

fn default_enabled() -> bool {
    true
}

impl Default for AiAgentSettings {
    fn default() -> Self {
        Self {
            enabled: true,
            agent: String::new(),
            model: String::new(),
            ai_context: String::new(),
        }
    }
}

fn legacy_agent_from_command(command: &str) -> String {
    let lower = command.to_ascii_lowercase();
    if lower.contains("opencode") {
        "opencode".into()
    } else if lower.contains("workbuddy") || lower.contains("codebuddy") || lower.contains("cbc") {
        "workbuddy".into()
    } else if lower.contains("codex") {
        "codex".into()
    } else {
        String::new()
    }
}

/// Unified storage root returned to the settings dialog.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StorageRootView {
    /// Root directory selected for the next launch.
    pub root: String,
    /// Default root: the app installation directory for desktop builds.
    pub default_root: String,
    /// Root directory used by the currently running process.
    pub current_root: String,
    /// Derived SQLite folder (`root/data`).
    pub data_dir: String,
    /// Full database file path inside `root/data`.
    pub db_path: String,
    /// Derived portable Node.js folder (`root/node`).
    pub node_dir: String,
    /// Derived auto-update package folder (`root/updates`).
    pub updates_dir: String,
    /// SQLite folder used by the currently running process.
    pub current_data_dir: String,
    /// Whether the selected database folder differs from the running one.
    pub restart_required: bool,
    /// Whether the selected root differs from the default root.
    pub custom: bool,
}

pub struct AppSettings {
    path: PathBuf,
    runtime_root: Option<String>,
    ai_agent_enabled: bool,
    ai_agent: String,
    ai_agent_model: String,
    ai_context: String,
    proxy: ProxySettings,
    sync_baselines: std::collections::HashMap<String, SyncBaseline>,
}

impl AppSettings {
    pub fn config_path(config_dir: &Path) -> PathBuf {
        config_dir.join(SETTINGS_FILE_NAME)
    }

    /// Reads the settings file, falling back to defaults when missing or
    /// unreadable so a damaged file never prevents the app from starting.
    pub fn load(path: PathBuf) -> Self {
        let stored = fs::read_to_string(&path)
            .ok()
            .and_then(|raw| serde_json::from_str::<StoredSettings>(&raw).ok())
            .unwrap_or_default();
        let runtime_root = stored
            .runtime_root
            .or(stored.sqlite_dir)
            .map(|dir| dir.trim().to_string())
            .filter(|dir| !dir.is_empty());
        let legacy_agent = stored
            .ai_agent_command
            .as_deref()
            .map(legacy_agent_from_command)
            .unwrap_or_default();
        let ai_agent = stored
            .ai_agent
            .map(|agent| agent.trim().to_ascii_lowercase())
            .filter(|agent| !agent.is_empty())
            .unwrap_or(legacy_agent);
        Self {
            path,
            runtime_root,
            ai_agent_enabled: stored.ai_agent_enabled.unwrap_or(true),
            ai_agent,
            ai_agent_model: stored
                .ai_agent_model
                .map(|model| model.trim().to_string())
                .filter(|model| !model.is_empty())
                .unwrap_or_default(),
            ai_context: stored.ai_context.unwrap_or_default().trim().to_string(),
            proxy: stored.proxy.unwrap_or_default(),
            sync_baselines: stored.sync_baselines,
        }
    }

    pub fn runtime_root(&self) -> Option<&str> {
        self.runtime_root.as_deref()
    }

    pub fn ai_agent_settings(&self) -> AiAgentSettings {
        AiAgentSettings {
            enabled: self.ai_agent_enabled,
            agent: self.ai_agent.clone(),
            model: self.ai_agent_model.clone(),
            ai_context: String::new(),
        }
    }

    /// Legacy general context saved before it was moved into SQLite. Read once
    /// at startup to migrate existing installs into the active database.
    pub fn legacy_ai_context(&self) -> &str {
        self.ai_context.as_str()
    }

    pub fn clear_legacy_ai_context(&mut self) -> Result<(), String> {
        let previous = std::mem::take(&mut self.ai_context);
        if previous.is_empty() {
            return Ok(());
        }
        if let Err(error) = self.persist() {
            self.ai_context = previous;
            return Err(error);
        }
        Ok(())
    }

    pub fn proxy_settings(&self) -> ProxySettings {
        self.proxy.clone()
    }

    pub fn sync_baseline(&self, target_key: &str) -> Option<&SyncBaseline> {
        self.sync_baselines.get(target_key)
    }

    pub fn set_sync_baseline(
        &mut self,
        target_key: &str,
        sha: String,
        revision: i64,
    ) -> Result<(), String> {
        self.sync_baselines
            .insert(target_key.to_string(), SyncBaseline { sha, revision });
        self.persist()
    }

    pub fn set_proxy_settings(&mut self, settings: ProxySettings) -> Result<ProxySettings, String> {
        let normalized = ProxySettings {
            enabled: settings.enabled,
            scheme: settings.scheme.trim().to_ascii_lowercase(),
            host: settings.host.trim().to_string(),
            port: settings.port,
            username: settings.username.trim().to_string(),
            password: settings.password.clone(),
        };
        normalized.url()?;
        let previous = std::mem::replace(&mut self.proxy, normalized.clone());
        if let Err(error) = self.persist() {
            self.proxy = previous;
            return Err(error);
        }
        proxy::configure(&normalized)?;
        Ok(normalized)
    }

    pub fn set_ai_agent_settings(&mut self, settings: AiAgentSettings) -> Result<(), String> {
        let agent = settings.agent.trim().to_ascii_lowercase();
        #[cfg(desktop)]
        let valid_agent = agent.is_empty() || crate::acp::spec(&agent).is_some();
        #[cfg(mobile)]
        let valid_agent = matches!(agent.as_str(), "" | "codex" | "opencode" | "workbuddy");
        if !valid_agent {
            return Err(t("ai.error.invalid_agent").to_string());
        }
        let previous_enabled = self.ai_agent_enabled;
        let previous_agent = self.ai_agent.clone();
        let previous_model = self.ai_agent_model.clone();
        self.ai_agent_enabled = settings.enabled;
        self.ai_agent = agent;
        self.ai_agent_model = settings.model.trim().to_string();
        if let Err(error) = self.persist() {
            self.ai_agent_enabled = previous_enabled;
            self.ai_agent = previous_agent;
            self.ai_agent_model = previous_model;
            return Err(error);
        }
        Ok(())
    }

    pub fn set_runtime_root(&mut self, root: Option<String>) -> Result<(), String> {
        let previous = self.runtime_root.clone();
        self.runtime_root = root;
        if let Err(error) = self.persist_with_key("storage.error.settings_write_failed") {
            self.runtime_root = previous;
            return Err(error);
        }
        Ok(())
    }

    fn persist(&self) -> Result<(), String> {
        self.persist_with_key("storage.error.settings_write_failed")
    }

    fn persist_with_key(&self, error_key: &'static str) -> Result<(), String> {
        if let Some(parent) = self.path.parent() {
            fs::create_dir_all(parent)
                .map_err(|error| t_args(error_key, &[error.to_string()]))?;
        }
        let payload = serde_json::to_vec_pretty(&StoredSettings {
            runtime_root: self.runtime_root.clone(),
            sqlite_dir: None,
            update_download_dir: None,
            ai_agent_enabled: Some(self.ai_agent_enabled),
            ai_agent: Some(self.ai_agent.clone()),
            ai_agent_model: Some(self.ai_agent_model.clone()),
            ai_agent_command: None,
            ai_context: Some(self.ai_context.clone()),
            proxy: Some(self.proxy.clone()),
            sync_baselines: self.sync_baselines.clone(),
        })
        .map_err(|error| t_args(error_key, &[error.to_string()]))?;
        let temp_path = self.path.with_extension("json.tmp");
        fs::write(&temp_path, payload)
            .map_err(|error| t_args(error_key, &[error.to_string()]))?;

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&temp_path, fs::Permissions::from_mode(0o600)).map_err(|error| {
                let _ = fs::remove_file(&temp_path);
                t_args(error_key, &[error.to_string()])
            })?;
        }

        match fs::rename(&temp_path, &self.path) {
            Ok(()) => Ok(()),
            Err(error) => {
                // Windows cannot rename over an existing file; replace it
                // explicitly there. On Unix the rename is atomic.
                if cfg!(windows) && self.path.exists() {
                    let _ = fs::remove_file(&self.path);
                    fs::rename(&temp_path, &self.path).map_err(|error| {
                        let _ = fs::remove_file(&temp_path);
                        t_args(error_key, &[error.to_string()])
                    })
                } else {
                    let _ = fs::remove_file(&temp_path);
                    Err(t_args(error_key, &[error.to_string()]))
                }
            }
        }
    }
}

pub fn db_file(dir: &Path) -> PathBuf {
    dir.join(DB_FILE_NAME)
}

/// True when the file starts with the SQLite header, so pointing the app at
/// an unrelated existing file is rejected before saving the setting.
pub fn is_sqlite_file(path: &Path) -> bool {
    use std::io::Read;
    let Ok(mut file) = fs::File::open(path) else {
        return false;
    };
    let mut header = [0u8; 16];
    file.read_exact(&mut header).is_ok() && &header == b"SQLite format 3\0"
}

/// `std::fs::canonicalize` returns `\\?\`-prefixed NT paths on Windows. They
/// are valid for file APIs but look wrong in the UI and are also persisted to
/// settings, so strip the verbatim prefix back to a normal Win32 path.
#[cfg(any(windows, test))]
fn strip_verbatim_prefix(path: &Path) -> PathBuf {
    let text = path.to_string_lossy();
    if let Some(rest) = text.strip_prefix(r"\\?\UNC\") {
        PathBuf::from(format!(r"\\{rest}"))
    } else if let Some(rest) = text.strip_prefix(r"\\?\") {
        PathBuf::from(rest)
    } else {
        path.to_path_buf()
    }
}

pub fn normalize_dir(dir: &Path) -> PathBuf {
    let canonical = fs::canonicalize(dir).unwrap_or_else(|_| dir.to_path_buf());
    #[cfg(windows)]
    {
        strip_verbatim_prefix(&canonical)
    }
    #[cfg(not(windows))]
    {
        canonical
    }
}

pub fn same_dir(left: &Path, right: &Path) -> bool {
    normalize_dir(left) == normalize_dir(right)
}

/// Default unified root: the writable platform app-data directory.
///
/// The executable directory cannot hold persistent data: Linux system packages
/// install into `/usr/bin` (read-only), and macOS updates replace the whole
/// `.app` bundle, deleting anything stored inside it.
pub fn default_runtime_root(fallback: &Path) -> PathBuf {
    normalize_dir(fallback)
}

/// Legacy unified root used by versions that stored data next to the running
/// executable.
pub fn legacy_runtime_root() -> Option<PathBuf> {
    std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(Path::to_path_buf))
        .filter(|dir| dir.is_dir())
}

/// Copies data and node folders from the legacy executable-directory root into
/// the new default root once, so upgrading does not lose the local database.
pub fn migrate_legacy_runtime_root(
    target_root: &Path,
    legacy_root: Option<&Path>,
    settings: &mut AppSettings,
) -> Result<(), String> {
    let Some(legacy_root) = legacy_root else {
        return Ok(());
    };
    let legacy_root = normalize_dir(legacy_root);
    let target_root = normalize_dir(target_root);
    if same_dir(&legacy_root, &target_root) {
        return Ok(());
    }
    let explicitly_set_to_legacy = settings
        .runtime_root()
        .is_some_and(|configured| same_dir(Path::new(configured), &legacy_root));
    if explicitly_set_to_legacy {
        settings.set_runtime_root(None)?;
    } else if settings.runtime_root().is_some() {
        return Ok(());
    }
    for folder in [DATA_DIR_NAME, NODE_DIR_NAME] {
        let source = legacy_root.join(folder);
        let destination = target_root.join(folder);
        if !source.is_dir() {
            continue;
        }
        fs::create_dir_all(&target_root).map_err(|error| {
            t_args("storage.error.mkdir_failed", &[error.to_string()])
        })?;
        copy_missing_entries(&source, &destination)
            .map_err(|error| t_args("storage.error.migrate_failed", &[error.to_string()]))?;
        let _ = fs::remove_dir_all(&source);
    }
    Ok(())
}

fn copy_missing_entries(from: &Path, to: &Path) -> std::io::Result<()> {
    fs::create_dir_all(to)?;
    for entry in fs::read_dir(from)? {
        let entry = entry?;
        let source = entry.path();
        let destination = to.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            copy_missing_entries(&source, &destination)?;
        } else if !destination.exists() {
            fs::copy(&source, &destination)?;
        }
    }
    Ok(())
}

pub fn data_dir(root: &Path) -> PathBuf {
    root.join(DATA_DIR_NAME)
}

pub fn node_dir(root: &Path) -> PathBuf {
    root.join(NODE_DIR_NAME)
}

pub fn updates_dir(root: &Path) -> PathBuf {
    root.join(UPDATES_DIR_NAME)
}

/// Resolves the selected unified root. Missing or relative values fall back to
/// the default root.
pub fn resolve_storage_root(default_root: &Path, configured: Option<&str>) -> PathBuf {
    let Some(configured) = configured.map(str::trim).filter(|value| !value.is_empty()) else {
        return normalize_dir(default_root);
    };
    let candidate = PathBuf::from(configured);
    if !candidate.is_absolute() {
        return normalize_dir(default_root);
    }
    if fs::create_dir_all(&candidate).is_err() {
        return normalize_dir(default_root);
    }
    normalize_dir(&candidate)
}

/// Validates that a root is absolute, creatable and writable, then returns its
/// normalized path with the required `data` subfolder created.
pub fn prepare_storage_root(root: &Path) -> Result<PathBuf, String> {
    if !root.is_absolute() {
        return Err(t("storage.error.absolute").to_string());
    }
    if root.exists() && !root.is_dir() {
        return Err(t_args(
            "storage.error.not_directory",
            &[root.to_string_lossy().to_string()],
        ));
    }
    let data = data_dir(root);
    fs::create_dir_all(&data).map_err(|error| {
        t_args("storage.error.mkdir_failed", &[error.to_string()])
    })?;
    tempfile::Builder::new()
        .prefix(".super-todo-storage-")
        .tempfile_in(&data)
        .map(|_| ())
        .map_err(|error| t_args("storage.error.not_writable", &[error.to_string()]))?;
    Ok(normalize_dir(root))
}

/// Records the root used by the running process so subsystems without direct
/// access to `AppState` (such as ACP portable Node discovery) can find it.
pub fn set_active_runtime_root(root: PathBuf) {
    let lock = ACTIVE_RUNTIME_ROOT.get_or_init(|| Mutex::new(None));
    if let Ok(mut current) = lock.lock() {
        *current = Some(root);
    }
}

pub fn active_runtime_root() -> Option<PathBuf> {
    ACTIVE_RUNTIME_ROOT
        .get()
        .and_then(|lock| lock.lock().ok())
        .and_then(|current| current.clone())
}

/// Copies a legacy database into `target_data_dir` when the target has no
/// database yet. The default legacy database lives directly in the old app
/// data folder; an old custom `sqlite_dir` may also contain it at its root.
pub fn migrate_legacy_database(
    target_data_dir: &Path,
    old_default_data_dir: &Path,
    legacy_root: Option<&Path>,
) -> Result<(), String> {
    let target = db_file(target_data_dir);
    if target.exists() {
        return Ok(());
    }
    let candidates = [
        legacy_root.map(db_file),
        Some(db_file(old_default_data_dir)),
    ];
    for candidate in candidates.into_iter().flatten() {
        if !candidate.is_file() || !is_sqlite_file(&candidate) {
            continue;
        }
        if candidate.parent().is_some_and(|parent| same_dir(parent, target_data_dir)) {
            continue;
        }
        fs::create_dir_all(target_data_dir).map_err(|error| {
            t_args("storage.error.mkdir_failed", &[error.to_string()])
        })?;
        fs::copy(&candidate, &target).map_err(|error| {
            t_args("storage.error.copy_failed", &[error.to_string()])
        })?;
        for suffix in ["-wal", "-shm"] {
            let sidecar = PathBuf::from(format!("{}{suffix}", candidate.to_string_lossy()));
            if sidecar.is_file() {
                let target_sidecar =
                    PathBuf::from(format!("{}{suffix}", target.to_string_lossy()));
                let _ = fs::copy(sidecar, target_sidecar);
            }
        }
        return Ok(());
    }
    Ok(())
}

fn copy_dir_recursive(from: &Path, to: &Path) -> std::io::Result<()> {
    fs::create_dir_all(to)?;
    for entry in fs::read_dir(from)? {
        let entry = entry?;
        let source = entry.path();
        let destination = to.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            copy_dir_recursive(&source, &destination)?;
        } else {
            fs::copy(&source, &destination)?;
        }
    }
    Ok(())
}

fn is_database_family(path: &Path, database: &Path) -> bool {
    if path == database {
        return true;
    }
    let path = path.to_string_lossy();
    let database = database.to_string_lossy();
    path == format!("{database}-wal") || path == format!("{database}-shm")
}

fn copy_dir_recursive_except(
    from: &Path,
    to: &Path,
    skip_database: Option<&Path>,
) -> std::io::Result<()> {
    fs::create_dir_all(to)?;
    for entry in fs::read_dir(from)? {
        let entry = entry?;
        let source = entry.path();
        if skip_database.is_some_and(|skip| is_database_family(&source, skip)) {
            continue;
        }
        let destination = to.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            copy_dir_recursive_except(&source, &destination, skip_database)?;
        } else {
            fs::copy(&source, &destination)?;
        }
    }
    Ok(())
}

pub fn has_repo_database(data_dir: &Path) -> bool {
    let Ok(entries) = fs::read_dir(data_dir.join("repos")) else {
        return false;
    };
    entries.filter_map(Result::ok).any(|entry| {
        entry.file_type().map(|kind| kind.is_dir()).unwrap_or(false)
            && entry.path().join(DB_FILE_NAME).is_file()
    })
}

pub fn remove_database_files(path: &Path) {
    let _ = fs::remove_file(path);
    let base = path.to_string_lossy();
    let _ = fs::remove_file(format!("{base}-wal"));
    let _ = fs::remove_file(format!("{base}-shm"));
}

/// Copies repository data folders when moving to a new storage root. The live
/// database is exported separately, so its open WAL files are skipped here.
pub fn copy_repo_folders(
    from_data_dir: &Path,
    to_data_dir: &Path,
    skip_database: Option<&Path>,
) -> Result<(), String> {
    let from = from_data_dir.join("repos");
    if !from.is_dir() {
        return Ok(());
    }
    let to = to_data_dir.join("repos");
    fs::create_dir_all(&to)
        .map_err(|error| t_args("storage.error.copy_failed", &[error.to_string()]))?;
    for entry in fs::read_dir(&from)
        .map_err(|error| t_args("storage.error.copy_failed", &[error.to_string()]))?
    {
        let entry =
            entry.map_err(|error| t_args("storage.error.copy_failed", &[error.to_string()]))?;
        let source = entry.path();
        let destination = to.join(entry.file_name());
        let result = if entry.file_type().map(|kind| kind.is_dir()).unwrap_or(false) {
            copy_dir_recursive_except(&source, &destination, skip_database)
        } else {
            fs::copy(&source, &destination).map(|_| ())
        };
        result.map_err(|error| t_args("storage.error.copy_failed", &[error.to_string()]))?;
    }
    Ok(())
}

/// Best-effort move of an existing subdirectory (portable Node.js or update
/// packages) when the unified root changes.
pub fn migrate_optional_dir(from: &Path, to: &Path) {
    if same_dir(from, to) || !from.is_dir() || to.exists() {
        return;
    }
    if let Some(parent) = to.parent() {
        if fs::create_dir_all(parent).is_err() {
            return;
        }
    }
    if fs::rename(from, to).is_err() && copy_dir_recursive(from, to).is_ok() {
        let _ = fs::remove_dir_all(from);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strips_windows_verbatim_path_prefix() {
        assert_eq!(
            strip_verbatim_prefix(Path::new(
                r"\\?\C:\Users\quh\AppData\Roaming\com.supertodo.desktop"
            )),
            Path::new(r"C:\Users\quh\AppData\Roaming\com.supertodo.desktop")
        );
        assert_eq!(
            strip_verbatim_prefix(Path::new(r"\\?\UNC\server\share\data")),
            Path::new(r"\\server\share\data")
        );
        assert_eq!(
            strip_verbatim_prefix(Path::new(r"C:\normal\path")),
            Path::new(r"C:\normal\path")
        );
    }

    #[test]
    fn falls_back_to_default_for_missing_or_relative_settings() {
        let dir = tempfile::tempdir().unwrap();
        let default = dir.path().join("default");
        fs::create_dir_all(&default).unwrap();
        assert_eq!(resolve_storage_root(&default, None), normalize_dir(&default));
        assert_eq!(
            resolve_storage_root(&default, Some("relative/path")),
            normalize_dir(&default)
        );
        let custom = dir.path().join("custom");
        assert_eq!(
            resolve_storage_root(&default, Some(custom.to_string_lossy().as_ref())),
            normalize_dir(&custom)
        );
        assert!(custom.is_dir());
    }

    #[test]
    fn persists_and_reloads_the_runtime_root_and_migrates_legacy_sqlite_dir() {
        let dir = tempfile::tempdir().unwrap();
        let path = AppSettings::config_path(dir.path());
        let mut settings = AppSettings::load(path.clone());
        assert_eq!(settings.runtime_root(), None);

        let custom = dir.path().join("runtime").to_string_lossy().to_string();
        settings.set_runtime_root(Some(custom.clone())).unwrap();
        let reloaded = AppSettings::load(path.clone());
        assert_eq!(reloaded.runtime_root(), Some(custom.as_str()));

        settings.set_runtime_root(None).unwrap();
        let reset = AppSettings::load(path.clone());
        assert_eq!(reset.runtime_root(), None);

        let legacy_path = dir.path().join("legacy-root.json");
        fs::write(&legacy_path, r#"{"sqliteDir":"/tmp/legacy-data"}"#).unwrap();
        let legacy = AppSettings::load(legacy_path);
        assert_eq!(legacy.runtime_root(), Some("/tmp/legacy-data"));
    }

    #[test]
    fn derives_unified_subdirectories_and_migrates_legacy_database() {
        let dir = tempfile::tempdir().unwrap();
        let old_data = dir.path().join("old-app-data");
        fs::create_dir_all(&old_data).unwrap();
        fs::write(db_file(&old_data), b"SQLite format 3\0legacy").unwrap();
        let root = prepare_storage_root(&dir.path().join("runtime")).unwrap();
        assert!(data_dir(&root).is_dir());
        assert_eq!(node_dir(&root), root.join("node"));
        assert_eq!(updates_dir(&root), root.join("updates"));
        migrate_legacy_database(&data_dir(&root), &old_data, None).unwrap();
        assert_eq!(
            fs::read(db_file(&data_dir(&root))).unwrap(),
            b"SQLite format 3\0legacy"
        );
    }

    #[test]
    fn persists_ai_agent_choice_and_migrates_legacy_command() {
        let dir = tempfile::tempdir().unwrap();
        let path = AppSettings::config_path(dir.path());
        let mut settings = AppSettings::load(path.clone());
        assert_eq!(
            settings.ai_agent_settings(),
            AiAgentSettings {
                enabled: true,
                agent: String::new(),
                model: String::new(),
                ai_context: String::new()
            }
        );

        assert!(settings
            .set_ai_agent_settings(AiAgentSettings {
                enabled: true,
                agent: "unknown".into(),
                model: String::new(),
                ai_context: String::new(),
            })
            .is_err());
        let saved = AiAgentSettings {
            enabled: true,
            agent: "opencode".into(),
            model: "anthropic/claude-sonnet-4".into(),
            ai_context: String::new(),
        };
        settings.set_ai_agent_settings(saved.clone()).unwrap();
        let reloaded = AppSettings::load(path);
        assert_eq!(reloaded.ai_agent_settings(), saved);

        // Legacy general context is exposed for one-time migration into SQLite.
        let legacy_path = dir.path().join("legacy-context.json");
        std::fs::write(
            &legacy_path,
            r#"{"aiContext":"Always answer in Chinese."}"#,
        )
        .unwrap();
        let mut legacy = AppSettings::load(legacy_path.clone());
        assert_eq!(legacy.legacy_ai_context(), "Always answer in Chinese.");
        legacy.clear_legacy_ai_context().unwrap();
        assert!(AppSettings::load(legacy_path).legacy_ai_context().is_empty());

        // Old settings stored a shell command template instead of an agent id.
        let legacy_path = dir.path().join("legacy.json");
        std::fs::write(
            &legacy_path,
            r#"{"sqliteDir":null,"aiAgentEnabled":true,"aiAgentCommand":"codex exec {prompt}"}"#,
        )
        .unwrap();
        let legacy = AppSettings::load(legacy_path);
        assert_eq!(legacy.ai_agent_settings().agent, "codex");
        assert!(legacy.ai_agent_settings().enabled);
    }

    #[test]
    fn persists_and_reloads_sync_baselines() {
        let dir = tempfile::tempdir().unwrap();
        let path = AppSettings::config_path(dir.path());
        let mut settings = AppSettings::load(path.clone());
        assert!(settings.sync_baseline("acme/repo|main|super-todo.db.b64").is_none());

        settings
            .set_sync_baseline("acme/repo|main|super-todo.db.b64", "abc123".into(), 42)
            .unwrap();
        let reloaded = AppSettings::load(path);
        assert_eq!(
            reloaded.sync_baseline("acme/repo|main|super-todo.db.b64"),
            Some(&crate::storage::SyncBaseline {
                sha: "abc123".into(),
                revision: 42,
            })
        );
    }

    #[test]
    fn persists_and_reloads_proxy_settings() {
        let dir = tempfile::tempdir().unwrap();
        let path = AppSettings::config_path(dir.path());
        let mut settings = AppSettings::load(path.clone());
        assert_eq!(settings.proxy_settings(), ProxySettings::default());
        assert!(settings
            .set_proxy_settings(ProxySettings {
                enabled: true,
                scheme: "ftp".into(),
                host: "127.0.0.1".into(),
                port: 7890,
                ..Default::default()
            })
            .is_err());
        let saved = ProxySettings {
            enabled: true,
            scheme: "socks5".into(),
            host: "127.0.0.1".into(),
            port: 1080,
            username: String::new(),
            password: String::new(),
        };
        assert_eq!(settings.set_proxy_settings(saved.clone()).unwrap(), saved);
        let mut reloaded = AppSettings::load(path);
        assert_eq!(reloaded.proxy_settings(), saved);
        // Restore global proxy state so other tests are unaffected.
        reloaded.set_proxy_settings(ProxySettings::default()).unwrap();
    }
    #[test]
    fn default_root_is_app_data_directory() {
        let dir = tempfile::tempdir().unwrap();
        let fallback = dir.path().join("app-data");
        assert_eq!(default_runtime_root(&fallback), normalize_dir(&fallback));
    }

    #[test]
    fn migrates_legacy_executable_directory_data() {
        let dir = tempfile::tempdir().unwrap();
        let legacy = dir.path().join("usr-bin");
        let target = dir.path().join("app-data");
        std::fs::create_dir_all(data_dir(&legacy).join("repos")).unwrap();
        std::fs::write(data_dir(&legacy).join("repos/keep.db"), b"data").unwrap();
        std::fs::create_dir_all(node_dir(&legacy)).unwrap();
        std::fs::write(node_dir(&legacy).join("node"), b"bin").unwrap();

        let mut settings = AppSettings::load(AppSettings::config_path(&target));
        settings
            .set_runtime_root(Some(legacy.to_string_lossy().to_string()))
            .unwrap();
        migrate_legacy_runtime_root(&target, Some(&legacy), &mut settings).unwrap();

        assert!(settings.runtime_root().is_none());
        assert_eq!(std::fs::read(data_dir(&target).join("repos/keep.db")).unwrap(), b"data");
        assert_eq!(std::fs::read(node_dir(&target).join("node")).unwrap(), b"bin");
        assert!(!data_dir(&legacy).exists());
        assert!(!node_dir(&legacy).exists());
    }

    #[test]
    fn custom_runtime_root_is_never_overwritten_by_legacy_data() {
        let dir = tempfile::tempdir().unwrap();
        let legacy = dir.path().join("legacy");
        let target = dir.path().join("target");
        let custom = dir.path().join("custom");
        std::fs::create_dir_all(data_dir(&legacy)).unwrap();
        std::fs::write(data_dir(&legacy).join("super-todo.db"), b"old").unwrap();
        let mut settings = AppSettings::load(AppSettings::config_path(&target));
        settings
            .set_runtime_root(Some(custom.to_string_lossy().to_string()))
            .unwrap();
        migrate_legacy_runtime_root(&target, Some(&legacy), &mut settings).unwrap();
        assert!(data_dir(&legacy).join("super-todo.db").exists());
        assert!(!data_dir(&target).join("super-todo.db").exists());
    }
}
