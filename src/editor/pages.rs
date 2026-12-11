//! Files too large to hold in memory are shown a page at a time, read-only:
//! a few megabytes of whole lines, with buttons to the next and previous
//! page and a strip to jump anywhere in the file.

use std::io::{self, Read, Seek, SeekFrom};

/// How much of the file a page holds, at most.
pub const PAGE: u64 = 8 * 1024 * 1024;
/// How far a page's edge moves to fall between two lines; past it, a line
/// is cut where the edge falls.
const LOOK: u64 = 64 * 1024;

/// The part of a file a tab shows: bytes `start..end` of `total`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Page {
    pub start: u64,
    pub end: u64,
    pub total: u64,
}

impl Page {
    pub fn is_first(&self) -> bool {
        self.start == 0
    }

    pub fn is_last(&self) -> bool {
        self.end >= self.total
    }
}

/// Which page to show.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PageAt {
    First,
    Previous,
    Next,
    Last,
    /// The page shown, read again: the file changed.
    Same,
    /// The page at this fraction of the file, from 0 to 1.
    Fraction(f64),
}

/// How lines end and characters are cut in the file's encoding.
#[derive(Clone, Copy)]
pub struct Layout {
    /// The bytes a line ends with: "\n" in the encoding.
    pub newline: &'static [u8],
    /// Whether the encoding is UTF-8, where a cut must not fall inside a
    /// character.
    pub utf8: bool,
}

impl Layout {
    /// Characters start at multiples of this many bytes.
    fn unit(&self) -> u64 {
        self.newline.len() as u64
    }
}

/// Where the page `at` is in a file of `total` bytes, from the page shown.
pub fn locate<F: Read + Seek>(
    file: &mut F,
    total: u64,
    at: PageAt,
    current: Option<Page>,
    layout: Layout,
) -> io::Result<Page> {
    let page = |start: u64, end: u64| Page { start, end, total };
    let first = |file: &mut F| -> io::Result<Page> {
        let end = line_start_before(file, PAGE.min(total), 0, total, layout)?;
        Ok(page(0, end))
    };
    let from = |file: &mut F, start: u64| -> io::Result<Page> {
        if start >= total {
            return last(file, total, layout);
        }
        let end = line_start_before(file, start.saturating_add(PAGE), start, total, layout)?;
        Ok(page(start, end))
    };
    match (at, current) {
        (PageAt::Last, _) => last(file, total, layout),
        (PageAt::Fraction(fraction), _) => {
            let at = (fraction.clamp(0.0, 1.0) * total as f64) as u64;
            if at == 0 {
                return first(file);
            }
            let start = line_start_after(file, at.min(total), total, total, layout)?;
            from(file, start)
        }
        (PageAt::First, _) | (_, None) => first(file),
        (PageAt::Next, Some(current)) => from(file, current.end),
        (PageAt::Previous, Some(current)) => {
            let end = current.start.min(total);
            if end == 0 {
                return first(file);
            }
            let start = line_start_after(file, end.saturating_sub(PAGE), end, total, layout)?;
            Ok(page(start, end))
        }
        (PageAt::Same, Some(current)) => from(file, current.start),
    }
}

/// The last page: up to [`PAGE`] bytes before the end.
fn last<F: Read + Seek>(file: &mut F, total: u64, layout: Layout) -> io::Result<Page> {
    let start = line_start_after(file, total.saturating_sub(PAGE), total, total, layout)?;
    Ok(Page {
        start,
        end: total,
        total,
    })
}

/// The first start of a line at `at` or after it, before `limit`; when no
/// line starts within [`LOOK`], the first character boundary from `at`.
fn line_start_after<F: Read + Seek>(
    file: &mut F,
    at: u64,
    limit: u64,
    total: u64,
    layout: Layout,
) -> io::Result<u64> {
    let unit = layout.unit();
    let at = at - at % unit;
    if at == 0 || at >= total {
        return Ok(at.min(total));
    }
    // From the newline that may end at `at`.
    let from = at - unit;
    let to = (at + LOOK).min(limit).min(total);
    let bytes = read_range(file, from, to)?;
    let mut start = at;
    while start <= to && start < limit {
        if ends_line(&bytes, from, start, layout) {
            return Ok(start);
        }
        start += unit;
    }
    char_boundary(file, at, total, layout, true)
}

/// The last start of a line at `at` or before it and after `floor`; when no
/// line starts within [`LOOK`], the last character boundary before `at`.
/// At the end of the file, the end.
fn line_start_before<F: Read + Seek>(
    file: &mut F,
    at: u64,
    floor: u64,
    total: u64,
    layout: Layout,
) -> io::Result<u64> {
    if at >= total {
        return Ok(total);
    }
    let unit = layout.unit();
    let at = at - at % unit;
    let from = at.saturating_sub(LOOK).max(floor);
    let bytes = read_range(file, from, at)?;
    let mut start = at;
    while start >= from + unit && start > floor {
        if ends_line(&bytes, from, start, layout) {
            return Ok(start);
        }
        start -= unit;
    }
    let cut = char_boundary(file, at, total, layout, false)?;
    // A character wider than what is left: the page still moves on.
    Ok(if cut > floor {
        cut
    } else {
        at.max(floor + unit)
    })
}

/// Whether a line ends just before `start`, in `bytes` read from `from`.
fn ends_line(bytes: &[u8], from: u64, start: u64, layout: Layout) -> bool {
    let end = (start - from) as usize;
    let newline = layout.newline;
    end >= newline.len() && bytes.get(end - newline.len()..end) == Some(newline)
}

/// A character boundary at `at`: the first one from it, or the last one
/// before it. Only UTF-8 has characters of several bytes of one unit.
fn char_boundary<F: Read + Seek>(
    file: &mut F,
    at: u64,
    total: u64,
    layout: Layout,
    forward: bool,
) -> io::Result<u64> {
    if !layout.utf8 || at == 0 || at >= total {
        return Ok(at);
    }
    let from = at.saturating_sub(3);
    let bytes = read_range(file, from, (at + 4).min(total))?;
    let continuation = |pos: u64| {
        bytes
            .get((pos - from) as usize)
            .is_some_and(|byte| byte & 0xC0 == 0x80)
    };
    let mut pos = at;
    while continuation(pos) && pos > 0 && pos < total {
        if forward {
            pos += 1;
        } else {
            pos -= 1;
        }
    }
    Ok(pos)
}

/// Bytes `from..to` of the file.
pub fn read_range<F: Read + Seek>(file: &mut F, from: u64, to: u64) -> io::Result<Vec<u8>> {
    let mut bytes = vec![0; to.saturating_sub(from) as usize];
    file.seek(SeekFrom::Start(from))?;
    file.read_exact(&mut bytes)?;
    Ok(bytes)
}

/// A size as people read it: "512 KB", "8.0 MB", "4.66 GB".
pub fn size(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    let bytes = bytes as f64;
    if bytes >= KB * KB * KB {
        format!("{:.2} GB", bytes / (KB * KB * KB))
    } else if bytes >= KB * KB {
        format!("{:.1} MB", bytes / (KB * KB))
    } else {
        format!("{:.0} KB", bytes / KB)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    const UTF8: Layout = Layout {
        newline: b"\n",
        utf8: true,
    };

    fn lines(count: usize, width: usize) -> Vec<u8> {
        (0..count)
            .map(|n| format!("{n:0width$}\n", width = width - 1))
            .collect::<String>()
            .into_bytes()
    }

    fn at(bytes: &[u8], at: PageAt, current: Option<Page>, layout: Layout) -> Page {
        locate(
            &mut Cursor::new(bytes),
            bytes.len() as u64,
            at,
            current,
            layout,
        )
        .unwrap()
    }

    /// Every page starts and ends between two lines.
    fn whole_lines(bytes: &[u8], page: Page) -> bool {
        let starts = |pos: u64| pos == 0 || pos == page.total || bytes[pos as usize - 1] == b'\n';
        starts(page.start) && starts(page.end)
    }

    #[test]
    fn pages_hold_whole_lines_and_follow_each_other() {
        // 30 MB of 100-byte lines: four pages, the last one short.
        let bytes = lines(300_000, 100);
        let first = at(&bytes, PageAt::First, None, UTF8);
        assert_eq!(first.start, 0);
        assert!(first.end <= PAGE && first.end > PAGE - 100);
        let mut page = first;
        let mut count = 1;
        while !page.is_last() {
            let next = at(&bytes, PageAt::Next, Some(page), UTF8);
            assert_eq!(next.start, page.end, "no gap, no overlap");
            assert!(whole_lines(&bytes, next));
            let back = at(&bytes, PageAt::Previous, Some(next), UTF8);
            assert_eq!(back.end, next.start);
            assert!(whole_lines(&bytes, back));
            page = next;
            count += 1;
        }
        assert_eq!(count, 4);
        assert_eq!(page.end, bytes.len() as u64);
        let last = at(&bytes, PageAt::Last, Some(first), UTF8);
        assert_eq!(last.end, bytes.len() as u64);
        assert!(whole_lines(&bytes, last) && last.end - last.start <= PAGE);
        // The last page has no next one, the first no previous one.
        assert_eq!(at(&bytes, PageAt::Next, Some(last), UTF8), last);
        assert_eq!(at(&bytes, PageAt::Previous, Some(first), UTF8), first);
    }

    #[test]
    fn a_jump_lands_on_a_line_near_its_fraction() {
        let bytes = lines(300_000, 100);
        let page = at(&bytes, PageAt::Fraction(0.5), None, UTF8);
        let half = bytes.len() as u64 / 2;
        assert!(page.start >= half && page.start < half + 100);
        assert!(whole_lines(&bytes, page));
        assert_eq!(at(&bytes, PageAt::Fraction(0.0), None, UTF8).start, 0);
        assert!(at(&bytes, PageAt::Fraction(1.0), None, UTF8).is_last());
    }

    #[test]
    fn a_page_read_again_keeps_its_start_and_takes_what_was_added() {
        let mut bytes = lines(100, 100);
        let page = at(&bytes, PageAt::First, None, UTF8);
        assert_eq!(page.end, 10_000);
        bytes.extend(lines(10, 100));
        let again = at(&bytes, PageAt::Same, Some(page), UTF8);
        assert_eq!((again.start, again.end, again.total), (0, 11_000, 11_000));
    }

    #[test]
    fn one_line_of_many_megabytes_is_cut_between_characters() {
        // "é" is two bytes: no cut falls inside one.
        let bytes = "é".repeat(6 * 1024 * 1024).into_bytes();
        let mut page = at(&bytes, PageAt::First, None, UTF8);
        while !page.is_last() {
            assert!(std::str::from_utf8(&bytes[page.start as usize..page.end as usize]).is_ok());
            let next = at(&bytes, PageAt::Next, Some(page), UTF8);
            assert_eq!(next.start, page.end);
            assert!(next.end > next.start);
            page = next;
        }
        let back = at(&bytes, PageAt::Previous, Some(page), UTF8);
        assert!(std::str::from_utf8(&bytes[back.start as usize..back.end as usize]).is_ok());
    }

    #[test]
    fn utf16_pages_end_between_lines_on_whole_characters() {
        let layout = Layout {
            newline: &[0x0A, 0x00],
            utf8: false,
        };
        // A mark, then lines of "\u{0A0A}" characters: their bytes look
        // like newlines one byte off, and must not be taken for them.
        let mut bytes = vec![0xFF, 0xFE];
        for _ in 0..200_000 {
            for _ in 0..30 {
                bytes.extend([0x0A, 0x0A]);
            }
            bytes.extend([0x0A, 0x00]);
        }
        let first = at(&bytes, PageAt::First, None, layout);
        let next = at(&bytes, PageAt::Next, Some(first), layout);
        for edge in [first.end, next.start, next.end] {
            assert_eq!(edge % 2, 0);
            assert_eq!(&bytes[edge as usize - 2..edge as usize], &[0x0A, 0x00]);
        }
        assert_eq!(at(&bytes, PageAt::Previous, Some(next), layout), first);
        let last = at(&bytes, PageAt::Last, None, layout);
        assert_eq!(last.start % 2, 0);
        assert_eq!(
            &bytes[last.start as usize - 2..last.start as usize],
            &[0x0A, 0x00]
        );
    }

    #[test]
    fn sizes_read_as_people_say_them() {
        assert_eq!(size(512 * 1024), "512 KB");
        assert_eq!(size(8 * 1024 * 1024), "8.0 MB");
        assert_eq!(size(5_000_000_000), "4.66 GB");
    }
}
