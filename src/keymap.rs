//! Your own shortcuts, in `keymap.toml` next to settings.toml:
//!
//! ```toml
//! # "default", or "vscode": VS Code's shortcuts on top of the default ones.
//! preset = "default"
//!
//! [bindings]
//! go-to-file = "ctrl-p"
//! format = ["ctrl-alt-l", "ctrl-shift-i"]
//! ```
//!
//! Keys are GPUI keystrokes: modifiers (ctrl, alt, shift, cmd or super) and
//! a key joined with "-", two keystrokes separated by a space for a chord.
//! They are added to the built-in shortcuts; a later binding wins.
//!
//! The built-in shortcuts are written as on Windows and Linux, JetBrains'
//! keymap there. On macOS they become JetBrains' macOS keymap: Cmd where
//! the others have Ctrl, and the keys of the table `MACOS` where that keymap
//! differs.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::rc::Rc;

use gpui_kit::{
    Action, App, KeyBinding, KeyBindingContextPredicate, KeyBindingMetaIndex, KeybindingKeystroke,
};
use serde::Deserialize;

use crate::editor;
use crate::workspace as ws;

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct KeymapFile {
    pub preset: String,
    pub bindings: BTreeMap<String, Keys>,
}

#[derive(Debug, Deserialize)]
#[serde(untagged)]
pub enum Keys {
    One(String),
    Many(Vec<String>),
}

impl Keys {
    fn list(&self) -> Vec<&str> {
        match self {
            Keys::One(key) => vec![key.as_str()],
            Keys::Many(keys) => keys.iter().map(String::as_str).collect(),
        }
    }
}

pub fn keymap_path() -> PathBuf {
    crate::settings::config_dir().join("keymap.toml")
}

pub fn load() -> Result<KeymapFile, String> {
    match std::fs::read_to_string(keymap_path()) {
        Ok(text) => toml::from_str(&text).map_err(|err| format!("keymap.toml: {}", err.message())),
        Err(_) => Ok(KeymapFile::default()),
    }
}

/// Every command id `command` knows, for the Keymap page.
pub const COMMANDS: &[&str] = &[
    "go-to-file",
    "recent-files",
    "find-in-files",
    "replace-in-files",
    "file-structure",
    "find-action",
    "run-task",
    "rerun",
    "rerun-last",
    "run-context",
    "build",
    "toggle-project",
    "toggle-structure",
    "toggle-docs",
    "toggle-terminal",
    "toggle-git",
    "new-terminal",
    "mention-in-claude",
    "settings",
    "select-in-project",
    "format",
    "optimize-imports",
    "auto-indent",
    "comment-line",
    "comment-block",
    "duplicate-line",
    "delete-line",
    "move-line-up",
    "move-line-down",
    "go-to-line",
    "go-to-definition",
    "completion",
    "quick-docs",
    "find",
    "replace",
    "paste-from-history",
    "insert-snippet",
    "rollback-lines",
    "git-resolve",
    "previous-change",
    "next-change",
    "git-pull",
    "git-push",
    "git-commit",
    "switch-file",
    "toggle-problems",
    "toggle-usages",
    "show-usages",
    "go-to-symbol",
    "copy-path",
    "copy-relative-path",
    "copy-reference",
    "split-right",
    "split-down",
    "move-tab-to-other-group",
    "focus-other-group",
    "unsplit",
    "save-as",
    "new-untitled-file",
    "new-scratch-file",
    "scratch-files",
    "select-next-occurrence",
    "unselect-occurrence",
    "select-all-occurrences",
    "expand-selection",
    "shrink-selection",
    "find-next",
    "find-previous",
    "go-to-matching-bracket",
    "add-caret-above",
    "add-caret-below",
    "save",
    "save-all",
    "close-tab",
    "next-tab",
    "previous-tab",
    "debug",
    "debug-resume",
    "step-over",
    "step-into",
    "step-out",
    "debug-stop",
    "toggle-breakpoint",
    "edit-breakpoint",
    "add-to-watches",
    "toggle-debug",
    "shortcuts",
    "new-terminal-or-agent",
    "toggle-search",
    "toggle-notifications",
    "toggle-agent",
    "toggle-agent-sessions",
    "toggle-databases",
    "run-sql",
    "toggle-containers",
    "find-usages",
    "rename-symbol",
    "code-actions",
    "go-to-implementation",
    "go-to-type-declaration",
    "zoom-in",
    "zoom-out",
    "reset-zoom",
    "preview-in-browser",
    "open-in-browser",
    "parameter-info",
    "navigate-back",
    "navigate-forward",
    "reopen-closed-tab",
    "join-lines",
    "toggle-case",
    "sort-lines",
    "next-page",
    "previous-page",
    "start-new-line",
    "start-new-line-above",
    "soft-wrap",
    "next-problem",
    "previous-problem",
    "collapse",
    "expand",
    "collapse-all",
    "expand-all",
    "hide-tool-windows",
];

const WORKSPACE: &str = "Workspace";
const NOT_TERMINAL: &str = "Workspace && !Terminal";
const IN_EDITOR: &str = "CodeEditor > Input";
/// The file's text, not the find bar's fields: commands that edit it.
const IN_TEXT: &str = editor::TEXT;

/// The action a command id runs, and where its shortcut applies.
pub fn command(id: &str) -> Option<(Box<dyn Action>, &'static str)> {
    use gpui_kit::component::input::{
        GoToDefinition, Replace, Search, ShowCompletions, ShowHover, ToggleCodeActions,
    };
    let (action, context): (Box<dyn Action>, &str) = match id {
        "go-to-file" => (Box::new(ws::GoToFile), WORKSPACE),
        "recent-files" => (Box::new(ws::RecentFiles), NOT_TERMINAL),
        "find-in-files" => (Box::new(ws::FindInFiles), NOT_TERMINAL),
        "replace-in-files" => (Box::new(ws::ReplaceInFiles), NOT_TERMINAL),
        "file-structure" => (Box::new(ws::FileStructure), WORKSPACE),
        "find-action" => (Box::new(ws::FindAction), WORKSPACE),
        "run-task" => (Box::new(ws::RunTask), WORKSPACE),
        "rerun" => (Box::new(ws::RerunTask), WORKSPACE),
        "rerun-last" => (Box::new(ws::RerunLast), WORKSPACE),
        "run-context" => (Box::new(ws::RunContext), WORKSPACE),
        "build" => (Box::new(ws::Build), WORKSPACE),
        "toggle-project" => (Box::new(ws::ToggleProject), WORKSPACE),
        "toggle-structure" => (Box::new(ws::ToggleStructure), WORKSPACE),
        "toggle-docs" => (Box::new(ws::ToggleDocs), WORKSPACE),
        "toggle-terminal" => (Box::new(ws::ToggleTerminal), WORKSPACE),
        "toggle-git" => (Box::new(ws::ToggleGit), WORKSPACE),
        "new-terminal" => (Box::new(ws::NewTerminal), WORKSPACE),
        "settings" => (Box::new(ws::OpenSettings), WORKSPACE),
        "mention-in-claude" => (Box::new(ws::MentionInClaude), WORKSPACE),
        "select-in-project" => (Box::new(ws::SelectInProject), WORKSPACE),
        "format" => (Box::new(crate::lsp::FormatDocument), NOT_TERMINAL),
        "optimize-imports" => (Box::new(editor::OptimizeImports), IN_TEXT),
        "auto-indent" => (Box::new(editor::AutoIndentLines), IN_TEXT),
        "comment-line" => (Box::new(editor::ToggleLineComment), IN_TEXT),
        "comment-block" => (Box::new(editor::ToggleBlockComment), IN_TEXT),
        "duplicate-line" => (Box::new(editor::DuplicateLine), IN_TEXT),
        "delete-line" => (Box::new(editor::DeleteLine), IN_TEXT),
        "move-line-up" => (Box::new(editor::MoveLineUp), IN_TEXT),
        "move-line-down" => (Box::new(editor::MoveLineDown), IN_TEXT),
        "join-lines" => (Box::new(editor::JoinLines), IN_TEXT),
        "toggle-case" => (Box::new(editor::ToggleCase), IN_TEXT),
        "sort-lines" => (Box::new(editor::SortLines), IN_TEXT),
        "next-page" => (Box::new(editor::NextFilePage), IN_TEXT),
        "previous-page" => (Box::new(editor::PreviousFilePage), IN_TEXT),
        "start-new-line" => (Box::new(editor::StartNewLine), IN_TEXT),
        "start-new-line-above" => (Box::new(editor::StartNewLineAbove), IN_TEXT),
        "soft-wrap" => (Box::new(editor::ToggleSoftWrap), IN_TEXT),
        "next-problem" => (Box::new(editor::NextProblem), IN_TEXT),
        "previous-problem" => (Box::new(editor::PreviousProblem), IN_TEXT),
        "collapse" => (Box::new(editor::Collapse), IN_TEXT),
        "expand" => (Box::new(editor::Expand), IN_TEXT),
        "collapse-all" => (Box::new(editor::CollapseAll), IN_TEXT),
        "expand-all" => (Box::new(editor::ExpandAll), IN_TEXT),
        "navigate-back" => (Box::new(editor::NavigateBack), NOT_TERMINAL),
        "navigate-forward" => (Box::new(editor::NavigateForward), NOT_TERMINAL),
        "reopen-closed-tab" => (Box::new(editor::ReopenClosedTab), NOT_TERMINAL),
        "hide-tool-windows" => (Box::new(ws::HideToolWindows), WORKSPACE),
        "go-to-line" => (Box::new(editor::GoToLine), IN_EDITOR),
        "go-to-definition" => (Box::new(GoToDefinition), IN_EDITOR),
        "completion" => (Box::new(ShowCompletions), IN_EDITOR),
        "quick-docs" => (Box::new(ShowHover), IN_EDITOR),
        "parameter-info" => (Box::new(editor::ParameterInfo), IN_EDITOR),
        "find" => (Box::new(Search), IN_EDITOR),
        "paste-from-history" => (Box::new(ws::PasteFromHistory), IN_TEXT),
        "insert-snippet" => (Box::new(ws::InsertSnippet), IN_TEXT),
        "rollback-lines" => (Box::new(editor::RollbackLines), IN_TEXT),
        "git-resolve" => (Box::new(editor::ResolveConflicts), NOT_TERMINAL),
        "previous-change" => (Box::new(editor::PreviousChange), IN_TEXT),
        "next-change" => (Box::new(editor::NextChange), IN_TEXT),
        "git-pull" => (Box::new(ws::GitPull), NOT_TERMINAL),
        "git-push" => (Box::new(ws::GitPush), NOT_TERMINAL),
        "git-commit" => (Box::new(ws::GitCommit), NOT_TERMINAL),
        "switch-file" => (Box::new(ws::SwitchFile), NOT_TERMINAL),
        "toggle-problems" => (Box::new(ws::ToggleProblems), WORKSPACE),
        "toggle-usages" => (Box::new(ws::ToggleUsages), WORKSPACE),
        "show-usages" => (Box::new(editor::ShowUsages), IN_EDITOR),
        "go-to-symbol" => (Box::new(ws::GoToSymbol), WORKSPACE),
        "copy-path" => (Box::new(editor::CopyPath), IN_EDITOR),
        "copy-relative-path" => (Box::new(editor::CopyRelativePath), IN_EDITOR),
        "copy-reference" => (Box::new(editor::CopyReference), IN_EDITOR),
        "split-right" => (Box::new(editor::SplitRight), IN_EDITOR),
        "split-down" => (Box::new(editor::SplitDown), IN_EDITOR),
        "move-tab-to-other-group" => (Box::new(editor::MoveTabToOtherGroup), IN_EDITOR),
        "focus-other-group" => (Box::new(editor::FocusOtherGroup), IN_EDITOR),
        "unsplit" => (Box::new(editor::Unsplit), IN_EDITOR),
        "save-as" => (Box::new(ws::SaveAs), WORKSPACE),
        "new-untitled-file" => (Box::new(ws::NewUntitledFile), WORKSPACE),
        "new-scratch-file" => (Box::new(ws::NewScratchFile), WORKSPACE),
        "scratch-files" => (Box::new(ws::ScratchFiles), WORKSPACE),
        "select-next-occurrence" => (Box::new(editor::SelectNextOccurrence), IN_TEXT),
        "unselect-occurrence" => (Box::new(editor::UnselectOccurrence), IN_TEXT),
        "select-all-occurrences" => (Box::new(editor::SelectAllOccurrences), IN_TEXT),
        "expand-selection" => (Box::new(editor::ExpandSelection), IN_TEXT),
        "shrink-selection" => (Box::new(editor::ShrinkSelection), IN_TEXT),
        "find-next" => (Box::new(editor::FindNext), IN_EDITOR),
        "find-previous" => (Box::new(editor::FindPrevious), IN_EDITOR),
        "go-to-matching-bracket" => (Box::new(editor::GoToMatchingBracket), IN_TEXT),
        "add-caret-above" => (Box::new(editor::AddCaretAbove), IN_TEXT),
        "add-caret-below" => (Box::new(editor::AddCaretBelow), IN_TEXT),
        "replace" => (Box::new(Replace), IN_EDITOR),
        "save" => (Box::new(editor::Save), NOT_TERMINAL),
        "save-all" => (Box::new(editor::SaveAll), NOT_TERMINAL),
        "close-tab" => (Box::new(editor::CloseTab), WORKSPACE),
        "next-tab" => (Box::new(editor::NextTab), NOT_TERMINAL),
        "previous-tab" => (Box::new(editor::PreviousTab), NOT_TERMINAL),
        "debug" => (Box::new(crate::debugger::Debug), WORKSPACE),
        "debug-resume" => (Box::new(crate::debugger::Resume), NOT_TERMINAL),
        "step-over" => (Box::new(crate::debugger::StepOver), NOT_TERMINAL),
        "step-into" => (Box::new(crate::debugger::StepInto), NOT_TERMINAL),
        "step-out" => (Box::new(crate::debugger::StepOut), NOT_TERMINAL),
        "debug-stop" => (Box::new(crate::debugger::StopDebug), WORKSPACE),
        "toggle-breakpoint" => (Box::new(crate::debugger::ToggleBreakpoint), WORKSPACE),
        "edit-breakpoint" => (Box::new(crate::debugger::EditBreakpoint), WORKSPACE),
        "add-to-watches" => (Box::new(crate::debugger::AddToWatches), WORKSPACE),
        "toggle-debug" => (Box::new(crate::debugger::ToggleDebugWindow), WORKSPACE),
        "shortcuts" => (Box::new(ws::ShowShortcuts), WORKSPACE),
        "new-terminal-or-agent" => (Box::new(ws::NewTerminalOrAgent), WORKSPACE),
        "toggle-search" => (Box::new(ws::ToggleSearch), WORKSPACE),
        "toggle-notifications" => (Box::new(ws::ToggleNotifications), WORKSPACE),
        "toggle-agent" => (Box::new(ws::ToggleAgent), WORKSPACE),
        "toggle-agent-sessions" => (Box::new(ws::ToggleAgentSessions), WORKSPACE),
        "toggle-databases" => (Box::new(ws::ToggleDatabases), WORKSPACE),
        "run-sql" => (Box::new(ws::RunSql), "SqlFile > Input"),
        "toggle-containers" => (Box::new(ws::ToggleContainers), WORKSPACE),
        "zoom-in" => (Box::new(ws::ZoomIn), WORKSPACE),
        "preview-in-browser" => (Box::new(ws::PreviewInBrowser), WORKSPACE),
        "open-in-browser" => (Box::new(ws::OpenInBrowser), WORKSPACE),
        "zoom-out" => (Box::new(ws::ZoomOut), WORKSPACE),
        "reset-zoom" => (Box::new(ws::ResetZoom), WORKSPACE),
        "find-usages" => (Box::new(editor::FindUsages), IN_EDITOR),
        "rename-symbol" => (Box::new(editor::RenameSymbol), IN_EDITOR),
        "code-actions" => (Box::new(ToggleCodeActions), IN_EDITOR),
        "go-to-implementation" => (Box::new(editor::GoToImplementation), IN_EDITOR),
        "go-to-type-declaration" => (Box::new(editor::GoToTypeDeclaration), IN_EDITOR),
        _ => return None,
    };
    Some((action, context))
}

/// Marks the built-in shortcuts and those of keymap.toml and its preset,
/// for showing a command's own key first.
pub const BUILT_IN: KeyBindingMetaIndex = KeyBindingMetaIndex(1);
pub const YOURS: KeyBindingMetaIndex = KeyBindingMetaIndex(2);

/// Binds `keys` to command `id`. Errors name what is wrong. `native`: keys
/// written as on Windows and Linux, which macOS gets as its own.
fn bind(id: &str, keys: &str, native: bool, cx: &mut App) -> Result<(), String> {
    let (action, context) = command(id).ok_or_else(|| format!("unknown command “{id}”"))?;
    if native && cfg!(target_os = "macos") {
        for keys in macos_keys(action.name(), keys) {
            bind(id, &keys, false, cx)?;
        }
        return Ok(());
    }
    let predicate = KeyBindingContextPredicate::parse(context).ok().map(Rc::new);
    let binding = KeyBinding::load(keys, action, predicate.clone(), false, None, cx)
        .map_err(|err| format!("{id} = “{keys}”: {err}"))?
        .with_meta(YOURS);
    cx.bind_keys([binding]);
    // The same keys as Linux and macOS report them.
    if let Some(keys) = shifted_spelling(keys)
        && let Some((action, _)) = command(id)
        && let Ok(binding) = KeyBinding::load(&keys, action, predicate, false, None, cx)
    {
        cx.bind_keys([binding.with_meta(YOURS)]);
    }
    Ok(())
}

/// Binds Devixar's own shortcuts, written as on Windows and Linux; macOS
/// gets them as JetBrains' macOS keymap has them.
pub fn bind_built_in(cx: &mut App, bindings: impl IntoIterator<Item = KeyBinding>) {
    if !cfg!(target_os = "macos") {
        cx.bind_keys(
            bindings
                .into_iter()
                .map(|binding| binding.with_meta(BUILT_IN)),
        );
        return;
    }
    let mut native: Vec<KeyBinding> = Vec::new();
    // Two spellings of one key ("ctrl-shift-/", "ctrl-?") can become one.
    let mut seen: Vec<(String, String, String)> = Vec::new();
    for binding in bindings {
        let action = binding.action();
        let context = format!("{:?}", binding.predicate());
        let keys = macos_keys(action.name(), &spell(binding.keystrokes()));
        // A symbol typed with Shift arrives without it: Cmd+Shift+] as "cmd-}".
        let shifted: Vec<String> = keys.iter().filter_map(|k| shifted_spelling(k)).collect();
        for keys in keys.into_iter().chain(shifted) {
            let key = (action.name().to_string(), keys.clone(), context.clone());
            if seen.contains(&key) {
                continue;
            }
            seen.push(key);
            match KeyBinding::load(
                &keys,
                action.boxed_clone(),
                binding.predicate(),
                false,
                None,
                cx,
            ) {
                Ok(binding) => native.push(binding.with_meta(BUILT_IN)),
                Err(err) => log::warn!("{} = “{keys}”: {err}", action.name()),
            }
        }
    }
    cx.bind_keys(native);
}

/// A binding's keys as written in keymap.toml.
fn spell(keystrokes: &[KeybindingKeystroke]) -> String {
    keystrokes
        .iter()
        .map(|stroke| {
            let m = stroke.modifiers();
            let mut parts: Vec<&str> = Vec::new();
            for (on, name) in [
                (m.control, "ctrl"),
                (m.alt, "alt"),
                (m.shift, "shift"),
                (m.platform, "cmd"),
                (m.function, "fn"),
            ] {
                if on {
                    parts.push(name);
                }
            }
            parts.push(stroke.key());
            parts.join("-")
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// `keys` with its modifiers in the order `spell` writes them.
fn canonical(keys: &str) -> String {
    keys.split(' ')
        .map(|stroke| {
            let (modifiers, key) = match stroke.strip_suffix("--") {
                Some(modifiers) => (modifiers, "-"),
                None => stroke.rsplit_once('-').unwrap_or(("", stroke)),
            };
            let modifiers: Vec<&str> = modifiers.split('-').collect();
            let mut parts: Vec<&str> = ["ctrl", "alt", "shift", "cmd", "fn"]
                .into_iter()
                .filter(|m| modifiers.contains(m))
                .collect();
            parts.push(key);
            parts.join("-")
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// JetBrains' macOS keymap where it is not the Windows and Linux one with
/// Cmd for Ctrl: (action, keys there, keys on macOS). Several macOS keys
/// are separated by "|"; none, the shortcut is left out.
const MACOS: &[(&str, &str, &str)] = &[
    // General.
    ("OpenSettings", "ctrl-alt-s", "cmd-,"),
    // Cmd+? opens a Mac app's help; F1 is Quick Documentation.
    ("ShowShortcuts", "f1", "cmd-shift-/"),
    ("ShowHover", "ctrl-q", "f1|ctrl-j"),
    // Alt with a digit types a character on a Mac.
    ("ToggleProject", "alt-1", "cmd-1"),
    ("ToggleSearch", "alt-3", "cmd-3"),
    ("ToggleDebugWindow", "alt-5", "cmd-5"),
    ("ToggleProblems", "alt-6", "cmd-6"),
    ("ToggleStructure", "alt-7", "cmd-7"),
    ("ToggleDocs", "alt-8", "cmd-8"),
    ("ToggleGit", "alt-9", "cmd-9"),
    ("NewScratchFile", "ctrl-alt-shift-insert", "cmd-shift-n"),
    // Control stays Control.
    ("ShowCompletions", "ctrl-space", "ctrl-space"),
    ("SwitchFile", "ctrl-tab", "ctrl-tab"),
    ("SwitcherNext", "ctrl-tab", "ctrl-tab"),
    ("SwitcherPrevious", "ctrl-shift-tab", "ctrl-shift-tab"),
    ("OptimizeImports", "ctrl-alt-o", "ctrl-alt-o"),
    ("AutoIndentLines", "ctrl-alt-i", "ctrl-alt-i"),
    ("JoinLines", "ctrl-shift-j", "ctrl-shift-j"),
    ("NextChange", "ctrl-alt-shift-down", "ctrl-alt-shift-down"),
    ("PreviousChange", "ctrl-alt-shift-up", "ctrl-alt-shift-up"),
    // Navigation.
    ("GoToFile", "ctrl-shift-n", "cmd-shift-o"),
    ("GoToSymbol", "ctrl-n", "cmd-o"),
    ("GoToSymbol", "ctrl-alt-shift-n", "cmd-alt-o"),
    ("GoToLine", "ctrl-g", "cmd-l"),
    ("FindNext", "f3", "cmd-g"),
    ("FindPrevious", "shift-f3", "cmd-shift-g"),
    // Option with an arrow moves by words in text.
    ("NextTab", "alt-right", "cmd-shift-]"),
    ("PreviousTab", "alt-left", "cmd-shift-["),
    ("NextTab", "ctrl-pagedown", "ctrl-pagedown"),
    ("PreviousTab", "ctrl-pageup", "ctrl-pageup"),
    ("NextTerminalTab", "ctrl-pagedown", "cmd-shift-]"),
    ("PreviousTerminalTab", "ctrl-pageup", "cmd-shift-["),
    ("CloseTab", "ctrl-f4", "cmd-w"),
    ("CloseTerminalTab", "ctrl-f4", "cmd-w"),
    // VS Code's second pair, on macOS.
    ("NavigateBack", "ctrl-alt--", "ctrl--"),
    ("NavigateForward", "ctrl-shift--", "ctrl-shift--"),
    ("NavigateForward", "ctrl-_", "ctrl-_"),
    // Editing.
    ("DeleteLine", "ctrl-y", "cmd-backspace"),
    ("ToggleBlockComment", "ctrl-shift-/", "cmd-alt-/"),
    ("ToggleBlockComment", "ctrl-?", "cmd-alt-/"),
    // Cmd+Shift+[ and ] switch tabs: VS Code's folding keys on macOS.
    ("Collapse", "ctrl-shift-[", "cmd-alt-["),
    ("Collapse", "ctrl-{", "cmd-alt-["),
    ("Expand", "ctrl-shift-]", "cmd-alt-]"),
    ("Expand", "ctrl-}", "cmd-alt-]"),
    ("SelectNextOccurrence", "alt-j", "ctrl-g"),
    ("UnselectOccurrence", "alt-shift-j", "ctrl-shift-g"),
    ("SelectAllOccurrences", "ctrl-alt-shift-j", "ctrl-cmd-g"),
    ("ToggleCodeActions", "ctrl-alt-shift-t", "ctrl-t"),
    // Mission Control's keys.
    ("ScrollLineUp", "ctrl-up", ""),
    ("ScrollLineDown", "ctrl-down", ""),
    // A Mac keyboard has no Delete key: Finder's Move to Trash.
    ("DeleteSelected", "delete", "delete|cmd-backspace"),
    ("OpenSelected", "f4", "f4|cmd-down"),
    // Running and debugging.
    ("RunTask", "alt-shift-f10", "ctrl-alt-r"),
    ("RerunTask", "shift-f10", "ctrl-r"),
    // Cmd+F5 turns VoiceOver on.
    ("RerunLast", "ctrl-f5", "cmd-r"),
    ("RunContext", "ctrl-shift-f10", "ctrl-shift-r"),
    ("Debug", "shift-f9", "ctrl-d"),
    ("Resume", "f9", "cmd-alt-r"),
    // The terminal's Find: Ctrl+F stays with the shell.
    ("Find", "ctrl-shift-f", "cmd-f"),
];

/// The macOS keys of `action`'s shortcut `keys`, written for Windows and
/// Linux: the table above, else Cmd for Ctrl.
pub fn macos_keys(action: &str, keys: &str) -> Vec<String> {
    let name = action.rsplit("::").next().unwrap_or(action);
    let keys = canonical(keys);
    let mut listed = MACOS
        .iter()
        .filter(|(a, k, _)| *a == name && canonical(k) == keys)
        .peekable();
    if listed.peek().is_some() {
        return listed
            .flat_map(|(_, _, mac)| mac.split('|'))
            .filter(|mac| !mac.is_empty())
            .map(String::from)
            .collect();
    }
    let cmd: Vec<String> = keys
        .split(' ')
        .map(|stroke| match stroke.strip_prefix("ctrl-") {
            Some(rest) => canonical(&format!("cmd-{rest}")),
            None => stroke.to_string(),
        })
        .collect();
    vec![cmd.join(" ")]
}

/// The US layout's symbol keys, and what each types with Shift.
const SHIFTED: &[(&str, &str)] = &[
    ("[", "{"),
    ("]", "}"),
    ("/", "?"),
    ("-", "_"),
    ("=", "+"),
    (";", ":"),
    ("'", "\""),
    (",", "<"),
    (".", ">"),
    ("\\", "|"),
    ("`", "~"),
    ("1", "!"),
    ("2", "@"),
    ("3", "#"),
    ("4", "$"),
    ("5", "%"),
    ("6", "^"),
    ("7", "&"),
    ("8", "*"),
    ("9", "("),
    ("0", ")"),
];

/// The key that types `key` with Shift: "[" for "{". For showing a shortcut
/// as people read it, "Ctrl+Shift+[" and not "Ctrl+{".
pub fn unshifted(key: &str) -> Option<&'static str> {
    SHIFTED
        .iter()
        .find(|(_, shifted)| *shifted == key)
        .map(|(plain, _)| *plain)
}

/// A symbol typed with Shift arrives on Linux and macOS as the shifted symbol
/// without Shift ("ctrl-shift-/" as "ctrl-?"), on Windows as written. The
/// other spelling of `keys`, by the US layout, when a keystroke has one.
fn shifted_spelling(keys: &str) -> Option<String> {
    let mut changed = false;
    let strokes: Vec<String> = keys
        .split(' ')
        .map(|stroke| {
            // The key itself may be "-": "ctrl-shift--".
            let (modifiers, key) = match stroke.strip_suffix("--") {
                Some(modifiers) => (modifiers, "-"),
                None => stroke.rsplit_once('-').unwrap_or(("", stroke)),
            };
            let mut modifiers: Vec<&str> = modifiers.split('-').filter(|m| !m.is_empty()).collect();
            let shifted = SHIFTED.iter().find(|(plain, _)| *plain == key);
            match shifted {
                Some((_, shifted)) if modifiers.contains(&"shift") => {
                    modifiers.retain(|m| *m != "shift");
                    modifiers.push(shifted);
                    changed = true;
                    modifiers.join("-")
                }
                _ => stroke.to_string(),
            }
        })
        .collect();
    changed.then(|| strokes.join(" "))
}

/// Adds the preset's and the file's shortcuts. Returns the problems found.
pub fn apply(cx: &mut App) -> Vec<String> {
    let file = match load() {
        Ok(file) => file,
        Err(err) => return vec![err],
    };
    let mut problems = Vec::new();
    if file.preset.eq_ignore_ascii_case("vscode") {
        for (id, keys) in crate::import::vscode_default_keymap() {
            if let Err(err) = bind(&id, &keys, true, cx) {
                problems.push(err);
            }
        }
    } else {
        // Here, not with the editor's keys: VS Code's Ctrl+P is Go to File.
        problems.extend(bind("parameter-info", "ctrl-p", true, cx).err());
    }
    for (id, keys) in &file.bindings {
        for keys in keys.list() {
            if let Err(err) = bind(id, keys, false, cx) {
                problems.push(err);
            }
        }
    }
    problems
}

/// Writes the preset, keeping the rest of the file.
pub fn set_preset(preset: &str) -> Result<(), String> {
    edit(|doc| {
        doc["preset"] = toml_edit::value(preset);
    })
}

/// Adds shortcuts to `[bindings]`; a command bound already gets the new
/// keys after its own.
pub fn add_bindings(bindings: &[(String, String)]) -> Result<(), String> {
    edit(|doc| {
        if !doc.contains_table("bindings") {
            doc["bindings"] = toml_edit::table();
        }
        let table = doc["bindings"].as_table_mut().expect("bindings is a table");
        for (id, keys) in bindings {
            let mut list: Vec<String> = match table.get(id) {
                Some(item) if item.is_str() => vec![item.as_str().unwrap_or_default().to_string()],
                Some(item) => item
                    .as_array()
                    .map(|a| {
                        a.iter()
                            .filter_map(|v| v.as_str().map(str::to_string))
                            .collect()
                    })
                    .unwrap_or_default(),
                None => Vec::new(),
            };
            if !list.contains(keys) {
                list.push(keys.clone());
            }
            table[id.as_str()] = if list.len() == 1 {
                toml_edit::value(list[0].clone())
            } else {
                toml_edit::value(toml_edit::Array::from_iter(list))
            };
        }
    })
}

fn edit(f: impl FnOnce(&mut toml_edit::DocumentMut)) -> Result<(), String> {
    let path = keymap_path();
    let text = std::fs::read_to_string(&path).unwrap_or_else(|_| TEMPLATE.to_string());
    let mut doc: toml_edit::DocumentMut =
        text.parse().map_err(|err| format!("keymap.toml: {err}"))?;
    f(&mut doc);
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    std::fs::write(&path, doc.to_string()).map_err(|err| format!("{}: {err}", path.display()))
}

pub const TEMPLATE: &str = "# Your own shortcuts, added to the built-in ones.\n\
# preset = \"vscode\" adds VS Code's shortcuts as well.\n\
#\n\
# [bindings]\n\
# go-to-file = \"ctrl-p\"\n\
# format = [\"ctrl-alt-l\", \"ctrl-shift-i\"]\n\
#\n\
# Help → Keyboard Shortcuts shows each command's id. Changes apply when\n\
# you save this file; removing a shortcut takes a restart.\n\
\n\
preset = \"default\"\n\
\n\
[bindings]\n";

#[cfg(test)]
mod tests {
    use super::{COMMANDS, KeymapFile, MACOS, canonical, command, macos_keys};

    #[test]
    fn macos_gets_jetbrains_macos_keys() {
        // Cmd for Ctrl, where the table says nothing.
        assert_eq!(
            macos_keys("workspace::FindAction", "ctrl-shift-a"),
            ["shift-cmd-a"]
        );
        assert_eq!(macos_keys("editor::Save", "ctrl-s"), ["cmd-s"]);
        // Keys without Ctrl stay.
        assert_eq!(macos_keys("debugger::StepOver", "f8"), ["f8"]);
        // The macOS keymap's own.
        assert_eq!(
            macos_keys("workspace::OpenSettings", "ctrl-alt-s"),
            ["cmd-,"]
        );
        assert_eq!(
            macos_keys("workspace::GoToFile", "ctrl-shift-n"),
            ["cmd-shift-o"]
        );
        assert_eq!(macos_keys("input::ShowHover", "ctrl-q"), ["f1", "ctrl-j"]);
        // Control stays, and Mission Control's keys are left out.
        assert_eq!(
            macos_keys("input::ShowCompletions", "ctrl-space"),
            ["ctrl-space"]
        );
        assert!(macos_keys("editor::ScrollLineUp", "ctrl-up").is_empty());
        // The same keys for another command are not taken for these.
        assert_eq!(
            macos_keys("workspace::SwitchFile", "ctrl-shift-n"),
            ["shift-cmd-n"]
        );
    }

    #[test]
    fn canonical_orders_modifiers() {
        assert_eq!(canonical("shift-ctrl-alt-n"), "ctrl-alt-shift-n");
        assert_eq!(canonical("ctrl-alt--"), "ctrl-alt--");
        assert_eq!(canonical("ctrl-k ctrl-f"), "ctrl-k ctrl-f");
    }

    /// Each row of the macOS table is a built-in binding: renaming an action
    /// or changing its keys must not leave a row behind.
    #[test]
    fn macos_rows_name_built_in_bindings() {
        let mut found: Vec<(String, String)> = Vec::new();
        let mut dirs = vec![std::path::PathBuf::from(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/src"
        ))];
        while let Some(dir) = dirs.pop() {
            for entry in std::fs::read_dir(&dir).unwrap().flatten() {
                let path = entry.path();
                if path.is_dir() {
                    dirs.push(path);
                    continue;
                }
                if path.extension().is_none_or(|e| e != "rs") {
                    continue;
                }
                let text = std::fs::read_to_string(&path).unwrap();
                for (ix, _) in text.match_indices("KeyBinding::new(") {
                    let rest = text[ix + "KeyBinding::new(".len()..].trim_start();
                    let Some(rest) = rest.strip_prefix('"') else {
                        continue;
                    };
                    let Some(end) = rest.find('"') else {
                        continue;
                    };
                    let keys = &rest[..end];
                    let after = rest[end + 1..]
                        .trim_start()
                        .trim_start_matches(',')
                        .trim_start();
                    let path: String = after
                        .chars()
                        .take_while(|c| c.is_alphanumeric() || *c == '_' || *c == ':')
                        .collect();
                    let name = path.rsplit("::").next().unwrap_or(&path).to_string();
                    found.push((name, canonical(keys)));
                }
            }
        }
        for (action, keys, _) in MACOS {
            assert!(
                found.contains(&(action.to_string(), canonical(keys))),
                "no built-in binding {action} = {keys}"
            );
        }
    }

    /// Find Action is where a command is looked up by name: one that has a
    /// shortcut and is missing there looks as if it did not exist.
    #[test]
    fn find_action_lists_every_command() {
        let listed: Vec<&str> = crate::workspace::ACTIONS
            .iter()
            .map(|(id, _, _)| *id)
            .collect();
        for id in COMMANDS {
            assert!(
                *id == "find-action" || listed.contains(id),
                "{id} is not in Find Action"
            );
        }
    }

    #[test]
    fn reads_single_and_many_keys() {
        let file: KeymapFile = toml::from_str(
            "preset = \"vscode\"\n[bindings]\ngo-to-file = \"ctrl-p\"\nformat = [\"a\", \"b\"]\n",
        )
        .unwrap();
        assert_eq!(file.preset, "vscode");
        assert_eq!(file.bindings["format"].list(), ["a", "b"]);
    }

    #[test]
    fn importer_commands_are_known() {
        let missing: Vec<String> = crate::import::vscode_default_keymap()
            .into_iter()
            .map(|(id, _)| id)
            .filter(|id| command(id).is_none())
            .collect();
        assert!(missing.is_empty(), "{missing:?}");
    }

    #[test]
    fn spells_shifted_symbols_both_ways() {
        use super::shifted_spelling;
        assert_eq!(shifted_spelling("ctrl-shift-/").as_deref(), Some("ctrl-?"));
        assert_eq!(shifted_spelling("ctrl-shift-[").as_deref(), Some("ctrl-{"));
        assert_eq!(shifted_spelling("ctrl-shift--").as_deref(), Some("ctrl-_"));
        assert_eq!(shifted_spelling("shift-1").as_deref(), Some("!"));
        assert_eq!(
            shifted_spelling("ctrl-k ctrl-shift-.").as_deref(),
            Some("ctrl-k ctrl->")
        );
        // Letters, named keys and keys without Shift have one spelling.
        assert_eq!(shifted_spelling("ctrl-shift-a"), None);
        assert_eq!(shifted_spelling("ctrl-shift-enter"), None);
        assert_eq!(shifted_spelling("ctrl-/"), None);
        assert_eq!(shifted_spelling("ctrl--"), None);
        assert_eq!(super::unshifted("{"), Some("["));
        assert_eq!(super::unshifted("["), None);
    }

    #[test]
    fn every_listed_command_exists() {
        for id in super::COMMANDS {
            assert!(command(id).is_some(), "{id}");
        }
    }
}
