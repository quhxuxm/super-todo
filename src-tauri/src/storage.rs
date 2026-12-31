//! Persistent application settings and the SQLite storage location.
//!
//! The selected folder is stored in the platform config directory and read
//! before the database is opened. Moving the folder exports a consistent
//! snapshot there, so the next launch starts with the current data.

use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use super_todo_core::{t, t_args};

use crate::proxy::{self, ProxySettings};

pub const DB_FILE_NAME: &str = "super-todo.db";
const SETTINGS_FILE_NAME: &str = "app-settings.json";

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct StoredSettings {
    #[serde(default)]
    sqlite_dir: Option<String>,
    /// Custom folder for auto-update installer packages; empty uses the default.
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
    /// Optional copyable install command.
    pub install_command: Option<String>,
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

/// Location returned to the settings dialog.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SqliteLocationView {
    /// Folder the database will be loaded from on the next launch.
    pub dir: String,
    /// Full database file path for the selected folder.
    pub db_path: String,
    /// Folder used by the currently running process.
    pub current_dir: String,
    /// Default platform data folder.
    pub default_dir: String,
    /// Whether the selected folder differs from the running one.
    pub restart_required: bool,
}

pub struct AppSettings {
    path: PathBuf,
    sqlite_dir: Option<String>,
    update_download_dir: Option<String>,
    ai_agent_enabled: bool,
    ai_agent: String,
    ai_agent_model: String,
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
        let sqlite_dir = stored
            .sqlite_dir
            .map(|dir| dir.trim().to_string())
            .filter(|dir| !dir.is_empty());
        let update_download_dir = stored
            .update_download_dir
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
            sqlite_dir,
            update_download_dir,
            ai_agent_enabled: stored.ai_agent_enabled.unwrap_or(true),
            ai_agent,
            ai_agent_model: stored
                .ai_agent_model
                .map(|model| model.trim().to_string())
                .filter(|model| !model.is_empty())
                .unwrap_or_default(),
            proxy: stored.proxy.unwrap_or_default(),
            sync_baselines: stored.sync_baselines,
        }
    }

    pub fn sqlite_dir(&self) -> Option<&str> {
        self.sqlite_dir.as_deref()
    }

    pub fn update_download_dir(&self) -> Option<&str> {
        self.update_download_dir.as_deref()
    }

    pub fn ai_agent_settings(&self) -> AiAgentSettings {
        AiAgentSettings {
            enabled: self.ai_agent_enabled,
            agent: self.ai_agent.clone(),
            model: self.ai_agent_model.clone(),
        }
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

    pub fn set_sqlite_dir(&mut self, dir: Option<String>) -> Result<(), String> {
        let previous = self.sqlite_dir.clone();
        self.sqlite_dir = dir;
        if let Err(error) = self.persist_with_key("storage.error.settings_write_failed") {
            self.sqlite_dir = previous;
            return Err(error);
        }
        Ok(())
    }

    pub fn set_update_download_dir(&mut self, dir: Option<String>) -> Result<(), String> {
        let previous = self.update_download_dir.clone();
        self.update_download_dir = dir;
        if let Err(error) = self.persist_with_key("update.error.settings_write_failed") {
            self.update_download_dir = previous;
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
            sqlite_dir: self.sqlite_dir.clone(),
            update_download_dir: self.update_download_dir.clone(),
            ai_agent_enabled: Some(self.ai_agent_enabled),
            ai_agent: Some(self.ai_agent.clone()),
            ai_agent_model: Some(self.ai_agent_model.clone()),
            ai_agent_command: None,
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

/// Resolves the folder the app should open. A configured path must be
/// absolute and creatable; anything else falls back to the default folder.
pub fn resolve_data_dir(default_dir: &Path, configured: Option<&str>) -> PathBuf {
    let Some(configured) = configured.map(str::trim).filter(|value| !value.is_empty()) else {
        return default_dir.to_path_buf();
    };
    let candidate = PathBuf::from(configured);
    if !candidate.is_absolute() {
        return default_dir.to_path_buf();
    }
    if fs::create_dir_all(&candidate).is_err() {
        return default_dir.to_path_buf();
    }
    normalize_dir(&candidate)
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
        assert_eq!(
            resolve_data_dir(&default, None),
            default,
        );
        assert_eq!(
            resolve_data_dir(&default, Some("relative/path")),
            default,
        );
        let custom = dir.path().join("custom");
        assert_eq!(
            resolve_data_dir(&default, Some(custom.to_string_lossy().as_ref())),
            normalize_dir(&custom),
        );
        assert!(custom.is_dir());
    }

    #[test]
    fn persists_and_reloads_the_sqlite_directory() {
        let dir = tempfile::tempdir().unwrap();
        let path = AppSettings::config_path(dir.path());
        let mut settings = AppSettings::load(path.clone());
        assert_eq!(settings.sqlite_dir(), None);

        let custom = dir.path().join("data").to_string_lossy().to_string();
        settings.set_sqlite_dir(Some(custom.clone())).unwrap();
        let reloaded = AppSettings::load(path.clone());
        assert_eq!(reloaded.sqlite_dir(), Some(custom.as_str()));

        settings.set_sqlite_dir(None).unwrap();
        let reset = AppSettings::load(path);
        assert_eq!(reset.sqlite_dir(), None);
    }

    #[test]
    fn persists_and_reloads_the_update_download_directory() {
        let dir = tempfile::tempdir().unwrap();
        let path = AppSettings::config_path(dir.path());
        let mut settings = AppSettings::load(path.clone());
        assert_eq!(settings.update_download_dir(), None);

        let package_dir = dir.path().join("update-packages");
        let custom = package_dir.to_string_lossy().to_string();
        settings.set_update_download_dir(Some(custom.clone())).unwrap();
        // Other settings survive writing the update folder.
        assert_eq!(settings.ai_agent_settings(), AiAgentSettings::default());
        let reloaded = AppSettings::load(path.clone());
        assert_eq!(reloaded.update_download_dir(), Some(custom.as_str()));

        settings.set_update_download_dir(None).unwrap();
        let reset = AppSettings::load(path);
        assert_eq!(reset.update_download_dir(), None);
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
                model: String::new()
            }
        );

        assert!(settings
            .set_ai_agent_settings(AiAgentSettings {
                enabled: true,
                agent: "unknown".into(),
                model: String::new(),
            })
            .is_err());
        let saved = AiAgentSettings {
            enabled: true,
            agent: "opencode".into(),
            model: "anthropic/claude-sonnet-4".into(),
        };
        settings.set_ai_agent_settings(saved.clone()).unwrap();
        let reloaded = AppSettings::load(path);
        assert_eq!(reloaded.ai_agent_settings(), saved);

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
}
