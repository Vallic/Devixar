//! Annotate with Git Blame: every line of a file with the commit that last
//! changed it, in a large dialog. Click a line for its commit; Show Diff
//! opens what that commit changed in the file.

use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::Rc;

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{ActiveTheme as _, Sizable as _, WindowExt as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::git::{self, BlameLine};

struct BlameView {
    top: PathBuf,
    rel: String,
    lines: Rc<Vec<BlameLine>>,
    /// 0 for the oldest commit in the file, 1 for the newest.
    age: HashMap<String, f32>,
    selected: Option<usize>,
    scroll: UniformListScrollHandle,
}

impl BlameView {
    fn new(top: PathBuf, rel: String, lines: Vec<BlameLine>, line: Option<usize>) -> Self {
        let mut times: Vec<(i64, String)> = Vec::new();
        for l in lines.iter().filter(|l| l.committed()) {
            if !times.iter().any(|(_, h)| *h == l.hash) {
                times.push((l.time, l.hash.clone()));
            }
        }
        times.sort();
        let count = times.len().max(2) - 1;
        let age = times
            .into_iter()
            .enumerate()
            .map(|(ix, (_, hash))| (hash, ix as f32 / count as f32))
            .collect();
        let scroll = UniformListScrollHandle::new();
        if let Some(line) = line {
            scroll.scroll_to_item(line, ScrollStrategy::Center);
        }
        Self {
            top,
            rel,
            lines: Rc::new(lines),
            age,
            selected: line,
            scroll,
        }
    }
}

impl Render for BlameView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let height = (window.viewport_size().height - px(260.)).max(px(240.));
        let list = crate::scrollbar::list(
            uniform_list(
                "blame-lines",
                self.lines.len(),
                cx.processor(|this, range: std::ops::Range<usize>, _, cx| {
                    let theme = cx.theme();
                    let mono = theme.mono_font_family.clone();
                    range
                        .filter_map(|ix| {
                            let line = this.lines.get(ix)?;
                            let first = ix == 0 || this.lines[ix - 1].hash != line.hash;
                            let tint = this
                                .age
                                .get(&line.hash)
                                .map(|age| theme.primary.opacity(0.05 + 0.25 * age));
                            let note = if !first {
                                String::new()
                            } else if line.committed() {
                                format!("{}  {}", git::date(line.time), line.author)
                            } else {
                                "Not committed yet".to_string()
                            };
                            let selected = this.selected.is_some_and(|s| {
                                this.lines.get(s).is_some_and(|l| l.hash == line.hash)
                            });
                            Some(
                                h_flex()
                                    .id(("blame", ix))
                                    .h(px(20.))
                                    .w_full()
                                    .text_xs()
                                    .when(selected, |row| row.bg(theme.list_active))
                                    .hover(|row| row.bg(theme.list_hover))
                                    .child(
                                        div()
                                            .flex_none()
                                            .w(px(260.))
                                            .h_full()
                                            .px_2()
                                            .flex()
                                            .items_center()
                                            .overflow_hidden()
                                            .whitespace_nowrap()
                                            .text_ellipsis()
                                            .when_some(tint, |d, tint| d.bg(tint))
                                            .text_color(theme.muted_foreground)
                                            .child(note),
                                    )
                                    .child(
                                        div()
                                            .flex_none()
                                            .w(px(52.))
                                            .pr_3()
                                            .text_right()
                                            .text_color(theme.muted_foreground)
                                            .font_family(mono.clone())
                                            .child((ix + 1).to_string()),
                                    )
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .whitespace_nowrap()
                                            .overflow_hidden()
                                            .font_family(mono.clone())
                                            .child(line.text.replace('\t', "    ")),
                                    )
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.selected = Some(ix);
                                        cx.notify();
                                    })),
                            )
                        })
                        .collect()
                }),
            )
            .track_scroll(&self.scroll)
            .size_full(),
            &self.scroll,
        );

        let current = self.selected.and_then(|ix| self.lines.get(ix)).cloned();
        let footer = match current {
            Some(line) if line.committed() => {
                let (top, rel, hash) = (self.top.clone(), self.rel.clone(), line.hash.clone());
                let copy = line.hash.clone();
                h_flex()
                    .gap_3()
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .child(div().text_sm().truncate().child(line.summary.clone()))
                            .child(div().text_xs().text_color(theme.muted_foreground).child(
                                format!(
                                    "{} · {} · {} ({})",
                                    &line.hash[..10.min(line.hash.len())],
                                    line.author,
                                    git::date(line.time),
                                    git::ago(line.time)
                                ),
                            )),
                    )
                    .child(
                        Button::new("blame-copy")
                            .label("Copy Hash")
                            .ghost()
                            .small()
                            .on_click(move |_, _, cx| {
                                cx.write_to_clipboard(ClipboardItem::new_string(copy.clone()));
                            }),
                    )
                    .child(
                        Button::new("blame-diff")
                            .label("Show Diff")
                            .primary()
                            .small()
                            .on_click(move |_, window, cx| {
                                match git::commit_patch(&top, &hash, Some(&rel)) {
                                    Ok(patch) => crate::diff_view::open(
                                        format!("{rel} in {}", &hash[..10.min(hash.len())]),
                                        &patch,
                                        window,
                                        cx,
                                    ),
                                    Err(err) => window.push_notification(err, cx),
                                }
                            }),
                    )
                    .into_any_element()
            }
            Some(_) => div()
                .text_sm()
                .text_color(theme.muted_foreground)
                .child("This line has changed since the last commit.")
                .into_any_element(),
            None => div()
                .text_sm()
                .text_color(theme.muted_foreground)
                .child("Click a line to see its commit.")
                .into_any_element(),
        };
        v_flex()
            .gap_2()
            .child(
                div()
                    .h(height)
                    .border_1()
                    .border_color(theme.border)
                    .rounded(theme.radius)
                    .child(list),
            )
            .child(footer)
    }
}

/// Opens the blame of `rel` (relative to the repository top). `line` is the
/// 0-based line to show first.
pub fn open(
    top: PathBuf,
    rel: String,
    lines: Vec<BlameLine>,
    line: Option<usize>,
    window: &mut Window,
    cx: &mut App,
) {
    let title = format!("{rel}: Git Blame");
    let view = cx.new(|_| BlameView::new(top, rel, lines, line));
    window.open_dialog(cx, move |dialog, window, _| {
        let width = (window.viewport_size().width - px(80.)).max(px(480.));
        dialog
            .title(title.clone())
            .w(width)
            .margin_top(px(40.))
            .child(view.clone())
    });
}
