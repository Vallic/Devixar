//! Devixar Agent's saved conversations, so they can be resumed: in the
//! Agent tool window (`session/list`, `session/load`), with
//! `devixar --chat NAME --resume ID` or `--continue`, and from the Agent
//! Sessions tool window.
//!
//! They are kept in Devixar's data folder, not in the project, a folder per
//! project: `~/.local/share/devixar/agent-sessions/<project>/<id>.jsonl`,
//! where `<project>` is the project's path with every character other than
//! a letter or digit as `-`, and a short hash of it. The first line is the
//! [`Header`]; each further line one message of the conversation, as the
//! model was sent it (the system prompt left out: it is made anew).

use std::io::{BufRead as _, BufReader, Write as _};
use std::path::{Path, PathBuf};

use anyhow::{Context as _, Result, anyhow};
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// The most sessions listed for a project.
const LIST_MAX: usize = 200;

/// What a saved conversation is: the first line of its file.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Header {
    pub version: u32,
    pub id: String,
    /// The project folder.
    pub root: PathBuf,
    /// The AI provider of settings.toml it was with.
    pub provider: String,
    pub model: String,
    pub mode: String,
    /// The first prompt, on one line.
    pub title: String,
    /// Seconds since 1970.
    pub created: u64,
    pub updated: u64,
}

/// Where they are kept.
pub fn dir() -> PathBuf {
    crate::settings::data_dir().join("agent-sessions")
}

/// The folder of the project in `root`, under `base`.
pub fn project_dir(base: &Path, root: &Path) -> PathBuf {
    let path = root.to_string_lossy();
    let mut name: String = path
        .chars()
        .map(|c| if c.is_alphanumeric() { c } else { '-' })
        .collect();
    if name.chars().count() > 80 {
        name = name.chars().skip(name.chars().count() - 80).collect();
    }
    // FNV-1a, so paths that dash alike stay apart.
    let hash = path.bytes().fold(0xcbf2_9ce4_8422_2325u64, |h, b| {
        (h ^ b as u64).wrapping_mul(0x0100_0000_01b3)
    });
    base.join(format!("{name}-{:08x}", hash as u32))
}

/// A new session's id: when it began (UTC), and four random bytes.
pub fn new_id() -> String {
    let mut random = [0u8; 4];
    _ = getrandom::fill(&mut random);
    let (date, time) = utc(now());
    format!(
        "{}-{}-{}",
        date.replace('-', ""),
        time.replace(':', ""),
        random
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect::<String>()
    )
}

/// An id as [`new_id`] makes them: nothing that leaves the folder.
fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 64
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

fn file(base: &Path, root: &Path, id: &str) -> Result<PathBuf> {
    if !valid_id(id) {
        return Err(anyhow!("no saved conversation {id:?}"));
    }
    Ok(project_dir(base, root).join(format!("{id}.jsonl")))
}

/// Writes the conversation, replacing what was saved of it.
pub fn save(base: &Path, header: &Header, messages: &[Value]) -> Result<()> {
    let path = file(base, &header.root, &header.id)?;
    let folder = path.parent().expect("a project folder");
    std::fs::create_dir_all(folder).with_context(|| format!("creating {}", folder.display()))?;
    let mut text = serde_json::to_string(header)?;
    text.push('\n');
    for message in messages {
        text.push_str(&serde_json::to_string(message)?);
        text.push('\n');
    }
    // Written beside it, then moved over it: never half a file.
    let partial = path.with_extension("jsonl.part");
    let mut out = std::fs::File::create(&partial)
        .with_context(|| format!("writing {}", partial.display()))?;
    out.write_all(text.as_bytes())?;
    out.sync_all()?;
    std::fs::rename(&partial, &path).with_context(|| format!("writing {}", path.display()))?;
    Ok(())
}

/// The conversation `id` of the project in `root`.
pub fn load(base: &Path, root: &Path, id: &str) -> Result<(Header, Vec<Value>)> {
    let path = file(base, root, id)?;
    let text = std::fs::read_to_string(&path)
        .map_err(|_| anyhow!("no saved conversation {id} for {}", root.display()))?;
    let mut lines = text.lines();
    let header: Header = serde_json::from_str(lines.next().unwrap_or_default())
        .with_context(|| format!("reading {}", path.display()))?;
    let messages = lines
        .filter(|l| !l.trim().is_empty())
        .filter_map(|l| serde_json::from_str(l).ok())
        .collect();
    Ok((header, messages))
}

/// The project's saved conversations, newest first: their headers only.
pub fn list(base: &Path, root: &Path) -> Vec<Header> {
    let Ok(entries) = std::fs::read_dir(project_dir(base, root)) else {
        return Vec::new();
    };
    let mut found: Vec<Header> = entries
        .flatten()
        .filter(|e| e.path().extension().is_some_and(|x| x == "jsonl"))
        .filter_map(|e| {
            let mut line = String::new();
            BufReader::new(std::fs::File::open(e.path()).ok()?)
                .read_line(&mut line)
                .ok()?;
            serde_json::from_str::<Header>(&line).ok()
        })
        .filter(|h| h.root == root)
        .collect();
    found.sort_by_key(|h| std::cmp::Reverse(h.updated));
    found.truncate(LIST_MAX);
    found
}

/// A conversation's title, from its first prompt: its first line of text,
/// files attached to it left out.
pub fn title_of(prompt: &str) -> String {
    let text = prompt.split("\n\n<file uri=").next().unwrap_or(prompt);
    let line = text
        .lines()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .unwrap_or("");
    let mut title: String = line.chars().take(100).collect();
    if line.chars().count() > 100 {
        title.push('…');
    }
    title
}

/// Seconds since 1970, now.
pub fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// The time as ISO 8601 in UTC, as ACP's `updatedAt` wants it.
pub fn iso8601(secs: u64) -> String {
    let (date, time) = utc(secs);
    format!("{date}T{time}Z")
}

/// Seconds since 1970 of an ISO 8601 time in UTC (`2026-12-16T01:01:01Z`,
/// fractions and offsets other than Z not taken).
pub fn parse_iso8601(text: &str) -> Option<u64> {
    let number = |range: std::ops::Range<usize>| text.get(range)?.parse::<i64>().ok();
    let (year, month, day) = (number(0..4)?, number(5..7)?, number(8..10)?);
    let (hour, minute, second) = (number(11..13)?, number(14..16)?, number(17..19)?);
    if !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return None;
    }
    // Howard Hinnant's days-from-civil.
    let y = if month <= 2 { year - 1 } else { year };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (month + 9) % 12;
    let doy = (153 * mp + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    u64::try_from(days * 86_400 + hour * 3600 + minute * 60 + second).ok()
}

/// `YYYY-MM-DD` and `HH:MM:SS` in UTC.
fn utc(secs: u64) -> (String, String) {
    let days = (secs / 86_400) as i64;
    let rest = secs % 86_400;
    // Howard Hinnant's days-to-civil.
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    (
        format!("{year:04}-{month:02}-{day:02}"),
        format!("{:02}:{:02}:{:02}", rest / 3600, rest / 60 % 60, rest % 60),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn times_are_utc() {
        assert_eq!(iso8601(0), "1970-01-01T00:00:00Z");
        assert_eq!(iso8601(1_797_379_200 + 3_661), "2026-12-16T01:01:01Z");
        assert_eq!(iso8601(951_782_400), "2000-02-29T00:00:00Z");
        for secs in [0, 951_782_400, 1_797_379_200 + 3_661] {
            assert_eq!(parse_iso8601(&iso8601(secs)), Some(secs));
        }
        assert_eq!(
            parse_iso8601("2026-12-16T01:01:01.250Z"),
            Some(1_797_379_200 + 3_661)
        );
        assert_eq!(parse_iso8601("yesterday"), None);
        let id = new_id();
        assert!(valid_id(&id), "{id}");
        assert_eq!(id.len(), "20261216-010101-a1b2c3d4".len());
    }

    #[test]
    fn titles_are_the_first_line() {
        assert_eq!(title_of("\n  Fix the build\nplease"), "Fix the build");
        assert_eq!(
            title_of("Explain\n\n<file uri=\"file:///a\">\nsecret\n</file>\n"),
            "Explain"
        );
        assert!(title_of(&"x".repeat(150)).ends_with('…'));
    }

    #[test]
    fn projects_keep_their_own_sessions() {
        let base = std::env::temp_dir().join(format!("devixar-store-{}", std::process::id()));
        _ = std::fs::remove_dir_all(&base);
        let a = Path::new("/work/a-b");
        let b = Path::new("/work/a_b");
        assert_ne!(project_dir(&base, a), project_dir(&base, b));
        let header = |id: &str, root: &Path, updated| Header {
            version: 1,
            id: id.into(),
            root: root.into(),
            provider: "Local".into(),
            title: format!("about {id}"),
            updated,
            ..Default::default()
        };
        let messages = vec![
            json!({"role": "user", "content": "hi"}),
            json!({"role": "assistant", "content": "hello\nthere"}),
        ];
        save(&base, &header("one", a, 1), &messages).unwrap();
        save(&base, &header("two", a, 2), &messages[..1]).unwrap();
        save(&base, &header("three", b, 3), &messages).unwrap();
        let listed: Vec<String> = list(&base, a).into_iter().map(|h| h.id).collect();
        assert_eq!(listed, ["two", "one"]);
        let (h, m) = load(&base, a, "one").unwrap();
        assert_eq!(h, header("one", a, 1));
        assert_eq!(m, messages);
        // Saving again replaces it.
        save(&base, &header("one", a, 5), &messages[..1]).unwrap();
        assert_eq!(load(&base, a, "one").unwrap().1.len(), 1);
        assert_eq!(list(&base, a)[0].id, "one");
        assert!(load(&base, a, "../three").is_err());
        assert!(load(&base, a, "three").is_err(), "another project's");
        _ = std::fs::remove_dir_all(&base);
    }
}
