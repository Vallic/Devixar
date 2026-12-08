//! What the debug sessions and the Debug window say to each other. A
//! session runs on its own threads; the window sends it `Command`s through a
//! `Handle` and receives `Event`s.

use std::net::TcpStream;
use std::path::PathBuf;
use std::sync::mpsc;

use serde::{Deserialize, Serialize};

/// What a breakpoint does beyond stopping: stop only when `condition` is
/// true, or on the hits `hit` says (`5`, `>= 5`, `% 5`); with `log`, print
/// it instead of stopping (Delve only). Empty fields are not used.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Breakpoint {
    pub condition: String,
    pub hit: String,
    pub log: String,
}

impl Breakpoint {
    pub fn is_plain(&self) -> bool {
        self.condition.is_empty() && self.hit.is_empty() && self.log.is_empty()
    }

    /// The hit count as an operator both debuggers know (`==`, `>=`, `%`)
    /// and a number above 0.
    pub fn hit_condition(&self) -> Option<(&'static str, u32)> {
        hit_condition(&self.hit)
    }
}

/// `5` or `== 5` (the 5th hit), `>= 5`, `> 5` (from the 6th), `% 5`
/// (every 5th). None for anything else.
pub fn hit_condition(text: &str) -> Option<(&'static str, u32)> {
    let text = text.trim();
    let (op, number) = if let Some(rest) = text.strip_prefix(">=") {
        (">=", rest)
    } else if let Some(rest) = text.strip_prefix("==") {
        ("==", rest)
    } else if let Some(rest) = text.strip_prefix('>') {
        (">", rest)
    } else if let Some(rest) = text.strip_prefix('%') {
        ("%", rest)
    } else {
        ("==", text)
    };
    let n: u32 = number.trim().parse().ok().filter(|n| *n > 0)?;
    Some(match op {
        ">" => (">=", n.checked_add(1)?),
        "==" => ("==", n),
        ">=" => (">=", n),
        _ => ("%", n),
    })
}

/// A frame of the paused program's call stack.
#[derive(Clone, Debug, PartialEq)]
pub struct StackFrame {
    /// The DAP frame id, or the DBGp stack depth.
    pub id: i64,
    /// The function, e.g. `main.add` or `Foo->bar`.
    pub name: String,
    /// The file on this machine, when there is one.
    pub path: Option<PathBuf>,
    /// The file as the debugger names it, for frames without a local file.
    pub source: String,
    /// 0-based.
    pub line: u32,
}

/// How to ask for a variable's children.
#[derive(Clone, Debug, PartialEq)]
pub enum VarRef {
    Dap(i64),
    /// A context (Locals, Superglobals, …) when `fullname` is `None`, else a
    /// property in it.
    Dbgp {
        depth: i64,
        context: i64,
        fullname: Option<String>,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub struct Variable {
    pub name: String,
    pub value: String,
    pub kind: String,
    pub children: Option<VarRef>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Command {
    Resume,
    StepOver,
    StepInto,
    StepOut,
    /// Ends the program (Delve) or the current request (Xdebug).
    Stop,
    /// Ends the session, and for Xdebug stops listening.
    Quit,
    /// Every breakpoint of one file: 0-based rows, and what each does.
    Breakpoints(PathBuf, Vec<(u32, Breakpoint)>),
    /// The scopes (Locals, …) of the frame at this index.
    Scopes(usize),
    Children(u64, VarRef),
    /// An expression in the frame at the index.
    Evaluate(u64, usize, String),
}

#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    Status(String),
    /// A program or request is being debugged; its title.
    Started(String),
    Running,
    Stopped {
        frames: Vec<StackFrame>,
        reason: String,
    },
    Scopes {
        frame: usize,
        vars: Vec<Variable>,
    },
    Children {
        request: u64,
        vars: Vec<Variable>,
    },
    Evaluated {
        request: u64,
        result: Result<Variable, String>,
    },
    Output {
        text: String,
        error: bool,
    },
    /// The debugger refused a breakpoint (a line without code, a condition
    /// it cannot read), with its reason.
    Breakpoint {
        path: PathBuf,
        row: u32,
        error: String,
    },
    /// The program or request ended, with a message.
    Ended(String),
    /// The session is over (for Xdebug, it stopped listening), with an
    /// error if it failed.
    Closed(Option<String>),
}

pub type Events = smol::channel::Sender<Event>;

/// What a session's thread waits for: commands, and what its connections
/// receive.
pub(crate) enum Input {
    Command(Command),
    Dap(serde_json::Value),
    Packet(u64, String),
    Connected(TcpStream),
    Disconnected(u64),
}

#[derive(Clone)]
pub struct Handle {
    pub(crate) tx: mpsc::Sender<Input>,
}

impl Handle {
    pub fn send(&self, command: Command) {
        let _ = self.tx.send(Input::Command(command));
    }
}

pub(crate) fn emit(events: &Events, event: Event) {
    let _ = events.send_blocking(event);
}
