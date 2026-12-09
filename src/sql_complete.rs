//! Completion in .sql files: the tables of the file's connection after
//! FROM, JOIN, INTO and UPDATE, the columns of the tables a statement reads
//! elsewhere (an alias's after `alias.`), SQL's keywords, and the file's own
//! words.

use std::ops::Range;
use std::path::PathBuf;
use std::rc::Rc;

use anyhow::Result;
use gpui_kit::component::input::{CompletionProvider, Rope, RopeExt as _};
use gpui_kit::*;
use lsp_types::{self as lsp, CompletionContext, CompletionResponse};

use crate::databases::DatabasesPanel;
use crate::db::{Kind, Schema};

/// Larger files (dumps) are not scanned: it happens on every letter typed.
const SCAN_LIMIT: usize = 2 * 1024 * 1024;
/// No more names than this are offered.
const LIMIT: usize = 200;

const KEYWORDS: &[&str] = &[
    "SELECT",
    "FROM",
    "WHERE",
    "AND",
    "OR",
    "NOT",
    "NULL",
    "IS",
    "IN",
    "LIKE",
    "ILIKE",
    "BETWEEN",
    "EXISTS",
    "JOIN",
    "LEFT",
    "RIGHT",
    "INNER",
    "OUTER",
    "CROSS",
    "FULL",
    "ON",
    "USING",
    "AS",
    "ORDER",
    "GROUP",
    "BY",
    "HAVING",
    "LIMIT",
    "OFFSET",
    "DISTINCT",
    "INSERT",
    "INTO",
    "VALUES",
    "UPDATE",
    "SET",
    "DELETE",
    "CREATE",
    "TABLE",
    "ALTER",
    "DROP",
    "INDEX",
    "VIEW",
    "PRIMARY",
    "KEY",
    "FOREIGN",
    "REFERENCES",
    "DEFAULT",
    "UNIQUE",
    "UNION",
    "ALL",
    "CASE",
    "WHEN",
    "THEN",
    "ELSE",
    "END",
    "ASC",
    "DESC",
    "COUNT",
    "SUM",
    "AVG",
    "MIN",
    "MAX",
    "COALESCE",
    "TRUNCATE",
    "RETURNING",
    "WITH",
    "EXPLAIN",
    "SHOW",
    "DESCRIBE",
    "BEGIN",
    "COMMIT",
    "ROLLBACK",
    "TRUE",
    "FALSE",
];

/// Names that must be quoted to be a table's or column's.
const RESERVED: &[&str] = &[
    "all",
    "and",
    "as",
    "asc",
    "between",
    "by",
    "case",
    "check",
    "column",
    "create",
    "default",
    "delete",
    "desc",
    "distinct",
    "drop",
    "else",
    "end",
    "exists",
    "from",
    "grant",
    "group",
    "having",
    "in",
    "index",
    "insert",
    "into",
    "is",
    "join",
    "key",
    "like",
    "limit",
    "not",
    "null",
    "on",
    "or",
    "order",
    "primary",
    "references",
    "select",
    "set",
    "table",
    "then",
    "to",
    "union",
    "unique",
    "update",
    "user",
    "using",
    "values",
    "when",
    "where",
    "with",
];

/// After these come tables.
const TABLE_WORDS: &[&str] = &[
    "from", "join", "update", "into", "table", "describe", "truncate",
];

/// The words that begin a part of a statement: after a comma, the nearest
/// one says whether a table or a column comes next.
const CLAUSE_WORDS: &[&str] = &[
    "select",
    "from",
    "where",
    "set",
    "by",
    "on",
    "having",
    "values",
    "into",
    "join",
    "and",
    "or",
    "returning",
    "using",
];

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum What {
    Table,
    Column,
    Keyword,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Candidate {
    pub label: String,
    /// What goes in the text: the name, quoted when it must be.
    pub insert: String,
    pub what: What,
    pub detail: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
enum Token {
    /// A name or a keyword, unquoted.
    Word(String),
    /// A name in quotes (`` `x` `` or `"x"`), without them.
    Quoted(String),
    Str,
    Punct(char),
}

/// What `text` is made of, with where each token begins; and whether it
/// ends inside a string, a quoted name or a comment.
fn tokenize(text: &str, kind: Kind) -> (Vec<(usize, Token)>, bool) {
    let mut tokens = Vec::new();
    let bytes = text.as_bytes();
    let mut at = 0;
    while at < text.len() {
        let c = text[at..].chars().next().unwrap_or(' ');
        let rest = &text[at..];
        if c.is_whitespace() {
            at += c.len_utf8();
        } else if rest.starts_with("--") || (c == '#' && kind != Kind::Postgres) {
            match rest.find('\n') {
                Some(end) => at += end + 1,
                None => return (tokens, true),
            }
        } else if let Some(comment) = rest.strip_prefix("/*") {
            match comment.find("*/") {
                Some(end) => at += end + 4,
                None => return (tokens, true),
            }
        } else if c == '\'' || c == '`' || c == '"' {
            // A quote is escaped by doubling it.
            let mut end = at + 1;
            let mut closed = false;
            while end < text.len() {
                if bytes[end] == c as u8 {
                    if bytes.get(end + 1) == Some(&(c as u8)) {
                        end += 2;
                        continue;
                    }
                    closed = true;
                    break;
                }
                if c == '\'' && bytes[end] == b'\\' && kind != Kind::Postgres {
                    end += 1;
                }
                end += 1;
            }
            if !closed {
                return (tokens, true);
            }
            let token = if c == '\'' {
                Token::Str
            } else {
                Token::Quoted(text[at + 1..end].replace(&format!("{c}{c}"), &c.to_string()))
            };
            tokens.push((at, token));
            at = end + 1;
        } else if is_name_char(c) {
            let len = rest.find(|c: char| !is_name_char(c)).unwrap_or(rest.len());
            tokens.push((at, Token::Word(rest[..len].to_string())));
            at += len;
        } else {
            tokens.push((at, Token::Punct(c)));
            at += c.len_utf8();
        }
    }
    (tokens, false)
}

fn is_name_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_' || c == '$'
}

fn is_word(token: Option<&Token>, words: &[&str]) -> bool {
    matches!(token, Some(Token::Word(w)) if words.iter().any(|k| w.eq_ignore_ascii_case(k)))
}

fn is_keyword(word: &str) -> bool {
    KEYWORDS.iter().any(|k| word.eq_ignore_ascii_case(k))
}

fn name_of(token: &Token) -> Option<&str> {
    match token {
        Token::Word(w) if !is_keyword(w) => Some(w),
        Token::Quoted(w) => Some(w),
        _ => None,
    }
}

/// The tables a statement reads or writes, each with its alias.
fn table_refs(tokens: &[Token]) -> Vec<(String, Option<String>)> {
    let mut refs = Vec::new();
    let mut ix = 0;
    while ix < tokens.len() {
        if !is_word(tokens.get(ix), &["from", "join", "update", "into"]) {
            ix += 1;
            continue;
        }
        let list = is_word(tokens.get(ix), &["from"]);
        ix += 1;
        // schema.table
        while let Some(first) = tokens.get(ix).and_then(name_of) {
            let mut name = first.to_string();
            ix += 1;
            while tokens.get(ix) == Some(&Token::Punct('.')) {
                let Some(part) = tokens.get(ix + 1).and_then(name_of) else {
                    break;
                };
                name = format!("{name}.{part}");
                ix += 2;
            }
            if is_word(tokens.get(ix), &["as"]) {
                ix += 1;
            }
            let alias = tokens.get(ix).and_then(name_of).map(str::to_string);
            if alias.is_some() {
                ix += 1;
            }
            refs.push((name, alias));
            if list && tokens.get(ix) == Some(&Token::Punct(',')) {
                ix += 1;
            } else {
                break;
            }
        }
    }
    refs
}

/// How well `name` goes with what is typed: 0 begins with it, 1 has a
/// word of it (after `_` or `.`) begin with it.
fn rank(name: &str, typed: &str) -> Option<u8> {
    if typed.is_empty() {
        return Some(1);
    }
    let (name, typed) = (name.to_lowercase(), typed.to_lowercase());
    if name.starts_with(&typed) {
        Some(0)
    } else if name
        .split(['_', '.'])
        .skip(1)
        .any(|part| part.starts_with(&typed))
    {
        Some(1)
    } else {
        None
    }
}

/// `name` as SQL must have it: quoted when it is not a plain lower-case
/// (any case outside PostgreSQL) name, or is a keyword.
fn quoted(name: &str, kind: Kind) -> String {
    let plain = name
        .chars()
        .next()
        .is_some_and(|c| c.is_alphabetic() || c == '_')
        && name.chars().all(|c| c.is_alphanumeric() || c == '_')
        && (kind != Kind::Postgres || !name.chars().any(char::is_uppercase))
        && !RESERVED.iter().any(|r| name.eq_ignore_ascii_case(r));
    if plain {
        name.to_string()
    } else {
        kind.quote(name)
    }
}

/// What to offer at byte `offset` of `text`: the range of what is typed
/// there, which the chosen name replaces, and the names, best first.
/// While typing (`invoked` false) nothing is offered before a letter.
pub fn candidates(
    text: &str,
    offset: usize,
    schema: Option<&Schema>,
    kind: Kind,
    invoked: bool,
) -> (Range<usize>, Vec<Candidate>) {
    let offset = offset.min(text.len());
    let none = (offset..offset, Vec::new());
    // The statement the caret is in: from the last `;` before it to the
    // next after it.
    let start = crate::db::statements(text)
        .into_iter()
        .filter(|r| r.start <= offset && !text[r.end..offset.max(r.end)].contains(';'))
        .map(|r| r.start)
        .next_back()
        .unwrap_or(offset);
    let end = text[offset..].find(';').map_or(text.len(), |e| offset + e);
    let statement = &text[start..end];
    let caret = offset - start;

    let before = &statement[..caret];
    let typed_len = before
        .chars()
        .rev()
        .take_while(|c| is_name_char(*c))
        .map(char::len_utf8)
        .sum::<usize>();
    let word_start = caret - typed_len;
    let typed = &before[word_start..];
    if typed.starts_with(|c: char| c.is_ascii_digit()) {
        return none;
    }
    // Typing inside a quote: the name goes in as it is.
    let open_quote = before[..word_start].ends_with(['`', '"']);
    let scan_to = if open_quote {
        word_start - 1
    } else {
        word_start
    };
    let (tokens_before, open) = tokenize(&before[..scan_to], kind);
    if open {
        return none;
    }
    let (all, _) = tokenize(statement, kind);
    let tokens: Vec<Token> = all
        .into_iter()
        .filter(|(at, _)| *at < scan_to || *at >= caret)
        .map(|(_, t)| t)
        .collect();
    let mut previous: Vec<Token> = tokens_before.into_iter().map(|(_, t)| t).collect();
    let qualifier = if previous.last() == Some(&Token::Punct('.')) {
        previous.pop();
        previous.pop().and_then(|t| match t {
            Token::Word(w) | Token::Quoted(w) => Some(w),
            _ => None,
        })
    } else {
        None
    };
    if !invoked && typed.is_empty() && qualifier.is_none() {
        return none;
    }
    let quote = |name: &str| {
        if open_quote {
            name.to_string()
        } else {
            quoted(name, kind)
        }
    };
    let quote_table = |name: &str| name.split('.').map(&quote).collect::<Vec<_>>().join(".");
    let refs = table_refs(&tokens);
    let mut found: Vec<(u8, Candidate)> = Vec::new();
    let columns = |table: &crate::db::SchemaTable| {
        table
            .columns
            .iter()
            .filter_map(|(name, type_name)| {
                Some((
                    rank(name, typed)?,
                    Candidate {
                        label: name.clone(),
                        insert: quote(name),
                        what: What::Column,
                        detail: Some(format!("{type_name} · {}", table.name)),
                    },
                ))
            })
            .collect::<Vec<_>>()
    };

    if let Some(qualifier) = qualifier {
        let Some(schema) = schema else {
            return none;
        };
        // An alias, a table, or PostgreSQL's schema of tables.
        let table = refs
            .iter()
            .find(|(_, alias)| {
                alias
                    .as_ref()
                    .is_some_and(|a| a.eq_ignore_ascii_case(&qualifier))
            })
            .map(|(name, _)| name.as_str())
            .unwrap_or(&qualifier);
        if let Some(table) = schema.table(table) {
            found.extend(columns(table));
        } else {
            let prefix = format!("{qualifier}.");
            for table in &schema.tables {
                let Some(rest) = table
                    .name
                    .get(..prefix.len())
                    .filter(|p| p.eq_ignore_ascii_case(&prefix))
                    .map(|_| table.name[prefix.len()..].to_string())
                else {
                    continue;
                };
                if let Some(r) = rank(&rest, typed) {
                    found.push((
                        r,
                        Candidate {
                            insert: quote(&rest),
                            label: rest,
                            what: What::Table,
                            detail: Some("table".into()),
                        },
                    ));
                }
            }
        }
    } else {
        let last = previous.last();
        let tables = is_word(last, TABLE_WORDS)
            || last == Some(&Token::Punct(','))
                && previous
                    .iter()
                    .rev()
                    .find(|t| is_word(Some(t), CLAUSE_WORDS))
                    .is_some_and(|t| is_word(Some(t), &["from"]));
        // After a name comes a keyword (an alias, AS, WHERE): no names.
        let after_name = last.and_then(name_of).is_some();
        if let Some(schema) = schema.filter(|_| !after_name) {
            if tables {
                for table in &schema.tables {
                    if let Some(r) = rank(&table.name, typed) {
                        found.push((
                            r,
                            Candidate {
                                label: table.name.clone(),
                                insert: quote_table(&table.name),
                                what: What::Table,
                                detail: Some(format!("{} columns", table.columns.len())),
                            },
                        ));
                    }
                }
            } else {
                let read: Vec<&crate::db::SchemaTable> = refs
                    .iter()
                    .filter_map(|(name, _)| schema.table(name))
                    .collect();
                // Nothing read yet (SELECT before FROM): every table's.
                let read = if read.is_empty() {
                    schema.tables.iter().collect()
                } else {
                    read
                };
                for table in read {
                    found.extend(columns(table));
                }
            }
        }
        // Where a table goes, no keyword does.
        if !typed.is_empty() && !open_quote && !tables {
            let lower = typed.chars().all(|c| !c.is_uppercase());
            for keyword in KEYWORDS {
                if keyword.to_lowercase().starts_with(&typed.to_lowercase())
                    && !keyword.eq_ignore_ascii_case(typed)
                {
                    let word = if lower {
                        keyword.to_lowercase()
                    } else {
                        keyword.to_string()
                    };
                    found.push((
                        2,
                        Candidate {
                            label: word.clone(),
                            insert: word,
                            what: What::Keyword,
                            detail: None,
                        },
                    ));
                }
            }
        }
    }
    // Best first, in the schema's order; each name once.
    found.sort_by_key(|(rank, _)| *rank);
    let mut seen = std::collections::HashSet::new();
    let found = found
        .into_iter()
        .map(|(_, c)| c)
        .filter(|c| seen.insert((c.label.clone(), c.what as u8)))
        .take(LIMIT)
        .collect();
    (start + word_start..offset, found)
}

/// Completion of a .sql file, with the names of the connection it runs on.
pub struct SqlProvider {
    pub panel: WeakEntity<DatabasesPanel>,
    pub path: PathBuf,
}

impl CompletionProvider for SqlProvider {
    fn completions(
        &self,
        text: &Rope,
        offset: usize,
        trigger: CompletionContext,
        _: &mut Window,
        cx: &mut App,
    ) -> Task<Result<CompletionResponse>> {
        let invoked = trigger.trigger_kind == lsp::CompletionTriggerKind::INVOKED;
        let (schema, kind) = self
            .panel
            .upgrade()
            .and_then(|panel| {
                panel.update(cx, |panel, cx| {
                    let conn = panel.connection_for(&self.path)?;
                    let (id, kind) = (conn.id.clone(), conn.kind);
                    Some((panel.schema(&id, cx), kind))
                })
            })
            .unwrap_or((None, Kind::MySql));
        let words = crate::settings::Settings::global(cx).word_completion;
        let text = text.clone();
        cx.background_spawn(async move {
            if text.len() > SCAN_LIMIT {
                return Ok(CompletionResponse::Array(Vec::new()));
            }
            let string = text.to_string();
            let (range, found) = candidates(&string, offset, schema.as_deref(), kind, invoked);
            let range = lsp::Range {
                start: text.offset_to_position(range.start),
                end: text.offset_to_position(range.end),
            };
            let mut items: Vec<lsp::CompletionItem> = found
                .into_iter()
                .map(|c| lsp::CompletionItem {
                    label: c.label,
                    kind: Some(match c.what {
                        What::Table => lsp::CompletionItemKind::STRUCT,
                        What::Column => lsp::CompletionItemKind::FIELD,
                        What::Keyword => lsp::CompletionItemKind::KEYWORD,
                    }),
                    detail: c.detail,
                    text_edit: Some(lsp::CompletionTextEdit::Edit(lsp::TextEdit {
                        range,
                        new_text: c.insert,
                    })),
                    ..Default::default()
                })
                .collect();
            if words {
                let least = if invoked {
                    1
                } else {
                    crate::words::WHILE_TYPING
                };
                let known: std::collections::HashSet<String> =
                    items.iter().map(|i| i.label.to_lowercase()).collect();
                items.extend(
                    crate::words::items(&text, offset, least)
                        .into_iter()
                        .filter(|i| !known.contains(&i.label.to_lowercase())),
                );
            }
            Ok(CompletionResponse::Array(items))
        })
    }

    fn is_completion_trigger(&self, _: usize, new_text: &str, _: &mut App) -> bool {
        new_text
            .chars()
            .last()
            .is_some_and(|c| is_name_char(c) || c == '.')
    }
}

/// The provider of a .sql tab, whose schema starts loading now.
pub fn provider(
    panel: &Entity<DatabasesPanel>,
    path: PathBuf,
    cx: &mut App,
) -> Rc<dyn CompletionProvider> {
    panel.update(cx, |panel, cx| {
        if let Some(id) = panel.connection_for(&path).map(|c| c.id.clone()) {
            panel.schema(&id, cx);
        }
    });
    Rc::new(SqlProvider {
        panel: panel.downgrade(),
        path,
    })
}

#[cfg(test)]
mod tests {
    use super::{candidates, quoted};
    use crate::db::{Kind, Schema, SchemaTable};

    fn schema() -> Schema {
        let table = |name: &str, columns: &[&str]| SchemaTable {
            name: name.into(),
            columns: columns
                .iter()
                .map(|c| (c.to_string(), "int".into()))
                .collect(),
        };
        Schema {
            tables: vec![
                table("users", &["id", "name", "created_at"]),
                table("orders", &["id", "user_id", "total"]),
                table("order", &["id"]),
                table("audit.log", &["id", "message"]),
            ],
        }
    }

    /// The labels offered where `|` is.
    fn offered(text: &str, invoked: bool) -> Vec<String> {
        let offset = text.find('|').unwrap();
        let text = text.replace('|', "");
        candidates(&text, offset, Some(&schema()), Kind::MySql, invoked)
            .1
            .into_iter()
            .map(|c| c.label)
            .collect()
    }

    fn first(mut found: Vec<String>, n: usize) -> Vec<String> {
        found.truncate(n);
        found
    }

    fn inserted(text: &str, label: &str, kind: Kind) -> String {
        let offset = text.find('|').unwrap();
        let text = text.replace('|', "");
        let (range, found) = candidates(&text, offset, Some(&schema()), kind, true);
        let c = found.into_iter().find(|c| c.label == label).unwrap();
        format!("{}{}{}", &text[..range.start], c.insert, &text[range.end..])
    }

    #[test]
    fn tables_after_from_join_into_and_update() {
        assert_eq!(offered("SELECT * FROM us|", false), ["users"]);
        assert_eq!(
            offered("SELECT * FROM users u JOIN or|", false),
            ["orders", "order"]
        );
        assert_eq!(
            first(offered("INSERT INTO |", true), 4),
            ["users", "orders", "order", "audit.log"]
        );
        assert_eq!(first(offered("UPDATE ord|", false), 2), ["orders", "order"]);
        assert_eq!(
            first(offered("SELECT * FROM users, ord|", false), 2),
            ["orders", "order"]
        );
    }

    #[test]
    fn columns_of_the_tables_read() {
        assert_eq!(offered("SELECT na| FROM users", false), ["name"]);
        // A word of the name: created_at for "at".
        assert_eq!(
            offered("SELECT * FROM users WHERE at|", false),
            ["created_at"]
        );
        assert_eq!(
            offered("SELECT * FROM orders WHERE |", true),
            ["id", "user_id", "total"]
        );
        // An alias, and a table named in full.
        assert_eq!(
            offered("SELECT o.| FROM orders o", false),
            ["id", "user_id", "total"]
        );
        assert_eq!(offered("SELECT users.na| FROM users", false), ["name"]);
        // Nothing read yet: every table's.
        assert!(offered("SELECT user|", false).contains(&"user_id".to_string()));
        // A schema's tables.
        assert_eq!(offered("SELECT * FROM audit.|", false), ["log"]);
    }

    #[test]
    fn keywords_follow_the_case_typed() {
        assert!(offered("SELECT * FROM users WH|", false).contains(&"WHERE".to_string()));
        assert!(offered("select * from users wh|", false).contains(&"where".to_string()));
        // After a name: a keyword, not more names.
        assert_eq!(
            offered("SELECT * FROM users u|", false),
            ["using", "update", "unique", "union"]
        );
    }

    #[test]
    fn nothing_in_strings_comments_numbers_or_before_a_letter() {
        assert!(offered("SELECT * FROM users WHERE name = 'us|", false).is_empty());
        assert!(offered("-- from us|", false).is_empty());
        assert!(offered("SELECT * FROM users LIMIT 5|", false).is_empty());
        assert!(offered("SELECT * FROM |", false).is_empty());
    }

    #[test]
    fn the_statement_at_the_caret_only() {
        assert_eq!(
            offered("SELECT * FROM orders;\nSELECT na| FROM users", false),
            ["name"]
        );
        assert_eq!(
            offered("SELECT * FROM users;\nSELECT to| FROM orders;", false),
            ["total"]
        );
    }

    #[test]
    fn names_are_quoted_when_they_must_be() {
        assert_eq!(
            inserted("SELECT * FROM ord|", "order", Kind::MySql),
            "SELECT * FROM `order`"
        );
        assert_eq!(
            inserted("SELECT * FROM ord|", "orders", Kind::MySql),
            "SELECT * FROM orders"
        );
        assert_eq!(
            inserted("SELECT * FROM aud|", "audit.log", Kind::Postgres),
            "SELECT * FROM audit.log"
        );
        assert_eq!(
            inserted("SELECT * FROM `ord|", "order", Kind::MySql),
            "SELECT * FROM `order"
        );
        assert_eq!(quoted("Users", Kind::Postgres), "\"Users\"");
        assert_eq!(quoted("Users", Kind::Sqlite), "Users");
        assert_eq!(quoted("user", Kind::Sqlite), "\"user\"");
        assert_eq!(quoted("first name", Kind::MySql), "`first name`");
    }
}
