//! The Agent tool window: a conversation with a coding agent that speaks
//! the Agent Client Protocol ([`crate::acp`]), such as Antigravity CLI or
//! Gemini CLI. Devixar starts the agent in the project folder; what it
//! writes streams in here, with each thing it does (read a file, run a
//! command, change code) as a line that opens up. When it asks before it
//! acts, the choices are buttons here, and a change to a file is shown over
//! the editor for Accept or Reject, as Claude Code's are. Files it reads and
//! writes go through the editor: it sees unsaved text, and its changes are
//! one Undo away.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{InputEvent, Textarea, TextareaState};
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::message_scroller::{MessageScroller, MessageScrollerState};
use gpui_kit::component::spinner::Spinner;
use gpui_kit::component::text::{TextView, TextViewState};
use gpui_kit::component::{ActiveTheme as _, Disableable as _, Icon, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use serde_json::{Value, json};

use crate::acp::{
    self, AgentDef, AuthMethod, ConfigOption, Connection, Incoming, Initialized, Models, Modes,
    PermissionOption, PermissionRequest, PlanEntry, Reply, SessionSetup, SlashCommand, ToolCall,
    ToolContent, ToolStatus, Update,
};
use crate::settings::Settings;
use crate::workspace::Workspace;

/// The key context, for Escape back to the editor.
pub const CONTEXT: &str = "AgentPanel";

/// The most of a tool's text output shown.
const OUTPUT_LINES: usize = 30;
const OUTPUT_CHARS: usize = 4000;

/// Where the conversation is at.
enum State {
    /// No agent that speaks ACP was found.
    NoAgents,
    /// Not started yet: the window was opened, the agent not.
    Idle,
    Starting,
    /// The agent needs a sign-in before it starts a session.
    SignIn,
    Ready,
    Failed(String),
}

/// The session the conversation is in, and what can be chosen in it.
#[derive(Default)]
struct Session {
    id: String,
    modes: Option<Modes>,
    config: Vec<ConfigOption>,
    models: Option<Models>,
    commands: Vec<SlashCommand>,
    /// Tokens of the context window used, and its size.
    usage: Option<(u64, u64)>,
}

impl Session {
    fn from(setup: SessionSetup) -> Self {
        Self {
            id: setup.session_id,
            modes: setup.modes,
            config: setup.config_options,
            models: setup.models,
            ..Default::default()
        }
    }
}

/// One row of the conversation.
enum Entry {
    User(String),
    /// The agent's answer, Markdown, growing as it streams in.
    Agent(Entity<TextViewState>),
    Thought {
        text: String,
        open: bool,
    },
    Tool {
        call: Box<ToolCall>,
        open: bool,
    },
    Plan(Vec<PlanEntry>),
    Notice {
        text: String,
        error: bool,
    },
}

/// The agent waits for an answer before it acts.
struct Permission {
    key: u64,
    tool_call_id: String,
    options: Vec<PermissionOption>,
    reply: Reply,
}

pub struct AgentPanel {
    root: PathBuf,
    workspace: WeakEntity<Workspace>,
    agents: Vec<AgentDef>,
    selected: usize,
    state: State,
    connection: Option<Arc<Connection>>,
    initialized: Option<Initialized>,
    session: Option<Session>,
    /// Updates for a session not set up yet: some agents send its commands
    /// before they answer `session/new`.
    early: Vec<(String, Update)>,
    entries: Vec<Entry>,
    /// The plan's row: the agent sends the whole plan each time it changes.
    plan_row: Option<usize>,
    /// Where the current prompt's rows begin: tool calls are looked up
    /// among them, as an agent may number them anew each prompt.
    turn_start: usize,
    scroller: Entity<MessageScrollerState>,
    input: Entity<TextareaState>,
    /// A prompt is being answered.
    running: bool,
    /// Messages written during the agent's turn, for an agent that takes
    /// none then: they go as one prompt when the turn ends.
    queued: Vec<String>,
    permissions: Vec<Permission>,
    /// The agent's earlier sessions in this project, newest first, when it
    /// lists them (`session/list`) and loads them (`session/load`).
    history: Vec<acp::SessionInfo>,
    next_key: u64,
    /// Bumped when the agent or the session changes, so an answer that
    /// arrives late for the old one is dropped.
    generation: u64,
    _listen: Option<Task<()>>,
    _setup: Option<Task<()>>,
    _turn: Option<Task<()>>,
    _subscriptions: Vec<Subscription>,
}

impl AgentPanel {
    pub fn new(
        root: PathBuf,
        workspace: WeakEntity<Workspace>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let input = cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(2, 12)
                .submit_on_enter(true)
                .placeholder("Ask the agent")
        });
        let scroller = cx.new(|cx| MessageScrollerState::new(0, cx));
        let subscriptions = vec![
            cx.subscribe_in(&input, window, |this, _, event: &InputEvent, window, cx| {
                if let InputEvent::PressEnter { .. } = event {
                    this.send(window, cx);
                }
            }),
            cx.observe_global::<Settings>(|this, cx| this.refresh_agents(cx)),
        ];
        let settings = Settings::global(cx);
        let agents = acp::agents(settings);
        let selected = agents
            .iter()
            .position(|a| a.name == settings.acp_agent)
            .unwrap_or(0);
        Self {
            root,
            workspace,
            state: if agents.is_empty() {
                State::NoAgents
            } else {
                State::Idle
            },
            agents,
            selected,
            connection: None,
            initialized: None,
            session: None,
            early: Vec::new(),
            entries: Vec::new(),
            plan_row: None,
            turn_start: 0,
            scroller,
            input,
            running: false,
            queued: Vec::new(),
            permissions: Vec::new(),
            history: Vec::new(),
            next_key: 1,
            generation: 0,
            _listen: None,
            _setup: None,
            _turn: None,
            _subscriptions: subscriptions,
        }
    }

    fn agent_name(&self) -> String {
        self.agents
            .get(self.selected)
            .map_or_else(|| "The agent".to_string(), |a| a.name.clone())
    }

    /// Starts the agent when the window is first shown.
    pub fn shown(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if matches!(self.state, State::Idle) {
            self.start(window, cx);
        }
    }

    fn refresh_agents(&mut self, cx: &mut Context<Self>) {
        let agents = acp::agents(Settings::global(cx));
        if agents == self.agents {
            return;
        }
        let current = self.agents.get(self.selected).cloned();
        self.selected = current
            .and_then(|current| agents.iter().position(|a| *a == current))
            .unwrap_or(0);
        self.agents = agents;
        if self.agents.is_empty() {
            self.stop(cx);
            self.state = State::NoAgents;
        } else if matches!(self.state, State::NoAgents) {
            self.state = State::Idle;
        }
        cx.notify();
    }

    /// Starts the selected agent, ending the one running.
    fn start(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.put_back_queued(window, cx);
        self.stop(cx);
        let Some(agent) = self.agents.get(self.selected).cloned() else {
            self.state = State::NoAgents;
            cx.notify();
            return;
        };
        self.state = State::Starting;
        let (connection, incoming) = match Connection::spawn(&agent, &self.root) {
            Ok(started) => started,
            Err(err) => {
                self.state = State::Failed(format!("Could not start {}: {err:#}", agent.name));
                cx.notify();
                return;
            }
        };
        // Dropped, and so ended, when another agent starts.
        self._listen = Some(cx.spawn_in(window, async move |this, cx| {
            while let Ok(message) = incoming.recv().await {
                let alive = this.update_in(cx, |this, window, cx| {
                    this.on_incoming(message, window, cx);
                });
                if alive.is_err() {
                    break;
                }
            }
        }));
        let generation = self.generation;
        let initialize = connection.request("initialize", acp::initialize_params());
        self.connection = Some(connection);
        self._setup = Some(cx.spawn_in(window, async move |this, cx| {
            let answer = initialize.await.and_then(|value| {
                serde_json::from_value::<Initialized>(value).map_err(anyhow::Error::from)
            });
            _ = this.update_in(cx, |this, window, cx| {
                if this.generation != generation {
                    return;
                }
                match answer {
                    Ok(initialized) if initialized.protocol_version == acp::PROTOCOL_VERSION => {
                        this.initialized = Some(initialized);
                        this.new_session(window, cx);
                    }
                    Ok(initialized) => this.fail(
                        format!(
                            "{} speaks version {} of the Agent Client Protocol; Devixar speaks {}.",
                            this.agent_name(),
                            initialized.protocol_version,
                            acp::PROTOCOL_VERSION
                        ),
                        cx,
                    ),
                    Err(err) => this.fail(format!("{err:#}"), cx),
                }
            });
        }));
        cx.notify();
    }

    /// Ends the agent: its turn, its questions, its process.
    fn stop(&mut self, cx: &mut Context<Self>) {
        self.generation += 1;
        self.end_permissions(cx);
        if let Some(connection) = self.connection.take() {
            connection.stop();
        }
        self.initialized = None;
        self.session = None;
        self.history.clear();
        self.early.clear();
        self.running = false;
        self.queued.clear();
        self._listen = None;
        self._setup = None;
        self._turn = None;
    }

    fn fail(&mut self, message: String, cx: &mut Context<Self>) {
        self.end_permissions(cx);
        self.running = false;
        self.state = State::Failed(message);
        cx.notify();
    }

    /// A new conversation with the running agent.
    fn new_session(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open_session(None, window, cx);
    }

    /// The agent lists and loads its earlier sessions.
    fn can_resume(&self) -> bool {
        self.initialized.as_ref().is_some_and(|i| {
            i.agent_capabilities.load_session
                && i.agent_capabilities.session_capabilities.list.is_some()
        })
    }

    /// Asks the agent for its earlier sessions in this project.
    fn refresh_history(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(connection) = self.connection.clone().filter(|_| self.can_resume()) else {
            return;
        };
        let generation = self.generation;
        let request = connection.request("session/list", json!({ "cwd": self.root }));
        cx.spawn_in(window, async move |this, cx| {
            let answer = request.await;
            _ = this.update(cx, |this, cx| {
                if this.generation != generation {
                    return;
                }
                if let Ok(value) = answer {
                    this.history =
                        serde_json::from_value(value["sessions"].clone()).unwrap_or_default();
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// A new conversation, or with `load` an earlier one the agent sends
    /// again as updates before it answers.
    fn open_session(&mut self, load: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(connection) = self.connection.clone() else {
            self.start(window, cx);
            return;
        };
        if self.running
            && let Some(session) = &self.session
        {
            connection.notify("session/cancel", json!({ "sessionId": session.id }));
        }
        self.generation += 1;
        self.end_permissions(cx);
        self.put_back_queued(window, cx);
        self.running = false;
        self._turn = None;
        self.session = None;
        self.early.clear();
        self.clear_entries(cx);
        self.state = State::Starting;
        let generation = self.generation;
        // The `[[mcp_servers]]` of settings.toml (such as the
        // memory server), in the protocol's stdio form: the agent starts
        // and uses them itself. Ones whose program is missing are left
        // out, and said in the log.
        let mcp: Vec<Value> = Settings::global(cx)
            .mcp_servers
            .iter()
            .filter(|d| !d.disabled)
            .filter_map(|d| {
                let value = d.to_acp(&self.root);
                if value.is_none() {
                    log::warn!("MCP server {}: its program was not found", d.name);
                }
                value
            })
            .collect();
        let request = match &load {
            Some(id) => connection.request(
                "session/load",
                json!({ "sessionId": id, "cwd": self.root, "mcpServers": mcp }),
            ),
            None => connection.request(
                "session/new",
                json!({ "cwd": self.root, "mcpServers": mcp }),
            ),
        };
        self._setup = Some(cx.spawn_in(window, async move |this, cx| {
            let answer = request.await;
            _ = this.update_in(cx, |this, window, cx| {
                if this.generation != generation {
                    return;
                }
                match answer {
                    Ok(value) => match serde_json::from_value::<SessionSetup>(value) {
                        // session/load's answer has no id: it is the one asked for.
                        Ok(mut setup) if !setup.session_id.is_empty() || load.is_some() => {
                            if let Some(id) = &load {
                                setup.session_id = id.clone();
                            }
                            this.ready(setup, cx);
                            this.refresh_history(window, cx);
                        }
                        _ => this.fail(
                            format!("{} did not start a session.", this.agent_name()),
                            cx,
                        ),
                    },
                    Err(err) if acp::needs_auth(&err) => {
                        this.state = State::SignIn;
                        cx.notify();
                    }
                    Err(err) => this.fail(format!("{err:#}"), cx),
                }
            });
        }));
        cx.notify();
    }

    fn ready(&mut self, setup: SessionSetup, cx: &mut Context<Self>) {
        let session = Session::from(setup);
        let early = std::mem::take(&mut self.early);
        let id = session.id.clone();
        self.session = Some(session);
        self.state = State::Ready;
        for (session, update) in early {
            if session == id {
                self.on_update(update, cx);
            }
        }
        cx.notify();
    }

    fn sign_in(&mut self, method: String, window: &mut Window, cx: &mut Context<Self>) {
        let Some(connection) = self.connection.clone() else {
            return;
        };
        self.state = State::Starting;
        let generation = self.generation;
        let request = connection.request("authenticate", json!({ "methodId": method }));
        self._setup = Some(cx.spawn_in(window, async move |this, cx| {
            let answer = request.await;
            _ = this.update_in(cx, |this, window, cx| {
                if this.generation != generation {
                    return;
                }
                match answer {
                    Ok(_) => this.new_session(window, cx),
                    Err(err) => this.fail(format!("Signing in failed: {err:#}"), cx),
                }
            });
        }));
        cx.notify();
    }

    /// Sends what is typed. During the agent's turn, an agent that takes
    /// messages then reads it before the turn ends; to another it goes when
    /// the turn ends.
    fn send(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.input.read(cx).value().trim().to_string();
        if text.is_empty() || !matches!(self.state, State::Ready) || self.session.is_none() {
            return;
        }
        self.input
            .update(cx, |input, cx| input.set_value("", window, cx));
        if !self.running {
            self.prompt(text, window, cx);
        } else if self.steering() {
            self.steer(text, window, cx);
        } else {
            self.queued.push(text);
            cx.notify();
        }
    }

    /// The agent takes messages during its turn.
    fn steering(&self) -> bool {
        self.initialized.as_ref().is_some_and(Initialized::steering)
    }

    /// Starts a turn with `text`.
    fn prompt(&mut self, text: String, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(connection), Some(session)) = (self.connection.clone(), &self.session) else {
            return;
        };
        let request = connection.request(
            "session/prompt",
            json!({
                "sessionId": session.id,
                "prompt": [{ "type": "text", "text": text }],
            }),
        );
        self.turn_start = self.entries.len();
        self.plan_row = None;
        self.push(Entry::User(text), cx);
        self.running = true;
        let generation = self.generation;
        self._turn = Some(cx.spawn_in(window, async move |this, cx| {
            let answer = request.await;
            _ = this.update_in(cx, |this, window, cx| {
                if this.generation == generation {
                    this.turn_ended(answer, window, cx);
                }
            });
        }));
        cx.notify();
    }

    /// Adds `text` to the turn the agent is working on. The message shows
    /// once the agent took it; if the turn ended meanwhile, it starts one.
    fn steer(&mut self, text: String, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(connection), Some(session)) = (self.connection.clone(), &self.session) else {
            return;
        };
        let request = connection.request(
            acp::STEER_METHOD,
            json!({
                "sessionId": session.id,
                "prompt": [{ "type": "text", "text": text }],
                // Without it, an agent whose turn just ended starts one
                // whose end Devixar would never hear of.
                "_meta": { "steering": { "idleBehavior": "promptRequired" } },
            }),
        );
        let generation = self.generation;
        cx.spawn_in(window, async move |this, cx| {
            let answer = request.await;
            _ = this.update_in(cx, |this, window, cx| {
                if this.generation != generation {
                    return;
                }
                match answer {
                    Ok(value) if value["outcome"] == "promptRequired" => {
                        if this.running {
                            this.queued.push(text);
                            cx.notify();
                        } else {
                            this.prompt(text, window, cx);
                        }
                    }
                    Ok(_) => this.push(Entry::User(text), cx),
                    Err(err) => {
                        this.push(
                            Entry::Notice {
                                text: format!("The message was not sent: {err:#}"),
                                error: true,
                            },
                            cx,
                        );
                        this.put_back(vec![text], window, cx);
                    }
                }
            });
        })
        .detach();
    }

    /// Puts `texts` back in the input, before what is typed there.
    fn put_back(&mut self, mut texts: Vec<String>, window: &mut Window, cx: &mut Context<Self>) {
        let typed = self.input.read(cx).value().trim().to_string();
        if !typed.is_empty() {
            texts.push(typed);
        }
        let value = texts.join("\n\n");
        self.input
            .update(cx, |input, cx| input.set_value(value, window, cx));
        cx.notify();
    }

    /// The waiting messages, back in the input: their turn was stopped or
    /// the conversation ends, so they are not sent by themselves.
    fn put_back_queued(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let queued = std::mem::take(&mut self.queued);
        if !queued.is_empty() {
            self.put_back(queued, window, cx);
        }
    }

    fn turn_ended(
        &mut self,
        answer: anyhow::Result<Value>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.running = false;
        self.end_permissions(cx);
        // Stopped or failed: what waits may no longer fit, so it goes back
        // to the input. Otherwise it is the next prompt.
        let carry_on = answer
            .as_ref()
            .is_ok_and(|value| value["stopReason"] != "cancelled");
        let notice = match answer {
            Ok(value) => match value["stopReason"].as_str().unwrap_or("end_turn") {
                "cancelled" => Some(("Stopped.".to_string(), false)),
                "max_tokens" => Some((
                    "The answer was cut off: it reached the model's output limit.".into(),
                    true,
                )),
                "max_turn_requests" => Some((
                    "The agent stopped at its limit of steps for one prompt: send \"go on\" to carry on."
                        .into(),
                    true,
                )),
                "refusal" => Some(("The agent declined.".into(), true)),
                _ => None,
            },
            Err(err) => Some((format!("{err:#}"), true)),
        };
        if let Some((text, error)) = notice {
            self.push(Entry::Notice { text, error }, cx);
        }
        // The conversation was saved: it is the newest now.
        self.refresh_history(window, cx);
        if carry_on && !self.queued.is_empty() {
            let text = std::mem::take(&mut self.queued).join("\n\n");
            self.prompt(text, window, cx);
        } else {
            self.put_back_queued(window, cx);
        }
        cx.notify();
    }

    /// Stop: the agent ends its turn, and the questions it asked are
    /// answered as cancelled, as the protocol wants.
    fn cancel(&mut self, cx: &mut Context<Self>) {
        if !self.running {
            return;
        }
        if let (Some(connection), Some(session)) = (&self.connection, &self.session) {
            connection.notify("session/cancel", json!({ "sessionId": session.id }));
        }
        self.end_permissions(cx);
        cx.notify();
    }

    fn on_incoming(&mut self, message: Incoming, window: &mut Window, cx: &mut Context<Self>) {
        match message {
            Incoming::Notification { method, params } => {
                if method != "session/update" {
                    return;
                }
                let Some((session, update)) = Update::parse(&params) else {
                    return;
                };
                match &self.session {
                    Some(current) if current.id == session => self.on_update(update, cx),
                    Some(_) => {}
                    None => self.early.push((session, update)),
                }
            }
            Incoming::Request(request) => self.on_request(request, window, cx),
            Incoming::Exited => {
                let why = self
                    .connection
                    .as_ref()
                    .map(|c| c.stderr_tail())
                    .and_then(|tail| tail.lines().last().map(str::to_string))
                    .filter(|line| !line.trim().is_empty());
                self.connection = None;
                let name = self.agent_name();
                self.fail(
                    match why {
                        Some(why) => format!("{name} stopped: {why}"),
                        None => format!("{name} stopped."),
                    },
                    cx,
                );
            }
        }
    }

    fn on_update(&mut self, update: Update, cx: &mut Context<Self>) {
        match update {
            Update::UserChunk(text) => match self.entries.last_mut() {
                Some(Entry::User(user)) => {
                    user.push_str(&text);
                    self.changed_last(cx);
                }
                _ => self.push(Entry::User(text), cx),
            },
            Update::AgentChunk(text) => match self.entries.last() {
                Some(Entry::Agent(state)) => {
                    state.update(cx, |state, cx| state.push_str(&text, cx));
                    self.changed_last(cx);
                }
                _ => {
                    let state = cx.new(|cx| TextViewState::markdown(&text, cx).selectable(true));
                    self.push(Entry::Agent(state), cx);
                }
            },
            Update::ThoughtChunk(text) => match self.entries.last_mut() {
                Some(Entry::Thought { text: thought, .. }) => {
                    thought.push_str(&text);
                    self.changed_last(cx);
                }
                _ => self.push(Entry::Thought { text, open: false }, cx),
            },
            Update::ToolCall(call) => match self.tool_row(&call.id) {
                Some(ix) => {
                    if let Entry::Tool { call: old, .. } = &mut self.entries[ix] {
                        **old = call;
                    }
                    self.changed(ix, cx);
                }
                None => self.push(
                    Entry::Tool {
                        call: Box::new(call),
                        open: false,
                    },
                    cx,
                ),
            },
            Update::ToolCallChange(patch) => match self.tool_row(&patch.tool_call_id) {
                Some(ix) => {
                    if let Entry::Tool { call, .. } = &mut self.entries[ix] {
                        call.apply(patch);
                    }
                    self.changed(ix, cx);
                }
                None => self.push(
                    Entry::Tool {
                        call: Box::new(ToolCall::from_patch(patch)),
                        open: false,
                    },
                    cx,
                ),
            },
            Update::Plan(plan) => match self.plan_row {
                Some(ix) if ix < self.entries.len() => {
                    self.entries[ix] = Entry::Plan(plan);
                    self.changed(ix, cx);
                }
                _ => {
                    self.plan_row = Some(self.entries.len());
                    self.push(Entry::Plan(plan), cx);
                }
            },
            Update::Commands(commands) => {
                if let Some(session) = &mut self.session {
                    session.commands = commands;
                }
            }
            Update::Mode(mode) => {
                if let Some(session) = &mut self.session {
                    if let Some(modes) = &mut session.modes {
                        modes.current_mode_id = mode.clone();
                    }
                    for option in &mut session.config {
                        if option.category.as_deref() == Some("mode") {
                            option.current_value = Value::String(mode.clone());
                        }
                    }
                }
            }
            Update::ConfigOptions(options) => {
                if let Some(session) = &mut self.session {
                    session.config = options;
                }
            }
            Update::Usage { used, size } => {
                if let Some(session) = &mut self.session {
                    session.usage = Some((used, size));
                }
            }
            Update::Other => return,
        }
        cx.notify();
    }

    fn on_request(&mut self, request: acp::Request, window: &mut Window, cx: &mut Context<Self>) {
        match request.method.as_str() {
            "session/request_permission" => self.ask_permission(request, cx),
            "fs/read_text_file" => {
                let path = self.path_of(&request.params);
                let text = self
                    .workspace
                    .read_with(cx, |workspace, cx| workspace.agent_read(&path, cx))
                    .ok()
                    .flatten();
                match text {
                    Some(text) => {
                        let line = request.params["line"].as_u64();
                        let limit = request.params["limit"].as_u64();
                        request
                            .reply
                            .result(json!({ "content": acp::lines_of(&text, line, limit) }));
                    }
                    None => request.reply.error(
                        acp::RESOURCE_NOT_FOUND,
                        &format!("File not found: {}", path.display()),
                    ),
                }
            }
            "fs/write_text_file" => {
                let path = self.path_of(&request.params);
                let text = request.params["content"].as_str().unwrap_or_default();
                let written = self
                    .workspace
                    .update(cx, |workspace, cx| {
                        workspace.agent_write(&path, text, window, cx)
                    })
                    .unwrap_or_else(|_| Err("The window is closed".into()));
                match written {
                    Ok(()) => request.reply.result(json!({})),
                    Err(err) => request.reply.error(acp::INTERNAL_ERROR, &err),
                }
            }
            _ => acp::unknown_method(request),
        }
    }

    /// The `path` an agent sent: absolute, as the protocol wants; one that
    /// is not is taken as inside the project.
    fn path_of(&self, params: &Value) -> PathBuf {
        let path = Path::new(params["path"].as_str().unwrap_or_default());
        if path.is_absolute() {
            path.to_path_buf()
        } else {
            self.root.join(path)
        }
    }

    fn ask_permission(&mut self, request: acp::Request, cx: &mut Context<Self>) {
        let ask = match serde_json::from_value::<PermissionRequest>(request.params.clone()) {
            Ok(ask) if !ask.options.is_empty() => ask,
            _ => {
                request
                    .reply
                    .error(acp::INVALID_PARAMS, "A permission request needs options");
                return;
            }
        };
        let id = ask.tool_call.tool_call_id.clone();
        let ix = match self.tool_row(&id) {
            Some(ix) => {
                if let Entry::Tool { call, open } = &mut self.entries[ix] {
                    call.apply(ask.tool_call);
                    *open = true;
                }
                self.changed(ix, cx);
                ix
            }
            None => {
                self.push(
                    Entry::Tool {
                        call: Box::new(ToolCall::from_patch(ask.tool_call)),
                        open: true,
                    },
                    cx,
                );
                self.entries.len() - 1
            }
        };
        let key = self.next_key;
        self.next_key += 1;
        self.permissions.push(Permission {
            key,
            tool_call_id: id,
            options: ask.options,
            reply: request.reply,
        });
        let name = self.agent_name();
        let change = match &self.entries[ix] {
            Entry::Tool { call, .. } => call.diffs().next().map(|(path, old, new)| {
                (path.to_path_buf(), old.map(str::to_string), new.to_string())
            }),
            _ => None,
        };
        _ = self.workspace.update(cx, |workspace, cx| {
            workspace.reveal_agent_panel(cx);
            if let Some((path, old, new)) = change {
                workspace.propose_agent_change(&name, key, &path, old.as_deref(), &new, cx);
            }
        });
        cx.notify();
    }

    /// The choice `option` for the question `key`.
    fn answer(&mut self, key: u64, option: Option<String>, cx: &mut Context<Self>) {
        let Some(ix) = self.permissions.iter().position(|p| p.key == key) else {
            return;
        };
        let permission = self.permissions.remove(ix);
        permission
            .reply
            .result(acp::permission_outcome(option.as_deref()));
        self.end_proposal(key, cx);
        if let Some(row) = self.tool_row(&permission.tool_call_id) {
            self.changed(row, cx);
        }
        cx.notify();
    }

    /// Accept or Reject over the editor: the agent's own "allow once" or
    /// "reject once", or the nearest it offers.
    pub fn answer_change(&mut self, key: u64, allow: bool, cx: &mut Context<Self>) {
        let Some(permission) = self.permissions.iter().find(|p| p.key == key) else {
            return;
        };
        let want = if allow { "allow_once" } else { "reject_once" };
        let option = permission
            .options
            .iter()
            .find(|o| o.kind == want)
            .or_else(|| permission.options.iter().find(|o| o.allows() == allow))
            .map(|o| o.option_id.clone());
        self.answer(key, option, cx);
    }

    /// Answers every open question as cancelled.
    fn end_permissions(&mut self, cx: &mut Context<Self>) {
        for permission in std::mem::take(&mut self.permissions) {
            permission.reply.result(acp::permission_outcome(None));
            self.end_proposal(permission.key, cx);
        }
    }

    /// Takes the change for question `key` off the editor. Later, not now:
    /// the window may be what is asking (Accept over the editor), and it
    /// cannot be changed while it does.
    fn end_proposal(&self, key: u64, cx: &mut Context<Self>) {
        let workspace = self.workspace.clone();
        cx.defer(move |cx| {
            _ = workspace.update(cx, |workspace, cx| workspace.end_agent_proposal(key, cx));
        });
    }

    fn set_config(
        &mut self,
        id: String,
        value: Value,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (Some(connection), Some(session)) = (self.connection.clone(), &mut self.session) else {
            return;
        };
        if let Some(option) = session.config.iter_mut().find(|o| o.id == id) {
            option.current_value = value.clone();
        }
        let mut params = json!({ "sessionId": session.id, "configId": id, "value": value });
        // A switch's value says its type; a select's is a choice's id.
        if value.is_boolean() {
            params["type"] = json!("boolean");
        }
        let request = connection.request("session/set_config_option", params);
        let generation = self.generation;
        cx.spawn_in(window, async move |this, cx| {
            let answer = request.await;
            _ = this.update(cx, |this, cx| {
                if this.generation != generation {
                    return;
                }
                match answer {
                    Ok(value) => {
                        if let (Some(session), Ok(options)) = (
                            &mut this.session,
                            serde_json::from_value::<Vec<ConfigOption>>(
                                value["configOptions"].clone(),
                            ),
                        ) {
                            session.config = options;
                        }
                    }
                    Err(err) => this.push(
                        Entry::Notice {
                            text: format!("{err:#}"),
                            error: true,
                        },
                        cx,
                    ),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// Picks a mode or a model where the agent offers no config option for
    /// it: `session/set_mode`, or the older `session/set_model`.
    fn set_choice(
        &mut self,
        method: &'static str,
        key: &'static str,
        value: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (Some(connection), Some(session)) = (self.connection.clone(), &mut self.session) else {
            return;
        };
        match method {
            "session/set_mode" => {
                if let Some(modes) = &mut session.modes {
                    modes.current_mode_id = value.clone();
                }
            }
            _ => {
                if let Some(models) = &mut session.models {
                    models.current_model_id = value.clone();
                }
            }
        }
        let request = connection.request(method, json!({ "sessionId": session.id, key: value }));
        let generation = self.generation;
        cx.spawn_in(window, async move |this, cx| {
            if let Err(err) = request.await {
                _ = this.update(cx, |this, cx| {
                    if this.generation == generation {
                        this.push(
                            Entry::Notice {
                                text: format!("{err:#}"),
                                error: true,
                            },
                            cx,
                        );
                    }
                });
            }
        })
        .detach();
        cx.notify();
    }

    fn select_agent(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        if ix >= self.agents.len() {
            return;
        }
        self.selected = ix;
        // The next window, and the next start, begin with it.
        if Settings::global(cx).acp_agent != self.agents[ix].name {
            match Settings::set("acp_agent", self.agents[ix].name.as_str()) {
                Ok(()) => cx.set_global(Settings::load()),
                Err(err) => log::warn!("{err}"),
            }
        }
        self.clear_entries(cx);
        self.start(window, cx);
    }

    // ------------------------------------------------------------- rows

    fn tool_row(&self, id: &str) -> Option<usize> {
        let start = self.turn_start.min(self.entries.len());
        self.entries[start..]
            .iter()
            .rposition(|e| matches!(e, Entry::Tool { call, .. } if call.id == id))
            .map(|ix| start + ix)
    }

    fn push(&mut self, entry: Entry, cx: &mut Context<Self>) {
        self.entries.push(entry);
        self.scroller.update(cx, |s, cx| s.append(1, cx));
        cx.notify();
    }

    fn changed(&mut self, ix: usize, cx: &mut Context<Self>) {
        self.scroller
            .update(cx, |s, cx| s.remeasure_items(ix..ix + 1, cx));
        cx.notify();
    }

    fn changed_last(&mut self, cx: &mut Context<Self>) {
        if let Some(ix) = self.entries.len().checked_sub(1) {
            self.changed(ix, cx);
        }
    }

    fn clear_entries(&mut self, cx: &mut Context<Self>) {
        self.entries.clear();
        self.plan_row = None;
        self.turn_start = 0;
        self.scroller.update(cx, |s, cx| s.reset(0, cx));
    }

    fn toggle_row(&mut self, ix: usize, cx: &mut Context<Self>) {
        match self.entries.get_mut(ix) {
            Some(Entry::Thought { open, .. } | Entry::Tool { open, .. }) => *open = !*open,
            _ => return,
        }
        self.changed(ix, cx);
    }

    fn open_location(
        &mut self,
        path: PathBuf,
        line: Option<u32>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        _ = self.workspace.update(cx, |workspace, cx| {
            workspace.open_agent_location(&path, line, window, cx)
        });
    }

    fn show_change(
        &mut self,
        path: PathBuf,
        old: Option<String>,
        new: String,
        cx: &mut Context<Self>,
    ) {
        let name = self.agent_name();
        _ = self.workspace.update(cx, |workspace, cx| {
            workspace.show_agent_change(&name, &path, old.as_deref(), &new, cx)
        });
    }

    fn render_row(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let last = ix + 1 == self.entries.len();
        let Some(entry) = self.entries.get(ix) else {
            return div().into_any_element();
        };
        let row = div().w_full().px_3().py_1();
        match entry {
            Entry::User(text) => row
                .child(
                    div()
                        .w_full()
                        .px_2()
                        .py_1p5()
                        .rounded_md()
                        .bg(theme.secondary)
                        .border_1()
                        .border_color(theme.border)
                        .text_sm()
                        .whitespace_normal()
                        .child(shown_prompt(text)),
                )
                .into_any_element(),
            Entry::Agent(state) => row.child(TextView::new(state).text_sm()).into_any_element(),
            Entry::Thought { text, open } => {
                let thinking = last && self.running;
                row.child(
                    v_flex()
                        .gap_1()
                        .child(
                            h_flex()
                                .id(("agent-thought", ix))
                                .gap_1()
                                .cursor_pointer()
                                .text_xs()
                                .text_color(theme.muted_foreground)
                                .child(
                                    Icon::new(if *open {
                                        IconName::ChevronDown
                                    } else {
                                        IconName::ChevronRight
                                    })
                                    .xsmall(),
                                )
                                .child(Icon::new(IconName::Brain).xsmall())
                                .child(if thinking { "Thinking…" } else { "Thought" })
                                .on_click(
                                    cx.listener(move |this, _, _, cx| this.toggle_row(ix, cx)),
                                ),
                        )
                        .when(*open, |this| {
                            this.child(
                                div()
                                    .pl_4()
                                    .text_xs()
                                    .italic()
                                    .text_color(theme.muted_foreground)
                                    .whitespace_normal()
                                    .child(text.clone()),
                            )
                        }),
                )
                .into_any_element()
            }
            Entry::Tool { call, open } => {
                let element = self.render_tool(ix, call, *open, window, cx);
                row.child(element).into_any_element()
            }
            Entry::Plan(plan) => row
                .child(
                    v_flex()
                        .gap_0p5()
                        .p_2()
                        .rounded_md()
                        .border_1()
                        .border_color(theme.border)
                        .child(
                            h_flex()
                                .gap_1()
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(theme.muted_foreground)
                                .child(Icon::new(IconName::ListChecks).xsmall())
                                .child("Plan"),
                        )
                        .children(plan.iter().map(|step| {
                            let done = step.status == "completed";
                            let (icon, color) = match step.status.as_str() {
                                "completed" => (IconName::CircleCheck, theme.success),
                                "in_progress" => (IconName::LoaderCircle, theme.primary),
                                _ => (IconName::CircleDashed, theme.muted_foreground),
                            };
                            h_flex()
                                .gap_1p5()
                                .items_start()
                                .text_sm()
                                .child(
                                    div()
                                        .pt_0p5()
                                        .child(Icon::new(icon).xsmall().text_color(color)),
                                )
                                .child(
                                    div()
                                        .flex_1()
                                        .whitespace_normal()
                                        .when(done, |d| {
                                            d.line_through().text_color(theme.muted_foreground)
                                        })
                                        .child(step.content.clone()),
                                )
                        })),
                )
                .into_any_element(),
            Entry::Notice { text, error } => row
                .child(
                    div()
                        .text_xs()
                        .whitespace_normal()
                        .text_color(if *error {
                            theme.danger
                        } else {
                            theme.muted_foreground
                        })
                        .child(text.clone()),
                )
                .into_any_element(),
        }
    }

    fn render_tool(
        &self,
        ix: usize,
        call: &ToolCall,
        open: bool,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = cx.theme().clone();
        let icon = match call.kind.as_str() {
            "read" => IconName::FileText,
            "edit" => IconName::SquarePen,
            "delete" => IconName::Delete,
            "move" => IconName::ArrowRight,
            "search" => IconName::Search,
            "execute" => IconName::SquareTerminal,
            "think" => IconName::Brain,
            "fetch" => IconName::Globe,
            "switch_mode" => IconName::Settings2,
            _ => IconName::Wrench,
        };
        let status: AnyElement = match call.status {
            ToolStatus::InProgress => Spinner::new().xsmall().into_any_element(),
            ToolStatus::Completed => Icon::new(IconName::Check)
                .xsmall()
                .text_color(theme.success)
                .into_any_element(),
            ToolStatus::Failed => Icon::new(IconName::CircleX)
                .xsmall()
                .text_color(theme.danger)
                .into_any_element(),
            ToolStatus::Pending => div().into_any_element(),
        };
        let permission = self.permissions.iter().find(|p| p.tool_call_id == call.id);
        let title = if call.title.is_empty() {
            call.kind.clone()
        } else {
            call.title.clone()
        };
        let header = h_flex()
            .id(("agent-tool", ix))
            .gap_1p5()
            .w_full()
            .cursor_pointer()
            .text_sm()
            .child(
                Icon::new(if open {
                    IconName::ChevronDown
                } else {
                    IconName::ChevronRight
                })
                .xsmall()
                .text_color(theme.muted_foreground),
            )
            .child(Icon::new(icon).xsmall().text_color(theme.muted_foreground))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .text_ellipsis()
                    .whitespace_nowrap()
                    .child(title),
            )
            .child(status)
            .on_click(cx.listener(move |this, _, _, cx| this.toggle_row(ix, cx)));

        let mut body = v_flex().gap_1().pl_5();
        if open {
            for (n, content) in call.content.iter().enumerate() {
                body = body.child(match content {
                    ToolContent::Content { content } => div()
                        .w_full()
                        .p_1p5()
                        .rounded_sm()
                        .bg(theme.muted)
                        .text_xs()
                        .font_family(theme.mono_font_family.clone())
                        .whitespace_normal()
                        .child(clip(content))
                        .into_any_element(),
                    ToolContent::Diff {
                        path,
                        old_text,
                        new_text,
                    } => {
                        let (added, removed) = line_counts(old_text.as_deref(), new_text);
                        let shown = self.relative(path);
                        let (path, old, new) = (path.clone(), old_text.clone(), new_text.clone());
                        h_flex()
                            .id(("agent-diff", ix * 1000 + n))
                            .gap_2()
                            .text_xs()
                            .cursor_pointer()
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .overflow_hidden()
                                    .text_ellipsis()
                                    .whitespace_nowrap()
                                    .text_color(theme.link)
                                    .child(shown),
                            )
                            .child(div().text_color(theme.success).child(format!("+{added}")))
                            .child(div().text_color(theme.danger).child(format!("−{removed}")))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.show_change(path.clone(), old.clone(), new.clone(), cx)
                            }))
                            .into_any_element()
                    }
                    ToolContent::Terminal { .. } | ToolContent::Other => div().into_any_element(),
                });
            }
            for (n, location) in call.locations.iter().enumerate() {
                let shown = match location.line {
                    Some(line) => format!("{}:{line}", self.relative(&location.path)),
                    None => self.relative(&location.path),
                };
                let (path, line) = (location.path.clone(), location.line);
                body = body.child(
                    div()
                        .id(("agent-location", ix * 1000 + n))
                        .text_xs()
                        .cursor_pointer()
                        .text_color(theme.link)
                        .overflow_hidden()
                        .text_ellipsis()
                        .whitespace_nowrap()
                        .child(shown)
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.open_location(path.clone(), line, window, cx)
                        })),
                );
            }
        }
        if let Some(permission) = permission {
            let key = permission.key;
            body = body.child(h_flex().flex_wrap().gap_1().pt_1().children(
                permission.options.iter().enumerate().map(|(n, option)| {
                    let id = option.option_id.clone();
                    let button = Button::new(("agent-permission", key as usize * 16 + n))
                        .label(option.name.clone())
                        .xsmall()
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.answer(key, Some(id.clone()), cx)
                        }));
                    match option.kind.as_str() {
                        "allow_once" => button.primary(),
                        "allow_always" => button.outline(),
                        _ => button.ghost(),
                    }
                }),
            ));
        }
        v_flex()
            .gap_1()
            .child(header)
            .child(body)
            .into_any_element()
    }

    fn relative(&self, path: &Path) -> String {
        path.strip_prefix(&self.root)
            .unwrap_or(path)
            .display()
            .to_string()
    }

    // ----------------------------------------------------------- render

    fn render_header(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let this = cx.entity().downgrade();
        let agents: Vec<String> = self.agents.iter().map(|a| a.name.clone()).collect();
        let selected = self.selected;
        h_flex()
            .px_2()
            .py_1()
            .gap_1()
            .border_b_1()
            .border_color(theme.border)
            .child(
                Button::new("agent-pick")
                    .label(self.agent_name())
                    .ghost()
                    .small()
                    .dropdown_caret(true)
                    .disabled(self.agents.is_empty())
                    .dropdown_menu(move |menu, _, _| {
                        agents.iter().enumerate().fold(menu, |menu, (ix, name)| {
                            let this = this.clone();
                            menu.item(
                                PopupMenuItem::new(name.clone())
                                    .checked(ix == selected)
                                    .on_click(move |_, window, cx| {
                                        _ = this.update(cx, |this, cx| {
                                            this.select_agent(ix, window, cx)
                                        });
                                    }),
                            )
                        })
                    }),
            )
            .child(div().flex_1())
            .when(self.can_resume(), |row| {
                let this = cx.entity().downgrade();
                let current = self.session.as_ref().map(|s| s.id.clone());
                let history = self.history.clone();
                row.child(
                    Button::new("agent-history")
                        .icon(IconName::MessageSquareText)
                        .ghost()
                        .xsmall()
                        .tooltip("Earlier conversations")
                        .disabled(history.is_empty())
                        .dropdown_menu(move |menu, _, _| {
                            history.iter().take(30).fold(menu, |menu, saved| {
                                let this = this.clone();
                                let id = saved.session_id.clone();
                                let mut title = saved
                                    .title
                                    .clone()
                                    .filter(|t| !t.is_empty())
                                    .unwrap_or_else(|| id.clone());
                                // Short, so the time stays in view.
                                if title.chars().count() > 48 {
                                    title = title.chars().take(47).collect::<String>() + "…";
                                }
                                let when =
                                    saved.updated_at.as_deref().map(when).unwrap_or_default();
                                menu.item(
                                    PopupMenuItem::new(format!("{title}  ·  {when}"))
                                        .checked(current.as_deref() == Some(id.as_str()))
                                        .on_click(move |_, window, cx| {
                                            let id = id.clone();
                                            _ = this.update(cx, |this, cx| {
                                                this.open_session(Some(id), window, cx)
                                            });
                                        }),
                                )
                            })
                        }),
                )
            })
            .child(
                Button::new("agent-new")
                    .icon(IconName::Plus)
                    .ghost()
                    .xsmall()
                    .tooltip("New conversation")
                    .disabled(self.connection.is_none() && self.agents.is_empty())
                    .on_click(cx.listener(|this, _, window, cx| this.new_session(window, cx))),
            )
    }

    /// The session's settings the agent offers: mode, model, thinking, …
    /// The messages that wait for the turn to end, each with a button that
    /// takes it back.
    fn render_queued(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if self.queued.is_empty() {
            return None;
        }
        let theme = cx.theme();
        let mut list = v_flex().gap_0p5().child(
            div()
                .text_xs()
                .text_color(theme.muted_foreground)
                .child(format!("Sent when {} finishes:", self.agent_name())),
        );
        for (ix, text) in self.queued.iter().enumerate() {
            list = list.child(
                h_flex()
                    .gap_1()
                    .pl_2()
                    .rounded_md()
                    .bg(theme.secondary)
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_xs()
                            .truncate()
                            .child(text.clone()),
                    )
                    .child(
                        Button::new(("agent-queued", ix))
                            .icon(IconName::Close)
                            .ghost()
                            .xsmall()
                            .tooltip("Take back to the input")
                            .on_click(cx.listener(move |this, _, window, cx| {
                                if ix < this.queued.len() {
                                    let text = this.queued.remove(ix);
                                    this.put_back(vec![text], window, cx);
                                }
                            })),
                    ),
            );
        }
        Some(list.into_any_element())
    }

    fn render_choices(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let Some(session) = &self.session else {
            return Vec::new();
        };
        let this = cx.entity().downgrade();
        let mut out = Vec::new();
        // A setting the icon names shows its value alone; any other shows
        // its name too, as "Off" or "Default" says nothing by itself. The
        // name is the tooltip either way.
        let menu_button =
            |id: SharedString, icon: Option<IconName>, label: String, tooltip: String| {
                Button::new(id)
                    .when_some(icon, |b, icon| b.icon(icon))
                    .label(label)
                    .ghost()
                    .xsmall()
                    .dropdown_caret(true)
                    .tooltip(tooltip)
            };
        for option in &session.config {
            match option.kind.as_str() {
                "select" if !option.options.is_empty() => {
                    let current = option
                        .current_value
                        .as_str()
                        .unwrap_or_default()
                        .to_string();
                    let value = option
                        .options
                        .iter()
                        .find(|c| c.value == current)
                        .map_or(current.clone(), |c| c.name.clone());
                    let icon = setting_icon(option.category.as_deref());
                    let label = match icon {
                        Some(_) => value.clone(),
                        None => format!("{}: {value}", option.name),
                    };
                    // A long value (a model's full name) is cut, so Send
                    // keeps its place; the tooltip has it whole.
                    let (label, tooltip) = if label.chars().count() > CHOICE_CHARS {
                        let cut: String = label.chars().take(CHOICE_CHARS - 1).collect();
                        (
                            format!("{}…", cut.trim_end()),
                            format!("{}: {value}", option.name),
                        )
                    } else {
                        (label, option.name.clone())
                    };
                    let (id, choices, this) =
                        (option.id.clone(), option.options.clone(), this.clone());
                    out.push(
                        menu_button(
                            format!("agent-config-{}", option.id).into(),
                            icon,
                            label,
                            tooltip,
                        )
                        .dropdown_menu(move |menu, _, _| {
                            choices.iter().fold(menu, |menu, choice| {
                                let (this, id, value) =
                                    (this.clone(), id.clone(), choice.value.clone());
                                menu.item(
                                    PopupMenuItem::new(choice.name.clone())
                                        .checked(choice.value == current)
                                        .on_click(move |_, window, cx| {
                                            _ = this.update(cx, |this, cx| {
                                                this.set_config(
                                                    id.clone(),
                                                    Value::String(value.clone()),
                                                    window,
                                                    cx,
                                                )
                                            });
                                        }),
                                )
                            })
                        })
                        .into_any_element(),
                    );
                }
                "boolean" => {
                    let on = option.current_value.as_bool().unwrap_or(false);
                    let id = option.id.clone();
                    let tooltip = option
                        .description
                        .clone()
                        .unwrap_or_else(|| option.name.clone());
                    out.push(
                        Button::new(SharedString::from(format!("agent-config-{}", option.id)))
                            .label(option.name.clone())
                            .xsmall()
                            .when_else(on, |b| b.primary().outline(), |b| b.ghost())
                            .tooltip(tooltip)
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.set_config(id.clone(), Value::Bool(!on), window, cx)
                            }))
                            .into_any_element(),
                    );
                }
                _ => {}
            }
        }
        let offers = |category: &str| {
            session
                .config
                .iter()
                .any(|o| o.category.as_deref() == Some(category))
        };
        if !offers("mode")
            && let Some(modes) = session
                .modes
                .as_ref()
                .filter(|m| m.available_modes.len() > 1)
        {
            let current = modes.current_mode_id.clone();
            let label = modes
                .available_modes
                .iter()
                .find(|m| m.id == current)
                .map_or(current.clone(), |m| m.name.clone());
            let (modes, this) = (modes.available_modes.clone(), this.clone());
            out.push(
                menu_button(
                    "agent-mode".into(),
                    setting_icon(Some("mode")),
                    label,
                    "Mode".into(),
                )
                .dropdown_menu(move |menu, _, _| {
                    modes.iter().fold(menu, |menu, mode| {
                        let (this, id) = (this.clone(), mode.id.clone());
                        menu.item(
                            PopupMenuItem::new(mode.name.clone())
                                .checked(mode.id == current)
                                .on_click(move |_, window, cx| {
                                    _ = this.update(cx, |this, cx| {
                                        this.set_choice(
                                            "session/set_mode",
                                            "modeId",
                                            id.clone(),
                                            window,
                                            cx,
                                        )
                                    });
                                }),
                        )
                    })
                })
                .into_any_element(),
            );
        }
        if !offers("model")
            && let Some(models) = session
                .models
                .as_ref()
                .filter(|m| m.available_models.len() > 1)
        {
            let current = models.current_model_id.clone();
            let label = models
                .available_models
                .iter()
                .find(|m| m.model_id == current)
                .map_or(current.clone(), |m| m.name.clone());
            let models = models.available_models.clone();
            out.push(
                menu_button(
                    "agent-model".into(),
                    setting_icon(Some("model")),
                    label,
                    "Model".into(),
                )
                .dropdown_menu(move |menu, _, _| {
                    models.iter().fold(menu, |menu, model| {
                        let (this, id) = (this.clone(), model.model_id.clone());
                        menu.item(
                            PopupMenuItem::new(model.name.clone())
                                .checked(model.model_id == current)
                                .on_click(move |_, window, cx| {
                                    _ = this.update(cx, |this, cx| {
                                        this.set_choice(
                                            "session/set_model",
                                            "modelId",
                                            id.clone(),
                                            window,
                                            cx,
                                        )
                                    });
                                }),
                        )
                    })
                })
                .into_any_element(),
            );
        }
        out
    }

    /// What shows instead of the conversation while there is none.
    fn render_status(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let theme = cx.theme().clone();
        let name = self.agent_name();
        let message = |text: String| {
            div()
                .text_sm()
                .text_color(theme.muted_foreground)
                .whitespace_normal()
                .child(text)
        };
        let body = match &self.state {
            State::Ready if self.entries.is_empty() => v_flex().gap_2().child(message(format!(
                "Ask {name} about this project. It reads and changes files through the editor and asks before it acts."
            ))),
            State::Ready => return None,
            State::NoAgents => v_flex().gap_2().child(message(
                "No agent that speaks the Agent Client Protocol was found. Install Antigravity CLI (agy), Gemini CLI, \
                 OpenCode, Kimi Code, Mistral Vibe, Lumo Code, or Claude Code or Codex with Node.js (npx runs their ACP adapters); \
                 or add your own to settings.toml under [acp_agents]."
                    .into(),
            )),
            State::Idle | State::Starting => h_flex()
                .gap_2()
                .child(Spinner::new().small())
                .child(message(format!("Starting {name}…"))),
            State::SignIn => {
                let methods: Vec<AuthMethod> = self
                    .initialized
                    .as_ref()
                    .map(|i| i.auth_methods.clone())
                    .unwrap_or_default();
                let mut list = v_flex()
                    .gap_2()
                    .child(message(format!("{name} needs you to sign in.")));
                for (ix, method) in methods.iter().enumerate() {
                    if method.kind.as_deref() == Some("terminal") {
                        continue;
                    }
                    let id = method.id.clone();
                    list = list.child(
                        Button::new(("agent-sign-in", ix))
                            .label(method.name.clone())
                            .small()
                            .outline()
                            .when_some(method.description.clone(), |b, d| b.tooltip(d))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.sign_in(id.clone(), window, cx)
                            })),
                    );
                }
                list.child(message(format!(
                    "Or sign in by running {name} in a terminal, then start a new conversation here."
                )))
            }
            State::Failed(error) => v_flex()
                .gap_2()
                .child(
                    div()
                        .text_sm()
                        .text_color(theme.danger)
                        .whitespace_normal()
                        .child(error.clone()),
                )
                .child(
                    Button::new("agent-retry")
                        .label("Start Again")
                        .small()
                        .outline()
                        .on_click(cx.listener(|this, _, window, cx| this.start(window, cx))),
                ),
        };
        Some(div().p_3().child(body).into_any_element())
    }
}

/// The icon a setting of the session shows in place of its name, for the
/// kinds whose value is clear next to it.
/// An ISO 8601 time as how long ago it was.
fn when(iso: &str) -> String {
    match crate::builtin_agent::store::parse_iso8601(iso) {
        Some(secs) => crate::git::ago(secs as i64),
        None => iso.to_string(),
    }
}

fn setting_icon(category: Option<&str>) -> Option<IconName> {
    match category? {
        "model" => Some(IconName::Sparkles),
        "thought_level" => Some(IconName::Brain),
        "mode" => Some(IconName::Shield),
        _ => None,
    }
}

/// `text`, cut to what a tool's output shows.
fn clip(text: &str) -> String {
    let mut out: String = text
        .lines()
        .take(OUTPUT_LINES)
        .collect::<Vec<_>>()
        .join("\n");
    if out.len() > OUTPUT_CHARS {
        let mut end = OUTPUT_CHARS;
        while !out.is_char_boundary(end) {
            end -= 1;
        }
        out.truncate(end);
    }
    if out.len() < text.trim_end().len() {
        out.push_str("\n…");
    }
    out
}

/// Lines added and removed from `old` to `new`.
fn line_counts(old: Option<&str>, new: &str) -> (usize, usize) {
    let diff = similar::TextDiff::from_lines(old.unwrap_or_default(), new);
    let mut counts = (0, 0);
    for change in diff.iter_all_changes() {
        match change.tag() {
            similar::ChangeTag::Insert => counts.0 += 1,
            similar::ChangeTag::Delete => counts.1 += 1,
            similar::ChangeTag::Equal => {}
        }
    }
    counts
}

impl Focusable for AgentPanel {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.input.focus_handle(cx)
    }
}

impl Render for AgentPanel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let status = self.render_status(cx);
        let ready = matches!(self.state, State::Ready);
        let this = cx.entity().downgrade();
        let thread = MessageScroller::new(
            "agent-thread",
            self.scroller.clone(),
            move |ix, window, cx| {
                this.update(cx, |this, cx| this.render_row(ix, window, cx))
                    .unwrap_or_else(|_| div().into_any_element())
            },
        )
        .with_row_style(StyleRefinement::default().pb(px(2.)));
        let usage = self
            .session
            .as_ref()
            .and_then(|s| s.usage)
            .filter(|(used, size)| *used > 0 && *size > 0)
            .map(|(used, size)| format!("{}% of context", used * 100 / size));
        let stop = self.running.then(|| {
            Button::new("agent-stop")
                .icon(IconName::Square)
                .small()
                .outline()
                .tooltip("Stop")
                .on_click(cx.listener(|this, _, _, cx| this.cancel(cx)))
        });
        let name = self.agent_name();
        let send = Button::new("agent-send")
            .icon(IconName::ArrowUp)
            .small()
            .when_else(self.running, |b| b.outline(), |b| b.primary())
            .tooltip(if !self.running {
                "Send (Enter; Shift+Enter starts a new line)".to_string()
            } else if self.steering() {
                format!("Send now: {name} reads it before it finishes (Enter)")
            } else {
                format!("Send when {name} finishes (Enter)")
            })
            .disabled(!ready)
            .on_click(cx.listener(|this, _, window, cx| this.send(window, cx)));
        v_flex()
            .key_context(CONTEXT)
            .size_full()
            .child(self.render_header(cx))
            .children(status)
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .when(self.entries.is_empty(), |d| d.h_0())
                    .child(thread),
            )
            .child(
                v_flex()
                    .p_2()
                    .gap_1()
                    .border_t_1()
                    .border_color(theme.border)
                    .children(self.render_queued(cx))
                    .child(Textarea::new(&self.input).small())
                    .child(
                        // The choices wrap in their own box, so Send keeps
                        // its place on the right however many there are.
                        h_flex()
                            .gap_2()
                            .child(
                                h_flex()
                                    .flex_1()
                                    .min_w_0()
                                    .gap_1()
                                    .flex_wrap()
                                    .children(self.render_choices(cx)),
                            )
                            .child(
                                h_flex()
                                    .flex_none()
                                    .gap_2()
                                    .children(usage.map(|usage| {
                                        div()
                                            .text_xs()
                                            .text_color(theme.muted_foreground)
                                            .child(usage)
                                    }))
                                    .children(stop)
                                    .child(send),
                            ),
                    ),
            )
    }
}

/// The most characters a choice under the input shows.
const CHOICE_CHARS: usize = 24;

/// A prompt as the user wrote it: agents replaying a conversation (Kimi)
/// send it with the notes they added for their model, in
/// `<system-reminder>` blocks, which their own windows leave out too.
fn shown_prompt(text: &str) -> String {
    const OPEN: &str = "<system-reminder>";
    const CLOSE: &str = "</system-reminder>";
    let mut out = String::new();
    let mut rest = text;
    while let Some(start) = rest.find(OPEN) {
        out.push_str(&rest[..start]);
        match rest[start..].find(CLOSE) {
            Some(end) => rest = &rest[start + end + CLOSE.len()..],
            None => {
                rest = "";
                break;
            }
        }
    }
    out.push_str(rest);
    out.trim().to_string()
}

#[cfg(test)]
mod tests {
    use super::shown_prompt;

    #[test]
    fn replayed_prompts_leave_out_the_agents_notes() {
        assert_eq!(
            shown_prompt("Look at CHANGELOG.md<system-reminder>\nToday is …\n</system-reminder>"),
            "Look at CHANGELOG.md"
        );
        assert_eq!(
            shown_prompt("a <system-reminder>x</system-reminder> b"),
            "a  b"
        );
        assert_eq!(shown_prompt("cut <system-reminder>x"), "cut");
        assert_eq!(shown_prompt("plain"), "plain");
    }
}
