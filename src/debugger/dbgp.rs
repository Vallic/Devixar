//! An Xdebug client: listens for DBGp connections from PHP ("Start
//! Listening for PHP Debug Connections") and debugs one request at a time. Requests that arrive meanwhile wait their turn.

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::io::{self, BufRead, BufReader, Write};
use std::net::{Ipv4Addr, Ipv6Addr, Shutdown, SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::time::Duration;

use anyhow::{Context as _, Result};

use super::protocol::{
    Breakpoint, Command, Event, Events, Handle, Input, StackFrame, VarRef, Variable, emit,
};

/// A folder on the server (or in the container) and where it is here.
#[derive(Clone, Debug, PartialEq)]
pub struct Mapping {
    pub remote: String,
    pub local: PathBuf,
}

/// Xdebug's contexts, the same for every frame.
const CONTEXTS: [&str; 3] = ["Locals", "Superglobals", "Constants"];

/// Listens on `addresses` (the first must work; the port of the first is
/// used for the others) and returns the port listened on.
pub fn listen(
    addresses: &[SocketAddr],
    mappings: Vec<Mapping>,
    breakpoints: Vec<(PathBuf, Vec<(u32, Breakpoint)>)>,
    events: Events,
) -> Result<(Handle, u16)> {
    let first = addresses.first().context("no address to listen on")?;
    let listener = TcpListener::bind(first).with_context(|| format!("listening on {first}"))?;
    let port = listener.local_addr()?.port();
    let mut listeners = vec![listener];
    for address in &addresses[1..] {
        match TcpListener::bind(SocketAddr::new(address.ip(), port)) {
            Ok(listener) => listeners.push(listener),
            Err(err) => log::debug!("Xdebug: not listening on {address}: {err}"),
        }
    }
    let (tx, rx) = mpsc::channel();
    let stop = Arc::new(AtomicBool::new(false));
    // Where to connect to wake each listener when the session ends.
    let mut wake = Vec::new();
    for listener in listeners {
        let (tx, stop) = (tx.clone(), stop.clone());
        if let Ok(mut addr) = listener.local_addr() {
            if addr.ip().is_unspecified() {
                addr.set_ip(match addr {
                    SocketAddr::V4(_) => Ipv4Addr::LOCALHOST.into(),
                    SocketAddr::V6(_) => Ipv6Addr::LOCALHOST.into(),
                });
            }
            wake.push(addr);
        }
        // Blocks until a connection comes; the end of the session makes
        // one, after which the loop sees `stop`.
        std::thread::spawn(move || {
            while !stop.load(Ordering::Relaxed) {
                match listener.accept() {
                    Ok(_) if stop.load(Ordering::Relaxed) => break,
                    Ok((stream, _)) => {
                        if tx.send(Input::Connected(stream)).is_err() {
                            return;
                        }
                    }
                    Err(_) => std::thread::sleep(Duration::from_millis(500)),
                }
            }
        });
    }
    let reader_tx = tx.clone();
    std::thread::spawn(move || {
        let mut manager = Manager {
            tx: reader_tx,
            events,
            mappings,
            breakpoints: breakpoints.into_iter().collect(),
            active: None,
            queue: VecDeque::new(),
            next_id: 1,
        };
        while let Ok(input) = rx.recv() {
            match input {
                Input::Command(Command::Quit) => break,
                input => manager.handle(input),
            }
        }
        stop.store(true, Ordering::Relaxed);
        for addr in wake {
            _ = TcpStream::connect_timeout(&addr, Duration::from_millis(200));
        }
        if let Some(conn) = manager.active.take() {
            let _ = conn.out.shutdown(Shutdown::Both);
        }
        for stream in manager.queue.drain(..) {
            let _ = stream.shutdown(Shutdown::Both);
        }
        emit(&manager.events, Event::Closed(None));
    });
    Ok((Handle { tx }, port))
}

/// Reads one `length NUL xml NUL` packet.
pub fn read_packet(input: &mut impl BufRead) -> io::Result<Option<String>> {
    let mut length = Vec::new();
    if input.read_until(0, &mut length)? == 0 {
        return Ok(None);
    }
    length.pop();
    let length: usize = std::str::from_utf8(&length)
        .ok()
        .and_then(|s| s.trim().parse().ok())
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "bad DBGp packet length"))?;
    let mut body = vec![0; length + 1];
    input.read_exact(&mut body)?;
    body.pop();
    Ok(Some(String::from_utf8_lossy(&body).into_owned()))
}

enum Pending {
    Ignore,
    Breakpoint(PathBuf, u32),
    Continue,
    Stack,
    Children(u64, i64, i64),
    /// An expression, the frame depth it was read in, and whether it was
    /// read as a variable (`property_get`), which falls back to `eval`.
    Evaluate(u64, String, i64, bool),
    Stop,
}

struct Connection {
    id: u64,
    out: TcpStream,
    transaction: u32,
    pending: HashMap<u32, Pending>,
    /// Xdebug's id of each breakpoint set.
    breakpoint_ids: HashMap<(PathBuf, u32), String>,
    started: bool,
}

impl Connection {
    fn send(&mut self, command: &str, args: &str, data: Option<&str>, pending: Pending) {
        self.transaction += 1;
        self.pending.insert(self.transaction, pending);
        let mut line = format!("{command} -i {}{args}", self.transaction);
        if let Some(data) = data {
            line.push_str(" -- ");
            line.push_str(&base64_encode(data.as_bytes()));
        }
        line.push('\0');
        let _ = self.out.write_all(line.as_bytes());
    }
}

struct Manager {
    tx: mpsc::Sender<Input>,
    events: Events,
    mappings: Vec<Mapping>,
    breakpoints: BTreeMap<PathBuf, Vec<(u32, Breakpoint)>>,
    active: Option<Connection>,
    queue: VecDeque<TcpStream>,
    next_id: u64,
}

impl Manager {
    fn handle(&mut self, input: Input) {
        match input {
            Input::Connected(stream) => {
                if self.active.is_none() {
                    self.begin(stream);
                } else {
                    self.queue.push_back(stream);
                    emit(
                        &self.events,
                        Event::Status(format!("{} more PHP request(s) waiting", self.queue.len())),
                    );
                }
            }
            Input::Packet(id, xml) if self.active.as_ref().is_some_and(|c| c.id == id) => {
                self.packet(&xml)
            }
            Input::Disconnected(id) if self.active.as_ref().is_some_and(|c| c.id == id) => {
                self.finish("Request finished");
            }
            Input::Command(command) => self.command(command),
            _ => {}
        }
    }

    fn begin(&mut self, stream: TcpStream) {
        let id = self.next_id;
        self.next_id += 1;
        let Ok(reader) = stream.try_clone() else {
            return;
        };
        let tx = self.tx.clone();
        std::thread::spawn(move || {
            let mut input = BufReader::new(reader);
            while let Ok(Some(packet)) = read_packet(&mut input) {
                if tx.send(Input::Packet(id, packet)).is_err() {
                    return;
                }
            }
            let _ = tx.send(Input::Disconnected(id));
        });
        self.active = Some(Connection {
            id,
            out: stream,
            transaction: 0,
            pending: HashMap::new(),
            breakpoint_ids: HashMap::new(),
            started: false,
        });
    }

    /// Ends the current request and takes the next waiting one.
    fn finish(&mut self, message: &str) {
        if let Some(conn) = self.active.take() {
            let _ = conn.out.shutdown(Shutdown::Both);
            emit(&self.events, Event::Ended(message.to_string()));
        }
        if let Some(next) = self.queue.pop_front() {
            self.begin(next);
        }
    }

    fn set_breakpoint(
        conn: &mut Connection,
        mappings: &[Mapping],
        path: &Path,
        row: u32,
        spec: &Breakpoint,
    ) {
        let (args, condition) = breakpoint_args(&to_remote(path, mappings), row, spec);
        conn.send(
            "breakpoint_set",
            &args,
            condition.as_deref(),
            Pending::Breakpoint(path.to_path_buf(), row),
        );
    }

    fn command(&mut self, command: Command) {
        let old = match &command {
            Command::Breakpoints(path, specs) => self
                .breakpoints
                .insert(path.clone(), specs.clone())
                .unwrap_or_default(),
            _ => Vec::new(),
        };
        let Some(conn) = self.active.as_mut() else {
            return;
        };
        let step = |conn: &mut Connection, events: &Events, name: &str| {
            conn.send(name, "", None, Pending::Continue);
            emit(events, Event::Running);
        };
        match command {
            Command::Resume => step(conn, &self.events, "run"),
            Command::StepOver => step(conn, &self.events, "step_over"),
            Command::StepInto => step(conn, &self.events, "step_into"),
            Command::StepOut => step(conn, &self.events, "step_out"),
            Command::Stop | Command::Quit => conn.send("stop", "", None, Pending::Stop),
            Command::Breakpoints(path, specs) => {
                if !conn.started {
                    return;
                }
                for (row, spec) in &specs {
                    // Unchanged: set already (or refused, or its answer is
                    // on the way).
                    if old.iter().any(|(r, s)| r == row && s == spec) {
                        continue;
                    }
                    // Changed: Xdebug cannot change a condition, so the
                    // breakpoint is set again.
                    if let Some(id) = conn.breakpoint_ids.remove(&(path.clone(), *row)) {
                        conn.send(
                            "breakpoint_remove",
                            &format!(" -d {id}"),
                            None,
                            Pending::Ignore,
                        );
                    }
                    Self::set_breakpoint(conn, &self.mappings, &path, *row, spec);
                }
                let gone: Vec<(PathBuf, u32)> = conn
                    .breakpoint_ids
                    .keys()
                    .filter(|(p, row)| *p == path && !specs.iter().any(|(r, _)| r == row))
                    .cloned()
                    .collect();
                for key in gone {
                    if let Some(id) = conn.breakpoint_ids.remove(&key) {
                        conn.send(
                            "breakpoint_remove",
                            &format!(" -d {id}"),
                            None,
                            Pending::Ignore,
                        );
                    }
                }
            }
            Command::Scopes(frame) => {
                let vars = CONTEXTS
                    .iter()
                    .enumerate()
                    .map(|(context, name)| Variable {
                        name: name.to_string(),
                        value: String::new(),
                        kind: String::new(),
                        children: Some(VarRef::Dbgp {
                            depth: frame as i64,
                            context: context as i64,
                            fullname: None,
                        }),
                    })
                    .collect();
                emit(&self.events, Event::Scopes { frame, vars });
            }
            Command::Children(
                request,
                VarRef::Dbgp {
                    depth,
                    context,
                    fullname,
                },
            ) => match fullname {
                None => conn.send(
                    "context_get",
                    &format!(" -d {depth} -c {context}"),
                    None,
                    Pending::Children(request, depth, context),
                ),
                Some(name) => conn.send(
                    "property_get",
                    &format!(" -d {depth} -c {context} -n {}", quote(&name)),
                    None,
                    Pending::Children(request, depth, context),
                ),
            },
            Command::Children(request, _) => emit(
                &self.events,
                Event::Children {
                    request,
                    vars: Vec::new(),
                },
            ),
            // A variable is read in the selected frame, and can be
            // expanded; anything else is run by `eval`, in the top frame.
            Command::Evaluate(request, frame, expression) => {
                if is_property_path(&expression) {
                    conn.send(
                        "property_get",
                        &format!(" -d {frame} -n {}", quote(&expression)),
                        None,
                        Pending::Evaluate(request, expression.clone(), frame as i64, true),
                    );
                } else {
                    conn.send(
                        "eval",
                        "",
                        Some(&expression),
                        Pending::Evaluate(request, expression.clone(), 0, false),
                    );
                }
            }
        }
    }

    fn packet(&mut self, xml: &str) {
        let Ok(doc) = roxmltree::Document::parse(xml) else {
            log::warn!("Xdebug: unreadable packet");
            return;
        };
        let root = doc.root_element();
        match root.tag_name().name() {
            "init" => self.init(root),
            "response" => self.response(root),
            "stream" => {
                let text = String::from_utf8_lossy(&base64_decode(&text_of(root))).into_owned();
                emit(
                    &self.events,
                    Event::Output {
                        text,
                        error: root.attribute("type") == Some("stderr"),
                    },
                );
            }
            _ => {}
        }
    }

    fn init(&mut self, init: roxmltree::Node) {
        let Some(conn) = self.active.as_mut() else {
            return;
        };
        let file = init.attribute("fileuri").unwrap_or("");
        let title = to_local(file, &self.mappings)
            .and_then(|p| p.file_name().map(|n| n.to_string_lossy().to_string()))
            .unwrap_or_else(|| file.to_string());
        emit(&self.events, Event::Started(format!("PHP: {title}")));
        conn.send(
            "feature_set",
            " -n max_children -v 200",
            None,
            Pending::Ignore,
        );
        conn.send("feature_set", " -n max_data -v 8192", None, Pending::Ignore);
        conn.send("feature_set", " -n max_depth -v 1", None, Pending::Ignore);
        for (path, specs) in &self.breakpoints {
            for (row, spec) in specs {
                Self::set_breakpoint(conn, &self.mappings, path, *row, spec);
            }
        }
        conn.started = true;
        conn.send("run", "", None, Pending::Continue);
        emit(&self.events, Event::Running);
    }

    fn response(&mut self, response: roxmltree::Node) {
        let Some(conn) = self.active.as_mut() else {
            return;
        };
        let transaction = response
            .attribute("transaction_id")
            .and_then(|t| t.parse().ok())
            .unwrap_or(0);
        let pending = conn.pending.remove(&transaction).unwrap_or(Pending::Ignore);
        if let Some(error) = response.children().find(|n| n.has_tag_name("error")) {
            let message = text_of(
                error
                    .children()
                    .find(|n| n.has_tag_name("message"))
                    .unwrap_or(error),
            );
            let message = if message.trim().is_empty() {
                format!("Xdebug error {}", error.attribute("code").unwrap_or("?"))
            } else {
                message.trim().to_string()
            };
            match pending {
                // Not a variable Xdebug knows by that name (a superglobal,
                // say): try it as code.
                Pending::Evaluate(request, expression, _, true) => conn.send(
                    "eval",
                    "",
                    Some(&expression),
                    Pending::Evaluate(request, expression.clone(), 0, false),
                ),
                Pending::Evaluate(request, ..) => emit(
                    &self.events,
                    Event::Evaluated {
                        request,
                        result: Err(message),
                    },
                ),
                Pending::Children(request, ..) => emit(
                    &self.events,
                    Event::Children {
                        request,
                        vars: Vec::new(),
                    },
                ),
                Pending::Breakpoint(path, row) => emit(
                    &self.events,
                    Event::Breakpoint {
                        path,
                        row,
                        error: message,
                    },
                ),
                _ => emit(
                    &self.events,
                    Event::Output {
                        text: format!("{message}\n"),
                        error: true,
                    },
                ),
            }
            return;
        }
        match pending {
            Pending::Ignore => {}
            Pending::Breakpoint(path, row) => {
                if let Some(id) = response.attribute("id") {
                    conn.breakpoint_ids.insert((path, row), id.to_string());
                }
            }
            Pending::Continue => match response.attribute("status") {
                Some("break") => conn.send("stack_get", "", None, Pending::Stack),
                Some("stopping") => conn.send("stop", "", None, Pending::Stop),
                Some("stopped") => self.finish("Request finished"),
                _ => {}
            },
            Pending::Stop => self.finish("Request finished"),
            Pending::Stack => {
                let frames = response
                    .children()
                    .filter(|n| n.has_tag_name("stack"))
                    .map(|n| {
                        let file = n.attribute("filename").unwrap_or("");
                        StackFrame {
                            id: n
                                .attribute("level")
                                .and_then(|l| l.parse().ok())
                                .unwrap_or(0),
                            name: n.attribute("where").unwrap_or("").to_string(),
                            path: to_local(file, &self.mappings),
                            source: file.to_string(),
                            line: n
                                .attribute("lineno")
                                .and_then(|l| l.parse::<u32>().ok())
                                .unwrap_or(1)
                                .saturating_sub(1),
                        }
                    })
                    .collect();
                emit(
                    &self.events,
                    Event::Stopped {
                        frames,
                        reason: "breakpoint".into(),
                    },
                );
            }
            Pending::Children(request, depth, context) => {
                // context_get lists the properties; property_get wraps them
                // in the property asked for.
                let parent = if response.attribute("command") == Some("property_get") {
                    response.children().find(|n| n.has_tag_name("property"))
                } else {
                    Some(response)
                };
                let vars = parent
                    .into_iter()
                    .flat_map(|p| p.children().filter(|n| n.has_tag_name("property")))
                    .map(|n| variable(n, depth, context, None))
                    .collect();
                emit(&self.events, Event::Children { request, vars });
            }
            Pending::Evaluate(request, expression, depth, _) => {
                let result = match response.children().find(|n| n.has_tag_name("property")) {
                    Some(n) => Ok(variable(n, depth, 0, Some(&expression))),
                    None => Err("no result".to_string()),
                };
                emit(&self.events, Event::Evaluated { request, result });
            }
        }
    }
}

fn text_of(node: roxmltree::Node) -> String {
    node.children()
        .filter(|n| n.is_text())
        .filter_map(|n| n.text())
        .collect()
}

fn variable(node: roxmltree::Node, depth: i64, context: i64, name: Option<&str>) -> Variable {
    let attr = |name: &str| node.attribute(name).unwrap_or("");
    let text = text_of(node);
    let raw = if attr("encoding") == "base64" {
        String::from_utf8_lossy(&base64_decode(text.trim())).into_owned()
    } else {
        text
    };
    let kind = attr("type");
    let value = match kind {
        "string" => {
            let mut s: String = raw.chars().take(2000).collect();
            if attr("size")
                .parse::<usize>()
                .is_ok_and(|size| size > raw.len())
            {
                s.push('…');
            }
            format!("\"{s}\"")
        }
        "bool" => if raw.trim() == "1" { "true" } else { "false" }.to_string(),
        "null" => "null".to_string(),
        "array" => format!("array({})", attr("numchildren")),
        "object" => attr("classname").to_string(),
        "uninitialized" => "uninitialized".to_string(),
        _ => raw,
    };
    let fullname = attr("fullname");
    let has_children = attr("children") == "1" && !fullname.is_empty();
    Variable {
        name: name.unwrap_or(attr("name")).to_string(),
        value,
        kind: if kind == "object" {
            "object".into()
        } else {
            kind.to_string()
        },
        children: has_children.then(|| VarRef::Dbgp {
            depth,
            context,
            fullname: Some(fullname.to_string()),
        }),
    }
}

/// `breakpoint_set`'s arguments for a breakpoint, and its condition (sent
/// as the command's data). Xdebug stops only when the condition gives
/// exactly `true`, hence the cast.
fn breakpoint_args(uri: &str, row: u32, spec: &Breakpoint) -> (String, Option<String>) {
    let kind = if spec.condition.is_empty() {
        "line"
    } else {
        "conditional"
    };
    let mut args = format!(" -t {kind} -f {uri} -n {}", row + 1);
    if let Some((op, n)) = spec.hit_condition() {
        args.push_str(&format!(" -h {n} -o {op}"));
    }
    let condition = (!spec.condition.is_empty()).then(|| format!("(bool)({})", spec.condition));
    (args, condition)
}

/// A plain variable, maybe with properties and keys: `$a`, `$this->x`,
/// `$a['k'][0]`. Such is read with `property_get`.
fn is_property_path(expression: &str) -> bool {
    let Some(rest) = expression.trim().strip_prefix('$') else {
        return false;
    };
    let chars: Vec<char> = rest.chars().collect();
    let name = |i: &mut usize| {
        let start = *i;
        while *i < chars.len() && (chars[*i].is_alphanumeric() || chars[*i] == '_') {
            *i += 1;
        }
        *i > start
    };
    let mut i = 0;
    if !name(&mut i) {
        return false;
    }
    while i < chars.len() {
        if chars[i] == '-' && chars.get(i + 1) == Some(&'>') {
            i += 2;
            if !name(&mut i) {
                return false;
            }
        } else if chars[i] == '[' {
            let Some(close) = (i + 1..chars.len()).find(|&j| chars[j] == ']') else {
                return false;
            };
            let key: String = chars[i + 1..close].iter().collect();
            let quoted = key.len() >= 2
                && ((key.starts_with('\'') && key.ends_with('\''))
                    || (key.starts_with('"') && key.ends_with('"')));
            if !(quoted || (!key.is_empty() && key.chars().all(|c| c.is_ascii_digit()))) {
                return false;
            }
            i = close + 1;
        } else {
            return false;
        }
    }
    true
}

/// A DBGp argument in double quotes.
fn quote(value: &str) -> String {
    format!("\"{}\"", value.replace('\\', "\\\\").replace('"', "\\\""))
}

/// The local file for a `file://` URI from Xdebug.
pub fn to_local(uri: &str, mappings: &[Mapping]) -> Option<PathBuf> {
    local_path(uri, mappings, cfg!(windows))
}

/// [`to_local`]; `windows`: Devixar runs on Windows.
fn local_path(uri: &str, mappings: &[Mapping], windows: bool) -> Option<PathBuf> {
    let path = percent_decode(uri.strip_prefix("file://")?);
    for mapping in mappings {
        let remote = mapping.remote.trim_end_matches('/');
        if let Some(rest) = path.strip_prefix(remote)
            && (rest.is_empty() || rest.starts_with('/'))
        {
            // Part by part, so the local separators are the system's own.
            let mut local = mapping.local.clone();
            local.extend(rest.split('/').filter(|part| !part.is_empty()));
            return Some(local);
        }
    }
    // PHP on this computer: `file:///C:/xampp/a.php` on Windows.
    crate::lsp::path_text(uri, windows).map(PathBuf::from)
}

/// The `file://` URI Xdebug knows a local file by.
pub fn to_remote(path: &Path, mappings: &[Mapping]) -> String {
    remote_uri(path, mappings, cfg!(windows))
}

/// [`to_remote`]; `windows`: Devixar runs on Windows.
fn remote_uri(path: &Path, mappings: &[Mapping], windows: bool) -> String {
    for mapping in mappings {
        if let Ok(rest) = path.strip_prefix(&mapping.local) {
            // The server's `/` between the parts, whatever separates them
            // here: `src\a.php` on Windows is `src/a.php` in the container.
            let rest: Vec<String> = rest
                .components()
                .map(|part| part.as_os_str().to_string_lossy().into_owned())
                .collect();
            let remote = mapping.remote.trim_end_matches('/');
            let joined = if rest.is_empty() {
                remote.to_string()
            } else {
                format!("{remote}/{}", rest.join("/"))
            };
            return format!("file://{}", percent_encode(&joined));
        }
    }
    crate::lsp::uri_text(&path.to_string_lossy(), windows)
}

fn percent_encode(path: &str) -> String {
    let mut out = String::new();
    for byte in path.bytes() {
        if byte.is_ascii_alphanumeric() || b"-._~/".contains(&byte) {
            out.push(byte as char);
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

fn percent_decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && let Some(byte) = text
                .get(i + 1..i + 3)
                .and_then(|h| u8::from_str_radix(h, 16).ok())
        {
            out.push(byte);
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

const BASE64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

fn base64_encode(data: &[u8]) -> String {
    let mut out = String::new();
    for chunk in data.chunks(3) {
        let n = chunk
            .iter()
            .enumerate()
            .fold(0u32, |n, (i, b)| n | (*b as u32) << (16 - 8 * i));
        for i in 0..4 {
            if i <= chunk.len() {
                out.push(BASE64[(n >> (18 - 6 * i) & 63) as usize] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

fn base64_decode(text: &str) -> Vec<u8> {
    let mut out = Vec::new();
    let (mut buffer, mut bits) = (0u32, 0);
    for c in text.bytes() {
        let Some(value) = BASE64.iter().position(|b| *b == c) else {
            continue;
        };
        buffer = buffer << 6 | value as u32;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((buffer >> bits) as u8);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use std::io::{BufReader, Read as _, Write as _};
    use std::net::{SocketAddr, TcpStream};
    use std::path::{Path, PathBuf};
    use std::time::Duration;

    use super::{
        Mapping, base64_decode, base64_encode, breakpoint_args, is_property_path, listen, to_local,
        to_remote,
    };
    use crate::debugger::protocol::{Breakpoint, Command, Event, VarRef};

    #[test]
    fn breakpoints_with_conditions_and_hit_counts() {
        let plain = breakpoint_args("file:///a.php", 2, &Breakpoint::default());
        assert_eq!(plain, (" -t line -f file:///a.php -n 3".to_string(), None));
        let spec = Breakpoint {
            condition: "$i > 2".into(),
            hit: "% 3".into(),
            log: String::new(),
        };
        assert_eq!(
            breakpoint_args("file:///a.php", 0, &spec),
            (
                " -t conditional -f file:///a.php -n 1 -h 3 -o %".to_string(),
                Some("(bool)($i > 2)".to_string())
            )
        );
    }

    #[test]
    fn plain_variables_are_read_as_variables() {
        for yes in ["$a", "$this->name", "$a['k'][0]", "$_GET[\"id\"]", " $x "] {
            assert!(is_property_path(yes), "{yes}");
        }
        for no in ["$a + 1", "count($a)", "a", "$", "$a->", "$a[$k]", "$a[]"] {
            assert!(!is_property_path(no), "{no}");
        }
    }

    #[test]
    fn base64_round_trips() {
        for text in ["", "a", "ab", "abc", "$x['y'] + 1", "ünï"] {
            assert_eq!(
                base64_decode(&base64_encode(text.as_bytes())),
                text.as_bytes(),
                "{text}"
            );
        }
        assert_eq!(base64_encode(b"hello"), "aGVsbG8=");
    }

    #[test]
    fn maps_paths_both_ways() {
        let maps = vec![Mapping {
            remote: "/var/www/html".into(),
            local: PathBuf::from("/home/me/site"),
        }];
        assert_eq!(
            to_local("file:///var/www/html/web/my%20file.php", &maps),
            Some(PathBuf::from("/home/me/site/web/my file.php"))
        );
        assert_eq!(
            to_remote(Path::new("/home/me/site/web/my file.php"), &maps),
            "file:///var/www/html/web/my%20file.php"
        );
        assert_eq!(
            to_local("file:///var/www/htmlx/a.php", &maps),
            Some(PathBuf::from("/var/www/htmlx/a.php"))
        );
        assert_eq!(
            to_remote(Path::new("/tmp/a.php"), &maps),
            "file:///tmp/a.php"
        );
    }

    #[test]
    fn windows_paths_for_php_on_this_computer() {
        use super::{local_path, remote_uri};
        // XAMPP and the like: no mapping, Xdebug writes the drive.
        assert_eq!(
            remote_uri(Path::new(r"C:\xampp\htdocs\my file.php"), &[], true),
            "file:///C:/xampp/htdocs/my%20file.php"
        );
        assert_eq!(
            local_path("file:///C:/xampp/htdocs/my%20file.php", &[], true),
            Some(PathBuf::from(r"C:\xampp\htdocs\my file.php"))
        );
        assert_eq!(
            local_path("file:///c%3A/xampp/a.php", &[], true),
            Some(PathBuf::from(r"C:\xampp\a.php"))
        );
    }

    /// Plays Xdebug's side of a session against the listener.
    #[test]
    fn talks_to_an_xdebug_engine() {
        let (events_tx, events) = smol::channel::unbounded();
        let maps = vec![Mapping {
            remote: "/var/www/html".into(),
            local: PathBuf::from("/home/me/site"),
        }];
        let breakpoints = vec![(
            PathBuf::from("/home/me/site/index.php"),
            vec![(3, Breakpoint::default())],
        )];
        let address: SocketAddr = "127.0.0.1:0".parse().unwrap();
        let (handle, port) = listen(&[address], maps, breakpoints, events_tx).unwrap();

        let engine = std::thread::spawn(move || {
            let mut stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            let send = |stream: &mut TcpStream, xml: &str| {
                let xml = format!("<?xml version=\"1.0\" encoding=\"iso-8859-1\"?>\n{xml}");
                stream
                    .write_all(format!("{}\0{xml}\0", xml.len()).as_bytes())
                    .unwrap();
            };
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut next = || {
                let mut command = Vec::new();
                loop {
                    let mut byte = [0];
                    reader.read_exact(&mut byte).unwrap();
                    if byte[0] == 0 {
                        break;
                    }
                    command.push(byte[0]);
                }
                String::from_utf8(command).unwrap()
            };
            let id = |command: &str| {
                command
                    .split(" -i ")
                    .nth(1)
                    .unwrap()
                    .split(' ')
                    .next()
                    .unwrap()
                    .to_string()
            };
            send(
                &mut stream,
                r#"<init xmlns="urn:debugger_protocol_v1" fileuri="file:///var/www/html/index.php" language="PHP" protocol_version="1.0"/>"#,
            );
            let mut seen = Vec::new();
            loop {
                let command = next();
                seen.push(command.clone());
                let i = id(&command);
                if command.starts_with("feature_set") {
                    send(
                        &mut stream,
                        &format!(
                            r#"<response command="feature_set" transaction_id="{i}" success="1"/>"#
                        ),
                    );
                } else if command.starts_with("breakpoint_set") {
                    send(
                        &mut stream,
                        &format!(
                            r#"<response command="breakpoint_set" transaction_id="{i}" id="77"/>"#
                        ),
                    );
                } else if command.starts_with("run") {
                    send(
                        &mut stream,
                        &format!(
                            r#"<response command="run" transaction_id="{i}" status="break" reason="ok"/>"#
                        ),
                    );
                    break;
                }
            }
            let command = next();
            assert!(command.starts_with("stack_get"), "{command}");
            send(
                &mut stream,
                &format!(
                    r#"<response command="stack_get" transaction_id="{}"><stack where="add" level="0" type="file" filename="file:///var/www/html/index.php" lineno="4"/><stack where="{{main}}" level="1" type="file" filename="file:///var/www/html/index.php" lineno="9"/></response>"#,
                    id(&command)
                ),
            );
            let command = next();
            assert!(
                command.starts_with("context_get") && command.ends_with("-d 0 -c 0"),
                "{command}"
            );
            send(
                &mut stream,
                &format!(
                    r#"<response command="context_get" transaction_id="{}" context="0"><property name="$a" fullname="$a" type="int"><![CDATA[1]]></property><property name="$b" fullname="$b" type="array" children="1" numchildren="2"></property><property name="$s" fullname="$s" type="string" size="2" encoding="base64"><![CDATA[aGk=]]></property></response>"#,
                    id(&command)
                ),
            );
            let command = next();
            assert!(
                command.contains("property_get") && command.contains(r#"-n "$b""#),
                "{command}"
            );
            send(
                &mut stream,
                &format!(
                    r#"<response command="property_get" transaction_id="{}"><property name="$b" fullname="$b" type="array" children="1" numchildren="2"><property name="x" fullname="$b['x']" type="int"><![CDATA[2]]></property><property name="y" fullname="$b['y']" type="bool"><![CDATA[0]]></property></property></response>"#,
                    id(&command)
                ),
            );
            // A condition added to the breakpoint: set again, as Xdebug
            // cannot change one.
            let command = next();
            assert!(
                command.starts_with("breakpoint_remove") && command.ends_with(" -d 77"),
                "{command}"
            );
            send(
                &mut stream,
                &format!(
                    r#"<response command="breakpoint_remove" transaction_id="{}"/>"#,
                    id(&command)
                ),
            );
            let command = next();
            assert!(
                command.starts_with("breakpoint_set")
                    && command.contains(
                        " -t conditional -f file:///var/www/html/index.php -n 4 -h 2 -o >="
                    ),
                "{command}"
            );
            let data = command.rsplit(" -- ").next().unwrap();
            assert_eq!(base64_decode(data), b"(bool)($a > 1)");
            send(
                &mut stream,
                &format!(
                    r#"<response command="breakpoint_set" transaction_id="{}" id="78"/>"#,
                    id(&command)
                ),
            );
            // A new one, which the engine refuses.
            let command = next();
            assert!(
                command.starts_with("breakpoint_set") && command.ends_with(" -n 6"),
                "{command}"
            );
            send(
                &mut stream,
                &format!(
                    r#"<response command="breakpoint_set" transaction_id="{}"><error code="200"><message><![CDATA[no such line]]></message></error></response>"#,
                    id(&command)
                ),
            );
            // A watch on a variable: read in the selected frame, then run
            // as code when Xdebug has no variable of that name.
            let command = next();
            assert!(
                command.starts_with("property_get")
                    && command.ends_with(r#" -d 1 -n "$_GET['id']""#),
                "{command}"
            );
            send(
                &mut stream,
                &format!(
                    r#"<response command="property_get" transaction_id="{}"><error code="300"><message><![CDATA[can not get property]]></message></error></response>"#,
                    id(&command)
                ),
            );
            let command = next();
            assert!(command.starts_with("eval"), "{command}");
            send(
                &mut stream,
                &format!(
                    r#"<response command="eval" transaction_id="{}"><property type="string" size="1" encoding="base64"><![CDATA[Nw==]]></property></response>"#,
                    id(&command)
                ),
            );
            let command = next();
            assert!(command.starts_with("step_over"), "{command}");
            send(
                &mut stream,
                &format!(
                    r#"<response command="step_over" transaction_id="{}" status="stopping" reason="ok"/>"#,
                    id(&command)
                ),
            );
            let command = next();
            assert!(command.starts_with("stop"), "{command}");
            send(
                &mut stream,
                &format!(
                    r#"<response command="stop" transaction_id="{}" status="stopped" reason="ok"/>"#,
                    id(&command)
                ),
            );
            seen
        });

        let next = || {
            smol::block_on(async {
                smol::future::or(async { events.recv().await.ok() }, async {
                    smol::Timer::after(Duration::from_secs(5)).await;
                    None
                })
                .await
            })
            .expect("an event")
        };
        assert_eq!(next(), Event::Started("PHP: index.php".into()));
        assert_eq!(next(), Event::Running);
        let Event::Stopped { frames, .. } = next() else {
            panic!("not stopped")
        };
        assert_eq!(frames[0].name, "add");
        assert_eq!(
            frames[0].path.as_deref(),
            Some(Path::new("/home/me/site/index.php"))
        );
        assert_eq!(frames[0].line, 3);
        handle.send(Command::Scopes(0));
        let Event::Scopes { vars, .. } = next() else {
            panic!("no scopes")
        };
        assert_eq!(vars[0].name, "Locals");
        handle.send(Command::Children(1, vars[0].children.clone().unwrap()));
        let Event::Children { request: 1, vars } = next() else {
            panic!("no locals")
        };
        assert_eq!((vars[0].name.as_str(), vars[0].value.as_str()), ("$a", "1"));
        assert_eq!(vars[1].value, "array(2)");
        assert_eq!(vars[2].value, "\"hi\"");
        assert_eq!(
            vars[1].children,
            Some(VarRef::Dbgp {
                depth: 0,
                context: 0,
                fullname: Some("$b".into())
            })
        );
        handle.send(Command::Children(2, vars[1].children.clone().unwrap()));
        let Event::Children { request: 2, vars } = next() else {
            panic!("no children")
        };
        assert_eq!((vars[0].name.as_str(), vars[0].value.as_str()), ("x", "2"));
        assert_eq!(vars[1].value, "false");
        let index = PathBuf::from("/home/me/site/index.php");
        let condition = Breakpoint {
            condition: "$a > 1".into(),
            hit: ">= 2".into(),
            log: String::new(),
        };
        handle.send(Command::Breakpoints(
            index.clone(),
            vec![(3, condition), (5, Breakpoint::default())],
        ));
        assert_eq!(
            next(),
            Event::Breakpoint {
                path: index,
                row: 5,
                error: "no such line".into()
            }
        );
        handle.send(Command::Evaluate(9, 1, "$_GET['id']".into()));
        let Event::Evaluated { request: 9, result } = next() else {
            panic!("no watch value")
        };
        let watch = result.unwrap();
        assert_eq!(
            (watch.name.as_str(), watch.value.as_str()),
            ("$_GET['id']", "\"7\"")
        );
        handle.send(Command::StepOver);
        assert_eq!(next(), Event::Running);
        assert_eq!(next(), Event::Ended("Request finished".into()));
        let seen = engine.join().unwrap();
        assert!(
            seen.iter().any(|c| c.starts_with("breakpoint_set")
                && c.ends_with("-t line -f file:///var/www/html/index.php -n 4")),
            "{seen:?}"
        );
        handle.send(Command::Quit);
        assert_eq!(next(), Event::Closed(None));
    }
}
