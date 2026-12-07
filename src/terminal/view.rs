//! A terminal rendered with GPUI: one entity per terminal tab.

use std::cell::Cell;
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use alacritty_terminal::event::Event as TermEvent;
use alacritty_terminal::grid::{Dimensions, Scroll};
use alacritty_terminal::index::{Column, Line, Point as GridPoint, Side};
use alacritty_terminal::selection::{Selection, SelectionType};
use alacritty_terminal::term::TermMode;
use alacritty_terminal::term::cell::Flags;
use alacritty_terminal::vte::ansi::{Color as AnsiColor, CursorShape, NamedColor, Rgb};
use gpui_kit::component::ActiveTheme as _;
use gpui_kit::*;

use super::backend::{GridSize, Launch, Session};
use super::keys::{self, Phase};

actions!(terminal, [SendTab, SendShiftTab]);

/// Tab and Shift+Tab belong to the program in the terminal (completion in
/// a shell, modes in Claude Code); without these the window takes them to
/// move the focus.
pub fn init(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("tab", SendTab, Some("Terminal")),
        KeyBinding::new("shift-tab", SendShiftTab, Some("Terminal")),
    ]);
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
}

#[derive(Clone, Copy)]
struct Layout {
    origin: Point<Pixels>,
    cell: Size<Pixels>,
    font_size: Pixels,
    columns: usize,
    lines: usize,
}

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

    pub fn clear(&mut self, cx: &mut Context<Self>) {
        if let Some(session) = &self.session {
            // Ctrl+L redraws an empty screen in shells and most REPLs.
            session.write(vec![0x0c]);
        }
        cx.notify();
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
                TermEvent::Wakeup
                | TermEvent::Bell
                | TermEvent::MouseCursorDirty
                | TermEvent::CursorBlinkingChange => {}
            }
        }
        cx.notify();
    }

    fn resize(&mut self, layout: Layout) {
        if let Some(session) = &mut self.session {
            session.resize(GridSize {
                columns: layout.columns,
                lines: layout.lines,
                cell_width: f32::from(layout.cell.width) as u16,
                cell_height: f32::from(layout.cell.height) as u16,
            });
        }
    }

    // ---------------------------------------------------------------- input

    fn on_key_down(&mut self, event: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let Some(session) = &self.session else {
            return;
        };
        let keystroke = &event.keystroke;
        let mods = &keystroke.modifiers;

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
    fn on_key_up(&mut self, event: &KeyUpEvent, _: &mut Window, cx: &mut Context<Self>) {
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

    fn on_send_tab(&mut self, _: &SendTab, _: &mut Window, cx: &mut Context<Self>) {
        self.send_named_key("tab", cx);
    }

    fn on_send_shift_tab(&mut self, _: &SendShiftTab, _: &mut Window, cx: &mut Context<Self>) {
        self.send_named_key("shift-tab", cx);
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
        if self.mouse_mode(&event.modifiers) {
            let button = match event.button {
                MouseButton::Left => 0,
                MouseButton::Middle => 1,
                MouseButton::Right => 2,
                _ => return,
            };
            self.report_mouse(button, true, event.position, &event.modifiers);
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
                if let Some(session) = &self.session {
                    session.term().lock().selection = Some(Selection::new(ty, point, side));
                }
                self.selecting = true;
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
        if event.pressed_button.is_none() {
            return;
        }
        if self.mouse_mode(&event.modifiers) {
            let motion = self.session.as_ref().is_some_and(|s| {
                s.mode()
                    .intersects(TermMode::MOUSE_DRAG | TermMode::MOUSE_MOTION)
            });
            if motion && event.pressed_button == Some(MouseButton::Left) {
                self.report_mouse(32, true, event.position, &event.modifiers);
            }
            return;
        }
        if !self.selecting {
            return;
        }
        if let (Some((point, side)), Some(session)) =
            (self.grid_point(event.position), &self.session)
        {
            if let Some(selection) = session.term().lock().selection.as_mut() {
                selection.update(point, side);
            }
            cx.notify();
        }
    }

    fn on_mouse_up(&mut self, event: &MouseUpEvent, _: &mut Window, cx: &mut Context<Self>) {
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
            self.selecting = false;
            if let Some(text) = self.selection_text() {
                write_primary(text, cx);
            }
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
        }
        cx.stop_propagation();
        cx.notify();
    }
}

impl Render for TerminalView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = Palette::new(cx);
        let base = div()
            .id("terminal")
            .key_context("Terminal")
            .track_focus(&self.focus_handle)
            .size_full()
            .bg(palette.background);

        let Some(session) = &self.session else {
            return base
                .p_3()
                .text_color(cx.theme().danger)
                .child(self.error.clone().unwrap_or_default());
        };

        let term = session.term().clone();
        let this = cx.entity();
        let layout_cell = self.layout.clone();
        let focused = self.focus_handle.is_focused(window);
        let mono_family = cx.theme().mono_font_family.clone();

        base.on_key_down(cx.listener(Self::on_key_down))
            .on_key_up(cx.listener(Self::on_key_up))
            .on_action(cx.listener(Self::on_send_tab))
            .on_action(cx.listener(Self::on_send_shift_tab))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::on_mouse_down))
            .on_mouse_down(MouseButton::Middle, cx.listener(Self::on_mouse_down))
            .on_mouse_down(MouseButton::Right, cx.listener(Self::on_mouse_down))
            .on_mouse_move(cx.listener(Self::on_mouse_move))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .on_mouse_up(MouseButton::Middle, cx.listener(Self::on_mouse_up))
            .on_mouse_up(MouseButton::Right, cx.listener(Self::on_mouse_up))
            .on_scroll(cx.listener(Self::on_scroll))
            .cursor(CursorStyle::IBeam)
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
                        let columns = ((usable_w / f32::from(cell.width)).floor() as usize).max(2);
                        let lines = ((usable_h / f32::from(cell.height)).floor() as usize).max(1);
                        let layout = Layout {
                            origin,
                            cell,
                            font_size,
                            columns,
                            lines,
                        };
                        layout_cell.set(Some(layout));
                        this.update(cx, |view, _| view.resize(layout));
                        (layout, font)
                    },
                    move |_bounds, (layout, font), window, cx| {
                        paint_grid(&term, layout, font, focused, &palette, window, cx);
                    },
                )
                .size_full(),
            )
    }
}

// ------------------------------------------------------------------ painting

struct CellSnapshot {
    text: String,
    fg: Hsla,
    bg: Option<Hsla>,
    flags: Flags,
}

fn paint_grid(
    term: &std::sync::Arc<
        alacritty_terminal::sync::FairMutex<alacritty_terminal::Term<super::backend::EventProxy>>,
    >,
    layout: Layout,
    font: Font,
    focused: bool,
    palette: &Palette,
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
            if selection.is_some_and(|sel| sel.contains(indexed.point)) {
                bg = Some(palette.selection);
            }
            let mut text = String::new();
            if !cell.flags.contains(Flags::WIDE_CHAR_SPACER) {
                text.push(if cell.c == '\0' { ' ' } else { cell.c });
                if let Some(zero_width) = cell.zerowidth() {
                    text.extend(zero_width.iter());
                }
            }
            rows[row as usize].push(CellSnapshot {
                text,
                fg,
                bg,
                flags: cell.flags,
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
        let mut col = 0;
        while col < row.len() {
            let start = col;
            let style = (row[col].fg, row[col].flags & STYLE_FLAGS);
            let mut text = String::new();
            while col < row.len() && (row[col].fg, row[col].flags & STYLE_FLAGS) == style {
                text.push_str(&row[col].text);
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
            if text.trim().is_empty()
                && !style.1.intersects(Flags::ALL_UNDERLINES | Flags::STRIKEOUT)
            {
                continue;
            }
            let (fg, flags) = style;
            let mut run_font = font.clone();
            if flags.contains(Flags::BOLD) {
                run_font.weight = FontWeight::BOLD;
            }
            if flags.contains(Flags::ITALIC) {
                run_font.style = FontStyle::Italic;
            }
            let underline = flags
                .intersects(Flags::ALL_UNDERLINES)
                .then(|| UnderlineStyle {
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
            let shaped = window
                .text_system()
                .shape_line(text.into(), font_size, &[run], None);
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
                        && !cell.text.trim().is_empty()
                    {
                        let run = TextRun {
                            len: cell.text.len(),
                            font: font.clone(),
                            color: palette.background,
                            background_color: None,
                            underline: None,
                            strikethrough: None,
                        };
                        let shaped = window.text_system().shape_line(
                            cell.text.clone().into(),
                            font_size,
                            &[run],
                            None,
                        );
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
