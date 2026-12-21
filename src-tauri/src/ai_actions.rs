//! Scheduler and automatic executor for task AI actions.
//!
//! The scheduler is independent from OS notification scheduling because it
//! needs to mutate the database when a task's risk or due time is reached.
//! Installed agents (Codex, OpenCode, WorkBuddy) are discovered from the
//! GUI app's limited PATH, common install locations and desktop app bundles,
//! so users only pick a detected agent instead of writing a command template.

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use super_todo_core::{
    due_ai_triggers, t, t_args, AiRunSource, AiRunStatus, AiTrigger, AppSnapshot, TaskAiRun,
};
use super_todo_store::Database;
use tauri::{AppHandle, Manager};
use time::macros::format_description;

use crate::storage::AgentInfo;
use crate::AppState;

const TICK_INTERVAL: Duration = Duration::from_secs(2);
const COMMAND_TIMEOUT: Duration = Duration::from_secs(10 * 60);
const MAX_DISPATCH_PER_TICK: usize = 4;

/// Cache of paths discovered by `detect_agents`, including locations only
/// found through the user's login shell (for example nvm bins).
static DISCOVERED: Mutex<Vec<(&'static str, PathBuf)>> = Mutex::new(Vec::new());

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AgentKind {
    Codex,
    Opencode,
    WorkBuddy,
    Ollama,
}

#[derive(Debug, Clone)]
struct ResolvedAgent {
    id: &'static str,
    kind: AgentKind,
    path: PathBuf,
    bundled_workbuddy: bool,
}

const AGENTS: [(&str, &str, AgentKind, &[&str]); 4] = [
    ("codex", "Codex", AgentKind::Codex, &["codex"]),
    (
        "opencode",
        "OpenCode",
        AgentKind::Opencode,
        &["opencode", "opencode-cli"],
    ),
    (
        "workbuddy",
        "WorkBuddy",
        AgentKind::WorkBuddy,
        &["workbuddy", "workbuddy-code", "codebuddy"],
    ),
    ("ollama", "Ollama", AgentKind::Ollama, &["ollama"]),
];

/// Known model ids per agent, used when the agent cannot be queried at
/// runtime (for example a CLI that exposes no model-list command).
const FALLBACK_MODELS: [(&str, &[&str]); 4] = [
    (
        "codex",
        &[
            "gpt-6.3-astra",
            "gpt-6.2-astra",
            "gpt-6.2-sol",
            "gpt-5.6-sol",
            "gpt-5.4",
            "gpt-5.2",
            "o4-mini",
            "o3",
        ],
    ),
    (
        "opencode",
        &[
            "anthropic/claude-sonnet-4-20250514",
            "anthropic/claude-3-5-sonnet-20241022",
            "anthropic/claude-haiku-4-5-20251001",
            "openai/gpt-4o",
            "openai/gpt-4.1",
            "google/gemini-2.0-flash",
            "deepseek/deepseek-chat",
            "zhipuai-coding-plan/glm-4.7",
        ],
    ),
    (
        "workbuddy",
        &[
            "hy3",
            "kimi-k3-2",
            "glm-4.7",
            "deepseek-v3",
            "minimax-m2",
        ],
    ),
    (
        "ollama",
        &[
            "llama3.2",
            "qwen2.5",
            "deepseek-r1",
            "mistral",
            "phi4",
            "gemma3",
        ],
    ),
];

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| elapsed.as_millis() as i64)
        .unwrap_or_default()
}

fn now_local_minute() -> String {
    let now = time::OffsetDateTime::now_local().unwrap_or_else(|_| time::OffsetDateTime::now_utc());
    now.format(format_description!(
        "[year]-[month]-[day]T[hour]:[minute]"
    ))
    .unwrap_or_default()
}

// ------------------------------------------------------------- detection

fn home_dir() -> Option<PathBuf> {
    std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
}

fn mac_app_binary(app: &str, relative: &str) -> Option<PathBuf> {
    let mut roots = vec![PathBuf::from("/Applications")];
    if let Some(home) = home_dir() {
        roots.push(home.join("Applications"));
    }
    roots
        .into_iter()
        .map(|root| root.join(app).join(relative))
        .find(|path| is_executable_file(path))
}

fn add_node_version_bins(dirs: &mut Vec<PathBuf>, base: &Path, suffix: &[&str]) {
    let Ok(entries) = std::fs::read_dir(base) else {
        return;
    };
    for entry in entries.flatten() {
        let candidate = suffix
            .iter()
            .fold(entry.path(), |path, part| path.join(part));
        if candidate.is_dir() && !dirs.contains(&candidate) {
            dirs.push(candidate);
        }
    }
}

fn candidate_dirs() -> Vec<PathBuf> {
    let mut dirs: Vec<PathBuf> = Vec::new();
    if let Some(path) = std::env::var_os("PATH") {
        dirs.extend(std::env::split_paths(&path));
    }
    let mut add = |path: PathBuf| {
        if !dirs.contains(&path) {
            dirs.push(path);
        }
    };
    #[cfg(unix)]
    {
        add(PathBuf::from("/opt/homebrew/bin"));
        add(PathBuf::from("/opt/homebrew/sbin"));
        add(PathBuf::from("/usr/local/bin"));
        add(PathBuf::from("/opt/local/bin"));
        add(PathBuf::from("/home/linuxbrew/.linuxbrew/bin"));
        add(PathBuf::from("/usr/bin"));
        add(PathBuf::from("/bin"));
        if let Some(home) = home_dir() {
            add(home.join(".local").join("bin"));
            add(home.join(".cargo").join("bin"));
            add(home.join(".bun").join("bin"));
            add(home.join(".npm-global").join("bin"));
            add(home.join(".yarn").join("bin"));
            add(home.join(".volta").join("bin"));
            add(home.join("Library").join("pnpm"));
            add(home.join(".local").join("share").join("pnpm"));
            add(home.join(".aider").join("bin"));
            add(home.join(".opencode").join("bin"));
            add(home.join(".workbuddy").join("bin"));
            add(home.join(".codebuddy").join("bin"));
            add(home.join(".codex").join("bin"));
            add(home.join(".ollama").join("bin"));
            add(home.join(".asdf").join("shims"));
            add(home.join(".local").join("share").join("fnm").join("aliases").join("default").join("bin"));
            add(home.join(".fnm").join("aliases").join("default").join("bin"));
            // Node version managers: nvm / nvs install each version under a
            // separate bin directory, so scan one level of version folders.
            add_node_version_bins(&mut dirs, &home.join(".nvm").join("versions").join("node"), &["bin"]);
            add_node_version_bins(&mut dirs, &home.join(".local").join("share").join("fnm").join("node-versions"), &["installation", "bin"]);
        }
    }
    #[cfg(windows)]
    {
        if let Some(appdata) = std::env::var_os("APPDATA") {
            add(PathBuf::from(&appdata).join("npm"));
        }
        if let Some(local) = std::env::var_os("LOCALAPPDATA") {
            add(PathBuf::from(&local).join("Programs"));
            add(PathBuf::from(&local).join("Programs").join("Ollama"));
            add(PathBuf::from(&local).join("pnpm"));
            add(PathBuf::from(&local).join("Volta").join("bin"));
        }
        if let Some(home) = home_dir() {
            add(home.join(".local").join("bin"));
            add(home.join(".bun").join("bin"));
            add(home.join(".cargo").join("bin"));
            add(home.join(".opencode").join("bin"));
            add(home.join(".workbuddy").join("bin"));
            add(home.join(".codex").join("bin"));
            add(home.join("scoop").join("shims"));
        }
        if let Some(program_data) = std::env::var_os("ProgramData") {
            add(PathBuf::from(program_data).join("chocolatey").join("bin"));
        }
    }
    dirs
}

fn augmented_path() -> Option<std::ffi::OsString> {
    std::env::join_paths(candidate_dirs()).ok()
}

/// Builds a Command for an agent launcher. On Windows, npm-installed CLIs
/// expose a `.cmd`/`.bat` shim that CreateProcess cannot execute directly —
/// it fails with os error 193 — so route those through cmd.exe. The
/// CREATE_NO_WINDOW flag stops the GUI app from flashing a console window
/// whenever it starts one of these console agents in the background.
fn agent_command(path: &Path) -> Command {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x08000000;

        let is_batch = path
            .extension()
            .and_then(|ext| ext.to_str())
            .is_some_and(|ext| matches!(ext.to_ascii_lowercase().as_str(), "cmd" | "bat"));
        let mut command = if is_batch {
            let mut command = Command::new("cmd.exe");
            command.arg("/C").arg(path);
            command
        } else {
            Command::new(path)
        };
        command.creation_flags(CREATE_NO_WINDOW);
        command
    }
    #[cfg(not(windows))]
    {
        Command::new(path)
    }
}

fn is_executable_file(path: &Path) -> bool {
    let Ok(metadata) = std::fs::metadata(path) else {
        return false;
    };
    if !metadata.is_file() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        metadata.permissions().mode() & 0o111 != 0
    }
    #[cfg(not(unix))]
    {
        true
    }
}

fn find_in_directory(dir: &Path, name: &str) -> Option<PathBuf> {
    #[cfg(windows)]
    {
        // npm-installed CLIs ship an extensionless Unix shell script next to
        // their Windows launcher (e.g. `codex` and `codex.cmd`). CreateProcess
        // cannot run the shell script and fails with os error 193, so prefer
        // native executables and Windows launchers over the extensionless
        // script.
        for candidate in [
            format!("{name}.exe"),
            format!("{name}.cmd"),
            format!("{name}.bat"),
            name.to_string(),
        ] {
            let path = dir.join(candidate);
            if is_executable_file(&path) {
                return Some(path);
            }
        }
        None
    }
    #[cfg(not(windows))]
    {
        let path = dir.join(name);
        is_executable_file(&path).then_some(path)
    }
}

fn find_executable(names: &[&str]) -> Option<PathBuf> {
    let dirs = candidate_dirs();
    for name in names {
        for dir in &dirs {
            if let Some(path) = find_in_directory(dir, name) {
                return Some(path);
            }
        }
    }
    None
}

/// Asks the user's login shell where a command lives. GUI apps on macOS get a
/// minimal PATH, so tools installed via nvm, asdf or a custom profile may only
/// be visible through the shell. Only runs from `detect_agents` (not every tick).
#[cfg(unix)]
fn shell_find_executable(names: &[&str]) -> Option<PathBuf> {
    let shell = std::env::var("SHELL").unwrap_or_else(|_| "/bin/zsh".to_string());
    for name in names {
        let script = format!("command -v {name} 2>/dev/null");
        let Ok(output) = Command::new(&shell)
            .args(["-ilc", &script])
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .output()
        else {
            continue;
        };
        let text = String::from_utf8_lossy(&output.stdout);
        if let Some(path) = text
            .lines()
            .rev()
            .map(str::trim)
            .find(|line| line.starts_with('/') && is_executable_file(Path::new(line)))
        {
            return Some(PathBuf::from(path));
        }
    }
    None
}

#[cfg(not(unix))]
fn shell_find_executable(_names: &[&str]) -> Option<PathBuf> {
    None
}

fn scan_agent_path(id: &str) -> Option<PathBuf> {
    let (_, _, _, names) = AGENTS.iter().find(|(agent_id, _, _, _)| *agent_id == id)?;
    let found = find_executable(names);
    if found.is_some() {
        return found;
    }
    match id {
        "opencode" => mac_app_binary("OpenCode.app", "Contents/Resources/opencode-cli"),
        "workbuddy" => mac_app_binary(
            "WorkBuddy.app",
            "Contents/Resources/app.asar.unpacked/cli/bin/codebuddy",
        ),
        _ => None,
    }
}

fn cached_path(id: &str) -> Option<PathBuf> {
    DISCOVERED
        .lock()
        .ok()
        .and_then(|paths| {
            paths
                .iter()
                .find(|(agent_id, _)| *agent_id == id)
                .map(|(_, path)| path.clone())
        })
}

/// Detects Codex, OpenCode and WorkBuddy installations on this machine.
pub fn detect_agents() -> Vec<AgentInfo> {
    let mut discovered: Vec<(&'static str, PathBuf)> = Vec::new();
    let mut result = Vec::new();
    for (id, name, _, names) in AGENTS {
        let path = scan_agent_path(id)
            .or_else(|| shell_find_executable(names))
            .filter(|path| is_executable_file(path));
        if let Some(found) = path.as_ref() {
            discovered.push((id, found.clone()));
        }
        result.push(AgentInfo {
            id: id.to_string(),
            name: name.to_string(),
            available: path.is_some(),
            path: path.map(|path| path.to_string_lossy().to_string()),
        });
    }
    if let Ok(mut cache) = DISCOVERED.lock() {
        *cache = discovered;
    }
    result
}

fn find_agent_path(id: &str) -> Option<PathBuf> {
    cached_path(id)
        .filter(|path| is_executable_file(path))
        .or_else(|| {
            AGENTS
                .iter()
                .find(|(agent_id, _, _, _)| *agent_id == id)
                .and_then(|(_, _, _, names)| find_executable(names))
        })
}

fn kind_for(id: &str) -> AgentKind {
    AGENTS
        .iter()
        .find(|(agent_id, _, _, _)| *agent_id == id)
        .map(|(_, _, kind, _)| *kind)
        .unwrap_or(AgentKind::Codex)
}

/// Picks the preferred agent when it is available, otherwise falls back to the
/// first installed agent in Codex -> OpenCode -> WorkBuddy order.
fn resolve_agent(preferred: &str) -> Option<ResolvedAgent> {
    let preferred = preferred.trim().to_ascii_lowercase();
    let mut order: Vec<&str> = AGENTS.iter().map(|(id, _, _, _)| *id).collect();
    if let Some(position) = order.iter().position(|id| *id == preferred) {
        let chosen = order.remove(position);
        order.insert(0, chosen);
    }
    order.into_iter().find_map(|id| {
        find_agent_path(id).map(|path| ResolvedAgent {
            id,
            kind: kind_for(id),
            bundled_workbuddy: id == "workbuddy"
                && path.to_string_lossy().contains("WorkBuddy.app"),
            path,
        })
    })
}

// ------------------------------------------------------------- models

/// Returns the models advertised by the selected agent itself, so the model
/// picker always matches what that agent can actually run.
pub fn list_models(agent_id: &str) -> Vec<String> {
    let id = agent_id.trim().to_ascii_lowercase();
    let key = if id.is_empty() { "codex" } else { id.as_str() };
    let mut models = match key {
        "codex" => list_codex_models(),
        "opencode" => list_command_models("opencode", &["models"]),
        "workbuddy" => list_workbuddy_models(),
        "ollama" => list_ollama_models(),
        _ => Vec::new(),
    };
    if models.is_empty() {
        if let Some((_, fallback)) = FALLBACK_MODELS.iter().find(|(agent, _)| *agent == key) {
            models = fallback
                .iter()
                .map(|model| (*model).to_string())
                .collect();
        }
    }
    models
}

/// Codex has no plain `models` subcommand; its app-server exposes the full
/// catalog through the `model/list` JSON-RPC method. A short handshake delay
/// is required because the server emits startup notifications before it
/// accepts requests.
fn list_codex_models() -> Vec<String> {
    let Some(path) = find_agent_path("codex") else {
        return Vec::new();
    };
    let mut child = match agent_command(&path)
        .arg("app-server")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
    {
        Ok(child) => child,
        Err(_) => return Vec::new(),
    };
    if let Some(stdin) = child.stdin.as_mut() {
        let _ = writeln!(
            stdin,
            r#"{{"jsonrpc":"2.0","id":1,"method":"initialize","params":{{"clientInfo":{{"name":"super-todo","version":"1.0"}}}}}}"#
        );
        let _ = stdin.flush();
        std::thread::sleep(Duration::from_millis(500));
        let _ = writeln!(
            stdin,
            r#"{{"jsonrpc":"2.0","method":"initialized","params":{{}}}}"#
        );
        let _ = stdin.flush();
        std::thread::sleep(Duration::from_millis(500));
        let _ = writeln!(
            stdin,
            r#"{{"jsonrpc":"2.0","id":2,"method":"model/list","params":{{}}}}"#
        );
        let _ = stdin.flush();
        std::thread::sleep(Duration::from_secs(3));
    }
    let _ = child.kill();
    let Ok(output) = child.wait_with_output() else {
        return Vec::new();
    };
    let stdout = String::from_utf8_lossy(&output.stdout);
    for line in stdout.lines() {
        if !line.contains("\"id\":2") || !line.contains("\"result\"") {
            continue;
        }
        let Ok(value) = serde_json::from_str::<serde_json::Value>(line) else {
            continue;
        };
        let Some(data) = value
            .get("result")
            .and_then(|result| result.get("data"))
            .and_then(|data| data.as_array())
        else {
            continue;
        };
        let models: Vec<String> = data
            .iter()
            .filter(|model| {
                !model
                    .get("hidden")
                    .and_then(|hidden| hidden.as_bool())
                    .unwrap_or(false)
            })
            .filter_map(|model| {
                model
                    .get("id")
                    .or_else(|| model.get("model"))
                    .and_then(|value| value.as_str())
                    .map(str::to_string)
            })
            .filter(|model| !model.is_empty())
            .collect();
        return models;
    }
    Vec::new()
}

/// Agents such as OpenCode list their models with a single CLI command, one
/// `provider/model` id per line.
fn list_command_models(agent_id: &str, args: &[&str]) -> Vec<String> {
    let Some(path) = find_agent_path(agent_id) else {
        return Vec::new();
    };
    let Ok(output) = agent_command(&path).args(args).output() else {
        return Vec::new();
    };
    String::from_utf8_lossy(&output.stdout)
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .map(str::to_string)
        .collect()
}

/// WorkBuddy has no non-interactive model command, so read the user-level
/// model definitions it uses for `/model list`.
fn list_workbuddy_models() -> Vec<String> {
    let mut models = Vec::new();
    if let Some(home) = home_dir() {
        for relative in [
            ".workbuddy/models.json",
            ".codebuddy/models.json",
            "WorkBuddy/models.json",
        ] {
            let path = home.join(relative);
            if let Ok(raw) = std::fs::read_to_string(&path) {
                collect_model_ids(&raw, &mut models);
            }
        }
    }
    models.sort();
    models.dedup();
    models
}

/// Ollama lists locally installed models with `ollama list`. The first column
/// of each row after the header is the full model id (e.g. `llama3.2:latest`).
fn list_ollama_models() -> Vec<String> {
    let Some(path) = find_agent_path("ollama") else {
        return Vec::new();
    };
    let Ok(output) = agent_command(&path).arg("list").output() else {
        return Vec::new();
    };
    if !output.status.success() {
        return Vec::new();
    }
    parse_ollama_list(&String::from_utf8_lossy(&output.stdout))
}

/// Parses the first column of `ollama list` rows, skipping the header.
fn parse_ollama_list(output: &str) -> Vec<String> {
    output
        .lines()
        .skip(1) // NAME ID SIZE MODIFIED header
        .filter_map(|line| line.split_whitespace().next())
        .filter(|name| !name.is_empty())
        .map(str::to_string)
        .collect()
}

fn collect_model_ids(raw: &str, out: &mut Vec<String>) {
    let Ok(value) = serde_json::from_str::<serde_json::Value>(raw) else {
        return;
    };
    let mut push = |id: &str| {
        let id = id.trim();
        if !id.is_empty() && !out.iter().any(|existing| existing == id) {
            out.push(id.to_string());
        }
    };
    match &value {
        serde_json::Value::Array(items) => {
            for item in items {
                match item {
                    serde_json::Value::String(id) => push(id),
                    serde_json::Value::Object(map) => {
                        for key in ["id", "modelId", "model"] {
                            if let Some(id) = map.get(key).and_then(|v| v.as_str()) {
                                push(id);
                                break;
                            }
                        }
                    }
                    _ => {}
                }
            }
        }
        serde_json::Value::Object(map) => {
            for (key, item) in map {
                if let Some(id) = item.as_str() {
                    push(id);
                } else if item.is_object() {
                    let mut found = false;
                    for field in ["id", "modelId", "model"] {
                        if let Some(id) = item.get(field).and_then(|v| v.as_str()) {
                            push(id);
                            found = true;
                            break;
                        }
                    }
                    if !found {
                        push(key);
                    }
                } else {
                    push(key);
                }
            }
        }
        _ => {}
    }
}

// ------------------------------------------------------------ scheduler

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

/// Creates due runs, cancels invalid pending runs and dispatches queued runs
/// with the detected local agent when automatic execution is enabled.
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

    let dispatch_jobs: Vec<(i64, ResolvedAgent, String)> = {
        let Ok(mut db) = state.db.lock() else {
            return false;
        };
        let Ok(snapshot) = db.snapshot() else {
            return false;
        };

        for trigger in due_ai_triggers(&snapshot, &now_local) {
            match db.create_ai_run(
                trigger.todo_id,
                trigger.trigger,
                AiRunSource::Trigger,
                Some(&trigger.scheduled_for),
                trigger.prompt,
            ) {
                Ok(Some(_)) => changed = true,
                Ok(None) => {}
                Err(error) => eprintln!("[super-todo] could not create AI run: {error}"),
            }
        }

        // Cancel queued runs whose task was completed or whose action was
        // disabled/cleared after the request was created.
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
            let action_active = snapshot.ai_actions.iter().any(|action| {
                action.todo_id == run.todo_id
                    && action.trigger == run.trigger
                    && action.enabled
                    && !action.prompt.trim().is_empty()
            });
            if (!task_active || !action_active) && db.cancel_ai_run(run.id).is_ok() {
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
                    jobs.push((claimed.id, agent.clone(), prompt));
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
    for (run_id, agent, prompt) in dispatch_jobs {
        spawn_worker(
            state.db.clone(),
            state.data_dir.clone(),
            run_id,
            agent,
            prompt,
            model.clone(),
        );
    }
    changed
}

fn spawn_worker(
    db: Arc<Mutex<Database>>,
    data_dir: PathBuf,
    run_id: i64,
    agent: ResolvedAgent,
    prompt: String,
    model: String,
) {
    std::thread::Builder::new()
        .name(format!("super-todo-ai-run-{run_id}"))
        .spawn(move || {
            let outcome = execute_agent(
                &agent,
                &prompt,
                &model,
                COMMAND_TIMEOUT,
                &std::env::temp_dir(),
            );
            if let Ok(mut db) = db.lock() {
                let status = if outcome.succeeded {
                    AiRunStatus::Succeeded
                } else {
                    AiRunStatus::Failed
                };
                if let Err(error) = db.finish_ai_run(
                    run_id,
                    status,
                    outcome.output,
                    outcome.error,
                    Some(agent.id),
                ) {
                    eprintln!("[super-todo] could not store AI run result: {error}");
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

// ----------------------------------------------------------- executors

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

fn apply_agent_env(command: &mut Command, agent: &ResolvedAgent) {
    if let Some(path) = augmented_path() {
        command.env("PATH", path);
    }
    if agent.kind == AgentKind::WorkBuddy && agent.bundled_workbuddy {
        let config_dir = home_dir()
            .map(|home| home.join(".workbuddy"))
            .filter(|dir| dir.is_dir())
            .or_else(|| home_dir().map(|home| home.join(".codebuddy")))
            .unwrap_or_else(|| PathBuf::from(".workbuddy"));
        command
            .env("CODEBUDDY_FORCE_LITE_WB_BUNDLE", "1")
            .env("CODEBUDDY_FORCE_HEADLESS_BUNDLE", "1")
            .env("CODEBUDDY_CONFIG_DIR", &config_dir)
            .env("WORKBUDDY_CONFIG_DIR", &config_dir)
            .env("CODEBUDDY_DATA_FOLDER_NAME", ".workbuddy")
            .env("CODEBUDDY_HOST", "workbuddy-desktop")
            .env("CODEBUDDY_DISABLE_IDE", "1")
            .env("CODEBUDDY_DISABLE_PRODUCT_CACHE", "1")
            .env("ELECTRON_RUN_AS_NODE", "1")
            .env("DISABLE_AUTOUPDATER", "1");
    }
}

fn execute_agent(
    agent: &ResolvedAgent,
    prompt: &str,
    model: &str,
    timeout: Duration,
    cwd: &Path,
) -> CommandOutcome {
    let mut command = agent_command(&agent.path);
    let model = model.trim();
    let uses_stdin = match agent.kind {
        AgentKind::Codex => {
            command.args([
                "exec",
                "--skip-git-repo-check",
                "--color",
                "never",
                "--ephemeral",
                "--sandbox",
                "read-only",
            ]);
            if !model.is_empty() {
                command.args(["--model", model]);
            }
            command.arg("-");
            true
        }
        AgentKind::Opencode => {
            command.args(["run", "--standalone", "--auto", "--format", "default"]);
            if !model.is_empty() {
                command.args(["--model", model]);
            }
            command.arg(prompt);
            false
        }
        AgentKind::WorkBuddy => {
            command.args([
                "-p",
                "--output-format",
                "text",
                "--no-session-persistence",
                "--tools",
                "",
            ]);
            if !model.is_empty() {
                command.args(["--model", model]);
            }
            command.arg(prompt);
            false
        }
        AgentKind::Ollama => {
            // `ollama run <model> <prompt>` runs one shot and exits. Ollama
            // needs a model; fall back to the first known one when the user
            // left the picker on its default.
            command.arg("run");
            if model.is_empty() {
                command.arg(
                    FALLBACK_MODELS
                        .iter()
                        .find(|(agent, _)| *agent == "ollama")
                        .and_then(|(_, models)| models.first())
                        .copied()
                        .unwrap_or("llama3.2"),
                );
            } else {
                command.arg(model);
            }
            command.arg(prompt);
            false
        }
    };
    apply_agent_env(&mut command, agent);
    command.current_dir(cwd);
    command
        .stdin(if uses_stdin {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    let mut child = match command.spawn() {
        Ok(child) => child,
        Err(error) => {
            return CommandOutcome {
                succeeded: false,
                output: String::new(),
                error: t_args(
                    "ai.error.spawn_failed",
                    &[format!("{} ({})", agent.id, error)],
                ),
            }
        }
    };
    if uses_stdin {
        if let Some(mut stdin) = child.stdin.take() {
            let _ = stdin.write_all(prompt.as_bytes());
        }
    }
    let stdout_reader = child.stdout.take().map(|mut pipe| {
        std::thread::spawn(move || {
            let mut buffer = Vec::new();
            let _ = pipe.read_to_end(&mut buffer);
            buffer
        })
    });
    let stderr_reader = child.stderr.take().map(|mut pipe| {
        std::thread::spawn(move || {
            let mut buffer = Vec::new();
            let _ = pipe.read_to_end(&mut buffer);
            buffer
        })
    });

    let start = Instant::now();
    let mut timed_out = false;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break Some(status),
            Ok(None) => {
                if start.elapsed() >= timeout {
                    let _ = child.kill();
                    let _ = child.wait();
                    timed_out = true;
                    break None;
                }
                std::thread::sleep(Duration::from_millis(100));
            }
            Err(_) => {
                let _ = child.kill();
                let _ = child.wait();
                break None;
            }
        }
    };

    let stdout = stdout_reader
        .and_then(|reader| reader.join().ok())
        .map(|bytes| String::from_utf8_lossy(&bytes).trim().to_string())
        .unwrap_or_default();
    let stderr = stderr_reader
        .and_then(|reader| reader.join().ok())
        .map(|bytes| String::from_utf8_lossy(&bytes).trim().to_string())
        .unwrap_or_default();

    if timed_out || status.is_none() {
        return CommandOutcome {
            succeeded: false,
            output: stdout,
            error: t("ai.error.timeout").to_string(),
        };
    }
    let status = status.unwrap();
    if status.success() {
        if stdout.is_empty() && is_auth_error(&stderr) {
            return CommandOutcome {
                succeeded: false,
                output: String::new(),
                error: stderr,
            };
        }
        let output = if stdout.is_empty() { stderr } else { stdout };
        CommandOutcome {
            succeeded: true,
            output,
            error: String::new(),
        }
    } else {
        let base = t_args(
            "ai.error.exit_failed",
            &[status.code().unwrap_or(-1).to_string()],
        );
        let error = if stderr.is_empty() {
            base
        } else {
            format!("{base}\n{stderr}")
        };
        CommandOutcome {
            succeeded: false,
            output: stdout,
            error,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detection_lists_all_supported_agents() {
        let agents = detect_agents();
        let ids: Vec<String> = agents.into_iter().map(|agent| agent.id).collect();
        assert_eq!(ids, vec!["codex", "opencode", "workbuddy", "ollama"]);
    }

    #[test]
    fn parses_ollama_list_output() {
        let raw = "NAME                    ID              SIZE      MODIFIED\n\
                   llama3.2:latest         a80c4f465c37    1.9 GB    2 weeks ago\n\
                   qwen2.5:7b              h812f2a4c9d1    4.7 GB    3 weeks ago\n";
        assert_eq!(
            parse_ollama_list(raw),
            vec!["llama3.2:latest", "qwen2.5:7b"]
        );
        assert!(parse_ollama_list("NAME ID SIZE MODIFIED\n").is_empty());
    }

    #[test]
    fn parses_model_ids_from_workbuddy_config() {
        let raw = r#"{"hy3":{"name":"Hy3"},"kimi-k3-2":{"modelId":"kimi-k3-2"},"plain":"gpt-6"}"#;
        let mut models = Vec::new();
        collect_model_ids(raw, &mut models);
        assert!(models.contains(&"hy3".to_string()));
        assert!(models.contains(&"kimi-k3-2".to_string()));
        assert!(models.contains(&"gpt-6".to_string()));
    }

    #[test]
    fn lists_codex_models_when_installed() {
        if find_agent_path("codex").is_none() {
            return;
        }
        let models = list_models("codex");
        assert!(!models.is_empty(), "codex app-server should advertise models");
        assert!(models.iter().any(|model| model.contains("gpt")));
    }

    #[test]
    fn strips_html_from_notes() {
        assert_eq!(
            plain_text_from_html("<p>你好&nbsp;<b>世界</b></p><ul><li>一</li></ul>"),
            "你好 世界 一"
        );
    }

    #[cfg(unix)]
    fn fake_agent(kind: AgentKind, script: &str) -> (tempfile::TempDir, ResolvedAgent) {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("fake-agent");
        std::fs::write(&path, script).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        let agent = ResolvedAgent {
            id: "fake",
            kind,
            path,
            bundled_workbuddy: false,
        };
        (dir, agent)
    }

    #[cfg(unix)]
    #[test]
    fn codex_executor_sends_prompt_on_stdin() {
        let (dir, agent) = fake_agent(AgentKind::Codex, "#!/bin/sh\ncat\n");
        let outcome = execute_agent(
            &agent,
            "来自 stdin 的提示",
            "",
            Duration::from_secs(5),
            dir.path(),
        );
        assert!(outcome.succeeded, "{}", outcome.error);
        assert_eq!(outcome.output, "来自 stdin 的提示");
    }

    #[cfg(unix)]
    #[test]
    fn ollama_passes_model_and_prompt_as_arguments() {
        let (dir, agent) = fake_agent(
            AgentKind::Ollama,
            "#!/bin/sh\nfor arg in \"$@\"; do printf '%s\\n' \"$arg\"; done\n",
        );
        let outcome = execute_agent(
            &agent,
            "hello ollama",
            "llama3.2",
            Duration::from_secs(5),
            dir.path(),
        );
        assert!(outcome.succeeded, "{}", outcome.error);
        assert!(outcome.output.contains("run"));
        assert!(outcome.output.contains("llama3.2"));
        assert!(outcome.output.contains("hello ollama"));

        // Empty model falls back to a known default rather than being omitted.
        let (dir2, agent2) = fake_agent(
            AgentKind::Ollama,
            "#!/bin/sh\nfor arg in \"$@\"; do printf '%s\\n' \"$arg\"; done\n",
        );
        let outcome2 = execute_agent(&agent2, "hi", "", Duration::from_secs(5), dir2.path());
        assert!(outcome2.succeeded, "{}", outcome2.error);
        assert!(outcome2.output.contains("llama3.2"));
    }

    #[cfg(unix)]
    #[test]
    fn opencode_and_workbuddy_pass_prompt_as_argument() {
        let (dir, agent) = fake_agent(
            AgentKind::Opencode,
            "#!/bin/sh\nfor arg in \"$@\"; do printf '%s ' \"$arg\"; done\n",
        );
        let outcome = execute_agent(&agent, "run prompt", "", Duration::from_secs(5), dir.path());
        assert!(outcome.succeeded, "{}", outcome.error);
        assert!(outcome
            .output
            .contains("run --standalone --auto --format default run prompt"));

        let (dir2, agent2) = fake_agent(
            AgentKind::WorkBuddy,
            "#!/bin/sh\nfor arg in \"$@\"; do printf '%s\\n' \"$arg\"; done\n",
        );
        let outcome2 = execute_agent(&agent2, "wb prompt", "", Duration::from_secs(5), dir2.path());
        assert!(outcome2.succeeded, "{}", outcome2.error);
        assert!(outcome2.output.contains("-p"));
        assert!(outcome2.output.contains("wb prompt"));
    }

    #[cfg(unix)]
    #[test]
    fn auth_failure_with_zero_exit_is_reported_as_failed() {
        let (dir, agent) = fake_agent(
            AgentKind::WorkBuddy,
            "#!/bin/sh\necho 'Authentication required. Please use /login command to sign in to your account' >&2\nexit 0\n",
        );
        let outcome = execute_agent(&agent, "hi", "", Duration::from_secs(5), dir.path());
        assert!(!outcome.succeeded);
        assert!(outcome.error.contains("Authentication required"));
    }
}
