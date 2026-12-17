//! Model providers for Devixar's own agent ([`crate::builtin_agent`]):
//! services that speak OpenAI's chat completions API, such as Hetzner's
//! Inference API, OpenRouter, Mistral, vLLM, LM Studio and Ollama. Your own
//! go in settings.toml's `[[ai_providers]]`; the local Ollama and the
//! servers in `ollama_hosts` are offered without that.
//!
//! This module is the settings, the API key, the model list and one
//! streamed completion; the agent decides what to send.

use std::io::{BufRead as _, BufReader};
use std::time::Duration;

use anyhow::{Context as _, Result, anyhow, bail};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

/// A service with an OpenAI-compatible API.
#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(default)]
pub struct AiProvider {
    /// As listed in the Agent tool window.
    pub name: String,
    /// The API's address, up to and with its version: `/chat/completions`
    /// and `/models` are added to it.
    pub base_url: String,
    /// The environment variable that holds the API key.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub api_key_env: String,
    /// A command whose output is the API key, such as
    /// `secret-tool lookup service hetzner-inference`.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub api_key_command: String,
    /// The API key itself. Better in api_key_env or api_key_command, out of
    /// a file people copy around.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub api_key: String,
    /// The model to start with; empty: the first the API lists.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub model: String,
    /// The models to offer when the API does not list them.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub models: Vec<String>,
    /// The model's context window in tokens, for the share in use next to
    /// Send; 0 when not known.
    #[serde(skip_serializing_if = "is_zero")]
    pub context_window: u64,
}

fn is_zero(n: &u64) -> bool {
    *n == 0
}

/// The local Ollama's OpenAI-compatible API.
pub const OLLAMA_LOCAL: &str = "http://localhost:11434";

/// The providers to offer: the local Ollama where it is installed, the
/// Ollama servers of `ollama_hosts`, then yours (one of yours with an
/// Ollama entry's name takes its place).
pub fn providers(settings: &crate::settings::Settings) -> Vec<AiProvider> {
    providers_with(
        &settings.ai_providers,
        &settings.ollama_hosts,
        crate::languages::which("ollama").is_some(),
    )
}

fn providers_with(own: &[AiProvider], ollama_hosts: &[String], ollama: bool) -> Vec<AiProvider> {
    let mut list = Vec::new();
    let mut hosts = Vec::new();
    if ollama {
        hosts.push(("Ollama".to_string(), OLLAMA_LOCAL.to_string()));
    }
    for host in ollama_hosts {
        let url = crate::agents::normalize_host(host);
        if !url.is_empty() {
            hosts.push((format!("Ollama ({})", crate::agents::host_label(&url)), url));
        }
    }
    for (name, url) in hosts {
        if own.iter().any(|p| p.name == name) {
            continue;
        }
        list.push(AiProvider {
            name,
            base_url: format!("{url}/v1"),
            ..Default::default()
        });
    }
    list.extend(
        own.iter()
            .filter(|p| !p.name.trim().is_empty() && !p.base_url.trim().is_empty())
            .cloned(),
    );
    list
}

impl AiProvider {
    fn url(&self, path: &str) -> String {
        format!("{}/{path}", self.base_url.trim().trim_end_matches('/'))
    }

    /// The API key: empty for a service that needs none, such as Ollama.
    pub fn key(&self) -> Result<String> {
        if !self.api_key_command.trim().is_empty() {
            let mut command = if cfg!(windows) {
                let mut c = std::process::Command::new("powershell");
                c.args(["-NoProfile", "-Command", &self.api_key_command]);
                c
            } else {
                let mut c = std::process::Command::new("sh");
                c.args(["-c", &self.api_key_command]);
                c
            };
            crate::platform::no_console_window(&mut command);
            let output = command
                .output()
                .with_context(|| format!("running {}'s api_key_command", self.name))?;
            if !output.status.success() {
                bail!(
                    "{}'s api_key_command failed: {}",
                    self.name,
                    String::from_utf8_lossy(&output.stderr).trim()
                );
            }
            return Ok(String::from_utf8_lossy(&output.stdout).trim().to_string());
        }
        if !self.api_key_env.trim().is_empty() {
            return std::env::var(self.api_key_env.trim()).map_err(|_| {
                anyhow!(
                    "{}'s API key: the environment variable {} is not set",
                    self.name,
                    self.api_key_env.trim()
                )
            });
        }
        if !self.api_key.trim().is_empty() {
            return Ok(self.api_key.trim().to_string());
        }
        Ok(stored_key(&self.name).unwrap_or_default())
    }

    fn agent(read_timeout: Duration) -> ureq::Agent {
        // ureq has no timeouts by default. A model can think for minutes
        // before its first word, so only a stall that long ends a request.
        ureq::Agent::config_builder()
            .timeout_connect(Some(Duration::from_secs(15)))
            .timeout_recv_response(Some(read_timeout))
            .timeout_per_read(Some(read_timeout))
            .http_status_as_error(false)
            .user_agent(concat!(
                env!("CARGO_PKG_NAME"),
                "/",
                env!("CARGO_PKG_VERSION")
            ))
            .build()
            .into()
    }

    /// The chat models the API lists, else the ones in settings.
    pub fn list_models(&self) -> Result<Vec<String>> {
        if !self.models.is_empty() {
            return Ok(self.models.clone());
        }
        let key = self.key()?;
        let mut request = Self::agent(Duration::from_secs(20)).get(&self.url("models"));
        if !key.is_empty() {
            request = request.header("Authorization", &format!("Bearer {key}"));
        }
        let mut response = request
            .call()
            .with_context(|| format!("asking {} for its models", self.name))?;
        let status = response.status().as_u16();
        let body = response
            .body_mut()
            .with_config()
            .limit(16 * 1024 * 1024)
            .read_to_string()
            .unwrap_or_default();
        if status != 200 {
            bail!("{}: {}", self.name, error_message(status, &body));
        }
        let models = parse_models(&body)
            .with_context(|| format!("{}: reading the list of models", self.name))?;
        let models = one_spelling(models, &self.model);
        if models.is_empty() && !self.model.is_empty() {
            return Ok(vec![self.model.clone()]);
        }
        Ok(models)
    }

    /// Sends one chat completion and streams the answer to `on`. Stops
    /// early, with what came so far, when `cancelled` says so: within
    /// [`CANCEL_POLL`], even while the service is still reading the
    /// prompt, because the request runs on a thread of its own and its
    /// lines come here.
    pub fn complete(
        &self,
        key: &str,
        body: &Value,
        cancelled: &dyn Fn() -> bool,
        on: &mut dyn FnMut(Delta),
    ) -> Result<Completion> {
        let mut request = Self::agent(Duration::from_secs(600))
            .post(&self.url("chat/completions"))
            .header("Content-Type", "application/json")
            .header("Accept", "text/event-stream");
        if !key.is_empty() {
            request = request.header("Authorization", &format!("Bearer {key}"));
        }
        let name = self.name.clone();
        let body = body.to_string();
        let (tx, rx) = std::sync::mpsc::channel::<Result<String>>();
        std::thread::Builder::new()
            .name("ai-request".into())
            .spawn(move || {
                let response = match request
                    .send(body)
                    .with_context(|| format!("sending to {name}"))
                {
                    Ok(response) => response,
                    Err(err) => {
                        _ = tx.send(Err(err));
                        return;
                    }
                };
                let status = response.status().as_u16();
                let mut reader = BufReader::new(response.into_body().into_reader());
                if status != 200 {
                    let mut text = String::new();
                    _ = std::io::Read::read_to_string(
                        &mut std::io::Read::take(&mut reader, 64 * 1024),
                        &mut text,
                    );
                    _ = tx.send(Err(anyhow!("{name}: {}", error_message(status, &text))));
                    return;
                }
                let mut line = String::new();
                loop {
                    line.clear();
                    match reader.read_line(&mut line) {
                        Ok(0) => break,
                        Ok(_) => {
                            let text = line.trim_end_matches(['\r', '\n']).to_string();
                            // Gone: the caller stopped listening.
                            if tx.send(Ok(text)).is_err() {
                                break;
                            }
                        }
                        Err(err) => {
                            _ = tx.send(Err(err.into()));
                            break;
                        }
                    }
                }
            })
            .context("starting the request")?;
        let mut stream = Stream::default();
        loop {
            if cancelled() {
                break;
            }
            match rx.recv_timeout(CANCEL_POLL) {
                Ok(Ok(line)) => {
                    if stream.line(&line, on)? {
                        break;
                    }
                }
                Ok(Err(err)) => return Err(err),
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
                Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
            }
        }
        Ok(stream.finish())
    }
}

/// How often a request waiting for its answer looks whether it was
/// cancelled.
const CANCEL_POLL: Duration = Duration::from_millis(50);

// ------------------------------------------------------------ keys

/// Where API keys typed into Devixar are kept: out of settings.toml, which
/// people share, in a file only you can read.
pub fn secrets_path() -> std::path::PathBuf {
    crate::settings::config_dir().join("secrets.toml")
}

/// The key stored for the provider `name`.
pub fn stored_key(name: &str) -> Option<String> {
    let text = std::fs::read_to_string(secrets_path()).ok()?;
    key_in(&text, name)
}

fn key_in(text: &str, name: &str) -> Option<String> {
    let doc: toml::Table = toml::from_str(text).ok()?;
    let key = doc.get("ai_keys")?.get(name)?.as_str()?.trim().to_string();
    (!key.is_empty()).then_some(key)
}

/// Stores `key` for the provider `name`; an empty key removes it.
pub fn store_key(name: &str, key: &str) -> Result<()> {
    let path = secrets_path();
    let text = std::fs::read_to_string(&path).unwrap_or_default();
    let out = with_key(&text, name, key)?;
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    write_private(&path, &out)
}

fn with_key(text: &str, name: &str, key: &str) -> Result<String> {
    let mut doc: toml_edit::DocumentMut = text.parse().context("secrets.toml")?;
    if !doc.contains_key("ai_keys") {
        doc["ai_keys"] = toml_edit::table();
    }
    let table = doc["ai_keys"]
        .as_table_like_mut()
        .ok_or_else(|| anyhow!("secrets.toml: ai_keys is not a table"))?;
    if key.trim().is_empty() {
        table.remove(name);
    } else {
        table.insert(name, toml_edit::value(key.trim()));
    }
    let mut out = doc.to_string();
    if !out.starts_with('#') {
        out = format!(
            "# API keys for {}'s AI providers. Keep this file to yourself.\n\n{out}",
            crate::APP_TITLE
        );
    }
    Ok(out)
}

/// Writes a file only its owner can read, through a new file renamed over
/// the old one.
fn write_private(path: &std::path::Path, text: &str) -> Result<()> {
    use std::io::Write as _;
    let tmp = path.with_extension("toml.tmp");
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let mut file = options
        .open(&tmp)
        .with_context(|| format!("writing {}", tmp.display()))?;
    file.write_all(text.as_bytes())?;
    file.sync_all()?;
    drop(file);
    std::fs::rename(&tmp, path).with_context(|| format!("writing {}", path.display()))?;
    Ok(())
}

/// Ready-made providers for the Add AI Provider dialog: name, base URL.
pub const PRESETS: &[(&str, &str)] = &[
    ("Hetzner", "https://inference.hetzner.com/v1"),
    ("OpenRouter", "https://openrouter.ai/api/v1"),
    ("Mistral", "https://api.mistral.ai/v1"),
    ("OpenAI", "https://api.openai.com/v1"),
    ("DeepSeek", "https://api.deepseek.com/v1"),
];

/// The models of a `/models` answer, embedding models left out.
fn parse_models(body: &str) -> Result<Vec<String>> {
    let value: Value = serde_json::from_str(body)?;
    let items = value
        .get("data")
        .or_else(|| value.get("models"))
        .and_then(Value::as_array)
        .ok_or_else(|| anyhow!("no `data` list"))?;
    let mut models: Vec<String> = items
        .iter()
        .filter(|m| chats(m))
        .filter_map(|m| {
            m.get("id")
                .or_else(|| m.get("name"))
                .and_then(Value::as_str)
        })
        .filter(|id| !crate::agents::is_non_chat_model(id))
        .map(str::to_string)
        .collect();
    models.dedup();
    Ok(models)
}

/// Whether `a` and `b` name one model: the same after their last `/`, case
/// aside. Services list some twice (`Qwen/Qwen4-35B-A3B` and
/// `qwen/qwen4-35b-a3b`, `zai-org/GLM-5.3` and `z-ai/glm-5.3`).
pub fn same_model(a: &str, b: &str) -> bool {
    let base = |name: &str| name.rsplit('/').next().unwrap_or(name).to_lowercase();
    base(a) == base(b)
}

/// `models` with each model once, where the first of its spellings was;
/// `keep`'s spelling where it is one of them.
fn one_spelling(models: Vec<String>, keep: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::with_capacity(models.len());
    for model in models {
        match out.iter_mut().find(|m| same_model(m, &model)) {
            Some(seen) if model == keep => *seen = model,
            Some(_) => {}
            None => out.push(model),
        }
    }
    out
}

/// Whether a model in the list chats, where the list says what it is for:
/// a `type` (Together, LM Studio), Mistral's `capabilities` or
/// OpenRouter's output modalities. Unsaid, it may.
fn chats(item: &Value) -> bool {
    let kind = item
        .get("type")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_lowercase();
    if matches!(
        kind.as_str(),
        "embedding"
            | "embeddings"
            | "rerank"
            | "reranker"
            | "image"
            | "audio"
            | "moderation"
            | "transcription"
            | "tts"
            | "stt"
    ) {
        return false;
    }
    if item.pointer("/capabilities/completion_chat") == Some(&Value::Bool(false)) {
        return false;
    }
    if let Some(out) = item
        .pointer("/architecture/output_modalities")
        .and_then(Value::as_array)
        && !out.iter().any(|m| m == "text")
    {
        return false;
    }
    true
}

/// What an API said went wrong, from its error body.
fn error_message(status: u16, body: &str) -> String {
    let parsed: Option<Value> = serde_json::from_str(body).ok();
    let message = parsed.as_ref().and_then(|v| {
        let error = v.get("error").unwrap_or(v);
        error
            .get("message")
            .and_then(Value::as_str)
            .or_else(|| error.as_str())
            .or_else(|| v.get("detail").and_then(Value::as_str))
            .map(str::to_string)
    });
    let message = message.unwrap_or_else(|| {
        let text = body.trim();
        let mut cut: String = text.chars().take(300).collect();
        if cut.len() < text.len() {
            cut.push('…');
        }
        cut
    });
    let what = match status {
        401 | 403 => " (check the API key)",
        404 => " (check base_url and the model)",
        429 => " (rate limit or quota)",
        _ => "",
    };
    if message.is_empty() {
        format!("HTTP {status}{what}")
    } else {
        format!("HTTP {status}{what}: {message}")
    }
}

/// A piece of a streamed answer.
#[derive(Debug, PartialEq)]
pub enum Delta {
    Text(String),
    Thought(String),
}

/// A tool the model asked for.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ToolRequest {
    pub id: String,
    pub name: String,
    pub arguments: String,
}

/// A whole answer.
#[derive(Debug, Default, PartialEq)]
pub struct Completion {
    pub text: String,
    /// The model's thinking.
    pub reasoning: String,
    pub tools: Vec<ToolRequest>,
    pub finish: String,
    /// Tokens of the prompt and the answer, when the API said.
    pub prompt_tokens: u64,
    pub answer_tokens: u64,
}

/// Reads server-sent events of a chat completion, one line at a time.
#[derive(Default)]
struct Stream {
    done: Completion,
    /// Tool calls by their index in the answer.
    tools: Vec<ToolRequest>,
    /// `<think>` was opened in the text (Qwen, DeepSeek R1 through some
    /// servers) and not yet closed.
    thinking: bool,
    /// The text since the last `<think>` or `</think>` that could be the
    /// start of one.
    held: String,
}

impl Stream {
    /// Takes one line; true at the end of the stream.
    fn line(&mut self, line: &str, on: &mut dyn FnMut(Delta)) -> Result<bool> {
        let Some(data) = line.strip_prefix("data:") else {
            return Ok(false);
        };
        let data = data.trim();
        if data == "[DONE]" {
            return Ok(true);
        }
        let chunk: Value = match serde_json::from_str(data) {
            Ok(chunk) => chunk,
            Err(_) => return Ok(false),
        };
        if let Some(error) = chunk.get("error") {
            let message = error
                .get("message")
                .and_then(Value::as_str)
                .map_or_else(|| error.to_string(), str::to_string);
            bail!("{message}");
        }
        if let Some(usage) = chunk.get("usage").filter(|u| u.is_object()) {
            let n = |k: &str| usage.get(k).and_then(Value::as_u64).unwrap_or(0);
            self.done.prompt_tokens = n("prompt_tokens");
            self.done.answer_tokens = n("completion_tokens");
        }
        let Some(choice) = chunk.get("choices").and_then(|c| c.get(0)) else {
            return Ok(false);
        };
        if let Some(reason) = choice.get("finish_reason").and_then(Value::as_str) {
            self.done.finish = reason.to_string();
        }
        let Some(delta) = choice.get("delta") else {
            return Ok(false);
        };
        for key in ["reasoning_content", "reasoning"] {
            if let Some(text) = delta.get(key).and_then(Value::as_str)
                && !text.is_empty()
            {
                self.done.reasoning.push_str(text);
                on(Delta::Thought(text.to_string()));
            }
        }
        if let Some(text) = delta.get("content").and_then(Value::as_str) {
            self.text(text, on);
        }
        if let Some(calls) = delta.get("tool_calls").and_then(Value::as_array) {
            for (n, call) in calls.iter().enumerate() {
                let index = call
                    .get("index")
                    .and_then(Value::as_u64)
                    .map_or(n, |i| i as usize);
                if self.tools.len() <= index {
                    self.tools.resize(index + 1, ToolRequest::default());
                }
                let tool = &mut self.tools[index];
                if let Some(id) = call.get("id").and_then(Value::as_str)
                    && !id.is_empty()
                {
                    tool.id = id.to_string();
                }
                if let Some(function) = call.get("function") {
                    if let Some(name) = function.get("name").and_then(Value::as_str) {
                        tool.name.push_str(name);
                    }
                    match function.get("arguments") {
                        Some(Value::String(args)) => tool.arguments.push_str(args),
                        // Some servers send the arguments as an object.
                        Some(args @ Value::Object(_)) => tool.arguments = args.to_string(),
                        _ => {}
                    }
                }
            }
        }
        Ok(false)
    }

    /// Text, with `<think>…</think>` sent as thinking.
    fn text(&mut self, text: &str, on: &mut dyn FnMut(Delta)) {
        self.held.push_str(text);
        loop {
            let tag = if self.thinking { "</think>" } else { "<think>" };
            if let Some(at) = self.held.find(tag) {
                let before: String = self.held.drain(..at).collect();
                self.held.drain(..tag.len());
                self.emit(before, on);
                self.thinking = !self.thinking;
                continue;
            }
            // Keep back what could be the start of the tag.
            let keep = (1..tag.len())
                .rev()
                .find(|&n| self.held.ends_with(&tag[..n]))
                .unwrap_or(0);
            let cut = self.held.len() - keep;
            let out: String = self.held.drain(..cut).collect();
            self.emit(out, on);
            break;
        }
    }

    fn emit(&mut self, text: String, on: &mut dyn FnMut(Delta)) {
        if text.is_empty() {
            return;
        }
        if self.thinking {
            self.done.reasoning.push_str(&text);
            on(Delta::Thought(text));
        } else {
            self.done.text.push_str(&text);
            on(Delta::Text(text));
        }
    }

    fn finish(mut self) -> Completion {
        let held = std::mem::take(&mut self.held);
        self.emit(held, &mut |_| {});
        self.done.tools = self
            .tools
            .into_iter()
            .filter(|t| !t.name.is_empty())
            .collect();
        self.done
    }
}

/// The body of a chat completion request.
pub fn request_body(model: &str, messages: &[Value], tools: &Value) -> Value {
    json!({
        "model": model,
        "messages": messages,
        "tools": tools,
        "stream": true,
        "stream_options": { "include_usage": true },
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(lines: &[&str]) -> (Completion, Vec<Delta>) {
        let mut stream = Stream::default();
        let mut deltas = Vec::new();
        for line in lines {
            if stream.line(line, &mut |d| deltas.push(d)).unwrap() {
                break;
            }
        }
        (stream.finish(), deltas)
    }

    #[test]
    fn reads_text_thinking_tool_calls_and_usage() {
        let (done, deltas) = run(&[
            r#"data: {"choices":[{"delta":{"reasoning_content":"Look first."}}]}"#,
            "",
            r#"data: {"choices":[{"delta":{"content":"Reading "}}]}"#,
            r#"data: {"choices":[{"delta":{"content":"it."}}]}"#,
            r#"data: {"choices":[{"delta":{"tool_calls":[{"index":0,"id":"c1","function":{"name":"read_file","arguments":"{\"pa"}}]}}]}"#,
            r#"data: {"choices":[{"delta":{"tool_calls":[{"index":0,"function":{"arguments":"th\":\"a.rs\"}"}}]}}]}"#,
            r#"data: {"choices":[{"delta":{"tool_calls":[{"index":1,"id":"c2","function":{"name":"list_files","arguments":"{}"}}]},"finish_reason":"tool_calls"}]}"#,
            r#"data: {"choices":[],"usage":{"prompt_tokens":120,"completion_tokens":30}}"#,
            "data: [DONE]",
            r#"data: {"choices":[{"delta":{"content":"after the end"}}]}"#,
        ]);
        assert_eq!(done.text, "Reading it.");
        assert_eq!(done.reasoning, "Look first.");
        assert_eq!(
            done.tools,
            [
                ToolRequest {
                    id: "c1".into(),
                    name: "read_file".into(),
                    arguments: r#"{"path":"a.rs"}"#.into()
                },
                ToolRequest {
                    id: "c2".into(),
                    name: "list_files".into(),
                    arguments: "{}".into()
                },
            ]
        );
        assert_eq!(done.finish, "tool_calls");
        assert_eq!((done.prompt_tokens, done.answer_tokens), (120, 30));
        assert_eq!(deltas[0], Delta::Thought("Look first.".into()));
    }

    #[test]
    fn think_tags_in_the_text_are_thinking_even_split_across_chunks() {
        let (done, deltas) = run(&[
            r#"data: {"choices":[{"delta":{"content":"<thi"}}]}"#,
            r#"data: {"choices":[{"delta":{"content":"nk>hmm</th"}}]}"#,
            r#"data: {"choices":[{"delta":{"content":"ink>Done <b>"}}]}"#,
        ]);
        assert_eq!(done.reasoning, "hmm");
        assert_eq!(done.text, "Done <b>");
        assert_eq!(
            deltas,
            [Delta::Thought("hmm".into()), Delta::Text("Done <b>".into())]
        );
    }

    #[test]
    fn an_error_in_the_stream_ends_it() {
        let mut stream = Stream::default();
        let err = stream
            .line(
                r#"data: {"error":{"message":"model overloaded"}}"#,
                &mut |_| {},
            )
            .unwrap_err();
        assert_eq!(err.to_string(), "model overloaded");
    }

    #[test]
    fn lists_chat_models_from_openai_and_ollama_answers() {
        let openai =
            r#"{"object":"list","data":[{"id":"glm-5.3"},{"id":"bge-m3"},{"id":"kolibri-1"}]}"#;
        assert_eq!(parse_models(openai).unwrap(), ["glm-5.3", "kolibri-1"]);
        assert!(parse_models("{}").is_err());
        // Organization prefixes, and lists that say what a model is for.
        let listed = r#"{"data":[
            {"id":"BAAI/bge-m3"},
            {"id":"zai-org/GLM-5.3-Flash"},
            {"id":"m2-bert-80M-retrieval","type":"embedding"},
            {"id":"mistral-ocr-latest","capabilities":{"completion_chat":false}},
            {"id":"some/image-model","architecture":{"output_modalities":["image"]}},
            {"id":"lmstudio-thing","type":"llm"}
        ]}"#;
        assert_eq!(
            parse_models(listed).unwrap(),
            ["zai-org/GLM-5.3-Flash", "lmstudio-thing"]
        );
    }

    #[test]
    fn each_model_is_listed_once() {
        let listed: Vec<String> = [
            "Qwen/Qwen4-35B-A3B",
            "qwen/qwen4-35b-a3b",
            "z-ai/glm-5.3",
            "z-ai/glm-5.3-flash",
            "zai-org/GLM-5.3",
            "zai-org/GLM-5.3-Flash",
            "Aleph-Alpha/Kolibri-1",
        ]
        .map(String::from)
        .into();
        assert_eq!(
            one_spelling(listed.clone(), ""),
            [
                "Qwen/Qwen4-35B-A3B",
                "z-ai/glm-5.3",
                "z-ai/glm-5.3-flash",
                "Aleph-Alpha/Kolibri-1"
            ]
        );
        // The spelling in settings, where the first one was.
        assert_eq!(
            one_spelling(listed, "zai-org/GLM-5.3-Flash"),
            [
                "Qwen/Qwen4-35B-A3B",
                "z-ai/glm-5.3",
                "zai-org/GLM-5.3-Flash",
                "Aleph-Alpha/Kolibri-1"
            ]
        );
    }

    #[test]
    fn says_what_an_api_error_means() {
        assert_eq!(
            error_message(401, r#"{"error":{"message":"invalid token"}}"#),
            "HTTP 401 (check the API key): invalid token"
        );
        assert_eq!(error_message(500, ""), "HTTP 500");
        assert_eq!(
            error_message(404, r#"{"detail":"Not Found"}"#),
            "HTTP 404 (check base_url and the model): Not Found"
        );
    }

    #[test]
    fn offers_ollama_then_your_own() {
        let own = vec![
            AiProvider {
                name: "Hetzner".into(),
                base_url: "https://inference.hetzner.com/v1".into(),
                api_key_env: "HETZNER_INFERENCE_TOKEN".into(),
                ..Default::default()
            },
            AiProvider {
                name: "No URL".into(),
                ..Default::default()
            },
        ];
        let list = providers_with(&own, &["gpu-box".to_string()], true);
        let names: Vec<(&str, &str)> = list
            .iter()
            .map(|p| (p.name.as_str(), p.base_url.as_str()))
            .collect();
        assert_eq!(
            names,
            [
                ("Ollama", "http://localhost:11434/v1"),
                ("Ollama (gpu-box)", "http://gpu-box:11434/v1"),
                ("Hetzner", "https://inference.hetzner.com/v1"),
            ]
        );
        assert!(providers_with(&own, &[], false)[0].name == "Hetzner");
    }

    #[test]
    fn keys_are_kept_by_provider_name() {
        let text = with_key("", "Hetzner", " hk-1 ").unwrap();
        assert!(text.starts_with("# API keys"), "{text}");
        assert_eq!(key_in(&text, "Hetzner").as_deref(), Some("hk-1"));
        let text = with_key(&text, "My Box", "mb").unwrap();
        assert_eq!(key_in(&text, "My Box").as_deref(), Some("mb"));
        let text = with_key(&text, "Hetzner", "").unwrap();
        assert_eq!(key_in(&text, "Hetzner"), None);
        assert_eq!(key_in(&text, "My Box").as_deref(), Some("mb"));
    }

    #[test]
    fn the_key_comes_from_the_variable_or_the_command() {
        let provider = AiProvider {
            name: "X".into(),
            api_key_env: "DEVIXAR_TEST_NO_SUCH_KEY_VAR".into(),
            ..Default::default()
        };
        let err = provider.key().unwrap_err().to_string();
        assert!(
            err.contains("DEVIXAR_TEST_NO_SUCH_KEY_VAR is not set"),
            "{err}"
        );
        if cfg!(unix) {
            let provider = AiProvider {
                api_key_command: "echo ' sk-123 '".into(),
                api_key: "ignored".into(),
                ..Default::default()
            };
            assert_eq!(provider.key().unwrap(), "sk-123");
        }
        assert_eq!(AiProvider::default().key().unwrap(), "");
    }
}
