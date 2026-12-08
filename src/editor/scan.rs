//! Read-only scans of a file's text for what the caret is at: the bracket
//! that matches the one beside it, and the other places its word is written.
//! Plain functions over text, so they run off the main thread and are easy
//! to test.

use std::ops::Range;

/// How a language writes comments and strings: what tells a bracket in code
/// from one in text.
#[derive(Clone, Copy, Default)]
pub struct Syntax<'a> {
    pub line_comment: Option<&'a str>,
    /// `'…'` is a string (JavaScript, PHP, Python). Otherwise it is one
    /// character (Rust, C, Java, Go), and a lone `'` a lifetime or an
    /// apostrophe.
    pub single_quote_strings: bool,
}

/// A match further away than this many lines is not looked for.
const SCAN_LINES: usize = 20_000;

/// The brackets of `line` that are code: outside strings and character
/// literals, before the line comment. Offsets are in the line.
fn code_brackets(line: &str, syntax: Syntax, out: &mut Vec<(usize, u8)>) {
    out.clear();
    let bytes = line.as_bytes();
    let mut quote: Option<u8> = None;
    let mut i = 0;
    while i < bytes.len() {
        let byte = bytes[i];
        if let Some(open) = quote {
            if byte == b'\\' {
                i += 2;
                continue;
            }
            if byte == open {
                quote = None;
            }
            i += 1;
            continue;
        }
        match byte {
            b'"' | b'`' => quote = Some(byte),
            b'\'' if syntax.single_quote_strings => quote = Some(byte),
            b'\'' => {
                // 'x', '\n' and '\'' are characters, skipped whole.
                let end = if bytes.get(i + 1) == Some(&b'\\') {
                    bytes[(i + 3).min(bytes.len())..]
                        .iter()
                        .take(8)
                        .position(|b| *b == b'\'')
                        .map(|at| i + 3 + at)
                } else {
                    line[i + 1..]
                        .chars()
                        .next()
                        .map(|c| i + 1 + c.len_utf8())
                        .filter(|end| bytes.get(*end) == Some(&b'\''))
                };
                if let Some(end) = end {
                    i = end + 1;
                    continue;
                }
            }
            b'(' | b')' | b'[' | b']' | b'{' | b'}' => out.push((i, byte)),
            _ => {
                if syntax.line_comment.is_some_and(|token| {
                    !token.is_empty() && bytes[i..].starts_with(token.as_bytes())
                }) {
                    return;
                }
            }
        }
        i += 1;
    }
}

/// The bracket beside the caret, the one right after it before the one right
/// before it, and the bracket that closes or opens it: their offsets. `None`
/// when there is no bracket there, it is in a string or a comment, or it has
/// no match.
pub fn matching_bracket(text: &str, caret: usize, syntax: Syntax) -> Option<(usize, usize)> {
    let bytes = text.as_bytes();
    let at = [Some(caret), caret.checked_sub(1)]
        .into_iter()
        .flatten()
        .find(|&i| bytes.get(i).is_some_and(|b| b"()[]{}".contains(b)))?;
    let (open, close) = match bytes[at] {
        b'(' | b')' => (b'(', b')'),
        b'[' | b']' => (b'[', b']'),
        _ => (b'{', b'}'),
    };
    let forward = bytes[at] == open;
    let line_start = text[..at].rfind('\n').map_or(0, |i| i + 1);
    let line_end = text[at..].find('\n').map_or(text.len(), |i| at + i);
    let mut brackets = Vec::new();
    code_brackets(&text[line_start..line_end], syntax, &mut brackets);
    if !brackets.iter().any(|(i, _)| line_start + i == at) {
        return None;
    }
    let mut depth = 0usize;
    if forward {
        let mut start = line_start;
        for line in text[line_start..].split('\n').take(SCAN_LINES) {
            code_brackets(line, syntax, &mut brackets);
            for &(i, byte) in &brackets {
                let offset = start + i;
                if offset < at {
                    continue;
                }
                if byte == open {
                    depth += 1;
                } else if byte == close {
                    depth -= 1;
                    if depth == 0 {
                        return Some((at, offset));
                    }
                }
            }
            start += line.len() + 1;
        }
    } else {
        let mut end = line_end;
        for line in text[..line_end].rsplit('\n').take(SCAN_LINES) {
            let start = end - line.len();
            code_brackets(line, syntax, &mut brackets);
            for &(i, byte) in brackets.iter().rev() {
                let offset = start + i;
                if offset > at {
                    continue;
                }
                if byte == close {
                    depth += 1;
                } else if byte == open {
                    depth -= 1;
                    if depth == 0 {
                        return Some((at, offset));
                    }
                }
            }
            if start == 0 {
                break;
            }
            end = start - 1;
        }
    }
    None
}

fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// The word around `offset`: letters, digits and `_`, also right before it.
pub fn word_at(text: &str, offset: usize) -> Option<Range<usize>> {
    let start = text[..offset]
        .char_indices()
        .rev()
        .take_while(|(_, c)| is_word(*c))
        .last()
        .map_or(offset, |(i, _)| i);
    let end = text[offset..]
        .char_indices()
        .find(|(_, c)| !is_word(*c))
        .map_or(text.len(), |(i, _)| offset + i);
    (start < end).then_some(start..end)
}

/// Where `needle` is written in `text`, the first `limit` places. With
/// `whole_word`, only where it is a word of its own.
pub fn occurrences(text: &str, needle: &str, whole_word: bool, limit: usize) -> Vec<Range<usize>> {
    if needle.is_empty() {
        return Vec::new();
    }
    text.match_indices(needle)
        .filter(|(at, _)| {
            !whole_word
                || (!text[..*at].chars().next_back().is_some_and(is_word)
                    && !text[at + needle.len()..]
                        .chars()
                        .next()
                        .is_some_and(is_word))
        })
        .map(|(at, _)| at..at + needle.len())
        .take(limit)
        .collect()
}

/// What the text shows around the caret.
#[derive(Debug, Default, PartialEq)]
pub struct Marks {
    /// The bracket beside the caret and its match.
    pub brackets: Option<(usize, usize)>,
    /// Where the caret's word, or what is selected, is written.
    pub occurrences: Vec<Range<usize>>,
}

/// The marks for a caret at `caret` with `selected` selected. With nothing
/// selected: the matching bracket, and every place the caret's word is
/// written, when there is more than one. With part of a line selected: the
/// other places that text is written. `limit` 0 leaves the places out.
pub fn caret_marks(
    text: &str,
    caret: usize,
    selected: Range<usize>,
    syntax: Syntax,
    limit: usize,
) -> Marks {
    let mut marks = Marks::default();
    if selected.end > text.len() || caret > text.len() {
        return marks;
    }
    if selected.is_empty() {
        marks.brackets = matching_bracket(text, caret, syntax);
        if limit > 0
            && let Some(word) = word_at(text, caret)
            && word.len() >= 2
            && !text[word.clone()].bytes().all(|b| b.is_ascii_digit())
        {
            let found = occurrences(text, &text[word], true, limit);
            if found.len() > 1 {
                marks.occurrences = found;
            }
        }
        return marks;
    }
    let needle = &text[selected.clone()];
    if limit == 0 || needle.contains('\n') || needle.trim().len() < 2 || needle.len() > 200 {
        return marks;
    }
    marks.occurrences = occurrences(text, needle, false, limit)
        .into_iter()
        .filter(|range| *range != selected)
        .collect();
    marks
}

#[cfg(test)]
mod tests {
    use super::*;

    const C: Syntax = Syntax {
        line_comment: Some("//"),
        single_quote_strings: false,
    };
    const JS: Syntax = Syntax {
        line_comment: Some("//"),
        single_quote_strings: true,
    };

    #[test]
    fn finds_the_matching_bracket() {
        let text = "fn a(b: [u8; 2]) {\n    c(d[0]);\n}\n";
        let open = text.find('{').unwrap();
        let close = text.rfind('}').unwrap();
        // Right after the caret, and right before it.
        assert_eq!(matching_bracket(text, open, C), Some((open, close)));
        assert_eq!(matching_bracket(text, open + 1, C), Some((open, close)));
        assert_eq!(matching_bracket(text, close, C), Some((close, open)));
        assert_eq!(matching_bracket(text, close + 1, C), Some((close, open)));
        // Nested, of other kinds between.
        assert_eq!(matching_bracket(text, 4, C), Some((4, 15)));
        assert_eq!(matching_bracket(text, 16, C), Some((15, 4)));
        assert_eq!(matching_bracket(text, 8, C), Some((8, 14)));
        // Between two brackets: the one after the caret.
        let text = "a()(b)";
        assert_eq!(matching_bracket(text, 3, C), Some((3, 5)));
        assert_eq!(
            matching_bracket(text, 2, C),
            Some((1, 2)).map(|(a, b)| (b, a))
        );
        // No bracket, and one without a match.
        assert_eq!(matching_bracket("abc", 1, C), None);
        assert_eq!(matching_bracket("a(b", 1, C), None);
        assert_eq!(matching_bracket("a)b", 1, C), None);
        assert_eq!(matching_bracket("", 0, C), None);
    }

    #[test]
    fn brackets_in_text_do_not_count() {
        // In a string, in a character, after a comment token.
        let text = "f(\"(\", ')', x) // )\n";
        assert_eq!(matching_bracket(text, 1, C), Some((1, 13)));
        assert_eq!(matching_bracket(text, 14, C), Some((13, 1)));
        // The bracket in the string itself has no match.
        assert_eq!(matching_bracket(text, 3, C), None);
        assert_eq!(matching_bracket(text, 18, C), None);
        // A lifetime is not the start of a string.
        let text = "fn a<'a>(x: &'a str) {}";
        assert_eq!(matching_bracket(text, 8, C), Some((8, 19)));
        // An escaped quote stays in the string; so does an escaped character.
        let text = "g(\"\\\")\", '\\'', '\\n') + h()";
        assert_eq!(matching_bracket(text, 1, C), Some((1, 19)));
        // Single-quoted strings, where the language has them.
        let text = "f('(', x)";
        assert_eq!(matching_bracket(text, 1, JS), Some((1, 8)));
        // Characters of several bytes around.
        let text = "é(č'…')ž";
        let open = text.find('(').unwrap();
        let close = text.find(')').unwrap();
        assert_eq!(matching_bracket(text, open, C), Some((open, close)));
    }

    #[test]
    fn finds_words_and_their_occurrences() {
        let text = "let foo = foo_bar + foo; // foo\n";
        assert_eq!(word_at(text, 5), Some(4..7));
        assert_eq!(word_at(text, 7), Some(4..7));
        assert_eq!(word_at(text, 8), None);
        assert_eq!(
            occurrences(text, "foo", true, 100),
            vec![4..7, 20..23, 28..31]
        );
        // Part of other words too, when not asked for whole words.
        assert_eq!(occurrences(text, "foo", false, 100).len(), 4);
        assert_eq!(occurrences(text, "foo", true, 2).len(), 2);
        assert!(occurrences(text, "", true, 10).is_empty());
        // Letters of several bytes are letters.
        assert_eq!(occurrences("čaj začaj čaj", "čaj", true, 10).len(), 2);
    }

    #[test]
    fn marks_the_bracket_and_the_word_at_the_caret() {
        let text = "let foo = bar(foo);\nfoo2 = 12 + 12;\n";
        // In a word written twice: both places; once: none.
        let marks = caret_marks(text, 5, 5..5, C, 100);
        assert_eq!(marks.occurrences, vec![4..7, 14..17]);
        assert!(caret_marks(text, 11, 11..11, C, 100).occurrences.is_empty());
        // Numbers and single letters are not marked.
        let twelve = text.find("12").unwrap();
        assert!(
            caret_marks(text, twelve, twelve..twelve, C, 100)
                .occurrences
                .is_empty()
        );
        // Beside a bracket: the pair, and the word before it too.
        let open = text.find('(').unwrap();
        let marks = caret_marks(text, open + 1, open + 1..open + 1, C, 100);
        assert_eq!(marks.brackets, Some((open, open + 4)));
        // A selection: the other places it is written, in words too.
        let marks = caret_marks(text, 7, 4..7, C, 100);
        assert_eq!(marks.brackets, None);
        assert_eq!(marks.occurrences, vec![14..17, 20..23]);
        // Not for a space, several lines, or with the places turned off.
        assert_eq!(caret_marks(text, 4, 3..4, C, 100), Marks::default());
        assert_eq!(caret_marks(text, 22, 14..22, C, 100), Marks::default());
        assert!(caret_marks(text, 5, 5..5, C, 0).occurrences.is_empty());
        assert_eq!(caret_marks(text, 999, 999..999, C, 100), Marks::default());
    }
}
