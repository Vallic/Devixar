// A release build on Windows is a GUI program: no console window behind it.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

/// The version shown in About and compared for updates: the release
/// workflow's (X.Y.Z-dev.N for dev builds), else Cargo.toml's.
pub const VERSION: &str = match option_env!("DEVIXAR_VERSION") {
    Some(version) => version,
    None => env!("CARGO_PKG_VERSION"),
};

mod about;
mod acp;
mod agent_ide;
mod agent_panel;
mod agent_sessions;
mod agents;
mod ai_providers;
mod app_root;
mod assets;
mod blame_view;
mod builtin_agent;
mod clipboard_history;
mod code_style;
mod containers;
mod csv_view;
mod databases;
mod db;
mod debugger;
mod desktop;
mod diff_view;
mod docs;
mod editor;
mod emmet;
mod extensions;
mod file_icons;
mod fonts;
mod frameworks;
mod git;
mod git_panel;
mod git_remote;
mod grammars;
mod grid;
mod hooks;
mod import;
mod install_script;
mod instance;
mod keymap;
mod languages;
mod licenses;
mod local_history;
mod local_history_view;
mod locations_panel;
mod lsp;
mod matching;
mod mcp;
mod memory;
mod merge_view;
mod new_project;
mod notifications;
mod outline;
mod php_imports;
mod platform;
mod project_panel;
mod projects;
mod query_results;
mod run_context;
mod runtimes;
mod safe_write;
mod sandbox;
mod schemas;
mod scratch;
mod scrollbar;
mod search;
mod server_download;
mod settings;
mod settings_view;
mod setup;
mod shortcuts;
mod signature;
mod snippet;
mod sql_complete;
mod ssh_tunnel;
mod structure_panel;
mod symbols;
mod tasks;
mod terminal;
mod text_rename;
mod themes;
mod tree_search;
mod trust;
mod update;
mod web_preview;
mod welcome;
mod words;
mod workspace;

use std::path::{Path, PathBuf};

use gpui_kit::*;

/// Binary, config and data folders, the project's `.devixar/` folder.
pub const APP_NAME: &str = "devixar";
/// Shown in the window title and title bar.
pub const APP_TITLE: &str = "Devixar";

/// `src/main.rs:12:5` → the file, and line 12, column 5 counted from 0. Only
/// when the whole doesn't name a file itself.
fn split_location(path: PathBuf) -> (PathBuf, Option<(u32, u32)>) {
    if path.exists() {
        return (path, None);
    }
    let text = path.to_string_lossy().into_owned();
    let number = |s: &str| s.parse::<u32>().ok();
    let with_column = match text.rsplitn(3, ':').collect::<Vec<_>>()[..] {
        [column, line, file] => number(line)
            .zip(number(column))
            .map(|(line, column)| (file, line, column)),
        _ => None,
    };
    let location = with_column.or_else(|| match text.rsplitn(2, ':').collect::<Vec<_>>()[..] {
        [line, file] => number(line).map(|line| (file, line, 1)),
        _ => None,
    });
    match location {
        Some((file, line, column)) if line > 0 && Path::new(file).is_file() => (
            PathBuf::from(file),
            Some((line - 1, column.saturating_sub(1))),
        ),
        _ => (path, None),
    }
}

/// What a URL handed to Devixar opens: a `devixar://` link, or a file.
fn url_target(url: &str) -> Result<instance::Target, String> {
    if url.starts_with(instance::LINK_SCHEME) {
        return instance::link_target(url);
    }
    instance::file_url_path(url)
        .map(|path| instance::Target { path, at: None })
        .ok_or_else(|| format!("{url}: not a file or a {} link", instance::LINK_SCHEME))
}

fn main() {
    // The end of a task in a terminal tab: become the user's shell, in the
    // terminal's foreground (see TASK_WRAPPER).
    #[cfg(unix)]
    if std::env::args_os()
        .nth(1)
        .is_some_and(|arg| arg == terminal::FOREGROUND_ARG)
    {
        let args: Vec<_> = std::env::args_os().skip(2).collect();
        terminal::foreground_exec(&args);
    }
    // A command in a Linux sandbox, behind its network filter.
    #[cfg(unix)]
    if std::env::args_os()
        .nth(1)
        .is_some_and(|arg| arg == sandbox::NET_ARG)
    {
        let args: Vec<_> = std::env::args_os().skip(2).collect();
        if args.len() < 2 {
            eprintln!(
                "Usage: {APP_NAME} {} SOCKET PROGRAM [ARG]...",
                sandbox::NET_ARG
            );
            std::process::exit(2);
        }
        std::process::exit(sandbox::proxy::bridge(
            Path::new(&args[0]),
            &args[1],
            &args[2..],
        ));
    }
    // The terminal chat draws on stderr's terminal too: its log stays
    // quiet unless RUST_LOG asks.
    let chat = std::env::args().nth(1).as_deref() == Some(builtin_agent::CHAT_ARG);
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or(if chat {
        "off"
    } else {
        "warn"
    }))
    .init();

    let arg = std::env::args_os().nth(1).map(PathBuf::from);
    match arg.as_deref().and_then(Path::to_str) {
        Some("--help" | "-h") => {
            println!("Usage: {APP_NAME} [FOLDER | FILE[:LINE[:COLUMN]] | LINK]...");
            println!("       (opened in the running {APP_TITLE}, if one runs)");
            println!(
                "       LINK: devixar://open?file=PATH&line=N&column=N, or devixar://file/PATH:N:N"
            );
            println!("       {APP_NAME} --version             print the version");
            println!(
                "       {APP_NAME} --install-server NAME download a language server, such as marksman"
            );
            println!(
                "       {APP_NAME} {} PROVIDER       chat with it in a terminal, editing this folder",
                builtin_agent::CHAT_ARG
            );
            println!(
                "       {APP_NAME} {} PROVIDER {} ID | {}   go on with a saved conversation",
                builtin_agent::CHAT_ARG,
                builtin_agent::RESUME_ARG,
                builtin_agent::CONTINUE_ARG
            );
            if !cfg!(windows) {
                println!(
                    "       {APP_NAME} --install-script [LANGUAGE]...  print a script that installs their language servers (all without one)"
                );
            }
            println!(
                "       {APP_NAME} {} PROVIDER  run Devixar's own agent over ACP on stdin/stdout",
                builtin_agent::ARG
            );
            if cfg!(target_os = "linux") {
                println!(
                    "       {APP_NAME} --install-desktop     add {APP_TITLE} to your app launcher"
                );
                println!("       {APP_NAME} --uninstall-desktop   remove it again");
            }
            return;
        }
        Some("--version" | "-V") => {
            println!("{APP_TITLE} {VERSION}");
            return;
        }
        Some(builtin_agent::ARG) => {
            let Some(name) = std::env::args().nth(2) else {
                eprintln!("Usage: {APP_NAME} {} PROVIDER", builtin_agent::ARG);
                std::process::exit(2);
            };
            if let Err(err) = builtin_agent::run(&name) {
                eprintln!("{APP_NAME}: {err:#}");
                std::process::exit(1);
            }
            return;
        }
        Some(builtin_agent::CHAT_ARG) => {
            let name = std::env::args().nth(2).unwrap_or_default();
            if name.is_empty() {
                eprintln!("Usage: {APP_NAME} {} PROVIDER", builtin_agent::CHAT_ARG);
                std::process::exit(2);
            }
            let args: Vec<String> = std::env::args().skip(3).collect();
            let auto = args.iter().any(|a| a == "--yes" || a == "-y");
            let resume = if args
                .iter()
                .any(|a| a == builtin_agent::CONTINUE_ARG || a == "-c")
            {
                Some(builtin_agent::Resume::Latest)
            } else if let Some(at) = args.iter().position(|a| a == builtin_agent::RESUME_ARG) {
                match args.get(at + 1) {
                    Some(id) => Some(builtin_agent::Resume::Id(id.clone())),
                    None => {
                        eprintln!(
                            "Usage: {APP_NAME} {} PROVIDER {} ID",
                            builtin_agent::CHAT_ARG,
                            builtin_agent::RESUME_ARG
                        );
                        std::process::exit(2);
                    }
                }
            } else {
                None
            };
            if let Err(err) = builtin_agent::chat(&name, auto, resume) {
                eprintln!("{APP_NAME}: {err:#}");
                std::process::exit(1);
            }
            return;
        }
        Some("--install-script") => {
            let wanted: Vec<String> = std::env::args().skip(2).collect();
            let all = languages::Languages::builtin();
            match install_script::pick(all.all(), &wanted) {
                Ok(picked) => {
                    let exe = std::env::current_exe().unwrap_or_else(|_| APP_NAME.into());
                    print!("{}", install_script::script(picked, &exe));
                }
                Err(err) => {
                    eprintln!("{APP_NAME}: {err}");
                    std::process::exit(2);
                }
            }
            return;
        }
        Some("--install-server") => {
            let Some(name) = std::env::args().nth(2) else {
                eprintln!("Usage: {APP_NAME} --install-server NAME");
                std::process::exit(2);
            };
            if let Err(err) = server_download::run(&name) {
                eprintln!("{APP_NAME}: {err:#}");
                std::process::exit(1);
            }
            return;
        }
        Some(flag @ ("--install-desktop" | "--uninstall-desktop")) => {
            if !cfg!(target_os = "linux") {
                eprintln!(
                    "{APP_NAME}: {flag} is for Linux desktops; the macOS and Windows packages add {APP_TITLE} to your apps."
                );
                std::process::exit(1);
            }
            let result = if flag == "--install-desktop" {
                desktop::install()
            } else {
                desktop::uninstall()
            };
            if let Err(err) = result {
                eprintln!("{APP_NAME}: {err:#}");
                std::process::exit(1);
            }
            return;
        }
        _ => {}
    }
    // Folders and files to open; FILE:LINE[:COLUMN] as compilers, tests and
    // agents print locations.
    let mut targets = Vec::new();
    for arg in std::env::args_os().skip(1).map(PathBuf::from) {
        // A link (from a browser, or an error page), or a file:// URL from a
        // desktop's launcher (`Exec=devixar %U`).
        if let Some(url) = arg.to_str().filter(|a| a.contains("://")) {
            match url_target(url) {
                Ok(target) => targets.push(instance::Target {
                    path: dunce::canonicalize(&target.path).unwrap_or(target.path),
                    at: target.at,
                }),
                Err(err) => eprintln!("{APP_NAME}: {err}"),
            }
            continue;
        }
        if arg.to_str().is_some_and(|a| a.starts_with('-')) {
            eprintln!(
                "{APP_NAME}: unknown option {}; see {APP_NAME} --help",
                arg.display()
            );
            std::process::exit(2);
        }
        let (path, at) = split_location(arg);
        targets.push(instance::Target {
            path: dunce::canonicalize(&path).unwrap_or(path),
            at,
        });
    }
    // Devixar runs already: it opens them (or comes to the front).
    let server = match instance::claim(&targets) {
        instance::Claim::Forwarded => return,
        instance::Claim::Primary(server) => Some(server),
        instance::Claim::Alone => None,
    };
    // Before any thread starts: both change this process's environment.
    platform::load_login_environment();
    terminal::forget_parent_terminal();

    // Before anything writes settings.toml: a first start shows the setup.
    setup::check_first_run();
    // The projects that were open, when the settings say to reopen them.
    let reopen = if targets.is_empty() && settings::Settings::load().reopen_last_project {
        app_root::projects_to_reopen(&settings::Session::load())
    } else {
        Vec::new()
    };
    // Later starts of Devixar, and on macOS files opened from Finder.
    let (opened_tx, opened) = smol::channel::unbounded::<Vec<instance::Target>>();
    if let Some(server) = server {
        server.serve(opened_tx.clone());
    }
    let application = gpui_kit::application().with_assets(assets::AppAssets);
    application.on_open_urls(move |urls| {
        let targets: Vec<instance::Target> = urls
            .iter()
            .filter_map(|url| match url_target(url) {
                Ok(target) => Some(target),
                Err(err) => {
                    log::warn!("{err}");
                    None
                }
            })
            .collect();
        if !targets.is_empty() {
            let _ = opened_tx.try_send(targets);
        }
    });
    application.run(move |cx| {
        gpui_kit::init(cx);

        let settings = settings::Settings::load();
        trust::init();
        let extensions = extensions::Extensions::load(&settings.disabled_extensions);
        let mut languages = languages::Languages::builtin();
        languages.extend(extensions.languages.clone());
        for problem in languages.set_associations(&settings.file_associations) {
            log::warn!("file_associations: {problem}");
        }
        cx.set_global(settings);
        cx.set_global(languages);
        cx.set_global(extensions);

        grammars::register();
        editor::init(cx);
        grid::init(cx);
        databases::init(cx);
        project_panel::init(cx);
        tree_search::init(cx);
        search::init(cx);
        locations_panel::init(cx);
        structure_panel::init(cx);
        licenses::init(cx);
        update::init(cx);
        memory::init(cx);
        terminal::init(cx);
        workspace::init(cx);
        lsp::init(cx);
        debugger::init(cx);
        for problem in keymap::apply(cx) {
            log::warn!("{problem}");
        }
        for problem in snippet::load(cx) {
            log::warn!("{problem}");
        }

        app_root::init(cx);

        if targets.is_empty() {
            // One window per project, each a little below the one
            // before; the start screen when there is none.
            let mut projects: Vec<Option<PathBuf>> = reopen.into_iter().map(Some).collect();
            if projects.is_empty() {
                projects.push(None);
            }
            let mut bounds = app_root::next_bounds(None, cx);
            for project in projects {
                if let Err(err) = app_root::open_window(project, bounds, cx) {
                    eprintln!("{APP_NAME}: could not open a window: {err:#}");
                }
                bounds = app_root::next_bounds(Some(bounds), cx);
            }
        } else {
            app_root::open_targets(targets, cx);
            if cx.windows().is_empty() {
                app_root::open_targets(Vec::new(), cx);
            }
        }
        if cx.windows().is_empty() {
            cx.quit();
            return;
        }
        cx.spawn(async move |cx| {
            while let Ok(targets) = opened.recv().await {
                cx.update(|cx| app_root::open_targets(targets, cx));
            }
        })
        .detach();
        // Development aid: run a Find Action command at startup, such
        // as DEVIXAR_ACTION=settings, to look at a screen without input;
        // DEVIXAR_ACTION_DELAY=ms waits first (for a language server).
        if let (Ok(action), Some((window, workspace))) = (
            std::env::var("DEVIXAR_ACTION"),
            app_root::first_workspace(cx),
        ) {
            let delay = std::env::var("DEVIXAR_ACTION_DELAY")
                .ok()
                .and_then(|ms| ms.parse().ok())
                .unwrap_or(0);
            cx.spawn(async move |cx| {
                cx.background_executor()
                    .timer(std::time::Duration::from_millis(delay))
                    .await;
                _ = window.update(cx, |_, window, cx| {
                    workspace.update(cx, |ws, cx| ws.run_action(&action, window, cx));
                });
            })
            .detach();
        }
        cx.activate(true);
    });
}

#[cfg(test)]
mod tests {
    #[test]
    fn locations_name_a_file_and_a_place_in_it() {
        let file = std::env::current_dir().unwrap().join("Cargo.toml");
        let at = |text: String| super::split_location(text.into());
        assert_eq!(
            at(format!("{}:12:5", file.display())),
            (file.clone(), Some((11, 4)))
        );
        assert_eq!(
            at(format!("{}:3", file.display())),
            (file.clone(), Some((2, 0)))
        );
        assert_eq!(at(file.display().to_string()), (file.clone(), None));
        let missing = format!("{}:x:1", file.display());
        assert_eq!(at(missing.clone()), (missing.into(), None));
    }
}
