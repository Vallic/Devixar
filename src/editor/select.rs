//! Selecting by meaning: the next place the selected text is written, as one
//! more selection to type in, and the piece of syntax around the selection.

use std::ops::Range;

use gpui_kit::component::WindowExt as _;
use gpui_kit::*;

use super::scan;
use super::{
    EditorPane, ExpandSelection, SelectAllOccurrences, SelectNextOccurrence, ShrinkSelection,
    UnselectOccurrence,
};

/// Above this size these commands do nothing: each copies the text.
const TEXT_LIMIT: usize = 4 * 1024 * 1024;
/// Larger files are not parsed for Expand Selection: it goes by word, line
/// and file then.
const PARSE_LIMIT: usize = 512 * 1024;
/// No more selections than this are made at once.
const SELECT_LIMIT: usize = 2000;

/// The places selected so far by Select Next Occurrence, the first one
/// being the selection the editor calls its own.
pub struct Occurrences {
    version: i32,
    needle: String,
    whole_word: bool,
    ranges: Vec<Range<usize>>,
}

/// The selections Expand Selection went through, to shrink back by.
pub struct ExpandStack {
    tab: u64,
    version: i32,
    tree: Option<tree_sitter::Tree>,
    stack: Vec<Range<usize>>,
}

/// The next of `all` to select after the last of `taken`, around the end
/// of the file: one that is not selected and does not touch a selected one
/// (touching selections would become one).
pub fn next_occurrence(all: &[Range<usize>], taken: &[Range<usize>]) -> Option<Range<usize>> {
    let from = taken.last().map_or(0, |last| last.end);
    let free = |range: &&Range<usize>| {
        !taken
            .iter()
            .any(|taken| range.start <= taken.end && taken.start <= range.end)
    };
    all.iter()
        .filter(|range| range.start >= from)
        .find(free)
        .or_else(|| all.iter().find(free))
        .cloned()
}

/// What to select around `selection`: the word at the caret, then each
/// piece of syntax that holds the selection, smallest first. Without a
/// syntax tree: the word, its line, the file. `None` when all is selected.
pub fn expand_range(
    root: Option<tree_sitter::Node>,
    text: &str,
    selection: &Range<usize>,
) -> Option<Range<usize>> {
    if selection.is_empty()
        && let Some(word) = scan::word_at(text, selection.start)
    {
        return Some(word);
    }
    if let Some(root) = root {
        let mut node = root.descendant_for_byte_range(selection.start, selection.end);
        while let Some(current) = node {
            let range = current.byte_range();
            if range.start <= selection.start
                && selection.end <= range.end
                && range != *selection
                && !range.is_empty()
            {
                return Some(range);
            }
            node = current.parent();
        }
    }
    // The line, without the spaces it is indented with, then all of it.
    let start = text[..selection.start].rfind('\n').map_or(0, |i| i + 1);
    let end = text[selection.end..]
        .find('\n')
        .map_or(text.len(), |i| selection.end + i);
    let indent = text[start..end].len() - text[start..end].trim_start().len();
    [start + indent..end, start..end, 0..text.len()]
        .into_iter()
        .find(|range| {
            range.start <= selection.start && selection.end <= range.end && range != selection
        })
}

impl EditorPane {
    /// Alt+J: the word at the caret, then one more place it is written at
    /// each press, every one a selection of its own.
    pub(super) fn on_select_next_occurrence(
        &mut self,
        _: &SelectNextOccurrence,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(tab) = self.tabs.get_mut(self.active).filter(|tab| !tab.image_only) else {
            return;
        };
        let version = tab.version;
        let (text, selected) = {
            let state = tab.state.read(cx);
            if state.text().len() > TEXT_LIMIT {
                return;
            }
            (state.value(), state.selected_range())
        };
        let session = tab.occurrences.take().filter(|session| {
            session.version == version && session.ranges.first() == Some(&selected)
        });
        let mut session = match session {
            Some(session) => session,
            None if selected.is_empty() => {
                let Some(word) = scan::word_at(&text, selected.start) else {
                    return;
                };
                tab.state
                    .update(cx, |state, cx| state.set_selected_range(word.clone(), cx));
                tab.occurrences = Some(Occurrences {
                    version,
                    needle: text[word.clone()].to_string(),
                    whole_word: true,
                    ranges: vec![word],
                });
                return;
            }
            None => Occurrences {
                version,
                needle: text[selected.clone()].to_string(),
                whole_word: false,
                ranges: vec![selected],
            },
        };
        let all = scan::occurrences(&text, &session.needle, session.whole_word, 5000);
        match next_occurrence(&all, &session.ranges) {
            Some(next) => {
                tab.state
                    .update(cx, |state, cx| state.add_selection(next.clone(), cx));
                session.ranges.push(next);
                tab.multi = true;
            }
            None => window.push_notification("No other place it is written.", cx),
        }
        tab.occurrences = Some(session);
    }

    /// Alt+Shift+J: takes the selection added last away again.
    pub(super) fn on_unselect_occurrence(
        &mut self,
        _: &UnselectOccurrence,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(tab) = self.tabs.get_mut(self.active) else {
            return;
        };
        let version = tab.version;
        let selected = tab.state.read(cx).selected_range();
        let Some(session) = tab.occurrences.as_mut().filter(|session| {
            session.version == version
                && session.ranges.first() == Some(&selected)
                && session.ranges.len() > 1
        }) else {
            return;
        };
        session.ranges.pop();
        let ranges = session.ranges.clone();
        tab.multi = ranges.len() > 1;
        // The editor has no way to take one selection away: make the rest again.
        tab.state.update(cx, |state, cx| {
            state.set_selected_range(ranges[0].clone(), cx);
            for range in &ranges[1..] {
                state.add_selection(range.clone(), cx);
            }
        });
    }

    /// Ctrl+Alt+Shift+J: every place the selected text, or the word at the
    /// caret, is written.
    pub(super) fn on_select_all_occurrences(
        &mut self,
        _: &SelectAllOccurrences,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(tab) = self.tabs.get_mut(self.active).filter(|tab| !tab.image_only) else {
            return;
        };
        let version = tab.version;
        let (text, selected) = {
            let state = tab.state.read(cx);
            if state.text().len() > TEXT_LIMIT {
                return;
            }
            (state.value(), state.selected_range())
        };
        let (needle, whole_word, current) = if selected.is_empty() {
            let Some(word) = scan::word_at(&text, selected.start) else {
                return;
            };
            (text[word.clone()].to_string(), true, word)
        } else {
            // A word selected by Select Next Occurrence stays a whole word.
            let whole_word = tab.occurrences.as_ref().is_some_and(|session| {
                session.version == version
                    && session.whole_word
                    && session.ranges.first() == Some(&selected)
            });
            (text[selected.clone()].to_string(), whole_word, selected)
        };
        let all = scan::occurrences(&text, &needle, whole_word, SELECT_LIMIT + 1);
        if all.len() > SELECT_LIMIT {
            window.push_notification(
                format!("Selected the first {SELECT_LIMIT} places; there are more."),
                cx,
            );
        }
        // The current one first, then the others in their order, none
        // overlapping it or each other.
        let mut ranges = vec![current.clone()];
        let mut end = 0;
        for range in all.into_iter().take(SELECT_LIMIT) {
            let on_current = range.start < current.end && current.start < range.end;
            if on_current || range.start < end {
                continue;
            }
            end = range.end;
            ranges.push(range);
        }
        tab.state.update(cx, |state, cx| {
            // Every selection added scrolls to it: stay where the view was.
            let scroll = state.scroll_offset();
            state.set_selected_range(ranges[0].clone(), cx);
            for range in &ranges[1..] {
                state.add_selection(range.clone(), cx);
            }
            state.set_scroll_offset(scroll, cx);
        });
        tab.multi = ranges.len() > 1;
        tab.occurrences = Some(Occurrences {
            version,
            needle,
            whole_word,
            ranges,
        });
    }

    pub(super) fn on_expand_selection(
        &mut self,
        _: &ExpandSelection,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.resize_selection(true, cx);
    }

    pub(super) fn on_shrink_selection(
        &mut self,
        _: &ShrinkSelection,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.resize_selection(false, cx);
    }

    /// Expand Selection selects the word, then what holds it in the code:
    /// the call, the statement, the block, the function. Shrink goes back.
    fn resize_selection(&mut self, grow: bool, cx: &mut Context<Self>) {
        let Some(tab) = self.tabs.get(self.active).filter(|tab| !tab.image_only) else {
            return;
        };
        let (id, version) = (tab.id, tab.version);
        let selected = tab.state.read(cx).selected_range();
        let valid = self.expand.as_ref().is_some_and(|expand| {
            expand.tab == id && expand.version == version && expand.stack.last() == Some(&selected)
        });
        let select = |range: Range<usize>, cx: &mut Context<Self>| {
            tab.state.update(cx, |state, cx| {
                // Selecting scrolls to the selection's end: stay in place.
                let scroll = state.scroll_offset();
                state.set_selected_range(range, cx);
                state.set_scroll_offset(scroll, cx);
            });
        };
        if !grow {
            if let Some(expand) = self
                .expand
                .as_mut()
                .filter(|expand| valid && expand.stack.len() > 1)
            {
                expand.stack.pop();
                let range = expand.stack.last().cloned().unwrap_or(selected);
                select(range, cx);
            }
            return;
        }
        let text = {
            let state = tab.state.read(cx);
            if state.text().len() > TEXT_LIMIT {
                return;
            }
            state.value()
        };
        if !valid {
            let tree = tab
                .language
                .as_ref()
                .filter(|_| !tab.large && text.len() <= PARSE_LIMIT)
                .and_then(|language| crate::outline::parse(language.grammar(), &text));
            self.expand = Some(ExpandStack {
                tab: id,
                version,
                tree,
                stack: vec![selected.clone()],
            });
        }
        let Some(expand) = self.expand.as_mut() else {
            return;
        };
        let root = expand.tree.as_ref().map(|tree| tree.root_node());
        if let Some(next) = expand_range(root, &text, &selected) {
            expand.stack.push(next.clone());
            select(next, cx);
        }
    }
}

#[cfg(test)]
// Lists of one range are what these functions take.
#[allow(clippy::single_range_in_vec_init)]
mod tests {
    use super::{expand_range, next_occurrence};

    #[test]
    fn picks_the_next_free_occurrence_around_the_end() {
        let all = vec![0..3, 10..13, 20..23];
        // After the last one selected, then from the top again.
        assert_eq!(next_occurrence(&all, &[10..13]), Some(20..23));
        assert_eq!(next_occurrence(&all, &[10..13, 20..23]), Some(0..3));
        assert_eq!(next_occurrence(&all, &[10..13, 20..23, 0..3]), None);
        // One that touches a selected one is left out: they would merge.
        let all = vec![0..2, 2..4, 6..8];
        assert_eq!(next_occurrence(&all, &[0..2]), Some(6..8));
        assert_eq!(next_occurrence(&all, &[0..2, 6..8]), None);
        assert_eq!(next_occurrence(&[], &[0..2]), None);
    }

    #[test]
    fn expands_without_a_syntax_tree() {
        let text = "one\n  let foo = bar;\nthree";
        let foo = text.find("foo").unwrap();
        // A caret: its word. Then the line's text, the line, the file.
        assert_eq!(
            expand_range(None, text, &(foo + 1..foo + 1)),
            Some(foo..foo + 3)
        );
        let line = text.find("let").unwrap()..text.find("\nthree").unwrap();
        assert_eq!(
            expand_range(None, text, &(foo..foo + 3)),
            Some(line.clone())
        );
        assert_eq!(expand_range(None, text, &line), Some(4..line.end));
        assert_eq!(
            expand_range(None, text, &(4..line.end)),
            Some(0..text.len())
        );
        assert_eq!(expand_range(None, text, &(0..text.len())), None);
        // A caret between words: the line.
        let gap = text.find(" = ").unwrap() + 1;
        assert_eq!(expand_range(None, text, &(gap + 1..gap + 1)), Some(line));
    }

    #[test]
    fn expands_by_syntax() {
        let text = "fn main() {\n    call(one, two);\n}\n";
        let tree = crate::outline::parse("rust", text).expect("the Rust grammar");
        let root = Some(tree.root_node());
        let one = text.find("one").unwrap();
        let mut selection = one + 1..one + 1;
        let mut steps = Vec::new();
        while let Some(next) = expand_range(root, text, &selection) {
            steps.push(&text[next.clone()]);
            selection = next;
        }
        assert_eq!(steps[0], "one");
        assert_eq!(steps[1], "(one, two)");
        assert_eq!(steps[2], "call(one, two)");
        assert!(steps.contains(&"{\n    call(one, two);\n}"));
        assert_eq!(*steps.last().unwrap(), text);
    }
}
