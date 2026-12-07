//! Alt+Enter on a fully qualified PHP name, `\Drupal\commerce_order\Entity\Order::load($id)`:
//! "Import Drupal\commerce_order\Entity\Order" adds its `use` line and
//! shortens the name, there and everywhere else in the file, to `Order`.

use std::ops::Range;

/// A change to the file: byte range and the text to put there.
pub type Edit = (Range<usize>, String);

pub struct Import {
    pub title: String,
    pub edits: Vec<Edit>,
}

fn is_name_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_' || c == '\\'
}

/// The parts of the file that aren't PHP code: strings, comments, and what
/// is outside `<?php … ?>`. Sorted. (Heredocs count as code.)
fn not_code(text: &str) -> Vec<Range<usize>> {
    let b = text.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    let mut php = false;
    while i < b.len() {
        if !php {
            let open = text[i..]
                .find("<?php")
                .map(|j| (j, 5))
                .into_iter()
                .chain(text[i..].find("<?=").map(|j| (j, 3)))
                .min();
            match open {
                Some((j, len)) => {
                    out.push(i..i + j);
                    i += j + len;
                    php = true;
                }
                None => {
                    out.push(i..b.len());
                    break;
                }
            }
            continue;
        }
        let next = b.get(i + 1).copied();
        let start = i;
        match b[i] {
            quote @ (b'\'' | b'"') => {
                i += 1;
                while i < b.len() && b[i] != quote {
                    i += if b[i] == b'\\' { 2 } else { 1 };
                }
                i = (i + 1).min(b.len());
                out.push(start..i);
            }
            b'/' if next == Some(b'*') => {
                i = text[i + 2..].find("*/").map_or(b.len(), |j| i + 2 + j + 2);
                out.push(start..i);
            }
            b'/' | b'#' if (b[i] == b'#' && next != Some(b'[')) || next == Some(b'/') => {
                let line_end = text[i..].find('\n').map_or(b.len(), |j| i + j);
                i = text[i..line_end].find("?>").map_or(line_end, |j| i + j);
                out.push(start..i);
            }
            b'?' if next == Some(b'>') => {
                php = false;
                i += 2;
            }
            _ => i += 1,
        }
    }
    out
}

fn in_code(not_code: &[Range<usize>], offset: usize) -> bool {
    let ix = not_code.partition_point(|r| r.end <= offset);
    not_code.get(ix).is_none_or(|r| offset < r.start)
}

/// The qualified name (`\A\B\C`, or `A\B\C` in a file without a namespace)
/// the offset is in, and its range. Not the name a `namespace` or `use` line
/// declares.
pub fn qualified_name_at(text: &str, offset: usize) -> Option<(Range<usize>, String)> {
    let offset = offset.min(text.len());
    if !text.is_char_boundary(offset) {
        return None;
    }
    if !in_code(&not_code(text), offset) {
        return None;
    }
    let start = text[..offset]
        .char_indices()
        .rev()
        .take_while(|(_, c)| is_name_char(*c))
        .last()
        .map_or(offset, |(i, _)| i);
    let end = offset
        + text[offset..]
            .chars()
            .take_while(|c| is_name_char(*c))
            .map(char::len_utf8)
            .sum::<usize>();
    let raw = &text[start..end];
    let leading = raw.starts_with('\\');
    let name = raw.trim_start_matches('\\').trim_end_matches('\\');
    // Two parts at least, each a name: `\strlen` and `App\` are not classes to import.
    let parts: Vec<&str> = name.split('\\').collect();
    if parts.len() < 2
        || parts
            .iter()
            .any(|p| p.is_empty() || p.starts_with(|c: char| c.is_ascii_digit()))
    {
        return None;
    }
    // Without a leading `\`, a name is relative to the file's namespace.
    if !leading && namespace(text).is_some() {
        return None;
    }
    // Not a variable (`$a\b` isn't PHP), nor what `namespace` / `use` declares.
    let line_start = text[..start].rfind('\n').map_or(0, |i| i + 1);
    let before = text[line_start..start].trim_end();
    if before.ends_with('$')
        || before.ends_with("namespace")
        || before.trim_start().starts_with("use ")
        || before == "use"
    {
        return None;
    }
    Some((
        start..start + raw.trim_end_matches('\\').len(),
        name.to_string(),
    ))
}

/// The file's `namespace X;`, if any: (the line's end, after its newline).
fn namespace(text: &str) -> Option<usize> {
    let mut at = 0;
    for line in text.split_inclusive('\n') {
        let trimmed = line.trim_start();
        if trimmed.starts_with("namespace ") && trimmed.trim_end().ends_with(';') {
            return Some(at + line.len());
        }
        at += line.len();
    }
    None
}

/// The file's top-level `use` lines: (fully qualified name, the name it is
/// known by, the line's end). Not `use function` / `use const`, not trait
/// uses in a class (indented), not grouped `use A\{B, C};`.
fn uses(text: &str) -> Vec<(String, String, usize)> {
    let mut out = Vec::new();
    let mut at = 0;
    for line in text.split_inclusive('\n') {
        at += line.len();
        let Some(rest) = line.strip_prefix("use ") else {
            continue;
        };
        let Some(rest) = rest.trim_end().strip_suffix(';') else {
            continue;
        };
        if rest.starts_with("function ")
            || rest.starts_with("const ")
            || rest.contains('{')
            || rest.contains(',')
        {
            continue;
        }
        let (name, alias) = match rest.split_once(" as ") {
            Some((name, alias)) => (name.trim(), alias.trim().to_string()),
            None => (
                rest.trim(),
                rest.trim()
                    .rsplit('\\')
                    .next()
                    .unwrap_or_default()
                    .to_string(),
            ),
        };
        out.push((name.trim_start_matches('\\').to_string(), alias, at));
    }
    out
}

/// Whether the file declares a class, interface, trait or enum `short`.
fn declares(text: &str, short: &str) -> bool {
    text.lines().any(|line| {
        let words: Vec<&str> = line
            .split(|c: char| !(c.is_alphanumeric() || c == '_'))
            .filter(|w| !w.is_empty())
            .collect();
        words.windows(2).any(|w| {
            matches!(w[0], "class" | "interface" | "trait" | "enum")
                && w[1].eq_ignore_ascii_case(short)
        })
    })
}

/// Where a new `use` line goes, and the text to insert there.
fn use_line(text: &str, name: &str, existing: &[(String, String, usize)]) -> (usize, String) {
    let line = format!("use {name};\n");
    if let Some((_, _, end)) = existing.last() {
        return (*end, line);
    }
    if let Some(end) = namespace(text) {
        return (end, format!("\n{line}"));
    }
    // After `<?php` (below a `#!` line) and a `declare(strict_types=1);` that follows it.
    let mut end = 0;
    let mut lines = text.split_inclusive('\n');
    let mut first = lines.next();
    if first.is_some_and(|l| l.starts_with("#!")) {
        end = first.map_or(0, str::len);
        first = lines.next();
    }
    if let Some(first) = first
        && first.trim_start().starts_with("<?php")
    {
        end += first.len();
        let mut after = end;
        for next in lines {
            let trimmed = next.trim();
            after += next.len();
            if trimmed.is_empty() {
                continue;
            }
            if trimmed.starts_with("declare(") {
                end = after;
            }
            break;
        }
    }
    (end, format!("\n{line}"))
}

/// Every place `name` is written in full in the file (with a leading `\`,
/// or without one in a file without a namespace), outside `use` lines.
fn occurrences(text: &str, name: &str) -> Vec<Range<usize>> {
    occurrences_in(text, name, &not_code(text), namespace(text).is_none())
}

fn occurrences_in(
    text: &str,
    name: &str,
    not_code: &[Range<usize>],
    bare: bool,
) -> Vec<Range<usize>> {
    let mut out = Vec::new();
    let mut from = 0;
    while let Some(found) = text[from..].find(name).map(|i| from + i) {
        from = found + name.len();
        let start = if found > 0 && text[..found].ends_with('\\') {
            found - 1
        } else {
            found
        };
        let leading = start < found;
        let before = text[..start].chars().next_back();
        let after = text[found + name.len()..].chars().next();
        if before.is_some_and(is_name_char)
            || before == Some('$')
            || after.is_some_and(is_name_char)
            || (!leading && !bare)
            || !in_code(not_code, start)
        {
            continue;
        }
        let line_start = text[..start].rfind('\n').map_or(0, |i| i + 1);
        if text[line_start..].starts_with("use ")
            || text[line_start..start].trim_end().ends_with("namespace")
        {
            continue;
        }
        out.push(start..found + name.len());
    }
    out
}

/// The namespace part of the names the file writes in full though it imports
/// them (`\\Drupal\\node\\Entity\\` of `\\Drupal\\node\\Entity\\Node` under
/// `use Drupal\\node\\Entity\\Node;`), for showing in grey. Not for imports
/// under another name (`as`).
pub fn redundant_qualifiers(text: &str) -> Vec<Range<usize>> {
    let imports = uses(text);
    if imports.is_empty() {
        return Vec::new();
    }
    let (not_code, bare) = (not_code(text), namespace(text).is_none());
    let mut out = Vec::new();
    for (full, alias, _) in imports {
        let short = full.rsplit('\\').next().unwrap_or_default();
        if short.is_empty() || !alias.eq_ignore_ascii_case(short) {
            continue;
        }
        out.extend(
            occurrences_in(text, &full, &not_code, bare)
                .into_iter()
                .map(|r| r.start..r.end - short.len()),
        );
    }
    out.sort_by_key(|r| r.start);
    out
}

/// Alt+Enter's import for the qualified name at `offset`, if there is one to
/// make: none when another class of the same short name is imported or
/// declared in the file.
pub fn import_at(text: &str, offset: usize) -> Option<Import> {
    let (_, name) = qualified_name_at(text, offset)?;
    let short = name.rsplit('\\').next()?.to_string();
    let existing = uses(text);
    let imported = existing
        .iter()
        .find(|(full, _, _)| full.eq_ignore_ascii_case(&name));
    let known_as = match imported {
        Some((_, alias, _)) => alias.clone(),
        None => {
            let taken = existing
                .iter()
                .any(|(_, alias, _)| alias.eq_ignore_ascii_case(&short))
                || declares(text, &short);
            if taken {
                return None;
            }
            short.clone()
        }
    };
    let places = occurrences(text, &name);
    if places.is_empty() {
        return None;
    }
    let mut edits: Vec<Edit> = places
        .iter()
        .map(|range| (range.clone(), known_as.clone()))
        .collect();
    if imported.is_none() {
        let (at, line) = use_line(text, &name, &existing);
        edits.push((at..at, line));
    }
    let title = match (imported.is_some(), places.len()) {
        (true, 1) => format!("Shorten to {known_as} (imported)"),
        (true, n) => format!("Shorten {n} uses to {known_as} (imported)"),
        (false, 1) => format!("Import {name}"),
        (false, n) => format!("Import {name} and shorten its {n} uses"),
    };
    Some(Import { title, edits })
}

#[cfg(test)]
mod tests {
    use super::{import_at, qualified_name_at};

    fn apply(text: &str, offset: usize) -> (String, String) {
        let import = import_at(text, offset).expect("an import");
        let mut edits = import.edits;
        edits.sort_by_key(|(range, _)| std::cmp::Reverse(range.start));
        let mut out = text.to_string();
        for (range, new_text) in edits {
            out.replace_range(range, &new_text);
        }
        (import.title, out)
    }

    #[test]
    fn imports_a_name_in_a_file_without_namespace() {
        let text = "<?php\n\nforeach ($ids as $id) {\n  $order = \\Drupal\\commerce_order\\Entity\\Order::load($id);\n}\n\n$order = \\Drupal\\commerce_order\\Entity\\Order::load(1);\n";
        let at = text.find("Entity\\Order").unwrap() + 8;
        let (title, out) = apply(text, at);
        assert_eq!(
            title,
            "Import Drupal\\commerce_order\\Entity\\Order and shorten its 2 uses"
        );
        assert_eq!(
            out,
            "<?php\n\nuse Drupal\\commerce_order\\Entity\\Order;\n\nforeach ($ids as $id) {\n  $order = Order::load($id);\n}\n\n$order = Order::load(1);\n"
        );
    }

    #[test]
    fn goes_after_the_other_uses_or_the_namespace() {
        let with_uses = "<?php\n\nnamespace App;\n\nuse Foo\\Bar;\n\nclass A {\n  public function f() { return new \\Drupal\\node\\Entity\\Node(); }\n}\n";
        let (_, out) = apply(with_uses, with_uses.find("\\Drupal").unwrap() + 3);
        assert!(
            out.contains("use Foo\\Bar;\nuse Drupal\\node\\Entity\\Node;\n\nclass A"),
            "{out}"
        );
        assert!(out.contains("return new Node();"), "{out}");

        let namespaced = "<?php\n\nnamespace App;\n\nclass A {\n  public function f() { return new \\Drupal\\node\\Entity\\Node(); }\n}\n";
        let (_, out) = apply(namespaced, namespaced.find("\\Drupal").unwrap() + 3);
        assert!(
            out.starts_with(
                "<?php\n\nnamespace App;\n\nuse Drupal\\node\\Entity\\Node;\n\nclass A"
            ),
            "{out}"
        );

        let strict =
            "<?php\n\ndeclare(strict_types=1);\n\n$n = \\Drupal\\node\\Entity\\Node::load(1);\n";
        let (_, out) = apply(strict, strict.find("Node::").unwrap());
        assert!(out.starts_with("<?php\n\ndeclare(strict_types=1);\n\nuse Drupal\\node\\Entity\\Node;\n\n$n = Node::load(1);"), "{out}");
    }

    #[test]
    fn an_imported_name_is_only_shortened() {
        let text = "<?php\n\nuse Drupal\\node\\Entity\\Node as N;\n\n$n = \\Drupal\\node\\Entity\\Node::load(1);\n";
        let (title, out) = apply(text, text.find("Node::").unwrap());
        assert_eq!(title, "Shorten to N (imported)");
        assert_eq!(
            out,
            "<?php\n\nuse Drupal\\node\\Entity\\Node as N;\n\n$n = N::load(1);\n"
        );
    }

    #[test]
    fn imported_names_written_in_full_have_a_redundant_namespace() {
        let text = "<?php\n\nuse Drupal\\commerce_order\\Entity\\Order;\nuse Foo\\Bar as Baz;\n\n$o = \\Drupal\\commerce_order\\Entity\\Order::load(1);\n$b = new \\Foo\\Bar();\n$s = '\\Drupal\\commerce_order\\Entity\\Order';\n";
        let ranges = super::redundant_qualifiers(text);
        let greyed: Vec<&str> = ranges.iter().map(|r| &text[r.clone()]).collect();
        assert_eq!(greyed, ["\\Drupal\\commerce_order\\Entity\\"]);
        assert!(super::redundant_qualifiers("<?php\n$o = \\A\\B::c();\n").is_empty());
    }

    #[test]
    fn a_clashing_short_name_is_not_imported() {
        let other = "<?php\n\nuse App\\Node;\n\n$n = \\Drupal\\node\\Entity\\Node::load(1);\n";
        assert!(import_at(other, other.find("Entity").unwrap()).is_none());
        let declared = "<?php\n\nnamespace App;\n\nclass Node {\n  function f() { \\Drupal\\node\\Entity\\Node::load(1); }\n}\n";
        assert!(import_at(declared, declared.find("Entity").unwrap()).is_none());
    }

    #[test]
    fn strings_and_comments_keep_their_names() {
        let text = "<?php\n// Loads a \\Drupal\\node\\Entity\\Node.\n$n = \\Drupal\\node\\Entity\\Node::load(1);\n$class = '\\Drupal\\node\\Entity\\Node';\n/* \\Drupal\\node\\Entity\\Node */\n?>\n<p>\\Drupal\\node\\Entity\\Node</p>\n";
        let (title, out) = apply(text, text.find("Node::").unwrap());
        assert_eq!(title, "Import Drupal\\node\\Entity\\Node");
        assert_eq!(
            out,
            "<?php\n\nuse Drupal\\node\\Entity\\Node;\n// Loads a \\Drupal\\node\\Entity\\Node.\n$n = Node::load(1);\n$class = '\\Drupal\\node\\Entity\\Node';\n/* \\Drupal\\node\\Entity\\Node */\n?>\n<p>\\Drupal\\node\\Entity\\Node</p>\n"
        );
        // Nothing offered on a name in a string.
        assert!(import_at(text, text.find("Node';").unwrap()).is_none());
        // `#[Attribute]` is code, `# note` is not.
        let attr = "#!/usr/bin/env php\n<?php\n#[\\Foo\\Bar\\Attr]\nfunction f() {}\n";
        let (_, out) = apply(attr, attr.find("Attr").unwrap());
        assert_eq!(
            out,
            "#!/usr/bin/env php\n<?php\n\nuse Foo\\Bar\\Attr;\n#[Attr]\nfunction f() {}\n"
        );
    }

    #[test]
    fn what_is_not_a_name_to_import() {
        // A global function, a relative name in a namespace, the declarations themselves.
        assert!(qualified_name_at("<?php\n$l = \\strlen('a');", 9).is_none());
        let relative = "<?php\nnamespace App;\n$x = Sub\\Thing::make();";
        assert!(qualified_name_at(relative, relative.find("Thing").unwrap()).is_none());
        assert!(qualified_name_at("<?php\nnamespace App\\Sub;\n", 20).is_none());
        assert!(qualified_name_at("<?php\nuse App\\Sub\\Thing;\n", 18).is_none());
        let (range, name) = qualified_name_at("<?php\n$o = new \\A\\B();", 17).unwrap();
        assert_eq!((range, name.as_str()), (15..19, "A\\B"));
    }
}
