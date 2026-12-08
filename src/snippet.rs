//! Snippets: a prefix and Tab expands to a template with tab stops (as
//! JetBrains' live templates and VS Code's snippets). Built-in ones come
//! from `assets/snippets.toml`; `snippets.toml` in the config folder adds
//! more or replaces them, and is read again when saved in Devixar.
//!
//! Bodies use the syntax of VS Code and language servers: `$1`,
//! `${1:default}` (nested too), `${1|one,two|}` (the first choice), `$0`
//! (where the caret ends), and `\$`, `\}`, `\\` for the characters
//! themselves. A leading tab in a body line is one indent of the file.

use std::collections::{BTreeMap, HashMap};
use std::ops::Range;
use std::path::PathBuf;

use gpui_kit::{App, Global};
use serde::Deserialize;

const BUILT_IN: &str = include_str!("../assets/snippets.toml");

/// Written when `snippets.toml` is first opened from Devixar.
pub const TEMPLATE: &str = "\
# Devixar snippets: type a prefix, then Tab. Ctrl+J lists the snippets of
# the file's language. A snippet here replaces a built-in one with the same
# prefix. Saved files apply at once.
#
# [php.pubf]
# description = \"public function\"
# body = '''
# public function ${1:name}($2): ${3:void}
# {
# \t$0
# }'''
#
# Tab stops: $1, $2, …, ${1:default text}, ${1|choice,other|}; $0 is where
# the caret ends. A line's leading tab is one indent of the file.
# Language names are those of the status bar's language list: php,
# javascript (also used in typescript and tsx), python, go, rust, html
# (also twig), css (also scss), bash, and so on.
";

pub fn path() -> PathBuf {
    crate::settings::config_dir().join("snippets.toml")
}

#[derive(Clone, Debug, Deserialize)]
pub struct Def {
    pub body: String,
    #[serde(default)]
    pub description: String,
}

type Table = HashMap<String, BTreeMap<String, Def>>;

/// The snippets of every language: built-in ones, then the user's.
#[derive(Default)]
pub struct Library(Table);

impl Global for Library {}

/// Reads the built-in and the user's snippets; what is wrong in the user's
/// file is returned (the built-in ones then still work).
pub fn load(cx: &mut App) -> Vec<String> {
    let mut table: Table = toml::from_str(BUILT_IN).unwrap_or_default();
    let mut problems = Vec::new();
    match std::fs::read_to_string(path()) {
        Ok(text) => match toml::from_str::<Table>(&text) {
            Ok(user) => {
                for (language, snippets) in user {
                    table.entry(language).or_default().extend(snippets);
                }
            }
            Err(err) => problems.push(format!("snippets.toml: {}", err.message())),
        },
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
        Err(err) => problems.push(format!("snippets.toml: {err}")),
    }
    cx.set_global(Library(table));
    problems
}

/// The languages whose snippets a file of `language` uses.
fn families(language: &str) -> Vec<&str> {
    let mut all = vec![language];
    match language {
        "typescript" | "tsx" => all.push("javascript"),
        "twig" | "erb" => all.push("html"),
        "scss" => all.push("css"),
        _ => {}
    }
    all
}

impl Library {
    /// The snippet with this prefix for a file of `language`.
    pub fn find(&self, language: &str, prefix: &str) -> Option<&Def> {
        families(language)
            .into_iter()
            .find_map(|family| self.0.get(family)?.get(prefix))
    }

    /// Every snippet for a file of `language`, by prefix.
    pub fn all(&self, language: &str) -> Vec<(String, Def)> {
        let mut seen = BTreeMap::new();
        for family in families(language).into_iter().rev() {
            if let Some(snippets) = self.0.get(family) {
                for (prefix, def) in snippets {
                    seen.insert(prefix.clone(), def.clone());
                }
            }
        }
        seen.into_iter().collect()
    }
}

/// A body ready to insert on a line indented with `line_indent`: leading
/// tabs become the file's indent `unit`, and the lines after the first get
/// the line's own indentation.
pub fn prepare(body: &str, line_indent: &str, unit: &str) -> String {
    let body = body.strip_suffix('\n').unwrap_or(body);
    body.split('\n')
        .enumerate()
        .map(|(ix, line)| {
            let line = line.strip_suffix('\r').unwrap_or(line);
            let tabs = line.len() - line.trim_start_matches('\t').len();
            let mut out = String::new();
            if ix > 0 && !line.is_empty() {
                out.push_str(line_indent);
            }
            out.push_str(&unit.repeat(tabs));
            out.push_str(&line[tabs..]);
            out
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// A snippet made plain: its text, and where Tab goes, in order: `$1`,
/// `$2`, …, then `$0` (the end of the text when there is no `$0`). A stop
/// written twice keeps its first place; the second gets the same text.
#[derive(Debug, PartialEq)]
pub struct Parsed {
    pub text: String,
    pub stops: Vec<Range<usize>>,
}

pub fn parse(snippet: &str) -> Parsed {
    let chars: Vec<char> = snippet.chars().collect();
    let mut parser = Parser {
        chars: &chars,
        pos: 0,
        out: String::new(),
        found: Vec::new(),
    };
    parser.body(false);
    let Parser {
        out: text, found, ..
    } = parser;
    let mut numbered: Vec<&(u32, Range<usize>)> = found.iter().filter(|(n, _)| *n > 0).collect();
    numbered.sort_by_key(|(n, _)| *n);
    let mut stops: Vec<Range<usize>> = numbered.into_iter().map(|(_, r)| r.clone()).collect();
    stops.push(
        found
            .iter()
            .find(|(n, _)| *n == 0)
            .map_or(text.len()..text.len(), |(_, r)| r.clone()),
    );
    Parsed { text, stops }
}

struct Parser<'a> {
    chars: &'a [char],
    pos: usize,
    out: String,
    found: Vec<(u32, Range<usize>)>,
}

impl Parser<'_> {
    fn peek(&self, ahead: usize) -> Option<char> {
        self.chars.get(self.pos + ahead).copied()
    }

    /// Text up to the end, or up to an unescaped `}` when `nested`.
    fn body(&mut self, nested: bool) {
        while let Some(c) = self.peek(0) {
            match c {
                '\\' if matches!(self.peek(1), Some('$' | '}' | '\\')) => {
                    self.out.push(self.chars[self.pos + 1]);
                    self.pos += 2;
                }
                '}' if nested => return,
                '$' if self.dollar() => {}
                _ => {
                    self.out.push(c);
                    self.pos += 1;
                }
            }
        }
    }

    fn digits(&self, from: usize) -> Option<(u32, usize)> {
        let end = (from..self.chars.len())
            .find(|&j| !self.chars[j].is_ascii_digit())
            .unwrap_or(self.chars.len());
        let n = self.chars[from..end]
            .iter()
            .collect::<String>()
            .parse()
            .ok()?;
        Some((n, end))
    }

    fn record(&mut self, n: u32, range: Range<usize>) {
        if !self.found.iter().any(|(m, _)| *m == n) {
            self.found.push((n, range));
        }
    }

    /// A `$` construct at the position; false (and nothing read) when it is
    /// a plain dollar sign.
    fn dollar(&mut self) -> bool {
        let (start, out_len, found_len) = (self.pos, self.out.len(), self.found.len());
        let braced = self.peek(1) == Some('{');
        let from = self.pos + if braced { 2 } else { 1 };
        if let Some((n, end)) = self.digits(from) {
            let begin = self.out.len();
            let earlier = self
                .found
                .iter()
                .find(|(m, _)| *m == n)
                .map(|(_, r)| self.out[r.clone()].to_string());
            if !braced {
                self.pos = end;
                self.out.push_str(earlier.as_deref().unwrap_or_default());
                self.record(n, begin..self.out.len());
                return true;
            }
            match self.chars.get(end) {
                Some('}') => {
                    self.pos = end + 1;
                    self.out.push_str(earlier.as_deref().unwrap_or_default());
                    self.record(n, begin..self.out.len());
                    return true;
                }
                Some(':') => {
                    self.pos = end + 1;
                    self.body(true);
                    if self.peek(0) == Some('}') {
                        self.pos += 1;
                        self.record(n, begin..self.out.len());
                        return true;
                    }
                }
                Some('|') => {
                    let close = (end + 1..self.chars.len().saturating_sub(1))
                        .find(|&j| self.chars[j] == '|' && self.chars[j + 1] == '}');
                    if let Some(close) = close {
                        let choices: String = self.chars[end + 1..close].iter().collect();
                        self.out
                            .push_str(choices.split(',').next().unwrap_or_default());
                        self.record(n, begin..self.out.len());
                        self.pos = close + 2;
                        return true;
                    }
                }
                _ => {}
            }
        } else {
            // A variable: none is known here, so its default or nothing.
            let name_end = (from..self.chars.len())
                .find(|&j| !(self.chars[j].is_ascii_alphanumeric() || self.chars[j] == '_'))
                .unwrap_or(self.chars.len());
            let named = name_end > from
                && (self.chars[from].is_ascii_alphabetic() || self.chars[from] == '_');
            if named && !braced {
                self.pos = name_end;
                return true;
            }
            if named {
                match self.chars.get(name_end) {
                    Some('}') => {
                        self.pos = name_end + 1;
                        return true;
                    }
                    Some(':') => {
                        self.pos = name_end + 1;
                        self.body(true);
                        if self.peek(0) == Some('}') {
                            self.pos += 1;
                            return true;
                        }
                    }
                    _ => {}
                }
            }
        }
        self.pos = start;
        self.out.truncate(out_len);
        self.found.truncate(found_len);
        false
    }
}

/// A snippet being filled in: Tab goes to the next stop, Shift+Tab back.
#[derive(Clone, Debug, PartialEq)]
pub struct Session {
    pub stops: Vec<Range<usize>>,
    pub current: usize,
    /// The edit that inserted the snippet, which arrives after the session
    /// starts and must not move the stops.
    pub skip: Option<(usize, usize, usize)>,
}

impl Session {
    /// Keeps the stops where they belong after an edit that replaced
    /// `start..old_end` with text ending at `new_end`. Typing in the
    /// current stop (or at its edges) grows it; the stops after an edit
    /// move with it. False when an edit cuts into another stop, which ends
    /// the snippet.
    pub fn on_edit(&mut self, start: usize, old_end: usize, new_end: usize) -> bool {
        if self.skip.take() == Some((start, old_end, new_end)) {
            return true;
        }
        let delta = new_end as isize - old_end as isize;
        let moved = |at: usize| (at as isize + delta) as usize;
        for (ix, range) in self.stops.iter_mut().enumerate() {
            if ix == self.current && start >= range.start && old_end <= range.end {
                range.end = moved(range.end);
            } else if old_end <= range.start && !(ix < self.current && start == range.start) {
                range.start = moved(range.start);
                range.end = moved(range.end);
            } else if start >= range.end {
                // Before the edit: unchanged.
            } else {
                return false;
            }
        }
        true
    }

    /// Whether `selection` is within the current stop.
    pub fn at_stop(&self, selection: &Range<usize>) -> bool {
        let stop = &self.stops[self.current];
        selection.start >= stop.start && selection.end <= stop.end
    }
}

#[cfg(test)]
mod tests {
    use super::{Parsed, Session, families, parse, prepare};

    fn stops(snippet: &str) -> (String, Vec<String>) {
        let Parsed { text, stops } = parse(snippet);
        let shown = stops.iter().map(|r| text[r.clone()].to_string()).collect();
        (text, shown)
    }

    #[test]
    fn reads_tab_stops() {
        let (text, shown) = stops("for (${1:i} = 0; $1 < ${2:n}; $1++) {\n\t$0\n}");
        assert_eq!(text, "for (i = 0; i < n; i++) {\n\t\n}");
        assert_eq!(shown, ["i", "n", ""]);
        // "ab": $1 after the b, $0 between, last.
        let parsed = parse("a$0b$1");
        assert_eq!(parsed.stops, [2..2, 1..1]);
    }

    #[test]
    fn reads_nesting_choices_variables_and_escapes() {
        let (text, shown) =
            stops("${1:outer ${2:inner}} ${3|one,two|} ${TM_FILENAME:file} $NAME \\$x \\} \\\\");
        assert_eq!(text, "outer inner one file  $x } \\");
        assert_eq!(shown, ["outer inner", "inner", "one", ""]);
        // Not a construct: kept as written.
        let (text, _) = stops("cost: $ 5, ${oops");
        assert_eq!(text, "cost: $ 5, ${oops");
        // The end is the last stop when there is no $0.
        let parsed = parse("x");
        assert_eq!(parsed.stops, vec![1..1]);
    }

    #[test]
    fn prepares_indentation() {
        assert_eq!(
            prepare("if x {\n\t$0\n}\n", "    ", "  "),
            "if x {\n      $0\n    }"
        );
        assert_eq!(prepare("a\r\n\r\nb", "\t", "\t"), "a\n\n\tb");
    }

    #[test]
    fn stops_follow_the_edits() {
        // "fn name() {  }": stop 1 = "name" (3..7), stop 0 = 12..12.
        let mut session = Session {
            stops: vec![3..7, 12..12],
            current: 0,
            skip: Some((0, 2, 14)),
        };
        // The insertion itself is not counted.
        assert!(session.on_edit(0, 2, 14));
        assert_eq!(session.stops, [3..7, 12..12]);
        // Typing over the selected "name" with "go": 3..7 becomes 3..5.
        assert!(session.on_edit(3, 7, 5));
        assert_eq!(session.stops, [3..5, 10..10]);
        // Typing at its end grows it.
        assert!(session.on_edit(5, 5, 6));
        assert_eq!(session.stops, [3..6, 11..11]);
        // An edit before everything moves everything.
        assert!(session.on_edit(0, 0, 2));
        assert_eq!(session.stops, [5..8, 13..13]);
        // An edit across a later stop ends the snippet.
        assert!(!session.on_edit(12, 14, 12));
    }

    #[test]
    fn typescript_uses_javascript_snippets() {
        assert_eq!(families("tsx"), ["tsx", "javascript"]);
        assert_eq!(families("go"), ["go"]);
    }

    #[test]
    fn built_in_snippets_read() {
        let table: super::Table = toml::from_str(super::BUILT_IN).unwrap();
        assert!(table["php"].contains_key("fore"));
        for snippets in table.values() {
            for def in snippets.values() {
                assert!(!parse(&def.body).text.is_empty());
            }
        }
    }
}
