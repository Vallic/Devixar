//! JSON and YAML schemas, for validation, completion and hover in the YAML
//! and JSON language servers: SchemaStore's catalog (Drupal's
//! `*.services.yml` and `*.routing.yml`, Symfony's `config/services.yaml`,
//! composer.json, docker-compose, GitHub workflows, DDEV, …) and your own
//! from settings.toml's `[schemas]`.
//!
//! The catalog is downloaded once and refreshed weekly; it is a list of
//! names, file patterns and schema URLs, the servers fetch the schemas.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};

use globset::{Glob, GlobMatcher};
use serde::Deserialize;
use serde_json::{Value, json};

pub const CATALOG_URL: &str = "https://www.schemastore.org/api/json/catalog.json";
const MAX_AGE: Duration = Duration::from_secs(7 * 24 * 3600);

fn cache_path() -> PathBuf {
    crate::settings::data_dir()
        .join("schemas")
        .join("catalog.json")
}

#[derive(Clone, Debug, Deserialize)]
pub struct Entry {
    pub name: String,
    #[serde(rename = "fileMatch", default)]
    pub file_match: Vec<String>,
    pub url: String,
}

#[derive(Deserialize)]
struct CatalogFile {
    schemas: Vec<Entry>,
}

/// The catalog with its file patterns compiled.
pub struct Catalog {
    entries: Vec<(Entry, Vec<GlobMatcher>)>,
}

/// A file pattern as SchemaStore and VS Code mean it: without a slash it
/// matches the file name in any folder.
fn matcher(pattern: &str) -> Option<GlobMatcher> {
    let pattern = pattern.trim_start_matches("./");
    let pattern = if pattern.contains('/') {
        if pattern.starts_with("**/") || pattern.starts_with('/') {
            pattern.trim_start_matches('/').to_string()
        } else {
            format!("**/{pattern}")
        }
    } else {
        format!("**/{pattern}")
    };
    Glob::new(&pattern).ok().map(|g| g.compile_matcher())
}

impl Catalog {
    pub fn parse(bytes: &[u8]) -> Option<Self> {
        let file: CatalogFile = serde_json::from_slice(bytes).ok()?;
        let entries = file
            .schemas
            .into_iter()
            .filter(|e| !e.file_match.is_empty())
            .map(|e| {
                let globs = e.file_match.iter().filter_map(|p| matcher(p)).collect();
                (e, globs)
            })
            .collect();
        Some(Self { entries })
    }

    /// The schema for a path relative to the project.
    pub fn find(&self, rel: &str) -> Option<&Entry> {
        let rel = rel.replace('\\', "/");
        // Later, more specific entries come after general ones in the
        // catalog; prefer the longest matching pattern.
        self.entries
            .iter()
            .filter_map(|(entry, globs)| {
                let best = entry
                    .file_match
                    .iter()
                    .zip(globs)
                    .filter(|(_, g)| g.is_match(&rel))
                    .map(|(p, _)| p.len())
                    .max()?;
                Some((best, entry))
            })
            .max_by_key(|(len, _)| *len)
            .map(|(_, e)| e)
    }
}

/// The cached catalog, if it was downloaded before. It compiles over 3,000
/// patterns: call it off the UI thread.
pub fn cached() -> Option<Catalog> {
    Catalog::parse(&std::fs::read(cache_path()).ok()?)
}

/// Associations for vscode-json-language-server: the catalog's entries for
/// JSON files, without compiling its patterns.
fn json_schemas(bytes: &[u8]) -> Option<Vec<Value>> {
    let file: CatalogFile = serde_json::from_slice(bytes).ok()?;
    Some(
        file.schemas
            .into_iter()
            .filter(|e| e.file_match.iter().any(|p| p.contains(".json")))
            .map(|e| json!({ "fileMatch": e.file_match, "url": e.url }))
            .collect(),
    )
}

/// The cached catalog's JSON associations, read again only when the file
/// changes: language servers ask for their settings each time they start,
/// on the UI thread, and the catalog has over 1,600 entries.
fn cached_json_schemas() -> Arc<Vec<Value>> {
    type Read = (Option<SystemTime>, u64, Arc<Vec<Value>>);
    static LAST: Mutex<Option<Read>> = Mutex::new(None);
    let path = cache_path();
    let meta = std::fs::metadata(&path).ok();
    let stamp = (
        meta.as_ref().and_then(|m| m.modified().ok()),
        meta.as_ref().map_or(0, |m| m.len()),
    );
    let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((modified, len, schemas)) = last.as_ref()
        && (*modified, *len) == stamp
    {
        return schemas.clone();
    }
    let schemas = Arc::new(
        meta.and_then(|_| std::fs::read(&path).ok())
            .and_then(|bytes| json_schemas(&bytes))
            .unwrap_or_default(),
    );
    *last = Some((stamp.0, stamp.1, schemas.clone()));
    schemas
}

/// Downloads the catalog when there is none or it is a week old. Call it off
/// the UI thread. True when a new one was saved.
pub fn refresh_if_old() -> bool {
    let path = cache_path();
    let fresh = std::fs::metadata(&path)
        .and_then(|m| m.modified())
        .is_ok_and(|t| SystemTime::now().duration_since(t).unwrap_or_default() < MAX_AGE);
    if fresh {
        return false;
    }
    match crate::docs::get(CATALOG_URL, 16 * 1024 * 1024) {
        Ok(bytes) if serde_json::from_slice::<CatalogFile>(&bytes).is_ok() => {
            let _ = std::fs::create_dir_all(path.parent().unwrap_or(&path));
            std::fs::write(&path, bytes).is_ok()
        }
        Ok(_) => false,
        Err(err) => {
            log::warn!("schema catalog: {err:#}");
            false
        }
    }
}

/// Your own schemas: settings.toml's `[schemas]`, URL or file = patterns.
/// A relative file is in the project.
fn own(root: &Path, mine: &BTreeMap<String, Vec<String>>) -> Vec<(String, Vec<String>)> {
    mine.iter()
        .map(|(schema, patterns)| {
            let url = if schema.contains("://") {
                schema.clone()
            } else {
                let path = if Path::new(schema).is_absolute() {
                    PathBuf::from(schema)
                } else {
                    root.join(schema)
                };
                crate::lsp::path_to_uri(&path).as_str().to_string()
            };
            (url, patterns.clone())
        })
        .collect()
}

/// Symfony's YAML tags, so the YAML server does not flag them.
const YAML_TAGS: &[&str] = &[
    "!php/const scalar",
    "!php/enum scalar",
    "!php/object scalar",
    "!tagged_iterator scalar",
    "!tagged_iterator mapping",
    "!tagged_locator scalar",
    "!tagged_locator mapping",
    "!service_locator mapping",
    "!service mapping",
    "!service_closure scalar",
    "!closure scalar",
    "!iterator sequence",
    "!abstract scalar",
    "!returns_clone scalar",
    "!env scalar",
    "!reference scalar",
];

/// The `yaml` and `json` sections of the settings sent to language servers.
pub fn server_settings(
    root: &Path,
    mine: &BTreeMap<String, Vec<String>>,
    store: bool,
) -> (Value, Value) {
    let own = own(root, mine);
    let yaml_schemas: serde_json::Map<String, Value> = own
        .iter()
        .map(|(url, patterns)| (url.clone(), json!(patterns)))
        .collect();
    let yaml = json!({
        "schemaStore": { "enable": store, "url": CATALOG_URL },
        "schemas": yaml_schemas,
        "validate": true,
        "hover": true,
        "completion": true,
        "format": { "enable": true },
        "keyOrdering": false,
        "customTags": YAML_TAGS,
    });
    let mut json_schemas: Vec<Value> = own
        .iter()
        .map(|(url, patterns)| json!({ "fileMatch": patterns, "url": url }))
        .collect();
    if store {
        json_schemas.extend(cached_json_schemas().iter().cloned());
    }
    let json = json!({
        "schemas": json_schemas,
        "validate": { "enable": true },
        "format": { "enable": true },
    });
    (yaml, json)
}

#[cfg(test)]
mod tests {
    use super::{Catalog, json_schemas};

    #[test]
    fn finds_drupal_and_symfony_schemas() {
        let text = r#"{"schemas":[
            {"name":"Drupal Services","fileMatch":["*.services.yml"],"url":"https://x/drupal-services.json"},
            {"name":"Symfony Services Configuration","fileMatch":["**/config/services.yaml","**/config/services_*.yaml"],"url":"https://x/sf.json"},
            {"name":"GitHub Workflow","fileMatch":["**/.github/workflows/*.yml"],"url":"https://x/gh.json"},
            {"name":"composer.json","fileMatch":["composer.json"],"url":"https://x/composer.json"},
            {"name":"No patterns","url":"https://x/none.json"}
        ]}"#;
        let catalog = Catalog::parse(text.as_bytes()).unwrap();
        let name = |rel: &str| catalog.find(rel).map(|e| e.name.clone());
        assert_eq!(
            name("web/modules/custom/shop/shop.services.yml").as_deref(),
            Some("Drupal Services")
        );
        assert_eq!(
            name("config/services.yaml").as_deref(),
            Some("Symfony Services Configuration")
        );
        assert_eq!(
            name(".github/workflows/ci.yml").as_deref(),
            Some("GitHub Workflow")
        );
        assert_eq!(name("composer.json").as_deref(), Some("composer.json"));
        assert_eq!(name("src/lib.rs"), None);
        assert_eq!(json_schemas(text.as_bytes()).unwrap().len(), 1);
    }
}
