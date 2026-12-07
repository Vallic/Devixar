//! Build-time data:
//! - the open-source components linked into Devixar, with their license texts,
//!   for Settings → About → Open-Source Licenses (`$OUT_DIR/licenses.json`);
//! - on Windows, the exe's icon and version resource.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::{Value, json};

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=Cargo.lock");
    println!("cargo:rerun-if-changed=Cargo.toml");
    let out = PathBuf::from(std::env::var_os("OUT_DIR").expect("OUT_DIR")).join("licenses.json");
    let data = licenses().unwrap_or_else(|err| {
        println!("cargo:warning=the open-source license list is empty: {err}");
        json!({ "components": [], "texts": [] })
    });
    std::fs::write(&out, data.to_string()).expect("write licenses.json");

    #[cfg(windows)]
    windows_resources();
}

/// `{ components: [{name, version, license, repository, files: [[file, text index]]}], texts: [..] }`
fn licenses() -> Result<Value, String> {
    let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".into());
    let manifest = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").map_err(|e| e.to_string())?)
        .join("Cargo.toml");
    let target = std::env::var("TARGET").map_err(|e| e.to_string())?;
    let output = Command::new(cargo)
        .args([
            "metadata",
            "--format-version",
            "1",
            "--locked",
            "--offline",
            "--filter-platform",
            &target,
            "--manifest-path",
        ])
        .arg(&manifest)
        .output()
        .map_err(|e| format!("cargo metadata: {e}"))?;
    if !output.status.success() {
        return Err(format!(
            "cargo metadata: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    let meta: Value = serde_json::from_slice(&output.stdout).map_err(|e| e.to_string())?;
    let root = meta["resolve"]["root"]
        .as_str()
        .ok_or("no root package")?
        .to_string();
    let packages: HashMap<&str, &Value> = meta["packages"]
        .as_array()
        .ok_or("no packages")?
        .iter()
        .filter_map(|p| Some((p["id"].as_str()?, p)))
        .collect();
    let nodes: HashMap<&str, &Value> = meta["resolve"]["nodes"]
        .as_array()
        .ok_or("no resolve nodes")?
        .iter()
        .filter_map(|n| Some((n["id"].as_str()?, n)))
        .collect();

    // What the program links: normal dependencies, transitively.
    let mut seen = HashSet::new();
    let mut todo = vec![root.as_str()];
    while let Some(id) = todo.pop() {
        if !seen.insert(id) {
            continue;
        }
        for dep in nodes
            .get(id)
            .and_then(|n| n["deps"].as_array())
            .into_iter()
            .flatten()
        {
            let normal = dep["dep_kinds"]
                .as_array()
                .is_some_and(|kinds| kinds.iter().any(|k| k["kind"].is_null()));
            if normal && let Some(pkg) = dep["pkg"].as_str() {
                todo.push(pkg);
            }
        }
    }
    seen.remove(root.as_str());

    let mut texts: Vec<String> = Vec::new();
    let mut text_ix: HashMap<String, usize> = HashMap::new();
    let mut components = BTreeMap::new();
    for id in seen {
        let Some(pkg) = packages.get(id) else {
            continue;
        };
        let name = pkg["name"].as_str().unwrap_or_default().to_string();
        let version = pkg["version"].as_str().unwrap_or_default().to_string();
        let dir = Path::new(pkg["manifest_path"].as_str().unwrap_or_default())
            .parent()
            .map(Path::to_path_buf);
        let mut files = Vec::new();
        for (file, text) in license_files(pkg, dir.as_deref()) {
            let ix = *text_ix.entry(text.clone()).or_insert_with(|| {
                texts.push(text);
                texts.len() - 1
            });
            files.push(json!([file, ix]));
        }
        let license = pkg["license"]
            .as_str()
            .map(normalize)
            .unwrap_or_else(|| "See license file".into());
        components.insert(
            (name.to_lowercase(), version.clone()),
            json!({
                "name": name,
                "version": version,
                "license": license,
                "repository": pkg["repository"].as_str().unwrap_or_default(),
                "files": files,
            }),
        );
    }
    Ok(json!({ "components": components.into_values().collect::<Vec<_>>(), "texts": texts }))
}

/// Old-style "MIT/Apache-2.0" as an SPDX expression.
fn normalize(license: &str) -> String {
    license
        .split('/')
        .map(str::trim)
        .collect::<Vec<_>>()
        .join(" OR ")
}

/// The package's license files: `license-file`, else LICENSE*, COPYING*,
/// NOTICE*, UNLICENSE in its folder.
fn license_files(pkg: &Value, dir: Option<&Path>) -> Vec<(String, String)> {
    let Some(dir) = dir else { return Vec::new() };
    let mut names: Vec<PathBuf> = Vec::new();
    if let Some(file) = pkg["license_file"].as_str() {
        names.push(dir.join(file));
    }
    if let Ok(entries) = std::fs::read_dir(dir) {
        let mut found: Vec<PathBuf> = entries
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.is_file())
            .filter(|p| {
                let upper = p
                    .file_name()
                    .map(|n| n.to_string_lossy().to_uppercase())
                    .unwrap_or_default();
                ["LICENSE", "LICENCE", "COPYING", "NOTICE", "UNLICENSE"]
                    .iter()
                    .any(|prefix| upper.starts_with(prefix))
            })
            .collect();
        found.sort();
        for path in found {
            if !names.contains(&path) {
                names.push(path);
            }
        }
    }
    names
        .into_iter()
        .filter_map(|path| {
            let text = std::fs::read_to_string(&path).ok()?;
            let text = text.trim().replace("\r\n", "\n");
            let name = path.file_name()?.to_string_lossy().to_string();
            (!text.is_empty() && text.len() < 256 * 1024).then_some((name, text))
        })
        .collect()
}

#[cfg(windows)]
fn windows_resources() {
    let icon = "assets/icons/devixar.ico";
    println!("cargo:rerun-if-changed={icon}");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") || !Path::new(icon).exists()
    {
        return;
    }
    let mut res = winresource::WindowsResource::new();
    res.set_icon(icon)
        .set("ProductName", "Devixar")
        .set("FileDescription", "Devixar code editor");
    if let Err(err) = res.compile() {
        println!("cargo:warning=no Windows icon resource: {err}");
    }
}
