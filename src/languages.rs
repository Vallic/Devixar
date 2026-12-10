//! Languages: file detection, comment tokens, language servers, docsets.
//!
//! The built-in definitions live in `assets/languages.toml`. Extensions add
//! languages or extend these with the same schema.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use gpui_kit::{App, Global};
use serde::{Deserialize, Serialize};

const BUILTIN: &str = include_str!("../assets/languages.toml");

#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq)]
pub struct ServerDef {
    pub command: String,
    #[serde(default)]
    pub args: Vec<String>,
    /// Commands that install it, in order of preference: the first whose
    /// program is on PATH is offered as the Install button. One string or a
    /// list.
    #[serde(default, deserialize_with = "one_or_many")]
    pub install: Vec<String>,
    /// How to install it by hand, shown with the commands.
    #[serde(default)]
    pub install_help: String,
    /// A release that is a single executable, which Devixar can download
    /// itself (`devixar --install-server NAME`).
    #[serde(default)]
    pub download: Option<Download>,
    /// A server only some versions of its program have (`tsc --lsp`, from
    /// TypeScript 7 on): when it will not start, that is not reported as a
    /// failure, and the language's other servers are the ones to install.
    #[serde(default)]
    pub optional: bool,
    /// Ask for completions only while the server is not indexing.
    /// intelephense, asked during its first indexing of a project, answers
    /// nothing to any completion for the rest of its run.
    #[serde(default)]
    pub wait_for_index: bool,
}

/// A language server released as one executable per platform.
#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq)]
pub struct Download {
    /// The download URL; `{asset}` is replaced with this platform's asset.
    pub url: String,
    /// Asset names keyed `os-arch`, as Rust names them: `linux-x86_64`,
    /// `linux-aarch64`, `macos-aarch64`, `windows-x86_64`, …
    pub assets: BTreeMap<String, String>,
}

impl Download {
    /// The URL for the platform Devixar runs on, if there is an asset for it.
    pub fn url_here(&self) -> Option<String> {
        let key = format!("{}-{}", std::env::consts::OS, std::env::consts::ARCH);
        self.assets
            .get(&key)
            .map(|asset| self.url.replace("{asset}", asset))
    }
}

/// A way to install a missing server that can run on this computer.
#[derive(Clone, Debug, PartialEq)]
pub struct Installer {
    /// The shell command, run as a terminal task.
    pub command: String,
    /// Devixar downloads the server itself.
    pub downloads: bool,
}

impl ServerDef {
    /// The first install command whose program is on PATH, else Devixar's
    /// own download when there is one for this platform.
    pub fn installer(&self) -> Option<Installer> {
        let runnable = self.install.iter().find(|command| {
            let mut words = command.split_whitespace();
            let program = match words.next() {
                Some("sudo") => words.next(),
                first => first,
            };
            program.is_some_and(|p| which(p).is_some())
        });
        if let Some(command) = runnable {
            return Some(Installer {
                command: command.clone(),
                downloads: false,
            });
        }
        self.download.as_ref()?.url_here()?;
        let exe = std::env::current_exe().ok()?;
        Some(Installer {
            command: crate::platform::command_line(
                &exe.to_string_lossy(),
                &["--install-server", &self.command],
            ),
            downloads: true,
        })
    }

    /// Every way to install it, for the reader: the commands, then the help.
    pub fn install_ways(&self) -> String {
        let mut ways = self.install.clone();
        if !self.install_help.is_empty() {
            ways.push(self.install_help.clone());
        }
        ways.join(", or ")
    }
}

/// Where Devixar puts the language servers it downloads.
pub fn servers_dir() -> PathBuf {
    crate::settings::data_dir().join("servers").join("bin")
}

fn one_or_many<'de, D: serde::Deserializer<'de>>(deserializer: D) -> Result<Vec<String>, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum OneOrMany {
        One(String),
        Many(Vec<String>),
    }
    Ok(match OneOrMany::deserialize(deserializer)? {
        OneOrMany::One(s) if s.is_empty() => Vec::new(),
        OneOrMany::One(s) => vec![s],
        OneOrMany::Many(v) => v,
    })
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
pub struct LanguageDef {
    pub id: String,
    #[serde(default)]
    pub name: String,
    /// Highlighter grammar name; `id` when empty.
    #[serde(default)]
    pub grammar: String,
    #[serde(default)]
    pub extensions: Vec<String>,
    #[serde(default)]
    pub filenames: Vec<String>,
    #[serde(default)]
    pub line_comment: Option<String>,
    #[serde(default)]
    pub block_comment: Option<(String, String)>,
    #[serde(default)]
    pub lsp_language_id: String,
    #[serde(default)]
    pub docsets: Vec<String>,
    #[serde(default)]
    pub run_file: Option<String>,
    /// "tab" for languages indented with tabs; spaces otherwise.
    #[serde(default)]
    pub indent: Option<String>,
    #[serde(default)]
    pub servers: Vec<ServerDef>,
}

impl LanguageDef {
    pub fn grammar(&self) -> &str {
        if self.grammar.is_empty() {
            &self.id
        } else {
            &self.grammar
        }
    }

    pub fn display_name(&self) -> &str {
        if self.name.is_empty() {
            &self.id
        } else {
            &self.name
        }
    }

    pub fn lsp_language_id(&self) -> &str {
        if self.lsp_language_id.is_empty() {
            &self.id
        } else {
            &self.lsp_language_id
        }
    }

    pub fn uses_tabs(&self) -> bool {
        self.indent.as_deref() == Some("tab")
    }

    /// Merges an extension's definition of the same language into this one:
    /// lists are extended (the extension's servers first, so they win), and
    /// scalar fields are replaced when the extension sets them.
    pub fn merge(&mut self, other: &LanguageDef) {
        if !other.name.is_empty() {
            self.name = other.name.clone();
        }
        if !other.grammar.is_empty() {
            self.grammar = other.grammar.clone();
        }
        if !other.lsp_language_id.is_empty() {
            self.lsp_language_id = other.lsp_language_id.clone();
        }
        for ext in &other.extensions {
            if !self.extensions.contains(ext) {
                self.extensions.push(ext.clone());
            }
        }
        for name in &other.filenames {
            if !self.filenames.contains(name) {
                self.filenames.push(name.clone());
            }
        }
        for docset in &other.docsets {
            if !self.docsets.contains(docset) {
                self.docsets.push(docset.clone());
            }
        }
        if other.line_comment.is_some() {
            self.line_comment = other.line_comment.clone();
        }
        if other.block_comment.is_some() {
            self.block_comment = other.block_comment.clone();
        }
        if other.run_file.is_some() {
            self.run_file = other.run_file.clone();
        }
        if other.indent.is_some() {
            self.indent = other.indent.clone();
        }
        let mut servers = other.servers.clone();
        servers.extend(
            self.servers
                .iter()
                .filter(|s| !other.servers.contains(s))
                .cloned(),
        );
        self.servers = servers;
    }
}

#[derive(Deserialize)]
struct LanguageFile {
    #[serde(default)]
    language: Vec<LanguageDef>,
}

pub fn parse_languages(toml_text: &str) -> anyhow::Result<Vec<LanguageDef>> {
    Ok(toml::from_str::<LanguageFile>(toml_text)?.language)
}

#[derive(Clone, Default)]
pub struct Languages {
    defs: Vec<Arc<LanguageDef>>,
    /// Every definition's extensions as file name endings (`.blade.php`),
    /// lower case, with the index of its definition: longest first, in the
    /// definitions' order among those of one length.
    suffixes: Vec<(String, usize)>,
    /// From the `file_associations` setting: (pattern, matcher, language id).
    associations: Vec<(String, globset::GlobMatcher, String)>,
}

impl Global for Languages {}

impl Languages {
    pub fn builtin() -> Self {
        let defs = parse_languages(BUILTIN).expect("assets/languages.toml is valid");
        let mut languages = Self {
            defs: defs.into_iter().map(Arc::new).collect(),
            suffixes: Vec::new(),
            associations: Vec::new(),
        };
        languages.index_suffixes();
        languages
    }

    /// Fills `suffixes`, which `for_path` goes through for each file.
    fn index_suffixes(&mut self) {
        self.suffixes = self
            .defs
            .iter()
            .enumerate()
            .flat_map(|(ix, def)| {
                def.extensions
                    .iter()
                    .map(move |ext| (format!(".{}", ext.to_ascii_lowercase()), ix))
            })
            .collect();
        // Stable: among endings of one length, the first definition wins.
        self.suffixes
            .sort_by_key(|(suffix, _)| std::cmp::Reverse(suffix.len()));
    }

    /// Sets the user's file associations, pattern → language id. A pattern
    /// without a slash matches file names (`*.install`, `Jenkinsfile`);
    /// with one, it matches the end of the path (`templates/*.html`).
    /// Invalid patterns and unknown languages are skipped and returned.
    pub fn set_associations<'a>(
        &mut self,
        map: impl IntoIterator<Item = (&'a String, &'a String)>,
    ) -> Vec<String> {
        let mut problems = Vec::new();
        self.associations.clear();
        for (pattern, id) in map {
            if self.get(id).is_none() {
                problems.push(format!("{pattern}: no language “{id}”"));
                continue;
            }
            let glob = if pattern.contains('/') {
                format!("**/{}", pattern.trim_start_matches('/'))
            } else {
                pattern.clone()
            };
            match globset::GlobBuilder::new(&glob)
                .literal_separator(pattern.contains('/'))
                .case_insensitive(true)
                .build()
            {
                Ok(g) => self
                    .associations
                    .push((pattern.clone(), g.compile_matcher(), id.clone())),
                Err(err) => problems.push(format!("{pattern}: {err}")),
            }
        }
        // The most specific pattern first: longer ones before shorter.
        self.associations
            .sort_by_key(|(pattern, _, _)| std::cmp::Reverse(pattern.len()));
        problems
    }

    /// Adds or merges definitions, as an extension contributes them.
    pub fn extend(&mut self, defs: impl IntoIterator<Item = LanguageDef>) {
        for def in defs {
            match self.defs.iter_mut().find(|d| d.id == def.id) {
                Some(existing) => Arc::make_mut(existing).merge(&def),
                None => self.defs.push(Arc::new(def)),
            }
        }
        self.index_suffixes();
    }

    pub fn all(&self) -> &[Arc<LanguageDef>] {
        &self.defs
    }

    pub fn get(&self, id: &str) -> Option<Arc<LanguageDef>> {
        self.defs.iter().find(|d| d.id == id).cloned()
    }

    pub fn for_path(&self, path: &Path) -> Option<Arc<LanguageDef>> {
        let file_name = path.file_name()?.to_str()?;
        for (pattern, matcher, id) in &self.associations {
            let subject = if pattern.contains('/') {
                path
            } else {
                Path::new(file_name)
            };
            if matcher.is_match(subject) {
                return self.get(id);
            }
        }
        if let Some(def) = self
            .defs
            .iter()
            .find(|d| d.filenames.iter().any(|f| f == file_name))
        {
            return Some(def.clone());
        }
        let lower = file_name.to_ascii_lowercase();
        // Longest matching extension first, so `blade.php` beats `php`.
        if let Some((_, ix)) = self
            .suffixes
            .iter()
            .find(|(suffix, _)| lower.ends_with(suffix.as_str()))
        {
            return Some(self.defs[*ix].clone());
        }
        if lower.starts_with("dockerfile") {
            return self.get("dockerfile");
        }
        // .env.local, .env.production, …
        if lower.starts_with(".env.") {
            return self.get("dotenv");
        }
        if is_nginx_config(path, &lower) {
            return self.get("nginx");
        }
        if is_quadlet(path, &lower) {
            return self.get("ini");
        }
        None
    }

    pub fn global(cx: &App) -> &Self {
        cx.global::<Self>()
    }
}

/// `.conf` files named for nginx or kept in a folder named for it, such as
/// DDEV's `.ddev/nginx_full/nginx-site.conf` or `/etc/nginx/conf.d/*.conf`,
/// and the extensionless files of `sites-available`.
fn is_nginx_config(path: &Path, lower_name: &str) -> bool {
    let conf = lower_name.ends_with(".conf") || lower_name.ends_with(".conf.template");
    let in_nginx_dir = path
        .parent()
        .into_iter()
        .flat_map(|p| p.components())
        .any(|c| {
            c.as_os_str()
                .to_string_lossy()
                .to_ascii_lowercase()
                .contains("nginx")
        });
    let sites = path
        .parent()
        .and_then(|p| p.file_name())
        .is_some_and(|d| d == "sites-available" || d == "sites-enabled");
    (conf && (in_nginx_dir || lower_name.contains("nginx"))) || (sites && !lower_name.contains('.'))
}

/// Podman Quadlet units: `.container` anywhere; `.pod`, `.volume`,
/// `.network`, `.kube`, `.image` and `.build` in a `systemd` or `quadlet`
/// folder (such as `~/.config/containers/systemd`), since Perl's `.pod` and
/// Meson's `meson.build` share those extensions.
fn is_quadlet(path: &Path, lower_name: &str) -> bool {
    let Some((_, ext)) = lower_name.rsplit_once('.') else {
        return false;
    };
    if ext == "container" {
        return true;
    }
    matches!(
        ext,
        "pod" | "volume" | "network" | "kube" | "image" | "build"
    ) && path
        .parent()
        .into_iter()
        .flat_map(|p| p.components())
        .any(|c| {
            let c = c.as_os_str().to_string_lossy().to_ascii_lowercase();
            c == "systemd" || c.contains("quadlet")
        })
}

/// Finds an executable on PATH.
pub fn which(command: &str) -> Option<std::path::PathBuf> {
    let path = Path::new(command);
    if path.is_absolute() {
        return path.is_file().then(|| path.to_path_buf());
    }
    let mut dirs: Vec<std::path::PathBuf> = std::env::var_os("PATH")
        .map(|p| std::env::split_paths(&p).collect())
        .unwrap_or_default();
    // Language servers Devixar downloaded itself.
    dirs.push(servers_dir());
    // Tools installed per user are often missing from a desktop session's PATH.
    if let Some(home) = dirs::home_dir() {
        for extra in [
            ".local/bin",
            ".cargo/bin",
            "go/bin",
            ".composer/vendor/bin",
            ".config/composer/vendor/bin",
            ".npm-global/bin",
            ".bun/bin",
            ".deno/bin",
            // Coding agents that install into their own folders.
            ".claude/local",
            ".kimi-code/bin",
            ".opencode/bin",
            ".amp/bin",
            // wakatime-cli, as WakaTime's editor plugins install it.
            ".wakatime",
        ] {
            dirs.push(home.join(extra));
        }
        // nvm's Node versions keep global npm packages in their own folders.
        if let Ok(entries) = std::fs::read_dir(home.join(".nvm/versions/node")) {
            let mut versions: Vec<_> = entries.flatten().map(|e| e.path().join("bin")).collect();
            versions.sort();
            dirs.extend(versions.into_iter().rev());
        }
    }
    // Homebrew's folders, for a macOS app started without them on PATH.
    if cfg!(target_os = "macos") {
        dirs.push("/opt/homebrew/bin".into());
        dirs.push("/usr/local/bin".into());
    }
    // Windows runs `name.exe`, `name.cmd` (npm's shims), … for `name`.
    let names: Vec<String> = if cfg!(windows) && Path::new(command).extension().is_none() {
        let exts = std::env::var("PATHEXT").unwrap_or_else(|_| ".COM;.EXE;.BAT;.CMD".into());
        exts.split(';')
            .filter(|e| !e.is_empty())
            .map(|e| format!("{command}{}", e.to_ascii_lowercase()))
            .collect()
    } else {
        vec![command.to_string()]
    };
    dirs.into_iter()
        .flat_map(|dir| {
            names
                .iter()
                .map(move |name| dir.join(name))
                .collect::<Vec<_>>()
        })
        .find(|candidate| candidate.is_file())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builtin_languages_parse() {
        let langs = Languages::builtin();
        for id in [
            "php",
            "javascript",
            "typescript",
            "python",
            "go",
            "rust",
            "c",
            "bash",
            "sql",
            "css",
            "html",
        ] {
            assert!(langs.get(id).is_some(), "missing {id}");
        }
    }

    #[test]
    fn detects_by_extension_and_name() {
        let langs = Languages::builtin();
        assert_eq!(langs.for_path(Path::new("/a/b.rs")).unwrap().id, "rust");
        assert_eq!(langs.for_path(Path::new("Makefile")).unwrap().id, "make");
        assert_eq!(langs.for_path(Path::new("x.blade.php")).unwrap().id, "html");
        assert_eq!(langs.for_path(Path::new("x.PHP")).unwrap().id, "php");
        assert!(langs.for_path(Path::new("x.unknown")).is_none());
        let id = |p: &str| {
            langs
                .for_path(Path::new(p))
                .map(|l| l.id.clone())
                .unwrap_or_default()
        };
        assert_eq!(id("Dockerfile"), "dockerfile");
        assert_eq!(id("Dockerfile.dev"), "dockerfile");
        assert_eq!(id("app/.env"), "dotenv");
        assert_eq!(id("app/.env.local"), "dotenv");
        assert_eq!(id(".envrc"), "bash");
        assert_eq!(id(".ddev/php/xdebug.ini"), "ini");
        assert_eq!(id(".editorconfig"), "ini");
        assert_eq!(id(".ddev/nginx_full/nginx-site.conf"), "nginx");
        assert_eq!(id("docker/nginx/default.conf.template"), "nginx");
        assert_eq!(id("/etc/nginx/sites-available/example"), "nginx");
        assert_eq!(id("nginx.conf"), "nginx");
        assert_eq!(id("supervisor/app.conf"), "");
        assert_eq!(id("Containerfile"), "dockerfile");
        assert_eq!(id("deploy/web.container"), "ini");
        assert_eq!(id("/home/u/.config/containers/systemd/data.volume"), "ini");
        assert_eq!(id("meson.build"), "");
        assert_eq!(id("lib/Foo.pod"), "");
    }

    #[test]
    fn install_takes_one_command_or_a_list() {
        let defs = parse_languages(
            r#"
            [[language]]
            id = "a"
            servers = [{ command = "x", install = "npm install -g x" }, { command = "y", install = ["brew install y", "pipx install y"] }, { command = "z" }]
            "#,
        )
        .unwrap();
        let servers = &defs[0].servers;
        assert_eq!(servers[0].install, vec!["npm install -g x"]);
        assert_eq!(servers[1].install, vec!["brew install y", "pipx install y"]);
        assert!(servers[2].install.is_empty());
    }

    /// Install commands run in a terminal: no prose that only reads like one.
    #[test]
    fn builtin_install_commands_are_commands() {
        let programs = [
            "npm", "pip", "pipx", "go", "rustup", "cargo", "composer", "brew", "gem", "dotnet",
            "cs", "dnf", "apt", "pacman",
        ];
        for language in Languages::builtin().all() {
            for server in &language.servers {
                for command in &server.install {
                    let mut words = command.split_whitespace();
                    let program = match words.next() {
                        Some("sudo") => words.next(),
                        first => first,
                    };
                    assert!(
                        program.is_some_and(|p| programs.contains(&p))
                            && !command.contains(", or")
                            && !command.contains('#'),
                        "{}: {command:?} is not a command",
                        server.command
                    );
                }
                if let Some(download) = &server.download {
                    assert!(
                        download.url.starts_with("https://") && download.url.contains("{asset}"),
                        "{}",
                        server.command
                    );
                    for key in download.assets.keys() {
                        let (os, arch) = key.split_once('-').unwrap();
                        assert!(
                            ["linux", "macos", "windows"].contains(&os)
                                && ["x86_64", "aarch64"].contains(&arch),
                            "{key}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn falls_back_to_devixars_download() {
        let here = format!("{}-{}", std::env::consts::OS, std::env::consts::ARCH);
        let server = ServerDef {
            command: "marksman".into(),
            install: vec!["no-such-package-manager-xyz install marksman".into()],
            download: Some(Download {
                url: "https://example.com/{asset}".into(),
                assets: [(here, "marksman-here".to_string())].into(),
            }),
            ..Default::default()
        };
        assert_eq!(
            server.download.as_ref().unwrap().url_here().as_deref(),
            Some("https://example.com/marksman-here")
        );
        let installer = server.installer().unwrap();
        assert!(installer.downloads);
        // Quoted for the system's shell: `'…/devixar' --install-server marksman`, or in
        // PowerShell `& '…\devixar.exe' '--install-server' 'marksman'`.
        let exe = std::env::current_exe().unwrap();
        assert_eq!(
            installer.command,
            crate::platform::command_line(
                &exe.to_string_lossy(),
                &["--install-server", "marksman"]
            )
        );
        // Nothing to run and nothing to download: no button.
        let manual = ServerDef {
            download: None,
            install_help: "see the website".into(),
            ..server
        };
        assert_eq!(manual.installer(), None);
        assert_eq!(
            manual.install_ways(),
            "no-such-package-manager-xyz install marksman, or see the website"
        );
    }

    #[test]
    fn extension_servers_come_first() {
        let mut langs = Languages::builtin();
        langs.extend([LanguageDef {
            id: "php".into(),
            servers: vec![ServerDef {
                command: "phpactor".into(),
                args: vec!["language-server".into()],
                install: vec!["composer global require phpactor/phpactor".into()],
                ..Default::default()
            }],
            ..Default::default()
        }]);
        let php = langs.get("php").unwrap();
        assert_eq!(php.servers[0].command, "phpactor");
        assert_eq!(php.servers.len(), 2);
    }
}

#[cfg(test)]
mod association_tests {
    use super::Languages;
    use std::path::Path;

    #[test]
    fn associations_win_over_extensions() {
        let mut languages = Languages::builtin();
        let map: std::collections::BTreeMap<String, String> = [
            ("*.install".to_string(), "php".to_string()),
            ("Jenkinsfile".to_string(), "kotlin".to_string()),
            ("templates/*.html".to_string(), "php".to_string()),
            ("*.x".to_string(), "nope".to_string()),
        ]
        .into();
        let problems = languages.set_associations(&map);
        assert_eq!(problems.len(), 1);
        let id = |p: &str| languages.for_path(Path::new(p)).map(|l| l.id.clone());
        assert_eq!(id("/p/my.install").as_deref(), Some("php"));
        assert_eq!(id("/p/Jenkinsfile").as_deref(), Some("kotlin"));
        assert_eq!(id("/p/theme/templates/page.html").as_deref(), Some("php"));
        assert_eq!(id("/p/other/page.html").as_deref(), Some("html"));
        assert_eq!(id("/p/style.scss").as_deref(), Some("scss"));
        assert_eq!(id("/p/style.sass").as_deref(), Some("sass"));
    }
}
