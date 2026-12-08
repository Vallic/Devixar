//! Clipboard history: the last texts copied or cut in the editor, for Paste
//! from History. Kept in memory only, as a clipboard can hold secrets, and
//! for the whole app: a text copied in one project window pastes in another.

use gpui_kit::{App, Global};

/// Texts kept.
const KEEP: usize = 20;
/// Longer texts are not kept.
const MAX_TEXT: usize = 256 * 1024;
/// Characters of a text's first line shown in the list.
const LABEL_CHARS: usize = 80;

#[derive(Default)]
pub struct ClipboardHistory(Vec<String>);

impl Global for ClipboardHistory {}

impl ClipboardHistory {
    /// Puts a text first; the same text copied before moves up.
    pub fn push(&mut self, text: String) {
        if text.trim().is_empty() || text.len() > MAX_TEXT {
            return;
        }
        self.0.retain(|old| *old != text);
        self.0.insert(0, text);
        self.0.truncate(KEEP);
    }

    /// The newest first.
    pub fn entries(&self) -> &[String] {
        &self.0
    }
}

/// Keeps what is on the clipboard now: called right after a copy or cut.
pub fn record(cx: &mut App) {
    if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
        cx.default_global::<ClipboardHistory>().push(text);
    }
}

/// A text as the list shows it: its first line that is not blank, and how
/// many lines it has.
pub fn label(text: &str) -> (String, String) {
    let first = text
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .unwrap_or_default();
    let mut shown: String = first.chars().take(LABEL_CHARS).collect();
    if first.chars().count() > LABEL_CHARS {
        shown.push('…');
    }
    let lines = text.trim_end_matches('\n').lines().count();
    let detail = if lines > 1 {
        format!("{lines} lines")
    } else {
        String::new()
    };
    (shown, detail)
}

#[cfg(test)]
mod tests {
    use super::{ClipboardHistory, KEEP, MAX_TEXT, label};

    #[test]
    fn keeps_the_newest_once() {
        let mut history = ClipboardHistory::default();
        history.push("a".into());
        history.push("b".into());
        history.push("a".into());
        assert_eq!(history.entries(), ["a", "b"]);
        history.push("  \n".into());
        history.push("x".repeat(MAX_TEXT + 1));
        assert_eq!(history.entries().len(), 2);
        for n in 0..30 {
            history.push(n.to_string());
        }
        assert_eq!(history.entries().len(), KEEP);
        assert_eq!(history.entries()[0], "29");
    }

    #[test]
    fn labels_show_the_first_line() {
        assert_eq!(label("one"), ("one".into(), String::new()));
        assert_eq!(
            label("\n   fn main() {\n}\n"),
            ("fn main() {".into(), "3 lines".into())
        );
        let (shown, _) = label(&"é".repeat(100));
        assert_eq!(shown.chars().count(), 81);
        assert!(shown.ends_with('…'));
    }
}
