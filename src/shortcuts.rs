//! Help → Keyboard Shortcuts (F1): every shortcut, grouped, with a filter,
//! and each command's id for keymap.toml. The keys are read from the live
//! keymap, so your keymap.toml and the VS Code preset show up.

use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::{ActiveTheme as _, Sizable as _, WindowExt as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

/// Category, label, keymap command id (see keymap.rs) or "", keys shown when
/// the command has no id or no binding.
const SHORTCUTS: &[(&str, &str, &str, &str)] = &[
    ("General", "Find Action", "find-action", "Ctrl+Shift+A"),
    ("General", "Keyboard Shortcuts", "shortcuts", "F1"),
    ("General", "Settings", "settings", "Ctrl+Alt+S"),
    ("Navigation", "Go to File", "go-to-file", "Ctrl+Shift+N"),
    ("Navigation", "Recent Files", "recent-files", "Ctrl+E"),
    ("Navigation", "Switch File", "switch-file", "Ctrl+Tab"),
    (
        "Navigation",
        "Find in Files",
        "find-in-files",
        "Ctrl+Shift+F",
    ),
    (
        "Navigation",
        "Replace in Files",
        "replace-in-files",
        "Ctrl+Shift+R",
    ),
    ("Navigation", "File Structure", "file-structure", "Ctrl+F12"),
    (
        "Navigation",
        "Go to Symbol",
        "go-to-symbol",
        "Ctrl+Alt+Shift+N",
    ),
    ("Navigation", "Go to Line", "go-to-line", "Ctrl+G"),
    (
        "Navigation",
        "Go to Definition",
        "go-to-definition",
        "Ctrl+B",
    ),
    (
        "Navigation",
        "Go to Implementation",
        "go-to-implementation",
        "Ctrl+Alt+B",
    ),
    (
        "Navigation",
        "Go to Type Declaration",
        "go-to-type-declaration",
        "Ctrl+Shift+B",
    ),
    ("Navigation", "Find Usages", "find-usages", "Alt+F7"),
    (
        "Navigation",
        "Show Usages (in a list to choose from)",
        "show-usages",
        "Ctrl+Alt+F7",
    ),
    ("Navigation", "Next Editor Tab", "next-tab", "Alt+Right"),
    (
        "Navigation",
        "Previous Editor Tab",
        "previous-tab",
        "Alt+Left",
    ),
    ("Navigation", "Close Tab", "close-tab", "Ctrl+F4"),
    ("Navigation", "Reopen Closed Tab", "reopen-closed-tab", "—"),
    (
        "Navigation",
        "Navigate Back",
        "navigate-back",
        "Ctrl+Alt+Left",
    ),
    (
        "Navigation",
        "Navigate Forward",
        "navigate-forward",
        "Ctrl+Alt+Right",
    ),
    ("Navigation", "Next Problem in File", "next-problem", "F2"),
    (
        "Navigation",
        "Next Change",
        "next-change",
        "Ctrl+Alt+Shift+Down, Alt+F5",
    ),
    (
        "Navigation",
        "Previous Change",
        "previous-change",
        "Ctrl+Alt+Shift+Up, Alt+Shift+F5",
    ),
    (
        "Navigation",
        "Previous Problem in File",
        "previous-problem",
        "Shift+F2",
    ),
    (
        "Navigation",
        "Select Current File in Project",
        "select-in-project",
        "Alt+F1",
    ),
    ("Editing", "Completion", "completion", "Ctrl+Space"),
    ("Editing", "Quick Documentation", "quick-docs", "Ctrl+Q"),
    ("Editing", "Parameter Info", "parameter-info", "Ctrl+P"),
    (
        "Editing",
        "Run SQL statement (.sql files)",
        "run-sql",
        "Ctrl+Enter",
    ),
    ("Editing", "Find", "find", "Ctrl+F"),
    (
        "Editing",
        "Git: Rollback Lines",
        "rollback-lines",
        "Ctrl+Alt+Z",
    ),
    (
        "Editing",
        "Select Next Occurrence",
        "select-next-occurrence",
        "Alt+J",
    ),
    (
        "Editing",
        "Unselect Occurrence",
        "unselect-occurrence",
        "Alt+Shift+J",
    ),
    (
        "Editing",
        "Select All Occurrences",
        "select-all-occurrences",
        "Ctrl+Alt+Shift+J",
    ),
    ("Editing", "Expand Selection", "expand-selection", "Alt+Up"),
    (
        "Editing",
        "Shrink Selection",
        "shrink-selection",
        "Alt+Down",
    ),
    ("Editing", "Find Next", "find-next", "F3"),
    ("Editing", "Find Previous", "find-previous", "Shift+F3"),
    (
        "Editing",
        "Go to Matching Bracket",
        "go-to-matching-bracket",
        "Ctrl+Shift+\\",
    ),
    (
        "Editing",
        "Add Caret Above",
        "add-caret-above",
        "Ctrl+Alt+Up",
    ),
    (
        "Editing",
        "Add Caret Below",
        "add-caret-below",
        "Ctrl+Alt+Down",
    ),
    ("Editing", "Replace", "replace", "Ctrl+R"),
    ("Editing", "Comment Line", "comment-line", "Ctrl+/"),
    ("Editing", "Comment Block", "comment-block", "Ctrl+Shift+/"),
    ("Editing", "Duplicate Line", "duplicate-line", "Ctrl+D"),
    (
        "Editing",
        "Paste from History",
        "paste-from-history",
        "Ctrl+Shift+V",
    ),
    (
        "Editing",
        "Insert Snippet (or type a prefix, then Tab)",
        "insert-snippet",
        "Ctrl+J",
    ),
    ("Editing", "Delete Line", "delete-line", "Ctrl+Y"),
    ("Editing", "Move Line Up", "move-line-up", "Alt+Shift+Up"),
    (
        "Editing",
        "Move Line Down",
        "move-line-down",
        "Alt+Shift+Down",
    ),
    ("Refactoring", "Rename Symbol", "rename-symbol", "Shift+F6"),
    (
        "Refactoring",
        "Quick Fixes and Refactorings",
        "code-actions",
        "Alt+Enter",
    ),
    ("Editing", "Reformat Code", "format", "Ctrl+Alt+L"),
    (
        "Editing",
        "Optimize Imports",
        "optimize-imports",
        "Ctrl+Alt+O",
    ),
    ("Editing", "Auto-Indent Lines", "auto-indent", "Ctrl+Alt+I"),
    ("Editing", "Join Lines", "join-lines", "Ctrl+Shift+J"),
    ("Editing", "Toggle Case", "toggle-case", "Ctrl+Shift+U"),
    ("Editing", "Start New Line", "start-new-line", "Shift+Enter"),
    (
        "Editing",
        "Start New Line Before Current",
        "start-new-line-above",
        "Ctrl+Alt+Enter",
    ),
    (
        "Editing",
        "Copy / Cut the Line (nothing selected)",
        "",
        "Ctrl+C / Ctrl+X",
    ),
    ("Editing", "Collapse", "collapse", "Ctrl+Shift+["),
    ("Editing", "Expand", "expand", "Ctrl+Shift+]"),
    ("Editing", "Markdown Preview", "", "Ctrl+Shift+M"),
    ("Editing", "Save", "save", "Ctrl+S"),
    ("Editing", "Save All", "save-all", "Ctrl+Shift+S"),
    ("Editing", "Copy Path", "copy-path", "Ctrl+Shift+C"),
    (
        "Editing",
        "Copy Reference (path:line)",
        "copy-reference",
        "Ctrl+Alt+Shift+C",
    ),
    (
        "Editing",
        "New Scratch File",
        "new-scratch-file",
        "Ctrl+Alt+Shift+Insert",
    ),
    ("Run", "Run Task", "run-task", "Alt+Shift+F10"),
    ("Run", "Run", "rerun", "Shift+F10"),
    ("Run", "Rerun Last Task", "rerun-last", "Ctrl+F5"),
    (
        "Run",
        "Run Test at Cursor or Current File",
        "run-context",
        "Ctrl+Shift+F10",
    ),
    ("Run", "Build", "build", "Ctrl+F9"),
    ("Run", "Preview in Browser", "preview-in-browser", "Alt+F2"),
    ("Debug", "Debug", "debug", "Shift+F9"),
    ("Debug", "Resume", "debug-resume", "F9"),
    ("Debug", "Step Over", "step-over", "F8"),
    ("Debug", "Step Into", "step-into", "F7"),
    ("Debug", "Step Out", "step-out", "Shift+F8"),
    ("Debug", "Stop", "debug-stop", "Ctrl+F2"),
    ("Debug", "Toggle Breakpoint", "toggle-breakpoint", "Ctrl+F8"),
    (
        "Debug",
        "Breakpoint Condition, Hit Count, Log (or right-click it)",
        "edit-breakpoint",
        "Ctrl+Shift+F8",
    ),
    ("Tool Windows", "Project", "toggle-project", "Alt+1"),
    ("Tool Windows", "Search", "toggle-search", "Alt+3"),
    ("Tool Windows", "Debug", "toggle-debug", "Alt+5"),
    ("Tool Windows", "Structure", "toggle-structure", "Alt+7"),
    ("Tool Windows", "Documentation", "toggle-docs", "Alt+8"),
    ("Tool Windows", "Git", "toggle-git", "Alt+9"),
    ("Tool Windows", "Git: Commit", "git-commit", "Ctrl+K"),
    ("Tool Windows", "Git: Push", "git-push", "Ctrl+Shift+K"),
    ("Tool Windows", "Git: Pull", "git-pull", "Ctrl+T"),
    (
        "Tool Windows",
        "Git: Resolve Conflicts",
        "git-resolve",
        "Ctrl+Alt+Shift+M",
    ),
    (
        "Tool Windows",
        "Problems Tool Window",
        "toggle-problems",
        "Alt+6",
    ),
    ("Tool Windows", "Notifications", "toggle-notifications", "—"),
    ("Tool Windows", "Agent", "toggle-agent", "—"),
    (
        "Tool Windows",
        "Agent Sessions",
        "toggle-agent-sessions",
        "—",
    ),
    ("Tool Windows", "Containers", "toggle-containers", "—"),
    ("Tool Windows", "Databases", "toggle-databases", "—"),
    ("Tool Windows", "Terminal", "toggle-terminal", "Alt+F12"),
    ("Tool Windows", "Back to the Editor", "", "Esc"),
    (
        "Tool Windows",
        "Hide All Tool Windows",
        "hide-tool-windows",
        "Ctrl+Shift+F12",
    ),
    ("View", "Zoom In", "zoom-in", "Ctrl+="),
    ("View", "Zoom Out", "zoom-out", "Ctrl+-"),
    ("View", "Reset Zoom", "reset-zoom", "Ctrl+0"),
    ("Project Tree", "Move", "", "Up / Down"),
    ("Project Tree", "Expand / Collapse", "", "Right / Left"),
    ("Project Tree", "Open", "", "Enter / F4"),
    ("Project Tree", "Rename", "", "Shift+F6"),
    ("Project Tree", "Delete", "", "Delete"),
    (
        "Project Tree",
        "Select more",
        "",
        "Ctrl+Click / Shift+Click / Shift+Up / Shift+Down",
    ),
    ("Project Tree", "Select all", "", "Ctrl+A"),
    (
        "Project Tree",
        "Copy / Cut / Paste files",
        "",
        "Ctrl+C / Ctrl+X / Ctrl+V",
    ),
    ("Project Tree", "Duplicate", "", "Ctrl+D"),
    (
        "Terminal",
        "New Terminal or Coding Agent",
        "new-terminal-or-agent",
        "Ctrl+Shift+T",
    ),
    (
        "Terminal",
        "New Terminal Tab (the + button)",
        "new-terminal",
        "—",
    ),
    (
        "Terminal",
        "Next / Previous Terminal Tab",
        "",
        "Ctrl+PageDown / Ctrl+PageUp",
    ),
    ("Terminal", "Close Terminal Tab", "", "Ctrl+F4"),
    ("Terminal", "Find in Terminal", "", "Ctrl+Shift+F"),
    (
        "Terminal",
        "Rename Terminal Tab",
        "",
        "Double-click the tab",
    ),
    ("Lists and Pickers", "Move", "", "Up / Down"),
    ("Lists and Pickers", "Open", "", "Enter"),
    ("Lists and Pickers", "Close", "", "Esc"),
];

/// "Ctrl+Shift+N", chords separated by a space.
fn describe(binding: &KeyBinding) -> String {
    binding
        .keystrokes()
        .iter()
        .map(|ks| {
            let m = ks.modifiers();
            let mut parts: Vec<String> = Vec::new();
            if m.control {
                parts.push("Ctrl".into());
            }
            if m.alt {
                parts.push(
                    if cfg!(target_os = "macos") {
                        "Option"
                    } else {
                        "Alt"
                    }
                    .into(),
                );
            }
            // A symbol bound as typed with Shift ("ctrl-{") reads as Shift and
            // its key: the same as its other spelling, so shown once.
            let plain = crate::keymap::unshifted(ks.key()).filter(|_| !m.shift);
            if m.shift || plain.is_some() {
                parts.push("Shift".into());
            }
            if m.platform {
                parts.push(
                    if cfg!(target_os = "macos") {
                        "Cmd"
                    } else {
                        "Super"
                    }
                    .into(),
                );
            }
            parts.push(key_name(plain.unwrap_or(ks.key())));
            parts.join("+")
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn key_name(key: &str) -> String {
    match key {
        "escape" => "Esc".into(),
        "pageup" => "PageUp".into(),
        "pagedown" => "PageDown".into(),
        k if k.len() > 1 && k.starts_with('f') && k[1..].chars().all(|c| c.is_ascii_digit()) => {
            k.to_uppercase()
        }
        k => {
            let mut chars = k.chars();
            match chars.next() {
                Some(first) => first.to_uppercase().chain(chars).collect(),
                None => String::new(),
            }
        }
    }
}

/// The keys of `action` as shown, the one to name first first: yours, the
/// latest first, then Devixar's own in their order, then the text fields'.
fn keys_of(action: &dyn Action, cx: &App) -> Vec<String> {
    let keymap = cx.key_bindings();
    let keymap = keymap.borrow();
    let mut bindings: Vec<(usize, &KeyBinding)> =
        keymap.bindings_for_action(action).enumerate().collect();
    bindings.sort_by_key(|(ix, binding)| match binding.meta() {
        Some(meta) if meta == crate::keymap::YOURS => (0, usize::MAX - ix),
        Some(meta) if meta == crate::keymap::BUILT_IN => (1, *ix),
        _ => (2, *ix),
    });
    let mut found: Vec<String> = Vec::new();
    for (_, binding) in bindings {
        let text = describe(binding);
        if !found.contains(&text) {
            found.push(text);
        }
    }
    found
}

/// A command's keys for a hint, as this platform has them ("Ctrl+Shift+A",
/// "Cmd+Shift+A"); "" when it has none.
pub fn key(command: &str, cx: &App) -> String {
    crate::keymap::command(command)
        .map(|(action, _)| action_key(action.as_ref(), cx))
        .unwrap_or_default()
}

/// An action's keys for a hint; "" when it has none.
pub fn action_key(action: &dyn Action, cx: &App) -> String {
    keys_of(action, cx).into_iter().next().unwrap_or_default()
}

/// A menu item's text: "Label   keys", or the label alone.
pub fn menu_label(label: &str, action: &dyn Action, cx: &App) -> String {
    match action_key(action, cx) {
        keys if keys.is_empty() => label.to_string(),
        keys => format!("{label}   {keys}"),
    }
}

/// "Label  (keys)", or the label alone when the command has no keys.
pub fn hint(label: &str, command: &str, cx: &App) -> String {
    match key(command, cx) {
        keys if keys.is_empty() => label.to_string(),
        keys => format!("{label}  ({keys})"),
    }
}

/// Keys written as on Windows and Linux ("Ctrl+F4"), as this platform has
/// them: on macOS JetBrains' macOS keymap.
pub fn native_text(text: &str) -> String {
    if !cfg!(target_os = "macos") {
        return text.to_string();
    }
    const MACOS: &[(&str, &str)] = &[
        ("Ctrl+F4", "Cmd+W"),
        ("Ctrl+Shift+F", "Cmd+F"),
        ("Ctrl+PageDown / Ctrl+PageUp", "Cmd+Shift+] / Cmd+Shift+["),
        ("Enter / F4", "Enter / F4 / Cmd+Down"),
        ("Delete", "Delete / Cmd+Backspace"),
    ];
    match MACOS.iter().find(|(there, _)| *there == text) {
        Some((_, mac)) => mac.to_string(),
        None => text.replace("Ctrl+", "Cmd+").replace("Alt+", "Option+"),
    }
}

/// The keys for a row: the live bindings of its command (at most two), else
/// the documented default.
pub fn keys_for(command: &str, fallback: &str, cx: &App) -> String {
    let Some((action, _)) = crate::keymap::command(command) else {
        return native_text(fallback);
    };
    let mut found = keys_of(action.as_ref(), cx);
    if found.is_empty() {
        return native_text(fallback);
    }
    found.truncate(2);
    found.join(" / ")
}

/// The category of commands keymap.toml takes that the table above leaves
/// out; their names come from Find Action's list.
const MORE: &str = "More Commands";

struct Row {
    category: &'static str,
    label: &'static str,
    /// The keymap.toml command id, or "".
    command: &'static str,
    /// "" when the command has no shortcut.
    keys: String,
}

/// Every row: the table above, then each other command of keymap.toml.
fn rows(cx: &App) -> Vec<Row> {
    let mut rows: Vec<Row> = SHORTCUTS
        .iter()
        .map(|(category, label, command, fallback)| Row {
            category,
            label,
            command,
            keys: keys_for(command, fallback, cx),
        })
        .collect();
    for command in crate::keymap::COMMANDS {
        if SHORTCUTS.iter().any(|(_, _, listed, _)| listed == command) {
            continue;
        }
        let label = crate::workspace::ACTIONS
            .iter()
            .find(|(id, _, _)| id == command)
            .map_or(*command, |(_, label, _)| *label);
        rows.push(Row {
            category: MORE,
            label,
            command,
            keys: keys_for(command, "", cx),
        });
    }
    rows
}

struct ShortcutsView {
    filter: Entity<InputState>,
    rows: Vec<Row>,
    _subscription: Subscription,
}

impl Render for ShortcutsView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let query = self.filter.read(cx).value().to_lowercase();
        let height = (window.viewport_size().height - px(240.)).clamp(px(240.), px(620.));
        let mut list = v_flex().gap_0p5();
        let mut category = "";
        let mut shown = 0;
        for row in &self.rows {
            let hit = query.is_empty()
                || row.label.to_lowercase().contains(&query)
                || row.keys.to_lowercase().contains(&query)
                || row.command.contains(&query)
                || row.category.to_lowercase().contains(&query);
            if !hit {
                continue;
            }
            shown += 1;
            if row.category != category {
                category = row.category;
                list = list.child(
                    div()
                        .pt_3()
                        .pb_1()
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme.muted_foreground)
                        .child(row.category),
                );
            }
            let chips = row.keys.split(" / ").filter(|k| !k.is_empty()).map(|k| {
                div()
                    .px_1p5()
                    .py_0p5()
                    .rounded(theme.radius)
                    .border_1()
                    .border_color(theme.border)
                    .bg(theme.secondary)
                    .text_xs()
                    .font_family(theme.mono_font_family.clone())
                    .child(k.to_string())
            });
            list = list.child(
                h_flex()
                    .px_2()
                    .py_0p5()
                    .rounded(theme.radius)
                    .hover(|row| row.bg(theme.list_hover))
                    .justify_between()
                    .text_sm()
                    .child(h_flex().gap_2().min_w_0().child(row.label).when(
                        !row.command.is_empty(),
                        |this| {
                            this.child(
                                div()
                                    .text_xs()
                                    .font_family(theme.mono_font_family.clone())
                                    .text_color(theme.muted_foreground)
                                    .child(row.command),
                            )
                        },
                    ))
                    .child(h_flex().flex_none().gap_1().children(chips)),
            );
        }
        if shown == 0 {
            list = list.child(
                div()
                    .p_3()
                    .text_sm()
                    .text_color(theme.muted_foreground)
                    .child("No shortcut matches."),
            );
        }
        v_flex()
            .gap_2()
            .child(Input::new(&self.filter).small().cleanable(true))
            .child(div().id("shortcuts-list").h(height).overflow_y_scroll().pr_2().child(list))
            .child(
                div()
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child("To change a shortcut, add its command to keymap.toml (Settings → Keymap): go-to-file = \"ctrl-p\". Find Action runs any command, shortcut or not."),
            )
    }
}

pub fn open(window: &mut Window, cx: &mut App) {
    let rows = rows(cx);
    let view = cx.new(|cx| {
        let filter =
            cx.new(|cx| InputState::new(window, cx).placeholder("Filter by action or key"));
        let subscription = cx.subscribe(
            &filter,
            |_: &mut ShortcutsView, _, event: &InputEvent, cx| {
                if let InputEvent::Change = event {
                    cx.notify();
                }
            },
        );
        ShortcutsView {
            filter,
            rows,
            _subscription: subscription,
        }
    });
    let filter = view.read(cx).filter.clone();
    window.open_dialog(cx, move |dialog, _, _| {
        dialog
            .title("Keyboard Shortcuts")
            .w(px(720.))
            .margin_top(px(40.))
            .child(view.clone())
    });
    filter.update(cx, |filter, cx| filter.focus(window, cx));
}

#[cfg(test)]
mod tests {
    use super::{SHORTCUTS, key_name};

    /// Every command keymap.toml takes is in the window, under a name.
    #[test]
    fn every_command_has_a_row() {
        for command in crate::keymap::COMMANDS {
            let listed = SHORTCUTS.iter().any(|(_, _, id, _)| id == command)
                || crate::workspace::ACTIONS
                    .iter()
                    .any(|(id, _, _)| id == command);
            assert!(listed, "{command}");
        }
    }

    #[test]
    fn every_command_id_exists() {
        for (_, label, command, fallback) in SHORTCUTS {
            assert!(
                command.is_empty() || crate::keymap::command(command).is_some(),
                "{label}: {command}"
            );
            assert!(!fallback.is_empty(), "{label}");
        }
    }

    #[test]
    fn names_keys() {
        assert_eq!(key_name("f12"), "F12");
        assert_eq!(key_name("pagedown"), "PageDown");
        assert_eq!(key_name("n"), "N");
        assert_eq!(key_name("/"), "/");
        assert_eq!(key_name("escape"), "Esc");
    }
}
