//! New Project: a folder for a new project, with a Git repository and a
//! language's own starter (`cargo init`, `go mod init`, …) if asked, then
//! opened like any other project.

use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::rc::Rc;

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::menu::DropdownMenu as _;
use gpui_kit::component::menu::PopupMenuItem;
use gpui_kit::component::notification::Notification;
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Sizable as _, WindowExt as _, h_flex, v_flex,
};
use gpui_kit::*;

use crate::settings::Session;

/// What goes into the new folder besides a Git repository.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Starter {
    Empty,
    Cargo,
    Go,
    Npm,
    Uv,
    Composer,
}

impl Starter {
    const ALL: [Starter; 6] = [
        Starter::Empty,
        Starter::Cargo,
        Starter::Go,
        Starter::Npm,
        Starter::Uv,
        Starter::Composer,
    ];

    fn label(self) -> &'static str {
        match self {
            Starter::Empty => "Empty folder",
            Starter::Cargo => "Rust (cargo init)",
            Starter::Go => "Go module (go mod init)",
            Starter::Npm => "Node.js (npm init)",
            Starter::Uv => "Python (uv init)",
            Starter::Composer => "PHP (composer init)",
        }
    }

    fn program(self) -> Option<&'static str> {
        match self {
            Starter::Empty => None,
            Starter::Cargo => Some("cargo"),
            Starter::Go => Some("go"),
            Starter::Npm => Some("npm"),
            Starter::Uv => Some("uv"),
            Starter::Composer => Some("composer"),
        }
    }

    /// The program's arguments for a project named `name`. Cargo and uv
    /// start a Git repository of their own unless told not to.
    fn args(self, name: &str, git: bool) -> Vec<String> {
        let no_vcs = |mut args: Vec<String>| {
            if !git {
                args.extend(["--vcs".into(), "none".into()]);
            }
            args
        };
        match self {
            Starter::Empty => Vec::new(),
            Starter::Cargo => no_vcs(vec!["init".into(), "--name".into(), slug(name)]),
            Starter::Go => vec!["mod".into(), "init".into(), slug(name)],
            Starter::Npm => vec!["init".into(), "-y".into()],
            Starter::Uv => no_vcs(vec!["init".into()]),
            Starter::Composer => vec!["init".into(), "--no-interaction".into()],
        }
    }

    /// The starters whose program is installed, Empty first.
    fn installed() -> Vec<Starter> {
        Starter::ALL
            .into_iter()
            .filter(|s| {
                s.program()
                    .is_none_or(|p| crate::languages::which(p).is_some())
            })
            .collect()
    }
}

/// `My App` as `my-app`: a name Cargo and Go accept for a package.
fn slug(name: &str) -> String {
    let mut out = String::new();
    for c in name.trim().chars() {
        if c.is_ascii_alphanumeric() || c == '_' {
            out.push(c.to_ascii_lowercase());
        } else if !out.ends_with('-') {
            out.push('-');
        }
    }
    let out = out.trim_matches('-').to_string();
    if out.is_empty() {
        "project".into()
    } else {
        out
    }
}

/// `~/x` with the home folder written out.
fn expand(location: &str) -> PathBuf {
    match (location.strip_prefix("~"), dirs::home_dir()) {
        (Some(rest), Some(home)) if rest.is_empty() || rest.starts_with(['/', '\\']) => {
            home.join(rest.trim_start_matches(['/', '\\']))
        }
        _ => PathBuf::from(location),
    }
}

/// The folder a project named `name` in `location` gets, or what is wrong.
pub fn target(name: &str, location: &str) -> Result<PathBuf, String> {
    let name = name.trim();
    if name.is_empty() {
        return Err("Name the project.".into());
    }
    let forbidden: &[char] = if cfg!(windows) {
        &['/', '\\', ':', '*', '?', '"', '<', '>', '|']
    } else {
        &['/', '\\']
    };
    if name == "." || name == ".." || name.contains(forbidden) {
        return Err(format!(
            "A project's name can't be “{name}” or have {} in it.",
            forbidden
                .iter()
                .map(|c| c.to_string())
                .collect::<Vec<_>>()
                .join(" ")
        ));
    }
    let location = location.trim();
    if location.is_empty() {
        return Err("Choose the folder to put it in.".into());
    }
    let location = expand(location);
    if !location.is_absolute() {
        return Err("The location must be a full path, such as ~/Projects.".into());
    }
    if location.exists() && !location.is_dir() {
        return Err(format!(
            "{} is a file, not a folder.",
            crate::projects::tilde(&location)
        ));
    }
    let root = location.join(name);
    if root.exists() {
        let empty = std::fs::read_dir(&root).is_ok_and(|mut entries| entries.next().is_none());
        if !root.is_dir() || !empty {
            return Err(format!(
                "“{name}” already exists there: choose another name, or open it with Open…"
            ));
        }
    }
    Ok(root)
}

/// Makes the folder, then the Git repository and the starter. `Err`: the
/// folder could not be made. `Ok(Some(_))`: it was, but a step after failed.
pub fn create(root: &Path, git: bool, starter: Starter) -> Result<Option<String>, String> {
    std::fs::create_dir_all(root)
        .map_err(|err| format!("Couldn't create {}: {err}", crate::projects::tilde(root)))?;
    let name = crate::settings::folder_name(root);
    let mut steps: Vec<(&str, Vec<String>)> = Vec::new();
    if git {
        steps.push(("git", vec!["init".into()]));
    }
    if let Some(program) = starter.program() {
        steps.push((program, starter.args(&name, git)));
    }
    for (program, args) in steps {
        if let Err(err) = run(root, program, &args) {
            return Ok(Some(err));
        }
    }
    Ok(None)
}

fn run(root: &Path, program: &str, args: &[String]) -> Result<(), String> {
    let line = format!("{program} {}", args.join(" "));
    let path = crate::languages::which(program)
        .ok_or_else(|| format!("{program} isn't installed, so `{line}` didn't run."))?;
    let mut command = Command::new(path);
    command
        .args(args)
        .current_dir(root)
        .stdin(Stdio::null())
        .env("GIT_TERMINAL_PROMPT", "0");
    crate::platform::no_console_window(&mut command);
    let output = command
        .output()
        .map_err(|err| format!("`{line}` didn't start: {err}"))?;
    if output.status.success() {
        return Ok(());
    }
    let stderr = String::from_utf8_lossy(&output.stderr);
    let stdout = String::from_utf8_lossy(&output.stdout);
    let said = if stderr.trim().is_empty() {
        stdout
    } else {
        stderr
    };
    Err(format!("`{line}` failed: {}", gist(&said)))
}

/// The part of a program's output that says what went wrong: from its first
/// `error` line, else its last lines.
fn gist(output: &str) -> String {
    let lines: Vec<&str> = output.lines().filter(|l| !l.trim().is_empty()).collect();
    let error = lines.iter().position(|l| {
        let l = l.trim_start().to_ascii_lowercase();
        l.starts_with("error") || l.starts_with("fatal")
    });
    let from = error.unwrap_or(lines.len().saturating_sub(3));
    lines[from..]
        .iter()
        .take(3)
        .map(|l| l.trim())
        .collect::<Vec<_>>()
        .join("\n")
}

/// Where new projects go first: the folder of the project opened last, else
/// the home folder.
fn default_location() -> PathBuf {
    let home = dirs::home_dir().unwrap_or_default();
    Session::load()
        .projects
        .iter()
        .map(|p| crate::projects::location(&p.root))
        .find(|dir| dir.is_dir() && *dir != std::env::temp_dir())
        .unwrap_or(home)
}

/// Asks for the new project's name, folder and starter. `on_created` gets
/// the folder once it is made; it opens it.
pub fn dialog(
    on_created: impl Fn(PathBuf, &mut Window, &mut App) + 'static,
    window: &mut Window,
    cx: &mut App,
) {
    let name = cx.new(|cx| InputState::new(window, cx).placeholder("my-project"));
    let location = cx.new(|cx| {
        InputState::new(window, cx).default_value(crate::projects::tilde(&default_location()))
    });
    let starters = Rc::new(Starter::installed());
    let has_git = crate::languages::which("git").is_some();
    let starter = Rc::new(Cell::new(Starter::Empty));
    let git = Rc::new(Cell::new(has_git));
    let error: Rc<RefCell<Option<SharedString>>> = Rc::default();
    let busy = Rc::new(Cell::new(false));
    let on_created = Rc::new(on_created);

    let submit = {
        let (name, location) = (name.clone(), location.clone());
        let (starter, git, error, busy) =
            (starter.clone(), git.clone(), error.clone(), busy.clone());
        Rc::new(move |window: &mut Window, cx: &mut App| {
            if busy.get() {
                return;
            }
            let root = match target(
                name.read(cx).value().as_ref(),
                location.read(cx).value().as_ref(),
            ) {
                Ok(root) => root,
                Err(err) => {
                    *error.borrow_mut() = Some(err.into());
                    window.refresh();
                    return;
                }
            };
            busy.set(true);
            *error.borrow_mut() = None;
            window.refresh();
            let (git, starter) = (git.get() && has_git, starter.get());
            let (error, busy, on_created) = (error.clone(), busy.clone(), on_created.clone());
            window
                .spawn(cx, async move |cx| {
                    let made = {
                        let root = root.clone();
                        cx.background_spawn(async move { create(&root, git, starter) })
                            .await
                    };
                    _ = cx.update(|window, cx| {
                        busy.set(false);
                        match made {
                            Err(err) => {
                                *error.borrow_mut() = Some(err.into());
                                window.refresh();
                            }
                            Ok(failed) => {
                                // Made here, by the user: no need to ask whether to trust it.
                                if !crate::trust::is_trusted(&root)
                                    && let Err(err) = crate::trust::trust(&root)
                                {
                                    log::warn!("could not trust {}: {err}", root.display());
                                }
                                window.close_dialog(cx);
                                on_created(root.clone(), window, cx);
                                // Stays until closed: the project is there,
                                // but without what the starter would add.
                                if let Some(failed) = failed {
                                    window.push_notification(
                                        Notification::warning(format!(
                                            "The project was created, but {failed}"
                                        ))
                                        .autohide(false),
                                        cx,
                                    );
                                }
                            }
                        }
                    });
                })
                .detach();
        })
    };

    let mut subscriptions = Vec::new();
    for input in [&name, &location] {
        let error = error.clone();
        subscriptions.push(
            window.subscribe(input, cx, move |_, event: &InputEvent, window, _| {
                if let InputEvent::Change = event {
                    *error.borrow_mut() = None;
                    window.refresh();
                }
            }),
        );
    }
    let subscriptions = Rc::new(subscriptions);

    let field = name.clone();
    window.open_dialog(cx, move |dialog, _, cx| {
        let _keep = subscriptions.clone();
        let theme = cx.theme().clone();
        let label = |text: &'static str| {
            div()
                .w(px(96.))
                .flex_none()
                .text_sm()
                .text_color(theme.muted_foreground)
                .child(text)
        };
        let browse = {
            let location = location.clone();
            Button::new("new-project-browse")
                .label("Browse…")
                .small()
                .outline()
                .on_click(move |_, window, cx| {
                    let paths = cx.prompt_for_paths(PathPromptOptions {
                        files: false,
                        directories: true,
                        multiple: false,
                        prompt: Some("Choose".into()),
                    });
                    let location = location.clone();
                    window
                        .spawn(cx, async move |cx| {
                            if let Ok(Ok(Some(mut paths))) = paths.await
                                && let Some(folder) = paths.pop()
                            {
                                _ = cx.update(|window, cx| {
                                    location.update(cx, |input, cx| {
                                        input.set_value(crate::projects::tilde(&folder), window, cx)
                                    })
                                });
                            }
                        })
                        .detach();
                })
        };
        let chosen = starter.get();
        let pick = {
            let (starters, starter) = (starters.clone(), starter.clone());
            Button::new("new-project-starter")
                .label(chosen.label())
                .outline()
                .small()
                .dropdown_caret(true)
                .dropdown_menu(move |menu, _, _| {
                    starters.iter().fold(menu, |menu, &one| {
                        let starter = starter.clone();
                        menu.item(
                            PopupMenuItem::new(one.label())
                                .checked(one == chosen)
                                .on_click(move |_, window, _| {
                                    starter.set(one);
                                    window.refresh();
                                }),
                        )
                    })
                })
        };
        let flag = git.clone();
        let status: AnyElement = if let Some(err) = error.borrow().clone() {
            div()
                .text_xs()
                .text_color(theme.danger)
                .child(err)
                .into_any_element()
        } else {
            let line = match target(
                name.read(cx).value().as_ref(),
                location.read(cx).value().as_ref(),
            ) {
                Ok(root) => format!("Creates {}", crate::projects::tilde(&root)),
                Err(err) => err,
            };
            div()
                .text_xs()
                .text_color(theme.muted_foreground)
                .child(line)
                .into_any_element()
        };
        let create_button = {
            let submit = submit.clone();
            Button::new("new-project-create")
                .label(if busy.get() { "Creating…" } else { "Create" })
                .primary()
                .small()
                .disabled(busy.get())
                .on_click(move |_, window, cx| submit(window, cx))
        };
        let enter = submit.clone();
        dialog
            .title("New Project")
            .w(px(560.))
            // Enter: the dialog stays open, with what is wrong, until the
            // project is made.
            .on_ok(move |_, window, cx| {
                enter(window, cx);
                false
            })
            .child(
                v_flex()
                    .gap_3()
                    .child(
                        h_flex()
                            .gap_2()
                            .child(label("Name"))
                            .child(div().flex_1().child(Input::new(&name))),
                    )
                    .child(
                        h_flex()
                            .gap_2()
                            .child(label("Location"))
                            .child(div().flex_1().child(Input::new(&location)))
                            .child(browse),
                    )
                    .child(h_flex().gap_2().child(label("Start with")).child(pick))
                    .child(
                        h_flex().gap_2().child(label("")).child(
                            Checkbox::new("new-project-git")
                                .label(if has_git {
                                    "Create a Git repository"
                                } else {
                                    "Create a Git repository (Git isn't installed)"
                                })
                                .checked(flag.get() && has_git)
                                .disabled(!has_git)
                                .small()
                                .on_click(move |checked, window, _| {
                                    flag.set(*checked);
                                    window.refresh();
                                }),
                        ),
                    )
                    .child(
                        h_flex()
                            .gap_2()
                            .child(label(""))
                            .child(div().flex_1().min_w_0().child(status)),
                    ),
            )
            .footer(
                h_flex()
                    .justify_end()
                    .gap_2()
                    .child(
                        Button::new("new-project-cancel")
                            .label("Cancel")
                            .ghost()
                            .small()
                            .on_click(|_, window, cx| window.close_dialog(cx)),
                    )
                    .child(create_button),
            )
    });
    // After the dialog is open: it gives the focus back, on closing, to what had
    // it when it opened, which must not be its own field.
    field.update(cx, |input, cx| input.focus(window, cx));
}

#[cfg(test)]
mod tests {
    // Not `super::*`: GPUI's prelude brings its own `test` attribute.
    use super::{Starter, create, expand, gist, run, slug, target};
    use std::path::PathBuf;

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("devixar-new-{name}-{}", std::process::id()));
        _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn names_become_package_names() {
        assert_eq!(slug("My App"), "my-app");
        assert_eq!(slug("  web_shop 2 "), "web_shop-2");
        assert_eq!(slug("--x--"), "x");
        assert_eq!(slug("!!!"), "project");
        assert_eq!(
            Starter::Cargo.args("My App", false),
            ["init", "--name", "my-app", "--vcs", "none"]
        );
        assert_eq!(Starter::Cargo.args("x", true), ["init", "--name", "x"]);
        assert_eq!(Starter::Uv.args("x", false), ["init", "--vcs", "none"]);
        assert_eq!(Starter::Go.args("My App", true), ["mod", "init", "my-app"]);
    }

    #[test]
    fn the_target_folder_must_be_new_or_empty() {
        let dir = scratch("target");
        let location = dir.to_string_lossy().to_string();
        assert_eq!(target("app", &location), Ok(dir.join("app")));
        assert_eq!(target(" app ", &location), Ok(dir.join("app")));
        assert!(target("", &location).is_err());
        assert!(target("a/b", &location).is_err());
        assert!(target("..", &location).is_err());
        assert!(target("app", "").is_err());
        assert!(target("app", "relative/folder").is_err());
        // An empty folder may be used, one with something in it not.
        std::fs::create_dir(dir.join("empty")).unwrap();
        assert_eq!(target("empty", &location), Ok(dir.join("empty")));
        std::fs::create_dir(dir.join("used")).unwrap();
        std::fs::write(dir.join("used/a.txt"), "x").unwrap();
        assert!(target("used", &location).is_err());
        std::fs::write(dir.join("file"), "x").unwrap();
        assert!(target("file", &location).is_err());
        assert!(target("x", &dir.join("file").to_string_lossy()).is_err());
        if let Some(home) = dirs::home_dir() {
            assert_eq!(expand("~"), home);
            assert_eq!(expand("~/Projects"), home.join("Projects"));
            assert_eq!(expand("~x"), PathBuf::from("~x"));
        }
        _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn creates_the_folder_with_git() {
        let dir = scratch("create");
        let root = dir.join("deep").join("app");
        let git = crate::languages::which("git").is_some();
        assert_eq!(create(&root, git, Starter::Empty), Ok(None));
        assert!(root.is_dir());
        assert_eq!(root.join(".git").is_dir(), git);
        // A program that is not installed is named in the error.
        let other = dir.join("other");
        let failed = run(&other, "devixar-no-such-program", &[]);
        assert!(failed.unwrap_err().contains("isn't installed"));
        _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_failure_is_told_by_its_error_line() {
        let cargo = "    Creating binary\nerror: invalid character `3`\nIf you need\nhelp: one\nhelp: two\n";
        assert_eq!(
            gist(cargo),
            "error: invalid character `3`\nIf you need\nhelp: one"
        );
        assert_eq!(gist("a\n\nb\nc\nd\n"), "b\nc\nd");
        assert_eq!(gist(""), "");
    }
}
