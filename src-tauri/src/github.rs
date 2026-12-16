//! Optional GitHub repository synchronization.
//!
//! The whole local SQLite database is exported with `VACUUM INTO`, base64
//! encoded and committed as a single file in a **Git repository**. Only
//! `reqwest` + rustls is used, so this module builds and runs on macOS, Windows
//! and Linux without OpenSSL or other platform TLS libraries.

use std::fs;
use std::path::PathBuf;
use std::time::Duration;

use base64::Engine as _;
use reqwest::header::ACCEPT;
use reqwest::StatusCode;
use serde::{Deserialize, Serialize};
use super_todo_core::{tf, tr, GithubSyncConfigView, GithubSyncSettingsInput};

pub const BACKUP_FILE_NAME: &str = "super-todo.db.b64";
pub const DEFAULT_BRANCH: &str = "main";
const COMMIT_MESSAGE: &str = "Update Super Todo backup";
const API_BASE: &str = "https://api.github.com";
const CONFIG_FILE_NAME: &str = "github-sync.json";

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct StoredConfig {
    #[serde(default)]
    enabled: bool,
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
        let raw =
            fs::read_to_string(&path).map_err(|error| {
        tf(
            format!("无法读取同步配置：{error}"),
            format!("Could not read the sync settings: {error}"),
        )
    })?;
        let mut config: StoredConfig =
            serde_json::from_str(&raw).map_err(|error| {
        tf(
            format!("同步配置格式无效：{error}"),
            format!("Invalid sync settings format: {error}"),
        )
    })?;
        // Configs from the removed Gist mode have no repository; keep them from
        // launching automatic uploads that can never succeed.
        if config.enabled && config.repository.is_none() {
            config.enabled = false;
        }
        Ok(Self { path, config })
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
        GithubSyncConfigView {
            enabled: self.config.enabled,
            token_configured: self
                .config
                .token
                .as_ref()
                .is_some_and(|token| !token.trim().is_empty()),
            repository: self.config.repository.clone(),
            branch: self.config.branch.clone(),
            path: self.config.path.clone(),
            last_sync_at: self.config.last_sync_at,
            last_sync_url: self.config.last_sync_url.clone(),
            last_sync_error: self.config.last_sync_error.clone(),
        }
    }

    pub fn save_settings(
        &mut self,
        input: GithubSyncSettingsInput,
    ) -> Result<GithubSyncConfigView, String> {
        let token_input = input.token.trim();
        let token = if token_input.is_empty() {
            self.config.token.clone()
        } else {
            Some(token_input.to_string())
        };
        let has_token = token
            .as_ref()
            .is_some_and(|stored| !stored.trim().is_empty());
        if input.enabled && !has_token {
            return Err(tr(
                "启用 GitHub 同步前，请先填写访问令牌",
                "Enter an access token before enabling GitHub sync",
            )
            .to_string());
        }

        let repository = normalize_repository(&input.repository)?;
        let branch = normalize_branch(&input.branch)?;
        let path = normalize_path(&input.path)?;
        if input.enabled && repository.is_none() {
            return Err(tr(
                "启用仓库同步前，请填写仓库，例如 owner/repo",
                "Enter a repository such as owner/repo before enabling sync",
            )
            .to_string());
        }

        let changed = repository != self.config.repository
            || branch != self.config.branch
            || path != self.config.path;
        let was_enabled = self.config.enabled;
        self.config.enabled = input.enabled;
        self.config.token = token;
        self.config.repository = repository;
        self.config.branch = branch;
        self.config.path = path;
        if changed {
            self.config.last_sync_at = None;
            self.config.last_sync_url = None;
            self.config.last_sync_error = None;
        }
        if !input.enabled || !was_enabled {
            self.config.last_sync_error = None;
        }
        self.persist()?;
        Ok(self.view())
    }

    /// Returns the token and destination for an upload, or a human-readable
    /// reason why syncing is not available right now.
    pub fn sync_target(&self) -> Result<SyncTarget, String> {
        if !self.config.enabled {
            return Err(tr(
                "请先在同步设置中启用 GitHub 同步",
                "Enable GitHub sync in the sync settings first",
            )
            .to_string());
        }
        let Some(token) = self
            .config
            .token
            .as_ref()
            .map(|value| value.trim())
            .filter(|value| !value.is_empty())
        else {
            return Err(tr("尚未配置 GitHub 访问令牌", "No GitHub access token is configured").to_string());
        };
        let Some(repository) = self.config.repository.clone() else {
            return Err(tr(
                "尚未配置同步仓库，请填写 owner/repo",
                "No sync repository is configured; enter owner/repo",
            )
            .to_string());
        };
        Ok(SyncTarget {
            token: token.to_string(),
            repository,
            branch: self
                .config
                .branch
                .clone()
                .unwrap_or_else(|| DEFAULT_BRANCH.to_string()),
            path: self
                .config
                .path
                .clone()
                .unwrap_or_else(|| BACKUP_FILE_NAME.to_string()),
        })
    }

    pub fn record_sync_success(
        &mut self,
        outcome: &SyncOutcome,
        synced_at: i64,
    ) -> Result<(), String> {
        self.config.last_sync_at = Some(synced_at);
        self.config.last_sync_url = Some(outcome.url.clone());
        self.config.last_sync_error = None;
        self.persist()
    }

    /// Best-effort persistence of the latest error so the UI can display it
    /// after reopening the app. The original sync error is still returned.
    pub fn record_sync_failure(&mut self, message: &str) {
        self.config.last_sync_error = Some(message.to_string());
        let _ = self.persist();
    }

    fn persist(&self) -> Result<(), String> {
        if let Some(parent) = self.path.parent() {
            fs::create_dir_all(parent).map_err(|error| {
            tf(
                format!("无法创建同步配置目录：{error}"),
                format!("Could not create the sync settings directory: {error}"),
            )
        })?;
        }
        let payload = serde_json::to_vec_pretty(&self.config)
            .map_err(|error| {
                tf(
                    format!("无法序列化同步配置：{error}"),
                    format!("Could not serialize the sync settings: {error}"),
                )
            })?;
        let temp_path = self.path.with_extension("json.tmp");
        fs::write(&temp_path, payload).map_err(|error| {
            tf(
                format!("无法写入同步配置：{error}"),
                format!("Could not write the sync settings: {error}"),
            )
        })?;

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&temp_path, fs::Permissions::from_mode(0o600))
                .map_err(|error| {
                tf(
                    format!("无法设置同步配置权限：{error}"),
                    format!("Could not set sync settings permissions: {error}"),
                )
            })?;
        }

        match fs::rename(&temp_path, &self.path) {
            Ok(()) => Ok(()),
            Err(error) => {
                // Windows cannot rename over an existing file; replace it
                // explicitly there. On Unix the rename is atomic.
                if cfg!(windows) && self.path.exists() {
                    let _ = fs::remove_file(&self.path);
                    fs::rename(&temp_path, &self.path)
                        .map_err(|error| {
                tf(
                    format!("无法保存同步配置：{error}"),
                    format!("Could not save the sync settings: {error}"),
                )
            })
                } else {
                    let _ = fs::remove_file(&temp_path);
                    Err(tf(
                format!("无法保存同步配置：{error}"),
                format!("Could not save the sync settings: {error}"),
            ))
                }
            }
        }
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
        return Err(tr("仓库格式不正确，应为 owner/repo", "Invalid repository format; use owner/repo").to_string());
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
        return Err(tr("分支名称格式不正确", "Invalid branch name").to_string());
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
        return Err(tr("仓库文件路径格式不正确", "Invalid repository file path").to_string());
    }
    Ok(Some(value.to_string()))
}

// ---------------------------------------------------------------- HTTP upload

#[derive(Serialize)]
struct RepositoryFilePayload<'a> {
    message: &'a str,
    content: &'a str,
    branch: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    sha: Option<&'a str>,
}

#[derive(Deserialize)]
struct GithubErrorBody {
    #[serde(default)]
    message: String,
}

#[derive(Deserialize)]
pub struct RepositoryContentResponse {
    pub sha: String,
    #[serde(rename = "type")]
    kind: String,
}

#[derive(Deserialize)]
struct RepositoryWriteResponse {
    #[serde(default)]
    content: Option<RepositoryContentUrl>,
}

#[derive(Deserialize)]
struct RepositoryContentUrl {
    #[serde(default)]
    html_url: String,
}

pub fn encode_backup(database: &[u8]) -> String {
    base64::engine::general_purpose::STANDARD.encode(database)
}

fn repository_payload<'a>(
    encoded: &'a str,
    branch: &'a str,
    sha: Option<&'a str>,
) -> RepositoryFilePayload<'a> {
    RepositoryFilePayload {
        message: COMMIT_MESSAGE,
        content: encoded,
        branch,
        sha,
    }
}

pub fn client() -> Result<reqwest::Client, String> {
    reqwest::Client::builder()
        .user_agent(format!("SuperTodo/{}", env!("CARGO_PKG_VERSION")))
        .connect_timeout(Duration::from_secs(10))
        .timeout(Duration::from_secs(45))
        .build()
        .map_err(|error| {
            tf(
                format!("无法初始化网络客户端：{error}"),
                format!("Could not initialize the network client: {error}"),
            )
        })
}

impl SyncTarget {
    fn contents_url(&self) -> String {
        format!(
            "{API_BASE}/repos/{}/contents/{}",
            self.repository, self.path
        )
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

pub async fn remote_sha(
    client: &reqwest::Client,
    target: &SyncTarget,
) -> Result<Option<String>, String> {
    let existing = client
        .get(target.contents_url())
        .query(&[("ref", &target.branch)])
        .bearer_auth(&target.token)
        .header(ACCEPT, "application/vnd.github.object+json")
        .header("X-GitHub-Api-Version", "2022-11-28")
        .send()
        .await
        .map_err(|error| network_error(&error))?;
    let status = existing.status();
    let body = existing
        .text()
        .await
        .map_err(|error| {
            tf(
                format!("读取 GitHub 响应失败：{error}"),
                format!("Could not read the GitHub response: {error}"),
            )
        })?;
    if status == StatusCode::NOT_FOUND {
        return Ok(None);
    }
    if !status.is_success() {
        return Err(describe_github_error(status, &body));
    }
    let parsed: RepositoryContentResponse =
        serde_json::from_str(&body).map_err(|error| {
        tf(
            format!("无法解析仓库文件信息：{error}"),
            format!("Could not parse the repository file info: {error}"),
        )
    })?;
    if parsed.kind != "file"
        || parsed.sha.len() != 40
        || !parsed.sha.bytes().all(|c| c.is_ascii_hexdigit())
    {
        return Err(tr("GitHub 备份路径必须指向文件", "The GitHub backup path must point to a file").to_string());
    }
    Ok(Some(parsed.sha))
}

pub async fn download_snapshot(
    client: &reqwest::Client,
    target: &SyncTarget,
    sha: &str,
) -> Result<(SyncOutcome, Vec<u8>), String> {
    let response = client
        .get(format!(
            "{API_BASE}/repos/{}/git/blobs/{sha}",
            target.repository
        ))
        .bearer_auth(&target.token)
        .header(ACCEPT, "application/vnd.github.raw+json")
        .header("X-GitHub-Api-Version", "2022-11-28")
        .send()
        .await
        .map_err(|error| network_error(&error))?;
    let status = response.status();
    let body = response
        .bytes()
        .await
        .map_err(|error| network_error(&error))?;
    if !status.is_success() {
        return Err(describe_github_error(
            status,
            &String::from_utf8_lossy(&body),
        ));
    }
    let bytes = decode_backup(&body)?;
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
        .map_err(|_| tr("GitHub 备份的 Base64 格式无效", "The GitHub backup is not valid Base64").to_string())
}

pub async fn upload_snapshot(
    client: &reqwest::Client,
    target: &SyncTarget,
    database: &[u8],
    sha: Option<&str>,
) -> Result<SyncOutcome, String> {
    let encoded = encode_backup(database);
    let payload = repository_payload(&encoded, &target.branch, sha);
    let response = client
        .put(target.contents_url())
        .bearer_auth(&target.token)
        .header(ACCEPT, "application/vnd.github+json")
        .header("X-GitHub-Api-Version", "2022-11-28")
        .json(&payload)
        .send()
        .await
        .map_err(|error| network_error(&error))?;
    let status = response.status();
    let body = response
        .text()
        .await
        .map_err(|error| {
            tf(
                format!("读取 GitHub 响应失败：{error}"),
                format!("Could not read the GitHub response: {error}"),
            )
        })?;
    if !status.is_success() {
        return Err(describe_github_error(status, &body));
    }

    let content = serde_json::from_str::<RepositoryWriteResponse>(&body)
        .ok()
        .and_then(|value| value.content)
        .ok_or_else(|| tr("GitHub 未返回上传后的文件信息", "GitHub did not return file info after upload").to_string())?;
    let mut outcome = target.outcome();
    if !content.html_url.trim().is_empty() {
        outcome.url = content.html_url;
    }
    Ok(outcome)
}

fn network_error(error: &reqwest::Error) -> String {
    if error.is_timeout() {
        tr("连接 GitHub 超时，请检查网络后重试", "Connecting to GitHub timed out; check your network and retry").to_string()
    } else if error.is_connect() {
        tr("无法连接 GitHub，请检查网络后重试", "Could not reach GitHub; check your network and retry").to_string()
    } else {
        tf(format!("请求 GitHub 失败：{error}"), format!("GitHub request failed: {error}"))
    }
}

fn describe_github_error(status: StatusCode, body: &str) -> String {
    let message = serde_json::from_str::<GithubErrorBody>(body)
        .map(|parsed| parsed.message)
        .unwrap_or_default();
    let detail = if message.trim().is_empty() {
        String::new()
    } else {
        tf(format!("：{}", message.trim()), format!(": {}", message.trim()))
    };
    match status.as_u16() {
        401 => tr(
            "GitHub 令牌无效或已过期（HTTP 401），请重新生成并更新访问令牌",
            "The GitHub token is invalid or expired (HTTP 401); generate a new one and update it",
        )
        .to_string(),
        403 => {
            if message.to_ascii_lowercase().contains("rate limit") {
                tr("GitHub API 请求过于频繁，请稍后再试", "GitHub API rate limit reached; try again later").to_string()
            } else {
                tf(
                    format!("GitHub 拒绝访问（HTTP 403），请确认令牌具有该仓库的 Contents 读写权限{detail}"),
                    format!("GitHub denied access (HTTP 403); make sure the token has Contents read/write access to this repository{detail}"),
                )
            }
        }
        404 => {
            tf(
                format!("找不到仓库、分支或文件（HTTP 404），请检查 owner/repo、分支和文件路径{detail}"),
                format!("Repository, branch or file not found (HTTP 404); check owner/repo, branch and file path{detail}"),
            )
        }
        409 => tf(
            format!("GitHub 仓库当前为空或发生冲突（HTTP 409）{detail}"),
            format!("The GitHub repository is empty or conflicted (HTTP 409){detail}"),
        ),
        422 => {
            tf(
                format!("GitHub 拒绝了仓库同步请求（HTTP 422），请确认分支已存在且文件路径有效{detail}"),
                format!("GitHub rejected the sync request (HTTP 422); make sure the branch exists and the file path is valid{detail}"),
            )
        }
        _ => tf(
            format!("GitHub 同步失败（HTTP {}）{detail}", status.as_u16()),
            format!("GitHub sync failed (HTTP {}){detail}", status.as_u16()),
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
        assert!(view.token_configured);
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
        assert!(!legacy.view().repository.is_some());
        cleanup(&path);
    }

    #[test]
    fn sync_results_update_the_view_and_persist_errors() {
        let path = temp_config_path("results");
        let mut store = GithubSyncStore::new(path.clone());
        store
            .save_settings(settings(true, "ghp_token", "acme/repo"))
            .unwrap();

        let outcome = SyncOutcome {
            repository: "acme/repo".into(),
            url: "https://github.com/acme/repo/blob/main/super-todo.db.b64".into(),
            file_name: BACKUP_FILE_NAME.into(),
        };
        store
            .record_sync_success(&outcome, 1_800_000_000_000)
            .unwrap();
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
        assert!(view.token_configured);
        assert_eq!(view.last_sync_at, Some(1_800_000_000_000));

        // A following success clears the stored error.
        store
            .record_sync_success(&outcome, 1_800_000_100_000)
            .unwrap();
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
    fn repository_payload_updates_an_existing_file_with_its_sha() {
        assert_eq!(encode_backup(b"hello"), "aGVsbG8=");
        let encoded = encode_backup(b"SQLite format 3\0demo");
        let create = serde_json::to_value(repository_payload(&encoded, "main", None)).unwrap();
        assert_eq!(create["message"], COMMIT_MESSAGE);
        assert_eq!(create["content"], encoded);
        assert_eq!(create["branch"], "main");
        assert!(create.get("sha").is_none());
        assert!(!create.to_string().contains("token"));

        let update =
            serde_json::to_value(repository_payload(&encoded, "release", Some("abc123"))).unwrap();
        assert_eq!(update["sha"], "abc123");
        assert_eq!(update["branch"], "release");
    }

    #[test]
    fn github_errors_are_actionable() {
        assert!(describe_github_error(StatusCode::UNAUTHORIZED, "").contains("令牌无效"));
        assert!(describe_github_error(
            StatusCode::FORBIDDEN,
            r#"{"message":"rate limit exceeded"}"#
        )
        .contains("过于频繁"));
        assert!(describe_github_error(StatusCode::NOT_FOUND, "").contains("仓库、分支或文件"));
        assert!(describe_github_error(
            StatusCode::UNPROCESSABLE_ENTITY,
            r#"{"message":"invalid"}"#
        )
        .contains("invalid"));
        assert!(describe_github_error(
            StatusCode::FORBIDDEN,
            r#"{"message":"Resource not accessible"}"#
        )
        .contains("Contents"));
    }
}
