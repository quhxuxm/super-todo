//! Scheduler and automatic executor for task AI actions over ACP.
//!
//! All communication with installed coding agents goes through the official
//! Agent Client Protocol Rust SDK (`agent-client-protocol`). The catalog of
//! supported agents, detection, setup guidance and ACP transport live in
//! [`crate::acp`].

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{SystemTime, UNIX_EPOCH};

use super_todo_core::{
    due_flow_triggers, t, t_args, AiRunSource, AiRunStatus, AiRunTarget, AiTrigger, AppSnapshot,
    TaskAiRun,
};
use super_todo_store::Database;
use tauri::{AppHandle, Manager};

use crate::acp::{self, AcpSpec};
use crate::notifications;
use crate::storage::ModelOption;
use crate::AppState;

const TICK_INTERVAL: std::time::Duration = std::time::Duration::from_secs(2);
const COMMAND_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(10 * 60);
const MODEL_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(25);
const MAX_DISPATCH_PER_TICK: usize = 4;

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| elapsed.as_millis() as i64)
        .unwrap_or_default()
}

fn now_local_minute() -> String {
    time::OffsetDateTime::now_local()
        .unwrap_or_else(|_| time::OffsetDateTime::now_utc())
        .format(&time::macros::format_description!("[year]-[month]-[day] [hour]:[minute]"))
        .unwrap_or_default()
}

/// Writes the stamp polled by the desktop UI to refresh its snapshot.
pub fn stamp_changes(data_dir: &std::path::Path) {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| elapsed.as_nanos())
        .unwrap_or_default();
    let _ = std::fs::write(
        data_dir.join("super-todo.mcp-changed"),
        format!("{nanos}-{}", now_ms()),
    );
}

/// Starts the background scheduler loop for the lifetime of the app.
pub async fn run_scheduler(app: AppHandle) {
    loop {
        let handle = app.clone();
        let _ = tauri::async_runtime::spawn_blocking(move || {
            tick(&handle);
        })
        .await;
        tokio::time::sleep(TICK_INTERVAL).await;
    }
}

/// Runs one scheduler tick using the managed app state.
pub fn tick(app: &AppHandle) -> bool {
    let Some(state) = app.try_state::<AppState>() else {
        return false;
    };
    tick_state(&state)
}

/// Picks the preferred ACP agent when installed, otherwise the first
/// available agent in the official directory order.
fn resolve_agent(preferred: &str) -> Option<&'static AcpSpec> {
    let preferred = preferred.trim().to_ascii_lowercase();
    if let Some(spec) = acp::spec(&preferred) {
        if acp::executable_path(spec).is_some() {
            return Some(spec);
        }
    }
    acp::CATALOG
        .iter()
        .find(|spec| acp::executable_path(spec).is_some())
}

/// Returns every ACP agent in the official directory with detection status
/// and setup guidance.
pub fn detect_agents() -> Vec<crate::storage::AgentInfo> {
    acp::detect()
}

/// Installs an ACP agent or adapter from the catalog, or returns setup
/// guidance when the catalog has no automatic installer for it.
pub fn install_agent(agent_id: &str) -> Result<String, String> {
    acp::install_agent(agent_id)
}

pub fn open_agent_cli(agent_id: &str) -> Result<(), String> {
    acp::open_cli(agent_id)
}

pub fn uninstall_agent(agent_id: &str) -> Result<String, String> {
    acp::uninstall_agent(agent_id)
}

/// Model ids offered by the selected ACP agent.
pub async fn list_models(agent_id: &str) -> Vec<String> {
    list_model_options(agent_id)
        .await
        .into_iter()
        .map(|option| option.id)
        .collect()
}

/// Queries available models through ACP `session/new` config options.
pub async fn fetch_agent_models(agent_id: &str) -> crate::storage::AgentModels {
    match acp::fetch_models(agent_id, &std::env::temp_dir(), MODEL_TIMEOUT).await {
        Ok(models) => crate::storage::AgentModels {
            models,
            error: None,
            needs_auth: false,
        },
        Err(acp::FetchModelsError::AuthRequired) => crate::storage::AgentModels {
            models: Vec::new(),
            error: Some(super_todo_core::t("mcp.agent.model_auth_required").to_string()),
            needs_auth: true,
        },
        Err(acp::FetchModelsError::Other(error)) => crate::storage::AgentModels {
            models: Vec::new(),
            error: Some(error),
            needs_auth: false,
        },
    }
}

pub async fn list_model_options(agent_id: &str) -> Vec<ModelOption> {
    fetch_agent_models(agent_id).await.models
}

/// Creates due runs, cancels invalid pending runs and dispatches queued runs
/// with the detected local ACP agent when automatic execution is enabled.
pub fn tick_state(state: &AppState) -> bool {
    let mut changed = false;
    let now_local = now_local_minute();
    let settings = state
        .settings
        .lock()
        .ok()
        .map(|settings| settings.ai_agent_settings());
    let resolved_agent = settings
        .as_ref()
        .filter(|settings| settings.enabled)
        .and_then(|settings| resolve_agent(&settings.agent));

    let dispatch_jobs: Vec<(i64, i64, &'static AcpSpec, String)> = {
        let Ok(mut db) = state.db.lock() else {
            return false;
        };
        let Ok(mut snapshot) = db.snapshot() else {
            return false;
        };
        let stale_cutoff = now_ms() - COMMAND_TIMEOUT.as_millis() as i64 - 30_000;
        for run_id in stale_running_run_ids(&snapshot, stale_cutoff) {
            if db
                .finish_ai_run(
                    run_id,
                    AiRunStatus::Failed,
                    String::new(),
                    t("ai.error.timeout").to_string(),
                    None,
                )
                .is_ok()
            {
                changed = true;
            }
        }
        if changed {
            let Ok(refreshed) = db.snapshot() else {
                return changed;
            };
            snapshot = refreshed;
        }

        for trigger in due_flow_triggers(&snapshot, &now_local) {
            match db.create_flow_ai_run(
                trigger.todo_id,
                Some(trigger.flow_id),
                AiRunSource::Trigger,
                Some(&trigger.scheduled_for),
                trigger.prompt,
            ) {
                Ok(Some(_)) => changed = true,
                Ok(None) => {}
                Err(error) => eprintln!("[super-todo] could not start flow AI run: {error}"),
            }
        }

        for run in snapshot
            .ai_runs
            .iter()
            .filter(|run| run.status == AiRunStatus::Pending)
        {
            let task_active = snapshot
                .todos
                .iter()
                .find(|todo| todo.id == run.todo_id)
                .is_some_and(|todo| !todo.completed);
            let action_active = task_active
                && run.target_kind == AiRunTarget::Task
                && run.trigger == AiTrigger::Flow
                && match run.flow_id {
                    Some(flow_id) => snapshot
                        .flows
                        .iter()
                        .find(|record| record.id == flow_id && record.todo_id == run.todo_id)
                        .is_some_and(|record| !record.ai_prompt().is_empty()),
                    None => snapshot
                        .flows
                        .iter()
                        .any(|record| record.todo_id == run.todo_id && !record.ai_prompt().is_empty()),
                };
            if !action_active && db.cancel_ai_run(run.id).is_ok() {
                changed = true;
            }
        }

        let mut jobs = Vec::new();
        if let Some(agent) = resolved_agent {
            let Ok(snapshot) = db.snapshot() else {
                return changed;
            };
            for run in snapshot
                .ai_runs
                .iter()
                .filter(|run| run.status == AiRunStatus::Pending)
                .take(MAX_DISPATCH_PER_TICK)
            {
                if let Ok(claimed) = db.claim_ai_run(run.id, agent.id) {
                    changed = true;
                    let prompt = build_agent_prompt(&snapshot, &claimed);
                    jobs.push((claimed.id, claimed.todo_id, agent, prompt));
                }
            }
        }
        jobs
    };

    if changed {
        stamp_changes(&state.data_dir);
    }

    let model = settings
        .as_ref()
        .map(|settings| settings.model.trim().to_string())
        .unwrap_or_default();
    for (run_id, todo_id, agent, prompt) in dispatch_jobs {
        spawn_worker(
            state.db.clone(),
            state.data_dir.clone(),
            state.app_handle.clone(),
            run_id,
            todo_id,
            agent,
            prompt,
            model.clone(),
        );
    }
    changed
}

/// Handle used to signal cancellation of one in-flight ACP session.
#[derive(Clone, Default)]
struct RunControl {
    cancel: Arc<AtomicBool>,
}

impl RunControl {
    fn is_cancelled(&self) -> bool {
        self.cancel.load(Ordering::SeqCst)
    }

    fn terminate(&self) {
        self.cancel.store(true, Ordering::SeqCst);
    }
}

static ACTIVE_RUNS: OnceLock<Mutex<HashMap<i64, RunControl>>> = OnceLock::new();

fn active_runs() -> &'static Mutex<HashMap<i64, RunControl>> {
    ACTIVE_RUNS.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Stops one running AI action: marks its execution request cancelled and
/// signals the ACP client to cancel the session and terminate the child tree.
pub fn stop_ai_run(state: &AppState, run_id: i64) -> Result<AppSnapshot, String> {
    let control = {
        let mut db = state
            .db
            .lock()
            .map_err(|_| t("storage.error.unavailable").to_string())?;
        db.stop_ai_run(run_id, &t("ai.error.cancelled_by_user"))?;
        active_runs()
            .lock()
            .ok()
            .and_then(|runs| runs.get(&run_id).cloned())
    };
    if let Some(control) = control {
        control.terminate();
    }
    let db = state
        .db
        .lock()
        .map_err(|_| t("storage.error.unavailable").to_string())?;
    let snapshot = db.snapshot()?;
    stamp_changes(&state.data_dir);
    Ok(snapshot)
}

fn spawn_worker(
    db: Arc<Mutex<Database>>,
    data_dir: PathBuf,
    app_handle: Option<AppHandle>,
    run_id: i64,
    todo_id: i64,
    agent: &'static AcpSpec,
    prompt: String,
    model: String,
) {
    let control = RunControl::default();
    let still_running = db
        .lock()
        .ok()
        .and_then(|db| db.snapshot().ok())
        .is_some_and(|snapshot| {
            snapshot
                .ai_runs
                .iter()
                .any(|run| run.id == run_id && run.status == AiRunStatus::Running)
        });
    if !still_running {
        control.cancel.store(true, Ordering::SeqCst);
    }
    if let Ok(mut runs) = active_runs().lock() {
        if still_running {
            runs.insert(run_id, control.clone());
        }
    }
    std::thread::Builder::new()
        .name(format!("super-todo-ai-run-{run_id}"))
        .spawn(move || {
            let outcome = tauri::async_runtime::block_on(acp::run_prompt(
                agent.id,
                &model,
                &prompt,
                &std::env::temp_dir(),
                COMMAND_TIMEOUT,
                Some(Arc::clone(&control.cancel)),
            ));
            let outcome = match outcome {
                Ok(acp_outcome) if !acp_outcome.succeeded => CommandOutcome {
                    succeeded: false,
                    output: acp_outcome.output,
                    error: acp_outcome.error,
                },
                Ok(acp_outcome) => verify_result_text(&acp_outcome.output),
                Err(error) => CommandOutcome {
                    succeeded: false,
                    output: String::new(),
                    error,
                },
            };
            if let Ok(mut runs) = active_runs().lock() {
                runs.remove(&run_id);
            }
            if control.is_cancelled() {
                stamp_changes(&data_dir);
                return;
            }
            let succeeded = outcome.succeeded;
            let notification_body = if succeeded {
                outcome.output.clone()
            } else if outcome.error.trim().is_empty() {
                outcome.output.clone()
            } else {
                outcome.error.clone()
            };
            let mut finished = false;
            let task_title = if let Ok(mut db) = db.lock() {
                let status = if succeeded {
                    AiRunStatus::Succeeded
                } else {
                    AiRunStatus::Failed
                };
                let title = db
                    .snapshot()
                    .ok()
                    .and_then(|snapshot| {
                        snapshot
                            .todos
                            .into_iter()
                            .find(|todo| todo.id == todo_id)
                            .map(|todo| todo.title)
                    })
                    .unwrap_or_default();
                if let Err(error) = db.finish_ai_run(
                    run_id,
                    status,
                    outcome.output,
                    outcome.error,
                    Some(agent.id),
                ) {
                    eprintln!("[super-todo] could not store AI run result: {error}");
                } else {
                    finished = true;
                }
                title
            } else {
                String::new()
            };
            if finished && !control.is_cancelled() {
                if let Some(app) = app_handle {
                    let key = if succeeded {
                        "notification.ai.done_title"
                    } else {
                        "notification.ai.failed_title"
                    };
                    let title = t_args(key, &[task_title.as_str()]).to_string();
                    notifications::notify_flow_result(&app, title, notification_body);
                }
            }
            stamp_changes(&data_dir);
        })
        .ok();
}

fn build_agent_prompt(snapshot: &AppSnapshot, run: &TaskAiRun) -> String {
    let task = snapshot.todos.iter().find(|todo| todo.id == run.todo_id);
    let title = task.map(|todo| todo.title.clone()).unwrap_or_default();
    let notes = task
        .map(|todo| plain_text_from_html(&todo.notes))
        .unwrap_or_default();
    let due = task
        .and_then(|todo| todo.due_date.clone())
        .unwrap_or_else(|| t("ai.prompt.unset").to_string());
    let risk = task
        .and_then(|todo| todo.risk_date.clone())
        .unwrap_or_else(|| t("ai.prompt.unset").to_string());
    let project = task
        .and_then(|todo| {
            snapshot
                .lists
                .iter()
                .find(|list| list.id == todo.list_id)
                .map(|list| list.name.clone())
        })
        .unwrap_or_else(|| t("project.default").to_string());
    let trigger = match run.trigger {
        AiTrigger::Risk => t("ai.trigger.risk"),
        AiTrigger::Due => t("ai.trigger.due"),
        AiTrigger::Repeat => t("ai.trigger.repeat"),
        AiTrigger::Step => t("ai.trigger.step"),
        AiTrigger::Enter => t("ai.trigger.enter"),
        AiTrigger::Complete => t("ai.trigger.complete"),
        AiTrigger::Fail => t("ai.trigger.fail"),
        AiTrigger::Manual => t("ai.trigger.manual"),
        AiTrigger::Flow => t("ai.trigger.flow"),
    };
    t_args(
        "ai.prompt.context",
        &[
            trigger.to_string(),
            title,
            project,
            due,
            risk,
            notes,
            run.prompt.clone(),
        ],
    )
}

fn plain_text_from_html(html: &str) -> String {
    let mut output = String::new();
    let mut in_tag = false;
    for ch in html.chars() {
        match ch {
            '<' => in_tag = true,
            '>' => {
                if in_tag {
                    in_tag = false;
                    output.push(' ');
                }
            }
            _ if !in_tag => output.push(ch),
            _ => {}
        }
    }
    output
        .replace("&nbsp;", " ")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

fn stale_running_run_ids(snapshot: &AppSnapshot, cutoff_ms: i64) -> Vec<i64> {
    snapshot
        .ai_runs
        .iter()
        .filter(|run| {
            run.status == AiRunStatus::Running
                && run.started_at.unwrap_or(run.created_at) < cutoff_ms
        })
        .map(|run| run.id)
        .collect()
}

struct CommandOutcome {
    succeeded: bool,
    output: String,
    error: String,
}

fn is_auth_error(message: &str) -> bool {
    let lower = message.to_ascii_lowercase();
    lower.contains("authentication required")
        || lower.contains("please use /login")
        || lower.contains("not logged in")
        || lower.contains("not authenticated")
}

fn strip_code_fence(text: &str) -> &str {
    let trimmed = text.trim();
    if let Some(rest) = trimmed.strip_prefix("```") {
        let rest = rest
            .trim_start_matches(|ch: char| ch.is_ascii_alphanumeric() || ch == '-' || ch == '_')
            .trim_start();
        if let Some(end) = rest.rfind("```") {
            return rest[..end].trim();
        }
        return rest;
    }
    trimmed
}

struct ActionEnvelope {
    success: bool,
    result: String,
    error: String,
}

fn parse_result_envelope(text: &str) -> Option<ActionEnvelope> {
    let unfenced = strip_code_fence(text);
    let value = serde_json::from_str::<serde_json::Value>(unfenced)
        .ok()
        .or_else(|| {
            let start = unfenced.find('{')?;
            let end = unfenced.rfind('}')?;
            if end <= start {
                return None;
            }
            serde_json::from_str::<serde_json::Value>(&unfenced[start..=end]).ok()
        })?;
    let object = value.as_object()?;
    let success = object.get("success").and_then(|value| value.as_bool())?;
    let result = object
        .get("result")
        .and_then(|value| value.as_str())
        .unwrap_or("")
        .trim()
        .to_string();
    let error = object
        .get("error")
        .and_then(|value| value.as_str())
        .unwrap_or("")
        .trim()
        .to_string();
    Some(ActionEnvelope {
        success,
        result,
        error,
    })
}

fn verify_result_text(text: &str) -> CommandOutcome {
    let trimmed = text.trim();
    if let Some(envelope) = parse_result_envelope(trimmed) {
        if !envelope.success {
            let error = if !envelope.error.is_empty() {
                envelope.error
            } else if !envelope.result.is_empty() {
                envelope.result.clone()
            } else {
                t("ai.error.agent_failed").to_string()
            };
            return CommandOutcome {
                succeeded: false,
                output: envelope.result,
                error,
            };
        }
        if envelope.result.trim().is_empty() {
            let error = if !envelope.error.is_empty() {
                envelope.error
            } else {
                t("ai.error.empty_result").to_string()
            };
            return CommandOutcome {
                succeeded: false,
                output: String::new(),
                error,
            };
        }
        if !envelope.error.trim().is_empty() {
            return CommandOutcome {
                succeeded: false,
                output: envelope.result,
                error: envelope.error,
            };
        }
        if let Some(error) = output_failure_reason(&envelope.result) {
            return CommandOutcome {
                succeeded: false,
                output: envelope.result,
                error,
            };
        }
        return CommandOutcome {
            succeeded: true,
            output: envelope.result,
            error: String::new(),
        };
    }
    if trimmed.is_empty() {
        return CommandOutcome {
            succeeded: false,
            output: String::new(),
            error: t("ai.error.empty_result").to_string(),
        };
    }
    if let Some(error) = output_failure_reason(trimmed) {
        return CommandOutcome {
            succeeded: false,
            output: trimmed.to_string(),
            error,
        };
    }
    CommandOutcome {
        succeeded: true,
        output: trimmed.to_string(),
        error: String::new(),
    }
}

fn output_failure_reason(output: &str) -> Option<String> {
    let trimmed = output.trim();
    if is_auth_error(trimmed) && trimmed.lines().count() <= 5 {
        return Some(trimmed.to_string());
    }
    if incomplete_result_marker(trimmed).is_some() {
        return Some(trimmed.to_string());
    }
    let first_line = trimmed.lines().next().unwrap_or("").trim();
    let lower = first_line.to_ascii_lowercase();
    let lower = lower.trim_start_matches(['[', '!', '*', ' ']).trim_start();
    const ERROR_PREFIXES: &[&str] = &[
        "error:",
        "error：",
        "[error]",
        "fatal:",
        "fatal error:",
        "[fatal]",
        "failed:",
        "failure:",
        "exception:",
        "traceback (most recent call last):",
        "panic:",
        "authentication required",
        "unauthorized",
        "permission denied",
        "rate limit",
        "rate_limit",
        "quota exceeded",
        "insufficient quota",
        "invalid api key",
        "connection error",
        "network error",
    ];
    if ERROR_PREFIXES.iter().any(|prefix| lower.starts_with(prefix)) {
        return Some(first_line.to_string());
    }
    const ZH_ERROR_PREFIXES: &[&str] = &[
        "错误:",
        "错误：",
        "失败:",
        "失败：",
        "执行失败:",
        "执行失败：",
        "执行失败!",
        "执行失败！",
        "请求失败:",
        "请求失败：",
    ];
    if ZH_ERROR_PREFIXES
        .iter()
        .any(|prefix| first_line.starts_with(prefix))
    {
        return Some(first_line.to_string());
    }
    let head: String = trimmed
        .chars()
        .take(240)
        .collect::<String>()
        .to_ascii_lowercase();
    const REFUSALS: &[&str] = &[
        "i'm sorry, but i can't",
        "i am sorry, but i can't",
        "i'm sorry, i can't",
        "i cannot complete",
        "i can't complete",
        "i'm unable to",
        "i am unable to",
        "unable to complete",
        "not able to complete",
        "i cannot perform",
        "i can't perform",
    ];
    if REFUSALS.iter().any(|phrase| head.starts_with(phrase)) {
        return Some(first_line.to_string());
    }
    let zh_head: String = trimmed.chars().take(80).collect();
    const ZH_REFUSALS: &[&str] = &[
        "抱歉，我无法",
        "抱歉,我无法",
        "很抱歉",
        "对不起，我无法",
        "对不起,我无法",
    ];
    if ZH_REFUSALS.iter().any(|phrase| zh_head.starts_with(phrase)) {
        return Some(first_line.to_string());
    }
    None
}

/// Strong phrases showing the agent could not actually reach the requested
/// result (for example because a site required login).
fn incomplete_result_marker(text: &str) -> Option<&'static str> {
    const ZH_MARKERS: &[&str] = &[
        "无法核实", "无法确认", "无法确定", "无法访问", "无法打开", "无法读取", "无法获取",
        "无法查看", "无法验证", "无法判断", "无法登录", "无法检索", "无法搜索", "未能核实",
        "未能确认", "未能确定", "未能访问", "未能打开", "未能读取", "未能获取", "未能查看",
        "未能验证", "未能检索", "未能搜索", "不能核实", "不能确认", "不能确定", "不能访问",
        "不能打开", "不能读取", "不能获取", "不能查看", "需要登录", "要求登录",
        "需要完成双重验证", "要求完成双重验证", "需要双重验证", "需要身份验证", "登录后才能",
        "权限不足", "没有权限", "拒绝访问",
    ];
    if let Some(marker) = ZH_MARKERS.iter().find(|marker| text.contains(**marker)) {
        return Some(*marker);
    }
    let lower = text.to_ascii_lowercase();
    const EN_MARKERS: &[&str] = &[
        "unable to verify", "unable to confirm", "unable to access", "unable to open",
        "unable to read", "unable to retrieve", "unable to view", "unable to determine",
        "cannot verify", "cannot confirm", "cannot access", "cannot open", "cannot read",
        "cannot retrieve", "cannot view", "cannot determine", "can't verify", "can't confirm",
        "can't access", "can't open", "can't read", "can't retrieve", "can't view",
        "could not verify", "could not confirm", "could not access", "could not open",
        "could not read", "could not retrieve", "could not view", "could not determine",
        "couldn't verify", "couldn't confirm", "couldn't access", "couldn't open",
        "couldn't read", "failed to verify", "failed to confirm", "failed to access",
        "failed to open", "failed to read", "login required", "requires login",
        "need to log in", "authentication required", "requires two-factor",
        "access denied", "permission denied",
    ];
    EN_MARKERS
        .iter()
        .find(|marker| lower.contains(**marker))
        .copied()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn verifies_success_and_failure_envelopes() {
        let ok = verify_result_text(r#"{"success": true, "result": "已完成", "error": ""}"#);
        assert!(ok.succeeded);
        assert_eq!(ok.output, "已完成");

        let fail = verify_result_text(r#"{"success": false, "result": "", "error": "需要登录"}"#);
        assert!(!fail.succeeded);
        assert!(fail.error.contains("需要登录"));
    }

    #[test]
    fn rejects_auth_and_incomplete_output() {
        assert!(output_failure_reason("authentication required").is_some());
        assert!(output_failure_reason("无法核实结果").is_some());
        assert!(output_failure_reason("任务已正常完成").is_none());
    }

    #[test]
    fn plain_text_from_html_strips_tags() {
        assert_eq!(plain_text_from_html("<p>Hello&nbsp;<b>world</b></p>"), "Hello world");
    }

    #[test]
    fn install_guidance_includes_command_and_docs() {
        let guidance = install_agent("opencode").unwrap();
        assert!(guidance.contains("opencode acp"));
        assert!(guidance.contains("https://opencode.ai/docs/cli/acp/"));
    }
}
