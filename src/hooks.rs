//! Extension hooks and status items. A hook is a command an extension runs
//! when something happens to a file in the editor: it is opened, becomes the
//! one you are in, is edited, its caret moves, it is saved; or when Devixar
//! Agent begins a conversation, for context to add to its instructions. A status item is
//! a command run every few minutes whose first line of output shows in the
//! status bar. WakaTime is the example: `wakatime-cli` gets a heartbeat for
//! the file you work on, and `wakatime-cli --today` is the time coded today.
//!
//! ```toml
//! [[hook]]
//! on = ["open", "focus", "edit", "caret"]
//! throttle = "2m"
//! command = "wakatime-cli --entity {file} --lineno {line}"
//!
//! [[status]]
//! command = "wakatime-cli --today"
//! every = "5m"
//! url = "https://wakatime.com/dashboard"
//! ```
//!
//! Commands run in the background, without a shell: the command is split
//! into words first and the placeholders filled in each word after, so a
//! path with spaces stays one argument.

use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::{Duration, Instant};

use serde::{Deserialize, Deserializer};

/// How long a hook or status command may run before it is ended.
pub const TIMEOUT: Duration = Duration::from_secs(30);

/// Status items are not run more often than this.
const MIN_EVERY: Duration = Duration::from_secs(10);

/// What happened to a file.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Event {
    /// Opened in a tab.
    Open,
    /// Became the file you are in: another tab, the other side of a split,
    /// or back to the window from another app.
    Focus,
    /// Its text changed by your typing (not by reloading it from disk).
    Edit,
    /// The caret moved.
    Caret,
    /// Saved, by hand or by autosave.
    Save,
    /// Devixar Agent began a conversation, or resumed one: what the
    /// command prints is added to its instructions. Its input is Claude
    /// Code's SessionStart hook's, and its output may be too.
    Agent,
}

impl Event {
    pub fn name(self) -> &'static str {
        match self {
            Self::Open => "open",
            Self::Focus => "focus",
            Self::Edit => "edit",
            Self::Caret => "caret",
            Self::Save => "save",
            Self::Agent => "agent",
        }
    }
}

/// A `[[hook]]` of an extension.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HookDef {
    /// The events it runs on.
    pub on: Vec<Event>,
    pub command: String,
    /// Not run again for the same file within this time; another file runs
    /// it at once. `"2m"`, `"30s"`, `"1h"` or seconds.
    #[serde(default, deserialize_with = "optional_duration")]
    pub throttle: Option<Duration>,
}

/// A `[[status]]` item of an extension.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StatusDef {
    pub command: String,
    /// How often it runs: `"5m"`, `"30s"`, `"1h"` or seconds; at least 10
    /// seconds.
    #[serde(default = "five_minutes", deserialize_with = "duration")]
    pub every: Duration,
    /// Opened in the browser on a click.
    #[serde(default)]
    pub url: Option<String>,
    /// Shown on hover; the extension's name by default.
    #[serde(default)]
    pub tooltip: Option<String>,
}

fn five_minutes() -> Duration {
    Duration::from_secs(300)
}

impl StatusDef {
    pub fn every(&self) -> Duration {
        self.every.max(MIN_EVERY)
    }
}

/// A hook or status item with the extension it comes from.
#[derive(Clone, Debug)]
pub struct Owned<T> {
    pub extension: String,
    /// The extension's folder: `./program` in a command is found there.
    pub dir: PathBuf,
    /// The extension's `help`, shown when the command fails.
    pub help: String,
    pub def: T,
}

pub type Hook = Owned<HookDef>;
pub type Status = Owned<StatusDef>;

/// `"2m"`, `"30s"`, `"1h"` or a number of seconds.
pub fn parse_duration(text: &str) -> Option<Duration> {
    let text = text.trim();
    let digits = text
        .find(|c: char| !c.is_ascii_digit())
        .unwrap_or(text.len());
    let (number, unit) = text.split_at(digits);
    let number: u64 = number.parse().ok()?;
    let seconds = match unit.trim() {
        "" | "s" => number,
        "m" => number * 60,
        "h" => number * 3600,
        _ => return None,
    };
    Some(Duration::from_secs(seconds))
}

#[derive(Deserialize)]
#[serde(untagged)]
enum DurationValue {
    Seconds(u64),
    Text(String),
}

fn duration<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Duration, D::Error> {
    match DurationValue::deserialize(deserializer)? {
        DurationValue::Seconds(seconds) => Ok(Duration::from_secs(seconds)),
        DurationValue::Text(text) => parse_duration(&text).ok_or_else(|| {
            serde::de::Error::custom(format!(
                "\"{text}\" is not a duration: write it as \"2m\", \"30s\" or \"1h\""
            ))
        }),
    }
}

fn optional_duration<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<Duration>, D::Error> {
    duration(deserializer).map(Some)
}

// ------------------------------------------------------------ placeholders

/// What the placeholders of a command stand for.
#[derive(Clone, Debug, Default)]
pub struct Context {
    pub event: Option<Event>,
    pub file: Option<PathBuf>,
    /// The caret's line and column, from 1.
    pub line: u32,
    pub column: u32,
    /// Lines in the file.
    pub lines: usize,
    /// The language's id (`php`, `rust`, …), empty for plain text.
    pub language: String,
    /// The project folder.
    pub root: PathBuf,
}

impl Context {
    fn value(&self, name: &str) -> Option<String> {
        let file = || self.file.as_ref().map(|f| f.display().to_string());
        Some(match name {
            "file" => file().unwrap_or_default(),
            "line" => self.line.to_string(),
            "column" => self.column.to_string(),
            "lines" => self.lines.to_string(),
            "language" => self.language.clone(),
            "root" => self.root.display().to_string(),
            "project" => self
                .root
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_default(),
            "event" => self.event.map(Event::name).unwrap_or_default().to_string(),
            "version" => crate::VERSION.to_string(),
            _ => return None,
        })
    }

    /// `word` with `{file}`, `{line}`, … filled in. Other braces are kept.
    pub fn fill(&self, word: &str) -> String {
        let mut out = String::with_capacity(word.len());
        let mut rest = word;
        while let Some(open) = rest.find('{') {
            out.push_str(&rest[..open]);
            let after = &rest[open + 1..];
            match after
                .find('}')
                .and_then(|close| Some((close, self.value(&after[..close])?)))
            {
                Some((close, value)) => {
                    out.push_str(&value);
                    rest = &after[close + 1..];
                }
                None => {
                    out.push('{');
                    rest = after;
                }
            }
        }
        out.push_str(rest);
        out
    }
}

// ----------------------------------------------------------------- running

/// A command ready to run.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Command {
    pub program: PathBuf,
    pub args: Vec<String>,
    pub cwd: PathBuf,
}

/// `line` split into words, its placeholders filled in and its program
/// found: on `PATH` and where Devixar looks for programs, `~/` in the home
/// folder, `./` in the extension's folder.
pub fn command(line: &str, context: &Context, dir: &Path) -> Result<Command, String> {
    let words = crate::platform::split_words(line);
    let Some((program, args)) = words.split_first() else {
        return Err("the command is empty".to_string());
    };
    let program = context.fill(program);
    let path = find(&program, dir).ok_or_else(|| format!("{program} was not found"))?;
    Ok(Command {
        program: path,
        args: args.iter().map(|word| context.fill(word)).collect(),
        cwd: context.root.clone(),
    })
}

fn find(program: &str, dir: &Path) -> Option<PathBuf> {
    let in_home = program
        .strip_prefix("~/")
        .or_else(|| program.strip_prefix("~\\"));
    if let Some(rest) = in_home {
        return dirs::home_dir()
            .map(|home| home.join(rest))
            .filter(|path| path.is_file());
    }
    if program.starts_with("./") || program.starts_with("../") || program.starts_with(".\\") {
        return Some(dir.join(program)).filter(|path| path.is_file());
    }
    crate::languages::which(program)
}

/// How a command ended.
#[derive(Clone, Debug)]
pub struct Outcome {
    pub success: bool,
    pub code: Option<i32>,
    pub stdout: String,
    pub stderr: String,
}

impl Outcome {
    /// Why it failed, for a notification: its last lines of error output.
    pub fn failure(&self) -> String {
        let tail: Vec<&str> = self
            .stderr
            .lines()
            .chain(self.stdout.lines())
            .map(str::trim)
            .filter(|l| !l.is_empty())
            .take(5)
            .collect();
        let code = self.code.map_or_else(
            || "it was stopped".to_string(),
            |c| format!("exit code {c}"),
        );
        if tail.is_empty() {
            code
        } else {
            format!("{code}: {}", tail.join("\n"))
        }
    }

    /// The first line of output, for the status bar.
    pub fn first_line(&self) -> Option<String> {
        const MAX: usize = 80;
        let line = self.stdout.lines().map(str::trim).find(|l| !l.is_empty())?;
        Some(if line.chars().count() > MAX {
            line.chars().take(MAX - 1).chain(['…']).collect()
        } else {
            line.to_string()
        })
    }
}

/// Runs `command` with `input` on its standard input and waits for it,
/// ending it after `timeout`: its output, or why it failed.
pub fn run_blocking(command: &Command, input: &str, timeout: Duration) -> Result<String, String> {
    use std::io::{Read as _, Write as _};
    let mut std = std::process::Command::new(&command.program);
    std.args(&command.args)
        .current_dir(&command.cwd)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    crate::platform::no_console_window(&mut std);
    let mut child = std
        .spawn()
        .map_err(|err| format!("{}: {err}", command.program.display()))?;
    if let Some(mut stdin) = child.stdin.take() {
        let input = input.to_string();
        std::thread::spawn(move || stdin.write_all(input.as_bytes()));
    }
    let reader = |pipe: Option<Box<dyn std::io::Read + Send>>| {
        std::thread::spawn(move || {
            let mut text = Vec::new();
            if let Some(mut pipe) = pipe {
                _ = pipe.read_to_end(&mut text);
            }
            String::from_utf8_lossy(&text).to_string()
        })
    };
    let stdout = reader(child.stdout.take().map(|p| Box::new(p) as _));
    let stderr = reader(child.stderr.take().map(|p| Box::new(p) as _));
    let start = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if start.elapsed() < timeout => std::thread::sleep(Duration::from_millis(20)),
            Ok(None) => {
                _ = child.kill();
                _ = child.wait();
                return Err(format!("it did not end within {} s", timeout.as_secs()));
            }
            Err(err) => return Err(err.to_string()),
        }
    };
    let out = stdout.join().unwrap_or_default();
    let err = stderr.join().unwrap_or_default();
    if status.success() {
        Ok(out)
    } else {
        Err(Outcome {
            success: false,
            code: status.code(),
            stdout: out,
            stderr: err,
        }
        .failure())
    }
}

/// What an `agent` hook's output adds: Claude Code's
/// `hookSpecificOutput.additionalContext` when it is that JSON, else the
/// text as it is.
pub fn added_context(output: &str) -> String {
    let json = serde_json::from_str::<serde_json::Value>(output.trim()).ok();
    json.as_ref()
        .and_then(|v| {
            v["hookSpecificOutput"]["additionalContext"]
                .as_str()
                .or_else(|| v["additionalContext"].as_str())
        })
        .map_or_else(|| output.to_string(), str::to_string)
}

/// Runs `command`, ending it after `timeout`.
pub async fn run(command: Command, timeout: Duration) -> Result<Outcome, String> {
    let mut std = std::process::Command::new(&command.program);
    std.args(&command.args)
        .current_dir(&command.cwd)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    // A script starting with `#!/usr/bin/env node` finds its node next to
    // it, as nvm installs them, when the desktop session's PATH lacks it.
    if let Some(dir) = command.program.parent() {
        let mut dirs = vec![dir.to_path_buf()];
        if let Some(current) = std::env::var_os("PATH") {
            dirs.extend(std::env::split_paths(&current));
        }
        if let Ok(joined) = std::env::join_paths(dirs) {
            std.env("PATH", joined);
        }
    }
    crate::platform::no_console_window(&mut std);
    let mut process = smol::process::Command::from(std);
    process.kill_on_drop(true);
    let output = async { process.output().await.map(Some) };
    let timer = async {
        smol::Timer::after(timeout).await;
        Ok(None)
    };
    let name = command
        .program
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_default();
    match smol::future::or(output, timer).await {
        Ok(Some(output)) => Ok(Outcome {
            success: output.status.success(),
            code: output.status.code(),
            stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
            stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
        }),
        Ok(None) => Err(format!(
            "{name} did not finish in {} seconds",
            timeout.as_secs()
        )),
        Err(err) => Err(format!("{name} could not start: {err}")),
    }
}

// ------------------------------------------------------------------- hooks

/// A window's hooks, and when each last ran.
#[derive(Default)]
pub struct Hooks {
    hooks: Vec<HookState>,
}

struct HookState {
    hook: Hook,
    last: Option<(PathBuf, Instant)>,
    running: bool,
    /// A failure was reported: once is enough.
    reported: bool,
}

impl Hooks {
    pub fn new(hooks: &[Hook]) -> Self {
        Self {
            hooks: hooks
                .iter()
                .map(|hook| HookState {
                    hook: hook.clone(),
                    last: None,
                    running: false,
                    reported: false,
                })
                .collect(),
        }
    }

    /// Some hook runs on `event`.
    pub fn wants(&self, event: Event) -> bool {
        self.hooks.iter().any(|h| h.hook.def.on.contains(&event))
    }

    /// The hooks to run for `event` on `file` now: those that are not
    /// running already, nor throttled for this file. They count as running
    /// until [`Self::finished`].
    pub fn due(&mut self, event: Event, file: &Path, now: Instant) -> Vec<usize> {
        let mut due = Vec::new();
        for (index, state) in self.hooks.iter_mut().enumerate() {
            if !state.hook.def.on.contains(&event) || state.running {
                continue;
            }
            let throttled = state.hook.def.throttle.is_some_and(|throttle| {
                state.last.as_ref().is_some_and(|(last, at)| {
                    last == file && now.saturating_duration_since(*at) < throttle
                })
            });
            if throttled {
                continue;
            }
            state.last = Some((file.to_path_buf(), now));
            state.running = true;
            due.push(index);
        }
        due
    }

    pub fn hook(&self, index: usize) -> &Hook {
        &self.hooks[index].hook
    }

    /// Hook `index` ended. A failure is returned the first time only, to
    /// be reported.
    pub fn finished(&mut self, index: usize, result: Result<(), String>) -> Option<String> {
        let state = self.hooks.get_mut(index)?;
        state.running = false;
        let err = result.err()?;
        log::warn!("{} hook failed: {err}", state.hook.extension);
        if state.reported {
            return None;
        }
        state.reported = true;
        Some(err)
    }
}

/// The notification for a hook or status item that failed.
pub fn failure_notice(
    key: String,
    extension: &str,
    what: &str,
    err: &str,
    help: &str,
) -> crate::notifications::Notice {
    let mut body = err.to_string();
    if !help.is_empty() {
        body.push_str("\n\n");
        body.push_str(help);
    }
    crate::notifications::Notice::new(
        key,
        crate::notifications::Level::Warning,
        format!("The {what} of extension {extension} failed"),
        body,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An `agent` hook's output: Claude Code's JSON, or plain text.
    #[test]
    fn agent_hooks_add_their_context() {
        let claude = r#"{"hookSpecificOutput":{"hookEventName":"SessionStart","additionalContext":"Use the hub."}}"#;
        assert_eq!(added_context(claude), "Use the hub.");
        assert_eq!(added_context("Plain words.\n"), "Plain words.\n");
        assert_eq!(added_context("[1, 2]"), "[1, 2]");
        let manifest: HookDef = toml::from_str("on = [\"agent\"]\ncommand = \"x\"").unwrap();
        assert_eq!(manifest.on, [Event::Agent]);
    }

    /// A hook run to the end gets its input and gives its output; one that
    /// does not end is ended.
    #[cfg(unix)]
    #[test]
    fn hooks_run_to_the_end_get_input_and_time() {
        let Some(sh) = crate::languages::which("sh") else {
            return;
        };
        let command = |script: &str| Command {
            program: sh.clone(),
            args: vec!["-c".into(), script.into()],
            cwd: std::env::temp_dir(),
        };
        let out = run_blocking(&command("cat; echo done"), "{\"a\":1}", TIMEOUT).unwrap();
        assert_eq!(out, "{\"a\":1}done\n");
        let err = run_blocking(&command("echo bad >&2; exit 3"), "", TIMEOUT).unwrap_err();
        assert!(err.contains("exit code 3") && err.contains("bad"), "{err}");
        let err = run_blocking(&command("sleep 5"), "", Duration::from_millis(200)).unwrap_err();
        assert!(err.contains("did not end"), "{err}");
    }

    fn hook(on: &[Event], throttle: Option<u64>) -> Hook {
        Owned {
            extension: "x".into(),
            dir: PathBuf::new(),
            help: String::new(),
            def: HookDef {
                on: on.to_vec(),
                command: "true".into(),
                throttle: throttle.map(Duration::from_secs),
            },
        }
    }

    #[test]
    fn parses_durations() {
        assert_eq!(parse_duration("2m"), Some(Duration::from_secs(120)));
        assert_eq!(parse_duration("30s"), Some(Duration::from_secs(30)));
        assert_eq!(parse_duration(" 1h "), Some(Duration::from_secs(3600)));
        assert_eq!(parse_duration("45"), Some(Duration::from_secs(45)));
        assert_eq!(parse_duration("2 m"), Some(Duration::from_secs(120)));
        assert_eq!(parse_duration("m"), None);
        assert_eq!(parse_duration("2d"), None);
    }

    #[test]
    fn reads_hooks_and_status_items() {
        #[derive(Debug, Deserialize)]
        struct Manifest {
            hook: Vec<HookDef>,
            status: Vec<StatusDef>,
        }
        let manifest: Manifest = toml::from_str(
            r#"
            [[hook]]
            on = ["open", "save"]
            throttle = 90
            command = "a {file}"
            [[status]]
            command = "b"
            [[status]]
            command = "c"
            every = "1s"
            url = "https://example.com"
            "#,
        )
        .unwrap();
        assert_eq!(manifest.hook[0].on, [Event::Open, Event::Save]);
        assert_eq!(manifest.hook[0].throttle, Some(Duration::from_secs(90)));
        assert_eq!(manifest.status[0].every(), Duration::from_secs(300));
        assert_eq!(manifest.status[1].every(), MIN_EVERY);
        assert!(
            toml::from_str::<Manifest>("status = []\n[[hook]]\non = [\"typed\"]\ncommand = \"a\"")
                .is_err()
        );
        let err =
            toml::from_str::<Manifest>("hook = []\n[[status]]\ncommand = \"a\"\nevery = \"soon\"")
                .unwrap_err();
        assert!(err.to_string().contains("not a duration"), "{err}");
    }

    #[test]
    fn fills_placeholders_in_each_word() {
        let context = Context {
            event: Some(Event::Save),
            file: Some(PathBuf::from("/p/my file.rs")),
            line: 3,
            column: 7,
            lines: 40,
            language: "rust".into(),
            root: PathBuf::from("/p"),
        };
        assert_eq!(context.fill("{file}"), "/p/my file.rs");
        assert_eq!(context.fill("--pos={line}:{column}"), "--pos=3:7");
        assert_eq!(
            context.fill("{project} {event} {lines} {language}"),
            "p save 40 rust"
        );
        assert_eq!(context.fill("{\"a\": {line}}"), "{\"a\": 3}");
        assert_eq!(context.fill("{unknown} {"), "{unknown} {");
        assert_eq!(
            context.fill("devixar/{version}"),
            format!("devixar/{}", crate::VERSION)
        );
    }

    #[test]
    fn finds_programs_in_the_extension_folder() {
        let dir = std::env::temp_dir().join(format!("devixar-hooks-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("run.sh"), "").unwrap();
        let context = Context {
            root: dir.clone(),
            file: Some(dir.join("a b.txt")),
            ..Default::default()
        };
        let command = command("./run.sh --entity {file}", &context, &dir).unwrap();
        assert_eq!(command.program, dir.join("./run.sh"));
        assert_eq!(
            command.args,
            ["--entity", &*dir.join("a b.txt").to_string_lossy()]
        );
        assert!(super::command("./missing.sh", &context, &dir).is_err());
        assert!(super::command("  ", &context, &dir).is_err());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn throttles_per_file() {
        let mut hooks = Hooks::new(&[
            hook(&[Event::Edit, Event::Focus], Some(120)),
            hook(&[Event::Save], None),
        ]);
        let (a, b) = (Path::new("/a"), Path::new("/b"));
        let start = Instant::now();
        let at = |s: u64| start + Duration::from_secs(s);
        assert!(hooks.wants(Event::Edit));
        assert!(!hooks.wants(Event::Open));
        assert_eq!(hooks.due(Event::Edit, a, at(0)), [0]);
        // Still running: not again.
        assert!(hooks.due(Event::Edit, b, at(1)).is_empty());
        assert_eq!(hooks.finished(0, Ok(())), None);
        // The same file within two minutes: throttled; another file: at once.
        assert!(hooks.due(Event::Focus, a, at(60)).is_empty());
        assert_eq!(hooks.due(Event::Focus, b, at(61)), [0]);
        hooks.finished(0, Ok(()));
        assert_eq!(hooks.due(Event::Edit, b, at(182)), [0]);
        // A failure is reported once.
        assert_eq!(hooks.finished(0, Err("no".into())), Some("no".into()));
        assert_eq!(hooks.due(Event::Edit, a, at(183)), [0]);
        assert_eq!(hooks.finished(0, Err("no".into())), None);
        // Without a throttle, every save runs it.
        assert_eq!(hooks.due(Event::Save, a, at(184)), [1]);
        hooks.finished(1, Ok(()));
        assert_eq!(hooks.due(Event::Save, a, at(184)), [1]);
    }

    #[test]
    fn runs_a_command_with_a_timeout() {
        if cfg!(windows) {
            return;
        }
        let sh = crate::languages::which("sh").unwrap();
        let cwd = std::env::temp_dir();
        let make = |script: &str| Command {
            program: sh.clone(),
            args: vec!["-c".into(), script.into()],
            cwd: cwd.clone(),
        };
        let ok = smol::block_on(run(make("echo '  3 hrs 2 mins  '; echo more"), TIMEOUT)).unwrap();
        assert!(ok.success);
        assert_eq!(ok.first_line().as_deref(), Some("3 hrs 2 mins"));
        let failed = smol::block_on(run(make("echo bad key >&2; exit 104"), TIMEOUT)).unwrap();
        assert!(!failed.success);
        assert_eq!(failed.failure(), "exit code 104: bad key");
        let slow = smol::block_on(run(make("sleep 5"), Duration::from_millis(200)));
        assert!(slow.unwrap_err().contains("did not finish"));
    }
}
