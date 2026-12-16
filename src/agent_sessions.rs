//! The Agent Sessions tool window: past sessions of the coding agents in
//! this project, newest first, read from where each agent keeps them.
//! Clicking one resumes it in a terminal tab.
//!
//! - Claude Code: `~/.claude/projects/<project path, dashed>/<id>.jsonl`
//! - Codex: `~/.codex/sessions/YYYY/MM/DD/rollout-*.jsonl`, titles in
//!   `~/.codex/session_index.jsonl`
//! - Gemini CLI: `~/.gemini/tmp/<project>/chats/session-*.json`, the project
//!   named in `.project_root`
//! - Kimi Code: `~/.kimi-code/sessions/*/session_*/state.json`
//! - Devixar Agent: `~/.local/share/devixar/agent-sessions/<project>/*.jsonl`
//!   ([`crate::builtin_agent::store`]), resumed with `devixar --chat
//!   PROVIDER --resume ID`

use std::collections::HashMap;
use std::io::{BufRead as _, BufReader, Read as _, Seek as _, SeekFrom};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::{ActiveTheme as _, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use serde_json::Value;

/// How much of a session file's start and end is read for its title.
const HEAD: u64 = 256 * 1024;
const TAIL: u64 = 256 * 1024;
const MAX_SESSIONS: usize = 200;

#[derive(Clone, Debug)]
pub struct Session {
    pub agent: &'static str,
    pub title: String,
    pub updated: SystemTime,
    /// Resumes it, run in the project folder.
    pub command: String,
}

/// Every agent's sessions for `root`, newest first.
pub fn sessions(root: &Path) -> Vec<Session> {
    let Some(home) = dirs::home_dir() else {
        return Vec::new();
    };
    let mut all = Vec::new();
    all.extend(claude(root, &home));
    all.extend(codex(root, &home));
    all.extend(gemini(root, &home));
    all.extend(kimi(root, &home));
    all.extend(devixar(&crate::builtin_agent::store::dir(), root));
    all.sort_by_key(|s| std::cmp::Reverse(s.updated));
    all.truncate(MAX_SESSIONS);
    all
}

// ------------------------------------------------------------ Claude Code

/// Claude Code names a project's folder after its path, with every
/// character other than a letter or digit turned into `-`.
fn claude_folder(root: &Path) -> String {
    root.to_string_lossy()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect()
}

fn claude(root: &Path, home: &Path) -> Vec<Session> {
    let base = std::env::var_os("CLAUDE_CONFIG_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| home.join(".claude"));
    let Ok(entries) = std::fs::read_dir(base.join("projects").join(claude_folder(root))) else {
        return Vec::new();
    };
    entries
        .flatten()
        .filter(|e| e.path().extension().is_some_and(|x| x == "jsonl"))
        .filter_map(|entry| {
            let path = entry.path();
            let id = path.file_stem()?.to_string_lossy().to_string();
            let updated = entry.metadata().ok()?.modified().ok()?;
            let (mut custom, mut ai, mut prompt) = (None, None, None);
            for line in head_and_tail(&path) {
                let Ok(v) = serde_json::from_str::<Value>(&line) else {
                    continue;
                };
                match v["type"].as_str() {
                    Some("custom-title") => custom = text(&v["customTitle"]).or(custom),
                    Some("ai-title") => ai = text(&v["aiTitle"]).or(ai),
                    Some("summary") if ai.is_none() => ai = text(&v["summary"]),
                    Some("user")
                        if prompt.is_none() && v["isMeta"] != true && v["isSidechain"] != true =>
                    {
                        prompt = first_prompt(&v["message"]["content"]);
                    }
                    _ => {}
                }
            }
            let title = custom.or(ai).or(prompt)?;
            Some(Session {
                agent: "Claude Code",
                command: format!("claude --resume {id}"),
                title,
                updated,
            })
        })
        .collect()
}

// ---------------------------------------------------------- Devixar Agent

fn devixar(base: &Path, root: &Path) -> Vec<Session> {
    let root = std::fs::canonicalize(root).unwrap_or_else(|_| root.to_path_buf());
    crate::builtin_agent::store::list(base, &root)
        .into_iter()
        .map(|saved| Session {
            agent: "Devixar Agent",
            command: format!(
                "{} {} {}",
                crate::agents::chat_command(&saved.provider),
                crate::builtin_agent::RESUME_ARG,
                saved.id
            ),
            title: if saved.title.is_empty() {
                saved.id.clone()
            } else {
                saved.title
            },
            updated: SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(saved.updated),
        })
        .collect()
}

// ------------------------------------------------------------------ Codex

fn codex(root: &Path, home: &Path) -> Vec<Session> {
    let base = std::env::var_os("CODEX_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| home.join(".codex"));
    // Names given to threads, the newest last.
    let mut names: HashMap<String, String> = HashMap::new();
    if let Ok(index) = std::fs::read_to_string(base.join("session_index.jsonl")) {
        for line in index.lines() {
            if let Ok(v) = serde_json::from_str::<Value>(line)
                && let (Some(id), Some(name)) = (v["id"].as_str(), text(&v["thread_name"]))
            {
                names.insert(id.to_string(), name);
            }
        }
    }
    // sessions/YYYY/MM/DD/rollout-<time>-<id>.jsonl; the newest first.
    let mut files = Vec::new();
    for year in sorted_dirs(&base.join("sessions")) {
        for month in sorted_dirs(&year) {
            for day in sorted_dirs(&month) {
                if let Ok(entries) = std::fs::read_dir(&day) {
                    files.extend(
                        entries
                            .flatten()
                            .map(|e| e.path())
                            .filter(|p| p.extension().is_some_and(|x| x == "jsonl")),
                    );
                }
            }
        }
    }
    files.sort();
    files.reverse();
    files.truncate(500);
    files
        .into_iter()
        .filter_map(|path| {
            let updated = std::fs::metadata(&path).ok()?.modified().ok()?;
            let mut lines = BufReader::new(std::fs::File::open(&path).ok()?).lines();
            let meta: Value = serde_json::from_str(&lines.next()?.ok()?).ok()?;
            let payload = &meta["payload"];
            if meta["type"] != "session_meta" || !same_dir(payload["cwd"].as_str()?, root) {
                return None;
            }
            let id = payload["id"].as_str()?.to_string();
            let title = names.get(&id).cloned().or_else(|| {
                lines.take(400).map_while(Result::ok).find_map(|line| {
                    let v: Value = serde_json::from_str(&line).ok()?;
                    let p = &v["payload"];
                    (v["type"] == "response_item" && p["type"] == "message" && p["role"] == "user")
                        .then(|| first_prompt(&p["content"]))
                        .flatten()
                })
            })?;
            Some(Session {
                agent: "Codex",
                command: format!("codex resume {id}"),
                title,
                updated,
            })
        })
        .collect()
}

// ------------------------------------------------------------- Gemini CLI

fn gemini(root: &Path, home: &Path) -> Vec<Session> {
    let Ok(projects) = std::fs::read_dir(home.join(".gemini").join("tmp")) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for project in projects.flatten().map(|e| e.path()) {
        let Ok(marker) = std::fs::read_to_string(project.join(".project_root")) else {
            continue;
        };
        if !same_dir(marker.trim(), root) {
            continue;
        }
        let Ok(chats) = std::fs::read_dir(project.join("chats")) else {
            continue;
        };
        for path in chats
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.extension().is_some_and(|x| x == "json"))
        {
            let Some(updated) = std::fs::metadata(&path)
                .ok()
                .and_then(|m| m.modified().ok())
            else {
                continue;
            };
            let Some(v) = std::fs::read_to_string(&path)
                .ok()
                .and_then(|s| serde_json::from_str::<Value>(&s).ok())
            else {
                continue;
            };
            let Some(id) = v["sessionId"].as_str().map(str::to_string) else {
                continue;
            };
            let prompt = v["messages"].as_array().and_then(|messages| {
                messages
                    .iter()
                    .filter(|m| m["type"] == "user")
                    .find_map(|m| first_prompt(&m["content"]))
            });
            let Some(title) = text(&v["summary"]).or(prompt) else {
                continue;
            };
            out.push(Session {
                agent: "Gemini CLI",
                command: format!("gemini --resume {id}"),
                title,
                updated,
            });
        }
    }
    out
}

// -------------------------------------------------------------- Kimi Code

fn kimi(root: &Path, home: &Path) -> Vec<Session> {
    let Ok(folders) = std::fs::read_dir(home.join(".kimi-code").join("sessions")) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for folder in folders.flatten().map(|e| e.path()).filter(|p| p.is_dir()) {
        let Ok(sessions) = std::fs::read_dir(&folder) else {
            continue;
        };
        for state in sessions.flatten().map(|e| e.path().join("state.json")) {
            let Some(updated) = std::fs::metadata(&state)
                .ok()
                .and_then(|m| m.modified().ok())
            else {
                continue;
            };
            let Some(v) = std::fs::read_to_string(&state)
                .ok()
                .and_then(|s| serde_json::from_str::<Value>(&s).ok())
            else {
                continue;
            };
            if v["archived"] == true || !v["cwd"].as_str().is_some_and(|cwd| same_dir(cwd, root)) {
                continue;
            }
            let Some(id) = v["id"].as_str().map(str::to_string) else {
                continue;
            };
            let Some(title) = text(&v["title"]).or_else(|| text(&v["lastPrompt"])) else {
                continue;
            };
            out.push(Session {
                agent: "Kimi Code",
                command: format!("kimi --session {id}"),
                title,
                updated,
            });
        }
    }
    out
}

// ---------------------------------------------------------------- helpers

/// The lines at the start and the end of a file: the first prompt is near
/// the start, the newest title near the end.
fn head_and_tail(path: &Path) -> Vec<String> {
    let Ok(mut file) = std::fs::File::open(path) else {
        return Vec::new();
    };
    let len = file.metadata().map_or(0, |m| m.len());
    let mut lines: Vec<String> = BufReader::new((&mut file).take(HEAD))
        .lines()
        .map_while(Result::ok)
        .collect();
    if len > HEAD {
        let start = len.saturating_sub(TAIL).max(HEAD);
        let mut tail = String::new();
        if file.seek(SeekFrom::Start(start)).is_ok()
            && file.take(TAIL).read_to_string(&mut tail).is_ok()
        {
            // The first line may be cut off.
            lines.extend(tail.lines().skip(1).map(str::to_string));
        }
    }
    lines
}

/// A non-empty string, on one line and not too long.
fn text(v: &Value) -> Option<String> {
    let s = v.as_str()?.trim();
    (!s.is_empty()).then(|| one_line(s))
}

/// What the user typed first, from a message's content: a string or a list
/// of parts. Text the tools add (`<command-name>`, `<environment_context>`,
/// AGENTS.md …) is skipped.
fn first_prompt(content: &Value) -> Option<String> {
    let parts: Vec<&str> = match content {
        Value::String(s) => vec![s.as_str()],
        Value::Array(items) => items.iter().filter_map(|i| i["text"].as_str()).collect(),
        _ => Vec::new(),
    };
    parts
        .into_iter()
        .map(str::trim)
        .find(|t| {
            !t.is_empty()
                && !t.starts_with('<')
                && !t.starts_with("# AGENTS.md")
                && !t.starts_with("Caveat:")
        })
        .map(one_line)
}

fn one_line(s: &str) -> String {
    let line = s
        .lines()
        .find(|l| !l.trim().is_empty())
        .unwrap_or("")
        .trim();
    let mut out: String = line.chars().take(140).collect();
    if line.chars().count() > 140 {
        out.push('…');
    }
    out
}

fn same_dir(path: &str, root: &Path) -> bool {
    Path::new(path.trim_end_matches('/')) == root
}

fn sorted_dirs(dir: &Path) -> Vec<PathBuf> {
    let mut dirs: Vec<PathBuf> = std::fs::read_dir(dir)
        .map(|e| {
            e.flatten()
                .map(|e| e.path())
                .filter(|p| p.is_dir())
                .collect()
        })
        .unwrap_or_default();
    dirs.sort();
    dirs
}

// ------------------------------------------------------------------ panel

pub enum AgentSessionsEvent {
    /// Resume a session in a terminal tab.
    Resume { name: String, command: String },
}

pub struct AgentSessionsPanel {
    root: PathBuf,
    sessions: Vec<Session>,
    loading: bool,
    focus_handle: FocusHandle,
    task: Task<()>,
    scroll: UniformListScrollHandle,
}

impl EventEmitter<AgentSessionsEvent> for AgentSessionsPanel {}

impl Focusable for AgentSessionsPanel {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl AgentSessionsPanel {
    pub fn new(root: PathBuf, cx: &mut Context<Self>) -> Self {
        Self {
            root,
            sessions: Vec::new(),
            loading: false,
            focus_handle: cx.focus_handle(),
            task: Task::ready(()),
            scroll: UniformListScrollHandle::new(),
        }
    }

    /// Reads the sessions again, in the background.
    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        let root = self.root.clone();
        self.loading = true;
        cx.notify();
        self.task = cx.spawn(async move |this, cx| {
            let sessions = cx.background_spawn(async move { sessions(&root) }).await;
            _ = this.update(cx, |this, cx| {
                this.sessions = sessions;
                this.loading = false;
                cx.notify();
            });
        });
    }

    fn resume(&mut self, ix: usize, cx: &mut Context<Self>) {
        let Some(session) = self.sessions.get(ix) else {
            return;
        };
        let short: String = session.title.chars().take(30).collect();
        cx.emit(AgentSessionsEvent::Resume {
            name: format!("{}: {short}", session.agent),
            command: session.command.clone(),
        });
    }
}

impl Render for AgentSessionsPanel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let count = self.sessions.len();
        let status = if self.loading && count == 0 {
            "Reading sessions…".to_string()
        } else if count == 0 {
            "No sessions from Claude Code, Codex, Gemini CLI or Kimi Code in this project yet."
                .to_string()
        } else {
            format!(
                "{count} {} · click to resume",
                if count == 1 { "session" } else { "sessions" }
            )
        };
        v_flex()
            .size_full()
            .track_focus(&self.focus_handle)
            .child(
                h_flex()
                    .px_3()
                    .py_1()
                    .gap_2()
                    .child(
                        div()
                            .flex_1()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child(status),
                    )
                    .child(
                        Button::new("sessions-refresh")
                            .icon(IconName::RefreshCw)
                            .ghost()
                            .xsmall()
                            .tooltip("Refresh")
                            .loading(self.loading)
                            .on_click(cx.listener(|this, _, _, cx| this.refresh(cx))),
                    ),
            )
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .when(count == 0, |list| list.h_0())
                    .child(
                        uniform_list(
                            "agent-sessions",
                            count,
                            cx.processor(move |this, range: std::ops::Range<usize>, _, cx| {
                                let theme = cx.theme().clone();
                                range
                                    .map(|ix| {
                                        let session = &this.sessions[ix];
                                        v_flex()
                                            .id(("agent-session", ix))
                                            .w_full()
                                            .h(px(44.))
                                            .px_3()
                                            .justify_center()
                                            .cursor_pointer()
                                            .hover(|s| s.bg(theme.list_hover))
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.resume(ix, cx)
                                            }))
                                            .child(
                                                div()
                                                    .text_sm()
                                                    .truncate()
                                                    .child(session.title.clone()),
                                            )
                                            .child(
                                                h_flex()
                                                    .gap_2()
                                                    .text_xs()
                                                    .text_color(theme.muted_foreground)
                                                    .child(session.agent)
                                                    .child(crate::notifications::ago(
                                                        session.updated,
                                                    )),
                                            )
                                            .into_any_element()
                                    })
                                    .collect()
                            }),
                        )
                        .track_scroll(&self.scroll)
                        .size_full(),
                    )
                    .vertical_scrollbar(&self.scroll),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::{claude, claude_folder, devixar, first_prompt, kimi};
    use std::path::Path;

    /// `DEVIXAR_SESSIONS_ROOT=/a/project cargo test -- --ignored sessions_here`
    /// counts the sessions each agent has there on this computer.
    #[test]
    #[ignore]
    fn sessions_here() {
        let root = std::env::var("DEVIXAR_SESSIONS_ROOT").expect("DEVIXAR_SESSIONS_ROOT");
        let mut counts = std::collections::BTreeMap::new();
        for session in super::sessions(Path::new(&root)) {
            assert!(!session.title.is_empty() && !session.command.is_empty());
            *counts.entry(session.agent).or_insert(0) += 1;
        }
        println!("{counts:?}");
    }

    #[test]
    fn devixar_agent_sessions_resume_in_a_chat() {
        let base =
            std::env::temp_dir().join(format!("devixar-sessions-list-{}", std::process::id()));
        _ = std::fs::remove_dir_all(&base);
        let root = std::env::temp_dir();
        let root = std::fs::canonicalize(&root).unwrap();
        let header = crate::builtin_agent::store::Header {
            version: 1,
            id: "20261216-010101-abcd".into(),
            root: root.clone(),
            provider: "My Ollama".into(),
            title: "Fix the build".into(),
            updated: 1_797_379_200,
            ..Default::default()
        };
        crate::builtin_agent::store::save(
            &base,
            &header,
            &[serde_json::json!({"role": "user", "content": "x"})],
        )
        .unwrap();
        let found = devixar(&base, &root);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].title, "Fix the build");
        assert!(
            found[0]
                .command
                .ends_with("--chat 'My Ollama' --resume 20261216-010101-abcd"),
            "{}",
            found[0].command
        );
        _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn claude_folders_dash_the_path() {
        assert_eq!(
            claude_folder(Path::new("/home/a/My_Projects/site.com")),
            "-home-a-My-Projects-site-com"
        );
    }

    #[test]
    fn first_prompts_skip_tool_text() {
        let content = serde_json::json!([
            {"type": "text", "text": "<environment_context>cwd</environment_context>"},
            {"type": "text", "text": "\n  Fix the login form\nand the tests"}
        ]);
        assert_eq!(
            first_prompt(&content).as_deref(),
            Some("Fix the login form")
        );
        assert_eq!(
            first_prompt(&serde_json::json!("<command-name>/clear</command-name>")),
            None
        );
    }

    #[test]
    fn reads_claude_and_kimi_sessions() {
        let home = std::env::temp_dir().join(format!("devixar-sessions-{}", std::process::id()));
        let root = Path::new("/work/shop");
        let claude_dir = home.join(".claude/projects").join(claude_folder(root));
        std::fs::create_dir_all(&claude_dir).unwrap();
        std::fs::write(
            claude_dir.join("abc.jsonl"),
            [
                r#"{"type":"user","message":{"content":"<command-name>/init</command-name>"}}"#,
                r#"{"type":"user","message":{"content":"Add a cart page"}}"#,
                r#"{"type":"ai-title","aiTitle":"Cart page"}"#,
            ]
            .join("\n"),
        )
        .unwrap();
        // A session with nothing typed is left out.
        std::fs::write(claude_dir.join("empty.jsonl"), r#"{"type":"mode"}"#).unwrap();
        let kimi_dir = home.join(".kimi-code/sessions/wd_shop_1/session_9");
        std::fs::create_dir_all(&kimi_dir).unwrap();
        std::fs::write(
            kimi_dir.join("state.json"),
            r#"{"id":"9","cwd":"/work/shop","title":"","lastPrompt":"Fix tax","archived":false}"#,
        )
        .unwrap();

        let found = claude(root, &home);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].title, "Cart page");
        assert_eq!(found[0].command, "claude --resume abc");
        let found = kimi(root, &home);
        assert_eq!(found[0].title, "Fix tax");
        assert_eq!(found[0].command, "kimi --session 9");
        assert!(kimi(Path::new("/work/other"), &home).is_empty());
        _ = std::fs::remove_dir_all(&home);
    }
}
