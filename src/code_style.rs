//! Coding standards: indentation, line length, whitespace rules and the
//! formatter to run, per language.
//!
//! A file's style is built from these layers, each overriding the ones
//! before it:
//! 1. the language's own default (`indent = "tab"` in languages.toml);
//! 2. `[code_style.default]` and `[code_style.<language>]` in settings.toml;
//! 3. the project's `.editorconfig` files;
//! 4. the project's `.devixar/code_style.toml` (`[default]`, `[php]`, ...).
//!
//! A `preset` (such as "drupal" or "psr12") fills in the fields it knows,
//! and fields set next to it win.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Command;

use serde::{Deserialize, Serialize};

use crate::languages::LanguageDef;

pub const PROJECT_FILE: &str = ".devixar/code_style.toml";

#[derive(Clone, Debug, Default, PartialEq, Deserialize, Serialize)]
#[serde(default)]
pub struct Style {
    /// A named set of rules; see [`PRESETS`].
    #[serde(skip_serializing_if = "Option::is_none")]
    pub preset: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub indent_size: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hard_tabs: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_line_length: Option<usize>,
    /// Applied when saving.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub trim_trailing_whitespace: Option<bool>,
    /// Applied when saving.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub insert_final_newline: Option<bool>,
    /// A command that formats the file in place, with `${file}` for its
    /// absolute path and `${rel}` for its path in the project. Empty: use
    /// the language server.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub formatter: Option<String>,
    /// Reformat the file when it is saved with Save (not by autosave).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub format_on_save: Option<bool>,
}

pub struct Preset {
    pub id: &'static str,
    pub name: &'static str,
    /// Languages it is meant for.
    pub languages: &'static [&'static str],
    pub style: fn() -> Style,
}

fn base(indent: usize, tabs: bool, max: Option<usize>, formatter: Option<&str>) -> Style {
    Style {
        preset: None,
        indent_size: Some(indent),
        hard_tabs: Some(tabs),
        max_line_length: max,
        trim_trailing_whitespace: Some(true),
        insert_final_newline: Some(true),
        formatter: formatter.map(str::to_string),
        format_on_save: None,
    }
}

pub const PRESETS: &[Preset] = &[
    Preset {
        id: "drupal",
        name: "Drupal (phpcbf)",
        languages: &["php"],
        style: || {
            base(
                2,
                false,
                Some(80),
                Some(
                    "phpcbf --standard=Drupal,DrupalPractice --extensions=php,module,inc,install,test,profile,theme,yml ${file}",
                ),
            )
        },
    },
    Preset {
        id: "psr12",
        name: "PSR-12 (phpcbf)",
        languages: &["php"],
        style: || base(4, false, Some(120), Some("phpcbf --standard=PSR12 ${file}")),
    },
    Preset {
        id: "pint",
        name: "Laravel Pint",
        languages: &["php"],
        style: || base(4, false, Some(120), Some("pint -q ${file}")),
    },
    Preset {
        id: "symfony",
        name: "Symfony (PHP CS Fixer)",
        languages: &["php"],
        style: || {
            base(
                4,
                false,
                Some(120),
                Some("php-cs-fixer fix --quiet --rules=@Symfony ${file}"),
            )
        },
    },
    Preset {
        id: "wordpress",
        name: "WordPress (phpcbf)",
        languages: &["php"],
        style: || base(4, true, None, Some("phpcbf --standard=WordPress ${file}")),
    },
    Preset {
        id: "php-cs-fixer",
        name: "PHP CS Fixer",
        languages: &["php"],
        style: || {
            base(
                4,
                false,
                Some(120),
                Some("php-cs-fixer fix --quiet ${file}"),
            )
        },
    },
    Preset {
        id: "gofmt",
        name: "gofmt",
        languages: &["go"],
        style: || base(4, true, None, Some("gofmt -w ${file}")),
    },
    Preset {
        id: "goimports",
        name: "goimports",
        languages: &["go"],
        style: || base(4, true, None, Some("goimports -w ${file}")),
    },
    Preset {
        id: "rustfmt",
        name: "rustfmt (language server)",
        languages: &["rust"],
        style: || base(4, false, Some(100), None),
    },
    Preset {
        id: "black",
        name: "Black",
        languages: &["python"],
        style: || base(4, false, Some(88), Some("black -q ${file}")),
    },
    Preset {
        id: "ruff",
        name: "Ruff",
        languages: &["python"],
        style: || base(4, false, Some(88), Some("ruff format -q ${file}")),
    },
    Preset {
        id: "prettier",
        name: "Prettier",
        languages: &[
            "javascript",
            "typescript",
            "tsx",
            "css",
            "html",
            "json",
            "yaml",
            "markdown",
        ],
        style: || {
            base(
                2,
                false,
                Some(80),
                Some("prettier --write --log-level warn ${file}"),
            )
        },
    },
    Preset {
        id: "clang-format",
        name: "clang-format",
        languages: &["c", "cpp", "java"],
        style: || base(4, false, Some(100), Some("clang-format -i ${file}")),
    },
    Preset {
        id: "shfmt",
        name: "shfmt",
        languages: &["bash"],
        style: || base(4, false, None, Some("shfmt -w ${file}")),
    },
    Preset {
        id: "ktlint",
        name: "ktlint",
        languages: &["kotlin"],
        style: || base(4, false, Some(120), Some("ktlint -F ${file}")),
    },
    Preset {
        id: "swift-format",
        name: "swift-format",
        languages: &["swift"],
        style: || base(2, false, Some(100), Some("swift-format -i ${file}")),
    },
    Preset {
        id: "sqlfluff",
        name: "SQLFluff",
        languages: &["sql"],
        style: || {
            base(
                4,
                false,
                Some(80),
                Some("sqlfluff fix -q --dialect ansi ${file}"),
            )
        },
    },
];

pub fn preset(id: &str) -> Option<&'static Preset> {
    PRESETS.iter().find(|p| p.id.eq_ignore_ascii_case(id))
}

impl Style {
    /// Fields set in `other` replace these; its preset first, then its own fields.
    pub fn merge(&mut self, other: &Style) {
        if let Some(p) = other.preset.as_deref().and_then(preset) {
            self.merge_fields(&(p.style)());
            self.preset = other.preset.clone();
        }
        self.merge_fields(other);
    }

    fn merge_fields(&mut self, other: &Style) {
        macro_rules! take {
            ($($field:ident),*) => {$(if other.$field.is_some() { self.$field = other.$field.clone(); })*};
        }
        take!(
            indent_size,
            hard_tabs,
            max_line_length,
            trim_trailing_whitespace,
            insert_final_newline,
            formatter,
            format_on_save
        );
    }
}

/// `[default]` and per-language tables, as in settings.toml's `[code_style]`
/// and the project's code_style.toml.
pub type Styles = BTreeMap<String, Style>;

/// Where a file's project keeps its code style: the nearest folder above it
/// with a `.devixar` folder, else `root`.
pub fn project_root(path: &Path, root: &Path) -> PathBuf {
    let mut dir = path.parent();
    while let Some(d) = dir {
        if d.join(".devixar").is_dir() {
            return d.to_path_buf();
        }
        if d == root {
            break;
        }
        dir = d.parent();
    }
    root.to_path_buf()
}

pub fn load_project(root: &Path) -> Result<Styles, String> {
    let path = root.join(PROJECT_FILE);
    match std::fs::read_to_string(&path) {
        Ok(text) => {
            toml::from_str(&text).map_err(|err| format!("{}: {}", path.display(), err.message()))
        }
        Err(_) => Ok(Styles::new()),
    }
}

/// The style for `path`, from all layers.
pub fn resolve(path: &Path, root: &Path, language: Option<&LanguageDef>, global: &Styles) -> Style {
    let lang = language.map(|l| l.id.as_str()).unwrap_or("");
    let mut style = Style::default();
    if language.is_some_and(|l| l.uses_tabs()) {
        style.hard_tabs = Some(true);
    }
    apply_layer(&mut style, global, lang);
    let project = project_root(path, root);
    if let Some(id) = framework_preset(&project, lang) {
        style.merge(&Style {
            preset: Some(id.into()),
            ..Default::default()
        });
    }
    style.merge(&editorconfig(path, root));
    if let Ok(styles) = load_project(&project) {
        apply_layer(&mut style, &styles, lang);
    }
    style
}

/// The preset of the framework the project is built on, when the
/// framework's own formatter is installed in it: Pint for Laravel, the Drupal
/// and WordPress coding standards, PHP CS Fixer for Symfony (with the
/// project's own config when it has one). The project's code style file and
/// .editorconfig still win.
pub fn framework_preset(project: &Path, lang: &str) -> Option<&'static str> {
    use crate::frameworks as fw;
    if lang != "php" {
        return None;
    }
    let installed = |tool: &str| project.join("vendor/bin").join(tool).exists();
    if fw::is_laravel(project) && installed("pint") {
        Some("pint")
    } else if fw::is_drupal(project)
        && project.join("vendor/drupal/coder").is_dir()
        && installed("phpcbf")
    {
        Some("drupal")
    } else if fw::is_wordpress(project)
        && project.join("vendor/wp-coding-standards/wpcs").is_dir()
        && installed("phpcbf")
    {
        Some("wordpress")
    } else if fw::is_symfony(project) && installed("php-cs-fixer") {
        let configured = [".php-cs-fixer.dist.php", ".php-cs-fixer.php"]
            .iter()
            .any(|f| project.join(f).exists());
        Some(if configured {
            "php-cs-fixer"
        } else {
            "symfony"
        })
    } else {
        None
    }
}

fn apply_layer(style: &mut Style, styles: &Styles, lang: &str) {
    if let Some(s) = styles.get("default") {
        style.merge(s);
    }
    if let Some(s) = styles.get(lang) {
        style.merge(s);
    }
}

// ----------------------------------------------------------- editorconfig

/// What `.editorconfig` files say about `path`: the closest file wins, and
/// later sections in a file win over earlier ones.
pub fn editorconfig(path: &Path, root: &Path) -> Style {
    let mut files = Vec::new();
    let mut dir = path.parent();
    while let Some(d) = dir {
        let file = d.join(".editorconfig");
        if let Ok(text) = std::fs::read_to_string(&file) {
            let is_root = parse_editorconfig(&text).0;
            files.push((d.to_path_buf(), text));
            if is_root {
                break;
            }
        }
        if d == root || d.parent().is_none() {
            break;
        }
        dir = d.parent();
    }
    let mut style = Style::default();
    for (dir, text) in files.iter().rev() {
        let Ok(rel) = path.strip_prefix(dir) else {
            continue;
        };
        let rel = rel.to_string_lossy().replace('\\', "/");
        for (glob, props) in parse_editorconfig(text).1 {
            if glob_matches(&glob, &rel) {
                apply_editorconfig(&mut style, &props);
            }
        }
    }
    style
}

type Section = (String, Vec<(String, String)>);

/// (root = true, sections).
fn parse_editorconfig(text: &str) -> (bool, Vec<Section>) {
    let mut is_root = false;
    let mut sections: Vec<Section> = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') || line.starts_with(';') {
            continue;
        }
        if let Some(glob) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
            sections.push((glob.to_string(), Vec::new()));
        } else if let Some((key, value)) = line.split_once('=') {
            let (key, value) = (key.trim().to_lowercase(), value.trim().to_lowercase());
            match sections.last_mut() {
                Some((_, props)) => props.push((key, value)),
                None if key == "root" => is_root = value == "true",
                None => {}
            }
        }
    }
    (is_root, sections)
}

fn glob_matches(glob: &str, rel: &str) -> bool {
    // A glob without a slash matches the name in any folder.
    let pattern = if glob.contains('/') {
        glob.trim_start_matches('/').to_string()
    } else {
        format!("**/{glob}")
    };
    // In editorconfig `**` crosses folders anywhere ("lib/**.php"); globset
    // only allows that for a whole path part.
    let mut fixed = String::new();
    let mut rest = pattern.as_str();
    while let Some(at) = rest.find("**") {
        fixed.push_str(&rest[..at]);
        rest = &rest[at + 2..];
        fixed.push_str(if rest.starts_with('/') { "**" } else { "**/*" });
    }
    fixed.push_str(rest);
    globset::GlobBuilder::new(&fixed)
        .literal_separator(true)
        .build()
        .is_ok_and(|g| g.compile_matcher().is_match(rel))
}

fn apply_editorconfig(style: &mut Style, props: &[(String, String)]) {
    let mut tab_width = None;
    for (key, value) in props {
        match key.as_str() {
            "indent_style" => style.hard_tabs = Some(value == "tab"),
            "indent_size" if value == "tab" => {}
            "indent_size" => style.indent_size = value.parse().ok().or(style.indent_size),
            "tab_width" => tab_width = value.parse().ok(),
            "max_line_length" => style.max_line_length = value.parse().ok(),
            "trim_trailing_whitespace" => style.trim_trailing_whitespace = Some(value == "true"),
            "insert_final_newline" => style.insert_final_newline = Some(value == "true"),
            _ => {}
        }
    }
    if style.indent_size.is_none() {
        style.indent_size = tab_width;
    }
}

// --------------------------------------------------------------- formatter

/// The command line to run for `formatter` on `path`, preferring the
/// project's own copy of the tool (`vendor/bin`, `node_modules/.bin`), and
/// running it inside DDEV when the project uses DDEV and the tool is only
/// there.
pub fn formatter_command(formatter: &str, path: &Path, root: &Path) -> Vec<String> {
    let rel = path
        .strip_prefix(root)
        .unwrap_or(path)
        .to_string_lossy()
        .to_string();
    let file = path.to_string_lossy().to_string();
    let mut words = split_words(formatter);
    if words.is_empty() {
        return words;
    }
    let tool = words[0].clone();
    let on_path = which(&tool);
    let mut in_ddev = false;
    if !tool.contains('/') {
        let vendor = root.join("vendor/bin").join(&tool);
        let node = root.join("node_modules/.bin").join(&tool);
        if vendor.exists() && which("php") {
            words[0] = vendor.to_string_lossy().to_string();
        } else if node.exists() {
            words[0] = node.to_string_lossy().to_string();
        } else if !on_path && root.join(".ddev").is_dir() && vendor.exists() {
            words[0] = format!("vendor/bin/{tool}");
            words.splice(0..0, ["ddev".to_string(), "exec".to_string()]);
            in_ddev = true;
        }
    }
    for word in &mut words {
        // Inside the container the project is the working folder.
        let path = if in_ddev { &rel } else { &file };
        *word = word.replace("${file}", path).replace("${rel}", &rel);
    }
    words
}

fn which(tool: &str) -> bool {
    std::env::var_os("PATH")
        .is_some_and(|paths| std::env::split_paths(&paths).any(|dir| dir.join(tool).is_file()))
}

/// Splits a command line on spaces, keeping quoted parts together.
fn split_words(line: &str) -> Vec<String> {
    let mut words = Vec::new();
    let mut word = String::new();
    let mut quote = None;
    let mut has_word = false;
    for ch in line.chars() {
        match (quote, ch) {
            (Some(q), c) if c == q => quote = None,
            (Some(_), c) => word.push(c),
            (None, '"' | '\'') => {
                quote = Some(ch);
                has_word = true;
            }
            (None, c) if c.is_whitespace() => {
                if has_word || !word.is_empty() {
                    words.push(std::mem::take(&mut word));
                    has_word = false;
                }
            }
            (None, c) => word.push(c),
        }
    }
    if has_word || !word.is_empty() {
        words.push(word);
    }
    words
}

/// Runs the formatter on the file on disk. Formatters report "fixed
/// something" in different ways (phpcbf exits with 1), so success is judged
/// by whether it ran and did not print an error with a failure code.
pub fn run_formatter(formatter: &str, path: &Path, root: &Path) -> Result<(), String> {
    let words = formatter_command(formatter, path, root);
    let Some((program, args)) = words.split_first() else {
        return Err("The formatter command is empty.".into());
    };
    let output = Command::new(program)
        .args(args)
        .current_dir(root)
        .output()
        .map_err(|err| format!("Could not run {program}: {err}"))?;
    let tool = Path::new(program)
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_default();
    let ok = output.status.success()
        || (tool == "phpcbf" && matches!(output.status.code(), Some(1 | 2)));
    if ok {
        Ok(())
    } else {
        let mut text = String::from_utf8_lossy(&output.stderr).trim().to_string();
        if text.is_empty() {
            text = String::from_utf8_lossy(&output.stdout).trim().to_string();
        }
        let text: String = text.lines().take(6).collect::<Vec<_>>().join("\n");
        Err(format!("{tool} failed: {text}"))
    }
}

/// The text with trailing whitespace removed and/or a final newline added,
/// as the style asks; `keep_line` (0-based) is left alone. `None` when
/// nothing changes.
pub fn on_save(text: &str, style: &Style, keep_line: Option<usize>) -> Option<String> {
    let mut out = text.to_string();
    if style.trim_trailing_whitespace == Some(true) {
        let trimmed: Vec<&str> = out
            .split('\n')
            .enumerate()
            .map(|(i, l)| {
                if Some(i) == keep_line {
                    l
                } else {
                    l.trim_end_matches([' ', '\t'])
                }
            })
            .collect();
        out = trimmed.join("\n");
    }
    if style.insert_final_newline == Some(true) && !out.is_empty() && !out.ends_with('\n') {
        out.push('\n');
    }
    (out != text).then_some(out)
}

/// A starter project file: the project's JetBrains code style when it has
/// one (`.idea/codeStyles`), else the preset the project seems to use.
pub fn project_template(root: &Path) -> String {
    let from_idea =
        crate::import::jetbrains_project_style(root).filter(|styles| !styles.is_empty());
    let drupal = crate::frameworks::is_drupal(root);
    let php_preset = framework_preset(root, "php");
    let mut text = String::from(
        "# Coding standards for this project. They override the global ones\n\
         # (Settings → Code Style) and .editorconfig.\n\
         #\n\
         # Fields: preset, indent_size, hard_tabs, max_line_length,\n\
         # trim_trailing_whitespace, insert_final_newline, formatter,\n\
         # format_on_save.\n\
         # formatter is a command run on the saved file: ${file} is its path,\n\
         # ${rel} its path in the project. Without one, Reformat uses the\n\
         # language server.\n\
         #\n# Presets:",
    );
    for p in PRESETS {
        text.push_str(&format!(
            "\n#   {:<14} {} ({})",
            p.id,
            p.name,
            p.languages.join(", ")
        ));
    }
    if let Some(styles) = from_idea {
        text.push_str("\n\n# From the project's JetBrains code style (.idea/codeStyles).\n");
        for (language, style) in styles {
            text.push_str(&format!("\n[{language}]\n"));
            if let Some(n) = style.indent_size {
                text.push_str(&format!("indent_size = {n}\n"));
            }
            if let Some(t) = style.hard_tabs {
                text.push_str(&format!("hard_tabs = {t}\n"));
            }
            if let Some(n) = style.max_line_length {
                text.push_str(&format!("max_line_length = {n}\n"));
            }
            if let Some(t) = style.trim_trailing_whitespace {
                text.push_str(&format!("trim_trailing_whitespace = {t}\n"));
            }
            if let Some(t) = style.insert_final_newline {
                text.push_str(&format!("insert_final_newline = {t}\n"));
            }
        }
        if let Some(id) = php_preset {
            text.push_str(&format!(
                "\n# Reformat with the framework's rules:\n# [php]\n# preset = \"{id}\"\n"
            ));
        }
        return text;
    }
    text.push_str("\n\n[default]\ntrim_trailing_whitespace = true\ninsert_final_newline = true\n");
    if let Some(id) = php_preset {
        text.push_str(&format!("\n[php]\npreset = \"{id}\"\n"));
    }
    if drupal {
        text.push_str("\n[javascript]\nindent_size = 2\n\n[css]\nindent_size = 2\n\n[yaml]\nindent_size = 2\n");
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn framework_presets() {
        let dir = std::env::temp_dir().join(format!("devixar-fwstyle-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        for f in ["artisan", "bootstrap/app.php", "vendor/bin/pint"] {
            std::fs::create_dir_all(dir.join(f).parent().unwrap()).unwrap();
            std::fs::write(dir.join(f), "").unwrap();
        }
        assert_eq!(framework_preset(&dir, "php"), Some("pint"));
        assert_eq!(framework_preset(&dir, "javascript"), None);
        let php = crate::languages::Languages::builtin().get("php").unwrap();
        let style = resolve(
            &dir.join("app/Models/User.php"),
            &dir,
            Some(&php),
            &Styles::new(),
        );
        assert_eq!(style.formatter.as_deref(), Some("pint -q ${file}"));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn presets_and_overrides() {
        let mut style = Style::default();
        style.merge(&Style {
            preset: Some("drupal".into()),
            max_line_length: Some(120),
            ..Default::default()
        });
        assert_eq!(style.indent_size, Some(2));
        assert_eq!(style.max_line_length, Some(120));
        assert!(
            style
                .formatter
                .as_deref()
                .unwrap()
                .starts_with("phpcbf --standard=Drupal")
        );
    }

    #[test]
    fn editorconfig_sections() {
        let text = "root = true\n[*]\nindent_style = space\nindent_size = 4\n[*.{js,ts}]\nindent_size = 2\n[Makefile]\nindent_style = tab\n[lib/**.php]\nmax_line_length = 80\n";
        let (is_root, sections) = parse_editorconfig(text);
        assert!(is_root);
        let style_for = |rel: &str| {
            let mut style = Style::default();
            for (glob, props) in &sections {
                if glob_matches(glob, rel) {
                    apply_editorconfig(&mut style, props);
                }
            }
            style
        };
        assert_eq!(style_for("src/app.ts").indent_size, Some(2));
        assert_eq!(style_for("src/app.go").indent_size, Some(4));
        assert_eq!(style_for("sub/Makefile").hard_tabs, Some(true));
        assert_eq!(style_for("lib/a/b.php").max_line_length, Some(80));
        assert_eq!(style_for("src/b.php").max_line_length, None);
    }

    #[test]
    fn project_layers() {
        let root = std::env::temp_dir().join(format!("devixar-style-{}", std::process::id()));
        std::fs::create_dir_all(root.join(".devixar")).unwrap();
        std::fs::write(
            root.join(".editorconfig"),
            "root = true\n[*]\nindent_size = 3\n",
        )
        .unwrap();
        std::fs::write(root.join(PROJECT_FILE), "[php]\npreset = \"psr12\"\n").unwrap();
        let php = LanguageDef {
            id: "php".into(),
            ..Default::default()
        };
        let go = LanguageDef {
            id: "go".into(),
            indent: Some("tab".into()),
            ..Default::default()
        };
        let mut global = Styles::new();
        global.insert(
            "default".into(),
            Style {
                indent_size: Some(8),
                ..Default::default()
            },
        );
        assert_eq!(
            resolve(&root.join("a.php"), &root, Some(&php), &global).indent_size,
            Some(4)
        );
        let go_style = resolve(&root.join("a.go"), &root, Some(&go), &global);
        assert_eq!(
            (go_style.indent_size, go_style.hard_tabs),
            (Some(3), Some(true))
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn save_rules() {
        let style = Style {
            trim_trailing_whitespace: Some(true),
            insert_final_newline: Some(true),
            ..Default::default()
        };
        assert_eq!(on_save("a  \nb\t", &style, None).as_deref(), Some("a\nb\n"));
        assert_eq!(
            on_save("a  \nb \n", &style, Some(0)).as_deref(),
            Some("a  \nb\n")
        );
        assert_eq!(on_save("a\n", &style, None), None);
    }

    #[test]
    fn command_words() {
        assert_eq!(
            split_words(r#"phpcbf --standard="Drupal, X" ${file}"#),
            ["phpcbf", "--standard=Drupal, X", "${file}"]
        );
        let words = formatter_command("gofmt -w ${file}", Path::new("/p/a.go"), Path::new("/p"));
        assert_eq!(words.last().unwrap(), "/p/a.go");
    }
}
