//! A list of places in files that stays open in the bottom area, grouped
//! by file: the Problems the language servers report (Alt+6) and the
//! usages Find Usages found. Up and Down choose, Enter or a click opens.

use std::ops::Range;
use std::path::PathBuf;

use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

actions!(locations, [SelectPrevious, SelectNext, OpenSelected]);

const CONTEXT: &str = "Locations";

pub fn init(cx: &mut App) {
    let context = Some(CONTEXT);
    crate::keymap::bind_built_in(
        cx,
        [
            KeyBinding::new("up", SelectPrevious, context),
            KeyBinding::new("down", SelectNext, context),
            KeyBinding::new("enter", OpenSelected, context),
        ],
    );
}

/// What a place is marked with.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mark {
    None,
    Error,
    Warning,
}

/// A place in a file and what the list says of it. Line and column are
/// 0-based.
#[derive(Clone, Debug, PartialEq)]
pub struct Place {
    pub path: PathBuf,
    pub line: u32,
    pub column: u32,
    pub text: String,
    pub mark: Mark,
}

pub enum LocationsEvent {
    Open {
        path: PathBuf,
        line: u32,
        column: u32,
    },
    Hide,
}

#[derive(Clone, Debug, PartialEq)]
enum Row {
    /// A file, with how many of the places are in it.
    File(PathBuf, usize),
    /// A place, by its number.
    Place(usize),
}

/// The list's rows: each file once, before its places, in their order.
fn rows(places: &[Place]) -> Vec<Row> {
    let mut rows: Vec<Row> = Vec::new();
    let mut header = None;
    for (ix, place) in places.iter().enumerate() {
        let same = ix > 0 && places[ix - 1].path == place.path;
        if !same {
            header = Some(rows.len());
            rows.push(Row::File(place.path.clone(), 0));
        }
        if let Some(Row::File(_, count)) = header.and_then(|at| rows.get_mut(at)) {
            *count += 1;
        }
        rows.push(Row::Place(ix));
    }
    rows
}

/// The row of a place `step` places before or after the selected `row`.
fn stepped(rows: &[Row], row: Option<usize>, step: isize) -> Option<usize> {
    let places: Vec<usize> = rows
        .iter()
        .enumerate()
        .filter_map(|(ix, row)| matches!(row, Row::Place(_)).then_some(ix))
        .collect();
    let at = row.and_then(|row| places.iter().position(|ix| *ix == row));
    let next = match at {
        Some(at) => (at as isize + step).clamp(0, places.len() as isize - 1) as usize,
        None if step < 0 => places.len().checked_sub(1)?,
        None => 0,
    };
    places.get(next).copied()
}

pub struct LocationsPanel {
    name: &'static str,
    /// What the header says of the list: "12 usages of “total”".
    title: SharedString,
    /// What is shown when the list is empty.
    empty: SharedString,
    root: PathBuf,
    places: Vec<Place>,
    rows: Vec<Row>,
    selected: Option<usize>,
    scroll: UniformListScrollHandle,
    focus_handle: FocusHandle,
}

impl EventEmitter<LocationsEvent> for LocationsPanel {}

impl Focusable for LocationsPanel {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl LocationsPanel {
    pub fn new(
        name: &'static str,
        empty: impl Into<SharedString>,
        root: PathBuf,
        cx: &mut Context<Self>,
    ) -> Self {
        Self {
            name,
            title: SharedString::default(),
            empty: empty.into(),
            root,
            places: Vec::new(),
            rows: Vec::new(),
            selected: None,
            scroll: UniformListScrollHandle::new(),
            focus_handle: cx.focus_handle(),
        }
    }

    /// Shows `places`, files in the order they come. The selection stays
    /// on the place it was on when that is still there.
    pub fn set(
        &mut self,
        title: impl Into<SharedString>,
        places: Vec<Place>,
        cx: &mut Context<Self>,
    ) {
        let was = self.selected_place().cloned();
        self.title = title.into();
        self.rows = rows(&places);
        self.places = places;
        self.selected = was.and_then(|was| {
            self.rows.iter().position(
                |row| matches!(row, Row::Place(ix) if self.places[*ix].path == was.path && self.places[*ix].line == was.line && self.places[*ix].text == was.text),
            )
        });
        cx.notify();
    }

    fn selected_place(&self) -> Option<&Place> {
        match self.rows.get(self.selected?)? {
            Row::Place(ix) => self.places.get(*ix),
            Row::File(..) => None,
        }
    }

    fn move_selection(&mut self, step: isize, cx: &mut Context<Self>) {
        self.selected = stepped(&self.rows, self.selected, step);
        if let Some(row) = self.selected {
            self.scroll.scroll_to_item(row, ScrollStrategy::Nearest);
        }
        cx.notify();
    }

    fn open(&mut self, row: usize, cx: &mut Context<Self>) {
        self.selected = Some(row);
        if let Some(place) = self.selected_place() {
            cx.emit(LocationsEvent::Open {
                path: place.path.clone(),
                line: place.line,
                column: place.column,
            });
        }
        cx.notify();
    }

    fn render_row(&self, ix: usize, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        match &self.rows[ix] {
            Row::File(path, count) => h_flex()
                .id(("location", ix))
                .h(px(24.))
                .px_2()
                .gap_2()
                .text_sm()
                .child(
                    Icon::new(crate::file_icons::icon(path))
                        .small()
                        .text_color(crate::file_icons::color(path, theme)),
                )
                .child(crate::editor::reference(&self.root, path, None))
                .child(
                    div()
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .child(format!("{count}")),
                )
                .into_any_element(),
            Row::Place(place) => {
                let place = &self.places[*place];
                let selected = self.selected == Some(ix);
                let mark = match place.mark {
                    Mark::Error => Some((IconName::CircleX, theme.danger)),
                    Mark::Warning => Some((IconName::TriangleAlert, theme.warning)),
                    Mark::None => None,
                };
                h_flex()
                    .id(("location", ix))
                    .h(px(24.))
                    .pl_6()
                    .pr_2()
                    .gap_2()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .cursor_pointer()
                    .when(selected, |row| row.bg(theme.list_active))
                    .when(!selected, |row| row.hover(|s| s.bg(theme.list_hover)))
                    .on_click(cx.listener(move |this, _, _, cx| this.open(ix, cx)))
                    .children(mark.map(|(icon, color)| Icon::new(icon).small().text_color(color)))
                    .child(
                        div()
                            .flex_none()
                            .min_w(px(36.))
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child(format!("{}", place.line + 1)),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_xs()
                            .when(place.mark == Mark::None, |text| {
                                text.font_family(theme.mono_font_family.clone())
                            })
                            .child(place.text.clone()),
                    )
                    .into_any_element()
            }
        }
    }
}

impl Render for LocationsPanel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let header = h_flex()
            .h(px(32.))
            .flex_none()
            .px_2()
            .gap_2()
            .border_b_1()
            .border_color(theme.border)
            .bg(theme.tab_bar)
            .child(
                div()
                    .text_sm()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(self.name),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child(self.title.clone()),
            )
            .child(div().flex_1())
            .child(
                Button::new("locations-hide")
                    .icon(IconName::Minus)
                    .ghost()
                    .xsmall()
                    .tooltip("Hide")
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(LocationsEvent::Hide))),
            );
        let body = if self.rows.is_empty() {
            div()
                .p_3()
                .text_sm()
                .text_color(theme.muted_foreground)
                .child(self.empty.clone())
                .into_any_element()
        } else {
            crate::scrollbar::list(
                uniform_list(
                    "locations",
                    self.rows.len(),
                    cx.processor(|this, range: Range<usize>, _, cx| {
                        range.map(|ix| this.render_row(ix, cx)).collect()
                    }),
                )
                .track_scroll(&self.scroll)
                .size_full(),
                &self.scroll,
            )
            .into_any_element()
        };
        v_flex()
            .key_context(CONTEXT)
            .track_focus(&self.focus_handle)
            .on_action(cx.listener(|this, _: &SelectPrevious, _, cx| this.move_selection(-1, cx)))
            .on_action(cx.listener(|this, _: &SelectNext, _, cx| this.move_selection(1, cx)))
            .on_action(cx.listener(|this, _: &OpenSelected, _, cx| {
                if let Some(row) = this.selected {
                    this.open(row, cx);
                }
            }))
            .size_full()
            .bg(theme.background)
            .child(header)
            .child(div().flex_1().min_h_0().child(body))
    }
}

/// The places as "path:line" lines, for tests and for copying.
#[cfg(test)]
fn listed(root: &std::path::Path, places: &[Place]) -> Vec<String> {
    rows(places)
        .iter()
        .map(|row| match row {
            Row::File(path, count) => {
                format!("{} ({count})", crate::editor::reference(root, path, None))
            }
            Row::Place(ix) => format!("  {}: {}", places[*ix].line + 1, places[*ix].text),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::{Mark, Place, listed, rows, stepped};
    use std::path::{Path, PathBuf};

    fn place(path: &str, line: u32, text: &str) -> Place {
        Place {
            path: PathBuf::from(path),
            line,
            column: 0,
            text: text.into(),
            mark: Mark::None,
        }
    }

    #[test]
    fn groups_places_by_file() {
        let places = [
            place("/work/src/cart.ts", 4, "total(items)"),
            place("/work/src/cart.ts", 9, "return total;"),
            place("/work/app.js", 0, "import { total }"),
        ];
        assert_eq!(
            listed(Path::new("/work"), &places),
            [
                "src/cart.ts (2)",
                "  5: total(items)",
                "  10: return total;",
                "app.js (1)",
                "  1: import { total }",
            ]
        );
        assert!(rows(&[]).is_empty());
    }

    #[test]
    fn the_selection_steps_over_file_rows() {
        let places = [
            place("/a", 0, "x"),
            place("/a", 1, "y"),
            place("/b", 0, "z"),
        ];
        let rows = rows(&places);
        // Rows: /a, x, y, /b, z.
        assert_eq!(stepped(&rows, None, 1), Some(1));
        assert_eq!(stepped(&rows, Some(1), 1), Some(2));
        assert_eq!(stepped(&rows, Some(2), 1), Some(4));
        assert_eq!(stepped(&rows, Some(4), 1), Some(4));
        assert_eq!(stepped(&rows, Some(4), -1), Some(2));
        assert_eq!(stepped(&rows, Some(1), -1), Some(1));
        assert_eq!(stepped(&rows, None, -1), Some(4));
        assert_eq!(stepped(&[], None, 1), None);
    }
}
