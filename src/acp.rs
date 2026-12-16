//! The Agent Client Protocol (<https://agentclientprotocol.com>), Devixar's
//! side: Devixar starts a coding agent (`agy acp`, `gemini --acp`, …) with
//! its input and output piped, and they talk JSON-RPC, one message a line.
//! Devixar asks for a session in the project folder and sends prompts; the
//! agent streams back what it writes and does, asks before it acts, and
//! reads and writes files through the editor.
//!
//! This module is the connection and the messages; the Agent tool window
//! ([`crate::agent_panel`]) shows them.

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::io::{BufRead as _, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::time::Duration;

use anyhow::{Context as _, Result, anyhow};
use serde::Deserialize;
use serde_json::{Value, json};

/// The protocol version Devixar speaks.
pub const PROTOCOL_VERSION: u64 = 1;

/// The agent needs a sign-in first (from `session/new`).
pub const AUTH_REQUIRED: i64 = -32000;
const METHOD_NOT_FOUND: i64 = -32601;
pub const INVALID_PARAMS: i64 = -32602;
pub const INTERNAL_ERROR: i64 = -32603;
/// A file the agent asked for does not exist.
pub const RESOURCE_NOT_FOUND: i64 = -32002;

/// How many of an agent's last stderr lines are kept, to say why it ended.
const STDERR_LINES: usize = 20;

/// How long an agent has to end after its input closes before it is killed.
const STOP_GRACE: Duration = Duration::from_secs(2);

/// Agents known to speak ACP: name, executable, command that starts it so.
/// Claude Code and Codex need their adapters (npm's
/// `@agentclientprotocol/claude-agent-acp` and `@agentclientprotocol/codex-acp`):
/// an adapter installed is used, else npx runs it where Claude Code or Codex
/// is installed. The first entry of a name that is found wins.
pub const KNOWN: &[(&str, &str, &str)] = &[
    ("Antigravity", "agy", "agy acp"),
    ("Gemini CLI", "gemini", "gemini --acp"),
    ("Claude Code", "claude-agent-acp", "claude-agent-acp"),
    ("Claude Code", "claude-code-acp", "claude-code-acp"),
    (
        "Claude Code",
        "claude",
        "npx -y @agentclientprotocol/claude-agent-acp",
    ),
    ("Codex", "codex-acp", "codex-acp"),
    ("Codex", "codex", "npx -y @agentclientprotocol/codex-acp"),
    ("OpenCode", "opencode", "opencode acp"),
    ("Kimi Code", "kimi", "kimi acp"),
    ("Mistral Vibe", "vibe-acp", "vibe-acp"),
    ("Lumo Code", "lumo", "lumo acp"),
];

/// An agent Devixar can start.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AgentDef {
    pub name: String,
    pub command: String,
}

/// The agents to offer: the known ones found on this computer, Devixar's
/// own for each AI provider ([`crate::builtin_agent`]), then those from
/// settings.toml's `[acp_agents]` (one there with another's name takes its
/// place).
pub fn agents(settings: &crate::settings::Settings) -> Vec<AgentDef> {
    let providers: Vec<String> = crate::ai_providers::providers(settings)
        .into_iter()
        .map(|p| p.name)
        .collect();
    agents_with(&settings.acp_agents, &providers, |executable| {
        crate::languages::which(executable).is_some()
    })
}

/// The command that starts Devixar's own agent for `provider`.
fn builtin_command(provider: &str) -> String {
    let exe = std::env::current_exe()
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_else(|_| crate::APP_NAME.to_string());
    format!("\"{exe}\" {} \"{provider}\"", crate::builtin_agent::ARG)
}

fn agents_with(
    custom: &BTreeMap<String, String>,
    providers: &[String],
    found: impl Fn(&str) -> bool,
) -> Vec<AgentDef> {
    let mut list: Vec<AgentDef> = Vec::new();
    for (name, executable, command) in KNOWN {
        if custom.contains_key(*name) || list.iter().any(|a| a.name == *name) {
            continue;
        }
        // The command's own program must be there too: npx for an adapter
        // that is not installed.
        let program = crate::platform::split_words(command)
            .into_iter()
            .next()
            .unwrap_or_default();
        if found(executable) && found(&program) {
            list.push(AgentDef {
                name: name.to_string(),
                command: command.to_string(),
            });
        }
    }
    for provider in providers {
        let name = crate::builtin_agent::agent_name(provider);
        if !custom.contains_key(&name) && !list.iter().any(|a| a.name == name) {
            list.push(AgentDef {
                name,
                command: builtin_command(provider),
            });
        }
    }
    for (name, command) in custom {
        if !command.trim().is_empty() {
            list.push(AgentDef {
                name: name.clone(),
                command: command.clone(),
            });
        }
    }
    list
}

// ------------------------------------------------------------ connection

type Pending = Arc<Mutex<HashMap<i64, smol::channel::Sender<Result<Value>>>>>;

/// An error the agent answered a request with.
#[derive(Debug, Clone)]
pub struct RpcError {
    pub code: i64,
    pub message: String,
}

impl std::fmt::Display for RpcError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for RpcError {}

impl RpcError {
    fn of(error: &Value) -> Self {
        Self {
            code: error.get("code").and_then(Value::as_i64).unwrap_or(0),
            message: error
                .get("message")
                .and_then(Value::as_str)
                .unwrap_or("The agent reported an error")
                .to_string(),
        }
    }
}

/// Whether `err` is the agent asking for a sign-in.
pub fn needs_auth(err: &anyhow::Error) -> bool {
    err.downcast_ref::<RpcError>()
        .is_some_and(|e| e.code == AUTH_REQUIRED)
}

/// What reaches Devixar from the agent besides answers.
pub enum Incoming {
    Notification {
        method: String,
        params: Value,
    },
    Request(Request),
    /// Its output closed: it ended or crashed.
    Exited,
}

/// A request from the agent, answered through `reply`.
pub struct Request {
    pub method: String,
    pub params: Value,
    pub reply: Reply,
}

/// The answer to one of the agent's requests. Answered once; one dropped
/// unanswered is answered with an error, so the agent never waits forever.
pub struct Reply {
    id: Value,
    out: Option<mpsc::Sender<Vec<u8>>>,
}

impl Reply {
    pub fn result(mut self, result: Value) {
        self.send(json!({ "jsonrpc": "2.0", "id": self.id, "result": result }));
    }

    pub fn error(mut self, code: i64, message: &str) {
        self.send(json!({
            "jsonrpc": "2.0",
            "id": self.id,
            "error": { "code": code, "message": message },
        }));
    }

    fn send(&mut self, message: Value) {
        if let Some(out) = self.out.take() {
            _ = out.send(line_of(&message));
        }
    }
}

impl Drop for Reply {
    fn drop(&mut self) {
        if self.out.is_some() {
            let id = self.id.clone();
            self.send(json!({
                "jsonrpc": "2.0",
                "id": id,
                "error": { "code": INTERNAL_ERROR, "message": "Devixar could not answer" },
            }));
        }
    }
}

fn line_of(message: &Value) -> Vec<u8> {
    // Compact JSON escapes every newline in strings: one message, one line.
    let mut line = serde_json::to_vec(message).unwrap_or_default();
    line.push(b'\n');
    line
}

/// A running agent.
pub struct Connection {
    name: String,
    outgoing: mpsc::Sender<Vec<u8>>,
    next_id: AtomicI64,
    pending: Pending,
    child: Mutex<Option<Child>>,
    stopped: AtomicBool,
    stderr_tail: Arc<Mutex<VecDeque<String>>>,
}

impl Connection {
    /// Starts `agent` in `cwd`.
    pub fn spawn(
        agent: &AgentDef,
        cwd: &Path,
    ) -> Result<(Arc<Self>, smol::channel::Receiver<Incoming>)> {
        let words = crate::platform::split_words(&agent.command);
        let (program, args) = words
            .split_first()
            .ok_or_else(|| anyhow!("{}: the command is empty", agent.name))?;
        let path =
            crate::languages::which(program).ok_or_else(|| anyhow!("{program} was not found"))?;
        let mut command = Command::new(&path);
        command
            .args(args)
            .current_dir(cwd)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        // An npm agent starts with `#!/usr/bin/env node`: its own folder
        // holds that node when nvm installed it, and a desktop session's
        // PATH may not have it.
        if let Some(dir) = path.parent() {
            let mut dirs = vec![dir.to_path_buf()];
            if let Some(current) = std::env::var_os("PATH") {
                dirs.extend(std::env::split_paths(&current));
            }
            if let Ok(joined) = std::env::join_paths(dirs) {
                command.env("PATH", joined);
            }
        }
        crate::platform::no_console_window(&mut command);
        let mut child = command
            .spawn()
            .with_context(|| format!("starting {}", agent.command))?;
        let stdin = child.stdin.take().ok_or_else(|| anyhow!("no stdin"))?;
        let stdout = child.stdout.take().ok_or_else(|| anyhow!("no stdout"))?;
        let stderr = child.stderr.take().ok_or_else(|| anyhow!("no stderr"))?;
        let (connection, incoming) = Self::over(&agent.name, stdout, stdin)?;
        *connection.child.lock().unwrap() = Some(child);
        let tail = connection.stderr_tail.clone();
        let name = agent.name.clone();
        std::thread::Builder::new()
            .name(format!("acp-stderr-{name}"))
            .spawn(move || {
                for line in BufReader::new(stderr).lines().map_while(Result::ok) {
                    log::debug!("[{name}] {line}");
                    let mut tail = tail.lock().unwrap();
                    tail.push_back(line);
                    if tail.len() > STDERR_LINES {
                        tail.pop_front();
                    }
                }
            })?;
        Ok((connection, incoming))
    }

    /// A connection over `reader` and `writer`: an agent's output and input.
    pub fn over(
        name: &str,
        reader: impl Read + Send + 'static,
        mut writer: impl Write + Send + 'static,
    ) -> Result<(Arc<Self>, smol::channel::Receiver<Incoming>)> {
        let (out_tx, out_rx) = mpsc::channel::<Vec<u8>>();
        std::thread::Builder::new()
            .name(format!("acp-write-{name}"))
            .spawn(move || {
                for line in out_rx {
                    // No message is empty: `stop` asks for the input to close.
                    if line.is_empty() || writer.write_all(&line).is_err() {
                        break;
                    }
                    _ = writer.flush();
                }
            })?;
        let pending: Pending = Arc::default();
        let (in_tx, in_rx) = smol::channel::unbounded();
        {
            let pending = pending.clone();
            let out = out_tx.clone();
            let name = name.to_string();
            std::thread::Builder::new()
                .name(format!("acp-read-{name}"))
                .spawn(move || {
                    let mut reader = BufReader::new(reader);
                    let mut line = String::new();
                    loop {
                        line.clear();
                        match reader.read_line(&mut line) {
                            Ok(0) | Err(_) => break,
                            Ok(_) => {}
                        }
                        let text = line.trim();
                        if text.is_empty() {
                            continue;
                        }
                        match serde_json::from_str::<Value>(text) {
                            Ok(message) => dispatch(message, &pending, &in_tx, &out),
                            // Some agents print a banner before they start.
                            Err(_) => log::debug!("[{name}] not ACP: {text}"),
                        }
                    }
                    for (_, tx) in pending.lock().unwrap().drain() {
                        _ = tx.try_send(Err(anyhow!("the agent ended")));
                    }
                    _ = in_tx.try_send(Incoming::Exited);
                })?;
        }
        Ok((
            Arc::new(Self {
                name: name.to_string(),
                outgoing: out_tx,
                next_id: AtomicI64::new(1),
                pending,
                child: Mutex::new(None),
                stopped: AtomicBool::new(false),
                stderr_tail: Arc::default(),
            }),
            in_rx,
        ))
    }

    /// Sends a request; its answer arrives on the returned future.
    pub fn request(
        &self,
        method: &str,
        params: Value,
    ) -> impl Future<Output = Result<Value>> + use<> {
        let id = self.next_id.fetch_add(1, Ordering::SeqCst);
        let (tx, rx) = smol::channel::bounded(1);
        self.pending.lock().unwrap().insert(id, tx);
        let sent = self.send(&json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": method,
            "params": params,
        }));
        if sent.is_err() {
            self.pending.lock().unwrap().remove(&id);
        }
        async move {
            sent?;
            rx.recv().await.map_err(|_| anyhow!("no answer"))?
        }
    }

    pub fn notify(&self, method: &str, params: Value) {
        _ = self.send(&json!({ "jsonrpc": "2.0", "method": method, "params": params }));
    }

    fn send(&self, message: &Value) -> Result<()> {
        if self.stopped.load(Ordering::SeqCst) {
            return Err(anyhow!("{} is not running", self.name));
        }
        self.outgoing
            .send(line_of(message))
            .map_err(|_| anyhow!("{} is not running", self.name))
    }

    /// The agent's last words on stderr, for saying why it ended.
    pub fn stderr_tail(&self) -> String {
        let tail = self.stderr_tail.lock().unwrap();
        tail.iter().cloned().collect::<Vec<_>>().join("\n")
    }

    /// Closes the agent's input, as the protocol ends a connection, and
    /// kills it if it is still there a moment later.
    pub fn stop(&self) {
        if self.stopped.swap(true, Ordering::SeqCst) {
            return;
        }
        _ = self.outgoing.send(Vec::new());
        if let Some(mut child) = self.child.lock().unwrap().take() {
            _ = std::thread::Builder::new()
                .name(format!("acp-stop-{}", self.name))
                .spawn(move || {
                    let deadline = std::time::Instant::now() + STOP_GRACE;
                    while std::time::Instant::now() < deadline {
                        if let Ok(Some(_)) = child.try_wait() {
                            return;
                        }
                        std::thread::sleep(Duration::from_millis(50));
                    }
                    _ = child.kill();
                    _ = child.wait();
                });
        }
    }
}

impl Drop for Connection {
    fn drop(&mut self) {
        self.stop();
    }
}

fn dispatch(
    message: Value,
    pending: &Pending,
    incoming: &smol::channel::Sender<Incoming>,
    out: &mpsc::Sender<Vec<u8>>,
) {
    let method = message
        .get("method")
        .and_then(Value::as_str)
        .map(str::to_string);
    let id = message.get("id").filter(|id| !id.is_null()).cloned();
    let params = || message.get("params").cloned().unwrap_or(Value::Null);
    match (method, id) {
        (Some(method), Some(id)) => {
            let request = Request {
                method,
                params: params(),
                reply: Reply {
                    id,
                    out: Some(out.clone()),
                },
            };
            if let Err(err) = incoming.try_send(Incoming::Request(request)) {
                // Nobody listens any more: the reply answers with an error
                // as it drops.
                drop(err);
            }
        }
        (Some(method), None) => {
            _ = incoming.try_send(Incoming::Notification {
                method,
                params: params(),
            });
        }
        (None, Some(id)) => {
            let id = id
                .as_i64()
                .or_else(|| id.as_str().and_then(|s| s.parse().ok()));
            let Some(id) = id else { return };
            if let Some(tx) = pending.lock().unwrap().remove(&id) {
                let result = match message.get("error") {
                    Some(error) => Err(anyhow::Error::new(RpcError::of(error))),
                    None => Ok(message.get("result").cloned().unwrap_or(Value::Null)),
                };
                _ = tx.try_send(result);
            }
        }
        (None, None) => {}
    }
}

/// Answers a request Devixar does not handle.
pub fn unknown_method(request: Request) {
    let message = format!("Devixar does not handle {}", request.method);
    request.reply.error(METHOD_NOT_FOUND, &message);
}

// ------------------------------------------------------------- messages

/// What Devixar tells the agent it can do, in `initialize`: read and write
/// files (through the editor, so open files' unsaved text counts), and show
/// on/off settings as switches (without it, agents send them as On/Off
/// selects). It runs commands itself.
pub fn initialize_params() -> Value {
    json!({
        "protocolVersion": PROTOCOL_VERSION,
        "clientCapabilities": {
            "fs": { "readTextFile": true, "writeTextFile": true },
            "terminal": false,
            "session": { "configOptions": { "boolean": {} } },
        },
        "clientInfo": {
            "name": crate::APP_NAME,
            "title": crate::APP_TITLE,
            "version": crate::VERSION,
        },
    })
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Initialized {
    pub protocol_version: u64,
    pub agent_capabilities: AgentCapabilities,
    pub agent_info: Option<AgentInfo>,
    pub auth_methods: Vec<AuthMethod>,
    #[serde(rename = "_meta")]
    pub meta: Value,
}

/// The method that adds a message to the turn the agent is working on, so
/// it reads it before the turn ends. Not in the protocol yet: the agents
/// that take it say so in `initialize`, under `_meta.steering.supported`
/// (Claude's adapter does).
pub const STEER_METHOD: &str = "_session/steering";

impl Initialized {
    /// The agent takes messages during its turn ([`STEER_METHOD`]).
    pub fn steering(&self) -> bool {
        self.meta["steering"]["supported"].as_bool() == Some(true)
    }
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct AgentCapabilities {
    pub load_session: bool,
    pub prompt_capabilities: PromptCapabilities,
    pub session_capabilities: SessionCapabilities,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct SessionCapabilities {
    /// Present when the agent answers `session/list`.
    pub list: Option<Value>,
}

/// An earlier session, from `session/list`.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct SessionInfo {
    pub session_id: String,
    pub cwd: String,
    pub title: Option<String>,
    /// ISO 8601.
    pub updated_at: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct PromptCapabilities {
    pub image: bool,
    pub embedded_context: bool,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct AgentInfo {
    pub name: String,
    pub title: Option<String>,
    pub version: String,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct AuthMethod {
    pub id: String,
    pub name: String,
    pub description: Option<String>,
    /// "agent" (the default): `authenticate` signs in. "terminal": the
    /// agent's own command signs in, run in a terminal.
    #[serde(rename = "type")]
    pub kind: Option<String>,
    pub args: Vec<String>,
}

/// A new session, or a loaded one: its id and what can be chosen in it.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct SessionSetup {
    pub session_id: String,
    pub modes: Option<Modes>,
    pub config_options: Vec<ConfigOption>,
    /// Not in the protocol's stable part; some agents send it besides a
    /// "model" config option, older ones instead of one.
    pub models: Option<Models>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Modes {
    pub current_mode_id: String,
    pub available_modes: Vec<Mode>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Mode {
    pub id: String,
    pub name: String,
    pub description: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Models {
    pub current_model_id: String,
    pub available_models: Vec<Model>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Model {
    pub model_id: String,
    pub name: String,
}

/// A setting of the session the agent offers: its model, mode, thinking
/// level, … A select's choices, or a switch.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ConfigOption {
    pub id: String,
    pub name: String,
    pub description: Option<String>,
    pub category: Option<String>,
    #[serde(rename = "type")]
    pub kind: String,
    pub current_value: Value,
    #[serde(deserialize_with = "choices")]
    pub options: Vec<Choice>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Choice {
    pub value: String,
    pub name: String,
    pub description: Option<String>,
}

/// A select's choices, with groups flattened.
fn choices<'de, D: serde::Deserializer<'de>>(de: D) -> Result<Vec<Choice>, D::Error> {
    let items = Vec::<Value>::deserialize(de)?;
    let mut out = Vec::new();
    for item in items {
        match item.get("options") {
            Some(group) => {
                if let Ok(group) = serde_json::from_value::<Vec<Choice>>(group.clone()) {
                    out.extend(group);
                }
            }
            None => {
                if let Ok(choice) = serde_json::from_value::<Choice>(item) {
                    out.push(choice);
                }
            }
        }
    }
    Ok(out)
}

/// A piece of a message: text, or something shown as its name.
pub fn content_text(block: &Value) -> String {
    let str_of = |key: &str| block.get(key).and_then(Value::as_str).unwrap_or("");
    match str_of("type") {
        "text" => str_of("text").to_string(),
        "resource_link" => {
            let name = str_of("name");
            let uri = str_of("uri");
            if name.is_empty() {
                format!("<{uri}>")
            } else {
                format!("[{name}]({uri})")
            }
        }
        "resource" => {
            let resource = block.get("resource");
            let uri = resource
                .and_then(|r| r.get("uri"))
                .and_then(Value::as_str)
                .unwrap_or("");
            format!("<{uri}>")
        }
        "image" => "*(image)*".to_string(),
        "audio" => "*(audio)*".to_string(),
        _ => String::new(),
    }
}

/// One `session/update`.
#[derive(Clone, Debug)]
pub enum Update {
    UserChunk(String),
    AgentChunk(String),
    ThoughtChunk(String),
    ToolCall(ToolCall),
    ToolCallChange(ToolCallPatch),
    Plan(Vec<PlanEntry>),
    Commands(Vec<SlashCommand>),
    Mode(String),
    ConfigOptions(Vec<ConfigOption>),
    Usage {
        used: u64,
        size: u64,
    },
    /// One Devixar does not show.
    Other,
}

impl Update {
    /// The session it is for and the update, from the notification's params.
    pub fn parse(params: &Value) -> Option<(String, Update)> {
        let session = params.get("sessionId")?.as_str()?.to_string();
        let update = params.get("update")?;
        let text = || update.get("content").map(content_text).unwrap_or_default();
        let parsed = match update.get("sessionUpdate")?.as_str()? {
            "user_message_chunk" => Update::UserChunk(text()),
            "agent_message_chunk" => Update::AgentChunk(text()),
            "agent_thought_chunk" => Update::ThoughtChunk(text()),
            "tool_call" => Update::ToolCall(ToolCall::from_patch(
                serde_json::from_value(update.clone()).ok()?,
            )),
            "tool_call_update" => {
                Update::ToolCallChange(serde_json::from_value(update.clone()).ok()?)
            }
            "plan" => Update::Plan(
                serde_json::from_value(update.get("entries")?.clone()).unwrap_or_default(),
            ),
            "available_commands_update" => Update::Commands(
                serde_json::from_value(update.get("availableCommands")?.clone())
                    .unwrap_or_default(),
            ),
            "current_mode_update" => {
                Update::Mode(update.get("currentModeId")?.as_str()?.to_string())
            }
            "config_option_update" => Update::ConfigOptions(
                serde_json::from_value(update.get("configOptions")?.clone()).unwrap_or_default(),
            ),
            "usage_update" => Update::Usage {
                used: update.get("used")?.as_u64()?,
                size: update.get("size")?.as_u64()?,
            },
            _ => Update::Other,
        };
        Some((session, parsed))
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ToolStatus {
    #[default]
    Pending,
    InProgress,
    Completed,
    Failed,
}

/// What a tool call shows: text, a change to a file, a terminal.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ToolContent {
    Content {
        #[serde(deserialize_with = "block_text")]
        content: String,
    },
    Diff {
        path: PathBuf,
        #[serde(default, rename = "oldText")]
        old_text: Option<String>,
        #[serde(rename = "newText")]
        new_text: String,
    },
    Terminal {
        #[serde(rename = "terminalId")]
        terminal_id: String,
    },
    #[serde(other)]
    Other,
}

fn block_text<'de, D: serde::Deserializer<'de>>(de: D) -> Result<String, D::Error> {
    Ok(content_text(&Value::deserialize(de)?))
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Location {
    pub path: PathBuf,
    #[serde(default)]
    pub line: Option<u32>,
}

/// A tool call: what the agent does or wants to do.
#[derive(Clone, Debug, Default)]
pub struct ToolCall {
    pub id: String,
    pub title: String,
    /// read, edit, delete, move, search, execute, think, fetch, switch_mode,
    /// other.
    pub kind: String,
    pub status: ToolStatus,
    pub content: Vec<ToolContent>,
    pub locations: Vec<Location>,
    pub raw_input: Option<Value>,
    pub raw_output: Option<Value>,
}

/// A change to a tool call: only what it names changes.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ToolCallPatch {
    pub tool_call_id: String,
    pub title: Option<String>,
    pub kind: Option<String>,
    pub status: Option<ToolStatus>,
    #[serde(deserialize_with = "tool_contents")]
    pub content: Option<Vec<ToolContent>>,
    pub locations: Option<Vec<Location>>,
    pub raw_input: Option<Value>,
    pub raw_output: Option<Value>,
}

/// Tool call content, leaving out pieces that do not parse.
fn tool_contents<'de, D: serde::Deserializer<'de>>(
    de: D,
) -> Result<Option<Vec<ToolContent>>, D::Error> {
    let items = Option::<Vec<Value>>::deserialize(de)?;
    Ok(items.map(|items| {
        items
            .into_iter()
            .filter_map(|item| serde_json::from_value(item).ok())
            .collect()
    }))
}

impl ToolCall {
    pub fn from_patch(patch: ToolCallPatch) -> Self {
        let mut call = ToolCall {
            id: patch.tool_call_id.clone(),
            kind: "other".into(),
            ..Default::default()
        };
        call.apply(patch);
        call
    }

    pub fn apply(&mut self, patch: ToolCallPatch) {
        if let Some(title) = patch.title {
            self.title = title;
        }
        if let Some(kind) = patch.kind {
            self.kind = kind;
        }
        if let Some(status) = patch.status {
            self.status = status;
        }
        if let Some(content) = patch.content {
            self.content = content;
        }
        if let Some(locations) = patch.locations {
            self.locations = locations;
        }
        if patch.raw_input.is_some() {
            self.raw_input = patch.raw_input;
        }
        if patch.raw_output.is_some() {
            self.raw_output = patch.raw_output;
        }
    }

    /// The changes to files it carries.
    pub fn diffs(&self) -> impl Iterator<Item = (&Path, Option<&str>, &str)> {
        self.content.iter().filter_map(|c| match c {
            ToolContent::Diff {
                path,
                old_text,
                new_text,
            } => Some((path.as_path(), old_text.as_deref(), new_text.as_str())),
            _ => None,
        })
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct PlanEntry {
    pub content: String,
    /// high, medium, low.
    pub priority: String,
    /// pending, in_progress, completed.
    pub status: String,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct SlashCommand {
    pub name: String,
    pub description: String,
}

/// The agent asks before it does something: `session/request_permission`.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct PermissionRequest {
    pub session_id: String,
    pub tool_call: ToolCallPatch,
    pub options: Vec<PermissionOption>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct PermissionOption {
    pub option_id: String,
    pub name: String,
    /// allow_once, allow_always, reject_once, reject_always.
    pub kind: String,
}

impl PermissionOption {
    pub fn allows(&self) -> bool {
        self.kind.starts_with("allow")
    }
}

/// The answer to a permission request: the option picked, or none
/// (`None`) when the turn was cancelled.
pub fn permission_outcome(option_id: Option<&str>) -> Value {
    match option_id {
        Some(id) => json!({ "outcome": { "outcome": "selected", "optionId": id } }),
        None => json!({ "outcome": { "outcome": "cancelled" } }),
    }
}

/// `fs/read_text_file`'s `line` (1-based) and `limit`, applied to `text`.
pub fn lines_of(text: &str, line: Option<u64>, limit: Option<u64>) -> String {
    if line.is_none() && limit.is_none() {
        return text.to_string();
    }
    let skip = line.unwrap_or(1).saturating_sub(1) as usize;
    let take = limit.map_or(usize::MAX, |l| l as usize);
    text.split_inclusive('\n').skip(skip).take(take).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn offers_the_agents_found_then_your_own() {
        let custom = BTreeMap::from([
            ("Gemini CLI".to_string(), "gemini --acp -m pro".to_string()),
            ("Mine".to_string(), "my-agent --acp".to_string()),
            ("Empty".to_string(), " ".to_string()),
        ]);
        let found = |exe: &str| matches!(exe, "agy" | "gemini" | "claude-code-acp" | "codex");
        let list = agents_with(&custom, &[], found);
        let names: Vec<(&str, &str)> = list
            .iter()
            .map(|a| (a.name.as_str(), a.command.as_str()))
            .collect();
        assert_eq!(
            names,
            [
                ("Antigravity", "agy acp"),
                ("Claude Code", "claude-code-acp"),
                ("Gemini CLI", "gemini --acp -m pro"),
                ("Mine", "my-agent --acp"),
            ],
            "Codex without its adapter needs npx"
        );
    }

    #[test]
    fn runs_an_adapter_with_npx_where_it_is_not_installed() {
        let found = |exe: &str| matches!(exe, "claude" | "claude-agent-acp" | "codex" | "npx");
        let list = agents_with(&BTreeMap::new(), &[], found);
        let names: Vec<(&str, &str)> = list
            .iter()
            .map(|a| (a.name.as_str(), a.command.as_str()))
            .collect();
        assert_eq!(
            names,
            [
                ("Claude Code", "claude-agent-acp"),
                ("Codex", "npx -y @agentclientprotocol/codex-acp"),
            ]
        );
    }

    #[test]
    fn reads_session_updates() {
        let parse = |update: Value| {
            Update::parse(&json!({ "sessionId": "s", "update": update }))
                .map(|(session, update)| {
                    assert_eq!(session, "s");
                    update
                })
                .unwrap()
        };
        let chunk = parse(json!({
            "sessionUpdate": "agent_message_chunk",
            "content": { "type": "text", "text": "Hello" },
        }));
        assert!(matches!(chunk, Update::AgentChunk(text) if text == "Hello"));

        let call = parse(json!({
            "sessionUpdate": "tool_call",
            "toolCallId": "t1",
            "title": "Edit main.rs",
            "kind": "edit",
            "status": "pending",
            "content": [
                { "type": "diff", "path": "/w/main.rs", "oldText": "a\n", "newText": "b\n" },
                { "type": "content", "content": { "type": "text", "text": "why" } },
                { "type": "something_new" },
            ],
            "locations": [{ "path": "/w/main.rs", "line": 3 }],
        }));
        let Update::ToolCall(mut call) = call else {
            panic!("not a tool call")
        };
        assert_eq!(
            (call.title.as_str(), call.kind.as_str()),
            ("Edit main.rs", "edit")
        );
        assert_eq!(
            call.diffs().collect::<Vec<_>>(),
            [(Path::new("/w/main.rs"), Some("a\n"), "b\n")]
        );
        assert_eq!(
            call.content[1],
            ToolContent::Content {
                content: "why".into()
            }
        );
        assert_eq!(call.content[2], ToolContent::Other);
        assert_eq!(call.locations[0].line, Some(3));

        let Update::ToolCallChange(patch) = parse(json!({
            "sessionUpdate": "tool_call_update",
            "toolCallId": "t1",
            "status": "completed",
        })) else {
            panic!("not an update")
        };
        call.apply(patch);
        assert_eq!(call.status, ToolStatus::Completed);
        assert_eq!(call.title, "Edit main.rs");
        assert_eq!(call.content.len(), 3);

        // As Antigravity sends them.
        let commands = parse(json!({
            "sessionUpdate": "available_commands_update",
            "availableCommands": [{ "name": "goal", "description": "Run until done." }],
        }));
        assert!(matches!(commands, Update::Commands(c) if c[0].name == "goal"));
        let usage = parse(json!({ "sessionUpdate": "usage_update", "used": 0, "size": 1048576 }));
        assert!(matches!(
            usage,
            Update::Usage {
                used: 0,
                size: 1048576
            }
        ));
        assert!(matches!(
            parse(json!({ "sessionUpdate": "brand_new" })),
            Update::Other
        ));
    }

    #[test]
    fn reads_what_a_session_offers() {
        // Antigravity's answer to session/new, shortened.
        let setup: SessionSetup = serde_json::from_value(json!({
            "sessionId": "1b9d",
            "models": {
                "availableModels": [{ "modelId": "g-high", "name": "G (High)" }],
                "currentModelId": "g-high",
            },
            "modes": {
                "currentModeId": "default",
                "availableModes": [{ "id": "default", "name": "Default" }, { "id": "plan", "name": "Plan" }],
            },
            "configOptions": [
                {
                    "id": "model", "name": "Model", "category": "model", "type": "select",
                    "currentValue": "g",
                    "options": [{ "value": "g", "name": "G" }],
                },
                {
                    "id": "effort", "name": "Effort", "type": "select", "currentValue": "low",
                    "options": [{ "group": "fast", "name": "Fast", "options": [{ "value": "low", "name": "Low" }] }],
                },
            ],
        }))
        .unwrap();
        assert_eq!(setup.session_id, "1b9d");
        assert_eq!(setup.modes.unwrap().available_modes.len(), 2);
        assert_eq!(setup.models.unwrap().current_model_id, "g-high");
        assert_eq!(setup.config_options[0].current_value, "g");
        assert_eq!(setup.config_options[1].options[0].value, "low");
    }

    #[test]
    fn reads_permission_requests() {
        let request: PermissionRequest = serde_json::from_value(json!({
            "sessionId": "s",
            "toolCall": { "toolCallId": "t1", "title": "Run cargo test" },
            "options": [
                { "optionId": "a", "name": "Allow", "kind": "allow_once" },
                { "optionId": "r", "name": "Reject", "kind": "reject_once" },
            ],
        }))
        .unwrap();
        assert_eq!(request.tool_call.tool_call_id, "t1");
        assert!(request.options[0].allows() && !request.options[1].allows());
        assert_eq!(
            permission_outcome(Some("a")),
            json!({ "outcome": { "outcome": "selected", "optionId": "a" } })
        );
        assert_eq!(
            permission_outcome(None),
            json!({ "outcome": { "outcome": "cancelled" } })
        );
    }

    #[test]
    fn reads_parts_of_files() {
        let text = "one\ntwo\nthree\nfour";
        assert_eq!(lines_of(text, None, None), text);
        assert_eq!(lines_of(text, Some(2), Some(2)), "two\nthree\n");
        assert_eq!(lines_of(text, Some(3), None), "three\nfour");
        assert_eq!(lines_of(text, Some(9), None), "");
    }

    /// Devixar and an agent over pipes: requests both ways, answers,
    /// notifications, and the end.
    #[test]
    fn talks_to_an_agent() {
        let (agent_reads, devixar_writes) = std::io::pipe().unwrap();
        let (devixar_reads, mut agent_writes) = std::io::pipe().unwrap();
        let (connection, incoming) =
            Connection::over("test", devixar_reads, devixar_writes).unwrap();
        let mut agent_in = BufReader::new(agent_reads);
        let mut read = move || {
            let mut line = String::new();
            agent_in.read_line(&mut line).unwrap();
            serde_json::from_str::<Value>(&line).unwrap()
        };

        // Devixar asks; the agent answers.
        let answer = connection.request("initialize", initialize_params());
        let asked = read();
        assert_eq!(asked["method"], "initialize");
        assert_eq!(
            asked["params"]["clientCapabilities"]["fs"]["writeTextFile"],
            true
        );
        // `{}`, not `true`: the protocol's form for "switches are shown".
        assert_eq!(
            asked["params"]["clientCapabilities"]["session"]["configOptions"]["boolean"],
            json!({})
        );
        writeln!(
            agent_writes,
            "{}",
            json!({ "jsonrpc": "2.0", "id": asked["id"], "result": { "protocolVersion": 1 } })
        )
        .unwrap();
        let answer = smol::block_on(answer).unwrap();
        let init: Initialized = serde_json::from_value(answer).unwrap();
        assert_eq!(init.protocol_version, 1);
        assert!(!init.steering());
        let steers: Initialized = serde_json::from_value(json!({
            "protocolVersion": 1,
            "_meta": { "steering": { "supported": true } },
        }))
        .unwrap();
        assert!(steers.steering());

        // An error answer keeps its code.
        let failed = connection.request("session/new", json!({}));
        let asked = read();
        writeln!(
            agent_writes,
            "{}",
            json!({ "jsonrpc": "2.0", "id": asked["id"], "error": { "code": -32000, "message": "Sign in" } })
        )
        .unwrap();
        assert!(needs_auth(&smol::block_on(failed).unwrap_err()));

        // A banner line is skipped; a notification and a request arrive.
        writeln!(agent_writes, "Starting up…").unwrap();
        writeln!(
            agent_writes,
            "{}",
            json!({ "jsonrpc": "2.0", "method": "session/update", "params": { "sessionId": "s" } })
        )
        .unwrap();
        writeln!(
            agent_writes,
            "{}",
            json!({ "jsonrpc": "2.0", "id": "r1", "method": "fs/read_text_file", "params": { "path": "/a" } })
        )
        .unwrap();
        let Ok(Incoming::Notification { method, .. }) = incoming.recv_blocking() else {
            panic!("no notification")
        };
        assert_eq!(method, "session/update");
        let Ok(Incoming::Request(request)) = incoming.recv_blocking() else {
            panic!("no request")
        };
        assert_eq!(request.method, "fs/read_text_file");
        request.reply.result(json!({ "content": "text" }));
        assert_eq!(
            read(),
            json!({ "jsonrpc": "2.0", "id": "r1", "result": { "content": "text" } })
        );

        // One dropped unanswered is answered with an error.
        writeln!(
            agent_writes,
            "{}",
            json!({ "jsonrpc": "2.0", "id": 7, "method": "fs/write_text_file", "params": {} })
        )
        .unwrap();
        let Ok(Incoming::Request(request)) = incoming.recv_blocking() else {
            panic!("no request")
        };
        drop(request);
        let answer = read();
        assert_eq!(answer["id"], 7);
        assert_eq!(answer["error"]["code"], INTERNAL_ERROR);

        // The agent ends: a request still waiting fails, and Devixar hears.
        let waiting = connection.request("session/prompt", json!({}));
        _ = read();
        drop(agent_writes);
        assert!(smol::block_on(waiting).is_err());
        assert!(matches!(incoming.recv_blocking(), Ok(Incoming::Exited)));
    }
}
