//! Renaming by text, where no language server can: a name as a whole word,
//! or a renamed file's name and path in what refers to it, found in the
//! project's files and listed place by place, to tick before anything
//! changes.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::{ActiveTheme as _, Sizable as _, h_flex, v_flex};
use gpui_kit::*;

use crate::search;

/// The most places listed: a name more common than that is no name to
/// rename by text.
pub const MAX_PLACES: usize = 5000;
const ROW: f32 = 26.;
const ROWS: usize = 12;

/// A place the name was found, and what it would become.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Place {
    pub path: PathBuf,
    pub rel: String,
    /// From 0.
    pub line: usize,
    /// In the file's text.
    pub range: Range<usize>,
    /// The line, shortened, and where the name is in it.
    pub preview: String,
    pub hit: Range<usize>,
    pub with: String,
    /// Of the text the place was found in: a file that changed since is
    /// left alone.
    pub hash: u64,
    /// Ticked to begin with; a PHP or shell `$variable` with a function's
    /// name is listed but not ticked.
    pub likely: bool,
}

/// What is looked for.
#[derive(Clone, Debug)]
pub enum Finder {
    /// A name as a whole word.
    Symbol { name: String, with: String },
    /// What refers to a renamed or moved file or folder.
    File {
        /// Its path from the project's folder, when the folder it is in
        /// changed.
        old_rel: Option<String>,
        new_rel: String,
        /// Its name, when that changed.
        old_name: Option<String>,
        new_name: String,
        folder: bool,
        /// Where a folder's bare name (`css/` in `css/site.css`) counts: in
        /// the folder it is in, as such paths are relative to it.
        near: PathBuf,
    },
}

impl Finder {
    /// What refers to `from`, renamed or moved to `to`; None when neither
    /// its name nor its folder changed.
    pub fn file(root: &Path, from: &Path, to: &Path, folder: bool) -> Option<Finder> {
        let name = |p: &Path| p.file_name().map(|n| n.to_string_lossy().into_owned());
        let rel = |p: &Path| {
            p.strip_prefix(root)
                .ok()
                .map(|r| search::shown_path(r).into_owned())
        };
        let (old_name, new_name) = (name(from)?, name(to)?);
        let (old_rel, new_rel) = (rel(from)?, rel(to)?);
        let moved = from.parent() != to.parent();
        let renamed = old_name != new_name;
        if !moved && !renamed {
            return None;
        }
        Some(Finder::File {
            old_rel: moved.then_some(old_rel),
            new_rel,
            old_name: renamed.then_some(old_name),
            new_name,
            folder,
            near: from.parent().unwrap_or(root).to_path_buf(),
        })
    }

    fn regex(&self) -> Option<regex::Regex> {
        let pattern = match self {
            Finder::Symbol { name, .. } => regex::escape(name),
            Finder::File {
                old_rel, old_name, ..
            } => {
                // The path first: where both match, it starts earlier.
                let alternatives: Vec<String> = [old_rel, old_name]
                    .into_iter()
                    .flatten()
                    .map(|s| regex::escape(s))
                    .collect();
                alternatives.join("|")
            }
        };
        (!pattern.is_empty())
            .then(|| regex::Regex::new(&pattern).ok())
            .flatten()
    }

    /// What the match at `range` of `text`, in `path`, becomes, and whether
    /// it is ticked to begin with; None when it is part of a longer name.
    fn accept(&self, path: &Path, text: &str, range: &Range<usize>) -> Option<(String, bool)> {
        let before = text[..range.start].chars().next_back();
        let after = text[range.end..].chars().next();
        match self {
            Finder::Symbol { name, with } => {
                let dollar = dollar_in_names(path);
                let ident = |c: char| c.is_alphanumeric() || c == '_' || (dollar && c == '$');
                if before.is_some_and(ident) || after.is_some_and(ident) {
                    return None;
                }
                let variable = before == Some('$') && !name.starts_with('$') && sigils(path);
                Some((with.clone(), !variable))
            }
            Finder::File {
                old_rel,
                new_rel,
                new_name,
                folder,
                near,
                ..
            } => {
                let in_name = |c: char| c.is_alphanumeric() || matches!(c, '_' | '-' | '.');
                if before.is_some_and(in_name) {
                    return None;
                }
                // `site.css.map` is another file; `site.css.` ends a sentence.
                let ends = || match after {
                    None => true,
                    Some('.') => !text[range.end + 1..]
                        .chars()
                        .next()
                        .is_some_and(char::is_alphanumeric),
                    Some(c) => !in_name(c),
                };
                let whole_path = old_rel.as_deref() == Some(&text[range.clone()]);
                let fits = if !*folder {
                    ends()
                } else if whole_path {
                    after == Some('/') || ends()
                } else {
                    after == Some('/') && path.starts_with(near)
                };
                fits.then(|| {
                    let with = if whole_path { new_rel } else { new_name };
                    (with.clone(), true)
                })
            }
        }
    }
}

/// Languages where `$` is part of a name (`$scope`), not a sign before it.
fn dollar_in_names(path: &Path) -> bool {
    extension_in(
        path,
        &[
            "js", "mjs", "cjs", "jsx", "ts", "mts", "cts", "tsx", "svelte", "vue",
        ],
    )
}

/// Languages where `$name` is a variable, apart from a function `name`.
fn sigils(path: &Path) -> bool {
    extension_in(
        path,
        &[
            "php", "phtml", "module", "install", "inc", "theme", "profile", "engine", "sh", "bash",
            "zsh", "ksh",
        ],
    )
}

fn extension_in(path: &Path, list: &[&str]) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| list.iter().any(|l| l.eq_ignore_ascii_case(e)))
}

/// The name at `offset` of `text` to rename by text, and whether it is a
/// variable of that file only: `$total` in PHP or a shell script. In
/// JavaScript and TypeScript a `$` before it is part of the name.
pub fn name_at(text: &str, offset: usize, path: &Path) -> Option<(String, bool)> {
    let ident = |c: char| c.is_alphanumeric() || c == '_';
    let mut offset = offset.min(text.len());
    while !text.is_char_boundary(offset) {
        offset -= 1;
    }
    let start = text[..offset]
        .char_indices()
        .rev()
        .take_while(|(_, c)| ident(*c))
        .last()
        .map_or(offset, |(i, _)| i);
    let end = text[offset..]
        .char_indices()
        .find(|(_, c)| !ident(*c))
        .map_or(text.len(), |(i, _)| offset + i);
    if start == end {
        return None;
    }
    let word = &text[start..end];
    if text[..start].ends_with('$') {
        if dollar_in_names(path) {
            let dollars = text[..start].len() - text[..start].trim_end_matches('$').len();
            return Some((text[start - dollars..end].to_string(), false));
        }
        if sigils(path) {
            return Some((format!("${word}"), true));
        }
    }
    Some((word.to_string(), false))
}

/// Every place `finder` finds: in `only`, or in the project's files
/// (without what `.gitignore` leaves out) and `also`. A file open in a tab
/// is read in `open`, the tab's text. The second value: whether there were
/// more than [`MAX_PLACES`].
pub fn find(
    root: &Path,
    finder: &Finder,
    only: Option<&Path>,
    also: Option<&Path>,
    open: &HashMap<PathBuf, String>,
) -> (Vec<Place>, bool) {
    let Some(regex) = finder.regex() else {
        return (Vec::new(), false);
    };
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    let mut scan = |path: &Path, out: &mut Vec<Place>| -> bool {
        if !seen.insert(path.to_path_buf()) {
            return true;
        }
        let text = match open.get(path) {
            Some(text) => text.clone(),
            None => {
                let small = std::fs::metadata(path)
                    .is_ok_and(|m| m.is_file() && m.len() <= search::REPLACE_MAX);
                let Some(text) = small
                    .then(|| std::fs::read(path).ok())
                    .flatten()
                    .and_then(|bytes| search::replaceable_text(bytes).ok())
                else {
                    return true;
                };
                text
            }
        };
        let rel = search::shown_path(path.strip_prefix(root).unwrap_or(path)).into_owned();
        places_in(path, &rel, &text, &regex, finder, out);
        out.len() <= MAX_PLACES
    };
    match only {
        Some(path) => {
            scan(path, &mut out);
        }
        None => {
            let mut more = true;
            if let Some(path) = also {
                more = scan(path, &mut out);
            }
            if more {
                for entry in search::walker(root, false, None).flatten() {
                    if entry.file_type().is_some_and(|t| t.is_file())
                        && !scan(entry.path(), &mut out)
                    {
                        break;
                    }
                }
            }
        }
    }
    let first = only.or(also);
    out.sort_by(|a, b| {
        let key = |p: &Place| {
            (
                Some(p.path.as_path()) != first,
                p.rel.clone(),
                p.range.start,
            )
        };
        key(a).cmp(&key(b))
    });
    let more = out.len() > MAX_PLACES;
    out.truncate(MAX_PLACES);
    (out, more)
}

fn places_in(
    path: &Path,
    rel: &str,
    text: &str,
    regex: &regex::Regex,
    finder: &Finder,
    out: &mut Vec<Place>,
) {
    let mut hash = None;
    let (mut line, mut counted) = (0, 0);
    for m in regex.find_iter(text) {
        let range = m.range();
        let Some((with, likely)) = finder.accept(path, text, &range) else {
            continue;
        };
        line += text[counted..range.start].matches('\n').count();
        counted = range.start;
        let (preview, hit) = preview(text, &range);
        out.push(Place {
            path: path.to_path_buf(),
            rel: rel.to_string(),
            line,
            range,
            preview,
            hit,
            with,
            hash: *hash.get_or_insert_with(|| search::content_hash(text)),
            likely,
        });
    }
}

/// The line `range` is on, without its indent and shortened around it,
/// and where `range` is in that.
fn preview(text: &str, range: &Range<usize>) -> (String, Range<usize>) {
    // The row shows about 80 characters: the name stays in sight.
    const BEFORE: usize = 30;
    const AFTER: usize = 120;
    let line_start = text[..range.start].rfind('\n').map_or(0, |i| i + 1);
    let line_end = text[range.end..]
        .find('\n')
        .map_or(text.len(), |i| range.end + i);
    let line = text[line_start..line_end].trim_end_matches('\r');
    let indent = line.len() - line.trim_start().len();
    let (start, end) = (
        (line_start + indent).min(range.start),
        line_start + line.len(),
    );
    let from = if range.start - start > BEFORE {
        floor(text, range.start - BEFORE)
    } else {
        start
    };
    let to = if end.saturating_sub(range.end) > AFTER {
        floor(text, range.end + AFTER)
    } else {
        end.max(range.end)
    };
    let lead = if from > start { "…" } else { "" };
    let tail = if to < end { "…" } else { "" };
    let shown = format!("{lead}{}{tail}", text[from..to].replace('\t', " "));
    let hit_start = lead.len() + range.start - from;
    (shown, hit_start..hit_start + range.len())
}

fn floor(text: &str, mut offset: usize) -> usize {
    while !text.is_char_boundary(offset) {
        offset -= 1;
    }
    offset
}

/// `text` with the name at each of `places` replaced, or None when one of
/// them no longer holds what was found there.
pub fn apply(text: &str, places: &[&Place], found: &str) -> Option<String> {
    let mut places = places.to_vec();
    places.sort_by_key(|p| p.range.start);
    let mut out = String::with_capacity(text.len());
    let mut done = 0;
    for place in places {
        let range = place.range.clone();
        if range.start < done || text.get(range.clone()).is_none() {
            return None;
        }
        // A file's places hold its old name or path, which `found` lists.
        if !found.is_empty() && !found.split('\n').any(|f| f == &text[range.clone()]) {
            return None;
        }
        out.push_str(&text[done..range.start]);
        out.push_str(&place.with);
        done = range.end;
    }
    out.push_str(&text[done..]);
    Some(out)
}

impl Finder {
    /// The texts a place may hold, one per line, for [`apply`]'s check.
    pub fn found(&self) -> String {
        match self {
            Finder::Symbol { name, .. } => name.clone(),
            Finder::File {
                old_rel, old_name, ..
            } => [old_rel, old_name]
                .into_iter()
                .flatten()
                .cloned()
                .collect::<Vec<_>>()
                .join("\n"),
        }
    }
}

/// The list of places to tick, with All and None under it.
pub fn choices(
    places: Rc<Vec<Place>>,
    chosen: Rc<RefCell<Vec<bool>>>,
    scroll: &UniformListScrollHandle,
    cx: &App,
) -> Div {
    let muted = cx.theme().muted_foreground;
    let total = places.len();
    let count = chosen.borrow().iter().filter(|c| **c).count();
    let set_all = |to: bool| {
        let chosen = chosen.clone();
        move |_: &ClickEvent, window: &mut Window, _: &mut App| {
            chosen.borrow_mut().fill(to);
            window.refresh();
        }
    };
    let list = uniform_list("rename-places", total, {
        let chosen = chosen.clone();
        move |range: Range<usize>, _, cx| {
            let theme = cx.theme();
            let (muted, mono) = (theme.muted_foreground, theme.mono_font_family.clone());
            let marked = HighlightStyle {
                font_weight: Some(FontWeight::BOLD),
                background_color: Some(theme.yellow.opacity(0.3)),
                ..Default::default()
            };
            range
                .filter_map(|ix| {
                    let place = places.get(ix)?;
                    let ticked = chosen.borrow().get(ix).copied().unwrap_or(false);
                    let chosen = chosen.clone();
                    let shown = StyledText::new(place.preview.clone())
                        .with_highlights(vec![(place.hit.clone(), marked)]);
                    Some(
                        h_flex().h(px(ROW)).w_full().px_0p5().child(
                            Checkbox::new(("rename-place", ix))
                                .w_full()
                                .small()
                                .checked(ticked)
                                .on_click(move |checked, window, _| {
                                    if let Some(one) = chosen.borrow_mut().get_mut(ix) {
                                        *one = *checked;
                                    }
                                    window.refresh();
                                })
                                .child(
                                    h_flex()
                                        .w_full()
                                        .gap_3()
                                        .text_sm()
                                        .child(
                                            div()
                                                .flex_1()
                                                .min_w_0()
                                                .truncate()
                                                .font_family(mono.clone())
                                                .child(shown),
                                        )
                                        .child(
                                            div()
                                                .flex_none()
                                                .max_w(px(300.))
                                                .truncate()
                                                .pr_3()
                                                .text_color(muted)
                                                .child(format!("{}:{}", place.rel, place.line + 1)),
                                        ),
                                ),
                        ),
                    )
                })
                .collect()
        }
    })
    .track_scroll(scroll)
    .size_full();
    v_flex()
        .gap_1()
        .child(
            div()
                .h(px(ROW * total.clamp(1, ROWS) as f32))
                .child(crate::scrollbar::list(list, scroll)),
        )
        .child(
            h_flex()
                .justify_between()
                .text_sm()
                .text_color(muted)
                .child(format!("{count} of {total} ticked"))
                .child(
                    h_flex()
                        .gap_1()
                        .child(
                            Button::new("rename-places-all")
                                .ghost()
                                .xsmall()
                                .label("All")
                                .on_click(set_all(true)),
                        )
                        .child(
                            Button::new("rename-places-none")
                                .ghost()
                                .xsmall()
                                .label("None")
                                .on_click(set_all(false)),
                        ),
                ),
        )
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::{Finder, Place, apply, name_at, places_in, preview};

    fn found(finder: &Finder, path: &str, text: &str) -> Vec<(String, String, bool)> {
        let mut out = Vec::new();
        places_in(
            Path::new(path),
            path,
            text,
            &finder.regex().unwrap(),
            finder,
            &mut out,
        );
        out.into_iter()
            .map(|p| (text[p.range].to_string(), p.with, p.likely))
            .collect()
    }

    fn symbol(name: &str, with: &str) -> Finder {
        Finder::Symbol {
            name: name.into(),
            with: with.into(),
        }
    }

    #[test]
    fn finds_whole_names_only() {
        let text = "order(); $x->order(); reorder(); order_total; Order::order;\n";
        let hits = found(&symbol("order", "total"), "a.php", text);
        assert_eq!(hits.len(), 3, "{hits:?}");
        assert!(
            hits.iter()
                .all(|(t, w, likely)| t == "order" && w == "total" && *likely)
        );
    }

    #[test]
    fn php_variables_with_the_name_are_listed_but_not_ticked() {
        let hits = found(&symbol("order", "total"), "a.php", "$order = order();\n");
        assert_eq!(
            hits,
            [
                ("order".into(), "total".into(), false),
                ("order".into(), "total".into(), true)
            ]
        );
        // In JavaScript `$order` is another name.
        assert_eq!(
            found(&symbol("order", "x"), "a.js", "$order; order;").len(),
            1
        );
    }

    #[test]
    fn takes_the_name_at_the_caret() {
        let php = Path::new("a.php");
        assert_eq!(
            name_at("$total = 1;", 3, php),
            Some(("$total".into(), true))
        );
        assert_eq!(
            name_at("fn total() {}", 8, php),
            Some(("total".into(), false))
        );
        // The caret just after the name.
        assert_eq!(name_at("total()", 5, php), Some(("total".into(), false)));
        assert_eq!(
            name_at("$scope.x", 2, Path::new("a.ts")),
            Some(("$scope".into(), false))
        );
        assert_eq!(name_at("a + b", 2, php), None);
    }

    #[test]
    fn finds_a_renamed_files_name_and_path() {
        let root = Path::new("/p");
        let finder = Finder::file(
            root,
            Path::new("/p/lib/foo.php"),
            Path::new("/p/lib/bar.php"),
            false,
        )
        .unwrap();
        let text = "require 'lib/foo.php'; myfoo.php; foo.php.bak; see foo.php.\n";
        let hits = found(&finder, "/p/index.php", text);
        assert_eq!(
            hits,
            [
                ("foo.php".into(), "bar.php".into(), true),
                ("foo.php".into(), "bar.php".into(), true)
            ]
        );
        // Moved: the path from the project's folder changes as a whole.
        let finder = Finder::file(
            root,
            Path::new("/p/lib/foo.php"),
            Path::new("/p/src/foo.php"),
            false,
        )
        .unwrap();
        let hits = found(&finder, "/p/index.php", "include 'lib/foo.php'; foo.php");
        assert_eq!(hits, [("lib/foo.php".into(), "src/foo.php".into(), true)]);
        assert!(Finder::file(root, Path::new("/p/a"), Path::new("/p/a"), false).is_none());
    }

    #[test]
    fn a_folders_name_counts_beside_it() {
        let root = Path::new("/p");
        let finder = Finder::file(
            root,
            Path::new("/p/mod/css"),
            Path::new("/p/mod/styles"),
            true,
        )
        .unwrap();
        let yml = "  css/site.css: {}\n  csstricks/x.css: {}\n";
        assert_eq!(
            found(&finder, "/p/mod/mod.libraries.yml", yml),
            [("css".into(), "styles".into(), true)]
        );
        assert!(found(&finder, "/p/other/other.libraries.yml", yml).is_empty());
    }

    #[test]
    fn applies_the_ticked_places() {
        let finder = symbol("order", "total");
        let text = "order(); $order; order;\n";
        let mut places = Vec::new();
        let regex = finder.regex().unwrap();
        places_in(
            Path::new("a.php"),
            "a.php",
            text,
            &regex,
            &finder,
            &mut places,
        );
        let ticked: Vec<&Place> = places.iter().filter(|p| p.likely).collect();
        assert_eq!(
            apply(text, &ticked, &finder.found()).unwrap(),
            "total(); $order; total;\n"
        );
        assert_eq!(places[1].line, 0);
        assert_eq!(&places[1].preview[places[1].hit.clone()], "order");
        // Text that changed since is not touched.
        assert!(apply("xx", &ticked, &finder.found()).is_none());
    }

    #[test]
    fn shortens_long_lines_around_the_name() {
        let text = format!("{}order{}", "a ".repeat(100), " b".repeat(100));
        let range = 200..205;
        let (shown, hit) = preview(&text, &range);
        assert!(shown.starts_with('…') && shown.ends_with('…'));
        assert_eq!(&shown[hit], "order");
    }
}
