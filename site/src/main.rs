//! Builds the Devixar website as static files: the landing page (features
//! from README.md, downloads from the latest GitHub release), every page of
//! docs/ and the changelog, plus a search index. Every link between the
//! pages, and every #anchor, is checked.
//!
//! ```sh
//! cargo run --manifest-path site/Cargo.toml -- [--release release.json] [--out _site] [--url URL] [--strict]
//! ```
//!
//! `--release` is the latest release as GitHub's API gives it
//! (`gh api repos/Vallic/Devixar/releases/latest`); without one, the
//! download buttons lead to the Releases page. Links are relative, so the
//! site works at any address, and from the file system too.

use std::collections::{HashMap, HashSet};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};
use std::{env, fs, process};

use pulldown_cmark::{Event, HeadingLevel, Options, Parser, Tag, TagEnd, html};
use serde_json::{Value, json};

const REPO: &str = "Vallic/Devixar";
const BRANCH: &str = "main";

fn main() {
    let args = Args::parse();
    match build(&args) {
        Ok(problems) if problems.is_empty() => {}
        Ok(problems) => {
            for problem in &problems {
                eprintln!("warning: {problem}");
            }
            if args.strict {
                eprintln!("error: {} broken links", problems.len());
                process::exit(1);
            }
        }
        Err(err) => {
            eprintln!("error: {err}");
            process::exit(1);
        }
    }
}

struct Args {
    root: PathBuf,
    out: PathBuf,
    release: Option<PathBuf>,
    url: String,
    strict: bool,
}

impl Args {
    fn parse() -> Args {
        let mut args = Args {
            root: ".".into(),
            out: "_site".into(),
            release: None,
            url: "https://devixar.com".into(),
            strict: false,
        };
        let mut it = env::args().skip(1);
        while let Some(arg) = it.next() {
            let mut value = || it.next().unwrap_or_else(|| usage(&format!("{arg} needs a value")));
            match arg.as_str() {
                "--root" => args.root = value().into(),
                "--out" => args.out = value().into(),
                "--release" => args.release = Some(value().into()),
                "--url" => args.url = value(),
                "--strict" => args.strict = true,
                "-h" | "--help" => usage(""),
                _ => usage(&format!("unknown argument {arg}")),
            }
        }
        args.url = args.url.trim_end_matches('/').to_string();
        args
    }
}

fn usage(problem: &str) -> ! {
    if !problem.is_empty() {
        eprintln!("error: {problem}");
    }
    eprintln!("usage: devixar-site [--root REPO] [--out DIR] [--release release.json] [--url https://devixar.com] [--strict]");
    process::exit(2);
}

type Result<T> = std::result::Result<T, String>;

fn read(path: &Path) -> Result<String> {
    fs::read_to_string(path).map_err(|e| format!("reading {}: {e}", path.display()))
}

/// Builds the site into `args.out`; returns the broken links it found.
fn build(args: &Args) -> Result<Vec<String>> {
    let root = &args.root;
    let site = root.join("site");
    let release = match &args.release {
        Some(path) => Release::from_json(&read(path)?),
        None => None,
    };
    let style = read(&site.join("static/style.css"))?;
    let script = read(&site.join("static/site.js"))?;
    let stamp = format!("{:08x}", fnv(&(style.clone() + &script)) as u32);
    let templates = Templates {
        base: read(&site.join("templates/base.html"))?,
        home: read(&site.join("templates/home.html"))?,
        doc: read(&site.join("templates/doc.html"))?,
    };
    let nav = Nav::parse(&read(&root.join("docs/README.md"))?, root)?;
    let ctx = Context { url: &args.url, stamp: &stamp, year: year_now(), version: release.as_ref().map(|r| r.version.clone()) };

    let mut pages: Vec<(String, String)> = Vec::new();
    let mut search: Vec<Value> = Vec::new();

    // The landing page.
    let readme = read(&root.join("README.md"))?;
    let home = fill(
        &templates.home,
        &[
            ("root", ""),
            ("eyebrow", &eyebrow(release.as_ref())),
            ("features", &features(&readme)?),
            ("release_line", &release_line(release.as_ref())),
            ("downloads", &downloads(release.as_ref())),
            ("repo", REPO),
        ],
    )?;
    pages.push((
        "index.html".into(),
        page(&templates, &ctx, PageInfo {
            out: "index.html",
            title: "Devixar: a fast, native code editor",
            description: "A fast, native code editor written in Rust: project tree, editor tabs, Structure and terminal tabs, language servers, offline docs and tasks, made to work alongside AI coding tools.",
            body: &home,
            class: "home",
            section: "",
        })?,
    ));

    // The documentation and the changelog.
    let mut docs: Vec<(String, String)> = vec![("docs/README.md".into(), "docs/index.html".into())];
    docs.extend(nav.order.iter().map(|(_, source)| (source.clone(), page_for(source).unwrap())));
    docs.push(("CHANGELOG.md".into(), "changelog.html".into()));
    let order: Vec<&str> = docs.iter().filter(|(s, _)| s.starts_with("docs/")).map(|(_, o)| o.as_str()).collect();
    for (source, out) in &docs {
        let doc = render(&read(&root.join(source))?, source, out);
        let title = if out == "docs/index.html" { "Documentation".to_string() } else { doc.title.clone() };
        for section in &doc.sections {
            let url = if section.id.is_empty() { out.clone() } else { format!("{out}#{}", section.id) };
            search.push(json!({"t": title, "h": section.heading, "u": url, "x": section.text}));
        }
        let pager = order.iter().position(|o| o == out).map(|i| pager(&order, i, &nav, out)).unwrap_or_default();
        let body = fill(
            &templates.doc,
            &[
                ("sidebar", &nav.sidebar(out)),
                ("article", &doc.body),
                ("pager", &pager),
                ("toc", &toc(&doc.toc)),
                ("edit_url", &format!("https://github.com/{REPO}/edit/{BRANCH}/{source}")),
            ],
        )?;
        let page_title = match out.as_str() {
            "docs/index.html" => "Devixar documentation".to_string(),
            "changelog.html" => "Changelog · Devixar".to_string(),
            _ => format!("{} · Devixar documentation", doc.title),
        };
        let description = doc.sections.first().map(|s| clip(&s.text, 160)).unwrap_or_default();
        let section = if out == "changelog.html" { "changelog" } else { "docs" };
        pages.push((
            out.clone(),
            page(&templates, &ctx, PageInfo { out, title: &page_title, description: &description, body: &body, class: "doc", section })?,
        ));
    }

    // A page for missing addresses: GitHub Pages serves it at any depth, so
    // its links are absolute.
    let missing = "<section class=\"missing container\"><h1>Page not found</h1><p>This page doesn't exist, or it moved.</p><p><a class=\"button primary\" href=\"ROOTindex.html\">Devixar's home page</a> <a class=\"button\" href=\"ROOTdocs/index.html\">Documentation</a></p></section>";
    let absolute = format!("{}/", args.url);
    let mut not_found = page(&templates, &ctx, PageInfo {
        out: "404.html",
        title: "Page not found · Devixar",
        description: "This page doesn't exist.",
        body: &missing.replace("ROOT", "{{root}}"),
        class: "missing-page",
        section: "",
    })?;
    not_found = rebase(&not_found, &absolute);

    // Write everything.
    if args.out.exists() {
        fs::remove_dir_all(&args.out).map_err(|e| format!("clearing {}: {e}", args.out.display()))?;
    }
    let mut files: HashSet<String> = HashSet::new();
    let mut write = |path: &str, bytes: &[u8]| -> Result<()> {
        let target = args.out.join(path);
        if let Some(dir) = target.parent() {
            fs::create_dir_all(dir).map_err(|e| format!("creating {}: {e}", dir.display()))?;
        }
        fs::write(&target, bytes).map_err(|e| format!("writing {}: {e}", target.display()))?;
        files.insert(path.to_string());
        Ok(())
    };
    for (out, content) in &pages {
        write(out, content.as_bytes())?;
    }
    write("404.html", not_found.as_bytes())?;
    write("style.css", style.as_bytes())?;
    write("site.js", script.as_bytes())?;
    let index = serde_json::to_string(&search).map_err(|e| e.to_string())?;
    write("search-index.js", format!("window.DEVIXAR_SEARCH = {index};\n").as_bytes())?;
    write("devixar.svg", read(&root.join("assets/devixar.svg"))?.as_bytes())?;
    for dir in ["site/static/logos", "docs/images"] {
        let prefix = if dir == "docs/images" { "images" } else { "logos" };
        for entry in fs::read_dir(root.join(dir)).map_err(|e| format!("reading {dir}: {e}"))? {
            let entry = entry.map_err(|e| e.to_string())?;
            let name = entry.file_name().to_string_lossy().to_string();
            let bytes = fs::read(entry.path()).map_err(|e| format!("reading {name}: {e}"))?;
            write(&format!("{prefix}/{name}"), &bytes)?;
        }
    }
    let mut sitemap = String::from("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<urlset xmlns=\"http://www.sitemaps.org/schemas/sitemap/0.9\">\n");
    for (out, _) in &pages {
        let path = if out == "index.html" { String::new() } else { out.clone() };
        let _ = writeln!(sitemap, "  <url><loc>{}/{path}</loc></url>", args.url);
    }
    sitemap.push_str("</urlset>\n");
    write("sitemap.xml", sitemap.as_bytes())?;
    write("robots.txt", format!("User-agent: *\nAllow: /\nSitemap: {}/sitemap.xml\n", args.url).as_bytes())?;

    Ok(check_links(&pages, &files))
}

struct Templates {
    base: String,
    home: String,
    doc: String,
}

struct Context<'a> {
    url: &'a str,
    stamp: &'a str,
    year: i64,
    version: Option<String>,
}

struct PageInfo<'a> {
    out: &'a str,
    title: &'a str,
    description: &'a str,
    body: &'a str,
    class: &'a str,
    /// The top navigation entry to mark as current: "docs" or "changelog".
    section: &'a str,
}

/// A whole page: `info.body` inside the header and footer.
fn page(templates: &Templates, ctx: &Context, info: PageInfo) -> Result<String> {
    let root = root_of(info.out);
    let canonical = match info.out {
        "index.html" => format!("{}/", ctx.url),
        out => format!("{}/{out}", ctx.url),
    };
    let current = |section: &str| if info.section == section { "aria-current=\"page\"" } else { "" };
    let version = match &ctx.version {
        Some(v) => format!("<a class=\"version\" href=\"{root}changelog.html\">v{}</a>", esc(v)),
        None => String::new(),
    };
    let body = info.body.replace("{{root}}", &root);
    fill(
        &templates.base,
        &[
            ("title", &esc(info.title)),
            ("description", &esc(info.description)),
            ("canonical", &esc(&canonical)),
            ("site_url", ctx.url),
            ("root", &root),
            ("stamp", ctx.stamp),
            ("class", info.class),
            ("docs_current", current("docs")),
            ("changelog_current", current("changelog")),
            ("version", &version),
            ("year", &ctx.year.to_string()),
            ("repo", REPO),
            ("body", &body),
        ],
    )
}

/// Replaces every `{{key}}`; a placeholder left over is an error.
fn fill(template: &str, vars: &[(&str, &str)]) -> Result<String> {
    let mut out = String::with_capacity(template.len() * 2);
    let mut rest = template;
    while let Some(start) = rest.find("{{") {
        out.push_str(&rest[..start]);
        let end = rest[start..].find("}}").ok_or("a {{ without }} in a template")? + start;
        let key = &rest[start + 2..end];
        match vars.iter().find(|(k, _)| *k == key) {
            Some((_, value)) => out.push_str(value),
            // Left for the next fill (the page body's {{root}}).
            None if key == "root" => out.push_str("{{root}}"),
            None => return Err(format!("the template's {{{{{key}}}}} has no value")),
        }
        rest = &rest[end + 2..];
    }
    out.push_str(rest);
    Ok(out)
}

/// Points the relative links and sources of a page at `base`.
fn rebase(page: &str, base: &str) -> String {
    let mut out = page.to_string();
    for attr in ["href=\"", "src=\""] {
        let mut result = String::new();
        let mut rest = out.as_str();
        while let Some(i) = rest.find(attr) {
            let start = i + attr.len();
            result.push_str(&rest[..start]);
            rest = &rest[start..];
            if !(rest.starts_with('#') || rest.starts_with("http") || rest.starts_with("mailto:") || rest.starts_with('/')) {
                result.push_str(base);
            }
        }
        result.push_str(rest);
        out = result;
    }
    out
}

/// "../" once per folder of `out`.
fn root_of(out: &str) -> String {
    "../".repeat(out.matches('/').count())
}

fn esc(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

fn fnv(s: &str) -> u64 {
    s.bytes().fold(0xcbf29ce484222325, |h, b| (h ^ b as u64).wrapping_mul(0x100000001b3))
}

// ---------------------------------------------------------------- links

/// The page a Markdown file of the repository becomes, if any.
fn page_for(path: &str) -> Option<String> {
    match path {
        "README.md" => Some("index.html".into()),
        "CHANGELOG.md" => Some("changelog.html".into()),
        "docs/README.md" => Some("docs/index.html".into()),
        _ => path
            .strip_prefix("docs/")
            .and_then(|name| name.strip_suffix(".md"))
            .filter(|name| !name.contains('/'))
            .map(|name| format!("docs/{name}.html")),
    }
}

/// A link of the Markdown file `source`, for the page `out`: to the page a
/// file became, to a copied image, or else to the file on GitHub.
fn rewrite(url: &str, source: &str, out: &str) -> String {
    if url.contains("://") || url.starts_with("mailto:") || url.starts_with('#') {
        return url.to_string();
    }
    let (path, fragment) = match url.find('#') {
        Some(i) => (&url[..i], &url[i..]),
        None => (url, ""),
    };
    let dir = source.rsplit_once('/').map(|(d, _)| d).unwrap_or("");
    let target = normalize(&format!("{dir}/{path}"));
    let root = root_of(out);
    if let Some(page) = page_for(&target) {
        return format!("{root}{page}{fragment}");
    }
    if let Some(image) = target.strip_prefix("docs/images/") {
        return format!("{root}images/{image}");
    }
    let kind = if target.is_empty() || target.ends_with('/') { "tree" } else { "blob" };
    format!("https://github.com/{REPO}/{kind}/{BRANCH}/{target}{fragment}")
}

/// `a/b/../c/./d` → `a/c/d`; no leading slash.
fn normalize(path: &str) -> String {
    let mut parts: Vec<&str> = Vec::new();
    for part in path.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            p => parts.push(p),
        }
    }
    let mut joined = parts.join("/");
    if path.ends_with('/') && !joined.is_empty() {
        joined.push('/');
    }
    joined
}

/// Every relative href and src of the pages that leads to no file, or to no
/// element with the #id.
fn check_links(pages: &[(String, String)], files: &HashSet<String>) -> Vec<String> {
    let ids: HashMap<&str, HashSet<String>> = pages.iter().map(|(out, html)| (out.as_str(), attribute_values(html, "id=\""))).collect();
    let mut problems = Vec::new();
    for (out, html) in pages {
        let dir = out.rsplit_once('/').map(|(d, _)| d).unwrap_or("");
        let mut links = attribute_values(html, "href=\"");
        links.extend(attribute_values(html, "src=\""));
        let mut links: Vec<String> = links.into_iter().collect();
        links.sort();
        for link in links {
            if link.contains("://") || link.starts_with("mailto:") || link.is_empty() {
                continue;
            }
            let (path, fragment) = match link.find('#') {
                Some(i) => (&link[..i], &link[i + 1..]),
                None => (link.as_str(), ""),
            };
            let path = path.split('?').next().unwrap_or("");
            let target = if path.is_empty() { out.clone() } else { normalize(&format!("{dir}/{path}")) };
            let target = if target.is_empty() || target.ends_with('/') { format!("{target}index.html") } else { target };
            if !files.contains(&target) {
                problems.push(format!("{out}: {link} leads to no file"));
            } else if !fragment.is_empty() && ids.get(target.as_str()).is_some_and(|ids| !ids.contains(fragment)) {
                problems.push(format!("{out}: {link} leads to no #{fragment} in {target}"));
            }
        }
    }
    problems
}

/// The values of every `attr` (such as `href="`) in `html`.
fn attribute_values(html: &str, attr: &str) -> HashSet<String> {
    let mut values = HashSet::new();
    let mut rest = html;
    while let Some(i) = rest.find(attr) {
        // Only whole attribute names: `id="` but not `data-id="`.
        let whole = i == 0 || rest.as_bytes()[i - 1].is_ascii_whitespace();
        rest = &rest[i + attr.len()..];
        let end = rest.find('"').unwrap_or(rest.len());
        if whole {
            values.insert(rest[..end].replace("&amp;", "&"));
        }
        rest = &rest[end..];
    }
    values
}

// ---------------------------------------------------------------- Markdown

#[derive(Default)]
struct Doc {
    title: String,
    body: String,
    toc: Vec<(HeadingLevel, String, String)>,
    sections: Vec<Section>,
}

/// A part of a page under one heading, for the search.
struct Section {
    heading: String,
    id: String,
    text: String,
}

fn options() -> Options {
    Options::ENABLE_TABLES | Options::ENABLE_STRIKETHROUGH | Options::ENABLE_TASKLISTS | Options::ENABLE_FOOTNOTES | Options::ENABLE_GFM
}

/// Renders Markdown with GitHub's heading ids, links pointed at the site's
/// pages, and the text of each section for the search.
fn render(markdown: &str, source: &str, out: &str) -> Doc {
    let events: Vec<Event> = Parser::new_ext(markdown, options()).collect();
    let mut doc = Doc::default();
    let mut used: HashMap<String, usize> = HashMap::new();
    let mut output: Vec<Event> = Vec::new();
    let mut section = Section { heading: String::new(), id: String::new(), text: String::new() };
    let mut i = 0;
    while i < events.len() {
        match &events[i] {
            Event::Start(Tag::Heading { level, .. }) => {
                let level = *level;
                let end = i + events[i..].iter().position(|e| matches!(e, Event::End(TagEnd::Heading(_)))).unwrap_or(0);
                let inner: Vec<Event> = events[i + 1..end].iter().cloned().map(|e| link(e, source, out)).collect();
                let text = plain(&inner);
                let mut inner_html = String::new();
                html::push_html(&mut inner_html, inner.into_iter());
                if level == HeadingLevel::H1 && doc.title.is_empty() {
                    doc.title = text.clone();
                    output.push(Event::Html(format!("<h1>{inner_html}</h1>\n").into()));
                    section.heading = text;
                } else {
                    let id = unique(slug(&text), &mut used);
                    let n = level as usize;
                    output.push(Event::Html(
                        format!("<h{n} id=\"{id}\">{inner_html}<a class=\"anchor\" href=\"#{id}\" aria-label=\"Link to this section\">#</a></h{n}>\n").into(),
                    ));
                    if level <= HeadingLevel::H3 {
                        doc.toc.push((level, text.clone(), id.clone()));
                        finish(&mut doc.sections, &mut section);
                        section = Section { heading: text, id, text: String::new() };
                    }
                }
                i = end + 1;
                continue;
            }
            Event::Start(Tag::Table(_)) => {
                output.push(Event::Html("<div class=\"table\">".into()));
                output.push(events[i].clone());
            }
            Event::End(TagEnd::Table) => {
                output.push(events[i].clone());
                output.push(Event::Html("</div>\n".into()));
            }
            event => {
                add_text(event, &mut section.text);
                output.push(link(event.clone(), source, out));
            }
        }
        i += 1;
    }
    finish(&mut doc.sections, &mut section);
    html::push_html(&mut doc.body, output.into_iter());
    doc
}

fn finish(sections: &mut Vec<Section>, section: &mut Section) {
    let text = collapse(&section.text);
    if !section.heading.is_empty() || !text.is_empty() {
        sections.push(Section { heading: std::mem::take(&mut section.heading), id: std::mem::take(&mut section.id), text });
    }
}

/// An event with its link or image pointed at the site.
fn link<'a>(event: Event<'a>, source: &str, out: &str) -> Event<'a> {
    match event {
        Event::Start(Tag::Link { link_type, dest_url, title, id }) => {
            Event::Start(Tag::Link { link_type, dest_url: rewrite(&dest_url, source, out).into(), title, id })
        }
        Event::Start(Tag::Image { link_type, dest_url, title, id }) => {
            Event::Start(Tag::Image { link_type, dest_url: rewrite(&dest_url, source, out).into(), title, id })
        }
        event => event,
    }
}

fn add_text(event: &Event, text: &mut String) {
    match event {
        Event::Text(t) | Event::Code(t) => text.push_str(t),
        Event::SoftBreak | Event::HardBreak => text.push(' '),
        Event::End(TagEnd::Paragraph | TagEnd::Item | TagEnd::TableCell | TagEnd::CodeBlock | TagEnd::BlockQuote(_)) => text.push(' '),
        _ => {}
    }
}

fn plain(events: &[Event]) -> String {
    let mut text = String::new();
    for event in events {
        add_text(event, &mut text);
    }
    collapse(&text)
}

fn collapse(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn clip(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.to_string();
    }
    let cut: String = text.chars().take(max).collect();
    format!("{}…", cut.rsplit_once(' ').map(|(a, _)| a).unwrap_or(&cut))
}

/// A heading's id as GitHub makes it: lower case, punctuation dropped,
/// spaces as hyphens.
fn slug(text: &str) -> String {
    text.trim()
        .to_lowercase()
        .chars()
        .filter_map(|c| match c {
            ' ' => Some('-'),
            c if c.is_alphanumeric() || c == '-' || c == '_' => Some(c),
            _ => None,
        })
        .collect()
}

/// `slug`, then `slug-1`, `slug-2`… as GitHub numbers repeated headings.
fn unique(slug: String, used: &mut HashMap<String, usize>) -> String {
    let n = used.entry(slug.clone()).or_insert(0);
    let id = if *n == 0 { slug } else { format!("{slug}-{n}") };
    *n += 1;
    id
}

/// Markdown inline text (a feature's description) as HTML, without the
/// paragraph around it.
fn inline(markdown: &str, source: &str, out: &str) -> String {
    let mut html_out = String::new();
    html::push_html(&mut html_out, Parser::new_ext(markdown, options()).map(|e| link(e, source, out)));
    html_out.trim().trim_start_matches("<p>").trim_end_matches("</p>").to_string()
}

// ---------------------------------------------------------------- docs navigation

/// The documentation's sidebar: docs/README.md's groups and pages, in order.
struct Nav {
    groups: Vec<(String, Vec<(String, String)>)>,
    /// (title, source) of every page, in sidebar order.
    order: Vec<(String, String)>,
}

impl Nav {
    fn parse(readme: &str, root: &Path) -> Result<Nav> {
        let mut groups: Vec<(String, Vec<(String, String)>)> = Vec::new();
        for line in readme.lines() {
            if let Some(group) = line.strip_prefix("## ") {
                groups.push((group.trim().to_string(), Vec::new()));
            } else if let Some(row) = line.strip_prefix("| [") {
                let (Some((title, rest)), Some(group)) = (row.split_once("]("), groups.last_mut()) else {
                    continue;
                };
                let Some((file, _)) = rest.split_once(')') else { continue };
                let source = format!("docs/{file}");
                if !root.join(&source).exists() {
                    return Err(format!("docs/README.md lists {file}, which doesn't exist"));
                }
                group.1.push((title.to_string(), source));
            }
        }
        let order = groups.iter().flat_map(|(_, pages)| pages.iter().cloned()).collect();
        Ok(Nav { groups, order })
    }

    fn sidebar(&self, out: &str) -> String {
        let root = root_of(out);
        let item = |title: &str, page: &str| {
            let current = if page == out { " aria-current=\"page\"" } else { "" };
            format!("<a class=\"side-link\" href=\"{root}{page}\"{current}>{}</a>\n", esc(title))
        };
        let mut html_out = item("Overview", "docs/index.html");
        for (group, pages) in &self.groups {
            let _ = writeln!(html_out, "<p class=\"side-group\">{}</p>", esc(group));
            for (title, source) in pages {
                html_out.push_str(&item(title, &page_for(source).unwrap()));
            }
        }
        html_out.push_str("<p class=\"side-group\">Project</p>\n");
        html_out.push_str(&item("Changelog", "changelog.html"));
        html_out
    }

    fn title_of(&self, page: &str) -> String {
        if page == "docs/index.html" {
            return "Overview".into();
        }
        self.order.iter().find(|(_, s)| page_for(s).as_deref() == Some(page)).map(|(t, _)| t.clone()).unwrap_or_default()
    }
}

fn pager(order: &[&str], i: usize, nav: &Nav, out: &str) -> String {
    let root = root_of(out);
    let link = |page: &str, label: &str, class: &str| {
        format!(
            "<a class=\"pager-link {class}\" href=\"{root}{page}\"><span class=\"pager-label\">{label}</span><span class=\"pager-title\">{}</span></a>",
            esc(&nav.title_of(page))
        )
    };
    let prev = if i > 0 { link(order[i - 1], "Previous", "prev") } else { String::from("<span></span>") };
    let next = order.get(i + 1).map(|p| link(p, "Next", "next")).unwrap_or_default();
    format!("<nav class=\"pager\" aria-label=\"Pages\">{prev}{next}</nav>")
}

fn toc(entries: &[(HeadingLevel, String, String)]) -> String {
    if entries.len() < 2 {
        return String::new();
    }
    let mut html_out = String::from("<nav class=\"toc\" aria-label=\"On this page\"><p class=\"toc-title\">On this page</p><ul>\n");
    for (level, text, id) in entries {
        let class = if *level == HeadingLevel::H2 { "l2" } else { "l3" };
        let _ = writeln!(html_out, "<li class=\"{class}\"><a href=\"#{id}\">{}</a></li>", esc(text));
    }
    html_out.push_str("</ul></nav>");
    html_out
}

// ---------------------------------------------------------------- landing page

/// README.md's "Features" list as cards: `- **Title**: text`.
fn features(readme: &str) -> Result<String> {
    let start = readme.find("\n## Features\n").ok_or("README.md has no ## Features section")?;
    let section = &readme[start + 13..];
    let section = &section[..section.find("\n## ").unwrap_or(section.len())];
    let mut items: Vec<String> = Vec::new();
    for line in section.lines() {
        if let Some(item) = line.strip_prefix("- ") {
            items.push(item.to_string());
        } else if line.starts_with("  ")
            && let Some(last) = items.last_mut()
        {
            last.push(' ');
            last.push_str(line.trim());
        }
    }
    let mut html_out = String::new();
    for item in items {
        let Some(rest) = item.strip_prefix("**") else { continue };
        let Some((title, text)) = rest.split_once("**") else { continue };
        // The README reads "**Git**: branch switcher…" or "**Tasks** found in…";
        // on a card the text starts a sentence of its own.
        let text = text.trim_start_matches([':', ',']).trim();
        let mut chars = text.chars();
        let text: String = chars.next().map(|c| c.to_uppercase().chain(chars).collect()).unwrap_or_default();
        let _ = writeln!(
            html_out,
            "<div class=\"feature\"><h3>{}</h3><p>{}</p></div>",
            esc(title),
            inline(&text, "README.md", "index.html")
        );
    }
    Ok(html_out)
}

/// The latest release, from GitHub's API.
struct Release {
    version: String,
    date: String,
    url: String,
    assets: Vec<(String, String, u64)>,
}

impl Release {
    fn from_json(json: &str) -> Option<Release> {
        let value: Value = serde_json::from_str(json).ok()?;
        let tag = value["tag_name"].as_str().filter(|t| !t.is_empty())?;
        let assets = value["assets"]
            .as_array()
            .map(|assets| {
                assets
                    .iter()
                    .filter_map(|a| Some((a["name"].as_str()?.to_string(), a["browser_download_url"].as_str()?.to_string(), a["size"].as_u64().unwrap_or(0))))
                    .collect()
            })
            .unwrap_or_default();
        Some(Release {
            version: tag.trim_start_matches('v').to_string(),
            date: value["published_at"].as_str().map(long_date).unwrap_or_default(),
            url: value["html_url"].as_str().unwrap_or_default().to_string(),
            assets,
        })
    }

    /// The download of the asset whose name ends with `suffix`.
    fn asset(&self, suffix: &str) -> Option<&(String, String, u64)> {
        self.assets.iter().find(|(name, _, _)| name.ends_with(suffix))
    }
}

fn eyebrow(release: Option<&Release>) -> String {
    match release {
        Some(r) => format!("<a class=\"eyebrow\" href=\"#download\"><span class=\"dot\"></span>Version {} is out</a>", esc(&r.version)),
        None => "<span class=\"eyebrow\"><span class=\"dot\"></span>Free and open source</span>".into(),
    }
}

fn release_line(release: Option<&Release>) -> String {
    match release {
        Some(r) => {
            let date = if r.date.is_empty() { String::new() } else { format!(" · released {}", r.date) };
            format!("Version {}{date} · <a href=\"{}\">Release notes</a>", esc(&r.version), esc(&r.url))
        }
        None => format!("No release is published yet: the builds will appear on <a href=\"https://github.com/{REPO}/releases\">GitHub Releases</a>."),
    }
}

/// A download's (architecture, asset name suffix).
type Files = &'static [(&'static str, &'static str)];
/// A row of a platform's card: (label, kind of package, files).
type Rows = &'static [(&'static str, &'static str, Files)];

/// The platforms' download cards: (id, name, note, rows).
const PLATFORMS: &[(&str, &str, &str, Rows)] = &[
    (
        "linux",
        "Linux",
        "x86_64 and ARM",
        &[
            ("Debian, Ubuntu", ".deb", &[("x86_64", "_amd64.deb"), ("arm64", "_arm64.deb")]),
            ("Fedora, openSUSE", ".rpm", &[("x86_64", ".x86_64.rpm"), ("aarch64", ".aarch64.rpm")]),
            ("Any distribution", "AppImage", &[("x86_64", "-x86_64.AppImage"), ("aarch64", "-aarch64.AppImage")]),
        ],
    ),
    ("macos", "macOS", "Apple silicon and Intel", &[("Disk image", ".dmg", &[("Universal", "-macos-universal.dmg")])]),
    (
        "windows",
        "Windows",
        "x86_64",
        &[("Installer", ".msi", &[("x86_64", "-windows-x86_64.msi")]), ("Portable", ".zip", &[("x86_64", "-windows-x86_64.zip")])],
    ),
];

fn downloads(release: Option<&Release>) -> String {
    let releases = format!("https://github.com/{REPO}/releases");
    let mut html_out = String::new();
    for (id, name, note, rows) in PLATFORMS {
        let _ = write!(
            html_out,
            "<div class=\"platform\" id=\"download-{id}\"><div class=\"platform-head\"><h3>{name}</h3><span>{note}</span></div><ul class=\"rows\">"
        );
        for (label, kind, files) in *rows {
            let _ = write!(html_out, "<li><span class=\"row-label\">{label} <code>{kind}</code></span><span class=\"chips\">");
            for (arch, suffix) in *files {
                match release.and_then(|r| r.asset(suffix)) {
                    Some((file, url, size)) => {
                        let _ = write!(
                            html_out,
                            "<a class=\"chip\" href=\"{}\" title=\"{}\">{arch}<span class=\"size\">{}</span></a>",
                            esc(url),
                            esc(file),
                            megabytes(*size)
                        );
                    }
                    None => {
                        let _ = write!(html_out, "<a class=\"chip\" href=\"{releases}\">{arch}</a>");
                    }
                }
            }
            html_out.push_str("</span></li>");
        }
        html_out.push_str("</ul></div>\n");
    }
    html_out
}

fn megabytes(bytes: u64) -> String {
    match bytes {
        0 => String::new(),
        b if b < 10 << 20 => format!("{:.1} MB", b as f64 / 1048576.0),
        b => format!("{} MB", (b as f64 / 1048576.0).round()),
    }
}

// ---------------------------------------------------------------- dates

/// `2026-12-07T10:00:00Z` → `7 December 2026`.
fn long_date(timestamp: &str) -> String {
    const MONTHS: [&str; 12] =
        ["January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December"];
    let mut parts = timestamp.get(..10).unwrap_or_default().split('-').map(|p| p.parse::<usize>().unwrap_or(0));
    match (parts.next(), parts.next(), parts.next()) {
        (Some(y), Some(m @ 1..=12), Some(d)) => format!("{d} {} {y}", MONTHS[m - 1]),
        _ => String::new(),
    }
}

/// This year (UTC), for the copyright line.
fn year_now() -> i64 {
    let days = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs() as i64 / 86400).unwrap_or(0);
    // Howard Hinnant's civil_from_days.
    let z = days + 719468;
    let era = z.div_euclid(146097);
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    yoe + era * 400 + if month <= 2 { 1 } else { 0 }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn links_lead_to_pages_or_github() {
        assert_eq!(rewrite("keymap.md", "docs/editor.md", "docs/editor.html"), "../docs/keymap.html");
        assert_eq!(rewrite("settings.md#where-files-are-kept", "docs/README.md", "docs/index.html"), "../docs/settings.html#where-files-are-kept");
        assert_eq!(rewrite("../assets/languages.toml", "docs/tasks.md", "docs/tasks.html"), "https://github.com/Vallic/Devixar/blob/main/assets/languages.toml");
        assert_eq!(rewrite("docs/updates.md", "README.md", "index.html"), "docs/updates.html");
        assert_eq!(rewrite("https://devdocs.io", "README.md", "index.html"), "https://devdocs.io");
        assert_eq!(rewrite("#x", "docs/a.md", "docs/a.html"), "#x");
    }

    #[test]
    fn headings_get_githubs_ids() {
        let mut used = HashMap::new();
        assert_eq!(unique(slug("Where files are kept"), &mut used), "where-files-are-kept");
        assert_eq!(unique(slug("`.devixar/tasks.toml`"), &mut used), "devixartaskstoml");
        assert_eq!(unique(slug("[0.1.0] - 2026-12-07"), &mut used), "010---2026-12-07");
        assert_eq!(unique(slug("Where files are kept"), &mut used), "where-files-are-kept-1");
    }

    #[test]
    fn broken_anchors_are_found() {
        let pages = vec![
            ("docs/a.html".to_string(), "<h2 id=\"one\">One</h2><a href=\"../docs/b.html#two\">b</a> <a href=\"#one\">self</a>".to_string()),
            ("docs/b.html".to_string(), "<h2 id=\"three\">Three</h2><a href=\"missing.html\">x</a>".to_string()),
        ];
        let files: HashSet<String> = ["docs/a.html", "docs/b.html"].iter().map(|s| s.to_string()).collect();
        let problems = check_links(&pages, &files);
        assert_eq!(problems.len(), 2, "{problems:?}");
    }

    #[test]
    fn releases_give_versions_and_assets() {
        let json = r#"{"tag_name":"v0.2.0","published_at":"2027-01-15T09:00:00Z","html_url":"https://x/r","assets":[{"name":"devixar_0.2.0_amd64.deb","browser_download_url":"https://x/d","size":15728640}]}"#;
        let release = Release::from_json(json).unwrap();
        assert_eq!((release.version.as_str(), release.date.as_str()), ("0.2.0", "15 January 2027"));
        assert_eq!(release.asset("_amd64.deb").unwrap().1, "https://x/d");
        assert!(release.asset("_arm64.deb").is_none());
        assert!(Release::from_json("{}").is_none());
        assert_eq!(megabytes(15728640), "15 MB");
    }

    #[test]
    fn templates_need_every_value() {
        assert_eq!(fill("a {{x}} b", &[("x", "1")]).unwrap(), "a 1 b");
        assert!(fill("{{y}}", &[]).is_err());
    }
}
