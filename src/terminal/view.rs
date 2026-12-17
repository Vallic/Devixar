//! A terminal rendered with GPUI: one entity per terminal tab.

use std::cell::{Cell, RefCell};
use std::ops::Range;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use alacritty_terminal::event::Event as TermEvent;
use alacritty_terminal::grid::{Dimensions, Grid, Scroll};
use alacritty_terminal::index::{Column, Direction, Line, Point as GridPoint, Side};
use alacritty_terminal::selection::{Selection, SelectionType};
use alacritty_terminal::term::TermMode;
use alacritty_terminal::term::cell::{Cell as GridCell, Flags, Hyperlink};
use alacritty_terminal::term::search::{Match, RegexSearch};
use alacritty_terminal::vte::ansi::{Color as AnsiColor, CursorShape, NamedColor, Rgb};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::menu::{ContextMenuExt as _, PopupMenu, PopupMenuItem};
use gpui_kit::component::{ActiveTheme as _, IconName, Selectable as _, Sizable as _, h_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::backend::{GridSize, Launch, Session};
use super::find;
use super::keys::{self, Phase};
use super::links::{self, PathCandidate, Target};

actions!(terminal, [SendTab, SendShiftTab, Find, CloseFind]);

/// Tab and Shift+Tab belong to the program in the terminal (completion in
/// a shell, modes in Claude Code); without these the window takes them to
/// move the focus.
///
/// Find takes Ctrl+Shift+F (Cmd+F on macOS): Ctrl+F stays with the shell
/// (forward one character, fzf, a page down in less).
pub fn init(cx: &mut App) {
    crate::keymap::bind_built_in(
        cx,
        [
            KeyBinding::new("tab", SendTab, Some("Terminal")),
            KeyBinding::new("shift-tab", SendShiftTab, Some("Terminal")),
            KeyBinding::new("ctrl-shift-f", Find, Some("Terminal")),
            KeyBinding::new("escape", CloseFind, Some("TerminalFind > Input")),
        ],
    );
}

/// Lines a search looks through while the query is typed; Enter looks
/// through the whole scrollback.
const FIND_WHILE_TYPING: usize = 1000;

/// The find bar over the output.
struct FindBar {
    input: Entity<InputState>,
    case_sensitive: bool,
    regex: bool,
    /// None while the query is empty or is not a valid pattern.
    search: Option<Rc<RefCell<RegexSearch>>>,
    invalid: bool,
    /// The match Enter went to. Dropped when output moves the lines.
    focused: Option<Match>,
    /// The last step found nothing.
    none: bool,
    _input: Subscription,
}

const PADDING_X: f32 = 6.;
const LINE_HEIGHT_FACTOR: f32 = 1.3;

static NEXT_TERMINAL_ID: AtomicU64 = AtomicU64::new(1);

/// What the view reports to its tab bar.
pub enum TerminalEvent {
    TitleChanged,
    Exited,
    /// A task (Launch::task) finished with this exit code.
    TaskFinished(i32),
    /// A link to a file was followed; the line and column count from 1.
    OpenFile {
        path: PathBuf,
        line: Option<u32>,
        column: Option<u32>,
    },
    /// The right-click menu's tab commands, for the panel.
    RenameTab,
    NewTab,
    CloseTab,
}

#[derive(Clone, Copy)]
struct Layout {
    origin: Point<Pixels>,
    cell: Size<Pixels>,
    font_size: Pixels,
    columns: usize,
    lines: usize,
}

/// A link under the pointer.
#[derive(Clone, PartialEq)]
struct HoveredLink {
    target: Target,
    cells: LinkCells,
    /// What the link opens, when its text does not say.
    hint: Option<SharedString>,
}

/// Where a link is in the grid.
#[derive(Clone, PartialEq)]
enum LinkCells {
    /// Every cell the program marked with this link.
    Marked(Hyperlink),
    /// Rows of the grid, and the columns of the link in each.
    Rows(Vec<(i32, Range<usize>)>),
}

/// A press of the mouse on a link. The link is followed at the release,
/// unless the pointer went elsewhere meanwhile: that is a selection.
struct LinkPress {
    target: Target,
    at: Point<Pixels>,
    moved: bool,
    /// The program in the terminal reads the mouse, and was not told of
    /// this press: nor will it be of the release.
    kept_from_program: bool,
    /// Without Ctrl: when the pointer moves on, the press is the program's
    /// after all (a drag to select, in Claude Code).
    plain: bool,
    /// The program has been told of the press since, and gets the rest.
    forwarded: bool,
}

/// Which of the links under the pointer a click follows.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Follows {
    /// What is plainly a link: one the program marked, an address, and a
    /// file named with a line (a compiler error, a stack trace).
    Plain,
    /// Every other path that names a file as well: with Ctrl (Cmd on
    /// macOS). A plain click on a name in a file listing stays a click.
    All,
}

/// The last text looked up as a file, and what was found: looking one up
/// asks the file system, and the pointer rests on one text for a while.
struct FileLookup {
    candidates: Vec<PathCandidate>,
    found: Option<(Target, Range<usize>)>,
    at: Instant,
}

/// How long what was read for a link is trusted: the shell moves to other
/// folders, and files come and go.
const LOOKUP_AGE: Duration = Duration::from_secs(2);

pub struct TerminalView {
    session: Option<Session>,
    error: Option<SharedString>,
    title: SharedString,
    exited: bool,
    /// When the shell started.
    started: Instant,
    focus_handle: FocusHandle,
    layout: Rc<Cell<Option<Layout>>>,
    selecting: bool,
    /// Where the pointer is while a selection is dragged, over the
    /// terminal or not.
    drag_at: Option<Point<Pixels>>,
    /// Scrolls the output while a selection is dragged past its top or
    /// bottom edge.
    autoscroll: Option<Task<()>>,
    /// Where the shell started: paths in the output are looked for here
    /// too, after the folder the shell is in now.
    start_folder: Option<PathBuf>,
    /// The pointer over the terminal, and the modifier keys held.
    pointer: Option<(Point<Pixels>, Modifiers)>,
    hovered: Option<HoveredLink>,
    link_press: Option<LinkPress>,
    /// The cell the program was last told the pointer is on.
    reported_cell: Option<(usize, usize)>,
    file_lookup: Option<FileLookup>,
    /// The folders paths are looked for in, and when they were read.
    link_folders: Option<(Instant, Vec<PathBuf>)>,
    find: Option<FindBar>,
    _events: Task<()>,
}

impl EventEmitter<TerminalEvent> for TerminalView {}

impl Focusable for TerminalView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl TerminalView {
    pub fn new(launch: Launch, title: impl Into<SharedString>, cx: &mut Context<Self>) -> Self {
        let mut view = Self {
            session: None,
            error: None,
            title: title.into(),
            exited: false,
            started: Instant::now(),
            focus_handle: cx.focus_handle(),
            layout: Rc::new(Cell::new(None)),
            selecting: false,
            drag_at: None,
            autoscroll: None,
            start_folder: None,
            pointer: None,
            hovered: None,
            link_press: None,
            reported_cell: None,
            file_lookup: None,
            link_folders: None,
            find: None,
            _events: Task::ready(()),
        };
        view.start(launch, cx);
        view
    }

    /// Starts over in this tab: the old shell ends, a new one runs `launch`.
    pub fn restart(&mut self, launch: Launch, cx: &mut Context<Self>) {
        self.start(launch, cx);
        cx.notify();
    }

    fn start(&mut self, launch: Launch, cx: &mut Context<Self>) {
        let id = NEXT_TERMINAL_ID.fetch_add(1, Ordering::Relaxed);
        let initial = GridSize {
            columns: 100,
            lines: 24,
            cell_width: 8,
            cell_height: 18,
        };
        let (session, error, events) = match Session::spawn(&launch, initial, id) {
            Ok(session) => {
                let events = session.events();
                (Some(session), None, Some(events))
            }
            Err(err) => (
                None,
                Some(format!("Could not start the shell: {err:#}").into()),
                None,
            ),
        };

        let events_task = match events {
            Some(events) => cx.spawn(async move |this, cx| {
                while let Ok(first) = events.recv().await {
                    let mut batch = vec![first];
                    while let Ok(next) = events.try_recv() {
                        batch.push(next);
                    }
                    if this
                        .update(cx, |view, cx| view.handle_events(batch, cx))
                        .is_err()
                    {
                        break;
                    }
                }
            }),
            None => Task::ready(()),
        };
        // The old session, if any, ends when it is dropped here.
        self.session = session;
        self.start_folder = launch.cwd;
        self.hovered = None;
        self.link_press = None;
        self.file_lookup = None;
        self.link_folders = None;
        if let Some(find) = &mut self.find {
            find.focused = None;
        }
        self.error = error;
        self.exited = false;
        self.started = Instant::now();
        self._events = events_task;
    }

    pub fn title(&self) -> SharedString {
        self.title.clone()
    }

    pub fn has_exited(&self) -> bool {
        self.exited
    }

    /// The shell's process id, while it runs.
    pub fn pid(&self) -> Option<u32> {
        self.session.as_ref().filter(|_| !self.exited)?.pid()
    }

    /// Whether the shell ended right after it started: it failed to start,
    /// rather than someone typed `exit`.
    pub fn ended_at_start(&self) -> bool {
        self.started.elapsed() < Duration::from_secs(2)
    }

    pub fn is_busy(&self) -> bool {
        self.session.as_ref().is_some_and(|s| s.is_busy())
    }

    /// Clears the output and the scrollback (JetBrains' Clear Buffer).
    pub fn clear(&mut self, cx: &mut Context<Self>) {
        if let Some(session) = &self.session {
            {
                let mut term = session.term().lock();
                term.grid_mut().clear_history();
                term.selection = None;
            }
            // Ctrl+L redraws an empty screen in shells and most REPLs.
            session.write(vec![0x0c]);
        }
        if let Some(find) = &mut self.find {
            find.focused = None;
        }
        cx.notify();
    }

    /// Files dropped on the terminal: their paths are typed in, quoted for
    /// the shell, without Enter.
    fn drop_paths(&mut self, paths: &[PathBuf], window: &mut Window, cx: &mut Context<Self>) {
        let text = quoted_paths(paths, cfg!(windows));
        if let Some(session) = self.session.as_ref().filter(|_| !self.exited)
            && !text.is_empty()
        {
            session.scroll(Scroll::Bottom);
            session.paste(&text);
        }
        window.focus(&self.focus_handle, cx);
        cx.notify();
    }

    /// Selects all the output, scrollback included.
    pub fn select_all(&mut self, cx: &mut Context<Self>) {
        if let Some(session) = &self.session {
            select_everything(&mut session.term().lock());
        }
        cx.notify();
    }

    /// The terminal's right-click menu.
    fn context_menu(
        view: WeakEntity<Self>,
        menu: PopupMenu,
        cx: &mut Context<PopupMenu>,
    ) -> PopupMenu {
        type Run = fn(&mut TerminalView, &mut Window, &mut Context<TerminalView>);
        let item = |label: &str, run: Run| {
            let view = view.clone();
            PopupMenuItem::new(label.to_string()).on_click(move |_, window, cx| {
                _ = view.update(cx, |view, cx| run(view, window, cx));
            })
        };
        let has_selection = view
            .upgrade()
            .is_some_and(|view| view.read(cx).has_selection());
        let (copy, paste) = if cfg!(target_os = "macos") {
            ("Copy   Cmd+C", "Paste   Cmd+V")
        } else if cfg!(target_os = "windows") {
            ("Copy   Ctrl+C", "Paste   Ctrl+V")
        } else {
            ("Copy   Ctrl+Shift+C", "Paste   Ctrl+Shift+V")
        };
        let find = crate::shortcuts::menu_label("Find…", &Find, cx);
        let close = crate::shortcuts::menu_label("Close Tab", &super::panel::CloseTerminalTab, cx);
        menu.item(item(copy, |view, _, cx| view.copy_selection(cx)).disabled(!has_selection))
            .item(item(paste, |view, _, cx| view.paste_clipboard(cx)))
            .item(item("Select All", |view, _, cx| view.select_all(cx)))
            .separator()
            .item(item(&find, |view, window, cx| view.open_find(window, cx)))
            .item(item("Clear Buffer", |view, _, cx| view.clear(cx)))
            .separator()
            .item(item("Rename Tab…", |_, _, cx| {
                cx.emit(TerminalEvent::RenameTab)
            }))
            .item(item("New Tab", |_, _, cx| cx.emit(TerminalEvent::NewTab)))
            .item(item(&close, |_, _, cx| cx.emit(TerminalEvent::CloseTab)))
    }

    fn handle_events(&mut self, events: Vec<TermEvent>, cx: &mut Context<Self>) {
        for event in events {
            match event {
                TermEvent::Title(title) => {
                    if let Some(code) = title.strip_prefix(super::backend::TASK_EXIT_TITLE) {
                        cx.emit(TerminalEvent::TaskFinished(
                            code.trim().parse().unwrap_or(-1),
                        ));
                        continue;
                    }
                    self.title = title.into();
                    cx.emit(TerminalEvent::TitleChanged);
                }
                TermEvent::ResetTitle => {}
                TermEvent::ClipboardStore(_, text) => {
                    cx.write_to_clipboard(ClipboardItem::new_string(text));
                }
                TermEvent::ClipboardLoad(_, format) => {
                    let text = cx
                        .read_from_clipboard()
                        .and_then(|item| item.text())
                        .unwrap_or_default();
                    if let Some(session) = &self.session {
                        session.write(format(&text).into_bytes());
                    }
                }
                TermEvent::ColorRequest(index, format) => {
                    let palette = Palette::new(cx);
                    let color = palette.indexed_rgb(index);
                    if let Some(session) = &self.session {
                        session.write(format(color).into_bytes());
                    }
                }
                TermEvent::PtyWrite(text) => {
                    if let Some(session) = &self.session {
                        session.write(text.into_bytes());
                    }
                }
                TermEvent::TextAreaSizeRequest(format) => {
                    if let Some(session) = &self.session {
                        let size = session.size();
                        let reply = format(alacritty_terminal::event::WindowSize {
                            num_lines: size.lines as u16,
                            num_cols: size.columns as u16,
                            cell_width: size.cell_width,
                            cell_height: size.cell_height,
                        });
                        session.write(reply.into_bytes());
                    }
                }
                TermEvent::ChildExit(_) | TermEvent::Exit => {
                    if !self.exited {
                        self.exited = true;
                        cx.emit(TerminalEvent::Exited);
                    }
                }
                TermEvent::Wakeup => {
                    // New output can move every line: the match Enter went
                    // to is somewhere else now. The marks follow by
                    // themselves; they are found again at each paint.
                    if let Some(find) = &mut self.find {
                        find.focused = None;
                    }
                }
                TermEvent::Bell | TermEvent::MouseCursorDirty | TermEvent::CursorBlinkingChange => {
                }
            }
        }
        // The text under a resting pointer may be another now.
        if self.pointer.is_some() {
            self.refresh_hover(cx);
        }
        cx.notify();
    }

    fn resize(&mut self, layout: Layout) {
        if let Some(session) = &mut self.session {
            let size = session.size();
            if (size.columns, size.lines) != (layout.columns, layout.lines)
                && let Some(find) = &mut self.find
            {
                find.focused = None;
            }
            session.resize(GridSize {
                columns: layout.columns,
                lines: layout.lines,
                cell_width: f32::from(layout.cell.width) as u16,
                cell_height: f32::from(layout.cell.height) as u16,
            });
        }
    }

    // ---------------------------------------------------------------- input

    fn on_key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        // Keys typed in the find bar or an open menu pass through here on
        // their way up: they are not for the program.
        if !self.focus_handle.is_focused(window) {
            return;
        }
        let Some(session) = &self.session else {
            return;
        };
        let keystroke = &event.keystroke;
        let mods = &keystroke.modifiers;

        // Copy and paste with Cmd on macOS, as in Terminal and iTerm2; Ctrl
        // stays with the program in the terminal there.
        if cfg!(target_os = "macos") && mods.platform && !mods.control && !mods.shift && !mods.alt {
            match keystroke.key.as_str() {
                "c" => {
                    if self.has_selection() {
                        self.copy_selection(cx);
                    }
                    cx.stop_propagation();
                    return;
                }
                "v" => {
                    self.paste_clipboard(cx);
                    cx.stop_propagation();
                    return;
                }
                _ => {}
            }
        }
        // Copy and paste with Ctrl+Shift, as in Linux terminals.
        if mods.control && mods.shift && !mods.alt {
            match keystroke.key.as_str() {
                "c" => {
                    self.copy_selection(cx);
                    cx.stop_propagation();
                    return;
                }
                "v" => {
                    self.paste_clipboard(cx);
                    cx.stop_propagation();
                    return;
                }
                _ => {}
            }
        }
        if mods.shift && !mods.control && !mods.alt {
            let scroll = match keystroke.key.as_str() {
                "pageup" => Some(Scroll::PageUp),
                "pagedown" => Some(Scroll::PageDown),
                "home" if !session.mode().contains(TermMode::ALT_SCREEN) => Some(Scroll::Top),
                "end" if !session.mode().contains(TermMode::ALT_SCREEN) => Some(Scroll::Bottom),
                "insert" => {
                    self.paste_clipboard(cx);
                    cx.stop_propagation();
                    return;
                }
                _ => None,
            };
            if let Some(scroll) = scroll {
                session.scroll(scroll);
                cx.stop_propagation();
                cx.notify();
                return;
            }
        }
        // Ctrl+V pastes on Windows, as in Windows Terminal.
        if cfg!(target_os = "windows")
            && mods.control
            && !mods.shift
            && !mods.alt
            && keystroke.key == "v"
        {
            self.paste_clipboard(cx);
            cx.stop_propagation();
            return;
        }
        // Ctrl+C copies when there is a selection, and interrupts otherwise.
        if mods.control && !mods.shift && !mods.alt && keystroke.key == "c" && self.has_selection()
        {
            self.copy_selection(cx);
            self.clear_selection();
            cx.stop_propagation();
            cx.notify();
            return;
        }

        // A character typed with AltGr (Windows) or Option (macOS) is text,
        // whatever the modifiers look like.
        if let Some(text) = keys::typed_text(
            keystroke,
            event.prefer_character_input,
            cfg!(target_os = "macos"),
        ) {
            self.write_input(text.as_bytes().to_vec(), cx);
            cx.stop_propagation();
            return;
        }

        let phase = if event.is_held {
            Phase::Repeat
        } else {
            Phase::Press
        };
        if self.send_key(keystroke, phase, cx) {
            cx.stop_propagation();
        }
    }

    /// Releases, for the programs that asked to hear of them.
    fn on_key_up(&mut self, event: &KeyUpEvent, window: &mut Window, cx: &mut Context<Self>) {
        if !self.focus_handle.is_focused(window) {
            return;
        }
        let Some(session) = &self.session else {
            return;
        };
        // Its press went out as the text it types, which has no release.
        if keys::typed_text(&event.keystroke, false, cfg!(target_os = "macos")).is_some() {
            return;
        }
        if let Some(bytes) = keys::encode(&event.keystroke, session.mode(), Phase::Release) {
            session.write(bytes);
            cx.stop_propagation();
        }
    }

    fn on_send_tab(&mut self, _: &SendTab, window: &mut Window, cx: &mut Context<Self>) {
        if !self.focus_handle.is_focused(window) {
            cx.propagate();
            return;
        }
        self.send_named_key("tab", cx);
    }

    fn on_send_shift_tab(&mut self, _: &SendShiftTab, window: &mut Window, cx: &mut Context<Self>) {
        if !self.focus_handle.is_focused(window) {
            cx.propagate();
            return;
        }
        self.send_named_key("shift-tab", cx);
    }

    // ----------------------------------------------------------------- find

    fn on_find(&mut self, _: &Find, window: &mut Window, cx: &mut Context<Self>) {
        self.open_find(window, cx);
    }

    /// Opens the find bar, or focuses it; a selection on one line becomes
    /// the query.
    pub fn open_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.session.is_none() {
            return;
        }
        let selected = self
            .selection_text()
            .map(|text| text.trim().to_string())
            .filter(|text| !text.is_empty() && !text.contains('\n'));
        if self.find.is_none() {
            let input = cx.new(|cx| InputState::new(window, cx).placeholder("Find in output"));
            let subscription = cx.subscribe_in(
                &input,
                window,
                |this, _, event: &InputEvent, _, cx| match event {
                    InputEvent::Change => this.find_changed(cx),
                    // Enter goes up, to older output; Shift+Enter down.
                    InputEvent::PressEnter { shift, .. } => {
                        let direction = if *shift {
                            Direction::Right
                        } else {
                            Direction::Left
                        };
                        this.find_step(direction, cx);
                    }
                    _ => {}
                },
            );
            self.find = Some(FindBar {
                input,
                case_sensitive: false,
                regex: false,
                search: None,
                invalid: false,
                focused: None,
                none: false,
                _input: subscription,
            });
        }
        let Some(find) = &self.find else {
            return;
        };
        let input = find.input.clone();
        if let Some(text) = selected {
            input.update(cx, |input, cx| input.set_value(text, window, cx));
            self.find_changed(cx);
        }
        input.update(cx, |input, cx| {
            input.focus(window, cx);
            input.select_all(window, cx);
        });
        cx.notify();
    }

    fn on_close_find(&mut self, _: &CloseFind, window: &mut Window, cx: &mut Context<Self>) {
        self.find = None;
        window.focus(&self.focus_handle, cx);
        cx.notify();
    }

    /// The query or an option changed: search again from the screen.
    fn find_changed(&mut self, cx: &mut Context<Self>) {
        let Some(find) = &mut self.find else {
            return;
        };
        let query = find.input.read(cx).value();
        find.focused = None;
        find.search = None;
        find.invalid = false;
        find.none = false;
        if let Some(pattern) = find::find_pattern(&query, find.regex, find.case_sensitive) {
            match RegexSearch::new(&pattern) {
                Ok(search) => find.search = Some(Rc::new(RefCell::new(search))),
                Err(_) => find.invalid = true,
            }
        }
        self.find_from(None, Direction::Left, Some(FIND_WHILE_TYPING), cx);
    }

    /// Enter and the arrows: the next match, through the whole scrollback.
    fn find_step(&mut self, direction: Direction, cx: &mut Context<Self>) {
        let from = self.find.as_ref().and_then(|find| find.focused.clone());
        self.find_from(from, direction, None, cx);
    }

    fn find_from(
        &mut self,
        from: Option<Match>,
        direction: Direction,
        max_lines: Option<usize>,
        cx: &mut Context<Self>,
    ) {
        let (Some(session), Some(find)) = (&self.session, &mut self.find) else {
            return;
        };
        if let Some(search) = find.search.clone() {
            let mut term = session.term().lock();
            let found = find::step_match(
                &term,
                &mut search.borrow_mut(),
                from.as_ref(),
                direction,
                max_lines,
            );
            if let Some(found) = &found {
                term.scroll_to_point(*found.start());
            }
            drop(term);
            find.none = found.is_none();
            find.focused = found;
        }
        cx.notify();
    }

    fn set_find_option(&mut self, set: fn(&mut FindBar), cx: &mut Context<Self>) {
        if let Some(find) = &mut self.find {
            set(find);
            self.find_changed(cx);
        }
    }

    fn render_find(&self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let find = self.find.as_ref()?;
        let theme = cx.theme();
        let status = if find.invalid {
            Some(("Not a valid pattern", theme.danger))
        } else if find.none && find.search.is_some() {
            Some(("No matches", theme.muted_foreground))
        } else {
            None
        };
        let toggle = |id: &'static str,
                      label: &'static str,
                      tooltip: &'static str,
                      on: bool,
                      set: fn(&mut FindBar)| {
            Button::new(id)
                .label(label)
                .ghost()
                .xsmall()
                .selected(on)
                .tooltip(tooltip)
                .on_click(cx.listener(move |this, _, _, cx| this.set_find_option(set, cx)))
        };
        let step =
            |id: &'static str, icon: IconName, tooltip: &'static str, direction: Direction| {
                Button::new(id)
                    .icon(icon)
                    .ghost()
                    .xsmall()
                    .tooltip(tooltip)
                    .on_click(cx.listener(move |this, _, _, cx| this.find_step(direction, cx)))
            };
        Some(
            h_flex()
                .id("terminal-find")
                .key_context("TerminalFind")
                .on_action(cx.listener(Self::on_close_find))
                .absolute()
                .top_1()
                .right_4()
                .occlude()
                .gap_1()
                .p_1()
                .bg(theme.popover)
                .border_1()
                .border_color(theme.border)
                .rounded(theme.radius)
                .shadow_md()
                .child(
                    div()
                        .w(px(220.))
                        .child(Input::new(&find.input).small().cleanable(true)),
                )
                .child(toggle(
                    "terminal-find-case",
                    "Aa",
                    "Match case (otherwise a capital letter turns it on)",
                    find.case_sensitive,
                    |find| find.case_sensitive = !find.case_sensitive,
                ))
                .child(toggle(
                    "terminal-find-regex",
                    ".*",
                    "Regular expression",
                    find.regex,
                    |find| find.regex = !find.regex,
                ))
                .when_some(status, |bar, (text, color)| {
                    bar.child(div().px_1().text_xs().text_color(color).child(text))
                })
                .child(step(
                    "terminal-find-up",
                    IconName::ChevronUp,
                    "Previous match, up in the output (Enter)",
                    Direction::Left,
                ))
                .child(step(
                    "terminal-find-down",
                    IconName::ChevronDown,
                    "Next match, down in the output (Shift+Enter)",
                    Direction::Right,
                ))
                .child(
                    Button::new("terminal-find-close")
                        .icon(IconName::Close)
                        .ghost()
                        .xsmall()
                        .tooltip("Close (Esc)")
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.on_close_find(&CloseFind, window, cx)
                        })),
                ),
        )
    }

    fn send_named_key(&mut self, keystroke: &'static str, cx: &mut Context<Self>) {
        if let Ok(keystroke) = Keystroke::parse(keystroke) {
            self.send_key(&keystroke, Phase::Press, cx);
        }
    }

    /// Types a key into the terminal; false when it is not one for it.
    fn send_key(&mut self, keystroke: &Keystroke, phase: Phase, cx: &mut Context<Self>) -> bool {
        let bytes = self
            .session
            .as_ref()
            .and_then(|session| keys::encode(keystroke, session.mode(), phase));
        let Some(bytes) = bytes else {
            return false;
        };
        self.write_input(bytes, cx);
        true
    }

    /// Sends what was typed to the program, and shows the end of the output.
    fn write_input(&mut self, bytes: Vec<u8>, cx: &mut Context<Self>) {
        self.clear_selection();
        if let Some(session) = &self.session {
            session.scroll(Scroll::Bottom);
            session.write(bytes);
        }
        cx.notify();
    }

    fn has_selection(&self) -> bool {
        self.session.as_ref().is_some_and(|s| {
            s.term()
                .lock()
                .selection
                .as_ref()
                .is_some_and(|sel| !sel.is_empty())
        })
    }

    fn clear_selection(&mut self) {
        if let Some(session) = &self.session {
            session.term().lock().selection = None;
        }
    }

    fn selection_text(&self) -> Option<String> {
        let session = self.session.as_ref()?;
        let text = session.term().lock().selection_to_string()?;
        (!text.is_empty()).then_some(text)
    }

    pub fn copy_selection(&mut self, cx: &mut Context<Self>) {
        if let Some(text) = self.selection_text() {
            cx.write_to_clipboard(ClipboardItem::new_string(text));
        }
    }

    pub fn paste_clipboard(&mut self, cx: &mut Context<Self>) {
        if let (Some(session), Some(text)) = (
            &self.session,
            cx.read_from_clipboard().and_then(|item| item.text()),
        ) {
            session.scroll(Scroll::Bottom);
            session.paste(&text);
        }
        cx.notify();
    }

    fn grid_point(&self, position: Point<Pixels>) -> Option<(GridPoint, Side)> {
        let layout = self.layout.get()?;
        let session = self.session.as_ref()?;
        let display_offset = session.term().lock().grid().display_offset();
        let x = f32::from(position.x - layout.origin.x);
        let y = f32::from(position.y - layout.origin.y);
        let cell_w = f32::from(layout.cell.width);
        let cell_h = f32::from(layout.cell.height);
        let col = (x / cell_w).floor().clamp(0., (layout.columns - 1) as f32);
        let row = (y / cell_h).floor().clamp(0., (layout.lines - 1) as f32);
        let side = if (x / cell_w).fract() < 0.5 {
            Side::Left
        } else {
            Side::Right
        };
        Some((
            GridPoint::new(
                Line(row as i32 - display_offset as i32),
                Column(col as usize),
            ),
            side,
        ))
    }

    fn viewport_cell(&self, position: Point<Pixels>) -> Option<(usize, usize)> {
        let layout = self.layout.get()?;
        let x = f32::from(position.x - layout.origin.x).max(0.);
        let y = f32::from(position.y - layout.origin.y).max(0.);
        let col = ((x / f32::from(layout.cell.width)) as usize).min(layout.columns - 1);
        let row = ((y / f32::from(layout.cell.height)) as usize).min(layout.lines - 1);
        Some((col, row))
    }

    // ---------------------------------------------------------------- links

    /// Which links a click follows with these modifier keys held, if any.
    fn follows(&self, modifiers: &Modifiers, cx: &App) -> Option<Follows> {
        // Shift selects text, over a link too.
        if modifiers.shift {
            return None;
        }
        if modifiers.secondary(cx) {
            return Some(Follows::All);
        }
        // Also when the program reads the mouse itself, as JetBrains does:
        // it gets every click that is not on a link.
        Some(Follows::Plain)
    }

    /// The link at a position in the window. Asks the file system when the
    /// text there reads like a path.
    fn link_at(&mut self, position: Point<Pixels>, follows: Follows) -> Option<HoveredLink> {
        let layout = self.layout.get()?;
        let inside = position.x >= layout.origin.x
            && position.y >= layout.origin.y
            && position.x < layout.origin.x + layout.cell.width * layout.columns as f32
            && position.y < layout.origin.y + layout.cell.height * layout.lines as f32;
        if !inside {
            return None;
        }
        let (point, _) = self.grid_point(position)?;
        let text = read_link_text(self.session.as_ref()?.term().lock().grid(), point)?;
        let (chars, cells, index) = match text {
            LinkText::Marked { link, label } => {
                let target = links::address_target(link.uri(), links::this_host())?;
                // Where it leads is not in sight unless the text is the
                // address itself.
                let hint = (label.trim() != link.uri().trim()).then(|| target.describe().into());
                return Some(HoveredLink {
                    target,
                    cells: LinkCells::Marked(link),
                    hint,
                });
            }
            LinkText::Line {
                chars,
                cells,
                index,
            } => (chars, cells, index),
        };
        if let Some(range) = links::address_at(&chars, index) {
            let address: String = chars[range.clone()].iter().collect();
            return Some(HoveredLink {
                target: links::address_target(&address, links::this_host())?,
                cells: LinkCells::Rows(rows_of(&cells, range)),
                hint: None,
            });
        }
        let mut candidates = links::path_candidates(&chars, index);
        if follows == Follows::Plain {
            candidates.retain(|candidate| candidate.line.is_some());
        }
        if candidates.is_empty() {
            return None;
        }
        let known = self
            .file_lookup
            .as_ref()
            .filter(|known| known.candidates == candidates && known.at.elapsed() < LOOKUP_AGE);
        let found = match known {
            Some(known) => known.found.clone(),
            None => {
                let folders = self.link_folders();
                let home = dirs::home_dir();
                let found = candidates.iter().find_map(|candidate| {
                    let target = links::resolve(candidate, &folders, home.as_deref())?;
                    Some((target, candidate.range.clone()))
                });
                self.file_lookup = Some(FileLookup {
                    candidates,
                    found: found.clone(),
                    at: Instant::now(),
                });
                found
            }
        };
        let (target, range) = found?;
        Some(HoveredLink {
            target,
            cells: LinkCells::Rows(rows_of(&cells, range)),
            hint: None,
        })
    }

    /// The folders a path in the output may be written from: where the
    /// terminal's programs are now, then where the shell started.
    fn link_folders(&mut self) -> Vec<PathBuf> {
        if let Some((read, folders)) = &self.link_folders
            && read.elapsed() < LOOKUP_AGE
        {
            return folders.clone();
        }
        let mut folders = self
            .session
            .as_ref()
            .map(Session::working_folders)
            .unwrap_or_default();
        folders.extend(
            self.start_folder
                .clone()
                .filter(|folder| !folders.contains(folder)),
        );
        self.link_folders = Some((Instant::now(), folders.clone()));
        folders
    }

    /// Finds the link under the pointer again: the pointer moved, a
    /// modifier key changed, or the text did.
    fn refresh_hover(&mut self, cx: &mut Context<Self>) {
        let dragging = self.selecting || self.link_press.as_ref().is_some_and(|press| press.moved);
        let hovered = match self.pointer {
            Some((position, modifiers)) if !dragging => self
                .follows(&modifiers, cx)
                .and_then(|follows| self.link_at(position, follows)),
            _ => None,
        };
        if hovered != self.hovered {
            self.hovered = hovered;
            cx.notify();
        }
    }

    /// Opens what a link leads to.
    fn follow(&mut self, target: Target, cx: &mut Context<Self>) {
        match target {
            // Handed to the system as it is, never through a shell: the
            // address is whatever a program printed.
            Target::Url(url) => cx.open_url(&url),
            Target::File { path, line, column } => {
                cx.emit(TerminalEvent::OpenFile { path, line, column })
            }
            Target::Folder(path) => cx.open_with_system(&path),
        }
    }

    fn on_hover(&mut self, hovered: &bool, _: &mut Window, cx: &mut Context<Self>) {
        if !hovered {
            self.pointer = None;
            self.refresh_hover(cx);
        }
    }

    fn on_modifiers_changed(
        &mut self,
        event: &ModifiersChangedEvent,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some((_, modifiers)) = &mut self.pointer {
            *modifiers = event.modifiers;
            self.refresh_hover(cx);
        }
    }

    fn mouse_mode(&self, modifiers: &Modifiers) -> bool {
        // Shift bypasses mouse reporting so text can still be selected.
        !modifiers.shift
            && self
                .session
                .as_ref()
                .is_some_and(|s| s.mode().intersects(TermMode::MOUSE_MODE))
    }

    fn report_mouse(
        &self,
        button: u8,
        pressed: bool,
        position: Point<Pixels>,
        modifiers: &Modifiers,
    ) {
        let (Some(session), Some((col, row))) = (&self.session, self.viewport_cell(position))
        else {
            return;
        };
        let mut code = button;
        if modifiers.shift {
            code += 4;
        }
        if modifiers.alt {
            code += 8;
        }
        if modifiers.control {
            code += 16;
        }
        let mode = session.mode();
        if mode.contains(TermMode::SGR_MOUSE) {
            let suffix = if pressed { 'M' } else { 'm' };
            session.write(format!("\x1b[<{code};{};{}{suffix}", col + 1, row + 1).into_bytes());
        } else {
            let code = if pressed { code } else { 3 + (code & !3) };
            if col < 223 && row < 223 {
                session.write(vec![
                    0x1b,
                    b'[',
                    b'M',
                    32 + code,
                    32 + col as u8 + 1,
                    32 + row as u8 + 1,
                ]);
            }
        }
    }

    fn on_mouse_down(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        window.focus(&self.focus_handle, cx);
        self.pointer = Some((event.position, event.modifiers));
        self.link_press = None;
        if event.button == MouseButton::Left
            && event.click_count == 1
            && let Some(follows) = self.follows(&event.modifiers, cx)
        {
            // Read again: the click acts on what is there now.
            self.file_lookup = None;
            self.link_folders = None;
            if let Some(link) = self.link_at(event.position, follows) {
                self.link_press = Some(LinkPress {
                    target: link.target,
                    at: event.position,
                    moved: false,
                    kept_from_program: self.mouse_mode(&event.modifiers),
                    plain: follows == Follows::Plain,
                    forwarded: false,
                });
            }
        }
        if self.mouse_mode(&event.modifiers) {
            if self.link_press.is_some() {
                return;
            }
            let button = match event.button {
                MouseButton::Left => 0,
                MouseButton::Middle => 1,
                MouseButton::Right => 2,
                _ => return,
            };
            self.report_mouse(button, true, event.position, &event.modifiers);
            self.reported_cell = self.viewport_cell(event.position);
            // The program reads the right button: no menu (Shift+right-click
            // opens it).
            if event.button == MouseButton::Right {
                cx.stop_propagation();
            }
            return;
        }
        match event.button {
            MouseButton::Left => {
                let Some((point, side)) = self.grid_point(event.position) else {
                    return;
                };
                let ty = match event.click_count {
                    2 => SelectionType::Semantic,
                    3 => SelectionType::Lines,
                    _ => SelectionType::Simple,
                };
                // Shift+click moves the end of the selection there, as in
                // other terminals: click, scroll, Shift+click.
                let extend = event.modifiers.shift && event.click_count == 1;
                if let Some(session) = &self.session {
                    let mut term = session.term().lock();
                    match term.selection.as_mut() {
                        Some(selection) if extend => selection.update(point, side),
                        _ => term.selection = Some(Selection::new(ty, point, side)),
                    }
                }
                self.selecting = true;
                self.drag_at = None;
                cx.notify();
            }
            MouseButton::Middle => {
                if let (Some(session), Some(text)) = (&self.session, read_primary(cx)) {
                    session.paste(&text);
                }
            }
            _ => {}
        }
    }

    fn on_mouse_move(&mut self, event: &MouseMoveEvent, _: &mut Window, cx: &mut Context<Self>) {
        // Files dragged over the terminal: not a mouse the program reads.
        if cx.has_active_drag() {
            return;
        }
        self.pointer = Some((event.position, event.modifiers));
        if event.pressed_button.is_none() {
            // A press that was released elsewhere is over.
            self.link_press = None;
            self.end_selection(cx);
            self.refresh_hover(cx);
            self.report_motion(None, event.position, &event.modifiers);
            return;
        }
        let mut forward_press = None;
        if let Some(press) = &mut self.link_press {
            if !press.moved && near(press.at, event.position) {
                // Still a click on the link, not a selection.
                return;
            }
            if !press.moved && press.kept_from_program && press.plain {
                press.forwarded = true;
                forward_press = Some(press.at);
            }
            press.moved = true;
            let swallowed = press.kept_from_program && !press.forwarded;
            if self.hovered.take().is_some() {
                cx.notify();
            }
            if let Some(at) = forward_press {
                self.report_mouse(0, true, at, &event.modifiers);
            }
            if swallowed {
                return;
            }
        }
        if self.mouse_mode(&event.modifiers) {
            let button = match event.pressed_button {
                Some(MouseButton::Left) => 0,
                Some(MouseButton::Middle) => 1,
                Some(MouseButton::Right) => 2,
                _ => return,
            };
            self.report_motion(Some(button), event.position, &event.modifiers);
            return;
        }
        self.drag_selection(event.position, &event.modifiers, cx);
    }

    /// The pointer moved elsewhere in the window, off the terminal: a
    /// selection being dragged follows it.
    fn on_mouse_move_outside(&mut self, event: &MouseMoveEvent, cx: &mut Context<Self>) {
        if !self.selecting {
            return;
        }
        if event.pressed_button != Some(MouseButton::Left) {
            // Released where it was not seen.
            self.end_selection(cx);
            return;
        }
        self.drag_selection(event.position, &event.modifiers, cx);
    }

    /// Moves the end of the selection being dragged to a position in the
    /// window. Above or below the grid the output scrolls, on a timer
    /// while the pointer rests there, so the selection can reach lines out
    /// of sight.
    fn drag_selection(
        &mut self,
        position: Point<Pixels>,
        modifiers: &Modifiers,
        cx: &mut Context<Self>,
    ) {
        if !self.selecting || self.mouse_mode(modifiers) {
            return;
        }
        // Still a click on a link, not a selection.
        if self
            .link_press
            .as_ref()
            .is_some_and(|press| !press.moved && near(press.at, position))
        {
            return;
        }
        self.drag_at = Some(position);
        self.extend_selection(position, cx);
        if self.autoscroll.is_none() && self.autoscroll_lines(position).is_some() {
            self.autoscroll = Some(cx.spawn(async move |this, cx| {
                loop {
                    cx.background_executor().timer(AUTOSCROLL_TICK).await;
                    match this.update(cx, |view, cx| view.autoscroll_tick(cx)) {
                        Ok(true) => {}
                        _ => break,
                    }
                }
            }));
        }
    }

    /// Moves the end of the selection to the cell at a position; past the
    /// edges of the grid, to the nearest cell.
    fn extend_selection(&mut self, position: Point<Pixels>, cx: &mut Context<Self>) {
        if let (Some((point, side)), Some(session)) = (self.grid_point(position), &self.session) {
            if let Some(selection) = session.term().lock().selection.as_mut() {
                selection.update(point, side);
            }
            cx.notify();
        }
    }

    /// How many lines a drag at a position scrolls by each tick: up into
    /// the scrollback above the grid, down below it, faster the farther the
    /// pointer is. None over the grid.
    fn autoscroll_lines(&self, position: Point<Pixels>) -> Option<i32> {
        let layout = self.layout.get()?;
        let top = layout.origin.y;
        let bottom = top + layout.cell.height * layout.lines as f32;
        let (distance, up) = if position.y < top {
            (top - position.y, true)
        } else if position.y >= bottom {
            (position.y - bottom, false)
        } else {
            return None;
        };
        let lines = (f32::from(distance) / f32::from(layout.cell.height)) as i32 + 1;
        let lines = lines.min(AUTOSCROLL_MAX_LINES);
        Some(if up { lines } else { -lines })
    }

    /// One step of scrolling while a selection is dragged past an edge.
    /// False, and over, when the drag ended or came back over the grid.
    fn autoscroll_tick(&mut self, cx: &mut Context<Self>) -> bool {
        let step = self
            .drag_at
            .filter(|_| self.selecting)
            .and_then(|position| Some((position, self.autoscroll_lines(position)?)));
        let (Some((position, lines)), Some(session)) = (step, &self.session) else {
            self.autoscroll = None;
            return false;
        };
        let offset = || session.term().lock().grid().display_offset();
        let before = offset();
        session.scroll(Scroll::Delta(lines));
        if offset() != before {
            self.extend_selection(position, cx);
        }
        true
    }

    /// The selection is made: it becomes the primary selection.
    fn end_selection(&mut self, cx: &mut Context<Self>) {
        if !self.selecting {
            return;
        }
        self.selecting = false;
        self.drag_at = None;
        self.autoscroll = None;
        if let Some(text) = self.selection_text() {
            write_primary(text, cx);
        }
    }

    /// Tells the program where the pointer moved, a button held or not,
    /// once per cell, as far as it asked: 1002 for drags, 1003 for every
    /// move (which is how a program knows what is under the pointer).
    fn report_motion(
        &mut self,
        button: Option<u8>,
        position: Point<Pixels>,
        modifiers: &Modifiers,
    ) {
        if !self.mouse_mode(modifiers) {
            return;
        }
        let Some(mode) = self.session.as_ref().map(|s| s.mode()) else {
            return;
        };
        let asked = match button {
            Some(_) => mode.intersects(TermMode::MOUSE_DRAG | TermMode::MOUSE_MOTION),
            None => mode.contains(TermMode::MOUSE_MOTION),
        };
        let cell = self.viewport_cell(position);
        if !asked || cell.is_none() || cell == self.reported_cell {
            return;
        }
        self.reported_cell = cell;
        // 3 is "no button"; 32 marks a move.
        self.report_mouse(32 + button.unwrap_or(3), true, position, modifiers);
    }

    fn on_mouse_up(&mut self, event: &MouseUpEvent, _: &mut Window, cx: &mut Context<Self>) {
        if cx.has_active_drag() {
            return;
        }
        if event.button == MouseButton::Left
            && let Some(press) = self.link_press.take()
        {
            if !press.moved && near(press.at, event.position) {
                self.selecting = false;
                self.clear_selection();
                // Marked again when the pointer moves next: the modifier
                // key held for the click may be let go meanwhile, unseen.
                self.hovered = None;
                self.follow(press.target, cx);
                cx.notify();
                return;
            }
            if press.kept_from_program && !press.forwarded {
                return;
            }
        }
        if self.mouse_mode(&event.modifiers) {
            let button = match event.button {
                MouseButton::Left => 0,
                MouseButton::Middle => 1,
                MouseButton::Right => 2,
                _ => return,
            };
            self.report_mouse(button, false, event.position, &event.modifiers);
            return;
        }
        if self.selecting {
            self.end_selection(cx);
            self.refresh_hover(cx);
        }
    }

    /// A button let go elsewhere in the window, off the terminal: a
    /// selection dragged there is made.
    fn on_mouse_up_outside(&mut self, event: &MouseUpEvent, cx: &mut Context<Self>) {
        if event.button == MouseButton::Left && self.selecting {
            self.link_press = None;
            self.end_selection(cx);
        }
    }

    fn on_scroll(&mut self, event: &ScrollEvent, _: &mut Window, cx: &mut Context<Self>) {
        let Some(layout) = self.layout.get() else {
            return;
        };
        let lines = match event.delta {
            ScrollDelta::Lines(delta) => delta.y.round() as i32,
            ScrollDelta::Pixels(delta) => {
                (f32::from(delta.y) / f32::from(layout.cell.height)).round() as i32
            }
        };
        if lines == 0 {
            return;
        }
        let Some(session) = &self.session else {
            return;
        };
        let mode = session.mode();
        if mode.intersects(TermMode::MOUSE_MODE) && !event.modifiers.shift {
            let button = if lines > 0 { 64 } else { 65 };
            for _ in 0..lines.unsigned_abs().min(10) {
                self.report_mouse(button, true, event.position, &event.modifiers);
            }
        } else if mode.contains(TermMode::ALT_SCREEN | TermMode::ALTERNATE_SCROLL) {
            // Programs like `less` and `man` get arrow keys for the wheel.
            let key = if lines > 0 { "A" } else { "B" };
            let prefix = if mode.contains(TermMode::APP_CURSOR) {
                "\x1bO"
            } else {
                "\x1b["
            };
            let seq = format!("{prefix}{key}").repeat(lines.unsigned_abs() as usize);
            session.write(seq.into_bytes());
        } else {
            session.scroll(Scroll::Delta(lines));
            // Scrolling while a selection is dragged takes it along.
            self.drag_selection(event.position, &event.modifiers, cx);
        }
        cx.stop_propagation();
        self.pointer = Some((event.position, event.modifiers));
        self.refresh_hover(cx);
        cx.notify();
    }
}

/// How often the output scrolls while a selection is dragged past an edge.
const AUTOSCROLL_TICK: Duration = Duration::from_millis(50);
/// The most lines one tick scrolls by, with the pointer far past the edge.
const AUTOSCROLL_MAX_LINES: i32 = 20;

/// Whether two positions are one click apart at most, not a drag.
fn near(a: Point<Pixels>, b: Point<Pixels>) -> bool {
    (a.x - b.x).abs() <= px(4.) && (a.y - b.y).abs() <= px(4.)
}

/// What is at a cell of the grid, to find a link in.
enum LinkText {
    /// A link the program marked, and its text on that row.
    Marked { link: Hyperlink, label: String },
    /// The line of text through the cell; one the terminal wrapped is one
    /// line. With the cell of each character (grid line, column, width in
    /// columns) and the index of the character at the cell.
    Line {
        chars: Vec<char>,
        cells: Vec<(i32, usize, usize)>,
        index: usize,
    },
}

/// How many rows up and down a wrapped line is followed.
const MAX_WRAPPED_ROWS: i32 = 24;

fn read_link_text(grid: &Grid<GridCell>, point: GridPoint) -> Option<LinkText> {
    let columns = grid.columns();
    if columns == 0 {
        return None;
    }
    let (top, bottom) = (grid.topmost_line(), grid.bottommost_line());
    let line = point.line.clamp(top, bottom);
    let mut column = point.column.0.min(columns - 1);
    // The second half of a wide character belongs to its first.
    if column > 0
        && grid[line][Column(column)]
            .flags
            .contains(Flags::WIDE_CHAR_SPACER)
    {
        column -= 1;
    }
    let spacer = Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER;
    let letter = |cell: &GridCell| if cell.c == '\0' { ' ' } else { cell.c };

    if let Some(link) = grid[line][Column(column)].hyperlink() {
        let marked = |column: usize| grid[line][Column(column)].hyperlink().as_ref() == Some(&link);
        let mut first = column;
        while first > 0 && marked(first - 1) {
            first -= 1;
        }
        let mut last = column;
        while last + 1 < columns && marked(last + 1) {
            last += 1;
        }
        let label = (first..=last)
            .map(|column| &grid[line][Column(column)])
            .filter(|cell| !cell.flags.intersects(spacer))
            .map(letter)
            .collect();
        return Some(LinkText::Marked { link, label });
    }

    let wraps = |line: Line| {
        grid[line][Column(columns - 1)]
            .flags
            .contains(Flags::WRAPLINE)
    };
    let mut first = line;
    while first > top && line.0 - first.0 < MAX_WRAPPED_ROWS && wraps(first - 1) {
        first -= 1;
    }
    let mut last = line;
    while last < bottom && last.0 - line.0 < MAX_WRAPPED_ROWS && wraps(last) {
        last += 1;
    }
    let mut chars = Vec::new();
    let mut cells = Vec::new();
    let mut index = None;
    for row in first.0..=last.0 {
        for at in 0..columns {
            let cell = &grid[Line(row)][Column(at)];
            if cell.flags.intersects(spacer) {
                continue;
            }
            if row == line.0 && at == column {
                index = Some(chars.len());
            }
            let width = if cell.flags.contains(Flags::WIDE_CHAR) {
                2
            } else {
                1
            };
            chars.push(letter(cell));
            cells.push((row, at, width));
        }
    }
    Some(LinkText::Line {
        chars,
        cells,
        index: index?,
    })
}

/// The rows a range of a line's characters covers, and the columns in each.
fn rows_of(cells: &[(i32, usize, usize)], range: Range<usize>) -> Vec<(i32, Range<usize>)> {
    let mut rows: Vec<(i32, Range<usize>)> = Vec::new();
    for &(line, column, width) in cells.get(range).unwrap_or_default() {
        match rows.last_mut() {
            Some((last, columns)) if *last == line => columns.end = column + width,
            _ => rows.push((line, column..column + width)),
        }
    }
    rows
}

impl Render for TerminalView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = Palette::new(cx);
        let base = div()
            .id("terminal")
            .key_context("Terminal")
            .track_focus(&self.focus_handle)
            .relative()
            .size_full()
            .bg(palette.background);

        let Some(session) = &self.session else {
            return base
                .p_3()
                .text_color(cx.theme().danger)
                .child(self.error.clone().unwrap_or_default());
        };

        // The pointer went elsewhere while this tab was not in sight: no
        // link is under it then.
        if self
            .pointer
            .is_some_and(|(position, _)| position != window.mouse_position())
        {
            self.pointer = None;
            self.hovered = None;
        }

        let term = session.term().clone();
        let this = cx.entity();
        let layout_cell = self.layout.clone();
        let focused = self.focus_handle.is_focused(window);
        let mono_family = cx.theme().mono_font_family.clone();
        let link = self.hovered.as_ref().map(|link| link.cells.clone());
        let over_link = link.is_some();
        let find_paint = self.find.as_ref().and_then(|find| {
            Some(FindPaint {
                search: find.search.clone()?,
                focused: find.focused.clone(),
            })
        });
        let find_bar = self.render_find(cx);
        // Where the link leads, in a corner as browsers show it: at the top
        // while the pointer is near the bottom.
        let hint = self.hovered.as_ref().and_then(|link| link.hint.clone());
        let hint_at_top =
            self.pointer
                .zip(self.layout.get())
                .is_some_and(|((position, _), layout)| {
                    let rows_above = layout.lines.saturating_sub(3) as f32;
                    position.y > layout.origin.y + layout.cell.height * rows_above
                });

        let view = cx.entity().downgrade();
        let drag_view = view.clone();
        // The menu sits on a child: on the focused root its Shift+F10 would
        // take over Rerun Task's.
        let surface = div()
            .id("terminal-surface")
            .size_full()
            .on_mouse_down(MouseButton::Left, cx.listener(Self::on_mouse_down))
            .on_mouse_down(MouseButton::Middle, cx.listener(Self::on_mouse_down))
            .on_mouse_down(MouseButton::Right, cx.listener(Self::on_mouse_down))
            .on_mouse_move(cx.listener(Self::on_mouse_move))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .on_mouse_up(MouseButton::Middle, cx.listener(Self::on_mouse_up))
            .on_mouse_up(MouseButton::Right, cx.listener(Self::on_mouse_up))
            .on_scroll(cx.listener(Self::on_scroll))
            .on_hover(cx.listener(Self::on_hover))
            .cursor(if over_link {
                CursorStyle::PointingHand
            } else {
                CursorStyle::IBeam
            })
            .child(
                canvas(
                    move |bounds, window, cx| {
                        let font = font(mono_family.clone());
                        let size_px = crate::themes::terminal_font_size(cx);
                        let font_size = px(size_px);
                        let font_id = window.text_system().resolve_font(&font);
                        let cell_width = window
                            .text_system()
                            .advance(font_id, font_size, 'm')
                            .map(|size| size.width)
                            .unwrap_or(px(8.));
                        let cell = size(cell_width, px((size_px * LINE_HEIGHT_FACTOR).round()));
                        let origin =
                            point(bounds.origin.x + px(PADDING_X), bounds.origin.y + px(2.));
                        let usable_w = f32::from(bounds.size.width) - 2. * PADDING_X;
                        let usable_h = f32::from(bounds.size.height) - 2.;
                        let current = this.read(cx).session.as_ref().map(|session| {
                            let size = session.size();
                            (size.columns, size.lines)
                        });
                        let (columns, lines) = grid_that_fits(
                            usable_w / f32::from(cell.width),
                            usable_h / f32::from(cell.height),
                            current,
                        );
                        let layout = Layout {
                            origin,
                            cell,
                            font_size,
                            columns,
                            lines,
                        };
                        layout_cell.set(Some(layout));
                        this.update(cx, |view, _| view.resize(layout));
                        let hitbox = window.insert_hitbox(bounds, HitboxBehavior::Normal);
                        (layout, font, hitbox)
                    },
                    move |_bounds, (layout, font, hitbox), window, cx| {
                        // A selection is dragged on when the pointer leaves
                        // the terminal: the surface hears it only over it.
                        window.on_mouse_event({
                            let (view, hitbox) = (drag_view.clone(), hitbox.clone());
                            move |event: &MouseMoveEvent, phase, window, cx| {
                                if phase == DispatchPhase::Bubble && !hitbox.is_hovered(window) {
                                    _ = view.update(cx, |view, cx| {
                                        view.on_mouse_move_outside(event, cx)
                                    });
                                }
                            }
                        });
                        window.on_mouse_event({
                            let view = drag_view.clone();
                            move |event: &MouseUpEvent, phase, window, cx| {
                                if phase == DispatchPhase::Bubble && !hitbox.is_hovered(window) {
                                    _ = view
                                        .update(cx, |view, cx| view.on_mouse_up_outside(event, cx));
                                }
                            }
                        });
                        let link = link.as_ref();
                        let find = find_paint.as_ref();
                        paint_grid(
                            &term, layout, font, focused, &palette, link, find, window, cx,
                        );
                    },
                )
                .size_full(),
            )
            .drag_over::<ExternalPaths>(|style, _, _, cx| style.bg(cx.theme().drop_target))
            .drag_over::<crate::project_panel::DraggedEntry>(|style, _, _, cx| {
                style.bg(cx.theme().drop_target)
            })
            .on_drop(cx.listener(|this, paths: &ExternalPaths, window, cx| {
                this.drop_paths(paths.paths(), window, cx)
            }))
            .on_drop(cx.listener(
                |this, entry: &crate::project_panel::DraggedEntry, window, cx| {
                    this.drop_paths(&[entry.path().to_path_buf()], window, cx)
                },
            ))
            .context_menu(move |menu, _, cx| Self::context_menu(view.clone(), menu, cx));

        base.on_key_down(cx.listener(Self::on_key_down))
            .on_key_up(cx.listener(Self::on_key_up))
            .on_action(cx.listener(Self::on_send_tab))
            .on_action(cx.listener(Self::on_send_shift_tab))
            .on_action(cx.listener(Self::on_find))
            .on_modifiers_changed(cx.listener(Self::on_modifiers_changed))
            .child(surface)
            .when_some(hint, |this, hint| {
                this.child(
                    div()
                        .absolute()
                        .left_0()
                        .map(|this| {
                            if hint_at_top {
                                this.top_0()
                            } else {
                                this.bottom_0()
                            }
                        })
                        .max_w(relative(0.9))
                        .px_2()
                        .py_0p5()
                        .bg(cx.theme().popover)
                        .border_1()
                        .border_color(cx.theme().border)
                        .text_xs()
                        .text_color(cx.theme().muted_foreground)
                        .truncate()
                        .child(hint),
                )
            })
            .children(find_bar)
    }
}

/// Paths as typed into a shell: quoted where needed, a space after each.
/// A path with a control character in it is left out (a newline would be
/// Enter where bracketed paste is off). PowerShell quotes its own way.
fn quoted_paths(paths: &[PathBuf], powershell: bool) -> String {
    let mut text = String::new();
    for path in paths {
        let path = path.to_string_lossy();
        if path.chars().any(char::is_control) {
            continue;
        }
        let quoted = if powershell {
            if path
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || "\\/._-:".contains(c))
            {
                path.to_string()
            } else {
                format!("'{}'", path.replace('\'', "''"))
            }
        } else {
            super::panel::shell_quote(&path)
        };
        text.push_str(&quoted);
        text.push(' ');
    }
    text
}

/// Selects every line of the output, the scrollback included.
fn select_everything<T>(term: &mut alacritty_terminal::Term<T>) {
    let mut selection = Selection::new(
        SelectionType::Simple,
        GridPoint::new(term.topmost_line(), Column(0)),
        Side::Left,
    );
    selection.update(
        GridPoint::new(term.bottommost_line(), term.last_column()),
        Side::Right,
    );
    term.selection = Some(selection);
}

/// What the find bar marks in the output.
struct FindPaint {
    search: Rc<RefCell<RegexSearch>>,
    focused: Option<Match>,
}

// ------------------------------------------------------------------ painting

struct CellSnapshot {
    /// The character; none for the spacer after a wide one.
    c: Option<char>,
    /// Combining marks over it: rare, so only those cells allocate.
    zerowidth: Option<Box<[char]>>,
    fg: Hsla,
    bg: Option<Hsla>,
    flags: Flags,
    /// Part of the link under the pointer.
    link: bool,
}

impl CellSnapshot {
    fn push_text(&self, text: &mut String) {
        if let Some(c) = self.c {
            text.push(c);
        }
        if let Some(marks) = &self.zerowidth {
            text.extend(marks.iter());
        }
    }

    /// Nothing to draw but its background: a space, or a spacer.
    fn is_blank(&self) -> bool {
        self.c.is_none_or(char::is_whitespace) && self.zerowidth.is_none()
    }
}

/// The narrowest grid a view is resized to.
const MIN_COLUMNS: usize = 10;

/// The grid for a view that has room for `columns` by `lines` cells.
///
/// A view squeezed to a sliver (the window resized to nothing, a panel dragged
/// almost shut) keeps the grid it has. Wrapping the scrollback again at two or
/// three columns takes a lot of memory and time, and pushes nearly all of it
/// past the history limit, where it is lost for good; nothing can be read at
/// that width anyway.
fn grid_that_fits(columns: f32, lines: f32, current: Option<(usize, usize)>) -> (usize, usize) {
    let lines = (lines.floor() as usize).max(1);
    let columns = columns.floor() as usize;
    if columns >= MIN_COLUMNS {
        return (columns, lines);
    }
    current.unwrap_or((MIN_COLUMNS, lines))
}

#[allow(clippy::too_many_arguments)]
fn paint_grid(
    term: &std::sync::Arc<
        alacritty_terminal::sync::FairMutex<alacritty_terminal::Term<super::backend::EventProxy>>,
    >,
    layout: Layout,
    font: Font,
    focused: bool,
    palette: &Palette,
    link: Option<&LinkCells>,
    find: Option<&FindPaint>,
    window: &mut Window,
    cx: &mut App,
) {
    // Copy what is visible, then release the lock before shaping text.
    let (rows, cursor) = {
        let term = term.lock();
        let content = term.renderable_content();
        let display_offset = content.display_offset as i32;
        let lines = term.screen_lines().min(layout.lines);
        let columns = term.columns().min(layout.columns);
        let mut rows: Vec<Vec<CellSnapshot>> =
            (0..lines).map(|_| Vec::with_capacity(columns)).collect();
        let selection = content.selection;
        let cursor_point = content.cursor.point;
        let cursor_shape = content.cursor.shape;
        let colors = content.colors;
        let matches = find
            .map(|find| find::visible_matches(&term, &mut find.search.borrow_mut()))
            .unwrap_or_default();
        let current = find.and_then(|find| find.focused.as_ref());
        let mut next_match = 0;

        for indexed in content.display_iter {
            let row = indexed.point.line.0 + display_offset;
            if row < 0 || row as usize >= lines || indexed.point.column.0 >= columns {
                continue;
            }
            let cell = &indexed.cell;
            let mut fg = palette.resolve(cell.fg, colors, true);
            let mut bg = palette.resolve_bg(cell.bg, colors);
            if cell.flags.contains(Flags::INVERSE) {
                let bg_color = bg.unwrap_or(palette.background);
                bg = Some(fg);
                fg = bg_color;
            }
            if cell.flags.intersects(Flags::DIM) {
                fg = fg.opacity(0.66);
            }
            if cell.flags.contains(Flags::HIDDEN) {
                fg = bg.unwrap_or(palette.background);
            }
            while next_match < matches.len() && *matches[next_match].end() < indexed.point {
                next_match += 1;
            }
            if let Some(found) = matches.get(next_match)
                && *found.start() <= indexed.point
            {
                if current == Some(found) {
                    bg = Some(palette.find_current);
                    fg = palette.find_current_text;
                } else {
                    bg = Some(palette.find_match);
                }
            }
            if selection.is_some_and(|sel| sel.contains(indexed.point)) {
                bg = Some(palette.selection);
            }
            let linked = match link {
                Some(LinkCells::Marked(link)) => cell.hyperlink().as_ref() == Some(link),
                Some(LinkCells::Rows(rows)) => rows.iter().any(|(line, columns)| {
                    *line == indexed.point.line.0 && columns.contains(&indexed.point.column.0)
                }),
                None => false,
            };
            if linked && !cell.flags.contains(Flags::INVERSE) {
                fg = palette.link;
            }
            // No allocation for a cell: a frame copies thousands.
            let spacer = cell.flags.contains(Flags::WIDE_CHAR_SPACER);
            rows[row as usize].push(CellSnapshot {
                c: (!spacer).then_some(if cell.c == '\0' { ' ' } else { cell.c }),
                zerowidth: cell
                    .zerowidth()
                    .filter(|_| !spacer)
                    .map(|marks| marks.into()),
                fg,
                bg,
                flags: cell.flags,
                link: linked,
            });
        }

        let cursor_row = cursor_point.line.0 + display_offset;
        let cursor = (cursor_shape != CursorShape::Hidden
            && cursor_row >= 0
            && (cursor_row as usize) < lines)
            .then_some((cursor_row as usize, cursor_point.column.0, cursor_shape));
        (rows, cursor)
    };

    let cell_w = layout.cell.width;
    let cell_h = layout.cell.height;
    let font_size = layout.font_size;
    let text_offset_y = (cell_h - font_size * 1.2) / 2.;

    for (row_ix, row) in rows.iter().enumerate() {
        let y = layout.origin.y + cell_h * row_ix as f32;

        // Backgrounds, merged across neighbouring cells of one color.
        let mut col = 0;
        while col < row.len() {
            if let Some(bg) = row[col].bg {
                let start = col;
                while col < row.len() && row[col].bg == Some(bg) {
                    col += 1;
                }
                let x = layout.origin.x + cell_w * start as f32;
                window.paint_quad(fill(
                    Bounds::new(point(x, y), size(cell_w * (col - start) as f32, cell_h)),
                    bg,
                ));
            } else {
                col += 1;
            }
        }

        // Text, in runs of one style; a wide character ends its run so the
        // next run starts on its own column again.
        let style_of = |cell: &CellSnapshot| (cell.fg, cell.flags & STYLE_FLAGS, cell.link);
        let mut col = 0;
        while col < row.len() {
            let start = col;
            let style = style_of(&row[col]);
            let mut text = String::with_capacity(row.len() - col);
            while col < row.len() && style_of(&row[col]) == style {
                row[col].push_text(&mut text);
                let wide = row[col].flags.contains(Flags::WIDE_CHAR);
                col += 1;
                if wide {
                    // Include the spacer cell in this run.
                    if col < row.len() && row[col].flags.contains(Flags::WIDE_CHAR_SPACER) {
                        col += 1;
                    }
                    break;
                }
            }
            let (fg, flags, linked) = style;
            if text.trim().is_empty()
                && !linked
                && !flags.intersects(Flags::ALL_UNDERLINES | Flags::STRIKEOUT)
            {
                continue;
            }
            let mut run_font = font.clone();
            if flags.contains(Flags::BOLD) {
                run_font.weight = FontWeight::BOLD;
            }
            if flags.contains(Flags::ITALIC) {
                run_font.style = FontStyle::Italic;
            }
            let underline =
                (linked || flags.intersects(Flags::ALL_UNDERLINES)).then(|| UnderlineStyle {
                    thickness: px(1.),
                    color: Some(fg),
                    wavy: flags.contains(Flags::UNDERCURL),
                });
            let strikethrough = flags
                .contains(Flags::STRIKEOUT)
                .then(|| StrikethroughStyle {
                    thickness: px(1.),
                    color: Some(fg),
                });
            let run = TextRun {
                len: text.len(),
                font: run_font,
                color: fg,
                background_color: None,
                underline,
                strikethrough,
            };
            let several = text.chars().nth(1).is_some();
            let shaped = window.text_system().shape_line(
                text.into(),
                font_size,
                std::slice::from_ref(&run),
                None,
            );
            // A character the font lacks comes from another one, often
            // wider than a cell (◆, an emoji): the run's text after it
            // would slide over the next run. Such a run is drawn
            // a cell at a time, each on its own column.
            let cells = &row[start..col];
            if several && (shaped.width - cell_w * cells.len() as f32).abs() > px(0.5) {
                let decorated = run.underline.is_some() || run.strikethrough.is_some();
                for (n, cell) in cells.iter().enumerate() {
                    let mut one = String::new();
                    cell.push_text(&mut one);
                    if one.is_empty() || (cell.is_blank() && !decorated) {
                        continue;
                    }
                    let run = TextRun {
                        len: one.len(),
                        ..run.clone()
                    };
                    let shaped =
                        window
                            .text_system()
                            .shape_line(one.into(), font_size, &[run], None);
                    let x = layout.origin.x + cell_w * (start + n) as f32;
                    let _ = shaped.paint(
                        point(x, y + text_offset_y),
                        font_size * 1.2,
                        TextAlign::Left,
                        None,
                        window,
                        cx,
                    );
                }
                continue;
            }
            let x = layout.origin.x + cell_w * start as f32;
            let _ = shaped.paint(
                point(x, y + text_offset_y),
                font_size * 1.2,
                TextAlign::Left,
                None,
                window,
                cx,
            );
        }
    }

    // The cursor.
    if let Some((row, col, shape)) = cursor {
        let x = layout.origin.x + cell_w * col as f32;
        let y = layout.origin.y + cell_h * row as f32;
        let cell_bounds = Bounds::new(point(x, y), size(cell_w, cell_h));
        if !focused {
            window.paint_quad(outline(cell_bounds, palette.cursor, BorderStyle::Solid));
        } else {
            match shape {
                CursorShape::Beam => window.paint_quad(fill(
                    Bounds::new(point(x, y), size(px(2.), cell_h)),
                    palette.cursor,
                )),
                CursorShape::Underline => window.paint_quad(fill(
                    Bounds::new(point(x, y + cell_h - px(2.)), size(cell_w, px(2.))),
                    palette.cursor,
                )),
                CursorShape::HollowBlock => {
                    window.paint_quad(outline(cell_bounds, palette.cursor, BorderStyle::Solid))
                }
                _ => {
                    window.paint_quad(fill(cell_bounds, palette.cursor));
                    // Repaint the character under the block in the background color.
                    if let Some(cell) = rows.get(row).and_then(|r| r.get(col))
                        && !cell.is_blank()
                    {
                        let mut text = String::new();
                        cell.push_text(&mut text);
                        let run = TextRun {
                            len: text.len(),
                            font: font.clone(),
                            color: palette.background,
                            background_color: None,
                            underline: None,
                            strikethrough: None,
                        };
                        let shaped =
                            window
                                .text_system()
                                .shape_line(text.into(), font_size, &[run], None);
                        let _ = shaped.paint(
                            point(x, y + text_offset_y),
                            font_size * 1.2,
                            TextAlign::Left,
                            None,
                            window,
                            cx,
                        );
                    }
                }
            }
        }
    }
}

const STYLE_FLAGS: Flags = Flags::BOLD
    .union(Flags::ITALIC)
    .union(Flags::ALL_UNDERLINES)
    .union(Flags::STRIKEOUT);

// ------------------------------------------------------------------- colors

/// The terminal's colors, from the theme (`terminal.*` keys).
#[derive(Clone)]
struct Palette {
    background: Hsla,
    foreground: Hsla,
    cursor: Hsla,
    selection: Hsla,
    /// The link under the pointer.
    link: Hsla,
    /// Find: every match, the one Enter went to, and its text.
    find_match: Hsla,
    find_current: Hsla,
    find_current_text: Hsla,
    ansi: [Hsla; 16],
}

impl Palette {
    fn new(cx: &App) -> Self {
        let theme = cx.theme();
        let extra = crate::themes::extra(cx);
        Self {
            background: extra.terminal_background.unwrap_or(theme.background),
            foreground: extra.terminal_foreground.unwrap_or(theme.foreground),
            cursor: theme.caret,
            selection: theme.selection,
            link: theme.link,
            find_match: extra.terminal_ansi[3].opacity(0.35),
            find_current: extra.terminal_ansi[3],
            find_current_text: hsla(0., 0., 0.08, 1.),
            ansi: extra.terminal_ansi,
        }
    }

    fn rgb_of_index(&self, index: usize) -> Rgb {
        match index {
            0..=15 => hsla_to_rgb(self.ansi[index]),
            16..=231 => {
                let i = index - 16;
                let step = |v: usize| if v == 0 { 0 } else { (55 + v * 40) as u8 };
                Rgb {
                    r: step(i / 36),
                    g: step((i / 6) % 6),
                    b: step(i % 6),
                }
            }
            232..=255 => {
                let v = (8 + (index - 232) * 10) as u8;
                Rgb { r: v, g: v, b: v }
            }
            _ => hsla_to_rgb(self.foreground),
        }
    }

    fn indexed_rgb(&self, index: usize) -> Rgb {
        match index {
            i if i == NamedColor::Foreground as usize => hsla_to_rgb(self.foreground),
            i if i == NamedColor::Background as usize => hsla_to_rgb(self.background),
            i if i == NamedColor::Cursor as usize => hsla_to_rgb(self.cursor),
            i => self.rgb_of_index(i),
        }
    }

    fn resolve(
        &self,
        color: AnsiColor,
        overrides: &alacritty_terminal::term::color::Colors,
        foreground: bool,
    ) -> Hsla {
        match color {
            AnsiColor::Spec(rgb) => rgb_to_hsla(rgb),
            AnsiColor::Indexed(i) => match overrides[i as usize] {
                Some(rgb) => rgb_to_hsla(rgb),
                None => rgb_to_hsla(self.rgb_of_index(i as usize)),
            },
            AnsiColor::Named(named) => {
                if let Some(rgb) = overrides[named] {
                    return rgb_to_hsla(rgb);
                }
                match named {
                    NamedColor::Foreground | NamedColor::BrightForeground => self.foreground,
                    NamedColor::DimForeground => self.foreground.opacity(0.66),
                    NamedColor::Background => {
                        if foreground {
                            self.foreground
                        } else {
                            self.background
                        }
                    }
                    NamedColor::Cursor => self.cursor,
                    named => {
                        let index = named as usize;
                        if (NamedColor::DimBlack as usize..=NamedColor::DimWhite as usize)
                            .contains(&index)
                        {
                            let base = index - NamedColor::DimBlack as usize;
                            rgb_to_hsla(self.rgb_of_index(base)).opacity(0.66)
                        } else {
                            rgb_to_hsla(self.rgb_of_index(index.min(15)))
                        }
                    }
                }
            }
        }
    }

    /// `None` for the default background, which the view already paints.
    fn resolve_bg(
        &self,
        color: AnsiColor,
        overrides: &alacritty_terminal::term::color::Colors,
    ) -> Option<Hsla> {
        match color {
            AnsiColor::Named(NamedColor::Background)
                if overrides[NamedColor::Background].is_none() =>
            {
                None
            }
            color => Some(self.resolve(color, overrides, false)),
        }
    }
}

fn rgb_to_hsla(rgb: Rgb) -> Hsla {
    Rgba {
        r: rgb.r as f32 / 255.,
        g: rgb.g as f32 / 255.,
        b: rgb.b as f32 / 255.,
        a: 1.,
    }
    .into()
}

fn hsla_to_rgb(color: Hsla) -> Rgb {
    let rgba = color.to_rgb();
    Rgb {
        r: (rgba.r * 255.) as u8,
        g: (rgba.g * 255.) as u8,
        b: (rgba.b * 255.) as u8,
    }
}

/// The primary selection of X11 and Wayland: what is selected pastes with the middle button.
/// Other systems have none.
#[cfg(any(target_os = "linux", target_os = "freebsd"))]
fn read_primary(cx: &mut App) -> Option<String> {
    cx.read_from_primary().and_then(|item| item.text())
}

#[cfg(not(any(target_os = "linux", target_os = "freebsd")))]
fn read_primary(_: &mut App) -> Option<String> {
    None
}

#[cfg(any(target_os = "linux", target_os = "freebsd"))]
fn write_primary(text: String, cx: &mut App) {
    cx.write_to_primary(ClipboardItem::new_string(text));
}

#[cfg(not(any(target_os = "linux", target_os = "freebsd")))]
fn write_primary(_: String, _: &mut App) {}

#[cfg(test)]
mod tests {
    use alacritty_terminal::index::{Column, Line, Point as GridPoint};

    use super::super::backend::test_term;
    use super::super::links;
    use super::{
        LinkText, grid_that_fits, quoted_paths, read_link_text, rows_of, select_everything,
    };

    #[test]
    fn dropped_paths_are_quoted_for_the_shell() {
        use std::path::PathBuf;
        let paths = |list: &[&str]| list.iter().map(PathBuf::from).collect::<Vec<_>>();
        assert_eq!(quoted_paths(&[], false), "");
        assert_eq!(
            quoted_paths(&paths(&["/src/main.rs", "/my docs/it's.md"]), false),
            "/src/main.rs '/my docs/it'\\''s.md' "
        );
        // A name with a newline in it is left out.
        assert_eq!(quoted_paths(&paths(&["/a\nb", "/c"]), false), "/c ");
        assert_eq!(
            quoted_paths(&paths(&["C:\\src\\main.rs", "C:\\my docs\\it's.md"]), true),
            "C:\\src\\main.rs 'C:\\my docs\\it''s.md' "
        );
    }

    #[test]
    fn select_all_takes_the_scrollback_too() {
        // Five lines on a screen of two: three are in the scrollback.
        let (mut term, _) = test_term(10, 2, b"one\r\ntwo\r\nthree\r\nfour\r\nfive");
        select_everything(&mut term);
        let text = term.selection_to_string().unwrap();
        assert_eq!(
            text.lines().collect::<Vec<_>>(),
            ["one", "two", "three", "four", "five"]
        );
    }

    #[test]
    fn a_squeezed_view_keeps_its_grid() {
        // Room for the cells: the grid follows the view.
        assert_eq!(grid_that_fits(120.9, 30.2, Some((80, 24))), (120, 30));
        assert_eq!(grid_that_fits(10., 0.4, None), (10, 1));
        // Too narrow to read: the grid stays as it is, scrollback and all.
        assert_eq!(grid_that_fits(2.5, 1., Some((120, 30))), (120, 30));
        assert_eq!(grid_that_fits(-3., -1., Some((120, 30))), (120, 30));
        // A terminal that starts in such a view gets the narrowest grid.
        assert_eq!(grid_that_fits(0., 12., None), (10, 12));
    }

    /// The line of text through a cell, the cells of its characters, and
    /// the index of the character at the cell.
    type Read = (Vec<char>, Vec<(i32, usize, usize)>, usize);

    fn line_at(output: &[u8], columns: usize, lines: usize, line: i32, column: usize) -> Read {
        let (term, _) = test_term(columns, lines, output);
        match read_link_text(term.grid(), GridPoint::new(Line(line), Column(column))) {
            Some(LinkText::Line {
                chars,
                cells,
                index,
            }) => (chars, cells, index),
            _ => panic!("no line of text at {line}:{column}"),
        }
    }

    #[test]
    fn a_wrapped_address_is_one_link() {
        // 20 columns: the address runs over three rows.
        let output = b"see https://example.com/a/very/long/path/that/wraps ok\r\nnext\r\n";
        let address = "https://example.com/a/very/long/path/that/wraps";
        // The pointer on each of the three rows finds the same address.
        for (line, column) in [(0, 6), (1, 3), (2, 10)] {
            let (chars, cells, index) = line_at(output, 20, 6, line, column);
            let range = links::address_at(&chars, index).expect("an address");
            assert_eq!(chars[range.clone()].iter().collect::<String>(), address);
            assert_eq!(
                rows_of(&cells, range),
                [(0, 4..20), (1, 0..20), (2, 0..11)],
                "{line}:{column}"
            );
        }
        // After it, and on the next line, there is none.
        let (chars, _, index) = line_at(output, 20, 6, 2, 12);
        assert_eq!(links::address_at(&chars, index), None);
        let (chars, _, index) = line_at(output, 20, 6, 3, 1);
        assert_eq!(chars.iter().collect::<String>().trim_end(), "next");
        assert_eq!(index, 1);
    }

    #[test]
    fn a_link_the_program_marked() {
        let output = b"Created \x1b]8;;https://github.com/Vallic/web/pull/421\x1b\\PR #421\x1b]8;;\x1b\\ now\r\n";
        let (term, _) = test_term(40, 4, output);
        let at =
            |column: usize| read_link_text(term.grid(), GridPoint::new(Line(0), Column(column)));
        for column in [8, 11, 14] {
            match at(column) {
                Some(LinkText::Marked { link, label }) => {
                    assert_eq!(link.uri(), "https://github.com/Vallic/web/pull/421");
                    assert_eq!(label, "PR #421");
                }
                _ => panic!("no link at column {column}"),
            }
        }
        // Around it is plain text.
        for column in [0, 7, 15, 30] {
            assert!(
                matches!(at(column), Some(LinkText::Line { .. })),
                "column {column}"
            );
        }
    }

    #[test]
    fn wide_characters_take_two_columns() {
        let output = "日本 src/main.rs:3 ok\r\n".as_bytes();
        // On the `c` of `src`: after two wide characters and a space.
        let (chars, cells, index) = line_at(output, 40, 4, 0, 7);
        assert_eq!(chars[index], 'c');
        let candidates = links::path_candidates(&chars, index);
        assert_eq!(candidates.len(), 1);
        assert_eq!(candidates[0].path, "src/main.rs");
        assert_eq!(candidates[0].line, Some(3));
        assert_eq!(rows_of(&cells, candidates[0].range.clone()), [(0, 5..18)]);
        // The second half of a wide character is that character.
        let (chars, cells, index) = line_at(output, 40, 4, 0, 3);
        assert_eq!(chars[index], '本');
        assert_eq!(rows_of(&cells, index..index + 1), [(0, 2..4)]);
    }

    #[test]
    fn reads_lines_that_scrolled_out_of_sight() {
        // Three rows in sight; the first lines are above them.
        let output = b"one src/a.rs:1\r\ntwo\r\nthree\r\nfour\r\nfive\r\n";
        let (term, _) = test_term(30, 3, output);
        let top = alacritty_terminal::grid::Dimensions::topmost_line(term.grid());
        assert_eq!(top, Line(-3));
        let (chars, cells, index) = line_at(output, 30, 3, -3, 5);
        assert_eq!(
            chars.iter().collect::<String>().trim_end(),
            "one src/a.rs:1"
        );
        let candidates = links::path_candidates(&chars, index);
        assert_eq!(rows_of(&cells, candidates[0].range.clone()), [(-3, 4..14)]);
        // A point outside the grid reads the nearest line.
        let (chars, _, _) = line_at(output, 30, 3, -40, 0);
        assert_eq!(
            chars.iter().collect::<String>().trim_end(),
            "one src/a.rs:1"
        );
    }
}
