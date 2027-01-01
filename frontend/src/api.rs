//! Typed wrappers around the JavaScript IPC bridge (`public/bridge.js`).

use super_todo_core::TaskFlowInput;
use crate::i18n::{tf, tr};
use serde::de::DeserializeOwned;
use serde_json::json;

#[derive(serde::Deserialize, Clone, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct McpStatus {
    pub enabled: bool,
    pub port: u16,
    pub url: String,
}

#[derive(serde::Deserialize, Clone, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct McpConfigResult {
    pub agent: String,
    pub path: String,
    pub changed: bool,
    #[serde(default)]
    pub error: Option<String>,
}
use super_todo_core::{
    AppSnapshot, CreateListInput, CreateTodoInput, GithubSyncConfigView, GithubSyncResult,
    GithubSyncSettingsInput, RestoreCompletionInput, RestoreTodoInput,
    ToggleTodoResult, UpdateListInput, UpdateTodoInput,
};

/// Update metadata announced by the desktop update endpoint.
#[derive(serde::Deserialize, Clone, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct UpdateInfo {
    pub version: String,
    pub body: Option<String>,
    pub date: Option<String>,
}

/// Bytes downloaded so far and the announced total.
#[derive(serde::Deserialize, Clone, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub struct DownloadProgress {
    pub downloaded: usize,
    pub total: Option<u64>,
}

/// Outcome of a successful update installation.
#[derive(serde::Deserialize, Clone, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub struct UpdateInstallResult {
    #[serde(default)]
    pub saved_path: Option<String>,
}

/// Unified storage root and the directories derived from it.
#[derive(serde::Deserialize, Clone, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct StorageRootLocation {
    pub root: String,
    pub default_root: String,
    pub current_root: String,
    pub data_dir: String,
    pub db_path: String,
    pub node_dir: String,
    pub updates_dir: String,
    pub current_data_dir: String,
    pub restart_required: bool,
    pub custom: bool,
}
use wasm_bindgen::prelude::*;
use wasm_bindgen::JsCast;
use wasm_bindgen_futures::JsFuture;

#[wasm_bindgen]
extern "C" {
    #[wasm_bindgen(js_name = __superTodoInvoke, catch)]
    fn raw_invoke(cmd: &str, args_json: &str) -> Result<JsValue, JsValue>;

    #[wasm_bindgen(js_name = __superTodoIsMobile)]
    fn raw_is_mobile() -> bool;

    #[wasm_bindgen(js_name = __superTodoIsIOS)]
    fn raw_is_ios() -> bool;
}

/// Android and iOS share the touch-first shell and hide desktop-only entries
/// such as MCP, updates and storage location.
pub fn is_mobile() -> bool {
    raw_is_mobile()
}

/// True when the app runs inside the iOS WebView.
pub fn is_ios() -> bool {
    raw_is_ios()
}

#[derive(serde::Deserialize)]
struct BridgeResponse<T> {
    ok: bool,
    data: Option<T>,
    error: Option<String>,
}

async fn call_optional<T: DeserializeOwned>(
    cmd: &str,
    args: serde_json::Value,
) -> Result<Option<T>, String> {
    let args_json = args.to_string();
    let raw = raw_invoke(cmd, &args_json).map_err(|error| {
        js_error(
            tr("无法调用桌面桥接", "Cannot reach the desktop bridge"),
            &error,
        )
    })?;
    let promise: js_sys::Promise = raw.unchecked_into();
    let value = JsFuture::from(promise)
        .await
        .map_err(|error| js_error(tr("桥接调用失败", "Bridge call failed"), &error))?;
    let payload = value.as_string().ok_or_else(|| {
        tr(
            "桌面桥接返回了无法识别的内容",
            "The desktop bridge returned unrecognized data",
        )
        .to_string()
    })?;
    let response: BridgeResponse<T> = serde_json::from_str(&payload).map_err(|error| {
        tf(
            format!("无法解析后端响应：{error}"),
            format!("Could not parse the backend response: {error}"),
        )
    })?;
    if response.ok {
        Ok(response.data)
    } else {
        Err(response
            .error
            .unwrap_or_else(|| tr("发生了未知错误", "An unknown error occurred").to_string()))
    }
}

async fn call<T: DeserializeOwned>(cmd: &str, args: serde_json::Value) -> Result<T, String> {
    call_optional(cmd, args)
        .await?
        .ok_or_else(|| tr("后端没有返回数据", "The backend returned no data").to_string())
}

async fn call_void(cmd: &str, args: serde_json::Value) -> Result<(), String> {
    call_optional::<()>(cmd, args).await.map(|_| ())
}

fn js_error(context: &str, error: &JsValue) -> String {
    let detail = error
        .as_string()
        .or_else(|| {
            js_sys::Reflect::get(error, &JsValue::from_str("message"))
                .ok()
                .and_then(|message| message.as_string())
        })
        .unwrap_or_else(|| format!("{error:?}"));
    format!("{context}：{detail}")
}

pub async fn bootstrap() -> Result<AppSnapshot, String> {
    call("bootstrap", json!({})).await
}

/// Reads the change stamp written by the MCP server after an external write.
/// Returns an empty string when no external write has happened yet.
pub async fn external_change_stamp() -> Result<String, String> {
    call("external_change_stamp", json!({})).await
}

pub async fn agent_mcp_status() -> Result<McpStatus, String> {
    call("agent_mcp_status", json!({})).await
}

pub async fn agent_mcp_start_and_configure() -> Result<(McpStatus, Vec<McpConfigResult>), String> {
    call("agent_mcp_start_and_configure", json!({})).await
}

pub async fn agent_mcp_stop() -> Result<McpStatus, String> {
    call("agent_mcp_stop", json!({})).await
}

pub async fn create_todo(input: CreateTodoInput) -> Result<AppSnapshot, String> {
    call("create_todo", json!({ "input": input })).await
}

pub async fn update_todo(input: UpdateTodoInput) -> Result<AppSnapshot, String> {
    call("update_todo", json!({ "input": input })).await
}

pub async fn toggle_todo(id: i64) -> Result<ToggleTodoResult, String> {
    call("toggle_todo", json!({ "id": id })).await
}

pub async fn delete_todo(id: i64) -> Result<AppSnapshot, String> {
    call("delete_todo", json!({ "id": id })).await
}

pub async fn restore_todo(input: RestoreTodoInput) -> Result<AppSnapshot, String> {
    call("restore_todo", json!({ "input": input })).await
}

pub async fn restore_todo_completion(input: RestoreCompletionInput) -> Result<AppSnapshot, String> {
    call("restore_todo_completion", json!({ "input": input })).await
}

pub async fn clear_completed() -> Result<AppSnapshot, String> {
    call("clear_completed", json!({})).await
}

pub async fn create_list(input: CreateListInput) -> Result<AppSnapshot, String> {
    call("create_list", json!({ "input": input })).await
}

pub async fn update_list(input: UpdateListInput) -> Result<AppSnapshot, String> {
    call("update_list", json!({ "input": input })).await
}

pub async fn reorder_lists(ids: Vec<i64>) -> Result<AppSnapshot, String> {
    call("reorder_lists", json!({ "ids": ids })).await
}

pub async fn complete_list(id: i64) -> Result<AppSnapshot, String> {
    call("complete_list", json!({ "id": id })).await
}

pub async fn delete_list(id: i64) -> Result<AppSnapshot, String> {
    call("delete_list", json!({ "id": id })).await
}

pub async fn github_sync_get_settings() -> Result<GithubSyncConfigView, String> {
    call("github_sync_get_settings", json!({})).await
}

pub async fn github_sync_save_settings(
    input: GithubSyncSettingsInput,
) -> Result<GithubSyncConfigView, String> {
    call("github_sync_save_settings", json!({ "input": input })).await
}

pub async fn github_sync_select_profile(id: &str) -> Result<GithubSyncConfigView, String> {
    call("github_sync_select_profile", json!({ "id": id })).await
}

pub async fn github_sync_create_profile(
    input: GithubSyncSettingsInput,
) -> Result<GithubSyncConfigView, String> {
    call("github_sync_create_profile", json!({ "input": input })).await
}

pub async fn github_sync_delete_profile(id: &str) -> Result<GithubSyncConfigView, String> {
    call("github_sync_delete_profile", json!({ "id": id })).await
}

pub async fn github_sync_set_profile_pinned(
    id: &str,
    pinned: bool,
) -> Result<GithubSyncConfigView, String> {
    call(
        "github_sync_set_profile_pinned",
        json!({ "id": id, "pinned": pinned }),
    )
    .await
}

pub async fn github_sync_now() -> Result<GithubSyncResult, String> {
    call("github_sync_now", json!({})).await
}

pub async fn github_sync_resolve(choice: &str) -> Result<GithubSyncResult, String> {
    call("github_sync_resolve", json!({ "choice": choice })).await
}

/// Tells the backend which language to use for its messages.
pub async fn set_ui_language(lang: String) -> Result<String, String> {
    call("set_ui_language", json!({ "lang": lang })).await
}

/// Persists the direction dependency arrows are drawn in.
pub async fn set_graph_arrow_direction(direction: &str) -> Result<AppSnapshot, String> {
    call(
        "set_graph_arrow_direction",
        json!({ "direction": direction }),
    )
    .await
}

/// Persists the whole graph canvas state in SQLite.
pub async fn save_graph_state(json: &str) -> Result<AppSnapshot, String> {
    call("save_graph_state", json!({ "json": json })).await
}

/// Enters or leaves fullscreen for the graph's Zen mode.
pub async fn set_graph_fullscreen(enabled: bool) -> Result<(), String> {
    call_void("set_graph_fullscreen", json!({ "enabled": enabled })).await
}

/// Saves a base64 PNG of the dependency graph and returns the chosen file path,
/// or `None` if the user cancelled the save dialog.
pub async fn export_graph_image(data: String, file_name: String) -> Result<Option<String>, String> {
    call_optional(
        "export_graph_image",
        json!({ "data": data, "fileName": file_name }),
    )
    .await
}

/// Version of the running app.
pub async fn app_version() -> Result<String, String> {
    call("app_version", json!({})).await
}

/// Checks the update endpoint. `None` means the app is already up to date.
pub async fn check_update() -> Result<Option<UpdateInfo>, String> {
    call_optional("check_update", json!({})).await
}

/// Downloads, verifies and installs the newest release.
pub async fn install_update() -> Result<UpdateInstallResult, String> {
    call("install_update", json!({})).await
}

/// Polls download progress while an install is running.
pub async fn update_progress() -> Result<DownloadProgress, String> {
    call("update_progress", json!({})).await
}

/// Restarts the app to apply a macOS/Linux update.
pub async fn relaunch_app() -> Result<(), String> {
    call_void("relaunch_app", json!({})).await
}

/// Settings for automatic execution of task AI actions with an installed agent.
#[derive(serde::Deserialize, serde::Serialize, Clone, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct AiAgentSettings {
    pub enabled: bool,
    pub agent: String,
    pub model: String,
    #[serde(default)]
    pub ai_context: String,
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

/// Agent detected on this machine.
#[derive(serde::Deserialize, Clone, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct AiAgentInfo {
    pub id: String,
    pub name: String,
    pub available: bool,
    pub path: Option<String>,
    #[serde(default)]
    pub launch_command: String,
    #[serde(default)]
    pub cli_command: Option<String>,
    #[serde(default)]
    pub install_command: Option<String>,
    #[serde(default)]
    pub uninstall_command: Option<String>,
    #[serde(default)]
    pub setup_zh: String,
    #[serde(default)]
    pub setup_en: String,
    #[serde(default)]
    pub docs_url: String,
    #[serde(default)]
    pub adapter: bool,
}

/// Model option offered by an installed agent.
#[derive(serde::Deserialize, Clone, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct AiModelOption {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub credits: Option<String>,
}

#[derive(serde::Deserialize, Clone, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub struct AiAgentModels {
    #[serde(default)]
    pub models: Vec<AiModelOption>,
    #[serde(default)]
    pub error: Option<String>,
    #[serde(default)]
    pub needs_auth: bool,
}

/// Saves one task AI execution flow (creates or updates according to `id`).
pub async fn save_task_flow(input: TaskFlowInput) -> Result<AppSnapshot, String> {
    call("save_task_flow", json!({ "input": input })).await
}

/// Deletes one task AI execution flow.
pub async fn delete_task_flow(flow_id: i64) -> Result<AppSnapshot, String> {
    call("delete_task_flow", json!({ "flowId": flow_id })).await
}

/// Starts a manual AI run for one task execution flow.
pub async fn run_task_flow(todo_id: i64, flow_id: Option<i64>) -> Result<AppSnapshot, String> {
    call("run_task_flow", json!({ "todoId": todo_id, "flowId": flow_id })).await
}

/// Updates the manually entered progress percentage of a task.
pub async fn set_task_progress(todo_id: i64, progress: i64) -> Result<AppSnapshot, String> {
    call("set_task_progress", json!({ "todoId": todo_id, "progress": progress })).await
}

pub async fn ai_detect_agents() -> Result<Vec<AiAgentInfo>, String> {
    call("ai_detect_agents", json!({})).await
}

pub async fn ai_install_agent(agent_id: &str) -> Result<String, String> {
    call("ai_install_agent", json!({ "agentId": agent_id })).await
}

pub async fn ai_open_agent_cli(agent_id: &str) -> Result<(), String> {
    call("ai_open_agent_cli", json!({ "agentId": agent_id })).await
}

pub async fn ai_uninstall_agent(agent_id: &str) -> Result<String, String> {
    call("ai_uninstall_agent", json!({ "agentId": agent_id })).await
}

pub async fn ai_list_agent_models(agent_id: &str) -> Result<AiAgentModels, String> {
    call("ai_list_agent_models", json!({ "agentId": agent_id })).await
}

pub async fn ai_list_all_models(
) -> Result<std::collections::HashMap<String, AiAgentModels>, String> {
    call("ai_list_all_models", json!({})).await
}

pub async fn ai_get_agent_settings() -> Result<AiAgentSettings, String> {
    call("ai_get_agent_settings", json!({})).await
}

pub async fn ai_save_agent_settings(input: AiAgentSettings) -> Result<AiAgentSettings, String> {
    call("ai_save_agent_settings", json!({ "input": input })).await
}

/// Stops one running AI action and kills its agent process.
pub async fn ai_stop_run(run_id: i64) -> Result<AppSnapshot, String> {
    call("ai_stop_run", json!({ "runId": run_id })).await
}

/// Re-executes a previous AI run from its original prompt snapshot.
pub async fn ai_rerun_run(run_id: i64) -> Result<AppSnapshot, String> {
    call("ai_rerun_run", json!({ "runId": run_id })).await
}

/// Clears one finished AI action result from the visible history.
pub async fn ai_delete_run(run_id: i64) -> Result<AppSnapshot, String> {
    call("ai_delete_run", json!({ "runId": run_id })).await
}

/// Clears all finished AI action results from the visible history.
pub async fn ai_clear_finished_runs() -> Result<AppSnapshot, String> {
    call("ai_clear_finished_runs", json!({})).await
}

/// Clears all user-stopped AI action records from the visible history.
pub async fn ai_clear_stopped_runs() -> Result<AppSnapshot, String> {
    call("ai_clear_stopped_runs", json!({})).await
}

/// Application-level HTTP / SOCKS5 proxy settings.
#[derive(serde::Deserialize, serde::Serialize, Clone, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ProxySettings {
    pub enabled: bool,
    pub scheme: String,
    pub host: String,
    pub port: u16,
    pub username: String,
    pub password: String,
}

impl Default for ProxySettings {
    fn default() -> Self {
        Self {
            enabled: false,
            scheme: "http".into(),
            host: String::new(),
            port: 7890,
            username: String::new(),
            password: String::new(),
        }
    }
}

pub async fn proxy_get_settings() -> Result<ProxySettings, String> {
    call("proxy_get_settings", json!({})).await
}

pub async fn proxy_save_settings(input: ProxySettings) -> Result<ProxySettings, String> {
    call("proxy_save_settings", json!({ "input": input })).await
}

pub async fn proxy_test(input: ProxySettings) -> Result<(), String> {
    call_void("proxy_test", json!({ "input": input })).await
}

/// Returns the unified storage root and its derived folders.
pub async fn storage_get_root() -> Result<StorageRootLocation, String> {
    call("storage_get_root", json!({})).await
}

/// Opens the native folder picker for the unified storage root.
pub async fn storage_choose_root() -> Result<Option<String>, String> {
    call_optional("storage_choose_root", json!({})).await
}

/// Saves the unified storage root; `None` resets to the default location.
pub async fn storage_save_root(root: Option<String>) -> Result<StorageRootLocation, String> {
    call("storage_save_root", json!({ "root": root })).await
}
