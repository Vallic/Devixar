//! Scratch files: files of any language kept in Devixar's own folder and
//! not in a project, for a note or a piece of code to try. A new file
//! without a name ("untitled") is one too, until it is saved somewhere.

use std::path::{Path, PathBuf};

/// Where scratch files are kept.
pub fn dir() -> PathBuf {
    crate::settings::data_dir().join("scratches")
}

/// Whether `path` is a scratch file.
pub fn is_scratch(path: &Path) -> bool {
    path.starts_with(dir())
}

/// A file made by New File and not saved anywhere yet.
pub fn is_untitled(path: &Path) -> bool {
    is_scratch(path)
        && path
            .file_name()
            .is_some_and(|name| name.to_string_lossy().starts_with("untitled"))
}

/// The first of `stem.ext`, `stem-2.ext`, `stem-3.ext`… that `taken` does
/// not have.
pub fn next_name(taken: &[String], stem: &str, extension: &str) -> String {
    let name = |n: usize| {
        let stem = if n == 1 {
            stem.to_string()
        } else {
            format!("{stem}-{n}")
        };
        if extension.is_empty() {
            stem
        } else {
            format!("{stem}.{extension}")
        }
    };
    (1..)
        .map(name)
        .find(|name| !taken.iter().any(|taken| taken.eq_ignore_ascii_case(name)))
        .expect("a free name")
}

/// Makes an empty scratch file `stem.extension`, numbered when that name
/// is taken.
pub fn create(stem: &str, extension: &str) -> std::io::Result<PathBuf> {
    let dir = dir();
    std::fs::create_dir_all(&dir)?;
    let taken: Vec<String> = std::fs::read_dir(&dir)?
        .flatten()
        .map(|entry| entry.file_name().to_string_lossy().to_string())
        .collect();
    let path = dir.join(next_name(&taken, stem, extension));
    std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&path)?;
    Ok(path)
}

/// The scratch files, the one changed last first.
pub fn list() -> Vec<PathBuf> {
    let mut files: Vec<(std::time::SystemTime, PathBuf)> = std::fs::read_dir(dir())
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| {
            let meta = entry.metadata().ok()?;
            meta.is_file().then(|| {
                (
                    meta.modified().unwrap_or(std::time::UNIX_EPOCH),
                    entry.path(),
                )
            })
        })
        .collect();
    files.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
    files.into_iter().map(|(_, path)| path).collect()
}

#[cfg(test)]
mod tests {
    use super::next_name;

    #[test]
    fn numbers_names_that_are_taken() {
        let taken = |names: &[&str]| names.iter().map(|n| n.to_string()).collect::<Vec<_>>();
        assert_eq!(next_name(&[], "scratch", "php"), "scratch.php");
        assert_eq!(
            next_name(&taken(&["scratch.php"]), "scratch", "php"),
            "scratch-2.php"
        );
        assert_eq!(
            next_name(
                &taken(&["scratch.php", "scratch-2.php", "scratch-4.php"]),
                "scratch",
                "php"
            ),
            "scratch-3.php"
        );
        // Another language's file does not take the name; case does not count.
        assert_eq!(
            next_name(&taken(&["scratch.js"]), "scratch", "php"),
            "scratch.php"
        );
        assert_eq!(
            next_name(&taken(&["Untitled.TXT"]), "untitled", "txt"),
            "untitled-2.txt"
        );
        assert_eq!(next_name(&taken(&["notes"]), "notes", ""), "notes-2");
    }
}
