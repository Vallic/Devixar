//! Commands to run in the terminal: found in the project (package.json
//! scripts, Cargo, Go, Composer, Python, Makefile, Docker Compose), defined in
//! `.devixar/tasks.toml`, or contributed by extensions.

use std::path::{Path, PathBuf};

use serde::Deserialize;

use crate::languages::LanguageDef;

/// What a task does, so Build (Ctrl+F9), Run (Shift+F10) and the test
/// actions can pick one without knowing every tool's name.
#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum TaskKind {
    #[default]
    Other,
    Install,
    Build,
    Run,
    Test,
    Lint,
    Format,
}

impl TaskKind {
    /// The kind a task name suggests: "build", "dev", "test:unit", "lint".
    pub fn from_name(name: &str) -> Self {
        let base = name
            .rsplit([' ', '/'])
            .next()
            .unwrap_or(name)
            .to_ascii_lowercase();
        let base = base.split(':').next().unwrap_or(&base);
        match base {
            "build" | "all" | "compile" => Self::Build,
            "run" | "dev" | "start" | "serve" | "watch" => Self::Run,
            "test" | "tests" | "spec" => Self::Test,
            // `make check` runs the tests by GNU convention; elsewhere it type-checks.
            "check" if name.starts_with("make ") => Self::Test,
            "check" | "lint" | "clippy" | "vet" | "analyse" | "analyze" | "typecheck" => Self::Lint,
            "fmt" | "format" | "prettier" => Self::Format,
            "install" | "sync" | "setup" | "bootstrap" => Self::Install,
            _ => Self::Other,
        }
    }
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct TaskDef {
    pub name: String,
    pub command: String,
    /// Relative to the project root; default the root.
    #[serde(default)]
    pub cwd: Option<String>,
    /// Where it came from, shown next to the name.
    #[serde(default)]
    pub group: String,
    /// Optional shortcut, for example "ctrl-alt-r".
    #[serde(default)]
    pub key: Option<String>,
    #[serde(default)]
    pub kind: TaskKind,
    /// Language ids it is for; empty for any.
    #[serde(default)]
    pub languages: Vec<String>,
}

/// Written to `.devixar/tasks.toml` the first time it is opened.
pub const SAMPLE_TASKS_FILE: &str = r#"# Project tasks: they show in Run Task (Alt+Shift+F10), the title bar
# menu and Find Action (Ctrl+Shift+A). Commands run in a terminal tab.
#
# Variables: ${file} ${relfile} ${dir} ${stem} ${root} ${line}
#
# [[task]]
# name = "serve"
# command = "php -S localhost:8000 -t web"
# cwd = "."            # relative to the project root
# key = "ctrl-alt-r"   # optional shortcut
# kind = "run"         # build, run, test, lint, format, install or other
# languages = ["php"]  # files it is for, when the project mixes several
#
# Without `kind`, the name decides: "build" is used by Ctrl+F9, "run" or
# "dev" by Shift+F10, "test" by Run Project Tests.
"#;

impl TaskDef {
    fn new(group: &str, name: impl Into<String>, command: impl Into<String>) -> Self {
        let name = name.into();
        Self {
            kind: TaskKind::from_name(&name),
            name,
            command: command.into(),
            cwd: None,
            group: group.into(),
            key: None,
            languages: Vec::new(),
        }
    }

    fn in_dir(mut self, dir: Option<&str>) -> Self {
        self.cwd = dir.filter(|d| !d.is_empty()).map(str::to_string);
        self
    }

    pub fn cwd_path(&self, root: &Path) -> PathBuf {
        match &self.cwd {
            Some(dir) => root.join(dir),
            None => root.to_path_buf(),
        }
    }
}

#[derive(Deserialize)]
struct TasksFile {
    #[serde(default)]
    task: Vec<TaskDef>,
}

pub fn parse_tasks_file(text: &str) -> anyhow::Result<Vec<TaskDef>> {
    let mut tasks = toml::from_str::<TasksFile>(text)?.task;
    for task in &mut tasks {
        if task.group.is_empty() {
            task.group = "project".into();
        }
        if task.kind == TaskKind::Other {
            task.kind = TaskKind::from_name(&task.name);
        }
    }
    Ok(tasks)
}

/// Path of the project's own task file.
pub fn project_tasks_path(root: &Path) -> PathBuf {
    root.join(format!(".{}", crate::APP_NAME))
        .join("tasks.toml")
}

/// Everything found in `root`, and in direct subfolders for monorepos
/// (for example `frontend/package.json` next to `backend/go.mod`).
pub fn detect(root: &Path) -> Vec<TaskDef> {
    let mut tasks = Vec::new();
    if let Ok(text) = std::fs::read_to_string(project_tasks_path(root)) {
        match parse_tasks_file(&text) {
            Ok(own) => tasks.extend(own),
            Err(err) => log::warn!("tasks.toml: {err}"),
        }
    }
    detect_in(root, None, &mut tasks);
    if let Ok(entries) = std::fs::read_dir(root) {
        let mut dirs: Vec<_> = entries
            .flatten()
            .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
            .map(|e| e.file_name().to_string_lossy().to_string())
            .filter(|n| {
                !n.starts_with('.')
                    && !matches!(
                        n.as_str(),
                        "node_modules" | "vendor" | "target" | "dist" | "build"
                    )
            })
            .collect();
        dirs.sort();
        for dir in dirs {
            detect_in(&root.join(&dir), Some(&dir), &mut tasks);
        }
    }
    tasks
}

/// The task of `kind` that fits the active file best: one whose folder
/// holds the file (the deepest such folder wins), then one for the file's
/// language, the project's own tasks.toml first. Without a file, the
/// project root's.
pub fn best_task<'a>(
    tasks: &'a [TaskDef],
    kind: TaskKind,
    root: &Path,
    active: Option<(&Path, Option<&str>)>,
) -> Option<&'a TaskDef> {
    let score = |task: &TaskDef| -> i64 {
        let dir = task.cwd_path(root);
        let place = match active {
            Some((file, _)) if file.starts_with(&dir) => 1000 + dir.components().count() as i64,
            Some(_) => 0,
            None if task.cwd.is_none() => 1000,
            None => 0,
        };
        let language = match active {
            Some((_, Some(lang))) if task.languages.iter().any(|l| l == lang) => 100,
            _ if task.languages.is_empty() => 50,
            _ => 0,
        };
        let own = if task.group == "project" { 500 } else { 0 };
        place + language + own
    };
    let mut best: Option<(i64, &TaskDef)> = None;
    for task in tasks.iter().filter(|t| t.kind == kind) {
        let s = score(task);
        if best.is_none_or(|(b, _)| s > b) {
            best = Some((s, task));
        }
    }
    best.map(|(_, t)| t)
}

const JS_LANGUAGES: &[&str] = &["javascript", "typescript", "tsx", "css", "html", "json"];

/// Collects the tasks of one folder.
struct Found<'a> {
    dir: &'a Path,
    rel: Option<&'a str>,
    tasks: &'a mut Vec<TaskDef>,
}

impl Found<'_> {
    fn has(&self, name: &str) -> bool {
        self.dir.join(name).exists()
    }

    fn group(&self, group: &str) -> String {
        match self.rel {
            Some(rel) => format!("{group} ({rel})"),
            None => group.to_string(),
        }
    }

    fn add(
        &mut self,
        group: &str,
        languages: &[&str],
        name: impl Into<String>,
        command: impl Into<String>,
    ) -> &mut TaskDef {
        let mut task = TaskDef::new(&self.group(group), name, command).in_dir(self.rel);
        task.languages = languages.iter().map(|l| l.to_string()).collect();
        self.tasks.push(task);
        self.tasks.last_mut().unwrap()
    }

    fn add_kind(
        &mut self,
        group: &str,
        languages: &[&str],
        kind: TaskKind,
        name: impl Into<String>,
        command: impl Into<String>,
    ) {
        let task = self.add(group, languages, name, command);
        task.kind = kind;
    }

    fn read(&self, name: &str) -> String {
        std::fs::read_to_string(self.dir.join(name)).unwrap_or_default()
    }

    fn json(&self, name: &str) -> Option<serde_json::Value> {
        serde_json::from_str(&self.read(name)).ok()
    }
}

fn detect_in(dir: &Path, rel: Option<&str>, tasks: &mut Vec<TaskDef>) {
    let mut f = Found { dir, rel, tasks };
    detect_js(&mut f);
    detect_rust(&mut f);
    detect_go(&mut f);
    detect_php(&mut f);
    detect_wordpress(&mut f);
    detect_python(&mut f);
    detect_c(&mut f);
    detect_jvm(&mut f);
    detect_swift(&mut f);
    detect_vallic(&mut f);
    detect_generic(&mut f);
}

/// Vallic Cloud (vallic.com), when the folder has a vallic.yaml: the `vallic`
/// CLI works out the project and environment from the git remote and branch.
fn detect_vallic(f: &mut Found) {
    if !f.dir.join("vallic.yaml").is_file() && !f.dir.join("vallic.yml").is_file() {
        return;
    }
    const GROUP: &str = "Vallic Cloud";
    let vallic = match crate::languages::which("vallic") {
        Some(path) if !on_path("vallic") => crate::terminal::shell_quote(&path.to_string_lossy()),
        _ => "vallic".to_string(),
    };
    let tasks: &[(TaskKind, &str, &str)] = &[
        (TaskKind::Other, "Status", "status"),
        (TaskKind::Other, "Deploy", "deploy --wait"),
        (TaskKind::Build, "Build and Deploy", "build --deploy"),
        (TaskKind::Other, "Follow Logs", "logs --follow"),
        (TaskKind::Run, "Open in Browser", "url --open"),
        (TaskKind::Other, "SSH", "ssh"),
        (TaskKind::Other, "Database Prompt", "sql"),
        (TaskKind::Other, "Database Tunnel", "tunnel db"),
        (
            TaskKind::Other,
            "Database Dump",
            "db dump --gzip --timestamp",
        ),
        (TaskKind::Other, "Backups", "backup list"),
        (TaskKind::Other, "Activity", "activity list"),
        (TaskKind::Other, "Metrics", "metrics"),
        (TaskKind::Lint, "Validate vallic.yaml", "validate"),
    ];
    for (kind, name, args) in tasks {
        f.add_kind(GROUP, &[], *kind, *name, format!("{vallic} {args}"));
    }
    if crate::frameworks::is_drupal(f.dir) {
        f.add_kind(
            GROUP,
            &["php"],
            TaskKind::Other,
            "Drush Status",
            format!("{vallic} drush status"),
        );
        f.add_kind(
            GROUP,
            &["php"],
            TaskKind::Other,
            "Drush Clear Cache",
            format!("{vallic} drush cr"),
        );
        f.add_kind(
            GROUP,
            &["php"],
            TaskKind::Other,
            "Drush Login Link",
            format!("{vallic} drush uli"),
        );
    }
}

/// Whether `name` is found in the process's own PATH.
fn on_path(name: &str) -> bool {
    std::env::var_os("PATH")
        .is_some_and(|p| std::env::split_paths(&p).any(|dir| dir.join(name).is_file()))
}

/// The package manager a JavaScript project uses, from its lockfile.
pub fn js_package_manager(dir: &Path) -> &'static str {
    let has = |name: &str| dir.join(name).exists();
    if has("pnpm-lock.yaml") {
        "pnpm"
    } else if has("yarn.lock") {
        "yarn"
    } else if has("bun.lockb") || has("bun.lock") {
        "bun"
    } else {
        "npm"
    }
}

/// How a package manager runs a binary from `node_modules/.bin`.
pub fn js_exec(pm: &str) -> &'static str {
    match pm {
        "pnpm" => "pnpm exec",
        "yarn" => "yarn",
        "bun" => "bunx",
        _ => "npx",
    }
}

fn detect_js(f: &mut Found) {
    if !f.has("package.json") {
        return;
    }
    let pm = js_package_manager(f.dir);
    f.add_kind(
        pm,
        JS_LANGUAGES,
        TaskKind::Install,
        format!("{pm} install"),
        format!("{pm} install"),
    );
    let script_map: Vec<(String, String)> = f
        .json("package.json")
        .and_then(|json| {
            json.get("scripts")?.as_object().map(|s| {
                s.iter()
                    .map(|(k, v)| (k.clone(), v.as_str().unwrap_or_default().to_string()))
                    .collect()
            })
        })
        .unwrap_or_default();
    let scripts: Vec<String> = script_map.iter().map(|(k, _)| k.clone()).collect();
    for name in &scripts {
        let command = format!("{pm} run {name}");
        f.add(pm, JS_LANGUAGES, command.clone(), command);
    }
    // Next.js commands that no script runs.
    if crate::frameworks::is_next(f.dir) {
        let x = js_exec(pm);
        for (sub, kind) in [
            ("dev", TaskKind::Run),
            ("build", TaskKind::Build),
            ("start", TaskKind::Other),
        ] {
            if !script_map
                .iter()
                .any(|(_, v)| v.contains(&format!("next {sub}")))
            {
                f.add_kind(
                    "next.js",
                    JS_LANGUAGES,
                    kind,
                    format!("next {sub}"),
                    format!("{x} next {sub}"),
                );
            }
        }
    }
    // Tools installed in the project that no script runs yet.
    let x = js_exec(pm);
    let covered = |kind: TaskKind| scripts.iter().any(|s| TaskKind::from_name(s) == kind);
    let bin = |name: &str| f.dir.join("node_modules/.bin").join(name).exists();
    let mut extra: Vec<(TaskKind, String, String)> = Vec::new();
    if !covered(TaskKind::Lint) {
        if bin("eslint") {
            extra.push((TaskKind::Lint, "eslint".into(), format!("{x} eslint .")));
        }
        if bin("biome") {
            extra.push((
                TaskKind::Lint,
                "biome check".into(),
                format!("{x} biome check ."),
            ));
        }
        if bin("stylelint") {
            extra.push((
                TaskKind::Lint,
                "stylelint".into(),
                format!("{x} stylelint \"**/*.{{css,scss}}\""),
            ));
        }
    }
    if !covered(TaskKind::Format) && bin("prettier") {
        extra.push((
            TaskKind::Format,
            "prettier".into(),
            format!("{x} prettier --write ."),
        ));
    }
    if bin("tsc")
        && !scripts
            .iter()
            .any(|s| s.contains("typecheck") || s.contains("tsc"))
        && f.has("tsconfig.json")
    {
        extra.push((
            TaskKind::Lint,
            "tsc --noEmit".into(),
            format!("{x} tsc --noEmit"),
        ));
    }
    for (kind, name, command) in extra {
        f.add_kind(pm, JS_LANGUAGES, kind, name, command);
    }
}

fn detect_rust(f: &mut Found) {
    if !f.has("Cargo.toml") {
        return;
    }
    let langs = &["rust", "toml"];
    for (cmd, kind) in [
        ("build", TaskKind::Build),
        ("run", TaskKind::Run),
        ("test", TaskKind::Test),
        ("check", TaskKind::Lint),
        ("clippy", TaskKind::Lint),
        ("fmt", TaskKind::Format),
        ("build --release", TaskKind::Other),
    ] {
        f.add_kind(
            "cargo",
            langs,
            kind,
            format!("cargo {cmd}"),
            format!("cargo {cmd}"),
        );
    }
}

fn detect_go(f: &mut Found) {
    if !f.has("go.mod") {
        return;
    }
    let langs = &["go"];
    for (name, cmd, kind) in [
        ("go build", "go build ./...", TaskKind::Build),
        ("go run", "go run .", TaskKind::Run),
        ("go test", "go test ./...", TaskKind::Test),
        ("go vet", "go vet ./...", TaskKind::Lint),
        ("go mod tidy", "go mod tidy", TaskKind::Install),
        ("gofmt", "gofmt -l -w .", TaskKind::Format),
    ] {
        f.add_kind("go", langs, kind, name, cmd);
    }
    let config = [
        ".golangci.yml",
        ".golangci.yaml",
        ".golangci.toml",
        ".golangci.json",
    ]
    .iter()
    .any(|c| f.has(c));
    if config || crate::languages::which("golangci-lint").is_some() {
        f.add_kind(
            "go",
            langs,
            TaskKind::Lint,
            "golangci-lint",
            "golangci-lint run",
        );
    }
}

/// Where a PHP project's commands run.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PhpEnv {
    Local,
    /// In the DDEV web container, so the PHP version and database match.
    Ddev,
    /// In Laravel Sail's container.
    Sail,
}

/// Whether a Laravel project runs in Sail: it has Sail and a compose file
/// that uses it.
pub fn uses_sail(dir: &Path) -> bool {
    dir.join("vendor/bin/sail").exists()
        && [
            "docker-compose.yml",
            "docker-compose.yaml",
            "compose.yaml",
            "compose.yml",
        ]
        .iter()
        .any(|f| std::fs::read_to_string(dir.join(f)).is_ok_and(|t| t.contains("sail")))
}

/// How PHP commands are written for a project.
#[derive(Clone, Copy, Debug)]
pub struct Php {
    pub env: PhpEnv,
}

impl Php {
    pub fn for_dir(dir: &Path) -> Self {
        let env = if dir.join(".ddev").is_dir() {
            PhpEnv::Ddev
        } else if uses_sail(dir) {
            PhpEnv::Sail
        } else {
            PhpEnv::Local
        };
        Self { env }
    }

    /// A tool from `vendor/bin`, with its arguments.
    pub fn bin(&self, tool: &str) -> String {
        match self.env {
            PhpEnv::Ddev => format!("ddev exec vendor/bin/{tool}"),
            PhpEnv::Sail => format!("vendor/bin/sail bin {tool}"),
            PhpEnv::Local => format!("vendor/bin/{tool}"),
        }
    }

    pub fn composer(&self, args: &str) -> String {
        match self.env {
            PhpEnv::Ddev => format!("ddev composer {args}"),
            PhpEnv::Sail => format!("vendor/bin/sail composer {args}"),
            PhpEnv::Local => format!("composer {args}"),
        }
    }

    pub fn artisan(&self, args: &str) -> String {
        match self.env {
            PhpEnv::Ddev => format!("ddev exec php artisan {args}"),
            PhpEnv::Sail => format!("vendor/bin/sail artisan {args}"),
            PhpEnv::Local => format!("php artisan {args}"),
        }
    }

    pub fn console(&self, args: &str) -> String {
        match self.env {
            PhpEnv::Ddev => format!("ddev exec php bin/console {args}"),
            PhpEnv::Sail => format!("vendor/bin/sail php bin/console {args}"),
            PhpEnv::Local => format!("php bin/console {args}"),
        }
    }

    pub fn drush(&self, args: &str) -> String {
        match self.env {
            PhpEnv::Ddev => format!("ddev drush {args}"),
            _ => self.bin(&format!("drush {args}")),
        }
    }

    /// WP-CLI: DDEV's, the project's (`vendor/bin/wp`) or the installed `wp`.
    pub fn wp(&self, dir: &Path, args: &str) -> Option<String> {
        if self.env == PhpEnv::Ddev {
            Some(format!("ddev wp {args}"))
        } else if dir.join("vendor/bin/wp").exists() {
            Some(self.bin(&format!("wp {args}")))
        } else {
            crate::languages::which("wp").map(|_| format!("wp {args}"))
        }
    }
}

/// Drupal's web root inside a Composer project, if this is one.
pub fn drupal_web_root(dir: &Path) -> Option<&'static str> {
    ["web", "docroot", "html"]
        .into_iter()
        .find(|w| dir.join(w).join("core/lib/Drupal.php").exists())
}

fn detect_php(f: &mut Found) {
    if !f.has("composer.json") {
        return;
    }
    let langs = &["php"];
    let php = Php::for_dir(f.dir);
    for (cmd, kind) in [
        ("install", TaskKind::Install),
        ("update", TaskKind::Other),
        ("dump-autoload", TaskKind::Other),
    ] {
        f.add_kind(
            "composer",
            langs,
            kind,
            format!("composer {cmd}"),
            php.composer(cmd),
        );
    }
    let scripts: Vec<String> = f
        .json("composer.json")
        .and_then(|json| {
            json.get("scripts")?
                .as_object()
                .map(|s| s.keys().cloned().collect())
        })
        .unwrap_or_default();
    for name in scripts
        .iter()
        .filter(|k| !k.starts_with("pre-") && !k.starts_with("post-"))
    {
        f.add(
            "composer",
            langs,
            format!("composer {name}"),
            php.composer(&format!("run-script {name}")),
        );
    }

    let drupal = drupal_web_root(f.dir);
    let has_bin = |name: &str| f.dir.join("vendor/bin").join(name).exists();
    if has_bin("pest") {
        f.add_kind("php", langs, TaskKind::Test, "pest", php.bin("pest"));
    } else if has_bin("phpunit") || f.has("phpunit.xml") || f.has("phpunit.xml.dist") {
        match drupal {
            // Drupal's own tests run from core's config; only the custom code's.
            Some(web) if !f.has("phpunit.xml") && !f.has("phpunit.xml.dist") => {
                if f.has(&format!("{web}/modules/custom")) {
                    let cmd = php.bin(&format!("phpunit -c {web}/core {web}/modules/custom"));
                    f.add_kind(
                        "php",
                        langs,
                        TaskKind::Test,
                        "phpunit (custom modules)",
                        cmd,
                    );
                }
            }
            _ => f.add_kind("php", langs, TaskKind::Test, "phpunit", php.bin("phpunit")),
        }
    }
    if has_bin("phpstan") {
        f.add_kind(
            "php",
            langs,
            TaskKind::Lint,
            "phpstan",
            php.bin("phpstan analyse"),
        );
    }
    if has_bin("psalm") {
        f.add_kind("php", langs, TaskKind::Lint, "psalm", php.bin("psalm"));
    }
    if has_bin("php-cs-fixer") {
        f.add_kind(
            "php",
            langs,
            TaskKind::Lint,
            "php-cs-fixer (check)",
            php.bin("php-cs-fixer fix --dry-run --diff"),
        );
        f.add_kind(
            "php",
            langs,
            TaskKind::Format,
            "php-cs-fixer fix",
            php.bin("php-cs-fixer fix"),
        );
    }
    if has_bin("rector") {
        f.add_kind(
            "php",
            langs,
            TaskKind::Lint,
            "rector (dry run)",
            php.bin("rector process --dry-run"),
        );
        f.add_kind(
            "php",
            langs,
            TaskKind::Other,
            "rector process",
            php.bin("rector process"),
        );
    }
    if has_bin("phpcs") {
        let configured = [
            "phpcs.xml",
            "phpcs.xml.dist",
            ".phpcs.xml",
            ".phpcs.xml.dist",
        ]
        .iter()
        .any(|c| f.has(c));
        let coder = f.has("vendor/drupal/coder");
        let targets: Vec<String> = match drupal {
            Some(web) => ["modules/custom", "themes/custom", "profiles/custom"]
                .iter()
                .map(|d| format!("{web}/{d}"))
                .filter(|d| f.has(d))
                .collect(),
            None => Vec::new(),
        };
        if configured {
            f.add_kind("php", langs, TaskKind::Lint, "phpcs", php.bin("phpcs"));
            if has_bin("phpcbf") {
                f.add_kind("php", langs, TaskKind::Format, "phpcbf", php.bin("phpcbf"));
            }
        } else if coder && !targets.is_empty() {
            let args = format!(
                "--standard=Drupal,DrupalPractice --extensions=php,module,inc,install,test,profile,theme,info,yml {}",
                targets.join(" ")
            );
            f.add_kind(
                "drupal",
                langs,
                TaskKind::Lint,
                "phpcs (Drupal standard)",
                php.bin(&format!("phpcs {args}")),
            );
            if has_bin("phpcbf") {
                f.add_kind(
                    "drupal",
                    langs,
                    TaskKind::Format,
                    "phpcbf (Drupal standard)",
                    php.bin(&format!("phpcbf {args}")),
                );
            }
        }
    }

    // Drupal: drush, run in DDEV when the project has it.
    if has_bin("drush") {
        for (name, args, kind) in [
            ("drush cr", "cr", TaskKind::Other),
            ("drush updb", "updb", TaskKind::Other),
            ("drush cim", "cim", TaskKind::Other),
            ("drush cex", "cex", TaskKind::Other),
            ("drush deploy", "deploy", TaskKind::Other),
            ("drush uli", "uli", TaskKind::Other),
            ("drush status", "status", TaskKind::Other),
            ("drush watchdog", "watchdog:show", TaskKind::Other),
        ] {
            f.add_kind("drupal", langs, kind, name, php.drush(args));
        }
    }

    // Laravel, in Sail or DDEV when the project uses them.
    if f.has("artisan") {
        if php.env == PhpEnv::Sail {
            f.add_kind(
                "laravel",
                langs,
                TaskKind::Run,
                "sail up",
                "vendor/bin/sail up -d",
            );
            f.add_kind(
                "laravel",
                langs,
                TaskKind::Other,
                "sail stop",
                "vendor/bin/sail stop",
            );
        } else if php.env == PhpEnv::Local {
            f.add_kind(
                "laravel",
                langs,
                TaskKind::Run,
                "artisan serve",
                php.artisan("serve"),
            );
        }
        for (name, args, kind) in [
            ("artisan test", "test", TaskKind::Test),
            ("artisan migrate", "migrate", TaskKind::Other),
            ("artisan migrate:status", "migrate:status", TaskKind::Other),
            (
                "artisan migrate:fresh --seed",
                "migrate:fresh --seed",
                TaskKind::Other,
            ),
            ("artisan db:seed", "db:seed", TaskKind::Other),
            ("artisan tinker", "tinker", TaskKind::Other),
            ("artisan route:list", "route:list", TaskKind::Other),
            ("artisan queue:work", "queue:work", TaskKind::Other),
            ("artisan schedule:work", "schedule:work", TaskKind::Other),
            ("artisan optimize:clear", "optimize:clear", TaskKind::Other),
            ("artisan about", "about", TaskKind::Other),
        ] {
            f.add_kind("laravel", langs, kind, name, php.artisan(args));
        }
        if f.has("vendor/laravel/pail") {
            f.add_kind(
                "laravel",
                langs,
                TaskKind::Other,
                "artisan pail",
                php.artisan("pail"),
            );
        }
        if f.has("vendor/laravel/horizon") {
            f.add_kind(
                "laravel",
                langs,
                TaskKind::Other,
                "artisan horizon",
                php.artisan("horizon"),
            );
        }
        if has_bin("pint") {
            f.add_kind("laravel", langs, TaskKind::Format, "pint", php.bin("pint"));
            f.add_kind(
                "laravel",
                langs,
                TaskKind::Lint,
                "pint --test",
                php.bin("pint --test"),
            );
        }
    }

    // Symfony
    if crate::frameworks::is_symfony(f.dir) {
        for (name, args, kind) in [
            ("console cache:clear", "cache:clear", TaskKind::Other),
            ("console debug:router", "debug:router", TaskKind::Other),
            (
                "console debug:container",
                "debug:container",
                TaskKind::Other,
            ),
            ("console lint:container", "lint:container", TaskKind::Lint),
            (
                "console lint:yaml config",
                "lint:yaml config",
                TaskKind::Lint,
            ),
        ] {
            f.add_kind("symfony", langs, kind, name, php.console(args));
        }
        if f.has("templates") && f.has("vendor/symfony/twig-bundle") {
            f.add_kind(
                "symfony",
                langs,
                TaskKind::Lint,
                "console lint:twig templates",
                php.console("lint:twig templates"),
            );
        }
        if f.has("vendor/doctrine/doctrine-migrations-bundle") {
            f.add_kind(
                "symfony",
                langs,
                TaskKind::Other,
                "console doctrine:migrations:migrate",
                php.console("doctrine:migrations:migrate"),
            );
            f.add_kind(
                "symfony",
                langs,
                TaskKind::Other,
                "console doctrine:migrations:status",
                php.console("doctrine:migrations:status"),
            );
            if f.has("vendor/symfony/maker-bundle") {
                f.add_kind(
                    "symfony",
                    langs,
                    TaskKind::Other,
                    "console make:migration",
                    php.console("make:migration"),
                );
            }
        }
        if f.read("config/packages/messenger.yaml").contains("async") {
            f.add_kind(
                "symfony",
                langs,
                TaskKind::Other,
                "console messenger:consume async",
                php.console("messenger:consume async -vv"),
            );
        }
        if php.env == PhpEnv::Local {
            if crate::languages::which("symfony").is_some() {
                f.add_kind(
                    "symfony",
                    langs,
                    TaskKind::Run,
                    "symfony serve",
                    "symfony serve",
                );
                f.add_kind(
                    "symfony",
                    langs,
                    TaskKind::Other,
                    "symfony server:stop",
                    "symfony server:stop",
                );
                f.add_kind(
                    "symfony",
                    langs,
                    TaskKind::Lint,
                    "symfony check:security",
                    "symfony check:security",
                );
            } else if f.has("public/index.php") {
                f.add_kind(
                    "symfony",
                    langs,
                    TaskKind::Run,
                    "php -S (public)",
                    "php -S localhost:8000 -t public",
                );
            }
        }
    }
}

/// WordPress: WP-CLI (through DDEV, the project's or the installed one),
/// wp-env, and the WordPress coding standards for a theme or plugin.
fn detect_wordpress(f: &mut Found) {
    use crate::frameworks as fw;
    if !fw::is_wordpress(f.dir) {
        return;
    }
    let langs = &["php"];
    let php = Php::for_dir(f.dir);
    let package = f.read("package.json");
    let wp_env = f.has(".wp-env.json") || package.contains("\"@wordpress/env\"");
    let x = js_exec(js_package_manager(f.dir));
    if wp_env {
        f.add_kind(
            "wordpress",
            langs,
            TaskKind::Run,
            "wp-env start",
            format!("{x} wp-env start"),
        );
        f.add_kind(
            "wordpress",
            langs,
            TaskKind::Other,
            "wp-env stop",
            format!("{x} wp-env stop"),
        );
    }
    let wp = |args: &str| -> Option<String> {
        php.wp(f.dir, args)
            .or_else(|| wp_env.then(|| format!("{x} wp-env run cli wp {args}")))
    };
    let mut found: Vec<(TaskKind, String, String)> = Vec::new();
    for (args, kind) in [
        ("cache flush", TaskKind::Other),
        ("rewrite flush", TaskKind::Other),
        ("cron event run --due-now", TaskKind::Other),
        ("core update-db", TaskKind::Other),
        ("plugin list", TaskKind::Other),
        ("theme list", TaskKind::Other),
        ("db export", TaskKind::Other),
        ("core verify-checksums", TaskKind::Lint),
        ("shell", TaskKind::Other),
    ] {
        if let Some(command) = wp(args) {
            found.push((kind, format!("wp {args}"), command));
        }
    }
    // The PHP server, for a plain WordPress folder outside DDEV and wp-env.
    if php.env == PhpEnv::Local
        && !wp_env
        && fw::wordpress_root(f.dir).as_deref() == Some(f.dir)
        && let Some(command) = wp("server")
    {
        found.push((TaskKind::Run, "wp server".into(), command));
    }
    let has_bin = |name: &str| f.dir.join("vendor/bin").join(name).exists();
    let configured = [
        "phpcs.xml",
        "phpcs.xml.dist",
        ".phpcs.xml",
        ".phpcs.xml.dist",
    ]
    .iter()
    .any(|c| f.has(c));
    if !configured
        && f.has("vendor/wp-coding-standards/wpcs")
        && fw::wordpress_extension(f.dir).is_some()
        && has_bin("phpcs")
    {
        let args = "--standard=WordPress --extensions=php --ignore=vendor/*,node_modules/* .";
        found.push((
            TaskKind::Lint,
            "phpcs (WordPress standard)".into(),
            php.bin(&format!("phpcs {args}")),
        ));
        if has_bin("phpcbf") {
            found.push((
                TaskKind::Format,
                "phpcbf (WordPress standard)".into(),
                php.bin(&format!("phpcbf {args}")),
            ));
        }
    }
    for (kind, name, command) in found {
        f.add_kind("wordpress", langs, kind, name, command);
    }
}

/// How Python commands run here: through uv or Poetry, from `.venv`, or plain.
pub fn python_runner(dir: &Path) -> &'static str {
    if dir.join("uv.lock").exists() {
        "uv run "
    } else if dir.join("poetry.lock").exists() {
        "poetry run "
    } else if dir.join(".venv/bin/python").exists() {
        ".venv/bin/"
    } else {
        ""
    }
}

/// The Python project's dependency and tool configuration, lower case.
pub fn python_config(dir: &Path) -> String {
    let mut text = String::new();
    for name in [
        "pyproject.toml",
        "setup.cfg",
        "setup.py",
        "Pipfile",
        "tox.ini",
        "pytest.ini",
    ] {
        text.push_str(&std::fs::read_to_string(dir.join(name)).unwrap_or_default());
    }
    if let Ok(entries) = std::fs::read_dir(dir) {
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().to_string();
            if name.starts_with("requirements") && name.ends_with(".txt") {
                text.push_str(&std::fs::read_to_string(entry.path()).unwrap_or_default());
            }
        }
    }
    text.to_ascii_lowercase()
}

pub fn uses_pytest(dir: &Path) -> bool {
    dir.join("pytest.ini").exists()
        || dir.join("conftest.py").exists()
        || python_config(dir).contains("pytest")
}

fn detect_python(f: &mut Found) {
    if !(f.has("pyproject.toml")
        || f.has("requirements.txt")
        || f.has("setup.py")
        || f.has("manage.py"))
    {
        return;
    }
    let langs = &["python"];
    let run = python_runner(f.dir);
    let config = python_config(f.dir);
    // A plain venv runs modules through its python; uv and Poetry run tools.
    let tool = |name: &str| match run {
        "" => format!("python3 -m {name}"),
        ".venv/bin/" => format!(".venv/bin/python -m {name}"),
        _ => format!("{run}{name}"),
    };
    let python = match run {
        "" => "python3".to_string(),
        ".venv/bin/" => ".venv/bin/python".to_string(),
        _ => format!("{run}python"),
    };
    match run {
        "uv run " => f.add_kind("python", langs, TaskKind::Install, "uv sync", "uv sync"),
        "poetry run " => f.add_kind(
            "python",
            langs,
            TaskKind::Install,
            "poetry install",
            "poetry install",
        ),
        _ => {
            if !f.has(".venv") {
                f.add_kind(
                    "python",
                    langs,
                    TaskKind::Install,
                    "create .venv",
                    "python3 -m venv .venv",
                );
            }
            if f.has("requirements.txt") {
                f.add_kind(
                    "python",
                    langs,
                    TaskKind::Install,
                    "pip install -r requirements.txt",
                    tool("pip install -r requirements.txt"),
                );
            }
            if f.has("pyproject.toml") {
                f.add_kind(
                    "python",
                    langs,
                    TaskKind::Install,
                    "pip install -e .",
                    tool("pip install -e ."),
                );
            }
        }
    }
    let django = f.has("manage.py");
    if uses_pytest(f.dir) || (!django && f.has("tests")) {
        f.add_kind("python", langs, TaskKind::Test, "pytest", tool("pytest"));
    }
    if config.contains("ruff") || f.has("ruff.toml") || f.has(".ruff.toml") {
        f.add_kind(
            "python",
            langs,
            TaskKind::Lint,
            "ruff check",
            tool("ruff check ."),
        );
        f.add_kind(
            "python",
            langs,
            TaskKind::Format,
            "ruff format",
            tool("ruff format ."),
        );
    }
    if config.contains("black") {
        f.add_kind("python", langs, TaskKind::Format, "black", tool("black ."));
    }
    if config.contains("mypy") {
        f.add_kind("python", langs, TaskKind::Lint, "mypy", tool("mypy ."));
    }
    if django {
        for (name, args, kind) in [
            ("runserver", "runserver", TaskKind::Run),
            ("migrate", "migrate", TaskKind::Other),
            ("makemigrations", "makemigrations", TaskKind::Other),
            ("manage.py test", "test", TaskKind::Test),
            ("manage.py shell", "shell", TaskKind::Other),
        ] {
            f.add_kind(
                "django",
                langs,
                kind,
                name,
                format!("{python} manage.py {args}"),
            );
        }
    }
}

fn detect_c(f: &mut Found) {
    let langs = &["c", "cpp"];
    if f.has("CMakeLists.txt") {
        f.add_kind(
            "cmake",
            langs,
            TaskKind::Other,
            "cmake configure",
            "cmake -B build -DCMAKE_EXPORT_COMPILE_COMMANDS=ON",
        );
        f.add_kind(
            "cmake",
            langs,
            TaskKind::Build,
            "cmake build",
            "cmake --build build -j",
        );
        if f.read("CMakeLists.txt").contains("enable_testing") {
            f.add_kind(
                "cmake",
                langs,
                TaskKind::Test,
                "ctest",
                "ctest --test-dir build --output-on-failure",
            );
        }
    }
    if f.has("meson.build") {
        f.add_kind(
            "meson",
            langs,
            TaskKind::Other,
            "meson setup",
            "meson setup builddir",
        );
        f.add_kind(
            "meson",
            langs,
            TaskKind::Build,
            "meson compile",
            "meson compile -C builddir",
        );
        f.add_kind(
            "meson",
            langs,
            TaskKind::Test,
            "meson test",
            "meson test -C builddir",
        );
    }
}

pub fn is_gradle_project(dir: &Path) -> bool {
    [
        "settings.gradle",
        "settings.gradle.kts",
        "build.gradle",
        "build.gradle.kts",
    ]
    .iter()
    .any(|n| dir.join(n).exists())
}

/// `./gradlew` when the project has the wrapper, else `gradle`; Maven alike.
pub fn gradle_cmd(dir: &Path) -> &'static str {
    if dir.join("gradlew").exists() {
        "./gradlew"
    } else {
        "gradle"
    }
}

pub fn maven_cmd(dir: &Path) -> &'static str {
    if dir.join("mvnw").exists() {
        "./mvnw"
    } else {
        "mvn"
    }
}

fn detect_jvm(f: &mut Found) {
    let langs = &["java", "kotlin"];
    if is_gradle_project(f.dir) {
        let g = gradle_cmd(f.dir);
        let build = [f.read("build.gradle"), f.read("build.gradle.kts")].concat();
        let mut add = |name: &str, kind: TaskKind| {
            f.add_kind(
                "gradle",
                langs,
                kind,
                format!("gradle {name}"),
                format!("{g} {name}"),
            );
        };
        add("assemble", TaskKind::Build);
        add("build", TaskKind::Other);
        add("test", TaskKind::Test);
        if build.contains("org.springframework.boot") {
            add("bootRun", TaskKind::Run);
        } else if build.contains("application") {
            add("run", TaskKind::Run);
        }
        add("check", TaskKind::Lint);
        add("clean", TaskKind::Other);
        add("dependencies", TaskKind::Other);
    }
    if f.has("pom.xml") {
        let m = maven_cmd(f.dir);
        let pom = f.read("pom.xml");
        let mut add = |name: &str, args: &str, kind: TaskKind| {
            f.add_kind(
                "maven",
                langs,
                kind,
                format!("mvn {name}"),
                format!("{m} {args}"),
            );
        };
        add("compile", "compile", TaskKind::Build);
        add("test", "test", TaskKind::Test);
        add("package", "package", TaskKind::Other);
        add("install", "install", TaskKind::Other);
        add("clean", "clean", TaskKind::Other);
        add(
            "dependency:resolve",
            "dependency:resolve",
            TaskKind::Install,
        );
        if pom.contains("spring-boot-maven-plugin") {
            add("spring-boot:run", "spring-boot:run", TaskKind::Run);
        } else if pom.contains("exec-maven-plugin") {
            add("exec:java", "compile exec:java", TaskKind::Run);
        }
    }
}

fn detect_swift(f: &mut Found) {
    if !f.has("Package.swift") {
        return;
    }
    for (name, kind) in [
        ("build", TaskKind::Build),
        ("run", TaskKind::Run),
        ("test", TaskKind::Test),
        ("package resolve", TaskKind::Install),
        ("package update", TaskKind::Other),
        ("build -c release", TaskKind::Other),
    ] {
        f.add_kind(
            "swift",
            &["swift"],
            kind,
            format!("swift {name}"),
            format!("swift {name}"),
        );
    }
}

fn detect_generic(f: &mut Found) {
    for makefile in ["Makefile", "makefile", "GNUmakefile"] {
        let text = f.read(makefile);
        if !text.is_empty() {
            for target in make_targets(&text) {
                f.add(
                    "make",
                    &[],
                    format!("make {target}"),
                    format!("make {target}"),
                );
            }
            break;
        }
    }
    let justfile = [f.read("justfile"), f.read("Justfile")].concat();
    for recipe in just_recipes(&justfile) {
        f.add(
            "just",
            &[],
            format!("just {recipe}"),
            format!("just {recipe}"),
        );
    }
    if [".sqlfluff", "setup.cfg", "tox.ini", "pyproject.toml"]
        .iter()
        .any(|c| {
            f.read(c).contains("[sqlfluff")
                || f.read(c).contains("[tool.sqlfluff")
                || (*c == ".sqlfluff" && f.has(c))
        })
    {
        f.add_kind(
            "sql",
            &["sql"],
            TaskKind::Lint,
            "sqlfluff lint",
            "sqlfluff lint",
        );
        f.add_kind(
            "sql",
            &["sql"],
            TaskKind::Format,
            "sqlfluff fix",
            "sqlfluff fix",
        );
    }
    let markdownlint = [
        ".markdownlint.json",
        ".markdownlint.jsonc",
        ".markdownlint.yaml",
        ".markdownlint.yml",
        ".markdownlint-cli2.jsonc",
        ".markdownlint-cli2.yaml",
    ]
    .iter()
    .any(|c| f.has(c));
    if markdownlint {
        let cmd = if f.has("node_modules/.bin/markdownlint-cli2") {
            format!(
                "{} markdownlint-cli2 \"**/*.md\" \"#node_modules\"",
                js_exec(js_package_manager(f.dir))
            )
        } else {
            "markdownlint-cli2 \"**/*.md\" \"#node_modules\"".to_string()
        };
        f.add_kind(
            "markdown",
            &["markdown"],
            TaskKind::Lint,
            "markdownlint",
            cmd,
        );
    }
    if [
        "compose.yaml",
        "compose.yml",
        "docker-compose.yml",
        "docker-compose.yaml",
    ]
    .iter()
    .any(|c| f.has(c))
    {
        for (name, cmd) in [
            ("compose up", "docker compose up -d"),
            ("compose down", "docker compose down"),
            ("compose logs", "docker compose logs -f --tail=200"),
            ("compose ps", "docker compose ps"),
        ] {
            f.add_kind("docker", &[], TaskKind::Other, name, cmd);
        }
    }
    if f.has(".ddev") {
        for cmd in ["start", "stop", "restart", "describe", "launch", "ssh"] {
            f.add_kind(
                "ddev",
                &[],
                TaskKind::Other,
                format!("ddev {cmd}"),
                format!("ddev {cmd}"),
            );
        }
    }
}

/// Explicit targets of a Makefile, in order, without special or pattern ones.
pub fn make_targets(text: &str) -> Vec<String> {
    let mut targets = Vec::new();
    for line in text.lines() {
        if line.starts_with(['\t', ' ', '#', '.']) {
            continue;
        }
        let Some((head, rest)) = line.split_once(':') else {
            continue;
        };
        if rest.starts_with('=') || head.contains('=') || head.contains('%') || head.contains('$') {
            continue;
        }
        for target in head.split_whitespace() {
            if !targets.iter().any(|t| t == target) {
                targets.push(target.to_string());
            }
        }
    }
    targets.truncate(40);
    targets
}

fn just_recipes(text: &str) -> Vec<String> {
    let mut recipes = Vec::new();
    for line in text.lines() {
        if line.starts_with([' ', '\t', '#', '[', '@'])
            || line.starts_with("set ")
            || line.starts_with("alias ")
        {
            continue;
        }
        if let Some((head, rest)) = line.split_once(':') {
            if rest.starts_with('=') {
                continue;
            }
            if let Some(name) = head.split_whitespace().next() {
                recipes.push(name.to_string());
            }
        }
    }
    recipes.truncate(40);
    recipes
}

/// "Run current file" for a language, with variables filled in.
pub fn run_file_command(language: &LanguageDef, file: &Path, root: &Path) -> Option<String> {
    if let Some(url) = next_page_url(file, root) {
        return Some(format!("{} '{url}'", crate::platform::open_command()));
    }
    let template = language.run_file.as_deref()?;
    Some(expand(template, file, root, None))
}

/// For a page or route handler of a Next.js app, the URL `next dev` serves
/// it at.
pub fn next_page_url(file: &Path, root: &Path) -> Option<String> {
    let mut dir = file.parent();
    while let Some(d) = dir {
        if crate::frameworks::is_next(d) {
            let route = crate::frameworks::next_route(d, file)?;
            return Some(format!(
                "http://localhost:{}{route}",
                crate::frameworks::next_dev_port(d)
            ));
        }
        if d == root {
            break;
        }
        dir = d.parent();
    }
    None
}

/// Replaces `${file}`, `${dir}`, `${stem}`, `${root}`, `${line}`, quoting paths.
pub fn expand(template: &str, file: &Path, root: &Path, line: Option<u32>) -> String {
    use crate::terminal::shell_quote;
    let dir = file.parent().unwrap_or(root);
    let stem = file
        .file_stem()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_default();
    let rel = file.strip_prefix(root).unwrap_or(file);
    template
        .replace("${file}", &shell_quote(&file.to_string_lossy()))
        .replace("${relfile}", &shell_quote(&rel.to_string_lossy()))
        .replace("${dir}", &shell_quote(&dir.to_string_lossy()))
        .replace("${stem}", &shell_quote(&stem))
        .replace("${root}", &shell_quote(&root.to_string_lossy()))
        .replace(
            "${line}",
            &line.map(|l| (l + 1).to_string()).unwrap_or_default(),
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn makefile_targets() {
        let text = ".PHONY: build test\nCC := gcc\nbuild: main.o\n\tgcc -o app\ntest build2: build\n%.o: %.c\n\t$(CC)\nX = 1\n";
        assert_eq!(make_targets(text), vec!["build", "test", "build2"]);
    }

    #[test]
    fn justfile_recipes() {
        let text = "set shell := [\"bash\"]\nbuild target='x':\n  echo\n# c\ntest: build\n  echo\n";
        assert_eq!(just_recipes(text), vec!["build", "test"]);
    }

    #[test]
    fn tasks_file() {
        let tasks = parse_tasks_file(
            "[[task]]\nname = \"serve\"\ncommand = \"php -S localhost:8000\"\ncwd = \"web\"\n",
        )
        .unwrap();
        assert_eq!(tasks[0].name, "serve");
        assert_eq!(tasks[0].cwd.as_deref(), Some("web"));
        assert_eq!(tasks[0].group, "project");
    }

    #[test]
    fn expands_variables() {
        let cmd = expand(
            "go run ${file} # ${stem} ${line}",
            Path::new("/p/a b.go"),
            Path::new("/p"),
            Some(4),
        );
        assert_eq!(cmd, "go run '/p/a b.go' # 'a b' 5");
    }

    #[test]
    fn kinds_from_names() {
        assert_eq!(TaskKind::from_name("pnpm run build"), TaskKind::Build);
        assert_eq!(TaskKind::from_name("npm run dev"), TaskKind::Run);
        assert_eq!(TaskKind::from_name("pnpm run test:unit"), TaskKind::Test);
        assert_eq!(TaskKind::from_name("make check"), TaskKind::Test);
        assert_eq!(TaskKind::from_name("npm run check"), TaskKind::Lint);
        assert_eq!(TaskKind::from_name("just fmt"), TaskKind::Format);
        assert_eq!(TaskKind::from_name("drush cr"), TaskKind::Other);
    }

    fn fixture(name: &str, files: &[&str]) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("{}-{name}-{}", crate::APP_NAME, std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        for file in files {
            let path = dir.join(file);
            if file.ends_with('/') {
                std::fs::create_dir_all(&path).unwrap();
            } else {
                std::fs::create_dir_all(path.parent().unwrap()).unwrap();
                std::fs::write(&path, "").unwrap();
            }
        }
        dir
    }

    #[test]
    fn drupal_with_ddev_runs_in_the_container() {
        let dir = fixture(
            "drupal",
            &[
                "composer.json",
                ".ddev/",
                "vendor/bin/drush",
                "vendor/bin/phpunit",
                "vendor/bin/phpcs",
                "vendor/bin/phpcbf",
                "vendor/drupal/coder/",
                "web/core/lib/Drupal.php",
                "web/modules/custom/",
            ],
        );
        let tasks = detect(&dir);
        let cmd = |name: &str| {
            tasks
                .iter()
                .find(|t| t.name == name)
                .map(|t| t.command.clone())
        };
        assert_eq!(
            cmd("composer install").as_deref(),
            Some("ddev composer install")
        );
        assert_eq!(cmd("drush cim").as_deref(), Some("ddev drush cim"));
        assert_eq!(
            cmd("phpunit (custom modules)").as_deref(),
            Some("ddev exec vendor/bin/phpunit -c web/core web/modules/custom")
        );
        let phpcs = cmd("phpcs (Drupal standard)").unwrap();
        assert!(
            phpcs.starts_with("ddev exec vendor/bin/phpcs --standard=Drupal,DrupalPractice"),
            "{phpcs}"
        );
        assert!(phpcs.ends_with(" web/modules/custom"), "{phpcs}");
        assert!(tasks.iter().any(|t| t.name == "ddev launch"));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn framework_tasks() {
        let cmd = |tasks: &[TaskDef], name: &str| {
            tasks
                .iter()
                .find(|t| t.name == name)
                .map(|t| t.command.clone())
        };

        let bedrock = fixture(
            "bedrock",
            &["composer.json", ".ddev/", "web/wp/wp-load.php"],
        );
        let tasks = detect(&bedrock);
        assert_eq!(
            cmd(&tasks, "wp cache flush").as_deref(),
            Some("ddev wp cache flush")
        );
        assert_eq!(cmd(&tasks, "wp server"), None);

        let plugin = fixture(
            "wp-plugin",
            &[
                ".wp-env.json",
                "package.json",
                "vendor/bin/phpcs",
                "vendor/wp-coding-standards/wpcs/",
            ],
        );
        std::fs::write(
            plugin.join("plugin.php"),
            "<?php\n/*\n * Plugin Name: Shop\n */\n",
        )
        .unwrap();
        let tasks = detect(&plugin);
        assert_eq!(
            cmd(&tasks, "wp-env start").as_deref(),
            Some("npx wp-env start")
        );
        assert!(
            cmd(&tasks, "phpcs (WordPress standard)")
                .unwrap()
                .starts_with("vendor/bin/phpcs --standard=WordPress")
        );

        let sail = fixture(
            "sail",
            &[
                "composer.json",
                "artisan",
                "bootstrap/app.php",
                "vendor/bin/sail",
                "vendor/bin/pint",
            ],
        );
        std::fs::write(
            sail.join("compose.yaml"),
            "services:\n  laravel.test:\n    image: sail-8.4/app\n",
        )
        .unwrap();
        let tasks = detect(&sail);
        assert_eq!(
            cmd(&tasks, "sail up").as_deref(),
            Some("vendor/bin/sail up -d")
        );
        assert_eq!(cmd(&tasks, "artisan serve"), None);
        assert_eq!(
            cmd(&tasks, "artisan migrate").as_deref(),
            Some("vendor/bin/sail artisan migrate")
        );
        assert_eq!(
            cmd(&tasks, "pint").as_deref(),
            Some("vendor/bin/sail bin pint")
        );
        assert_eq!(
            cmd(&tasks, "composer install").as_deref(),
            Some("vendor/bin/sail composer install")
        );

        let symfony = fixture(
            "symfony",
            &[
                "composer.json",
                "bin/console",
                "symfony.lock",
                "templates/",
                "vendor/symfony/twig-bundle/",
            ],
        );
        let tasks = detect(&symfony);
        assert_eq!(
            cmd(&tasks, "console lint:twig templates").as_deref(),
            Some("php bin/console lint:twig templates")
        );

        let next = fixture(
            "next",
            &["frontend/next.config.ts", "frontend/pnpm-lock.yaml"],
        );
        std::fs::write(
            next.join("frontend/package.json"),
            r#"{"scripts":{"dev":"next dev --turbopack"}}"#,
        )
        .unwrap();
        let tasks = detect(&next);
        assert_eq!(cmd(&tasks, "next dev"), None, "the dev script covers it");
        assert_eq!(
            cmd(&tasks, "next build").as_deref(),
            Some("pnpm exec next build")
        );
        let build = tasks.iter().find(|t| t.name == "next build").unwrap();
        assert_eq!(build.cwd.as_deref(), Some("frontend"));

        for dir in [bedrock, plugin, sail, symfony, next] {
            std::fs::remove_dir_all(dir).unwrap();
        }
    }

    #[test]
    fn next_pages_open_in_the_browser() {
        let root = fixture(
            "next-open",
            &["web/app/blog/page.tsx", "web/app/blog/[slug]/page.tsx"],
        );
        std::fs::write(
            root.join("web/package.json"),
            r#"{"dependencies":{"next":"16"},"scripts":{"dev":"next dev -p 3100"}}"#,
        )
        .unwrap();
        assert_eq!(
            next_page_url(&root.join("web/app/blog/page.tsx"), &root).as_deref(),
            Some("http://localhost:3100/blog")
        );
        assert_eq!(next_page_url(&root.join("web/package.json"), &root), None);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn best_task_follows_the_active_file() {
        let root = Path::new("/p");
        let mut go =
            TaskDef::new("go (backend)", "go build", "go build ./...").in_dir(Some("backend"));
        go.languages = vec!["go".into()];
        let mut pnpm = TaskDef::new("pnpm (frontend)", "pnpm run build", "pnpm run build")
            .in_dir(Some("frontend"));
        pnpm.languages = vec!["typescript".into()];
        let make = TaskDef::new("make", "make build", "make build");
        let tasks = vec![go, pnpm, make];
        let pick = |file: &str, lang: &str| {
            best_task(
                &tasks,
                TaskKind::Build,
                root,
                Some((Path::new(file), Some(lang))),
            )
            .map(|t| t.name.as_str())
        };
        assert_eq!(
            pick("/p/frontend/src/App.tsx", "typescript"),
            Some("pnpm run build")
        );
        assert_eq!(pick("/p/backend/main.go", "go"), Some("go build"));
        assert_eq!(pick("/p/README.md", "markdown"), Some("make build"));
        assert_eq!(
            best_task(&tasks, TaskKind::Build, root, None).map(|t| t.name.as_str()),
            Some("make build")
        );
        assert!(best_task(&tasks, TaskKind::Test, root, None).is_none());
    }

    #[test]
    fn detects_cargo_and_npm() {
        let dir = std::env::temp_dir().join(format!(
            "{}-tasks-test-{}",
            crate::APP_NAME,
            std::process::id()
        ));
        std::fs::create_dir_all(dir.join("web")).unwrap();
        std::fs::write(dir.join("Cargo.toml"), "[package]\nname='x'\n").unwrap();
        std::fs::write(
            dir.join("web/package.json"),
            r#"{"scripts":{"dev":"vite"}}"#,
        )
        .unwrap();
        std::fs::write(dir.join("web/pnpm-lock.yaml"), "").unwrap();
        let tasks = detect(&dir);
        assert!(
            tasks
                .iter()
                .any(|t| t.command == "cargo build" && t.cwd.is_none())
        );
        let dev = tasks.iter().find(|t| t.command == "pnpm run dev").unwrap();
        assert_eq!(dev.cwd.as_deref(), Some("web"));
        assert_eq!(dev.group, "pnpm (web)");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn vallic_tasks_need_vallic_yaml() {
        let dir = std::env::temp_dir().join(format!("devixar-vallic-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("web/core/lib")).unwrap();
        std::fs::write(dir.join("web/core/lib/Drupal.php"), "<?php\n").unwrap();
        std::fs::write(
            dir.join("composer.json"),
            r#"{"require":{"drupal/core-recommended":"^11"}}"#,
        )
        .unwrap();
        let names = |tasks: &[TaskDef]| {
            tasks
                .iter()
                .filter(|t| t.group == "Vallic Cloud")
                .map(|t| t.name.clone())
                .collect::<Vec<_>>()
        };
        assert!(names(&detect(&dir)).is_empty());
        std::fs::write(dir.join("vallic.yaml"), "project: shop\n").unwrap();
        let tasks = detect(&dir);
        let found = names(&tasks);
        assert!(found.contains(&"Deploy".to_string()), "{found:?}");
        assert!(
            found.contains(&"Drush Clear Cache".to_string()),
            "{found:?}"
        );
        let deploy = tasks.iter().find(|t| t.name == "Deploy").unwrap();
        assert!(deploy.command.ends_with("deploy --wait"));
        let validate = tasks
            .iter()
            .find(|t| t.name == "Validate vallic.yaml")
            .unwrap();
        assert_eq!(validate.kind, TaskKind::Lint);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
