//! A shell script that installs the language servers of some languages on
//! Linux and macOS, with the tools they need (Node, Go, pipx, …) from the
//! system's package manager: `devixar --install-script LANGUAGE…`, and Save
//! Script in the first-run setup.
//!
//! It is made from the same install commands as the Install buttons, so it
//! never knows of other servers than Devixar does.

use std::path::Path;

use crate::languages::{LanguageDef, ServerDef};

/// One server to install, for the languages that use it.
#[derive(Debug, PartialEq)]
struct Step {
    names: Vec<String>,
    command: String,
    help: String,
    ways: Vec<String>,
}

/// The server a language would install: the first that is not optional and
/// can be installed somehow.
fn server_of(language: &LanguageDef) -> Option<&ServerDef> {
    language.servers.iter().find(|s| {
        !s.optional && (!s.install.is_empty() || !s.install_help.is_empty() || s.download.is_some())
    })
}

fn steps<'a>(languages: impl IntoIterator<Item = &'a LanguageDef>) -> Vec<Step> {
    let mut steps: Vec<Step> = Vec::new();
    for language in languages {
        let Some(server) = server_of(language) else {
            continue;
        };
        let name = language.display_name().to_string();
        if let Some(step) = steps.iter_mut().find(|s| s.command == server.command) {
            if !step.names.contains(&name) {
                step.names.push(name);
            }
            continue;
        }
        let mut ways = server.install.clone();
        if server
            .download
            .as_ref()
            .is_some_and(|d| d.url_here().is_some())
        {
            ways.push(format!("\"$DEVIXAR\" --install-server {}", server.command));
        }
        steps.push(Step {
            names: vec![name],
            command: server.command.clone(),
            help: server.install_help.clone(),
            ways,
        });
    }
    steps
}

/// `text` as one shell word.
fn quote(text: &str) -> String {
    format!("'{}'", text.replace('\'', r"'\''"))
}

/// The script for `languages`; `exe` is Devixar, for the servers it
/// downloads itself.
pub fn script<'a>(languages: impl IntoIterator<Item = &'a LanguageDef>, exe: &Path) -> String {
    let steps = steps(languages);
    let names: Vec<&str> = steps
        .iter()
        .flat_map(|s| s.names.iter().map(String::as_str))
        .collect();
    let mut out = String::new();
    out.push_str(
        &HEAD
            .replace("{languages}", &names.join(", "))
            .replace("{version}", env!("CARGO_PKG_VERSION")),
    );
    out.push_str(&format!("DEVIXAR={}\n\n", quote(&exe.to_string_lossy())));
    out.push_str(BODY);
    out.push('\n');
    for step in &steps {
        let mut line = format!(
            "server {} {} {}",
            quote(&step.names.join(", ")),
            quote(&step.command),
            quote(&step.help)
        );
        for way in &step.ways {
            line.push(' ');
            line.push_str(&quote(way));
        }
        out.push_str(&line);
        out.push('\n');
    }
    out.push_str(TAIL);
    out
}

/// The languages to install for on the command line: ids or names, any
/// case; none means every language with a server.
pub fn pick<'a>(
    all: &'a [std::sync::Arc<LanguageDef>],
    wanted: &[String],
) -> Result<Vec<&'a LanguageDef>, String> {
    let with_server = || all.iter().filter(|l| server_of(l).is_some());
    if wanted.is_empty() {
        return Ok(with_server().map(|l| l.as_ref()).collect());
    }
    let mut picked = Vec::new();
    for want in wanted {
        let want = want.to_lowercase();
        let found = with_server()
            .find(|l| l.id.to_lowercase() == want || l.display_name().to_lowercase() == want);
        match found {
            Some(language) => picked.push(language.as_ref()),
            None => {
                let ids: Vec<&str> = with_server().map(|l| l.id.as_str()).collect();
                return Err(format!("no language {want}; one of: {}", ids.join(" ")));
            }
        }
    }
    Ok(picked)
}

const HEAD: &str = r#"#!/bin/sh
# Installs the language servers Devixar uses for: {languages}.
# Linux and macOS. Made by Devixar {version} (devixar --install-script).
#
# Run it in a terminal: sh THIS-FILE
# It asks for your password only to install system packages (Node, Go,
# pipx, …), with brew, dnf, apt, pacman or zypper. A step that fails is
# listed at the end; the others still run.

"#;

const BODY: &str = r#"PATH="$HOME/.local/bin:$HOME/.cargo/bin:$HOME/go/bin:$PATH"
export PATH
installed=""
failed=""
by_hand=""

have() { command -v "$1" >/dev/null 2>&1; }

# The program a way runs: its first word, after sudo.
program() {
    eval "set -- $1"
    if [ "$1" = sudo ]; then echo "$2"; else echo "$1"; fi
}

pm=""
if [ "$(uname -s)" = Darwin ]; then
    if have brew; then pm=brew; fi
else
    for p in dnf apt-get pacman zypper; do
        if have "$p"; then pm=$p; break; fi
    done
fi
apt_updated=""

# package BREW DNF APT PACMAN ZYPPER: a system package, "-" for none.
package() {
    case $pm in
        brew) name=$1 ;;
        dnf) name=$2 ;;
        apt-get) name=$3 ;;
        pacman) name=$4 ;;
        zypper) name=$5 ;;
        *) return 1 ;;
    esac
    [ "$name" = - ] && return 1
    echo "==> Installing $name with $pm"
    case $pm in
        brew) brew install $name ;;
        dnf) sudo dnf install -y $name ;;
        apt-get)
            if [ -z "$apt_updated" ]; then sudo apt-get update && apt_updated=1; fi
            sudo apt-get install -y $name ;;
        pacman) sudo pacman -S --needed --noconfirm $name ;;
        zypper) sudo zypper --non-interactive install $name ;;
    esac
}

# need PROGRAM: installs the tool that has it, when a package does.
need() {
    have "$1" && return 0
    case $1 in
        npm) package node "nodejs npm" "nodejs npm" "nodejs npm" "nodejs-default npm-default" ;;
        go) package go golang golang-go go go ;;
        pipx) package pipx pipx pipx python-pipx python3-pipx ;;
        gem) package ruby ruby ruby-full ruby ruby ;;
        composer) package composer composer composer composer php-composer2 ;;
        rustup|cargo)
            have rustup || have rustup-init || package rustup rustup rustup rustup rustup
            if have rustup-init && ! have cargo; then
                rustup-init -y --no-modify-path
            elif have rustup && ! have cargo; then
                rustup default stable
            fi ;;
        *) return 1 ;;
    esac
    have "$1"
}

# run NAME WAY: runs an install command.
run() {
    way=$2
    case $way in
        "npm install -g "*)
            # The system's Node keeps global packages where only root
            # writes: then into ~/.local, whose bin Devixar looks in.
            prefix=$(npm config get prefix 2>/dev/null)
            if [ ! -w "$prefix/lib/node_modules" ] && [ ! -w "$prefix" ]; then
                way="$way --prefix \"\$HOME/.local\""
            fi ;;
    esac
    echo "==> $1: $way"
    if eval "$way"; then
        installed="$installed, $1"
    else
        failed="$failed, $1"
    fi
}

# server NAME COMMAND HELP WAY…: installs COMMAND with the first way whose
# program is here, else the first whose program can be installed.
server() {
    name=$1
    command=$2
    help=$3
    shift 3
    if have "$command"; then
        echo "==> $name: $command is installed"
        return
    fi
    for way in "$@"; do
        if have "$(program "$way")"; then run "$name" "$way"; return; fi
    done
    for way in "$@"; do
        if need "$(program "$way")"; then run "$name" "$way"; return; fi
    done
    by_hand="$by_hand
  $name: $command${help:+, $help}"
}
"#;

const TAIL: &str = r#"
echo
[ -n "$installed" ] && echo "Installed: ${installed#, }"
[ -n "$failed" ] && echo "Failed: ${failed#, } (see above)"
[ -n "$by_hand" ] && echo "To install by hand:$by_hand"
echo "Devixar starts a server when you open a file of its language."
[ -z "$failed" ]
"#;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::languages::Languages;

    fn languages(ids: &[&str]) -> Vec<std::sync::Arc<LanguageDef>> {
        let all = Languages::builtin();
        ids.iter()
            .map(|id| all.get(id).unwrap_or_else(|| panic!("{id}")).clone())
            .collect()
    }

    #[test]
    fn one_step_per_server() {
        let picked = languages(&["css", "html", "rust", "markdown"]);
        let found = steps(picked.iter().map(|l| l.as_ref()));
        let commands: Vec<&str> = found.iter().map(|s| s.command.as_str()).collect();
        assert_eq!(
            commands,
            [
                "vscode-css-language-server",
                "vscode-html-language-server",
                "rust-analyzer",
                "marksman"
            ]
        );
        assert_eq!(found[2].ways, ["rustup component add rust-analyzer"]);
        // marksman: brew, and Devixar's own download where there is one.
        assert_eq!(found[3].ways[0], "brew install marksman");
        assert_eq!(
            found[3].ways.get(1).map(String::as_str),
            Some("\"$DEVIXAR\" --install-server marksman")
        );
        let shared = steps(
            languages(&["javascript", "typescript"])
                .iter()
                .map(|l| l.as_ref()),
        );
        assert_eq!(shared.len(), 1);
        assert_eq!(shared[0].names.len(), 2);
    }

    #[test]
    fn picks_by_id_or_name() {
        let all = Languages::builtin().all().to_vec();
        let picked = pick(&all, &["RUST".into(), "Python".into()]).unwrap();
        assert_eq!(
            picked.iter().map(|l| l.id.as_str()).collect::<Vec<_>>(),
            ["rust", "python"]
        );
        assert!(pick(&all, &["cobol".into()]).unwrap_err().contains("rust"));
        assert!(pick(&all, &[]).unwrap().len() > 20);
    }

    #[test]
    fn quotes_words() {
        assert_eq!(quote("it's"), r"'it'\''s'");
    }

    /// Runs the script with stand-ins for the tools, and no package manager.
    #[cfg(unix)]
    #[test]
    fn the_script_installs_with_what_is_there() {
        use std::os::unix::fs::PermissionsExt as _;
        let dir =
            std::env::temp_dir().join(format!("devixar-install-script-{}", std::process::id()));
        _ = std::fs::remove_dir_all(&dir);
        let bin = dir.join("bin");
        let home = dir.join("home");
        std::fs::create_dir_all(&bin).unwrap();
        std::fs::create_dir_all(&home).unwrap();
        let log = dir.join("log");
        let stub = |name: &str, body: &str| {
            let path = bin.join(name);
            std::fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        };
        let log_line = format!("echo \"${{0##*/}} $*\" >> '{}'", log.display());
        stub("uname", "echo Linux");
        // npm whose global prefix is not writable.
        stub(
            "npm",
            &format!("[ \"$1\" = config ] && {{ echo /nonexistent; exit 0; }}\n{log_line}"),
        );
        stub("rustup", &format!("{log_line}\nexit 1"));
        stub("devixar", &log_line);
        let picked = languages(&["bash", "rust", "markdown", "swift"]);
        let text = script(picked.iter().map(|l| l.as_ref()), &bin.join("devixar"));
        let file = dir.join("install.sh");
        std::fs::write(&file, &text).unwrap();
        let output = std::process::Command::new("/bin/sh")
            .arg(&file)
            .env_clear()
            .env("PATH", &bin)
            .env("HOME", &home)
            .output()
            .unwrap();
        let out = String::from_utf8_lossy(&output.stdout);
        assert!(!output.status.success(), "rust-analyzer failed: {out}");
        let ran = std::fs::read_to_string(&log).unwrap();
        let home = home.display();
        assert!(
            ran.contains(&format!(
                "npm install -g bash-language-server --prefix {home}/.local"
            )),
            "{ran}"
        );
        assert!(ran.contains("rustup component add rust-analyzer"), "{ran}");
        if cfg!(target_os = "linux") && cfg!(any(target_arch = "x86_64", target_arch = "aarch64")) {
            assert!(ran.contains("devixar --install-server marksman"), "{ran}");
        }
        assert!(out.contains("Installed: Shell, Markdown"), "{out}");
        assert!(out.contains("Failed: Rust"), "{out}");
        assert!(
            out.contains("Swift: sourcekit-lsp, comes with the Swift toolchain"),
            "{out}"
        );
        _ = std::fs::remove_dir_all(&dir);
    }
}
