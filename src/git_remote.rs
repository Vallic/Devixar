//! Links to a repository's pages on GitHub, GitLab or Gitea (Forgejo,
//! Codeberg): the repository, a branch, a commit, a file at some lines,
//! and a new pull or merge request. The address comes from the remote's
//! URL; the host's kind from its name, or from settings.toml's
//! `[git_hosts]` for a server whose name does not say it.

use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Host {
    GitHub,
    GitLab,
    Gitea,
}

impl Host {
    pub fn name(self) -> &'static str {
        match self {
            Host::GitHub => "GitHub",
            Host::GitLab => "GitLab",
            Host::Gitea => "Gitea",
        }
    }

    /// What the host calls a change asked to be merged.
    pub fn request_name(self) -> &'static str {
        match self {
            Host::GitLab => "Merge Request",
            Host::GitHub | Host::Gitea => "Pull Request",
        }
    }

    fn parse(kind: &str) -> Option<Host> {
        match kind.trim().to_ascii_lowercase().as_str() {
            "github" => Some(Host::GitHub),
            "gitlab" => Some(Host::GitLab),
            "gitea" | "forgejo" | "codeberg" => Some(Host::Gitea),
            _ => None,
        }
    }

    /// Known by its name: github.com, gitlab.example.com, codeberg.org.
    fn guess(host: &str) -> Option<Host> {
        let host = host.to_ascii_lowercase();
        if host.contains("github") {
            Some(Host::GitHub)
        } else if host.contains("gitlab") {
            Some(Host::GitLab)
        } else if ["gitea", "forgejo", "codeberg"]
            .iter()
            .any(|name| host.contains(name))
        {
            Some(Host::Gitea)
        } else {
            None
        }
    }
}

/// A repository's web pages.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Remote {
    pub host: Host,
    /// `https://github.com/owner/repo`, without a trailing slash.
    pub web: String,
}

impl Remote {
    /// From a remote's URL: `git@host:owner/repo.git`,
    /// `ssh://git@host:2222/owner/repo.git` or `https://host/owner/repo`.
    /// `hosts`: settings.toml's `[git_hosts]`, host name = "github",
    /// "gitlab" or "gitea", optionally followed by the web address when it
    /// is not the same host (an SSH alias, another port):
    /// `"git.example.com" = "gitlab https://gitlab.example.com"`.
    pub fn parse(url: &str, hosts: &BTreeMap<String, String>) -> Option<Remote> {
        let (scheme, host, path) = split_url(url.trim())?;
        let path = path.trim_matches('/');
        let path = path
            .strip_suffix(".git")
            .unwrap_or(path)
            .trim_end_matches('/');
        if path.is_empty() || host.is_empty() {
            return None;
        }
        let configured = hosts
            .iter()
            .find(|(name, _)| name.eq_ignore_ascii_case(host))
            .map(|(_, value)| value.as_str());
        let (kind, base) = match configured {
            Some(value) => {
                let mut words = value.split_whitespace();
                let kind = Host::parse(words.next().unwrap_or_default())?;
                let base = words.next().map(|b| b.trim_end_matches('/').to_string());
                (kind, base)
            }
            None => (Host::guess(host)?, None),
        };
        let base = base.unwrap_or_else(|| format!("{scheme}://{host}"));
        Some(Remote {
            host: kind,
            web: format!("{base}/{path}"),
        })
    }

    pub fn repository(&self) -> String {
        self.web.clone()
    }

    pub fn branch(&self, branch: &str) -> String {
        let branch = encode_path(branch);
        match self.host {
            Host::GitHub => format!("{}/tree/{branch}", self.web),
            Host::GitLab => format!("{}/-/tree/{branch}", self.web),
            Host::Gitea => format!("{}/src/branch/{branch}", self.web),
        }
    }

    pub fn commit(&self, hash: &str) -> String {
        match self.host {
            Host::GitHub | Host::Gitea => format!("{}/commit/{hash}", self.web),
            Host::GitLab => format!("{}/-/commit/{hash}", self.web),
        }
    }

    /// A file or folder (`path` relative to the repository's top, empty
    /// for the top) at `rev`, a branch name or a commit; with `lines`, the
    /// first and last line (1-based) marked.
    pub fn file(&self, rev: &Rev, path: &str, lines: Option<(usize, usize)>) -> String {
        let path = encode_path(path);
        let mut url = match (self.host, rev) {
            (Host::GitHub, Rev::Branch(b)) | (Host::GitHub, Rev::Commit(b)) => {
                format!("{}/blob/{}/{path}", self.web, encode_path(b))
            }
            (Host::GitLab, Rev::Branch(b)) | (Host::GitLab, Rev::Commit(b)) => {
                format!("{}/-/blob/{}/{path}", self.web, encode_path(b))
            }
            (Host::Gitea, Rev::Branch(b)) => {
                format!("{}/src/branch/{}/{path}", self.web, encode_path(b))
            }
            (Host::Gitea, Rev::Commit(c)) => format!("{}/src/commit/{c}/{path}", self.web),
        };
        if path.is_empty() {
            url.pop();
        }
        if let Some((first, last)) = lines {
            url.push_str(&match (self.host, first == last) {
                (_, true) => format!("#L{first}"),
                (Host::GitLab, false) => format!("#L{first}-{last}"),
                (_, false) => format!("#L{first}-L{last}"),
            });
        }
        url
    }

    /// The page that starts a pull (merge) request of `branch` into `base`.
    pub fn new_request(&self, branch: &str, base: &str) -> String {
        match self.host {
            Host::GitHub => format!(
                "{}/compare/{}...{}?expand=1",
                self.web,
                encode_path(base),
                encode_path(branch)
            ),
            Host::GitLab => format!(
                "{}/-/merge_requests/new?merge_request%5Bsource_branch%5D={}&merge_request%5Btarget_branch%5D={}",
                self.web,
                encode_query(branch),
                encode_query(base)
            ),
            Host::Gitea => format!(
                "{}/compare/{}...{}",
                self.web,
                encode_path(base),
                encode_path(branch)
            ),
        }
    }
}

/// What a file link points at.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Rev {
    Branch(String),
    Commit(String),
}

/// Scheme, host and path of a remote URL; a user name, a password (a
/// token in an https URL) and a port are left out.
fn split_url(url: &str) -> Option<(&'static str, &str, &str)> {
    if let Some((scheme, rest)) = url.split_once("://") {
        let (authority, path) = rest.split_once('/').unwrap_or((rest, ""));
        let host = authority.rsplit('@').next().unwrap_or(authority);
        let host = strip_port(host);
        let scheme = match scheme.to_ascii_lowercase().as_str() {
            "http" => "http",
            "https" | "ssh" | "git" | "git+ssh" | "ssh+git" => "https",
            _ => return None,
        };
        return Some((scheme, host, path));
    }
    // scp-like: [user@]host:path. A Windows path (C:\repo) is not one.
    let (authority, path) = url.split_once(':')?;
    if authority.len() < 2 || authority.contains('/') || authority.contains('\\') {
        return None;
    }
    let host = authority.rsplit('@').next().unwrap_or(authority);
    Some(("https", host, path))
}

fn strip_port(host: &str) -> &str {
    match host.rsplit_once(':') {
        Some((name, port)) if port.chars().all(|c| c.is_ascii_digit()) => name,
        _ => host,
    }
}

/// Percent-encodes what a URL path cannot carry as it is; `/` stays.
fn encode_path(text: &str) -> String {
    encode(text, |b| b == b'/')
}

fn encode_query(text: &str) -> String {
    encode(text, |_| false)
}

fn encode(text: &str, keep: impl Fn(u8) -> bool) -> String {
    let mut out = String::with_capacity(text.len());
    for b in text.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~') || keep(b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(url: &str) -> Option<Remote> {
        Remote::parse(url, &BTreeMap::new())
    }

    #[test]
    fn remote_urls_give_the_web_address() {
        let gh = Remote {
            host: Host::GitHub,
            web: "https://github.com/owner/repo".into(),
        };
        for url in [
            "git@github.com:owner/repo.git",
            "git@github.com:owner/repo",
            "https://github.com/owner/repo.git",
            "https://github.com/owner/repo/",
            "https://user:token@github.com/owner/repo.git",
            "ssh://git@github.com/owner/repo.git",
            "ssh://git@github.com:22/owner/repo.git",
        ] {
            assert_eq!(parse(url), Some(gh.clone()), "{url}");
        }
        let gl = parse("git@gitlab.example.com:group/sub/repo.git").unwrap();
        assert_eq!(gl.host, Host::GitLab);
        assert_eq!(gl.web, "https://gitlab.example.com/group/sub/repo");
        let cb = parse("https://codeberg.org/owner/repo.git").unwrap();
        assert_eq!(cb.host, Host::Gitea);
        let local = parse("http://gitea.lan:3000/owner/repo.git").unwrap();
        assert_eq!(local.web, "http://gitea.lan/owner/repo");
    }

    #[test]
    fn unknown_hosts_and_paths_give_nothing() {
        assert_eq!(parse("git@git.example.com:owner/repo.git"), None);
        assert_eq!(parse("/srv/git/repo.git"), None);
        assert_eq!(parse("C:\\repos\\repo"), None);
        assert_eq!(parse("file:///srv/git/repo.git"), None);
        assert_eq!(parse("https://github.com/"), None);
    }

    #[test]
    fn settings_name_a_hosts_kind_and_address() {
        let mut hosts = BTreeMap::new();
        hosts.insert("git.example.com".to_string(), "gitlab".to_string());
        hosts.insert(
            "github-work".to_string(),
            "github https://github.com/".to_string(),
        );
        let r = Remote::parse("git@git.example.com:team/app.git", &hosts).unwrap();
        assert_eq!(r.host, Host::GitLab);
        assert_eq!(r.web, "https://git.example.com/team/app");
        let r = Remote::parse("git@github-work:team/app.git", &hosts).unwrap();
        assert_eq!(r.web, "https://github.com/team/app");
        hosts.insert("bad.example.com".to_string(), "svn".to_string());
        assert_eq!(
            Remote::parse("git@bad.example.com:team/app.git", &hosts),
            None
        );
    }

    #[test]
    fn links_per_host() {
        let make = |host| Remote {
            host,
            web: "https://h/o/r".into(),
        };
        let (gh, gl, gt) = (make(Host::GitHub), make(Host::GitLab), make(Host::Gitea));
        let branch = Rev::Branch("feature/x".into());
        let commit = Rev::Commit("abc123".into());
        assert_eq!(
            gh.file(&branch, "src/a b.rs", Some((3, 7))),
            "https://h/o/r/blob/feature/x/src/a%20b.rs#L3-L7"
        );
        assert_eq!(
            gl.file(&branch, "src/a.rs", Some((3, 7))),
            "https://h/o/r/-/blob/feature/x/src/a.rs#L3-7"
        );
        assert_eq!(
            gt.file(&branch, "src/a.rs", Some((3, 3))),
            "https://h/o/r/src/branch/feature/x/src/a.rs#L3"
        );
        assert_eq!(
            gt.file(&commit, "src/a.rs", None),
            "https://h/o/r/src/commit/abc123/src/a.rs"
        );
        assert_eq!(gh.file(&branch, "", None), "https://h/o/r/blob/feature/x");
        assert_eq!(gh.branch("main"), "https://h/o/r/tree/main");
        assert_eq!(gl.branch("main"), "https://h/o/r/-/tree/main");
        assert_eq!(gt.branch("main"), "https://h/o/r/src/branch/main");
        assert_eq!(gh.commit("abc"), "https://h/o/r/commit/abc");
        assert_eq!(gl.commit("abc"), "https://h/o/r/-/commit/abc");
        assert_eq!(
            gh.new_request("feature/x", "main"),
            "https://h/o/r/compare/main...feature/x?expand=1"
        );
        assert_eq!(
            gl.new_request("feature/x", "main"),
            "https://h/o/r/-/merge_requests/new?merge_request%5Bsource_branch%5D=feature%2Fx&merge_request%5Btarget_branch%5D=main"
        );
        assert_eq!(
            gt.new_request("feature/x", "main"),
            "https://h/o/r/compare/main...feature/x"
        );
    }
}
