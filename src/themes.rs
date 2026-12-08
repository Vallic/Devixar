//! Appearance: the interface theme (Devixar's light and dark, from the
//! design, or one from the user's `themes` folder), the syntax color scheme
//! chosen in settings, and the fonts.
//!
//! Syntax schemes are compact palettes (`assets/themes/syntax.toml`, and the
//! user's `themes/*.toml`); GPUI Kit theme JSON in the user's `themes`
//! folder works too, for its `highlight` section. A JSON theme with `colors`
//! is also an interface theme: its colors go over Devixar's, so it needs
//! only the ones it changes. Besides GPUI Kit's keys, Devixar reads `git.*`
//! (the project tree) and `terminal.*` (the terminal's palette); see
//! docs/themes.md.

use std::collections::HashSet;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::OnceLock;

use gpui_kit::component::{ActiveTheme as _, Theme, ThemeConfig, ThemeMode};
use gpui_kit::*;
use serde::Deserialize;
use serde_json::{Map, Value, json};

use crate::settings::{Settings, config_dir};

const UI_THEMES: &str = include_str!("../assets/themes/devixar.json");
const BUILTIN_SYNTAX: &str = include_str!("../assets/themes/syntax.toml");
pub const DEFAULT_SYNTAX: &str = "Devixar";
pub const DEFAULT_UI: &str = "Devixar";

/// Names of the 16 ANSI colors, as in `terminal.ansi.<name>`.
pub const ANSI_NAMES: [&str; 16] = [
    "black",
    "red",
    "green",
    "yellow",
    "blue",
    "magenta",
    "cyan",
    "white", //
    "bright_black",
    "bright_red",
    "bright_green",
    "bright_yellow",
    "bright_blue",
    "bright_magenta",
    "bright_cyan",
    "bright_white",
];

/// Colors Devixar draws beyond GPUI Kit's theme.
#[derive(Clone, Debug)]
pub struct ExtraColors {
    pub git_modified: Hsla,
    pub git_added: Hsla,
    pub git_untracked: Hsla,
    pub git_deleted: Hsla,
    pub git_renamed: Hsla,
    pub git_conflict: Hsla,
    pub git_ignored: Hsla,
    pub terminal_background: Option<Hsla>,
    pub terminal_foreground: Option<Hsla>,
    pub terminal_ansi: [Hsla; 16],
}

impl ExtraColors {
    /// From a theme's `colors`; `base` fills in what it leaves out.
    fn from_colors(colors: &Map<String, Value>, base: Option<&ExtraColors>) -> Self {
        let get = |key: &str| {
            colors
                .get(key)
                .and_then(Value::as_str)
                .and_then(parse_color)
        };
        let fallback = hsla(0., 0., 0.5, 1.);
        let pick = |key: &str, base: Option<Hsla>| get(key).or(base).unwrap_or(fallback);
        let mut ansi = [fallback; 16];
        for (ix, name) in ANSI_NAMES.iter().enumerate() {
            ansi[ix] = pick(
                &format!("terminal.ansi.{name}"),
                base.map(|b| b.terminal_ansi[ix]),
            );
        }
        Self {
            git_modified: pick("git.modified", base.map(|b| b.git_modified)),
            git_added: pick("git.added", base.map(|b| b.git_added)),
            git_untracked: pick("git.untracked", base.map(|b| b.git_untracked)),
            git_deleted: pick("git.deleted", base.map(|b| b.git_deleted)),
            git_renamed: pick("git.renamed", base.map(|b| b.git_renamed)),
            git_conflict: pick("git.conflict", base.map(|b| b.git_conflict)),
            git_ignored: pick("git.ignored", base.map(|b| b.git_ignored)),
            terminal_background: get("terminal.background")
                .or(base.and_then(|b| b.terminal_background)),
            terminal_foreground: get("terminal.foreground")
                .or(base.and_then(|b| b.terminal_foreground)),
            terminal_ansi: ansi,
        }
    }

    pub fn git(&self, state: crate::git::FileState) -> Hsla {
        use crate::git::FileState::*;
        match state {
            Modified => self.git_modified,
            Added => self.git_added,
            Untracked => self.git_untracked,
            Deleted => self.git_deleted,
            Renamed => self.git_renamed,
            Conflict => self.git_conflict,
        }
    }
}

/// "#rgb", "#rrggbb" or "#rrggbbaa".
fn parse_color(text: &str) -> Option<Hsla> {
    Rgba::try_from(text.trim()).ok().map(Hsla::from)
}

struct Extras {
    light: ExtraColors,
    dark: ExtraColors,
}

impl Global for Extras {}

/// Devixar's own colors for the current mode.
pub fn extra(cx: &App) -> &ExtraColors {
    let extras = cx.global::<Extras>();
    if cx.theme().mode.is_dark() {
        &extras.dark
    } else {
        &extras.light
    }
}

pub fn themes_dir() -> PathBuf {
    config_dir().join("themes")
}

/// A syntax color scheme in the compact palette format.
#[derive(Clone, Debug, Deserialize)]
pub struct Palette {
    pub name: String,
    #[serde(default)]
    pub family: String,
    pub mode: String,
    pub background: String,
    pub foreground: String,
    current_line: Option<String>,
    line_number: Option<String>,
    active_line_number: Option<String>,
    comment: Option<String>,
    #[serde(default)]
    italic_comments: bool,
    keyword: Option<String>,
    string: Option<String>,
    number: Option<String>,
    #[serde(rename = "type")]
    type_: Option<String>,
    function: Option<String>,
    constant: Option<String>,
    property: Option<String>,
    tag: Option<String>,
    attribute: Option<String>,
    operator: Option<String>,
    escape: Option<String>,
    regex: Option<String>,
    preproc: Option<String>,
    title: Option<String>,
    link: Option<String>,
    variable: Option<String>,
    punctuation: Option<String>,
}

#[derive(Deserialize)]
struct PaletteFile {
    #[serde(default)]
    theme: Vec<Palette>,
}

impl Palette {
    /// The `highlight` section of a GPUI Kit theme.
    fn highlight(&self) -> Value {
        let fg = self.foreground.as_str();
        let or = |value: &Option<String>, fallback: &str| {
            value.clone().unwrap_or_else(|| fallback.to_string())
        };
        let keyword = or(&self.keyword, fg);
        let string = or(&self.string, fg);
        let number = or(&self.number, &keyword);
        let type_ = or(&self.type_, fg);
        let function = or(&self.function, fg);
        let constant = or(&self.constant, &number);
        let comment = or(&self.comment, fg);
        let tag = or(&self.tag, &keyword);
        let link = or(&self.link, &function);
        let line_number = or(&self.line_number, &comment);
        let color = |c: &str| json!({ "color": c });
        let comment_style = if self.italic_comments {
            json!({ "color": comment, "font_style": "italic" })
        } else {
            json!({ "color": comment, "font_style": "normal" })
        };
        let mut syntax = Map::new();
        let mut set = |key: &str, value: Value| {
            syntax.insert(key.to_string(), value);
        };
        set(
            "attribute",
            color(&or(&self.attribute, &or(&self.property, &keyword))),
        );
        set("boolean", color(&constant));
        set("comment", comment_style.clone());
        set("comment.doc", comment_style);
        set("constant", color(&constant));
        set("constructor", color(&type_));
        set("embedded", color(fg));
        set("emphasis", json!({ "font_style": "italic" }));
        set("emphasis.strong", json!({ "font_weight": 700 }));
        set("enum", color(&type_));
        set("function", color(&function));
        set("hint", color(&comment));
        set("keyword", color(&keyword));
        set("label", color(&link));
        set(
            "link_text",
            json!({ "color": link, "font_style": "normal" }),
        );
        set("link_uri", json!({ "color": link, "font_style": "italic" }));
        set("number", color(&number));
        set("operator", color(&or(&self.operator, fg)));
        set("preproc", color(&or(&self.preproc, &keyword)));
        set("primary", color(fg));
        set("property", color(&or(&self.property, fg)));
        for key in [
            "punctuation",
            "punctuation.bracket",
            "punctuation.delimiter",
        ] {
            set(key, color(&or(&self.punctuation, fg)));
        }
        set("punctuation.list_marker", color(&keyword));
        set("punctuation.special", color(&keyword));
        set("string", color(&string));
        set("string.escape", color(&or(&self.escape, &keyword)));
        set("string.regex", color(&or(&self.regex, &string)));
        set("string.special", color(&string));
        set("string.special.symbol", color(&constant));
        set("tag", color(&tag));
        set("tag.doctype", color(&tag));
        set("text.literal", color(&string));
        set("text.code.span", color(&string));
        set(
            "title",
            json!({ "color": or(&self.title, &keyword), "font_weight": 600 }),
        );
        set("type", color(&type_));
        set("variable", color(&or(&self.variable, fg)));
        set("variable.special", color(&keyword));
        set("variant", color(&constant));
        json!({
            "editor.background": self.background,
            "editor.foreground": fg,
            "editor.active_line.background": or(&self.current_line, &self.background),
            "editor.line_number": line_number,
            "editor.active_line_number": or(&self.active_line_number, fg),
            "editor.invisible": format!("{}66", &line_number[..7.min(line_number.len())]),
            "syntax": syntax,
        })
    }
}

/// A syntax scheme ready to apply.
#[derive(Clone, Debug)]
pub struct SyntaxTheme {
    pub name: String,
    pub family: String,
    pub dark: bool,
    highlight: Value,
}

fn family_of(name: &str) -> String {
    for suffix in [" Light", " Dark"] {
        if let Some(family) = name.strip_suffix(suffix) {
            return family.to_string();
        }
    }
    name.to_string()
}

fn from_palettes(text: &str, out: &mut Vec<SyntaxTheme>) -> anyhow::Result<()> {
    for palette in toml::from_str::<PaletteFile>(text)?.theme {
        out.push(SyntaxTheme {
            family: if palette.family.is_empty() {
                family_of(&palette.name)
            } else {
                palette.family.clone()
            },
            dark: palette.mode == "dark",
            highlight: palette.highlight(),
            name: palette.name,
        });
    }
    Ok(())
}

/// The highlight sections of a GPUI Kit (or Zed-style) theme file.
fn from_theme_json(text: &str, out: &mut Vec<SyntaxTheme>) -> anyhow::Result<()> {
    let file: Value = serde_json::from_str(text)?;
    for theme in file
        .get("themes")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let (Some(name), Some(highlight)) = (
            theme.get("name").and_then(Value::as_str),
            theme.get("highlight"),
        ) else {
            continue;
        };
        let dark = theme.get("mode").and_then(Value::as_str) == Some("dark");
        out.push(SyntaxTheme {
            name: name.to_string(),
            family: family_of(name),
            dark,
            highlight: highlight.clone(),
        });
    }
    Ok(())
}

/// Every syntax scheme: the built-in ones, then the user's.
pub fn syntax_themes() -> Vec<SyntaxTheme> {
    let mut themes = Vec::new();
    from_palettes(BUILTIN_SYNTAX, &mut themes).expect("built-in syntax themes parse");
    let Ok(entries) = std::fs::read_dir(themes_dir()) else {
        return themes;
    };
    let mut paths: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
    paths.sort();
    for path in paths {
        let Ok(text) = std::fs::read_to_string(&path) else {
            continue;
        };
        let result = match path.extension().and_then(|e| e.to_str()) {
            Some("toml") => from_palettes(&text, &mut themes),
            Some("json") => from_theme_json(&text, &mut themes),
            _ => continue,
        };
        if let Err(err) = result {
            log::warn!("{}: {err}", path.display());
        }
    }
    themes
}

/// The scheme `wanted` names for a mode: a full name is used as it is; a
/// family gives its variant for the mode, else its only one.
pub fn find<'a>(themes: &'a [SyntaxTheme], wanted: &str, dark: bool) -> Option<&'a SyntaxTheme> {
    let wanted = wanted.trim();
    // Later definitions (the user's) win over built-in ones of the same name.
    if let Some(exact) = themes
        .iter()
        .rev()
        .find(|t| t.name.eq_ignore_ascii_case(wanted))
    {
        return Some(exact);
    }
    let family: Vec<&SyntaxTheme> = themes
        .iter()
        .rev()
        .filter(|t| t.family.eq_ignore_ascii_case(wanted))
        .collect();
    family
        .iter()
        .find(|t| t.dark == dark)
        .or_else(|| family.first())
        .copied()
}

/// The choices for the picker: families first, then the single variants.
pub fn choices(themes: &[SyntaxTheme]) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();
    for theme in themes {
        if out.iter().any(|(name, _)| *name == theme.family) {
            continue;
        }
        let modes: Vec<&str> = themes
            .iter()
            .filter(|t| t.family == theme.family)
            .map(|t| if t.dark { "dark" } else { "light" })
            .collect();
        let detail = match (modes.contains(&"light"), modes.contains(&"dark")) {
            (true, true) => "light and dark, follows the theme mode".to_string(),
            (false, true) => "dark only".to_string(),
            _ => "light only".to_string(),
        };
        out.push((theme.family.clone(), detail));
    }
    for theme in themes {
        if theme.name != theme.family {
            out.push((
                theme.name.clone(),
                format!("always {}", if theme.dark { "dark" } else { "light" }),
            ));
        }
    }
    out
}

/// An interface theme: a GPUI Kit theme object with `colors`.
#[derive(Clone, Debug)]
pub struct UiTheme {
    pub name: String,
    pub family: String,
    pub dark: bool,
    config: Value,
}

/// Devixar's own light and dark themes.
fn builtin_ui() -> Vec<UiTheme> {
    let ui: Value = serde_json::from_str(UI_THEMES).expect("built-in UI theme parses");
    ui["themes"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|t| UiTheme {
            name: t["name"].as_str().unwrap_or_default().to_string(),
            family: DEFAULT_UI.to_string(),
            dark: t["mode"] == "dark",
            config: t.clone(),
        })
        .collect()
}

/// Every interface theme: Devixar's, then the user's JSON themes with colors.
pub fn ui_themes() -> Vec<UiTheme> {
    let mut themes = builtin_ui();
    let Ok(entries) = std::fs::read_dir(themes_dir()) else {
        return themes;
    };
    let mut paths: Vec<PathBuf> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e == "json"))
        .collect();
    paths.sort();
    for path in paths {
        let Ok(text) = std::fs::read_to_string(&path) else {
            continue;
        };
        let file: Value = match serde_json::from_str(&text) {
            Ok(file) => file,
            Err(err) => {
                log::warn!("{}: {err}", path.display());
                continue;
            }
        };
        for theme in file
            .get("themes")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            let (Some(name), Some(_)) = (
                theme.get("name").and_then(Value::as_str),
                theme.get("colors").and_then(Value::as_object),
            ) else {
                continue;
            };
            themes.push(UiTheme {
                name: name.to_string(),
                family: family_of(name),
                dark: theme.get("mode").and_then(Value::as_str) == Some("dark"),
                config: theme.clone(),
            });
        }
    }
    themes
}

/// The interface theme `wanted` names for a mode, like [`find`].
fn find_ui<'a>(themes: &'a [UiTheme], wanted: &str, dark: bool) -> Option<&'a UiTheme> {
    let wanted = wanted.trim();
    if let Some(exact) = themes
        .iter()
        .rev()
        .find(|t| t.name.eq_ignore_ascii_case(wanted))
    {
        return Some(exact);
    }
    let family: Vec<&UiTheme> = themes
        .iter()
        .rev()
        .filter(|t| t.family.eq_ignore_ascii_case(wanted))
        .collect();
    family
        .iter()
        .find(|t| t.dark == dark)
        .or_else(|| family.first())
        .copied()
}

/// Interface theme choices for settings: families, then single variants.
pub fn ui_choices(themes: &[UiTheme]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for theme in themes {
        if !out.contains(&theme.family) {
            out.push(theme.family.clone());
        }
    }
    for theme in themes {
        if theme.name != theme.family && !out.contains(&theme.name) {
            out.push(theme.name.clone());
        }
    }
    out
}

/// The theme for the light or dark slot: the chosen interface theme over
/// Devixar's of its mode, with the chosen syntax scheme; and Devixar's
/// extra colors for it.
fn theme_config(
    dark: bool,
    ui: &[UiTheme],
    wanted_ui: &str,
    syntax: &[SyntaxTheme],
    wanted: &str,
) -> (ThemeConfig, ExtraColors) {
    let chosen = find_ui(ui, wanted_ui, dark).or_else(|| find_ui(ui, DEFAULT_UI, dark));
    // A theme with one mode is used for both slots, in its own mode.
    let dark = chosen.map_or(dark, |t| t.dark);
    let base = builtin_ui()
        .into_iter()
        .find(|t| t.dark == dark)
        .map(|t| t.config)
        .unwrap_or_else(|| Value::Object(Map::new()));
    let mut config = base.clone();
    if let Some(theme) = chosen.filter(|t| t.family != DEFAULT_UI || t.name != base["name"]) {
        if let (Some(target), Some(source)) = (config.as_object_mut(), theme.config.as_object()) {
            for (key, value) in source {
                if key == "colors" {
                    continue;
                }
                target.insert(key.clone(), value.clone());
            }
        }
        if let (Some(target), Some(source)) = (
            config["colors"].as_object_mut(),
            theme.config["colors"].as_object(),
        ) {
            for (key, value) in source {
                target.insert(key.clone(), value.clone());
            }
        }
    }
    let base_extra =
        ExtraColors::from_colors(base["colors"].as_object().unwrap_or(&Map::new()), None);
    let extra = ExtraColors::from_colors(
        config["colors"].as_object().unwrap_or(&Map::new()),
        Some(&base_extra),
    );
    // The chosen syntax scheme, unless it is the default and the interface
    // theme brings its own.
    let own_highlight =
        config.get("highlight").is_some() && chosen.is_some_and(|t| t.family != DEFAULT_UI);
    if !(own_highlight && wanted.trim().eq_ignore_ascii_case(DEFAULT_SYNTAX)) {
        let scheme = find(syntax, wanted, dark).or_else(|| find(syntax, DEFAULT_SYNTAX, dark));
        if let Some(scheme) = scheme {
            config["highlight"] = scheme.highlight.clone();
        }
    }
    config["mode"] = json!(if dark { "dark" } else { "light" });
    let config = serde_json::from_value(config).unwrap_or_else(|err| {
        log::warn!("theme: {err}");
        ThemeConfig::default()
    });
    (config, extra)
}

/// A starting point for your own theme: Devixar's light and dark colors,
/// every key Devixar sets, written to the themes folder. Returns its path.
pub fn write_template(cx: &App) -> std::io::Result<PathBuf> {
    let settings = Settings::global(cx);
    let syntax = syntax_themes();
    let mut themes = Vec::new();
    for (dark, name) in [(false, "My Theme Light"), (true, "My Theme Dark")] {
        let mut theme = builtin_ui()
            .into_iter()
            .find(|t| t.dark == dark)
            .map(|t| t.config)
            .unwrap_or_default();
        theme["name"] = json!(name);
        if let Some(scheme) = find(&syntax, &settings.syntax_theme, dark) {
            theme["highlight"] = scheme.highlight.clone();
        }
        themes.push(theme);
    }
    let file = json!({
        "$schema": "https://github.com/Vallic/Devixar/blob/main/docs/themes.md",
        "name": "My Theme",
        "author": "",
        "themes": themes,
    });
    let dir = themes_dir();
    std::fs::create_dir_all(&dir)?;
    let mut path = dir.join("my-theme.json");
    let mut n = 2;
    while path.exists() {
        path = dir.join(format!("my-theme-{n}.json"));
        n += 1;
    }
    std::fs::write(
        &path,
        serde_json::to_string_pretty(&file).unwrap_or_default() + "\n",
    )?;
    Ok(path)
}

/// GPUI Kit's base size: the window's rem, which text and spacing scale with.
pub const DEFAULT_UI_SIZE: f32 = 16.;

/// The zoom steps of Ctrl+= and Ctrl+-, in percent.
pub const ZOOM_STEPS: &[u32] = &[50, 67, 75, 80, 90, 100, 110, 125, 150, 175, 200, 250, 300];

/// The next zoom step up (`up`) or down from `zoom`.
pub fn zoom_step(zoom: u32, up: bool) -> u32 {
    if up {
        ZOOM_STEPS
            .iter()
            .copied()
            .find(|&s| s > zoom)
            .unwrap_or(zoom.max(ZOOM_STEPS[ZOOM_STEPS.len() - 1]))
    } else {
        ZOOM_STEPS
            .iter()
            .rev()
            .copied()
            .find(|&s| s < zoom)
            .unwrap_or(zoom.min(ZOOM_STEPS[0]))
    }
}

/// The terminal's font size in pixels, zoom included.
struct TerminalFont(f32);
impl Global for TerminalFont {}

pub fn terminal_font_size(cx: &App) -> f32 {
    cx.try_global::<TerminalFont>().map(|f| f.0).unwrap_or(13.5)
}

/// The first of `families` that is installed.
fn installed_font(families: &[&str], cx: &App) -> Option<String> {
    let names = crate::fonts::installed(cx);
    families
        .iter()
        .find(|f| names.iter().any(|n| n == *f))
        .map(|f| f.to_string())
}

/// GPUI's name for the system's interface font.
const SYSTEM_UI_FONT: &str = ".SystemUIFont";

/// The monospace font GPUI Kit picks for this system, noted before Devixar
/// or a theme file first names one.
static KIT_MONO_FONT: OnceLock<SharedString> = OnceLock::new();

/// The fonts in use when the settings name none: the interface font, then
/// the editor font. Devixar's own choice where it has one (see
/// [`default_ui_font`]; JetBrains Mono), else the font the theme file names,
/// else the system's.
fn default_fonts(cx: &App) -> (SharedString, SharedString) {
    let theme = cx.theme();
    let config = if theme.is_dark() {
        &theme.dark_theme
    } else {
        &theme.light_theme
    };
    let ui = default_ui_font(cx)
        .map(SharedString::from)
        .or_else(|| config.font_family.clone())
        .unwrap_or_else(|| SYSTEM_UI_FONT.into());
    let mono = installed_font(&["JetBrains Mono", "JetBrainsMono Nerd Font"], cx)
        .map(SharedString::from)
        .or_else(|| config.mono_font_family.clone())
        .or_else(|| KIT_MONO_FONT.get().cloned())
        .unwrap_or_else(|| theme.mono_font_family.clone());
    (ui, mono)
}

/// The names of [`default_fonts`], for the settings window.
pub fn default_font_names(cx: &App) -> (String, String) {
    let (ui, mono) = default_fonts(cx);
    let ui = match ui.as_ref() {
        SYSTEM_UI_FONT => "system font".to_string(),
        font => font.to_string(),
    };
    (ui, mono.to_string())
}

/// Whether `family` has a bold font of its own, where that matters (see
/// [`default_ui_font`]): without one, bold text looks regular.
pub fn has_real_bold(family: &str) -> Option<bool> {
    families_with_real_bold().map(|families| families.contains(family))
}

/// Interface fonts to fall back on, most fitting first, when neither Inter
/// nor the system font has a real bold.
const UI_FONTS_WITH_BOLD: &[&str] = &[
    "Cantarell",
    "Open Sans",
    "Noto Sans",
    "Source Sans 3",
    "Fira Sans",
    "IBM Plex Sans",
    "Roboto",
    "Lato",
    "Ubuntu",
    "Liberation Sans",
    "DejaVu Sans",
];

/// The interface font when the setting is empty: Inter, else the system
/// font. On Linux, GPUI draws a variable font only at its regular weight,
/// so there it has to be a family with a bold font of its own, or bold text
/// would look regular: Inter or the desktop's sans font (fontconfig's
/// `sans-serif`) when theirs is, else the first such family of
/// [`UI_FONTS_WITH_BOLD`].
fn default_ui_font(cx: &App) -> Option<String> {
    let Some(with_bold) = families_with_real_bold() else {
        return installed_font(&["Inter", "Inter Variable"], cx);
    };
    let names = crate::fonts::installed(cx);
    std::iter::once("Inter")
        .chain(desktop_sans_font())
        .chain(UI_FONTS_WITH_BOLD.iter().copied())
        .find(|family| with_bold.contains(*family) && names.iter().any(|n| n == family))
        .map(str::to_string)
        .or_else(|| installed_font(&["Inter", "Inter Variable"], cx))
}

/// The family fontconfig gives for `sans-serif`: the desktop's sans font.
fn desktop_sans_font() -> Option<&'static str> {
    static FAMILY: OnceLock<Option<String>> = OnceLock::new();
    FAMILY
        .get_or_init(|| {
            let out = std::process::Command::new("fc-match")
                .args(["-f", "%{family[0]}", "sans-serif"])
                .output()
                .ok()?;
            let family = String::from_utf8_lossy(&out.stdout).trim().to_string();
            (out.status.success() && !family.is_empty()).then_some(family)
        })
        .as_deref()
}

/// Font families with a bold that is a font file of its own, not a weight of
/// a variable font, from fontconfig. None where weights of variable fonts
/// work (macOS, Windows) or fontconfig is missing.
fn families_with_real_bold() -> Option<&'static HashSet<String>> {
    static FAMILIES: OnceLock<Option<HashSet<String>>> = OnceLock::new();
    FAMILIES
        .get_or_init(|| {
            if cfg!(any(target_os = "macos", windows)) {
                return None;
            }
            let out = std::process::Command::new("fc-list")
                .args([
                    "--format",
                    "%{family[0]}\t%{weight}\t%{variable}\t%{file}\n",
                ])
                .output()
                .ok()?;
            out.status
                .success()
                .then(|| real_bold_families(&String::from_utf8_lossy(&out.stdout)))
        })
        .as_ref()
}

/// From `fc-list` lines of family, weight, variable and file: the families
/// with a bold (weight 180 and up) in a file that is not a variable font.
fn real_bold_families(fc_list: &str) -> HashSet<String> {
    let mut variable_files = HashSet::new();
    let mut bold = Vec::new();
    for line in fc_list.lines() {
        let mut fields = line.split('\t');
        let (Some(family), Some(weight), Some(variable), Some(file)) =
            (fields.next(), fields.next(), fields.next(), fields.next())
        else {
            continue;
        };
        if variable == "True" {
            variable_files.insert(file);
        } else if weight.parse::<u32>().is_ok_and(|w| w >= 180) {
            bold.push((family, file));
        }
    }
    bold.into_iter()
        .filter(|(_, file)| !variable_files.contains(file))
        .map(|(family, _)| family.to_string())
        .collect()
}

/// Applies the theme mode, syntax scheme and fonts from `settings`.
pub fn apply(settings: &Settings, window: Option<&mut Window>, cx: &mut App) {
    let syntax = syntax_themes();
    let ui = ui_themes();
    if !cx.has_global::<Theme>() {
        Theme::change(ThemeMode::Light, None, cx);
    }
    KIT_MONO_FONT.get_or_init(|| cx.theme().mono_font_family.clone());
    let (light, light_extra) = theme_config(
        false,
        &ui,
        &settings.ui_theme,
        &syntax,
        &settings.syntax_theme,
    );
    let (dark, dark_extra) = theme_config(
        true,
        &ui,
        &settings.ui_theme,
        &syntax,
        &settings.syntax_theme,
    );
    cx.set_global(Extras {
        light: light_extra,
        dark: dark_extra,
    });
    {
        let theme = Theme::global_mut(cx);
        theme.light_theme = Rc::new(light);
        theme.dark_theme = Rc::new(dark);
    }
    match settings.theme.as_str() {
        "dark" => Theme::change(ThemeMode::Dark, window, cx),
        "light" => Theme::change(ThemeMode::Light, window, cx),
        _ => Theme::sync_system_appearance(window, cx),
    }
    let (default_ui, default_mono) = default_fonts(cx);
    let mono: SharedString = match settings.mono_font.trim() {
        "" => default_mono,
        font => font.to_string().into(),
    };
    let ui: SharedString = match settings.ui_font.trim() {
        "" => default_ui,
        font => font.to_string().into(),
    };
    // Named every time, so that going back to the default applies at once.
    // Through `update`, which finds the family behind the system font when
    // that is the one named.
    if (&cx.theme().font_family, &cx.theme().mono_font_family) != (&ui, &mono) {
        Theme::update(cx, |theme| {
            theme.mono_font_family = mono;
            theme.font_family = ui;
        });
    }
    let theme = Theme::global_mut(cx);
    let zoom = settings
        .zoom
        .clamp(ZOOM_STEPS[0], ZOOM_STEPS[ZOOM_STEPS.len() - 1]) as f32
        / 100.;
    let half_pixels = |size: f32| (size * zoom * 2.).round() / 2.;
    theme.font_size = px(half_pixels(settings.ui_font_size.clamp(10., 28.)));
    theme.mono_font_size = px(half_pixels(settings.editor_font_size.clamp(6., 72.)));
    let terminal = if settings.terminal_font_size > 0. {
        settings.terminal_font_size
    } else {
        settings.editor_font_size
    };
    cx.set_global(TerminalFont(half_pixels(terminal.clamp(6., 72.))));
    use gpui_kit::component::scroll::ScrollbarMode;
    match settings.scrollbars.as_str() {
        "hover" => Theme::set_scrollbar_mode(ScrollbarMode::Hover, cx),
        "scrolling" => Theme::set_scrollbar_mode(ScrollbarMode::Scrolling, cx),
        "system" => Theme::sync_scrollbar_appearance(cx),
        _ => Theme::set_scrollbar_mode(ScrollbarMode::Always, cx),
    }
    cx.refresh_windows();
}

#[cfg(test)]
mod tests {
    use super::{
        DEFAULT_UI, UiTheme, builtin_ui, choices, find, from_theme_json, real_bold_families,
        syntax_themes, theme_config,
    };

    #[test]
    fn real_bold_is_a_font_of_its_own() {
        let fc_list = "\
Adwaita Sans\t[0 210]\tTrue\t/f/AdwaitaSans-Regular.ttf
Adwaita Sans\t200\tFalse\t/f/AdwaitaSans-Regular.ttf
Adwaita Sans\t80\tFalse\t/f/AdwaitaSans-Regular.ttf
Cantarell\t[0 205]\tTrue\t/f/vf/Cantarell-VF.otf
Cantarell\t200\tFalse\t/f/vf/Cantarell-VF.otf
Cantarell\t200\tFalse\t/f/static/Cantarell-Bold.otf
Open Sans\t200\tFalse\t/f/OpenSans-Bold.ttf
Open Sans\t80\tFalse\t/f/OpenSans-Regular.ttf
Thin Only\t80\tFalse\t/f/ThinOnly.ttf
";
        let found = real_bold_families(fc_list);
        assert!(found.contains("Cantarell") && found.contains("Open Sans"));
        assert!(!found.contains("Adwaita Sans") && !found.contains("Thin Only"));
    }

    #[test]
    fn builtin_schemes_make_valid_themes() {
        let syntax = syntax_themes();
        assert!(syntax.len() >= 16);
        let ui = builtin_ui();
        for scheme in &syntax {
            for dark in [false, true] {
                let (config, _) = theme_config(dark, &ui, DEFAULT_UI, &syntax, &scheme.name);
                assert!(
                    config.highlight.is_some(),
                    "{} gave no highlight",
                    scheme.name
                );
                assert_eq!(config.mode.is_dark(), dark);
            }
        }
    }

    #[test]
    fn user_ui_themes_go_over_devixar() {
        let mut ui = builtin_ui();
        let config = serde_json::json!({"name": "Ember", "mode": "dark", "colors": {"background": "#101010", "git.modified": "#ff0000"}});
        ui.push(UiTheme {
            name: "Ember".into(),
            family: "Ember".into(),
            dark: true,
            config,
        });
        let syntax = syntax_themes();
        // A dark-only theme in the light slot stays dark.
        let (config, extra) = theme_config(false, &ui, "Ember", &syntax, "Devixar");
        assert!(config.mode.is_dark());
        assert_eq!(config.colors.background.as_deref(), Some("#101010"));
        // Keys the theme leaves out come from Devixar Dark.
        assert!(config.colors.border.is_some());
        assert_eq!(extra.git_modified, super::parse_color("#ff0000").unwrap());
        assert_eq!(extra.git_added, super::parse_color("#73c991").unwrap());
        let (_, light) = theme_config(false, &ui, DEFAULT_UI, &syntax, "Devixar");
        assert_eq!(
            light.terminal_ansi[0],
            super::parse_color("#383a42").unwrap()
        );
    }

    #[test]
    fn families_follow_the_mode() {
        let syntax = syntax_themes();
        assert_eq!(
            find(&syntax, "gruvbox", false).unwrap().name,
            "Gruvbox Light"
        );
        assert_eq!(find(&syntax, "Gruvbox", true).unwrap().name, "Gruvbox Dark");
        assert_eq!(
            find(&syntax, "Gruvbox Dark", false).unwrap().name,
            "Gruvbox Dark"
        );
        assert_eq!(find(&syntax, "Dracula", false).unwrap().name, "Dracula");
        assert_eq!(
            find(&syntax, "Catppuccin", true).unwrap().name,
            "Catppuccin Mocha"
        );
        assert!(find(&syntax, "nope", true).is_none());
        let choices = choices(&syntax);
        assert_eq!(choices[0].0, "Devixar");
        assert!(choices.iter().any(|(n, d)| n == "Nord" && d == "dark only"));
    }

    #[test]
    fn json_themes_lend_their_highlight() {
        let mut out = Vec::new();
        let text = r##"{"themes":[{"name":"Ayu Dark","mode":"dark","colors":{},"highlight":{"syntax":{"keyword":{"color":"#FF8F40"}}}}]}"##;
        from_theme_json(text, &mut out).unwrap();
        assert_eq!(out[0].family, "Ayu");
        assert!(out[0].dark);
    }
}
