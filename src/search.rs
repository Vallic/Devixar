//! Go to File, Recent Files, Find in Files and Run Task: one picker popup
//! with a different source of items each.

use std::cell::Cell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;

use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::list::{List, ListDelegate, ListItem, ListState};
use gpui_kit::component::{
    ActiveTheme as _, IndexPath, Sizable as _, WindowExt as _, h_flex, v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use nucleo_matcher::pattern::{CaseMatching, Normalization, Pattern};
use nucleo_matcher::{Config, Matcher, Utf32Str};

/// What picking an item does.
#[derive(Clone, Debug)]
pub enum Pick {
    File(PathBuf),
    /// 0-based line and column.
    Location {
        path: PathBuf,
        line: u32,
        column: u32,
    },
    Task {
        name: String,
        command: String,
        cwd: Option<PathBuf>,
    },
    Action(&'static str),
    SyntaxTheme(String),
    /// A git branch, by its short name.
    Branch(String),
    /// A coding agent to start in a terminal tab.
    Agent {
        name: String,
        command: String,
        env: Vec<(String, String)>,
    },
    /// A plain shell in a new terminal tab.
    Terminal,
    /// Replace a file or folder with its version on a branch.
    GetFromBranch {
        reference: String,
        path: PathBuf,
    },
    /// Read the active file again in an encoding, or save it in one.
    Encoding {
        encoding: crate::editor::encoding::FileEncoding,
        save: bool,
    },
    /// CRLF line endings for the active file, or LF.
    LineEndings(bool),
    /// A language for the active file, by its id; `None` for the one its
    /// name says.
    Language(Option<String>),
    /// A new scratch file with this extension.
    NewScratch(String),
    /// A text from the clipboard history, by its place in it.
    Paste(usize),
    /// Insert the snippet with this prefix.
    Snippet(String),
}

#[derive(Clone, Debug)]
pub struct PickerItem {
    pub label: SharedString,
    pub detail: SharedString,
    /// Char indices of `label` to highlight.
    pub highlights: Vec<usize>,
    pub pick: Pick,
}

pub type Source = Rc<dyn Fn(String, &mut App) -> Task<Vec<PickerItem>>>;
pub type OnPick = Rc<dyn Fn(Pick, bool, &mut Window, &mut App)>;

actions!(search, [ToggleIncluded, SwitcherNext, SwitcherPrevious]);

const PICKER: &str = "Picker";

pub fn init(cx: &mut App) {
    crate::keymap::bind_built_in(
        cx,
        [
            KeyBinding::new("alt-i", ToggleIncluded, Some(PICKER)),
            // Tab again, with Ctrl still held, in the Ctrl+Tab switcher.
            KeyBinding::new("ctrl-tab", SwitcherNext, Some(PICKER)),
            KeyBinding::new("ctrl-shift-tab", SwitcherPrevious, Some(PICKER)),
        ],
    );
}

/// What switches a picker's toggle and searches again.
type Switch = Rc<dyn Fn(&mut Window, &mut App)>;

/// A choice beside a picker's title, Go to File's "Include ignored files":
/// a click or Alt+I switches it, and the list is searched again.
pub struct PickerToggle {
    pub label: &'static str,
    pub on: Rc<Cell<bool>>,
}

pub struct Picker {
    /// What was searched for last, to search again when a toggle changes.
    query: String,
    items: Vec<PickerItem>,
    selected: Option<usize>,
    source: Source,
    on_pick: OnPick,
    empty_text: SharedString,
    /// Ctrl was let go before the list came: open the first item then.
    pick_on_load: bool,
    /// Picked already; the switcher picks once.
    done: bool,
}

impl ListDelegate for Picker {
    type Item = ListItem;

    fn perform_search(
        &mut self,
        query: &str,
        window: &mut Window,
        cx: &mut Context<ListState<Self>>,
    ) -> Task<()> {
        self.query = query.to_string();
        let search = (self.source)(query.to_string(), cx);
        cx.spawn_in(window, async move |this, window| {
            let items = search.await;
            _ = this.update_in(window, |list, window, cx| {
                let any = !items.is_empty();
                list.delegate_mut().items = items;
                list.set_selected_index(any.then(IndexPath::default), window, cx);
                if any && list.delegate().pick_on_load {
                    list.delegate_mut().confirm(false, window, cx);
                }
                cx.notify();
            });
        })
    }

    fn items_count(&self, _: usize, _: &App) -> usize {
        self.items.len()
    }

    fn render_item(
        &mut self,
        ix: IndexPath,
        _: &mut Window,
        cx: &mut Context<ListState<Self>>,
    ) -> Option<Self::Item> {
        let item = self.items.get(ix.row)?;
        let theme = cx.theme();
        let label = highlighted(&item.label, &item.highlights, theme.primary);
        let file = match &item.pick {
            Pick::File(path) | Pick::Location { path, .. } => Some(path),
            _ => None,
        };
        Some(
            ListItem::new(ix.row)
                .selected(self.selected == Some(ix.row))
                .child(
                    h_flex()
                        .w_full()
                        .gap_3()
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .when_some(file, |row, path| {
                            row.child(
                                gpui_kit::component::Icon::new(crate::file_icons::icon(path))
                                    .small()
                                    .text_color(crate::file_icons::color(path, theme))
                                    .flex_none(),
                            )
                        })
                        .child(div().flex_none().child(label))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .overflow_hidden()
                                .text_ellipsis()
                                .text_sm()
                                .text_color(theme.muted_foreground)
                                .child(item.detail.clone()),
                        ),
                ),
        )
    }

    fn render_empty(
        &mut self,
        _: &mut Window,
        cx: &mut Context<ListState<Self>>,
    ) -> impl IntoElement {
        div()
            .p_4()
            .text_sm()
            .text_color(cx.theme().muted_foreground)
            .child(self.empty_text.clone())
    }

    fn set_selected_index(
        &mut self,
        ix: Option<IndexPath>,
        _: &mut Window,
        _: &mut Context<ListState<Self>>,
    ) {
        self.selected = ix.map(|ix| ix.row);
    }

    fn confirm(&mut self, secondary: bool, window: &mut Window, cx: &mut Context<ListState<Self>>) {
        if self.done {
            return;
        }
        let Some(item) = self.selected.and_then(|ix| self.items.get(ix)) else {
            return;
        };
        self.done = true;
        let pick = item.pick.clone();
        let on_pick = self.on_pick.clone();
        window.close_dialog(cx);
        on_pick(pick, secondary, window, cx);
    }

    fn cancel(&mut self, window: &mut Window, cx: &mut Context<ListState<Self>>) {
        window.close_dialog(cx);
    }
}

pub(crate) fn highlighted(text: &SharedString, indices: &[usize], color: Hsla) -> StyledText {
    if indices.is_empty() {
        return StyledText::new(text.clone());
    }
    let mut highlights = Vec::new();
    for (char_ix, (byte_ix, ch)) in text.char_indices().enumerate() {
        if indices.binary_search(&char_ix).is_ok() {
            highlights.push((
                byte_ix..byte_ix + ch.len_utf8(),
                HighlightStyle {
                    color: Some(color),
                    font_weight: Some(FontWeight::BOLD),
                    ..Default::default()
                },
            ));
        }
    }
    StyledText::new(text.clone()).with_highlights(highlights)
}

/// Asks for one line of text in a small dialog; `on_submit` returns whether
/// to close it.
pub fn prompt_text(
    title: impl Into<SharedString>,
    initial: String,
    window: &mut Window,
    cx: &mut App,
    on_submit: impl Fn(String, &mut Window, &mut App) -> bool + 'static,
) {
    use gpui_kit::component::input::{Input, InputState};
    let title: SharedString = title.into();
    let input = cx.new(|cx| InputState::new(window, cx).default_value(initial));
    let on_submit = Rc::new(on_submit);
    let submit = {
        let (input, on_submit) = (input.clone(), on_submit.clone());
        move |window: &mut Window, cx: &mut App| -> bool {
            let value = input.read(cx).value().trim().to_string();
            !value.is_empty() && on_submit(value, window, cx)
        }
    };
    // Enter in the field confirms through the dialog, whose own Enter is its
    // OK button: a listener for the field's Enter would submit twice.
    let field = input.clone();
    window.open_dialog(cx, move |dialog, _, _| {
        let submit = submit.clone();
        dialog
            .title(title.clone())
            .w(px(420.))
            .child(Input::new(&input))
            .button_props(
                gpui_kit::component::dialog::DialogButtonProps::default()
                    .show_cancel(true)
                    .on_ok(move |_, window, cx| submit(window, cx)),
            )
    });
    // A dialog gives the focus back, on closing, to what had it when it opened:
    // so the field takes the focus only once the dialog is open.
    field.update(cx, |state, cx| {
        state.focus(window, cx);
        state.select_all(window, cx);
    });
}

/// Opens the picker popup.
pub fn open_picker(
    title: impl Into<SharedString>,
    placeholder: &'static str,
    initial_query: &str,
    source: Source,
    on_pick: OnPick,
    window: &mut Window,
    cx: &mut App,
) {
    open_picker_with(
        title,
        placeholder,
        initial_query,
        source,
        on_pick,
        None,
        window,
        cx,
    );
}

/// [`open_picker`] with a choice beside the title.
#[allow(clippy::too_many_arguments)]
pub fn open_picker_with(
    title: impl Into<SharedString>,
    placeholder: &'static str,
    initial_query: &str,
    source: Source,
    on_pick: OnPick,
    toggle: Option<PickerToggle>,
    window: &mut Window,
    cx: &mut App,
) {
    open(
        title,
        placeholder,
        initial_query,
        source,
        on_pick,
        toggle,
        false,
        window,
        cx,
    );
}

/// The Ctrl+Tab switcher: a list that opens its selected item when Ctrl
/// is let go, so a quick Ctrl+Tab goes straight to the first one. Tab, with
/// Ctrl still held, moves down; Shift+Tab up.
pub fn open_switcher(
    title: impl Into<SharedString>,
    placeholder: &'static str,
    source: Source,
    on_pick: OnPick,
    window: &mut Window,
    cx: &mut App,
) {
    open(
        title,
        placeholder,
        "",
        source,
        on_pick,
        None,
        true,
        window,
        cx,
    );
}

/// Opens the selected item, or the first one once the list is there.
fn pick_now(state: &Entity<ListState<Picker>>, window: &mut Window, cx: &mut App) {
    state.update(cx, |list, cx| {
        let picker = list.delegate_mut();
        if picker.selected.is_some() {
            picker.confirm(false, window, cx);
        } else {
            picker.pick_on_load = true;
        }
    });
}

/// Moves the selection `step` rows, round the end of the list.
fn step(state: &Entity<ListState<Picker>>, step: isize, window: &mut Window, cx: &mut App) {
    state.update(cx, |list, cx| {
        let count = list.delegate().items.len();
        if count == 0 {
            return;
        }
        let row = list.selected_index().map_or(0, |ix| ix.row);
        let next = (row as isize + step).rem_euclid(count as isize) as usize;
        list.set_selected_index(Some(IndexPath::new(next)), window, cx);
        list.scroll_to_selected_item(window, cx);
        cx.notify();
    });
}

#[allow(clippy::too_many_arguments)]
fn open(
    title: impl Into<SharedString>,
    placeholder: &'static str,
    initial_query: &str,
    source: Source,
    on_pick: OnPick,
    toggle: Option<PickerToggle>,
    switcher: bool,
    window: &mut Window,
    cx: &mut App,
) {
    let picker = Picker {
        query: String::new(),
        items: Vec::new(),
        selected: None,
        source,
        on_pick,
        empty_text: "Nothing found".into(),
        pick_on_load: false,
        done: false,
    };
    let state = cx.new(|cx| ListState::new(picker, window, cx).searchable(true));
    let title: SharedString = title.into();
    let initial_query = initial_query.to_string();
    state.update(cx, |list, cx| list.set_query(&initial_query, window, cx));
    let list = state.clone();
    // Switches the toggle and searches again for what is typed.
    let switch: Option<(Switch, &'static str, Rc<Cell<bool>>)> = toggle.map(|toggle| {
        let (on, state) = (toggle.on.clone(), state.clone());
        let switch: Switch = Rc::new(move |window, cx| {
            on.set(!on.get());
            state.update(cx, |list, cx| {
                let query = list.delegate().query.clone();
                list.set_query(&query, window, cx);
            });
        });
        (switch, toggle.label, toggle.on)
    });
    window.open_dialog(cx, move |dialog, _, cx| {
        let checkbox = switch.clone().map(|(switch, label, on)| {
            Checkbox::new("picker-toggle")
                .label(format!(
                    "{label} ({})",
                    crate::shortcuts::action_key(&ToggleIncluded, cx)
                ))
                .checked(on.get())
                .small()
                .on_click(move |_, window, cx| switch(window, cx))
        });
        let shortcut = switch.clone().map(|(switch, ..)| switch);
        dialog
            // The dialog has no padding, so the list runs edge to edge; the
            // title keeps its own.
            .title(
                h_flex()
                    .w_full()
                    .pl_4()
                    // Clear of the dialog's close button.
                    .pr_12()
                    .pt_3()
                    .pb_2()
                    .gap_3()
                    .child(title.clone())
                    .child(div().flex_1())
                    .children(checkbox),
            )
            .w(px(720.))
            .p_0()
            .child(
                v_flex()
                    .key_context(PICKER)
                    .when_some(shortcut, |this, switch| {
                        this.on_action(move |_: &ToggleIncluded, window, cx| switch(window, cx))
                    })
                    .when(switcher, |this| {
                        let (next, previous, released) =
                            (state.clone(), state.clone(), state.clone());
                        this.on_action(move |_: &SwitcherNext, window, cx| {
                            step(&next, 1, window, cx)
                        })
                        .on_action(move |_: &SwitcherPrevious, window, cx| {
                            step(&previous, -1, window, cx)
                        })
                        .on_modifiers_changed(move |event, window, cx| {
                            if !event.modifiers.control {
                                pick_now(&released, window, cx);
                            }
                        })
                    })
                    .h(px(440.))
                    .border_t_1()
                    .border_color(cx.theme().border)
                    .child(
                        List::new(&state)
                            .search_placeholder(placeholder)
                            .size_full(),
                    ),
            )
            .footer(div())
    });
    // After the dialog is open, as in `prompt`: closing the picker then puts the
    // focus back where it was, in the editor or the terminal, not nowhere.
    list.update(cx, |list, cx| list.focus(window, cx));
    if switcher {
        // Ctrl let go before the switcher was drawn: nothing was listening.
        window.on_next_frame(move |window, cx| {
            if !window.modifiers().control {
                pick_now(&list, window, cx);
            }
        });
    }
}

// ------------------------------------------------------------------ files

/// A path in the project as it is shown and matched: `/` between folders
/// on every system. Only a name that is not valid UTF-8 is copied.
pub fn shown_path(rel: &Path) -> std::borrow::Cow<'_, str> {
    let text = rel.to_string_lossy();
    if std::path::MAIN_SEPARATOR == '/' {
        text
    } else {
        text.replace(std::path::MAIN_SEPARATOR, "/").into()
    }
}

/// What is in `new` and not in `old`, and what is in `old` and not in
/// `new`: both lists sorted, as [`scan_files`] gives them.
pub fn added_and_removed<'a, T: Ord>(old: &'a [T], new: &'a [T]) -> (Vec<&'a T>, Vec<&'a T>) {
    let (mut added, mut removed) = (Vec::new(), Vec::new());
    let (mut i, mut j) = (0, 0);
    while i < old.len() || j < new.len() {
        match (old.get(i), new.get(j)) {
            (Some(a), Some(b)) if a == b => {
                i += 1;
                j += 1;
            }
            (Some(a), Some(b)) if a < b => {
                removed.push(a);
                i += 1;
            }
            (Some(_), Some(b)) | (None, Some(b)) => {
                added.push(b);
                j += 1;
            }
            (Some(a), None) => {
                removed.push(a);
                i += 1;
            }
            (None, None) => break,
        }
    }
    (added, removed)
}

/// A walk of the files in `scope`: without what `.gitignore` and the other
/// ignore files leave out, unless `include_ignored`, and only what `mask`
/// lets through. Never `.git`.
pub(crate) fn walker(scope: &Path, include_ignored: bool, mask: Option<&Mask>) -> ignore::Walk {
    walk_builder(scope, include_ignored, mask).build()
}

fn walk_builder(scope: &Path, include_ignored: bool, mask: Option<&Mask>) -> ignore::WalkBuilder {
    let mut builder = ignore::WalkBuilder::new(scope);
    builder
        .hidden(false)
        .filter_entry(|e| e.file_name() != ".git");
    if let Some(mask) = mask {
        builder.overrides(mask.clone());
    }
    if include_ignored {
        builder
            .ignore(false)
            .git_ignore(false)
            .git_global(false)
            .git_exclude(false)
            .parents(false);
    }
    builder
}

/// All files of the project, relative to the root and sorted, for Go to
/// File: those that the ignore files leave out too with `include_ignored`.
/// Paths as the system has them, so that any name opens again.
pub fn scan_files(root: &Path, include_ignored: bool) -> Vec<PathBuf> {
    use std::sync::atomic::{AtomicUsize, Ordering};
    const MOST: usize = 500_000;
    /// A thread's files, handed over when the thread is done.
    struct Batch<'a> {
        files: Vec<PathBuf>,
        all: &'a std::sync::Mutex<Vec<PathBuf>>,
    }
    impl Drop for Batch<'_> {
        fn drop(&mut self) {
            self.all.lock().unwrap().append(&mut self.files);
        }
    }
    let all = std::sync::Mutex::new(Vec::new());
    let count = AtomicUsize::new(0);
    walk_builder(root, include_ignored, None)
        .build_parallel()
        .run(|| {
            let (all, count) = (&all, &count);
            let mut batch = Batch {
                files: Vec::new(),
                all,
            };
            Box::new(move |entry| {
                let Ok(entry) = entry else {
                    return ignore::WalkState::Continue;
                };
                if entry.file_type().is_some_and(|t| t.is_file())
                    && let Ok(rel) = entry.path().strip_prefix(root)
                {
                    batch.files.push(rel.to_path_buf());
                    if count.fetch_add(1, Ordering::Relaxed) + 1 >= MOST {
                        return ignore::WalkState::Quit;
                    }
                }
                ignore::WalkState::Continue
            })
        });
    let mut files = all.into_inner().unwrap();
    files.sort_unstable();
    files.truncate(MOST);
    files
}

/// Fuzzy-matches `query` against paths, file names weighing more.
pub fn fuzzy_files(files: &[PathBuf], query: &str, limit: usize) -> Vec<(PathBuf, Vec<usize>)> {
    // "src/main.rs:42" goes to a line: match on the path part only.
    let (query, _, _) = split_location(query);
    if query.is_empty() {
        return Vec::new();
    }
    let mut matcher = Matcher::new(Config::DEFAULT.match_paths());
    let pattern = Pattern::parse(query, CaseMatching::Smart, Normalization::Smart);
    let name_pattern = Pattern::parse(query, CaseMatching::Smart, Normalization::Smart);
    let mut buf = Vec::new();
    let mut scored: Vec<(u32, usize, &PathBuf)> = Vec::new();
    for path in files {
        let shown = shown_path(path);
        let Some(score) = pattern.score(Utf32Str::new(&shown, &mut buf), &mut matcher) else {
            continue;
        };
        let name = file_name(path);
        let name_bonus = name_pattern
            .score(Utf32Str::new(&name, &mut buf), &mut matcher)
            .unwrap_or(0);
        // Shorter paths win ties: "main.rs" before "a/b/c/main.rs".
        let total = score + name_bonus * 2;
        let len = shown.len();
        scored.push((total.saturating_sub(len as u32 / 8), len, path));
    }
    scored.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
    scored.truncate(limit);
    let mut indices = Vec::new();
    scored
        .into_iter()
        .map(|(_, _, path)| {
            indices.clear();
            // Highlight within the file name, which is what the label shows.
            let name = file_name(path);
            name_pattern.indices(Utf32Str::new(&name, &mut buf), &mut matcher, &mut indices);
            let mut hl: Vec<usize> = indices.iter().map(|&i| i as usize).collect();
            hl.sort_unstable();
            hl.dedup();
            (path.clone(), hl)
        })
        .collect()
}

fn file_name(path: &Path) -> std::borrow::Cow<'_, str> {
    path.file_name()
        .map(|name| name.to_string_lossy())
        .unwrap_or_default()
}

/// "path:line:col" typed in Go to File: the path, and the line and column
/// at its end, if any. A colon elsewhere is part of the path (`C:\…`).
pub fn split_location(query: &str) -> (&str, Option<u32>, Option<u32>) {
    let query = query.trim().trim_end_matches(':');
    let number = |text: &str| -> Option<u32> {
        let text = text.trim();
        if text.is_empty() || !text.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        text.parse().ok()
    };
    let Some((rest, last)) = query.rsplit_once(':') else {
        return (query, None, None);
    };
    let Some(last) = number(last) else {
        return (query, None, None);
    };
    match rest.rsplit_once(':') {
        Some((path, line)) if let Some(line) = number(line) => {
            (path.trim(), Some(line), Some(last))
        }
        _ => (rest.trim(), Some(last), None),
    }
}

/// The line and column typed after the path in Go to File.
pub fn parse_line_suffix(query: &str) -> (Option<u32>, Option<u32>) {
    let (_, line, column) = split_location(query);
    (line, column)
}

pub fn file_item(
    root: &Path,
    rel: &Path,
    highlights: Vec<usize>,
    line: Option<u32>,
    column: Option<u32>,
) -> PickerItem {
    let dir = rel.parent().map(shown_path).unwrap_or_default();
    let path = root.join(rel);
    PickerItem {
        label: file_name(rel).into_owned().into(),
        detail: dir.into_owned().into(),
        highlights,
        pick: match line {
            Some(line) => Pick::Location {
                path,
                line: line.saturating_sub(1),
                column: column.unwrap_or(1).saturating_sub(1),
            },
            None => Pick::File(path),
        },
    }
}

// --------------------------------------------------------- find in files

#[derive(Clone, Copy, Debug, Default)]
pub struct FindOptions {
    pub regex: bool,
    pub case_sensitive: bool,
    pub whole_word: bool,
    /// Also in the files that `.gitignore` leaves out: `vendor`,
    /// `node_modules`, build output.
    pub include_ignored: bool,
}

pub fn build_regex(query: &str, options: FindOptions) -> Option<regex::Regex> {
    if query.is_empty() {
        return None;
    }
    let mut pattern = if options.regex {
        query.to_string()
    } else {
        regex::escape(query)
    };
    if options.whole_word {
        pattern = format!(r"\b(?:{pattern})\b");
    }
    // Smart case: an uppercase letter makes the search case-sensitive. A
    // flag in the pattern itself, so that `whole_file_twin` keeps it.
    let insensitive = !options.case_sensitive && !query.chars().any(char::is_uppercase);
    if insensitive {
        pattern = format!("(?i){pattern}");
    }
    regex::RegexBuilder::new(&pattern)
        .size_limit(1 << 22)
        .build()
        .ok()
}

/// `regex`, which Find in Files matches line by line, for a whole file at
/// once: `^` and `$` at each line's ends, CRLF ones too. Whatever a line
/// matches, the file does, so a file it does not match has no match and
/// is not split into lines at all. None for a pattern that would not hold
/// to that (`\A`, `\z`: a line's ends, not the file's).
fn whole_file_twin(regex: &regex::Regex) -> Option<regex::Regex> {
    let pattern = regex.as_str();
    if pattern.contains("\\A") || pattern.contains("\\z") {
        return None;
    }
    regex::RegexBuilder::new(pattern)
        .multi_line(true)
        .crlf(true)
        .size_limit(1 << 22)
        .build()
        .ok()
}

/// Ends a search when dropped: the task waiting for it was replaced by one
/// for a newer query, and what it would find is not wanted any more.
pub struct CancelOnDrop(pub std::sync::Arc<std::sync::atomic::AtomicBool>);

impl CancelOnDrop {
    pub fn new() -> (Self, std::sync::Arc<std::sync::atomic::AtomicBool>) {
        let flag = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        (Self(flag.clone()), flag)
    }
}

impl Drop for CancelOnDrop {
    fn drop(&mut self) {
        self.0.store(true, std::sync::atomic::Ordering::Relaxed);
    }
}

pub struct FindMatch {
    /// The file, as the system has its path.
    pub path: PathBuf,
    pub line: u32,
    pub column: u32,
    pub text: String,
    /// Char indices of the match in `text`.
    pub highlights: Vec<usize>,
}

/// Searches every non-ignored text file under `scope`, files in path
/// order, on as many threads as the walk takes. At most `limit` matches
/// (which ones, past it, depends on which files were read first). Stops,
/// with what it found so far, once `cancel` is set.
pub fn find_in_files(
    scope: &Path,
    regex: &regex::Regex,
    limit: usize,
    include_ignored: bool,
    mask: Option<&Mask>,
    cancel: &std::sync::atomic::AtomicBool,
) -> Vec<FindMatch> {
    use std::sync::atomic::{AtomicUsize, Ordering};
    let whole = whole_file_twin(regex);
    let found: std::sync::Mutex<Vec<FindMatch>> = Default::default();
    let count = AtomicUsize::new(0);
    let done = || cancel.load(Ordering::Relaxed) || count.load(Ordering::Relaxed) >= limit;
    walk_builder(scope, include_ignored, mask)
        .build_parallel()
        .run(|| {
            // Each thread's buffer, for every file it reads.
            let mut bytes = Vec::new();
            let (found, count, whole, done) = (&found, &count, &whole, &done);
            Box::new(move |entry| {
                if done() {
                    return ignore::WalkState::Quit;
                }
                let Ok(entry) = entry else {
                    return ignore::WalkState::Continue;
                };
                if !entry.file_type().is_some_and(|t| t.is_file()) {
                    return ignore::WalkState::Continue;
                }
                let budget = limit.saturating_sub(count.load(Ordering::Relaxed));
                let matches = matches_in_file(
                    entry.path(),
                    regex,
                    whole.as_ref(),
                    budget,
                    &mut bytes,
                    done,
                );
                if !matches.is_empty() {
                    count.fetch_add(matches.len(), Ordering::Relaxed);
                    found.lock().unwrap().extend(matches);
                }
                ignore::WalkState::Continue
            })
        });
    let mut found = found.into_inner().unwrap();
    found.sort_by(|a, b| a.path.cmp(&b.path).then(a.line.cmp(&b.line)));
    found.truncate(limit);
    found
}

/// The lines of the file at `path` that `regex` matches, at most `budget`.
/// `whole` tells first whether the file has any; `bytes` is the buffer to
/// read it in.
fn matches_in_file(
    path: &Path,
    regex: &regex::Regex,
    whole: Option<&regex::Regex>,
    budget: usize,
    bytes: &mut Vec<u8>,
    done: &dyn Fn() -> bool,
) -> Vec<FindMatch> {
    use std::io::Read as _;
    let mut out = Vec::new();
    if std::fs::metadata(path).map_or(true, |m| m.len() > 4 * 1024 * 1024) {
        return out;
    }
    bytes.clear();
    let read = std::fs::File::open(path).and_then(|mut file| file.read_to_end(bytes));
    if read.is_err() || bytes[..bytes.len().min(8192)].contains(&0) {
        return out;
    }
    // Most files have no match: told by one pass over the file, with no
    // copy of it. One that is not UTF-8 is read as it is shown.
    let text = match std::str::from_utf8(bytes) {
        Ok(text) => {
            if whole.is_some_and(|whole| !whole.is_match(text)) {
                return out;
            }
            std::borrow::Cow::Borrowed(text)
        }
        Err(_) => String::from_utf8_lossy(bytes),
    };
    for (line_ix, line) in text.lines().enumerate() {
        // A file with many matches stops too when the search does.
        if line_ix % 1024 == 1023 && done() {
            break;
        }
        let Some(m) = regex.find(line) else {
            continue;
        };
        let trimmed_start = line.len() - line.trim_start().len();
        let shown = line.trim();
        let shown: String = shown.chars().take(200).collect();
        let start_char = line[trimmed_start..m.start().max(trimmed_start)]
            .chars()
            .count();
        let len_chars = line[m.start()..m.end()].chars().count();
        out.push(FindMatch {
            path: path.to_path_buf(),
            line: line_ix as u32,
            column: line[..m.start()].chars().count() as u32,
            text: shown,
            highlights: (start_char..start_char + len_chars).collect(),
        });
        if out.len() >= budget {
            break;
        }
    }
    out
}

/// Which files a search looks in: gitignore-style globs.
pub type Mask = ignore::overrides::Override;

/// The file mask typed in the Search tool window: globs split by commas,
/// as in `.gitignore`. `*.php` takes those files only; `!tests/**` leaves
/// a folder out. None when empty.
pub fn parse_mask(root: &Path, mask: &str) -> Result<Option<Mask>, String> {
    let globs: Vec<&str> = mask
        .split(',')
        .map(str::trim)
        .filter(|glob| !glob.is_empty())
        .collect();
    if globs.is_empty() {
        return Ok(None);
    }
    let mut builder = ignore::overrides::OverrideBuilder::new(root);
    for glob in globs {
        builder
            .add(glob)
            .map_err(|err| format!("File mask: {err}"))?;
    }
    builder
        .build()
        .map(Some)
        .map_err(|err| format!("File mask: {err}"))
}

/// `text` with every match replaced, line by line as the search matches
/// (so `^` and `$` are a line's ends), and how many there were. Line ends,
/// CRLF too, stay. None when nothing matched.
pub fn replace_in_text(
    text: &str,
    regex: &regex::Regex,
    template: &str,
    expand: bool,
) -> Option<(String, usize)> {
    let mut out = String::with_capacity(text.len());
    let mut count = 0;
    for line in text.split_inclusive('\n') {
        let body = line
            .strip_suffix('\n')
            .map_or(line, |l| l.strip_suffix('\r').unwrap_or(l));
        let (replaced, n) = crate::editor::find::replace_all(body, regex, template, expand);
        count += n;
        out.push_str(&replaced);
        out.push_str(&line[body.len()..]);
    }
    (count > 0).then_some((out, count))
}

/// How many matches `text` has, counted as [`replace_in_text`] replaces
/// them: line by line, empty matches left out.
pub fn count_in_text(text: &str, regex: &regex::Regex) -> usize {
    text.split_inclusive('\n')
        .map(|line| {
            let body = line
                .strip_suffix('\n')
                .map_or(line, |l| l.strip_suffix('\r').unwrap_or(l));
            regex.find_iter(body).filter(|m| !m.is_empty()).count()
        })
        .sum()
}

/// A hash of a file's text, to tell whether it changed since it was read.
pub fn content_hash(text: &str) -> u64 {
    use std::hash::{Hash as _, Hasher as _};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    text.hash(&mut hasher);
    hasher.finish()
}

/// A file Replace in Files changes, how many matches it has, and the hash
/// of the text they were counted in: a file that changed since is left
/// alone, as what would change there was never shown.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReplaceTarget {
    pub path: PathBuf,
    pub rel: String,
    pub count: usize,
    pub hash: u64,
}

/// Files that Replace in Files leaves alone: larger than Local History
/// keeps, or not UTF-8 text.
pub const REPLACE_MAX: u64 = 2 * 1024 * 1024;
const REPLACE_FILES: usize = 5000;

/// The text of a closed file Replace in Files may change: not too large,
/// not binary, UTF-8. Err(true): it has text but cannot be changed;
/// Err(false): it is not looked in at all.
pub fn replaceable_text(bytes: Vec<u8>) -> Result<String, bool> {
    if bytes[..bytes.len().min(8192)].contains(&0) {
        return Err(false);
    }
    if bytes.len() as u64 > REPLACE_MAX {
        return Err(true);
    }
    String::from_utf8(bytes).map_err(|_| true)
}

/// Every file with matches that Replace in Files would change, and the
/// number of files with matches it cannot change (too large, not UTF-8).
/// A file open in a tab is counted in the tab's text, `open`, which may
/// have edits not saved yet: that is the text that will change.
pub fn replace_targets(
    root: &Path,
    regex: &regex::Regex,
    include_ignored: bool,
    mask: Option<&Mask>,
    open: &std::collections::HashMap<PathBuf, String>,
) -> (Vec<ReplaceTarget>, usize) {
    let (mut out, mut skipped) = (Vec::new(), 0);
    let whole = whole_file_twin(regex);
    // Counted only in a file the whole-file pass finds something in.
    let count = |text: &str| -> usize {
        if whole.as_ref().is_some_and(|whole| !whole.is_match(text)) {
            0
        } else {
            count_in_text(text, regex)
        }
    };
    for entry in walker(root, include_ignored, mask).flatten() {
        if !entry.file_type().is_some_and(|t| t.is_file()) {
            continue;
        }
        let rel =
            || shown_path(entry.path().strip_prefix(root).unwrap_or(entry.path())).into_owned();
        if let Some(text) = open.get(entry.path()) {
            let count = count(text);
            if count > 0 {
                out.push(ReplaceTarget {
                    path: entry.path().to_path_buf(),
                    rel: rel(),
                    count,
                    hash: content_hash(text),
                });
            }
        } else {
            let Ok(size) = entry.metadata().map(|m| m.len()) else {
                continue;
            };
            if size > 4 * 1024 * 1024 {
                continue;
            }
            let Ok(bytes) = std::fs::read(entry.path()) else {
                continue;
            };
            match replaceable_text(bytes) {
                Ok(text) => {
                    let count = count(&text);
                    if count > 0 {
                        out.push(ReplaceTarget {
                            path: entry.path().to_path_buf(),
                            rel: rel(),
                            count,
                            hash: content_hash(&text),
                        });
                    }
                }
                Err(true) => {
                    // Read again only to tell whether it has matches.
                    let bytes = std::fs::read(entry.path()).unwrap_or_default();
                    if count_in_text(&String::from_utf8_lossy(&bytes), regex) > 0 {
                        skipped += 1;
                    }
                }
                Err(false) => {}
            }
        }
        if out.len() >= REPLACE_FILES {
            break;
        }
    }
    out.sort_by(|a, b| a.rel.cmp(&b.rel));
    (out, skipped)
}

pub fn find_source(
    scope: PathBuf,
    options: FindOptions,
    include_ignored: Rc<Cell<bool>>,
) -> Source {
    Rc::new(move |query: String, cx: &mut App| {
        let scope = scope.clone();
        let include_ignored = include_ignored.get();
        let executor = cx.background_executor().clone();
        cx.background_spawn(async move {
            // Wait for typing to pause; a newer query drops this task.
            executor.timer(Duration::from_millis(150)).await;
            // "re:" searches with a regular expression, "w:" whole words.
            let mut options = options;
            let mut query = query.as_str();
            loop {
                if let Some(rest) = query.strip_prefix("re:") {
                    options.regex = true;
                    query = rest;
                } else if let Some(rest) = query.strip_prefix("w:") {
                    options.whole_word = true;
                    query = rest;
                } else {
                    break;
                }
            }
            let Some(regex) = build_regex(query, options) else {
                return Vec::new();
            };
            // The walk runs as a task of its own: when a newer query drops
            // this one, the guard stops the walk at its next file.
            let (_guard, cancel) = CancelOnDrop::new();
            let found = executor
                .spawn(async move {
                    find_in_files(&scope, &regex, 2000, include_ignored, None, &cancel)
                })
                .await;
            found
                .into_iter()
                .map(|m| {
                    let file = file_name(&m.path).into_owned();
                    PickerItem {
                        label: m.text.into(),
                        detail: format!("{file}:{}", m.line + 1).into(),
                        highlights: m.highlights,
                        pick: Pick::Location {
                            path: m.path,
                            line: m.line,
                            column: m.column,
                        },
                    }
                })
                .collect()
        })
    })
}

#[cfg(test)]
mod tests {
    #[test]
    fn ignored_files_only_when_asked_for() {
        use super::{FindOptions, build_regex, find_in_files, scan_files};
        let dir = std::env::temp_dir().join(format!("devixar-ignored-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("vendor/lib")).unwrap();
        std::fs::create_dir_all(dir.join("src")).unwrap();
        std::fs::write(dir.join(".ignore"), "vendor/\n").unwrap();
        std::fs::write(dir.join("src/app.php"), "<?php new Thing();\n").unwrap();
        std::fs::write(dir.join("vendor/lib/Thing.php"), "<?php class Thing {}\n").unwrap();
        // Paths as the system has them, shown with `/` everywhere.
        let slashes = |paths: Vec<std::path::PathBuf>| -> Vec<String> {
            paths
                .iter()
                .map(|p| super::shown_path(p).into_owned())
                .collect()
        };
        assert_eq!(slashes(scan_files(&dir, false)), [".ignore", "src/app.php"]);
        assert_eq!(
            slashes(scan_files(&dir, true)),
            [".ignore", "src/app.php", "vendor/lib/Thing.php"]
        );
        let regex = build_regex("Thing", FindOptions::default()).unwrap();
        let found = |include: bool| -> Vec<String> {
            find_in_files(&dir, &regex, 10, include, None, &Default::default())
                .into_iter()
                .map(|m| super::shown_path(m.path.strip_prefix(&dir).unwrap()).into_owned())
                .collect()
        };
        assert_eq!(found(false), ["src/app.php"]);
        let mut all = found(true);
        all.sort();
        assert_eq!(all, ["src/app.php", "vendor/lib/Thing.php"]);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn finds_in_files_in_order_and_stops_when_cancelled() {
        use super::{FindOptions, build_regex, find_in_files};
        let dir = std::env::temp_dir().join(format!("devixar-find-{}", std::process::id()));
        _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("b")).unwrap();
        // CRLF: `^` and `$` hold at each line's ends in the whole-file pass.
        std::fs::write(dir.join("b/crlf.txt"), "one\r\ntwo\r\n").unwrap();
        std::fs::write(dir.join("a.txt"), "two\nxtwo\ntwo").unwrap();
        let regex = build_regex(
            "^two$",
            FindOptions {
                regex: true,
                ..Default::default()
            },
        )
        .unwrap();
        let found: Vec<(String, u32)> =
            find_in_files(&dir, &regex, 10, false, None, &Default::default())
                .into_iter()
                .map(|m| {
                    let rel = m.path.strip_prefix(&dir).unwrap();
                    (super::shown_path(rel).into_owned(), m.line)
                })
                .collect();
        assert_eq!(
            found,
            [
                ("a.txt".to_string(), 0),
                ("a.txt".to_string(), 2),
                ("b/crlf.txt".to_string(), 1)
            ]
        );
        assert_eq!(
            find_in_files(&dir, &regex, 2, false, None, &Default::default()).len(),
            2
        );
        let cancelled = std::sync::atomic::AtomicBool::new(true);
        assert!(find_in_files(&dir, &regex, 10, false, None, &cancelled).is_empty());
        // `\A` is a line's start here, which the whole-file pass would not
        // see: no pass, and the lines are still found.
        let regex = build_regex(
            r"\Atwo",
            FindOptions {
                regex: true,
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(
            find_in_files(&dir, &regex, 10, false, None, &Default::default()).len(),
            3
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn replaces_line_by_line() {
        use super::{FindOptions, build_regex, replace_in_text};
        let literal = build_regex("cost", FindOptions::default()).unwrap();
        // A literal `$` stays a `$`; CRLF stays CRLF.
        assert_eq!(
            replace_in_text("cost\r\nno\r\ncost cost", &literal, "$price", false),
            Some(("$price\r\nno\r\n$price $price".to_string(), 3))
        );
        assert_eq!(replace_in_text("none here", &literal, "x", false), None);
        let regex = |q: &str| {
            build_regex(
                q,
                FindOptions {
                    regex: true,
                    ..Default::default()
                },
            )
            .unwrap()
        };
        // Groups, and `^` / `$` at each line's ends.
        assert_eq!(
            replace_in_text("a=1\nb=2\n", &regex(r"^(\w)=(\d)$"), "${2}=$1", true),
            Some(("1=a\n2=b\n".to_string(), 2))
        );

        // The list counts what Replace changes: empty matches never.
        for (text, query) in [
            ("a=1\r\nb=2\n", r"^(\w)=(\d)$"),
            ("aaa\n\nx", r"a*"),
            ("cost cost\ncost", r"cost"),
            ("", r"x"),
        ] {
            let regex = regex(query);
            let replaced = replace_in_text(text, &regex, "y", true).map_or(0, |(_, n)| n);
            assert_eq!(
                super::count_in_text(text, &regex),
                replaced,
                "{query} in {text:?}"
            );
        }
    }

    #[test]
    fn a_mask_picks_the_files() {
        use super::{FindOptions, build_regex, find_in_files, parse_mask, replace_targets};
        let dir = std::env::temp_dir().join(format!("devixar-mask-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("src")).unwrap();
        std::fs::create_dir_all(dir.join("tests")).unwrap();
        std::fs::write(dir.join("src/a.php"), "old old\n").unwrap();
        std::fs::write(dir.join("src/b.js"), "old\n").unwrap();
        std::fs::write(dir.join("tests/c.php"), "old\n").unwrap();
        std::fs::write(dir.join("latin1.php"), b"old \xe9\n").unwrap();
        let regex = build_regex("old", FindOptions::default()).unwrap();
        let mask = parse_mask(&dir, "*.php, !tests/**").unwrap();
        let mut found: Vec<String> =
            find_in_files(&dir, &regex, 10, false, mask.as_ref(), &Default::default())
                .into_iter()
                .map(|m| super::shown_path(m.path.strip_prefix(&dir).unwrap()).into_owned())
                .collect();
        found.sort();
        assert_eq!(found, ["latin1.php", "src/a.php"]);
        // The file that is not UTF-8 is found but not changed.
        let none = std::collections::HashMap::new();
        let (targets, skipped) = replace_targets(&dir, &regex, false, mask.as_ref(), &none);
        let targets: Vec<(String, usize)> = targets.into_iter().map(|t| (t.rel, t.count)).collect();
        assert_eq!(targets, [("src/a.php".to_string(), 2)]);
        assert_eq!(skipped, 1);
        // An open file is counted in its tab's text, saved or not.
        let open =
            std::collections::HashMap::from([(dir.join("src/a.php"), "old old old\n".to_string())]);
        let (targets, _) = replace_targets(&dir, &regex, false, mask.as_ref(), &open);
        assert_eq!(targets[0].count, 3);
        assert_eq!(targets[0].hash, super::content_hash("old old old\n"));
        assert!(parse_mask(&dir, " , ").unwrap().is_none());
        assert!(parse_mask(&dir, "src/{a").is_err());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn finds_what_was_added_and_removed() {
        use super::added_and_removed;
        let list =
            |names: &[&str]| -> Vec<String> { names.iter().map(|n| n.to_string()).collect() };
        // Sorted as the index is: by path, a folder's files together.
        let old = list(&["a.php", "b.php", "src/c.php", "src/d.php"]);
        let new = list(&["a.php", "a2.php", "src/c.php", "src/e.php", "z.php"]);
        let (added, removed) = added_and_removed(&old, &new);
        assert_eq!(added, ["a2.php", "src/e.php", "z.php"]);
        assert_eq!(removed, ["b.php", "src/d.php"]);
        assert_eq!(added_and_removed(&old, &old), (vec![], vec![]));
        assert_eq!(added_and_removed(&[], &old).0.len(), 4);
    }

    use super::{FindOptions, build_regex, fuzzy_files, parse_line_suffix, split_location};

    #[test]
    fn fuzzy_prefers_file_names() {
        let files: Vec<std::path::PathBuf> =
            ["src/main.rs", "src/terminal/mod.rs", "docs/maintenance.md"]
                .iter()
                .map(|p| std::path::Path::new(p).components().collect())
                .collect();
        let hits = fuzzy_files(&files, "main", 10);
        assert_eq!(hits[0].0, files[0]);
        assert_eq!(hits[0].1, vec![0, 1, 2, 3]);
        let item = super::file_item(std::path::Path::new("/p"), &files[1], vec![], None, None);
        assert_eq!(item.label.as_ref(), "mod.rs");
        assert_eq!(item.detail.as_ref(), "src/terminal");
        assert_eq!(fuzzy_files(&files, "main.rs:12", 10)[0].0, files[0]);
    }

    #[test]
    fn line_suffix() {
        assert_eq!(parse_line_suffix("main.rs:42"), (Some(42), None));
        assert_eq!(parse_line_suffix("main.rs:42:7"), (Some(42), Some(7)));
        assert_eq!(parse_line_suffix("main.rs"), (None, None));
        assert_eq!(split_location("main.rs:"), ("main.rs", None, None));
        // A colon in the path stays in it.
        assert_eq!(split_location("a:b.txt:3"), ("a:b.txt", Some(3), None));
        assert_eq!(
            split_location(r"C:\src\main.rs:4:2"),
            (r"C:\src\main.rs", Some(4), Some(2))
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_name_that_is_not_utf8_opens_again() {
        use std::os::unix::ffi::OsStrExt as _;
        let dir = std::env::temp_dir().join(format!("devixar-not-utf8-{}", std::process::id()));
        _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let name = std::ffi::OsStr::from_bytes(b"caf\xe9.txt");
        if std::fs::write(dir.join(name), "needle\n").is_err() {
            // A file system that takes UTF-8 names only.
            return;
        }
        let files = super::scan_files(&dir, false);
        assert_eq!(files, [std::path::PathBuf::from(name)]);
        let regex = build_regex("needle", FindOptions::default()).unwrap();
        let hits = super::find_in_files(&dir, &regex, 10, false, None, &Default::default());
        assert_eq!(hits[0].path, dir.join(name));
        _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn smart_case_regex() {
        let re = build_regex("foo", FindOptions::default()).unwrap();
        assert!(re.is_match("FOO"));
        let re = build_regex("Foo", FindOptions::default()).unwrap();
        assert!(!re.is_match("foo"));
        let re = build_regex("a.b", FindOptions::default()).unwrap();
        assert!(!re.is_match("axb"));
    }

    #[test]
    fn search_options() {
        let case = FindOptions {
            case_sensitive: true,
            ..Default::default()
        };
        assert!(!build_regex("foo", case).unwrap().is_match("FOO"));
        let word = FindOptions {
            whole_word: true,
            ..Default::default()
        };
        assert!(build_regex("id", word).unwrap().is_match("let id = 1"));
        assert!(!build_regex("id", word).unwrap().is_match("let idx = 1"));
        let regex = FindOptions {
            regex: true,
            ..Default::default()
        };
        assert!(
            build_regex(r"fn \w+\(", regex)
                .unwrap()
                .is_match("fn main()")
        );
        // Half-typed: no search rather than an error.
        assert!(build_regex("fn (", regex).is_none());
    }
}

/// Timings over a large tree: `DEVIXAR_BENCH_DIR=… cargo test --release
/// search_bench -- --ignored --nocapture`.
#[cfg(test)]
mod bench {
    #[test]
    #[ignore]
    fn search_bench() {
        let Some(dir) = std::env::var_os("DEVIXAR_BENCH_DIR") else {
            return;
        };
        let dir = std::path::PathBuf::from(dir);
        for (query, regex) in [
            ("zqxjkwv_not_there", false),
            ("unsafe", false),
            (r"fn \w+_bench\(", true),
        ] {
            let options = super::FindOptions {
                regex,
                ..Default::default()
            };
            let regex = super::build_regex(query, options).unwrap();
            let start = std::time::Instant::now();
            let found = super::find_in_files(&dir, &regex, 1001, false, None, &Default::default());
            println!(
                "{query:>22}: {:>5} hits in {:?}",
                found.len(),
                start.elapsed()
            );
        }
        let start = std::time::Instant::now();
        let files = super::scan_files(&dir, false);
        println!("scan_files: {} files in {:?}", files.len(), start.elapsed());
        for query in ["main", "src/lib", "zzqx"] {
            let start = std::time::Instant::now();
            let hits = super::fuzzy_files(&files, query, 100);
            println!("fuzzy {query:>8}: {} in {:?}", hits.len(), start.elapsed());
        }
    }
}
