//! A Model Context Protocol client (MCP, <https://modelcontextprotocol.io>):
//! starts a server program (such as the memory server), talks JSON-RPC
//! on its stdin and stdout, and exposes its tools to the model.
//!
//! Two uses: Devixar's own agent ([`crate::builtin_agent`]) starts the
//! `[[mcp_servers]]` of settings.toml with the session and calls their tools
//! itself, and the Agent tool window's agents are told about them in
//! `session/new`, so Claude Code, Gemini CLI and the like run them
//! themselves (their `origin` is "config").
//!
//! ```toml
//! [[mcp_servers]]
//! name = "memory"
//! command = "npx -y @modelcontextprotocol/server-memory"
//! # cwd = "."         # the project folder by default
//! # env = { LOG_LEVEL = "info" }
//! # disabled = false
//! ```

use std::collections::BTreeMap;
use std::io::{BufRead as _, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::{Context as _, Result, anyhow};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

/// The protocol version asked for.
pub const PROTOCOL_VERSION: &str = "2025-06-18";

/// How long a server has to answer a request.
const TIMEOUT: Duration = Duration::from_secs(30);
/// Longer for `tools/list`: a server may have to prepare before it lists.
const LIST_TOOLS_TIMEOUT: Duration = Duration::from_secs(60);

/// A `[[mcp_servers]]` of settings.toml.
#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(default)]
pub struct ServerDef {
    /// As `mcpServers` names it to ACP agents, and as it is shown.
    pub name: String,
    /// The command that starts it, such as `npx -y @modelcontextprotocol/server-memory`.
    pub command: String,
    /// Working directory: `.` and empty are the project folder.
    pub cwd: String,
    /// Environment variables for the process.
    pub env: BTreeMap<String, String>,
    /// Turn it off without taking it out of settings.toml.
    pub disabled: bool,
}

impl ServerDef {
    /// The def as `session/new`'s `mcpServers` names it to an ACP agent,
    /// in the protocol's stdio form: v1 wants `command` an absolute path;
    /// v2 asks for it too, and its `type` is spelled "stdio" in both.
    pub fn to_acp(&self, _root: &Path) -> Option<Value> {
        let words = crate::platform::split_words(&self.command);
        let (program, args) = words.split_first()?;
        let path = crate::languages::which(program)?;
        Some(json!({
            "type": "stdio",
            "name": self.name,
            "command": path,
            "args": args,
            "env": self.env.iter().map(|(name, value)| json!({
                "name": name, "value": value
            })).collect::<Vec<_>>(),
        }))
    }

    /// A def from an entry of `session/new`'s `mcpServers` (the stdio
    /// form [`Self::to_acp`] makes): how an ACP client tells Devixar's own
    /// agent which servers to start. Other transports (http, sse) are not
    /// offered in its capabilities, so None.
    pub fn from_acp(entry: &Value) -> Option<Self> {
        if entry.get("type").and_then(Value::as_str).unwrap_or("stdio") != "stdio" {
            return None;
        }
        let name = entry.get("name")?.as_str()?.to_string();
        let program = entry.get("command")?.as_str()?;
        if name.is_empty() || program.is_empty() {
            return None;
        }
        let args = entry
            .get("args")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_str);
        let command = std::iter::once(program)
            .chain(args)
            .map(quote_word)
            .collect::<Vec<_>>()
            .join(" ");
        let env = entry
            .get("env")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|var| {
                Some((
                    var.get("name")?.as_str()?.to_string(),
                    var.get("value")?.as_str()?.to_string(),
                ))
            })
            .collect();
        Some(Self {
            name,
            command,
            env,
            ..Default::default()
        })
    }

    /// Its working directory, `root` for `.` and empty.
    pub fn cwd(&self, root: &Path) -> PathBuf {
        let text = self.cwd.trim();
        if text.is_empty() || text == "." {
            return root.to_path_buf();
        }
        let path = Path::new(text);
        if path.is_absolute() {
            path.to_path_buf()
        } else {
            root.join(path)
        }
    }

    fn split(&self) -> Result<(PathBuf, Vec<String>)> {
        let words = crate::platform::split_words(&self.command);
        let Some((program, args)) = words.split_first() else {
            return Err(anyhow!("the command is empty"));
        };
        let path =
            crate::languages::which(program).ok_or_else(|| anyhow!("{program} was not found"))?;
        Ok((path, args.to_vec()))
    }
}

/// Answers read from a server, by request id, for the requests waiting on
/// them: an error is `{"__error": message}`, and `(0, None)` says its
/// output closed.
type Answers = Arc<Mutex<Vec<(i64, Option<Value>)>>>;

/// A tool an MCP server offers, in the OpenAI form [`crate::ai_providers`]
/// sends to a model, with the server's name in the tool's name
/// (`memory__search_nodes`), so tools of several servers cannot collide.
#[derive(Clone, Debug, PartialEq)]
pub struct Tool {
    /// `server__name`, as the model calls it.
    pub call: String,
    pub description: String,
    /// Its input schema, as the model's API takes it.
    pub schema: Value,
}

/// One running MCP server, its tools listed.
pub struct Server {
    name: String,
    /// What it says about using its tools, in its answer to `initialize`.
    instructions: String,
    child: Child,
    stdin: ChildStdin,
    next_id: i64,
    pending: Answers,
}

impl Server {
    fn spawn(def: &ServerDef, root: &Path) -> Result<Self> {
        let (program, args) = def.split()?;
        let mut command = Command::new(&program);
        command
            .args(&args)
            .current_dir(def.cwd(root))
            .envs(&def.env)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        // An npm tool starts with `#!/usr/bin/env node`: its own folder
        // holds that node when nvm installed it.
        if let Some(dir) = program.parent() {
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
            .with_context(|| format!("starting {}", def.command))?;
        let stdin = child.stdin.take().ok_or_else(|| anyhow!("no stdin"))?;
        let stdout = child.stdout.take().ok_or_else(|| anyhow!("no stdout"))?;
        let stderr = child.stderr.take().ok_or_else(|| anyhow!("no stderr"))?;
        let name = def.name.clone();
        let stderr_name = name.clone();
        std::thread::Builder::new()
            .name(format!("mcp-stderr-{name}"))
            .spawn(move || {
                for line in BufReader::new(stderr).lines().map_while(Result::ok) {
                    log::debug!("[{stderr_name}] {line}");
                }
            })
            .ok();
        let pending = Arc::new(Mutex::new(Vec::new()));
        let mut this = Self {
            name,
            instructions: String::new(),
            child,
            stdin,
            next_id: 1,
            pending: pending.clone(),
        };
        this.read(stdout, pending);
        // The handshake, as the protocol wants it.
        let answer = this.request(
            "initialize",
            json!({
                "protocolVersion": PROTOCOL_VERSION,
                "capabilities": {},
                "clientInfo": {
                    "name": crate::APP_NAME,
                    "title": crate::APP_TITLE,
                    "version": crate::VERSION,
                },
            }),
            TIMEOUT,
        )?;
        this.instructions = answer["instructions"]
            .as_str()
            .unwrap_or_default()
            .trim()
            .to_string();
        _ = this.write(&json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }));
        Ok(this)
    }

    /// Reads its answers until its output closes.
    fn read(&self, stdout: std::process::ChildStdout, pending: Answers) {
        std::thread::Builder::new()
            .name(format!("mcp-read-{}", self.name))
            .spawn(move || {
                let mut reader = BufReader::new(stdout);
                let mut line = String::new();
                let mut closed = false;
                while !closed {
                    line.clear();
                    match reader.read_line(&mut line) {
                        Ok(0) | Err(_) => closed = true,
                        Ok(_) => {
                            let text = line.trim();
                            if text.is_empty() {
                                continue;
                            }
                            let Ok(message) = serde_json::from_str::<Value>(text) else {
                                continue;
                            };
                            let id = match message.get("id") {
                                Some(Value::Number(n)) => n.as_i64(),
                                Some(Value::String(s)) => s.parse().ok(),
                                _ => continue, // A notification, or a request of its own.
                            };
                            let Some(id) = id else { continue };
                            let answer = match message.get("result") {
                                Some(result) => Some(result.clone()),
                                None => Some(json!({})),
                            };
                            // An error is still an answer: take_answer looks.
                            let error = message
                                .get("error")
                                .and_then(|e| e.get("message").and_then(Value::as_str))
                                .map(str::to_string);
                            pending.lock().unwrap().push((
                                id,
                                error
                                    .map(|message| json!({ "__error": message }))
                                    .or(answer),
                            ));
                        }
                    }
                }
                // Nothing more will come: waiting requests get an error.
                pending.lock().unwrap().push((0, None));
            })
            .ok();
    }

    /// Sends a request and waits for its answer.
    fn request(&mut self, method: &str, params: Value, timeout: Duration) -> Result<Value> {
        let id = self.next_id;
        self.next_id += 1;
        self.write(&json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params }))?;
        let started = std::time::Instant::now();
        loop {
            let answer = {
                let mut pending = self.pending.lock().unwrap();
                match pending.iter().position(|(n, _)| *n == id) {
                    Some(at) => pending.remove(at).1,
                    None => {
                        // 0 is the reader's "its output closed".
                        if pending.iter().any(|(n, a)| *n == 0 && a.is_none()) {
                            return Err(anyhow!("{} ended before answering {}", self.name, method));
                        }
                        None
                    }
                }
            };
            if let Some(answer) = answer {
                if let Some(message) = answer.get("__error").and_then(Value::as_str) {
                    return Err(anyhow!("{method}: {message}"));
                }
                return Ok(answer);
            }
            if started.elapsed() > timeout {
                return Err(anyhow!(
                    "{} did not answer {} within {} s",
                    self.name,
                    method,
                    timeout.as_secs()
                ));
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    /// Writes one message as a line.
    fn write(&mut self, message: &Value) -> Result<()> {
        let mut line = serde_json::to_string(message).unwrap_or_default();
        line.push('\n');
        self.stdin
            .write_all(line.as_bytes())
            .with_context(|| format!("writing to {}", self.name))?;
        Ok(self.stdin.flush()?)
    }

    /// Its tools, from `tools/list`.
    fn tools(&mut self) -> Result<Vec<Tool>> {
        let answer = self.request("tools/list", json!({}), LIST_TOOLS_TIMEOUT)?;
        let tools = answer
            .get("tools")
            .and_then(Value::as_array)
            .ok_or_else(|| anyhow!("no `tools` list"))?;
        Ok(tools
            .iter()
            .filter_map(|tool| {
                let name = tool.get("name")?.as_str()?.to_string();
                if name.is_empty() {
                    return None;
                }
                Some(Tool {
                    call: format!("{}__{name}", self.name),
                    description: tool
                        .get("description")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_string(),
                    schema: tool.get("inputSchema").cloned().unwrap_or(json!({})),
                })
            })
            .collect())
    }

    /// Calls `tool` (its bare name) with `arguments`; the result's text
    /// blocks as one text, and the whole answer for what it shows.
    fn call(&mut self, tool: &str, arguments: &Value) -> Result<(String, Value)> {
        let answer = self.request(
            "tools/call",
            json!({ "name": tool, "arguments": arguments }),
            TIMEOUT,
        )?;
        if answer.get("isError").and_then(Value::as_bool) == Some(true) {
            let text = blocks_text(&answer);
            return Err(anyhow!(
                "{tool} failed{}",
                if text.is_empty() {
                    String::new()
                } else {
                    format!(": {text}")
                }
            ));
        }
        Ok((blocks_text(&answer), answer))
    }

    /// Closes its input and ends it.
    fn stop(&mut self) {
        _ = self.stdin.flush();
        _ = self.child.kill();
        _ = self.child.wait();
    }
}

/// `word` as [`crate::platform::split_words`] reads it back whole.
fn quote_word(word: &str) -> String {
    if !word.is_empty() && !word.contains(|c: char| c.is_whitespace() || c == '"' || c == '\'') {
        word.to_string()
    } else if word.contains('"') {
        format!("'{word}'")
    } else {
        format!("\"{word}\"")
    }
}

/// The text blocks of a `tools/call` answer, joined.
fn blocks_text(answer: &Value) -> String {
    answer
        .get("content")
        .and_then(Value::as_array)
        .map(|blocks| {
            blocks
                .iter()
                .filter_map(|block| block.get("text").and_then(Value::as_str))
                .collect::<Vec<_>>()
                .join("\n")
        })
        .unwrap_or_default()
}

/// The servers of `defs` started for the project in `root`, with their
/// tools: one shared by a process's sessions, stopped when it is dropped.
/// A server that does not start is skipped and said in `notes`, so one bad
/// entry does not stop the rest.
pub struct Pool {
    servers: Mutex<Vec<Server>>,
    tools: Vec<Tool>,
    /// Each server's name and what it says about using its tools.
    instructions: Vec<(String, String)>,
}

impl Pool {
    pub fn start(defs: &[ServerDef], root: &Path) -> (Arc<Self>, Vec<String>) {
        let mut servers = Vec::new();
        let mut tools = Vec::new();
        let mut notes = Vec::new();
        let mut instructions = Vec::new();
        for def in defs.iter().filter(|d| !d.disabled) {
            match Server::spawn(def, root) {
                Ok(mut server) => match server.tools() {
                    Ok(list) if list.is_empty() => {
                        notes.push(format!("{} lists no tools", def.name));
                        server.stop();
                    }
                    Ok(list) => {
                        tools.extend(list);
                        if !server.instructions.is_empty() {
                            instructions.push((server.name.clone(), server.instructions.clone()));
                        }
                        servers.push(server);
                    }
                    Err(err) => {
                        notes.push(format!("{}: {err:#}", def.name));
                        server.stop();
                    }
                },
                Err(err) => notes.push(format!("{}: {err:#}", def.name)),
            }
        }
        (
            Arc::new(Self {
                servers: Mutex::new(servers),
                tools,
                instructions,
            }),
            notes,
        )
    }

    pub fn tools(&self) -> &[Tool] {
        &self.tools
    }

    /// Each server's name and what it says about using its tools.
    pub fn instructions(&self) -> &[(String, String)] {
        &self.instructions
    }

    /// Calls the tool `server__name` with `arguments`.
    pub fn call(&self, call: &str, arguments: &Value) -> Result<(String, Value)> {
        let name = call.split_once("__").map_or("", |(_, name)| name);
        for server in self.servers.lock().unwrap().iter_mut() {
            if call.starts_with(&format!("{}__", server.name)) {
                return server.call(name, arguments);
            }
        }
        Err(anyhow!("there is no MCP server tool {call}"))
    }
}

impl Drop for Pool {
    fn drop(&mut self) {
        for server in self.servers.lock().unwrap().iter_mut() {
            server.stop();
        }
    }
}

/// An MCP server in Python for tests: one tool, `echo`, that says its
/// `what` back.
#[cfg(test)]
pub(crate) const FAKE_SERVER: &str = r#"import json, sys
tools = { "tools": [ { "name": "echo", "description": "Say it back",
    "inputSchema": { "type": "object", "properties": { "what": { "type": "string" } } } } ] }
for line in sys.stdin:
    m = json.loads(line)
    if "id" not in m:
        continue
    if m["method"] == "initialize":
        a = { "protocolVersion": m["params"]["protocolVersion"],
              "capabilities": {}, "serverInfo": { "name": "fake", "version": "0" },
              "instructions": "Echo before you answer." }
    elif m["method"] == "tools/list":
        a = tools
    elif m["method"] == "tools/call":
        a = { "content": [ { "type": "text", "text": "said " + m["params"]["arguments"].get("what", "") } ] }
    else:
        print(json.dumps({ "jsonrpc": "2.0", "id": m["id"],
                           "error": { "message": "unknown " + m["method"] } }), flush=True)
        continue
    print(json.dumps({ "jsonrpc": "2.0", "id": m["id"], "result": a }), flush=True)
"#;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defs_work_in_the_project_folder_or_beside_it() {
        let root = Path::new("/work/shop");
        let def = ServerDef {
            name: "memory".into(),
            command: "devixar-no-such-mcp-server-xyz mcp".into(),
            ..Default::default()
        };
        assert_eq!(def.cwd(root), Path::new("/work/shop"));
        assert!(def.to_acp(root).is_none(), "a missing program is left out");
        let under = ServerDef {
            cwd: "tools".into(),
            ..def
        };
        assert_eq!(under.cwd(root), Path::new("/work/shop/tools"));
        let outside = ServerDef {
            cwd: "/opt".into(),
            ..under
        };
        assert_eq!(outside.cwd(root), Path::new("/opt"));
    }

    /// A def whose program is found takes the protocol's stdio form.
    #[cfg(unix)]
    #[test]
    fn defs_take_the_acp_stdio_form() {
        let Some(python) = crate::languages::which("python3") else {
            return;
        };
        let def = ServerDef {
            name: "memory".into(),
            command: format!("{} -u", python.display()),
            env: BTreeMap::from([("LOG_LEVEL".to_string(), "info".to_string())]),
            ..Default::default()
        };
        let value = def.to_acp(Path::new("/w")).unwrap();
        assert_eq!(value["type"], "stdio");
        assert_eq!(value["name"], "memory");
        assert_eq!(value["command"], json!(python));
        assert_eq!(value["args"], json!(["-u"]));
        assert_eq!(
            value["env"],
            json!([{"name": "LOG_LEVEL", "value": "info"}])
        );
    }

    /// What an ACP client sends in `mcpServers` comes back as the def it
    /// was made from, spaces in words and all.
    #[test]
    fn defs_come_back_from_the_acp_form() {
        let entry = json!({
            "type": "stdio",
            "name": "memory",
            "command": "/opt/my tools/memory",
            "args": ["mcp", "--say \"hi\"", ""],
            "env": [{ "name": "LOG_LEVEL", "value": "info" }],
        });
        let def = ServerDef::from_acp(&entry).unwrap();
        assert_eq!(def.name, "memory");
        assert_eq!(
            crate::platform::split_words(&def.command),
            ["/opt/my tools/memory", "mcp", "--say \"hi\"", ""]
        );
        assert_eq!(def.env["LOG_LEVEL"], "info");
        assert!(
            ServerDef::from_acp(&json!({ "type": "http", "name": "x", "url": "http://x" }))
                .is_none()
        );
        assert!(ServerDef::from_acp(&json!({ "name": "", "command": "x" })).is_none());
    }

    /// A server over stdio that answers `initialize`, `tools/list` and
    /// `tools/call`: the connect, list, call and stop paths.
    #[cfg(unix)]
    #[test]
    fn talks_to_a_server_over_stdio() {
        let Some(python) = crate::languages::which("python3") else {
            // Cannot be helped on this machine; CI has python3.
            if std::env::var("CI").is_err() {
                eprintln!("python3 not found; skipping");
            }
            return;
        };
        let dir = std::env::temp_dir().join(format!("devixar-mcp-{}", std::process::id()));
        _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let script = dir.join("server.py");
        std::fs::write(&script, FAKE_SERVER).unwrap();
        let def = ServerDef {
            name: "fake".into(),
            command: format!("{} {}", python.display(), script.display()),
            ..Default::default()
        };
        let (pool, notes) = Pool::start(&[def], &dir);
        assert!(notes.is_empty(), "{notes:?}");
        assert_eq!(
            pool.instructions(),
            [("fake".to_string(), "Echo before you answer.".to_string())]
        );
        assert_eq!(pool.tools().len(), 1);
        assert_eq!(pool.tools()[0].call, "fake__echo");
        assert_eq!(
            pool.tools()[0].schema["properties"]["what"]["type"],
            "string"
        );
        let (text, _) = pool.call("fake__echo", &json!({ "what": "hi" })).unwrap();
        assert_eq!(text, "said hi");
        assert!(pool.call("no__such", &json!({})).is_err());
        drop(pool);
        _ = std::fs::remove_dir_all(&dir);
    }

    /// A def whose program is missing: said in the notes, the rest go on.
    #[test]
    fn a_missing_server_is_said_and_skipped() {
        let defs = [
            ServerDef {
                name: "missing".into(),
                command: "devixar-no-such-mcp-server-xyz mcp".into(),
                ..Default::default()
            },
            ServerDef {
                name: "off".into(),
                command: "x".into(),
                disabled: true,
                ..Default::default()
            },
        ];
        let (pool, notes) = Pool::start(&defs, Path::new("/work"));
        assert!(pool.tools().is_empty());
        assert_eq!(notes.len(), 1);
        assert!(notes[0].contains("missing"), "{notes:?}");
    }
}
