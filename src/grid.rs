//! A grid of text cells on GPUI Kit's table, for CSV files and query
//! results: sortable (numbers as numbers), filterable, resizable columns,
//! numbers right-aligned, NULL dimmed, cells and rows copied with Ctrl+C and
//! the context menu.

use std::cmp::Ordering;

use gpui_kit::component::ActiveTheme as _;
use gpui_kit::component::menu::PopupMenu;
use gpui_kit::component::table::{Column, ColumnSort, DataTable, TableDelegate, TableState};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

actions!(grid, [CopyCell, CopyRow]);

pub const CONTEXT: &str = "Grid";

pub fn init(cx: &mut App) {
    crate::keymap::bind_built_in(
        cx,
        [
            KeyBinding::new("ctrl-c", CopyCell, Some(CONTEXT)),
            KeyBinding::new("ctrl-shift-c", CopyRow, Some(CONTEXT)),
        ],
    );
}

/// The cells, and which of them are shown in what order.
pub struct Grid {
    columns: Vec<SharedString>,
    rows: Vec<Vec<SharedString>>,
    numeric: Vec<bool>,
    widths: Vec<Pixels>,
    /// The rows shown, filtered and sorted, as indexes into `rows`.
    order: Vec<usize>,
    filter: String,
    sort: Option<(usize, ColumnSort)>,
    /// Cells shown dimmed: a database's NULL.
    null: Option<SharedString>,
}

impl Grid {
    /// `char_width` is about one character of the interface font, for
    /// column widths.
    pub fn new(
        columns: Vec<SharedString>,
        mut rows: Vec<Vec<SharedString>>,
        char_width: Pixels,
    ) -> Self {
        let count = columns
            .len()
            .max(rows.iter().map(Vec::len).max().unwrap_or(0));
        let mut columns = columns;
        while columns.len() < count {
            columns.push(format!("{}", columns.len() + 1).into());
        }
        for row in &mut rows {
            row.resize(count, SharedString::default());
        }
        let numeric = (0..count)
            .map(|col| {
                let mut values = rows
                    .iter()
                    .map(|r| r[col].trim())
                    .filter(|v| !v.is_empty())
                    .peekable();
                values.peek().is_some() && values.take(1000).all(|v| v.parse::<f64>().is_ok())
            })
            .collect();
        let widths = (0..count)
            .map(|col| {
                let longest = rows
                    .iter()
                    .take(500)
                    .map(|r| r[col].chars().count())
                    .chain(std::iter::once(columns[col].chars().count() + 2))
                    .max()
                    .unwrap_or(0);
                char_width * (longest.clamp(3, 48) as f32) + px(20.)
            })
            .collect();
        let order = (0..rows.len()).collect();
        Self {
            columns,
            rows,
            numeric,
            widths,
            order,
            filter: String::new(),
            sort: None,
            null: None,
        }
    }

    /// Cells reading `text` (a database's NULL) are dimmed.
    pub fn null_as(mut self, text: impl Into<SharedString>) -> Self {
        self.null = Some(text.into());
        self
    }

    pub fn rows(&self) -> usize {
        self.rows.len()
    }

    pub fn columns(&self) -> usize {
        self.columns.len()
    }

    /// Rows shown after the filter.
    pub fn shown(&self) -> usize {
        self.order.len()
    }

    /// Shows only the rows with a cell containing `filter` (any case).
    pub fn set_filter(&mut self, filter: &str) {
        self.filter = filter.trim().to_lowercase();
        self.reorder();
    }

    fn reorder(&mut self) {
        let filter = &self.filter;
        self.order = (0..self.rows.len())
            .filter(|&ix| {
                filter.is_empty()
                    || self.rows[ix]
                        .iter()
                        .any(|cell| cell.to_lowercase().contains(filter.as_str()))
            })
            .collect();
        let Some((col, sort)) = self.sort else { return };
        let (rows, numeric) = (&self.rows, self.numeric[col]);
        let compare = |a: &usize, b: &usize| {
            let (a, b) = (&rows[*a][col], &rows[*b][col]);
            if numeric {
                let number = |v: &str| v.trim().parse::<f64>().ok();
                match (number(a), number(b)) {
                    (Some(a), Some(b)) => a.partial_cmp(&b).unwrap_or(Ordering::Equal),
                    // Empty cells last.
                    (Some(_), None) => Ordering::Less,
                    (None, Some(_)) => Ordering::Greater,
                    (None, None) => Ordering::Equal,
                }
            } else {
                natural(a, b)
            }
        };
        match sort {
            ColumnSort::Ascending => self.order.sort_by(compare),
            ColumnSort::Descending => self.order.sort_by(|a, b| compare(b, a)),
            ColumnSort::Default => {}
        }
    }

    pub fn column_names(&self) -> &[SharedString] {
        &self.columns
    }

    /// The rows shown, filtered and in their order.
    pub fn shown_rows(&self) -> impl Iterator<Item = &[SharedString]> {
        self.order.iter().map(|&ix| self.rows[ix].as_slice())
    }

    /// The cell at a shown row.
    pub fn cell(&self, row: usize, col: usize) -> Option<&SharedString> {
        self.rows.get(*self.order.get(row)?)?.get(col)
    }

    /// A shown row, its cells separated by tabs (as spreadsheets paste them).
    pub fn row_text(&self, row: usize) -> Option<String> {
        let cells = self.rows.get(*self.order.get(row)?)?;
        Some(
            cells
                .iter()
                .map(|c| c.replace(['\t', '\n'], " "))
                .collect::<Vec<_>>()
                .join("\t"),
        )
    }
}

/// Case-insensitive, with runs of digits compared as numbers: "file2" before "file10".
fn natural(a: &str, b: &str) -> Ordering {
    let (mut a, mut b) = (a.chars().peekable(), b.chars().peekable());
    loop {
        match (a.peek().copied(), b.peek().copied()) {
            (None, None) => return Ordering::Equal,
            (None, Some(_)) => return Ordering::Less,
            (Some(_), None) => return Ordering::Greater,
            (Some(x), Some(y)) if x.is_ascii_digit() && y.is_ascii_digit() => {
                let digits = |it: &mut std::iter::Peekable<std::str::Chars>| {
                    let mut s = String::new();
                    while let Some(c) = it.peek().copied().filter(char::is_ascii_digit) {
                        s.push(c);
                        it.next();
                    }
                    s
                };
                let (x, y) = (digits(&mut a), digits(&mut b));
                let (xt, yt) = (x.trim_start_matches('0'), y.trim_start_matches('0'));
                let order = xt.len().cmp(&yt.len()).then_with(|| xt.cmp(yt));
                if order != Ordering::Equal {
                    return order;
                }
            }
            (Some(x), Some(y)) => {
                let order = x.to_lowercase().cmp(y.to_lowercase());
                if order != Ordering::Equal {
                    return order;
                }
                a.next();
                b.next();
            }
        }
    }
}

pub struct GridDelegate {
    pub grid: Grid,
}

impl TableDelegate for GridDelegate {
    fn columns_count(&self, _: &App) -> usize {
        self.grid.columns.len()
    }

    fn rows_count(&self, _: &App) -> usize {
        self.grid.order.len()
    }

    fn column(&self, col: usize, _: &App) -> Column {
        let column = Column::new(
            SharedString::from(format!("c{col}")),
            self.grid.columns[col].clone(),
        )
        .width(self.grid.widths[col])
        .min_width(px(40.))
        .sortable()
        .resizable(true);
        if self.grid.numeric[col] {
            column.text_right()
        } else {
            column
        }
    }

    fn perform_sort(
        &mut self,
        col: usize,
        sort: ColumnSort,
        _: &mut Window,
        cx: &mut Context<TableState<Self>>,
    ) {
        self.grid.sort = Some((col, sort));
        self.grid.reorder();
        cx.notify();
    }

    fn fit_column(
        &mut self,
        col: usize,
        _: &mut Window,
        cx: &mut Context<TableState<Self>>,
    ) -> Option<Pixels> {
        let longest = self
            .grid
            .order
            .iter()
            .take(5000)
            .map(|&r| self.grid.rows[r][col].chars().count())
            .max()
            .unwrap_or(0);
        let longest = longest.max(self.grid.columns[col].chars().count() + 2);
        Some(cx.theme().font_size * 0.6 * longest.min(200) as f32)
    }

    fn context_menu(
        &mut self,
        _: usize,
        menu: PopupMenu,
        _: &mut Window,
        _: &mut Context<TableState<Self>>,
    ) -> PopupMenu {
        menu.menu("Copy Cell", Box::new(CopyCell))
            .menu("Copy Row", Box::new(CopyRow))
    }

    fn render_td(
        &mut self,
        row: usize,
        col: usize,
        _: &mut Window,
        cx: &mut Context<TableState<Self>>,
    ) -> impl IntoElement {
        let value = self.grid.cell(row, col).cloned().unwrap_or_default();
        let null = self.grid.null.as_ref().is_some_and(|null| *null == value);
        // One line: a line break in a value shows as ↵.
        let text: SharedString = if value.contains('\n') {
            value.replace("\r\n", "\n").replace('\n', " ↵ ").into()
        } else {
            value
        };
        div()
            .w_full()
            .truncate()
            .when(self.grid.numeric[col], |this| this.text_right())
            .when(null, |this| {
                this.text_color(cx.theme().muted_foreground).italic()
            })
            .child(text)
    }

    fn cell_label(&self, row: usize, col: usize, _: &App) -> Option<SharedString> {
        self.grid.cell(row, col).cloned()
    }

    fn cell_text(&self, row: usize, col: usize, _: &App) -> String {
        self.grid
            .cell(row, col)
            .map(|c| c.to_string())
            .unwrap_or_default()
    }
}

/// A new table for `grid`.
pub fn table(grid: Grid, window: &mut Window, cx: &mut App) -> Entity<TableState<GridDelegate>> {
    cx.new(|cx| {
        TableState::new(GridDelegate { grid }, window, cx)
            .cell_selectable(true)
            .row_header(true)
            .col_movable(false)
    })
}

/// Puts other cells in a table made by [`table`].
pub fn replace(table: &Entity<TableState<GridDelegate>>, grid: Grid, cx: &mut App) {
    table.update(cx, |table, cx| {
        let (filter, sort) = (
            table.delegate().grid.filter.clone(),
            table.delegate().grid.sort,
        );
        let mut grid = grid;
        grid.filter = filter;
        if sort.is_some_and(|(col, _)| col < grid.columns.len()) {
            grid.sort = sort;
        }
        grid.reorder();
        table.delegate_mut().grid = grid;
        table.refresh(cx);
    });
}

/// The table, with copying.
pub fn render(table: &Entity<TableState<GridDelegate>>) -> impl IntoElement {
    let (cell, row) = (table.downgrade(), table.downgrade());
    div()
        .key_context(CONTEXT)
        .size_full()
        .on_action(move |_: &CopyCell, _, cx| {
            let Some(table) = cell.upgrade() else { return };
            let state = table.read(cx);
            let at = state.right_clicked_cell().or_else(|| state.selected_cell());
            let at = at.or_else(|| Some((state.right_clicked_row().or(state.selected_row())?, 0)));
            if let Some(value) = at.and_then(|(r, c)| state.delegate().grid.cell(r, c)) {
                cx.write_to_clipboard(ClipboardItem::new_string(value.to_string()));
            }
        })
        .on_action(move |_: &CopyRow, _, cx| {
            let Some(table) = row.upgrade() else { return };
            let state = table.read(cx);
            let at = state
                .right_clicked_row()
                .or(state.selected_row())
                .or_else(|| state.selected_cell().map(|(r, _)| r));
            if let Some(text) = at.and_then(|r| state.delegate().grid.row_text(r)) {
                cx.write_to_clipboard(ClipboardItem::new_string(text));
            }
        })
        .child(DataTable::new(table).stripe(true).bordered(false))
}

#[cfg(test)]
mod tests {
    use super::{Grid, natural};
    use gpui_kit::component::table::ColumnSort;
    use gpui_kit::{SharedString, px};
    use std::cmp::Ordering;

    fn grid(rows: &[&[&str]]) -> Grid {
        let rows = rows
            .iter()
            .map(|r| {
                r.iter()
                    .map(|c| SharedString::from(c.to_string()))
                    .collect()
            })
            .collect();
        Grid::new(vec!["name".into(), "qty".into()], rows, px(7.))
    }

    #[test]
    fn numbers_sort_as_numbers_and_text_naturally() {
        let mut g = grid(&[&["file10", "10"], &["File2", "9"], &["file1", ""], &["x"]]);
        assert!(g.numeric[1] && !g.numeric[0]);
        g.sort = Some((1, ColumnSort::Ascending));
        g.reorder();
        let qty: Vec<&str> = (0..g.shown())
            .map(|r| g.cell(r, 1).unwrap().as_ref())
            .collect();
        assert_eq!(qty, ["9", "10", "", ""]);
        g.sort = Some((0, ColumnSort::Descending));
        g.reorder();
        assert_eq!(g.cell(0, 0).unwrap().as_ref(), "x");
        assert_eq!(natural("File2", "file10"), Ordering::Less);
        // Short rows are padded.
        assert_eq!(g.row_text(0).unwrap(), "x\t");
    }

    #[test]
    fn the_filter_matches_any_cell_in_any_case() {
        let mut g = grid(&[&["Apple", "1"], &["pear", "2"], &["PINEAPPLE", "3"]]);
        g.set_filter("apple");
        assert_eq!(g.shown(), 2);
        g.set_filter("");
        assert_eq!(g.shown(), 3);
    }
}
