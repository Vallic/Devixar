//! What a file is called: a tab's title is the file's name, with as much of
//! its folder in front as tells it from the other open files of that name;
//! a reference is its path in the project, with a line.

use std::collections::HashMap;
use std::path::Path;

/// How a file is named to someone else: its path in the project, with `/`
/// between the parts whatever the system, or its whole path when it is not
/// in the project; `:line` (1-based) after it when a line is meant.
pub fn reference(root: &Path, path: &Path, line: Option<u32>) -> String {
    let mut name = match path.strip_prefix(root) {
        Ok(inside) if inside.components().next().is_some() => inside
            .iter()
            .map(|part| part.to_string_lossy())
            .collect::<Vec<_>>()
            .join("/"),
        _ => path.display().to_string(),
    };
    if let Some(line) = line {
        name.push_str(&format!(":{line}"));
    }
    name
}

/// The titles for tabs showing `paths`, in their order.
pub fn tab_titles(paths: &[&Path]) -> Vec<String> {
    let name = |path: &Path| {
        path.file_name()
            .map(|name| name.to_string_lossy().to_string())
            .unwrap_or_default()
    };
    let mut same: HashMap<String, Vec<usize>> = HashMap::new();
    for (ix, path) in paths.iter().enumerate() {
        same.entry(name(path)).or_default().push(ix);
    }
    let mut titles: Vec<String> = paths.iter().map(|path| name(path)).collect();
    for group in same.values().filter(|group| group.len() > 1) {
        // The folders above each file, nearest first.
        let parents: Vec<Vec<String>> = group
            .iter()
            .map(|&ix| {
                paths[ix]
                    .parent()
                    .into_iter()
                    .flat_map(Path::iter)
                    .rev()
                    .map(|part| part.to_string_lossy().to_string())
                    .filter(|part| part != "/" && part != "\\")
                    .collect()
            })
            .collect();
        let deepest = parents.iter().map(Vec::len).max().unwrap_or(0);
        // As many folders as make every title of the group its own.
        let title = |ix: usize, depth: usize| {
            let mut parts: Vec<&str> = parents[ix].iter().take(depth).map(String::as_str).collect();
            parts.reverse();
            parts.push(&titles[group[ix]]);
            parts.join("/")
        };
        let depth = (1..=deepest)
            .find(|&depth| {
                let mut seen: Vec<String> = (0..group.len()).map(|ix| title(ix, depth)).collect();
                seen.sort();
                seen.windows(2).all(|pair| pair[0] != pair[1])
            })
            .unwrap_or(deepest);
        let named: Vec<String> = (0..group.len()).map(|ix| title(ix, depth)).collect();
        for (ix, title) in group.iter().zip(named) {
            titles[*ix] = title;
        }
    }
    titles
}

#[cfg(test)]
mod tests {
    use super::tab_titles;
    use std::path::Path;

    fn titles(paths: &[&str]) -> Vec<String> {
        let paths: Vec<&Path> = paths.iter().map(Path::new).collect();
        tab_titles(&paths)
    }

    #[test]
    fn refers_to_files_by_their_path_in_the_project() {
        use super::reference;
        let root = Path::new("/work/shop");
        assert_eq!(
            reference(root, Path::new("/work/shop/src/cart.php"), None),
            "src/cart.php"
        );
        assert_eq!(
            reference(root, Path::new("/work/shop/src/cart.php"), Some(12)),
            "src/cart.php:12"
        );
        assert_eq!(
            reference(root, Path::new("/work/shop/README.md"), Some(1)),
            "README.md:1"
        );
        // Not in the project: the whole path.
        assert_eq!(
            reference(root, Path::new("/etc/hosts"), Some(3)),
            "/etc/hosts:3"
        );
        assert_eq!(
            reference(root, Path::new("/work/shopping/a.txt"), None),
            "/work/shopping/a.txt"
        );
        assert_eq!(reference(root, root, None), "/work/shop");
    }

    #[test]
    fn names_alone_when_they_differ() {
        assert_eq!(
            titles(&["/p/src/main.rs", "/p/src/lib.rs"]),
            ["main.rs", "lib.rs"]
        );
        assert_eq!(titles(&[]), Vec::<String>::new());
    }

    #[test]
    fn same_names_show_their_folders() {
        assert_eq!(
            titles(&["/p/admin/index.php", "/p/web/index.php", "/p/web/app.js"]),
            ["admin/index.php", "web/index.php", "app.js"]
        );
        // As many folders as it takes, the same number for the whole group.
        assert_eq!(
            titles(&["/p/a/src/mod.rs", "/p/b/src/mod.rs", "/p/c/lib/mod.rs"]),
            ["a/src/mod.rs", "b/src/mod.rs", "c/lib/mod.rs"]
        );
        // One of them at the top: it has no folder to show.
        assert_eq!(titles(&["mod.rs", "src/mod.rs"]), ["mod.rs", "src/mod.rs"]);
        assert_eq!(
            titles(&["/README.md", "/docs/README.md"]),
            ["README.md", "docs/README.md"]
        );
    }
}
