//! What differs between Linux, macOS and Windows: the command that opens a
//! link from a task, the default shell, and on macOS the environment apps
//! start with. Files, folders and links themselves are opened through GPUI
//! (`cx.open_url`, `cx.open_with_system`), which hands them to the system
//! without a shell in between.

#[cfg(unix)]
use std::process::Command;
#[cfg(unix)]
use std::time::Duration;

/// A program started in the background opens no console window on Windows.
#[cfg(windows)]
pub fn no_console_window(command: &mut std::process::Command) {
    use std::os::windows::process::CommandExt as _;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    command.creation_flags(CREATE_NO_WINDOW);
}

#[cfg(not(windows))]
pub fn no_console_window(_: &mut std::process::Command) {}

/// The command that opens a URL, for a terminal task.
pub fn open_command() -> &'static str {
    if cfg!(target_os = "macos") {
        "open"
    } else if cfg!(windows) {
        // Tasks run in PowerShell, where `start` is Start-Process: it takes
        // the address itself, and no window title before it as cmd's does.
        "start"
    } else {
        "xdg-open"
    }
}

/// A program and its arguments as one command line for the task shell:
/// POSIX quoting, or PowerShell's call operator on Windows.
pub fn command_line(program: &str, args: &[&str]) -> String {
    let quote = |word: &str| -> String {
        if cfg!(windows) {
            format!("'{}'", word.replace('\'', "''"))
        } else if !word.is_empty()
            && word
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || "-_./=:@+%,".contains(c))
        {
            word.to_string()
        } else {
            format!("'{}'", word.replace('\'', "'\\''"))
        }
    };
    let mut line = if cfg!(windows) {
        format!("& {}", quote(program))
    } else {
        quote(program)
    };
    for arg in args {
        line.push(' ');
        line.push_str(&quote(arg));
    }
    line
}

/// Splits a command line on spaces, keeping quoted parts together.
pub fn split_words(line: &str) -> Vec<String> {
    let mut words = Vec::new();
    let mut word = String::new();
    let mut quote = None;
    let mut has_word = false;
    for ch in line.chars() {
        match (quote, ch) {
            (Some(q), c) if c == q => quote = None,
            (Some(_), c) => word.push(c),
            (None, '"' | '\'') => {
                quote = Some(ch);
                has_word = true;
            }
            (None, c) if c.is_whitespace() => {
                if has_word || !word.is_empty() {
                    words.push(std::mem::take(&mut word));
                    has_word = false;
                }
            }
            (None, c) => word.push(c),
        }
    }
    if has_word || !word.is_empty() {
        words.push(word);
    }
    words
}

/// The user's shell: `$SHELL`, else the one their account names, else zsh
/// on macOS and bash elsewhere; PowerShell on Windows.
pub fn default_shell() -> String {
    if cfg!(windows) {
        return if crate::languages::which("pwsh").is_some() {
            "pwsh.exe".into()
        } else {
            "powershell.exe".into()
        };
    }
    std::env::var("SHELL")
        .ok()
        .filter(|s| !s.is_empty())
        .or_else(account_shell)
        .unwrap_or_else(|| {
            if cfg!(target_os = "macos") {
                "/bin/zsh".into()
            } else {
                "/bin/bash".into()
            }
        })
}

#[cfg(unix)]
fn account_shell() -> Option<String> {
    // SAFETY: getpwuid returns null or a record in static storage, read at
    // once (a call elsewhere could reuse it; Devixar makes none).
    unsafe {
        let record = libc::getpwuid(libc::getuid());
        if record.is_null() || (*record).pw_shell.is_null() {
            return None;
        }
        let shell = std::ffi::CStr::from_ptr((*record).pw_shell).to_str().ok()?;
        (!shell.is_empty()).then(|| shell.to_string())
    }
}

#[cfg(not(unix))]
fn account_shell() -> Option<String> {
    None
}

/// What starts the user's shell as a login shell where terminals do that:
/// on macOS (Terminal and iTerm2 do), so `~/.zprofile` runs, where
/// Homebrew puts its folder on PATH.
#[cfg(unix)]
pub fn login_shell_args() -> &'static [&'static str] {
    if cfg!(target_os = "macos") {
        &["-l"]
    } else {
        &[]
    }
}

/// macOS starts apps from Finder and the Dock with a bare environment
/// (PATH is `/usr/bin:/bin:/usr/sbin:/sbin`), so Homebrew's, nvm's and
/// other tools are missing for language servers, tasks, terminals and the
/// Containers window. This takes the environment a login shell sets up, as
/// a terminal has it. Not when started from a terminal, whose environment
/// is the user's already. Call before any other thread starts.
pub fn load_login_environment() {
    #[cfg(target_os = "macos")]
    {
        use std::io::IsTerminal as _;
        if std::io::stdin().is_terminal() || std::io::stdout().is_terminal() {
            return;
        }
        let Some(vars) = login_environment(&default_shell(), Duration::from_secs(5)) else {
            log::warn!(
                "could not read the login shell's environment: tools outside /usr/bin may not be found"
            );
            return;
        };
        for (name, value) in vars {
            if !SKIPPED_VARIABLES.contains(&name.as_str()) {
                // SAFETY: at the start of `main`, before other threads; the
                // one `login_environment` may leave reads a pipe only.
                unsafe { std::env::set_var(name, value) };
            }
        }
    }
}

/// The shell's own, which say nothing about the user's environment.
#[cfg(unix)]
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
const SKIPPED_VARIABLES: &[&str] = &["PWD", "OLDPWD", "SHLVL", "_", "TERM"];

/// The environment `shell` sets up as an interactive login shell, as in a
/// terminal: `~/.zprofile` and `~/.zshrc` for zsh. `None` when it fails or
/// takes longer than `timeout`.
#[cfg(unix)]
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn login_environment(shell: &str, timeout: Duration) -> Option<Vec<(String, String)>> {
    use std::io::Read as _;
    use std::process::Stdio;
    use std::time::Instant;

    const MARK: &str = "__devixar_environment__";
    let mut child = Command::new(shell)
        .args([
            "-l",
            "-i",
            "-c",
            &format!("printf %s {MARK}; /usr/bin/env -0"),
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .current_dir(dirs::home_dir().unwrap_or_else(|| "/".into()))
        .spawn()
        .ok()?;
    let mut stdout = child.stdout.take()?;
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut buffer = [0u8; 8192];
        while let Ok(n) = stdout.read(&mut buffer) {
            if n == 0 || tx.send(buffer[..n].to_vec()).is_err() {
                break;
            }
        }
    });
    let deadline = Instant::now() + timeout;
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) if Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(20));
            }
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    }
    // The output is in the pipe now. Something the shell's files started in
    // the background may hold the pipe open, so don't wait for its end.
    let mut out = Vec::new();
    let settle = Instant::now() + Duration::from_millis(300);
    while let Ok(chunk) = rx.recv_timeout(settle.saturating_duration_since(Instant::now())) {
        out.extend(chunk);
    }
    parse_environment(&out, MARK)
}

/// `env -0`'s output after the last `mark` (the shell's files may print
/// before it); `None` without a PATH among it.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn parse_environment(out: &[u8], mark: &str) -> Option<Vec<(String, String)>> {
    let start = out
        .windows(mark.len())
        .rposition(|w| w == mark.as_bytes())?
        + mark.len();
    let vars: Vec<(String, String)> = out[start..]
        .split(|&b| b == 0)
        .filter_map(|entry| {
            let entry = std::str::from_utf8(entry).ok()?;
            let (name, value) = entry.split_once('=')?;
            (!name.is_empty() && !name.contains(char::is_whitespace))
                .then(|| (name.to_string(), value.to_string()))
        })
        .collect();
    vars.iter().any(|(name, _)| name == "PATH").then_some(vars)
}

#[cfg(test)]
mod tests {
    #[test]
    fn reads_the_environment_after_the_mark() {
        let out = b"Welcome to fish!\n__mark__PATH=/opt/homebrew/bin:/usr/bin\0HOME=/Users/ana\0NOTE=two\nlines\0";
        let vars = super::parse_environment(out, "__mark__").unwrap();
        assert_eq!(
            vars,
            [
                ("PATH".to_string(), "/opt/homebrew/bin:/usr/bin".to_string()),
                ("HOME".to_string(), "/Users/ana".to_string()),
                ("NOTE".to_string(), "two\nlines".to_string()),
            ]
        );
        // No mark, or nothing that looks like an environment.
        assert!(super::parse_environment(b"PATH=/usr/bin\0", "__mark__").is_none());
        assert!(super::parse_environment(b"__mark__oops", "__mark__").is_none());
    }

    #[cfg(unix)]
    #[test]
    fn reads_a_login_shells_environment() {
        let vars = super::login_environment("/bin/sh", std::time::Duration::from_secs(20))
            .expect("sh's environment");
        assert!(
            vars.iter()
                .any(|(name, value)| name == "PATH" && !value.is_empty())
        );
    }

    #[cfg(unix)]
    #[test]
    fn command_lines_quote_what_the_shell_would_split() {
        assert_eq!(
            super::command_line("/usr/bin/devixar", &["--install-server", "marksman"]),
            "/usr/bin/devixar --install-server marksman"
        );
        assert_eq!(
            super::command_line("/home/a b/devixar", &["it's"]),
            "'/home/a b/devixar' 'it'\\''s'"
        );
    }
}
