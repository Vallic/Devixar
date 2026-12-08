//! A Debug Adapter Protocol client, used with Delve (`dlv dap`).

use std::collections::{BTreeMap, HashMap};
use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command as Process, Stdio};
use std::sync::mpsc;
use std::time::Duration;

use anyhow::{Context as _, Result, bail};
use serde_json::{Value, json};

use super::protocol::{
    Breakpoint, Command, Event, Events, Handle, Input, StackFrame, VarRef, Variable, emit,
};

pub fn write_message(out: &mut impl Write, value: &Value) -> io::Result<()> {
    let body = serde_json::to_vec(value)?;
    write!(out, "Content-Length: {}\r\n\r\n", body.len())?;
    out.write_all(&body)?;
    out.flush()
}

pub fn read_message(input: &mut impl BufRead) -> io::Result<Option<Value>> {
    let mut length = None;
    loop {
        let mut line = String::new();
        if input.read_line(&mut line)? == 0 {
            return Ok(None);
        }
        let line = line.trim_end();
        if line.is_empty() {
            if length.is_some() {
                break;
            }
            continue;
        }
        if let Some(value) = line.strip_prefix("Content-Length:") {
            length = value.trim().parse::<usize>().ok();
        }
    }
    let mut body = vec![0; length.unwrap_or(0)];
    input.read_exact(&mut body)?;
    Ok(Some(serde_json::from_slice(&body)?))
}

/// Starts `dlv dap` in `cwd`, connects, and launches `launch` in it.
pub fn start_delve(
    dlv: &Path,
    cwd: &Path,
    launch: Value,
    breakpoints: Vec<(PathBuf, Vec<(u32, Breakpoint)>)>,
    events: Events,
) -> Result<Handle> {
    let mut child = Process::new(dlv)
        .args(["dap", "--listen=127.0.0.1:0"])
        .current_dir(cwd)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .with_context(|| format!("starting {}", dlv.display()))?;
    let (address_tx, address_rx) = mpsc::channel();
    if let Some(stdout) = child.stdout.take() {
        forward_lines(stdout, events.clone(), false, Some(address_tx));
    }
    if let Some(stderr) = child.stderr.take() {
        forward_lines(stderr, events.clone(), true, None);
    }
    let Ok(address) = address_rx.recv_timeout(Duration::from_secs(20)) else {
        let _ = child.kill();
        bail!("Delve didn't start");
    };
    let stream = TcpStream::connect(&address)
        .with_context(|| format!("connecting to Delve at {address}"))?;
    Ok(run(stream, launch, breakpoints, events, Some(child)))
}

/// Passes a process's output on as `Output` events. The first line naming
/// the address Delve listens at goes to `address` instead.
fn forward_lines(
    from: impl Read + Send + 'static,
    events: Events,
    error: bool,
    address: Option<mpsc::Sender<String>>,
) {
    std::thread::spawn(move || {
        let mut address = address;
        for line in BufReader::new(from).lines() {
            let Ok(line) = line else { break };
            if let Some(found) = line.split("listening at:").nth(1)
                && let Some(tx) = address.take()
            {
                let _ = tx.send(found.trim().to_string());
                continue;
            }
            if line.starts_with("Type 'dlv help'") {
                continue;
            }
            emit(
                &events,
                Event::Output {
                    text: line + "\n",
                    error,
                },
            );
        }
    });
}

/// Runs a session over a connected adapter.
pub fn run(
    stream: TcpStream,
    launch: Value,
    breakpoints: Vec<(PathBuf, Vec<(u32, Breakpoint)>)>,
    events: Events,
    child: Option<Child>,
) -> Handle {
    let (tx, rx) = mpsc::channel();
    if let Ok(reader) = stream.try_clone() {
        let tx = tx.clone();
        std::thread::spawn(move || {
            let mut input = BufReader::new(reader);
            while let Ok(Some(message)) = read_message(&mut input) {
                if tx.send(Input::Dap(message)).is_err() {
                    return;
                }
            }
            let _ = tx.send(Input::Disconnected(0));
        });
    }
    std::thread::spawn(move || {
        let mut session = Session {
            out: stream,
            seq: 0,
            pending: HashMap::new(),
            thread: None,
            frames: Vec::new(),
            breakpoints: breakpoints.into_iter().collect(),
            initialized: false,
            stopping: false,
            launch: Some(launch),
            ended: None,
            events,
        };
        session.request(
            "initialize",
            json!({
                "clientID": "devixar",
                "clientName": crate::APP_TITLE,
                "adapterID": "go",
                "linesStartAt1": true,
                "columnsStartAt1": true,
                "pathFormat": "path",
                "supportsVariableType": true,
            }),
            Pending::Initialize,
        );
        loop {
            let input = if session.stopping {
                match rx.recv_timeout(Duration::from_secs(3)) {
                    Ok(input) => input,
                    Err(_) => break,
                }
            } else {
                match rx.recv() {
                    Ok(input) => input,
                    Err(_) => break,
                }
            };
            if !session.handle(input) {
                break;
            }
        }
        if let Some(mut child) = child {
            let _ = child.kill();
            let _ = child.wait();
        }
        let message = session
            .ended
            .take()
            .unwrap_or_else(|| "Debugging stopped".into());
        emit(&session.events, Event::Ended(message));
        emit(&session.events, Event::Closed(None));
    });
    Handle { tx }
}

enum Pending {
    Initialize,
    Launch,
    Ignore,
    Stack(String),
    Scopes(usize),
    Variables(u64),
    Evaluate(u64, String),
    /// The rows sent for a file, in the order of the answer's list.
    Breakpoints(PathBuf, Vec<u32>),
    Disconnect,
}

struct Session {
    out: TcpStream,
    seq: i64,
    pending: HashMap<i64, Pending>,
    thread: Option<i64>,
    frames: Vec<StackFrame>,
    breakpoints: BTreeMap<PathBuf, Vec<(u32, Breakpoint)>>,
    initialized: bool,
    /// Disconnecting: the loop gives up when nothing more arrives.
    stopping: bool,
    launch: Option<Value>,
    ended: Option<String>,
    events: Events,
}

impl Session {
    fn request(&mut self, command: &str, arguments: Value, pending: Pending) {
        self.seq += 1;
        self.pending.insert(self.seq, pending);
        let message =
            json!({"seq": self.seq, "type": "request", "command": command, "arguments": arguments});
        if write_message(&mut self.out, &message).is_err() {
            self.stopping = true;
        }
    }

    fn set_breakpoints(&mut self, path: &Path) {
        let specs = self.breakpoints.get(path).cloned().unwrap_or_default();
        let lines: Vec<Value> = specs
            .iter()
            .map(|(row, spec)| source_breakpoint(*row, spec))
            .collect();
        let rows = specs.iter().map(|(row, _)| *row).collect();
        self.request(
            "setBreakpoints",
            json!({"source": {"path": path, "name": path.file_name().map(|n| n.to_string_lossy())}, "breakpoints": lines}),
            Pending::Breakpoints(path.to_path_buf(), rows),
        );
    }

    fn output(&self, text: impl Into<String>, error: bool) {
        let mut text = text.into();
        if !text.ends_with('\n') {
            text.push('\n');
        }
        emit(&self.events, Event::Output { text, error });
    }

    /// Returns false when the session is over.
    fn handle(&mut self, input: Input) -> bool {
        match input {
            Input::Command(command) => self.command(command),
            Input::Dap(message) => self.message(message),
            Input::Disconnected(_) => {
                self.ended
                    .get_or_insert_with(|| "Delve closed the connection".into());
                false
            }
            _ => true,
        }
    }

    fn command(&mut self, command: Command) -> bool {
        let thread = json!({"threadId": self.thread.unwrap_or(1)});
        let step = |session: &mut Self, name: &str| {
            session.request(name, thread.clone(), Pending::Ignore);
            emit(&session.events, Event::Running);
        };
        match command {
            Command::Resume => step(self, "continue"),
            Command::StepOver => step(self, "next"),
            Command::StepInto => step(self, "stepIn"),
            Command::StepOut => step(self, "stepOut"),
            Command::Stop | Command::Quit => {
                self.ended.get_or_insert_with(|| "Debugging stopped".into());
                self.request(
                    "disconnect",
                    json!({"terminateDebuggee": true}),
                    Pending::Disconnect,
                );
                self.stopping = true;
            }
            Command::Breakpoints(path, rows) => {
                self.breakpoints.insert(path.clone(), rows);
                if self.initialized {
                    self.set_breakpoints(&path);
                }
            }
            Command::Scopes(ix) => {
                if let Some(frame) = self.frames.get(ix) {
                    let id = frame.id;
                    self.request("scopes", json!({"frameId": id}), Pending::Scopes(ix));
                }
            }
            Command::Children(request, VarRef::Dap(reference)) => {
                self.request(
                    "variables",
                    json!({"variablesReference": reference}),
                    Pending::Variables(request),
                );
            }
            Command::Children(request, _) => {
                emit(
                    &self.events,
                    Event::Children {
                        request,
                        vars: Vec::new(),
                    },
                );
            }
            Command::Evaluate(request, ix, expression) => {
                let mut arguments = json!({"expression": expression, "context": "watch"});
                if let Some(frame) = self.frames.get(ix) {
                    arguments["frameId"] = json!(frame.id);
                }
                self.request(
                    "evaluate",
                    arguments,
                    Pending::Evaluate(request, expression),
                );
            }
        }
        true
    }

    fn message(&mut self, message: Value) -> bool {
        match message["type"].as_str() {
            Some("response") => {
                let pending = message["request_seq"]
                    .as_i64()
                    .and_then(|seq| self.pending.remove(&seq));
                let Some(pending) = pending else { return true };
                if message["success"].as_bool() != Some(true) {
                    return self.failed(pending, error_message(&message));
                }
                self.response(pending, &message["body"])
            }
            Some("event") => self.event(message["event"].as_str().unwrap_or(""), &message["body"]),
            Some("request") => {
                // Reverse requests (runInTerminal, …) aren't supported.
                self.seq += 1;
                let reply = json!({
                    "seq": self.seq, "type": "response", "request_seq": message["seq"],
                    "command": message["command"], "success": false, "message": "not supported",
                });
                let _ = write_message(&mut self.out, &reply);
                true
            }
            _ => true,
        }
    }

    fn failed(&mut self, pending: Pending, error: String) -> bool {
        match pending {
            Pending::Initialize | Pending::Launch => {
                self.ended = Some(format!("Couldn't start debugging: {error}"));
                false
            }
            Pending::Disconnect => false,
            Pending::Evaluate(request, _) => {
                emit(
                    &self.events,
                    Event::Evaluated {
                        request,
                        result: Err(error),
                    },
                );
                true
            }
            Pending::Variables(request) => {
                emit(
                    &self.events,
                    Event::Children {
                        request,
                        vars: Vec::new(),
                    },
                );
                self.output(error, true);
                true
            }
            _ => {
                self.output(error, true);
                true
            }
        }
    }

    fn response(&mut self, pending: Pending, body: &Value) -> bool {
        match pending {
            Pending::Initialize => {
                let launch = self.launch.take().unwrap_or_default();
                self.request("launch", launch, Pending::Launch);
            }
            Pending::Stack(reason) => {
                let frames: Vec<StackFrame> = body["stackFrames"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(frame)
                    .collect();
                self.frames = frames.clone();
                emit(&self.events, Event::Stopped { frames, reason });
            }
            Pending::Scopes(frame) => {
                let vars = body["scopes"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(|scope| Variable {
                        name: scope["name"].as_str().unwrap_or("").to_string(),
                        value: String::new(),
                        kind: String::new(),
                        children: reference(&scope["variablesReference"]),
                    })
                    .collect();
                emit(&self.events, Event::Scopes { frame, vars });
            }
            Pending::Variables(request) => {
                let vars = body["variables"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(variable)
                    .collect();
                emit(&self.events, Event::Children { request, vars });
            }
            Pending::Evaluate(request, expression) => {
                let result = Variable {
                    name: expression,
                    value: body["result"].as_str().unwrap_or("").to_string(),
                    kind: body["type"].as_str().unwrap_or("").to_string(),
                    children: reference(&body["variablesReference"]),
                };
                emit(
                    &self.events,
                    Event::Evaluated {
                        request,
                        result: Ok(result),
                    },
                );
            }
            Pending::Breakpoints(path, rows) => {
                let answers = body["breakpoints"].as_array().cloned().unwrap_or_default();
                for (row, answer) in rows.into_iter().zip(answers) {
                    if answer["verified"].as_bool() != Some(true) {
                        let error = answer["message"]
                            .as_str()
                            .unwrap_or("Delve did not set it")
                            .to_string();
                        emit(
                            &self.events,
                            Event::Breakpoint {
                                path: path.clone(),
                                row,
                                error,
                            },
                        );
                    }
                }
            }
            Pending::Disconnect => return false,
            Pending::Launch | Pending::Ignore => {}
        }
        true
    }

    fn event(&mut self, name: &str, body: &Value) -> bool {
        match name {
            "initialized" => {
                self.initialized = true;
                let paths: Vec<PathBuf> = self.breakpoints.keys().cloned().collect();
                for path in paths {
                    self.set_breakpoints(&path);
                }
                self.request("configurationDone", json!({}), Pending::Ignore);
                emit(&self.events, Event::Running);
            }
            "stopped" => {
                if let Some(thread) = body["threadId"].as_i64() {
                    self.thread = Some(thread);
                }
                let reason = body["reason"].as_str().unwrap_or("pause").to_string();
                // A condition that failed while running comes this way.
                if let Some(text) = body["text"].as_str().filter(|t| !t.is_empty()) {
                    self.output(text.to_string(), true);
                }
                let thread = self.thread.unwrap_or(1);
                self.request(
                    "stackTrace",
                    json!({"threadId": thread, "startFrame": 0, "levels": 64}),
                    Pending::Stack(reason),
                );
            }
            "continued" => emit(&self.events, Event::Running),
            "output" => {
                let category = body["category"].as_str().unwrap_or("console");
                let text = body["output"].as_str().unwrap_or("").to_string();
                if category != "telemetry" && !text.starts_with("Type 'dlv help'") {
                    emit(
                        &self.events,
                        Event::Output {
                            text,
                            error: category == "stderr",
                        },
                    );
                }
            }
            "exited" => {
                if let Some(code) = body["exitCode"].as_i64() {
                    self.ended = Some(format!("Process finished with exit code {code}"));
                }
            }
            "terminated" => {
                self.ended.get_or_insert_with(|| "Process finished".into());
                self.request(
                    "disconnect",
                    json!({"terminateDebuggee": true}),
                    Pending::Disconnect,
                );
                self.stopping = true;
            }
            _ => {}
        }
        true
    }
}

fn error_message(message: &Value) -> String {
    let format = message["body"]["error"]["format"].as_str().unwrap_or("");
    let short = message["message"].as_str().unwrap_or("");
    match (short.is_empty(), format.is_empty()) {
        (_, false) if format != short => format.to_string(),
        (false, _) => short.to_string(),
        _ => "the debugger refused".to_string(),
    }
}

/// A DAP source breakpoint: its line and, when set, condition, hit
/// condition and log message.
fn source_breakpoint(row: u32, spec: &Breakpoint) -> Value {
    let mut value = json!({"line": row + 1});
    if !spec.condition.is_empty() {
        value["condition"] = json!(spec.condition);
    }
    if let Some((op, n)) = spec.hit_condition() {
        value["hitCondition"] = json!(format!("{op} {n}"));
    }
    if !spec.log.is_empty() {
        value["logMessage"] = json!(spec.log);
    }
    value
}

fn reference(value: &Value) -> Option<VarRef> {
    value.as_i64().filter(|r| *r > 0).map(VarRef::Dap)
}

fn frame(value: &Value) -> StackFrame {
    let path = value["source"]["path"]
        .as_str()
        .filter(|p| !p.is_empty())
        .map(PathBuf::from);
    let source = value["source"]["name"].as_str().unwrap_or("").to_string();
    StackFrame {
        id: value["id"].as_i64().unwrap_or(0),
        name: value["name"].as_str().unwrap_or("").to_string(),
        path: path.map(|p| dunce::canonicalize(&p).unwrap_or(p)),
        source,
        line: value["line"].as_u64().unwrap_or(1).saturating_sub(1) as u32,
    }
}

fn variable(value: &Value) -> Variable {
    Variable {
        name: value["name"].as_str().unwrap_or("").to_string(),
        value: value["value"].as_str().unwrap_or("").to_string(),
        kind: value["type"].as_str().unwrap_or("").to_string(),
        children: reference(&value["variablesReference"]),
    }
}

#[cfg(test)]
mod tests {
    use super::{read_message, source_breakpoint, write_message};
    use crate::debugger::protocol::{Breakpoint, hit_condition};

    #[test]
    fn breakpoints_carry_their_conditions() {
        assert_eq!(
            source_breakpoint(4, &Breakpoint::default()),
            serde_json::json!({"line": 5})
        );
        let spec = Breakpoint {
            condition: "i > 2".into(),
            hit: "> 3".into(),
            log: "i is {i}".into(),
        };
        assert_eq!(
            source_breakpoint(0, &spec),
            serde_json::json!({"line": 1, "condition": "i > 2", "hitCondition": ">= 4", "logMessage": "i is {i}"})
        );
        assert_eq!(hit_condition("5"), Some(("==", 5)));
        assert_eq!(hit_condition(" % 3 "), Some(("%", 3)));
        assert_eq!(hit_condition(">=2"), Some((">=", 2)));
        assert_eq!(hit_condition("0"), None);
        assert_eq!(hit_condition("< 3"), None);
        assert_eq!(hit_condition("x"), None);
    }
    use serde_json::json;

    #[test]
    fn frames_round_trip() {
        let mut buffer = Vec::new();
        write_message(&mut buffer, &json!({"seq": 1, "type": "event"})).unwrap();
        write_message(&mut buffer, &json!({"seq": 2, "text": "ünïcode"})).unwrap();
        let mut input = std::io::BufReader::new(buffer.as_slice());
        assert_eq!(read_message(&mut input).unwrap().unwrap()["seq"], 1);
        assert_eq!(
            read_message(&mut input).unwrap().unwrap()["text"],
            "ünïcode"
        );
        assert!(read_message(&mut input).unwrap().is_none());
    }

    /// Delve with a condition, a log message and a condition it cannot read.
    #[test]
    #[ignore = "starts Delve; run with --ignored"]
    fn delve_takes_conditions_and_logpoints() {
        use std::time::Duration;

        use crate::debugger::protocol::{Command, Event};

        let dlv = crate::debugger::find_dlv(&crate::settings::Settings::default())
            .expect("Delve: go install github.com/go-delve/delve/cmd/dlv@latest");
        let dir = std::env::temp_dir().join(format!("devixar-delve-cond-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("go.mod"), "module godbg\n\ngo 1.22\n").unwrap();
        std::fs::write(
            dir.join("main.go"),
            "package main\n\nimport \"fmt\"\n\nfunc main() {\n\ttotal := 0\n\tfor i := 0; i < 5; i++ {\n\t\ttotal += i\n\t}\n\tfmt.Println(\"total\", total)\n}\n",
        )
        .unwrap();
        let dir = dunce::canonicalize(&dir).unwrap();
        let main = dir.join("main.go");
        let (events_tx, events) = smol::channel::unbounded();
        let launch = json!({"request": "launch", "mode": "debug", "program": dir, "cwd": dir, "outputMode": "remote"});
        let when = |condition: &str| Breakpoint {
            condition: condition.into(),
            ..Breakpoint::default()
        };
        let log = Breakpoint {
            log: "total is {total}".into(),
            ..Breakpoint::default()
        };
        // Rows: 5 `total := 0`, 7 `total += i`, 9 `fmt.Println`.
        let specs = vec![(5, when("total ==")), (7, when("i == 3")), (9, log)];
        let handle =
            super::start_delve(&dlv, &dir, launch, vec![(main.clone(), specs)], events_tx).unwrap();
        let mut output = String::new();
        let mut refused = Vec::new();
        let mut next = || loop {
            let event = smol::block_on(async {
                smol::future::or(async { events.recv().await.ok() }, async {
                    smol::Timer::after(Duration::from_secs(90)).await;
                    None
                })
                .await
            })
            .expect("an event in time");
            match event {
                Event::Output { text, .. } => output.push_str(&text),
                Event::Breakpoint { row, error, .. } => refused.push((row, error)),
                Event::Running => {}
                event => return (event, output.clone(), refused.clone()),
            }
        };
        let (Event::Stopped { frames, .. }, out, refused_now) = next() else {
            panic!("not stopped")
        };
        assert_eq!(frames[0].line, 7, "{out}");
        assert_eq!(refused_now.len(), 1, "{refused_now:?}");
        assert_eq!(refused_now[0].0, 5);
        handle.send(Command::Evaluate(3, 0, "i".into()));
        let (Event::Evaluated { request: 3, result }, ..) = next() else {
            panic!("no result")
        };
        assert_eq!(result.unwrap().value, "3");
        handle.send(Command::Resume);
        let (ended, out, _) = next();
        assert!(matches!(ended, Event::Ended(_)), "{ended:?}\n{out}");
        assert!(out.contains("total is 10"), "{out}");
        handle.send(Command::Quit);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Debugs a small Go program with Delve: breakpoint, stack, variables,
    /// stepping, and the end of the program.
    #[test]
    #[ignore = "starts Delve; run with --ignored"]
    fn debugs_go_with_delve() {
        use std::time::Duration;

        use crate::debugger::protocol::{Command, Event};

        let dlv = crate::debugger::find_dlv(&crate::settings::Settings::default())
            .expect("Delve: go install github.com/go-delve/delve/cmd/dlv@latest");
        let dir = std::env::temp_dir().join(format!("devixar-delve-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("go.mod"), "module godbg\n\ngo 1.22\n").unwrap();
        std::fs::write(
            dir.join("main.go"),
            "package main\n\nimport \"fmt\"\n\nfunc add(a, b int) int {\n\tc := a + b\n\treturn c\n}\n\nfunc main() {\n\tnames := []string{\"x\", \"y\"}\n\ttotal := add(2, 3)\n\tfmt.Println(\"total\", total, len(names))\n}\n",
        )
        .unwrap();
        let dir = dunce::canonicalize(&dir).unwrap();
        let main = dir.join("main.go");
        let (events_tx, events) = smol::channel::unbounded();
        let launch = json!({"request": "launch", "mode": "debug", "program": dir, "cwd": dir, "outputMode": "remote"});
        // Row 5 is `c := a + b`.
        let handle = super::start_delve(
            &dlv,
            &dir,
            launch,
            vec![(main.clone(), vec![(5, Breakpoint::default())])],
            events_tx,
        )
        .unwrap();
        let mut output = String::new();
        let mut next = || loop {
            let event = smol::block_on(async {
                smol::future::or(async { events.recv().await.ok() }, async {
                    smol::Timer::after(Duration::from_secs(90)).await;
                    None
                })
                .await
            })
            .expect("an event in time");
            match event {
                Event::Output { text, .. } => output.push_str(&text),
                event => return (event, output.clone()),
            }
        };
        let stopped = loop {
            match next() {
                (Event::Running, _) => continue,
                (Event::Stopped { frames, .. }, _) => break frames,
                (other, out) => panic!("{other:?}\n{out}"),
            }
        };
        assert_eq!(stopped[0].name, "main.add");
        assert_eq!(stopped[0].path.as_deref(), Some(main.as_path()));
        assert_eq!(stopped[0].line, 5);
        assert_eq!(stopped[1].name, "main.main");
        handle.send(Command::Scopes(0));
        let (Event::Scopes { vars: scopes, .. }, _) = next() else {
            panic!("no scopes")
        };
        assert!(
            scopes[0].name.contains("Local") || scopes[0].name.contains("Argument"),
            "{scopes:?}"
        );
        let arguments = scopes
            .iter()
            .find(|s| s.name.contains("Argument"))
            .unwrap_or(&scopes[0]);
        handle.send(Command::Children(7, arguments.children.clone().unwrap()));
        let (Event::Children { request: 7, vars }, _) = next() else {
            panic!("no variables")
        };
        assert!(
            vars.iter().any(|v| v.name == "a" && v.value == "2"),
            "{vars:?}"
        );
        handle.send(Command::Evaluate(8, 0, "a + b".into()));
        let (Event::Evaluated { request: 8, result }, _) = next() else {
            panic!("no result")
        };
        assert_eq!(result.unwrap().value, "5");
        handle.send(Command::StepOut);
        let frames = loop {
            match next() {
                (Event::Running, _) => continue,
                (Event::Stopped { frames, .. }, _) => break frames,
                (other, out) => panic!("not stopped after step out: {other:?}\n{out}"),
            }
        };
        assert_eq!(frames[0].name, "main.main");
        handle.send(Command::Resume);
        let (ended, out) = loop {
            match next() {
                (Event::Running, _) => continue,
                other => break other,
            }
        };
        assert!(matches!(ended, Event::Ended(_)), "{ended:?}");
        assert!(out.contains("total 5 2"), "{out}");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
