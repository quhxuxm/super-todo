//! Explicit MCP registration for supported AI agents.
//!
//! The user triggers registration from the MCP settings panel. Nothing here
//! runs at app startup. Registration is idempotent, creates missing config
//! files when needed, and merges into existing ones without discarding
//! unrelated settings or JSONC comments.

use std::path::{Path, PathBuf};

use super_todo_mcp::mcp_http_url;

const SERVER_NAME: &str = "super-todo";
const CODEX_HEADER: &str = "[mcp_servers.super-todo]";

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ConfigResult {
    /// Agent label (codex, opencode, workbuddy, ...).
    pub agent: &'static str,
    /// Absolute path of the configuration file that was checked.
    pub path: String,
    /// Whether the file was modified by this call.
    pub changed: bool,
    /// Write error, if configuring the file failed.
    pub error: Option<String>,
}

fn env_path(name: &str) -> Option<PathBuf> {
    std::env::var_os(name)
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
}

fn home_dir() -> Option<PathBuf> {
    if cfg!(windows) {
        env_path("USERPROFILE")
            .or_else(|| match (env_path("HOMEDRIVE"), env_path("HOMEPATH")) {
                (Some(drive), Some(path)) => Some(drive.join(path)),
                _ => None,
            })
            .or_else(|| env_path("HOME"))
            .or_else(|| env_path("APPDATA"))
    } else {
        env_path("HOME").or_else(|| env_path("USERPROFILE"))
    }
}

/// Codex reads `$CODEX_HOME/config.toml`, defaulting to `~/.codex/config.toml`
/// on macOS, Linux and Windows.
fn codex_config_path(home: &Path) -> PathBuf {
    if let Some(dir) = env_path("CODEX_HOME") {
        return dir.join("config.toml");
    }
    home.join(".codex").join("config.toml")
}

/// OpenCode reads `$OPENCODE_CONFIG`, otherwise the global configuration at
/// `$XDG_CONFIG_HOME/opencode/opencode.json(c)` or `~/.config/opencode/opencode.json(c)`.
/// Windows uses `%USERPROFILE%\.config\opencode\opencode.json(c)`.
fn opencode_config_path(home: &Path) -> PathBuf {
    if let Some(custom) = env_path("OPENCODE_CONFIG") {
        return custom;
    }
    let default_dir = home.join(".config").join("opencode");
    let xdg_dir = env_path("XDG_CONFIG_HOME").map(|dir| dir.join("opencode"));
    let has_config = |dir: &Path| {
        dir.join("opencode.json").exists() || dir.join("opencode.jsonc").exists()
    };
    let dir = if cfg!(windows) {
        match xdg_dir {
            Some(dir) if has_config(&dir) => dir,
            _ => default_dir,
        }
    } else {
        xdg_dir.unwrap_or(default_dir)
    };
    let json = dir.join("opencode.json");
    if !json.exists() && dir.join("opencode.jsonc").exists() {
        return dir.join("opencode.jsonc");
    }
    json
}

/// WorkBuddy Code reads the first existing file of:
/// `~/.codebuddy/.mcp.json`, `~/.codebuddy/mcp.json`, `~/.codebuddy.json`.
fn workbuddy_code_config_path(home: &Path) -> PathBuf {
    let root = home.join(".codebuddy");
    let preferred = [
        root.join(".mcp.json"),
        root.join("mcp.json"),
        home.join(".codebuddy.json"),
    ];
    if let Some(existing) = preferred.iter().find(|path| path.exists()) {
        return existing.clone();
    }
    root.join("mcp.json")
}

fn config_candidates() -> Vec<(&'static str, PathBuf, AgentKind)> {
    let Some(home) = home_dir() else {
        return Vec::new();
    };
    vec![
        ("codex", codex_config_path(&home), AgentKind::Codex),
        (
            "opencode",
            opencode_config_path(&home),
            AgentKind::Opencode,
        ),
        (
            "workbuddy",
            home.join(".workbuddy").join("mcp.json"),
            AgentKind::Workbuddy,
        ),
        (
            "workbuddy-code",
            workbuddy_code_config_path(&home),
            AgentKind::WorkbuddyCode,
        ),
    ]
}

#[derive(Clone, Copy)]
enum AgentKind {
    Codex,
    Opencode,
    Workbuddy,
    WorkbuddyCode,
}

impl AgentKind {
    fn json_spec(self) -> (&'static str, serde_json::Value) {
        match self {
            AgentKind::Opencode => (
                "mcp",
                serde_json::json!({
                    "type": "remote",
                    "url": "",
                    "enabled": true,
                }),
            ),
            _ => (
                "mcpServers",
                serde_json::json!({
                    "type": "streamableHttp",
                    "url": "",
                }),
            ),
        }
    }
}

/// Registers the MCP endpoint in every supported agent configuration file.
/// Existing files are merged in place; missing files are created so agents
/// will pick up the entry once installed.
pub fn configure_agents(port: u16) -> Vec<ConfigResult> {
    let url = mcp_http_url(port);
    let mut results = Vec::new();
    for (agent, path, kind) in config_candidates() {
        let outcome = match kind {
            AgentKind::Codex => configure_codex(&path, &url),
            kind => configure_json_config(&path, &url, kind),
        };
        match outcome {
            Ok(changed) => results.push(ConfigResult {
                agent,
                path: path.to_string_lossy().into_owned(),
                changed,
                error: None,
            }),
            Err(error) => {
                eprintln!(
                    "[super-todo] failed to configure {agent} at {}: {error}",
                    path.display()
                );
                results.push(ConfigResult {
                    agent,
                    path: path.to_string_lossy().into_owned(),
                    changed: false,
                    error: Some(error),
                });
            }
        }
    }
    results
}

fn configure_codex(path: &Path, url: &str) -> Result<bool, String> {
    let text = if path.exists() {
        std::fs::read_to_string(path).map_err(|error| error.to_string())?
    } else {
        String::new()
    };
    let eol = if text.contains("\r\n") { "\r\n" } else { "\n" };
    let url_line = format!("url = \"{}\"", escaped_toml(url));
    let lines: Vec<String> = text.lines().map(str::to_string).collect();

    let updated = if let Some(start) = lines.iter().position(|line| line.trim() == CODEX_HEADER) {
        let end = lines
            .iter()
            .enumerate()
            .skip(start + 1)
            .find(|(_, line)| line.trim_start().starts_with('['))
            .map(|(index, _)| index)
            .unwrap_or(lines.len());
        let mut next = Vec::with_capacity(lines.len() + 1);
        next.extend_from_slice(&lines[..=start]);
        next.push(url_line);
        next.extend_from_slice(&lines[end..]);
        let mut joined = next.join(eol);
        joined.push_str(eol);
        joined
    } else {
        let mut next = text.clone();
        if !next.is_empty() {
            if !next.ends_with('\n') {
                next.push_str(eol);
            }
            next.push_str(eol);
        }
        next.push_str(CODEX_HEADER);
        next.push_str(eol);
        next.push_str(&url_line);
        next.push_str(eol);
        next
    };

    if updated == text {
        return Ok(false);
    }
    write_config(path, &updated)?;
    Ok(true)
}

fn escaped_toml(value: &str) -> String {
    value.replace('\\', "\\\\").replace('"', "\\\"")
}

fn write_config(path: &Path, contents: &str) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
        }
    }
    std::fs::write(path, contents).map_err(|error| error.to_string())
}

fn configured_entry(kind: AgentKind, url: &str) -> serde_json::Value {
    let (_, mut entry) = kind.json_spec();
    if let Some(object) = entry.as_object_mut() {
        object.insert(
            "url".to_string(),
            serde_json::Value::String(url.to_string()),
        );
    }
    entry
}

fn configure_json_config(path: &Path, url: &str, kind: AgentKind) -> Result<bool, String> {
    let (container_key, _) = kind.json_spec();
    let entry = configured_entry(kind, url);
    let entry_text = serde_json::to_string(&entry).map_err(|error| error.to_string())?;
    let original = if path.exists() {
        std::fs::read_to_string(path).map_err(|error| error.to_string())?
    } else {
        String::new()
    };
    if original.trim().is_empty() {
        let root = serde_json::json!({ container_key: { SERVER_NAME: entry } });
        let pretty = serde_json::to_string_pretty(&root).map_err(|error| error.to_string())?;
        write_config(path, &format!("{pretty}\n"))?;
        return Ok(true);
    }

    let eol = if original.contains("\r\n") { "\r\n" } else { "\n" };
    let root = JsoncParser::new(&original)
        .parse_root()
        .map_err(|error| error.to_string())?;
    let JsonNode::Object(root_object) = root else {
        return Err("configuration root is not an object".to_string());
    };

    let updated = match root_object.member(container_key) {
        Some(member) => {
            let JsonNode::Object(container) = &member.value else {
                return Err(format!("{container_key} is not an object"));
            };
            match container.member(SERVER_NAME) {
                Some(existing) => {
                    let (start, end) = existing.value.range();
                    if compact_json(&original[start..end]) == entry_text {
                        return Ok(false);
                    }
                    let mut next = String::with_capacity(original.len() + entry_text.len());
                    next.push_str(&original[..start]);
                    next.push_str(&entry_text);
                    next.push_str(&original[end..]);
                    next
                }
                None => insert_json_member(&original, container, SERVER_NAME, &entry_text, eol),
            }
        }
        None => {
            let nested = format!("{{ \"{SERVER_NAME}\": {entry_text} }}");
            insert_json_member(&original, &root_object, container_key, &nested, eol)
        }
    };

    if updated == original {
        return Ok(false);
    }
    write_config(path, &updated)?;
    Ok(true)
}

fn compact_json(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    let mut in_string = false;
    let mut escaped = false;
    for ch in value.chars() {
        if in_string {
            out.push(ch);
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == '"' {
                in_string = false;
            }
        } else if ch == '"' {
            in_string = true;
            out.push(ch);
        } else if !ch.is_whitespace() {
            out.push(ch);
        }
    }
    out
}

fn line_indent(text: &str, pos: usize) -> String {
    let line_start = text[..pos].rfind('\n').map(|index| index + 1).unwrap_or(0);
    text[line_start..pos]
        .chars()
        .take_while(|ch| *ch == ' ' || *ch == '\t')
        .collect()
}

fn insert_json_member(
    base: &str,
    object: &JsonObject,
    key: &str,
    value_text: &str,
    eol: &str,
) -> String {
    let property = format!("\"{key}\": {value_text}");
    let multiline = base[object.open + 1..object.close].contains('\n');
    let tail = &base[object.content_end..object.close];
    if !multiline {
        let prefix = if object.members.is_empty() || object.trailing_comma {
            ""
        } else {
            ", "
        };
        let mut insert = String::new();
        insert.push_str(prefix);
        insert.push_str(&property);
        return format!(
            "{}{}{}",
            &base[..object.content_end],
            insert,
            &base[object.content_end..]
        );
    }

    let base_indent = line_indent(base, object.open);
    let mut insert = String::new();
    if !object.members.is_empty() && !object.trailing_comma {
        insert.push(',');
    }
    insert.push_str(eol);
    insert.push_str(&base_indent);
    insert.push_str("  ");
    insert.push_str(&property);
    if !tail.contains('\n') {
        insert.push_str(eol);
        insert.push_str(&base_indent);
    }
    format!(
        "{}{}{}",
        &base[..object.content_end],
        insert,
        &base[object.content_end..]
    )
}

// --------------------------------------------------------------- JSONC parsing

#[derive(Debug)]
struct JsonObject {
    open: usize,
    close: usize,
    /// Index just after the last member value or trailing comma.
    content_end: usize,
    members: Vec<JsonMember>,
    trailing_comma: bool,
}

impl JsonObject {
    fn member(&self, key: &str) -> Option<&JsonMember> {
        self.members.iter().find(|member| member.key == key)
    }
}

#[derive(Debug)]
struct JsonMember {
    key: String,
    value: JsonNode,
}

#[derive(Debug)]
enum JsonNode {
    Object(JsonObject),
    Other { start: usize, end: usize },
}

impl JsonNode {
    fn range(&self) -> (usize, usize) {
        match self {
            JsonNode::Object(object) => (object.open, object.close + 1),
            JsonNode::Other { start, end } => (*start, *end),
        }
    }
}

struct JsoncParser<'a> {
    text: &'a str,
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> JsoncParser<'a> {
    fn new(text: &'a str) -> Self {
        Self {
            text,
            bytes: text.as_bytes(),
            pos: 0,
        }
    }

    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.pos).copied()
    }

    fn error(&self, message: &str) -> String {
        let line = self.text[..self.pos.min(self.text.len())]
            .lines()
            .count()
            .max(1);
        format!("JSON 配置解析失败（第 {line} 行）：{message}")
    }

    fn skip_trivia(&mut self) -> Result<(), String> {
        loop {
            while matches!(self.peek(), Some(b' ' | b'\t' | b'\r' | b'\n')) {
                self.pos += 1;
            }
            if self.bytes[self.pos..].starts_with(&[0xEF, 0xBB, 0xBF]) {
                self.pos += 3;
                continue;
            }
            if self.bytes[self.pos..].starts_with(b"//") {
                self.pos += 2;
                while let Some(byte) = self.peek() {
                    self.pos += 1;
                    if byte == b'\n' {
                        break;
                    }
                }
                continue;
            }
            if self.bytes[self.pos..].starts_with(b"/*") {
                self.pos += 2;
                let Some(offset) = self.text[self.pos..].find("*/") else {
                    return Err(self.error("块注释没有结束"));
                };
                self.pos += offset + 2;
                continue;
            }
            break;
        }
        Ok(())
    }

    fn parse_root(mut self) -> Result<JsonNode, String> {
        self.skip_trivia()?;
        if self.peek().is_none() {
            return Err(self.error("配置为空"));
        }
        let node = self.parse_value()?;
        self.skip_trivia()?;
        if self.pos != self.bytes.len() {
            return Err(self.error("存在多余内容"));
        }
        Ok(node)
    }

    fn parse_value(&mut self) -> Result<JsonNode, String> {
        self.skip_trivia()?;
        match self.peek() {
            Some(b'{') => self.parse_object(),
            Some(b'[') => self.parse_array(),
            Some(b'"') => {
                let (start, end) = self.parse_string_range()?;
                Ok(JsonNode::Other { start, end })
            }
            Some(_) => self.parse_scalar(),
            None => Err(self.error("缺少值")),
        }
    }

    fn parse_string_range(&mut self) -> Result<(usize, usize), String> {
        let start = self.pos;
        if self.peek() != Some(b'"') {
            return Err(self.error("应为字符串"));
        }
        self.pos += 1;
        while let Some(byte) = self.peek() {
            match byte {
                b'\\' => {
                    self.pos += 1;
                    if self.pos >= self.bytes.len() {
                        return Err(self.error("字符串转义不完整"));
                    }
                    self.pos += 1;
                }
                b'"' => {
                    self.pos += 1;
                    return Ok((start, self.pos));
                }
                b'\n' | b'\r' => return Err(self.error("字符串中存在换行")),
                _ => self.pos += 1,
            }
        }
        Err(self.error("字符串没有结束"))
    }

    fn parse_string(&mut self) -> Result<String, String> {
        let (start, end) = self.parse_string_range()?;
        serde_json::from_str::<String>(&self.text[start..end])
            .map_err(|error| self.error(&format!("字符串无效：{error}")))
    }

    fn parse_scalar(&mut self) -> Result<JsonNode, String> {
        let start = self.pos;
        while let Some(byte) = self.peek() {
            if matches!(
                byte,
                b' ' | b'\t' | b'\r' | b'\n' | b',' | b'}' | b']' | b'/'
            ) {
                break;
            }
            self.pos += 1;
        }
        if self.pos == start {
            return Err(self.error("缺少值"));
        }
        Ok(JsonNode::Other {
            start,
            end: self.pos,
        })
    }

    fn parse_array(&mut self) -> Result<JsonNode, String> {
        let start = self.pos;
        self.pos += 1;
        loop {
            self.skip_trivia()?;
            if self.peek() == Some(b']') {
                self.pos += 1;
                return Ok(JsonNode::Other {
                    start,
                    end: self.pos,
                });
            }
            let _ = self.parse_value()?;
            self.skip_trivia()?;
            match self.peek() {
                Some(b',') => self.pos += 1,
                Some(b']') => {
                    self.pos += 1;
                    return Ok(JsonNode::Other {
                        start,
                        end: self.pos,
                    });
                }
                _ => return Err(self.error("数组中缺少逗号或 ]")),
            }
        }
    }

    fn parse_object(&mut self) -> Result<JsonNode, String> {
        let open = self.pos;
        self.pos += 1;
        let mut members = Vec::new();
        let mut content_end = open + 1;
        let mut trailing_comma = false;
        loop {
            self.skip_trivia()?;
            if self.peek() == Some(b'}') {
                let close = self.pos;
                self.pos += 1;
                return Ok(JsonNode::Object(JsonObject {
                    open,
                    close,
                    content_end,
                    members,
                    trailing_comma,
                }));
            }
            let key = self.parse_string()?;
            self.skip_trivia()?;
            if self.peek() != Some(b':') {
                return Err(self.error("属性名后缺少冒号"));
            }
            self.pos += 1;
            let value = self.parse_value()?;
            content_end = value.range().1;
            members.push(JsonMember { key, value });
            self.skip_trivia()?;
            match self.peek() {
                Some(b',') => {
                    self.pos += 1;
                    content_end = self.pos;
                    self.skip_trivia()?;
                    if self.peek() == Some(b'}') {
                        trailing_comma = true;
                        let close = self.pos;
                        self.pos += 1;
                        return Ok(JsonNode::Object(JsonObject {
                            open,
                            close,
                            content_end,
                            members,
                            trailing_comma,
                        }));
                    }
                }
                Some(b'}') => {
                    let close = self.pos;
                    self.pos += 1;
                    return Ok(JsonNode::Object(JsonObject {
                        open,
                        close,
                        content_end,
                        members,
                        trailing_comma,
                    }));
                }
                _ => return Err(self.error("对象中缺少逗号或 }")),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_file(name: &str) -> PathBuf {
        std::env::temp_dir().join(format!(
            "super-todo-agent-{}-{}-{name}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ))
    }

    #[test]
    fn codex_config_is_idempotent() {
        let path = temp_file("config.toml");
        std::fs::write(&path, "[model]\nname = \"gpt\"\n").unwrap();
        let url = mcp_http_url(39393);
        assert!(configure_codex(&path, &url).unwrap());
        assert!(!configure_codex(&path, &url).unwrap());
        let text = std::fs::read_to_string(&path).unwrap();
        assert_eq!(text.matches(CODEX_HEADER).count(), 1);
        assert!(text.contains(&url));
        let new_url = mcp_http_url(39394);
        assert!(configure_codex(&path, &new_url).unwrap());
        assert!(!configure_codex(&path, &new_url).unwrap());
        let text = std::fs::read_to_string(&path).unwrap();
        assert_eq!(text.matches(CODEX_HEADER).count(), 1);
        assert!(text.contains(&new_url));
        assert!(!text.contains(&url));
        std::fs::remove_file(&path).ok();
    }

    #[test]
    fn codex_config_is_created_when_missing() {
        let dir = temp_file("codex-home");
        let path = dir.join("config.toml");
        let url = mcp_http_url(39393);
        assert!(configure_codex(&path, &url).unwrap());
        let text = std::fs::read_to_string(&path).unwrap();
        assert_eq!(text, format!("{CODEX_HEADER}\nurl = \"{url}\"\n"));
        assert!(!configure_codex(&path, &url).unwrap());
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn json_config_preserves_comments_and_existing_servers() {
        let path = temp_file("mcp.json");
        std::fs::write(
            &path,
            "{\n  // keep me\n  \"mcpServers\": {\n    \"other\": { \"command\": \"echo\" },\n  },\n}\n",
        )
        .unwrap();
        let url = mcp_http_url(39393);
        assert!(configure_json_config(&path, &url, AgentKind::Workbuddy).unwrap());
        assert!(!configure_json_config(&path, &url, AgentKind::Workbuddy).unwrap());
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains("// keep me"));
        let parsed = JsoncParser::new(&text).parse_root().unwrap();
        let JsonNode::Object(root) = parsed else {
            panic!("root object expected");
        };
        let servers = root.member("mcpServers").expect("mcpServers");
        let JsonNode::Object(servers) = &servers.value else {
            panic!("servers object expected");
        };
        assert!(servers.member("other").is_some());
        let entry = servers.member(SERVER_NAME).expect("super-todo entry");
        let (start, end) = entry.value.range();
        assert!(text[start..end].contains("\"type\":\"streamableHttp\""));
        assert!(text[start..end].contains(&url));
        std::fs::remove_file(&path).ok();
    }

    #[test]
    fn opencode_uses_mcp_container_and_remote_type_without_existing_mcp() {
        let path = temp_file("opencode.jsonc");
        std::fs::write(
            &path,
            "{\n  // user config\n  \"model\": \"anthropic/claude-sonnet-5-5\",\n}\n",
        )
        .unwrap();
        let url = mcp_http_url(39393);
        assert!(configure_json_config(&path, &url, AgentKind::Opencode).unwrap());
        assert!(!configure_json_config(&path, &url, AgentKind::Opencode).unwrap());
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains("// user config"));
        let parsed = JsoncParser::new(&text).parse_root().unwrap();
        let JsonNode::Object(root) = parsed else {
            panic!("root object expected");
        };
        let mcp = root.member("mcp").expect("mcp");
        let JsonNode::Object(mcp) = &mcp.value else {
            panic!("mcp object expected");
        };
        let entry = mcp.member(SERVER_NAME).expect("super-todo entry");
        let (start, end) = entry.value.range();
        assert!(text[start..end].contains("\"type\":\"remote\""));
        assert!(text[start..end].contains(&url));
        std::fs::remove_file(&path).ok();
    }

    #[test]
    fn json_config_is_created_when_missing() {
        let dir = temp_file("workbuddy-home");
        let path = dir.join("mcp.json");
        let url = mcp_http_url(39393);
        assert!(configure_json_config(&path, &url, AgentKind::Workbuddy).unwrap());
        let text = std::fs::read_to_string(&path).unwrap();
        let parsed: serde_json::Value = serde_json::from_str(&text).unwrap();
        assert_eq!(parsed["mcpServers"][SERVER_NAME]["url"], url);
        assert_eq!(parsed["mcpServers"][SERVER_NAME]["type"], "streamableHttp");
        assert!(!configure_json_config(&path, &url, AgentKind::Workbuddy).unwrap());
        std::fs::remove_dir_all(&dir).ok();
    }
}
