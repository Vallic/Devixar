//! The window's side of the coding agents' editor connections
//! ([`crate::agent_ide`], Claude Code's and Gemini CLI's): answering their
//! tool calls, showing the changes they propose over the editor for Accept
//! or Reject, and telling them where the selection is and which files are
//! open.

use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::diff::{Diff, DiffMode, DiffState};
use gpui_kit::component::input::RopeExt as _;
use gpui_kit::component::{ActiveTheme as _, Sizable as _, WindowExt as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use serde_json::{Value, json};

use super::Workspace;
use crate::agent_ide::{self, Agent, Call, Incoming, Reply, Server, gemini};
use crate::editor::EditorTab;
use crate::settings::Settings;

/// How long the selection must stay put before the agents hear of it.
const SELECTION_PAUSE: Duration = Duration::from_millis(120);

/// The most open files Gemini CLI is told of, and the most of a selection:
/// what it keeps.
const GEMINI_FILES: usize = 10;
const GEMINI_SELECTION: usize = 16 * 1024;

/// Who a diff over the editor is for.
#[derive(Clone, PartialEq, Eq)]
pub(super) enum Asker {
    /// Claude Code or Gemini CLI, through its editor connection.
    Ide(Agent),
    /// An agent in the Agent tool window, waiting on question `key`.
    Acp { name: String, key: u64 },
    /// A change an agent in the Agent tool window made or proposed, shown
    /// to look at: nothing waits on it.
    View { name: String },
}

impl Asker {
    fn name(&self) -> &str {
        match self {
            Asker::Ide(agent) => agent.name(),
            Asker::Acp { name, .. } | Asker::View { name } => name,
        }
    }
}

/// Changes an agent proposes for a file, waiting for Accept or Reject.
pub(super) struct Proposal {
    pub(super) agent: Asker,
    client: u64,
    /// What the agent calls this diff: Claude Code's tab name, the path as
    /// Gemini CLI sent it.
    tab_name: String,
    path: PathBuf,
    new_text: String,
    /// The file does not exist yet.
    created: bool,
    /// None when the texts are the same.
    state: Option<Entity<DiffState>>,
    /// Claude Code waits on this for the answer; Gemini CLI is told it in a
    /// notification.
    reply: Option<Reply>,
}

impl Proposal {
    pub(super) fn new(
        agent: Asker,
        client: u64,
        tab_name: String,
        path: PathBuf,
        old: Option<&str>,
        new_text: String,
        cx: &mut App,
    ) -> Self {
        Self {
            agent,
            client,
            tab_name,
            created: old.is_none(),
            state: diff_state(&path, old.unwrap_or_default(), &new_text, cx),
            path,
            new_text,
            reply: None,
        }
    }
}

/// What the window keeps for the coding agents.
#[derive(Default)]
pub(super) struct Ide {
    claude: Option<Server>,
    gemini: Option<gemini::Server>,
    _claude_incoming: Option<Task<()>>,
    _gemini_incoming: Option<Task<()>>,
    proposals: Vec<Proposal>,
    selection_task: Option<Task<()>>,
    /// The selection Claude Code was last told of.
    last_selection: Option<Value>,
    /// The open files Gemini CLI was last told of.
    last_context: Option<Value>,
    /// The active file, and when it became so (ms since 1970).
    active_since: Option<(PathBuf, u64)>,
}

impl Ide {
    /// The variables that point an agent started in a terminal of this
    /// window at it.
    pub(super) fn env(&self) -> Vec<(String, String)> {
        let mut env = self.claude.as_ref().map(Server::env).unwrap_or_default();
        env.extend(
            self.gemini
                .as_ref()
                .map(gemini::Server::env)
                .unwrap_or_default(),
        );
        env
    }
}

/// Whether Claude Code is set up on this computer: its folder exists.
fn claude_code_used() -> bool {
    agent_ide::claude_dir().is_some_and(|dir| dir.is_dir())
}

/// Whether Gemini CLI is set up on this computer: its folder exists.
fn gemini_cli_used() -> bool {
    gemini::gemini_dir().is_some_and(|dir| dir.is_dir())
}

impl Workspace {
    /// Listens for the agents the settings ask for that are set up here;
    /// stops listening for those turned off.
    pub(super) fn refresh_ide(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let settings = Settings::global(cx);
        let claude = settings.claude_code_ide && claude_code_used();
        let gemini = settings.gemini_cli_ide && gemini_cli_used();
        let mut changed = false;
        if claude != self.ide.claude.is_some() {
            changed = true;
            self.close_proposals(|p| p.agent == Asker::Ide(Agent::Claude), cx);
            self.ide.claude = None;
            self.ide._claude_incoming = None;
            if claude {
                match Server::start(std::slice::from_ref(&self.root)) {
                    Ok((server, incoming)) => {
                        log::info!("Claude Code can connect on port {}", server.port());
                        self.ide.claude = Some(server);
                        self.ide._claude_incoming =
                            Some(self.listen(Agent::Claude, incoming, window, cx));
                    }
                    Err(err) => log::warn!("Claude Code connection: {err}"),
                }
            }
        }
        if gemini != self.ide.gemini.is_some() {
            changed = true;
            self.close_proposals(|p| p.agent == Asker::Ide(Agent::Gemini), cx);
            self.ide.gemini = None;
            self.ide._gemini_incoming = None;
            if gemini {
                match gemini::Server::start(std::slice::from_ref(&self.root)) {
                    Ok((server, incoming)) => {
                        log::info!("Gemini CLI can connect on port {}", server.port());
                        self.ide.gemini = Some(server);
                        self.ide._gemini_incoming =
                            Some(self.listen(Agent::Gemini, incoming, window, cx));
                    }
                    Err(err) => log::warn!("Gemini CLI connection: {err}"),
                }
            }
        }
        if changed {
            let env = self.ide.env();
            self.terminal
                .update(cx, |terminal, _| terminal.set_extra_env(env));
        }
    }

    /// Hands what `agent` sends to the window, while both are there.
    fn listen(
        &self,
        agent: Agent,
        incoming: smol::channel::Receiver<Incoming>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Task<()> {
        cx.spawn_in(window, async move |this, cx| {
            while let Ok(message) = incoming.recv().await {
                let alive = this.update_in(cx, |this, window, cx| {
                    this.on_ide(agent, message, window, cx)
                });
                if alive.is_err() {
                    break;
                }
            }
        })
    }

    fn on_ide(
        &mut self,
        agent: Agent,
        message: Incoming,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match message {
            Incoming::Connected => {
                // The newcomer hears where things are at once.
                match agent {
                    Agent::Claude => self.ide.last_selection = None,
                    Agent::Gemini => self.ide.last_context = None,
                }
                self.selection_changed(window, cx);
            }
            Incoming::Disconnected(client) => self.close_proposals(|p| p.client == client, cx),
            Incoming::Call(call) => match agent {
                Agent::Claude => self.on_claude_call(call, window, cx),
                Agent::Gemini => self.on_gemini_call(call, cx),
            },
        }
    }

    fn on_claude_call(&mut self, call: Call, window: &mut Window, cx: &mut Context<Self>) {
        let Call {
            client,
            tool,
            args,
            reply,
        } = call;
        let text = |key: &str| args[key].as_str().unwrap_or_default().to_string();
        match tool.as_str() {
            "openFile" => {
                let path = self.ide_path(&text("filePath"));
                let frontmost = args["makeFrontmost"].as_bool().unwrap_or(true);
                match self.ide_open_file(&path, &args, window, cx) {
                    Ok(_) if frontmost => {
                        reply.texts(&[&format!("Opened file: {}", path.display())])
                    }
                    Ok(lines) => reply.json(&json!({
                        "success": true,
                        "filePath": path,
                        "languageId": self.language_id(&path, cx),
                        "lineCount": lines,
                    })),
                    Err(err) => reply.error(&err),
                }
            }
            "openDiff" => {
                let path = self.ide_path(&text("new_file_path"));
                let old = std::fs::read_to_string(self.ide_path(&text("old_file_path"))).ok();
                let proposal = Proposal::new(
                    Asker::Ide(Agent::Claude),
                    client,
                    text("tab_name"),
                    path,
                    old.as_deref(),
                    text("new_file_contents"),
                    cx,
                );
                self.show_proposal(
                    Proposal {
                        reply: Some(reply),
                        ..proposal
                    },
                    cx,
                );
            }
            "close_tab" => {
                // Answered in Claude Code's own prompt: the diff closes.
                let name = text("tab_name");
                self.end_proposals(|p| p.client == client && p.tab_name == name, cx);
                reply.texts(&["TAB_CLOSED"]);
            }
            "closeAllDiffTabs" => {
                let closed = self.end_proposals(|p| p.client == client, cx);
                reply.texts(&[&format!("CLOSED_{closed}_DIFF_TABS")]);
            }
            "getDiagnostics" => {
                let only = args["uri"]
                    .as_str()
                    .and_then(|uri| crate::lsp::path_text(uri, cfg!(windows)))
                    .map(|path| dunce::canonicalize(&path).unwrap_or_else(|_| PathBuf::from(path)));
                let reported = self.lsp.read(cx).reported();
                let mut files: Vec<_> = reported
                    .iter()
                    .filter(|(path, list)| {
                        !list.is_empty() && only.as_ref().is_none_or(|only| only == *path)
                    })
                    .collect();
                files.sort_by(|a, b| a.0.cmp(b.0));
                let files: Vec<Value> = files
                    .into_iter()
                    .map(|(path, list)| json!({ "uri": file_url(path), "diagnostics": list }))
                    .collect();
                reply.json(&Value::Array(files));
            }
            "getCurrentSelection" => reply.json(&self.selection(cx).unwrap_or_else(no_editor)),
            "getLatestSelection" => {
                let latest = self
                    .ide
                    .last_selection
                    .clone()
                    .or_else(|| self.selection(cx));
                reply.json(&latest.unwrap_or_else(no_editor));
            }
            "getOpenEditors" => {
                let editor = self.editor.read(cx);
                let active = editor.active_path().map(Path::to_path_buf);
                let tabs: Vec<Value> = editor
                    .tabs()
                    .iter()
                    .map(|tab| {
                        json!({
                            "uri": file_url(&tab.path),
                            "isActive": active.as_ref() == Some(&tab.path),
                            "label": tab.file_name(),
                            "languageId": tab.language.as_ref().map_or("plaintext", |l| l.id.as_str()),
                            "isDirty": tab.dirty,
                        })
                    })
                    .collect();
                reply.json(&json!({ "tabs": tabs }));
            }
            "getWorkspaceFolders" => reply.json(&json!({
                "success": true,
                "folders": [{
                    "name": self.project_name.to_string(),
                    "uri": file_url(&self.root),
                    "path": self.root,
                }],
                "rootPath": self.root,
            })),
            "checkDocumentDirty" => {
                let path = self.ide_path(&text("filePath"));
                let dirty = self
                    .editor
                    .read(cx)
                    .tabs()
                    .iter()
                    .find(|tab| tab.path == path)
                    .map(|tab| tab.dirty);
                reply.json(&match dirty {
                    Some(dirty) => json!({
                        "success": true,
                        "filePath": path,
                        "isDirty": dirty,
                        "isUntitled": false,
                    }),
                    None => json!({
                        "success": false,
                        "message": format!("Document not open: {}", path.display()),
                    }),
                });
            }
            "saveDocument" => {
                let path = self.ide_path(&text("filePath"));
                let saved = self
                    .editor
                    .update(cx, |editor, cx| editor.save_path(&path, window, cx));
                reply.json(&match saved {
                    Some(true) => json!({
                        "success": true,
                        "filePath": path,
                        "saved": true,
                        "message": "Document saved successfully",
                    }),
                    Some(false) => json!({
                        "success": false,
                        "filePath": path,
                        "message": "The editor could not save it (read-only, or changed on disk).",
                    }),
                    None => json!({
                        "success": false,
                        "message": format!("Document not open: {}", path.display()),
                    }),
                });
            }
            _ => reply.error(&format!("{} has no tool {tool}", agent_ide::IDE_NAME)),
        }
    }

    fn on_gemini_call(&mut self, call: Call, cx: &mut Context<Self>) {
        let Call {
            client,
            tool,
            args,
            reply,
        } = call;
        let file_path = args["filePath"].as_str().unwrap_or_default().to_string();
        match tool.as_str() {
            "openDiff" => {
                let path = self.ide_path(&file_path);
                let old = std::fs::read_to_string(&path).ok();
                let new_text = args["newContent"].as_str().unwrap_or_default().to_string();
                let proposal = Proposal::new(
                    Asker::Ide(Agent::Gemini),
                    client,
                    file_path,
                    path,
                    old.as_deref(),
                    new_text,
                    cx,
                );
                self.show_proposal(proposal, cx);
                // Shown; the answer follows in a notification.
                reply.texts(&[]);
            }
            "closeDiff" => {
                // Answered in Gemini CLI's own prompt: it knows the answer,
                // so it is not told one. It reads the text from here.
                let at = self
                    .ide
                    .proposals
                    .iter()
                    .position(|p| p.client == client && p.tab_name == file_path);
                let content = at.map(|at| self.ide.proposals.remove(at).new_text);
                if content.is_some() {
                    cx.notify();
                }
                reply.json(&json!({ "content": content }));
            }
            _ => reply.error(&format!("{} has no tool {tool}", agent_ide::IDE_NAME)),
        }
    }

    /// Shows `proposal`; one the agent asked for before under the same name
    /// is replaced.
    pub(super) fn show_proposal(&mut self, proposal: Proposal, cx: &mut Context<Self>) {
        self.ide
            .proposals
            .retain(|p| !(p.client == proposal.client && p.tab_name == proposal.tab_name));
        self.ide.proposals.push(proposal);
        cx.notify();
    }

    /// Shows `proposal` before any waiting: one asked for to look at.
    pub(super) fn show_proposal_first(&mut self, proposal: Proposal, cx: &mut Context<Self>) {
        self.ide
            .proposals
            .retain(|p| !(p.client == proposal.client && p.tab_name == proposal.tab_name));
        self.ide.proposals.insert(0, proposal);
        cx.notify();
    }

    /// A path an agent sent, as the editor names it: absolute, resolved.
    fn ide_path(&self, path: &str) -> PathBuf {
        let path = Path::new(path);
        let path = if path.is_absolute() {
            path.to_path_buf()
        } else {
            self.root.join(path)
        };
        dunce::canonicalize(&path).unwrap_or(path)
    }

    fn language_id(&self, path: &Path, cx: &App) -> String {
        crate::languages::Languages::global(cx)
            .for_path(path)
            .map_or_else(|| "plaintext".to_string(), |l| l.id.clone())
    }

    /// Opens a file for Claude Code, selecting the text it names. The focus
    /// stays where it is: on the terminal, where Claude Code is talked to.
    /// The file's line count.
    fn ide_open_file(
        &mut self,
        path: &Path,
        args: &Value,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<usize, String> {
        if !path.is_file() {
            return Err(format!("File not found: {}", path.display()));
        }
        let focused = window.focused(cx);
        self.open_file(path, window, cx);
        let editor = self.editor.read(cx);
        let Some(tab) = editor.active_tab().filter(|tab| tab.path == path) else {
            return Err(format!("Could not open {}", path.display()));
        };
        let state = tab.state.clone();
        let text = tab.text(cx);
        let range = agent_ide::open_file_selection(
            &text,
            args["startText"].as_str().unwrap_or_default(),
            args["endText"].as_str().unwrap_or_default(),
            args["selectToEndOfLine"].as_bool().unwrap_or(false),
        );
        if let Some(range) = range {
            let line = state.read(cx).text().offset_to_position(range.start).line;
            self.open_at(path, line, 0, window, cx);
            state.update(cx, |state, cx| state.set_selected_range(range, cx));
        }
        if let Some(focused) = focused {
            focused.focus(window, cx);
        }
        Ok(text.lines().count().max(1))
    }

    /// The active editor's selection, as Claude Code reads it; None without
    /// an open file.
    fn selection(&self, cx: &App) -> Option<Value> {
        let tab = self.editor.read(cx).active_tab()?;
        let state = tab.state.read(cx);
        let range = state.selected_range();
        let text = state.text();
        let start = text.offset_to_position(range.start);
        let end = text.offset_to_position(range.end);
        Some(json!({
            "success": true,
            "text": state.selected_text().to_string(),
            "filePath": tab.path,
            "fileUrl": file_url(&tab.path),
            "selection": {
                "start": { "line": start.line, "character": start.character },
                "end": { "line": end.line, "character": end.character },
                "isEmpty": range.is_empty(),
            },
        }))
    }

    /// The caret or the selection moved, or another tab became active, or
    /// one closed: the connected agents hear of it once it stays put.
    pub(super) fn selection_changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let claude = self.ide.claude.as_ref().is_some_and(Server::connected);
        let gemini = self
            .ide
            .gemini
            .as_ref()
            .is_some_and(gemini::Server::connected);
        if !claude && !gemini {
            return;
        }
        self.ide.selection_task = Some(cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(SELECTION_PAUSE).await;
            _ = this.update(cx, |this, cx| {
                this.tell_claude_selection(cx);
                this.tell_gemini_files(cx);
            });
        }));
    }

    fn tell_claude_selection(&mut self, cx: &App) {
        let Some(server) = self.ide.claude.as_ref().filter(|s| s.connected()) else {
            return;
        };
        let Some(selection) = self.selection(cx) else {
            return;
        };
        if self.ide.last_selection.as_ref() == Some(&selection) {
            return;
        }
        let mut params = selection.clone();
        if let Some(params) = params.as_object_mut() {
            params.remove("success");
        }
        server.notify("selection_changed", params);
        self.ide.last_selection = Some(selection);
    }

    fn tell_gemini_files(&mut self, cx: &App) {
        if !self
            .ide
            .gemini
            .as_ref()
            .is_some_and(gemini::Server::connected)
        {
            return;
        }
        let context = self.gemini_files(cx);
        if self.ide.last_context.as_ref() == Some(&context) {
            return;
        }
        if let Some(server) = &self.ide.gemini {
            server.notify_all("ide/contextUpdate", context.clone());
        }
        self.ide.last_context = Some(context);
    }

    /// The open files as Gemini CLI reads them: the active one first, with
    /// the cursor (1-based) and the selected text, then the others, most
    /// recently used first. Gemini CLI orders them by their time stamps.
    fn gemini_files(&mut self, cx: &App) -> Value {
        let editor = self.editor.read(cx);
        let active = editor.active_tab().map(|tab| tab.path.clone());
        let since = match (&self.ide.active_since, &active) {
            (Some((path, at)), Some(active)) if path == active => *at,
            _ => SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_or(0, |time| time.as_millis() as u64),
        };
        self.ide.active_since = active.clone().map(|path| (path, since));
        let recent = editor.recent_files();
        let rank = |path: &Path| recent.iter().position(|p| p == path).unwrap_or(usize::MAX);
        // Files on disk only, as Gemini CLI expects.
        let mut tabs: Vec<&EditorTab> = editor
            .tabs()
            .iter()
            .filter(|tab| tab.path.is_file())
            .collect();
        tabs.sort_by_key(|tab| (active.as_ref() != Some(&tab.path), rank(&tab.path)));
        tabs.dedup_by(|a, b| a.path == b.path);
        let files: Vec<Value> = tabs
            .iter()
            .take(GEMINI_FILES)
            .enumerate()
            .map(|(at, tab)| {
                let mut file = json!({
                    "path": tab.path,
                    "timestamp": since.saturating_sub(at as u64),
                });
                if at == 0 && active.as_ref() == Some(&tab.path) {
                    let state = tab.state.read(cx);
                    let cursor = state.cursor_position();
                    file["isActive"] = json!(true);
                    file["cursor"] =
                        json!({ "line": cursor.line + 1, "character": cursor.character + 1 });
                    let selected = state.selected_text().to_string();
                    if !selected.is_empty() {
                        file["selectedText"] = if selected.len() > GEMINI_SELECTION {
                            json!(selected.chars().take(GEMINI_SELECTION).collect::<String>())
                        } else {
                            json!(selected)
                        };
                    }
                }
                file
            })
            .collect();
        json!({ "workspaceState": { "openFiles": files } })
    }

    /// Mention in Claude Code: the active file, and the selected lines.
    pub(super) fn mention_in_claude(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(server) = self.ide.claude.as_ref().filter(|s| s.connected()) else {
            window.push_notification(
                "Claude Code is not connected to this window. Start `claude` in its terminal, or run /ide in Claude Code.",
                cx,
            );
            return;
        };
        let Some(selection) = self.selection(cx) else {
            window.push_notification("Open a file to mention it.", cx);
            return;
        };
        let selected = &selection["selection"];
        let (start, mut end) = (
            selected["start"]["line"].as_u64().unwrap_or(0),
            selected["end"]["line"].as_u64().unwrap_or(0),
        );
        // A selection ending at the start of a line does not take that line.
        if end > start && selected["end"]["character"].as_u64() == Some(0) {
            end -= 1;
        }
        let lines = if selected["isEmpty"].as_bool() == Some(true) {
            json!({ "lineStart": Value::Null, "lineEnd": Value::Null })
        } else {
            json!({ "lineStart": start, "lineEnd": end })
        };
        let mut params = json!({ "filePath": selection["filePath"] });
        if let (Some(params), Some(lines)) = (params.as_object_mut(), lines.as_object()) {
            params.extend(lines.clone());
        }
        server.notify("at_mentioned", params);
    }

    /// Closes the proposals `which` picks, at Claude Code's asking. One still
    /// waiting is answered as rejected, as Claude Code's other editors do:
    /// it has its answer from its own prompt already. How many closed.
    fn end_proposals(
        &mut self,
        which: impl Fn(&Proposal) -> bool,
        cx: &mut Context<Self>,
    ) -> usize {
        let (ended, kept): (Vec<_>, Vec<_>) = std::mem::take(&mut self.ide.proposals)
            .into_iter()
            .partition(|p| which(p));
        self.ide.proposals = kept;
        let count = ended.len();
        for mut proposal in ended {
            if let Some(reply) = proposal.reply.take() {
                reply.texts(&["DIFF_REJECTED", &proposal.tab_name]);
            }
        }
        if count > 0 {
            cx.notify();
        }
        count
    }

    /// Ends the proposals `which` picks unanswered: their agent has gone, or
    /// the window stopped listening for it.
    pub(super) fn close_proposals(
        &mut self,
        which: impl Fn(&Proposal) -> bool,
        cx: &mut Context<Self>,
    ) {
        let before = self.ide.proposals.len();
        self.ide.proposals.retain(|p| !which(p));
        if self.ide.proposals.len() != before {
            cx.notify();
        }
    }

    /// Accept or Reject on the first proposal. The agent writes the file
    /// itself; it reloads here then.
    fn answer_proposal(&mut self, accept: bool, cx: &mut Context<Self>) {
        if self.ide.proposals.is_empty() {
            return;
        }
        let mut proposal = self.ide.proposals.remove(0);
        match proposal.agent.clone() {
            Asker::Acp { key, .. } => self.answer_agent_change(key, accept, cx),
            Asker::View { .. } => {}
            Asker::Ide(Agent::Claude) => {
                if let Some(reply) = proposal.reply.take() {
                    if accept {
                        reply.texts(&["FILE_SAVED", &proposal.new_text]);
                    } else {
                        reply.texts(&["DIFF_REJECTED", &proposal.tab_name]);
                    }
                }
            }
            Asker::Ide(Agent::Gemini) => {
                if let Some(server) = &self.ide.gemini {
                    let (method, params) = if accept {
                        (
                            "ide/diffAccepted",
                            json!({ "filePath": proposal.tab_name, "content": proposal.new_text }),
                        )
                    } else {
                        ("ide/diffRejected", json!({ "filePath": proposal.tab_name }))
                    };
                    server.notify(proposal.client, method, params);
                }
            }
        }
        cx.notify();
    }

    /// The first proposal, over the editor, or None.
    pub(super) fn render_proposal(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let proposal = self.ide.proposals.first()?;
        let theme = cx.theme().clone();
        let more = self.ide.proposals.len() - 1;
        let rel = proposal
            .path
            .strip_prefix(&self.root)
            .unwrap_or(&proposal.path)
            .display()
            .to_string();
        let name = proposal.agent.name().to_string();
        let viewing = matches!(proposal.agent, Asker::View { .. });
        let what = match (viewing, proposal.created) {
            // Shown whether or not the change was made: it is the agent's
            // tool call, which the Agent window marks done or failed.
            (true, true) => format!("{name}'s new file"),
            (true, false) => format!("{name}'s change to"),
            (false, true) => format!("{name} wants to create"),
            (false, false) => format!("{name} wants to change"),
        };
        let elsewhere = match proposal.agent {
            Asker::Ide(_) => "its terminal",
            _ => "the Agent window",
        };
        let mode_button = |id: &'static str, label: &'static str, target: DiffMode| {
            proposal.state.clone().map(|state| {
                let current = state.read(cx).mode();
                Button::new(id)
                    .label(label)
                    .small()
                    .when_else(current == target, |b| b.primary().outline(), |b| b.ghost())
                    .on_click(move |_, _, cx| {
                        state.update(cx, |state, cx| state.set_mode(target, cx))
                    })
            })
        };
        let step = |id: &'static str, icon: IconName, tooltip: &'static str, next: bool| {
            proposal.state.clone().map(|state| {
                Button::new(id)
                    .icon(icon)
                    .ghost()
                    .small()
                    .tooltip(tooltip)
                    .on_click(move |_, _, cx| {
                        state.update(cx, |state, cx| {
                            if next {
                                state.next_change(cx)
                            } else {
                                state.previous_change(cx)
                            }
                        })
                    })
            })
        };
        let header = h_flex()
            .flex_none()
            .gap_2()
            .px_3()
            .py_1p5()
            .border_b_1()
            .border_color(theme.border)
            .bg(theme.title_bar)
            .child(
                gpui_kit::component::Icon::new(IconName::Bot)
                    .small()
                    .text_color(theme.primary),
            )
            .child(
                div()
                    .text_sm()
                    .text_color(theme.muted_foreground)
                    .child(what),
            )
            .child(div().text_sm().font_weight(FontWeight::SEMIBOLD).child(rel))
            .when(more > 0, |this| {
                this.child(
                    div()
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .child(format!("{more} more waiting")),
                )
            })
            .child(div().flex_1())
            .children(mode_button(
                "ide-diff-split",
                "Side by Side",
                DiffMode::Split,
            ))
            .children(mode_button(
                "ide-diff-unified",
                "Unified",
                DiffMode::Unified,
            ))
            .children(step(
                "ide-diff-prev",
                IconName::ArrowUp,
                "Previous change",
                false,
            ))
            .children(step(
                "ide-diff-next",
                IconName::ArrowDown,
                "Next change",
                true,
            ))
            .child(div().w(px(8.)))
            .when(viewing, |this| {
                this.child(
                    Button::new("ide-diff-close")
                        .label("Close")
                        .small()
                        .outline()
                        .on_click(cx.listener(|this, _, _, cx| this.answer_proposal(false, cx))),
                )
            })
            .when(!viewing, |this| {
                this.child(
                    Button::new("ide-diff-reject")
                        .label("Reject")
                        .small()
                        .outline()
                        .tooltip(format!(
                            "Tell {name} no; you can also answer in {elsewhere}"
                        ))
                        .on_click(cx.listener(|this, _, _, cx| this.answer_proposal(false, cx))),
                )
                .child(
                    Button::new("ide-diff-accept")
                        .label("Accept")
                        .small()
                        .primary()
                        .tooltip(format!("Let {name} write these changes"))
                        .on_click(cx.listener(|this, _, _, cx| this.answer_proposal(true, cx))),
                )
            });
        let body = match &proposal.state {
            Some(state) => div()
                .flex_1()
                .min_h_0()
                .child(Diff::new(state))
                .into_any_element(),
            None => div()
                .p_4()
                .text_sm()
                .text_color(theme.muted_foreground)
                .child("No differences.")
                .into_any_element(),
        };
        Some(
            v_flex()
                .absolute()
                .inset_0()
                .occlude()
                .bg(theme.background)
                .child(header)
                .child(body)
                .into_any_element(),
        )
    }
}

fn no_editor() -> Value {
    json!({ "success": false, "message": "No active editor found" })
}

fn file_url(path: &Path) -> String {
    crate::lsp::path_to_uri(path).to_string()
}

/// The diff Accept and Reject are shown with; None when nothing changes.
fn diff_state(path: &Path, old: &str, new: &str, cx: &mut App) -> Option<Entity<DiffState>> {
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let patch = crate::diff_view::patch_of(&name, old, new);
    let files = crate::diff_view::files(&patch, cx)
        .ok()
        .filter(|f| !f.is_empty())?;
    Some(cx.new(|cx| DiffState::new(files, cx).with_mode(DiffMode::Split)))
}
