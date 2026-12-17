//! The sandbox Devixar Agent's commands run in, after Claude Code's: a
//! command may read the computer but not the secrets listed in
//! `deny_read`, write only the project folder, the temporary folder and
//! `allow_write`, not the project's own settings and Git hooks
//! (`deny_write`), and reach the network only with `network`, and with
//! `allowed_domains` only those hosts (through [`proxy`]).
//!
//! On Linux it is bubblewrap (`bwrap`, which Flatpak installs); on macOS
//! the system's `sandbox-exec` with a profile made from the settings.
//! Windows has none: commands run as they are, asking first. The same
//! lists also hold for the agent's own read_file, edit_file and write_file.
//!
//! ```toml
//! [sandbox]
//! enabled = true             # commands run in the sandbox where it can be had
//! auto_allow = false         # sandboxed commands run without asking (in Ask mode)
//! allow_unsandboxed = true   # the agent may ask to run a command outside it
//! excluded_commands = ["docker", "podman"]   # always outside it, asking
//! denied_commands = ["ssh", "scp", "git push"]   # never run, in it or outside
//! network = true             # false: no network inside it
//! allowed_domains = ["github.com", "*.npmjs.org"]   # only these; empty: any
//! allow_session_sockets = false   # true: D-Bus, ssh-agent, Wayland… reachable
//! allow_write = ["~/.cache/", "~/.npm/", "~/.npmrc"]   # `/`: a folder, made when missing
//! deny_read = ["~/.ssh", "~/.aws", "~/.gnupg"]
//! deny_write = [".devixar", ".git/hooks", ".git/config"]   # in the project
//! ```

pub mod proxy;

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, OnceLock};

use serde::{Deserialize, Serialize};

/// `[sandbox]` of settings.toml.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(default)]
pub struct SandboxSettings {
    /// Commands run in the sandbox, where it can be had.
    pub enabled: bool,
    /// A command that runs in the sandbox is not asked about first (in Ask
    /// mode): the sandbox is the guard. Claude Code's
    /// `autoAllowBashIfSandboxed`.
    pub auto_allow: bool,
    /// The agent may ask to run a command outside the sandbox, when the
    /// sandbox stopped it (Claude Code's `allowUnsandboxedCommands`).
    pub allow_unsandboxed: bool,
    /// Programs that always run outside it, asking first: ones that need
    /// what it takes away, such as docker's socket.
    pub excluded_commands: Vec<String>,
    /// Commands never run, in the sandbox or outside it, sandbox on or off:
    /// a program (`ssh`), or a program and words that follow it
    /// (`git push`), or a pattern with `*` (`docker run *`). Claude Code's
    /// `permissions.deny` with `Bash(…)`; see [`denied`].
    pub denied_commands: Vec<String>,
    /// Commands that run without asking, in the sandbox or outside it
    /// (excluded ones too), written as `denied_commands` are: each command
    /// of a line must be one. Claude Code's `permissions.allow` with
    /// `Bash(…)`.
    pub allowed_commands: Vec<String>,
    /// Network inside it.
    pub network: bool,
    /// With `network`, the only hosts it reaches, through Devixar's proxy:
    /// `example.com` that host, `*.example.com` its subdomains. Empty: any.
    /// Claude Code's `allowedDomains`.
    pub allowed_domains: Vec<String>,
    /// The desktop session's sockets reachable from it: on Linux the
    /// runtime folder (`/run/user/UID`: the D-Bus session bus, through
    /// which `systemd-run --user` runs anything outside, the keyring,
    /// ssh-agent, gpg-agent, Wayland, podman) and X11's. Off, it has none
    /// of them, and their variables are unset.
    pub allow_session_sockets: bool,
    /// Folders it may write besides the project and the temporary folder:
    /// `~/` is home, others are in the project.
    pub allow_write: Vec<String>,
    /// Files and folders it may not read, nor the agent with read_file.
    /// An entry may be a pattern (`**/.env`, `*.pem`): see [`file_rule`].
    pub deny_read: Vec<String>,
    /// Files and folders it may not write, nor the agent with edit_file
    /// and write_file: in the project unless absolute or `~/`, patterns
    /// too.
    pub deny_write: Vec<String>,
}

impl Default for SandboxSettings {
    fn default() -> Self {
        let strings = |list: &[&str]| list.iter().map(|s| s.to_string()).collect();
        Self {
            enabled: true,
            auto_allow: false,
            allow_unsandboxed: true,
            excluded_commands: strings(&["docker", "podman"]),
            denied_commands: Vec::new(),
            allowed_commands: Vec::new(),
            network: true,
            allowed_domains: Vec::new(),
            allow_session_sockets: false,
            // Package managers' caches, so builds and installs work.
            // Folders (a `/` at the end): made when missing, so the first
            // install can fill them.
            allow_write: strings(&[
                "~/.cache/",
                "~/.cargo/registry/",
                "~/.cargo/git/",
                "~/.npm/",
                "~/.bun/install/cache/",
                "~/go/pkg/",
                "~/.m2/repository/",
                "~/.gradle/caches/",
                "~/Library/Caches/",
            ]),
            deny_read: strings(&[
                "~/.ssh",
                "~/.gnupg",
                "~/.aws",
                "~/.azure",
                "~/.config/gcloud",
                "~/.kube",
                "~/.docker/config.json",
                "~/.netrc",
                "~/.pgpass",
                "~/.local/share/keyrings",
                "~/.password-store",
            ]),
            deny_write: strings(&[".devixar", ".git/hooks", ".git/config", ".vscode", ".idea"]),
        }
    }
}

/// How the sandbox is made here.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Backend {
    Bubblewrap(PathBuf),
    SandboxExec,
}

/// The sandbox for one project folder.
#[derive(Clone, Debug)]
pub struct Sandbox {
    pub settings: SandboxSettings,
    root: PathBuf,
    /// None: none can be had here (the reason in `missing`).
    backend: Option<Backend>,
    missing: Option<String>,
    /// The network filter, with `allowed_domains`.
    proxy: Option<Arc<proxy::Proxy>>,
    /// What runs a command behind the filter in a Linux sandbox: Devixar
    /// with [`NET_ARG`], then the proxy's socket and the command.
    #[cfg_attr(not(unix), allow(dead_code))]
    bridge: Vec<OsString>,
    /// The empty folders bubblewrap made to hold a missing protected path
    /// read-only; [`Self::tidy`] removes them once the command ended.
    placeholders: Arc<std::sync::Mutex<Vec<PathBuf>>>,
    /// The patterns of `deny_read` and of `deny_write`, for the agent's
    /// own tools: they hold for files made later too.
    read_patterns: globset::GlobSet,
    write_patterns: globset::GlobSet,
}

/// The system's services that look names up for programs (systemd-resolved,
/// also over the system bus, nscd, avahi for mDNS): out of a sandbox
/// without network, as their lookups go out of it.
const NAME_SERVICES: [&str; 4] = [
    "/run/systemd/resolve",
    "/run/dbus",
    "/run/nscd",
    "/run/avahi-daemon",
];

/// The variables naming the desktop session's sockets.
const SESSION_VARIABLES: [&str; 6] = [
    "DBUS_SESSION_BUS_ADDRESS",
    "SSH_AUTH_SOCK",
    "GPG_AGENT_INFO",
    "DISPLAY",
    "WAYLAND_DISPLAY",
    "XAUTHORITY",
];

/// `devixar --sandbox-net SOCKET PROGRAM ARGS…`: inside a Linux sandbox,
/// run the program with the network filter's port (see [`proxy::bridge`]).
pub const NET_ARG: &str = "--sandbox-net";

impl Sandbox {
    /// The sandbox of `settings` for the project in `root`: tried once, so
    /// a system that cannot have it (no bubblewrap, no user namespaces) is
    /// known before a command fails in it.
    pub fn new(settings: &SandboxSettings, root: &Path) -> Self {
        Self::with_bridge(settings, root, vec![helper().into(), NET_ARG.into()])
    }

    fn with_bridge(settings: &SandboxSettings, root: &Path, bridge: Vec<OsString>) -> Self {
        let root = std::fs::canonicalize(root).unwrap_or_else(|_| root.to_path_buf());
        let patterns = |entries: &[String]| {
            let mut set = globset::GlobSetBuilder::new();
            for entry in entries
                .iter()
                .map(|e| file_rule(e))
                .filter(|e| is_pattern(e))
            {
                match glob(&pattern_in(&root, &entry).glob) {
                    Ok(glob) => _ = set.add(glob),
                    Err(err) => log::warn!("[sandbox] {entry}: {err}"),
                }
            }
            set.build().unwrap_or_default()
        };
        let mut sandbox = Self {
            settings: settings.clone(),
            read_patterns: patterns(&settings.deny_read),
            write_patterns: patterns(&settings.deny_write),
            root,
            backend: None,
            missing: None,
            proxy: None,
            bridge,
            placeholders: Arc::default(),
        };
        if !settings.enabled {
            return sandbox;
        }
        match available() {
            Ok(backend) => {
                if settings.network && !settings.allowed_domains.is_empty() {
                    let socket = matches!(backend, Backend::Bubblewrap(_));
                    match proxy::Proxy::start(proxy::Rules::new(&settings.allowed_domains), socket)
                    {
                        Ok(proxy) => sandbox.proxy = Some(Arc::new(proxy)),
                        Err(err) => {
                            sandbox.missing =
                                Some(format!("the network filter does not start: {err}"));
                            return sandbox;
                        }
                    }
                }
                sandbox.backend = Some(backend.clone());
                // A profile of this sandbox's own, tried: a mistake in it
                // shows here, not as every command failing.
                let mut probe = sandbox.command("true");
                probe
                    .stdin(std::process::Stdio::null())
                    .stdout(std::process::Stdio::null())
                    .stderr(std::process::Stdio::null());
                let started = probe.status().is_ok_and(|s| s.success());
                sandbox.tidy();
                if !started {
                    sandbox.backend = None;
                    sandbox.missing = Some("the sandbox does not start with these settings".into());
                }
            }
            Err(why) => sandbox.missing = Some(why),
        }
        sandbox
    }

    /// Commands run in it.
    pub fn active(&self) -> bool {
        self.backend.is_some()
    }

    /// The hosts the network filter refused since the last call.
    pub fn take_blocked(&self) -> Vec<String> {
        self.proxy
            .as_ref()
            .map(|p| p.take_blocked())
            .unwrap_or_default()
    }

    /// Why it is on but not active.
    pub fn missing(&self) -> Option<&str> {
        self.missing.as_deref()
    }

    /// Whether `command` runs outside it by `excluded_commands`: one of
    /// its commands (`cd x && docker compose up`) is one of them.
    pub fn excluded(&self, command: &str) -> bool {
        simple_commands(command).iter().any(|views| {
            views.last().is_some_and(|(program, after)| {
                self.settings
                    .excluded_commands
                    .iter()
                    .any(|e| entry_matches(e, program, after))
            })
        })
    }

    /// The shell running `command` in it, in the project folder.
    pub fn command(&self, command: &str) -> Command {
        let address = self.proxy.as_ref().map(|p| &p.address);
        match &self.backend {
            Some(Backend::Bubblewrap(bwrap)) => {
                self.make_allowed_folders();
                self.placeholders
                    .lock()
                    .unwrap()
                    .extend(self.missing_protected());
                let mut c = Command::new(bwrap);
                c.args(self.bwrap_args()).arg("--");
                #[cfg(unix)]
                if let Some(proxy::Address::Socket(socket)) = address {
                    c.args(&self.bridge)
                        .arg(socket)
                        .envs(proxy::env(proxy::PORT));
                }
                c.args(["sh", "-c", command]);
                self.without_session(&mut c);
                c
            }
            Some(Backend::SandboxExec) => {
                let mut c = Command::new("/usr/bin/sandbox-exec");
                c.args(["-p", &self.profile(), "sh", "-c", command]);
                if let Some(proxy::Address::Port(port)) = address {
                    c.envs(proxy::env(*port));
                }
                self.without_session(&mut c);
                c
            }
            None => {
                let mut c = Command::new("sh");
                c.args(["-c", command]);
                c
            }
        }
    }

    /// Without `allow_session_sockets`, the variables naming the session's
    /// sockets unset (on macOS, where the sockets stay, the only guard).
    fn without_session(&self, command: &mut Command) {
        if self.settings.allow_session_sockets {
            return;
        }
        for name in SESSION_VARIABLES {
            command.env_remove(name);
        }
    }

    /// Whether the agent may not read `path` (absolute). The lists hold
    /// for its own tools with the sandbox off too, like denied_commands:
    /// the switch says where commands run.
    pub fn read_denied(&self, path: &Path) -> bool {
        self.named(&self.settings.deny_read)
            .iter()
            .any(|p| inside(path, p))
            || matched(&self.read_patterns, path)
    }

    /// Whether the agent may not write `path` (absolute).
    pub fn write_denied(&self, path: &Path) -> bool {
        self.read_denied(path)
            || self
                .named(&self.settings.deny_write)
                .iter()
                .any(|p| inside(path, p))
            || matched(&self.write_patterns, path)
    }

    /// What it allows, for the model and the chat's welcome card.
    pub fn describe(&self) -> String {
        let mut writes = vec![
            "the project folder".to_string(),
            "the temporary folder".to_string(),
        ];
        let missing = self.missing_folders();
        writes.extend(
            self.settings
                .allow_write
                .iter()
                .filter(|e| {
                    let path = self.path(e);
                    path.exists() || missing.contains(&path)
                })
                .map(|e| e.trim_end_matches('/').to_string()),
        );
        format!(
            "they can write only to {}; {}; {} stay read-only{}",
            writes.join(", "),
            match (self.settings.network, &self.proxy) {
                (false, _) => "there is no network".to_string(),
                (true, None) => "the network is reachable".to_string(),
                (true, Some(_)) => format!(
                    "the network reaches only {} (through a proxy in HTTP_PROXY, HTTPS_PROXY and \
                     ALL_PROXY; other hosts are refused)",
                    self.settings.allowed_domains.join(", ")
                ),
            },
            self.settings.deny_write.join(", "),
            if self.settings.allow_session_sockets {
                ""
            } else {
                "; the desktop session's sockets (D-Bus, ssh-agent, gpg-agent, the keyring) are \
                 out of reach"
            },
        )
    }

    /// An entry of a list as a path: `~/` home, absolute as it is, others
    /// in the project.
    fn path(&self, entry: &str) -> PathBuf {
        // `~/.npm/` names a folder; the path is the same without the `/`.
        let entry = match entry.trim_end_matches('/') {
            "" => "/",
            trimmed => trimmed,
        };
        if let Some(rest) = entry.strip_prefix("~/") {
            return dirs::home_dir().unwrap_or_default().join(rest);
        }
        let path = Path::new(entry);
        if path.is_absolute() {
            path.to_path_buf()
        } else {
            self.root.join(path)
        }
    }

    /// The folders of `allow_write` (ending in `/`) that are not there yet
    /// but whose parent is: bubblewrap makes writable only what exists, so
    /// `~/.npm/` is made before the first `npm install` needs it. A parent
    /// is not made: `~/go/pkg/` waits for `~/go`.
    fn missing_folders(&self) -> Vec<PathBuf> {
        self.settings
            .allow_write
            .iter()
            .filter(|e| e.len() > 1 && e.ends_with('/'))
            .map(|e| self.path(e))
            .filter(|p| !p.exists() && p.parent().is_some_and(Path::is_dir))
            .collect()
    }

    /// The protected paths not there yet, in a folder a command may write
    /// to: bubblewrap holds them with an empty read-only folder, so a
    /// command cannot make `.devixar/tasks.toml` in a project that had no
    /// `.devixar`. Not where the parent is missing too (`.git/hooks`
    /// without `.git`): that would make the parent.
    fn missing_protected(&self) -> Vec<PathBuf> {
        let writable: Vec<PathBuf> = [
            self.root.clone(),
            PathBuf::from("/tmp"),
            std::env::temp_dir(),
        ]
        .into_iter()
        .chain(self.paths(&self.settings.allow_write))
        .collect();
        self.named(&self.settings.deny_write)
            .into_iter()
            .filter(|p| !p.exists() && !p.is_symlink())
            .filter(|p| {
                p.parent().is_some_and(|parent| {
                    parent.is_dir() && writable.iter().any(|w| inside(parent, w))
                })
            })
            .collect()
    }

    /// Removes the empty folders that held missing protected paths, after
    /// a command: only empty ones, so nothing made meanwhile is lost.
    pub fn tidy(&self) {
        for path in std::mem::take(&mut *self.placeholders.lock().unwrap()) {
            _ = std::fs::remove_dir(&path);
        }
    }

    fn make_allowed_folders(&self) {
        for path in self.missing_folders() {
            if let Err(err) = std::fs::create_dir(&path) {
                log::warn!("{}: {err}", path.display());
            }
        }
    }

    /// The entries as paths, symbolic links resolved where they exist, and
    /// for a pattern the files and folders it matches now: looked for
    /// before each command, in every folder below the pattern's first
    /// wildcard but `.git` and `node_modules`.
    fn paths(&self, entries: &[String]) -> Vec<PathBuf> {
        let mut out = Vec::new();
        let mut patterns = Vec::new();
        for entry in entries.iter().map(|e| file_rule(e)) {
            if is_pattern(&entry) {
                patterns.push(entry);
            } else {
                let path = self.path(&entry);
                out.push(std::fs::canonicalize(&path).unwrap_or(path));
            }
        }
        out.extend(self.matching(&patterns));
        out
    }

    /// The entries that name a path, not a pattern, as paths.
    fn named(&self, entries: &[String]) -> Vec<PathBuf> {
        entries
            .iter()
            .map(|e| file_rule(e))
            .filter(|e| !is_pattern(e))
            .map(|e| {
                let path = self.path(&e);
                std::fs::canonicalize(&path).unwrap_or(path)
            })
            .collect()
    }

    /// The files and folders the patterns `entries` match now: one walk
    /// for those below the same folder.
    fn matching(&self, entries: &[String]) -> Vec<PathBuf> {
        /// Past this many entries looked at below one folder, the rest are
        /// not.
        const MAX_SEEN: usize = 500_000;
        // By the folder before their first wildcard: their patterns, and
        // how deep below it (None: any depth).
        let mut walks: std::collections::BTreeMap<
            PathBuf,
            (globset::GlobSetBuilder, Option<usize>),
        > = Default::default();
        for entry in entries {
            let pattern = pattern_in(&self.root, entry);
            let glob = match glob(&pattern.glob) {
                Ok(glob) => glob,
                Err(err) => {
                    log::warn!("[sandbox] {entry}: {err}");
                    continue;
                }
            };
            let walk = walks
                .entry(pattern.base)
                .or_insert_with(|| (globset::GlobSetBuilder::new(), Some(0)));
            walk.0.add(glob);
            walk.1 = walk.1.zip(pattern.depth).map(|(a, b)| a.max(b));
        }
        let mut found = Vec::new();
        for (base, (set, depth)) in walks {
            let Ok(set) = set.build() else { continue };
            if !base.is_dir() {
                continue;
            }
            let mut walk = ignore::WalkBuilder::new(&base);
            walk.standard_filters(false)
                .max_depth(depth)
                .filter_entry(|e| {
                    e.depth() == 0
                        || !e.file_type().is_some_and(|t| t.is_dir())
                        || !matches!(e.file_name().to_str(), Some(".git" | "node_modules"))
                });
            for (seen, item) in walk.build().flatten().enumerate() {
                if seen >= MAX_SEEN {
                    log::warn!(
                        "[sandbox] {}: stopped looking after {MAX_SEEN} entries",
                        base.display()
                    );
                    break;
                }
                if set.is_match(item.path()) {
                    found.push(item.into_path());
                }
            }
        }
        // Not what is in a folder found already: that folder is hidden or
        // held as a whole.
        found.sort();
        let mut kept: Vec<PathBuf> = Vec::new();
        for path in found {
            if !kept.last().is_some_and(|folder| path.starts_with(folder)) {
                kept.push(path);
            }
        }
        kept
    }

    /// bubblewrap's arguments: the system read-only, the project and the
    /// allowed folders writable, the protected ones read-only again and
    /// the secrets hidden, its own processes and (with `network` off)
    /// network.
    fn bwrap_args(&self) -> Vec<String> {
        let mut args: Vec<String> = [
            "--die-with-parent",
            "--new-session",
            "--unshare-pid",
            "--ro-bind",
            "/",
            "/",
            "--dev",
            "/dev",
            "--proc",
            "/proc",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect();
        if !self.settings.network || self.proxy.is_some() {
            args.push("--unshare-net".into());
            // Names are still looked up through these sockets, outside the
            // sandbox: a lookup of `<data>.example.com` would carry data
            // out. With allowed_domains the proxy looks names up itself.
            for dir in NAME_SERVICES {
                if Path::new(dir).is_dir() {
                    args.extend(["--tmpfs".into(), dir.to_string()]);
                }
            }
        }
        // The session's sockets, hidden first so that folders bound below
        // stay reachable even inside the runtime folder.
        let hide_session = !self.settings.allow_session_sockets;
        if hide_session && let Some(dir) = runtime_dir().filter(|d| d.is_dir()) {
            args.extend(["--tmpfs".into(), dir.display().to_string()]);
        }
        let mut bind = |flag: &str, path: &Path| {
            args.push(flag.into());
            args.push(path.display().to_string());
            args.push(path.display().to_string());
        };
        let tmp = std::env::temp_dir();
        for dir in [Path::new("/tmp"), tmp.as_path()] {
            if dir.is_dir() {
                bind("--bind", dir);
            }
        }
        bind("--bind", &self.root);
        // Folders and single files.
        for path in self.paths(&self.settings.allow_write) {
            if path.exists() {
                bind("--bind", &path);
            }
        }
        for path in self.paths(&self.settings.deny_write) {
            if path.exists() {
                bind("--ro-bind", &path);
            }
        }
        for path in self.missing_protected() {
            let path = path.display().to_string();
            args.extend(["--tmpfs".into(), path.clone(), "--remount-ro".into(), path]);
        }
        // X11's sockets, in /tmp, which was bound writable above.
        if hide_session && Path::new("/tmp/.X11-unix").is_dir() {
            args.extend(["--tmpfs".into(), "/tmp/.X11-unix".into()]);
        }
        for path in self.paths(&self.settings.deny_read) {
            if path.is_dir() {
                args.extend(["--tmpfs".into(), path.display().to_string()]);
            } else if path.exists() {
                args.extend([
                    "--ro-bind".into(),
                    "/dev/null".into(),
                    path.display().to_string(),
                ]);
            }
        }
        // The filter's socket, which the command may use but not remove.
        #[cfg(unix)]
        if let Some(proxy::Address::Socket(socket)) = self.proxy.as_ref().map(|p| &p.address)
            && let Some(dir) = socket.parent()
        {
            args.extend([
                "--ro-bind".into(),
                dir.display().to_string(),
                dir.display().to_string(),
            ]);
        }
        args.extend(["--chdir".into(), self.root.display().to_string()]);
        args
    }

    /// The `sandbox-exec` profile: everything allowed, then writes outside
    /// the writable folders, the protected paths, the secrets and (with
    /// `network` off) the network taken away.
    fn profile(&self) -> String {
        let quote = |p: &Path| {
            format!(
                "\"{}\"",
                p.display()
                    .to_string()
                    .replace('\\', "\\\\")
                    .replace('"', "\\\"")
            )
        };
        let mut writable = vec![
            self.root.clone(),
            PathBuf::from("/private/tmp"),
            PathBuf::from("/private/var/folders"),
            PathBuf::from("/dev"),
        ];
        writable.extend(std::fs::canonicalize(std::env::temp_dir()));
        writable.extend(self.paths(&self.settings.allow_write));
        let mut profile = String::from("(version 1)\n(allow default)\n");
        profile.push_str("(deny file-write* (require-all");
        for path in &writable {
            profile.push_str(&format!(" (require-not (subpath {}))", quote(path)));
        }
        profile.push_str("))\n");
        for path in self.paths(&self.settings.deny_write) {
            profile.push_str(&format!("(deny file-write* (subpath {}))\n", quote(&path)));
        }
        for path in self.paths(&self.settings.deny_read) {
            profile.push_str(&format!(
                "(deny file-read* file-write* (subpath {}))\n",
                quote(&path)
            ));
        }
        if !self.settings.network || self.proxy.is_some() {
            profile.push_str("(deny network-outbound (remote ip))\n");
            // Nor names looked up, which mDNSResponder does for every
            // program: a lookup can carry data out (the proxy looks names
            // up itself, outside).
            profile
                .push_str("(deny network-outbound (literal \"/private/var/run/mDNSResponder\"))\n");
        }
        if let Some(proxy::Address::Port(port)) = self.proxy.as_ref().map(|p| &p.address) {
            profile.push_str(&format!(
                "(allow network-outbound (remote ip \"localhost:{port}\"))\n"
            ));
        }
        profile
    }
}

/// The entry of `list` that refuses `command`, if one does. Each command
/// of the line counts (after `;`, `&&`, `|`, in `$(…)` and in `sh -c
/// '…'`), its program found after `VAR=value` words and wrappers such as
/// `sudo`, `env` and `timeout 10` (a wrapper is matched too: `sudo`). See
/// [`entry_matches`] for how an entry names a command. A script or program
/// that runs it itself is not seen: the sandbox is what holds there.
pub fn denied<'a>(list: &'a [String], command: &str) -> Option<&'a str> {
    if list.iter().all(|e| e.trim().is_empty()) {
        return None;
    }
    for views in simple_commands(command) {
        for (program, after) in &views {
            if let Some(entry) = list.iter().find(|e| entry_matches(e, program, after)) {
                return Some(entry.as_str());
            }
        }
    }
    None
}

/// Whether `command` runs without asking by `list`: each of its commands
/// is in it, as Claude Code's allow rules are (`npm test && curl x` is
/// not allowed by `npm test`). An entry without `*` allows that command
/// exactly; `ddev *` any ddev command. A wrapper must be in it too, unless
/// it only times or schedules the command (`env`, `timeout 10`, `nice`);
/// `cd` needs no entry.
pub fn allowed(list: &[String], command: &str) -> bool {
    if list.iter().all(|e| e.trim().is_empty()) {
        return false;
    }
    let commands = simple_commands(command);
    !commands.is_empty()
        && commands.iter().all(|views| {
            views.iter().enumerate().all(|(n, (program, after))| {
                let wrapper = n + 1 < views.len();
                (wrapper && HARMLESS_WRAPPERS.contains(&program.as_str()))
                    || (!wrapper && NAVIGATION.contains(&program.as_str()))
                    || list.iter().any(|e| entry_is(e, program, after))
            })
        })
}

/// Wrappers an allowed command may go through without an entry of their
/// own: they change when or how it runs, not what.
const HARMLESS_WRAPPERS: [&str; 7] = [
    "env", "time", "nice", "timeout", "nohup", "stdbuf", "command",
];

/// Commands that only move about: allowed without an entry.
const NAVIGATION: [&str; 5] = ["cd", "pushd", "popd", "true", ":"];

/// The simple commands of a line, each as it is seen through its wrappers:
/// `(program, words after it)` for each wrapper (`sudo`, `timeout 10`),
/// then for the program. The program is its name, without its folder.
/// Scripts given to `sh -c` and `eval` are looked into too.
fn simple_commands(command: &str) -> Vec<Vec<(String, Vec<String>)>> {
    let mut out = Vec::new();
    let mut lines = vec![command.to_string()];
    let mut seen = 0;
    while let Some(line) = lines.pop() {
        seen += 1;
        if seen > 64 {
            break;
        }
        for segment in segments(&line) {
            let words = crate::platform::split_words(&segment);
            let mut rest = words.as_slice();
            // `VAR=value` before the program.
            while let Some(first) = rest.first()
                && first.contains('=')
                && !first.starts_with('-')
                && !first.starts_with('=')
            {
                rest = &rest[1..];
            }
            let mut views = Vec::new();
            // Wrappers, and their options.
            while let Some(first) = rest.first() {
                let name = first.rsplit('/').next().unwrap_or(first);
                if !WRAPPERS.contains(&name) {
                    break;
                }
                views.push((name.to_string(), rest[1..].to_vec()));
                rest = &rest[1..];
                while rest
                    .first()
                    .is_some_and(|w| w.starts_with('-') || (name == "env" && w.contains('=')))
                {
                    rest = &rest[1..];
                }
                if name == "timeout" && !rest.is_empty() {
                    rest = &rest[1..];
                }
            }
            let Some((program, after)) = rest.split_first() else {
                if !views.is_empty() {
                    out.push(views);
                }
                continue;
            };
            let program = program.rsplit('/').next().unwrap_or(program);
            if SHELLS.contains(&program)
                && let Some(at) = after
                    .iter()
                    .position(|w| w.starts_with('-') && !w.starts_with("--") && w.contains('c'))
                && let Some(script) = after.get(at + 1)
            {
                lines.push(script.clone());
            }
            if program == "eval" {
                lines.push(after.join(" "));
            }
            views.push((program.to_string(), after.to_vec()));
            out.push(views);
        }
    }
    out
}

/// Whether the allow-list entry `entry` is the command `program` with the
/// words `after` it: a pattern with `*`, or else exactly the command.
fn entry_is(entry: &str, program: &str, after: &[String]) -> bool {
    let entry = claude_rule(entry);
    let text = std::iter::once(program)
        .chain(after.iter().map(String::as_str))
        .collect::<Vec<_>>()
        .join(" ");
    if entry.contains('*') {
        return pattern_matches(&entry, &text);
    }
    let mut words = entry.split_whitespace();
    words.next().map(|w| w.rsplit('/').next().unwrap_or(w)) == Some(program)
        && words.eq(after.iter().map(String::as_str))
}

/// An entry as written, or the command of Claude Code's `Bash(…)` rule,
/// its `:*` as ` *`.
fn claude_rule(entry: &str) -> String {
    let entry = entry.trim();
    let entry = entry
        .strip_prefix("Bash(")
        .and_then(|e| e.strip_suffix(')'))
        .unwrap_or(entry)
        .trim();
    match entry.strip_suffix(":*") {
        Some(head) => format!("{head} *"),
        None => entry.to_string(),
    }
}

/// Whether the list entry `entry` names the command `program` with the
/// words `after` it. Claude Code's `Bash(…)` and `:*` are taken too.
///
/// - With `*`, it is a pattern for the whole command, its words joined by
///   spaces: `docker run *` (a `*` after a space may match nothing too).
/// - Without, its first word is the program. Words before its first
///   option must be the command's next words in order, past its options (a
///   subcommand): `git push` is `git -C repo push` too, but not
///   `git log push`, and `docker run` is not `docker compose run`. Its
///   options must be among the command's (`--force`; short ones by their
///   letters, so `-rf` is `-fr`, `-r -f` and `-rfv` too, and `-r` is `-rf`);
///   a word after an option must come right after it in the command:
///   `find -exec rm` is `find . -exec rm {} ;`.
fn entry_matches(entry: &str, program: &str, after: &[String]) -> bool {
    let entry = claude_rule(entry);
    if entry.contains('*') {
        let text = std::iter::once(program)
            .chain(after.iter().map(String::as_str))
            .collect::<Vec<_>>()
            .join(" ");
        return pattern_matches(&entry, &text);
    }
    let mut wanted = entry.split_whitespace();
    let Some(first) = wanted.next() else {
        return false;
    };
    if first.rsplit('/').next() != Some(program) {
        return false;
    }
    let tokens: Vec<&str> = wanted.collect();
    let lead = tokens.iter().take_while(|t| !t.starts_with('-')).count();
    if !words_in_order(after, &tokens[..lead]) {
        return false;
    }
    let base = |w: &str| w.rsplit('/').next().unwrap_or(w).to_string();
    let mut option: Option<&str> = None;
    for token in &tokens[lead..] {
        if token.starts_with('-') {
            if !has_option(after, token) {
                return false;
            }
            option = Some(token);
            continue;
        }
        let found = match option.take() {
            Some(option) => after
                .windows(2)
                .any(|pair| pair[0] == option && base(&pair[1]) == *token),
            None => after.iter().any(|w| base(w) == *token),
        };
        if !found {
            return false;
        }
    }
    true
}

/// `pattern`, with `*` for any text, matches all of `text`; a `*` after a
/// space may match nothing, space and all (`ls *` is `ls` too).
fn pattern_matches(pattern: &str, text: &str) -> bool {
    let mut regex = String::from("^");
    let mut rest = pattern;
    while let Some(at) = rest.find('*') {
        let head = &rest[..at];
        match head.strip_suffix(' ') {
            Some(head) => {
                regex.push_str(&regex::escape(head));
                regex.push_str("(?: .*)?");
            }
            None => {
                regex.push_str(&regex::escape(head));
                regex.push_str(".*");
            }
        }
        rest = &rest[at + 1..];
    }
    regex.push_str(&regex::escape(rest));
    regex.push('$');
    regex::Regex::new(&regex).is_ok_and(|r| r.is_match(text))
}

/// Whether the option `option` is among `words`, as it is or, for one to
/// three short ones (`-r`, `-rf`), each of its letters in any bundle or
/// alone. Longer ones with one `-` are taken as they are: `-delete` is
/// find's, not a bundle.
fn has_option(words: &[String], option: &str) -> bool {
    if words.iter().any(|w| w == option) {
        return true;
    }
    let letters = option.len() - 1;
    let short = !option.starts_with("--") && (1..=3).contains(&letters) && !option.contains('=');
    if !short {
        return false;
    }
    let given: String = words
        .iter()
        .filter(|w| w.starts_with('-') && !w.starts_with("--"))
        .flat_map(|w| w.chars().skip(1))
        .collect();
    option.chars().skip(1).all(|c| given.contains(c))
}

/// Whether `wanted` are the next words of `words` that are not options:
/// a word after an option may be its value, and is passed over.
fn words_in_order(words: &[String], wanted: &[&str]) -> bool {
    let mut words = words.iter();
    let mut after_option = false;
    'wanted: for want in wanted {
        for word in words.by_ref() {
            if word.starts_with('-') {
                after_option = !word.contains('=');
                continue;
            }
            if word == want {
                after_option = false;
                continue 'wanted;
            }
            if after_option {
                after_option = false;
                continue;
            }
            return false;
        }
        return false;
    }
    true
}

/// Programs that run the next word as a command.
const WRAPPERS: [&str; 12] = [
    "sudo", "doas", "env", "command", "exec", "nohup", "time", "nice", "timeout", "xargs",
    "builtin", "stdbuf",
];

/// Shells whose `-c` runs a script given in a word.
const SHELLS: [&str; 6] = ["sh", "bash", "zsh", "dash", "ksh", "fish"];

/// A command line cut into its simple commands: at `;`, `&`, `|`, line
/// ends, parentheses and backquotes outside quotes, and at `$(` and
/// backquotes inside double quotes too.
fn segments(line: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut current = String::new();
    let mut quote: Option<char> = None;
    let mut chars = line.chars().peekable();
    let mut cut = |current: &mut String| {
        if !current.trim().is_empty() {
            out.push(std::mem::take(current));
        }
        current.clear();
    };
    while let Some(c) = chars.next() {
        match (quote, c) {
            (Some('\''), '\'') => {
                quote = None;
                current.push(c);
            }
            (Some('\''), _) => current.push(c),
            (_, '\\') => {
                current.push(c);
                if let Some(next) = chars.next() {
                    current.push(next);
                }
            }
            (Some('"'), '"') => {
                quote = None;
                current.push(c);
            }
            (Some('"'), '`') => cut(&mut current),
            (Some('"'), '$') if chars.peek() == Some(&'(') => {
                chars.next();
                cut(&mut current);
            }
            (Some('"'), ')') => cut(&mut current),
            (Some(_), _) => current.push(c),
            (None, '\'' | '"') => {
                quote = Some(c);
                current.push(c);
            }
            (None, ';' | '&' | '|' | '\n' | '(' | ')' | '`') => cut(&mut current),
            (None, _) => current.push(c),
        }
    }
    cut(&mut current);
    out
}

/// Whether this system can have the sandbox, or why not.
pub fn availability() -> Result<(), String> {
    available().map(|_| ())
}

/// The session's runtime folder: `$XDG_RUNTIME_DIR`, or `/run/user/UID`.
fn runtime_dir() -> Option<PathBuf> {
    if let Some(dir) = std::env::var_os("XDG_RUNTIME_DIR").filter(|d| !d.is_empty()) {
        return Some(PathBuf::from(dir));
    }
    #[cfg(unix)]
    {
        // SAFETY: getuid cannot fail.
        let uid = unsafe { libc::getuid() };
        Some(PathBuf::from(format!("/run/user/{uid}")))
    }
    #[cfg(not(unix))]
    None
}

/// Devixar's own program, for [`NET_ARG`]: the path it was started from,
/// also once a new build has replaced it.
fn helper() -> PathBuf {
    let exe = std::env::current_exe().unwrap_or_else(|_| PathBuf::from(crate::APP_NAME));
    let text = exe.to_string_lossy();
    match text.strip_suffix(" (deleted)") {
        Some(path) if Path::new(path).exists() => PathBuf::from(path),
        _ => exe,
    }
}

/// Whether `path` is `dir` or in it.
fn inside(path: &Path, dir: &Path) -> bool {
    real(path).starts_with(dir)
}

/// `path` with symbolic links resolved, as far as it exists: a file not
/// made yet is in its folder's real path.
fn real(path: &Path) -> PathBuf {
    if let Ok(path) = std::fs::canonicalize(path) {
        return path;
    }
    let mut rest = Vec::new();
    for folder in path.ancestors() {
        if let Ok(folder) = std::fs::canonicalize(folder) {
            return rest.iter().rev().fold(folder, |path, name| path.join(name));
        }
        if let Some(name) = folder.file_name() {
            rest.push(name.to_os_string());
        }
    }
    path.to_path_buf()
}

/// Whether `path`, or a folder it is in, matches one of `patterns`.
fn matched(patterns: &globset::GlobSet, path: &Path) -> bool {
    if patterns.is_empty() {
        return false;
    }
    real(path).ancestors().any(|p| patterns.is_match(p))
}

/// Whether a list entry is a pattern: it has `*`, `?`, `[` or `{`.
fn is_pattern(entry: &str) -> bool {
    entry.contains(['*', '?', '[', '{'])
}

/// A file list entry as written, or the path of Claude Code's `Read(…)`,
/// `Edit(…)` or `Write(…)` rule, written as its own: there `//` begins an
/// absolute path, `/` and `./` a path in the project, and a path without
/// `/` is in any folder, as in .gitignore (`Read(.env)` is `**/.env`).
///
/// An entry of Devixar's own is a path or a pattern in the project unless
/// it begins with `~/` or `/`. In a pattern `*` and `?` stand for any
/// characters but `/`, `**` for any folders: `**/.env` is `.env` in the
/// project's folder and every one below it, `.env.*` is `.env.local` in
/// the project's folder.
fn file_rule(entry: &str) -> String {
    let entry = entry.trim();
    let Some(rule) = ["Read(", "Edit(", "Write("]
        .iter()
        .find_map(|p| entry.strip_prefix(p))
        .and_then(|e| e.strip_suffix(')'))
        .map(str::trim)
    else {
        return entry.to_string();
    };
    if let Some(absolute) = rule.strip_prefix("//") {
        return format!("/{absolute}");
    }
    if rule.starts_with("~/") {
        return rule.to_string();
    }
    if let Some(anchored) = rule.strip_prefix('/').or_else(|| rule.strip_prefix("./")) {
        return anchored.to_string();
    }
    if rule.trim_end_matches('/').contains('/') || rule.starts_with("**") {
        rule.to_string()
    } else {
        format!("**/{rule}")
    }
}

/// A file list pattern, made absolute.
struct Pattern {
    /// With `/` between folders, the folder it starts from (the project,
    /// home, `/`) escaped: `[` or `?` in its name is no wildcard.
    glob: String,
    /// The folder to look in for what it matches: where it starts, and
    /// its folders before the first wildcard.
    base: PathBuf,
    /// How deep below `base` it reaches; None: any depth (`**`).
    depth: Option<usize>,
}

/// The pattern `entry`, in the project in `root` unless it begins with
/// `~/` or is absolute.
fn pattern_in(root: &Path, entry: &str) -> Pattern {
    let entry = entry.trim_end_matches('/');
    let entry = if cfg!(windows) {
        entry.replace('\\', "/")
    } else {
        entry.to_string()
    };
    let drive = cfg!(windows) && entry.get(1..3) == Some(":/");
    let (start, rest) = if let Some(rest) = entry.strip_prefix("~/") {
        (dirs::home_dir().unwrap_or_default(), rest)
    } else if let Some(rest) = entry.strip_prefix('/') {
        (PathBuf::from("/"), rest)
    } else if drive {
        (PathBuf::from(&entry[..3]), &entry[3..])
    } else {
        (root.to_path_buf(), entry.as_str())
    };
    let mut from = start.display().to_string();
    if cfg!(windows) {
        from = from.replace('\\', "/");
    }
    let from = from.trim_end_matches('/');
    let parts: Vec<&str> = rest.split('/').filter(|p| !p.is_empty()).collect();
    let first = parts
        .iter()
        .position(|p| is_pattern(p))
        .unwrap_or(parts.len());
    let below = &parts[first..];
    Pattern {
        glob: format!("{}/{}", globset::escape(from), parts.join("/")),
        base: parts[..first]
            .iter()
            .fold(start, |path, part| path.join(part)),
        depth: (!below.iter().any(|p| p.contains("**"))).then_some(below.len()),
    }
}

/// `pattern` compiled, its `*` and `?` not crossing a `/`.
fn glob(pattern: &str) -> Result<globset::Glob, globset::Error> {
    globset::GlobBuilder::new(pattern)
        .literal_separator(true)
        .build()
}

/// The sandbox this system has, tried once.
fn available() -> Result<Backend, String> {
    static FOUND: OnceLock<Result<Backend, String>> = OnceLock::new();
    FOUND
        .get_or_init(|| {
            if cfg!(target_os = "linux") {
                let Some(bwrap) = crate::languages::which("bwrap") else {
                    return Err("bubblewrap (bwrap) is not installed".into());
                };
                let works = Command::new(&bwrap)
                    .args([
                        "--ro-bind",
                        "/",
                        "/",
                        "--dev",
                        "/dev",
                        "--unshare-pid",
                        "true",
                    ])
                    .stdin(std::process::Stdio::null())
                    .stdout(std::process::Stdio::null())
                    .stderr(std::process::Stdio::null())
                    .status()
                    .is_ok_and(|s| s.success());
                if works {
                    Ok(Backend::Bubblewrap(bwrap))
                } else {
                    Err("bubblewrap cannot start here (user namespaces are off)".into())
                }
            } else if cfg!(target_os = "macos") {
                if Path::new("/usr/bin/sandbox-exec").exists() {
                    Ok(Backend::SandboxExec)
                } else {
                    Err("sandbox-exec is missing".into())
                }
            } else {
                Err("there is no sandbox on this system".into())
            }
        })
        .clone()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `path` (`a/b/c`) in `root`, a folder at a time: on Windows a
    /// `\\?\` path takes no `/`.
    fn at(root: &Path, path: &str) -> PathBuf {
        path.split('/')
            .fold(root.to_path_buf(), |p, part| p.join(part))
    }

    fn scratch(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("devixar-sandbox-{name}-{}", std::process::id()));
        _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join(".devixar")).unwrap();
        std::fs::canonicalize(&dir).unwrap()
    }

    #[test]
    fn lists_hold_for_the_agents_own_reads_and_writes() {
        let root = scratch("lists");
        let settings = SandboxSettings {
            deny_read: vec![".env".into()],
            ..Default::default()
        };
        let sandbox = Sandbox::new(&settings, &root);
        assert!(sandbox.write_denied(&root.join(".devixar/tasks.toml")));
        assert!(sandbox.write_denied(&root.join(".git/hooks/pre-commit")));
        assert!(!sandbox.write_denied(&root.join("src/main.rs")));
        assert!(sandbox.read_denied(&root.join(".env")));
        assert!(
            sandbox.write_denied(&root.join(".env")),
            "what may not be read may not be written"
        );
        assert!(
            !sandbox.read_denied(&root.join(".envrc")),
            "a path, not a prefix"
        );
        let off = Sandbox::new(
            &SandboxSettings {
                enabled: false,
                ..settings
            },
            &root,
        );
        assert!(
            off.write_denied(&root.join(".devixar/tasks.toml"))
                && off.read_denied(&root.join(".env")),
            "the lists hold for the agent's own tools with the sandbox off too"
        );
        _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn patterns_hide_files_in_every_folder() {
        // `[` and `?` in the project's own path are no wildcards.
        let root = scratch("patterns [x]");
        for file in [
            ".env",
            "web/form/.env",
            "web/.env.local",
            "node_modules/x/.env",
            "keys/a.pem",
            "app/private/.env",
            "app/private/key",
        ] {
            let path = at(&root, file);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(&path, "secret").unwrap();
        }
        let settings = SandboxSettings {
            deny_read: vec![
                "**/.env".into(),
                "**/.env.*".into(),
                "Read(*.pem)".into(),
                "**/private".into(),
            ],
            ..Default::default()
        };
        let sandbox = Sandbox::new(&settings, &root);
        for denied in [
            ".env",
            "web/form/.env",
            "web/.env.local",
            "keys/a.pem",
            "later/new/.env",
        ] {
            assert!(sandbox.read_denied(&at(&root, denied)), "{denied}");
            assert!(sandbox.write_denied(&at(&root, denied)), "{denied}");
        }
        for allowed in ["web/.envrc", "env", "web/form/env.txt", "src/main.rs"] {
            assert!(!sandbox.read_denied(&at(&root, allowed)), "{allowed}");
        }
        // For commands, the files there now, but in node_modules, and a
        // folder rather than what is in it.
        let mut hidden = sandbox.paths(&settings.deny_read);
        hidden.sort();
        let mut wanted: Vec<PathBuf> = [
            ".env",
            "app/private",
            "keys/a.pem",
            "web/.env.local",
            "web/form/.env",
        ]
        .iter()
        .map(|f| at(&root, f))
        .collect();
        wanted.sort();
        assert_eq!(hidden, wanted);
        // Claude Code's rules, written as Devixar's.
        assert_eq!(file_rule("Read(.env)"), "**/.env");
        assert_eq!(file_rule("Read(./.env)"), ".env");
        assert_eq!(file_rule("Edit(/docs/**)"), "docs/**");
        assert_eq!(file_rule("Read(//etc/passwd)"), "/etc/passwd");
        assert_eq!(file_rule("Read(~/.aws/**)"), "~/.aws/**");
        assert_eq!(file_rule("Read(**/.env.*)"), "**/.env.*");
        assert_eq!(file_rule(".env"), ".env");
        _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn denied_commands_are_found_anywhere_in_the_line() {
        let list: Vec<String> = ["ssh", "git push", "rm -rf"].map(String::from).to_vec();
        let refused = |command: &str| denied(&list, command);
        assert_eq!(refused("ssh host"), Some("ssh"));
        assert_eq!(refused("/usr/bin/ssh -p 22 host"), Some("ssh"));
        assert_eq!(refused("cargo test && ssh host"), Some("ssh"));
        assert_eq!(refused("echo hi;ssh host"), Some("ssh"));
        assert_eq!(refused("cat x | ssh host 'cat > y'"), Some("ssh"));
        assert_eq!(refused("FOO=1 sudo -E env A=b ssh host"), Some("ssh"));
        assert_eq!(refused("timeout 10 ssh host"), Some("ssh"));
        assert_eq!(refused("bash -lc 'cd x && ssh host'"), Some("ssh"));
        assert_eq!(refused("sh -c \"ssh host\""), Some("ssh"));
        assert_eq!(refused("echo \"$(ssh host)\""), Some("ssh"));
        assert_eq!(refused("echo `ssh host`"), Some("ssh"));
        assert_eq!(refused("eval ssh host"), Some("ssh"));
        assert_eq!(refused("git -C repo push origin main"), Some("git push"));
        assert_eq!(refused("rm -rf build"), Some("rm -rf"));
        assert_eq!(refused("echo ssh"), None);
        assert_eq!(refused("grep -r 'ssh host' ."), None);
        assert_eq!(
            refused("echo 'a; ssh host'"),
            None,
            "quoted text is not a command"
        );
        assert_eq!(refused("git pull"), None);
        assert_eq!(refused("sshd -t"), None);
        assert_eq!(denied(&[], "ssh host"), None);
    }

    #[test]
    fn entries_name_commands_as_claude_codes_rules_do() {
        let list = |entries: &[&str]| entries.iter().map(|e| e.to_string()).collect::<Vec<_>>();
        let docker = list(&["docker run"]);
        assert_eq!(denied(&docker, "docker run -it alpine"), Some("docker run"));
        assert_eq!(
            denied(&docker, "docker -H host run alpine"),
            Some("docker run")
        );
        assert_eq!(denied(&docker, "docker exec web npm run build"), None);
        assert_eq!(denied(&docker, "docker compose run web"), None);
        // Patterns, and Claude Code's rules pasted as they are.
        let patterns = list(&["Bash(git push *)", "* --version", "npm run test:*"]);
        assert!(denied(&patterns, "git push origin main").is_some());
        assert!(denied(&patterns, "git push").is_some());
        assert!(denied(&patterns, "git pushy").is_none());
        assert!(denied(&patterns, "node --version").is_some());
        assert!(denied(&patterns, "npm run test --watch").is_some());
        assert!(denied(&list(&["docker run *"]), "docker exec web npm run build").is_none());
        // Options in any order and bundle.
        let rm = list(&["rm -rf"]);
        for command in ["rm -rf x", "rm -fr x", "rm -r -f x", "rm -rfv x"] {
            assert_eq!(denied(&rm, command), Some("rm -rf"), "{command}");
        }
        assert_eq!(denied(&rm, "rm -r x"), None);
        assert_eq!(denied(&list(&["rm -r"]), "rm -rf x"), Some("rm -r"));
        // Words after an option, right after it; long options as they are.
        let find = list(&["find -exec rm", "find -delete"]);
        assert_eq!(
            denied(&find, "find . -name '*.o' -exec rm {} \\;"),
            Some("find -exec rm")
        );
        assert_eq!(
            denied(&find, "find . -exec /bin/rm -f {} +"),
            Some("find -exec rm")
        );
        assert_eq!(denied(&find, "find . -name rm -exec ls {} +"), None);
        assert_eq!(
            denied(&find, "find . -name x -delete"),
            Some("find -delete")
        );
        assert_eq!(denied(&find, "find . -depth -type d"), None);
        let git = list(&["git add .", "git commit -am", "git reset --hard"]);
        assert_eq!(denied(&git, "git add ."), Some("git add ."));
        assert_eq!(denied(&git, "git add src"), None);
        assert_eq!(denied(&git, "git commit -a -m wip"), Some("git commit -am"));
        assert_eq!(denied(&git, "git commit -m wip"), None);
        assert_eq!(
            denied(&git, "git reset --hard HEAD~1"),
            Some("git reset --hard")
        );
        assert_eq!(denied(&git, "git reset HEAD"), None);
        // A wrapper is a command too.
        let sudo = list(&["sudo"]);
        assert_eq!(denied(&sudo, "sudo apt install x"), Some("sudo"));
        assert_eq!(denied(&sudo, "cd x && FOO=1 sudo -E make"), Some("sudo"));
        assert_eq!(denied(&sudo, "make"), None);
    }

    #[test]
    fn allowed_commands_take_each_command_of_the_line() {
        let list: Vec<String> = ["ddev *", "npm test", "Bash(git status)"]
            .map(String::from)
            .to_vec();
        let ok = |command: &str| allowed(&list, command);
        assert!(ok("ddev start"));
        assert!(ok("ddev"));
        assert!(ok("cd web && ddev composer install"));
        assert!(ok("npm test"));
        assert!(ok("timeout 60 npm test"));
        assert!(ok("git status && npm test"));
        assert!(
            !ok("npm test -- --watch"),
            "without * it is that command only"
        );
        assert!(!ok("ddev start && curl evil.example"));
        assert!(!ok("echo \"$(curl evil.example)\""));
        assert!(!ok("sudo npm test"));
        assert!(!ok("bash -c 'npm test'"));
        assert!(ok("cd web"), "cd alone does nothing");
        assert!(!allowed(&[], "npm test"));
    }

    #[test]
    fn excluded_commands_go_by_their_program() {
        let sandbox = Sandbox::new(
            &SandboxSettings {
                enabled: false,
                ..Default::default()
            },
            Path::new("/w"),
        );
        assert!(sandbox.excluded("docker ps"));
        assert!(sandbox.excluded("DOCKER_HOST=x /usr/bin/docker compose up"));
        assert!(!sandbox.excluded("cargo test"));
        assert!(!sandbox.excluded("echo docker"));
        assert!(sandbox.excluded("cd web && docker compose up"));
    }

    /// macOS's profile, with its paths: Unix ones.
    #[cfg(unix)]
    #[test]
    fn the_profile_names_what_it_allows() {
        let sandbox = Sandbox {
            settings: SandboxSettings {
                network: false,
                allow_write: vec!["/opt/cache".into()],
                deny_read: vec!["/home/u/.ssh".into()],
                deny_write: vec![".devixar".into()],
                ..Default::default()
            },
            root: PathBuf::from("/work/a \"b\""),
            backend: Some(Backend::SandboxExec),
            missing: None,
            proxy: None,
            bridge: Vec::new(),
            placeholders: Arc::default(),
            read_patterns: Default::default(),
            write_patterns: Default::default(),
        };
        let profile = sandbox.profile();
        assert!(
            profile.contains("(require-not (subpath \"/work/a \\\"b\\\"\"))"),
            "{profile}"
        );
        assert!(profile.contains("(require-not (subpath \"/opt/cache\"))"));
        assert!(profile.contains("(deny file-write* (subpath \"/work/a \\\"b\\\"/.devixar\"))"));
        assert!(profile.contains("(deny file-read* file-write* (subpath \"/home/u/.ssh\"))"));
        assert!(profile.contains("(deny network-outbound (remote ip))"));
        assert!(profile.contains("mDNSResponder"), "no names looked up");
    }

    #[test]
    fn with_allowed_domains_the_profile_reaches_only_the_proxy() {
        let proxy = proxy::Proxy::start(proxy::Rules::new(&["a.com".into()]), false).unwrap();
        // Address has only Port where there are no Unix sockets.
        #[allow(irrefutable_let_patterns)]
        let proxy::Address::Port(port) = proxy.address else {
            unreachable!()
        };
        let sandbox = Sandbox {
            settings: SandboxSettings {
                allowed_domains: vec!["a.com".into()],
                ..Default::default()
            },
            root: PathBuf::from("/work"),
            backend: Some(Backend::SandboxExec),
            missing: None,
            proxy: Some(Arc::new(proxy)),
            bridge: Vec::new(),
            placeholders: Arc::default(),
            read_patterns: Default::default(),
            write_patterns: Default::default(),
        };
        let profile = sandbox.profile();
        assert!(profile.contains("(deny network-outbound (remote ip))"));
        assert!(profile.contains(&format!(
            "(allow network-outbound (remote ip \"localhost:{port}\"))"
        )));
        let command = sandbox.command("true");
        let proxy_env = command
            .get_envs()
            .find(|(k, _)| *k == "HTTPS_PROXY")
            .and_then(|(_, v)| v);
        assert_eq!(
            proxy_env.and_then(|v| v.to_str()),
            Some(format!("http://127.0.0.1:{port}").as_str())
        );
        assert!(sandbox.describe().contains("reaches only a.com"));
    }

    /// Run by [`commands_reach_only_allowed_hosts`] as the bridge, in the
    /// sandbox: the test program stands in for Devixar's `--sandbox-net`.
    #[cfg(unix)]
    #[test]
    #[ignore = "a stand-in run by another test"]
    fn bridge_entry() {
        let args: Vec<OsString> = std::env::args_os().collect();
        let Some(at) = args.iter().position(|a| a == "--") else {
            return;
        };
        let rest = &args[at + 1..];
        std::process::exit(proxy::bridge(Path::new(&rest[0]), &rest[1], &rest[2..]));
    }

    /// The real sandbox with `allowed_domains`, where this system has one
    /// and curl: an allowed host is reached through the proxy, another is
    /// refused and reported, and nothing goes around it.
    #[cfg(unix)]
    #[test]
    fn commands_reach_only_allowed_hosts() {
        use std::io::{Read, Write};
        if crate::languages::which("curl").is_none() {
            eprintln!("no curl here; skipping");
            return;
        }
        let host = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = host.local_addr().unwrap().port();
        std::thread::spawn(move || {
            for mut stream in host.incoming().flatten() {
                let mut buf = [0u8; 4096];
                _ = stream.read(&mut buf);
                _ = stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 7\r\n\r\nreached");
            }
        });
        let root = scratch("net");
        let test = std::env::current_exe().unwrap();
        let bridge: Vec<OsString> = [
            test.as_os_str(),
            "--exact".as_ref(),
            "sandbox::tests::bridge_entry".as_ref(),
            "--include-ignored".as_ref(),
            "--nocapture".as_ref(),
            "--quiet".as_ref(),
            "--".as_ref(),
        ]
        .iter()
        .map(|s| s.to_os_string())
        .collect();
        let run = |allowed: &str, command: &str| {
            let settings = SandboxSettings {
                allowed_domains: vec![allowed.into()],
                allow_write: Vec::new(),
                ..Default::default()
            };
            let sandbox = Sandbox::with_bridge(&settings, &root, bridge.clone());
            if !sandbox.active() {
                return None;
            }
            let out = sandbox.command(command).output().unwrap();
            let text = String::from_utf8_lossy(&out.stdout).into_owned();
            Some((text, sandbox.take_blocked()))
        };
        // Through the proxy (curl takes HTTP_PROXY; loopback would be
        // direct, as NO_PROXY says, so --noproxy '' turns that off).
        let url = format!("http://127.0.0.1:{port}/");
        let Some((out, blocked)) = run("127.0.0.1", &format!("curl -s --noproxy '' {url}")) else {
            eprintln!("no sandbox here; skipping");
            return;
        };
        assert!(out.ends_with("reached"), "{out}");
        assert!(blocked.is_empty());
        let (out, blocked) = run("example.com", &format!("curl -s --noproxy '' {url}")).unwrap();
        assert!(out.contains("not in [sandbox] allowed_domains"), "{out}");
        assert_eq!(blocked, vec!["127.0.0.1"]);
        // Around the proxy: no network of its own.
        let (out, _) = run(
            "127.0.0.1",
            &format!("curl -s -o /dev/null -w '%{{http_code}}' --noproxy '*' {url}"),
        )
        .unwrap();
        assert!(out.ends_with("000"), "{out}");
        _ = std::fs::remove_dir_all(&root);
    }

    /// The session's runtime folder is empty in the sandbox and its
    /// variables unset, unless `allow_session_sockets`.
    #[cfg(target_os = "linux")]
    #[test]
    fn the_session_sockets_stay_outside() {
        let Some(runtime) = runtime_dir().filter(|d| d.is_dir()) else {
            eprintln!("no runtime folder here; skipping");
            return;
        };
        let marker = runtime.join(format!("devixar-sandbox-test-{}", std::process::id()));
        std::fs::write(&marker, "").unwrap();
        let root = scratch("session");
        let run = |allow: bool| {
            let settings = SandboxSettings {
                allow_session_sockets: allow,
                allow_write: Vec::new(),
                ..Default::default()
            };
            let sandbox = Sandbox::new(&settings, &root);
            if !sandbox.active() {
                return None;
            }
            let mut command =
                sandbox.command(&format!("test -e '{}' && echo seen", marker.display()));
            let unset = command
                .get_envs()
                .any(|(k, v)| k == "DBUS_SESSION_BUS_ADDRESS" && v.is_none());
            let out = command.output().unwrap();
            Some((String::from_utf8_lossy(&out.stdout).into_owned(), unset))
        };
        let hidden = run(false);
        let shown = run(true);
        _ = std::fs::remove_file(&marker);
        _ = std::fs::remove_dir_all(&root);
        let (Some(hidden), Some(shown)) = (hidden, shown) else {
            eprintln!("no sandbox here; skipping");
            return;
        };
        assert_eq!(hidden, (String::new(), true));
        assert_eq!(shown, ("seen\n".to_string(), false));
    }

    /// allow_write in the real sandbox: an existing folder and file are
    /// writable, a missing folder is made when its parent is there, and
    /// nothing else is. In the home folder: the temporary one is writable
    /// anyway.
    #[cfg(target_os = "linux")]
    #[test]
    fn allowed_folders_and_files_are_writable() {
        let root = scratch("allow");
        let base = dirs::home_dir()
            .unwrap()
            .join(format!(".devixar-allow-write-test-{}", std::process::id()));
        _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(base.join("cache")).unwrap();
        std::fs::write(base.join("file.txt"), "old").unwrap();
        let entry = |name: &str| base.join(name).display().to_string();
        let settings = SandboxSettings {
            allow_write: vec![
                entry("cache/"),
                entry("file.txt"),
                format!("{}/", entry("made")),
                format!("{}/", entry("no/parent")),
                entry("plain"),
            ],
            ..Default::default()
        };
        let sandbox = Sandbox::new(&settings, &root);
        let result = sandbox.active().then(|| {
            let run = |command: &str| sandbox.command(command).output().unwrap().status.success();
            [
                run(&format!("echo a > '{}'", base.join("cache/a").display())),
                run(&format!("echo new > '{}'", base.join("file.txt").display())),
                run(&format!("echo m > '{}'", base.join("made/m").display())),
                run(&format!("mkdir -p '{}'", base.join("no/parent").display())),
                run(&format!("mkdir '{}'", base.join("plain").display())),
                run(&format!("touch '{}'", base.join("other").display())),
            ]
        });
        let file = std::fs::read_to_string(base.join("file.txt")).unwrap_or_default();
        let made = base.join("made/m").exists();
        let no_parent = base.join("no").exists();
        _ = std::fs::remove_dir_all(&base);
        _ = std::fs::remove_dir_all(&root);
        let Some(result) = result else {
            eprintln!("no sandbox here; skipping");
            return;
        };
        assert_eq!(result, [true, true, true, false, false, false]);
        assert_eq!(file, "new\n");
        assert!(made);
        assert!(!no_parent, "a parent is not made");
    }

    /// deny_write in the real sandbox: a protected path not there yet
    /// cannot be made, as a folder or a file, and the folder that held it
    /// is gone after; one whose parent is missing too is not held.
    #[cfg(target_os = "linux")]
    #[test]
    fn missing_protected_paths_cannot_be_made() {
        let root = scratch("protect");
        std::fs::remove_dir_all(root.join(".devixar")).unwrap();
        let settings = SandboxSettings {
            allow_write: Vec::new(),
            deny_write: vec![".devixar".into(), "later.txt".into(), "no/parent".into()],
            ..Default::default()
        };
        let sandbox = Sandbox::new(&settings, &root);
        if !sandbox.active() {
            eprintln!("no sandbox here; skipping");
            _ = std::fs::remove_dir_all(&root);
            return;
        }
        let run = |command: &str| {
            let ok = sandbox.command(command).output().unwrap().status.success();
            sandbox.tidy();
            ok
        };
        assert!(!run("mkdir -p .devixar && echo x > .devixar/tasks.toml"));
        assert!(!run("echo x > later.txt"));
        assert!(!run("mv .devixar elsewhere"));
        assert!(
            run("mkdir -p no/parent && echo x > no/parent/f"),
            "not held"
        );
        assert!(run("echo x > free.txt"));
        assert!(!root.join(".devixar").exists(), "no folder left behind");
        assert!(!root.join("later.txt").exists());
        _ = std::fs::remove_dir_all(&root);
    }

    /// The real sandbox, where this system has one: the project is
    /// writable, the rest of the computer and the protected paths are not,
    /// secrets are hidden, and without network there is none.
    #[cfg(unix)]
    #[test]
    fn commands_in_the_sandbox_write_only_where_allowed() {
        let root = scratch("run");
        let outside = scratch("outside");
        std::fs::write(outside.join("secret"), "s3cret").unwrap();
        std::fs::create_dir_all(root.join("web/form")).unwrap();
        std::fs::write(root.join("web/form/.env"), "s3cret").unwrap();
        let settings = SandboxSettings {
            network: false,
            allow_write: Vec::new(),
            deny_read: vec![
                outside.join("secret").display().to_string(),
                "**/.env".into(),
                "**/form".into(),
            ],
            ..Default::default()
        };
        let sandbox = Sandbox::new(&settings, &root);
        // macOS always has sandbox-exec: not active there is a mistake in
        // the profile, which must not pass as a skipped test.
        assert!(
            sandbox.active() || !cfg!(target_os = "macos"),
            "{:?}",
            sandbox.missing()
        );
        if !sandbox.active() {
            eprintln!("no sandbox here: {:?}; skipping", sandbox.missing());
            return;
        }
        let run = |command: &str| {
            let out = sandbox
                .command(command)
                .current_dir(&root)
                .output()
                .unwrap();
            (
                out.status.success(),
                String::from_utf8_lossy(&out.stdout).trim().to_string(),
            )
        };
        assert!(run("echo hi > made.txt").0);
        assert_eq!(
            std::fs::read_to_string(root.join("made.txt")).unwrap(),
            "hi\n"
        );
        // `outside` is under the temporary folder, which is writable: the
        // home folder is not.
        let home = dirs::home_dir()
            .unwrap()
            .join(format!(".devixar-sandbox-test-{}", std::process::id()));
        assert!(!run(&format!("touch '{}'", home.display())).0);
        assert!(!home.exists());
        assert!(
            !run("touch .devixar/tasks.toml").0,
            "protected in the project"
        );
        let (_, secret) = run(&format!(
            "cat '{}' 2>/dev/null",
            outside.join("secret").display()
        ));
        assert_eq!(secret, "", "a secret reads as empty");
        let (_, secret) = run("cat web/form/.env 2>/dev/null");
        assert_eq!(secret, "", "a file a pattern names reads as empty");
        if cfg!(target_os = "linux") {
            let (_, links) = run("awk 'NR > 2 { print $1 }' /proc/net/dev");
            assert_eq!(links, "lo:", "no network but loopback");
            // Nor a name service to look names up through.
            for dir in NAME_SERVICES.iter().filter(|d| Path::new(d).is_dir()) {
                assert_eq!(run(&format!("ls -A {dir}")).1, "", "{dir}");
            }
        }
        // CI's runners reach the internet: here commands must not, by
        // address or by name (a lookup can carry data out).
        assert!(
            !run("curl -sS -m 10 -o /dev/null http://1.1.1.1").0,
            "no network"
        );
        assert!(
            !run("python3 -c 'import socket; socket.getaddrinfo(\"example.com\", 80)'").0,
            "no names looked up"
        );
        _ = std::fs::remove_dir_all(&root);
        _ = std::fs::remove_dir_all(&outside);
    }
}
