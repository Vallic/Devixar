//! Find and Replace in a file, in a bar above its text: plain text, whole
//! words or a regular expression, as the Search tool window looks through
//! the project. What it looks for is plain functions over text; the bar is
//! the editor pane's.

use std::ops::Range;
use std::rc::Rc;
use std::time::Duration;

use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{
    Input, InputEvent, InputState, RangeDecoration, RangeDecorationStyle, Replace, Search,
};
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Selectable as _, Sizable as _, WindowExt as _, h_flex,
    v_flex,
};
use gpui_kit::*;
use regex::Regex;

use super::{CloseFind, EditorPane, FindNext, FindPrevious};
use crate::search::{FindOptions, build_regex};

pub const CONTEXT: &str = "FindBar";

/// The bar of the active tab.
pub struct FindBar {
    query: Entity<InputState>,
    replacement: Entity<InputState>,
    options: FindOptions,
    /// The row for replacing is shown.
    replace: bool,
    /// What the query finds in tab `tab`, as of its `version`.
    matches: Rc<Vec<Range<usize>>>,
    tab: u64,
    version: i32,
    /// The match the caret is at, marked stronger than the others.
    current: Option<usize>,
    /// There are more matches than are marked and counted.
    truncated: bool,
    /// The query is not a whole regular expression yet.
    invalid: bool,
    /// Where looking starts as the query is typed: the caret when the bar
    /// opened, then the match last gone to.
    anchor: usize,
    task: Task<()>,
    _subscriptions: Vec<Subscription>,
}

impl EditorPane {
    pub(super) fn on_find(&mut self, _: &Search, window: &mut Window, cx: &mut Context<Self>) {
        self.open_find(false, window, cx);
    }

    pub(super) fn on_replace(&mut self, _: &Replace, window: &mut Window, cx: &mut Context<Self>) {
        self.open_find(true, window, cx);
    }

    pub(super) fn on_find_next(
        &mut self,
        _: &FindNext,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.find_step(true, window, cx);
    }

    pub(super) fn on_find_previous(
        &mut self,
        _: &FindPrevious,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.find_step(false, window, cx);
    }

    pub(super) fn on_close_find(
        &mut self,
        _: &CloseFind,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.close_find(window, cx) {
            cx.propagate();
        }
    }

    /// Opens the bar for the active tab, with the selection as what to look
    /// for when it is part of one line, else what was looked for last.
    pub fn open_find(&mut self, replace: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tab) = self.tabs.get(self.active).filter(|tab| !tab.image_only) else {
            return;
        };
        let (seed, anchor) = {
            let state = tab.state.read(cx);
            let selected = state.selected_text().to_string();
            (
                (!selected.is_empty() && !selected.contains('\n')).then_some(selected),
                state.selected_range().start,
            )
        };
        if self.find.is_none() {
            let query = cx.new(|cx| InputState::new(window, cx).placeholder("Find"));
            let replacement = cx.new(|cx| InputState::new(window, cx).placeholder("Replace with"));
            let subscriptions = vec![
                cx.subscribe_in(&query, window, |this, _, event: &InputEvent, window, cx| {
                    match event {
                        InputEvent::Change => this.refresh_find(true, cx),
                        InputEvent::PressEnter { shift, .. } => this.find_step(!*shift, window, cx),
                        _ => {}
                    }
                }),
                cx.subscribe_in(
                    &replacement,
                    window,
                    |this, _, event: &InputEvent, window, cx| {
                        if let InputEvent::PressEnter { .. } = event {
                            this.replace_match(window, cx);
                        }
                    },
                ),
            ];
            let (last, options) = self.last_find.clone().unwrap_or_default();
            query.update(cx, |query, cx| query.set_value(last, window, cx));
            self.find = Some(FindBar {
                query,
                replacement,
                options,
                replace,
                matches: Rc::new(Vec::new()),
                tab: 0,
                version: 0,
                current: None,
                truncated: false,
                invalid: false,
                anchor,
                task: Task::ready(()),
                _subscriptions: subscriptions,
            });
        }
        let Some(bar) = self.find.as_mut() else {
            return;
        };
        bar.replace = replace;
        bar.anchor = anchor;
        bar.query.update(cx, |query, cx| {
            if let Some(seed) = seed {
                query.set_value(seed, window, cx);
            }
            query.focus(window, cx);
            query.select_all(window, cx);
        });
        self.refresh_find(false, cx);
        cx.notify();
    }

    /// Closes the bar and puts the cursor back in the text. False when it
    /// was not open.
    pub fn close_find(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(bar) = self.find.take() else {
            return false;
        };
        let query = bar.query.read(cx).value().to_string();
        if !query.is_empty() {
            self.last_find = Some((query, bar.options));
        }
        if let Some(tab) = self.tabs.iter().find(|tab| tab.id == bar.tab) {
            tab.find_marks.clear(cx);
        }
        if let Some(tab) = self.tabs.get(self.active) {
            tab.state.focus_handle(cx).focus(window, cx);
        }
        cx.notify();
        true
    }

    /// Looks for the bar's query in the active tab again, after a pause:
    /// the query, an option, the text or the tab changed. `jump` goes to
    /// the first match from where looking started.
    pub(super) fn refresh_find(&mut self, jump: bool, cx: &mut Context<Self>) {
        let Some(bar) = self.find.as_mut() else {
            return;
        };
        let Some(tab) = self.tabs.get(self.active) else {
            return;
        };
        let query = bar.query.read(cx).value().to_string();
        let options = bar.options;
        let (id, version) = (tab.id, tab.version);
        let text = tab.state.read(cx).text().clone();
        bar.task = cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(120))
                .await;
            let found = cx
                .background_spawn(async move { look_for(&text.to_string(), &query, options) })
                .await;
            _ = this.update(cx, |this, cx| {
                this.set_matches(id, version, found, jump, cx)
            });
        });
    }

    fn set_matches(
        &mut self,
        id: u64,
        version: i32,
        found: Found,
        jump: bool,
        cx: &mut Context<Self>,
    ) {
        let Some(bar) = self.find.as_mut() else {
            return;
        };
        let Some(tab) = self
            .tabs
            .get(self.active)
            .filter(|tab| tab.id == id && tab.version == version)
        else {
            return;
        };
        let previous = std::mem::replace(&mut bar.tab, id);
        bar.version = version;
        bar.matches = Rc::new(found.matches);
        bar.truncated = found.truncated;
        bar.invalid = found.invalid;
        let target = jump
            .then(|| {
                bar.matches
                    .iter()
                    .find(|range| range.start >= bar.anchor)
                    .or(bar.matches.first())
                    .cloned()
            })
            .flatten();
        if let Some(range) = target {
            tab.state
                .update(cx, |state, cx| state.set_selected_range(range, cx));
        }
        self.mark_matches(cx);
        if previous != id
            && let Some(other) = self.tabs.iter().find(|tab| tab.id == previous)
        {
            other.find_marks.clear(cx);
        }
        cx.notify();
    }

    /// Marks the bar's matches in the text of its tab, the one at the caret
    /// stronger.
    fn mark_matches(&mut self, cx: &mut Context<Self>) {
        let Some(bar) = self.find.as_mut() else {
            return;
        };
        let Some(tab) = self.tabs.iter().find(|tab| tab.id == bar.tab) else {
            return;
        };
        let selection = tab.state.read(cx).selected_range();
        bar.current = current(&bar.matches, &selection);
        let color = cx.theme().yellow;
        let marks = bar
            .matches
            .iter()
            .enumerate()
            .map(|(ix, range)| {
                let strength = if bar.current == Some(ix) { 0.7 } else { 0.3 };
                RangeDecoration::new(range.clone())
                    .with_style(RangeDecorationStyle::Fill)
                    .with_color(color.opacity(strength))
            })
            .collect();
        tab.find_marks.set(marks, cx);
    }

    /// The caret of tab `id` moved: another match may be the one it is at.
    pub(super) fn find_caret_moved(&mut self, id: u64, cx: &mut Context<Self>) {
        let Some(bar) = self.find.as_ref().filter(|bar| bar.tab == id) else {
            return;
        };
        let Some(tab) = self.tabs.iter().find(|tab| tab.id == id) else {
            return;
        };
        let selection = tab.state.read(cx).selected_range();
        if current(&bar.matches, &selection) != bar.current {
            self.mark_matches(cx);
        }
    }

    /// F3 and Shift+F3, Enter in the bar: to the next match or the one
    /// before. With the bar closed it looks for the selection, what was
    /// looked for last, or the word at the caret.
    pub fn find_step(&mut self, forward: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tab) = self.tabs.get(self.active).filter(|tab| !tab.image_only) else {
            return;
        };
        let (text, selection) = {
            let state = tab.state.read(cx);
            (state.value().to_string(), state.selected_range())
        };
        let (query, options) = match &self.find {
            Some(bar) => (bar.query.read(cx).value().to_string(), bar.options),
            None => {
                let last = self.last_find.as_ref();
                let Some(query) =
                    quick_query(&text, &selection, last.map(|(query, _)| query.as_str()))
                else {
                    return;
                };
                // The options looked with last belong to that query only.
                let options = last
                    .filter(|(last, _)| *last == query)
                    .map(|(_, options)| *options)
                    .unwrap_or_default();
                self.last_find = Some((query.clone(), options));
                (query, options)
            }
        };
        // Fresh matches, not the bar's: those wait for typing to pause.
        let mut found = look_for(&text, &query, options);
        // Past the marked ones, the next match is still one to go to.
        if found.truncated
            && let Some(regex) = build_regex(&query, options)
        {
            found.matches = find_all(&text, &regex, usize::MAX);
        }
        let Some(ix) = step(&found.matches, &selection, forward) else {
            if !query.is_empty() && !found.invalid {
                window.push_notification(format!("No match for “{query}” in this file."), cx);
            }
            return;
        };
        let range = found.matches[ix].clone();
        if let Some(bar) = self.find.as_mut() {
            bar.anchor = range.start;
        }
        tab.state
            .update(cx, |state, cx| state.set_selected_range(range, cx));
        cx.notify();
    }

    /// Replaces the match that is selected and goes to the next one; with
    /// no match selected it goes to the next one first.
    fn replace_match(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(bar) = self.find.as_ref() else {
            return;
        };
        let Some(tab) = self.tabs.get(self.active).filter(|tab| !tab.read_only) else {
            return;
        };
        let query = bar.query.read(cx).value().to_string();
        let template = bar.replacement.read(cx).value().to_string();
        let options = bar.options;
        let Some(regex) = build_regex(&query, options) else {
            return;
        };
        let replaced = tab.state.update(cx, |state, cx| {
            let selection = state.selected_range();
            let selected = state.selected_text().to_string();
            if !is_match(state.value().as_ref(), &regex, &selection) {
                return false;
            }
            let new = replacement(&regex, &selected, &template, options.regex);
            let end = selection.start + new.len();
            state.replace(new, window, cx);
            state.set_selected_range(end..end, cx);
            true
        });
        if replaced {
            // The text changed under the bar's matches.
            self.refresh_find(false, cx);
        }
        self.find_step(true, window, cx);
    }

    /// Replaces every match in the file, as one step to undo.
    fn replace_matches(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(bar) = self.find.as_ref() else {
            return;
        };
        let Some(tab) = self.tabs.get(self.active).filter(|tab| !tab.read_only) else {
            return;
        };
        let query = bar.query.read(cx).value().to_string();
        let template = bar.replacement.read(cx).value().to_string();
        let options = bar.options;
        let Some(regex) = build_regex(&query, options) else {
            return;
        };
        let (text, count) = replace_all(&tab.text(cx), &regex, &template, options.regex);
        if count == 0 {
            window.push_notification(format!("No match for “{query}” in this file."), cx);
            return;
        }
        self.replace_all(self.active, &text, false, window, cx);
        window.push_notification(
            format!(
                "Replaced {count} {}.",
                if count == 1 { "match" } else { "matches" }
            ),
            cx,
        );
    }

    /// The bar, when it is open for the tab shown.
    pub(super) fn render_find_bar(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let bar = self.find.as_ref()?;
        let tab = self.tabs.get(self.active)?;
        let theme = cx.theme();
        let options = bar.options;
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
                    if let Some(bar) = this.find.as_mut() {
                        set(&mut bar.options, !on);
                    }
                    this.refresh_find(true, cx);
                    cx.notify();
                }))
        };
        let fresh = bar.tab == tab.id && bar.version == tab.version;
        let empty = bar.query.read(cx).value().is_empty();
        let (count, missing) = if empty {
            (String::new(), false)
        } else if bar.invalid {
            ("Not a regular expression yet".to_string(), true)
        } else if !fresh {
            ("…".to_string(), false)
        } else if bar.matches.is_empty() {
            ("No matches".to_string(), true)
        } else {
            let total = format!(
                "{}{}",
                bar.matches.len(),
                if bar.truncated { "+" } else { "" }
            );
            let selection = tab.state.read(cx).selected_range();
            match current(&bar.matches, &selection) {
                Some(ix) => (format!("{} of {total}", ix + 1), false),
                None => (total, false),
            }
        };
        let previous_tip = crate::shortcuts::hint("Previous match", "find-previous", cx);
        let next_tip = crate::shortcuts::hint("Next match", "find-next", cx);
        let step = |id: &'static str, icon: IconName, tooltip: String, forward: bool| {
            Button::new(id)
                .icon(icon)
                .ghost()
                .xsmall()
                .tooltip(tooltip)
                .on_click(
                    cx.listener(move |this, _, window, cx| this.find_step(forward, window, cx)),
                )
        };
        let read_only = tab.read_only;
        let row = h_flex()
            .gap_1()
            .child(div().w(px(300.)).child(Input::new(&bar.query).small()))
            .child(toggle(
                "find-case",
                "Aa",
                "Match case (otherwise a capital letter turns it on)",
                options.case_sensitive,
                |o, v| o.case_sensitive = v,
            ))
            .child(toggle(
                "find-word",
                "W",
                "Whole words",
                options.whole_word,
                |o, v| o.whole_word = v,
            ))
            .child(toggle(
                "find-regex",
                ".*",
                "Regular expression",
                options.regex,
                |o, v| o.regex = v,
            ))
            .child(step(
                "find-previous",
                IconName::ArrowUp,
                previous_tip,
                false,
            ))
            .child(step("find-next", IconName::ArrowDown, next_tip, true))
            .child(
                div()
                    .px_1()
                    .text_xs()
                    .text_color(if missing {
                        theme.danger
                    } else {
                        theme.muted_foreground
                    })
                    .child(count),
            )
            .child(div().flex_1())
            .child(
                Button::new("find-replace-toggle")
                    .icon(IconName::Replace)
                    .ghost()
                    .xsmall()
                    .selected(bar.replace)
                    .tooltip(crate::shortcuts::hint("Replace", "replace", cx))
                    .on_click(cx.listener(|this, _, _, cx| {
                        if let Some(bar) = this.find.as_mut() {
                            bar.replace = !bar.replace;
                        }
                        cx.notify();
                    })),
            )
            .child(
                Button::new("find-close")
                    .icon(gpui_kit::component::IconName::Close)
                    .ghost()
                    .xsmall()
                    .tooltip("Close (Esc)")
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.close_find(window, cx);
                    })),
            );
        let replace_row = bar.replace.then(|| {
            h_flex()
                .gap_1()
                .child(
                    div()
                        .w(px(300.))
                        .child(Input::new(&bar.replacement).small()),
                )
                .child(
                    Button::new("find-replace-one")
                        .label("Replace")
                        .xsmall()
                        .disabled(read_only)
                        .tooltip("Replace this match and go to the next (Enter)")
                        .on_click(
                            cx.listener(|this, _, window, cx| this.replace_match(window, cx)),
                        ),
                )
                .child(
                    Button::new("find-replace-all")
                        .label("Replace All")
                        .xsmall()
                        .disabled(read_only)
                        .on_click(
                            cx.listener(|this, _, window, cx| this.replace_matches(window, cx)),
                        ),
                )
        });
        Some(
            v_flex()
                .key_context(CONTEXT)
                .w_full()
                .px_2()
                .py_1()
                .gap_1()
                .border_b_1()
                .border_color(theme.border)
                .bg(theme.tab_bar)
                .child(row)
                .children(replace_row)
                .into_any_element(),
        )
    }
}

/// What a query finds in a text.
struct Found {
    matches: Vec<Range<usize>>,
    truncated: bool,
    invalid: bool,
}

fn look_for(text: &str, query: &str, options: FindOptions) -> Found {
    let Some(regex) = build_regex(query, options) else {
        return Found {
            matches: Vec::new(),
            truncated: false,
            invalid: !query.is_empty(),
        };
    };
    let mut matches = find_all(text, &regex, MATCH_LIMIT + 1);
    let truncated = matches.len() > MATCH_LIMIT;
    matches.truncate(MATCH_LIMIT);
    Found {
        matches,
        truncated,
        invalid: false,
    }
}

/// No more matches than this are marked in the text or counted.
pub const MATCH_LIMIT: usize = 5000;

/// Where `regex` matches in `text`, the first `limit` places. A match of no
/// characters (`a*` between letters) is not one.
pub fn find_all(text: &str, regex: &Regex, limit: usize) -> Vec<Range<usize>> {
    regex
        .find_iter(text)
        .filter(|found| !found.is_empty())
        .map(|found| found.range())
        .take(limit)
        .collect()
}

/// Whether `range` of `text` is a match: the query, looking from where it
/// starts in the file, matches all of it. Whole words and `^` see the text
/// around it, which a check of the selected text alone would not.
pub fn is_match(text: &str, regex: &Regex, range: &Range<usize>) -> bool {
    !range.is_empty()
        && text.is_char_boundary(range.start)
        && regex
            .find_at(text, range.start)
            .is_some_and(|found| found.range() == *range)
}

/// The match to go to from `selection`: the next one after it, or the one
/// before it, around the ends of the file. A match that is the selection
/// itself is the one being left.
pub fn step(matches: &[Range<usize>], selection: &Range<usize>, forward: bool) -> Option<usize> {
    if matches.is_empty() {
        return None;
    }
    let found = if forward {
        let from = if selection.is_empty() || matches.contains(selection) {
            selection.end
        } else {
            selection.start
        };
        matches
            .iter()
            .position(|range| range.start >= from && *range != *selection)
            .unwrap_or(0)
    } else {
        matches
            .iter()
            .rposition(|range| range.end <= selection.start && *range != *selection)
            .unwrap_or(matches.len() - 1)
    };
    Some(found)
}

/// The match the caret is in or at, for the "3 of 17" count.
pub fn current(matches: &[Range<usize>], selection: &Range<usize>) -> Option<usize> {
    let exact = matches.iter().position(|range| range == selection);
    if exact.is_some() || !selection.is_empty() {
        return exact;
    }
    matches
        .iter()
        .position(|range| range.start <= selection.start && selection.start <= range.end)
}

/// What replaces `matched`. With a regular expression, `$1` and `${name}` in
/// `template` are the groups it caught; otherwise the template as written.
pub fn replacement(regex: &Regex, matched: &str, template: &str, expand: bool) -> String {
    if !expand {
        return template.to_string();
    }
    match regex.captures(matched) {
        Some(captures) => {
            let mut out = String::new();
            captures.expand(template, &mut out);
            out
        }
        None => template.to_string(),
    }
}

/// `text` with every match replaced, and how many there were.
pub fn replace_all(text: &str, regex: &Regex, template: &str, expand: bool) -> (String, usize) {
    let mut out = String::with_capacity(text.len());
    let mut last = 0;
    let mut count = 0;
    for captures in regex.captures_iter(text) {
        let found = captures.get(0).expect("group 0 is the match");
        if found.is_empty() {
            continue;
        }
        out.push_str(&text[last..found.start()]);
        if expand {
            captures.expand(template, &mut out);
        } else {
            out.push_str(template);
        }
        last = found.end();
        count += 1;
    }
    out.push_str(&text[last..]);
    (out, count)
}

/// What F3 looks for when the bar is closed: the selection when it is part
/// of one line, else what was looked for last, else the word at the caret.
pub fn quick_query(text: &str, selection: &Range<usize>, last: Option<&str>) -> Option<String> {
    let selected = &text[selection.clone()];
    if !selected.is_empty() && !selected.contains('\n') {
        return Some(selected.to_string());
    }
    if let Some(last) = last.filter(|last| !last.is_empty()) {
        return Some(last.to_string());
    }
    super::scan::word_at(text, selection.start).map(|word| text[word].to_string())
}

#[cfg(test)]
// Lists of one range are what these functions take.
#[allow(clippy::single_range_in_vec_init)]
mod tests {
    use super::{
        MATCH_LIMIT, current, find_all, is_match, quick_query, replace_all, replacement, step,
    };
    use crate::search::{FindOptions, build_regex};

    fn regex(query: &str, is_regex: bool) -> regex::Regex {
        build_regex(
            query,
            FindOptions {
                regex: is_regex,
                ..Default::default()
            },
        )
        .unwrap()
    }

    #[test]
    fn finds_every_match_up_to_the_limit() {
        let text = "one two one\nONE";
        assert_eq!(
            find_all(text, &regex("one", false), 10),
            vec![0..3, 8..11, 12..15]
        );
        assert_eq!(find_all(text, &regex("one", false), 2).len(), 2);
        // A capital letter in the query makes it exact.
        assert_eq!(find_all(text, &regex("ONE", false), 10), vec![12..15]);
        // Matches of no characters are skipped, not looped on.
        assert_eq!(find_all("baab", &regex("a*", true), 10), vec![1..3]);
        // Characters of several bytes.
        assert_eq!(
            find_all("čaj čaj", &regex("čaj", false), 10),
            vec![0..4, 5..9]
        );
    }

    #[test]
    fn a_selection_is_a_match_only_in_its_place() {
        let words = FindOptions {
            whole_word: true,
            ..FindOptions::default()
        };
        let regex = build_regex("foo", words).unwrap();
        let text = "foobar foo";
        assert!(!is_match(text, &regex, &(0..3)), "foo in foobar");
        assert!(is_match(text, &regex, &(7..10)));
        assert!(!is_match(text, &regex, &(7..7)));
        // Past the matches the bar marks, Find Next still has them all.
        let many = "x ".repeat(MATCH_LIMIT + 10);
        let regex = build_regex("x", FindOptions::default()).unwrap();
        let all = find_all(&many, &regex, usize::MAX);
        let from = all[MATCH_LIMIT + 2].clone();
        assert_eq!(step(&all, &from, true), Some(MATCH_LIMIT + 3));
    }

    #[test]
    fn steps_through_matches_around_the_ends() {
        let matches = vec![2..4, 10..12, 20..22];
        // From a caret: the next at or after it, the one before it.
        assert_eq!(step(&matches, &(5..5), true), Some(1));
        assert_eq!(step(&matches, &(10..10), true), Some(1));
        assert_eq!(step(&matches, &(5..5), false), Some(0));
        // From a match that is selected: on to the next, back to the one before.
        assert_eq!(step(&matches, &(10..12), true), Some(2));
        assert_eq!(step(&matches, &(10..12), false), Some(0));
        // Around the ends.
        assert_eq!(step(&matches, &(20..22), true), Some(0));
        assert_eq!(step(&matches, &(2..4), false), Some(2));
        assert_eq!(step(&matches, &(30..30), true), Some(0));
        assert_eq!(step(&matches, &(0..0), false), Some(2));
        // A selection that is no match: the first match in or after it.
        assert_eq!(step(&matches, &(9..15), true), Some(1));
        // One match, selected: it stays.
        assert_eq!(step(&[2..4], &(2..4), true), Some(0));
        assert_eq!(step(&[], &(0..0), true), None);
    }

    #[test]
    fn counts_the_match_at_the_caret() {
        let matches = vec![2..4, 10..12];
        assert_eq!(current(&matches, &(10..12)), Some(1));
        assert_eq!(current(&matches, &(3..3)), Some(0));
        assert_eq!(current(&matches, &(12..12)), Some(1));
        assert_eq!(current(&matches, &(6..6)), None);
        assert_eq!(current(&matches, &(9..13)), None);
    }

    #[test]
    fn replaces_with_groups_only_for_regular_expressions() {
        let re = regex(r"(\w+)@(\w+)", true);
        assert_eq!(replacement(&re, "me@host", "$2:$1", true), "host:me");
        assert_eq!(replacement(&re, "me@host", "${2}_x", true), "host_x");
        // Not a regular expression: a dollar is a dollar.
        let literal = regex("price", false);
        assert_eq!(replacement(&literal, "price", "$1.50", false), "$1.50");

        let (text, count) = replace_all("a@b, c@d", &re, "$2@$1", true);
        assert_eq!((text.as_str(), count), ("b@a, d@c", 2));
        let (text, count) = replace_all("price price", &literal, "$1", false);
        assert_eq!((text.as_str(), count), ("$1 $1", 2));
        let (text, count) = replace_all("abc", &regex("x", false), "y", false);
        assert_eq!((text.as_str(), count), ("abc", 0));
        // Matches of no characters are left alone.
        let (text, count) = replace_all("baab", &regex("a*", true), "-", true);
        assert_eq!((text.as_str(), count), ("b-b", 1));
    }

    #[test]
    fn f3_looks_for_the_selection_the_last_query_or_the_word() {
        let text = "let foo = bar;\nnext";
        assert_eq!(
            quick_query(text, &(4..7), Some("x")).as_deref(),
            Some("foo")
        );
        // A selection over two lines is not a query.
        assert_eq!(
            quick_query(text, &(10..16), Some("x")).as_deref(),
            Some("x")
        );
        assert_eq!(quick_query(text, &(5..5), Some("x")).as_deref(), Some("x"));
        assert_eq!(quick_query(text, &(5..5), None).as_deref(), Some("foo"));
        assert_eq!(quick_query(text, &(5..5), Some("")).as_deref(), Some("foo"));
        assert_eq!(quick_query(text, &(8..8), None), None);
    }
}
