//! The lines changed since the last commit: the gutter's marks, the jumps
//! between them (Next Change, Previous Change) and Rollback Lines.
//!
//! The file is compared, line by line, with its text in HEAD, as JetBrains
//! does: lines that are staged but not committed stay marked.

use std::ops::Range;
use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui_kit::component::WindowExt as _;
use gpui_kit::component::input::{GutterDecoration, RopeExt as _};
use gpui_kit::*;
use similar::{Algorithm, DiffOp, capture_diff_slices_deadline};

use super::EditorPane;
use super::encoding::FileEncoding;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Added,
    Modified,
    Deleted,
}

/// A block of changed lines: `old` in HEAD's text, `new` in the file's, as
/// line indices.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hunk {
    pub old: Range<usize>,
    pub new: Range<usize>,
}

impl Hunk {
    pub fn kind(&self) -> Kind {
        if self.old.is_empty() {
            Kind::Added
        } else if self.new.is_empty() {
            Kind::Deleted
        } else {
            Kind::Modified
        }
    }
}

/// Lines with their own line ends, so that joining them gives the text back.
fn lines(text: &str) -> Vec<&str> {
    text.split_inclusive('\n').collect()
}

/// The blocks in which `text` differs from `base`. Past `deadline` the diff
/// is coarser, never wrong.
pub fn hunks(base: &str, text: &str, deadline: Option<Instant>) -> Vec<Hunk> {
    let (old, new) = (lines(base), lines(text));
    let mut hunks: Vec<Hunk> = Vec::new();
    for op in capture_diff_slices_deadline(Algorithm::Myers, &old, &new, deadline) {
        if matches!(op, DiffOp::Equal { .. }) {
            continue;
        }
        let (old, new) = (op.old_range(), op.new_range());
        match hunks.last_mut() {
            Some(last) if last.old.end == old.start && last.new.end == new.start => {
                last.old.end = old.end;
                last.new.end = new.end;
            }
            _ => hunks.push(Hunk { old, new }),
        }
    }
    hunks
}

/// Where each line of `text` starts, in bytes.
fn line_starts(text: &str) -> Vec<usize> {
    std::iter::once(0)
        .chain(text.match_indices('\n').map(|(at, _)| at + 1))
        .collect()
}

/// The marks for the gutter: byte ranges of `text`'s changed lines; a
/// deletion is the empty range where the lines were.
pub fn marks(text: &str, hunks: &[Hunk]) -> Vec<(Range<usize>, Kind)> {
    let starts = line_starts(text);
    let start_of = |line: usize| starts.get(line).copied().unwrap_or(text.len());
    hunks
        .iter()
        .map(|hunk| {
            let start = start_of(hunk.new.start);
            (start..start_of(hunk.new.end), hunk.kind())
        })
        .collect()
}

/// The block the caret's line `row` is in. A deletion is between two lines
/// and counts for both.
pub fn hunk_at(hunks: &[Hunk], row: usize) -> Option<&Hunk> {
    hunks.iter().find(|hunk| {
        if hunk.new.is_empty() {
            row == hunk.new.start || row + 1 == hunk.new.start
        } else {
            hunk.new.contains(&row)
        }
    })
}

/// `text` with `hunk`'s lines as they are in `base`.
pub fn reverted(base: &str, text: &str, hunk: &Hunk) -> String {
    let (old, new) = (lines(base), lines(text));
    let mut out = String::with_capacity(text.len());
    out.extend(new[..hunk.new.start.min(new.len())].iter().copied());
    out.extend(old[hunk.old.clone()].iter().copied());
    out.extend(new[hunk.new.end.min(new.len())..].iter().copied());
    out
}

/// The change to jump to from the caret at `cursor`: the next one after it,
/// or the previous one before it, round the file's end. `starts` sorted.
pub fn target(starts: &[usize], cursor: usize, forward: bool) -> Option<usize> {
    let next = if forward {
        starts.iter().find(|start| **start > cursor)
    } else {
        starts.iter().rev().find(|start| **start < cursor)
    };
    next.or(if forward {
        starts.first()
    } else {
        starts.last()
    })
    .copied()
}

impl EditorPane {
    /// Reads the tab's file as committed, then marks its changed lines.
    pub(super) fn load_base(&mut self, id: u64, cx: &mut Context<Self>) {
        let Some(tab) = self.tabs.iter().find(|t| t.id == id) else {
            return;
        };
        // Too large to diff while typing, or text git stores in another
        // encoding: lines would never match.
        if tab.large || tab.image_only || tab.encoding != FileEncoding::default() {
            return;
        }
        let path = tab.path.clone();
        let base = cx.background_spawn(async move { crate::git::head_text(&path) });
        cx.spawn(async move |this, cx| {
            let base = base.await;
            this.update(cx, |this, cx| {
                if let Some(tab) = this.tabs.iter_mut().find(|t| t.id == id) {
                    tab.base = base.map(Arc::from);
                    this.refresh_changes(id, cx);
                }
            })
            .ok();
        })
        .detach();
    }

    /// Marks the lines that differ from the committed text, a moment after
    /// typing stops. Between two refreshes the widget keeps the marks on
    /// their lines.
    pub(super) fn refresh_changes(&mut self, id: u64, cx: &mut Context<Self>) {
        let Some(tab) = self.tabs.iter_mut().find(|t| t.id == id) else {
            return;
        };
        let Some(base) = tab.base.clone() else {
            tab.changes.clear(cx);
            return;
        };
        let (rope, version) = (tab.state.read(cx).text().clone(), tab.version);
        let extra = crate::themes::extra(cx);
        let colors = [extra.git_added, extra.git_modified, extra.git_deleted];
        tab.changes_task = cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(250))
                .await;
            let found = cx
                .background_spawn(async move {
                    let text = rope.to_string();
                    let deadline = Instant::now() + Duration::from_millis(100);
                    marks(&text, &hunks(&base, &text, Some(deadline)))
                })
                .await;
            this.update(cx, |this, cx| {
                let Some(tab) = this
                    .tabs
                    .iter()
                    .find(|t| t.id == id && t.version == version)
                else {
                    return;
                };
                let marks = found
                    .into_iter()
                    .map(|(range, kind)| {
                        let color = match kind {
                            Kind::Added => colors[0],
                            Kind::Modified => colors[1],
                            Kind::Deleted => colors[2],
                        };
                        GutterDecoration::new(range).with_color(color)
                    })
                    .collect();
                tab.changes.set(marks, cx);
            })
            .ok();
        });
    }

    /// The commit HEAD is at. When it moves (a commit, a switch, a pull),
    /// every tab compares with the new one.
    pub fn set_git_head(&mut self, oid: Option<String>, cx: &mut Context<Self>) {
        let known = self.git_head.replace(oid.clone());
        if known.is_none() || known == Some(oid) {
            return;
        }
        let ids: Vec<u64> = self.tabs.iter().map(|t| t.id).collect();
        for id in ids {
            self.load_base(id, cx);
        }
    }

    /// Marks again in the theme's colors, which a mark keeps from when it
    /// was set.
    pub(super) fn recolor_changes(&mut self, cx: &mut Context<Self>) {
        let ids: Vec<u64> = self.tabs.iter().map(|t| t.id).collect();
        for id in ids {
            self.refresh_changes(id, cx);
        }
    }

    pub(super) fn go_to_change(
        &mut self,
        forward: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(tab) = self.tabs.get(self.active) else {
            return;
        };
        let mut starts: Vec<usize> = tab
            .changes
            .get_ranges(cx)
            .into_iter()
            .map(|range| range.start)
            .collect();
        starts.sort_unstable();
        starts.dedup();
        let cursor = tab.state.read(cx).cursor();
        let Some(offset) = target(&starts, cursor, forward) else {
            window.push_notification("No changes since the last commit in this file.", cx);
            return;
        };
        tab.state.update(cx, |state, cx| {
            let position = state.text().offset_to_position(offset);
            state.set_cursor_position(position, window, cx);
        });
    }

    /// Puts the changed lines at the caret, or in the selection, back as
    /// they were committed. One edit: Undo brings them back.
    pub(super) fn rollback_lines(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let ix = self.active;
        let Some(tab) = self.tabs.get(ix) else {
            return;
        };
        if tab.read_only || tab.image_only {
            window.push_notification("This file is read-only here.", cx);
            return;
        }
        if tab.conflict || tab.deleted {
            window.push_notification(
                "The file changed on disk: reload it (or keep yours) first.",
                cx,
            );
            return;
        }
        let Some(base) = tab.base.clone() else {
            window.push_notification("This file has no committed version to go back to.", cx);
            return;
        };
        let text = tab.text(cx);
        let rows = {
            let state = tab.state.read(cx);
            let selected = state.selected_range();
            let row = |offset: usize| state.text().offset_to_position(offset).line as usize;
            row(selected.start)..=row(selected.end)
        };
        let found = hunks(
            &base,
            &text,
            Some(Instant::now() + Duration::from_millis(200)),
        );
        let picked: Vec<&Hunk> = found
            .iter()
            .filter(|hunk| {
                rows.clone()
                    .any(|row| hunk_at(std::slice::from_ref(*hunk), row).is_some())
            })
            .collect();
        if picked.is_empty() {
            window.push_notification("These lines are as committed.", cx);
            return;
        }
        let mut out = text;
        // The last block first: the earlier ones' lines stay where they are.
        for hunk in picked.iter().rev() {
            out = reverted(&base, &out, hunk);
        }
        self.replace_all(ix, &out, false, window, cx);
    }
}

#[cfg(test)]
mod tests {
    // Not `super::*`: that brings GPUI's `test` attribute along.
    use super::{Hunk, Kind, hunk_at, hunks, marks, reverted, target};

    const BASE: &str = "one\ntwo\nthree\nfour\n";

    #[test]
    fn finds_added_changed_and_deleted_lines() {
        let added = hunks(BASE, "one\ntwo\nnew\nthree\nfour\n", None);
        assert_eq!(
            added,
            [Hunk {
                old: 2..2,
                new: 2..3
            }]
        );
        assert_eq!(added[0].kind(), Kind::Added);
        let changed = hunks(BASE, "one\nTWO\nthree\nfour\n", None);
        assert_eq!(
            changed,
            [Hunk {
                old: 1..2,
                new: 1..2
            }]
        );
        assert_eq!(changed[0].kind(), Kind::Modified);
        let deleted = hunks(BASE, "one\nfour\n", None);
        assert_eq!(
            deleted,
            [Hunk {
                old: 1..3,
                new: 1..1
            }]
        );
        assert_eq!(deleted[0].kind(), Kind::Deleted);
        assert!(hunks(BASE, BASE, None).is_empty());
        // The first line, the last one, and one that lost its line end.
        assert_eq!(hunks(BASE, "ONE\ntwo\nthree\nfour\n", None)[0].new, 0..1);
        assert_eq!(hunks(BASE, "one\ntwo\nthree\nFOUR\n", None)[0].new, 3..4);
        assert_eq!(hunks(BASE, "one\ntwo\nthree\nfour", None)[0].new, 3..4);
        // A new file: everything is added.
        assert_eq!(
            hunks("", "a\nb\n", None),
            [Hunk {
                old: 0..0,
                new: 0..2
            }]
        );
    }

    #[test]
    fn marks_lines_and_where_lines_went() {
        let text = "one\nTWO\nthree\nfour\n";
        let found = hunks(BASE, text, None);
        assert_eq!(marks(text, &found), [(4..8, Kind::Modified)]);
        // Deleted lines: an empty range where they were.
        let text = "one\nfour\n";
        assert_eq!(
            marks(text, &hunks(BASE, text, None)),
            [(4..4, Kind::Deleted)]
        );
        // Deleted at the end of the file.
        let text = "one\ntwo\n";
        assert_eq!(
            marks(text, &hunks(BASE, text, None)),
            [(8..8, Kind::Deleted)]
        );
    }

    #[test]
    fn the_caret_finds_its_block() {
        let found = hunks(BASE, "one\nfour\n", None);
        // A deletion between lines 0 and 1 counts for both.
        assert!(hunk_at(&found, 0).is_some());
        assert!(hunk_at(&found, 1).is_some());
        assert!(hunk_at(&found, 2).is_none());
        let found = hunks(BASE, "one\nTWO\nthree\nfour\n", None);
        assert!(hunk_at(&found, 1).is_some());
        assert!(hunk_at(&found, 0).is_none());
    }

    #[test]
    fn rolling_back_every_block_gives_the_committed_text() {
        for text in [
            "zero\none\nTWO\nfour\nfive",
            "one\nfour\n",
            "",
            "one\ntwo\nthree\nfour\nmore\n",
            "x\n",
        ] {
            let found = hunks(BASE, text, None);
            let mut out = text.to_string();
            // From the last block up, so the earlier ones' lines stay put.
            for hunk in found.iter().rev() {
                out = reverted(BASE, &out, hunk);
            }
            assert_eq!(out, BASE, "from {text:?}");
        }
    }

    #[test]
    fn jumps_to_the_next_and_previous_change() {
        let starts = [10, 40, 90];
        assert_eq!(target(&starts, 0, true), Some(10));
        assert_eq!(target(&starts, 10, true), Some(40));
        assert_eq!(target(&starts, 95, true), Some(10));
        assert_eq!(target(&starts, 50, false), Some(40));
        assert_eq!(target(&starts, 5, false), Some(90));
        assert_eq!(target(&[], 5, true), None);
    }
}
