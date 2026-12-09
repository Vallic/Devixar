//! Local history: a copy of each version of a file, whether you saved it or
//! a tool in the terminal changed it, kept for `local_history_days` (three
//! by default). Separate from git, so it also covers uncommitted work.
//!
//! Versions live in the data folder under `history/<project>/<path>/`, one
//! file per version named by the time it was taken, in milliseconds.

use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// Larger files are not kept.
const MAX_SIZE: u64 = 2 * 1024 * 1024;
const EXT: &str = "v";

#[derive(Clone, Debug)]
pub struct Version {
    /// The stored copy.
    pub copy: PathBuf,
    /// The file it is a version of.
    pub path: PathBuf,
    pub time: SystemTime,
}

fn project_dir(root: &Path) -> PathBuf {
    // FNV-1a: stable across runs, unlike the std hasher.
    let mut hash: u64 = 0xcbf29ce484222325;
    for byte in root.to_string_lossy().bytes() {
        hash = (hash ^ byte as u64).wrapping_mul(0x100000001b3);
    }
    let name = root
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_default();
    store().join(format!("{name}-{hash:016x}"))
}

/// Where the versions of every project are kept.
fn store() -> PathBuf {
    #[cfg(test)]
    if let Some(dir) = TEST_STORE.with(|dir| dir.borrow().clone()) {
        return dir;
    }
    crate::settings::data_dir().join("history")
}

#[cfg(test)]
thread_local! {
    /// A test's own store, so that tests never write to the user's.
    static TEST_STORE: std::cell::RefCell<Option<PathBuf>> = const { std::cell::RefCell::new(None) };
}

fn versions_dir(root: &Path, path: &Path) -> Option<PathBuf> {
    let rel = path.strip_prefix(root).ok()?;
    if rel.as_os_str().is_empty() {
        return None;
    }
    Some(project_dir(root).join(rel))
}

fn millis(time: SystemTime) -> u128 {
    time.duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis())
}

/// Keeps the current content of `path` as a version, unless it is the same
/// as the newest one, too large, or binary. `days == 0` turns history off.
pub fn record(root: &Path, path: &Path, days: u64) {
    if days == 0 {
        return;
    }
    let Ok(meta) = std::fs::metadata(path) else {
        return;
    };
    if !meta.is_file() || meta.len() > MAX_SIZE {
        return;
    }
    let Ok(bytes) = std::fs::read(path) else {
        return;
    };
    record_bytes(root, path, &bytes, days);
}

/// Keeps `bytes` as a version of `path`: the content it had when it was
/// read, which may be gone from the disk by now.
pub fn record_bytes(root: &Path, path: &Path, bytes: &[u8], days: u64) {
    if days == 0 || bytes.len() as u64 > MAX_SIZE {
        return;
    }
    if bytes[..bytes.len().min(8000)].contains(&0) {
        return;
    }
    let Some(dir) = versions_dir(root, path) else {
        return;
    };
    let existing = list(&dir, path);
    if existing
        .first()
        .is_some_and(|newest| std::fs::read(&newest.copy).is_ok_and(|old| old == bytes))
    {
        return;
    }
    if std::fs::create_dir_all(&dir).is_err() {
        return;
    }
    let copy = dir.join(format!("{}.{EXT}", millis(SystemTime::now())));
    if let Err(err) = std::fs::write(&copy, bytes) {
        log::warn!("local history: {}: {err}", copy.display());
        return;
    }
    let cutoff = SystemTime::now() - Duration::from_secs(days * 86_400);
    // Keep at least the newest version before this one, whatever its age, so
    // there is always something to compare with.
    for old in existing.iter().skip(1).filter(|v| v.time < cutoff) {
        let _ = std::fs::remove_file(&old.copy);
    }
}

/// The versions stored in `dir` for `path`, newest first.
fn list(dir: &Path, path: &Path) -> Vec<Version> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut versions: Vec<Version> = entries
        .flatten()
        .filter_map(|entry| {
            let copy = entry.path();
            if copy.extension().and_then(|e| e.to_str()) != Some(EXT) {
                return None;
            }
            let ms: u64 = copy.file_stem()?.to_str()?.parse().ok()?;
            Some(Version {
                copy,
                path: path.to_path_buf(),
                time: UNIX_EPOCH + Duration::from_millis(ms),
            })
        })
        .collect();
    versions.sort_by_key(|v| std::cmp::Reverse(v.time));
    versions
}

/// The versions of one file, newest first.
pub fn versions(root: &Path, path: &Path) -> Vec<Version> {
    versions_dir(root, path)
        .map(|dir| list(&dir, path))
        .unwrap_or_default()
}

/// The versions of every file under `dir` (the project root included),
/// newest first.
pub fn versions_under(root: &Path, dir: &Path) -> Vec<Version> {
    let Ok(rel) = dir.strip_prefix(root) else {
        return Vec::new();
    };
    let base = project_dir(root);
    let mut out = Vec::new();
    let mut stack = vec![base.join(rel)];
    while let Some(current) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&current) else {
            continue;
        };
        let mut has_versions = false;
        for entry in entries.flatten() {
            let path = entry.path();
            if entry.file_type().is_ok_and(|t| t.is_dir()) {
                stack.push(path);
            } else {
                has_versions |= path.extension().and_then(|e| e.to_str()) == Some(EXT);
            }
        }
        if has_versions && let Ok(file_rel) = current.strip_prefix(&base) {
            out.extend(list(&current, &root.join(file_rel)));
        }
    }
    out.sort_by_key(|v| std::cmp::Reverse(v.time));
    out
}

/// Removes versions older than `days`, keeping the newest one of each file,
/// and folders left empty.
pub fn prune(root: &Path, days: u64) {
    let cutoff = SystemTime::now() - Duration::from_secs(days.max(1) * 86_400);
    let base = project_dir(root);
    let mut dirs = vec![base.clone()];
    let mut seen = Vec::new();
    while let Some(dir) = dirs.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        seen.push(dir.clone());
        for entry in entries.flatten() {
            if entry.file_type().is_ok_and(|t| t.is_dir()) {
                dirs.push(entry.path());
            }
        }
        for old in list(&dir, &dir).iter().skip(1).filter(|v| v.time < cutoff) {
            let _ = std::fs::remove_file(&old.copy);
        }
    }
    // Deepest first, so a parent is empty once its children are gone.
    seen.sort_by_key(|d| std::cmp::Reverse(d.components().count()));
    for dir in seen {
        if dir != base {
            let _ = std::fs::remove_dir(&dir);
        }
    }
}

/// "14:32:05" today, "Yesterday 09:10", else "3 Dec 09:10".
pub fn label(time: SystemTime) -> String {
    let secs = time.duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs()) as i64;
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs()) as i64;
    let offset = local_offset_secs();
    let (day, tod) = (
        (secs + offset).div_euclid(86_400),
        (secs + offset).rem_euclid(86_400),
    );
    let today = (now + offset).div_euclid(86_400);
    let clock = format!("{:02}:{:02}:{:02}", tod / 3600, tod % 3600 / 60, tod % 60);
    let ago = match now - secs {
        s if s < 60 => "just now".to_string(),
        s if s < 3600 => format!("{} min ago", s / 60),
        s if s < 86_400 => format!("{} h ago", s / 3600),
        s => format!("{} days ago", s / 86_400),
    };
    let when = if day == today {
        clock
    } else if day == today - 1 {
        format!("Yesterday {clock}")
    } else {
        let (_, month, dom) = civil_from_days(day);
        const MONTHS: [&str; 12] = [
            "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
        ];
        format!("{dom} {} {clock}", MONTHS[(month - 1) as usize])
    };
    format!("{when}  ·  {ago}")
}

/// The local time zone's offset from UTC, from `date`, once.
fn local_offset_secs() -> i64 {
    use std::sync::OnceLock;
    static OFFSET: OnceLock<i64> = OnceLock::new();
    *OFFSET.get_or_init(|| {
        let out = std::process::Command::new("date").arg("+%z").output().ok();
        let text = out
            .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
            .unwrap_or_default();
        let sign = if text.starts_with('-') { -1 } else { 1 };
        let digits = text.trim_start_matches(['+', '-']);
        match (
            digits.get(0..2).and_then(|h| h.parse::<i64>().ok()),
            digits.get(2..4).and_then(|m| m.parse::<i64>().ok()),
        ) {
            (Some(h), Some(m)) => sign * (h * 3600 + m * 60),
            _ => 0,
        }
    })
}

/// (year, month 1-12, day 1-31) of days since 1970-01-01.
fn civil_from_days(z: i64) -> (i64, i64, i64) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (yoe + era * 400 + i64::from(m <= 2), m, d)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn records_versions_without_duplicates() {
        let root = std::env::temp_dir().join(format!("devixar-history-{}", std::process::id()));
        let store = root.with_extension("store");
        TEST_STORE.with(|dir| *dir.borrow_mut() = Some(store.clone()));
        let file = root.join("src/a.txt");
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(&file, "one").unwrap();
        record(&root, &file, 3);
        record(&root, &file, 3);
        assert_eq!(versions(&root, &file).len(), 1);
        std::thread::sleep(Duration::from_millis(5));
        std::fs::write(&file, "two").unwrap();
        record(&root, &file, 3);
        let found = versions(&root, &file);
        assert_eq!(found.len(), 2);
        assert_eq!(std::fs::read_to_string(&found[0].copy).unwrap(), "two");
        assert_eq!(versions_under(&root, &root).len(), 2);
        assert_eq!(versions_under(&root, &root.join("src")).len(), 2);
        // Off: nothing more is kept.
        std::fs::write(&file, "three").unwrap();
        record(&root, &file, 0);
        assert_eq!(versions(&root, &file).len(), 2);
        // What was read before, though the disk has another content now.
        std::thread::sleep(Duration::from_millis(5));
        record_bytes(&root, &file, b"before", 3);
        let found = versions(&root, &file);
        assert_eq!(std::fs::read_to_string(&found[0].copy).unwrap(), "before");
        assert!(project_dir(&root).starts_with(&store));
        let _ = std::fs::remove_dir_all(&store);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn civil_dates() {
        assert_eq!(civil_from_days(0), (1970, 1, 1));
        assert_eq!(civil_from_days(20_428), (2025, 12, 6));
    }
}
