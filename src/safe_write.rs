//! Writing a file without risking it. The new content goes to a file beside
//! it, reaches the disk, and then takes the old file's place in one step:
//! a crash, a full disk or a power cut leaves the old content or the new
//! one, never a half-written file. `std::fs::write` empties the file first.
//!
//! The file stays what it was: its permissions are kept, a symbolic link
//! stays a link (what it points to is written), and a file with other hard
//! links, or owned by another user, is written in place, as replacing it
//! would cut the links or change its owner. So is one in a folder Devixar
//! cannot create files in.

use std::fs::{File, OpenOptions};
use std::io::{self, Write as _};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

/// Ends the name of a staging file: `.name.<pid>-<n>.devixar-save`.
const STAGING_SUFFIX: &str = ".devixar-save";

/// Whether `path` is the staging file of a save in progress. The file
/// watcher leaves these out: they last a moment and are no change of the
/// project.
pub fn is_staging(path: &Path) -> bool {
    path.file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| name.starts_with('.') && name.ends_with(STAGING_SUFFIX))
}

/// Writes `bytes` to `path`, replacing what is there in one step.
pub fn write(path: &Path, bytes: impl AsRef<[u8]>) -> io::Result<()> {
    let bytes = bytes.as_ref();
    let target = resolve_link(path);
    match replace(&target, bytes) {
        Ok(()) => Ok(()),
        Err(Failure::CannotStage) => std::fs::write(&target, bytes),
        Err(Failure::Io(err)) => Err(err),
    }
}

enum Failure {
    /// Staging is not possible here (the folder takes no new files, the
    /// file has other links or another owner): write in place instead.
    CannotStage,
    /// The write itself failed; the file is as it was.
    Io(io::Error),
}

/// The file a symbolic link points to, so that the link stays one. A link
/// to nothing yet, or any other path, as it is.
fn resolve_link(path: &Path) -> PathBuf {
    let is_link = std::fs::symlink_metadata(path).is_ok_and(|meta| meta.file_type().is_symlink());
    if is_link && let Ok(target) = dunce::canonicalize(path) {
        return target;
    }
    path.to_path_buf()
}

fn replace(target: &Path, bytes: &[u8]) -> Result<(), Failure> {
    let existing = match std::fs::metadata(target) {
        Ok(meta) => Some(meta),
        Err(err) if err.kind() == io::ErrorKind::NotFound => None,
        Err(_) => return Err(Failure::CannotStage),
    };
    if let Some(meta) = &existing {
        if !meta.is_file() {
            return Err(Failure::CannotStage);
        }
        // Replacing needs only the folder's permission: a file this user
        // may not write stays as it is, as it would with a plain write.
        if let Err(err) = writable(target, meta) {
            return Err(Failure::Io(err));
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt as _;
            if meta.nlink() > 1 {
                return Err(Failure::CannotStage);
            }
        }
    }
    let (Some(dir), Some(name)) = (target.parent(), target.file_name()) else {
        return Err(Failure::CannotStage);
    };
    let staging = staging_path(dir, &name.to_string_lossy());
    let Ok(mut file) = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&staging)
    else {
        return Err(Failure::CannotStage);
    };
    let result = (|| {
        if let Some(meta) = &existing {
            keep_owner(&file, meta)?;
        }
        file.write_all(bytes).map_err(Failure::Io)?;
        // Unix modes; on Windows the only one is read-only, and a read-only
        // file cannot be replaced (nor written) anyway.
        #[cfg(unix)]
        if let Some(meta) = &existing {
            file.set_permissions(meta.permissions())
                .map_err(Failure::Io)?;
        }
        file.sync_all().map_err(Failure::Io)?;
        drop(file);
        std::fs::rename(&staging, target).map_err(|err| match err.kind() {
            // Windows: the file is open elsewhere without sharing its
            // deletion; writing in place may still work.
            io::ErrorKind::PermissionDenied => Failure::CannotStage,
            _ => Failure::Io(err),
        })
    })();
    if result.is_err() {
        _ = std::fs::remove_file(&staging);
        return result;
    }
    // The rename is in the folder's entry: it reaches the disk with the
    // folder's.
    #[cfg(unix)]
    if let Ok(dir) = File::open(dir) {
        _ = dir.sync_all();
    }
    Ok(())
}

#[cfg(unix)]
fn writable(path: &Path, _: &std::fs::Metadata) -> io::Result<()> {
    use std::os::unix::ffi::OsStrExt as _;
    let Ok(path) = std::ffi::CString::new(path.as_os_str().as_bytes()) else {
        return Ok(());
    };
    // SAFETY: a NUL-terminated path that lives through the call.
    if unsafe { libc::access(path.as_ptr(), libc::W_OK) } == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

#[cfg(not(unix))]
fn writable(_: &Path, meta: &std::fs::Metadata) -> io::Result<()> {
    if meta.permissions().readonly() {
        Err(io::ErrorKind::PermissionDenied.into())
    } else {
        Ok(())
    }
}

fn staging_path(dir: &Path, name: &str) -> PathBuf {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let n = NEXT.fetch_add(1, Ordering::Relaxed);
    dir.join(format!(
        ".{name}.{}-{n}{STAGING_SUFFIX}",
        std::process::id()
    ))
}

/// The staging file gets the replaced file's owner and group, or the file
/// is written in place: replacing it would hand it to this user.
#[cfg(unix)]
fn keep_owner(file: &File, meta: &std::fs::Metadata) -> Result<(), Failure> {
    use std::os::unix::fs::MetadataExt as _;
    let mine = file.metadata().map_err(Failure::Io)?;
    if mine.uid() == meta.uid() && mine.gid() == meta.gid() {
        return Ok(());
    }
    std::os::unix::fs::fchown(file, Some(meta.uid()), Some(meta.gid()))
        .map_err(|_| Failure::CannotStage)
}

#[cfg(not(unix))]
fn keep_owner(_: &File, _: &std::fs::Metadata) -> Result<(), Failure> {
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("devixar-safe-write-{name}-{}", std::process::id()));
        _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn entries(dir: &Path) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(dir)
            .unwrap()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().to_string())
            .collect();
        names.sort();
        names
    }

    #[test]
    fn creates_and_replaces_leaving_no_staging_file() {
        let dir = temp_dir("replace");
        let file = dir.join("a.txt");
        write(&file, "one").unwrap();
        write(&file, "two, longer").unwrap();
        write(&file, "3").unwrap();
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "3");
        assert_eq!(entries(&dir), ["a.txt"]);
        _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_missing_folder_is_an_error() {
        let dir = temp_dir("missing");
        assert!(write(&dir.join("no/such/a.txt"), "x").is_err());
        _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn knows_staging_files() {
        let staging = staging_path(Path::new("/p"), "main.rs");
        assert!(is_staging(&staging));
        assert!(!is_staging(Path::new("/p/main.rs")));
        assert!(!is_staging(Path::new("/p/devixar-save")));
    }

    #[cfg(unix)]
    #[test]
    fn keeps_permissions_links_and_hard_links() {
        use std::os::unix::fs::PermissionsExt as _;
        let dir = temp_dir("unix");
        // Permissions.
        let script = dir.join("run.sh");
        std::fs::write(&script, "old").unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o750)).unwrap();
        write(&script, "new").unwrap();
        let mode = std::fs::metadata(&script).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o750);
        // A symbolic link stays one; its target gets the content.
        let target = dir.join("target.txt");
        let link = dir.join("link.txt");
        std::fs::write(&target, "old").unwrap();
        std::os::unix::fs::symlink(&target, &link).unwrap();
        write(&link, "through the link").unwrap();
        assert!(
            std::fs::symlink_metadata(&link)
                .unwrap()
                .file_type()
                .is_symlink()
        );
        assert_eq!(
            std::fs::read_to_string(&target).unwrap(),
            "through the link"
        );
        // A file this user may not write is not replaced.
        let locked = dir.join("locked.txt");
        std::fs::write(&locked, "old").unwrap();
        std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o444)).unwrap();
        // (root may write anything.)
        if std::fs::OpenOptions::new()
            .write(true)
            .open(&locked)
            .is_err()
        {
            assert!(write(&locked, "new").is_err());
            assert_eq!(std::fs::read_to_string(&locked).unwrap(), "old");
        }
        // Hard links keep sharing the file.
        let first = dir.join("first.txt");
        let second = dir.join("second.txt");
        std::fs::write(&first, "old").unwrap();
        std::fs::hard_link(&first, &second).unwrap();
        write(&first, "shared").unwrap();
        assert_eq!(std::fs::read_to_string(&second).unwrap(), "shared");
        assert!(!entries(&dir).iter().any(|n| n.ends_with(STAGING_SUFFIX)));
        _ = std::fs::remove_dir_all(&dir);
    }
}
