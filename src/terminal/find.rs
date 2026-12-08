//! Find in a terminal's output: the search, apart from the view so it can be
//! tested on a terminal fed with text.

use alacritty_terminal::Term;
use alacritty_terminal::grid::Dimensions;
use alacritty_terminal::index::{Boundary, Column, Direction, Line, Point, Side};
use alacritty_terminal::term::search::{Match, RegexIter, RegexSearch};

/// Wrapped rows looked at beyond the screen, so that a match that starts
/// above it (or ends below it) is still found and marked.
const AROUND: i32 = 100;

/// The pattern for the terminal's search; None when there is nothing to find.
///
/// Plain text is escaped. Without Match case the search goes by the
/// library's own rule: a capital letter makes it case-sensitive.
pub fn find_pattern(query: &str, regex: bool, case_sensitive: bool) -> Option<String> {
    if query.is_empty() {
        return None;
    }
    let body = if regex {
        query.to_string()
    } else {
        regex::escape(query)
    };
    Some(if case_sensitive {
        format!("(?-i){body}")
    } else {
        body
    })
}

/// The matches on the rows in sight, top to bottom.
pub fn visible_matches<T>(term: &Term<T>, regex: &mut RegexSearch) -> Vec<Match> {
    let top = -(term.grid().display_offset() as i32);
    let bottom = top + term.screen_lines() as i32 - 1;
    let mut start = term.line_search_left(Point::new(Line(top), Column(0)));
    let mut end = term.line_search_right(Point::new(Line(bottom), Column(0)));
    start.line = start.line.max(Line(top - AROUND));
    end.line = end.line.min(Line(bottom + AROUND));
    RegexIter::new(start, end, Direction::Right, term, regex)
        .skip_while(|m| m.end().line.0 < top)
        .take_while(|m| m.start().line.0 <= bottom)
        .collect()
}

/// The match after `from` in `direction` (Left goes up, to older output),
/// wrapping around at either end. Without `from` it is the one nearest the
/// bottom of the screen, going up; or the top, going down.
pub fn step_match<T>(
    term: &Term<T>,
    regex: &mut RegexSearch,
    from: Option<&Match>,
    direction: Direction,
    max_lines: Option<usize>,
) -> Option<Match> {
    let origin = match (from, direction) {
        (Some(m), Direction::Right) => m.end().add(term, Boundary::None, 1),
        (Some(m), Direction::Left) => m.start().sub(term, Boundary::None, 1),
        (None, Direction::Left) => {
            let bottom = term.screen_lines() as i32 - 1 - term.grid().display_offset() as i32;
            Point::new(Line(bottom), term.last_column())
        }
        (None, Direction::Right) => {
            Point::new(Line(-(term.grid().display_offset() as i32)), Column(0))
        }
    };
    let side = match direction {
        Direction::Right => Side::Left,
        Direction::Left => Side::Right,
    };
    term.search_next(regex, origin, direction, side, max_lines)
}

#[cfg(test)]
mod tests {
    use alacritty_terminal::grid::Scroll;
    use alacritty_terminal::index::{Column, Direction, Line, Point};
    use alacritty_terminal::term::search::RegexSearch;

    use super::super::backend::test_term;
    use super::{find_pattern, step_match, visible_matches};

    fn regex(query: &str) -> RegexSearch {
        RegexSearch::new(&find_pattern(query, false, false).unwrap()).unwrap()
    }

    #[test]
    fn builds_the_pattern() {
        assert_eq!(find_pattern("", false, false), None);
        assert_eq!(find_pattern("a.b", false, false).as_deref(), Some(r"a\.b"));
        assert_eq!(find_pattern("a.b", true, false).as_deref(), Some("a.b"));
        assert_eq!(find_pattern("ab", false, true).as_deref(), Some("(?-i)ab"));
    }

    #[test]
    fn match_case_is_kept() {
        let (term, _) = test_term(20, 3, b"Error\r\nerror\r\n");
        let mut any = RegexSearch::new(&find_pattern("error", false, false).unwrap()).unwrap();
        assert_eq!(visible_matches(&term, &mut any).len(), 2);
        let mut exact = RegexSearch::new(&find_pattern("error", false, true).unwrap()).unwrap();
        let found = visible_matches(&term, &mut exact);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].start().line, Line(1));
    }

    #[test]
    fn marks_only_the_rows_in_sight() {
        // Five lines on a screen of three: "hit 0" and "hit 1" scrolled out.
        let output = b"hit 0\r\nhit 1\r\nhit 2\r\nhit 3\r\nhit 4";
        let (mut term, _) = test_term(20, 3, output);
        let mut hit = regex("hit");
        let lines: Vec<i32> = visible_matches(&term, &mut hit)
            .iter()
            .map(|m| m.start().line.0)
            .collect();
        assert_eq!(lines, [0, 1, 2]);
        term.scroll_display(Scroll::Top);
        let lines: Vec<i32> = visible_matches(&term, &mut hit)
            .iter()
            .map(|m| m.start().line.0)
            .collect();
        assert_eq!(lines, [-2, -1, 0]);
    }

    #[test]
    fn a_wrapped_match_is_one() {
        // 10 columns: "needle" starts on the first row and ends on the second.
        let (term, _) = test_term(10, 3, b"abcdeneedle\r\n");
        let found = visible_matches(&term, &mut regex("needle"));
        assert_eq!(found.len(), 1);
        assert_eq!(*found[0].start(), Point::new(Line(0), Column(5)));
        assert_eq!(*found[0].end(), Point::new(Line(1), Column(0)));
    }

    #[test]
    fn steps_up_and_down_and_wraps_around() {
        let output = b"hit 0\r\nhit 1\r\nhit 2\r\nhit 3\r\nhit 4";
        let (term, _) = test_term(20, 3, output);
        let mut hit = regex("hit");
        let line =
            |m: Option<_>| m.map(|m: alacritty_terminal::term::search::Match| m.start().line.0);
        // Up from the bottom of the screen: the newest first.
        let first = step_match(&term, &mut hit, None, Direction::Left, None);
        assert_eq!(line(first.clone()), Some(2));
        let mut at = first;
        let mut seen = Vec::new();
        for _ in 0..5 {
            at = step_match(&term, &mut hit, at.as_ref(), Direction::Left, None);
            seen.push(line(at.clone()).unwrap());
        }
        // Into the scrollback, then around to the newest again.
        assert_eq!(seen, [1, 0, -1, -2, 2]);
        // Down from there wraps to the oldest.
        let down = step_match(&term, &mut hit, at.as_ref(), Direction::Right, None);
        assert_eq!(line(down), Some(-2));
    }
}
