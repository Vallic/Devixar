//! Coding agents for the terminal's + menu: the agent CLIs found on this
//! computer, Devixar's own agent for each AI provider (`devixar --chat
//! NAME`, [`crate::builtin_agent`]), your own from settings.toml's
//! `[agents]`, and Ollama models, local and on other computers
//! (`ollama_hosts`).
//!
//! An agent runs in a terminal tab like any shell command, so it sees the
//! project folder and edits files there; the editor reloads them as they change.

use std::collections::BTreeMap;
use std::path::PathBuf;

/// Agent CLIs Devixar knows: name, executable, command to start it.
pub const KNOWN: &[(&str, &str, &str)] = &[
    ("Claude Code", "claude", "claude"),
    ("Codex", "codex", "codex"),
    ("Gemini CLI", "gemini", "gemini"),
    ("Kimi", "kimi", "kimi"),
    ("Antigravity", "agy", "agy"),
    ("OpenCode", "opencode", "opencode"),
    ("GitHub Copilot", "copilot", "copilot"),
    ("Cursor Agent", "cursor-agent", "cursor-agent"),
    ("Amp", "amp", "amp"),
    ("Aider", "aider", "aider"),
    ("Qwen Code", "qwen", "qwen"),
    ("Goose", "goose", "goose session"),
    ("Crush", "crush", "crush"),
    ("Mistral Vibe", "vibe", "vibe"),
    ("Lumo Code", "lumo", "lumo"),
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    /// One of [`KNOWN`], found on this computer.
    Found,
    /// Devixar's own agent as a terminal chat, for an AI provider.
    Devixar,
    /// From `[agents]` in settings.toml.
    Settings,
    /// A model in Ollama, local or on another computer.
    Ollama,
}

/// What to look for besides the known CLIs.
#[derive(Clone, Debug, Default)]
pub struct Options {
    pub custom: BTreeMap<String, String>,
    pub local_ollama: bool,
    pub ollama_hosts: Vec<String>,
    /// The AI providers' names, each offered as Devixar Agent.
    pub providers: Vec<String>,
}

impl Options {
    pub fn from_settings(settings: &crate::settings::Settings) -> Self {
        Self {
            custom: settings.agents.clone(),
            local_ollama: settings.ollama_models_in_menu,
            ollama_hosts: settings.ollama_hosts.clone(),
            providers: crate::ai_providers::providers(settings)
                .into_iter()
                .map(|p| p.name)
                .collect(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Agent {
    pub name: String,
    pub command: String,
    pub source: Source,
    /// Environment for the agent's terminal, such as OLLAMA_HOST.
    pub env: Vec<(String, String)>,
}

/// A known agent and where its executable is, if installed.
#[derive(PartialEq)]
pub struct KnownStatus {
    pub name: &'static str,
    pub executable: &'static str,
    pub path: Option<PathBuf>,
}

pub fn known_statuses() -> Vec<KnownStatus> {
    KNOWN
        .iter()
        .map(|(name, executable, _)| KnownStatus {
            name,
            executable,
            path: crate::languages::which(executable),
        })
        .collect()
}

/// Every agent to offer, in menu order. Asks Ollama for its models (local
/// and remote): call it off the UI thread.
pub fn detect(options: &Options) -> Vec<Agent> {
    let custom = &options.custom;
    let mut agents = Vec::new();
    for (name, executable, command) in KNOWN {
        let Some(path) = crate::languages::which(executable) else {
            continue;
        };
        agents.push(Agent {
            name: name.to_string(),
            command: launch_command(executable, command, &path),
            source: Source::Found,
            env: Vec::new(),
        });
    }
    for provider in &options.providers {
        let name = crate::builtin_agent::agent_name(provider);
        if custom.contains_key(&name) {
            continue;
        }
        agents.push(Agent {
            name,
            command: chat_command(provider),
            source: Source::Devixar,
            env: Vec::new(),
        });
    }
    for (name, command) in custom {
        if !name.trim().is_empty() && !command.trim().is_empty() {
            agents.push(Agent {
                name: name.clone(),
                command: command.clone(),
                source: Source::Settings,
                env: Vec::new(),
            });
        }
    }
    if options.local_ollama {
        for model in ollama_models() {
            agents.push(Agent {
                command: format!("ollama run {model}"),
                name: model,
                source: Source::Ollama,
                env: Vec::new(),
            });
        }
    }
    // A remote server's models run with the local `ollama` client.
    if crate::languages::which("ollama").is_some() {
        for host in options
            .ollama_hosts
            .iter()
            .map(|h| normalize_host(h))
            .filter(|h| !h.is_empty())
        {
            let label = host_label(&host);
            match remote_models(&host) {
                Ok(models) => agents.extend(models.into_iter().map(|model| Agent {
                    command: format!("ollama run {model}"),
                    name: format!("{model} @ {label}"),
                    source: Source::Ollama,
                    env: vec![("OLLAMA_HOST".to_string(), host.clone())],
                })),
                Err(err) => log::warn!("Ollama at {host}: {err:#}"),
            }
        }
    }
    agents
}

/// "gpu-box" or "gpu-box:11434" as a URL Ollama understands.
pub fn normalize_host(host: &str) -> String {
    let host = host.trim().trim_end_matches('/');
    if host.is_empty() {
        return String::new();
    }
    let with_scheme = if host.contains("://") {
        host.to_string()
    } else {
        format!("http://{host}")
    };
    // Ollama's port when none is given.
    let after_scheme = with_scheme.split_once("://").map_or("", |(_, rest)| rest);
    if after_scheme.contains(':') {
        with_scheme
    } else {
        format!("{with_scheme}:11434")
    }
}

/// "gpu-box" from "http://gpu-box:11434", for menu entries.
pub(crate) fn host_label(host: &str) -> String {
    let rest = host.split_once("://").map_or(host, |(_, rest)| rest);
    rest.trim_end_matches(":11434").to_string()
}

/// The chat models on an Ollama server, from its /api/tags.
pub fn remote_models(host: &str) -> anyhow::Result<Vec<String>> {
    #[derive(serde::Deserialize)]
    struct Tags {
        models: Vec<Model>,
    }
    #[derive(serde::Deserialize)]
    struct Model {
        name: String,
    }
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(std::time::Duration::from_secs(4)))
        .build()
        .into();
    let mut response = agent.get(&format!("{host}/api/tags")).call()?;
    let tags: Tags = serde_json::from_slice(
        &response
            .body_mut()
            .with_config()
            .limit(4 * 1024 * 1024)
            .read_to_vec()?,
    )?;
    Ok(tags
        .models
        .into_iter()
        .map(|m| m.name)
        .filter(|n| !is_non_chat_model(n))
        .collect())
}

/// The command that starts Devixar's own agent as a terminal chat with
/// `provider`: this very executable, so a dev build chats with itself.
pub fn chat_command(provider: &str) -> String {
    let exe = std::env::current_exe()
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_else(|_| crate::APP_NAME.to_string());
    format!(
        "{} {} {}",
        crate::terminal::shell_quote(&exe),
        crate::builtin_agent::CHAT_ARG,
        crate::terminal::shell_quote(provider)
    )
}

/// The command as typed when the executable is on PATH; with its full path
/// when it was found only in a per-user folder the shell may not know.
fn launch_command(executable: &str, command: &str, path: &std::path::Path) -> String {
    let on_path = std::env::var_os("PATH")
        .map(|p| std::env::split_paths(&p).any(|dir| path.parent() == Some(dir.as_path())))
        .unwrap_or(false);
    if on_path {
        return command.to_string();
    }
    let rest = command.strip_prefix(executable).unwrap_or("");
    format!(
        "{}{rest}",
        crate::terminal::shell_quote(&path.to_string_lossy())
    )
}

/// Chat models in the local Ollama, from `ollama list`. Empty when Ollama is
/// not installed or not running. Embedding models are left out.
pub fn ollama_models() -> Vec<String> {
    let Some(ollama) = crate::languages::which("ollama") else {
        return Vec::new();
    };
    match std::process::Command::new(ollama).arg("list").output() {
        Ok(out) if out.status.success() => parse_ollama_list(&String::from_utf8_lossy(&out.stdout)),
        _ => Vec::new(),
    }
}

fn parse_ollama_list(text: &str) -> Vec<String> {
    text.lines()
        .skip(1)
        .filter_map(|line| line.split_whitespace().next())
        .filter(|name| !is_non_chat_model(name))
        .map(str::to_string)
        .collect()
}

/// A model that does not chat, by its name: embeddings, rerankers,
/// speech, images, moderation. Judged on the name's last part, so
/// `BAAI/bge-m3` and `bge-m3:latest` alike.
pub(crate) fn is_non_chat_model(name: &str) -> bool {
    let lower = name.to_lowercase();
    let base = lower.rsplit('/').next().unwrap_or(&lower);
    [
        "embed",
        "rerank",
        "minilm",
        "mpnet",
        "colbert",
        "moderation",
        "dall-e",
        "-tts",
    ]
    .iter()
    .any(|part| base.contains(part))
        || [
            "bge",
            "e5-",
            "multilingual-e5",
            "gte-",
            "whisper",
            "tts-",
            "clip",
            "stable-diffusion",
            "flux",
        ]
        .iter()
        .any(|start| base.starts_with(start))
}

/// "Name = command" from the settings input.
pub fn parse_entry(text: &str) -> Option<(String, String)> {
    let (name, command) = text.split_once('=')?;
    let (name, command) = (
        name.trim().trim_matches('"'),
        command.trim().trim_matches('"'),
    );
    (!name.is_empty() && !command.is_empty()).then(|| (name.to_string(), command.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_ollama_list_without_embedding_models() {
        let text = "NAME             ID              SIZE      MODIFIED\n\
                    gemma4:e4b       dc35e8d9c606    6.6 GB    3 days ago\n\
                    qwen3.5:4b       d8b0f5e9760c    3.3 GB    3 days ago\n\
                    bge-m3:latest    790764642607    1.2 GB    6 weeks ago\n\
                    nomic-embed-text:latest 0a109f422b47 274 MB 2 months ago\n";
        assert_eq!(parse_ollama_list(text), ["gemma4:e4b", "qwen3.5:4b"]);
    }

    #[test]
    fn models_that_do_not_chat_are_known_by_name() {
        for name in [
            "BAAI/bge-m3",
            "baai/bge-m3",
            "bge-reranker-v2-m3",
            "intfloat/multilingual-e5-large",
            "thenlper/gte-large",
            "sentence-transformers/all-MiniLM-L6-v2",
            "text-embedding-3-small",
            "jina-embeddings-v3",
            "whisper-large-v3",
            "openai/gpt-4o-mini-tts",
            "omni-moderation-latest",
            "black-forest-labs/FLUX.1-schnell",
        ] {
            assert!(is_non_chat_model(name), "{name}");
        }
        for name in [
            "zai-org/GLM-5.3-Flash",
            "Qwen/Qwen4-35B-A3B",
            "qwen3.5:4b",
            "Aleph-Alpha/Kolibri-1",
            "meta-llama/Llama-Guard-4",
            "mistral/devstral-3",
            "gemma4:e4b",
            "deepseek/v4",
        ] {
            assert!(!is_non_chat_model(name), "{name}");
        }
    }

    #[test]
    fn parses_settings_entries() {
        assert_eq!(
            parse_entry("Qwen (Ollama) = ollama run qwen3.5:4b"),
            Some(("Qwen (Ollama)".into(), "ollama run qwen3.5:4b".into()))
        );
        assert_eq!(
            parse_entry("Aider = aider --model ollama_chat/qwen3.5:4b=x")
                .unwrap()
                .1,
            "aider --model ollama_chat/qwen3.5:4b=x"
        );
        assert_eq!(parse_entry("no command ="), None);
        assert_eq!(parse_entry("just text"), None);
    }

    #[test]
    fn custom_agents_follow_found_ones() {
        let mut custom = BTreeMap::new();
        custom.insert("Local".to_string(), "ollama run x".to_string());
        custom.insert("Empty".to_string(), " ".to_string());
        let agents = detect(&Options {
            custom,
            ..Default::default()
        });
        let local: Vec<_> = agents
            .iter()
            .filter(|a| a.source == Source::Settings)
            .collect();
        assert_eq!(local.len(), 1);
        assert_eq!(local[0].command, "ollama run x");
        assert!(
            agents.iter().position(|a| a.source == Source::Settings)
                >= agents.iter().rposition(|a| a.source == Source::Found)
        );
    }

    #[test]
    fn providers_come_as_devixar_chats() {
        let mut custom = BTreeMap::new();
        custom.insert(
            crate::builtin_agent::agent_name("Mine"),
            "my own".to_string(),
        );
        let agents = detect(&Options {
            custom,
            providers: vec!["Hetzner Cloud".into(), "Mine".into()],
            ..Default::default()
        });
        let ours: Vec<_> = agents
            .iter()
            .filter(|a| a.source == Source::Devixar)
            .collect();
        assert_eq!(ours.len(), 1, "the one in settings takes its place");
        assert_eq!(ours[0].name, "Devixar Agent (Hetzner Cloud)");
        assert!(
            ours[0].command.ends_with(" --chat 'Hetzner Cloud'"),
            "{}",
            ours[0].command
        );
    }

    #[test]
    fn ollama_hosts_get_scheme_and_port() {
        assert_eq!(normalize_host("gpu-box"), "http://gpu-box:11434");
        assert_eq!(normalize_host("gpu-box:8080/"), "http://gpu-box:8080");
        assert_eq!(
            normalize_host("https://ollama.example.com"),
            "https://ollama.example.com:11434"
        );
        assert_eq!(
            normalize_host("http://10.0.0.5:11434"),
            "http://10.0.0.5:11434"
        );
        assert_eq!(normalize_host("  "), "");
        assert_eq!(host_label("http://gpu-box:11434"), "gpu-box");
        assert_eq!(
            host_label("https://ollama.example.com:8443"),
            "ollama.example.com:8443"
        );
    }

    #[test]
    fn full_path_when_not_on_path() {
        let path = std::path::Path::new("/opt/some where/bin/goose");
        assert_eq!(
            launch_command("goose", "goose session", path),
            "'/opt/some where/bin/goose' session"
        );
    }
}
