//! Debugging: breakpoints in the editor's gutter, and debug sessions with
//! Delve for Go (Debug Adapter Protocol) and Xdebug for PHP (DBGp), shown in
//! the Debug window (Alt+5). Shift+F9 debugs, F8 steps
//! over, F7 steps into, Shift+F8 steps out, F9 resumes, Ctrl+F2 stops and
//! Ctrl+F8 toggles a breakpoint.

pub mod dap;
pub mod dbgp;
mod panel;
pub mod protocol;

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::net::SocketAddr;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use gpui_kit::component::ActiveTheme as _;
use gpui_kit::component::input::{
    InputEdit, InputEvent, InputState, LineDecoration, LineDecorationProvider,
};
use gpui_kit::*;
use serde::Deserialize;
use serde_json::{Value, json};

pub use protocol::{Command, Event, Handle, StackFrame, Variable};

use crate::settings::Settings;
use crate::tasks::{TaskDef, TaskKind};

actions!(
    debugger,
    [
        Debug,
        Resume,
        StepOver,
        StepInto,
        StepOut,
        StopDebug,
        ToggleBreakpoint,
        ToggleDebugWindow,
        ListenXdebug
    ]
);

const WORKSPACE: &str = "Workspace";
const NOT_TERMINAL: &str = "Workspace && !Terminal";

pub const BREAKPOINT_ICON: &str = "icons/devixar-breakpoint.svg";
pub const EXECUTION_ICON: &str = "icons/devixar-execution.svg";

pub fn init(cx: &mut App) {
    cx.set_global(DebugState::default());
    cx.bind_keys([
        KeyBinding::new("shift-f9", Debug, Some(WORKSPACE)),
        KeyBinding::new("f9", Resume, Some(NOT_TERMINAL)),
        KeyBinding::new("f8", StepOver, Some(NOT_TERMINAL)),
        KeyBinding::new("f7", StepInto, Some(NOT_TERMINAL)),
        KeyBinding::new("shift-f8", StepOut, Some(NOT_TERMINAL)),
        KeyBinding::new("ctrl-f2", StopDebug, Some(WORKSPACE)),
        KeyBinding::new("ctrl-f8", ToggleBreakpoint, Some(WORKSPACE)),
        KeyBinding::new("alt-5", ToggleDebugWindow, Some(WORKSPACE)),
    ]);
}

// ------------------------------------------------------------ breakpoints

/// Breakpoints of every open project, and where the program is paused.
#[derive(Default)]
pub struct DebugState {
    /// File → 0-based rows.
    pub breakpoints: BTreeMap<PathBuf, BTreeSet<u32>>,
    /// The file and row of the selected stack frame while paused.
    pub execution: Option<(PathBuf, u32)>,
}

impl Global for DebugState {}

pub fn breakpoints_of(path: &Path, cx: &App) -> Vec<u32> {
    cx.try_global::<DebugState>()
        .and_then(|s| s.breakpoints.get(path))
        .map(|rows| rows.iter().copied().collect())
        .unwrap_or_default()
}

pub fn toggle_breakpoint(path: &Path, row: u32, cx: &mut App) {
    let state = cx.default_global::<DebugState>();
    let rows = state.breakpoints.entry(path.to_path_buf()).or_default();
    if !rows.remove(&row) {
        rows.insert(row);
    }
    if rows.is_empty() {
        state.breakpoints.remove(path);
    }
    cx.refresh_windows();
}

/// Keeps breakpoints on their lines as lines are added or removed above
/// them. Returns whether any moved.
pub fn shift_breakpoints(path: &Path, edit: &InputEdit, cx: &mut App) -> bool {
    let Some(rows) = cx
        .try_global::<DebugState>()
        .and_then(|s| s.breakpoints.get(path))
    else {
        return false;
    };
    let start = (
        edit.start_position.row as u32,
        edit.start_position.column as u32,
    );
    let moved = shifted(
        rows,
        start,
        edit.old_end_position.row as u32,
        edit.new_end_position.row as u32,
    );
    if moved == *rows {
        return false;
    }
    cx.global_mut::<DebugState>()
        .breakpoints
        .insert(path.to_path_buf(), moved);
    true
}

/// Rows after an edit from `start` (row, column) that replaced the rows up
/// to `old_end` with ones up to `new_end`. Breakpoints on removed lines go
/// to the line the edit starts on.
fn shifted(rows: &BTreeSet<u32>, start: (u32, u32), old_end: u32, new_end: u32) -> BTreeSet<u32> {
    let delta = new_end as i64 - old_end as i64;
    if delta == 0 {
        return rows.clone();
    }
    rows.iter()
        .map(|&row| {
            // A line broken at its very start moves down with its text.
            let after = row > old_end
                || (row == start.0 && start.1 == 0 && delta > 0 && old_end == start.0);
            if after {
                (row as i64 + delta).max(start.0 as i64) as u32
            } else if row > start.0 {
                start.0
            } else {
                row
            }
        })
        .collect()
}

/// Every breakpoint, for a new session.
fn snapshot(cx: &App) -> Vec<(PathBuf, Vec<u32>)> {
    cx.try_global::<DebugState>()
        .map(|s| {
            s.breakpoints
                .iter()
                .map(|(p, rows)| (p.clone(), rows.iter().copied().collect()))
                .collect()
        })
        .unwrap_or_default()
}

/// A project's breakpoints by path relative to it, for the session file.
pub fn saved_breakpoints(root: &Path, cx: &App) -> BTreeMap<String, Vec<u32>> {
    let Some(state) = cx.try_global::<DebugState>() else {
        return BTreeMap::new();
    };
    state
        .breakpoints
        .iter()
        .filter_map(|(path, rows)| {
            let rel = path.strip_prefix(root).ok()?;
            Some((
                rel.to_string_lossy().to_string(),
                rows.iter().copied().collect(),
            ))
        })
        .collect()
}

pub fn load_breakpoints(root: &Path, saved: &BTreeMap<String, Vec<u32>>, cx: &mut App) {
    let state = cx.default_global::<DebugState>();
    for (rel, rows) in saved {
        state
            .breakpoints
            .insert(root.join(rel), rows.iter().copied().collect());
    }
}

/// Paints breakpoints and the paused line in a file's gutter.
pub struct GutterMarks {
    path: PathBuf,
}

impl GutterMarks {
    pub fn new(path: PathBuf) -> Rc<Self> {
        Rc::new(Self { path })
    }
}

impl LineDecorationProvider for GutterMarks {
    fn line_decorations(&self, rows: Range<usize>, cx: &App) -> Vec<LineDecoration> {
        let Some(state) = cx.try_global::<DebugState>() else {
            return Vec::new();
        };
        let theme = cx.theme();
        let execution = state
            .execution
            .as_ref()
            .filter(|(p, _)| *p == self.path)
            .map(|(_, row)| *row);
        let mut marks = Vec::new();
        if let Some(set) = state.breakpoints.get(&self.path) {
            for &row in set.range(rows.start as u32..rows.end as u32) {
                if Some(row) != execution {
                    marks.push(
                        LineDecoration::new(row as usize)
                            .with_background(theme.danger.opacity(0.14))
                            .with_gutter_icon(BREAKPOINT_ICON, theme.danger),
                    );
                }
            }
        }
        if let Some(row) = execution.filter(|row| rows.contains(&(*row as usize))) {
            marks.push(
                LineDecoration::new(row as usize)
                    .with_background(theme.primary.opacity(0.22))
                    .with_gutter_icon(EXECUTION_ICON, theme.primary),
            );
        }
        marks.sort_by_key(LineDecoration::row);
        marks
    }

    fn has_gutter_icons(&self) -> bool {
        true
    }
}

// ----------------------------------------------------------- what to debug

/// A Go program or test for Delve.
#[derive(Clone, Debug, PartialEq)]
pub struct GoTarget {
    pub title: String,
    pub launch: Value,
    /// Where Delve runs.
    pub cwd: PathBuf,
}

const GO_TEST_PREFIXES: [&str; 4] = ["Test", "Benchmark", "Example", "Fuzz"];

/// The test at the cursor, the tests of a test file, the `main` package
/// the file is in, else the project's `main` package.
pub fn go_target(
    root: &Path,
    file: &Path,
    text: &str,
    cursor: usize,
    grammar: &str,
) -> Result<GoTarget, String> {
    let dir = file.parent().unwrap_or(root).to_path_buf();
    let module = dir
        .ancestors()
        .take_while(|d| d.starts_with(root))
        .find(|d| d.join("go.mod").exists())
        .unwrap_or(root)
        .to_path_buf();
    let name = file
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_default();
    if name.ends_with("_test.go") {
        let symbols = crate::outline::outline(grammar, text);
        let test = crate::run_context::enclosing(&symbols, cursor, |s| {
            s.kind == crate::outline::SymbolKind::Function
                && GO_TEST_PREFIXES.iter().any(|p| s.name.starts_with(p))
        });
        let args: Vec<String> = match test {
            Some(f) if f.name.starts_with("Benchmark") => {
                vec![
                    "-test.run".into(),
                    "^$".into(),
                    "-test.bench".into(),
                    format!("^{}$", f.name),
                ]
            }
            Some(f) => vec!["-test.run".into(), format!("^{}$", f.name)],
            None => Vec::new(),
        };
        let title = match test {
            Some(f) => format!("go test {}", f.name),
            None => format!("go test {}", rel_dir(&dir, &module)),
        };
        return Ok(GoTarget {
            title,
            launch: json!({"request": "launch", "mode": "test", "program": dir, "args": args, "outputMode": "remote", "output": debug_binary()}),
            cwd: dir,
        });
    }
    let program = if package_name(text).as_deref() == Some("main") {
        dir
    } else {
        main_package(&module).ok_or("Open a file of the main package, or a test, to debug it.")?
    };
    Ok(GoTarget {
        title: format!("go run {}", rel_dir(&program, &module)),
        launch: json!({"request": "launch", "mode": "debug", "program": program, "cwd": module, "outputMode": "remote", "output": debug_binary()}),
        cwd: module,
    })
}

/// Where Delve builds the program: a temporary file, not the project (Delve
/// removes it when the session ends).
fn debug_binary() -> PathBuf {
    std::env::temp_dir().join(format!("devixar-debug-{}", std::process::id()))
}

/// A package's directory as Go writes it, `./cmd/server`: with `/` on every system.
fn rel_dir(dir: &Path, base: &Path) -> String {
    let parts: Vec<String> = dir
        .strip_prefix(base)
        .map(|rel| {
            rel.components()
                .map(|c| c.as_os_str().to_string_lossy().into_owned())
                .collect()
        })
        .unwrap_or_default();
    if parts.is_empty() {
        ".".to_string()
    } else {
        format!("./{}", parts.join("/"))
    }
}

fn package_name(text: &str) -> Option<String> {
    text.lines()
        .map(str::trim)
        .find(|l| l.starts_with("package "))
        .and_then(|l| l.split_whitespace().nth(1))
        .map(str::to_string)
}

/// The module's `main` package: its root, else the first under `cmd/`.
fn main_package(module: &Path) -> Option<PathBuf> {
    let is_main = |dir: &Path| {
        std::fs::read_dir(dir)
            .into_iter()
            .flatten()
            .flatten()
            .any(|e| {
                let path = e.path();
                let name = path
                    .file_name()
                    .map(|n| n.to_string_lossy().to_string())
                    .unwrap_or_default();
                name.ends_with(".go")
                    && !name.ends_with("_test.go")
                    && std::fs::read_to_string(&path)
                        .ok()
                        .and_then(|t| package_name(&t))
                        .as_deref()
                        == Some("main")
            })
    };
    if is_main(module) {
        return Some(module.to_path_buf());
    }
    let mut commands: Vec<PathBuf> = std::fs::read_dir(module.join("cmd"))
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_dir())
        .collect();
    commands.sort();
    commands.into_iter().find(|d| is_main(d))
}

/// Runs the PHP test at the cursor, or the file, with Xdebug on. In DDEV
/// projects it turns DDEV's Xdebug on first; elsewhere it sets Xdebug's
/// environment variables.
pub fn php_debug_task(root: &Path, file: &Path, test: Option<TaskDef>, port: u16) -> TaskDef {
    let ddev = root.join(".ddev").is_dir();
    let (label, base, cwd) = match test {
        Some(task) => (task.name, task.command, task.cwd),
        None => {
            let rel = file
                .strip_prefix(root)
                .unwrap_or(file)
                .to_string_lossy()
                .to_string();
            let quoted = crate::terminal::shell_quote(&rel);
            let command = if ddev {
                format!("ddev exec php {quoted}")
            } else {
                format!("php {quoted}")
            };
            (rel, command, None)
        }
    };
    let command = if ddev {
        format!("ddev xdebug on && {base}")
    } else {
        format!(
            "XDEBUG_MODE=debug XDEBUG_SESSION=devixar XDEBUG_CONFIG='client_host=127.0.0.1 client_port={port}' {base}"
        )
    };
    TaskDef {
        name: format!("Debug {label}"),
        command,
        cwd,
        group: "debug".into(),
        key: None,
        kind: TaskKind::Run,
        languages: vec!["php".into()],
    }
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct DebugFile {
    xdebug: XdebugFile,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct XdebugFile {
    /// Server path → path in the project, e.g. `"/var/www/html" = "."`.
    path_mappings: BTreeMap<String, String>,
}

pub const DEBUG_FILE: &str = ".devixar/debug.toml";

/// Where PHP's files are on the server: `.devixar/debug.toml`, else DDEV's
/// `/var/www/html`.
pub fn xdebug_mappings(root: &Path) -> Vec<dbgp::Mapping> {
    let file: DebugFile = std::fs::read_to_string(root.join(DEBUG_FILE))
        .ok()
        .and_then(|t| {
            toml::from_str(&t)
                .map_err(|e| log::warn!("{DEBUG_FILE}: {e}"))
                .ok()
        })
        .unwrap_or_default();
    let mut mappings: Vec<dbgp::Mapping> = file
        .xdebug
        .path_mappings
        .into_iter()
        .map(|(remote, local)| {
            let local = root.join(local.trim_start_matches("./"));
            let local = if local.ends_with(".") {
                root.to_path_buf()
            } else {
                local
            };
            dbgp::Mapping { remote, local }
        })
        .collect();
    if mappings.is_empty() && root.join(".ddev").is_dir() {
        mappings.push(dbgp::Mapping {
            remote: "/var/www/html".into(),
            local: root.to_path_buf(),
        });
    }
    // The longest server path wins.
    mappings.sort_by_key(|m| std::cmp::Reverse(m.remote.len()));
    mappings
}

/// Where to listen for Xdebug: this machine only, plus the Docker bridges
/// when the project runs in containers (DDEV, Docker Compose), so PHP in a
/// container reaches it through host.docker.internal.
pub fn xdebug_addresses(root: &Path, port: u16) -> Vec<SocketAddr> {
    let mut addresses = vec![SocketAddr::from(([127, 0, 0, 1], port))];
    let containers = root.join(".ddev").is_dir()
        || [
            "docker-compose.yml",
            "docker-compose.yaml",
            "compose.yml",
            "compose.yaml",
        ]
        .iter()
        .any(|f| root.join(f).exists());
    if containers
        && let Ok(output) = std::process::Command::new("ip")
            .args(["-4", "-o", "addr", "show"])
            .output()
    {
        addresses.extend(bridge_addresses(
            &String::from_utf8_lossy(&output.stdout),
            port,
        ));
    }
    addresses
}

/// The addresses of Docker's bridges in `ip -4 -o addr show` output.
fn bridge_addresses(output: &str, port: u16) -> Vec<SocketAddr> {
    output
        .lines()
        .filter_map(|line| {
            let mut words = line.split_whitespace();
            let interface = words.nth(1)?;
            if interface != "docker0" && !interface.starts_with("br-") {
                return None;
            }
            let ip = words
                .skip_while(|w| *w != "inet")
                .nth(1)?
                .split('/')
                .next()?;
            Some(SocketAddr::new(ip.parse().ok()?, port))
        })
        .collect()
}

/// Delve: the configured one, on PATH, or in Go's bin folder.
pub fn find_dlv(settings: &Settings) -> Option<PathBuf> {
    let configured = settings.dlv_path.trim();
    if !configured.is_empty() {
        let path = match configured.strip_prefix("~/") {
            Some(rest) => dirs::home_dir()?.join(rest),
            None => PathBuf::from(configured),
        };
        return path.is_file().then_some(path);
    }
    if let Some(path) = crate::languages::which("dlv") {
        return Some(path);
    }
    let home = dirs::home_dir()?;
    let gopath = std::env::var_os("GOPATH")
        .map(PathBuf::from)
        .unwrap_or_else(|| home.join("go"));
    let installed = gopath.join("bin/dlv");
    installed.is_file().then_some(installed)
}

// ------------------------------------------------------------- the session

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RunState {
    Idle,
    Running,
    Paused,
}

pub enum DebuggerEvent {
    /// Show this 0-based line.
    Show(PathBuf, u32),
    /// Open the Debug window.
    Open,
    Notify(String),
}

struct Node {
    var: Variable,
    expanded: bool,
    loading: bool,
    children: Option<Vec<Node>>,
}

impl Node {
    fn new(var: Variable) -> Self {
        Node {
            var,
            expanded: false,
            loading: false,
            children: None,
        }
    }
}

/// A variable's place: among evaluated expressions or the frame's scopes,
/// then child indexes.
#[derive(Clone, Debug, PartialEq)]
struct NodePath {
    evaluated: bool,
    indexes: Vec<usize>,
}

pub struct Debugger {
    root: PathBuf,
    handle: Option<Handle>,
    /// The port while listening for Xdebug.
    xdebug_port: Option<u16>,
    state: RunState,
    title: SharedString,
    status: SharedString,
    frames: Vec<StackFrame>,
    selected: usize,
    vars: Vec<Node>,
    evaluated: Vec<Node>,
    /// Bumped whenever the variables are replaced, so late answers about
    /// the old ones are dropped.
    generation: u64,
    pending: HashMap<u64, (u64, NodePath)>,
    pending_eval: HashMap<u64, String>,
    next_request: u64,
    console: Vec<(SharedString, bool)>,
    console_scroll: ScrollHandle,
    eval_input: Entity<InputState>,
    focus_handle: FocusHandle,
    events_task: Option<Task<()>>,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<DebuggerEvent> for Debugger {}

impl Focusable for Debugger {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Debugger {
    pub fn new(root: PathBuf, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let eval_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("Evaluate expression (Enter)"));
        let subscription =
            cx.subscribe_in(&eval_input, window, |this, _, event: &InputEvent, _, cx| {
                if let InputEvent::PressEnter { .. } = event {
                    this.evaluate(cx);
                }
            });
        Debugger {
            root,
            handle: None,
            xdebug_port: None,
            state: RunState::Idle,
            title: SharedString::default(),
            status: "Not debugging".into(),
            frames: Vec::new(),
            selected: 0,
            vars: Vec::new(),
            evaluated: Vec::new(),
            generation: 0,
            pending: HashMap::new(),
            pending_eval: HashMap::new(),
            next_request: 1,
            console: Vec::new(),
            console_scroll: ScrollHandle::new(),
            eval_input,
            focus_handle: cx.focus_handle(),
            events_task: None,
            _subscriptions: vec![subscription],
        }
    }

    pub fn listening(&self) -> Option<u16> {
        self.xdebug_port
    }

    fn attach(
        &mut self,
        handle: Handle,
        events: smol::channel::Receiver<Event>,
        cx: &mut Context<Self>,
    ) {
        self.handle = Some(handle);
        self.events_task = Some(cx.spawn(async move |this, cx| {
            while let Ok(event) = events.recv().await {
                if this
                    .update(cx, |debugger, cx| debugger.on_event(event, cx))
                    .is_err()
                {
                    break;
                }
            }
        }));
    }

    fn begin(&mut self, title: impl Into<SharedString>, cx: &mut Context<Self>) {
        self.end_session(cx);
        self.title = title.into();
        self.console.clear();
        self.evaluated.clear();
        cx.emit(DebuggerEvent::Open);
    }

    /// Debugs a Go program or test with Delve.
    pub fn debug_go(&mut self, target: GoTarget, cx: &mut Context<Self>) {
        let Some(dlv) = find_dlv(Settings::global(cx)) else {
            cx.emit(DebuggerEvent::Notify(
                "Delve isn't installed. Install it with: go install github.com/go-delve/delve/cmd/dlv@latest".into(),
            ));
            return;
        };
        self.begin(target.title.clone(), cx);
        self.status = "Building…".into();
        self.state = RunState::Running;
        let breakpoints = snapshot(cx);
        let (events_tx, events) = smol::channel::unbounded();
        let start = cx.background_spawn(async move {
            dap::start_delve(&dlv, &target.cwd, target.launch, breakpoints, events_tx)
        });
        self.events_task = Some(cx.spawn(async move |this, cx| {
            let handle = match start.await {
                Ok(handle) => handle,
                Err(err) => {
                    let _ = this.update(cx, |debugger, cx| {
                        debugger.state = RunState::Idle;
                        debugger.status = "Not debugging".into();
                        debugger.push_console(format!("{err:#}"), true);
                        cx.notify();
                    });
                    return;
                }
            };
            let _ = this.update(cx, |debugger, cx| debugger.attach(handle, events, cx));
        }));
        cx.notify();
    }

    /// Starts listening for Xdebug; returns whether it is listening.
    pub fn listen(&mut self, cx: &mut Context<Self>) -> bool {
        if self.xdebug_port.is_some() {
            return true;
        }
        self.begin("PHP (Xdebug)", cx);
        let port = Settings::global(cx).xdebug_port;
        let addresses = xdebug_addresses(&self.root, port);
        let (events_tx, events) = smol::channel::unbounded();
        match dbgp::listen(
            &addresses,
            xdebug_mappings(&self.root),
            snapshot(cx),
            events_tx,
        ) {
            Ok((handle, port)) => {
                self.xdebug_port = Some(port);
                self.attach(handle, events, cx);
                self.status = format!("Listening for Xdebug on port {port}").into();
                let others = addresses.len() - 1;
                if others > 0 {
                    self.push_console(
                        format!("Listening on port {port}, also for {others} Docker network(s)."),
                        false,
                    );
                }
                cx.notify();
                true
            }
            Err(err) => {
                self.status = "Not debugging".into();
                cx.emit(DebuggerEvent::Notify(format!(
                    "Couldn't listen for Xdebug: {err:#}"
                )));
                cx.notify();
                false
            }
        }
    }

    pub fn toggle_listening(&mut self, cx: &mut Context<Self>) {
        if self.xdebug_port.is_some() {
            self.end_session(cx);
        } else {
            self.listen(cx);
        }
    }

    /// Ends the session, or stops listening, without waiting for it.
    fn end_session(&mut self, cx: &mut Context<Self>) {
        if let Some(handle) = self.handle.take() {
            handle.send(Command::Quit);
        }
        self.events_task = None;
        if self.xdebug_port.take().is_some() {
            self.push_console("Stopped listening for Xdebug.", false);
        }
        self.state = RunState::Idle;
        self.status = "Not debugging".into();
        self.clear_frames(cx);
        cx.notify();
    }

    /// Ctrl+F2: ends the program (Go) or the request (PHP); when PHP isn't
    /// in a request, stops listening.
    pub fn stop(&mut self, cx: &mut Context<Self>) {
        match (&self.handle, self.xdebug_port, self.state) {
            (Some(handle), None, _) => handle.send(Command::Stop),
            (Some(handle), Some(_), RunState::Running | RunState::Paused) => {
                handle.send(Command::Stop)
            }
            (Some(_), Some(_), RunState::Idle) => self.end_session(cx),
            (None, ..) => {}
        }
    }

    pub fn step(&mut self, command: Command, cx: &mut Context<Self>) {
        if self.state != RunState::Paused {
            return;
        }
        if let Some(handle) = &self.handle {
            handle.send(command);
        }
        cx.notify();
    }

    pub fn breakpoints_changed(&self, path: &Path, cx: &App) {
        if let Some(handle) = &self.handle {
            handle.send(Command::Breakpoints(
                path.to_path_buf(),
                breakpoints_of(path, cx),
            ));
        }
    }

    fn push_console(&mut self, text: impl Into<String>, error: bool) {
        let text = text.into();
        for line in text.trim_end_matches('\n').split('\n') {
            self.console.push((line.to_string().into(), error));
        }
        let excess = self.console.len().saturating_sub(5000);
        self.console.drain(..excess);
        self.console_scroll.scroll_to_bottom();
    }

    fn clear_frames(&mut self, cx: &mut Context<Self>) {
        self.frames.clear();
        self.vars.clear();
        self.generation += 1;
        self.pending.clear();
        if let Some(state) = cx.try_global::<DebugState>()
            && state.execution.is_some()
        {
            cx.global_mut::<DebugState>().execution = None;
            cx.refresh_windows();
        }
    }

    fn on_event(&mut self, event: Event, cx: &mut Context<Self>) {
        match event {
            Event::Status(status) => self.status = status.into(),
            Event::Started(title) => {
                self.title = title.into();
                self.state = RunState::Running;
                self.status = "Running".into();
                self.clear_frames(cx);
                self.evaluated.clear();
                cx.emit(DebuggerEvent::Open);
            }
            Event::Running => {
                self.state = RunState::Running;
                self.status = "Running".into();
                self.clear_frames(cx);
            }
            Event::Stopped { frames, reason } => {
                self.state = RunState::Paused;
                self.status = format!("Paused ({reason})").into();
                self.frames = frames;
                self.select_frame(0, cx);
                cx.emit(DebuggerEvent::Open);
            }
            Event::Scopes { frame, vars } => {
                if frame == self.selected {
                    self.vars = vars.into_iter().map(Node::new).collect();
                    if !self.vars.is_empty() {
                        self.toggle_node(
                            NodePath {
                                evaluated: false,
                                indexes: vec![0],
                            },
                            cx,
                        );
                    }
                }
            }
            Event::Children { request, vars } => {
                if let Some((generation, path)) = self.pending.remove(&request)
                    && generation == self.generation
                    && let Some(node) = self.node_mut(&path)
                {
                    node.children = Some(vars.into_iter().map(Node::new).collect());
                    node.loading = false;
                    node.expanded = true;
                }
            }
            Event::Evaluated { request, result } => {
                let expression = self.pending_eval.remove(&request).unwrap_or_default();
                match result {
                    Ok(var) => self.evaluated.insert(0, Node::new(var)),
                    Err(err) => self.push_console(format!("{expression}: {err}"), true),
                }
            }
            Event::Output { text, error } => self.push_console(text, error),
            Event::Ended(message) => {
                self.state = RunState::Idle;
                self.clear_frames(cx);
                self.push_console(message.clone(), false);
                self.status = match self.xdebug_port {
                    Some(port) => format!("Listening for Xdebug on port {port}").into(),
                    None => message.into(),
                };
            }
            Event::Closed(error) => {
                self.handle = None;
                self.xdebug_port = None;
                self.state = RunState::Idle;
                self.clear_frames(cx);
                if let Some(error) = error {
                    self.push_console(error, true);
                }
            }
        }
        cx.notify();
    }

    fn select_frame(&mut self, ix: usize, cx: &mut Context<Self>) {
        let Some(frame) = self.frames.get(ix).cloned() else {
            return;
        };
        self.selected = ix;
        self.generation += 1;
        self.vars.clear();
        cx.default_global::<DebugState>().execution = frame.path.clone().map(|p| (p, frame.line));
        cx.refresh_windows();
        if let Some(path) = frame.path {
            cx.emit(DebuggerEvent::Show(path, frame.line));
        }
        if let Some(handle) = &self.handle {
            handle.send(Command::Scopes(ix));
        }
        cx.notify();
    }

    fn node_mut(&mut self, path: &NodePath) -> Option<&mut Node> {
        let mut list = if path.evaluated {
            &mut self.evaluated
        } else {
            &mut self.vars
        };
        let (last, parents) = path.indexes.split_last()?;
        for &ix in parents {
            list = list.get_mut(ix)?.children.as_mut()?;
        }
        list.get_mut(*last)
    }

    fn toggle_node(&mut self, path: NodePath, cx: &mut Context<Self>) {
        let request = self.next_request;
        let generation = self.generation;
        let Some(node) = self.node_mut(&path) else {
            return;
        };
        let load = if node.expanded {
            node.expanded = false;
            None
        } else if node.children.is_some() {
            node.expanded = true;
            None
        } else if node.loading {
            None
        } else {
            node.loading = true;
            node.var.children.clone()
        };
        if let Some(reference) = load
            && let Some(handle) = &self.handle
        {
            self.next_request += 1;
            self.pending.insert(request, (generation, path));
            handle.send(Command::Children(request, reference));
        }
        cx.notify();
    }

    fn evaluate(&mut self, cx: &mut Context<Self>) {
        let expression = self.eval_input.read(cx).value().trim().to_string();
        if expression.is_empty() || self.state != RunState::Paused {
            return;
        }
        let Some(handle) = &self.handle else { return };
        let request = self.next_request;
        self.next_request += 1;
        self.pending_eval.insert(request, expression.clone());
        handle.send(Command::Evaluate(request, self.selected, expression));
    }

    /// The variable rows to show: (place, depth, node).
    fn rows(&self) -> Vec<(NodePath, usize, &Node)> {
        fn walk<'a>(
            nodes: &'a [Node],
            evaluated: bool,
            prefix: &[usize],
            depth: usize,
            out: &mut Vec<(NodePath, usize, &'a Node)>,
        ) {
            for (ix, node) in nodes.iter().enumerate() {
                let mut indexes = prefix.to_vec();
                indexes.push(ix);
                out.push((
                    NodePath {
                        evaluated,
                        indexes: indexes.clone(),
                    },
                    depth,
                    node,
                ));
                if node.expanded
                    && let Some(children) = &node.children
                {
                    walk(children, evaluated, &indexes, depth + 1, out);
                }
            }
        }
        let mut out = Vec::new();
        walk(&self.evaluated, true, &[], 0, &mut out);
        walk(&self.vars, false, &[], 0, &mut out);
        out
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;
    use std::path::{Path, PathBuf};

    use super::{bridge_addresses, go_target, package_name, php_debug_task, shifted};

    #[test]
    fn breakpoints_follow_their_lines() {
        let rows: BTreeSet<u32> = [2, 5, 9].into();
        // Two lines inserted on row 3.
        assert_eq!(shifted(&rows, (3, 4), 3, 5), [2, 7, 11].into());
        // Enter at the very start of row 5 pushes its breakpoint down.
        assert_eq!(shifted(&rows, (5, 0), 5, 6), [2, 6, 10].into());
        // Rows 4–6 removed: the breakpoint on 5 lands on 4.
        assert_eq!(shifted(&rows, (4, 0), 6, 4), [2, 4, 7].into());
        // Typing within a line changes nothing.
        assert_eq!(shifted(&rows, (5, 3), 5, 5), rows);
    }

    #[test]
    fn finds_docker_bridges() {
        let output = "1: lo    inet 127.0.0.1/8 scope host lo\n\
                      2: enp4s0    inet 10.0.0.5/24 brd 10.0.0.255 scope global enp4s0\n\
                      3: docker0    inet 172.17.0.1/16 brd 172.17.255.255 scope global docker0\n\
                      4: br-1a2b3c    inet 172.18.0.1/16 brd 172.18.255.255 scope global br-1a2b3c\n";
        let found: Vec<String> = bridge_addresses(output, 9003)
            .iter()
            .map(|a| a.to_string())
            .collect();
        assert_eq!(found, ["172.17.0.1:9003", "172.18.0.1:9003"]);
    }

    #[test]
    fn picks_what_to_debug_in_go() {
        let root = std::env::temp_dir().join(format!("devixar-debug-{}", std::process::id()));
        std::fs::create_dir_all(root.join("cmd/server")).unwrap();
        std::fs::create_dir_all(root.join("pkg")).unwrap();
        std::fs::write(root.join("go.mod"), "module x\n").unwrap();
        std::fs::write(
            root.join("cmd/server/main.go"),
            "package main\n\nfunc main() {}\n",
        )
        .unwrap();
        std::fs::write(root.join("pkg/lib.go"), "package pkg\n").unwrap();

        let test =
            "package pkg\n\nimport \"testing\"\n\nfunc TestAdd(t *testing.T) {\n\tt.Log(1)\n}\n";
        let cursor = test.find("t.Log").unwrap();
        let target = go_target(&root, &root.join("pkg/lib_test.go"), test, cursor, "go").unwrap();
        assert_eq!(target.title, "go test TestAdd");
        assert_eq!(target.launch["mode"], "test");
        assert_eq!(target.launch["args"][1], "^TestAdd$");

        let target = go_target(&root, &root.join("pkg/lib.go"), "package pkg\n", 0, "go").unwrap();
        assert_eq!(target.title, "go run ./cmd/server");
        assert_eq!(
            Path::new(target.launch["program"].as_str().unwrap()),
            root.join("cmd").join("server")
        );
        let _ = std::fs::remove_dir_all(&root);
        assert_eq!(
            package_name("// x\npackage main\n").as_deref(),
            Some("main")
        );
    }

    #[test]
    fn php_debug_runs_with_xdebug_on() {
        let task = php_debug_task(
            Path::new("/nonexistent/site"),
            Path::new("/nonexistent/site/bin/run.php"),
            None,
            9003,
        );
        assert_eq!(
            task.command,
            "XDEBUG_MODE=debug XDEBUG_SESSION=devixar XDEBUG_CONFIG='client_host=127.0.0.1 client_port=9003' php bin/run.php"
        );
        let _ = PathBuf::new();
    }
}
