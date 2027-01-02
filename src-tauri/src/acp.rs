//! ACP (Agent Client Protocol) agent catalog and client.
//!
//! The catalog mirrors the official ACP agent directory
//! (<https://agentclientprotocol.com/get-started/agents>). All agent
//! communication goes through the official `agent-client-protocol` Rust SDK
//! over stdio JSON-RPC instead of agent-specific CLI flags.

use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::io::{Cursor, Read};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use agent_client_protocol::schema::ProtocolVersion;
use agent_client_protocol::v1::schema::{
    CancelNotification, ClientCapabilities, ClientSessionCapabilities, ContentBlock,
    InitializeRequest, NewSessionRequest, PermissionOptionKind, PromptRequest,
    RequestPermissionOutcome, RequestPermissionRequest, RequestPermissionResponse,
    SelectedPermissionOutcome, SessionConfigKind, SessionConfigOption,
    SessionConfigOptionCategory, SessionConfigOptionsCapabilities, SessionConfigSelectOptions,
    SessionNotification, SessionUpdate, SetSessionConfigOptionRequest, TextContent,
};
use agent_client_protocol::v1::ConnectionTo;
use agent_client_protocol::{AcpAgent, AcpAgentConfig, Client, ErrorCode};
use super_todo_core::{t, t_args};

use crate::storage::{AgentInfo, ModelOption};

/// One entry from the official ACP agent directory.
#[derive(Debug, Clone, Copy)]
pub struct AcpSpec {
    pub id: &'static str,
    pub name: &'static str,
    /// Executable to detect and spawn. `None` when the agent only provides a
    /// setup guide (no documented standalone ACP command).
    pub exec: Option<&'static str>,
    /// Arguments that start the ACP server.
    pub args: &'static [&'static str],
    /// Optional copyable install command.
    pub install: Option<&'static str>,
    /// Short setup guidance shown when this agent is selected.
    pub setup_zh: &'static str,
    pub setup_en: &'static str,
    /// Official setup / ACP documentation URL.
    pub docs: &'static str,
    /// True when a separate ACP adapter package is required.
    pub adapter: bool,
}

const fn entry(
    id: &'static str,
    name: &'static str,
    exec: Option<&'static str>,
    args: &'static [&'static str],
    install: Option<&'static str>,
    setup_zh: &'static str,
    setup_en: &'static str,
    docs: &'static str,
    adapter: bool,
) -> AcpSpec {
    AcpSpec {
        id,
        name,
        exec,
        args,
        install,
        setup_zh,
        setup_en,
        docs,
        adapter,
    }
}

/// Official ACP agent directory, in alphabetical order.
/// <https://agentclientprotocol.com/get-started/agents>
pub const CATALOG: &[AcpSpec] = &[
    entry("a13n", "a13n Harness UI", Some("a13n-harness-ui"), &["acp"], None,
        "安装 a13n-harness-ui 后以 `a13n-harness-ui acp` 启动 ACP 服务。",
        "Install a13n-harness-ui and launch ACP with `a13n-harness-ui acp`.",
        "https://a13n.dev/docs/a13n-harness-ui/agent-client-protocol/", false),
    entry("acp-llm-adapter", "acp-llm-adapter", Some("acp-llm-adapter"), &[], None,
        "用于 DeepSeek、GLM、Groq 等模型的 ACP 适配器；按仓库说明配置模型与密钥。",
        "ACP adapter for DeepSeek, GLM and Groq models; configure model and API key per repository instructions.",
        "https://github.com/euri10/acp-llm-adapter", true),
    entry("agentpark", "AgentPark", None, &[], None,
        "在 AgentPark 项目目录运行 `python -m src.cli acp` 启动 ACP 服务。",
        "Run `python -m src.cli acp` from the AgentPark project directory.",
        "https://github.com/GShenLin/AgentPark/blob/main/docs/agentpark-acp.en.md", false),
    entry("agentpool", "AgentPool", None, &[], None,
        "按官方 ACP 集成指南配置 AgentPool 后再连接。",
        "Configure AgentPool following the official ACP integration guide.",
        "https://phil65.github.io/agentpool/advanced/acp-integration/", false),
    entry("ante", "Ante", Some("ante"), &["acp"], None,
        "安装 Ante 后运行 `ante acp`。",
        "Install Ante and run `ante acp`.",
        "https://github.com/AntigmaLabs/ante/tree/main/ante-acp", false),
    entry("augment", "Augment Code", Some("auggie"), &["--acp"], None,
        "安装 Auggie CLI 后运行 `auggie --acp`，并先完成登录。",
        "Install the Auggie CLI, sign in, and run `auggie --acp`.",
        "https://docs.augmentcode.com/cli/acp", false),
    entry("autodev", "AutoDev", None, &[], None,
        "按项目仓库说明启用 ACP 支持。",
        "Enable ACP support following the project repository instructions.",
        "https://github.com/phodal/auto-dev", false),
    entry("blackbox", "Blackbox AI", None, &[], None,
        "按 Blackbox CLI 文档启用 ACP。",
        "Enable ACP following the Blackbox CLI guide.",
        "https://docs.blackbox.ai/features/blackbox-cli/introduction", false),
    entry("bub", "Bub", Some("bub-acp-server"), &[], None,
        "安装 `bub-acp-server` 适配器后按说明启动。",
        "Install the `bub-acp-server` adapter and start it per its docs.",
        "https://github.com/bubbuild/bub-contrib/tree/main/packages/bub-acp-server", true),
    entry("claude", "Claude Agent SDK", Some("claude-agent-acp"), &[], Some("npm i -g @agentclientprotocol/claude-agent-acp"),
        "安装官方 `claude-agent-acp` 适配器并配置 Claude 凭据后启动。",
        "Install the official `claude-agent-acp` adapter and configure Claude credentials.",
        "https://github.com/zed-industries/claude-agent-acp", true),
    entry("claw", "Claw Orchestrator", None, &[], None,
        "按官方 ACP 指南配置 Claw Orchestrator。",
        "Configure Claw Orchestrator following its ACP guide.",
        "https://github.com/Enderfga/claw-orchestrator/blob/main/skills/references/acp.md", false),
    entry("cline", "Cline", None, &[], None,
        "按 Cline CLI 文档启用 ACP 接入。",
        "Enable ACP following the Cline CLI setup guide.",
        "https://cline.bot/cli", false),
    entry("code-assistant", "Code Assistant", None, &[], None,
        "按项目配置指南启用 ACP。",
        "Enable ACP following the project configuration guide.",
        "https://github.com/stippi/code-assistant?tab=readme-ov-file#configuration", false),
    entry("codex", "Codex CLI", Some("codex-acp"), &[], Some("npm i -g @agentclientprotocol/codex-acp"),
        "Codex 需要官方 ACP 适配器：先运行 `npm i -g @agentclientprotocol/codex-acp`，再执行 `codex login` 登录。",
        "Codex requires the official ACP adapter: run `npm i -g @agentclientprotocol/codex-acp`, then `codex login`.",
        "https://github.com/agentclientprotocol/codex-acp", true),
    entry("command-code", "Command Code", Some("cmd"), &["acp"], None,
        "安装 Command Code 后运行 `cmd acp`。",
        "Install Command Code and run `cmd acp`.",
        "https://commandcode.ai/docs/acp", false),
    entry("construct", "Construct", None, &[], None,
        "按 Construct 的 ACP Server 文档启动。",
        "Start Construct following its ACP server setup docs.",
        "https://github.com/construct-worlds/construct#acp-agent-client-protocol-server", false),
    entry("crow-cli", "crow-cli", None, &[], None,
        "按 crow-cli 官网说明接入 ACP。",
        "Follow the crow-cli website for ACP setup.",
        "https://crow-ai.dev", false),
    entry("crumb", "Crumb", None, &[], None,
        "按 Crumb 的编辑器 ACP 配置说明接入。",
        "Follow Crumb's editor ACP setup guide.",
        "https://github.com/elixpo/crumb.elixpo#in-your-editor-agent-client-protocol", false),
    entry("cuga", "CUGA", Some("cuga-acp"), &[], None,
        "按 CUGA 的 ACP stdio 示例启动 `cuga-acp`。",
        "Start `cuga-acp` following the CUGA ACP stdio example.",
        "https://github.com/cuga-project/cuga-agent/tree/main/docs/examples/acp_stdio", true),
    entry("cursor", "Cursor", None, &[], None,
        "按 Cursor CLI 的 ACP 集成指南配置。",
        "Follow Cursor's CLI ACP integration guide.",
        "https://cursor.com/docs/cli/acp", false),
    entry("docker-cagent", "Docker Agent (cagent)", None, &[], None,
        "使用 `cagent` 以 ACP 方式提供 Agent 配置。",
        "Serve an agent configuration over ACP using Docker cagent.",
        "https://docs.docker.com/ai/docker-agent/features/acp/", false),
    entry("empryo", "Empryo", Some("empryo"), &["acp"], None,
        "安装 Empryo 后运行 `empryo acp`。",
        "Install Empryo and run `empryo acp`.",
        "https://empryo.com/docs/surfaces/acp", false),
    entry("factory-droid", "Factory Droid", Some("droid"), &[], None,
        "安装 Droid CLI 并按官方说明启用 ACP。",
        "Install the Droid CLI and enable ACP per its docs.",
        "https://factory.ai/product/cli", false),
    entry("fast-agent", "fast-agent", None, &[], None,
        "按 fast-agent 的 ACP 文档配置。",
        "Configure fast-agent following its ACP guide.",
        "https://fast-agent.ai/acp", false),
    entry("fount", "fount", None, &[], None,
        "按 fount 仓库说明启用 ACP。",
        "Follow the fount repository for ACP setup.",
        "https://github.com/steve02081504/fount", false),
    entry("gemini", "Gemini CLI", Some("gemini"), &["--acp"], Some("npm i -g @google/gemini-cli"),
        "安装 Gemini CLI 并完成登录（如 `gemini auth login`），然后以 `gemini --acp` 启动。",
        "Install Gemini CLI, authenticate (e.g. `gemini auth login`), then launch `gemini --acp`.",
        "https://geminicli.com/docs/cli/acp-mode/", false),
    entry("github-copilot", "GitHub Copilot CLI", Some("copilot"), &["--acp", "--stdio"], Some("npm i -g @github/copilot"),
        "安装 GitHub Copilot CLI 并登录，然后运行 `copilot --acp --stdio`（public preview）。",
        "Install and sign in to GitHub Copilot CLI, then run `copilot --acp --stdio` (public preview).",
        "https://docs.github.com/en/copilot/reference/copilot-cli-reference/acp-server", false),
    entry("goose", "Goose", None, &[], None,
        "按 Goose 的 ACP Client 指南配置。",
        "Configure Goose following its ACP client guide.",
        "https://block.github.io/goose/docs/guides/acp-clients", false),
    entry("grok", "Grok Build", Some("grok"), &["agent", "stdio"], None,
        "安装 Grok CLI 后运行 `grok agent stdio`。",
        "Install the Grok CLI and run `grok agent stdio`.",
        "https://docs.grok.com/build/cli/headless-scripting#acp", false),
    entry("hermes", "Hermes Agent", Some("hermes"), &["acp"], None,
        "安装 Hermes Agent 后运行 `hermes acp`。",
        "Install Hermes Agent and run `hermes acp`.",
        "https://hermes-agent.nousresearch.com/docs/user-guide/features/acp", false),
    entry("imagera", "Imagera Code", Some("imagera-code"), &["acp"], None,
        "安装 Imagera Code 后运行 `imagera-code acp`。",
        "Install Imagera Code and run `imagera-code acp`.",
        "https://imagera.ai/code", false),
    entry("inferpal", "Inferpal", Some("Inferpal.Host"), &["--acp"], None,
        "运行 `Inferpal.Host --acp`。",
        "Run `Inferpal.Host --acp`.",
        "https://github.com/EstaxNet/Inferpal/blob/master/docs/acp.md", false),
    entry("junie", "Junie by JetBrains", Some("junie"), &["--acp", "true"], None,
        "安装 Junie CLI 后运行 `junie --acp true`。",
        "Install the Junie CLI and run `junie --acp true`.",
        "https://junie.jetbrains.com/docs/junie-cli-acp.html", false),
    entry("kaagum", "Kaagum", None, &[], None,
        "按 Kaagum 项目指南启用 ACP。",
        "Follow the Kaagum project guide for ACP.",
        "https://git.systemreboot.net/kaagum/about/", false),
    entry("kimi", "Kimi CLI", Some("kimi"), &["acp"], None,
        "安装 Kimi CLI 并登录，然后运行 `kimi acp`。",
        "Install and sign in to Kimi CLI, then run `kimi acp`.",
        "https://moonshotai.github.io/kimi-code/en/reference/kimi-acp.html", false),
    entry("kiro", "Kiro CLI", Some("kiro-cli"), &["acp"], None,
        "安装 Kiro CLI 后运行 `kiro-cli acp`。",
        "Install Kiro CLI and run `kiro-cli acp`.",
        "https://kiro.dev/docs/cli/acp/", false),
    entry("localharness", "localharness", None, &[], None,
        "按 localharness Quickstart 启动 ACP。",
        "Follow the localharness Quickstart to start ACP.",
        "https://github.com/compusophy/localharness#quickstart", false),
    entry("mercury", "Mercury CLI", Some("mercury"), &["acp"], None,
        "安装 Mercury CLI 后运行 `mercury acp`。",
        "Install Mercury CLI and run `mercury acp`.",
        "https://github.com/Whq02/MercuryCLI/blob/main/docs/AUTOMATION.md", false),
    entry("minion-code", "Minion Code", Some("mcode"), &["acp"], None,
        "安装 Minion Code 后运行 `mcode acp`。",
        "Install Minion Code and run `mcode acp`.",
        "https://github.com/femto/minion-code", false),
    entry("mistral-vibe", "Mistral Vibe", Some("vibe-acp"), &[], None,
        "安装 Mistral Vibe 的 `vibe-acp` 适配器并登录。",
        "Install the `vibe-acp` adapter from Mistral Vibe and sign in.",
        "https://docs.mistral.ai/vibe/code/use-vibe-in-other-ides", true),
    entry("muse-spark", "Muse Spark Code", None, &[], None,
        "按社区 ACP 指南配置 Muse Spark Code。",
        "Configure Muse Spark Code following the community ACP guide.",
        "https://github.com/RandyNorthrup/muse-spark-code/blob/main/docs/acp.md", false),
    entry("nodecode", "Nodecode", Some("nodecode"), &["acp"], None,
        "安装 Nodecode 后运行 `nodecode acp`。",
        "Install Nodecode and run `nodecode acp`.",
        "https://nodecode.ai/docs/acp", false),
    entry("octomind", "Octomind", Some("octomind"), &["acp"], None,
        "安装 Octomind 后运行 `octomind acp`。",
        "Install Octomind and run `octomind acp`.",
        "https://github.com/muvon/octomind/blob/master/doc/integration/02-acp-protocol.md", false),
    entry("openclaw", "OpenClaw", Some("openclaw"), &["acp"], None,
        "通过 `openclaw acp` 网关桥接启用 ACP。",
        "Use the `openclaw acp` gateway bridge.",
        "https://docs.openclaw.ai/cli/acp", false),
    entry("opencode", "OpenCode", Some("opencode"), &["acp"], None,
        "安装 OpenCode 后先运行 `opencode auth login` 完成认证，再以 `opencode acp` 启动。",
        "Install OpenCode, run `opencode auth login`, then launch `opencode acp`.",
        "https://opencode.ai/docs/cli/acp/", false),
    entry("openhands", "OpenHands", Some("openhands"), &["acp"], None,
        "安装 OpenHands 后运行 `openhands acp`。",
        "Install OpenHands and run `openhands acp`.",
        "https://docs.openhands.dev/openhands/usage/run-openhands/acp", false),
    entry("pi", "Pi", Some("pi-acp"), &[], None,
        "安装 `pi-acp` 适配器后按说明启动。",
        "Install the `pi-acp` adapter and start it per its docs.",
        "https://github.com/svkozak/pi-acp", true),
    entry("pi-n", "Piⁿ", Some("pi-n-acp"), &[], None,
        "在 Piⁿ 中启用 ACP 访问后运行 `pi-n-acp`。",
        "Enable ACP access in Piⁿ and run `pi-n-acp`.",
        "https://github.com/zhexusun10/Pi-n/blob/main/docs/t3-code.md", true),
    entry("plurnk", "Plurnk", Some("plurnk"), &["acp"], None,
        "安装 Plurnk 后运行 `plurnk acp`。",
        "Install Plurnk and run `plurnk acp`.",
        "https://github.com/plurnk/plurnk-service/blob/main/plurnk-acp/README.md", false),
    entry("poolside", "Poolside", Some("pool"), &["acp"], None,
        "安装 Poolside CLI 后运行 `pool acp`。",
        "Install the Poolside CLI and run `pool acp`.",
        "https://github.com/poolsideai/pool", false),
    entry("qoder", "Qoder CLI", Some("qoder"), &["--acp"], None,
        "安装 Qoder CLI 后运行 `qoder --acp`。",
        "Install Qoder CLI and run `qoder --acp`.",
        "https://docs.qoder.com/cli/acp", false),
    entry("qwen", "Qwen Code", None, &[], None,
        "按 Qwen Code 的编辑器 ACP 集成文档配置。",
        "Follow Qwen Code's editor ACP integration docs.",
        "https://qwenlm.github.io/qwen-code-docs/en/users/integration-zed/", false),
    entry("raven", "Raven", Some("raven"), &["acp"], None,
        "安装 Raven 后运行 `raven acp`。",
        "Install Raven and run `raven acp`.",
        "https://evermind-ai.github.io/Raven/agent-protocols/", false),
    entry("raxol", "Raxol", Some("raxol"), &["acp"], None,
        "安装 Raxol 后运行 `raxol acp`。",
        "Install Raxol and run `raxol acp`.",
        "https://github.com/DROOdotFOO/raxol/blob/main/docs/features/CODING_AGENT.md", false),
    entry("sigit", "siGit Code", Some("sigit"), &["--acp"], None,
        "以 `sigit --acp` 启动 siGit Code。",
        "Start siGit Code with `sigit --acp`.",
        "https://github.com/getsigit/sigit", false),
    entry("stakpak", "Stakpak", None, &[], None,
        "按 Stakpak 的 ACP 文档配置。",
        "Configure Stakpak following its ACP guide.",
        "https://github.com/stakpak/agent?tab=readme-ov-file#agent-client-protocol-acp", false),
    entry("stdio-bus", "stdio Bus", None, &[], None,
        "按 stdio Bus 仓库说明接入 ACP。",
        "Follow the stdio Bus repository for ACP setup.",
        "https://github.com/stdiobus/stdiobus", false),
    entry("vt-code", "VT Code", None, &[], None,
        "按 VT Code 的 ACP 集成文档配置。",
        "Follow VT Code's ACP integration docs.",
        "https://github.com/vinhnx/vtcode/blob/main/README.md#zed-ide-integration-agent-client-protocol", false),
    entry("workbuddy", "WorkBuddy Code", Some("codebuddy"), &["--acp"], Some("npm i -g @tencent-ai/codebuddy-code"),
        "安装 WorkBuddy / CodeBuddy Code CLI（`npm i -g @tencent-ai/codebuddy-code`），运行 `codebuddy` 完成登录（或配置 `CODEBUDDY_API_KEY`），然后通过 `codebuddy --acp` 启动 ACP 服务。",
        "Install the WorkBuddy / CodeBuddy Code CLI (`npm i -g @tencent-ai/codebuddy-code`), sign in with `codebuddy` (or set `CODEBUDDY_API_KEY`), then start ACP with `codebuddy --acp`.",
        "https://www.codebuddy.cn/docs/cli/acp", false),
    entry("wrongstack", "WrongStack", Some("wstack"), &["acp"], None,
        "安装 WrongStack 后运行 `wstack acp`。",
        "Install WrongStack and run `wstack acp`.",
        "https://github.com/WrongStack/WrongStack/blob/main/docs/acp-editor-integration.md", false),
    entry("zencode", "ZenCODE", Some("zen"), &["--acp"], None,
        "安装 ZenCODE 后运行 `zen --acp`。",
        "Install ZenCODE and run `zen --acp`.",
        "https://github.com/gerardogrisolini/ZenCODE/blob/main/Docs/xcode.md", false),
    entry("zycode", "zycode", Some("pi-agent-cli-lc"), &[], None,
        "运行 `pi-agent-cli-lc` 启动 zycode 的 ACP Agent。",
        "Run `pi-agent-cli-lc` to start the zycode ACP agent.",
        "https://zycode.dev", false),
];

pub fn spec(id: &str) -> Option<&'static AcpSpec> {
    let id = id.trim().to_ascii_lowercase();
    // Accept the names used by the ACP Registry and earlier WorkBuddy
    // configurations so saved settings keep resolving after the rename.
    let canonical = match id.as_str() {
        "codebuddy" | "codebuddy-code" => "workbuddy",
        _ => id.as_str(),
    };
    CATALOG.iter().find(|item| item.id == canonical)
}

/// Full ACP launch command shown in the UI (e.g. `opencode acp`).
pub fn launch_command(spec: &AcpSpec) -> String {
    match spec.exec {
        Some(exec) if spec.args.is_empty() => exec.to_string(),
        Some(exec) => format!("{exec} {}", spec.args.join(" ")),
        None => String::new(),
    }
}

/// Cached paths discovered through login-shell PATH by [`detect`].
static DETECTED_PATHS: OnceLock<Mutex<HashMap<String, PathBuf>>> = OnceLock::new();

/// Returns the resolved executable path for an ACP spec, including paths
/// discovered through the login shell by [`detect`].
pub fn executable_path(spec: &AcpSpec) -> Option<PathBuf> {
    if let Some(path) = find_in_path(spec.exec?) {
        return Some(path);
    }
    DETECTED_PATHS
        .get()
        .and_then(|cache| cache.lock().ok())
        .and_then(|cache| cache.get(spec.id).cloned())
        .filter(|path| path.is_file())
}

/// On Windows, bare `cmd` resolves to the system `cmd.exe` shell, which is not
/// the Command Code CLI. Skip that shell binary so it is never misdetected.
fn is_system_cmd_shell(exec: &str, candidate: &Path) -> bool {
    cfg!(windows)
        && exec.eq_ignore_ascii_case("cmd")
        && candidate
            .file_name()
            .and_then(|name| name.to_str())
            .is_some_and(|file| file.eq_ignore_ascii_case("cmd.exe"))
}

/// Well-known global package-manager bin directories that may not be present
/// in the app process PATH (for example when npm's global prefix was never
/// added to the Windows user PATH).
fn extra_search_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    if let Some(prefix) = npm_global_prefix() {
        dirs.push(npm_global_bin_dir(&prefix));
    }
    if let Some(node_bin) = portable_node_bin_dir() {
        if node_bin.is_dir() {
            dirs.push(node_bin.clone());
        }
        if let Some(legacy) = legacy_portable_node_dir().map(node_bin_dir) {
            if legacy.is_dir() && legacy != node_bin {
                dirs.push(legacy);
            }
        }
    }
    if cfg!(windows) {
        if let Some(appdata) = std::env::var_os("APPDATA") {
            dirs.push(PathBuf::from(appdata).join("npm"));
        }
        if let Some(program_files) = std::env::var_os("ProgramFiles") {
            dirs.push(PathBuf::from(program_files).join("nodejs"));
        }
        if let Some(program_files) = std::env::var_os("ProgramFiles(x86)") {
            dirs.push(PathBuf::from(program_files).join("nodejs"));
        }
        if let Some(local) = std::env::var_os("LOCALAPPDATA") {
            let local = PathBuf::from(local);
            dirs.push(local.join("Programs").join("nodejs"));
            dirs.push(local.join("super-todo").join("node"));
            dirs.push(local.join("pnpm"));
            dirs.push(local.join("Yarn").join("bin"));
            dirs.push(local.join("Programs").join("bun").join("bin"));
            dirs.push(local.join("Volta").join("bin"));
        }
        if let Some(profile) = std::env::var_os("USERPROFILE") {
            let profile = PathBuf::from(profile);
            dirs.push(profile.join(".super-todo").join("node"));
            dirs.push(profile.join(".bun").join("bin"));
            dirs.push(profile.join(".cargo").join("bin"));
            dirs.push(profile.join(".local").join("bin"));
        }
        if let Some(symlink) = std::env::var_os("NVM_SYMLINK") {
            dirs.push(PathBuf::from(symlink));
        }
        if let Some(nvm_home) = std::env::var_os("NVM_HOME") {
            let nvm_home = PathBuf::from(nvm_home);
            if let Ok(entries) = std::fs::read_dir(&nvm_home) {
                for entry in entries.flatten() {
                    let dir = entry.path();
                    if dir.is_dir() {
                        dirs.push(dir);
                    }
                }
            }
        }
    } else {
        if let Some(home) = std::env::var_os("HOME") {
            let home = PathBuf::from(home);
            dirs.push(home.join(".local").join("bin"));
            dirs.push(home.join(".local").join("share").join("pnpm"));
            dirs.push(home.join("Library").join("pnpm"));
            dirs.push(home.join(".npm-global").join("bin"));
            dirs.push(home.join(".bun").join("bin"));
            dirs.push(home.join(".cargo").join("bin"));
            dirs.push(home.join(".volta").join("bin"));
            dirs.push(home.join(".yarn").join("bin"));
            push_node_manager_dirs(&mut dirs, &home);
        }
        dirs.push(PathBuf::from("/opt/homebrew/bin"));
        dirs.push(PathBuf::from("/usr/local/bin"));
    }
    dirs
}

/// Add Node version-manager bin directories (nvm, fnm, asdf, mise, nodenv)
/// where globally installed npm CLIs often live without being on the app PATH.
#[cfg_attr(windows, allow(dead_code))]
fn push_node_manager_dirs(dirs: &mut Vec<PathBuf>, home: &Path) {
    let layouts: [(&str, &str); 6] = [
        (".nvm/versions/node", "bin"),
        (".fnm/node-versions", "installation/bin"),
        (".local/share/fnm/node-versions", "installation/bin"),
        (".asdf/installs/nodejs", "bin"),
        (".local/share/mise/installs/node", "bin"),
        (".nodenv/versions", "bin"),
    ];
    for (root, bin_suffix) in layouts {
        let Ok(entries) = std::fs::read_dir(home.join(root)) else {
            continue;
        };
        for entry in entries.flatten() {
            let dir = entry.path().join(bin_suffix);
            if dir.is_dir() {
                dirs.push(dir);
            }
        }
    }
}

fn find_in_path(name: &str) -> Option<PathBuf> {
    let path_var = std::env::var_os("PATH").unwrap_or_default();
    let extra_exts: &[&str] = if cfg!(windows) {
        &["exe", "cmd", "bat", "com"]
    } else {
        &[""]
    };
    let dirs = std::env::split_paths(&path_var).chain(extra_search_dirs());
    for dir in dirs {
        for ext in extra_exts {
            let candidate = if ext.is_empty() {
                dir.join(name)
            } else {
                dir.join(format!("{name}.{ext}"))
            };
            if candidate.is_file()
                && has_runnable_extension(&candidate)
                && !is_system_cmd_shell(name, &candidate)
            {
                return Some(candidate);
            }
        }
    }
    None
}

/// On Windows, skip npm's extensionless POSIX shell shim and only accept
/// binaries or batch scripts that `Command` can launch directly.
fn has_runnable_extension(path: &Path) -> bool {
    if cfg!(windows) {
        path.extension()
            .and_then(|ext| ext.to_str())
            .is_some_and(|ext| {
                matches!(
                    ext.to_ascii_lowercase().as_str(),
                    "exe" | "cmd" | "bat" | "com"
                )
            })
    } else {
        true
    }
}

/// Builds the agent list shown in the settings UI, enriched with setup info.
pub fn detect() -> Vec<AgentInfo> {
    let mut paths: Vec<Option<PathBuf>> = CATALOG
        .iter()
        .map(|item| executable_path(item))
        .collect();
    // Resolve shell-only installs (nvm, fnm, Homebrew, etc.) in one shell call
    // instead of spawning a shell per catalog entry.
    let missing_names: Vec<&str> = CATALOG
        .iter()
        .zip(paths.iter())
        .filter(|(_, path)| path.is_none())
        .filter_map(|(item, _)| item.exec)
        .collect();
    if !missing_names.is_empty() {
        #[cfg(windows)]
        let script = missing_names
            .iter()
            .map(|name| format!("where {name} 2>nul"))
            .collect::<Vec<_>>()
            .join(" & ");
        #[cfg(not(windows))]
        let script = missing_names
            .iter()
            .map(|name| format!("{name}=$(command -v {name} 2>/dev/null || true); [ -n \"${name}\" ] && printf '%s\\n' \"${name}\""))
            .collect::<Vec<_>>()
            .join("; ");
        let mut command;
        #[cfg(windows)]
        {
            command = Command::new("cmd.exe");
            command.args(["/D", "/C", script.as_str()]);
            use std::os::windows::process::CommandExt as _;
            const CREATE_NO_WINDOW: u32 = 0x08000000;
            command.creation_flags(CREATE_NO_WINDOW);
        }
        #[cfg(not(windows))]
        {
            // Prefer the user's login shell so PATH entries configured in
            // ~/.zprofile or ~/.profile are visible, but fall back to a POSIX
            // shell when the configured shell uses a different syntax (fish).
            let shell = std::env::var_os("SHELL")
                .filter(|value| !value.is_empty())
                .map(PathBuf::from)
                .filter(|path| {
                    path.file_name()
                        .and_then(|name| name.to_str())
                        .is_some_and(|name| {
                            !matches!(name, "fish" | "csh" | "tcsh")
                        })
                })
                .unwrap_or_else(|| PathBuf::from("sh"));
            command = Command::new(shell);
            command.args(["-lc", script.as_str()]);
        }
        if let Ok(output) = command.output() {
            let found: Vec<PathBuf> = String::from_utf8_lossy(&output.stdout)
                .lines()
                .map(str::trim)
                .filter(|line| !line.is_empty())
                .map(PathBuf::from)
                .filter(|path| path.is_file() && has_runnable_extension(path))
                .collect();
            for (item, slot) in CATALOG.iter().zip(paths.iter_mut()) {
                if slot.is_none() {
                    if let Some(name) = item.exec {
                        *slot = found
                            .iter()
                            .find(|path| {
                                path.file_stem()
                                    .and_then(|stem| stem.to_str())
                                    .is_some_and(|stem| stem.eq_ignore_ascii_case(name))
                                    && !is_system_cmd_shell(name, path)
                            })
                            .cloned();
                    }
                }
            }
        }
    }
    if let Ok(mut cache) = DETECTED_PATHS.get_or_init(|| Mutex::new(HashMap::new())).lock() {
        cache.clear();
        for (item, path) in CATALOG.iter().zip(paths.iter()) {
            if let Some(path) = path {
                cache.insert(item.id.to_string(), path.clone());
            }
        }
    }
    CATALOG
        .iter()
        .zip(paths)
        .map(|(item, path)| AgentInfo {
            id: item.id.to_string(),
            name: item.name.to_string(),
            available: path.is_some(),
            path: path.map(|path| path.to_string_lossy().to_string()),
            launch_command: launch_command(item),
            cli_command: cli_command_name(item).map(str::to_string),
            install_command: item.install.map(with_npm_prefix),
            uninstall_command: item
                .install
                .and_then(uninstall_command_for)
                .map(|command| with_npm_prefix(&command)),
            setup_zh: item.setup_zh.to_string(),
            setup_en: item.setup_en.to_string(),
            docs_url: item.docs.to_string(),
            adapter: item.adapter,
        })
        .collect()
}

/// Builds the child PATH so npm launchers whose shebang is `#!/usr/bin/env
/// node` can still find `node` when the desktop app was started with a minimal
/// GUI PATH (common on macOS/Linux, and for nvm/fnm installations).
fn agent_path(exec: &Path) -> Option<String> {
    let mut entries = Vec::new();
    if let Some(parent) = exec.parent() {
        entries.push(parent.to_path_buf());
    }
    entries.extend(extra_search_dirs().into_iter().filter(|dir| dir.is_dir()));
    entries.extend(std::env::split_paths(
        &std::env::var_os("PATH").unwrap_or_default(),
    ));
    let mut seen = std::collections::HashSet::new();
    entries.retain(|path| !path.as_os_str().is_empty() && seen.insert(path.clone()));
    std::env::join_paths(entries)
        .ok()
        .map(|joined| joined.to_string_lossy().into_owned())
}

/// Environment overrides required by the app's proxy settings, passed to the
/// ACP child process via `AcpAgentConfig::envs`.
fn agent_env(exec: &Path) -> BTreeMap<String, String> {
    let mut env = proxy_env_vars();
    if let Some(path) = agent_path(exec) {
        env.insert("PATH".to_string(), path);
    }
    env
}

/// Result of one ACP prompt turn.
#[derive(Debug, Clone, Default)]
pub struct AcpOutcome {
    pub output: String,
    pub error: String,
    pub succeeded: bool,
}

fn acp_error(error: agent_client_protocol::Error) -> String {
    t_args("ai.error.acp_failed", &[error.to_string()])
}

fn text_from_chunk(chunk: &agent_client_protocol::v1::schema::ContentChunk) -> Option<String> {
    match &chunk.content {
        ContentBlock::Text(text) => Some(text.text.clone()),
        _ => None,
    }
}

/// Aborts a spawned helper task when dropped, so a timed-out or cancelled
/// session never leaves a task holding a connection clone alive.
struct TaskGuard(Option<tokio::task::JoinHandle<()>>);

impl Drop for TaskGuard {
    fn drop(&mut self) {
        if let Some(handle) = self.0.take() {
            handle.abort();
        }
    }
}

fn client_capabilities() -> ClientCapabilities {
    ClientCapabilities::new().session(
        ClientSessionCapabilities::new()
            .config_options(SessionConfigOptionsCapabilities::new()),
    )
}

fn initialize_request() -> InitializeRequest {
    InitializeRequest::new(ProtocolVersion::V1).client_capabilities(client_capabilities())
}

pub const AI_IDLE_TIMEOUT: Duration = Duration::from_secs(15 * 60);
pub const AI_MAX_RUN_DURATION: Duration = Duration::from_secs(4 * 60 * 60);

/// Timeout policy for one ACP session. `idle_timeout` resets whenever the
/// agent sends any session update (text, tool call, progress, etc.) or asks
/// for permission, so long tasks with continuous progress are never cut off.
/// `max_duration` is the absolute ceiling that guards against hung sessions.
#[derive(Debug, Clone, Copy)]
pub struct RunLimits {
    pub idle_timeout: Duration,
    pub max_duration: Duration,
}

impl Default for RunLimits {
    fn default() -> Self {
        Self {
            idle_timeout: AI_IDLE_TIMEOUT,
            max_duration: AI_MAX_RUN_DURATION,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RunTimeout {
    Idle,
    MaxDuration,
}

type ActivityDeadline = Arc<Mutex<tokio::time::Instant>>;

fn touch_activity(deadline: &ActivityDeadline, idle_timeout: Duration) {
    if let Ok(mut slot) = deadline.lock() {
        *slot = tokio::time::Instant::now() + idle_timeout;
    }
}

async fn session_watchdog(
    idle_deadline: ActivityDeadline,
    max_duration: Duration,
) -> RunTimeout {
    let hard_deadline = tokio::time::Instant::now() + max_duration;
    loop {
        let now = tokio::time::Instant::now();
        if now >= hard_deadline {
            return RunTimeout::MaxDuration;
        }
        let idle = *idle_deadline.lock().unwrap_or_else(|error| error.into_inner());
        if now >= idle {
            return RunTimeout::Idle;
        }
        tokio::time::sleep(idle.min(hard_deadline) - now).await;
    }
}

/// Runs an ACP session against `spec_id`: initialize -> session/new ->
/// optional model config -> prompt, collecting streamed agent text.
async fn run_session(
    spec: &AcpSpec,
    model: &str,
    prompt: &str,
    cwd: &Path,
    limits: RunLimits,
    cancel: Option<Arc<AtomicBool>>,
) -> Result<AcpOutcome, String> {
    let exec = executable_path(spec)
        .ok_or_else(|| t_args("ai.error.acp_not_installed", &[launch_command(spec)]))?;
    let env = agent_env(&exec);
    let config = AcpAgentConfig::new(exec)
        .args(spec.args.iter().copied())
        .envs(env);
    let agent = AcpAgent::new(config);
    let output = Arc::new(Mutex::new(String::new()));
    let output_for_notification = Arc::clone(&output);
    let cancel_for_permission = cancel.clone();
    let cancel_for_session = cancel.clone();
    let idle_deadline: ActivityDeadline =
        Arc::new(Mutex::new(tokio::time::Instant::now() + limits.idle_timeout));
    let idle_for_notification = Arc::clone(&idle_deadline);
    let idle_for_permission = Arc::clone(&idle_deadline);
    let idle_for_watchdog = Arc::clone(&idle_deadline);
    let idle_timeout = limits.idle_timeout;

    let session = Client
        .v1()
        .on_receive_notification(
            async move |notification: SessionNotification, _cx| {
                touch_activity(&idle_for_notification, idle_timeout);
                if let SessionUpdate::AgentMessageChunk(chunk) = &notification.update {
                    if let Some(text) = text_from_chunk(chunk) {
                        if let Ok(mut buffer) = output_for_notification.lock() {
                            buffer.push_str(&text);
                        }
                    }
                }
                Ok(())
            },
            agent_client_protocol::on_receive_notification!(),
        )
        .on_receive_request(
            async move |request: RequestPermissionRequest, responder, _connection| {
                touch_activity(&idle_for_permission, idle_timeout);
                let cancelled = cancel_for_permission
                    .as_ref()
                    .is_some_and(|flag| flag.load(Ordering::SeqCst));
                let allow = if cancelled {
                    None
                } else {
                    [PermissionOptionKind::AllowOnce, PermissionOptionKind::AllowAlways]
                        .iter()
                        .find_map(|kind| {
                            request
                                .options
                                .iter()
                                .find(|option| option.kind == *kind)
                                .map(|option| option.option_id.clone())
                        })
                };
                let outcome = match allow {
                    Some(id) => {
                        RequestPermissionOutcome::Selected(SelectedPermissionOutcome::new(id))
                    }
                    None => RequestPermissionOutcome::Cancelled,
                };
                responder.respond(RequestPermissionResponse::new(outcome))
            },
            agent_client_protocol::on_receive_request!(),
            )
            .connect_with(agent, |connection: ConnectionTo<agent_client_protocol::Agent>| async move {
                let _init = connection
                    .send_request(initialize_request())
                    .block_task()
                    .await
                    ?;
                let session = connection
                    .send_request(NewSessionRequest::new(cwd.to_path_buf()))
                    .block_task()
                    .await
                    ?;
                let session_id = session.session_id.clone();

                let model_config_id = session.config_options.as_ref().and_then(|options| {
                    options.iter().find_map(|option| {
                        let is_model = option.category == Some(SessionConfigOptionCategory::Model)
                            || option.id.0.as_ref() == "model";
                        if is_model && matches!(option.kind, SessionConfigKind::Select(_)) {
                            Some(option.id.clone())
                        } else {
                            None
                        }
                    })
                });
                if let (Some(config_id), true) = (model_config_id, !model.trim().is_empty()) {
                    let _ = connection
                        .send_request(SetSessionConfigOptionRequest::new(
                            session_id.clone(),
                            config_id,
                            model.trim(),
                        ))
                        .block_task()
                        .await;
                }

                let _watcher_guard = TaskGuard(cancel_for_session.as_ref().map(|flag| {
                    let conn = connection.clone();
                    let flag = Arc::clone(flag);
                    let sid = session_id.clone();
                    tokio::spawn(async move {
                        while !flag.load(Ordering::SeqCst) {
                            tokio::time::sleep(Duration::from_millis(100)).await;
                        }
                        let _ = conn.send_notification(CancelNotification::new(sid));
                    })
                }));

                let response = connection
                    .send_request(PromptRequest::new(
                        session_id,
                        vec![ContentBlock::Text(TextContent::new(prompt.to_string()))],
                    ))
                    .block_task()
                    .await?;

                Ok(response)
            });

    let watchdog = session_watchdog(idle_for_watchdog, limits.max_duration);
    let result = tokio::select! {
        result = session => result.map_err(acp_error),
        timeout_kind = watchdog => Err(match timeout_kind {
            RunTimeout::Idle | RunTimeout::MaxDuration => t("ai.error.timeout").to_string(),
        }),
    };

    let text = output.lock().map(|buffer| buffer.clone()).unwrap_or_default();
    match result {
        Ok(response) => {
            if cancel.as_ref().is_some_and(|flag| flag.load(Ordering::SeqCst))
                || response.stop_reason == agent_client_protocol::v1::schema::StopReason::Cancelled
            {
                return Ok(AcpOutcome {
                    output: text,
                    error: String::new(),
                    succeeded: false,
                });
            }
            Ok(AcpOutcome {
                output: text,
                error: String::new(),
                succeeded: true,
            })
        }
        Err(error) => Ok(AcpOutcome {
            output: text,
            error,
            succeeded: false,
        }),
    }
}

/// Parses an agent-reported credit multiplier (for example `x0.29 credits`,
/// `×0.5`, or `Fast · x0.21`) into a compact badge plus the description with
/// the multiplier wording removed. Ordinary descriptions return `None`.
fn parse_credit_multiplier(raw: &str) -> Option<(String, String)> {
    let trimmed = raw.trim();
    let mut search_from = 0;
    while let Some(rel) = trimmed[search_from..].find(['x', 'X', '×']) {
        let start = search_from + rel;
        let prev_ok = trimmed[..start]
            .chars()
            .next_back()
            .is_none_or(|ch| !ch.is_alphanumeric());
        if !prev_ok {
            search_from = start + 1;
            continue;
        }
        let marker_len = trimmed[start..]
            .chars()
            .next()
            .map(char::len_utf8)
            .unwrap_or(1);
        let mut idx = start + marker_len;
        idx += trimmed[idx..].len() - trimmed[idx..].trim_start().len();
        let number_len = trimmed[idx..]
            .char_indices()
            .take_while(|(_, ch)| ch.is_ascii_digit() || *ch == '.')
            .map(|(offset, ch)| offset + ch.len_utf8())
            .last()
            .unwrap_or(0);
        let number = trimmed[idx..idx + number_len].trim_end_matches('.');
        if number.is_empty() || !number.chars().any(|ch| ch.is_ascii_digit()) {
            search_from = start + 1;
            continue;
        }
        let mut end = idx + number_len;
        let after = trimmed[end..].trim_start();
        let after_ws = trimmed[end..].len() - after.len();
        for unit in ["credits", "credit", "倍率", "倍"] {
            if let Some(tail) = after.strip_prefix(unit) {
                let unit_end = end + after_ws + unit.len();
                let boundary_ok = unit.is_ascii()
                    && tail
                        .chars()
                        .next()
                        .is_none_or(|ch| !ch.is_alphanumeric())
                    || !unit.is_ascii();
                if boundary_ok {
                    end = unit_end;
                    break;
                }
            }
        }
        let is_separator =
            |ch: char| ch.is_whitespace() || matches!(ch, '·' | '|' | '•' | ',' | '，' | ';' | '；' | '-' | '(' | '[' | ')' | ']');
        let before = trimmed[..start].trim_end_matches(is_separator);
        let after = trimmed[end..].trim_start_matches(is_separator);
        let cleaned = if before.is_empty() {
            after.to_string()
        } else if after.is_empty() {
            before.to_string()
        } else {
            format!("{before} {after}")
        };
        return Some((format!("×{number}"), cleaned.trim().to_string()));
    }
    // Suffix form, as used by GitHub Copilot's `copilotUsage`: `1x`, `0.33x`.
    for (marker_start, marker) in trimmed.char_indices() {
        if !matches!(marker, 'x' | 'X' | '×') {
            continue;
        }
        let Some(prev) = trimmed[..marker_start].chars().next_back() else {
            continue;
        };
        if !prev.is_ascii_digit() {
            continue;
        }
        let bytes = trimmed.as_bytes();
        let mut number_start = marker_start;
        while number_start > 0 && matches!(bytes[number_start - 1], b'0'..=b'9' | b'.') {
            number_start -= 1;
        }
        let number = trimmed[number_start..marker_start].trim_matches('.');
        if number.is_empty() || !number.chars().any(|ch| ch.is_ascii_digit()) {
            continue;
        }
        let before_ok = trimmed[..number_start]
            .chars()
            .next_back()
            .is_none_or(|ch| !ch.is_alphanumeric());
        if !before_ok {
            continue;
        }
        let marker_end = marker_start + marker.len_utf8();
        let end = consume_credit_unit(trimmed, marker_end);
        let after = trimmed[end..].trim_start();
        let suffix_ok = end > marker_end
            || after.is_empty()
            || after
                .chars()
                .next()
                .is_some_and(|ch| is_multiplier_separator(ch) && !ch.is_whitespace());
        if !suffix_ok {
            continue;
        }
        let before = trimmed[..number_start].trim_end_matches(is_multiplier_separator);
        let after = trimmed[end..].trim_start_matches(is_multiplier_separator);
        let cleaned = if before.is_empty() {
            after.to_string()
        } else if after.is_empty() {
            before.to_string()
        } else {
            format!("{before} {after}")
        };
        return Some((format!("×{number}"), cleaned.trim().to_string()));
    }
    None
}

fn is_multiplier_separator(ch: char) -> bool {
    ch.is_whitespace()
        || matches!(
            ch,
            '·' | '|' | '•' | ',' | '，' | ';' | '；' | '-' | '(' | '[' | ')' | ']'
        )
}

fn consume_credit_unit(trimmed: &str, from: usize) -> usize {
    let after = trimmed[from..].trim_start();
    let whitespace = trimmed[from..].len() - after.len();
    for unit in ["credits", "credit", "倍率", "倍"] {
        if let Some(tail) = after.strip_prefix(unit) {
            let boundary_ok = unit.is_ascii()
                && tail
                    .chars()
                    .next()
                    .is_none_or(|ch| !ch.is_alphanumeric())
                || !unit.is_ascii();
            if boundary_ok {
                return from + whitespace + unit.len();
            }
        }
    }
    from
}

fn normalize_multiplier(raw: &str) -> Option<String> {
    parse_credit_multiplier(raw).map(|(badge, _)| badge)
}

fn multiplier_from_meta(meta: &serde_json::Map<String, serde_json::Value>) -> Option<String> {
    const PREFERRED: &[&str] = &["credits", "copilotUsage", "multiplier", "usage", "rate"];
    for key in PREFERRED {
        if let Some(value) = meta.get(*key) {
            let badge = match value {
                serde_json::Value::String(text) => normalize_multiplier(text),
                serde_json::Value::Number(number) => normalize_multiplier(&format!("x{number}")),
                _ => None,
            };
            if badge.is_some() {
                return badge;
            }
        }
    }
    meta.values().find_map(|value| match value {
        serde_json::Value::String(text) => normalize_multiplier(text),
        _ => None,
    })
}

fn model_option_from_entry(
    entry: agent_client_protocol::v1::schema::SessionConfigSelectOption,
) -> ModelOption {
    let name = entry.name;
    let mut description = entry
        .description
        .map(|text| text.trim().to_string())
        .filter(|text| !text.is_empty());
    let mut credits = entry
        .meta
        .as_ref()
        .and_then(multiplier_from_meta);
    if let Some(raw) = description.as_deref() {
        if let Some((badge, cleaned)) = parse_credit_multiplier(raw) {
            credits.get_or_insert(badge);
            description = if cleaned.is_empty() {
                None
            } else {
                Some(cleaned)
            };
        }
    }
    let description = description.filter(|text| !text.eq_ignore_ascii_case(name.trim()));
    ModelOption {
        id: entry.value.to_string(),
        name,
        description,
        credits,
    }
}

// ------------------------------------------------------------- agent install

const INSTALL_TIMEOUT: Duration = Duration::from_secs(10 * 60);
const NODE_INDEX_URL: &str = "https://nodejs.org/dist/index.json";

static INSTALL_LOCK: Mutex<()> = Mutex::new(());

fn home_dir() -> Option<PathBuf> {
    #[cfg(windows)]
    {
        std::env::var_os("USERPROFILE")
            .or_else(|| std::env::var_os("HOME"))
            .map(PathBuf::from)
    }
    #[cfg(not(windows))]
    {
        std::env::var_os("HOME").map(PathBuf::from)
    }
}

/// Legacy location used by earlier builds. Kept for discovery and for unit
/// tests that run without an active app storage root.
fn legacy_portable_node_dir() -> Option<PathBuf> {
    #[cfg(windows)]
    {
        let legacy = home_dir().map(|home| home.join(".super-todo").join("node"));
        if legacy.as_deref().is_some_and(has_portable_npm) {
            return legacy;
        }
        if let Some(local) = std::env::var_os("LOCALAPPDATA").filter(|value| !value.is_empty()) {
            return Some(PathBuf::from(local).join("super-todo").join("node"));
        }
        legacy
    }
    #[cfg(not(windows))]
    {
        home_dir().map(|home| home.join(".super-todo").join("node"))
    }
}

/// Private Node.js runtime used when npm is missing on the machine. It lives
/// under the unified storage root (`<root>/node`) so the user can move all
/// app-managed data together.
fn portable_node_dir() -> Option<PathBuf> {
    if let Some(root) = crate::storage::active_runtime_root() {
        return Some(crate::storage::node_dir(&root));
    }
    legacy_portable_node_dir()
}

fn node_bin_dir(dir: PathBuf) -> PathBuf {
    if cfg!(windows) {
        dir
    } else {
        dir.join("bin")
    }
}

fn portable_node_bin_dir() -> Option<PathBuf> {
    portable_node_dir().map(node_bin_dir)
}

/// User-writable npm global prefix used by one-click installs. System npm
/// defaults to `/usr/local/lib/node_modules` on Linux/macOS, which requires
/// root; installing into the app's runtime root avoids that.
fn npm_global_prefix() -> Option<PathBuf> {
    if let Some(root) = crate::storage::active_runtime_root() {
        return Some(root.join("npm-global"));
    }
    legacy_portable_node_dir().map(|dir| dir.with_file_name("npm-global"))
}

fn npm_global_bin_dir(prefix: &Path) -> PathBuf {
    if cfg!(windows) {
        prefix.to_path_buf()
    } else {
        prefix.join("bin")
    }
}

fn has_portable_npm(dir: &Path) -> bool {
    let bin = if cfg!(windows) { dir.to_path_buf() } else { dir.join("bin") };
    if cfg!(windows) {
        bin.join("npm.cmd").is_file() || bin.join("npm.exe").is_file()
    } else {
        bin.join("npm").is_file()
    }
}

#[cfg(not(windows))]
fn login_shell() -> PathBuf {
    std::env::var_os("SHELL")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .filter(|path| {
            path.file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| !matches!(name, "fish" | "csh" | "tcsh"))
        })
        .unwrap_or_else(|| PathBuf::from("sh"))
}

fn login_shell_which(name: &str) -> Option<PathBuf> {
    #[cfg(windows)]
    {
        let mut command = Command::new("cmd.exe");
        command.args(["/D", "/C", &format!("where {name}")]);
        use std::os::windows::process::CommandExt as _;
        const CREATE_NO_WINDOW: u32 = 0x08000000;
        command.creation_flags(CREATE_NO_WINDOW);
        let output = command.output().ok()?;
        return String::from_utf8_lossy(&output.stdout)
            .lines()
            .map(str::trim)
            .filter(|line| !line.is_empty())
            .map(PathBuf::from)
            .find(|path| path.is_file());
    }
    #[cfg(not(windows))]
    {
        let script = format!("command -v {name} 2>/dev/null || true");
        let output = Command::new(login_shell())
            .args(["-lc", script.as_str()])
            .output()
            .ok()?;
        return String::from_utf8_lossy(&output.stdout)
            .lines()
            .map(str::trim)
            .filter(|line| !line.is_empty())
            .map(PathBuf::from)
            .find(|path| path.is_file());
    }
}

fn find_tool(name: &str) -> Option<PathBuf> {
    let names: Vec<String> = if cfg!(windows) {
        vec![format!("{name}.cmd"), format!("{name}.exe"), name.to_string()]
    } else {
        vec![name.to_string()]
    };
    names
        .into_iter()
        .find_map(|candidate| find_in_path(&candidate))
        .or_else(|| login_shell_which(name))
}

fn has_npm() -> bool {
    find_tool("npm").is_some()
}

fn install_node_error(detail: impl AsRef<str>) -> String {
    t_args("mcp.agent.install_node_failed", &[detail.as_ref()])
}

fn node_platform() -> Result<(&'static str, &'static str), String> {
    let arch = match std::env::consts::ARCH {
        "x86_64" => "x64",
        "aarch64" => "arm64",
        "x86" => "x86",
        other => return Err(install_node_error(format!("unsupported architecture: {other}"))),
    };
    let os = if cfg!(windows) {
        "win"
    } else if cfg!(target_os = "macos") {
        "darwin"
    } else if cfg!(target_os = "linux") {
        "linux"
    } else {
        return Err(install_node_error("unsupported operating system"));
    };
    Ok((os, arch))
}

fn install_http_client() -> Result<reqwest::blocking::Client, String> {
    #[allow(deprecated)]
    if rustls::crypto::CryptoProvider::get_default().is_none() {
        let _ = rustls::crypto::ring::default_provider().install_default();
    }
    let mut builder = reqwest::blocking::Client::builder()
        .user_agent(format!("SuperTodo/{}", env!("CARGO_PKG_VERSION")))
        .connect_timeout(Duration::from_secs(15))
        .timeout(INSTALL_TIMEOUT);
    if crate::proxy::enabled() {
        let url = crate::proxy::url()
            .ok_or_else(|| install_node_error(t("proxy.error.invalid_url").to_string()))?;
        let proxy = reqwest::Proxy::all(url)
            .map_err(|error| install_node_error(error.to_string()))?;
        builder = builder.proxy(proxy);
    } else {
        builder = builder.no_proxy();
    }
    builder
        .build()
        .map_err(|error| install_node_error(error.to_string()))
}

fn latest_lts_node_version(client: &reqwest::blocking::Client, platform_token: &str) -> Result<String, String> {
    let index: Vec<serde_json::Value> = client
        .get(NODE_INDEX_URL)
        .send()
        .and_then(|response| response.error_for_status())
        .and_then(|response| response.json())
        .map_err(|error| install_node_error(format!("could not query Node.js releases: {error}")))?;
    let is_lts = |entry: &&serde_json::Value| {
        entry
            .get("lts")
            .is_some_and(|value| !value.is_null() && value != &serde_json::Value::Bool(false))
    };
    let has_platform = |entry: &&serde_json::Value| {
        entry
            .get("files")
            .and_then(serde_json::Value::as_array)
            .is_some_and(|files| files.iter().any(|file| file.as_str() == Some(platform_token)))
    };
    index
        .iter()
        .filter(is_lts)
        .find(|entry| has_platform(entry))
        .or_else(|| index.iter().find(is_lts))
        .or_else(|| index.first())
        .and_then(|entry| entry.get("version").and_then(serde_json::Value::as_str))
        .map(str::to_string)
        .ok_or_else(|| install_node_error("no Node.js release available"))
}

fn strip_first_component(path: &Path) -> Option<PathBuf> {
    let mut components = path.components();
    components.next()?;
    let rest: PathBuf = components.as_path().to_path_buf();
    if rest.as_os_str().is_empty() {
        None
    } else {
        Some(rest)
    }
}

fn extract_tar_gz(bytes: &[u8], dest: &Path) -> Result<(), String> {
    let decoder = flate2::read::GzDecoder::new(bytes);
    let mut archive = tar::Archive::new(decoder);
    let entries = archive
        .entries()
        .map_err(|error| install_node_error(error.to_string()))?;
    for entry in entries {
        let mut entry = entry.map_err(|error| install_node_error(error.to_string()))?;
        let path = entry
            .path()
            .map_err(|error| install_node_error(error.to_string()))?
            .into_owned();
        let Some(relative) = strip_first_component(&path) else {
            continue;
        };
        let target = dest.join(relative);
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent).map_err(|error| install_node_error(error.to_string()))?;
        }
        entry.unpack(&target).map_err(|error| {
            install_node_error(format!("could not extract {}: {error}", target.display()))
        })?;
    }
    Ok(())
}

fn extract_zip(bytes: &[u8], dest: &Path) -> Result<(), String> {
    let mut archive = zip::ZipArchive::new(Cursor::new(bytes))
        .map_err(|error| install_node_error(error.to_string()))?;
    for index in 0..archive.len() {
        let mut file = archive
            .by_index(index)
            .map_err(|error| install_node_error(error.to_string()))?;
        let Some(enclosed) = file.enclosed_name() else {
            continue;
        };
        let Some(relative) = strip_first_component(&enclosed) else {
            continue;
        };
        let target = dest.join(relative);
        if file.is_dir() {
            fs::create_dir_all(&target).map_err(|error| install_node_error(error.to_string()))?;
            continue;
        }
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent).map_err(|error| install_node_error(error.to_string()))?;
        }
        let mut out = fs::File::create(&target).map_err(|error| {
            install_node_error(format!("could not create {}: {error}", target.display()))
        })?;
        std::io::copy(&mut file, &mut out).map_err(|error| {
            install_node_error(format!("could not extract {}: {error}", target.display()))
        })?;
    }
    Ok(())
}

fn clear_readonly_tree(path: &Path) {
    if let Ok(metadata) = fs::symlink_metadata(path) {
        let mut permissions = metadata.permissions();
        if permissions.readonly() {
            permissions.set_readonly(false);
            let _ = fs::set_permissions(path, permissions);
        }
    }
    if path.is_dir() {
        if let Ok(entries) = fs::read_dir(path) {
            for entry in entries.flatten() {
                clear_readonly_tree(&entry.path());
            }
        }
    }
}

fn install_portable_node() -> Result<(), String> {
    let target_dir = portable_node_dir()
        .ok_or_else(|| install_node_error("could not resolve user data directory"))?;
    if has_portable_npm(&target_dir) {
        return Ok(());
    }
    let (os, arch) = node_platform()?;
    let client = install_http_client()?;
    let platform_token = if cfg!(windows) {
        format!("win-{arch}-zip")
    } else if os == "darwin" {
        format!("osx-{arch}-tar")
    } else {
        format!("{os}-{arch}")
    };
    let version = latest_lts_node_version(&client, &platform_token)?;
    let file_name = if cfg!(windows) {
        format!("node-{version}-win-{arch}.zip")
    } else {
        format!("node-{version}-{os}-{arch}.tar.gz")
    };
    let url = format!("https://nodejs.org/dist/{version}/{file_name}");
    let bytes = client
        .get(&url)
        .send()
        .and_then(|response| response.error_for_status())
        .and_then(|response| response.bytes())
        .map_err(|error| install_node_error(format!("could not download {url}: {error}")))?;

    if target_dir.exists() {
        clear_readonly_tree(&target_dir);
        fs::remove_dir_all(&target_dir).map_err(|error| {
            install_node_error(format!(
                "could not remove existing Node.js runtime at {}: {error}",
                target_dir.display()
            ))
        })?;
    }
    fs::create_dir_all(&target_dir).map_err(|error| {
        install_node_error(format!(
            "could not create {}: {error}",
            target_dir.display()
        ))
    })?;
    let extract_result = if cfg!(windows) {
        extract_zip(&bytes, &target_dir)
    } else {
        extract_tar_gz(&bytes, &target_dir)
    };
    if let Err(error) = extract_result {
        clear_readonly_tree(&target_dir);
        let _ = fs::remove_dir_all(&target_dir);
        return Err(error);
    }
    if !has_portable_npm(&target_dir) {
        clear_readonly_tree(&target_dir);
        let _ = fs::remove_dir_all(&target_dir);
        return Err(install_node_error("npm was not found after extracting Node.js"));
    }
    Ok(())
}

fn ensure_npm() -> Result<(), String> {
    if has_npm() {
        return Ok(());
    }
    // reqwest's blocking client creates its own runtime, so keep it off any
    // async runtime thread owned by Tauri.
    std::thread::spawn(install_portable_node)
        .join()
        .map_err(|_| install_node_error("Node.js installer thread panicked"))?
}

fn install_command_needs_npm(command: &str) -> bool {
    command
        .split_whitespace()
        .any(|token| matches!(token.trim_matches(['"', '\'', '(', ')']), "npm" | "npm.cmd" | "npm.exe"))
}

fn proxy_env_vars() -> BTreeMap<String, String> {
    let mut env = BTreeMap::new();
    let proxy_vars = [
        "HTTP_PROXY",
        "HTTPS_PROXY",
        "ALL_PROXY",
        "http_proxy",
        "https_proxy",
        "all_proxy",
    ];
    let no_proxy_vars = ["NO_PROXY", "no_proxy"];
    if crate::proxy::enabled() {
        if let Some(url) = crate::proxy::url() {
            for name in proxy_vars {
                env.insert(name.to_string(), url.clone());
            }
            for name in no_proxy_vars {
                env.insert(name.to_string(), "localhost,127.0.0.1,::1".to_string());
            }
        }
    } else {
        for name in proxy_vars.iter().chain(no_proxy_vars.iter()) {
            env.insert((*name).to_string(), String::new());
        }
    }
    env
}

fn install_path_env() -> String {
    let mut entries = Vec::new();
    if let Some(node_bin) = portable_node_bin_dir() {
        entries.push(node_bin);
    }
    if let Some(parent) = find_tool("npm").and_then(|path| path.parent().map(Path::to_path_buf)) {
        entries.push(parent);
    }
    entries.extend(extra_search_dirs());
    entries.extend(std::env::split_paths(
        &std::env::var_os("PATH").unwrap_or_default(),
    ));
    let mut seen = std::collections::HashSet::new();
    entries.retain(|path| !path.as_os_str().is_empty() && seen.insert(path.clone()));
    std::env::join_paths(entries)
        .map(|joined| joined.to_string_lossy().into_owned())
        .unwrap_or_default()
}

fn shell_quote(value: &str) -> String {
    format!("'{}'", value.replace('\'', "'\\''"))
}

#[cfg(windows)]
fn shell_quote_arg(value: &str) -> String {
    format!("\"{value}\"")
}

#[cfg(not(windows))]
fn shell_quote_arg(value: &str) -> String {
    shell_quote(value)
}

/// Points npm global install/uninstall commands at the app's user-writable
/// prefix so they work without administrator privileges.
fn with_npm_prefix(command: &str) -> String {
    if !install_command_needs_npm(command) {
        return command.to_string();
    }
    let Some(prefix) = npm_global_prefix() else {
        return command.to_string();
    };
    format!(
        "{command} --prefix {}",
        shell_quote_arg(&prefix.to_string_lossy())
    )
}

fn effective_install_command(command: &str) -> Result<String, String> {
    if install_command_needs_npm(command) {
        if let Some(prefix) = npm_global_prefix() {
            fs::create_dir_all(&prefix)
                .map_err(|error| t_args("mcp.agent.install_failed", &[error.to_string()]))?;
        }
    }
    Ok(with_npm_prefix(command))
}

struct InstallOutput {
    success: bool,
    stdout: String,
    stderr: String,
}

fn decode_output(bytes: &[u8]) -> String {
    #[cfg(windows)]
    {
        if let Ok(text) = std::str::from_utf8(bytes) {
            return text.to_string();
        }
        use windows_sys::Win32::Globalization::{MultiByteToWideChar, CP_OEMCP};
        let len = bytes.len().min(i32::MAX as usize) as i32;
        if len > 0 {
            unsafe {
                let wide_len = MultiByteToWideChar(
                    CP_OEMCP,
                    0,
                    bytes.as_ptr(),
                    len,
                    std::ptr::null_mut(),
                    0,
                );
                if wide_len > 0 {
                    let mut wide = vec![0u16; wide_len as usize];
                    let written = MultiByteToWideChar(
                        CP_OEMCP,
                        0,
                        bytes.as_ptr(),
                        len,
                        wide.as_mut_ptr(),
                        wide_len,
                    );
                    if written > 0 {
                        return String::from_utf16_lossy(&wide[..written as usize]);
                    }
                }
            }
        }
    }
    String::from_utf8_lossy(bytes).into_owned()
}

fn run_install_command(install: &str) -> Result<InstallOutput, String> {
    let path_env = install_path_env();
    let mut command;
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt as _;
        const CREATE_NO_WINDOW: u32 = 0x08000000;
        command = Command::new("cmd.exe");
        command.args(["/D", "/C", install]);
        command.creation_flags(CREATE_NO_WINDOW);
    }
    #[cfg(not(windows))]
    {
        let script = format!(
            "export PATH={}:$PATH; {}",
            shell_quote(&path_env),
            install
        );
        command = Command::new(login_shell());
        command.args(["-lc", script.as_str()]);
    }
    command.env("PATH", &path_env);
    command.envs(proxy_env_vars());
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
                let _ = child.kill();
                let _ = child.wait();
                return Err(t("mcp.agent.install_timeout").to_string());
            }
            Err(error) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(t_args("mcp.agent.install_failed", &[error.to_string()]));
            }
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
    Ok(InstallOutput {
        success: status.success(),
        stdout,
        stderr,
    })
}

/// Builds the setup guidance message shown for agents without an automatic
/// installer.
fn install_guidance(spec: &AcpSpec) -> String {
    let setup = if super_todo_core::current_language().starts_with("zh") {
        spec.setup_zh
    } else {
        spec.setup_en
    };
    let command = launch_command(spec);
    t_args(
        "mcp.agent.install_guidance",
        &[spec.name, command.as_str(), setup, spec.docs],
    )
}

fn uninstall_command_for(install: &str) -> Option<String> {
    let parts: Vec<&str> = install
        .split_whitespace()
        .map(|token| token.trim_matches(['"', '\'', '(', ')', ';']))
        .filter(|token| !token.is_empty())
        .collect();
    let program = *parts.first()?;
    if !matches!(program, "npm" | "npm.cmd" | "npm.exe") {
        return None;
    }
    if !parts.iter().any(|token| matches!(*token, "-g" | "--global")) {
        return None;
    }
    let packages: Vec<&str> = parts
        .iter()
        .skip(1)
        .copied()
        .filter(|token| {
            !token.starts_with('-') && !matches!(*token, "i" | "install" | "add")
        })
        .collect();
    if packages.is_empty() {
        return None;
    }
    Some(format!("npm uninstall -g {}", packages.join(" ")))
}

fn install_error_detail(output: &InstallOutput) -> String {
    let detail = [output.stderr.trim(), output.stdout.trim()]
        .into_iter()
        .find(|text| !text.is_empty())
        .unwrap_or("installer exited with an error");
    detail
        .chars()
        .rev()
        .take(600)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect()
}

pub fn uninstall_agent(spec_id: &str) -> Result<String, String> {
    let Some(spec) = spec(spec_id) else {
        return Err(t("mcp.agent.uninstall_unsupported").to_string());
    };
    let Some(install) = spec.install else {
        return Err(t("mcp.agent.uninstall_unsupported").to_string());
    };
    let Some(command) = uninstall_command_for(install) else {
        return Err(t("mcp.agent.uninstall_unsupported").to_string());
    };
    if executable_path(spec).is_none() {
        return Ok(t("mcp.agent.uninstall_already").to_string());
    }
    let _guard = INSTALL_LOCK.lock().unwrap_or_else(|error| error.into_inner());
    if executable_path(spec).is_none() {
        return Ok(t("mcp.agent.uninstall_already").to_string());
    }
    if install_command_needs_npm(&command) {
        ensure_npm()?;
    }
    let command = effective_install_command(&command)?;
    let output = run_install_command(&command)?;
    if !output.success {
        return Err(t_args(
            "mcp.agent.uninstall_failed",
            &[&install_error_detail(&output)],
        ));
    }
    detect();
    if executable_path(spec).is_some() {
        return Err(t_args(
            "mcp.agent.uninstall_still_installed",
            &[spec.name],
        ));
    }
    Ok(t_args("mcp.agent.uninstall_ok", &[spec.name]))
}

/// Installs an ACP agent or adapter from the catalog. When the install command
/// needs npm and the machine has no npm, a private Node.js LTS runtime is
/// downloaded first so the install can proceed without manual setup.
pub fn install_agent(spec_id: &str) -> Result<String, String> {
    let Some(spec) = spec(spec_id) else {
        return Err(t("mcp.agent.install_unsupported").to_string());
    };
    let Some(install) = spec.install else {
        return Ok(install_guidance(spec));
    };
    if executable_path(spec).is_some() {
        return Ok(t("mcp.agent.install_already").to_string());
    }
    let _guard = INSTALL_LOCK.lock().unwrap_or_else(|error| error.into_inner());
    if executable_path(spec).is_some() {
        return Ok(t("mcp.agent.install_already").to_string());
    }
    if install_command_needs_npm(install) {
        ensure_npm()?;
    }
    let command = effective_install_command(install)?;
    let output = run_install_command(&command)?;
    if !output.success {
        let detail = [output.stderr.trim(), output.stdout.trim()]
            .into_iter()
            .find(|text| !text.is_empty())
            .unwrap_or("installer exited with an error");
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
    detect();
    if executable_path(spec).is_none() {
        return Err(t("mcp.agent.install_not_detected").to_string());
    }
    Ok(t_args("mcp.agent.install_ok", &[spec.name]))
}

fn cli_command_name(spec: &AcpSpec) -> Option<&'static str> {
    match spec.id {
        "claude" => Some("claude"),
        "codex" => Some("codex"),
        "mistral-vibe" => Some("vibe"),
        "pi" => Some("pi"),
        "pi-n" => Some("pi-n"),
        "bub" => Some("bub"),
        _ => spec.exec,
    }
}

fn cli_executable(spec: &AcpSpec) -> Option<PathBuf> {
    let command = cli_command_name(spec)?;
    if spec.exec == Some(command) {
        if let Some(path) = executable_path(spec) {
            return Some(path);
        }
    }
    find_tool(command)
}

#[cfg(not(target_os = "macos"))]
fn apply_cli_env(command: &mut Command, env: &std::collections::BTreeMap<String, String>) {
    for (key, value) in env {
        command.env(key, value);
    }
}

#[cfg(windows)]
fn launch_terminal(exec: &Path, env: &std::collections::BTreeMap<String, String>) -> Result<(), String> {
    use std::os::windows::process::CommandExt as _;
    const CREATE_NEW_CONSOLE: u32 = 0x0000_0010;
    let mut process = Command::new("cmd.exe");
    // Pass the command line raw: Rust would otherwise escape the quotes and
    // cmd.exe would look for a literal `"C:\...\cli.cmd"` file name. The
    // `""...""` form is cmd.exe's standard quoting for a quoted /K command.
    process.raw_arg(format!("/D /K \"\"{}\"\"", exec.display()));
    apply_cli_env(&mut process, env);
    process.creation_flags(CREATE_NEW_CONSOLE);
    process
        .spawn()
        .map(|_| ())
        .map_err(|error| t_args("mcp.agent.cli_open_failed", &[&error.to_string()]))
}

#[cfg(target_os = "macos")]
fn launch_terminal(exec: &Path, env: &std::collections::BTreeMap<String, String>) -> Result<(), String> {
    use std::os::unix::fs::PermissionsExt as _;
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or_default();
    let script_path = std::env::temp_dir().join(format!(
        "super-todo-cli-{}-{stamp}.command",
        std::process::id()
    ));
    let mut script = String::from("#!/bin/sh\nrm -f -- \"$0\"\n");
    if let Some(path) = env.get("PATH") {
        script.push_str(&format!("export PATH={}\n", shell_quote(path)));
    }
    script.push_str(&format!("exec {}\n", shell_quote(&exec.to_string_lossy())));
    std::fs::write(&script_path, script)
        .map_err(|error| t_args("mcp.agent.cli_open_failed", &[&error.to_string()]))?;
    std::fs::set_permissions(&script_path, std::fs::Permissions::from_mode(0o755))
        .map_err(|error| t_args("mcp.agent.cli_open_failed", &[&error.to_string()]))?;
    let status = Command::new("open")
        .args(["-a", "Terminal"])
        .arg(&script_path)
        .status()
        .map_err(|error| t_args("mcp.agent.cli_open_failed", &[&error.to_string()]))?;
    if status.success() {
        Ok(())
    } else {
        Err(t_args("mcp.agent.cli_open_failed", &[&status.to_string()]))
    }
}

#[cfg(all(unix, not(target_os = "macos")))]
fn launch_terminal(exec: &Path, env: &std::collections::BTreeMap<String, String>) -> Result<(), String> {
    let candidates: [(&str, &[&str]); 4] = [
        ("x-terminal-emulator", &["-e"]),
        ("gnome-terminal", &["--"]),
        ("konsole", &["-e"]),
        ("xterm", &["-e"]),
    ];
    for (program, args) in candidates {
        let mut process = Command::new(program);
        process.args(args).arg(exec);
        apply_cli_env(&mut process, env);
        if process.spawn().is_ok() {
            return Ok(());
        }
    }
    Err(t_args("mcp.agent.cli_open_failed", &[&t("mcp.agent.cli_no_terminal")]))
}

pub fn open_cli(agent_id: &str) -> Result<(), String> {
    let spec = spec(agent_id).ok_or_else(|| t("mcp.agent.unknown").to_string())?;
    let command = cli_command_name(spec).ok_or_else(|| t("mcp.agent.cli_unavailable").to_string())?;
    let exec = cli_executable(spec)
        .ok_or_else(|| t_args("mcp.agent.cli_not_found", &[command]))?;
    launch_terminal(&exec, &agent_env(&exec))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FetchModelsError {
    AuthRequired,
    Other(String),
}

fn models_from_config_options(options: &[SessionConfigOption]) -> Vec<ModelOption> {
    let mut models = Vec::new();
    for option in options {
        let is_model = option.category == Some(SessionConfigOptionCategory::Model)
            || option.id.0.as_ref() == "model";
        if !is_model {
            continue;
        }
        let SessionConfigKind::Select(select) = &option.kind else {
            continue;
        };
        let entries = match &select.options {
            SessionConfigSelectOptions::Ungrouped(items) => items.clone(),
            SessionConfigSelectOptions::Grouped(groups) => groups
                .iter()
                .flat_map(|group| group.options.iter().cloned())
                .collect(),
            _ => Vec::new(),
        };
        for entry in entries {
            models.push(model_option_from_entry(entry));
        }
    }
    models
}

fn is_auth_value(value: &serde_json::Value) -> bool {
    match value {
        serde_json::Value::String(text) => {
            let lower = text.to_ascii_lowercase();
            lower == "auth"
                || lower.contains("authentication")
                || lower.contains("auth_required")
                || lower.contains("unauthorized")
                || lower.contains("not_logged_in")
                || lower.contains("login_required")
        }
        serde_json::Value::Array(items) => items.iter().any(is_auth_value),
        serde_json::Value::Object(map) => map.iter().any(|(key, value)| {
            is_auth_value(&serde_json::Value::String(key.clone())) || is_auth_value(value)
        }),
        _ => false,
    }
}

fn message_requests_auth(message: &str) -> bool {
    let lower = message.to_ascii_lowercase();
    lower.contains("authentication")
        || lower.contains("auth required")
        || lower.contains("not authenticated")
        || lower.contains("login required")
        || lower.contains("not logged in")
        || lower.contains("unauthorized")
}

fn classify_model_error(error: agent_client_protocol::Error) -> FetchModelsError {
    if error.code == ErrorCode::AUTH_REQUIRED
        || error.data.as_ref().is_some_and(is_auth_value)
        || message_requests_auth(&error.message)
    {
        FetchModelsError::AuthRequired
    } else {
        FetchModelsError::Other(t_args("ai.error.acp_failed", &[error.to_string()]))
    }
}

const MODEL_PUSH_GRACE: Duration = Duration::from_secs(3);

/// Queries the agent's available models through ACP `session/new` config options.
pub async fn fetch_models(
    spec_id: &str,
    cwd: &Path,
    timeout: Duration,
) -> Result<Vec<ModelOption>, FetchModelsError> {
    let Some(spec) = spec(spec_id) else {
        return Ok(Vec::new());
    };
    if executable_path(spec).is_none() {
        return Ok(Vec::new());
    }
    let exec = executable_path(spec).ok_or_else(|| {
        FetchModelsError::Other(t_args("ai.error.acp_not_installed", &[launch_command(spec)]))
    })?;
    let env = agent_env(&exec);
    let agent = AcpAgent::new(
        AcpAgentConfig::new(exec)
            .args(spec.args.iter().copied())
            .envs(env),
    );
    let pushed_models = Arc::new(Mutex::new(Vec::<ModelOption>::new()));
    let models_notify = Arc::new(tokio::sync::Notify::new());
    let pushed_for_notification = Arc::clone(&pushed_models);
    let notify_for_notification = Arc::clone(&models_notify);
    let pushed_for_session = Arc::clone(&pushed_models);
    let notify_for_session = Arc::clone(&models_notify);
    tokio::time::timeout(timeout, async {
        Client
            .v1()
            .on_receive_notification(
                async move |notification: SessionNotification, _cx| {
                    if let SessionUpdate::ConfigOptionUpdate(update) = &notification.update {
                        let models = models_from_config_options(&update.config_options);
                        if !models.is_empty() {
                            if let Ok(mut slot) = pushed_for_notification.lock() {
                                *slot = models;
                            }
                            notify_for_notification.notify_one();
                        }
                    }
                    Ok(())
                },
                agent_client_protocol::on_receive_notification!(),
            )
            .connect_with(
                agent,
                |connection: ConnectionTo<agent_client_protocol::Agent>| async move {
                    let _init = connection
                        .send_request(initialize_request())
                        .block_task()
                        .await
                        ?;
                    let session = connection
                        .send_request(NewSessionRequest::new(cwd.to_path_buf()))
                        .block_task()
                        .await
                        ?;
                    let mut models = session
                        .config_options
                        .as_deref()
                        .map(models_from_config_options)
                        .unwrap_or_default();
                    if models.is_empty() {
                        let deadline = tokio::time::Instant::now() + MODEL_PUSH_GRACE;
                        loop {
                            if let Ok(pushed) = pushed_for_session.lock() {
                                if !pushed.is_empty() {
                                    models = pushed.clone();
                                    break;
                                }
                            }
                            let remaining =
                                deadline.saturating_duration_since(tokio::time::Instant::now());
                            if remaining.is_zero() {
                                break;
                            }
                            let _ = tokio::time::timeout(
                                remaining.min(Duration::from_millis(250)),
                                notify_for_session.notified(),
                            )
                            .await;
                        }
                    }
                    Ok(models)
                },
            )
            .await
            .map_err(classify_model_error)
    })
    .await
    .unwrap_or_else(|_| Err(FetchModelsError::Other(t("ai.error.timeout").to_string())))
}

/// Executes one prompt via ACP.
pub async fn run_prompt(
    spec_id: &str,
    model: &str,
    prompt: &str,
    cwd: &Path,
    limits: RunLimits,
    cancel: Option<Arc<AtomicBool>>,
) -> Result<AcpOutcome, String> {
    let Some(spec) = spec(spec_id) else {
        return Ok(AcpOutcome {
            output: String::new(),
            error: t_args("ai.error.acp_not_installed", &[spec_id]),
            succeeded: false,
        });
    };
    if cancel.as_ref().is_some_and(|flag| flag.load(Ordering::SeqCst)) {
        return Ok(AcpOutcome::default());
    }
    run_session(spec, model, prompt, cwd, limits, cancel).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn catalog_ids_are_unique_and_sorted() {
        let mut previous = "";
        for item in CATALOG {
            assert!(item.id > previous, "catalog not sorted at {}", item.id);
            previous = item.id;
            assert!(!item.name.is_empty());
            assert!(!item.docs.starts_with("javascript:"));
        }
    }

    #[test]
    fn launch_commands_match_official_directory() {
        assert_eq!(launch_command(spec("opencode").unwrap()), "opencode acp");
        assert_eq!(launch_command(spec("codex").unwrap()), "codex-acp");
        assert_eq!(launch_command(spec("gemini").unwrap()), "gemini --acp");
        assert_eq!(
            launch_command(spec("github-copilot").unwrap()),
            "copilot --acp --stdio"
        );
        assert!(spec("opencode").unwrap().adapter == false);
        assert!(spec("codex").unwrap().adapter);
        assert!(launch_command(spec("agentpool").unwrap()).is_empty());
    }

    #[test]
    fn workbuddy_uses_native_acp_and_registry_aliases() {
        let workbuddy = spec("workbuddy").unwrap();
        assert_eq!(launch_command(workbuddy), "codebuddy --acp");
        assert_eq!(workbuddy.install, Some("npm i -g @tencent-ai/codebuddy-code"));
        assert_eq!(spec("codebuddy-code").unwrap().id, "workbuddy");
        assert_eq!(spec("codebuddy").unwrap().id, "workbuddy");
        assert!(!workbuddy.adapter);
    }

    #[test]
    fn extracts_models_from_config_options() {
        let options: Vec<SessionConfigOption> = serde_json::from_value(serde_json::json!([
            {
                "id": "mode",
                "name": "Mode",
                "category": "mode",
                "type": "select",
                "currentValue": "default",
                "options": [{"value": "default", "name": "Default"}]
            },
            {
                "id": "model",
                "name": "Model",
                "category": "model",
                "type": "select",
                "currentValue": "fast",
                "options": [
                    {"value": "fast", "name": "Fast", "description": "Fast coding model"},
                    {"value": "pro", "name": "Pro", "description": "Pro · x0.5 credits"}
                ]
            }
        ]))
        .unwrap();
        let models = models_from_config_options(&options);
        assert_eq!(models.len(), 2);
        assert_eq!(models[0].id, "fast");
        assert_eq!(models[0].name, "Fast");
        assert_eq!(models[0].credits, None);
        assert_eq!(models[1].id, "pro");
        assert_eq!(models[1].credits.as_deref(), Some("×0.5"));
    }

    #[test]
    fn classifies_authentication_failures() {
        let auth = agent_client_protocol::Error::auth_required()
            .data(serde_json::json!({"category": "auth"}));
        assert_eq!(classify_model_error(auth), FetchModelsError::AuthRequired);

        let legacy = agent_client_protocol::Error::new(-32001, "Authentication required");
        assert_eq!(
            classify_model_error(legacy),
            FetchModelsError::AuthRequired
        );

        let other = agent_client_protocol::Error::internal_error().data(serde_json::json!({}));
        assert!(matches!(
            classify_model_error(other),
            FetchModelsError::Other(_)
        ));
    }

    #[test]
    fn derives_uninstall_commands_for_npm_installs() {
        assert_eq!(
            uninstall_command_for("npm i -g @agentclientprotocol/codex-acp").as_deref(),
            Some("npm uninstall -g @agentclientprotocol/codex-acp")
        );
        assert_eq!(
            uninstall_command_for("npm install --global @tencent-ai/codebuddy-code").as_deref(),
            Some("npm uninstall -g @tencent-ai/codebuddy-code")
        );
        assert_eq!(uninstall_command_for("pip install foo"), None);
        assert_eq!(uninstall_command_for("npm i @scope/pkg"), None);
    }

    #[test]
    fn cli_commands_describe_interactive_entrypoints() {
        assert_eq!(cli_command_name(spec("workbuddy").unwrap()), Some("codebuddy"));
        assert_eq!(cli_command_name(spec("codex").unwrap()), Some("codex"));
        assert_eq!(cli_command_name(spec("claude").unwrap()), Some("claude"));
        assert_eq!(cli_command_name(spec("opencode").unwrap()), Some("opencode"));
        assert_eq!(cli_command_name(spec("agentpool").unwrap()), None);
    }

    #[test]
    fn unknown_spec_returns_none() {
        assert!(spec("nonexistent-agent").is_none());
    }

    #[test]
    fn detects_npm_install_commands() {
        assert!(install_command_needs_npm("npm i -g @agentclientprotocol/codex-acp"));
        assert!(install_command_needs_npm("npm install -g foo"));
        assert!(!install_command_needs_npm("pip install foo"));
        assert!(!install_command_needs_npm("curl -fsSL https://example.com | sh"));
    }

    #[test]
    fn npm_installs_target_user_writable_prefix() {
        let command = with_npm_prefix("npm i -g @tencent-ai/codebuddy-code");
        let uninstall = uninstall_command_for("npm i -g @tencent-ai/codebuddy-code").unwrap();
        let uninstall = with_npm_prefix(&uninstall);
        assert!(uninstall.starts_with("npm uninstall -g @tencent-ai/codebuddy-code --prefix "));
        assert_eq!(
            with_npm_prefix("curl -fsSL https://example.com | sh"),
            "curl -fsSL https://example.com | sh"
        );
        if let Some(prefix) = npm_global_prefix() {
            assert!(command.contains("--prefix"));
            assert!(command.contains(&prefix.to_string_lossy().to_string()));
            assert!(extra_search_dirs().contains(&npm_global_bin_dir(&prefix)));
        }
    }

    #[test]
    fn strips_archive_root_component() {
        assert_eq!(
            strip_first_component(Path::new("node-v22.0.0/bin/node")),
            Some(PathBuf::from("bin/node"))
        );
        assert_eq!(strip_first_component(Path::new("node-v22.0.0")), None);
    }

    #[test]
    fn model_credit_multiplier_is_normalized() {
        assert_eq!(normalize_multiplier("x0.29 credits"), Some("×0.29".into()));
        assert_eq!(normalize_multiplier("X 1.5"), Some("×1.5".into()));
        assert_eq!(normalize_multiplier("×0.5"), Some("×0.5".into()));
        assert_eq!(normalize_multiplier("x0.08"), Some("×0.08".into()));
        assert_eq!(normalize_multiplier("Fast · x0.21"), Some("×0.21".into()));
        assert_eq!(normalize_multiplier("1x"), Some("×1".into()));
        assert_eq!(normalize_multiplier("0.33x"), Some("×0.33".into()));
        assert_eq!(normalize_multiplier("1x credits"), Some("×1".into()));
        assert_eq!(normalize_multiplier("Fast coding model"), None);
        assert_eq!(normalize_multiplier("x credits"), None);
        assert_eq!(normalize_multiplier("1.5x speed"), None);
        assert_eq!(
            parse_credit_multiplier("Fast · x0.21"),
            Some(("×0.21".into(), "Fast".into()))
        );
        assert_eq!(
            parse_credit_multiplier("x0.29 credits"),
            Some(("×0.29".into(), String::new()))
        );
        let meta = serde_json::json!({
            "copilotUsage": "0.33x",
            "copilotPriceCategory": "low",
            "copilotEnablement": "enabled"
        });
        assert_eq!(
            multiplier_from_meta(meta.as_object().unwrap()).as_deref(),
            Some("×0.33")
        );
    }

    #[test]
    fn child_path_prepends_agent_directory() {
        let exec = extra_search_dirs()
            .into_iter()
            .next()
            .map(|dir| dir.join("demo-agent"))
            .unwrap_or_else(|| PathBuf::from("/tmp/demo-agent"));
        let parent = exec.parent().unwrap().to_path_buf();
        let path = agent_path(&exec).expect("child PATH");
        assert_eq!(std::env::split_paths(&path).next().unwrap(), parent);
    }

    #[test]
    fn npm_global_bin_is_searched_even_when_missing_from_path() {
        #[cfg(windows)]
        if let Some(appdata) = std::env::var_os("APPDATA") {
            assert!(extra_search_dirs().contains(&PathBuf::from(appdata).join("npm")));
        }
        #[cfg(not(windows))]
        {
            let dirs = extra_search_dirs();
            assert!(dirs.contains(&PathBuf::from("/usr/local/bin")));
            if let Some(home) = std::env::var_os("HOME") {
                let home = PathBuf::from(home);
                assert!(dirs.contains(&home.join(".local").join("share").join("pnpm")));
                assert!(dirs.contains(&home.join("Library").join("pnpm")));
            }
        }
    }

    #[test]
    fn watchdog_extends_on_activity_until_hard_cap() {
        tauri::async_runtime::block_on(async {
            let idle_timeout = Duration::from_millis(120);
            let idle_deadline: ActivityDeadline =
                Arc::new(Mutex::new(tokio::time::Instant::now() + idle_timeout));
            let toucher = Arc::clone(&idle_deadline);
            let touched = Arc::new(AtomicBool::new(false));
            let touched_flag = Arc::clone(&touched);
            let pinger = tokio::spawn(async move {
                for _ in 0..6 {
                    tokio::time::sleep(Duration::from_millis(40)).await;
                    touch_activity(&toucher, idle_timeout);
                    touched_flag.store(true, Ordering::SeqCst);
                }
            });
            let kind = session_watchdog(idle_deadline, Duration::from_secs(10)).await;
            pinger.abort();
            assert!(touched.load(Ordering::SeqCst));
            assert_eq!(kind, RunTimeout::Idle);
        });
    }

    #[test]
    fn watchdog_stops_at_absolute_max_duration() {
        tauri::async_runtime::block_on(async {
            let idle_timeout = Duration::from_secs(10);
            let idle_deadline: ActivityDeadline =
                Arc::new(Mutex::new(tokio::time::Instant::now() + idle_timeout));
            let toucher = Arc::clone(&idle_deadline);
            let pinger = tokio::spawn(async move {
                loop {
                    tokio::time::sleep(Duration::from_millis(20)).await;
                    touch_activity(&toucher, idle_timeout);
                }
            });
            let kind = session_watchdog(idle_deadline, Duration::from_millis(120)).await;
            pinger.abort();
            assert_eq!(kind, RunTimeout::MaxDuration);
        });
    }
}
