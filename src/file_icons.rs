//! File icons: a shape by kind of file and a color by language, so files
//! tell apart at a glance in the project tree, editor tabs, Go to File and
//! the Git window. Colors are the languages' usual ones (as on GitHub),
//! lightened on dark themes and darkened on light ones to stay readable.

use std::path::Path;

use gpui_kit::assets::IconName;
use gpui_kit::component::Theme;
use gpui_kit::{Hsla, rgb};

/// The icon shape for a file.
pub fn icon(path: &Path) -> IconName {
    use IconName as I;
    if is_docker(path) {
        return I::FileCode;
    }
    match extension(path).as_str() {
        "rs" | "go" | "py" | "pyi" | "php" | "module" | "install" | "inc" | "theme" | "profile"
        | "engine" | "js" | "mjs" | "cjs" | "ts" | "mts" | "cts" | "tsx" | "jsx" | "c" | "h"
        | "cpp" | "hpp" | "cc" | "java" | "kt" | "kts" | "rb" | "erb" | "lua" | "zig" | "swift"
        | "scala" | "cs" | "ex" | "exs" | "dart" | "tf" | "hcl" | "graphql" | "proto" => {
            I::FileCode
        }
        "html" | "htm" | "xml" | "svg" | "vue" | "svelte" | "twig" | "vcl" => I::FileCode,
        "css" | "scss" | "sass" | "less" => I::FileType,
        "json" | "jsonc" | "toml" | "yaml" | "yml" | "ini" | "conf" | "cfg" | "env" | "lock"
        | "neon" => I::FileBraces,
        "sh" | "bash" | "zsh" | "fish" => I::FileTerminal,
        "md" | "markdown" | "txt" | "rst" => I::FileText,
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "ico" | "bmp" | "avif" => I::FileImage,
        "zip" | "gz" | "tar" | "xz" | "7z" | "rar" | "bz2" | "zst" => I::FileArchive,
        "sql" | "db" | "sqlite" => I::FileSpreadsheet,
        _ if file_name(path).starts_with(".env") => I::FileBraces,
        _ => I::File,
    }
}

/// The icon color for a file: its language's, or the muted text color.
pub fn color(path: &Path, theme: &Theme) -> Hsla {
    match brand(path) {
        Some(hex) => tone(hex, theme.is_dark()),
        None => theme.muted_foreground,
    }
}

/// A language's usual color, by file name first (Cargo.toml is Rust's).
fn brand(path: &Path) -> Option<u32> {
    let name = file_name(path);
    let by_name = match name.as_str() {
        "cargo.toml" | "cargo.lock" | "rust-toolchain" | "rust-toolchain.toml" => Some(RUST),
        "go.mod" | "go.sum" | "go.work" => Some(GO),
        "composer.json" | "composer.lock" => Some(PHP),
        "package.json" | "package-lock.json" | "tsconfig.json" | "jsconfig.json" => Some(JS),
        "pyproject.toml" | "requirements.txt" | "pipfile" | "poetry.lock" | "uv.lock" => {
            Some(PYTHON)
        }
        "makefile" | "gnumakefile" | "justfile" => Some(0x427819),
        ".gitignore" | ".gitattributes" | ".gitmodules" | ".gitkeep" => Some(0xF14E32),
        "vallic.yaml" | "vallic.yml" => Some(0x6E56CF),
        _ if is_docker(path) => Some(DOCKER),
        _ if name.starts_with(".env") => Some(0xE2B714),
        _ => None,
    };
    if by_name.is_some() {
        return by_name;
    }
    Some(match extension(path).as_str() {
        "rs" => RUST,
        "go" => GO,
        "php" | "module" | "install" | "inc" | "theme" | "profile" | "engine" => PHP,
        "py" | "pyi" => PYTHON,
        "js" | "mjs" | "cjs" | "jsx" => JS,
        "ts" | "mts" | "cts" | "tsx" => 0x3178C6,
        "html" | "htm" => 0xE34C26,
        "twig" => 0xA3B93A,
        "vue" => 0x41B883,
        "svelte" => 0xFF3E00,
        "css" => 0x663399,
        "scss" | "sass" => 0xC6538C,
        "less" => 0x2B4C80,
        "json" | "jsonc" => 0xCBCB41,
        "yaml" | "yml" | "neon" => 0xCB171E,
        "toml" => 0x9C4221,
        "ini" | "conf" | "cfg" | "env" => 0xE2B714,
        "xml" => 0x0060AC,
        "svg" => 0xFFB13B,
        "md" | "markdown" | "rst" => 0x4A90C2,
        "sh" | "bash" | "zsh" | "fish" => 0x89E051,
        "sql" => 0xE38C00,
        "c" | "h" => 0x8B9DB5,
        "cpp" | "hpp" | "cc" => 0xF34B7D,
        "java" => 0xB07219,
        "kt" | "kts" => 0xA97BFF,
        "swift" => 0xF05138,
        "rb" | "erb" => 0xCC342D,
        "lua" => 0x3A55D6,
        "zig" => 0xEC915C,
        "scala" => 0xC22D40,
        "cs" => 0x178600,
        "ex" | "exs" => 0x6E4A7E,
        "dart" => 0x00B4AB,
        "tf" | "hcl" => 0x7B42BC,
        "graphql" => 0xE10098,
        "proto" => 0x4DA1A9,
        "vcl" => 0x148AA8,
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "ico" | "bmp" | "avif" => 0xA074C4,
        "zip" | "gz" | "tar" | "xz" | "7z" | "rar" | "bz2" | "zst" => 0xB08B5B,
        _ => return None,
    })
}

const RUST: u32 = 0xE57A44;
const GO: u32 = 0x00ADD8;
const PHP: u32 = 0x8892BF;
const PYTHON: u32 = 0x21B26D;
const JS: u32 = 0xF1E05A;
const DOCKER: u32 = 0x2496ED;

/// Readable on the background: light enough on dark themes, dark enough on
/// light ones.
fn tone(hex: u32, dark: bool) -> Hsla {
    let mut color: Hsla = rgb(hex).into();
    if dark {
        color.l = color.l.max(0.6);
    } else {
        color.l = color.l.min(0.42);
    }
    color
}

fn extension(path: &Path) -> String {
    path.extension()
        .map(|e| e.to_string_lossy().to_lowercase())
        .unwrap_or_default()
}

fn file_name(path: &Path) -> String {
    path.file_name()
        .map(|n| n.to_string_lossy().to_lowercase())
        .unwrap_or_default()
}

fn is_docker(path: &Path) -> bool {
    let name = file_name(path);
    name == "dockerfile"
        || name == "containerfile"
        || name.starts_with("dockerfile.")
        || name.ends_with(".dockerfile")
        || name.starts_with("docker-compose")
        || name.starts_with("compose.y")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn languages_get_their_colors() {
        assert_eq!(brand(Path::new("src/main.rs")), Some(RUST));
        assert_eq!(brand(Path::new("Cargo.toml")), Some(RUST));
        assert_eq!(
            brand(Path::new("web/modules/custom/foo/foo.module")),
            Some(PHP)
        );
        assert_eq!(brand(Path::new("Dockerfile")), Some(DOCKER));
        assert_eq!(brand(Path::new("docker-compose.yml")), Some(DOCKER));
        assert_eq!(brand(Path::new(".env.local")), Some(0xE2B714));
        assert_eq!(brand(Path::new("LICENSE")), None);
        // Distinct where they would sit side by side.
        let common = [
            "a.rs", "a.go", "a.php", "a.py", "a.js", "a.ts", "a.html", "a.css", "a.scss", "a.json",
            "a.yml", "a.md", "a.sh", "a.sql", "a.twig",
        ];
        let colors: Vec<u32> = common
            .iter()
            .map(|f| brand(Path::new(f)).unwrap())
            .collect();
        for (i, c) in colors.iter().enumerate() {
            assert!(
                !colors[i + 1..].contains(c),
                "{} shares its color",
                common[i]
            );
        }
    }

    #[test]
    fn tones_stay_readable() {
        // Navy on a dark background, lemon on a light one.
        assert!(tone(0x2B4C80, true).l >= 0.6);
        assert!(tone(0xF1E05A, false).l <= 0.42);
    }
}
