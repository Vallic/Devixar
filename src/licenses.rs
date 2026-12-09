//! Settings → About → Open-Source Licenses: every component linked into
//! Devixar, with its license and license text. build.rs collects them from
//! `cargo metadata` for the target being built.

use std::sync::OnceLock;

use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::{ActiveTheme as _, Sizable as _, WindowExt as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use serde::Deserialize;

static DATA: &str = include_str!(concat!(env!("OUT_DIR"), "/licenses.json"));

#[derive(Deserialize)]
pub struct Licenses {
    pub components: Vec<Component>,
    texts: Vec<String>,
}

#[derive(Clone, Deserialize)]
pub struct Component {
    pub name: String,
    pub version: String,
    pub license: String,
    pub repository: String,
    /// License file name and index into `texts`.
    files: Vec<(String, usize)>,
}

pub fn licenses() -> &'static Licenses {
    static PARSED: OnceLock<Licenses> = OnceLock::new();
    PARSED.get_or_init(|| {
        serde_json::from_str(DATA).unwrap_or_else(|err| {
            log::warn!("licenses.json: {err}");
            Licenses {
                components: Vec::new(),
                texts: Vec::new(),
            }
        })
    })
}

impl Licenses {
    /// Distinct license expressions, most used first.
    pub fn summary(&self) -> Vec<(String, usize)> {
        let mut counts: Vec<(String, usize)> = Vec::new();
        for c in &self.components {
            match counts.iter_mut().find(|(l, _)| *l == c.license) {
                Some((_, n)) => *n += 1,
                None => counts.push((c.license.clone(), 1)),
            }
        }
        counts.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
        counts
    }

    fn text(&self, component: &Component) -> String {
        if component.files.is_empty() {
            let source = if component.repository.is_empty() {
                String::new()
            } else {
                format!(" See {}.", component.repository)
            };
            return format!(
                "Licensed under {}. The package ships no license file.{source}",
                component.license
            );
        }
        component
            .files
            .iter()
            .filter_map(|(file, ix)| Some(format!("── {file} ──\n\n{}", self.texts.get(*ix)?)))
            .collect::<Vec<_>>()
            .join("\n\n")
    }
}

actions!(licenses, [SelectPreviousComponent, SelectNextComponent]);

pub fn init(cx: &mut App) {
    let inner = Some("Licenses > Input");
    crate::keymap::bind_built_in(
        cx,
        [
            KeyBinding::new("up", SelectPreviousComponent, inner),
            KeyBinding::new("down", SelectNextComponent, inner),
        ],
    );
}

struct LicensesView {
    filter: Entity<InputState>,
    visible: Vec<usize>,
    selected: usize,
    list: UniformListScrollHandle,
    text: ScrollHandle,
    _subscription: Subscription,
}

impl LicensesView {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let filter =
            cx.new(|cx| InputState::new(window, cx).placeholder("Filter by name or license"));
        let subscription = cx.subscribe(&filter, |this: &mut Self, _, event: &InputEvent, cx| {
            if let InputEvent::Change = event {
                this.apply_filter(cx);
            }
        });
        let mut view = Self {
            filter,
            visible: Vec::new(),
            selected: 0,
            list: UniformListScrollHandle::new(),
            text: ScrollHandle::new(),
            _subscription: subscription,
        };
        view.visible = (0..licenses().components.len()).collect();
        view
    }

    fn apply_filter(&mut self, cx: &mut Context<Self>) {
        let query = self.filter.read(cx).value().to_lowercase();
        self.visible = licenses()
            .components
            .iter()
            .enumerate()
            .filter(|(_, c)| {
                query.is_empty()
                    || c.name.to_lowercase().contains(&query)
                    || c.license.to_lowercase().contains(&query)
            })
            .map(|(ix, _)| ix)
            .collect();
        self.select(0, cx);
    }

    fn select(&mut self, pos: usize, cx: &mut Context<Self>) {
        self.selected = pos.min(self.visible.len().saturating_sub(1));
        self.list
            .scroll_to_item(self.selected, ScrollStrategy::Nearest);
        self.text.set_offset(point(px(0.), px(0.)));
        cx.notify();
    }
}

impl Render for LicensesView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let data = licenses();
        let theme = cx.theme();
        let height = (window.viewport_size().height - px(260.)).clamp(px(260.), px(640.));
        let current = self
            .visible
            .get(self.selected)
            .and_then(|&ix| data.components.get(ix));
        let list = crate::scrollbar::list(
            uniform_list(
                "license-components",
                self.visible.len(),
                cx.processor(|this, range: std::ops::Range<usize>, _, cx| {
                    let theme = cx.theme();
                    range
                        .filter_map(|pos| {
                            let component = licenses().components.get(*this.visible.get(pos)?)?;
                            Some(
                                v_flex()
                                    .id(("license", pos))
                                    .w_full()
                                    .h(px(40.))
                                    .justify_center()
                                    .px_2()
                                    .whitespace_nowrap()
                                    .overflow_hidden()
                                    .when(pos == this.selected, |row| row.bg(theme.list_active))
                                    .hover(|row| row.bg(theme.list_hover))
                                    .child(
                                        div().text_sm().text_ellipsis().child(format!(
                                            "{} {}",
                                            component.name, component.version
                                        )),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_ellipsis()
                                            .text_color(theme.muted_foreground)
                                            .child(component.license.clone()),
                                    )
                                    .on_click(
                                        cx.listener(move |this, _, _, cx| this.select(pos, cx)),
                                    ),
                            )
                        })
                        .collect()
                }),
            )
            .track_scroll(&self.list)
            .size_full(),
            &self.list,
        );
        let text = current.map(|c| data.text(c)).unwrap_or_default();
        let header = current.map(|c| {
            v_flex()
                .gap_0p5()
                .pb_2()
                .child(
                    div()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(format!("{} {}", c.name, c.version)),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .child(c.license.clone()),
                )
                .when(!c.repository.is_empty(), |this| {
                    let url = c.repository.clone();
                    this.child(
                        div()
                            .id("license-repo")
                            .text_xs()
                            .text_color(theme.link)
                            .cursor_pointer()
                            .child(url.clone())
                            .on_click(move |_, _, cx| cx.open_url(&url)),
                    )
                })
        });
        v_flex()
            .key_context("Licenses")
            .on_action(cx.listener(|this, _: &SelectPreviousComponent, _, cx| {
                this.select(this.selected.saturating_sub(1), cx)
            }))
            .on_action(cx.listener(|this, _: &SelectNextComponent, _, cx| {
                this.select(this.selected + 1, cx)
            }))
            .gap_2()
            .child(Input::new(&self.filter).small().cleanable(true))
            .child(
                h_flex()
                    .h(height)
                    .gap_3()
                    .child(
                        div()
                            .flex_none()
                            .w(px(300.))
                            .h_full()
                            .border_1()
                            .border_color(theme.border)
                            .rounded(theme.radius)
                            .child(list),
                    )
                    .child(
                        div()
                            .id("license-text")
                            .flex_1()
                            .min_w_0()
                            .h_full()
                            .overflow_y_scroll()
                            .track_scroll(&self.text)
                            .p_3()
                            .border_1()
                            .border_color(theme.border)
                            .rounded(theme.radius)
                            .children(header)
                            .child(
                                div()
                                    .w_full()
                                    .text_xs()
                                    .font_family(theme.mono_font_family.clone())
                                    .whitespace_normal()
                                    .child(text),
                            ),
                    ),
            )
    }
}

/// The licenses dialog, on top of Settings.
pub fn open(window: &mut Window, cx: &mut App) {
    let view = cx.new(|cx| LicensesView::new(window, cx));
    let filter = view.read(cx).filter.clone();
    let count = licenses().components.len();
    window.open_dialog(cx, move |dialog, _, _| {
        dialog
            .title(format!("Open-Source Licenses · {count} components"))
            .w(px(1000.))
            .margin_top(px(40.))
            .child(view.clone())
    });
    filter.update(cx, |filter, cx| filter.focus(window, cx));
}

#[cfg(test)]
mod tests {
    use super::licenses;

    #[test]
    fn the_list_is_built_in() {
        let data = licenses();
        assert!(
            data.components.len() > 100,
            "{} components",
            data.components.len()
        );
        let kit = data
            .components
            .iter()
            .find(|c| c.name == "gpui-component")
            .expect("gpui-component");
        assert!(kit.license.contains("Apache-2.0"));
        assert!(!data.text(kit).is_empty());
        assert!(data.components.iter().all(|c| c.name != "devixar"));
        assert!(!data.summary().is_empty());
    }
}
