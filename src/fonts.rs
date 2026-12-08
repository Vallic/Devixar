//! The fonts installed on this machine, for the font settings.
//!
//! GPUI lists the families it can draw with. Which of them have letters, and
//! which are monospace, is read from the font files: GPUI does not say, and
//! neither the system nor the file's own flag is right about it (both call
//! Noto Sans Mono proportional).

use std::collections::HashMap;
use std::sync::OnceLock;

use gpui_kit::App;

/// The families GPUI can draw with, sorted. Listed once: GPUI reads the
/// system's fonts when it starts, and listing them takes about a hundred
/// milliseconds on macOS.
pub fn installed(cx: &App) -> &'static [String] {
    static NAMES: OnceLock<Vec<String>> = OnceLock::new();
    NAMES.get_or_init(|| sorted_families(cx.text_system().all_font_names()))
}

fn sorted_families(mut names: Vec<String>) -> Vec<String> {
    // A leading dot marks a font the system keeps for itself (macOS).
    names.retain(|name| !name.trim().is_empty() && !name.starts_with('.'));
    names.sort_by_cached_key(|name| (name.to_lowercase(), name.clone()));
    names.dedup();
    names
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    /// No letter "m": symbols, emoji, or another script only. GPUI's text
    /// system on Linux will not load such a font either.
    NoLetters,
    Proportional,
    Monospace,
}

/// What the font files say about the installed families.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct Scan {
    families: HashMap<String, Kind>,
}

impl Scan {
    /// Adds what one face of `family` is: a family is as usable as its best
    /// face, and monospace when every face with letters is.
    fn note(&mut self, family: &str, face: Kind) {
        let kind = match (self.families.get(family), face) {
            (None | Some(Kind::NoLetters), face) => face,
            (Some(known), Kind::NoLetters) => *known,
            (Some(Kind::Monospace), Kind::Monospace) => Kind::Monospace,
            (Some(_), _) => Kind::Proportional,
        };
        self.families.insert(family.to_string(), kind);
    }
}

/// Reads the tables of every font file the system has: some hundred
/// milliseconds, so not for the main thread. Nothing of the files is kept.
pub fn scan() -> Scan {
    let mut db = fontdb::Database::new();
    db.load_system_fonts();
    let mut scan = Scan::default();
    for face in db.faces() {
        let Some(kind) = db.with_face_data(face.id, face_kind).flatten() else {
            continue;
        };
        // Under every name the face has: Windows lists a family under its
        // name in the system's language.
        for (family, _) in &face.families {
            scan.note(family, kind);
        }
    }
    scan
}

/// What one face is, or None when the file cannot be read as a font.
fn face_kind(data: &[u8], index: u32) -> Option<Kind> {
    let face = ttf_parser::Face::parse(data, index).ok()?;
    if face.glyph_index('m').is_none() {
        return Some(Kind::NoLetters);
    }
    let width = |letter| face.glyph_hor_advance(face.glyph_index(letter)?);
    Some(match (width('i'), width('M')) {
        (Some(narrow), Some(wide)) if narrow == wide => Kind::Monospace,
        _ => Kind::Proportional,
    })
}

static SCAN: OnceLock<Scan> = OnceLock::new();

/// The result of [`scan`], once it was made in this process.
pub fn scanned() -> Option<&'static Scan> {
    SCAN.get()
}

/// Keeps `scan` for [`scanned`]: the installed fonts are the ones GPUI read
/// at startup, so one reading serves until Devixar closes.
pub fn keep_scan(scan: Scan) -> &'static Scan {
    SCAN.get_or_init(|| scan)
}

/// The families to choose from.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct Lists {
    /// Every installed family with letters, sorted.
    pub all: Vec<String>,
    /// Those of `all` that are monospace. Empty until the font files are
    /// read.
    pub monospace: Vec<String>,
}

/// `installed` without the families known to have no letters, and the
/// monospace ones among them. A family the scan did not come across (named
/// differently by the system, or in a folder of its own) stays in `all`.
pub fn lists(installed: &[String], scan: Option<&Scan>) -> Lists {
    let kind = |family: &String| scan.and_then(|scan| scan.families.get(family)).copied();
    let all: Vec<String> = installed
        .iter()
        .filter(|family| kind(family) != Some(Kind::NoLetters))
        .cloned()
        .collect();
    let monospace = all
        .iter()
        .filter(|family| kind(family) == Some(Kind::Monospace))
        .cloned()
        .collect();
    Lists { all, monospace }
}

#[cfg(test)]
mod tests {
    use super::{Kind, Lists, Scan, lists, sorted_families};

    fn names(names: &[&str]) -> Vec<String> {
        names.iter().map(|name| name.to_string()).collect()
    }

    #[test]
    fn families_are_sorted_without_the_systems_own() {
        assert_eq!(
            sorted_families(names(&[
                "Noto Sans",
                "cantarell",
                ".SF NS",
                "Adwaita Mono",
                "Noto Sans",
                "",
                "Cantarell",
            ])),
            names(&["Adwaita Mono", "Cantarell", "cantarell", "Noto Sans"])
        );
    }

    #[test]
    fn a_family_is_as_usable_as_its_best_face() {
        let mut scan = Scan::default();
        // Symbols in one file, letters in another.
        scan.note("Mixed", Kind::NoLetters);
        scan.note("Mixed", Kind::Proportional);
        scan.note("Mixed", Kind::NoLetters);
        // Monospace only when every face with letters is.
        scan.note("Mono", Kind::Monospace);
        scan.note("Mono", Kind::NoLetters);
        scan.note("Mono", Kind::Monospace);
        scan.note("Half", Kind::Monospace);
        scan.note("Half", Kind::Proportional);
        scan.note("Half", Kind::Monospace);
        scan.note("Emoji", Kind::NoLetters);
        assert_eq!(scan.families["Mixed"], Kind::Proportional);
        assert_eq!(scan.families["Mono"], Kind::Monospace);
        assert_eq!(scan.families["Half"], Kind::Proportional);
        assert_eq!(scan.families["Emoji"], Kind::NoLetters);
    }

    #[test]
    fn lists_leave_out_fonts_without_letters() {
        let installed = names(&["Emoji", "Mono", "Sans", "Unknown"]);
        // Before the font files are read: everything, no monospace group.
        assert_eq!(
            lists(&installed, None),
            Lists {
                all: installed.clone(),
                monospace: Vec::new()
            }
        );
        let mut scan = Scan::default();
        scan.note("Emoji", Kind::NoLetters);
        scan.note("Mono", Kind::Monospace);
        scan.note("Sans", Kind::Proportional);
        scan.note("Not Installed Mono", Kind::Monospace);
        assert_eq!(
            lists(&installed, Some(&scan)),
            Lists {
                all: names(&["Mono", "Sans", "Unknown"]),
                monospace: names(&["Mono"])
            }
        );
    }

    /// Reads this machine's fonts, and checks the well-known ones among
    /// them.
    #[test]
    fn scans_the_fonts_of_this_machine() {
        let scan = super::scan();
        let known = [
            ("Liberation Mono", Kind::Monospace),
            ("DejaVu Sans Mono", Kind::Monospace),
            ("Noto Sans Mono", Kind::Monospace),
            ("Courier New", Kind::Monospace),
            ("Menlo", Kind::Monospace),
            ("Consolas", Kind::Monospace),
            ("Liberation Sans", Kind::Proportional),
            ("DejaVu Sans", Kind::Proportional),
            ("Noto Sans", Kind::Proportional),
            ("Arial", Kind::Proportional),
            ("Helvetica", Kind::Proportional),
            ("Segoe UI", Kind::Proportional),
            ("Noto Color Emoji", Kind::NoLetters),
        ];
        for (family, kind) in known {
            if let Some(found) = scan.families.get(family) {
                assert_eq!(*found, kind, "{family}");
            }
        }
    }
}
