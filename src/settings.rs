//! User settings (`settings.toml`), folders, and the saved session.

use std::path::{Path, PathBuf};

use gpui_kit::{App, Global};
use serde::{Deserialize, Serialize};

use crate::APP_NAME;

pub fn config_dir() -> PathBuf {
    dirs::config_dir()
        .unwrap_or_else(|| PathBuf::from(".config"))
        .join(APP_NAME)
}

pub fn data_dir() -> PathBuf {
    dirs::data_dir()
        .unwrap_or_else(|| PathBuf::from(".local/share"))
        .join(APP_NAME)
}

pub fn settings_path() -> PathBuf {
    config_dir().join("settings.toml")
}

pub fn extensions_dir() -> PathBuf {
    config_dir().join("extensions")
}

pub fn docs_dir() -> PathBuf {
    data_dir().join("docs")
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(default)]
pub struct Settings {
    /// "system", "dark" or "light".
    pub theme: String,
    /// Syntax colors: a family such as "Devixar", "One", "GitHub",
    /// "Solarized", "Gruvbox", "Catppuccin", "Tokyo Night", "Dracula" or
    /// "Nord" follows the light/dark mode; a full name such as "Gruvbox Dark"
    /// is used in both. Your own go in the `themes` folder next to this file.
    pub syntax_theme: String,
    /// The interface theme: "Devixar", or one from the `themes` folder
    /// (GPUI Kit theme JSON with `colors`). Like syntax_theme, a family
    /// follows the light/dark mode.
    pub ui_theme: String,
    /// Editor and terminal font. Empty: JetBrains Mono when installed, else
    /// the system's monospace font.
    pub mono_font: String,
    /// Interface font. Empty: Inter when installed, else the system font.
    pub ui_font: String,
    pub editor_font_size: f32,
    /// The terminal's font size; 0 is the editor's.
    pub terminal_font_size: f32,
    /// The interface's base size, which its text and spacing scale with.
    pub ui_font_size: f32,
    /// The whole window's zoom in percent: interface, editor and terminal
    /// (Ctrl+= / Ctrl+- / Ctrl+0).
    pub zoom: u32,
    /// Scrollbars: "always" shown, on "hover", while "scrolling" (then they
    /// fade), or as the "system" does.
    pub scrollbars: String,
    pub tab_size: usize,
    /// Save modified files when the window loses focus, when the terminal
    /// gets focus, and before tasks and git operations. Files are always
    /// saved when the window closes.
    pub autosave: bool,
    /// Also save a file once typing has stopped for this many seconds;
    /// 0 turns it off.
    pub autosave_delay: u64,
    /// Show whitespace characters in the editor.
    pub show_whitespace: bool,
    /// Wrap long lines: in "text" (Markdown and plain text files), in "all"
    /// files, or "off".
    pub soft_wrap: String,
    /// Mark the other places the word at the caret, or the selected text,
    /// is written in the file.
    pub highlight_occurrences: bool,
    /// What files that are not UTF-8 are read as, e.g. "windows-1250".
    pub legacy_encoding: String,
    /// Draw a line at the column the file's code style lets lines reach.
    pub right_margin: bool,
    /// Complete words from the file itself where no language server does.
    pub word_completion: bool,
    /// Under the editor: the folders and file of the open tab, and the
    /// symbols the caret is in.
    pub breadcrumbs: bool,
    /// Tab after an Emmet abbreviation in HTML expands it.
    pub emmet: bool,
    /// Days to keep local history (versions of files); 0 turns it off.
    pub local_history_days: u64,
    /// The start screen's project list: "language", "location" (folder) or
    /// "recent" (one list, last opened first).
    pub project_grouping: String,
    /// At startup, open the projects that were open when Devixar closed,
    /// each in its window, instead of the project list.
    pub reopen_last_project: bool,
    /// Where a project opened from a project window goes: "ask", a
    /// "new_window", or the "current_window" in place of its project.
    pub open_project_in: String,
    pub docs: DocsSettings,
    /// Coding standards: `[code_style.default]` and `[code_style.<language>]`.
    /// A project's `.devixar/code_style.toml` overrides them.
    pub code_style: crate::code_style::Styles,
    /// File name pattern → language id, like VS Code's files.associations:
    /// `"*.install" = "php"`. They win over the built-in file types.
    pub file_associations: std::collections::BTreeMap<String, String>,
    /// Your own JSON and YAML schemas: schema URL (or file, relative to the
    /// project) = file patterns, like `"schemas/app.json" = ["config/*.yml"]`.
    pub schemas: std::collections::BTreeMap<String, Vec<String>>,
    /// Use SchemaStore's catalog of schemas (Drupal, Symfony, composer.json,
    /// GitHub workflows, …) in the YAML and JSON language servers.
    pub schema_store: bool,
    /// Who last changed the line at the cursor, in the status bar.
    pub line_blame: bool,
    /// The memory Devixar and the programs it started use, in the status
    /// bar; a click lists language servers, terminals and the rest.
    pub memory_indicator: bool,
    /// The project tree selects the file of the tab you switch to.
    pub select_opened_file: bool,
    /// Folders that only hold one folder share a row in the project tree:
    /// `src/main/java`.
    pub compact_folders: bool,
    /// A window left in the background for this many minutes stops its
    /// language servers, and starts them again when you come back to it;
    /// 0 never stops them.
    pub idle_servers_minutes: u64,
    /// The port to listen on for Xdebug (PHP debugging).
    pub xdebug_port: u16,
    /// Delve, for Go debugging. Empty: dlv on PATH or in ~/go/bin.
    pub dlv_path: String,
    /// Your own coding agents for the terminal's + menu, name = command:
    /// `"Qwen (Ollama)" = "ollama run qwen3.5:4b"`. Agent CLIs found on this
    /// computer (claude, codex, gemini, …) are listed without this.
    pub agents: std::collections::BTreeMap<String, String>,
    /// Your own agents for the Agent tool window, name = the command that
    /// starts them speaking the Agent Client Protocol: `"Goose" = "goose acp"`.
    /// Antigravity, Gemini CLI, OpenCode, Kimi Code, and Claude Code and
    /// Codex through their ACP adapters, are listed without this; one here
    /// with the same name replaces it.
    pub acp_agents: std::collections::BTreeMap<String, String>,
    /// Git servers whose name does not say what they are, host = "github",
    /// "gitlab" or "gitea", for links to their pages: `"git.example.com" =
    /// "gitlab"`. A web address after it, when the pages are elsewhere (an
    /// SSH alias): `"github-work" = "github https://github.com"`.
    pub git_hosts: std::collections::BTreeMap<String, String>,
    /// The agent the Agent tool window starts: the one picked there last.
    pub acp_agent: String,
    /// Extensions turned off in Settings → Extensions, by folder name.
    pub disabled_extensions: Vec<String>,
    /// List the local Ollama models in the + menu.
    pub ollama_models_in_menu: bool,
    /// Claude Code started in this window's terminals (or connected with
    /// /ide) shows its edits here as diffs to accept or reject, and sees the
    /// selection and the errors the language servers report.
    pub claude_code_ide: bool,
    /// Gemini CLI started in this window's terminals, with its IDE mode on
    /// (/ide enable), shows its edits here as diffs to accept or reject and
    /// knows which files are open and what is selected.
    pub gemini_cli_ide: bool,
    /// Ollama servers on other computers, such as "http://gpu-box:11434":
    /// their models are listed too and run with `ollama run` pointed there
    /// (OLLAMA_HOST).
    pub ollama_hosts: Vec<String>,
    /// Model services with an OpenAI-compatible API (Hetzner, OpenRouter,
    /// vLLM, …) for Devixar's own agent in the Agent tool window: name,
    /// base_url, the key in api_key_env or api_key_command, and model.
    /// Ollama, local and in ollama_hosts, is offered without this.
    pub ai_providers: Vec<crate::ai_providers::AiProvider>,
    /// MCP servers (Model Context Protocol) such as the memory server: passed to the
    /// Agent tool window's agents in session/new, and started by
    /// Devixar's own agent for their tools.
    pub mcp_servers: Vec<crate::mcp::ServerDef>,
    /// The sandbox Devixar Agent's commands run in ([`crate::sandbox`]).
    pub sandbox: crate::sandbox::SandboxSettings,
    /// How many times Devixar Agent may call the model for one prompt (each
    /// round of tool calls is one) before it stops and asks how to go on;
    /// 0: no limit.
    pub agent_max_steps: usize,
    /// Look for a new Devixar release at startup and twice a day.
    pub check_for_updates: bool,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(default)]
pub struct DocsSettings {
    /// Re-download installed docsets when DevDocs publishes a newer version.
    pub auto_update: bool,
    pub update_interval_days: u64,
    /// Where docsets come from; a DevDocs-compatible mirror works too.
    pub catalog_url: String,
    pub documents_url: String,
    /// Docsets per language, in place of the built-in ones:
    /// `php = ["php", "symfony"]`. Ranked first for files of the language.
    pub languages: std::collections::BTreeMap<String, Vec<String>>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            theme: "system".into(),
            syntax_theme: crate::themes::DEFAULT_SYNTAX.into(),
            ui_theme: crate::themes::DEFAULT_UI.into(),
            mono_font: String::new(),
            ui_font: String::new(),
            editor_font_size: 14.,
            terminal_font_size: 0.,
            ui_font_size: crate::themes::DEFAULT_UI_SIZE,
            zoom: 100,
            scrollbars: "always".into(),
            tab_size: 4,
            autosave: true,
            autosave_delay: 3,
            show_whitespace: false,
            soft_wrap: "text".into(),
            highlight_occurrences: true,
            legacy_encoding: "windows-1252".into(),
            right_margin: true,
            word_completion: true,
            breadcrumbs: true,
            emmet: true,
            local_history_days: 3,
            project_grouping: "language".into(),
            reopen_last_project: false,
            open_project_in: "ask".into(),
            docs: DocsSettings::default(),
            code_style: Default::default(),
            file_associations: Default::default(),
            schemas: Default::default(),
            schema_store: true,
            line_blame: true,
            memory_indicator: true,
            select_opened_file: false,
            compact_folders: true,
            idle_servers_minutes: 30,
            xdebug_port: 9003,
            dlv_path: String::new(),
            agents: Default::default(),
            acp_agents: Default::default(),
            git_hosts: Default::default(),
            acp_agent: String::new(),
            disabled_extensions: Vec::new(),
            ollama_models_in_menu: true,
            claude_code_ide: true,
            gemini_cli_ide: true,
            ollama_hosts: Vec::new(),
            ai_providers: Vec::new(),
            mcp_servers: Vec::new(),
            sandbox: Default::default(),
            check_for_updates: true,
            agent_max_steps: crate::builtin_agent::DEFAULT_MAX_STEPS,
        }
    }
}

impl Default for DocsSettings {
    fn default() -> Self {
        Self {
            auto_update: true,
            update_interval_days: 7,
            catalog_url: "https://devdocs.io/docs.json".into(),
            documents_url: "https://documents.devdocs.io".into(),
            languages: Default::default(),
        }
    }
}

impl Global for Settings {}

impl Settings {
    pub fn load() -> Self {
        let path = settings_path();
        match std::fs::read_to_string(&path) {
            Ok(text) => toml::from_str(&text).unwrap_or_else(|err| {
                log::warn!("{}: {err}", path.display());
                Self::default()
            }),
            Err(_) => Self::default(),
        }
    }

    /// Writes the settings file with every option, if it does not exist yet,
    /// so there is something to edit.
    pub fn ensure_file() -> PathBuf {
        let path = settings_path();
        if !path.exists() {
            let _ = std::fs::create_dir_all(config_dir());
            let body = toml::to_string_pretty(&Self::default()).unwrap_or_default();
            let header = format!(
                "# {} settings. Theme, syntax colors and fonts apply when you save;\n# the rest applies to files opened afterwards.\n\n",
                crate::APP_TITLE
            );
            let _ = std::fs::write(&path, format!("{header}{body}"));
        }
        path
    }

    pub fn global(cx: &App) -> &Self {
        cx.global::<Self>()
    }

    /// Sets one option in the settings file, keeping the rest of it
    /// (comments included) as it is. `key` may name a table, as in
    /// `docs.auto_update`. A file that does not parse is left alone.
    /// Removes a key (dotted, like `set`), so its default applies again.
    pub fn unset(key: &str) -> Result<(), String> {
        Self::unset_in(&key.split('.').collect::<Vec<_>>())
    }

    /// Removes the key at `parts` (table names, then the key), for keys
    /// that contain dots themselves.
    pub fn unset_in(parts: &[&str]) -> Result<(), String> {
        let path = Self::ensure_file();
        let text =
            std::fs::read_to_string(&path).map_err(|err| format!("{}: {err}", path.display()))?;
        let mut doc: toml_edit::DocumentMut = text
            .parse()
            .map_err(|err| format!("settings.toml: {err}"))?;
        let Some((last, parts)) = parts.split_last() else {
            return Ok(());
        };
        let mut table: &mut dyn toml_edit::TableLike = doc.as_table_mut();
        for part in parts {
            match table
                .get_mut(part)
                .and_then(|item| item.as_table_like_mut())
            {
                Some(inner) => table = inner,
                None => return Ok(()),
            }
        }
        table.remove(last);
        crate::safe_write::write(&path, doc.to_string())
            .map_err(|err| format!("{}: {err}", path.display()))
    }

    /// Like `set`, with the key given as its parts, for keys that contain
    /// dots themselves (`["file_associations", "*.install"]`).
    pub fn set_in(parts: &[&str], value: impl Into<toml_edit::Value>) -> Result<(), String> {
        let path = Self::ensure_file();
        let text =
            std::fs::read_to_string(&path).map_err(|err| format!("{}: {err}", path.display()))?;
        let out = set_toml_path(&text, parts, value.into())?;
        crate::safe_write::write(&path, out).map_err(|err| format!("{}: {err}", path.display()))
    }

    pub fn set(key: &str, value: impl Into<toml_edit::Value>) -> Result<(), String> {
        let path = Self::ensure_file();
        let text =
            std::fs::read_to_string(&path).map_err(|err| format!("{}: {err}", path.display()))?;
        let out = set_toml_value(&text, key, value.into())?;
        crate::safe_write::write(&path, out).map_err(|err| format!("{}: {err}", path.display()))
    }

    /// Adds `[[ai_providers]]` to settings.toml, or replaces the one of
    /// the same name.
    pub fn put_ai_provider(provider: &crate::ai_providers::AiProvider) -> Result<(), String> {
        let path = Self::ensure_file();
        let text =
            std::fs::read_to_string(&path).map_err(|err| format!("{}: {err}", path.display()))?;
        let out = put_provider(&text, Some(provider), &provider.name)?;
        crate::safe_write::write(&path, out).map_err(|err| format!("{}: {err}", path.display()))
    }

    /// Takes the provider `name` out of settings.toml.
    pub fn remove_ai_provider(name: &str) -> Result<(), String> {
        let path = Self::ensure_file();
        let text =
            std::fs::read_to_string(&path).map_err(|err| format!("{}: {err}", path.display()))?;
        let out = put_provider(&text, None, name)?;
        crate::safe_write::write(&path, out).map_err(|err| format!("{}: {err}", path.display()))
    }

    /// Why the settings file cannot be read, if it cannot.
    pub fn file_error() -> Option<String> {
        let text = std::fs::read_to_string(settings_path()).ok()?;
        toml::from_str::<Self>(&text)
            .err()
            .map(|err| err.to_string())
    }
}

/// `text` with the provider `name` replaced by `provider`, or added, or
/// (with None) removed.
fn put_provider(
    text: &str,
    provider: Option<&crate::ai_providers::AiProvider>,
    name: &str,
) -> Result<String, String> {
    let mut doc: toml_edit::DocumentMut = text
        .parse()
        .map_err(|err| format!("settings.toml: {err}"))?;
    let mut list = match doc.remove("ai_providers") {
        Some(toml_edit::Item::ArrayOfTables(list)) => list,
        // `ai_providers = []` as a new settings file has it, or inline tables.
        Some(toml_edit::Item::Value(toml_edit::Value::Array(array))) => array
            .iter()
            .filter_map(|v| v.as_inline_table().map(|t| t.clone().into_table()))
            .collect(),
        Some(_) => return Err("settings.toml: ai_providers is not a list of tables".into()),
        None => toml_edit::ArrayOfTables::new(),
    };
    let at = list
        .iter()
        .position(|t| t.get("name").and_then(|v| v.as_str()) == Some(name));
    match (provider, at) {
        (Some(provider), at) => {
            let item = toml::to_string(provider)
                .map_err(|err| err.to_string())?
                .parse::<toml_edit::DocumentMut>()
                .map_err(|err| err.to_string())?
                .as_table()
                .clone();
            match at {
                Some(at) => *list.get_mut(at).expect("found") = item,
                None => list.push(item),
            }
        }
        (None, Some(at)) => {
            list.remove(at);
        }
        (None, None) => {}
    }
    if !list.is_empty() {
        doc.insert("ai_providers", toml_edit::Item::ArrayOfTables(list));
    }
    Ok(doc.to_string())
}

/// `text` with `key` (dotted for a table) set to `value`.
fn set_toml_value(text: &str, key: &str, value: toml_edit::Value) -> Result<String, String> {
    set_toml_path(text, &key.split('.').collect::<Vec<_>>(), value)
}

fn set_toml_path(text: &str, parts: &[&str], value: toml_edit::Value) -> Result<String, String> {
    let mut doc: toml_edit::DocumentMut = text
        .parse()
        .map_err(|err| format!("settings.toml: {err}"))?;
    let (last, parts) = parts.split_last().ok_or("settings.toml: empty key")?;
    let last = *last;
    let mut table: &mut dyn toml_edit::TableLike = doc.as_table_mut();
    for part in parts {
        let item = table.entry(part).or_insert_with(toml_edit::table);
        table = item
            .as_table_like_mut()
            .ok_or_else(|| format!("settings.toml: {part} is not a table"))?;
    }
    match table.get_mut(last).and_then(|item| item.as_value_mut()) {
        Some(existing) => {
            let decor = existing.decor().clone();
            *existing = value;
            *existing.decor_mut() = decor;
        }
        None => {
            table.insert(last, toml_edit::Item::Value(value));
        }
    }
    Ok(doc.to_string())
}

#[cfg(test)]
mod tests {
    #[test]
    fn providers_are_added_replaced_and_removed() {
        use super::{Settings, put_provider};
        use crate::ai_providers::AiProvider;
        let hetzner = AiProvider {
            name: "Hetzner".into(),
            base_url: "https://inference.hetzner.com/v1".into(),
            ..Default::default()
        };
        let start = "theme = \"dark\"\nai_providers = []\ncheck_for_updates = true\n";
        let text = put_provider(start, Some(&hetzner), "Hetzner").unwrap();
        let other = AiProvider {
            name: "Box".into(),
            base_url: "http://box:8000/v1".into(),
            model: "qwen".into(),
            ..Default::default()
        };
        let text = put_provider(&text, Some(&other), "Box").unwrap();
        let moved = AiProvider {
            model: "glm-5.3".into(),
            ..hetzner.clone()
        };
        let text = put_provider(&text, Some(&moved), "Hetzner").unwrap();
        let settings: Settings = toml::from_str(&text).unwrap();
        assert_eq!(settings.ai_providers, [moved, other.clone()]);
        assert_eq!(settings.theme, "dark", "{text}");
        assert!(settings.check_for_updates);
        let text = put_provider(&text, None, "Hetzner").unwrap();
        let settings: Settings = toml::from_str(&text).unwrap();
        assert_eq!(settings.ai_providers, [other]);
        let text = put_provider(&text, None, "Box").unwrap();
        assert!(!text.contains("ai_providers"), "{text}");
    }

    #[test]
    fn remembers_the_latest_place_of_each_file() {
        use super::{FilePlace, PLACES, remember_place};
        let place = |path: &str, line| FilePlace {
            path: path.into(),
            line,
            ..Default::default()
        };
        let mut places = vec![place("a", 1), place("b", 2)];
        remember_place(&mut places, place("b", 9));
        assert_eq!(places, vec![place("b", 9), place("a", 1)]);
        for n in 0..PLACES + 5 {
            remember_place(&mut places, place(&format!("f{n}"), 0));
        }
        assert_eq!(places.len(), PLACES);
        assert_eq!(places[0].path.to_string_lossy(), format!("f{}", PLACES + 4));
        // A session written before places were kept still loads.
        let old: super::ProjectSession = serde_json::from_str(r#"{"root":"/p"}"#).unwrap();
        assert!(old.places.is_empty());
    }

    #[test]
    fn breakpoint_conditions_and_watches_are_kept_apart() {
        // An older session still loads, and its breakpoints stay plain.
        let old: super::ProjectSession =
            serde_json::from_str(r#"{"root":"/p","breakpoints":{"a.go":[4]}}"#).unwrap();
        assert_eq!(old.breakpoints["a.go"], [4]);
        assert!(old.breakpoint_details.is_empty() && old.watches.is_empty());
        // A newer one keeps the rows where older versions read them.
        let mut new = old.clone();
        new.breakpoint_details
            .entry("a.go".into())
            .or_default()
            .insert(
                4,
                crate::debugger::Breakpoint {
                    condition: "a == 2".into(),
                    ..Default::default()
                },
            );
        new.watches.push("a * 10".into());
        let json = serde_json::to_value(&new).unwrap();
        assert_eq!(json["breakpoints"]["a.go"][0], 4);
        let back: super::ProjectSession = serde_json::from_value(json).unwrap();
        assert_eq!(back.breakpoint_details["a.go"][&4].condition, "a == 2");
        assert_eq!(back.watches, ["a * 10"]);
    }

    use super::set_toml_value;

    #[test]
    fn sets_one_value_and_keeps_the_rest() {
        let text = "# mine\ntheme = \"dark\" # why\nsyntax_theme = \"One\"\n\n[docs]\nauto_update = true\n";
        let out = set_toml_value(text, "syntax_theme", "Gruvbox".into()).unwrap();
        assert_eq!(
            out,
            "# mine\ntheme = \"dark\" # why\nsyntax_theme = \"Gruvbox\"\n\n[docs]\nauto_update = true\n"
        );
        let out = set_toml_value(&out, "theme", "light".into()).unwrap();
        assert!(out.contains("theme = \"light\" # why\n"), "{out}");
        let out = set_toml_value(&out, "docs.auto_update", false.into()).unwrap();
        assert!(out.ends_with("[docs]\nauto_update = false\n"), "{out}");
        let out = set_toml_value(&out, "tab_size", 2i64.into()).unwrap();
        let docs = out.find("[docs]").unwrap();
        assert!(out.find("tab_size = 2").unwrap() < docs, "{out}");
        let out = set_toml_value(&out, "editor_font_size", 15.0.into()).unwrap();
        assert!(out.contains("editor_font_size = 15.0"), "{out}");
        assert!(set_toml_value("theme = ", "theme", "x".into()).is_err());
    }
}

/// What is restored on the next start.
#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(default)]
pub struct Session {
    pub recent_projects: Vec<PathBuf>,
    pub projects: Vec<ProjectSession>,
    /// The projects open in windows, oldest window first; kept as they were
    /// when the last window closed. `None` before Devixar first wrote it.
    pub open_projects: Option<Vec<PathBuf>>,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(default)]
pub struct ProjectSession {
    pub root: PathBuf,
    /// Shown instead of the folder name.
    pub name: Option<String>,
    /// The main language's id, detected once.
    pub language: Option<String>,
    pub open_files: Vec<PathBuf>,
    pub active_file: Option<PathBuf>,
    pub expanded_dirs: Vec<PathBuf>,
    /// Breakpoints: file relative to the project → 0-based rows.
    #[serde(default)]
    pub breakpoints: std::collections::BTreeMap<String, Vec<u32>>,
    /// What breakpoints with a condition, hit count or log message do: file
    /// → row → it. Apart from `breakpoints`, which older versions read.
    #[serde(default)]
    pub breakpoint_details: std::collections::BTreeMap<
        String,
        std::collections::BTreeMap<u32, crate::debugger::Breakpoint>,
    >,
    /// Expressions the Debug window shows at every stop.
    #[serde(default)]
    pub watches: Vec<String>,
    /// Where the caret and the view were in the files last worked in, the
    /// most recent first: a file opens again where it was left.
    pub places: Vec<FilePlace>,
    /// A split editor: "right" for two groups side by side, "down" for one
    /// above the other.
    pub split: Option<String>,
    /// The open files that are in the second group.
    pub split_files: Vec<PathBuf>,
    /// The file shown in the group that `active_file` is not in.
    pub split_shown: Option<PathBuf>,
}

/// The caret and the view of a file: 0-based line and column, and how far
/// the text is scrolled.
#[derive(Clone, Debug, Default, PartialEq, Deserialize, Serialize)]
#[serde(default)]
pub struct FilePlace {
    pub path: PathBuf,
    pub line: u32,
    pub column: u32,
    pub scroll: f32,
}

/// No more places than this are kept for a project.
pub const PLACES: usize = 60;

/// Puts `place` first in `places`, in place of an older one for its file.
pub fn remember_place(places: &mut Vec<FilePlace>, place: FilePlace) {
    places.retain(|old| old.path != place.path);
    places.insert(0, place);
    places.truncate(PLACES);
}

impl Session {
    fn path() -> PathBuf {
        data_dir().join("session.json")
    }

    pub fn load() -> Self {
        std::fs::read_to_string(Self::path())
            .ok()
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default()
    }

    pub fn save(&self) {
        let _ = std::fs::create_dir_all(data_dir());
        if let Ok(text) = serde_json::to_string_pretty(self) {
            let _ = crate::safe_write::write(&Self::path(), text);
        }
    }

    pub fn project(&self, root: &Path) -> Option<&ProjectSession> {
        self.projects.iter().find(|p| p.root == root)
    }

    /// Moves the project to the top of the list, keeping its name and
    /// language when `project` does not set them.
    pub fn remember(&mut self, mut project: ProjectSession) {
        if let Some(old) = self.project(&project.root) {
            project.name = project.name.or_else(|| old.name.clone());
            project.language = project.language.or_else(|| old.language.clone());
        }
        self.recent_projects.retain(|p| p != &project.root);
        self.recent_projects.insert(0, project.root.clone());
        self.recent_projects.truncate(200);
        self.projects.retain(|p| p.root != project.root);
        self.projects.insert(0, project);
        self.projects.truncate(200);
    }

    /// Changes a project's entry in place, adding one when there is none,
    /// without changing the order.
    pub fn update_project(&mut self, root: &Path, f: impl FnOnce(&mut ProjectSession)) {
        match self.projects.iter_mut().find(|p| p.root == root) {
            Some(project) => f(project),
            None => {
                let mut project = ProjectSession {
                    root: root.to_path_buf(),
                    ..Default::default()
                };
                f(&mut project);
                self.projects.push(project);
                if !self.recent_projects.iter().any(|p| p == root) {
                    self.recent_projects.push(root.to_path_buf());
                }
            }
        }
    }

    /// Takes a project off the list (its files are not touched).
    pub fn forget(&mut self, root: &Path) {
        self.recent_projects.retain(|p| p != root);
        self.projects.retain(|p| p.root != root);
    }

    /// The name shown for a project: its own, else its folder's.
    pub fn display_name(&self, root: &Path) -> String {
        self.project(root)
            .and_then(|p| p.name.clone())
            .filter(|n| !n.trim().is_empty())
            .unwrap_or_else(|| folder_name(root))
    }
}

/// The last part of a path, or the whole path for `/`.
pub fn folder_name(root: &Path) -> String {
    root.file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_else(|| root.display().to_string())
}
