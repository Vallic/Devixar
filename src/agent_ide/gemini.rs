//! Gemini CLI's connection to the editor (its `/ide`): Gemini CLI running in
//! Devixar's terminal shows its edits here as diffs to accept or reject, and
//! knows which files are open, where the cursor is and what is selected.
//!
//! It is the protocol of Gemini CLI's own editor companions (its VS Code
//! extension): MCP over HTTP on this computer. Each project window listens
//! on 127.0.0.1 and says so, with a random token Gemini CLI has to send
//! back, in `<temp>/gemini/ide/gemini-ide-server-<pid>-<port>.json`. Its
//! terminals carry the port, so Gemini CLI started there picks its own
//! window. Gemini CLI calls `openDiff` and `closeDiff`; the answer to a diff
//! and the open files reach it as notifications, on an event stream it keeps
//! open (`GET /mcp`).

use std::ffi::OsString;
use std::io::{ErrorKind, Read as _, Write as _};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use super::{
    Call, IDE_NAME, Incoming, PING_EVERY, POLL, PROTOCOL_VERSION, Reply, new_token, next_client,
    process_runs, send, write_private,
};

/// How Devixar is known to Gemini CLI; it shows [`IDE_NAME`].
const IDE_ID: &str = "devixar";

/// The tools Gemini CLI calls.
const TOOL_NAMES: [&str; 2] = ["openDiff", "closeDiff"];

/// The most a request's head and its body may take.
const MAX_HEAD: usize = 64 * 1024;
const MAX_BODY: usize = 64 * 1024 * 1024;

/// How long a tool call waits for the window, which answers both at once.
const ANSWER_WITHIN: Duration = Duration::from_secs(30);

/// A Gemini CLI that introduced itself (MCP's `initialize`).
struct Session {
    id: String,
    client: u64,
    created: Instant,
    /// Its open event stream: the stream's number, and where the
    /// notifications for it go.
    events: Option<(u64, mpsc::Sender<String>)>,
}

type Sessions = Mutex<Vec<Session>>;

/// A window's listener. Dropping it stops it and removes its discovery file.
pub struct Server {
    port: u16,
    file: PathBuf,
    workspace: String,
    stop: Arc<AtomicBool>,
    sessions: Arc<Sessions>,
}

impl Server {
    /// Listens for Gemini CLI for the project in `folders`: what reaches the
    /// window comes out of the receiver.
    pub fn start(
        folders: &[PathBuf],
    ) -> std::io::Result<(Self, smol::channel::Receiver<Incoming>)> {
        Self::start_in(&discovery_dir(&|name| std::env::var_os(name)), folders)
    }

    /// [`Self::start`] with the discovery file in `dir`.
    fn start_in(
        dir: &Path,
        folders: &[PathBuf],
    ) -> std::io::Result<(Self, smol::channel::Receiver<Incoming>)> {
        let listener = TcpListener::bind(("127.0.0.1", 0))?;
        let port = listener.local_addr()?.port();
        let token = new_token()?;
        std::fs::create_dir_all(dir)?;
        remove_stale_files(dir);
        let file = dir.join(format!(
            "gemini-ide-server-{}-{port}.json",
            std::process::id()
        ));
        let workspace = workspace_path(folders);
        write_private(&file, &discovery_text(port, &workspace, &token))?;

        let stop = Arc::new(AtomicBool::new(false));
        let sessions = Arc::new(Mutex::new(Vec::new()));
        let (incoming, receiver) = smol::channel::unbounded();
        {
            let (stop, sessions) = (stop.clone(), sessions.clone());
            std::thread::Builder::new()
                .name("gemini-ide".into())
                .spawn(move || accept(listener, token, incoming, sessions, stop))?;
        }
        Ok((
            Self {
                port,
                file,
                workspace,
                stop,
                sessions,
            },
            receiver,
        ))
    }

    pub fn port(&self) -> u16 {
        self.port
    }

    /// What a terminal of this window passes on to Gemini CLI started in it:
    /// Devixar's process, whose discovery files it reads first, and this
    /// window's port, which picks it when several windows hold the folder.
    pub fn env(&self) -> Vec<(String, String)> {
        vec![
            ("GEMINI_CLI_IDE_PID".into(), std::process::id().to_string()),
            ("GEMINI_CLI_IDE_SERVER_PORT".into(), self.port.to_string()),
            (
                "GEMINI_CLI_IDE_WORKSPACE_PATH".into(),
                self.workspace.clone(),
            ),
        ]
    }

    /// Whether a Gemini CLI listens.
    pub fn connected(&self) -> bool {
        self.sessions
            .lock()
            .is_ok_and(|sessions| sessions.iter().any(|s| s.events.is_some()))
    }

    /// Tells the Gemini CLI `client` `method` (a notification).
    pub fn notify(&self, client: u64, method: &str, params: Value) {
        self.notify_where(|s| s.client == client, method, params);
    }

    /// Tells every connected Gemini CLI `method`.
    pub fn notify_all(&self, method: &str, params: Value) {
        self.notify_where(|_| true, method, params);
    }

    fn notify_where(&self, which: impl Fn(&Session) -> bool, method: &str, params: Value) {
        let message = json!({ "jsonrpc": "2.0", "method": method, "params": params });
        if let Ok(sessions) = self.sessions.lock() {
            for session in sessions.iter().filter(|s| which(s)) {
                if let Some((_, out)) = &session.events {
                    send(out, message.clone());
                }
            }
        }
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        super::wake_listener(self.port);
        _ = std::fs::remove_file(&self.file);
    }
}

/// Gemini CLI's own folder: `~/.gemini`, in `GEMINI_CLI_HOME` where that
/// is set.
pub fn gemini_dir() -> Option<PathBuf> {
    std::env::var_os("GEMINI_CLI_HOME")
        .filter(|home| !home.is_empty())
        .map(PathBuf::from)
        .or_else(dirs::home_dir)
        .map(|home| home.join(".gemini"))
}

/// Where Gemini CLI looks for editors: `gemini/ide` in the temporary folder
/// Node names (`os.tmpdir()`) with the variables `var` gives, as Gemini CLI
/// started in Devixar's terminal has them.
fn discovery_dir(var: &dyn Fn(&str) -> Option<OsString>) -> PathBuf {
    let var = |name: &str| var(name).filter(|value| !value.is_empty());
    let temp = if cfg!(windows) {
        var("TEMP").or_else(|| var("TMP")).map_or_else(
            || {
                let system = var("SystemRoot").or_else(|| var("windir"));
                PathBuf::from(system.unwrap_or_else(|| "C:\\Windows".into())).join("temp")
            },
            PathBuf::from,
        )
    } else {
        var("TMPDIR")
            .or_else(|| var("TMP"))
            .or_else(|| var("TEMP"))
            .map_or_else(|| PathBuf::from("/tmp"), PathBuf::from)
    };
    temp.join("gemini").join("ide")
}

/// The project's folders as one value, as Gemini CLI splits them.
fn workspace_path(folders: &[PathBuf]) -> String {
    let separator = if cfg!(windows) { ";" } else { ":" };
    folders
        .iter()
        .map(|folder| folder.to_string_lossy())
        .collect::<Vec<_>>()
        .join(separator)
}

fn discovery_text(port: u16, workspace: &str, token: &str) -> String {
    json!({
        "port": port,
        "workspacePath": workspace,
        "authToken": token,
        "ideInfo": { "name": IDE_ID, "displayName": IDE_NAME },
    })
    .to_string()
}

/// The process a discovery file's name carries:
/// `gemini-ide-server-<pid>-<port>.json`.
fn file_pid(name: &str) -> Option<u32> {
    let rest = name
        .strip_prefix("gemini-ide-server-")?
        .strip_suffix(".json")?;
    let (pid, port) = rest.split_once('-')?;
    port.parse::<u16>().ok()?;
    pid.parse().ok()
}

/// Removes discovery files Devixar left behind when it was ended without
/// closing its windows: their process is gone. Other editors' are left alone.
fn remove_stale_files(dir: &Path) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(pid) = name.to_str().and_then(file_pid) else {
            continue;
        };
        if process_runs(pid) {
            continue;
        }
        let path = entry.path();
        let ours = std::fs::read_to_string(&path)
            .ok()
            .and_then(|text| serde_json::from_str::<Value>(&text).ok())
            .is_some_and(|file| file["ideInfo"]["name"] == IDE_ID);
        if ours {
            _ = std::fs::remove_file(&path);
        }
    }
}

/// Takes requests until the window stops listening.
fn accept(
    listener: TcpListener,
    token: String,
    incoming: smol::channel::Sender<Incoming>,
    sessions: Arc<Sessions>,
    stop: Arc<AtomicBool>,
) {
    // Blocks until a connection comes: the server's drop makes one to end
    // the loop, so that nothing wakes it up meanwhile.
    while !stop.load(Ordering::Relaxed) {
        match listener.accept() {
            Ok(_) if stop.load(Ordering::Relaxed) => break,
            Ok((stream, _)) => {
                let (token, incoming, sessions, stop) = (
                    token.clone(),
                    incoming.clone(),
                    sessions.clone(),
                    stop.clone(),
                );
                let spawned = std::thread::Builder::new()
                    .name("gemini-ide-request".into())
                    .spawn(move || serve(stream, &token, &incoming, &sessions, &stop));
                if let Err(err) = spawned {
                    log::warn!("Gemini CLI connection: {err}");
                }
            }
            Err(err) => {
                log::warn!("Gemini CLI connection: {err}");
                std::thread::sleep(POLL * 4);
            }
        }
    }
}

/// One HTTP request: a message from Gemini CLI, its event stream, or the end
/// of its session.
fn serve(
    mut stream: TcpStream,
    token: &str,
    incoming: &smol::channel::Sender<Incoming>,
    sessions: &Sessions,
    stop: &AtomicBool,
) {
    // The listener's non-blocking mode is not the connection's.
    let timeout = Some(Duration::from_secs(5));
    if stream.set_nonblocking(false).is_err()
        || stream.set_read_timeout(timeout).is_err()
        || stream.set_write_timeout(timeout).is_err()
    {
        return;
    }
    let request = match read_request(&mut stream) {
        Ok(request) => request,
        Err(Some(status)) => return respond(&mut stream, status, &[], ""),
        Err(None) => return,
    };
    if request.path.split('?').next() != Some("/mcp") {
        return respond(&mut stream, 404, &[], "");
    }
    // Browsers send Origin with a web page's requests; Gemini CLI does not.
    if request.header("origin").is_some() {
        return respond(&mut stream, 403, &[], "");
    }
    let bearer = request
        .header("authorization")
        .and_then(|value| value.strip_prefix("Bearer "));
    if bearer != Some(token) {
        return respond(&mut stream, 401, &[], "");
    }
    let session = request.header("mcp-session-id");
    match request.method.as_str() {
        "POST" => post(&mut stream, &request, incoming, sessions),
        "GET"
            if request
                .header("accept")
                .is_some_and(|accept| accept.contains("text/event-stream")) =>
        {
            events(stream, session, incoming, sessions, stop)
        }
        "GET" => respond(&mut stream, 406, &[], ""),
        "DELETE" => {
            // Its event stream ends with it.
            if let (Some(id), Ok(mut sessions)) = (session, sessions.lock()) {
                sessions.retain(|s| s.id != id);
            }
            respond(&mut stream, 200, &[], "");
        }
        _ => respond(&mut stream, 405, &[("Allow", "GET, POST, DELETE")], ""),
    }
}

struct Request {
    method: String,
    path: String,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
}

impl Request {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(header, _)| header.eq_ignore_ascii_case(name))
            .map(|(_, value)| value.as_str())
    }
}

/// Reads one request. `Err(Some(status))` is answered with that status;
/// `Err(None)` drops the connection.
fn read_request(stream: &mut TcpStream) -> Result<Request, Option<u16>> {
    let mut data = Vec::new();
    let mut chunk = [0u8; 8192];
    let (head, mut request) = loop {
        let read = stream.read(&mut chunk).map_err(|_| None)?;
        if read == 0 {
            return Err(None);
        }
        data.extend_from_slice(&chunk[..read]);
        let mut slots = [httparse::EMPTY_HEADER; 64];
        let mut parsed = httparse::Request::new(&mut slots);
        match parsed.parse(&data) {
            Ok(httparse::Status::Complete(head)) => {
                let request = Request {
                    method: parsed.method.unwrap_or_default().to_string(),
                    path: parsed.path.unwrap_or_default().to_string(),
                    headers: parsed
                        .headers
                        .iter()
                        .map(|h| (h.name.to_string(), String::from_utf8_lossy(h.value).into()))
                        .collect(),
                    body: Vec::new(),
                };
                break (head, request);
            }
            Ok(httparse::Status::Partial) if data.len() <= MAX_HEAD => {}
            Ok(httparse::Status::Partial) => return Err(Some(431)),
            Err(_) => return Err(Some(400)),
        }
    };
    // Gemini CLI sends its bodies whole, with their length.
    if request.header("transfer-encoding").is_some() {
        return Err(Some(411));
    }
    let length = match request.header("content-length") {
        Some(length) => length.trim().parse::<usize>().map_err(|_| Some(400))?,
        None => 0,
    };
    if length > MAX_BODY {
        return Err(Some(413));
    }
    let mut body = data.split_off(head);
    if body.len() < length {
        let more = (length - body.len()) as u64;
        std::io::Read::take(&mut *stream, more)
            .read_to_end(&mut body)
            .map_err(|_| None)?;
    }
    if body.len() < length {
        return Err(None);
    }
    body.truncate(length);
    request.body = body;
    Ok(request)
}

/// Answers with `status`, and closes the connection after it.
fn respond(stream: &mut TcpStream, status: u16, headers: &[(&str, &str)], body: &str) {
    let reason = match status {
        200 => "OK",
        202 => "Accepted",
        400 => "Bad Request",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        406 => "Not Acceptable",
        411 => "Length Required",
        413 => "Content Too Large",
        431 => "Request Header Fields Too Large",
        500 => "Internal Server Error",
        _ => "Error",
    };
    let mut head = format!(
        "HTTP/1.1 {status} {reason}\r\nContent-Length: {}\r\nConnection: close\r\n",
        body.len()
    );
    if !body.is_empty() {
        head.push_str("Content-Type: application/json\r\n");
    }
    for (name, value) in headers {
        head.push_str(&format!("{name}: {value}\r\n"));
    }
    head.push_str("\r\n");
    // The other side may be gone: then nobody waits for this.
    _ = stream
        .write_all(head.as_bytes())
        .and_then(|()| stream.write_all(body.as_bytes()))
        .and_then(|()| stream.flush());
}

/// A JSON-RPC message from Gemini CLI, answered in the response: MCP itself
/// here, tool calls by the window.
fn post(
    stream: &mut TcpStream,
    request: &Request,
    incoming: &smol::channel::Sender<Incoming>,
    sessions: &Sessions,
) {
    let Ok(message) = serde_json::from_slice::<Value>(&request.body) else {
        let error = json!({
            "jsonrpc": "2.0",
            "id": Value::Null,
            "error": { "code": -32700, "message": "Parse error" },
        });
        return respond(stream, 400, &[], &error.to_string());
    };
    let id = message.get("id").filter(|id| !id.is_null()).cloned();
    let (Some(method), Some(id)) = (message["method"].as_str(), id) else {
        // A notification (notifications/initialized) or an answer.
        return respond(stream, 202, &[], "");
    };
    let answer =
        |result: Value| json!({ "jsonrpc": "2.0", "id": id, "result": result }).to_string();
    let refuse = |code: i64, text: &str| {
        json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": text } })
            .to_string()
    };
    if method == "initialize" {
        let Ok(session) = new_token() else {
            return respond(stream, 500, &[], &refuse(-32603, "No random numbers"));
        };
        if let Ok(mut sessions) = sessions.lock() {
            // Ones that never opened their event stream are not coming back.
            sessions
                .retain(|s| s.events.is_some() || s.created.elapsed() < Duration::from_secs(60));
            sessions.push(Session {
                id: session.clone(),
                client: next_client(),
                created: Instant::now(),
                events: None,
            });
        }
        let version = message["params"]["protocolVersion"]
            .as_str()
            .unwrap_or(PROTOCOL_VERSION);
        let result = answer(json!({
            "protocolVersion": version,
            "capabilities": { "tools": { "listChanged": false } },
            "serverInfo": { "name": crate::APP_NAME, "version": crate::VERSION },
        }));
        return respond(stream, 200, &[("Mcp-Session-Id", &session)], &result);
    }
    let client = request.header("mcp-session-id").and_then(|session| {
        let sessions = sessions.lock().ok()?;
        sessions.iter().find(|s| s.id == session).map(|s| s.client)
    });
    let Some(client) = client else {
        // Gemini CLI has to introduce itself again.
        return respond(stream, 404, &[], &refuse(-32001, "Session not found"));
    };
    let text = match method {
        "tools/list" => answer(json!({ "tools": tools() })),
        "ping" => answer(json!({})),
        "tools/call" => call_tool(client, id.clone(), &message["params"], incoming),
        _ => refuse(-32601, &format!("Method not found: {method}")),
    };
    respond(stream, 200, &[], &text);
}

/// Hands a tool call to the window and waits for its answer.
fn call_tool(
    client: u64,
    id: Value,
    params: &Value,
    incoming: &smol::channel::Sender<Incoming>,
) -> String {
    let (out, answer) = mpsc::channel();
    let reply = Reply {
        id: id.clone(),
        out,
    };
    let tool = params["name"].as_str().unwrap_or_default();
    if TOOL_NAMES.contains(&tool) {
        let args = match &params["arguments"] {
            Value::Null => json!({}),
            args => args.clone(),
        };
        let call = Call {
            client,
            tool: tool.to_string(),
            args,
            reply,
        };
        if let Err(smol::channel::SendError(Incoming::Call(call))) =
            incoming.send_blocking(Incoming::Call(call))
        {
            call.reply.error("The window is closing.");
        }
    } else {
        reply.error(&format!("{IDE_NAME} has no tool {tool}"));
    }
    answer.recv_timeout(ANSWER_WITHIN).unwrap_or_else(|_| {
        json!({
            "jsonrpc": "2.0",
            "id": id,
            "error": { "code": -32000, "message": "The editor did not answer." },
        })
        .to_string()
    })
}

/// Gemini CLI's event stream: the notifications for it, until it closes the
/// stream, ends its session, or the window stops listening. The session
/// ends with the stream, unless a newer stream took its place.
fn events(
    mut stream: TcpStream,
    session: Option<&str>,
    incoming: &smol::channel::Sender<Incoming>,
    sessions: &Sessions,
    stop: &AtomicBool,
) {
    static NEXT_STREAM: AtomicU64 = AtomicU64::new(1);
    let number = NEXT_STREAM.fetch_add(1, Ordering::Relaxed);
    let (out, notes) = mpsc::channel::<String>();
    let client = session.and_then(|id| {
        let mut sessions = sessions.lock().ok()?;
        let session = sessions.iter_mut().find(|s| s.id == id)?;
        session.events = Some((number, out));
        Some(session.client)
    });
    let Some(client) = client else {
        return respond(&mut stream, 404, &[], "");
    };
    let head = "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nCache-Control: no-cache\r\nTransfer-Encoding: chunked\r\n\r\n";
    let mut open = stream.write_all(head.as_bytes()).is_ok();
    if open {
        _ = incoming.send_blocking(Incoming::Connected);
    }
    let mut pinged = Instant::now();
    while open && !stop.load(Ordering::Relaxed) {
        // Waits for a message to send; between them, wakes only to see
        // whether Gemini CLI went away or the window stopped listening.
        match notes.recv_timeout(STREAM_CHECK) {
            Ok(text) => {
                open = write_chunk(&mut stream, &format!("event: message\ndata: {text}\n\n"));
                continue;
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            // Its session ended, or a newer stream took over.
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
        }
        if closed(&mut stream) {
            break;
        }
        if pinged.elapsed() >= PING_EVERY {
            pinged = Instant::now();
            open = write_chunk(&mut stream, ": ping\n\n");
        }
    }
    _ = stream.write_all(b"0\r\n\r\n");
    let replaced = sessions.lock().is_ok_and(|mut sessions| {
        let newer = sessions
            .iter()
            .any(|s| s.client == client && s.events.as_ref().is_some_and(|(n, _)| *n != number));
        if !newer {
            sessions.retain(|s| s.client != client);
        }
        newer
    });
    if !replaced {
        _ = incoming.send_blocking(Incoming::Disconnected(client));
    }
}

/// How often an idle event stream looks whether it is still open.
const STREAM_CHECK: Duration = Duration::from_millis(250);

/// Whether Gemini CLI closed the event stream, which it sends nothing on:
/// a read that does not wait, of what it would have sent all the same.
fn closed(stream: &mut TcpStream) -> bool {
    let mut ignored = [0u8; 512];
    if stream.set_nonblocking(true).is_err() {
        return true;
    }
    let ended = loop {
        match stream.read(&mut ignored) {
            Ok(0) => break true,
            Ok(_) => {}
            Err(err) if err.kind() == ErrorKind::WouldBlock => break false,
            Err(err) if err.kind() == ErrorKind::Interrupted => {}
            Err(_) => break true,
        }
    };
    ended || stream.set_nonblocking(false).is_err()
}

/// Writes `text` as one chunk of the stream; false once the other side is
/// gone.
fn write_chunk(stream: &mut TcpStream, text: &str) -> bool {
    let chunk = format!("{:x}\r\n{text}\r\n", text.len());
    stream
        .write_all(chunk.as_bytes())
        .and_then(|()| stream.flush())
        .is_ok()
}

/// The tools Gemini CLI may call, as `tools/list` describes them.
fn tools() -> Value {
    let path = json!({ "type": "string", "description": "The file's absolute path" });
    json!([
        {
            "name": "openDiff",
            "description": "Shows proposed changes to a file as a diff in the editor, for the user to accept or reject.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "filePath": path,
                    "newContent": { "type": "string", "description": "The file's proposed text" },
                },
                "required": ["filePath", "newContent"],
            },
        },
        {
            "name": "closeDiff",
            "description": "Closes the diff of a file, and returns the text it proposed.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "filePath": path,
                    "suppressNotification": { "type": "boolean" },
                },
                "required": ["filePath"],
            },
        },
    ])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_its_file_as_gemini_cli_reads_it() {
        assert_eq!(file_pid("gemini-ide-server-123-4567.json"), Some(123));
        assert_eq!(file_pid("gemini-ide-server-123.json"), None);
        assert_eq!(file_pid("gemini-ide-server-a-1.json"), None);
        let file: Value = serde_json::from_str(&discovery_text(4567, "/w/shop", "abc")).unwrap();
        assert_eq!(file["port"], 4567);
        assert_eq!(file["workspacePath"], "/w/shop");
        assert_eq!(file["authToken"], "abc");
        assert_eq!(file["ideInfo"]["name"], IDE_ID);
        assert_eq!(file["ideInfo"]["displayName"], IDE_NAME);
        let both = workspace_path(&[PathBuf::from("/w/a"), PathBuf::from("/w/b")]);
        assert_eq!(
            both,
            if cfg!(windows) {
                "/w/a;/w/b"
            } else {
                "/w/a:/w/b"
            }
        );
    }

    #[cfg(not(windows))]
    #[test]
    fn looks_where_node_keeps_temporary_files() {
        let with = |vars: &'static [(&str, &str)]| {
            discovery_dir(&move |name| {
                vars.iter()
                    .find(|(var, _)| *var == name)
                    .map(|(_, value)| OsString::from(value))
            })
        };
        assert_eq!(with(&[]), PathBuf::from("/tmp/gemini/ide"));
        assert_eq!(with(&[("TMPDIR", "")]), PathBuf::from("/tmp/gemini/ide"));
        assert_eq!(with(&[("TEMP", "/t")]), PathBuf::from("/t/gemini/ide"));
        assert_eq!(
            with(&[("TEMP", "/t"), ("TMPDIR", "/d/")]),
            PathBuf::from("/d/gemini/ide")
        );
    }

    /// A client speaking the protocol over real sockets, as Gemini CLI does:
    /// the token is checked, MCP is answered here, tool calls reach the
    /// window and its answers come back, notifications go out on the event
    /// stream, and ending the session ends it.
    #[test]
    fn talks_to_gemini_cli() {
        let dir = std::env::temp_dir().join(format!("devixar-gemini-{}", std::process::id()));
        let (server, incoming) = Server::start_in(&dir, &[PathBuf::from("/w/shop")]).unwrap();
        let port = server.port();
        let file = dir.join(format!(
            "gemini-ide-server-{}-{port}.json",
            std::process::id()
        ));
        let found: Value = serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
        assert_eq!(found["port"], port);
        let auth = format!("Bearer {}", found["authToken"].as_str().unwrap());

        // Without the token, or from a web page: turned away.
        assert_eq!(http(port, "POST", &[], "{}").0, 401);
        let page = [
            ("Authorization", auth.as_str()),
            ("Origin", "https://example.com"),
        ];
        assert_eq!(http(port, "POST", &page, "{}").0, 403);

        let (status, head, body) = http(
            port,
            "POST",
            &[("Authorization", &auth)],
            r#"{"jsonrpc":"2.0","id":0,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"t","version":"1"}}}"#,
        );
        assert_eq!(status, 200);
        assert_eq!(parse(&body)["result"]["protocolVersion"], "2025-06-18");
        let session = head
            .lines()
            .find_map(|line| line.strip_prefix("Mcp-Session-Id: "))
            .unwrap()
            .to_string();
        let with = [
            ("Authorization", auth.as_str()),
            ("Mcp-Session-Id", session.as_str()),
        ];
        let initialized = r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#;
        assert_eq!(http(port, "POST", &with, initialized).0, 202);
        let lost = [("Authorization", auth.as_str()), ("Mcp-Session-Id", "nope")];
        let list = r#"{"jsonrpc":"2.0","id":1,"method":"tools/list"}"#;
        assert_eq!(http(port, "POST", &lost, list).0, 404);

        // Its event stream.
        let mut events = TcpStream::connect(("127.0.0.1", port)).unwrap();
        events
            .set_read_timeout(Some(Duration::from_secs(10)))
            .unwrap();
        write!(
            events,
            "GET /mcp HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nAccept: text/event-stream\r\nAuthorization: {auth}\r\nMcp-Session-Id: {session}\r\n\r\n"
        )
        .unwrap();
        assert!(matches!(incoming.recv_blocking(), Ok(Incoming::Connected)));
        assert!(server.connected());

        let (_, _, body) = http(port, "POST", &with, list);
        let tools = parse(&body)["result"]["tools"].clone();
        let names: Vec<&str> = tools
            .as_array()
            .unwrap()
            .iter()
            .map(|tool| tool["name"].as_str().unwrap())
            .collect();
        assert_eq!(names, TOOL_NAMES);

        // A tool call waits for the window's answer.
        let asking = {
            let with: Vec<(String, String)> = with
                .iter()
                .map(|(name, value)| (name.to_string(), value.to_string()))
                .collect();
            std::thread::spawn(move || {
                let with: Vec<(&str, &str)> = with
                    .iter()
                    .map(|(name, value)| (name.as_str(), value.as_str()))
                    .collect();
                http(
                    port,
                    "POST",
                    &with,
                    r#"{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"openDiff","arguments":{"filePath":"/w/shop/a.rs","newContent":"new"}}}"#,
                )
            })
        };
        let Ok(Incoming::Call(diff)) = incoming.recv_blocking() else {
            panic!("no openDiff call")
        };
        assert_eq!(diff.tool, "openDiff");
        assert_eq!(diff.args["newContent"], "new");
        let client = diff.client;
        diff.reply.texts(&[]);
        let (status, _, body) = asking.join().unwrap();
        assert_eq!(status, 200);
        assert_eq!(parse(&body)["id"], 3);
        assert_eq!(parse(&body)["result"]["content"], json!([]));

        // The answer to the diff goes out on the stream.
        server.notify(
            client,
            "ide/diffAccepted",
            json!({ "filePath": "/w/shop/a.rs", "content": "new" }),
        );
        let seen = read_until(&mut events, "ide/diffAccepted");
        assert!(seen.contains("text/event-stream"));
        assert!(seen.contains(r#""content":"new""#));

        // Ending the session ends the stream.
        assert_eq!(http(port, "DELETE", &with, "").0, 200);
        assert!(matches!(
            incoming.recv_blocking(),
            Ok(Incoming::Disconnected(gone)) if gone == client
        ));
        assert!(!server.connected());

        drop(server);
        assert!(!file.exists());
        assert!(super::super::tests::stops_listening(port));
        _ = std::fs::remove_dir_all(&dir);
    }

    /// One request; its status, head and body.
    fn http(
        port: u16,
        method: &str,
        headers: &[(&str, &str)],
        body: &str,
    ) -> (u16, String, String) {
        let mut stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(10)))
            .unwrap();
        let mut request = format!(
            "{method} /mcp HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nContent-Type: application/json\r\nAccept: application/json, text/event-stream\r\nContent-Length: {}\r\n",
            body.len()
        );
        for (name, value) in headers {
            request.push_str(&format!("{name}: {value}\r\n"));
        }
        request.push_str("\r\n");
        request.push_str(body);
        stream.write_all(request.as_bytes()).unwrap();
        let mut answer = String::new();
        stream.read_to_string(&mut answer).unwrap();
        let (head, body) = answer.split_once("\r\n\r\n").unwrap();
        let status = head.split(' ').nth(1).unwrap().parse().unwrap();
        (status, head.to_string(), body.to_string())
    }

    fn parse(body: &str) -> Value {
        serde_json::from_str(body).unwrap()
    }

    /// What the stream sent, up to `needle`.
    fn read_until(stream: &mut TcpStream, needle: &str) -> String {
        let mut seen = String::new();
        let mut buffer = [0u8; 4096];
        while !seen.contains(needle) {
            let read = stream.read(&mut buffer).unwrap();
            assert!(read > 0, "the stream ended before {needle}");
            seen.push_str(&String::from_utf8_lossy(&buffer[..read]));
        }
        seen
    }
}
