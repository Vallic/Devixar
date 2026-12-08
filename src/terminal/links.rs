//! Links in the terminal: the ones a program marks (OSC 8), web addresses,
//! and file paths with an optional line and column.
//!
//! This is the text side: where in a line a link is, and what it opens. The
//! view reads the line under the pointer from the grid and does the opening.
//!
//! What a terminal shows comes from whatever program printed it (a log, a
//! file passed to `cat`, another computer over SSH), so only web and mail
//! addresses go to the system, and files only ever open in the editor.

use std::ops::Range;
use std::path::{Component, Path, PathBuf};
use std::sync::OnceLock;

/// What a link opens.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Target {
    /// A web or mail address, for the system's browser or mail program.
    Url(String),
    /// A file, for the editor, with a line and column counted from 1.
    File {
        path: PathBuf,
        line: Option<u32>,
        column: Option<u32>,
    },
    /// A folder, for the system's file manager.
    Folder(PathBuf),
}

impl Target {
    /// The target in words, for a link whose text does not show it.
    pub fn describe(&self) -> String {
        match self {
            Target::Url(url) => url.clone(),
            Target::File { path, line, column } => {
                let mut text = path.display().to_string();
                if let Some(line) = line {
                    text.push_str(&format!(":{line}"));
                    if let Some(column) = column {
                        text.push_str(&format!(":{column}"));
                    }
                }
                text
            }
            Target::Folder(path) => path.display().to_string(),
        }
    }
}

/// The longest address or path looked for around the pointer.
const MAX_LENGTH: usize = 2048;

/// This computer's name, as `file://` addresses carry it.
pub fn this_host() -> Option<&'static str> {
    static HOST: OnceLock<Option<String>> = OnceLock::new();
    HOST.get_or_init(|| sysinfo::System::host_name().ok())
        .as_deref()
}

// ----------------------------------------------------------------- addresses

/// What an address opens, or None when it is not one to follow: web and
/// mail addresses go to the system, and a `file:` address of this computer
/// opens here. Other schemes and other computers' files are left alone.
/// Asks the file system for `file:` addresses.
pub fn address_target(address: &str, this_host: Option<&str>) -> Option<Target> {
    let address = address.trim();
    if address.len() > 4 * MAX_LENGTH || address.chars().any(|c| c.is_control() || c == ' ') {
        return None;
    }
    let (scheme, rest) = address.split_once(':')?;
    match scheme.to_ascii_lowercase().as_str() {
        "http" | "https" => {
            let host = rest.strip_prefix("//")?;
            (!host.is_empty() && !host.starts_with('/')).then(|| Target::Url(address.to_string()))
        }
        "mailto" => (!rest.is_empty()).then(|| Target::Url(address.to_string())),
        "file" => {
            let (path, line, column) = file_address(rest, this_host)?;
            file_target(path, line, column)
        }
        _ => None,
    }
}

/// `//host/path#L12` (what follows `file:`) → the path, and a line and column
/// when the address carries them. None for a file of another computer.
fn file_address(
    rest: &str,
    this_host: Option<&str>,
) -> Option<(PathBuf, Option<u32>, Option<u32>)> {
    let rest = rest.strip_prefix("//")?;
    let (rest, fragment) = match rest.split_once('#') {
        Some((rest, fragment)) => (rest, Some(fragment)),
        None => (rest, None),
    };
    let rest = rest.split_once('?').map_or(rest, |(rest, _)| rest);
    let (host, path) = rest.split_at(rest.find('/')?);
    let here = host.is_empty()
        || host.eq_ignore_ascii_case("localhost")
        || this_host.is_some_and(|this| same_host(this, host));
    if !here {
        return None;
    }
    let path = percent_decoded(path)?;
    // `/C:/dir/file` is `C:/dir/file` on Windows.
    let path = match path.as_bytes() {
        [b'/', drive, b':', ..] if cfg!(windows) && drive.is_ascii_alphabetic() => &path[1..],
        _ => &path[..],
    };
    let (line, column) = fragment.map_or((None, None), position);
    Some((PathBuf::from(path), line, column))
}

/// Whether two names are one computer: `box` and `box.lan` are.
fn same_host(a: &str, b: &str) -> bool {
    let short = |name: &str| name.split('.').next().unwrap_or(name).to_ascii_lowercase();
    !a.is_empty() && short(a) == short(b)
}

fn percent_decoded(text: &str) -> Option<String> {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        let hex = |byte: u8| (byte as char).to_digit(16);
        match (bytes[at], bytes.get(at + 1), bytes.get(at + 2)) {
            (b'%', Some(&high), Some(&low)) if hex(high).is_some() && hex(low).is_some() => {
                out.push((hex(high)? * 16 + hex(low)?) as u8);
                at += 3;
            }
            (byte, ..) => {
                out.push(byte);
                at += 1;
            }
        }
    }
    String::from_utf8(out).ok()
}

/// `L12`, `L12C5`, `12:5` or `12,5` (after `#` in an address) → line 12,
/// column 5.
fn position(fragment: &str) -> (Option<u32>, Option<u32>) {
    let rest = fragment.strip_prefix(['L', 'l']).unwrap_or(fragment);
    let digits = |text: &str| text.bytes().take_while(u8::is_ascii_digit).count();
    let line_len = digits(rest);
    let Ok(line) = rest[..line_len].parse::<u32>() else {
        return (None, None);
    };
    let rest = &rest[line_len..];
    let column = rest
        .strip_prefix(['C', 'c', ':', ','])
        .and_then(|rest| rest[..digits(rest)].parse::<u32>().ok());
    (Some(line), column)
}

/// The file or folder at an absolute `path`. Some programs write the line
/// into the path itself (`/src/main.rs:12:5`): that is tried when no such
/// file exists.
fn file_target(path: PathBuf, line: Option<u32>, column: Option<u32>) -> Option<Target> {
    if !path.is_absolute() {
        return None;
    }
    let path = normalized(&path);
    match std::fs::metadata(&path) {
        Ok(found) if found.is_file() => Some(Target::File { path, line, column }),
        Ok(found) if found.is_dir() => Some(Target::Folder(path)),
        _ => {
            let text: Vec<char> = path.to_str()?.chars().collect();
            let (length, line, column) = location_at_end(&text);
            let path = PathBuf::from(text[..length].iter().collect::<String>());
            (line.is_some() && path.is_file()).then_some(Target::File { path, line, column })
        }
    }
}

/// The web or `file://` address around `index` in a line of text, as a
/// range of its characters.
pub fn address_at(chars: &[char], index: usize) -> Option<Range<usize>> {
    const SCHEMES: [&str; 3] = ["https://", "http://", "file://"];
    if index >= chars.len() {
        return None;
    }
    let starts_with = |at: usize, word: &str| {
        chars.len() - at >= word.len()
            && chars[at..]
                .iter()
                .zip(word.chars())
                .all(|(have, want)| *have == want)
    };
    (index.saturating_sub(MAX_LENGTH)..=index).find_map(|start| {
        let scheme = SCHEMES.iter().find(|scheme| starts_with(start, scheme))?;
        let body = start + scheme.len();
        let mut end = body;
        while end < chars.len() && end - start < MAX_LENGTH && address_char(chars[end]) {
            end += 1;
        }
        let end = without_closing_marks(chars, start, end);
        (end > body && index < end).then_some(start..end)
    })
}

/// A character an address can hold. Of the letters outside ASCII only real
/// letters and digits: a frame drawn around text ends an address.
fn address_char(c: char) -> bool {
    if c.is_ascii() {
        c.is_ascii_alphanumeric() || "-._~:/?#[]@!$&'()*+,;=%".contains(c)
    } else {
        c.is_alphanumeric()
    }
}

/// Where `start..end` ends without the marks of the sentence around it: a
/// full stop or comma, a closing quote, a bracket that was opened before
/// `start`.
fn without_closing_marks(chars: &[char], start: usize, mut end: usize) -> usize {
    while end > start {
        let count = |mark: char| chars[start..end].iter().filter(|c| **c == mark).count();
        let closes_outside = |open: char, close: char| count(open) < count(close);
        let drop = match chars[end - 1] {
            '.' | ',' | ';' | ':' | '!' | '?' | '\'' | '"' | '`' | '*' | '>' => true,
            ')' => closes_outside('(', ')'),
            ']' => closes_outside('[', ']'),
            '}' => closes_outside('{', '}'),
            _ => false,
        };
        if !drop {
            break;
        }
        end -= 1;
    }
    end
}

// --------------------------------------------------------------------- paths

/// Text that may name a file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PathCandidate {
    /// The path as written.
    pub path: String,
    /// The characters to mark as the link: the path, and the line and
    /// column written right after it.
    pub range: Range<usize>,
    pub line: Option<u32>,
    pub column: Option<u32>,
}

/// The texts around `index` that may name a file, the likeliest first:
/// the whole word (a path may hold brackets, as `app/[slug]/page.tsx`), then
/// the part of it between brackets, quotes and commas (`(src/a.js:10:5)`).
/// Whether such a file exists is for [`resolve`] to find out.
pub fn path_candidates(chars: &[char], index: usize) -> Vec<PathCandidate> {
    let mut found: Vec<PathCandidate> = Vec::new();
    for delimiters in ["", "\"'`()[]{}<>=,"] {
        if let Some(candidate) = path_candidate(chars, index, delimiters)
            && !found.contains(&candidate)
        {
            found.push(candidate);
        }
    }
    found
}

fn path_candidate(chars: &[char], index: usize, delimiters: &str) -> Option<PathCandidate> {
    let stop = |c: char| c.is_whitespace() || c.is_control() || delimiters.contains(c) || frame(c);
    if index >= chars.len() || stop(chars[index]) {
        return None;
    }
    let mut start = index;
    while start > 0 && index - start < MAX_LENGTH && !stop(chars[start - 1]) {
        start -= 1;
    }
    let mut end = index + 1;
    while end < chars.len() && end - index < MAX_LENGTH && !stop(chars[end]) {
        end += 1;
    }
    while start < end && matches!(chars[start], '"' | '\'' | '`' | '(' | '[' | '{' | '<') {
        start += 1;
    }
    let end = without_closing_marks(chars, start, end);

    let (length, mut line, mut column) = location_at_end(&chars[start..end]);
    let path_end = start + length;
    let mut link_end = end;
    if line.is_none() {
        if let Some((found, after)) = pair_in_brackets(chars, end) {
            // `src/app.ts(12,5)`, when the bracket ended the word.
            (line, column) = (Some(found.0), found.1);
            link_end = after;
        } else {
            // `File "x.py", line 12` (Python) and `in x.php on line 12` (PHP).
            let quotes = chars[end..]
                .iter()
                .take(2)
                .take_while(|c| matches!(c, '"' | '\''))
                .count();
            line = number_after(chars, end + quotes, ", line ")
                .or_else(|| number_after(chars, end, " on line "));
        }
    }
    if index >= link_end {
        return None;
    }
    let path: String = chars[start..path_end].iter().collect();
    let plausible = !path.is_empty()
        && !path.contains("://")
        && path.chars().any(char::is_alphabetic)
        && (line.is_some() || path.contains(['/', '\\', '.']));
    plausible.then_some(PathCandidate {
        path,
        range: start..link_end,
        line,
        column,
    })
}

/// A character of a frame drawn around text (box drawing, block elements).
fn frame(c: char) -> bool {
    ('\u{2500}'..='\u{259F}').contains(&c)
}

/// `…:12` at the end of `text` → where its colon is, and 12.
fn number_at_end(text: &[char]) -> Option<(usize, u32)> {
    let digits = text.iter().rev().take_while(|c| c.is_ascii_digit()).count();
    if digits == 0 || digits > 9 || digits >= text.len() {
        return None;
    }
    let colon = text.len() - digits - 1;
    let number: String = text[colon + 1..].iter().collect();
    (text[colon] == ':').then_some((colon, number.parse().ok()?))
}

/// The line and column a path ends with: `a.rs:12:5`, `a.rs:12` or
/// `a.ts(12,5)`. Returns the length of the path itself with them.
fn location_at_end(text: &[char]) -> (usize, Option<u32>, Option<u32>) {
    if let Some((colon, last)) = number_at_end(text) {
        return match number_at_end(&text[..colon]) {
            Some((colon, line)) => (colon, Some(line), Some(last)),
            None => (colon, Some(last), None),
        };
    }
    if text.last() == Some(&')')
        && let Some(open) = text.iter().rposition(|c| *c == '(')
        && let Some(((line, column), after)) = pair_in_brackets(text, open)
        && after == text.len()
    {
        return (open, Some(line), column);
    }
    (text.len(), None, None)
}

/// `(12,5)` or `(12)` at `at` → the numbers, and where the text goes on.
fn pair_in_brackets(chars: &[char], at: usize) -> Option<((u32, Option<u32>), usize)> {
    if chars.get(at) != Some(&'(') {
        return None;
    }
    let (line, mut next) = number(chars, at + 1)?;
    let mut column = None;
    if chars.get(next) == Some(&',') {
        let from = next + 1 + usize::from(chars.get(next + 1) == Some(&' '));
        let (found, after) = number(chars, from)?;
        (column, next) = (Some(found), after);
    }
    (chars.get(next) == Some(&')')).then_some(((line, column), next + 1))
}

/// The number that starts at `at`, and where it ends.
fn number(chars: &[char], at: usize) -> Option<(u32, usize)> {
    let digits: String = chars
        .get(at..)?
        .iter()
        .take(9)
        .take_while(|c| c.is_ascii_digit())
        .collect();
    Some((digits.parse().ok()?, at + digits.len()))
}

/// The number that follows `words` at `at`.
fn number_after(chars: &[char], at: usize, words: &str) -> Option<u32> {
    let rest = chars.get(at..)?;
    let matches = rest.len() >= words.len() && rest.iter().zip(words.chars()).all(|(a, b)| *a == b);
    matches
        .then(|| number(chars, at + words.len()))
        .flatten()
        .map(|(found, _)| found)
}

/// The file a candidate names: as written when the path is absolute or
/// starts at the home folder (`~/`), else looked for in each of `bases`.
/// `git diff` writes `a/` and `b/` in front of its paths; those are tried
/// without. Asks the file system.
pub fn resolve(
    candidate: &PathCandidate,
    bases: &[PathBuf],
    home: Option<&Path>,
) -> Option<Target> {
    let written = candidate.path.as_str();
    let mut tries: Vec<PathBuf> = Vec::new();
    if let Some(rest) = written.strip_prefix("~/") {
        tries.extend(home.map(|home| home.join(rest)));
    } else if Path::new(written).is_absolute() {
        tries.push(PathBuf::from(written));
    } else {
        tries.extend(bases.iter().map(|base| base.join(written)));
        if let Some(rest) = written
            .strip_prefix("a/")
            .or_else(|| written.strip_prefix("b/"))
        {
            tries.extend(bases.iter().map(|base| base.join(rest)));
        }
    }
    let found = tries.into_iter().find(|path| path.is_file())?;
    // Without `./` and `../`, so the editor knows the file by one name. A
    // symlinked folder can make that another file: then as written.
    let tidy = normalized(&found);
    let path = if tidy.is_file() { tidy } else { found };
    Some(Target::File {
        path,
        line: candidate.line,
        column: candidate.column,
    })
}

/// `a/./b/../c` → `a/c`, without asking the file system.
fn normalized(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                if matches!(out.components().next_back(), Some(Component::Normal(_))) {
                    out.pop();
                } else if !out.has_root() {
                    out.push("..");
                }
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};

    use super::{
        PathCandidate, Target, address_at, address_target, file_address, normalized,
        path_candidates, position, resolve,
    };

    fn chars(text: &str) -> Vec<char> {
        text.chars().collect()
    }

    /// The address found with the pointer on the first character of `on`.
    fn address(line: &str, on: &str) -> Option<String> {
        let chars = chars(line);
        let index = line[..line.find(on).expect("`on` is in the line")]
            .chars()
            .count();
        address_at(&chars, index).map(|range| chars[range].iter().collect())
    }

    /// A candidate: path, line, column, and the text marked as the link.
    type Found = (String, Option<u32>, Option<u32>, String);

    /// The candidates with the pointer on the first character of `on`.
    fn candidates(line: &str, on: &str) -> Vec<Found> {
        let chars = chars(line);
        let index = line[..line.find(on).expect("`on` is in the line")]
            .chars()
            .count();
        path_candidates(&chars, index)
            .into_iter()
            .map(|c| {
                let marked = chars[c.range.clone()].iter().collect();
                (c.path, c.line, c.column, marked)
            })
            .collect()
    }

    fn one(path: &str, line: Option<u32>, column: Option<u32>, marked: &str) -> Found {
        (path.to_string(), line, column, marked.to_string())
    }

    #[test]
    fn web_addresses_in_a_line() {
        let line = "The MR is open: https://github.com/Vallic/web/pull/421, from develop";
        assert_eq!(
            address(line, "github").as_deref(),
            Some("https://github.com/Vallic/web/pull/421")
        );
        assert_eq!(
            address(line, "https").as_deref(),
            Some("https://github.com/Vallic/web/pull/421")
        );
        assert_eq!(address(line, "The"), None);
        assert_eq!(address(line, ", from"), None);
        assert_eq!(address(line, "develop"), None);
        // In brackets, as sources are listed; with brackets of its own.
        assert_eq!(
            address(
                "- Exoscale (https://www.exoscale.com/lp/cloud-spain/)",
                "exoscale"
            )
            .as_deref(),
            Some("https://www.exoscale.com/lp/cloud-spain/")
        );
        assert_eq!(
            address(
                "see https://en.wikipedia.org/wiki/Rust_(programming_language).",
                "wiki"
            )
            .as_deref(),
            Some("https://en.wikipedia.org/wiki/Rust_(programming_language)")
        );
        assert_eq!(
            address("[docs](http://localhost:8080/a?b=1&c=2#top)!", "localhost").as_deref(),
            Some("http://localhost:8080/a?b=1&c=2#top")
        );
        // Two in one line: each its own.
        let two = "http://a.example/x http://b.example/y";
        assert_eq!(
            address(two, "b.example").as_deref(),
            Some("http://b.example/y")
        );
        assert_eq!(
            address(two, "a.example").as_deref(),
            Some("http://a.example/x")
        );
        // A frame around the text ends an address; a scheme alone is none.
        assert_eq!(
            address("│ https://devixar.com/docs │", "devixar").as_deref(),
            Some("https://devixar.com/docs")
        );
        assert_eq!(address("https:// nothing", "https"), None);
        assert_eq!(address("ftp://files.example/x", "files"), None);
    }

    #[test]
    fn only_web_mail_and_local_file_addresses_are_followed() {
        let url = |address: &str| address_target(address, Some("box"));
        assert_eq!(
            url("https://github.com/Vallic/Devixar/pull/3"),
            Some(Target::Url(
                "https://github.com/Vallic/Devixar/pull/3".into()
            ))
        );
        assert_eq!(
            url("HTTP://example.com"),
            Some(Target::Url("HTTP://example.com".into()))
        );
        assert_eq!(
            url("mailto:someone@example.com"),
            Some(Target::Url("mailto:someone@example.com".into()))
        );
        for refused in [
            "javascript:alert(1)",
            "ssh://host/path",
            "vscode://file/etc/passwd",
            "x-man-page://ls",
            "https://",
            "https:///no-host",
            "https://example.com/a b",
            "https://example.com/\u{1b}[0m",
            "calc.exe",
            "",
        ] {
            assert_eq!(url(refused), None, "{refused}");
        }
    }

    #[test]
    fn file_addresses() {
        let parse =
            |address: &str| file_address(address.strip_prefix("file:").unwrap(), Some("box.lan"));
        let path = |path: &str| PathBuf::from(path);
        assert_eq!(
            parse("file:///src/main.rs"),
            Some((path("/src/main.rs"), None, None))
        );
        assert_eq!(
            parse("file://localhost/src/main.rs"),
            Some((path("/src/main.rs"), None, None))
        );
        assert_eq!(
            parse("file://box/src/main.rs"),
            Some((path("/src/main.rs"), None, None))
        );
        assert_eq!(
            parse("file://BOX.lan/src/main.rs"),
            Some((path("/src/main.rs"), None, None))
        );
        // Another computer's file, as `ls --hyperlink` prints over SSH.
        assert_eq!(parse("file://server/src/main.rs"), None);
        assert_eq!(
            parse("file:///my%20notes/caf%C3%A9.md?x=1#L12"),
            Some((path("/my notes/café.md"), Some(12), None))
        );
        assert_eq!(
            parse("file:///a.rs#L12C5"),
            Some((path("/a.rs"), Some(12), Some(5)))
        );
        assert_eq!(
            parse("file:///a.rs#12:5"),
            Some((path("/a.rs"), Some(12), Some(5)))
        );
        assert_eq!(
            parse("file:///a.rs#section"),
            Some((path("/a.rs"), None, None))
        );
        assert_eq!(parse("file:relative"), None);
        assert_eq!(position("L7,3"), (Some(7), Some(3)));
        assert_eq!(position(""), (None, None));
    }

    #[test]
    fn paths_with_lines_and_columns() {
        assert_eq!(
            candidates("error --> src/terminal/backend.rs:197:23", "terminal"),
            [one(
                "src/terminal/backend.rs",
                Some(197),
                Some(23),
                "src/terminal/backend.rs:197:23"
            )]
        );
        // Go and C compilers end the position with a colon.
        assert_eq!(
            candidates("./cmd/server/main.go:12:3: undefined: x", "cmd"),
            [one(
                "./cmd/server/main.go",
                Some(12),
                Some(3),
                "./cmd/server/main.go:12:3"
            )]
        );
        assert_eq!(
            candidates("see README.md.", "README"),
            [one("README.md", None, None, "README.md")]
        );
        assert_eq!(
            candidates("Makefile:12: recipe failed", "Makefile"),
            [one("Makefile", Some(12), None, "Makefile:12")]
        );
        // Windows.
        assert_eq!(
            candidates(r" --> C:\work\app\src\main.rs:8:1", "work"),
            [one(
                r"C:\work\app\src\main.rs",
                Some(8),
                Some(1),
                r"C:\work\app\src\main.rs:8:1"
            )]
        );
        // TypeScript's plain output, and a stack trace.
        assert_eq!(
            candidates("src/app.ts(12,5): error TS2322", "app"),
            [one("src/app.ts", Some(12), Some(5), "src/app.ts(12,5)")]
        );
        assert_eq!(
            candidates("    at run (/srv/app/lib/run.js:10:5)", "srv"),
            [one(
                "/srv/app/lib/run.js",
                Some(10),
                Some(5),
                "/srv/app/lib/run.js:10:5"
            )]
        );
        // Python and PHP name the line in words.
        assert_eq!(
            candidates(r#"  File "/srv/app/main.py", line 12, in <module>"#, "srv"),
            [one("/srv/app/main.py", Some(12), None, "/srv/app/main.py")]
        );
        assert_eq!(
            candidates("PHP Warning: x in /var/www/web/index.php on line 31", "var"),
            [one(
                "/var/www/web/index.php",
                Some(31),
                None,
                "/var/www/web/index.php"
            )]
        );
        // Brackets that belong to the path, and ones around it.
        assert_eq!(
            candidates("app/[slug]/page.tsx:3", "slug"),
            [one(
                "app/[slug]/page.tsx",
                Some(3),
                None,
                "app/[slug]/page.tsx:3"
            ),]
        );
        assert_eq!(
            candidates("[src/main.rs:12:5] x = 1", "main"),
            [one("src/main.rs", Some(12), Some(5), "src/main.rs:12:5")]
        );
        // The whole word first, then the part between the brackets.
        assert_eq!(
            candidates(
                "see [the notes](docs/notes.md) and --out=target/x.txt",
                "notes.md"
            ),
            [
                one("notes](docs/notes.md)", None, None, "notes](docs/notes.md)"),
                one("docs/notes.md", None, None, "docs/notes.md"),
            ]
        );
        assert_eq!(
            candidates(
                "see [the notes](docs/notes.md) and --out=target/x.txt",
                "target"
            ),
            [
                one("--out=target/x.txt", None, None, "--out=target/x.txt"),
                one("target/x.txt", None, None, "target/x.txt"),
            ]
        );
    }

    #[test]
    fn what_is_not_a_path() {
        for (line, on) in [
            ("just some words here", "some"),
            ("at 12:34:56 it failed", "12"),
            ("https://example.com/a.rs", "example"),
            ("a │ b", "│"),
            ("ends with a colon:", ":"),
        ] {
            assert_eq!(candidates(line, on), [], "{line}");
        }
    }

    #[test]
    fn resolves_against_the_folders_given() {
        let root = std::env::temp_dir().join(format!("devixar-links-{}", std::process::id()));
        let project = root.join("project");
        let home = root.join("home");
        std::fs::create_dir_all(project.join("src/deep")).unwrap();
        std::fs::create_dir_all(&home).unwrap();
        std::fs::write(project.join("src/main.rs"), "fn main() {}\n").unwrap();
        std::fs::write(home.join("notes.md"), "notes\n").unwrap();

        let candidate = |path: &str, line: Option<u32>| PathCandidate {
            path: path.to_string(),
            range: 0..path.chars().count(),
            line,
            column: None,
        };
        let bases = [project.join("src/deep"), project.clone()];
        let file = |path: PathBuf, line: Option<u32>| {
            Some(Target::File {
                path,
                line,
                column: None,
            })
        };
        let main = project.join("src/main.rs");

        // Relative: in the first folder that has it.
        assert_eq!(
            resolve(&candidate("src/main.rs", Some(3)), &bases, None),
            file(main.clone(), Some(3))
        );
        assert_eq!(
            resolve(&candidate("../main.rs", None), &bases, None),
            file(main.clone(), None)
        );
        assert_eq!(
            resolve(&candidate("./src/./main.rs", None), &bases, None),
            file(main.clone(), None)
        );
        // As `git diff` writes it.
        assert_eq!(
            resolve(&candidate("b/src/main.rs", None), &bases, None),
            file(main.clone(), None)
        );
        // Absolute, and from the home folder.
        assert_eq!(
            resolve(&candidate(main.to_str().unwrap(), None), &[], None),
            file(main.clone(), None)
        );
        assert_eq!(
            resolve(&candidate("~/notes.md", None), &bases, Some(&home)),
            file(home.join("notes.md"), None)
        );
        // A folder is not a file to open, nor is what does not exist.
        assert_eq!(resolve(&candidate("src", None), &bases, None), None);
        assert_eq!(
            resolve(&candidate("src/missing.rs", None), &bases, None),
            None
        );
        assert_eq!(resolve(&candidate("~/notes.md", None), &bases, None), None);

        // An address: the file, the folder, and the line some programs
        // write into the path.
        let address = |path: &Path, tail: &str| {
            address_target(&format!("file://{}{tail}", path.display()), None)
        };
        if cfg!(unix) {
            assert_eq!(address(&main, "#L4"), file(main.clone(), Some(4)));
            assert_eq!(address(&main, ":4"), file(main.clone(), Some(4)));
            assert_eq!(address(&project, ""), Some(Target::Folder(project.clone())));
            assert_eq!(address(&project.join("none.rs"), ""), None);
        }
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn tidies_paths_without_the_file_system() {
        assert_eq!(normalized(Path::new("a/./b/../c")), PathBuf::from("a/c"));
        assert_eq!(normalized(Path::new("../a")), PathBuf::from("../a"));
        if cfg!(unix) {
            assert_eq!(normalized(Path::new("/a/../../b")), PathBuf::from("/b"));
        }
    }

    #[test]
    fn describes_what_a_link_opens() {
        assert_eq!(
            Target::Url("https://devixar.com".into()).describe(),
            "https://devixar.com"
        );
        let file = Target::File {
            path: PathBuf::from("src/main.rs"),
            line: Some(12),
            column: Some(5),
        };
        assert_eq!(file.describe(), "src/main.rs:12:5");
    }
}
