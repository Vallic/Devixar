//! The Local History dialog: the stored versions of a file (or of the files
//! in a folder) on the left, the selected one compared with the file as it
//! is now on the right, and a button to put that version back.

use std::path::PathBuf;

use gpui_kit::component::button::Button;
use gpui_kit::component::diff::{Diff, DiffFile, DiffMode, DiffState};
use gpui_kit::component::{ActiveTheme as _, Sizable as _, WindowExt as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::local_history::{self, Version};

pub struct LocalHistoryView {
    root: PathBuf,
    /// A folder lists the versions of every file in it.
    folder: bool,
    versions: Vec<Version>,
    selected: Option<usize>,
    diff: Entity<DiffState>,
    message: Option<SharedString>,
    scroll: UniformListScrollHandle,
}

pub fn open(root: PathBuf, path: PathBuf, window: &mut Window, cx: &mut App) {
    let folder = path.is_dir();
    let versions = if folder {
        local_history::versions_under(&root, &path)
    } else {
        local_history::versions(&root, &path)
    };
    let rel = path
        .strip_prefix(&root)
        .unwrap_or(&path)
        .display()
        .to_string();
    let title: SharedString = if rel.is_empty() {
        "Local History".into()
    } else {
        format!("Local History: {rel}").into()
    };
    let view = cx.new(|cx| {
        let diff = cx.new(|cx| DiffState::new(Vec::new(), cx).with_mode(DiffMode::Split));
        let mut view = LocalHistoryView {
            root,
            folder,
            versions,
            selected: None,
            diff,
            message: None,
            scroll: UniformListScrollHandle::new(),
        };
        view.select(0, cx);
        view
    });
    window.open_dialog(cx, move |dialog, window, _| {
        let viewport = window.viewport_size();
        dialog
            .title(title.clone())
            .w((viewport.width - px(80.)).max(px(560.)))
            .margin_top(px(40.))
            .child(
                div()
                    .h((viewport.height - px(200.)).max(px(260.)))
                    .child(view.clone()),
            )
    });
}

impl LocalHistoryView {
    fn select(&mut self, ix: usize, cx: &mut Context<Self>) {
        let Some(version) = self.versions.get(ix) else {
            return;
        };
        self.selected = Some(ix);
        let current = if version.path.exists() {
            version.path.clone()
        } else {
            PathBuf::from("/dev/null")
        };
        let rel = version
            .path
            .strip_prefix(&self.root)
            .unwrap_or(&version.path)
            .to_string_lossy()
            .to_string();
        let files = crate::git::files_patch(&version.copy, &current)
            .map_err(|err| err.to_string())
            .and_then(|patch| {
                DiffFile::parse(&relabel(&patch, &rel)).map_err(|err| err.message().to_string())
            });
        match files {
            Ok(files) => {
                let language = crate::languages::Languages::global(cx)
                    .for_path(&version.path)
                    .map(|l| l.grammar().to_string());
                let files: Vec<DiffFile> = files
                    .into_iter()
                    .map(|f| match &language {
                        Some(language) => f.with_language(language.clone()),
                        None => f,
                    })
                    .collect();
                self.message = files.is_empty().then(|| "Same as the file now.".into());
                self.diff.update(cx, |diff, cx| diff.set_files(files, cx));
            }
            Err(err) => self.message = Some(err.into()),
        }
        cx.notify();
    }

    fn restore(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(version) = self.selected.and_then(|ix| self.versions.get(ix)).cloned() else {
            return;
        };
        // The file as it is now becomes a version too, so a restore can be undone.
        let days = crate::settings::Settings::global(cx)
            .local_history_days
            .max(1);
        local_history::record(&self.root, &version.path, days);
        let result = std::fs::read(&version.copy).and_then(|bytes| {
            if let Some(dir) = version.path.parent() {
                std::fs::create_dir_all(dir)?;
            }
            crate::safe_write::write(&version.path, bytes)
        });
        match result {
            Ok(()) => {
                window.push_notification(format!("Restored {}", version.path.display()), cx);
                window.close_dialog(cx);
            }
            Err(err) => window.push_notification(format!("Could not restore: {err}"), cx),
        }
    }

    fn render_row(&self, ix: usize, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let version = &self.versions[ix];
        let selected = self.selected == Some(ix);
        let rel = version
            .path
            .strip_prefix(&self.root)
            .unwrap_or(&version.path)
            .display()
            .to_string();
        v_flex()
            .id(("history-version", ix))
            .w_full()
            .h(px(if self.folder { 44. } else { 30. }))
            .justify_center()
            .px_2()
            .rounded(theme.radius)
            .cursor_pointer()
            .when(selected, |row| row.bg(theme.list_active))
            .when(!selected, |row| row.hover(|s| s.bg(theme.list_hover)))
            .child(div().text_sm().child(local_history::label(version.time)))
            .when(self.folder, |row| {
                row.child(
                    div()
                        .text_xs()
                        .truncate()
                        .text_color(theme.muted_foreground)
                        .child(rel),
                )
            })
            .on_click(cx.listener(move |this, _, _, cx| this.select(ix, cx)))
            .into_any_element()
    }
}

/// Puts the project path in place of the stored copy's path in the patch
/// headers, so the diff is titled with the file's name.
fn relabel(patch: &str, rel: &str) -> String {
    patch
        .lines()
        .map(|line| {
            if line.starts_with("diff --git ") {
                format!("diff --git a/{rel} b/{rel}")
            } else if line.starts_with("--- ") && line != "--- /dev/null" {
                format!("--- a/{rel}")
            } else if line.starts_with("+++ ") && line != "+++ /dev/null" {
                format!("+++ b/{rel}")
            } else {
                line.to_string()
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
        + "\n"
}

impl Render for LocalHistoryView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        if self.versions.is_empty() {
            return div()
                .p_4()
                .text_sm()
                .text_color(theme.muted_foreground)
                .child(
                    "No versions yet. A version is kept each time the file is saved or changed on disk; \
                     how many days they are kept is set in Settings → Version Control.",
                )
                .into_any_element();
        }
        let list = crate::scrollbar::list(
            uniform_list(
                "history-versions",
                self.versions.len(),
                cx.processor(|this, range: std::ops::Range<usize>, _, cx| {
                    range.map(|ix| this.render_row(ix, cx)).collect()
                }),
            )
            .track_scroll(&self.scroll)
            .size_full(),
            &self.scroll,
        );
        let right = v_flex()
            .size_full()
            .gap_2()
            .child(
                h_flex()
                    .justify_between()
                    .child(
                        div()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child("Left: this version. Right: the file now."),
                    )
                    .child(
                        Button::new("history-restore")
                            .label("Restore This Version")
                            .small()
                            .outline()
                            .on_click(cx.listener(|this, _, window, cx| this.restore(window, cx))),
                    ),
            )
            .child(div().flex_1().min_h_0().map(|this| {
                match &self.message {
                    Some(message) => this
                        .p_4()
                        .text_sm()
                        .text_color(theme.muted_foreground)
                        .child(message.clone()),
                    None => this.child(Diff::new(&self.diff)),
                }
            }));
        h_flex()
            .size_full()
            .gap_3()
            .child(v_flex().w(px(280.)).h_full().flex_none().child(list))
            .child(div().flex_1().min_w_0().h_full().child(right))
            .into_any_element()
    }
}
