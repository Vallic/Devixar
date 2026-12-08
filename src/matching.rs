//! How well a name fits what is typed of it: language servers send
//! completions unfiltered, or filtered their own way, and unordered.

use std::ops::Range;

/// How what is typed fits a name, the best first.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Fit {
    /// The whole name, whatever the case.
    Whole,
    /// Its beginning.
    Start,
    /// The beginnings of its words: `gt` for `grandTotal` or `grand_total`.
    Words,
    /// A piece inside it: `path` for `defpath`.
    Inside,
    /// Its letters in their order, anywhere.
    Scattered,
}

/// Longer names are not looked through for words: it is not worth it.
const LONGEST: usize = 120;

fn same(a: char, b: char) -> bool {
    a == b || a.to_lowercase().eq(b.to_lowercase())
}

/// Where the words of a name begin: at its start, after anything that is
/// not a letter or digit, and at a capital that follows a small letter or
/// is followed by one (`HTMLParser` is `HTML` and `Parser`).
fn word_starts(name: &[char]) -> Vec<bool> {
    (0..name.len())
        .map(|ix| {
            let c = name[ix];
            if !c.is_alphanumeric() {
                return false;
            }
            let Some(&before) = ix.checked_sub(1).and_then(|ix| name.get(ix)) else {
                return true;
            };
            !before.is_alphanumeric()
                || (c.is_uppercase()
                    && (before.is_lowercase()
                        || before.is_ascii_digit()
                        || name.get(ix + 1).is_some_and(|next| next.is_lowercase())))
        })
        .collect()
}

/// Matches `typed` from `from` on: each character goes on where the one
/// before it matched, or begins a later word. The places are pushed on `at`.
fn by_words(
    typed: &[char],
    name: &[char],
    starts: &[bool],
    from: usize,
    goes_on: bool,
    at: &mut Vec<usize>,
) -> bool {
    let Some((&first, rest)) = typed.split_first() else {
        return true;
    };
    if goes_on && name.get(from).is_some_and(|&c| same(c, first)) {
        at.push(from);
        if by_words(rest, name, starts, from + 1, true, at) {
            return true;
        }
        at.pop();
    }
    for next in from..name.len() {
        if starts[next] && same(name[next], first) && !(goes_on && next == from) {
            at.push(next);
            if by_words(rest, name, starts, next + 1, true, at) {
                return true;
            }
            at.pop();
        }
    }
    false
}

/// The characters of `name` that `typed` matches, and how; `None` when its
/// characters are not all in the name in their order.
fn places(typed: &str, name: &str) -> Option<(Fit, Vec<usize>)> {
    let typed: Vec<char> = typed.chars().collect();
    let name: Vec<char> = name.chars().collect();
    if typed.is_empty() {
        return Some((Fit::Start, Vec::new()));
    }
    if typed.len() > name.len() {
        return None;
    }
    // The cheap test first: most names fail it.
    let mut scattered = Vec::with_capacity(typed.len());
    let mut from = 0;
    for &c in &typed {
        let found = (from..name.len()).find(|&ix| same(name[ix], c))?;
        scattered.push(found);
        from = found + 1;
    }
    if (0..typed.len()).all(|ix| same(name[ix], typed[ix])) {
        let fit = if typed.len() == name.len() {
            Fit::Whole
        } else {
            Fit::Start
        };
        return Some((fit, (0..typed.len()).collect()));
    }
    if name.len() <= LONGEST {
        let mut at = Vec::with_capacity(typed.len());
        if by_words(&typed, &name, &word_starts(&name), 0, false, &mut at) {
            return Some((Fit::Words, at));
        }
    }
    let inside = (1..=name.len() - typed.len())
        .find(|&start| (0..typed.len()).all(|ix| same(name[start + ix], typed[ix])));
    if let Some(start) = inside {
        return Some((Fit::Inside, (start..start + typed.len()).collect()));
    }
    Some((Fit::Scattered, scattered))
}

/// How `typed` fits `name`: `None` when it does not.
pub fn fit(typed: &str, name: &str) -> Option<Fit> {
    places(typed, name).map(|(fit, _)| fit)
}

/// The parts of `name`, in bytes, that `typed` matches: what a list shows
/// marked. Nothing when it does not fit.
pub fn marks(typed: &str, name: &str) -> Vec<Range<usize>> {
    let Some((_, at)) = places(typed, name) else {
        return Vec::new();
    };
    let bytes: Vec<(usize, char)> = name.char_indices().collect();
    let mut marks: Vec<Range<usize>> = Vec::new();
    for ix in at {
        let (start, c) = bytes[ix];
        let end = start + c.len_utf8();
        match marks.last_mut() {
            Some(last) if last.end == start => last.end = end,
            _ => marks.push(start..end),
        }
    }
    marks
}

#[cfg(test)]
// Lists of one range are what these functions take.
#[allow(clippy::single_range_in_vec_init)]
mod tests {
    use super::{Fit, fit, marks};

    #[test]
    fn says_how_a_name_fits() {
        assert_eq!(fit("order", "Order"), Some(Fit::Whole));
        assert_eq!(fit("Ord", "OrderItem"), Some(Fit::Start));
        assert_eq!(fit("ord", "OrderItem"), Some(Fit::Start));
        assert_eq!(fit("", "anything"), Some(Fit::Start));
        // The beginnings of words, however the name separates them.
        assert_eq!(fit("gt", "grandTotal"), Some(Fit::Words));
        assert_eq!(fit("gt", "grand_total"), Some(Fit::Words));
        assert_eq!(fit("stri", "fmt.Stringer"), Some(Fit::Words));
        assert_eq!(fit("stri", "fmt.FormatString"), Some(Fit::Words));
        assert_eq!(fit("pa", "__package__"), Some(Fit::Words));
        assert_eq!(fit("hp", "HTMLParser"), Some(Fit::Words));
        assert_eq!(fit("ord", "$order"), Some(Fit::Words));
        assert_eq!(fit("bc", "basketCount"), Some(Fit::Words));
        assert_eq!(fit("basCo", "basketCount"), Some(Fit::Words));
        // A word may have to be passed over to find the one that goes on.
        assert_eq!(fit("bar", "BazBar"), Some(Fit::Words));
        assert_eq!(fit("path", "defpath"), Some(Fit::Inside));
        assert_eq!(fit("ord", "Override"), Some(Fit::Scattered));
        assert_eq!(fit("gt", "__getattribute__"), Some(Fit::Scattered));
        assert_eq!(fit("bask", "PictureInPictureWindow"), None);
        assert_eq!(fit("orders", "Order"), None);
        assert_eq!(fit("čaj", "Čajnik"), Some(Fit::Start));
        // The order of the fits is the order of a list.
        assert!(Fit::Whole < Fit::Start && Fit::Start < Fit::Words);
        assert!(Fit::Words < Fit::Inside && Fit::Inside < Fit::Scattered);
    }

    #[test]
    fn marks_what_matched() {
        assert_eq!(marks("ord", "OrderItem"), [0..3]);
        assert_eq!(marks("gt", "grandTotal"), [0..1, 5..6]);
        assert_eq!(marks("basCo", "basketCount"), [0..3, 6..8]);
        assert_eq!(marks("path", "defpath"), [3..7]);
        assert_eq!(marks("ord", "Override"), [0..1, 3..4, 6..7]);
        assert_eq!(marks("ča", "Čajnik"), [0..3]);
        assert!(marks("xyz", "Order").is_empty());
        assert!(marks("", "Order").is_empty());
    }
}
