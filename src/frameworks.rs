//! Frameworks a project is built on, recognized from its files. They add
//! tasks, documentation and a default formatter.

use std::io::Read as _;
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Framework {
    Drupal,
    Laravel,
    Symfony,
    WordPress,
    NextJs,
}

impl Framework {
    pub fn name(self) -> &'static str {
        match self {
            Self::Drupal => "Drupal",
            Self::Laravel => "Laravel",
            Self::Symfony => "Symfony",
            Self::WordPress => "WordPress",
            Self::NextJs => "Next.js",
        }
    }

    /// DevDocs docsets for it. DevDocs' Drupal docs end at 8.1, so none.
    pub fn docsets(self) -> &'static [&'static str] {
        match self {
            Self::Drupal => &[],
            Self::Laravel => &["laravel"],
            Self::Symfony => &["symfony", "twig"],
            Self::WordPress => &["wordpress"],
            Self::NextJs => &["nextjs", "react"],
        }
    }
}

/// The frameworks of the project in `dir` itself.
pub fn detect(dir: &Path) -> Vec<Framework> {
    let mut found = Vec::new();
    if is_drupal(dir) {
        found.push(Framework::Drupal);
    }
    if is_laravel(dir) {
        found.push(Framework::Laravel);
    }
    if is_symfony(dir) {
        found.push(Framework::Symfony);
    }
    if is_wordpress(dir) {
        found.push(Framework::WordPress);
    }
    if is_next(dir) {
        found.push(Framework::NextJs);
    }
    found
}

/// The frameworks of a project and of its top-level folders, such as a
/// Next.js front end in `frontend/` next to a Drupal back end.
pub fn detect_project(root: &Path) -> Vec<Framework> {
    let mut found = detect(root);
    if let Ok(entries) = std::fs::read_dir(root) {
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().to_string();
            if name.starts_with('.')
                || matches!(
                    name.as_str(),
                    "node_modules" | "vendor" | "target" | "dist" | "build"
                )
            {
                continue;
            }
            if entry.file_type().is_ok_and(|t| t.is_dir()) {
                for framework in detect(&entry.path()) {
                    if !found.contains(&framework) {
                        found.push(framework);
                    }
                }
            }
        }
    }
    found
}

/// A Drupal site (its web root), or a module or theme of its own repository.
pub fn is_drupal(dir: &Path) -> bool {
    crate::tasks::drupal_web_root(dir).is_some()
        || dir.join("core/lib/Drupal.php").exists()
        || has_info_yml(dir)
}

fn has_info_yml(dir: &Path) -> bool {
    std::fs::read_dir(dir).is_ok_and(|entries| {
        entries
            .flatten()
            .any(|e| e.file_name().to_string_lossy().ends_with(".info.yml"))
    })
}

pub fn is_laravel(dir: &Path) -> bool {
    dir.join("artisan").is_file()
        && (dir.join("bootstrap/app.php").exists()
            || read_head(&dir.join("composer.json")).contains("laravel/framework"))
}

pub fn is_symfony(dir: &Path) -> bool {
    dir.join("bin/console").is_file()
        && (dir.join("symfony.lock").exists() || dir.join("config/bundles.php").exists())
}

pub fn is_wordpress(dir: &Path) -> bool {
    wordpress_root(dir).is_some() || wordpress_extension(dir).is_some() || {
        let composer = read_head(&dir.join("composer.json"));
        [
            "roots/wordpress",
            "johnpbloch/wordpress",
            "\"wordpress-plugin\"",
            "\"wordpress-theme\"",
        ]
        .iter()
        .any(|marker| composer.contains(marker))
    }
}

/// The folder holding WordPress itself (`wp-load.php`): the project, or
/// where Bedrock and the usual layouts keep it.
pub fn wordpress_root(dir: &Path) -> Option<PathBuf> {
    [
        "",
        "web/wp",
        "wp",
        "web",
        "public",
        "public_html",
        "htdocs",
        "wordpress",
    ]
    .into_iter()
    .map(|sub| {
        if sub.is_empty() {
            dir.to_path_buf()
        } else {
            dir.join(sub)
        }
    })
    .find(|d| d.join("wp-load.php").exists())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WpExtension {
    Theme,
    Plugin,
}

/// A theme (`style.css` with a `Theme Name:` header) or plugin (a PHP file
/// with a `Plugin Name:` header) kept in its own repository.
pub fn wordpress_extension(dir: &Path) -> Option<WpExtension> {
    if read_head(&dir.join("style.css")).contains("Theme Name:") {
        return Some(WpExtension::Theme);
    }
    let entries = std::fs::read_dir(dir).ok()?;
    entries
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().ends_with(".php"))
        .take(40)
        .any(|e| read_head(&e.path()).contains("Plugin Name:"))
        .then_some(WpExtension::Plugin)
}

pub fn is_next(dir: &Path) -> bool {
    if [
        "next.config.js",
        "next.config.mjs",
        "next.config.ts",
        "next.config.cjs",
    ]
    .iter()
    .any(|f| dir.join(f).exists())
    {
        return true;
    }
    let Ok(text) = std::fs::read_to_string(dir.join("package.json")) else {
        return false;
    };
    let Ok(json) = serde_json::from_str::<serde_json::Value>(&text) else {
        return false;
    };
    ["dependencies", "devDependencies"]
        .iter()
        .any(|key| json.get(key).and_then(|d| d.get("next")).is_some())
}

/// The first 8 KB of a file, where headers and dependency lists are.
fn read_head(path: &Path) -> String {
    let Ok(file) = std::fs::File::open(path) else {
        return String::new();
    };
    let mut buf = Vec::new();
    let _ = file.take(8192).read_to_end(&mut buf);
    String::from_utf8_lossy(&buf).into_owned()
}

/// The URL path a Next.js page or route handler serves, for a file in the
/// `app/` or `pages/` folder of the Next.js project at `dir`. A dynamic
/// segment (`[slug]`) cuts the path there, since its value is unknown.
pub fn next_route(dir: &Path, file: &Path) -> Option<String> {
    let rel = file.strip_prefix(dir).ok()?;
    let parts: Vec<String> = rel
        .components()
        .map(|c| c.as_os_str().to_string_lossy().to_string())
        .collect();
    let (router, rest) = match parts.as_slice() {
        [first, rest @ ..] if first == "app" || first == "pages" => (first.as_str(), rest),
        [src, first, rest @ ..] if src == "src" && (first == "app" || first == "pages") => {
            (first.as_str(), rest)
        }
        _ => return None,
    };
    let (name, folders) = rest.split_last()?;
    let stem = name.split('.').next().unwrap_or(name);
    let mut segments: Vec<&str> = folders.iter().map(String::as_str).collect();
    if router == "app" {
        if !matches!(stem, "page" | "route") {
            return None;
        }
    } else {
        // _app, _document and _error are not pages.
        if stem.starts_with('_') {
            return None;
        }
        if stem != "index" {
            segments.push(stem);
        }
    }
    let mut path = String::new();
    for segment in segments {
        // Route groups, parallel routes and private folders are not in the URL.
        if segment.starts_with('(') || segment.starts_with('@') || segment.starts_with('_') {
            if segment.starts_with('_') {
                return None;
            }
            continue;
        }
        if segment.starts_with('[') {
            break;
        }
        path.push('/');
        path.push_str(segment);
    }
    Some(if path.is_empty() { "/".into() } else { path })
}

/// The port `next dev` listens on: from the dev script's `-p`/`--port`, else 3000.
pub fn next_dev_port(dir: &Path) -> u16 {
    let script = std::fs::read_to_string(dir.join("package.json"))
        .ok()
        .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok())
        .and_then(|j| j.get("scripts")?.get("dev")?.as_str().map(str::to_string))
        .unwrap_or_default();
    let words: Vec<&str> = script.split_whitespace().collect();
    for (i, word) in words.iter().enumerate() {
        if let Some(port) = word
            .strip_prefix("--port=")
            .or_else(|| word.strip_prefix("-p="))
            && let Ok(port) = port.parse()
        {
            return port;
        }
        if (*word == "-p" || *word == "--port")
            && let Some(port) = words.get(i + 1).and_then(|p| p.parse().ok())
        {
            return port;
        }
    }
    3000
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture(name: &str, files: &[(&str, &str)]) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("devixar-fw-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        for (path, text) in files {
            let path = dir.join(path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        }
        dir
    }

    #[test]
    fn detects_frameworks() {
        let laravel = fixture(
            "laravel",
            &[
                ("artisan", ""),
                ("bootstrap/app.php", ""),
                ("composer.json", "{}"),
            ],
        );
        assert_eq!(detect(&laravel), [Framework::Laravel]);
        let symfony = fixture(
            "symfony",
            &[("bin/console", ""), ("config/bundles.php", "")],
        );
        assert_eq!(detect(&symfony), [Framework::Symfony]);
        let bedrock = fixture(
            "bedrock",
            &[("web/wp/wp-load.php", ""), ("composer.json", "{}")],
        );
        assert_eq!(detect(&bedrock), [Framework::WordPress]);
        let plugin = fixture(
            "wp-plugin",
            &[(
                "my-plugin.php",
                "<?php\n/**\n * Plugin Name: My Plugin\n */\n",
            )],
        );
        assert_eq!(wordpress_extension(&plugin), Some(WpExtension::Plugin));
        let theme = fixture("wp-theme", &[("style.css", "/*\nTheme Name: Mine\n*/")]);
        assert_eq!(wordpress_extension(&theme), Some(WpExtension::Theme));
        let module = fixture(
            "drupal-module",
            &[("mymodule.info.yml", "name: Mine\ntype: module\n")],
        );
        assert_eq!(detect(&module), [Framework::Drupal]);
        let headless = fixture(
            "headless",
            &[
                ("web/core/lib/Drupal.php", ""),
                (
                    "frontend/package.json",
                    r#"{"dependencies":{"next":"16.0.0"}}"#,
                ),
            ],
        );
        assert_eq!(detect(&headless), [Framework::Drupal]);
        assert_eq!(
            detect_project(&headless),
            [Framework::Drupal, Framework::NextJs]
        );
        for dir in [laravel, symfony, bedrock, plugin, theme, module, headless] {
            let _ = std::fs::remove_dir_all(dir);
        }
    }

    #[test]
    fn next_routes() {
        let dir = Path::new("/p");
        let route = |file: &str| next_route(dir, &dir.join(file));
        assert_eq!(route("app/page.tsx").as_deref(), Some("/"));
        assert_eq!(route("src/app/blog/page.tsx").as_deref(), Some("/blog"));
        assert_eq!(
            route("app/(marketing)/about/page.mdx").as_deref(),
            Some("/about")
        );
        assert_eq!(route("app/blog/[slug]/page.tsx").as_deref(), Some("/blog"));
        assert_eq!(
            route("app/api/health/route.ts").as_deref(),
            Some("/api/health")
        );
        assert_eq!(route("app/blog/layout.tsx"), None);
        assert_eq!(route("app/_components/x/page.tsx"), None);
        assert_eq!(route("pages/index.tsx").as_deref(), Some("/"));
        assert_eq!(route("pages/about.tsx").as_deref(), Some("/about"));
        assert_eq!(route("pages/_app.tsx"), None);
        assert_eq!(route("pages/api/users.ts").as_deref(), Some("/api/users"));
        assert_eq!(route("components/x.tsx"), None);
    }

    #[test]
    fn next_port_from_dev_script() {
        let dir = fixture(
            "next-port",
            &[(
                "package.json",
                r#"{"scripts":{"dev":"next dev --turbopack -p 3100"}}"#,
            )],
        );
        assert_eq!(next_dev_port(&dir), 3100);
        std::fs::write(
            dir.join("package.json"),
            r#"{"scripts":{"dev":"next dev"}}"#,
        )
        .unwrap();
        assert_eq!(next_dev_port(&dir), 3000);
        let _ = std::fs::remove_dir_all(dir);
    }
}
