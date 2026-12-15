//! Optional GitHub remote backup.
//!
//! The whole local SQLite database is exported with `VACUUM INTO`, base64
//! encoded and stored either in a **private GitHub Gist** or as a single file
//! in a **Git repository**. Only `reqwest` + rustls is used, so this module
//! builds and runs on macOS, Windows and Linux without OpenSSL or other
//! platform TLS libraries.

use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;
use std::time::Duration;

use base64::Engine as _;
use reqwest::header::{ACCEPT, AUTHORIZATION};
use reqwest::StatusCode;
use serde::{Deserialize, Serialize};
use super_todo_core::{GithubSyncConfigView, GithubSyncSettingsInput, GithubSyncTarget};

pub const GIST_FILE_NAME: &str = "super-todo.db.b64";
pub const DEFAULT_BRANCH: &str = "main";
const GIST_DESCRIPTION: &str = "Super Todo private SQLite backup";
const REPOSITORY_COMMIT_MESSAGE: &str = "Update Super Todo backup";
const API_BASE: &str = "https://api.github.com";
const CONFIG_FILE_NAME: &str = "github-sync.json";

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct StoredConfig {
    #[serde(default)]
    target: GithubSyncTarget,
    #[serde(default)]
    enabled: bool,
    #[serde(default)]
    token: Option<String>,
    #[serde(default)]
    gist_id: Option<String>,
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
pub enum SyncDestination {
    Gist {
        gist_id: Option<String>,
    },
    Repository {
        repository: String,
        branch: String,
        path: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SyncTarget {
    pub token: String,
    pub destination: SyncDestination,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UploadOutcome {
    pub target: GithubSyncTarget,
    pub gist_id: Option<String>,
    pub location: String,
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
            fs::read_to_string(&path).map_err(|error| format!("无法读取同步配置：{error}"))?;
        let config: StoredConfig =
            serde_json::from_str(&raw).map_err(|error| format!("同步配置格式无效：{error}"))?;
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
            target: self.config.target,
            enabled: self.config.enabled,
            token_configured: self
                .config
                .token
                .as_ref()
                .is_some_and(|token| !token.trim().is_empty()),
            gist_id: self.config.gist_id.clone(),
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
            return Err("启用 GitHub 同步前，请先填写访问令牌".to_string());
        }

        let gist_id = normalize_gist_id(&input.gist_id)?;
        let repository = normalize_repository(&input.repository)?;
        let branch = normalize_branch(&input.branch)?;
        let path = normalize_path(&input.path)?;

        if input.target == GithubSyncTarget::Repository
            && repository.is_none()
            && (input.enabled || !input.repository.trim().is_empty())
        {
            return Err("启用仓库同步前，请填写仓库，例如 owner/repo".to_string());
        }

        let changed = input.target != self.config.target
            || gist_id != self.config.gist_id
            || repository != self.config.repository
            || branch != self.config.branch
            || path != self.config.path;
        let was_enabled = self.config.enabled;
        self.config.target = input.target;
        self.config.enabled = input.enabled;
        self.config.token = token;
        self.config.gist_id = gist_id;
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
            return Err("请先在同步设置中启用 GitHub 同步".to_string());
        }
        let Some(token) = self
            .config
            .token
            .as_ref()
            .map(|value| value.trim())
            .filter(|value| !value.is_empty())
        else {
            return Err("尚未配置 GitHub 访问令牌".to_string());
        };
        let destination = match self.config.target {
            GithubSyncTarget::Gist => SyncDestination::Gist {
                gist_id: self.config.gist_id.clone(),
            },
            GithubSyncTarget::Repository => {
                let Some(repository) = self.config.repository.clone() else {
                    return Err("尚未配置同步仓库，请填写 owner/repo".to_string());
                };
                SyncDestination::Repository {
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
                        .unwrap_or_else(|| GIST_FILE_NAME.to_string()),
                }
            }
        };
        Ok(SyncTarget {
            token: token.to_string(),
            destination,
        })
    }

    pub fn record_sync_success(
        &mut self,
        outcome: &UploadOutcome,
        synced_at: i64,
    ) -> Result<(), String> {
        if let Some(gist_id) = outcome.gist_id.clone() {
            self.config.gist_id = Some(gist_id);
        }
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
            fs::create_dir_all(parent).map_err(|error| format!("无法创建同步配置目录：{error}"))?;
        }
        let payload = serde_json::to_vec_pretty(&self.config)
            .map_err(|error| format!("无法序列化同步配置：{error}"))?;
        let temp_path = self.path.with_extension("json.tmp");
        fs::write(&temp_path, payload).map_err(|error| format!("无法写入同步配置：{error}"))?;

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&temp_path, fs::Permissions::from_mode(0o600))
                .map_err(|error| format!("无法设置同步配置权限：{error}"))?;
        }

        match fs::rename(&temp_path, &self.path) {
            Ok(()) => Ok(()),
            Err(error) => {
                // Windows cannot rename over an existing file; replace it
                // explicitly there. On Unix the rename is atomic.
                if cfg!(windows) && self.path.exists() {
                    let _ = fs::remove_file(&self.path);
                    fs::rename(&temp_path, &self.path)
                        .map_err(|error| format!("无法保存同步配置：{error}"))
                } else {
                    let _ = fs::remove_file(&temp_path);
                    Err(format!("无法保存同步配置：{error}"))
                }
            }
        }
    }
}

fn normalize_gist_id(raw: &str) -> Result<Option<String>, String> {
    let gist_raw = raw.trim();
    if !gist_raw.is_empty() && !gist_raw.chars().all(|c| c.is_ascii_hexdigit()) {
        return Err("Gist ID 格式不正确，应为十六进制字符".to_string());
    }
    Ok(if gist_raw.is_empty() {
        None
    } else {
        Some(gist_raw.to_ascii_lowercase())
    })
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
        return Err("仓库格式不正确，应为 owner/repo".to_string());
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
        return Err("分支名称格式不正确".to_string());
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
        return Err("仓库文件路径格式不正确".to_string());
    }
    Ok(Some(value.to_string()))
}

// ---------------------------------------------------------------- HTTP upload

#[derive(Serialize)]
struct GistFile<'a> {
    content: &'a str,
}

#[derive(Serialize)]
struct GistPayload<'a> {
    #[serde(skip_serializing_if = "Option::is_none")]
    description: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    public: Option<bool>,
    files: BTreeMap<&'a str, GistFile<'a>>,
}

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
struct GistResponse {
    #[serde(default)]
    id: String,
    #[serde(default)]
    html_url: String,
}

#[derive(Deserialize)]
struct RepositoryContentResponse {
    #[serde(default)]
    sha: String,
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

fn gist_payload(encoded: &str, create: bool) -> GistPayload<'_> {
    let mut files = BTreeMap::new();
    files.insert(GIST_FILE_NAME, GistFile { content: encoded });
    GistPayload {
        description: Some(GIST_DESCRIPTION),
        public: create.then_some(false),
        files,
    }
}

fn repository_payload<'a>(
    encoded: &'a str,
    branch: &'a str,
    sha: Option<&'a str>,
) -> RepositoryFilePayload<'a> {
    RepositoryFilePayload {
        message: REPOSITORY_COMMIT_MESSAGE,
        content: encoded,
        branch,
        sha,
    }
}

/// Uploads a raw SQLite snapshot to the configured Gist or repository file.
pub async fn upload_snapshot(
    target: &SyncTarget,
    database: &[u8],
) -> Result<UploadOutcome, String> {
    let encoded = encode_backup(database);
    let client = reqwest::Client::builder()
        .user_agent(format!("SuperTodo/{}", env!("CARGO_PKG_VERSION")))
        .connect_timeout(Duration::from_secs(10))
        .timeout(Duration::from_secs(45))
        .build()
        .map_err(|error| format!("无法初始化网络客户端：{error}"))?;

    match &target.destination {
        SyncDestination::Gist { gist_id } => {
            upload_gist(&client, &target.token, gist_id.as_deref(), &encoded).await
        }
        SyncDestination::Repository {
            repository,
            branch,
            path,
        } => upload_repository(&client, &target.token, repository, branch, path, &encoded).await,
    }
}

async fn upload_gist(
    client: &reqwest::Client,
    token: &str,
    gist_id: Option<&str>,
    encoded: &str,
) -> Result<UploadOutcome, String> {
    let updating = gist_id.is_some();
    let payload = gist_payload(encoded, !updating);
    let mut request = match gist_id {
        Some(id) => client.patch(format!("{API_BASE}/gists/{id}")),
        None => client.post(format!("{API_BASE}/gists")),
    };
    request = request
        .header(AUTHORIZATION, format!("Bearer {token}"))
        .header(ACCEPT, "application/vnd.github+json")
        .header("X-GitHub-Api-Version", "2022-11-28")
        .json(&payload);

    let response = request
        .send()
        .await
        .map_err(|error| network_error(&error))?;
    let status = response.status();
    let body = response
        .text()
        .await
        .map_err(|error| format!("读取 GitHub 响应失败：{error}"))?;
    if !status.is_success() {
        return Err(describe_github_error(
            status,
            GithubSyncTarget::Gist,
            updating,
            &body,
        ));
    }

    let parsed: GistResponse = serde_json::from_str(&body)
        .map_err(|error| format!("无法解析 GitHub 返回内容：{error}"))?;
    if parsed.id.trim().is_empty() {
        return Err("GitHub 返回了空的 Gist ID".to_string());
    }
    let gist_url = if parsed.html_url.trim().is_empty() {
        format!("https://gist.github.com/{}", parsed.id)
    } else {
        parsed.html_url
    };
    Ok(UploadOutcome {
        target: GithubSyncTarget::Gist,
        gist_id: Some(parsed.id.clone()),
        location: parsed.id,
        url: gist_url,
        file_name: GIST_FILE_NAME.to_string(),
    })
}

async fn upload_repository(
    client: &reqwest::Client,
    token: &str,
    repository: &str,
    branch: &str,
    path: &str,
    encoded: &str,
) -> Result<UploadOutcome, String> {
    let auth = format!("Bearer {token}");
    let contents_url = format!("{API_BASE}/repos/{repository}/contents/{path}");

    let existing = client
        .get(&contents_url)
        .query(&[("ref", branch)])
        .header(AUTHORIZATION, &auth)
        .header(ACCEPT, "application/vnd.github+json")
        .header("X-GitHub-Api-Version", "2022-11-28")
        .send()
        .await
        .map_err(|error| network_error(&error))?;
    let status = existing.status();
    let body = existing
        .text()
        .await
        .map_err(|error| format!("读取 GitHub 响应失败：{error}"))?;
    let sha = if status == StatusCode::NOT_FOUND {
        None
    } else if status.is_success() {
        let parsed: RepositoryContentResponse = serde_json::from_str(&body)
            .map_err(|error| format!("无法解析仓库文件信息：{error}"))?;
        (!parsed.sha.trim().is_empty()).then_some(parsed.sha)
    } else {
        return Err(describe_github_error(
            status,
            GithubSyncTarget::Repository,
            true,
            &body,
        ));
    };

    let payload = repository_payload(encoded, branch, sha.as_deref());
    let response = client
        .put(&contents_url)
        .header(AUTHORIZATION, &auth)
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
        .map_err(|error| format!("读取 GitHub 响应失败：{error}"))?;
    if !status.is_success() {
        return Err(describe_github_error(
            status,
            GithubSyncTarget::Repository,
            sha.is_some(),
            &body,
        ));
    }

    let parsed = serde_json::from_str::<RepositoryWriteResponse>(&body).ok();
    let url = parsed
        .and_then(|value| value.content)
        .map(|content| content.html_url)
        .filter(|value| !value.trim().is_empty())
        .unwrap_or_else(|| format!("https://github.com/{repository}/blob/{branch}/{path}"));
    Ok(UploadOutcome {
        target: GithubSyncTarget::Repository,
        gist_id: None,
        location: repository.to_string(),
        url,
        file_name: path.to_string(),
    })
}

fn network_error(error: &reqwest::Error) -> String {
    if error.is_timeout() {
        "连接 GitHub 超时，请检查网络后重试".to_string()
    } else if error.is_connect() {
        "无法连接 GitHub，请检查网络后重试".to_string()
    } else {
        format!("请求 GitHub 失败：{error}")
    }
}

fn describe_github_error(
    status: StatusCode,
    target: GithubSyncTarget,
    updating: bool,
    body: &str,
) -> String {
    let message = serde_json::from_str::<GithubErrorBody>(body)
        .map(|parsed| parsed.message)
        .unwrap_or_default();
    let detail = if message.trim().is_empty() {
        String::new()
    } else {
        format!("：{}", message.trim())
    };
    match status.as_u16() {
        401 => "GitHub 令牌无效或已过期（HTTP 401），请重新生成并更新访问令牌".to_string(),
        403 => {
            if message.to_ascii_lowercase().contains("rate limit") {
                "GitHub API 请求过于频繁，请稍后再试".to_string()
            } else {
                match target {
                    GithubSyncTarget::Gist => {
                        format!("GitHub 拒绝访问（HTTP 403），请确认访问令牌具有 gist 权限{detail}")
                    }
                    GithubSyncTarget::Repository => format!(
                        "GitHub 拒绝访问（HTTP 403），请确认令牌具有该仓库的 Contents 读写权限{detail}"
                    ),
                }
            }
        }
        404 => match target {
            GithubSyncTarget::Gist if updating => {
                "找不到已保存的 Gist（可能已被删除）。请在同步设置中清空 Gist ID 后重试".to_string()
            }
            GithubSyncTarget::Repository => format!(
                "找不到仓库、分支或文件（HTTP 404），请检查 owner/repo、分支和文件路径{detail}"
            ),
            _ => format!("找不到同步目标（HTTP 404）{detail}"),
        },
        409 => format!("GitHub 仓库当前为空或发生冲突（HTTP 409）{detail}"),
        422 => match target {
            GithubSyncTarget::Repository => format!(
                "GitHub 拒绝了仓库同步请求（HTTP 422），请确认分支已存在且文件路径有效{detail}"
            ),
            GithubSyncTarget::Gist => format!("GitHub 拒绝了同步请求（HTTP 422）{detail}"),
        },
        _ => format!("GitHub 同步失败（HTTP {}）{detail}", status.as_u16()),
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

    fn settings(enabled: bool, token: &str) -> GithubSyncSettingsInput {
        GithubSyncSettingsInput {
            enabled,
            token: token.into(),
            ..GithubSyncSettingsInput::default()
        }
    }

    #[test]
    fn settings_are_validated_persisted_and_token_stays_private() {
        let path = temp_config_path("settings");
        let mut store = GithubSyncStore::new(path.clone());
        assert_eq!(store.view(), GithubSyncConfigView::default());

        let err = store.save_settings(settings(true, "   ")).unwrap_err();
        assert!(err.contains("访问令牌"), "{err}");
        assert!(!path.exists(), "invalid settings must not be written");

        let view = store
            .save_settings(settings(true, "  ghp_super_secret  "))
            .unwrap();
        assert!(view.enabled);
        assert!(view.token_configured);
        assert_eq!(view.gist_id, None);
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
        assert_eq!(loaded.sync_target().unwrap().token, "ghp_super_secret");

        // An empty token field keeps the stored token; gist ids are normalized.
        let mut store = loaded;
        let view = store
            .save_settings(GithubSyncSettingsInput {
                enabled: true,
                token: String::new(),
                gist_id: " ABC123def ".into(),
                ..GithubSyncSettingsInput::default()
            })
            .unwrap();
        assert_eq!(view.gist_id.as_deref(), Some("abc123def"));
        assert!(view.token_configured);
        let target = store.sync_target().unwrap();
        assert_eq!(target.token, "ghp_super_secret");
        assert_eq!(
            target.destination,
            SyncDestination::Gist {
                gist_id: Some("abc123def".into())
            }
        );

        let err = store
            .save_settings(GithubSyncSettingsInput {
                enabled: true,
                token: String::new(),
                gist_id: "bad/id".into(),
                ..GithubSyncSettingsInput::default()
            })
            .unwrap_err();
        assert!(err.contains("Gist ID"), "{err}");

        let view = store
            .save_settings(GithubSyncSettingsInput {
                enabled: false,
                gist_id: "abc123def".into(),
                ..GithubSyncSettingsInput::default()
            })
            .unwrap();
        assert!(!view.enabled);
        let err = store.sync_target().unwrap_err();
        assert!(err.contains("启用"), "{err}");
        cleanup(&path);
    }

    #[test]
    fn repository_settings_are_normalized_and_require_a_repository() {
        let path = temp_config_path("repository");
        let mut store = GithubSyncStore::new(path.clone());
        store.save_settings(settings(true, "ghp_token")).unwrap();

        let err = store
            .save_settings(GithubSyncSettingsInput {
                target: GithubSyncTarget::Repository,
                enabled: true,
                repository: String::new(),
                ..GithubSyncSettingsInput::default()
            })
            .unwrap_err();
        assert!(err.contains("owner/repo"), "{err}");

        let view = store
            .save_settings(GithubSyncSettingsInput {
                target: GithubSyncTarget::Repository,
                enabled: true,
                repository: "https://github.com/acme/super-todo.git".into(),
                branch: "release".into(),
                path: "/backups/todo.db.b64".into(),
                ..GithubSyncSettingsInput::default()
            })
            .unwrap();
        assert_eq!(view.target, GithubSyncTarget::Repository);
        assert_eq!(view.repository.as_deref(), Some("acme/super-todo"));
        assert_eq!(view.branch.as_deref(), Some("release"));
        assert_eq!(view.path.as_deref(), Some("backups/todo.db.b64"));
        assert_eq!(
            store.sync_target().unwrap().destination,
            SyncDestination::Repository {
                repository: "acme/super-todo".into(),
                branch: "release".into(),
                path: "backups/todo.db.b64".into(),
            }
        );

        for invalid in ["acme", "acme/", "/repo", "a/b/c", "acme/re po"] {
            let err = store
                .save_settings(GithubSyncSettingsInput {
                    target: GithubSyncTarget::Repository,
                    enabled: true,
                    repository: invalid.into(),
                    ..GithubSyncSettingsInput::default()
                })
                .unwrap_err();
            assert!(err.contains("owner/repo"), "{invalid}: {err}");
        }

        let err = store
            .save_settings(GithubSyncSettingsInput {
                target: GithubSyncTarget::Repository,
                enabled: true,
                repository: "acme/repo".into(),
                branch: "../main".into(),
                ..GithubSyncSettingsInput::default()
            })
            .unwrap_err();
        assert!(err.contains("分支"), "{err}");

        let err = store
            .save_settings(GithubSyncSettingsInput {
                target: GithubSyncTarget::Repository,
                enabled: true,
                repository: "acme/repo".into(),
                path: "../todo.db".into(),
                ..GithubSyncSettingsInput::default()
            })
            .unwrap_err();
        assert!(err.contains("路径"), "{err}");
        cleanup(&path);
    }

    #[test]
    fn sync_results_update_the_view_and_persist_errors() {
        let path = temp_config_path("results");
        let mut store = GithubSyncStore::new(path.clone());
        store.save_settings(settings(true, "ghp_token")).unwrap();

        let outcome = UploadOutcome {
            target: GithubSyncTarget::Gist,
            gist_id: Some("abc123".into()),
            location: "abc123".into(),
            url: "https://gist.github.com/abc123".into(),
            file_name: GIST_FILE_NAME.into(),
        };
        store
            .record_sync_success(&outcome, 1_800_000_000_000)
            .unwrap();
        let view = store.view();
        assert_eq!(view.gist_id.as_deref(), Some("abc123"));
        assert_eq!(view.last_sync_at, Some(1_800_000_000_000));
        assert_eq!(
            view.last_sync_url.as_deref(),
            Some("https://gist.github.com/abc123")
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

        let repo_outcome = UploadOutcome {
            target: GithubSyncTarget::Repository,
            gist_id: None,
            location: "acme/repo".into(),
            url: "https://github.com/acme/repo/blob/main/backup.db.b64".into(),
            file_name: "backup.db.b64".into(),
        };
        store
            .record_sync_success(&repo_outcome, 1_800_000_200_000)
            .unwrap();
        let view = store.view();
        assert_eq!(view.gist_id.as_deref(), Some("abc123"));
        assert_eq!(
            view.last_sync_url.as_deref(),
            Some("https://github.com/acme/repo/blob/main/backup.db.b64")
        );
        cleanup(&path);
    }

    #[test]
    fn gist_payload_is_private_and_contains_only_the_backup() {
        assert_eq!(encode_backup(b"hello"), "aGVsbG8=");
        let encoded = encode_backup(b"SQLite format 3\0demo");
        let create_value = serde_json::to_value(gist_payload(&encoded, true)).unwrap();
        assert_eq!(create_value["public"], false);
        assert_eq!(create_value["description"], GIST_DESCRIPTION);
        assert_eq!(create_value["files"][GIST_FILE_NAME]["content"], encoded);
        assert!(!create_value.to_string().contains("token"));

        let update_value = serde_json::to_value(gist_payload(&encoded, false)).unwrap();
        assert!(update_value.get("public").is_none());
        assert_eq!(update_value["files"][GIST_FILE_NAME]["content"], encoded);
    }

    #[test]
    fn repository_payload_updates_an_existing_file_with_its_sha() {
        let encoded = encode_backup(b"SQLite format 3\0demo");
        let create = serde_json::to_value(repository_payload(&encoded, "main", None)).unwrap();
        assert_eq!(create["message"], REPOSITORY_COMMIT_MESSAGE);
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
        let gist = GithubSyncTarget::Gist;
        let repo = GithubSyncTarget::Repository;
        assert!(
            describe_github_error(StatusCode::UNAUTHORIZED, gist, false, "").contains("令牌无效")
        );
        assert!(describe_github_error(
            StatusCode::FORBIDDEN,
            gist,
            false,
            r#"{"message":"rate limit exceeded"}"#
        )
        .contains("过于频繁"));
        assert!(describe_github_error(StatusCode::NOT_FOUND, gist, true, "").contains("Gist"));
        assert!(describe_github_error(StatusCode::NOT_FOUND, repo, true, "")
            .contains("仓库、分支或文件"));
        assert!(describe_github_error(
            StatusCode::UNPROCESSABLE_ENTITY,
            repo,
            false,
            r#"{"message":"invalid"}"#
        )
        .contains("invalid"));
        assert!(describe_github_error(
            StatusCode::FORBIDDEN,
            repo,
            false,
            r#"{"message":"Resource not accessible"}"#
        )
        .contains("Contents"));
    }
}
