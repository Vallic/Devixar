//! Diffs in a large dialog, side by side or unified, with syntax colors:
//! for a commit, one file of it, a working-tree change, or a local history
//! version.

use std::cell::Cell;
use std::path::Path;
use std::rc::Rc;

use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::diff::{
    Diff, DiffConflictResolution, DiffFile, DiffLinePosition, DiffMode, DiffSide, DiffState,
};
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Sizable as _, WindowExt as _, h_flex, v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::languages::Languages;

/// Parses `patch` and gives each file its language, for syntax colors.
pub(crate) fn files(patch: &str, cx: &App) -> Result<Vec<DiffFile>, String> {
    let files = DiffFile::parse(patch)
        .map_err(|err| format!("Could not read the diff: {}", err.message()))?;
    let languages = Languages::global(cx);
    Ok(files
        .into_iter()
        .map(
            |file| match languages.for_path(Path::new(file.path().as_ref())) {
                Some(language) => file.with_language(language.grammar().to_string()),
                None => file,
            },
        )
        .collect())
}

/// The longest a comparison of two texts may take; past it the diff is
/// coarser, not wrong.
const DIFF_TIMEOUT: std::time::Duration = std::time::Duration::from_millis(500);

/// A patch between two texts, for [`open`]: `name` gives it its file name
/// and so its syntax colors. Line ends are compared as LF. Empty when the
/// texts are the same.
pub fn patch_of(name: &str, old: &str, new: &str) -> String {
    let old = old.replace("\r\n", "\n");
    let new = new.replace("\r\n", "\n");
    if old == new {
        return String::new();
    }
    similar::TextDiff::configure()
        .algorithm(similar::Algorithm::Myers)
        .timeout(DIFF_TIMEOUT)
        .diff_lines(&old, &new)
        .unified_diff()
        .context_radius(3)
        .header(&format!("a/{name}"), &format!("b/{name}"))
        .to_string()
}

/// Opens `patch` in a dialog titled `title`.
pub fn open(title: impl Into<SharedString>, patch: &str, window: &mut Window, cx: &mut App) {
    let title = title.into();
    let files = match files(patch, cx) {
        Ok(files) => files,
        Err(err) => {
            window.push_notification(err, cx);
            return;
        }
    };
    let empty = files.is_empty();
    let state = cx.new(|cx| DiffState::new(files, cx).with_mode(DiffMode::Split));
    window.open_dialog(cx, move |dialog, window, cx| {
        let viewport = window.viewport_size();
        let width = (viewport.width - px(80.)).max(px(480.));
        let height = (viewport.height - px(200.)).max(px(240.));
        let theme = cx.theme();
        let mode = state.read(cx).mode();
        let mode_button = |id: &'static str, label: &'static str, target: DiffMode| {
            let state = state.clone();
            Button::new(id)
                .label(label)
                .small()
                .when_else(mode == target, |b| b.primary(), |b| b.ghost())
                .on_click(move |_, _, cx| state.update(cx, |state, cx| state.set_mode(target, cx)))
        };
        let step = |id: &'static str, icon: IconName, tooltip: &'static str, next: bool| {
            let state = state.clone();
            Button::new(id)
                .icon(icon)
                .ghost()
                .small()
                .tooltip(tooltip)
                .on_click(move |_, _, cx| {
                    state.update(cx, |state, cx| {
                        if next {
                            state.next_change(cx)
                        } else {
                            state.previous_change(cx)
                        }
                    })
                })
        };
        let toolbar = h_flex()
            .gap_1()
            .child(mode_button("diff-split", "Side by Side", DiffMode::Split))
            .child(mode_button("diff-unified", "Unified", DiffMode::Unified))
            .child(div().w(px(12.)))
            .child(step(
                "diff-prev",
                IconName::ArrowUp,
                "Previous change",
                false,
            ))
            .child(step("diff-next", IconName::ArrowDown, "Next change", true));
        let body = if empty {
            div()
                .p_4()
                .text_sm()
                .text_color(theme.muted_foreground)
                .child("No differences.")
                .into_any_element()
        } else {
            div().h(height).child(Diff::new(&state)).into_any_element()
        };
        dialog
            .title(title.clone())
            .w(width)
            .margin_top(px(40.))
            .child(v_flex().gap_2().child(toolbar).child(body))
    });
}

/// Whether `text` has a git conflict: a `<<<<<<<` line and a `>>>>>>>`
/// line after it.
pub fn has_conflict_markers(text: &str) -> bool {
    let mut lines = text.lines();
    lines.any(|line| line.starts_with("<<<<<<<")) && lines.any(|line| line.starts_with(">>>>>>>"))
}

/// What Apply does with the resolved text.
pub type OnResolved = std::rc::Rc<dyn Fn(String, &mut Window, &mut App)>;

/// Scrolls to conflict `ix` with a couple of lines above it, so its
/// "Current change" heading shows too.
fn scroll_to_conflict(state: &Entity<DiffState>, rel: &str, ix: usize, cx: &mut App) {
    state.update(cx, |state, cx| {
        let Some(conflict) = state
            .files()
            .first()
            .and_then(|file| file.conflicts().get(ix))
        else {
            return;
        };
        let start = conflict.lines().start;
        let candidates = [
            start.saturating_sub(2),
            start.saturating_sub(1),
            conflict.current_lines().start,
            conflict.incoming_lines().start,
        ];
        if let Some(position) = candidates
            .into_iter()
            .filter(|line| *line >= 1)
            .map(|line| DiffLinePosition::new(rel.to_string(), DiffSide::Modified, line))
            .find(|position| state.has_line(position))
        {
            state.scroll_to_line(position, cx);
        }
    });
}

/// The first conflict after `from` (wrapping) that has no side chosen yet.
fn next_unresolved(state: &DiffState, rel: &str, count: usize, from: usize) -> Option<usize> {
    (1..=count)
        .map(|step| (from + step) % count)
        .find(|ix| state.conflict_resolution(rel, *ix).is_none())
}

/// A conflict marker's label, shortened: a commit hash to 7 characters.
fn short_label(label: &str) -> String {
    let label = label.trim();
    if label.len() > 12 && label.chars().all(|c| c.is_ascii_hexdigit()) {
        label[..7].to_string()
    } else if label.chars().count() > 30 {
        format!("{}…", label.chars().take(29).collect::<String>())
    } else {
        label.to_string()
    }
}

/// A file with merge conflicts: each conflict gets Accept Current (yours),
/// Accept Incoming (theirs) and Accept Both; Apply hands the resolved text
/// to `on_apply`. False when the text has no conflict markers that read.
///
/// The commands are in a bar above the diff, for the conflict in focus: the
/// diff's own ones sit at the right end of its rows, which are as wide as
/// the longest line and so often out of sight.
pub fn open_conflicts(
    rel: String,
    text: &str,
    on_apply: OnResolved,
    window: &mut Window,
    cx: &mut App,
) -> bool {
    let file = match DiffFile::parse_conflicts(rel.clone(), text) {
        Ok(file) if !file.conflicts().is_empty() => file,
        _ => return false,
    };
    let count = file.conflicts().len();
    let file = match Languages::global(cx).for_path(Path::new(&rel)) {
        Some(language) => file.with_language(language.grammar().to_string()),
        None => file,
    };
    let state = cx.new(|cx| DiffState::new([file], cx));
    scroll_to_conflict(&state, &rel, 0, cx);
    // The conflict the bar's commands act on. Outside the dialog's builder,
    // which runs every frame.
    let current = Rc::new(Cell::new(0usize));
    let title: SharedString = format!(
        "Resolve {count} conflict{} in {rel}",
        if count == 1 { "" } else { "s" }
    )
    .into();
    window.open_dialog(cx, move |dialog, window, cx| {
        let viewport = window.viewport_size();
        let width = (viewport.width - px(80.)).max(px(480.));
        let height = (viewport.height - px(300.)).max(px(240.));
        let diff = Diff::new(&state);
        let ix = current.get().min(count - 1);
        let (resolution, resolved, current_label, incoming_label) = {
            let diff_state = state.read(cx);
            let conflict = &diff_state.files()[0].conflicts()[ix];
            let resolved = (0..count)
                .filter(|ix| diff_state.conflict_resolution(&rel, *ix).is_some())
                .count();
            (
                diff_state.conflict_resolution(&rel, ix),
                resolved,
                short_label(conflict.current_label()),
                short_label(conflict.incoming_label()),
            )
        };
        let theme = cx.theme();

        let go = |id: &'static str, icon: IconName, tooltip: &'static str, step: isize| {
            let (state, rel, current) = (state.clone(), rel.clone(), current.clone());
            Button::new(id)
                .icon(icon)
                .ghost()
                .small()
                .tooltip(tooltip)
                .disabled(count < 2)
                .on_click(move |_, _, cx| {
                    let ix = (current.get() as isize + step).rem_euclid(count as isize) as usize;
                    current.set(ix);
                    scroll_to_conflict(&state, &rel, ix, cx);
                })
        };
        // Chooses a side for the conflict in focus, then moves on to the next
        // one still open.
        let choose = |id: &'static str,
                      label: String,
                      side: Option<DiffConflictResolution>,
                      primary: bool| {
            let (state, rel, current) = (state.clone(), rel.clone(), current.clone());
            Button::new(id)
                .label(label)
                .small()
                .when_else(primary, |b| b.primary(), |b| b.outline())
                .on_click(move |_, _, cx| {
                    let ix = current.get();
                    state.update(cx, |state, cx| state.resolve_conflict(&rel, ix, side, cx));
                    if side.is_some()
                        && let Some(next) = next_unresolved(state.read(cx), &rel, count, ix)
                    {
                        current.set(next);
                        scroll_to_conflict(&state, &rel, next, cx);
                    }
                })
        };
        // The same side for every conflict at once.
        let choose_all = |id: &'static str, label: &'static str, side: DiffConflictResolution| {
            let (state, rel) = (state.clone(), rel.clone());
            Button::new(id)
                .label(label)
                .small()
                .ghost()
                .on_click(move |_, _, cx| {
                    state.update(cx, |state, cx| {
                        for ix in 0..count {
                            state.resolve_conflict(&rel, ix, Some(side), cx);
                        }
                    })
                })
        };

        let mut bar = h_flex()
            .w_full()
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
        bar = match resolution {
            Some(side) => {
                let chosen = match side {
                    DiffConflictResolution::Current => "Current change accepted",
                    DiffConflictResolution::Incoming => "Incoming change accepted",
                    _ => "Both changes accepted",
                };
                bar.child(div().text_sm().text_color(theme.success).child(chosen))
                    .child(choose("conflict-undo", "Undo".into(), None, false))
            }
            None => bar
                .child(choose(
                    "conflict-current",
                    format!("Accept Current ({current_label})"),
                    Some(DiffConflictResolution::Current),
                    true,
                ))
                .child(choose(
                    "conflict-incoming",
                    format!("Accept Incoming ({incoming_label})"),
                    Some(DiffConflictResolution::Incoming),
                    true,
                ))
                .child(choose(
                    "conflict-both",
                    "Accept Both".into(),
                    Some(DiffConflictResolution::Both),
                    false,
                )),
        };
        let bar = bar
            .child(div().flex_1())
            .child(
                div()
                    .text_sm()
                    .text_color(theme.muted_foreground)
                    .child(format!("{resolved} of {count} resolved")),
            )
            .when(count > 1, |bar| {
                bar.child(choose_all(
                    "conflicts-all-current",
                    "All Current",
                    DiffConflictResolution::Current,
                ))
                .child(choose_all(
                    "conflicts-all-incoming",
                    "All Incoming",
                    DiffConflictResolution::Incoming,
                ))
            });

        let (state, rel, on_apply) = (state.clone(), rel.clone(), on_apply.clone());
        // A plain dialog draws no buttons of its own.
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
                        "Choose a side for every conflict first"
                    } else {
                        "Write the result into the file and git add it"
                    })
                    .on_click(
                        move |_, window, cx| match state.read(cx).resolved_text(&rel) {
                            Some(text) => {
                                window.close_dialog(cx);
                                on_apply(text, window, cx);
                            }
                            None => window
                                .push_notification("Choose a side for every conflict first.", cx),
                        },
                    ),
            );
        dialog
            .title(title.clone())
            .w(width)
            .margin_top(px(40.))
            .child(
                v_flex()
                    .gap_2()
                    .child(bar)
                    .child(div().h(height).child(diff))
                    .child(buttons),
            )
    });
    true
}

#[cfg(test)]
mod tests {
    use gpui_kit::component::diff::DiffFile;

    use super::{has_conflict_markers, patch_of, short_label};

    #[test]
    fn finds_conflict_markers() {
        assert!(has_conflict_markers(
            "a\n<<<<<<< HEAD\nx\n=======\ny\n>>>>>>> b\n"
        ));
        assert!(!has_conflict_markers(">>>>>>> b\n<<<<<<< HEAD\n"));
        assert!(!has_conflict_markers("plain\n"));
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

    #[test]
    fn reads_conflict_markers() {
        let text = "a\n<<<<<<< HEAD\nmine\n=======\ntheirs\n>>>>>>> feature\nb\n";
        let file = DiffFile::parse_conflicts("x.txt", text).unwrap();
        assert_eq!(file.conflicts().len(), 1);
        assert!(
            DiffFile::parse_conflicts("x.txt", "plain\n")
                .unwrap()
                .conflicts()
                .is_empty()
        );
    }

    #[test]
    fn a_patch_between_two_texts() {
        assert_eq!(patch_of("a.rs", "x\ny\n", "x\r\ny\r\n"), "");
        let patch = patch_of("src/a.rs", "one\ntwo\nthree\n", "one\n2\nthree\n");
        assert!(patch.contains("-two\n+2\n"), "{patch}");
        let files = DiffFile::parse(&patch).unwrap();
        assert_eq!(files.len(), 1);
        assert_eq!(files[0].path().as_ref(), "src/a.rs");
    }
}
