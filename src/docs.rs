//! Offline documentation from DevDocs (devdocs.io, MPL-2.0 and the
//! upstream projects' licenses). Docsets are downloaded once into the data
//! folder, read without a network, and refreshed in the background when
//! DevDocs publishes a newer build.
//!
//! On disk, per docset: `meta.json`, `index.json` (as published), and the
//! pages as `pages.bin` + `pages.idx` so a page loads without parsing the
//! whole database.

use std::collections::HashMap;
use std::io::{Read as _, Seek as _, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use anyhow::{Context as _, Result, anyhow};
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::text::TextView;
use gpui_kit::component::{ActiveTheme as _, Disableable as _, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use serde::{Deserialize, Serialize};

use crate::languages::Languages;
use crate::settings::{Settings, docs_dir};

// ------------------------------------------------------------ options

/// A web search for when the offline docs do not have it: `{query}` in the
/// URL is replaced by the search text.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct WebSearch {
    pub name: String,
    pub url: String,
}

impl WebSearch {
    fn new(name: &str, url: &str) -> Self {
        Self {
            name: name.into(),
            url: url.into(),
        }
    }

    pub fn url_for(&self, query: &str) -> String {
        self.url.replace("{query}", &url_encode(query))
    }
}

fn url_encode(text: &str) -> String {
    let mut out = String::new();
    for byte in text.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(byte as char)
            }
            _ => out.push_str(&format!("%{byte:02X}")),
        }
    }
    out
}

/// The official reference's search for a language.
pub fn language_web(language: &str) -> Vec<WebSearch> {
    let mdn = WebSearch::new(
        "MDN",
        "https://developer.mozilla.org/en-US/search?q={query}",
    );
    match language {
        "php" => vec![WebSearch::new(
            "PHP Manual",
            "https://www.php.net/search.php?pattern={query}",
        )],
        "javascript" | "typescript" | "tsx" | "css" | "scss" | "sass" | "html" => vec![mdn],
        "python" => vec![WebSearch::new(
            "Python Docs",
            "https://docs.python.org/3/search.html?q={query}",
        )],
        "go" => vec![WebSearch::new(
            "Go Packages",
            "https://pkg.go.dev/search?q={query}",
        )],
        "rust" => vec![
            WebSearch::new("Rust std", "https://doc.rust-lang.org/std/?search={query}"),
            WebSearch::new("docs.rs", "https://docs.rs/releases/search?query={query}"),
        ],
        "ruby" => vec![WebSearch::new(
            "Ruby Docs",
            "https://ruby-doc.org/search.html?q={query}",
        )],
        "java" => vec![WebSearch::new(
            "Java SE",
            "https://docs.oracle.com/search/?q={query}&category=java",
        )],
        "kotlin" => vec![WebSearch::new(
            "Kotlin",
            "https://kotlinlang.org/docs/home.html?q={query}&s=full",
        )],
        "swift" => vec![WebSearch::new(
            "Apple Developer",
            "https://developer.apple.com/search/?q={query}",
        )],
        "sql" => vec![WebSearch::new(
            "PostgreSQL",
            "https://www.postgresql.org/search/?u=%2Fdocs%2Fcurrent%2F&q={query}",
        )],
        "bash" => vec![WebSearch::new(
            "explainshell",
            "https://explainshell.com/explain?cmd={query}",
        )],
        "twig" => vec![WebSearch::new(
            "Twig",
            "https://twig.symfony.com/doc/3.x/search.html?q={query}",
        )],
        "dockerfile" => vec![WebSearch::new(
            "Docker Docs",
            "https://docs.docker.com/search/?q={query}",
        )],
        _ => Vec::new(),
    }
}

/// A framework's API or docs search.
pub fn framework_web(framework: crate::frameworks::Framework) -> Vec<WebSearch> {
    use crate::frameworks::Framework;
    match framework {
        Framework::Drupal => vec![WebSearch::new(
            "Drupal API",
            "https://api.drupal.org/api/drupal/11.x/search/{query}",
        )],
        Framework::Laravel => vec![WebSearch::new(
            "Laravel API",
            "https://api.laravel.com/docs/12.x/search.html?search={query}",
        )],
        Framework::Symfony => vec![WebSearch::new(
            "Symfony",
            "https://symfony.com/search?q={query}",
        )],
        Framework::WordPress => vec![WebSearch::new(
            "WordPress Developer",
            "https://developer.wordpress.org/?s={query}",
        )],
        Framework::NextJs => vec![WebSearch::new(
            "Next.js",
            "https://nextjs.org/docs?search={query}",
        )],
    }
}

/// `.devixar/docs.toml`: the project's own documentation choices.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct ProjectDocs {
    /// Docsets ranked first everywhere in the project (and recommended).
    pub docsets: Vec<String>,
    /// Extra web searches, such as an internal wiki.
    pub web: Vec<WebSearch>,
}

pub fn project_docs_path(root: &Path) -> PathBuf {
    root.join(format!(".{}", crate::APP_NAME)).join("docs.toml")
}

impl ProjectDocs {
    /// The project's file, or nothing; a file that does not parse is logged.
    pub fn load(root: &Path) -> Self {
        let Ok(text) = std::fs::read_to_string(project_docs_path(root)) else {
            return Self::default();
        };
        toml::from_str(&text).unwrap_or_else(|err| {
            log::warn!("docs.toml: {err}");
            Self::default()
        })
    }
}

pub const PROJECT_DOCS_TEMPLATE: &str = "# Documentation for this project, in the Documentation tool window (Alt+8).\n\
\n\
# DevDocs docsets ranked first in this project, and offered for download.\n\
# Slugs as on devdocs.io; \"symfony\" means the newest symfony~X.Y.\n\
docsets = []\n\
\n\
# Web searches next to the results; {query} is the search text.\n\
# [[web]]\n\
# name = \"Team wiki\"\n\
# url = \"https://wiki.example.com/search?q={query}\"\n";

/// A language's docsets: settings.toml's `[docs.languages]`, else built in.
pub fn language_docsets(language: &str, cx: &App) -> Vec<String> {
    if let Some(mine) = Settings::global(cx).docs.languages.get(language) {
        return mine.clone();
    }
    Languages::global(cx)
        .get(language)
        .map(|l| l.docsets.clone())
        .unwrap_or_default()
}

// ------------------------------------------------------------------ data

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
pub struct CatalogEntry {
    pub name: String,
    pub slug: String,
    #[serde(default)]
    pub version: String,
    #[serde(default)]
    pub release: String,
    #[serde(default)]
    pub mtime: u64,
    #[serde(default)]
    pub db_size: u64,
}

impl CatalogEntry {
    pub fn title(&self) -> String {
        if self.version.is_empty() {
            self.name.clone()
        } else {
            format!("{} {}", self.name, self.version)
        }
    }
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
pub struct Meta {
    pub slug: String,
    pub name: String,
    #[serde(default)]
    pub release: String,
    pub mtime: u64,
    #[serde(default)]
    pub size: u64,
}

#[derive(Clone, Debug, Deserialize)]
pub struct Entry {
    pub name: String,
    pub path: String,
    #[serde(default, rename = "type")]
    pub kind: String,
}

#[derive(Deserialize)]
struct IndexFile {
    entries: Vec<Entry>,
}

/// Page path to (offset, length) in `pages.bin`.
type PageIndex = Arc<HashMap<String, (u64, u32)>>;

pub struct Docset {
    pub meta: Meta,
    pub entries: Vec<Entry>,
    /// Lowercased names, for search.
    lower: Vec<String>,
    pages: std::sync::Mutex<Option<PageIndex>>,
}

#[derive(Default, Deserialize, Serialize)]
struct State {
    last_check: u64,
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

fn slug_dir(slug: &str) -> PathBuf {
    docs_dir().join(slug.replace(['/', '\\'], "_"))
}

impl Docset {
    fn load(dir: &Path) -> Result<Self> {
        let meta: Meta = serde_json::from_slice(&std::fs::read(dir.join("meta.json"))?)?;
        let index: IndexFile = serde_json::from_slice(&std::fs::read(dir.join("index.json"))?)?;
        let lower = index
            .entries
            .iter()
            .map(|e| e.name.to_lowercase())
            .collect();
        Ok(Self {
            meta,
            entries: index.entries,
            lower,
            pages: Default::default(),
        })
    }

    fn page_index(&self) -> Result<PageIndex> {
        let mut cached = self.pages.lock().unwrap();
        if let Some(index) = cached.as_ref() {
            return Ok(index.clone());
        }
        let bytes = std::fs::read(slug_dir(&self.meta.slug).join("pages.idx"))?;
        let index: PageIndex = Arc::new(serde_json::from_slice(&bytes)?);
        *cached = Some(index.clone());
        Ok(index)
    }

    /// The HTML of a page; `path` may carry a `#fragment`.
    pub fn page(&self, path: &str) -> Result<String> {
        let key = path.split('#').next().unwrap_or(path);
        let index = self.page_index()?;
        let (offset, len) = *index
            .get(key)
            .ok_or_else(|| anyhow!("page {key} not found"))?;
        let mut file = std::fs::File::open(slug_dir(&self.meta.slug).join("pages.bin"))?;
        file.seek(SeekFrom::Start(offset))?;
        let mut buf = vec![0; len as usize];
        file.read_exact(&mut buf)?;
        Ok(String::from_utf8_lossy(&buf).into_owned())
    }

    pub fn has_page(&self, path: &str) -> bool {
        let key = path.split('#').next().unwrap_or(path);
        self.page_index().is_ok_and(|i| i.contains_key(key))
    }
}

/// Elements an anchor can sit inside; the section starts at the block
/// around them instead.
const INLINE_TAGS: &[&str] = &[
    "a", "span", "code", "em", "strong", "b", "i", "var", "kbd", "samp", "tt",
];
const BLOCK_TAGS: &[&str] = &[
    "p",
    "dt",
    "dd",
    "li",
    "h1",
    "h2",
    "h3",
    "h4",
    "h5",
    "h6",
    "div",
    "section",
    "article",
    "details",
    "summary",
    "pre",
    "tr",
    "td",
    "th",
    "table",
    "blockquote",
    "dl",
    "ul",
    "ol",
];

fn tag_name(tag: &str) -> &str {
    let name = tag.trim_start_matches('<');
    let end = name
        .find(|c: char| !c.is_ascii_alphanumeric())
        .unwrap_or(name.len());
    &name[..end]
}

fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && let Some(hex) = s.get(i + 1..i + 3)
            && let Ok(b) = u8::from_str_radix(hex, 16)
        {
            out.push(b);
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Where the element with `id` (or `name`) `fragment` starts in `html`.
fn anchor_start(html: &str, fragment: &str) -> Option<usize> {
    for attr in ["id", "name"] {
        for quote in ['"', '\''] {
            let needle = format!("{attr}={quote}{fragment}{quote}");
            let mut from = 0;
            while let Some(i) = html[from..].find(&needle) {
                let at = from + i;
                if at > 0 && html.as_bytes()[at - 1].is_ascii_whitespace() {
                    return html[..at].rfind('<');
                }
                from = at + needle.len();
            }
        }
    }
    None
}

/// The page from the element a `#fragment` names, so a looked-up entry is
/// at the top. `None` when the anchor is missing or already at the top.
pub fn section_from(html: &str, fragment: &str) -> Option<String> {
    if fragment.is_empty() {
        return None;
    }
    let decoded = percent_decode(fragment);
    let mut start = anchor_start(html, fragment).or_else(|| anchor_start(html, &decoded))?;
    if INLINE_TAGS.contains(&tag_name(&html[start..])) {
        // Walk back to the block element the anchor sits in.
        let mut pos = start;
        while let Some(open) = html[..pos].rfind('<') {
            let name = tag_name(&html[open..]);
            if BLOCK_TAGS.contains(&name) {
                start = open;
                break;
            }
            if start - open > 4000 {
                break;
            }
            pos = open;
        }
    }
    // Nothing worth skipping before it: show the whole page.
    let mut in_tag = false;
    let visible_before = html[..start]
        .chars()
        .filter(|&c| {
            match c {
                '<' => in_tag = true,
                '>' => {
                    in_tag = false;
                    return false;
                }
                _ => {}
            }
            !in_tag && !c.is_whitespace()
        })
        .take(3)
        .count();
    if visible_before < 3 {
        return None;
    }
    Some(html[start..].to_string())
}

pub fn load_installed() -> Vec<Arc<Docset>> {
    let mut sets = Vec::new();
    if let Ok(entries) = std::fs::read_dir(docs_dir()) {
        for entry in entries.flatten() {
            if entry.path().join("meta.json").exists() {
                match Docset::load(&entry.path()) {
                    Ok(set) => sets.push(Arc::new(set)),
                    Err(err) => log::warn!("docset {}: {err:#}", entry.path().display()),
                }
            }
        }
    }
    sets.sort_by(|a, b| a.meta.name.cmp(&b.meta.name));
    sets
}

// ------------------------------------------------------------- network

pub(crate) fn get(url: &str, limit: u64) -> Result<Vec<u8>> {
    // ureq has no timeouts by default: a server that stops answering would
    // hang the download for good. These end only a stall, never a slow but
    // steady download.
    let call = || {
        ureq::get(url)
            .config()
            .timeout_connect(Some(std::time::Duration::from_secs(15)))
            // DevDocs answers within a second; a stall is cut short and
            // asked again below.
            .timeout_recv_response(Some(std::time::Duration::from_secs(10)))
            .timeout_per_read(Some(std::time::Duration::from_secs(60)))
            .build()
            .header(
                "User-Agent",
                concat!(env!("CARGO_PKG_NAME"), "/", env!("CARGO_PKG_VERSION")),
            )
            .call()
    };
    // documents.devdocs.io now and then leaves a first request unanswered;
    // asked again, it answers at once.
    let mut response = call();
    for _ in 0..2 {
        if !matches!(response, Err(ureq::Error::Timeout(_))) {
            break;
        }
        response = call();
    }
    let mut response = response.with_context(|| format!("GET {url}"))?;
    Ok(response
        .body_mut()
        .with_config()
        .limit(limit)
        .read_to_vec()?)
}

pub fn fetch_catalog(url: &str) -> Result<Vec<CatalogEntry>> {
    let bytes = get(url, 64 * 1024 * 1024)?;
    let catalog: Vec<CatalogEntry> = serde_json::from_slice(&bytes)?;
    let _ = std::fs::create_dir_all(docs_dir());
    let _ = std::fs::write(docs_dir().join("catalog.json"), &bytes);
    Ok(catalog)
}

pub fn cached_catalog() -> Vec<CatalogEntry> {
    std::fs::read(docs_dir().join("catalog.json"))
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default()
}

/// "python" means the newest "python~X.Y" in the catalog.
pub fn resolve<'a>(catalog: &'a [CatalogEntry], name: &str) -> Option<&'a CatalogEntry> {
    catalog.iter().find(|e| e.slug == name).or_else(|| {
        let prefix = format!("{name}~");
        catalog.iter().find(|e| e.slug.starts_with(&prefix))
    })
}

/// Downloads one docset and writes it in the local format.
pub fn install(entry: &CatalogEntry, documents_url: &str) -> Result<()> {
    let base = documents_url.trim_end_matches('/');
    let index = get(
        &format!("{base}/{}/index.json?{}", entry.slug, entry.mtime),
        64 * 1024 * 1024,
    )?;
    serde_json::from_slice::<IndexFile>(&index).context("index.json")?;
    let db = get(
        &format!("{base}/{}/db.json?{}", entry.slug, entry.mtime),
        1024 * 1024 * 1024,
    )?;
    let pages: serde_json::Map<String, serde_json::Value> =
        serde_json::from_slice(&db).context("db.json")?;
    drop(db);

    let dir = slug_dir(&entry.slug);
    let tmp = dir.with_extension("partial");
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp)?;
    let mut bin = Vec::new();
    let mut idx: HashMap<String, (u64, u32)> = HashMap::with_capacity(pages.len());
    for (path, html) in pages {
        let html = html.as_str().unwrap_or_default();
        idx.insert(path, (bin.len() as u64, html.len() as u32));
        bin.extend_from_slice(html.as_bytes());
    }
    std::fs::write(tmp.join("pages.bin"), &bin)?;
    std::fs::write(tmp.join("pages.idx"), serde_json::to_vec(&idx)?)?;
    std::fs::write(tmp.join("index.json"), &index)?;
    let meta = Meta {
        slug: entry.slug.clone(),
        name: entry.title(),
        release: entry.release.clone(),
        mtime: entry.mtime,
        size: bin.len() as u64,
    };
    std::fs::write(tmp.join("meta.json"), serde_json::to_vec_pretty(&meta)?)?;
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::rename(&tmp, &dir)?;
    Ok(())
}

pub fn uninstall(slug: &str) -> Result<()> {
    std::fs::remove_dir_all(slug_dir(slug))?;
    Ok(())
}

/// Resolves a link inside a page relative to that page's path.
pub fn resolve_link(current: &str, href: &str) -> String {
    if let Some(fragment) = href.strip_prefix('#') {
        let page = current.split('#').next().unwrap_or(current);
        return format!("{page}#{fragment}");
    }
    let mut parts: Vec<&str> = current.split('#').next().unwrap_or("").split('/').collect();
    parts.pop();
    for segment in href.split('/') {
        match segment {
            ".." => {
                parts.pop();
            }
            "." | "" => {}
            s => parts.push(s),
        }
    }
    parts.join("/")
}

// ------------------------------------------------------------------ search

#[derive(Clone)]
pub struct Hit {
    pub set: Arc<Docset>,
    pub entry: usize,
}

/// Exact, then prefix, then substring matches; preferred docsets first.
pub fn search(sets: &[Arc<Docset>], preferred: &[String], query: &str, limit: usize) -> Vec<Hit> {
    let query = query.trim().to_lowercase();
    if query.is_empty() {
        return Vec::new();
    }
    let mut scored: Vec<(u32, usize, Hit)> = Vec::new();
    for set in sets {
        let rank = preferred
            .iter()
            .position(|p| set.meta.slug == *p || set.meta.slug.starts_with(&format!("{p}~")))
            .map_or(100, |i| i as u32);
        for (ix, name) in set.lower.iter().enumerate() {
            let score = if *name == query {
                0
            } else if name.starts_with(&query) {
                1
            } else if name
                .split(['.', ':', ' ', '\\', '/', '-', '_'])
                .any(|part| part.starts_with(&query))
            {
                2
            } else if name.contains(&query) {
                3
            } else {
                continue;
            };
            scored.push((
                score * 1000 + rank,
                name.len(),
                Hit {
                    set: set.clone(),
                    entry: ix,
                },
            ));
        }
    }
    scored.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.cmp(&b.1)));
    scored.truncate(limit);
    scored.into_iter().map(|(_, _, hit)| hit).collect()
}

// ------------------------------------------------------------------- panel

enum View {
    Results,
    Page {
        set: Arc<Docset>,
        path: String,
        title: String,
        html: SharedString,
        /// The page from the entry's own element on, when the path has a
        /// `#fragment` that is not at the top of the page.
        section: Option<SharedString>,
        whole: bool,
    },
    Manager,
}

pub struct DocsPanel {
    sets: Arc<Vec<Arc<Docset>>>,
    catalog: Arc<Vec<CatalogEntry>>,
    query: Entity<InputState>,
    hits: Vec<Hit>,
    /// Ranked first in results: the active file's language's docsets, then
    /// the project's frameworks'.
    preferred: Vec<String>,
    language_docsets: Vec<String>,
    /// The docsets of the frameworks the project is built on and docs.toml's.
    project_docsets: Vec<String>,
    /// Web searches for the active language and the project.
    language_web: Vec<WebSearch>,
    project_web: Vec<WebSearch>,
    view: View,
    history: Vec<(Arc<Docset>, String)>,
    busy: Option<SharedString>,
    error: Option<SharedString>,
    link_tx: smol::channel::Sender<String>,
    scroll_handle: UniformListScrollHandle,
    focus_handle: FocusHandle,
    _tasks: Vec<Task<()>>,
    work: Task<()>,
    _subscription: Subscription,
}

impl Focusable for DocsPanel {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.query.focus_handle(cx)
    }
}

impl DocsPanel {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let query = cx.new(|cx| InputState::new(window, cx).placeholder("Search documentation"));
        let subscription = cx.subscribe_in(
            &query,
            window,
            |this, _, event: &InputEvent, window, cx| match event {
                InputEvent::Change => this.run_search(cx),
                InputEvent::PressEnter { .. } => {
                    if let Some(hit) = this.hits.first().cloned() {
                        this.open_hit(&hit, window, cx);
                    }
                }
                _ => {}
            },
        );
        let (link_tx, link_rx) = smol::channel::unbounded::<String>();
        let links = cx.spawn_in(window, async move |this, cx| {
            while let Ok(href) = link_rx.recv().await {
                if this
                    .update_in(cx, |this, window, cx| this.follow_link(&href, window, cx))
                    .is_err()
                {
                    break;
                }
            }
        });
        let mut this = Self {
            sets: Arc::new(Vec::new()),
            catalog: Arc::new(cached_catalog()),
            query,
            hits: Vec::new(),
            preferred: Vec::new(),
            language_docsets: Vec::new(),
            project_docsets: Vec::new(),
            language_web: Vec::new(),
            project_web: Vec::new(),
            view: View::Results,
            history: Vec::new(),
            busy: None,
            error: None,
            link_tx,
            scroll_handle: UniformListScrollHandle::new(),
            focus_handle: cx.focus_handle(),
            _tasks: vec![links],
            work: Task::ready(()),
            _subscription: subscription,
        };
        this.reload(cx);
        this.maybe_auto_update(window, cx);
        this
    }

    /// Names of the installed docsets, with their versions.
    pub fn installed_names(&self) -> Vec<String> {
        self.sets
            .iter()
            .map(|set| match set.meta.release.as_str() {
                "" => set.meta.name.clone(),
                release => format!("{} {release}", set.meta.name),
            })
            .collect()
    }

    pub fn status(&self) -> Option<SharedString> {
        self.busy.clone()
    }

    fn reload(&mut self, cx: &mut Context<Self>) {
        let task = cx.spawn(async move |this, cx| {
            let sets = cx.background_spawn(async move { load_installed() }).await;
            _ = this.update(cx, |this, cx| {
                this.sets = Arc::new(sets);
                this.run_search(cx);
            });
        });
        self._tasks.push(task);
    }

    pub fn set_language_hint(&mut self, language: &str, cx: &mut Context<Self>) {
        self.language_docsets = language_docsets(language, cx);
        self.language_web = language_web(language);
        self.update_preferred(cx);
        cx.notify();
    }

    /// The project's docsets and web searches: its frameworks' (Laravel,
    /// Next.js, …) and `.devixar/docs.toml`'s.
    pub fn set_project_docs(
        &mut self,
        docsets: Vec<String>,
        web: Vec<WebSearch>,
        cx: &mut Context<Self>,
    ) {
        self.project_web = web;
        if docsets != self.project_docsets {
            self.project_docsets = docsets;
            self.update_preferred(cx);
        }
        cx.notify();
    }

    /// The web searches to offer: the project's, then the language's.
    fn web_searches(&self) -> Vec<WebSearch> {
        let mut all = self.project_web.clone();
        for web in &self.language_web {
            if !all.contains(web) {
                all.push(web.clone());
            }
        }
        all
    }

    fn update_preferred(&mut self, cx: &mut Context<Self>) {
        let mut preferred = self.language_docsets.clone();
        for docset in &self.project_docsets {
            if !preferred.contains(docset) {
                preferred.push(docset.clone());
            }
        }
        if preferred != self.preferred {
            self.preferred = preferred;
            self.run_search(cx);
        }
    }

    pub fn search(&mut self, query: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.query.update(cx, |input, cx| {
            input.set_value(query.to_string(), window, cx)
        });
        self.view = View::Results;
        self.run_search(cx);
        // Open an exact match directly, like Quick Documentation.
        if let Some(hit) = self.hits.first().cloned()
            && hit.set.lower[hit.entry] == query.to_lowercase()
        {
            self.open_hit(&hit, window, cx);
        }
    }

    fn run_search(&mut self, cx: &mut Context<Self>) {
        let query = self.query.read(cx).value().to_string();
        self.hits = search(&self.sets, &self.preferred, &query, 300);
        if !query.is_empty() && matches!(self.view, View::Page { .. }) {
            self.view = View::Results;
        }
        self.scroll_handle.scroll_to_item(0, ScrollStrategy::Top);
        cx.notify();
    }

    fn open_hit(&mut self, hit: &Hit, window: &mut Window, cx: &mut Context<Self>) {
        let entry = &hit.set.entries[hit.entry];
        let (path, title) = (entry.path.clone(), entry.name.clone());
        self.open_page(hit.set.clone(), path, title, window, cx);
    }

    fn open_page(
        &mut self,
        set: Arc<Docset>,
        path: String,
        title: String,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let View::Page { set, path, .. } = &self.view {
            self.history.push((set.clone(), path.clone()));
        }
        let load_set = set.clone();
        let load_path = path.clone();
        self.work = cx.spawn(async move |this, cx| {
            let html = cx
                .background_spawn(async move {
                    let html = load_set.page(&load_path)?;
                    let section = load_path
                        .split_once('#')
                        .and_then(|(_, f)| section_from(&html, f));
                    anyhow::Ok((html, section))
                })
                .await;
            _ = this.update(cx, |this, cx| {
                match html {
                    Ok((html, section)) => {
                        this.view = View::Page {
                            set,
                            path,
                            title,
                            html: html.into(),
                            section: section.map(Into::into),
                            whole: false,
                        };
                        this.error = None;
                    }
                    Err(err) => this.error = Some(format!("{err:#}").into()),
                }
                cx.notify();
            });
        });
    }

    fn follow_link(&mut self, href: &str, window: &mut Window, cx: &mut Context<Self>) {
        if href.starts_with("http://")
            || href.starts_with("https://")
            || href.starts_with("mailto:")
        {
            cx.open_url(href);
            return;
        }
        let View::Page { set, path, .. } = &self.view else {
            return;
        };
        let set = set.clone();
        let target = resolve_link(path, href);
        if set.has_page(&target) {
            let title = target
                .rsplit('/')
                .next()
                .unwrap_or(&target)
                .split('#')
                .next()
                .unwrap_or("")
                .to_string();
            self.open_page(set, target, title, window, cx);
        } else {
            // Another docset or an unknown page: open it on devdocs.io.
            cx.open_url(&format!("https://devdocs.io/{}/{}", set.meta.slug, target));
        }
    }

    fn back(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.history.pop() {
            Some((set, path)) => {
                let title = path.clone();
                self.open_page(set, path, title, window, cx);
                // `open_page` pushed the page we are leaving; drop it.
                self.history.pop();
            }
            None => {
                self.view = View::Results;
                cx.notify();
            }
        }
    }

    // ------------------------------------------------------- downloads

    fn recommended(&self, cx: &App) -> Vec<String> {
        let mut names: Vec<String> = self.project_docsets.clone();
        for language in Languages::global(cx).all() {
            for docset in &language_docsets(&language.id, cx) {
                if !names.contains(docset) {
                    names.push(docset.clone());
                }
            }
        }
        names
    }

    pub fn show_manager(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        self.view = View::Manager;
        if self.catalog.is_empty() {
            self.refresh_catalog(cx);
        }
        cx.notify();
    }

    fn refresh_catalog(&mut self, cx: &mut Context<Self>) {
        let url = Settings::global(cx).docs.catalog_url.clone();
        self.busy = Some("Fetching DevDocs catalog…".into());
        self.work = cx.spawn(async move |this, cx| {
            let result = smol::unblock(move || fetch_catalog(&url)).await;
            _ = this.update(cx, |this, cx| {
                this.busy = None;
                match result {
                    Ok(catalog) => this.catalog = Arc::new(catalog),
                    Err(err) => this.error = Some(format!("{err:#}").into()),
                }
                cx.notify();
            });
        });
        cx.notify();
    }

    /// Installs or updates the given slugs, one after another.
    fn install_slugs(&mut self, slugs: Vec<String>, cx: &mut Context<Self>) {
        let settings = Settings::global(cx).docs.clone();
        let mut catalog = self.catalog.clone();
        self.busy = Some("Preparing download…".into());
        cx.notify();
        self.work = cx.spawn(async move |this, cx| {
            if catalog.is_empty() {
                let url = settings.catalog_url.clone();
                match smol::unblock(move || fetch_catalog(&url)).await {
                    Ok(fresh) => {
                        catalog = Arc::new(fresh);
                        let c = catalog.clone();
                        _ = this.update(cx, |this, _| this.catalog = c);
                    }
                    Err(err) => {
                        _ = this.update(cx, |this, cx| {
                            this.busy = None;
                            this.error = Some(format!("{err:#}").into());
                            cx.notify();
                        });
                        return;
                    }
                }
            }
            let entries: Vec<CatalogEntry> = slugs
                .iter()
                .filter_map(|s| resolve(&catalog, s).cloned())
                .collect();
            let total = entries.len();
            let mut failures = Vec::new();
            for (ix, entry) in entries.into_iter().enumerate() {
                let label = format!("Downloading {} ({}/{total})…", entry.title(), ix + 1);
                _ = this.update(cx, |this, cx| {
                    this.busy = Some(label.into());
                    cx.notify();
                });
                let url = settings.documents_url.clone();
                let name = entry.title();
                if let Err(err) = smol::unblock(move || install(&entry, &url)).await {
                    log::warn!("docs: {name}: {err:#}");
                    failures.push(format!("{name}: {err:#}"));
                }
            }
            let _ = std::fs::write(
                docs_dir().join("state.json"),
                serde_json::to_vec(&State { last_check: now() }).unwrap_or_default(),
            );
            _ = this.update(cx, |this, cx| {
                this.busy = None;
                this.error = (!failures.is_empty()).then(|| failures.join("\n").into());
                this.reload(cx);
                cx.notify();
            });
        });
    }

    /// Re-downloads installed docsets that DevDocs has rebuilt.
    pub fn update_all(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        let settings = Settings::global(cx).docs.clone();
        let installed: Vec<Meta> = self.sets.iter().map(|s| s.meta.clone()).collect();
        if installed.is_empty() {
            return;
        }
        self.busy = Some("Checking for documentation updates…".into());
        cx.notify();
        let task = cx.spawn(async move |this, cx| {
            let url = settings.catalog_url.clone();
            let Ok(catalog) = smol::unblock(move || fetch_catalog(&url)).await else {
                _ = this.update(cx, |this, cx| {
                    this.busy = None;
                    cx.notify();
                });
                return;
            };
            let outdated: Vec<String> = installed
                .iter()
                .filter(|m| {
                    catalog
                        .iter()
                        .any(|e| e.slug == m.slug && e.mtime > m.mtime)
                })
                .map(|m| m.slug.clone())
                .collect();
            _ = this.update(cx, |this, cx| {
                this.catalog = Arc::new(catalog);
                this.busy = None;
                if outdated.is_empty() {
                    let _ = std::fs::write(
                        docs_dir().join("state.json"),
                        serde_json::to_vec(&State { last_check: now() }).unwrap_or_default(),
                    );
                } else {
                    this.install_slugs(outdated, cx);
                }
                cx.notify();
            });
        });
        self._tasks.push(task);
    }

    fn maybe_auto_update(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let settings = Settings::global(cx).docs.clone();
        if !settings.auto_update {
            return;
        }
        let state: State = std::fs::read(docs_dir().join("state.json"))
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default();
        let due =
            now().saturating_sub(state.last_check) > settings.update_interval_days.max(1) * 86_400;
        if !due {
            return;
        }
        // Give startup a moment, then check.
        let task = cx.spawn_in(window, async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_secs(20))
                .await;
            _ = this.update_in(cx, |this, window, cx| this.update_all(window, cx));
        });
        self._tasks.push(task);
    }

    // ------------------------------------------------------------ render

    /// "Search the web: PHP Manual · Drupal API" under the results.
    fn render_web(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let query = self.query.read(cx).value().trim().to_string();
        let web = self.web_searches();
        if query.is_empty() || web.is_empty() || !matches!(self.view, View::Results) {
            return None;
        }
        let theme = cx.theme();
        Some(
            h_flex()
                .flex_none()
                .flex_wrap()
                .px_2()
                .py_1()
                .gap_1()
                .border_t_1()
                .border_color(theme.border)
                .text_xs()
                .text_color(theme.muted_foreground)
                .child("Search the web:")
                .children(web.into_iter().enumerate().map(|(ix, web)| {
                    let url = web.url_for(&query);
                    Button::new(("docs-web", ix))
                        .label(web.name.clone())
                        .ghost()
                        .xsmall()
                        .tooltip(url.clone())
                        .on_click(move |_, _, cx| cx.open_url(&url))
                }))
                .into_any_element(),
        )
    }

    fn render_hits(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        if self.sets.is_empty() {
            let recommended = self.recommended(cx);
            let size: u64 = recommended
                .iter()
                .filter_map(|s| resolve(&self.catalog, s))
                .map(|e| e.db_size)
                .sum();
            let size_text = if size > 0 {
                format!(" (about {} MB)", size / 1024 / 1024)
            } else {
                String::new()
            };
            return v_flex()
                .p_3()
                .gap_2()
                .text_sm()
                .child("No documentation downloaded yet.")
                .child(div().text_color(theme.muted_foreground).child(format!(
                    "Recommended: {}{size_text}",
                    recommended.join(", ")
                )))
                .child(
                    h_flex()
                        .gap_2()
                        .child(
                            Button::new("docs-install-recommended")
                                .label("Download recommended")
                                .small()
                                .primary()
                                .disabled(self.busy.is_some())
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    let slugs = this.recommended(cx);
                                    this.install_slugs(slugs, cx);
                                })),
                        )
                        .child(
                            Button::new("docs-choose")
                                .label("Choose…")
                                .small()
                                .on_click(
                                    cx.listener(|this, _, window, cx| {
                                        this.show_manager(window, cx)
                                    }),
                                ),
                        ),
                )
                .into_any_element();
        }
        if self.hits.is_empty() {
            let query = self.query.read(cx).value();
            let text = if query.is_empty() {
                format!(
                    "Type to search, or press {} in the editor on a word.",
                    crate::shortcuts::key("toggle-docs", cx)
                )
            } else if self.web_searches().is_empty() {
                format!("Nothing found for “{query}”.")
            } else {
                format!("Nothing found for “{query}” offline. Search the web below.")
            };
            return div()
                .p_3()
                .text_sm()
                .text_color(theme.muted_foreground)
                .child(text)
                .into_any_element();
        }
        crate::scrollbar::list(
            uniform_list(
                "docs-hits",
                self.hits.len(),
                cx.processor(|this, range: std::ops::Range<usize>, _, cx| {
                    let theme = cx.theme();
                    let mut rows = Vec::with_capacity(range.len());
                    for ix in range {
                        let Some(hit) = this.hits.get(ix) else {
                            continue;
                        };
                        let entry = &hit.set.entries[hit.entry];
                        let hit = hit.clone();
                        rows.push(
                            h_flex()
                                .id(("doc-hit", ix))
                                .h(px(24.))
                                .px_2()
                                .gap_2()
                                .text_sm()
                                .whitespace_nowrap()
                                .overflow_hidden()
                                .hover(|s| s.bg(theme.list_hover))
                                .child(div().flex_none().child(entry.name.clone()))
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .overflow_hidden()
                                        .text_ellipsis()
                                        .text_xs()
                                        .text_color(theme.muted_foreground)
                                        .child(format!("{} · {}", hit.set.meta.name, entry.kind)),
                                )
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.open_hit(&hit, window, cx)
                                }))
                                .into_any_element(),
                        );
                    }
                    rows
                }),
            )
            .track_scroll(&self.scroll_handle)
            .size_full(),
            &self.scroll_handle,
        )
        .into_any_element()
    }

    fn render_manager(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let installed: HashMap<String, Meta> = self
            .sets
            .iter()
            .map(|s| (s.meta.slug.clone(), s.meta.clone()))
            .collect();
        let query = self.query.read(cx).value().to_lowercase();
        let recommended = self.recommended(cx);
        // Recommended first, then installed, then (when searching) the catalog.
        let mut rows: Vec<CatalogEntry> = Vec::new();
        for name in &recommended {
            if let Some(e) = resolve(&self.catalog, name) {
                rows.push(e.clone());
            }
        }
        for meta in installed.values() {
            if !rows.iter().any(|r| r.slug == meta.slug) {
                rows.push(
                    self.catalog
                        .iter()
                        .find(|e| e.slug == meta.slug)
                        .cloned()
                        .unwrap_or(CatalogEntry {
                            name: meta.name.clone(),
                            slug: meta.slug.clone(),
                            mtime: meta.mtime,
                            ..Default::default()
                        }),
                );
            }
        }
        if !query.is_empty() {
            rows.retain(|e| e.name.to_lowercase().contains(&query) || e.slug.contains(&query));
            for e in self.catalog.iter() {
                if rows.len() > 80 {
                    break;
                }
                if (e.name.to_lowercase().contains(&query) || e.slug.contains(&query))
                    && !rows.iter().any(|r| r.slug == e.slug)
                {
                    rows.push(e.clone());
                }
            }
        }

        let busy = self.busy.is_some();
        let mut list = v_flex().gap_1().p_2().text_sm();
        if self.catalog.is_empty() {
            list = list.child(
                div()
                    .text_color(theme.muted_foreground)
                    .child("Loading the DevDocs catalog…"),
            );
        }
        for (ix, entry) in rows.into_iter().enumerate() {
            let meta = installed.get(&entry.slug);
            let outdated = meta.is_some_and(|m| entry.mtime > m.mtime);
            let slug = entry.slug.clone();
            let size = format!("{:.1} MB", entry.db_size as f64 / 1024. / 1024.);
            let mut row = h_flex().gap_2().justify_between().child(
                v_flex().min_w_0().child(entry.title()).child(
                    div()
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .child(format!(
                            "{} · {}",
                            entry.slug,
                            if entry.db_size > 0 {
                                size
                            } else {
                                String::new()
                            }
                        )),
                ),
            );
            row = match meta {
                Some(_) => row.child(
                    h_flex()
                        .gap_1()
                        .when(outdated, |this| {
                            let slug = slug.clone();
                            this.child(
                                Button::new(("docs-update", ix))
                                    .label("Update")
                                    .xsmall()
                                    .disabled(busy)
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.install_slugs(vec![slug.clone()], cx)
                                    })),
                            )
                        })
                        .child(
                            Button::new(("docs-remove", ix))
                                .label("Remove")
                                .xsmall()
                                .ghost()
                                .disabled(busy)
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    if let Err(err) = uninstall(&slug) {
                                        this.error = Some(format!("{err:#}").into());
                                    }
                                    this.reload(cx);
                                })),
                        ),
                ),
                None => row.child(
                    Button::new(("docs-install", ix))
                        .label("Download")
                        .xsmall()
                        .disabled(busy)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.install_slugs(vec![slug.clone()], cx)
                        })),
                ),
            };
            list = list.child(row);
        }
        div()
            .id("docs-manager")
            .size_full()
            .overflow_y_scroll()
            .child(list)
            .into_any_element()
    }
}

impl Render for DocsPanel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let in_page = matches!(self.view, View::Page { .. });
        let in_manager = matches!(self.view, View::Manager);
        let toolbar = h_flex()
            .gap_1()
            .p_1()
            .when(in_page || in_manager, |this| {
                this.child(
                    Button::new("docs-back")
                        .icon(IconName::ArrowLeft)
                        .ghost()
                        .xsmall()
                        .tooltip("Back")
                        .on_click(cx.listener(|this, _, window, cx| {
                            if matches!(this.view, View::Manager) {
                                this.view = View::Results;
                                cx.notify();
                            } else {
                                this.back(window, cx);
                            }
                        })),
                )
            })
            .child(
                div()
                    .flex_1()
                    .child(Input::new(&self.query).small().cleanable(true)),
            )
            .child(
                Button::new("docs-manage")
                    .icon(IconName::Settings2)
                    .ghost()
                    .xsmall()
                    .tooltip("Manage docsets")
                    .on_click(cx.listener(|this, _, window, cx| this.show_manager(window, cx))),
            );

        let web = self.render_web(cx);
        let body = match &self.view {
            View::Results => self.render_hits(cx),
            View::Manager => self.render_manager(cx),
            View::Page {
                set,
                path,
                title,
                html,
                section,
                whole,
            } => {
                let tx = self.link_tx.clone();
                let url = format!("https://devdocs.io/{}/{}", set.meta.slug, path);
                let (shown, id_suffix) = match section {
                    Some(section) if !whole => (section.clone(), ""),
                    _ => (html.clone(), "-whole"),
                };
                let toggle = section.is_some().then(|| {
                    Button::new("docs-whole-page")
                        .label(if *whole { "Entry only" } else { "Whole page" })
                        .ghost()
                        .xsmall()
                        .on_click(cx.listener(|this, _, _, cx| {
                            if let View::Page { whole, .. } = &mut this.view {
                                *whole = !*whole;
                                cx.notify();
                            }
                        }))
                });
                v_flex()
                    .size_full()
                    .child(
                        h_flex()
                            .px_2()
                            .py_1()
                            .gap_2()
                            .justify_between()
                            .border_b_1()
                            .border_color(theme.border)
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .child(format!("{} · {title}", set.meta.name)),
                            )
                            .children(toggle)
                            .child(
                                Button::new("docs-open-web")
                                    .icon(IconName::ExternalLink)
                                    .ghost()
                                    .xsmall()
                                    .tooltip("Open on devdocs.io")
                                    .on_click(move |_, _, cx| cx.open_url(&url)),
                            ),
                    )
                    .child(
                        div().flex_1().min_h_0().p_2().child(
                            TextView::html(
                                SharedString::from(format!(
                                    "doc-{}-{path}{id_suffix}",
                                    set.meta.slug
                                )),
                                shown,
                            )
                            .selectable(true)
                            .scrollable(true)
                            .on_link_click(move |href, _, _, _| {
                                let _ = tx.try_send(href.to_string());
                            })
                            .size_full(),
                        ),
                    )
                    .into_any_element()
            }
        };

        v_flex()
            .key_context("DocsPanel")
            .track_focus(&self.focus_handle)
            .size_full()
            .bg(theme.sidebar)
            .child(toolbar)
            .when_some(self.busy.clone(), |this, busy| {
                this.child(
                    div()
                        .px_2()
                        .pb_1()
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .child(busy),
                )
            })
            .when_some(self.error.clone(), |this, err| {
                this.child(
                    div()
                        .px_2()
                        .pb_1()
                        .text_xs()
                        .text_color(theme.danger)
                        .child(err),
                )
            })
            .child(div().flex_1().min_h_0().child(body))
            .children(web)
    }
}

#[cfg(test)]
mod tests {
    use super::{
        CatalogEntry, ProjectDocs, fetch_catalog, install, language_web, load_installed, resolve,
        resolve_link, search, section_from,
    };

    #[test]
    fn web_searches_encode_the_query() {
        let php = &language_web("php")[0];
        assert_eq!(
            php.url_for("array_map"),
            "https://www.php.net/search.php?pattern=array_map"
        );
        let mdn = &language_web("typescript")[0];
        assert_eq!(
            mdn.url_for("Array.from & co"),
            "https://developer.mozilla.org/en-US/search?q=Array.from%20%26%20co"
        );
        assert!(language_web("make").is_empty());
    }

    #[test]
    fn reads_project_docs() {
        let docs: ProjectDocs = toml::from_str(
            "docsets = [\"laravel\", \"tailwindcss\"]\n[[web]]\nname = \"Wiki\"\nurl = \"https://wiki.example.com/?q={query}\"\n",
        )
        .unwrap();
        assert_eq!(docs.docsets, ["laravel", "tailwindcss"]);
        assert_eq!(
            docs.web[0].url_for("ü"),
            "https://wiki.example.com/?q=%C3%BC"
        );
        let template: ProjectDocs = toml::from_str(super::PROJECT_DOCS_TEMPLATE).unwrap();
        assert!(template.docsets.is_empty() && template.web.is_empty());
    }

    #[test]
    fn section_starts_at_the_anchor() {
        let html = "<h1>Builtins</h1><p>Intro.</p><dl><dt id=\"index-printf\"><code>printf</code></dt><dd>Prints.</dd></dl>";
        assert_eq!(
            section_from(html, "index-printf").as_deref(),
            Some("<dt id=\"index-printf\"><code>printf</code></dt><dd>Prints.</dd></dl>")
        );
        // An inline anchor starts at its block.
        let html = "<h1>Vec</h1><p>Text.</p><h4 class=\"code\"><a name=\"method.push\"></a>push</h4><p>Appends.</p>";
        assert_eq!(
            section_from(html, "method.push").as_deref(),
            Some("<h4 class=\"code\"><a name=\"method.push\"></a>push</h4><p>Appends.</p>")
        );
        // Percent-encoded fragments, missing anchors, anchors at the top.
        let html = "<p>Intro text.</p><h2 id=\"a b\">A</h2>";
        assert_eq!(
            section_from(html, "a%20b").as_deref(),
            Some("<h2 id=\"a b\">A</h2>")
        );
        assert_eq!(section_from(html, "missing"), None);
        assert_eq!(section_from("<h1 id=\"top\">T</h1><p>x</p>", "top"), None);
        // `data-id="x"` is not `id="x"`.
        assert_eq!(
            section_from("<p>Intro.</p><p data-id=\"x\">no</p>", "x"),
            None
        );
    }

    /// Run with `XDG_DATA_HOME=/tmp/somewhere cargo test -- --ignored docs` to
    /// keep the download out of your real data folder.
    #[test]
    #[ignore = "downloads from devdocs.io"]
    fn downloads_searches_and_reads_a_docset() {
        let catalog = fetch_catalog("https://devdocs.io/docs.json").unwrap();
        let entry = resolve(&catalog, "bash").unwrap().clone();
        install(&entry, "https://documents.devdocs.io").unwrap();
        let sets = load_installed();
        let set = sets.iter().find(|s| s.meta.slug == entry.slug).unwrap();
        let hits = search(&sets, &["bash".to_string()], "printf", 5);
        assert!(!hits.is_empty());
        let path = &set.entries[hits[0].entry].path;
        let page = set.page(path).unwrap();
        assert!(page.contains("printf"), "{path}");
        let (_, fragment) = path.split_once('#').expect("printf is an anchor in a page");
        let section = super::section_from(&page, fragment).expect("anchor found");
        assert!(section.len() < page.len());
        assert!(
            section[..section.len().min(300)].contains("printf"),
            "{}",
            &section[..300.min(section.len())]
        );
    }

    #[test]
    fn links_resolve_relative_to_page() {
        assert_eq!(
            resolve_link("library/os#x", "functions"),
            "library/functions"
        );
        assert_eq!(resolve_link("a/b/c", "../d#e"), "a/d#e");
        assert_eq!(
            resolve_link("function.array-map", "#example"),
            "function.array-map#example"
        );
    }

    #[test]
    fn resolves_versioned_slugs() {
        let catalog = vec![
            CatalogEntry {
                slug: "python~3.14".into(),
                ..Default::default()
            },
            CatalogEntry {
                slug: "python~3.13".into(),
                ..Default::default()
            },
            CatalogEntry {
                slug: "php".into(),
                ..Default::default()
            },
        ];
        assert_eq!(resolve(&catalog, "python").unwrap().slug, "python~3.14");
        assert_eq!(resolve(&catalog, "php").unwrap().slug, "php");
        assert!(resolve(&catalog, "go").is_none());
    }
}
