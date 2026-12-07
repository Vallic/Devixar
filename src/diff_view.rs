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
fn files(patch: &str, cx: &App) -> Result<Vec<DiffFile>, String> {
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
