//! Completion from the words of the file itself: for files without a
//! language server, and for when the server has nothing to offer.

use anyhow::Result;
use gpui_kit::component::input::{CompletionProvider, Rope, RopeExt as _};
use gpui_kit::*;
use lsp_types::{self as lsp, CompletionContext, CompletionResponse};

/// Larger texts are not scanned: it happens on every letter typed.
const SCAN_LIMIT: usize = 2 * 1024 * 1024;
/// No more words than this are offered.
const LIMIT: usize = 40;

fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// The words of `text` that begin with `prefix` (whatever the case), the
/// one nearest to byte `caret` first, each once, `limit` at most. The word
/// being typed at the caret is not one of them, and neither is `prefix`
/// itself.
pub fn words(text: &str, prefix: &str, caret: usize, limit: usize) -> Vec<String> {
    if prefix.is_empty() {
        return Vec::new();
    }
    let wanted = prefix.to_lowercase();
    let mut found: Vec<(usize, &str)> = Vec::new();
    let mut start = None;
    for (at, c) in text.char_indices().chain([(text.len(), ' ')]) {
        match (start, is_word(c)) {
            (None, true) => start = Some(at),
            (Some(from), false) => {
                start = None;
                let word = &text[from..at];
                // Not a number, not the word the caret is in or behind.
                let typed = (from..=at).contains(&caret);
                if !typed
                    && word.len() > prefix.len()
                    && !word.starts_with(|c: char| c.is_ascii_digit())
                    && word.to_lowercase().starts_with(&wanted)
                {
                    found.push((from.abs_diff(caret), word));
                }
            }
            _ => {}
        }
    }
    found.sort();
    let mut seen = std::collections::HashSet::new();
    found
        .into_iter()
        .filter(|(_, word)| seen.insert(*word))
        .take(limit)
        .map(|(_, word)| word.to_string())
        .collect()
}

/// While typing, words are offered from this many letters on; when asked
/// for (Ctrl+Space), from the first.
pub const WHILE_TYPING: usize = 3;

/// The words to offer at `offset`, as completion items that replace what
/// is typed of the word, once `least` letters of it are typed.
pub fn items(text: &Rope, offset: usize, least: usize) -> Vec<lsp::CompletionItem> {
    if text.len() > SCAN_LIMIT {
        return Vec::new();
    }
    let offset = offset.min(text.len());
    let row = text.offset_to_position(offset).line as usize;
    let line_start = text.line_start_offset(row);
    let before = text.slice(line_start..offset).to_string();
    let typed = before
        .char_indices()
        .rev()
        .take_while(|(_, c)| is_word(*c))
        .last()
        .map_or(before.len(), |(at, _)| at);
    let prefix = &before[typed..];
    if prefix.chars().count() < least {
        return Vec::new();
    }
    let range = lsp::Range {
        start: text.offset_to_position(line_start + typed),
        end: text.offset_to_position(offset),
    };
    words(&text.to_string(), prefix, offset, LIMIT)
        .into_iter()
        .map(|word| lsp::CompletionItem {
            label: word.clone(),
            kind: Some(lsp::CompletionItemKind::TEXT),
            text_edit: Some(lsp::CompletionTextEdit::Edit(lsp::TextEdit {
                range,
                new_text: word,
            })),
            ..Default::default()
        })
        .collect()
}

/// Whether the end of `before`, a line up to the caret, is in a comment
/// that `comment` begins or in a "string": by the looks of the line alone,
/// which is enough for not bringing the list up while writing either.
pub fn in_prose(before: &str, comment: Option<&str>) -> bool {
    comment.is_some_and(|comment| before.contains(comment))
        || before.trim_start().starts_with(['*', '#'])
            && comment.is_some_and(|comment| comment == "//" || comment == "#")
        || before.matches('"').count() % 2 == 1
}

/// How many letters must be typed at `offset` for the words to be offered:
/// one when the completion was asked for, more when it comes of typing,
/// and `None`, for not at all, when that is in a comment or a string.
pub fn least(
    trigger: &CompletionContext,
    text: &Rope,
    offset: usize,
    comment: Option<&str>,
) -> Option<usize> {
    if trigger.trigger_kind == lsp::CompletionTriggerKind::INVOKED {
        return Some(1);
    }
    let offset = offset.min(text.len());
    let row = text.offset_to_position(offset).line as usize;
    let before = text.slice(text.line_start_offset(row)..offset).to_string();
    (!in_prose(&before, comment)).then_some(WHILE_TYPING)
}

/// A file's completion when it has no language server.
pub struct WordProvider {
    /// Offer words while typing. Not in prose (Markdown, plain text), where
    /// every other word would bring the list up: there it is asked for.
    pub typing: bool,
    /// What begins a comment to the end of the line in the file's language.
    pub comment: Option<String>,
}

impl CompletionProvider for WordProvider {
    fn completions(
        &self,
        text: &Rope,
        offset: usize,
        trigger: CompletionContext,
        _: &mut Window,
        cx: &mut App,
    ) -> Task<Result<CompletionResponse>> {
        if !crate::settings::Settings::global(cx).word_completion {
            return Task::ready(Ok(CompletionResponse::Array(Vec::new())));
        }
        let Some(least) = least(&trigger, text, offset, self.comment.as_deref()) else {
            return Task::ready(Ok(CompletionResponse::Array(Vec::new())));
        };
        let text = text.clone();
        cx.background_spawn(
            async move { Ok(CompletionResponse::Array(items(&text, offset, least))) },
        )
    }

    fn is_completion_trigger(&self, _: usize, new_text: &str, _: &mut App) -> bool {
        self.typing && new_text.chars().last().is_some_and(is_word)
    }
}

#[cfg(test)]
mod tests {
    use super::{in_prose, items, words};
    use gpui_kit::component::input::Rope;

    #[test]
    fn offers_the_files_words_nearest_first() {
        let text = "let total_price = 1;\nlet totalTax = 2;\nprint(to);\nlet Total = 3;";
        let caret = text.find("to)").unwrap() + 2;
        assert_eq!(
            words(text, "to", caret, 10),
            ["Total", "totalTax", "total_price"]
        );
        // Each word once; the one being typed is not offered to itself.
        let text = "value value valu";
        assert_eq!(words(text, "valu", text.len(), 10), ["value"]);
        assert_eq!(words("abc abcd", "abc", 3, 10), ["abcd"]);
        // Numbers are no words, the limit holds.
        assert!(words("12345 12", "12", 8, 10).is_empty());
        assert_eq!(words("aaa1 aaa2 aaa3 aa", "aa", 17, 2).len(), 2);
        assert_eq!(
            words("čaj čajnik ča", "ča", "čaj čajnik ča".len(), 10),
            ["čajnik", "čaj"]
        );
    }

    #[test]
    fn knows_comments_and_strings_by_the_line() {
        assert!(in_prose("    let x = 1; // the tot", Some("//")));
        assert!(in_prose("# a comm", Some("#")));
        assert!(in_prose("     * part of a doc comm", Some("//")));
        assert!(in_prose("let name = \"Jo", Some("//")));
        assert!(!in_prose("let name = \"Jo\"; let tot", Some("//")));
        assert!(!in_prose("    let tot", Some("//")));
        assert!(!in_prose("a * b + tot", Some("//")));
        assert!(!in_prose("key = val", None));
    }

    #[test]
    fn items_replace_what_is_typed() {
        let text = Rope::from("connection = open()\n  conn");
        let found = items(&text, text.len(), 3);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].label, "connection");
        let Some(lsp_types::CompletionTextEdit::Edit(edit)) = &found[0].text_edit else {
            panic!("no edit");
        };
        assert_eq!((edit.range.start.line, edit.range.start.character), (1, 2));
        assert_eq!((edit.range.end.line, edit.range.end.character), (1, 6));
        // Nothing typed: nothing to offer; nor while fewer letters are
        // typed than asked.
        assert!(items(&Rope::from("alpha beta "), 11, 1).is_empty());
        assert!(items(&Rope::from("alpha al"), 8, 3).is_empty());
        assert_eq!(items(&Rope::from("alpha al"), 8, 1).len(), 1);
    }
}
