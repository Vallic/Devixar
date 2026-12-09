//! Facts about projects for the start screen: the main language of each
//! and how the list is grouped.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// Folders that hold dependencies or build output, not the project's code.
const SKIP: &[&str] = &[
    ".git",
    "node_modules",
    "vendor",
    "target",
    "dist",
    "build",
    ".venv",
    "venv",
    "__pycache__",
    ".idea",
    ".ddev",
    "web/core",
    "core",
    "contrib",
    ".next",
    ".cache",
];

/// The project's main language, as a language id: from the build files at
/// the top first, else from the most common source file extension in the
/// first few folder levels.
pub fn detect_language(root: &Path) -> Option<String> {
    let has = |name: &str| root.join(name).exists();
    let marker = if has("Cargo.toml") {
        Some("rust")
    } else if has("go.mod") || has("go.work") {
        Some("go")
    } else if has("composer.json") {
        Some("php")
    } else if has("Package.swift") {
        Some("swift")
    } else if has("build.gradle.kts") || has("settings.gradle.kts") {
        Some("kotlin")
    } else if has("pom.xml") || has("build.gradle") {
        Some("java")
    } else if has("pyproject.toml") || has("requirements.txt") || has("setup.py") || has("Pipfile")
    {
        Some("python")
    } else if has("tsconfig.json") {
        Some("typescript")
    } else if has("package.json") {
        Some("javascript")
    } else {
        None
    };
    if let Some(id) = marker {
        return Some(id.to_string());
    }
    let mut counts: HashMap<&'static str, usize> = HashMap::new();
    count_extensions(root, root, 0, &mut counts, &mut 0);
    counts
        .into_iter()
        .max_by_key(|(_, n)| *n)
        .map(|(id, _)| id.to_string())
}

fn language_of_extension(ext: &str) -> Option<&'static str> {
    Some(match ext {
        "rs" => "rust",
        "go" => "go",
        "php" | "module" | "inc" | "theme" => "php",
        "py" => "python",
        "js" | "mjs" | "cjs" | "jsx" => "javascript",
        "ts" | "tsx" => "typescript",
        "c" | "h" => "c",
        "cc" | "cpp" | "cxx" | "hpp" => "cpp",
        "java" => "java",
        "kt" | "kts" => "kotlin",
        "swift" => "swift",
        "sh" | "bash" => "bash",
        "sql" => "sql",
        "html" | "htm" => "html",
        "twig" => "twig",
        "css" | "scss" | "sass" | "less" => "css",
        "md" => "markdown",
        "yml" | "yaml" => "yaml",
        _ => return None,
    })
}

fn count_extensions(
    root: &Path,
    dir: &Path,
    depth: usize,
    counts: &mut HashMap<&'static str, usize>,
    seen: &mut usize,
) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        *seen += 1;
        if *seen > 4000 {
            return;
        }
        let path = entry.path();
        let rel = path
            .strip_prefix(root)
            .unwrap_or(&path)
            .to_string_lossy()
            .to_string();
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        if kind.is_dir() {
            let name = entry.file_name().to_string_lossy().to_string();
            if depth < 3
                && !name.starts_with('.')
                && !SKIP.contains(&name.as_str())
                && !SKIP.contains(&rel.as_str())
            {
                count_extensions(root, &path, depth + 1, counts, seen);
            }
        } else if let Some(id) = path
            .extension()
            .and_then(|e| e.to_str())
            .and_then(language_of_extension)
        {
            // Docs and config describe a project; they rarely make it one.
            let weight = if matches!(id, "markdown" | "yaml" | "html" | "css" | "twig") {
                0
            } else {
                1
            };
            *counts.entry(id).or_default() += weight;
        }
    }
    counts.retain(|_, n| *n > 0);
}

/// `/home/me/Development/x` as `~/Development/x`.
pub fn tilde(path: &Path) -> String {
    match dirs::home_dir() {
        Some(home) if path.starts_with(&home) => {
            format!("~/{}", path.strip_prefix(&home).unwrap_or(path).display())
        }
        _ => path.display().to_string(),
    }
}

/// The folder a project is in, for grouping by location.
pub fn location(root: &Path) -> PathBuf {
    root.parent()
        .map(Path::to_path_buf)
        .unwrap_or_else(|| root.to_path_buf())
}

/// The project folder for a file: the nearest folder with version control
/// or a project manifest, else the file's own folder.
pub fn project_root_for(file: &Path) -> PathBuf {
    const MARKERS: &[&str] = &[
        ".git",
        "Cargo.toml",
        "go.mod",
        "package.json",
        "composer.json",
        "pyproject.toml",
    ];
    let start = file.parent().unwrap_or(file);
    start
        .ancestors()
        .find(|dir| MARKERS.iter().any(|m| dir.join(m).exists()))
        .unwrap_or(start)
        .to_path_buf()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_by_marker_and_by_files() {
        let root = std::env::temp_dir().join(format!("devixar-projects-{}", std::process::id()));
        std::fs::create_dir_all(root.join("src")).unwrap();
        std::fs::write(root.join("src/a.py"), "").unwrap();
        std::fs::write(root.join("src/b.py"), "").unwrap();
        std::fs::write(root.join("README.md"), "").unwrap();
        assert_eq!(detect_language(&root).as_deref(), Some("python"));
        std::fs::write(root.join("go.mod"), "module x").unwrap();
        assert_eq!(detect_language(&root).as_deref(), Some("go"));
        let _ = std::fs::remove_dir_all(&root);
    }
}
