//! Bringing settings over from JetBrains IDEs and VS Code.
//!
//! Reads what JetBrains IDEs and VS Code (and its relatives VSCodium,
//! Code - OSS and Cursor) keep in their settings folders, and translates it
//! to Devixar's names: settings.toml keys, language ids, command ids and
//! GPUI keystrokes; and the projects on their lists. Nothing here writes
//! anywhere.
//!
//! The `from_*` functions find and read the files; the `parse_*` functions
//! do the translating from file contents, so they can be tested without an
//! installation. Missing or unreadable files are not errors: both editors
//! only write a settings file once something in it differs from the
//! default. What is found but can't be carried over is described in
//! [`Imported::skipped`] rather than dropped silently.

use std::fs;
use std::path::{Path, PathBuf};

use roxmltree::{Document, Node};
use serde_json::{Map, Value as Json};

// ---------------------------------------------------------------------------
// Public types

#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    Str(String),
    Int(i64),
    Float(f64),
    Bool(bool),
}

/// Code style for one language, or for all ("default"). None = not set.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Style {
    pub indent_size: Option<usize>,
    pub hard_tabs: Option<bool>,
    pub max_line_length: Option<usize>,
    pub trim_trailing_whitespace: Option<bool>,
    pub insert_final_newline: Option<bool>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Imported {
    /// Where it came from, e.g. "VS Code" or "PhpStorm 2025.3".
    pub source: String,
    /// settings.toml keys with values: `theme` and `syntax_theme`, `mono_font`
    /// and `ui_font` (Str), `editor_font_size` (Float), `tab_size` and
    /// `autosave_delay` (Int), `autosave` and `show_whitespace` (Bool).
    pub settings: Vec<(String, Value)>,
    /// "default" or a Devixar language id, with its style. "default" comes
    /// first.
    pub code_style: Vec<(String, Style)>,
    /// (Devixar command id, GPUI keystroke), user overrides only.
    pub keymap: Vec<(String, String)>,
    /// File name pattern → Devixar language id (VS Code files.associations).
    pub file_associations: Vec<(String, String)>,
    /// The folders on the editor's list of projects that still exist, the
    /// most recently used first.
    pub projects: Vec<Project>,
    /// Plain-English notes on what was found but not imported, e.g.
    /// "Keymap “Mac OS X 10.5+” isn't available in Devixar; ...",
    /// "VS Code command editor.action.foo has no Devixar equivalent".
    pub skipped: Vec<String>,
}

/// A project another editor has on its list.
#[derive(Clone, Debug, PartialEq)]
pub struct Project {
    pub root: PathBuf,
    /// The name the editor shows for it, when that is not its folder's.
    pub name: Option<String>,
}

/// An editor installation whose settings can be imported.
#[derive(Clone, Debug, PartialEq)]
pub struct Installation {
    pub name: String,
    pub dir: PathBuf,
}

impl Style {
    fn is_empty(&self) -> bool {
        *self == Self::default()
    }

    /// Takes every field `other` sets.
    fn merge(&mut self, other: &Style) {
        self.indent_size = other.indent_size.or(self.indent_size);
        self.hard_tabs = other.hard_tabs.or(self.hard_tabs);
        self.max_line_length = other.max_line_length.or(self.max_line_length);
        self.trim_trailing_whitespace = other
            .trim_trailing_whitespace
            .or(self.trim_trailing_whitespace);
        self.insert_final_newline = other.insert_final_newline.or(self.insert_final_newline);
    }
}

impl Imported {
    /// Later sources override earlier ones, so a key is never listed twice.
    fn set(&mut self, key: &str, value: Value) {
        match self.settings.iter_mut().find(|(k, _)| k == key) {
            Some(entry) => entry.1 = value,
            None => self.settings.push((key.to_string(), value)),
        }
    }

    fn set_str(&mut self, key: &str, value: &str) {
        self.set(key, Value::Str(value.to_string()));
    }

    fn note(&mut self, text: impl Into<String>) {
        push_unique(&mut self.skipped, text.into());
    }

    fn bind(&mut self, command: &str, keystroke: String) {
        push_unique(&mut self.keymap, (command.to_string(), keystroke));
    }

    fn add_styles(&mut self, styles: Vec<(String, Style)>) {
        for (language, style) in styles {
            style_mut(&mut self.code_style, &language).merge(&style);
        }
        sort_styles(&mut self.code_style);
    }

    /// Folds in a partial result, `other` winning where both set something.
    fn merge(&mut self, other: Imported) {
        for (key, value) in other.settings {
            self.set(&key, value);
        }
        self.add_styles(other.code_style);
        for (command, keystroke) in other.keymap {
            self.bind(&command, keystroke);
        }
        for (pattern, language) in other.file_associations {
            match self
                .file_associations
                .iter_mut()
                .find(|(p, _)| *p == pattern)
            {
                Some(entry) => entry.1 = language,
                None => self.file_associations.push((pattern, language)),
            }
        }
        for project in other.projects {
            if !self.projects.iter().any(|p| p.root == project.root) {
                self.projects.push(project);
            }
        }
        for note in other.skipped {
            self.note(note);
        }
    }
}

// ---------------------------------------------------------------------------
// Projects

/// A project as an editor's list has it, before the disk is looked at.
#[derive(Clone, Debug, PartialEq)]
pub struct Listed {
    pub path: PathBuf,
    pub name: Option<String>,
    /// When it was last used, in the editor's own unit; larger is later.
    pub last_used: u64,
}

/// What became of an editor's list: the projects to offer, and what was
/// left out of it.
#[derive(Default)]
struct Projects {
    found: Vec<Project>,
    /// Folders that no longer exist.
    gone: usize,
}

/// The listed folders that still exist, the most recently used first and
/// each once. A listed file (a solution, a workspace) stands for its folder.
/// `skip` leaves out an editor's own folders, which are no projects.
fn existing_projects(mut listed: Vec<Listed>, skip: impl Fn(&Path) -> bool) -> Projects {
    listed.sort_by_key(|entry| std::cmp::Reverse(entry.last_used));
    let mut out = Projects::default();
    for entry in listed {
        let root = if entry.path.is_file() {
            entry.path.parent().map(Path::to_path_buf)
        } else {
            Some(entry.path)
        };
        let Some(root) = root.filter(|root| root.is_dir()) else {
            out.gone += 1;
            continue;
        };
        let root = dunce::canonicalize(&root).unwrap_or(root);
        if skip(&root) || out.found.iter().any(|p| p.root == root) {
            continue;
        }
        let folder = root.file_name().and_then(|n| n.to_str());
        let name = entry
            .name
            .map(|name| name.trim().to_string())
            .filter(|name| !name.is_empty() && Some(name.as_str()) != folder);
        out.found.push(Project { root, name });
    }
    out
}

/// Which parts of an import to carry out.
#[derive(Clone, Debug, PartialEq)]
pub struct Choice {
    /// One per project, in the order of [`Imported::projects`].
    pub projects: Vec<bool>,
    pub settings: bool,
    pub code_style: bool,
    pub file_associations: bool,
    pub keymap: bool,
}

impl Choice {
    pub fn everything(imported: &Imported) -> Self {
        Self {
            projects: vec![true; imported.projects.len()],
            settings: true,
            code_style: true,
            file_associations: true,
            keymap: true,
        }
    }
}

/// "1 project", "3 projects".
fn counted(count: usize, one: &str, many: &str) -> String {
    format!("{count} {}", if count == 1 { one } else { many })
}

impl Imported {
    /// Whether there is nothing in it to carry out.
    pub fn is_empty(&self) -> bool {
        self.projects.is_empty()
            && self.settings.is_empty()
            && self.code_style.is_empty()
            && self.file_associations.is_empty()
            && self.keymap.is_empty()
    }

    /// The chosen parts of it.
    pub fn only(&self, choice: &Choice) -> Imported {
        fn kept<T: Clone>(list: &[T], chosen: bool) -> Vec<T> {
            if chosen { list.to_vec() } else { Vec::new() }
        }
        Imported {
            source: self.source.clone(),
            projects: self
                .projects
                .iter()
                .zip(&choice.projects)
                .filter(|(_, chosen)| **chosen)
                .map(|(project, _)| project.clone())
                .collect(),
            settings: kept(&self.settings, choice.settings),
            code_style: kept(&self.code_style, choice.code_style),
            file_associations: kept(&self.file_associations, choice.file_associations),
            keymap: kept(&self.keymap, choice.keymap),
            skipped: Vec::new(),
        }
    }

    /// Takes out the projects in `known` (those Devixar lists already);
    /// returns how many that were.
    pub fn without_projects(&mut self, known: &[PathBuf]) -> usize {
        let before = self.projects.len();
        self.projects.retain(|p| !known.contains(&p.root));
        before - self.projects.len()
    }

    /// What is in it, as "2 projects, 5 settings and 1 shortcut"; None when
    /// that is nothing.
    pub fn summary(&self) -> Option<String> {
        let parts: Vec<String> = [
            (self.projects.len(), "project", "projects"),
            (self.settings.len(), "setting", "settings"),
            (self.code_style.len(), "code style", "code styles"),
            (self.file_associations.len(), "file type", "file types"),
            (self.keymap.len(), "shortcut", "shortcuts"),
        ]
        .into_iter()
        .filter(|(count, _, _)| *count > 0)
        .map(|(count, one, many)| counted(count, one, many))
        .collect();
        match parts.split_last()? {
            (only, []) => Some(only.clone()),
            (last, rest) => Some(format!("{} and {last}", rest.join(", "))),
        }
    }

    fn add_projects(&mut self, projects: Projects) {
        if projects.gone > 0 {
            let verb = if projects.gone == 1 {
                "exists"
            } else {
                "exist"
            };
            self.note(format!(
                "{} on the list no longer {verb} on this computer",
                counted(projects.gone, "project", "projects")
            ));
        }
        self.merge(Imported {
            projects: projects.found,
            ..Imported::default()
        });
    }
}

fn push_unique<T: PartialEq>(list: &mut Vec<T>, item: T) {
    if !list.contains(&item) {
        list.push(item);
    }
}

/// The file's text, or None when it is missing, unreadable or blank. None of
/// those is an error: an editor that was never configured has no file.
fn read(path: &Path) -> Option<String> {
    let text = fs::read_to_string(path).ok()?;
    (!text.trim().is_empty()).then_some(text)
}

// ---------------------------------------------------------------------------
// Languages and code style

/// Devixar's language ids, in the order code styles are listed.
const LANGUAGES: &[&str] = &[
    "php",
    "javascript",
    "typescript",
    "tsx",
    "python",
    "go",
    "rust",
    "c",
    "cpp",
    "java",
    "kotlin",
    "swift",
    "bash",
    "sql",
    "css",
    "html",
    "json",
    "yaml",
    "toml",
    "markdown",
    "make",
    "dockerfile",
    "scss",
    "xml",
    "ruby",
    "erb",
    "terraform",
    "lua",
    "csharp",
    "zig",
    "scala",
    "elixir",
    "graphql",
    "proto",
    "cmake",
    "diff",
    "svelte",
    "twig",
    "vcl",
    "nginx",
    "ini",
    "dotenv",
];

// When several source blocks speak for one Devixar language, they are applied
// weakest first so the most specific one wins: SCSS settings only fill in for
// CSS where CSS has none of its own, and "[javascript]" beats
// "[javascript][typescript]".
const NEAR: u8 = 0;
const EXACT: u8 = 2;
const SINGLE: u8 = 1;

fn style_mut<'a>(styles: &'a mut Vec<(String, Style)>, language: &str) -> &'a mut Style {
    let index = match styles.iter().position(|(l, _)| l == language) {
        Some(index) => index,
        None => {
            styles.push((language.to_string(), Style::default()));
            styles.len() - 1
        }
    };
    &mut styles[index].1
}

/// "default" first, then languages in [`LANGUAGES`] order.
fn sort_styles(styles: &mut [(String, Style)]) {
    styles.sort_by_key(|(language, _)| {
        if language == "default" {
            0
        } else {
            LANGUAGES
                .iter()
                .position(|l| l == language)
                .map_or(usize::MAX, |i| i + 1)
        }
    });
}

fn ranked_styles(mut entries: Vec<(u8, &str, Style)>) -> Vec<(String, Style)> {
    entries.sort_by_key(|(rank, _, _)| *rank);
    let mut styles = Vec::new();
    for (_, language, style) in entries {
        if !style.is_empty() {
            style_mut(&mut styles, language).merge(&style);
        }
    }
    sort_styles(&mut styles);
    styles
}

// ---------------------------------------------------------------------------
// Themes

/// "light" or "dark" for a theme name, judged by the words theme authors use.
/// Light is checked first because "High Contrast Light" is light.
fn theme_mode(name: &str) -> Option<&'static str> {
    let name = name.to_lowercase();
    let words: Vec<&str> = name
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .collect();
    let has_word = |list: &[&str]| words.iter().any(|w| list.contains(w));
    let has_part = |list: &[&str]| list.iter().any(|part| name.contains(part));
    if has_part(&["light", "intellij", "latte"]) || has_word(&["day", "dawn"]) {
        Some("light")
    } else if has_part(&[
        "dark",
        "darcula",
        "night",
        "contrast",
        "dracula",
        "mocha",
        "macchiato",
        "frapp",
        "nord",
        "monokai",
        "abyss",
        "kimbie",
        "storm",
        "dimmed",
        "oceanic",
        "midnight",
        "black",
    ]) || has_word(&["red", "moon"])
    {
        Some("dark")
    } else {
        None
    }
}

/// Devixar's syntax theme family for a third-party theme name. A family
/// follows light/dark mode, so "Gruvbox Dark Hard" and "Gruvbox Light" both
/// become "Gruvbox".
fn syntax_family(name: &str) -> Option<&'static str> {
    const FAMILIES: &[(&str, &str)] = &[
        ("one dark", "One"),
        ("one light", "One"),
        ("onedark", "One"),
        ("atom one", "One"),
        ("github", "GitHub"),
        ("solarized", "Solarized"),
        ("gruvbox", "Gruvbox"),
        ("catppuccin", "Catppuccin"),
        ("tokyo night", "Tokyo Night"),
        ("tokyonight", "Tokyo Night"),
        ("dracula", "Dracula"),
        ("nord", "Nord"),
    ];
    let name = name.to_lowercase();
    FAMILIES
        .iter()
        .find(|(needle, _)| name.contains(needle))
        .map(|(_, family)| *family)
}

/// VS Code's own themes ("Default Dark Modern", "Visual Studio Light", ...)
/// are the editor's stock look, as Devixar's own theme is.
fn vscode_syntax_theme(name: &str) -> Option<&'static str> {
    syntax_family(name).or_else(|| {
        (name.starts_with("Default ") || name.starts_with("Visual Studio ")).then_some("Devixar")
    })
}

/// JetBrains' bundled schemes (Darcula, Light, Islands, ...) are the IDE's
/// stock look, as Devixar's own theme is.
fn jetbrains_syntax_theme(name: &str) -> Option<&'static str> {
    const BUNDLED: &[&str] = &[
        "default",
        "light",
        "dark",
        "classic light",
        "high contrast",
        "light with light header",
    ];
    let name = scheme_display_name(name);
    syntax_family(name).or_else(|| {
        let lower = name.to_lowercase();
        let bundled = BUNDLED.contains(&lower.as_str())
            || ["darcula", "islands", "intellij"]
                .iter()
                .any(|p| lower.contains(p));
        bundled.then_some("Devixar")
    })
}

/// JetBrains saves a changed copy of a bundled scheme as "_@user_<name>".
fn scheme_display_name(name: &str) -> &str {
    name.strip_prefix("_@user_").unwrap_or(name)
}

// ---------------------------------------------------------------------------
// Keystrokes

/// Modifiers in GPUI's order: ctrl, alt, shift, super.
#[derive(Default)]
struct Modifiers {
    ctrl: bool,
    alt: bool,
    shift: bool,
    super_key: bool,
}

impl Modifiers {
    fn keystroke(&self, key: &str) -> String {
        let flags = [
            (self.ctrl, "ctrl"),
            (self.alt, "alt"),
            (self.shift, "shift"),
            (self.super_key, "super"),
        ];
        let mut parts: Vec<&str> = flags
            .iter()
            .filter(|(on, _)| *on)
            .map(|(_, m)| *m)
            .collect();
        parts.push(key);
        parts.join("-")
    }
}

/// A function key name such as "f12", for F1 to F24.
fn function_key(name: &str) -> Option<String> {
    let number: u8 = name.strip_prefix(['f', 'F'])?.parse().ok()?;
    (1..=24).contains(&number).then(|| format!("f{number}"))
}

/// A single letter or digit, lowercased.
fn plain_key(name: &str) -> Option<String> {
    let mut chars = name.chars();
    match (chars.next(), chars.next()) {
        (Some(c), None) if c.is_ascii_alphanumeric() => Some(c.to_ascii_lowercase().to_string()),
        _ => None,
    }
}

/// Translates a JetBrains keystroke such as "shift ctrl N" or
/// "control BACK_QUOTE" to GPUI's "ctrl-shift-n" / "ctrl-`". For a chord,
/// translate each half. None when a part has no GPUI equivalent (AltGr,
/// mouse buttons, unusual keys).
pub fn jetbrains_keystroke(stroke: &str) -> Option<String> {
    let mut modifiers = Modifiers::default();
    let mut key = None;
    for token in stroke.split_whitespace() {
        match token.to_ascii_lowercase().as_str() {
            "ctrl" | "control" => modifiers.ctrl = true,
            "alt" => modifiers.alt = true,
            "shift" => modifiers.shift = true,
            "meta" => modifiers.super_key = true,
            // AWT's long form, "ctrl pressed N", means the same thing.
            "pressed" => {}
            _ if key.is_none() => key = Some(token),
            _ => return None,
        }
    }
    Some(modifiers.keystroke(&jetbrains_key(key?)?))
}

/// JetBrains key names are Java's `KeyEvent.VK_*` names without the prefix,
/// in either case ("BACK_QUOTE", "page_down"). Numpad keys become their main
/// keyboard counterparts, as GPUI doesn't tell them apart.
fn jetbrains_key(name: &str) -> Option<String> {
    let upper = name.to_ascii_uppercase();
    let named = match upper.as_str() {
        "ENTER" => "enter",
        "BACK_SPACE" => "backspace",
        "TAB" => "tab",
        "ESCAPE" => "escape",
        "SPACE" => "space",
        "PAGE_UP" => "pageup",
        "PAGE_DOWN" => "pagedown",
        "HOME" => "home",
        "END" => "end",
        "INSERT" => "insert",
        "DELETE" => "delete",
        "UP" | "KP_UP" => "up",
        "DOWN" | "KP_DOWN" => "down",
        "LEFT" | "KP_LEFT" => "left",
        "RIGHT" | "KP_RIGHT" => "right",
        "SLASH" | "DIVIDE" => "/",
        "BACK_SLASH" => "\\",
        "BACK_QUOTE" => "`",
        "MINUS" | "SUBTRACT" => "-",
        "EQUALS" => "=",
        "COMMA" => ",",
        "PERIOD" | "DECIMAL" => ".",
        "SEMICOLON" => ";",
        "QUOTE" => "'",
        "OPEN_BRACKET" => "[",
        "CLOSE_BRACKET" => "]",
        "MULTIPLY" => "*",
        "ADD" | "PLUS" => "+",
        _ => "",
    };
    if !named.is_empty() {
        return Some(named.to_string());
    }
    plain_key(&upper)
        .or_else(|| upper.strip_prefix("NUMPAD").and_then(plain_key))
        .or_else(|| function_key(&upper))
}

/// Translates a VS Code key such as "ctrl+shift+n" or the chord
/// "ctrl+k ctrl+i" to GPUI's "ctrl-shift-n" / "ctrl-k ctrl-i". None when a
/// part has no GPUI equivalent.
pub fn vscode_keystroke(key: &str) -> Option<String> {
    let strokes = key
        .split_whitespace()
        .map(vscode_single_keystroke)
        .collect::<Option<Vec<_>>>()?;
    (!strokes.is_empty()).then(|| strokes.join(" "))
}

fn vscode_single_keystroke(stroke: &str) -> Option<String> {
    let lower = stroke.to_ascii_lowercase();
    // The plus key itself is written "ctrl++", or "+" alone.
    let (modifier_part, key) = if lower == "+" {
        ("", "+")
    } else if let Some(rest) = lower.strip_suffix("++") {
        (rest, "+")
    } else {
        lower.rsplit_once('+').unwrap_or(("", lower.as_str()))
    };
    let mut modifiers = Modifiers::default();
    for modifier in modifier_part.split('+').filter(|m| !m.is_empty()) {
        match modifier {
            "ctrl" => modifiers.ctrl = true,
            "alt" => modifiers.alt = true,
            "shift" => modifiers.shift = true,
            "meta" | "cmd" | "win" | "super" => modifiers.super_key = true,
            _ => return None,
        }
    }
    Some(modifiers.keystroke(&vscode_key(key)?))
}

/// VS Code key names, plus the "[KeyA]" scan-code form it writes for keys
/// bound by position rather than by character.
fn vscode_key(key: &str) -> Option<String> {
    if let Some(code) = key.strip_prefix('[').and_then(|k| k.strip_suffix(']')) {
        return scan_code_key(code);
    }
    let named = match key {
        "`" | "-" | "=" | "[" | "]" | "\\" | ";" | "'" | "," | "." | "/" | "+" => key,
        "up" | "down" | "left" | "right" | "pageup" | "pagedown" | "home" | "end" | "insert"
        | "delete" | "backspace" | "tab" | "enter" | "escape" | "space" => key,
        "numpad_multiply" => "*",
        "numpad_add" => "+",
        "numpad_subtract" => "-",
        "numpad_decimal" => ".",
        "numpad_divide" => "/",
        _ => "",
    };
    if !named.is_empty() {
        return Some(named.to_string());
    }
    plain_key(key)
        .or_else(|| key.strip_prefix("numpad").and_then(plain_key))
        .or_else(|| function_key(key))
}

/// A lowercased scan code name such as "keya", "digit1" or "backquote".
fn scan_code_key(code: &str) -> Option<String> {
    let named = match code {
        "backquote" => "`",
        "minus" => "-",
        "equal" => "=",
        "bracketleft" => "[",
        "bracketright" => "]",
        "backslash" => "\\",
        "semicolon" => ";",
        "quote" => "'",
        "comma" => ",",
        "period" => ".",
        "slash" => "/",
        "arrowup" => "up",
        "arrowdown" => "down",
        "arrowleft" => "left",
        "arrowright" => "right",
        "space" | "enter" | "escape" | "tab" | "backspace" | "delete" | "insert" | "home"
        | "end" | "pageup" | "pagedown" => code,
        _ => "",
    };
    if !named.is_empty() {
        return Some(named.to_string());
    }
    code.strip_prefix("key")
        .and_then(plain_key)
        .or_else(|| code.strip_prefix("digit").and_then(plain_key))
        .or_else(|| function_key(code))
}

// ---------------------------------------------------------------------------
// VS Code

/// VS Code command ids and the Devixar commands they correspond to.
const VSCODE_COMMANDS: &[(&str, &str)] = &[
    ("workbench.action.quickOpen", "go-to-file"),
    ("git.commit", "git-commit"),
    ("workbench.action.editor.nextChange", "next-change"),
    ("workbench.action.editor.previousChange", "previous-change"),
    ("git.revertSelectedRanges", "rollback-lines"),
    ("git.push", "git-push"),
    ("git.pull", "git-pull"),
    ("workbench.action.openRecent", "recent-files"),
    (
        "workbench.action.showAllEditorsByMostRecentlyUsed",
        "recent-files",
    ),
    (
        "workbench.action.quickOpenPreviousRecentlyUsedEditor",
        "switch-file",
    ),
    (
        "workbench.action.quickOpenPreviousRecentlyUsedEditorInGroup",
        "switch-file",
    ),
    ("workbench.action.findInFiles", "find-in-files"),
    ("workbench.view.search", "find-in-files"),
    ("workbench.action.replaceInFiles", "replace-in-files"),
    ("workbench.action.gotoSymbol", "file-structure"),
    ("workbench.action.showAllSymbols", "go-to-symbol"),
    ("workbench.action.showCommands", "find-action"),
    ("workbench.action.tasks.runTask", "run-task"),
    ("workbench.action.debug.run", "rerun"),
    ("workbench.action.tasks.reRunTask", "rerun-last"),
    ("testing.reRunLastRun", "rerun-last"),
    ("testing.runAtCursor", "run-context"),
    ("workbench.action.tasks.build", "build"),
    ("workbench.view.explorer", "toggle-project"),
    ("outline.focus", "toggle-structure"),
    (
        "workbench.action.terminal.toggleTerminal",
        "toggle-terminal",
    ),
    ("workbench.view.scm", "toggle-git"),
    ("workbench.action.terminal.new", "new-terminal"),
    ("workbench.action.openSettings", "settings"),
    ("workbench.action.openSettings2", "settings"),
    ("workbench.action.openGlobalSettings", "settings"),
    (
        "workbench.files.action.showActiveFileInExplorer",
        "select-in-project",
    ),
    ("editor.action.formatDocument", "format"),
    ("editor.action.organizeImports", "optimize-imports"),
    ("editor.action.reindentlines", "auto-indent"),
    ("editor.action.reindentselectedlines", "auto-indent"),
    ("editor.action.commentLine", "comment-line"),
    ("editor.action.insertSnippet", "insert-snippet"),
    ("editor.action.blockComment", "comment-block"),
    ("editor.action.copyLinesDownAction", "duplicate-line"),
    ("editor.action.duplicateSelection", "duplicate-line"),
    ("editor.action.deleteLines", "delete-line"),
    ("editor.action.moveLinesUpAction", "move-line-up"),
    ("editor.action.moveLinesDownAction", "move-line-down"),
    ("workbench.action.gotoLine", "go-to-line"),
    ("editor.action.revealDefinition", "go-to-definition"),
    ("editor.action.goToDeclaration", "go-to-definition"),
    ("editor.action.goToReferences", "show-usages"),
    ("workbench.actions.view.problems", "toggle-problems"),
    ("references-view.findReferences", "find-usages"),
    ("editor.action.rename", "rename-symbol"),
    ("editor.action.quickFix", "code-actions"),
    ("editor.action.refactor", "code-actions"),
    ("editor.action.goToImplementation", "go-to-implementation"),
    ("editor.action.goToTypeDefinition", "go-to-type-declaration"),
    ("workbench.view.search", "toggle-search"),
    ("notifications.toggleList", "toggle-notifications"),
    ("editor.action.triggerSuggest", "completion"),
    ("editor.action.showHover", "quick-docs"),
    ("editor.action.triggerParameterHints", "parameter-info"),
    ("actions.find", "find"),
    ("editor.action.startFindReplaceAction", "replace"),
    ("workbench.action.files.save", "save"),
    ("workbench.action.files.saveAll", "save-all"),
    ("workbench.action.closeActiveEditor", "close-tab"),
    ("workbench.action.nextEditor", "next-tab"),
    ("workbench.action.nextEditorInGroup", "next-tab"),
    ("workbench.action.previousEditor", "previous-tab"),
    ("workbench.action.previousEditorInGroup", "previous-tab"),
    ("workbench.action.debug.start", "debug"),
    ("workbench.action.debug.continue", "debug-resume"),
    ("workbench.action.debug.stepOver", "step-over"),
    ("workbench.action.debug.stepInto", "step-into"),
    ("workbench.action.debug.stepOut", "step-out"),
    ("workbench.action.debug.stop", "debug-stop"),
    ("editor.debug.action.toggleBreakpoint", "toggle-breakpoint"),
    (
        "editor.debug.action.conditionalBreakpoint",
        "edit-breakpoint",
    ),
    ("editor.debug.action.selectionToWatch", "add-to-watches"),
    ("workbench.action.navigateBack", "navigate-back"),
    ("workbench.action.navigateForward", "navigate-forward"),
    ("workbench.action.reopenClosedEditor", "reopen-closed-tab"),
    ("editor.action.joinLines", "join-lines"),
    ("editor.action.sortLinesAscending", "sort-lines"),
    ("editor.action.insertLineAfter", "start-new-line"),
    ("editor.action.insertLineBefore", "start-new-line-above"),
    ("editor.action.toggleWordWrap", "soft-wrap"),
    ("editor.action.marker.next", "next-problem"),
    ("editor.action.marker.prev", "previous-problem"),
    ("editor.fold", "collapse"),
    ("editor.unfold", "expand"),
    ("editor.foldAll", "collapse-all"),
    ("editor.unfoldAll", "expand-all"),
];

/// VS Code's default Linux shortcuts for the Devixar commands that have one,
/// already in GPUI form. Save All has none on Linux (only Windows and macOS).
const VSCODE_DEFAULTS: &[(&str, &str)] = &[
    ("go-to-file", "ctrl-p"),
    ("go-to-file", "ctrl-e"),
    ("recent-files", "ctrl-r"),
    ("find-in-files", "ctrl-shift-f"),
    ("replace-in-files", "ctrl-shift-h"),
    ("file-structure", "ctrl-shift-o"),
    ("go-to-symbol", "ctrl-t"),
    ("find-action", "ctrl-shift-p"),
    ("find-action", "f1"),
    ("rerun", "ctrl-f5"),
    ("rerun-last", "ctrl-; l"),
    ("run-context", "ctrl-; c"),
    ("build", "ctrl-shift-b"),
    ("toggle-project", "ctrl-shift-e"),
    ("toggle-terminal", "ctrl-`"),
    ("toggle-git", "ctrl-shift-g"),
    ("new-terminal", "ctrl-shift-`"),
    ("settings", "ctrl-,"),
    ("format", "ctrl-shift-i"),
    ("optimize-imports", "alt-shift-o"),
    ("comment-line", "ctrl-/"),
    ("comment-block", "ctrl-shift-a"),
    ("duplicate-line", "ctrl-alt-shift-down"),
    ("delete-line", "ctrl-shift-k"),
    ("move-line-up", "alt-up"),
    ("move-line-down", "alt-down"),
    ("go-to-line", "ctrl-g"),
    ("go-to-definition", "f12"),
    ("find-usages", "shift-f12"),
    ("rename-symbol", "f2"),
    ("code-actions", "ctrl-."),
    ("go-to-implementation", "ctrl-f12"),
    ("completion", "ctrl-space"),
    ("quick-docs", "ctrl-k ctrl-i"),
    ("parameter-info", "ctrl-shift-space"),
    ("find", "ctrl-f"),
    ("replace", "ctrl-h"),
    ("save", "ctrl-s"),
    ("close-tab", "ctrl-w"),
    ("close-tab", "ctrl-f4"),
    ("next-tab", "ctrl-pagedown"),
    ("previous-tab", "ctrl-pageup"),
    ("debug", "f5"),
    ("debug-resume", "f5"),
    ("step-over", "f10"),
    ("step-into", "f11"),
    ("step-out", "shift-f11"),
    ("debug-stop", "shift-f5"),
    ("toggle-breakpoint", "f9"),
    ("navigate-back", "ctrl-alt--"),
    ("navigate-forward", "ctrl-shift--"),
    ("reopen-closed-tab", "ctrl-shift-t"),
    ("start-new-line", "ctrl-enter"),
    ("start-new-line-above", "ctrl-shift-enter"),
    ("soft-wrap", "alt-z"),
    ("next-problem", "f8"),
    ("previous-problem", "shift-f8"),
    ("collapse", "ctrl-shift-["),
    ("expand", "ctrl-shift-]"),
];

/// VS Code's default Linux keybindings for the Devixar commands that have
/// one, as (command id, keystroke).
pub fn vscode_default_keymap() -> Vec<(String, String)> {
    VSCODE_DEFAULTS
        .iter()
        .map(|(command, keystroke)| (command.to_string(), keystroke.to_string()))
        .collect()
}

fn vscode_command(id: &str) -> Option<&'static str> {
    VSCODE_COMMANDS
        .iter()
        .find(|(vscode, _)| *vscode == id)
        .map(|(_, ours)| *ours)
}

/// A VS Code language id as Devixar's, with how firmly it speaks for it.
fn vscode_language(id: &str) -> Option<(&'static str, u8)> {
    Some(match id {
        "typescriptreact" => ("tsx", EXACT),
        "shellscript" => ("bash", EXACT),
        "makefile" => ("make", EXACT),
        "jsonc" => ("json", NEAR),
        "less" => ("css", NEAR),
        "sass" => ("scss", NEAR),
        "hcl" => ("terraform", NEAR),
        "dockerfile" | "docker" => ("dockerfile", EXACT),
        "javascriptreact" => ("javascript", NEAR),
        "dockercompose" => ("yaml", NEAR),
        "properties" => ("ini", NEAR),
        _ => return LANGUAGES.iter().find(|l| **l == id).map(|l| (*l, EXACT)),
    })
}

/// VS Code installations that have a user settings folder.
pub fn vscode_installations() -> Vec<Installation> {
    let mut candidates = Vec::new();
    if let Some(config) = dirs::config_dir() {
        for (folder, name) in [
            ("Code", "VS Code"),
            ("Code - OSS", "Code - OSS"),
            ("VSCodium", "VSCodium"),
            ("Cursor", "Cursor"),
        ] {
            candidates.push((config.join(folder).join("User"), name));
        }
    }
    if let Some(home) = dirs::home_dir() {
        let flatpak = home.join(".var/app/com.visualstudio.code/config/Code/User");
        candidates.push((flatpak, "VS Code (Flatpak)"));
    }
    candidates
        .into_iter()
        .filter(|(dir, _)| dir.is_dir())
        .map(|(dir, name)| Installation {
            name: name.to_string(),
            dir,
        })
        .collect()
}

/// The installation name for a VS Code user folder, from the folder of the
/// app it belongs to.
fn vscode_source_name(user_dir: &Path) -> String {
    if user_dir
        .components()
        .any(|c| c.as_os_str() == "com.visualstudio.code")
    {
        return "VS Code (Flatpak)".into();
    }
    let app = user_dir
        .parent()
        .and_then(Path::file_name)
        .and_then(|n| n.to_str());
    match app {
        Some(name @ ("Code - OSS" | "VSCodium" | "Cursor")) => name.into(),
        _ => "VS Code".into(),
    }
}

/// Reads settings.json and keybindings.json from a VS Code user folder.
pub fn from_vscode(user_dir: &Path) -> Imported {
    let mut out = Imported {
        source: vscode_source_name(user_dir),
        ..Imported::default()
    };
    let settings = read(&user_dir.join("settings.json"));
    let keybindings = read(&user_dir.join("keybindings.json"));
    if settings.is_none() && keybindings.is_none() {
        out.note("Found no settings.json or keybindings.json: the settings there are the defaults");
    }
    vscode_projects(user_dir, &mut out);
    if let Some(text) = settings {
        out.merge(parse_vscode_settings(&text));
    }
    if let Some(text) = keybindings {
        let (keymap, skipped) = parse_vscode_keybindings(&text);
        out.merge(Imported {
            keymap,
            skipped,
            ..Imported::default()
        });
    }
    out
}

/// A `file://` URI as a path, with its percent-encoding undone. None for any
/// other kind: folders on other computers (SSH, WSL, containers) and virtual
/// file systems. `windows`: take the slash off `/c:/Users/…`.
fn file_uri_path(uri: &str, windows: bool) -> Option<PathBuf> {
    let rest = uri.strip_prefix("file://")?;
    // "file:///path" has no host; "file://server/share" is a network share.
    let (host, path) = match rest.find('/') {
        Some(0) => ("", rest),
        Some(at) => rest.split_at(at),
        None => return None,
    };
    let mut bytes = Vec::with_capacity(path.len());
    let mut raw = path.bytes();
    while let Some(byte) = raw.next() {
        if byte != b'%' {
            bytes.push(byte);
            continue;
        }
        let hex = [raw.next()?, raw.next()?];
        let hex = std::str::from_utf8(&hex).ok()?;
        bytes.push(u8::from_str_radix(hex, 16).ok()?);
    }
    let mut path = String::from_utf8(bytes).ok()?;
    if !host.is_empty() {
        if !windows {
            return None;
        }
        path = format!("//{host}{path}");
    } else if windows {
        let mut chars = path.chars();
        let drive = (chars.next(), chars.next(), chars.next());
        if let (Some('/'), Some(letter), Some(':')) = drive
            && letter.is_ascii_alphabetic()
        {
            path.remove(0);
        }
    }
    Some(PathBuf::from(path))
}

/// What one of VS Code's `workspaceStorage/<id>/workspace.json` points at.
#[derive(Debug, PartialEq)]
enum VscodeWorkspace {
    Folder(PathBuf),
    /// A `.code-workspace` file, which lists folders.
    File(PathBuf),
    /// On another computer, or not on a disk at all.
    Remote,
}

fn parse_vscode_workspace(text: &str, windows: bool) -> Option<VscodeWorkspace> {
    let json: Json = serde_json::from_str(&strip_jsonc(text)).ok()?;
    let uri = |key: &str| match json.get(key)? {
        Json::String(uri) => Some(uri.clone()),
        // Old versions kept the URI taken apart.
        Json::Object(parts) => Some(format!(
            "{}://{}",
            json_str(parts, "scheme")?,
            json_str(parts, "path")?
        )),
        _ => None,
    };
    let local = |uri: String, kind: fn(PathBuf) -> VscodeWorkspace| {
        file_uri_path(&uri, windows).map_or(VscodeWorkspace::Remote, kind)
    };
    if let Some(folder) = uri("folder") {
        return Some(local(folder, VscodeWorkspace::Folder));
    }
    let file = uri("workspace").or_else(|| uri("configuration"))?;
    Some(local(file, VscodeWorkspace::File))
}

/// The folders a `.code-workspace` file lists; relative ones are relative
/// to the file.
fn parse_code_workspace(text: &str, file: &Path, windows: bool) -> Vec<PathBuf> {
    let Ok(json) = serde_json::from_str::<Json>(&strip_jsonc(text)) else {
        return Vec::new();
    };
    let base = file.parent().unwrap_or(Path::new(""));
    json.get("folders")
        .and_then(Json::as_array)
        .into_iter()
        .flatten()
        .filter_map(|folder| {
            if let Some(path) = folder.get("path").and_then(Json::as_str) {
                return Some(base.join(path));
            }
            file_uri_path(folder.get("uri")?.as_str()?, windows)
        })
        .collect()
}

/// The folders VS Code has opened: it keeps a `workspaceStorage/<id>` folder
/// for each, whose workspace.json says which folder or workspace file it is.
fn vscode_projects(user_dir: &Path, out: &mut Imported) {
    let Ok(entries) = fs::read_dir(user_dir.join("workspaceStorage")) else {
        return;
    };
    let mut listed = Vec::new();
    let mut remote = 0;
    for entry in entries.flatten() {
        let dir = entry.path();
        let Some(workspace) = read(&dir.join("workspace.json"))
            .and_then(|text| parse_vscode_workspace(&text, cfg!(windows)))
        else {
            continue;
        };
        // Its state file is written whenever the folder is used.
        let last_used = [dir.join("state.vscdb"), dir.clone()]
            .iter()
            .find_map(|path| fs::metadata(path).ok()?.modified().ok())
            .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
            .map_or(0, |since| since.as_secs());
        let paths = match workspace {
            VscodeWorkspace::Folder(path) => vec![path],
            VscodeWorkspace::File(file) => read(&file)
                .map(|text| parse_code_workspace(&text, &file, cfg!(windows)))
                .unwrap_or_default(),
            VscodeWorkspace::Remote => {
                remote += 1;
                continue;
            }
        };
        listed.extend(paths.into_iter().map(|path| Listed {
            path,
            name: None,
            last_used,
        }));
    }
    if remote > 0 {
        let folders = if remote == 1 { "folder" } else { "folders" };
        out.note(format!(
            "{remote} {folders} on other computers (SSH, WSL, containers) can't be opened as projects"
        ));
    }
    out.add_projects(existing_projects(listed, |_| false));
}

/// VS Code's settings and keybindings files are "JSON with comments": `//`
/// and `/* */` comments and trailing commas are allowed, and serde_json
/// takes neither. Strings are copied untouched, since URLs in them contain
/// "//".
fn strip_jsonc(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.trim_start_matches('\u{feff}').chars().peekable();
    let mut in_string = false;
    while let Some(c) = chars.next() {
        if in_string {
            out.push(c);
            if c == '\\' {
                if let Some(escaped) = chars.next() {
                    out.push(escaped);
                }
            } else if c == '"' {
                in_string = false;
            }
            continue;
        }
        match c {
            '"' => {
                in_string = true;
                out.push(c);
            }
            '/' if chars.peek() == Some(&'/') => {
                for skipped in chars.by_ref() {
                    if skipped == '\n' {
                        out.push('\n');
                        break;
                    }
                }
            }
            '/' if chars.peek() == Some(&'*') => {
                chars.next();
                let mut previous = '\0';
                for skipped in chars.by_ref() {
                    if previous == '*' && skipped == '/' {
                        break;
                    }
                    previous = skipped;
                }
                // Keep "1/**/2" from turning into "12".
                out.push(' ');
            }
            '}' | ']' => {
                let end = out.trim_end().len();
                if out[..end].ends_with(',') {
                    out.truncate(end - 1);
                }
                out.push(c);
            }
            _ => out.push(c),
        }
    }
    out
}

fn json_bool(map: &Map<String, Json>, key: &str) -> Option<bool> {
    map.get(key)?.as_bool()
}

fn json_str<'a>(map: &'a Map<String, Json>, key: &str) -> Option<&'a str> {
    map.get(key)?.as_str()
}

fn json_size(value: &Json) -> Option<usize> {
    usize::try_from(value.as_u64()?).ok().filter(|n| *n > 0)
}

/// The code style settings of a settings.json object or language block.
fn vscode_style(map: &Map<String, Json>) -> Style {
    // editor.indentSize is the indent when it is a number; its default,
    // "tabSize", means it follows editor.tabSize.
    let indent = map
        .get("editor.indentSize")
        .and_then(json_size)
        .or_else(|| map.get("editor.tabSize").and_then(json_size));
    let ruler = map
        .get("editor.rulers")
        .and_then(Json::as_array)
        .and_then(|rulers| rulers.first())
        .and_then(|first| json_size(first).or_else(|| first.get("column").and_then(json_size)));
    Style {
        indent_size: indent,
        hard_tabs: json_bool(map, "editor.insertSpaces").map(|spaces| !spaces),
        max_line_length: ruler,
        trim_trailing_whitespace: json_bool(map, "files.trimTrailingWhitespace"),
        insert_final_newline: json_bool(map, "files.insertFinalNewline"),
    }
}

/// The first concrete family in a CSS font list such as
/// "'JetBrains Mono', Consolas, monospace". Generic families are skipped
/// because Devixar picks its own fallback.
fn first_font_family(list: &str) -> Option<String> {
    const GENERIC: &[&str] = &[
        "monospace",
        "sans-serif",
        "serif",
        "cursive",
        "fantasy",
        "system-ui",
        "ui-monospace",
        "ui-sans-serif",
        "ui-serif",
        "ui-rounded",
        "math",
        "emoji",
        "fangsong",
        "-apple-system",
        "blinkmacsystemfont",
    ];
    list.split(',')
        .map(|family| family.trim().trim_matches(['\'', '"']).trim())
        .find(|family| !family.is_empty() && !GENERIC.contains(&family.to_lowercase().as_str()))
        .map(str::to_string)
}

/// The language ids of a language block key: "[php]" or
/// "[javascript][typescript]".
fn language_block_ids(key: &str) -> Option<Vec<String>> {
    let compact: String = key.chars().filter(|c| !c.is_whitespace()).collect();
    let inner = compact.strip_prefix('[')?.strip_suffix(']')?;
    Some(
        inner
            .split("][")
            .filter(|id| !id.is_empty())
            .map(str::to_string)
            .collect(),
    )
}

/// Translates the contents of a VS Code settings.json.
pub fn parse_vscode_settings(text: &str) -> Imported {
    let mut out = Imported::default();
    let root = match serde_json::from_str::<Json>(&strip_jsonc(text)) {
        Ok(Json::Object(root)) => root,
        Ok(_) => {
            out.note("settings.json isn't a JSON object, so none of it was imported");
            return out;
        }
        Err(err) => {
            out.note(format!(
                "settings.json couldn't be read ({err}), so none of it was imported"
            ));
            return out;
        }
    };

    // With auto-detect on, VS Code switches between the preferred light and
    // dark themes, and colorTheme holds whichever is showing.
    let auto_detect = json_bool(&root, "window.autoDetectColorScheme") == Some(true);
    let color_theme = json_str(&root, "workbench.colorTheme");
    if auto_detect {
        out.set_str("theme", "system");
    } else if let Some(name) = color_theme {
        match theme_mode(name) {
            Some(mode) => out.set_str("theme", mode),
            None => out.note(format!(
                "Couldn't tell whether color theme “{name}” is light or dark, so the theme mode wasn't imported"
            )),
        }
    }
    let syntax_source = color_theme.or_else(|| {
        if auto_detect {
            json_str(&root, "workbench.preferredDarkColorTheme")
                .or_else(|| json_str(&root, "workbench.preferredLightColorTheme"))
        } else {
            None
        }
    });
    if let Some(name) = syntax_source {
        match vscode_syntax_theme(name) {
            Some(family) => out.set_str("syntax_theme", family),
            None => out.note(format!(
                "Color theme “{name}” has no matching Devixar syntax theme; kept the current one"
            )),
        }
    }

    if let Some(list) = json_str(&root, "editor.fontFamily") {
        match first_font_family(list) {
            Some(family) => out.set_str("mono_font", &family),
            None => out.note(format!(
                "Editor font “{list}” names only generic families, so it wasn't imported"
            )),
        }
    }
    if let Some(size) = root.get("editor.fontSize").and_then(Json::as_f64)
        && size > 0.0
    {
        out.set("editor_font_size", Value::Float(size));
    }

    match json_str(&root, "files.autoSave") {
        Some("off") => {
            out.set("autosave", Value::Bool(false));
            out.set("autosave_delay", Value::Int(0));
        }
        Some("afterDelay") => {
            out.set("autosave", Value::Bool(true));
            // Milliseconds there (1000 by default), seconds here.
            let ms = root
                .get("files.autoSaveDelay")
                .and_then(Json::as_f64)
                .unwrap_or(1000.0);
            out.set(
                "autosave_delay",
                Value::Int(((ms / 1000.0).ceil() as i64).max(1)),
            );
        }
        Some("onFocusChange" | "onWindowChange") => {
            out.set("autosave", Value::Bool(true));
            out.set("autosave_delay", Value::Int(0));
        }
        Some(other) => out.note(format!("files.autoSave “{other}” isn't a known value")),
        None => {}
    }
    // Project tree. VS Code follows the open tab by default, Devixar not:
    // only a value set there is taken over.
    match root.get("explorer.autoReveal") {
        Some(Json::Bool(on)) => out.set("select_opened_file", Value::Bool(*on)),
        Some(Json::String(_)) => out.set("select_opened_file", Value::Bool(true)),
        _ => {}
    }
    if let Some(on) = root.get("explorer.compactFolders").and_then(Json::as_bool) {
        out.set("compact_folders", Value::Bool(on));
    }
    match json_str(&root, "editor.renderWhitespace") {
        Some("all" | "boundary" | "trailing") => out.set("show_whitespace", Value::Bool(true)),
        Some("none" | "selection") => out.set("show_whitespace", Value::Bool(false)),
        Some(other) => out.note(format!(
            "editor.renderWhitespace “{other}” isn't a known value"
        )),
        None => {}
    }

    let default = vscode_style(&root);
    if let Some(size) = default.indent_size.and_then(|n| i64::try_from(n).ok()) {
        out.set("tab_size", Value::Int(size));
    }
    let mut entries = vec![(EXACT + SINGLE, "default", default)];
    for (key, value) in &root {
        let (Some(ids), Some(block)) = (language_block_ids(key), value.as_object()) else {
            continue;
        };
        let style = vscode_style(block);
        if style.is_empty() {
            continue;
        }
        let single = if ids.len() == 1 { SINGLE } else { 0 };
        for id in &ids {
            match vscode_language(id) {
                Some((language, rank)) => entries.push((rank + single, language, style.clone())),
                None => out.note(format!(
                    "Code style for VS Code language “{id}” wasn't imported: Devixar doesn't support that language"
                )),
            }
        }
    }
    out.add_styles(ranked_styles(entries));
    if let Some(map) = root.get("files.associations").and_then(Json::as_object) {
        for (pattern, language) in map {
            let Some(language) = language.as_str() else {
                continue;
            };
            match vscode_language(language) {
                Some((ours, _)) => out
                    .file_associations
                    .push((pattern.clone(), ours.to_string())),
                None => out.note(format!(
                    "File association {pattern} → {language}: Devixar has no {language}"
                )),
            }
        }
    }
    out
}

/// Translates the contents of a VS Code keybindings.json into
/// (Devixar command id, keystroke) pairs, plus notes on what was left out.
pub fn parse_vscode_keybindings(text: &str) -> (Vec<(String, String)>, Vec<String>) {
    let mut keymap = Vec::new();
    let mut skipped = Vec::new();
    let entries = match serde_json::from_str::<Json>(&strip_jsonc(text)) {
        Ok(Json::Array(entries)) => entries,
        Ok(_) => {
            skipped
                .push("keybindings.json isn't a JSON list, so no shortcuts were imported".into());
            return (keymap, skipped);
        }
        Err(err) => {
            skipped.push(format!(
                "keybindings.json couldn't be read ({err}), so no shortcuts were imported"
            ));
            return (keymap, skipped);
        }
    };
    for entry in &entries {
        let (Some(key), Some(command)) = (
            entry.get("key").and_then(Json::as_str),
            entry.get("command").and_then(Json::as_str),
        ) else {
            continue;
        };
        if let Some(removed) = command.strip_prefix('-') {
            push_unique(
                &mut skipped,
                format!(
                    "Removal of the default shortcut {key} from {removed} isn't imported; Devixar keeps its own defaults"
                ),
            );
            continue;
        }
        let Some(target) = vscode_command(command) else {
            push_unique(
                &mut skipped,
                format!("VS Code command {command} has no Devixar equivalent"),
            );
            continue;
        };
        // A command with arguments does something narrower than the plain
        // command, such as running one named task instead of offering a list.
        if entry.get("args").is_some() {
            push_unique(
                &mut skipped,
                format!(
                    "Shortcut {key} runs {command} with arguments, which Devixar's {target} doesn't take"
                ),
            );
            continue;
        }
        match vscode_keystroke(key) {
            Some(keystroke) => push_unique(&mut keymap, (target.to_string(), keystroke)),
            None => push_unique(
                &mut skipped,
                format!("Shortcut {key} for {command} uses a key Devixar can't bind"),
            ),
        }
    }
    (keymap, skipped)
}

// ---------------------------------------------------------------------------
// JetBrains

/// JetBrains action ids and the Devixar commands they correspond to.
const JETBRAINS_ACTIONS: &[(&str, &str)] = &[
    ("Back", "navigate-back"),
    ("Forward", "navigate-forward"),
    ("ReopenClosedTab", "reopen-closed-tab"),
    ("EditorJoinLines", "join-lines"),
    ("EditorToggleCase", "toggle-case"),
    ("EditorStartNewLine", "start-new-line"),
    ("EditorStartNewLineBefore", "start-new-line-above"),
    ("EditorToggleUseSoftWraps", "soft-wrap"),
    ("GotoNextError", "next-problem"),
    ("GotoPreviousError", "previous-problem"),
    ("CollapseRegion", "collapse"),
    ("ExpandRegion", "expand"),
    ("CollapseAllRegions", "collapse-all"),
    ("ExpandAllRegions", "expand-all"),
    ("HideAllWindows", "hide-tool-windows"),
    ("GotoFile", "go-to-file"),
    ("RecentFiles", "recent-files"),
    ("CheckinProject", "git-commit"),
    ("VcsShowNextChangeMarker", "next-change"),
    ("VcsShowPrevChangeMarker", "previous-change"),
    ("Vcs.RollbackChangedLines", "rollback-lines"),
    ("Vcs.Push", "git-push"),
    ("Vcs.UpdateProject", "git-pull"),
    ("Switcher", "switch-file"),
    ("FindInPath", "find-in-files"),
    ("ReplaceInPath", "replace-in-files"),
    ("PasteMultiple", "paste-from-history"),
    ("InsertLiveTemplate", "insert-snippet"),
    ("FileStructurePopup", "file-structure"),
    ("GotoSymbol", "go-to-symbol"),
    ("GotoClass", "go-to-symbol"),
    ("GotoAction", "find-action"),
    ("ChooseRunConfiguration", "run-task"),
    ("Run", "rerun"),
    ("Rerun", "rerun-last"),
    ("RunClass", "run-context"),
    ("CompileDirty", "build"),
    ("CompileProject", "build"),
    ("ActivateProjectToolWindow", "toggle-project"),
    ("ActivateStructureToolWindow", "toggle-structure"),
    ("ActivateDocumentationToolWindow", "toggle-docs"),
    ("ActivateTerminalToolWindow", "toggle-terminal"),
    ("ActivateVersionControlToolWindow", "toggle-git"),
    ("Terminal.NewTab", "new-terminal"),
    ("ShowSettings", "settings"),
    ("SelectIn", "select-in-project"),
    ("SelectInProjectView", "select-in-project"),
    ("ReformatCode", "format"),
    ("OptimizeImports", "optimize-imports"),
    ("AutoIndentLines", "auto-indent"),
    ("CommentByLineComment", "comment-line"),
    ("CommentByBlockComment", "comment-block"),
    ("EditorDuplicate", "duplicate-line"),
    ("EditorDeleteLine", "delete-line"),
    ("MoveLineUp", "move-line-up"),
    ("MoveStatementUp", "move-line-up"),
    ("MoveLineDown", "move-line-down"),
    ("MoveStatementDown", "move-line-down"),
    ("GotoLine", "go-to-line"),
    ("GotoDeclaration", "go-to-definition"),
    ("GotoDeclarationOnly", "go-to-definition"),
    ("FindUsages", "find-usages"),
    ("ShowUsages", "show-usages"),
    ("ActivateProblemsViewToolWindow", "toggle-problems"),
    ("RenameElement", "rename-symbol"),
    ("ShowIntentionActions", "code-actions"),
    ("Refactorings.QuickListPopupAction", "code-actions"),
    ("GotoImplementation", "go-to-implementation"),
    ("GotoTypeDeclaration", "go-to-type-declaration"),
    ("ActivateFindToolWindow", "toggle-search"),
    ("ActivateNotificationsToolWindow", "toggle-notifications"),
    ("CodeCompletion", "completion"),
    ("QuickJavaDoc", "quick-docs"),
    ("Find", "find"),
    ("Replace", "replace"),
    ("SaveDocument", "save"),
    ("SaveAll", "save-all"),
    ("CloseContent", "close-tab"),
    ("CloseEditor", "close-tab"),
    ("NextTab", "next-tab"),
    ("PreviousTab", "previous-tab"),
    ("Debug", "debug"),
    ("Resume", "debug-resume"),
    ("StepOver", "step-over"),
    ("StepInto", "step-into"),
    ("StepOut", "step-out"),
    ("Stop", "debug-stop"),
    ("ToggleLineBreakpoint", "toggle-breakpoint"),
    ("ViewBreakpoints", "edit-breakpoint"),
    ("Debugger.AddToWatch", "add-to-watches"),
];

fn jetbrains_command(action: &str) -> Option<&'static str> {
    JETBRAINS_ACTIONS
        .iter()
        .find(|(id, _)| *id == action)
        .map(|(_, ours)| *ours)
}

/// The Devixar languages a JetBrains `<codeStyleSettings language="...">`
/// block speaks for. TSX files use the TypeScript style in JetBrains IDEs,
/// and C and C++ share the "ObjectiveC" one.
fn jetbrains_languages(name: &str) -> &'static [(&'static str, u8)] {
    const ONE: u8 = EXACT + SINGLE;
    const FILL: u8 = NEAR + SINGLE;
    match name.to_ascii_lowercase().as_str() {
        "php" => &[("php", ONE)],
        "javascript" => &[("javascript", ONE)],
        "typescript" => &[("typescript", ONE), ("tsx", FILL)],
        "typescript jsx" => &[("tsx", ONE)],
        "python" => &[("python", ONE)],
        "go" => &[("go", ONE)],
        "rust" => &[("rust", ONE)],
        "objectivec" => &[("c", ONE), ("cpp", FILL)],
        "c++" => &[("cpp", ONE)],
        "java" => &[("java", ONE)],
        "kotlin" => &[("kotlin", ONE)],
        "swift" => &[("swift", ONE)],
        "shell script" | "bash" => &[("bash", ONE)],
        "sql" => &[("sql", ONE)],
        "css" => &[("css", ONE)],
        "scss" | "sass" => &[("scss", ONE)],
        "less" => &[("css", FILL)],
        "xml" => &[("xml", ONE)],
        "ruby" => &[("ruby", ONE)],
        "hcl" | "terraform" => &[("terraform", ONE)],
        "lua" => &[("lua", ONE)],
        "c#" | "csharp" => &[("csharp", ONE)],
        "scala" => &[("scala", ONE)],
        "elixir" => &[("elixir", ONE)],
        "graphql" => &[("graphql", ONE)],
        "protobuf" => &[("proto", ONE)],
        "cmake" => &[("cmake", ONE)],
        "twig" => &[("twig", ONE)],
        "html" => &[("html", ONE)],
        "json" => &[("json", ONE)],
        "yaml" => &[("yaml", ONE)],
        "toml" => &[("toml", ONE)],
        "markdown" => &[("markdown", ONE)],
        "makefile" => &[("make", ONE)],
        "dockerfile" => &[("dockerfile", ONE)],
        _ => &[],
    }
}

/// Built-in keymaps that are, or differ trivially from, the JetBrains
/// defaults Devixar already uses.
fn is_default_jetbrains_keymap(name: &str) -> bool {
    matches!(
        name,
        "$default" | "Default for XWin" | "Default for GNOME" | "Default for KDE"
    )
}

fn xml_bool(value: &str) -> Option<bool> {
    match value.trim().to_ascii_lowercase().as_str() {
        "true" => Some(true),
        "false" => Some(false),
        _ => None,
    }
}

fn xml_size(value: &str) -> Option<usize> {
    value.trim().parse().ok().filter(|n| *n > 0)
}

/// The value of `<option name="..." value="..."/>` directly under `node`.
fn option_value<'a>(node: Node<'a, '_>, name: &str) -> Option<&'a str> {
    node.children()
        .find(|n| n.has_tag_name("option") && n.attribute("name") == Some(name))?
        .attribute("value")
}

/// A settings file's `<component name="...">`. Files usually hold one, but
/// options/other.xml collects many.
fn component<'a, 'i>(doc: &'a Document<'i>, name: &str) -> Option<Node<'a, 'i>> {
    doc.descendants()
        .find(|n| n.has_tag_name("component") && n.attribute("name") == Some(name))
}

/// "PhpStorm2025.3" as ("PhpStorm", "2025.3"); None for anything else.
fn split_product_version(dir_name: &str) -> Option<(&str, &str)> {
    let at = dir_name.find(|c: char| c.is_ascii_digit())?;
    let (product, version) = dir_name.split_at(at);
    let valid = !product.is_empty()
        && product.chars().all(|c| c.is_ascii_alphabetic())
        && version
            .split('.')
            .all(|part| !part.is_empty() && part.chars().all(|c| c.is_ascii_digit()));
    valid.then_some((product, version))
}

/// Config folder names are product codes; most read fine as they are.
fn product_name(product: &str) -> &str {
    match product {
        "IntelliJIdea" => "IntelliJ IDEA",
        "IdeaIC" => "IntelliJ IDEA Community",
        "PyCharmCE" => "PyCharm Community",
        other => other,
    }
}

fn jetbrains_display_name(dir_name: &str) -> String {
    match split_product_version(dir_name) {
        Some((product, version)) => format!("{} {version}", product_name(product)),
        None => dir_name.to_string(),
    }
}

/// JetBrains IDE config folders in ~/.config/JetBrains, newest version first
/// per product.
pub fn jetbrains_installations() -> Vec<Installation> {
    dirs::config_dir()
        .map(|config| jetbrains_installations_in(&config.join("JetBrains")))
        .unwrap_or_default()
}

fn jetbrains_installations_in(root: &Path) -> Vec<Installation> {
    let Ok(entries) = fs::read_dir(root) else {
        return Vec::new();
    };
    // Only folders with options/ hold settings; the rest are leftovers such
    // as backups, or tools that share the folder.
    let mut found: Vec<(String, Vec<u32>, Installation)> = entries
        .flatten()
        .filter_map(|entry| {
            let dir = entry.path();
            let dir_name = entry.file_name().into_string().ok()?;
            let (product, version) = split_product_version(&dir_name)?;
            if !dir.join("options").is_dir() {
                return None;
            }
            let order = version.split('.').filter_map(|p| p.parse().ok()).collect();
            let product = product_name(product).to_string();
            let name = format!("{product} {version}");
            Some((product, order, Installation { name, dir }))
        })
        .collect();
    found.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| b.1.cmp(&a.1)));
    found
        .into_iter()
        .map(|(_, _, installation)| installation)
        .collect()
}

/// Finds the scheme file in `dir` whose root element is called `name`.
/// Usually that is `<name>.<ext>`, but JetBrains replaces characters that
/// can't be in file names, so fall back to looking inside each file.
fn find_named_file(dir: &Path, ext: &str, name: &str) -> Option<String> {
    let root_name = |xml: &str| {
        Document::parse(xml)
            .ok()
            .and_then(|doc| doc.root_element().attribute("name").map(str::to_string))
    };
    if !name.contains(['/', '\\']) {
        let direct = read(&dir.join(format!("{name}.{ext}")));
        if let Some(xml) = direct
            && root_name(&xml).as_deref() == Some(name)
        {
            return Some(xml);
        }
    }
    fs::read_dir(dir).ok()?.flatten().find_map(|entry| {
        let path = entry.path();
        if path.extension().and_then(|e| e.to_str()) != Some(ext) {
            return None;
        }
        read(&path).filter(|xml| root_name(xml).as_deref() == Some(name))
    })
}

/// Reads a JetBrains IDE config folder such as ~/.config/JetBrains/PhpStorm2025.3.
pub fn from_jetbrains(dir: &Path) -> Imported {
    let dir_name = dir.file_name().and_then(|n| n.to_str()).unwrap_or_default();
    let mut out = Imported {
        source: jetbrains_display_name(dir_name),
        ..Imported::default()
    };
    let options = dir.join("options");
    let option_file = |name: &str| read(&options.join(name));

    if let Some(xml) = option_file("laf.xml") {
        out.merge(jetbrains_laf(&xml));
    }
    if let Some(xml) = option_file("editor-font.xml") {
        out.merge(jetbrains_editor_font(&xml));
    }
    // A color scheme can carry its own font, which then beats editor-font.xml.
    if let Some(name) =
        option_file("colors.scheme.xml").and_then(|xml| jetbrains_color_scheme(&xml))
    {
        let scheme_file = find_named_file(&dir.join("colors"), "icls", &name);
        out.merge(jetbrains_colors(&name, scheme_file.as_deref()));
    }
    // Recent versions keep the UI font in other.xml; older ones in ui.lnf.xml.
    for name in ["ui.lnf.xml", "other.xml"] {
        if let Some(xml) = option_file(name) {
            out.merge(jetbrains_ui_font(&xml));
        }
    }
    for name in ["general.xml", "ide.general.xml"] {
        if let Some(xml) = option_file(name) {
            out.merge(jetbrains_general(&xml));
        }
    }
    if let Some(xml) = option_file("editor.xml") {
        out.merge(jetbrains_editor(&xml));
    }

    // The IDE remembers the scheme only when it isn't "Default", and the
    // Default scheme has a file only once it was changed.
    let scheme = option_file("code.style.schemes.xml")
        .and_then(|xml| jetbrains_code_scheme_name(&xml))
        .unwrap_or_else(|| "Default".into());
    match find_named_file(&dir.join("codestyles"), "xml", &scheme) {
        Some(xml) => out.add_styles(parse_jetbrains_code_scheme(&xml)),
        None if scheme != "Default" => {
            out.note(format!(
                "Code style scheme “{scheme}” has no file in codestyles/"
            ));
        }
        None => {}
    }

    // keymap.xml only exists once a keymap other than the platform default
    // was picked.
    if let Some(active) = option_file("keymap.xml").and_then(|xml| jetbrains_active_keymap(&xml)) {
        out.merge(jetbrains_keymaps(&dir.join("keymaps"), &active));
    }

    jetbrains_projects(dir, &mut out);
    out
}

/// The projects on the list of the IDE whose config folder is `dir`.
fn jetbrains_projects(dir: &Path, out: &mut Imported) {
    let options = dir.join("options");
    let mut listed = Vec::new();
    if let Some(home) = dirs::home_dir() {
        // Rider keeps its solutions in a file of their own.
        for name in ["recentProjects.xml", "recentSolutions.xml"] {
            if let Some(xml) = read(&options.join(name)) {
                listed.extend(parse_jetbrains_recent_projects(&xml, &home));
            }
        }
    }
    for entry in &mut listed {
        // A project's own name is in its .idea folder.
        if entry.name.is_none() {
            entry.name = read(&entry.path.join(".idea").join(".name"));
        }
    }
    // The IDEs' own folders hold what they call projects too (DataGrip's
    // default one, scratches); those are no folders of code.
    let own = dir
        .parent()
        .and_then(|all| dunce::canonicalize(all).ok())
        .unwrap_or_else(|| dir.to_path_buf());
    out.add_projects(existing_projects(listed, |root| root.starts_with(&own)));
}

/// One installation per JetBrains product: its newest version.
pub fn jetbrains_products() -> Vec<Installation> {
    newest_per_product(jetbrains_installations())
}

/// `installations` are newest first per product, named "Product version".
fn newest_per_product(installations: Vec<Installation>) -> Vec<Installation> {
    let mut seen: Vec<String> = Vec::new();
    installations
        .into_iter()
        .filter(|found| {
            let product = found
                .name
                .rsplit_once(' ')
                .map_or(found.name.as_str(), |(product, _)| product)
                .to_string();
            let new = !seen.contains(&product);
            seen.push(product);
            new
        })
        .collect()
}

/// The projects of every editor found, each once and without any settings:
/// the newest version of each JetBrains IDE, then VS Code and its relatives.
pub fn all_projects() -> Imported {
    let mut sources = Vec::new();
    for found in jetbrains_products() {
        let mut one = Imported {
            source: found.name,
            ..Imported::default()
        };
        jetbrains_projects(&found.dir, &mut one);
        sources.push(one);
    }
    for found in vscode_installations() {
        let mut one = Imported {
            source: found.name,
            ..Imported::default()
        };
        vscode_projects(&found.dir, &mut one);
        sources.push(one);
    }
    combine_projects(sources)
}

fn combine_projects(sources: Vec<Imported>) -> Imported {
    let mut out = Imported {
        source: "other editors".into(),
        ..Imported::default()
    };
    for mut one in sources {
        // Which editor a note is about.
        for note in std::mem::take(&mut one.skipped) {
            out.note(format!("{}: {note}", one.source));
        }
        out.merge(one);
    }
    out
}

/// The projects in an IDE's recentProjects.xml, in the file's order.
/// `$USER_HOME$` in their paths is `home`.
pub fn parse_jetbrains_recent_projects(xml: &str, home: &Path) -> Vec<Listed> {
    let Ok(doc) = Document::parse(xml) else {
        return Vec::new();
    };
    doc.descendants()
        .filter(|node| node.has_tag_name("entry"))
        .filter_map(|entry| {
            let info = entry
                .descendants()
                .find(|node| node.has_tag_name("RecentProjectMetaInfo"))?;
            // Taken off the Welcome screen's list by hand.
            if info.attribute("hidden") == Some("true") {
                return None;
            }
            let key = entry.attribute("key")?;
            let path = match key.strip_prefix("$USER_HOME$") {
                Some(rest) => home.join(rest.trim_start_matches(['/', '\\'])),
                // Any other variable is a place inside the IDE.
                None if key.contains('$') => return None,
                None => PathBuf::from(key),
            };
            let time = |name: &str| {
                option_value(info, name)
                    .and_then(|value| value.parse::<u64>().ok())
                    .unwrap_or(0)
            };
            Some(Listed {
                path,
                name: info.attribute("displayName").map(str::to_string),
                last_used: time("activationTimestamp").max(time("projectOpenTimestamp")),
            })
        })
        .collect()
}

/// A project's own JetBrains code style: <root>/.idea/codeStyles/Project.xml,
/// used only when codeStyleConfig.xml there turns on USE_PER_PROJECT_SETTINGS
/// (or is missing while Project.xml exists). None when there is none.
pub fn jetbrains_project_style(root: &Path) -> Option<Vec<(String, Style)>> {
    let dir = root.join(".idea").join("codeStyles");
    if let Some(config) = read(&dir.join("codeStyleConfig.xml"))
        && !uses_project_style(&config)
    {
        return None;
    }
    let project = read(&dir.join("Project.xml"))?;
    Document::parse(&project).ok()?;
    Some(parse_jetbrains_code_scheme(&project))
}

/// Whether codeStyleConfig.xml says the project uses its own style. When it
/// doesn't, it names an IDE scheme (PREFERRED_PROJECT_CODE_STYLE) instead.
fn uses_project_style(config: &str) -> bool {
    let Ok(doc) = Document::parse(config) else {
        return false;
    };
    doc.descendants()
        .find(|n| {
            n.has_tag_name("option") && n.attribute("name") == Some("USE_PER_PROJECT_SETTINGS")
        })
        .and_then(|n| n.attribute("value"))
        .and_then(xml_bool)
        .unwrap_or(false)
}

/// Translates a JetBrains code style scheme: an IDE scheme from codestyles/
/// or a project's .idea/codeStyles/Project.xml.
pub fn parse_jetbrains_code_scheme(xml: &str) -> Vec<(String, Style)> {
    let Ok(doc) = Document::parse(xml) else {
        return Vec::new();
    };
    let Some(scheme) = doc.descendants().find(|n| n.has_tag_name("code_scheme")) else {
        return Vec::new();
    };
    // JetBrains has no editor-wide indent: each language has its own default,
    // and OTHER_INDENT_OPTIONS only covers file types without a formatter.
    // The hard wrap margin, though, is editor-wide.
    let default = Style {
        max_line_length: option_value(scheme, "RIGHT_MARGIN").and_then(xml_size),
        ..Style::default()
    };
    let mut entries = vec![(EXACT + SINGLE, "default", default)];
    for block in scheme
        .children()
        .filter(|n| n.has_tag_name("codeStyleSettings"))
    {
        let Some(language) = block.attribute("language") else {
            continue;
        };
        let indent = block.children().find(|n| n.has_tag_name("indentOptions"));
        let style = Style {
            indent_size: indent
                .and_then(|i| option_value(i, "INDENT_SIZE"))
                .and_then(xml_size),
            hard_tabs: indent
                .and_then(|i| option_value(i, "USE_TAB_CHARACTER"))
                .and_then(xml_bool),
            max_line_length: option_value(block, "RIGHT_MARGIN").and_then(xml_size),
            ..Style::default()
        };
        for &(ours, rank) in jetbrains_languages(language) {
            entries.push((rank, ours, style.clone()));
        }
    }
    ranked_styles(entries)
}

/// options/laf.xml: the IDE theme, as "system", "dark" or "light".
fn jetbrains_laf(xml: &str) -> Imported {
    let mut out = Imported::default();
    let Ok(doc) = Document::parse(xml) else {
        return out;
    };
    let Some(manager) = component(&doc, "LafManager") else {
        return out;
    };
    let autodetect = manager
        .attribute("autodetect")
        .or_else(|| option_value(manager, "autodetect"))
        .and_then(xml_bool);
    if autodetect == Some(true) {
        out.set_str("theme", "system");
        return out;
    }
    // Older versions name the look-and-feel class instead of a theme id.
    let Some(id) = manager
        .children()
        .find(|n| n.has_tag_name("laf"))
        .and_then(|laf| {
            laf.attribute("themeId")
                .or_else(|| laf.attribute("class-name"))
        })
    else {
        return out;
    };
    match theme_mode(id) {
        Some(mode) => out.set_str("theme", mode),
        None => {
            let short = id.rsplit('.').next().unwrap_or(id);
            out.note(format!(
                "Couldn't tell whether IDE theme “{short}” is light or dark, so the theme mode wasn't imported"
            ));
        }
    }
    out
}

/// options/colors.scheme.xml: the name of the editor color scheme.
fn jetbrains_color_scheme(xml: &str) -> Option<String> {
    let doc = Document::parse(xml).ok()?;
    doc.descendants()
        .find(|n| n.has_tag_name("global_color_scheme"))?
        .attribute("name")
        .map(str::to_string)
}

/// The syntax theme for a color scheme, and the font the scheme carries, if
/// any. `scheme_file` is the scheme's .icls file from colors/, which only
/// exists for schemes the user made or changed; a copy of a bundled scheme
/// names it as its parent.
fn jetbrains_colors(name: &str, scheme_file: Option<&str>) -> Imported {
    let mut out = Imported::default();
    let parent = scheme_file.and_then(|xml| {
        let doc = Document::parse(xml).ok()?;
        doc.root_element()
            .attribute("parent_scheme")
            .map(str::to_string)
    });
    let family =
        jetbrains_syntax_theme(name).or_else(|| parent.as_deref().and_then(jetbrains_syntax_theme));
    match family {
        Some(family) => out.set_str("syntax_theme", family),
        None => out.note(format!(
            "Color scheme “{}” has no matching Devixar syntax theme; kept the current one",
            scheme_display_name(name)
        )),
    }
    if let Some(xml) = scheme_file {
        out.merge(jetbrains_editor_font(xml));
    }
    out
}

/// The editor font, from options/editor-font.xml (FONT_FAMILY, FONT_SIZE) or
/// a color scheme file (EDITOR_FONT_NAME, EDITOR_FONT_SIZE).
fn jetbrains_editor_font(xml: &str) -> Imported {
    let mut out = Imported::default();
    let Ok(doc) = Document::parse(xml) else {
        return out;
    };
    let find = |names: &[&str]| {
        names.iter().find_map(|&name| {
            doc.descendants()
                .find(|n| n.has_tag_name("option") && n.attribute("name") == Some(name))
                .and_then(|n| n.attribute("value"))
                .map(str::trim)
                .filter(|v| !v.is_empty())
        })
    };
    if let Some(family) = find(&["FONT_FAMILY", "EDITOR_FONT_NAME"]) {
        out.set_str("mono_font", family);
    }
    let size = find(&["FONT_SIZE_2D", "FONT_SIZE", "EDITOR_FONT_SIZE"])
        .and_then(|v| v.parse::<f64>().ok())
        .filter(|size| *size > 0.0);
    if let Some(size) = size {
        // The size is saved multiplied by the HiDPI scale of the time, which
        // is saved next to it.
        let scale = find(&["FONT_SCALE"])
            .and_then(|v| v.parse::<f64>().ok())
            .filter(|scale| *scale > 0.0)
            .unwrap_or(1.0);
        let size = (size / scale * 10.0).round() / 10.0;
        out.set("editor_font_size", Value::Float(size));
    }
    out
}

/// The interface font, which counts only when the user turned on overriding
/// the default one.
fn jetbrains_ui_font(xml: &str) -> Imported {
    let mut out = Imported::default();
    let Ok(doc) = Document::parse(xml) else {
        return out;
    };
    let sources = [
        ("UISettings", "FONT_FACE", "OVERRIDE_NONIDEA_LAF_FONTS"),
        ("NotRoamableUiSettings", "fontFace", "overrideLafFonts"),
    ];
    for (name, face, overridden) in sources {
        let Some(settings) = component(&doc, name) else {
            continue;
        };
        let on = option_value(settings, overridden).and_then(xml_bool) == Some(true);
        let face = option_value(settings, face)
            .map(str::trim)
            .filter(|f| !f.is_empty());
        if let (true, Some(face)) = (on, face) {
            out.set_str("ui_font", face);
        }
    }
    out
}

/// options/ide.general.xml: autosave. JetBrains saves when the window loses
/// focus (autoSaveFiles, on unless turned off) and optionally when idle.
fn jetbrains_general(xml: &str) -> Imported {
    let mut out = Imported::default();
    let Ok(doc) = Document::parse(xml) else {
        return out;
    };
    let Some(settings) = component(&doc, "GeneralSettings") else {
        return out;
    };
    let on_deactivation = option_value(settings, "autoSaveFiles").and_then(xml_bool);
    let when_idle = option_value(settings, "autoSaveIfInactive").and_then(xml_bool);
    if on_deactivation == Some(true) || when_idle == Some(true) {
        out.set("autosave", Value::Bool(true));
    } else if on_deactivation == Some(false) {
        out.set("autosave", Value::Bool(false));
    }
    // "Save files if the IDE is idle for N seconds" (15 by default).
    if when_idle == Some(true) {
        let seconds = option_value(settings, "inactiveTimeout")
            .and_then(|v| v.parse::<i64>().ok())
            .unwrap_or(15);
        out.set("autosave_delay", Value::Int(seconds.max(1)));
    }
    out
}

/// options/editor.xml: whitespace display, and trailing whitespace and final
/// newline handling, which apply to every language.
fn jetbrains_editor(xml: &str) -> Imported {
    let mut out = Imported::default();
    let Ok(doc) = Document::parse(xml) else {
        return out;
    };
    let Some(settings) = component(&doc, "EditorSettings") else {
        return out;
    };
    if let Some(shown) = option_value(settings, "IS_WHITESPACES_SHOWN").and_then(xml_bool) {
        out.set("show_whitespace", Value::Bool(shown));
    }
    // "Changed" strips modified lines only; it is still stripping.
    let strip = option_value(settings, "STRIP_TRAILING_SPACES").map(|v| v != "None");
    let style = Style {
        trim_trailing_whitespace: strip,
        insert_final_newline: option_value(settings, "IS_ENSURE_NEWLINE_AT_EOF").and_then(xml_bool),
        ..Style::default()
    };
    if !style.is_empty() {
        out.add_styles(vec![("default".into(), style)]);
    }
    out
}

/// options/code.style.schemes.xml: the IDE's current code style scheme.
fn jetbrains_code_scheme_name(xml: &str) -> Option<String> {
    let doc = Document::parse(xml).ok()?;
    doc.descendants()
        .find(|n| n.has_tag_name("option") && n.attribute("name") == Some("CURRENT_SCHEME_NAME"))?
        .attribute("value")
        .map(str::to_string)
}

/// options/keymap.xml: the name of the active keymap.
fn jetbrains_active_keymap(xml: &str) -> Option<String> {
    let doc = Document::parse(xml).ok()?;
    doc.descendants()
        .find(|n| n.has_tag_name("active_keymap"))?
        .attribute("name")
        .map(str::to_string)
}

/// A keyboard shortcut as written in a keymap: first keystroke and, for a
/// chord, the second.
type RawShortcut = (String, Option<String>);

/// A keymap file before translation. Each action listed replaces all of the
/// parent keymap's shortcuts for it; listed without keyboard shortcuts, it
/// has none left.
struct RawKeymap {
    name: String,
    parent: Option<String>,
    actions: Vec<(String, Vec<RawShortcut>)>,
}

fn raw_jetbrains_keymap(xml: &str) -> Option<RawKeymap> {
    let doc = Document::parse(xml).ok()?;
    let root = doc.root_element();
    if !root.has_tag_name("keymap") {
        return None;
    }
    let actions = root
        .children()
        .filter(|n| n.has_tag_name("action"))
        .filter_map(|action| {
            let shortcuts = action
                .children()
                .filter(|n| n.has_tag_name("keyboard-shortcut"))
                .filter_map(|s| {
                    let first = s.attribute("first-keystroke")?.to_string();
                    Some((first, s.attribute("second-keystroke").map(str::to_string)))
                })
                .collect();
            Some((action.attribute("id")?.to_string(), shortcuts))
        })
        .collect();
    Some(RawKeymap {
        name: root.attribute("name").unwrap_or_default().to_string(),
        parent: root.attribute("parent").map(str::to_string),
        actions,
    })
}

fn translate_jetbrains_actions(
    actions: &[(String, Vec<RawShortcut>)],
) -> (Vec<(String, String)>, Vec<String>) {
    let mut keymap = Vec::new();
    let mut skipped = Vec::new();
    for (id, shortcuts) in actions {
        let Some(command) = jetbrains_command(id) else {
            // Taking shortcuts away from something Devixar lacks changes nothing.
            if !shortcuts.is_empty() {
                push_unique(
                    &mut skipped,
                    format!("JetBrains action {id} has no Devixar equivalent"),
                );
            }
            continue;
        };
        if shortcuts.is_empty() {
            push_unique(
                &mut skipped,
                format!(
                    "The keymap removes the shortcuts of {id}; Devixar keeps its default for {command}"
                ),
            );
            continue;
        }
        for (first, second) in shortcuts {
            let keystroke = match second {
                Some(second) => jetbrains_keystroke(first)
                    .zip(jetbrains_keystroke(second))
                    .map(|(a, b)| format!("{a} {b}")),
                None => jetbrains_keystroke(first),
            };
            match keystroke {
                Some(keystroke) => push_unique(&mut keymap, (command.to_string(), keystroke)),
                None => {
                    let written = match second {
                        Some(second) => format!("{first}, {second}"),
                        None => first.clone(),
                    };
                    push_unique(
                        &mut skipped,
                        format!("Shortcut “{written}” for {id} uses a key Devixar can't bind"),
                    );
                }
            }
        }
    }
    (keymap, skipped)
}

/// Translates a JetBrains keymap file (keymaps/<name>.xml) into
/// (Devixar command id, keystroke) pairs for the actions it changes, plus
/// notes on what was left out. The parent keymap isn't read here; see
/// [`from_jetbrains`].
#[cfg(test)]
pub fn parse_jetbrains_keymap(xml: &str) -> (Vec<(String, String)>, Vec<String>) {
    match raw_jetbrains_keymap(xml) {
        Some(raw) => translate_jetbrains_actions(&raw.actions),
        None => (Vec::new(), vec!["The keymap file couldn't be read".into()]),
    }
}

/// The active keymap's changes, following its parents while they are custom
/// keymaps too. Built-in keymaps have no file.
fn jetbrains_keymaps(dir: &Path, active: &str) -> Imported {
    let mut out = Imported::default();
    let mut chain: Vec<RawKeymap> = Vec::new();
    let mut base = None;
    let mut next = Some(active.to_string());
    while let Some(name) = next.take() {
        // A keymap can't really be its own ancestor, but a hand-edited file
        // could say so.
        if chain.len() >= 16 || chain.iter().any(|k| k.name == name) {
            break;
        }
        match find_named_file(dir, "xml", &name).and_then(|xml| raw_jetbrains_keymap(&xml)) {
            Some(keymap) => {
                next = keymap.parent.clone();
                chain.push(keymap);
            }
            None => base = Some(name),
        }
    }

    if chain.is_empty() {
        if is_default_jetbrains_keymap(active) {
            out.note(format!(
                "Keymap “{active}” is built in; Devixar uses JetBrains defaults already"
            ));
        } else {
            out.note(format!(
                "Keymap “{active}” isn't available in Devixar; Devixar uses the JetBrains default keymap"
            ));
        }
        return out;
    }
    if let Some(base) = base.as_deref()
        && !is_default_jetbrains_keymap(base)
    {
        out.note(format!(
            "Keymap “{active}” is based on “{base}”, which Devixar doesn't have; only the changes made on top of it were imported"
        ));
    }

    let mut actions: Vec<(String, Vec<RawShortcut>)> = Vec::new();
    for keymap in chain.into_iter().rev() {
        for (id, shortcuts) in keymap.actions {
            match actions.iter_mut().find(|(existing, _)| *existing == id) {
                Some(entry) => entry.1 = shortcuts,
                None => actions.push((id, shortcuts)),
            }
        }
    }
    let (keymap, skipped) = translate_jetbrains_actions(&actions);
    out.merge(Imported {
        keymap,
        skipped,
        ..Imported::default()
    });
    out
}

// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    /// Devixar's command ids, to check the tables against.
    const COMMANDS: &[&str] = crate::keymap::COMMANDS;

    /// A folder under the system temp dir, removed again when dropped.
    struct TempDir(PathBuf);

    impl TempDir {
        fn new(name: &str) -> Self {
            let path = std::env::temp_dir()
                .join(format!("devixar-import-test-{}-{name}", std::process::id()));
            let _ = fs::remove_dir_all(&path);
            fs::create_dir_all(&path).unwrap();
            Self(path)
        }

        fn write(&self, relative: &str, text: &str) {
            let path = self.0.join(relative);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, text).unwrap();
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn setting<'a>(imported: &'a Imported, key: &str) -> Option<&'a Value> {
        imported
            .settings
            .iter()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v)
    }

    fn style<'a>(styles: &'a [(String, Style)], language: &str) -> Option<&'a Style> {
        styles.iter().find(|(l, _)| l == language).map(|(_, s)| s)
    }

    fn str_value(text: &str) -> Option<Value> {
        Some(Value::Str(text.into()))
    }

    fn pairs(list: &[(&str, &str)]) -> Vec<(String, String)> {
        list.iter()
            .map(|(a, b)| (a.to_string(), b.to_string()))
            .collect()
    }

    #[test]
    fn tables_use_known_commands_and_languages() {
        for (_, command) in VSCODE_COMMANDS.iter().chain(JETBRAINS_ACTIONS) {
            assert!(COMMANDS.contains(command), "unknown command {command}");
        }
        for (command, keystroke) in VSCODE_DEFAULTS {
            assert!(COMMANDS.contains(command), "unknown command {command}");
            assert_eq!(keystroke.trim(), *keystroke);
        }
        for id in [
            "typescriptreact",
            "shellscript",
            "jsonc",
            "makefile",
            "scss",
            "less",
            "php",
        ] {
            let (language, _) = vscode_language(id).unwrap();
            assert!(LANGUAGES.contains(&language));
        }
    }

    #[test]
    fn jsonc_comments_and_trailing_commas() {
        let text = r#"
            // A line comment, with "quotes" in it
            {
                "a": "https://example.com/path", // URL keeps its slashes
                /* block
                   comment */ "b": "/* not a comment */",
                "c": "say \"hi\" // still a string",
                "d": [1, 2, 3,],
                "e": 1/**/,
            }
        "#;
        let value: Json = serde_json::from_str(&strip_jsonc(text)).unwrap();
        assert_eq!(value["a"], "https://example.com/path");
        assert_eq!(value["b"], "/* not a comment */");
        assert_eq!(value["c"], "say \"hi\" // still a string");
        assert_eq!(value["d"], serde_json::json!([1, 2, 3]));
        assert_eq!(value["e"], 1);
    }

    #[test]
    fn vscode_settings() {
        let text = r##"{
            // Fonts
            "editor.fontFamily": "'Fira Code', Consolas, 'Courier New', monospace",
            "editor.fontSize": 15,
            "workbench.colorTheme": "One Dark Pro",
            "files.autoSave": "onFocusChange",
            "editor.renderWhitespace": "boundary",
            "editor.tabSize": 2,
            "editor.insertSpaces": true,
            "editor.rulers": [100, 120],
            "files.trimTrailingWhitespace": true,
            "http.proxy": "http://proxy.example.com:3128", // ignored
            "[php]": { "editor.tabSize": 4, "editor.insertSpaces": false },
            "[javascript][typescript]": { "editor.tabSize": 3 },
            "[typescript]": { "editor.tabSize": 8 },
            "[typescriptreact]": { "editor.rulers": [{ "column": 90, "color": "#ff0000" }] },
            "[scss]": { "editor.tabSize": 6 },
            "[css]": { "editor.insertSpaces": false },
            "[haskell]": { "editor.tabSize": 2 },
            "[markdown]": { "editor.wordWrap": "on" },
            "explorer.autoReveal": "focusNoScroll",
            "explorer.compactFolders": false,
        }"##;
        let imported = parse_vscode_settings(text);
        assert_eq!(
            setting(&imported, "mono_font"),
            str_value("Fira Code").as_ref()
        );
        assert_eq!(
            setting(&imported, "editor_font_size"),
            Some(&Value::Float(15.0))
        );
        assert_eq!(setting(&imported, "theme"), str_value("dark").as_ref());
        assert_eq!(
            setting(&imported, "syntax_theme"),
            str_value("One").as_ref()
        );
        assert_eq!(setting(&imported, "autosave"), Some(&Value::Bool(true)));
        assert_eq!(
            setting(&imported, "show_whitespace"),
            Some(&Value::Bool(true))
        );
        assert_eq!(setting(&imported, "tab_size"), Some(&Value::Int(2)));
        assert_eq!(
            setting(&imported, "select_opened_file"),
            Some(&Value::Bool(true))
        );
        assert_eq!(
            setting(&imported, "compact_folders"),
            Some(&Value::Bool(false))
        );

        let styles = &imported.code_style;
        assert_eq!(styles[0].0, "default");
        assert_eq!(
            style(styles, "default"),
            Some(&Style {
                indent_size: Some(2),
                hard_tabs: Some(false),
                max_line_length: Some(100),
                trim_trailing_whitespace: Some(true),
                insert_final_newline: None,
            })
        );
        let php = style(styles, "php").unwrap();
        assert_eq!((php.indent_size, php.hard_tabs), (Some(4), Some(true)));
        assert_eq!(style(styles, "javascript").unwrap().indent_size, Some(3));
        // The language's own block beats the combined one, whatever the order.
        assert_eq!(style(styles, "typescript").unwrap().indent_size, Some(8));
        assert_eq!(style(styles, "tsx").unwrap().max_line_length, Some(90));
        // SCSS is a language of its own; CSS keeps only what its block says.
        let css = style(styles, "css").unwrap();
        assert_eq!((css.indent_size, css.hard_tabs), (None, Some(true)));
        assert_eq!(style(styles, "scss").unwrap().indent_size, Some(6));
        assert!(style(styles, "markdown").is_none());
        assert!(
            imported.skipped.iter().any(|s| s.contains("haskell")),
            "{:?}",
            imported.skipped
        );
    }

    #[test]
    fn vscode_themes() {
        let cases = [
            ("GitHub Dark Default", "dark", "GitHub"),
            ("Catppuccin Mocha", "dark", "Catppuccin"),
            ("Catppuccin Latte", "light", "Catppuccin"),
            ("Tokyo Night Storm", "dark", "Tokyo Night"),
            ("Solarized Light", "light", "Solarized"),
            ("Default Light Modern", "light", "Devixar"),
            ("Default Dark+", "dark", "Devixar"),
            ("Gruvbox Dark Hard", "dark", "Gruvbox"),
            ("Nord", "dark", "Nord"),
            ("Dracula", "dark", "Dracula"),
        ];
        for (name, mode, family) in cases {
            let imported =
                parse_vscode_settings(&format!(r#"{{"workbench.colorTheme": "{name}"}}"#));
            assert_eq!(
                setting(&imported, "theme"),
                str_value(mode).as_ref(),
                "{name}"
            );
            assert_eq!(
                setting(&imported, "syntax_theme"),
                str_value(family).as_ref(),
                "{name}"
            );
        }

        let auto = parse_vscode_settings(
            r#"{"window.autoDetectColorScheme": true, "workbench.colorTheme": "Monokai"}"#,
        );
        assert_eq!(setting(&auto, "theme"), str_value("system").as_ref());
        assert_eq!(setting(&auto, "syntax_theme"), None);
        assert!(auto.skipped.iter().any(|s| s.contains("Monokai")));

        let unknown = parse_vscode_settings(r#"{"workbench.colorTheme": "Ayu Mirage"}"#);
        assert_eq!(setting(&unknown, "theme"), None);
        assert_eq!(unknown.skipped.len(), 2, "{:?}", unknown.skipped);
    }

    #[test]
    fn vscode_settings_edge_cases() {
        let generic =
            parse_vscode_settings(r#"{"editor.fontFamily": "monospace", "files.autoSave": "off"}"#);
        assert_eq!(setting(&generic, "mono_font"), None);
        assert_eq!(setting(&generic, "autosave"), Some(&Value::Bool(false)));
        assert_eq!(setting(&generic, "autosave_delay"), Some(&Value::Int(0)));
        let delayed = parse_vscode_settings(
            r#"{"files.autoSave": "afterDelay", "files.autoSaveDelay": 2500}"#,
        );
        assert_eq!(setting(&delayed, "autosave_delay"), Some(&Value::Int(3)));
        assert_eq!(generic.skipped.len(), 1);

        let broken = parse_vscode_settings("{ not json");
        assert!(broken.settings.is_empty());
        assert_eq!(broken.skipped.len(), 1);
    }

    #[test]
    fn vscode_keybindings() {
        let text = r#"// Place your key bindings in this file
        [
            { "key": "ctrl+shift+n", "command": "workbench.action.quickOpen" },
            { "key": "ctrl+k ctrl+f", "command": "editor.action.formatDocument", "when": "editorTextFocus" },
            { "key": "ctrl+p", "command": "-workbench.action.quickOpen" },
            { "key": "alt+x", "command": "editor.action.doSomethingElse" },
            { "key": "ctrl+shift+b", "command": "workbench.action.tasks.runTask", "args": "build" },
            { "key": "ctrl+capslock", "command": "workbench.action.gotoLine" },
            { "key": "meta+[Backquote]", "command": "workbench.action.terminal.toggleTerminal" },
        ]"#;
        let (keymap, skipped) = parse_vscode_keybindings(text);
        assert_eq!(
            keymap,
            pairs(&[
                ("go-to-file", "ctrl-shift-n"),
                ("format", "ctrl-k ctrl-f"),
                ("toggle-terminal", "super-`"),
            ])
        );
        assert_eq!(skipped.len(), 4, "{skipped:?}");
        assert!(
            skipped
                .iter()
                .any(|s| s.contains("Removal") && s.contains("ctrl+p"))
        );
        assert!(skipped.contains(
            &"VS Code command editor.action.doSomethingElse has no Devixar equivalent".to_string()
        ));
        assert!(skipped.iter().any(|s| s.contains("arguments")));
        assert!(skipped.iter().any(|s| s.contains("ctrl+capslock")));
    }

    #[test]
    fn vscode_keystrokes() {
        let cases = [
            ("ctrl+shift+n", Some("ctrl-shift-n")),
            ("shift+ctrl+alt+down", Some("ctrl-alt-shift-down")),
            ("ctrl+k ctrl+i", Some("ctrl-k ctrl-i")),
            ("ctrl+`", Some("ctrl-`")),
            ("ctrl+-", Some("ctrl--")),
            ("ctrl+=", Some("ctrl-=")),
            ("ctrl++", Some("ctrl-+")),
            ("ctrl+pagedown", Some("ctrl-pagedown")),
            ("cmd+F12", Some("super-f12")),
            ("escape", Some("escape")),
            ("ctrl+numpad_divide", Some("ctrl-/")),
            ("ctrl+[KeyQ]", Some("ctrl-q")),
            ("ctrl+; c", Some("ctrl-; c")),
            ("ctrl+capslock", None),
            ("hyper+a", None),
            ("", None),
        ];
        for (key, expected) in cases {
            assert_eq!(vscode_keystroke(key).as_deref(), expected, "{key}");
        }
    }

    #[test]
    fn jetbrains_keystrokes() {
        let cases = [
            ("shift ctrl N", Some("ctrl-shift-n")),
            ("control alt shift S", Some("ctrl-alt-shift-s")),
            ("alt F12", Some("alt-f12")),
            ("control SLASH", Some("ctrl-/")),
            ("control shift DIVIDE", Some("ctrl-shift-/")),
            ("ctrl back_quote", Some("ctrl-`")),
            ("ctrl page_down", Some("ctrl-pagedown")),
            ("control MINUS", Some("ctrl--")),
            ("BACK_SPACE", Some("backspace")),
            ("meta alt UP", Some("alt-super-up")),
            ("control pressed SPACE", Some("ctrl-space")),
            ("ctrl SEMICOLON", Some("ctrl-;")),
            ("alt 1", Some("alt-1")),
            ("F7", Some("f7")),
            ("altGraph A", None),
            ("ctrl CONTEXT_MENU", None),
            ("alt button1", None),
            ("ctrl", None),
        ];
        for (stroke, expected) in cases {
            assert_eq!(jetbrains_keystroke(stroke).as_deref(), expected, "{stroke}");
        }
    }

    const CUSTOM_KEYMAP: &str = r#"<keymap version="1" name="My Keys" parent="$default">
  <action id="GotoFile">
    <keyboard-shortcut first-keystroke="shift ctrl O" />
    <keyboard-shortcut first-keystroke="ctrl K" second-keystroke="ctrl F" />
  </action>
  <action id="MoveLineUp" />
  <action id="EditorDuplicate">
    <mouse-shortcut keystroke="alt button1" />
  </action>
  <action id="SomePlugin.Action">
    <keyboard-shortcut first-keystroke="alt shift P" />
  </action>
  <action id="Unused.Action" />
  <action id="CommentByLineComment">
    <keyboard-shortcut first-keystroke="control SLASH" />
    <keyboard-shortcut first-keystroke="control DIVIDE" />
    <keyboard-shortcut first-keystroke="altGraph SLASH" />
  </action>
</keymap>"#;

    #[test]
    fn jetbrains_custom_keymap() {
        let (keymap, skipped) = parse_jetbrains_keymap(CUSTOM_KEYMAP);
        assert_eq!(
            keymap,
            pairs(&[
                ("go-to-file", "ctrl-shift-o"),
                ("go-to-file", "ctrl-k ctrl-f"),
                ("comment-line", "ctrl-/"),
            ])
        );
        assert_eq!(skipped.len(), 4, "{skipped:?}");
        assert!(
            skipped
                .iter()
                .any(|s| s.contains("MoveLineUp") && s.contains("move-line-up"))
        );
        assert!(skipped.iter().any(|s| s.contains("EditorDuplicate")));
        assert!(
            skipped.contains(
                &"JetBrains action SomePlugin.Action has no Devixar equivalent".to_string()
            )
        );
        assert!(skipped.iter().any(|s| s.contains("altGraph SLASH")));
    }

    #[test]
    fn jetbrains_code_scheme() {
        let xml = r#"<code_scheme name="Team" version="173">
  <option name="RIGHT_MARGIN" value="100" />
  <option name="OTHER_INDENT_OPTIONS">
    <value>
      <option name="INDENT_SIZE" value="3" />
    </value>
  </option>
  <PHPCodeStyleSettings>
    <option name="ALIGN_KEY_VALUE_PAIRS" value="true" />
  </PHPCodeStyleSettings>
  <codeStyleSettings language="PHP">
    <option name="RIGHT_MARGIN" value="120" />
    <indentOptions>
      <option name="INDENT_SIZE" value="2" />
      <option name="CONTINUATION_INDENT_SIZE" value="4" />
      <option name="TAB_SIZE" value="2" />
    </indentOptions>
  </codeStyleSettings>
  <codeStyleSettings language="go">
    <indentOptions>
      <option name="USE_TAB_CHARACTER" value="true" />
    </indentOptions>
  </codeStyleSettings>
  <codeStyleSettings language="ObjectiveC">
    <indentOptions>
      <option name="INDENT_SIZE" value="8" />
    </indentOptions>
  </codeStyleSettings>
  <codeStyleSettings language="Shell Script">
    <indentOptions>
      <option name="INDENT_SIZE" value="2" />
    </indentOptions>
  </codeStyleSettings>
  <codeStyleSettings language="TypeScript">
    <indentOptions>
      <option name="INDENT_SIZE" value="4" />
    </indentOptions>
  </codeStyleSettings>
  <codeStyleSettings language="JSON">
    <indentOptions>
      <option name="TAB_SIZE" value="2" />
    </indentOptions>
  </codeStyleSettings>
  <codeStyleSettings language="XML">
    <indentOptions>
      <option name="INDENT_SIZE" value="2" />
    </indentOptions>
  </codeStyleSettings>
</code_scheme>"#;
        let styles = parse_jetbrains_code_scheme(xml);
        let languages: Vec<&str> = styles.iter().map(|(l, _)| l.as_str()).collect();
        assert_eq!(
            languages,
            [
                "default",
                "php",
                "typescript",
                "tsx",
                "go",
                "c",
                "cpp",
                "bash",
                "xml"
            ]
        );
        assert_eq!(
            style(&styles, "default").unwrap().max_line_length,
            Some(100)
        );
        assert_eq!(style(&styles, "default").unwrap().indent_size, None);
        let php = style(&styles, "php").unwrap();
        assert_eq!((php.indent_size, php.max_line_length), (Some(2), Some(120)));
        assert_eq!(style(&styles, "go").unwrap().hard_tabs, Some(true));
        assert_eq!(style(&styles, "cpp").unwrap().indent_size, Some(8));
        assert_eq!(style(&styles, "bash").unwrap().indent_size, Some(2));
        assert_eq!(style(&styles, "tsx").unwrap().indent_size, Some(4));
        assert!(parse_jetbrains_code_scheme("<not-xml").is_empty());
    }

    #[test]
    fn jetbrains_project_style_follows_config() {
        let project = TempDir::new("project");
        let scheme = r#"<component name="ProjectCodeStyleConfiguration">
  <code_scheme name="Project" version="173">
    <codeStyleSettings language="PHP">
      <indentOptions>
        <option name="INDENT_SIZE" value="2" />
      </indentOptions>
    </codeStyleSettings>
  </code_scheme>
</component>"#;
        assert_eq!(jetbrains_project_style(&project.0), None);

        // Project.xml with no config file counts.
        project.write(".idea/codeStyles/Project.xml", scheme);
        let styles = jetbrains_project_style(&project.0).unwrap();
        assert_eq!(style(&styles, "php").unwrap().indent_size, Some(2));

        project.write(
            ".idea/codeStyles/codeStyleConfig.xml",
            r#"<component name="ProjectCodeStyleConfiguration">
  <state>
    <option name="PREFERRED_PROJECT_CODE_STYLE" value="Default" />
  </state>
</component>"#,
        );
        assert_eq!(jetbrains_project_style(&project.0), None);

        project.write(
            ".idea/codeStyles/codeStyleConfig.xml",
            r#"<component name="ProjectCodeStyleConfiguration">
  <state>
    <option name="USE_PER_PROJECT_SETTINGS" value="true" />
  </state>
</component>"#,
        );
        assert_eq!(jetbrains_project_style(&project.0), Some(styles));
    }

    #[test]
    fn jetbrains_laf_and_fonts() {
        let dark = jetbrains_laf(
            r#"<application><component name="LafManager"><laf themeId="ExperimentalDark" /></component></application>"#,
        );
        assert_eq!(setting(&dark, "theme"), str_value("dark").as_ref());
        let light = jetbrains_laf(
            r#"<application><component name="LafManager"><laf class-name="com.intellij.ide.ui.laf.IntelliJLaf" /></component></application>"#,
        );
        assert_eq!(setting(&light, "theme"), str_value("light").as_ref());
        let system = jetbrains_laf(
            r#"<application><component name="LafManager" autodetect="true"><laf themeId="Islands Light" /><preferred-dark-laf themeId="Darcula" /></component></application>"#,
        );
        assert_eq!(setting(&system, "theme"), str_value("system").as_ref());
        let unknown = jetbrains_laf(
            r#"<application><component name="LafManager"><laf themeId="com.example.SpaceGrey" /></component></application>"#,
        );
        assert!(unknown.settings.is_empty());
        assert!(unknown.skipped[0].contains("SpaceGrey"));

        let font = jetbrains_editor_font(
            r#"<application>
  <component name="DefaultFont">
    <option name="VERSION" value="1" />
    <option name="FONT_SIZE" value="14" />
    <option name="FONT_SIZE_2D" value="14.5" />
    <option name="FONT_FAMILY" value="Hack" />
    <option name="SECONDARY_FONT_FAMILY" value="Noto Sans Mono" />
  </component>
</application>"#,
        );
        assert_eq!(setting(&font, "mono_font"), str_value("Hack").as_ref());
        assert_eq!(
            setting(&font, "editor_font_size"),
            Some(&Value::Float(14.5))
        );
        let scaled = jetbrains_editor_font(
            r#"<application><component name="DefaultFont"><option name="FONT_SCALE" value="2.0" /><option name="FONT_SIZE" value="26" /></component></application>"#,
        );
        assert_eq!(
            setting(&scaled, "editor_font_size"),
            Some(&Value::Float(13.0))
        );
        let defaults = jetbrains_editor_font(
            r#"<application><component name="DefaultFont"><option name="VERSION" value="1" /></component></application>"#,
        );
        assert!(defaults.settings.is_empty());

        let ui_old = jetbrains_ui_font(
            r#"<application><component name="UISettings"><option name="FONT_FACE" value="Cantarell" /><option name="OVERRIDE_NONIDEA_LAF_FONTS" value="true" /></component></application>"#,
        );
        assert_eq!(setting(&ui_old, "ui_font"), str_value("Cantarell").as_ref());
        let ui_new = jetbrains_ui_font(
            r#"<application><component name="NotRoamableUiSettings"><option name="fontFace" value="Inter" /><option name="overrideLafFonts" value="true" /></component></application>"#,
        );
        assert_eq!(setting(&ui_new, "ui_font"), str_value("Inter").as_ref());
        let not_overridden = jetbrains_ui_font(
            r#"<application><component name="NotRoamableUiSettings"><option name="fontFace" value="Inter" /><option name="fontSize" value="15.0" /></component></application>"#,
        );
        assert!(not_overridden.settings.is_empty());
    }

    #[test]
    fn jetbrains_color_schemes() {
        assert_eq!(jetbrains_syntax_theme("Darcula"), Some("Devixar"));
        assert_eq!(
            jetbrains_syntax_theme("_@user_Islands Dark"),
            Some("Devixar")
        );
        assert_eq!(jetbrains_syntax_theme("Light"), Some("Devixar"));
        assert_eq!(
            jetbrains_syntax_theme("Gruvbox Dark Medium"),
            Some("Gruvbox")
        );
        assert_eq!(jetbrains_syntax_theme("Material Oceanic"), None);

        let copy = r#"<scheme name="Team Colors" version="142" parent_scheme="Darcula">
  <option name="FONT_SCALE" value="1.0" />
  <option name="EDITOR_FONT_SIZE" value="16" />
  <option name="EDITOR_FONT_NAME" value="Iosevka" />
  <colors><option name="CARET_ROW_COLOR" value="2a2a2a" /></colors>
</scheme>"#;
        let imported = jetbrains_colors("Team Colors", Some(copy));
        assert_eq!(
            setting(&imported, "syntax_theme"),
            str_value("Devixar").as_ref()
        );
        assert_eq!(
            setting(&imported, "mono_font"),
            str_value("Iosevka").as_ref()
        );
        assert_eq!(
            setting(&imported, "editor_font_size"),
            Some(&Value::Float(16.0))
        );

        let unknown = jetbrains_colors("Material Oceanic", None);
        assert!(unknown.settings.is_empty());
        assert_eq!(unknown.skipped.len(), 1);
    }

    #[test]
    fn jetbrains_general_and_editor() {
        let off = jetbrains_general(
            r#"<application><component name="GeneralSettings"><option name="autoSaveFiles" value="false" /></component></application>"#,
        );
        assert_eq!(setting(&off, "autosave"), Some(&Value::Bool(false)));
        let idle = jetbrains_general(
            r#"<application><component name="GeneralSettings"><option name="autoSaveFiles" value="false" /><option name="autoSaveIfInactive" value="true" /></component></application>"#,
        );
        assert_eq!(setting(&idle, "autosave"), Some(&Value::Bool(true)));
        assert_eq!(setting(&idle, "autosave_delay"), Some(&Value::Int(15)));
        let idle_30 = jetbrains_general(
            r#"<application><component name="GeneralSettings"><option name="autoSaveIfInactive" value="true" /><option name="inactiveTimeout" value="30" /></component></application>"#,
        );
        assert_eq!(setting(&idle_30, "autosave_delay"), Some(&Value::Int(30)));
        assert_eq!(setting(&off, "autosave_delay"), None);
        let untouched = jetbrains_general(
            r#"<application><component name="GeneralSettings"><option name="showTipsOnStartup" value="false" /></component></application>"#,
        );
        assert!(untouched.settings.is_empty());

        let editor = jetbrains_editor(
            r#"<application>
  <component name="EditorSettings">
    <option name="IS_WHITESPACES_SHOWN" value="true" />
    <option name="STRIP_TRAILING_SPACES" value="Whole" />
    <option name="IS_ENSURE_NEWLINE_AT_EOF" value="true" />
  </component>
</application>"#,
        );
        assert_eq!(
            setting(&editor, "show_whitespace"),
            Some(&Value::Bool(true))
        );
        let default = style(&editor.code_style, "default").unwrap();
        assert_eq!(default.trim_trailing_whitespace, Some(true));
        assert_eq!(default.insert_final_newline, Some(true));
    }

    #[test]
    fn jetbrains_folder() {
        let root = TempDir::new("jetbrains");
        let ide = root.0.join("WebStorm2030.1");
        let write =
            |relative: &str, text: &str| root.write(&format!("WebStorm2030.1/{relative}"), text);
        write(
            "options/laf.xml",
            r#"<application><component name="LafManager"><laf themeId="Islands Dark" /></component></application>"#,
        );
        write(
            "options/colors.scheme.xml",
            r#"<application><component name="EditorColorsManagerImpl"><global_color_scheme name="Catppuccin Frappé" /></component></application>"#,
        );
        write(
            "options/editor-font.xml",
            r#"<application><component name="DefaultFont"><option name="FONT_FAMILY" value="Hack" /><option name="FONT_SIZE" value="13" /></component></application>"#,
        );
        write(
            "options/code.style.schemes.xml",
            r#"<application><component name="CodeStyleSchemeSettings"><option name="CURRENT_SCHEME_NAME" value="Team: 2030" /></component></application>"#,
        );
        // The file name differs from the scheme name, as JetBrains sanitizes it.
        write(
            "codestyles/Team_ 2030.xml",
            r#"<code_scheme name="Team: 2030" version="173"><codeStyleSettings language="JavaScript"><indentOptions><option name="INDENT_SIZE" value="2" /></indentOptions></codeStyleSettings></code_scheme>"#,
        );
        write(
            "options/keymap.xml",
            r#"<application><component name="KeymapManager"><active_keymap name="Mine" /></component></application>"#,
        );
        write(
            "keymaps/Base.xml",
            &CUSTOM_KEYMAP
                .replace("My Keys", "Base")
                .replace("$default", "Eclipse"),
        );
        write(
            "keymaps/Mine.xml",
            r#"<keymap version="1" name="Mine" parent="Base">
  <action id="GotoFile"><keyboard-shortcut first-keystroke="ctrl P" /></action>
  <action id="ReformatCode"><keyboard-shortcut first-keystroke="shift alt F" /></action>
</keymap>"#,
        );

        let imported = from_jetbrains(&ide);
        assert_eq!(imported.source, "WebStorm 2030.1");
        assert_eq!(setting(&imported, "theme"), str_value("dark").as_ref());
        assert_eq!(
            setting(&imported, "syntax_theme"),
            str_value("Catppuccin").as_ref()
        );
        assert_eq!(setting(&imported, "mono_font"), str_value("Hack").as_ref());
        assert_eq!(
            setting(&imported, "editor_font_size"),
            Some(&Value::Float(13.0))
        );
        assert_eq!(
            style(&imported.code_style, "javascript")
                .unwrap()
                .indent_size,
            Some(2)
        );
        // Mine's GotoFile replaces Base's; Base's other changes stay.
        assert_eq!(
            imported.keymap,
            pairs(&[
                ("go-to-file", "ctrl-p"),
                ("comment-line", "ctrl-/"),
                ("format", "alt-shift-f"),
            ])
        );
        assert!(
            imported
                .skipped
                .iter()
                .any(|s| s.contains("based on “Eclipse”"))
        );

        write(
            "options/keymap.xml",
            r#"<application><component name="KeymapManager"><active_keymap name="Mac OS X 10.5+" /></component></application>"#,
        );
        let builtin = from_jetbrains(&ide);
        assert!(builtin.keymap.is_empty());
        assert!(
            builtin
                .skipped
                .iter()
                .any(|s| s.contains("“Mac OS X 10.5+”"))
        );

        write(
            "options/keymap.xml",
            r#"<application><component name="KeymapManager"><active_keymap name="Default for GNOME" /></component></application>"#,
        );
        let gnome = from_jetbrains(&ide);
        assert!(
            gnome.skipped.contains(
                &"Keymap “Default for GNOME” is built in; Devixar uses JetBrains defaults already"
                    .to_string()
            )
        );
    }

    #[test]
    fn jetbrains_keymap_chain_ends() {
        let root = TempDir::new("keymap-chain");
        // No parent at all, and a hand-edited file naming itself as parent.
        root.write(
            "Solo.xml",
            r#"<keymap version="1" name="Solo"><action id="GotoLine"><keyboard-shortcut first-keystroke="ctrl L" /></action></keymap>"#,
        );
        root.write(
            "Loop.xml",
            r#"<keymap version="1" name="Loop" parent="Loop"><action id="Find"><keyboard-shortcut first-keystroke="alt F" /></action></keymap>"#,
        );
        let solo = jetbrains_keymaps(&root.0, "Solo");
        assert_eq!(solo.keymap, pairs(&[("go-to-line", "ctrl-l")]));
        assert!(solo.skipped.is_empty(), "{:?}", solo.skipped);
        let looped = jetbrains_keymaps(&root.0, "Loop");
        assert_eq!(looped.keymap, pairs(&[("find", "alt-f")]));

        let missing = jetbrains_keymaps(&root.0, "Gone");
        assert!(missing.keymap.is_empty());
        assert!(missing.skipped[0].contains("“Gone” isn't available"));
    }

    #[test]
    fn jetbrains_installation_list() {
        let root = TempDir::new("installations");
        for name in [
            "GoLand2029.1",
            "GoLand2030.2",
            "GoLand2030.10",
            "IdeaIC2030.1",
            "Toolbox2030.1",
        ] {
            root.write(
                &format!("{name}/options/ide.general.xml"),
                "<application />",
            );
        }
        // No options/: a backup copy and a product that hasn't run yet.
        root.write(
            "GoLand2030.2-backup/options/ide.general.xml",
            "<application />",
        );
        root.write("RustRover2031.1/ide.vmoptions", "-Xmx2g");
        let names: Vec<String> = jetbrains_installations_in(&root.0)
            .into_iter()
            .map(|i| i.name)
            .collect();
        assert_eq!(
            names,
            [
                "GoLand 2030.10",
                "GoLand 2030.2",
                "GoLand 2029.1",
                "IntelliJ IDEA Community 2030.1",
                "Toolbox 2030.1"
            ]
        );
    }

    fn roots(imported: &Imported) -> Vec<PathBuf> {
        imported.projects.iter().map(|p| p.root.clone()).collect()
    }

    #[test]
    fn jetbrains_recent_projects() {
        let xml = r#"<application>
  <component name="RecentProjectsManager">
    <option name="additionalInfo">
      <map>
        <entry key="$USER_HOME$/code/shop">
          <value>
            <RecentProjectMetaInfo frameTitle="shop – index.php" projectWorkspaceId="a1">
              <option name="activationTimestamp" value="1700000000500" />
              <option name="binFolder" value="$APPLICATION_HOME_DIR$/bin" />
              <option name="projectOpenTimestamp" value="1700000000100" />
            </RecentProjectMetaInfo>
          </value>
        </entry>
        <entry key="/srv/www/api">
          <value>
            <RecentProjectMetaInfo displayName="Payments API" opened="true">
              <option name="activationTimestamp" value="1700000000200" />
              <option name="projectOpenTimestamp" value="1700000000900" />
            </RecentProjectMetaInfo>
          </value>
        </entry>
        <entry key="$USER_HOME$/code/removed">
          <value>
            <RecentProjectMetaInfo hidden="true">
              <option name="projectOpenTimestamp" value="1700000000950" />
            </RecentProjectMetaInfo>
          </value>
        </entry>
        <entry key="$APPLICATION_CONFIG_DIR$/projects/default">
          <value>
            <RecentProjectMetaInfo>
              <option name="projectOpenTimestamp" value="1700000000990" />
            </RecentProjectMetaInfo>
          </value>
        </entry>
      </map>
    </option>
    <option name="lastOpenedProject" value="$USER_HOME$/code/shop" />
  </component>
</application>"#;
        let listed = parse_jetbrains_recent_projects(xml, Path::new("/home/dev"));
        assert_eq!(
            listed,
            [
                Listed {
                    path: "/home/dev/code/shop".into(),
                    name: None,
                    last_used: 1700000000500,
                },
                Listed {
                    path: "/srv/www/api".into(),
                    name: Some("Payments API".into()),
                    last_used: 1700000000900,
                },
            ]
        );
        assert_eq!(
            parse_jetbrains_recent_projects("<not xml", Path::new("/")),
            []
        );
    }

    #[test]
    fn listed_projects_that_exist() {
        let root = TempDir::new("listed");
        root.write("shop/composer.json", "{}");
        root.write("api/go.mod", "module api");
        root.write("game/Game.sln", "");
        root.write("ide/scratch/a.txt", "");
        let listed = |path: &str, name: Option<&str>, last_used| Listed {
            path: root.0.join(path),
            name: name.map(str::to_string),
            last_used,
        };
        let found = existing_projects(
            vec![
                listed("shop", Some("shop"), 10),
                listed("api", Some(" Payments API\n"), 30),
                listed("gone", None, 40),
                // A solution file stands for its folder.
                listed("game/Game.sln", None, 20),
                // Listed twice, and one of the IDE's own.
                listed("api", None, 5),
                listed("ide/scratch", None, 50),
            ],
            |path| path.starts_with(dunce::canonicalize(root.0.join("ide")).unwrap()),
        );
        assert_eq!(found.gone, 1);
        let dir = |name: &str| dunce::canonicalize(root.0.join(name)).unwrap();
        assert_eq!(
            found.found,
            [
                Project {
                    root: dir("api"),
                    name: Some("Payments API".into()),
                },
                Project {
                    root: dir("game"),
                    name: None,
                },
                // Its name is its folder's: nothing to carry over.
                Project {
                    root: dir("shop"),
                    name: None,
                },
            ]
        );
    }

    #[test]
    fn jetbrains_projects_from_a_config_folder() {
        let root = TempDir::new("jetbrains-projects");
        root.write("code/shop/.idea/.name", "Web Shop\n");
        root.write("code/api/main.go", "package main");
        root.write("JetBrains/DataGrip2031.1/projects/default/x", "");
        let entry = |path: PathBuf, time: u32| {
            format!(
                r#"<entry key="{}"><value><RecentProjectMetaInfo>
                   <option name="projectOpenTimestamp" value="{time}" />
                   </RecentProjectMetaInfo></value></entry>"#,
                path.display()
            )
        };
        let xml = format!(
            r#"<application><component name="RecentProjectsManager">
               <option name="additionalInfo"><map>{}{}{}{}</map></option>
               </component></application>"#,
            entry(root.0.join("code/api"), 1),
            entry(root.0.join("code/shop"), 2),
            entry(root.0.join("code/deleted"), 3),
            entry(root.0.join("JetBrains/DataGrip2031.1/projects/default"), 4),
        );
        root.write("JetBrains/PhpStorm2031.1/options/recentProjects.xml", &xml);
        let imported = from_jetbrains(&root.0.join("JetBrains/PhpStorm2031.1"));
        let dir = |name: &str| dunce::canonicalize(root.0.join(name)).unwrap();
        assert_eq!(
            imported.projects,
            [
                Project {
                    root: dir("code/shop"),
                    name: Some("Web Shop".into()),
                },
                Project {
                    root: dir("code/api"),
                    name: None,
                },
            ]
        );
        assert_eq!(
            imported.skipped,
            ["1 project on the list no longer exists on this computer"]
        );
    }

    #[test]
    fn an_import_is_carried_out_in_the_chosen_parts() {
        let project = |name: &str| Project {
            root: PathBuf::from("/code").join(name),
            name: None,
        };
        let mut imported = Imported {
            source: "PhpStorm 2031.1".into(),
            projects: vec![project("shop"), project("api"), project("docs")],
            settings: vec![("tab_size".into(), Value::Int(2))],
            keymap: pairs(&[("format", "ctrl-alt-l"), ("save", "ctrl-s")]),
            skipped: vec!["A note".into()],
            ..Imported::default()
        };
        assert_eq!(
            imported.summary().as_deref(),
            Some("3 projects, 1 setting and 2 shortcuts")
        );
        assert!(!imported.is_empty());

        // Devixar lists one of them already.
        assert_eq!(imported.without_projects(&["/code/api".into()]), 1);
        assert_eq!(
            roots(&imported),
            [PathBuf::from("/code/shop"), "/code/docs".into()]
        );

        let mut choice = Choice::everything(&imported);
        assert_eq!(imported.only(&choice).summary(), imported.summary());
        choice.projects[0] = false;
        choice.settings = false;
        let chosen = imported.only(&choice);
        assert_eq!(roots(&chosen), [PathBuf::from("/code/docs")]);
        assert!(chosen.settings.is_empty());
        assert_eq!(chosen.keymap.len(), 2);
        assert_eq!(
            chosen.summary().as_deref(),
            Some("1 project and 2 shortcuts")
        );

        choice.projects.fill(false);
        choice.keymap = false;
        let nothing = imported.only(&choice);
        assert!(nothing.is_empty());
        assert_eq!(nothing.summary(), None);
        assert_eq!(
            Imported {
                code_style: vec![("php".into(), Style::default())],
                ..Imported::default()
            }
            .summary()
            .as_deref(),
            Some("1 code style")
        );
    }

    #[test]
    fn projects_of_all_editors() {
        let installation = |name: &str| Installation {
            name: name.into(),
            dir: PathBuf::new(),
        };
        let newest: Vec<String> = newest_per_product(vec![
            installation("GoLand 2031.1"),
            installation("GoLand 2030.3"),
            installation("IntelliJ IDEA Community 2031.1"),
            installation("IntelliJ IDEA Community 2030.1"),
            installation("PhpStorm 2030.2"),
        ])
        .into_iter()
        .map(|found| found.name)
        .collect();
        assert_eq!(
            newest,
            [
                "GoLand 2031.1",
                "IntelliJ IDEA Community 2031.1",
                "PhpStorm 2030.2"
            ]
        );

        let source = |name: &str, projects: &[&str], note: Option<&str>| Imported {
            source: name.into(),
            projects: projects
                .iter()
                .map(|p| Project {
                    root: PathBuf::from("/code").join(p),
                    name: None,
                })
                .collect(),
            skipped: note.into_iter().map(str::to_string).collect(),
            ..Imported::default()
        };
        let all = combine_projects(vec![
            source("GoLand 2031.1", &["api", "infra"], None),
            source(
                "PhpStorm 2030.2",
                &["shop", "infra"],
                Some("1 project is gone"),
            ),
            source("VS Code", &["shop", "docs"], None),
        ]);
        // Each once, in the order the editors were read.
        assert_eq!(
            roots(&all),
            ["api", "infra", "shop", "docs"].map(|p| PathBuf::from("/code").join(p))
        );
        assert_eq!(all.skipped, ["PhpStorm 2030.2: 1 project is gone"]);
        assert_eq!(all.source, "other editors");
    }

    #[test]
    fn file_uris() {
        let unix = |uri| file_uri_path(uri, false);
        assert_eq!(unix("file:///home/dev/shop"), Some("/home/dev/shop".into()));
        assert_eq!(
            unix("file:///home/dev/My%20Shop/%C5%A1kola"),
            Some("/home/dev/My Shop/škola".into())
        );
        // On other computers, or not files at all.
        assert_eq!(unix("vscode-remote://ssh-remote%2Bbox/home/dev/shop"), None);
        assert_eq!(unix("vscode-vfs://github/owner/repo"), None);
        assert_eq!(unix("file://server/share/shop"), None);
        assert_eq!(unix("file:///home/dev/bad%2"), None);
        assert_eq!(unix("file:///home/dev/bad%zz"), None);

        let windows = |uri| file_uri_path(uri, true);
        assert_eq!(
            windows("file:///c%3A/Users/dev/shop"),
            Some("c:/Users/dev/shop".into())
        );
        assert_eq!(
            windows("file:///C:/Users/dev/shop"),
            Some("C:/Users/dev/shop".into())
        );
        assert_eq!(
            windows("file://server/share/shop"),
            Some("//server/share/shop".into())
        );
    }

    #[test]
    fn vscode_workspace_files() {
        use VscodeWorkspace::{File, Folder, Remote};
        let parse = |text| parse_vscode_workspace(text, false);
        assert_eq!(
            parse(r#"{"folder": "file:///home/dev/shop"}"#),
            Some(Folder("/home/dev/shop".into()))
        );
        assert_eq!(
            parse(r#"{"workspace": "file:///home/dev/all.code-workspace"}"#),
            Some(File("/home/dev/all.code-workspace".into()))
        );
        // As old versions wrote it.
        assert_eq!(
            parse(
                r#"{"configuration": {"$mid": 1, "path": "/home/dev/all.code-workspace", "scheme": "file"}}"#
            ),
            Some(File("/home/dev/all.code-workspace".into()))
        );
        assert_eq!(
            parse(r#"{"folder": "vscode-remote://wsl%2Bubuntu/home/dev/shop"}"#),
            Some(Remote)
        );
        // An empty window's storage names no folder.
        assert_eq!(parse("{}"), None);
        assert_eq!(parse("not json"), None);

        let folders = parse_code_workspace(
            r#"{
                // Two folders next to the file and one elsewhere.
                "folders": [
                    {"path": "shop"},
                    {"name": "API", "path": "../api"},
                    {"uri": "file:///srv/www/site"},
                    {"uri": "vscode-remote://ssh-remote%2Bbox/srv"},
                ],
                "settings": {},
            }"#,
            Path::new("/home/dev/all.code-workspace"),
            false,
        );
        assert_eq!(
            folders,
            [
                PathBuf::from("/home/dev/shop"),
                PathBuf::from("/home/dev/../api"),
                PathBuf::from("/srv/www/site"),
            ]
        );
    }

    #[test]
    fn vscode_projects_from_workspace_storage() {
        let root = TempDir::new("vscode-projects");
        root.write("code/shop/package.json", "{}");
        root.write("code/api/go.mod", "module api");
        root.write("code/docs/index.md", "# Docs");
        // A file:// URI for a path under the temp folder, on any system.
        let uri = |relative: &str| {
            let path = root
                .0
                .join(relative)
                .display()
                .to_string()
                .replace('\\', "/");
            let path = path.replace(' ', "%20");
            if path.starts_with('/') {
                format!("file://{path}")
            } else {
                format!("file:///{path}")
            }
        };
        root.write(
            "code/all.code-workspace",
            r#"{"folders": [{"path": "api"}, {"path": "docs"}]}"#,
        );
        let user = root.0.join("Code/User");
        let storage = |id: &str, json: String| {
            root.write(
                &format!("Code/User/workspaceStorage/{id}/workspace.json"),
                &json,
            );
        };
        storage("1", format!(r#"{{"folder": "{}"}}"#, uri("code/shop")));
        storage(
            "2",
            format!(r#"{{"workspace": "{}"}}"#, uri("code/all.code-workspace")),
        );
        storage("3", format!(r#"{{"folder": "{}"}}"#, uri("code/deleted")));
        storage(
            "4",
            r#"{"folder": "vscode-remote://ssh-remote%2Bbox/srv/app"}"#.into(),
        );
        storage("5", format!(r#"{{"folder": "{}"}}"#, uri("code/api")));
        // An empty window, and something that is no storage folder.
        storage("1700000000000", "{}".into());
        root.write("Code/User/workspaceStorage/notes.txt", "");

        let imported = from_vscode(&user);
        let mut found = roots(&imported);
        found.sort();
        let dir = |name: &str| dunce::canonicalize(root.0.join(name)).unwrap();
        assert_eq!(found, [dir("code/api"), dir("code/docs"), dir("code/shop")]);
        assert!(imported.projects.iter().all(|p| p.name.is_none()));
        assert_eq!(
            imported.skipped,
            [
                "Found no settings.json or keybindings.json: the settings there are the defaults",
                "1 folder on other computers (SSH, WSL, containers) can't be opened as projects",
                "1 project on the list no longer exists on this computer",
            ]
        );
    }

    #[test]
    fn vscode_folder() {
        let root = TempDir::new("vscode");
        let user = root.0.join("VSCodium/User");
        root.write(
            "VSCodium/User/settings.json",
            r#"{ "editor.tabSize": 4, "files.associations": {"*.install": "php"}, }"#,
        );
        root.write(
            "VSCodium/User/keybindings.json",
            r#"[{ "key": "ctrl+alt+l", "command": "editor.action.formatDocument" }]"#,
        );
        let imported = from_vscode(&user);
        assert_eq!(imported.source, "VSCodium");
        assert_eq!(setting(&imported, "tab_size"), Some(&Value::Int(4)));
        assert_eq!(imported.keymap, pairs(&[("format", "ctrl-alt-l")]));
        assert_eq!(imported.file_associations, pairs(&[("*.install", "php")]));
        assert!(imported.skipped.is_empty());

        let empty = from_vscode(&root.0.join("Cursor/User"));
        assert_eq!(empty.source, "Cursor");
        assert_eq!(empty.skipped.len(), 1);
        assert_eq!(
            vscode_source_name(Path::new(
                "/home/someone/.var/app/com.visualstudio.code/config/Code/User"
            )),
            "VS Code (Flatpak)"
        );
    }

    #[test]
    fn vscode_defaults_are_distinct() {
        let defaults = vscode_default_keymap();
        for (i, pair) in defaults.iter().enumerate() {
            assert!(!defaults[i + 1..].contains(pair), "{pair:?} listed twice");
        }
        assert!(defaults.contains(&("go-to-file".into(), "ctrl-p".into())));
    }

    #[test]
    fn vscode_file_associations() {
        let out = parse_vscode_settings(
            r#"{"files.associations": {"*.install": "php", "*.foo": "cobol", "*.tpl": "html"}}"#,
        );
        assert_eq!(
            out.file_associations,
            vec![
                ("*.install".to_string(), "php".to_string()),
                ("*.tpl".to_string(), "html".to_string())
            ]
        );
        assert!(out.skipped.iter().any(|n| n.contains("cobol")));
    }
}
