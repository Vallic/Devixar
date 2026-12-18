//! The editor area: one tab per open file.

mod caret;
pub mod changes;
pub mod edit_ops;
pub mod encoding;
pub mod find;
pub mod groups;
pub mod image_view;
pub mod pages;
mod properties;
pub mod scan;
pub mod select;
mod titles;
pub use titles::reference;

use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use pages::{Page, PageAt};

use gpui_kit::base::input::InputContextMenuCapabilities;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::highlighter::DiagnosticSeverity;
use gpui_kit::component::input::{
    Copy as CopyText, Cut as CutText, Editor, EditorState, GoToDefinition, GutterColumn, Input,
    InputEdit, InputEditsEvent, InputEvent, InputHitArea, InputState, Paste as PasteText, Position,
    RangeDecorationCollection, Redo, Replace, Rope, RopeExt as _, SelectAll, ShowCompletions,
    ShowHover, TabSize, TextDecoration, TextDecorationCollection, ToggleCodeActions,
};
use gpui_kit::component::kbd::Kbd;
use gpui_kit::component::menu::{ContextMenuExt as _, PopupMenu, PopupMenuItem};
use gpui_kit::component::resizable::{h_resizable, resizable_panel, v_resizable};
use gpui_kit::component::tab::{Tab, TabBar};
use gpui_kit::component::text::{TextView, TextViewState};
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Icon, Selectable as _, Sizable as _, WindowExt as _,
    h_flex, v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::code_style::{self, Style};
use crate::languages::{LanguageDef, Languages};
use crate::settings::{FilePlace, Settings};

actions!(
    editor,
    [
        Save,
        SaveAll,
        CloseTab,
        CloseOtherTabs,
        CloseAllTabs,
        NextTab,
        PreviousTab,
        ToggleLineComment,
        ToggleBlockComment,
        DuplicateLine,
        DeleteLine,
        MoveLineUp,
        MoveLineDown,
        GoToLine,
        TogglePreview,
        AutoIndentLines,
        // Handled by the workspace, which has the language servers and git.
        OptimizeImports,
        RenameSymbol,
        FindUsages,
        ShowUsages,
        GoToImplementation,
        GoToTypeDeclaration,
        ShowLocalHistory,
        ShowGitHistory,
        ShowGitDiff,
        /// The file at the caret's line, or the selected lines, on the
        /// repository's website (GitHub, GitLab, Gitea).
        OpenOnRemote,
        CopyRemoteLink,
        CompareWithClipboard,
        CompareWithFile,
        ResolveConflicts,
        /// Tab: the next stop of a snippet, a snippet's or Emmet's
        /// expansion, or else the indent it always was.
        TabForward,
        /// Shift+Tab: the previous stop of a snippet, or else outdent.
        TabBackward,
        ParameterInfo,
        HideParameterInfo,
        NavigateBack,
        NavigateForward,
        ReopenClosedTab,
        JoinLines,
        ToggleCase,
        SortLines,
        NextFilePage,
        PreviousFilePage,
        StartNewLine,
        StartNewLineAbove,
        ToggleSoftWrap,
        NextProblem,
        PreviousProblem,
        NextChange,
        PreviousChange,
        RollbackLines,
        Collapse,
        Expand,
        CollapseAll,
        ExpandAll,
        CutLine,
        PasteLine,
        FindNext,
        FindPrevious,
        CloseFind,
        SmartHome,
        SmartHomeSelect,
        SmartBackspace,
        SmartEnter,
        GoToMatchingBracket,
        AddCaretAbove,
        AddCaretBelow,
        SelectNextOccurrence,
        UnselectOccurrence,
        SelectAllOccurrences,
        ExpandSelection,
        ShrinkSelection,
        SelectPageUp,
        SelectPageDown,
        ScrollLineUp,
        ScrollLineDown,
        CopyPath,
        CopyRelativePath,
        CopyReference,
        SplitRight,
        SplitDown,
        MoveTabToOtherGroup,
        FocusOtherGroup,
        Unsplit,
    ]
);

pub const CONTEXT: &str = "CodeEditor";
/// Bindings that must beat the editor's own: they match at its depth. Also
/// in the fields of the find bar, which is inside the editor.
const INNER: &str = "CodeEditor > Input";
/// The file's text only: commands that edit it. In the find bar their keys
/// stay the field's own (Ctrl+Y there is Redo, not Delete Line).
pub const TEXT: &str = "CodeEditor > (Input && mode == editor)";
/// Anywhere in the window but the terminal, which has these keys itself.
const NOT_TERMINAL: &str = "Workspace && !Terminal";

pub fn init(cx: &mut App) {
    image_view::init(cx);
    crate::keymap::bind_built_in(
        cx,
        [
            KeyBinding::new("ctrl-s", Save, Some("Workspace && !Terminal")),
            KeyBinding::new("ctrl-shift-s", SaveAll, Some("Workspace && !Terminal")),
            KeyBinding::new("ctrl-f4", CloseTab, Some("Workspace")),
            KeyBinding::new("ctrl-w", CloseTab, Some(INNER)),
            KeyBinding::new("alt-right", NextTab, Some("Workspace && !Terminal")),
            KeyBinding::new("alt-left", PreviousTab, Some("Workspace && !Terminal")),
            KeyBinding::new("ctrl-pagedown", NextTab, Some("Workspace && !Terminal")),
            KeyBinding::new("ctrl-pageup", PreviousTab, Some("Workspace && !Terminal")),
            KeyBinding::new("ctrl-/", ToggleLineComment, Some(TEXT)),
            KeyBinding::new("ctrl-shift-/", ToggleBlockComment, Some(TEXT)),
            // On Linux a symbol typed with Shift arrives as the shifted symbol,
            // without Shift: Ctrl+Shift+/ is "ctrl-?". Both forms are bound.
            KeyBinding::new("ctrl-?", ToggleBlockComment, Some(TEXT)),
            KeyBinding::new("ctrl-d", DuplicateLine, Some(TEXT)),
            KeyBinding::new("ctrl-y", DeleteLine, Some(TEXT)),
            KeyBinding::new("alt-shift-up", MoveLineUp, Some(TEXT)),
            KeyBinding::new("alt-shift-down", MoveLineDown, Some(TEXT)),
            KeyBinding::new("ctrl-shift-up", MoveLineUp, Some(TEXT)),
            KeyBinding::new("ctrl-shift-down", MoveLineDown, Some(TEXT)),
            KeyBinding::new("ctrl-g", GoToLine, Some(INNER)),
            KeyBinding::new("ctrl-alt-i", AutoIndentLines, Some(TEXT)),
            KeyBinding::new("ctrl-alt-o", OptimizeImports, Some(TEXT)),
            KeyBinding::new("ctrl-shift-j", JoinLines, Some(TEXT)),
            KeyBinding::new("ctrl-shift-u", ToggleCase, Some(TEXT)),
            KeyBinding::new("shift-enter", StartNewLine, Some(TEXT)),
            KeyBinding::new("ctrl-alt-enter", StartNewLineAbove, Some(TEXT)),
            KeyBinding::new("f2", NextProblem, Some(TEXT)),
            KeyBinding::new("shift-f2", PreviousProblem, Some(TEXT)),
            // JetBrains' keys, which GNOME takes for moving windows, and VS Code's.
            KeyBinding::new("ctrl-alt-shift-down", NextChange, Some(TEXT)),
            KeyBinding::new("ctrl-alt-shift-up", PreviousChange, Some(TEXT)),
            KeyBinding::new("alt-f5", NextChange, Some(TEXT)),
            KeyBinding::new("alt-shift-f5", PreviousChange, Some(TEXT)),
            KeyBinding::new("ctrl-alt-z", RollbackLines, Some(TEXT)),
            KeyBinding::new("ctrl-alt-shift-m", ResolveConflicts, Some(NOT_TERMINAL)),
            KeyBinding::new("ctrl-shift-[", Collapse, Some(TEXT)),
            KeyBinding::new("ctrl-shift-]", Expand, Some(TEXT)),
            KeyBinding::new("ctrl-{", Collapse, Some(TEXT)),
            KeyBinding::new("ctrl-}", Expand, Some(TEXT)),
            // With nothing selected, Cut and Paste work on the whole line. Copy
            // needs no key: the editor passes it on when it has no selection.
            KeyBinding::new("ctrl-x", CutLine, Some(TEXT)),
            // Before the text field's own Tab, which runs when these pass.
            KeyBinding::new("tab", TabForward, Some(TEXT)),
            KeyBinding::new("shift-tab", TabBackward, Some(TEXT)),
            KeyBinding::new("ctrl-v", PasteLine, Some(TEXT)),
            // Ctrl+Alt+Left and Right are the desktop's on GNOME: the second pair
            // is VS Code's on Linux.
            KeyBinding::new("ctrl-alt-left", NavigateBack, Some(NOT_TERMINAL)),
            KeyBinding::new("ctrl-alt-right", NavigateForward, Some(NOT_TERMINAL)),
            KeyBinding::new("ctrl-alt--", NavigateBack, Some(NOT_TERMINAL)),
            KeyBinding::new("ctrl-shift--", NavigateForward, Some(NOT_TERMINAL)),
            KeyBinding::new("ctrl-_", NavigateForward, Some(NOT_TERMINAL)),
            KeyBinding::new(
                "ctrl-shift-m",
                TogglePreview,
                Some("Workspace && !Terminal"),
            ),
            KeyBinding::new("ctrl-shift-z", Redo, Some(INNER)),
            KeyBinding::new("ctrl-r", Replace, Some(INNER)),
            KeyBinding::new("ctrl-b", GoToDefinition, Some(INNER)),
            KeyBinding::new("shift-f6", RenameSymbol, Some(INNER)),
            KeyBinding::new("alt-f7", FindUsages, Some(INNER)),
            KeyBinding::new("ctrl-alt-f7", ShowUsages, Some(INNER)),
            KeyBinding::new("ctrl-alt-b", GoToImplementation, Some(INNER)),
            KeyBinding::new("ctrl-shift-b", GoToTypeDeclaration, Some(INNER)),
            // The language server's quick fixes and refactorings.
            KeyBinding::new(
                "alt-enter",
                gpui_kit::component::input::ToggleCodeActions,
                Some(INNER),
            ),
            KeyBinding::new(
                "ctrl-alt-shift-t",
                gpui_kit::component::input::ToggleCodeActions,
                Some(INNER),
            ),
            KeyBinding::new("f12", GoToDefinition, Some(INNER)),
            KeyBinding::new("ctrl-space", ShowCompletions, Some(INNER)),
            KeyBinding::new("ctrl-q", ShowHover, Some(INNER)),
            // Keys the editor has itself, done better where one caret is in the
            // text; otherwise they are passed on to it.
            KeyBinding::new("home", SmartHome, Some(TEXT)),
            KeyBinding::new("shift-home", SmartHomeSelect, Some(TEXT)),
            KeyBinding::new("backspace", SmartBackspace, Some(TEXT)),
            KeyBinding::new("enter", SmartEnter, Some(TEXT)),
            KeyBinding::new("ctrl-shift-\\", GoToMatchingBracket, Some(TEXT)),
            KeyBinding::new("ctrl-|", GoToMatchingBracket, Some(TEXT)),
            KeyBinding::new("ctrl-alt-up", AddCaretAbove, Some(TEXT)),
            KeyBinding::new("ctrl-alt-down", AddCaretBelow, Some(TEXT)),
            KeyBinding::new("ctrl-shift-c", CopyPath, Some(CONTEXT)),
            KeyBinding::new("ctrl-alt-shift-c", CopyReference, Some(CONTEXT)),
            KeyBinding::new("alt-j", SelectNextOccurrence, Some(TEXT)),
            KeyBinding::new("alt-shift-j", UnselectOccurrence, Some(TEXT)),
            KeyBinding::new("ctrl-alt-shift-j", SelectAllOccurrences, Some(TEXT)),
            // JetBrains has these on Ctrl+W, which closes the tab here.
            KeyBinding::new("alt-up", ExpandSelection, Some(TEXT)),
            KeyBinding::new("alt-down", ShrinkSelection, Some(TEXT)),
            KeyBinding::new("shift-pageup", SelectPageUp, Some(TEXT)),
            KeyBinding::new("shift-pagedown", SelectPageDown, Some(TEXT)),
            // F3 from the text and from the find bar's fields alike.
            KeyBinding::new("f3", FindNext, Some(INNER)),
            KeyBinding::new("shift-f3", FindPrevious, Some(INNER)),
            KeyBinding::new("escape", CloseFind, Some("FindBar > Input")),
            // Escape the editor itself has no use for (it propagates then).
            KeyBinding::new("escape", HideParameterInfo, Some(CONTEXT)),
            // Not on macOS, where these keys are Mission Control's.
            KeyBinding::new("ctrl-up", ScrollLineUp, Some(TEXT)),
            KeyBinding::new("ctrl-down", ScrollLineDown, Some(TEXT)),
        ],
    );
}

/// Files larger than this open read-only and without highlighting.
pub const LARGE_FILE: u64 = 8 * 1024 * 1024;
/// A large file's lines longer than this many bytes are shown broken into
/// rows of it: the text widget lays a line out whole, every frame.
const LONG_LINE: usize = 4096;
/// A file with a line longer than this many bytes wraps, whatever the
/// `soft_wrap` setting: wrapped, only the rows in view are laid out.
const WRAP_LINE: usize = 64 * 1024;
/// Larger files are shown a page at a time ([`pages`]): held whole, one of
/// 256 MB takes about two seconds and 1.5 GB of memory; one of 5 GB, half a
/// minute and 30 GB.
const MAX_FILE: u64 = 256 * 1024 * 1024;

pub struct EditorTab {
    pub id: u64,
    /// The side of a split editor the tab is on: 0, or 1 for the second.
    pub group: u8,
    pub path: PathBuf,
    pub state: Entity<EditorState>,
    pub language: Option<Arc<LanguageDef>>,
    pub dirty: bool,
    /// Modified on disk while it has unsaved changes here.
    pub conflict: bool,
    pub deleted: bool,
    pub crlf: bool,
    /// How the text is stored in the file.
    pub encoding: encoding::FileEncoding,
    /// The language was chosen for this file, not taken from its name.
    pub language_chosen: bool,
    /// The breakpoint marks, which go by the file's path.
    gutter: Rc<crate::debugger::GutterMarks>,
    pub hard_tabs: bool,
    /// The coding standard for this file (indentation, formatter, ...).
    pub style: Style,
    pub read_only: bool,
    /// Incremented on every change; LSP documents use it as their version.
    pub version: i32,
    mtime: Option<SystemTime>,
    suppress_change: bool,
    /// The text the last save wrote, hashed: an edit made before that save
    /// but heard of after it (its event comes later) leaves the tab saved.
    saved_hash: Option<u64>,
    /// Edits of the change being reported, from `InputEditsEvent`, which
    /// arrives just before `InputEvent::Change`.
    pending_edits: Vec<(InputEdit, Rope)>,
    /// A snippet being filled in: Tab goes to its next stop.
    snippet: Option<crate::snippet::Session>,
    /// Rendered Markdown for Markdown files, the picture for SVG and image files.
    preview: Option<Preview>,
    /// The text version the preview shows: behind `version` after edits
    /// until the preview is next refreshed.
    preview_version: i32,
    /// Waits for typing to pause before the preview is refreshed.
    preview_task: Option<Task<()>>,
    pub layout: PreviewLayout,
    /// An image file: shown, not edited. Its text is empty and it is read-only.
    pub image_only: bool,
    /// Colors over the text: in PHP the namespaces of imported names written
    /// in full, in grey; in CSV each column's.
    hints: Option<TextDecorationCollection>,
    hints_task: Task<()>,
    /// What the find bar found, marked in the text.
    find_marks: RangeDecorationCollection,
    /// The file as committed, to mark what changed since.
    base: Option<Arc<str>>,
    /// The lines changed since the last commit, in the gutter.
    changes: gpui_kit::component::input::GutterDecorationCollection,
    changes_task: Task<()>,
    /// The bracket matching the one at the caret, and the other places its
    /// word is written.
    caret_marks: RangeDecorationCollection,
    /// The caret, selection and text version the marks were last made for.
    marks_key: Option<(usize, std::ops::Range<usize>, i32)>,
    marks_task: Task<()>,
    /// More than one caret may be in the text.
    multi: bool,
    /// What Select Next Occurrence selected so far.
    occurrences: Option<select::Occurrences>,
    /// The rows a .sql file's statements gave, under its text.
    results: Option<(Entity<crate::query_results::ResultsView>, Subscription)>,
    /// Parameter Info, while the caret is in a call.
    pub signature: Option<Rc<crate::signature::Signature>>,
    /// Where the caret was when Parameter Info was last asked for.
    pub signature_cursor: Option<usize>,
    /// Where the caret was when last looked at: from there a jump is told
    /// from a step, and the place before a jump kept for Navigate Back.
    last_caret: Position,
    /// The selection last reported with [`EditorPaneEvent::SelectionChanged`].
    last_selection: std::ops::Range<usize>,
    /// Long lines wrap: as the setting says, or as toggled for this tab.
    pub soft_wrap: bool,
    /// Too large for wrapping, folding and highlighting.
    large: bool,
    /// Lines over [`LONG_LINE`] are shown broken into rows: the text is not
    /// the file's (the tab is read-only).
    broken_lines: bool,
    /// A line over [`WRAP_LINE`]: the tab wraps, and cannot be unwrapped.
    long_lines: bool,
    /// The part of the file shown, for a file over [`MAX_FILE`]: the text is
    /// that page's (the tab is read-only).
    page: Option<Page>,
    _subscriptions: Vec<Subscription>,
}

/// A file's problems, as its language server reported them: for the status bar.
#[derive(Default)]
pub struct Problems {
    pub errors: usize,
    pub warnings: usize,
    /// The first line of the problem the caret is in, an error before a warning.
    pub at_caret: Option<String>,
}

impl EditorTab {
    pub fn problems(&self, cx: &App) -> Problems {
        let state = self.state.read(cx);
        let mut problems = Problems::default();
        let Some(set) = state.diagnostics() else {
            return problems;
        };
        let cursor = state.cursor();
        let mut at_caret: Option<(bool, SharedString)> = None;
        for entry in set.iter() {
            let error = match entry.severity {
                DiagnosticSeverity::Error => true,
                DiagnosticSeverity::Warning => false,
                _ => continue,
            };
            if error {
                problems.errors += 1;
            } else {
                problems.warnings += 1;
            }
            // The end counts: the caret after a problem's last character is in it.
            if entry.range.start <= cursor
                && cursor <= entry.range.end
                && at_caret.as_ref().is_none_or(|(worse, _)| error && !*worse)
            {
                at_caret = Some((error, entry.message.clone()));
            }
        }
        problems.at_caret =
            at_caret.map(|(_, message)| message.lines().next().unwrap_or_default().to_string());
        problems
    }
}

/// A place the caret was: Navigate Back returns to it.
#[derive(Clone, Debug, PartialEq)]
struct Place {
    path: PathBuf,
    position: Position,
}

impl Place {
    fn same_line(&self, other: &Place) -> bool {
        self.path == other.path && self.position.line == other.position.line
    }
}

/// Places kept for Navigate Back and Forward, and closed tabs for Reopen.
const HISTORY: usize = 50;
/// The caret moving further than this in one step is a jump: where it was is
/// a place to go back to. Steps and short moves are not.
const JUMP_LINES: u32 = 10;
/// How long typing pauses before the preview shows the text: parsing and
/// laying out a long Markdown file, a table or an SVG on every key is not
/// needed for what the eye can follow.
const PREVIEW_DELAY: Duration = Duration::from_millis(150);

enum Preview {
    Markdown(Entity<TextViewState>),
    Image(Entity<image_view::ImageView>),
    Table(Entity<crate::csv_view::CsvView>),
}

/// How a Markdown or SVG tab is shown, chosen with the three buttons at the
/// top right of the editor.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PreviewLayout {
    Editor,
    #[default]
    Split,
    Preview,
}

/// The edits behind one change, each with the text right after it.
pub type Edits = Rc<Vec<(InputEdit, Rope)>>;

impl EditorTab {
    pub fn text(&self, cx: &App) -> String {
        self.state.read(cx).value().to_string()
    }

    /// Whether the preview is beside or instead of the editor, if the tab
    /// is shown at all.
    fn preview_in_layout(&self) -> bool {
        self.preview.is_some() && (self.image_only || self.layout != PreviewLayout::Editor)
    }

    /// Shows the tab's text in its preview (Markdown, SVG, table).
    fn refresh_preview(&mut self, cx: &mut App) {
        self.preview_version = self.version;
        self.preview_task = None;
        match &self.preview {
            Some(Preview::Markdown(preview)) => {
                let text = self.state.read(cx).value().clone();
                preview.update(cx, |preview, cx| preview.set_text(&text, cx));
            }
            Some(Preview::Image(view)) => {
                let text = self.text(cx);
                view.update(cx, |view, cx| view.set_svg_text(&text, cx));
            }
            Some(Preview::Table(view)) => {
                let text = self.text(cx);
                view.update(cx, |view, cx| view.set_text(&text, cx));
            }
            None => {}
        }
    }

    pub fn file_name(&self) -> String {
        self.path
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_default()
    }

    /// Too large for highlighting, folding and an outline.
    pub fn is_large(&self) -> bool {
        self.large
    }
}

/// Why a file was saved.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SaveKind {
    /// Save or Save All.
    Explicit,
    /// Leaving the window, going to the terminal, before a task or a git
    /// operation.
    Auto,
    /// Typing stopped for `autosave_delay` seconds.
    Idle,
}

/// What became of a save.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SaveOutcome {
    Saved,
    /// Not written: the file changed or was deleted on disk while it had
    /// edits here. Its banner asks what to do.
    Conflict,
    /// Not written: the tab is read-only, its text cannot be written in its
    /// encoding, or the write failed.
    Failed,
}

impl SaveOutcome {
    pub fn saved(self) -> bool {
        self == Self::Saved
    }
}

pub enum EditorPaneEvent {
    ActiveChanged,
    Opened(u64),
    Changed(u64, Edits),
    Saved(u64, SaveKind),
    Closed(PathBuf),
    RevealInProject(PathBuf),
    /// A breakpoint was set or removed in the gutter.
    BreakpointsChanged(PathBuf),
    /// Save was pressed in a file whose code style reformats on save.
    FormatAndSave(u64),
    /// Save was pressed in a file that has no place yet: it needs a name.
    SaveAs(u64),
    /// The caret moved while Parameter Info is shown: it needs asking again.
    CaretMoved(u64),
    /// The caret or the selection moved (for Claude Code, which follows it).
    SelectionChanged,
    /// Resolve Conflicts was pressed in a conflicted file's banner.
    ResolveConflicts(PathBuf),
    /// Mark Resolved (git add) was pressed in a conflicted file's banner.
    MarkResolved(PathBuf),
}

pub struct EditorPane {
    /// The project, for its code style files.
    root: PathBuf,
    tabs: Vec<EditorTab>,
    active: usize,
    next_id: u64,
    /// Most recently used first.
    recent: Vec<PathBuf>,
    focus_handle: FocusHandle,
    /// The pending save after typing stops; replaced on every edit.
    idle_save: Option<Task<()>>,
    /// Files changed since the last commit, for the tab names' colors.
    git_states: std::collections::HashMap<PathBuf, crate::git::FileState>,
    /// "GitHub", "GitLab" or "Gitea": the right-click menu links there.
    remote_host: Option<&'static str>,
    /// The commit HEAD was at when last told; None before that.
    git_head: Option<Option<String>>,
    /// Places the caret jumped from, the latest last, for Navigate Back.
    back: Vec<Place>,
    /// Places Navigate Back left, for Navigate Forward.
    forward: Vec<Place>,
    /// Navigate Back or Forward is moving: that move is not a place itself.
    navigating: bool,
    /// Files of closed tabs, the last closed last, for Reopen Closed Tab.
    closed: Vec<PathBuf>,
    /// The line last copied or cut with nothing selected. Pasting that text
    /// puts it above the caret's line instead of into it.
    line_copy: Option<String>,
    /// The `soft_wrap` setting the tabs follow: a tab toggled by hand keeps
    /// its own way until this changes.
    soft_wrap_setting: String,
    /// Where the caret and the view were in files closed since, the most
    /// recent first: they open there again.
    places: Vec<FilePlace>,
    /// A split editor: `Horizontal` for two groups side by side, `Vertical`
    /// for one above the other.
    split: Option<Axis>,
    /// The tab each group shows, by id. The active tab is its group's.
    shown: [Option<u64>; 2],
    /// The selections Expand Selection made, to shrink back through.
    expand: Option<select::ExpandStack>,
    /// The find bar, while it is open.
    find: Option<find::FindBar>,
    /// What was looked for last, and how: for F3, and for the bar when it
    /// opens again.
    last_find: Option<(String, crate::search::FindOptions)>,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<EditorPaneEvent> for EditorPane {}

impl Focusable for EditorPane {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        match self.tabs.get(self.active) {
            Some(tab) => tab.state.focus_handle(cx),
            None => self.focus_handle.clone(),
        }
    }
}

impl EditorPane {
    pub fn new(root: PathBuf, cx: &mut Context<Self>) -> Self {
        Self {
            root,
            tabs: Vec::new(),
            active: 0,
            next_id: 1,
            git_head: None,
            recent: Vec::new(),
            focus_handle: cx.focus_handle(),
            idle_save: None,
            git_states: Default::default(),
            remote_host: None,
            back: Vec::new(),
            forward: Vec::new(),
            navigating: false,
            closed: Vec::new(),
            line_copy: None,
            soft_wrap_setting: Settings::global(cx).soft_wrap.clone(),
            places: Vec::new(),
            split: None,
            shown: [None, None],
            expand: None,
            find: None,
            last_find: None,
            _subscriptions: Vec::new(),
        }
    }

    pub fn tabs(&self) -> &[EditorTab] {
        &self.tabs
    }

    pub fn tab(&self, id: u64) -> Option<&EditorTab> {
        self.tabs.iter().find(|t| t.id == id)
    }

    /// A hash of the text of tab `id`, to tell later whether it was edited.
    pub fn text_hash_of(&self, id: u64, cx: &App) -> Option<u64> {
        self.tab(id).map(|tab| text_hash(&tab.text(cx)))
    }

    pub fn active_tab(&self) -> Option<&EditorTab> {
        self.tabs.get(self.active)
    }

    pub fn active_path(&self) -> Option<&Path> {
        self.active_tab().map(|t| t.path.as_path())
    }

    /// Shows rows under the text of the tab of `path`, replacing the ones
    /// there; false when no tab has it open.
    pub fn show_results(
        &mut self,
        path: &Path,
        results: &crate::query_results::Results,
        dir: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let path = dunce::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
        let Some(tab) = self.tabs.iter_mut().find(|t| t.path == path) else {
            return false;
        };
        match &tab.results {
            Some((view, _)) => view.update(cx, |view, cx| view.set(results, window, cx)),
            None => {
                let view =
                    cx.new(|cx| crate::query_results::ResultsView::new(results, dir, window, cx));
                let id = tab.id;
                let subscription = cx.subscribe(
                    &view,
                    move |this, _, _: &crate::query_results::CloseResults, cx| {
                        if let Some(tab) = this.tabs.iter_mut().find(|t| t.id == id) {
                            tab.results = None;
                        }
                        cx.notify();
                    },
                );
                tab.results = Some((view, subscription));
            }
        }
        cx.notify();
        true
    }

    pub fn open_paths(&self) -> Vec<PathBuf> {
        self.tabs.iter().map(|t| t.path.clone()).collect()
    }

    /// The places files were left at, from the last session.
    pub fn set_places(&mut self, places: Vec<FilePlace>) {
        self.places = places;
    }

    /// Where the caret and the view are in the open files, then where they
    /// were in files closed: for the session.
    pub fn places(&self, cx: &App) -> Vec<FilePlace> {
        let mut places: Vec<FilePlace> = self
            .tabs
            .iter()
            .filter_map(|tab| Self::place_of(tab, cx))
            .collect();
        for place in &self.places {
            if places.len() >= crate::settings::PLACES {
                break;
            }
            if !places.iter().any(|open| open.path == place.path) {
                places.push(place.clone());
            }
        }
        places
    }

    fn place_of(tab: &EditorTab, cx: &App) -> Option<FilePlace> {
        if tab.image_only {
            return None;
        }
        let state = tab.state.read(cx);
        let position = state.cursor_position();
        Some(FilePlace {
            path: tab.path.clone(),
            line: position.line,
            column: position.character,
            scroll: f32::from(state.scroll_offset().y),
        })
    }

    pub fn recent_files(&self) -> &[PathBuf] {
        &self.recent
    }

    fn touch_recent(&mut self, path: &Path) {
        self.recent.retain(|p| p != path);
        self.recent.insert(0, path.to_path_buf());
        self.recent.truncate(50);
    }

    fn current_place(&self, cx: &App) -> Option<Place> {
        let tab = self.tabs.get(self.active)?;
        Some(Place {
            path: tab.path.clone(),
            position: tab.state.read(cx).cursor_position(),
        })
    }

    /// Keeps `place` for Navigate Back, unless the list ends on its line.
    fn remember(&mut self, place: Place) {
        if self.navigating || self.back.last().is_some_and(|last| last.same_line(&place)) {
            return;
        }
        self.back.push(place);
        if self.back.len() > HISTORY {
            self.back.remove(0);
        }
        self.forward.clear();
    }

    /// Forgets the places gone through: after the session's files reopened,
    /// which is not the user's going from one to the next.
    pub fn clear_history(&mut self) {
        self.back.clear();
        self.forward.clear();
    }

    /// Navigate Back (Ctrl+Alt+Left) and Forward: to the place before the
    /// last jump, in this file or another, and back again.
    pub fn navigate(&mut self, back: bool, window: &mut Window, cx: &mut Context<Self>) {
        let here = self.current_place(cx);
        loop {
            let list = if back {
                &mut self.back
            } else {
                &mut self.forward
            };
            let Some(place) = list.pop() else {
                return;
            };
            // Not to where the caret is anyway, nor to a file that is gone.
            if here.as_ref().is_some_and(|here| here.same_line(&place))
                || !(place.path.exists() || self.tabs.iter().any(|t| t.path == place.path))
            {
                continue;
            }
            if let Some(here) = here {
                let other = if back {
                    &mut self.forward
                } else {
                    &mut self.back
                };
                other.push(here);
            }
            self.navigating = true;
            self.open_at(
                &place.path,
                place.position.line,
                place.position.character,
                window,
                cx,
            );
            self.navigating = false;
            return;
        }
    }

    /// Switches to tab `ix` as the user's own move, one Navigate Back
    /// returns from.
    fn switch_to(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        if ix != self.active
            && let Some(place) = self.current_place(cx)
        {
            self.remember(place);
        }
        self.set_active(ix, window, cx);
    }

    fn set_active(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        if ix >= self.tabs.len() {
            return;
        }
        self.active = ix;
        self.shown[self.tabs[ix].group as usize] = Some(self.tabs[ix].id);
        let path = self.tabs[ix].path.clone();
        self.touch_recent(&path);
        match &self.tabs[ix].preview {
            Some(Preview::Image(view)) if self.tabs[ix].image_only => {
                view.read(cx).focus_handle().clone().focus(window, cx)
            }
            _ => self.tabs[ix].state.focus_handle(cx).focus(window, cx),
        }
        self.refresh_find(false, cx);
        cx.emit(EditorPaneEvent::ActiveChanged);
        cx.notify();
    }

    /// Opens `path`, or switches to it when it is already open.
    pub fn open(
        &mut self,
        path: &Path,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<u64> {
        self.open_tab(path, true, window, cx)
    }

    /// Opens `path` in a tab, or goes to its tab. With `restore`, a file
    /// opened anew shows the place it was left at; a caller that goes to a
    /// place of its own in the file passes false.
    fn open_tab(
        &mut self,
        path: &Path,
        restore: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<u64> {
        let path = dunce::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
        // Going to another file: Navigate Back returns to this place.
        if self.active_path() != Some(path.as_path())
            && let Some(place) = self.current_place(cx)
        {
            self.remember(place);
        }
        if let Some(ix) = self.tabs.iter().position(|t| t.path == path) {
            self.set_active(ix, window, cx);
            return Some(self.tabs[ix].id);
        }

        let image_only = image_view::raster_format(&path).is_some();
        let loaded = match if image_only {
            image_file(&path)
        } else {
            load_file(&path, Reading::detect(None, cx))
        } {
            Ok(loaded) => loaded,
            Err(err) => {
                window.push_notification(err, cx);
                return None;
            }
        };

        let language = if image_only {
            None
        } else {
            Languages::global(cx).for_path(&path)
        };
        let settings = Settings::global(cx);
        let style =
            code_style::resolve(&path, &self.root, language.as_deref(), &settings.code_style);
        let hard_tabs = style
            .hard_tabs
            .unwrap_or_else(|| indented_with_tabs(&loaded.text));
        let tab_size = TabSize {
            tab_size: style.indent_size.unwrap_or(settings.tab_size),
            hard_tabs,
        };
        let grammar = if loaded.large {
            "text".to_string()
        } else {
            language
                .as_ref()
                .map_or("text".to_string(), |l| l.grammar().to_string())
        };
        let show_whitespace = settings.show_whitespace;
        let soft_wrap = !loaded.large
            && (loaded.long_lines || wraps(&settings.soft_wrap, &path, language.as_deref()));
        let text = loaded.text;
        let table = crate::csv_view::is_table(&path) && !image_only;
        let hinted = !loaded.large && (table || language.as_ref().is_some_and(|l| l.id == "php"));
        let mut hints = None;
        let mut find_marks = None;
        let mut caret_marks = None;
        let mut changes = None;
        let gutter = crate::debugger::GutterMarks::new(path.clone());
        let state = cx.new(|cx| {
            let mut state = EditorState::new(window, cx)
                .language(grammar)
                .line_number(true)
                .indent_guides(true)
                .folding(!loaded.large)
                .soft_wrap(soft_wrap)
                .tab_size(tab_size)
                // Find and Replace are the pane's own bar: the widget's has
                // no whole words and no regular expressions.
                .searchable(false)
                .default_value(text);
            find_marks = Some(state.create_range_decorations_collection(Vec::new(), cx));
            // Made at once, also empty: the strip is there from the start and
            // the text does not move when the first marks come.
            changes = Some(state.create_gutter_decorations_collection(Vec::new(), cx));
            caret_marks = Some(state.create_range_decorations_collection(Vec::new(), cx));
            state.set_show_whitespaces(show_whitespace, window, cx);
            let _ = state.create_line_decorations_collection(gutter.clone(), cx);
            // Completions show marked what of them is typed.
            state
                .lsp_mut()
                .set_completion_highlighter(Rc::new(|typed, item| {
                    crate::matching::marks(typed, &item.label)
                }));
            // Until a language server takes over: the file's own words.
            if !loaded.large {
                let prose = language
                    .as_ref()
                    .is_none_or(|l| matches!(l.id.as_str(), "markdown" | "text"));
                state.lsp_mut().completion_provider = Some(Rc::new(crate::words::WordProvider {
                    typing: !prose,
                    comment: language.as_ref().and_then(|l| l.line_comment.clone()),
                }));
            }
            if loaded.read_only {
                state.set_readonly(true, cx);
            }
            if hinted {
                hints = Some(state.create_decorations_collection(Vec::new(), cx));
            }
            state
        });

        let id = self.next_id;
        self.next_id += 1;
        let subscription = cx.subscribe_in(
            &state,
            window,
            move |this, _, event: &InputEvent, window, cx| match event {
                InputEvent::Change => {
                    let mut edited = false;
                    if let Some(tab) = this.tabs.iter_mut().find(|t| t.id == id) {
                        tab.version += 1;
                        if tab.suppress_change {
                            tab.suppress_change = false;
                        } else if tab
                            .saved_hash
                            .is_some_and(|saved| saved == text_hash(&tab.text(cx)))
                        {
                            // Written already: the save rules' edit, or
                            // Mark Resolved's, which a save followed at once.
                        } else {
                            tab.saved_hash = None;
                            tab.dirty = true;
                            edited = true;
                        }
                        let edits = Rc::new(std::mem::take(&mut tab.pending_edits));
                        cx.emit(EditorPaneEvent::Changed(id, edits));
                        cx.notify();
                        this.refresh_hints(id, cx);
                        this.refresh_changes(id, cx);
                        this.schedule_preview(id, cx);
                    }
                    if this.find.is_some() && this.tabs.get(this.active).is_some_and(|t| t.id == id)
                    {
                        this.refresh_find(false, cx);
                    }
                    if edited {
                        this.schedule_idle_save(window, cx);
                    }
                }
                InputEvent::Blur => {
                    if let Some(tab) = this.tabs.iter_mut().find(|t| t.id == id)
                        && tab.signature.take().is_some()
                    {
                        tab.signature_cursor = None;
                        cx.notify();
                    }
                }
                InputEvent::Focus => {
                    if let Some(ix) = this.tabs.iter().position(|t| t.id == id)
                        && this.active != ix
                    {
                        this.active = ix;
                        this.shown[this.tabs[ix].group as usize] = Some(id);
                        this.refresh_find(false, cx);
                        cx.emit(EditorPaneEvent::ActiveChanged);
                        cx.notify();
                    }
                }
                _ => {}
            },
        );
        let edits_subscription =
            cx.subscribe(&state, move |this, _, event: &InputEditsEvent, cx| {
                if let Some(tab) = this.tabs.iter_mut().find(|t| t.id == id) {
                    tab.pending_edits.extend(event.edits().iter().cloned());
                    if let Some(session) = tab.snippet.as_mut() {
                        let kept = event.edits().iter().all(|(edit, _)| {
                            session.on_edit(edit.start_byte, edit.old_end_byte, edit.new_end_byte)
                        });
                        if !kept {
                            tab.snippet = None;
                        }
                    }
                    let path = tab.path.clone();
                    for (edit, _) in event.edits() {
                        crate::debugger::shift_breakpoints(&path, edit, cx);
                    }
                }
            });

        // Parameter Info follows the caret, and a jump of the caret leaves a
        // place for Navigate Back.
        let caret_subscription = cx.observe(&state, move |this, state, cx| {
            let (cursor, position, selection) = {
                let state = state.read(cx);
                (
                    state.cursor(),
                    caret_position(state),
                    state.selected_range(),
                )
            };
            let Some(tab) = this.tabs.iter_mut().find(|t| t.id == id) else {
                return;
            };
            if tab.last_selection != selection {
                tab.last_selection = selection;
                cx.emit(EditorPaneEvent::SelectionChanged);
            }
            let last = std::mem::replace(&mut tab.last_caret, position);
            let jumped_from = (last.line.abs_diff(position.line) > JUMP_LINES).then(|| Place {
                path: tab.path.clone(),
                position: last,
            });
            if tab.signature.is_some() && tab.signature_cursor != Some(cursor) {
                tab.signature_cursor = Some(cursor);
                cx.emit(EditorPaneEvent::CaretMoved(id));
            }
            if let Some(place) = jumped_from {
                this.remember(place);
            }
            this.refresh_caret_marks(id, cx);
            this.find_caret_moved(id, cx);
        });

        let mut subscriptions = vec![subscription, edits_subscription, caret_subscription];
        let preview = if image_only || image_view::is_svg(&path) {
            Some(Preview::Image(
                cx.new(|cx| image_view::ImageView::new(&path, cx)),
            ))
        } else if table {
            let text = state.read(cx).value().to_string();
            let view = cx.new(|cx| crate::csv_view::CsvView::new(&path, &text, window, cx));
            subscriptions.push(cx.subscribe(
                &view,
                move |this, _, _: &crate::csv_view::DelimiterChanged, cx| {
                    this.refresh_hints(id, cx)
                },
            ));
            Some(Preview::Table(view))
        } else {
            language.as_ref().filter(|l| l.id == "markdown").map(|_| {
                let text = state.read(cx).value().clone();
                Preview::Markdown(cx.new(|cx| {
                    TextViewState::markdown(&text, cx)
                        .scrollable(true)
                        .selectable(true)
                }))
            })
        };

        let insert_at = (self.active + 1).min(self.tabs.len());
        let group = self.active_group();
        self.tabs.insert(
            insert_at,
            EditorTab {
                id,
                group,
                path: path.clone(),
                state,
                language,
                dirty: false,
                conflict: false,
                deleted: false,
                crlf: loaded.crlf,
                encoding: loaded.encoding,
                language_chosen: false,
                gutter,
                hard_tabs,
                style,
                read_only: loaded.read_only,
                version: 1,
                mtime: loaded.mtime,
                suppress_change: false,
                saved_hash: None,
                pending_edits: Vec::new(),
                snippet: None,
                preview,
                preview_version: 1,
                preview_task: None,
                layout: if image_only || table {
                    PreviewLayout::Preview
                } else {
                    PreviewLayout::default()
                },
                image_only,
                hints,
                hints_task: Task::ready(()),
                find_marks: find_marks.expect("made with the state"),
                base: None,
                changes: changes.expect("made with the state"),
                changes_task: Task::ready(()),
                caret_marks: caret_marks.expect("made with the state"),
                marks_key: None,
                marks_task: Task::ready(()),
                multi: false,
                occurrences: None,
                results: None,
                signature: None,
                signature_cursor: None,
                last_caret: Position::new(0, 0),
                last_selection: 0..0,
                soft_wrap,
                large: loaded.large,
                broken_lines: loaded.broken_lines,
                long_lines: loaded.long_lines,
                page: loaded.page,
                _subscriptions: subscriptions,
            },
        );
        let left_at = self
            .places
            .iter()
            .find(|place| place.path == path)
            // A page's lines are not the file's.
            .filter(|_| restore && !image_only && self.tabs[insert_at].page.is_none())
            .cloned();
        if let Some(place) = left_at {
            let tab = &mut self.tabs[insert_at];
            // Not `set_cursor_position`: that would also take the keyboard.
            tab.last_caret = tab.state.update(cx, |state, cx| {
                place_caret(state, Position::new(place.line, place.column), cx);
                state.set_scroll_offset(point(px(0.), px(place.scroll.min(0.))), cx);
                state.cursor_position()
            });
        }
        self.refresh_hints(id, cx);
        cx.emit(EditorPaneEvent::Opened(id));
        self.set_active(insert_at, window, cx);
        self.load_base(id, cx);
        Some(id)
    }

    /// Shows Parameter Info for the tab (`None` closes it), as asked for with
    /// the caret at `cursor`; an answer for a caret since moved is dropped.
    pub fn set_signature(
        &mut self,
        id: u64,
        cursor: usize,
        signature: Option<crate::signature::Signature>,
        cx: &mut Context<Self>,
    ) {
        let Some(tab) = self.tabs.iter_mut().find(|t| t.id == id) else {
            return;
        };
        if tab.state.read(cx).cursor() != cursor {
            return;
        }
        let signature = signature.map(Rc::new);
        if tab.signature != signature {
            tab.signature = signature;
            cx.notify();
        }
        tab.signature_cursor = tab.signature.as_ref().map(|_| cursor);
    }

    /// Notes that Parameter Info is being asked for at `cursor`; false if it
    /// already was.
    pub fn signature_requested(&mut self, id: u64, cursor: usize) -> bool {
        let Some(tab) = self.tabs.iter_mut().find(|t| t.id == id) else {
            return false;
        };
        let new = tab.signature_cursor != Some(cursor) || tab.signature.is_none();
        tab.signature_cursor = Some(cursor);
        new
    }

    fn on_hide_parameter_info(
        &mut self,
        _: &HideParameterInfo,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match self.tabs.get_mut(self.active) {
            Some(tab) if tab.signature.is_some() => {
                tab.signature = None;
                tab.signature_cursor = None;
                cx.notify();
            }
            // Escape in the text closes the find bar.
            _ if self.find.is_some() => {
                self.close_find(window, cx);
            }
            _ => cx.propagate(),
        }
    }

    /// Colors over the text, after a pause in typing: in PHP the namespace of
    /// names written in full though imported, in grey (as PhpStorm shows
    /// them); in CSV each column in its own color.
    fn refresh_hints(&mut self, id: u64, cx: &mut Context<Self>) {
        let Some(tab) = self
            .tabs
            .iter_mut()
            .find(|t| t.id == id && t.hints.is_some())
        else {
            return;
        };
        let (text, version) = (tab.state.read(cx).value().to_string(), tab.version);
        let delimiter = match &tab.preview {
            Some(Preview::Table(view)) => Some(view.read(cx).delimiter()),
            _ => None,
        };
        let theme = cx.theme();
        let grey = theme.muted_foreground;
        let palette = [
            theme.blue,
            theme.green,
            theme.magenta,
            theme.cyan,
            theme.yellow,
            theme.red,
        ];
        tab.hints_task = cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(150))
                .await;
            let decorations = cx
                .background_spawn(async move {
                    let style = |color| HighlightStyle {
                        color: Some(color),
                        ..Default::default()
                    };
                    match delimiter {
                        Some(delimiter) => {
                            crate::csv_view::column_ranges(&text, delimiter, 2 * 1024 * 1024)
                                .into_iter()
                                .map(|(range, col)| {
                                    TextDecoration::new(range, style(palette[col % palette.len()]))
                                })
                                .collect::<Vec<_>>()
                        }
                        None => crate::php_imports::redundant_qualifiers(&text)
                            .into_iter()
                            .map(|r| TextDecoration::new(r, style(grey)))
                            .collect(),
                    }
                })
                .await;
            this.update(cx, |this, cx| {
                let Some(collection) = this
                    .tabs
                    .iter()
                    .find(|t| t.id == id && t.version == version)
                    .and_then(|t| t.hints.clone())
                else {
                    return;
                };
                collection.set(decorations, cx);
            })
            .ok();
        });
    }

    /// Opens `path` and puts the cursor at a 0-based line and column.
    pub fn open_at(
        &mut self,
        path: &Path,
        line: u32,
        column: u32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let before = self.current_place(cx);
        if self.open_tab(path, false, window, cx).is_none() {
            return;
        }
        let Some(tab) = self.tabs.get_mut(self.active) else {
            return;
        };
        let position = tab.state.update(cx, |state, cx| {
            let last = state.text().lines_len().saturating_sub(1) as u32;
            state.set_cursor_position(Position::new(line.min(last), column), window, cx);
            state.cursor_position()
        });
        // Here, so that the caret's observer does not take the move for a jump
        // inside this file: the place to go back to is the one before `open`.
        tab.last_caret = position;
        let here = Place {
            path: tab.path.clone(),
            position,
        };
        if let Some(before) = before.filter(|before| !before.same_line(&here)) {
            self.remember(before);
        }
    }

    pub fn save_active(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(ix) = (self.active < self.tabs.len()).then_some(self.active) {
            self.save_tab(ix, SaveKind::Explicit, window, cx);
        }
    }

    /// Saves the tab of `path`: whether it saved, None when it is not open.
    pub fn save_path(
        &mut self,
        path: &Path,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<bool> {
        let ix = self.tabs.iter().position(|tab| tab.path == path)?;
        let tab = &self.tabs[ix];
        if tab.conflict || tab.deleted || tab.image_only {
            return Some(false);
        }
        Some(self.save_tab(ix, SaveKind::Explicit, window, cx).saved())
    }

    /// Applies the settings an open editor can change in place.
    pub fn apply_settings(
        &mut self,
        settings: &Settings,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let rewrap = self.soft_wrap_setting != settings.soft_wrap;
        self.soft_wrap_setting.clone_from(&settings.soft_wrap);
        for tab in &mut self.tabs {
            let wrap = !tab.large
                && (tab.long_lines
                    || wraps(&settings.soft_wrap, &tab.path, tab.language.as_deref()));
            let changed = rewrap && std::mem::replace(&mut tab.soft_wrap, wrap) != wrap;
            tab.state.update(cx, |state, cx| {
                state.set_show_whitespaces(settings.show_whitespace, window, cx);
                if changed {
                    state.set_soft_wrap(wrap, window, cx);
                }
            });
        }
        self.refresh_styles(settings, cx);
        self.recolor_changes(cx);
    }

    /// Gives open files the language their path now maps to, after the file
    /// associations changed. Returns the ids of the tabs that changed.
    pub fn update_languages(&mut self, cx: &mut Context<Self>) -> Vec<u64> {
        let mut changed = Vec::new();
        for tab in &mut self.tabs {
            if tab.language_chosen {
                continue;
            }
            let language = Languages::global(cx).for_path(&tab.path);
            if language.as_ref().map(|l| &l.id) == tab.language.as_ref().map(|l| &l.id) {
                continue;
            }
            let grammar = language
                .as_ref()
                .map_or("text".to_string(), |l| l.grammar().to_string());
            tab.state
                .update(cx, |state, cx| state.set_highlighter(grammar, cx));
            tab.language = language;
            changed.push(tab.id);
        }
        if !changed.is_empty() {
            cx.notify();
        }
        changed
    }

    /// Reads the code style of every open file again, after a style file or
    /// the settings changed.
    pub fn refresh_styles(&mut self, settings: &Settings, cx: &mut Context<Self>) {
        for tab in &mut self.tabs {
            let style = code_style::resolve(
                &tab.path,
                &self.root,
                tab.language.as_deref(),
                &settings.code_style,
            );
            if let Some(hard_tabs) = style.hard_tabs {
                tab.hard_tabs = hard_tabs;
            }
            let tab_size = TabSize {
                tab_size: style.indent_size.unwrap_or(settings.tab_size),
                hard_tabs: tab.hard_tabs,
            };
            tab.state
                .update(cx, |state, cx| state.set_tab_size(tab_size, cx));
            tab.style = style;
        }
        cx.notify();
    }

    /// One level of indentation for the tab, as text.
    fn indent_unit(tab: &EditorTab, cx: &App) -> String {
        if tab.hard_tabs {
            "\t".into()
        } else {
            " ".repeat(
                tab.style
                    .indent_size
                    .unwrap_or(Settings::global(cx).tab_size)
                    .max(1),
            )
        }
    }

    /// Trims trailing whitespace and adds the final newline, when the code
    /// style asks for it. The line with the cursor keeps its spaces, so
    /// saving while typing does not eat them.
    fn apply_save_rules(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        let tab = &self.tabs[ix];
        let state = tab.state.read(cx);
        let cursor_line = state.cursor_position().line as usize;
        let text = state.value().to_string();
        if let Some(new_text) = code_style::on_save(&text, &tab.style, Some(cursor_line)) {
            self.replace_all(ix, &new_text, false, window, cx);
        }
    }

    /// Replaces a tab's text with `new_text` as one undoable edit over the
    /// part that differs, keeping the cursor on its line. `saved`: the new
    /// text is what is on disk.
    fn replace_all(
        &mut self,
        ix: usize,
        new_text: &str,
        saved: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let tab = &mut self.tabs[ix];
        let old = tab.text(cx);
        if old == new_text {
            return;
        }
        let prefix = old
            .bytes()
            .zip(new_text.bytes())
            .take_while(|(a, b)| a == b)
            .count();
        let prefix = (0..=prefix)
            .rev()
            .find(|&i| old.is_char_boundary(i) && new_text.is_char_boundary(i))
            .unwrap_or(0);
        let max_suffix = old.len().min(new_text.len()) - prefix;
        let suffix = old
            .bytes()
            .rev()
            .zip(new_text.bytes().rev())
            .take(max_suffix)
            .take_while(|(a, b)| a == b)
            .count();
        let suffix = (0..=suffix)
            .rev()
            .find(|&n| {
                old.is_char_boundary(old.len() - n) && new_text.is_char_boundary(new_text.len() - n)
            })
            .unwrap_or(0);
        let range = prefix..old.len() - suffix;
        let replacement = new_text[prefix..new_text.len() - suffix].to_string();
        if saved {
            tab.suppress_change = true;
        }
        tab.state.update(cx, |state, cx| {
            let cursor = state.cursor_position();
            let scroll = state.scroll_offset();
            state.set_selected_range(range, cx);
            state.replace(replacement, window, cx);
            let line = cursor
                .line
                .min(state.text().lines_len().saturating_sub(1) as u32);
            // The caret alone: the tab may be in the background, or in the
            // other group, and must not take the keyboard.
            place_caret(state, Position::new(line, cursor.character), cx);
            state.set_scroll_offset(scroll, cx);
        });
        if saved {
            tab.dirty = false;
            tab.mtime = std::fs::metadata(&tab.path).and_then(|m| m.modified()).ok();
        }
        cx.notify();
    }

    /// A tool rewrote the file (a formatter): take its text as an undoable
    /// edit rather than a reload.
    pub fn adopt_disk_text(&mut self, path: &Path, window: &mut Window, cx: &mut Context<Self>) {
        let Some(ix) = self.tabs.iter().position(|t| t.path == path) else {
            return;
        };
        let reading = Reading::detect(Some(&self.tabs[ix]), cx);
        let Ok(loaded) = read_again(&self.tabs[ix], reading) else {
            return;
        };
        self.tabs[ix].crlf = loaded.crlf;
        self.tabs[ix].encoding = loaded.encoding;
        self.replace_all(ix, &loaded.text, true, window, cx);
        let tab = &mut self.tabs[ix];
        tab.dirty = false;
        tab.mtime = loaded.mtime;
        cx.notify();
    }

    /// The active tab's selected lines, 0-based and inclusive.
    pub fn selected_rows(&self, cx: &App) -> Option<(u32, u32)> {
        let tab = self.active_tab()?;
        let state = tab.state.read(cx);
        let range = state.selected_range();
        if range.is_empty() {
            return None;
        }
        let text = state.text();
        let start = text.offset_to_position(range.start).line;
        let mut end = text.offset_to_position(range.end);
        if end.character == 0 && end.line > start {
            end.line -= 1;
        }
        Some((start, end.line))
    }

    /// Replaces the text of the open file at `path` with what `change`
    /// makes of it, as one edit Ctrl+Z undoes. None when the file is not
    /// open or cannot be changed here (read-only, changed on disk, deleted);
    /// else whether it changed.
    pub fn replace_in_open(
        &mut self,
        path: &Path,
        change: impl Fn(&str) -> Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<bool> {
        let ix = self.tabs.iter().position(|t| t.path == path)?;
        let tab = &self.tabs[ix];
        if tab.read_only || tab.conflict || tab.deleted || tab.image_only {
            return None;
        }
        let Some(new_text) = change(&tab.text(cx)) else {
            return Some(false);
        };
        self.replace_all(ix, &new_text, false, window, cx);
        Some(true)
    }

    /// Saves every modified tab, but not one whose file changed or was
    /// deleted on disk while it had edits here: its banner asks first. The
    /// names of the files left unsaved, which keep their tabs' edits.
    pub fn save_all(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Vec<String> {
        let mut unsaved = Vec::new();
        for ix in 0..self.tabs.len() {
            let tab = &self.tabs[ix];
            if !tab.dirty {
                continue;
            }
            if tab.conflict || tab.deleted {
                unsaved.push(tab.file_name());
                continue;
            }
            if !self.save_tab(ix, SaveKind::Explicit, window, cx).saved() {
                unsaved.push(self.tabs[ix].file_name());
            }
        }
        unsaved
    }

    /// Saves modified files without asking. Skips a file that changed on
    /// disk while it was edited here, or was deleted there, so an agent's or
    /// a tool's change is never overwritten: its banner asks instead.
    /// After typing stops, Devixar's own settings, keymap and themes wait for
    /// an explicit save, so a half-typed line is not applied. With the
    /// `autosave` setting off, only the save after typing stops is made.
    pub fn autosave(&mut self, kind: SaveKind, window: &mut Window, cx: &mut Context<Self>) {
        if kind == SaveKind::Auto && !Settings::global(cx).autosave {
            return;
        }
        self.idle_save = None;
        for ix in 0..self.tabs.len() {
            let tab = &self.tabs[ix];
            if !tab.dirty || tab.conflict || tab.deleted || tab.read_only {
                continue;
            }
            if kind == SaveKind::Idle && applied_on_save(&tab.path) {
                continue;
            }
            self.save_tab(ix, kind, window, cx);
        }
    }

    /// After an edit: saves once typing has stopped for `autosave_delay`
    /// seconds. Every edit restarts the wait.
    fn schedule_idle_save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let delay = Settings::global(cx).autosave_delay;
        if delay == 0 {
            self.idle_save = None;
            return;
        }
        self.idle_save = Some(cx.spawn_in(window, async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_secs(delay))
                .await;
            _ = this.update_in(cx, |this, window, cx| {
                this.autosave(SaveKind::Idle, window, cx)
            });
        }));
    }

    /// Puts `text` in the open tab of `path` and saves it at once, for what
    /// reads the file right after (Mark Resolved stages it). None: the file
    /// is not open, or its tab cannot take it; false: it could not be saved.
    pub fn replace_and_save(
        &mut self,
        path: &Path,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<bool> {
        let ix = self.tabs.iter().position(|t| t.path == path)?;
        let tab = &self.tabs[ix];
        if tab.read_only || tab.conflict || tab.deleted || tab.image_only {
            return None;
        }
        self.replace_all(ix, text, false, window, cx);
        Some(self.save_tab(ix, SaveKind::Auto, window, cx).saved())
    }

    /// Writes a tab to its file. Not one whose file changed on disk since
    /// it was read or saved here, even before the watcher said so: that
    /// change would be lost. A deleted file is written again by an explicit
    /// save only, which its banner offers.
    fn save_tab(
        &mut self,
        ix: usize,
        kind: SaveKind,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> SaveOutcome {
        if self.tabs[ix].read_only {
            return SaveOutcome::Failed;
        }
        self.check_disk(ix, window, cx);
        let tab = &self.tabs[ix];
        if tab.conflict || (tab.deleted && kind != SaveKind::Explicit) {
            if kind == SaveKind::Explicit {
                window.push_notification(
                    format!(
                        "{} is not saved: it changed on disk. Load the disk version or keep your changes first.",
                        tab.file_name()
                    ),
                    cx,
                );
            }
            return SaveOutcome::Conflict;
        }
        // Trailing whitespace and the final newline are fixed on the other
        // saves; while typing pauses they would move text under the cursor.
        if kind != SaveKind::Idle {
            self.apply_save_rules(ix, window, cx);
        }
        let tab = &self.tabs[ix];
        let mut text = tab.text(cx);
        let hash = text_hash(&text);
        if tab.crlf {
            text = text.replace('\n', "\r\n");
        }
        let bytes = match tab.encoding.encode(&text) {
            Ok(bytes) => bytes,
            Err(missing) => {
                // Said once per Save, not each time typing pauses.
                if kind == SaveKind::Explicit {
                    window.push_notification(
                        format!(
                            "{} is not saved: “{missing}” cannot be written in {}. Click the encoding in the status bar to save in another.",
                            tab.file_name(),
                            tab.encoding.name()
                        ),
                        cx,
                    );
                }
                return SaveOutcome::Failed;
            }
        };
        match crate::safe_write::write(&tab.path, bytes) {
            Ok(()) => {
                let tab = &mut self.tabs[ix];
                tab.dirty = false;
                tab.conflict = false;
                tab.deleted = false;
                tab.saved_hash = Some(hash);
                tab.mtime = std::fs::metadata(&tab.path).and_then(|m| m.modified()).ok();
                cx.emit(EditorPaneEvent::Saved(tab.id, kind));
                cx.notify();
                SaveOutcome::Saved
            }
            Err(err) => {
                window
                    .push_notification(format!("Could not save {}: {err}", tab.path.display()), cx);
                SaveOutcome::Failed
            }
        }
    }

    /// Before a save: what the file watcher would say about the tab's file
    /// now, as it may not have yet.
    fn check_disk(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        let tab = &mut self.tabs[ix];
        if tab.image_only {
            return;
        }
        match std::fs::metadata(&tab.path) {
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                if !tab.deleted {
                    tab.deleted = true;
                    cx.notify();
                }
            }
            Err(_) => {}
            Ok(meta) => {
                let mtime = meta.modified().ok();
                let changed = tab.deleted || (tab.mtime.is_some() && mtime != tab.mtime);
                if changed && tab.dirty {
                    tab.deleted = false;
                    tab.conflict = true;
                    cx.notify();
                } else if changed {
                    // No edits here: the new content, then, is what is saved.
                    self.reload_tab(ix, window, cx);
                }
            }
        }
    }

    /// A file changed on disk, typically written by a tool in the terminal.
    /// Unmodified tabs reload; modified ones are marked as conflicting.
    /// A file moved on disk (a refactoring renamed it): its tab follows.
    pub fn file_renamed(&mut self, old: &Path, new: &Path, _: &mut Window, cx: &mut Context<Self>) {
        let Some(ix) = self.tabs.iter().position(|t| t.path == old) else {
            return;
        };
        let tab = &mut self.tabs[ix];
        tab.path = new.to_path_buf();
        tab.gutter.set_path(new.to_path_buf());
        tab.mtime = std::fs::metadata(new).and_then(|m| m.modified()).ok();
        tab.deleted = false;
        let id = tab.id;
        // A new extension can make it another language, a new place give
        // it another code style.
        if !tab.image_only && !tab.language_chosen {
            let language = Languages::global(cx).for_path(new);
            self.retype(ix, language, cx);
        }
        cx.emit(EditorPaneEvent::Closed(old.to_path_buf()));
        cx.emit(EditorPaneEvent::Opened(id));
        cx.notify();
    }

    pub fn file_changed_on_disk(
        &mut self,
        path: &Path,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(ix) = self.tabs.iter().position(|t| t.path == path) else {
            return;
        };
        if !path.exists() {
            self.tabs[ix].deleted = true;
            cx.notify();
            return;
        }
        let mtime = std::fs::metadata(path).and_then(|m| m.modified()).ok();
        if mtime.is_some() && mtime == self.tabs[ix].mtime && !self.tabs[ix].deleted {
            return;
        }
        if self.tabs[ix].dirty {
            // Back after it was deleted: another file now, as one that
            // changed.
            self.tabs[ix].deleted = false;
            self.tabs[ix].conflict = true;
            cx.notify();
            return;
        }
        self.reload_tab(ix, window, cx);
    }

    fn reload_tab(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        let path = self.tabs[ix].path.clone();
        if self.tabs[ix].image_only {
            let tab = &mut self.tabs[ix];
            tab.mtime = std::fs::metadata(&path).and_then(|m| m.modified()).ok();
            tab.deleted = false;
            if let Some(Preview::Image(view)) = &tab.preview {
                view.update(cx, |view, cx| view.reload(cx));
            }
            cx.notify();
            return;
        }
        let reading = Reading::detect(Some(&self.tabs[ix]), cx);
        let Ok(loaded) = read_again(&self.tabs[ix], reading) else {
            return;
        };
        self.show_loaded(ix, loaded, window, cx);
    }

    /// Shows what was read from the tab's file, keeping the caret and the
    /// view where they are.
    fn show_loaded(
        &mut self,
        ix: usize,
        loaded: Loaded,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let tab = &mut self.tabs[ix];
        tab.mtime = loaded.mtime;
        tab.deleted = false;
        tab.conflict = false;
        tab.crlf = loaded.crlf;
        tab.encoding = loaded.encoding;
        tab.broken_lines = loaded.broken_lines;
        if loaded.page.is_some() && !tab.read_only {
            // Grown past what is held whole: a page of it, not to be saved.
            tab.read_only = true;
            tab.state
                .update(cx, |state, cx| state.set_readonly(true, cx));
        }
        tab.page = loaded.page;
        if !tab.long_lines && loaded.long_lines && !tab.soft_wrap {
            // The file now has a line too long to lay out unwrapped.
            tab.soft_wrap = true;
            tab.state
                .update(cx, |state, cx| state.set_soft_wrap(true, window, cx));
        }
        tab.long_lines = loaded.long_lines;
        if tab.text(cx) == loaded.text {
            tab.dirty = false;
            cx.notify();
            return;
        }
        tab.dirty = false;
        let text = loaded.text;
        tab.state.update(cx, |state, cx| {
            let cursor = state.cursor_position();
            let scroll = state.scroll_offset();
            state.set_value(text, window, cx);
            place_caret(state, cursor, cx);
            state.set_scroll_offset(scroll, cx);
        });
        // `set_value` reports no change: count the new text here, show it
        // in the preview, and tell the language servers, which have the old
        // one. No edits: they get what differs.
        tab.version += 1;
        tab.pending_edits.clear();
        tab.refresh_preview(cx);
        let id = tab.id;
        cx.emit(EditorPaneEvent::Changed(id, Rc::new(Vec::new())));
        self.refresh_changes(id, cx);
        cx.notify();
    }

    pub fn close_tab(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        if ix >= self.tabs.len() {
            return;
        }
        // With autosave on, closing saves, as leaving the window does.
        let tab = &self.tabs[ix];
        if tab.dirty
            && !tab.conflict
            && !tab.deleted
            && !tab.read_only
            && Settings::global(cx).autosave
        {
            self.save_tab(ix, SaveKind::Auto, window, cx);
        }
        if self.tabs[ix].dirty {
            let name = self.tabs[ix].file_name();
            let id = self.tabs[ix].id;
            let this = cx.entity().downgrade();
            window.open_alert_dialog(cx, move |alert, _, _| {
                let save = this.clone();
                let discard = this.clone();
                alert
                    .title(format!("Save changes to “{name}”?"))
                    .description("Your changes are lost if you don’t save them.")
                    .button_props(
                        gpui_kit::component::dialog::DialogButtonProps::default()
                            .ok_text("Save")
                            .cancel_text("Don’t Save")
                            .show_cancel(true)
                            .on_ok(move |_, window, cx| {
                                _ = save.update(cx, |pane, cx| {
                                    // Not saved (the reason is shown): the
                                    // tab stays, with its edits.
                                    if let Some(ix) = pane.tabs.iter().position(|t| t.id == id)
                                        && pane.save_tab(ix, SaveKind::Explicit, window, cx).saved()
                                        && let Some(ix) = pane.index_of(id)
                                    {
                                        pane.remove_tab(ix, window, cx);
                                    }
                                });
                                true
                            })
                            .on_cancel(move |_, window, cx| {
                                _ = discard.update(cx, |pane, cx| {
                                    if let Some(ix) = pane.tabs.iter().position(|t| t.id == id) {
                                        pane.remove_tab(ix, window, cx);
                                    }
                                });
                                true
                            }),
                    )
            });
            return;
        }
        self.remove_tab(ix, window, cx);
    }

    fn remove_tab(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        let active = self.tabs.get(self.active).map(|tab| tab.id);
        let tab = self.tabs.remove(ix);
        let (closed, group) = (tab.id, tab.group);
        if let Some(Preview::Image(view)) = &tab.preview {
            view.update(cx, |view, cx| view.release(window, cx));
        }
        if let Some(place) = Self::place_of(&tab, cx) {
            crate::settings::remember_place(&mut self.places, place);
        }
        self.closed.retain(|path| path != &tab.path);
        self.closed.push(tab.path.clone());
        if self.closed.len() > HISTORY {
            self.closed.remove(0);
        }
        cx.emit(EditorPaneEvent::Closed(tab.path));
        if self.tabs.is_empty() {
            self.active = 0;
            self.split = None;
            self.shown = [None, None];
            cx.emit(EditorPaneEvent::ActiveChanged);
        } else {
            // Like the IDE: its group shows the tab used last before it.
            if self.shown[group as usize] == Some(closed) {
                self.shown[group as usize] = self.pick_for(group, ix);
            }
            self.settle_groups();
            if active == Some(closed) {
                // In the group it was in, or in the one that is left.
                let group = if self.split.is_some() { group } else { 0 };
                let next = self.shown_tab(group).unwrap_or(0);
                self.set_active(next, window, cx);
            } else {
                self.active = active.and_then(|id| self.index_of(id)).unwrap_or(0);
            }
        }
        cx.notify();
    }

    pub fn close_others(&mut self, keep: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some((keep_id, group)) = self.tabs.get(keep).map(|t| (t.id, t.group)) else {
            return;
        };
        // The other tabs of its group; the other group's stay.
        let ids: Vec<u64> = self
            .tabs
            .iter()
            .filter(|t| t.group == group && t.id != keep_id)
            .map(|t| t.id)
            .collect();
        for id in ids {
            if let Some(ix) = self.tabs.iter().position(|t| t.id == id && !t.dirty) {
                self.remove_tab(ix, window, cx);
            }
        }
    }

    /// Closes the tabs to the right of tab `of`, or to its left. Like Close
    /// Other Tabs, it leaves tabs with unsaved changes open.
    pub fn close_side(
        &mut self,
        of: usize,
        right: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(group) = self.tabs.get(of).map(|tab| tab.group) else {
            return;
        };
        let ids: Vec<u64> = self
            .tabs
            .iter()
            .enumerate()
            .filter(|(ix, tab)| {
                tab.group == group && !tab.dirty && if right { *ix > of } else { *ix < of }
            })
            .map(|(_, tab)| tab.id)
            .collect();
        for id in ids {
            if let Some(ix) = self.tabs.iter().position(|t| t.id == id) {
                self.remove_tab(ix, window, cx);
            }
        }
    }

    /// Opens the file of the tab closed last that is still there and not
    /// open again.
    pub fn reopen_closed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        while let Some(path) = self.closed.pop() {
            if path.exists() && !self.tabs.iter().any(|t| t.path == path) {
                self.open(&path, window, cx);
                return;
            }
        }
    }

    pub fn close_all(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let ids: Vec<u64> = self
            .tabs
            .iter()
            .filter(|t| !t.dirty)
            .map(|t| t.id)
            .collect();
        for id in ids {
            if let Some(ix) = self.tabs.iter().position(|t| t.id == id) {
                self.remove_tab(ix, window, cx);
            }
        }
    }

    // ------------------------------------------------------------ actions

    /// Save. A file whose code style says so is reformatted first; only
    /// here, so that autosave and Save All never reformat under the hands.
    fn on_save(&mut self, _: &Save, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(tab) = self.tabs.get(self.active)
            && crate::scratch::is_untitled(&tab.path)
        {
            cx.emit(EditorPaneEvent::SaveAs(tab.id));
            return;
        }
        let format = self.tabs.get(self.active).filter(|tab| {
            tab.style.format_on_save == Some(true)
                && !tab.read_only
                && !tab.large
                && !tab.image_only
                && !applied_on_save(&tab.path)
        });
        match format {
            Some(tab) => cx.emit(EditorPaneEvent::FormatAndSave(tab.id)),
            None => self.save_active(window, cx),
        }
    }

    /// Saves the tab `id`, as Save does.
    pub fn save_id(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) -> SaveOutcome {
        match self.tabs.iter().position(|tab| tab.id == id) {
            Some(ix) => self.save_tab(ix, SaveKind::Explicit, window, cx),
            None => SaveOutcome::Failed,
        }
    }

    fn on_save_all(&mut self, _: &SaveAll, window: &mut Window, cx: &mut Context<Self>) {
        let unsaved = self.save_all(window, cx);
        if !unsaved.is_empty() {
            window.push_notification(
                format!(
                    "Not saved: {}. A file that changed or was deleted on disk asks first, in its tab.",
                    unsaved.join(", ")
                ),
                cx,
            );
        }
    }

    fn on_close_tab(&mut self, _: &CloseTab, window: &mut Window, cx: &mut Context<Self>) {
        self.close_tab(self.active, window, cx);
    }

    fn on_close_others(&mut self, _: &CloseOtherTabs, window: &mut Window, cx: &mut Context<Self>) {
        self.close_others(self.active, window, cx);
    }

    fn on_close_all(&mut self, _: &CloseAllTabs, window: &mut Window, cx: &mut Context<Self>) {
        self.close_all(window, cx);
    }

    fn on_next_tab(&mut self, _: &NextTab, window: &mut Window, cx: &mut Context<Self>) {
        self.step_tab(true, window, cx);
    }

    fn on_previous_tab(&mut self, _: &PreviousTab, window: &mut Window, cx: &mut Context<Self>) {
        self.step_tab(false, window, cx);
    }

    /// Applies a line operation to the active editor.
    fn apply_op(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        op: impl FnOnce(&str, std::ops::Range<usize>, Option<&LanguageDef>) -> Option<edit_ops::Edit>,
    ) {
        let Some(tab) = self.tabs.get(self.active) else {
            return;
        };
        if tab.read_only {
            return;
        }
        let language = tab.language.clone();
        tab.state.update(cx, |state, cx| {
            let text = state.value().to_string();
            let selection = state.selected_range();
            let Some(edit) = op(&text, selection, language.as_deref()) else {
                return;
            };
            state.set_selected_range(edit.range.clone(), cx);
            state.replace(edit.text, window, cx);
            state.set_selected_range(edit.selection, cx);
        });
    }

    fn on_toggle_line_comment(
        &mut self,
        _: &ToggleLineComment,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.apply_op(window, cx, |text, sel, lang| {
            let lang = lang?;
            match (&lang.line_comment, &lang.block_comment) {
                (Some(token), _) => Some(edit_ops::toggle_line_comment(text, sel, token)),
                (None, Some((open, close))) => {
                    Some(edit_ops::toggle_block_comment(text, sel, open, close))
                }
                _ => None,
            }
        });
    }

    fn on_auto_indent(&mut self, _: &AutoIndentLines, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tab) = self.tabs.get(self.active) else {
            return;
        };
        let unit = Self::indent_unit(tab, cx);
        self.apply_op(window, cx, |text, sel, lang| {
            let comment = lang.and_then(|l| l.line_comment.clone());
            edit_ops::reindent(text, sel, &unit, comment.as_deref())
        });
    }

    fn on_toggle_block_comment(
        &mut self,
        _: &ToggleBlockComment,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.apply_op(window, cx, |text, sel, lang| {
            let (open, close) = lang?.block_comment.clone()?;
            Some(edit_ops::toggle_block_comment(text, sel, &open, &close))
        });
    }

    fn on_duplicate_line(
        &mut self,
        _: &DuplicateLine,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.apply_op(window, cx, |text, sel, _| {
            Some(edit_ops::duplicate(text, sel))
        });
    }

    fn on_delete_line(&mut self, _: &DeleteLine, window: &mut Window, cx: &mut Context<Self>) {
        self.apply_op(window, cx, |text, sel, _| {
            (!text.is_empty()).then(|| edit_ops::delete_lines(text, sel))
        });
    }

    fn on_move_line_up(&mut self, _: &MoveLineUp, window: &mut Window, cx: &mut Context<Self>) {
        self.apply_op(window, cx, |text, sel, _| {
            edit_ops::move_lines(text, sel, false)
        });
    }

    fn on_move_line_down(&mut self, _: &MoveLineDown, window: &mut Window, cx: &mut Context<Self>) {
        self.apply_op(window, cx, |text, sel, _| {
            edit_ops::move_lines(text, sel, true)
        });
    }

    fn on_join_lines(&mut self, _: &JoinLines, window: &mut Window, cx: &mut Context<Self>) {
        self.apply_op(window, cx, |text, sel, _| edit_ops::join_lines(text, sel));
    }

    fn on_toggle_case(&mut self, _: &ToggleCase, window: &mut Window, cx: &mut Context<Self>) {
        self.apply_op(window, cx, |text, sel, _| edit_ops::toggle_case(text, sel));
    }

    fn on_next_file_page(&mut self, _: &NextFilePage, window: &mut Window, cx: &mut Context<Self>) {
        self.page_command(PageAt::Next, window, cx);
    }

    fn on_previous_file_page(
        &mut self,
        _: &PreviousFilePage,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.page_command(PageAt::Previous, window, cx);
    }

    fn page_command(&mut self, at: PageAt, window: &mut Window, cx: &mut Context<Self>) {
        let ix = self.active;
        if self.tabs.get(ix).is_some_and(|tab| tab.page.is_some()) {
            self.go_to_page(ix, at, window, cx);
        } else if self.tabs.get(ix).is_some() {
            window.push_notification(
                format!(
                    "Only files over {} are shown in pages.",
                    pages::size(MAX_FILE)
                ),
                cx,
            );
        }
    }

    /// Shows another page of a file shown in pages: the caret at its start,
    /// or at its end coming back from the page after it.
    pub fn go_to_page(
        &mut self,
        ix: usize,
        at: PageAt,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((page, path, encoding)) = self
            .tabs
            .get(ix)
            .and_then(|tab| Some((tab.page?, tab.path.clone(), tab.encoding)))
        else {
            return;
        };
        let loaded = match load_page(&path, Reading::As(encoding), at, Some(page)) {
            Ok(loaded) => loaded,
            Err(err) => {
                window.push_notification(err, cx);
                return;
            }
        };
        if loaded.page == Some(page) && loaded.mtime == self.tabs[ix].mtime {
            // The first or the last page already.
            return;
        }
        let back = at == PageAt::Previous;
        let tab = &mut self.tabs[ix];
        tab.page = loaded.page;
        tab.mtime = loaded.mtime;
        tab.crlf = loaded.crlf;
        tab.broken_lines = loaded.broken_lines;
        tab.deleted = false;
        let text = loaded.text;
        tab.state.update(cx, |state, cx| {
            state.set_value(text, window, cx);
            let caret = if back {
                let last = state.text().lines_len().saturating_sub(1);
                Position::new(last as u32, 0)
            } else {
                Position::new(0, 0)
            };
            state.set_cursor_position(caret, window, cx);
        });
        tab.version += 1;
        tab.pending_edits.clear();
        let id = tab.id;
        cx.emit(EditorPaneEvent::Changed(id, Rc::new(Vec::new())));
        cx.notify();
    }

    fn on_sort_lines(&mut self, _: &SortLines, window: &mut Window, cx: &mut Context<Self>) {
        self.apply_op(window, cx, |text, sel, _| edit_ops::sort_lines(text, sel));
    }

    fn on_start_new_line(&mut self, _: &StartNewLine, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tab) = self.tabs.get(self.active) else {
            return;
        };
        let unit = Self::indent_unit(tab, cx);
        self.apply_op(window, cx, |text, sel, _| {
            Some(edit_ops::new_line_below(text, sel, &unit))
        });
    }

    fn on_start_new_line_above(
        &mut self,
        _: &StartNewLineAbove,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.apply_op(window, cx, |text, sel, _| {
            Some(edit_ops::new_line_above(text, sel))
        });
    }

    /// The caret's line with its line break, when the editor has the focus and
    /// nothing is selected in it: what Copy and Cut take then.
    fn caret_line(&self, window: &Window, cx: &App) -> Option<String> {
        let tab = self.tabs.get(self.active).filter(|tab| !tab.image_only)?;
        let state = tab.state.read(cx);
        if !state.focus_handle(cx).is_focused(window) || state.is_copyable() {
            return None;
        }
        let row = state.cursor_position().line as usize;
        let mut line = state.text().slice_line(row).to_string();
        line.push('\n');
        Some(line)
    }

    /// Ctrl+C with nothing selected copies the caret's line. The editor passes
    /// Copy on then, for text selected elsewhere in the window (a preview, a
    /// popup): that is still the window's to copy.
    fn on_copy(&mut self, _: &CopyText, window: &mut Window, cx: &mut Context<Self>) {
        if gpui_kit::base::TextSelection::has_selection(window, cx) {
            cx.propagate();
            return;
        }
        let Some(line) = self.caret_line(window, cx) else {
            cx.propagate();
            return;
        };
        cx.write_to_clipboard(ClipboardItem::new_string(line.clone()));
        self.line_copy = Some(line);
    }

    /// Ctrl+X: the editor's own Cut with a selection, the caret's line without.
    fn on_cut_line(&mut self, _: &CutLine, window: &mut Window, cx: &mut Context<Self>) {
        let line = self
            .caret_line(window, cx)
            .filter(|_| self.tabs.get(self.active).is_some_and(|tab| !tab.read_only));
        let Some(line) = line else {
            window.dispatch_action(Box::new(CutText), cx);
            return;
        };
        cx.write_to_clipboard(ClipboardItem::new_string(line.clone()));
        cx.default_global::<crate::clipboard_history::ClipboardHistory>()
            .push(line.clone());
        self.line_copy = Some(line);
        self.apply_op(window, cx, |text, sel, _| {
            (!text.is_empty()).then(|| edit_ops::delete_lines(text, sel))
        });
    }

    /// Tab: the next place of a snippet being filled in, a snippet's prefix
    /// or an Emmet abbreviation before the caret; anything else is the
    /// editor's own Tab.
    fn on_tab_forward(&mut self, _: &TabForward, window: &mut Window, cx: &mut Context<Self>) {
        if !self.tab_forward(window, cx) {
            cx.propagate();
        }
    }

    /// Tab's own work; false leaves Tab to the text field (indent).
    fn tab_forward(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let active = self.active;
        let Some(tab) = self.tabs.get_mut(active) else {
            return false;
        };
        if tab.read_only || tab.image_only {
            return false;
        }
        let state = tab.state.clone();
        let selection = state.read(cx).selected_range();
        if let Some(session) = tab.snippet.as_mut() {
            if session.at_stop(&selection) {
                session.current += 1;
                let next = session.stops[session.current].clone();
                if session.current + 1 == session.stops.len() {
                    tab.snippet = None;
                }
                state.update(cx, |state, cx| state.set_selected_range(next, cx));
                return true;
            }
            tab.snippet = None;
        }
        if !selection.is_empty() {
            return false;
        }
        let language = tab
            .language
            .as_ref()
            .map(|l| l.id.clone())
            .unwrap_or_default();
        let (before, after, line_indent) = {
            let state = state.read(cx);
            let text = state.text();
            let caret = selection.start;
            let row = text.offset_to_position(caret).line as usize;
            let line_start = text.line_start_offset(row);
            let line_end = text.line_end_offset(row);
            let before = text.slice(line_start..caret).to_string();
            let after = text.slice(caret..line_end).to_string();
            let indent: String = before
                .chars()
                .take_while(|c| *c == ' ' || *c == '\t')
                .collect();
            (before, after, indent)
        };
        let caret = selection.start;
        let unit = Self::indent_unit(tab, cx);
        // A snippet's prefix, as a whole word.
        let word_start = before
            .char_indices()
            .rev()
            .take_while(|(_, c)| c.is_alphanumeric() || *c == '_')
            .last()
            .map(|(ix, _)| ix);
        let mid_word = after
            .chars()
            .next()
            .is_some_and(|c| c.is_alphanumeric() || c == '_');
        if let Some(start) = word_start.filter(|_| !mid_word) {
            let body = cx
                .try_global::<crate::snippet::Library>()
                .and_then(|library| library.find(&language, &before[start..]))
                .map(|def| def.body.clone());
            if let Some(body) = body {
                let from = caret - (before.len() - start);
                let text = crate::snippet::prepare(&body, &line_indent, &unit);
                self.insert_snippet_text(from..caret, &text, window, cx);
                return true;
            }
        }
        let emmet =
            Settings::global(cx).emmet && matches!(language.as_str(), "html" | "twig" | "erb");
        if emmet
            && let Some(start) = crate::emmet::extract(&before, &after)
            && let Some(markup) = crate::emmet::expand(&before[start..])
        {
            let from = caret - (before.len() - start);
            let text = crate::snippet::prepare(&markup, &line_indent, &unit);
            self.insert_snippet_text(from..caret, &text, window, cx);
            return true;
        }
        false
    }

    fn on_tab_backward(&mut self, _: &TabBackward, _: &mut Window, cx: &mut Context<Self>) {
        let Some(tab) = self.tabs.get_mut(self.active) else {
            cx.propagate();
            return;
        };
        let state = tab.state.clone();
        let selection = state.read(cx).selected_range();
        let Some(session) = tab.snippet.as_mut().filter(|s| s.at_stop(&selection)) else {
            tab.snippet = None;
            cx.propagate();
            return;
        };
        if session.current > 0 {
            session.current -= 1;
            let previous = session.stops[session.current].clone();
            state.update(cx, |state, cx| state.set_selected_range(previous, cx));
        }
    }

    /// Puts snippet text (with tab stops) over `range` of the active tab,
    /// as one edit Ctrl+Z takes back, and selects its first stop.
    fn insert_snippet_text(
        &mut self,
        range: std::ops::Range<usize>,
        snippet: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(tab) = self.tabs.get_mut(self.active) else {
            return;
        };
        let parsed = crate::snippet::parse(snippet);
        let start = range.start;
        let stops: Vec<std::ops::Range<usize>> = parsed
            .stops
            .iter()
            .map(|stop| stop.start + start..stop.end + start)
            .collect();
        let inserted = parsed.text.len();
        tab.state.update(cx, |state, cx| {
            state.set_selected_range(range.clone(), cx);
            state.replace(parsed.text, window, cx);
            state.set_selected_range(stops[0].clone(), cx);
        });
        tab.snippet = (stops.len() > 1).then(|| crate::snippet::Session {
            stops,
            current: 0,
            skip: Some((range.start, range.end, start + inserted)),
        });
    }

    /// Inserts the snippet with this prefix at the caret (over the
    /// selection): Insert Snippet's pick.
    pub fn insert_snippet(&mut self, prefix: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tab) = self.tabs.get(self.active) else {
            return;
        };
        if tab.read_only || tab.image_only {
            return;
        }
        let language = tab
            .language
            .as_ref()
            .map(|l| l.id.clone())
            .unwrap_or_default();
        let Some(body) = cx
            .try_global::<crate::snippet::Library>()
            .and_then(|library| library.find(&language, prefix))
            .map(|def| def.body.clone())
        else {
            return;
        };
        let unit = Self::indent_unit(tab, cx);
        let state = tab.state.clone();
        let (range, indent) = {
            let state = state.read(cx);
            let range = state.selected_range();
            let text = state.text();
            let row = text.offset_to_position(range.start).line as usize;
            let line = text
                .slice(text.line_start_offset(row)..range.start)
                .to_string();
            let indent: String = line
                .chars()
                .take_while(|c| *c == ' ' || *c == '\t')
                .collect();
            (range, indent)
        };
        state.update(cx, |state, cx| state.focus(window, cx));
        let text = crate::snippet::prepare(&body, &indent, &unit);
        self.insert_snippet_text(range, &text, window, cx);
    }

    /// Ctrl+V: a line copied or cut whole goes above the caret's line, and the
    /// caret stays where it is in its text. Anything else is the editor's own
    /// Paste.
    fn on_paste_line(&mut self, _: &PasteLine, window: &mut Window, cx: &mut Context<Self>) {
        let line = self.line_copy.clone().filter(|line| {
            self.caret_line(window, cx).is_some()
                && self.tabs.get(self.active).is_some_and(|tab| !tab.read_only)
                && cx
                    .read_from_clipboard()
                    .and_then(|item| item.text())
                    .as_deref()
                    == Some(line.as_str())
        });
        let (Some(line), Some(tab)) = (line, self.tabs.get(self.active)) else {
            window.dispatch_action(Box::new(PasteText), cx);
            return;
        };
        tab.state.update(cx, |state, cx| {
            let cursor = state.cursor();
            let row = state.cursor_position().line as usize;
            let start = state.text().line_start_offset(row);
            state.set_selected_range(start..start, cx);
            state.replace(line.clone(), window, cx);
            let cursor = cursor + line.len();
            state.set_selected_range(cursor..cursor, cx);
        });
    }

    /// F2 and Shift+F2: to the next or previous problem the language server
    /// reported in this file, errors before warnings, around the ends.
    fn go_to_problem(&mut self, forward: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tab) = self.tabs.get(self.active) else {
            return;
        };
        let target = {
            let state = tab.state.read(cx);
            let cursor = state.cursor();
            state.diagnostics().and_then(|set| {
                let severity = [DiagnosticSeverity::Error, DiagnosticSeverity::Warning]
                    .into_iter()
                    .find(|severity| set.iter().any(|entry| entry.severity == *severity))?;
                let mut problems: Vec<usize> = set
                    .iter()
                    .filter(|entry| entry.severity == severity)
                    .map(|entry| entry.range.start)
                    .collect();
                problems.sort_unstable();
                problems.dedup();
                let next = if forward {
                    problems.iter().find(|start| **start > cursor)
                } else {
                    problems.iter().rev().find(|start| **start < cursor)
                };
                let wrapped = if forward {
                    problems.first()
                } else {
                    problems.last()
                };
                next.or(wrapped).copied()
            })
        };
        // What the problem says shows in the status bar, as for any problem the
        // caret is in.
        let Some(offset) = target else {
            window.push_notification("No problems in this file.", cx);
            return;
        };
        tab.state.update(cx, |state, cx| {
            let position = state.text().offset_to_position(offset);
            state.set_cursor_position(position, window, cx);
        });
    }

    fn on_next_change(&mut self, _: &NextChange, window: &mut Window, cx: &mut Context<Self>) {
        self.go_to_change(true, window, cx);
    }

    fn on_previous_change(
        &mut self,
        _: &PreviousChange,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.go_to_change(false, window, cx);
    }

    fn on_rollback_lines(
        &mut self,
        _: &RollbackLines,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.rollback_lines(window, cx);
    }

    fn on_next_problem(&mut self, _: &NextProblem, window: &mut Window, cx: &mut Context<Self>) {
        self.go_to_problem(true, window, cx);
    }

    fn on_previous_problem(
        &mut self,
        _: &PreviousProblem,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.go_to_problem(false, window, cx);
    }

    /// Ctrl+Shift+[: folds the innermost open region around the caret, and
    /// puts the caret on its first line, which stays in view.
    fn on_collapse(&mut self, _: &Collapse, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tab) = self.tabs.get(self.active) else {
            return;
        };
        tab.state.update(cx, |state, cx| {
            let position = state.cursor_position();
            let line = position.line as usize;
            let start = state
                .fold_candidates()
                .iter()
                .filter(|region| region.start_line <= line && line <= region.end_line)
                .filter(|region| !state.display_map().is_folded_at(region.start_line))
                .map(|region| region.start_line)
                .max();
            let Some(start) = start else {
                return;
            };
            if start != line {
                let position = Position::new(start as u32, position.character);
                state.set_cursor_position(position, window, cx);
            }
            state.set_folded(start, true, cx);
        });
    }

    /// Ctrl+Shift+]: unfolds the region on the caret's line, or around it.
    fn on_expand(&mut self, _: &Expand, _: &mut Window, cx: &mut Context<Self>) {
        let Some(tab) = self.tabs.get(self.active) else {
            return;
        };
        tab.state.update(cx, |state, cx| {
            // The region that starts on the caret's line, and any the caret's
            // line is hidden in.
            let position = state.cursor_position();
            state.set_folded(position.line as usize, false, cx);
            state.unfold_at(position, cx);
        });
    }

    fn on_collapse_all(&mut self, _: &CollapseAll, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(tab) = self.tabs.get(self.active) {
            tab.state.update(cx, |state, cx| state.fold_all(cx));
        }
    }

    fn on_expand_all(&mut self, _: &ExpandAll, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(tab) = self.tabs.get(self.active) {
            tab.state.update(cx, |state, cx| state.unfold_all(cx));
        }
    }

    /// Wraps long lines in the active tab, or stops wrapping them: until the
    /// tab closes or the setting changes.
    fn on_toggle_soft_wrap(
        &mut self,
        _: &ToggleSoftWrap,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Unwrapped, a large file or a very long line freezes the window.
        let Some(tab) = self
            .tabs
            .get_mut(self.active)
            .filter(|tab| !tab.large && !tab.long_lines)
        else {
            return;
        };
        tab.soft_wrap = !tab.soft_wrap;
        let wrap = tab.soft_wrap;
        tab.state
            .update(cx, |state, cx| state.set_soft_wrap(wrap, window, cx));
        cx.notify();
    }

    fn on_reopen_closed_tab(
        &mut self,
        _: &ReopenClosedTab,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.reopen_closed(window, cx);
    }

    /// Runs one of the editor's own commands by its id, for Find Action and
    /// the menus: they have no key press to send into the editor. False for
    /// an id that is not the editor's.
    pub fn run_command(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) -> bool {
        match id {
            "navigate-back" => self.navigate(true, window, cx),
            "navigate-forward" => self.navigate(false, window, cx),
            "reopen-closed-tab" => self.reopen_closed(window, cx),
            "join-lines" => self.on_join_lines(&JoinLines, window, cx),
            "toggle-case" => self.on_toggle_case(&ToggleCase, window, cx),
            "sort-lines" => self.on_sort_lines(&SortLines, window, cx),
            "next-page" => self.on_next_file_page(&NextFilePage, window, cx),
            "previous-page" => self.on_previous_file_page(&PreviousFilePage, window, cx),
            "start-new-line" => self.on_start_new_line(&StartNewLine, window, cx),
            "start-new-line-above" => self.on_start_new_line_above(&StartNewLineAbove, window, cx),
            "soft-wrap" => self.on_toggle_soft_wrap(&ToggleSoftWrap, window, cx),
            "next-problem" => self.go_to_problem(true, window, cx),
            "next-change" => self.go_to_change(true, window, cx),
            "previous-change" => self.go_to_change(false, window, cx),
            "rollback-lines" => self.rollback_lines(window, cx),
            "previous-problem" => self.go_to_problem(false, window, cx),
            "collapse" => self.on_collapse(&Collapse, window, cx),
            "expand" => self.on_expand(&Expand, window, cx),
            "collapse-all" => self.on_collapse_all(&CollapseAll, window, cx),
            "expand-all" => self.on_expand_all(&ExpandAll, window, cx),
            "comment-line" => self.on_toggle_line_comment(&ToggleLineComment, window, cx),
            "comment-block" => self.on_toggle_block_comment(&ToggleBlockComment, window, cx),
            "duplicate-line" => self.on_duplicate_line(&DuplicateLine, window, cx),
            "delete-line" => self.on_delete_line(&DeleteLine, window, cx),
            "move-line-up" => self.on_move_line_up(&MoveLineUp, window, cx),
            "move-line-down" => self.on_move_line_down(&MoveLineDown, window, cx),
            "go-to-line" => self.on_go_to_line(&GoToLine, window, cx),
            "save" => self.on_save(&Save, window, cx),
            "save-all" => self.on_save_all(&SaveAll, window, cx),
            "close-tab" => self.on_close_tab(&CloseTab, window, cx),
            "next-tab" => self.on_next_tab(&NextTab, window, cx),
            "previous-tab" => self.on_previous_tab(&PreviousTab, window, cx),
            "find" => self.open_find(false, window, cx),
            "replace" => self.open_find(true, window, cx),
            "go-to-matching-bracket" => {
                self.on_go_to_matching_bracket(&GoToMatchingBracket, window, cx)
            }
            "select-next-occurrence" => {
                self.on_select_next_occurrence(&SelectNextOccurrence, window, cx)
            }
            "unselect-occurrence" => self.on_unselect_occurrence(&UnselectOccurrence, window, cx),
            "select-all-occurrences" => {
                self.on_select_all_occurrences(&SelectAllOccurrences, window, cx)
            }
            "expand-selection" => self.on_expand_selection(&ExpandSelection, window, cx),
            "shrink-selection" => self.on_shrink_selection(&ShrinkSelection, window, cx),
            "add-caret-above" => self.on_add_caret_above(&AddCaretAbove, window, cx),
            "copy-path" => self.on_copy_path(&CopyPath, window, cx),
            "copy-relative-path" => self.on_copy_relative_path(&CopyRelativePath, window, cx),
            "copy-reference" => self.on_copy_reference(&CopyReference, window, cx),
            "split-right" => self.on_split_right(&SplitRight, window, cx),
            "split-down" => self.on_split_down(&SplitDown, window, cx),
            "move-tab-to-other-group" => {
                self.on_move_tab_to_other_group(&MoveTabToOtherGroup, window, cx)
            }
            "focus-other-group" => self.on_focus_other_group(&FocusOtherGroup, window, cx),
            "unsplit" => self.on_unsplit(&Unsplit, window, cx),
            "add-caret-below" => self.on_add_caret_below(&AddCaretBelow, window, cx),
            "find-next" => self.find_step(true, window, cx),
            "find-previous" => self.find_step(false, window, cx),
            "go-to-definition" => self.run_in_text(Box::new(GoToDefinition), window, cx),
            "completion" => self.run_in_text(Box::new(ShowCompletions), window, cx),
            "quick-docs" => self.run_in_text(Box::new(ShowHover), window, cx),
            _ => return false,
        }
        true
    }

    /// Runs one of the text widget's own commands (Find, Completion) on the
    /// active tab. The widget handles them where the focus is, so that goes to
    /// the text first.
    fn run_in_text(
        &mut self,
        action: Box<dyn gpui_kit::Action>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(tab) = self.tabs.get(self.active) else {
            return;
        };
        tab.state.focus_handle(cx).focus(window, cx);
        window.dispatch_action(action, cx);
    }

    fn on_go_to_line(&mut self, _: &GoToLine, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tab) = self.tabs.get(self.active) else {
            return;
        };
        let state = tab.state.clone();
        let (current, lines) = {
            let s = state.read(cx);
            (s.cursor_position(), s.text().lines_len())
        };
        let input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(format!("Line[:column], 1–{lines}"))
                .default_value(format!("{}:{}", current.line + 1, current.character + 1))
        });
        let field = input.clone();
        let go = {
            let input = input.clone();
            let state = state.clone();
            move |window: &mut Window, cx: &mut App| -> bool {
                let value = input.read(cx).value().to_string();
                let mut parts = value
                    .split([':', ','])
                    .map(|p| p.trim().parse::<u32>().ok());
                let Some(Some(line)) = parts.next() else {
                    return false;
                };
                let column = parts.next().flatten().unwrap_or(1);
                state.update(cx, |state, cx| {
                    state.set_cursor_position(
                        Position::new(line.saturating_sub(1), column.saturating_sub(1)),
                        window,
                        cx,
                    );
                    state.focus(window, cx);
                });
                true
            }
        };
        // Enter in the field confirms through the dialog, whose own Enter is
        // its OK button.
        window.open_dialog(cx, move |dialog, _, _| {
            let go = go.clone();
            dialog
                .title("Go to Line:Column")
                .w(px(360.))
                .child(Input::new(&input))
                .button_props(
                    gpui_kit::component::dialog::DialogButtonProps::default()
                        .show_cancel(true)
                        .on_ok(move |_, window, cx| go(window, cx)),
                )
        });
        // After the dialog is open: it gives the focus back, on closing, to what
        // had it when it opened. Focused first, the field itself was that, and
        // closing took the focus out of the editor again.
        field.update(cx, |input, cx| {
            input.focus(window, cx);
            input.select_all(window, cx);
        });
    }

    // ------------------------------------------------------------ render

    /// The tab bar of one group of a split editor, or of the only one.
    fn render_tab_bar(&self, group: u8, cx: &mut Context<Self>) -> impl IntoElement {
        let this = cx.entity().downgrade();
        // Files of one name are told apart by their folders.
        let paths: Vec<&Path> = self.tabs.iter().map(|tab| tab.path.as_path()).collect();
        let titles = titles::tab_titles(&paths);
        // The bar counts its own tabs; what is done to one goes by its id,
        // which stays when tabs close or change sides.
        let ids: Rc<Vec<u64>> = Rc::new(
            self.tabs
                .iter()
                .filter(|tab| tab.group == group)
                .map(|tab| tab.id)
                .collect(),
        );
        let selected = self.shown[group as usize]
            .and_then(|id| ids.iter().position(|shown| *shown == id))
            .unwrap_or(0);
        let split = self.split;
        // The terminal's tabs' size: one look for every tab bar.
        let mut bar = TabBar::new(("editor-tabs", group as usize))
            .selected_index(selected)
            .on_click({
                let (this, ids) = (this.clone(), ids.clone());
                move |ix, window, cx| {
                    let Some(&id) = ids.get(*ix) else {
                        return;
                    };
                    _ = this.update(cx, |pane, cx| {
                        if let Some(ix) = pane.index_of(id) {
                            pane.switch_to(ix, window, cx)
                        }
                    });
                }
            })
            .context_menu({
                let (this, ids) = (this.clone(), ids.clone());
                move |ix, menu, _, _| {
                    let Some(&id) = ids.get(ix) else {
                        return menu;
                    };
                    let item = |label: &'static str,
                                f: fn(
                        &mut EditorPane,
                        usize,
                        &mut Window,
                        &mut Context<EditorPane>,
                    )| {
                        let this = this.clone();
                        PopupMenuItem::new(label).on_click(move |_, window, cx| {
                            _ = this.update(cx, |pane, cx| {
                                if let Some(ix) = pane.index_of(id) {
                                    f(pane, ix, window, cx)
                                }
                            });
                        })
                    };
                    let menu = match split {
                        None => menu
                            .item(item("Split Right", |pane, ix, window, cx| {
                                pane.split_tab(ix, Axis::Horizontal, window, cx)
                            }))
                            .item(item("Split Down", |pane, ix, window, cx| {
                                pane.split_tab(ix, Axis::Vertical, window, cx)
                            })),
                        Some(axis) => menu
                            .item(item("Move to Other Group", |pane, ix, window, cx| {
                                pane.move_to_other_group(ix, window, cx)
                            }))
                            .item(match axis {
                                Axis::Horizontal => {
                                    item("Groups One Above the Other", |pane, ix, window, cx| {
                                        pane.split_tab(ix, Axis::Vertical, window, cx)
                                    })
                                }
                                Axis::Vertical => {
                                    item("Groups Side by Side", |pane, ix, window, cx| {
                                        pane.split_tab(ix, Axis::Horizontal, window, cx)
                                    })
                                }
                            })
                            .item(item("Unsplit", |pane, _, _, cx| pane.unsplit(cx))),
                    };
                    menu.separator()
                        .item(item("Close", |pane, ix, window, cx| {
                            pane.close_tab(ix, window, cx)
                        }))
                        .item(item("Close Other Tabs", |pane, ix, window, cx| {
                            pane.close_others(ix, window, cx)
                        }))
                        .item(item("Close All Tabs", |pane, _, window, cx| {
                            pane.close_all(window, cx)
                        }))
                        .item(item("Close Tabs to the Left", |pane, ix, window, cx| {
                            pane.close_side(ix, false, window, cx)
                        }))
                        .item(item("Close Tabs to the Right", |pane, ix, window, cx| {
                            pane.close_side(ix, true, window, cx)
                        }))
                        .item(item("Reopen Closed Tab", |pane, _, window, cx| {
                            pane.reopen_closed(window, cx)
                        }))
                        .separator()
                        .item(item("Copy Path", |pane, ix, _, cx| {
                            if let Some(tab) = pane.tabs.get(ix) {
                                cx.write_to_clipboard(ClipboardItem::new_string(
                                    tab.path.display().to_string(),
                                ));
                            }
                        }))
                        .item(item("Copy Path in Project", |pane, ix, _, cx| {
                            if let Some(tab) = pane.tabs.get(ix) {
                                cx.write_to_clipboard(ClipboardItem::new_string(
                                    titles::reference(&pane.root, &tab.path, None),
                                ));
                            }
                        }))
                        .item(item("Select in Project View", |pane, ix, _, cx| {
                            if let Some(tab) = pane.tabs.get(ix) {
                                cx.emit(EditorPaneEvent::RevealInProject(tab.path.clone()));
                            }
                        }))
                }
            });

        for (ix, tab) in self.tabs.iter().enumerate() {
            if tab.group != group {
                continue;
            }
            let id = tab.id;
            let this = this.clone();
            let close = this.clone();
            let mut label = titles[ix].clone();
            if tab.dirty {
                label = format!("{label} •");
            }
            let theme = cx.theme();
            let color = if tab.deleted {
                theme.danger
            } else if tab.conflict {
                theme.warning
            } else if let Some(state) = self.git_states.get(&tab.path) {
                crate::themes::extra(cx).git(*state)
            } else {
                theme.foreground
            };
            bar = bar.child(
                Tab::new()
                    // The middle button closes the tab, as in a browser.
                    .on_mouse_down(MouseButton::Middle, move |_, window, cx| {
                        cx.stop_propagation();
                        _ = close.update(cx, |pane, cx| {
                            if let Some(ix) = pane.index_of(id) {
                                pane.close_tab(ix, window, cx)
                            }
                        });
                    })
                    .prefix(
                        Icon::new(crate::file_icons::icon(&tab.path))
                            .size_4()
                            .text_color(crate::file_icons::color(&tab.path, theme))
                            .ml_2(),
                    )
                    .child(div().text_color(color).child(label))
                    .suffix(
                        div().pl_2().child(
                            Button::new(("close-tab", tab.id))
                                .icon(gpui_kit::component::IconName::Close)
                                .ghost()
                                .small()
                                .on_click(move |_, window, cx| {
                                    _ = this.update(cx, |pane, cx| {
                                        if let Some(ix) = pane.index_of(id) {
                                            pane.close_tab(ix, window, cx)
                                        }
                                    });
                                }),
                        ),
                    ),
            );
        }
        bar
    }

    /// Colors tab names by their files' state in git, as the project tree does.
    /// The website the repository is on, named in the right-click menu.
    pub fn set_remote_host(&mut self, host: Option<&'static str>, cx: &mut Context<Self>) {
        if host != self.remote_host {
            self.remote_host = host;
            cx.notify();
        }
    }

    /// The active file, and its selected lines (1-based, first and last),
    /// else the caret's line. No lines in an image, or in a large file whose
    /// lines are broken or paged: they are not the file's own.
    pub fn active_lines(&self, cx: &App) -> Option<(PathBuf, Option<(usize, usize)>)> {
        let tab = self.tabs.get(self.active)?;
        if tab.image_only || tab.broken_lines || tab.page.is_some() {
            return Some((tab.path.clone(), None));
        }
        let state = tab.state.read(cx);
        let range = state.selected_range();
        let at = |offset: usize| position_at(state.text(), offset);
        let first = at(range.start).line as usize;
        let end = at(range.end);
        // Whole lines selected end at the start of the next one.
        let last = if range.is_empty() || end.character > 0 || end.line as usize == first {
            end.line as usize
        } else {
            end.line as usize - 1
        };
        Some((tab.path.clone(), Some((first + 1, last + 1))))
    }

    pub fn set_git_states(
        &mut self,
        states: std::collections::HashMap<PathBuf, crate::git::FileState>,
        cx: &mut Context<Self>,
    ) {
        if states != self.git_states {
            self.git_states = states;
            cx.notify();
        }
    }

    /// Files git lists as in conflict (an unfinished merge, rebase or
    /// cherry-pick), in path order.
    pub fn conflicted_files(&self) -> Vec<PathBuf> {
        let mut files: Vec<PathBuf> = self
            .git_states
            .iter()
            .filter(|(path, state)| **state == crate::git::FileState::Conflict && !path.is_dir())
            .map(|(path, _)| path.clone())
            .collect();
        files.sort();
        files
    }

    fn render_banner(&self, tab: &EditorTab, cx: &mut Context<Self>) -> Option<AnyElement> {
        let theme = cx.theme();
        let merge_conflict = !tab.deleted
            && !tab.conflict
            && !tab.image_only
            && self.git_states.get(&tab.path) == Some(&crate::git::FileState::Conflict);
        let (message, color) = if tab.deleted && tab.image_only {
            ("The image was deleted on disk.", theme.danger)
        } else if tab.image_only {
            return None;
        } else if tab.deleted {
            (
                "The file was deleted on disk. Save to recreate it.",
                theme.danger,
            )
        } else if tab.conflict {
            (
                "The file changed on disk and has unsaved changes here.",
                theme.warning,
            )
        } else if merge_conflict {
            (
                "This file has merge conflicts.",
                crate::themes::extra(cx).git(crate::git::FileState::Conflict),
            )
        } else if let Some(page) = tab.page {
            return Some(self.render_page_bar(tab, page, cx));
        } else if tab.broken_lines {
            (
                "Read-only: the file is large. Lines longer than 4,096 characters are shown broken into rows.",
                theme.info,
            )
        } else if tab.read_only && tab.large {
            ("Read-only: the file is large.", theme.info)
        } else if tab.read_only {
            (
                "Read-only: the file is not all valid text in its encoding.",
                theme.info,
            )
        } else {
            return None;
        };
        let id = tab.id;
        Some(
            h_flex()
                .w_full()
                .px_3()
                .py_1()
                .gap_2()
                .bg(color.opacity(0.15))
                .border_b_1()
                .border_color(color.opacity(0.5))
                .text_sm()
                .child(div().flex_1().child(message))
                .when(merge_conflict, |this| {
                    let (resolve, resolved) = (tab.path.clone(), tab.path.clone());
                    this.child(
                        Button::new("resolve-conflicts")
                            .label("Resolve Conflicts…")
                            .primary()
                            .xsmall()
                            .tooltip("Choose a side for each conflict (Ctrl+Alt+Shift+M)")
                            .on_click(cx.listener(move |_, _, _, cx| {
                                cx.emit(EditorPaneEvent::ResolveConflicts(resolve.clone()))
                            })),
                    )
                    .child(
                        Button::new("mark-resolved")
                            .label("Mark Resolved")
                            .xsmall()
                            .ghost()
                            .tooltip("git add the file as it is now, after editing it by hand")
                            .on_click(cx.listener(move |_, _, _, cx| {
                                cx.emit(EditorPaneEvent::MarkResolved(resolved.clone()))
                            })),
                    )
                })
                .when(tab.conflict, |this| {
                    this.child(
                        Button::new("reload-from-disk")
                            .label("Load Disk Version")
                            .xsmall()
                            .on_click(cx.listener(move |pane, _, window, cx| {
                                if let Some(ix) = pane.tabs.iter().position(|t| t.id == id) {
                                    pane.reload_tab(ix, window, cx);
                                }
                            })),
                    )
                    .child(
                        Button::new("keep-mine")
                            .label("Keep My Changes")
                            .xsmall()
                            .ghost()
                            .on_click(cx.listener(move |pane, _, _, cx| {
                                if let Some(tab) = pane.tabs.iter_mut().find(|t| t.id == id) {
                                    tab.conflict = false;
                                    tab.mtime = std::fs::metadata(&tab.path)
                                        .and_then(|m| m.modified())
                                        .ok();
                                }
                                cx.notify();
                            })),
                    )
                })
                .into_any_element(),
        )
    }

    /// A click that shows page `at` in the tab `id`.
    fn page_listener(
        id: u64,
        at: PageAt,
        cx: &mut Context<Self>,
    ) -> impl Fn(&ClickEvent, &mut Window, &mut App) + 'static + use<> {
        let pane = cx.entity().downgrade();
        move |_, window, cx| {
            _ = pane.update(cx, |pane, cx| {
                if let Some(ix) = pane.tabs.iter().position(|t| t.id == id) {
                    pane.go_to_page(ix, at, window, cx);
                }
            });
        }
    }

    /// For a file shown in pages: where the page is in the file, buttons to
    /// the pages around it, and a strip of the whole file to jump with.
    fn render_page_bar(&self, tab: &EditorTab, page: Page, cx: &mut Context<Self>) -> AnyElement {
        /// The strip's parts: a click on one goes to the page at its start.
        const PARTS: u64 = 100;
        let color = cx.theme().info;
        let id = tab.id;
        let at = if page.start == 0 {
            "from the start".to_string()
        } else {
            format!(
                "from {} ({}%)",
                pages::size(page.start),
                page.start * 100 / page.total.max(1)
            )
        };
        let message = format!(
            "Read-only, a page at a time: {} {at}, of {}. Find searches this \
             page; its line numbers count from its own first line.",
            pages::size(page.end - page.start),
            pages::size(page.total),
        );
        // No gaps between the parts: a click anywhere on the strip goes.
        let strip = h_flex().w_full().h(px(6.)).children((0..PARTS).map(|part| {
            let (from, to) = (page.total * part / PARTS, page.total * (part + 1) / PARTS);
            let shown = from < page.end && to > page.start;
            div()
                .id(("page-strip", part as usize))
                .flex_1()
                .h_full()
                .cursor_pointer()
                .bg(color.opacity(if shown { 0.9 } else { 0.25 }))
                .hover(|this| this.bg(color.opacity(0.6)))
                .on_click(Self::page_listener(
                    id,
                    PageAt::Fraction(part as f64 / PARTS as f64),
                    cx,
                ))
        }));
        v_flex()
            .w_full()
            .px_3()
            .py_1()
            .gap_1()
            .bg(color.opacity(0.15))
            .border_b_1()
            .border_color(color.opacity(0.5))
            .text_sm()
            .child(
                h_flex()
                    .gap_2()
                    .child(div().flex_1().child(message))
                    .child(
                        Button::new("first-page")
                            .label("First")
                            .xsmall()
                            .ghost()
                            .disabled(page.is_first())
                            .on_click(Self::page_listener(id, PageAt::First, cx)),
                    )
                    .child(
                        Button::new("previous-page")
                            .label("Previous")
                            .xsmall()
                            .disabled(page.is_first())
                            .on_click(Self::page_listener(id, PageAt::Previous, cx)),
                    )
                    .child(
                        Button::new("next-page")
                            .label("Next")
                            .xsmall()
                            .disabled(page.is_last())
                            .on_click(Self::page_listener(id, PageAt::Next, cx)),
                    )
                    .child(
                        Button::new("last-page")
                            .label("Last")
                            .xsmall()
                            .ghost()
                            .disabled(page.is_last())
                            .on_click(Self::page_listener(id, PageAt::Last, cx)),
                    ),
            )
            .child(strip)
            .into_any_element()
    }

    /// The editor, and for Markdown its preview beside it or instead of it.
    fn render_tab_body(&self, tab: &EditorTab, cx: &mut Context<Self>) -> AnyElement {
        let state = tab.state.clone();
        let has_block_comment = tab
            .language
            .as_ref()
            .is_some_and(|l| l.block_comment.is_some());
        let editor = || {
            // The editor's own right-click menu opens when the button is
            // let go, and not at all while any popover is open in any window
            // (the memory popup or a dropdown left open in another project's
            // window): so it gets nothing to show, and the menu below opens
            // on the press instead, as the project tree's does. The press
            // still places the caret first, unless it is in the selection.
            // The element sets the state's read-only flag at every render:
            // without this, a read-only tab took typing.
            Editor::new(&tab.state)
                .readonly(tab.read_only)
                .bordered(false)
                .h_full()
                .context_menu(|menu, _, _| menu)
        };
        let remote_host = self.remote_host;
        let context_menu = {
            // Weak: the element keeps this closure, so a strong handle here
            // would be a cycle that never frees the buffer (nor the language
            // server its providers hold).
            let state = state.downgrade();
            move |menu: PopupMenu, window: &mut Window, cx: &mut Context<PopupMenu>| {
                let Some(state) = state.upgrade() else {
                    return menu;
                };
                let selection = !state.read(cx).selected_range().is_empty();
                let remote_host = remote_host;
                // Paused in a debug session (here or in another window).
                let paused = cx
                    .try_global::<crate::debugger::DebugState>()
                    .is_some_and(|s| s.execution.is_some());
                // Its commands go to the editor (Copy copies its selection),
                // which is not on the menu's own way up to the window.
                let menu = menu.action_context(state.read(cx).focus_handle(cx));
                let menu = editing_menu(menu, state.read(cx).context_menu_capabilities())
                    .separator()
                    .menu("Go to Declaration", Box::new(GoToDefinition))
                    .menu("Find Usages", Box::new(FindUsages))
                    .menu("Quick Documentation", Box::new(ShowHover))
                    .menu("Parameter Info", Box::new(ParameterInfo))
                    .submenu("Refactor", window, cx, {
                        let focus = state.read(cx).focus_handle(cx);
                        move |sub, _, _| {
                            sub.action_context(focus.clone())
                                .menu("Rename…", Box::new(RenameSymbol))
                                .menu("Show Code Actions", Box::new(ToggleCodeActions))
                        }
                    })
                    .separator()
                    .menu(
                        if selection {
                            "Reformat Lines"
                        } else {
                            "Reformat File"
                        },
                        Box::new(crate::lsp::FormatDocument),
                    )
                    .menu("Optimize Imports", Box::new(OptimizeImports))
                    .menu("Auto-Indent Lines", Box::new(AutoIndentLines))
                    .menu("Comment with Line Comment", Box::new(ToggleLineComment));
                let menu = if has_block_comment {
                    menu.menu("Comment with Block Comment", Box::new(ToggleBlockComment))
                } else {
                    menu
                };
                let menu = if paused {
                    menu.separator()
                        .menu("Add to Watches", Box::new(crate::debugger::AddToWatches))
                } else {
                    menu
                };
                menu.separator()
                    .menu("Copy Reference (path:line)", Box::new(CopyReference))
                    .separator()
                    .menu("Git: Show Changes", Box::new(ShowGitDiff))
                    .menu("Git: Rollback Lines", Box::new(RollbackLines))
                    .menu("Git: Resolve Conflicts…", Box::new(ResolveConflicts))
                    .menu("Git: Show History", Box::new(ShowGitHistory))
                    .when_some(remote_host, |menu, host| {
                        menu.menu(format!("Git: Open on {host}"), Box::new(OpenOnRemote))
                            .menu(format!("Git: Copy {host} Link"), Box::new(CopyRemoteLink))
                    })
                    .menu("Local History…", Box::new(ShowLocalHistory))
                    .separator()
                    .menu("Compare with Clipboard", Box::new(CompareWithClipboard))
                    .menu("Compare with File…", Box::new(CompareWithFile))
            }
        };
        // A click in the gutter's icon or line number column toggles a
        // breakpoint; a right click on one edits its condition.
        let on_gutter = {
            let (state, path) = (tab.state.clone(), tab.path.clone());
            Rc::new(cx.listener(move |_, event: &MouseDownEvent, window, cx| {
                let right = event.button == MouseButton::Right;
                if !right && (event.button != MouseButton::Left || event.click_count != 1) {
                    return;
                }
                let Some(hit) = state.read(cx).hit_test(event.position) else {
                    return;
                };
                let InputHitArea::Gutter {
                    column: Some(GutterColumn::Icons | GutterColumn::LineNumbers),
                    ..
                } = hit.area
                else {
                    return;
                };
                let Some(row) = hit.row else { return };
                if right {
                    // Without a breakpoint, the editor's own menu shows.
                    if !crate::debugger::has_breakpoint(&path, row as u32, cx) {
                        return;
                    }
                    let pane = cx.entity().downgrade();
                    let changed = path.clone();
                    crate::debugger::edit_breakpoint(
                        path.clone(),
                        row as u32,
                        window,
                        cx,
                        move |_, cx| {
                            _ = pane.update(cx, |_, cx| {
                                cx.emit(EditorPaneEvent::BreakpointsChanged(changed.clone()))
                            });
                        },
                    );
                    cx.stop_propagation();
                    return;
                }
                crate::debugger::toggle_breakpoint(&path, row as u32, cx);
                cx.emit(EditorPaneEvent::BreakpointsChanged(path.clone()));
                cx.stop_propagation();
            }))
        };
        let signature = tab.signature.clone().map(|s| (s, tab.state.downgrade()));
        // The line at the column the code style lets lines reach.
        let margin = tab
            .style
            .max_line_length
            .filter(|_| Settings::global(cx).right_margin && !tab.large)
            .map(|column| {
                let theme = cx.theme();
                (
                    column,
                    tab.state.downgrade(),
                    theme.border,
                    theme.mono_font_family.clone(),
                    theme.mono_font_size,
                )
            });
        let editor = move || {
            let on_gutter = on_gutter.clone();
            div()
                .relative()
                .size_full()
                // The menu's layer is under the editor: the editor's own
                // press handling (the caret to the click) still runs first,
                // and Shift+F10 in the editor keeps meaning what the keymap
                // says (Rerun Task) instead of opening this menu.
                .child(
                    div()
                        .id(("editor-menu", state.entity_id()))
                        .absolute()
                        .size_full()
                        .context_menu(context_menu.clone()),
                )
                .child(editor())
                .children(margin.clone().map(|(column, state, color, family, size)| {
                    margin_line(column, state, color, family, size)
                }))
                .children(
                    signature
                        .clone()
                        .map(|(signature, state)| crate::signature::popup(signature, state)),
                )
                .capture_any_mouse_down(move |event, window, cx| on_gutter(event, window, cx))
        };
        let markdown = match &tab.preview {
            Some(Preview::Image(view)) if tab.image_only => return view.clone().into_any_element(),
            Some(Preview::Image(_) | Preview::Table(_)) => {
                let view: AnyView = match &tab.preview {
                    Some(Preview::Table(view)) => view.clone().into(),
                    Some(Preview::Image(view)) => view.clone().into(),
                    _ => unreachable!(),
                };
                let body = match tab.layout {
                    PreviewLayout::Editor => div().size_full().child(editor()).into_any_element(),
                    PreviewLayout::Preview => view.into_any_element(),
                    PreviewLayout::Split => h_flex()
                        .size_full()
                        .child(div().flex_1().min_w_0().h_full().child(editor()))
                        .child(div().w(px(1.)).h_full().bg(cx.theme().border))
                        .child(div().flex_1().min_w_0().h_full().child(view))
                        .into_any_element(),
                };
                // The preview's own toolbar is at its top: there, the
                // switcher sits below it.
                // A table's toolbar leaves room for it on its right.
                let below_toolbar = tab.layout != PreviewLayout::Editor
                    && !matches!(tab.preview, Some(Preview::Table(_)));
                let switcher = self.render_layout_switcher(tab, cx);
                return div()
                    .relative()
                    .size_full()
                    .child(body)
                    .child(
                        div()
                            .absolute()
                            .left_0()
                            .right_0()
                            .top_0()
                            .when(below_toolbar, |this| this.top_8())
                            .child(switcher),
                    )
                    .into_any_element();
            }
            Some(Preview::Markdown(preview)) => Some(preview),
            None => None,
        };
        let Some(preview) = markdown else {
            if crate::web_preview::is_web_page(&tab.path) {
                return div()
                    .relative()
                    .size_full()
                    .child(editor())
                    .child(Self::render_browser_buttons(cx))
                    .into_any_element();
            }
            if tab.language.as_ref().is_some_and(|l| l.id == "sql") {
                let text = div()
                    .relative()
                    .size_full()
                    .child(editor())
                    .child(Self::render_sql_buttons(&tab.path, cx));
                let Some((results, _)) = &tab.results else {
                    return text.into_any_element();
                };
                // The statements above a third, their rows below; the
                // border between them moves.
                return v_resizable(("sql-results", tab.id as usize))
                    .child(
                        resizable_panel()
                            .size_range(px(60.)..Pixels::MAX)
                            .flex_basis(px(0.))
                            .flex_grow(1.)
                            .child(text),
                    )
                    .child(
                        resizable_panel()
                            .size_range(px(80.)..Pixels::MAX)
                            .flex_basis(px(0.))
                            .flex_grow(2.)
                            .child(results.clone()),
                    )
                    .into_any_element();
            }
            return editor().into_any_element();
        };
        let (background, border) = (cx.theme().background, cx.theme().border);
        let dir = tab.path.parent().map(Path::to_path_buf).unwrap_or_default();
        let this = cx.entity().downgrade();
        let rendered = div().size_full().px_6().py_4().bg(background).child(
            TextView::new(preview)
                .scrollable(true)
                .selectable(true)
                .image_source({
                    let dir = dir.clone();
                    move |uri| match local_target(&dir, uri.as_ref()) {
                        Some(path) => ImageSource::from(path),
                        None => ImageSource::from(uri.clone()),
                    }
                })
                .on_link_click(move |link, _, window, cx| match local_target(&dir, link) {
                    Some(path) => {
                        _ = this.update(cx, |pane, cx| {
                            pane.open(&path, window, cx);
                        });
                    }
                    None => cx.open_url(link),
                }),
        );
        let switcher = self.render_layout_switcher(tab, cx);
        let body = match tab.layout {
            PreviewLayout::Editor => div().size_full().child(editor()).into_any_element(),
            PreviewLayout::Preview => rendered.into_any_element(),
            PreviewLayout::Split => h_flex()
                .size_full()
                .child(div().flex_1().min_w_0().h_full().child(editor()))
                .child(div().w(px(1.)).h_full().bg(border))
                .child(div().flex_1().min_w_0().h_full().child(rendered))
                .into_any_element(),
        };
        div()
            .relative()
            .size_full()
            .child(body)
            .child(switcher)
            .into_any_element()
    }

    /// A web page's buttons: Preview in Browser and Open in Browser.
    /// Run (Ctrl+Enter, Cmd+Enter on macOS) on the file's database, and the
    /// Databases window.
    fn render_sql_buttons(path: &Path, cx: &mut Context<Self>) -> impl IntoElement {
        use gpui_kit::assets::IconName;
        let target = cx
            .try_global::<crate::databases::SqlTarget>()
            .cloned()
            .unwrap_or_default();
        let name = target.connection_for(path);
        h_flex()
            .absolute()
            .top_1()
            .right_4()
            .gap_0p5()
            .p_0p5()
            .rounded_md()
            .border_1()
            .border_color(cx.theme().border)
            .bg(cx.theme().background)
            .child(
                Button::new("sql-run")
                    .icon(IconName::Play)
                    .label(name.clone().unwrap_or_else(|| "No database".into()))
                    .xsmall()
                    .ghost()
                    .tooltip(format!(
                        "Run the statement at the caret, or the selected ones ({})",
                        crate::shortcuts::action_key(&crate::workspace::RunSql, cx)
                    ))
                    .on_click(|_, window, cx| {
                        window.dispatch_action(Box::new(crate::workspace::RunSql), cx)
                    }),
            )
            .child(
                Button::new("sql-databases")
                    .icon(IconName::Database)
                    .xsmall()
                    .ghost()
                    .tooltip("Databases: choose where .sql files run")
                    .on_click(|_, window, cx| {
                        window.dispatch_action(Box::new(crate::workspace::ToggleDatabases), cx)
                    }),
            )
    }

    fn render_browser_buttons(cx: &mut Context<Self>) -> impl IntoElement {
        use gpui_kit::assets::IconName;
        h_flex()
            .absolute()
            .top_1()
            .right_4()
            .gap_0p5()
            .p_0p5()
            .rounded_md()
            .border_1()
            .border_color(cx.theme().border)
            .bg(cx.theme().background)
            .child(
                Button::new("web-preview")
                    .icon(IconName::Globe)
                    .xsmall()
                    .ghost()
                    .tooltip(format!(
                        "Preview in Browser ({}): served from the project, reloads on changes",
                        crate::shortcuts::action_key(&crate::workspace::PreviewInBrowser, cx)
                    ))
                    .on_click(|_, window, cx| {
                        window.dispatch_action(Box::new(crate::workspace::PreviewInBrowser), cx)
                    }),
            )
            .child(
                Button::new("web-open")
                    .icon(IconName::ExternalLink)
                    .xsmall()
                    .ghost()
                    .tooltip("Open in Browser: the file itself")
                    .on_click(|_, window, cx| {
                        window.dispatch_action(Box::new(crate::workspace::OpenInBrowser), cx)
                    }),
            )
    }

    fn render_layout_switcher(&self, tab: &EditorTab, cx: &mut Context<Self>) -> impl IntoElement {
        let id = tab.id;
        use gpui_kit::assets::IconName;
        let table = matches!(tab.preview, Some(Preview::Table(_)));
        let (split, preview) = if table {
            ("Text and table", "Table only")
        } else {
            ("Editor and preview", "Preview only")
        };
        let button =
            |key: &'static str, icon: IconName, tip: &'static str, layout: PreviewLayout| {
                Button::new(key)
                    .icon(icon)
                    .xsmall()
                    .ghost()
                    .selected(tab.layout == layout)
                    .tooltip(tip)
                    .on_click(cx.listener(move |pane, _, window, cx| {
                        pane.set_layout(id, layout, window, cx)
                    }))
            };
        h_flex()
            .absolute()
            .top_1()
            .right_4()
            .gap_0p5()
            .p_0p5()
            .rounded_md()
            .border_1()
            .border_color(cx.theme().border)
            .bg(cx.theme().background)
            .child(button(
                "md-editor",
                IconName::SquarePen,
                "Editor only",
                PreviewLayout::Editor,
            ))
            .child(button(
                "md-split",
                IconName::Columns2,
                split,
                PreviewLayout::Split,
            ))
            .child(button(
                "md-preview",
                IconName::Eye,
                preview,
                PreviewLayout::Preview,
            ))
    }

    /// After an edit: the preview follows once typing pauses, and only if
    /// it is on screen. One that is not catches up when it is shown
    /// (`refresh_shown_previews`).
    fn schedule_preview(&mut self, id: u64, cx: &mut Context<Self>) {
        let shown = self.shown_tabs();
        let Some(tab) = self.tabs.iter_mut().find(|t| t.id == id) else {
            return;
        };
        if !tab.preview_in_layout() || !shown.contains(&id) {
            tab.preview_task = None;
            return;
        }
        tab.preview_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(PREVIEW_DELAY).await;
            _ = this.update(cx, |this, cx| {
                if let Some(tab) = this.tabs.iter_mut().find(|t| t.id == id) {
                    tab.refresh_preview(cx);
                }
            });
        }));
    }

    /// The tabs shown, one for each group.
    fn shown_tabs(&self) -> Vec<u64> {
        let groups = if self.split.is_some() { 2 } else { 1 };
        (0..groups)
            .filter_map(|group| self.shown_tab(group))
            .map(|ix| self.tabs[ix].id)
            .collect()
    }

    /// Brings up to date a preview about to be drawn that is behind its
    /// text: one just shown again (another tab or layout before), or one
    /// that was hidden while it changed. Not one that waits for typing to
    /// pause.
    fn refresh_shown_previews(&mut self, cx: &mut Context<Self>) {
        for id in self.shown_tabs() {
            if let Some(tab) = self.tabs.iter_mut().find(|t| t.id == id)
                && tab.preview_in_layout()
                && tab.preview_version != tab.version
                && tab.preview_task.is_none()
            {
                tab.refresh_preview(cx);
            }
        }
    }

    fn set_layout(
        &mut self,
        id: u64,
        layout: PreviewLayout,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(tab) = self.tabs.iter_mut().find(|t| t.id == id) {
            tab.layout = layout;
            if layout != PreviewLayout::Preview {
                tab.state.update(cx, |state, cx| state.focus(window, cx));
            }
            cx.notify();
        }
    }

    /// Whether the active tab has a preview to show.
    pub fn active_has_preview(&self) -> bool {
        self.tabs
            .get(self.active)
            .is_some_and(|t| t.preview.is_some() && !t.image_only)
    }

    /// Shows the active Markdown file's preview, beside the editor if it
    /// was hidden; already showing, the preview alone.
    pub fn show_preview(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tab) = self
            .tabs
            .get(self.active)
            .filter(|t| t.preview.is_some() && !t.image_only)
        else {
            return;
        };
        let next = if tab.layout == PreviewLayout::Editor {
            PreviewLayout::Split
        } else {
            PreviewLayout::Preview
        };
        self.set_layout(tab.id, next, window, cx);
    }

    pub fn toggle_preview(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.on_toggle_preview(&TogglePreview, window, cx);
    }

    /// Ctrl+Shift+M on a Markdown file: editor, then side by side, then
    /// preview only.
    fn on_toggle_preview(
        &mut self,
        _: &TogglePreview,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(tab) = self
            .tabs
            .get(self.active)
            .filter(|t| t.preview.is_some() && !t.image_only)
        else {
            return;
        };
        let next = match tab.layout {
            PreviewLayout::Editor => PreviewLayout::Split,
            PreviewLayout::Split => PreviewLayout::Preview,
            PreviewLayout::Preview => PreviewLayout::Editor,
        };
        self.set_layout(tab.id, next, window, cx);
    }

    fn render_empty(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let row = |label: &'static str, command: &str| {
            h_flex()
                .gap_3()
                .justify_between()
                .w(px(320.))
                .child(div().text_color(theme.muted_foreground).child(label))
                .child(Kbd::label(crate::shortcuts::key(command, cx)))
        };
        // Centered between two spacers, not by justify_center: with too
        // little room the spacers shrink to nothing and the list starts at
        // the pane's top, clipped below, where centering spilled it over
        // the title bar.
        v_flex()
            .size_full()
            .items_center()
            .overflow_hidden()
            .child(div().flex_1())
            .child(
                v_flex()
                    .flex_shrink_0()
                    .gap_2()
                    .text_sm()
                    .child(row("Go to File", "go-to-file"))
                    .child(row("Recent Files", "recent-files"))
                    .child(row("Find in Files", "find-in-files"))
                    .child(row("Find Action", "find-action"))
                    .child(row("Run Task", "run-task"))
                    .child(row("Terminal", "toggle-terminal"))
                    .child(row("Documentation", "toggle-docs")),
            )
            .child(div().flex_1())
    }
}

impl Render for EditorPane {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.refresh_shown_previews(cx);
        let content = match self.split {
            _ if self.tabs.is_empty() => self.render_empty(cx).into_any_element(),
            None => self.render_group(0, cx),
            Some(axis) => {
                // Their own names: the sizes of one way are not the other's.
                let panels = match axis {
                    Axis::Horizontal => h_resizable("editor-split-h"),
                    Axis::Vertical => v_resizable("editor-split-v"),
                };
                let group = |group: u8, pane: &Self, cx: &mut Context<Self>| {
                    resizable_panel()
                        .size_range(px(120.)..Pixels::MAX)
                        .child(pane.render_group(group, cx))
                };
                panels
                    .child(group(0, self, cx))
                    .child(group(1, self, cx))
                    .into_any_element()
            }
        };

        let sql = self
            .tabs
            .get(self.active)
            .and_then(|t| t.language.as_ref())
            .is_some_and(|l| l.id == "sql");
        v_flex()
            .id("editor-pane")
            .key_context(if sql { "CodeEditor SqlFile" } else { CONTEXT })
            .track_focus(&self.focus_handle)
            .on_action(cx.listener(Self::on_save))
            .on_action(cx.listener(Self::on_hide_parameter_info))
            .on_action(cx.listener(Self::on_save_all))
            .on_action(cx.listener(Self::on_close_tab))
            .on_action(cx.listener(Self::on_close_others))
            .on_action(cx.listener(Self::on_close_all))
            .on_action(cx.listener(Self::on_next_tab))
            .on_action(cx.listener(Self::on_previous_tab))
            .on_action(cx.listener(Self::on_toggle_line_comment))
            .on_action(cx.listener(Self::on_toggle_block_comment))
            .on_action(cx.listener(Self::on_auto_indent))
            .on_action(cx.listener(Self::on_duplicate_line))
            .on_action(cx.listener(Self::on_delete_line))
            .on_action(cx.listener(Self::on_move_line_up))
            .on_action(cx.listener(Self::on_move_line_down))
            .on_action(cx.listener(Self::on_go_to_line))
            .on_action(cx.listener(Self::on_toggle_preview))
            .on_action(cx.listener(Self::on_join_lines))
            .on_action(cx.listener(Self::on_toggle_case))
            .on_action(cx.listener(Self::on_sort_lines))
            .on_action(cx.listener(Self::on_next_file_page))
            .on_action(cx.listener(Self::on_previous_file_page))
            .on_action(cx.listener(Self::on_start_new_line))
            .on_action(cx.listener(Self::on_start_new_line_above))
            .on_action(cx.listener(Self::on_copy))
            .on_action(cx.listener(Self::on_cut_line))
            .on_action(cx.listener(Self::on_tab_forward))
            .on_action(cx.listener(Self::on_tab_backward))
            // Copy and Cut with a selection are the text widget's own: the
            // clipboard history reads the clipboard once they are done.
            .capture_action(|_: &CopyText, _, cx| cx.defer(crate::clipboard_history::record))
            .capture_action(|_: &CutText, _, cx| cx.defer(crate::clipboard_history::record))
            .on_action(cx.listener(Self::on_paste_line))
            .on_action(cx.listener(Self::on_next_problem))
            .on_action(cx.listener(Self::on_next_change))
            .on_action(cx.listener(Self::on_previous_change))
            .on_action(cx.listener(Self::on_rollback_lines))
            .on_action(cx.listener(Self::on_previous_problem))
            .on_action(cx.listener(Self::on_collapse))
            .on_action(cx.listener(Self::on_expand))
            .on_action(cx.listener(Self::on_collapse_all))
            .on_action(cx.listener(Self::on_expand_all))
            .on_action(cx.listener(Self::on_toggle_soft_wrap))
            .on_action(cx.listener(Self::on_reopen_closed_tab))
            .on_action(cx.listener(Self::on_smart_home))
            .on_action(cx.listener(Self::on_smart_home_select))
            .on_action(cx.listener(Self::on_smart_backspace))
            .on_action(cx.listener(Self::on_smart_enter))
            .on_action(cx.listener(Self::on_go_to_matching_bracket))
            .on_action(cx.listener(Self::on_add_caret_above))
            .on_action(cx.listener(Self::on_add_caret_below))
            .on_action(cx.listener(Self::on_select_next_occurrence))
            .on_action(cx.listener(Self::on_unselect_occurrence))
            .on_action(cx.listener(Self::on_select_all_occurrences))
            .on_action(cx.listener(Self::on_expand_selection))
            .on_action(cx.listener(Self::on_shrink_selection))
            .on_action(cx.listener(Self::on_select_page_up))
            .on_action(cx.listener(Self::on_select_page_down))
            .on_action(cx.listener(Self::on_scroll_line_up))
            .on_action(cx.listener(Self::on_scroll_line_down))
            .capture_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
                if event.keystroke.key == "escape" {
                    this.escape_pressed(cx);
                }
            }))
            .on_action(cx.listener(Self::on_find))
            .on_action(cx.listener(Self::on_replace))
            .on_action(cx.listener(Self::on_find_next))
            .on_action(cx.listener(Self::on_find_previous))
            .on_action(cx.listener(Self::on_close_find))
            // The mouse's back and forward buttons.
            .on_mouse_down(
                MouseButton::Navigate(NavigationDirection::Back),
                cx.listener(|pane, _, window, cx| pane.navigate(true, window, cx)),
            )
            .on_mouse_down(
                MouseButton::Navigate(NavigationDirection::Forward),
                cx.listener(|pane, _, window, cx| pane.navigate(false, window, cx)),
            )
            .on_action(cx.listener(Self::on_copy_path))
            .on_action(cx.listener(Self::on_copy_relative_path))
            .on_action(cx.listener(Self::on_copy_reference))
            .on_action(cx.listener(Self::on_split_right))
            .on_action(cx.listener(Self::on_split_down))
            .on_action(cx.listener(Self::on_move_tab_to_other_group))
            .on_action(cx.listener(Self::on_focus_other_group))
            .on_action(cx.listener(Self::on_unsplit))
            .size_full()
            .bg(cx.theme().background)
            .child(div().flex_1().min_h_0().child(content))
    }
}

impl EditorPane {
    /// One group of the editor: its tab bar, and the tab it shows.
    fn render_group(&self, group: u8, cx: &mut Context<Self>) -> AnyElement {
        let active = group == self.active_group();
        let bar = div()
            .w_full()
            .border_b_1()
            .border_color(cx.theme().border)
            // The group the keyboard is not in is the paler one.
            .when(self.split.is_some() && !active, |this| this.opacity(0.6))
            .child(self.render_tab_bar(group, cx));
        let body = self.shown_tab(group).map(|ix| {
            let tab = &self.tabs[ix];
            let banner = self.render_banner(tab, cx);
            let find_bar = active.then(|| self.render_find_bar(cx)).flatten();
            v_flex()
                .flex_1()
                .min_h_0()
                // A click here: the commands act on this group's tab from
                // now on. It leaves one caret; with Alt it adds one.
                .capture_any_mouse_down(cx.listener(
                    move |this, event: &MouseDownEvent, window, cx| {
                        this.activate_group(group, window, cx);
                        if let Some(tab) = this.tabs.get_mut(this.active) {
                            tab.multi = event.modifiers.alt;
                        }
                    },
                ))
                .children(banner)
                .children(find_bar)
                .child(
                    div()
                        .flex_1()
                        .min_h_0()
                        .child(self.render_tab_body(tab, cx)),
                )
        });
        v_flex()
            // Its own name: both groups draw the same parts in one frame.
            .id(("editor-group", group as usize))
            .size_full()
            .child(bar)
            .children(body)
            .into_any_element()
    }
}

/// A link or image in a Markdown file that points at a local file: a
/// relative path (without `#fragment` or `?query`) or a `file://` URL.
fn local_target(dir: &Path, link: &str) -> Option<PathBuf> {
    if link.starts_with('#') || link.is_empty() {
        return None;
    }
    let path = if let Some(rest) = link.strip_prefix("file://") {
        PathBuf::from(rest)
    } else if link.contains("://") || link.starts_with("mailto:") || link.starts_with("data:") {
        return None;
    } else {
        let link = link.split(['#', '?']).next().unwrap_or(link);
        dir.join(link)
    };
    path.exists().then_some(path)
}

// ------------------------------------------------------------------ loading

struct Loaded {
    text: String,
    crlf: bool,
    encoding: encoding::FileEncoding,
    read_only: bool,
    large: bool,
    /// Long lines were broken for showing: see [`break_long_lines`].
    broken_lines: bool,
    /// Not large, with a line over [`WRAP_LINE`].
    long_lines: bool,
    /// The part of the file read, when it is too large to read whole.
    page: Option<Page>,
    mtime: Option<SystemTime>,
}

/// Where the right margin is drawn: `column` characters of `space` width
/// from the text's left edge, moved by the horizontal scroll; `None` when
/// that is under the gutter or past the right edge.
fn margin_x(
    left: Pixels,
    scroll: Pixels,
    space: Pixels,
    column: usize,
    right: Pixels,
) -> Option<Pixels> {
    let x = left + scroll + space * column as f32;
    (x > left && x < right).then_some(x)
}

/// A text's hash, to tell whether a tab still holds what was saved.
fn text_hash(text: &str) -> u64 {
    use std::hash::{Hash as _, Hasher as _};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    text.hash(&mut hasher);
    hasher.finish()
}

#[cfg(test)]
mod margin_tests {
    use gpui_kit::px;

    #[test]
    fn the_margin_moves_with_the_text_and_hides_outside_it() {
        let at =
            |scroll: f32, column| super::margin_x(px(50.), px(scroll), px(8.), column, px(900.));
        assert_eq!(at(0., 80), Some(px(690.)));
        // Scrolled 100 px to the right, it moves left with the text.
        assert_eq!(at(-100., 80), Some(px(590.)));
        // Scrolled past it, or beyond the editor's right edge: not drawn.
        assert_eq!(at(-700., 80), None);
        assert_eq!(at(0., 120), None);
        assert_eq!(at(0., 0), None);
    }
}

#[cfg(test)]
mod long_line_tests {
    use super::break_long_lines;

    #[test]
    fn positions_from_the_index_match_counting() {
        use gpui_kit::component::input::{Rope, RopeExt as _};
        let text = Rope::from("aé😀b\n\nxyz é\r\nlast");
        for offset in 0..=text.len() {
            if text.is_char_boundary(offset) {
                assert_eq!(
                    super::position_at(&text, offset),
                    text.offset_to_position(offset),
                    "at {offset}"
                );
            }
        }
    }

    #[test]
    fn short_lines_are_kept_as_they_are() {
        let (text, broken) = break_long_lines("abc\ndef\n".into(), 3);
        assert_eq!((text.as_str(), broken), ("abc\ndef\n", false));
    }

    #[test]
    fn long_lines_are_broken_into_rows_at_character_boundaries() {
        let (text, broken) = break_long_lines("abcdefg\nhi\n".into(), 3);
        assert_eq!((text.as_str(), broken), ("abc\ndef\ng\nhi\n", true));
        // "é" is two bytes: no row ends inside it.
        let (text, _) = break_long_lines("aéééb".into(), 2);
        assert_eq!(text, "a\né\né\né\nb");
        // A character wider than a row is a row of its own.
        let (text, _) = break_long_lines("😀😀".into(), 2);
        assert_eq!(text, "😀\n😀");
    }

    #[test]
    fn a_large_file_of_one_long_line_opens_in_rows() {
        let dir = std::env::temp_dir().join(format!("devixar-long-line-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join(".phpcs-cache");
        let size = super::LARGE_FILE as usize + 1;
        std::fs::write(&path, "x".repeat(size)).unwrap();
        let loaded = super::load_file(&path, super::Reading::As(Default::default())).unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
        assert!(loaded.large && loaded.read_only && loaded.broken_lines);
        assert!(
            loaded
                .text
                .lines()
                .all(|line| line.len() <= super::LONG_LINE)
        );
        assert_eq!(loaded.text.replace('\n', "").len(), size);
    }

    #[test]
    fn a_very_long_line_makes_a_small_file_wrap() {
        let dir = std::env::temp_dir().join(format!("devixar-wrap-line-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (short, long) = (dir.join("short.js"), dir.join("long.js"));
        std::fs::write(&short, "x".repeat(super::WRAP_LINE)).unwrap();
        std::fs::write(&long, format!("a\n{}\n", "x".repeat(super::WRAP_LINE + 1))).unwrap();
        let load = |path| super::load_file(path, super::Reading::As(Default::default())).unwrap();
        let (short, long) = (load(&short), load(&long));
        std::fs::remove_dir_all(&dir).unwrap();
        assert!(!short.long_lines);
        // Kept as it is, and editable: it only wraps.
        assert!(long.long_lines && !long.read_only && !long.broken_lines);
    }

    #[test]
    fn a_file_over_the_limit_opens_a_page_at_a_time() {
        use super::pages::PageAt;
        let dir = std::env::temp_dir().join(format!("devixar-pages-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        // Sparse: nothing is written, and it reads as zero bytes.
        let path = dir.join("dump.bin");
        let file = std::fs::File::create(&path).unwrap();
        file.set_len(super::MAX_FILE + 1).unwrap();
        let err = super::load_file(&path, super::Reading::As(Default::default()))
            .err()
            .expect("binary");
        assert!(err.contains("binary"), "{err}");
        // 20 MB of lines, "é" in each: three pages.
        let path = dir.join("big.log");
        let text: String = (0..200_000)
            .map(|n| format!("{n:09} é {}\n", "x".repeat(86)))
            .collect();
        std::fs::write(&path, &text).unwrap();
        let reading = super::Reading::Detect(Default::default());
        let load = |at, current| super::load_page(&path, reading, at, current).unwrap();
        let first = load(PageAt::First, None);
        let page = first.page.unwrap();
        assert!(first.read_only && first.large && first.encoding.is_utf8());
        assert_eq!(first.text, text[..page.end as usize]);
        let next = load(PageAt::Next, Some(page));
        let second = next.page.unwrap();
        assert_eq!(next.text, text[second.start as usize..second.end as usize]);
        let back = load(PageAt::Previous, Some(second));
        assert_eq!(back.page, Some(page));
        let last = load(PageAt::Last, Some(page)).page.unwrap();
        assert_eq!(last.end, text.len() as u64);
        // Read again after the file grew: the same start, the new end.
        std::fs::write(&path, format!("{text}more\n")).unwrap();
        let again = load(PageAt::Same, Some(last));
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(again.page.unwrap().start, last.start);
        assert!(again.text.ends_with("more\n"));
    }
}

/// The right margin: a line over the editor at `column`. The widget draws
/// none, so this reads where its text is once it has been laid out.
/// The editing part of the editor's right-click menu, as the editor
/// component has it: go to the definition, code actions, the clipboard.
fn editing_menu(menu: PopupMenu, can: InputContextMenuCapabilities) -> PopupMenu {
    let enabled = !can.is_disabled();
    // A read-only file can still be read through: only what would change it
    // is off.
    let editable = enabled && !can.is_readonly();
    menu.menu_with_disabled(
        "Go to Definition",
        Box::new(GoToDefinition),
        !(enabled && can.has_definition()),
    )
    .menu_with_disabled(
        "Show Code Actions",
        Box::new(ToggleCodeActions),
        !(editable && can.has_code_actions()),
    )
    .separator()
    .menu_with_disabled("Cut", Box::new(CutText), !(editable && can.is_copyable()))
    .menu_with_disabled("Copy", Box::new(CopyText), !can.is_copyable())
    .menu_with_disabled("Paste", Box::new(PasteText), !editable)
    .separator()
    .menu("Select All", Box::new(SelectAll))
}

fn margin_line(
    column: usize,
    state: WeakEntity<EditorState>,
    color: Hsla,
    family: SharedString,
    font_size: Pixels,
) -> impl IntoElement {
    div()
        .absolute()
        .top_0()
        .left_0()
        .size_full()
        // The editor's font: a column is as wide as its space.
        .font_family(family)
        .text_size(font_size)
        .child(
            canvas(
                |_, _, _| (),
                move |_, _, window, cx| {
                    let Some(state) = state.upgrade() else {
                        return;
                    };
                    let state = state.read(cx);
                    let Some(origin) = state.text_origin_offset() else {
                        return;
                    };
                    let bounds = state.input_bounds();
                    let style = window.text_style();
                    let font = window.text_system().resolve_font(&style.font());
                    let font_size = style.font_size.to_pixels(window.rem_size());
                    let space = window.text_system().layout_width(font, font_size, ' ');
                    let left = bounds.left() + origin;
                    let Some(x) =
                        margin_x(left, state.scroll_offset().x, space, column, bounds.right())
                    else {
                        return;
                    };
                    window.paint_quad(fill(
                        Bounds::new(point(x, bounds.top()), size(px(1.), bounds.size.height)),
                        color,
                    ));
                },
            )
            .size_full(),
        )
}

/// Puts the caret at `position`, or as near as the text goes, without
/// taking the keyboard as the widget's own `set_cursor_position` does.
pub fn place_caret(state: &mut EditorState, position: Position, cx: &mut Context<EditorState>) {
    let last = state.text().lines_len().saturating_sub(1) as u32;
    let position = Position::new(position.line.min(last), position.character);
    let offset = state.text().position_to_offset(&position);
    state.set_selected_range(offset..offset, cx);
}

/// How a file's bytes are read as text.
#[derive(Clone, Copy)]
enum Reading {
    /// As what they say they are: UTF-8, or what their byte order mark
    /// names. Bytes that say nothing are read in the encoding given.
    Detect(encoding::FileEncoding),
    /// In the encoding the user chose.
    As(encoding::FileEncoding),
}

impl Reading {
    /// For opening a file, and for reading the file of `tab` again: one
    /// whose old encoding was chosen stays in it.
    fn detect(tab: Option<&EditorTab>, cx: &App) -> Self {
        let legacy = tab
            .map(|tab| tab.encoding)
            .filter(encoding::FileEncoding::is_legacy)
            .unwrap_or_else(|| {
                encoding::FileEncoding::legacy(&Settings::global(cx).legacy_encoding)
            });
        Reading::Detect(legacy)
    }
}

/// An image file's tab: no text, read-only; the viewer reads the file.
fn image_file(path: &Path) -> Result<Loaded, String> {
    let meta =
        std::fs::metadata(path).map_err(|e| format!("Could not open {}: {e}", path.display()))?;
    if meta.len() > image_view::MAX_IMAGE {
        return Err(format!(
            "{} is too large to show ({} MB).",
            path.display(),
            meta.len() / 1024 / 1024
        ));
    }
    Ok(Loaded {
        text: String::new(),
        crlf: false,
        encoding: Default::default(),
        read_only: true,
        large: false,
        broken_lines: false,
        long_lines: false,
        page: None,
        mtime: meta.modified().ok(),
    })
}

fn load_file(path: &Path, reading: Reading) -> Result<Loaded, String> {
    let meta =
        std::fs::metadata(path).map_err(|e| format!("Could not open {}: {e}", path.display()))?;
    if meta.is_dir() {
        return Err(format!("{} is a folder", path.display()));
    }
    if meta.len() > MAX_FILE {
        return load_page(path, reading, PageAt::First, None);
    }
    let bytes =
        std::fs::read(path).map_err(|e| format!("Could not read {}: {e}", path.display()))?;
    let encoding = match reading {
        Reading::As(encoding) => encoding.as_read(&bytes),
        Reading::Detect(legacy) => encoding::FileEncoding::detect(&bytes).unwrap_or(legacy),
    };
    let sample = &bytes[..bytes.len().min(8192)];
    if sample.contains(&0) && !encoding.is_wide() {
        return Err(format!("{} looks like a binary file.", path.display()));
    }
    // Bytes that are not text in the encoding would be lost by a save.
    let (text, wrong) = encoding.decode(&bytes);
    drop(bytes);
    let crlf = text.contains("\r\n");
    let text = if crlf {
        text.replace("\r\n", "\n")
    } else {
        text
    };
    let large = meta.len() > LARGE_FILE;
    // Read-only, so never written back: rows of the long lines are safe.
    let (text, broken_lines) = if large {
        break_long_lines(text, LONG_LINE)
    } else {
        (text, false)
    };
    let long_lines = !large && text.split('\n').any(|line| line.len() > WRAP_LINE);
    Ok(Loaded {
        text,
        crlf,
        encoding,
        read_only: wrong || large,
        large,
        broken_lines,
        long_lines,
        page: None,
        mtime: meta.modified().ok(),
    })
}

/// The page `at` of a file too large to hold, from the page shown:
/// whole lines of up to [`pages::PAGE`] bytes, read-only.
fn load_page(
    path: &Path,
    reading: Reading,
    at: PageAt,
    current: Option<Page>,
) -> Result<Loaded, String> {
    let fail = |e: std::io::Error| format!("Could not read {}: {e}", path.display());
    let mut file = std::fs::File::open(path).map_err(fail)?;
    let meta = file.metadata().map_err(fail)?;
    let total = meta.len();
    // What the file is in, by its start, whatever page is shown.
    let head = pages::read_range(&mut file, 0, total.min(64 * 1024)).map_err(fail)?;
    let encoding = match reading {
        Reading::As(encoding) => encoding.as_read(&head),
        Reading::Detect(legacy) => encoding::FileEncoding::detect(&head)
            .or_else(|| {
                // UTF-8 cut inside a character at the sample's end.
                std::str::from_utf8(&head)
                    .err()
                    .filter(|err| err.error_len().is_none())
                    .map(|_| Default::default())
            })
            .unwrap_or(legacy),
    };
    if head[..head.len().min(8192)].contains(&0) && !encoding.is_wide() {
        return Err(format!("{} looks like a binary file.", path.display()));
    }
    let layout = pages::Layout {
        newline: encoding.newline(),
        utf8: encoding.is_utf8(),
    };
    let page = pages::locate(&mut file, total, at, current, layout).map_err(fail)?;
    let bytes = pages::read_range(&mut file, page.start, page.end).map_err(fail)?;
    let (text, _) = encoding.decode(&bytes);
    drop(bytes);
    let crlf = text.contains("\r\n");
    let text = if crlf {
        text.replace("\r\n", "\n")
    } else {
        text
    };
    let (text, broken_lines) = break_long_lines(text, LONG_LINE);
    Ok(Loaded {
        text,
        crlf,
        encoding,
        read_only: true,
        large: true,
        broken_lines,
        long_lines: false,
        page: Some(page),
        mtime: meta.modified().ok(),
    })
}

/// The tab's file read again: its page, for a file shown in pages.
fn read_again(tab: &EditorTab, reading: Reading) -> Result<Loaded, String> {
    match tab.page {
        Some(page) => load_page(&tab.path, reading, PageAt::Same, Some(page)),
        None => load_file(&tab.path, reading),
    }
}

/// `text` with every line longer than `max` bytes broken into rows of at
/// most `max` bytes (at a character boundary), and whether any was. A single
/// line of megabytes (minified code, a cache file) freezes the window: the
/// text widget shapes and paints a line whole on every frame.
fn break_long_lines(text: String, max: usize) -> (String, bool) {
    if text.split('\n').all(|line| line.len() <= max) {
        return (text, false);
    }
    let mut out = String::with_capacity(text.len() + text.len() / max + 1);
    for (ix, mut line) in text.split('\n').enumerate() {
        if ix > 0 {
            out.push('\n');
        }
        while line.len() > max {
            let mut end = max;
            while !line.is_char_boundary(end) {
                end -= 1;
            }
            if end == 0 {
                // A character wider than `max`: a row of its own.
                end = line.chars().next().map_or(line.len(), char::len_utf8);
            }
            out.push_str(&line[..end]);
            line = &line[end..];
            if line.is_empty() {
                break;
            }
            out.push('\n');
        }
        out.push_str(line);
    }
    (out, true)
}

/// The caret's line and character, as `cursor_position()` gives them.
pub fn caret_position(state: &EditorState) -> Position {
    position_at(state.text(), state.cursor())
}

/// The line and character at byte `offset`, as `offset_to_position` gives
/// them, but from the rope's index: that one counts the characters of the
/// line before `offset`, milliseconds in a line of megabytes, at every caret
/// blink.
pub fn position_at(text: &Rope, offset: usize) -> Position {
    let point = text.offset_to_point(offset);
    let start = text.line_start_offset(point.row);
    let character = text.byte_to_char_idx(start + point.column) - text.byte_to_char_idx(start);
    Position::new(point.row as u32, character as u32)
}

/// Whether a file's long lines wrap, by the `soft_wrap` setting: "all"
/// files, "off", or (anything else) "text": Markdown and plain text, where a
/// paragraph is one line.
fn wraps(setting: &str, path: &Path, language: Option<&LanguageDef>) -> bool {
    match setting {
        "all" => true,
        "off" => false,
        _ => {
            language.is_some_and(|language| language.id == "markdown")
                || path
                    .extension()
                    .and_then(|ext| ext.to_str())
                    .is_some_and(|ext| {
                        ["txt", "text", "rst", "adoc"].contains(&ext.to_ascii_lowercase().as_str())
                    })
        }
    }
}

/// The indentation of the file at `path` in the project at `root`: its code
/// style, or else what its text uses.
pub fn indent_of(
    path: &Path,
    root: &Path,
    language: Option<&crate::languages::LanguageDef>,
    text: &str,
    cx: &App,
) -> TabSize {
    let settings = Settings::global(cx);
    let style = code_style::resolve(path, root, language, &settings.code_style);
    TabSize {
        tab_size: style.indent_size.unwrap_or(settings.tab_size),
        hard_tabs: style.hard_tabs.unwrap_or_else(|| indented_with_tabs(text)),
    }
}

fn indented_with_tabs(text: &str) -> bool {
    let (mut tabs, mut spaces) = (0, 0);
    for line in text.lines().take(500) {
        if line.starts_with('\t') {
            tabs += 1;
        } else if line.starts_with("  ") {
            spaces += 1;
        }
    }
    tabs > spaces
}

/// Files that change Devixar itself when saved: the settings, the keymap and
/// interface themes.
fn applied_on_save(path: &Path) -> bool {
    path == crate::settings::settings_path()
        || path == crate::keymap::keymap_path()
        || path == crate::snippet::path()
        || path.starts_with(crate::themes::themes_dir())
}
