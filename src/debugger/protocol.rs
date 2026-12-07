//! What the debug sessions and the Debug window say to each other. A
//! session runs on its own threads; the window sends it `Command`s through a
//! `Handle` and receives `Event`s.

use std::net::TcpStream;
use std::path::PathBuf;
use std::sync::mpsc;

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
    /// Every breakpoint of one file, as 0-based rows.
    Breakpoints(PathBuf, Vec<u32>),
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
