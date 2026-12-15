//! Windows: what each shows (the start screen or a project), which window
//! shows which project, opening new ones, and opening the folders and files
//! another start of Devixar hands over.

use std::cell::Cell;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::{Sizable as _, Theme, TitleBar, WindowExt as _, h_flex, v_flex};
use gpui_kit::*;

use crate::instance::Target;
use crate::settings::{Session, Settings};
use crate::setup::{Setup, SetupEvent};
use crate::welcome::{Welcome, WelcomeEvent};
use crate::workspace::{Workspace, WorkspaceEvent};

enum Screen {
    Welcome(Entity<Welcome>),
    /// The first-run setup, in place of the start screen.
    Setup(Entity<Setup>),
    Project(Entity<Workspace>),
}

pub struct AppRoot {
    screen: Screen,
    _subscription: Subscription,
}

impl AppRoot {
    /// A project, or the start screen when `project` is `None`.
    pub fn new(project: Option<PathBuf>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let entry = WindowEntry {
            window: window.window_handle(),
            app: cx.entity().downgrade(),
            root: None,
        };
        cx.default_global::<Windows>().0.push(entry);
        let (screen, subscription) = match project {
            Some(root) => Self::project(root, window, cx),
            None => Self::welcome(window, cx),
        };
        AppRoot {
            screen,
            _subscription: subscription,
        }
    }

    fn project(
        root: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> (Screen, Subscription) {
        let workspace = cx.new(|cx| Workspace::new(root, window, cx));
        let subscription = cx.subscribe_in(
            &workspace,
            window,
            |this, _, event: &WorkspaceEvent, window, cx| match event {
                // With other windows open, closing a project closes its
                // window; the last window shows the start screen instead.
                WorkspaceEvent::CloseProject if cx.windows().len() > 1 => window.remove_window(),
                WorkspaceEvent::CloseProject => {
                    this.show_welcome(window, cx);
                    crate::memory::hand_back_soon(cx);
                }
            },
        );
        (Screen::Project(workspace), subscription)
    }

    fn welcome(window: &mut Window, cx: &mut Context<Self>) -> (Screen, Subscription) {
        set_window_project(window.window_handle(), None, cx);
        if crate::setup::take_pending() {
            let setup = cx.new(|cx| Setup::new(window, cx));
            let subscription =
                cx.subscribe_in(&setup, window, |this, _, event: &SetupEvent, window, cx| {
                    match event {
                        SetupEvent::Done => this.show_welcome(window, cx),
                    }
                });
            return (Screen::Setup(setup), subscription);
        }
        let welcome = cx.new(|cx| Welcome::new(window, cx));
        let subscription = cx.subscribe_in(
            &welcome,
            window,
            |this, _, event: &WelcomeEvent, window, cx| match event {
                WelcomeEvent::Open(root) => this.open_project(root.clone(), window, cx),
                WelcomeEvent::Setup => {
                    crate::setup::request();
                    this.show_welcome(window, cx);
                }
            },
        );
        (Screen::Welcome(welcome), subscription)
    }

    pub fn open_project(&mut self, root: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        let (screen, subscription) = Self::project(root, window, cx);
        self.screen = screen;
        self._subscription = subscription;
        cx.notify();
    }

    pub fn show_welcome(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (screen, subscription) = Self::welcome(window, cx);
        self.screen = screen;
        self._subscription = subscription;
        cx.notify();
    }

    pub fn workspace(&self) -> Option<Entity<Workspace>> {
        match &self.screen {
            Screen::Project(workspace) => Some(workspace.clone()),
            Screen::Welcome(_) | Screen::Setup(_) => None,
        }
    }
}

impl Render for AppRoot {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        match &self.screen {
            Screen::Welcome(welcome) => div().size_full().child(welcome.clone()),
            Screen::Setup(setup) => div().size_full().child(setup.clone()),
            Screen::Project(workspace) => div().size_full().child(workspace.clone()),
        }
    }
}

// ------------------------------------------------------------ windows

/// Every window, oldest first: its root view and the project it shows.
#[derive(Default)]
struct Windows(Vec<WindowEntry>);

impl Global for Windows {}

#[derive(Clone)]
struct WindowEntry {
    window: AnyWindowHandle,
    app: WeakEntity<AppRoot>,
    /// `None`: the start screen.
    root: Option<PathBuf>,
}

pub fn init(cx: &mut App) {
    cx.set_global(Windows::default());
    cx.on_window_closed(|cx, id| {
        // Closing the last window quits. Its project is one to reopen, so
        // the list stays as it is (quitting closes no window one by one).
        if cx.windows().is_empty() {
            cx.quit();
            return;
        }
        let windows = &mut cx.global_mut::<Windows>().0;
        let Some(at) = windows.iter().position(|e| e.window.window_id() == id) else {
            return;
        };
        if windows.remove(at).root.is_some() {
            save_open_projects(cx);
        }
        // A whole project went with the window.
        crate::memory::hand_back_soon(cx);
    })
    .detach();
}

fn entries(cx: &App) -> Vec<WindowEntry> {
    cx.try_global::<Windows>()
        .map(|w| w.0.clone())
        .unwrap_or_default()
}

/// Records what `window` shows: a project, or the start screen (`None`).
pub fn set_window_project(window: AnyWindowHandle, root: Option<PathBuf>, cx: &mut App) {
    let windows = &mut cx.default_global::<Windows>().0;
    let Some(entry) = windows
        .iter_mut()
        .find(|e| e.window.window_id() == window.window_id())
    else {
        return;
    };
    if entry.root != root {
        entry.root = root;
        save_open_projects(cx);
    }
}

fn save_open_projects(cx: &App) {
    let roots = entries(cx).into_iter().filter_map(|e| e.root).collect();
    let mut session = Session::load();
    session.open_projects = Some(roots);
    session.save();
}

/// The window showing the project in `root`, if one does.
pub fn window_of(root: &Path, cx: &App) -> Option<AnyWindowHandle> {
    let root = dunce::canonicalize(root).unwrap_or_else(|_| root.to_path_buf());
    entries(cx)
        .into_iter()
        .find(|e| e.root.as_ref() == Some(&root))
        .map(|e| e.window)
}

/// Brings `window` to the front.
pub fn activate(window: AnyWindowHandle, cx: &mut App) {
    _ = window.update(cx, |_, window, _| window.activate_window());
}

/// The window that shows a project and its workspace, the oldest first.
pub fn first_workspace(cx: &App) -> Option<(AnyWindowHandle, Entity<Workspace>)> {
    entries(cx).into_iter().find_map(|e| {
        let workspace = e.app.upgrade()?.read(cx).workspace()?;
        Some((e.window, workspace))
    })
}

/// The workspace of every window that shows a project, the oldest first.
///
/// Not for anything a window draws. GPUI takes an entity that is read while
/// a window draws to be that window's, and from then on runs the entity's
/// `subscribe_in` and `observe_in` callbacks there: a project's dialogs and
/// notifications would open in the window that only looked at it.
pub fn workspaces(cx: &App) -> Vec<Entity<Workspace>> {
    entries(cx)
        .into_iter()
        .filter_map(|e| e.app.upgrade()?.read(cx).workspace())
        .collect()
}

/// Runs `f` on the workspace of every window that shows a project, each in
/// its own window. `current` is the window this is called from: a window is
/// lent out while it is in use, so it can't be looked up again by its handle.
pub fn update_workspaces(
    current: &mut Window,
    cx: &mut App,
    mut f: impl FnMut(&mut Workspace, &mut Window, &mut Context<Workspace>),
) {
    let here = current.window_handle().window_id();
    for entry in entries(cx) {
        let Some(workspace) = entry.app.upgrade().and_then(|app| app.read(cx).workspace()) else {
            continue;
        };
        if entry.window.window_id() == here {
            workspace.update(cx, |workspace, cx| f(workspace, current, cx));
        } else {
            _ = entry.window.update(cx, |_, window, cx| {
                workspace.update(cx, |workspace, cx| f(workspace, window, cx));
            });
        }
    }
}

/// Saves the modified files of every window, as before quitting: the names
/// of those left unsaved, which quitting would lose.
pub fn save_everything(current: &mut Window, cx: &mut App) -> Vec<String> {
    let mut unsaved = Vec::new();
    update_workspaces(current, cx, |workspace, window, cx| {
        unsaved.extend(workspace.save_all(window, cx));
    });
    unsaved
}

/// Devixar's frontmost window, else its newest.
fn front_window(cx: &App) -> Option<AnyWindowHandle> {
    let ours = entries(cx);
    cx.window_stack()
        .and_then(|stack| {
            stack
                .into_iter()
                .find(|w| ours.iter().any(|e| e.window.window_id() == w.window_id()))
        })
        .or_else(|| ours.last().map(|e| e.window))
}

/// Opens the folders and files another start of Devixar handed over (or
/// macOS, from Finder): each in the window that shows its project, else in
/// a window with the start screen, else in a new window. With nothing to
/// open, a window comes to the front.
pub fn open_targets(targets: Vec<Target>, cx: &mut App) {
    if targets.is_empty() {
        match front_window(cx) {
            Some(window) => activate(window, cx),
            None => _ = open_or_warn(None, cx),
        }
        return;
    }
    for target in targets {
        open_target(target, cx);
    }
}

fn open_or_warn(project: Option<PathBuf>, cx: &mut App) -> Option<AnyWindowHandle> {
    let near = front_window(cx).and_then(|w| w.update(cx, |_, w, _| bounds_of(w)).ok());
    match open_window(project, next_bounds(near, cx), cx) {
        Ok((window, _)) => Some(window),
        Err(err) => {
            log::warn!("could not open a window: {err:#}");
            None
        }
    }
}

fn open_target(target: Target, cx: &mut App) {
    let path = dunce::canonicalize(&target.path).unwrap_or(target.path);
    let windows = entries(cx);
    let (root, file) = if path.is_file() {
        // The window whose project holds the file (the innermost project),
        // else the file's own project.
        let holder = windows
            .iter()
            .filter_map(|e| e.root.as_ref())
            .filter(|root| path.starts_with(root))
            .max_by_key(|root| root.components().count());
        let root = match holder {
            Some(root) => root.clone(),
            None => crate::projects::project_root_for(&path),
        };
        (root, Some(path))
    } else if path.is_dir() {
        (path, None)
    } else {
        log::warn!("{}: no such file or folder", path.display());
        return;
    };
    let shown = windows.iter().find(|e| e.root.as_ref() == Some(&root));
    let start_screen = windows.iter().find(|e| e.root.is_none());
    let window = match (shown, start_screen) {
        (Some(entry), _) => entry.window,
        (None, Some(entry)) => {
            let (app, root) = (entry.app.clone(), root.clone());
            _ = entry.window.update(cx, |_, window, cx| {
                _ = app.update(cx, |app, cx| app.open_project(root, window, cx));
            });
            entry.window
        }
        (None, None) => match open_or_warn(Some(root), cx) {
            Some(window) => window,
            None => return,
        },
    };
    let workspace = entries(cx)
        .into_iter()
        .find(|e| e.window.window_id() == window.window_id())
        .and_then(|e| e.app.upgrade())
        .and_then(|app| app.read(cx).workspace());
    _ = window.update(cx, |_, window, cx| {
        if let (Some(file), Some(workspace)) = (file, workspace) {
            workspace.update(cx, |ws, cx| match target.at {
                Some((line, column)) => ws.open_at(&file, line, column, window, cx),
                None => ws.open_file(&file, window, cx),
            });
        }
        window.activate_window();
    });
}

/// The projects to open at startup when the settings say to reopen them:
/// those open when Devixar last closed, else (before it kept that list)
/// the most recent one.
pub fn projects_to_reopen(session: &Session) -> Vec<PathBuf> {
    let mut roots: Vec<PathBuf> = match &session.open_projects {
        Some(open) => open.iter().filter(|p| p.is_dir()).cloned().collect(),
        None => session
            .recent_projects
            .iter()
            .find(|p| p.is_dir())
            .cloned()
            .into_iter()
            .collect(),
    };
    let mut seen = std::collections::HashSet::new();
    roots.retain(|root| seen.insert(root.clone()));
    roots
}

/// The bounds a window opened from `window` starts from: its own, without
/// the margin its drawn shadow takes on Linux, which the new window adds
/// again (else every window would be a little larger than the last).
pub fn bounds_of(window: &Window) -> WindowBounds {
    let inset = window.client_inset().unwrap_or_default();
    let trim = |bounds: Bounds<Pixels>| Bounds {
        origin: bounds.origin,
        size: size(
            (bounds.size.width - inset * 2.).max(px(640.)),
            (bounds.size.height - inset * 2.).max(px(400.)),
        ),
    };
    match window.window_bounds() {
        WindowBounds::Windowed(bounds) => WindowBounds::Windowed(trim(bounds)),
        WindowBounds::Maximized(bounds) => WindowBounds::Maximized(trim(bounds)),
        WindowBounds::Fullscreen(bounds) => WindowBounds::Fullscreen(trim(bounds)),
    }
}

/// Where a window goes: a little below and to the right of `near` (from
/// [`bounds_of`]), maximized when that one is; centered without it.
pub fn next_bounds(near: Option<WindowBounds>, cx: &App) -> WindowBounds {
    let step = |bounds: Bounds<Pixels>| Bounds {
        origin: bounds.origin + point(px(32.), px(32.)),
        size: bounds.size,
    };
    match near {
        Some(WindowBounds::Windowed(bounds)) => WindowBounds::Windowed(step(bounds)),
        Some(WindowBounds::Maximized(bounds) | WindowBounds::Fullscreen(bounds)) => {
            WindowBounds::Maximized(step(bounds))
        }
        None => WindowBounds::centered(None, size(px(1440.), px(900.)), cx),
    }
}

/// Opens a window with a project, or with the start screen for `None`.
pub fn open_window(
    project: Option<PathBuf>,
    window_bounds: WindowBounds,
    cx: &mut App,
) -> Result<(AnyWindowHandle, Entity<AppRoot>)> {
    let options = WindowOptions {
        window_bounds: Some(window_bounds),
        window_min_size: Some(size(px(640.), px(400.))),
        app_id: Some(crate::APP_NAME.into()),
        #[cfg(target_os = "linux")]
        window_decorations: Some(WindowDecorations::Client),
        ..TitleBar::window_options()
    };
    gpui_kit::open_window(options, cx, move |window, cx| {
        let settings = Settings::global(cx).clone();
        crate::themes::apply(&settings, Some(window), cx);
        // Follow the desktop's light/dark switch when the theme is "system".
        window
            .observe_window_appearance(|window, cx| {
                if Settings::global(cx).theme == "system" {
                    Theme::sync_system_appearance(Some(window), cx);
                }
            })
            .detach();
        cx.new(|cx| AppRoot::new(project, window, cx))
    })
}

/// Where a project opened from a project's window goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OpenIn {
    Ask,
    NewWindow,
    CurrentWindow,
}

impl OpenIn {
    pub fn from_setting(value: &str) -> Self {
        match value {
            "new_window" => OpenIn::NewWindow,
            "current_window" => OpenIn::CurrentWindow,
            _ => OpenIn::Ask,
        }
    }

    fn setting(self) -> &'static str {
        match self {
            OpenIn::Ask => "ask",
            OpenIn::NewWindow => "new_window",
            OpenIn::CurrentWindow => "current_window",
        }
    }
}

/// Asks whether to open the project in `root` in a new window or in this
/// one, in place of `current`. Enter picks a new window, Escape neither.
pub fn ask_where(
    root: &Path,
    current: &str,
    on_choice: impl Fn(OpenIn, &mut Window, &mut App) + 'static,
    window: &mut Window,
    cx: &mut App,
) {
    let name = Session::load().display_name(root);
    let question =
        format!("Open “{name}” in a new window, or in this window in place of “{current}”?");
    let remember = Rc::new(Cell::new(false));
    let choose = {
        let remember = remember.clone();
        let on_choice = Rc::new(on_choice);
        Rc::new(move |choice: OpenIn, window: &mut Window, cx: &mut App| {
            if remember.get() {
                match Settings::set("open_project_in", choice.setting()) {
                    Ok(()) => cx.set_global(Settings::load()),
                    Err(err) => log::warn!("{err}"),
                }
            }
            on_choice(choice, window, cx);
        })
    };
    window.open_dialog(cx, move |dialog, _, _| {
        let button = |id: &'static str, label: &'static str, choice: OpenIn| {
            let choose = choose.clone();
            Button::new(id)
                .label(label)
                .small()
                .on_click(move |_, window, cx| {
                    window.close_dialog(cx);
                    choose(choice, window, cx);
                })
        };
        let on_enter = choose.clone();
        let flag = remember.clone();
        dialog
            .title("Open Project")
            .w(px(480.))
            .child(
                v_flex()
                    .gap_3()
                    .child(div().text_sm().child(question.clone()))
                    .child(
                        Checkbox::new("open-project-remember")
                            .label("Remember my choice (Settings → Appearance → Open projects)")
                            .checked(flag.get())
                            .small()
                            .on_click(move |checked, window, _| {
                                flag.set(*checked);
                                window.refresh();
                            }),
                    ),
            )
            .on_ok(move |_, window, cx| {
                on_enter(OpenIn::NewWindow, window, cx);
                true
            })
            .footer(
                h_flex()
                    .justify_end()
                    .gap_2()
                    .child(
                        Button::new("open-project-cancel")
                            .label("Cancel")
                            .ghost()
                            .small()
                            .on_click(|_, window, cx| window.close_dialog(cx)),
                    )
                    .child(button(
                        "open-project-this",
                        "This Window",
                        OpenIn::CurrentWindow,
                    ))
                    .child(button("open-project-new", "New Window", OpenIn::NewWindow).primary()),
            )
    });
}

#[cfg(test)]
mod tests {
    // Not `super::*`: GPUI's prelude brings its own `test` attribute.
    use super::{OpenIn, projects_to_reopen};
    use crate::settings::Session;

    #[test]
    fn reopens_the_open_projects_or_else_the_last_one() {
        let dir = std::env::temp_dir().join(format!("devixar-reopen-{}", std::process::id()));
        let (a, b, gone) = (dir.join("a"), dir.join("b"), dir.join("gone"));
        std::fs::create_dir_all(&a).unwrap();
        std::fs::create_dir_all(&b).unwrap();

        let mut session = Session {
            recent_projects: vec![gone.clone(), b.clone(), a.clone()],
            ..Default::default()
        };
        // Before Devixar kept the list: the most recent project that exists.
        assert_eq!(projects_to_reopen(&session), vec![b.clone()]);

        session.open_projects = Some(vec![a.clone(), gone, b.clone(), a.clone()]);
        assert_eq!(projects_to_reopen(&session), vec![a.clone(), b]);

        // The last window showed the start screen.
        session.open_projects = Some(Vec::new());
        assert!(projects_to_reopen(&session).is_empty());

        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn reads_where_to_open_projects() {
        assert_eq!(OpenIn::from_setting("new_window"), OpenIn::NewWindow);
        assert_eq!(
            OpenIn::from_setting("current_window"),
            OpenIn::CurrentWindow
        );
        assert_eq!(OpenIn::from_setting("ask"), OpenIn::Ask);
        assert_eq!(OpenIn::from_setting("nonsense"), OpenIn::Ask);
        for choice in [OpenIn::Ask, OpenIn::NewWindow, OpenIn::CurrentWindow] {
            assert_eq!(OpenIn::from_setting(choice.setting()), choice);
        }
    }
}
