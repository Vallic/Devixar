//! Line-oriented editing commands, as pure functions over text so they are
//! easy to test: each returns the byte range to replace, the replacement, and
//! the selection afterwards.

use std::ops::Range;

pub struct Edit {
    pub range: Range<usize>,
    pub text: String,
    pub selection: Range<usize>,
}

/// Byte range of the full lines the selection touches, including the final
/// newline when there is one. A selection that ends at the start of a line
/// does not include that line.
pub fn line_block(text: &str, selection: &Range<usize>) -> Range<usize> {
    let start = text[..selection.start].rfind('\n').map_or(0, |i| i + 1);
    let mut end_anchor = selection.end;
    if selection.end > selection.start
        && selection.end > start
        && text[..selection.end].ends_with('\n')
    {
        end_anchor -= 1;
    }
    let end = text[end_anchor..]
        .find('\n')
        .map_or(text.len(), |i| end_anchor + i + 1);
    start..end
}

fn leading_ws(line: &str) -> usize {
    line.len() - line.trim_start_matches([' ', '\t']).len()
}

/// Where the `column`-th character of `line` starts, or the line's end.
fn column_offset(line: &str, column: usize) -> usize {
    line.char_indices()
        .nth(column)
        .map_or(line.len(), |(i, _)| i)
}

/// Ctrl+/: comment or uncomment the selected lines with `token`.
pub fn toggle_line_comment(text: &str, selection: Range<usize>, token: &str) -> Edit {
    let block = line_block(text, &selection);
    let block_text = &text[block.clone()];
    let lines: Vec<&str> = block_text.split_inclusive('\n').collect();
    let non_blank: Vec<&&str> = lines.iter().filter(|l| !l.trim().is_empty()).collect();
    // After spaces and tabs, as the token is cut out below: after any other
    // whitespace (a no-break space) a line does not count as commented.
    let all_commented = !non_blank.is_empty()
        && non_blank
            .iter()
            .all(|l| l[leading_ws(l)..].starts_with(token));
    let indent = non_blank.iter().map(|l| leading_ws(l)).min().unwrap_or(0);

    let mut out = String::with_capacity(block_text.len() + lines.len() * (token.len() + 1));
    for line in &lines {
        if line.trim().is_empty() {
            out.push_str(line);
            continue;
        }
        if all_commented {
            let ws = leading_ws(line);
            let rest = &line[ws + token.len()..];
            let rest = rest.strip_prefix(' ').unwrap_or(rest);
            out.push_str(&line[..ws]);
            out.push_str(rest);
        } else {
            let at = indent.min(leading_ws(line));
            out.push_str(&line[..at]);
            out.push_str(token);
            out.push(' ');
            out.push_str(&line[at..]);
        }
    }

    let delta = out.len() as isize - block_text.len() as isize;
    let selection = if selection.is_empty() && lines.len() == 1 {
        // With no selection, move to the next line.
        let next = block.start + out.len();
        // The same column there, counted in characters: a byte count could
        // end inside one.
        let col = text[block.start..selection.start].chars().count();
        let next_line = &text[block.end..];
        let next_line = &next_line[..next_line.find('\n').unwrap_or(next_line.len())];
        let new_len = (text.len() as isize + delta) as usize;
        let pos = (next + column_offset(next_line, col)).min(new_len);
        pos..pos
    } else {
        block.start..(block.end as isize + delta) as usize
    };
    Edit {
        range: block,
        text: out,
        selection,
    }
}

/// Ctrl+Shift+/: wrap the selection in a block comment, or unwrap it.
pub fn toggle_block_comment(text: &str, selection: Range<usize>, open: &str, close: &str) -> Edit {
    let range = if selection.is_empty() {
        let block = line_block(text, &selection);
        let line = &text[block.clone()];
        let trimmed_end = line.trim_end_matches(['\n', '\r']).len();
        let ws = leading_ws(line);
        (block.start + ws)..(block.start + trimmed_end)
    } else {
        selection
    };
    let inner = &text[range.clone()];
    let trimmed = inner.trim();
    if trimmed.starts_with(open)
        && trimmed.ends_with(close)
        && trimmed.len() >= open.len() + close.len()
    {
        let body = &trimmed[open.len()..trimmed.len() - close.len()];
        let body = body.strip_prefix(' ').unwrap_or(body);
        let body = body.strip_suffix(' ').unwrap_or(body);
        let new = body.to_string();
        let len = new.len();
        return Edit {
            selection: range.start..range.start + len,
            range,
            text: new,
        };
    }
    let new = format!("{open} {inner} {close}");
    let len = new.len();
    Edit {
        selection: range.start..range.start + len,
        range,
        text: new,
    }
}

/// Ctrl+D: duplicate the selection, or the current line.
pub fn duplicate(text: &str, selection: Range<usize>) -> Edit {
    if !selection.is_empty() {
        let copy = text[selection.clone()].to_string();
        let len = copy.len();
        return Edit {
            range: selection.end..selection.end,
            text: copy,
            selection: selection.end..selection.end + len,
        };
    }
    let block = line_block(text, &selection);
    let mut line = text[block.clone()].to_string();
    let col = selection.start - block.start;
    if !line.ends_with('\n') {
        // Last line of the file: put the copy after a new line break.
        line.insert(0, '\n');
        let pos = block.end + 1 + col;
        return Edit {
            range: block.end..block.end,
            text: line,
            selection: pos..pos,
        };
    }
    let pos = block.end + col;
    Edit {
        range: block.end..block.end,
        text: line,
        selection: pos..pos,
    }
}

/// Ctrl+Y: delete the lines the selection touches.
pub fn delete_lines(text: &str, selection: Range<usize>) -> Edit {
    let mut block = line_block(text, &selection);
    if block.end == text.len() && block.start > 0 && !text[block.clone()].ends_with('\n') {
        // Last line: take the preceding newline instead.
        block.start -= 1;
    }
    let pos = block.start.min(text.len() - block.len());
    Edit {
        range: block,
        text: String::new(),
        selection: pos..pos,
    }
}

/// Alt+Shift+Up/Down: move the selected lines one line up or down.
pub fn move_lines(text: &str, selection: Range<usize>, down: bool) -> Option<Edit> {
    let block = line_block(text, &selection);
    let mut moving = text[block.clone()].to_string();
    if down {
        if block.end >= text.len() {
            return None;
        }
        let next_end = text[block.end..]
            .find('\n')
            .map_or(text.len(), |i| block.end + i + 1);
        let mut next = text[block.end..next_end].to_string();
        if !next.ends_with('\n') {
            // Moving below the last line: the line breaks trade places.
            next.push('\n');
            moving.pop();
        }
        let shift = next.len();
        let new = format!("{next}{moving}");
        Some(Edit {
            range: block.start..next_end,
            text: new,
            selection: selection.start + shift..selection.end + shift,
        })
    } else {
        if block.start == 0 {
            return None;
        }
        let prev_start = text[..block.start - 1].rfind('\n').map_or(0, |i| i + 1);
        let mut prev = text[prev_start..block.start].to_string();
        if !moving.ends_with('\n') {
            // The last line moves up: it takes the line break with it.
            moving.push('\n');
            prev.pop();
        }
        let shift = block.start - prev_start;
        let new = format!("{moving}{prev}");
        Some(Edit {
            range: prev_start..block.end,
            text: new,
            selection: selection.start - shift..selection.end - shift,
        })
    }
}

/// Ctrl+Shift+J: joins the line with the next one, or the selected lines into
/// one. The joined line's indentation becomes a single space; the caret goes
/// to where the lines met.
pub fn join_lines(text: &str, selection: Range<usize>) -> Option<Edit> {
    let block = line_block(text, &selection);
    let body_end = block.end - usize::from(text[block.clone()].ends_with('\n'));
    let mut end = body_end;
    if !text[block.start..body_end].contains('\n') {
        // One line: it takes the next one.
        if body_end >= text.len() {
            return None;
        }
        let next = body_end + 1;
        end = text[next..].find('\n').map_or(text.len(), |i| next + i);
    }
    let mut out = String::new();
    let mut caret = 0;
    for (i, line) in text[block.start..end].split('\n').enumerate() {
        if i == 0 {
            out.push_str(line);
            continue;
        }
        out.truncate(out.trim_end_matches([' ', '\t']).len());
        if out.is_empty() {
            // Onto an empty line: the next line as it is, indentation too.
            caret = leading_ws(line);
            out.push_str(line);
            continue;
        }
        caret = out.len();
        let line = line.trim_start_matches([' ', '\t']);
        if !line.is_empty() {
            out.push(' ');
            out.push_str(line);
        }
    }
    let pos = block.start + caret;
    Some(Edit {
        range: block.start..end,
        text: out,
        selection: pos..pos,
    })
}

/// The word around `offset`: letters, digits and `_`, also right before it.
fn word_at(text: &str, offset: usize) -> Option<Range<usize>> {
    let is_word = |c: char| c.is_alphanumeric() || c == '_';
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

/// Ctrl+Shift+U: upper case for the selection, or the word at the caret; lower
/// case when it has no lower-case letter left.
pub fn toggle_case(text: &str, selection: Range<usize>) -> Option<Edit> {
    let range = if selection.is_empty() {
        word_at(text, selection.start)?
    } else {
        selection.clone()
    };
    let old = &text[range.clone()];
    let new = if old.chars().any(char::is_lowercase) {
        old.to_uppercase()
    } else {
        old.to_lowercase()
    };
    if new == old {
        return None;
    }
    let end = range.start + new.len();
    let selection = if selection.is_empty() {
        // The caret stays in the word; a letter may have changed its length.
        let at = (selection.start - range.start).min(new.len());
        let at = (0..=at)
            .rev()
            .find(|&i| new.is_char_boundary(i))
            .unwrap_or(0);
        range.start + at..range.start + at
    } else {
        range.start..end
    };
    Some(Edit {
        range,
        text: new,
        selection,
    })
}

/// Sorts the selected lines: by letters first, upper case before lower only
/// between lines that are otherwise the same. Needs two lines at least.
pub fn sort_lines(text: &str, selection: Range<usize>) -> Option<Edit> {
    let block = line_block(text, &selection);
    let body = &text[block.clone()];
    let newline = body.ends_with('\n');
    let body = body.strip_suffix('\n').unwrap_or(body);
    let mut lines: Vec<&str> = body.split('\n').collect();
    if lines.len() < 2 {
        return None;
    }
    lines.sort_by(|a, b| {
        a.to_lowercase()
            .cmp(&b.to_lowercase())
            .then_with(|| a.cmp(b))
    });
    let mut out = lines.join("\n");
    if newline {
        out.push('\n');
    }
    if out == text[block.clone()] {
        return None;
    }
    let end = block.start + out.len();
    Some(Edit {
        range: block.clone(),
        text: out,
        selection: block.start..end,
    })
}

/// Ctrl+Alt+Enter: an empty line above the caret's line, with that line's
/// indentation, and the caret on it.
pub fn new_line_above(text: &str, selection: Range<usize>) -> Edit {
    let start = text[..selection.start].rfind('\n').map_or(0, |i| i + 1);
    let indent = &text[start..start + leading_ws(&text[start..])];
    let pos = start + indent.len();
    Edit {
        range: start..start,
        text: format!("{indent}\n"),
        selection: pos..pos,
    }
}

/// Shift+Enter: a new line below the caret's line, with the caret on it,
/// indented as Enter at the line's end would: as the next line when that is
/// deeper, one level more after an opening bracket or a colon, else as the
/// line itself.
pub fn new_line_below(text: &str, selection: Range<usize>, unit: &str) -> Edit {
    let start = text[..selection.end].rfind('\n').map_or(0, |i| i + 1);
    let end = text[selection.end..]
        .find('\n')
        .map_or(text.len(), |i| selection.end + i);
    let line = &text[start..end];
    let mut indent = line[..leading_ws(line)].to_string();
    let next = text.get(end + 1..).unwrap_or("");
    let next = &next[..next.find('\n').unwrap_or(next.len())];
    let next_indent = &next[..leading_ws(next)];
    if next_indent.len() > indent.len() && !next.trim().is_empty() {
        indent = next_indent.to_string();
    } else if line.trim_end().ends_with(['{', '(', '[', ':']) {
        indent.push_str(unit);
    }
    let pos = end + 1 + indent.len();
    Edit {
        range: end..end,
        text: format!("\n{indent}"),
        selection: pos..pos,
    }
}

/// Brackets still open, by the line that opened them. A line opening
/// several (`bar([`) adds one level, not two.
struct Brackets {
    open: Vec<usize>,
    in_block_comment: bool,
}

impl Brackets {
    fn depth(&self) -> i32 {
        let mut lines = self.open.clone();
        lines.dedup();
        lines.len() as i32
    }

    /// Reads one line, ignoring strings and comments. Returns the depth the
    /// line is indented at: after the closing brackets it starts with.
    fn scan(&mut self, line: &str, row: usize, line_comment: Option<&str>) -> i32 {
        // Bytes, not `&line[i..]`: `i` also stops inside characters of several
        // bytes, where a string cannot be cut.
        let bytes = line.as_bytes();
        let mut quote: Option<u8> = None;
        let mut indent_depth = None;
        let mut i = 0;
        while i < bytes.len() {
            let b = bytes[i];
            let rest = &bytes[i..];
            if self.in_block_comment {
                if rest.starts_with(b"*/") {
                    self.in_block_comment = false;
                    i += 2;
                } else {
                    i += 1;
                }
                continue;
            }
            if let Some(q) = quote {
                if b == b'\\' {
                    i += 2;
                    continue;
                }
                if b == q {
                    quote = None;
                }
                i += 1;
                continue;
            }
            if rest.starts_with(b"/*") {
                indent_depth.get_or_insert(self.depth());
                self.in_block_comment = true;
                i += 2;
                continue;
            }
            if rest.starts_with(b"//")
                || line_comment.is_some_and(|t| !t.is_empty() && rest.starts_with(t.as_bytes()))
            {
                break;
            }
            match b {
                b' ' | b'\t' => {}
                b')' | b']' | b'}' => {
                    self.open.pop();
                }
                _ => {
                    indent_depth.get_or_insert(self.depth());
                    match b {
                        b'"' | b'\'' | b'`' => quote = Some(b),
                        b'(' | b'[' | b'{' => self.open.push(row),
                        _ => {}
                    }
                }
            }
            i += 1;
        }
        indent_depth.unwrap_or_else(|| self.depth())
    }
}

/// Indent width of `line` in units of `unit`.
fn indent_units(line: &str, unit: &str) -> i32 {
    let width = if unit == "\t" { 4 } else { unit.len().max(1) };
    let mut cols = 0;
    for ch in line.chars() {
        match ch {
            '\t' => cols += width,
            ' ' => cols += 1,
            _ => break,
        }
    }
    (cols / width) as i32
}

/// Ctrl+Alt+I: re-indents the selected lines (or the current one) by
/// bracket depth, keeping the indentation of the nearest non-blank line
/// above as the reference. Lines inside block comments get one space more,
/// for ` * ` doc lines; chained calls (`->`, `.`) get one level more.
pub fn reindent(
    text: &str,
    selection: Range<usize>,
    unit: &str,
    line_comment: Option<&str>,
) -> Option<Edit> {
    let block = line_block(text, &selection);
    let mut brackets = Brackets {
        open: Vec::new(),
        in_block_comment: false,
    };
    // Indentation of the text above relative to its bracket depth.
    let mut offset = 0;
    for (row, line) in text[..block.start].lines().enumerate() {
        let in_comment = brackets.in_block_comment;
        let depth = brackets.scan(line, row, line_comment);
        let content = line.trim_start();
        if !content.is_empty() && !in_comment {
            offset = indent_units(line, unit) - depth - i32::from(is_continuation(content));
        }
    }
    let first_row = text[..block.start].lines().count();
    let mut out = String::new();
    for (i, line) in text[block.clone()].split_inclusive('\n').enumerate() {
        let (body, newline) = match line.strip_suffix('\n') {
            Some(body) => (body.strip_suffix('\r').unwrap_or(body), &line[body.len()..]),
            None => (line, ""),
        };
        let content = body.trim_start_matches([' ', '\t']);
        let in_comment = brackets.in_block_comment;
        let depth = brackets.scan(content, first_row + i, line_comment);
        if content.is_empty() {
            out.push_str(newline);
            continue;
        }
        let mut indent = unit.repeat((offset + depth).max(0) as usize);
        if in_comment && content.starts_with('*') {
            indent.push(' ');
        } else if is_continuation(content) {
            indent.push_str(unit);
        }
        out.push_str(&indent);
        out.push_str(content);
        out.push_str(newline);
    }
    if out == text[block.clone()] {
        return None;
    }
    let end = block.start + out.len();
    Some(Edit {
        range: block.clone(),
        text: out,
        selection: if selection.is_empty() {
            end..end
        } else {
            block.start..end
        },
    })
}

fn is_continuation(line: &str) -> bool {
    let line = line.trim_start();
    line.starts_with("->")
        || line.starts_with("?->")
        || (line.starts_with('.') && !line.starts_with("..."))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn apply(text: &str, edit: &Edit) -> String {
        let mut s = text.to_string();
        s.replace_range(edit.range.clone(), &edit.text);
        s
    }

    #[test]
    fn comments_and_uncomments() {
        let text = "fn a() {\n    x();\n    y();\n}\n";
        let sel = 13..25; // inside x(); .. y();
        let edit = toggle_line_comment(text, sel, "//");
        let commented = apply(text, &edit);
        assert_eq!(commented, "fn a() {\n    // x();\n    // y();\n}\n");
        let edit = toggle_line_comment(&commented, edit.selection, "//");
        assert_eq!(apply(&commented, &edit), text);
    }

    #[test]
    fn comment_single_line_moves_down() {
        let text = "a\nb\n";
        let edit = toggle_line_comment(text, 0..0, "#");
        assert_eq!(apply(text, &edit), "# a\nb\n");
        assert_eq!(edit.selection, 4..4);
    }

    #[test]
    fn comment_moves_down_by_characters() {
        // The next line starts with a character of three bytes: the caret must
        // not end inside it.
        let text = "ab\n…x\n";
        let edit = toggle_line_comment(text, 1..1, "//");
        let new = apply(text, &edit);
        assert_eq!(new, "// ab\n…x\n");
        assert!(new.is_char_boundary(edit.selection.start));
        assert_eq!(&new[edit.selection.start..], "x\n");
    }

    #[test]
    fn comment_after_other_whitespace() {
        // An ideographic space (three bytes) before the token: not cut in two.
        let text = "\u{3000}// a\n";
        let edit = toggle_line_comment(text, 0..0, "//");
        assert_eq!(apply(text, &edit), "// \u{3000}// a\n");
    }

    #[test]
    fn reindents_lines_with_wide_characters() {
        // Characters of several bytes, also right after a backslash in a string.
        let text = "fn a() {\nlet s = \"é…\\…\"; // …\n/* … */ let t = '…';\n}\n";
        let edit = reindent(text, 0..text.len(), "    ", Some("//")).unwrap();
        assert_eq!(
            apply(text, &edit),
            "fn a() {\n    let s = \"é…\\…\"; // …\n    /* … */ let t = '…';\n}\n"
        );
    }

    #[test]
    fn joins_lines() {
        // The next line's indentation becomes one space; the caret is where
        // the lines met.
        let text = "let a =\n    1;\nb\n";
        let edit = join_lines(text, 2..2).unwrap();
        assert_eq!(apply(text, &edit), "let a = 1;\nb\n");
        assert_eq!(edit.selection, 7..7);
        // A selection: all its lines.
        let text = "a  \n  b\n\tc\nd";
        let edit = join_lines(text, 0..10).unwrap();
        assert_eq!(apply(text, &edit), "a b c\nd");
        // An empty line takes the next one whole; an empty next line adds no space.
        let edit = join_lines("\n    x\n", 0..0).unwrap();
        assert_eq!(apply("\n    x\n", &edit), "    x\n");
        assert_eq!(edit.selection, 4..4);
        let edit = join_lines("x\n\ny", 0..0).unwrap();
        assert_eq!(apply("x\n\ny", &edit), "x\ny");
        // The last line has nothing to take.
        assert!(join_lines("a\nb", 3..3).is_none());
        assert!(join_lines("", 0..0).is_none());
    }

    #[test]
    fn toggles_case() {
        let text = "let fooBar = 1;";
        let edit = toggle_case(text, 6..6).unwrap();
        assert_eq!(apply(text, &edit), "let FOOBAR = 1;");
        assert_eq!(edit.selection, 6..6);
        let edit = toggle_case("let FOOBAR = 1;", 4..10).unwrap();
        assert_eq!(apply("let FOOBAR = 1;", &edit), "let foobar = 1;");
        assert_eq!(edit.selection, 4..10);
        // No word at the caret, and nothing to change.
        assert!(toggle_case("a  b", 2..2).is_none());
        assert!(toggle_case("12 34", 0..2).is_none());
        // A letter that grows: the caret stays on a character.
        let text = "straße";
        let edit = toggle_case(text, 6..6).unwrap();
        let new = apply(text, &edit);
        assert_eq!(new, "STRASSE");
        assert!(new.is_char_boundary(edit.selection.start));
        // Letters of several bytes, the caret right after the word.
        let edit = toggle_case("čaj ", 4..4).unwrap();
        assert_eq!(apply("čaj ", &edit), "ČAJ ");
    }

    #[test]
    fn sorts_lines() {
        let text = "x\npear\nApple\napple\nbanana\ny\n";
        let edit = sort_lines(text, 2..25).unwrap();
        assert_eq!(apply(text, &edit), "x\nApple\napple\nbanana\npear\ny\n");
        // The sorted lines stay selected, whole.
        assert_eq!(edit.selection, 2..26);
        // The last line of the file, without a line break.
        let edit = sort_lines("b\na", 0..3).unwrap();
        assert_eq!(apply("b\na", &edit), "a\nb");
        // One line, and lines in order already.
        assert!(sort_lines("b\na", 0..0).is_none());
        assert!(sort_lines("a\nb\n", 0..4).is_none());
    }

    #[test]
    fn starts_new_lines() {
        let text = "fn a() {\n    let x = 1;\n}\n";
        let edit = new_line_above(text, 15..15);
        assert_eq!(apply(text, &edit), "fn a() {\n    \n    let x = 1;\n}\n");
        assert_eq!(edit.selection, 13..13);
        let edit = new_line_above("x", 1..1);
        assert_eq!(apply("x", &edit), "\nx");
        assert_eq!(edit.selection, 0..0);

        // Below, from the middle of the line: indented as the line.
        let edit = new_line_below(text, 15..15, "    ");
        assert_eq!(apply(text, &edit), "fn a() {\n    let x = 1;\n    \n}\n");
        assert_eq!(edit.selection, 28..28);
        // After an opening bracket the next line is deeper: as that one.
        let edit = new_line_below(text, 3..3, "    ");
        assert_eq!(apply(text, &edit), "fn a() {\n    \n    let x = 1;\n}\n");
        // One level more after a bracket or a colon with nothing deeper below.
        let edit = new_line_below("if x:\ny", 1..1, "\t");
        assert_eq!(apply("if x:\ny", &edit), "if x:\n\t\ny");
        // The last line, and an empty text.
        let edit = new_line_below("ab", 1..1, "  ");
        assert_eq!(apply("ab", &edit), "ab\n");
        assert_eq!(edit.selection, 3..3);
        let edit = new_line_below("", 0..0, "  ");
        assert_eq!(apply("", &edit), "\n");
    }

    #[test]
    fn duplicates_line() {
        let text = "one\ntwo\n";
        let edit = duplicate(text, 1..1);
        assert_eq!(apply(text, &edit), "one\none\ntwo\n");
        assert_eq!(edit.selection, 5..5);
        let text = "one\ntwo";
        let edit = duplicate(text, 5..5);
        assert_eq!(apply(text, &edit), "one\ntwo\ntwo");
    }

    #[test]
    fn deletes_lines() {
        let text = "one\ntwo\nthree";
        assert_eq!(apply(text, &delete_lines(text, 5..5)), "one\nthree");
        assert_eq!(apply(text, &delete_lines(text, 9..9)), "one\ntwo");
    }

    #[test]
    fn moves_lines() {
        let text = "a\nb\nc\n";
        let edit = move_lines(text, 0..0, true).unwrap();
        assert_eq!(apply(text, &edit), "b\na\nc\n");
        let edit = move_lines(text, 4..4, false).unwrap();
        assert_eq!(apply(text, &edit), "a\nc\nb\n");
        let text = "a\nb";
        let edit = move_lines(text, 0..0, true).unwrap();
        assert_eq!(apply(text, &edit), "b\na");
        let edit = move_lines(text, 2..2, false).unwrap();
        assert_eq!(apply(text, &edit), "b\na");
    }

    #[test]
    fn block_comment_roundtrip() {
        let text = "a { color: red; }";
        let edit = toggle_block_comment(text, 4..15, "/*", "*/");
        let wrapped = apply(text, &edit);
        assert_eq!(wrapped, "a { /* color: red; */ }");
        let edit = toggle_block_comment(&wrapped, edit.selection, "/*", "*/");
        assert_eq!(apply(&wrapped, &edit), text);
    }

    #[test]
    fn reindents_by_brackets() {
        let text = "function a() {\n  if (x) {\nfoo();\n      }\n  bar([\n1,\n  ]);\n}\n";
        let edit = reindent(text, 0..text.len() - 1, "  ", Some("//")).unwrap();
        assert_eq!(
            apply(text, &edit),
            "function a() {\n  if (x) {\n    foo();\n  }\n  bar([\n    1,\n  ]);\n}\n"
        );
    }

    #[test]
    fn reindent_continues_from_the_line_above() {
        let text = "fn a() {\n    let x = 1;\nlet y = \"{\";\n}\n";
        let at = text.find("let y").unwrap();
        let edit = reindent(text, at..at, "    ", Some("//")).unwrap();
        assert_eq!(
            apply(text, &edit),
            "fn a() {\n    let x = 1;\n    let y = \"{\";\n}\n"
        );
    }

    #[test]
    fn reindent_doc_comments_and_chains() {
        let text = "class A {\n/**\n* Doc.\n*/\npublic function b() {\n$x\n->y();\n}\n}\n";
        let edit = reindent(text, 0..text.len(), "  ", Some("//")).unwrap();
        assert_eq!(
            apply(text, &edit),
            "class A {\n  /**\n   * Doc.\n   */\n  public function b() {\n    $x\n      ->y();\n  }\n}\n"
        );
    }
}
