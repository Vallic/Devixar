//! Go to File, Recent Files, Find in Files and Run Task: one picker popup
//! with a different source of items each.

use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;

use gpui_kit::component::list::{List, ListDelegate, ListItem, ListState};
use gpui_kit::component::{
    ActiveTheme as _, IndexPath, Sizable as _, WindowExt as _, h_flex, v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use nucleo_matcher::pattern::{CaseMatching, Normalization, Pattern};
use nucleo_matcher::{Config, Matcher, Utf32Str};

/// What picking an item does.
#[derive(Clone, Debug)]
pub enum Pick {
    File(PathBuf),
    /// 0-based line and column.
    Location {
        path: PathBuf,
        line: u32,
        column: u32,
    },
    Task {
        name: String,
        command: String,
        cwd: Option<PathBuf>,
    },
    Action(&'static str),
    SyntaxTheme(String),
    /// A git branch, by its short name.
    Branch(String),
    /// A coding agent to start in a terminal tab.
    Agent {
        name: String,
        command: String,
        env: Vec<(String, String)>,
    },
    /// A plain shell in a new terminal tab.
    Terminal,
    /// Replace a file or folder with its version on a branch.
    GetFromBranch {
        reference: String,
        path: PathBuf,
    },
}

#[derive(Clone, Debug)]
pub struct PickerItem {
    pub label: SharedString,
    pub detail: SharedString,
    /// Char indices of `label` to highlight.
    pub highlights: Vec<usize>,
    pub pick: Pick,
}

pub type Source = Rc<dyn Fn(String, &mut App) -> Task<Vec<PickerItem>>>;
pub type OnPick = Rc<dyn Fn(Pick, bool, &mut Window, &mut App)>;

pub struct Picker {
    items: Vec<PickerItem>,
    selected: Option<usize>,
    source: Source,
    on_pick: OnPick,
    empty_text: SharedString,
}

impl ListDelegate for Picker {
    type Item = ListItem;

    fn perform_search(
        &mut self,
        query: &str,
        window: &mut Window,
        cx: &mut Context<ListState<Self>>,
    ) -> Task<()> {
        let search = (self.source)(query.to_string(), cx);
        cx.spawn_in(window, async move |this, window| {
            let items = search.await;
            _ = this.update_in(window, |list, window, cx| {
                let any = !items.is_empty();
                list.delegate_mut().items = items;
                list.set_selected_index(any.then(IndexPath::default), window, cx);
                cx.notify();
            });
        })
    }

    fn items_count(&self, _: usize, _: &App) -> usize {
        self.items.len()
    }

    fn render_item(
        &mut self,
        ix: IndexPath,
        _: &mut Window,
        cx: &mut Context<ListState<Self>>,
    ) -> Option<Self::Item> {
        let item = self.items.get(ix.row)?;
        let theme = cx.theme();
        let label = highlighted(&item.label, &item.highlights, theme.primary);
        let file = match &item.pick {
            Pick::File(path) | Pick::Location { path, .. } => Some(path),
            _ => None,
        };
        Some(
            ListItem::new(ix.row)
                .selected(self.selected == Some(ix.row))
                .child(
                    h_flex()
                        .w_full()
                        .gap_3()
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .when_some(file, |row, path| {
                            row.child(
                                gpui_kit::component::Icon::new(crate::file_icons::icon(path))
                                    .small()
                                    .text_color(crate::file_icons::color(path, theme))
                                    .flex_none(),
                            )
                        })
                        .child(div().flex_none().child(label))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .overflow_hidden()
                                .text_ellipsis()
                                .text_sm()
                                .text_color(theme.muted_foreground)
                                .child(item.detail.clone()),
                        ),
                ),
        )
    }

    fn render_empty(
        &mut self,
        _: &mut Window,
        cx: &mut Context<ListState<Self>>,
    ) -> impl IntoElement {
        div()
            .p_4()
            .text_sm()
            .text_color(cx.theme().muted_foreground)
            .child(self.empty_text.clone())
    }

    fn set_selected_index(
        &mut self,
        ix: Option<IndexPath>,
        _: &mut Window,
        _: &mut Context<ListState<Self>>,
    ) {
        self.selected = ix.map(|ix| ix.row);
    }

    fn confirm(&mut self, secondary: bool, window: &mut Window, cx: &mut Context<ListState<Self>>) {
        let Some(item) = self.selected.and_then(|ix| self.items.get(ix)) else {
            return;
        };
        let pick = item.pick.clone();
        let on_pick = self.on_pick.clone();
        window.close_dialog(cx);
        on_pick(pick, secondary, window, cx);
    }

    fn cancel(&mut self, window: &mut Window, cx: &mut Context<ListState<Self>>) {
        window.close_dialog(cx);
    }
}

pub(crate) fn highlighted(text: &SharedString, indices: &[usize], color: Hsla) -> StyledText {
    if indices.is_empty() {
        return StyledText::new(text.clone());
    }
    let mut highlights = Vec::new();
    for (char_ix, (byte_ix, ch)) in text.char_indices().enumerate() {
        if indices.binary_search(&char_ix).is_ok() {
            highlights.push((
                byte_ix..byte_ix + ch.len_utf8(),
                HighlightStyle {
                    color: Some(color),
                    font_weight: Some(FontWeight::BOLD),
                    ..Default::default()
                },
            ));
        }
    }
    StyledText::new(text.clone()).with_highlights(highlights)
}

/// Asks for one line of text in a small dialog; `on_submit` returns whether
/// to close it.
pub fn prompt_text(
    title: impl Into<SharedString>,
    initial: String,
    window: &mut Window,
    cx: &mut App,
    on_submit: impl Fn(String, &mut Window, &mut App) -> bool + 'static,
) {
    use gpui_kit::component::input::{Input, InputState};
    let title: SharedString = title.into();
    let input = cx.new(|cx| InputState::new(window, cx).default_value(initial));
    let on_submit = Rc::new(on_submit);
    let submit = {
        let (input, on_submit) = (input.clone(), on_submit.clone());
        move |window: &mut Window, cx: &mut App| -> bool {
            let value = input.read(cx).value().trim().to_string();
            !value.is_empty() && on_submit(value, window, cx)
        }
    };
    // Enter in the field confirms through the dialog, whose own Enter is its
    // OK button: a listener for the field's Enter would submit twice.
    let field = input.clone();
    window.open_dialog(cx, move |dialog, _, _| {
        let submit = submit.clone();
        dialog
            .title(title.clone())
            .w(px(420.))
            .child(Input::new(&input))
            .button_props(
                gpui_kit::component::dialog::DialogButtonProps::default()
                    .show_cancel(true)
                    .on_ok(move |_, window, cx| submit(window, cx)),
            )
    });
    // A dialog gives the focus back, on closing, to what had it when it opened:
    // so the field takes the focus only once the dialog is open.
    field.update(cx, |state, cx| {
        state.focus(window, cx);
        state.select_all(window, cx);
    });
}

/// Opens the picker popup.
pub fn open_picker(
    title: impl Into<SharedString>,
    placeholder: &'static str,
    initial_query: &str,
    source: Source,
    on_pick: OnPick,
    window: &mut Window,
    cx: &mut App,
) {
    let picker = Picker {
        items: Vec::new(),
        selected: None,
        source,
        on_pick,
        empty_text: "Nothing found".into(),
    };
    let state = cx.new(|cx| ListState::new(picker, window, cx).searchable(true));
    let title: SharedString = title.into();
    let initial_query = initial_query.to_string();
    state.update(cx, |list, cx| list.set_query(&initial_query, window, cx));
    let list = state.clone();
    window.open_dialog(cx, move |dialog, _, cx| {
        dialog
            // The dialog has no padding, so the list runs edge to edge; the
            // title keeps its own.
            .title(div().px_4().pt_3().pb_2().child(title.clone()))
            .w(px(720.))
            .p_0()
            .child(
                v_flex()
                    .h(px(440.))
                    .border_t_1()
                    .border_color(cx.theme().border)
                    .child(
                        List::new(&state)
                            .search_placeholder(placeholder)
                            .size_full(),
                    ),
            )
            .footer(div())
    });
    // After the dialog is open, as in `prompt`: closing the picker then puts the
    // focus back where it was, in the editor or the terminal, not nowhere.
    list.update(cx, |list, cx| list.focus(window, cx));
}

// ------------------------------------------------------------------ files

/// All files of the project, relative to the root, for Go to File.
pub fn scan_files(root: &Path) -> Vec<String> {
    let mut files = Vec::new();
    let walker = ignore::WalkBuilder::new(root)
        .hidden(false)
        .git_ignore(true)
        .git_exclude(true)
        .parents(true)
        .filter_entry(|e| e.file_name() != ".git")
        .build();
    for entry in walker.flatten() {
        if entry.file_type().is_some_and(|t| t.is_file()) {
            if let Ok(rel) = entry.path().strip_prefix(root) {
                files.push(rel.to_string_lossy().to_string());
            }
            if files.len() >= 500_000 {
                break;
            }
        }
    }
    files.sort();
    files
}

/// Fuzzy-matches `query` against paths, file names weighing more.
pub fn fuzzy_files(files: &[String], query: &str, limit: usize) -> Vec<(String, Vec<usize>)> {
    if query.trim().is_empty() {
        return Vec::new();
    }
    // "src/main.rs:42" goes to a line: match on the path part only.
    let query = query.split(':').next().unwrap_or(query).trim();
    let mut matcher = Matcher::new(Config::DEFAULT.match_paths());
    let pattern = Pattern::parse(query, CaseMatching::Smart, Normalization::Smart);
    let name_pattern = Pattern::parse(query, CaseMatching::Smart, Normalization::Smart);
    let mut buf = Vec::new();
    let mut scored: Vec<(u32, &String)> = Vec::new();
    for path in files {
        let Some(score) = pattern.score(Utf32Str::new(path, &mut buf), &mut matcher) else {
            continue;
        };
        let name = path.rsplit('/').next().unwrap_or(path);
        let name_bonus = name_pattern
            .score(Utf32Str::new(name, &mut buf), &mut matcher)
            .unwrap_or(0);
        // Shorter paths win ties: "main.rs" before "a/b/c/main.rs".
        let total = score + name_bonus * 2;
        scored.push((total.saturating_sub(path.len() as u32 / 8), path));
    }
    scored.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.len().cmp(&b.1.len())));
    scored.truncate(limit);
    let mut indices = Vec::new();
    scored
        .into_iter()
        .map(|(_, path)| {
            indices.clear();
            let name_start = path.rfind('/').map_or(0, |i| i + 1);
            let name = &path[name_start..];
            // Highlight within the file name, which is what the label shows.
            name_pattern.indices(Utf32Str::new(name, &mut buf), &mut matcher, &mut indices);
            let mut hl: Vec<usize> = indices.iter().map(|&i| i as usize).collect();
            hl.sort_unstable();
            hl.dedup();
            (path.clone(), hl)
        })
        .collect()
}

/// Splits "path:line:col" typed in Go to File.
pub fn parse_line_suffix(query: &str) -> (Option<u32>, Option<u32>) {
    let mut parts = query
        .split(':')
        .skip(1)
        .map(|p| p.trim().parse::<u32>().ok());
    let line = parts.next().flatten();
    let column = parts.next().flatten();
    (line, column)
}

pub fn file_item(
    root: &Path,
    rel: &str,
    highlights: Vec<usize>,
    line: Option<u32>,
    column: Option<u32>,
) -> PickerItem {
    let (dir, name) = match rel.rfind('/') {
        Some(i) => (&rel[..i], &rel[i + 1..]),
        None => ("", rel),
    };
    let path = root.join(rel);
    PickerItem {
        label: name.to_string().into(),
        detail: dir.to_string().into(),
        highlights,
        pick: match line {
            Some(line) => Pick::Location {
                path,
                line: line.saturating_sub(1),
                column: column.unwrap_or(1).saturating_sub(1),
            },
            None => Pick::File(path),
        },
    }
}

// --------------------------------------------------------- find in files

#[derive(Clone, Copy, Debug, Default)]
pub struct FindOptions {
    pub regex: bool,
    pub case_sensitive: bool,
    pub whole_word: bool,
}

pub fn build_regex(query: &str, options: FindOptions) -> Option<regex::Regex> {
    if query.is_empty() {
        return None;
    }
    let mut pattern = if options.regex {
        query.to_string()
    } else {
        regex::escape(query)
    };
    if options.whole_word {
        pattern = format!(r"\b(?:{pattern})\b");
    }
    // Smart case: an uppercase letter makes the search case-sensitive.
    let insensitive = !options.case_sensitive && !query.chars().any(char::is_uppercase);
    regex::RegexBuilder::new(&pattern)
        .case_insensitive(insensitive)
        .size_limit(1 << 22)
        .build()
        .ok()
}

pub struct FindMatch {
    pub rel: String,
    pub line: u32,
    pub column: u32,
    pub text: String,
    /// Char indices of the match in `text`.
    pub highlights: Vec<usize>,
}

/// Searches every non-ignored text file under `root` (or `scope`).
pub fn find_in_files(
    root: &Path,
    scope: &Path,
    regex: &regex::Regex,
    limit: usize,
) -> Vec<FindMatch> {
    let mut out = Vec::new();
    let walker = ignore::WalkBuilder::new(scope)
        .hidden(false)
        .filter_entry(|e| e.file_name() != ".git")
        .build();
    for entry in walker.flatten() {
        if !entry.file_type().is_some_and(|t| t.is_file()) {
            continue;
        }
        if entry.metadata().map_or(true, |m| m.len() > 4 * 1024 * 1024) {
            continue;
        }
        let Ok(bytes) = std::fs::read(entry.path()) else {
            continue;
        };
        if bytes[..bytes.len().min(8192)].contains(&0) {
            continue;
        }
        let text = String::from_utf8_lossy(&bytes);
        let rel = entry
            .path()
            .strip_prefix(root)
            .unwrap_or(entry.path())
            .to_string_lossy()
            .to_string();
        for (line_ix, line) in text.lines().enumerate() {
            let Some(m) = regex.find(line) else {
                continue;
            };
            let trimmed_start = line.len() - line.trim_start().len();
            let shown = line.trim();
            let shown: String = shown.chars().take(200).collect();
            let start_char = line[trimmed_start..m.start().max(trimmed_start)]
                .chars()
                .count();
            let len_chars = line[m.start()..m.end()].chars().count();
            out.push(FindMatch {
                rel: rel.clone(),
                line: line_ix as u32,
                column: line[..m.start()].chars().count() as u32,
                text: shown,
                highlights: (start_char..start_char + len_chars).collect(),
            });
            if out.len() >= limit {
                return out;
            }
        }
    }
    out
}

pub fn find_source(root: PathBuf, scope: PathBuf, options: FindOptions) -> Source {
    Rc::new(move |query: String, cx: &mut App| {
        let root = root.clone();
        let scope = scope.clone();
        let executor = cx.background_executor().clone();
        cx.background_spawn(async move {
            // Wait for typing to pause; a newer query drops this task.
            executor.timer(Duration::from_millis(150)).await;
            // "re:" searches with a regular expression, "w:" whole words.
            let mut options = options;
            let mut query = query.as_str();
            loop {
                if let Some(rest) = query.strip_prefix("re:") {
                    options.regex = true;
                    query = rest;
                } else if let Some(rest) = query.strip_prefix("w:") {
                    options.whole_word = true;
                    query = rest;
                } else {
                    break;
                }
            }
            let Some(regex) = build_regex(query, options) else {
                return Vec::new();
            };
            find_in_files(&root, &scope, &regex, 2000)
                .into_iter()
                .map(|m| {
                    let file = m.rel.rsplit('/').next().unwrap_or(&m.rel).to_string();
                    PickerItem {
                        label: m.text.into(),
                        detail: format!("{file}:{}", m.line + 1).into(),
                        highlights: m.highlights,
                        pick: Pick::Location {
                            path: root.join(&m.rel),
                            line: m.line,
                            column: m.column,
                        },
                    }
                })
                .collect()
        })
    })
}

#[cfg(test)]
mod tests {
    use super::{FindOptions, build_regex, fuzzy_files, parse_line_suffix};

    #[test]
    fn fuzzy_prefers_file_names() {
        let files = vec![
            "src/main.rs".to_string(),
            "src/terminal/mod.rs".to_string(),
            "docs/maintenance.md".to_string(),
        ];
        let hits = fuzzy_files(&files, "main", 10);
        assert_eq!(hits[0].0, "src/main.rs");
        assert_eq!(hits[0].1, vec![0, 1, 2, 3]);
    }

    #[test]
    fn line_suffix() {
        assert_eq!(parse_line_suffix("main.rs:42"), (Some(42), None));
        assert_eq!(parse_line_suffix("main.rs:42:7"), (Some(42), Some(7)));
        assert_eq!(parse_line_suffix("main.rs"), (None, None));
    }

    #[test]
    fn smart_case_regex() {
        let re = build_regex("foo", FindOptions::default()).unwrap();
        assert!(re.is_match("FOO"));
        let re = build_regex("Foo", FindOptions::default()).unwrap();
        assert!(!re.is_match("foo"));
        let re = build_regex("a.b", FindOptions::default()).unwrap();
        assert!(!re.is_match("axb"));
    }

    #[test]
    fn search_options() {
        let case = FindOptions {
            case_sensitive: true,
            ..Default::default()
        };
        assert!(!build_regex("foo", case).unwrap().is_match("FOO"));
        let word = FindOptions {
            whole_word: true,
            ..Default::default()
        };
        assert!(build_regex("id", word).unwrap().is_match("let id = 1"));
        assert!(!build_regex("id", word).unwrap().is_match("let idx = 1"));
        let regex = FindOptions {
            regex: true,
            ..Default::default()
        };
        assert!(
            build_regex(r"fn \w+\(", regex)
                .unwrap()
                .is_match("fn main()")
        );
        // Half-typed: no search rather than an error.
        assert!(build_regex("fn (", regex).is_none());
    }
}
