//! What differs between Linux, macOS and Windows: opening files and links,
//! and the default shell.

use std::ffi::OsStr;
use std::process::Command;

/// Opens a file, folder or URL with the desktop's default application.
pub fn open(target: impl AsRef<OsStr>) {
    let target = target.as_ref();
    let result = if cfg!(target_os = "macos") {
        Command::new("open").arg(target).spawn()
    } else if cfg!(windows) {
        // `start` is a cmd builtin; its first quoted argument is a title.
        Command::new("cmd")
            .args([OsStr::new("/C"), OsStr::new("start"), OsStr::new("")])
            .arg(target)
            .spawn()
    } else {
        Command::new("xdg-open").arg(target).spawn()
    };
    if let Err(err) = result {
        log::warn!("could not open {}: {err}", target.to_string_lossy());
    }
}

/// The command that opens a URL, for a terminal task.
pub fn open_command() -> &'static str {
    if cfg!(target_os = "macos") {
        "open"
    } else if cfg!(windows) {
        "start \"\""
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

/// The user's shell: `$SHELL`, else bash; PowerShell on Windows.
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
        .unwrap_or_else(|| "/bin/bash".to_string())
}

#[cfg(test)]
mod tests {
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
