//! Diffs in a large dialog, side by side or unified, with syntax colors:
//! for a commit, one file of it, a working-tree change, or a local history
//! version.

use std::path::Path;

use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::diff::{Diff, DiffFile, DiffMode, DiffState};
use gpui_kit::component::{ActiveTheme as _, Sizable as _, WindowExt as _, h_flex, v_flex};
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

/// What Apply does with the resolved text.
pub type OnResolved = std::rc::Rc<dyn Fn(String, &mut Window, &mut App)>;

/// A file with merge conflicts: each conflict gets Accept Current (yours),
/// Accept Incoming (theirs) and Accept Both; Apply hands the resolved text
/// to `on_apply`. False when the text has no conflict markers that read.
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
    let title: SharedString = format!(
        "Resolve {count} conflict{} in {rel}",
        if count == 1 { "" } else { "s" }
    )
    .into();
    window.open_dialog(cx, move |dialog, window, _| {
        let viewport = window.viewport_size();
        let width = (viewport.width - px(80.)).max(px(480.));
        let height = (viewport.height - px(260.)).max(px(240.));
        let diff = Diff::new(&state);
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
                    .child(div().h(height).child(diff))
                    .child(buttons),
            )
    });
    true
}

#[cfg(test)]
mod tests {
    use gpui_kit::component::diff::DiffFile;

    use super::patch_of;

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
