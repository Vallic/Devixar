//! Language Server Protocol client: one server process per command and
//! project, started on demand when a file of its language opens.
//! Completion, hover (Ctrl+Q), go to definition (Ctrl+B), diagnostics and
//! formatting (Ctrl+Alt+L) go through the editor's provider hooks.

use std::collections::{HashMap, HashSet};
use std::io::{BufRead, BufReader, Write as _};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::rc::Rc;
use std::str::FromStr as _;
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use std::sync::{Arc, Mutex};

use anyhow::{Context as _, Result, anyhow};
use gpui_kit::component::WindowExt as _;
use gpui_kit::component::input::{
    CodeActionProvider, CompletionProvider, DefinitionProvider, EditorState, HoverProvider,
    InputEdit, Rope, RopeExt as _, TextDecoration, TextDecorationCollection,
};
use gpui_kit::*;
use lsp_types::notification::Notification as _;
use lsp_types::{self as lsp, CompletionContext, CompletionResponse, Uri};
use serde_json::{Value, json};

use crate::editor::{EditorPane, Edits};
use crate::languages::{LanguageDef, Languages, ServerDef, which};
use crate::matching::{self, Fit};
use crate::settings::Settings;

actions!(lsp, [FormatDocument]);

pub fn init(cx: &mut App) {
    crate::keymap::bind_built_in(
        cx,
        [KeyBinding::new(
            "ctrl-alt-l",
            FormatDocument,
            Some("Workspace && !Terminal"),
        )],
    );
}

// ------------------------------------------------------------------ uris

pub fn path_to_uri(path: &Path) -> Uri {
    let s = uri_text(&path.to_string_lossy(), cfg!(windows));
    Uri::from_str(&s).unwrap_or_else(|_| Uri::from_str("file:///").unwrap())
}

pub fn uri_to_path(uri: &Uri) -> Option<PathBuf> {
    path_text(uri.as_str(), cfg!(windows)).map(PathBuf::from)
}

/// A path's `file://` URI. `windows`: a Windows path, `C:\a\b.rs` →
/// `file:///C:/a/b.rs`, `\\server\share\a` → `file://server/share/a`;
/// the `\\?\` that canonical paths start with is left out.
pub(crate) fn uri_text(path: &str, windows: bool) -> String {
    let mut out = String::from("file://");
    let mut path = path.to_string();
    if windows {
        if let Some(rest) = path.strip_prefix(r"\\?\UNC\") {
            path = format!(r"\\{rest}");
        } else if let Some(rest) = path.strip_prefix(r"\\?\") {
            path = rest.to_string();
        }
        path = path.replace('\\', "/");
        if let Some(unc) = path.strip_prefix("//") {
            let (host, rest) = unc.split_once('/').unwrap_or((unc, ""));
            out.push_str(host);
            path = format!("/{rest}");
        } else if path.as_bytes().get(1) == Some(&b':') {
            path.insert(0, '/');
        }
    }
    for b in path.bytes() {
        if b.is_ascii_alphanumeric() || b"/-._~".contains(&b) || (windows && b == b':') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// The path a `file://` URI names; see [`uri_text`]. Servers on Windows
/// write the drive as they like: `file:///c%3A/a`.
pub(crate) fn path_text(uri: &str, windows: bool) -> Option<String> {
    let rest = uri.strip_prefix("file://")?;
    let bytes = rest.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let Ok(b) = u8::from_str_radix(&rest[i + 1..i + 3], 16)
        {
            out.push(b);
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    let path = String::from_utf8_lossy(&out).into_owned();
    if !windows {
        return Some(path);
    }
    let drive = |p: &str| p.as_bytes().get(1) == Some(&b':');
    let mut path = match path.strip_prefix('/') {
        // `/C:/a` → `C:/a`; `/a` has no drive and stays.
        Some(rest) if drive(rest) => rest.to_string(),
        Some(_) => path,
        // A host: `server/share/a` → `\\server\share\a`. A drive is an
        // older form without the slash.
        None if !path.is_empty() && !drive(&path) => format!("//{path}"),
        None => path,
    };
    // The drive as Windows writes it, so it reads the same as a tab's path.
    if drive(&path) {
        path[..1].make_ascii_uppercase();
    }
    Some(path.replace('/', "\\"))
}

// ------------------------------------------------------- position encoding

/// Character column (what the editor uses) to the server's encoding.
fn to_server_col(line: &str, chars: u32, utf16: bool) -> u32 {
    if !utf16 {
        return chars;
    }
    line.chars()
        .take(chars as usize)
        .map(|c| c.len_utf16() as u32)
        .sum()
}

/// Server column to character column.
fn from_server_col(line: &str, col: u32, utf16: bool) -> u32 {
    if !utf16 {
        return col;
    }
    let mut units = 0;
    let mut chars = 0;
    for c in line.chars() {
        if units >= col {
            break;
        }
        units += c.len_utf16() as u32;
        chars += 1;
    }
    chars
}

fn line_of(rope: &Rope, line: u32) -> String {
    if (line as usize) < rope.lines_len() {
        rope.slice_line(line as usize).to_string()
    } else {
        String::new()
    }
}

fn to_server_pos(rope: &Rope, pos: lsp::Position, utf16: bool) -> lsp::Position {
    let text = line_of(rope, pos.line);
    lsp::Position::new(pos.line, to_server_col(&text, pos.character, utf16))
}

fn from_server_range(rope: &Rope, range: lsp::Range, utf16: bool) -> lsp::Range {
    let start = line_of(rope, range.start.line);
    let end = if range.end.line == range.start.line {
        start.clone()
    } else {
        line_of(rope, range.end.line)
    };
    lsp::Range {
        start: lsp::Position::new(
            range.start.line,
            from_server_col(&start, range.start.character, utf16),
        ),
        end: lsp::Position::new(
            range.end.line,
            from_server_col(&end, range.end.character, utf16),
        ),
    }
}

// ---------------------------------------------------------------- server

type Pending = Arc<Mutex<HashMap<i64, smol::channel::Sender<Result<Value>>>>>;

/// A server's answer that it could not do what it was asked.
#[derive(Debug)]
struct ServerError {
    code: i64,
    message: String,
}

/// The server does not know the request.
const METHOD_NOT_FOUND: i64 = -32601;

impl std::fmt::Display for ServerError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for ServerError {}

impl ServerError {
    fn of(error: &Value) -> Self {
        Self {
            code: error.get("code").and_then(Value::as_i64).unwrap_or(0),
            message: error
                .get("message")
                .and_then(Value::as_str)
                .unwrap_or("request failed")
                .to_string(),
        }
    }
}

/// Messages from the server that need the app: notifications and requests.
enum Incoming {
    Notification {
        method: String,
        params: Value,
    },
    Request {
        id: Value,
        method: String,
        params: Value,
    },
    Exited,
}

pub struct Server {
    pub name: String,
    outgoing: std::sync::mpsc::Sender<Vec<u8>>,
    next_id: AtomicI64,
    pending: Pending,
    ready: AtomicBool,
    /// Notifications sent before `initialized`, in order.
    queued: Mutex<Vec<Value>>,
    pub utf16: AtomicBool,
    capabilities: Mutex<Option<lsp::ServerCapabilities>>,
    /// Taken when the server stops.
    child: Mutex<Option<Child>>,
    /// Set by [`Self::stop`]: an editor tab may hold the server for longer.
    stopped: AtomicBool,
    stderr_tail: Arc<Mutex<Vec<String>>>,
    /// See [`ServerDef::wait_for_index`].
    wait_for_index: bool,
    /// Between the server announcing work in progress (indexing) and its end.
    indexing: AtomicBool,
    /// The files it asked to hear of when they change on disk, by the id
    /// it registered them under.
    watchers: Mutex<HashMap<String, Vec<Watcher>>>,
}

/// Files a server watches: a glob, against the path in `base` when it has
/// one, else against the path in the project and the whole path.
struct Watcher {
    glob: globset::GlobMatcher,
    base: Option<PathBuf>,
    /// Which of creations (1), changes (2) and deletions (4).
    kind: u8,
}

impl Watcher {
    /// The watchers of a server's registration for watched files.
    fn compile(options: Option<&Value>) -> Vec<Watcher> {
        let Some(options) = options.and_then(|options| {
            serde_json::from_value::<lsp::DidChangeWatchedFilesRegistrationOptions>(options.clone())
                .ok()
        }) else {
            return Vec::new();
        };
        options
            .watchers
            .into_iter()
            .filter_map(|watcher| {
                let (pattern, base) = match watcher.glob_pattern {
                    lsp::GlobPattern::String(pattern) => (pattern, None),
                    lsp::GlobPattern::Relative(relative) => {
                        let base = match relative.base_uri {
                            lsp::OneOf::Left(folder) => uri_to_path(&folder.uri),
                            lsp::OneOf::Right(uri) => uri_to_path(&uri),
                        };
                        (relative.pattern, Some(base?))
                    }
                };
                let glob = globset::GlobBuilder::new(&pattern)
                    .literal_separator(true)
                    .build()
                    .ok()?
                    .compile_matcher();
                let kind = watcher.kind.map_or(7, |kind| kind.bits());
                Some(Watcher { glob, base, kind })
            })
            .collect()
    }

    fn matches(&self, path: &Path, root: &Path, change: lsp::FileChangeType) -> bool {
        let bit = match change {
            lsp::FileChangeType::CREATED => 1,
            lsp::FileChangeType::DELETED => 4,
            _ => 2,
        };
        if self.kind & bit == 0 {
            return false;
        }
        match &self.base {
            Some(base) => path
                .strip_prefix(base)
                .is_ok_and(|rest| self.glob.is_match(rest)),
            None => {
                self.glob.is_match(path)
                    || path
                        .strip_prefix(root)
                        .is_ok_and(|rest| self.glob.is_match(rest))
            }
        }
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.stop();
    }
}

impl Server {
    /// Ends the server's process now, whoever still holds the server: its
    /// project is closing, or its servers restart.
    fn stop(&self) {
        let _ = self.send_raw(&json!({"jsonrpc": "2.0", "method": "exit"}));
        self.stopped.store(true, Ordering::SeqCst);
        // Its input closes too. A launcher that only starts the real server
        // (TypeScript's `tsc` on Windows) leaves that one behind when it is
        // killed, and the real server ends when its input does.
        let _ = self.outgoing.send(Vec::new());
        let child = self.child.lock().ok().and_then(|mut child| child.take());
        if let Some(mut child) = child {
            let _ = child.kill();
            // Waited for off the UI thread: a server that holds gigabytes
            // takes a good part of a second to exit, and a window going idle
            // stops all of its servers at once (a 0.8 s freeze with nine).
            let reaper = std::thread::Builder::new()
                .name("lsp-reap".into())
                .spawn(move || {
                    let _ = child.wait();
                });
            if let Err(err) = reaper {
                log::warn!("waiting for {} to end: {err}", self.name);
            }
        }
    }

    fn spawn(
        def: &ServerDef,
        program: &Path,
        root: &Path,
    ) -> Result<(Arc<Self>, smol::channel::Receiver<Incoming>)> {
        let mut child = Command::new(program)
            .args(&def.args)
            .current_dir(root)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .with_context(|| format!("starting {}", def.command))?;
        let mut stdin = child.stdin.take().ok_or_else(|| anyhow!("no stdin"))?;
        let stdout = child.stdout.take().ok_or_else(|| anyhow!("no stdout"))?;
        let stderr = child.stderr.take().ok_or_else(|| anyhow!("no stderr"))?;

        let (out_tx, out_rx) = std::sync::mpsc::channel::<Vec<u8>>();
        std::thread::Builder::new()
            .name(format!("lsp-write-{}", def.command))
            .spawn(move || {
                for body in out_rx {
                    // No message is empty: `stop` asks for the input to close.
                    if body.is_empty() {
                        break;
                    }
                    let header = format!("Content-Length: {}\r\n\r\n", body.len());
                    if stdin.write_all(header.as_bytes()).is_err()
                        || stdin.write_all(&body).is_err()
                    {
                        break;
                    }
                    let _ = stdin.flush();
                }
            })?;

        let pending: Pending = Arc::default();
        let (in_tx, in_rx) = smol::channel::unbounded();
        {
            let pending = pending.clone();
            let command = def.command.clone();
            std::thread::Builder::new()
                .name(format!("lsp-read-{}", def.command))
                .spawn(move || {
                    let mut reader = BufReader::new(stdout);
                    while let Some(message) = read_message(&mut reader) {
                        match message {
                            Some(message) => dispatch(message, &pending, &in_tx),
                            // One message that is not JSON; the next ones
                            // may well be.
                            None => log::warn!("{command}: a message that is not JSON"),
                        }
                    }
                    for (_, tx) in pending.lock().unwrap().drain() {
                        let _ = tx.try_send(Err(anyhow!("language server exited")));
                    }
                    let _ = in_tx.try_send(Incoming::Exited);
                })?;
        }
        let stderr_tail: Arc<Mutex<Vec<String>>> = Arc::default();
        {
            let tail = stderr_tail.clone();
            let name = def.command.clone();
            std::thread::Builder::new()
                .name(format!("lsp-stderr-{}", def.command))
                .spawn(move || {
                    for line in BufReader::new(stderr).lines().map_while(Result::ok) {
                        log::debug!("[{name}] {line}");
                        let mut tail = tail.lock().unwrap();
                        tail.push(line);
                        if tail.len() > 30 {
                            tail.remove(0);
                        }
                    }
                })?;
        }

        Ok((
            Arc::new(Self {
                name: def.command.clone(),
                outgoing: out_tx,
                next_id: AtomicI64::new(1),
                pending,
                ready: AtomicBool::new(false),
                queued: Mutex::default(),
                utf16: AtomicBool::new(true),
                capabilities: Mutex::default(),
                child: Mutex::new(Some(child)),
                stopped: AtomicBool::new(false),
                stderr_tail,
                wait_for_index: def.wait_for_index,
                indexing: AtomicBool::new(false),
                watchers: Mutex::default(),
            }),
            in_rx,
        ))
    }

    fn pid(&self) -> Option<u32> {
        self.child.lock().ok()?.as_ref().map(Child::id)
    }

    /// Asks the server to start work on `root`. One that refuses is ended:
    /// its process would otherwise idle for as long as an editor tab held it,
    /// out of the store's sight.
    fn initialize(
        self: &Arc<Self>,
        root: &Path,
    ) -> impl Future<Output = Result<lsp::InitializeResult>> + use<> {
        let answer = self.request::<lsp::request::Initialize>(Self::initialize_params(root));
        let server = self.clone();
        async move {
            let answer = answer.await;
            if answer.is_err() {
                server.stop();
            }
            answer
        }
    }

    fn send_raw(&self, message: &Value) -> Result<()> {
        // Nothing reads a stopped server's answers: a request would wait forever.
        if self.stopped.load(Ordering::SeqCst) {
            return Err(anyhow!("language server is not running"));
        }
        let body = serde_json::to_vec(message)?;
        self.outgoing
            .send(body)
            .map_err(|_| anyhow!("language server is not running"))
    }

    pub fn is_ready(&self) -> bool {
        self.ready.load(Ordering::SeqCst) && !self.stopped.load(Ordering::SeqCst)
    }

    /// Sends a request; the answer arrives on the returned future.
    pub fn request<R: lsp::request::Request>(
        &self,
        params: R::Params,
    ) -> impl Future<Output = Result<R::Result>> + use<R>
    where
        R::Params: serde::Serialize,
        R::Result: serde::de::DeserializeOwned,
    {
        let id = self.next_id.fetch_add(1, Ordering::SeqCst);
        let (tx, rx) = smol::channel::bounded(1);
        self.pending.lock().unwrap().insert(id, tx);
        let sent = serde_json::to_value(params)
            .map_err(anyhow::Error::from)
            .and_then(|params| {
                self.send_raw(
                    &json!({"jsonrpc": "2.0", "id": id, "method": R::METHOD, "params": params}),
                )
            });
        if sent.is_err() {
            self.pending.lock().unwrap().remove(&id);
        }
        async move {
            sent?;
            let value = rx.recv().await.map_err(|_| anyhow!("no response"))??;
            Ok(serde_json::from_value(value)?)
        }
    }

    pub fn notify<N: lsp::notification::Notification>(&self, params: N::Params)
    where
        N::Params: serde::Serialize,
    {
        let Ok(params) = serde_json::to_value(params) else {
            return;
        };
        let message = json!({"jsonrpc": "2.0", "method": N::METHOD, "params": params});
        if self.stopped.load(Ordering::SeqCst) {
            return;
        }
        if self.is_ready() {
            let _ = self.send_raw(&message);
        } else {
            self.queued.lock().unwrap().push(message);
        }
    }

    fn respond(&self, id: Value, result: Value) {
        let _ = self.send_raw(&json!({"jsonrpc": "2.0", "id": id, "result": result}));
    }

    fn capabilities(&self) -> Option<lsp::ServerCapabilities> {
        self.capabilities.lock().unwrap().clone()
    }

    /// Whether the server takes ranged changes instead of the whole text.
    fn incremental_sync(&self) -> bool {
        let kind = match self.capabilities().and_then(|c| c.text_document_sync) {
            Some(lsp::TextDocumentSyncCapability::Kind(kind)) => Some(kind),
            Some(lsp::TextDocumentSyncCapability::Options(options)) => options.change,
            None => None,
        };
        kind == Some(lsp::TextDocumentSyncKind::INCREMENTAL)
    }

    /// Completions wait while a [`ServerDef::wait_for_index`] server indexes.
    fn completion_blocked(&self) -> bool {
        self.wait_for_index && self.indexing.load(Ordering::SeqCst)
    }

    fn completion_triggers(&self) -> Vec<String> {
        self.capabilities()
            .and_then(|c| c.completion_provider)
            .and_then(|c| c.trigger_characters)
            .unwrap_or_default()
    }

    fn initialize_params(root: &Path) -> lsp::InitializeParams {
        let root_uri = path_to_uri(root);
        let name = root
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_default();
        let markup = vec![lsp::MarkupKind::Markdown, lsp::MarkupKind::PlainText];
        #[allow(deprecated)]
        lsp::InitializeParams {
            process_id: Some(std::process::id()),
            root_uri: Some(root_uri.clone()),
            workspace_folders: Some(vec![lsp::WorkspaceFolder {
                uri: root_uri,
                name,
            }]),
            client_info: Some(lsp::ClientInfo {
                name: crate::APP_NAME.into(),
                version: Some(env!("CARGO_PKG_VERSION").into()),
            }),
            capabilities: lsp::ClientCapabilities {
                general: Some(lsp::GeneralClientCapabilities {
                    position_encodings: Some(vec![
                        lsp::PositionEncodingKind::UTF32,
                        lsp::PositionEncodingKind::UTF16,
                    ]),
                    ..Default::default()
                }),
                workspace: Some(lsp::WorkspaceClientCapabilities {
                    configuration: Some(true),
                    workspace_folders: Some(true),
                    apply_edit: Some(true),
                    workspace_edit: Some(lsp::WorkspaceEditClientCapabilities {
                        document_changes: Some(true),
                        resource_operations: Some(vec![
                            lsp::ResourceOperationKind::Create,
                            lsp::ResourceOperationKind::Rename,
                            lsp::ResourceOperationKind::Delete,
                        ]),
                        ..Default::default()
                    }),
                    execute_command: Some(lsp::DynamicRegistrationClientCapabilities::default()),
                    symbol: Some(lsp::WorkspaceSymbolClientCapabilities::default()),
                    did_change_watched_files: Some(lsp::DidChangeWatchedFilesClientCapabilities {
                        dynamic_registration: Some(true),
                        relative_pattern_support: Some(true),
                    }),
                    file_operations: Some(lsp::WorkspaceFileOperationsClientCapabilities {
                        will_rename: Some(true),
                        did_rename: Some(true),
                        ..Default::default()
                    }),
                    did_change_configuration: Some(
                        lsp::DynamicRegistrationClientCapabilities::default(),
                    ),
                    ..Default::default()
                }),
                text_document: Some(lsp::TextDocumentClientCapabilities {
                    synchronization: Some(lsp::TextDocumentSyncClientCapabilities {
                        did_save: Some(true),
                        ..Default::default()
                    }),
                    completion: Some(lsp::CompletionClientCapabilities {
                        completion_item: Some(lsp::CompletionItemCapability {
                            snippet_support: Some(false),
                            documentation_format: Some(markup.clone()),
                            insert_replace_support: Some(false),
                            label_details_support: Some(true),
                            // The import a completion needs may come only
                            // when the item chosen is asked about again.
                            resolve_support: Some(lsp::CompletionItemCapabilityResolveSupport {
                                properties: vec!["additionalTextEdits".into()],
                            }),
                            ..Default::default()
                        }),
                        context_support: Some(true),
                        ..Default::default()
                    }),
                    hover: Some(lsp::HoverClientCapabilities {
                        content_format: Some(markup),
                        ..Default::default()
                    }),
                    definition: Some(lsp::GotoCapability {
                        link_support: Some(true),
                        ..Default::default()
                    }),
                    implementation: Some(lsp::GotoCapability {
                        link_support: Some(true),
                        ..Default::default()
                    }),
                    type_definition: Some(lsp::GotoCapability {
                        link_support: Some(true),
                        ..Default::default()
                    }),
                    references: Some(lsp::DynamicRegistrationClientCapabilities::default()),
                    rename: Some(lsp::RenameClientCapabilities {
                        prepare_support: Some(true),
                        ..Default::default()
                    }),
                    publish_diagnostics: Some(lsp::PublishDiagnosticsClientCapabilities::default()),
                    formatting: Some(lsp::DocumentFormattingClientCapabilities::default()),
                    range_formatting: Some(
                        lsp::DocumentRangeFormattingClientCapabilities::default(),
                    ),
                    code_action: Some(lsp::CodeActionClientCapabilities {
                        code_action_literal_support: Some(lsp::CodeActionLiteralSupport {
                            code_action_kind: lsp::CodeActionKindLiteralSupport {
                                value_set: [
                                    "",
                                    "quickfix",
                                    "refactor",
                                    "refactor.extract",
                                    "refactor.inline",
                                    "refactor.rewrite",
                                    "source",
                                    "source.organizeImports",
                                    "source.fixAll",
                                ]
                                .into_iter()
                                .map(String::from)
                                .collect(),
                            },
                        }),
                        resolve_support: Some(lsp::CodeActionCapabilityResolveSupport {
                            properties: vec!["edit".into()],
                        }),
                        data_support: Some(true),
                        ..Default::default()
                    }),
                    ..Default::default()
                }),
                window: Some(lsp::WindowClientCapabilities {
                    work_done_progress: Some(true),
                    ..Default::default()
                }),
                ..Default::default()
            },
            ..Default::default()
        }
    }
}

/// The length a `Content-Length` header line gives; None for another
/// header. Header names are case-insensitive, as in HTTP: some servers and
/// debug adapters write `content-length`.
pub(crate) fn content_length(line: &str) -> Option<Option<usize>> {
    let (name, value) = line.split_once(':')?;
    name.trim()
        .eq_ignore_ascii_case("content-length")
        .then(|| value.trim().parse::<usize>().ok())
}

/// The next message: None at the end of the stream (or when its framing is
/// lost), Some(None) for a message whose body is not JSON.
fn read_message(reader: &mut impl BufRead) -> Option<Option<Value>> {
    let mut length = None;
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line).ok()? == 0 {
            return None;
        }
        let line = line.trim_end();
        if line.is_empty() {
            break;
        }
        if let Some(value) = content_length(line) {
            length = value;
        }
    }
    let mut body = vec![0; length?];
    reader.read_exact(&mut body).ok()?;
    Some(serde_json::from_slice(&body).ok())
}

fn dispatch(message: Value, pending: &Pending, incoming: &smol::channel::Sender<Incoming>) {
    let method = message
        .get("method")
        .and_then(Value::as_str)
        .map(str::to_string);
    let id = message.get("id").cloned();
    match (method, id) {
        (Some(method), Some(id)) => {
            let params = message.get("params").cloned().unwrap_or(Value::Null);
            let _ = incoming.try_send(Incoming::Request { id, method, params });
        }
        (Some(method), None) => {
            let params = message.get("params").cloned().unwrap_or(Value::Null);
            let _ = incoming.try_send(Incoming::Notification { method, params });
        }
        (None, Some(id)) => {
            let Some(id) = id.as_i64() else {
                return;
            };
            if let Some(tx) = pending.lock().unwrap().remove(&id) {
                let result = match message.get("error") {
                    Some(error) => Err(anyhow::Error::new(ServerError::of(error))),
                    None => Ok(message.get("result").cloned().unwrap_or(Value::Null)),
                };
                let _ = tx.try_send(result);
            }
        }
        (None, None) => {}
    }
}

// ----------------------------------------------------------------- store

enum ServerState {
    Starting(Arc<Server>),
    Running(Arc<Server>),
    Failed(String),
}

struct OpenDoc {
    server: String,
    state: WeakEntity<EditorState>,
    /// The text the server has, shared with the file's providers.
    sent: Arc<Mutex<SentText>>,
    /// Grey for what the server finds unused, a line through the deprecated.
    tagged: TextDecorationCollection,
    /// See [`DocProvider::calls`].
    calls: Arc<Mutex<Vec<String>>>,
    /// See [`DocProvider::offered`].
    offered: Arc<Mutex<Vec<Offered>>>,
    /// Asking the server for the import of the completion chosen last.
    resolve: Task<()>,
}

/// A completion that was offered without its import: what choosing it
/// inserts and where, to know it was chosen, and the item as the server
/// sent it, to ask for the rest.
struct Offered {
    start: usize,
    inserted: String,
    item: lsp::CompletionItem,
}

/// The one of `offered` that inserts `inserted` at `start`: `None` when
/// none does or when two do, since then there is no telling which.
fn picked(offered: &[Offered], start: usize, inserted: &str) -> Option<usize> {
    let mut matches = offered
        .iter()
        .enumerate()
        .filter(|(_, offered)| offered.start == start && offered.inserted == inserted);
    let (ix, _) = matches.next()?;
    matches.next().is_none().then_some(ix)
}

/// Where the caret at `cursor` is after edits were applied, each given as
/// the bytes it replaced and how many it put there: the ones that end at
/// or before the caret move it.
fn shifted(cursor: usize, edits: &[(std::ops::Range<usize>, usize)]) -> usize {
    edits
        .iter()
        .filter(|(range, _)| range.end <= cursor)
        .fold(cursor, |at, (range, new_len)| {
            (at + new_len).saturating_sub(range.len())
        })
}

/// A file's text as the server has it. The editor asks for completions while
/// handling the keystroke, before the store hears of the edit, so a provider
/// sends what the server lacks first, and the store then finds it sent.
struct SentText {
    version: i32,
    text: Rope,
    /// Sent by a provider: the next edits may not start from `text`.
    ahead: bool,
}

impl SentText {
    /// Brings the server's copy of `uri` to `current`: `edits` if they lead
    /// from the text it has (as an edit event's do), else the changed span.
    fn send(&mut self, server: &Server, uri: &Uri, current: &Rope, edits: &[(InputEdit, Rope)]) {
        if self.text.len() == current.len() && self.text == *current {
            return;
        }
        let utf16 = server.utf16.load(Ordering::SeqCst);
        let content_changes = if server.is_ready() && server.incremental_sync() {
            let edits = if self.ahead { &[][..] } else { edits };
            ranged_changes(&self.text, edits, current, utf16)
                .unwrap_or_else(|| vec![changed_span(&self.text, current, utf16)])
        } else {
            vec![lsp::TextDocumentContentChangeEvent {
                range: None,
                range_length: None,
                text: current.to_string(),
            }]
        };
        self.version += 1;
        self.text = current.clone();
        server.notify::<lsp::notification::DidChangeTextDocument>(
            lsp::DidChangeTextDocumentParams {
                text_document: lsp::VersionedTextDocumentIdentifier {
                    uri: uri.clone(),
                    version: self.version,
                },
                content_changes,
            },
        );
    }
}

fn is_tagged(diagnostic: &lsp::Diagnostic, tag: lsp::DiagnosticTag) -> bool {
    diagnostic
        .tags
        .as_ref()
        .is_some_and(|tags| tags.contains(&tag))
}

/// Grey for what diagnostics mark unnecessary (unused imports, variables),
/// a line through what they mark deprecated, as editors show them.
fn tag_decorations(
    rope: &Rope,
    diagnostics: &[lsp::Diagnostic],
    utf16: bool,
    grey: Hsla,
) -> Vec<TextDecoration> {
    diagnostics
        .iter()
        .filter_map(|d| {
            let style = if is_tagged(d, lsp::DiagnosticTag::UNNECESSARY) {
                HighlightStyle {
                    color: Some(grey),
                    ..Default::default()
                }
            } else if is_tagged(d, lsp::DiagnosticTag::DEPRECATED) {
                HighlightStyle {
                    strikethrough: Some(StrikethroughStyle {
                        thickness: px(1.),
                        color: None,
                    }),
                    ..Default::default()
                }
            } else {
                return None;
            };
            let range = from_server_range(rope, d.range, utf16);
            let (start, end) = (
                rope.position_to_offset(&range.start),
                rope.position_to_offset(&range.end),
            );
            (start < end).then(|| TextDecoration::new(start..end, style))
        })
        .collect()
}

/// The one change from `old` to `new`: the span between what they share at
/// the start and at the end.
fn changed_span(old: &Rope, new: &Rope, utf16: bool) -> lsp::TextDocumentContentChangeEvent {
    let mut prefix = 0;
    for (a, b) in old.chars().zip(new.chars()) {
        if a != b {
            break;
        }
        prefix += a.len_utf8();
    }
    let room = old.len().min(new.len()) - prefix;
    let mut suffix = 0;
    for (a, b) in old
        .chars_at(old.len())
        .reversed()
        .zip(new.chars_at(new.len()).reversed())
    {
        if a != b || suffix + a.len_utf8() > room {
            break;
        }
        suffix += a.len_utf8();
    }
    lsp::TextDocumentContentChangeEvent {
        range: Some(lsp::Range {
            start: server_position(old, prefix, utf16),
            end: server_position(old, old.len() - suffix, utf16),
        }),
        range_length: None,
        text: new.slice(prefix..new.len() - suffix).to_string(),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Health {
    Running,
    Starting,
    /// Installed, not started yet.
    Idle,
    Failed,
    Missing,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ServerStatus {
    pub language: String,
    pub health: Health,
    pub detail: String,
    /// When no server is installed: the server and the command that
    /// installs it here.
    pub install: Option<(String, String)>,
    /// When no server is installed: the command to copy, the one that runs
    /// here or else the first one listed (its package manager isn't here yet).
    pub copy: Option<String>,
}

/// What the Notifications window hears about.
pub enum LspEvent {
    /// A file opened whose language has no server installed.
    Missing {
        language: String,
        /// The server to install and the command that installs it.
        /// The server and the command that installs it here.
        install: Option<(String, String)>,
        hint: String,
    },
    /// A server could not start, or stopped.
    Failed { command: String, reason: String },
}

impl EventEmitter<LspEvent> for LspStore {}

/// What the servers report of the project's files changed: see
/// [`LspStore::problems`].
pub struct DiagnosticsChanged;

impl EventEmitter<DiagnosticsChanged> for LspStore {}

/// An error or a warning a language server reported. Line and column are
/// 0-based, as the server counts them.
#[derive(Clone, Debug, PartialEq)]
pub struct Problem {
    pub path: PathBuf,
    pub line: u32,
    pub column: u32,
    pub error: bool,
    /// The message's first line, and who says so.
    pub message: String,
}

/// How long a rename waits for a server to say what changes with it.
const RENAME_WAIT: std::time::Duration = std::time::Duration::from_secs(5);

/// What a server wants to hear of files created, renamed and deleted.
fn file_operations(server: &Server) -> Option<lsp::WorkspaceFileOperationsServerCapabilities> {
    server.capabilities()?.workspace?.file_operations
}

/// Whether a file or folder at `path` is one the server's `filters` name.
fn file_operation_matches(filters: &[lsp::FileOperationFilter], path: &Path, is_dir: bool) -> bool {
    filters.iter().any(|filter| {
        if filter
            .scheme
            .as_deref()
            .is_some_and(|scheme| scheme != "file")
        {
            return false;
        }
        match filter.pattern.matches {
            Some(lsp::FileOperationPatternKind::File) if is_dir => return false,
            Some(lsp::FileOperationPatternKind::Folder) if !is_dir => return false,
            _ => {}
        }
        let ignore_case = filter
            .pattern
            .options
            .as_ref()
            .and_then(|options| options.ignore_case)
            .unwrap_or(false);
        globset::GlobBuilder::new(&filter.pattern.glob)
            .literal_separator(true)
            .case_insensitive(ignore_case)
            .build()
            .is_ok_and(|glob| glob.compile_matcher().is_match(path))
    })
}

/// How long after an edit a server is asked for the file's problems, and
/// how much later for those of the other open files.
const PULL_AFTER: std::time::Duration = std::time::Duration::from_millis(400);
const PULL_OTHERS_AFTER: std::time::Duration = std::time::Duration::from_millis(1100);

/// `textDocument/diagnostic`, with its parameters as they go out: see
/// [`diagnostic_params`].
enum DocumentDiagnostics {}

impl lsp::request::Request for DocumentDiagnostics {
    type Params = Value;
    type Result = lsp::DocumentDiagnosticReportResult;
    const METHOD: &'static str = "textDocument/diagnostic";
}

/// What asks a server for a file's problems. Written out by hand: the
/// protocol's own type sends `null` for what is not set, and TypeScript's
/// server refuses the request for it.
fn diagnostic_params(uri: &Uri, identifier: Option<&str>) -> Value {
    let mut params = json!({ "textDocument": { "uri": uri.as_str() } });
    if let Some(identifier) = identifier {
        params["identifier"] = json!(identifier);
    }
    params
}

/// What a server said of a file on its own and what it answered when
/// asked, as one list without what is in both.
fn merged(
    pushed: Option<&Vec<lsp::Diagnostic>>,
    pulled: Option<&Vec<lsp::Diagnostic>>,
) -> Vec<lsp::Diagnostic> {
    let mut all = pushed.cloned().unwrap_or_default();
    for diagnostic in pulled.into_iter().flatten() {
        if !all.contains(diagnostic) {
            all.push(diagnostic.clone());
        }
    }
    all
}

/// The errors and warnings among `reported` that are in `root`, by file
/// and line. Hints and notes are left out, as in the status bar's count.
fn problems_of(reported: &HashMap<PathBuf, Vec<lsp::Diagnostic>>, root: &Path) -> Vec<Problem> {
    let mut problems: Vec<Problem> = reported
        .iter()
        .filter(|(path, _)| path.starts_with(root))
        .flat_map(|(path, diagnostics)| {
            diagnostics.iter().filter_map(move |diagnostic| {
                let error = match diagnostic.severity {
                    None | Some(lsp::DiagnosticSeverity::ERROR) => true,
                    Some(lsp::DiagnosticSeverity::WARNING) => false,
                    Some(_) => return None,
                };
                let mut message = diagnostic
                    .message
                    .lines()
                    .next()
                    .unwrap_or_default()
                    .to_string();
                if let Some(source) = diagnostic.source.as_ref().filter(|s| !s.is_empty()) {
                    message.push_str(&format!(" · {source}"));
                }
                Some(Problem {
                    path: path.clone(),
                    line: diagnostic.range.start.line,
                    column: diagnostic.range.start.character,
                    error,
                    message,
                })
            })
        })
        .collect();
    problems.sort_by(|a, b| (&a.path, a.line, a.column).cmp(&(&b.path, b.line, b.column)));
    problems
}

pub struct LspStore {
    root: PathBuf,
    /// By server command.
    servers: HashMap<String, ServerState>,
    /// Server command chosen for each language id, or why there is none.
    by_language: HashMap<String, Result<String, String>>,
    /// The servers that would not start, with why: a language's next server
    /// is tried instead, until the servers restart.
    refused: HashMap<String, String>,
    /// Stopped because the window was left in the background: no server
    /// starts until [`Self::wake`].
    asleep: bool,
    /// The project is not trusted: no server starts, as servers can run the
    /// project's code (build scripts, its own TypeScript or Python).
    restricted: bool,
    docs: HashMap<PathBuf, OpenDoc>,
    /// The Parameter Info being asked for.
    signature_task: Task<()>,
    /// The servers' diagnostics as sent, for code action requests.
    raw_diagnostics: HashMap<PathBuf, Vec<lsp::Diagnostic>>,
    /// What makes up `raw_diagnostics`: what the servers said of a file on
    /// their own, and what they answered when asked. Most servers say,
    /// TypeScript 7's only answers.
    pushed: HashMap<PathBuf, Vec<lsp::Diagnostic>>,
    pulled: HashMap<PathBuf, Vec<lsp::Diagnostic>>,
    /// Servers that say they can be asked for a file's problems and cannot
    /// (the JSON, CSS and HTML ones, for an editor that did not offer to).
    no_pull: HashSet<String>,
    /// The next asking of each server, a moment after the last edit.
    pulls: HashMap<String, Task<()>>,
    progress: HashMap<String, String>,
    editor: Option<WeakEntity<EditorPane>>,
    /// For edits the server sends on its own (workspace/applyEdit).
    window: Option<AnyWindowHandle>,
    _tasks: Vec<Task<()>>,
}

/// Closing the project (or its window) ends its language servers.
impl Drop for LspStore {
    fn drop(&mut self) {
        self.stop_servers();
    }
}

impl LspStore {
    pub fn new(root: PathBuf, _: &mut Context<Self>) -> Self {
        Self {
            restricted: !crate::trust::is_trusted(&root),
            root,
            servers: HashMap::new(),
            by_language: HashMap::new(),
            refused: HashMap::new(),
            asleep: false,
            docs: HashMap::new(),
            signature_task: Task::ready(()),
            raw_diagnostics: HashMap::new(),
            pushed: HashMap::new(),
            pulled: HashMap::new(),
            no_pull: HashSet::new(),
            pulls: HashMap::new(),
            progress: HashMap::new(),
            editor: None,
            window: None,
            _tasks: Vec::new(),
        }
    }

    /// Each server's process and command, for the memory indicator.
    pub fn server_processes(&self) -> Vec<(u32, String)> {
        self.servers
            .iter()
            .filter_map(|(command, state)| match state {
                ServerState::Starting(server) | ServerState::Running(server) => {
                    Some((server.pid()?, command.clone()))
                }
                ServerState::Failed(_) => None,
            })
            .collect()
    }

    /// Short text for the status bar.
    pub fn server_label(&self, language: &str) -> Option<String> {
        if self.restricted {
            return Some("No language servers in restricted mode".into());
        }
        if self.asleep {
            return Some("Language servers stopped (window idle)".into());
        }
        match self.by_language.get(language)? {
            Ok(command) => Some(match self.servers.get(command)? {
                ServerState::Starting(_) => format!("{command} (starting)"),
                ServerState::Running(_) => match self.progress.get(command) {
                    Some(p) => format!("{command}: {p}"),
                    None => command.clone(),
                },
                ServerState::Failed(_) => format!("{command} (failed)"),
            }),
            Err(_) => Some("No language server".into()),
        }
    }

    /// One entry per language that has language servers configured.
    pub fn statuses(&self, cx: &App) -> Vec<ServerStatus> {
        let mut out = Vec::new();
        for language in Languages::global(cx).all() {
            if language.servers.is_empty() {
                continue;
            }
            let (health, detail) = match self.by_language.get(&language.id) {
                Some(Ok(command)) => match self.servers.get(command) {
                    Some(ServerState::Running(_)) => {
                        (Health::Running, format!("{command} is running"))
                    }
                    Some(ServerState::Starting(_)) => {
                        (Health::Starting, format!("{command} is starting"))
                    }
                    Some(ServerState::Failed(err)) => (Health::Failed, format!("{command}: {err}")),
                    None => continue,
                },
                Some(Err(reason)) => (Health::Failed, reason.clone()),
                None => match language
                    .servers
                    .iter()
                    .find(|s| which(&s.command).is_some())
                {
                    Some(s) => (
                        Health::Idle,
                        format!("{} starts when a file opens", s.command),
                    ),
                    None => (Health::Missing, install_hint(&language.servers)),
                },
            };
            let installed = language.servers.iter().any(|s| which(&s.command).is_some());
            let install = (!installed)
                .then(|| {
                    language
                        .servers
                        .iter()
                        .find_map(|s| s.installer().map(|i| (s.command.clone(), i.command)))
                })
                .flatten();
            let copy = match &install {
                Some((_, command)) => Some(command.clone()),
                None if !installed => language
                    .servers
                    .iter()
                    .find_map(|s| s.install.first().cloned()),
                None => None,
            };
            out.push(ServerStatus {
                language: language.display_name().to_string(),
                health,
                detail,
                install,
                copy,
            });
        }
        out
    }

    /// Settings for the servers, by section: intelephense's PHP version and
    /// file types (Drupal's .module, .install …), the YAML and JSON servers'
    /// schemas.
    fn server_settings(&self, cx: &App) -> Value {
        let settings = Settings::global(cx);
        let (yaml, json_section) =
            crate::schemas::server_settings(&self.root, &settings.schemas, settings.schema_store);
        let mut php_files: Vec<String> = vec!["*.php".into(), "*.phtml".into()];
        if let Some(php) = Languages::global(cx).get("php") {
            php_files.extend(php.extensions.iter().map(|e| format!("*.{e}")));
        }
        php_files.extend(
            settings
                .file_associations
                .iter()
                .filter(|(_, l)| l.as_str() == "php")
                .map(|(p, _)| p.clone()),
        );
        php_files.dedup();
        let mut php = json!({ "files": { "associations": php_files, "maxSize": 5_000_000 } });
        if let Some(runtime) = crate::runtimes::declared(&self.root, "php") {
            let mut version = runtime.version.clone();
            while version.matches('.').count() < 2 {
                version.push_str(".0");
            }
            php["environment"] = json!({ "phpVersion": version });
        }
        let bash = Languages::global(cx).get("bash");
        let shell_files = shell_glob(
            bash.iter()
                .flat_map(|bash| bash.extensions.iter().map(String::as_str))
                .chain(
                    settings
                        .file_associations
                        .iter()
                        .filter(|(_, l)| l.as_str() == "bash")
                        .filter_map(|(pattern, _)| pattern.strip_prefix("*.")),
                ),
        );
        json!({
            "intelephense": php,
            "bashIde": { "globPattern": shell_files },
            "yaml": yaml,
            "json": json_section,
            "http": { "proxyStrictSSL": true },
            // Some Sass reads this section as an object: null stops its
            // first scan of the project. Empty means its defaults.
            "somesass": {},
            // It keeps watching the files itself, also those outside the
            // project (path dependencies), which Devixar does not watch.
            "rust-analyzer": { "files": { "watcher": "server" } },
        })
    }

    /// Files of the project created, changed or deleted on disk, by the
    /// editor or by anything else: to the servers that asked to hear of
    /// them, which then see what an agent or a `git checkout` did.
    pub fn files_changed(&self, changes: &[(PathBuf, lsp::FileChangeType)]) {
        if changes.is_empty() {
            return;
        }
        for state in self.servers.values() {
            let ServerState::Running(server) = state else {
                continue;
            };
            let events: Vec<lsp::FileEvent> = {
                let watchers = server.watchers.lock().unwrap();
                changes
                    .iter()
                    .filter(|(path, change)| {
                        watchers
                            .values()
                            .flatten()
                            .any(|watcher| watcher.matches(path, &self.root, *change))
                    })
                    .map(|(path, change)| lsp::FileEvent::new(path_to_uri(path), *change))
                    .collect()
            };
            if !events.is_empty() {
                server.notify::<lsp::notification::DidChangeWatchedFiles>(
                    lsp::DidChangeWatchedFilesParams { changes: events },
                );
            }
        }
    }

    /// Ends every server's process. An editor tab's providers hold their
    /// server too, so letting go of it here would not be enough.
    fn stop_servers(&mut self) {
        for (_, state) in self.servers.drain() {
            if let ServerState::Starting(server) | ServerState::Running(server) = state {
                server.stop();
            }
        }
    }

    pub fn restart_all(&mut self, cx: &mut Context<Self>) {
        self.stop_servers();
        self.by_language.clear();
        self.refused.clear();
        self.docs.clear();
        self.progress.clear();
        self._tasks.clear();
        // What the stopped servers reported goes with them.
        self.raw_diagnostics.clear();
        self.pushed.clear();
        self.pulled.clear();
        self.no_pull.clear();
        self.pulls.clear();
        cx.emit(DiagnosticsChanged);
        cx.notify();
    }

    /// The errors and warnings the servers have reported in the project's
    /// files: for the files that are open, and for the rest where a server
    /// checks the whole project (Rust's and Go's do).
    pub fn problems(&self) -> Vec<Problem> {
        problems_of(&self.raw_diagnostics, &self.root)
    }

    /// What the servers reported, per file, as they reported it.
    pub fn reported(&self) -> &HashMap<PathBuf, Vec<lsp::Diagnostic>> {
        &self.raw_diagnostics
    }

    /// Stops the servers of a window left in the background, for the memory
    /// they hold. Files that open meanwhile wait for [`Self::wake`].
    pub fn sleep(&mut self, cx: &mut Context<Self>) {
        if self.asleep {
            return;
        }
        let running = self.server_processes().len();
        self.restart_all(cx);
        self.asleep = true;
        log::info!(
            "{}: stopped {running} language server(s), the window is idle",
            self.root.display()
        );
    }

    pub fn is_asleep(&self) -> bool {
        self.asleep
    }

    /// The project was trusted, or taken off the trusted list: servers
    /// start as files open on them (the workspace does that next), or stop.
    pub fn set_restricted(&mut self, restricted: bool, cx: &mut Context<Self>) {
        if restricted == self.restricted {
            return;
        }
        if restricted {
            self.restart_all(cx);
        }
        self.restricted = restricted;
        cx.notify();
    }

    /// Back in the window: servers start again as its files are opened on
    /// them (the workspace does that next).
    pub fn wake(&mut self, cx: &mut Context<Self>) {
        self.asleep = false;
        cx.notify();
    }

    fn server_for(
        &mut self,
        language: &LanguageDef,
        cx: &mut Context<Self>,
    ) -> Option<Arc<Server>> {
        if self.restricted {
            return None;
        }
        if let Some(choice) = self.by_language.get(&language.id) {
            let command = choice.as_ref().ok()?;
            return match self.servers.get(command)? {
                ServerState::Starting(s) | ServerState::Running(s) => Some(s.clone()),
                ServerState::Failed(_) => None,
            };
        }
        if language.servers.is_empty() {
            return None;
        }
        // The first installed server that starts. One that would not start
        // earlier is passed over: TypeScript 7 has its own server, for one,
        // and typescript-language-server does not work with it.
        let installed: Vec<(ServerDef, PathBuf)> = language
            .servers
            .iter()
            .filter_map(|def| which(&def.command).map(|path| (def.clone(), path)))
            .collect();
        for (def, program) in &installed {
            if self.refused.contains_key(&def.command) {
                continue;
            }
            if let Some(ServerState::Starting(s) | ServerState::Running(s)) =
                self.servers.get(&def.command)
            {
                let server = s.clone();
                self.by_language
                    .insert(language.id.clone(), Ok(def.command.clone()));
                return Some(server);
            }
            match Server::spawn(def, program, &self.root) {
                Ok((server, incoming)) => {
                    self.by_language
                        .insert(language.id.clone(), Ok(def.command.clone()));
                    self.servers
                        .insert(def.command.clone(), ServerState::Starting(server.clone()));
                    self.start(server.clone(), def.command.clone(), incoming, cx);
                    cx.notify();
                    return Some(server);
                }
                Err(err) => {
                    let reason = format!("{err:#}");
                    log::info!("{} would not start: {reason}", def.command);
                    self.servers
                        .insert(def.command.clone(), ServerState::Failed(reason.clone()));
                    self.refused.insert(def.command.clone(), reason);
                }
            }
        }
        // None did: say which is missing, or why the installed ones failed.
        let tried: Vec<(&ServerDef, &str)> = installed
            .iter()
            .filter_map(|(def, _)| Some((def, self.refused.get(&def.command)?.as_str())))
            .collect();
        match no_server(&tried) {
            NoServer::Missing => {
                self.by_language.insert(
                    language.id.clone(),
                    Err(format!(
                        "not installed. {}",
                        install_hint(&language.servers)
                    )),
                );
                let install = language
                    .servers
                    .iter()
                    .find_map(|s| s.installer().map(|i| (s.command.clone(), i.command)));
                cx.emit(LspEvent::Missing {
                    language: language.display_name().to_string(),
                    install,
                    hint: install_hint(&language.servers),
                });
            }
            NoServer::Failed { command, reason } => {
                self.by_language
                    .insert(language.id.clone(), Ok(command.clone()));
                cx.emit(LspEvent::Failed { command, reason });
            }
        }
        cx.notify();
        None
    }

    /// A server that would not start, or ended before it had: the files it
    /// was to serve go to their language's next server, if there is one.
    fn refused_to_start(&mut self, command: &str, reason: String, cx: &mut Context<Self>) {
        if self.refused.contains_key(command) {
            return;
        }
        log::info!("{command} would not start: {reason}");
        self.servers
            .insert(command.to_string(), ServerState::Failed(reason.clone()));
        self.refused.insert(command.to_string(), reason);
        self.progress.remove(command);
        let languages: Vec<String> = self
            .by_language
            .iter()
            .filter(|(_, choice)| choice.as_deref() == Ok(command))
            .map(|(language, _)| language.clone())
            .collect();
        let waiting: Vec<PathBuf> = self
            .docs
            .iter()
            .filter(|(_, doc)| doc.server == command)
            .map(|(path, _)| path.clone())
            .collect();
        for path in &waiting {
            self.docs.remove(path);
        }
        // The next server starts now (or the failure is reported), and the
        // files open on it once this update is over: that needs the window.
        for id in languages {
            self.by_language.remove(&id);
            if let Some(language) = Languages::global(cx).get(&id) {
                self.server_for(&language, cx);
            }
        }
        cx.notify();
        let (Some(editor), Some(window)) =
            (self.editor.as_ref().and_then(|e| e.upgrade()), self.window)
        else {
            return;
        };
        if waiting.is_empty() {
            return;
        }
        let task = cx.spawn(async move |this, cx| {
            _ = window.update(cx, |_, window, cx| {
                let tabs: Vec<u64> = editor
                    .read(cx)
                    .tabs()
                    .iter()
                    .filter(|tab| waiting.contains(&tab.path))
                    .map(|tab| tab.id)
                    .collect();
                _ = this.update(cx, |this, cx| {
                    for id in tabs {
                        this.did_open(&editor, id, window, cx);
                    }
                });
            });
        });
        self._tasks.push(task);
    }

    fn start(
        &mut self,
        server: Arc<Server>,
        command: String,
        incoming: smol::channel::Receiver<Incoming>,
        cx: &mut Context<Self>,
    ) {
        let init = server.initialize(&self.root);
        let init_server = server.clone();
        let init_command = command.clone();
        let init_task = cx.spawn(async move |this, cx| {
            let result = init.await;
            _ = this.update(cx, |this, cx| {
                match result {
                    Ok(result) => {
                        let utf16 = result.capabilities.position_encoding.as_ref()
                            != Some(&lsp::PositionEncodingKind::UTF32);
                        init_server.utf16.store(utf16, Ordering::SeqCst);
                        *init_server.capabilities.lock().unwrap() = Some(result.capabilities);
                        let _ = init_server.send_raw(
                            &json!({"jsonrpc": "2.0", "method": "initialized", "params": {}}),
                        );
                        // Servers that read settings pushed rather than asked
                        // for (the JSON server) get them now.
                        let settings = this.server_settings(cx);
                        let _ = init_server.send_raw(&json!({
                            "jsonrpc": "2.0",
                            "method": "workspace/didChangeConfiguration",
                            "params": { "settings": settings },
                        }));
                        init_server.ready.store(true, Ordering::SeqCst);
                        for message in init_server.queued.lock().unwrap().drain(..) {
                            let _ = init_server.send_raw(&message);
                        }
                        this.servers.insert(
                            init_command.clone(),
                            ServerState::Running(init_server.clone()),
                        );
                        // The files opened while it started.
                        this.pull_soon(&init_command, None, cx);
                    }
                    Err(err) => {
                        let said = init_server.stderr_tail.lock().unwrap().join("\n");
                        let reason = if said.is_empty() {
                            format!("could not start: {err:#}")
                        } else {
                            format!("could not start: {err:#}: {said}")
                        };
                        this.refused_to_start(&init_command, reason, cx);
                    }
                }
                cx.notify();
            });
        });
        let weak_server = Arc::downgrade(&server);
        let incoming_task = cx.spawn(async move |this, cx| {
            while let Ok(message) = incoming.recv().await {
                let exited = matches!(message, Incoming::Exited);
                let server = weak_server.upgrade();
                let stop = this
                    .update(cx, |this, cx| {
                        this.handle_incoming(&command, server.as_deref(), message, cx);
                    })
                    .is_err();
                if stop || exited {
                    break;
                }
            }
        });
        self._tasks.push(init_task);
        self._tasks.push(incoming_task);
    }

    fn handle_incoming(
        &mut self,
        command: &str,
        server: Option<&Server>,
        message: Incoming,
        cx: &mut Context<Self>,
    ) {
        match message {
            Incoming::Exited => {
                let ready = match self.servers.get(command) {
                    // A server ended for refusing to start has said why already.
                    Some(ServerState::Failed(_)) => return,
                    Some(ServerState::Starting(_)) => false,
                    _ => true,
                };
                let tail = server
                    .map(|s| s.stderr_tail.lock().unwrap().join("\n"))
                    .unwrap_or_default();
                let reason = if tail.is_empty() {
                    "exited".to_string()
                } else {
                    format!("exited: {tail}")
                };
                // Gone before it was ready: it would not start.
                if !ready {
                    self.refused_to_start(command, format!("could not start: {reason}"), cx);
                    return;
                }
                self.servers
                    .insert(command.to_string(), ServerState::Failed(reason.clone()));
                cx.emit(LspEvent::Failed {
                    command: command.to_string(),
                    reason,
                });
                cx.notify();
            }
            Incoming::Request { id, method, params } => {
                let Some(server) = server else {
                    return;
                };
                let result = match method.as_str() {
                    "workspace/configuration" => {
                        let settings = self.server_settings(cx);
                        let items = params
                            .get("items")
                            .and_then(Value::as_array)
                            .cloned()
                            .unwrap_or_default();
                        Value::Array(
                            items
                                .iter()
                                .map(|item| {
                                    section(&settings, item.get("section").and_then(Value::as_str))
                                })
                                .collect(),
                        )
                    }
                    "workspace/applyEdit" => {
                        let utf16 = server.utf16.load(Ordering::SeqCst);
                        match serde_json::from_value::<lsp::ApplyWorkspaceEditParams>(params) {
                            Ok(params) => match self.apply_edit(&params.edit, utf16, cx) {
                                Ok(_) => json!({ "applied": true }),
                                Err(err) => json!({ "applied": false, "failureReason": err }),
                            },
                            Err(_) => {
                                json!({ "applied": false, "failureReason": "invalid params" })
                            }
                        }
                    }
                    // Work in progress is about to start: for intelephense, indexing.
                    "window/workDoneProgress/create" => {
                        server.indexing.store(true, Ordering::SeqCst);
                        Value::Null
                    }
                    "client/registerCapability" => {
                        if let Ok(params) =
                            serde_json::from_value::<lsp::RegistrationParams>(params)
                        {
                            let mut watchers = server.watchers.lock().unwrap();
                            for registration in params.registrations {
                                if registration.method
                                    == lsp::notification::DidChangeWatchedFiles::METHOD
                                {
                                    watchers.insert(
                                        registration.id,
                                        Watcher::compile(registration.register_options.as_ref()),
                                    );
                                }
                            }
                        }
                        Value::Null
                    }
                    "client/unregisterCapability" => {
                        if let Ok(params) =
                            serde_json::from_value::<lsp::UnregistrationParams>(params)
                        {
                            let mut watchers = server.watchers.lock().unwrap();
                            for gone in params.unregisterations {
                                watchers.remove(&gone.id);
                            }
                        }
                        Value::Null
                    }
                    // What it found may have changed for every file.
                    "workspace/diagnostic/refresh" => {
                        self.pull_soon(command, None, cx);
                        Value::Null
                    }
                    "workspace/workspaceFolders" => json!([{
                        "uri": path_to_uri(&self.root).as_str(),
                        "name": self.root.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default(),
                    }]),
                    _ => Value::Null,
                };
                server.respond(id, result);
            }
            Incoming::Notification { method, params } => match method.as_str() {
                lsp::notification::PublishDiagnostics::METHOD => {
                    if let Ok(params) =
                        serde_json::from_value::<lsp::PublishDiagnosticsParams>(params)
                    {
                        let utf16 = server.is_none_or(|s| s.utf16.load(Ordering::SeqCst));
                        self.publish_diagnostics(params, utf16, cx);
                    }
                }
                "$/progress" => {
                    let value = params.get("value");
                    let kind = value.and_then(|v| v.get("kind")).and_then(Value::as_str);
                    if let Some(server) = server
                        && kind.is_some()
                    {
                        server.indexing.store(kind != Some("end"), Ordering::SeqCst);
                    }
                    match kind {
                        Some("end") => {
                            self.progress.remove(command);
                        }
                        Some(_) => {
                            let title = value.and_then(|v| v.get("title")).and_then(Value::as_str);
                            let message =
                                value.and_then(|v| v.get("message")).and_then(Value::as_str);
                            let pct = value
                                .and_then(|v| v.get("percentage"))
                                .and_then(Value::as_u64);
                            let mut text = title.or(message).unwrap_or("working").to_string();
                            if let Some(pct) = pct {
                                text.push_str(&format!(" {pct}%"));
                            }
                            self.progress.insert(command.to_string(), text);
                        }
                        None => {}
                    }
                    cx.notify();
                }
                "window/showMessage" | "window/logMessage" => {
                    if let Some(message) = params.get("message").and_then(Value::as_str) {
                        log::info!("[{command}] {message}");
                    }
                }
                _ => {}
            },
        }
    }

    fn publish_diagnostics(
        &mut self,
        params: lsp::PublishDiagnosticsParams,
        utf16: bool,
        cx: &mut Context<Self>,
    ) {
        let Some(path) = uri_to_path(&params.uri) else {
            return;
        };
        if params.diagnostics.is_empty() {
            self.pushed.remove(&path);
        } else {
            self.pushed.insert(path.clone(), params.diagnostics);
        }
        self.show_diagnostics(&path, utf16, cx);
    }

    /// Shows what the servers say of `path` now, in its tab and in the
    /// project's list of problems.
    fn show_diagnostics(&mut self, path: &Path, utf16: bool, cx: &mut Context<Self>) {
        let all = merged(self.pushed.get(path), self.pulled.get(path));
        let changed = if all.is_empty() {
            self.raw_diagnostics.remove(path).is_some()
        } else {
            self.raw_diagnostics
                .insert(path.to_path_buf(), all.clone())
                .as_ref()
                != Some(&all)
        };
        if changed {
            cx.emit(DiagnosticsChanged);
        }
        let Some(state) = self.docs.get(path).and_then(|d| d.state.upgrade()) else {
            return;
        };
        let grey = gpui_kit::component::Theme::global(cx).muted_foreground;
        let tagged = state.update(cx, |state, cx| {
            let rope = state.text().clone();
            let tagged = tag_decorations(&rope, &all, utf16, grey);
            let diagnostics: Vec<_> = all
                .into_iter()
                // An unused import is shown grey, not underlined too.
                .filter(|d| {
                    !(d.severity == Some(lsp::DiagnosticSeverity::HINT)
                        && is_tagged(d, lsp::DiagnosticTag::UNNECESSARY))
                })
                .map(|d| {
                    let range = from_server_range(&rope, d.range, utf16);
                    let mut diagnostic = gpui_kit::component::highlighter::Diagnostic::new(
                        range.start..range.end,
                        d.message,
                    );
                    if let Some(severity) = d.severity {
                        diagnostic = diagnostic.with_severity(severity);
                    }
                    if let Some(source) = d.source {
                        diagnostic = diagnostic.with_source(source);
                    }
                    diagnostic
                })
                .collect();
            if let Some(set) = state.diagnostics_mut() {
                set.clear();
                set.extend(diagnostics);
            }
            cx.notify();
            tagged
        });
        if let Some(doc) = self.docs.get(path) {
            doc.tagged.set(tagged, cx);
        }
    }

    /// Whether `command`'s server is one to ask for a file's problems.
    fn pulls_from(&self, command: &str) -> Option<lsp::DiagnosticOptions> {
        let Some(ServerState::Running(server)) = self.servers.get(command) else {
            return None;
        };
        if !server.is_ready() || self.no_pull.contains(command) {
            return None;
        }
        match server.capabilities()?.diagnostic_provider? {
            lsp::DiagnosticServerCapabilities::Options(options) => Some(options),
            lsp::DiagnosticServerCapabilities::RegistrationOptions(options) => {
                Some(options.diagnostic_options)
            }
        }
    }

    /// Asks `command`'s server for the problems of its open files once
    /// typing has paused: of `path`, the one edited, first, and of the
    /// others, which may use what is in it, after a longer pause. Without a
    /// `path`, of all of them.
    fn pull_soon(&mut self, command: &str, path: Option<PathBuf>, cx: &mut Context<Self>) {
        let Some(options) = self.pulls_from(command) else {
            return;
        };
        let name = command.to_string();
        let task = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(PULL_AFTER).await;
            _ = this.update(cx, |this, cx| {
                this.pull(
                    &name,
                    |open| path.as_deref().is_none_or(|path| path == open),
                    cx,
                )
            });
            if path.is_some() && options.inter_file_dependencies {
                cx.background_executor().timer(PULL_OTHERS_AFTER).await;
                _ = this.update(cx, |this, cx| {
                    this.pull(&name, |open| path.as_deref() != Some(open), cx)
                });
            }
        });
        self.pulls.insert(command.to_string(), task);
    }

    /// Asks `command`'s server for the problems of its open files that
    /// `wanted` chooses.
    fn pull(&mut self, command: &str, wanted: impl Fn(&Path) -> bool, cx: &mut Context<Self>) {
        let Some(options) = self.pulls_from(command) else {
            return;
        };
        let Some(ServerState::Running(server)) = self.servers.get(command) else {
            return;
        };
        for (path, doc) in &self.docs {
            if doc.server != command || !wanted(path) {
                continue;
            }
            let version = doc.sent.lock().unwrap().version;
            let request = server.request::<DocumentDiagnostics>(diagnostic_params(
                &path_to_uri(path),
                options.identifier.as_deref(),
            ));
            let (name, path) = (command.to_string(), path.clone());
            cx.spawn(async move |this, cx| {
                let answer = request.await;
                _ = this.update(cx, |this, cx| {
                    this.pulled(&name, &path, version, answer, cx)
                });
            })
            .detach();
        }
    }

    /// A server's answer to being asked for the problems of `path`, which
    /// had `version` then.
    fn pulled(
        &mut self,
        command: &str,
        path: &Path,
        version: i32,
        answer: Result<lsp::DocumentDiagnosticReportResult>,
        cx: &mut Context<Self>,
    ) {
        let report = match answer {
            Ok(lsp::DocumentDiagnosticReportResult::Report(report)) => report,
            // In parts, which was not asked for.
            Ok(_) => return,
            Err(error) => {
                let unknown = error
                    .downcast_ref::<ServerError>()
                    .is_some_and(|error| error.code == METHOD_NOT_FOUND);
                if unknown {
                    self.no_pull.insert(command.to_string());
                } else {
                    log::debug!("{command}: textDocument/diagnostic: {error:#}");
                }
                return;
            }
        };
        let lsp::DocumentDiagnosticReport::Full(report) = report else {
            return;
        };
        let Some(doc) = self.docs.get(path) else {
            return;
        };
        // Edited since: the asking that follows the edit answers.
        if doc.server != command || doc.sent.lock().unwrap().version != version {
            return;
        }
        let items = report.full_document_diagnostic_report.items;
        if items.is_empty() {
            self.pulled.remove(path);
        } else {
            self.pulled.insert(path.to_path_buf(), items);
        }
        let utf16 = match self.servers.get(command) {
            Some(ServerState::Running(server)) => server.utf16.load(Ordering::SeqCst),
            _ => true,
        };
        self.show_diagnostics(path, utf16, cx);
    }

    // ---------------------------------------------------- documents

    pub fn did_open(
        &mut self,
        editor: &Entity<EditorPane>,
        tab_id: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.editor = Some(editor.downgrade());
        self.window = Some(window.window_handle());
        if self.asleep || self.restricted {
            return;
        }
        let Some(tab) = editor.read(cx).tab(tab_id) else {
            return;
        };
        if tab.read_only {
            return;
        }
        let Some(language) = tab.language.clone() else {
            return;
        };
        let path = tab.path.clone();
        let state = tab.state.clone();
        let synced = state.read(cx).text().clone();
        let text = synced.to_string();
        let version = tab.version;
        let Some(server) = self.server_for(&language, cx) else {
            return;
        };
        server.notify::<lsp::notification::DidOpenTextDocument>(lsp::DidOpenTextDocumentParams {
            text_document: lsp::TextDocumentItem {
                uri: path_to_uri(&path),
                language_id: language.lsp_language_id().to_string(),
                version,
                text,
            },
        });
        let sent = Arc::new(Mutex::new(SentText {
            version,
            text: synced,
            ahead: false,
        }));
        let tagged = state.update(cx, |state, cx| {
            state.create_decorations_collection(Vec::new(), cx)
        });
        let calls = Arc::new(Mutex::new(Vec::new()));
        let offered = Arc::new(Mutex::new(Vec::new()));
        self.docs.insert(
            path.clone(),
            OpenDoc {
                server: server.name.clone(),
                state: state.downgrade(),
                sent: sent.clone(),
                tagged,
                calls: calls.clone(),
                offered: offered.clone(),
                resolve: Task::ready(()),
            },
        );

        let provider = Rc::new(DocProvider {
            server: server.clone(),
            uri: path_to_uri(&path),
            path: path.clone(),
            store: cx.entity().downgrade(),
            sent,
            parens: CALL_PARENS.contains(&language.id.as_str()),
            calls,
            offered,
            comment: language.line_comment.clone(),
        });
        let editor = editor.downgrade();
        let sql = language.id == "sql";
        // Wide enough for a class with its namespace beside it.
        let menu_width = gpui_kit::component::Theme::global(cx).font_size * 46.;
        state.update(cx, |state, _| {
            let lsp = state.lsp_mut();
            lsp.completion_menu.max_width = menu_width;
            // SQL completes the tables and columns of the connection the
            // file runs on (sql_complete), which a server does not know.
            if !sql {
                lsp.completion_provider = Some(provider.clone());
            }
            lsp.hover_provider = Some(provider.clone());
            lsp.definition_provider = Some(provider.clone());
            lsp.code_action_providers = vec![provider];
            lsp.show_document = Some(Rc::new(move |params, window, cx| {
                let Some(target) = uri_to_path(&params.uri) else {
                    return false;
                };
                if target == path {
                    return false;
                }
                let selection = params.selection.map(|s| s.start).unwrap_or_default();
                if editor.upgrade().is_none() {
                    return false;
                }
                // Called while the editor's input is being updated: opening
                // the file reads that input (the place to go back to), so it
                // waits until the update is over.
                let editor = editor.clone();
                window.defer(cx, move |window, cx| {
                    let _ = editor.update(cx, |editor, cx| {
                        editor.open_at(&target, selection.line, selection.character, window, cx);
                    });
                });
                true
            }));
        });
        let _ = window;
        self.pull_soon(&server.name, None, cx);
    }

    pub fn did_change(
        &mut self,
        editor: &Entity<EditorPane>,
        tab_id: u64,
        edits: &Edits,
        cx: &mut Context<Self>,
    ) {
        self.send_change(editor, tab_id, edits, cx);
        let path = editor.read(cx).tab(tab_id).map(|tab| tab.path.clone());
        let command = path
            .as_ref()
            .and_then(|path| self.docs.get(path))
            .map(|doc| doc.server.clone());
        if let Some(command) = command {
            self.pull_soon(&command, path, cx);
        }
    }

    fn send_change(
        &mut self,
        editor: &Entity<EditorPane>,
        tab_id: u64,
        edits: &Edits,
        cx: &mut Context<Self>,
    ) {
        let Some(tab) = editor.read(cx).tab(tab_id) else {
            return;
        };
        let Some(doc) = self.docs.get_mut(&tab.path) else {
            return;
        };
        let Some(ServerState::Running(server) | ServerState::Starting(server)) =
            self.servers.get(&doc.server)
        else {
            return;
        };
        let current = tab.state.read(cx).text().clone();
        let mut sent = doc.sent.lock().unwrap();
        sent.send(server, &path_to_uri(&tab.path), &current, edits);
        sent.ahead = false;
        drop(sent);
        // A function chosen from completion, `load()`: the caret goes between
        // the parentheses when it takes parameters.
        let Some((edit, after)) = edits.last() else {
            return;
        };
        let inserted = after
            .slice(edit.start_byte..edit.new_end_byte.min(after.len()))
            .to_string();
        let state = tab.state.clone();
        let cursor = state.read(cx).cursor();
        let chosen = {
            let mut calls = doc.calls.lock().unwrap();
            let chosen = cursor == edit.new_end_byte
                && calls.iter().any(|call| inserted.ends_with(call.as_str()));
            if chosen || !inserted.chars().all(|c| c.is_alphanumeric() || c == '_') {
                calls.clear();
            }
            chosen
        };
        // A completion chosen that came without its import: the server,
        // which has the text with the name in it by now, is asked for it.
        let asked = {
            let mut offered = doc.offered.lock().unwrap();
            // One typed character where nothing was typed yet is typing,
            // even when an item is just that character.
            let typed = edit.old_end_byte == edit.start_byte && inserted.chars().count() < 2;
            let ix = (cursor == edit.new_end_byte && !typed)
                .then(|| picked(&offered, edit.start_byte, &inserted))
                .flatten();
            let item = ix.map(|ix| offered.swap_remove(ix).item);
            if item.is_some() || !inserted.chars().all(|c| c.is_alphanumeric() || c == '_') {
                offered.clear();
            }
            item
        };
        if let Some(item) = asked {
            let request = server.request::<lsp::request::ResolveCompletionItem>(item);
            let utf16 = server.utf16.load(Ordering::SeqCst);
            // What is above the line of the completion: the import goes
            // there, and is only right while that is what it was.
            let row = after.offset_to_position(edit.start_byte).line as usize;
            let head = after.slice(0..after.line_start_offset(row)).to_string();
            let (state, window) = (state.downgrade(), self.window);
            doc.resolve = cx.spawn(async move |_, cx| {
                let edits = match request.await {
                    Ok(item) => item.additional_text_edits.unwrap_or_default(),
                    Err(error) => {
                        log::warn!("completionItem/resolve: {error}");
                        return;
                    }
                };
                let (Some(window), false) = (window, edits.is_empty()) else {
                    return;
                };
                _ = cx.update_window(window, |_, window, cx| {
                    if let Some(state) = state.upgrade() {
                        state.update(cx, |state, cx| {
                            apply_import(state, edits, &head, utf16, window, cx)
                        });
                    }
                });
            });
        }
        if chosen {
            state.update(cx, |state, cx| {
                state.set_selected_range(cursor - 1..cursor - 1, cx)
            });
        }
        // Parameter Info opens on `(` and `,` (and the server's own
        // characters), and once a chosen function's caret is in its `()`.
        let triggered = server
            .capabilities()
            .and_then(|c| c.signature_help_provider)
            .is_some_and(|provider| {
                // Typing `(` inserts `()` where brackets close themselves.
                let typed = inserted
                    .trim_end_matches([')', ']'])
                    .chars()
                    .last()
                    .map(String::from);
                typed.is_some_and(|typed| {
                    ["(", ","].contains(&typed.as_str())
                        || provider
                            .trigger_characters
                            .iter()
                            .chain(provider.retrigger_characters.iter())
                            .flatten()
                            .any(|t| *t == typed)
                })
            });
        if chosen || (triggered && edit.new_end_byte > edit.start_byte) {
            self.signature_help(editor, tab_id, true, cx);
        }
    }

    /// Go to Symbol: what the running servers that know the whole project
    /// find for `query`, the project's own files before the rest. `None`
    /// when no running server can be asked.
    pub fn workspace_symbols(
        &self,
        query: &str,
        cx: &App,
    ) -> Option<Task<Vec<crate::symbols::ProjectSymbol>>> {
        let requests: Vec<_> = self
            .servers
            .values()
            .filter_map(|state| match state {
                ServerState::Running(server) => Some(server),
                _ => None,
            })
            .filter(|server| {
                server
                    .capabilities()
                    .and_then(|c| c.workspace_symbol_provider)
                    .is_some_and(|p| !matches!(p, lsp::OneOf::Left(false)))
            })
            .map(|server| {
                server.request::<lsp::request::WorkspaceSymbolRequest>(lsp::WorkspaceSymbolParams {
                    query: query.to_string(),
                    ..Default::default()
                })
            })
            .collect();
        if requests.is_empty() {
            return None;
        }
        let root = self.root.clone();
        Some(cx.background_spawn(async move {
            let mut found = Vec::new();
            for request in requests {
                match request.await {
                    Ok(Some(response)) => found.extend(crate::symbols::from_response(response)),
                    Ok(None) => {}
                    Err(error) => log::warn!("workspace/symbol: {error}"),
                }
            }
            // Each server's order is kept: it ranks its own way.
            found.sort_by_key(|symbol| !symbol.path.starts_with(&root));
            found.truncate(500);
            found
        }))
    }

    /// Asks for Parameter Info at the tab's caret and shows the answer; with
    /// `fresh`, even if it was just asked for there.
    pub fn signature_help(
        &mut self,
        editor: &Entity<EditorPane>,
        tab_id: u64,
        fresh: bool,
        cx: &mut Context<Self>,
    ) {
        let Some(tab) = editor.read(cx).tab(tab_id) else {
            return;
        };
        let Some(doc) = self.docs.get(&tab.path) else {
            return;
        };
        let Some(ServerState::Running(server)) = self.servers.get(&doc.server) else {
            return;
        };
        if !server.is_ready()
            || server
                .capabilities()
                .and_then(|c| c.signature_help_provider)
                .is_none()
        {
            return;
        }
        let (text, cursor) = {
            let state = tab.state.read(cx);
            (state.text().clone(), state.cursor())
        };
        let (uri, utf16, server) = (
            path_to_uri(&tab.path),
            server.utf16.load(Ordering::SeqCst),
            server.clone(),
        );
        {
            let mut sent = doc.sent.lock().unwrap();
            if !(sent.text.len() == text.len() && sent.text == text) {
                sent.send(&server, &uri, &text, &[]);
                sent.ahead = true;
            }
        }
        if !editor.update(cx, |pane, _| pane.signature_requested(tab_id, cursor)) && !fresh {
            return;
        }
        let request =
            server.request::<lsp::request::SignatureHelpRequest>(lsp::SignatureHelpParams {
                context: None,
                text_document_position_params: lsp::TextDocumentPositionParams {
                    text_document: lsp::TextDocumentIdentifier { uri },
                    position: server_position(&text, cursor, utf16),
                },
                work_done_progress_params: Default::default(),
            });
        let editor = editor.downgrade();
        self.signature_task = cx.spawn(async move |_, cx| {
            let signature = request
                .await
                .ok()
                .flatten()
                .and_then(crate::signature::Signature::from_lsp);
            editor
                .update(cx, |pane, cx| {
                    pane.set_signature(tab_id, cursor, signature, cx)
                })
                .ok();
        });
    }

    pub fn did_save(&mut self, editor: &Entity<EditorPane>, tab_id: u64, cx: &mut Context<Self>) {
        let Some(tab) = editor.read(cx).tab(tab_id) else {
            return;
        };
        let Some(doc) = self.docs.get(&tab.path) else {
            return;
        };
        if let Some(ServerState::Running(server)) = self.servers.get(&doc.server) {
            server.notify::<lsp::notification::DidSaveTextDocument>(
                lsp::DidSaveTextDocumentParams {
                    text_document: lsp::TextDocumentIdentifier {
                        uri: path_to_uri(&tab.path),
                    },
                    text: None,
                },
            );
        }
    }

    pub fn did_close(&mut self, path: &Path, cx: &mut Context<Self>) {
        let Some(doc) = self.docs.remove(path) else {
            return;
        };
        // What was answered for it while it was open is not kept up.
        if self.pulled.remove(path).is_some() {
            self.show_diagnostics(path, true, cx);
        }
        if let Some(ServerState::Running(server)) = self.servers.get(&doc.server) {
            server.notify::<lsp::notification::DidCloseTextDocument>(
                lsp::DidCloseTextDocumentParams {
                    text_document: lsp::TextDocumentIdentifier {
                        uri: path_to_uri(path),
                    },
                },
            );
        }
    }

    /// Ctrl+Alt+L: format the document with the language server.
    /// The running server of an open document, if any; says why not
    /// otherwise.
    fn running_for(&self, path: &Path, window: &mut Window, cx: &mut App) -> Option<Arc<Server>> {
        let Some(doc) = self.docs.get(path) else {
            window.push_notification("No language server for this file.", cx);
            return None;
        };
        match self.servers.get(&doc.server) {
            Some(ServerState::Running(server)) => Some(server.clone()),
            _ => {
                window.push_notification(format!("{} is not running.", doc.server), cx);
                None
            }
        }
    }

    pub fn format(
        &mut self,
        state: Entity<EditorState>,
        path: &Path,
        options: lsp::FormattingOptions,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(server) = self.running_for(path, window, cx) else {
            return;
        };
        let supported = server
            .capabilities()
            .and_then(|c| c.document_formatting_provider)
            .is_some_and(|p| !matches!(p, lsp::OneOf::Left(false)));
        if !supported {
            window.push_notification(format!("{} cannot format documents.", server.name), cx);
            return;
        }
        let utf16 = server.utf16.load(Ordering::SeqCst);
        let request = server.request::<lsp::request::Formatting>(lsp::DocumentFormattingParams {
            text_document: lsp::TextDocumentIdentifier {
                uri: path_to_uri(path),
            },
            options,
            work_done_progress_params: Default::default(),
        });
        cx.spawn_in(window, async move |_, cx| match request.await {
            Ok(Some(edits)) => {
                _ = state.update_in(cx, |state, window, cx| {
                    apply_edits(state, edits, utf16, window, cx)
                });
            }
            Ok(None) => {}
            Err(err) => log::warn!("format: {err:#}"),
        })
        .detach();
    }

    /// Formats the document like [`Self::format`], without a word when it
    /// cannot, and runs `then` once the text is formatted, or the server
    /// said no or kept silent. False when no running server can format
    /// the file: `then` is not run.
    pub fn format_then(
        &mut self,
        state: Entity<EditorState>,
        path: &Path,
        options: lsp::FormattingOptions,
        window: &mut Window,
        cx: &mut Context<Self>,
        then: impl FnOnce(&mut Window, &mut App) + 'static,
    ) -> bool {
        let Some(ServerState::Running(server)) = self
            .docs
            .get(path)
            .and_then(|doc| self.servers.get(&doc.server))
        else {
            return false;
        };
        let supported = server
            .capabilities()
            .and_then(|c| c.document_formatting_provider)
            .is_some_and(|p| !matches!(p, lsp::OneOf::Left(false)));
        if !supported {
            return false;
        }
        let utf16 = server.utf16.load(Ordering::SeqCst);
        let request = server.request::<lsp::request::Formatting>(lsp::DocumentFormattingParams {
            text_document: lsp::TextDocumentIdentifier {
                uri: path_to_uri(path),
            },
            options,
            work_done_progress_params: Default::default(),
        });
        cx.spawn_in(window, async move |_, cx| {
            // A server that does not answer must not keep the file unsaved.
            let patience = cx
                .background_executor()
                .timer(std::time::Duration::from_secs(3));
            let answer = smol::future::or(async { request.await.ok().flatten() }, async {
                patience.await;
                None
            })
            .await;
            if let Some(edits) = answer {
                _ = state.update_in(cx, |state, window, cx| {
                    apply_edits(state, edits, utf16, window, cx)
                });
            }
            _ = cx.update(|window, cx| then(window, cx));
        })
        .detach();
        true
    }

    /// Re-indents (formats) lines `rows` (0-based, inclusive), for Auto-Indent
    /// Lines. `Err` when the server cannot format a range, so the caller can
    /// fall back to its own indenting.
    pub fn format_lines(
        &mut self,
        state: Entity<EditorState>,
        path: &Path,
        rows: (u32, u32),
        options: lsp::FormattingOptions,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), ()> {
        let server = match self
            .docs
            .get(path)
            .and_then(|doc| self.servers.get(&doc.server))
        {
            Some(ServerState::Running(server)) => server.clone(),
            _ => return Err(()),
        };
        let supported = server
            .capabilities()
            .and_then(|c| c.document_range_formatting_provider)
            .is_some_and(|p| !matches!(p, lsp::OneOf::Left(false)));
        if !supported {
            return Err(());
        }
        let utf16 = server.utf16.load(Ordering::SeqCst);
        let rope = state.read(cx).text().clone();
        let end_text = line_of(&rope, rows.1);
        let end = to_server_pos(
            &rope,
            lsp::Position::new(rows.1, end_text.chars().count() as u32),
            utf16,
        );
        let request =
            server.request::<lsp::request::RangeFormatting>(lsp::DocumentRangeFormattingParams {
                text_document: lsp::TextDocumentIdentifier {
                    uri: path_to_uri(path),
                },
                range: lsp::Range {
                    start: lsp::Position::new(rows.0, 0),
                    end,
                },
                options,
                work_done_progress_params: Default::default(),
            });
        cx.spawn_in(window, async move |_, cx| match request.await {
            Ok(Some(edits)) => {
                _ = state.update_in(cx, |state, window, cx| {
                    apply_edits(state, edits, utf16, window, cx)
                });
            }
            Ok(None) => {}
            Err(err) => log::warn!("range format: {err:#}"),
        })
        .detach();
        Ok(())
    }

    /// Asks the server to sort and clean up the file's imports.
    pub fn organize_imports(
        &mut self,
        state: Entity<EditorState>,
        path: &Path,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(server) = self.running_for(path, window, cx) else {
            return;
        };
        let supported = server
            .capabilities()
            .and_then(|c| c.code_action_provider)
            .is_some_and(|p| !matches!(p, lsp::CodeActionProviderCapability::Simple(false)));
        if !supported {
            window.push_notification(format!("{} cannot optimize imports.", server.name), cx);
            return;
        }
        let utf16 = server.utf16.load(Ordering::SeqCst);
        let rope = state.read(cx).text().clone();
        let last = rope.lines_len().saturating_sub(1) as u32;
        let end = to_server_pos(
            &rope,
            lsp::Position::new(last, line_of(&rope, last).chars().count() as u32),
            utf16,
        );
        let uri = path_to_uri(path);
        let request = server.request::<lsp::request::CodeActionRequest>(lsp::CodeActionParams {
            text_document: lsp::TextDocumentIdentifier { uri: uri.clone() },
            range: lsp::Range {
                start: lsp::Position::new(0, 0),
                end,
            },
            context: lsp::CodeActionContext {
                diagnostics: Vec::new(),
                only: Some(vec![lsp::CodeActionKind::SOURCE_ORGANIZE_IMPORTS]),
                trigger_kind: Some(lsp::CodeActionTriggerKind::INVOKED),
            },
            work_done_progress_params: Default::default(),
            partial_result_params: Default::default(),
        });
        let name = server.name.clone();
        cx.spawn_in(window, async move |_, cx| {
            let actions = match request.await {
                Ok(actions) => actions.unwrap_or_default(),
                Err(err) => {
                    let message = format!("{name}: {err:#}");
                    _ = cx.update(|window, cx| window.push_notification(message, cx));
                    return;
                }
            };
            // Prefer the organize-imports action; some servers return others too.
            let action = actions.into_iter().find_map(|a| match a {
                lsp::CodeActionOrCommand::CodeAction(action)
                    if action
                        .kind
                        .as_ref()
                        .is_none_or(|k| k.as_str().starts_with("source.organizeImports")) =>
                {
                    Some(lsp::CodeActionOrCommand::CodeAction(action))
                }
                lsp::CodeActionOrCommand::Command(command) => {
                    Some(lsp::CodeActionOrCommand::Command(command))
                }
                _ => None,
            });
            let Some(action) = action else {
                _ = cx.update(|window, cx| {
                    window.push_notification("Imports are already in order.", cx)
                });
                return;
            };
            let (edit, command) = match action {
                lsp::CodeActionOrCommand::Command(command) => (None, Some(command)),
                lsp::CodeActionOrCommand::CodeAction(mut action) => {
                    if action.edit.is_none()
                        && action.command.is_none()
                        && action.data.is_some()
                        && let Ok(resolved) = server
                            .request::<lsp::request::CodeActionResolveRequest>(action.clone())
                            .await
                    {
                        action = resolved;
                    }
                    (action.edit, action.command)
                }
            };
            if let Some(edit) = edit {
                let edits = edits_for(&edit, &uri);
                _ = state.update_in(cx, |state, window, cx| {
                    apply_edits(state, edits, utf16, window, cx)
                });
            }
            // A command makes the server send its edit back (workspace/applyEdit).
            if let Some(command) = command {
                let request =
                    server.request::<lsp::request::ExecuteCommand>(lsp::ExecuteCommandParams {
                        command: command.command,
                        arguments: command.arguments.unwrap_or_default(),
                        work_done_progress_params: Default::default(),
                    });
                if let Err(err) = request.await {
                    log::warn!("organize imports: {err:#}");
                }
            }
        })
        .detach();
    }
}

impl LspStore {
    /// Applies a workspace edit: open files change in the editor (as one
    /// undoable change each), others on disk; files are created, renamed and
    /// deleted as it says.
    pub fn apply_edit(
        &mut self,
        edit: &lsp::WorkspaceEdit,
        utf16: bool,
        cx: &mut Context<Self>,
    ) -> Result<EditSummary, String> {
        enum Op {
            Text(Uri, Vec<lsp::TextEdit>),
            Create(Uri),
            Rename(Uri, Uri),
            Delete(Uri, bool),
        }
        let mut ops = Vec::new();
        if let Some(changes) = &edit.changes {
            for (uri, edits) in changes {
                ops.push(Op::Text(uri.clone(), edits.clone()));
            }
        }
        let text_op = |doc: &lsp::TextDocumentEdit| {
            let edits = doc
                .edits
                .iter()
                .map(|e| match e {
                    lsp::OneOf::Left(edit) => edit.clone(),
                    lsp::OneOf::Right(annotated) => annotated.text_edit.clone(),
                })
                .collect();
            Op::Text(doc.text_document.uri.clone(), edits)
        };
        match &edit.document_changes {
            Some(lsp::DocumentChanges::Edits(docs)) => ops.extend(docs.iter().map(text_op)),
            Some(lsp::DocumentChanges::Operations(list)) => {
                for op in list {
                    ops.push(match op {
                        lsp::DocumentChangeOperation::Edit(doc) => text_op(doc),
                        lsp::DocumentChangeOperation::Op(lsp::ResourceOp::Create(c)) => {
                            Op::Create(c.uri.clone())
                        }
                        lsp::DocumentChangeOperation::Op(lsp::ResourceOp::Rename(r)) => {
                            Op::Rename(r.old_uri.clone(), r.new_uri.clone())
                        }
                        lsp::DocumentChangeOperation::Op(lsp::ResourceOp::Delete(d)) => Op::Delete(
                            d.uri.clone(),
                            d.options
                                .as_ref()
                                .and_then(|o| o.recursive)
                                .unwrap_or(false),
                        ),
                    });
                }
            }
            None => {}
        }
        let editor = self.editor.as_ref().and_then(|e| e.upgrade());
        let open: HashMap<PathBuf, Entity<EditorState>> = editor
            .as_ref()
            .map(|e| {
                e.read(cx)
                    .tabs()
                    .iter()
                    .map(|t| (t.path.clone(), t.state.clone()))
                    .collect()
            })
            .unwrap_or_default();
        let mut in_editor: Vec<(Entity<EditorState>, Vec<lsp::TextEdit>)> = Vec::new();
        let mut renamed: Vec<(PathBuf, PathBuf)> = Vec::new();
        let mut summary = EditSummary::default();
        for op in ops {
            match op {
                Op::Text(uri, edits) => {
                    let path =
                        uri_to_path(&uri).ok_or_else(|| format!("not a file: {}", uri.as_str()))?;
                    summary.edits += edits.len();
                    summary.files += 1;
                    if let Some(state) = open.get(&path) {
                        in_editor.push((state.clone(), edits));
                    } else {
                        let text = std::fs::read_to_string(&path)
                            .map_err(|e| format!("{}: {e}", path.display()))?;
                        crate::safe_write::write(&path, apply_text_edits(&text, &edits, utf16))
                            .map_err(|e| format!("{}: {e}", path.display()))?;
                    }
                }
                Op::Create(uri) => {
                    let path = uri_to_path(&uri).ok_or("not a file")?;
                    if !path.exists() {
                        if let Some(parent) = path.parent() {
                            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
                        }
                        std::fs::write(&path, "").map_err(|e| e.to_string())?;
                    }
                }
                Op::Rename(old, new) => {
                    let (old, new) = (
                        uri_to_path(&old).ok_or("not a file")?,
                        uri_to_path(&new).ok_or("not a file")?,
                    );
                    if let Some(parent) = new.parent() {
                        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
                    }
                    std::fs::rename(&old, &new).map_err(|e| format!("{}: {e}", old.display()))?;
                    summary.files += 1;
                    renamed.push((old, new));
                }
                Op::Delete(uri, recursive) => {
                    let path = uri_to_path(&uri).ok_or("not a file")?;
                    let result = if path.is_dir() {
                        if recursive {
                            std::fs::remove_dir_all(&path)
                        } else {
                            std::fs::remove_dir(&path)
                        }
                    } else {
                        std::fs::remove_file(&path)
                    };
                    result.map_err(|e| format!("{}: {e}", path.display()))?;
                }
            }
        }
        if let Some(window) = self.window {
            let editor = editor.clone();
            cx.update_window(window, |_, window, cx| {
                for (state, edits) in in_editor {
                    state.update(cx, |state, cx| apply_edits(state, edits, utf16, window, cx));
                }
                // A renamed open file opens under its new name.
                if let Some(editor) = editor {
                    for (old, new) in &renamed {
                        editor.update(cx, |editor, cx| editor.file_renamed(old, new, window, cx));
                    }
                }
            })
            .map_err(|e| e.to_string())?;
        }
        Ok(summary)
    }

    /// Who renames a symbol in `path`: its language server, or no one yet
    /// (it is starting), or Devixar by text, with why.
    pub fn rename_by(&self, path: &Path) -> RenameBy {
        let Some(doc) = self.docs.get(path) else {
            return RenameBy::Text("No language server here can rename.".into());
        };
        match self.servers.get(&doc.server) {
            Some(ServerState::Running(server)) => {
                let can = server
                    .capabilities()
                    .and_then(|c| c.rename_provider)
                    .is_some_and(|p| !matches!(p, lsp::OneOf::Left(false)));
                if can {
                    RenameBy::Server
                } else {
                    RenameBy::Text(format!("{} can't rename.", server.name))
                }
            }
            Some(ServerState::Starting(server)) => RenameBy::Starting(server.name.clone()),
            _ => RenameBy::Text(format!("{} isn't running.", doc.server)),
        }
    }

    /// The server for a request about `path`, if it has `capability`.
    fn capable(
        &self,
        path: &Path,
        capability: impl Fn(&lsp::ServerCapabilities) -> bool,
    ) -> Result<Arc<Server>, String> {
        let doc = self
            .docs
            .get(path)
            .ok_or_else(|| "No language server for this file.".to_string())?;
        let server = match self.servers.get(&doc.server) {
            Some(ServerState::Running(server)) => server.clone(),
            _ => return Err(format!("{} is not running yet.", doc.server)),
        };
        if !server.capabilities().as_ref().is_some_and(&capability) {
            return Err(format!("{} cannot do that.", server.name));
        }
        Ok(server)
    }

    fn position_params(
        server: &Server,
        path: &Path,
        text: &Rope,
        offset: usize,
    ) -> lsp::TextDocumentPositionParams {
        lsp::TextDocumentPositionParams {
            text_document: lsp::TextDocumentIdentifier {
                uri: path_to_uri(path),
            },
            position: server_position(text, offset, server.utf16.load(Ordering::SeqCst)),
        }
    }

    /// What Rename would rename at `offset`: the current name, or `None` when
    /// nothing there can be renamed.
    pub fn prepare_rename(
        &self,
        path: &Path,
        text: &Rope,
        offset: usize,
        cx: &App,
    ) -> Task<Result<Option<String>, String>> {
        let server = match self.capable(path, |c| {
            c.rename_provider
                .as_ref()
                .is_some_and(|p| !matches!(p, lsp::OneOf::Left(false)))
        }) {
            Ok(server) => server,
            Err(err) => return Task::ready(Err(err)),
        };
        let prepare = server
            .capabilities()
            .and_then(|c| c.rename_provider)
            .is_some_and(|p| {
                matches!(
                    p,
                    lsp::OneOf::Right(lsp::RenameOptions {
                        prepare_provider: Some(true),
                        ..
                    })
                )
            });
        let word = text.word_range(offset).map(|r| text.slice(r).to_string());
        if !prepare {
            return Task::ready(Ok(word));
        }
        let utf16 = server.utf16.load(Ordering::SeqCst);
        let request = server.request::<lsp::request::PrepareRenameRequest>(Self::position_params(
            &server, path, text, offset,
        ));
        let text = text.clone();
        cx.background_spawn(async move {
            match request.await.map_err(|e| format!("{e:#}"))? {
                None => Ok(None),
                Some(lsp::PrepareRenameResponse::RangeWithPlaceholder { placeholder, .. }) => {
                    Ok(Some(placeholder))
                }
                Some(lsp::PrepareRenameResponse::Range(range)) => {
                    let range = from_server_range(&text, range, utf16);
                    let (start, end) = (
                        text.position_to_offset(&range.start),
                        text.position_to_offset(&range.end),
                    );
                    Ok(Some(text.slice(start..end).to_string()))
                }
                Some(lsp::PrepareRenameResponse::DefaultBehavior { .. }) => Ok(word),
            }
        })
    }

    /// Renames or moves a file or folder on disk, after the servers that
    /// want to know have said what else changes with it: the imports that
    /// name it, which are changed first. A server that does not answer in
    /// time is passed over.
    pub fn rename_file(
        &mut self,
        from: PathBuf,
        to: PathBuf,
        cx: &mut Context<Self>,
    ) -> Task<Result<EditSummary, String>> {
        let is_dir = from.is_dir();
        let params = lsp::RenameFilesParams {
            files: vec![lsp::FileRename {
                old_uri: path_to_uri(&from).as_str().to_string(),
                new_uri: path_to_uri(&to).as_str().to_string(),
            }],
        };
        let mut asked = Vec::new();
        for (command, state) in &self.servers {
            let ServerState::Running(server) = state else {
                continue;
            };
            let wants = file_operations(server)
                .and_then(|operations| operations.will_rename)
                .is_some_and(|options| file_operation_matches(&options.filters, &from, is_dir));
            if wants {
                asked.push((
                    command.clone(),
                    server.utf16.load(Ordering::SeqCst),
                    server.request::<lsp::request::WillRenameFiles>(params.clone()),
                ));
            }
        }
        cx.spawn(async move |this, cx| {
            let mut summary = EditSummary::default();
            for (command, utf16, request) in asked {
                let timer = cx.background_executor().timer(RENAME_WAIT);
                let answer = smol::future::or(async { Some(request.await) }, async {
                    timer.await;
                    None
                })
                .await;
                let edit = match answer {
                    Some(Ok(Some(edit))) => edit,
                    Some(Ok(None)) => continue,
                    Some(Err(error)) => {
                        log::warn!("{command}: workspace/willRenameFiles: {error:#}");
                        continue;
                    }
                    None => {
                        log::warn!("{command}: workspace/willRenameFiles: no answer in time");
                        continue;
                    }
                };
                // The edits name the files as they are, so they go first.
                match this
                    .update(cx, |this, cx| this.apply_edit(&edit, utf16, cx))
                    .map_err(|e| e.to_string())?
                {
                    Ok(done) => {
                        summary.files += done.files;
                        summary.edits += done.edits;
                    }
                    Err(error) => log::warn!("{command}: edits for a rename: {error}"),
                }
            }
            if let Err(error) = std::fs::rename(&from, &to) {
                // The names were changed already: say so, for Undo in the
                // open files and Local History in the others.
                return Err(if summary.edits == 0 {
                    error.to_string()
                } else {
                    format!(
                        "{error}. The language servers had already changed {} place{} in {} file{} that name it.",
                        summary.edits,
                        if summary.edits == 1 { "" } else { "s" },
                        summary.files,
                        if summary.files == 1 { "" } else { "s" },
                    )
                });
            }
            _ = this.update(cx, |this, _| {
                for state in this.servers.values() {
                    let ServerState::Running(server) = state else {
                        continue;
                    };
                    let wants = file_operations(server)
                        .and_then(|operations| operations.did_rename)
                        .is_some_and(|options| {
                            file_operation_matches(&options.filters, &from, is_dir)
                        });
                    if wants {
                        server.notify::<lsp::notification::DidRenameFiles>(params.clone());
                    }
                }
            });
            Ok(summary)
        })
    }

    /// Renames the symbol at `offset` everywhere the server knows of.
    pub fn rename(
        &mut self,
        path: &Path,
        text: &Rope,
        offset: usize,
        new_name: String,
        cx: &mut Context<Self>,
    ) -> Task<Result<EditSummary, String>> {
        let server = match self.capable(path, |c| c.rename_provider.is_some()) {
            Ok(server) => server,
            Err(err) => return Task::ready(Err(err)),
        };
        let utf16 = server.utf16.load(Ordering::SeqCst);
        let request = server.request::<lsp::request::Rename>(lsp::RenameParams {
            text_document_position: Self::position_params(&server, path, text, offset),
            new_name,
            work_done_progress_params: Default::default(),
        });
        cx.spawn(async move |this, cx| {
            let edit = request
                .await
                .map_err(|e| format!("{e:#}"))?
                .ok_or("Nothing to rename here.")?;
            this.update(cx, |this, cx| this.apply_edit(&edit, utf16, cx))
                .map_err(|e| e.to_string())?
        })
    }

    /// Find Usages, Go to Implementation and Go to Type Declaration: where
    /// the symbol at `offset` is used, implemented or declared.
    pub fn locations(
        &self,
        kind: LocationKind,
        path: &Path,
        text: &Rope,
        offset: usize,
        cx: &App,
    ) -> Task<Result<Vec<Usage>, String>> {
        let capable = match kind {
            LocationKind::Usages => self.capable(path, |c| {
                c.references_provider
                    .as_ref()
                    .is_some_and(|p| !matches!(p, lsp::OneOf::Left(false)))
            }),
            LocationKind::Implementations => self.capable(path, |c| {
                c.implementation_provider.as_ref().is_some_and(|p| {
                    !matches!(p, lsp::ImplementationProviderCapability::Simple(false))
                })
            }),
            LocationKind::TypeDefinition => self.capable(path, |c| {
                c.type_definition_provider.as_ref().is_some_and(|p| {
                    !matches!(p, lsp::TypeDefinitionProviderCapability::Simple(false))
                })
            }),
        };
        let server = match capable {
            Ok(server) => server,
            Err(err) => return Task::ready(Err(err)),
        };
        let utf16 = server.utf16.load(Ordering::SeqCst);
        let position = Self::position_params(&server, path, text, offset);
        let open: HashMap<PathBuf, Rope> = self
            .docs
            .iter()
            .filter_map(|(p, d)| Some((p.clone(), d.state.upgrade()?.read(cx).text().clone())))
            .collect();
        let goto = |position: lsp::TextDocumentPositionParams| lsp::GotoDefinitionParams {
            text_document_position_params: position,
            work_done_progress_params: Default::default(),
            partial_result_params: Default::default(),
        };
        let response: std::pin::Pin<Box<dyn Future<Output = Result<Vec<lsp::Location>>> + Send>> =
            match kind {
                LocationKind::Usages => {
                    let request =
                        server.request::<lsp::request::References>(lsp::ReferenceParams {
                            text_document_position: position,
                            work_done_progress_params: Default::default(),
                            partial_result_params: Default::default(),
                            context: lsp::ReferenceContext {
                                include_declaration: false,
                            },
                        });
                    Box::pin(async move { Ok(request.await?.unwrap_or_default()) })
                }
                LocationKind::Implementations => {
                    let request =
                        server.request::<lsp::request::GotoImplementation>(goto(position));
                    Box::pin(async move { Ok(goto_locations(request.await?)) })
                }
                LocationKind::TypeDefinition => {
                    let request =
                        server.request::<lsp::request::GotoTypeDefinition>(goto(position));
                    Box::pin(async move { Ok(goto_locations(request.await?)) })
                }
            };
        cx.background_spawn(async move {
            let locations = response.await.map_err(|e| format!("{e:#}"))?;
            let mut files: HashMap<PathBuf, Vec<String>> = HashMap::new();
            let mut usages = Vec::new();
            for location in locations {
                let Some(path) = uri_to_path(&location.uri) else {
                    continue;
                };
                let lines = files
                    .entry(path.clone())
                    .or_insert_with(|| match open.get(&path) {
                        Some(rope) => rope.to_string().lines().map(str::to_string).collect(),
                        None => std::fs::read_to_string(&path)
                            .unwrap_or_default()
                            .lines()
                            .map(str::to_string)
                            .collect(),
                    });
                let line_text = lines
                    .get(location.range.start.line as usize)
                    .cloned()
                    .unwrap_or_default();
                let column = from_server_col(&line_text, location.range.start.character, utf16);
                usages.push(Usage {
                    path,
                    line: location.range.start.line,
                    column,
                    preview: line_text.trim().to_string(),
                });
            }
            usages.sort_by(|a, b| a.path.cmp(&b.path).then(a.line.cmp(&b.line)));
            usages.dedup_by(|a, b| a.path == b.path && a.line == b.line && a.column == b.column);
            Ok(usages)
        })
    }
}

/// How many files and edits a workspace edit changed.
/// Who renames a symbol: see [`LspStore::rename_by`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RenameBy {
    Server,
    Starting(String),
    Text(String),
}

#[derive(Clone, Copy, Debug, Default)]
pub struct EditSummary {
    pub files: usize,
    pub edits: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LocationKind {
    Usages,
    Implementations,
    TypeDefinition,
}

/// A place in a file, with its line for a preview. Line and column are
/// 0-based, the column in characters.
#[derive(Clone, Debug)]
pub struct Usage {
    pub path: PathBuf,
    pub line: u32,
    pub column: u32,
    pub preview: String,
}

fn goto_locations(response: Option<lsp::GotoDefinitionResponse>) -> Vec<lsp::Location> {
    match response {
        None => Vec::new(),
        Some(lsp::GotoDefinitionResponse::Scalar(location)) => vec![location],
        Some(lsp::GotoDefinitionResponse::Array(locations)) => locations,
        Some(lsp::GotoDefinitionResponse::Link(links)) => links
            .into_iter()
            .map(|l| lsp::Location {
                uri: l.target_uri,
                range: l.target_selection_range,
            })
            .collect(),
    }
}

/// `text` with server edits applied, for a file that is not open.
fn apply_text_edits(text: &str, edits: &[lsp::TextEdit], utf16: bool) -> String {
    let line_starts: Vec<usize> = std::iter::once(0)
        .chain(text.match_indices('\n').map(|(i, _)| i + 1))
        .collect();
    let offset = |pos: lsp::Position| -> usize {
        let Some(&start) = line_starts.get(pos.line as usize) else {
            return text.len();
        };
        let end = line_starts
            .get(pos.line as usize + 1)
            .map_or(text.len(), |e| e - 1);
        let line = &text[start..end];
        let mut units = 0u32;
        for (ix, ch) in line.char_indices() {
            if units >= pos.character {
                return start + ix;
            }
            units += if utf16 { ch.len_utf16() as u32 } else { 1 };
        }
        end
    };
    let mut ranges: Vec<(usize, usize, &str)> = edits
        .iter()
        .map(|e| {
            (
                offset(e.range.start),
                offset(e.range.end),
                e.new_text.as_str(),
            )
        })
        .collect();
    ranges.sort_by_key(|r| std::cmp::Reverse((r.0, r.1)));
    let mut out = text.to_string();
    for (start, end, new_text) in ranges {
        if start <= end && end <= out.len() {
            out.replace_range(start..end, new_text);
        }
    }
    out
}

/// The text edits for `uri` in a workspace edit, in either of its shapes.
fn edits_for(edit: &lsp::WorkspaceEdit, uri: &lsp::Uri) -> Vec<lsp::TextEdit> {
    let mut out = Vec::new();
    if let Some(changes) = &edit.changes {
        for (target, edits) in changes {
            if target.as_str() == uri.as_str() {
                out.extend(edits.iter().cloned());
            }
        }
    }
    let document_edits: Vec<&lsp::TextDocumentEdit> = match &edit.document_changes {
        Some(lsp::DocumentChanges::Edits(edits)) => edits.iter().collect(),
        Some(lsp::DocumentChanges::Operations(ops)) => ops
            .iter()
            .filter_map(|op| match op {
                lsp::DocumentChangeOperation::Edit(edit) => Some(edit),
                lsp::DocumentChangeOperation::Op(_) => None,
            })
            .collect(),
        None => Vec::new(),
    };
    for doc in document_edits {
        if doc.text_document.uri.as_str() == uri.as_str() {
            out.extend(doc.edits.iter().map(|e| match e {
                lsp::OneOf::Left(edit) => edit.clone(),
                lsp::OneOf::Right(annotated) => annotated.text_edit.clone(),
            }));
        }
    }
    out
}

/// Applies a server's edits to a document as one change, keeping the
/// cursor where it was.
fn apply_edits(
    state: &mut EditorState,
    edits: Vec<lsp::TextEdit>,
    utf16: bool,
    window: &mut Window,
    cx: &mut Context<EditorState>,
) {
    if edits.is_empty() {
        return;
    }
    let rope = state.text().clone();
    let mut edits: Vec<lsp::TextEdit> = edits
        .into_iter()
        .map(|mut e| {
            e.range = from_server_range(&rope, e.range, utf16);
            e
        })
        .collect();
    // From the end, so earlier ranges stay valid.
    edits.sort_by_key(|e| std::cmp::Reverse((e.range.start.line, e.range.start.character)));
    let cursor = state.cursor_position();
    state.apply_lsp_edits(&edits, window, cx);
    // Without taking the keyboard: the file may be in the background.
    crate::editor::place_caret(state, cursor, cx);
}

/// Adds the import a chosen completion turned out to need. Only while the
/// text above the completion's line is still `head`, where the edits must
/// be: they were made for that text. The caret stays where it is in the
/// text, and what is on screen stays there when lines are added above it.
fn apply_import(
    state: &mut EditorState,
    edits: Vec<lsp::TextEdit>,
    head: &str,
    utf16: bool,
    window: &mut Window,
    cx: &mut Context<EditorState>,
) {
    let rope = state.text().clone();
    if rope.len() < head.len() || rope.slice(0..head.len()) != head {
        log::info!("the import of a completion was dropped: the text above it changed");
        return;
    }
    let mut edits: Vec<lsp::TextEdit> = edits
        .into_iter()
        .map(|mut e| {
            e.range = from_server_range(&rope, e.range, utf16);
            e
        })
        .collect();
    let spans: Vec<(std::ops::Range<usize>, usize)> = edits
        .iter()
        .map(|e| {
            let range =
                rope.position_to_offset(&e.range.start)..rope.position_to_offset(&e.range.end);
            (range, e.new_text.len())
        })
        .collect();
    if spans.iter().any(|(range, _)| range.end > head.len()) {
        log::info!("the import of a completion was dropped: it is not above the completion");
        return;
    }
    // Lines added above what is on screen push it down: scroll with them.
    let (scroll, height) = (state.scroll_offset(), state.line_height());
    let first_row = edits.iter().map(|e| e.range.start.line).min().unwrap_or(0);
    let added: i64 = edits
        .iter()
        .map(|e| {
            e.new_text.matches('\n').count() as i64
                - (e.range.end.line as i64 - e.range.start.line as i64)
        })
        .sum();
    let cursor = state.cursor();
    // From the end, so earlier ranges stay valid.
    edits.sort_by_key(|e| std::cmp::Reverse((e.range.start.line, e.range.start.character)));
    state.apply_lsp_edits(&edits, window, cx);
    let at = shifted(cursor, &spans);
    state.set_selected_range(at..at, cx);
    let mut scroll = scroll;
    if let Some(height) = height
        && (first_row as f32) < -scroll.y / height
    {
        scroll.y -= height * added as f32;
    }
    state.set_scroll_offset(scroll, cx);
}

/// A dotted section of the settings ("intelephense.files"), or all of them.
fn section(settings: &Value, name: Option<&str>) -> Value {
    let Some(name) = name.filter(|n| !n.is_empty()) else {
        return settings.clone();
    };
    name.split('.')
        .try_fold(settings, |value, key| value.get(key))
        .cloned()
        .unwrap_or(Value::Null)
}

/// What to tell the user when none of a language's servers started.
#[derive(Debug, PartialEq)]
enum NoServer {
    /// None is installed, or only ones that need not work everywhere: the
    /// way to install one is what helps.
    Missing,
    /// The installed ones would not start.
    Failed { command: String, reason: String },
}

/// `tried`: the installed servers in the language's order, each with why it
/// would not start.
fn no_server(tried: &[(&ServerDef, &str)]) -> NoServer {
    let failed: Vec<&(&ServerDef, &str)> = tried.iter().filter(|(def, _)| !def.optional).collect();
    match failed.as_slice() {
        [] => NoServer::Missing,
        [(def, reason)] => NoServer::Failed {
            command: def.command.clone(),
            reason: reason.to_string(),
        },
        several => NoServer::Failed {
            command: several[several.len() - 1].0.command.clone(),
            reason: several
                .iter()
                .map(|(def, reason)| format!("{}: {reason}", def.command))
                .collect::<Vec<_>>()
                .join("; "),
        },
    }
}

/// The files bash-language-server reads in the background, as its glob: the
/// ones with these extensions. Its own choice takes `.inc` too, which in a
/// PHP project is thousands of PHP files read as shell scripts.
fn shell_glob<'a>(extensions: impl IntoIterator<Item = &'a str>) -> String {
    let mut endings: Vec<String> = Vec::new();
    for extension in extensions {
        let plain = !extension.is_empty()
            && extension
                .chars()
                .all(|c| c.is_alphanumeric() || matches!(c, '_' | '-' | '.'));
        let ending = format!(".{extension}");
        if plain && !endings.contains(&ending) {
            endings.push(ending);
        }
    }
    format!("**/*@({})", endings.join("|"))
}

fn install_hint(servers: &[ServerDef]) -> String {
    if let Some((server, installer)) = servers.iter().find_map(|s| s.installer().map(|i| (s, i))) {
        return if installer.downloads {
            format!("Devixar can download {} for you.", server.command)
        } else {
            format!("Install {}: {}", server.command, installer.command)
        };
    }
    match servers.iter().find(|s| !s.install_ways().is_empty()) {
        Some(server) => format!("Install {}: {}", server.command, server.install_ways()),
        None => format!(
            "Install one of: {}",
            servers
                .iter()
                .map(|s| s.command.as_str())
                .collect::<Vec<_>>()
                .join(", ")
        ),
    }
}

// ------------------------------------------------------------- providers

/// The editor's hooks into one document's server.
struct DocProvider {
    server: Arc<Server>,
    uri: Uri,
    path: PathBuf,
    store: WeakEntity<LspStore>,
    sent: Arc<Mutex<SentText>>,
    /// Functions get `()` when chosen from completion.
    parens: bool,
    /// Shared with the store: completions after which the caret goes inside `()`.
    calls: Arc<Mutex<Vec<String>>>,
    /// Shared with the store: the completions offered without their import,
    /// which the server gives when the one chosen is asked about again.
    offered: Arc<Mutex<Vec<Offered>>>,
    /// What begins a comment to the end of the line in the file's language.
    comment: Option<String>,
}

impl DocProvider {
    /// Sends the server the text it is about to be asked about.
    fn catch_up(&self, text: &Rope) {
        let mut sent = self.sent.lock().unwrap();
        if !(sent.text.len() == text.len() && sent.text == *text) {
            sent.send(&self.server, &self.uri, text, &[]);
            sent.ahead = true;
        }
    }

    fn is_php(&self, cx: &App) -> bool {
        Languages::global(cx)
            .for_path(&self.path)
            .is_some_and(|l| l.id == "php")
    }

    /// "Import …" for a fully qualified PHP name at the cursor:
    /// `\Drupal\node\Entity\Node::load()` becomes `Node::load()` with a `use` line.
    fn qualified_import(&self, text: &Rope, offset: usize, cx: &App) -> Option<lsp::CodeAction> {
        if !self.is_php(cx) {
            return None;
        }
        let import = crate::php_imports::import_at(&text.to_string(), offset)?;
        let utf16 = self.server.utf16.load(Ordering::SeqCst);
        let edits = import
            .edits
            .into_iter()
            .map(|(range, new_text)| lsp::TextEdit {
                range: lsp::Range {
                    start: server_position(text, range.start, utf16),
                    end: server_position(text, range.end, utf16),
                },
                new_text,
            })
            .collect();
        Some(lsp::CodeAction {
            title: import.title,
            kind: Some(lsp::CodeActionKind::QUICKFIX),
            is_preferred: Some(true),
            edit: Some(lsp::WorkspaceEdit {
                changes: Some(HashMap::from([(self.uri.clone(), edits)])),
                ..Default::default()
            }),
            ..Default::default()
        })
    }

    fn position(&self, text: &Rope, offset: usize) -> lsp::TextDocumentPositionParams {
        let pos = text.offset_to_position(offset);
        lsp::TextDocumentPositionParams {
            text_document: lsp::TextDocumentIdentifier {
                uri: self.uri.clone(),
            },
            position: to_server_pos(text, pos, self.server.utf16.load(Ordering::SeqCst)),
        }
    }
}

impl DocProvider {
    /// Alt+Enter for a server without quick fixes (intelephense without a
    /// licence): imports for the name at the cursor, from the `use` lines
    /// the server's own completions of that name would add.
    fn import_actions(
        &self,
        text: &Rope,
        offset: usize,
        cx: &mut App,
    ) -> Task<Result<Vec<lsp::CodeAction>>> {
        let completes = self
            .server
            .capabilities()
            .is_some_and(|c| c.completion_provider.is_some());
        let Some(word) =
            word_around(text, offset).filter(|_| completes && !self.server.completion_blocked())
        else {
            return Task::ready(Ok(Vec::new()));
        };
        let utf16 = self.server.utf16.load(Ordering::SeqCst);
        let request = self
            .server
            .request::<lsp::request::Completion>(lsp::CompletionParams {
                text_document_position: lsp::TextDocumentPositionParams {
                    text_document: lsp::TextDocumentIdentifier {
                        uri: self.uri.clone(),
                    },
                    position: server_position(text, word.end, utf16),
                },
                context: Some(CompletionContext {
                    trigger_kind: lsp::CompletionTriggerKind::INVOKED,
                    trigger_character: None,
                }),
                work_done_progress_params: Default::default(),
                partial_result_params: Default::default(),
            });
        let (name, uri) = (text.slice(word).to_string(), self.uri.clone());
        cx.background_spawn(async move {
            let items = match request.await? {
                Some(CompletionResponse::Array(items)) => items,
                Some(CompletionResponse::List(list)) => list.items,
                None => Vec::new(),
            };
            Ok(import_actions(&name, items, &uri))
        })
    }
}

/// The completion context as the protocol has it. The editor reports what
/// was typed as the trigger character; a server expects one of its own
/// trigger characters there, and an invoked completion for anything else.
fn trigger_context(trigger: CompletionContext, triggers: &[String]) -> CompletionContext {
    if trigger.trigger_kind != lsp::CompletionTriggerKind::TRIGGER_CHARACTER {
        return trigger;
    }
    let last = trigger
        .trigger_character
        .as_deref()
        .and_then(|t| t.chars().last())
        .map(String::from);
    match last.filter(|c| triggers.iter().any(|t| t == c)) {
        Some(character) => CompletionContext {
            trigger_kind: trigger.trigger_kind,
            trigger_character: Some(character),
        },
        None => CompletionContext {
            trigger_kind: lsp::CompletionTriggerKind::INVOKED,
            trigger_character: None,
        },
    }
}

/// The identifier (letters, digits, `_`) the offset is in or just after.
fn word_around(text: &Rope, offset: usize) -> Option<std::ops::Range<usize>> {
    let pos = text.offset_to_position(offset.min(text.len()));
    let line_start = text.line_start_offset(pos.line as usize);
    let line = text.slice_line(pos.line as usize).to_string();
    let at = offset.saturating_sub(line_start).min(line.len());
    let is_word = |c: char| c.is_alphanumeric() || c == '_';
    let start = line[..at]
        .char_indices()
        .rev()
        .take_while(|(_, c)| is_word(*c))
        .last()
        .map_or(at, |(i, _)| i);
    let end = at
        + line[at..]
            .chars()
            .take_while(|c| is_word(*c))
            .map(char::len_utf8)
            .sum::<usize>();
    (start < end).then(|| line_start + start..line_start + end)
}

/// Completions as the editor inserts them: it applies an item's main edit
/// and nothing else. So positions become the editor's (characters), an item
/// with only an insert text replaces the word typed, and the edits that
/// come with an item (intelephense's and others' `use` / import lines) join
/// its main edit, the text between them kept.
#[cfg(test)]
fn prepare_completions(
    items: Vec<lsp::CompletionItem>,
    text: &Rope,
    cursor: usize,
    utf16: bool,
) -> Vec<lsp::CompletionItem> {
    prepare_calls(items, text, cursor, utf16, false, false).0
}

/// [`prepare_completions`], and with `parens` a function or method gets `()`
/// (unless they follow already): the texts whose caret then belongs between
/// them, for taking parameters, are returned too.
///
/// Only the items that fit what is typed are kept, the best fits first.
///
/// With `resolve` (the server gives an item's import when asked about the
/// item again) the items that came without one are returned as well, with
/// what choosing each inserts: see [`Offered`].
fn prepare_calls(
    items: Vec<lsp::CompletionItem>,
    text: &Rope,
    cursor: usize,
    utf16: bool,
    parens: bool,
    resolve: bool,
) -> (Vec<lsp::CompletionItem>, Vec<String>, Vec<Offered>) {
    let word = word_around(text, cursor).map_or(cursor..cursor, |w| w.start..cursor.max(w.start));
    let row = text.offset_to_position(cursor).line;
    // First what choosing each item replaces, which says what is typed of
    // it, and so whether and how well it fits: servers send what there is,
    // or what fits by their own measure, in no order.
    let mut typed: Option<(usize, String)> = None;
    let mut names_only = true;
    let mut fitted: Vec<(Option<Fit>, lsp::CompletionItem, Option<lsp::TextEdit>)> = items
        .into_iter()
        .map(|item| {
            let main = match item.text_edit.clone() {
                Some(lsp::CompletionTextEdit::Edit(edit)) => Some(lsp::TextEdit {
                    range: from_server_range(text, edit.range, utf16),
                    new_text: edit.new_text,
                }),
                Some(lsp::CompletionTextEdit::InsertAndReplace(edit)) => Some(lsp::TextEdit {
                    range: from_server_range(text, edit.replace, utf16),
                    new_text: edit.new_text,
                }),
                None => {
                    let extra = item
                        .additional_text_edits
                        .as_ref()
                        .is_some_and(|e| !e.is_empty());
                    item.insert_text
                        .clone()
                        // What the editor would insert by itself, made an
                        // edit to join the import to, or to know it by.
                        .or_else(|| (extra || resolve).then(|| item.label.clone()))
                        .map(|new_text| {
                            // `$name` over a typed `$na`: the `$` is not
                            // part of the word but is part of the name.
                            let dollar = new_text.starts_with('$')
                                && word.start > 0
                                && text.slice(word.start - 1..word.start) == "$";
                            let start = word.start - usize::from(dollar);
                            lsp::TextEdit {
                                range: lsp::Range {
                                    start: text.offset_to_position(start),
                                    end: text.offset_to_position(word.end),
                                },
                                new_text,
                            }
                        })
                }
            };
            let from = main
                .as_ref()
                .filter(|main| main.range.start.line == row)
                .map(|main| text.position_to_offset(&main.range.start))
                .filter(|start| *start <= cursor)
                .unwrap_or(word.start);
            if typed.as_ref().is_none_or(|(at, _)| *at != from) {
                let part = text.slice(from..cursor).to_string();
                names_only &= part
                    .chars()
                    .all(|c| c.is_alphanumeric() || matches!(c, '_' | '$'));
                typed = Some((from, part));
            }
            let part = typed.as_ref().map_or("", |(_, part)| part.as_str());
            let fit = [item.filter_text.as_deref(), Some(item.label.as_str())]
                .into_iter()
                .flatten()
                .filter_map(|name| matching::fit(part, name))
                .min();
            (fit, item, main)
        })
        .collect();
    // Something other than a name is typed (a path, a qualified name) and
    // nothing fits it: the server measures such its own way, and is trusted.
    if !names_only && fitted.iter().all(|(fit, ..)| fit.is_none()) {
        for (fit, ..) in &mut fitted {
            *fit = Some(Fit::Scattered);
        }
    }
    type Order = (Fit, String, String);
    let mut fitted: Vec<(Order, lsp::CompletionItem, Option<lsp::TextEdit>)> = fitted
        .into_iter()
        .filter_map(|(fit, item, main)| {
            let wanted = item.sort_text.clone().unwrap_or_else(|| item.label.clone());
            Some(((fit?, wanted, item.label.to_lowercase()), item, main))
        })
        .collect();
    // The best fit first, among equals the order the server wants, and by
    // name where it wants none.
    fitted.sort_by(|a, b| a.0.cmp(&b.0));
    fitted.truncate(MOST_COMPLETIONS);

    let mut inside = Vec::new();
    let mut offered: Vec<Offered> = Vec::new();
    let mut seen: HashMap<(usize, String), usize> = HashMap::new();
    let items = fitted
        .into_iter()
        .map(|(_, mut item, main)| {
            let call = parens.then(|| call_parameters(&item)).flatten();
            // As the server sent it, for asking about it again.
            let asked = (resolve
                && item
                    .additional_text_edits
                    .as_ref()
                    .is_none_or(|edits| edits.is_empty()))
            .then(|| item.clone());
            item.text_edit = None;
            // The list shows an item's detail beside its name: where there
            // is none, what the server says of it otherwise (TypeScript:
            // the module a name comes from, which tells two alike apart).
            if item.detail.is_none() {
                item.detail = item
                    .label_details
                    .as_ref()
                    .and_then(|details| details.description.clone().or(details.detail.clone()));
            }
            let extra: Vec<lsp::TextEdit> = item
                .additional_text_edits
                .take()
                .unwrap_or_default()
                .into_iter()
                .map(|e| lsp::TextEdit {
                    range: from_server_range(text, e.range, utf16),
                    new_text: e.new_text,
                })
                .collect();
            let main = main.map(|mut main| {
                let end = text.position_to_offset(&main.range.end);
                let followed = text
                    .chars_at(end.min(text.len()))
                    .find(|c| *c != ' ' && *c != '\t')
                    == Some('(');
                let name = !main.new_text.is_empty()
                    && main
                        .new_text
                        .chars()
                        .all(|c| c.is_alphanumeric() || matches!(c, '_' | '\\' | '$'));
                if let Some(takes) = call
                    && name
                    && !followed
                {
                    main.new_text.push_str("()");
                    if takes {
                        inside.push(main.new_text.clone());
                    }
                }
                main
            });
            if let Some(mut main) = main {
                if let Some(asked) = asked {
                    let mut start = text.position_to_offset(&main.range.start);
                    // Two items that insert the same at the same place (a
                    // name two modules export) could not be told apart
                    // once one is chosen: each later one also rewrites one
                    // more character in front of the word, to the same
                    // text, which makes its edit its own. (ASCII ones: a
                    // character is then a byte however it is counted.)
                    let same = {
                        let count = seen.entry((start, main.new_text.clone())).or_insert(0usize);
                        *count += 1;
                        *count - 1
                    };
                    let line_start = text.line_start_offset(main.range.start.line as usize);
                    let before = text.slice(line_start..start).to_string();
                    if same > 0
                        && same <= before.len()
                        && before.as_bytes()[before.len() - same..].is_ascii()
                    {
                        main.new_text.insert_str(0, &before[before.len() - same..]);
                        main.range.start.character -= same as u32;
                        start -= same;
                    }
                    offered.push(Offered {
                        start,
                        inserted: main.new_text.clone(),
                        item: asked,
                    });
                }
                let edit = if extra.is_empty() {
                    Some(main.clone())
                } else {
                    join_edits(text, main.clone(), extra)
                };
                item.text_edit = Some(lsp::CompletionTextEdit::Edit(edit.unwrap_or(main)));
            }
            item
        })
        .collect();
    (items, inside, offered)
}

/// No more completions than this are listed: the best fits.
const MOST_COMPLETIONS: usize = 300;

/// For a function or method: whether it takes parameters (true when not known).
fn call_parameters(item: &lsp::CompletionItem) -> Option<bool> {
    if !matches!(
        item.kind,
        Some(lsp::CompletionItemKind::FUNCTION | lsp::CompletionItemKind::METHOD)
    ) || item.insert_text_format == Some(lsp::InsertTextFormat::SNIPPET)
    {
        return None;
    }
    // intelephense: "($id)"; rust-analyzer: "fn(&mut self, value: T)"; gopls: "func(a ...any)".
    let signature = item
        .label_details
        .as_ref()
        .and_then(|l| l.detail.as_deref())
        .filter(|d| d.trim_start().starts_with('('))
        .or_else(|| item.detail.as_deref().filter(|d| d.contains('(')));
    let Some(signature) = signature else {
        return Some(true);
    };
    let inner = signature
        .split_once('(')
        .map_or("", |(_, rest)| rest.split(')').next().unwrap_or(""));
    let inner = inner.trim();
    Some(!(inner.is_empty() || matches!(inner, "self" | "&self" | "&mut self" | "mut self")))
}

/// Languages that call with parentheses, where a chosen function gets `()`.
const CALL_PARENS: &[&str] = &[
    "php",
    "javascript",
    "typescript",
    "tsx",
    "jsx",
    "svelte",
    "python",
    "go",
    "rust",
    "java",
    "kotlin",
    "c",
    "cpp",
    "lua",
    "swift",
    "zig",
    "scala",
    "csharp",
];

/// One edit doing what `main` and `extra` do together, if they don't overlap.
fn join_edits(
    text: &Rope,
    main: lsp::TextEdit,
    extra: Vec<lsp::TextEdit>,
) -> Option<lsp::TextEdit> {
    let mut edits: Vec<(usize, usize, String)> = std::iter::once(main)
        .chain(extra)
        .map(|e| {
            (
                text.position_to_offset(&e.range.start),
                text.position_to_offset(&e.range.end),
                e.new_text,
            )
        })
        .collect();
    edits.sort_by_key(|(start, end, _)| (*start, *end));
    if edits.windows(2).any(|pair| pair[0].1 > pair[1].0)
        || edits.iter().any(|(start, end, _)| start > end)
    {
        return None;
    }
    let (first, last) = (edits[0].0, edits[edits.len() - 1].1);
    let mut new_text = String::new();
    for (ix, (_, end, insert)) in edits.iter().enumerate() {
        new_text.push_str(insert);
        if let Some((next, _, _)) = edits.get(ix + 1) {
            new_text.push_str(&text.slice(*end..*next).to_string());
        }
    }
    Some(lsp::TextEdit {
        range: lsp::Range {
            start: text.offset_to_position(first),
            end: text.offset_to_position(last),
        },
        new_text,
    })
}

/// "Import App\Entity\Order" actions: the completions named exactly `name`
/// that bring a `use` line (their additional edits, in server positions).
fn import_actions(name: &str, items: Vec<lsp::CompletionItem>, uri: &Uri) -> Vec<lsp::CodeAction> {
    let mut actions: Vec<lsp::CodeAction> = Vec::new();
    for item in items {
        let Some(edits) = item.additional_text_edits.filter(|e| !e.is_empty()) else {
            continue;
        };
        if item.label != name {
            continue;
        }
        let what = item
            .detail
            .as_deref()
            .and_then(|d| d.strip_prefix("use "))
            .map(str::to_string)
            .or_else(|| {
                item.label_details
                    .and_then(|l| l.description)
                    .map(|d| format!("{name} ({d})"))
            })
            .unwrap_or_else(|| name.to_string());
        let title = format!("Import {what}");
        if actions.iter().any(|a| a.title == title) {
            continue;
        }
        actions.push(lsp::CodeAction {
            title,
            kind: Some(lsp::CodeActionKind::QUICKFIX),
            edit: Some(lsp::WorkspaceEdit {
                changes: Some(HashMap::from([(uri.clone(), edits)])),
                ..Default::default()
            }),
            ..Default::default()
        });
    }
    actions
}

impl DocProvider {
    fn server_actions(
        &self,
        text: &Rope,
        range: std::ops::Range<usize>,
        utf16: bool,
        cx: &mut App,
    ) -> Task<Result<Vec<lsp::CodeAction>>> {
        let range = lsp::Range {
            start: server_position(text, range.start, utf16),
            end: server_position(text, range.end, utf16),
        };
        // The diagnostics on these lines, so the server offers their fixes.
        let diagnostics: Vec<lsp::Diagnostic> = self
            .store
            .upgrade()
            .and_then(|store| store.read(cx).raw_diagnostics.get(&self.path).cloned())
            .unwrap_or_default()
            .into_iter()
            .filter(|d| {
                d.range.start.line <= range.end.line && d.range.end.line >= range.start.line
            })
            .collect();
        let request =
            self.server
                .request::<lsp::request::CodeActionRequest>(lsp::CodeActionParams {
                    text_document: lsp::TextDocumentIdentifier {
                        uri: self.uri.clone(),
                    },
                    range,
                    context: lsp::CodeActionContext {
                        diagnostics,
                        only: None,
                        trigger_kind: Some(lsp::CodeActionTriggerKind::INVOKED),
                    },
                    work_done_progress_params: Default::default(),
                    partial_result_params: Default::default(),
                });
        cx.background_spawn(async move {
            let actions = request.await?.unwrap_or_default();
            Ok(actions
                .into_iter()
                .filter_map(|a| match a {
                    lsp::CodeActionOrCommand::CodeAction(action) => {
                        Some(action).filter(|a| a.disabled.is_none())
                    }
                    lsp::CodeActionOrCommand::Command(command) => Some(lsp::CodeAction {
                        title: command.title.clone(),
                        command: Some(command),
                        ..Default::default()
                    }),
                })
                .collect())
        })
    }
}

impl CompletionProvider for DocProvider {
    fn completions(
        &self,
        text: &Rope,
        offset: usize,
        trigger: CompletionContext,
        _: &mut Window,
        cx: &mut App,
    ) -> Task<Result<CompletionResponse>> {
        // The file's own words where the server has nothing to say.
        let words = Settings::global(cx)
            .word_completion
            .then(|| crate::words::least(&trigger, text, offset, self.comment.as_deref()))
            .flatten();
        if !self.server.is_ready() || self.server.completion_blocked() {
            let text = text.clone();
            return cx.background_spawn(async move {
                let items = words.map(|least| crate::words::items(&text, offset, least));
                Ok(CompletionResponse::Array(items.unwrap_or_default()))
            });
        }
        self.catch_up(text);
        let request = self
            .server
            .request::<lsp::request::Completion>(lsp::CompletionParams {
                text_document_position: self.position(text, offset),
                context: Some(trigger_context(trigger, &self.server.completion_triggers())),
                work_done_progress_params: Default::default(),
                partial_result_params: Default::default(),
            });
        let (text, utf16, parens, calls, offered) = (
            text.clone(),
            self.server.utf16.load(Ordering::SeqCst),
            self.parens,
            self.calls.clone(),
            self.offered.clone(),
        );
        let resolve = self
            .server
            .capabilities()
            .and_then(|c| c.completion_provider)
            .is_some_and(|provider| provider.resolve_provider == Some(true));
        cx.background_spawn(async move {
            let items = match request.await? {
                Some(CompletionResponse::Array(items)) => items,
                Some(CompletionResponse::List(list)) => list.items,
                None => Vec::new(),
            };
            let (items, inside, unresolved) =
                prepare_calls(items, &text, offset, utf16, parens, resolve);
            *calls.lock().unwrap() = inside;
            *offered.lock().unwrap() = unresolved;
            if let (true, Some(least)) = (items.is_empty(), words) {
                return Ok(CompletionResponse::Array(crate::words::items(
                    &text, offset, least,
                )));
            }
            Ok(CompletionResponse::Array(items))
        })
    }

    fn is_completion_trigger(&self, _offset: usize, new_text: &str, _: &mut App) -> bool {
        let Some(last) = new_text.chars().last() else {
            return false;
        };
        last.is_alphanumeric()
            || last == '_'
            || last == '$'
            || self
                .server
                .completion_triggers()
                .iter()
                .any(|t| t.ends_with(last))
    }
}

/// Alt+Enter: the server's quick fixes and refactorings at the cursor or
/// for the selection.
impl CodeActionProvider for DocProvider {
    fn id(&self) -> SharedString {
        self.server.name.clone().into()
    }

    fn code_actions(
        &self,
        state: Entity<EditorState>,
        range: std::ops::Range<usize>,
        _: &mut Window,
        cx: &mut App,
    ) -> Task<Result<Vec<lsp::CodeAction>>> {
        let supported = self
            .server
            .capabilities()
            .and_then(|c| c.code_action_provider)
            .is_some_and(|p| !matches!(p, lsp::CodeActionProviderCapability::Simple(false)));
        if !self.server.is_ready() {
            return Task::ready(Ok(Vec::new()));
        }
        let utf16 = self.server.utf16.load(Ordering::SeqCst);
        let text = state.read(cx).text().clone();
        self.catch_up(&text);
        if let Some(import) = self.qualified_import(&text, range.start, cx) {
            if !supported {
                return Task::ready(Ok(vec![import]));
            }
            // First, then the server's own, which may offer the same.
            let rest = self.server_actions(&text, range, utf16, cx);
            return cx.background_spawn(async move {
                let title = import.title.clone();
                let mut actions = vec![import];
                actions.extend(
                    rest.await
                        .unwrap_or_default()
                        .into_iter()
                        .filter(|a| a.title != title),
                );
                Ok(actions)
            });
        }
        if !supported {
            return self.import_actions(&text, range.start, cx);
        }
        self.server_actions(&text, range, utf16, cx)
    }

    fn perform_code_action(
        &self,
        _: Entity<EditorState>,
        action: lsp::CodeAction,
        _: bool,
        window: &mut Window,
        cx: &mut App,
    ) -> Task<Result<()>> {
        let server = self.server.clone();
        let store = self.store.clone();
        let utf16 = server.utf16.load(Ordering::SeqCst);
        window.spawn(cx, async move |cx| {
            let mut action = action;
            if action.edit.is_none()
                && action.command.is_none()
                && let Ok(resolved) = server
                    .request::<lsp::request::CodeActionResolveRequest>(action.clone())
                    .await
            {
                action = resolved;
            }
            if let Some(edit) = action.edit {
                let result = store.update(cx, |store, cx| store.apply_edit(&edit, utf16, cx))?;
                if let Err(err) = result {
                    _ = cx.update(|window, cx| window.push_notification(err, cx));
                }
            }
            // A command makes the server send its edit back (workspace/applyEdit).
            if let Some(command) = action.command {
                server
                    .request::<lsp::request::ExecuteCommand>(lsp::ExecuteCommandParams {
                        command: command.command,
                        arguments: command.arguments.unwrap_or_default(),
                        work_done_progress_params: Default::default(),
                    })
                    .await?;
            }
            Ok(())
        })
    }
}

impl HoverProvider for DocProvider {
    fn hover(
        &self,
        text: &Rope,
        offset: usize,
        _: &mut Window,
        cx: &mut App,
    ) -> Task<Result<Option<lsp::Hover>>> {
        if !self.server.is_ready() {
            return Task::ready(Ok(None));
        }
        let request = self
            .server
            .request::<lsp::request::HoverRequest>(lsp::HoverParams {
                text_document_position_params: self.position(text, offset),
                work_done_progress_params: Default::default(),
            });
        cx.background_spawn(request)
    }
}

impl DefinitionProvider for DocProvider {
    fn definitions(
        &self,
        text: &Rope,
        offset: usize,
        _: &mut Window,
        cx: &mut App,
    ) -> Task<Result<Vec<lsp::LocationLink>>> {
        if !self.server.is_ready() {
            return Task::ready(Ok(Vec::new()));
        }
        let request =
            self.server
                .request::<lsp::request::GotoDefinition>(lsp::GotoDefinitionParams {
                    text_document_position_params: self.position(text, offset),
                    work_done_progress_params: Default::default(),
                    partial_result_params: Default::default(),
                });
        let origin = text.word_range(offset).map(|r| lsp::Range {
            start: text.offset_to_position(r.start),
            end: text.offset_to_position(r.end),
        });
        cx.background_spawn(async move {
            let links = match request.await? {
                None => Vec::new(),
                Some(lsp::GotoDefinitionResponse::Scalar(location)) => {
                    vec![location_link(location, origin)]
                }
                Some(lsp::GotoDefinitionResponse::Array(locations)) => locations
                    .into_iter()
                    .map(|l| location_link(l, origin))
                    .collect(),
                Some(lsp::GotoDefinitionResponse::Link(links)) => links,
            };
            Ok(links)
        })
    }
}

fn location_link(location: lsp::Location, origin: Option<lsp::Range>) -> lsp::LocationLink {
    lsp::LocationLink {
        origin_selection_range: origin,
        target_uri: location.uri,
        target_range: location.range,
        target_selection_range: location.range,
    }
}

/// A byte offset in `text` as a server position.
fn server_position(text: &Rope, offset: usize, utf16: bool) -> lsp::Position {
    let point = text.offset_to_point(offset);
    let line = text.slice_line(point.row);
    let column = point.column.min(line.len());
    let character = if utf16 {
        line.byte_to_utf16_idx(column)
    } else {
        line.byte_to_char_idx(column)
    };
    lsp::Position::new(point.row as u32, character as u32)
}

/// `edits` as ranged changes against `synced`, the text the server has.
/// `None` when they do not lead from `synced` to `current`, for example
/// after a reload that reported no edits; send the whole text then.
fn ranged_changes(
    synced: &Rope,
    edits: &[(InputEdit, Rope)],
    current: &Rope,
    utf16: bool,
) -> Option<Vec<lsp::TextDocumentContentChangeEvent>> {
    if edits.is_empty() {
        return None;
    }
    let mut before = synced;
    let mut changes = Vec::with_capacity(edits.len());
    for (edit, after) in edits {
        let fits = edit.start_byte <= edit.old_end_byte
            && edit.start_byte <= edit.new_end_byte
            && edit.old_end_byte <= before.len()
            && edit.new_end_byte <= after.len()
            && before.len() - (edit.old_end_byte - edit.start_byte)
                + (edit.new_end_byte - edit.start_byte)
                == after.len();
        if !fits {
            return None;
        }
        changes.push(lsp::TextDocumentContentChangeEvent {
            range: Some(lsp::Range {
                start: server_position(before, edit.start_byte, utf16),
                end: server_position(before, edit.old_end_byte, utf16),
            }),
            range_length: None,
            text: after.slice(edit.start_byte..edit.new_end_byte).to_string(),
        });
        before = after;
    }
    (before.len() == current.len()).then_some(changes)
}

#[cfg(test)]
mod tests {
    use super::{
        Incoming, Server, apply_text_edits, from_server_col, lsp, path_to_uri, ranged_changes,
        shell_glob, to_server_col, uri_to_path,
    };

    #[test]
    fn reads_messages_whatever_the_header_case() {
        let stream = "content-length: 2\r\n\r\n{}Content-Length:8\r\nContent-Type: x\r\n\r\nnot jsonCONTENT-LENGTH : 4\r\n\r\n[1]\n";
        let mut reader = std::io::BufReader::new(stream.as_bytes());
        assert_eq!(
            super::read_message(&mut reader),
            Some(Some(serde_json::json!({})))
        );
        // Not JSON: skipped, and the stream goes on.
        assert_eq!(super::read_message(&mut reader), Some(None));
        assert_eq!(
            super::read_message(&mut reader),
            Some(Some(serde_json::json!([1])))
        );
        assert_eq!(super::read_message(&mut reader), None);
        assert_eq!(super::content_length("Content-Type: 3"), None);
    }

    /// typescript-language-server answers `initialize` with an error when it
    /// finds no TypeScript it can use, and then stays running.
    #[cfg(unix)]
    #[test]
    fn a_server_that_refuses_to_start_is_ended() {
        // Waits for the request's first line, refuses it, and stays.
        let refuse = r#"read -r _; body='{"jsonrpc":"2.0","id":1,"error":{"code":-32603,"message":"no TypeScript"}}'; printf 'Content-Length: %s\r\n\r\n%s' "${#body}" "$body"; exec sleep 600"#;
        let def = crate::languages::ServerDef {
            command: "sh".into(),
            args: vec!["-c".into(), refuse.into()],
            ..Default::default()
        };
        let (server, incoming) =
            Server::spawn(&def, std::path::Path::new("sh"), &std::env::temp_dir()).unwrap();
        let error = smol::block_on(server.initialize(&std::env::temp_dir())).unwrap_err();
        assert!(format!("{error:#}").contains("no TypeScript"), "{error:#}");
        assert!(server.child.lock().unwrap().is_none());
        // The store hears that it ended, as for a server that crashes.
        assert!(matches!(
            smol::block_on(incoming.recv()),
            Ok(Incoming::Exited)
        ));
    }

    #[test]
    fn what_is_said_and_what_is_answered_make_one_list() {
        use super::merged;
        let diagnostic = |line: u32, message: &str| -> lsp::Diagnostic {
            serde_json::from_value(serde_json::json!({
                "range": {"start": {"line": line, "character": 0}, "end": {"line": line, "character": 1}},
                "severity": 1, "message": message,
            }))
            .unwrap()
        };
        let pushed = vec![diagnostic(1, "from a check"), diagnostic(2, "in both")];
        let pulled = vec![diagnostic(2, "in both"), diagnostic(3, "when asked")];
        let lines = |all: Vec<lsp::Diagnostic>| -> Vec<u32> {
            all.iter().map(|d| d.range.start.line).collect()
        };
        assert_eq!(lines(merged(Some(&pushed), Some(&pulled))), [1, 2, 3]);
        assert_eq!(lines(merged(None, Some(&pulled))), [2, 3]);
        assert_eq!(lines(merged(Some(&pushed), None)), [1, 2]);
        assert!(merged(None, None).is_empty());
    }

    #[test]
    fn asks_for_a_files_problems_without_empty_fields() {
        use super::{diagnostic_params, path_to_uri};
        let uri = path_to_uri(std::path::Path::new("/work/a.ts"));
        assert_eq!(
            diagnostic_params(&uri, Some("typescript")),
            serde_json::json!({"identifier": "typescript", "textDocument": {"uri": "file:///work/a.ts"}})
        );
        assert_eq!(
            diagnostic_params(&uri, None),
            serde_json::json!({"textDocument": {"uri": "file:///work/a.ts"}})
        );
        // TypeScript's answer, as its server sends it.
        let answer: lsp::DocumentDiagnosticReportResult = serde_json::from_str(
            r#"{"kind":"full","items":[{"range":{"start":{"line":0,"character":6},"end":{"line":0,"character":7}},"severity":1,"code":2322,"source":"ts","message":"Type 'string' is not assignable to type 'number'."}]}"#,
        )
        .unwrap();
        let lsp::DocumentDiagnosticReportResult::Report(lsp::DocumentDiagnosticReport::Full(
            report,
        )) = answer
        else {
            panic!("not a full report");
        };
        assert_eq!(report.full_document_diagnostic_report.items.len(), 1);
    }

    #[test]
    fn knows_which_renames_a_server_wants_to_hear_of() {
        use super::file_operation_matches;
        let filter = |glob: &str,
                      matches: Option<&str>,
                      ignore_case: bool|
         -> lsp::FileOperationFilter {
            serde_json::from_value(serde_json::json!({
                "scheme": "file",
                "pattern": {"glob": glob, "matches": matches, "options": {"ignoreCase": ignore_case}},
            }))
            .unwrap()
        };
        let path = std::path::Path::new;
        // As typescript-language-server registers them.
        let ts = [
            filter("**/*.{ts,js,jsx,tsx,mjs,mts,cjs,cts}", Some("file"), false),
            filter("**", Some("folder"), false),
        ];
        assert!(file_operation_matches(
            &ts,
            path("/work/web/src/cart.ts"),
            false
        ));
        assert!(!file_operation_matches(
            &ts,
            path("/work/web/style.css"),
            false
        ));
        assert!(file_operation_matches(&ts, path("/work/web/src"), true));
        let rust = [filter("**/*.rs", Some("file"), false)];
        assert!(!file_operation_matches(&rust, path("/work/src"), true));
        assert!(!file_operation_matches(
            &rust,
            path("/work/src/MAIN.RS"),
            false
        ));
        assert!(file_operation_matches(
            &[filter("**/*.rs", None, true)],
            path("/work/src/MAIN.RS"),
            false
        ));
        let other: lsp::FileOperationFilter = serde_json::from_value(serde_json::json!({
            "scheme": "untitled", "pattern": {"glob": "**"},
        }))
        .unwrap();
        assert!(!file_operation_matches(&[other], path("/work/a.ts"), false));
        assert!(!file_operation_matches(
            &[filter("[", None, false)],
            path("/work/a.ts"),
            false
        ));
        assert!(!file_operation_matches(&[], path("/work/a.ts"), false));
    }

    #[test]
    fn tells_servers_of_the_files_they_watch() {
        use super::Watcher;
        let compile = |options: serde_json::Value| Watcher::compile(Some(&options));
        let root = std::path::Path::new("/work");
        let path = std::path::Path::new;
        let (created, changed, deleted) = (
            lsp::FileChangeType::CREATED,
            lsp::FileChangeType::CHANGED,
            lsp::FileChangeType::DELETED,
        );
        // As intelephense and pyright register them.
        let all = compile(serde_json::json!({"watchers": [{"globPattern": "**/*"}]}));
        assert!(all[0].matches(path("/work/src/Order.php"), root, created));
        let config = compile(serde_json::json!({"watchers": [
            {"globPattern": "**/pyrightconfig.json", "kind": 2},
            {"globPattern": "*.toml"},
        ]}));
        assert!(config[0].matches(path("/work/pyrightconfig.json"), root, changed));
        assert!(!config[0].matches(path("/work/pyrightconfig.json"), root, deleted));
        assert!(!config[0].matches(path("/work/app.py"), root, changed));
        // A glob without folders names files in the project's own folder.
        assert!(config[1].matches(path("/work/pyproject.toml"), root, changed));
        assert!(!config[1].matches(path("/work/sub/pyproject.toml"), root, changed));
        // gopls: relative to a folder, with alternatives.
        let go = compile(serde_json::json!({"watchers": [{
            "globPattern": {"baseUri": "file:///work", "pattern": "**/*.{go,mod,sum,work}"},
            "kind": 7,
        }]}));
        assert!(go[0].matches(path("/work/cmd/main.go"), root, deleted));
        assert!(go[0].matches(path("/work/go.mod"), root, created));
        assert!(!go[0].matches(path("/elsewhere/main.go"), root, created));
        assert!(compile(serde_json::json!({"watchers": [{"globPattern": "["}]})).is_empty());
        assert!(Watcher::compile(None).is_empty());
    }

    #[test]
    fn a_servers_refusal_keeps_its_code() {
        use super::{METHOD_NOT_FOUND, ServerError};
        let error = anyhow::Error::new(ServerError::of(&serde_json::json!({
            "code": -32601, "message": "Unhandled method textDocument/diagnostic",
        })));
        assert_eq!(
            format!("{error:#}"),
            "Unhandled method textDocument/diagnostic"
        );
        assert_eq!(
            error.downcast_ref::<ServerError>().map(|e| e.code),
            Some(METHOD_NOT_FOUND)
        );
    }

    #[test]
    fn lists_the_errors_and_warnings_of_the_project() {
        use super::{Problem, problems_of};
        let diagnostic = |line: u32, severity: Option<i32>, message: &str| -> lsp::Diagnostic {
            serde_json::from_value(serde_json::json!({
                "range": {"start": {"line": line, "character": 4}, "end": {"line": line, "character": 9}},
                "severity": severity, "message": message, "source": "rustc",
            }))
            .unwrap()
        };
        let reported = std::collections::HashMap::from([
            (
                std::path::PathBuf::from("/work/src/main.rs"),
                vec![
                    diagnostic(9, Some(2), "unused variable: `x`\nhelp: prefix it"),
                    diagnostic(3, Some(1), "mismatched types"),
                    diagnostic(5, Some(4), "a hint"),
                    diagnostic(1, None, "no severity is an error"),
                ],
            ),
            (
                std::path::PathBuf::from("/work/a.rs"),
                vec![diagnostic(0, Some(1), "first")],
            ),
            (
                std::path::PathBuf::from("/home/me/.cargo/x.rs"),
                vec![diagnostic(0, Some(1), "not ours")],
            ),
        ]);
        let problems = problems_of(&reported, std::path::Path::new("/work"));
        let seen: Vec<(&str, u32, bool, &str)> = problems
            .iter()
            .map(|p| {
                (
                    p.path.to_str().unwrap(),
                    p.line,
                    p.error,
                    p.message.as_str(),
                )
            })
            .collect();
        assert_eq!(
            seen,
            [
                ("/work/a.rs", 0, true, "first · rustc"),
                (
                    "/work/src/main.rs",
                    1,
                    true,
                    "no severity is an error · rustc"
                ),
                ("/work/src/main.rs", 3, true, "mismatched types · rustc"),
                (
                    "/work/src/main.rs",
                    9,
                    false,
                    "unused variable: `x` · rustc"
                ),
            ]
        );
        let _: &Problem = &problems[0];
    }

    #[test]
    fn what_is_said_when_no_server_started() {
        use super::{NoServer, no_server};
        let def = |command: &str, optional: bool| crate::languages::ServerDef {
            command: command.into(),
            optional,
            ..Default::default()
        };
        let (wrapper, own) = (def("typescript-language-server", false), def("tsc", true));
        // Nothing installed.
        assert_eq!(no_server(&[]), NoServer::Missing);
        // Only an older TypeScript, whose `tsc` is no language server: the
        // advice is to install one, not that tsc failed.
        assert_eq!(
            no_server(&[(&own, "could not start: exited")]),
            NoServer::Missing
        );
        assert_eq!(
            no_server(&[(&wrapper, "no TypeScript"), (&own, "exited")]),
            NoServer::Failed {
                command: "typescript-language-server".into(),
                reason: "no TypeScript".into()
            }
        );
        let (first, second) = (def("basedpyright", false), def("pyright", false));
        assert_eq!(
            no_server(&[(&first, "no Python"), (&second, "broken")]),
            NoServer::Failed {
                command: "pyright".into(),
                reason: "basedpyright: no Python; pyright: broken".into()
            }
        );
    }

    /// A stopped server's input closes, so a real server behind a launcher
    /// ends too.
    #[cfg(unix)]
    #[test]
    fn stopping_a_server_closes_its_input() {
        // The launcher starts a second program that reads the same input
        // until it ends, and waits for it: as `tsc` does on Windows.
        let marker = |what: &str| {
            std::env::temp_dir().join(format!("devixar-lsp-test-{}-{what}", std::process::id()))
        };
        let (started, ended) = (marker("started"), marker("ended"));
        let _ = std::fs::remove_file(&started);
        let _ = std::fs::remove_file(&ended);
        let launch = format!(
            "exec 3<&0; (echo 1 > '{}'; cat <&3 >/dev/null; echo 1 > '{}') & wait",
            started.display(),
            ended.display()
        );
        let def = crate::languages::ServerDef {
            command: "sh".into(),
            args: vec!["-c".into(), launch],
            ..Default::default()
        };
        let (server, _incoming) =
            Server::spawn(&def, std::path::Path::new("sh"), &std::env::temp_dir()).unwrap();
        // An editor tab still holds the server, as after a project's servers stop.
        let held_elsewhere = server.clone();
        let appears = |file: &std::path::Path| {
            (0..150).any(|_| {
                std::thread::sleep(std::time::Duration::from_millis(20));
                file.exists()
            })
        };
        assert!(appears(&started), "the launcher did not start its program");
        assert!(!ended.exists());
        server.stop();
        let done = appears(&ended);
        let _ = std::fs::remove_file(&started);
        let _ = std::fs::remove_file(&ended);
        assert!(done, "the program behind the launcher is still running");
        drop(held_elsewhere);
    }

    #[test]
    fn the_bash_server_reads_shell_files_only() {
        assert_eq!(
            shell_glob(["sh", "bash", "zsh", "ksh", "sh"]),
            "**/*@(.sh|.bash|.zsh|.ksh)"
        );
        // Associations are globs; one that is more than an extension is left out.
        assert_eq!(
            shell_glob(["sh", "{a,b}", "", "env.sh"]),
            "**/*@(.sh|.env.sh)"
        );
    }

    /// A project that closes ends its servers even while an editor tab's
    /// providers still hold them.
    #[cfg(unix)]
    #[test]
    fn stopping_a_server_ends_its_process_whoever_holds_it() {
        let def = crate::languages::ServerDef {
            command: "cat".into(),
            ..Default::default()
        };
        let (server, _incoming) =
            Server::spawn(&def, std::path::Path::new("cat"), &std::env::temp_dir()).unwrap();
        let held_elsewhere = server.clone();
        let pid = server.pid().unwrap();
        server.stop();
        assert_eq!(server.pid(), None);
        // Gone, and waited for (a zombie would still answer).
        let ended = std::time::Instant::now() + Duration::from_secs(5);
        while unsafe { libc::kill(pid as i32, 0) } == 0 {
            assert!(std::time::Instant::now() < ended, "{pid} still there");
            std::thread::sleep(Duration::from_millis(10));
        }
        // Stopping twice, as dropping the last holder does, is harmless.
        drop(server);
        drop(held_elsewhere);
    }

    fn text_edit(sl: u32, sc: u32, el: u32, ec: u32, text: &str) -> lsp::TextEdit {
        lsp::TextEdit {
            range: lsp::Range {
                start: lsp::Position::new(sl, sc),
                end: lsp::Position::new(el, ec),
            },
            new_text: text.to_string(),
        }
    }

    #[test]
    fn renames_in_a_closed_file() {
        let text = "<?php\nfunction old_name() {}\nold_name(); // ünï old_name\n";
        // Edits come in any order; later ones must not shift earlier ones.
        let edits = [
            text_edit(2, 0, 2, 8, "new_name"),
            text_edit(1, 9, 1, 17, "new_name"),
            text_edit(2, 19, 2, 27, "new_name"),
        ];
        let out = apply_text_edits(text, &edits, true);
        assert_eq!(
            out,
            "<?php\nfunction new_name() {}\nnew_name(); // ünï new_name\n"
        );
        // UTF-16 against characters only differs past non-BMP text.
        let emoji = "a😀b = 1;\n";
        assert_eq!(
            apply_text_edits(emoji, &[text_edit(0, 3, 0, 4, "c")], true),
            "a😀c = 1;\n"
        );
        assert_eq!(
            apply_text_edits(emoji, &[text_edit(0, 2, 0, 3, "c")], false),
            "a😀c = 1;\n"
        );
        // An insertion at the end of the file.
        assert_eq!(
            apply_text_edits("x", &[text_edit(0, 1, 0, 1, "\n")], true),
            "x\n"
        );
    }
    use gpui_kit::component::input::{InputEdit, Point, Rope, RopeExt as _};
    use serde_json::{Value, json};
    use std::path::Path;
    use std::time::{Duration, Instant};

    /// Replaces `old` with `new` at byte `at`, as the editor reports it.
    fn edit(before: &Rope, at: usize, old: usize, new: &str) -> (InputEdit, Rope) {
        let mut after = before.clone();
        after.replace(at..at + old, new);
        let p = Point::new(0, 0);
        let edit = InputEdit {
            start_byte: at,
            old_end_byte: at + old,
            new_end_byte: at + new.len(),
            start_position: p,
            old_end_position: p,
            new_end_position: p,
        };
        (edit, after)
    }

    /// Applies changes the way a server does, with UTF-16 or char columns.
    fn apply(text: &mut String, changes: &[lsp::TextDocumentContentChangeEvent], utf16: bool) {
        let offset = |text: &str, pos: lsp::Position| -> usize {
            let line_start: usize = text
                .split_inclusive('\n')
                .take(pos.line as usize)
                .map(str::len)
                .sum();
            let line = text[line_start..].split('\n').next().unwrap_or("");
            let mut units = 0;
            for (i, c) in line.char_indices() {
                if units >= pos.character as usize {
                    return line_start + i;
                }
                units += if utf16 { c.len_utf16() } else { 1 };
            }
            line_start + line.len()
        };
        for change in changes {
            let range = change.range.unwrap();
            let (start, end) = (offset(text, range.start), offset(text, range.end));
            text.replace_range(start..end, &change.text);
        }
    }

    #[test]
    fn ranged_changes_replay_to_the_same_text() {
        for utf16 in [true, false] {
            let synced = Rope::from("fn a() {\n    let s = \"😀é\";\n}\n");
            // Insert after the emoji, delete the é, then add a line.
            let at = synced.to_string().find('é').unwrap();
            let e1 = edit(&synced, at, 0, "x");
            let e2 = edit(&e1.1, at + 1, 'é'.len_utf8(), "");
            let end = e2.1.len() - 2;
            let e3 = edit(&e2.1, end, 0, "\n    s.len();");
            let current = e3.1.clone();
            let edits = vec![e1, e2, e3];
            let changes = ranged_changes(&synced, &edits, &current, utf16).unwrap();
            let mut server_text = synced.to_string();
            apply(&mut server_text, &changes, utf16);
            assert_eq!(server_text, current.to_string());
            assert_eq!(
                changes[0].range.unwrap().start.character,
                if utf16 { 15 } else { 14 }
            );
        }
        // Edits that do not start from what the server has: send everything.
        let synced = Rope::from("abc");
        let other = Rope::from("something else");
        let stale = edit(&other, 0, 1, "S");
        assert!(ranged_changes(&synced, std::slice::from_ref(&stale), &stale.1, true).is_none());
        assert!(ranged_changes(&synced, &[], &synced, true).is_none());
    }

    /// Drives a real rust-analyzer through the client: initialize, open a
    /// file, ask for completions until the server has indexed. Needs
    /// `rustup component add rust-analyzer`; run with
    /// `cargo test -- --ignored rust_analyzer`.
    #[test]
    #[ignore = "starts rust-analyzer"]
    fn rust_analyzer_completes_methods() {
        let root = std::env::temp_dir().join(format!(
            "{}-ra-test-{}",
            crate::APP_NAME,
            std::process::id()
        ));
        std::fs::create_dir_all(root.join("src")).unwrap();
        std::fs::write(
            root.join("Cargo.toml"),
            "[package]\nname = \"ratest\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
        )
        .unwrap();
        let opened = "fn main() {\n    let mut names: Vec<String> = Vec::new();\n}\n";
        let text = "fn main() {\n    let mut names: Vec<String> = Vec::new();\n    names.pu\n}\n";
        let file = root.join("src/main.rs");
        std::fs::write(&file, opened).unwrap();

        let def = crate::languages::ServerDef {
            command: "rust-analyzer".into(),
            ..Default::default()
        };
        let program = crate::languages::which(&def.command).expect("rust-analyzer not installed");
        let (server, incoming) = Server::spawn(&def, &program, &root).unwrap();

        // Answer the server's own requests the way LspStore does.
        let responder = std::sync::Arc::downgrade(&server);
        std::thread::spawn(move || {
            while let Ok(message) = smol::block_on(incoming.recv()) {
                let Incoming::Request { id, method, params } = message else {
                    continue;
                };
                let Some(server) = responder.upgrade() else {
                    break;
                };
                let result = if method == "workspace/configuration" {
                    let count = params
                        .get("items")
                        .and_then(Value::as_array)
                        .map_or(0, Vec::len);
                    Value::Array(vec![Value::Null; count])
                } else {
                    Value::Null
                };
                server.respond(id, result);
            }
        });

        let init = smol::block_on(
            server.request::<lsp::request::Initialize>(Server::initialize_params(&root)),
        )
        .unwrap();
        assert!(init.capabilities.completion_provider.is_some());
        let utf16 =
            init.capabilities.position_encoding.as_ref() != Some(&lsp::PositionEncodingKind::UTF32);
        server
            .utf16
            .store(utf16, std::sync::atomic::Ordering::SeqCst);
        *server.capabilities.lock().unwrap() = Some(init.capabilities);
        server
            .send_raw(&json!({"jsonrpc": "2.0", "method": "initialized", "params": {}}))
            .unwrap();
        server
            .ready
            .store(true, std::sync::atomic::Ordering::SeqCst);

        let uri = path_to_uri(&file);
        server.notify::<lsp::notification::DidOpenTextDocument>(lsp::DidOpenTextDocumentParams {
            text_document: lsp::TextDocumentItem {
                uri: uri.clone(),
                language_id: "rust".into(),
                version: 1,
                text: opened.into(),
            },
        });
        // Type the line as the editor would report it: a ranged change.
        assert!(server.incremental_sync());
        let synced = Rope::from(opened);
        let at = opened.rfind('}').unwrap();
        let typed = edit(&synced, at, 0, "    names.pu\n");
        assert_eq!(typed.1.to_string(), text);
        let utf16 = server.utf16.load(std::sync::atomic::Ordering::SeqCst);
        let changes =
            ranged_changes(&synced, std::slice::from_ref(&typed), &typed.1, utf16).unwrap();
        assert!(changes[0].range.is_some());
        server.notify::<lsp::notification::DidChangeTextDocument>(
            lsp::DidChangeTextDocumentParams {
                text_document: lsp::VersionedTextDocumentIdentifier {
                    uri: uri.clone(),
                    version: 2,
                },
                content_changes: changes,
            },
        );
        let params = lsp::CompletionParams {
            text_document_position: lsp::TextDocumentPositionParams {
                text_document: lsp::TextDocumentIdentifier { uri },
                position: lsp::Position {
                    line: 2,
                    character: 12,
                },
            },
            work_done_progress_params: Default::default(),
            partial_result_params: Default::default(),
            context: None,
        };

        let deadline = Instant::now() + Duration::from_secs(120);
        let labels = loop {
            let result = smol::block_on(server.request::<lsp::request::Completion>(params.clone()));
            let items = match result {
                Ok(Some(lsp::CompletionResponse::Array(items))) => items,
                Ok(Some(lsp::CompletionResponse::List(list))) => list.items,
                _ => Vec::new(),
            };
            let labels: Vec<String> = items.into_iter().map(|i| i.label).collect();
            if labels.iter().any(|l| l.starts_with("push")) || Instant::now() > deadline {
                break labels;
            }
            std::thread::sleep(Duration::from_millis(500));
        };
        assert!(
            labels.iter().any(|l| l.starts_with("push")),
            "no `push` in {labels:?}"
        );

        // Find Usages and Rename of `names`, as the editor asks for them.
        let at_names = lsp::TextDocumentPositionParams {
            text_document: lsp::TextDocumentIdentifier {
                uri: path_to_uri(&file),
            },
            position: lsp::Position {
                line: 1,
                character: 14,
            },
        };
        let references = smol::block_on(server.request::<lsp::request::References>(
            lsp::ReferenceParams {
                text_document_position: at_names.clone(),
                work_done_progress_params: Default::default(),
                partial_result_params: Default::default(),
                context: lsp::ReferenceContext {
                    include_declaration: false,
                },
            },
        ))
        .unwrap()
        .unwrap_or_default();
        assert!(
            references.iter().any(|r| r.range.start.line == 2),
            "{references:?}"
        );
        let edit = smol::block_on(server.request::<lsp::request::Rename>(lsp::RenameParams {
            text_document_position: at_names,
            new_name: "people".into(),
            work_done_progress_params: Default::default(),
        }))
        .unwrap()
        .expect("no rename edit");
        let edits = super::edits_for(&edit, &path_to_uri(&file));
        let renamed = apply_text_edits(text, &edits, utf16);
        drop(server);
        let _ = std::fs::remove_dir_all(&root);
        assert_eq!(
            renamed,
            "fn main() {\n    let mut people: Vec<String> = Vec::new();\n    people.pu\n}\n"
        );
    }

    #[test]
    fn windows_paths_are_uris_as_servers_write_them() {
        use super::{path_text, uri_text};
        let both = |path: &str, uri: &str| {
            assert_eq!(uri_text(path, true), uri, "{path}");
            assert_eq!(
                path_text(uri, true).as_deref(),
                Some(path.trim_start_matches(r"\\?\")),
                "{uri}"
            );
        };
        both(
            r"C:\Users\me\my app\a.rs",
            "file:///C:/Users/me/my%20app/a.rs",
        );
        both(r"\\server\share\a.rs", "file://server/share/a.rs");
        // A canonical path's verbatim prefix is left out.
        assert_eq!(uri_text(r"\\?\C:\a\b.rs", true), "file:///C:/a/b.rs");
        assert_eq!(
            uri_text(r"\\?\UNC\server\share\a", true),
            "file://server/share/a"
        );
        // As servers write it: a small drive letter, the colon escaped.
        assert_eq!(
            path_text("file:///c%3A/a/b.rs", true).as_deref(),
            Some(r"C:\a\b.rs")
        );
        // Elsewhere nothing of this.
        assert_eq!(uri_text("/C:/a", false), "file:///C%3A/a");
        assert_eq!(path_text("file:///C:/a", false).as_deref(), Some("/C:/a"));
    }

    #[test]
    fn uri_roundtrip() {
        let path = Path::new("/home/u/my project/ü.rs");
        let uri = path_to_uri(path);
        assert_eq!(uri.as_str(), "file:///home/u/my%20project/%C3%BC.rs");
        assert_eq!(uri_to_path(&uri).unwrap(), path);
    }

    #[test]
    fn utf16_columns() {
        let line = "a😀b";
        assert_eq!(to_server_col(line, 2, true), 3);
        assert_eq!(from_server_col(line, 3, true), 2);
        assert_eq!(to_server_col(line, 2, false), 2);
    }
}

#[cfg(test)]
mod completion_tests {
    use super::{
        Offered, changed_span, import_actions, lsp, path_to_uri, picked, prepare_calls,
        prepare_completions, shifted, trigger_context, word_around,
    };
    use gpui_kit::component::input::{Rope, RopeExt as _};
    use lsp_types::{CompletionContext, CompletionTriggerKind};
    use std::path::Path;

    fn pos(line: u32, character: u32) -> lsp::Position {
        lsp::Position { line, character }
    }

    /// The text after the editor applies an item's main edit, as it does.
    fn accept(text: &str, item: &lsp::CompletionItem) -> String {
        let Some(lsp::CompletionTextEdit::Edit(edit)) = &item.text_edit else {
            panic!("no edit: {item:?}")
        };
        let rope = Rope::from(text);
        let (start, end) = (
            rope.position_to_offset(&edit.range.start),
            rope.position_to_offset(&edit.range.end),
        );
        format!("{}{}{}", &text[..start], edit.new_text, &text[end..])
    }

    /// intelephense's item for `Order`, typed as `Ord` in a file without a namespace.
    fn order_item() -> lsp::CompletionItem {
        lsp::CompletionItem {
            label: "Order".into(),
            detail: Some("use App\\Entity\\Order".into()),
            text_edit: Some(lsp::CompletionTextEdit::Edit(lsp::TextEdit {
                range: lsp::Range {
                    start: pos(2, 9),
                    end: pos(2, 12),
                },
                new_text: "Order".into(),
            })),
            additional_text_edits: Some(vec![lsp::TextEdit {
                range: lsp::Range {
                    start: pos(0, 5),
                    end: pos(2, 0),
                },
                new_text: "\n\nuse App\\Entity\\Order;\n\n".into(),
            }]),
            ..Default::default()
        }
    }

    #[test]
    fn a_completion_brings_its_use_line() {
        let text = "<?php\n\n$order = Ord";
        let items = prepare_completions(vec![order_item()], &Rope::from(text), text.len(), true);
        assert_eq!(
            accept(text, &items[0]),
            "<?php\n\nuse App\\Entity\\Order;\n\n$order = Order"
        );
        assert!(items[0].additional_text_edits.is_none());
    }

    #[test]
    fn insert_text_replaces_the_word_typed() {
        let text = "<?php\n$x = str";
        let item = lsp::CompletionItem {
            label: "strlen".into(),
            insert_text: Some("strlen".into()),
            ..Default::default()
        };
        let items = prepare_completions(vec![item], &Rope::from(text), text.len(), true);
        assert_eq!(accept(text, &items[0]), "<?php\n$x = strlen");
        // A label alone is left to the editor, which replaces the word itself.
        let plain = lsp::CompletionItem {
            label: "strlen".into(),
            ..Default::default()
        };
        assert!(
            prepare_completions(vec![plain], &Rope::from(text), text.len(), true)[0]
                .text_edit
                .is_none()
        );
    }

    #[test]
    fn server_columns_become_characters() {
        // "🎉" is one character and two UTF-16 units: `Ord` is at characters
        // 10 to 13, server columns 11 to 14.
        let text = "$a = '🎉'; Ord";
        let rope = Rope::from(text);
        let item = lsp::CompletionItem {
            label: "Order".into(),
            text_edit: Some(lsp::CompletionTextEdit::Edit(lsp::TextEdit {
                range: lsp::Range {
                    start: pos(0, 11),
                    end: pos(0, 14),
                },
                new_text: "Order".into(),
            })),
            ..Default::default()
        };
        let items = prepare_completions(vec![item], &rope, text.len(), true);
        assert_eq!(accept(text, &items[0]), "$a = '🎉'; Order");
    }

    /// A name the server offers without its import, as rust-analyzer and
    /// TypeScript's server do when they may be asked about the item again.
    fn unimported(label: &str, source: &str) -> lsp::CompletionItem {
        lsp::CompletionItem {
            label: label.into(),
            kind: Some(lsp::CompletionItemKind::STRUCT),
            data: Some(serde_json::json!({ "source": source })),
            ..Default::default()
        }
    }

    fn named(label: &str, sort: &str) -> lsp::CompletionItem {
        lsp::CompletionItem {
            label: label.into(),
            sort_text: Some(sort.into()),
            ..Default::default()
        }
    }

    fn labels(items: &[lsp::CompletionItem]) -> Vec<&str> {
        items.iter().map(|item| item.label.as_str()).collect()
    }

    #[test]
    fn keeps_what_fits_the_best_fits_first() {
        // TypeScript's server sends every name there is, in no order.
        let items = vec![
            named("PictureInPictureWindow", "16"),
            named("TaskController", "16"),
            named("basketCount", "16"),
            named("Basket", "16"),
            named("emptyBasket", "16"),
            named("bask", "11"),
        ];
        let text = "const n = bask";
        let kept = prepare_completions(items, &Rope::from(text), text.len(), true);
        assert_eq!(
            labels(&kept),
            ["bask", "Basket", "basketCount", "emptyBasket"]
        );
        // pyright after `os.pa`: beginnings first, then the server's order.
        let items = vec![
            named("__package__", "14.9999.__package__"),
            named("defpath", "12.9999.defpath"),
            named("pathsep", "12.9999.pathsep"),
            named("path", "12.9999.path"),
            named("pardir", "12.9999.pardir"),
            named("getpid", "12.9999.getpid"),
        ];
        let text = "os.pa";
        let kept = prepare_completions(items.clone(), &Rope::from(text), text.len(), true);
        assert_eq!(
            labels(&kept),
            ["pardir", "path", "pathsep", "__package__", "defpath"]
        );
        // Nothing typed yet: all of them, in the order the server wants.
        let kept = prepare_completions(items, &Rope::from("os."), 3, true);
        assert_eq!(kept.len(), 6);
        assert_eq!(kept[0].label, "defpath");
        // What is typed is measured from where the item's own edit begins.
        let text = "$x = \\App\\Ent";
        let qualified = |label: &str| lsp::CompletionItem {
            text_edit: Some(lsp::CompletionTextEdit::Edit(lsp::TextEdit {
                range: lsp::Range::new(pos(0, 10), pos(0, 13)),
                new_text: label.into(),
            })),
            ..named(label, label)
        };
        let items = vec![qualified("Entity\\OrderItem"), qualified("Entity\\Order")];
        let kept = prepare_completions(items, &Rope::from(text), text.len(), true);
        assert_eq!(labels(&kept), ["Entity\\Order", "Entity\\OrderItem"]);
        // A server that names things its own way where more than a name
        // is typed is not second-guessed...
        let whole = |label: &str| lsp::CompletionItem {
            text_edit: Some(lsp::CompletionTextEdit::Edit(lsp::TextEdit {
                range: lsp::Range::new(pos(0, 5), pos(0, 13)),
                new_text: label.into(),
            })),
            ..named(label, label)
        };
        let kept = prepare_completions(
            vec![whole("Order"), whole("OrderItem")],
            &Rope::from(text),
            text.len(),
            true,
        );
        assert_eq!(kept.len(), 2);
        // ...but a name that nothing fits has no completions.
        let text = "const n = xyzq";
        let items = vec![named("basketCount", "16"), named("Basket", "16")];
        assert!(prepare_completions(items, &Rope::from(text), text.len(), true).is_empty());
    }

    #[test]
    fn remembers_what_is_offered_without_its_import() {
        let text = "fn main() {\n    let m = HashM\n}";
        let cursor = text.find("HashM").unwrap() + 5;
        let rope = Rope::from(text);
        let with_edit = lsp::CompletionItem {
            text_edit: Some(lsp::CompletionTextEdit::Edit(lsp::TextEdit {
                range: lsp::Range::new(pos(1, 12), pos(1, 17)),
                new_text: "HashMap".into(),
            })),
            ..unimported("HashMap", "std::collections")
        };
        let inline = lsp::CompletionItem {
            additional_text_edits: Some(vec![lsp::TextEdit {
                range: lsp::Range::new(pos(0, 0), pos(0, 0)),
                new_text: "use std::collections::HashSet;\n".into(),
            }]),
            ..unimported("HashSet", "std::collections")
        };
        let items = vec![with_edit, unimported("HashMapExt", "ext"), inline];
        // A server that cannot be asked again: nothing to remember.
        let (_, _, offered) = prepare_calls(items.clone(), &rope, cursor, true, false, false);
        assert!(offered.is_empty());
        let (prepared, _, offered) = prepare_calls(items, &rope, cursor, true, false, true);
        let start = text.find("HashM").unwrap();
        // With its own edit, with only a label, and not the one whose
        // import came along.
        let known: Vec<(usize, &str)> = offered
            .iter()
            .map(|o| (o.start, o.inserted.as_str()))
            .collect();
        assert_eq!(known, [(start, "HashMap"), (start, "HashMapExt")]);
        // The item is kept as the server sent it.
        assert!(offered[1].item.text_edit.is_none() && offered[1].item.data.is_some());
        assert_eq!(
            accept(text, &prepared[1]),
            "fn main() {\n    let m = HashMapExt\n}"
        );
        assert_eq!(picked(&offered, start, "HashMap"), Some(0));
        assert_eq!(picked(&offered, start, "HashMapExt"), Some(1));
        assert_eq!(picked(&offered, start + 1, "HashMap"), None);
        assert_eq!(picked(&offered, start, "HashM"), None);
    }

    #[test]
    fn tells_apart_a_name_two_modules_export() {
        let text = "const x = tot";
        let rope = Rope::from(text);
        let items = vec![
            unimported("total", "./cart"),
            unimported("total", "./basket"),
            unimported("total", "./till"),
        ];
        let (prepared, _, offered) = prepare_calls(items, &rope, text.len(), true, false, true);
        // Whichever is chosen, the text is the same...
        for item in &prepared {
            assert_eq!(accept(text, item), "const x = total");
        }
        // ...but each edit is its own, so the choice is known.
        let start = text.find("tot").unwrap();
        let chosen: Vec<Option<usize>> = [
            (start, "total"),
            (start - 1, " total"),
            (start - 2, "= total"),
        ]
        .iter()
        .map(|(start, inserted)| picked(&offered, *start, inserted))
        .collect();
        assert_eq!(chosen, [Some(0), Some(1), Some(2)]);
        let sources: Vec<&str> = offered
            .iter()
            .map(|o| o.item.data.as_ref().unwrap()["source"].as_str().unwrap())
            .collect();
        assert_eq!(sources, ["./cart", "./basket", "./till"]);
        // No room in front of the word: the two stay alike and neither is
        // taken for chosen.
        let rope = Rope::from("tot");
        let items = vec![
            unimported("total", "./cart"),
            unimported("total", "./basket"),
        ];
        let (_, _, offered) = prepare_calls(items, &rope, 3, true, false, true);
        assert_eq!(picked(&offered, 0, "total"), None);
        // `$` in front of the word belongs to a name that begins with it.
        let rope = Rope::from("x = $fo");
        let (prepared, _, offered) = prepare_calls(
            vec![unimported("$foo", "./jq")],
            &rope,
            7,
            true,
            false,
            true,
        );
        assert_eq!(accept("x = $fo", &prepared[0]), "x = $foo");
        assert_eq!(
            (offered[0].start, offered[0].inserted.as_str()),
            (4, "$foo")
        );
    }

    #[test]
    fn the_caret_moves_with_what_is_added_above_it() {
        // An import line at the top, 20 bytes long.
        assert_eq!(shifted(50, &[(0..0, 20)]), 70);
        // A replaced span before the caret, and one after it.
        assert_eq!(shifted(50, &[(10..14, 1), (60..60, 9)]), 47);
        assert_eq!(shifted(5, &[(5..5, 3)]), 8);
        assert_eq!(shifted(5, &[]), 5);
        let _ = Offered {
            start: 0,
            inserted: String::new(),
            item: Default::default(),
        };
    }

    #[test]
    fn functions_get_parentheses() {
        let method = |label: &str, params: &str, kind| lsp::CompletionItem {
            label: label.into(),
            kind: Some(kind),
            label_details: Some(lsp::CompletionItemLabelDetails {
                detail: Some(params.into()),
                description: None,
            }),
            text_edit: Some(lsp::CompletionTextEdit::Edit(lsp::TextEdit {
                range: lsp::Range {
                    start: pos(0, 12),
                    end: pos(0, 14),
                },
                new_text: label.into(),
            })),
            ..Default::default()
        };
        let items = vec![
            method("load", "($id)", lsp::CompletionItemKind::METHOD),
            method("save", "()", lsp::CompletionItemKind::METHOD),
            method("total", "", lsp::CompletionItemKind::PROPERTY),
        ];
        let text = "$o = Order::";
        let (prepared, inside, _) = prepare_calls(
            items.clone(),
            &Rope::from(text),
            text.len(),
            true,
            true,
            false,
        );
        let new_texts: Vec<String> = prepared
            .iter()
            .map(|i| match &i.text_edit {
                Some(lsp::CompletionTextEdit::Edit(e)) => e.new_text.clone(),
                _ => String::new(),
            })
            .collect();
        assert_eq!(new_texts, ["load()", "save()", "total"]);
        assert_eq!(
            inside,
            ["load()"],
            "the caret goes inside only where there are parameters"
        );
        // Not where parentheses follow already, nor in languages without them.
        let followed = "$o = Order::lo($id)";
        let (prepared, inside, _) =
            prepare_calls(items.clone(), &Rope::from(followed), 14, true, true, false);
        assert!(
            matches!(&prepared[0].text_edit, Some(lsp::CompletionTextEdit::Edit(e)) if e.new_text == "load")
                && inside.is_empty()
        );
        let (prepared, _, _) =
            prepare_calls(items, &Rope::from(text), text.len(), true, false, false);
        assert!(
            matches!(&prepared[0].text_edit, Some(lsp::CompletionTextEdit::Edit(e)) if e.new_text == "load")
        );
        // rust-analyzer's detail: a method taking only self is called with `()` and the caret after.
        let rust = lsp::CompletionItem {
            label: "len".into(),
            kind: Some(lsp::CompletionItemKind::METHOD),
            detail: Some("fn(&self) -> usize".into()),
            insert_text: Some("len".into()),
            ..Default::default()
        };
        assert_eq!(super::call_parameters(&rust), Some(false));
    }

    #[test]
    fn the_changed_span_turns_old_into_new() {
        let apply = |old: &str, new: &str, utf16: bool| {
            let change = changed_span(&Rope::from(old), &Rope::from(new), utf16);
            super::apply_text_edits(
                old,
                &[lsp::TextEdit {
                    range: change.range.unwrap(),
                    new_text: change.text.clone(),
                }],
                utf16,
            )
        };
        for (old, new) in [
            ("$order = ", "$order = O"),
            ("$order = O", "$order = Or"),
            ("aa", "aaa"),
            ("abc\ndef", "abc\nXdef"),
            ("line 1\nline 2\nline 3", "line 1\nline 3"),
            ("x = '🎉';", "x = '🎉🎉';"),
            ("same", "same"),
            ("", "<?php\n"),
            ("<?php\n", ""),
        ] {
            assert_eq!(apply(old, new, true), new, "{old:?} -> {new:?}");
            assert_eq!(apply(old, new, false), new, "{old:?} -> {new:?}");
        }
        let change = changed_span(&Rope::from("$order = O"), &Rope::from("$order = Or"), true);
        assert_eq!(
            (change.range.unwrap().start, change.text.as_str()),
            (pos(0, 10), "r")
        );
    }

    #[test]
    fn typed_words_are_not_trigger_characters() {
        let triggers = vec!["$".to_string(), ">".to_string()];
        let typed = |t: &str| CompletionContext {
            trigger_kind: CompletionTriggerKind::TRIGGER_CHARACTER,
            trigger_character: Some(t.into()),
        };
        assert_eq!(
            trigger_context(typed("Ord"), &triggers).trigger_kind,
            CompletionTriggerKind::INVOKED
        );
        assert_eq!(
            trigger_context(typed("Ord"), &triggers).trigger_character,
            None
        );
        let arrow = trigger_context(typed("$order->"), &triggers);
        assert_eq!(
            (arrow.trigger_kind, arrow.trigger_character.as_deref()),
            (CompletionTriggerKind::TRIGGER_CHARACTER, Some(">"))
        );
    }

    #[test]
    fn words_around_the_cursor() {
        let rope = Rope::from("<?php\n$o = new Order();");
        let at = "<?php\n$o = new Ord".len();
        let word = word_around(&rope, at).unwrap();
        assert_eq!(rope.slice(word).to_string(), "Order");
        assert!(word_around(&rope, "<?php\n$o = ".len() - 1).is_none());
    }

    #[test]
    fn imports_come_from_completions_of_the_name() {
        let uri = path_to_uri(Path::new("/p/test.php"));
        let other = lsp::CompletionItem {
            label: "OrderItem".into(),
            ..order_item()
        };
        let actions = import_actions("Order", vec![order_item(), other, order_item()], &uri);
        assert_eq!(actions.len(), 1, "one per class, only the name itself");
        assert_eq!(actions[0].title, "Import App\\Entity\\Order");
        let edits = &actions[0].edit.as_ref().unwrap().changes.as_ref().unwrap()[&uri];
        assert!(edits[0].new_text.contains("use App\\Entity\\Order;"));
    }
}

#[cfg(test)]
mod intelephense_tests {
    use super::{Incoming, Server, import_actions, lsp, path_to_uri, prepare_completions};
    use gpui_kit::component::input::{Rope, RopeExt as _};
    use serde_json::{Value, json};
    use std::sync::atomic::Ordering;
    use std::time::{Duration, Instant};

    #[test]
    #[ignore = "starts intelephense"]
    fn intelephense_completes_and_imports_classes() {
        let root = std::env::temp_dir().join(format!(
            "{}-php-test-{}",
            crate::APP_NAME,
            std::process::id()
        ));
        std::fs::create_dir_all(root.join("src/Entity")).unwrap();
        std::fs::write(
            root.join("src/Entity/Order.php"),
            "<?php\n\nnamespace App\\Entity;\n\nclass Order\n{\n    public static function load(int $id): ?static\n    {\n        return null;\n    }\n}\n",
        )
        .unwrap();
        let opened = "<?php\n\n$order = ";
        let file = root.join("test.php");
        std::fs::write(&file, opened).unwrap();

        let def = crate::languages::Languages::builtin()
            .get("php")
            .and_then(|php| {
                php.servers
                    .iter()
                    .find(|s| s.command == "intelephense")
                    .cloned()
            })
            .expect("intelephense in languages.toml");
        assert!(def.wait_for_index);
        let program = crate::languages::which(&def.command).expect("intelephense not installed");
        let (server, incoming) = Server::spawn(&def, &program, &root).unwrap();
        // Answer as LspStore does, indexing included.
        let responder = std::sync::Arc::downgrade(&server);
        std::thread::spawn(move || {
            while let Ok(message) = smol::block_on(incoming.recv()) {
                let Some(server) = responder.upgrade() else {
                    break;
                };
                match message {
                    Incoming::Request { id, method, params } => {
                        let result = match method.as_str() {
                            "workspace/configuration" => {
                                let count = params
                                    .get("items")
                                    .and_then(Value::as_array)
                                    .map_or(0, Vec::len);
                                Value::Array(vec![Value::Null; count])
                            }
                            "window/workDoneProgress/create" => {
                                server.indexing.store(true, Ordering::SeqCst);
                                Value::Null
                            }
                            _ => Value::Null,
                        };
                        server.respond(id, result);
                    }
                    Incoming::Notification { method, params } if method == "$/progress" => {
                        let kind = params
                            .get("value")
                            .and_then(|v| v.get("kind"))
                            .and_then(Value::as_str);
                        server.indexing.store(kind != Some("end"), Ordering::SeqCst);
                    }
                    _ => {}
                }
            }
        });
        let init = smol::block_on(
            server.request::<lsp::request::Initialize>(Server::initialize_params(&root)),
        )
        .unwrap();
        *server.capabilities.lock().unwrap() = Some(init.capabilities);
        server
            .send_raw(&json!({"jsonrpc": "2.0", "method": "initialized", "params": {}}))
            .unwrap();
        server.ready.store(true, Ordering::SeqCst);
        let uri = path_to_uri(&file);
        server.notify::<lsp::notification::DidOpenTextDocument>(lsp::DidOpenTextDocumentParams {
            text_document: lsp::TextDocumentItem {
                uri: uri.clone(),
                language_id: "php".into(),
                version: 1,
                text: opened.into(),
            },
        });
        let mut sent = super::SentText {
            version: 1,
            text: Rope::from(opened),
            ahead: false,
        };

        // As the editor does: no completion while the first indexing runs.
        let deadline = Instant::now() + Duration::from_secs(60);
        std::thread::sleep(Duration::from_millis(300));
        while server.completion_blocked() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(100));
        }
        assert!(
            !server.completion_blocked(),
            "intelephense never finished indexing"
        );
        let complete = |line: u32, character: u32| {
            let response = smol::block_on(server.request::<lsp::request::Completion>(
                lsp::CompletionParams {
                    text_document_position: lsp::TextDocumentPositionParams {
                        text_document: lsp::TextDocumentIdentifier { uri: uri.clone() },
                        position: lsp::Position { line, character },
                    },
                    context: Some(lsp::CompletionContext {
                        trigger_kind: lsp::CompletionTriggerKind::INVOKED,
                        trigger_character: None,
                    }),
                    work_done_progress_params: Default::default(),
                    partial_result_params: Default::default(),
                },
            ));
            match response {
                Ok(Some(lsp::CompletionResponse::Array(items))) => items,
                Ok(Some(lsp::CompletionResponse::List(list))) => list.items,
                _ => Vec::new(),
            }
        };
        // Typed a letter at a time, each completion asked for before the
        // store hears of the letter: the provider sends it first.
        let mut text = opened.to_string();
        for letter in ["O", "r", "d"] {
            text.push_str(letter);
            let rope = Rope::from(text.as_str());
            sent.send(&server, &uri, &rope, &[]);
            let items = prepare_completions(
                complete(2, text.lines().last().unwrap().len() as u32),
                &rope,
                text.len(),
                true,
            );
            let accept = |item: &lsp::CompletionItem| {
                let Some(lsp::CompletionTextEdit::Edit(edit)) = &item.text_edit else {
                    return None;
                };
                let (start, end) = (
                    rope.position_to_offset(&edit.range.start),
                    rope.position_to_offset(&edit.range.end),
                );
                Some(format!(
                    "{}{}{}",
                    &text[..start],
                    edit.new_text,
                    &text[end..]
                ))
            };
            // What was typed is replaced, never left in front: no "OOrder".
            for item in &items {
                if let Some(accepted) = accept(item) {
                    let line = accepted.lines().last().unwrap_or_default();
                    assert!(
                        !line.starts_with(&format!("$order = O{}", &item.label[..1]))
                            || item.label.starts_with("OO"),
                        "{line} for {}",
                        item.label
                    );
                }
            }
            match items.iter().find(|i| i.label == "Order") {
                Some(order) => {
                    let accepted = accept(order).expect("an edit");
                    assert!(
                        accepted.contains("use App\\Entity\\Order;")
                            && accepted.ends_with("$order = Order"),
                        "{accepted}"
                    );
                }
                // intelephense lists 100 at most: with "O", PHP's own classes come first.
                None => assert_ne!(letter, "d", "no Order completion after {text:?}"),
            }
        }

        // Alt+Enter on a class typed in full.
        let typed = "<?php\n\n$order = new Order();\n";
        sent.send(&server, &uri, &Rope::from(typed), &[]);
        let actions = import_actions("Order", complete(2, 18), &uri);
        assert!(
            actions
                .iter()
                .any(|a| a.title == "Import App\\Entity\\Order"),
            "{:?}",
            actions.iter().map(|a| &a.title).collect::<Vec<_>>()
        );
        _ = std::fs::remove_dir_all(&root);
    }
}
