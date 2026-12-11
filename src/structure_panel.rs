//! The Structure tool window: symbols of the active file. Click a symbol to
//! jump to it; the symbol around the cursor is highlighted.

use std::time::Duration;

use gpui_kit::component::input::{EditorState, Input, InputEvent, InputState, RopeExt as _};
use gpui_kit::component::{ActiveTheme as _, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::outline::{self, Symbol, SymbolKind};

actions!(structure, [SelectPreviousSymbol, SelectNextSymbol]);

const CONTEXT: &str = "Structure";

pub fn init(cx: &mut App) {
    let inner = Some("Structure > Input");
    crate::keymap::bind_built_in(
        cx,
        [
            KeyBinding::new("up", SelectPreviousSymbol, inner),
            KeyBinding::new("down", SelectNextSymbol, inner),
            KeyBinding::new("escape", crate::workspace::FocusEditor, inner),
        ],
    );
}

struct Target {
    state: Entity<EditorState>,
    grammar: String,
    _subscription: Subscription,
}

pub struct StructurePanel {
    symbols: Vec<Symbol>,
    /// Indices into `symbols` that match the filter.
    visible: Vec<usize>,
    filter: Entity<InputState>,
    target: Option<Target>,
    current: Option<usize>,
    /// The symbols around the caret, outermost first, and where their names
    /// start: the breadcrumbs.
    crumbs: Vec<(SharedString, usize)>,
    scroll_handle: UniformListScrollHandle,
    focus_handle: FocusHandle,
    refresh: Task<()>,
    _subscriptions: Vec<Subscription>,
}

impl Focusable for StructurePanel {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.filter.focus_handle(cx)
    }
}

impl StructurePanel {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let filter = cx.new(|cx| InputState::new(window, cx).placeholder("Filter symbols"));
        let subscription = cx.subscribe_in(
            &filter,
            window,
            |this, _, event: &InputEvent, window, cx| match event {
                InputEvent::Change => {
                    this.apply_filter(cx);
                }
                InputEvent::PressEnter { .. } => {
                    // The symbol picked with the arrow keys, else the first match.
                    let picked = this
                        .current
                        .filter(|c| this.visible.contains(c))
                        .or_else(|| this.visible.first().copied());
                    if let Some(ix) = picked {
                        this.jump(ix, window, cx);
                    }
                }
                _ => {}
            },
        );
        Self {
            symbols: Vec::new(),
            visible: Vec::new(),
            filter,
            target: None,
            current: None,
            crumbs: Vec::new(),
            scroll_handle: UniformListScrollHandle::new(),
            focus_handle: cx.focus_handle(),
            refresh: Task::ready(()),
            _subscriptions: vec![subscription],
        }
    }

    /// Shows the structure of `state`, or nothing.
    pub fn set_target(
        &mut self,
        target: Option<(Entity<EditorState>, String)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let (Some(old), Some((new, _))) = (&self.target, &target)
            && old.state == *new
        {
            return;
        }
        self.target = target.map(|(state, grammar)| {
            let subscription =
                cx.subscribe_in(&state, window, |this, _, event: &InputEvent, _, cx| {
                    if let InputEvent::Change = event {
                        this.schedule_refresh(Duration::from_millis(400), cx);
                    }
                });
            Target {
                state,
                grammar,
                _subscription: subscription,
            }
        });
        self.symbols.clear();
        self.visible.clear();
        self.current = None;
        self.crumbs.clear();
        self.schedule_refresh(Duration::ZERO, cx);
        cx.notify();
    }

    fn schedule_refresh(&mut self, delay: Duration, cx: &mut Context<Self>) {
        let Some(target) = &self.target else {
            return;
        };
        if !outline::has_outline(&target.grammar) {
            // Plain text, or a large file: copying all of it at every edit
            // would find nothing.
            self.refresh = Task::ready(());
            return;
        }
        let state = target.state.clone();
        let grammar = target.grammar.clone();
        self.refresh = cx.spawn(async move |this, cx| {
            if !delay.is_zero() {
                cx.background_executor().timer(delay).await;
            }
            let text = cx.update(|cx| state.read(cx).value().to_string());
            let symbols = cx
                .background_spawn(async move { outline::outline(&grammar, &text) })
                .await;
            _ = this.update(cx, |panel, cx| {
                panel.symbols = symbols;
                panel.apply_filter(cx);
                panel.update_current(cx);
            });
        });
    }

    fn apply_filter(&mut self, cx: &mut Context<Self>) {
        let query = self.filter.read(cx).value().to_lowercase();
        self.visible = self
            .symbols
            .iter()
            .enumerate()
            .filter(|(_, s)| query.is_empty() || s.name.to_lowercase().contains(&query))
            .map(|(ix, _)| ix)
            .collect();
        cx.notify();
    }

    /// Highlights the innermost symbol around the cursor.
    pub fn update_current(&mut self, cx: &mut Context<Self>) {
        let Some(target) = &self.target else {
            return;
        };
        let cursor = target.state.read(cx).cursor();
        let crumbs: Vec<(SharedString, usize)> = outline::enclosing(&self.symbols, cursor)
            .into_iter()
            .map(|ix| {
                let symbol = &self.symbols[ix];
                (symbol.name.clone().into(), symbol.name_start)
            })
            .collect();
        if crumbs != self.crumbs {
            self.crumbs = crumbs;
            cx.notify();
        }
        let current = self
            .symbols
            .iter()
            .enumerate()
            .filter(|(_, s)| s.range.start <= cursor && cursor < s.range.end)
            .max_by_key(|(_, s)| s.depth)
            .map(|(ix, _)| ix);
        if current != self.current {
            self.current = current;
            if let Some(pos) = current.and_then(|c| self.visible.iter().position(|&v| v == c)) {
                self.scroll_handle
                    .scroll_to_item(pos, ScrollStrategy::Center);
            }
            cx.notify();
        }
    }

    /// The symbols around the caret, outermost first, with where each name
    /// starts.
    pub fn crumbs(&self) -> &[(SharedString, usize)] {
        &self.crumbs
    }

    /// Up/Down in the filter: moves the highlight through the visible symbols.
    fn move_selection(&mut self, delta: isize, cx: &mut Context<Self>) {
        if self.visible.is_empty() {
            return;
        }
        let pos = self
            .current
            .and_then(|c| self.visible.iter().position(|&v| v == c));
        let next = match pos {
            Some(pos) => (pos as isize + delta).clamp(0, self.visible.len() as isize - 1) as usize,
            None if delta < 0 => self.visible.len() - 1,
            None => 0,
        };
        self.current = Some(self.visible[next]);
        self.scroll_handle
            .scroll_to_item(next, ScrollStrategy::Nearest);
        cx.notify();
    }

    fn jump(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(target), Some(symbol)) = (&self.target, self.symbols.get(ix)) else {
            return;
        };
        let offset = symbol.name_start;
        target.state.update(cx, |state, cx| {
            let position = state.text().offset_to_position(offset);
            state.set_cursor_position(position, window, cx);
            state.focus(window, cx);
        });
        self.current = Some(ix);
        cx.notify();
    }

    fn badge_color(kind: SymbolKind, cx: &App) -> Hsla {
        let theme = cx.theme();
        match kind {
            SymbolKind::Function | SymbolKind::Method => theme.warning,
            SymbolKind::Class | SymbolKind::Impl => theme.info,
            SymbolKind::Interface | SymbolKind::Type => theme.success,
            SymbolKind::Enum | SymbolKind::Constant => theme.danger,
            SymbolKind::Module | SymbolKind::Heading => theme.primary,
            _ => theme.muted_foreground,
        }
    }

    fn render_symbol(&self, ix: usize, cx: &mut Context<Self>) -> AnyElement {
        let symbol = &self.symbols[ix];
        let theme = cx.theme();
        let selected = self.current == Some(ix);
        let color = Self::badge_color(symbol.kind, cx);
        let indent = if self.filter.read(cx).value().is_empty() {
            symbol.depth
        } else {
            0
        };
        h_flex()
            .id(("symbol", ix))
            .w_full()
            .h(px(22.))
            .pl(px(8. + indent as f32 * 14.))
            .pr_2()
            .gap_1p5()
            .text_sm()
            .whitespace_nowrap()
            .overflow_hidden()
            .when(selected, |this| this.bg(theme.list_active))
            .hover(|this| this.bg(theme.list_hover))
            .child(
                div()
                    .flex_none()
                    .w(px(14.))
                    .h(px(14.))
                    .rounded(px(3.))
                    .bg(color.opacity(0.2))
                    .text_color(color)
                    .text_xs()
                    .font_weight(FontWeight::BOLD)
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(symbol.kind.letter()),
            )
            .child(div().child(symbol.name.clone()))
            .when(!symbol.detail.is_empty(), |this| {
                this.child(
                    div()
                        .text_color(theme.muted_foreground)
                        .child(symbol.detail.clone()),
                )
            })
            .on_click(cx.listener(move |this, _, window, cx| this.jump(ix, window, cx)))
            .into_any_element()
    }
}

impl Render for StructurePanel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let empty = self.visible.is_empty();
        let message = if self.target.is_none() {
            "No file open"
        } else if self.symbols.is_empty() {
            "No structure for this file"
        } else {
            "No matching symbols"
        };
        v_flex()
            .key_context(CONTEXT)
            .on_action(
                cx.listener(|this, _: &SelectPreviousSymbol, _, cx| this.move_selection(-1, cx)),
            )
            .on_action(cx.listener(|this, _: &SelectNextSymbol, _, cx| this.move_selection(1, cx)))
            .track_focus(&self.focus_handle)
            .size_full()
            .bg(theme.sidebar)
            .child(
                div()
                    .p_1()
                    .child(Input::new(&self.filter).small().cleanable(true)),
            )
            .child(div().flex_1().min_h_0().map(|this| {
                if empty {
                    this.p_3()
                        .text_sm()
                        .text_color(theme.muted_foreground)
                        .child(message)
                } else {
                    this.child(crate::scrollbar::list(
                        uniform_list(
                            "structure-symbols",
                            self.visible.len(),
                            cx.processor(|this, range: std::ops::Range<usize>, _, cx| {
                                let mut items = Vec::with_capacity(range.len());
                                for pos in range {
                                    if let Some(&ix) = this.visible.get(pos) {
                                        items.push(this.render_symbol(ix, cx));
                                    }
                                }
                                items
                            }),
                        )
                        .track_scroll(&self.scroll_handle)
                        .size_full(),
                        &self.scroll_handle,
                    ))
                }
            }))
    }
}
