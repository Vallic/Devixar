// A release build on Windows is a GUI program: no console window behind it.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

/// The version shown in About and compared for updates: the release
/// workflow's (X.Y.Z-dev.N for dev builds), else Cargo.toml's.
pub const VERSION: &str = match option_env!("DEVIXAR_VERSION") {
    Some(version) => version,
    None => env!("CARGO_PKG_VERSION"),
};

mod about;
mod agent_sessions;
mod agents;
mod app_root;
mod assets;
mod blame_view;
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
mod extensions;
mod file_icons;
mod frameworks;
mod git;
mod git_panel;
mod grammars;
mod grid;
mod import;
mod keymap;
mod languages;
mod licenses;
mod local_history;
mod local_history_view;
mod lsp;
mod notifications;
mod outline;
mod php_imports;
mod platform;
mod project_panel;
mod projects;
mod run_context;
mod runtimes;
mod schemas;
mod scrollbar;
mod search;
mod server_download;
mod settings;
mod settings_view;
mod shortcuts;
mod signature;
mod structure_panel;
mod tasks;
mod terminal;
mod themes;
mod tree_search;
mod update;
mod web_preview;
mod welcome;
mod workspace;

use std::path::{Path, PathBuf};

use gpui_kit::component::{Theme, TitleBar};
use gpui_kit::*;

/// Binary, config and data folders, the project's `.devixar/` folder.
pub const APP_NAME: &str = "devixar";
/// Shown in the window title and title bar.
pub const APP_TITLE: &str = "Devixar";

/// The project folder for a file: the nearest folder with version control
/// or a project manifest, else the file's own folder.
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

fn project_root_for(file: &Path) -> PathBuf {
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

fn main() {
    terminal::forget_parent_terminal();
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("warn")).init();

    let arg = std::env::args_os().nth(1).map(PathBuf::from);
    match arg.as_deref().and_then(Path::to_str) {
        Some("--help" | "-h") => {
            println!("Usage: {APP_NAME} [FOLDER | FILE]");
            println!("       {APP_NAME} --version             print the version");
            println!(
                "       {APP_NAME} --install-server NAME download a language server, such as marksman"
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
            println!("{APP_TITLE} {}", env!("CARGO_PKG_VERSION"));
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
    // FILE:LINE[:COLUMN], as compilers, tests and agents print locations.
    let (arg, at) = match arg.map(split_location) {
        Some((path, at)) => (Some(path), at),
        None => (None, None),
    };
    let arg = arg.map(|p| p.canonicalize().unwrap_or(p));
    let (root, file) = match arg {
        Some(path) if path.is_file() => (Some(project_root_for(&path)), Some(path)),
        Some(path) => (Some(path), None),
        // The project list, or the last project when the settings say so.
        None if settings::Settings::load().reopen_last_project => (
            settings::Session::load()
                .recent_projects
                .into_iter()
                .find(|p| p.is_dir()),
            None,
        ),
        None => (None, None),
    };

    gpui_kit::application()
        .with_assets(assets::AppAssets)
        .run(move |cx| {
            gpui_kit::init(cx);

            let settings = settings::Settings::load();
            let extensions = extensions::Extensions::load();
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
            structure_panel::init(cx);
            licenses::init(cx);
            update::init(cx);
            terminal::init(cx);
            workspace::init(cx);
            lsp::init(cx);
            debugger::init(cx);
            for problem in keymap::apply(cx) {
                log::warn!("{problem}");
            }

            let options = WindowOptions {
                window_bounds: Some(WindowBounds::centered(None, size(px(1440.), px(900.)), cx)),
                window_min_size: Some(size(px(640.), px(400.))),
                app_id: Some(APP_NAME.into()),
                #[cfg(target_os = "linux")]
                window_decorations: Some(WindowDecorations::Client),
                ..TitleBar::window_options()
            };
            let opened = gpui_kit::open_window(options, cx, move |window, cx| {
                let settings = settings::Settings::global(cx).clone();
                themes::apply(&settings, Some(window), cx);
                // Follow the desktop's light/dark switch when the theme is "system".
                window
                    .observe_window_appearance(|window, cx| {
                        if settings::Settings::global(cx).theme == "system" {
                            Theme::sync_system_appearance(Some(window), cx);
                        }
                    })
                    .detach();
                cx.new(|cx| app_root::AppRoot::new(root.clone(), window, cx))
            });
            match opened {
                Ok((window, app)) => {
                    let workspace = app.read(cx).workspace();
                    if let (Some(file), Some(workspace)) = (file, &workspace) {
                        _ = window.update(cx, |_, window, cx| {
                            workspace.update(cx, |ws, cx| match at {
                                Some((line, column)) => ws.open_at(&file, line, column, window, cx),
                                None => ws.open_file(&file, window, cx),
                            });
                        });
                    }
                    // Development aid: run a Find Action command at startup, such
                    // as DEVIXAR_ACTION=settings, to look at a screen without input;
                    // DEVIXAR_ACTION_DELAY=ms waits first (for a language server).
                    if let (Ok(action), Some(workspace)) =
                        (std::env::var("DEVIXAR_ACTION"), workspace)
                    {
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
                }
                Err(err) => {
                    eprintln!("{APP_NAME}: could not open a window: {err:#}");
                    cx.quit();
                }
            }
            cx.on_window_closed(|cx, _| {
                if cx.windows().is_empty() {
                    cx.quit();
                }
            })
            .detach();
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
