//! A terminal session: a shell on a PTY, parsed by `alacritty_terminal`.
//!
//! The PTY reader runs on alacritty's own thread. Everything it reports
//! (new output, title changes, the child exiting) arrives on [`Session::events`],
//! which the view drains on the UI thread.

use std::borrow::Cow;
use std::collections::HashMap;
#[cfg(unix)]
use std::os::fd::AsRawFd;
use std::path::PathBuf;
use std::sync::Arc;

use alacritty_terminal::event::{Event, EventListener, Notify, OnResize, WindowSize};
use alacritty_terminal::event_loop::{EventLoop, Msg, Notifier};
use alacritty_terminal::grid::{Dimensions, Scroll};
use alacritty_terminal::sync::FairMutex;
use alacritty_terminal::term::{Config, Term, TermMode};
use alacritty_terminal::tty;
use anyhow::{Context as _, Result};

/// Grid size of a terminal, in cells, plus the cell size in pixels that
/// programs can query (`TIOCGWINSZ`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GridSize {
    pub columns: usize,
    pub lines: usize,
    pub cell_width: u16,
    pub cell_height: u16,
}

impl GridSize {
    fn window_size(self) -> WindowSize {
        WindowSize {
            num_lines: self.lines as u16,
            num_cols: self.columns as u16,
            cell_width: self.cell_width,
            cell_height: self.cell_height,
        }
    }
}

impl Dimensions for GridSize {
    fn total_lines(&self) -> usize {
        self.lines
    }

    fn screen_lines(&self) -> usize {
        self.lines
    }

    fn columns(&self) -> usize {
        self.columns
    }
}

fn term_config() -> Config {
    Config {
        scrolling_history: 10_000,
        // Programs may turn on the kitty keyboard protocol (keys.rs).
        kitty_keyboard: true,
        ..Config::default()
    }
}

/// Forwards alacritty's events to the UI thread.
#[derive(Clone)]
pub struct EventProxy(smol::channel::Sender<Event>);

impl EventListener for EventProxy {
    fn send_event(&self, event: Event) {
        let _ = self.0.try_send(event);
    }
}

/// What to run in a new terminal.
#[derive(Clone, Debug, Default)]
pub struct Launch {
    /// Working directory; the shell's default when `None`.
    pub cwd: Option<PathBuf>,
    /// A command typed into the shell once it starts, as if the user typed it.
    /// The shell stays open afterwards, like a terminal tab in an IDE.
    pub command: Option<String>,
    /// Run `command` as a task: on Unix it runs in the user's shell before
    /// the interactive one starts, and its exit code is reported (see
    /// [`TASK_EXIT_TITLE`]) and printed.
    pub task: bool,
    /// Extra environment variables, such as OLLAMA_HOST.
    pub env: Vec<(String, String)>,
}

/// A task's exit code comes back as a window title "devixar-exit:<code>",
/// which the view takes off rather than shows.
pub const TASK_EXIT_TITLE: &str = "devixar-exit:";

/// Runs a task ($2) in the user's shell ($1, interactive so its rc file sets
/// PATH as in a terminal, and a login shell where terminals start one: $3
/// is `-l` there, else empty), reports and prints its exit code, then
/// becomes that shell for whatever comes next: through Devixar's own
/// program ($4, [`FOREGROUND_ARG`]), which first takes the terminal back
/// from the task.
#[cfg(unix)]
const TASK_WRAPPER: &str = r#""$1" $3 -i -c "$2"; s=$?
printf '\033]2;devixar-exit:%d\007' "$s"
if [ "$s" -eq 0 ]; then printf '\n\033[2mProcess finished with exit code 0\033[0m\n'
else printf '\n\033[31mProcess finished with exit code %d\033[0m\n' "$s"; fi
[ -x "$4" ] && exec "$4" --task-shell "$1" $3
exec "$1" $3"#;

/// The first argument that runs Devixar's program as [`foreground_exec`].
#[cfg(unix)]
pub const FOREGROUND_ARG: &str = "--task-shell";

/// Gives the terminal on standard input to this process's group, then runs
/// `args` (a program and its arguments) in its place. The end of a task:
/// the task's shell may have moved the terminal to a process group of its
/// own and ended without giving it back, as zsh does, and a shell started
/// outside the terminal's group can't read it ("zsh: can't set tty pgrp",
/// "error on TTY read: Input/output error").
#[cfg(unix)]
pub fn foreground_exec(args: &[std::ffi::OsString]) -> ! {
    use std::os::unix::process::CommandExt as _;
    // SAFETY: plain libc calls on the standard input, before anything else
    // runs. With SIGTTOU ignored, a process outside the terminal's group may
    // set it, rather than be stopped or refused.
    unsafe {
        let old = libc::signal(libc::SIGTTOU, libc::SIG_IGN);
        libc::tcsetpgrp(0, libc::getpgrp());
        libc::signal(libc::SIGTTOU, old);
    }
    let Some((program, rest)) = args.split_first() else {
        std::process::exit(2);
    };
    let err = std::process::Command::new(program).args(rest).exec();
    eprintln!("{}: {}: {err}", crate::APP_NAME, program.to_string_lossy());
    std::process::exit(127);
}

pub struct Session {
    term: Arc<FairMutex<Term<EventProxy>>>,
    notifier: Notifier,
    events: smol::channel::Receiver<Event>,
    size: GridSize,
    #[cfg(unix)]
    pty_fd: i32,
    #[cfg(unix)]
    child_pid: i32,
    /// The shell's process, where the system tells.
    pid: Option<u32>,
}

/// Removes the variables that describe the terminal Devixar was started
/// from (Tilix, GNOME Terminal, tmux, …), so its terminal tabs, tasks and
/// language servers don't think they run there. Call first thing in `main`.
pub fn forget_parent_terminal() {
    let names: Vec<String> = std::env::vars_os()
        .filter_map(|(name, _)| name.into_string().ok())
        .filter(|name| parent_terminal_var(name))
        .collect();
    for name in names {
        // SAFETY: called at the start of `main`, before any other thread
        // exists that could read the environment.
        unsafe { std::env::remove_var(name) };
    }
}

fn parent_terminal_var(name: &str) -> bool {
    const NAMES: &[&str] = &[
        "TERM_PROGRAM",
        "TERM_PROGRAM_VERSION",
        "TERMINAL_EMULATOR",
        "VTE_VERSION",
        "WINDOWID",
        "COLUMNS",
        "LINES",
        "TMUX",
        "TMUX_PANE",
        "STY",
        "LC_TERMINAL",
        "LC_TERMINAL_VERSION",
    ];
    const PREFIXES: &[&str] = &[
        "TILIX_",
        "GNOME_TERMINAL_",
        "KONSOLE_",
        "KITTY_",
        "ALACRITTY_",
        "WEZTERM_",
        "TERMINATOR_",
        "GHOSTTY_",
        "ITERM_",
        "WT_",
    ];
    NAMES.contains(&name) || PREFIXES.iter().any(|prefix| name.starts_with(prefix))
}

impl Session {
    pub fn spawn(launch: &Launch, size: GridSize, id: u64) -> Result<Self> {
        let (tx, rx) = smol::channel::unbounded();
        let proxy = EventProxy(tx);

        let term = Arc::new(FairMutex::new(Term::new(
            term_config(),
            &size,
            proxy.clone(),
        )));

        let mut env = HashMap::new();
        env.insert("TERM".to_string(), "xterm-256color".to_string());
        env.insert("COLORTERM".to_string(), "truecolor".to_string());
        env.insert("TERM_PROGRAM".to_string(), crate::APP_NAME.to_string());
        env.insert(
            "TERM_PROGRAM_VERSION".to_string(),
            env!("CARGO_PKG_VERSION").to_string(),
        );
        for (key, value) in &launch.env {
            env.insert(key.clone(), value.clone());
        }

        // A task's command runs in a wrapper that reports its exit code (Unix shells only); else
        // the command is typed into the shell once it starts.
        let wrapped = cfg!(unix) && launch.task && launch.command.is_some();
        // A login shell on macOS, as Terminal starts.
        #[cfg(unix)]
        let login_args: Vec<String> = crate::platform::login_shell_args()
            .iter()
            .map(|a| a.to_string())
            .collect();
        #[cfg(unix)]
        let shell = match (&launch.command, wrapped) {
            (Some(command), true) => tty::Shell::new(
                "/bin/sh".to_string(),
                vec![
                    "-c".into(),
                    TASK_WRAPPER.into(),
                    "devixar-task".into(),
                    default_shell(),
                    command.clone(),
                    login_args.join(" "),
                    std::env::current_exe()
                        .map(|exe| exe.to_string_lossy().into_owned())
                        .unwrap_or_default(),
                ],
            ),
            _ => tty::Shell::new(default_shell(), login_args),
        };
        #[cfg(not(unix))]
        let shell = tty::Shell::new(default_shell(), vec![]);

        let options = tty::Options {
            shell: Some(shell),
            working_directory: launch.cwd.clone(),
            drain_on_exit: true,
            env,
            // The shell's arguments quoted as the C runtime reads them (it gets none today).
            #[cfg(windows)]
            escape_args: true,
        };
        let pty = tty::new(&options, size.window_size(), id).context("could not open a PTY")?;
        #[cfg(unix)]
        let (pty_fd, child_pid) = (pty.file().as_raw_fd(), pty.child().id() as i32);
        #[cfg(unix)]
        let pid = Some(pty.child().id());
        #[cfg(windows)]
        let pid = pty.child_watcher().pid().map(|pid| pid.get());
        #[cfg(not(any(unix, windows)))]
        let pid = None;

        let event_loop = EventLoop::new(term.clone(), proxy, pty, true, false)
            .context("could not start the PTY reader")?;
        let notifier = Notifier(event_loop.channel());
        event_loop.spawn();

        let session = Self {
            term,
            notifier,
            events: rx,
            size,
            #[cfg(unix)]
            pty_fd,
            #[cfg(unix)]
            child_pid,
            pid,
        };
        if let Some(command) = launch.command.as_ref().filter(|_| !wrapped) {
            session.run_command(command);
        }
        Ok(session)
    }

    pub fn events(&self) -> smol::channel::Receiver<Event> {
        self.events.clone()
    }

    pub fn term(&self) -> &Arc<FairMutex<Term<EventProxy>>> {
        &self.term
    }

    pub fn size(&self) -> GridSize {
        self.size
    }

    pub fn write(&self, bytes: impl Into<Cow<'static, [u8]>>) {
        let bytes = bytes.into();
        if bytes.is_empty() {
            return;
        }
        self.notifier.notify(bytes);
    }

    /// Types `command` and presses Enter.
    pub fn run_command(&self, command: &str) {
        let mut line = command.trim_end().to_string();
        line.push('\r');
        self.write(line.into_bytes());
    }

    pub fn paste(&self, text: &str) {
        let bracketed = self.term.lock().mode().contains(TermMode::BRACKETED_PASTE);
        // A pasted newline is a carriage return to a terminal.
        let text = text.replace("\r\n", "\r").replace('\n', "\r");
        if bracketed {
            let text = text.replace("\x1b[201~", "");
            self.write(format!("\x1b[200~{text}\x1b[201~").into_bytes());
        } else {
            self.write(text.into_bytes());
        }
    }

    pub fn resize(&mut self, size: GridSize) {
        if size == self.size || size.columns == 0 || size.lines == 0 {
            return;
        }
        self.size = size;
        self.notifier.on_resize(size.window_size());
        self.term.lock().resize(size);
    }

    pub fn scroll(&self, scroll: Scroll) {
        self.term.lock().scroll_display(scroll);
    }

    pub fn mode(&self) -> TermMode {
        *self.term.lock().mode()
    }

    /// The shell's process id, for the memory indicator.
    pub fn pid(&self) -> Option<u32> {
        self.pid
    }

    /// The folders the terminal's programs are in now: the one in the
    /// foreground (a build, an agent), then the shell. Paths in the output
    /// are written from one of these.
    pub fn working_folders(&self) -> Vec<PathBuf> {
        let mut pids: Vec<u32> = Vec::new();
        #[cfg(unix)]
        {
            // SAFETY: tcgetpgrp only reads the PTY's foreground process group.
            let foreground = unsafe { libc::tcgetpgrp(self.pty_fd) };
            pids.extend(u32::try_from(foreground).ok().filter(|pid| *pid > 0));
        }
        pids.extend(self.pid);
        let mut folders: Vec<PathBuf> = Vec::new();
        for folder in pids.into_iter().filter_map(process_folder) {
            if !folders.contains(&folder) {
                folders.push(folder);
            }
        }
        folders
    }

    /// Whether a program other than the shell runs in the foreground, such as
    /// a dev server or `npm install`.
    #[cfg(unix)]
    pub fn is_busy(&self) -> bool {
        // SAFETY: tcgetpgrp only reads the PTY's foreground process group.
        let pgrp = unsafe { libc::tcgetpgrp(self.pty_fd) };
        pgrp > 0 && pgrp != self.child_pid
    }

    /// Windows' console has no foreground process group to ask.
    #[cfg(not(unix))]
    pub fn is_busy(&self) -> bool {
        false
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        let _ = self.notifier.0.send(Msg::Shutdown);
    }
}

pub fn default_shell() -> String {
    crate::platform::default_shell()
}

/// The folder a process is in now.
#[cfg(target_os = "linux")]
fn process_folder(pid: u32) -> Option<PathBuf> {
    std::fs::read_link(format!("/proc/{pid}/cwd")).ok()
}

#[cfg(not(target_os = "linux"))]
fn process_folder(pid: u32) -> Option<PathBuf> {
    use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, System, UpdateKind};
    let pid = Pid::from_u32(pid);
    let mut system = System::new().ok()?;
    system.refresh_processes_specifics(
        ProcessesToUpdate::Some(&[pid]),
        false,
        ProcessRefreshKind::nothing()
            .with_cwd(UpdateKind::Always)
            .without_tasks(),
    );
    system.process(pid)?.cwd().map(PathBuf::from)
}

/// A terminal with no program behind it, and what it would send to one:
/// tests write a program's output into it by hand.
#[cfg(test)]
pub fn test_term(
    columns: usize,
    lines: usize,
    output: &[u8],
) -> (Term<EventProxy>, smol::channel::Receiver<Event>) {
    let (tx, events) = smol::channel::unbounded();
    let size = GridSize {
        columns,
        lines,
        cell_width: 8,
        cell_height: 16,
    };
    let mut term = Term::new(term_config(), &size, EventProxy(tx));
    alacritty_terminal::vte::ansi::Processor::<alacritty_terminal::vte::ansi::StdSyncHandler>::new(
    )
    .advance(&mut term, output);
    (term, events)
}

#[cfg(all(test, unix))]
mod tests {
    /// What Claude Code does at its start: ask, then turn the protocol on.
    #[test]
    fn programs_can_turn_on_the_kitty_keyboard_protocol() {
        use alacritty_terminal::vte::ansi::Processor;

        let (mut term, events) = super::test_term(80, 24, b"");
        let mut parser: Processor = Processor::new();

        parser.advance(&mut term, b"\x1b[?u");
        let answer = std::iter::from_fn(|| events.try_recv().ok()).find_map(|event| match event {
            super::Event::PtyWrite(text) => Some(text),
            _ => None,
        });
        assert_eq!(answer.as_deref(), Some("\x1b[?0u"));

        parser.advance(&mut term, b"\x1b[>1u");
        assert!(
            term.mode()
                .contains(super::TermMode::DISAMBIGUATE_ESC_CODES)
        );
        parser.advance(&mut term, b"\x1b[<u");
        assert!(
            !term
                .mode()
                .intersects(super::TermMode::KITTY_KEYBOARD_PROTOCOL)
        );
    }

    #[test]
    fn forgets_the_parent_terminal_only() {
        for name in [
            "TILIX_ID",
            "GNOME_TERMINAL_SCREEN",
            "GNOME_TERMINAL_SERVICE",
            "VTE_VERSION",
            "TMUX",
            "KITTY_WINDOW_ID",
            "TERM_PROGRAM",
        ] {
            assert!(super::parent_terminal_var(name), "{name}");
        }
        for name in [
            "TERM",
            "PATH",
            "HOME",
            "SHELL",
            "LANG",
            "DISPLAY",
            "WAYLAND_DISPLAY",
            "SSH_AUTH_SOCK",
        ] {
            assert!(!super::parent_terminal_var(name), "{name}");
        }
    }

    /// The wrapper reports a task's exit code as a title and prints it.
    #[test]
    fn task_wrapper_reports_the_exit_code() {
        let out = std::process::Command::new("/bin/sh")
            .args([
                "-c",
                super::TASK_WRAPPER,
                "devixar-task",
                "/bin/sh",
                "echo hi; exit 3",
                "",
            ])
            .stdin(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .output()
            .unwrap();
        let text = String::from_utf8_lossy(&out.stdout);
        assert!(
            text.starts_with("hi\n\x1b]2;devixar-exit:3\x07"),
            "{text:?}"
        );
        assert!(
            text.contains("Process finished with exit code 3"),
            "{text:?}"
        );
    }

    /// The wrapper ends in Devixar's program, which `main` turns into the
    /// shell, in the terminal's foreground.
    #[test]
    fn task_wrapper_hands_the_terminal_back() {
        let end = format!("exec \"$4\" {} \"$1\" $3", super::FOREGROUND_ARG);
        assert!(
            super::TASK_WRAPPER.contains(&end),
            "{}",
            super::TASK_WRAPPER
        );
    }

    /// As a login shell (macOS): the same, whatever the profile prints.
    #[test]
    fn task_wrapper_runs_login_shells() {
        let out = std::process::Command::new("/bin/sh")
            .args([
                "-c",
                super::TASK_WRAPPER,
                "devixar-task",
                "/bin/sh",
                "exit 4",
                "-l",
            ])
            .stdin(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .output()
            .unwrap();
        let text = String::from_utf8_lossy(&out.stdout);
        assert!(text.contains("\x1b]2;devixar-exit:4\x07"), "{text:?}");
    }
}
