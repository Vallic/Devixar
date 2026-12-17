//! Devixar's own coding agent, on two fronts:
//!
//! - `devixar --acp-agent NAME` speaks the Agent Client Protocol on its
//!   input and output, as the agents of
//!   [`crate::acp`] do, and works with a model of the provider NAME
//!   ([`crate::ai_providers`]): Hetzner's Inference API, OpenRouter, Ollama,
//!   any service with an OpenAI-compatible API. The Agent tool window starts
//!   it like any other agent, so asking before it acts, diffs over the editor,
//!   the model and mode under the input box and the context in use all work
//!   as they do there; any other editor that speaks ACP can start it too.
//! - `devixar --chat NAME [--yes]` is the same agent as a terminal chat:
//!   type a prompt, watch it think, let it run the same tools, answer its
//!   questions where they come up (all allowed with --yes). It chats about
//!   the folder it is started in.
//!
//! The agent's tools: read_file, list_files and search to look; edit_file
//! and write_file to change files, through the editor, which shows the
//! change and asks first; run_command to run a shell command in the project
//! folder, after asking. Files outside the project folder are refused.
//!
//! The `[[mcp_servers]]` of settings.toml (such as the memory server)
//! are started with the session and their tools are offered to the model
//! as `server__tool` ([`crate::mcp`]).
//!
//! Conversations are saved after each prompt, by project, in Devixar's
//! data folder ([`store`]), and can be resumed: `session/list` and
//! `session/load` over ACP, `--resume ID` and `--continue` in the chat.

use std::collections::{HashMap, HashSet};
use std::io::{BufRead, Read as _, Write};
use std::path::{Component, Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

use anyhow::{Context as _, Result, anyhow};
use serde_json::{Value, json};

use crate::ai_providers::{self, AiProvider, Delta, ToolRequest};

mod chat;
pub(crate) mod store;

/// The argument that starts Devixar as this agent over ACP.
pub const ARG: &str = "--acp-agent";
/// The argument that starts it as a terminal chat.
pub const CHAT_ARG: &str = "--chat";
/// With [`CHAT_ARG`]: resume the saved conversation of this id.
pub const RESUME_ARG: &str = "--resume";
/// With [`CHAT_ARG`]: resume the project's latest conversation.
pub const CONTINUE_ARG: &str = "--continue";

/// Which saved conversation a chat resumes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Resume {
    Id(String),
    Latest,
}

/// How many model calls one prompt may take, unless settings.toml's
/// `agent_max_steps` says otherwise.
pub const DEFAULT_MAX_STEPS: usize = 200;

/// Set by `--acp-agent` and `--chat`: the user's setup counts. The limit
/// of model calls is read from settings.toml at each prompt, so a change
/// in Settings applies to the conversations open; the user's own
/// AGENTS.md and the extensions' `agent` hooks add to the instructions.
/// Tests have none of them.
static USER_SETUP: AtomicBool = AtomicBool::new(false);

/// Rounds of the same tool calls with the same results, one after the
/// other, that end a turn: the model learns nothing new from them and
/// would go round until the limit of model calls.
const REPEATS: usize = 3;
/// Said to the user when [`REPEATS`] ends a turn.
pub(crate) const REPEATED: &str = "Stopped: the model made the same call three times in a row and \
                                   got the same result each time. Say how to go on.";
/// Added to the last result for the model, should it be asked to go on.
const REPEATED_NOTE: &str = "Devixar stopped the turn here: this call gave the same result three \
                             times in a row. Do something else, or ask the user.";

/// The model calls one prompt may take now; 0 in settings: no limit.
fn max_steps() -> usize {
    let steps = if USER_SETUP.load(Ordering::Relaxed) {
        crate::settings::Settings::load().agent_max_steps
    } else {
        DEFAULT_MAX_STEPS
    };
    if steps == 0 { usize::MAX } else { steps }
}
/// The most of a file read_file returns at once.
const READ_LINES: usize = 2000;
const READ_BYTES: usize = 256 * 1024;
/// The most of a command's output the model is given.
const OUTPUT_CHARS: usize = 30_000;
const LIST_ENTRIES: usize = 400;
const SEARCH_MATCHES: usize = 200;
/// From this share of the context window on, old tool output is dropped.
const TRIM_AT: f64 = 0.75;
/// Tool results kept whole when the context is trimmed.
const KEEP_TOOL_RESULTS: usize = 6;

const METHOD_NOT_FOUND: i64 = -32601;
const INVALID_PARAMS: i64 = -32602;
const INTERNAL_ERROR: i64 = -32603;

/// The agent's name in the Agent tool window, for a provider.
pub fn agent_name(provider: &str) -> String {
    format!("Devixar Agent ({provider})")
}

/// The provider `name` of settings.toml, as `--acp-agent` and `--chat`
/// find it.
fn provider_named(name: &str) -> Result<AiProvider> {
    let settings = crate::settings::Settings::load();
    ai_providers::providers(&settings)
        .into_iter()
        .find(|p| p.name == name)
        .ok_or_else(|| {
            anyhow!("no AI provider named {name:?}: add it to settings.toml under [[ai_providers]]")
        })
}

/// Runs the ACP agent for the provider `name` until its input closes.
pub fn run(name: &str) -> Result<()> {
    let provider = provider_named(name)?;
    USER_SETUP.store(true, Ordering::Relaxed);
    serve(
        provider,
        Some(crate::settings::Settings::load().sandbox),
        Some(settings_sandbox()),
        Some(store::dir()),
        std::io::stdin().lock(),
        Box::new(std::io::stdout()),
    );
    Ok(())
}

/// The same agent as a terminal chat (`devixar --chat NAME [--yes]`),
/// about the folder it is started in: see [`chat`] for the front. With
/// `--yes` nothing is asked; with `resume` a saved conversation goes on.
pub fn chat(name: &str, auto: bool, resume: Option<Resume>) -> Result<()> {
    use std::io::IsTerminal as _;
    let root = std::env::current_dir().context("the folder this was started in")?;
    let settings = crate::settings::Settings::load();
    USER_SETUP.store(true, Ordering::Relaxed);
    let stdout = std::io::stdout().is_terminal();
    let interactive = stdout && std::io::stdin().is_terminal();
    chat::run(
        provider_named(name)?,
        root,
        settings.mcp_servers,
        Some(settings.sandbox),
        Some(settings_sandbox()),
        Some(store::dir()),
        resume,
        Box::new(std::io::BufReader::new(std::io::stdin())),
        Box::new(std::io::stdout()),
        auto,
        stdout,
        interactive,
    )
}

/// Where an agent reads `[sandbox]` again: see [`Agent::reload_sandbox`].
pub(crate) type SandboxSource = Arc<dyn Fn() -> crate::sandbox::SandboxSettings + Send + Sync>;

/// `[sandbox]` of settings.toml, as it is when asked.
fn settings_sandbox() -> SandboxSource {
    Arc::new(|| crate::settings::Settings::load().sandbox)
}

/// Speaks ACP over `input` and `output` until `input` ends.
pub fn serve(
    provider: AiProvider,
    sandbox: Option<crate::sandbox::SandboxSettings>,
    reload_sandbox: Option<SandboxSource>,
    store: Option<PathBuf>,
    input: impl BufRead,
    output: Box<dyn Write + Send>,
) {
    let agent = Arc::new(Agent {
        provider,
        sandbox,
        reload_sandbox,
        out: Mutex::new(output),
        next_id: AtomicI64::new(1),
        pending: Mutex::default(),
        sessions: Mutex::default(),
        fs: Mutex::default(),
        next_session: AtomicU64::new(1),
        mcp: Mutex::new(None),
        chat: None,
        store,
    });
    for line in input.lines() {
        let Ok(line) = line else { break };
        if line.trim().is_empty() {
            continue;
        }
        match serde_json::from_str::<Value>(&line) {
            Ok(message) => agent.receive(message),
            Err(err) => log::warn!("not JSON from the client: {err}"),
        }
    }
    // Requests still waiting for the client get an error.
    agent.pending.lock().unwrap().clear();
}

/// The client's answer to a request: its result, or its error's code and
/// message.
type Answered = Result<Value, (i64, String)>;

/// What the client lets the agent do with files.
#[derive(Clone, Copy, Default)]
struct ClientFs {
    read: bool,
    write: bool,
}

struct Agent {
    provider: AiProvider,
    out: Mutex<Box<dyn Write + Send>>,
    next_id: AtomicI64,
    pending: Mutex<HashMap<i64, mpsc::Sender<Answered>>>,
    sessions: Mutex<HashMap<String, Arc<Session>>>,
    fs: Mutex<ClientFs>,
    next_session: AtomicU64,
    /// The MCP servers last started, and what for: `session/new`'s
    /// `mcpServers` over ACP, settings.toml's `[[mcp_servers]]` in the
    /// chat. Sessions asking for the same ones share them.
    mcp: Mutex<Option<StartedMcp>>,
    /// `[sandbox]` of settings.toml: each session makes the sandbox for
    /// its folder. None: no sandbox (tests).
    sandbox: Option<crate::sandbox::SandboxSettings>,
    /// Where `[sandbox]` is read again for each new session and before
    /// each prompt (settings.toml), so a change in Settings applies to the
    /// conversations open too. None: `sandbox` stays.
    reload_sandbox: Option<SandboxSource>,
    /// The terminal chat front (`--chat`): updates are drawn there, and
    /// permission questions answered there. None over ACP.
    chat: Option<chat::ChatFront>,
    /// Where conversations are saved ([`store::dir`]). None: not saved
    /// (tests).
    store: Option<PathBuf>,
}

/// MCP servers started: their defs, the project folder they were started
/// for, and the running pool.
type StartedMcp = (
    Vec<crate::mcp::ServerDef>,
    PathBuf,
    Arc<crate::mcp::Pool>,
    Vec<String>,
);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Mode {
    Ask,
    AutoEdit,
    Plan,
}

impl Mode {
    const ALL: [(Mode, &'static str, &'static str, &'static str); 3] = [
        (
            Mode::Ask,
            "ask",
            "Ask",
            "Reads run freely; edits and commands ask",
        ),
        (
            Mode::AutoEdit,
            "auto-edit",
            "Accept edits",
            "Reads and edits run freely; commands ask",
        ),
        (
            Mode::Plan,
            "plan",
            "Plan",
            "Read-only: edits and commands are refused",
        ),
    ];

    fn id(self) -> &'static str {
        Self::ALL
            .iter()
            .find(|m| m.0 == self)
            .map_or("ask", |m| m.1)
    }

    /// The one after it, for the chat's Shift+Tab.
    fn next(self) -> Mode {
        let at = Self::ALL.iter().position(|m| m.0 == self).unwrap_or(0);
        Self::ALL[(at + 1) % Self::ALL.len()].0
    }

    /// Its name, for the chat's /mode.
    fn name(self) -> &'static str {
        Self::ALL
            .iter()
            .find(|m| m.0 == self)
            .map_or("Ask", |m| m.2)
    }

    fn from_id(id: &str) -> Option<Mode> {
        Self::ALL.iter().find(|m| m.1 == id).map(|m| m.0)
    }
}

struct Session {
    id: String,
    root: PathBuf,
    cancelled: AtomicBool,
    busy: AtomicBool,
    next_tool: AtomicU64,
    state: Mutex<State>,
    /// The MCP servers of settings.toml, and how many of their tools the
    /// model has: the pool guards the processes, this says what a session
    /// (chat or ACP) sees. Another session may have started them already.
    mcp: Arc<crate::mcp::Pool>,
    /// The sandbox for its folder, when settings.toml has one on.
    sandbox: Mutex<Option<crate::sandbox::Sandbox>>,
    /// The `[sandbox]` it was made of, and its system prompt: when
    /// settings.toml's differs, both are made again.
    sandbox_settings: Mutex<Option<crate::sandbox::SandboxSettings>>,
    /// What the user's AGENTS.md and the extensions' `agent` hooks gave
    /// for its system prompt, when it began.
    context: String,
}

impl Session {
    /// What keeps the agent's own reads and edits away from Hidden and
    /// Protected files: the sandbox, or with it off, its lists alone.
    fn lists(&self) -> Option<crate::sandbox::Sandbox> {
        if let Some(sandbox) = self.sandbox.lock().unwrap().clone() {
            return Some(sandbox);
        }
        let settings = self.sandbox_settings.lock().unwrap().clone()?;
        Some(crate::sandbox::Sandbox::new(&settings, &self.root))
    }
}

struct State {
    messages: Vec<Value>,
    /// The first prompt, for the saved conversation's title.
    title: String,
    /// When it began, seconds since 1970.
    created: u64,
    model: String,
    models: Vec<String>,
    mode: Mode,
    /// "Always Allow" for edits.
    edits_allowed: bool,
    /// "Always Allow" for these commands.
    /// Commands answered with Always Allow, and whether they ran in the
    /// sandbox then: that answer does not cover the command outside it.
    commands_allowed: HashSet<(String, bool)>,
    /// Tokens of the last prompt, to know when to trim.
    last_prompt_tokens: u64,
}

/// What a tool gives back to the model, and whether the turn ends there.
struct Outcome {
    text: String,
    stop: Option<&'static str>,
}

impl Outcome {
    fn text(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            stop: None,
        }
    }
}

impl Agent {
    // ------------------------------------------------------- transport

    fn send(&self, message: &Value) {
        let mut line = message.to_string();
        line.push('\n');
        let mut out = self.out.lock().unwrap();
        _ = out.write_all(line.as_bytes());
        _ = out.flush();
    }

    fn respond(&self, id: &Value, result: Value) {
        self.send(&json!({ "jsonrpc": "2.0", "id": id, "result": result }));
    }

    fn respond_error(&self, id: &Value, code: i64, message: impl Into<String>) {
        self.send(&json!({
            "jsonrpc": "2.0",
            "id": id,
            "error": { "code": code, "message": message.into() },
        }));
    }

    fn notify(&self, method: &str, params: Value) {
        self.send(&json!({ "jsonrpc": "2.0", "method": method, "params": params }));
    }

    fn update(&self, session: &str, update: Value) {
        if let Some(front) = &self.chat {
            _ = session;
            front.update(&update);
            return;
        }
        self.notify(
            "session/update",
            json!({ "sessionId": session, "update": update }),
        );
    }

    /// Asks the client and waits for its answer.
    fn request(&self, method: &str, params: Value) -> Answered {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let (tx, rx) = mpsc::channel();
        self.pending.lock().unwrap().insert(id, tx);
        self.send(&json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params }));
        rx.recv()
            .unwrap_or_else(|_| Err((INTERNAL_ERROR, "the editor went away".into())))
    }

    fn receive(self: &Arc<Self>, message: Value) {
        let id = message.get("id").cloned();
        let Some(method) = message.get("method").and_then(Value::as_str) else {
            // An answer to one of ours.
            let Some(id) = id.as_ref().and_then(Value::as_i64) else {
                return;
            };
            let Some(tx) = self.pending.lock().unwrap().remove(&id) else {
                return;
            };
            let answer = match message.get("error") {
                Some(error) => Err((
                    error.get("code").and_then(Value::as_i64).unwrap_or(0),
                    error
                        .get("message")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string(),
                )),
                None => Ok(message.get("result").cloned().unwrap_or(Value::Null)),
            };
            _ = tx.send(answer);
            return;
        };
        let params = message.get("params").cloned().unwrap_or(Value::Null);
        let method = method.to_string();
        let Some(id) = id else {
            if method == "session/cancel"
                && let Some(session) = self.session(&params)
            {
                session.cancelled.store(true, Ordering::SeqCst);
            }
            return;
        };
        match method.as_str() {
            "initialize" => self.initialize(&id, &params),
            "authenticate" => self.respond(&id, json!({})),
            "session/new" => {
                let agent = self.clone();
                std::thread::spawn(move || agent.new_session(&id, &params));
            }
            "session/load" => {
                let agent = self.clone();
                std::thread::spawn(move || agent.load_session(&id, &params));
            }
            "session/list" => self.list_sessions(&id, &params),
            "session/set_config_option" => self.set_config_option(&id, &params),
            "session/set_mode" => {
                let mode = params.get("modeId").and_then(Value::as_str).unwrap_or("");
                match (self.session(&params), Mode::from_id(mode)) {
                    (Some(session), Some(mode)) => {
                        session.state.lock().unwrap().mode = mode;
                        self.respond(&id, json!({}));
                    }
                    _ => self.respond_error(&id, INVALID_PARAMS, "no such session or mode"),
                }
            }
            "session/prompt" => {
                let Some(session) = self.session(&params) else {
                    self.respond_error(&id, INVALID_PARAMS, "no such session");
                    return;
                };
                if session.busy.swap(true, Ordering::SeqCst) {
                    self.respond_error(&id, INVALID_PARAMS, "a prompt is running already");
                    return;
                }
                let agent = self.clone();
                std::thread::spawn(move || {
                    let prompt = params
                        .get("prompt")
                        .and_then(Value::as_array)
                        .cloned()
                        .unwrap_or_default();
                    let result = agent.turn(&session, &prompt);
                    session.busy.store(false, Ordering::SeqCst);
                    match result {
                        // ACP has no stop reason for it: said as text.
                        Ok("repeated") => {
                            agent.update(
                                &session.id,
                                json!({
                                    "sessionUpdate": "agent_message_chunk",
                                    "content": { "type": "text", "text": format!("\n\n{REPEATED}") },
                                }),
                            );
                            agent.respond(&id, json!({ "stopReason": "end_turn" }));
                        }
                        Ok(stop) => agent.respond(&id, json!({ "stopReason": stop })),
                        Err(err) => agent.respond_error(&id, INTERNAL_ERROR, format!("{err:#}")),
                    }
                });
            }
            _ => self.respond_error(&id, METHOD_NOT_FOUND, format!("{method} is not supported")),
        }
    }

    /// The MCP servers `defs` for the project in `root`: started, or the
    /// ones an earlier session started for the same. Ones that did not
    /// start are said in the log, the stderr of an agent process: the
    /// model works on without their tools.
    fn mcp(&self, defs: &[crate::mcp::ServerDef], root: &Path) -> Arc<crate::mcp::Pool> {
        let mut mcp = self.mcp.lock().unwrap();
        if let Some((started, at, pool, _)) = mcp.as_ref()
            && started == defs
            && at == root
        {
            return pool.clone();
        }
        let (pool, notes) = crate::mcp::Pool::start(defs, root);
        for note in &notes {
            log::warn!("MCP server {note}");
        }
        *mcp = Some((defs.to_vec(), root.to_path_buf(), pool.clone(), notes));
        pool
    }

    /// What went wrong starting the MCP servers last started.
    fn mcp_notes(&self) -> Vec<String> {
        self.mcp
            .lock()
            .unwrap()
            .as_ref()
            .map(|m| m.3.clone())
            .unwrap_or_default()
    }

    fn session(&self, params: &Value) -> Option<Arc<Session>> {
        let id = params.get("sessionId").and_then(Value::as_str)?;
        self.sessions.lock().unwrap().get(id).cloned()
    }

    // ------------------------------------------------------- protocol

    fn initialize(&self, id: &Value, params: &Value) {
        let fs = &params["clientCapabilities"]["fs"];
        *self.fs.lock().unwrap() = ClientFs {
            read: fs["readTextFile"].as_bool().unwrap_or(false),
            write: fs["writeTextFile"].as_bool().unwrap_or(false),
        };
        self.respond(
            id,
            json!({
                "protocolVersion": crate::acp::PROTOCOL_VERSION,
                "agentCapabilities": {
                    "loadSession": self.store.is_some(),
                    "sessionCapabilities": if self.store.is_some() { json!({ "list": {} }) } else { json!({}) },
                    "promptCapabilities": { "image": false, "audio": false, "embeddedContext": true },
                },
                "agentInfo": {
                    "name": "devixar-agent",
                    "title": agent_name(&self.provider.name),
                    "version": crate::VERSION,
                },
                "authMethods": [],
            }),
        );
    }

    fn new_session(&self, id: &Value, params: &Value) {
        let Some(root) = params.get("cwd").and_then(Value::as_str).map(PathBuf::from) else {
            self.respond_error(id, INVALID_PARAMS, "session/new needs cwd");
            return;
        };
        let mcp: Vec<crate::mcp::ServerDef> = params
            .get("mcpServers")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(crate::mcp::ServerDef::from_acp)
            .collect();
        match self.make_session(root, &mcp, None) {
            Ok((session_id, options, _)) => {
                self.respond(
                    id,
                    json!({ "sessionId": session_id, "configOptions": options }),
                );
            }
            Err((code, message)) => self.respond_error(id, code, message),
        }
    }

    /// `session/load`: a saved conversation, its messages sent again as
    /// updates, then the session's options.
    fn load_session(&self, id: &Value, params: &Value) {
        let (Some(root), Some(session_id)) = (
            params.get("cwd").and_then(Value::as_str).map(PathBuf::from),
            params.get("sessionId").and_then(Value::as_str),
        ) else {
            self.respond_error(id, INVALID_PARAMS, "session/load needs cwd and sessionId");
            return;
        };
        let Some(base) = &self.store else {
            self.respond_error(id, METHOD_NOT_FOUND, "sessions are not saved here");
            return;
        };
        let saved = match store::load(base, &canonical(&root), session_id) {
            Ok(saved) => saved,
            Err(err) => return self.respond_error(id, INVALID_PARAMS, format!("{err:#}")),
        };
        let mcp: Vec<crate::mcp::ServerDef> = params
            .get("mcpServers")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(crate::mcp::ServerDef::from_acp)
            .collect();
        let messages = saved.1.clone();
        match self.make_session(root, &mcp, Some(saved)) {
            Ok((session_id, options, _)) => {
                self.replay(&session_id, &messages);
                self.respond(id, json!({ "configOptions": options }));
            }
            Err((code, message)) => self.respond_error(id, code, message),
        }
    }

    /// `session/list`: the saved conversations of the project in `cwd`.
    fn list_sessions(&self, id: &Value, params: &Value) {
        let root = params.get("cwd").and_then(Value::as_str).map(PathBuf::from);
        let sessions: Vec<Value> = match (&self.store, root) {
            (Some(base), Some(root)) => store::list(base, &canonical(&root))
                .into_iter()
                .map(|h| {
                    json!({
                        "sessionId": h.id,
                        "cwd": h.root,
                        "title": h.title,
                        "updatedAt": store::iso8601(h.updated),
                        "_meta": { "devixar": { "provider": h.provider, "model": h.model } },
                    })
                })
                .collect(),
            _ => Vec::new(),
        };
        self.respond(id, json!({ "sessions": sessions }));
    }

    /// A saved conversation's messages, sent as the updates they were:
    /// prompts, answers, and each tool call with its result.
    fn replay(&self, session: &str, messages: &[Value]) {
        let chunk = |kind: &str, text: &str| {
            self.update(
                session,
                json!({ "sessionUpdate": kind, "content": { "type": "text", "text": text } }),
            );
        };
        for (n, message) in messages.iter().enumerate() {
            let text = message["content"].as_str().unwrap_or("");
            match message["role"].as_str() {
                Some("user") => chunk("user_message_chunk", text),
                Some("assistant") => {
                    if !text.trim().is_empty() {
                        chunk("agent_message_chunk", text);
                    }
                    for (k, call) in message["tool_calls"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .enumerate()
                    {
                        let name = call["function"]["name"].as_str().unwrap_or("");
                        let args: Value = call["function"]["arguments"]
                            .as_str()
                            .and_then(|a| serde_json::from_str(a).ok())
                            .unwrap_or(json!({}));
                        let result = call["id"]
                            .as_str()
                            .and_then(|id| call_result(messages, n, id))
                            .unwrap_or("");
                        let (kind, title) = replay_title(name, &args);
                        let shown = if kind == "execute" {
                            for_user(result)
                        } else {
                            result.to_string()
                        };
                        let failed = result.starts_with("Error")
                            || result.starts_with("Not run")
                            || (kind == "execute" && !result.starts_with("Exit code 0"));
                        if let Some(front) = &self.chat {
                            front.tool_begin();
                        }
                        self.update(
                            session,
                            json!({
                                "sessionUpdate": "tool_call",
                                "toolCallId": format!("r{n}-{k}"),
                                "title": title,
                                "kind": kind,
                                "status": if failed { "failed" } else { "completed" },
                                "rawInput": args,
                                "content": [{ "type": "content", "content": { "type": "text", "text": clip(&shown, 8_000) } }],
                            }),
                        );
                        if let Some(front) = &self.chat {
                            front.tool_done(name, result);
                        }
                    }
                }
                _ => {}
            }
        }
    }

    /// Saves the session's conversation, once it has a prompt.
    fn save(&self, session: &Session) {
        let Some(base) = &self.store else {
            return;
        };
        let state = session.state.lock().unwrap();
        let messages: Vec<Value> = state
            .messages
            .iter()
            .filter(|m| m["role"] != "system")
            .cloned()
            .collect();
        if !messages.iter().any(|m| m["role"] == "user") {
            return;
        }
        let header = store::Header {
            version: 1,
            id: session.id.clone(),
            root: session.root.clone(),
            provider: self.provider.name.clone(),
            model: state.model.clone(),
            mode: state.mode.id().to_string(),
            title: state.title.clone(),
            created: state.created,
            updated: store::now(),
        };
        drop(state);
        if let Err(err) = store::save(base, &header, &messages) {
            log::warn!("saving the conversation: {err:#}");
        }
    }

    /// A session started for the project in `root`, or `resumed` from a
    /// saved conversation: its id for the client, the config options its
    /// state says and the session itself, or why it could not start.
    fn make_session(
        &self,
        root: PathBuf,
        mcp: &[crate::mcp::ServerDef],
        resumed: Option<(store::Header, Vec<Value>)>,
    ) -> Result<(String, Value, Arc<Session>), (i64, String)> {
        let root = canonical(&root);
        let models = match self.provider.list_models() {
            Ok(models) => models,
            Err(_) if !self.provider.model.is_empty() => Vec::new(),
            Err(err) => {
                return Err((
                    INTERNAL_ERROR,
                    format!(
                        "{err:#}. Set `model` for {} in settings.toml to skip the list.",
                        self.provider.name
                    ),
                ));
            }
        };
        let wanted = match &resumed {
            Some((header, _)) if !header.model.is_empty() => header.model.clone(),
            _ => self.provider.model.clone(),
        };
        let (model, models) = pick_model(&wanted, models);
        if model.is_empty() {
            return Err((
                INTERNAL_ERROR,
                format!("{} lists no chat models.", self.provider.name),
            ));
        }
        self.next_session.fetch_add(1, Ordering::Relaxed);
        let session_id = match &resumed {
            Some((header, _)) => header.id.clone(),
            None => store::new_id(),
        };
        let mcp = self.mcp(mcp, &root);
        let settings = self.sandbox_settings();
        let sandbox = settings
            .as_ref()
            .filter(|s| s.enabled)
            .map(|s| crate::sandbox::Sandbox::new(s, &root));
        let context = if USER_SETUP.load(Ordering::Relaxed) {
            user_context(&root, &session_id, resumed.is_some())
        } else {
            String::new()
        };
        let prompt = full_prompt(&root, &mcp, sandbox.as_ref(), settings.as_ref(), &context);
        let mut messages = vec![json!({
            "role": "system",
            "content": prompt,
        })];
        let (title, created, mode) = match resumed {
            Some((header, saved)) => {
                messages.extend(saved.into_iter().filter(|m| m["role"] != "system"));
                (
                    header.title,
                    header.created,
                    Mode::from_id(&header.mode).unwrap_or(Mode::Ask),
                )
            }
            None => (String::new(), store::now(), Mode::Ask),
        };
        let state = State {
            messages,
            title,
            created,
            model,
            models,
            mode,
            edits_allowed: false,
            commands_allowed: HashSet::new(),
            last_prompt_tokens: 0,
        };
        let options = config_options(&state);
        let session = Arc::new(Session {
            id: session_id.clone(),
            root,
            cancelled: AtomicBool::new(false),
            busy: AtomicBool::new(false),
            next_tool: AtomicU64::new(1),
            state: Mutex::new(state),
            mcp,
            sandbox: Mutex::new(sandbox),
            sandbox_settings: Mutex::new(settings),
            context,
        });
        self.sessions
            .lock()
            .unwrap()
            .insert(session_id.clone(), session.clone());
        Ok((session_id, options, session))
    }

    fn set_config_option(&self, id: &Value, params: &Value) {
        let Some(session) = self.session(params) else {
            self.respond_error(id, INVALID_PARAMS, "no such session");
            return;
        };
        let option = params.get("configId").and_then(Value::as_str).unwrap_or("");
        let value = params.get("value").and_then(Value::as_str).unwrap_or("");
        let mut state = session.state.lock().unwrap();
        match option {
            "mode" => match Mode::from_id(value) {
                Some(mode) => state.mode = mode,
                None => return self.respond_error(id, INVALID_PARAMS, format!("no mode {value}")),
            },
            "model" if state.models.iter().any(|m| m == value) => state.model = value.to_string(),
            _ => {
                return self.respond_error(
                    id,
                    INVALID_PARAMS,
                    format!("no option {option} = {value}"),
                );
            }
        }
        let options = config_options(&state);
        drop(state);
        self.respond(id, json!({ "configOptions": options }));
    }

    // ------------------------------------------------------- the model

    /// One prompt: the model answers, runs tools, answers again, until it
    /// answers without tools. Gives the ACP stop reason. The conversation
    /// is saved after it, however it ended.
    fn turn(&self, session: &Session, prompt: &[Value]) -> Result<&'static str> {
        let stop = self.turn_steps(session, prompt);
        self.save(session);
        stop
    }

    /// `[sandbox]` as settings.toml has it now, or as the agent was given.
    fn sandbox_settings(&self) -> Option<crate::sandbox::SandboxSettings> {
        match &self.reload_sandbox {
            Some(source) => Some(source()),
            None => self.sandbox.clone(),
        }
    }

    /// Makes `session`'s sandbox and system prompt again when `[sandbox]`
    /// changed since: the next command runs as Settings now say.
    fn apply_sandbox(&self, session: &Session, settings: Option<crate::sandbox::SandboxSettings>) {
        let mut seen = session.sandbox_settings.lock().unwrap();
        if *seen == settings {
            return;
        }
        let sandbox = settings
            .as_ref()
            .filter(|s| s.enabled)
            .map(|s| crate::sandbox::Sandbox::new(s, &session.root));
        let prompt = full_prompt(
            &session.root,
            &session.mcp,
            sandbox.as_ref(),
            settings.as_ref(),
            &session.context,
        );
        *session.sandbox.lock().unwrap() = sandbox;
        *seen = settings;
        let mut state = session.state.lock().unwrap();
        if let Some(system) = state.messages.first_mut().filter(|m| m["role"] == "system") {
            system["content"] = prompt.into();
        }
    }

    fn turn_steps(&self, session: &Session, prompt: &[Value]) -> Result<&'static str> {
        session.cancelled.store(false, Ordering::SeqCst);
        if self.reload_sandbox.is_some() {
            self.apply_sandbox(session, self.sandbox_settings());
        }
        let key = self.provider.key()?;
        {
            let text = prompt_text(prompt);
            let mut state = session.state.lock().unwrap();
            if state.title.is_empty() {
                state.title = store::title_of(&text);
            }
            state
                .messages
                .push(json!({ "role": "user", "content": text }));
        }
        let tools = tool_schemas(
            session.mcp.tools(),
            session
                .sandbox
                .lock()
                .unwrap()
                .as_ref()
                .is_some_and(|s| s.active() && s.settings.allow_unsandboxed),
        );
        // The last round of tool calls, with their results, and how many
        // times in a row it came.
        let mut last_round = String::new();
        let mut repeats = 0;
        for _ in 0..max_steps() {
            if session.cancelled.load(Ordering::SeqCst) {
                return Ok("cancelled");
            }
            let (model, messages) = {
                let mut state = self.lock_trimmed(session);
                (state.model.clone(), std::mem::take(&mut state.messages))
            };
            let body = ai_providers::request_body(&model, &messages, &tools);
            session.state.lock().unwrap().messages = messages;
            let id = session.id.clone();
            let completion = self.provider.complete(
                &key,
                &body,
                &|| session.cancelled.load(Ordering::SeqCst),
                &mut |delta| {
                    let (kind, text) = match delta {
                        Delta::Text(text) => ("agent_message_chunk", text),
                        Delta::Thought(text) => ("agent_thought_chunk", text),
                    };
                    self.update(
                        &id,
                        json!({ "sessionUpdate": kind, "content": { "type": "text", "text": text } }),
                    );
                },
            )?;
            if completion.prompt_tokens > 0 {
                session.state.lock().unwrap().last_prompt_tokens = completion.prompt_tokens;
                if self.provider.context_window > 0 {
                    self.update(
                        &session.id,
                        json!({
                            "sessionUpdate": "usage_update",
                            "used": completion.prompt_tokens + completion.answer_tokens,
                            "size": self.provider.context_window,
                        }),
                    );
                }
            }
            let cancelled = session.cancelled.load(Ordering::SeqCst);
            let tools: Vec<ToolRequest> = if cancelled {
                Vec::new()
            } else {
                completion
                    .tools
                    .iter()
                    .enumerate()
                    .map(|(n, tool)| ToolRequest {
                        id: if tool.id.is_empty() {
                            format!("call_{}_{n}", session.next_tool.load(Ordering::Relaxed))
                        } else {
                            tool.id.clone()
                        },
                        ..tool.clone()
                    })
                    .collect()
            };
            let mut message = json!({ "role": "assistant", "content": completion.text });
            if !tools.is_empty() {
                message["tool_calls"] = tools
                    .iter()
                    .map(|t| {
                        json!({
                            "id": t.id,
                            "type": "function",
                            "function": { "name": t.name, "arguments": t.arguments },
                        })
                    })
                    .collect();
            }
            session.state.lock().unwrap().messages.push(message);
            if cancelled {
                return Ok("cancelled");
            }
            if tools.is_empty() {
                return Ok(if completion.finish == "length" {
                    "max_tokens"
                } else {
                    "end_turn"
                });
            }
            let mut stop = None;
            let mut round = Vec::new();
            for tool in &tools {
                let outcome = if stop.is_some() || session.cancelled.load(Ordering::SeqCst) {
                    Outcome::text("Not run: the user stopped the turn.")
                } else if let Some(front) = &self.chat {
                    front.tool_begin();
                    let outcome = self.tool(session, tool);
                    front.tool_done(&tool.name, &outcome.text);
                    outcome
                } else {
                    self.tool(session, tool)
                };
                stop = stop.or(outcome.stop);
                let args = serde_json::from_str::<Value>(&tool.arguments)
                    .map_or_else(|_| tool.arguments.clone(), |args| args.to_string());
                round.push(json!([tool.name, args, outcome.text]));
                session.state.lock().unwrap().messages.push(json!({
                    "role": "tool",
                    "tool_call_id": tool.id,
                    "content": outcome.text,
                }));
            }
            if session.cancelled.load(Ordering::SeqCst) {
                return Ok("cancelled");
            }
            if let Some(stop) = stop {
                return Ok(stop);
            }
            let round = Value::Array(round).to_string();
            if round == last_round {
                repeats += 1;
            } else {
                last_round = round;
                repeats = 1;
            }
            if repeats >= REPEATS {
                let mut state = session.state.lock().unwrap();
                if let Some(last) = state.messages.last_mut()
                    && last["role"] == "tool"
                {
                    let text = last["content"].as_str().unwrap_or("").to_string();
                    last["content"] = json!(format!("{text}\n\n{REPEATED_NOTE}"));
                }
                return Ok("repeated");
            }
        }
        Ok("max_turn_requests")
    }

    /// The session's state, with old tool output dropped when the last
    /// prompt filled most of the context window.
    fn lock_trimmed<'a>(&self, session: &'a Session) -> std::sync::MutexGuard<'a, State> {
        let mut state = session.state.lock().unwrap();
        let window = self.provider.context_window;
        if window > 0 && state.last_prompt_tokens as f64 > window as f64 * TRIM_AT {
            trim_tool_results(&mut state.messages, KEEP_TOOL_RESULTS);
        }
        state
    }

    // ------------------------------------------------------- tools

    fn tool(&self, session: &Session, request: &ToolRequest) -> Outcome {
        let call = format!("t{}", session.next_tool.fetch_add(1, Ordering::Relaxed));
        let args: Value = if request.arguments.trim().is_empty() {
            json!({})
        } else {
            match serde_json::from_str(&request.arguments) {
                Ok(args) => args,
                Err(err) => {
                    return Outcome::text(format!(
                        "Error: the arguments are not valid JSON ({err}). Call {} again.",
                        request.name
                    ));
                }
            }
        };
        let text = |key: &str| {
            args.get(key)
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string()
        };
        match request.name.as_str() {
            "read_file" => self.read_file(session, &call, &args),
            "list_files" => {
                let path = text("path");
                self.look(
                    session,
                    &call,
                    "search",
                    &format!("List {}", shown(&path)),
                    &args,
                    |root| list_files(root, &path),
                )
            }
            "search" => {
                let pattern = text("pattern");
                let path = text("path");
                let glob = text("glob");
                // deny_read holds here as for read_file: those files are
                // not searched.
                let lists = session.lists();
                let denied = |path: &Path| lists.as_ref().is_some_and(|s| s.read_denied(path));
                self.look(
                    session,
                    &call,
                    "search",
                    &format!("Search {pattern}"),
                    &args,
                    |root| search(root, &pattern, &path, &glob, &denied),
                )
            }
            "edit_file" => self.edit_file(session, &call, &args),
            "write_file" => {
                let path = text("path");
                let content = text("content");
                self.change(session, &call, &path, &args, |_| Ok(content))
            }
            "run_command" => self.run_command(session, &call, &args),
            other if session.mcp.tools().iter().any(|t| t.call == other) => {
                self.mcp_tool(session, &call, other, &args)
            }
            other => Outcome::text(format!("Error: there is no tool {other}.")),
        }
    }

    /// An MCP server's tool (`server__name`, from settings.toml's
    /// `[[mcp_servers]]`): shown like the built-in ones, its text as the
    /// result. A read for what they know of the project: run freely, as
    /// search is.
    fn mcp_tool(&self, session: &Session, call: &str, name: &str, args: &Value) -> Outcome {
        self.update(
            &session.id,
            json!({
                "sessionUpdate": "tool_call",
                "toolCallId": call,
                "title": name,
                "kind": "other",
                "status": "in_progress",
                "rawInput": args,
            }),
        );
        let result = session.mcp.call(name, args);
        self.finish(session, call, result.is_ok(), None);
        match result {
            // What it answers besides text is for the tool window; the
            // model gets the text.
            Ok((text, _)) => Outcome::text(clip_mcp(&text)),
            Err(err) => Outcome::text(format!("Error: {err:#}")),
        }
    }

    /// A tool that only looks: shown, run, done.
    fn look(
        &self,
        session: &Session,
        call: &str,
        kind: &str,
        title: &str,
        args: &Value,
        run: impl FnOnce(&Path) -> Result<String, String>,
    ) -> Outcome {
        self.update(
            &session.id,
            json!({
                "sessionUpdate": "tool_call",
                "toolCallId": call,
                "title": title,
                "kind": kind,
                "status": "in_progress",
                "rawInput": args,
            }),
        );
        let result = run(&session.root);
        let ok = result.is_ok();
        let text = result.unwrap_or_else(|err| format!("Error: {err}"));
        // What it found, as a resumed conversation shows it too.
        self.finish(
            session,
            call,
            ok,
            Some(json!([{ "type": "content", "content": { "type": "text", "text": clip(&text, 8_000) } }])),
        );
        Outcome::text(text)
    }

    fn finish(&self, session: &Session, call: &str, ok: bool, content: Option<Value>) {
        let mut update = json!({
            "sessionUpdate": "tool_call_update",
            "toolCallId": call,
            "status": if ok { "completed" } else { "failed" },
        });
        if let Some(content) = content {
            update["content"] = content;
        }
        self.update(&session.id, update);
    }

    /// A file's text, through the editor (unsaved edits included) when it
    /// can; None when there is no such file.
    fn read(&self, session: &Session, path: &Path) -> Result<Option<String>, String> {
        if self.fs.lock().unwrap().read {
            return match self.request(
                "fs/read_text_file",
                json!({ "sessionId": session.id, "path": path }),
            ) {
                Ok(value) => Ok(Some(
                    value
                        .get("content")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string(),
                )),
                Err(_) if !path.exists() => Ok(None),
                Err((_, message)) => Err(message),
            };
        }
        match std::fs::read(path) {
            Ok(bytes) => Ok(Some(String::from_utf8_lossy(&bytes).into_owned())),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(err) => Err(err.to_string()),
        }
    }

    fn write(&self, session: &Session, path: &Path, content: &str) -> Result<(), String> {
        if self.fs.lock().unwrap().write {
            return self
                .request(
                    "fs/write_text_file",
                    json!({ "sessionId": session.id, "path": path, "content": content }),
                )
                .map(|_| ())
                .map_err(|(_, message)| message);
        }
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        std::fs::write(path, content).map_err(|e| e.to_string())
    }

    fn read_file(&self, session: &Session, call: &str, args: &Value) -> Outcome {
        let path = args.get("path").and_then(Value::as_str).unwrap_or("");
        let offset = args
            .get("offset")
            .and_then(Value::as_u64)
            .unwrap_or(1)
            .max(1) as usize;
        let limit = args
            .get("limit")
            .and_then(Value::as_u64)
            .map_or(READ_LINES, |l| (l as usize).clamp(1, READ_LINES));
        let full = resolve(&session.root, path).and_then(|full| {
            if session.lists().is_some_and(|s| s.read_denied(&full))
            {
                Err(format!(
                    "{path} may not be read (Settings → Coding Agents → Sandbox → Hidden files, sandbox.deny_read)"
                ))
            } else {
                Ok(full)
            }
        });
        let mut update = json!({
            "sessionUpdate": "tool_call",
            "toolCallId": call,
            "title": format!("Read {}", shown(path)),
            "kind": "read",
            "status": "in_progress",
            "rawInput": args,
        });
        if let Ok(full) = &full {
            update["locations"] = json!([{ "path": full, "line": offset }]);
        }
        self.update(&session.id, update);
        let result = full.and_then(|full| match self.read(session, &full)? {
            Some(text) => Ok(lines_of(&text, offset, limit)),
            None if full.is_dir() => Err(format!("{path} is a folder; use list_files")),
            None => Err(format!("there is no file {path}")),
        });
        self.finish(session, call, result.is_ok(), None);
        Outcome::text(result.unwrap_or_else(|err| format!("Error: {err}")))
    }

    fn edit_file(&self, session: &Session, call: &str, args: &Value) -> Outcome {
        let text = |key: &str| {
            args.get(key)
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string()
        };
        let path = text("path");
        let old = text("old_text");
        let new = text("new_text");
        let all = args
            .get("replace_all")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        self.change(session, call, &path, args, |current| {
            replace(current, &old, &new, all)
        })
    }

    /// Changes a file: works out the new text from the current one, shows
    /// the change, asks where the mode says to, writes it.
    fn change(
        &self,
        session: &Session,
        call: &str,
        path: &str,
        args: &Value,
        new_text: impl FnOnce(Option<&str>) -> Result<String, String>,
    ) -> Outcome {
        let title = format!("Edit {}", shown(path));
        let start = |status: &str, content: Value, locations: Value| {
            self.update(
                &session.id,
                json!({
                    "sessionUpdate": "tool_call",
                    "toolCallId": call,
                    "title": title,
                    "kind": "edit",
                    "status": status,
                    "rawInput": args,
                    "content": content,
                    "locations": locations,
                }),
            );
        };
        let prepared = resolve(&session.root, path).and_then(|full| {
            if session.lists().is_some_and(|s| s.write_denied(&full)) {
                return Err(format!(
                    "{path} is protected (Settings → Coding Agents → Sandbox → \
                     Protected files, sandbox.deny_write); the user can change it themselves"
                ));
            }
            let old = self.read(session, &full)?;
            let new = new_text(old.as_deref())?;
            Ok((full, old, new))
        });
        let (full, old, new) = match prepared {
            Ok(prepared) => prepared,
            Err(err) => {
                start("in_progress", json!([]), json!([]));
                self.finish(session, call, false, None);
                return Outcome::text(format!("Error: {err}"));
            }
        };
        let diff = json!([{ "type": "diff", "path": full, "oldText": old, "newText": new }]);
        let locations = json!([{ "path": full, "line": first_changed_line(old.as_deref(), &new) }]);
        let mode = session.state.lock().unwrap().mode;
        if mode == Mode::Plan {
            start("in_progress", diff, locations);
            self.finish(session, call, false, None);
            return Outcome::text(
                "Refused: the session is in Plan mode, which is read-only. Describe the change instead.",
            );
        }
        let allowed = mode == Mode::AutoEdit || session.state.lock().unwrap().edits_allowed;
        start(
            if allowed { "in_progress" } else { "pending" },
            diff.clone(),
            locations,
        );
        if !allowed {
            match self.ask(session, call, &title, "edit", diff) {
                Answer::Allow => {}
                Answer::Always => session.state.lock().unwrap().edits_allowed = true,
                Answer::Reject => {
                    self.finish(session, call, false, None);
                    return Outcome {
                        text:
                            "The user rejected this change. Stop and wait for their instructions."
                                .into(),
                        stop: Some("end_turn"),
                    };
                }
                Answer::Cancelled => {
                    self.finish(session, call, false, None);
                    return Outcome {
                        text: "Cancelled.".into(),
                        stop: Some("cancelled"),
                    };
                }
            }
        }
        match self.write(session, &full, &new) {
            Ok(()) => {
                self.finish(session, call, true, None);
                Outcome::text(if old.is_some() {
                    format!("Changed {path}.")
                } else {
                    format!("Created {path}.")
                })
            }
            Err(err) => {
                self.finish(session, call, false, None);
                Outcome::text(format!("Error writing {path}: {err}"))
            }
        }
    }

    fn run_command(&self, session: &Session, call: &str, args: &Value) -> Outcome {
        let command = args
            .get("command")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .to_string();
        let timeout = args
            .get("timeout_seconds")
            .and_then(Value::as_u64)
            .unwrap_or(120)
            .clamp(1, 1800);
        // In the sandbox, unless the model asks to leave it (which always
        // asks the user) or settings.toml excludes the program.
        let sandbox = session.sandbox.lock().unwrap().clone();
        let sandbox = sandbox.as_ref().filter(|s| s.active());
        let unsandboxed = args
            .get("unsandboxed")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let sandboxed = sandbox.filter(|s| !unsandboxed && !s.excluded(&command));
        let start = |status: &str| {
            self.update(
                &session.id,
                json!({
                    "sessionUpdate": "tool_call",
                    "toolCallId": call,
                    "title": command,
                    "kind": "execute",
                    "status": status,
                    "rawInput": args,
                    "_meta": { "devixar": { "sandboxed": sandboxed.is_some() } },
                }),
            );
        };
        if command.is_empty() {
            start("in_progress");
            self.finish(session, call, false, None);
            return Outcome::text("Error: the command is empty.");
        }
        // Never run, sandbox or not.
        let denied = session
            .sandbox_settings
            .lock()
            .unwrap()
            .as_ref()
            .and_then(|s| crate::sandbox::denied(&s.denied_commands, &command))
            .map(str::to_string);
        if let Some(entry) = denied {
            start("in_progress");
            self.finish(
                session,
                call,
                false,
                Some(json!([{ "type": "content", "content": { "type": "text", "text": format!("Denied: {entry} is in [sandbox] denied_commands") } }])),
            );
            return Outcome::text(format!(
                "{DENIED_NOTE}`{entry}` is in [sandbox] denied_commands of the user's settings. Do not \
                 try to get around it (another program, a script, unsandboxed); if the task needs it, \
                 say so to the user."
            ));
        }
        let (mode, allowed) = {
            let state = session.state.lock().unwrap();
            // One allowed outside the sandbox may run in it: it can do less.
            let allowed = |in_sandbox| {
                state
                    .commands_allowed
                    .contains(&(command.clone(), in_sandbox))
            };
            (state.mode, allowed(sandboxed.is_some()) || allowed(false))
        };
        let why = |text: &str| {
            Some(json!([{ "type": "content", "content": { "type": "text", "text": text } }]))
        };
        if mode == Mode::Plan {
            start("in_progress");
            self.finish(
                session,
                call,
                false,
                why("Not run: Plan mode runs no commands"),
            );
            return Outcome::text("Refused: the session is in Plan mode, which runs no commands.");
        }
        if unsandboxed && sandbox.is_some_and(|s| !s.settings.allow_unsandboxed) {
            start("in_progress");
            self.finish(
                session,
                call,
                false,
                why("Not run: commands stay in the sandbox ([sandbox] allow_unsandboxed is off)"),
            );
            return Outcome::text(
                "Refused: commands run in the sandbox here (settings.toml: \
                 sandbox.allow_unsandboxed = false). Find another way, or ask the user to run it.",
            );
        }
        // Asking is what the sandbox stands in for, when settings say so.
        // Allowed commands run without asking where they run, but not when
        // the model asks to leave the sandbox.
        let listed = !unsandboxed
            && session
                .sandbox_settings
                .lock()
                .unwrap()
                .as_ref()
                .is_some_and(|s| crate::sandbox::allowed(&s.allowed_commands, &command));
        let allowed = allowed || listed || sandboxed.is_some_and(|s| s.settings.auto_allow);
        start(if allowed { "in_progress" } else { "pending" });
        if !allowed {
            // The title is the command; the window shows tool text as it
            // is. Outside the sandbox it also says so, and why, in full: a
            // title that long is cut.
            let excluded = sandbox.is_some_and(|s| s.excluded(&command));
            let (title, note) = if excluded {
                (
                    format!("{OUTSIDE_EXCLUDED}{command}"),
                    Some(
                        "Its program is in excluded_commands: it runs outside the sandbox, with your full access.",
                    ),
                )
            } else if sandbox.is_some() && sandboxed.is_none() {
                (
                    format!("{OUTSIDE_SANDBOX}{command}"),
                    Some("It runs outside the sandbox, with your full access."),
                )
            } else {
                (command.clone(), None)
            };
            let content = match note {
                Some(note) => json!([{ "type": "content", "content": {
                    "type": "text", "text": format!("{note}\n\n$ {command}") } }]),
                None => json!([]),
            };
            match self.ask(session, call, &title, "execute", content) {
                Answer::Allow => {}
                Answer::Always => {
                    session
                        .state
                        .lock()
                        .unwrap()
                        .commands_allowed
                        .insert((command.clone(), sandboxed.is_some()));
                }
                Answer::Reject => {
                    self.finish(session, call, false, None);
                    return Outcome {
                        text:
                            "The user rejected this command. Stop and wait for their instructions."
                                .into(),
                        stop: Some("end_turn"),
                    };
                }
                Answer::Cancelled => {
                    self.finish(session, call, false, None);
                    return Outcome {
                        text: "Cancelled.".into(),
                        stop: Some("cancelled"),
                    };
                }
            }
            self.update(
                &session.id,
                json!({ "sessionUpdate": "tool_call_update", "toolCallId": call, "status": "in_progress" }),
            );
        }
        if let Some(sandbox) = sandboxed {
            // What an earlier command left running was refused: not this one.
            sandbox.take_blocked();
        }
        let result = shell(
            &command,
            &session.root,
            Duration::from_secs(timeout),
            &session.cancelled,
            sandboxed,
        );
        let blocked = sandboxed.map(|s| s.take_blocked()).unwrap_or_default();
        let (ok, mut text) = match result {
            Ok((code, output)) => (
                code == Some(0),
                match code {
                    Some(code) => format!("Exit code {code}\n{output}"),
                    None => format!("Stopped (timed out after {timeout} s or cancelled)\n{output}"),
                },
            ),
            Err(err) => (false, format!("Error: {err:#}")),
        };
        // A failure that looks like the sandbox's: say how to get past it.
        if let Some(sandbox) = sandboxed
            && ((!ok && sandbox_stopped(&text)) || !blocked.is_empty())
        {
            text.push_str(SANDBOX_NOTE);
            text.push_str(&format!(": {}.", sandbox.describe()));
            if !blocked.is_empty() {
                text.push_str(&format!(
                    "{REFUSED_NOTE}{}, which [sandbox] allowed_domains does not list; tell the user \
                     if the task needs it.",
                    blocked.join(", ")
                ));
            }
            if sandbox.settings.allow_unsandboxed {
                text.push_str(
                    " If the sandbox is what stopped it, run it again with unsandboxed: true, \
                     which asks the user first.)",
                );
            } else {
                text.push(')');
            }
        }
        let shown = clip(&for_user(&text), 8_000);
        self.finish(
            session,
            call,
            ok,
            Some(json!([{ "type": "content", "content": { "type": "text", "text": shown } }])),
        );
        Outcome::text(text)
    }

    fn ask(
        &self,
        session: &Session,
        call: &str,
        title: &str,
        kind: &str,
        content: Value,
    ) -> Answer {
        if let Some(front) = &self.chat {
            return front.ask(title, kind, &content);
        }
        let answer = self.request(
            "session/request_permission",
            json!({
                "sessionId": session.id,
                "toolCall": {
                    "toolCallId": call,
                    "title": title,
                    "kind": kind,
                    "status": "pending",
                    "content": content,
                },
                "options": [
                    { "optionId": "allow", "name": "Allow", "kind": "allow_once" },
                    { "optionId": "always", "name": "Always Allow", "kind": "allow_always" },
                    { "optionId": "reject", "name": "Reject", "kind": "reject_once" },
                ],
            }),
        );
        let Ok(answer) = answer else {
            return Answer::Cancelled;
        };
        let outcome = &answer["outcome"];
        if outcome["outcome"].as_str() != Some("selected") {
            return Answer::Cancelled;
        }
        match outcome["optionId"].as_str() {
            Some("allow") => Answer::Allow,
            Some("always") => Answer::Always,
            _ => Answer::Reject,
        }
    }
}

enum Answer {
    Allow,
    Always,
    Reject,
    Cancelled,
}

/// The model to start with, and the list to offer: the one in settings
/// stays first choice even when the API does not list it, and in place of
/// another spelling of it.
fn pick_model(wanted: &str, mut models: Vec<String>) -> (String, Vec<String>) {
    if !wanted.is_empty() {
        if !models.iter().any(|m| m == wanted) {
            match models
                .iter_mut()
                .find(|m| crate::ai_providers::same_model(m, wanted))
            {
                Some(other) => *other = wanted.to_string(),
                None => models.insert(0, wanted.to_string()),
            }
        }
        return (wanted.to_string(), models);
    }
    (models.first().cloned().unwrap_or_default(), models)
}

fn config_options(state: &State) -> Value {
    json!([
        {
            "id": "mode",
            "name": "Mode",
            "category": "mode",
            "type": "select",
            "currentValue": state.mode.id(),
            "options": Mode::ALL.iter().map(|(_, id, name, description)| json!({
                "value": id, "name": name, "description": description,
            })).collect::<Vec<_>>(),
        },
        {
            "id": "model",
            "name": "Model",
            "category": "model",
            "type": "select",
            "currentValue": state.model,
            "options": state.models.iter().map(|m| json!({ "value": m, "name": m })).collect::<Vec<_>>(),
        },
    ])
}

/// What the user sent, as one message: text, and files the editor attached.
fn prompt_text(blocks: &[Value]) -> String {
    let mut text = String::new();
    for block in blocks {
        let str_of =
            |v: &Value, key: &str| v.get(key).and_then(Value::as_str).unwrap_or("").to_string();
        match block.get("type").and_then(Value::as_str) {
            Some("text") => text.push_str(&str_of(block, "text")),
            Some("resource") => {
                let resource = &block["resource"];
                let uri = str_of(resource, "uri");
                let body = str_of(resource, "text");
                text.push_str(&format!("\n\n<file uri=\"{uri}\">\n{body}\n</file>\n"));
            }
            Some("resource_link") => {
                text.push_str(&format!(" {} ", str_of(block, "uri")));
            }
            _ => {}
        }
    }
    text
}

/// A project folder as conversations are kept by: its links resolved.
fn canonical(root: &Path) -> PathBuf {
    std::fs::canonicalize(root).unwrap_or_else(|_| root.to_path_buf())
}

/// A saved tool call's kind and title, as the tool gave them when it ran.
/// The result of call `id` of the assistant message at `n`: among the tool
/// messages right after it, as ids need not be unique in a conversation
/// (some servers count from call_0 in every turn).
fn call_result<'a>(messages: &'a [Value], n: usize, id: &str) -> Option<&'a str> {
    messages
        .get(n + 1..)?
        .iter()
        .take_while(|m| m["role"] == "tool")
        .find(|m| m["tool_call_id"] == id)
        .and_then(|m| m["content"].as_str())
}

fn replay_title(name: &str, args: &Value) -> (&'static str, String) {
    let text = |key: &str| args.get(key).and_then(Value::as_str).unwrap_or("");
    match name {
        "read_file" => ("read", format!("Read {}", shown(text("path")))),
        "list_files" => ("search", format!("List {}", shown(text("path")))),
        "search" => ("search", format!("Search {}", text("pattern"))),
        "edit_file" | "write_file" => ("edit", format!("Edit {}", shown(text("path")))),
        "run_command" => ("execute", text("command").to_string()),
        other => ("other", other.to_string()),
    }
}

/// Replaces the text of the oldest tool results, keeping the last `keep`.
fn trim_tool_results(messages: &mut [Value], keep: usize) {
    let tool_results: Vec<usize> = messages
        .iter()
        .enumerate()
        .filter(|(_, m)| m["role"] == "tool")
        .map(|(n, _)| n)
        .collect();
    let drop = tool_results.len().saturating_sub(keep);
    for &n in &tool_results[..drop] {
        messages[n]["content"] =
            json!("[Output removed to save room. Run the tool again if it is needed.]");
    }
}

/// The system prompt, with what `[sandbox]` does not allow, what the MCP
/// servers say about their tools and `context`: see [`user_context`].
fn full_prompt(
    root: &Path,
    mcp: &crate::mcp::Pool,
    sandbox: Option<&crate::sandbox::Sandbox>,
    settings: Option<&crate::sandbox::SandboxSettings>,
    context: &str,
) -> String {
    let mut prompt = system_prompt(root, mcp.tools(), sandbox);
    for (server, text) in mcp.instructions() {
        prompt.push_str(&format!(
            "\n\nThe {server} server's instructions for its tools ({server}__…):\n\n{}",
            clip(text, 8_000)
        ));
    }
    prompt.push_str(context);
    let denied: Vec<&str> = settings
        .iter()
        .flat_map(|s| &s.denied_commands)
        .map(|c| c.trim())
        .filter(|c| !c.is_empty())
        .collect();
    if !denied.is_empty() {
        prompt.push_str(&format!(
            "\n\nThe user does not allow these commands, in any form: {}. Do not run them, \
             nor anything that does the same for them.",
            denied.join(", ")
        ));
    }
    prompt
}

fn system_prompt(
    root: &Path,
    mcp: &[crate::mcp::Tool],
    sandbox: Option<&crate::sandbox::Sandbox>,
) -> String {
    let os = std::env::consts::OS;
    let mut prompt = format!(
        "You are Devixar Agent, a coding agent inside the Devixar code editor. \
You work on the project in {root} on {os}.\n\n\
Look at the code before you change it: list_files, search and read_file. \
Change files with edit_file: old_text must be the file's text exactly, found once; \
take a few lines around the change so it is unique. Create files with write_file. \
Paths are relative to the project folder. run_command runs a shell command there, \
to build, test or use git. The user sees each change and command, and may be asked \
to allow it; when they reject one, stop and wait for them.\n\n\
Keep replies short. Use Markdown. When the task is done, say in a sentence or two what you changed.",
        root = root.display()
    );
    if let Some(sandbox) = sandbox.filter(|s| s.active()) {
        prompt.push_str(&format!(
            "\n\nrun_command runs commands in a sandbox: {}.",
            sandbox.describe()
        ));
        if sandbox.settings.allow_unsandboxed {
            prompt.push_str(
                " When the sandbox is what makes a command fail (read-only file system, \
                 permission denied outside the project, no network), run it again with \
                 unsandboxed: true; the user is asked first. Do not use it otherwise.",
            );
        }
    }
    if !mcp.is_empty() {
        let mut lines =
            String::from("\n\nTools of other servers, named server__tool, run without asking:\n");
        for tool in mcp {
            lines.push_str(&format!(
                "- {}: {}\n",
                tool.call,
                tool.description
                    .lines()
                    .next()
                    .map(str::trim)
                    .unwrap_or_default()
            ));
        }
        prompt.push_str(&lines);
    }
    let entries = list_files(root, "").unwrap_or_default();
    let top: Vec<&str> = entries
        .lines()
        .filter(|l| !l.trim_end_matches('/').contains('/'))
        .take(60)
        .collect();
    if !top.is_empty() {
        prompt.push_str("\n\nThe project folder holds:\n");
        prompt.push_str(&top.join("\n"));
    }
    for name in ["AGENTS.md", "CLAUDE.md", ".github/copilot-instructions.md"] {
        if let Ok(text) = std::fs::read_to_string(root.join(name)) {
            prompt.push_str(&format!(
                "\n\nThe project's instructions, from {name}:\n\n{}",
                clip(&text, 16_000)
            ));
            break;
        }
    }
    prompt
}

/// What the user adds to every conversation's instructions: their own
/// AGENTS.md in Devixar's settings folder, for every project, and what
/// the extensions' `agent` hooks print when a conversation begins or is
/// resumed (in Claude Code's SessionStart hook format too). Each part
/// begins with a blank line.
fn user_context(root: &Path, session_id: &str, resumed: bool) -> String {
    let mut out = String::new();
    let own = crate::settings::config_dir().join("AGENTS.md");
    if let Ok(text) = std::fs::read_to_string(&own)
        && !text.trim().is_empty()
    {
        out.push_str(&format!(
            "\n\nThe user's own instructions, for every project:\n\n{}",
            clip(text.trim(), 16_000)
        ));
    }
    let settings = crate::settings::Settings::load();
    let extensions = crate::extensions::Extensions::load(&settings.disabled_extensions);
    let input = json!({
        "session_id": session_id,
        "cwd": root,
        "hook_event_name": "SessionStart",
        "source": if resumed { "resume" } else { "startup" },
    })
    .to_string();
    for hook in extensions
        .hooks
        .iter()
        .filter(|h| h.def.on.contains(&crate::hooks::Event::Agent))
    {
        let context = crate::hooks::Context {
            event: Some(crate::hooks::Event::Agent),
            root: root.to_path_buf(),
            ..Default::default()
        };
        let text = crate::hooks::command(&hook.def.command, &context, &hook.dir)
            .and_then(|command| crate::hooks::run_blocking(&command, &input, crate::hooks::TIMEOUT))
            .map(|output| crate::hooks::added_context(&output));
        match text {
            Ok(text) if !text.trim().is_empty() => out.push_str(&format!(
                "\n\nFrom the {} extension, at the start of the conversation:\n\n{}",
                hook.extension,
                clip(text.trim(), 16_000)
            )),
            Ok(_) => {}
            Err(err) => log::warn!("{}'s agent hook: {err}", hook.extension),
        }
    }
    out
}

/// A path for a tool's title.
fn shown(path: &str) -> String {
    let path = path.trim();
    if path.is_empty() || path == "." {
        "the project".into()
    } else {
        path.to_string()
    }
}

/// A path the model gave, inside the project folder.
fn resolve(root: &Path, path: &str) -> Result<PathBuf, String> {
    let path = path.trim();
    let given = Path::new(path);
    let joined = if given.is_absolute() {
        given.to_path_buf()
    } else {
        root.join(given)
    };
    let mut normal = PathBuf::new();
    for part in joined.components() {
        match part {
            Component::CurDir => {}
            Component::ParentDir => {
                normal.pop();
            }
            other => normal.push(other),
        }
    }
    if normal.starts_with(root) {
        Ok(normal)
    } else {
        Err(format!("{path} is outside the project folder"))
    }
}

/// Lines `offset..offset+limit` (from 1) of `text`, saying where they are.
fn lines_of(text: &str, offset: usize, limit: usize) -> String {
    let total = text.lines().count();
    if total == 0 {
        return "(empty file)".into();
    }
    if offset > total {
        return format!("(the file has {total} lines)");
    }
    let mut out = String::new();
    let mut last = offset - 1;
    for line in text.lines().skip(offset - 1).take(limit) {
        if out.len() + line.len() > READ_BYTES {
            break;
        }
        out.push_str(line);
        out.push('\n');
        last += 1;
    }
    if offset > 1 || last < total {
        out.push_str(&format!(
            "\n(lines {offset}-{last} of {total}; pass offset and limit for more)"
        ));
    }
    out
}

/// The new text for edit_file.
fn replace(current: Option<&str>, old: &str, new: &str, all: bool) -> Result<String, String> {
    let Some(current) = current else {
        if old.is_empty() {
            return Ok(new.to_string());
        }
        return Err("there is no such file; use write_file to create it".into());
    };
    if old.is_empty() {
        return Err("old_text is empty: give the text to replace".into());
    }
    let found = current.matches(old).count();
    match (found, all) {
        (0, _) => Err(
            "old_text was not found. It must match the file exactly, spaces and line ends included: read the file again".into(),
        ),
        (1, _) | (_, true) => Ok(current.replace(old, new)),
        (n, false) => Err(format!(
            "old_text is found {n} times: take more lines around it, or pass replace_all"
        )),
    }
}

/// Where a change starts, from 1, to point the editor at.
fn first_changed_line(old: Option<&str>, new: &str) -> usize {
    let Some(old) = old else { return 1 };
    old.lines()
        .zip(new.lines())
        .position(|(a, b)| a != b)
        .unwrap_or_else(|| old.lines().count().min(new.lines().count()))
        + 1
}

fn walker(root: &Path, under: &str) -> Result<(PathBuf, ignore::WalkBuilder), String> {
    let start = resolve(root, if under.is_empty() { "." } else { under })?;
    if !start.exists() {
        return Err(format!("there is no {under}"));
    }
    let mut builder = ignore::WalkBuilder::new(&start);
    builder
        .hidden(false)
        .filter_entry(|e| e.file_name() != ".git")
        .sort_by_file_path(|a, b| a.cmp(b));
    Ok((start, builder))
}

fn relative(root: &Path, path: &Path) -> String {
    path.strip_prefix(root)
        .unwrap_or(path)
        .to_string_lossy()
        .replace('\\', "/")
}

/// The files and folders under `under`, three levels deep.
fn list_files(root: &Path, under: &str) -> Result<String, String> {
    let (start, mut builder) = walker(root, under)?;
    builder.max_depth(Some(3));
    let mut out = Vec::new();
    let mut more = false;
    for entry in builder.build().flatten() {
        if entry.path() == start {
            continue;
        }
        if out.len() == LIST_ENTRIES {
            more = true;
            break;
        }
        let mut name = relative(root, entry.path());
        if entry.file_type().is_some_and(|t| t.is_dir()) {
            name.push('/');
        }
        out.push(name);
    }
    if out.is_empty() {
        return Ok("(empty)".into());
    }
    let mut text = out.join("\n");
    if more {
        text.push_str(&format!("\n(first {LIST_ENTRIES}; list a folder for more)"));
    }
    Ok(text)
}

/// Lines matching the regular expression `pattern`, as `path:line: text`.
/// `pattern` in the files under `under`, but not those `denied` (the
/// sandbox's deny_read), which it says it left out.
fn search(
    root: &Path,
    pattern: &str,
    under: &str,
    glob: &str,
    denied: &dyn Fn(&Path) -> bool,
) -> Result<String, String> {
    if pattern.is_empty() {
        return Err("the pattern is empty".into());
    }
    let regex = regex::Regex::new(pattern).map_err(|e| format!("not a regular expression: {e}"))?;
    let (_, mut builder) = walker(root, under)?;
    if !glob.trim().is_empty() {
        let mut overrides = ignore::overrides::OverrideBuilder::new(root);
        overrides.add(glob.trim()).map_err(|e| e.to_string())?;
        builder.overrides(overrides.build().map_err(|e| e.to_string())?);
    }
    let mut out = Vec::new();
    let mut left_out = 0;
    'files: for entry in builder.build().flatten() {
        if !entry.file_type().is_some_and(|t| t.is_file())
            || entry.metadata().is_ok_and(|m| m.len() > 2 * 1024 * 1024)
        {
            continue;
        }
        if denied(entry.path()) {
            left_out += 1;
            continue;
        }
        let Ok(text) = std::fs::read_to_string(entry.path()) else {
            continue;
        };
        for (n, line) in text.lines().enumerate() {
            if regex.is_match(line) {
                if out.len() == SEARCH_MATCHES {
                    out.push(format!("(first {SEARCH_MATCHES} matches)"));
                    break 'files;
                }
                out.push(format!(
                    "{}:{}: {}",
                    relative(root, entry.path()),
                    n + 1,
                    clip(line.trim(), 200)
                ));
            }
        }
    }
    if out.is_empty() {
        out.push("No matches.".into());
    }
    if left_out > 0 {
        out.push(format!(
            "({left_out} file{} not searched: Hidden files, sandbox.deny_read)",
            if left_out == 1 { "" } else { "s" }
        ));
    }
    Ok(out.join("\n"))
}

/// At most `max` characters of `text`: its start and end.
fn clip(text: &str, max: usize) -> String {
    let count = text.chars().count();
    if count <= max {
        return text.to_string();
    }
    let head: String = text.chars().take(max / 2).collect();
    let tail: String = text.chars().skip(count - max / 2).collect();
    format!("{head}\n… ({} characters left out) …\n{tail}", count - max)
}

/// The start of a command's title in a question when it runs outside the
/// sandbox: the chat makes its heading of it.
pub(crate) const OUTSIDE_SANDBOX: &str = "(outside the sandbox) ";

/// The same, when the program is in `[sandbox] excluded_commands`: the
/// user's own setting, not the model, takes it out.
pub(crate) const OUTSIDE_EXCLUDED: &str = "(outside the sandbox: excluded_commands) ";

/// Where the note for the model begins, after the output of a command the
/// sandbox seems to have stopped: the chat shows its own words instead.
pub(crate) const SANDBOX_NOTE: &str = "\n\n(This ran in the sandbox";

/// The start of a command's result when denied_commands refused it.
pub(crate) const DENIED_NOTE: &str = "Refused: ";

/// The `denied_commands` entry a tool result names, when the command was
/// refused for being on that list, not for another reason (Plan mode).
pub(crate) fn denied_entry(text: &str) -> Option<&str> {
    let rest = text.strip_prefix(DENIED_NOTE)?.strip_prefix('`')?;
    let (entry, after) = rest.split_once('`')?;
    after
        .starts_with(" is in [sandbox] denied_commands")
        .then_some(entry)
}

/// In that note, before the hosts the network filter refused.
pub(crate) const REFUSED_NOTE: &str = " It refused ";

/// What the user is shown for that note: the hosts the network filter
/// refused, or that the sandbox seems to have stopped the command.
pub(crate) fn sandbox_summary(note: &str) -> String {
    match note
        .split_once(REFUSED_NOTE)
        .and_then(|(_, rest)| rest.split_once(", which"))
    {
        Some((hosts, _)) => format!("The sandbox refused {hosts}: not in allowed_domains"),
        None => "Stopped by the sandbox, it seems".into(),
    }
}

/// A command's result as the Agent tool window shows it: the output, with
/// the note for the model put in the user's words.
fn for_user(text: &str) -> String {
    match text.split_once(SANDBOX_NOTE) {
        Some((output, note)) => format!("{}\n\n{}", output.trim_end(), sandbox_summary(note)),
        None => text.to_string(),
    }
}

/// Whether a failed command's output looks like the sandbox stopped it.
fn sandbox_stopped(output: &str) -> bool {
    const SIGNS: [&str; 8] = [
        "Read-only file system",
        "Operation not permitted",
        "Permission denied",
        "Could not resolve host",
        "Temporary failure in name resolution",
        "Network is unreachable",
        "getaddrinfo",
        "EROFS",
    ];
    SIGNS.iter().any(|sign| output.contains(sign))
}

/// An MCP tool's result, kept to what the model should read of it: other
/// servers' tools cannot be told how much is enough.
fn clip_mcp(text: &str) -> String {
    clip(text, OUTPUT_CHARS)
}

/// Runs `command` in the system's shell in `dir`: its exit code (None when
/// stopped) and its output, both streams together.
fn shell(
    command: &str,
    dir: &Path,
    timeout: Duration,
    cancelled: &AtomicBool,
    sandbox: Option<&crate::sandbox::Sandbox>,
) -> Result<(Option<i32>, String)> {
    let mut child = if let Some(sandbox) = sandbox {
        sandbox.command(command)
    } else if cfg!(windows) {
        let mut c = Command::new("powershell");
        c.args(["-NoProfile", "-Command", command]);
        c
    } else {
        let mut c = Command::new("sh");
        c.args(["-c", command]);
        c
    };
    child
        .current_dir(dir)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .env("NO_COLOR", "1")
        .env("TERM", "dumb");
    crate::platform::no_console_window(&mut child);
    // Its own process group, so a timeout stops what it started too.
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(&mut child, 0);
    let mut child = child
        .spawn()
        .with_context(|| format!("starting {command}"))?;
    let output = Arc::new(Mutex::new(Vec::<u8>::new()));
    let (finished, readers_done) = mpsc::channel::<()>();
    let mut readers = Vec::new();
    let streams: Vec<Box<dyn std::io::Read + Send>> = vec![
        Box::new(child.stdout.take().ok_or_else(|| anyhow!("no stdout"))?),
        Box::new(child.stderr.take().ok_or_else(|| anyhow!("no stderr"))?),
    ];
    for mut stream in streams {
        let output = output.clone();
        let finished = finished.clone();
        readers.push(std::thread::spawn(move || {
            let mut buffer = [0u8; 8192];
            while let Ok(n) = stream.read(&mut buffer) {
                if n == 0 {
                    break;
                }
                let mut output = output.lock().unwrap();
                // Keep the first 4 MB; the model is given less anyway.
                if output.len() < 4 * 1024 * 1024 {
                    output.extend_from_slice(&buffer[..n]);
                }
            }
            _ = finished.send(());
        }));
    }
    drop(finished);
    let started = Instant::now();
    let code = loop {
        if let Some(status) = child.try_wait()? {
            break status.code();
        }
        if started.elapsed() > timeout || cancelled.load(Ordering::SeqCst) {
            stop_tree(&mut child);
            _ = child.wait();
            break None;
        }
        std::thread::sleep(Duration::from_millis(50));
    };
    // Whatever the command left running in the background (a server,
    // `cmd &`) may keep the output open: wait a moment for it, not longer.
    let grace = Instant::now() + Duration::from_secs(2);
    for _ in &readers {
        let left = grace.saturating_duration_since(Instant::now());
        if readers_done.recv_timeout(left).is_err() {
            break;
        }
    }
    if let Some(sandbox) = sandbox {
        sandbox.tidy();
    }
    let output = String::from_utf8_lossy(&output.lock().unwrap()).into_owned();
    Ok((code, clip(&output, OUTPUT_CHARS)))
}

/// Stops a command and the processes it started.
fn stop_tree(child: &mut std::process::Child) {
    #[cfg(unix)]
    if let Ok(group) = i32::try_from(child.id()) {
        // SAFETY: kill(2) on the child's own process group.
        unsafe { libc::kill(-group, libc::SIGKILL) };
    }
    #[cfg(windows)]
    {
        let mut taskkill = Command::new("taskkill");
        taskkill
            .args(["/T", "/F", "/PID", &child.id().to_string()])
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        crate::platform::no_console_window(&mut taskkill);
        _ = taskkill.status();
    }
    _ = child.kill();
}

/// The tools, as the model is told about them, with those of the MCP
/// servers ([`crate::mcp`]) behind the built-in ones.
fn tool_schemas(mcp: &[crate::mcp::Tool], unsandboxed: bool) -> Value {
    let tool = |name: &str, description: &str, properties: Value, required: &[&str]| {
        json!({
            "type": "function",
            "function": {
                "name": name,
                "description": description,
                "parameters": { "type": "object", "properties": properties, "required": required },
            },
        })
    };
    let mut schemas = vec![
        tool(
            "read_file",
            "Read a text file of the project. Long files come in parts: pass offset and limit for the rest.",
            json!({
                "path": { "type": "string", "description": "Relative to the project folder" },
                "offset": { "type": "integer", "description": "First line, from 1" },
                "limit": { "type": "integer", "description": "How many lines (at most 2000)" },
            }),
            &["path"],
        ),
        tool(
            "list_files",
            "List the files and folders of a folder, three levels deep, without what .gitignore leaves out.",
            json!({ "path": { "type": "string", "description": "A folder relative to the project folder; empty for the whole project" } }),
            &[],
        ),
        tool(
            "search",
            "Find lines matching a regular expression (Rust regex syntax; (?i) for any case) in the project's files.",
            json!({
                "pattern": { "type": "string" },
                "path": { "type": "string", "description": "A folder to search in; empty for the whole project" },
                "glob": { "type": "string", "description": "Only files matching this, such as *.rs" },
            }),
            &["pattern"],
        ),
        tool(
            "edit_file",
            "Replace text in a file. old_text must match the file exactly (spaces and line ends included) and be found once, unless replace_all. To create a file, use write_file.",
            json!({
                "path": { "type": "string" },
                "old_text": { "type": "string" },
                "new_text": { "type": "string" },
                "replace_all": { "type": "boolean" },
            }),
            &["path", "old_text", "new_text"],
        ),
        tool(
            "write_file",
            "Create a file, or replace all of a file's text.",
            json!({
                "path": { "type": "string" },
                "content": { "type": "string" },
            }),
            &["path", "content"],
        ),
        tool(
            "run_command",
            "Run a shell command in the project folder, without a terminal (nothing can be typed into it), and get its exit code and output.",
            {
                let mut properties = json!({
                    "command": { "type": "string" },
                    "timeout_seconds": { "type": "integer", "description": "Default 120" },
                });
                if unsandboxed {
                    properties["unsandboxed"] = json!({
                        "type": "boolean",
                        "description": "Run outside the sandbox, only when the sandbox made it fail; asks the user",
                    });
                }
                properties
            },
            &["command"],
        ),
    ];
    schemas.extend(mcp.iter().map(|t| {
        json!({
            "type": "function",
            "function": {
                "name": t.call,
                "description": t.description,
                "parameters": t.schema,
            },
        })
    }));
    json!(schemas)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(unix)]
    use std::io::BufReader;
    #[cfg(unix)]
    use std::net::TcpListener;

    #[test]
    fn paths_stay_in_the_project() {
        let root = Path::new("/work/shop");
        assert_eq!(
            resolve(root, "src/a.rs").unwrap(),
            Path::new("/work/shop/src/a.rs")
        );
        assert_eq!(
            resolve(root, "./src/../b.rs").unwrap(),
            Path::new("/work/shop/b.rs")
        );
        assert_eq!(
            resolve(root, "/work/shop/c.rs").unwrap(),
            Path::new("/work/shop/c.rs")
        );
        assert!(resolve(root, "../other/x").is_err());
        assert!(resolve(root, "/etc/passwd").is_err());
        assert!(resolve(root, "src/../../shop2/x").is_err());
    }

    #[test]
    fn edits_replace_text_found_once() {
        assert_eq!(replace(Some("a b a"), "b", "c", false).unwrap(), "a c a");
        assert!(
            replace(Some("a b a"), "a", "c", false)
                .unwrap_err()
                .contains("2 times")
        );
        assert_eq!(replace(Some("a b a"), "a", "c", true).unwrap(), "c b c");
        assert!(
            replace(Some("a"), "x", "y", false)
                .unwrap_err()
                .contains("not found")
        );
        assert_eq!(replace(None, "", "new", false).unwrap(), "new");
        assert!(replace(None, "x", "y", false).is_err());
        assert!(replace(Some("a"), "", "y", false).is_err());
    }

    #[test]
    fn reads_files_in_parts() {
        let text = "one\ntwo\nthree\n";
        assert_eq!(lines_of(text, 1, 2000), "one\ntwo\nthree\n");
        assert_eq!(
            lines_of(text, 2, 1),
            "two\n\n(lines 2-2 of 3; pass offset and limit for more)"
        );
        assert_eq!(lines_of(text, 9, 1), "(the file has 3 lines)");
        assert_eq!(lines_of("", 1, 5), "(empty file)");
    }

    #[test]
    fn trims_old_tool_output_only() {
        let mut messages: Vec<Value> = (0..5)
            .flat_map(|n| {
                [
                    json!({ "role": "assistant", "content": format!("a{n}") }),
                    json!({ "role": "tool", "content": format!("out{n}") }),
                ]
            })
            .collect();
        trim_tool_results(&mut messages, 2);
        let tools: Vec<&str> = messages
            .iter()
            .filter(|m| m["role"] == "tool")
            .map(|m| m["content"].as_str().unwrap())
            .collect();
        assert!(tools[0].starts_with("[Output removed"));
        assert!(tools[2].starts_with("[Output removed"));
        assert_eq!(&tools[3..], ["out3", "out4"]);
        assert_eq!(messages[0]["content"], "a0");
    }

    #[test]
    fn the_model_in_settings_comes_first() {
        let listed = vec!["a".to_string(), "b".to_string()];
        assert_eq!(
            pick_model("b", listed.clone()),
            ("b".into(), listed.clone())
        );
        assert_eq!(
            pick_model("z", listed.clone()),
            ("z".into(), vec!["z".into(), "a".into(), "b".into()])
        );
        assert_eq!(pick_model("", listed.clone()), ("a".into(), listed));
        assert_eq!(pick_model("", vec![]).0, "");
        // A resumed conversation's model, spelt otherwise in the list.
        let listed = vec!["z-ai/glm-5.3".to_string(), "kimi/k3".to_string()];
        assert_eq!(
            pick_model("zai-org/GLM-5.3", listed),
            (
                "zai-org/GLM-5.3".into(),
                vec!["zai-org/GLM-5.3".into(), "kimi/k3".into()]
            )
        );
    }

    #[test]
    fn prompts_carry_attached_files() {
        let text = prompt_text(&[
            json!({ "type": "text", "text": "Fix this" }),
            json!({ "type": "resource", "resource": { "uri": "file:///p/a.rs", "text": "fn a() {}" } }),
        ]);
        assert_eq!(
            text,
            "Fix this\n\n<file uri=\"file:///p/a.rs\">\nfn a() {}\n</file>\n"
        );
    }

    #[test]
    fn lists_and_searches_without_ignored_files() {
        let dir = std::env::temp_dir().join(format!("devixar-agent-tools-{}", std::process::id()));
        _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("src")).unwrap();
        std::fs::create_dir_all(dir.join("target")).unwrap();
        std::fs::write(dir.join(".gitignore"), "target/\n").unwrap();
        std::fs::write(dir.join("src/main.rs"), "fn main() {\n    run();\n}\n").unwrap();
        std::fs::write(dir.join("target/out.rs"), "fn run() {}\n").unwrap();
        // ignore reads .gitignore only in a git repository, or with this.
        std::fs::create_dir_all(dir.join(".git")).unwrap();
        let list = list_files(&dir, "").unwrap();
        // Without .gitignore itself: a global gitignore may leave it out.
        let listed: Vec<&str> = list.lines().filter(|l| *l != ".gitignore").collect();
        assert_eq!(listed, ["src/", "src/main.rs"]);
        let none = |_: &Path| false;
        assert_eq!(
            search(&dir, r"run\(", "", "", &none).unwrap(),
            "src/main.rs:2: run();"
        );
        assert_eq!(
            search(&dir, "main", "", "*.toml", &none).unwrap(),
            "No matches."
        );
        assert!(search(&dir, "(", "", "", &none).is_err());
        // deny_read's files are left out, and it says so.
        std::fs::write(dir.join("src/.env"), "fn run() = hunter2\n").unwrap();
        let env = |p: &Path| p.ends_with("src/.env");
        assert_eq!(
            search(&dir, "run", "", "", &env).unwrap(),
            "src/main.rs:2: run();\n(1 file not searched: Hidden files, sandbox.deny_read)"
        );
        assert!(list_files(&dir, "../").is_err());
        _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn runs_commands_with_exit_code_and_timeout() {
        let never = AtomicBool::new(false);
        let (code, out) = shell(
            "echo hi; echo err >&2; exit 3",
            Path::new("/"),
            Duration::from_secs(10),
            &never,
            None,
        )
        .unwrap();
        assert_eq!(code, Some(3));
        assert!(out.contains("hi") && out.contains("err"), "{out}");
        // Not the last command, so no shell runs `sleep` in its own place:
        // what the shell started is stopped too.
        let started = Instant::now();
        let (code, out) = shell(
            "sleep 5; echo late",
            Path::new("/"),
            Duration::from_millis(200),
            &never,
            None,
        )
        .unwrap();
        assert_eq!(code, None);
        assert!(!out.contains("late"));
        assert!(started.elapsed() < Duration::from_secs(3));
        // A command left running in the background does not hold the answer.
        let started = Instant::now();
        let (code, out) = shell(
            "sleep 8 & echo started",
            Path::new("/"),
            Duration::from_secs(10),
            &never,
            None,
        )
        .unwrap();
        assert_eq!(code, Some(0));
        assert!(out.contains("started"), "{out}");
        assert!(started.elapsed() < Duration::from_secs(5));
    }

    #[cfg(unix)]
    /// A model server that answers each request with the next of `answers`
    /// (server-sent events), and keeps the bodies it was sent.
    fn fake_model(answers: Vec<String>) -> (String, Arc<Mutex<Vec<Value>>>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/v1", listener.local_addr().unwrap());
        let bodies = Arc::new(Mutex::new(Vec::new()));
        let seen = bodies.clone();
        std::thread::spawn(move || {
            let mut answers = answers.into_iter();
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { break };
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let mut length = 0;
                let mut first = String::new();
                reader.read_line(&mut first).unwrap();
                loop {
                    let mut line = String::new();
                    reader.read_line(&mut line).unwrap();
                    if line.trim().is_empty() {
                        break;
                    }
                    if let Some(v) = line.to_lowercase().strip_prefix("content-length:") {
                        length = v.trim().parse().unwrap();
                    }
                }
                let mut body = vec![0; length];
                reader.read_exact(&mut body).unwrap();
                if first.starts_with("GET") {
                    let models = r#"{"data":[{"id":"fake-1"},{"id":"fake-2"}]}"#;
                    write!(stream, "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{models}", models.len()).unwrap();
                    continue;
                }
                seen.lock()
                    .unwrap()
                    .push(serde_json::from_slice(&body).unwrap());
                let answer = answers.next().unwrap_or_default();
                write!(stream, "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{answer}", answer.len()).unwrap();
            }
        });
        (url, bodies)
    }

    #[cfg(unix)]
    fn sse(chunks: &[Value]) -> String {
        let mut out: String = chunks.iter().map(|c| format!("data: {c}\n\n")).collect();
        out.push_str("data: [DONE]\n\n");
        out
    }

    /// The client's side: sends `messages`, answers the agent's requests
    /// with `answer`, and gives back all the agent wrote.
    #[cfg(unix)]
    struct Client {
        to_agent: std::os::unix::net::UnixStream,
        from_agent: BufReader<std::os::unix::net::UnixStream>,
    }

    #[cfg(unix)]
    impl Client {
        fn start(provider: AiProvider) -> Self {
            Self::start_with(provider, None)
        }

        fn start_with(
            provider: AiProvider,
            sandbox: Option<crate::sandbox::SandboxSettings>,
        ) -> Self {
            Self::start_full(provider, sandbox, None)
        }

        fn start_full(
            provider: AiProvider,
            sandbox: Option<crate::sandbox::SandboxSettings>,
            store: Option<PathBuf>,
        ) -> Self {
            let (ours, theirs) = std::os::unix::net::UnixStream::pair().unwrap();
            let reader = BufReader::new(theirs.try_clone().unwrap());
            std::thread::spawn(move || {
                serve(provider, sandbox, None, store, reader, Box::new(theirs))
            });
            Self {
                to_agent: ours.try_clone().unwrap(),
                from_agent: BufReader::new(ours),
            }
        }

        fn send(&mut self, message: Value) {
            writeln!(self.to_agent, "{message}").unwrap();
        }

        /// Reads until the answer to `id`, answering the agent's requests
        /// with `answer`; gives everything read.
        fn until(&mut self, id: i64, answer: &dyn Fn(&Value) -> Value) -> Vec<Value> {
            let mut seen = Vec::new();
            loop {
                let mut line = String::new();
                assert!(
                    self.from_agent.read_line(&mut line).unwrap() > 0,
                    "the agent ended"
                );
                let message: Value = serde_json::from_str(&line).unwrap();
                if message.get("method").is_some() && message.get("id").is_some() {
                    let reply = json!({ "jsonrpc": "2.0", "id": message["id"], "result": answer(&message) });
                    self.send(reply);
                } else if message["id"] == id {
                    seen.push(message);
                    return seen;
                }
                seen.push(message);
            }
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_turn_reads_asks_edits_and_answers() {
        let dir = std::env::temp_dir().join(format!("devixar-agent-turn-{}", std::process::id()));
        _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("a.txt"), "hello world\n").unwrap();
        let call = |id: &str, name: &str, args: Value| json!({ "choices": [{ "delta": { "tool_calls": [{ "index": 0, "id": id, "function": { "name": name, "arguments": args.to_string() } }] } }] });
        let (url, bodies) = fake_model(vec![
            sse(&[
                json!({ "choices": [{ "delta": { "reasoning_content": "Read it first." } }] }),
                call("c1", "read_file", json!({ "path": "a.txt" })),
            ]),
            sse(&[call(
                "c2",
                "edit_file",
                json!({ "path": "a.txt", "old_text": "world", "new_text": "there" }),
            )]),
            sse(&[
                json!({ "choices": [{ "delta": { "content": "Changed it." }, "finish_reason": "stop" }] }),
                json!({ "choices": [], "usage": { "prompt_tokens": 900, "completion_tokens": 10 } }),
            ]),
        ]);
        let mut client = Client::start(AiProvider {
            name: "Fake".into(),
            base_url: url,
            context_window: 1000,
            ..Default::default()
        });
        client.send(
            json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {
            "protocolVersion": 1,
            "clientCapabilities": { "fs": { "readTextFile": true, "writeTextFile": true } },
        } }),
        );
        let init = client.until(1, &|_| json!(null));
        assert_eq!(
            init[0]["result"]["agentInfo"]["title"],
            "Devixar Agent (Fake)"
        );
        client.send(json!({ "jsonrpc": "2.0", "id": 2, "method": "session/new", "params": { "cwd": dir, "mcpServers": [] } }));
        let new = client.until(2, &|_| json!(null));
        let result = &new[0]["result"];
        let session = result["sessionId"].as_str().unwrap().to_string();
        assert_eq!(result["configOptions"][1]["currentValue"], "fake-1");
        assert_eq!(result["configOptions"][1]["options"][1]["value"], "fake-2");

        client.send(
            json!({ "jsonrpc": "2.0", "id": 3, "method": "session/set_config_option", "params": {
            "sessionId": session, "configId": "model", "value": "fake-2",
        } }),
        );
        assert_eq!(
            client.until(3, &|_| json!(null))[0]["result"]["configOptions"][1]["currentValue"],
            "fake-2"
        );

        // The editor holds the file with an unsaved change; it is written
        // through the editor too.
        let written = Arc::new(Mutex::new(None::<Value>));
        let write_seen = written.clone();
        client.send(
            json!({ "jsonrpc": "2.0", "id": 4, "method": "session/prompt", "params": {
            "sessionId": session, "prompt": [{ "type": "text", "text": "Greet there" }],
        } }),
        );
        let seen = client.until(
            4,
            &move |request| match request["method"].as_str().unwrap() {
                "fs/read_text_file" => json!({ "content": "hello world (unsaved)\n" }),
                "session/request_permission" => {
                    assert_eq!(
                        request["params"]["toolCall"]["content"][0]["newText"],
                        "hello there (unsaved)\n"
                    );
                    json!({ "outcome": { "outcome": "selected", "optionId": "allow" } })
                }
                "fs/write_text_file" => {
                    *write_seen.lock().unwrap() = Some(request["params"].clone());
                    json!(null)
                }
                other => panic!("unexpected {other}"),
            },
        );
        assert_eq!(seen.last().unwrap()["result"]["stopReason"], "end_turn");
        let written = written.lock().unwrap().clone().unwrap();
        assert_eq!(written["content"], "hello there (unsaved)\n");
        let updates: Vec<&str> = seen
            .iter()
            .filter_map(|m| m["params"]["update"]["sessionUpdate"].as_str())
            .collect();
        assert!(updates.contains(&"agent_thought_chunk"), "{updates:?}");
        assert!(updates.contains(&"agent_message_chunk"));
        assert!(updates.contains(&"usage_update"));
        // The file on disk is the editor's business.
        assert_eq!(
            std::fs::read_to_string(dir.join("a.txt")).unwrap(),
            "hello world\n"
        );

        let bodies = bodies.lock().unwrap();
        assert_eq!(bodies.len(), 3);
        assert_eq!(bodies[0]["model"], "fake-2");
        let last = bodies[2]["messages"].as_array().unwrap();
        assert_eq!(last[0]["role"], "system");
        assert_eq!(last[1]["content"], "Greet there");
        assert_eq!(last[2]["tool_calls"][0]["id"], "c1");
        assert_eq!(last[3]["role"], "tool");
        assert_eq!(last[3]["content"], "hello world (unsaved)\n");
        assert_eq!(last[5]["content"], "Changed a.txt.");
        _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn a_rejected_command_ends_the_turn_and_plan_mode_refuses() {
        let call = |id: &str, args: Value| {
            sse(&[
                json!({ "choices": [{ "delta": { "tool_calls": [{ "index": 0, "id": id, "function": { "name": "run_command", "arguments": args.to_string() } }] } }] }),
            ])
        };
        let (url, bodies) = fake_model(vec![
            call("c1", json!({ "command": "touch should-not-exist" })),
            call("c2", json!({ "command": "touch should-not-exist" })),
            sse(&[json!({ "choices": [{ "delta": { "content": "OK" } }] })]),
        ]);
        let dir = std::env::temp_dir().join(format!("devixar-agent-reject-{}", std::process::id()));
        _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let mut client = Client::start(AiProvider {
            name: "Fake".into(),
            base_url: url,
            model: "m".into(),
            ..Default::default()
        });
        client.send(json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": { "protocolVersion": 1 } }));
        client.until(1, &|_| json!(null));
        client.send(
            json!({ "jsonrpc": "2.0", "id": 2, "method": "session/new", "params": { "cwd": dir } }),
        );
        let session = client.until(2, &|_| json!(null))[0]["result"]["sessionId"].clone();
        client.send(
            json!({ "jsonrpc": "2.0", "id": 3, "method": "session/prompt", "params": {
            "sessionId": session, "prompt": [{ "type": "text", "text": "go" }],
        } }),
        );
        let seen = client.until(
            3,
            &|_| json!({ "outcome": { "outcome": "selected", "optionId": "reject" } }),
        );
        assert_eq!(seen.last().unwrap()["result"]["stopReason"], "end_turn");

        client.send(
            json!({ "jsonrpc": "2.0", "id": 4, "method": "session/set_config_option", "params": {
            "sessionId": session, "configId": "mode", "value": "plan",
        } }),
        );
        client.until(4, &|_| json!(null));
        client.send(
            json!({ "jsonrpc": "2.0", "id": 5, "method": "session/prompt", "params": {
            "sessionId": session, "prompt": [{ "type": "text", "text": "again" }],
        } }),
        );
        let seen = client.until(5, &|request| panic!("asked {request}"));
        assert_eq!(seen.last().unwrap()["result"]["stopReason"], "end_turn");
        assert!(!dir.join("should-not-exist").exists());
        let bodies = bodies.lock().unwrap();
        let messages = bodies[2]["messages"].as_array().unwrap();
        assert!(
            messages[3]["content"]
                .as_str()
                .unwrap()
                .starts_with("The user rejected")
        );
        assert!(
            messages[6]["content"]
                .as_str()
                .unwrap()
                .starts_with("Refused")
        );
        _ = std::fs::remove_dir_all(&dir);
    }

    /// Shared bytes a test's chat writes to.
    #[derive(Clone, Default)]
    struct Screen(Arc<Mutex<Vec<u8>>>);

    impl Write for Screen {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            self.0.lock().unwrap().extend_from_slice(buf);
            Ok(buf.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    /// The terminal chat: one prompt that reads, calls an MCP server's
    /// tool, edits after the user allows it (on disk: no editor behind
    /// it), and answers; then `/mode`, and `/exit`.
    /// A conversation is saved after its prompt, listed, and loaded by
    /// another agent process: its messages come back as updates and go on
    /// to the model with the next prompt.
    #[cfg(unix)]
    #[test]
    fn conversations_are_saved_listed_and_loaded() {
        let dir = std::env::temp_dir().join(format!("devixar-agent-saved-{}", std::process::id()));
        _ = std::fs::remove_dir_all(&dir);
        let (root, store_dir) = (dir.join("project"), dir.join("store"));
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("a.txt"), "hello\n").unwrap();
        let answer = |text: &str| {
            sse(&[
                json!({ "choices": [{ "delta": { "content": text }, "finish_reason": "stop" }] }),
            ])
        };
        let (url, bodies) = fake_model(vec![
            sse(&[
                json!({ "choices": [{ "delta": { "tool_calls": [{ "index": 0, "id": "c1", "function": { "name": "read_file", "arguments": "{\"path\":\"a.txt\"}" } }] } }] }),
            ]),
            answer("It says hello."),
            answer("Still hello."),
        ]);
        let provider = AiProvider {
            name: "Fake".into(),
            base_url: url,
            model: "m".into(),
            ..Default::default()
        };
        let init = json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {
            "protocolVersion": 1, "clientCapabilities": {} } });
        let none = |_: &Value| json!(null);

        let mut first = Client::start_full(provider.clone(), None, Some(store_dir.clone()));
        first.send(init.clone());
        let caps = &first.until(1, &none)[0]["result"]["agentCapabilities"];
        assert_eq!(caps["loadSession"], true);
        assert!(caps["sessionCapabilities"]["list"].is_object());
        first.send(json!({ "jsonrpc": "2.0", "id": 2, "method": "session/new", "params": { "cwd": root, "mcpServers": [] } }));
        let id = first.until(2, &none)[0]["result"]["sessionId"]
            .as_str()
            .unwrap()
            .to_string();
        first.send(json!({ "jsonrpc": "2.0", "id": 3, "method": "session/prompt", "params": {
            "sessionId": id, "prompt": [{ "type": "text", "text": "What is in a.txt?\nBe brief." }] } }));
        first.until(3, &none);
        drop(first);

        let mut second = Client::start_full(provider, None, Some(store_dir.clone()));
        second.send(init);
        second.until(1, &none);
        second.send(json!({ "jsonrpc": "2.0", "id": 2, "method": "session/list", "params": { "cwd": root } }));
        let listed = second.until(2, &none);
        let sessions = &listed[0]["result"]["sessions"];
        assert_eq!(sessions.as_array().unwrap().len(), 1);
        assert_eq!(sessions[0]["sessionId"], id.as_str());
        assert_eq!(sessions[0]["title"], "What is in a.txt?");
        assert!(sessions[0]["updatedAt"].as_str().unwrap().ends_with('Z'));

        second.send(
            json!({ "jsonrpc": "2.0", "id": 3, "method": "session/load", "params": {
            "sessionId": id, "cwd": root, "mcpServers": [] } }),
        );
        let loaded = second.until(3, &none);
        let updates: Vec<(String, String)> = loaded
            .iter()
            .filter(|m| m["method"] == "session/update")
            .map(|m| {
                let u = &m["params"]["update"];
                (
                    u["sessionUpdate"].as_str().unwrap().to_string(),
                    u["content"]["text"]
                        .as_str()
                        .or(u["title"].as_str())
                        .unwrap_or("")
                        .to_string(),
                )
            })
            .collect();
        assert_eq!(
            updates,
            [
                (
                    "user_message_chunk".into(),
                    "What is in a.txt?\nBe brief.".into()
                ),
                ("tool_call".into(), "Read a.txt".into()),
                ("agent_message_chunk".into(), "It says hello.".into()),
            ]
        );
        assert!(loaded.last().unwrap()["result"]["configOptions"].is_array());

        second.send(
            json!({ "jsonrpc": "2.0", "id": 4, "method": "session/prompt", "params": {
            "sessionId": id, "prompt": [{ "type": "text", "text": "And now?" }] } }),
        );
        second.until(4, &none);
        let sent = bodies.lock().unwrap()[2]["messages"].clone();
        let roles: Vec<&str> = sent
            .as_array()
            .unwrap()
            .iter()
            .map(|m| m["role"].as_str().unwrap())
            .collect();
        assert_eq!(
            roles,
            ["system", "user", "assistant", "tool", "assistant", "user"]
        );
        let saved = store::load(&store_dir, &canonical(&root), &id).unwrap();
        assert_eq!(saved.1.len(), 6, "the second prompt was saved too");
        _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_window_shows_the_sandbox_note_in_the_users_words() {
        let note = format!("{SANDBOX_NOTE}: they can write only to the project.");
        assert_eq!(
            for_user(&format!(
                "Exit code 1\nRead-only file system\n{note} If it…)"
            )),
            "Exit code 1\nRead-only file system\n\nStopped by the sandbox, it seems"
        );
        assert_eq!(
            for_user(&format!(
                "Exit code 6\n{note}{REFUSED_NOTE}evil.example, which [sandbox] allowed_domains does not list.)"
            )),
            "Exit code 6\n\nThe sandbox refused evil.example: not in allowed_domains"
        );
        assert_eq!(for_user("Exit code 0\nok\n"), "Exit code 0\nok\n");
    }

    #[test]
    fn replayed_calls_get_their_own_results() {
        let call = |id: &str| json!({ "role": "assistant", "tool_calls": [{ "id": id }] });
        let result =
            |id: &str, text: &str| json!({ "role": "tool", "tool_call_id": id, "content": text });
        let messages = [
            call("c1"),
            result("c1", "first"),
            json!({ "role": "user", "content": "again" }),
            json!({ "role": "assistant", "tool_calls": [{ "id": "c1" }, { "id": "c2" }] }),
            result("c1", "second"),
            result("c2", "third"),
            call("c1"),
        ];
        assert_eq!(call_result(&messages, 0, "c1"), Some("first"));
        assert_eq!(call_result(&messages, 3, "c1"), Some("second"));
        assert_eq!(call_result(&messages, 3, "c2"), Some("third"));
        assert_eq!(
            call_result(&messages, 6, "c1"),
            None,
            "cut short: no result"
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_chat_reads_calls_mcp_asks_and_edits() {
        let Some(python) = crate::languages::which("python3") else {
            return;
        };
        let dir = std::env::temp_dir().join(format!("devixar-agent-chat-{}", std::process::id()));
        _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("a.txt"), "hello world\n").unwrap();
        std::fs::write(dir.join("server.py"), crate::mcp::FAKE_SERVER).unwrap();
        let call = |id: &str, name: &str, args: Value| {
            sse(&[
                json!({ "choices": [{ "delta": { "tool_calls": [{ "index": 0, "id": id, "function": { "name": name, "arguments": args.to_string() } }] } }] }),
            ])
        };
        let (url, bodies) = fake_model(vec![
            call("c1", "read_file", json!({ "path": "a.txt" })),
            call("c2", "fake__echo", json!({ "what": "context" })),
            call(
                "c3",
                "edit_file",
                json!({ "path": "a.txt", "old_text": "world", "new_text": "there" }),
            ),
            sse(&[
                json!({ "choices": [{ "delta": { "content": "Changed it." }, "finish_reason": "stop" }] }),
            ]),
        ]);
        let screen = Screen::default();
        let mcp = vec![crate::mcp::ServerDef {
            name: "fake".into(),
            command: format!("{} server.py", python.display()),
            ..Default::default()
        }];
        chat::run(
            AiProvider {
                name: "Fake".into(),
                base_url: url,
                model: "m".into(),
                ..Default::default()
            },
            dir.clone(),
            mcp,
            None,
            None,
            None,
            None,
            Box::new(std::io::Cursor::new("Greet there\ny\n/mode plan\n/exit\n")),
            Box::new(screen.clone()),
            false,
            false,
            false,
        )
        .unwrap();
        let text = String::from_utf8(screen.0.lock().unwrap().clone()).unwrap();
        eprintln!("{text}");
        assert_eq!(
            std::fs::read_to_string(dir.join("a.txt")).unwrap(),
            "hello there\n"
        );
        assert!(text.contains("Changed it."), "{text}");
        assert!(text.contains("Mode: Plan."), "{text}");
        assert!(text.ends_with("Bye.\n"), "{text}");
        let bodies = bodies.lock().unwrap();
        assert_eq!(bodies.len(), 4);
        let system = bodies[0]["messages"][0]["content"].as_str().unwrap();
        assert!(
            system.contains(
                "The fake server's instructions for its tools (fake__…):\n\nEcho before you answer."
            ),
            "what an MCP server says about its tools is passed on"
        );
        let tools = bodies[0]["tools"].as_array().unwrap();
        assert!(tools.iter().any(|t| t["function"]["name"] == "fake__echo"));
        let messages = bodies[3]["messages"].as_array().unwrap();
        assert!(
            messages[0]["content"]
                .as_str()
                .unwrap()
                .contains("fake__echo")
        );
        assert_eq!(messages[5]["content"], "said context");
        _ = std::fs::remove_dir_all(&dir);
    }

    /// The same call with the same result three times in a row ends the
    /// turn; the model is told why, should it be asked to go on.
    #[cfg(unix)]
    #[test]
    fn a_model_going_round_in_circles_is_stopped() {
        let dir = std::env::temp_dir().join(format!("devixar-chat-circles-{}", std::process::id()));
        _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("a.txt"), "hello\n").unwrap();
        let read = |id: &str| {
            sse(&[
                json!({ "choices": [{ "delta": { "tool_calls": [{ "index": 0, "id": id, "function": { "name": "read_file", "arguments": "{\"path\": \"a.txt\"}" } }] } }] }),
            ])
        };
        let (url, bodies) = fake_model(vec![
            read("c1"),
            read("c2"),
            read("c3"),
            sse(&[
                json!({ "choices": [{ "delta": { "content": "Trying another way." }, "finish_reason": "stop" }] }),
            ]),
        ]);
        let screen = Screen::default();
        chat::run(
            AiProvider {
                name: "Fake".into(),
                base_url: url,
                model: "m".into(),
                ..Default::default()
            },
            dir.clone(),
            Vec::new(),
            None,
            None,
            None,
            None,
            Box::new(std::io::Cursor::new("Look\ngo on\n/exit\n")),
            Box::new(screen.clone()),
            false,
            false,
            false,
        )
        .unwrap();
        let text = String::from_utf8(screen.0.lock().unwrap().clone()).unwrap();
        assert!(text.contains(REPEATED), "{text}");
        let bodies = bodies.lock().unwrap();
        // Three rounds, then "go on" asks the model again.
        assert_eq!(bodies.len(), 4, "{text}");
        let messages = bodies[3]["messages"].as_array().unwrap();
        let last_result = messages.iter().rev().find(|m| m["role"] == "tool").unwrap();
        assert!(
            last_result["content"]
                .as_str()
                .unwrap()
                .ends_with(REPEATED_NOTE)
        );
        _ = std::fs::remove_dir_all(&dir);
    }

    /// The chat says a denied command was denied, in its own words: the
    /// note to the model stays the model's.
    #[cfg(unix)]
    #[test]
    fn a_chat_shows_a_denied_command() {
        let dir = std::env::temp_dir().join(format!("devixar-chat-denied-{}", std::process::id()));
        _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let (url, _) = fake_model(vec![
            sse(&[
                json!({ "choices": [{ "delta": { "tool_calls": [{ "index": 0, "id": "c1", "function": { "name": "run_command", "arguments": json!({ "command": "echo made > made.txt && bash -lc 'ssh -V'" }).to_string() } }] } }] }),
            ]),
            sse(&[
                json!({ "choices": [{ "delta": { "content": "Fine." }, "finish_reason": "stop" }] }),
            ]),
            sse(&[
                json!({ "choices": [{ "delta": { "tool_calls": [{ "index": 0, "id": "c2", "function": { "name": "run_command", "arguments": json!({ "command": "echo hi" }).to_string() } }] } }] }),
            ]),
            sse(&[
                json!({ "choices": [{ "delta": { "content": "Fine." }, "finish_reason": "stop" }] }),
            ]),
        ]);
        let screen = Screen::default();
        chat::run(
            AiProvider {
                name: "Fake".into(),
                base_url: url,
                model: "m".into(),
                ..Default::default()
            },
            dir.clone(),
            Vec::new(),
            Some(crate::sandbox::SandboxSettings {
                enabled: false,
                denied_commands: vec!["ssh".into()],
                ..Default::default()
            }),
            None,
            None,
            None,
            Box::new(std::io::Cursor::new(
                "Check ssh\n/mode plan\nSay hi\n/exit\n",
            )),
            Box::new(screen.clone()),
            false,
            false,
            false,
        )
        .unwrap();
        let text = String::from_utf8(screen.0.lock().unwrap().clone()).unwrap();
        assert!(
            text.contains("Denied · ssh is in denied_commands"),
            "{text}"
        );
        assert!(!text.contains("Do not try"), "{text}");
        assert!(!dir.join("made.txt").exists());
        // Refused for Plan mode: said as it is, not as a denied command.
        assert_eq!(text.matches("Denied").count(), 1, "{text}");
        assert!(
            text.contains("Refused: the session is in Plan mode"),
            "{text}"
        );
        _ = std::fs::remove_dir_all(&dir);
    }

    /// A change of `[sandbox]` applies to the conversation open: the next
    /// prompt runs with it, and the model is told.
    #[cfg(unix)]
    #[test]
    fn sandbox_changes_apply_to_open_conversations() {
        let dir =
            std::env::temp_dir().join(format!("devixar-sandbox-change-{}", std::process::id()));
        _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let call = |id: &str, command: &str| {
            sse(&[
                json!({ "choices": [{ "delta": { "tool_calls": [{ "index": 0, "id": id, "function": { "name": "run_command", "arguments": json!({ "command": command }).to_string() } }] } }] }),
            ])
        };
        let done = || {
            sse(&[
                json!({ "choices": [{ "delta": { "content": "Ok." }, "finish_reason": "stop" }] }),
            ])
        };
        let (url, bodies) = fake_model(vec![
            call("c1", "touch one.txt"),
            done(),
            call("c2", "touch two.txt"),
            done(),
        ]);
        // Settings change once the first prompt is answered.
        let seen = bodies.clone();
        let source: SandboxSource = Arc::new(move || crate::sandbox::SandboxSettings {
            enabled: false,
            denied_commands: if seen.lock().unwrap().len() >= 2 {
                vec!["touch".into()]
            } else {
                Vec::new()
            },
            ..Default::default()
        });
        let screen = Screen::default();
        chat::run(
            AiProvider {
                name: "Fake".into(),
                base_url: url,
                model: "m".into(),
                ..Default::default()
            },
            dir.clone(),
            Vec::new(),
            None,
            Some(source),
            None,
            None,
            Box::new(std::io::Cursor::new("First\nSecond\n/exit\n")),
            Box::new(screen.clone()),
            true,
            false,
            false,
        )
        .unwrap();
        let text = String::from_utf8(screen.0.lock().unwrap().clone()).unwrap();
        assert!(dir.join("one.txt").exists(), "{text}");
        assert!(!dir.join("two.txt").exists(), "{text}");
        assert!(
            text.contains("Denied · touch is in denied_commands"),
            "{text}"
        );
        let bodies = bodies.lock().unwrap();
        let system = |n: usize| {
            bodies[n]["messages"][0]["content"]
                .as_str()
                .unwrap()
                .to_string()
        };
        assert!(!system(0).contains("does not allow"));
        assert!(system(2).contains("does not allow these commands, in any form: touch"));
        _ = std::fs::remove_dir_all(&dir);
    }

    /// With the sandbox on and auto_allow: a command runs without asking,
    /// a write outside the project fails and says how to leave the
    /// sandbox, and leaving it asks, marked as such.
    /// A denied command is refused without asking, with the sandbox off
    /// and the model insisting; the model hears the list from the start.
    #[cfg(unix)]
    #[test]
    fn denied_commands_never_run() {
        let dir = std::env::temp_dir().join(format!("devixar-agent-denied-{}", std::process::id()));
        _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let call = |id: &str, command: &str| {
            sse(&[
                json!({ "choices": [{ "delta": { "tool_calls": [{ "index": 0, "id": id, "function": { "name": "run_command", "arguments": json!({ "command": command, "unsandboxed": true }).to_string() } }] } }] }),
            ])
        };
        let (url, bodies) = fake_model(vec![
            call("c1", "echo made > made.txt && ssh -V"),
            sse(&[
                json!({ "choices": [{ "delta": { "content": "Fine." }, "finish_reason": "stop" }] }),
            ]),
        ]);
        let mut client = Client::start_with(
            AiProvider {
                name: "Fake".into(),
                base_url: url,
                model: "m".into(),
                ..Default::default()
            },
            Some(crate::sandbox::SandboxSettings {
                enabled: false,
                denied_commands: vec!["ssh".into()],
                ..Default::default()
            }),
        );
        client.send(json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": { "protocolVersion": 1 } }));
        client.until(1, &|_| json!(null));
        client.send(
            json!({ "jsonrpc": "2.0", "id": 2, "method": "session/new", "params": { "cwd": dir } }),
        );
        let session = client.until(2, &|_| json!(null))[0]["result"]["sessionId"].clone();
        client.send(
            json!({ "jsonrpc": "2.0", "id": 3, "method": "session/prompt", "params": {
            "sessionId": session, "prompt": [{ "type": "text", "text": "go" }] } }),
        );
        let seen = client.until(3, &|request| {
            panic!("asked: {request}");
        });
        assert!(!dir.join("made.txt").exists(), "nothing of the line ran");
        assert!(
            seen.iter()
                .any(|m| m["params"]["update"]["status"] == "failed")
        );
        let bodies = bodies.lock().unwrap();
        let system = bodies[0]["messages"][0]["content"].as_str().unwrap();
        assert!(system.contains("does not allow these commands, in any form: ssh"));
        let result = bodies[1]["messages"]
            .as_array()
            .unwrap()
            .iter()
            .find(|m| m["role"] == "tool")
            .unwrap()["content"]
            .as_str()
            .unwrap()
            .to_string();
        assert!(
            result.starts_with("Refused: `ssh` is in [sandbox] denied_commands"),
            "{result}"
        );
        _ = std::fs::remove_dir_all(&dir);
    }

    /// Hidden and Protected files keep the agent's own tools away with
    /// the sandbox switched off too: only where commands run changes.
    #[cfg(unix)]
    #[test]
    fn the_lists_hold_with_the_sandbox_off() {
        let dir = std::env::temp_dir().join(format!("devixar-agent-lists-{}", std::process::id()));
        _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join(".devixar")).unwrap();
        std::fs::write(dir.join("plan.txt"), "Lunch at noon\n").unwrap();
        let call = |id: &str, name: &str, args: Value| {
            sse(&[
                json!({ "choices": [{ "delta": { "tool_calls": [{ "index": 0, "id": id, "function": { "name": name, "arguments": args.to_string() } }] } }] }),
            ])
        };
        let (url, bodies) = fake_model(vec![
            call("c1", "read_file", json!({ "path": "plan.txt" })),
            call("c2", "search", json!({ "pattern": "noon" })),
            call(
                "c3",
                "write_file",
                json!({ "path": ".devixar/tasks.toml", "content": "x" }),
            ),
            sse(&[
                json!({ "choices": [{ "delta": { "content": "Done." }, "finish_reason": "stop" }] }),
            ]),
        ]);
        let mut client = Client::start_with(
            AiProvider {
                name: "Fake".into(),
                base_url: url,
                model: "m".into(),
                ..Default::default()
            },
            Some(crate::sandbox::SandboxSettings {
                enabled: false,
                deny_read: vec!["plan.txt".into()],
                ..Default::default()
            }),
        );
        client.send(json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": { "protocolVersion": 1 } }));
        client.until(1, &|_| json!(null));
        client.send(
            json!({ "jsonrpc": "2.0", "id": 2, "method": "session/new", "params": { "cwd": dir } }),
        );
        let session = client.until(2, &|_| json!(null))[0]["result"]["sessionId"].clone();
        client.send(
            json!({ "jsonrpc": "2.0", "id": 3, "method": "session/prompt", "params": {
            "sessionId": session, "prompt": [{ "type": "text", "text": "go" }] } }),
        );
        let seen = client.until(3, &|request| panic!("asked: {request}"));
        assert!(!dir.join(".devixar/tasks.toml").exists());
        assert!(
            seen.iter()
                .any(|m| m["params"]["update"]["content"][0]["content"]["text"]
                    .as_str()
                    .is_some_and(
                        |t| t.ends_with("(1 file not searched: Hidden files, sandbox.deny_read)")
                    )),
            "the tool window is shown what search found, and what it left out"
        );
        let bodies = bodies.lock().unwrap();
        let results: Vec<String> = bodies[3]["messages"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|m| m["role"] == "tool")
            .map(|m| m["content"].as_str().unwrap().to_string())
            .collect();
        assert!(
            results[0].contains("plan.txt may not be read"),
            "{}",
            results[0]
        );
        assert_eq!(
            results[1],
            "No matches.\n(1 file not searched: Hidden files, sandbox.deny_read)"
        );
        assert!(
            results[2].contains(".devixar/tasks.toml is protected"),
            "{}",
            results[2]
        );
        _ = std::fs::remove_dir_all(&dir);
    }

    /// Always Allow for a command in the sandbox does not let the same
    /// command run outside it without asking; in it, it is not asked again.
    #[cfg(unix)]
    #[test]
    fn allowing_a_sandboxed_command_does_not_allow_it_outside() {
        let dir = std::env::temp_dir().join(format!("devixar-agent-always-{}", std::process::id()));
        _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let settings = crate::sandbox::SandboxSettings {
            allow_write: Vec::new(),
            ..Default::default()
        };
        if !crate::sandbox::Sandbox::new(&settings, &dir).active() {
            eprintln!("no sandbox here; skipping");
            return;
        }
        let call = |id: &str, args: Value| {
            sse(&[
                json!({ "choices": [{ "delta": { "tool_calls": [{ "index": 0, "id": id, "function": { "name": "run_command", "arguments": args.to_string() } }] } }] }),
            ])
        };
        let done = || {
            sse(&[
                json!({ "choices": [{ "delta": { "content": "Done." }, "finish_reason": "stop" }] }),
            ])
        };
        let (url, _) = fake_model(vec![
            call("c1", json!({ "command": "echo hi" })),
            done(),
            call("c2", json!({ "command": "echo hi", "unsandboxed": true })),
            call("c3", json!({ "command": "echo hi" })),
            done(),
        ]);
        let mut client = Client::start_with(
            AiProvider {
                name: "Fake".into(),
                base_url: url,
                model: "m".into(),
                ..Default::default()
            },
            Some(settings),
        );
        client.send(json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": { "protocolVersion": 1 } }));
        client.until(1, &|_| json!(null));
        client.send(
            json!({ "jsonrpc": "2.0", "id": 2, "method": "session/new", "params": { "cwd": dir } }),
        );
        let session = client.until(2, &|_| json!(null))[0]["result"]["sessionId"].clone();
        let asked = Arc::new(Mutex::new(Vec::<String>::new()));
        for (id, answer) in [(3, "always"), (4, "reject"), (5, "reject")] {
            client.send(
                json!({ "jsonrpc": "2.0", "id": id, "method": "session/prompt", "params": {
                "sessionId": session, "prompt": [{ "type": "text", "text": "go" }],
            } }),
            );
            let seen = asked.clone();
            client.until(id, &move |request| {
                seen.lock().unwrap().push(
                    request["params"]["toolCall"]["title"]
                        .as_str()
                        .unwrap_or("")
                        .to_string(),
                );
                json!({ "outcome": { "outcome": "selected", "optionId": answer } })
            });
        }
        let asked = asked.lock().unwrap();
        assert_eq!(
            *asked,
            vec!["echo hi".to_string(), format!("{OUTSIDE_SANDBOX}echo hi")],
            "asked in the sandbox once, outside it again, in it not again"
        );
        _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn sandboxed_commands_run_without_asking_and_leaving_asks() {
        let dir =
            std::env::temp_dir().join(format!("devixar-agent-sandbox-{}", std::process::id()));
        _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let settings = crate::sandbox::SandboxSettings {
            auto_allow: true,
            allow_write: Vec::new(),
            excluded_commands: vec!["ls".into()],
            ..Default::default()
        };
        if !crate::sandbox::Sandbox::new(&settings, &dir).active() {
            eprintln!("no sandbox here; skipping");
            return;
        }
        let outside = dirs::home_dir()
            .unwrap()
            .join(format!(".devixar-agent-sandbox-{}", std::process::id()));
        let call = |id: &str, args: Value| {
            sse(&[
                json!({ "choices": [{ "delta": { "tool_calls": [{ "index": 0, "id": id, "function": { "name": "run_command", "arguments": args.to_string() } }] } }] }),
            ])
        };
        let touch = format!("echo ok > in.txt && touch '{}'", outside.display());
        let (url, bodies) = fake_model(vec![
            call("c1", json!({ "command": touch })),
            call("c2", json!({ "command": touch, "unsandboxed": true })),
            call("c3", json!({ "command": "LC_ALL=C ls" })),
        ]);
        let mut client = Client::start_with(
            AiProvider {
                name: "Fake".into(),
                base_url: url,
                model: "m".into(),
                ..Default::default()
            },
            Some(settings),
        );
        client.send(json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": { "protocolVersion": 1 } }));
        client.until(1, &|_| json!(null));
        client.send(
            json!({ "jsonrpc": "2.0", "id": 2, "method": "session/new", "params": { "cwd": dir } }),
        );
        let session = client.until(2, &|_| json!(null))[0]["result"]["sessionId"].clone();
        client.send(
            json!({ "jsonrpc": "2.0", "id": 3, "method": "session/prompt", "params": {
            "sessionId": session, "prompt": [{ "type": "text", "text": "go" }],
        } }),
        );
        let asked = Arc::new(Mutex::new(Vec::<String>::new()));
        let seen_asked = asked.clone();
        client.until(3, &move |request| {
            seen_asked.lock().unwrap().push(
                request["params"]["toolCall"]["title"]
                    .as_str()
                    .unwrap_or("")
                    .to_string(),
            );
            json!({ "outcome": { "outcome": "selected", "optionId": "reject" } })
        });
        // An excluded program asks too, and says why.
        client.send(
            json!({ "jsonrpc": "2.0", "id": 4, "method": "session/prompt", "params": {
            "sessionId": session, "prompt": [{ "type": "text", "text": "list" }],
        } }),
        );
        let seen_asked = asked.clone();
        client.until(4, &move |request| {
            seen_asked.lock().unwrap().push(
                request["params"]["toolCall"]["title"]
                    .as_str()
                    .unwrap_or("")
                    .to_string(),
            );
            json!({ "outcome": { "outcome": "selected", "optionId": "reject" } })
        });
        assert!(!outside.exists(), "the sandbox kept it in the project");
        assert_eq!(std::fs::read_to_string(dir.join("in.txt")).unwrap(), "ok\n");
        let asked = asked.lock().unwrap();
        assert_eq!(asked.len(), 2, "only leaving the sandbox asks: {asked:?}");
        assert!(asked[0].starts_with(OUTSIDE_SANDBOX), "{asked:?}");
        assert_eq!(asked[1], format!("{OUTSIDE_EXCLUDED}LC_ALL=C ls"));
        let bodies = bodies.lock().unwrap();
        let first = &bodies[0];
        assert!(
            first["messages"][0]["content"]
                .as_str()
                .unwrap()
                .contains("in a sandbox")
        );
        let run = first["tools"]
            .as_array()
            .unwrap()
            .iter()
            .find(|t| t["function"]["name"] == "run_command")
            .unwrap();
        assert_eq!(
            run["function"]["parameters"]["properties"]["unsandboxed"]["type"],
            "boolean"
        );
        let result = bodies[1]["messages"][3]["content"].as_str().unwrap();
        assert!(result.contains("unsandboxed: true"), "{result}");
        _ = std::fs::remove_dir_all(&dir);
        _ = std::fs::remove_file(&outside);
    }
}
