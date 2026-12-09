//! Extensions: folders in `~/.config/devixar/extensions/`, each with an
//! `extension.toml` that adds languages (same format as the built-in
//! `languages.toml`), tasks, documentation sets, hooks (commands run when a
//! file is opened, edited, saved, …) and status bar items (see
//! [`crate::hooks`]). Executable plugins can come later; this format stays
//! valid for them.
//!
//! ```toml
//! name = "laravel"
//! description = "Artisan tasks and Laravel docs"
//!
//! [[language]]          # merged into the language with the same id
//! id = "php"
//! docsets = ["laravel"]
//!
//! [[task]]
//! name = "artisan migrate"
//! command = "php artisan migrate"
//! key = "ctrl-alt-m"
//! ```
//!
//! Settings → Extensions installs them (a git repository is cloned, a
//! folder on this computer is linked), updates, turns off and removes them;
//! [`reload`] applies the change to every window at once.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use gpui_kit::{App, Global};
use serde::Deserialize;

use crate::hooks::{Hook, HookDef, Owned, Status, StatusDef};
use crate::languages::LanguageDef;
use crate::settings::Settings;
use crate::tasks::TaskDef;

const MANIFEST: &str = "extension.toml";

#[derive(Debug, Default, Deserialize)]
struct Manifest {
    #[serde(default)]
    name: String,
    #[serde(default)]
    description: String,
    #[serde(default)]
    language: Vec<LanguageDef>,
    #[serde(default)]
    task: Vec<TaskDef>,
    /// Shown when one of its hooks or status items fails: how to install
    /// or set up what they run.
    #[serde(default)]
    help: String,
    #[serde(default)]
    hook: Vec<HookDef>,
    #[serde(default)]
    status: Vec<StatusDef>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ExtensionInfo {
    pub name: String,
    /// The folder's name in the extensions folder: what turning it off
    /// remembers it by.
    pub folder: String,
    pub description: String,
    pub path: PathBuf,
    pub error: Option<String>,
    /// Not turned off in Settings.
    pub enabled: bool,
    pub languages: usize,
    pub tasks: usize,
    pub hooks: usize,
    pub statuses: usize,
    /// The folder is a link to this one.
    pub linked: Option<PathBuf>,
    /// The git repository it was cloned from.
    pub origin: Option<String>,
}

impl ExtensionInfo {
    /// What it adds: "2 hooks, 1 status bar item".
    pub fn adds(&self) -> String {
        let count = |n: usize, one: &str, many: &str| match n {
            0 => None,
            1 => Some(format!("1 {one}")),
            n => Some(format!("{n} {many}")),
        };
        [
            count(self.languages, "language", "languages"),
            count(self.tasks, "task", "tasks"),
            count(self.hooks, "hook", "hooks"),
            count(self.statuses, "status bar item", "status bar items"),
        ]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(", ")
    }

    /// A clone that `git pull` can update: not a link to a folder of your own.
    pub fn updatable(&self) -> bool {
        self.linked.is_none() && self.path.join(".git").exists()
    }
}

#[derive(Default)]
pub struct Extensions {
    pub loaded: Vec<ExtensionInfo>,
    pub languages: Vec<LanguageDef>,
    pub tasks: Vec<TaskDef>,
    pub hooks: Vec<Hook>,
    pub statuses: Vec<Status>,
}

impl Global for Extensions {}

impl Extensions {
    /// The extensions in the extensions folder; those in `disabled` (by
    /// folder name) are listed but add nothing.
    pub fn load(disabled: &[String]) -> Self {
        Self::load_from(&crate::settings::extensions_dir(), disabled)
    }

    fn load_from(dir: &Path, disabled: &[String]) -> Self {
        let mut this = Self::default();
        let Ok(entries) = std::fs::read_dir(dir) else {
            return this;
        };
        let mut dirs: Vec<PathBuf> = entries
            .flatten()
            .map(|e| e.path())
            // `.installing-…` is a clone in progress.
            .filter(|p| p.is_dir() && !file_name(p).starts_with('.'))
            .collect();
        dirs.sort();
        for path in dirs {
            let manifest_path = path.join(MANIFEST);
            let Ok(text) = std::fs::read_to_string(&manifest_path) else {
                continue;
            };
            let folder = file_name(&path);
            let mut info = ExtensionInfo {
                name: folder.clone(),
                enabled: !disabled.contains(&folder),
                linked: std::fs::read_link(&path).ok(),
                origin: git_origin(&path),
                folder,
                path: path.clone(),
                ..Default::default()
            };
            let manifest = match toml::from_str::<Manifest>(&text) {
                Ok(manifest) => manifest,
                Err(err) => {
                    log::warn!("{}: {err}", manifest_path.display());
                    info.error = Some(err.to_string());
                    this.loaded.push(info);
                    continue;
                }
            };
            if !manifest.name.is_empty() {
                info.name = manifest.name.clone();
            }
            info.description = manifest.description.clone();
            info.languages = manifest.language.len();
            info.tasks = manifest.task.len();
            info.hooks = manifest.hook.len();
            info.statuses = manifest.status.len();
            if info.enabled {
                this.add(&info, manifest);
            }
            this.loaded.push(info);
        }
        this
    }

    fn add(&mut self, info: &ExtensionInfo, manifest: Manifest) {
        let name = &info.name;
        for mut task in manifest.task {
            if task.group.is_empty() {
                task.group = name.clone();
            }
            if task.kind == crate::tasks::TaskKind::Other {
                task.kind = crate::tasks::TaskKind::from_name(&task.name);
            }
            self.tasks.push(task);
        }
        self.languages.extend(manifest.language);
        let owned = |def| Owned {
            extension: name.clone(),
            dir: info.path.clone(),
            help: manifest.help.trim().to_string(),
            def,
        };
        self.hooks.extend(manifest.hook.into_iter().map(owned));
        let owned = |def| Owned {
            extension: name.clone(),
            dir: info.path.clone(),
            help: manifest.help.trim().to_string(),
            def,
        };
        self.statuses.extend(manifest.status.into_iter().map(owned));
    }

    pub fn global(cx: &App) -> &Self {
        cx.global::<Self>()
    }
}

/// Loads the extensions again and applies them: languages and their
/// servers and docsets, tasks, hooks and status items, in every window.
pub fn reload(cx: &mut App) {
    let settings = Settings::global(cx);
    let extensions = Extensions::load(&settings.disabled_extensions);
    let mut languages = crate::languages::Languages::builtin();
    languages.extend(extensions.languages.clone());
    for problem in languages.set_associations(&settings.file_associations) {
        log::warn!("file_associations: {problem}");
    }
    cx.set_global(languages);
    cx.set_global(extensions);
}

/// Turns extension `folder` on or off, and applies it.
pub fn set_enabled(folder: &str, enabled: bool, cx: &mut App) -> Result<(), String> {
    let mut disabled = Settings::global(cx).disabled_extensions.clone();
    disabled.retain(|f| f != folder);
    if !enabled {
        disabled.push(folder.to_string());
        disabled.sort();
    }
    Settings::set("disabled_extensions", toml_edit::Array::from_iter(disabled))?;
    cx.set_global(Settings::load());
    reload(cx);
    Ok(())
}

// ------------------------------------------------- install, update, remove

/// Installs the extension at `source`, a git URL (cloned) or a folder on
/// this computer (linked; copied on Windows), into the extensions folder.
/// Returns its name. Blocks: run it in the background.
pub fn install(source: &str) -> Result<String, String> {
    install_into(source, &crate::settings::extensions_dir())
}

fn install_into(source: &str, dir: &Path) -> Result<String, String> {
    let source = source.trim();
    if source.is_empty() {
        return Err("Paste a git URL or the path of a folder.".into());
    }
    std::fs::create_dir_all(dir).map_err(|err| format!("{}: {err}", dir.display()))?;
    let folder = expand_home(source);
    if folder.is_dir() {
        return link(&folder, dir);
    }
    match git_url(source) {
        Some(url) => clone(&url, dir),
        None => Err(format!(
            "{source} is neither a folder on this computer nor a git URL."
        )),
    }
}

/// `source` as a URL git clones: `https://…`, `git@host:…`, `ssh://…`, or
/// `github.com/owner/repo` without its `https://`.
fn git_url(source: &str) -> Option<String> {
    let schemes = ["https://", "http://", "ssh://", "git://", "file://", "git@"];
    if schemes.iter().any(|s| source.starts_with(s)) {
        return Some(source.to_string());
    }
    let hosts = [
        "github.com/",
        "gitlab.com/",
        "codeberg.org/",
        "bitbucket.org/",
    ];
    hosts
        .iter()
        .any(|h| source.starts_with(h))
        .then(|| format!("https://{source}"))
}

fn clone(url: &str, dir: &Path) -> Result<String, String> {
    let git = crate::languages::which("git")
        .ok_or("git was not found. Install it, or clone the repository into the extensions folder yourself.")?;
    let staging = dir.join(format!(".installing-{}", std::process::id()));
    _ = std::fs::remove_dir_all(&staging);
    let mut command = Command::new(git);
    command
        .args(["clone", "--depth", "1", "--", url])
        .arg(&staging);
    run_git(command)?;
    let placed = place(&staging, dir, url);
    match &placed {
        Ok(target) => {
            if let Err(err) = std::fs::rename(&staging, target) {
                _ = std::fs::remove_dir_all(&staging);
                return Err(format!("{}: {err}", target.display()));
            }
        }
        Err(_) => _ = std::fs::remove_dir_all(&staging),
    }
    placed.and_then(|target| manifest_name(&target))
}

fn link(source: &Path, dir: &Path) -> Result<String, String> {
    let source = source
        .canonicalize()
        .map_err(|err| format!("{}: {err}", source.display()))?;
    if dir.canonicalize().is_ok_and(|dir| source.starts_with(dir)) {
        return Err("That folder is in the extensions folder already.".into());
    }
    let target = place(&source, dir, &source.to_string_lossy())?;
    #[cfg(unix)]
    std::os::unix::fs::symlink(&source, &target)
        .map_err(|err| format!("{}: {err}", target.display()))?;
    #[cfg(not(unix))]
    copy_dir(&source, &target).map_err(|err| format!("{}: {err}", target.display()))?;
    manifest_name(&target)
}

/// Where the extension in `folder` goes in `dir`: a folder named after it,
/// or after `source` when it has no name. Taken already is an error.
fn place(folder: &Path, dir: &Path, source: &str) -> Result<PathBuf, String> {
    let name = manifest_name(folder)?;
    let base = source
        .trim_end_matches(['/', '\\'])
        .rsplit(['/', '\\', ':'])
        .next()
        .unwrap_or_default()
        .trim_end_matches(".git");
    let folder_name = folder_name(&name).or_else(|| folder_name(base));
    let Some(folder_name) = folder_name else {
        return Err("The extension has no name.".into());
    };
    let target = dir.join(&folder_name);
    if target.symlink_metadata().is_ok() {
        return Err(format!(
            "An extension is installed as “{folder_name}” already: remove it first."
        ));
    }
    Ok(target)
}

/// The extension's name, from its `extension.toml`, which must be valid.
fn manifest_name(folder: &Path) -> Result<String, String> {
    let text = std::fs::read_to_string(folder.join(MANIFEST))
        .map_err(|_| "It has no extension.toml: is it a Devixar extension?".to_string())?;
    let manifest: Manifest =
        toml::from_str(&text).map_err(|err| format!("Its extension.toml: {err}"))?;
    Ok(if manifest.name.is_empty() {
        file_name(folder)
    } else {
        manifest.name
    })
}

/// `name` as a folder name: letters, digits, `-`, `_` and `.`.
fn folder_name(name: &str) -> Option<String> {
    let mut out = String::new();
    for c in name.trim().chars() {
        if c.is_alphanumeric() || matches!(c, '-' | '_' | '.') {
            out.push(c);
        } else if !out.ends_with('-') {
            out.push('-');
        }
    }
    let out = out.trim_matches(['-', '.']).to_string();
    (!out.is_empty()).then_some(out)
}

/// Pulls the newest version of a cloned extension. Returns what git said.
/// Blocks: run it in the background.
pub fn update(path: &Path) -> Result<String, String> {
    let git = crate::languages::which("git").ok_or("git was not found.")?;
    let mut command = Command::new(git);
    command.arg("-C").arg(path).args(["pull", "--ff-only"]);
    run_git(command).map(|out| {
        out.lines()
            .map(str::trim)
            .find(|l| !l.is_empty())
            .unwrap_or("Updated.")
            .to_string()
    })
}

/// Removes an extension: a link goes, the folder it leads to stays; a
/// folder goes to the trash when possible.
pub fn remove(info: &ExtensionInfo, cx: &mut App) -> Result<(), String> {
    if info.linked.is_some() {
        std::fs::remove_file(&info.path)
            .or_else(|_| std::fs::remove_dir(&info.path))
            .map_err(|err| format!("{}: {err}", info.path.display()))?;
    } else {
        crate::project_panel::delete_path(&info.path)?;
    }
    if Settings::global(cx)
        .disabled_extensions
        .contains(&info.folder)
    {
        set_enabled(&info.folder, true, cx)?;
    } else {
        reload(cx);
    }
    Ok(())
}

fn run_git(mut command: Command) -> Result<String, String> {
    command
        .env("GIT_TERMINAL_PROMPT", "0")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    crate::platform::no_console_window(&mut command);
    let output = command.output().map_err(|err| format!("git: {err}"))?;
    if output.status.success() {
        return Ok(String::from_utf8_lossy(&output.stdout).into_owned());
    }
    let stderr = String::from_utf8_lossy(&output.stderr);
    let lines: Vec<&str> = stderr
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect();
    let tail = lines[lines.len().saturating_sub(3)..].join("\n");
    Err(if tail.is_empty() {
        "git failed.".to_string()
    } else {
        tail
    })
}

/// The URL of the `origin` remote, from the clone's `.git/config`.
fn git_origin(path: &Path) -> Option<String> {
    let config = std::fs::read_to_string(path.join(".git").join("config")).ok()?;
    let mut in_origin = false;
    for line in config.lines().map(str::trim) {
        if line.starts_with('[') {
            in_origin = line == "[remote \"origin\"]";
        } else if in_origin
            && let Some((key, value)) = line.split_once('=')
            && key.trim() == "url"
        {
            return Some(value.trim().to_string());
        }
    }
    None
}

#[cfg(not(unix))]
fn copy_dir(from: &Path, to: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(to)?;
    for entry in std::fs::read_dir(from)? {
        let entry = entry?;
        let target = to.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            copy_dir(&entry.path(), &target)?;
        } else {
            std::fs::copy(entry.path(), target)?;
        }
    }
    Ok(())
}

fn expand_home(path: &str) -> PathBuf {
    match path
        .strip_prefix("~/")
        .or_else(|| path.strip_prefix("~\\"))
        .zip(dirs::home_dir())
    {
        Some((rest, home)) => home.join(rest),
        None => PathBuf::from(path),
    }
}

fn file_name(path: &Path) -> String {
    path.file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("devixar-extensions-{name}-{}", std::process::id()));
        _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn write(dir: &Path, folder: &str, manifest: &str) -> PathBuf {
        let path = dir.join(folder);
        std::fs::create_dir_all(&path).unwrap();
        std::fs::write(path.join(MANIFEST), manifest).unwrap();
        path
    }

    #[test]
    fn parses_manifest() {
        let manifest: Manifest = toml::from_str(
            "name = \"x\"\n[[language]]\nid = \"php\"\ndocsets = [\"laravel\"]\n[[task]]\nname = \"t\"\ncommand = \"echo\"\nkey = \"ctrl-alt-t\"\n",
        )
        .unwrap();
        assert_eq!(manifest.language[0].docsets, vec!["laravel"]);
        assert_eq!(manifest.task[0].key.as_deref(), Some("ctrl-alt-t"));
    }

    #[test]
    fn a_turned_off_extension_is_listed_but_adds_nothing() {
        let dir = temp("load");
        let hook = "[[hook]]\non = [\"save\"]\ncommand = \"x\"\n";
        write(&dir, "a", &format!("name = \"Alpha\"\n{hook}"));
        write(
            &dir,
            "b",
            &format!("description = \"Beta\"\n{hook}[[task]]\nname = \"t\"\ncommand = \"echo\"\n"),
        );
        write(&dir, "broken", "name = ");
        write(&dir, ".installing-1", hook);
        std::fs::create_dir_all(dir.join("empty")).unwrap();
        let extensions = Extensions::load_from(&dir, &["b".to_string()]);
        let names: Vec<(&str, &str, bool)> = extensions
            .loaded
            .iter()
            .map(|e| (e.name.as_str(), e.folder.as_str(), e.enabled))
            .collect();
        assert_eq!(
            names,
            [
                ("Alpha", "a", true),
                ("b", "b", false),
                ("broken", "broken", true)
            ]
        );
        assert!(extensions.loaded[2].error.is_some());
        assert_eq!(extensions.loaded[1].adds(), "1 task, 1 hook");
        assert_eq!(extensions.hooks.len(), 1);
        assert_eq!(extensions.hooks[0].extension, "Alpha");
        assert!(extensions.tasks.is_empty());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn recognizes_git_urls() {
        assert_eq!(
            git_url("https://github.com/valicm/devixar-wakatime").as_deref(),
            Some("https://github.com/valicm/devixar-wakatime")
        );
        assert_eq!(
            git_url("github.com/valicm/devixar-wakatime").as_deref(),
            Some("https://github.com/valicm/devixar-wakatime")
        );
        assert!(git_url("git@github.com:valicm/devixar-wakatime.git").is_some());
        assert_eq!(git_url("wakatime"), None);
        assert_eq!(git_url("/home/me/ext"), None);
    }

    #[test]
    fn names_folders() {
        assert_eq!(folder_name("wakatime").as_deref(), Some("wakatime"));
        assert_eq!(folder_name("My Ext / 2").as_deref(), Some("My-Ext-2"));
        assert_eq!(folder_name(" ..").as_deref(), None);
    }

    #[test]
    fn reads_the_origin_of_a_clone() {
        let dir = temp("origin");
        std::fs::create_dir_all(dir.join(".git")).unwrap();
        std::fs::write(
            dir.join(".git/config"),
            "[core]\n\tbare = false\n[remote \"upstream\"]\n\turl = https://a\n[remote \"origin\"]\n\turl = https://github.com/valicm/devixar-wakatime\n\tfetch = +refs/heads/*:refs/remotes/origin/*\n",
        )
        .unwrap();
        assert_eq!(
            git_origin(&dir).as_deref(),
            Some("https://github.com/valicm/devixar-wakatime")
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn installs_a_folder_by_linking_it() {
        let dir = temp("install");
        let extensions = dir.join("extensions");
        let source = write(&dir, "devixar-wakatime", "name = \"wakatime\"\n");
        assert_eq!(
            install_into(&source.to_string_lossy(), &extensions).unwrap(),
            "wakatime"
        );
        let loaded = Extensions::load_from(&extensions, &[]);
        assert_eq!(loaded.loaded[0].folder, "wakatime");
        if cfg!(unix) {
            assert_eq!(
                loaded.loaded[0].linked.as_deref(),
                Some(source.canonicalize().unwrap().as_path())
            );
        }
        assert!(!loaded.loaded[0].updatable());
        // Twice is an error, and so is a folder that is no extension.
        let again = install_into(&source.to_string_lossy(), &extensions).unwrap_err();
        assert!(again.contains("already"), "{again}");
        std::fs::create_dir_all(dir.join("plain")).unwrap();
        let plain = install_into(&dir.join("plain").to_string_lossy(), &extensions).unwrap_err();
        assert!(plain.contains("no extension.toml"), "{plain}");
        let nothing = install_into("nothing-here", &extensions).unwrap_err();
        assert!(nothing.contains("neither"), "{nothing}");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
