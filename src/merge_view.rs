//! Resolving a file's merge conflicts. Side by side, as JetBrains does: the
//! current change on the left, the incoming one on the right and the result
//! between them, with » and « to take a side's lines and × to leave them
//! out. Or in one column, each conflict's two sides one above the other.
//! Both views work on the same choices, so switching keeps them.
//!
//! The conflicts come from the markers in the file, so edits made to it
//! since git wrote them count, and the changes git merged by itself are in
//! all three columns already. What the result shows for a conflict still
//! open is its base, the text both sides changed: from `|||||||` markers,
//! or else from the three versions git keeps while the merge is under way.

use std::ops::Range;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::highlighter::SyntaxHighlighter;
use gpui_kit::component::input::{Editor, EditorState, Rope, TabSize};
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Sizable as _, WindowExt as _, h_flex, v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::diff_view::OnResolved;
use crate::languages::Languages;

// ------------------------------------------------------------------ model

/// One conflict: the lines of each side, each with its line end.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Conflict {
    pub current: Vec<String>,
    /// What both sides changed, when known.
    pub base: Option<Vec<String>>,
    pub incoming: Vec<String>,
    pub current_label: String,
    pub incoming_label: String,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Part {
    /// Lines outside any conflict: the same on every side.
    Same(Vec<String>),
    /// A conflict, by its index.
    Conflict(usize),
}

/// What became of one side of a conflict.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Take {
    #[default]
    Open,
    /// Its lines are in the result.
    Applied,
    /// Left out.
    Ignored,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    Current,
    Incoming,
}

/// How a conflict is resolved, so far.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Choice {
    pub current: Take,
    pub incoming: Take,
    /// The incoming lines were applied first, so they come first.
    pub incoming_first: bool,
    /// Text written by hand, which is the result.
    pub edited: Option<String>,
}

impl Choice {
    pub fn resolved(&self) -> bool {
        self.edited.is_some() || (self.current != Take::Open && self.incoming != Take::Open)
    }

    pub fn touched(&self) -> bool {
        *self != Choice::default()
    }

    /// The state in words, for the bar and the one-column view.
    pub fn describe(&self) -> &'static str {
        use Take::*;
        if self.edited.is_some() {
            return "Edited by hand";
        }
        match (self.current, self.incoming) {
            (Applied, Applied) => "Both changes accepted",
            (Applied, Ignored) => "Current change accepted",
            (Ignored, Applied) => "Incoming change accepted",
            (Ignored, Ignored) => "Both changes left out",
            (Applied, Open) => "Current change applied, incoming still open",
            (Ignored, Open) => "Current change left out, incoming still open",
            (Open, Applied) => "Incoming change applied, current still open",
            (Open, Ignored) => "Incoming change left out, current still open",
            (Open, Open) => "Open",
        }
    }
}

/// A file with conflict markers, and the choices made for its conflicts.
#[derive(Clone, Debug)]
pub struct Merge {
    pub parts: Vec<Part>,
    pub conflicts: Vec<Conflict>,
    pub choices: Vec<Choice>,
    /// The file's line end, for lines the merge joins.
    eol: &'static str,
}

/// The label after a conflict marker made of `mark`, such as `HEAD` after
/// `<<<<<<<`; None when the line is not that marker.
fn marker<'a>(line: &'a str, mark: &str) -> Option<&'a str> {
    let rest = line.trim_end_matches(['\n', '\r']).strip_prefix(mark)?;
    if rest.is_empty() {
        return Some("");
    }
    rest.strip_prefix(' ').map(str::trim)
}

fn is_separator(line: &str) -> bool {
    line.trim_end_matches(['\n', '\r']) == "======="
}

/// A line without its line end, to compare texts whatever their line ends.
fn bare(line: &str) -> &str {
    line.trim_end_matches(['\n', '\r'])
}

impl Merge {
    /// The conflicts in `text`. None when it has none, or markers that do not
    /// read (one not closed, one inside another).
    pub fn parse(text: &str) -> Option<Merge> {
        #[derive(PartialEq)]
        enum In {
            Text,
            Current,
            Base,
            Incoming,
        }
        let mut parts = Vec::new();
        let mut conflicts = Vec::new();
        let mut same: Vec<String> = Vec::new();
        let mut conflict = Conflict::default();
        let mut state = In::Text;
        let mut eol = None;
        for line in text.split_inclusive('\n') {
            match state {
                In::Text => match marker(line, "<<<<<<<") {
                    Some(label) => {
                        eol.get_or_insert(if line.ends_with("\r\n") { "\r\n" } else { "\n" });
                        if !same.is_empty() {
                            parts.push(Part::Same(std::mem::take(&mut same)));
                        }
                        conflict = Conflict {
                            current_label: label.to_string(),
                            ..Conflict::default()
                        };
                        state = In::Current;
                    }
                    None => same.push(line.to_string()),
                },
                In::Current | In::Base => {
                    if marker(line, "<<<<<<<").is_some() || marker(line, ">>>>>>>").is_some() {
                        return None;
                    }
                    if is_separator(line) {
                        state = In::Incoming;
                    } else if state == In::Current && marker(line, "|||||||").is_some() {
                        conflict.base = Some(Vec::new());
                        state = In::Base;
                    } else if state == In::Current {
                        conflict.current.push(line.to_string());
                    } else {
                        conflict.base.get_or_insert_default().push(line.to_string());
                    }
                }
                In::Incoming => {
                    if let Some(label) = marker(line, ">>>>>>>") {
                        conflict.incoming_label = label.to_string();
                        parts.push(Part::Conflict(conflicts.len()));
                        conflicts.push(std::mem::take(&mut conflict));
                        state = In::Text;
                    } else if marker(line, "<<<<<<<").is_some() {
                        return None;
                    } else {
                        conflict.incoming.push(line.to_string());
                    }
                }
            }
        }
        if state != In::Text || conflicts.is_empty() {
            return None;
        }
        if !same.is_empty() {
            parts.push(Part::Same(same));
        }
        let choices = vec![Choice::default(); conflicts.len()];
        Some(Merge {
            parts,
            conflicts,
            choices,
            eol: eol.unwrap_or("\n"),
        })
    }

    pub fn count(&self) -> usize {
        self.conflicts.len()
    }

    pub fn resolved_count(&self) -> usize {
        self.choices
            .iter()
            .filter(|choice| choice.resolved())
            .count()
    }

    /// » or «: the side's lines go into the result, after the other side's
    /// when those are in it already.
    pub fn apply(&mut self, ix: usize, side: Side) {
        let choice = &mut self.choices[ix];
        choice.edited = None;
        match side {
            Side::Current => {
                choice.incoming_first = choice.incoming == Take::Applied;
                choice.current = Take::Applied;
            }
            Side::Incoming => {
                choice.incoming_first = choice.current != Take::Applied;
                choice.incoming = Take::Applied;
            }
        }
    }

    /// ×: the side's lines stay out of the result.
    pub fn ignore(&mut self, ix: usize, side: Side) {
        let choice = &mut self.choices[ix];
        match side {
            Side::Current => choice.current = Take::Ignored,
            Side::Incoming => choice.incoming = Take::Ignored,
        }
    }

    /// One side, or both (current first), for the whole conflict.
    pub fn accept(&mut self, ix: usize, current: bool, incoming: bool) {
        let take = |yes: bool| if yes { Take::Applied } else { Take::Ignored };
        self.choices[ix] = Choice {
            current: take(current),
            incoming: take(incoming),
            incoming_first: false,
            edited: None,
        };
    }

    pub fn reset(&mut self, ix: usize) {
        self.choices[ix] = Choice::default();
    }

    /// The result of conflict `ix`, written by hand.
    pub fn edit(&mut self, ix: usize, text: &str) {
        let text = text.replace("\r\n", "\n");
        let text = if self.eol == "\n" {
            text
        } else {
            text.replace('\n', self.eol)
        };
        self.choices[ix].edited = Some(text);
    }

    /// The lines conflict `ix` has in the result now: the sides applied, in
    /// the order they were, or what was written by hand. While neither side
    /// is in, its base.
    pub fn result_lines(&self, ix: usize) -> Vec<String> {
        let (conflict, choice) = (&self.conflicts[ix], &self.choices[ix]);
        if let Some(text) = &choice.edited {
            return text.split_inclusive('\n').map(String::from).collect();
        }
        let current = (choice.current == Take::Applied).then_some(&conflict.current);
        let incoming = (choice.incoming == Take::Applied).then_some(&conflict.incoming);
        let order = if choice.incoming_first {
            [incoming, current]
        } else {
            [current, incoming]
        };
        let applied: Vec<&Vec<String>> = order.into_iter().flatten().collect();
        if applied.is_empty() && !choice.resolved() {
            return conflict.base.clone().unwrap_or_default();
        }
        let mut lines: Vec<String> = Vec::new();
        for side in applied {
            if let Some(last) = lines.last_mut()
                && !last.ends_with('\n')
            {
                last.push_str(self.eol);
            }
            lines.extend(side.iter().cloned());
        }
        lines
    }

    /// The whole text with `conflict` giving each conflict's lines.
    fn join(&self, conflict: impl Fn(usize) -> Vec<String>) -> String {
        let mut out = String::new();
        let mut push = |line: &str| {
            if !out.is_empty() && !out.ends_with('\n') {
                out.push_str(self.eol);
            }
            out.push_str(line);
        };
        for part in &self.parts {
            match part {
                Part::Same(lines) => lines.iter().for_each(|line| push(line)),
                Part::Conflict(ix) => conflict(*ix).iter().for_each(|line| push(line)),
            }
        }
        out
    }

    /// The result as it stands, open conflicts showing their base.
    pub fn preview(&self) -> String {
        self.join(|ix| self.result_lines(ix))
    }

    /// The resolved file, once every conflict is.
    pub fn text(&self) -> Option<String> {
        self.choices
            .iter()
            .all(Choice::resolved)
            .then(|| self.preview())
    }

    /// The file as one side has it.
    pub fn side_text(&self, side: Side) -> String {
        self.join(|ix| match side {
            Side::Current => self.conflicts[ix].current.clone(),
            Side::Incoming => self.conflicts[ix].incoming.clone(),
        })
    }

    /// Takes the bases of conflicts that have none from `other`, the same
    /// file merged again with its bases: a conflict there with the same two
    /// sides. Line ends are the file's.
    pub fn fill_bases(&mut self, other: &Merge) {
        let same = |a: &[String], b: &[String]| {
            a.len() == b.len() && a.iter().zip(b).all(|(a, b)| bare(a) == bare(b))
        };
        let mut from = 0;
        for conflict in &mut self.conflicts {
            if conflict.base.is_some() {
                continue;
            }
            let found = (from..other.conflicts.len()).chain(0..from).find(|ix| {
                let theirs = &other.conflicts[*ix];
                theirs.base.is_some()
                    && same(&theirs.current, &conflict.current)
                    && same(&theirs.incoming, &conflict.incoming)
            });
            if let Some(ix) = found {
                from = ix + 1;
                let eol = self.eol;
                conflict.base = other.conflicts[ix].base.as_ref().map(|lines| {
                    lines
                        .iter()
                        .map(|line| {
                            let ended = line.ends_with('\n');
                            format!("{}{}", bare(line), if ended { eol } else { "" })
                        })
                        .collect()
                });
            }
        }
    }
}

/// A conflict marker's label, shortened: a commit hash to 7 characters.
pub fn short_label(label: &str) -> String {
    let label = label.trim();
    if label.len() > 12 && label.chars().all(|c| c.is_ascii_hexdigit()) {
        label[..7].to_string()
    } else if label.chars().count() > 30 {
        format!("{}…", label.chars().take(29).collect::<String>())
    } else {
        label.to_string()
    }
}

// ------------------------------------------------------------------- view

/// Lines of unchanged text per list row: a row is laid out whole.
const ROW_LINES: usize = 40;
/// Unchanged lines kept in sight above a conflict scrolled to.
const CONTEXT: usize = 3;
/// Past this size the texts are shown without syntax colors.
const MAX_COLORED: usize = 4 << 20;
/// The strip between two columns that holds a side's » or « and ×.
const GUTTER: f32 = 30.;
/// The line numbers' width.
const NUMBERS: f32 = 44.;

/// The one-column view was chosen last, for the next merge.
static UNIFIED: AtomicBool = AtomicBool::new(false);

type LineColors = Vec<(Range<usize>, HighlightStyle)>;

/// A row of the list: unchanged lines, or a conflict.
#[derive(Clone, Debug, PartialEq)]
enum Row {
    Same { part: usize, lines: Range<usize> },
    Conflict(usize),
}

/// The list's rows: unchanged text in rows of up to [`ROW_LINES`] lines,
/// with the few lines just above a conflict a row of their own, to scroll to.
fn rows(parts: &[Part]) -> Vec<Row> {
    let mut rows = Vec::new();
    for (ix, part) in parts.iter().enumerate() {
        match part {
            Part::Conflict(conflict) => rows.push(Row::Conflict(*conflict)),
            Part::Same(lines) => {
                let n = lines.len();
                let tail = if matches!(parts.get(ix + 1), Some(Part::Conflict(_))) {
                    n.min(CONTEXT)
                } else {
                    0
                };
                let mut start = 0;
                while start < n - tail {
                    let end = (start + ROW_LINES).min(n - tail);
                    rows.push(Row::Same {
                        part: ix,
                        lines: start..end,
                    });
                    start = end;
                }
                if tail > 0 {
                    rows.push(Row::Same {
                        part: ix,
                        lines: n - tail..n,
                    });
                }
            }
        }
    }
    rows
}

/// Syntax colors of `text` by line, as offsets in each line.
fn line_colors(text: &str, language: Option<&str>, cx: &App) -> Vec<LineColors> {
    let mut starts = vec![0];
    starts.extend(text.match_indices('\n').map(|(at, _)| at + 1));
    let mut out = vec![LineColors::new(); starts.len()];
    let Some(language) = language else {
        return out;
    };
    if text.len() > MAX_COLORED {
        return out;
    }
    let mut highlighter = SyntaxHighlighter::new(language);
    highlighter.update(None, &Rope::from(text), None);
    let theme = cx.theme().highlight_theme.clone();
    for (range, style) in highlighter.styles(&(0..text.len()), theme.as_ref()) {
        let mut line = starts
            .partition_point(|start| *start <= range.start)
            .saturating_sub(1);
        while line < starts.len() && starts[line] < range.end {
            let start = starts[line];
            let end = bare_end(text, start, starts.get(line + 1).copied());
            let (from, to) = (range.start.max(start), range.end.min(end));
            if from < to {
                out[line].push((from - start..to - start, style));
            }
            line += 1;
        }
    }
    out
}

/// Where the line starting at `start` ends, before its line end.
fn bare_end(text: &str, start: usize, next: Option<usize>) -> usize {
    let end = next.map_or(text.len(), |next| next - 1);
    if end > start && text.as_bytes()[end - 1] == b'\r' && next.is_some() {
        end - 1
    } else {
        end
    }
}

/// A line as shown: without its line end, tabs as spaces, the colors moved
/// to match.
fn shown_line(
    line: &str,
    colors: &[(Range<usize>, HighlightStyle)],
    tab: usize,
) -> (SharedString, LineColors) {
    let line = bare(line);
    let fits = |range: &Range<usize>| range.start < range.end && range.end <= line.len();
    if !line.contains('\t') {
        let colors = colors
            .iter()
            .filter(|(range, _)| fits(range))
            .cloned()
            .collect();
        let text: SharedString = if line.is_empty() {
            " ".into()
        } else {
            line.to_string().into()
        };
        return (text, colors);
    }
    let mut shown = String::with_capacity(line.len() + 8);
    let mut at = vec![0; line.len() + 1];
    let mut column = 0;
    for (ix, c) in line.char_indices() {
        at[ix] = shown.len();
        if c == '\t' {
            let n = tab - column % tab;
            shown.extend(std::iter::repeat_n(' ', n));
            column += n;
        } else {
            shown.push(c);
            column += 1;
        }
    }
    at[line.len()] = shown.len();
    let colors = colors
        .iter()
        .filter(|(range, _)| fits(range))
        .map(|(range, style)| (at[range.start]..at[range.end], *style))
        .collect();
    (shown.into(), colors)
}

pub struct MergeView {
    merge: Merge,
    language: Option<SharedString>,
    rows: Vec<Row>,
    /// The row each conflict is in.
    conflict_rows: Vec<usize>,
    list: ListState,
    /// The conflict the bar's commands act on.
    current: usize,
    unified: bool,
    /// Each conflict's lines in the result, as it stands.
    results: Vec<Vec<String>>,
    /// Each row's first line number: current, result, incoming.
    starts: Vec<[usize; 3]>,
    /// Syntax colors by line: current, result, incoming.
    colors: [Vec<LineColors>; 3],
    /// The conflict whose result is being written by hand.
    editing: Option<(usize, Entity<EditorState>)>,
    on_apply: OnResolved,
    /// The file's indentation, for tabs shown and typed.
    tab: TabSize,
}

impl MergeView {
    fn new(
        merge: Merge,
        language: Option<SharedString>,
        on_apply: OnResolved,
        tab: TabSize,
        cx: &mut Context<Self>,
    ) -> Self {
        let rows = rows(&merge.parts);
        let conflict_rows = rows
            .iter()
            .enumerate()
            .filter(|(_, row)| matches!(row, Row::Conflict(_)))
            .map(|(ix, _)| ix)
            .collect();
        let colors = [
            line_colors(&merge.side_text(Side::Current), language.as_deref(), cx),
            Vec::new(),
            line_colors(&merge.side_text(Side::Incoming), language.as_deref(), cx),
        ];
        let list = ListState::new(rows.len(), ListAlignment::Top, px(400.));
        let mut view = Self {
            merge,
            language,
            rows,
            conflict_rows,
            list,
            current: 0,
            unified: UNIFIED.load(Ordering::Relaxed),
            results: Vec::new(),
            starts: Vec::new(),
            colors,
            editing: None,
            on_apply,
            tab,
        };
        view.refresh(cx);
        view.scroll_to_conflict(0);
        view
    }

    /// After a change to the choices: the result's lines, numbers and
    /// colors again.
    fn refresh(&mut self, cx: &mut Context<Self>) {
        self.results = (0..self.merge.count())
            .map(|ix| self.merge.result_lines(ix))
            .collect();
        let mut at = [1, 1, 1];
        self.starts = self
            .rows
            .iter()
            .map(|row| {
                let start = at;
                match row {
                    Row::Same { lines, .. } => at.iter_mut().for_each(|n| *n += lines.len()),
                    Row::Conflict(ix) => {
                        at[0] += self.merge.conflicts[*ix].current.len();
                        at[1] += self.results[*ix].len();
                        at[2] += self.merge.conflicts[*ix].incoming.len();
                    }
                }
                start
            })
            .collect();
        self.colors[1] = line_colors(&self.merge.preview(), self.language.as_deref(), cx);
        self.list.remeasure_items(0..self.rows.len());
        cx.notify();
    }

    /// Bases found by merging git's three versions again.
    fn take_bases(&mut self, merged: &str, cx: &mut Context<Self>) {
        if let Some(other) = Merge::parse(merged) {
            self.merge.fill_bases(&other);
            self.refresh(cx);
        }
    }

    fn scroll_to_conflict(&mut self, ix: usize) {
        let Some(&row) = self.conflict_rows.get(ix) else {
            return;
        };
        let row = match row.checked_sub(1) {
            Some(above) if matches!(self.rows[above], Row::Same { .. }) => above,
            _ => row,
        };
        self.list.scroll_to(ListOffset {
            item_ix: row,
            offset_in_item: px(0.),
        });
    }

    fn go(&mut self, step: isize, cx: &mut Context<Self>) {
        let count = self.merge.count() as isize;
        self.current = (self.current as isize + step).rem_euclid(count) as usize;
        self.scroll_to_conflict(self.current);
        cx.notify();
    }

    /// A change to conflict `ix` from its own buttons: it stays in sight.
    fn change(&mut self, ix: usize, f: impl FnOnce(&mut Merge), cx: &mut Context<Self>) {
        self.current = ix;
        if self
            .editing
            .as_ref()
            .is_some_and(|(editing, _)| *editing == ix)
        {
            self.editing = None;
        }
        f(&mut self.merge);
        self.refresh(cx);
    }

    /// A choice from the bar, for the conflict in focus: then on to the
    /// next one still open, as the bar's commands follow the focus.
    fn choose(&mut self, f: impl FnOnce(&mut Merge, usize), cx: &mut Context<Self>) {
        let ix = self.current;
        self.change(ix, |merge| f(merge, ix), cx);
        let count = self.merge.count();
        if self.merge.choices[ix].resolved()
            && let Some(next) = (1..count)
                .map(|step| (ix + step) % count)
                .find(|next| !self.merge.choices[*next].resolved())
        {
            self.current = next;
            self.scroll_to_conflict(next);
        }
    }

    fn start_edit(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        let choice = &self.merge.choices[ix];
        let conflict = &self.merge.conflicts[ix];
        let lines = if !self.results[ix].is_empty() || choice.resolved() {
            self.results[ix].clone()
        } else {
            // Nothing to start from: both sides, to keep what is needed.
            conflict
                .current
                .iter()
                .chain(&conflict.incoming)
                .cloned()
                .collect()
        };
        let text = lines.concat().replace("\r\n", "\n");
        let text = text.strip_suffix('\n').unwrap_or(&text).to_string();
        let language = self.language.clone();
        let tab = self.tab;
        let state = cx.new(|cx| {
            let state = EditorState::new(window, cx)
                .line_number(false)
                .folding(false)
                .soft_wrap(true)
                .tab_size(tab)
                .default_value(text);
            match language {
                Some(language) => state.language(language),
                None => state,
            }
        });
        state.update(cx, |state, cx| state.focus(window, cx));
        self.editing = Some((ix, state));
        self.current = ix;
        self.list.remeasure_items(0..self.rows.len());
        cx.notify();
    }

    /// Ends writing a result by hand, keeping the text or not.
    fn end_edit(&mut self, keep: bool, cx: &mut Context<Self>) {
        let Some((ix, state)) = self.editing.take() else {
            return;
        };
        if keep {
            let text = state.read(cx).value();
            let text = if text.is_empty() || text.ends_with('\n') {
                text.to_string()
            } else {
                format!("{text}\n")
            };
            self.merge.edit(ix, &text);
        }
        self.refresh(cx);
    }

    /// Escape: ends writing by hand, or closes.
    fn escape(&mut self, cx: &mut Context<Self>) -> bool {
        if self.editing.is_some() {
            self.end_edit(false, cx);
            return false;
        }
        true
    }

    fn set_unified(&mut self, unified: bool, cx: &mut Context<Self>) {
        self.unified = unified;
        UNIFIED.store(unified, Ordering::Relaxed);
        self.list.remeasure_items(0..self.rows.len());
        self.scroll_to_conflict(self.current);
        cx.notify();
    }

    fn apply(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.editing.is_some() {
            self.end_edit(true, cx);
        }
        match self.merge.text() {
            Some(text) => {
                window.close_dialog(cx);
                (self.on_apply)(text, window, cx);
            }
            None => window.push_notification("Resolve every conflict first.", cx),
        }
    }

    // ------------------------------------------------------------ drawing

    fn line(&self, number: usize, text: &str, column: usize, cx: &App) -> Div {
        let colors = self.colors[column].get(number.wrapping_sub(1));
        let tab = self.tab.tab_size.max(1);
        let (shown, colors) = shown_line(text, colors.map_or(&[][..], Vec::as_slice), tab);
        h_flex()
            .items_start()
            .w_full()
            .child(
                div()
                    .flex_none()
                    .w(px(NUMBERS))
                    .pr_2()
                    .text_right()
                    .text_color(cx.theme().muted_foreground.opacity(0.7))
                    .child(number.to_string()),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(StyledText::new(shown).with_highlights(colors)),
            )
    }

    /// Lines of one column, numbered from `start`.
    fn lines(&self, lines: &[String], start: usize, column: usize, cx: &App) -> Div {
        v_flex().w_full().children(
            lines
                .iter()
                .enumerate()
                .map(|(ix, line)| self.line(start + ix, line, column, cx)),
        )
    }

    /// A conflict side with no lines: a thin band, so it shows.
    fn nothing(text: &'static str, cx: &App) -> Div {
        div()
            .pl(px(NUMBERS))
            .text_xs()
            .italic()
            .text_color(cx.theme().muted_foreground)
            .child(text)
    }

    fn render_row(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let start = self.starts[ix];
        match self.rows[ix].clone() {
            Row::Same { part, lines } => {
                let Part::Same(text) = &self.merge.parts[part] else {
                    return div().into_any_element();
                };
                let text = &text[lines];
                if self.unified {
                    return self.lines(text, start[1], 1, cx).into_any_element();
                }
                h_flex()
                    .w_full()
                    .items_start()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(self.lines(text, start[0], 0, cx)),
                    )
                    .child(div().flex_none().w(px(GUTTER)))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(self.lines(text, start[1], 1, cx)),
                    )
                    .child(div().flex_none().w(px(GUTTER)))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(self.lines(text, start[2], 2, cx)),
                    )
                    .into_any_element()
            }
            Row::Conflict(conflict) if self.unified => {
                self.unified_conflict(conflict, start, window, cx)
            }
            Row::Conflict(conflict) => self.split_conflict(conflict, start, window, cx),
        }
    }

    fn tints(&self, cx: &App) -> (Hsla, Hsla, Hsla) {
        let theme = cx.theme();
        (
            theme.danger.opacity(0.13),
            theme.success.opacity(0.13),
            theme.muted.opacity(0.7),
        )
    }

    /// The result's cell while being written by hand.
    fn edit_cell(&self, state: &Entity<EditorState>, lines: usize, cx: &mut Context<Self>) -> Div {
        let rows = lines.clamp(3, 20) + 1;
        v_flex()
            .w_full()
            .gap_1()
            .p_1()
            .child(
                div()
                    .h(px(rows as f32 * 20. + 8.))
                    .w_full()
                    .border_1()
                    .border_color(cx.theme().ring)
                    .rounded_sm()
                    .child(Editor::new(state).bordered(false).h_full()),
            )
            .child(
                h_flex()
                    .font_family(cx.theme().font_family.clone())
                    .justify_end()
                    .gap_1()
                    .child(
                        Button::new("merge-edit-cancel")
                            .label("Cancel")
                            .ghost()
                            .xsmall()
                            .on_click(cx.listener(|this, _, _, cx| this.end_edit(false, cx))),
                    )
                    .child(
                        Button::new("merge-edit-done")
                            .label("Done")
                            .primary()
                            .xsmall()
                            .on_click(cx.listener(|this, _, _, cx| this.end_edit(true, cx))),
                    ),
            )
    }

    /// Edit, and Undo once something was chosen.
    fn cell_buttons(&self, ix: usize, cx: &mut Context<Self>) -> Div {
        let touched = self.merge.choices[ix].touched();
        h_flex()
            .gap_0p5()
            .child(
                Button::new(("merge-edit", ix))
                    .icon(IconName::SquarePen)
                    .ghost()
                    .xsmall()
                    .tooltip("Edit the result by hand")
                    .on_click(
                        cx.listener(move |this, _, window, cx| this.start_edit(ix, window, cx)),
                    ),
            )
            .when(touched, |bar| {
                bar.child(
                    Button::new(("merge-undo", ix))
                        .icon(IconName::Undo2)
                        .ghost()
                        .xsmall()
                        .tooltip("Undo: open the conflict again")
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.change(ix, |merge| merge.reset(ix), cx)
                        })),
                )
            })
    }

    /// » or « and ×, for a side still open.
    fn side_buttons(&self, ix: usize, side: Side, cx: &mut Context<Self>) -> Div {
        let conflict = &self.merge.conflicts[ix];
        let choice = &self.merge.choices[ix];
        let (take, arrow, label, id) = match side {
            Side::Current => (choice.current, "»", &conflict.current_label, "current"),
            Side::Incoming => (choice.incoming, "«", &conflict.incoming_label, "incoming"),
        };
        let open = take == Take::Open && choice.edited.is_none();
        let label = short_label(label);
        let which = match side {
            Side::Current => "current",
            Side::Incoming => "incoming",
        };
        v_flex()
            .flex_none()
            .w(px(GUTTER))
            .items_center()
            .gap_0p5()
            .pt_0p5()
            .when(open, |strip| {
                strip
                    .child(
                        Button::new(SharedString::from(format!("merge-take-{id}-{ix}")))
                            .label(arrow)
                            .ghost()
                            .xsmall()
                            .tooltip(if label.is_empty() {
                                format!("Apply the {which} change")
                            } else {
                                format!("Apply the {which} change ({label})")
                            })
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.change(ix, |merge| merge.apply(ix, side), cx)
                            })),
                    )
                    .child(
                        Button::new(SharedString::from(format!("merge-skip-{id}-{ix}")))
                            .icon(IconName::Close)
                            .ghost()
                            .xsmall()
                            .tooltip(format!("Leave the {which} change out"))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.change(ix, |merge| merge.ignore(ix, side), cx)
                            })),
                    )
            })
    }

    fn split_conflict(
        &mut self,
        ix: usize,
        start: [usize; 3],
        _: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (open, resolved, left_out) = self.tints(cx);
        let conflict = &self.merge.conflicts[ix];
        let choice = &self.merge.choices[ix];
        let side_tint = |take: Take| match take {
            Take::Open if choice.edited.is_none() => open,
            Take::Ignored => left_out,
            _ => resolved,
        };
        let side = |lines: &[String], start: usize, column: usize, take: Take| {
            let faded = take == Take::Ignored || (take == Take::Open && choice.edited.is_some());
            div()
                .flex_1()
                .min_w_0()
                .py_0p5()
                .bg(side_tint(take))
                .when(faded, |cell| cell.opacity(0.55))
                .child(if lines.is_empty() {
                    Self::nothing("no lines", cx)
                } else {
                    self.lines(lines, start, column, cx)
                })
        };
        let left = side(&conflict.current, start[0], 0, choice.current);
        let right = side(&conflict.incoming, start[2], 2, choice.incoming);
        let center = match &self.editing {
            Some((editing, state)) if *editing == ix => {
                let state = state.clone();
                let lines = self.results[ix]
                    .len()
                    .max(conflict.current.len() + conflict.incoming.len());
                div()
                    .flex_1()
                    .min_w_0()
                    .child(self.edit_cell(&state, lines, cx))
            }
            _ => {
                let result = &self.results[ix];
                let lines = if result.is_empty() {
                    Self::nothing(
                        if choice.resolved() {
                            "no lines"
                        } else {
                            "unresolved"
                        },
                        cx,
                    )
                } else {
                    self.lines(result, start[1], 1, cx)
                };
                div()
                    .relative()
                    .flex_1()
                    .min_w_0()
                    .py_0p5()
                    .bg(if choice.resolved() { resolved } else { open })
                    // The base, while it stands in for a result.
                    .when(!choice.touched(), |cell| cell.opacity(0.75))
                    .child(lines)
                    .child(
                        div()
                            .absolute()
                            .top_0()
                            .right_0()
                            .rounded_sm()
                            .bg(cx.theme().background.opacity(0.85))
                            .child(self.cell_buttons(ix, cx)),
                    )
            }
        };
        let focused = ix == self.current;
        h_flex()
            .id(("merge-conflict", ix))
            .w_full()
            .items_stretch()
            .border_y_1()
            .border_color(if focused {
                cx.theme().ring
            } else {
                cx.theme().border.opacity(0.6)
            })
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _, _, cx| {
                    if this.current != ix {
                        this.current = ix;
                        cx.notify();
                    }
                }),
            )
            .child(left)
            .child(self.side_buttons(ix, Side::Current, cx))
            .child(center)
            .child(self.side_buttons(ix, Side::Incoming, cx))
            .child(right)
            .into_any_element()
    }

    fn unified_conflict(
        &mut self,
        ix: usize,
        start: [usize; 3],
        _: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (open, resolved, _) = self.tints(cx);
        let conflict = &self.merge.conflicts[ix];
        let choice = self.merge.choices[ix].clone();
        let theme = cx.theme().clone();
        let heading = |text: String| {
            div()
                .text_xs()
                .font_weight(FontWeight::MEDIUM)
                .text_color(theme.muted_foreground)
                .child(text)
        };
        let named = |what: &str, label: &str| {
            let label = short_label(label);
            if label.is_empty() {
                what.to_string()
            } else {
                format!("{what} ({label})")
            }
        };
        let small = |id: String, label: &'static str| {
            Button::new(SharedString::from(id)).label(label).xsmall()
        };
        let mut block = v_flex().w_full();
        if let Some((editing, state)) = &self.editing
            && *editing == ix
        {
            let lines = self.results[ix]
                .len()
                .max(conflict.current.len() + conflict.incoming.len());
            block = block.child(self.edit_cell(&state.clone(), lines, cx));
        } else if choice.touched() {
            let status = h_flex()
                .w_full()
                .font_family(theme.font_family.clone())
                .gap_2()
                .px_2()
                .py_0p5()
                .child(heading(choice.describe().to_string()))
                .child(div().flex_1())
                .when(!choice.resolved() && choice.edited.is_none(), |row| {
                    let side = if choice.current == Take::Open {
                        Side::Current
                    } else {
                        Side::Incoming
                    };
                    row.child(
                        small(format!("merge-u-apply-{ix}"), "Apply")
                            .outline()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.change(ix, |merge| merge.apply(ix, side), cx)
                            })),
                    )
                    .child(
                        small(format!("merge-u-skip-{ix}"), "Leave Out")
                            .ghost()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.change(ix, |merge| merge.ignore(ix, side), cx)
                            })),
                    )
                })
                .child(self.cell_buttons(ix, cx));
            let result = &self.results[ix];
            block = block.child(status).child(
                div()
                    .w_full()
                    .py_0p5()
                    .bg(if choice.resolved() { resolved } else { open })
                    .child(if result.is_empty() {
                        Self::nothing("no lines", cx)
                    } else {
                        self.lines(result, start[1], 1, cx)
                    }),
            );
            // The side still open, to apply or leave out.
            if !choice.resolved() && choice.edited.is_none() {
                let (lines, from, column) = if choice.current == Take::Open {
                    (&conflict.current, start[0], 0)
                } else {
                    (&conflict.incoming, start[2], 2)
                };
                block = block.child(
                    div()
                        .w_full()
                        .py_0p5()
                        .bg(open)
                        .child(self.lines(lines, from, column, cx)),
                );
            }
        } else {
            let accept = |id: &str, label: String, current: bool, incoming: bool, primary: bool| {
                Button::new(SharedString::from(format!("merge-u-{id}-{ix}")))
                    .label(label)
                    .xsmall()
                    .when_else(primary, |b| b.outline(), |b| b.ghost())
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.change(ix, |merge| merge.accept(ix, current, incoming), cx)
                    }))
            };
            let header = h_flex()
                .w_full()
                .font_family(theme.font_family.clone())
                .gap_1()
                .px_2()
                .py_0p5()
                .child(heading(named("Current change", &conflict.current_label)))
                .child(div().flex_1())
                .child(accept(
                    "current",
                    "Accept Current".into(),
                    true,
                    false,
                    true,
                ))
                .child(accept(
                    "incoming",
                    "Accept Incoming".into(),
                    false,
                    true,
                    true,
                ))
                .child(accept("both", "Accept Both".into(), true, true, false))
                .child(self.cell_buttons(ix, cx));
            block = block
                .child(header)
                .child(
                    div()
                        .w_full()
                        .py_0p5()
                        .bg(theme.success.opacity(0.10))
                        .child(if conflict.current.is_empty() {
                            Self::nothing("no lines", cx)
                        } else {
                            self.lines(&conflict.current, start[0], 0, cx)
                        }),
                )
                .child(
                    h_flex()
                        .font_family(theme.font_family.clone())
                        .px_2()
                        .py_0p5()
                        .child(heading(named("Incoming change", &conflict.incoming_label))),
                )
                .child(div().w_full().py_0p5().bg(theme.info.opacity(0.10)).child(
                    if conflict.incoming.is_empty() {
                        Self::nothing("no lines", cx)
                    } else {
                        self.lines(&conflict.incoming, start[2], 2, cx)
                    },
                ));
        }
        let focused = ix == self.current;
        div()
            .id(("merge-conflict", ix))
            .w_full()
            .my_1()
            .border_1()
            .rounded_sm()
            .border_color(if focused { theme.ring } else { theme.border })
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _, _, cx| {
                    if this.current != ix {
                        this.current = ix;
                        cx.notify();
                    }
                }),
            )
            .child(block)
            .into_any_element()
    }

    fn bar(&self, cx: &mut Context<Self>) -> Div {
        let theme = cx.theme();
        let count = self.merge.count();
        let ix = self.current.min(count - 1);
        let conflict = &self.merge.conflicts[ix];
        let choice = &self.merge.choices[ix];
        let resolved = self.merge.resolved_count();
        let go = |id: &'static str, icon: IconName, tooltip: &'static str, step: isize| {
            Button::new(id)
                .icon(icon)
                .ghost()
                .small()
                .tooltip(tooltip)
                .disabled(count < 2)
                .on_click(cx.listener(move |this, _, _, cx| this.go(step, cx)))
        };
        let choose =
            |id: &'static str, label: String, current: bool, incoming: bool, primary: bool| {
                Button::new(id)
                    .label(label)
                    .small()
                    .when_else(primary, |b| b.primary(), |b| b.outline())
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.choose(|merge, ix| merge.accept(ix, current, incoming), cx)
                    }))
            };
        let all = |id: &'static str, label: &'static str, current: bool| {
            Button::new(id)
                .label(label)
                .small()
                .ghost()
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.editing = None;
                    for ix in 0..this.merge.count() {
                        this.merge.accept(ix, current, !current);
                    }
                    this.refresh(cx)
                }))
        };
        let mode = |id: &'static str, label: &'static str, unified: bool| {
            Button::new(id)
                .label(label)
                .small()
                .when_else(self.unified == unified, |b| b.primary(), |b| b.ghost())
                .on_click(cx.listener(move |this, _, _, cx| this.set_unified(unified, cx)))
        };
        let current_label = short_label(&conflict.current_label);
        let incoming_label = short_label(&conflict.incoming_label);
        let named = |what: &str, label: &str| {
            if label.is_empty() {
                what.to_string()
            } else {
                format!("{what} ({label})")
            }
        };
        let mut bar = h_flex()
            .w_full()
            .flex_wrap()
            .gap_2()
            .px_2()
            .py_1()
            .rounded_md()
            .bg(theme.muted.opacity(0.5))
            .child(go(
                "conflict-prev",
                IconName::ArrowUp,
                "Previous conflict",
                -1,
            ))
            .child(go("conflict-next", IconName::ArrowDown, "Next conflict", 1))
            .child(
                div()
                    .text_sm()
                    .font_weight(FontWeight::MEDIUM)
                    .child(format!("Conflict {} of {count}", ix + 1)),
            )
            .child(div().w(px(8.)));
        bar = if choice.touched() {
            bar.child(
                div()
                    .text_sm()
                    .text_color(if choice.resolved() {
                        theme.success
                    } else {
                        theme.muted_foreground
                    })
                    .child(choice.describe()),
            )
            .child(
                Button::new("conflict-undo")
                    .label("Undo")
                    .small()
                    .outline()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.change(ix, |merge| merge.reset(ix), cx)
                    })),
            )
        } else {
            bar.child(choose(
                "conflict-current",
                named("Accept Current", &current_label),
                true,
                false,
                true,
            ))
            .child(choose(
                "conflict-incoming",
                named("Accept Incoming", &incoming_label),
                false,
                true,
                true,
            ))
            .child(choose(
                "conflict-both",
                "Accept Both".into(),
                true,
                true,
                false,
            ))
        };
        bar.child(div().flex_1())
            .child(
                div()
                    .text_sm()
                    .text_color(theme.muted_foreground)
                    .child(format!("{resolved} of {count} resolved")),
            )
            .when(count > 1, |bar| {
                bar.child(all("conflicts-all-current", "All Current", true))
                    .child(all("conflicts-all-incoming", "All Incoming", false))
            })
            .child(div().w(px(8.)))
            .child(mode("merge-split", "Side by Side", false))
            .child(mode("merge-unified", "Unified", true))
    }

    /// The columns' names, above the side-by-side view.
    fn headings(&self, cx: &App) -> Div {
        let theme = cx.theme();
        let first = &self.merge.conflicts[0];
        let heading = |text: String| {
            div()
                .flex_1()
                .min_w_0()
                .pl(px(NUMBERS))
                .text_sm()
                .font_weight(FontWeight::MEDIUM)
                .text_color(theme.muted_foreground)
                .truncate()
                .child(text)
        };
        let named = |what: &str, label: &str| {
            let label = short_label(label);
            if label.is_empty() {
                what.to_string()
            } else {
                format!("{what} ({label})")
            }
        };
        h_flex()
            .w_full()
            .child(heading(named("Current", &first.current_label)))
            .child(div().flex_none().w(px(GUTTER)))
            .child(heading("Result".into()))
            .child(div().flex_none().w(px(GUTTER)))
            .child(heading(named("Incoming", &first.incoming_label)))
    }
}

impl Render for MergeView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let viewport = window.viewport_size();
        let height = (viewport.height - px(330.)).max(px(240.));
        let theme = cx.theme().clone();
        let count = self.merge.count();
        let resolved = self.merge.resolved_count();
        let buttons = h_flex()
            .justify_end()
            .gap_2()
            .child(
                Button::new("conflicts-cancel")
                    .label("Cancel")
                    .small()
                    .on_click(|_, window, cx| window.close_dialog(cx)),
            )
            .child(
                Button::new("conflicts-apply")
                    .label("Apply and Mark Resolved")
                    .primary()
                    .small()
                    .disabled(resolved < count)
                    .tooltip(if resolved < count {
                        "Resolve every conflict first"
                    } else {
                        "Write the result into the file and git add it"
                    })
                    .on_click(cx.listener(|this, _, window, cx| this.apply(window, cx))),
            );
        let font_size = theme.mono_font_size;
        v_flex()
            .w_full()
            .gap_2()
            .child(self.bar(cx))
            .when(!self.unified, |view| view.child(self.headings(cx)))
            .child(
                div()
                    .h(height)
                    .w_full()
                    .border_1()
                    .border_color(theme.border)
                    .rounded_md()
                    .overflow_hidden()
                    .font_family(theme.mono_font_family.clone())
                    .text_size(font_size)
                    .line_height(font_size * 1.5)
                    .child(
                        list(
                            self.list.clone(),
                            cx.processor(|this, ix: usize, window, cx| {
                                this.render_row(ix, window, cx)
                            }),
                        )
                        .size_full(),
                    ),
            )
            .child(buttons)
    }
}

/// Opens the conflicts of `text`, the file at `path`, `rel` in the project
/// at `root`. Apply hands the resolved text to `on_apply`. False when the
/// text has no conflict markers that read.
pub fn open(
    path: &Path,
    root: &Path,
    rel: String,
    text: &str,
    on_apply: OnResolved,
    window: &mut Window,
    cx: &mut App,
) -> bool {
    let Some(merge) = Merge::parse(text) else {
        return false;
    };
    let count = merge.count();
    let language = Languages::global(cx).for_path(path);
    let tab = crate::editor::indent_of(path, root, language.as_deref(), text, cx);
    let language = language.map(|language| SharedString::from(language.grammar().to_string()));
    let without_base = merge
        .conflicts
        .iter()
        .any(|conflict| conflict.base.is_none());
    let view = cx.new(|cx| MergeView::new(merge, language, on_apply, tab, cx));
    // The bases git keeps, from its repository.
    if without_base && let Some((top, repo_rel)) = crate::workspace::Workspace::repo_path(path) {
        let weak = view.downgrade();
        cx.spawn(async move |cx| {
            let merged = cx
                .background_spawn(async move { crate::git::merged_with_bases(&top, &repo_rel) })
                .await;
            if let Some(merged) = merged {
                _ = weak.update(cx, |view, cx| view.take_bases(&merged, cx));
            }
        })
        .detach();
    }
    let title: SharedString = format!(
        "Resolve {count} conflict{} in {rel}",
        if count == 1 { "" } else { "s" }
    )
    .into();
    window.open_dialog(cx, move |dialog, window, _| {
        let width = (window.viewport_size().width - px(80.)).max(px(480.));
        let escape = view.downgrade();
        dialog
            .title(title.clone())
            .w(width)
            .margin_top(px(40.))
            // A click beside it would lose the choices made.
            .overlay_closable(false)
            // Enter is for the buttons, not to close it.
            .on_ok(|_, _, _| false)
            .on_cancel(move |_, _, cx| {
                escape
                    .update(cx, |view, cx| view.escape(cx))
                    .unwrap_or(true)
            })
            .child(view.clone())
    });
    true
}

#[cfg(test)]
mod tests {
    use super::{Merge, Part, Row, Side, Take, rows, short_label, shown_line};

    const TEXT: &str = "a\n<<<<<<< HEAD\nmine\n=======\ntheirs\n>>>>>>> feature\nb\n";

    #[test]
    fn reads_conflict_markers() {
        let merge = Merge::parse(TEXT).unwrap();
        assert_eq!(merge.count(), 1);
        assert_eq!(merge.parts.len(), 3);
        let conflict = &merge.conflicts[0];
        assert_eq!(conflict.current, ["mine\n"]);
        assert_eq!(conflict.incoming, ["theirs\n"]);
        assert_eq!(conflict.base, None);
        assert_eq!(conflict.current_label, "HEAD");
        assert_eq!(conflict.incoming_label, "feature");
        assert!(Merge::parse("plain\n").is_none());
        // Not closed, or one inside another.
        assert!(Merge::parse("<<<<<<< a\nx\n=======\ny\n").is_none());
        assert!(Merge::parse("<<<<<<< a\n<<<<<<< b\n=======\n>>>>>>> c\n").is_none());
        // Longer runs are text, as in a Markdown heading.
        assert!(Merge::parse("Title\n========\n<<<<<<<< x\n").is_none());
    }

    #[test]
    fn reads_the_base_of_diff3_markers() {
        let text = "<<<<<<< ours\nx = 2\n||||||| base\nx = 1\n=======\nx = 3\n>>>>>>> theirs\n";
        let merge = Merge::parse(text).unwrap();
        assert_eq!(
            merge.conflicts[0].base.as_deref(),
            Some(&["x = 1\n".to_string()][..])
        );
        assert_eq!(merge.result_lines(0), ["x = 1\n"]);
        assert_eq!(merge.text(), None);
    }

    #[test]
    fn sides_go_in_the_order_they_are_applied() {
        let mut merge = Merge::parse(TEXT).unwrap();
        merge.apply(0, Side::Current);
        assert_eq!(merge.text(), None);
        assert_eq!(merge.result_lines(0), ["mine\n"]);
        merge.ignore(0, Side::Incoming);
        assert_eq!(merge.text().unwrap(), "a\nmine\nb\n");

        merge.reset(0);
        merge.apply(0, Side::Incoming);
        merge.apply(0, Side::Current);
        assert_eq!(merge.text().unwrap(), "a\ntheirs\nmine\nb\n");

        merge.accept(0, true, true);
        assert_eq!(merge.text().unwrap(), "a\nmine\ntheirs\nb\n");
        merge.accept(0, false, false);
        assert_eq!(merge.text().unwrap(), "a\nb\n");
        assert_eq!(merge.choices[0].incoming, Take::Ignored);
    }

    #[test]
    fn an_edit_is_the_result_with_the_files_line_ends() {
        let text = TEXT.replace('\n', "\r\n");
        let mut merge = Merge::parse(&text).unwrap();
        merge.edit(0, "both\nlines");
        assert_eq!(merge.text().unwrap(), "a\r\nboth\r\nlines\r\nb\r\n");
        assert_eq!(merge.side_text(Side::Incoming), "a\r\ntheirs\r\nb\r\n");
        // An edit is undone by taking a side again.
        merge.apply(0, Side::Current);
        assert_eq!(merge.choices[0].edited, None);
    }

    #[test]
    fn takes_bases_from_a_merge_with_them() {
        let mut merge = Merge::parse(TEXT).unwrap();
        let other = Merge::parse(
            "a\n<<<<<<< current\nmine\n||||||| base\nold\n=======\ntheirs\n>>>>>>> incoming\nb\n",
        )
        .unwrap();
        merge.fill_bases(&other);
        assert_eq!(merge.result_lines(0), ["old\n"]);
        // Sides that differ are another conflict.
        let mut merge = Merge::parse(TEXT).unwrap();
        let other =
            Merge::parse("<<<<<<< c\nmine\n||||||| b\nold\n=======\nelse\n>>>>>>> i\n").unwrap();
        merge.fill_bases(&other);
        assert_eq!(merge.conflicts[0].base, None);
    }

    #[test]
    fn rows_keep_lines_above_a_conflict_apart() {
        let lines: Vec<String> = (0..50).map(|n| format!("{n}\n")).collect();
        let parts = [
            Part::Same(lines),
            Part::Conflict(0),
            Part::Same(vec!["z\n".into()]),
        ];
        assert_eq!(
            rows(&parts),
            [
                Row::Same {
                    part: 0,
                    lines: 0..40
                },
                Row::Same {
                    part: 0,
                    lines: 40..47
                },
                Row::Same {
                    part: 0,
                    lines: 47..50
                },
                Row::Conflict(0),
                Row::Same {
                    part: 2,
                    lines: 0..1
                },
            ]
        );
    }

    #[test]
    fn tabs_show_as_spaces() {
        let (text, colors) = shown_line("\tx = 1;\n", &[(1..2, Default::default())], 4);
        assert_eq!(text.as_ref(), "    x = 1;");
        assert_eq!(colors[0].0, 4..5);
        assert_eq!(shown_line("\r\n", &[], 4).0.as_ref(), " ");
    }

    #[test]
    fn shortens_marker_labels() {
        assert_eq!(
            short_label("1feea95a9fe7844957b56dc38907ca1014710440"),
            "1feea95"
        );
        assert_eq!(short_label("HEAD"), "HEAD");
        assert_eq!(short_label(""), "");
    }
}
