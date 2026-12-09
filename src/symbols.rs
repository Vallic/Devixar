//! Go to Symbol: the classes, functions and methods of the whole project by
//! name. The running language servers are asked; where none can say, the
//! project's files are read with the grammars the Structure panel uses.

use std::path::{Path, PathBuf};

use lsp_types as lsp;

use crate::languages::Languages;
use crate::matching;
use crate::outline::{self, SymbolKind};

/// No more files than this are read for the index, none larger than this.
const MOST_FILES: usize = 6000;
const LARGEST_FILE: u64 = 512 * 1024;

#[derive(Clone, Debug, PartialEq)]
pub struct ProjectSymbol {
    pub name: String,
    /// What it is in: a class, a module, a namespace. May be empty.
    pub container: String,
    pub kind: &'static str,
    pub path: PathBuf,
    /// 0-based.
    pub line: u32,
    pub column: u32,
}

impl ProjectSymbol {
    /// What a list shows beside the name: "method · Order · src/Order.php:12".
    pub fn detail(&self, root: &Path) -> String {
        let place = crate::editor::reference(root, &self.path, Some(self.line + 1));
        [self.kind, self.container.as_str(), place.as_str()]
            .into_iter()
            .filter(|part| !part.is_empty())
            .collect::<Vec<_>>()
            .join(" · ")
    }
}

/// What a language server calls a kind of symbol.
fn kind_name(kind: lsp::SymbolKind) -> &'static str {
    match kind {
        lsp::SymbolKind::FILE => "file",
        lsp::SymbolKind::MODULE => "module",
        lsp::SymbolKind::NAMESPACE => "namespace",
        lsp::SymbolKind::PACKAGE => "package",
        lsp::SymbolKind::CLASS => "class",
        lsp::SymbolKind::METHOD => "method",
        lsp::SymbolKind::PROPERTY => "property",
        lsp::SymbolKind::FIELD => "field",
        lsp::SymbolKind::CONSTRUCTOR => "constructor",
        lsp::SymbolKind::ENUM => "enum",
        lsp::SymbolKind::INTERFACE => "interface",
        lsp::SymbolKind::FUNCTION => "function",
        lsp::SymbolKind::VARIABLE => "variable",
        lsp::SymbolKind::CONSTANT => "constant",
        lsp::SymbolKind::ENUM_MEMBER => "enum member",
        lsp::SymbolKind::STRUCT => "struct",
        lsp::SymbolKind::TYPE_PARAMETER => "type",
        _ => "",
    }
}

/// A server's answer as symbols, in its order; those that are not in a
/// file are left out. A location without a range is the file's start.
pub fn from_response(response: lsp::WorkspaceSymbolResponse) -> Vec<ProjectSymbol> {
    let symbol = |name: String,
                  kind: lsp::SymbolKind,
                  container: Option<String>,
                  uri: &lsp::Uri,
                  at: Option<lsp::Position>| {
        Some(ProjectSymbol {
            name,
            container: container.unwrap_or_default(),
            kind: kind_name(kind),
            path: crate::lsp::uri_to_path(uri)?,
            line: at.map_or(0, |at| at.line),
            column: at.map_or(0, |at| at.character),
        })
    };
    match response {
        lsp::WorkspaceSymbolResponse::Flat(symbols) => symbols
            .into_iter()
            .filter_map(|s| {
                let at = s.location.range.start;
                symbol(s.name, s.kind, s.container_name, &s.location.uri, Some(at))
            })
            .collect(),
        lsp::WorkspaceSymbolResponse::Nested(symbols) => symbols
            .into_iter()
            .filter_map(|s| match &s.location {
                lsp::OneOf::Left(location) => {
                    let at = location.range.start;
                    symbol(s.name, s.kind, s.container_name, &location.uri, Some(at))
                }
                lsp::OneOf::Right(location) => {
                    symbol(s.name, s.kind, s.container_name, &location.uri, None)
                }
            })
            .collect(),
    }
}

/// The symbols of one file's text that Go to Symbol lists: what has a name
/// worth going to, not every variable and field.
pub fn of_text(path: &Path, grammar: &str, text: &str) -> Vec<ProjectSymbol> {
    let mut found = Vec::new();
    // The symbols a symbol is inside of, by depth.
    let mut inside: Vec<(usize, String)> = Vec::new();
    // Byte offsets to lines, walking forward: symbols come in file order.
    let (mut line, mut line_start, mut at) = (0u32, 0usize, 0usize);
    for symbol in outline::outline(grammar, text) {
        inside.retain(|(depth, _)| *depth < symbol.depth);
        let kind = match symbol.kind {
            SymbolKind::Function => "function",
            SymbolKind::Method => "method",
            SymbolKind::Class => "class",
            SymbolKind::Interface => "interface",
            SymbolKind::Enum => "enum",
            SymbolKind::Module => "module",
            SymbolKind::Constant => "constant",
            SymbolKind::Type => "type",
            // A Rust `impl` is not gone to by name: its type is, and its
            // methods are.
            SymbolKind::Impl
            | SymbolKind::Variable
            | SymbolKind::Field
            | SymbolKind::Heading
            | SymbolKind::Other => "",
        };
        if !kind.is_empty() && symbol.name_start >= at && symbol.name_start <= text.len() {
            for (ix, byte) in text.as_bytes()[at..symbol.name_start].iter().enumerate() {
                if *byte == b'\n' {
                    line += 1;
                    line_start = at + ix + 1;
                }
            }
            at = symbol.name_start;
            found.push(ProjectSymbol {
                name: symbol.name.clone(),
                container: inside
                    .last()
                    .map(|(_, name)| name.clone())
                    .unwrap_or_default(),
                kind,
                path: path.to_path_buf(),
                line,
                column: text[line_start..at].chars().count() as u32,
            });
        }
        let name = symbol.name.strip_prefix("impl ").unwrap_or(&symbol.name);
        inside.push((symbol.depth, name.to_string()));
    }
    found
}

/// The symbols of the project's `files` (paths in `root`), read from disk.
pub fn index(
    root: &Path,
    files: &[std::path::PathBuf],
    languages: &Languages,
) -> Vec<ProjectSymbol> {
    let mut found = Vec::new();
    for relative in files.iter().take(MOST_FILES) {
        let path = root.join(relative);
        let Some(language) = languages.for_path(&path) else {
            continue;
        };
        if std::fs::metadata(&path).is_ok_and(|meta| meta.len() > LARGEST_FILE) {
            continue;
        }
        let Ok(text) = std::fs::read_to_string(&path) else {
            continue;
        };
        found.extend(of_text(&path, language.grammar(), &text));
    }
    found
}

/// The symbols whose names fit `query`, the best fits first and the
/// shorter names before the longer, `limit` at most.
pub fn fitting(symbols: &[ProjectSymbol], query: &str, limit: usize) -> Vec<ProjectSymbol> {
    let mut fits: Vec<(matching::Fit, usize, usize)> = symbols
        .iter()
        .enumerate()
        .filter_map(|(ix, symbol)| {
            let fit = matching::fit(query, &symbol.name)?;
            // Letters scattered over a name are no match in a whole project.
            (fit != matching::Fit::Scattered).then_some((fit, symbol.name.len(), ix))
        })
        .collect();
    fits.sort();
    fits.into_iter()
        .take(limit)
        .map(|(_, _, ix)| symbols[ix].clone())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::{ProjectSymbol, fitting, from_response, of_text};
    use std::path::{Path, PathBuf};

    #[test]
    fn reads_both_shapes_of_a_servers_answer() {
        let flat = serde_json::json!([
            {
                "name": "load", "kind": 6, "containerName": "Order",
                "location": {"uri": "file:///work/src/Order.php",
                    "range": {"start": {"line": 11, "character": 25}, "end": {"line": 11, "character": 29}}}
            },
            {
                "name": "elsewhere", "kind": 12,
                "location": {"uri": "untitled:Untitled-1",
                    "range": {"start": {"line": 0, "character": 0}, "end": {"line": 0, "character": 0}}}
            }
        ]);
        let symbols = from_response(serde_json::from_value(flat).unwrap());
        assert_eq!(
            symbols,
            [ProjectSymbol {
                name: "load".into(),
                container: "Order".into(),
                kind: "method",
                path: PathBuf::from("/work/src/Order.php"),
                line: 11,
                column: 25,
            }]
        );
        assert_eq!(
            symbols[0].detail(Path::new("/work")),
            "method · Order · src/Order.php:12"
        );
        // A location that is only a file.
        let nested = serde_json::json!([
            {"name": "Cart", "kind": 5, "location": {"uri": "file:///work/cart.ts"}}
        ]);
        let symbols = from_response(serde_json::from_value(nested).unwrap());
        assert_eq!(
            (symbols[0].name.as_str(), symbols[0].kind, symbols[0].line),
            ("Cart", "class", 0)
        );
        assert_eq!(symbols[0].detail(Path::new("/work")), "class · cart.ts:1");
        let none: lsp_types::WorkspaceSymbolResponse =
            serde_json::from_value(serde_json::json!([])).unwrap();
        assert!(from_response(none).is_empty());
    }

    #[test]
    fn reads_a_files_symbols_with_what_they_are_in() {
        let text = "struct Basket {\n    total: u32,\n}\n\nimpl Basket {\n    fn grand_total(&self) -> u32 {\n        self.total\n    }\n}\n\nfn main() {}\n";
        let symbols = of_text(Path::new("/work/src/main.rs"), "rust", text);
        let seen: Vec<(&str, &str, &str, u32, u32)> = symbols
            .iter()
            .map(|s| {
                (
                    s.name.as_str(),
                    s.kind,
                    s.container.as_str(),
                    s.line,
                    s.column,
                )
            })
            .collect();
        assert!(seen.contains(&("Basket", "class", "", 0, 7)), "{seen:?}");
        assert!(
            seen.contains(&("grand_total", "method", "Basket", 5, 7)),
            "{seen:?}"
        );
        assert!(seen.contains(&("main", "function", "", 10, 3)), "{seen:?}");
        // Fields are not listed.
        assert!(!seen.iter().any(|s| s.0 == "total"), "{seen:?}");
    }

    #[test]
    fn lists_the_best_fits_first() {
        let symbol = |name: &str| ProjectSymbol {
            name: name.into(),
            container: String::new(),
            kind: "function",
            path: PathBuf::from("/work/a.rs"),
            line: 0,
            column: 0,
        };
        let all = [
            symbol("subtotal"),
            symbol("grand_total"),
            symbol("total_price"),
            symbol("total"),
            symbol("trot_all"),
        ];
        let names: Vec<String> = fitting(&all, "total", 10)
            .into_iter()
            .map(|s| s.name)
            .collect();
        assert_eq!(names, ["total", "total_price", "grand_total", "subtotal"]);
        assert_eq!(fitting(&all, "gt", 10)[0].name, "grand_total");
        assert_eq!(fitting(&all, "total", 2).len(), 2);
    }
}
