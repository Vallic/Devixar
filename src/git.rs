//! Git through the `git` command: branches, switching, working tree status
//! and the commit log with its graph. Running the real command keeps hooks,
//! credentials and config working as they do in the terminal.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Command;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Branch {
    /// Short name: `main`, or `origin/main` for a remote branch.
    pub name: String,
    pub remote: bool,
    pub current: bool,
    /// For a local branch: `origin/main`, with "ahead 1, behind 2".
    pub upstream: Option<String>,
    pub track: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Change {
    /// Relative to the repository root.
    pub path: String,
    /// One-letter git status: M, A, D, R, C, U (conflict) or ? (untracked).
    pub code: char,
    pub area: Area,
    /// The path before a rename or copy.
    pub old_path: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Area {
    Conflict,
    Staged,
    Unstaged,
    Untracked,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LogLine {
    /// The graph drawn by `git log --graph`, such as `| * ` or `|/ `.
    pub graph: String,
    /// Empty on a line that only continues the graph.
    pub hash: String,
    pub short: String,
    pub refs: Vec<String>,
    pub subject: String,
    pub author: String,
    pub date: String,
}

fn git(root: &Path, args: &[&str]) -> Result<String, String> {
    run(Some(root), args, false)
}

/// In the repository at `root`, or with `None` outside any (in the temp
/// folder, where no repository's configuration applies). A repository's
/// configuration can run commands (`core.fsmonitor`, a diff driver), so Git
/// runs only in trusted projects. `diff_exit`: `git diff --no-index` exits
/// with 1 when the files differ.
fn run(root: Option<&Path>, args: &[&str], diff_exit: bool) -> Result<String, String> {
    let dir = match root {
        Some(root) if !crate::trust::allows_git(root) => {
            return Err("Git is off in restricted mode: trust the project to use it.".into());
        }
        Some(root) => root.to_path_buf(),
        None => std::env::temp_dir(),
    };
    let output = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_OPTIONAL_LOCKS", "0")
        .output()
        .map_err(|err| format!("git: {err}"))?;
    if output.status.success() || (diff_exit && output.status.code() == Some(1)) {
        Ok(String::from_utf8_lossy(&output.stdout).into_owned())
    } else {
        let err = String::from_utf8_lossy(&output.stderr).trim().to_string();
        Err(if err.is_empty() {
            format!("git {} failed", args.join(" "))
        } else {
            err
        })
    }
}

pub fn is_repo(root: &Path) -> bool {
    root.join(".git").exists()
}

pub fn branches(root: &Path) -> Result<Vec<Branch>, String> {
    let out = git(
        root,
        &[
            "for-each-ref",
            "--sort=-committerdate",
            "--format=%(HEAD)%00%(refname)%00%(refname:short)%00%(upstream:short)%00%(upstream:track,nobracket)",
            "refs/heads",
            "refs/remotes",
        ],
    )?;
    let mut branches = parse_branches(&out);
    // A new repository's branch has no commit, so no ref yet; it is still
    // the current branch.
    if !branches.iter().any(|b| b.current)
        && let Ok(name) = git(root, &["symbolic-ref", "--quiet", "--short", "HEAD"])
        && !name.trim().is_empty()
    {
        branches.insert(
            0,
            Branch {
                name: name.trim().to_string(),
                remote: false,
                current: true,
                upstream: None,
                track: String::new(),
            },
        );
    }
    Ok(branches)
}

fn parse_branches(out: &str) -> Vec<Branch> {
    let mut branches = Vec::new();
    for line in out.lines() {
        let fields: Vec<&str> = line.split('\0').collect();
        let [head, full, short, upstream, track] = fields[..] else {
            continue;
        };
        let remote = full.starts_with("refs/remotes/");
        // `origin/HEAD` only points at another remote branch.
        if remote && (full.ends_with("/HEAD") || !short.contains('/')) {
            continue;
        }
        branches.push(Branch {
            name: short.to_string(),
            remote,
            current: head == "*",
            upstream: (!upstream.is_empty()).then(|| upstream.to_string()),
            track: track.to_string(),
        });
    }
    branches
}

/// Switches to a branch. A remote branch gets a local branch that tracks it,
/// or the local one of the same name when there is one.
pub fn switch(root: &Path, branch: &Branch, all: &[Branch]) -> Result<String, String> {
    if !branch.remote {
        return git(root, &["switch", &branch.name])
            .map(|_| format!("Switched to {}", branch.name));
    }
    let local = branch
        .name
        .split_once('/')
        .map_or(branch.name.as_str(), |(_, rest)| rest);
    if all.iter().any(|b| !b.remote && b.name == local) {
        return git(root, &["switch", local]).map(|_| format!("Switched to {local}"));
    }
    git(root, &["switch", "--track", &branch.name])
        .map(|_| format!("Switched to {local}, tracking {}", branch.name))
}

pub fn create_branch(root: &Path, name: &str) -> Result<String, String> {
    git(root, &["switch", "-c", name]).map(|_| format!("Created and switched to {name}"))
}

pub fn fetch(root: &Path) -> Result<String, String> {
    git(root, &["fetch", "--all", "--prune"]).map(|_| "Fetched all remotes".to_string())
}

pub fn status(root: &Path) -> Result<Vec<Change>, String> {
    let out = git(
        root,
        &["status", "--porcelain=v1", "-z", "--untracked-files=all"],
    )?;
    Ok(parse_status(&out))
}

fn parse_status(out: &str) -> Vec<Change> {
    let mut changes = Vec::new();
    let mut fields = out.split('\0');
    while let Some(entry) = fields.next() {
        if entry.len() < 4 {
            continue;
        }
        let mut chars = entry.chars();
        let (x, y) = (chars.next().unwrap_or(' '), chars.next().unwrap_or(' '));
        let path = entry[3..].to_string();
        // A rename or copy is followed by its old path.
        let old_path = if matches!(x, 'R' | 'C') {
            fields.next().map(str::to_string)
        } else {
            None
        };
        let conflict = x == 'U' || y == 'U' || (x == 'A' && y == 'A') || (x == 'D' && y == 'D');
        let change = |path: String, code: char, area: Area| Change {
            path,
            code,
            area,
            old_path: old_path.clone(),
        };
        if conflict {
            changes.push(change(path, 'U', Area::Conflict));
        } else if x == '?' {
            changes.push(change(path, '?', Area::Untracked));
        } else {
            if x != ' ' {
                changes.push(change(path.clone(), x, Area::Staged));
            }
            if y != ' ' {
                changes.push(change(path, y, Area::Unstaged));
            }
        }
    }
    changes.sort_by(|a, b| a.area.cmp(&b.area).then_with(|| a.path.cmp(&b.path)));
    changes
}

const FIELD: char = '\u{1f}';

pub fn log(root: &Path, limit: usize) -> Result<Vec<LogLine>, String> {
    let limit = format!("-n{limit}");
    let out = git(
        root,
        &[
            "log",
            "--graph",
            "--all",
            "--date-order",
            "--color=never",
            "--decorate=short",
            &limit,
            "--format=%x1f%H%x1f%h%x1f%D%x1f%s%x1f%an%x1f%ar",
        ],
    )?;
    Ok(parse_log(&out))
}

fn parse_log(out: &str) -> Vec<LogLine> {
    out.lines()
        .map(|line| match line.split_once(FIELD) {
            None => LogLine {
                graph: line.trim_end().to_string(),
                ..Default::default()
            },
            Some((graph, rest)) => {
                let f: Vec<&str> = rest.split(FIELD).collect();
                let get = |ix: usize| f.get(ix).copied().unwrap_or_default().to_string();
                LogLine {
                    graph: graph.trim_end().to_string(),
                    hash: get(0),
                    short: get(1),
                    refs: get(2)
                        .split(", ")
                        .filter(|r| !r.is_empty())
                        .map(|r| r.trim_start_matches("HEAD -> ").to_string())
                        .filter(|r| r != "HEAD" && !r.ends_with("/HEAD"))
                        .collect(),
                    subject: get(3),
                    author: get(4),
                    date: get(5),
                }
            }
        })
        .collect()
}

/// A commit's header and message.
pub fn commit_message(root: &Path, hash: &str) -> Result<String, String> {
    git(
        root,
        &[
            "show",
            "--no-patch",
            "--no-color",
            "--format=%H%n%an <%ae>%n%ad%n%n%B",
            hash,
        ],
    )
}

/// The files a commit changed, as (status letter, path). A merge is compared
/// with its first parent.
pub fn commit_files(root: &Path, hash: &str) -> Result<Vec<(char, String)>, String> {
    let out = git(
        root,
        &[
            "show",
            "--format=",
            "--name-status",
            "-M",
            "--diff-merges=first-parent",
            "--no-color",
            hash,
        ],
    )?;
    Ok(out
        .lines()
        .filter_map(|line| {
            let mut parts = line.split('\t');
            let code = parts.next()?.chars().next()?;
            // A rename lists the old path, then the new one.
            let path = parts.next_back()?.to_string();
            Some((code, path))
        })
        .collect())
}

/// The patch of a commit, of one file in it when `path` is given.
pub fn commit_patch(root: &Path, hash: &str, path: Option<&str>) -> Result<String, String> {
    let mut args = vec![
        "show",
        "--format=",
        "--patch",
        "-M",
        "--diff-merges=first-parent",
        "--no-color",
        "--no-ext-diff",
        hash,
    ];
    if let Some(path) = path {
        args.extend(["--", path]);
    }
    git(root, &args)
}

/// What changed in a file since the last commit, staged or not. An
/// untracked file shows as all new.
pub fn worktree_patch(root: &Path, path: &str, untracked: bool) -> Result<String, String> {
    if untracked {
        return run(
            Some(root),
            &[
                "diff",
                "--no-index",
                "--no-color",
                "--no-ext-diff",
                "--",
                "/dev/null",
                path,
            ],
            true,
        );
    }
    match git(
        root,
        &[
            "diff",
            "HEAD",
            "--no-color",
            "--no-ext-diff",
            "-M",
            "--",
            path,
        ],
    ) {
        Ok(patch) => Ok(patch),
        // No commit yet: compare with the index.
        Err(_) => git(
            root,
            &[
                "diff",
                "--cached",
                "--no-color",
                "--no-ext-diff",
                "--",
                path,
            ],
        ),
    }
}

/// Whether git does not track the file (a new file not yet added).
pub fn is_untracked(root: &Path, path: &str) -> bool {
    git(root, &["status", "--porcelain=v1", "--", path]).is_ok_and(|out| out.starts_with("??"))
}

/// The patch between two files, which need not be in a repository.
pub fn files_patch(old: &Path, new: &Path) -> Result<String, String> {
    let (old, new) = (old.to_string_lossy(), new.to_string_lossy());
    run(
        None,
        &[
            "diff",
            "--no-index",
            "--no-color",
            "--no-ext-diff",
            "--",
            &old,
            &new,
        ],
        true,
    )
}

/// Commits that touched a file or folder, newest first. A file is followed
/// across renames.
pub fn path_log(
    root: &Path,
    path: &str,
    is_file: bool,
    limit: usize,
) -> Result<Vec<LogLine>, String> {
    let limit = format!("-n{limit}");
    let mut args = vec![
        "log",
        "--color=never",
        "--decorate=short",
        &limit,
        "--format=%x1f%H%x1f%h%x1f%D%x1f%s%x1f%an%x1f%ar",
    ];
    if is_file {
        args.push("--follow");
    }
    args.extend(["--", path]);
    let out = git(root, &args)?;
    Ok(parse_log(&out))
}

/// The top folder of the repository `path` is in.
pub fn toplevel(path: &Path) -> Option<PathBuf> {
    let out = git(path, &["rev-parse", "--show-toplevel"]).ok()?;
    let top = PathBuf::from(out.trim());
    Some(dunce::canonicalize(&top).unwrap_or(top))
}

/// How the project tree colors a file or folder.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum FileState {
    Untracked,
    Modified,
    Renamed,
    Added,
    Deleted,
    Conflict,
}

/// The state of every changed file, by absolute path, and of the folders
/// above them up to `top`: a folder is in conflict when a file in it is,
/// else modified when a file in it changed, else untracked.
pub fn tree_states(top: &Path, changes: &[Change]) -> HashMap<PathBuf, FileState> {
    let mut states: HashMap<PathBuf, FileState> = HashMap::new();
    for change in changes {
        let state = match (change.area, change.code) {
            (Area::Conflict, _) => FileState::Conflict,
            (Area::Untracked, _) => FileState::Untracked,
            (_, 'A') => FileState::Added,
            (_, 'D') => FileState::Deleted,
            (_, 'R' | 'C') => FileState::Renamed,
            _ => FileState::Modified,
        };
        let path = top.join(&change.path);
        // Staged and unstaged entries of one file: modified wins over added.
        let entry = states.entry(path.clone()).or_insert(state);
        if state == FileState::Conflict
            || (*entry == FileState::Added && state == FileState::Modified)
        {
            *entry = state;
        }
        let folder_state = match state {
            FileState::Conflict => FileState::Conflict,
            FileState::Untracked => FileState::Untracked,
            _ => FileState::Modified,
        };
        for dir in path.ancestors().skip(1) {
            if !dir.starts_with(top) || dir == top {
                break;
            }
            // Conflict over modified over untracked.
            let rank = |s: FileState| match s {
                FileState::Conflict => 2,
                FileState::Untracked => 0,
                _ => 1,
            };
            let entry = states.entry(dir.to_path_buf()).or_insert(folder_state);
            if rank(folder_state) > rank(*entry) {
                *entry = folder_state;
            }
        }
    }
    states
}

/// The changes under `rel` (a file, or a folder relative to the repository
/// top, "" for all) that a rollback can undo: not untracked, not in conflict.
pub fn rollback_targets<'a>(changes: &'a [Change], rel: &str) -> Vec<&'a Change> {
    let under = |path: &str| {
        rel.is_empty()
            || path == rel
            || path.starts_with(&format!("{}/", rel.trim_end_matches('/')))
    };
    let mut out: Vec<&Change> = Vec::new();
    for change in changes {
        if matches!(change.area, Area::Untracked | Area::Conflict) {
            continue;
        }
        let hit = under(&change.path) || change.old_path.as_deref().is_some_and(under);
        if hit && !out.iter().any(|c| c.path == change.path) {
            out.push(change);
        }
    }
    out
}

/// The changes whose box is ticked, in the Rollback dialog's list.
pub fn chosen(changes: &[Change], ticked: &[bool]) -> Vec<Change> {
    changes
        .iter()
        .zip(ticked)
        .filter(|(_, ticked)| **ticked)
        .map(|(change, _)| change.clone())
        .collect()
}

/// The file's text in the last commit, as checked out (line ends as LF).
/// None for a file git does not track, or outside a repository.
pub fn head_text(file: &Path) -> Option<String> {
    let name = file.file_name()?.to_str()?;
    let spec = format!("HEAD:./{name}");
    let text = git(file.parent()?, &["cat-file", "--filters", &spec]).ok()?;
    Some(if text.contains('\r') {
        text.replace("\r\n", "\n")
    } else {
        text
    })
}

/// The commit HEAD is at; it changes with a commit, a switch, a pull.
pub fn head_oid(root: &Path) -> Option<String> {
    git(root, &["rev-parse", "--verify", "--quiet", "HEAD"])
        .ok()
        .map(|oid| oid.trim().to_string())
}

/// The paths to stage or unstage for `changes`: with a rename's old name,
/// or its deletion half would stay behind.
pub fn index_paths<'a>(changes: impl IntoIterator<Item = &'a Change>) -> Vec<String> {
    let mut paths = Vec::new();
    for change in changes {
        paths.push(change.path.clone());
        paths.extend(change.old_path.iter().cloned());
    }
    paths.sort();
    paths.dedup();
    paths
}

/// Adds `paths` to the index: their changes, new files and deletions.
pub fn stage(top: &Path, paths: &[String]) -> Result<String, String> {
    for chunk in paths.chunks(200) {
        let mut args = vec!["add", "-A", "--"];
        args.extend(chunk.iter().map(String::as_str));
        git(top, &args)?;
    }
    Ok(String::new())
}

/// Takes `paths` out of the index again; the files keep their changes.
pub fn unstage(top: &Path, paths: &[String]) -> Result<String, String> {
    // Before the first commit there is nothing to restore from: the files
    // leave the index. Only then: for a committed file `rm --cached` would
    // stage its deletion.
    let committed = git(top, &["rev-parse", "--verify", "--quiet", "HEAD"]).is_ok();
    let command: &[&str] = if committed {
        &["restore", "--staged", "--"]
    } else {
        &["rm", "--cached", "--quiet", "--"]
    };
    for chunk in paths.chunks(200) {
        let mut args = command.to_vec();
        args.extend(chunk.iter().map(String::as_str));
        git(top, &args)?;
    }
    Ok(String::new())
}

fn commit_args(message: &str, amend: bool) -> Vec<&str> {
    let mut args = vec!["commit", "-m", message];
    if amend {
        args.push("--amend");
    }
    args
}

/// Commits what is staged; `amend` replaces the last commit instead. Gives
/// git's first line: `[main 1a2b3c4] The message`.
pub fn commit(top: &Path, message: &str, amend: bool) -> Result<String, String> {
    let out = git(top, &commit_args(message, amend))?;
    Ok(out.lines().next().unwrap_or_default().trim().to_string())
}

/// The last commit's message, for Amend.
pub fn last_message(top: &Path) -> Option<String> {
    git(top, &["log", "-1", "--format=%B"])
        .ok()
        .map(|message| message.trim_end().to_string())
        .filter(|message| !message.is_empty())
}

/// How many commits a branch is ahead of its upstream and behind it, from
/// git's "ahead 1, behind 2".
pub fn ahead_behind(track: &str) -> (u32, u32) {
    let (mut ahead, mut behind) = (0, 0);
    for part in track.split(',') {
        match part.trim().split_once(' ') {
            Some(("ahead", n)) => ahead = n.trim().parse().unwrap_or(0),
            Some(("behind", n)) => behind = n.trim().parse().unwrap_or(0),
            _ => {}
        }
    }
    (ahead, behind)
}

/// The command that pushes the current branch: it sets the upstream on the
/// first push. No branch name goes on the command line: names may hold
/// characters the shell reads.
pub fn push_command(current: Option<&Branch>) -> &'static str {
    match current {
        Some(branch) if branch.upstream.is_none() => "git push -u origin HEAD",
        _ => "git push",
    }
}

/// Undoes the uncommitted changes of `targets`, staged or not, so they match
/// the last commit again. Files added since then are unstaged and, with
/// `delete_added`, deleted. Runs in `top`.
pub fn rollback(top: &Path, targets: &[&Change], delete_added: bool) -> Result<String, String> {
    let mut restore: Vec<String> = Vec::new();
    let mut added: Vec<String> = Vec::new();
    for change in targets {
        if change.code == 'A' && change.area == Area::Staged {
            added.push(change.path.clone());
        } else if matches!(change.code, 'R' | 'C') {
            // Back to the old name: restore it, drop the new one.
            restore.extend(change.old_path.iter().cloned());
            added.push(change.path.clone());
        } else {
            restore.push(change.path.clone());
        }
    }
    let mut done = 0;
    for chunk in restore.chunks(200) {
        let mut args = vec!["restore", "--source=HEAD", "--staged", "--worktree", "--"];
        args.extend(chunk.iter().map(String::as_str));
        git(top, &args)?;
        done += chunk.len();
    }
    for chunk in added.chunks(200) {
        let mut args = vec![
            "rm",
            "--quiet",
            if delete_added { "-f" } else { "--cached" },
            "--",
        ];
        args.extend(chunk.iter().map(String::as_str));
        git(top, &args)?;
        done += chunk.len();
    }
    Ok(format!(
        "Rolled back {done} file{}.",
        if done == 1 { "" } else { "s" }
    ))
}

/// Replaces a file or folder with its version on `reference` (a branch, tag
/// or commit), staged, like `git checkout <ref> -- <path>`.
pub fn checkout_path(top: &Path, reference: &str, rel: &str) -> Result<String, String> {
    let rel = if rel.is_empty() { "." } else { rel };
    git(top, &["checkout", reference, "--", rel])?;
    Ok(format!("{rel} is now as on {reference}."))
}

/// One line of `git blame`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct BlameLine {
    /// All zeros for a line not committed yet.
    pub hash: String,
    pub author: String,
    /// Author time, seconds since 1970.
    pub time: i64,
    pub summary: String,
    pub text: String,
}

impl BlameLine {
    pub fn committed(&self) -> bool {
        !self.hash.bytes().all(|b| b == b'0')
    }
}

/// Who last changed each line of a file, as it is on disk now.
pub fn blame(top: &Path, rel: &str) -> Result<Vec<BlameLine>, String> {
    let out = git(top, &["blame", "--porcelain", "--", rel])?;
    Ok(parse_blame(&out))
}

fn parse_blame(out: &str) -> Vec<BlameLine> {
    let mut commits: HashMap<String, BlameLine> = HashMap::new();
    let mut lines = Vec::new();
    let mut current: Option<String> = None;
    for line in out.lines() {
        if let Some(text) = line.strip_prefix('\t') {
            if let Some(hash) = current.take() {
                let mut entry = commits.get(&hash).cloned().unwrap_or_default();
                entry.hash = hash;
                entry.text = text.to_string();
                lines.push(entry);
            }
            continue;
        }
        let Some(hash) = current.clone() else {
            // A header: "<hash> <original line> <final line> [<count>]".
            if let Some(hash) = line
                .split(' ')
                .next()
                .filter(|h| h.len() >= 40 && h.bytes().all(|b| b.is_ascii_hexdigit()))
            {
                current = Some(hash.to_string());
            }
            continue;
        };
        let info = commits.entry(hash).or_default();
        if let Some(author) = line.strip_prefix("author ") {
            info.author = author.to_string();
        } else if let Some(time) = line.strip_prefix("author-time ") {
            info.time = time.trim().parse().unwrap_or(0);
        } else if let Some(summary) = line.strip_prefix("summary ") {
            info.summary = summary.to_string();
        }
    }
    lines
}

/// "3 days ago", for a time in seconds since 1970.
pub fn ago(time: i64) -> String {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64);
    let secs = (now - time).max(0);
    let (n, unit) = match secs {
        s if s < 60 => return "just now".into(),
        s if s < 3600 => (s / 60, "minute"),
        s if s < 86_400 => (s / 3600, "hour"),
        s if s < 86_400 * 14 => (s / 86_400, "day"),
        s if s < 86_400 * 60 => (s / (86_400 * 7), "week"),
        s if s < 86_400 * 365 => (s / (86_400 * 30), "month"),
        s => (s / (86_400 * 365), "year"),
    };
    format!("{n} {unit}{} ago", if n == 1 { "" } else { "s" })
}

/// "2026-12-07", for a time in seconds since 1970 (UTC).
pub fn date(time: i64) -> String {
    // Days to civil date (Howard Hinnant's algorithm).
    let days = time.div_euclid(86_400);
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!("{y:04}-{m:02}-{d:02}")
}

#[cfg(test)]
mod tests {
    #[test]
    fn reads_a_files_committed_text() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        if head_oid(root).is_none() {
            return; // Not a git checkout (a source tarball).
        }
        let text = head_text(&root.join("Cargo.toml")).expect("Cargo.toml is committed");
        assert!(text.contains("[package]"));
        assert!(!text.contains('\r'));
        assert_eq!(head_text(&root.join("no-such-file.txt")), None);
    }

    #[test]
    fn counts_commits_ahead_and_behind() {
        assert_eq!(ahead_behind("ahead 1"), (1, 0));
        assert_eq!(ahead_behind("behind 7"), (0, 7));
        assert_eq!(ahead_behind("ahead 1, behind 2"), (1, 2));
        assert_eq!(ahead_behind("gone"), (0, 0));
        assert_eq!(ahead_behind(""), (0, 0));
        assert_eq!(ahead_behind("ahead x"), (0, 0));
    }

    #[test]
    fn a_first_push_sets_the_upstream() {
        let branch = |upstream: Option<&str>| Branch {
            name: "feature".into(),
            remote: false,
            current: true,
            upstream: upstream.map(String::from),
            track: String::new(),
        };
        assert_eq!(push_command(Some(&branch(None))), "git push -u origin HEAD");
        assert_eq!(
            push_command(Some(&branch(Some("origin/feature")))),
            "git push"
        );
        assert_eq!(push_command(None), "git push");
    }

    #[test]
    fn a_rename_is_staged_with_its_old_name() {
        let change = |path: &str, old: Option<&str>| Change {
            path: path.into(),
            code: if old.is_some() { 'R' } else { 'M' },
            area: Area::Staged,
            old_path: old.map(String::from),
        };
        let changes = [
            change("src/new.rs", Some("src/old.rs")),
            change("a.rs", None),
        ];
        assert_eq!(index_paths(&changes), ["a.rs", "src/new.rs", "src/old.rs"]);
        assert_eq!(commit_args("Fix it", false), ["commit", "-m", "Fix it"]);
        assert_eq!(
            commit_args("Fix it", true),
            ["commit", "-m", "Fix it", "--amend"]
        );
    }

    #[test]
    fn git_runs_only_in_trusted_projects() {
        let dir = std::env::temp_dir().join(format!("devixar-untrusted-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let err = git(&dir, &["init", "--quiet"]).unwrap_err();
        assert!(err.contains("restricted mode"), "{err}");
        assert!(!dir.join(".git").exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn stages_commits_and_unstages_in_a_repository() {
        let dir = std::env::temp_dir().join(format!("devixar-commit-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        crate::trust::trust_here(&dir);
        let run = |args: &[&str]| git(&dir, args);
        run(&["init", "--quiet"]).unwrap();
        run(&["config", "user.name", "Test"]).unwrap();
        run(&["config", "user.email", "test@example.invalid"]).unwrap();
        run(&["config", "commit.gpgsign", "false"]).unwrap();
        std::fs::write(dir.join("a.txt"), "one\n").unwrap();
        // Before the first commit, unstaging falls back to `rm --cached`.
        stage(&dir, &["a.txt".into()]).unwrap();
        unstage(&dir, &["a.txt".into()]).unwrap();
        assert_eq!(status(&dir).unwrap()[0].area, Area::Untracked);
        stage(&dir, &["a.txt".into()]).unwrap();
        let first = commit(&dir, "First", false).unwrap();
        assert!(first.contains("First"), "{first}");
        std::fs::write(dir.join("a.txt"), "two\n").unwrap();
        stage(&dir, &["a.txt".into()]).unwrap();
        assert_eq!(status(&dir).unwrap()[0].area, Area::Staged);
        unstage(&dir, &["a.txt".into()]).unwrap();
        assert_eq!(status(&dir).unwrap()[0].area, Area::Unstaged);
        commit(&dir, "Second message", true).unwrap();
        assert_eq!(last_message(&dir).as_deref(), Some("Second message"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    use super::*;

    #[test]
    fn parses_blame() {
        let out = "1111111111111111111111111111111111111111 1 1 2\nauthor Ana\nauthor-time 1700000000\nsummary First\nfilename a.rs\n\tfn main() {\n\
                   1111111111111111111111111111111111111111 2 2\n\t}\n\
                   0000000000000000000000000000000000000000 3 3 1\nauthor Not Committed Yet\nauthor-time 1800000000\nsummary Version of a.rs from a.rs\nfilename a.rs\n\t// new\n";
        let lines = parse_blame(out);
        assert_eq!(lines.len(), 3);
        assert_eq!(lines[1].author, "Ana");
        assert_eq!(lines[1].summary, "First");
        assert_eq!(lines[1].text, "}");
        assert!(lines[0].committed() && !lines[2].committed());
        assert_eq!(date(1_700_000_000), "2023-11-14");
    }

    #[test]
    fn tree_states_color_folders() {
        let top = Path::new("/repo");
        let changes = parse_status(
            "?? src/new.rs\0 M src/lib.rs\0A  docs/a.md\0UU web/x.php\0?? web/y.php\0",
        );
        let states = tree_states(top, &changes);
        assert_eq!(states[Path::new("/repo/src/new.rs")], FileState::Untracked);
        assert_eq!(states[Path::new("/repo/src/lib.rs")], FileState::Modified);
        assert_eq!(states[Path::new("/repo/src")], FileState::Modified);
        assert_eq!(states[Path::new("/repo/docs/a.md")], FileState::Added);
        assert_eq!(states[Path::new("/repo/docs")], FileState::Modified);
        assert_eq!(states[Path::new("/repo/web")], FileState::Conflict);
        assert!(!states.contains_key(Path::new("/repo")));
        let untracked_only = tree_states(top, &parse_status("?? notes/a.txt\0"));
        assert_eq!(
            untracked_only[Path::new("/repo/notes")],
            FileState::Untracked
        );
    }

    #[test]
    fn the_ticked_changes_are_rolled_back() {
        let change = |path: &str| Change {
            path: path.into(),
            code: 'M',
            area: Area::Unstaged,
            old_path: None,
        };
        let all = [change("a.php"), change("src/b.php"), change("c.md")];
        let paths = |ticked: &[bool]| -> Vec<String> {
            chosen(&all, ticked).into_iter().map(|c| c.path).collect()
        };
        assert_eq!(paths(&[true, true, true]), ["a.php", "src/b.php", "c.md"]);
        assert_eq!(paths(&[true, false, true]), ["a.php", "c.md"]);
        assert!(paths(&[false, false, false]).is_empty());
    }

    #[test]
    fn rollback_targets_under_a_folder() {
        let changes =
            parse_status(" M src/a.rs\0?? src/b.rs\0R  src/new.rs\0old/name.rs\0 M other.rs\0");
        let names = |rel: &str| {
            rollback_targets(&changes, rel)
                .iter()
                .map(|c| c.path.clone())
                .collect::<Vec<_>>()
        };
        assert_eq!(names("src"), ["src/new.rs", "src/a.rs"]);
        assert_eq!(names("old"), ["src/new.rs"]);
        assert_eq!(names("other.rs"), ["other.rs"]);
        assert_eq!(names("").len(), 3);
    }

    #[test]
    fn parses_branches() {
        let out = "*\0refs/heads/main\0main\0origin/main\0ahead 1\n \
                   \0refs/heads/feature\0feature\0\0\n \
                   \0refs/remotes/origin/HEAD\0origin\0\0\n \
                   \0refs/remotes/origin/main\0origin/main\0\0\n";
        let branches = parse_branches(out);
        assert_eq!(branches.len(), 3);
        assert!(branches[0].current && !branches[0].remote);
        assert_eq!(branches[0].upstream.as_deref(), Some("origin/main"));
        assert_eq!(branches[0].track, "ahead 1");
        assert_eq!(branches[1].name, "feature");
        assert!(branches[2].remote && branches[2].name == "origin/main");
    }

    #[test]
    fn parses_status() {
        let out =
            "M  src/a.rs\0 M src/b.rs\0MM src/c.rs\0R  new.rs\0old.rs\0?? notes.md\0UU merge.rs\0";
        let changes = parse_status(out);
        let short: Vec<(Area, char, &str)> = changes
            .iter()
            .map(|c| (c.area, c.code, c.path.as_str()))
            .collect();
        assert_eq!(
            short,
            vec![
                (Area::Conflict, 'U', "merge.rs"),
                (Area::Staged, 'R', "new.rs"),
                (Area::Staged, 'M', "src/a.rs"),
                (Area::Staged, 'M', "src/c.rs"),
                (Area::Unstaged, 'M', "src/b.rs"),
                (Area::Unstaged, 'M', "src/c.rs"),
                (Area::Untracked, '?', "notes.md"),
            ]
        );
    }

    #[test]
    fn parses_log_graph() {
        let out = "* \u{1f}aaaa\u{1f}aa\u{1f}HEAD -> main, origin/main, origin/HEAD, tag: v1\u{1f}Fix it\u{1f}Ann\u{1f}2 days ago\n\
                   |\\  \n\
                   | * \u{1f}bbbb\u{1f}bb\u{1f}\u{1f}Add x\u{1f}Bo\u{1f}3 days ago\n";
        let lines = parse_log(out);
        assert_eq!(lines.len(), 3);
        assert_eq!(lines[0].graph, "*");
        assert_eq!(lines[0].refs, vec!["main", "origin/main", "tag: v1"]);
        assert_eq!(lines[1].hash, "");
        assert_eq!(lines[1].graph, "|\\");
        assert_eq!(lines[2].graph, "| *");
        assert_eq!(lines[2].subject, "Add x");
    }

    #[test]
    fn reads_this_repository() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        if !is_repo(root) {
            return;
        }
        crate::trust::trust_here(root);
        let branches = branches(root).unwrap();
        // No branch is current with a commit checked out by itself, as CI
        // does for a pull request.
        let on_branch = git(root, &["symbolic-ref", "--quiet", "HEAD"]).is_ok();
        assert_eq!(branches.iter().any(|b| b.current), on_branch);
        // Before the first commit there is no log.
        if git(root, &["rev-parse", "--verify", "--quiet", "HEAD"]).is_ok() {
            assert!(!log(root, 5).unwrap().is_empty());
        }
        status(root).unwrap();
    }
}
