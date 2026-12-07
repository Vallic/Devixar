//! Extensions: folders in `~/.config/devixar/extensions/`, each with an
//! `extension.toml` that adds languages (same format as the built-in
//! `languages.toml`), tasks and documentation sets. Executable plugins can
//! come later; this format stays valid for them.
//!
//! ```toml
//! name = "laravel"
//! description = "Artisan tasks and Laravel docs"
//!
//! [[language]]          # merged into the language with the same id
//! id = "php"
//! docsets = ["laravel"]
//!
//! [[task]]
//! name = "artisan migrate"
//! command = "php artisan migrate"
//! key = "ctrl-alt-m"
//! ```

use std::path::PathBuf;

use gpui_kit::{App, Global};
use serde::Deserialize;

use crate::languages::LanguageDef;
use crate::tasks::TaskDef;

#[derive(Debug, Default, Deserialize)]
struct Manifest {
    #[serde(default)]
    name: String,
    #[serde(default)]
    description: String,
    #[serde(default)]
    language: Vec<LanguageDef>,
    #[serde(default)]
    task: Vec<TaskDef>,
}

#[derive(Clone, Debug)]
pub struct ExtensionInfo {
    pub name: String,
    pub description: String,
    pub path: PathBuf,
    pub error: Option<String>,
}

#[derive(Default)]
pub struct Extensions {
    pub loaded: Vec<ExtensionInfo>,
    pub languages: Vec<LanguageDef>,
    pub tasks: Vec<TaskDef>,
}

impl Global for Extensions {}

impl Extensions {
    pub fn load() -> Self {
        let mut this = Self::default();
        let dir = crate::settings::extensions_dir();
        let Ok(entries) = std::fs::read_dir(&dir) else {
            return this;
        };
        let mut dirs: Vec<PathBuf> = entries
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.is_dir())
            .collect();
        dirs.sort();
        for path in dirs {
            let manifest_path = path.join("extension.toml");
            let Ok(text) = std::fs::read_to_string(&manifest_path) else {
                continue;
            };
            let folder = path
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_default();
            match toml::from_str::<Manifest>(&text) {
                Ok(manifest) => {
                    let name = if manifest.name.is_empty() {
                        folder
                    } else {
                        manifest.name
                    };
                    for mut task in manifest.task {
                        if task.group.is_empty() {
                            task.group = name.clone();
                        }
                        if task.kind == crate::tasks::TaskKind::Other {
                            task.kind = crate::tasks::TaskKind::from_name(&task.name);
                        }
                        this.tasks.push(task);
                    }
                    this.languages.extend(manifest.language);
                    this.loaded.push(ExtensionInfo {
                        name,
                        description: manifest.description,
                        path,
                        error: None,
                    });
                }
                Err(err) => {
                    log::warn!("{}: {err}", manifest_path.display());
                    this.loaded.push(ExtensionInfo {
                        name: folder,
                        description: String::new(),
                        path,
                        error: Some(err.to_string()),
                    });
                }
            }
        }
        this
    }

    pub fn global(cx: &App) -> &Self {
        cx.global::<Self>()
    }
}

#[cfg(test)]
mod tests {
    use super::Manifest;

    #[test]
    fn parses_manifest() {
        let manifest: Manifest = toml::from_str(
            "name = \"x\"\n[[language]]\nid = \"php\"\ndocsets = [\"laravel\"]\n[[task]]\nname = \"t\"\ncommand = \"echo\"\nkey = \"ctrl-alt-t\"\n",
        )
        .unwrap();
        assert_eq!(manifest.language[0].docsets, vec!["laravel"]);
        assert_eq!(manifest.task[0].key.as_deref(), Some("ctrl-alt-t"));
    }
}
