//! Scheduler and automatic executor for task AI actions.
//!
//! The scheduler is independent from OS notification scheduling because it
//! needs to mutate the database when a flow trigger slot is reached.
//! Installed agents (Codex, OpenCode, WorkBuddy) are discovered from the
//! GUI app's limited PATH, common install locations and desktop app bundles,
//! so users only pick a detected agent instead of writing a command template.

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use super_todo_core::{
    due_flow_triggers, t, t_args, AiRunSource, AiRunStatus, AiRunTarget,
    AiTrigger, AppSnapshot, TaskAiRun,
};
use super_todo_store::Database;
use tauri::{AppHandle, Manager};
use time::macros::format_description;

use crate::notifications;
use crate::storage::{AgentInfo, ModelOption};
use crate::AppState;

const TICK_INTERVAL: Duration = Duration::from_secs(2);
const COMMAND_TIMEOUT: Duration = Duration::from_secs(10 * 60);
const MAX_DISPATCH_PER_TICK: usize = 4;

/// Cache of paths discovered by `detect_agents`, including locations only
/// found through the user's login shell (for example nvm bins).
static DISCOVERED: Mutex<Vec<(&'static str, PathBuf)>> = Mutex::new(Vec::new());

/// Decodes bytes captured from a child process. Windows console tools
/// (`cmd.exe`, `reg.exe`, `where.exe` and CLI shims) emit text in the system
/// OEM code page (GBK on Chinese Windows), which must not be decoded as UTF-8.
#[cfg(windows)]
fn decode_output(bytes: &[u8]) -> String {
    if let Ok(text) = std::str::from_utf8(bytes) {
        return text.to_string();
    }
    use windows_sys::Win32::Globalization::{MultiByteToWideChar, CP_OEMCP};
    let len = bytes.len().min(i32::MAX as usize) as i32;
    if len == 0 {
        return String::new();
    }
    unsafe {
        let wide_len =
            MultiByteToWideChar(CP_OEMCP, 0, bytes.as_ptr(), len, std::ptr::null_mut(), 0);
        if wide_len > 0 {
            let mut wide = vec![0u16; wide_len as usize];
            let written =
                MultiByteToWideChar(CP_OEMCP, 0, bytes.as_ptr(), len, wide.as_mut_ptr(), wide_len);
            if written > 0 {
                return String::from_utf16_lossy(&wide[..written as usize]);
            }
        }
    }
    String::from_utf8_lossy(bytes).into_owned()
}

#[cfg(not(windows))]
fn decode_output(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AgentKind {
    Codex,
    Opencode,
    WorkBuddy,
}

#[derive(Debug, Clone)]
struct ResolvedAgent {
    id: &'static str,
    kind: AgentKind,
    path: PathBuf,
    bundled_workbuddy: bool,
}

const AGENTS: [(&str, &str, AgentKind, &[&str]); 3] = [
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
        // `workbuddy` on Windows is the desktop-app activation launcher;
        // `codebuddy` / `workbuddy-code` is the non-interactive CLI.
        &["codebuddy", "workbuddy-code", "workbuddy"],
    ),
];

/// Known model ids per agent, used when the agent cannot be queried at
/// runtime (for example a CLI that exposes no model-list command).
const FALLBACK_MODELS: [(&str, &[&str]); 2] = [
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
    // On Windows `HOME` may be set by Git Bash / MSYS2 / dev tooling to a
    // non-user directory; `USERPROFILE` is the real home for agent configs.
    #[cfg(windows)]
    let home = std::env::var_os("USERPROFILE")
        .map(PathBuf::from)
        .filter(|path| !path.as_os_str().is_empty())
        .or_else(|| {
            match (
                std::env::var_os("HOMEDRIVE"),
                std::env::var_os("HOMEPATH"),
            ) {
                (Some(drive), Some(path)) if !drive.is_empty() && !path.is_empty() => {
                    Some(PathBuf::from(drive).join(path))
                }
                _ => None,
            }
        })
        .or_else(|| std::env::var_os("HOME").map(PathBuf::from));
    #[cfg(not(windows))]
    let home = std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from);
    home.filter(|path| !path.as_os_str().is_empty())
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

/// Expands `%VAR%` placeholders in a Windows registry PATH value.
fn expand_windows_env(value: &str) -> String {
    let mut out = String::new();
    let mut rest = value;
    while let Some(start) = rest.find('%') {
        out.push_str(&rest[..start]);
        let after = &rest[start + 1..];
        let Some(end) = after.find('%') else {
            out.push('%');
            out.push_str(after);
            return out;
        };
        let key = &after[..end];
        if key.is_empty() {
            out.push('%');
        } else if let Ok(expanded) = std::env::var(key) {
            out.push_str(&expanded);
        } else {
            out.push('%');
            out.push_str(key);
            out.push('%');
        }
        rest = &after[end + 1..];
    }
    out.push_str(rest);
    out
}

/// Parses the PATH value from `reg.exe query <key> /v Path` output.
fn parse_reg_query_path(output: &str) -> Vec<PathBuf> {
    for line in output.lines() {
        let Some(type_pos) = line
            .find("REG_EXPAND_SZ")
            .or_else(|| line.find("REG_SZ"))
        else {
            continue;
        };
        let rest = line[type_pos..].trim_start_matches(|c: char| !c.is_whitespace());
        let value = rest.trim();
        if value.is_empty() {
            continue;
        }
        return expand_windows_env(value)
            .split(';')
            .map(str::trim)
            .filter(|entry| !entry.is_empty() && !entry.contains('\u{FFFD}'))
            .map(PathBuf::from)
            .collect();
    }
    Vec::new()
}

/// Reads the persisted User and Machine PATH from the Windows registry. A GUI
/// app inherits the Explorer PATH captured at logon, so agents installed or
/// added to PATH afterwards are invisible to `std::env::var_os("PATH")`.
#[cfg(windows)]
fn windows_registry_dirs() -> Vec<PathBuf> {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x08000000;
    static CACHED: OnceLock<Vec<PathBuf>> = OnceLock::new();
    CACHED
        .get_or_init(|| {
            let mut dirs = Vec::new();
            for key in [
                r"HKCU\Environment",
                r"HKLM\SYSTEM\CurrentControlSet\Control\Session Manager\Environment",
            ] {
                let Ok(output) = Command::new("reg.exe")
                    .args(["query", key, "/v", "Path"])
                    .creation_flags(CREATE_NO_WINDOW)
                    .stdin(Stdio::null())
                    .stderr(Stdio::null())
                    .output()
                else {
                    continue;
                };
                for dir in parse_reg_query_path(&decode_output(&output.stdout)) {
                    if !dirs.contains(&dir) {
                        dirs.push(dir);
                    }
                }
            }
            dirs
        })
        .clone()
}

#[cfg(not(windows))]
fn windows_registry_dirs() -> Vec<PathBuf> {
    Vec::new()
}

fn candidate_dirs() -> Vec<PathBuf> {
    let mut dirs: Vec<PathBuf> = Vec::new();
    #[cfg(windows)]
    {
        // cmd.exe cannot resolve commands when PATH grows past roughly 8 KB,
        // so essential directories must come before inherited/discovered ones.
        if let Some(root) = std::env::var_os("SystemRoot") {
            let root = PathBuf::from(root);
            dirs.push(root.join("System32"));
            dirs.push(root.clone());
        }
        for key in ["ProgramFiles", "PROGRAMFILES(X86)"] {
            if let Some(program_files) = std::env::var_os(key) {
                dirs.push(PathBuf::from(program_files).join("nodejs"));
            }
        }
        if let Some(local) = std::env::var_os("LOCALAPPDATA") {
            dirs.push(PathBuf::from(local).join("Programs").join("nodejs"));
        }
    }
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
        for dir in windows_registry_dirs() {
            add(dir);
        }
        // npm .cmd shims invoke `node` from PATH, so make sure common Node.js
        // installations are reachable even when the registry PATH is stale.
        if let Some(program_files) = std::env::var_os("ProgramFiles") {
            add(PathBuf::from(&program_files).join("nodejs"));
        }
        if let Some(program_files_x86) = std::env::var_os("PROGRAMFILES(X86)") {
            add(PathBuf::from(&program_files_x86).join("nodejs"));
        }
        if let Some(appdata) = std::env::var_os("APPDATA") {
            add(PathBuf::from(&appdata).join("npm"));
            add(PathBuf::from(&appdata).join("pnpm"));
        }
        let mut app_roots = Vec::new();
        if let Some(local) = std::env::var_os("LOCALAPPDATA") {
            let local = PathBuf::from(local);
            add(local.join("Programs"));
            add(local.join("Programs").join("nodejs"));
            // WorkBuddy Code CLI's native Windows installer puts codebuddy.exe here.
            add(local.join("codebuddy").join("bin"));
            add(local.join("pnpm"));
            add(local.join("Volta").join("bin"));
            add(local.join("Microsoft").join("WinGet").join("Links"));
            app_roots.push(local.join("Programs"));
        }
        if let Some(program_files) = std::env::var_os("ProgramFiles") {
            app_roots.push(PathBuf::from(program_files));
        }
        if let Some(program_files_x86) = std::env::var_os("PROGRAMFILES(X86)") {
            app_roots.push(PathBuf::from(program_files_x86));
        }
        if let Some(home) = home_dir() {
            add(home.join(".local").join("bin"));
            add(home.join(".bun").join("bin"));
            add(home.join(".cargo").join("bin"));
            add(home.join(".opencode").join("bin"));
            add(home.join(".workbuddy").join("bin"));
            add(home.join(".codebuddy").join("bin"));
            add(home.join(".codex").join("bin"));
            add(home.join("scoop").join("shims"));
        }
        if let Some(program_data) = std::env::var_os("ProgramData") {
            add(PathBuf::from(program_data).join("chocolatey").join("bin"));
        }
        // Windows installers put CLIs inside per-app folders under
        // `%LOCALAPPDATA%\Programs` and `Program Files`, sometimes bundled
        // inside Electron `resources/app.asar.unpacked/cli/bin`.
        let mut app_dirs = Vec::new();
        for root in app_roots {
            if let Ok(entries) = std::fs::read_dir(&root) {
                for entry in entries.flatten() {
                    let path = entry.path();
                    if path.is_dir() {
                        app_dirs.push(path);
                    }
                }
            }
        }
        for app_dir in app_dirs {
            add(app_dir.clone());
            add(app_dir.join("bin"));
            add(app_dir.join("cmd"));
            add(app_dir
                .join("resources")
                .join("app.asar.unpacked")
                .join("cli")
                .join("bin"));
        }
        // Windows Node version managers keep each version in its own folder.
        if let Some(appdata) = std::env::var_os("APPDATA") {
            let appdata = PathBuf::from(appdata);
            add_node_version_bins(&mut dirs, &appdata.join("nvm"), &[]);
            add_node_version_bins(
                &mut dirs,
                &appdata.join("fnm").join("node-versions"),
                &["installation"],
            );
        }
        if let Some(home) = home_dir() {
            add_node_version_bins(
                &mut dirs,
                &home.join("scoop").join("apps"),
                &["current", "bin"],
            );
        }
    }
    dirs
}

fn augmented_path() -> Option<std::ffi::OsString> {
    #[cfg(windows)]
    {
        use std::ffi::OsString;
        // cmd.exe silently stops finding executables (such as `node` invoked
        // by npm `.cmd` shims) once PATH exceeds roughly 8 KB. Keep the
        // curated prefix within that budget and skip long speculative tails.
        const MAX_PATH_LEN: usize = 7900;
        let mut joined = OsString::new();
        for dir in candidate_dirs() {
            let text = dir.as_os_str();
            let name = text.to_string_lossy();
            if name.is_empty() || name.contains(';') {
                continue;
            }
            let next_len = joined.len() + name.len() + usize::from(!joined.is_empty());
            if next_len > MAX_PATH_LEN {
                continue;
            }
            if !joined.is_empty() {
                joined.push(";");
            }
            joined.push(text);
        }
        (!joined.is_empty()).then_some(joined)
    }
    #[cfg(not(windows))]
    {
        std::env::join_paths(candidate_dirs()).ok()
    }
}

/// Builds a Command for an agent launcher. On Windows, npm-installed CLIs
/// expose a `.cmd`/`.bat` shim that CreateProcess cannot execute directly —
/// it fails with os error 193 — so route those through cmd.exe. The
/// CREATE_NO_WINDOW flag stops the GUI app from flashing a console window
/// whenever it starts one of these console agents in the background.
fn agent_command(path: &Path) -> Command {
    #[cfg(windows)]
    let mut command = {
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
    };
    #[cfg(not(windows))]
    let mut command = Command::new(path);

    crate::proxy::apply_to_command(&mut command);
    command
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
        let text = decode_output(&output.stdout);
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

/// Asks `where.exe` to resolve a command using the augmented PATH (which
/// includes the persisted Windows registry PATH). This handles `PATHEXT` shims
/// such as `codex.cmd` and `workbuddy.cmd`.
#[cfg(windows)]
fn shell_find_executable(names: &[&str]) -> Option<PathBuf> {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x08000000;
    let path = augmented_path()?;
    for name in names {
        let mut child = match Command::new("where.exe")
            .arg(name)
            .env("PATH", &path)
            .env("PATHEXT", ".EXE;.CMD;.BAT;.COM")
            .current_dir(std::env::temp_dir())
            .creation_flags(CREATE_NO_WINDOW)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
        {
            Ok(child) => child,
            Err(_) => continue,
        };
        let reader = child.stdout.take().map(|mut stdout| {
            std::thread::spawn(move || {
                let mut buffer = Vec::new();
                let _ = stdout.read_to_end(&mut buffer);
                buffer
            })
        });
        let start = Instant::now();
        let status = loop {
            match child.try_wait() {
                Ok(Some(status)) => break Some(status),
                Ok(None) if start.elapsed() < Duration::from_secs(5) => {
                    std::thread::sleep(Duration::from_millis(50));
                }
                _ => {
                    let _ = child.kill();
                    let _ = child.wait();
                    break None;
                }
            }
        };
        if !status.is_some_and(|status| status.success()) {
            continue;
        }
        let buffer = reader.and_then(|reader| reader.join().ok()).unwrap_or_default();
        let found = decode_output(&buffer)
            .lines()
            .map(str::trim)
            .filter(|line| !line.is_empty())
            .map(PathBuf::from)
            .find(|path| is_executable_file(path));
        if let Some(path) = found {
            return Some(path);
        }
    }
    None
}

#[cfg(not(any(unix, windows)))]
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

// ------------------------------------------------------------ agent install

const INSTALL_TIMEOUT: Duration = Duration::from_secs(10 * 60);

struct InstallPlan {
    program: &'static str,
    args: Vec<String>,
}

fn install_plan(agent_id: &str) -> Result<InstallPlan, String> {
    match agent_id {
        "codex" => {
            // The official standalone installer ships a native binary and does
            // not require Node.js or administrator privileges.
            #[cfg(windows)]
            {
                Ok(InstallPlan {
                    program: "powershell.exe",
                    args: vec![
                        "-NoProfile".into(),
                        "-ExecutionPolicy".into(),
                        "Bypass".into(),
                        "-Command".into(),
                        "irm https://chatgpt.com/codex/install.ps1 | iex".into(),
                    ],
                })
            }
            #[cfg(not(windows))]
            {
                Ok(InstallPlan {
                    program: "sh",
                    args: vec![
                        "-c".into(),
                        "curl -fsSL https://chatgpt.com/codex/install.sh | sh".into(),
                    ],
                })
            }
        }
        "opencode" => {
            #[cfg(windows)]
            {
                if find_executable(&["npm.cmd", "npm"]).is_none() {
                    return Err(t("mcp.agent.install_needs_node").to_string());
                }
                Ok(InstallPlan {
                    program: "cmd.exe",
                    args: vec![
                        "/D".into(),
                        "/C".into(),
                        "npm install -g opencode-ai --no-audit --no-fund".into(),
                    ],
                })
            }
            #[cfg(not(windows))]
            {
                Ok(InstallPlan {
                    program: "sh",
                    args: vec![
                        "-c".into(),
                        "curl -fsSL https://opencode.ai/install | bash".into(),
                    ],
                })
            }
        }
        "workbuddy" => {
            // WorkBuddy Code CLI's native installer is standalone (no Node.js).
            #[cfg(windows)]
            {
                Ok(InstallPlan {
                    program: "powershell.exe",
                    args: vec![
                        "-NoProfile".into(),
                        "-ExecutionPolicy".into(),
                        "Bypass".into(),
                        "-Command".into(),
                        "irm https://www.codebuddy.cn/cli/install.ps1 | iex".into(),
                    ],
                })
            }
            #[cfg(not(windows))]
            {
                Ok(InstallPlan {
                    program: "sh",
                    args: vec![
                        "-c".into(),
                        "curl -fsSL https://www.codebuddy.cn/cli/install.sh | bash".into(),
                    ],
                })
            }
        }
        _ => Err(t("mcp.agent.install_unsupported").to_string()),
    }
}

/// Runs the agent's official installer and refreshes detection afterwards so
/// the newly installed CLI can be selected without restarting the app.
pub fn install_agent(agent_id: &str) -> Result<String, String> {
    let id = agent_id.trim().to_ascii_lowercase();
    if !AGENTS.iter().any(|(agent_id, _, _, _)| *agent_id == id) {
        return Err(t("mcp.agent.install_unsupported").to_string());
    }
    if scan_agent_path(&id).is_some() {
        return Ok(t("mcp.agent.install_already").to_string());
    }
    let plan = install_plan(&id)?;
    let mut command = Command::new(plan.program);
    command.args(plan.args);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x08000000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    crate::proxy::apply_to_command(&mut command);
    command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    let mut child = command
        .spawn()
        .map_err(|error| t_args("mcp.agent.install_spawn_failed", &[error.to_string()]))?;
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
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if start.elapsed() < INSTALL_TIMEOUT => {
                std::thread::sleep(Duration::from_millis(100));
            }
            Ok(None) => {
                kill_child_tree(&mut child);
                return Err(t("mcp.agent.install_timeout").to_string());
            }
            Err(error) => return Err(t_args("mcp.agent.install_failed", &[error.to_string()])),
        }
    };
    let stdout = stdout_reader
        .and_then(|reader| reader.join().ok())
        .map(|bytes| decode_output(&bytes))
        .unwrap_or_default();
    let stderr = stderr_reader
        .and_then(|reader| reader.join().ok())
        .map(|bytes| decode_output(&bytes))
        .unwrap_or_default();
    if !status.success() {
        let detail = [stderr.trim(), stdout.trim()]
            .into_iter()
            .find(|text| !text.is_empty())
            .unwrap_or_default();
        let tail: String = detail
            .chars()
            .rev()
            .take(600)
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .collect();
        return Err(t_args("mcp.agent.install_failed", &[tail]));
    }
    detect_agents();
    if scan_agent_path(&id).is_none() {
        return Err(t("mcp.agent.install_not_detected").to_string());
    }
    Ok(t_args("mcp.agent.install_ok", &[id]))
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
    list_model_options(agent_id)
        .into_iter()
        .map(|option| option.id)
        .collect()
}

/// Returns model ids together with their display names and credit multipliers
/// when the agent exposes them (e.g. WorkBuddy's product config).
pub fn list_model_options(agent_id: &str) -> Vec<ModelOption> {
    let id = agent_id.trim().to_ascii_lowercase();
    let key = if id.is_empty() { "codex" } else { id.as_str() };
    if key == "workbuddy" {
        return list_workbuddy_model_options();
    }
    let lookup = model_credits_lookup();
    let mut options = match key {
        "codex" => list_codex_model_options(),
        "opencode" => list_command_model_options("opencode", &["models"]),
        _ => Vec::new(),
    };
    if options.is_empty() {
        if let Some((_, fallback)) = FALLBACK_MODELS.iter().find(|(agent, _)| *agent == key) {
            options = fallback
                .iter()
                .map(|model| ModelOption {
                    name: (*model).to_string(),
                    id: (*model).to_string(),
                    credits: None,
                })
                .collect();
        }
    }
    for option in &mut options {
        if option.credits.is_none() {
            option.credits = lookup_model_credits(&lookup, &option.id, &option.name);
        }
    }
    options
}

/// Codex has no plain `models` subcommand; its app-server exposes the full
/// catalog through the `model/list` JSON-RPC method. A short handshake delay
/// is required because the server emits startup notifications before it
/// accepts requests.
fn list_codex_model_options() -> Vec<ModelOption> {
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
    let stdout = decode_output(&output.stdout);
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
        let models: Vec<ModelOption> = data
            .iter()
            .filter(|model| {
                !model
                    .get("hidden")
                    .and_then(|hidden| hidden.as_bool())
                    .unwrap_or(false)
            })
            .filter_map(|model| {
                let id = model
                    .get("id")
                    .or_else(|| model.get("model"))
                    .and_then(|value| value.as_str())?;
                if id.is_empty() {
                    return None;
                }
                let name = model
                    .get("displayName")
                    .or_else(|| model.get("name"))
                    .and_then(|value| value.as_str())
                    .unwrap_or(id)
                    .to_string();
                let credits = credits_from_value(
                    model
                        .get("credits")
                        .or_else(|| model.get("creditMultiplier")),
                );
                Some(ModelOption {
                    id: id.to_string(),
                    name,
                    credits,
                })
            })
            .collect();
        return models;
    }
    Vec::new()
}

fn list_codex_models() -> Vec<String> {
    list_codex_model_options()
        .into_iter()
        .map(|option| option.id)
        .collect()
}

/// Agents such as OpenCode list their models with a single CLI command, one
/// `provider/model` id per line.
fn list_command_model_options(agent_id: &str, args: &[&str]) -> Vec<ModelOption> {
    let Some(path) = find_agent_path(agent_id) else {
        return Vec::new();
    };
    let Ok(output) = agent_command(&path).args(args).output() else {
        return Vec::new();
    };
    decode_output(&output.stdout)
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .map(|line| {
            let id = line.split_whitespace().next().unwrap_or(line).to_string();
            let name = id
                .rsplit('/')
                .next()
                .unwrap_or(&id)
                .to_string();
            ModelOption {
                name,
                id,
                credits: None,
            }
        })
        .collect()
}

fn list_command_models(agent_id: &str, args: &[&str]) -> Vec<String> {
    list_command_model_options(agent_id, args)
        .into_iter()
        .map(|option| option.id)
        .collect()
}

/// WorkBuddy has no non-interactive model command, so read the product config
/// snapshot that its own model picker uses, followed by any custom models.
fn list_workbuddy_model_options() -> Vec<ModelOption> {
    let mut models = Vec::new();
    for (path, raw) in agent_product_configs() {
        if path.file_name().and_then(|name| name.to_str()) == Some("models_cache.json") {
            continue;
        }
        models = parse_workbuddy_product_config(&raw);
        if !models.is_empty() {
            break;
        }
    }
    if models.is_empty() {
        return Vec::new();
    }
    let lookup = model_credits_lookup();
    for option in &mut models {
        if option.credits.is_none() {
            option.credits = lookup_model_credits(&lookup, &option.id, &option.name);
        }
    }
    if let Some(home) = home_dir() {
        let mut custom = Vec::new();
        for relative in [
            ".workbuddy/models.json",
            ".codebuddy/models.json",
            "WorkBuddy/models.json",
        ] {
            let path = home.join(relative);
            if let Ok(raw) = std::fs::read_to_string(&path) {
                collect_model_ids(&raw, &mut custom);
            }
        }
        for id in custom {
            if !models.iter().any(|option| option.id == id) {
                models.push(ModelOption {
                    name: id.clone(),
                    id,
                    credits: None,
                });
            }
        }
    }
    models
}

fn push_workbuddy_config(path: PathBuf, files: &mut Vec<(SystemTime, PathBuf)>) {
    if let Ok(modified) = std::fs::metadata(&path).and_then(|meta| meta.modified()) {
        files.push((modified, path));
    }
}

fn collect_product_configs(data_dir: &Path, files: &mut Vec<(SystemTime, PathBuf)>) {
    if let Ok(users) = std::fs::read_dir(data_dir.join("storage")) {
        for user in users.flatten() {
            if let Ok(scopes) = std::fs::read_dir(user.path().join("scoped")) {
                for scope in scopes.flatten() {
                    push_workbuddy_config(
                        scope.path().join("wb-product-config.json"),
                        files,
                    );
                }
            }
        }
    }
    let cache = data_dir.join("cache");
    if let Ok(entries) = std::fs::read_dir(&cache) {
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().to_string();
            if name.starts_with("acc-product-config-v3-") && name.ends_with(".json") {
                push_workbuddy_config(entry.path(), files);
            } else if entry.path().is_dir() {
                if let Ok(nested) = std::fs::read_dir(entry.path()) {
                    for item in nested.flatten() {
                        let nested_name = item.file_name().to_string_lossy().to_string();
                        if nested_name.starts_with("acc-product-config-v3-")
                            && nested_name.ends_with(".json")
                        {
                            push_workbuddy_config(item.path(), files);
                        }
                    }
                }
            }
        }
    }
    if data_dir.join("models_cache.json").is_file() {
        push_workbuddy_config(data_dir.join("models_cache.json"), files);
    }
}

fn agent_config_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    if let Some(home) = home_dir() {
        for name in [".workbuddy", ".codebuddy", ".opencode", ".codex"] {
            dirs.push(home.join(name));
        }
    }
    #[cfg(windows)]
    for key in ["APPDATA", "LOCALAPPDATA"] {
        if let Some(base) = std::env::var_os(key) {
            for name in ["WorkBuddy", "CodeBuddy", "OpenCode", "Codex"] {
                let dir = PathBuf::from(&base).join(name);
                if dir.is_dir() && !dirs.contains(&dir) {
                    dirs.push(dir);
                }
            }
        }
    }
    dirs
}

/// Returns product config snapshots from all installed agents, newest first.
fn agent_product_configs() -> Vec<(PathBuf, String)> {
    let mut files: Vec<(SystemTime, PathBuf)> = Vec::new();
    for data_dir in agent_config_dirs() {
        collect_product_configs(&data_dir, &mut files);
    }
    if let Some(path) = std::env::var_os("ACC_PRODUCT_CONFIG_PATH") {
        push_workbuddy_config(PathBuf::from(path), &mut files);
    }
    files.sort_by(|a, b| b.0.cmp(&a.0));
    files
        .into_iter()
        .filter_map(|(_, path)| {
            std::fs::read_to_string(&path)
                .ok()
                .map(|raw| (path, raw))
        })
        .collect()
}

fn normalize_model_key(raw: &str) -> String {
    let tail = raw.rsplit('/').next().unwrap_or(raw);
    tail.chars()
        .filter(|ch| ch.is_ascii_alphanumeric())
        .flat_map(|ch| ch.to_lowercase())
        .collect()
}

/// Builds a lookup of model display names and credits multipliers from all
/// product config snapshots so Codex and OpenCode can reuse published credits.
fn model_credits_lookup() -> std::collections::HashMap<String, (String, Option<String>)> {
    let mut lookup: std::collections::HashMap<String, (String, Option<String>)> =
        std::collections::HashMap::new();
    for (_, raw) in agent_product_configs() {
        let Ok(root) = serde_json::from_str::<serde_json::Value>(&raw) else {
            continue;
        };
        let data = root
            .get("product-config-snapshot")
            .and_then(|snapshot| snapshot.get("data"))
            .unwrap_or(&root);
        let Some(models) = data.get("models").and_then(|value| value.as_array()) else {
            continue;
        };
        for model in models {
            let Some(id) = model
                .get("id")
                .or_else(|| model.get("slug"))
                .and_then(|value| value.as_str())
            else {
                continue;
            };
            let name = model
                .get("name")
                .or_else(|| model.get("display_name"))
                .or_else(|| model.get("displayName"))
                .and_then(|value| value.as_str())
                .unwrap_or(id)
                .to_string();
            let credits = credits_from_value(model.get("credits"));
            for key in [normalize_model_key(id), normalize_model_key(&name)] {
                if key.is_empty() {
                    continue;
                }
                match lookup.get_mut(&key) {
                    Some(existing) => {
                        if credits.is_some() && existing.1.is_none() {
                            existing.1 = credits.clone();
                        }
                    }
                    None => {
                        lookup.insert(key, (name.clone(), credits.clone()));
                    }
                }
            }
        }
    }
    lookup
}

/// Attaches a credit multiplier from the shared catalog when available.
fn lookup_model_credits(
    lookup: &std::collections::HashMap<String, (String, Option<String>)>,
    id: &str,
    name: &str,
) -> Option<String> {
    [id, name]
        .iter()
        .find_map(|candidate| lookup.get(&normalize_model_key(candidate)))
        .and_then(|(_, credits)| credits.clone())
}

/// Normalizes `x0.29` / `x0.00 credits` / `0.29` into the client's `0.29x` form.
fn normalize_credits(raw: &str) -> Option<String> {
    let trimmed = raw.trim().trim_start_matches('x');
    let number: String = trimmed
        .chars()
        .take_while(|ch| ch.is_ascii_digit() || *ch == '.')
        .collect();
    if number.is_empty() || number == "." {
        None
    } else {
        Some(format!("{number}x"))
    }
}

fn credits_from_value(value: Option<&serde_json::Value>) -> Option<String> {
    match value? {
        serde_json::Value::String(raw) => normalize_credits(raw),
        serde_json::Value::Number(number) => Some(format!("{number}x")),
        _ => None,
    }
}

/// Extracts the models shown by WorkBuddy's own model picker, preserving its
/// order, display names and credit multipliers while skipping internal tier
/// aliases and duplicate display names.
fn parse_workbuddy_product_config(raw: &str) -> Vec<ModelOption> {
    let Ok(root) = serde_json::from_str::<serde_json::Value>(raw) else {
        return Vec::new();
    };
    let data = root
        .get("product-config-snapshot")
        .and_then(|snapshot| snapshot.get("data"))
        .unwrap_or(&root);
    let Some(models) = data.get("models").and_then(|value| value.as_array()) else {
        return Vec::new();
    };
    let cli_models = data
        .get("agents")
        .and_then(|value| value.as_array())
        .and_then(|agents| {
            agents.iter().find(|agent| {
                agent
                    .get("name")
                    .and_then(|name| name.as_str())
                    .is_some_and(|name| name == "cli")
            })
        })
        .and_then(|cli| cli.get("models").and_then(|value| value.as_array()))
        .map(|ids| {
            ids.iter()
                .filter_map(|id| id.as_str().map(str::to_string))
                .collect::<Vec<_>>()
        });

    const ALIASES: [&str; 3] = ["fast-model", "balanced-model", "deep-model"];
    let mut result: Vec<ModelOption> = Vec::new();
    let mut seen_names = std::collections::HashSet::new();
    let mut push = |id: &str, name: &str, credits: Option<String>| {
        if id.is_empty()
            || ALIASES.contains(&id)
            || result.iter().any(|option| option.id == id)
            || !seen_names.insert(name.to_string())
        {
            return;
        }
        result.push(ModelOption {
            id: id.to_string(),
            name: name.to_string(),
            credits,
        });
    };
    if let Some(ids) = cli_models {
        for id in ids {
            let Some(model) = models
                .iter()
                .find(|item| item.get("id").and_then(|v| v.as_str()) == Some(id.as_str()))
            else {
                push(&id, &id, None);
                continue;
            };
            if model
                .get("disabled")
                .and_then(|v| v.as_bool())
                .unwrap_or(false)
            {
                continue;
            }
            let name = model.get("name").and_then(|v| v.as_str()).unwrap_or(&id);
            let credits = credits_from_value(model.get("credits"));
            push(&id, name, credits);
        }
    } else {
        for model in models {
            if model
                .get("disabled")
                .and_then(|v| v.as_bool())
                .unwrap_or(false)
            {
                continue;
            }
            let Some(id) = model.get("id").and_then(|v| v.as_str()) else {
                continue;
            };
            let name = model.get("name").and_then(|v| v.as_str()).unwrap_or(id);
            let credits = credits_from_value(model.get("credits"));
            push(id, name, credits);
        }
    }
    result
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

    let dispatch_jobs: Vec<(i64, i64, ResolvedAgent, String)> = {
        let Ok(mut db) = state.db.lock() else {
            return false;
        };
        let Ok(mut snapshot) = db.snapshot() else {
            return false;
        };
        let stale_cutoff =
            now_ms() - COMMAND_TIMEOUT.as_millis() as i64 - 30_000;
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

        // Flow triggers start a task AI run from the description or flowchart.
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

        // Cancel queued flow runs whose task was completed or whose flow prompt
        // became empty.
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
                    jobs.push((claimed.id, claimed.todo_id, agent.clone(), prompt));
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

/// Handle used to terminate one in-flight AI agent process on user request.
#[derive(Clone, Default)]
struct RunControl {
    cancel: Arc<AtomicBool>,
    pid: Arc<AtomicU32>,
}

impl RunControl {
    fn is_cancelled(&self) -> bool {
        self.cancel.load(Ordering::SeqCst)
    }

    fn set_pid(&self, pid: u32) {
        self.pid.store(pid, Ordering::SeqCst);
    }

    fn terminate(&self) {
        self.cancel.store(true, Ordering::SeqCst);
        #[cfg(unix)]
        {
            let pid = self.pid.load(Ordering::SeqCst) as i32;
            if pid > 0 {
                // The agent leads its own process group, so kill tool subprocesses too.
                unsafe {
                    libc::kill(-pid, libc::SIGKILL);
                }
            }
        }
    }
}

static ACTIVE_RUNS: OnceLock<Mutex<HashMap<i64, RunControl>>> = OnceLock::new();

fn active_runs() -> &'static Mutex<HashMap<i64, RunControl>> {
    ACTIVE_RUNS.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Stops one running AI action: marks its execution request cancelled and
/// kills the agent process tree. Other concurrent runs are unaffected.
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
    agent: ResolvedAgent,
    prompt: String,
    model: String,
) {
    let control = RunControl::default();
    // A stop may arrive between claiming the run and starting this worker.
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
            let outcome = execute_agent_with_control(
                &agent,
                &prompt,
                &model,
                COMMAND_TIMEOUT,
                &std::env::temp_dir(),
                Some(&control),
            );
            if let Ok(mut runs) = active_runs().lock() {
                runs.remove(&run_id);
            }
            // A user stop already wrote the cancelled status; skip result write
            // and completion notification for this run.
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
    #[cfg(windows)]
    {
        // npm `.cmd` shims invoke `node` without an extension; cmd.exe needs
        // PATHEXT to resolve `node.exe` from the augmented PATH.
        command.env("PATHEXT", ".COM;.EXE;.BAT;.CMD");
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

struct TempFileGuard(PathBuf);

impl Drop for TempFileGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

/// Codex `--output-schema` file forcing the final message to be the JSON
/// result envelope used to decide whether an AI action actually succeeded.
fn write_codex_result_schema() -> Option<PathBuf> {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| elapsed.as_nanos())
        .unwrap_or_default();
    let path = std::env::temp_dir().join(format!(
        "super-todo-ai-result-{}-{nanos}.json",
        std::process::id()
    ));
    let schema = serde_json::json!({
        "type": "object",
        "properties": {
            "success": { "type": "boolean" },
            "result": { "type": "string" },
            "error": { "type": "string" }
        },
        "required": ["success", "result", "error"],
        "additionalProperties": false
    });
    std::fs::write(&path, schema.to_string()).ok()?;
    Some(path)
}

#[cfg(unix)]
fn kill_child_tree(child: &mut std::process::Child) {
    let pid = child.id() as i32;
    if pid > 0 {
        // The child leads its own process group, so include tool subprocesses.
        unsafe {
            libc::kill(-pid, libc::SIGKILL);
        }
    }
    let _ = child.kill();
    let _ = child.wait();
}

#[cfg(not(unix))]
fn kill_child_tree(child: &mut std::process::Child) {
    let _ = child.kill();
    let _ = child.wait();
}

fn stale_running_run_ids(snapshot: &AppSnapshot, cutoff_ms: i64) -> Vec<i64> {
    snapshot
        .ai_runs
        .iter()
        .filter(|run| run.status == AiRunStatus::Running)
        .filter(|run| run.started_at.unwrap_or(run.created_at) < cutoff_ms)
        .map(|run| run.id)
        .collect()
}

#[cfg(test)]
fn execute_agent(
    agent: &ResolvedAgent,
    prompt: &str,
    model: &str,
    timeout: Duration,
    cwd: &Path,
) -> CommandOutcome {
    execute_agent_with_control(agent, prompt, model, timeout, cwd, None)
}

fn execute_agent_with_control(
    agent: &ResolvedAgent,
    prompt: &str,
    model: &str,
    timeout: Duration,
    cwd: &Path,
    control: Option<&RunControl>,
) -> CommandOutcome {
    if control.is_some_and(RunControl::is_cancelled) {
        return CommandOutcome {
            succeeded: false,
            output: String::new(),
            error: String::new(),
        };
    }
    #[cfg(windows)]
    let path = if agent.kind == AgentKind::WorkBuddy
        && agent
            .path
            .file_name()
            .and_then(|name| name.to_str())
            .is_some_and(|name| name.to_ascii_lowercase().starts_with("workbuddy"))
    {
        find_executable(&["codebuddy", "workbuddy-code"]).unwrap_or_else(|| agent.path.clone())
    } else {
        agent.path.clone()
    };
    #[cfg(not(windows))]
    let path = agent.path.clone();

    let mut command = agent_command(&path);
    let model = model.trim();
    let schema_guard = if agent.kind == AgentKind::Codex {
        write_codex_result_schema().map(TempFileGuard)
    } else {
        None
    };
    let uses_stdin = match agent.kind {
        AgentKind::Codex => {
            command.args([
                "exec",
                "--json",
                "--skip-git-repo-check",
                "--color",
                "never",
                "--ephemeral",
                "--sandbox",
                "read-only",
            ]);
            if let Some(guard) = schema_guard.as_ref() {
                command.arg("--output-schema").arg(&guard.0);
            }
            if !model.is_empty() {
                command.args(["--model", model]);
            }
            command.arg("-");
            true
        }
        AgentKind::Opencode => {
            command.args(["run", "--standalone", "--auto", "--format", "json"]);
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
                "json",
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
    };
    apply_agent_env(&mut command, agent);
    command.current_dir(cwd);
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        command.process_group(0);
    }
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
    if let Some(control) = control {
        control.set_pid(child.id());
    }
    if uses_stdin {
        if let Some(mut stdin) = child.stdin.take() {
            let _ = stdin.write_all(prompt.as_bytes());
        }
    }
    let (stdout_tx, stdout_rx) = std::sync::mpsc::channel();
    let (stderr_tx, stderr_rx) = std::sync::mpsc::channel();
    let _stdout_reader = child.stdout.take().map(|mut pipe| {
        let tx = stdout_tx.clone();
        std::thread::spawn(move || {
            let mut buffer = Vec::new();
            let _ = pipe.read_to_end(&mut buffer);
            let _ = tx.send(buffer);
        })
    });
    drop(stdout_tx);
    let _stderr_reader = child.stderr.take().map(|mut pipe| {
        let tx = stderr_tx.clone();
        std::thread::spawn(move || {
            let mut buffer = Vec::new();
            let _ = pipe.read_to_end(&mut buffer);
            let _ = tx.send(buffer);
        })
    });
    drop(stderr_tx);

    let start = Instant::now();
    let mut timed_out = false;
    let status = loop {
        if control.is_some_and(RunControl::is_cancelled) {
            kill_child_tree(&mut child);
            break None;
        }
        match child.try_wait() {
            Ok(Some(status)) => break Some(status),
            Ok(None) => {
                if start.elapsed() >= timeout {
                    kill_child_tree(&mut child);
                    timed_out = true;
                    break None;
                }
                std::thread::sleep(Duration::from_millis(100));
            }
            Err(_) => {
                kill_child_tree(&mut child);
                break None;
            }
        }
    };

    let stdout = stdout_rx
        .recv_timeout(Duration::from_secs(2))
        .map(|bytes| decode_output(&bytes).trim().to_string())
        .unwrap_or_default();
    let stderr = stderr_rx
        .recv_timeout(Duration::from_secs(2))
        .map(|bytes| decode_output(&bytes).trim().to_string())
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
        if is_workbuddy_launcher_output(&stdout) {
            return CommandOutcome {
                succeeded: false,
                output: stdout,
                error: t("ai.error.workbuddy_launcher").to_string(),
            };
        }
        return match agent.kind {
            AgentKind::Codex => parse_codex_json(&stdout)
                .unwrap_or_else(|| verify_plain_output(&stdout, &stderr)),
            AgentKind::Opencode => parse_opencode_json(&stdout)
                .unwrap_or_else(|| verify_plain_output(&stdout, &stderr)),
            AgentKind::WorkBuddy => parse_workbuddy_json(&stdout)
                .unwrap_or_else(|| verify_plain_output(&stdout, &stderr)),
        };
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

/// Verifies that an agent process which exited with code 0 actually produced
/// the requested action result. Exit status alone is not enough: agents may
/// exit 0 after a failed turn, after printing an error, or with no output.
fn verify_plain_output(stdout: &str, stderr: &str) -> CommandOutcome {
    let output = stdout.trim();
    if output.is_empty() {
        let stderr = stderr.trim();
        let error = if stderr.is_empty() {
            t("ai.error.empty_result").to_string()
        } else {
            stderr.to_string()
        };
        return CommandOutcome {
            succeeded: false,
            output: String::new(),
            error,
        };
    }
    verify_result_text(output)
}

struct ActionEnvelope {
    success: bool,
    result: String,
    error: String,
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

/// WorkBuddy's Windows `workbuddy.exe`/`.cmd` is a desktop-app activation
/// launcher: it prints `activation-log ...` lines and exits 0 without running
/// the prompt. Detect that so it is never stored as an AI result.
fn is_workbuddy_launcher_output(text: &str) -> bool {
    text.contains("activation-log")
        && (text.contains("wait-connect")
            || text.contains("WorkBuddyActivation")
            || text.contains("verify-signature"))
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
    if is_workbuddy_launcher_output(trimmed) {
        return CommandOutcome {
            succeeded: false,
            output: trimmed.to_string(),
            error: t("ai.error.workbuddy_launcher").to_string(),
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
/// result (for example because a site required login). These are matched
/// anywhere in the result, including inside a JSON envelope that wrongly
/// claims success.
fn incomplete_result_marker(text: &str) -> Option<&'static str> {
    const ZH_MARKERS: &[&str] = &[
        "无法核实",
        "无法确认",
        "无法确定",
        "无法访问",
        "无法打开",
        "无法读取",
        "无法获取",
        "无法查看",
        "无法验证",
        "无法判断",
        "无法登录",
        "无法检索",
        "无法搜索",
        "未能核实",
        "未能确认",
        "未能确定",
        "未能访问",
        "未能打开",
        "未能读取",
        "未能获取",
        "未能查看",
        "未能验证",
        "未能检索",
        "未能搜索",
        "不能核实",
        "不能确认",
        "不能确定",
        "不能访问",
        "不能打开",
        "不能读取",
        "不能获取",
        "不能查看",
        "需要登录",
        "要求登录",
        "需要完成双重验证",
        "要求完成双重验证",
        "需要双重验证",
        "需要身份验证",
        "登录后才能",
        "权限不足",
        "没有权限",
        "拒绝访问",
    ];
    if let Some(marker) = ZH_MARKERS.iter().find(|marker| text.contains(**marker)) {
        return Some(*marker);
    }
    let lower = text.to_ascii_lowercase();
    const EN_MARKERS: &[&str] = &[
        "unable to verify",
        "unable to confirm",
        "unable to access",
        "unable to open",
        "unable to read",
        "unable to retrieve",
        "unable to view",
        "unable to determine",
        "cannot verify",
        "cannot confirm",
        "cannot access",
        "cannot open",
        "cannot read",
        "cannot retrieve",
        "cannot view",
        "cannot determine",
        "can't verify",
        "can't confirm",
        "can't access",
        "can't open",
        "can't read",
        "can't retrieve",
        "can't view",
        "could not verify",
        "could not confirm",
        "could not access",
        "could not open",
        "could not read",
        "could not retrieve",
        "could not view",
        "could not determine",
        "couldn't verify",
        "couldn't confirm",
        "couldn't access",
        "couldn't open",
        "couldn't read",
        "failed to verify",
        "failed to confirm",
        "failed to access",
        "failed to open",
        "failed to read",
        "login required",
        "requires login",
        "need to log in",
        "authentication required",
        "requires two-factor",
        "access denied",
        "permission denied",
    ];
    EN_MARKERS
        .iter()
        .find(|marker| lower.contains(**marker))
        .copied()
}

fn structured_outcome(message: String, failure: Option<String>) -> CommandOutcome {
    if let Some(error) = failure {
        return CommandOutcome {
            succeeded: false,
            output: message,
            error,
        };
    }
    if message.trim().is_empty() {
        return CommandOutcome {
            succeeded: false,
            output: String::new(),
            error: t("ai.error.empty_result").to_string(),
        };
    }
    verify_result_text(&message)
}

fn event_error_detail(value: &serde_json::Value) -> String {
    value
        .pointer("/error/data/message")
        .and_then(|v| v.as_str())
        .or_else(|| value.pointer("/error/message").and_then(|v| v.as_str()))
        .or_else(|| value.get("message").and_then(|v| v.as_str()))
        .or_else(|| value.get("error").and_then(|v| v.as_str()))
        .or_else(|| value.pointer("/error/name").and_then(|v| v.as_str()))
        .unwrap_or("")
        .trim()
        .to_string()
}

/// Parses Codex `exec --json` JSONL events. Success requires a completed turn
/// with a non-empty agent message and no `turn.failed` / `error` event.
fn parse_codex_json(stdout: &str) -> Option<CommandOutcome> {
    const KINDS: &[&str] = &[
        "thread.started",
        "turn.started",
        "item.started",
        "item.updated",
        "item.completed",
        "turn.completed",
        "turn.failed",
        "error",
    ];
    let mut recognized = false;
    let mut message = String::new();
    let mut failure: Option<String> = None;
    for line in stdout
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
    {
        let Ok(value) = serde_json::from_str::<serde_json::Value>(line) else {
            continue;
        };
        let Some(kind) = value.get("type").and_then(|v| v.as_str()) else {
            continue;
        };
        if !KINDS.contains(&kind) {
            continue;
        }
        recognized = true;
        match kind {
            "item.completed" => {
                let item = value.get("item");
                if item
                    .and_then(|item| item.get("type"))
                    .and_then(|v| v.as_str())
                    == Some("agent_message")
                {
                    if let Some(text) = item
                        .and_then(|item| item.get("text"))
                        .and_then(|v| v.as_str())
                    {
                        let text = text.trim();
                        if !text.is_empty() {
                            message = text.to_string();
                        }
                    }
                }
            }
            "turn.failed" | "error" => {
                let detail = event_error_detail(&value);
                failure.get_or_insert_with(|| {
                    if detail.is_empty() {
                        t("ai.error.agent_failed").to_string()
                    } else {
                        detail.clone()
                    }
                });
            }
            _ => {}
        }
    }
    if !recognized {
        return None;
    }
    Some(structured_outcome(message, failure))
}

/// Parses OpenCode `run --format json` JSONL events. Success requires non-empty
/// assistant text and no `error` event.
fn parse_opencode_json(stdout: &str) -> Option<CommandOutcome> {
    const KINDS: &[&str] = &[
        "step_start",
        "step_finish",
        "text",
        "reasoning",
        "tool_use",
        "retry",
        "background_wait",
        "error",
    ];
    let mut recognized = false;
    let mut message = String::new();
    let mut failure: Option<String> = None;
    for line in stdout
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
    {
        let Ok(value) = serde_json::from_str::<serde_json::Value>(line) else {
            continue;
        };
        let Some(kind) = value.get("type").and_then(|v| v.as_str()) else {
            continue;
        };
        if !KINDS.contains(&kind) {
            continue;
        }
        recognized = true;
        match kind {
            "text" => {
                if let Some(text) = value.pointer("/part/text").and_then(|v| v.as_str()) {
                    let text = text.trim();
                    if !text.is_empty() {
                        message = text.to_string();
                    }
                }
            }
            "error" => {
                let detail = event_error_detail(&value);
                failure.get_or_insert_with(|| {
                    if detail.is_empty() {
                        t("ai.error.agent_failed").to_string()
                    } else {
                        detail.clone()
                    }
                });
            }
            _ => {}
        }
    }
    if !recognized {
        return None;
    }
    Some(structured_outcome(message, failure))
}

/// Parses CodeBuddy/WorkBuddy `--output-format json` output (a result frame,
/// a JSON array of messages, or JSONL stream frames). Success requires a
/// non-error result frame with non-empty result text.
fn parse_workbuddy_json(stdout: &str) -> Option<CommandOutcome> {
    let trimmed = stdout.trim();
    if trimmed.is_empty() {
        return None;
    }
    let frames: Vec<serde_json::Value> =
        if let Ok(value) = serde_json::from_str::<serde_json::Value>(trimmed) {
            match value {
                serde_json::Value::Array(items) => items,
                serde_json::Value::Object(_) => vec![value],
                _ => return None,
            }
        } else {
            let mut items = Vec::new();
            let mut recognized = false;
            for line in trimmed
                .lines()
                .map(str::trim)
                .filter(|line| !line.is_empty())
            {
                let Ok(value) = serde_json::from_str::<serde_json::Value>(line) else {
                    continue;
                };
                if value.get("type").is_some()
                    || value.get("is_error").is_some()
                    || value.get("result").is_some()
                {
                    recognized = true;
                    items.push(value);
                }
            }
            if !recognized {
                return None;
            }
            items
        };

    let mut result_frame: Option<&serde_json::Value> = None;
    let mut response_frame: Option<&serde_json::Value> = None;
    let mut recognized = false;
    for frame in &frames {
        let Some(object) = frame.as_object() else {
            continue;
        };
        if object.get("type").and_then(|v| v.as_str()).is_some() {
            recognized = true;
        }
        if object.get("type").and_then(|v| v.as_str()) == Some("result") {
            result_frame = Some(frame);
        } else if object.get("is_error").is_some() || object.get("result").is_some() {
            result_frame = Some(frame);
            recognized = true;
        } else if object.get("response").and_then(|v| v.as_str()).is_some() {
            response_frame = Some(frame);
            recognized = true;
        }
    }
    if !recognized {
        return None;
    }
    let Some(frame) = result_frame.or(response_frame) else {
        return Some(CommandOutcome {
            succeeded: false,
            output: String::new(),
            error: t("ai.error.empty_result").to_string(),
        });
    };

    let is_error = frame
        .get("is_error")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    let subtype = frame
        .get("subtype")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim();
    let text = frame
        .get("result")
        .and_then(|v| v.as_str())
        .or_else(|| frame.get("response").and_then(|v| v.as_str()))
        .unwrap_or("")
        .trim()
        .to_string();
    if is_error || (!subtype.is_empty() && subtype != "success") {
        let mut detail = frame
            .get("error")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim()
            .to_string();
        if detail.is_empty() {
            if let Some(errors) = frame.get("errors").and_then(|v| v.as_array()) {
                detail = errors
                    .iter()
                    .filter_map(|item| item.as_str())
                    .map(str::trim)
                    .filter(|item| !item.is_empty())
                    .collect::<Vec<_>>()
                    .join("; ");
            }
        }
        if detail.is_empty() && !text.is_empty() {
            detail = text.clone();
        }
        if detail.is_empty() && !subtype.is_empty() {
            detail = subtype.to_string();
        }
        if detail.is_empty() {
            detail = t("ai.error.agent_failed").to_string();
        }
        return Some(CommandOutcome {
            succeeded: false,
            output: text,
            error: detail,
        });
    }
    if text.is_empty() {
        return Some(CommandOutcome {
            succeeded: false,
            output: String::new(),
            error: t("ai.error.empty_result").to_string(),
        });
    }
    Some(verify_result_text(&text))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detection_lists_all_supported_agents() {
        let agents = detect_agents();
        let ids: Vec<String> = agents.into_iter().map(|agent| agent.id).collect();
        assert_eq!(ids, vec!["codex", "opencode", "workbuddy"]);
    }

    #[test]
    fn parses_windows_registry_path() {
        let out = "\r\n    HKEY_CURRENT_USER\\Environment\r\n    Path    REG_EXPAND_SZ    C:\\Tools\\bin;%USERPROFILE%\\.workbuddy\\bin\r\n";
        let dirs = parse_reg_query_path(out);
        assert_eq!(dirs.len(), 2);
        assert_eq!(dirs[0], PathBuf::from("C:\\Tools\\bin"));
        assert!(dirs[1].to_string_lossy().ends_with(".workbuddy\\bin"));
        assert!(parse_reg_query_path("    Path    REG_SZ    \r\n").is_empty());
    }

    #[test]
    fn expands_windows_env_vars() {
        let expanded = expand_windows_env("%UNKNOWN_SUPER_TODO_VAR%\\bin;C:\\Tools");
        assert_eq!(expanded, "%UNKNOWN_SUPER_TODO_VAR%\\bin;C:\\Tools");
        let key = if cfg!(windows) { "USERPROFILE" } else { "PATH" };
        let expanded = expand_windows_env(&format!("%{key}%\\bin"));
        assert_eq!(expanded, format!("{}\\bin", std::env::var(key).unwrap()));
    }

    #[test]
    fn parses_workbuddy_product_config_models_in_client_order() {
        let raw = r#"{
            "product-config-snapshot": {
                "savedAt": "2026-12-29",
                "data": {
                    "models": [
                        {"id": "fast-model", "name": "快速"},
                        {"id": "hy4std", "name": "Hy4", "credits": "x0.29"},
                        {"id": "hy4.1-flash", "name": "Hy4.1 flash", "credits": "x0.00"},
                        {"id": "hy4.1-flash-paid", "name": "Hy4.1 flash", "credits": "x0.03"},
                        {"id": "kimi-k3.2-flash", "name": "Kimi-K3.2-Flash", "credits": "x0.10"},
                        {"id": "disabled-model", "name": "Disabled", "disabled": true}
                    ],
                    "agents": [
                        {"name": "cli", "models": ["fast-model", "hy4std", "hy4.1-flash", "hy4.1-flash-paid", "kimi-k3.2-flash", "disabled-model"]}
                    ]
                }
            }
        }"#;
        assert_eq!(
            parse_workbuddy_product_config(raw),
            vec![
                ModelOption {
                    id: "hy4std".into(),
                    name: "Hy4".into(),
                    credits: Some("0.29x".into()),
                },
                ModelOption {
                    id: "hy4.1-flash".into(),
                    name: "Hy4.1 flash".into(),
                    credits: Some("0.00x".into()),
                },
                ModelOption {
                    id: "kimi-k3.2-flash".into(),
                    name: "Kimi-K3.2-Flash".into(),
                    credits: Some("0.10x".into()),
                },
            ]
        );
        assert!(parse_workbuddy_product_config("{}").is_empty());
    }

    #[test]
    fn rejects_workbuddy_activation_launcher_logs() {
        let raw = r"activation-log verify-signature role=self ms=47 result=trusted activation-log create-pipe ok=true err=0 firstInstance=true name=\.\pipe\WorkBuddyActivation-8be71c1eaa89217c activation-log wait-connect wait-aborted result=0 err=183 (child exited) activation-log observe child-exited exitCode=0";
        assert!(is_workbuddy_launcher_output(raw));
        let outcome = verify_result_text(raw);
        assert!(!outcome.succeeded);
        assert_eq!(outcome.error, t("ai.error.workbuddy_launcher"));
        assert!(!is_workbuddy_launcher_output("已完成：共找到 12 个 Bug。"));
    }

    #[test]
    fn matches_credits_across_provider_prefix_and_case() {
        let mut lookup = std::collections::HashMap::new();
        lookup.insert(
            normalize_model_key("glm-5.4"),
            ("GLM-5.4".into(), Some("0.69x".into())),
        );
        lookup.insert(
            normalize_model_key("DeepSeek-V4.1-Flash"),
            ("DeepSeek-V4.1-Flash".into(), Some("0.11x".into())),
        );
        assert_eq!(
            lookup_model_credits(&lookup, "scnet/GLM-5.4", "GLM-5.4"),
            Some("0.69x".into())
        );
        assert_eq!(
            lookup_model_credits(&lookup, "deepseek-v4.1-flash", "DeepSeek-V4.1-Flash"),
            Some("0.11x".into())
        );
        assert_eq!(lookup_model_credits(&lookup, "gpt-6.3-astra", "GPT-6.3-Astra"), None);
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
    fn timed_out_executor_kills_child_tree_and_returns_promptly() {
        let (dir, agent) = fake_agent(
            AgentKind::Codex,
            "#!/bin/sh\n(sleep 30) &\nsleep 30\n",
        );
        let started = Instant::now();
        let outcome = execute_agent(&agent, "hi", "", Duration::from_millis(300), dir.path());
        assert!(!outcome.succeeded);
        assert!(outcome.error.contains("超时") || outcome.error.to_lowercase().contains("timed out"));
        assert!(started.elapsed() < Duration::from_secs(5));
    }

    #[cfg(unix)]
    #[test]
    fn cancelled_executor_kills_child_tree_and_returns_promptly() {
        let (dir, agent) = fake_agent(
            AgentKind::Codex,
            "#!/bin/sh\n(sleep 30) &\nsleep 30\n",
        );
        let control = RunControl::default();
        let stopper_control = control.clone();
        let stopper = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(200));
            stopper_control.terminate();
        });
        let started = Instant::now();
        let outcome = execute_agent_with_control(
            &agent,
            "hi",
            "",
            Duration::from_secs(30),
            dir.path(),
            Some(&control),
        );
        stopper.join().unwrap();
        assert!(!outcome.succeeded);
        assert!(started.elapsed() < Duration::from_secs(5));
    }

    #[test]
    fn stop_ai_run_marks_running_request_cancelled() {
        use super_todo_core::{CreateTodoInput, Priority};
        use crate::github::GithubSyncStore;
        use super_todo_store::Database;

        let dir = tempfile::tempdir().unwrap();
        let db = Arc::new(Mutex::new(
            Database::open(dir.path().join("super-todo.db")).unwrap(),
        ));
        let state = crate::AppState {
            db: db.clone(),
            sync: Mutex::new(GithubSyncStore::new(GithubSyncStore::config_path(dir.path()))),
            sync_gate: tokio::sync::Mutex::new(()),
            data_dir: dir.path().to_path_buf(),
            default_data_dir: dir.path().to_path_buf(),
            default_update_download_dir: dir.path().join("updates"),
            settings: Mutex::new(crate::storage::AppSettings::load(
                crate::storage::AppSettings::config_path(dir.path()),
            )),
            app_handle: None,
            mcp: Mutex::new(crate::McpRuntime {
                port: 0,
                cancel: None,
            }),
            sync_conflict: Mutex::new(None),
        };
        let (todo_id, run_id) = {
            let mut db = state.db.lock().unwrap();
            let list_id = db.snapshot().unwrap().lists[0].id;
            db.create_todo(CreateTodoInput {
                title: "停止测试".into(),
                notes: String::new(),
                priority: Priority::Medium,
                due_date: None,
                risk_date: None,
                external: false,
                list_id,
            })
            .unwrap();
            let todo_id = db.snapshot().unwrap().todos[0].id;
            let run = db
                .create_ai_run(
                    todo_id,
                    AiTrigger::Flow,
                    AiRunSource::Manual,
                    None,
                    "检查任务".into(),
                )
                .unwrap()
                .unwrap();
            db.claim_ai_run(run.id, "codex").unwrap();
            (todo_id, run.id)
        };
        let control = RunControl::default();
        active_runs()
            .lock()
            .unwrap()
            .insert(run_id, control.clone());

        let snapshot = stop_ai_run(&state, run_id).expect("stop should succeed");
        let run = snapshot
            .ai_runs
            .iter()
            .find(|run| run.id == run_id)
            .unwrap();
        assert_eq!(run.todo_id, todo_id);
        assert_eq!(run.status, AiRunStatus::Cancelled);
        assert_eq!(run.error, t("ai.error.cancelled_by_user"));
        assert!(control.is_cancelled());
        assert!(stop_ai_run(&state, run_id).is_ok());

        active_runs().lock().unwrap().remove(&run_id);
    }

    #[test]
    fn detects_stale_running_runs_past_timeout() {
        let run = TaskAiRun {
            id: 7,
            todo_id: 1,
            target_kind: super_todo_core::AiRunTarget::Task,
            flow_run_id: None,
            flow_id: None,
            step_id: None,
            step_description: None,
            trigger: AiTrigger::Repeat,
            source: AiRunSource::Trigger,
            scheduled_for: Some("2026-12-26T11:18".into()),
            status: AiRunStatus::Running,
            prompt: "p".into(),
            result: String::new(),
            error: String::new(),
            agent: "codex".into(),
            created_at: 100,
            started_at: Some(200),
            finished_at: None,
            dismissed: false,
        };
        let snapshot = AppSnapshot {
            ai_runs: vec![run],
            ..Default::default()
        };
        assert!(stale_running_run_ids(&snapshot, 200).is_empty());
        assert_eq!(stale_running_run_ids(&snapshot, 201), vec![7]);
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
            .contains("run --standalone --auto --format json run prompt"));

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

    #[cfg(unix)]
    #[test]
    fn zero_exit_without_result_is_reported_as_failed() {
        let (dir, agent) = fake_agent(AgentKind::WorkBuddy, "#!/bin/sh\nexit 0\n");
        let outcome = execute_agent(&agent, "hi", "", Duration::from_secs(5), dir.path());
        assert!(!outcome.succeeded);
        assert!(
            outcome.error.contains("未返回执行结果") || outcome.error.contains("did not return")
        );

        let (dir2, agent2) = fake_agent(
            AgentKind::WorkBuddy,
            "#!/bin/sh\necho 'Error: model not available' >&2\nexit 0\n",
        );
        let outcome2 = execute_agent(&agent2, "hi", "", Duration::from_secs(5), dir2.path());
        assert!(!outcome2.succeeded);
        assert!(outcome2.error.contains("model not available"));
    }

    #[cfg(unix)]
    #[test]
    fn zero_exit_with_error_text_is_reported_as_failed() {
        let (dir, agent) = fake_agent(
            AgentKind::WorkBuddy,
            "#!/bin/sh\necho 'Error: request failed with status 500'\nexit 0\n",
        );
        let outcome = execute_agent(&agent, "hi", "", Duration::from_secs(5), dir.path());
        assert!(!outcome.succeeded);
        assert!(outcome.error.contains("request failed"));
    }

    #[cfg(unix)]
    #[test]
    fn codex_json_requires_agent_message_and_detects_turn_failure() {
        let (dir, agent) = fake_agent(
            AgentKind::Codex,
            "#!/bin/sh\nprintf '%s\\n' '{\"type\":\"thread.started\",\"thread_id\":\"t1\"}' '{\"type\":\"turn.started\"}' '{\"type\":\"item.completed\",\"item\":{\"id\":\"i1\",\"type\":\"agent_message\",\"text\":\"风险分析结果\"}}' '{\"type\":\"turn.completed\"}'\n",
        );
        let outcome = execute_agent(&agent, "hi", "", Duration::from_secs(5), dir.path());
        assert!(outcome.succeeded, "{}", outcome.error);
        assert_eq!(outcome.output, "风险分析结果");

        let (dir2, agent2) = fake_agent(
            AgentKind::Codex,
            "#!/bin/sh\nprintf '%s\\n' '{\"type\":\"turn.started\"}' '{\"type\":\"turn.failed\",\"error\":{\"message\":\"stream error: 500\"}}'\n",
        );
        let outcome2 = execute_agent(&agent2, "hi", "", Duration::from_secs(5), dir2.path());
        assert!(!outcome2.succeeded);
        assert!(outcome2.error.contains("stream error"));

        let (dir3, agent3) = fake_agent(
            AgentKind::Codex,
            "#!/bin/sh\nprintf '%s\\n' '{\"type\":\"turn.started\"}' '{\"type\":\"turn.completed\"}'\n",
        );
        let outcome3 = execute_agent(&agent3, "hi", "", Duration::from_secs(5), dir3.path());
        assert!(!outcome3.succeeded);
        assert!(
            outcome3.error.contains("未返回执行结果") || outcome3.error.contains("did not return")
        );
    }

    #[cfg(unix)]
    #[test]
    fn opencode_json_error_event_fails_even_with_text() {
        let (dir, agent) = fake_agent(
            AgentKind::Opencode,
            "#!/bin/sh\nprintf '%s\\n' '{\"type\":\"text\",\"part\":{\"type\":\"text\",\"text\":\"部分结果\"}}' '{\"type\":\"error\",\"error\":{\"name\":\"APIError\",\"data\":{\"message\":\"Rate limit exceeded\"}}}'\n",
        );
        let outcome = execute_agent(&agent, "hi", "", Duration::from_secs(5), dir.path());
        assert!(!outcome.succeeded);
        assert!(outcome.error.contains("Rate limit exceeded"));
    }

    #[cfg(unix)]
    #[test]
    fn workbuddy_json_result_frame_decides_success() {
        let (dir, agent) = fake_agent(
            AgentKind::WorkBuddy,
            "#!/bin/sh\nprintf '%s\\n' '[{\"type\":\"assistant\"},{\"type\":\"result\",\"subtype\":\"success\",\"is_error\":false,\"result\":\"总结完成\"}]'\n",
        );
        let outcome = execute_agent(&agent, "hi", "", Duration::from_secs(5), dir.path());
        assert!(outcome.succeeded, "{}", outcome.error);
        assert_eq!(outcome.output, "总结完成");

        let (dir2, agent2) = fake_agent(
            AgentKind::WorkBuddy,
            "#!/bin/sh\nprintf '%s\\n' '{\"type\":\"result\",\"subtype\":\"error_during_execution\",\"is_error\":true,\"errors\":[\"504 upstream timeout\"]}'\n",
        );
        let outcome2 = execute_agent(&agent2, "hi", "", Duration::from_secs(5), dir2.path());
        assert!(!outcome2.succeeded);
        assert!(outcome2.error.contains("504 upstream timeout"));

        let (dir3, agent3) = fake_agent(
            AgentKind::WorkBuddy,
            "#!/bin/sh\nprintf '%s\\n' '{\"type\":\"result\",\"subtype\":\"success\",\"is_error\":false,\"result\":\"   \"}'\n",
        );
        let outcome3 = execute_agent(&agent3, "hi", "", Duration::from_secs(5), dir3.path());
        assert!(!outcome3.succeeded);
    }
    #[cfg(unix)]
    #[test]
    fn result_envelope_failure_is_reported_as_failed() {
        let (dir, agent) = fake_agent(
            AgentKind::Codex,
            "#!/bin/sh\nprintf '%s\\n' '{\"type\":\"thread.started\"}' '{\"type\":\"item.completed\",\"item\":{\"type\":\"agent_message\",\"text\":\"{\\\"success\\\":false,\\\"result\\\":\\\"\\\",\\\"error\\\":\\\"Jira 需要登录，无法核实回复\\\"}\"}}' '{\"type\":\"turn.completed\"}'\n",
        );
        let outcome = execute_agent(&agent, "hi", "", Duration::from_secs(5), dir.path());
        assert!(!outcome.succeeded);
        assert!(outcome.error.contains("需要登录"), "{}", outcome.error);
    }

    #[cfg(unix)]
    #[test]
    fn result_envelope_success_with_inability_text_is_reported_as_failed() {
        let (dir, agent) = fake_agent(
            AgentKind::WorkBuddy,
            "#!/bin/sh\nprintf '%s\\n' '{\"type\":\"result\",\"subtype\":\"success\",\"is_error\":false,\"result\":\"{\\\"success\\\":true,\\\"result\\\":\\\"**无法核实。** Jira 要求登录后才能查看评论\\\",\\\"error\\\":\\\"\\\"}\"}'\n",
        );
        let outcome = execute_agent(&agent, "hi", "", Duration::from_secs(5), dir.path());
        assert!(!outcome.succeeded);
        assert!(outcome.error.contains("无法核实") || outcome.error.contains("要求登录"));
    }

    #[cfg(unix)]
    #[test]
    fn result_envelope_success_returns_result_text() {
        let (dir, agent) = fake_agent(
            AgentKind::WorkBuddy,
            "#!/bin/sh\nprintf '%s\\n' '{\"type\":\"result\",\"subtype\":\"success\",\"is_error\":false,\"result\":\"{\\\"success\\\":true,\\\"result\\\":\\\"已核实：Qu, Hao 于今日回复\\\",\\\"error\\\":\\\"\\\"}\"}'\n",
        );
        let outcome = execute_agent(&agent, "hi", "", Duration::from_secs(5), dir.path());
        assert!(outcome.succeeded, "{}", outcome.error);
        assert_eq!(outcome.output, "已核实：Qu, Hao 于今日回复");
    }

    #[test]
    fn plain_unable_to_verify_output_is_reported_as_failed() {
        let outcome = verify_result_text(
            "**无法核实。** Jira 要求登录后才能查看 [IIM-494089] 的评论，因此无法确认 Qu, Hao 是否已回复。",
        );
        assert!(!outcome.succeeded);
        assert!(outcome.error.contains("无法核实"));
    }

    #[cfg(windows)]
    #[test]
    fn augmented_path_can_resolve_node() {
        let path = augmented_path().expect("augmented PATH");
        println!("PATH len = {}", path.to_string_lossy().len());
        let output = Command::new("where.exe")
            .arg("node.exe")
            .env("PATH", &path)
            .env("PATHEXT", ".COM;.EXE;.BAT;.CMD")
            .output()
            .expect("where.exe");
        println!("where node.exe: {}", decode_output(&output.stdout));
        println!("where stderr: {}", decode_output(&output.stderr));
        assert!(output.status.success());
    }

    #[cfg(windows)]
    #[test]
    fn codex_cmd_can_spawn_with_augmented_env() {
        let path = PathBuf::from(r"C:\Users\quh\AppData\Roaming\npm\codex.cmd");
        if !path.is_file() {
            return;
        }
        let mut command = agent_command(&path);
        command.arg("--version");
        apply_agent_env(&mut command, &ResolvedAgent {
            id: "codex",
            kind: AgentKind::Codex,
            bundled_workbuddy: false,
            path: path.clone(),
        });
        let output = command.output().expect("codex cmd");
        assert!(
            output.status.success(),
            "codex.cmd failed with PATH len {}: {}",
            augmented_path().map(|path| path.len()).unwrap_or(0),
            decode_output(&output.stderr)
        );
    }

    #[cfg(windows)]
    #[test]
    fn windows_home_dir_prefers_userprofile_over_home() {
        if let (Some(profile), Some(home)) =
            (std::env::var_os("USERPROFILE"), std::env::var_os("HOME"))
        {
            if profile != home {
                assert_eq!(home_dir(), Some(PathBuf::from(profile)));
            }
        }
    }

    #[test]
    fn install_plan_uses_official_installers() {
        let codex = install_plan("codex").unwrap();
        let command = codex.args.join(" ");
        #[cfg(windows)]
        assert!(command.contains("chatgpt.com/codex/install.ps1"));
        #[cfg(not(windows))]
        assert!(command.contains("chatgpt.com/codex/install.sh"));

        let workbuddy = install_plan("workbuddy").unwrap();
        let command = workbuddy.args.join(" ");
        #[cfg(windows)]
        assert!(command.contains("www.codebuddy.cn/cli/install.ps1"));
        #[cfg(not(windows))]
        assert!(command.contains("www.codebuddy.cn/cli/install.sh"));

        assert!(install_plan("unknown-agent").is_err());
    }

    #[cfg(windows)]
    #[test]
    fn decodes_gbk_console_errors() {
        let gbk = [
            0x22, 0x6E, 0x6F, 0x64, 0x65, 0x22, 0x20, 0xB2, 0xBB, 0xCA, 0xC7, 0xC4, 0xDA, 0xB2,
            0xBF, 0xBB, 0xF2, 0xCD, 0xE2, 0xB2, 0xBF, 0xC3, 0xFC, 0xC1, 0xEE,
        ];
        assert_eq!(decode_output(&gbk), "\"node\" 不是内部或外部命令");
        assert_eq!(decode_output("中文 UTF-8".as_bytes()), "中文 UTF-8");
    }
}
