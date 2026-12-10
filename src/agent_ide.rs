//! Claude Code's connection to the editor (its `/ide`): Claude Code running
//! in Devixar's terminal shows its edits here as diffs to accept or reject,
//! opens files, and reads the selection and the errors the language servers
//! report.
//!
//! Each project window listens on a WebSocket on this computer (127.0.0.1,
//! a port of the system's choosing) and says so in
//! `~/.claude/ide/<port>.lock`, with a random token Claude Code must send
//! back. The window's terminals carry the port in `CLAUDE_CODE_SSE_PORT`, so
//! Claude Code started there finds its own window. Messages are MCP's
//! JSON-RPC: Claude Code calls the editor's tools (`openDiff`, `openFile`,
//! `getDiagnostics`, …) and is told where the selection is.
//!
//! Anthropic does not publish this protocol: it is the one Claude Code's
//! VS Code and JetBrains plugins speak, as the open-source Neovim plugin
//! documents it. So the answers keep to what those plugins answer.
//!
//! Gemini CLI's connection, the same idea over HTTP, is in [`gemini`].

pub mod gemini;

use std::io::{ErrorKind, Write as _};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use tungstenite::Message;
use tungstenite::handshake::server::{ErrorResponse, Request, Response};

/// How Devixar is named in Claude Code's `/ide` list.
pub const IDE_NAME: &str = "Devixar";

/// The header Claude Code sends the lock file's token in.
const AUTH_HEADER: &str = "x-claude-code-ide-authorization";

/// The WebSocket subprotocol Claude Code asks for. It drops a handshake
/// that does not name it back ("Missing client protocol"), and a client
/// that asks for none must not be given one, so it is answered only when
/// asked for.
const SUBPROTOCOL: &str = "mcp";
const SUBPROTOCOL_HEADER: &str = "sec-websocket-protocol";

/// The MCP version answered when Claude Code asks for none.
const PROTOCOL_VERSION: &str = "2024-11-05";

/// How long a connection waits for a message before it looks for answers to
/// send: the latency of an answer, at most.
const POLL: Duration = Duration::from_millis(25);

/// A ping keeps the connection from looking idle.
const PING_EVERY: Duration = Duration::from_secs(30);

/// The coding agents that connect to a window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Agent {
    Claude,
    Gemini,
}

impl Agent {
    pub fn name(self) -> &'static str {
        match self {
            Agent::Claude => "Claude Code",
            Agent::Gemini => "Gemini CLI",
        }
    }
}

/// What reaches the window from a coding agent.
pub enum Incoming {
    /// An agent connected.
    Connected,
    /// The agent whose calls carry this number left.
    Disconnected(u64),
    Call(Call),
}

/// The number of the next agent to connect: unique among all of Devixar's
/// connections, so a window tells its agents apart by it alone.
fn next_client() -> u64 {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

/// A tool an agent calls, for the window to answer through `reply`.
pub struct Call {
    pub client: u64,
    pub tool: String,
    pub args: Value,
    pub reply: Reply,
}

/// Where the answer to one call goes: back over the connection it came on.
/// Answered once; a reply dropped unanswered leaves the agent waiting, so
/// every path answers.
pub struct Reply {
    id: Value,
    out: mpsc::Sender<String>,
}

impl Reply {
    /// A tool's result: `texts` as its content, one text block each.
    pub fn texts(self, texts: &[&str]) {
        let content: Vec<Value> = texts
            .iter()
            .map(|text| json!({ "type": "text", "text": text }))
            .collect();
        self.result(json!({ "content": content }));
    }

    /// A tool's result that is JSON, as text, as the plugins answer.
    pub fn json(self, value: &Value) {
        self.texts(&[&value.to_string()]);
    }

    /// The call failed: `message` says why.
    pub fn error(self, message: &str) {
        send(
            &self.out,
            json!({
                "jsonrpc": "2.0",
                "id": self.id,
                "error": { "code": -32000, "message": message },
            }),
        );
    }

    fn result(self, result: Value) {
        send(
            &self.out,
            json!({ "jsonrpc": "2.0", "id": self.id, "result": result }),
        );
    }
}

fn send(out: &mpsc::Sender<String>, message: Value) {
    // The connection may be gone: then nobody waits for this.
    _ = out.send(message.to_string());
}

/// The tools Claude Code may call, as `tools/list` describes them.
fn tools() -> Value {
    let path = |what: &str| json!({ "type": "string", "description": what });
    let tool = |name: &str, description: &str, properties: Value, required: &[&str]| {
        json!({
            "name": name,
            "description": description,
            "inputSchema": {
                "type": "object",
                "properties": properties,
                "required": required,
                "additionalProperties": false,
            },
        })
    };
    json!([
        tool(
            "openFile",
            "Opens a file in the editor, optionally selecting text in it.",
            json!({
                "filePath": path("Path of the file to open"),
                "preview": { "type": "boolean" },
                "startText": { "type": "string", "description": "Text the selection starts at" },
                "endText": { "type": "string", "description": "Text the selection ends with" },
                "selectToEndOfLine": { "type": "boolean" },
                "makeFrontmost": { "type": "boolean" },
            }),
            &["filePath"],
        ),
        tool(
            "openDiff",
            "Shows proposed changes to a file as a diff, and waits for the user to accept or reject them.",
            json!({
                "old_file_path": path("The file as it is"),
                "new_file_path": path("The file the changes are for"),
                "new_file_contents": { "type": "string", "description": "The file's proposed text" },
                "tab_name": { "type": "string", "description": "Names this diff for close_tab" },
            }),
            &[
                "old_file_path",
                "new_file_path",
                "new_file_contents",
                "tab_name"
            ],
        ),
        tool(
            "close_tab",
            "Closes a diff opened by openDiff.",
            json!({ "tab_name": { "type": "string" } }),
            &["tab_name"],
        ),
        tool(
            "closeAllDiffTabs",
            "Closes every diff opened by openDiff.",
            json!({}),
            &[],
        ),
        tool(
            "getDiagnostics",
            "The errors and warnings the language servers report, for one file or all.",
            json!({ "uri": { "type": "string", "description": "A file:// URI; every file when left out" } }),
            &[],
        ),
        tool(
            "getCurrentSelection",
            "The selection in the active editor.",
            json!({}),
            &[],
        ),
        tool(
            "getLatestSelection",
            "The latest selection made in any editor.",
            json!({}),
            &[],
        ),
        tool(
            "getOpenEditors",
            "The files open in the editor.",
            json!({}),
            &[]
        ),
        tool(
            "getWorkspaceFolders",
            "The project's folders.",
            json!({}),
            &[]
        ),
        tool(
            "checkDocumentDirty",
            "Whether a file has unsaved changes in the editor.",
            json!({ "filePath": path("Path of the file") }),
            &["filePath"],
        ),
        tool(
            "saveDocument",
            "Saves a file open in the editor.",
            json!({ "filePath": path("Path of the file") }),
            &["filePath"],
        ),
    ])
}

/// The names in [`tools`].
const TOOL_NAMES: [&str; 11] = [
    "openFile",
    "openDiff",
    "close_tab",
    "closeAllDiffTabs",
    "getDiagnostics",
    "getCurrentSelection",
    "getLatestSelection",
    "getOpenEditors",
    "getWorkspaceFolders",
    "checkDocumentDirty",
    "saveDocument",
];

/// The connected Claude Codes: each one's number, and where its messages go.
type Clients = Mutex<Vec<(u64, mpsc::Sender<String>)>>;

/// A window's listener. Dropping it stops it and removes its lock file.
pub struct Server {
    port: u16,
    lock: PathBuf,
    stop: Arc<AtomicBool>,
    clients: Arc<Clients>,
}

impl Server {
    /// Listens for Claude Code for the project in `folders`: what reaches
    /// the window comes out of the receiver.
    pub fn start(
        folders: &[PathBuf],
    ) -> std::io::Result<(Self, smol::channel::Receiver<Incoming>)> {
        let dir = lock_dir().ok_or_else(|| std::io::Error::other("no home folder"))?;
        Self::start_in(&dir, folders)
    }

    /// [`Self::start`] with the lock file in `dir`.
    fn start_in(
        dir: &Path,
        folders: &[PathBuf],
    ) -> std::io::Result<(Self, smol::channel::Receiver<Incoming>)> {
        let listener = TcpListener::bind(("127.0.0.1", 0))?;
        let port = listener.local_addr()?.port();
        let token = new_token()?;
        remove_stale_locks(dir);
        let lock = dir.join(format!("{port}.lock"));
        write_private(&lock, &lock_text(folders, &token))?;

        let stop = Arc::new(AtomicBool::new(false));
        let clients = Arc::new(Mutex::new(Vec::new()));
        let (incoming, receiver) = smol::channel::unbounded();
        {
            let (stop, clients) = (stop.clone(), clients.clone());
            std::thread::Builder::new()
                .name("claude-ide".into())
                .spawn(move || accept(listener, token, incoming, clients, stop))?;
        }
        Ok((
            Self {
                port,
                lock,
                stop,
                clients,
            },
            receiver,
        ))
    }

    pub fn port(&self) -> u16 {
        self.port
    }

    /// What a terminal of this window passes on to Claude Code started in it.
    pub fn env(&self) -> Vec<(String, String)> {
        vec![
            ("CLAUDE_CODE_SSE_PORT".into(), self.port.to_string()),
            ("ENABLE_IDE_INTEGRATION".into(), "true".into()),
        ]
    }

    /// Whether a Claude Code is connected.
    pub fn connected(&self) -> bool {
        self.clients.lock().is_ok_and(|clients| !clients.is_empty())
    }

    /// Tells every connected Claude Code `method` (a notification).
    pub fn notify(&self, method: &str, params: Value) {
        let message = json!({ "jsonrpc": "2.0", "method": method, "params": params });
        if let Ok(clients) = self.clients.lock() {
            for (_, out) in clients.iter() {
                send(out, message.clone());
            }
        }
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        wake_listener(self.port);
        _ = std::fs::remove_file(&self.lock);
    }
}

/// Claude Code's own folder: `~/.claude`, or `CLAUDE_CONFIG_DIR` where that
/// is set.
pub fn claude_dir() -> Option<PathBuf> {
    std::env::var_os("CLAUDE_CONFIG_DIR")
        .filter(|dir| !dir.is_empty())
        .map(PathBuf::from)
        .or_else(|| dirs::home_dir().map(|home| home.join(".claude")))
}

/// Where Claude Code looks for editors to connect to.
fn lock_dir() -> Option<PathBuf> {
    Some(claude_dir()?.join("ide"))
}

/// 128 random bits, as hex.
fn new_token() -> std::io::Result<String> {
    let mut bytes = [0u8; 16];
    getrandom::fill(&mut bytes).map_err(|err| std::io::Error::other(err.to_string()))?;
    Ok(bytes.iter().map(|b| format!("{b:02x}")).collect())
}

fn lock_text(folders: &[PathBuf], token: &str) -> String {
    let folders: Vec<String> = folders
        .iter()
        .map(|folder| folder.to_string_lossy().into_owned())
        .collect();
    json!({
        "pid": std::process::id(),
        "workspaceFolders": folders,
        "ideName": IDE_NAME,
        "transport": "ws",
        "runningInWindows": cfg!(windows),
        "authToken": token,
    })
    .to_string()
}

/// Writes a file whole (by a rename), readable by this user only: lock and
/// discovery files hold a token.
fn write_private(path: &Path, text: &str) -> std::io::Result<()> {
    let dir = path.parent().unwrap_or(Path::new("."));
    std::fs::create_dir_all(dir)?;
    let temp = dir.join(format!(
        ".{}.tmp",
        path.file_name().unwrap_or_default().to_string_lossy()
    ));
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let mut file = options.open(&temp)?;
    file.write_all(text.as_bytes())?;
    drop(file);
    std::fs::rename(&temp, path)
}

/// Removes lock files Devixar left behind when it was ended without closing
/// its windows: their process is gone. Other editors' are left alone.
fn remove_stale_locks(dir: &Path) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().is_none_or(|ext| ext != "lock") {
            continue;
        }
        let Some(lock) = std::fs::read_to_string(&path)
            .ok()
            .and_then(|text| serde_json::from_str::<Value>(&text).ok())
        else {
            continue;
        };
        let ours = lock["ideName"] == IDE_NAME;
        let pid = lock["pid"].as_u64().and_then(|pid| u32::try_from(pid).ok());
        if ours && pid.is_some_and(|pid| !process_runs(pid)) {
            _ = std::fs::remove_file(&path);
        }
    }
}

#[cfg(unix)]
fn process_runs(pid: u32) -> bool {
    let Ok(pid) = libc::pid_t::try_from(pid) else {
        return true;
    };
    // Signal 0 asks only whether the process is there.
    let alive = unsafe { libc::kill(pid, 0) } == 0;
    alive || std::io::Error::last_os_error().raw_os_error() == Some(libc::EPERM)
}

#[cfg(not(unix))]
fn process_runs(_pid: u32) -> bool {
    // Not looked up here: a stale lock only lists a window that is gone.
    true
}

/// Ends the accept loop of the listener on `port`, which waits for a
/// connection: this one, after which it sees its stop flag.
pub(crate) fn wake_listener(port: u16) {
    let addr = std::net::SocketAddr::from(([127, 0, 0, 1], port));
    _ = std::net::TcpStream::connect_timeout(&addr, Duration::from_millis(200));
}

/// Takes connections until the window stops listening.
fn accept(
    listener: TcpListener,
    token: String,
    incoming: smol::channel::Sender<Incoming>,
    clients: Arc<Clients>,
    stop: Arc<AtomicBool>,
) {
    // Blocks until a connection comes: the server's drop makes one to end
    // the loop, so that nothing wakes it up meanwhile.
    while !stop.load(Ordering::Relaxed) {
        match listener.accept() {
            Ok(_) if stop.load(Ordering::Relaxed) => break,
            Ok((stream, _)) => {
                let client = next_client();
                let (token, incoming, clients, stop) = (
                    token.clone(),
                    incoming.clone(),
                    clients.clone(),
                    stop.clone(),
                );
                let spawned = std::thread::Builder::new()
                    .name(format!("claude-ide-{client}"))
                    .spawn(move || serve(stream, client, &token, &incoming, &clients, &stop));
                if let Err(err) = spawned {
                    log::warn!("Claude Code connection: {err}");
                }
            }
            Err(err) => {
                log::warn!("Claude Code connection: {err}");
                std::thread::sleep(POLL * 4);
            }
        }
    }
}

/// Whether the handshake offers the `mcp` subprotocol, among the
/// comma-separated values of any `Sec-WebSocket-Protocol` header.
fn asks_for_mcp(request: &Request) -> bool {
    request
        .headers()
        .get_all(SUBPROTOCOL_HEADER)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .flat_map(|value| value.split(','))
        .any(|offered| offered.trim() == SUBPROTOCOL)
}

/// One Claude Code's connection: its messages in, answers and notifications
/// out, until either side closes it.
fn serve(
    stream: TcpStream,
    client: u64,
    token: &str,
    incoming: &smol::channel::Sender<Incoming>,
    clients: &Clients,
    stop: &AtomicBool,
) {
    // The listener's non-blocking mode is not the connection's.
    if stream.set_nonblocking(false).is_err()
        || stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .is_err()
    {
        return;
    }
    let check = |request: &Request, mut response: Response| -> Result<Response, ErrorResponse> {
        let given = request
            .headers()
            .get(AUTH_HEADER)
            .and_then(|value| value.to_str().ok());
        if given == Some(token) {
            if asks_for_mcp(request) {
                response.headers_mut().insert(
                    SUBPROTOCOL_HEADER,
                    tungstenite::http::HeaderValue::from_static(SUBPROTOCOL),
                );
            }
            Ok(response)
        } else {
            let mut refused = ErrorResponse::new(Some("Unauthorized".into()));
            *refused.status_mut() = tungstenite::http::StatusCode::UNAUTHORIZED;
            Err(refused)
        }
    };
    let Ok(mut socket) = tungstenite::accept_hdr(stream, check) else {
        return;
    };
    if socket.get_ref().set_read_timeout(Some(POLL)).is_err() {
        return;
    }
    let (out, answers) = mpsc::channel::<String>();
    if let Ok(mut clients) = clients.lock() {
        clients.push((client, out.clone()));
    }
    _ = incoming.send_blocking(Incoming::Connected);
    let mut pinged = Instant::now();
    loop {
        if stop.load(Ordering::Relaxed) {
            _ = socket.close(None);
            _ = socket.flush();
            break;
        }
        let mut broken = false;
        while let Ok(text) = answers.try_recv() {
            if socket.send(Message::text(text)).is_err() {
                broken = true;
                break;
            }
        }
        if !broken && pinged.elapsed() >= PING_EVERY {
            pinged = Instant::now();
            broken = socket.send(Message::Ping(Vec::new().into())).is_err();
        }
        if broken {
            break;
        }
        match socket.read() {
            Ok(Message::Text(text)) => handle(text.as_str(), client, &out, incoming),
            Ok(_) => {}
            Err(tungstenite::Error::Io(err))
                if matches!(err.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => {}
            Err(_) => break,
        }
    }
    if let Ok(mut clients) = clients.lock() {
        clients.retain(|(id, _)| *id != client);
    }
    _ = incoming.send_blocking(Incoming::Disconnected(client));
}

/// One JSON-RPC message from Claude Code. What the editor knows without the
/// window is answered here; tool calls go to the window.
fn handle(
    text: &str,
    client: u64,
    out: &mpsc::Sender<String>,
    incoming: &smol::channel::Sender<Incoming>,
) {
    let Ok(message) = serde_json::from_str::<Value>(text) else {
        send(
            out,
            json!({
                "jsonrpc": "2.0",
                "id": Value::Null,
                "error": { "code": -32700, "message": "Parse error" },
            }),
        );
        return;
    };
    // A notification (ide_connected, notifications/initialized): nothing to
    // answer.
    let Some(id) = message.get("id").filter(|id| !id.is_null()).cloned() else {
        return;
    };
    let reply = Reply {
        id,
        out: out.clone(),
    };
    let params = &message["params"];
    match message["method"].as_str().unwrap_or_default() {
        "initialize" => {
            let version = params["protocolVersion"]
                .as_str()
                .unwrap_or(PROTOCOL_VERSION);
            reply.result(json!({
                "protocolVersion": version,
                "capabilities": { "tools": { "listChanged": true }, "logging": {} },
                "serverInfo": { "name": crate::APP_NAME, "version": crate::VERSION },
            }));
        }
        "tools/list" => reply.result(json!({ "tools": tools() })),
        "prompts/list" => reply.result(json!({ "prompts": [] })),
        "resources/list" => reply.result(json!({ "resources": [] })),
        "ping" => reply.result(json!({})),
        "tools/call" => {
            let tool = params["name"].as_str().unwrap_or_default().to_string();
            if !TOOL_NAMES.contains(&tool.as_str()) {
                reply.error(&format!("{IDE_NAME} has no tool {tool}"));
                return;
            }
            let args = match &params["arguments"] {
                Value::Null => json!({}),
                args => args.clone(),
            };
            let call = Call {
                client,
                tool,
                args,
                reply,
            };
            if let Err(smol::channel::SendError(Incoming::Call(call))) =
                incoming.send_blocking(Incoming::Call(call))
            {
                call.reply.error("The window is closing.");
            }
        }
        method => {
            send(
                out,
                json!({
                    "jsonrpc": "2.0",
                    "id": reply.id,
                    "error": { "code": -32601, "message": format!("Method not found: {method}") },
                }),
            );
        }
    }
}

/// The selection `openFile` asks for: from `start_text` to the end of
/// `end_text` after it (or of `start_text` alone), to the line's end with
/// `to_line_end`. Byte offsets, as the editor's selections are.
pub fn open_file_selection(
    text: &str,
    start_text: &str,
    end_text: &str,
    to_line_end: bool,
) -> Option<std::ops::Range<usize>> {
    if start_text.is_empty() {
        return None;
    }
    let start = text.find(start_text)?;
    let mut end = start + start_text.len();
    if !end_text.is_empty()
        && let Some(found) = text[start..].find(end_text)
    {
        end = end.max(start + found + end_text.len());
    }
    if to_line_end {
        end = text[end..].find('\n').map_or(text.len(), |at| end + at);
    }
    Some(start..end)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selects_what_open_file_names() {
        let text = "fn main() {\n    let total = 1;\n    println!(\"{total}\");\n}\n";
        let range = open_file_selection(text, "let total", "1;", false).unwrap();
        assert_eq!(&text[range], "let total = 1;");
        let range = open_file_selection(text, "println", "", true).unwrap();
        assert_eq!(&text[range], "println!(\"{total}\");");
        assert_eq!(open_file_selection(text, "missing", "", false), None);
        let range = open_file_selection("č = ž;", "ž", "", false).unwrap();
        assert_eq!(&"č = ž;"[range], "ž");
    }

    #[test]
    fn the_lock_names_the_project_and_the_token() {
        let lock: Value =
            serde_json::from_str(&lock_text(&[PathBuf::from("/w/shop")], "abc")).unwrap();
        assert_eq!(lock["workspaceFolders"], json!(["/w/shop"]));
        assert_eq!(lock["ideName"], IDE_NAME);
        assert_eq!(lock["transport"], "ws");
        assert_eq!(lock["authToken"], "abc");
        assert_eq!(lock["pid"], json!(std::process::id()));
        assert_eq!(new_token().unwrap().len(), 32);
    }

    /// A client speaking the protocol over a real socket: the token is
    /// checked, MCP is answered here, tool calls reach the window and its
    /// answers come back, notifications go out.
    #[test]
    fn talks_to_claude_code() {
        let config = std::env::temp_dir().join(format!("devixar-ide-{}", std::process::id()));
        let (server, incoming) =
            Server::start_in(&config.join("ide"), &[PathBuf::from("/w/shop")]).unwrap();
        let lock: Value = serde_json::from_str(
            &std::fs::read_to_string(config.join("ide").join(format!("{}.lock", server.port())))
                .unwrap(),
        )
        .unwrap();
        let token = lock["authToken"].as_str().unwrap().to_string();
        let url = format!("ws://127.0.0.1:{}", server.port());

        // A wrong token is turned away.
        assert!(tungstenite::connect(request(&url, "nope")).is_err());

        // A client asking for no subprotocol is given none (tungstenite's
        // client refuses one it did not ask for).
        let (mut plain, response) = tungstenite::connect(request(&url, &token)).unwrap();
        assert!(response.headers().get(SUBPROTOCOL_HEADER).is_none());
        plain.close(None).unwrap();
        while plain.read().is_ok() {}
        assert!(matches!(incoming.recv_blocking(), Ok(Incoming::Connected)));
        assert!(matches!(
            incoming.recv_blocking(),
            Ok(Incoming::Disconnected(_))
        ));

        // Claude Code asks for `mcp`, among others here, and must get it
        // back (tungstenite's client checks that too).
        let mut asking = request(&url, &token);
        asking
            .headers_mut()
            .insert(SUBPROTOCOL_HEADER, "other, mcp".parse().unwrap());
        let (mut socket, response) = tungstenite::connect(asking).unwrap();
        assert_eq!(response.headers()[SUBPROTOCOL_HEADER], SUBPROTOCOL);
        type Socket = tungstenite::WebSocket<tungstenite::stream::MaybeTlsStream<TcpStream>>;
        let call = |message: Value, socket: &mut Socket| {
            socket.send(Message::text(message.to_string())).unwrap();
        };
        let read = |socket: &mut Socket| loop {
            if let Message::Text(text) = socket.read().unwrap() {
                return serde_json::from_str::<Value>(text.as_str()).unwrap();
            }
        };
        call(
            json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18"}}),
            &mut socket,
        );
        let answer = read(&mut socket);
        assert_eq!(answer["id"], 1);
        assert_eq!(answer["result"]["protocolVersion"], "2025-06-18");
        assert!(matches!(incoming.recv_blocking(), Ok(Incoming::Connected)));

        call(
            json!({"jsonrpc":"2.0","id":2,"method":"tools/list"}),
            &mut socket,
        );
        let tools = read(&mut socket);
        let names: Vec<&str> = tools["result"]["tools"]
            .as_array()
            .unwrap()
            .iter()
            .map(|tool| tool["name"].as_str().unwrap())
            .collect();
        assert_eq!(names, TOOL_NAMES);

        // A call the window answers later; another is answered meanwhile.
        call(
            json!({"jsonrpc":"2.0","id":"a","method":"tools/call","params":{"name":"openDiff","arguments":{"tab_name":"t"}}}),
            &mut socket,
        );
        call(
            json!({"jsonrpc":"2.0","id":"b","method":"tools/call","params":{"name":"getWorkspaceFolders"}}),
            &mut socket,
        );
        let Ok(Incoming::Call(diff)) = incoming.recv_blocking() else {
            panic!("no openDiff call")
        };
        let Ok(Incoming::Call(folders)) = incoming.recv_blocking() else {
            panic!("no getWorkspaceFolders call")
        };
        assert_eq!(
            (diff.tool.as_str(), folders.tool.as_str()),
            ("openDiff", "getWorkspaceFolders")
        );
        assert_eq!(folders.args, json!({}));
        folders.reply.json(&json!({ "success": true }));
        let answer = read(&mut socket);
        assert_eq!(answer["id"], "b");
        assert_eq!(answer["result"]["content"][0]["text"], "{\"success\":true}");
        diff.reply.texts(&["FILE_SAVED", "new text"]);
        let answer = read(&mut socket);
        assert_eq!(answer["id"], "a");
        assert_eq!(answer["result"]["content"][1]["text"], "new text");

        // Unknown tools and methods are refused; notifications go out.
        call(
            json!({"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"executeCode"}}),
            &mut socket,
        );
        assert!(read(&mut socket)["error"]["message"].is_string());
        call(
            json!({"jsonrpc":"2.0","method":"ide_connected","params":{"pid":1}}),
            &mut socket,
        );
        server.notify(
            "at_mentioned",
            json!({ "filePath": "/w/shop/a.rs", "lineStart": 1, "lineEnd": 2 }),
        );
        let note = read(&mut socket);
        assert_eq!(note["method"], "at_mentioned");
        assert!(server.connected());

        // Gone: the lock file with it, and the connection.
        let lock = config.join("ide").join(format!("{}.lock", server.port()));
        let port = server.port();
        drop(server);
        assert!(!lock.exists());
        assert!(matches!(
            incoming.recv_blocking(),
            Ok(Incoming::Disconnected(_))
        ));
        // The listener, which waits without polling, was woken and closed.
        assert!(stops_listening(port));
        _ = std::fs::remove_dir_all(&config);
    }

    /// Whether nothing listens on the port within a second, as the system
    /// lists its sockets: a connection to find out would wake the listener
    /// itself. True where the list is not at hand.
    pub(crate) fn stops_listening(port: u16) -> bool {
        let wanted = format!(":{port:04X} ");
        (0..100).any(|_| {
            let Ok(table) = std::fs::read_to_string("/proc/net/tcp") else {
                return true;
            };
            // Columns: sl, local address, remote address, state (0A: listen).
            let listening = table.lines().skip(1).any(|line| {
                let mut columns = line.split_whitespace().skip(1);
                let local = columns.next().unwrap_or_default();
                let state = columns.nth(1).unwrap_or_default();
                format!("{local} ").ends_with(&wanted) && state == "0A"
            });
            if listening {
                std::thread::sleep(Duration::from_millis(10));
            }
            !listening
        })
    }

    /// A client request carrying `token`.
    fn request(url: &str, token: &str) -> tungstenite::handshake::client::Request {
        use tungstenite::client::IntoClientRequest as _;
        let mut request = url.into_client_request().unwrap();
        request
            .headers_mut()
            .insert(AUTH_HEADER, token.parse().unwrap());
        request
    }
}
