//! The language version a project uses, for the status bar ("PHP 8.3") and
//! the language servers (intelephense's PHP version).
//!
//! What the project says wins: DDEV, Lando, version files, then the
//! manifest's requirement. Without any, the version installed here.

use std::path::Path;

/// A version and where it came from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Runtime {
    /// "PHP 8.3", "Node 22", "Go 1.23", "Rust 1.80+".
    pub label: String,
    /// Just the version: "8.3", "22", "1.80".
    pub version: String,
    /// ".ddev/config.yaml", "composer.json requires ^8.3", "installed".
    pub source: String,
}

fn read(root: &Path, rel: &str) -> Option<String> {
    std::fs::read_to_string(root.join(rel)).ok()
}

/// `key: value` in a simple YAML file, quotes removed.
fn yaml_value(text: &str, key: &str) -> Option<String> {
    text.lines().find_map(|line| {
        let rest = line
            .trim_start()
            .strip_prefix(key)?
            .trim_start()
            .strip_prefix(':')?;
        let value = rest.split('#').next()?.trim().trim_matches(['"', '\'']);
        (!value.is_empty()).then(|| value.to_string())
    })
}

/// `name 1.2.3` from asdf/mise's .tool-versions.
fn tool_versions(root: &Path, names: &[&str]) -> Option<String> {
    let text = read(root, ".tool-versions")?;
    text.lines().find_map(|line| {
        let mut parts = line.split_whitespace();
        let name = parts.next()?;
        names
            .contains(&name)
            .then(|| parts.next().map(str::to_string))
            .flatten()
    })
}

/// The lowest version a requirement such as "^8.1 || ^8.2", ">=3.10" or
/// "~1.80" allows: "8.1", "3.10", "1.80".
pub fn lowest(requirement: &str) -> Option<String> {
    requirement
        .split("||")
        .flat_map(|part| part.split(['|', ',']))
        .filter_map(|part| {
            let part = part
                .trim()
                .trim_start_matches(['^', '~', '>', '=', 'v', ' ']);
            if part.starts_with('<') {
                return None;
            }
            let version: String = part
                .chars()
                .take_while(|c| c.is_ascii_digit() || *c == '.')
                .collect();
            let version = version.trim_end_matches('.').to_string();
            let nums: Vec<u64> = version.split('.').filter_map(|n| n.parse().ok()).collect();
            (!nums.is_empty()).then_some((nums, version))
        })
        .min_by(|a, b| a.0.cmp(&b.0))
        .map(|(_, v)| v)
}

/// "8.3.4" → "8.3".
fn major_minor(version: &str) -> String {
    version.split('.').take(2).collect::<Vec<_>>().join(".")
}

fn runtime(name: &str, version: String, source: impl Into<String>, at_least: bool) -> Runtime {
    let plus = if at_least { "+" } else { "" };
    Runtime {
        label: format!("{name} {version}{plus}"),
        version,
        source: source.into(),
    }
}

/// What the project's files say, without running anything.
pub fn declared(root: &Path, language: &str) -> Option<Runtime> {
    match language {
        "php" | "twig" => php(root),
        "javascript" | "typescript" | "tsx" | "jsx" | "vue" => node(root),
        "go" => go(root),
        "rust" => rust(root),
        "python" => python(root),
        "ruby" => ruby(root),
        "java" | "kotlin" => java(root),
        "swift" => swift(root),
        _ => None,
    }
}

fn php(root: &Path) -> Option<Runtime> {
    if let Some(v) = read(root, ".ddev/config.yaml").and_then(|t| yaml_value(&t, "php_version")) {
        return Some(runtime("PHP", v, ".ddev/config.yaml", false));
    }
    if let Some(v) = read(root, ".lando.yml").and_then(|t| yaml_value(&t, "php")) {
        return Some(runtime("PHP", v, ".lando.yml", false));
    }
    if let Some(v) = read(root, ".php-version")
        .map(|t| t.trim().to_string())
        .filter(|v| !v.is_empty())
    {
        return Some(runtime("PHP", major_minor(&v), ".php-version", false));
    }
    if let Some(v) = tool_versions(root, &["php"]) {
        return Some(runtime("PHP", major_minor(&v), ".tool-versions", false));
    }
    let composer: serde_json::Value = serde_json::from_str(&read(root, "composer.json")?).ok()?;
    if let Some(v) = composer
        .pointer("/config/platform/php")
        .and_then(|v| v.as_str())
    {
        return Some(runtime(
            "PHP",
            major_minor(v),
            "composer.json config.platform",
            false,
        ));
    }
    let requirement = composer.pointer("/require/php").and_then(|v| v.as_str())?;
    let v = lowest(requirement)?;
    Some(runtime(
        "PHP",
        major_minor(&v),
        format!("composer.json requires {requirement}"),
        true,
    ))
}

fn node(root: &Path) -> Option<Runtime> {
    for file in [".nvmrc", ".node-version"] {
        if let Some(v) = read(root, file)
            .map(|t| t.trim().trim_start_matches('v').to_string())
            .filter(|v| !v.is_empty())
        {
            return Some(runtime("Node", v, file, false));
        }
    }
    if let Some(v) = tool_versions(root, &["nodejs", "node"]) {
        return Some(runtime("Node", v, ".tool-versions", false));
    }
    if let Some(v) = read(root, ".ddev/config.yaml").and_then(|t| yaml_value(&t, "nodejs_version"))
    {
        return Some(runtime("Node", v, ".ddev/config.yaml", false));
    }
    let package: serde_json::Value = serde_json::from_str(&read(root, "package.json")?).ok()?;
    if let Some(v) = package.pointer("/volta/node").and_then(|v| v.as_str()) {
        return Some(runtime("Node", v.to_string(), "package.json volta", false));
    }
    let requirement = package.pointer("/engines/node").and_then(|v| v.as_str())?;
    Some(runtime(
        "Node",
        lowest(requirement)?,
        format!("package.json engines {requirement}"),
        true,
    ))
}

fn go(root: &Path) -> Option<Runtime> {
    let text = read(root, "go.mod")?;
    if let Some(v) = text
        .lines()
        .find_map(|l| l.trim().strip_prefix("toolchain go"))
    {
        return Some(runtime(
            "Go",
            v.trim().to_string(),
            "go.mod toolchain",
            false,
        ));
    }
    let v = text
        .lines()
        .find_map(|l| l.trim().strip_prefix("go ").map(|v| v.trim().to_string()))?;
    Some(runtime("Go", v, "go.mod", false))
}

fn rust(root: &Path) -> Option<Runtime> {
    for file in ["rust-toolchain.toml", "rust-toolchain"] {
        let Some(text) = read(root, file) else {
            continue;
        };
        let channel = match toml::from_str::<toml::Value>(&text) {
            Ok(value) => value
                .get("toolchain")
                .and_then(|t| t.get("channel"))
                .and_then(|c| c.as_str())
                .map(str::to_string),
            Err(_) => Some(text.trim().to_string()),
        };
        if let Some(channel) = channel.filter(|c| !c.is_empty()) {
            return Some(Runtime {
                label: format!("Rust {channel}"),
                version: channel,
                source: file.into(),
            });
        }
    }
    let manifest: toml::Value = toml::from_str(&read(root, "Cargo.toml")?).ok()?;
    let v = manifest
        .get("package")
        .and_then(|p| p.get("rust-version"))
        .or_else(|| {
            manifest
                .get("workspace")
                .and_then(|w| w.get("package"))
                .and_then(|p| p.get("rust-version"))
        })
        .and_then(|v| v.as_str())?;
    Some(runtime(
        "Rust",
        v.to_string(),
        "Cargo.toml rust-version",
        true,
    ))
}

fn python(root: &Path) -> Option<Runtime> {
    if let Some(v) = read(root, ".python-version")
        .and_then(|t| t.lines().next().map(|l| l.trim().to_string()))
        .filter(|v| !v.is_empty())
    {
        return Some(runtime("Python", major_minor(&v), ".python-version", false));
    }
    if let Some(v) = tool_versions(root, &["python"]) {
        return Some(runtime("Python", major_minor(&v), ".tool-versions", false));
    }
    let pyproject: toml::Value = toml::from_str(&read(root, "pyproject.toml")?).ok()?;
    let requirement = pyproject
        .get("project")
        .and_then(|p| p.get("requires-python"))
        .or_else(|| {
            pyproject
                .get("tool")
                .and_then(|t| t.get("poetry"))
                .and_then(|p| p.get("dependencies"))
                .and_then(|d| d.get("python"))
        })
        .and_then(|v| v.as_str())?;
    Some(runtime(
        "Python",
        lowest(requirement)?,
        format!("pyproject.toml requires {requirement}"),
        true,
    ))
}

fn ruby(root: &Path) -> Option<Runtime> {
    if let Some(v) = read(root, ".ruby-version")
        .map(|t| t.trim().trim_start_matches("ruby-").to_string())
        .filter(|v| !v.is_empty())
    {
        return Some(runtime("Ruby", major_minor(&v), ".ruby-version", false));
    }
    if let Some(v) = tool_versions(root, &["ruby"]) {
        return Some(runtime("Ruby", major_minor(&v), ".tool-versions", false));
    }
    let gemfile = read(root, "Gemfile")?;
    let line = gemfile
        .lines()
        .find(|l| l.trim_start().starts_with("ruby "))?;
    let v = line.split(['"', '\'']).nth(1)?;
    Some(runtime(
        "Ruby",
        lowest(v)?,
        "Gemfile",
        v.contains(['>', '~']),
    ))
}

fn java(root: &Path) -> Option<Runtime> {
    if let Some(v) = read(root, ".java-version")
        .map(|t| t.trim().to_string())
        .filter(|v| !v.is_empty())
    {
        return Some(runtime("Java", v, ".java-version", false));
    }
    if let Some(pom) = read(root, "pom.xml") {
        for tag in [
            "maven.compiler.release",
            "java.version",
            "maven.compiler.source",
        ] {
            let open = format!("<{tag}>");
            if let Some(v) = pom
                .split(&open)
                .nth(1)
                .and_then(|rest| rest.split('<').next())
            {
                return Some(runtime("Java", v.trim().to_string(), "pom.xml", false));
            }
        }
    }
    for file in ["build.gradle.kts", "build.gradle"] {
        let Some(text) = read(root, file) else {
            continue;
        };
        if let Some(v) = text
            .split("JavaLanguageVersion.of(")
            .nth(1)
            .and_then(|r| r.split(')').next())
        {
            return Some(runtime("Java", v.trim().to_string(), file, false));
        }
        if let Some(v) = text.split("JavaVersion.VERSION_").nth(1) {
            let v: String = v
                .chars()
                .take_while(|c| c.is_ascii_digit() || *c == '_')
                .collect();
            return Some(runtime("Java", v.replace('_', "."), file, false));
        }
    }
    None
}

fn swift(root: &Path) -> Option<Runtime> {
    let text = read(root, "Package.swift")?;
    let v = text
        .lines()
        .next()?
        .split("swift-tools-version:")
        .nth(1)?
        .trim()
        .to_string();
    Some(runtime("Swift", v, "Package.swift tools version", true))
}

/// The installed version, by running the language's command. Slow: call it
/// off the UI thread.
pub fn installed(language: &str) -> Option<Runtime> {
    let (name, program, args): (&str, &str, &[&str]) = match language {
        "php" | "twig" => ("PHP", "php", &["-r", "echo PHP_VERSION;"]),
        "javascript" | "typescript" | "tsx" | "jsx" | "vue" => ("Node", "node", &["--version"]),
        "go" => ("Go", "go", &["env", "GOVERSION"]),
        "rust" => ("Rust", "rustc", &["--version"]),
        "python" => ("Python", "python3", &["--version"]),
        "ruby" => ("Ruby", "ruby", &["-e", "print RUBY_VERSION"]),
        "java" => ("Java", "java", &["-version"]),
        _ => return None,
    };
    let program = crate::languages::which(program)?;
    let out = std::process::Command::new(program)
        .args(args)
        .output()
        .ok()?;
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    let version = text
        .split(|c: char| !(c.is_ascii_digit() || c == '.'))
        .find(|part| {
            part.contains('.') && part.chars().next().is_some_and(|c| c.is_ascii_digit())
        })?;
    Some(Runtime {
        label: format!("{name} {}", major_minor(version)),
        version: version.to_string(),
        source: "installed on this computer".into(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Dir(std::path::PathBuf);

    impl Dir {
        fn path(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn project(files: &[(&str, &str)]) -> Dir {
        use std::sync::atomic::{AtomicUsize, Ordering};
        static N: AtomicUsize = AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!(
            "devixar-runtimes-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::SeqCst)
        ));
        for (path, text) in files {
            let path = dir.join(path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        }
        Dir(dir)
    }

    #[test]
    fn lowest_versions() {
        assert_eq!(lowest("^8.1 || ^8.2").as_deref(), Some("8.1"));
        assert_eq!(lowest(">=3.10,<4").as_deref(), Some("3.10"));
        assert_eq!(lowest("~1.80").as_deref(), Some("1.80"));
        assert_eq!(lowest(">= 20.9.0").as_deref(), Some("20.9.0"));
        assert_eq!(lowest("*"), None);
    }

    #[test]
    fn php_prefers_ddev_over_composer() {
        let dir = project(&[
            (
                ".ddev/config.yaml",
                "name: site\ntype: drupal11\nphp_version: \"8.3\"\n",
            ),
            ("composer.json", r#"{"require": {"php": ">=8.1"}}"#),
        ]);
        let php = declared(dir.path(), "php").unwrap();
        assert_eq!(php.label, "PHP 8.3");
        assert_eq!(php.source, ".ddev/config.yaml");
        let dir = project(&[("composer.json", r#"{"require": {"php": "^8.2"}}"#)]);
        assert_eq!(declared(dir.path(), "php").unwrap().label, "PHP 8.2+");
    }

    #[test]
    fn other_languages() {
        let dir = project(&[
            (".nvmrc", "v22\n"),
            ("go.mod", "module x\n\ngo 1.23\n"),
            (
                "Cargo.toml",
                "[package]\nname = \"x\"\nrust-version = \"1.80\"\n",
            ),
            (
                "pyproject.toml",
                "[project]\nrequires-python = \">=3.11\"\n",
            ),
        ]);
        assert_eq!(declared(dir.path(), "typescript").unwrap().label, "Node 22");
        assert_eq!(declared(dir.path(), "go").unwrap().label, "Go 1.23");
        assert_eq!(declared(dir.path(), "rust").unwrap().label, "Rust 1.80+");
        assert_eq!(
            declared(dir.path(), "python").unwrap().label,
            "Python 3.11+"
        );
        assert!(declared(dir.path(), "css").is_none());
    }
}
