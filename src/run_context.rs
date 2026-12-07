//! Tests for what is under the cursor (Ctrl+Shift+F10): the
//! test function at the cursor, else the tests of the file. Commands use
//! each ecosystem's own runner and its filter syntax.

use std::path::{Path, PathBuf};

use crate::outline::{self, Symbol, SymbolKind};
use crate::tasks::{self, TaskDef, TaskKind};
use crate::terminal::shell_quote;

pub struct FileContext<'a> {
    pub root: &'a Path,
    pub file: &'a Path,
    pub text: &'a str,
    /// Byte offset.
    pub cursor: usize,
    /// Language id, as in `languages.toml`.
    pub language: &'a str,
    pub grammar: &'a str,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scope {
    /// The test at the cursor, else the file's tests; only in test files
    /// (or, for Rust, inside a test module).
    Cursor,
    /// The tests for this file, also from a source file: its package,
    /// module or matching test file.
    File,
}

pub fn test_task(ctx: &FileContext, scope: Scope) -> Option<TaskDef> {
    match ctx.language {
        "go" => go(ctx, scope),
        "rust" => rust(ctx, scope),
        "python" => python(ctx, scope),
        "php" => php(ctx, scope),
        "javascript" | "typescript" | "tsx" => js(ctx, scope),
        "java" | "kotlin" => jvm(ctx, scope),
        "swift" => swift(ctx, scope),
        _ => None,
    }
}

// ------------------------------------------------------------- helpers

/// The nearest folder from the file up to the project root holding one of
/// `markers`.
fn project_dir(ctx: &FileContext, markers: &[&str]) -> Option<PathBuf> {
    let mut dir = ctx.file.parent()?;
    loop {
        if markers.iter().any(|m| dir.join(m).exists()) {
            return Some(dir.to_path_buf());
        }
        if dir == ctx.root || !dir.starts_with(ctx.root) {
            return None;
        }
        dir = dir.parent()?;
    }
}

fn rel(path: &Path, base: &Path) -> String {
    path.strip_prefix(base)
        .unwrap_or(path)
        .to_string_lossy()
        .replace('\\', "/")
}

fn file_name(ctx: &FileContext) -> String {
    ctx.file
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_default()
}

fn task(ctx: &FileContext, dir: &Path, name: String, command: String) -> TaskDef {
    let cwd = rel(dir, ctx.root);
    TaskDef {
        name,
        command,
        cwd: (!cwd.is_empty()).then_some(cwd),
        group: "tests".into(),
        key: None,
        kind: TaskKind::Test,
        languages: vec![ctx.language.to_string()],
    }
}

/// The innermost symbol around the cursor that `pred` accepts.
pub(crate) fn enclosing(
    symbols: &[Symbol],
    cursor: usize,
    pred: impl Fn(&Symbol) -> bool,
) -> Option<&Symbol> {
    symbols
        .iter()
        .filter(|s| s.range.start <= cursor && cursor <= s.range.end && pred(s))
        .max_by_key(|s| s.depth)
}

/// The attribute and comment lines right above an item.
fn lines_above(text: &str, start: usize) -> Vec<&str> {
    let line_start = text[..start].rfind('\n').map_or(0, |i| i + 1);
    text[..line_start]
        .lines()
        .rev()
        .map(str::trim)
        .take_while(|l| {
            l.starts_with("#[")
                || l.starts_with('@')
                || l.starts_with("//")
                || l.starts_with('*')
                || l.starts_with("/**")
        })
        .collect()
}

/// Whether an item carries one of `marks` (an annotation or attribute such
/// as `@Test`), in its own modifiers or on the lines above it.
fn marked(text: &str, item: &Symbol, marks: &[&str]) -> bool {
    let head = text.get(item.range.start..item.name_start).unwrap_or("");
    let above = lines_above(text, item.range.start);
    marks
        .iter()
        .any(|m| head.contains(m) || above.iter().any(|l| l.contains(m)))
}

fn regex_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        if "\\.+*?()|[]{}^$".contains(c) {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

// ------------------------------------------------------------------ Go

fn go(ctx: &FileContext, scope: Scope) -> Option<TaskDef> {
    let module = project_dir(ctx, &["go.mod"])?;
    let pkg = match rel(ctx.file.parent()?, &module) {
        r if r.is_empty() => ".".to_string(),
        r => format!("./{r}"),
    };
    let test_file = file_name(ctx).ends_with("_test.go");
    if scope == Scope::Cursor && !test_file {
        return None;
    }
    let is_test = |s: &Symbol| {
        s.kind == SymbolKind::Function
            && ["Test", "Benchmark", "Fuzz", "Example"]
                .iter()
                .any(|p| s.name.starts_with(p))
    };
    let symbols = if test_file {
        outline::outline(ctx.grammar, ctx.text)
    } else {
        Vec::new()
    };
    if scope == Scope::Cursor
        && let Some(f) = enclosing(&symbols, ctx.cursor, is_test)
    {
        let command = if f.name.starts_with("Benchmark") {
            format!("go test -run '^$' -bench '^{}$' {pkg}", f.name)
        } else {
            format!("go test -run '^{}$' {pkg}", f.name)
        };
        return Some(task(ctx, &module, format!("go test {}", f.name), command));
    }
    if test_file {
        let names: Vec<&str> = symbols
            .iter()
            .filter(|s| is_test(s) && !s.name.starts_with("Benchmark"))
            .map(|s| s.name.as_str())
            .collect();
        if !names.is_empty() {
            let command = format!("go test -run '^({})$' {pkg}", names.join("|"));
            return Some(task(
                ctx,
                &module,
                format!("go test {}", file_name(ctx)),
                command,
            ));
        }
    }
    Some(task(
        ctx,
        &module,
        format!("go test {pkg}"),
        format!("go test {pkg}"),
    ))
}

// ---------------------------------------------------------------- Rust

fn is_rust_test(text: &str, item: &Symbol) -> bool {
    lines_above(text, item.range.start)
        .iter()
        .any(|l| l.starts_with("#[") && l.contains("test") && !l.contains("cfg(test)"))
}

fn rust(ctx: &FileContext, scope: Scope) -> Option<TaskDef> {
    let krate = project_dir(ctx, &["Cargo.toml"])?;
    let rel_file = rel(ctx.file, &krate);
    let stem = |p: &str| {
        p.split('/')
            .next()
            .unwrap_or(p)
            .trim_end_matches(".rs")
            .to_string()
    };
    let (target, mut path): (String, Vec<String>) = if let Some(r) = rel_file.strip_prefix("tests/")
    {
        (format!(" --test {}", stem(r)), Vec::new())
    } else if let Some(r) = rel_file.strip_prefix("src/bin/") {
        (format!(" --bin {}", stem(r)), Vec::new())
    } else {
        let r = rel_file.strip_prefix("src/")?;
        let mut parts: Vec<String> = r
            .trim_end_matches(".rs")
            .split('/')
            .map(str::to_string)
            .collect();
        if parts.last().is_some_and(|p| p == "mod")
            || (parts.len() == 1 && (parts[0] == "main" || parts[0] == "lib"))
        {
            parts.pop();
        }
        (String::new(), parts)
    };
    let integration = target.starts_with(" --test");

    let symbols = outline::outline(ctx.grammar, ctx.text);
    let mut modules: Vec<&Symbol> = symbols
        .iter()
        .filter(|s| {
            s.kind == SymbolKind::Module && s.range.start <= ctx.cursor && ctx.cursor <= s.range.end
        })
        .collect();
    modules.sort_by_key(|s| s.depth);
    let test_fn = enclosing(&symbols, ctx.cursor, |s| {
        matches!(s.kind, SymbolKind::Function | SymbolKind::Method) && is_rust_test(ctx.text, s)
    });
    let in_tests_module = modules.iter().any(|m| m.name == "tests");

    let filter = |path: &[String]| {
        if path.is_empty() {
            String::new()
        } else {
            format!(" {}", path.join("::"))
        }
    };
    match scope {
        Scope::Cursor => {
            if let Some(f) = test_fn {
                path.extend(modules.iter().map(|m| m.name.clone()));
                path.push(f.name.clone());
                let ignored = lines_above(ctx.text, f.range.start)
                    .iter()
                    .any(|l| l.starts_with("#[ignore"));
                let extra = if ignored { " -- --include-ignored" } else { "" };
                let command = format!("cargo test{target}{}{extra}", filter(&path));
                Some(task(ctx, &krate, format!("cargo test {}", f.name), command))
            } else if in_tests_module || integration {
                path.extend(modules.iter().map(|m| m.name.clone()));
                let command = format!("cargo test{target}{}", filter(&path));
                Some(task(
                    ctx,
                    &krate,
                    format!("cargo test {}", file_name(ctx)),
                    command,
                ))
            } else {
                None
            }
        }
        Scope::File => {
            let command = format!("cargo test{target}{}", filter(&path));
            Some(task(
                ctx,
                &krate,
                format!("cargo test {}", file_name(ctx)),
                command,
            ))
        }
    }
}

// -------------------------------------------------------------- Python

fn python(ctx: &FileContext, scope: Scope) -> Option<TaskDef> {
    let dir = project_dir(
        ctx,
        &[
            "pyproject.toml",
            "setup.py",
            "setup.cfg",
            "pytest.ini",
            "tox.ini",
            "manage.py",
            "requirements.txt",
        ],
    )
    .unwrap_or_else(|| ctx.root.to_path_buf());
    let name = file_name(ctx);
    let test_file = name.starts_with("test_") || name.ends_with("_test.py");
    let target = if test_file {
        ctx.file.to_path_buf()
    } else if scope == Scope::File {
        let stem = ctx.file.file_stem()?.to_string_lossy().to_string();
        let parent = ctx.file.parent()?;
        [
            parent.join(format!("test_{stem}.py")),
            parent.join("tests").join(format!("test_{stem}.py")),
            dir.join("tests").join(format!("test_{stem}.py")),
        ]
        .into_iter()
        .find(|p| p.exists())?
    } else {
        return None;
    };

    let (mut class, mut func) = (None, None);
    if scope == Scope::Cursor {
        let symbols = outline::outline(ctx.grammar, ctx.text);
        if let Some(f) = enclosing(&symbols, ctx.cursor, |s| {
            matches!(s.kind, SymbolKind::Function | SymbolKind::Method)
                && s.name.starts_with("test")
        }) {
            class = enclosing(&symbols, f.range.start, |s| {
                s.kind == SymbolKind::Class && s.depth < f.depth
            })
            .map(|c| c.name.clone());
            func = Some(f.name.clone());
        } else {
            class = enclosing(&symbols, ctx.cursor, |s| {
                s.kind == SymbolKind::Class && s.name.starts_with("Test")
            })
            .map(|c| c.name.clone());
        }
    }

    let run = tasks::python_runner(&dir);
    let python = match run {
        "" => "python3".to_string(),
        ".venv/bin/" => ".venv/bin/python".to_string(),
        _ => format!("{run}python"),
    };
    let relpath = rel(&target, &dir);
    let label = func
        .clone()
        .or(class.clone())
        .unwrap_or_else(|| relpath.clone());
    let django = dir.join("manage.py").exists();
    let target_text = if target == ctx.file {
        ctx.text.to_string()
    } else {
        std::fs::read_to_string(&target).unwrap_or_default()
    };
    let unittest =
        target_text.contains("import unittest") || target_text.contains("unittest.TestCase");
    let pytest = tasks::uses_pytest(&dir) || !(django || unittest);
    let command = if pytest {
        let pytest = match run {
            "" => "python3 -m pytest".to_string(),
            ".venv/bin/" => ".venv/bin/python -m pytest".to_string(),
            _ => format!("{run}pytest"),
        };
        let node: String = [Some(relpath.clone()), class, func]
            .into_iter()
            .flatten()
            .collect::<Vec<_>>()
            .join("::");
        format!("{pytest} {}", shell_quote(&node))
    } else {
        let module = relpath.trim_end_matches(".py").replace('/', ".");
        let dotted: String = [Some(module), class, func]
            .into_iter()
            .flatten()
            .collect::<Vec<_>>()
            .join(".");
        if django {
            format!("{python} manage.py test {dotted}")
        } else {
            format!("{python} -m unittest {dotted}")
        }
    };
    Some(task(ctx, &dir, format!("test {label}"), command))
}

// ----------------------------------------------------------------- PHP

fn php(ctx: &FileContext, scope: Scope) -> Option<TaskDef> {
    let dir = project_dir(ctx, &["composer.json"])?;
    if !file_name(ctx).ends_with("Test.php") {
        return None;
    }
    let php = tasks::Php::for_dir(&dir);
    let relpath = rel(ctx.file, &dir);

    let method = (scope == Scope::Cursor)
        .then(|| {
            let symbols = outline::outline(ctx.grammar, ctx.text);
            enclosing(&symbols, ctx.cursor, |s| {
                s.kind == SymbolKind::Method
                    && (s.name.starts_with("test")
                        || lines_above(ctx.text, s.range.start)
                            .iter()
                            .any(|l| l.contains("#[Test") || l.contains("@test")))
            })
            .map(|m| m.name.clone())
        })
        .flatten();

    let pest = dir.join("vendor/bin/pest").exists();
    let pest_test = (pest && scope == Scope::Cursor)
        .then(|| pest_description(ctx.text, ctx.cursor))
        .flatten();
    let label = pest_test
        .clone()
        .or_else(|| method.clone())
        .unwrap_or_else(|| file_name(ctx));
    let command = if pest {
        let filter = pest_test
            .or(method)
            .map(|t| format!(" --filter {}", shell_quote(&regex_escape(&t))))
            .unwrap_or_default();
        php.bin(&format!("pest {}{filter}", shell_quote(&relpath)))
    } else if dir.join("artisan").exists() {
        let filter = method
            .map(|m| format!(" --filter {}", shell_quote(&m)))
            .unwrap_or_default();
        php.artisan(&format!("test {}{filter}", shell_quote(&relpath)))
    } else {
        let config = match tasks::drupal_web_root(&dir) {
            Some(web)
                if !dir.join("phpunit.xml").exists() && !dir.join("phpunit.xml.dist").exists() =>
            {
                format!(" -c {web}/core")
            }
            _ => String::new(),
        };
        let filter = method
            .map(|m| format!(" --filter '/::{m}( |$)/'"))
            .unwrap_or_default();
        php.bin(&format!(
            "phpunit{config}{filter} {}",
            shell_quote(&relpath)
        ))
    };
    let tool = if pest { "pest" } else { "phpunit" };
    Some(task(ctx, &dir, format!("{tool} {label}"), command))
}

/// The description of the Pest test the cursor is in: the nearest
/// `it('…')` or `test('…')` at or above its line.
fn pest_description(text: &str, cursor: usize) -> Option<String> {
    let cursor = cursor.min(text.len());
    let line_end = text[cursor..].find('\n').map_or(text.len(), |i| cursor + i);
    for line in text.get(..line_end)?.lines().rev() {
        let line = line.trim_start();
        let Some(rest) = line
            .strip_prefix("it(")
            .or_else(|| line.strip_prefix("test("))
        else {
            continue;
        };
        let rest = rest.trim_start();
        let quote = rest.chars().next().filter(|c| *c == '\'' || *c == '"')?;
        let mut out = String::new();
        let mut chars = rest[1..].chars();
        while let Some(c) = chars.next() {
            match c {
                '\\' => out.extend(chars.next()),
                c if c == quote => return Some(out),
                c => out.push(c),
            }
        }
        return None;
    }
    None
}

// -------------------------------------------------- JavaScript, TypeScript

fn is_js_test_file(path: &Path) -> bool {
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_default();
    name.contains(".test.")
        || name.contains(".spec.")
        || path.components().any(|c| c.as_os_str() == "__tests__")
}

fn js(ctx: &FileContext, scope: Scope) -> Option<TaskDef> {
    let dir = project_dir(ctx, &["package.json"])?;
    let target = if is_js_test_file(ctx.file) {
        ctx.file.to_path_buf()
    } else if scope == Scope::File {
        let stem = ctx.file.file_stem()?.to_string_lossy().to_string();
        let ext = ctx.file.extension()?.to_string_lossy().to_string();
        let parent = ctx.file.parent()?;
        ["test", "spec"]
            .iter()
            .flat_map(|kind| {
                let name = format!("{stem}.{kind}.{ext}");
                [parent.join(&name), parent.join("__tests__").join(&name)]
            })
            .find(|p| p.exists())?
    } else {
        return None;
    };

    let name = (scope == Scope::Cursor && target == ctx.file)
        .then(|| {
            let calls = outline::js_test_calls(ctx.grammar, ctx.text);
            let around: Vec<&outline::TestCall> = calls
                .iter()
                .filter(|c| c.range.start <= ctx.cursor && ctx.cursor <= c.range.end)
                .collect();
            around
                .iter()
                .rev()
                .find(|c| c.function == "it" || c.function == "test")
                .or_else(|| around.last())
                .map(|c| c.name.clone())
        })
        .flatten();

    let deps = std::fs::read_to_string(dir.join("package.json"))
        .ok()
        .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok())
        .map(|json| {
            ["dependencies", "devDependencies"]
                .iter()
                .filter_map(|k| json.get(k)?.as_object())
                .flat_map(|o| o.keys().cloned())
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    let has = |d: &str| deps.iter().any(|k| k == d);
    let pm = tasks::js_package_manager(&dir);
    let x = tasks::js_exec(pm);
    let file = shell_quote(&rel(&target, &dir));
    let pattern = name.as_deref().map(|n| shell_quote(&regex_escape(n)));
    let command = if has("vitest") {
        format!(
            "{x} vitest run {file}{}",
            pattern.map(|p| format!(" -t {p}")).unwrap_or_default()
        )
    } else if has("jest") {
        format!(
            "{x} jest {file}{}",
            pattern.map(|p| format!(" -t {p}")).unwrap_or_default()
        )
    } else if has("mocha") {
        format!(
            "{x} mocha {file}{}",
            pattern.map(|p| format!(" --grep {p}")).unwrap_or_default()
        )
    } else if pm == "bun" {
        format!(
            "bun test {file}{}",
            pattern.map(|p| format!(" -t {p}")).unwrap_or_default()
        )
    } else {
        format!(
            "node --test{} {file}",
            pattern
                .map(|p| format!(" --test-name-pattern={p}"))
                .unwrap_or_default()
        )
    };
    let label = name.unwrap_or_else(|| file_name(ctx));
    Some(task(ctx, &dir, format!("test {label}"), command))
}

// ------------------------------------------------------- Java and Kotlin

const JUNIT_MARKS: &[&str] = &[
    "@Test",
    "@ParameterizedTest",
    "@RepeatedTest",
    "@TestFactory",
];

fn is_jvm_test_file(path: &Path) -> bool {
    let stem = path
        .file_stem()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_default();
    stem.ends_with("Test")
        || stem.ends_with("Tests")
        || stem.ends_with("IT")
        || path.to_string_lossy().contains("/src/test/")
}

/// The `package` a Java or Kotlin file declares.
fn jvm_package(text: &str) -> Option<String> {
    text.lines()
        .map(str::trim)
        .find_map(|l| l.strip_prefix("package "))
        .map(|p| p.trim_end_matches(';').trim().to_string())
}

fn jvm(ctx: &FileContext, scope: Scope) -> Option<TaskDef> {
    let module = project_dir(ctx, &["build.gradle", "build.gradle.kts", "pom.xml"])?;
    let test_file = is_jvm_test_file(ctx.file);
    if scope == Scope::Cursor && !test_file {
        return None;
    }
    // From a source file, its test class: src/main/x/Cart.kt -> src/test/x/CartTest.kt
    let (target, text) = if test_file {
        (ctx.file.to_path_buf(), ctx.text.to_string())
    } else {
        let ext = ctx.file.extension()?.to_string_lossy().to_string();
        let stem = ctx.file.file_stem()?.to_string_lossy().to_string();
        let rel_dir = rel(ctx.file.parent()?, &module);
        let test_dir = module.join(rel_dir.replacen("src/main/", "src/test/", 1));
        let found = ["Test", "Tests"]
            .iter()
            .map(|s| test_dir.join(format!("{stem}{s}.{ext}")))
            .find(|p| p.exists());
        match found {
            Some(path) => {
                let text = std::fs::read_to_string(&path).unwrap_or_default();
                (path, text)
            }
            None => (PathBuf::new(), String::new()),
        }
    };

    let mut filter = None;
    let mut label = file_name(ctx);
    if !text.is_empty() {
        let symbols = outline::outline(ctx.grammar, &text);
        let class = symbols
            .iter()
            .filter(|s| s.kind == SymbolKind::Class && s.depth == 0)
            .find(|s| !test_file || (s.range.start <= ctx.cursor && ctx.cursor <= s.range.end))
            .or_else(|| {
                symbols
                    .iter()
                    .find(|s| s.kind == SymbolKind::Class && s.depth == 0)
            })
            .map(|s| s.name.clone())
            .unwrap_or_else(|| {
                target
                    .file_stem()
                    .map(|s| s.to_string_lossy().to_string())
                    .unwrap_or_default()
            });
        let fqn = match jvm_package(&text) {
            Some(pkg) => format!("{pkg}.{class}"),
            None => class.clone(),
        };
        let method = (scope == Scope::Cursor)
            .then(|| {
                enclosing(&symbols, ctx.cursor, |s| {
                    matches!(s.kind, SymbolKind::Method | SymbolKind::Function)
                        && (marked(&text, s, JUNIT_MARKS) || s.name.starts_with("test"))
                })
            })
            .flatten()
            .map(|m| m.name.trim_matches('`').to_string());
        label = method.clone().unwrap_or(class);
        filter = Some((fqn, method));
    }

    if tasks::is_gradle_project(&module) {
        // Run from the build's root, naming the module's task.
        let mut root = module.clone();
        while !(root.join("settings.gradle").exists()
            || root.join("settings.gradle.kts").exists()
            || root.join("gradlew").exists())
        {
            match root.parent() {
                Some(parent) if parent.starts_with(ctx.root) => root = parent.to_path_buf(),
                _ => {
                    root = module.clone();
                    break;
                }
            }
        }
        let path = rel(&module, &root);
        let test = if path.is_empty() {
            "test".to_string()
        } else {
            format!(":{}:test", path.replace('/', ":"))
        };
        let tests = match &filter {
            Some((fqn, Some(method))) => {
                format!(" --tests {}", shell_quote(&format!("{fqn}.{method}")))
            }
            Some((fqn, None)) => format!(" --tests {}", shell_quote(fqn)),
            None => String::new(),
        };
        let command = format!("{} {test}{tests}", tasks::gradle_cmd(&root));
        return Some(task(ctx, &root, format!("gradle test {label}"), command));
    }

    // Maven: from the top pom, selecting the module.
    let mut root = module.clone();
    while let Some(parent) = root
        .parent()
        .filter(|p| p.starts_with(ctx.root) && p.join("pom.xml").exists())
    {
        root = parent.to_path_buf();
    }
    let path = rel(&module, &root);
    let select = if path.is_empty() {
        String::new()
    } else {
        format!(" -pl {path} -am -Dsurefire.failIfNoSpecifiedTests=false")
    };
    let test = match &filter {
        Some((fqn, Some(method))) => format!(" -Dtest={}", shell_quote(&format!("{fqn}#{method}"))),
        Some((fqn, None)) => format!(" -Dtest={}", shell_quote(fqn)),
        None => String::new(),
    };
    let command = format!("{} test{select}{test}", tasks::maven_cmd(&root));
    Some(task(ctx, &root, format!("mvn test {label}"), command))
}

// ---------------------------------------------------------------- Swift

/// XCTest methods (`testX` in a class) and Swift Testing functions (`@Test`).
fn swift(ctx: &FileContext, scope: Scope) -> Option<TaskDef> {
    let package = project_dir(ctx, &["Package.swift"])?;
    let in_tests =
        rel(ctx.file, &package).starts_with("Tests/") || file_name(ctx).ends_with("Tests.swift");
    if !in_tests {
        return (scope == Scope::File)
            .then(|| task(ctx, &package, "swift test".into(), "swift test".into()));
    }
    let symbols = outline::outline(ctx.grammar, ctx.text);
    let is_test = |s: &Symbol| {
        matches!(s.kind, SymbolKind::Method | SymbolKind::Function)
            && (s.name.starts_with("test") || marked(ctx.text, s, &["@Test"]))
    };
    let class_of = |s: &Symbol| {
        enclosing(&symbols, s.range.start, |c| {
            c.kind == SymbolKind::Class && c.depth < s.depth
        })
    };
    // A regex against "Module.Class/method"; "." also matches the "/".
    let id = |s: &Symbol| match class_of(s) {
        Some(class) => format!("{}.{}", class.name, s.name),
        None => s.name.clone(),
    };
    let (label, filter) =
        match enclosing(&symbols, ctx.cursor, is_test).filter(|_| scope == Scope::Cursor) {
            Some(f) => (f.name.clone(), id(f)),
            None => {
                let classes: Vec<String> = symbols
                    .iter()
                    .filter(|s| s.kind == SymbolKind::Class && s.depth == 0)
                    .map(|s| s.name.clone())
                    .collect();
                let loose: Vec<String> = symbols
                    .iter()
                    .filter(|s| is_test(s) && class_of(s).is_none())
                    .map(|s| s.name.clone())
                    .collect();
                let all: Vec<String> = classes.into_iter().chain(loose).collect();
                if all.is_empty() {
                    return Some(task(
                        ctx,
                        &package,
                        "swift test".into(),
                        "swift test".into(),
                    ));
                }
                (file_name(ctx), all.join("|"))
            }
        };
    Some(task(
        ctx,
        &package,
        format!("swift test {label}"),
        format!("swift test --filter {}", shell_quote(&filter)),
    ))
}

#[cfg(test)]
mod tests {
    use super::{FileContext, Scope, test_task};
    use std::path::{Path, PathBuf};

    fn project(name: &str, files: &[(&str, &str)]) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "{}-ctx-{name}-{}",
            crate::APP_NAME,
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        for (file, text) in files {
            let path = dir.join(file);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(&path, text).unwrap();
        }
        dir
    }

    /// The command for `file`, with the cursor at the first `|` in its text.
    fn command(
        root: &Path,
        file: &str,
        language: &str,
        scope: Scope,
    ) -> Option<(String, Option<String>)> {
        let path = root.join(file);
        let marked = std::fs::read_to_string(&path).unwrap();
        let cursor = marked.find('|').unwrap_or(0);
        let text = marked.replacen('|', "", 1);
        let grammar = if language == "javascript" {
            "javascript"
        } else {
            language
        };
        let ctx = FileContext {
            root,
            file: &path,
            text: &text,
            cursor,
            language,
            grammar,
        };
        test_task(&ctx, scope).map(|t| (t.command, t.cwd))
    }

    #[test]
    fn go_tests() {
        let root = project(
            "go",
            &[
                ("api/go.mod", "module x\n"),
                (
                    "api/shop/cart_test.go",
                    "package shop\nfunc TestAdd(t *testing.T) {}\nfunc TestTotal(t *testing.T) { | }\nfunc BenchmarkAdd(b *testing.B) {}\n",
                ),
                ("api/shop/cart.go", "package shop\nfunc Add() {|}\n"),
            ],
        );
        let at = command(&root, "api/shop/cart_test.go", "go", Scope::Cursor).unwrap();
        assert_eq!(
            at,
            (
                "go test -run '^TestTotal$' ./shop".into(),
                Some("api".into())
            )
        );
        let file = command(&root, "api/shop/cart_test.go", "go", Scope::File).unwrap();
        assert_eq!(file.0, "go test -run '^(TestAdd|TestTotal)$' ./shop");
        assert_eq!(
            command(&root, "api/shop/cart.go", "go", Scope::Cursor),
            None
        );
        assert_eq!(
            command(&root, "api/shop/cart.go", "go", Scope::File)
                .unwrap()
                .0,
            "go test ./shop"
        );
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn rust_tests() {
        let root = project(
            "rust",
            &[
                ("Cargo.toml", "[package]\n"),
                (
                    "src/lsp.rs",
                    "fn a() {}\n#[cfg(test)]\nmod tests {\n    #[test]\n    #[ignore = \"slow\"]\n    fn talks() { | }\n}\n",
                ),
                ("src/main.rs", "fn main() { | }\n"),
                ("tests/api.rs", "#[tokio::test]\nasync fn serves() { | }\n"),
            ],
        );
        let at = command(&root, "src/lsp.rs", "rust", Scope::Cursor).unwrap();
        assert_eq!(at.0, "cargo test lsp::tests::talks -- --include-ignored");
        assert_eq!(
            command(&root, "src/lsp.rs", "rust", Scope::File).unwrap().0,
            "cargo test lsp"
        );
        assert_eq!(command(&root, "src/main.rs", "rust", Scope::Cursor), None);
        assert_eq!(
            command(&root, "tests/api.rs", "rust", Scope::Cursor)
                .unwrap()
                .0,
            "cargo test --test api serves"
        );
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn python_tests() {
        let root = project(
            "py",
            &[
                ("pyproject.toml", "[tool.pytest.ini_options]\n"),
                (
                    "tests/test_cart.py",
                    "class TestCart:\n    def test_total(self):\n        assert | 1\n",
                ),
            ],
        );
        let at = command(&root, "tests/test_cart.py", "python", Scope::Cursor).unwrap();
        assert_eq!(
            at.0,
            "python3 -m pytest tests/test_cart.py::TestCart::test_total"
        );
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn drupal_phpunit_in_ddev() {
        let root = project(
            "php",
            &[
                ("composer.json", "{}"),
                (".ddev/config.yaml", ""),
                ("web/core/lib/Drupal.php", ""),
                (
                    "web/modules/custom/shop/tests/src/Unit/CartTest.php",
                    "<?php\nclass CartTest {\n  public function testTotal() { | }\n}\n",
                ),
            ],
        );
        let at = command(
            &root,
            "web/modules/custom/shop/tests/src/Unit/CartTest.php",
            "php",
            Scope::Cursor,
        )
        .unwrap();
        assert_eq!(
            at.0,
            "ddev exec vendor/bin/phpunit -c web/core --filter '/::testTotal( |$)/' web/modules/custom/shop/tests/src/Unit/CartTest.php"
        );
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn pest_test_at_cursor_in_sail() {
        let root = project(
            "pest",
            &[
                ("composer.json", "{}"),
                ("artisan", ""),
                ("vendor/bin/pest", ""),
                ("vendor/bin/sail", ""),
                (
                    "docker-compose.yml",
                    "services:\n  laravel.test:\n    build: ./vendor/laravel/sail/runtimes/8.4\n",
                ),
                (
                    "tests/Feature/CartTest.php",
                    "<?php\nit('adds (two) items', function () {\n    expect(1)|->toBe(1);\n});\n",
                ),
            ],
        );
        let at = command(&root, "tests/Feature/CartTest.php", "php", Scope::Cursor).unwrap();
        assert_eq!(
            at.0,
            "vendor/bin/sail bin pest tests/Feature/CartTest.php --filter 'adds \\(two\\) items'"
        );
        let file = command(&root, "tests/Feature/CartTest.php", "php", Scope::File).unwrap();
        assert_eq!(
            file.0,
            "vendor/bin/sail bin pest tests/Feature/CartTest.php"
        );
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn jvm_tests() {
        let root = project(
            "jvm",
            &[
                ("settings.gradle.kts", ""),
                ("gradlew", ""),
                ("app/build.gradle.kts", ""),
                (
                    "app/src/main/kotlin/shop/Cart.kt",
                    "package shop\nclass Cart { fun add() {|} }\n",
                ),
                (
                    "app/src/test/kotlin/shop/CartTest.kt",
                    "package shop\nclass CartTest {\n  @Test\n  fun `adds items`() { | }\n}\n",
                ),
                ("svc/pom.xml", "<project/>"),
                ("svc/core/pom.xml", "<project/>"),
                (
                    "svc/core/src/test/java/a/CartTest.java",
                    "package a;\nclass CartTest {\n  @Test void totals() { | }\n}\n",
                ),
            ],
        );
        let at = command(
            &root,
            "app/src/test/kotlin/shop/CartTest.kt",
            "kotlin",
            Scope::Cursor,
        )
        .unwrap();
        assert_eq!(
            at.0,
            "./gradlew :app:test --tests 'shop.CartTest.adds items'"
        );
        assert_eq!(at.1, None);
        let from_source = command(
            &root,
            "app/src/main/kotlin/shop/Cart.kt",
            "kotlin",
            Scope::File,
        )
        .unwrap();
        assert_eq!(from_source.0, "./gradlew :app:test --tests shop.CartTest");
        assert_eq!(
            command(
                &root,
                "app/src/main/kotlin/shop/Cart.kt",
                "kotlin",
                Scope::Cursor
            ),
            None
        );
        let maven = command(
            &root,
            "svc/core/src/test/java/a/CartTest.java",
            "java",
            Scope::Cursor,
        )
        .unwrap();
        assert_eq!(
            maven,
            ("mvn test -pl core -am -Dsurefire.failIfNoSpecifiedTests=false -Dtest='a.CartTest#totals'".into(), Some("svc".into()))
        );
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn swift_tests() {
        let root = project(
            "swift",
            &[
                ("Package.swift", ""),
                (
                    "Tests/ShopTests/CartTests.swift",
                    "import XCTest\nclass CartTests: XCTestCase {\n  func testTotal() { | }\n}\n@Test func works() {}\n",
                ),
            ],
        );
        let at = command(
            &root,
            "Tests/ShopTests/CartTests.swift",
            "swift",
            Scope::Cursor,
        )
        .unwrap();
        assert_eq!(at.0, "swift test --filter CartTests.testTotal");
        let file = command(
            &root,
            "Tests/ShopTests/CartTests.swift",
            "swift",
            Scope::File,
        )
        .unwrap();
        assert_eq!(file.0, "swift test --filter 'CartTests|works'");
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn js_tests() {
        let root = project(
            "js",
            &[
                ("web/package.json", r#"{"devDependencies":{"vitest":"^3"}}"#),
                (
                    "web/src/cart.test.ts",
                    "describe('cart', () => {\n  it('adds (items)', () => { | });\n});\n",
                ),
                ("web/src/cart.ts", "export const x = |1;\n"),
            ],
        );
        let at = command(&root, "web/src/cart.test.ts", "typescript", Scope::Cursor).unwrap();
        assert_eq!(
            at,
            (
                "npx vitest run src/cart.test.ts -t 'adds \\(items\\)'".into(),
                Some("web".into())
            )
        );
        assert_eq!(
            command(&root, "web/src/cart.ts", "typescript", Scope::Cursor),
            None
        );
        assert_eq!(
            command(&root, "web/src/cart.ts", "typescript", Scope::File)
                .unwrap()
                .0,
            "npx vitest run src/cart.test.ts"
        );
        std::fs::remove_dir_all(&root).unwrap();
    }
}
