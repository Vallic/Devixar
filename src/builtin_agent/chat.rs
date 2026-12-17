//! The terminal front of Devixar's own agent: `devixar --chat NAME`.
//!
//! In a terminal it is an inline chat in the manner of Claude Code and
//! Codex, written into the terminal's scrollback rather than taking over
//! the screen: a welcome card, the prompt in a box with line editing and
//! history, a spinner with the time taken (Esc stops the turn), answers
//! drawn from their Markdown, each tool call as a `● Tool(what)` line with
//! its result under `└`, edits as diffs, questions as a menu, and under the
//! prompt the mode (Shift+Tab changes it), the model and the context in
//! use. With its input or output not a terminal (a pipe, a test) it reads
//! lines and writes the same transcript, without colors or a spinner.

use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, TryRecvError};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::{Result, anyhow};
use crossterm::event::{Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use serde_json::{Value, json};
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

use super::{Agent, AiProvider, Answer, Mode, Session, agent_name};

/// How much of an edit's diff a question shows.
const DIFF_LINES: usize = 60;
/// How much of it the transcript shows for an edit made without asking.
const DIFF_LINES_DONE: usize = 16;
/// Output lines of a command shown under it.
const OUTPUT_LINES: usize = 4;
/// The spinner's frames.
const FRAMES: [&str; 6] = ["·", "✢", "✳", "✶", "✻", "✽"];

/// The chat's commands, as `/help` and the suggestions under the prompt
/// list them.
const COMMANDS: [(&str, &str); 7] = [
    ("/help", "commands and keys"),
    ("/mode", "ask, auto-edit or plan"),
    ("/model", "choose the model"),
    ("/clear", "start a new conversation (this one stays saved)"),
    ("/thinking", "show or hide the model's thinking"),
    ("/exit", "quit"),
    ("/quit", "quit"),
];

/// Runs the chat for `provider` in `root` until its input ends or the
/// user leaves. `interactive`: stdin and stdout are a terminal, so keys
/// are read raw and drawn as they come; otherwise `input` is read in lines.
#[allow(clippy::too_many_arguments)]
pub(super) fn run(
    provider: AiProvider,
    root: PathBuf,
    mcp: Vec<crate::mcp::ServerDef>,
    sandbox: Option<crate::sandbox::SandboxSettings>,
    reload_sandbox: Option<super::SandboxSource>,
    store: Option<PathBuf>,
    resume: Option<super::Resume>,
    input: Box<dyn BufRead + Send>,
    out: Box<dyn Write + Send>,
    auto: bool,
    color: bool,
    interactive: bool,
) -> Result<()> {
    let _raw = if interactive {
        Some(RawMode::enter()?)
    } else {
        None
    };
    let keys = interactive.then(|| {
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::Builder::new()
            .name("chat-keys".into())
            .spawn(move || {
                while let Ok(event) = crossterm::event::read() {
                    if tx.send(event).is_err() {
                        break;
                    }
                }
            })
            .ok();
        Mutex::new(rx)
    });
    let style = Style::new(color);
    let front = ChatFront {
        screen: Mutex::new(Screen {
            out,
            raw: interactive,
            spin: None,
            drawn: false,
            line_start: true,
            waiting: (0, String::new()),
        }),
        style,
        keys,
        lines: (!interactive).then(|| Mutex::new(input)),
        auto,
        view: Mutex::new(View::default()),
        session: Mutex::new(None),
        context_window: provider.context_window,
        busy: AtomicBool::new(false),
        quit: AtomicBool::new(false),
        typeahead: Mutex::new(String::new()),
        queued: Mutex::new(Vec::new()),
    };
    let agent = Arc::new(Agent {
        provider: provider.clone(),
        out: Mutex::new(Box::new(std::io::sink())),
        next_id: AtomicI64::new(1),
        pending: Mutex::default(),
        sessions: Mutex::default(),
        fs: Mutex::default(),
        next_session: AtomicU64::new(1),
        mcp: Mutex::new(None),
        sandbox,
        reload_sandbox,
        chat: Some(front),
        store: store.clone(),
    });
    let front = agent.chat.as_ref().expect("the chat front");
    if interactive {
        let agent = agent.clone();
        std::thread::Builder::new()
            .name("chat-spinner".into())
            .spawn(move || {
                let front = agent.chat.as_ref().expect("the chat front");
                while !front.quit.load(Ordering::Relaxed) {
                    std::thread::sleep(Duration::from_millis(100));
                    front.tick();
                }
            })
            .ok();
    }

    // No editor behind a chat: files are read and written on disk.
    let saved = match (&resume, &store) {
        (None, _) => None,
        (Some(_), None) => return Err(anyhow!("conversations are not saved here")),
        (Some(resume), Some(base)) => {
            let root = super::canonical(&root);
            let id = match resume {
                super::Resume::Id(id) => id.clone(),
                super::Resume::Latest => match super::store::list(base, &root).first() {
                    Some(latest) => latest.id.clone(),
                    None => {
                        front.quit.store(true, Ordering::Relaxed);
                        return Err(anyhow!("no saved conversation in {}", root.display()));
                    }
                },
            };
            match super::store::load(base, &root, &id) {
                Ok(saved) => Some(saved),
                Err(err) => {
                    front.quit.store(true, Ordering::Relaxed);
                    return Err(err);
                }
            }
        }
    };
    let earlier = saved.as_ref().map(|s| s.1.clone());
    front.spin_start(&format!("Starting {}", provider.name));
    let made = agent.make_session(root.clone(), &mcp, saved);
    front.spin_stop();
    let session = match made {
        Ok((_, _, session)) => session,
        Err(err) => {
            front.print(&format!("{}\n", style.red(&format!("✗ {}", err.1))));
            front.quit.store(true, Ordering::Relaxed);
            return Err(
                anyhow!(err.1).context(format!("starting the session for {}", provider.name))
            );
        }
    };
    *front.session.lock().unwrap() = Some(session.clone());
    front.welcome(&provider.name, &root, &agent.mcp_notes());
    if let Some(messages) = earlier {
        front.print(&format!(
            "{}\n",
            style.dim(&format!("  Resuming conversation {}", session.id))
        ));
        agent.replay(&session.id, &messages);
        front.end_replay();
    }

    let mut session = session;
    let mut editor = Editor::default();
    let mut next: Option<String> = None;
    loop {
        let line = match next.take() {
            // Queued while the last turn ran: sent as if typed now.
            Some(line) => {
                front.print("\n");
                front.echo(&line);
                editor.history.push(line.clone());
                line
            }
            None => match front.read_prompt(&mut editor) {
                Some(line) => line,
                None => break,
            },
        };
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        if line == "/clear" {
            // A new conversation; the one before stays saved.
            match agent.make_session(root.clone(), &mcp, None) {
                Ok((_, _, new)) => {
                    let saved = session
                        .state
                        .lock()
                        .unwrap()
                        .messages
                        .iter()
                        .any(|m| m["role"] == "user")
                        .then(|| session.id.clone());
                    {
                        let old = session.state.lock().unwrap();
                        let mut state = new.state.lock().unwrap();
                        state.mode = old.mode;
                        state.model = old.model.clone();
                    }
                    session = new;
                    *front.session.lock().unwrap() = Some(session.clone());
                    front.cleared(saved.as_deref());
                }
                Err(err) => front.print(&format!("{}\n", style.red(&format!("✗ {}", err.1)))),
            }
            continue;
        }
        if line.starts_with('/') {
            if front.command(line, &session) {
                break;
            }
            continue;
        }
        front.begin_turn();
        let prompt = vec![json!({ "type": "text", "text": line })];
        let stop = agent.turn(&session, &prompt);
        let carry_on = matches!(stop, Ok(stop) if stop != "cancelled");
        front.end_turn(stop.map_err(|err| format!("{err:#}")));
        next = front.take_queued(carry_on);
    }
    front.quit.store(true, Ordering::Relaxed);
    front.print(&format!("{}\n", style.dim("Bye.")));
    Ok(())
}

/// Raw mode and bracketed paste for as long as it lives.
struct RawMode;

impl RawMode {
    fn enter() -> Result<Self> {
        crossterm::terminal::enable_raw_mode()?;
        _ = crossterm::execute!(std::io::stdout(), crossterm::event::EnableBracketedPaste);
        Ok(Self)
    }
}

impl Drop for RawMode {
    fn drop(&mut self) {
        _ = crossterm::execute!(
            std::io::stdout(),
            crossterm::event::DisableBracketedPaste,
            crossterm::cursor::Show
        );
        _ = crossterm::terminal::disable_raw_mode();
    }
}

// ------------------------------------------------------------- styles

/// Terminal colors, or none.
#[derive(Clone, Copy)]
struct Style {
    color: bool,
    truecolor: bool,
}

impl Style {
    fn new(color: bool) -> Self {
        let truecolor = std::env::var("COLORTERM")
            .map(|v| v == "truecolor" || v == "24bit")
            .unwrap_or(false);
        Self { color, truecolor }
    }

    fn paint(&self, code: &str, text: &str) -> String {
        if self.color && !text.is_empty() {
            format!("\x1b[{code}m{text}\x1b[0m")
        } else {
            text.to_string()
        }
    }

    fn dim(&self, text: &str) -> String {
        self.paint("2", text)
    }
    fn bold(&self, text: &str) -> String {
        self.paint("1", text)
    }
    fn red(&self, text: &str) -> String {
        self.paint("31", text)
    }
    fn green(&self, text: &str) -> String {
        self.paint("32", text)
    }
    fn yellow(&self, text: &str) -> String {
        self.paint("33", text)
    }
    fn code(&self, text: &str) -> String {
        self.paint("36", text)
    }
    /// Devixar's indigo.
    fn accent(&self, text: &str) -> String {
        self.paint(self.accent_code(), text)
    }
    fn accent_code(&self) -> &'static str {
        if self.truecolor {
            "38;2;99;102;241"
        } else {
            "38;5;63"
        }
    }
}

/// The terminal's width, 80 when it is not one.
fn width() -> usize {
    crossterm::terminal::size()
        .map(|(w, _)| w as usize)
        .unwrap_or(80)
        .max(24)
}

/// The terminal's height, 24 when it is not one.
fn height() -> usize {
    crossterm::terminal::size()
        .map(|(_, h)| h as usize)
        .unwrap_or(24)
        .max(10)
}

/// `items` joined with commas in `max` columns: as many as fit, then
/// `+N more`.
fn fit_list(items: &[String], max: usize) -> String {
    let all = items.join(", ");
    if all.width() <= max {
        return all;
    }
    let mut shown = String::new();
    for (n, item) in items.iter().enumerate() {
        let more = format!(" +{} more", items.len() - n);
        let next = if shown.is_empty() {
            item.clone()
        } else {
            format!("{shown}, {item}")
        };
        if next.width() + more.width() > max {
            return if shown.is_empty() {
                fit(&format!("{item}{more}"), max)
            } else {
                format!("{shown},{more}")
            };
        }
        shown = next;
    }
    shown
}

/// `text` cut to `max` columns, `…` marking the cut.
/// What search and list_files found: the one line it is, or how many.
/// Notes after them, such as files deny_read kept out, are not counted:
/// they are shown as they are.
fn search_lines(text: &str, noun: &str, s: &Style, max: usize) -> Vec<String> {
    let note = |l: &str| l.starts_with('(') && l.ends_with(')');
    let found: Vec<&str> = text
        .lines()
        .filter(|l| !l.trim().is_empty() && !note(l))
        .collect();
    let mut lines = vec![match found[..] {
        [] => s.dim("No matches."),
        [one] => s.dim(&fit(one, max)),
        _ => format!("{} {noun}", s.bold(&found.len().to_string())),
    }];
    lines.extend(
        text.lines()
            .filter(|l| note(l))
            .map(|l| s.dim(&fit(l, max))),
    );
    lines
}

fn fit(text: &str, max: usize) -> String {
    if text.width() <= max {
        return text.to_string();
    }
    let mut out = String::new();
    let mut used = 0;
    for ch in text.chars() {
        let w = ch.width().unwrap_or(0);
        if used + w + 1 > max {
            break;
        }
        out.push(ch);
        used += w;
    }
    out.push('…');
    out
}

/// `path` with the home folder as `~`.
/// The end of `text` in `max` columns, `…` before it when cut.
fn fit_end(text: &str, max: usize) -> String {
    if text.width() <= max {
        return text.to_string();
    }
    let mut kept: Vec<char> = Vec::new();
    let mut used = 1;
    for ch in text.chars().rev() {
        let w = ch.width().unwrap_or(0);
        if used + w > max {
            break;
        }
        used += w;
        kept.push(ch);
    }
    kept.reverse();
    format!("…{}", kept.into_iter().collect::<String>())
}

fn tilde(path: &Path) -> String {
    if let Some(home) = dirs::home_dir()
        && let Ok(rest) = path.strip_prefix(&home)
    {
        return format!("~/{}", rest.display());
    }
    path.display().to_string()
}

// ------------------------------------------------------------- screen

/// The output, and the spinner line under it.
struct Screen {
    out: Box<dyn Write + Send>,
    /// Raw mode: line ends are `\r\n`, and the spinner is drawn.
    raw: bool,
    spin: Option<Spin>,
    /// The spinner's line is on the screen, the cursor on it.
    drawn: bool,
    /// The last thing written ended its line.
    line_start: bool,
    /// While a turn runs: how many messages wait for it to end, and what
    /// is being typed; shown on the spinner's line.
    waiting: (usize, String),
}

struct Spin {
    since: Instant,
    label: String,
    frame: usize,
}

impl Screen {
    fn put(&mut self, text: &str) {
        if self.raw {
            _ = self.out.write_all(text.replace('\n', "\r\n").as_bytes());
        } else {
            _ = self.out.write_all(text.as_bytes());
        }
    }

    fn erase_spin(&mut self) {
        if self.drawn {
            self.put("\r\x1b[2K");
            self.drawn = false;
        }
    }

    fn draw_spin(&mut self, style: &Style) {
        if !self.raw || !self.line_start {
            return;
        }
        let Some(spin) = &self.spin else { return };
        let frame = FRAMES[spin.frame % FRAMES.len()];
        let secs = spin.since.elapsed().as_secs();
        let (queued, typed) = &self.waiting;
        let tail = if *queued > 0 {
            format!(" ({secs}s · esc to interrupt · {queued} queued)")
        } else {
            format!(" ({secs}s · esc to interrupt)")
        };
        // What is typed meanwhile: its end, the latest keys.
        let (typed_w, typed) = match typed.rsplit('\n').next().filter(|_| !typed.is_empty()) {
            Some(line) => {
                let hint = " (enter to queue)";
                let line = fit_end(line, (width() / 3).max(8));
                (
                    3 + line.width() + hint.width(),
                    format!("  {} {line}{}", style.accent("›"), style.dim(hint)),
                )
            }
            None => (0, String::new()),
        };
        let room = width().saturating_sub(tail.width() + typed_w + 4);
        let label = fit(&format!("{}…", spin.label), room);
        let text = format!(
            "\r\x1b[2K{} {}{}{typed}",
            style.accent(frame),
            style.accent(&label),
            style.dim(&tail)
        );
        self.put(&text);
        self.drawn = true;
    }

    fn write(&mut self, text: &str, style: &Style) {
        if text.is_empty() {
            return;
        }
        self.erase_spin();
        self.put(text);
        if let Some(last) = text.chars().last() {
            self.line_start = last == '\n';
        }
        self.draw_spin(style);
        _ = self.out.flush();
    }
}

// ------------------------------------------------------------- the front

/// What the transcript is in the middle of.
#[derive(Default)]
struct View {
    /// The answer being streamed.
    md: Markdown,
    /// The tool call running: its header is on the screen.
    tool: Option<ToolView>,
    /// When the model started thinking, and its thought so far.
    thinking: Option<(Instant, String)>,
    /// Thoughts printed (dimmed) rather than only in the spinner.
    show_thoughts: bool,
}

/// A tool call as the transcript shows it.
struct ToolView {
    kind: String,
    name: String,
    input: Value,
    content: Value,
    ok: Option<bool>,
    /// Its diff was shown in a question.
    asked: bool,
}

/// The terminal side of [`Agent`]: where the chat writes and reads.
pub(super) struct ChatFront {
    screen: Mutex<Screen>,
    style: Style,
    /// Key presses, read raw (in a terminal).
    keys: Option<Mutex<Receiver<Event>>>,
    /// Lines of input (a pipe, a test).
    lines: Option<Mutex<Box<dyn BufRead + Send>>>,
    /// `--yes`: questions are not asked, everything is allowed.
    auto: bool,
    view: Mutex<View>,
    session: Mutex<Option<Arc<Session>>>,
    context_window: u64,
    /// A turn runs: Esc stops it, keys typed go to the next prompt.
    busy: AtomicBool,
    quit: AtomicBool,
    /// What was typed while a turn ran.
    typeahead: Mutex<String>,
    /// Messages sent (Enter) while a turn ran: the next prompt once it
    /// ends, back in the prompt box when it is stopped.
    queued: Mutex<Vec<String>>,
}

impl ChatFront {
    fn print(&self, text: &str) {
        self.screen.lock().unwrap().write(text, &self.style);
    }

    fn interactive(&self) -> bool {
        self.keys.is_some()
    }

    fn spin_start(&self, label: &str) {
        let mut screen = self.screen.lock().unwrap();
        screen.spin = Some(Spin {
            since: Instant::now(),
            label: label.to_string(),
            frame: 0,
        });
        screen.draw_spin(&self.style);
        _ = screen.out.flush();
    }

    fn spin_label(&self, label: &str) {
        let mut screen = self.screen.lock().unwrap();
        if let Some(spin) = &mut screen.spin {
            spin.label = label.to_string();
        }
    }

    fn spin_stop(&self) -> Option<Instant> {
        let mut screen = self.screen.lock().unwrap();
        screen.erase_spin();
        _ = screen.out.flush();
        screen.spin.take().map(|s| s.since)
    }

    /// The spinner thread's beat: the next frame, and keys pressed while a
    /// turn runs (Esc and Ctrl+C stop it, Shift+Tab changes the mode,
    /// anything typed waits for the next prompt).
    fn tick(&self) {
        {
            let mut screen = self.screen.lock().unwrap();
            if let Some(spin) = &mut screen.spin {
                spin.frame += 1;
                if screen.drawn || screen.line_start {
                    screen.draw_spin(&self.style);
                    _ = screen.out.flush();
                }
            }
        }
        if !self.busy.load(Ordering::SeqCst) {
            return;
        }
        let Some(keys) = &self.keys else { return };
        let mut typed = false;
        loop {
            let event = match keys.lock().unwrap().try_recv() {
                Ok(event) => event,
                Err(TryRecvError::Empty | TryRecvError::Disconnected) => break,
            };
            typed = true;
            match event {
                Event::Key(key) if key.kind != KeyEventKind::Release => match key.code {
                    KeyCode::Esc => self.interrupt(),
                    KeyCode::Char('c') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                        self.interrupt()
                    }
                    KeyCode::BackTab => self.cycle_mode(),
                    KeyCode::Enter
                        if key
                            .modifiers
                            .intersects(KeyModifiers::SHIFT | KeyModifiers::ALT) =>
                    {
                        self.typeahead.lock().unwrap().push('\n')
                    }
                    // Sent while it works: the next prompt.
                    KeyCode::Enter => {
                        let text = std::mem::take(&mut *self.typeahead.lock().unwrap());
                        if !text.trim().is_empty() {
                            self.queued.lock().unwrap().push(text);
                        }
                    }
                    KeyCode::Backspace => {
                        self.typeahead.lock().unwrap().pop();
                    }
                    KeyCode::Char(c) if !key.modifiers.contains(KeyModifiers::CONTROL) => {
                        self.typeahead.lock().unwrap().push(c)
                    }
                    _ => {}
                },
                Event::Paste(text) => self.typeahead.lock().unwrap().push_str(&text),
                _ => {}
            }
        }
        if typed {
            let waiting = (
                self.queued.lock().unwrap().len(),
                self.typeahead.lock().unwrap().clone(),
            );
            let mut screen = self.screen.lock().unwrap();
            screen.waiting = waiting;
            if screen.drawn || screen.line_start {
                screen.draw_spin(&self.style);
                _ = screen.out.flush();
            }
        }
    }

    /// After a turn: the messages queued meanwhile, to send next when it
    /// ended well; when it was stopped or failed, they go back to the
    /// prompt box, before what was typed after them.
    fn take_queued(&self, carry_on: bool) -> Option<String> {
        self.screen.lock().unwrap().waiting = (0, String::new());
        let queued = std::mem::take(&mut *self.queued.lock().unwrap());
        if queued.is_empty() {
            return None;
        }
        let text = queued.join("\n\n");
        if carry_on {
            return Some(text);
        }
        let mut typed = self.typeahead.lock().unwrap();
        let rest = std::mem::take(&mut *typed);
        *typed = if rest.is_empty() {
            text
        } else {
            format!("{text}\n\n{rest}")
        };
        None
    }

    /// The session the chat is in.
    fn current(&self) -> Option<Arc<Session>> {
        self.session.lock().unwrap().clone()
    }

    fn interrupt(&self) {
        if let Some(session) = self.current() {
            session.cancelled.store(true, Ordering::SeqCst);
            self.spin_label("Interrupting");
        }
    }

    fn next_event(&self) -> Option<Event> {
        self.keys.as_ref()?.lock().unwrap().recv().ok()
    }

    fn mode(&self) -> Mode {
        self.current()
            .map_or(Mode::Ask, |s| s.state.lock().unwrap().mode)
    }

    fn set_mode(&self, mode: Mode) {
        if let Some(session) = self.current() {
            session.state.lock().unwrap().mode = mode;
        }
    }

    fn cycle_mode(&self) {
        self.set_mode(self.mode().next());
    }

    // --------------------------------------------------------- welcome

    fn welcome(&self, provider: &str, root: &Path, notes: &[String]) {
        let s = &self.style;
        let model = self
            .current()
            .map(|s| s.state.lock().unwrap().model.clone())
            .unwrap_or_default();
        let mut servers: Vec<(String, usize)> = Vec::new();
        if let Some(session) = self.current() {
            for tool in session.mcp.tools() {
                let server = tool.call.split("__").next().unwrap_or_default().to_string();
                match servers.iter_mut().find(|(name, _)| *name == server) {
                    Some(entry) => entry.1 += 1,
                    None => servers.push((server, 1)),
                }
            }
        }
        let box_w = (width() - 1).min(76);
        let inner = box_w - 4;
        // (plain, painted) pairs: the plain one measures.
        let mut rows: Vec<(String, String)> = Vec::new();
        let title = format!("◆ {}", agent_name(provider));
        let version = format!("  v{}", crate::VERSION);
        rows.push((
            format!("{title}{version}"),
            format!(
                "{}{}",
                s.paint(&format!("1;{}", s.accent_code()), &title),
                s.dim(&version)
            ),
        ));
        rows.push((String::new(), String::new()));
        let hint = if self.interactive() {
            "/help for help · shift+tab for the mode · esc to interrupt"
        } else {
            "/help for help · /exit ends, Ctrl-D too"
        };
        rows.push((hint.to_string(), s.dim(hint)));
        rows.push((String::new(), String::new()));
        let mut field = |name: &str, value: String| {
            let value = fit(&value, inner.saturating_sub(10));
            rows.push((
                format!("{name:<9} {value}"),
                format!("{} {value}", s.dim(&format!("{name:<9}"))),
            ));
        };
        field("model", model);
        field("folder", tilde(root));
        let current = self.current();
        let sandbox = current
            .as_ref()
            .and_then(|s| s.sandbox.lock().unwrap().clone());
        if let Some(sandbox) = sandbox.as_ref() {
            match sandbox.missing() {
                Some(why) => field("sandbox", format!("off: {why}")),
                None => {
                    field(
                        "sandbox",
                        format!(
                            "on · writes the project, /tmp{}{}",
                            if sandbox.settings.allow_write.is_empty() {
                                ""
                            } else {
                                ", caches"
                            },
                            if sandbox.settings.auto_allow {
                                " · runs without asking"
                            } else {
                                ""
                            },
                        ),
                    );
                    let network = if !sandbox.settings.network {
                        "off".to_string()
                    } else if sandbox.settings.allowed_domains.is_empty() {
                        "any host".to_string()
                    } else {
                        format!(
                            "only {}",
                            fit_list(&sandbox.settings.allowed_domains, inner.saturating_sub(15))
                        )
                    };
                    field("network", network);
                }
            }
        } else if current
            .as_ref()
            .is_some_and(|s| s.sandbox_settings.lock().unwrap().is_some())
        {
            field("sandbox", "off".to_string());
        }
        if !servers.is_empty() {
            let list = servers
                .iter()
                .map(|(name, n)| format!("{name} ({n} tool{})", if *n == 1 { "" } else { "s" }))
                .collect::<Vec<_>>()
                .join(", ");
            field("mcp", list);
        }
        for note in notes {
            let note = fit(&format!("⚠ MCP {note}"), inner);
            rows.push((note.clone(), s.yellow(&note)));
        }
        let border = |t: &str| s.accent(t);
        let mut text = format!("{}\n", border(&format!("╭{}╮", "─".repeat(box_w - 2))));
        for (plain, painted) in rows {
            let pad = inner.saturating_sub(plain.width());
            text.push_str(&format!(
                "{} {painted}{} {}\n",
                border("│"),
                " ".repeat(pad),
                border("│")
            ));
        }
        text.push_str(&format!(
            "{}\n",
            border(&format!("╰{}╯", "─".repeat(box_w - 2)))
        ));
        self.print(&text);
    }

    /// The line under the prompt: the mode on the left, the model and the
    /// context in use on the right.
    fn status(&self, hint: Option<&str>) -> String {
        let s = &self.style;
        let (left_plain, left) = match hint {
            Some(hint) => (hint.to_string(), s.dim(hint)),
            None => {
                let (plain, painted) = match self.mode() {
                    Mode::Ask => {
                        let t = "? ask before edits and commands";
                        (t.to_string(), s.dim(t))
                    }
                    Mode::AutoEdit => {
                        let t = "⏵⏵ accept edits on";
                        (t.to_string(), s.accent(t))
                    }
                    Mode::Plan => {
                        // Not ⏸: fonts that lack it borrow a blank one.
                        let t = "‖ plan mode on (read-only)";
                        (t.to_string(), s.paint("36", t))
                    }
                };
                let tail = " · shift+tab to cycle";
                (
                    format!("{plain}{tail}"),
                    format!("{painted}{}", s.dim(tail)),
                )
            }
        };
        let (model, used) = self
            .current()
            .map(|s| {
                let state = s.state.lock().unwrap();
                (state.model.clone(), state.last_prompt_tokens)
            })
            .unwrap_or_default();
        let context = match (used, self.context_window) {
            (0, _) => String::new(),
            (used, 0) => format!(" · {}k tokens", used.div_ceil(1000)),
            (used, size) => format!(" · {}% context", (used * 100 / size).min(100)),
        };
        let right = format!("{model}{context}");
        let w = width() - 1;
        let gap = w.saturating_sub(2 + left_plain.width() + right.width() + 1);
        if gap == 0 {
            return format!("  {left}");
        }
        format!("  {left}{}{}", " ".repeat(gap), s.dim(&right))
    }

    // --------------------------------------------------------- prompts

    /// The next prompt, or None when the user leaves.
    fn read_prompt(&self, editor: &mut Editor) -> Option<String> {
        if let Some(lines) = &self.lines {
            self.print("\n> ");
            let mut line = String::new();
            let read = lines.lock().unwrap().read_line(&mut line);
            self.screen.lock().unwrap().line_start = true;
            return match read {
                Ok(n) if n > 0 => Some(line),
                _ => None,
            };
        }
        self.print("\n");
        let typed = std::mem::take(&mut *self.typeahead.lock().unwrap());
        let line = editor.read(self, typed)?;
        self.echo(&line);
        Some(line)
    }

    /// After `/clear`: the screen too, in a terminal.
    /// `saved`: the id of the conversation left, when it had a prompt.
    fn cleared(&self, saved: Option<&str>) {
        if self.interactive() {
            self.print("\x1b[2J\x1b[3J\x1b[H");
        }
        let s = &self.style;
        let text = match saved {
            Some(id) => format!("New conversation. The last one is saved: --resume {id}"),
            None => "New conversation.".to_string(),
        };
        self.print(&format!("  {} {}\n", s.dim("└"), s.dim(&text)));
    }

    /// After a resumed conversation was drawn: the last answer's end.
    fn end_replay(&self) {
        let mut view = self.view.lock().unwrap();
        self.end_thinking(&mut view);
        let rest = view.md.finish(&self.style, width());
        drop(view);
        self.print(&rest);
        self.print(&format!("{}\n", self.style.dim("  ─── resumed ───")));
    }

    /// The prompt sent, in the transcript.
    fn echo(&self, line: &str) {
        let s = &self.style;
        let mut text = String::new();
        for (n, part) in line.trim_end().lines().enumerate() {
            let mark = if n == 0 {
                s.accent("› ")
            } else {
                "  ".into()
            };
            text.push_str(&format!("{mark}{}\n", s.bold(part)));
        }
        self.print(&text);
    }

    /// A `/command`; true when it ends the chat.
    fn command(&self, line: &str, session: &Session) -> bool {
        let s = &self.style;
        let (name, rest) = line.split_once(' ').unwrap_or((line, ""));
        let rest = rest.trim();
        let say = |text: String| self.print(&format!("  {} {text}\n", s.dim("└")));
        match name {
            "/exit" | "/quit" => return true,
            "/help" => {
                let mut text = String::new();
                for (cmd, what) in COMMANDS.iter().take(6) {
                    text.push_str(&format!(
                        "  {} {}\n",
                        s.accent(&format!("{cmd:<10}")),
                        s.dim(what)
                    ));
                }
                if self.interactive() {
                    for (key, what) in [
                        ("enter", "send"),
                        ("\\ enter", "new line (alt+enter too)"),
                        ("shift+tab", "change the mode"),
                        ("esc", "interrupt the turn, clear the prompt"),
                        ("enter", "while it works: queue a message for after"),
                        ("↑ ↓", "earlier prompts; in the / list, move"),
                        ("tab", "complete the / command"),
                        ("ctrl+c", "clear, twice to quit"),
                        ("ctrl+l", "clear the screen"),
                    ] {
                        text.push_str(&format!(
                            "  {} {}\n",
                            s.bold(&format!("{key:<10}")),
                            s.dim(what)
                        ));
                    }
                }
                self.print(&text);
            }
            "/mode" => {
                let current = self.mode();
                match Mode::from_id(rest) {
                    Some(mode) => {
                        self.set_mode(mode);
                        say(format!("Mode: {}.", mode.name()));
                    }
                    None if self.interactive() => {
                        let items: Vec<Choice> = Mode::ALL
                            .iter()
                            .map(|m| Choice {
                                label: m.2.to_string(),
                                note: m.3.to_string(),
                                current: m.0 == current,
                            })
                            .collect();
                        match self.choose("Mode", &items, None) {
                            Some(at) => {
                                let mode = Mode::ALL[at].0;
                                self.set_mode(mode);
                                say(format!("Mode: {}.", mode.name()));
                            }
                            None => say(format!("Mode: {}, unchanged.", current.name())),
                        }
                    }
                    None if rest.is_empty() => say(format!(
                        "Mode: {}. /mode ask, auto-edit or plan changes it.",
                        current.name()
                    )),
                    None => say("Modes: ask, auto-edit, plan.".into()),
                }
            }
            "/model" => {
                let mut state = session.state.lock().unwrap();
                if !rest.is_empty() && state.models.iter().any(|m| m == rest) {
                    state.model = rest.to_string();
                    drop(state);
                    say(format!("Model: {rest}."));
                } else if self.interactive() && !state.models.is_empty() {
                    let models = state.models.clone();
                    let current = state.model.clone();
                    drop(state);
                    let items: Vec<Choice> = models
                        .iter()
                        .map(|m| Choice {
                            label: m.clone(),
                            note: String::new(),
                            current: *m == current,
                        })
                        .collect();
                    // `/model glm`: the list narrowed to them.
                    match self.choose("Model", &items, Some(rest.to_string())) {
                        Some(at) => {
                            session.state.lock().unwrap().model = models[at].clone();
                            say(format!("Model: {}.", models[at]));
                        }
                        None => say(format!("Model: {current}, unchanged.")),
                    }
                } else {
                    let list = state
                        .models
                        .iter()
                        .map(|m| {
                            if *m == state.model {
                                format!("{} {}", s.accent("●"), s.bold(m))
                            } else {
                                format!("{} {m}", s.dim("○"))
                            }
                        })
                        .collect::<Vec<_>>();
                    drop(state);
                    let mut text = format!("  {}\n", s.dim("/model NAME, of:"));
                    for line in list {
                        text.push_str(&format!("    {line}\n"));
                    }
                    self.print(&text);
                }
            }
            "/thinking" => {
                let mut view = self.view.lock().unwrap();
                view.show_thoughts = !view.show_thoughts;
                let on = view.show_thoughts;
                drop(view);
                say(format!("Thinking {}.", if on { "shown" } else { "hidden" }));
            }
            _ => say(format!("No command {name}: /help lists them.")),
        }
        false
    }

    // --------------------------------------------------------- turns

    fn begin_turn(&self) {
        {
            let mut view = self.view.lock().unwrap();
            view.md = Markdown::default();
            view.tool = None;
            view.thinking = None;
        }
        self.busy.store(true, Ordering::SeqCst);
        self.spin_start("Thinking");
    }

    fn end_turn(&self, stop: Result<&str, String>) {
        let s = &self.style;
        {
            let mut view = self.view.lock().unwrap();
            self.end_thinking(&mut view);
            let rest = view.md.finish(s, width());
            self.print(&rest);
        }
        self.busy.store(false, Ordering::SeqCst);
        let since = self.spin_stop();
        let note = match stop {
            Ok("cancelled") => Some(s.red("Interrupted · what should Devixar do instead?")),
            Ok("max_tokens") => {
                Some(s.yellow("The answer was cut off (the model's output limit)."))
            }
            Ok("repeated") => Some(s.yellow(super::REPEATED)),
            Ok("max_turn_requests") => Some(s.yellow(
                "Stopped at the limit of model calls for one prompt (Settings → Coding Agents \
                     → Devixar Agent): say \"go on\" to carry on.",
            )),
            Ok(_) => None,
            Err(err) => Some(s.red(&format!("Error: {err}"))),
        };
        if let Some(note) = note {
            self.print(&format!("  {} {note}\n", s.dim("└")));
        } else if let Some(since) = since
            && self.interactive()
            && since.elapsed() >= Duration::from_secs(5)
        {
            self.print(&format!(
                "{}\n",
                s.dim(&format!("✻ Worked for {}", duration(since.elapsed())))
            ));
        }
    }

    /// Ends the model's thinking, if it was: a line that says for how long.
    fn end_thinking(&self, view: &mut View) {
        let Some((since, thought)) = view.thinking.take() else {
            return;
        };
        let s = &self.style;
        if view.show_thoughts {
            let mut text = String::new();
            for (n, line) in thought.trim().lines().enumerate() {
                let mark = if n == 0 { "✻ " } else { "  " };
                text.push_str(&format!("{}\n", s.paint("2;3", &format!("{mark}{line}"))));
            }
            self.print(&text);
        } else if !thought.trim().is_empty() && since.elapsed() >= Duration::from_secs(1) {
            self.print(&format!(
                "{}\n",
                s.dim(&format!("✻ Thought for {}", duration(since.elapsed())))
            ));
        }
        self.spin_label("Thinking");
    }

    /// One `session/update` of the agent, into the transcript.
    pub(super) fn update(&self, update: &Value) {
        let s = &self.style;
        let text = || update["content"]["text"].as_str().unwrap_or("").to_string();
        let mut view = self.view.lock().unwrap();
        match update.get("sessionUpdate").and_then(Value::as_str) {
            // A prompt of a resumed conversation.
            Some("user_message_chunk") => {
                self.end_thinking(&mut view);
                let rest = view.md.finish(s, width());
                drop(view);
                self.print(&rest);
                let text = text();
                self.print("\n");
                self.echo(text.split("\n\n<file uri=").next().unwrap_or(&text));
            }
            Some("agent_message_chunk") => {
                self.end_thinking(&mut view);
                self.spin_label("Writing");
                let lines = view.md.push(&text(), s, width());
                self.print(&lines);
            }
            Some("agent_thought_chunk") => {
                let chunk = text();
                let thought = &mut view
                    .thinking
                    .get_or_insert_with(|| (Instant::now(), String::new()))
                    .1;
                thought.push_str(&chunk);
                // The spinner shows the thought's last line.
                let last = thought
                    .trim_end()
                    .rsplit('\n')
                    .next()
                    .unwrap_or("")
                    .trim()
                    .to_string();
                if !last.is_empty() {
                    self.spin_label(&last);
                }
            }
            Some("tool_call") => {
                self.end_thinking(&mut view);
                let rest = view.md.finish(s, width());
                self.print(&rest);
                let tool = ToolView {
                    kind: update["kind"].as_str().unwrap_or("other").to_string(),
                    name: update["title"].as_str().unwrap_or("").to_string(),
                    input: update["rawInput"].clone(),
                    content: update["content"].clone(),
                    ok: None,
                    asked: false,
                };
                let (name, what) = tool.header();
                self.print(&format!(
                    "{} {}{}\n",
                    s.accent("●"),
                    s.bold(&name),
                    if what.is_empty() {
                        String::new()
                    } else {
                        s.dim(&format!(
                            "({})",
                            fit(&what, width().saturating_sub(name.width() + 6))
                        ))
                    }
                ));
                self.spin_label(&format!("Running {name}"));
                view.tool = Some(tool);
            }
            Some("tool_call_update") => {
                if let Some(tool) = &mut view.tool {
                    match update["status"].as_str() {
                        Some("completed") => tool.ok = Some(true),
                        Some("failed") => tool.ok = Some(false),
                        _ => {}
                    }
                }
            }
            _ => {}
        }
    }

    /// A tool is about to run.
    pub(super) fn tool_begin(&self) {
        self.view.lock().unwrap().tool = None;
    }

    /// What the tool gave the model, summed up under its header.
    pub(super) fn tool_done(&self, request: &str, text: &str) {
        let s = &self.style;
        let tool = self.view.lock().unwrap().tool.take();
        let w = width();
        let Some(tool) = tool else {
            // It ended before it started: bad arguments, an unknown tool.
            self.print(&format!(
                "{} {}\n  {} {}\n",
                s.red("●"),
                s.bold(request),
                s.dim("└"),
                s.red(&fit(first_line(text), w.saturating_sub(6)))
            ));
            self.spin_label("Thinking");
            return;
        };
        let mut lines: Vec<String> = Vec::new();
        let first = first_line(text);
        if text.starts_with("Error") {
            lines.push(s.red(&fit(first, w - 6)));
        } else if text.starts_with("The user rejected") {
            lines.push(format!(
                "{} {}",
                s.red("Rejected"),
                s.dim("· tell Devixar what to do instead")
            ));
        } else if tool.kind == "execute"
            && let Some(entry) = super::denied_entry(text)
        {
            lines.push(format!(
                "{} {}",
                s.red("Denied"),
                s.dim(&format!("· {entry} is in denied_commands"))
            ));
        } else if text.starts_with("Refused") {
            lines.push(s.yellow(&fit(first, w - 6)));
        } else if text.starts_with("Not run") || text.starts_with("Cancelled") {
            lines.push(s.dim(first));
        } else {
            match tool.kind.as_str() {
                "read" => {
                    let n = text.lines().count();
                    lines.push(format!("Read {} line{}", s.bold(&n.to_string()), plural(n)));
                }
                "search" => {
                    let noun = if tool.name.starts_with("List") {
                        "entries"
                    } else {
                        "results"
                    };
                    lines.extend(search_lines(text, noun, s, w - 6));
                }
                "edit" => {
                    let (old, new) = tool.texts();
                    let path = tool.input["path"].as_str().unwrap_or("");
                    match old {
                        None => {
                            let n = new.lines().count();
                            lines.push(format!(
                                "Wrote {} line{} to {}",
                                s.bold(&n.to_string()),
                                plural(n),
                                s.bold(path)
                            ));
                        }
                        Some(old) => {
                            let (added, removed) = counts(old, new);
                            lines.push(format!(
                                "Updated {} with {} addition{} and {} removal{}",
                                s.bold(path),
                                s.bold(&added.to_string()),
                                plural(added),
                                s.bold(&removed.to_string()),
                                plural(removed)
                            ));
                        }
                    }
                    if !tool.asked {
                        for line in diff_lines(s, old.unwrap_or(""), new, w - 8, DIFF_LINES_DONE) {
                            lines.push(line);
                        }
                    }
                }
                "execute" => {
                    let (text, note) = match text.split_once(super::SANDBOX_NOTE) {
                        Some((output, note)) => (output, Some(note)),
                        None => (text, None),
                    };
                    let (code, output) = match text.split_once('\n') {
                        Some((head, rest)) => (head, rest),
                        None => (text, ""),
                    };
                    let shown: Vec<&str> =
                        output.lines().filter(|l| !l.trim().is_empty()).collect();
                    for line in shown.iter().take(OUTPUT_LINES) {
                        lines.push(s.dim(&fit(line, w - 6)));
                    }
                    if shown.len() > OUTPUT_LINES {
                        lines.push(s.dim(&format!("… +{} lines", shown.len() - OUTPUT_LINES)));
                    }
                    if code != "Exit code 0" {
                        lines.push(s.red(code));
                    } else if shown.is_empty() {
                        lines.push(s.dim("(no output)"));
                    }
                    if let Some(note) = note {
                        lines.push(s.yellow(&fit(&super::sandbox_summary(note), w - 6)));
                    }
                }
                _ => {
                    let shown: Vec<&str> = text.lines().filter(|l| !l.trim().is_empty()).collect();
                    for line in shown.iter().take(2) {
                        lines.push(s.dim(&fit(line, w - 6)));
                    }
                    if shown.len() > 2 {
                        lines.push(s.dim(&format!("… +{} lines", shown.len() - 2)));
                    } else if shown.is_empty() {
                        lines.push(s.dim("(nothing)"));
                    }
                }
            }
        }
        let mut out = String::new();
        for (n, line) in lines.iter().enumerate() {
            let mark = if n == 0 {
                s.dim("  └  ")
            } else {
                "     ".to_string()
            };
            out.push_str(&format!("{mark}{line}\n"));
        }
        self.print(&out);
        self.spin_label("Thinking");
    }

    // --------------------------------------------------------- questions

    /// A permission question: a menu in a terminal (↑↓ and Enter, or 1 2 3,
    /// y a n; Esc says no, Ctrl+C stops the turn), a line read otherwise.
    /// An edit shows its diff first, a command itself. With `--yes`
    /// nothing is asked.
    pub(super) fn ask(&self, title: &str, kind: &str, content: &Value) -> Answer {
        if self.auto {
            return Answer::Allow;
        }
        let s = &self.style;
        let edit_texts = {
            let mut view = self.view.lock().unwrap();
            if let Some(tool) = &mut view.tool {
                tool.asked = true;
            }
            content.as_array().and_then(|b| b.first()).map(|block| {
                (
                    block["oldText"].as_str().map(str::to_string),
                    block["newText"].as_str().unwrap_or("").to_string(),
                )
            })
        };
        let box_w = width() - 1;
        let inner = box_w - 4;
        let mut body: Vec<(usize, String)> = Vec::new();
        let excluded = title.strip_prefix(super::OUTSIDE_EXCLUDED);
        let outside = excluded.or_else(|| title.strip_prefix(super::OUTSIDE_SANDBOX));
        let title = outside.unwrap_or(title);
        let (heading, question, always) = match kind {
            "execute" => {
                if outside.is_some() {
                    let note = if excluded.is_some() {
                        "Its program is in excluded_commands: it runs outside the sandbox, \
                         with your full access."
                    } else {
                        "It runs outside the sandbox, with your full access."
                    };
                    for line in wrap(note, inner) {
                        body.push((line.width(), s.yellow(&line)));
                    }
                }
                for line in wrap(title, inner) {
                    body.push((line.width(), s.code(&line)));
                }
                (
                    if outside.is_some() {
                        "Run a command outside the sandbox".to_string()
                    } else {
                        "Run a command".to_string()
                    },
                    "Run this command?".to_string(),
                    "Yes, and don't ask again for this command".to_string(),
                )
            }
            "edit" => {
                let path = title.strip_prefix("Edit ").unwrap_or(title);
                if let Some((old, new)) = &edit_texts {
                    for line in diff_lines(s, old.as_deref().unwrap_or(""), new, inner, DIFF_LINES)
                    {
                        body.push((strip_width(&line), line));
                    }
                }
                let creating = matches!(&edit_texts, Some((None, _)));
                (
                    if creating {
                        "Create file".to_string()
                    } else {
                        "Edit file".to_string()
                    },
                    format!(
                        "{} {}?",
                        if creating {
                            "Create"
                        } else {
                            "Make this edit to"
                        },
                        path
                    ),
                    "Yes, and allow edits for the rest of this session".to_string(),
                )
            }
            _ => (
                title.to_string(),
                "Allow it?".to_string(),
                "Yes, and don't ask again".to_string(),
            ),
        };
        let options = [
            "Yes".to_string(),
            always,
            "No, and tell Devixar what to do differently (esc)".to_string(),
        ];
        let border = |t: &str| s.accent(t);
        let row = |width: usize, painted: &str| {
            format!(
                "{} {painted}{} {}\n",
                border("│"),
                " ".repeat(inner.saturating_sub(width)),
                border("│")
            )
        };
        let option_rows = |selected: Option<usize>| {
            options
                .iter()
                .enumerate()
                .map(|(n, text)| {
                    let label = fit(&format!("{}. {text}", n + 1), inner - 2);
                    if Some(n) == selected {
                        row(label.width() + 2, &s.accent(&format!("❯ {label}")))
                    } else {
                        row(label.width() + 2, &format!("  {label}"))
                    }
                })
                .collect::<String>()
        };
        let head = fit(&heading, inner - 2);
        let mut text = format!(
            "{}{}{}\n",
            border("╭─ "),
            s.bold(&head),
            border(&format!(
                " {}╮",
                "─".repeat(box_w.saturating_sub(head.width() + 5))
            ))
        );
        for (w, line) in &body {
            text.push_str(&row(*w, line));
        }
        if !body.is_empty() {
            text.push_str(&row(0, ""));
        }
        let question = fit(&question, inner);
        text.push_str(&row(question.width(), &s.bold(&question)));
        let interactive = self.interactive();
        text.push_str(&option_rows(interactive.then_some(0)));
        let bottom = format!("{}\n", border(&format!("╰{}╯", "─".repeat(box_w - 2))));
        text.push_str(&bottom);

        if !interactive {
            self.print(&text);
            self.print("[Y]es, [a]lways, [n]o: ");
            let mut line = String::new();
            let read = self
                .lines
                .as_ref()
                .map(|l| l.lock().unwrap().read_line(&mut line));
            self.screen.lock().unwrap().line_start = true;
            if !matches!(read, Some(Ok(n)) if n > 0) {
                return Answer::Reject;
            }
            return match line.trim().to_lowercase().as_str() {
                "y" | "yes" | "" | "1" => Answer::Allow,
                "a" | "always" | "2" => Answer::Always,
                _ => Answer::Reject,
            };
        }

        // The spinner waits, and keys come here.
        self.busy.store(false, Ordering::SeqCst);
        let since = self.spin_stop();
        // The menu has its own mark: no cursor under it meanwhile.
        self.print(&format!("\x1b[?25l{text}"));
        let mut selected = 0usize;
        let answer = loop {
            let Some(event) = self.next_event() else {
                break Answer::Reject;
            };
            let Event::Key(key) = event else { continue };
            if key.kind == KeyEventKind::Release {
                continue;
            }
            let pick = match key.code {
                KeyCode::Up | KeyCode::Char('k') => {
                    selected = (selected + options.len() - 1) % options.len();
                    None
                }
                KeyCode::Down | KeyCode::Char('j') | KeyCode::Tab => {
                    selected = (selected + 1) % options.len();
                    None
                }
                KeyCode::Char('c') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                    break Answer::Cancelled;
                }
                KeyCode::Char('1' | 'y') => Some(0),
                KeyCode::Char('2' | 'a') => Some(1),
                KeyCode::Char('3' | 'n') | KeyCode::Esc => Some(2),
                KeyCode::Enter => Some(selected),
                _ => None,
            };
            if let Some(pick) = pick {
                selected = pick;
            }
            // Redraw the options and the bottom line, the cursor under them.
            self.print(&format!(
                "\x1b[{}A\r{}{}",
                options.len() + 1,
                option_rows(Some(selected)),
                bottom
            ));
            if let Some(pick) = pick {
                break match pick {
                    0 => Answer::Allow,
                    1 => Answer::Always,
                    _ => Answer::Reject,
                };
            }
        };
        self.print("\x1b[?25h");
        if let Some(since) = since {
            let mut screen = self.screen.lock().unwrap();
            screen.spin = Some(Spin {
                since,
                label: "Working".into(),
                frame: 0,
            });
        }
        self.busy
            .store(!matches!(answer, Answer::Cancelled), Ordering::SeqCst);
        answer
    }
}

/// One row of [`ChatFront::choose`].
struct Choice {
    label: String,
    note: String,
    /// The one in use: marked ✓, and where the list starts.
    current: bool,
}

impl ChatFront {
    /// A list to choose from, in a box like a question's: ↑ ↓ move, Enter
    /// chooses, Esc cancels. With `filter` (what to start with), typing
    /// narrows the list; without, 1–9 choose. The index chosen, in `items`.
    fn choose(&self, heading: &str, items: &[Choice], filter: Option<String>) -> Option<usize> {
        let s = &self.style;
        let filtering = filter.is_some();
        let mut filter = filter.unwrap_or_default();
        let mut selected = items.iter().position(|c| c.current).unwrap_or(0);
        let mut top = 0;
        let mut drawn = 0;
        let box_w = width() - 1;
        let inner = box_w - 4;
        let numbers = !filtering && items.len() <= 9;
        let number_w = if numbers { 3 } else { 0 };
        let label_w = items
            .iter()
            .map(|c| c.label.width())
            .max()
            .unwrap_or(0)
            .min(inner / 2);
        let border = |t: &str| s.accent(t);
        let row = |width: usize, painted: &str| {
            format!(
                "{} {painted}{} {}\n",
                border("│"),
                " ".repeat(inner.saturating_sub(width)),
                border("│")
            )
        };
        let chosen = loop {
            let wanted = filter.to_lowercase();
            let shown: Vec<usize> = (0..items.len())
                .filter(|&i| items[i].label.to_lowercase().contains(&wanted))
                .collect();
            let at = shown.iter().position(|&i| i == selected).unwrap_or(0);
            if let Some(&i) = shown.get(at) {
                selected = i;
            }
            let rows = shown.len().min(height().saturating_sub(10).clamp(3, 12));
            if at < top {
                top = at;
            } else if at >= top + rows {
                top = at + 1 - rows;
            }
            top = top.min(shown.len().saturating_sub(rows));

            let head = fit(heading, inner - 2);
            let mut text = format!(
                "{}{}{}\n",
                border("╭─ "),
                s.bold(&head),
                border(&format!(
                    " {}╮",
                    "─".repeat(box_w.saturating_sub(head.width() + 5))
                ))
            );
            if filtering {
                let line = if filter.is_empty() {
                    s.dim("Type to filter")
                } else {
                    format!("{} {}", s.dim("Filter:"), s.bold(&fit(&filter, inner - 8)))
                };
                text.push_str(&row(strip_width(&line), &line));
            }
            let more = |n: usize, arrow: &str| {
                let t = format!("  {arrow} {n} more");
                row(t.width(), &s.dim(&t))
            };
            if top > 0 {
                text.push_str(&more(top, "↑"));
            }
            for (n, &i) in shown.iter().enumerate().skip(top).take(rows) {
                let choice = &items[i];
                let number = if numbers {
                    format!("{}. ", i + 1)
                } else {
                    String::new()
                };
                let tick = if choice.current { " ✓" } else { "" };
                let label = fit(&choice.label, label_w);
                let gap = label_w - label.width();
                let room = inner.saturating_sub(2 + number_w + label_w + 2 + tick.width());
                let note = fit(&choice.note, room);
                let width = 2
                    + number_w
                    + label_w
                    + if note.is_empty() { 0 } else { 2 + note.width() }
                    + tick.width();
                let gap = " ".repeat(gap);
                let note = if note.is_empty() {
                    String::new()
                } else {
                    format!("  {}", s.dim(&note))
                };
                let tick = s.green(tick);
                text.push_str(&row(
                    width,
                    &if n == at {
                        format!(
                            "{}{gap}{note}{tick}",
                            s.accent(&format!("❯ {number}{label}"))
                        )
                    } else {
                        format!("  {number}{label}{gap}{note}{tick}")
                    },
                ));
            }
            if shown.is_empty() {
                text.push_str(&row(10, &s.dim("  No match")));
            }
            if top + rows < shown.len() {
                text.push_str(&more(shown.len() - top - rows, "↓"));
            }
            text.push_str(&format!(
                "{}\n",
                border(&format!("╰{}╯", "─".repeat(box_w - 2)))
            ));
            let keys = if numbers {
                format!("↑ ↓ or 1–{} · enter to choose · esc to cancel", items.len())
            } else {
                "↑ ↓ · enter to choose · esc to cancel".to_string()
            };
            text.push_str(&format!("  {}\n", s.dim(&fit(&keys, box_w - 2))));
            // The last one off, this one on; no cursor meanwhile.
            let up = if drawn > 0 {
                format!("\x1b[{drawn}A\r\x1b[J")
            } else {
                "\x1b[?25l".to_string()
            };
            drawn = text.lines().count();
            self.print(&format!("{up}{text}"));

            let Some(event) = self.next_event() else {
                break None;
            };
            let Event::Key(key) = event else { continue };
            if key.kind == KeyEventKind::Release {
                continue;
            }
            let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
            let step = |by: isize| {
                let n = shown.len() as isize;
                if n == 0 {
                    return selected;
                }
                shown[(at as isize + by).rem_euclid(n) as usize]
            };
            match key.code {
                KeyCode::Up => selected = step(-1),
                KeyCode::Char('p') if ctrl => selected = step(-1),
                KeyCode::Down | KeyCode::Tab => selected = step(1),
                KeyCode::Char('n') if ctrl => selected = step(1),
                KeyCode::PageUp => {
                    selected = shown
                        .get(at.saturating_sub(rows))
                        .copied()
                        .unwrap_or(selected)
                }
                KeyCode::PageDown => {
                    selected = shown
                        .get((at + rows).min(shown.len().saturating_sub(1)))
                        .copied()
                        .unwrap_or(selected)
                }
                KeyCode::Home => selected = shown.first().copied().unwrap_or(selected),
                KeyCode::End => selected = shown.last().copied().unwrap_or(selected),
                KeyCode::Enter => {
                    if !shown.is_empty() {
                        break Some(selected);
                    }
                }
                KeyCode::Char('c') if ctrl => break None,
                KeyCode::Esc if !filter.is_empty() => filter.clear(),
                KeyCode::Esc => break None,
                KeyCode::Backspace if filtering => {
                    filter.pop();
                }
                KeyCode::Char(c) if !ctrl && filtering => filter.push(c),
                KeyCode::Char(c @ '1'..='9') if !ctrl && numbers => {
                    let i = c as usize - '1' as usize;
                    if i < items.len() {
                        break Some(i);
                    }
                }
                _ => {}
            }
        };
        self.print(&format!("\x1b[{drawn}A\r\x1b[J\x1b[?25h"));
        self.screen.lock().unwrap().line_start = true;
        chosen
    }
}

impl ToolView {
    /// The header's name and what it works on: `Read` and `src/main.rs`.
    fn header(&self) -> (String, String) {
        let path = self.input["path"].as_str().unwrap_or("").to_string();
        match self.kind.as_str() {
            "execute" => ("Run".into(), first_line(&self.name).to_string()),
            "edit" => {
                let creating = self
                    .content
                    .as_array()
                    .and_then(|b| b.first())
                    .is_some_and(|b| b["oldText"].is_null());
                (if creating { "Write" } else { "Update" }.into(), path)
            }
            "read" => ("Read".into(), path),
            _ => {
                if let Some((server, tool)) = self.name.split_once("__") {
                    return (format!("{server} · {tool}"), compact_args(&self.input));
                }
                match self.name.split_once(' ') {
                    Some((verb, rest)) => (verb.to_string(), rest.to_string()),
                    None => (self.name.clone(), String::new()),
                }
            }
        }
    }

    /// An edit's text before (None for a new file) and after.
    fn texts(&self) -> (Option<&str>, &str) {
        let block = self.content.as_array().and_then(|b| b.first());
        let old = block.and_then(|b| b["oldText"].as_str());
        let new = block.and_then(|b| b["newText"].as_str()).unwrap_or("");
        (old, new)
    }
}

fn first_line(text: &str) -> &str {
    text.lines()
        .find(|l| !l.trim().is_empty())
        .unwrap_or("")
        .trim()
}

fn plural(n: usize) -> &'static str {
    if n == 1 { "" } else { "s" }
}

fn duration(d: Duration) -> String {
    let secs = d.as_secs();
    if secs >= 60 {
        format!("{}m {}s", secs / 60, secs % 60)
    } else {
        format!("{secs}s")
    }
}

/// An MCP tool's arguments as `query: "devixar", limit: 5`.
fn compact_args(args: &Value) -> String {
    let Some(map) = args.as_object() else {
        return String::new();
    };
    map.iter()
        .map(|(key, value)| {
            let value = match value {
                Value::String(text) => format!("\"{}\"", fit(text, 40)),
                other => fit(&other.to_string(), 40),
            };
            format!("{key}: {value}")
        })
        .collect::<Vec<_>>()
        .join(", ")
}

/// Lines added and removed from `old` to `new`.
fn counts(old: &str, new: &str) -> (usize, usize) {
    let diff = similar::TextDiff::from_lines(old, new);
    let mut added = 0;
    let mut removed = 0;
    for change in diff.iter_all_changes() {
        match change.tag() {
            similar::ChangeTag::Insert => added += 1,
            similar::ChangeTag::Delete => removed += 1,
            similar::ChangeTag::Equal => {}
        }
    }
    (added, removed)
}

/// The change from `old` to `new` as numbered lines, red and green, each
/// at most `width` columns, at most `max` of them.
fn diff_lines(s: &Style, old: &str, new: &str, width: usize, max: usize) -> Vec<String> {
    let diff = similar::TextDiff::from_lines(old, new);
    let mut lines = Vec::new();
    let mut total = 0;
    for (n, group) in diff.grouped_ops(2).iter().enumerate() {
        if n > 0 {
            total += 1;
            if lines.len() < max {
                lines.push(s.dim("   ⋮"));
            }
        }
        for op in group {
            for change in diff.iter_changes(op) {
                total += 1;
                if lines.len() >= max {
                    continue;
                }
                let text = change
                    .value()
                    .trim_end_matches(['\n', '\r'])
                    .replace('\t', "    ");
                let (number, sign) = match change.tag() {
                    similar::ChangeTag::Delete => (change.old_index(), "-"),
                    similar::ChangeTag::Insert => (change.new_index(), "+"),
                    similar::ChangeTag::Equal => (change.new_index(), " "),
                };
                let number = number.map_or(String::new(), |n| (n + 1).to_string());
                let line = fit(&format!("{number:>4} {sign} {text}"), width);
                lines.push(match change.tag() {
                    similar::ChangeTag::Delete => s.red(&line),
                    similar::ChangeTag::Insert => s.green(&line),
                    similar::ChangeTag::Equal => s.dim(&line),
                });
            }
        }
    }
    if total > lines.len() {
        lines.push(s.dim(&format!("   … {} more lines", total - lines.len())));
    }
    lines
}

/// The visible width of a painted line.
fn strip_width(text: &str) -> usize {
    let mut width = 0;
    let mut chars = text.chars();
    while let Some(ch) = chars.next() {
        if ch == '\x1b' {
            for c in chars.by_ref() {
                if c.is_ascii_alphabetic() {
                    break;
                }
            }
        } else {
            width += ch.width().unwrap_or(0);
        }
    }
    width
}

/// `text` broken into lines of at most `width` columns, at spaces where it
/// can be.
fn wrap(text: &str, width: usize) -> Vec<String> {
    let width = width.max(8);
    let mut lines = Vec::new();
    for para in text.split('\n') {
        let mut line = String::new();
        let mut used = 0;
        for word in para.split_inclusive(' ') {
            let w = word.width();
            if used + w.saturating_sub(word.ends_with(' ') as usize) > width && !line.is_empty() {
                lines.push(line.trim_end().to_string());
                line = String::new();
                used = 0;
            }
            if w > width {
                // A word too long for a line: cut it.
                for ch in word.chars() {
                    let cw = ch.width().unwrap_or(0);
                    if used + cw > width {
                        lines.push(std::mem::take(&mut line));
                        used = 0;
                    }
                    line.push(ch);
                    used += cw;
                }
                continue;
            }
            line.push_str(word);
            used += w;
        }
        lines.push(line.trim_end().to_string());
    }
    lines
}

// ------------------------------------------------------------- markdown

/// An answer streamed as Markdown, drawn a line at a time: headings,
/// lists, quotes, code blocks, inline code, bold, italics and links. Its
/// first line takes `● `, the rest are indented under it.
#[derive(Default)]
struct Markdown {
    pending: String,
    /// In a code block: its language.
    code: Option<String>,
    /// A line was drawn: the `●` is used.
    started: bool,
    /// Blank lines held back until something follows them.
    blanks: usize,
    /// In a ```markdown fence, drawn as what it holds.
    markdown_fence: bool,
}

impl Markdown {
    /// Adds `text`; gives the lines it completed, drawn.
    fn push(&mut self, text: &str, s: &Style, width: usize) -> String {
        self.pending.push_str(text);
        let mut out = String::new();
        while let Some(at) = self.pending.find('\n') {
            let line: String = self.pending.drain(..=at).collect();
            out.push_str(&self.line(line.trim_end_matches(['\n', '\r']), s, width));
        }
        // A long paragraph is drawn as it fills lines, not when it ends.
        if self.code.is_none() && !self.pending.starts_with(['#', '|', '>', '`']) {
            let room = width.saturating_sub(4).max(20);
            while self.pending.width() > room {
                let cut = self
                    .pending
                    .char_indices()
                    .scan(0, |w, (i, c)| {
                        *w += c.width().unwrap_or(0);
                        Some((i, c, *w))
                    })
                    .take_while(|(_, _, w)| *w <= room)
                    .filter(|(_, c, _)| *c == ' ')
                    .map(|(i, _, _)| i)
                    .last();
                let Some(cut) = cut.filter(|c| *c > 0) else {
                    break;
                };
                let head: String = self.pending.drain(..cut).collect();
                self.pending = self.pending.trim_start().to_string();
                // Keep a list item's own indent for the rest of it.
                let indent = list_indent(&head);
                out.push_str(&self.line(&head, s, width));
                if indent > 0 {
                    self.pending.insert_str(0, &" ".repeat(indent));
                }
            }
        }
        out
    }

    /// The rest, at the end of the answer; ready for the next one.
    fn finish(&mut self, s: &Style, width: usize) -> String {
        let rest = std::mem::take(&mut self.pending);
        let out = if rest.trim().is_empty() {
            String::new()
        } else {
            self.line(&rest, s, width)
        };
        *self = Markdown::default();
        out
    }

    fn line(&mut self, line: &str, s: &Style, width: usize) -> String {
        let trimmed = line.trim_start();
        if let Some(fence) = trimmed.strip_prefix("```") {
            // A whole answer fenced as Markdown is drawn as Markdown.
            let lang = fence.trim();
            if self.code.is_none() && matches!(lang, "markdown" | "md") {
                self.markdown_fence = true;
                return String::new();
            }
            if self.code.is_none() && self.markdown_fence && lang.is_empty() {
                self.markdown_fence = false;
                return String::new();
            }
            let drawn = match self.code.take() {
                Some(_) => s.dim("└─"),
                None => {
                    self.code = Some(fence.trim().to_string());
                    s.dim(&format!("┌─ {}", fence.trim()))
                }
            };
            return self.emit(drawn);
        }
        if self.code.is_some() {
            return self.emit(format!(
                "{} {}",
                s.dim("│"),
                s.code(&line.replace('\t', "    "))
            ));
        }
        if trimmed.is_empty() {
            if self.started {
                self.blanks += 1;
            }
            return String::new();
        }
        let drawn = if let Some(rest) = trimmed.strip_prefix("# ") {
            s.paint(&format!("1;4;{}", s.accent_code()), &plain(rest))
        } else if let Some(rest) = trimmed.strip_prefix("## ") {
            s.paint(&format!("1;{}", s.accent_code()), &plain(rest))
        } else if trimmed.starts_with("###") {
            s.bold(&plain(trimmed.trim_start_matches('#').trim()))
        } else if trimmed == "---" || trimmed == "***" || trimmed == "___" {
            s.dim(&"─".repeat(width.saturating_sub(4).min(40)))
        } else if let Some(rest) = trimmed.strip_prefix("> ") {
            format!("{} {}", s.dim("│"), s.paint("3", &plain(rest)))
        } else if let Some(rest) = trimmed
            .strip_prefix("- ")
            .or_else(|| trimmed.strip_prefix("* "))
            .or_else(|| trimmed.strip_prefix("+ "))
        {
            let indent = line.len() - trimmed.len();
            format!(
                "{}{} {}",
                " ".repeat(indent),
                s.accent("•"),
                inline(rest, s)
            )
        } else {
            inline(line, s)
        };
        self.emit(drawn)
    }

    /// A drawn line, after the blank lines held back and with its mark.
    fn emit(&mut self, drawn: String) -> String {
        let mut out = "\n".repeat(std::mem::take(&mut self.blanks).min(1));
        if self.started {
            out.push_str("  ");
        } else {
            out.push_str("● ");
            self.started = true;
        }
        out.push_str(&drawn);
        out.push('\n');
        out
    }
}

/// How far a list item's text is indented: where its continuation goes.
fn list_indent(line: &str) -> usize {
    let trimmed = line.trim_start();
    let lead = line.len() - trimmed.len();
    if trimmed.starts_with("- ") || trimmed.starts_with("* ") || trimmed.starts_with("+ ") {
        return lead + 2;
    }
    let digits = trimmed.chars().take_while(char::is_ascii_digit).count();
    if digits > 0 && trimmed[digits..].starts_with(". ") {
        return lead + digits + 2;
    }
    0
}

/// `text` without inline Markdown marks.
fn plain(text: &str) -> String {
    text.replace("**", "").replace('`', "")
}

/// Inline Markdown drawn: `code`, **bold**, *italics*, [links](url).
fn inline(text: &str, s: &Style) -> String {
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::new();
    let mut i = 0;
    let find = |from: usize, pat: &[char]| -> Option<usize> {
        (from..chars.len().saturating_sub(pat.len() - 1)).find(|&j| chars[j..j + pat.len()] == *pat)
    };
    while i < chars.len() {
        let c = chars[i];
        if c == '`'
            && let Some(end) = find(i + 1, &['`'])
        {
            out.push_str(&s.code(&chars[i + 1..end].iter().collect::<String>()));
            i = end + 1;
            continue;
        }
        if c == '*'
            && chars.get(i + 1) == Some(&'*')
            && let Some(end) = find(i + 2, &['*', '*'])
            && end > i + 2
        {
            out.push_str(&s.bold(&chars[i + 2..end].iter().collect::<String>()));
            i = end + 2;
            continue;
        }
        if c == '*'
            && chars.get(i + 1).is_some_and(|n| !n.is_whitespace())
            && let Some(end) = find(i + 1, &['*'])
            && end > i + 1
        {
            out.push_str(&s.paint("3", &chars[i + 1..end].iter().collect::<String>()));
            i = end + 1;
            continue;
        }
        if c == '['
            && let Some(mid) = find(i + 1, &[']', '('])
            && let Some(end) = find(mid + 2, &[')'])
        {
            let label: String = chars[i + 1..mid].iter().collect();
            let url: String = chars[mid + 2..end].iter().collect();
            out.push_str(&s.paint("4", &label));
            if url != label {
                out.push_str(&s.dim(&format!(" ({url})")));
            }
            i = end + 1;
            continue;
        }
        out.push(c);
        i += 1;
    }
    out
}

// ------------------------------------------------------------- the prompt

/// The prompt's line editor: a box that grows with what is typed.
#[derive(Default)]
struct Editor {
    text: Vec<char>,
    cursor: usize,
    history: Vec<String>,
    /// Going through the history: where, and what was typed before.
    browsing: Option<(usize, Vec<char>)>,
    /// The box is drawn, the cursor this many rows under its top.
    drawn_row: Option<usize>,
    /// Ctrl+C on an empty prompt: a second one soon after quits.
    ctrl_c: Option<Instant>,
    /// The `/` list's highlighted command.
    pick: usize,
}

impl Editor {
    fn read(&mut self, front: &ChatFront, typed: String) -> Option<String> {
        self.text = typed.chars().filter(|c| *c != '\r').collect();
        self.cursor = self.text.len();
        self.browsing = None;
        self.ctrl_c = None;
        self.pick = 0;
        self.draw(front);
        loop {
            let event = front.next_event()?;
            match event {
                Event::Key(key) if key.kind != KeyEventKind::Release => {
                    if let Some(done) = self.key(front, key) {
                        self.erase(front);
                        return done;
                    }
                }
                Event::Paste(text) => {
                    let text = text.replace("\r\n", "\n").replace('\r', "\n");
                    self.insert(&text);
                }
                Event::Resize(..) => {}
                _ => continue,
            }
            self.draw(front);
        }
    }

    fn insert(&mut self, text: &str) {
        for ch in text.chars() {
            self.text.insert(self.cursor, ch);
            self.cursor += 1;
        }
    }

    /// One key; Some when the prompt is done: Some(Some(text)) sent,
    /// Some(None) the user leaves.
    fn key(&mut self, front: &ChatFront, key: KeyEvent) -> Option<Option<String>> {
        let before = self.text.clone();
        let done = self.edit(front, key);
        if self.text != before {
            // A new text: the `/` list starts at its top, and ↑ ↓ go
            // through it rather than the earlier prompts.
            self.pick = 0;
            if !matches!(key.code, KeyCode::Up | KeyCode::Down) {
                self.browsing = None;
            }
        }
        done
    }

    /// The commands under the prompt, for what is typed.
    fn menu(&self) -> Vec<(&'static str, &'static str)> {
        suggestions(&self.text.iter().collect::<String>())
    }

    fn edit(&mut self, front: &ChatFront, key: KeyEvent) -> Option<Option<String>> {
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        if !(ctrl && key.code == KeyCode::Char('c')) {
            self.ctrl_c = None;
        }
        match key.code {
            KeyCode::Enter => {
                if key
                    .modifiers
                    .intersects(KeyModifiers::SHIFT | KeyModifiers::ALT)
                {
                    self.insert("\n");
                } else if self.cursor > 0 && self.text[self.cursor - 1] == '\\' {
                    self.text[self.cursor - 1] = '\n';
                } else {
                    // In the `/` list, Enter runs the highlighted command.
                    let text = match self.menu().get(self.pick) {
                        Some((cmd, _)) => cmd.to_string(),
                        None => self.text.iter().collect(),
                    };
                    if text.trim().is_empty() {
                        return None;
                    }
                    if self.history.last() != Some(&text) {
                        self.history.push(text.clone());
                    }
                    return Some(Some(text));
                }
            }
            KeyCode::Char('c') if ctrl => {
                if !self.text.is_empty() {
                    self.text.clear();
                    self.cursor = 0;
                } else if self
                    .ctrl_c
                    .is_some_and(|t| t.elapsed() < Duration::from_secs(2))
                {
                    return Some(None);
                } else {
                    self.ctrl_c = Some(Instant::now());
                }
            }
            KeyCode::Char('d') if ctrl => {
                if self.text.is_empty() {
                    return Some(None);
                }
                if self.cursor < self.text.len() {
                    self.text.remove(self.cursor);
                }
            }
            KeyCode::Char('a') if ctrl => self.cursor = self.line_start(),
            KeyCode::Char('e') if ctrl => self.cursor = self.line_end(),
            KeyCode::Char('u') if ctrl => {
                let start = self.line_start();
                self.text.drain(start..self.cursor);
                self.cursor = start;
            }
            KeyCode::Char('k') if ctrl => {
                let end = self.line_end();
                self.text.drain(self.cursor..end);
            }
            KeyCode::Char('w') if ctrl => self.delete_word(),
            KeyCode::Char('j') if ctrl => self.insert("\n"),
            KeyCode::Char('l') if ctrl => {
                front.print("\x1b[2J\x1b[3J\x1b[H");
                self.drawn_row = None;
            }
            KeyCode::Backspace if key.modifiers.contains(KeyModifiers::ALT) || ctrl => {
                self.delete_word()
            }
            KeyCode::Char(c) if !ctrl => self.insert(&c.to_string()),
            KeyCode::Backspace => {
                if self.cursor > 0 {
                    self.cursor -= 1;
                    self.text.remove(self.cursor);
                }
            }
            KeyCode::Delete => {
                if self.cursor < self.text.len() {
                    self.text.remove(self.cursor);
                }
            }
            KeyCode::Left => self.cursor = self.cursor.saturating_sub(1),
            KeyCode::Right => self.cursor = (self.cursor + 1).min(self.text.len()),
            KeyCode::Home => self.cursor = self.line_start(),
            KeyCode::End => self.cursor = self.line_end(),
            KeyCode::Up | KeyCode::Down if self.browsing.is_none() && !self.menu().is_empty() => {
                let n = self.menu().len();
                self.pick = if key.code == KeyCode::Up {
                    (self.pick + n - 1) % n
                } else {
                    (self.pick + 1) % n
                };
            }
            KeyCode::Up => self.history_step(true),
            KeyCode::Down => self.history_step(false),
            KeyCode::Tab => {
                if let Some((cmd, _)) = self.menu().get(self.pick) {
                    let takes = matches!(*cmd, "/mode" | "/model");
                    self.text = format!("{cmd}{}", if takes { " " } else { "" })
                        .chars()
                        .collect();
                    self.cursor = self.text.len();
                }
            }
            KeyCode::BackTab => front.cycle_mode(),
            KeyCode::Esc => {
                self.text.clear();
                self.cursor = 0;
            }
            _ => {}
        }
        None
    }

    fn line_start(&self) -> usize {
        self.text[..self.cursor]
            .iter()
            .rposition(|c| *c == '\n')
            .map_or(0, |p| p + 1)
    }

    fn line_end(&self) -> usize {
        self.text[self.cursor..]
            .iter()
            .position(|c| *c == '\n')
            .map_or(self.text.len(), |p| self.cursor + p)
    }

    fn delete_word(&mut self) {
        let mut start = self.cursor;
        while start > 0 && self.text[start - 1].is_whitespace() {
            start -= 1;
        }
        while start > 0 && !self.text[start - 1].is_whitespace() {
            start -= 1;
        }
        self.text.drain(start..self.cursor);
        self.cursor = start;
    }

    fn history_step(&mut self, back: bool) {
        if self.history.is_empty() {
            return;
        }
        let at = match (&self.browsing, back) {
            (None, true) => {
                self.browsing = Some((self.history.len() - 1, self.text.clone()));
                self.history.len() - 1
            }
            (None, false) => return,
            (Some((at, _)), true) => at.saturating_sub(1),
            (Some((at, _)), false) if at + 1 < self.history.len() => at + 1,
            (Some(_), false) => {
                let (_, typed) = self.browsing.take().unwrap();
                self.text = typed;
                self.cursor = self.text.len();
                return;
            }
        };
        if let Some((pos, _)) = &mut self.browsing {
            *pos = at;
        }
        self.text = self.history[at].chars().collect();
        self.cursor = self.text.len();
    }

    /// Takes the box off the screen, the cursor where it began.
    fn erase(&mut self, front: &ChatFront) {
        if let Some(row) = self.drawn_row.take() {
            let up = if row > 0 {
                format!("\x1b[{row}A")
            } else {
                String::new()
            };
            front.print(&format!("{up}\r\x1b[J"));
            front.screen.lock().unwrap().line_start = true;
        }
    }

    fn draw(&mut self, front: &ChatFront) {
        let s = &front.style;
        let w = width();
        let box_w = w - 1;
        let inner = box_w - 4;
        let avail = inner - 2;
        let (rows, crow, ccol) = layout(&self.text, self.cursor, avail);
        let border = |t: &str| s.dim(t);
        let mut lines = vec![border(&format!("╭{}╮", "─".repeat(box_w - 2)))];
        for (n, row) in rows.iter().enumerate() {
            let mark = if n == 0 {
                s.accent("> ")
            } else {
                "  ".to_string()
            };
            let (shown, used) = if self.text.is_empty() {
                let hint = fit("Ask anything · / for commands", avail);
                (s.dim(&hint), hint.width())
            } else {
                (row.clone(), row.width())
            };
            lines.push(format!(
                "{} {mark}{shown}{} {}",
                border("│"),
                " ".repeat(avail.saturating_sub(used)),
                border("│")
            ));
        }
        lines.push(border(&format!("╰{}╯", "─".repeat(box_w - 2))));
        let hint = self.ctrl_c.map(|_| "Press Ctrl+C again to exit");
        lines.push(front.status(hint));
        let text: String = self.text.iter().collect();
        for (n, (cmd, what)) in suggestions(&text).iter().enumerate() {
            let cmd = format!("{cmd:<12}");
            lines.push(if n == self.pick {
                format!("{} {}{}", s.accent("❯"), s.accent(&cmd), s.dim(what))
            } else {
                format!("  {cmd}{}", s.dim(what))
            });
        }
        let target = 1 + crow;
        let up = lines.len() - 1 - target;
        let mut out = String::new();
        if let Some(row) = self.drawn_row {
            if row > 0 {
                out.push_str(&format!("\x1b[{row}A"));
            }
            out.push_str("\r\x1b[J");
        }
        out.push_str(&lines.join("\n"));
        if up > 0 {
            out.push_str(&format!("\x1b[{up}A"));
        }
        out.push_str(&format!("\r\x1b[{}C", 4 + ccol));
        self.drawn_row = Some(target);
        front.print(&out);
    }
}

/// The commands that start with what was typed, when it is one word
/// starting with `/`.
fn suggestions(text: &str) -> Vec<(&'static str, &'static str)> {
    if !text.starts_with('/') || text.contains(char::is_whitespace) {
        return Vec::new();
    }
    COMMANDS
        .iter()
        .filter(|(cmd, _)| cmd.starts_with(text) && *cmd != "/quit")
        .copied()
        .collect()
}

/// `text` in rows of at most `avail` columns (and at its line breaks),
/// with the row and column of `cursor`.
fn layout(text: &[char], cursor: usize, avail: usize) -> (Vec<String>, usize, usize) {
    let mut rows = vec![String::new()];
    let mut col = 0;
    let mut at = None;
    for (i, &ch) in text.iter().enumerate() {
        let w = if ch == '\n' {
            0
        } else {
            ch.width().unwrap_or(0)
        };
        if ch != '\n' && col + w > avail && col > 0 {
            rows.push(String::new());
            col = 0;
        }
        if i == cursor {
            at = Some((rows.len() - 1, col));
        }
        if ch == '\n' {
            rows.push(String::new());
            col = 0;
        } else {
            rows.last_mut().unwrap().push(ch);
            col += w;
        }
    }
    let (row, col) = at.unwrap_or_else(|| {
        if col >= avail {
            rows.push(String::new());
            (rows.len() - 1, 0)
        } else {
            (rows.len() - 1, col)
        }
    });
    (rows, row, col)
}

#[cfg(test)]
mod tests {
    use super::*;

    const PLAIN: Style = Style {
        color: false,
        truecolor: false,
    };

    #[test]
    fn the_prompt_wraps_and_keeps_the_cursor() {
        let text: Vec<char> = "abcdef\ngh".chars().collect();
        let (rows, row, col) = layout(&text, 3, 4);
        assert_eq!(rows, ["abcd", "ef", "gh"]);
        assert_eq!((row, col), (0, 3));
        let (_, row, col) = layout(&text, 4, 4);
        assert_eq!((row, col), (1, 0), "the cursor follows its character");
        let (_, row, col) = layout(&text, text.len(), 4);
        assert_eq!((row, col), (2, 2));
        let (rows, row, col) = layout(&['a', 'b', 'c', 'd'], 4, 4);
        assert_eq!((rows.len(), row, col), (2, 1, 0), "a full row moves on");
    }

    #[test]
    fn answers_are_drawn_from_their_markdown() {
        let mut md = Markdown::default();
        let mut out = md.push("# Plan\n\nSome **bold** and `code`.\n- one\n", &PLAIN, 80);
        out.push_str(&md.push("```rust\nfn main() {}\n```\nend", &PLAIN, 80));
        out.push_str(&md.finish(&PLAIN, 80));
        assert_eq!(
            out,
            "● Plan\n\n  Some bold and code.\n  • one\n  ┌─ rust\n  │ fn main() {}\n  └─\n  end\n"
        );
    }

    #[test]
    fn a_markdown_fence_is_drawn_as_markdown() {
        let mut md = Markdown::default();
        let out = md.push("```markdown\n- one\n```\n", &PLAIN, 80);
        assert_eq!(out, "● • one\n");
    }

    #[test]
    fn long_paragraphs_come_a_line_at_a_time() {
        let mut md = Markdown::default();
        let out = md.push(
            "- one two three four five six seven eight nine ten",
            &PLAIN,
            30,
        );
        assert_eq!(out, "● • one two three four five\n");
        assert_eq!(md.pending, "  six seven eight nine ten");
    }

    #[test]
    fn inline_links_and_italics() {
        assert_eq!(
            inline("see [docs](https://x.y) *now*", &PLAIN),
            "see docs (https://x.y) now"
        );
        assert_eq!(inline("a * b and 2*3", &PLAIN), "a * b and 2*3");
    }

    #[test]
    fn notes_after_search_results_are_not_counted() {
        let left_out = "(1 file not searched: Hidden files, sandbox.deny_read)";
        assert_eq!(
            search_lines(&format!("No matches.\n{left_out}"), "results", &PLAIN, 80),
            ["No matches.", left_out]
        );
        assert_eq!(
            search_lines(
                &format!("a.rs:1: x\nb.rs:2: x\n{left_out}"),
                "results",
                &PLAIN,
                80
            ),
            ["2 results", left_out]
        );
        assert_eq!(
            search_lines("a.rs:1: x", "results", &PLAIN, 80),
            ["a.rs:1: x"]
        );
    }

    #[test]
    fn tool_headers_name_what_they_work_on() {
        let tool = |kind: &str, name: &str, input: Value, content: Value| ToolView {
            kind: kind.into(),
            name: name.into(),
            input,
            content,
            ok: None,
            asked: false,
        };
        assert_eq!(
            tool("read", "Read a.rs", json!({"path": "a.rs"}), Value::Null).header(),
            ("Read".into(), "a.rs".into())
        );
        assert_eq!(
            tool("execute", "cargo test", json!({}), Value::Null).header(),
            ("Run".into(), "cargo test".into())
        );
        assert_eq!(
            tool(
                "edit",
                "Edit n.rs",
                json!({"path": "n.rs"}),
                json!([{"oldText": null, "newText": "x"}])
            )
            .header(),
            ("Write".into(), "n.rs".into())
        );
        assert_eq!(
            tool(
                "other",
                "memory__search_nodes",
                json!({"query": "devixar"}),
                Value::Null
            )
            .header(),
            ("memory · search_nodes".into(), "query: \"devixar\"".into())
        );
        assert_eq!(
            tool("search", "Search fn main", json!({}), Value::Null).header(),
            ("Search".into(), "fn main".into())
        );
    }

    #[test]
    fn long_lists_say_how_many_more() {
        let list: Vec<String> = [
            "github.com",
            "*.github.com",
            "registry.npmjs.org",
            "pypi.org",
        ]
        .map(String::from)
        .to_vec();
        assert_eq!(fit_list(&list[..2], 40), "github.com, *.github.com");
        assert_eq!(fit_list(&list, 40), "github.com, *.github.com, +2 more");
        assert_eq!(fit_list(&list, 20), "github.com, +3 more");
    }

    #[test]
    fn diffs_are_numbered() {
        let lines = diff_lines(&PLAIN, "a\nb\nc\n", "a\nB\nc\n", 40, 10);
        assert_eq!(lines, ["   1   a", "   2 - b", "   2 + B", "   3   c"]);
        assert_eq!(counts("a\nb\n", "a\nB\nC\n"), (2, 1));
        assert_eq!(strip_width(&Style::new(true).green("ab")), 2);
    }

    #[test]
    fn what_is_typed_meanwhile_shows_its_end() {
        assert_eq!(fit_end("fix the tests", 20), "fix the tests");
        assert_eq!(fit_end("fix the failing tests", 10), "…ing tests");
        assert_eq!(fit_end("fix the failing tests", 10).width(), 10);
    }

    #[test]
    fn slash_commands_are_suggested() {
        assert_eq!(
            suggestions("/m").iter().map(|s| s.0).collect::<Vec<_>>(),
            ["/mode", "/model"]
        );
        assert_eq!(
            suggestions("/mode").iter().map(|s| s.0).collect::<Vec<_>>(),
            ["/mode", "/model"]
        );
        assert!(suggestions("/mode ask").is_empty());
        assert!(suggestions("hello").is_empty());
    }
}
