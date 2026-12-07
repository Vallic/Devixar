//! CSV and TSV files as a table: the delimiter found by looking (comma,
//! semicolon, tab or pipe; changeable), the first row as the header (a
//! toggle), a filter, sorting by column. It follows the text as it is edited.
//! In the text, each column has its own color.

use std::ops::Range;
use std::time::Duration;

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::menu::DropdownMenu as _;
use gpui_kit::component::table::TableState;
use gpui_kit::component::{ActiveTheme as _, Selectable as _, Sizable as _, h_flex, v_flex};
use gpui_kit::*;

use crate::grid::{self, Grid, GridDelegate};

/// Table files, by extension.
pub fn is_table(path: &std::path::Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| matches!(e.to_ascii_lowercase().as_str(), "csv" | "tsv" | "psv"))
}

const DELIMITERS: [(u8, &str); 4] = [
    (b',', "Comma"),
    (b';', "Semicolon"),
    (b'\t', "Tab"),
    (b'|', "Pipe"),
];

/// The delimiter the text uses most consistently over its first lines
/// (outside quotes); a TSV file's is the tab.
pub fn detect_delimiter(text: &str, path: &std::path::Path) -> u8 {
    if path
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("tsv"))
    {
        return b'\t';
    }
    if path
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("psv"))
    {
        return b'|';
    }
    let sample: String = text.chars().take(64 * 1024).collect();
    let mut best = (b',', 0usize);
    for (delimiter, _) in DELIMITERS {
        let rows = parse(&sample, delimiter, 30);
        let rows = &rows[..rows.len().saturating_sub(1).max(1).min(rows.len())];
        let Some(first) = rows.first().map(Vec::len).filter(|n| *n > 1) else {
            continue;
        };
        // Rows that agree with the first, weighted by how many columns.
        let agree = rows.iter().filter(|r| r.len() == first).count();
        let score = agree * first;
        if score > best.1 {
            best = (delimiter, score);
        }
    }
    best.0
}

/// Rows of fields, RFC 4180: quoted fields may hold the delimiter, line
/// breaks and doubled quotes. At most `limit` rows.
pub fn parse(text: &str, delimiter: u8, limit: usize) -> Vec<Vec<String>> {
    let mut rows = Vec::new();
    let mut row = Vec::new();
    let mut field = Vec::new();
    let bytes = text.as_bytes();
    let (mut i, mut quoted, mut was_quoted) = (0, false, false);
    while i < bytes.len() && rows.len() < limit {
        let b = bytes[i];
        if quoted {
            if b == b'"' {
                if bytes.get(i + 1) == Some(&b'"') {
                    field.push(b'"');
                    i += 1;
                } else {
                    quoted = false;
                }
            } else {
                field.push(b);
            }
        } else if b == b'"' && field.is_empty() && !was_quoted {
            quoted = true;
            was_quoted = true;
        } else if b == delimiter {
            row.push(String::from_utf8_lossy(&std::mem::take(&mut field)).into_owned());
            was_quoted = false;
        } else if b == b'\n' || b == b'\r' {
            if b == b'\r' && bytes.get(i + 1) == Some(&b'\n') {
                i += 1;
            }
            row.push(String::from_utf8_lossy(&std::mem::take(&mut field)).into_owned());
            was_quoted = false;
            // A blank line is no row.
            if !(row.len() == 1 && row[0].is_empty()) {
                rows.push(std::mem::take(&mut row));
            } else {
                row.clear();
            }
        } else {
            field.push(b);
        }
        i += 1;
    }
    if (!field.is_empty() || !row.is_empty() || was_quoted) && rows.len() < limit {
        row.push(String::from_utf8_lossy(&field).into_owned());
        rows.push(row);
    }
    rows
}

/// The fields of the text by column, for coloring: (byte range, column).
/// Nothing for texts over `max` bytes.
pub fn column_ranges(text: &str, delimiter: u8, max: usize) -> Vec<(Range<usize>, usize)> {
    if text.len() > max {
        return Vec::new();
    }
    let bytes = text.as_bytes();
    let mut out = Vec::new();
    let (mut start, mut col, mut quoted) = (0, 0, false);
    for (i, &b) in bytes.iter().enumerate() {
        if b == b'"' {
            quoted = !quoted;
        } else if !quoted && (b == delimiter || b == b'\n') {
            let end = if b == b'\n' && i > 0 && bytes[i - 1] == b'\r' {
                i - 1
            } else {
                i
            };
            if start < end {
                out.push((start..end, col));
            }
            col = if b == b'\n' { 0 } else { col + 1 };
            start = i + 1;
        }
    }
    if start < bytes.len() {
        out.push((start..bytes.len(), col));
    }
    out
}

/// Most rows shown; the rest are counted.
const MAX_ROWS: usize = 1_000_000;

pub struct CsvView {
    path: std::path::PathBuf,
    table: Entity<TableState<GridDelegate>>,
    filter: Entity<InputState>,
    text: String,
    delimiter: u8,
    /// Chosen in the toolbar, not found by looking.
    delimiter_chosen: bool,
    header: bool,
    /// Rows past [`MAX_ROWS`] not shown.
    cut: bool,
    parse_task: Task<()>,
    _subscription: Subscription,
}

impl CsvView {
    pub fn new(
        path: &std::path::Path,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let filter = cx.new(|cx| InputState::new(window, cx).placeholder("Filter rows"));
        let subscription = cx.subscribe(
            &filter,
            |this: &mut Self, filter, event: &InputEvent, cx| {
                if let InputEvent::Change = event {
                    let text = filter.read(cx).value().to_string();
                    this.table.update(cx, |table, cx| {
                        table.delegate_mut().grid.set_filter(&text);
                        table.refresh(cx);
                    });
                    cx.notify();
                }
            },
        );
        let delimiter = detect_delimiter(text, path);
        let table = grid::table(Grid::new(Vec::new(), Vec::new(), px(7.)), window, cx);
        let mut view = Self {
            path: path.to_path_buf(),
            table,
            filter,
            text: String::new(),
            delimiter,
            delimiter_chosen: false,
            header: true,
            cut: false,
            parse_task: Task::ready(()),
            _subscription: subscription,
        };
        view.set_text(text, cx);
        view
    }

    pub fn delimiter(&self) -> u8 {
        self.delimiter
    }

    /// The file's text changed: the table follows, after a pause.
    pub fn set_text(&mut self, text: &str, cx: &mut Context<Self>) {
        let first = self.text.is_empty();
        self.text = text.to_string();
        if !self.delimiter_chosen && first {
            self.delimiter = detect_delimiter(text, &self.path);
        }
        self.reparse(
            if first {
                Duration::ZERO
            } else {
                Duration::from_millis(300)
            },
            cx,
        );
    }

    fn reparse(&mut self, delay: Duration, cx: &mut Context<Self>) {
        let (text, delimiter, header) = (self.text.clone(), self.delimiter, self.header);
        // Query results write NULL for NULL.
        let results = crate::db::is_results(&self.path);
        let char_width = cx.theme().font_size * 0.6;
        self.parse_task = cx.spawn(async move |this, cx| {
            if !delay.is_zero() {
                cx.background_executor().timer(delay).await;
            }
            let (grid, cut) = cx
                .background_spawn(async move {
                    let mut rows = parse(&text, delimiter, MAX_ROWS + 1);
                    let cut = rows.len() > MAX_ROWS;
                    rows.truncate(MAX_ROWS);
                    let columns: Vec<SharedString> = if header && !rows.is_empty() {
                        rows.remove(0).into_iter().map(SharedString::from).collect()
                    } else {
                        Vec::new()
                    };
                    let rows = rows
                        .into_iter()
                        .map(|r| r.into_iter().map(SharedString::from).collect())
                        .collect();
                    let grid = Grid::new(columns, rows, char_width);
                    (if results { grid.null_as("NULL") } else { grid }, cut)
                })
                .await;
            this.update(cx, |this, cx| {
                this.cut = cut;
                grid::replace(&this.table, grid, cx);
                cx.notify();
            })
            .ok();
        });
    }

    fn set_delimiter(&mut self, delimiter: u8, cx: &mut Context<Self>) {
        self.delimiter = delimiter;
        self.delimiter_chosen = true;
        self.reparse(Duration::ZERO, cx);
        cx.emit(DelimiterChanged);
    }
}

/// The delimiter was changed in the toolbar (the text's colors follow it).
pub struct DelimiterChanged;

impl EventEmitter<DelimiterChanged> for CsvView {}

impl Render for CsvView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let (rows, columns, shown) = {
            let grid = &self.table.read(cx).delegate().grid;
            (grid.rows(), grid.columns(), grid.shown())
        };
        let counts = if shown == rows {
            format!("{rows} rows × {columns} columns")
        } else {
            format!("{shown} of {rows} rows × {columns} columns")
        };
        let counts = if self.cut {
            format!("{counts} (the first {MAX_ROWS})")
        } else {
            counts
        };
        let delimiter_name = DELIMITERS
            .iter()
            .find(|(d, _)| *d == self.delimiter)
            .map_or("Other", |(_, name)| name);
        let view = cx.entity().downgrade();
        let current = self.delimiter;
        v_flex()
            .size_full()
            .bg(theme.background)
            .child(
                h_flex()
                    .flex_none()
                    .h_8()
                    .pl_2()
                    // Room for the editor's view switcher.
                    .pr(px(104.))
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
                    .child(div().flex_1())
                    .child(
                        Button::new("csv-delimiter")
                            .label(format!("Delimiter: {delimiter_name}"))
                            .xsmall()
                            .ghost()
                            .dropdown_menu(move |menu, _, _| {
                                DELIMITERS.iter().fold(menu, |menu, &(delimiter, name)| {
                                    let view = view.clone();
                                    menu.item(
                                        gpui_kit::component::menu::PopupMenuItem::new(name)
                                            .checked(delimiter == current)
                                            .on_click(move |_, _, cx| {
                                                view.update(cx, |view, cx| {
                                                    view.set_delimiter(delimiter, cx)
                                                })
                                                .ok();
                                            }),
                                    )
                                })
                            }),
                    )
                    .child(
                        Button::new("csv-header")
                            .label("First row is header")
                            .xsmall()
                            .ghost()
                            .selected(self.header)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.header = !this.header;
                                this.reparse(Duration::ZERO, cx);
                            })),
                    ),
            )
            .child(div().flex_1().min_h_0().child(grid::render(&self.table)))
    }
}

#[cfg(test)]
mod tests {
    use super::{column_ranges, detect_delimiter, parse};
    use std::path::Path;

    #[test]
    fn quoted_fields_keep_delimiters_quotes_and_line_breaks() {
        let text = "name,note\r\n\"Smith, J\",\"said \"\"hi\"\"\"\n\nx,\"two\nlines\"\nlast,";
        let rows = parse(text, b',', usize::MAX);
        assert_eq!(
            rows,
            vec![
                vec!["name", "note"],
                vec!["Smith, J", "said \"hi\""],
                vec!["x", "two\nlines"],
                vec!["last", ""]
            ]
        );
        assert_eq!(parse(text, b',', 2).len(), 2);
    }

    #[test]
    fn the_delimiter_is_found() {
        let p = Path::new("a.csv");
        assert_eq!(detect_delimiter("a;b;c\n1;2,5;3\n4;5;6\n", p), b';');
        assert_eq!(detect_delimiter("a,b\n1,2\n", p), b',');
        assert_eq!(detect_delimiter("a\tb\tc\n1\t2\t3\n", p), b'\t');
        assert_eq!(detect_delimiter("a|b\n1|2\n", p), b'|');
        assert_eq!(detect_delimiter("a,b\n", Path::new("a.tsv")), b'\t');
    }

    #[test]
    fn fields_are_colored_by_column() {
        let text = "a,\"b,c\"\r\nd,e";
        let ranges: Vec<(&str, usize)> = column_ranges(text, b',', 1024)
            .into_iter()
            .map(|(r, c)| (&text[r], c))
            .collect();
        assert_eq!(ranges, [("a", 0), ("\"b,c\"", 1), ("d", 0), ("e", 1)]);
        assert!(column_ranges(text, b',', 4).is_empty());
    }
}
