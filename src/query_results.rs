//! A query's rows under its .sql file's text: in a grid that filters,
//! sorts and copies, saved or copied as CSV or as INSERT statements.

use std::path::PathBuf;
use std::time::Duration;

use gpui_kit::assets::IconName;
use gpui_kit::component::ActiveTheme as _;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::notification::Notification;
use gpui_kit::component::table::TableState;
use gpui_kit::component::{Sizable as _, WindowExt as _, h_flex, v_flex};
use gpui_kit::*;

use crate::db::Kind;
use crate::grid::{self, Grid, GridDelegate};

/// What a statement gave: its rows and where they came from.
pub struct Results {
    pub columns: Vec<String>,
    pub rows: Vec<Vec<String>>,
    /// Rows past the output limit were left out.
    pub cut: bool,
    pub kind: Kind,
    pub sql: String,
    pub connection: String,
    pub elapsed: Duration,
}

/// The pane's close button was clicked.
pub struct CloseResults;

impl EventEmitter<CloseResults> for ResultsView {}

pub struct ResultsView {
    table: Entity<TableState<GridDelegate>>,
    filter: Entity<InputState>,
    kind: Kind,
    /// The table the rows came from, as the query names it: where INSERT
    /// statements put them.
    source: Option<String>,
    connection: String,
    elapsed: Duration,
    cut: bool,
    /// Where Save As starts.
    dir: PathBuf,
    _subscription: Subscription,
}

impl ResultsView {
    pub fn new(
        results: &Results,
        dir: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let filter = cx.new(|cx| InputState::new(window, cx).placeholder("Filter rows"));
        let subscription = cx.subscribe(&filter, |this: &mut Self, filter, event, cx| {
            if let InputEvent::Change = event {
                let text = filter.read(cx).value().to_string();
                this.table.update(cx, |table, cx| {
                    table.delegate_mut().grid.set_filter(&text);
                    table.refresh(cx);
                });
                cx.notify();
            }
        });
        let table = grid::table(Self::grid(results, cx), window, cx);
        Self {
            table,
            filter,
            kind: results.kind,
            source: crate::db::source_table(&results.sql),
            connection: results.connection.clone(),
            elapsed: results.elapsed,
            cut: results.cut,
            dir,
            _subscription: subscription,
        }
    }

    fn grid(results: &Results, cx: &App) -> Grid {
        let to_shared =
            |row: &[String]| row.iter().map(|c| SharedString::from(c.clone())).collect();
        Grid::new(
            to_shared(&results.columns),
            results.rows.iter().map(|r| to_shared(r)).collect(),
            cx.theme().font_size * 0.6,
        )
        .null_as("NULL")
    }

    /// The rows of the next run. The filter and the sort stay for the same
    /// columns (the query run again), not for others.
    pub fn set(&mut self, results: &Results, window: &mut Window, cx: &mut Context<Self>) {
        let same = self
            .table
            .read(cx)
            .delegate()
            .grid
            .column_names()
            .iter()
            .map(|c| c.as_ref())
            .eq(results.columns.iter().map(String::as_str));
        if !same {
            // Its Change event clears the grid's filter too.
            self.filter
                .update(cx, |filter, cx| filter.set_value("", window, cx));
            self.table.update(cx, |table, _| {
                table.delegate_mut().grid.set_filter("");
            });
        }
        grid::replace(&self.table, Self::grid(results, cx), cx);
        self.kind = results.kind;
        self.source = crate::db::source_table(&results.sql);
        self.connection = results.connection.clone();
        self.elapsed = results.elapsed;
        self.cut = results.cut;
        cx.notify();
    }

    /// The rows shown (filtered and sorted as in the grid), with their
    /// column names.
    fn shown(&self, cx: &App) -> (Vec<String>, Vec<Vec<String>>) {
        let grid = &self.table.read(cx).delegate().grid;
        let strings = |row: &[SharedString]| row.iter().map(ToString::to_string).collect();
        (
            strings(grid.column_names()),
            grid.shown_rows().map(strings).collect(),
        )
    }

    /// The table INSERT statements go into: the one queried, else "result".
    fn target(&self) -> String {
        self.source
            .clone()
            .unwrap_or_else(|| self.kind.quote("result"))
    }

    fn text(&self, format: Format, cx: &App) -> (String, usize) {
        let (columns, rows) = self.shown(cx);
        let text = match format {
            Format::Csv => crate::db::csv_text(&columns, &rows),
            Format::Sql => crate::db::insert_statements(self.kind, &self.target(), &columns, &rows),
        };
        (text, rows.len())
    }

    fn copy(&mut self, format: Format, window: &mut Window, cx: &mut Context<Self>) {
        let (text, count) = self.text(format, cx);
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        window.push_notification(format!("Copied {}.", rows(count)), cx);
    }

    /// Asks where the file goes, in the system's dialog, or in a field
    /// where there is none.
    fn save(&mut self, format: Format, window: &mut Window, cx: &mut Context<Self>) {
        let stem = self
            .source
            .as_deref()
            .map(|s| s.trim_matches(['`', '"']).replace("\".\"", "."))
            .unwrap_or_else(|| "result".into());
        let name = format!("{stem}.{}", format.extension());
        let chosen = cx.prompt_for_new_path(&self.dir, Some(&name));
        let suggested = self.dir.join(&name);
        cx.spawn_in(window, async move |this, cx| {
            let chosen = chosen.await;
            _ = this.update_in(cx, |this, window, cx| match chosen {
                Ok(Ok(Some(path))) => this.write(format, path, window, cx),
                Ok(Ok(None)) => {}
                _ => {
                    let view = cx.entity().downgrade();
                    crate::search::prompt_text(
                        "Save Results As",
                        suggested.to_string_lossy().into_owned(),
                        window,
                        cx,
                        move |path, window, cx| {
                            let path = PathBuf::from(path.trim());
                            if path.as_os_str().is_empty() {
                                return false;
                            }
                            view.update(cx, |this, cx| this.write(format, path, window, cx))
                                .is_ok()
                        },
                    );
                }
            });
        })
        .detach();
    }

    fn write(
        &mut self,
        format: Format,
        path: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (text, count) = self.text(format, cx);
        match std::fs::write(&path, text) {
            Ok(()) => window
                .push_notification(format!("Saved {} to {}.", rows(count), path.display()), cx),
            Err(err) => window.push_notification(
                Notification::error(format!("Could not save {}: {err}", path.display())),
                cx,
            ),
        }
    }
}

#[derive(Clone, Copy)]
enum Format {
    Csv,
    Sql,
}

impl Format {
    fn extension(self) -> &'static str {
        match self {
            Format::Csv => "csv",
            Format::Sql => "sql",
        }
    }
}

fn rows(count: usize) -> String {
    format!("{count} {}", if count == 1 { "row" } else { "rows" })
}

impl Render for ResultsView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let (count, columns, shown) = {
            let grid = &self.table.read(cx).delegate().grid;
            (grid.rows(), grid.columns(), grid.shown())
        };
        let mut counts = if shown == count {
            format!("{} × {columns} columns", rows(count))
        } else {
            format!("{shown} of {} × {columns} columns", rows(count))
        };
        if self.cut {
            counts.push_str(" (cut: too much output)");
        }
        let elapsed = if self.elapsed < Duration::from_secs(1) {
            format!("{} ms", self.elapsed.as_millis())
        } else {
            format!("{:.1} s", self.elapsed.as_secs_f32())
        };
        let into = self.target();
        let view = cx.entity().downgrade();
        v_flex()
            .size_full()
            .bg(theme.background)
            .border_t_1()
            .border_color(theme.border)
            .child(
                h_flex()
                    .flex_none()
                    .h_8()
                    .px_2()
                    .gap_2()
                    .border_b_1()
                    .border_color(theme.border)
                    .text_xs()
                    .child(
                        div()
                            .w(px(200.))
                            .child(Input::new(&self.filter).xsmall().cleanable(true)),
                    )
                    .child(div().text_color(theme.muted_foreground).child(counts))
                    .child(
                        div()
                            .text_color(theme.muted_foreground)
                            .child(format!("{} · {elapsed}", self.connection)),
                    )
                    .child(div().flex_1())
                    .child(
                        Button::new("results-export")
                            .label("Export")
                            .icon(IconName::Download)
                            .xsmall()
                            .ghost()
                            .tooltip("The rows shown: with a filter, only those")
                            .dropdown_menu(move |menu, _, _| {
                                let item = |label: String, format: Format, save: bool| {
                                    let view = view.clone();
                                    PopupMenuItem::new(label).on_click(move |_, window, cx| {
                                        view.update(cx, |view, cx| {
                                            if save {
                                                view.save(format, window, cx)
                                            } else {
                                                view.copy(format, window, cx)
                                            }
                                        })
                                        .ok();
                                    })
                                };
                                menu.item(item("Save as CSV…".into(), Format::Csv, true))
                                    .item(item(
                                        format!("Save as INSERT Statements into {into}…"),
                                        Format::Sql,
                                        true,
                                    ))
                                    .separator()
                                    .item(item("Copy as CSV".into(), Format::Csv, false))
                                    .item(item(
                                        "Copy as INSERT Statements".into(),
                                        Format::Sql,
                                        false,
                                    ))
                            }),
                    )
                    .child(
                        Button::new("results-close")
                            .icon(IconName::Close)
                            .xsmall()
                            .ghost()
                            .tooltip("Close the results")
                            .on_click(cx.listener(|_, _, _, cx| cx.emit(CloseResults))),
                    ),
            )
            .child(div().flex_1().min_h_0().child(grid::render(&self.table)))
    }
}
