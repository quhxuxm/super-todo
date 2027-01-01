//! Optional GitHub repository synchronization.
//!
//! The whole local SQLite database is exported with `VACUUM INTO`, base64
//! encoded and committed as a single file in a **Git repository**. HTTP calls
//! go through `octocrab` using a caller-configured `reqwest` + `rustls` client,
//! so this module builds and runs on macOS, Windows, Linux, Android and iOS
//! without OpenSSL, a local git binary or other platform TLS libraries.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use base64::Engine as _;
use http::header::{HeaderName, USER_AGENT};
use octocrab::models::repos::Object;
use octocrab::params::repos::Reference;
use octocrab::{Error as OctocrabError, Octocrab, OctocrabBuilder};
use reqwest::StatusCode;
use serde::{Deserialize, Serialize};
use super_todo_core::{
    t, t_args, GithubSyncConfigView, GithubSyncProfileView, GithubSyncSettingsInput,
};

pub const BACKUP_FILE_NAME: &str = "super-todo.db.b64";
pub const DEFAULT_BRANCH: &str = "main";
const COMMIT_MESSAGE: &str = "Update Super Todo backup";
const CONFIG_FILE_NAME: &str = "github-sync.json";

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct StoredProfile {
    id: String,
    #[serde(default)]
    name: String,
    #[serde(default)]
    token: Option<String>,
    #[serde(default)]
    repository: Option<String>,
    #[serde(default)]
    branch: Option<String>,
    #[serde(default)]
    path: Option<String>,
    #[serde(default)]
    last_sync_at: Option<i64>,
    #[serde(default)]
    last_sync_url: Option<String>,
    #[serde(default)]
    last_sync_error: Option<String>,
    /// Identifies the GitHub target whose backup the local database currently
    /// represents. When the configured target changes, its existing backup
    /// must be adopted instead of overwritten by data from another repository.
    #[serde(default)]
    bound_target: Option<String>,
    #[serde(default)]
    pinned: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct StoredConfig {
    #[serde(default)]
    enabled: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    active_id: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    profiles: Vec<StoredProfile>,
    /// Legacy single-repository fields, migrated into `profiles` on load.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    token: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    repository: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    branch: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    last_sync_at: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    last_sync_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    last_sync_error: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    bound_target: Option<String>,
}

impl StoredConfig {
    fn active_index(&self) -> Option<usize> {
        let id = self.active_id.as_deref()?;
        self.profiles.iter().position(|profile| profile.id == id)
    }

    fn active_profile(&self) -> Option<&StoredProfile> {
        self.active_index().map(|index| &self.profiles[index])
    }

    fn active_profile_mut(&mut self) -> Option<&mut StoredProfile> {
        let index = self.active_index()?;
        self.profiles.get_mut(index)
    }

    /// Moves the legacy single-repository fields into the profile list.
    fn migrate_legacy(&mut self) -> bool {
        if !self.profiles.is_empty() || (self.repository.is_none() && self.token.is_none()) {
            return false;
        }
        let id = next_profile_id(&self.profiles);
        let name = self
            .repository
            .clone()
            .unwrap_or_else(|| t("github.profile.default_name").to_string());
        self.profiles.push(StoredProfile {
            id: id.clone(),
            name,
            token: self.token.take(),
            repository: self.repository.take(),
            branch: self.branch.take(),
            path: self.path.take(),
            last_sync_at: self.last_sync_at.take(),
            last_sync_url: self.last_sync_url.take(),
            last_sync_error: self.last_sync_error.take(),
            bound_target: self.bound_target.take(),
            pinned: false,
        });
        self.active_id = Some(id);
        true
    }

    fn ensure_active(&mut self) -> bool {
        if self.profiles.is_empty() {
            return self.active_id.take().is_some();
        }
        if self.active_index().is_some() {
            return false;
        }
        let id = self
            .profiles
            .iter()
            .find(|profile| profile.pinned)
            .unwrap_or(&self.profiles[0])
            .id
            .clone();
        self.active_id = Some(id);
        true
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SyncTarget {
    pub token: String,
    pub repository: String,
    pub branch: String,
    pub path: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SyncOutcome {
    pub repository: String,
    pub url: String,
    pub file_name: String,
}

/// Local settings store for GitHub sync. It lives next to the app data in the
/// platform config directory, never inside the SQLite file that gets uploaded.
pub struct GithubSyncStore {
    path: PathBuf,
    config: StoredConfig,
}

impl GithubSyncStore {
    pub fn new(path: PathBuf) -> Self {
        Self {
            path,
            config: StoredConfig::default(),
        }
    }

    pub fn load(path: PathBuf) -> Result<Self, String> {
        let raw = fs::read_to_string(&path)
            .map_err(|error| t_args("github.settings.read_failed", &[error.to_string()]))?;
        let mut config: StoredConfig = serde_json::from_str(&raw)
            .map_err(|error| t_args("github.settings.invalid", &[error.to_string()]))?;
        let migrated = config.migrate_legacy();
        let active_changed = config.ensure_active();
        // Configs from the removed Gist mode have no repository; keep them from
        // launching automatic uploads that can never succeed.
        if config.enabled
            && config
                .active_profile()
                .map_or(true, |profile| profile.repository.is_none())
        {
            config.enabled = false;
        }
        let store = Self { path, config };
        if migrated || active_changed {
            let _ = store.persist();
        }
        Ok(store)
    }

    /// Load an existing config, falling back to defaults when the file is
    /// missing or unreadable so a damaged file never prevents the app starting.
    pub fn load_or_default(path: PathBuf) -> Self {
        Self::load(path.clone()).unwrap_or_else(|_| Self::new(path))
    }

    pub fn config_path(config_dir: &std::path::Path) -> PathBuf {
        config_dir.join(CONFIG_FILE_NAME)
    }

    pub fn view(&self) -> GithubSyncConfigView {
        let active = self.config.active_profile();
        GithubSyncConfigView {
            enabled: self.config.enabled,
            token_configured: active
                .and_then(|profile| profile.token.as_deref())
                .is_some_and(|token| !token.trim().is_empty()),
            repository: active.and_then(|profile| profile.repository.clone()),
            branch: active.and_then(|profile| profile.branch.clone()),
            path: active.and_then(|profile| profile.path.clone()),
            last_sync_at: active.and_then(|profile| profile.last_sync_at),
            last_sync_url: active.and_then(|profile| profile.last_sync_url.clone()),
            last_sync_error: active.and_then(|profile| profile.last_sync_error.clone()),
            active_id: active.map(|profile| profile.id.clone()),
            profiles: self.config.profiles.iter().map(profile_view).collect(),
        }
    }

    pub fn save_settings(
        &mut self,
        input: GithubSyncSettingsInput,
    ) -> Result<GithubSyncConfigView, String> {
        let token_input = input.token.trim();
        let token = if token_input.is_empty() {
            self.config
                .active_profile()
                .and_then(|profile| profile.token.clone())
        } else {
            Some(token_input.to_string())
        };
        let has_token = token
            .as_ref()
            .is_some_and(|stored| !stored.trim().is_empty());
        if input.enabled && !has_token {
            return Err(t("github.token.required").to_string());
        }

        let repository = normalize_repository(&input.repository)?;
        let branch = normalize_branch(&input.branch)?;
        let path = normalize_path(&input.path)?;
        if input.enabled && repository.is_none() {
            return Err(t("github.repo.required").to_string());
        }

        if self.config.active_index().is_none() {
            let id = next_profile_id(&self.config.profiles);
            let name = match input.name.trim() {
                "" => repository
                    .clone()
                    .unwrap_or_else(|| t("github.profile.default_name").to_string()),
                name => name.to_string(),
            };
            self.config.profiles.push(StoredProfile {
                id: id.clone(),
                name,
                ..StoredProfile::default()
            });
            self.config.active_id = Some(id);
        }

        let was_enabled = self.config.enabled;
        self.config.enabled = input.enabled;
        let Some(active) = self.config.active_profile_mut() else {
            return Err(t("github.profile.missing").to_string());
        };
        let changed = repository != active.repository
            || branch != active.branch
            || path != active.path;
        active.token = token;
        active.repository = repository;
        active.branch = branch;
        active.path = path;
        if changed {
            active.last_sync_at = None;
            active.last_sync_url = None;
            active.last_sync_error = None;
        }
        if !input.enabled || !was_enabled {
            active.last_sync_error = None;
        }
        self.persist()?;
        Ok(self.view())
    }

    pub fn select_profile(&mut self, id: &str) -> Result<GithubSyncConfigView, String> {
        if !self.config.profiles.iter().any(|profile| profile.id == id) {
            return Err(t("github.profile.missing").to_string());
        }
        self.config.active_id = Some(id.to_string());
        self.persist()?;
        Ok(self.view())
    }

    pub fn create_profile(
        &mut self,
        input: GithubSyncSettingsInput,
    ) -> Result<GithubSyncConfigView, String> {
        let token = input.token.trim();
        if token.is_empty() {
            return Err(t("github.token.required").to_string());
        }
        let Some(repository) = normalize_repository(&input.repository)? else {
            return Err(t("github.repo.required").to_string());
        };
        let branch = normalize_branch(&input.branch)?;
        let path = normalize_path(&input.path)?;
        let id = next_profile_id(&self.config.profiles);
        let name = match input.name.trim() {
            "" => repository.clone(),
            name => name.to_string(),
        };
        self.config.profiles.push(StoredProfile {
            id: id.clone(),
            name,
            token: Some(token.to_string()),
            repository: Some(repository),
            branch,
            path,
            ..StoredProfile::default()
        });
        self.config.active_id = Some(id);
        self.persist()?;
        Ok(self.view())
    }

    pub fn delete_profile(&mut self, id: &str) -> Result<GithubSyncConfigView, String> {
        let Some(index) = self
            .config
            .profiles
            .iter()
            .position(|profile| profile.id == id)
        else {
            return Err(t("github.profile.missing").to_string());
        };
        if self.config.profiles.len() <= 1 {
            return Err(t("github.profile.last").to_string());
        }
        self.config.profiles.remove(index);
        if self.config.active_id.as_deref() == Some(id) {
            let next = self
                .config
                .profiles
                .iter()
                .find(|profile| profile.pinned)
                .or_else(|| self.config.profiles.get(index.min(self.config.profiles.len() - 1)))
                .map(|profile| profile.id.clone());
            self.config.active_id = next;
        }
        self.config.ensure_active();
        self.persist()?;
        Ok(self.view())
    }

    pub fn set_profile_pinned(
        &mut self,
        id: &str,
        pinned: bool,
    ) -> Result<GithubSyncConfigView, String> {
        let Some(profile) = self
            .config
            .profiles
            .iter_mut()
            .find(|profile| profile.id == id)
        else {
            return Err(t("github.profile.missing").to_string());
        };
        profile.pinned = pinned;
        self.persist()?;
        Ok(self.view())
    }

    /// Removes the binding between a profile and the current local database.
    /// The next sync then adopts that target's existing remote backup instead
    /// of treating the current local data as its content.
    pub fn clear_profile_binding(&mut self, id: &str) -> Result<(), String> {
        let Some(profile) = self
            .config
            .profiles
            .iter_mut()
            .find(|profile| profile.id == id)
        else {
            return Err(t("github.profile.missing").to_string());
        };
        if profile.bound_target.take().is_some() {
            self.persist()?;
        }
        Ok(())
    }

    pub fn active_id(&self) -> Option<String> {
        self.config.active_id.clone()
    }

    pub fn active_target_key(&self) -> Option<String> {
        self.config.active_profile().and_then(profile_target_key)
    }

    pub fn target_key_for(&self, id: &str) -> Option<String> {
        self.config
            .profiles
            .iter()
            .find(|profile| profile.id == id)
            .and_then(profile_target_key)
    }

    /// Legacy per-profile snapshot file used by earlier multi-profile builds.
    /// It is only read once to migrate local data into target-specific folders.
    pub fn legacy_profile_cache_path(&self, id: &str) -> PathBuf {
        let safe: String = id
            .chars()
            .map(|ch| {
                if ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_') {
                    ch
                } else {
                    '_'
                }
            })
            .collect();
        let base = self
            .path
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
            .unwrap_or_else(|| std::path::Path::new("."));
        base.join("sync-profiles").join(format!("{safe}.db"))
    }

    /// Returns the token and destination for an upload, or a human-readable
    /// reason why syncing is not available right now.
    pub fn sync_target(&self) -> Result<SyncTarget, String> {
        if !self.config.enabled {
            return Err(t("github.disabled").to_string());
        }
        let Some(active) = self.config.active_profile() else {
            return Err(t("github.repo.missing").to_string());
        };
        let Some(token) = active
            .token
            .as_ref()
            .map(|value| value.trim())
            .filter(|value| !value.is_empty())
        else {
            return Err(t("github.token.missing").to_string());
        };
        let Some(repository) = active.repository.clone() else {
            return Err(t("github.repo.missing").to_string());
        };
        Ok(SyncTarget {
            token: token.to_string(),
            repository,
            branch: active
                .branch
                .clone()
                .unwrap_or_else(|| DEFAULT_BRANCH.to_string()),
            path: active
                .path
                .clone()
                .unwrap_or_else(|| BACKUP_FILE_NAME.to_string()),
        })
    }

    /// True when the local database has already been synced with this exact
    /// target, so normal revision-based reconciliation is safe.
    pub fn is_target_bound(&self, target: &SyncTarget) -> bool {
        self.config
            .active_profile()
            .and_then(|profile| profile.bound_target.as_deref())
            == Some(target.key().as_str())
    }

    pub fn record_sync_success(
        &mut self,
        target: &SyncTarget,
        outcome: &SyncOutcome,
        synced_at: i64,
    ) -> Result<(), String> {
        let key = target.key();
        let index = self
            .config
            .profiles
            .iter()
            .position(|profile| profile_target_key(profile).as_deref() == Some(key.as_str()))
            .or_else(|| self.config.active_index());
        if let Some(profile) = index.and_then(|index| self.config.profiles.get_mut(index)) {
            profile.last_sync_at = Some(synced_at);
            profile.last_sync_url = Some(outcome.url.clone());
            profile.last_sync_error = None;
            profile.bound_target = Some(key);
        }
        self.persist()
    }

    /// Best-effort persistence of the latest error so the UI can display it
    /// after reopening the app. The original sync error is still returned.
    pub fn record_sync_failure(&mut self, message: &str) {
        if let Some(active) = self.config.active_profile_mut() {
            active.last_sync_error = Some(message.to_string());
        }
        let _ = self.persist();
    }

    fn persist(&self) -> Result<(), String> {
        if let Some(parent) = self.path.parent() {
            fs::create_dir_all(parent)
                .map_err(|error| t_args("github.settings.mkdir_failed", &[error.to_string()]))?;
        }
        let payload = serde_json::to_vec_pretty(&self.config)
            .map_err(|error| t_args("github.settings.serialize_failed", &[error.to_string()]))?;
        let temp_path = self.path.with_extension("json.tmp");
        fs::write(&temp_path, payload)
            .map_err(|error| t_args("github.settings.write_failed", &[error.to_string()]))?;

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&temp_path, fs::Permissions::from_mode(0o600))
                .map_err(|error| t_args("github.settings.chmod_failed", &[error.to_string()]))?;
        }

        match fs::rename(&temp_path, &self.path) {
            Ok(()) => Ok(()),
            Err(error) => {
                // Windows cannot rename over an existing file; replace it
                // explicitly there. On Unix the rename is atomic.
                if cfg!(windows) && self.path.exists() {
                    let _ = fs::remove_file(&self.path);
                    fs::rename(&temp_path, &self.path).map_err(|error| {
                        t_args("github.settings.save_failed", &[error.to_string()])
                    })
                } else {
                    let _ = fs::remove_file(&temp_path);
                    Err(t_args("github.settings.save_failed", &[error.to_string()]))
                }
            }
        }
    }
}

fn next_profile_id(profiles: &[StoredProfile]) -> String {
    let max = profiles
        .iter()
        .filter_map(|profile| profile.id.strip_prefix('p')?.parse::<u64>().ok())
        .max()
        .unwrap_or(0);
    format!("p{}", max + 1)
}

fn profile_target_key(profile: &StoredProfile) -> Option<String> {
    let repository = profile.repository.as_deref()?;
    let branch = profile.branch.as_deref().unwrap_or(DEFAULT_BRANCH);
    let path = profile.path.as_deref().unwrap_or(BACKUP_FILE_NAME);
    Some(format!("{repository}|{branch}|{path}"))
}

fn target_folder_name(target_key: &str) -> String {
    let repository = target_key.split('|').next().unwrap_or_default();
    let mut safe: String = repository
        .chars()
        .map(|ch| {
            if ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_') {
                ch
            } else {
                '-'
            }
        })
        .collect();
    if safe.trim_matches('-').is_empty() {
        safe = "repo".to_string();
    }
    let mut hash: u64 = 0xcbf29ce484222325;
    for byte in target_key.bytes() {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x100000001b3);
    }
    format!("{safe}-{hash:016x}")
}

/// Each repository target owns its own folder and SQLite file so switching a
/// profile never copies one repository's data into another repository's file.
pub fn target_data_dir(data_dir: &Path, target_key: &str) -> PathBuf {
    data_dir.join("repos").join(target_folder_name(target_key))
}

pub fn target_db_path(data_dir: &Path, target_key: &str) -> PathBuf {
    target_data_dir(data_dir, target_key).join("super-todo.db")
}

fn profile_view(profile: &StoredProfile) -> GithubSyncProfileView {
    GithubSyncProfileView {
        id: profile.id.clone(),
        name: profile.name.clone(),
        token_configured: profile
            .token
            .as_deref()
            .is_some_and(|token| !token.trim().is_empty()),
        repository: profile.repository.clone(),
        branch: profile.branch.clone(),
        path: profile.path.clone(),
        last_sync_at: profile.last_sync_at,
        last_sync_url: profile.last_sync_url.clone(),
        last_sync_error: profile.last_sync_error.clone(),
        pinned: profile.pinned,
    }
}

fn normalize_repository(raw: &str) -> Result<Option<String>, String> {
    let mut value = raw.trim();
    if value.is_empty() {
        return Ok(None);
    }
    for prefix in [
        "https://github.com/",
        "http://github.com/",
        "https://www.github.com/",
        "github.com/",
    ] {
        if let Some(rest) = value.strip_prefix(prefix) {
            value = rest;
            break;
        }
    }
    let value = value.trim_matches('/');
    let value = value.strip_suffix(".git").unwrap_or(value);
    let mut segments = value.split('/');
    let owner = segments.next().unwrap_or_default();
    let repo = segments.next().unwrap_or_default();
    if owner.is_empty()
        || repo.is_empty()
        || segments.next().is_some()
        || !is_github_name(owner)
        || !is_github_name(repo)
    {
        return Err(t("github.repo.invalid").to_string());
    }
    Ok(Some(format!("{owner}/{repo}")))
}

fn is_github_name(value: &str) -> bool {
    value
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
}

fn normalize_branch(raw: &str) -> Result<Option<String>, String> {
    let value = raw.trim();
    if value.is_empty() {
        return Ok(None);
    }
    let valid = value.len() <= 200
        && !value.starts_with('/')
        && !value.ends_with('/')
        && !value.contains("..")
        && !value.contains("//")
        && value
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '/' | '-' | '_' | '.' | '@'));
    if !valid {
        return Err(t("github.branch.invalid").to_string());
    }
    Ok(Some(value.to_string()))
}

fn normalize_path(raw: &str) -> Result<Option<String>, String> {
    let value = raw.trim().trim_matches('/');
    if value.is_empty() {
        return Ok(None);
    }
    let valid = value.len() <= 300
        && value.split('/').all(|segment| {
            !segment.is_empty()
                && segment != "."
                && segment != ".."
                && segment.chars().all(|c| {
                    c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | '/' | '@' | '+')
                })
        });
    if !valid {
        return Err(t("github.path.invalid").to_string());
    }
    Ok(Some(value.to_string()))
}

// ---------------------------------------------------------------- HTTP client

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RepoCreationTarget {
    User,
    Org,
}

/// Builds an `octocrab` client authenticated with the stored personal token,
/// reusing the app's proxy-aware `reqwest` client.
pub fn client(token: &str) -> Result<Octocrab, String> {
    install_tls_provider();
    let user_agent = format!("SuperTodo/{}", env!("CARGO_PKG_VERSION"));
    let builder = reqwest::Client::builder()
        .user_agent(user_agent.clone())
        .connect_timeout(Duration::from_secs(10))
        .timeout(Duration::from_secs(45));
    let http_client = crate::proxy::apply_to_client(builder)?
        .build()
        .map_err(|error| t_args("github.client.init_failed", &[error.to_string()]))?;
    OctocrabBuilder::default()
        .personal_token(token.to_string())
        .add_header(USER_AGENT, user_agent)
        .add_header(
            HeaderName::from_static("x-github-api-version"),
            "2022-11-28".to_string(),
        )
        .build_with_reqwest(http_client)
        .map_err(|error| {
            t_args("github.client.init_failed", &[redact(&error.to_string(), token)])
        })
}

/// reqwest's `rustls-no-provider` backend needs a process-wide crypto provider.
/// Prefer any provider already installed by the host; otherwise use ring so
/// cross-platform builds stay free of native TLS/OpenSSL toolchains.
#[allow(deprecated)]
fn install_tls_provider() {
    if rustls::crypto::CryptoProvider::get_default().is_none() {
        let _ = rustls::crypto::ring::default_provider().install_default();
    }
}

fn redact(message: &str, token: &str) -> String {
    if token.is_empty() {
        message.to_string()
    } else {
        message.replace(token, "***")
    }
}

impl SyncTarget {
    /// Canonical identity of the backup file this target points at. Different
    /// repositories, branches or paths are distinct datasets and never share
    /// a reconciliation baseline.
    pub fn key(&self) -> String {
        format!("{}|{}|{}", self.repository, self.branch, self.path)
    }

    fn owner_repo(&self) -> Result<(&str, &str), String> {
        self.repository
            .split_once('/')
            .ok_or_else(|| t("github.repo.invalid").to_string())
    }

    fn outcome(&self) -> SyncOutcome {
        SyncOutcome {
            repository: self.repository.clone(),
            url: format!(
                "https://github.com/{}/blob/{}/{}",
                self.repository, self.branch, self.path
            ),
            file_name: self.path.clone(),
        }
    }
}

fn github_status(error: &OctocrabError) -> Option<(StatusCode, &str)> {
    match error {
        OctocrabError::GitHub { source, .. } => Some((source.status_code, &source.message)),
        _ => None,
    }
}

fn is_not_found(error: &OctocrabError) -> bool {
    github_status(error).is_some_and(|(status, _)| status == StatusCode::NOT_FOUND)
}

fn is_empty_repository_error(message: &str) -> bool {
    message.to_ascii_lowercase().contains("empty")
}

/// GitHub answers 409 "Git Repository is empty" (instead of 404) when asking
/// for a branch ref in a repository without any commits yet.
fn is_missing_ref(error: &OctocrabError) -> bool {
    github_status(error).is_some_and(|(status, message)| {
        status == StatusCode::NOT_FOUND
            || (status == StatusCode::CONFLICT && is_empty_repository_error(message))
    })
}

fn describe_error(error: OctocrabError, token: &str) -> String {
    match error {
        OctocrabError::GitHub { source, .. } => {
            describe_github_error(source.status_code, &source.message)
        }
        OctocrabError::Reqwest { source, .. } => network_error(&source),
        _ => t_args("github.request.failed", &[redact(&error.to_string(), token)]),
    }
}

fn ref_sha(object: &Object) -> Option<String> {
    match object {
        Object::Commit { sha, .. }
        | Object::Tag { sha, .. }
        | Object::Tree { sha, .. }
        | Object::Blob { sha, .. } => (!sha.is_empty()).then(|| sha.clone()),
        _ => None,
    }
}

pub fn encode_backup(database: &[u8]) -> String {
    base64::engine::general_purpose::STANDARD.encode(database)
}

// ------------------------------------------------------- remote bootstrap

async fn default_branch(
    client: &Octocrab,
    target: &SyncTarget,
) -> Result<Option<String>, String> {
    let (owner, repo) = target.owner_repo()?;
    match client.repos(owner, repo).get().await {
        Ok(repository) => Ok(Some(
            repository
                .default_branch
                .filter(|branch| !branch.trim().is_empty())
                .unwrap_or_else(|| DEFAULT_BRANCH.to_string()),
        )),
        Err(error) if is_not_found(&error) => Ok(None),
        Err(error) => Err(describe_error(error, &target.token)),
    }
}

async fn branch_sha(
    client: &Octocrab,
    target: &SyncTarget,
    branch: &str,
) -> Result<Option<String>, String> {
    let (owner, repo) = target.owner_repo()?;
    match client
        .git(owner, repo)
        .get_ref(&Reference::Branch(branch.to_string()))
        .await
    {
        Ok(reference) => Ok(ref_sha(&reference.object)),
        Err(error) if is_missing_ref(&error) => Ok(None),
        Err(error) => Err(describe_error(error, &target.token)),
    }
}

async fn authenticated_login(client: &Octocrab) -> Option<String> {
    client
        .current()
        .user()
        .await
        .ok()
        .map(|user| user.login)
        .filter(|login| !login.is_empty())
}

fn repository_creation_targets(owner: &str, login: Option<&str>) -> Vec<RepoCreationTarget> {
    match login {
        Some(login) if login.eq_ignore_ascii_case(owner) => vec![RepoCreationTarget::User],
        Some(_) => vec![RepoCreationTarget::Org],
        None => vec![RepoCreationTarget::Org, RepoCreationTarget::User],
    }
}

async fn create_repository(
    client: &Octocrab,
    target: &SyncTarget,
    owner: &str,
    repo_name: &str,
) -> Result<(), String> {
    let description = t("github.repo.description");
    let login = authenticated_login(client).await;
    // When /user cannot be read (some fine-grained tokens), try the org
    // endpoint first: a 404 there has no side effects, unlike /user/repos.
    let targets = repository_creation_targets(owner, login.as_deref());
    let mut last_response = None;
    for endpoint in targets {
        let response = match endpoint {
            RepoCreationTarget::User => {
                client
                    .current()
                    .create_repo(repo_name)
                    .private(true)
                    .description(description)
                    .send()
                    .await
            }
            RepoCreationTarget::Org => {
                client
                    .orgs(owner)
                    .create_repo(repo_name)
                    .private(true)
                    .description(description)
                    .send()
                    .await
            }
        };
        match response {
            Ok(_) => return Ok(()),
            Err(error) => {
                if endpoint == RepoCreationTarget::Org
                    && is_not_found(&error)
                    && last_response.is_none()
                {
                    last_response = Some(error);
                    continue;
                }
                return Err(describe_error(error, &target.token));
            }
        }
    }
    Err(describe_error(
        last_response.ok_or_else(|| t("github.repo.create_failed").to_string())?,
        &target.token,
    ))
}

async fn create_branch(
    client: &Octocrab,
    target: &SyncTarget,
    branch: &str,
    sha: &str,
) -> Result<(), String> {
    let (owner, repo) = target.owner_repo()?;
    match client
        .git(owner, repo)
        .create_ref(&Reference::Branch(branch.to_string()), sha)
        .await
    {
        Ok(_) => Ok(()),
        Err(error) => {
            // Another device may have created the branch concurrently.
            if github_status(&error)
                .is_some_and(|(status, _)| status == StatusCode::UNPROCESSABLE_ENTITY)
                && branch_sha(client, target, branch).await?.is_some()
            {
                return Ok(());
            }
            Err(describe_error(error, &target.token))
        }
    }
}

/// Creates the configured private repository and branch when missing, so a
/// valid token is all that is required for the first sync.
pub async fn ensure_remote_ready(
    client: &Octocrab,
    target: &SyncTarget,
    database: &[u8],
) -> Result<(), String> {
    let (owner, repo_name) = target.owner_repo()?;
    let info = match default_branch(client, target).await? {
        Some(branch) => branch,
        None => {
            create_repository(client, target, owner, repo_name).await?;
            default_branch(client, target)
                .await?
                .ok_or_else(|| t("github.repo.create_failed").to_string())?
        }
    };
    let mut base_sha = branch_sha(client, target, &info).await?;
    if base_sha.is_none() {
        // The Contents API initializes an empty repository with its first
        // commit on the default branch; git/ref endpoints cannot do this.
        upload_to_branch(client, target, &info, database, None).await?;
        base_sha = branch_sha(client, target, &info).await?;
        if base_sha.is_none() {
            return Err(t("github.branch.create_failed").to_string());
        }
        if target.branch == info {
            return Ok(());
        }
    }
    if branch_sha(client, target, &target.branch).await?.is_none() {
        if let Some(sha) = base_sha.as_deref() {
            create_branch(client, target, &target.branch, sha).await?;
        }
    }
    Ok(())
}

pub async fn remote_sha(
    client: &Octocrab,
    target: &SyncTarget,
) -> Result<Option<String>, String> {
    let (owner, repo) = target.owner_repo()?;
    match client
        .repos(owner, repo)
        .get_content()
        .path(target.path.clone())
        .r#ref(target.branch.clone())
        .send()
        .await
    {
        Ok(items) => {
            let item = items
                .items
                .into_iter()
                .next()
                .ok_or_else(|| t("github.backup.path_not_file").to_string())?;
            if item.r#type != "file"
                || item.sha.len() != 40
                || !item.sha.bytes().all(|c| c.is_ascii_hexdigit())
            {
                return Err(t("github.backup.path_not_file").to_string());
            }
            Ok(Some(item.sha))
        }
        Err(error) if is_not_found(&error) => Ok(None),
        Err(error) => Err(describe_error(error, &target.token)),
    }
}

pub async fn download_snapshot(
    client: &Octocrab,
    target: &SyncTarget,
    sha: &str,
) -> Result<(SyncOutcome, Vec<u8>), String> {
    let (owner, repo) = target.owner_repo()?;
    let blob = client
        .git(owner, repo)
        .get_blob(sha)
        .await
        .map_err(|error| describe_error(error, &target.token))?;
    let file_bytes = if blob.encoding.eq_ignore_ascii_case("base64") {
        let encoded: Vec<_> = blob
            .content
            .bytes()
            .filter(|byte| !byte.is_ascii_whitespace())
            .collect();
        base64::engine::general_purpose::STANDARD
            .decode(encoded)
            .map_err(|_| t("github.backup.base64_invalid").to_string())?
    } else {
        blob.content.into_bytes()
    };
    let bytes = decode_backup(&file_bytes)?;
    Ok((target.outcome(), bytes))
}

fn decode_backup(body: &[u8]) -> Result<Vec<u8>, String> {
    if body.starts_with(b"SQLite format 3\0") {
        return Ok(body.to_vec());
    }
    let encoded: Vec<_> = body
        .iter()
        .copied()
        .filter(|byte| !byte.is_ascii_whitespace())
        .collect();
    base64::engine::general_purpose::STANDARD
        .decode(encoded)
        .map_err(|_| t("github.backup.base64_invalid").to_string())
}

pub async fn upload_snapshot(
    client: &Octocrab,
    target: &SyncTarget,
    database: &[u8],
    sha: Option<&str>,
) -> Result<SyncOutcome, String> {
    upload_to_branch(client, target, &target.branch, database, sha).await
}

async fn upload_to_branch(
    client: &Octocrab,
    target: &SyncTarget,
    branch: &str,
    database: &[u8],
    sha: Option<&str>,
) -> Result<SyncOutcome, String> {
    let encoded = encode_backup(database);
    let (owner, repo) = target.owner_repo()?;
    let handler = client.repos(owner, repo);
    // `create_file` / `update_file` base64-encode the bytes they receive; our
    // backup file itself contains the base64 text of the SQLite snapshot.
    let response = match sha {
        Some(sha) => handler
            .update_file(target.path.clone(), COMMIT_MESSAGE, encoded.as_bytes(), sha)
            .branch(branch)
            .send()
            .await,
        None => handler
            .create_file(target.path.clone(), COMMIT_MESSAGE, encoded.as_bytes())
            .branch(branch)
            .send()
            .await,
    }
    .map_err(|error| describe_error(error, &target.token))?;

    let mut outcome = target.outcome();
    if let Some(html_url) = response.content.html_url {
        if !html_url.trim().is_empty() {
            outcome.url = html_url;
        }
    }
    Ok(outcome)
}

fn network_error(error: &reqwest::Error) -> String {
    if error.is_timeout() {
        t("github.network.timeout").to_string()
    } else if error.is_connect() {
        t("github.network.connect_failed").to_string()
    } else {
        t_args("github.request.failed", &[error.to_string()])
    }
}

fn describe_github_error(status: StatusCode, message: &str) -> String {
    let detail = if message.trim().is_empty() {
        String::new()
    } else {
        t_args("github.detail", &[message.trim()])
    };
    match status.as_u16() {
        401 => t("github.error.token_invalid").to_string(),
        403 => {
            if message.to_ascii_lowercase().contains("rate limit") {
                t("github.error.rate_limit").to_string()
            } else {
                t_args("github.error.forbidden", &[detail])
            }
        }
        404 => t_args("github.error.not_found", &[detail]),
        409 => t_args("github.error.empty", &[detail]),
        422 => t_args("github.error.unprocessable", &[detail]),
        _ => t_args(
            "github.error.generic",
            &[status.as_u16().to_string(), detail],
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temp_config_path(label: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        std::env::temp_dir().join(format!(
            "super-todo-sync-{label}-{}-{nanos}.json",
            std::process::id()
        ))
    }

    fn cleanup(path: &PathBuf) {
        let _ = fs::remove_file(path);
        let _ = fs::remove_file(path.with_extension("json.tmp"));
    }

    fn settings(enabled: bool, token: &str, repository: &str) -> GithubSyncSettingsInput {
        GithubSyncSettingsInput {
            enabled,
            token: token.into(),
            repository: repository.into(),
            ..GithubSyncSettingsInput::default()
        }
    }

    #[test]
    fn settings_are_validated_persisted_and_token_stays_private() {
        let path = temp_config_path("settings");
        let mut store = GithubSyncStore::new(path.clone());
        assert_eq!(store.view(), GithubSyncConfigView::default());

        let err = store
            .save_settings(settings(true, "   ", "acme/repo"))
            .unwrap_err();
        assert!(err.contains("访问令牌"), "{err}");
        assert!(!path.exists(), "invalid settings must not be written");

        let err = store
            .save_settings(settings(true, "ghp_super_secret", ""))
            .unwrap_err();
        assert!(err.contains("owner/repo"), "{err}");

        let view = store
            .save_settings(GithubSyncSettingsInput {
                enabled: true,
                token: "  ghp_super_secret  ".into(),
                repository: "https://github.com/acme/super-todo.git".into(),
                branch: "release".into(),
                path: "/backups/todo.db.b64".into(),
                ..GithubSyncSettingsInput::default()
            })
            .unwrap();
        assert!(view.enabled);
        assert!(view.token_configured);
        assert_eq!(view.repository.as_deref(), Some("acme/super-todo"));
        assert_eq!(view.branch.as_deref(), Some("release"));
        assert_eq!(view.path.as_deref(), Some("backups/todo.db.b64"));
        assert!(!format!("{view:?}").contains("ghp_super_secret"));
        assert!(!serde_json::to_string(&view)
            .unwrap()
            .contains("ghp_super_secret"));

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(&path).unwrap().permissions().mode() & 0o777;
            assert_eq!(
                mode & 0o077,
                0,
                "config file must not be readable by others"
            );
        }

        let loaded = GithubSyncStore::load(path.clone()).unwrap();
        assert!(loaded.view().token_configured);
        let target = loaded.sync_target().unwrap();
        assert_eq!(target.token, "ghp_super_secret");
        assert_eq!(target.repository, "acme/super-todo");
        assert_eq!(target.branch, "release");
        assert_eq!(target.path, "backups/todo.db.b64");

        // An empty token field keeps the stored token.
        let mut store = loaded;
        let view = store
            .save_settings(GithubSyncSettingsInput {
                enabled: true,
                token: String::new(),
                repository: "acme/repo".into(),
                ..GithubSyncSettingsInput::default()
            })
            .unwrap();
        assert_eq!(view.repository.as_deref(), Some("acme/repo"));
        assert_eq!(store.sync_target().unwrap().token, "ghp_super_secret");

        let err = store
            .save_settings(settings(true, "", "bad/repo/name"))
            .unwrap_err();
        assert!(err.contains("owner/repo"), "{err}");

        let view = store
            .save_settings(GithubSyncSettingsInput {
                enabled: false,
                repository: "acme/repo".into(),
                ..GithubSyncSettingsInput::default()
            })
            .unwrap();
        assert!(!view.enabled);
        let err = store.sync_target().unwrap_err();
        assert!(err.contains("启用"), "{err}");
        cleanup(&path);
    }

    #[test]
    fn repository_settings_and_legacy_gist_config_are_safe() {
        let path = temp_config_path("repository");
        let mut store = GithubSyncStore::new(path.clone());
        store
            .save_settings(settings(true, "ghp_token", "acme/super-todo"))
            .unwrap();

        for invalid in ["acme", "acme/", "/repo", "a/b/c", "acme/re po"] {
            let err = store
                .save_settings(settings(true, "", invalid))
                .unwrap_err();
            assert!(err.contains("owner/repo"), "{invalid}: {err}");
        }

        let err = store
            .save_settings(GithubSyncSettingsInput {
                enabled: true,
                repository: "acme/repo".into(),
                branch: "../main".into(),
                ..GithubSyncSettingsInput::default()
            })
            .unwrap_err();
        assert!(err.contains("分支"), "{err}");

        let err = store
            .save_settings(GithubSyncSettingsInput {
                enabled: true,
                repository: "acme/repo".into(),
                path: "../todo.db".into(),
                ..GithubSyncSettingsInput::default()
            })
            .unwrap_err();
        assert!(err.contains("路径"), "{err}");

        // A config left behind by the removed Gist mode must not keep syncing.
        fs::write(
            &path,
            r#"{"enabled":true,"token":"ghp_old","gist_id":"abc123"}"#,
        )
        .unwrap();
        let legacy = GithubSyncStore::load(path.clone()).unwrap();
        assert!(!legacy.view().enabled);
        assert!(legacy.view().repository.is_none());
        cleanup(&path);
    }

    #[test]
    fn sync_results_update_the_view_and_persist_errors() {
        let path = temp_config_path("results");
        let mut store = GithubSyncStore::new(path.clone());
        store
            .save_settings(settings(true, "ghp_token", "acme/repo"))
            .unwrap();

        let target = store.sync_target().unwrap();
        let outcome = SyncOutcome {
            repository: "acme/repo".into(),
            url: "https://github.com/acme/repo/blob/main/super-todo.db.b64".into(),
            file_name: BACKUP_FILE_NAME.into(),
        };
        assert!(!store.is_target_bound(&target));
        store
            .record_sync_success(&target, &outcome, 1_800_000_000_000)
            .unwrap();
        assert!(store.is_target_bound(&target));
        let view = store.view();
        assert_eq!(view.last_sync_at, Some(1_800_000_000_000));
        assert_eq!(
            view.last_sync_url.as_deref(),
            Some("https://github.com/acme/repo/blob/main/super-todo.db.b64")
        );
        assert_eq!(view.last_sync_error, None);

        store.record_sync_failure("网络不可用");
        let reloaded = GithubSyncStore::load(path.clone()).unwrap();
        let view = reloaded.view();
        assert_eq!(view.last_sync_error.as_deref(), Some("网络不可用"));
        assert_eq!(store.sync_target().unwrap().token, "ghp_token");
        assert_eq!(view.last_sync_at, Some(1_800_000_000_000));
        assert!(reloaded.is_target_bound(&target));

        // Changing the repository keeps the old binding so the next sync
        // adopts the new repository's backup instead of overwriting it.
        store
            .save_settings(settings(true, "", "acme/other-repo"))
            .unwrap();
        assert!(!store.is_target_bound(&store.sync_target().unwrap()));
        assert!(store.is_target_bound(&target));

        // A following success clears the stored error and rebinds.
        let other = store.sync_target().unwrap();
        store
            .record_sync_success(&other, &outcome, 1_800_000_100_000)
            .unwrap();
        assert!(store.is_target_bound(&other));
        assert!(!store.is_target_bound(&target));
        let view = GithubSyncStore::load(path.clone()).unwrap().view();
        assert_eq!(view.last_sync_error, None);
        assert_eq!(view.last_sync_at, Some(1_800_000_100_000));
        cleanup(&path);
    }

    #[test]
    fn downloads_original_base64_backups_and_binary_sqlite() {
        let bytes = b"SQLite format 3\0demo";
        let encoded = format!("  {}\n", encode_backup(bytes));
        assert_eq!(decode_backup(encoded.as_bytes()).unwrap(), bytes);
        assert_eq!(decode_backup(bytes).unwrap(), bytes);
        assert!(decode_backup(b"broken!").is_err());
    }

    #[test]
    fn redaction_hides_the_token() {
        assert_eq!(redact("token=ghp_secret", "ghp_secret"), "token=***");
        assert_eq!(redact("plain error", ""), "plain error");
    }

    #[test]
    fn repository_creation_targets_the_requested_owner() {
        assert_eq!(
            repository_creation_targets("acme", Some("acme")),
            vec![RepoCreationTarget::User]
        );
        assert_eq!(
            repository_creation_targets("acme", Some("ACME")),
            vec![RepoCreationTarget::User]
        );
        assert_eq!(
            repository_creation_targets("team", Some("acme")),
            vec![RepoCreationTarget::Org]
        );
        assert_eq!(
            repository_creation_targets("acme", None),
            vec![RepoCreationTarget::Org, RepoCreationTarget::User]
        );
    }

    #[test]
    fn empty_repository_errors_are_detected() {
        assert!(is_empty_repository_error("Git Repository is empty."));
        assert!(is_empty_repository_error("git repository is empty"));
        assert!(!is_empty_repository_error("sha does not match"));
    }

    #[test]
    fn github_errors_are_actionable() {
        assert!(describe_github_error(StatusCode::UNAUTHORIZED, "").contains("令牌无效"));
        assert!(describe_github_error(
            StatusCode::FORBIDDEN,
            "rate limit exceeded"
        )
        .contains("过于频繁"));
        assert!(describe_github_error(StatusCode::NOT_FOUND, "").contains("仓库、分支或文件"));
        assert!(describe_github_error(
            StatusCode::UNPROCESSABLE_ENTITY,
            "invalid"
        )
        .contains("invalid"));
        assert!(describe_github_error(
            StatusCode::FORBIDDEN,
            "Resource not accessible"
        )
        .contains("Contents"));
    }

    #[test]
    fn legacy_single_repository_config_is_migrated() {
        let path = temp_config_path("migrate");
        fs::write(
            &path,
            r#"{
                "enabled": true,
                "token": "ghp_legacy",
                "repository": "acme/legacy",
                "branch": "release",
                "path": "backups/todo.db.b64",
                "last_sync_at": 1800000000000,
                "last_sync_url": "https://github.com/acme/legacy/blob/release/backups/todo.db.b64",
                "bound_target": "acme/legacy|release|backups/todo.db.b64"
            }"#,
        )
        .unwrap();

        let loaded = GithubSyncStore::load(path.clone()).unwrap();
        let view = loaded.view();
        assert_eq!(view.active_id.as_deref(), Some("p1"));
        assert_eq!(view.profiles.len(), 1);
        assert_eq!(view.profiles[0].name, "acme/legacy");
        assert!(view.profiles[0].token_configured);
        assert_eq!(view.repository.as_deref(), Some("acme/legacy"));
        assert_eq!(view.branch.as_deref(), Some("release"));
        assert_eq!(view.last_sync_at, Some(1_800_000_000_000));
        assert_eq!(loaded.sync_target().unwrap().token, "ghp_legacy");

        let persisted: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(persisted["active_id"], "p1");
        assert_eq!(persisted["profiles"].as_array().unwrap().len(), 1);
        assert!(persisted.get("repository").is_none());
        cleanup(&path);
    }

    #[test]
    fn repository_targets_use_separate_data_files() {
        let data_dir = Path::new("/tmp/super-todo-data");
        let first = target_db_path(data_dir, "acme/one|main|super-todo.db.b64");
        let again = target_db_path(data_dir, "acme/one|main|super-todo.db.b64");
        let second = target_db_path(data_dir, "acme/two|main|super-todo.db.b64");
        let other_branch = target_db_path(data_dir, "acme/one|dev|super-todo.db.b64");
        assert_eq!(first, again);
        assert_ne!(first, second);
        assert_ne!(first, other_branch);
        assert_ne!(first.parent(), second.parent());
        assert_ne!(first.parent(), other_branch.parent());
        assert!(first.starts_with(data_dir.join("repos")));
        assert_eq!(first.file_name().unwrap(), "super-todo.db");
    }

    #[test]
    fn multiple_profiles_can_be_created_selected_pinned_and_deleted() {
        let path = temp_config_path("profiles");
        let mut store = GithubSyncStore::new(path.clone());
        let view = store
            .save_settings(settings(true, "ghp_one", "acme/one"))
            .unwrap();
        assert_eq!(view.active_id.as_deref(), Some("p1"));
        assert_eq!(view.profiles.len(), 1);

        let view = store
            .create_profile(GithubSyncSettingsInput {
                enabled: true,
                token: "ghp_two".into(),
                repository: "acme/two".into(),
                branch: "dev".into(),
                path: "two.db.b64".into(),
                name: "Work".into(),
            })
            .unwrap();
        assert!(view.enabled);
        assert_eq!(view.active_id.as_deref(), Some("p2"));
        assert_eq!(view.profiles.len(), 2);
        assert_eq!(view.repository.as_deref(), Some("acme/two"));
        assert_eq!(view.profiles[1].name, "Work");
        assert_eq!(store.sync_target().unwrap().token, "ghp_two");

        let first = store.view().profiles[0].id.clone();
        let view = store.select_profile(&first).unwrap();
        assert_eq!(view.active_id.as_deref(), Some(first.as_str()));
        assert_eq!(view.repository.as_deref(), Some("acme/one"));
        let target = store.sync_target().unwrap();
        assert_eq!(target.token, "ghp_one");

        let outcome = SyncOutcome {
            repository: "acme/one".into(),
            url: "https://github.com/acme/one/blob/main/super-todo.db.b64".into(),
            file_name: BACKUP_FILE_NAME.into(),
        };
        store
            .record_sync_success(&target, &outcome, 1_800_000_000_000)
            .unwrap();
        assert!(store.is_target_bound(&target));
        store.clear_profile_binding(&first).unwrap();
        assert!(!store.is_target_bound(&target));

        let second = store.view().profiles[1].id.clone();
        store.select_profile(&second).unwrap();
        assert!(!store.is_target_bound(&target));
        let view = store.set_profile_pinned(&second, true).unwrap();
        assert!(view.profiles.iter().any(|p| p.id == second && p.pinned));

        // A late result for another target updates that profile, not the active one.
        store.record_sync_success(&target, &outcome, 1_800_000_200_000).unwrap();
        assert_eq!(store.view().last_sync_at, None);

        let view = store.delete_profile(&second).unwrap();
        assert_eq!(view.active_id.as_deref(), Some("p1"));
        assert_eq!(view.profiles.len(), 1);
        let err = store.delete_profile("p1").unwrap_err();
        assert!(err.contains("至少保留"), "{err}");

        let reloaded = GithubSyncStore::load(path.clone()).unwrap().view();
        assert_eq!(reloaded.profiles.len(), 1);
        assert_eq!(reloaded.repository.as_deref(), Some("acme/one"));
        cleanup(&path);
    }

    #[test]
    fn ref_sha_extracts_the_commit_sha() {
        let object = Object::Commit {
            sha: "abc123".into(),
            url: "https://api.github.com/git/commits/abc123"
                .parse()
                .unwrap(),
        };
        assert_eq!(ref_sha(&object).as_deref(), Some("abc123"));
    }
}
