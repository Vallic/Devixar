//! The Search tool window: finds text in the project's files, with match
//! case, whole words and regular expressions. File names are Go to File's
//! job; a link hands the query over. The results stay while you open them
//! one by one.

use std::path::{Path, PathBuf};
use std::time::Duration;

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::{ActiveTheme as _, Selectable as _, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::search::{self, FindMatch, FindOptions};

actions!(tree_search, [SelectPrevious, SelectNext, ClearSearch]);

const CONTEXT: &str = "TreeSearch";
const LINE_LIMIT: usize = 1000;

pub fn init(cx: &mut App) {
    let inner = Some("TreeSearch > Input");
    cx.bind_keys([
        KeyBinding::new("up", SelectPrevious, inner),
        KeyBinding::new("down", SelectNext, inner),
        KeyBinding::new("escape", ClearSearch, inner),
    ]);
}

pub enum TreeSearchEvent {
    /// 0-based line and column.
    Open {
        path: PathBuf,
        line: Option<(u32, u32)>,
    },
    /// The query was cleared: the tree is back.
    Cleared,
    /// Look for a file with this name instead.
    GoToFile(String),
}

pub struct TreeSearch {
    root: PathBuf,
    input: Entity<InputState>,
    options: FindOptions,
    hits: Vec<FindMatch>,
    /// More lines matched than are shown.
    truncated: bool,
    searching: bool,
    selected: usize,
    scroll: UniformListScrollHandle,
    search: Task<()>,
    _subscription: Subscription,
}

impl EventEmitter<TreeSearchEvent> for TreeSearch {}

impl TreeSearch {
    pub fn new(root: PathBuf, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let input = cx.new(|cx| InputState::new(window, cx).placeholder("Search in files"));
        let subscription = cx.subscribe_in(
            &input,
            window,
            |this, _, event: &InputEvent, window, cx| match event {
                InputEvent::Change => this.run(cx),
                InputEvent::PressEnter { secondary, .. } => {
                    this.open_selected(*secondary, window, cx)
                }
                _ => {}
            },
        );
        TreeSearch {
            root,
            input,
            options: FindOptions::default(),
            hits: Vec::new(),
            truncated: false,
            searching: false,
            selected: 0,
            scroll: UniformListScrollHandle::new(),
            search: Task::ready(()),
            _subscription: subscription,
        }
    }

    /// Whether the results are showing instead of the tree.
    pub fn active(&self, cx: &App) -> bool {
        !self.input.read(cx).value().trim().is_empty()
    }

    pub fn input(&self) -> Entity<InputState> {
        self.input.clone()
    }

    fn query(&self, cx: &App) -> String {
        self.input.read(cx).value().trim().to_string()
    }

    fn run(&mut self, cx: &mut Context<Self>) {
        let query = self.query(cx);
        self.selected = 0;
        self.scroll.scroll_to_item(0, ScrollStrategy::Top);
        if query.is_empty() {
            self.hits.clear();
            self.searching = false;
            self.search = Task::ready(());
            cx.emit(TreeSearchEvent::Cleared);
            cx.notify();
            return;
        }
        let root = self.root.clone();
        let options = self.options;
        self.searching = true;
        cx.notify();
        self.search = cx.spawn(async move |this, cx| {
            // Typing fast restarts the search; wait for a pause.
            cx.background_executor()
                .timer(Duration::from_millis(220))
                .await;
            let (hits, truncated) = cx
                .background_spawn(async move {
                    // An unfinished regular expression finds nothing yet.
                    let Some(regex) = search::build_regex(&query, options) else {
                        return (Vec::new(), false);
                    };
                    let mut lines = search::find_in_files(&root, &root, &regex, LINE_LIMIT + 1);
                    let truncated = lines.len() > LINE_LIMIT;
                    lines.truncate(LINE_LIMIT);
                    (lines, truncated)
                })
                .await;
            _ = this.update(cx, |this, cx| {
                this.hits = hits;
                this.truncated = truncated;
                this.searching = false;
                cx.notify();
            });
        });
    }

    fn set_options(&mut self, options: FindOptions, cx: &mut Context<Self>) {
        self.options = options;
        self.run(cx);
    }

    fn open(&mut self, ix: usize, cx: &mut Context<Self>) {
        let Some(m) = self.hits.get(ix) else { return };
        self.selected = ix;
        cx.emit(TreeSearchEvent::Open {
            path: self.root.join(&m.rel),
            line: Some((m.line, m.column)),
        });
        cx.notify();
    }

    fn open_selected(&mut self, _: bool, _: &mut Window, cx: &mut Context<Self>) {
        self.open(self.selected, cx);
    }

    fn move_selection(&mut self, delta: isize, cx: &mut Context<Self>) {
        if self.hits.is_empty() {
            return;
        }
        let last = self.hits.len() as isize - 1;
        self.selected = (self.selected as isize + delta).clamp(0, last) as usize;
        self.scroll
            .scroll_to_item(self.selected, ScrollStrategy::Center);
        cx.notify();
    }

    fn clear(&mut self, _: &ClearSearch, window: &mut Window, cx: &mut Context<Self>) {
        if self.active(cx) {
            self.input
                .update(cx, |input, cx| input.set_value("", window, cx));
            self.run(cx);
        } else {
            cx.emit(TreeSearchEvent::Cleared);
        }
    }

    /// The search bar, always shown.
    pub fn render_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let options = self.options;
        let toggle = |id: &'static str,
                      label: &'static str,
                      tooltip: &'static str,
                      on: bool,
                      set: fn(&mut FindOptions, bool)| {
            Button::new(id)
                .label(label)
                .ghost()
                .xsmall()
                .selected(on)
                .tooltip(tooltip)
                .on_click(cx.listener(move |this, _, _, cx| {
                    let mut options = this.options;
                    set(&mut options, !on);
                    this.set_options(options, cx);
                }))
        };
        v_flex()
            .key_context(CONTEXT)
            .on_action(cx.listener(|this, _: &SelectPrevious, _, cx| this.move_selection(-1, cx)))
            .on_action(cx.listener(|this, _: &SelectNext, _, cx| this.move_selection(1, cx)))
            .on_action(cx.listener(Self::clear))
            .px_2()
            .pb_1()
            .gap_1()
            .child(Input::new(&self.input).small().cleanable(true))
            .child(
                h_flex()
                    .gap_1()
                    .child(toggle(
                        "tree-search-case",
                        "Aa",
                        "Match case (otherwise a capital letter turns it on)",
                        options.case_sensitive,
                        |o, v| o.case_sensitive = v,
                    ))
                    .child(toggle(
                        "tree-search-word",
                        "W",
                        "Whole words",
                        options.whole_word,
                        |o, v| o.whole_word = v,
                    ))
                    .child(toggle(
                        "tree-search-regex",
                        ".*",
                        "Regular expression",
                        options.regex,
                        |o, v| o.regex = v,
                    ))
                    .child(div().flex_1())
                    .child(
                        Button::new("tree-search-files")
                            .label("File names…")
                            .link()
                            .xsmall()
                            .tooltip("Go to File with this text")
                            .on_click(cx.listener(|this, _, _, cx| {
                                let query = this.query(cx);
                                cx.emit(TreeSearchEvent::GoToFile(query));
                            })),
                    ),
            )
    }

    fn render_hit(&self, ix: usize, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let selected = ix == self.selected;
        let row = h_flex()
            .id(("tree-hit", ix))
            .w_full()
            .h(px(24.))
            .px_2()
            .gap_2()
            .overflow_hidden()
            .whitespace_nowrap()
            .text_sm()
            .cursor_pointer()
            .when(selected, |row| row.bg(theme.list_active))
            .when(!selected, |row| row.hover(|s| s.bg(theme.list_hover)))
            .on_click(cx.listener(move |this, _, _, cx| this.open(ix, cx)));
        let m = &self.hits[ix];
        let file = Path::new(&m.rel)
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_default();
        row.child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .font_family(theme.mono_font_family.clone())
                .text_xs()
                .child(search::highlighted(
                    &m.text.clone().into(),
                    &m.highlights,
                    theme.primary,
                )),
        )
        .child(
            div()
                .flex_none()
                .max_w(px(160.))
                .truncate()
                .text_xs()
                .text_color(theme.muted_foreground)
                .child(format!("{file}:{}", m.line + 1)),
        )
        .into_any_element()
    }
}

impl Render for TreeSearch {
    /// The results; the workspace shows them in place of the tree.
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let count = self.hits.len();
        let status = if !self.active(cx) {
            Some("Finds text in the project's files. For file names, use Go to File.".to_string())
        } else if self.searching && count == 0 {
            Some("Searching…".to_string())
        } else if count == 0 {
            Some("Nothing found".to_string())
        } else if self.truncated {
            Some(format!("First {LINE_LIMIT} matching lines"))
        } else {
            None
        };
        v_flex()
            .size_full()
            .when_some(status, |this, status| {
                this.child(
                    div()
                        .px_3()
                        .py_1()
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .child(status),
                )
            })
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .child(
                        uniform_list(
                            "tree-search-hits",
                            count,
                            cx.processor(|this, range: std::ops::Range<usize>, _, cx| {
                                range.map(|ix| this.render_hit(ix, cx)).collect()
                            }),
                        )
                        .track_scroll(&self.scroll)
                        .size_full(),
                    )
                    .vertical_scrollbar(&self.scroll),
            )
    }
}
