//! The editor area: one tab per open file.

pub mod edit_ops;
pub mod image_view;

use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::highlighter::DiagnosticSeverity;
use gpui_kit::component::input::{
    Copy as CopyText, Cut as CutText, Editor, EditorState, GoToDefinition, GutterColumn, Input,
    InputEdit, InputEditsEvent, InputEvent, InputHitArea, InputState, Paste as PasteText, Position,
    Redo, Replace, Rope, RopeExt as _, Search, ShowCompletions, ShowHover, TabSize, TextDecoration,
    TextDecorationCollection, default_context_menu,
};
use gpui_kit::component::kbd::Kbd;
use gpui_kit::component::menu::PopupMenuItem;
use gpui_kit::component::tab::{Tab, TabBar};
use gpui_kit::component::text::{TextView, TextViewState};
use gpui_kit::component::{
    ActiveTheme as _, Icon, Selectable as _, Sizable as _, WindowExt as _, h_flex, v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::code_style::{self, Style};
use crate::languages::{LanguageDef, Languages};
use crate::settings::Settings;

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
        GoToImplementation,
        GoToTypeDeclaration,
        ShowLocalHistory,
        ShowGitHistory,
        ShowGitDiff,
        ParameterInfo,
        HideParameterInfo,
        NavigateBack,
        NavigateForward,
        ReopenClosedTab,
        JoinLines,
        ToggleCase,
        SortLines,
        StartNewLine,
        StartNewLineAbove,
        ToggleSoftWrap,
        NextProblem,
        PreviousProblem,
        Collapse,
        Expand,
        CollapseAll,
        ExpandAll,
        CutLine,
        PasteLine,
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
    cx.bind_keys([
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
        KeyBinding::new("ctrl-shift-[", Collapse, Some(TEXT)),
        KeyBinding::new("ctrl-shift-]", Expand, Some(TEXT)),
        KeyBinding::new("ctrl-{", Collapse, Some(TEXT)),
        KeyBinding::new("ctrl-}", Expand, Some(TEXT)),
        // With nothing selected, Cut and Paste work on the whole line. Copy
        // needs no key: the editor passes it on when it has no selection.
        KeyBinding::new(
            if cfg!(target_os = "macos") {
                "cmd-x"
            } else {
                "ctrl-x"
            },
            CutLine,
            Some(TEXT),
        ),
        KeyBinding::new(
            if cfg!(target_os = "macos") {
                "cmd-v"
            } else {
                "ctrl-v"
            },
            PasteLine,
            Some(TEXT),
        ),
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
        // Escape the editor itself has no use for (it propagates then).
        KeyBinding::new("escape", HideParameterInfo, Some(CONTEXT)),
    ]);
}

/// Files larger than this open read-only and without highlighting.
const LARGE_FILE: u64 = 8 * 1024 * 1024;
const MAX_FILE: u64 = 64 * 1024 * 1024;

pub struct EditorTab {
    pub id: u64,
    pub path: PathBuf,
    pub state: Entity<EditorState>,
    pub language: Option<Arc<LanguageDef>>,
    pub dirty: bool,
    /// Modified on disk while it has unsaved changes here.
    pub conflict: bool,
    pub deleted: bool,
    pub crlf: bool,
    pub hard_tabs: bool,
    /// The coding standard for this file (indentation, formatter, ...).
    pub style: Style,
    pub read_only: bool,
    /// Incremented on every change; LSP documents use it as their version.
    pub version: i32,
    mtime: Option<SystemTime>,
    suppress_change: bool,
    /// Edits of the change being reported, from `InputEditsEvent`, which
    /// arrives just before `InputEvent::Change`.
    pending_edits: Vec<(InputEdit, Rope)>,
    /// Rendered Markdown for Markdown files, the picture for SVG and image files.
    preview: Option<Preview>,
    pub layout: PreviewLayout,
    /// An image file: shown, not edited. Its text is empty and it is read-only.
    pub image_only: bool,
    /// Colors over the text: in PHP the namespaces of imported names written
    /// in full, in grey; in CSV each column's.
    hints: Option<TextDecorationCollection>,
    hints_task: Task<()>,
    /// Parameter Info, while the caret is in a call.
    pub signature: Option<Rc<crate::signature::Signature>>,
    /// Where the caret was when Parameter Info was last asked for.
    pub signature_cursor: Option<usize>,
    /// Where the caret was when last looked at: from there a jump is told
    /// from a step, and the place before a jump kept for Navigate Back.
    last_caret: Position,
    /// Long lines wrap: as the setting says, or as toggled for this tab.
    pub soft_wrap: bool,
    /// Too large for wrapping, folding and highlighting.
    large: bool,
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

    pub fn file_name(&self) -> String {
        self.path
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_default()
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

pub enum EditorPaneEvent {
    ActiveChanged,
    Opened(u64),
    Changed(u64, Edits),
    Saved(u64, SaveKind),
    Closed(PathBuf),
    RevealInProject(PathBuf),
    /// A breakpoint was set or removed in the gutter.
    BreakpointsChanged(PathBuf),
    /// The caret moved while Parameter Info is shown: it needs asking again.
    CaretMoved(u64),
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
            recent: Vec::new(),
            focus_handle: cx.focus_handle(),
            idle_save: None,
            git_states: Default::default(),
            back: Vec::new(),
            forward: Vec::new(),
            navigating: false,
            closed: Vec::new(),
            line_copy: None,
            soft_wrap_setting: Settings::global(cx).soft_wrap.clone(),
            _subscriptions: Vec::new(),
        }
    }

    pub fn tabs(&self) -> &[EditorTab] {
        &self.tabs
    }

    pub fn tab(&self, id: u64) -> Option<&EditorTab> {
        self.tabs.iter().find(|t| t.id == id)
    }

    pub fn active_tab(&self) -> Option<&EditorTab> {
        self.tabs.get(self.active)
    }

    pub fn active_path(&self) -> Option<&Path> {
        self.active_tab().map(|t| t.path.as_path())
    }

    pub fn open_paths(&self) -> Vec<PathBuf> {
        self.tabs.iter().map(|t| t.path.clone()).collect()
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
        let path = self.tabs[ix].path.clone();
        self.touch_recent(&path);
        match &self.tabs[ix].preview {
            Some(Preview::Image(view)) if self.tabs[ix].image_only => {
                view.read(cx).focus_handle().clone().focus(window, cx)
            }
            _ => self.tabs[ix].state.focus_handle(cx).focus(window, cx),
        }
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
        let path = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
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
            load_file(&path)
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
        let soft_wrap = !loaded.large && wraps(&settings.soft_wrap, &path, language.as_deref());
        let text = loaded.text;
        let table = crate::csv_view::is_table(&path) && !image_only;
        let hinted = !loaded.large && (table || language.as_ref().is_some_and(|l| l.id == "php"));
        let mut hints = None;
        let state = cx.new(|cx| {
            let mut state = EditorState::new(window, cx)
                .language(grammar)
                .line_number(true)
                .indent_guides(true)
                .folding(!loaded.large)
                .soft_wrap(soft_wrap)
                .tab_size(tab_size)
                .default_value(text);
            state.set_show_whitespaces(show_whitespace, window, cx);
            let _ = state.create_line_decorations_collection(
                crate::debugger::GutterMarks::new(path.clone()),
                cx,
            );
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
                        } else {
                            tab.dirty = true;
                            edited = true;
                        }
                        let edits = Rc::new(std::mem::take(&mut tab.pending_edits));
                        match &tab.preview {
                            Some(Preview::Markdown(preview)) => {
                                let text = tab.state.read(cx).value().clone();
                                preview.update(cx, |preview, cx| preview.set_text(&text, cx));
                            }
                            Some(Preview::Image(view)) => {
                                let text = tab.state.read(cx).value().to_string();
                                view.update(cx, |view, cx| view.set_svg_text(&text, cx));
                            }
                            Some(Preview::Table(view)) => {
                                let text = tab.state.read(cx).value().to_string();
                                view.update(cx, |view, cx| view.set_text(&text, cx));
                            }
                            None => {}
                        }
                        cx.emit(EditorPaneEvent::Changed(id, edits));
                        cx.notify();
                        this.refresh_hints(id, cx);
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
                    let path = tab.path.clone();
                    for (edit, _) in event.edits() {
                        crate::debugger::shift_breakpoints(&path, edit, cx);
                    }
                }
            });

        // Parameter Info follows the caret, and a jump of the caret leaves a
        // place for Navigate Back.
        let caret_subscription = cx.observe(&state, move |this, state, cx| {
            let (cursor, position) = {
                let state = state.read(cx);
                (state.cursor(), state.cursor_position())
            };
            let Some(tab) = this.tabs.iter_mut().find(|t| t.id == id) else {
                return;
            };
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
        self.tabs.insert(
            insert_at,
            EditorTab {
                id,
                path: path.clone(),
                state,
                language,
                dirty: false,
                conflict: false,
                deleted: false,
                crlf: loaded.crlf,
                hard_tabs,
                style,
                read_only: loaded.read_only,
                version: 1,
                mtime: loaded.mtime,
                suppress_change: false,
                pending_edits: Vec::new(),
                preview,
                layout: if image_only || table {
                    PreviewLayout::Preview
                } else {
                    PreviewLayout::default()
                },
                image_only,
                hints,
                hints_task: Task::ready(()),
                signature: None,
                signature_cursor: None,
                last_caret: Position::new(0, 0),
                soft_wrap,
                large: loaded.large,
                _subscriptions: subscriptions,
            },
        );
        self.refresh_hints(id, cx);
        cx.emit(EditorPaneEvent::Opened(id));
        self.set_active(insert_at, window, cx);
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
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match self.tabs.get_mut(self.active) {
            Some(tab) if tab.signature.is_some() => {
                tab.signature = None;
                tab.signature_cursor = None;
                cx.notify();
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
        if self.open(path, window, cx).is_none() {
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
            let wrap = !tab.large && wraps(&settings.soft_wrap, &tab.path, tab.language.as_deref());
            let changed = rewrap && std::mem::replace(&mut tab.soft_wrap, wrap) != wrap;
            tab.state.update(cx, |state, cx| {
                state.set_show_whitespaces(settings.show_whitespace, window, cx);
                if changed {
                    state.set_soft_wrap(wrap, window, cx);
                }
            });
        }
        self.refresh_styles(settings, cx);
    }

    /// Gives open files the language their path now maps to, after the file
    /// associations changed. Returns the ids of the tabs that changed.
    pub fn update_languages(&mut self, cx: &mut Context<Self>) -> Vec<u64> {
        let mut changed = Vec::new();
        for tab in &mut self.tabs {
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
            state.set_cursor_position(Position::new(line, cursor.character), window, cx);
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
        let Ok(loaded) = load_file(path) else { return };
        self.tabs[ix].crlf = loaded.crlf;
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

    pub fn save_all(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        for ix in 0..self.tabs.len() {
            if self.tabs[ix].dirty {
                self.save_tab(ix, SaveKind::Explicit, window, cx);
            }
        }
    }

    /// Saves modified files without asking. Skips a file that changed on
    /// disk while it was edited here, or was deleted there, so an agent's or
    /// a tool's change is never overwritten: its banner asks instead.
    /// After typing stops, Devixar's own settings, keymap and themes wait for
    /// an explicit save, so a half-typed line is not applied.
    pub fn autosave(&mut self, kind: SaveKind, window: &mut Window, cx: &mut Context<Self>) {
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

    fn save_tab(&mut self, ix: usize, kind: SaveKind, window: &mut Window, cx: &mut Context<Self>) {
        if self.tabs[ix].read_only {
            return;
        }
        // Trailing whitespace and the final newline are fixed on the other
        // saves; while typing pauses they would move text under the cursor.
        if kind != SaveKind::Idle {
            self.apply_save_rules(ix, window, cx);
        }
        let tab = &self.tabs[ix];
        let mut text = tab.text(cx);
        if tab.crlf {
            text = text.replace('\n', "\r\n");
        }
        match std::fs::write(&tab.path, text) {
            Ok(()) => {
                let tab = &mut self.tabs[ix];
                tab.dirty = false;
                tab.conflict = false;
                tab.deleted = false;
                tab.mtime = std::fs::metadata(&tab.path).and_then(|m| m.modified()).ok();
                cx.emit(EditorPaneEvent::Saved(tab.id, kind));
                cx.notify();
            }
            Err(err) => {
                window
                    .push_notification(format!("Could not save {}: {err}", tab.path.display()), cx);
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
        tab.mtime = std::fs::metadata(new).and_then(|m| m.modified()).ok();
        tab.deleted = false;
        let id = tab.id;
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
        if mtime.is_some() && mtime == self.tabs[ix].mtime {
            return;
        }
        if self.tabs[ix].dirty {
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
        let Ok(loaded) = load_file(&path) else {
            return;
        };
        let tab = &mut self.tabs[ix];
        tab.mtime = loaded.mtime;
        tab.deleted = false;
        tab.conflict = false;
        tab.crlf = loaded.crlf;
        if tab.text(cx) == loaded.text {
            tab.dirty = false;
            cx.notify();
            return;
        }
        tab.suppress_change = true;
        tab.dirty = false;
        let text = loaded.text;
        tab.state.update(cx, |state, cx| {
            let cursor = state.cursor_position();
            let scroll = state.scroll_offset();
            state.set_value(text, window, cx);
            state.set_cursor_position(cursor, window, cx);
            state.set_scroll_offset(scroll, cx);
        });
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
                                    if let Some(ix) = pane.tabs.iter().position(|t| t.id == id) {
                                        pane.save_tab(ix, SaveKind::Explicit, window, cx);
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
        let tab = self.tabs.remove(ix);
        if let Some(Preview::Image(view)) = &tab.preview {
            view.update(cx, |view, cx| view.release(window, cx));
        }
        self.closed.retain(|path| path != &tab.path);
        self.closed.push(tab.path.clone());
        if self.closed.len() > HISTORY {
            self.closed.remove(0);
        }
        cx.emit(EditorPaneEvent::Closed(tab.path));
        if self.tabs.is_empty() {
            self.active = 0;
            cx.emit(EditorPaneEvent::ActiveChanged);
        } else {
            // Like the IDE: activate the most recently used remaining tab.
            let next = self
                .recent
                .iter()
                .find_map(|p| self.tabs.iter().position(|t| &t.path == p))
                .unwrap_or(ix.min(self.tabs.len() - 1));
            self.set_active(next, window, cx);
        }
        cx.notify();
    }

    pub fn close_others(&mut self, keep: usize, window: &mut Window, cx: &mut Context<Self>) {
        let keep_id = self.tabs.get(keep).map(|t| t.id);
        let ids: Vec<u64> = self
            .tabs
            .iter()
            .map(|t| t.id)
            .filter(|id| Some(*id) != keep_id)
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
        let ids: Vec<u64> = self
            .tabs
            .iter()
            .enumerate()
            .filter(|(ix, tab)| !tab.dirty && if right { *ix > of } else { *ix < of })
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

    fn on_save(&mut self, _: &Save, window: &mut Window, cx: &mut Context<Self>) {
        self.save_active(window, cx);
    }

    fn on_save_all(&mut self, _: &SaveAll, window: &mut Window, cx: &mut Context<Self>) {
        self.save_all(window, cx);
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
        if !self.tabs.is_empty() {
            self.switch_to((self.active + 1) % self.tabs.len(), window, cx);
        }
    }

    fn on_previous_tab(&mut self, _: &PreviousTab, window: &mut Window, cx: &mut Context<Self>) {
        if !self.tabs.is_empty() {
            self.switch_to(
                (self.active + self.tabs.len() - 1) % self.tabs.len(),
                window,
                cx,
            );
        }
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
        self.line_copy = Some(line);
        self.apply_op(window, cx, |text, sel, _| {
            (!text.is_empty()).then(|| edit_ops::delete_lines(text, sel))
        });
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
        let Some(tab) = self.tabs.get_mut(self.active).filter(|tab| !tab.large) else {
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
            "start-new-line" => self.on_start_new_line(&StartNewLine, window, cx),
            "start-new-line-above" => self.on_start_new_line_above(&StartNewLineAbove, window, cx),
            "soft-wrap" => self.on_toggle_soft_wrap(&ToggleSoftWrap, window, cx),
            "next-problem" => self.go_to_problem(true, window, cx),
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
            "find" => self.run_in_text(Box::new(Search), window, cx),
            "replace" => self.run_in_text(Box::new(Replace), window, cx),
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

    fn render_tab_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let this = cx.entity().downgrade();
        let mut bar = TabBar::new("editor-tabs")
            .small()
            .selected_index(self.active)
            .on_click({
                let this = this.clone();
                move |ix, window, cx| {
                    let ix = *ix;
                    _ = this.update(cx, |pane, cx| pane.switch_to(ix, window, cx));
                }
            })
            .context_menu({
                let this = this.clone();
                move |ix, menu, _, _| {
                    let item = |label: &'static str,
                                f: fn(
                        &mut EditorPane,
                        usize,
                        &mut Window,
                        &mut Context<EditorPane>,
                    )| {
                        let this = this.clone();
                        PopupMenuItem::new(label).on_click(move |_, window, cx| {
                            _ = this.update(cx, |pane, cx| f(pane, ix, window, cx));
                        })
                    };
                    menu.item(item("Close", |pane, ix, window, cx| {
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
                    .item(item(
                        "Select in Project View",
                        |pane, ix, _, cx| {
                            if let Some(tab) = pane.tabs.get(ix) {
                                cx.emit(EditorPaneEvent::RevealInProject(tab.path.clone()));
                            }
                        },
                    ))
                }
            });

        for (ix, tab) in self.tabs.iter().enumerate() {
            let this = this.clone();
            let close = this.clone();
            let mut label = tab.file_name();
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
                        _ = close.update(cx, |pane, cx| pane.close_tab(ix, window, cx));
                    })
                    .prefix(
                        Icon::new(crate::file_icons::icon(&tab.path))
                            .size_3p5()
                            .text_color(crate::file_icons::color(&tab.path, theme))
                            .ml_2(),
                    )
                    .child(div().text_color(color).child(label))
                    .suffix(
                        Button::new(("close-tab", tab.id))
                            .icon(gpui_kit::component::IconName::Close)
                            .ghost()
                            .xsmall()
                            .on_click(move |_, window, cx| {
                                _ = this.update(cx, |pane, cx| pane.close_tab(ix, window, cx));
                            }),
                    ),
            );
        }
        bar
    }

    /// Colors tab names by their files' state in git, as the project tree does.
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

    fn render_banner(&self, tab: &EditorTab, cx: &mut Context<Self>) -> Option<AnyElement> {
        let theme = cx.theme();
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
        } else if tab.read_only {
            (
                "Read-only: the file is large or not valid UTF-8.",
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

    /// The editor, and for Markdown its preview beside it or instead of it.
    fn render_tab_body(&self, tab: &EditorTab, cx: &mut Context<Self>) -> AnyElement {
        let state = tab.state.clone();
        let has_block_comment = tab
            .language
            .as_ref()
            .is_some_and(|l| l.block_comment.is_some());
        let editor = || {
            // Weak: the editor keeps this closure in its state, so a strong
            // handle here would be a cycle that never frees the buffer (nor
            // the language server its providers hold).
            let state = state.downgrade();
            Editor::new(&tab.state)
                .bordered(false)
                .h_full()
                .context_menu(move |menu, _, cx| {
                    let Some(state) = state.upgrade() else {
                        return menu;
                    };
                    let selection = !state.read(cx).selected_range().is_empty();
                    let menu =
                        default_context_menu(menu, state.read(cx).context_menu_capabilities())
                            .separator()
                            .menu("Go to Declaration", Box::new(GoToDefinition))
                            .menu("Quick Documentation", Box::new(ShowHover))
                            .menu("Parameter Info", Box::new(ParameterInfo))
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
                    menu.separator()
                        .menu("Git: Show Changes", Box::new(ShowGitDiff))
                        .menu("Git: Show History", Box::new(ShowGitHistory))
                        .menu("Local History…", Box::new(ShowLocalHistory))
                })
        };
        // A click in the gutter's icon or line number column toggles a
        // breakpoint.
        let on_gutter = {
            let (state, path) = (tab.state.clone(), tab.path.clone());
            Rc::new(cx.listener(move |_, event: &MouseDownEvent, _, cx| {
                if event.button != MouseButton::Left || event.click_count != 1 {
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
                crate::debugger::toggle_breakpoint(&path, row as u32, cx);
                cx.emit(EditorPaneEvent::BreakpointsChanged(path.clone()));
                cx.stop_propagation();
            }))
        };
        let signature = tab.signature.clone().map(|s| (s, tab.state.downgrade()));
        let editor = move || {
            let on_gutter = on_gutter.clone();
            div()
                .size_full()
                .child(editor())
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
                return div()
                    .relative()
                    .size_full()
                    .child(editor())
                    .child(Self::render_sql_buttons(&tab.path, cx))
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
    /// Run (Ctrl+Enter) on the file's database, and the Databases window.
    fn render_sql_buttons(path: &Path, cx: &mut Context<Self>) -> impl IntoElement {
        use gpui_kit::assets::IconName;
        let target = cx
            .try_global::<crate::databases::SqlTarget>()
            .cloned()
            .unwrap_or_default();
        let name = target.consoles.get(path).cloned().or(target.name);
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
                    .tooltip("Run the statement at the caret, or the selected ones (Ctrl+Enter)")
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
                    .tooltip(
                        "Preview in Browser (Alt+F2): served from the project, reloads on changes",
                    )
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
        let row = |label: &'static str, keys: &'static str| {
            h_flex()
                .gap_3()
                .justify_between()
                .w(px(320.))
                .child(div().text_color(theme.muted_foreground).child(label))
                .child(Kbd::new(Keystroke::parse(keys).unwrap()))
        };
        v_flex()
            .size_full()
            .items_center()
            .justify_center()
            .gap_2()
            .text_sm()
            .child(row("Go to File", "ctrl-shift-n"))
            .child(row("Recent Files", "ctrl-e"))
            .child(row("Find in Files", "ctrl-shift-f"))
            .child(row("Find Action", "ctrl-shift-a"))
            .child(row("Run Task", "alt-shift-f10"))
            .child(row("Terminal", "alt-f12"))
            .child(row("Documentation", "alt-8"))
    }
}

impl Render for EditorPane {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let content = match self.tabs.get(self.active) {
            Some(tab) => {
                let banner = self.render_banner(tab, cx);
                v_flex()
                    .size_full()
                    .children(banner)
                    .child(
                        div()
                            .flex_1()
                            .min_h_0()
                            .child(self.render_tab_body(tab, cx)),
                    )
                    .into_any_element()
            }
            None => self.render_empty(cx).into_any_element(),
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
            .on_action(cx.listener(Self::on_start_new_line))
            .on_action(cx.listener(Self::on_start_new_line_above))
            .on_action(cx.listener(Self::on_copy))
            .on_action(cx.listener(Self::on_cut_line))
            .on_action(cx.listener(Self::on_paste_line))
            .on_action(cx.listener(Self::on_next_problem))
            .on_action(cx.listener(Self::on_previous_problem))
            .on_action(cx.listener(Self::on_collapse))
            .on_action(cx.listener(Self::on_expand))
            .on_action(cx.listener(Self::on_collapse_all))
            .on_action(cx.listener(Self::on_expand_all))
            .on_action(cx.listener(Self::on_toggle_soft_wrap))
            .on_action(cx.listener(Self::on_reopen_closed_tab))
            // The mouse's back and forward buttons.
            .on_mouse_down(
                MouseButton::Navigate(NavigationDirection::Back),
                cx.listener(|pane, _, window, cx| pane.navigate(true, window, cx)),
            )
            .on_mouse_down(
                MouseButton::Navigate(NavigationDirection::Forward),
                cx.listener(|pane, _, window, cx| pane.navigate(false, window, cx)),
            )
            .size_full()
            .bg(cx.theme().background)
            .when(!self.tabs.is_empty(), |this| {
                this.child(
                    div()
                        .w_full()
                        .border_b_1()
                        .border_color(cx.theme().border)
                        .child(self.render_tab_bar(cx)),
                )
            })
            .child(div().flex_1().min_h_0().child(content))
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
    read_only: bool,
    large: bool,
    mtime: Option<SystemTime>,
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
        read_only: true,
        large: false,
        mtime: meta.modified().ok(),
    })
}

fn load_file(path: &Path) -> Result<Loaded, String> {
    let meta =
        std::fs::metadata(path).map_err(|e| format!("Could not open {}: {e}", path.display()))?;
    if meta.is_dir() {
        return Err(format!("{} is a folder", path.display()));
    }
    if meta.len() > MAX_FILE {
        return Err(format!(
            "{} is too large to open ({} MB).",
            path.display(),
            meta.len() / 1024 / 1024
        ));
    }
    let bytes =
        std::fs::read(path).map_err(|e| format!("Could not read {}: {e}", path.display()))?;
    let sample = &bytes[..bytes.len().min(8192)];
    if sample.contains(&0) {
        return Err(format!("{} looks like a binary file.", path.display()));
    }
    let (text, valid_utf8) = match String::from_utf8(bytes) {
        Ok(text) => (text, true),
        Err(err) => (String::from_utf8_lossy(err.as_bytes()).into_owned(), false),
    };
    let crlf = text.contains("\r\n");
    let text = if crlf {
        text.replace("\r\n", "\n")
    } else {
        text
    };
    let large = meta.len() > LARGE_FILE;
    Ok(Loaded {
        text,
        crlf,
        read_only: !valid_utf8 || large,
        large,
        mtime: meta.modified().ok(),
    })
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
        || path.starts_with(crate::themes::themes_dir())
}
