//! The start screen: every project opened before, grouped by language or by
//! the folder it is in, or listed latest first, with a search box, New
//! Project…, Open… and Settings. Projects can be given a name of their own.

use std::path::{Path, PathBuf};
use std::rc::Rc;

use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::menu::DropdownMenu as _;
use gpui_kit::component::menu::PopupMenuItem;
use gpui_kit::component::{
    ActiveTheme as _, Sizable as _, TitleBar, WindowExt as _, h_flex, v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::languages::Languages;
use crate::projects;
use crate::settings::{Session, Settings};
use crate::workspace::Workspace;

type MenuAction = Rc<dyn Fn(&mut Welcome, &mut Window, &mut Context<Welcome>)>;

pub enum WelcomeEvent {
    Open(PathBuf),
    /// Show the first-run setup again.
    Setup,
}

struct Project {
    root: PathBuf,
    name: SharedString,
    path: SharedString,
    language: Option<String>,
    exists: bool,
}

/// Changed when the list of projects is written behind the start screen's
/// back (an import): start screens reload on it.
#[derive(Default)]
struct ProjectsChanged(u64);

impl Global for ProjectsChanged {}

/// Tells every start screen that the list of projects changed.
pub fn projects_changed(cx: &mut App) {
    cx.default_global::<ProjectsChanged>().0 += 1;
}

pub struct Welcome {
    projects: Vec<Project>,
    search: Entity<InputState>,
    focus_handle: FocusHandle,
    _subscriptions: Vec<Subscription>,
    _detect: Task<()>,
}

impl EventEmitter<WelcomeEvent> for Welcome {}

impl Focusable for Welcome {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Welcome {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        window.set_window_title(crate::APP_TITLE);
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("Search projects"));
        let subscriptions = vec![
            cx.observe_global::<ProjectsChanged>(|this, cx| {
                this.reload(cx);
                cx.notify();
            }),
            cx.subscribe_in(
                &search,
                window,
                |this, _, event: &InputEvent, window, cx| match event {
                    InputEvent::Change => cx.notify(),
                    InputEvent::PressEnter { .. } => {
                        if let Some(root) = this
                            .groups(cx)
                            .into_iter()
                            .flat_map(|(_, list)| list)
                            .next()
                        {
                            let root = this.projects[root].root.clone();
                            this.open(root, window, cx);
                        }
                    }
                    _ => {}
                },
            ),
        ];
        search.update(cx, |input, cx| input.focus(window, cx));
        let mut this = Welcome {
            projects: Vec::new(),
            search,
            focus_handle: cx.focus_handle(),
            _subscriptions: subscriptions,
            _detect: Task::ready(()),
        };
        this.reload(cx);
        this
    }

    fn reload(&mut self, cx: &mut Context<Self>) {
        let session = Session::load();
        self.projects = session
            .recent_projects
            .iter()
            .map(|root| Project {
                root: root.clone(),
                name: session.display_name(root).into(),
                path: projects::tilde(root).into(),
                language: session.project(root).and_then(|p| p.language.clone()),
                exists: root.is_dir(),
            })
            .collect();
        // Languages of projects not seen before, found in the background.
        let unknown: Vec<PathBuf> = self
            .projects
            .iter()
            .filter(|p| p.language.is_none() && p.exists)
            .map(|p| p.root.clone())
            .collect();
        if unknown.is_empty() {
            return;
        }
        self._detect = cx.spawn(async move |this, cx| {
            let found = cx
                .background_spawn(async move {
                    unknown
                        .into_iter()
                        .map(|root| (projects::detect_language(&root), root))
                        .collect::<Vec<_>>()
                })
                .await;
            let mut session = Session::load();
            for (language, root) in &found {
                // "" marks a project whose language could not be told, so it is not looked at again.
                let language = language.clone().unwrap_or_default();
                session.update_project(root, |p| p.language = Some(language));
            }
            session.save();
            _ = this.update(cx, |this, cx| {
                for (language, root) in found {
                    if let Some(project) = this.projects.iter_mut().find(|p| p.root == root) {
                        project.language = Some(language.unwrap_or_default());
                    }
                }
                cx.notify();
            });
        });
    }

    fn open(&mut self, root: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        if !root.is_dir() {
            window.push_notification(format!("{} no longer exists.", root.display()), cx);
            return;
        }
        // Open in another window already: bring that one forward.
        if let Some(other) = crate::app_root::window_of(&root, cx)
            && other.window_id() != window.window_handle().window_id()
        {
            crate::app_root::activate(other, cx);
            return;
        }
        cx.emit(WelcomeEvent::Open(root));
    }

    fn on_open_folder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let paths = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Open".into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            if let Ok(Ok(Some(mut paths))) = paths.await
                && let Some(root) = paths.pop()
            {
                _ = this.update_in(cx, |this, window, cx| this.open(root, window, cx));
            }
        })
        .detach();
    }

    fn forget(&mut self, root: &Path, cx: &mut Context<Self>) {
        let mut session = Session::load();
        session.forget(root);
        session.save();
        self.reload(cx);
        cx.notify();
    }

    fn language_name(id: &str, cx: &App) -> String {
        if id.is_empty() {
            return "Other".into();
        }
        Languages::global(cx)
            .get(id)
            .map(|l| l.display_name().to_string())
            .unwrap_or_else(|| id.to_string())
    }

    /// Indices into `projects` matching the search, grouped and sorted:
    /// groups by name, projects by name. Grouped by "recent", one group
    /// in the order they were last opened.
    fn groups(&self, cx: &App) -> Vec<(String, Vec<usize>)> {
        let query = self.search.read(cx).value().trim().to_lowercase();
        let grouping = Settings::global(cx).project_grouping.as_str();
        let (by_location, recent) = (grouping == "location", grouping == "recent");
        let mut groups: Vec<(String, Vec<usize>)> = Vec::new();
        for (ix, project) in self.projects.iter().enumerate() {
            if !query.is_empty()
                && !project.name.to_lowercase().contains(&query)
                && !project.path.to_lowercase().contains(&query)
            {
                continue;
            }
            let group = if recent {
                "Recent".into()
            } else if by_location {
                projects::tilde(&projects::location(&project.root))
            } else {
                match &project.language {
                    Some(id) => Self::language_name(id, cx),
                    None => "…".into(),
                }
            };
            match groups.iter_mut().find(|(g, _)| *g == group) {
                Some((_, list)) => list.push(ix),
                None => groups.push((group, vec![ix])),
            }
        }
        if recent {
            // `projects` is the session's list: latest first.
            return groups;
        }
        groups.sort_by_key(|(name, _)| (name == "Other", name.to_lowercase()));
        for (_, list) in &mut groups {
            list.sort_by_key(|&ix| self.projects[ix].name.to_lowercase());
        }
        groups
    }

    fn render_project(&self, ix: usize, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let project = &self.projects[ix];
        let root = project.root.clone();
        let (badge, color, text) = badge(project.language.as_deref().unwrap_or(""));
        let this = cx.entity().downgrade();
        h_flex()
            .id(("project", ix))
            .w_full()
            .h(px(52.))
            .px_3()
            .gap_3()
            .rounded(theme.radius_lg)
            .cursor_pointer()
            .hover(|s| s.bg(theme.list_hover))
            .when(!project.exists, |row| row.opacity(0.5))
            .on_click(cx.listener({
                let root = root.clone();
                move |this, _, window, cx| this.open(root.clone(), window, cx)
            }))
            .child(
                div()
                    .size(px(34.))
                    .flex_none()
                    .rounded(theme.radius_lg)
                    .bg(rgb(color))
                    .text_color(rgb(text))
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_sm()
                    .font_weight(FontWeight::BOLD)
                    .child(badge),
            )
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::SEMIBOLD)
                            .truncate()
                            .child(project.name.clone()),
                    )
                    .child(
                        div()
                            .text_xs()
                            .truncate()
                            .text_color(theme.muted_foreground)
                            .child(if project.exists {
                                project.path.clone()
                            } else {
                                format!("{} (missing)", project.path).into()
                            }),
                    ),
            )
            .child(
                Button::new(("project-more", ix))
                    .icon(IconName::EllipsisVertical)
                    .ghost()
                    .small()
                    .dropdown_menu(move |menu, _, _| {
                        let item = |label: &str, f: MenuAction| {
                            let this = this.clone();
                            PopupMenuItem::new(label.to_string()).on_click(move |_, window, cx| {
                                let f = f.clone();
                                _ = this.update(cx, |welcome, cx| f(welcome, window, cx));
                            })
                        };
                        let (open, rename, forget, show) =
                            (root.clone(), root.clone(), root.clone(), root.clone());
                        menu.item(item(
                            "Open",
                            Rc::new(move |w, window, cx| w.open(open.clone(), window, cx)),
                        ))
                        .item(item(
                            "Rename…",
                            Rc::new(move |_, window, cx| {
                                let this = cx.entity().downgrade();
                                rename_dialog(
                                    rename.clone(),
                                    move |_, cx| {
                                        _ = this.update(cx, |w, cx| {
                                            w.reload(cx);
                                            cx.notify();
                                        });
                                    },
                                    window,
                                    cx,
                                )
                            }),
                        ))
                        .item(item(
                            "Open in File Manager",
                            Rc::new(move |_, _, cx| {
                                cx.open_with_system(&show);
                            }),
                        ))
                        .separator()
                        .item(item(
                            "Remove from List",
                            Rc::new(move |w, _, cx| w.forget(&forget, cx)),
                        ))
                    }),
            )
    }
}

/// Two letters and colors (background, text) for a language's badge.
fn badge(language: &str) -> (&'static str, u32, u32) {
    match language {
        "php" => ("PH", 0x777BB3, 0xFFFFFF),
        "go" => ("GO", 0x00ADD8, 0xFFFFFF),
        "rust" => ("RS", 0xCE422B, 0xFFFFFF),
        "python" => ("PY", 0x3776AB, 0xFFFFFF),
        "javascript" => ("JS", 0xF7DF1E, 0x222222),
        "typescript" | "tsx" => ("TS", 0x3178C6, 0xFFFFFF),
        "java" => ("JV", 0xE76F00, 0xFFFFFF),
        "kotlin" => ("KT", 0x7F52FF, 0xFFFFFF),
        "swift" => ("SW", 0xF05138, 0xFFFFFF),
        "c" => ("C", 0x5C6BC0, 0xFFFFFF),
        "cpp" => ("C+", 0x00599C, 0xFFFFFF),
        "bash" => ("SH", 0x4EAA25, 0xFFFFFF),
        "html" => ("HT", 0xE34F26, 0xFFFFFF),
        "css" => ("CS", 0x1572B6, 0xFFFFFF),
        "sql" => ("SQ", 0x336791, 0xFFFFFF),
        "markdown" => ("MD", 0x6B7280, 0xFFFFFF),
        _ => ("··", 0x6B7280, 0xFFFFFF),
    }
}

/// Asks for a project's name; an empty name goes back to the folder name.
/// `on_done` runs after it is saved.
pub fn rename_dialog(
    root: PathBuf,
    on_done: impl Fn(&mut Window, &mut App) + 'static,
    window: &mut Window,
    cx: &mut App,
) {
    let session = Session::load();
    let current = session.display_name(&root);
    let folder = crate::settings::folder_name(&root);
    let input = cx.new(|cx| {
        InputState::new(window, cx)
            .placeholder(folder.clone())
            .default_value(current)
    });
    let field = input.clone();
    let on_done = Rc::new(on_done);
    let save = {
        let (input, root, folder) = (input.clone(), root.clone(), folder.clone());
        Rc::new(move |window: &mut Window, cx: &mut App| {
            let name = input.read(cx).value().trim().to_string();
            let mut session = Session::load();
            session.update_project(&root, |p| {
                p.name = (!name.is_empty() && name != folder).then_some(name)
            });
            session.save();
            window.close_dialog(cx);
            on_done(window, cx);
        })
    };
    let enter = save.clone();
    let subscription = window.subscribe(&input, cx, move |_, event: &InputEvent, window, cx| {
        if let InputEvent::PressEnter { .. } = event {
            enter(window, cx);
        }
    });
    let subscription = Rc::new(std::cell::RefCell::new(Some(subscription)));
    window.open_dialog(cx, move |dialog, _, _| {
        let _keep = subscription.clone();
        let save = save.clone();
        dialog
            .title("Rename Project")
            .w(px(440.))
            .child(
                v_flex().gap_2().child(Input::new(&input)).child(
                    div()
                        .text_xs()
                        .child(format!("Leave empty to use the folder name, “{folder}”.")),
                ),
            )
            .footer(
                h_flex().justify_end().gap_2().child(
                    Button::new("rename-save")
                        .label("Rename")
                        .primary()
                        .small()
                        .on_click(move |_, window, cx| save(window, cx)),
                ),
            )
    });
    // After the dialog is open: it gives the focus back, on closing, to what had
    // it when it opened, which must not be its own field.
    field.update(cx, |input, cx| input.focus(window, cx));
}

impl Render for Welcome {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let groups = self.groups(cx);
        let grouping = Settings::global(cx).project_grouping.clone();
        let group_menu = Button::new("group-by")
            .label(match grouping.as_str() {
                "location" => "Group by Location",
                "recent" => "Most Recent First",
                _ => "Group by Language",
            })
            .ghost()
            .small()
            .dropdown_caret(true)
            .dropdown_menu(move |menu, _, _| {
                let set = |value: &'static str| {
                    move |_: &ClickEvent, _: &mut Window, cx: &mut App| {
                        if let Err(err) = Settings::set("project_grouping", value) {
                            log::warn!("{err}");
                        }
                        cx.set_global(Settings::load());
                    }
                };
                [
                    ("Group by Language", "language"),
                    ("Group by Location", "location"),
                    ("Most Recent First", "recent"),
                ]
                .into_iter()
                .fold(menu, |menu, (label, value)| {
                    let checked = match value {
                        "language" => !matches!(grouping.as_str(), "location" | "recent"),
                        _ => grouping == value,
                    };
                    menu.item(
                        PopupMenuItem::new(label)
                            .checked(checked)
                            .on_click(set(value)),
                    )
                })
            });

        let mut list = v_flex().gap_4().pb_6();
        if self.projects.is_empty() {
            list =
                list.child(
                    v_flex()
                        .py_12()
                        .items_center()
                        .gap_2()
                        .text_color(theme.muted_foreground)
                        .child(div().text_base().child("No projects yet"))
                        .child(
                            div()
                                .text_sm()
                                .child("Open a folder to start; it will be listed here next time."),
                        )
                        .child(div().text_sm().child(
                            "Import brings over the projects of JetBrains IDEs and VS Code.",
                        )),
                );
        } else if groups.is_empty() {
            list = list.child(
                div()
                    .py_6()
                    .text_sm()
                    .text_color(theme.muted_foreground)
                    .child("No project matches."),
            );
        }
        for (group, members) in groups {
            let mut section = v_flex().gap_0p5().child(
                h_flex()
                    .px_3()
                    .pb_1()
                    .gap_2()
                    .text_xs()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(theme.muted_foreground)
                    .child(group.to_uppercase())
                    .child(
                        div()
                            .font_weight(FontWeight::NORMAL)
                            .child(members.len().to_string()),
                    ),
            );
            for ix in members {
                section = section.child(self.render_project(ix, cx));
            }
            list = list.child(section);
        }

        let sidebar = v_flex()
            .w(px(220.))
            .flex_none()
            .h_full()
            .p_4()
            .gap_1()
            .bg(theme.sidebar)
            .border_r_1()
            .border_color(theme.border)
            .child(
                h_flex()
                    .gap_3()
                    .pb_6()
                    .child(img(crate::assets::LOGO).size(px(40.)).flex_none())
                    .child(
                        v_flex()
                            .child(
                                div()
                                    .text_lg()
                                    .font_weight(FontWeight::BOLD)
                                    .child(crate::APP_TITLE),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(theme.muted_foreground)
                                    .child(crate::VERSION),
                            ),
                    ),
            )
            .child(
                h_flex()
                    .px_3()
                    .h(px(30.))
                    .rounded(theme.radius)
                    .bg(theme.list_active)
                    .text_sm()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child("Projects"),
            )
            .child(div().flex_1())
            .child(
                Button::new("welcome-setup")
                    .icon(IconName::Star)
                    .label("Set Up…")
                    .ghost()
                    .small()
                    .w_full()
                    .justify_start()
                    .tooltip("Import, look, languages and AI, as on the first start")
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(WelcomeEvent::Setup))),
            )
            .child(
                Button::new("welcome-settings")
                    .icon(IconName::Settings)
                    .label("Settings")
                    .ghost()
                    .small()
                    .w_full()
                    .justify_start()
                    .on_click(|_, window, cx| {
                        crate::settings_view::open(
                            crate::settings_view::Page::About,
                            WeakEntity::<Workspace>::new_invalid(),
                            window,
                            cx,
                        )
                    }),
            );

        let main = v_flex()
            .flex_1()
            .min_w_0()
            .h_full()
            .child(
                h_flex()
                    .px_8()
                    .pt_6()
                    .pb_4()
                    .gap_2()
                    .child(
                        div()
                            .flex_1()
                            .child(Input::new(&self.search).cleanable(true)),
                    )
                    .child(group_menu)
                    .child(
                        Button::new("welcome-import")
                            .icon(IconName::ArrowDown)
                            .label("Import…")
                            .outline()
                            .small()
                            .tooltip("Projects from JetBrains IDEs and VS Code")
                            .on_click(|_, window, cx| {
                                crate::settings_view::import_projects(window, cx)
                            }),
                    )
                    .child(
                        Button::new("welcome-new")
                            .icon(IconName::Plus)
                            .label("New Project…")
                            .outline()
                            .small()
                            .on_click(cx.listener(|_, _, window, cx| {
                                let this = cx.entity().downgrade();
                                crate::new_project::dialog(
                                    move |root, window, cx| {
                                        _ = this.update(cx, |w, cx| w.open(root, window, cx));
                                    },
                                    window,
                                    cx,
                                )
                            })),
                    )
                    .child(
                        Button::new("welcome-open")
                            .icon(IconName::FolderOpen)
                            .label("Open…")
                            .primary()
                            .small()
                            .on_click(
                                cx.listener(|this, _, window, cx| this.on_open_folder(window, cx)),
                            ),
                    ),
            )
            .child(
                div()
                    .id("welcome-projects")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .px_5()
                    .child(list),
            );

        v_flex()
            .id("welcome")
            .size_full()
            .track_focus(&self.focus_handle)
            // A folder dropped here opens as a project, a file with the
            // project it belongs to.
            .on_drop(cx.listener(|this, paths: &ExternalPaths, window, cx| {
                if let Some(folder) = paths.paths().iter().find(|path| path.is_dir()) {
                    this.open(folder.clone(), window, cx);
                    return;
                }
                let targets: Vec<_> = paths
                    .paths()
                    .iter()
                    .filter(|path| path.is_file())
                    .map(|path| crate::instance::Target {
                        path: path.clone(),
                        at: None,
                    })
                    .collect();
                // Not from inside this window's update: it opens windows.
                cx.defer(move |cx| crate::app_root::open_targets(targets, cx));
            }))
            .bg(theme.background)
            .text_color(theme.foreground)
            .child(
                TitleBar::new().child(
                    h_flex()
                        .pl_2()
                        .gap_1p5()
                        .child(img(crate::assets::LOGO).size(px(18.)).flex_none())
                        .child(
                            div()
                                .text_sm()
                                .font_weight(FontWeight::BOLD)
                                .child(crate::APP_TITLE),
                        ),
                ),
            )
            .child(h_flex().flex_1().min_h_0().child(sidebar).child(main))
    }
}
