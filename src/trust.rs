//! Trusted projects. Opening a project can run its code: language servers
//! run build scripts, Git runs commands from the repository's configuration,
//! and `.devixar/` files name commands for tasks, formatting, debugging and
//! database passwords. A project outside the trusted folders opens in
//! restricted mode, where none of that runs, until it is trusted.
//!
//! The list is `trusted.toml` in the config folder, and kept here too, for
//! the checks made off the main thread (Git, language servers).

use std::path::{Path, PathBuf};
use std::sync::RwLock;

use serde::{Deserialize, Serialize};

static TRUSTED: RwLock<Vec<PathBuf>> = RwLock::new(Vec::new());

const HEADER: &str = "\
# Projects in these folders may run their own code in Devixar: language
# servers, Git, tasks, formatters and the debugger. Any other project opens
# in restricted mode until you trust it. Settings → Trusted Projects.
";

#[derive(Debug, Default, Deserialize, Serialize)]
#[serde(default)]
struct File {
    folders: Vec<PathBuf>,
}

pub fn path() -> PathBuf {
    crate::settings::config_dir().join("trusted.toml")
}

/// Reads the list at startup. Before Devixar kept one, the projects opened
/// already are trusted: nothing was restricted when they were opened.
pub fn init() {
    let folders = load_from(&path()).unwrap_or_else(|| {
        let session = crate::settings::Session::load();
        let mut folders: Vec<PathBuf> = session
            .recent_projects
            .iter()
            .chain(session.open_projects.iter().flatten())
            .cloned()
            .collect();
        folders = tidy(folders);
        if let Err(err) = save_to(&path(), &folders) {
            log::warn!("{}: {err}", path().display());
        }
        folders
    });
    *TRUSTED.write().unwrap() = folders;
}

fn load_from(path: &Path) -> Option<Vec<PathBuf>> {
    let text = std::fs::read_to_string(path).ok()?;
    match toml::from_str::<File>(&text) {
        Ok(file) => Some(file.folders),
        Err(err) => {
            // A file that does not read trusts nothing, rather than everything.
            log::warn!("{}: {err}", path.display());
            Some(Vec::new())
        }
    }
}

fn save_to(path: &Path, folders: &[PathBuf]) -> std::io::Result<()> {
    let file = File {
        folders: folders.to_vec(),
    };
    let body = toml::to_string(&file).map_err(std::io::Error::other)?;
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::write(path, format!("{HEADER}\n{body}"))
}

/// Sorted, without duplicates, and without folders inside another one.
fn tidy(mut folders: Vec<PathBuf>) -> Vec<PathBuf> {
    folders.sort();
    folders.dedup();
    let all = folders.clone();
    folders.retain(|f| !all.iter().any(|other| other != f && f.starts_with(other)));
    folders
}

fn canonical(path: &Path) -> PathBuf {
    dunce::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

/// The trusted folders, as listed.
pub fn folders() -> Vec<PathBuf> {
    TRUSTED.read().unwrap().clone()
}

/// Whether the project or file at `path` is in a trusted folder.
pub fn is_trusted(path: &Path) -> bool {
    covers(&TRUSTED.read().unwrap(), &canonical(path))
}

fn covers(folders: &[PathBuf], path: &Path) -> bool {
    folders.iter().any(|f| path.starts_with(f))
}

/// Whether Git may run in `path`: a trusted folder, or a repository that
/// holds one (a trusted project inside a larger repository).
pub fn allows_git(path: &Path) -> bool {
    let path = canonical(path);
    let folders = TRUSTED.read().unwrap();
    covers(&folders, &path) || folders.iter().any(|f| f.starts_with(&path))
}

/// Trusts `folder` and every project in it.
pub fn trust(folder: &Path) -> std::io::Result<()> {
    let mut folders = folders();
    folders.push(canonical(folder));
    let folders = tidy(folders);
    save_to(&path(), &folders)?;
    *TRUSTED.write().unwrap() = folders;
    Ok(())
}

/// Takes `folder` off the list. Projects in it open restricted from now on,
/// unless another folder on the list holds them.
pub fn untrust(folder: &Path) -> std::io::Result<()> {
    let mut folders = folders();
    folders.retain(|f| f != folder);
    save_to(&path(), &folders)?;
    *TRUSTED.write().unwrap() = folders;
    Ok(())
}

/// For tests: trusts `folder` in this process only, without the file.
#[cfg(test)]
pub fn trust_here(folder: &Path) {
    TRUSTED.write().unwrap().push(canonical(folder));
}

/// The folder the trust prompt offers to trust as a whole: the project's
/// parent, when that is a folder of projects (`~/Projects`) and not one
/// downloads land in, nor the home folder itself.
pub fn suggested_parent(root: &Path) -> Option<PathBuf> {
    let home = dirs::home_dir()?;
    let parent = root.parent()?;
    let unsafe_folders = [
        Some(home.clone()),
        dirs::download_dir(),
        dirs::desktop_dir(),
        Some(std::env::temp_dir()),
    ];
    let too_broad = unsafe_folders
        .iter()
        .flatten()
        .any(|f| parent == f.as_path() || (parent.starts_with(f) && f != &home));
    (parent.starts_with(&home) && !too_broad).then(|| parent.to_path_buf())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_folder_trusts_what_is_inside_it() {
        let folders = vec![PathBuf::from("/home/me/code")];
        assert!(covers(&folders, Path::new("/home/me/code")));
        assert!(covers(&folders, Path::new("/home/me/code/app/src/main.rs")));
        assert!(!covers(&folders, Path::new("/home/me/codex")));
        assert!(!covers(&folders, Path::new("/home/me")));
    }

    #[test]
    fn tidies_the_list() {
        let folders = tidy(vec![
            PathBuf::from("/p/b"),
            PathBuf::from("/p/a/inner"),
            PathBuf::from("/p/a"),
            PathBuf::from("/p/b"),
        ]);
        assert_eq!(folders, vec![PathBuf::from("/p/a"), PathBuf::from("/p/b")]);
    }

    #[test]
    fn reads_and_writes_the_file() {
        let dir = std::env::temp_dir().join(format!("devixar-trust-{}", std::process::id()));
        let file = dir.join("trusted.toml");
        assert_eq!(load_from(&file), None);
        let folders = vec![PathBuf::from("/p/a"), PathBuf::from("/p/with \"quote\"")];
        save_to(&file, &folders).unwrap();
        let text = std::fs::read_to_string(&file).unwrap();
        assert!(text.starts_with("# Projects in these folders"), "{text}");
        assert_eq!(load_from(&file), Some(folders));
        std::fs::write(&file, "folders = 3").unwrap();
        assert_eq!(load_from(&file), Some(Vec::new()));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn offers_a_folder_of_projects_but_not_downloads_or_home() {
        let Some(home) = dirs::home_dir() else {
            return;
        };
        assert_eq!(
            suggested_parent(&home.join("Projects/app")),
            Some(home.join("Projects"))
        );
        assert_eq!(suggested_parent(&home.join("app")), None);
        if let Some(downloads) = dirs::download_dir() {
            assert_eq!(suggested_parent(&downloads.join("app")), None);
            assert_eq!(suggested_parent(&downloads.join("zips/app")), None);
        }
        assert_eq!(suggested_parent(&std::env::temp_dir().join("app")), None);
        assert_eq!(suggested_parent(Path::new("/srv/app")), None);
    }
}
