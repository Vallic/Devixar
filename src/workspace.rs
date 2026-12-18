//! The main window: project tree on the left, editor tabs in the middle,
//! Structure and Documentation on the right, terminal tabs at the bottom.

use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui_kit::assets::IconName;
use gpui_kit::component::breadcrumb::{Breadcrumb, BreadcrumbItem};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputState, RopeExt as _};
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::resizable::{h_resizable, resizable_panel, v_resizable};
use gpui_kit::component::{
    ActiveTheme as _, Sizable as _, TitleBar, WindowExt as _, h_flex, v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::app_root::OpenIn;
use crate::debugger::{self, Debugger, DebuggerEvent};
use crate::docs::DocsPanel;
use crate::editor::{EditorPane, EditorPaneEvent};
use crate::git::{self, Branch};
use crate::git_panel::{GitPanel, GitPanelEvent};
use crate::locations_panel::{LocationsEvent, LocationsPanel, Mark, Place};
use crate::lsp::LspStore;
use crate::outline;
use crate::project_panel::{DraggedEntry, ProjectPanel, ProjectPanelEvent};
use crate::run_context;
use crate::search::{self, Pick, PickerItem};
use crate::settings::{ProjectSession, Session, Settings};
use crate::settings_view::Page;
use crate::structure_panel::StructurePanel;
use crate::tasks::{self, TaskDef, TaskKind};
use crate::terminal::{TerminalPanel, TerminalPanelEvent};

actions!(
    workspace,
    [
        OpenFolder,
        MentionInClaude,
        ToggleSearch,
        ToggleNotifications,
        ToggleAgentSessions,
        ToggleAgent,
        ToggleDatabases,
        RunSql,
        ToggleContainers,
        ZoomIn,
        ZoomOut,
        ResetZoom,
        OpenInBrowser,
        PreviewInBrowser,
        NewTerminalOrAgent,
        GoToFile,
        RecentFiles,
        SwitchFile,
        FindInFiles,
        ReplaceInFiles,
        PasteFromHistory,
        InsertSnippet,
        FileStructure,
        GoToSymbol,
        FindAction,
        RunTask,
        RerunTask,
        RerunLast,
        RunCurrentFile,
        RunContext,
        RunFileTests,
        RunProjectTests,
        Build,
        ToggleProject,
        ToggleStructure,
        ToggleDocs,
        ToggleTerminal,
        NewTerminal,
        SelectInProject,
        FocusEditor,
        OpenSettings,
        EditTasks,
        ToggleGit,
        GitCommit,
        GitPush,
        GitPull,
        ToggleProblems,
        ToggleUsages,
        ShowShortcuts,
        HideToolWindows,
        SaveAs,
        NewUntitledFile,
        NewScratchFile,
        ScratchFiles,
    ]
);

/// Runs a task from `.devixar/tasks.toml` that has a `key`.
#[derive(Clone, PartialEq, Action)]
#[action(namespace = workspace, no_json)]
pub struct RunNamedTask {
    pub name: String,
}

pub const CONTEXT: &str = "Workspace";

pub fn init(cx: &mut App) {
    let ws = Some(CONTEXT);
    let not_term = Some("Workspace && !Terminal");
    crate::keymap::bind_built_in(
        cx,
        [
            KeyBinding::new("ctrl-shift-n", GoToFile, ws),
            KeyBinding::new("ctrl-enter", RunSql, Some("SqlFile > Input")),
            KeyBinding::new("ctrl-e", RecentFiles, not_term),
            KeyBinding::new("ctrl-tab", SwitchFile, not_term),
            KeyBinding::new("ctrl-shift-f12", HideToolWindows, ws),
            KeyBinding::new("ctrl-shift-f", FindInFiles, not_term),
            KeyBinding::new("ctrl-shift-r", ReplaceInFiles, not_term),
            KeyBinding::new("ctrl-shift-v", PasteFromHistory, Some(crate::editor::TEXT)),
            KeyBinding::new("ctrl-j", InsertSnippet, Some(crate::editor::TEXT)),
            KeyBinding::new("ctrl-f12", FileStructure, ws),
            KeyBinding::new("ctrl-alt-shift-n", GoToSymbol, ws),
            // Go to Class of the JetBrains keymap: the same list.
            KeyBinding::new("ctrl-n", GoToSymbol, not_term),
            KeyBinding::new("ctrl-shift-a", FindAction, ws),
            KeyBinding::new("alt-shift-f10", RunTask, ws),
            KeyBinding::new("shift-f10", RerunTask, ws),
            KeyBinding::new("ctrl-f5", RerunLast, ws),
            KeyBinding::new("ctrl-shift-f10", RunContext, ws),
            KeyBinding::new("ctrl-f9", Build, ws),
            KeyBinding::new("alt-1", ToggleProject, ws),
            KeyBinding::new("alt-3", ToggleSearch, ws),
            KeyBinding::new("alt-7", ToggleStructure, ws),
            KeyBinding::new("alt-8", ToggleDocs, ws),
            KeyBinding::new("alt-f12", ToggleTerminal, ws),
            KeyBinding::new("alt-9", ToggleGit, ws),
            KeyBinding::new("ctrl-k", GitCommit, not_term),
            KeyBinding::new("ctrl-shift-k", GitPush, not_term),
            KeyBinding::new("ctrl-t", GitPull, not_term),
            KeyBinding::new("escape", FocusEditor, Some("GitPanel > Input")),
            // A picker: Terminal first (Enter), then the coding agents.
            KeyBinding::new("ctrl-shift-t", NewTerminalOrAgent, ws),
            KeyBinding::new("ctrl-=", ZoomIn, ws),
            KeyBinding::new("ctrl-+", ZoomIn, ws),
            KeyBinding::new("ctrl-shift-=", ZoomIn, ws),
            KeyBinding::new("ctrl--", ZoomOut, ws),
            KeyBinding::new("ctrl-0", ResetZoom, ws),
            KeyBinding::new("alt-f2", PreviewInBrowser, ws),
            KeyBinding::new("alt-f1", SelectInProject, ws),
            // Escape leaves a tool window for the editor; never in the terminal,
            // where it belongs to the shell or the agent running there.
            KeyBinding::new("escape", FocusEditor, Some("ProjectPanel")),
            KeyBinding::new("escape", FocusEditor, Some("GitPanel")),
            KeyBinding::new("escape", FocusEditor, Some("Locations")),
            KeyBinding::new("alt-6", ToggleProblems, ws),
            KeyBinding::new("escape", FocusEditor, Some("DocsPanel")),
            KeyBinding::new("escape", FocusEditor, Some("DocsPanel > Input")),
            KeyBinding::new("escape", FocusEditor, Some("Debugger")),
            KeyBinding::new("escape", FocusEditor, Some(crate::agent_panel::CONTEXT)),
            KeyBinding::new("ctrl-alt-s", OpenSettings, ws),
            KeyBinding::new("ctrl-alt-k", MentionInClaude, ws),
            KeyBinding::new("ctrl-alt-shift-insert", NewScratchFile, ws),
            KeyBinding::new("f1", ShowShortcuts, ws),
        ],
    );
}

mod agent;
mod hooks;
mod ide;
mod rename;
mod trust;

type MenuAction = Rc<dyn Fn(&mut Workspace, &mut Window, &mut Context<Workspace>)>;

/// What the bottom area shows.
#[derive(Clone, Copy, PartialEq, Eq)]
enum BottomTool {
    Terminal,
    Git,
    Debug,
    Problems,
    Usages,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum RightTool {
    Databases,
    Containers,
    Structure,
    Docs,
    Notifications,
    Sessions,
    Agent,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum LeftTool {
    Project,
    Search,
}

pub enum WorkspaceEvent {
    /// Back to the start screen.
    CloseProject,
}

pub struct Workspace {
    root: PathBuf,
    project_name: SharedString,
    project: Entity<ProjectPanel>,
    tree_search: Entity<crate::tree_search::TreeSearch>,
    editor: Entity<EditorPane>,
    terminal: Entity<TerminalPanel>,
    structure: Entity<StructurePanel>,
    docs: Entity<DocsPanel>,
    notifications: Entity<crate::notifications::NotificationsPanel>,
    agent_sessions: Entity<crate::agent_sessions::AgentSessionsPanel>,
    agent_panel: Entity<crate::agent_panel::AgentPanel>,
    databases: Entity<crate::databases::DatabasesPanel>,
    containers: Entity<crate::containers::ContainersPanel>,
    /// The frameworks the project is built on.
    frameworks: Vec<crate::frameworks::Framework>,
    /// When saves after typing pauses last went to the local history, per
    /// file: those record at most every few minutes.
    idle_history: std::collections::HashMap<PathBuf, Instant>,
    /// The extensions' hooks, and when each last ran.
    hooks: crate::hooks::Hooks,
    /// The extensions' status bar items, and the tasks that run them.
    status_items: Vec<hooks::StatusItem>,
    status_tasks: Vec<Task<()>>,
    /// In a trusted folder ([`crate::trust`]); else restricted mode.
    trusted: bool,
    lsp: Entity<LspStore>,
    /// Runs out when the window has been in the background for long enough
    /// to stop its language servers.
    idle_servers: Task<()>,
    git_panel: Entity<GitPanel>,
    /// What the language servers report, and the usages found last.
    problems_panel: Entity<LocationsPanel>,
    usages_panel: Entity<LocationsPanel>,
    problems_refresh: Task<()>,
    debugger: Entity<Debugger>,
    /// Local and remote branches, for the branch menu.
    branches: Rc<Vec<Branch>>,
    bottom_tool: BottomTool,
    left_open: bool,
    left_tool: LeftTool,
    right: Option<RightTool>,
    bottom_open: bool,
    /// The project's files, relative to the root and sorted, as Go to File
    /// lists them.
    files: Arc<Vec<PathBuf>>,
    /// The files were read at least once: a later reading tells the
    /// language servers what was created and deleted, even from none.
    files_scanned: bool,
    tasks: Rc<Vec<TaskDef>>,
    last_task: Option<TaskDef>,
    branch: Option<SharedString>,
    /// The current branch's commits not pushed and not pulled: "↑1 ↓7".
    branch_sync: Option<SharedString>,
    /// Where the branch is pushed, and the repository's website.
    upstream: Option<git::Upstream>,
    remote: Option<crate::git_remote::Remote>,
    /// The repository's remotes, by name.
    remotes: Rc<Vec<String>>,
    message: Option<SharedString>,
    /// The tool windows Hide All Tool Windows closed (left, right, bottom):
    /// the next press opens them again.
    hidden_tools: Option<(bool, Option<RightTool>, bool)>,
    focus_handle: FocusHandle,
    _watcher: Option<notify::RecommendedWatcher>,
    /// Preview in Browser's web server, started the first time.
    preview: Option<crate::web_preview::PreviewServer>,
    scan: Task<()>,
    /// `git status` for the project tree's colors.
    tree_git: Task<()>,
    /// The language versions the project uses, by language id; `None` while
    /// looking or when unknown.
    runtimes: std::collections::HashMap<String, Option<crate::runtimes::Runtime>>,
    /// SchemaStore's catalog, for the schema of the active file.
    schemas: Option<Rc<crate::schemas::Catalog>>,
    /// `git blame` of the active file, for the line at the cursor.
    line_blame: Option<(PathBuf, Rc<Vec<git::BlameLine>>)>,
    blame_task: Task<()>,
    _background: Vec<Task<()>>,
    active_observer: Option<Subscription>,
    /// Claude Code's connection to this window (src/agent_ide.rs).
    ide: ide::Ide,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<WorkspaceEvent> for Workspace {}

/// The Rollback dialog's list of files: a row's height, and how many rows
/// show before it scrolls.
/// How long a lost focus is left alone: a closing dialog returns it itself after
/// its quarter-second fade.
const FOCUS_RECOVERY: Duration = Duration::from_millis(400);

const ROLLBACK_ROW: f32 = 26.;
const ROLLBACK_ROWS: usize = 10;

/// A dialog's list of files, each with a checkbox, a note on the right
/// and All / None under it. `rows` are relative paths and their notes.
fn file_choices(
    id: &'static str,
    rows: Rc<Vec<(String, String)>>,
    chosen: Rc<std::cell::RefCell<Vec<bool>>>,
    scroll: &UniformListScrollHandle,
    cx: &App,
) -> Div {
    use gpui_kit::component::checkbox::Checkbox;
    let muted = cx.theme().muted_foreground;
    let total = rows.len();
    let count = chosen.borrow().iter().filter(|c| **c).count();
    let set_all = |to: bool| {
        let chosen = chosen.clone();
        move |_: &ClickEvent, window: &mut Window, _: &mut App| {
            chosen.borrow_mut().fill(to);
            window.refresh();
        }
    };
    let list = uniform_list(SharedString::from(format!("{id}-files")), total, {
        let chosen = chosen.clone();
        move |range: std::ops::Range<usize>, _, cx| {
            let muted = cx.theme().muted_foreground;
            range
                .filter_map(|ix| {
                    let (path, note) = rows.get(ix)?;
                    let (folder, file) = match path.rsplit_once('/') {
                        Some((folder, file)) => (folder, file),
                        None => ("", path.as_str()),
                    };
                    let ticked = chosen.borrow().get(ix).copied().unwrap_or(false);
                    let chosen = chosen.clone();
                    Some(
                        h_flex().h(px(ROLLBACK_ROW)).w_full().px_0p5().child(
                            Checkbox::new((SharedString::from(format!("{id}-file")), ix))
                                .w_full()
                                .small()
                                .checked(ticked)
                                .on_click(move |checked, window, _| {
                                    if let Some(one) = chosen.borrow_mut().get_mut(ix) {
                                        *one = *checked;
                                    }
                                    window.refresh();
                                })
                                .child(
                                    h_flex()
                                        .w_full()
                                        .gap_2()
                                        .text_sm()
                                        .child(div().flex_none().child(file.to_string()))
                                        .child(
                                            div()
                                                .flex_1()
                                                .min_w_0()
                                                .truncate()
                                                .text_color(muted)
                                                .child(folder.to_string()),
                                        )
                                        .child(
                                            div()
                                                .flex_none()
                                                .pr_3()
                                                .text_color(muted)
                                                .child(note.clone()),
                                        ),
                                ),
                        ),
                    )
                })
                .collect()
        }
    })
    .track_scroll(scroll)
    .size_full();
    // The list first: the keyboard starts on its first file (Tab moves on,
    // Space ticks), not on a button.
    v_flex()
        .gap_1()
        .child(
            div()
                .h(px(ROLLBACK_ROW * total.min(ROLLBACK_ROWS) as f32))
                .child(crate::scrollbar::list(list, scroll)),
        )
        .child(
            h_flex()
                .justify_between()
                .text_sm()
                .text_color(muted)
                .child(format!("{count} of {total} selected"))
                .child(
                    h_flex()
                        .gap_1()
                        .child(
                            Button::new(SharedString::from(format!("{id}-all")))
                                .ghost()
                                .xsmall()
                                .label("All")
                                .on_click(set_all(true)),
                        )
                        .child(
                            Button::new(SharedString::from(format!("{id}-none")))
                                .ghost()
                                .xsmall()
                                .label("None")
                                .on_click(set_all(false)),
                        ),
                ),
        )
}

impl Focusable for Workspace {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Workspace {
    pub fn new(root: PathBuf, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let root = dunce::canonicalize(&root).unwrap_or(root);
        crate::app_root::set_window_project(window.window_handle(), Some(root.clone()), cx);
        let session = Session::load();
        let saved = session.project(&root).cloned().unwrap_or_default();
        let project_name: SharedString = session.display_name(&root).into();
        window.set_window_title(&format!("{project_name} – {}", crate::APP_TITLE));

        let project = cx.new(|cx| ProjectPanel::new(root.clone(), saved.expanded_dirs.clone(), cx));
        let editor = cx.new(|cx| EditorPane::new(root.clone(), cx));
        let terminal = cx.new(|cx| TerminalPanel::new(root.clone(), cx));
        let structure = cx.new(|cx| StructurePanel::new(window, cx));
        let docs = cx.new(|cx| DocsPanel::new(window, cx));
        let notifications = cx.new(crate::notifications::NotificationsPanel::new);
        let agent_sessions =
            cx.new(|cx| crate::agent_sessions::AgentSessionsPanel::new(root.clone(), cx));
        let this_workspace = cx.entity().downgrade();
        let agent_panel = cx.new(|cx| {
            crate::agent_panel::AgentPanel::new(root.clone(), this_workspace, window, cx)
        });
        let containers = cx.new(|cx| crate::containers::ContainersPanel::new(root.clone(), cx));
        let databases = cx.new(|cx| crate::databases::DatabasesPanel::new(root.clone(), cx));
        let lsp = cx.new(|cx| LspStore::new(root.clone(), cx));
        let git_panel = cx.new(|cx| GitPanel::new(root.clone(), window, cx));
        let problems_panel = cx.new(|cx| {
            LocationsPanel::new(
                "Problems",
                "The language servers report no errors or warnings. They report on the files that are open, and Rust's and Go's on the whole project.",
                root.clone(),
                cx,
            )
        });
        let usages_panel = cx.new(|cx| {
            let find_usages = crate::shortcuts::hint("Find Usages", "find-usages", cx);
            LocationsPanel::new(
                "Usages",
                format!("{find_usages} lists here where the name at the caret is used."),
                root.clone(),
                cx,
            )
        });
        let tree_search =
            cx.new(|cx| crate::tree_search::TreeSearch::new(root.clone(), window, cx));
        let watches = saved.watches.clone();
        let debugger = cx.new(|cx| Debugger::new(root.clone(), watches, window, cx));
        debugger::load_breakpoints(&root, &saved.breakpoints, &saved.breakpoint_details, cx);

        let mut subscriptions = vec![
            cx.subscribe_in(
                &tree_search,
                window,
                |this, _, event: &crate::tree_search::TreeSearchEvent, window, cx| {
                    use crate::tree_search::TreeSearchEvent;
                    match event {
                        TreeSearchEvent::Open {
                            path,
                            line: Some((line, column)),
                        } => this.open_at(&path.clone(), *line, *column, window, cx),
                        TreeSearchEvent::Open { path, line: None } => {
                            this.open_file(&path.clone(), window, cx)
                        }
                        TreeSearchEvent::Cleared => cx.notify(),
                        TreeSearchEvent::GoToFile(query) => this.go_to_file(query, window, cx),
                        TreeSearchEvent::Replace {
                            query,
                            options,
                            mask,
                            replacement,
                        } => this.replace_in_files(
                            query.clone(),
                            *options,
                            mask.clone(),
                            replacement.clone(),
                            window,
                            cx,
                        ),
                    }
                },
            ),
            cx.subscribe_in(&project, window, Self::on_project_event),
            cx.subscribe_in(&editor, window, Self::on_editor_event),
            cx.subscribe_in(
                &git_panel,
                window,
                |this, _, event: &GitPanelEvent, window, cx| match event {
                    GitPanelEvent::OpenFile(path) => this.open_file(path, window, cx),
                    GitPanelEvent::Resolve(path) => {
                        this.resolve_conflicts(path.clone(), window, cx)
                    }
                    GitPanelEvent::Hide => {
                        this.bottom_open = false;
                        this.focus_editor(window, cx);
                        cx.notify();
                    }
                    GitPanelEvent::Stage { paths, stage } => {
                        this.git_index(paths.clone(), *stage, window, cx)
                    }
                    GitPanelEvent::Commit {
                        message,
                        amend,
                        push,
                    } => this.git_commit(message.clone(), *amend, *push, window, cx),
                },
            ),
            // Going to the terminal, where tools and agents read the files.
            cx.on_focus_in(
                &terminal.read(cx).root_focus(),
                window,
                |this, window, cx| {
                    if Settings::global(cx).autosave {
                        this.editor.update(cx, |editor, cx| {
                            editor.autosave(crate::editor::SaveKind::Auto, window, cx)
                        });
                    }
                },
            ),
            cx.subscribe_in(
                &terminal,
                window,
                |this, _, event: &TerminalPanelEvent, window, cx| match event {
                    TerminalPanelEvent::Empty => {
                        this.bottom_open = false;
                        this.focus_editor(window, cx);
                        cx.notify();
                    }
                    TerminalPanelEvent::ConfigureAgents => {
                        this.open_settings_at(Page::Agents, window, cx)
                    }
                    TerminalPanelEvent::TaskFinished {
                        name,
                        command,
                        code,
                    } => this.task_finished(name.to_string(), command.clone(), *code, window, cx),
                    TerminalPanelEvent::OpenFile { path, line, column } => {
                        match line {
                            Some(line) => {
                                let column = column.map_or(0, |column| column.saturating_sub(1));
                                this.open_at(path, line.saturating_sub(1), column, window, cx)
                            }
                            None => this.open_file(path, window, cx),
                        }
                        this.focus_editor(window, cx);
                    }
                },
            ),
            cx.subscribe_in(
                &databases,
                window,
                |this, _, event: &crate::databases::DatabasesEvent, window, cx| match event {
                    crate::databases::DatabasesEvent::Open(path) => {
                        this.open_file(path, window, cx)
                    }
                    crate::databases::DatabasesEvent::Results { console, results } => {
                        // Under the console's text, opened again if it was
                        // closed meanwhile.
                        let dir = this.root.clone();
                        let show =
                            |this: &mut Self, window: &mut Window, cx: &mut Context<Self>| {
                                this.editor.update(cx, |editor, cx| {
                                    editor.show_results(console, results, dir.clone(), window, cx)
                                })
                            };
                        if !show(this, window, cx) {
                            this.open_file(console, window, cx);
                            show(this, window, cx);
                        }
                    }
                },
            ),
            cx.subscribe_in(
                &containers,
                window,
                |this, _, event: &crate::containers::ContainersEvent, window, cx| {
                    let crate::containers::ContainersEvent::Terminal { name, command } = event;
                    this.bottom_open = true;
                    this.bottom_tool = BottomTool::Terminal;
                    this.terminal.update(cx, |terminal, cx| {
                        terminal.run_task(name, command, None, window, cx)
                    });
                    cx.notify();
                },
            ),
            cx.subscribe_in(
                &agent_sessions,
                window,
                |this, _, event: &crate::agent_sessions::AgentSessionsEvent, window, cx| {
                    let crate::agent_sessions::AgentSessionsEvent::Resume { name, command } = event;
                    let agent = crate::agents::Agent {
                        name: name.clone(),
                        command: command.clone(),
                        source: crate::agents::Source::Settings,
                        env: Vec::new(),
                    };
                    this.bottom_open = true;
                    this.bottom_tool = BottomTool::Terminal;
                    this.terminal
                        .update(cx, |terminal, cx| terminal.start_agent(&agent, window, cx));
                    cx.notify();
                },
            ),
            cx.subscribe_in(
                &notifications,
                window,
                |this, _, event: &crate::notifications::NotificationsEvent, window, cx| match event
                {
                    crate::notifications::NotificationsEvent::Run(action) => {
                        this.run_notice_action(action.clone(), window, cx)
                    }
                    crate::notifications::NotificationsEvent::Changed => cx.notify(),
                },
            ),
            cx.subscribe_in(
                &lsp,
                window,
                |this, _, event: &crate::lsp::LspEvent, _, cx| this.lsp_event(event, cx),
            ),
            cx.subscribe(&lsp, |this, _, _: &crate::lsp::DiagnosticsChanged, cx| {
                this.problems_changed(cx)
            }),
            cx.subscribe_in(&problems_panel, window, Self::on_locations_event),
            cx.subscribe_in(&usages_panel, window, Self::on_locations_event),
            cx.observe_global::<crate::update::Updater>(|this, cx| this.update_notice(cx)),
            // Save when switching to another app.
            cx.observe_window_activation(window, |this, window, cx| {
                if !window.is_window_active() && Settings::global(cx).autosave {
                    this.editor.update(cx, |editor, cx| {
                        editor.autosave(crate::editor::SaveKind::Auto, window, cx)
                    });
                }
                // Back from the terminal or another app: git may have moved on.
                if window.is_window_active() {
                    this.refresh_git(cx);
                    this.fire_hooks(crate::hooks::Event::Focus, None, cx);
                } else {
                    // Nobody is looking: the moment to tidy up.
                    crate::memory::hand_back_soon(cx);
                }
                this.watch_idle_servers(window, cx);
            }),
            // What had the focus can be gone when a dialog or a menu closes; with
            // no focus, no shortcut works until a click.
            cx.on_focus_lost(window, |this, window, cx| this.recover_focus(window, cx)),
            cx.on_app_quit(|this, cx| {
                this.save_session(cx);
                // Claude Code's lock file goes with the window.
                this.ide = Default::default();
                crate::ssh_tunnel::close_all();
                async {}
            }),
        ];
        let weak = cx.entity().downgrade();
        window.on_window_should_close(cx, move |window, cx| {
            // Asked already: the question is open.
            if window.has_active_dialog(cx) {
                return false;
            }
            let Ok((busy, unsaved)) = weak.update(cx, |this, cx| {
                let unsaved = this.save_all(window, cx);
                this.save_session(cx);
                (this.terminal.read(cx).busy_tabs(cx), unsaved)
            }) else {
                return true;
            };
            if busy.is_empty() && unsaved.is_empty() {
                return true;
            }
            window.activate_window();
            window.open_alert_dialog(cx, move |alert, _, _| {
                leave_alert(alert, &unsaved, &busy, "Close Window").on_ok(|_, window, _| {
                    window.remove_window();
                    true
                })
            });
            false
        });
        subscriptions.push(cx.observe(&lsp, |_, _, cx| cx.notify()));
        let _ = &notifications;
        subscriptions.push(cx.observe(&debugger, |_, _, cx| cx.notify()));
        subscriptions.push(cx.subscribe_in(
            &debugger,
            window,
            |this, _, event: &DebuggerEvent, window, cx| match event {
                DebuggerEvent::Show(path, line) => {
                    let (path, line) = (path.clone(), *line);
                    this.editor
                        .update(cx, |editor, cx| editor.open_at(&path, line, 0, window, cx));
                }
                DebuggerEvent::Open => {
                    this.bottom_open = true;
                    this.bottom_tool = BottomTool::Debug;
                    cx.notify();
                }
                DebuggerEvent::Notify(message) => window.push_notification(message.clone(), cx),
                DebuggerEvent::Watches(watches) => {
                    let watches = watches.clone();
                    let mut session = Session::load();
                    session.update_project(&this.root, |project| project.watches = watches);
                    session.save();
                }
            },
        ));
        subscriptions.push(cx.observe_global_in::<Settings>(window, Self::apply_settings));
        subscriptions.push(
            cx.observe_global_in::<crate::extensions::Extensions>(window, Self::extensions_changed),
        );

        let mut this = Self {
            root: root.clone(),
            project_name,
            project,
            editor,
            terminal,
            structure,
            docs,
            notifications,
            agent_sessions,
            agent_panel,
            databases,
            containers,
            frameworks: Vec::new(),
            idle_history: Default::default(),
            hooks: crate::hooks::Hooks::new(&crate::extensions::Extensions::global(cx).hooks),
            trusted: crate::trust::is_trusted(&root),
            status_items: Vec::new(),
            status_tasks: Vec::new(),
            lsp,
            idle_servers: Task::ready(()),
            git_panel,
            problems_panel,
            usages_panel,
            problems_refresh: Task::ready(()),
            debugger,
            tree_search,
            branches: Rc::new(Vec::new()),
            bottom_tool: BottomTool::Terminal,
            left_open: true,
            left_tool: LeftTool::Project,
            right: None,
            bottom_open: true,
            files: Arc::new(Vec::new()),
            files_scanned: false,
            tasks: Rc::new(Vec::new()),
            last_task: None,
            branch: read_branch(&root).map(Into::into),
            branch_sync: None,
            upstream: None,
            remote: None,
            remotes: Rc::new(Vec::new()),
            message: None,
            hidden_tools: None,
            focus_handle: cx.focus_handle(),
            _watcher: None,
            preview: None,
            scan: Task::ready(()),
            tree_git: Task::ready(()),
            runtimes: Default::default(),
            schemas: None,
            line_blame: None,
            blame_task: Task::ready(()),
            _background: Vec::new(),
            active_observer: None,
            ide: Default::default(),
            _subscriptions: subscriptions,
        };

        this.start_status_items(cx);
        if !this.trusted {
            cx.defer_in(window, |this, window, cx| {
                this.ask_trust(true, None, window, cx)
            });
        }

        // A window that opens behind others is idle from the start.
        cx.defer_in(window, |this, window, cx| {
            this.watch_idle_servers(window, cx)
        });

        // Restore the open files, each where it was left.
        this.editor
            .update(cx, |editor, _| editor.set_places(saved.places.clone()));
        for file in &saved.open_files {
            if file.exists() {
                this.editor.update(cx, |editor, cx| {
                    editor.open(file, window, cx);
                });
            }
        }
        if let Some(active) = saved.active_file.as_ref().filter(|f| f.exists()) {
            this.editor.update(cx, |editor, cx| {
                editor.open(active, window, cx);
            });
        }
        // Reopening the session's files is not a path Navigate Back goes along.
        this.editor.update(cx, |editor, cx| {
            editor.restore_split(
                saved.split.as_deref(),
                &saved.split_files,
                saved.split_shown.as_deref(),
                cx,
            );
            editor.clear_history()
        });

        // Before the first terminal: its Claude Code finds this window.
        this.refresh_ide(window, cx);
        this.terminal.update(cx, |terminal, cx| {
            terminal.new_terminal(None, None, None, window, cx);
        });
        if this.editor.read(cx).active_tab().is_some() {
            this.focus_editor(window, cx);
        }
        this.start_watcher(window, cx);
        this.rescan_files(cx);
        this.reload_tasks(cx);
        this.active_changed(window, cx);
        this.refresh_git(cx);
        this.load_schemas(cx);
        let (root, days) = (this.root.clone(), Settings::global(cx).local_history_days);
        cx.background_spawn(async move { crate::local_history::prune(&root, days) })
            .detach();
        this
    }

    // ------------------------------------------------------------ git

    /// Reads the branches again, and the Git tool window when it shows.
    fn refresh_git(&mut self, cx: &mut Context<Self>) {
        let root = self.root.clone();
        if !git::is_repo(&root) {
            return;
        }
        let hosts = Settings::global(cx).git_hosts.clone();
        let work = cx.background_spawn(async move {
            let upstream = git::upstream(&root);
            let remote = upstream
                .as_ref()
                .and_then(|up| crate::git_remote::Remote::parse(&up.url, &hosts));
            let remotes = git::remotes(&root);
            (
                git::branches(&root),
                git::head_oid(&root),
                upstream,
                remote,
                remotes,
            )
        });
        self._background.push(cx.spawn(async move |this, cx| {
            let (branches, head, upstream, remote, remotes) = work.await;
            _ = this.update(cx, |this, cx| {
                this.remotes = Rc::new(remotes);
                let host = remote.as_ref().map(|r| r.host.name());
                this.editor
                    .update(cx, |editor, cx| editor.set_remote_host(host, cx));
                this.git_panel
                    .update(cx, |panel, cx| panel.set_remote(remote.clone(), cx));
                this.upstream = upstream;
                this.remote = remote;
            });
            // A commit, a switch or a pull moved HEAD: the gutter's marks
            // compare with it.
            _ = this.update(cx, |this, cx| {
                this.editor
                    .update(cx, |editor, cx| editor.set_git_head(head, cx));
            });
            if let Ok(branches) = branches {
                _ = this.update(cx, |this, cx| {
                    if let Some(current) = branches.iter().find(|b| b.current) {
                        this.branch = Some(current.name.clone().into());
                        this.branch_sync = sync_label(git::ahead_behind(&current.track));
                    }
                    this.branches = Rc::new(branches);
                    cx.notify();
                });
            }
        }));
        self._background.retain(|task| !task.is_ready());
        if self.bottom_open && self.bottom_tool == BottomTool::Git {
            self.git_panel.update(cx, |panel, cx| panel.refresh(cx));
        }
        self.refresh_tree_git(cx);
    }

    /// Colors the project tree by `git status` again, a moment after the
    /// last change.
    fn refresh_tree_git(&mut self, cx: &mut Context<Self>) {
        let root = self.root.clone();
        self.tree_git = cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(400))
                .await;
            let states = cx
                .background_spawn(async move {
                    let top = git::toplevel(&root)?;
                    let changes = git::status(&top).ok()?;
                    Some(git::tree_states(&top, &changes))
                })
                .await
                .unwrap_or_default();
            _ = this.update(cx, |this, cx| {
                let files = states.clone();
                this.editor
                    .update(cx, |editor, cx| editor.set_git_states(files, cx));
                this.project
                    .update(cx, |project, cx| project.set_git_states(states, cx));
            });
        });
    }

    /// Path of `path` in its repository, and the repository's top folder.
    pub(crate) fn repo_path(path: &Path) -> Option<(PathBuf, String)> {
        let dir = if path.is_dir() { path } else { path.parent()? };
        let top = git::toplevel(dir)?;
        let path = dunce::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
        let rel = path
            .strip_prefix(&top)
            .ok()?
            .to_string_lossy()
            .replace('\\', "/");
        Some((top, rel))
    }

    /// Rollback: asks, then undoes the uncommitted changes of a file or
    /// folder. The current content goes to the local history first.
    fn on_git_rollback(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        self.editor.update(cx, |editor, cx| {
            editor.autosave(crate::editor::SaveKind::Auto, window, cx)
        });
        let Some((top, rel)) = Self::repo_path(&path) else {
            window.push_notification("This is not in a git repository.", cx);
            return;
        };
        let changes = match git::status(&top) {
            Ok(changes) => changes,
            Err(err) => {
                window.push_notification(err, cx);
                return;
            }
        };
        let targets: Vec<git::Change> = git::rollback_targets(&changes, &rel)
            .into_iter()
            .cloned()
            .collect();
        let under = |p: &str| rel.is_empty() || p == rel || p.starts_with(&format!("{rel}/"));
        let untracked = changes
            .iter()
            .filter(|c| c.area == git::Area::Untracked && under(&c.path))
            .count();
        if targets.is_empty() {
            let note = if untracked > 0 {
                " Untracked files are not rolled back; delete them instead."
            } else {
                ""
            };
            window.push_notification(
                format!(
                    "No changes to roll back in {}.{note}",
                    if rel.is_empty() { "the project" } else { &rel }
                ),
                cx,
            );
            return;
        }
        let added = targets
            .iter()
            .any(|c| (c.code == 'A' && c.area == git::Area::Staged) || matches!(c.code, 'R' | 'C'));
        let delete_added = Rc::new(std::cell::Cell::new(false));
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_default();
        let this = cx.entity().downgrade();
        let targets = Rc::new(targets);
        // A folder's or the repository's changes are a list to pick from,
        // all chosen to begin with.
        let chosen = Rc::new(std::cell::RefCell::new(vec![true; targets.len()]));
        let scroll = UniformListScrollHandle::new();
        window.open_alert_dialog(cx, move |alert, _, cx| {
            use gpui_kit::component::checkbox::Checkbox;
            let theme = cx.theme();
            let muted = theme.muted_foreground;
            let total = targets.len();
            let count = chosen.borrow().iter().filter(|c| **c).count();
            let what = |c: &git::Change| match c.code {
                'A' => "added",
                'D' => "deleted",
                'R' => "renamed",
                'C' => "copied",
                _ => "modified",
            };
            let mut body = v_flex().gap_1();
            if total == 1 {
                body = body.children(targets.iter().map(|c| {
                    h_flex()
                        .gap_2()
                        .text_sm()
                        .child(div().w(px(70.)).text_color(muted).child(what(c)))
                        .child(div().truncate().child(c.path.clone()))
                }));
            } else {
                let rows: Vec<(String, String)> = targets
                    .iter()
                    .map(|c| (c.path.clone(), what(c).to_string()))
                    .collect();
                body = body.child(file_choices("rollback", Rc::new(rows), chosen.clone(), &scroll, cx));
            }
            if untracked > 0 {
                body = body.child(div().pt_1().text_xs().text_color(muted).child(if untracked == 1 {
                    "1 untracked file stays as it is.".to_string()
                } else {
                    format!("{untracked} untracked files stay as they are.")
                }));
            }
            if added {
                let flag = delete_added.clone();
                body = body.child(
                    Checkbox::new("rollback-delete-added")
                        .label("Also delete files added since the last commit")
                        .checked(flag.get())
                        .small()
                        .on_click(move |checked, window, _| {
                            flag.set(*checked);
                            window.refresh();
                        }),
                );
            }
            let title = if count == total {
                format!("Roll back {total} change{} in “{name}”?", if total == 1 { "" } else { "s" })
            } else {
                format!("Roll back {count} of {total} changes in “{name}”?")
            };
            let (targets, chosen, delete_added, this, top) =
                (targets.clone(), chosen.clone(), delete_added.clone(), this.clone(), top.clone());
            alert
                .width(px(if total == 1 { 420. } else { 560. }))
                .title(title)
                .description("Files go back to how they are in the last commit, staged changes too. Their current content is kept in Local History.")
                .child(body)
                .confirm()
                .ok_text("Rollback")
                .ok_variant(gpui_kit::component::button::ButtonVariant::Danger)
                .on_ok(move |_, window, cx| {
                    let targets = git::chosen(&targets, &chosen.borrow());
                    if targets.is_empty() {
                        window.push_notification("No file is selected.", cx);
                        return false;
                    }
                    let (delete, top) = (delete_added.get(), top.clone());
                    _ = this.update(cx, |ws, cx| {
                        let files: Vec<PathBuf> = targets.iter().map(|c| top.join(&c.path)).filter(|p| p.is_file()).collect();
                        let days = Settings::global(cx).local_history_days.max(1);
                        let root = ws.root.clone();
                        ws.run_git(
                            "Rolling back",
                            move |_| {
                                for file in &files {
                                    crate::local_history::record(&root, file, days);
                                }
                                let refs: Vec<&git::Change> = targets.iter().collect();
                                git::rollback(&top, &refs, delete)
                            },
                            window,
                            cx,
                        );
                    });
                    true
                })
        });
    }

    /// Replace All in the Search tool window: lists the files with matches
    /// to choose from, then replaces. An open file changes in its tab
    /// (Ctrl+Z undoes), where its matches are counted too, saved or not; a
    /// closed one changes on disk after its content went to Local History.
    /// Nothing is written before the list is confirmed.
    fn replace_in_files(
        &mut self,
        query: String,
        options: search::FindOptions,
        mask: String,
        replacement: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(regex) = search::build_regex(&query, options) else {
            window.push_notification("The search is not a valid regular expression.", cx);
            return;
        };
        let mask = match search::parse_mask(&self.root, &mask) {
            Ok(mask) => mask,
            Err(err) => {
                window.push_notification(err, cx);
                return;
            }
        };
        let open = self.open_texts(cx);
        let root = self.root.clone();
        let expand = options.regex;
        let work = cx.background_spawn({
            let regex = regex.clone();
            async move {
                search::replace_targets(
                    &root,
                    &regex,
                    options.include_ignored,
                    mask.as_ref(),
                    &open,
                )
            }
        });
        self._background
            .push(cx.spawn_in(window, async move |this, cx| {
                let (targets, skipped) = work.await;
                _ = this.update_in(cx, |ws, window, cx| {
                    ws.confirm_replace(
                        query,
                        replacement,
                        regex,
                        expand,
                        targets,
                        skipped,
                        window,
                        cx,
                    )
                });
            }));
    }

    #[allow(clippy::too_many_arguments)]
    fn confirm_replace(
        &mut self,
        query: String,
        replacement: String,
        regex: regex::Regex,
        expand: bool,
        targets: Vec<search::ReplaceTarget>,
        skipped: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let skipped_note = match skipped {
            0 => String::new(),
            1 => " 1 file with matches is too large or not UTF-8 and stays as it is.".to_string(),
            n => {
                format!(" {n} files with matches are too large or not UTF-8 and stay as they are.")
            }
        };
        if targets.is_empty() {
            window.push_notification(format!("Nothing to replace.{skipped_note}"), cx);
            return;
        }
        let rows: Vec<(String, String)> = targets
            .iter()
            .map(|t| (t.rel.clone(), format!("{}×", t.count)))
            .collect();
        let rows = Rc::new(rows);
        let targets = Rc::new(targets);
        let chosen = Rc::new(std::cell::RefCell::new(vec![true; targets.len()]));
        let scroll = UniformListScrollHandle::new();
        let this = cx.entity().downgrade();
        let shown = |text: &str| -> String {
            let line = text.lines().next().unwrap_or("");
            if line.chars().count() > 40 {
                format!("{}…", line.chars().take(40).collect::<String>())
            } else {
                line.to_string()
            }
        };
        let (query, with) = (shown(&query), shown(&replacement));
        window.open_alert_dialog(cx, move |alert, _, cx| {
            let total: usize = targets
                .iter()
                .zip(chosen.borrow().iter())
                .filter(|(_, on)| **on)
                .map(|(t, _)| t.count)
                .sum();
            let files = chosen.borrow().iter().filter(|c| **c).count();
            let title = format!(
                "Replace “{query}” with “{with}”: {total} occurrence{} in {files} file{}?",
                if total == 1 { "" } else { "s" },
                if files == 1 { "" } else { "s" },
            );
            let (targets, chosen, this, regex, replacement) = (
                targets.clone(),
                chosen.clone(),
                this.clone(),
                regex.clone(),
                replacement.clone(),
            );
            alert
                .width(px(560.))
                .title(title)
                .description(format!(
                    "Open files change in their tab, where {} undoes it. The others change on disk; their current content is kept in Local History.{skipped_note}",
                    crate::shortcuts::native_text("Ctrl+Z"),
                ))
                .child(file_choices("replace", rows.clone(), chosen.clone(), &scroll, cx))
                .confirm()
                .ok_text("Replace")
                .on_ok(move |_, window, cx| {
                    let picked: Vec<search::ReplaceTarget> = targets
                        .iter()
                        .zip(chosen.borrow().iter())
                        .filter(|(_, on)| **on)
                        .map(|(t, _)| t.clone())
                        .collect();
                    if picked.is_empty() {
                        window.push_notification("No file is selected.", cx);
                        return false;
                    }
                    let (regex, replacement) = (regex.clone(), replacement.clone());
                    _ = this.update(cx, |ws, cx| {
                        ws.apply_replace(picked, regex, replacement, expand, window, cx)
                    });
                    true
                })
        });
    }

    /// The text of every tab Replace in Files may change, by file.
    fn open_texts(&self, cx: &App) -> std::collections::HashMap<PathBuf, String> {
        self.editor
            .read(cx)
            .tabs()
            .iter()
            .filter(|tab| !tab.read_only && !tab.image_only)
            .map(|tab| (tab.path.clone(), tab.text(cx)))
            .collect()
    }

    /// Replaces in the files chosen from the list: each only if its text is
    /// still the one its matches were counted in.
    fn apply_replace(
        &mut self,
        targets: Vec<search::ReplaceTarget>,
        regex: regex::Regex,
        replacement: String,
        expand: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let open = self.open_texts(cx);
        let (in_tabs, on_disk): (Vec<_>, Vec<_>) = targets
            .into_iter()
            .partition(|t| open.contains_key(&t.path));
        let root = self.root.clone();
        let days = Settings::global(cx).local_history_days;
        let (mut files, mut count, mut failed, mut stale) = (0usize, 0usize, 0usize, 0usize);
        for target in &in_tabs {
            let text = &open[&target.path];
            if search::content_hash(text) != target.hash {
                stale += 1;
                continue;
            }
            // What the tab had, edits not saved included; Ctrl+Z also
            // brings it back.
            let crlf = self
                .editor
                .read(cx)
                .tabs()
                .iter()
                .find(|tab| tab.path == target.path)
                .is_some_and(|tab| tab.crlf);
            let kept = if crlf {
                text.replace('\n', "\r\n")
            } else {
                text.clone()
            };
            crate::local_history::record_bytes(&root, &target.path, kept.as_bytes(), days);
            let found = std::cell::Cell::new(0);
            let changed = self.editor.update(cx, |editor, cx| {
                editor.replace_in_open(
                    &target.path,
                    |text| {
                        let (text, n) =
                            search::replace_in_text(text, &regex, &replacement, expand)?;
                        found.set(n);
                        Some(text)
                    },
                    window,
                    cx,
                )
            });
            match changed {
                Some(true) => {
                    files += 1;
                    count += found.get();
                }
                Some(false) => {}
                None => failed += 1,
            }
        }
        let days = days.max(1);
        let work = cx.background_spawn(async move {
            let (mut files, mut count, mut failed, mut stale) = (0usize, 0usize, 0usize, 0usize);
            for target in on_disk {
                let Ok(bytes) = std::fs::read(&target.path) else {
                    failed += 1;
                    continue;
                };
                let Ok(text) = search::replaceable_text(bytes) else {
                    failed += 1;
                    continue;
                };
                if search::content_hash(&text) != target.hash {
                    stale += 1;
                    continue;
                }
                let Some((new_text, n)) =
                    search::replace_in_text(&text, &regex, &replacement, expand)
                else {
                    continue;
                };
                // The very content replaced, as Local History's version.
                crate::local_history::record_bytes(&root, &target.path, text.as_bytes(), days);
                if crate::safe_write::write(&target.path, new_text).is_err() {
                    failed += 1;
                    continue;
                }
                files += 1;
                count += n;
            }
            (files, count, failed, stale)
        });
        self._background
            .push(cx.spawn_in(window, async move |this, cx| {
                let (disk_files, disk_count, disk_failed, disk_stale) = work.await;
                _ = this.update_in(cx, |ws, window, cx| {
                    let (files, count, failed, stale) = (
                        files + disk_files,
                        count + disk_count,
                        failed + disk_failed,
                        stale + disk_stale,
                    );
                    let mut note = format!(
                        "Replaced {count} occurrence{} in {files} file{}.",
                        if count == 1 { "" } else { "s" },
                        if files == 1 { "" } else { "s" },
                    );
                    if failed > 0 {
                        note.push_str(&format!(
                            " {failed} file{} could not be changed.",
                            if failed == 1 { "" } else { "s" }
                        ));
                    }
                    if stale > 0 {
                        note.push_str(&format!(
                            " {stale} file{} changed after the list was made and {} left as {}: search again to replace there.",
                            if stale == 1 { "" } else { "s" },
                            if stale == 1 { "was" } else { "were" },
                            if stale == 1 { "it is" } else { "they are" },
                        ));
                    }
                    window.push_notification(note, cx);
                    ws.tree_search.update(cx, |search, cx| search.rerun(cx));
                });
            }));
    }

    /// Get from Branch: pick a branch, then replace the file or folder with
    /// its version there.
    fn on_get_from_branch(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        let items: Vec<PickerItem> = self
            .branches
            .iter()
            .filter(|b| !b.current)
            .map(|b| PickerItem {
                label: b.name.clone().into(),
                detail: if b.remote {
                    "remote".into()
                } else {
                    "local".into()
                },
                highlights: Vec::new(),
                pick: Pick::GetFromBranch {
                    reference: b.name.clone(),
                    path: path.clone(),
                },
            })
            .collect();
        if items.is_empty() {
            window.push_notification("There is no other branch.", cx);
            return;
        }
        search::open_picker(
            "Get from Branch",
            "Branch",
            "",
            filtered_source(items),
            self.on_pick(cx),
            window,
            cx,
        );
    }

    fn get_from_branch(
        &mut self,
        reference: String,
        path: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.editor.update(cx, |editor, cx| {
            editor.autosave(crate::editor::SaveKind::Auto, window, cx)
        });
        let Some((top, rel)) = Self::repo_path(&path) else {
            window.push_notification("This is not in a git repository.", cx);
            return;
        };
        let changed = git::status(&top)
            .map(|c| !git::rollback_targets(&c, &rel).is_empty())
            .unwrap_or(false);
        let this = cx.entity().downgrade();
        let run = move |window: &mut Window, cx: &mut App| {
            let (top, rel, reference) = (top.clone(), rel.clone(), reference.clone());
            _ = this.update(cx, |ws, cx| {
                let files: Vec<PathBuf> = if path.is_dir() {
                    Vec::new()
                } else {
                    vec![path.clone()]
                };
                let days = Settings::global(cx).local_history_days.max(1);
                let root = ws.root.clone();
                ws.run_git(
                    "Getting from branch",
                    move |_| {
                        for file in &files {
                            crate::local_history::record(&root, file, days);
                        }
                        git::checkout_path(&top, &reference, &rel)
                    },
                    window,
                    cx,
                );
            });
        };
        if !changed {
            run(window, cx);
            return;
        }
        let run = Rc::new(run);
        window.open_alert_dialog(cx, move |alert, _, _| {
            let run = run.clone();
            alert
                .title("Replace your uncommitted changes?")
                .description("The file or folder has changes that are not committed. Getting it from the branch replaces them; a changed file's current content is kept in Local History.")
                .confirm()
                .ok_text("Replace")
                .ok_variant(gpui_kit::component::button::ButtonVariant::Danger)
                .on_ok(move |_, window, cx| {
                    run(window, cx);
                    true
                })
        });
    }

    /// Annotate with Git Blame. `line` is the 0-based line to show first.
    /// Resolve Conflicts: the open file when it has conflict markers, else
    /// the first file git lists as in conflict.
    fn resolve_active_conflicts(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let editor = self.editor.read(cx);
        let active = editor
            .active_tab()
            .filter(|tab| !tab.image_only)
            .map(|tab| (tab.path.clone(), tab.text(cx)));
        let conflicted = editor.conflicted_files();
        let path = match active {
            Some((path, text))
                if crate::diff_view::has_conflict_markers(&text) || conflicted.contains(&path) =>
            {
                Some(path)
            }
            active => conflicted
                .into_iter()
                .next()
                .or(active.map(|(path, _)| path)),
        };
        match path {
            Some(path) => self.resolve_conflicts(path, window, cx),
            None => window.push_notification("No files with merge conflicts.", cx),
        }
    }

    /// Mark Resolved: saves the file and runs `git add` on it as it is.
    fn mark_resolved(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        self.editor.update(cx, |editor, cx| {
            editor.autosave(crate::editor::SaveKind::Auto, window, cx)
        });
        let Some((top, repo_rel)) = Self::repo_path(&path) else {
            return;
        };
        self.run_git(
            "Marking as resolved",
            move |_| git::stage(&top, &[repo_rel]),
            window,
            cx,
        );
    }

    /// The merge conflicts of a file, side by side: a side (or both) for
    /// each, then Apply writes the result and marks the file resolved
    /// (`git add`). The open tab's text is used, unsaved edits included.
    fn resolve_conflicts(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        let rel = self.rel_name(&path);
        let open = self
            .editor
            .read(cx)
            .tabs()
            .iter()
            .find(|tab| tab.path == path)
            .map(|tab| tab.text(cx));
        let text = match open {
            Some(text) => text,
            None => match std::fs::read_to_string(&path) {
                Ok(text) => text,
                Err(err) => {
                    window.push_notification(format!("Could not read {rel}: {err}"), cx);
                    return;
                }
            },
        };
        let workspace = cx.entity().downgrade();
        let target = path.clone();
        let on_apply: crate::diff_view::OnResolved = Rc::new(move |text, window, cx| {
            let target = target.clone();
            _ = workspace.update(cx, |this, cx| {
                this.apply_resolution(target, text, window, cx)
            });
        });
        let opened =
            crate::merge_view::open(&path, &self.root, rel.clone(), &text, on_apply, window, cx);
        if !opened {
            window.push_notification(
                format!("{rel} has no conflict markers left. Mark it resolved in the Git tool window (✓) when it is ready."),
                cx,
            );
        }
    }

    fn apply_resolution(
        &mut self,
        path: PathBuf,
        text: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Saved at once: git reads the file right after.
        let in_tab = self.editor.update(cx, |editor, cx| {
            editor.replace_and_save(&path, &text, window, cx)
        });
        let rel = self.rel_name(&path);
        if in_tab == Some(false) {
            return;
        }
        if in_tab.is_none() {
            if self
                .editor
                .read(cx)
                .tabs()
                .iter()
                .any(|tab| tab.path == path)
            {
                window.push_notification(
                    format!("{rel} changed on disk while open: reload it, then resolve again."),
                    cx,
                );
                return;
            }
            let days = Settings::global(cx).local_history_days;
            crate::local_history::record(&self.root, &path, days);
            if let Err(err) = crate::safe_write::write(&path, &text) {
                window.push_notification(format!("Could not write {rel}: {err}"), cx);
                return;
            }
        }
        let Some((top, repo_rel)) = Self::repo_path(&path) else {
            self.editor.update(cx, |editor, cx| {
                editor.autosave(crate::editor::SaveKind::Auto, window, cx)
            });
            return;
        };
        self.run_git(
            "Marking as resolved",
            move |_| git::stage(&top, &[repo_rel]),
            window,
            cx,
        );
    }

    /// The open file (or its selection) against the clipboard's text.
    fn compare_with_clipboard(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tab) = self.text_tab(window, cx) else {
            return;
        };
        let (path, state) = (tab.path.clone(), tab.state.clone());
        let name = self.rel_name(&path);
        let state = state.read(cx);
        let selected = state.selected_value();
        let (mine, what) = if selected.is_empty() {
            (state.value().to_string(), "File")
        } else {
            (selected.to_string(), "Selection")
        };
        let Some(clipboard) = cx
            .read_from_clipboard()
            .and_then(|item| item.text())
            .filter(|text| !text.is_empty())
        else {
            window.push_notification("The clipboard holds no text.", cx);
            return;
        };
        let title = format!("Clipboard ↔ {what}: {name}");
        self.compare_texts(title, name, clipboard, mine, window, cx);
    }

    fn on_compare_with_file(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.text_tab(window, cx).is_none() {
            return;
        }
        let workspace = cx.entity().downgrade();
        let on_pick: search::OnPick = Rc::new(move |pick, _, window, cx| {
            let path = match pick {
                Pick::File(path) | Pick::Location { path, .. } => path,
                _ => return,
            };
            _ = workspace.update(cx, |this, cx| this.compare_with_path(path, window, cx));
        });
        self.pick_file("Compare with File", "", on_pick, window, cx);
    }

    /// The open file against another one, as it is on disk.
    fn compare_with_path(&mut self, other: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tab) = self.text_tab(window, cx) else {
            return;
        };
        let (path, state) = (tab.path.clone(), tab.state.clone());
        let name = self.rel_name(&path);
        let mine = state.read(cx).value().to_string();
        let other_name = self.rel_name(&other);
        let title = format!("{other_name} ↔ {name}");
        let work = cx.background_spawn(async move {
            let meta = std::fs::metadata(&other).map_err(|err| err.to_string())?;
            if meta.len() > crate::editor::LARGE_FILE {
                return Err(format!("{other_name} is too large to compare."));
            }
            let theirs = std::fs::read_to_string(&other)
                .map_err(|_| format!("{other_name} is not a text file in UTF-8."))?;
            Ok(crate::diff_view::patch_of(&name, &theirs, &mine))
        });
        Self::show_patch(title, work, window, cx);
    }

    /// Two texts, compared in the background, then shown in the diff dialog.
    fn compare_texts(
        &mut self,
        title: String,
        name: String,
        old: String,
        new: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let work =
            cx.background_spawn(async move { Ok(crate::diff_view::patch_of(&name, &old, &new)) });
        Self::show_patch(title, work, window, cx);
    }

    fn show_patch(
        title: String,
        work: Task<Result<String, String>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        cx.spawn_in(window, async move |_, cx| {
            let result = work.await;
            _ = cx.update(|window, cx| match result {
                Ok(patch) => crate::diff_view::open(title, &patch, window, cx),
                Err(err) => window.push_notification(err, cx),
            });
        })
        .detach();
    }

    /// A path as the project names it.
    fn rel_name(&self, path: &Path) -> String {
        path.strip_prefix(&self.root)
            .unwrap_or(path)
            .to_string_lossy()
            .replace('\\', "/")
    }

    fn show_git_blame(
        &mut self,
        path: PathBuf,
        line: Option<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.editor.update(cx, |editor, cx| {
            editor.autosave(crate::editor::SaveKind::Auto, window, cx)
        });
        let work = cx.background_spawn(async move {
            let (top, rel) = Self::repo_path(&path)
                .ok_or_else(|| "This file is not in a git repository.".to_string())?;
            let lines = git::blame(&top, &rel)?;
            Ok::<_, String>((top, rel, lines))
        });
        cx.spawn_in(window, async move |_, cx| {
            let result = work.await;
            _ = cx.update(|window, cx| match result {
                Ok((top, rel, lines)) => crate::blame_view::open(top, rel, lines, line, window, cx),
                Err(err) => window.push_notification(err, cx),
            });
        })
        .detach();
    }

    /// Runs a git command in the background and reports how it went.
    fn run_git(
        &mut self,
        what: &'static str,
        f: impl FnOnce(&Path) -> Result<String, String> + Send + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.run_git_then(what, f, |_, _, _, _| {}, window, cx);
    }

    /// [`Self::run_git`], then `then` with whether git succeeded.
    fn run_git_then(
        &mut self,
        what: &'static str,
        f: impl FnOnce(&Path) -> Result<String, String> + Send + 'static,
        then: impl FnOnce(&mut Self, bool, &mut Window, &mut Context<Self>) + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.editor.update(cx, |editor, cx| {
            editor.autosave(crate::editor::SaveKind::Auto, window, cx)
        });
        self.message = Some(format!("{what}…").into());
        cx.notify();
        let root = self.root.clone();
        let work = cx.background_spawn(async move { f(&root) });
        self._background
            .push(cx.spawn_in(window, async move |this, cx| {
                let result = work.await;
                _ = this.update_in(cx, |this, window, cx| {
                    this.message = None;
                    let ok = result.is_ok();
                    match result {
                        Ok(message) => {
                            if !message.is_empty() {
                                window.push_notification(message, cx);
                            }
                        }
                        Err(err) => window.push_notification(format!("{what} failed: {err}"), cx),
                    }
                    then(this, ok, window, cx);
                    this.refresh_git(cx);
                    this.reload_tasks(cx);
                    this.project.update(cx, |project, cx| project.refresh(cx));
                    cx.notify();
                });
            }));
    }

    /// A checkbox of the Git tool window: stage or unstage, saved first.
    fn git_index(
        &mut self,
        paths: Vec<String>,
        stage: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.editor.update(cx, |editor, cx| {
            editor.autosave(crate::editor::SaveKind::Auto, window, cx)
        });
        let root = self.root.clone();
        let work = cx.background_spawn(async move {
            // `git status` names files from the repository's top folder,
            // which is above the project when it is a part of a repository.
            let top = git::toplevel(&root).unwrap_or(root);
            if stage {
                git::stage(&top, &paths)
            } else {
                git::unstage(&top, &paths)
            }
        });
        self._background
            .push(cx.spawn_in(window, async move |this, cx| {
                let result = work.await;
                _ = this.update_in(cx, |this, window, cx| {
                    if let Err(err) = result {
                        window.push_notification(format!("Git: {err}"), cx);
                    }
                    this.git_panel
                        .update(cx, |panel, cx| panel.finished(false, window, cx));
                    this.refresh_tree_git(cx);
                });
            }));
    }

    fn git_commit(
        &mut self,
        message: String,
        amend: bool,
        push: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.run_git_then(
            if amend { "Amending" } else { "Committing" },
            move |root| git::commit(root, &message, amend),
            move |this, ok, window, cx| {
                this.git_panel
                    .update(cx, |panel, cx| panel.finished(ok, window, cx));
                if ok && push {
                    this.git_push(window, cx);
                }
            },
            window,
            cx,
        );
    }

    /// Push and Pull run in a terminal tab: passwords, key passphrases and
    /// host-key questions are asked there, and Ctrl+C stops them.
    fn git_terminal(
        &mut self,
        name: &str,
        command: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.allowed("Git", window, cx) {
            return;
        }
        self.editor.update(cx, |editor, cx| {
            editor.autosave(crate::editor::SaveKind::Auto, window, cx)
        });
        let root = self.root.clone();
        self.bottom_open = true;
        self.bottom_tool = BottomTool::Terminal;
        self.terminal.update(cx, |terminal, cx| {
            terminal.run_task(name, command, Some(root), window, cx)
        });
        cx.notify();
    }

    fn git_push(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let command = git::push_command(
            self.branches.iter().find(|b| b.current),
            git::push_remote(&self.remotes),
        );
        self.git_terminal("Git: Push", &command, window, cx);
    }

    fn on_git_push(&mut self, _: &GitPush, window: &mut Window, cx: &mut Context<Self>) {
        self.git_push(window, cx);
    }

    fn on_git_pull(&mut self, _: &GitPull, window: &mut Window, cx: &mut Context<Self>) {
        self.git_terminal("Git: Pull", "git pull", window, cx);
    }

    /// Ctrl+K: the Git tool window, with the commit message to write.
    fn on_git_commit(&mut self, _: &GitCommit, window: &mut Window, cx: &mut Context<Self>) {
        self.bottom_open = true;
        self.bottom_tool = BottomTool::Git;
        self.git_panel.update(cx, |panel, cx| {
            panel.refresh(cx);
            panel.focus_message(window, cx);
        });
        cx.notify();
    }

    fn switch_branch(&mut self, branch: Branch, window: &mut Window, cx: &mut Context<Self>) {
        let all = self.branches.clone();
        let all: Vec<Branch> = all.iter().cloned().collect();
        self.run_git(
            "Switching branch",
            move |root| git::switch(root, &branch, &all),
            window,
            cx,
        );
    }

    fn on_new_branch(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let input = cx.new(|cx| InputState::new(window, cx).placeholder("feature/name"));
        let field = input.clone();
        let this = cx.entity().downgrade();
        let submit = {
            let input = input.clone();
            move |window: &mut Window, cx: &mut App| -> bool {
                let name = input.read(cx).value().trim().to_string();
                if name.is_empty() || name.contains(char::is_whitespace) {
                    return false;
                }
                _ = this.update(cx, |ws, cx| {
                    ws.run_git(
                        "Creating branch",
                        move |root| git::create_branch(root, &name),
                        window,
                        cx,
                    )
                });
                true
            }
        };
        // Enter in the field confirms through the dialog, whose own Enter is
        // its OK button: see `ProjectPanel::prompt_name`.
        let from = self.branch.clone().unwrap_or_default();
        window.open_dialog(cx, move |dialog, _, _| {
            let submit = submit.clone();
            dialog
                .title(format!("New Branch from {from}"))
                .w(px(420.))
                .child(Input::new(&input))
                .button_props(
                    gpui_kit::component::dialog::DialogButtonProps::default()
                        .show_cancel(true)
                        .on_ok(move |_, window, cx| submit(window, cx)),
                )
        });
        // After the dialog is open: it gives the focus back, on closing, to what
        // had it when it opened, which must not be its own field.
        field.update(cx, |state, cx| state.focus(window, cx));
    }

    /// `git remote add`, and if asked the current branch's first push there.
    fn on_add_remote(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        use gpui_kit::component::checkbox::Checkbox;
        let taken = self.remotes.clone();
        let suggested = if taken.iter().any(|r| r == "origin") {
            ""
        } else {
            "origin"
        };
        let name = cx.new(|cx| InputState::new(window, cx).default_value(suggested));
        let url = cx.new(|cx| {
            InputState::new(window, cx).placeholder("git@github.com:owner/repo.git or https://…")
        });
        let field = url.clone();
        let push = Rc::new(std::cell::Cell::new(false));
        let branch = self.branch.clone();
        let this = cx.entity().downgrade();
        let submit = {
            let (name, url, push) = (name.clone(), url.clone(), push.clone());
            move |window: &mut Window, cx: &mut App| -> bool {
                let remote = name.read(cx).value().trim().to_string();
                let address = url.read(cx).value().trim().to_string();
                let problem = if !git::valid_remote_name(&remote) {
                    Some("A remote's name is letters, digits, dots, dashes and underscores.")
                } else if taken.contains(&remote) {
                    Some("This repository has a remote by that name.")
                } else if address.is_empty() || address.contains(char::is_whitespace) {
                    Some("Give the repository's URL, as its website shows it for cloning.")
                } else {
                    None
                };
                if let Some(problem) = problem {
                    window.push_notification(problem, cx);
                    return false;
                }
                let push = push.get();
                _ = this.update(cx, |ws, cx| {
                    let (remote2, address) = (remote.clone(), address.clone());
                    ws.run_git_then(
                        "Adding the remote",
                        move |root| git::add_remote(root, &remote2, &address),
                        move |ws, ok, window, cx| {
                            if ok && push {
                                let command = format!(
                                    "git push -u {} HEAD",
                                    crate::terminal::shell_quote(&remote)
                                );
                                ws.git_terminal("Git: Push", &command, window, cx);
                            }
                        },
                        window,
                        cx,
                    )
                });
                true
            }
        };
        // An alert, for its Add and Cancel buttons: a plain dialog has none.
        window.open_alert_dialog(cx, move |dialog, _, cx| {
            let submit = submit.clone();
            let muted = cx.theme().muted_foreground;
            let flag = push.clone();
            let label = match &branch {
                Some(branch) => format!("Push {branch} there now, and track it"),
                None => "Push the current branch there now, and track it".to_string(),
            };
            dialog
                .title("Add Remote")
                .width(px(520.))
                .child(
                    v_flex()
                        .gap_2()
                        .child(div().text_sm().text_color(muted).child("Name"))
                        .child(Input::new(&name))
                        .child(div().text_sm().text_color(muted).child("URL"))
                        .child(Input::new(&url))
                        .child(
                            Checkbox::new("add-remote-push")
                                .label(label)
                                .checked(flag.get())
                                .small()
                                .on_click(move |checked, window, _| {
                                    flag.set(*checked);
                                    window.refresh();
                                }),
                        ),
                )
                .confirm()
                .ok_text("Add")
                .on_ok(move |_, window, cx| submit(window, cx))
        });
        // After the dialog is open: see `on_new_branch`.
        field.update(cx, |state, cx| state.focus(window, cx));
    }

    fn on_pick_branch(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let items: Vec<PickerItem> = self
            .branches
            .iter()
            .map(|b| PickerItem {
                label: if b.current {
                    format!("{}  ✓", b.name).into()
                } else {
                    b.name.clone().into()
                },
                detail: match (&b.upstream, b.remote) {
                    (_, true) => "remote".into(),
                    (Some(up), _) if !b.track.is_empty() => format!("{up}, {}", b.track).into(),
                    (Some(up), _) => up.clone().into(),
                    (None, _) => "local".into(),
                },
                highlights: Vec::new(),
                pick: Pick::Branch(b.name.clone()),
            })
            .collect();
        let source = filtered_source(items);
        search::open_picker(
            "Switch Branch",
            "Branch name",
            "",
            source,
            self.on_pick(cx),
            window,
            cx,
        );
    }

    /// Find Action → Start Coding Agent: the + menu's agents in a picker.
    fn on_pick_agent(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // Look again rather than trust the + menu's list, which may still be
        // loading right after startup.
        let options = crate::agents::Options::from_settings(Settings::global(cx));
        cx.spawn_in(window, async move |this, cx| {
            let agents = cx
                .background_spawn(async move { crate::agents::detect(&options) })
                .await;
            _ = this.update_in(cx, |ws, window, cx| {
                ws.show_agent_picker(&agents, window, cx)
            });
        })
        .detach();
    }

    fn show_agent_picker(
        &mut self,
        agents: &[crate::agents::Agent],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let items: Vec<PickerItem> = agents
            .iter()
            .map(|agent| PickerItem {
                label: agent.name.clone().into(),
                detail: match agent.source {
                    crate::agents::Source::Ollama => format!("Ollama · {}", agent.command).into(),
                    _ => agent.command.clone().into(),
                },
                highlights: Vec::new(),
                pick: Pick::Agent {
                    name: agent.name.clone(),
                    command: agent.command.clone(),
                    env: agent.env.clone(),
                },
            })
            .collect();
        if items.is_empty() {
            window.push_notification(
                "No coding agents found. Add your own in Settings → Coding Agents.",
                cx,
            );
            return;
        }
        let source = filtered_source(items);
        search::open_picker(
            "Start Coding Agent",
            "Agent",
            "",
            source,
            self.on_pick(cx),
            window,
            cx,
        );
    }

    fn render_branch_menu(&self, this: &WeakEntity<Self>) -> Option<impl IntoElement + use<>> {
        let branch = self.branch.clone()?;
        let branches = self.branches.clone();
        let this = this.clone();
        let remote = self.remote.as_ref().map(|r| r.host);
        let has_remote = !self.remotes.is_empty();
        Some(
            Button::new("branch-menu")
                .label(match &self.branch_sync {
                    Some(sync) => format!("{branch}  {sync}"),
                    None => branch.to_string(),
                })
                .icon(IconName::GitBranch)
                .ghost()
                .small()
                .dropdown_caret(true)
                .dropdown_menu_with_anchor(Anchor::TopRight, move |menu, window, cx| {
                    let mut menu = menu
                        .scrollable(true)
                        .min_w(px(280.))
                        .max_h(px(560.))
                        .item(menu_item(&this, "New Branch…", |ws, w, cx| {
                            ws.on_new_branch(w, cx)
                        }))
                        .item(menu_item(&this, "Search Branches…", |ws, w, cx| {
                            ws.on_pick_branch(w, cx)
                        }))
                        .item(menu_item(
                            &this,
                            crate::shortcuts::hint("Commit…", "git-commit", cx),
                            |ws, w, cx| ws.on_git_commit(&GitCommit, w, cx),
                        ))
                        .item(menu_item(
                            &this,
                            crate::shortcuts::hint("Pull", "git-pull", cx),
                            |ws, w, cx| ws.on_git_pull(&GitPull, w, cx),
                        ))
                        .item(menu_item(
                            &this,
                            crate::shortcuts::hint("Push", "git-push", cx),
                            |ws, w, cx| ws.git_push(w, cx),
                        ))
                        .item(menu_item(&this, "Fetch", |ws, w, cx| {
                            ws.run_git("Fetching", git::fetch, w, cx)
                        }))
                        .item(menu_item(
                            &this,
                            crate::shortcuts::hint("Git Log", "toggle-git", cx),
                            |ws, w, cx| ws.on_toggle_git(&ToggleGit, w, cx),
                        ));
                    if let Some(host) = remote {
                        let name = host.name();
                        let page = |label: String, page: RemotePage| {
                            menu_item(&this, label, move |ws, w, cx| {
                                ws.open_remote_page(page, w, cx)
                            })
                        };
                        menu = menu
                            .separator()
                            .item(page(format!("Open on {name}"), RemotePage::Repository))
                            .item(page(
                                format!("Create {} on {name}", host.request_name()),
                                RemotePage::Request,
                            ))
                            .item(page(
                                format!("Open File on {name}"),
                                RemotePage::File { copy: false },
                            ))
                            .item(page(
                                format!("Copy {name} Link to File"),
                                RemotePage::File { copy: true },
                            ));
                    } else if has_remote {
                        menu = menu.separator().item(PopupMenuItem::label(
                            "Remote not known as GitHub, GitLab or Gitea ([git_hosts])",
                        ));
                    } else {
                        menu = menu.separator().item(menu_item(
                            &this,
                            "Add Remote…",
                            |ws, w, cx| ws.on_add_remote(w, cx),
                        ));
                    }
                    menu = menu
                        .separator()
                        .item(PopupMenuItem::label("Local Branches"));
                    for branch in branches.iter().filter(|b| !b.remote).take(40) {
                        let label = if branch.track.is_empty() {
                            branch.name.clone()
                        } else {
                            format!("{}  ({})", branch.name, branch.track)
                        };
                        let target = branch.clone();
                        menu = menu.item(
                            menu_item(&this, label, move |ws, w, cx| {
                                ws.switch_branch(target.clone(), w, cx)
                            })
                            .checked(branch.current),
                        );
                    }
                    let remote: Vec<Branch> =
                        branches.iter().filter(|b| b.remote).cloned().collect();
                    if !remote.is_empty() {
                        let this = this.clone();
                        menu = menu.separator().submenu(
                            format!("Remote Branches  ({})", remote.len()),
                            window,
                            cx,
                            move |sub, _, _| {
                                let mut sub = sub.scrollable(true).min_w(px(260.)).max_h(px(560.));
                                for branch in remote.iter().take(200) {
                                    let target = branch.clone();
                                    sub = sub.item(menu_item(
                                        &this,
                                        branch.name.clone(),
                                        move |ws, w, cx| ws.switch_branch(target.clone(), w, cx),
                                    ));
                                }
                                sub
                            },
                        );
                    }
                    menu
                }),
        )
    }

    /// A page of the repository's website: the branch, a new pull request,
    /// or the active file at its selected lines (opened, or its link copied).
    fn open_remote_page(&mut self, page: RemotePage, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(remote), Some(up)) = (&self.remote, &self.upstream) else {
            window.push_notification(
                if self.upstream.is_some() {
                    "This repository's remote is not on a host known as GitHub, GitLab or \
                     Gitea: name its kind in settings.toml under [git_hosts]."
                } else {
                    "This repository has no remote: Add Remote… in the branch menu sets one."
                },
                cx,
            );
            return;
        };
        let url = match page {
            RemotePage::Repository => match &up.branch {
                Some(branch) => remote.branch(branch),
                None => remote.repository(),
            },
            RemotePage::Request => match &up.branch {
                Some(branch) if *branch != up.base => remote.new_request(branch, &up.base),
                Some(_) => {
                    window.push_notification(
                        format!(
                            "This is the remote's default branch: a {} starts from another branch.",
                            remote.host.request_name()
                        ),
                        cx,
                    );
                    return;
                }
                None => {
                    window.push_notification(
                        "Push the branch first: it is not on the remote yet.",
                        cx,
                    );
                    return;
                }
            },
            RemotePage::File { .. } => {
                let Some((path, lines)) = self.editor.read(cx).active_lines(cx) else {
                    window.push_notification("No file is open.", cx);
                    return;
                };
                let Ok(rel) = path.strip_prefix(&self.root) else {
                    window.push_notification("This file is not in the project.", cx);
                    return;
                };
                let rel = format!("{}{}", up.prefix, rel.to_string_lossy().replace('\\', "/"));
                // Not pushed: the commit, which is there once it is.
                let rev = match &up.branch {
                    Some(branch) => crate::git_remote::Rev::Branch(branch.clone()),
                    None => crate::git_remote::Rev::Commit(up.head.clone()),
                };
                remote.file(&rev, &rel, lines)
            }
        };
        if let RemotePage::File { copy: true } = page {
            cx.write_to_clipboard(ClipboardItem::new_string(url));
            window.push_notification(
                format!("Copied the link to the file on {}.", remote.host.name()),
                cx,
            );
        } else {
            cx.open_url(&url);
        }
    }

    /// The Git tool window, showing only the commits that touched `path`.
    pub(crate) fn show_git_history(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        let rel = path
            .strip_prefix(&self.root)
            .map(|p| p.to_string_lossy().to_string())
            .unwrap_or_default();
        let filter = (!rel.is_empty()).then(|| (rel, path.is_file()));
        self.bottom_open = true;
        self.bottom_tool = BottomTool::Git;
        self.git_panel
            .update(cx, |panel, cx| panel.set_filter(filter, cx));
        cx.notify();
    }

    /// What changed in a file since the last commit.
    pub(crate) fn show_git_diff(
        &mut self,
        path: &Path,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.editor.update(cx, |editor, cx| {
            editor.autosave(crate::editor::SaveKind::Auto, window, cx)
        });
        let rel = path
            .strip_prefix(&self.root)
            .unwrap_or(path)
            .to_string_lossy()
            .to_string();
        let untracked = git::is_untracked(&self.root, &rel);
        match git::worktree_patch(&self.root, &rel, untracked) {
            Ok(patch) => crate::diff_view::open(
                format!("{rel}: changes since the last commit"),
                &patch,
                window,
                cx,
            ),
            Err(err) => window.push_notification(err, cx),
        }
    }

    /// Keeps the current content of these files in the local history.
    fn record_history(&mut self, paths: Vec<PathBuf>, cx: &mut Context<Self>) {
        let days = Settings::global(cx).local_history_days;
        if days == 0 || paths.is_empty() {
            return;
        }
        let root = self.root.clone();
        cx.background_spawn(async move {
            for path in paths {
                crate::local_history::record(&root, &path, days);
            }
        })
        .detach();
    }

    /// A .sql tab completes the names of its connection's tables and
    /// columns. Not a large one (it has no completion), and a language
    /// server, when one starts, takes over.
    fn complete_sql(&mut self, id: u64, cx: &mut Context<Self>) {
        let Some((state, path)) = self.editor.read(cx).tab(id).and_then(|tab| {
            tab.language
                .as_ref()
                .is_some_and(|l| l.id == "sql")
                .then(|| (tab.state.clone(), tab.path.clone()))
        }) else {
            return;
        };
        if state.read(cx).lsp().completion_provider.is_none() {
            return;
        }
        let provider = crate::sql_complete::provider(&self.databases, path, cx);
        state.update(cx, |state, _| {
            state.lsp_mut().completion_provider = Some(provider)
        });
    }

    fn tab_path(&self, id: u64, cx: &App) -> Option<PathBuf> {
        self.editor
            .read(cx)
            .tabs()
            .iter()
            .find(|t| t.id == id)
            .map(|t| t.path.clone())
    }

    fn on_toggle_git(&mut self, _: &ToggleGit, window: &mut Window, cx: &mut Context<Self>) {
        let focused = self.git_panel.focus_handle(cx).contains_focused(window, cx);
        if self.bottom_open && self.bottom_tool == BottomTool::Git && focused {
            self.bottom_open = false;
            self.focus_editor(window, cx);
        } else {
            self.bottom_open = true;
            self.bottom_tool = BottomTool::Git;
            self.git_panel.update(cx, |panel, cx| panel.refresh(cx));
            self.git_panel.focus_handle(cx).focus(window, cx);
        }
        cx.notify();
    }

    /// A place chosen in the Problems or the Usages list.
    fn on_locations_event(
        &mut self,
        _: &Entity<LocationsPanel>,
        event: &LocationsEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            LocationsEvent::Open { path, line, column } => {
                self.open_at(&path.clone(), *line, *column, window, cx)
            }
            LocationsEvent::Hide => {
                self.bottom_open = false;
                self.focus_editor(window, cx);
                cx.notify();
            }
        }
    }

    /// The servers reported something else: the Problems list follows,
    /// once they have gone quiet for a moment (a check reports in bursts).
    fn problems_changed(&mut self, cx: &mut Context<Self>) {
        self.problems_refresh = cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(200))
                .await;
            _ = this.update(cx, |this, cx| this.show_problems(cx));
        });
    }

    fn show_problems(&mut self, cx: &mut Context<Self>) {
        let problems = self.lsp.read(cx).problems();
        let errors = problems.iter().filter(|p| p.error).count();
        let mut files: Vec<&Path> = problems.iter().map(|p| p.path.as_path()).collect();
        files.dedup();
        let count = |n: usize, one: &str| match n {
            0 => None,
            1 => Some(format!("1 {one}")),
            n => Some(format!("{n} {one}s")),
        };
        let found: Vec<String> = [
            count(errors, "error"),
            count(problems.len() - errors, "warning"),
        ]
        .into_iter()
        .flatten()
        .collect();
        let title = match count(files.len(), "file") {
            Some(files) => format!("{} in {files}", found.join(", ")),
            None => String::new(),
        };
        let places = problems
            .into_iter()
            .map(|problem| Place {
                path: problem.path,
                line: problem.line,
                column: problem.column,
                text: problem.message,
                mark: if problem.error {
                    Mark::Error
                } else {
                    Mark::Warning
                },
            })
            .collect();
        self.problems_panel
            .update(cx, |panel, cx| panel.set(title, places, cx));
    }

    /// Shows a list of the bottom area with the keyboard in it, or hides
    /// it when it has the keyboard already.
    fn toggle_locations(&mut self, tool: BottomTool, window: &mut Window, cx: &mut Context<Self>) {
        let panel = match tool {
            BottomTool::Usages => self.usages_panel.clone(),
            _ => self.problems_panel.clone(),
        };
        let focused = panel.focus_handle(cx).contains_focused(window, cx);
        if self.bottom_open && self.bottom_tool == tool && focused {
            self.bottom_open = false;
            self.focus_editor(window, cx);
        } else {
            self.bottom_open = true;
            self.bottom_tool = tool;
            if tool == BottomTool::Problems {
                self.show_problems(cx);
            }
            panel.focus_handle(cx).focus(window, cx);
        }
        cx.notify();
    }

    fn on_toggle_problems(
        &mut self,
        _: &ToggleProblems,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.toggle_locations(BottomTool::Problems, window, cx);
    }

    fn on_toggle_usages(&mut self, _: &ToggleUsages, window: &mut Window, cx: &mut Context<Self>) {
        self.toggle_locations(BottomTool::Usages, window, cx);
    }

    fn save_session(&self, cx: &App) {
        let editor = self.editor.read(cx);
        let (split, split_files, split_shown) = editor.split_state();
        let mut session = Session::load();
        session.remember(ProjectSession {
            split,
            split_files,
            split_shown,
            root: self.root.clone(),
            open_files: editor.open_paths(),
            active_file: editor.active_path().map(Path::to_path_buf),
            expanded_dirs: self.project.read(cx).expanded_dirs(),
            breakpoints: debugger::saved_breakpoints(&self.root, cx),
            breakpoint_details: debugger::saved_details(&self.root, cx),
            watches: self.debugger.read(cx).watches(),
            places: editor.places(cx),
            ..Default::default()
        });
        session.save();
    }

    /// A breakpoint changed: tell the debug session and keep it.
    fn breakpoints_changed(&mut self, path: &Path, cx: &mut Context<Self>) {
        self.debugger.read(cx).breakpoints_changed(path, cx);
        let breakpoints = debugger::saved_breakpoints(&self.root, cx);
        let details = debugger::saved_details(&self.root, cx);
        let mut session = Session::load();
        session.update_project(&self.root, |project| {
            project.breakpoints = breakpoints;
            project.breakpoint_details = details;
        });
        session.save();
    }

    // ------------------------------------------------------------ debugging

    /// Shift+F9: the Go test or program at the cursor with Delve, or the
    /// PHP file or test with Xdebug.
    fn on_debug(&mut self, _: &debugger::Debug, window: &mut Window, cx: &mut Context<Self>) {
        if !self.allowed("Debugging", window, cx) {
            return;
        }
        let Some((file, language, text, cursor)) = self.active_context(cx) else {
            window.push_notification("Open a Go or PHP file to debug.", cx);
            return;
        };
        match language.id.as_str() {
            "go" => match debugger::go_target(&self.root, &file, &text, cursor, language.grammar())
            {
                Ok(target) => self.debugger.update(cx, |d, cx| d.debug_go(target, cx)),
                Err(message) => window.push_notification(message, cx),
            },
            "php" => {
                if !self.debugger.update(cx, |d, cx| d.listen(cx)) {
                    return;
                }
                let test = self.context_test_task(run_context::Scope::Cursor, cx);
                let port = self.debugger.read(cx).listening().unwrap_or(9003);
                let task = debugger::php_debug_task(&self.root, &file, test, port);
                self.run_task(task, window, cx);
                self.bottom_open = true;
                self.bottom_tool = BottomTool::Debug;
            }
            _ => window.push_notification("Debugging works for Go (Delve) and PHP (Xdebug).", cx),
        }
        cx.notify();
    }

    fn on_resume(&mut self, _: &debugger::Resume, _: &mut Window, cx: &mut Context<Self>) {
        self.debugger
            .update(cx, |d, cx| d.step(debugger::Command::Resume, cx));
    }

    fn on_step_over(&mut self, _: &debugger::StepOver, _: &mut Window, cx: &mut Context<Self>) {
        self.debugger
            .update(cx, |d, cx| d.step(debugger::Command::StepOver, cx));
    }

    fn on_step_into(&mut self, _: &debugger::StepInto, _: &mut Window, cx: &mut Context<Self>) {
        self.debugger
            .update(cx, |d, cx| d.step(debugger::Command::StepInto, cx));
    }

    fn on_step_out(&mut self, _: &debugger::StepOut, _: &mut Window, cx: &mut Context<Self>) {
        self.debugger
            .update(cx, |d, cx| d.step(debugger::Command::StepOut, cx));
    }

    fn on_stop_debug(&mut self, _: &debugger::StopDebug, _: &mut Window, cx: &mut Context<Self>) {
        self.debugger.update(cx, |d, cx| d.stop(cx));
    }

    fn on_listen_xdebug(
        &mut self,
        _: &debugger::ListenXdebug,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.debugger.update(cx, |d, cx| d.toggle_listening(cx));
        self.bottom_open = true;
        self.bottom_tool = BottomTool::Debug;
        cx.notify();
    }

    /// Ctrl+F8: a breakpoint on the cursor's line.
    fn on_toggle_breakpoint(
        &mut self,
        _: &debugger::ToggleBreakpoint,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(tab) = self.editor.read(cx).active_tab() else {
            return;
        };
        let path = tab.path.clone();
        let row = tab.state.read(cx).cursor_position().line;
        debugger::toggle_breakpoint(&path, row, cx);
        self.breakpoints_changed(&path, cx);
    }

    /// Ctrl+Shift+F8: the condition, hit count and log message of the
    /// breakpoint on the cursor's line (adding one when there is none).
    fn on_edit_breakpoint(
        &mut self,
        _: &debugger::EditBreakpoint,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(tab) = self.editor.read(cx).active_tab() else {
            return;
        };
        let path = tab.path.clone();
        let row = tab.state.read(cx).cursor_position().line;
        let workspace = cx.entity().downgrade();
        let changed = path.clone();
        debugger::edit_breakpoint(path, row, window, cx, move |_, cx| {
            _ = workspace.update(cx, |this, cx| this.breakpoints_changed(&changed, cx));
        });
    }

    /// The selection, or the expression at the caret, becomes a watch in
    /// the Debug window.
    fn on_add_to_watches(
        &mut self,
        _: &debugger::AddToWatches,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(state) = self.text_tab(window, cx).map(|tab| tab.state.clone()) else {
            return;
        };
        let state = state.read(cx);
        let selected = state.selected_value().trim().to_string();
        let expression = if !selected.is_empty() && selected.len() <= 1000 {
            Some(selected)
        } else {
            let text = state.text();
            let cursor = state.cursor();
            let row = text.offset_to_position(cursor).line as usize;
            let start = text.line_start_offset(row);
            let line = text.slice(start..text.line_end_offset(row)).to_string();
            debugger::expression_at(&line, cursor - start)
        };
        let Some(expression) = expression else {
            window.push_notification("Put the caret on a variable, or select an expression.", cx);
            return;
        };
        self.debugger
            .update(cx, |debugger, cx| debugger.add_watch(expression, cx));
        self.bottom_open = true;
        self.bottom_tool = BottomTool::Debug;
        cx.notify();
    }

    fn on_toggle_debug_window(
        &mut self,
        _: &debugger::ToggleDebugWindow,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.bottom_open && self.bottom_tool == BottomTool::Debug {
            self.bottom_open = false;
            self.focus_editor(window, cx);
        } else {
            self.bottom_open = true;
            self.bottom_tool = BottomTool::Debug;
        }
        cx.notify();
    }

    /// Opens a project from this window. A window that shows it already
    /// comes to the front; otherwise `open_project_in` says where it goes.
    pub fn open_project(&mut self, root: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        let root = dunce::canonicalize(&root).unwrap_or(root);
        if root == self.root {
            return;
        }
        if let Some(other) = crate::app_root::window_of(&root, cx) {
            crate::app_root::activate(other, cx);
            return;
        }
        match OpenIn::from_setting(&Settings::global(cx).open_project_in) {
            OpenIn::NewWindow => self.open_in_new_window(Some(root), window, cx),
            OpenIn::CurrentWindow => self.replace_project(root, window, cx),
            OpenIn::Ask => {
                let this = cx.entity().downgrade();
                crate::app_root::ask_where(
                    &root.clone(),
                    &self.project_name.clone(),
                    move |choice, window, cx| {
                        _ = this.update(cx, |ws, cx| match choice {
                            OpenIn::NewWindow => {
                                ws.open_in_new_window(Some(root.clone()), window, cx)
                            }
                            _ => ws.replace_project(root.clone(), window, cx),
                        });
                    },
                    window,
                    cx,
                );
            }
        }
    }

    /// This window shows `root` instead of its project.
    fn replace_project(&mut self, root: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        self.when_left("Open Project", window, cx, move |ws, window, cx| {
            ws.replace_project_now(root.clone(), window, cx)
        });
    }

    fn replace_project_now(&mut self, root: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        self.save_session(cx);
        *self = Self::new(root, window, cx);
        cx.notify();
    }

    /// A window for a project, or for the start screen with `None`.
    fn open_in_new_window(
        &mut self,
        root: Option<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Keep this window's files and session as they are now. The files
        // stay open here: those not saved keep their edits.
        self.editor.update(cx, |editor, cx| {
            editor.autosave(crate::editor::SaveKind::Auto, window, cx)
        });
        self.save_session(cx);
        let near = crate::app_root::bounds_of(window);
        cx.defer(move |cx| {
            let bounds = crate::app_root::next_bounds(Some(near), cx);
            if let Err(err) = crate::app_root::open_window(root, bounds, cx) {
                log::warn!("could not open a window: {err:#}");
            }
        });
    }

    // ------------------------------------------------------------ events

    fn on_project_event(
        &mut self,
        _: &Entity<ProjectPanel>,
        event: &ProjectPanelEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            ProjectPanelEvent::OpenFile(path) => {
                self.open_file(path, window, cx);
            }
            ProjectPanelEvent::GitHistory(path) => self.show_git_history(path.clone(), cx),
            ProjectPanelEvent::GitDiff(path) => self.show_git_diff(&path.clone(), window, cx),
            ProjectPanelEvent::GitRollback(path) => self.on_git_rollback(path.clone(), window, cx),
            ProjectPanelEvent::GitGetFromBranch(path) => {
                self.on_get_from_branch(path.clone(), window, cx)
            }
            ProjectPanelEvent::GitBlame(path) => {
                self.show_git_blame(path.clone(), None, window, cx)
            }
            ProjectPanelEvent::GitResolve(path) => {
                // A folder: its first file in conflict.
                let file = if path.is_dir() {
                    let files = self.editor.read(cx).conflicted_files();
                    files.into_iter().find(|file| file.starts_with(path))
                } else {
                    Some(path.clone())
                };
                match file {
                    Some(file) => self.resolve_conflicts(file, window, cx),
                    None => window.push_notification("No files with merge conflicts there.", cx),
                }
            }
            ProjectPanelEvent::LocalHistory(path) => {
                crate::local_history_view::open(self.root.clone(), path.clone(), window, cx)
            }
            ProjectPanelEvent::OpenInBrowser(path, serve) => {
                self.open_in_browser(path.clone(), *serve, window, cx);
            }
            ProjectPanelEvent::Reformat(path) => {
                self.open_file(&path.clone(), window, cx);
                self.on_format(&crate::lsp::FormatDocument, window, cx);
            }
            ProjectPanelEvent::OpenTerminal(dir) => {
                self.bottom_open = true;
                self.bottom_tool = BottomTool::Terminal;
                let dir = dir.clone();
                self.terminal.update(cx, |terminal, cx| {
                    terminal.new_terminal(Some(dir), None, None, window, cx);
                });
                cx.notify();
            }
            ProjectPanelEvent::FindInFolder(dir) => {
                self.find_in(dir.clone(), String::new(), window, cx);
            }
            ProjectPanelEvent::FilesChanged => {
                self.rescan_files(cx);
            }
            ProjectPanelEvent::Rename {
                from,
                to,
                references,
            } => self.rename_path(from.clone(), to.clone(), *references, window, cx),
        }
    }

    /// Renames or moves a file or folder: the language servers change what
    /// names it first, and its open tabs follow it. With `references`, when
    /// no server changed anything, the places that name it as text are
    /// offered to change too.
    fn rename_path(
        &mut self,
        from: PathBuf,
        to: PathBuf,
        references: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let task = self
            .lsp
            .update(cx, |lsp, cx| lsp.rename_file(from.clone(), to.clone(), cx));
        cx.spawn_in(window, async move |this, cx| {
            let result = task.await;
            _ = this.update_in(cx, |ws, window, cx| match result {
                Ok(summary) => {
                    let open = ws.editor.read(cx).open_paths();
                    ws.editor.update(cx, |editor, cx| {
                        for path in open {
                            if let Some(new) = crate::project_panel::moved(&path, &from, &to) {
                                editor.file_renamed(&path, &new, window, cx);
                            }
                        }
                    });
                    ws.project
                        .update(cx, |project, cx| project.renamed(&from, &to, cx));
                    if summary.edits == 0 && references {
                        ws.offer_reference_update(from.clone(), to.clone(), window, cx);
                    }
                    if summary.edits > 0 {
                        window.push_notification(
                            format!(
                                "Renamed, and {} change{} in {} file{} that name it.",
                                summary.edits,
                                if summary.edits == 1 { "" } else { "s" },
                                summary.files,
                                if summary.files == 1 { "" } else { "s" }
                            ),
                            cx,
                        );
                    }
                }
                Err(err) => {
                    window.push_notification(format!("Could not rename: {err}"), cx);
                    ws.project.update(cx, |project, cx| {
                        project.refresh_paths(&[from.clone(), to.clone()], cx)
                    });
                }
            });
        })
        .detach();
    }

    fn on_editor_event(
        &mut self,
        _: &Entity<EditorPane>,
        event: &EditorPaneEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            EditorPaneEvent::ActiveChanged => {
                self.fire_hooks(crate::hooks::Event::Focus, None, cx);
                self.active_changed(window, cx);
                self.selection_changed(window, cx);
                if Settings::global(cx).select_opened_file
                    && let Some(path) = self.editor.read(cx).active_path().map(Path::to_path_buf)
                {
                    self.project
                        .update(cx, |project, cx| project.follow(&path, cx));
                }
                self.save_session(cx);
            }
            EditorPaneEvent::BreakpointsChanged(path) => {
                self.breakpoints_changed(&path.clone(), cx)
            }
            EditorPaneEvent::FormatAndSave(id) => self.format_and_save(*id, window, cx),
            EditorPaneEvent::ResolveConflicts(path) => {
                self.resolve_conflicts(path.clone(), window, cx)
            }
            EditorPaneEvent::MarkResolved(path) => self.mark_resolved(path.clone(), window, cx),
            EditorPaneEvent::SaveAs(id) => self.save_as(*id, window, cx),
            EditorPaneEvent::Opened(id) => {
                let id = *id;
                self.fire_hooks(crate::hooks::Event::Open, Some(id), cx);
                self.complete_sql(id, cx);
                let editor = self.editor.clone();
                self.lsp
                    .update(cx, |lsp, cx| lsp.did_open(&editor, id, window, cx));
                self.save_session(cx);
                // The version a file had when first opened, to compare later ones with.
                if let Some(path) = self.tab_path(id, cx) {
                    self.record_history(vec![path], cx);
                }
            }
            EditorPaneEvent::Changed(id, edits) => {
                let id = *id;
                self.fire_hooks(crate::hooks::Event::Edit, Some(id), cx);
                let editor = self.editor.clone();
                self.lsp
                    .update(cx, |lsp, cx| lsp.did_change(&editor, id, edits, cx));
            }
            EditorPaneEvent::CaretMoved(id) => {
                let id = *id;
                self.fire_hooks(crate::hooks::Event::Caret, Some(id), cx);
                let editor = self.editor.clone();
                self.lsp
                    .update(cx, |lsp, cx| lsp.signature_help(&editor, id, false, cx));
            }
            EditorPaneEvent::SelectionChanged => self.selection_changed(window, cx),
            EditorPaneEvent::Saved(id, kind) => {
                let (id, kind) = (*id, *kind);
                self.fire_hooks(crate::hooks::Event::Save, Some(id), cx);
                let editor = self.editor.clone();
                self.lsp.update(cx, |lsp, cx| lsp.did_save(&editor, id, cx));
                if let Some(path) = self.tab_path(id, cx) {
                    // Saves while typing pauses would fill the history with
                    // every few seconds of work: one version per 5 minutes.
                    let recent = self
                        .idle_history
                        .get(&path)
                        .is_some_and(|t| t.elapsed() < Duration::from_secs(300));
                    if kind != crate::editor::SaveKind::Idle {
                        self.idle_history.remove(&path);
                        self.record_history(vec![path], cx);
                    } else if !recent {
                        self.idle_history.insert(path.clone(), Instant::now());
                        self.record_history(vec![path], cx);
                    }
                }
                self.load_line_blame(cx);
                let saved = editor
                    .read(cx)
                    .tabs()
                    .iter()
                    .find(|t| t.id == id)
                    .map(|t| t.path.clone());
                let style_file = saved.as_ref().is_some_and(|p| {
                    p.ends_with(crate::code_style::PROJECT_FILE)
                        || p.file_name().is_some_and(|n| n == ".editorconfig")
                });
                if style_file {
                    let settings = Settings::global(cx).clone();
                    self.editor
                        .update(cx, |editor, cx| editor.refresh_styles(&settings, cx));
                }
                let theme_file = saved
                    .as_ref()
                    .is_some_and(|p| p.starts_with(crate::themes::themes_dir()));
                if saved.as_deref() == Some(crate::snippet::path().as_path()) {
                    let problems = crate::snippet::load(cx);
                    if !problems.is_empty() {
                        window.push_notification(problems.join("\n"), cx);
                    }
                }
                if saved.as_deref() == Some(crate::keymap::keymap_path().as_path()) {
                    let problems = crate::keymap::apply(cx);
                    if !problems.is_empty() {
                        window.push_notification(problems.join("\n"), cx);
                    }
                }
                if saved.as_deref() == Some(crate::db::user_config_path().as_path()) {
                    self.databases.update(cx, |panel, cx| panel.refresh(cx));
                }
                if saved.as_deref() == Some(crate::settings::settings_path().as_path())
                    || theme_file
                {
                    self.reload_settings(window, cx);
                }
            }
            EditorPaneEvent::Closed(path) => {
                let path = path.clone();
                self.lsp.update(cx, |lsp, cx| lsp.did_close(&path, cx));
                self.save_session(cx);
                self.selection_changed(window, cx);
                crate::memory::hand_back_soon(cx);
            }
            EditorPaneEvent::RevealInProject(path) => {
                self.left_open = true;
                self.left_tool = LeftTool::Project;
                let path = path.clone();
                self.project
                    .update(cx, |project, cx| project.reveal(&path, cx));
                cx.notify();
            }
        }
    }

    /// The active editor changed: retarget the Structure view, the status
    /// bar and the window title.
    fn active_changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let active = self.editor.read(cx).active_tab().map(|tab| {
            let state = tab.state.clone();
            (state, tab.language.clone(), tab.file_name(), tab.is_large())
        });
        match &active {
            Some((state, language, name, large)) => {
                // A large file's outline would parse all of it at every edit.
                let grammar = language
                    .as_ref()
                    .filter(|_| !large)
                    .map_or("text".to_string(), |l| l.grammar().to_string());
                self.structure.update(cx, |s, cx| {
                    s.set_target(Some((state.clone(), grammar)), window, cx)
                });
                self.active_observer = Some(cx.observe(state, |this, _, cx| {
                    this.structure.update(cx, |s, cx| s.update_current(cx));
                    cx.notify();
                }));
                window.set_window_title(&format!("{} – {name}", self.project_name));
                if let Some(language) = language {
                    let id = language.id.clone();
                    self.docs
                        .update(cx, |docs, cx| docs.set_language_hint(&id, cx));
                    self.load_runtime(&id, cx);
                }
                self.load_line_blame(cx);
            }
            None => {
                self.structure
                    .update(cx, |s, cx| s.set_target(None, window, cx));
                self.active_observer = None;
                window.set_window_title(&format!("{} – {}", self.project_name, crate::APP_TITLE));
            }
        }
        cx.notify();
    }

    // ------------------------------------------------------- notifications

    fn notify_user(&mut self, notice: crate::notifications::Notice, cx: &mut Context<Self>) {
        self.notifications
            .update(cx, |panel, cx| panel.push(notice, cx));
    }

    fn lsp_event(&mut self, event: &crate::lsp::LspEvent, cx: &mut Context<Self>) {
        use crate::notifications::{Level, Notice, NoticeAction};
        let notice = match event {
            crate::lsp::LspEvent::Missing {
                language,
                install,
                hint,
            } => {
                let mut notice = Notice::new(
                    format!("lsp-missing:{language}"),
                    Level::Warning,
                    format!("No language server for {language}"),
                    format!(
                        "Autocomplete, go to definition, find usages and rename need one. {hint}"
                    ),
                );
                if let Some((server, command)) = install {
                    notice = notice.action(
                        format!("Install {server}"),
                        NoticeAction::Run {
                            name: format!("Install {server}"),
                            command: command.clone(),
                        },
                    );
                }
                notice.action("Language Servers", NoticeAction::Action("lsp-status"))
            }
            crate::lsp::LspEvent::Failed { command, reason } => {
                let reason: String = reason.chars().take(400).collect();
                Notice::new(
                    format!("lsp-failed:{command}"),
                    Level::Error,
                    format!("{command} stopped"),
                    reason,
                )
                .action(
                    "Restart Language Servers",
                    NoticeAction::Action("lsp-restart"),
                )
                .action("Language Servers", NoticeAction::Action("lsp-status"))
            }
        };
        self.notify_user(notice, cx);
    }

    /// A task ended: a failure stays in Notifications until it passes again.
    fn task_finished(
        &mut self,
        name: String,
        command: String,
        code: i32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        use crate::notifications::{Level, Notice, NoticeAction};
        // A push or pull moved the branch, or its upstream.
        if name.starts_with("Git: ") {
            self.refresh_git(cx);
        }
        let key = format!("task:{name}");
        if code == 0 {
            self.notifications
                .update(cx, |panel, cx| panel.dismiss(&key, cx));
            // An install from a notification: the server can start now.
            if let Some(server) = name.strip_prefix("Install ") {
                self.notifications.update(cx, |panel, cx| {
                    panel.dismiss(&format!("lsp-failed:{server}"), cx);
                });
                let missing: Vec<String> = crate::languages::Languages::global(cx)
                    .all()
                    .iter()
                    .filter(|l| l.servers.iter().any(|s| s.command == server))
                    .map(|l| format!("lsp-missing:{}", l.display_name()))
                    .collect();
                self.notifications.update(cx, |panel, cx| {
                    for key in &missing {
                        panel.dismiss(key, cx);
                    }
                });
                self.run_action("lsp-restart", window, cx);
                window.push_notification(
                    format!("{server} is installed; language servers restarted."),
                    cx,
                );
            }
            return;
        }
        let notice = Notice::new(
            key,
            Level::Error,
            format!("“{name}” failed"),
            format!("Exit code {code}: {command}"),
        )
        .action("Show Output", NoticeAction::ShowTask(name.clone()))
        .action("Run Again", NoticeAction::Run { name, command });
        self.notify_user(notice, cx);
    }

    fn update_notice(&mut self, cx: &mut Context<Self>) {
        use crate::notifications::{Level, Notice, NoticeAction};
        if let crate::update::Status::Available(release) = crate::update::Updater::status(cx) {
            let key = format!("update:{}", release.version);
            if !self.notifications.read(cx).has(&key) {
                let notice = Notice::new(
                    key,
                    Level::Info,
                    format!("Devixar {} is available", release.version),
                    String::new(),
                )
                .action("Settings → About", NoticeAction::Action("about"));
                self.notify_user(notice, cx);
            }
        }
    }

    pub fn run_notice_action(
        &mut self,
        action: crate::notifications::NoticeAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        use crate::notifications::NoticeAction;
        match action {
            NoticeAction::Run { name, command } => {
                self.bottom_open = true;
                self.bottom_tool = BottomTool::Terminal;
                self.terminal.update(cx, |terminal, cx| {
                    terminal.run_task(&name, &command, None, window, cx)
                });
                cx.notify();
            }
            NoticeAction::Action(id) => self.run_action(id, window, cx),
            NoticeAction::ShowTask(name) => {
                self.bottom_open = true;
                self.bottom_tool = BottomTool::Terminal;
                self.terminal
                    .update(cx, |terminal, cx| terminal.show_tab(&name, window, cx));
                cx.notify();
            }
        }
    }

    fn on_toggle_notifications(
        &mut self,
        _: &ToggleNotifications,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.toggle_right(RightTool::Notifications, window, cx);
    }

    fn on_open_in_browser(
        &mut self,
        _: &OpenInBrowser,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(path) = self.editor.read(cx).active_tab().map(|t| t.path.clone()) {
            self.open_in_browser(path, false, window, cx);
        }
    }

    fn on_preview_in_browser(
        &mut self,
        _: &PreviewInBrowser,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(path) = self.editor.read(cx).active_tab().map(|t| t.path.clone()) {
            self.open_in_browser(path, true, window, cx);
        }
    }

    /// Opens `path` in the default browser: as a file, or (`serve`) from the
    /// preview server, which serves the project and reloads open pages when
    /// files change.
    fn open_in_browser(
        &mut self,
        path: PathBuf,
        serve: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.editor.update(cx, |editor, cx| {
            editor.autosave(crate::editor::SaveKind::Auto, window, cx)
        });
        if !serve {
            cx.open_with_system(&path);
            return;
        }
        if self.preview.is_none() {
            match crate::web_preview::PreviewServer::start(&self.root) {
                Ok(server) => self.preview = Some(server),
                Err(err) => {
                    window.push_notification(format!("Preview in Browser: {err}"), cx);
                    return;
                }
            }
        }
        match self.preview.as_ref().and_then(|server| server.url(&path)) {
            Some(url) => cx.open_url(&url),
            // Outside the project, or hidden: only as a file.
            None => cx.open_with_system(&path),
        }
    }

    fn on_zoom_in(&mut self, _: &ZoomIn, window: &mut Window, cx: &mut Context<Self>) {
        let zoom = crate::themes::zoom_step(Settings::global(cx).zoom, true);
        self.set_zoom(zoom, window, cx);
    }

    fn on_zoom_out(&mut self, _: &ZoomOut, window: &mut Window, cx: &mut Context<Self>) {
        let zoom = crate::themes::zoom_step(Settings::global(cx).zoom, false);
        self.set_zoom(zoom, window, cx);
    }

    fn on_reset_zoom(&mut self, _: &ResetZoom, window: &mut Window, cx: &mut Context<Self>) {
        self.set_zoom(100, window, cx);
    }

    /// Zooms the whole window and keeps the zoom in settings.toml.
    fn set_zoom(&mut self, zoom: u32, window: &mut Window, cx: &mut Context<Self>) {
        if zoom == Settings::global(cx).zoom {
            return;
        }
        match Settings::set("zoom", i64::from(zoom)) {
            Ok(()) => {
                cx.set_global(Settings::load());
                self.apply_settings(window, cx);
            }
            Err(err) => window.push_notification(format!("Zoom: {err}"), cx),
        }
    }

    fn on_toggle_containers(
        &mut self,
        _: &ToggleContainers,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.toggle_right(RightTool::Containers, window, cx);
    }

    fn on_toggle_databases(
        &mut self,
        _: &ToggleDatabases,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.toggle_right(RightTool::Databases, window, cx);
    }

    /// Ctrl+Enter in a .sql file: its selected statements, or the one at
    /// the caret, on the console's connection or the one chosen in the
    /// Databases tool window.
    fn on_run_sql(&mut self, _: &RunSql, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tab) = self.editor.read(cx).active_tab() else {
            return;
        };
        let path = tab.path.clone();
        let (text, selection) = {
            let state = tab.state.read(cx);
            (state.value().to_string(), state.selected_range())
        };
        let statements = crate::databases::statements_to_run(&text, selection);
        let panel = self.databases.read(cx);
        let conn = crate::databases::console_connection(&self.root, &path, panel.connections())
            .or_else(|| panel.active().cloned());
        let Some(conn) = conn else {
            window.push_notification(
                "No database to run on: add one in the Databases tool window.",
                cx,
            );
            self.right = Some(RightTool::Databases);
            cx.notify();
            return;
        };
        self.databases.update(cx, |panel, cx| {
            panel.run_statements(conn, statements, path, window, cx)
        });
    }

    fn on_toggle_agent_sessions(
        &mut self,
        _: &ToggleAgentSessions,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.toggle_right(RightTool::Sessions, window, cx);
    }

    fn on_toggle_agent(&mut self, _: &ToggleAgent, window: &mut Window, cx: &mut Context<Self>) {
        self.toggle_right(RightTool::Agent, window, cx);
    }

    /// Finds the version of `language` the project uses, once.
    fn load_runtime(&mut self, language: &str, cx: &mut Context<Self>) {
        if self.runtimes.contains_key(language) {
            return;
        }
        self.runtimes.insert(language.to_string(), None);
        let (root, id) = (self.root.clone(), language.to_string());
        let work = cx.background_spawn(async move {
            crate::runtimes::declared(&root, &id).or_else(|| crate::runtimes::installed(&id))
        });
        let id = language.to_string();
        self._background.push(cx.spawn(async move |this, cx| {
            let runtime = work.await;
            _ = this.update(cx, |this, cx| {
                this.runtimes.insert(id, runtime);
                cx.notify();
            });
        }));
    }

    /// Reads `git blame` of the active file again, for the status bar.
    fn load_line_blame(&mut self, cx: &mut Context<Self>) {
        let path = self
            .editor
            .read(cx)
            .active_tab()
            .filter(|t| !t.image_only)
            .map(|t| t.path.clone());
        let Some(path) = path.filter(|_| Settings::global(cx).line_blame) else {
            self.line_blame = None;
            return;
        };
        if self.line_blame.as_ref().is_some_and(|(p, _)| *p != path) {
            self.line_blame = None;
        }
        self.blame_task = cx.spawn(async move |this, cx| {
            let work_path = path.clone();
            let lines = cx
                .background_spawn(async move {
                    let (top, rel) = Self::repo_path(&work_path)?;
                    git::blame(&top, &rel).ok()
                })
                .await;
            _ = this.update(cx, |this, cx| {
                this.line_blame = lines.map(|lines| (path, Rc::new(lines)));
                cx.notify();
            });
        });
    }

    /// SchemaStore's catalog: the cached one, downloaded first when there is
    /// none or it is a week old.
    fn load_schemas(&mut self, cx: &mut Context<Self>) {
        if !Settings::global(cx).schema_store {
            self.schemas = None;
            return;
        }
        let work = cx.background_spawn(async move {
            crate::schemas::refresh_if_old();
            crate::schemas::cached()
        });
        self._background.push(cx.spawn(async move |this, cx| {
            let catalog = work.await;
            _ = this.update(cx, |this, cx| {
                this.schemas = catalog.map(Rc::new);
                cx.notify();
            });
        }));
    }

    /// The schema SchemaStore has for a JSON or YAML file.
    fn schema_name(&self, path: &Path, language: &str) -> Option<String> {
        if !matches!(language, "yaml" | "json" | "jsonc") {
            return None;
        }
        let rel = path
            .strip_prefix(&self.root)
            .unwrap_or(path)
            .to_string_lossy();
        self.schemas.as_ref()?.find(&rel).map(|e| e.name.clone())
    }

    /// Files or a folder dropped on the window, from a file manager: the
    /// files open in tabs, a folder opens as a project (after the files: in
    /// this window it replaces the workspace).
    fn on_drop_paths(&mut self, paths: &[PathBuf], window: &mut Window, cx: &mut Context<Self>) {
        let (files, folder) = split_drop(paths);
        if files.len() > MAX_DROPPED_FILES {
            window.push_notification(
                format!(
                    "Opened the first {MAX_DROPPED_FILES} of the {} files dropped.",
                    files.len()
                ),
                cx,
            );
        }
        for file in files.iter().take(MAX_DROPPED_FILES) {
            self.open_file(file, window, cx);
        }
        if let Some(folder) = folder {
            self.open_project(folder, window, cx);
        }
    }

    pub fn open_file(&mut self, path: &Path, window: &mut Window, cx: &mut Context<Self>) {
        self.editor.update(cx, |editor, cx| {
            editor.open(path, window, cx);
        });
    }

    pub fn open_at(
        &mut self,
        path: &Path,
        line: u32,
        column: u32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.editor.update(cx, |editor, cx| {
            editor.open_at(path, line, column, window, cx)
        });
    }

    /// Opens a file in the editor group beside the active one, at a line
    /// when one is given.
    fn open_beside(
        &mut self,
        path: &Path,
        at: Option<(u32, u32)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.editor.update(cx, |editor, cx| {
            editor.open_beside(path, window, cx);
            if let Some((line, column)) = at {
                editor.open_at(path, line, column, window, cx);
            }
        });
    }

    fn focus_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let handle = self.editor.focus_handle(cx);
        handle.focus(window, cx);
    }

    /// Gives the keyboard focus to the editor when the window is left with none.
    ///
    /// A closing dialog hands the focus back itself, to where it was (the terminal,
    /// say), once it has faded out: so this waits for that, and acts only when the
    /// focus is still nowhere.
    fn recover_focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(FOCUS_RECOVERY).await;
            _ = this.update_in(cx, |this, window, cx| {
                let placed = this.focus_handle.contains_focused(window, cx)
                    || window.has_active_dialog(cx)
                    || window.has_active_sheet(cx);
                if !placed {
                    this.focus_editor(window, cx);
                }
            });
        })
        .detach();
    }

    // ------------------------------------------------------ file system

    fn start_watcher(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        use notify::{RecursiveMode, Watcher as _};
        let (tx, rx) = smol::channel::unbounded::<notify::Event>();
        let watcher = notify::recommended_watcher(move |event: notify::Result<notify::Event>| {
            if let Ok(event) = event {
                let _ = tx.try_send(event);
            }
        })
        .map_err(|err| log::warn!("file watcher: {err}"));
        let Ok(mut watcher) = watcher else {
            return;
        };
        // Watching a large tree (node_modules, vendor) takes seconds: it is
        // set up off the UI thread, and the window keeps the watcher after.
        let root = self.root.clone();
        let setup = cx.background_spawn(async move {
            match watcher.watch(&root, RecursiveMode::Recursive) {
                Ok(()) => Some(watcher),
                Err(err) => {
                    log::warn!("watching {}: {err}", root.display());
                    None
                }
            }
        });
        self._background.push(cx.spawn(async move |this, cx| {
            let watcher = setup.await;
            _ = this.update(cx, |this, _| this._watcher = watcher);
        }));
        let task = cx.spawn_in(window, async move |this, cx| {
            while let Ok(first) = rx.recv().await {
                let mut events = vec![first];
                cx.background_executor()
                    .timer(Duration::from_millis(120))
                    .await;
                while let Ok(event) = rx.try_recv() {
                    events.push(event);
                }
                if this
                    .update_in(cx, |this, window, cx| this.on_fs_events(events, window, cx))
                    .is_err()
                {
                    break;
                }
            }
        });
        self._background.push(task);
    }

    fn on_fs_events(
        &mut self,
        events: Vec<notify::Event>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        use notify::EventKind;
        let git_dir = self.root.join(".git");
        let mut changed = Vec::new();
        let mut seen = std::collections::HashSet::new();
        let mut structure_changed = false;
        let mut branch_changed = false;
        let mut git_changed = false;
        for event in events {
            if matches!(event.kind, EventKind::Access(_)) {
                continue;
            }
            let created_or_removed = matches!(
                event.kind,
                EventKind::Create(_)
                    | EventKind::Remove(_)
                    | EventKind::Modify(notify::event::ModifyKind::Name(_))
            );
            for path in event.paths {
                if path.starts_with(&git_dir) {
                    branch_changed |= moves_branches(path.strip_prefix(&git_dir).unwrap_or(&path));
                    git_changed |= !path.starts_with(git_dir.join("objects"));
                    continue;
                }
                // A save's staging file, there for a moment.
                if crate::safe_write::is_staging(&path) {
                    continue;
                }
                // A save puts the new file in the old one's place: a rename
                // onto a file the project has, which adds or removes none.
                structure_changed |=
                    created_or_removed && !(path.is_file() && self.has_file(&path));
                if seen.insert(path.clone()) {
                    changed.push(path);
                }
            }
        }
        if branch_changed {
            self.branch = read_branch(&self.root).map(Into::into);
            self.refresh_git(cx);
            cx.notify();
        } else if git_changed || !changed.is_empty() {
            if self.bottom_open && self.bottom_tool == BottomTool::Git {
                self.git_panel.update(cx, |panel, cx| panel.refresh(cx));
            }
            self.refresh_tree_git(cx);
        }
        if changed.is_empty() {
            return;
        }
        if !changed.is_empty()
            && let Some(preview) = &self.preview
        {
            preview.changed();
        }
        // Changes from outside (a tool in the terminal) go to the local history
        // too, for files the project tracks or has open.
        let open = self.editor.read(cx).open_paths();
        let history: Vec<PathBuf> = changed
            .iter()
            .filter(|path| self.has_file(path) || open.contains(path))
            .cloned()
            .collect();
        // To the language servers: what changed of the project's files.
        let contents: Vec<(PathBuf, lsp_types::FileChangeType)> = history
            .iter()
            .filter(|path| path.is_file())
            .map(|path| (path.clone(), lsp_types::FileChangeType::CHANGED))
            .collect();
        self.lsp.read(cx).files_changed(&contents);
        self.record_history(history, cx);
        self.editor.update(cx, |editor, cx| {
            for path in &changed {
                editor.file_changed_on_disk(path, window, cx);
            }
        });
        if structure_changed {
            self.project
                .update(cx, |project, cx| project.refresh_paths(&changed, cx));
            self.rescan_files(cx);
        }
        // Version files: the status bar's language version may differ now.
        const RUNTIME_FILES: &[&str] = &[
            "composer.json",
            "package.json",
            "go.mod",
            "Cargo.toml",
            "pyproject.toml",
            "Gemfile",
            "pom.xml",
            "config.yaml",
            ".lando.yml",
            ".php-version",
            ".nvmrc",
            ".node-version",
            ".tool-versions",
            ".python-version",
            ".ruby-version",
            ".java-version",
            "rust-toolchain.toml",
            "Package.swift",
        ];
        if changed.iter().any(|p| {
            p.file_name()
                .is_some_and(|n| RUNTIME_FILES.contains(&n.to_string_lossy().as_ref()))
        }) {
            self.runtimes.clear();
            self.active_changed(window, cx);
        }
        let tasks_file = tasks::project_tasks_path(&self.root);
        let docs_file = crate::docs::project_docs_path(&self.root);
        let task_inputs = [
            "package.json",
            "composer.json",
            "Makefile",
            "Cargo.toml",
            "go.mod",
            "justfile",
        ];
        let databases_file = self.root.join(".devixar/databases.toml");
        if changed.iter().any(|p| {
            *p == databases_file
                || p.file_name()
                    .is_some_and(|n| n == ".env" || n == ".env.local")
        }) {
            self.databases.update(cx, |panel, cx| panel.refresh(cx));
        }
        if changed.iter().any(|p| {
            *p == tasks_file
                || *p == docs_file
                || p.file_name()
                    .is_some_and(|n| task_inputs.contains(&n.to_string_lossy().as_ref()))
        }) {
            self.reload_tasks(cx);
        }
    }

    /// Whether `path` is one of the project's files (not ignored).
    fn has_file(&self, path: &Path) -> bool {
        path.strip_prefix(&self.root).is_ok_and(|rel| {
            self.files
                .binary_search_by(|file| file.as_path().cmp(rel))
                .is_ok()
        })
    }

    fn rescan_files(&mut self, cx: &mut Context<Self>) {
        let root = self.root.clone();
        let old = self.files_scanned.then(|| self.files.clone());
        self.scan = cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(200))
                .await;
            let (files, changes) = cx
                .background_spawn(async move {
                    let files = search::scan_files(&root, false);
                    // Files created and deleted, for the language servers;
                    // the first reading has nothing to compare with.
                    let changes = match old {
                        None => Vec::new(),
                        Some(old) => {
                            let (created, deleted) = search::added_and_removed(&old, &files);
                            created
                                .into_iter()
                                .map(|rel| (root.join(rel), lsp_types::FileChangeType::CREATED))
                                .chain(deleted.into_iter().map(|rel| {
                                    (root.join(rel), lsp_types::FileChangeType::DELETED)
                                }))
                                .collect()
                        }
                    };
                    (Arc::new(files), changes)
                })
                .await;
            _ = this.update(cx, |this, cx| {
                this.files = files;
                this.files_scanned = true;
                this.lsp.read(cx).files_changed(&changes);
            });
        });
    }

    fn reload_tasks(&mut self, cx: &mut Context<Self>) {
        let root = self.root.clone();
        let extension_tasks = crate::extensions::Extensions::global(cx).tasks.clone();
        let task = cx.spawn(async move |this, cx| {
            let (mut tasks, frameworks) = cx
                .background_spawn(async move {
                    (
                        tasks::detect(&root),
                        crate::frameworks::detect_project(&root),
                    )
                })
                .await;
            tasks.extend(extension_tasks);
            _ = this.update(cx, |this, cx| {
                let project = crate::docs::ProjectDocs::load(&this.root);
                let mut docsets = project.docsets;
                for docset in frameworks.iter().flat_map(|f| f.docsets()) {
                    if !docsets.iter().any(|d| d == docset) {
                        docsets.push(docset.to_string());
                    }
                }
                let mut web = project.web;
                web.extend(
                    frameworks
                        .iter()
                        .flat_map(|f| crate::docs::framework_web(*f)),
                );
                this.docs
                    .update(cx, |docs, cx| docs.set_project_docs(docsets, web, cx));
                this.frameworks = frameworks;
                this.bind_task_keys(&tasks, cx);
                this.tasks = Rc::new(tasks);
                cx.notify();
            });
        });
        self._background.push(task);
    }

    fn bind_task_keys(&self, tasks: &[TaskDef], cx: &mut App) {
        let predicate: Option<Rc<KeyBindingContextPredicate>> =
            KeyBindingContextPredicate::parse(CONTEXT).ok().map(Rc::new);
        let bindings: Vec<KeyBinding> = tasks
            .iter()
            .filter_map(|task| {
                let key = task.key.as_deref()?;
                KeyBinding::load(
                    key,
                    Box::new(RunNamedTask {
                        name: task.name.clone(),
                    }),
                    predicate.clone(),
                    false,
                    None,
                    cx,
                )
                .map_err(|err| log::warn!("task {}: key {key}: {err:?}", task.name))
                .ok()
            })
            .collect();
        cx.bind_keys(bindings);
    }

    // ------------------------------------------------------------ tasks

    pub fn run_task(&mut self, task: TaskDef, window: &mut Window, cx: &mut Context<Self>) {
        if !self.allowed("Running a task", window, cx) {
            return;
        }
        // Save before running.
        self.editor.update(cx, |editor, cx| {
            editor.autosave(crate::editor::SaveKind::Auto, window, cx)
        });
        self.bottom_open = true;
        self.bottom_tool = BottomTool::Terminal;
        let cwd = task.cwd_path(&self.root);
        self.terminal.update(cx, |terminal, cx| {
            terminal.run_task(&task.name, &task.command, Some(cwd), window, cx);
        });
        self.message = Some(format!("Ran “{}”", task.name).into());
        self.last_task = Some(task);
        cx.notify();
    }

    fn current_file_task(&self, cx: &App) -> Option<TaskDef> {
        let tab = self.editor.read(cx).active_tab()?;
        let language = tab.language.as_ref()?;
        let command = tasks::run_file_command(language, &tab.path, &self.root)?;
        Some(TaskDef {
            name: format!("Run {}", tab.file_name()),
            command,
            cwd: tab
                .path
                .parent()
                .and_then(|d| d.strip_prefix(&self.root).ok())
                .map(|d| d.to_string_lossy().to_string()),
            group: language.display_name().to_string(),
            key: None,
            kind: TaskKind::Run,
            languages: vec![language.id.clone()],
        })
    }

    /// The active file, its language and the cursor, for picking tasks.
    fn active_context(
        &self,
        cx: &App,
    ) -> Option<(PathBuf, Arc<crate::languages::LanguageDef>, String, usize)> {
        let tab = self.editor.read(cx).active_tab()?;
        let language = tab.language.clone()?;
        let state = tab.state.read(cx);
        Some((
            tab.path.clone(),
            language,
            state.value().to_string(),
            state.cursor(),
        ))
    }

    fn context_test_task(&self, scope: run_context::Scope, cx: &App) -> Option<TaskDef> {
        let (file, language, text, cursor) = self.active_context(cx)?;
        let ctx = run_context::FileContext {
            root: &self.root,
            file: &file,
            text: &text,
            cursor,
            language: &language.id,
            grammar: language.grammar(),
        };
        run_context::test_task(&ctx, scope)
    }

    /// The task of `kind` that fits the active file best: one in the
    /// folder holding the file (the deepest such folder wins), then one for
    /// the file's language. Without a file, the project root's.
    fn best_task(&self, kind: TaskKind, cx: &App) -> Option<TaskDef> {
        let tab = self.editor.read(cx).active_tab();
        let active = tab.map(|t| (t.path.as_path(), t.language.as_ref().map(|l| l.id.as_str())));
        tasks::best_task(&self.tasks, kind, &self.root, active).cloned()
    }

    /// Whether the last task still fits: it ran in a folder that holds the
    /// active file (or the project root).
    fn last_task_fits(&self, cx: &App) -> Option<TaskDef> {
        let task = self.last_task.clone()?;
        let Some(tab) = self.editor.read(cx).active_tab() else {
            return Some(task);
        };
        tab.path
            .starts_with(task.cwd_path(&self.root))
            .then_some(task)
    }

    fn on_build(&mut self, _: &Build, window: &mut Window, cx: &mut Context<Self>) {
        match self.best_task(TaskKind::Build, cx) {
            Some(task) => self.run_task(task, window, cx),
            None => self.on_run_task(&RunTask, window, cx),
        }
    }

    /// Shift+F10: the last task again while it fits the active file, else
    /// the run task for the file's folder and language, else the file.
    fn on_rerun(&mut self, _: &RerunTask, window: &mut Window, cx: &mut Context<Self>) {
        let task = self
            .last_task_fits(cx)
            .or_else(|| self.best_task(TaskKind::Run, cx))
            .or_else(|| self.current_file_task(cx));
        match task {
            Some(task) => self.run_task(task, window, cx),
            None => self.on_run_task(&RunTask, window, cx),
        }
    }

    /// Ctrl+F5: exactly the last task.
    fn on_rerun_last(&mut self, _: &RerunLast, window: &mut Window, cx: &mut Context<Self>) {
        match self.last_task.clone() {
            Some(task) => self.run_task(task, window, cx),
            None => self.on_rerun(&RerunTask, window, cx),
        }
    }

    fn on_run_current_file(
        &mut self,
        _: &RunCurrentFile,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match self.current_file_task(cx) {
            Some(task) => self.run_task(task, window, cx),
            None => window.push_notification("No run command for this file type.", cx),
        }
    }

    /// Ctrl+Shift+F10: the test at the cursor, the file's tests, or the file.
    fn on_run_context(&mut self, _: &RunContext, window: &mut Window, cx: &mut Context<Self>) {
        if self.editor.read(cx).active_has_preview() {
            self.editor
                .update(cx, |editor, cx| editor.show_preview(window, cx));
            return;
        }
        match self.context_test_task(run_context::Scope::Cursor, cx) {
            Some(task) => self.run_task(task, window, cx),
            None => self.on_run_current_file(&RunCurrentFile, window, cx),
        }
    }

    fn on_run_file_tests(&mut self, _: &RunFileTests, window: &mut Window, cx: &mut Context<Self>) {
        match self.context_test_task(run_context::Scope::File, cx) {
            Some(task) => self.run_task(task, window, cx),
            None => window.push_notification("No tests found for this file.", cx),
        }
    }

    fn on_run_project_tests(
        &mut self,
        _: &RunProjectTests,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match self.best_task(TaskKind::Test, cx) {
            Some(task) => self.run_task(task, window, cx),
            None => {
                window.push_notification("No test task found. Add one in .devixar/tasks.toml.", cx)
            }
        }
    }

    fn on_run_named(&mut self, action: &RunNamedTask, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(task) = self.tasks.iter().find(|t| t.name == action.name).cloned() {
            self.run_task(task, window, cx);
        }
    }

    /// Opens the project's code style file, creating it from a template.
    pub(crate) fn edit_project_code_style(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let path = self.root.join(crate::code_style::PROJECT_FILE);
        if !path.exists() {
            let _ = std::fs::create_dir_all(path.parent().unwrap_or(&self.root));
            let _ = std::fs::write(&path, crate::code_style::project_template(&self.root));
        }
        self.open_file(&path, window, cx);
    }

    fn rename_project(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let this = cx.entity().downgrade();
        let root = self.root.clone();
        crate::welcome::rename_dialog(
            root.clone(),
            move |window, cx| {
                _ = this.update(cx, |ws, cx| {
                    ws.project_name = Session::load().display_name(&root).into();
                    window.set_window_title(&format!("{} – {}", ws.project_name, crate::APP_TITLE));
                    cx.notify();
                });
            },
            window,
            cx,
        );
    }

    /// Reads the project again from disk: files, tree, tasks, git, and the
    /// language servers' indexes.
    fn reindex_project(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.rescan_files(cx);
        self.project.update(cx, |project, cx| project.refresh(cx));
        self.reload_tasks(cx);
        self.refresh_git(cx);
        let settings = Settings::global(cx).clone();
        self.editor
            .update(cx, |editor, cx| editor.refresh_styles(&settings, cx));
        self.run_action("lsp-restart", window, cx);
        window.push_notification("Reindexing the project…", cx);
    }

    fn close_project(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.when_left("Close Project", window, cx, |ws, _, cx| {
            ws.save_session(cx);
            cx.emit(WorkspaceEvent::CloseProject);
        });
    }

    /// Saves every modified file, then runs `proceed`, which leaves the
    /// project (closes it, or opens another in this window). Files that
    /// could not be saved, and programs still running in the terminal, are
    /// asked about first: `proceed` loses their edits and ends them.
    fn when_left(
        &mut self,
        what: &'static str,
        window: &mut Window,
        cx: &mut Context<Self>,
        proceed: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) {
        let unsaved = self.save_all(window, cx);
        let busy = self.terminal.read(cx).busy_tabs(cx);
        if unsaved.is_empty() && busy.is_empty() {
            proceed(self, window, cx);
            return;
        }
        let (weak, proceed) = (cx.entity().downgrade(), Rc::new(proceed));
        window.open_alert_dialog(cx, move |alert, _, _| {
            let (weak, proceed) = (weak.clone(), proceed.clone());
            leave_alert(alert, &unsaved, &busy, what).on_ok(move |_, window, cx| {
                _ = weak.update(cx, |ws, cx| proceed(ws, window, cx));
                true
            })
        });
    }

    /// Saves every modified file but those that changed or were deleted on
    /// disk while edited here: the names of the files left unsaved.
    pub fn save_all(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Vec<String> {
        self.editor
            .update(cx, |editor, cx| editor.save_all(window, cx))
    }

    fn on_edit_tasks(&mut self, _: &EditTasks, window: &mut Window, cx: &mut Context<Self>) {
        let path = tasks::project_tasks_path(&self.root);
        if !path.exists() {
            let _ = std::fs::create_dir_all(path.parent().unwrap_or(&self.root));
            let _ = std::fs::write(&path, tasks::SAMPLE_TASKS_FILE);
        }
        self.open_file(&path, window, cx);
    }

    // ------------------------------------------------------------ pickers

    fn on_pick(&self, cx: &mut Context<Self>) -> search::OnPick {
        let this = cx.entity().downgrade();
        Rc::new(move |pick, secondary, window, cx| {
            _ = this.update(cx, |this, cx| match pick {
                // Ctrl+Enter, or a click with Ctrl: beside the file shown.
                Pick::File(path) if secondary => this.open_beside(&path, None, window, cx),
                Pick::Location { path, line, column } if secondary => {
                    this.open_beside(&path, Some((line, column)), window, cx)
                }
                pick => this.handle_pick(pick, window, cx),
            });
        })
    }

    fn handle_pick(&mut self, pick: Pick, window: &mut Window, cx: &mut Context<Self>) {
        match pick {
            Pick::File(path) => self.open_file(&path, window, cx),
            Pick::Location { path, line, column } => self.open_at(&path, line, column, window, cx),
            Pick::Task { name, command, cwd } => {
                let task = self
                    .tasks
                    .iter()
                    .find(|t| t.name == name && t.command == command)
                    .cloned();
                let task = task.unwrap_or_else(|| TaskDef {
                    name,
                    command,
                    cwd: cwd.and_then(|c| {
                        c.strip_prefix(&self.root)
                            .ok()
                            .map(|p| p.to_string_lossy().to_string())
                    }),
                    group: String::new(),
                    key: None,
                    kind: tasks::TaskKind::Other,
                    languages: Vec::new(),
                });
                self.run_task(task, window, cx);
            }
            Pick::Action(id) => self.run_action(id, window, cx),
            Pick::Branch(name) => {
                if let Some(branch) = self.branches.iter().find(|b| b.name == name).cloned() {
                    self.switch_branch(branch, window, cx);
                }
            }
            Pick::Terminal => self.on_new_terminal(&NewTerminal, window, cx),
            Pick::Agent { name, command, env } => {
                let agent = crate::agents::Agent {
                    name,
                    command,
                    source: crate::agents::Source::Settings,
                    env,
                };
                self.bottom_open = true;
                self.bottom_tool = BottomTool::Terminal;
                self.terminal
                    .update(cx, |terminal, cx| terminal.start_agent(&agent, window, cx));
                cx.notify();
            }
            Pick::GetFromBranch { reference, path } => {
                self.get_from_branch(reference, path, window, cx)
            }
            Pick::SyntaxTheme(name) => {
                if let Err(err) = Settings::set("syntax_theme", name) {
                    window.push_notification(format!("Could not save the setting: {err}"), cx);
                }
                self.reload_settings(window, cx);
            }
            Pick::Encoding { encoding, save } => self.editor.update(cx, |editor, cx| {
                if save {
                    editor.save_with_encoding(encoding, window, cx)
                } else {
                    editor.reopen_with_encoding(encoding, window, cx)
                }
            }),
            Pick::LineEndings(crlf) => self
                .editor
                .update(cx, |editor, cx| editor.set_line_endings(crlf, window, cx)),
            Pick::Language(id) => self
                .editor
                .update(cx, |editor, cx| editor.set_language(id.as_deref(), cx)),
            Pick::NewScratch(extension) => self.new_scratch("scratch", &extension, window, cx),
            Pick::Paste(ix) => self.paste_from_history(ix, window, cx),
            Pick::Snippet(prefix) => self
                .editor
                .update(cx, |editor, cx| editor.insert_snippet(&prefix, window, cx)),
        }
    }

    // ------------------------------------------------- what a file is

    /// The picker's rows for `choices`, the one in use marked.
    fn choice_items<T: PartialEq>(
        choices: Vec<(String, String, T)>,
        current: Option<&T>,
        pick: impl Fn(T) -> Pick,
    ) -> Vec<PickerItem> {
        choices
            .into_iter()
            .map(|(label, detail, value)| PickerItem {
                label: if current == Some(&value) {
                    format!("{label}  ✓").into()
                } else {
                    label.into()
                },
                detail: detail.into(),
                highlights: Vec::new(),
                pick: pick(value),
            })
            .collect()
    }

    /// The active text file's tab, or a word that there is none.
    fn text_tab<'a>(
        &self,
        window: &mut Window,
        cx: &'a mut App,
    ) -> Option<&'a crate::editor::EditorTab> {
        if self
            .editor
            .read(cx)
            .active_tab()
            .is_none_or(|tab| tab.image_only)
        {
            window.push_notification("Open a text file first.", cx);
            return None;
        }
        self.editor.read(cx).active_tab()
    }

    /// Reopen with Encoding and Save with Encoding: the encodings to pick.
    fn pick_encoding(&mut self, save: bool, window: &mut Window, cx: &mut Context<Self>) {
        use crate::editor::encoding::FileEncoding;
        let Some(tab) = self.text_tab(window, cx) else {
            return;
        };
        let current = tab.encoding;
        let choices = FileEncoding::choices()
            .into_iter()
            .filter(|(_, encoding)| save || !encoding.is_marked_utf8())
            .map(|(label, encoding)| (label.to_string(), String::new(), encoding))
            .collect();
        let mut items = Self::choice_items(choices, Some(&current), |encoding| Pick::Encoding {
            encoding,
            save,
        });
        items.push(PickerItem {
            label: if save {
                "Read the file in another encoding instead…"
            } else {
                "Save the file in another encoding instead…"
            }
            .into(),
            detail: "".into(),
            highlights: Vec::new(),
            pick: Pick::Action(if save {
                "reopen-with-encoding"
            } else {
                "save-with-encoding"
            }),
        });
        search::open_picker(
            if save {
                "Save with Encoding"
            } else {
                "Reopen with Encoding"
            },
            "Encoding",
            "",
            filtered_source(items),
            self.on_pick(cx),
            window,
            cx,
        );
    }

    fn pick_line_endings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tab) = self.text_tab(window, cx) else {
            return;
        };
        let current = tab.crlf;
        let choices = vec![
            ("LF".to_string(), "Linux, macOS, git".to_string(), false),
            ("CRLF".to_string(), "Windows".to_string(), true),
        ];
        let items = Self::choice_items(choices, Some(&current), Pick::LineEndings);
        search::open_picker(
            "Line Endings",
            "LF or CRLF",
            "",
            filtered_source(items),
            self.on_pick(cx),
            window,
            cx,
        );
    }

    fn pick_language(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tab) = self.text_tab(window, cx) else {
            return;
        };
        let current = tab.language.as_ref().map(|language| language.id.clone());
        let path = tab.path.clone();
        let by_name = crate::languages::Languages::global(cx)
            .for_path(&path)
            .map_or("Plain Text".to_string(), |l| l.display_name().to_string());
        let mut choices: Vec<(String, String, Option<String>)> =
            crate::languages::Languages::global(cx)
                .all()
                .iter()
                .map(|language| {
                    (
                        language.display_name().to_string(),
                        extensions_note(language),
                        Some(language.id.clone()),
                    )
                })
                .collect();
        choices.sort_by_key(|(name, _, _)| name.to_lowercase());
        let mut items = vec![PickerItem {
            label: format!("By the file's name: {by_name}").into(),
            detail: "".into(),
            highlights: Vec::new(),
            pick: Pick::Language(None),
        }];
        items.extend(Self::choice_items(choices, Some(&current), Pick::Language));
        search::open_picker(
            "Language of This File",
            "Language",
            "",
            filtered_source(items),
            self.on_pick(cx),
            window,
            cx,
        );
    }

    // ------------------------------------------- scratch files, Save As

    fn on_new_untitled_file(
        &mut self,
        _: &NewUntitledFile,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.new_scratch("untitled", "txt", window, cx);
    }

    fn new_scratch(
        &mut self,
        stem: &str,
        extension: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match crate::scratch::create(stem, extension) {
            Ok(path) => self.open_file(&path, window, cx),
            Err(err) => window.push_notification(format!("Could not make the file: {err}"), cx),
        }
    }

    /// New Scratch File: asks for the language, the active file's first.
    fn on_new_scratch_file(
        &mut self,
        _: &NewScratchFile,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let here = self
            .editor
            .read(cx)
            .active_tab()
            .and_then(|tab| tab.language.as_ref().map(|language| language.id.clone()));
        let mut languages: Vec<(bool, String, String)> = crate::languages::Languages::global(cx)
            .all()
            .iter()
            .filter_map(|language| {
                let extension = language.extensions.first()?;
                Some((
                    Some(&language.id) != here.as_ref(),
                    language.display_name().to_string(),
                    extension.clone(),
                ))
            })
            .collect();
        languages.push((true, "Plain Text".to_string(), "txt".to_string()));
        languages.sort_by_key(|(other, name, _)| (*other, name.to_lowercase()));
        let items: Vec<PickerItem> = languages
            .into_iter()
            .map(|(_, name, extension)| PickerItem {
                label: name.into(),
                detail: format!("scratch.{extension}").into(),
                highlights: Vec::new(),
                pick: Pick::NewScratch(extension),
            })
            .collect();
        search::open_picker(
            "New Scratch File",
            "Language",
            "",
            filtered_source(items),
            self.on_pick(cx),
            window,
            cx,
        );
    }

    /// Scratch Files: the files kept outside projects, the latest first.
    fn on_scratch_files(&mut self, _: &ScratchFiles, window: &mut Window, cx: &mut Context<Self>) {
        let files = crate::scratch::list();
        if files.is_empty() {
            window.push_notification("No scratch files yet: New Scratch File makes one.", cx);
            return;
        }
        let items: Vec<PickerItem> = files
            .into_iter()
            .map(|path| PickerItem {
                label: path
                    .file_name()
                    .map(|name| name.to_string_lossy().to_string())
                    .unwrap_or_default()
                    .into(),
                detail: std::fs::metadata(&path)
                    .and_then(|meta| meta.modified())
                    .ok()
                    .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
                    .map(|since| git::ago(since.as_secs() as i64))
                    .unwrap_or_default()
                    .into(),
                highlights: Vec::new(),
                pick: Pick::File(path),
            })
            .collect();
        search::open_picker(
            "Scratch Files",
            "File name",
            "",
            filtered_source(items),
            self.on_pick(cx),
            window,
            cx,
        );
    }

    fn on_save_as(&mut self, _: &SaveAs, window: &mut Window, cx: &mut Context<Self>) {
        match self.editor.read(cx).active_tab().map(|tab| tab.id) {
            Some(id) => self.save_as(id, window, cx),
            None => window.push_notification("Open a file first.", cx),
        }
    }

    /// Save As: asks where the tab's file goes, in the system's dialog, or
    /// in a field where there is none.
    fn save_as(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        let Some(path) = self.tab_path(id, cx) else {
            return;
        };
        // A scratch file's own folder is not where it is wanted.
        let dir = path
            .parent()
            .filter(|_| !crate::scratch::is_scratch(&path))
            .unwrap_or(&self.root)
            .to_path_buf();
        let name = path
            .file_name()
            .map(|name| name.to_string_lossy().to_string())
            .unwrap_or_default();
        let chosen = cx.prompt_for_new_path(&dir, Some(&name));
        cx.spawn_in(window, async move |this, cx| {
            let chosen = chosen.await;
            _ = this.update_in(cx, |this, window, cx| match chosen {
                Ok(Ok(Some(new))) => this.save_tab_as(id, &new, window, cx),
                Ok(Ok(None)) => {}
                _ => this.type_save_as(id, dir.join(name), window, cx),
            });
        })
        .detach();
    }

    fn type_save_as(
        &mut self,
        id: u64,
        suggested: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let this = cx.entity().downgrade();
        let root = self.root.clone();
        search::prompt_text(
            "Save As",
            suggested.to_string_lossy().to_string(),
            window,
            cx,
            move |value, window, cx| {
                let new = typed_path(&root, &value);
                // After the dialog has closed: it takes the focus back.
                let this = this.clone();
                window.defer(cx, move |window, cx| {
                    _ = this.update(cx, |this, cx| this.save_tab_as(id, &new, window, cx));
                });
                true
            },
        );
    }

    fn save_tab_as(&mut self, id: u64, new: &Path, window: &mut Window, cx: &mut Context<Self>) {
        let saved = self
            .editor
            .update(cx, |editor, cx| editor.save_as(id, new, window, cx));
        if saved {
            self.project.update(cx, |project, cx| project.refresh(cx));
            self.focus_editor(window, cx);
        }
    }

    fn on_go_to_file(&mut self, _: &GoToFile, window: &mut Window, cx: &mut Context<Self>) {
        self.go_to_file("", window, cx);
    }

    /// Go to File, starting with `query`.
    fn go_to_file(&mut self, query: &str, window: &mut Window, cx: &mut Context<Self>) {
        let on_pick = self.on_pick(cx);
        self.pick_file("Go to File", query, on_pick, window, cx);
    }

    /// The Go to File list, for any use of the file picked.
    fn pick_file(
        &mut self,
        title: &'static str,
        query: &str,
        on_pick: search::OnPick,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let files = self.files.clone();
        let root = self.root.clone();
        let recent = self.recent_items(cx);
        let include = Rc::new(std::cell::Cell::new(false));
        // With the ignored files: read once, when first asked for, and
        // kept only while the picker is open.
        let all: Arc<std::sync::OnceLock<Arc<Vec<PathBuf>>>> = Arc::default();
        let source: search::Source = Rc::new({
            let include = include.clone();
            move |query: String, cx: &mut App| {
                if query.trim().is_empty() {
                    return Task::ready(recent.clone());
                }
                let (files, all, include) = (files.clone(), all.clone(), include.get());
                let root = root.clone();
                cx.background_spawn(async move {
                    let files = if include {
                        all.get_or_init(|| Arc::new(search::scan_files(&root, true)))
                            .clone()
                    } else {
                        files
                    };
                    let (line, column) = search::parse_line_suffix(&query);
                    search::fuzzy_files(&files, &query, 100)
                        .into_iter()
                        .map(|(rel, hl)| search::file_item(&root, &rel, hl, line, column))
                        .collect()
                })
            }
        });
        search::open_picker_with(
            title,
            "File name, path or file:line",
            query,
            source,
            on_pick,
            Some(search::PickerToggle {
                label: "Include ignored files",
                on: include,
            }),
            window,
            cx,
        );
    }

    fn recent_items(&self, cx: &App) -> Vec<PickerItem> {
        let editor = self.editor.read(cx);
        let active = editor.active_path().map(Path::to_path_buf);
        editor
            .recent_files()
            .iter()
            .filter(|p| Some(*p) != active.as_ref() && p.exists())
            .map(|path| {
                let rel = path.strip_prefix(&self.root).unwrap_or(path);
                search::file_item(&self.root, rel, Vec::new(), None, None)
            })
            .collect()
    }

    /// Ctrl+Tab: a quick press goes back to the file used before; held,
    /// it lists the recent ones.
    fn on_switch_file(&mut self, _: &SwitchFile, window: &mut Window, cx: &mut Context<Self>) {
        let items = self.recent_items(cx);
        search::open_switcher(
            "Switch File",
            "Filter recent files",
            filtered_source(items),
            self.on_pick(cx),
            window,
            cx,
        );
    }

    fn on_recent_files(&mut self, _: &RecentFiles, window: &mut Window, cx: &mut Context<Self>) {
        let items = self.recent_items(cx);
        let source = filtered_source(items);
        search::open_picker(
            "Recent Files",
            "Filter recent files",
            "",
            source,
            self.on_pick(cx),
            window,
            cx,
        );
    }

    fn on_find_in_files(&mut self, _: &FindInFiles, window: &mut Window, cx: &mut Context<Self>) {
        let selection = self
            .editor
            .read(cx)
            .active_tab()
            .map(|tab| tab.state.read(cx).selected_value().to_string())
            .filter(|s| !s.is_empty() && !s.contains('\n'))
            .unwrap_or_default();
        self.find_in(self.root.clone(), selection, window, cx);
    }

    /// Ctrl+Shift+V: the texts copied or cut lately, to paste one.
    fn on_paste_from_history(
        &mut self,
        _: &PasteFromHistory,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.text_tab(window, cx).is_none() {
            return;
        }
        let entries = cx
            .try_global::<crate::clipboard_history::ClipboardHistory>()
            .map(|history| history.entries().to_vec())
            .unwrap_or_default();
        if entries.is_empty() {
            window.push_notification(
                "Nothing copied yet: texts you copy or cut in the editor show here.",
                cx,
            );
            return;
        }
        let items = entries
            .iter()
            .enumerate()
            .map(|(ix, text)| {
                let (label, detail) = crate::clipboard_history::label(text);
                PickerItem {
                    label: label.into(),
                    detail: detail.into(),
                    highlights: Vec::new(),
                    pick: Pick::Paste(ix),
                }
            })
            .collect();
        search::open_picker(
            "Paste from History",
            "Copied text",
            "",
            filtered_source(items),
            self.on_pick(cx),
            window,
            cx,
        );
    }

    /// The snippets of the open file's language, to insert one at the caret.
    fn on_insert_snippet(
        &mut self,
        _: &InsertSnippet,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(tab) = self.text_tab(window, cx) else {
            return;
        };
        let language = tab
            .language
            .as_ref()
            .map(|l| l.id.clone())
            .unwrap_or_default();
        let snippets = cx
            .try_global::<crate::snippet::Library>()
            .map(|library| library.all(&language))
            .unwrap_or_default();
        if snippets.is_empty() {
            window.push_notification(
                "No snippets for this language. Add some in snippets.toml (Find Action: Edit snippets.toml).",
                cx,
            );
            return;
        }
        let items = snippets
            .into_iter()
            .map(|(prefix, def)| PickerItem {
                label: prefix.clone().into(),
                detail: def.description.into(),
                highlights: Vec::new(),
                pick: Pick::Snippet(prefix),
            })
            .collect();
        search::open_picker(
            "Insert Snippet",
            "Type a prefix or description; Tab after a prefix in the editor does the same",
            "",
            filtered_source(items),
            self.on_pick(cx),
            window,
            cx,
        );
    }

    fn paste_from_history(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(text) = cx
            .try_global::<crate::clipboard_history::ClipboardHistory>()
            .and_then(|history| history.entries().get(ix).cloned())
        else {
            return;
        };
        let Some(tab) = self.text_tab(window, cx) else {
            return;
        };
        if tab.read_only {
            window.push_notification("This file is read-only.", cx);
            return;
        }
        let state = tab.state.clone();
        // It is the clipboard again, and first in the list.
        cx.write_to_clipboard(ClipboardItem::new_string(text.clone()));
        crate::clipboard_history::record(cx);
        state.update(cx, |state, cx| {
            state.focus(window, cx);
            state.replace(text, window, cx);
        });
    }

    /// The Search tool window with its Replace row; a selection in the
    /// editor becomes what to look for.
    fn on_replace_in_files(
        &mut self,
        _: &ReplaceInFiles,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let selection = self
            .editor
            .read(cx)
            .active_tab()
            .map(|tab| tab.state.read(cx).selected_value().to_string())
            .filter(|s| !s.is_empty() && !s.contains('\n'));
        self.open_search(window, cx);
        self.tree_search.update(cx, |search, cx| {
            if let Some(selection) = selection {
                search.set_query(&selection, window, cx);
            }
            search.show_replace(window, cx);
        });
    }

    fn find_in(
        &mut self,
        scope: PathBuf,
        query: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let include = Rc::new(std::cell::Cell::new(false));
        let source = search::find_source(scope, search::FindOptions::default(), include.clone());
        search::open_picker_with(
            "Find in Files",
            "Text to find (re: for regex, w: for whole words)",
            &query,
            source,
            self.on_pick(cx),
            Some(search::PickerToggle {
                label: "Include ignored files",
                on: include,
            }),
            window,
            cx,
        );
    }

    fn on_file_structure(
        &mut self,
        _: &FileStructure,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(tab) = self.editor.read(cx).active_tab() else {
            return;
        };
        let grammar = tab
            .language
            .as_ref()
            .map_or("text".to_string(), |l| l.grammar().to_string());
        let text = tab.state.read(cx).value().to_string();
        let path = tab.path.clone();
        let symbols = Rc::new(std::cell::OnceCell::new());
        let source: search::Source = Rc::new(move |query: String, cx: &mut App| {
            let symbols: &Vec<outline::Symbol> =
                symbols.get_or_init(|| outline::outline(&grammar, &text));
            let rope = gpui_kit::component::input::Rope::from(text.as_str());
            let query = query.to_lowercase();
            let items = symbols
                .iter()
                .filter(|s| query.is_empty() || s.name.to_lowercase().contains(&query))
                .map(|s| {
                    let pos = rope.offset_to_position(s.name_start);
                    PickerItem {
                        label: format!(
                            "{}{}",
                            "  ".repeat(if query.is_empty() { s.depth } else { 0 }),
                            s.name
                        )
                        .into(),
                        detail: s.detail.clone().into(),
                        highlights: Vec::new(),
                        pick: Pick::Location {
                            path: path.clone(),
                            line: pos.line,
                            column: pos.character,
                        },
                    }
                })
                .collect();
            let _ = cx;
            Task::ready(items)
        });
        search::open_picker(
            "File Structure",
            "Filter symbols",
            "",
            source,
            self.on_pick(cx),
            window,
            cx,
        );
    }

    /// Go to Symbol: a class, function or method of the whole project by
    /// name. The running language servers are asked; where none knows,
    /// the project's files are read once for as long as the list is open.
    fn on_go_to_symbol(&mut self, _: &GoToSymbol, window: &mut Window, cx: &mut Context<Self>) {
        use crate::symbols::{self, ProjectSymbol};
        let (lsp, root, files) = (self.lsp.clone(), self.root.clone(), self.files.clone());
        let languages = crate::languages::Languages::global(cx).clone();
        let index: Arc<std::sync::OnceLock<Arc<Vec<ProjectSymbol>>>> = Default::default();
        let source: search::Source = Rc::new(move |query: String, cx: &mut App| {
            let query = query.trim().to_string();
            if query.is_empty() {
                return Task::ready(Vec::new());
            }
            let executor = cx.background_executor().clone();
            let (lsp, root, files) = (lsp.clone(), root.clone(), files.clone());
            let (languages, index) = (languages.clone(), index.clone());
            cx.spawn(async move |cx| {
                // Wait for typing to pause; a newer query drops this task.
                executor.timer(Duration::from_millis(150)).await;
                let asked = lsp.read_with(cx, |lsp, cx| lsp.workspace_symbols(&query, cx));
                let mut found = match asked {
                    Some(answer) => answer.await,
                    None => Vec::new(),
                };
                if found.is_empty() {
                    let (root, query) = (root.clone(), query.clone());
                    found = executor
                        .spawn(async move {
                            let all = index
                                .get_or_init(|| Arc::new(symbols::index(&root, &files, &languages)))
                                .clone();
                            symbols::fitting(&all, &query, 300)
                        })
                        .await;
                }
                found
                    .into_iter()
                    .map(|symbol| PickerItem {
                        detail: symbol.detail(&root).into(),
                        highlights: Vec::new(),
                        pick: Pick::Location {
                            path: symbol.path,
                            line: symbol.line,
                            column: symbol.column,
                        },
                        label: symbol.name.into(),
                    })
                    .collect()
            })
        });
        search::open_picker(
            "Go to Symbol",
            "Class, function or method name",
            "",
            source,
            self.on_pick(cx),
            window,
            cx,
        );
    }

    fn on_run_task(&mut self, _: &RunTask, window: &mut Window, cx: &mut Context<Self>) {
        let mut items: Vec<PickerItem> = Vec::new();
        let mut all = Vec::new();
        if let Some(task) = self.current_file_task(cx) {
            all.push(task);
        }
        all.extend(self.tasks.iter().cloned());
        for task in all {
            items.push(PickerItem {
                label: task.name.clone().into(),
                detail: format!("{} · {}", task.group, task.command).into(),
                highlights: Vec::new(),
                pick: Pick::Task {
                    cwd: Some(task.cwd_path(&self.root)),
                    name: task.name,
                    command: task.command,
                },
            });
        }
        let source = filtered_source(items);
        search::open_picker(
            "Run Task",
            "Task name or command",
            "",
            source,
            self.on_pick(cx),
            window,
            cx,
        );
    }

    fn on_find_action(&mut self, _: &FindAction, window: &mut Window, cx: &mut Context<Self>) {
        let mut items: Vec<PickerItem> = ACTIONS
            .iter()
            .map(|(id, label, keys)| PickerItem {
                label: (*label).into(),
                detail: crate::shortcuts::keys_for(id, keys, cx).into(),
                highlights: Vec::new(),
                pick: Pick::Action(id),
            })
            .collect();
        for task in self.tasks.iter() {
            items.push(PickerItem {
                label: format!("Run: {}", task.name).into(),
                detail: task.group.clone().into(),
                highlights: Vec::new(),
                pick: Pick::Task {
                    name: task.name.clone(),
                    command: task.command.clone(),
                    cwd: Some(task.cwd_path(&self.root)),
                },
            });
        }
        let source = filtered_source(items);
        search::open_picker(
            "Find Action",
            "Action or task",
            "",
            source,
            self.on_pick(cx),
            window,
            cx,
        );
    }

    pub(crate) fn run_action(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        match id {
            "open-folder" => self.on_open_folder(&OpenFolder, window, cx),
            "new-project" => self.on_new_project(window, cx),
            "go-to-file" => self.on_go_to_file(&GoToFile, window, cx),
            "recent-files" => self.on_recent_files(&RecentFiles, window, cx),
            "switch-file" => self.on_switch_file(&SwitchFile, window, cx),
            "find-in-files" => self.on_find_in_files(&FindInFiles, window, cx),
            "replace-in-files" => self.on_replace_in_files(&ReplaceInFiles, window, cx),
            "paste-from-history" => self.on_paste_from_history(&PasteFromHistory, window, cx),
            "insert-snippet" => self.on_insert_snippet(&InsertSnippet, window, cx),
            "snippets-file" => {
                let path = crate::snippet::path();
                if !path.exists() {
                    let _ = std::fs::create_dir_all(path.parent().unwrap_or(&path));
                    let _ = std::fs::write(&path, crate::snippet::TEMPLATE);
                }
                self.open_file(&path, window, cx);
            }
            "compare-clipboard" => self.compare_with_clipboard(window, cx),
            "git-resolve" => self.resolve_active_conflicts(window, cx),
            "compare-file" => self.on_compare_with_file(window, cx),
            "file-structure" => self.on_file_structure(&FileStructure, window, cx),
            "go-to-symbol" => self.on_go_to_symbol(&GoToSymbol, window, cx),
            "run-task" => self.on_run_task(&RunTask, window, cx),
            "rerun" => self.on_rerun(&RerunTask, window, cx),
            "run-file" => self.on_run_current_file(&RunCurrentFile, window, cx),
            "rerun-last" => self.on_rerun_last(&RerunLast, window, cx),
            "md-preview" => self
                .editor
                .update(cx, |editor, cx| editor.toggle_preview(window, cx)),
            "run-context" => self.on_run_context(&RunContext, window, cx),
            "run-file-tests" => self.on_run_file_tests(&RunFileTests, window, cx),
            "run-project-tests" => self.on_run_project_tests(&RunProjectTests, window, cx),
            "build" => self.on_build(&Build, window, cx),
            "edit-tasks" => self.on_edit_tasks(&EditTasks, window, cx),
            "toggle-project" => self.on_toggle_project(&ToggleProject, window, cx),
            "toggle-structure" => self.on_toggle_structure(&ToggleStructure, window, cx),
            "toggle-docs" => self.on_toggle_docs(&ToggleDocs, window, cx),
            "toggle-terminal" => self.on_toggle_terminal(&ToggleTerminal, window, cx),
            "toggle-git" => self.on_toggle_git(&ToggleGit, window, cx),
            "toggle-problems" => self.on_toggle_problems(&ToggleProblems, window, cx),
            "toggle-usages" => self.on_toggle_usages(&ToggleUsages, window, cx),
            "show-usages" => {
                self.show_locations(crate::lsp::LocationKind::Usages, false, window, cx)
            }
            "debug" => self.on_debug(&debugger::Debug, window, cx),
            "debug-resume" => self.on_resume(&debugger::Resume, window, cx),
            "step-over" => self.on_step_over(&debugger::StepOver, window, cx),
            "step-into" => self.on_step_into(&debugger::StepInto, window, cx),
            "step-out" => self.on_step_out(&debugger::StepOut, window, cx),
            "debug-stop" => self.on_stop_debug(&debugger::StopDebug, window, cx),
            "edit-breakpoint" => self.on_edit_breakpoint(&debugger::EditBreakpoint, window, cx),
            "add-to-watches" => self.on_add_to_watches(&debugger::AddToWatches, window, cx),
            "toggle-breakpoint" => {
                self.on_toggle_breakpoint(&debugger::ToggleBreakpoint, window, cx)
            }
            "toggle-debug" => self.on_toggle_debug_window(&debugger::ToggleDebugWindow, window, cx),
            "listen-xdebug" => self.on_listen_xdebug(&debugger::ListenXdebug, window, cx),
            "debug-config" => {
                let path = self.root.join(debugger::DEBUG_FILE);
                if !path.exists() {
                    let _ = std::fs::create_dir_all(path.parent().unwrap_or(&self.root));
                    let _ = std::fs::write(&path, DEBUG_TEMPLATE);
                }
                self.open_file(&path, window, cx);
            }
            "git-branches" => self.on_pick_branch(window, cx),
            "git-new-branch" => self.on_new_branch(window, cx),
            "git-fetch" => self.run_git("Fetching", git::fetch, window, cx),
            "git-commit" => self.on_git_commit(&GitCommit, window, cx),
            "git-push" => self.git_push(window, cx),
            "git-pull" => self.on_git_pull(&GitPull, window, cx),
            "new-terminal" => self.on_new_terminal(&NewTerminal, window, cx),
            "new-terminal-or-agent" => {
                self.on_new_terminal_or_agent(&NewTerminalOrAgent, window, cx)
            }
            "toggle-search" => self.open_search(window, cx),
            "toggle-notifications" => {
                self.on_toggle_notifications(&ToggleNotifications, window, cx)
            }
            "toggle-agent-sessions" => {
                self.on_toggle_agent_sessions(&ToggleAgentSessions, window, cx)
            }
            "toggle-agent" => self.on_toggle_agent(&ToggleAgent, window, cx),
            "toggle-databases" => self.on_toggle_databases(&ToggleDatabases, window, cx),
            "run-sql" => self.on_run_sql(&RunSql, window, cx),
            "toggle-containers" => self.on_toggle_containers(&ToggleContainers, window, cx),
            "zoom-in" => self.on_zoom_in(&ZoomIn, window, cx),
            "open-in-browser" => self.on_open_in_browser(&OpenInBrowser, window, cx),
            "preview-in-browser" => self.on_preview_in_browser(&PreviewInBrowser, window, cx),
            "zoom-out" => self.on_zoom_out(&ZoomOut, window, cx),
            "reset-zoom" => self.on_reset_zoom(&ResetZoom, window, cx),
            "find-usages" => {
                self.show_locations(crate::lsp::LocationKind::Usages, true, window, cx)
            }
            "go-to-implementation" => {
                self.show_locations(crate::lsp::LocationKind::Implementations, false, window, cx)
            }
            "go-to-type-declaration" => {
                self.show_locations(crate::lsp::LocationKind::TypeDefinition, false, window, cx)
            }
            "rename-symbol" => self.on_rename_symbol(&crate::editor::RenameSymbol, window, cx),
            "code-actions" => {
                // The menu opens at the cursor, so the editor needs focus.
                self.focus_editor(window, cx);
                window.dispatch_action(Box::new(gpui_kit::component::input::ToggleCodeActions), cx);
            }
            "settings" => self.on_open_settings(&OpenSettings, window, cx),
            "syntax-theme" => self.on_syntax_theme(window, cx),
            "new-theme" => match crate::themes::write_template(cx) {
                Ok(path) => {
                    window.close_dialog(cx);
                    self.open_file(&path, window, cx);
                    window.push_notification("Change the colors and save: the theme applies right away. Pick it in Settings → Appearance → Interface theme.", cx);
                }
                Err(err) => {
                    window.push_notification(format!("Could not write the theme: {err}"), cx)
                }
            },
            "git-rollback-all" => self.on_git_rollback(self.root.clone(), window, cx),
            "git-blame" | "git-rollback" | "git-get-from-branch" => {
                let Some(path) = self.editor.read(cx).active_path().map(Path::to_path_buf) else {
                    window.push_notification("Open a file first.", cx);
                    return;
                };
                match id {
                    "git-blame" => {
                        let line = self
                            .editor
                            .read(cx)
                            .active_tab()
                            .map(|t| t.state.read(cx).cursor_position().line as usize);
                        self.show_git_blame(path, line, window, cx);
                    }
                    "git-rollback" => self.on_git_rollback(path, window, cx),
                    _ => self.on_get_from_branch(path, window, cx),
                }
            }
            "themes-folder" => {
                let dir = crate::themes::themes_dir();
                let _ = std::fs::create_dir_all(&dir);
                cx.open_with_system(&dir);
            }
            "format" => self.on_format(&crate::lsp::FormatDocument, window, cx),
            "parameter-info" => {
                let editor = self.editor.clone();
                if let Some(id) = editor.read(cx).active_tab().map(|t| t.id) {
                    self.lsp
                        .update(cx, |lsp, cx| lsp.signature_help(&editor, id, true, cx));
                }
            }
            "optimize-imports" => {
                self.on_optimize_imports(&crate::editor::OptimizeImports, window, cx)
            }
            "auto-indent" => window.dispatch_action(Box::new(crate::editor::AutoIndentLines), cx),
            "hide-tool-windows" => self.on_hide_tool_windows(&HideToolWindows, window, cx),
            "save-as" => self.on_save_as(&SaveAs, window, cx),
            "new-untitled-file" => self.on_new_untitled_file(&NewUntitledFile, window, cx),
            "new-scratch-file" => self.on_new_scratch_file(&NewScratchFile, window, cx),
            "scratch-files" => self.on_scratch_files(&ScratchFiles, window, cx),
            "scratch-folder" => {
                let dir = crate::scratch::dir();
                let _ = std::fs::create_dir_all(&dir);
                cx.open_with_system(&dir);
            }
            "reopen-with-encoding" => self.pick_encoding(false, window, cx),
            "save-with-encoding" => self.pick_encoding(true, window, cx),
            "line-endings" => self.pick_line_endings(window, cx),
            "change-language" => self.pick_language(window, cx),
            "extensions-folder" => {
                let dir = crate::settings::extensions_dir();
                let _ = std::fs::create_dir_all(&dir);
                cx.open_with_system(&dir);
            }
            "docs-manage" => {
                self.right = Some(RightTool::Docs);
                self.docs
                    .update(cx, |docs, cx| docs.show_manager(window, cx));
                cx.notify();
            }
            "docs-project" => {
                let path = crate::docs::project_docs_path(&self.root);
                if !path.exists() {
                    if let Some(parent) = path.parent() {
                        let _ = std::fs::create_dir_all(parent);
                    }
                    if let Err(err) = std::fs::write(&path, crate::docs::PROJECT_DOCS_TEMPLATE) {
                        window.push_notification(format!("{}: {err}", path.display()), cx);
                        return;
                    }
                }
                self.open_file(&path, window, cx);
            }
            "docs-update" => {
                self.docs.update(cx, |docs, cx| docs.update_all(window, cx));
            }
            "lsp-status" => self.open_settings_at(Page::LanguageServers, window, cx),
            "agent" => self.on_pick_agent(window, cx),
            "mention-in-claude" => self.mention_in_claude(window, cx),
            "shortcuts" => crate::shortcuts::open(window, cx),
            "licenses" => crate::licenses::open(window, cx),
            "check-updates" => {
                crate::update::check(true, cx);
                self.open_settings_at(Page::About, window, cx);
            }
            "agents-settings" => self.open_settings_at(Page::Agents, window, cx),
            "about" => self.open_settings_at(Page::About, window, cx),
            "code-style-settings" => self.open_settings_at(Page::CodeStyle, window, cx),
            "editor-settings" => self.open_settings_at(Page::Editor, window, cx),
            "appearance-settings" => self.open_settings_at(Page::Appearance, window, cx),
            "import-settings" => self.open_settings_at(Page::Import, window, cx),
            "import-projects" => crate::settings_view::import_projects(window, cx),
            "keymap-file" => {
                let path = crate::keymap::keymap_path();
                if !path.exists() {
                    let _ = std::fs::create_dir_all(path.parent().unwrap_or(&path));
                    let _ = std::fs::write(&path, crate::keymap::TEMPLATE);
                }
                self.open_file(&path, window, cx);
            }
            "project-code-style" => self.edit_project_code_style(window, cx),
            "vcs-settings" => self.open_settings_at(Page::VersionControl, window, cx),
            "debugger-settings" => self.open_settings_at(Page::Debugger, window, cx),
            "rename-project" => self.rename_project(window, cx),
            "reindex-project" => self.reindex_project(window, cx),
            "close-project" => self.close_project(window, cx),
            "new-window" => self.open_in_new_window(None, window, cx),
            "refresh-tree" => self.project.update(cx, |project, cx| project.refresh(cx)),
            "search-tree" => self.open_search(window, cx),
            "local-history" => {
                let path = self
                    .editor
                    .read(cx)
                    .active_path()
                    .map(Path::to_path_buf)
                    .unwrap_or_else(|| self.root.clone());
                crate::local_history_view::open(self.root.clone(), path, window, cx);
            }
            "git-file-history" => {
                if let Some(path) = self.editor.read(cx).active_path().map(Path::to_path_buf) {
                    self.show_git_history(path, cx);
                }
            }
            "git-add-remote" => self.on_add_remote(window, cx),
            "setup" => {
                // In a window of its own: this one keeps its project.
                crate::setup::request();
                let near = crate::app_root::bounds_of(window);
                cx.defer(move |cx| {
                    let bounds = crate::app_root::next_bounds(Some(near), cx);
                    if let Err(err) = crate::app_root::open_window(None, bounds, cx) {
                        log::warn!("could not open a window: {err:#}");
                    }
                });
            }
            "git-open-remote" => self.open_remote_page(RemotePage::Repository, window, cx),
            "git-new-request" => self.open_remote_page(RemotePage::Request, window, cx),
            "git-open-file-remote" => {
                self.open_remote_page(RemotePage::File { copy: false }, window, cx)
            }
            "git-copy-file-link" => {
                self.open_remote_page(RemotePage::File { copy: true }, window, cx)
            }
            "git-file-diff" => {
                if let Some(path) = self.editor.read(cx).active_path().map(Path::to_path_buf) {
                    self.show_git_diff(&path, window, cx);
                }
            }
            "extensions" => self.open_settings_at(Page::Extensions, window, cx),
            "keymap" => self.open_settings_at(Page::Keymap, window, cx),
            "docs-settings" => self.open_settings_at(Page::Documentation, window, cx),
            "settings-file" => {
                let path = Settings::ensure_file();
                self.open_file(&path, window, cx);
            }
            "trust-project" if self.trusted => {
                self.message = Some("This project is trusted (Settings → Trusted Projects)".into());
                cx.notify();
            }
            "trust-project" => self.ask_trust(false, None, window, cx),
            "trusted-projects" => self.open_settings_at(Page::TrustedProjects, window, cx),
            "lsp-restart" => {
                // An idle window's servers stay stopped (Restart from the
                // memory window reaches every window).
                if self.lsp.read(cx).is_asleep() && !window.is_window_active() {
                    return;
                }
                self.lsp.update(cx, |lsp, cx| {
                    lsp.restart_all(cx);
                    lsp.wake(cx);
                });
                self.open_documents_on_servers(window, cx);
            }
            "select-in-project" => self.on_select_in_project(&SelectInProject, window, cx),
            // The editor's own commands: they act on the active tab whatever
            // has the focus, which then goes to the editor, unless the command
            // opened a dialog of its own (Go to Line, the save question).
            _ => {
                let ran = self
                    .editor
                    .update(cx, |editor, cx| editor.run_command(id, window, cx));
                if ran && !window.has_active_dialog(cx) {
                    self.focus_editor(window, cx);
                }
            }
        }
    }

    /// Ctrl+Shift+F12: closes the tool windows around the editor, and opens
    /// the same ones again on the next press.
    fn on_hide_tool_windows(
        &mut self,
        _: &HideToolWindows,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.left_open || self.right.is_some() || self.bottom_open {
            self.hidden_tools = Some((self.left_open, self.right, self.bottom_open));
            self.left_open = false;
            self.right = None;
            self.bottom_open = false;
            self.focus_editor(window, cx);
        } else if let Some((left, right, bottom)) = self.hidden_tools.take() {
            self.left_open = left;
            self.right = right;
            self.bottom_open = bottom;
        }
        self.save_session(cx);
        cx.notify();
    }

    fn on_navigate_back(
        &mut self,
        _: &crate::editor::NavigateBack,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.run_action("navigate-back", window, cx);
    }

    fn on_navigate_forward(
        &mut self,
        _: &crate::editor::NavigateForward,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.run_action("navigate-forward", window, cx);
    }

    fn on_reopen_closed_tab(
        &mut self,
        _: &crate::editor::ReopenClosedTab,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.run_action("reopen-closed-tab", window, cx);
    }

    /// Opens every tab's file on its language server, starting the servers
    /// that are needed.
    fn open_documents_on_servers(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let editor = self.editor.clone();
        let ids: Vec<u64> = editor.read(cx).tabs().iter().map(|t| t.id).collect();
        for id in ids {
            self.lsp
                .update(cx, |lsp, cx| lsp.did_open(&editor, id, window, cx));
        }
    }

    /// A window left in the background stops its language servers after
    /// `idle_servers_minutes`, for the memory they hold: rust-analyzer alone
    /// takes gigabytes on a large project. They start again when the window
    /// is back in front.
    fn watch_idle_servers(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if window.is_window_active() {
            self.idle_servers = Task::ready(());
            if self.lsp.read(cx).is_asleep() {
                self.lsp.update(cx, |lsp, cx| lsp.wake(cx));
                self.open_documents_on_servers(window, cx);
            }
            return;
        }
        let minutes = Settings::global(cx).idle_servers_minutes;
        if minutes == 0 {
            self.idle_servers = Task::ready(());
            return;
        }
        self.idle_servers = cx.spawn_in(window, async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_secs(minutes.saturating_mul(60)))
                .await;
            _ = this.update_in(cx, |this, window, cx| {
                // Still in the background, and not turned off meanwhile.
                if !window.is_window_active() && Settings::global(cx).idle_servers_minutes > 0 {
                    this.lsp.update(cx, |lsp, cx| lsp.sleep(cx));
                }
            });
        });
    }

    // ------------------------------------------------------------ panels

    fn on_new_project(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let this = cx.entity().downgrade();
        crate::new_project::dialog(
            move |root, window, cx| {
                _ = this.update(cx, |ws, cx| ws.open_project(root, window, cx));
            },
            window,
            cx,
        );
    }

    fn on_open_folder(&mut self, _: &OpenFolder, window: &mut Window, cx: &mut Context<Self>) {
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
                _ = this.update_in(cx, |this, window, cx| this.open_project(root, window, cx));
            }
        })
        .detach();
    }

    /// Reads settings.toml again; the observer in `new` applies it.
    fn reload_settings(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        cx.set_global(Settings::load());
    }

    fn on_syntax_theme(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let current = Settings::global(cx).syntax_theme.clone();
        let themes = crate::themes::syntax_themes();
        let items: Vec<PickerItem> = crate::themes::choices(&themes)
            .into_iter()
            .map(|(name, detail)| PickerItem {
                label: if name.eq_ignore_ascii_case(&current) {
                    format!("{name}  ✓").into()
                } else {
                    name.clone().into()
                },
                detail: detail.into(),
                highlights: Vec::new(),
                pick: Pick::SyntaxTheme(name),
            })
            .collect();
        let source = filtered_source(items);
        search::open_picker(
            "Syntax Theme",
            "Scheme name",
            "",
            source,
            self.on_pick(cx),
            window,
            cx,
        );
    }

    fn on_open_settings(&mut self, _: &OpenSettings, window: &mut Window, cx: &mut Context<Self>) {
        self.open_settings_at(Page::About, window, cx);
    }

    fn open_settings_at(&mut self, page: Page, window: &mut Window, cx: &mut Context<Self>) {
        crate::settings_view::open(page, cx.entity().downgrade(), window, cx);
    }

    pub(crate) fn project_name(&self) -> &SharedString {
        &self.project_name
    }

    pub(crate) fn lsp(&self) -> &Entity<LspStore> {
        &self.lsp
    }

    /// The programs this window started and what each is, for the memory
    /// indicator.
    pub(crate) fn known_programs(&self, cx: &App) -> crate::memory::Known {
        use crate::memory::Role;
        let servers = self.lsp.read(cx).server_processes();
        let terminals = self.terminal.read(cx).processes(cx);
        crate::memory::Known {
            project: self.project_name.to_string(),
            programs: servers
                .into_iter()
                .map(|(pid, name)| (pid, Role::Server(name)))
                .chain(
                    terminals
                        .into_iter()
                        .map(|(pid, name)| (pid, Role::Terminal(name))),
                )
                .collect(),
        }
    }

    pub(crate) fn docs(&self) -> &Entity<DocsPanel> {
        &self.docs
    }

    pub(crate) fn tasks(&self) -> &Rc<Vec<TaskDef>> {
        &self.tasks
    }

    /// Applies the settings global after it changed: theme, syntax colors,
    /// fonts, and what open editors can change in place.
    fn apply_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.refresh_ide(window, cx);
        let settings = Settings::global(cx).clone();
        crate::themes::apply(&settings, Some(window), cx);
        let problems = cx
            .global_mut::<crate::languages::Languages>()
            .set_associations(&settings.file_associations);
        if !problems.is_empty() {
            window.push_notification(format!("File associations: {}", problems.join("; ")), cx);
        }
        self.editor.update(cx, |editor, cx| {
            editor.apply_settings(&settings, window, cx);
        });
        self.retype_files(window, cx);
        self.project.update(cx, |project, cx| {
            project.set_compact(settings.compact_folders, cx)
        });
        cx.notify();
    }

    /// The open files' languages again, after languages changed (file
    /// associations, extensions): those whose language changed go to that
    /// language's server.
    fn retype_files(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let retyped = self
            .editor
            .update(cx, |editor, cx| editor.update_languages(cx));
        let editor = self.editor.clone();
        for id in retyped {
            self.lsp
                .update(cx, |lsp, cx| lsp.did_open(&editor, id, window, cx));
        }
    }

    fn on_toggle_project(
        &mut self,
        _: &ToggleProject,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let focused = self.project.focus_handle(cx).contains_focused(window, cx);
        if self.left_open && self.left_tool == LeftTool::Project && focused {
            self.left_open = false;
            self.focus_editor(window, cx);
        } else {
            self.left_open = true;
            self.left_tool = LeftTool::Project;
            self.project.focus_handle(cx).focus(window, cx);
        }
        cx.notify();
    }

    /// Alt+3: the Search tool window, in place of the project tree.
    fn on_toggle_search(&mut self, _: &ToggleSearch, window: &mut Window, cx: &mut Context<Self>) {
        let input = self.tree_search.read(cx).input();
        let focused = input.focus_handle(cx).contains_focused(window, cx);
        if self.left_open && self.left_tool == LeftTool::Search && focused {
            self.left_open = false;
            self.focus_editor(window, cx);
            cx.notify();
        } else {
            self.open_search(window, cx);
        }
    }

    fn open_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.left_open = true;
        self.left_tool = LeftTool::Search;
        let input = self.tree_search.read(cx).input();
        input.update(cx, |input, cx| input.focus(window, cx));
        cx.notify();
    }

    fn toggle_right(&mut self, tool: RightTool, window: &mut Window, cx: &mut Context<Self>) {
        let focused = match tool {
            RightTool::Structure => self.structure.focus_handle(cx).contains_focused(window, cx),
            RightTool::Docs => self.docs.focus_handle(cx).contains_focused(window, cx),
            RightTool::Notifications => self
                .notifications
                .focus_handle(cx)
                .contains_focused(window, cx),
            RightTool::Sessions => self
                .agent_sessions
                .focus_handle(cx)
                .contains_focused(window, cx),
            RightTool::Agent => self
                .agent_panel
                .focus_handle(cx)
                .contains_focused(window, cx),
            RightTool::Databases => self.databases.focus_handle(cx).contains_focused(window, cx),
            RightTool::Containers => self
                .containers
                .focus_handle(cx)
                .contains_focused(window, cx),
        };
        if self.right == Some(tool) && focused {
            self.right = None;
            self.focus_editor(window, cx);
        } else {
            self.right = Some(tool);
            match tool {
                RightTool::Structure => {
                    let handle = self.structure.focus_handle(cx);
                    handle.focus(window, cx);
                }
                RightTool::Docs => {
                    let handle = self.docs.focus_handle(cx);
                    handle.focus(window, cx);
                }
                RightTool::Notifications => {
                    let handle = self.notifications.focus_handle(cx);
                    handle.focus(window, cx);
                    self.notifications
                        .update(cx, |panel, cx| panel.mark_read(cx));
                }
                RightTool::Containers => {
                    let handle = self.containers.focus_handle(cx);
                    handle.focus(window, cx);
                }
                RightTool::Databases => {
                    let handle = self.databases.focus_handle(cx);
                    handle.focus(window, cx);
                }
                RightTool::Sessions => {
                    let handle = self.agent_sessions.focus_handle(cx);
                    handle.focus(window, cx);
                    self.agent_sessions
                        .update(cx, |panel, cx| panel.refresh(cx));
                }
                RightTool::Agent => {
                    let handle = self.agent_panel.focus_handle(cx);
                    handle.focus(window, cx);
                    self.agent_panel
                        .update(cx, |panel, cx| panel.shown(window, cx));
                }
            }
        }
        cx.notify();
    }

    fn on_toggle_structure(
        &mut self,
        _: &ToggleStructure,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.toggle_right(RightTool::Structure, window, cx);
    }

    fn on_toggle_docs(&mut self, _: &ToggleDocs, window: &mut Window, cx: &mut Context<Self>) {
        // Look up the word under the cursor, like Quick Documentation.
        let word = self.editor.read(cx).active_tab().and_then(|tab| {
            let state = tab.state.read(cx);
            let selected = state.selected_value().to_string();
            if !selected.is_empty() && !selected.contains('\n') {
                return Some(selected);
            }
            let word = state.text().word_at(state.cursor());
            (!word.trim().is_empty()).then_some(word)
        });
        if self.right != Some(RightTool::Docs)
            && let Some(word) = word
        {
            self.docs
                .update(cx, |docs, cx| docs.search(&word, window, cx));
        }
        self.toggle_right(RightTool::Docs, window, cx);
    }

    fn on_toggle_terminal(
        &mut self,
        _: &ToggleTerminal,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let focused = self.terminal.focus_handle(cx).contains_focused(window, cx);
        if self.bottom_open && self.bottom_tool == BottomTool::Terminal && focused {
            self.bottom_open = false;
            self.focus_editor(window, cx);
        } else {
            self.bottom_open = true;
            self.bottom_tool = BottomTool::Terminal;
            if self.terminal.read(cx).is_empty() {
                self.terminal.update(cx, |terminal, cx| {
                    terminal.new_terminal(None, None, None, window, cx);
                });
            } else {
                let handle = self.terminal.focus_handle(cx);
                handle.focus(window, cx);
            }
        }
        cx.notify();
    }

    /// Ctrl+Shift+T: a picker with a plain terminal first and every coding
    /// agent after it, so an agent starts from the keyboard.
    fn on_new_terminal_or_agent(
        &mut self,
        _: &NewTerminalOrAgent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let agents = self.terminal.read(cx).agents();
        // Right after startup the list may still be loading: look now.
        if agents.is_empty() {
            let options = crate::agents::Options::from_settings(Settings::global(cx));
            cx.spawn_in(window, async move |this, cx| {
                let agents = cx
                    .background_spawn(async move { crate::agents::detect(&options) })
                    .await;
                _ = this.update_in(cx, |ws, window, cx| {
                    ws.show_terminal_or_agent(&agents, window, cx)
                });
            })
            .detach();
            return;
        }
        self.show_terminal_or_agent(&agents, window, cx);
    }

    fn show_terminal_or_agent(
        &mut self,
        agents: &[crate::agents::Agent],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut items = vec![PickerItem {
            label: "Terminal".into(),
            detail: "A shell in the project folder".into(),
            highlights: Vec::new(),
            pick: Pick::Terminal,
        }];
        items.extend(agents.iter().map(|agent| PickerItem {
            label: agent.name.clone().into(),
            detail: match agent.source {
                crate::agents::Source::Ollama => format!("Ollama · {}", agent.command).into(),
                _ => agent.command.clone().into(),
            },
            highlights: Vec::new(),
            pick: Pick::Agent {
                name: agent.name.clone(),
                command: agent.command.clone(),
                env: agent.env.clone(),
            },
        }));
        items.push(PickerItem {
            label: "Configure Agents…".into(),
            detail: "Settings → Coding Agents".into(),
            highlights: Vec::new(),
            pick: Pick::Action("agents-settings"),
        });
        let source = filtered_source(items);
        search::open_picker(
            "New Terminal or Coding Agent",
            "Terminal or agent",
            "",
            source,
            self.on_pick(cx),
            window,
            cx,
        );
    }

    fn on_new_terminal(&mut self, _: &NewTerminal, window: &mut Window, cx: &mut Context<Self>) {
        self.bottom_open = true;
        self.bottom_tool = BottomTool::Terminal;
        self.terminal.update(cx, |terminal, cx| {
            terminal.new_terminal(None, None, None, window, cx);
        });
        cx.notify();
    }

    /// The line under the editor: the folders and the file, then the
    /// symbols around the caret. A folder or the file shows in the project
    /// tree; a symbol moves the caret to its name.
    fn render_breadcrumbs(&self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        if !Settings::global(cx).breadcrumbs {
            return None;
        }
        let tab = self.editor.read(cx).active_tab()?;
        let state = tab.state.clone();
        let path = tab.path.clone();
        let rel = path.strip_prefix(&self.root).ok()?.to_path_buf();
        let crumbs = self.structure.read(cx).crumbs().to_vec();
        let workspace = cx.entity().downgrade();
        let reveal = |target: PathBuf| {
            let workspace = workspace.clone();
            move |_: &ClickEvent, window: &mut Window, cx: &mut App| {
                _ = workspace.update(cx, |this, cx| {
                    this.left_open = true;
                    this.left_tool = LeftTool::Project;
                    this.project
                        .update(cx, |project, cx| project.reveal(&target, cx));
                    this.project.focus_handle(cx).focus(window, cx);
                    cx.notify();
                });
            }
        };
        let (cut, folders) = crumb_folders(&rel, CRUMB_FOLDERS);
        let mut items = Vec::new();
        if cut {
            items.push(BreadcrumbItem::new("…"));
        }
        for folder in folders {
            let label = folder
                .file_name()
                .map(|name| name.to_string_lossy().to_string())
                .unwrap_or_default();
            items.push(BreadcrumbItem::new(label).on_click(reveal(self.root.join(&folder))));
        }
        if let Some(name) = rel.file_name() {
            let name = name.to_string_lossy().to_string();
            items.push(BreadcrumbItem::new(name).on_click(reveal(path.clone())));
        }
        for (name, offset) in crumbs {
            let state = state.clone();
            items.push(BreadcrumbItem::new(name).on_click(move |_, window, cx| {
                state.update(cx, |state, cx| {
                    let position = state.text().offset_to_position(offset);
                    state.set_cursor_position(position, window, cx);
                    state.focus(window, cx);
                });
            }));
        }
        let theme = cx.theme();
        Some(
            div()
                .id("breadcrumbs")
                .flex_none()
                .h(px(24.))
                .px_3()
                .flex()
                .items_center()
                .overflow_hidden()
                .whitespace_nowrap()
                .border_t_1()
                .border_color(theme.border)
                .bg(theme.background)
                .child(Breadcrumb::new().text_xs().children(items)),
        )
    }

    fn on_select_in_project(
        &mut self,
        _: &SelectInProject,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(path) = self.editor.read(cx).active_path().map(Path::to_path_buf) {
            self.left_open = true;
            self.left_tool = LeftTool::Project;
            self.project
                .update(cx, |project, cx| project.reveal(&path, cx));
            self.project.focus_handle(cx).focus(window, cx);
            cx.notify();
        }
    }

    /// Ctrl+Alt+L: the code style's formatter when it has one, else the
    /// language server; with a selection, only the selected lines.
    fn on_format(
        &mut self,
        _: &crate::lsp::FormatDocument,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let editor = self.editor.read(cx);
        let Some(tab) = editor.active_tab() else {
            return;
        };
        let (state, path, style) = (tab.state.clone(), tab.path.clone(), tab.style.clone());
        let rows = editor.selected_rows(cx);
        let options = lsp_types::FormattingOptions {
            tab_size: style.indent_size.unwrap_or(Settings::global(cx).tab_size) as u32,
            insert_spaces: !tab.hard_tabs,
            trim_trailing_whitespace: style.trim_trailing_whitespace,
            insert_final_newline: style.insert_final_newline,
            ..Default::default()
        };
        if let Some(rows) = rows {
            let done = self.lsp.update(cx, |lsp, cx| {
                lsp.format_lines(state.clone(), &path, rows, options.clone(), window, cx)
            });
            if done.is_err() {
                // No range formatting: fix the indentation at least.
                window.dispatch_action(Box::new(crate::editor::AutoIndentLines), cx);
            }
            return;
        }
        match style.formatter.filter(|f| !f.trim().is_empty()) {
            Some(formatter) => {
                let id = tab.id;
                self.run_formatter(formatter, id, path, window, cx)
            }
            None => self
                .lsp
                .update(cx, |lsp, cx| lsp.format(state, &path, options, window, cx)),
        }
    }

    /// Save in a file whose code style reformats on save: the formatter
    /// runs on the saved file; without one the language server formats the
    /// text, which is saved then. Whatever fails, the file is saved.
    fn format_and_save(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        let editor = self.editor.read(cx);
        let Some(tab) = editor.tabs().iter().find(|tab| tab.id == id) else {
            return;
        };
        let (state, path, style) = (tab.state.clone(), tab.path.clone(), tab.style.clone());
        if let Some(formatter) = style.formatter.clone().filter(|f| !f.trim().is_empty()) {
            // The command comes from the code style, maybe the project's own:
            // saved as it is, without asking on every Ctrl+S.
            if !self.trusted {
                self.editor
                    .update(cx, |pane, cx| pane.save_id(id, window, cx));
                self.message =
                    Some("Saved without the formatter: the project is in restricted mode".into());
                cx.notify();
                return;
            }
            self.run_formatter(formatter, id, path, window, cx);
            return;
        }
        let options = lsp_types::FormattingOptions {
            tab_size: style.indent_size.unwrap_or(Settings::global(cx).tab_size) as u32,
            insert_spaces: !tab.hard_tabs,
            trim_trailing_whitespace: style.trim_trailing_whitespace,
            insert_final_newline: style.insert_final_newline,
            ..Default::default()
        };
        let pane = self.editor.downgrade();
        let save = move |window: &mut Window, cx: &mut App| {
            _ = pane.update(cx, |pane, cx| pane.save_id(id, window, cx));
        };
        let asked = self.lsp.update(cx, |lsp, cx| {
            lsp.format_then(state, &path, options, window, cx, save.clone())
        });
        if !asked {
            save(window, cx);
        }
    }

    /// Saves tab `id`, runs the formatter command on its file, and takes
    /// what it wrote as an undoable edit. Not when the save failed (the
    /// command would format what is on disk), nor over edits made while it
    /// ran: the file's banner then asks which to keep.
    fn run_formatter(
        &mut self,
        formatter: String,
        id: u64,
        path: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.allowed("Formatting with a formatter command", window, cx) {
            return;
        }
        let saved = self
            .editor
            .update(cx, |editor, cx| editor.save_id(id, window, cx));
        if !saved.saved() {
            return;
        }
        let before = self.editor.read(cx).text_hash_of(id, cx);
        let root = crate::code_style::project_root(&path, &self.root);
        let tool = formatter
            .split_whitespace()
            .next()
            .unwrap_or_default()
            .to_string();
        self.message = Some(format!("Formatting with {tool}…").into());
        cx.notify();
        let task = cx.spawn_in(window, async move |this, cx| {
            let run_path = path.clone();
            let result = cx
                .background_spawn(async move {
                    crate::code_style::run_formatter(&formatter, &run_path, &root)
                })
                .await;
            _ = this.update_in(cx, |this, window, cx| {
                this.message = None;
                match result {
                    Ok(()) => {
                        let now = this.editor.read(cx).text_hash_of(id, cx);
                        if now.is_some() && now == before {
                            this.editor.update(cx, |editor, cx| {
                                editor.adopt_disk_text(&path, window, cx)
                            });
                        } else if now.is_some() {
                            window.push_notification(
                                format!(
                                    "{} was edited while {tool} ran: its result stays on disk, and the tab asks which to keep.",
                                    path.file_name().unwrap_or_default().to_string_lossy()
                                ),
                                cx,
                            );
                        }
                    }
                    Err(err) => window.push_notification(err, cx),
                }
                cx.notify();
            });
        });
        self._background.push(task);
    }

    fn on_optimize_imports(
        &mut self,
        _: &crate::editor::OptimizeImports,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(tab) = self.editor.read(cx).active_tab() else {
            return;
        };
        let (state, path) = (tab.state.clone(), tab.path.clone());
        self.lsp
            .update(cx, |lsp, cx| lsp.organize_imports(state, &path, window, cx));
    }

    /// The active file, its editor, text and the cursor's byte offset.
    fn cursor(
        &self,
        cx: &App,
    ) -> Option<(
        PathBuf,
        Entity<gpui_kit::component::input::EditorState>,
        gpui_kit::component::input::Rope,
        usize,
    )> {
        let tab = self.editor.read(cx).active_tab()?;
        let state = tab.state.read(cx);
        let text = state.text().clone();
        let offset = text.position_to_offset(&state.cursor_position());
        Some((tab.path.clone(), tab.state.clone(), text, offset))
    }

    /// Shift+F6 in the editor: renames the symbol at the cursor in every file.
    fn on_rename_symbol(
        &mut self,
        _: &crate::editor::RenameSymbol,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((path, _, text, offset)) = self.cursor(cx) else {
            return;
        };
        match self.lsp.read(cx).rename_by(&path) {
            crate::lsp::RenameBy::Server => {}
            crate::lsp::RenameBy::Starting(server) => {
                window.push_notification(
                    format!("{server} is starting: rename again when it is ready."),
                    cx,
                );
                return;
            }
            crate::lsp::RenameBy::Text(reason) => {
                self.rename_by_text(path, text.to_string(), offset, reason, window, cx);
                return;
            }
        }
        let prepare = self.lsp.read(cx).prepare_rename(&path, &text, offset, cx);
        cx.spawn_in(window, async move |this, cx| {
            let result = prepare.await;
            _ = this.update_in(cx, |ws, window, cx| match result {
                Err(err) => window.push_notification(err, cx),
                Ok(None) => window.push_notification("Nothing to rename here.", cx),
                Ok(Some(old)) => {
                    let this = cx.entity().downgrade();
                    let current = old.clone();
                    search::prompt_text(
                        format!("Rename “{old}”"),
                        old,
                        window,
                        cx,
                        move |new_name, window, cx| {
                            if new_name == current {
                                return true;
                            }
                            let (path, text) = (path.clone(), text.clone());
                            _ = this.update(cx, |ws, cx| {
                                let task = ws.lsp.update(cx, |lsp, cx| {
                                    lsp.rename(&path, &text, offset, new_name, cx)
                                });
                                cx.spawn_in(window, async move |_, cx| {
                                    let result = task.await;
                                    _ = cx.update(|window, cx| {
                                        let message = match result {
                                            Ok(s) => format!(
                                                "Renamed: {} change{} in {} file{}.",
                                                s.edits,
                                                if s.edits == 1 { "" } else { "s" },
                                                s.files,
                                                if s.files == 1 { "" } else { "s" }
                                            ),
                                            Err(err) => format!("Rename failed: {err}"),
                                        };
                                        window.push_notification(message, cx);
                                    });
                                })
                                .detach();
                            });
                            true
                        },
                    );
                    let _ = ws;
                }
            });
        })
        .detach();
    }

    /// Alt+F7, Ctrl+Alt+B, Ctrl+Shift+B: usages, implementations or the type
    /// of the symbol at the cursor; one result opens right away.
    /// The usages, implementations or type declarations of the name at the
    /// caret: in a list to choose from, or with `keep` in the Usages tool
    /// window, which stays while one goes through them.
    fn show_locations(
        &mut self,
        kind: crate::lsp::LocationKind,
        keep: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        use crate::lsp::LocationKind;
        let Some((path, _, text, offset)) = self.cursor(cx) else {
            return;
        };
        let word = text
            .word_range(offset)
            .map(|r| text.slice(r).to_string())
            .unwrap_or_default();
        let task = self.lsp.read(cx).locations(kind, &path, &text, offset, cx);
        let root = self.root.clone();
        cx.spawn_in(window, async move |this, cx| {
            let result = task.await;
            _ = this.update_in(cx, |ws, window, cx| {
                let usages = match result {
                    Ok(usages) => usages,
                    Err(err) => {
                        window.push_notification(err, cx);
                        return;
                    }
                };
                let what = match kind {
                    LocationKind::Usages => "usages",
                    LocationKind::Implementations => "implementations",
                    LocationKind::TypeDefinition => "type declaration",
                };
                if usages.is_empty() {
                    window.push_notification(format!("No {what} of “{word}” found."), cx);
                    return;
                }
                if usages.len() == 1 && kind != LocationKind::Usages {
                    let u = &usages[0];
                    ws.open_at(&u.path.clone(), u.line, u.column, window, cx);
                    return;
                }
                let mut files: Vec<&Path> = usages.iter().map(|u| u.path.as_path()).collect();
                files.dedup();
                let title = format!(
                    "{} of “{word}”: {} in {} file{}",
                    match kind {
                        LocationKind::Usages => "Usages",
                        LocationKind::Implementations => "Implementations",
                        LocationKind::TypeDefinition => "Type declarations",
                    },
                    usages.len(),
                    files.len(),
                    if files.len() == 1 { "" } else { "s" }
                );
                if keep {
                    let places = usages
                        .iter()
                        .map(|u| Place {
                            path: u.path.clone(),
                            line: u.line,
                            column: u.column,
                            text: u.preview.trim().to_string(),
                            mark: Mark::None,
                        })
                        .collect();
                    let title = title.strip_prefix("Usages ").unwrap_or(&title).to_string();
                    ws.usages_panel
                        .update(cx, |panel, cx| panel.set(title, places, cx));
                    ws.bottom_open = true;
                    ws.bottom_tool = BottomTool::Usages;
                    ws.usages_panel.focus_handle(cx).focus(window, cx);
                    cx.notify();
                    return;
                }
                let items: Vec<PickerItem> = usages
                    .iter()
                    .map(|u| {
                        let rel = u
                            .path
                            .strip_prefix(&root)
                            .unwrap_or(&u.path)
                            .to_string_lossy()
                            .to_string();
                        PickerItem {
                            label: format!("{rel}:{}", u.line + 1).into(),
                            detail: u.preview.clone().into(),
                            highlights: Vec::new(),
                            pick: Pick::Location {
                                path: u.path.clone(),
                                line: u.line,
                                column: u.column,
                            },
                        }
                    })
                    .collect();
                search::open_picker(
                    title,
                    "Filter",
                    "",
                    filtered_source(items),
                    ws.on_pick(cx),
                    window,
                    cx,
                );
            });
        })
        .detach();
    }

    fn on_focus_editor(&mut self, _: &FocusEditor, window: &mut Window, cx: &mut Context<Self>) {
        self.focus_editor(window, cx);
    }

    // ------------------------------------------------------------ render

    fn tool_header(
        &self,
        id: &'static str,
        title: impl Into<SharedString>,
        cx: &mut Context<Self>,
        on_hide: fn(&mut Self, &mut Window, &mut Context<Self>),
    ) -> impl IntoElement {
        self.tool_header_with(id, title, None, cx, on_hide)
    }

    /// A tool window's header, with buttons of its own before Hide.
    fn tool_header_with(
        &self,
        id: &'static str,
        title: impl Into<SharedString>,
        extra: Option<AnyElement>,
        cx: &mut Context<Self>,
        on_hide: fn(&mut Self, &mut Window, &mut Context<Self>),
    ) -> impl IntoElement {
        let theme = cx.theme();
        h_flex()
            .h(px(30.))
            .flex_none()
            .px_2()
            .justify_between()
            .border_b_1()
            .border_color(theme.border)
            .bg(theme.sidebar)
            .text_sm()
            .font_weight(FontWeight::SEMIBOLD)
            .child(title.into())
            .child(
                h_flex().gap_1().children(extra).child(
                    Button::new(id)
                        .icon(IconName::Minus)
                        .ghost()
                        .xsmall()
                        .tooltip("Hide")
                        .on_click(
                            cx.listener(move |this, _, window, cx| on_hide(this, window, cx)),
                        ),
                ),
            )
    }

    fn render_title_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let this = cx.entity().downgrade();
        let recent: Vec<PathBuf> = Session::load()
            .recent_projects
            .into_iter()
            .filter(|p| *p != self.root && p.exists())
            .take(10)
            .collect();
        let project_menu = Button::new("project-menu")
            .label(self.project_name.clone())
            .ghost()
            .small()
            .dropdown_caret(true)
            .dropdown_menu({
                let this = this.clone();
                move |menu, window, cx| {
                    let item = |label: &str, f: MenuAction| {
                        let this = this.clone();
                        PopupMenuItem::new(label.to_string()).on_click(move |_, window, cx| {
                            let f = f.clone();
                            _ = this.update(cx, |ws, cx| f(ws, window, cx));
                        })
                    };
                    let mut menu = menu
                        .min_w(px(240.))
                        .item(item(
                            "Rename Project…",
                            Rc::new(|ws, w, cx| ws.rename_project(w, cx)),
                        ))
                        .item(item(
                            "Reindex Project",
                            Rc::new(|ws, w, cx| ws.reindex_project(w, cx)),
                        ))
                        .item(item(
                            "Project Code Style…",
                            Rc::new(|ws, w, cx| ws.edit_project_code_style(w, cx)),
                        ))
                        .item(item(
                            "Project Tasks…",
                            Rc::new(|ws, w, cx| ws.on_edit_tasks(&EditTasks, w, cx)),
                        ))
                        .separator()
                        .item(item(
                            "New Project…",
                            Rc::new(|ws, w, cx| ws.on_new_project(w, cx)),
                        ))
                        .item(item(
                            "Open Folder…",
                            Rc::new(|ws, w, cx| ws.on_open_folder(&OpenFolder, w, cx)),
                        ))
                        // The start screen, in a window of its own.
                        .item(item(
                            "Projects…",
                            Rc::new(|ws, w, cx| ws.open_in_new_window(None, w, cx)),
                        ));
                    if !recent.is_empty() {
                        let this = this.clone();
                        let recent = recent.clone();
                        menu = menu.submenu("Recent Projects", window, cx, move |sub, _, _| {
                            let session = Session::load();
                            let mut sub = sub.scrollable(true).max_h(px(480.));
                            for path in &recent {
                                let (path, this) = (path.clone(), this.clone());
                                let label = format!(
                                    "{}   {}",
                                    session.display_name(&path),
                                    crate::projects::tilde(&path)
                                );
                                sub = sub.item(PopupMenuItem::new(label).on_click(
                                    move |_, window, cx| {
                                        _ = this.update(cx, |ws, cx| {
                                            ws.open_project(path.clone(), window, cx)
                                        });
                                    },
                                ));
                            }
                            sub
                        });
                    }
                    menu.item(item(
                        "Close Project",
                        Rc::new(|ws, w, cx| ws.close_project(w, cx)),
                    ))
                }
            });

        let tasks = self.tasks.clone();
        let run_label: SharedString = self
            .last_task
            .as_ref()
            .map(|t| t.name.clone().into())
            .unwrap_or_else(|| "Tasks".into());
        let run_menu = Button::new("run-menu")
            .label(run_label)
            .icon(IconName::SquarePlay)
            .ghost()
            .small()
            .dropdown_caret(true)
            .dropdown_menu_with_anchor(Anchor::TopRight, {
                let this = this.clone();
                move |menu, window, cx| {
                    let mut menu = menu.scrollable(true).min_w(px(260.)).max_h(px(560.));
                    let configure = this.clone();
                    let configure =
                        PopupMenuItem::new("Configure Tasks…").on_click(move |_, window, cx| {
                            _ = configure
                                .update(cx, |ws, cx| ws.open_settings_at(Page::Tasks, window, cx));
                        });
                    if tasks.is_empty() {
                        return menu
                            .item(PopupMenuItem::label("No tasks found"))
                            .separator()
                            .item(configure);
                    }
                    let search = this.clone();
                    menu = menu
                        .item(
                            PopupMenuItem::new(crate::shortcuts::hint(
                                "Search Tasks…",
                                "run-task",
                                cx,
                            ))
                            .on_click(move |_, window, cx| {
                                _ = search
                                    .update(cx, |ws, cx| ws.on_run_task(&RunTask, window, cx));
                            }),
                        )
                        .separator();
                    let mut groups: Vec<(String, Vec<TaskDef>)> = Vec::new();
                    for task in tasks.iter() {
                        match groups.iter_mut().find(|(g, _)| *g == task.group) {
                            Some((_, list)) => list.push(task.clone()),
                            None => groups.push((task.group.clone(), vec![task.clone()])),
                        }
                    }
                    // A long list gets one submenu per group, so it fits the window.
                    let nested = tasks.len() > 20 && groups.len() > 1;
                    for (ix, (group, list)) in groups.into_iter().enumerate() {
                        if nested {
                            let this = this.clone();
                            menu = menu.submenu(
                                format!("{group}  ({})", list.len()),
                                window,
                                cx,
                                move |sub, _, _| {
                                    let mut sub =
                                        sub.scrollable(true).min_w(px(220.)).max_h(px(560.));
                                    for task in &list {
                                        sub = sub.item(task_menu_item(&this, task));
                                    }
                                    sub
                                },
                            );
                        } else {
                            if ix > 0 {
                                menu = menu.separator();
                            }
                            menu = menu.item(PopupMenuItem::label(group));
                            for task in &list {
                                menu = menu.item(task_menu_item(&this, task));
                            }
                        }
                    }
                    menu.separator().item(configure)
                }
            });

        let branch_menu = self.render_branch_menu(&this);
        TitleBar::new().child(
            h_flex()
                .flex_1()
                .h_full()
                .justify_between()
                .pr_2()
                .child(
                    h_flex()
                        .gap_1()
                        .child(
                            h_flex()
                                .gap_1p5()
                                .pl_2()
                                .pr_1()
                                .child(img(crate::assets::LOGO).size(px(18.)).flex_none())
                                .child(
                                    div()
                                        .text_sm()
                                        .font_weight(FontWeight::BOLD)
                                        .child(crate::APP_TITLE),
                                ),
                        )
                        .child(project_menu),
                )
                .child(
                    h_flex()
                        .gap_1()
                        .children(branch_menu)
                        .child(run_menu)
                        .child(
                            Button::new("run-again")
                                .icon(IconName::Play)
                                .ghost()
                                .small()
                                .tooltip_with_action("Run", &RerunTask, Some(CONTEXT))
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.on_rerun(&RerunTask, window, cx)
                                })),
                        )
                        .child(
                            Button::new("build")
                                .icon(IconName::Hammer)
                                .ghost()
                                .small()
                                .tooltip_with_action("Build", &Build, Some(CONTEXT))
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.on_build(&Build, window, cx)
                                })),
                        )
                        .child(
                            Button::new("search")
                                .icon(IconName::Search)
                                .ghost()
                                .small()
                                .tooltip_with_action("Go to File", &GoToFile, Some(CONTEXT))
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.on_go_to_file(&GoToFile, window, cx)
                                })),
                        )
                        .child(
                            Button::new("settings")
                                .icon(IconName::Settings)
                                .ghost()
                                .small()
                                .tooltip_with_action("Settings", &OpenSettings, Some(CONTEXT))
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.on_open_settings(&OpenSettings, window, cx)
                                })),
                        ),
                ),
        )
    }

    fn stripe_button(
        id: &'static str,
        icon: IconName,
        tooltip: &'static str,
        action: &dyn Action,
        on: bool,
        cx: &mut Context<Self>,
        f: fn(&mut Self, &mut Window, &mut Context<Self>),
    ) -> Button {
        Button::new(id)
            .icon(icon)
            .ghost()
            .toggled(on)
            .tooltip_with_action(tooltip, action, Some(CONTEXT))
            .on_click(cx.listener(move |this, _, window, cx| f(this, window, cx)))
    }

    fn render_status_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let restricted = self.restricted_status(cx);
        let theme = cx.theme();
        let mut right = h_flex().gap_3();
        let mut blame_note: Option<(String, String)> = None;
        let mut problem_note: Option<String> = None;
        // An image's size and format are in its own toolbar.
        if let Some(tab) = self.editor.read(cx).active_tab().filter(|t| !t.image_only) {
            let problems = tab.problems(cx);
            problem_note = problems.at_caret;
            if problems.errors + problems.warnings > 0 {
                let count = |n: usize, one: &str| match n {
                    0 => None,
                    1 => Some(format!("1 {one}")),
                    n => Some(format!("{n} {one}s")),
                };
                let label: Vec<String> = [
                    count(problems.errors, "error"),
                    count(problems.warnings, "warning"),
                ]
                .into_iter()
                .flatten()
                .collect();
                right = right.child(
                    div()
                        .id("status-problems")
                        .cursor_pointer()
                        .text_color(if problems.errors > 0 {
                            theme.danger
                        } else {
                            theme.warning
                        })
                        .tooltip(|window, cx| {
                            gpui_kit::component::tooltip::Tooltip::new(format!(
                                "Problems in this file: {} goes to the next one, a click lists the project's ({})",
                                crate::shortcuts::key("next-problem", cx),
                                crate::shortcuts::key("toggle-problems", cx)
                            ))
                            .build(window, cx)
                        })
                        .on_click(cx.listener(|this, _, window, cx| {
                            if !(this.bottom_open && this.bottom_tool == BottomTool::Problems) {
                                this.toggle_locations(BottomTool::Problems, window, cx);
                            }
                        }))
                        .child(label.join(", ")),
                );
            }
            let state = tab.state.read(cx);
            let pos = crate::editor::caret_position(state);
            if let Some((path, lines)) = &self.line_blame
                && *path == tab.path
                && !tab.dirty
                && let Some(line) = lines.get(pos.line as usize)
            {
                blame_note = Some(if line.committed() {
                    (
                        format!("{}, {}", line.author, git::ago(line.time)),
                        line.summary.clone(),
                    )
                } else {
                    ("Not committed yet".to_string(), String::new())
                });
            }
            let runtime = tab
                .language
                .as_ref()
                .and_then(|l| self.runtimes.get(&l.id).cloned().flatten());
            let schema = tab
                .language
                .as_ref()
                .and_then(|l| self.schema_name(&tab.path, &l.id));
            let selected = state.selected_range();
            let mut position = format!("{}:{}", pos.line + 1, pos.character + 1);
            if !selected.is_empty() {
                let chars = state
                    .text()
                    .slice(selected.clone())
                    .to_string()
                    .chars()
                    .count();
                position.push_str(&format!(" ({chars} chars)"));
            }
            let indent = if tab.hard_tabs {
                "Tab".to_string()
            } else {
                format!(
                    "{} spaces",
                    tab.style
                        .indent_size
                        .unwrap_or(Settings::global(cx).tab_size)
                )
            };
            // What the file is, each a click away from changing it.
            let chooser =
                |id: &'static str, label: String, tip: &'static str, action: &'static str| {
                    div()
                        .id(id)
                        .cursor_pointer()
                        .hover(|s| s.text_color(theme.foreground))
                        .tooltip(move |window, cx| {
                            gpui_kit::component::tooltip::Tooltip::new(tip).build(window, cx)
                        })
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.run_action(action, window, cx)
                        }))
                        .child(label)
                };
            let lsp = tab
                .language
                .as_ref()
                .and_then(|l| self.lsp.read(cx).server_label(&l.id));
            right = right
                .child(position)
                .child(chooser(
                    "status-line-endings",
                    if tab.crlf { "CRLF" } else { "LF" }.to_string(),
                    "Line endings: click to change",
                    "line-endings",
                ))
                .child(chooser(
                    "status-encoding",
                    tab.encoding.name(),
                    "Encoding: click to read the file in another, or to save it in another",
                    "reopen-with-encoding",
                ))
                .child(
                    div()
                        .id("status-indent")
                        .cursor_pointer()
                        .hover(|s| s.text_color(theme.foreground))
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.open_settings_at(Page::Editor, window, cx)
                        }))
                        .child(indent),
                )
                .child(chooser(
                    "status-language",
                    tab.language
                        .as_ref()
                        .map_or("Plain Text", |l| l.display_name())
                        .to_string(),
                    "Language: click to change it for this file",
                    "change-language",
                ))
                .when_some(runtime, |this, runtime| {
                    let tip = format!("{}: {}", runtime.label, runtime.source);
                    this.child(
                        div()
                            .id("status-runtime")
                            .tooltip(move |window, cx| {
                                gpui_kit::component::tooltip::Tooltip::new(tip.clone())
                                    .build(window, cx)
                            })
                            .child(runtime.label),
                    )
                })
                .when_some(schema, |this, schema| {
                    this.child(format!("Schema: {schema}"))
                })
                .when_some(lsp, |this, lsp| {
                    this.child(
                        div()
                            .id("status-lsp")
                            .cursor_pointer()
                            .hover(|s| s.text_color(theme.foreground))
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.open_settings_at(Page::LanguageServers, window, cx)
                            }))
                            .child(lsp),
                    )
                });
        }
        right = right.children(restricted);
        right = right.children(self.status_item_elements(cx));
        let update = match crate::update::Updater::status(cx) {
            crate::update::Status::Available(release) => {
                Some(format!("Update to {}", release.version))
            }
            crate::update::Status::Ready(_) => Some("Restart to update".to_string()),
            _ => None,
        };
        if let Some(label) = update {
            right = right.child(
                div()
                    .id("status-update")
                    .text_color(theme.primary)
                    .cursor_pointer()
                    .child(label)
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.open_settings_at(Page::About, window, cx)
                    })),
            );
        }
        // Last on the right: the memory in use, and the zoom while it is not 100%.
        right = right
            .when_some(crate::memory::indicator(cx), |this, memory| {
                this.child(memory)
            })
            .when(Settings::global(cx).zoom != 100, |this| {
                this.child(
                    div()
                        .id("status-zoom")
                        .cursor_pointer()
                        .hover(|s| s.text_color(theme.foreground))
                        .tooltip(|window, cx| {
                            gpui_kit::component::tooltip::Tooltip::new(crate::shortcuts::hint(
                                "Zoom: click for 100%",
                                "reset-zoom",
                                cx,
                            ))
                            .build(window, cx)
                        })
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.on_reset_zoom(&ResetZoom, window, cx)
                        }))
                        .child(format!("{}%", Settings::global(cx).zoom)),
                )
            });
        h_flex()
            .h(px(24.))
            .flex_none()
            .px_2()
            .justify_between()
            .border_t_1()
            .border_color(theme.border)
            .bg(theme.title_bar)
            .text_xs()
            .text_color(theme.muted_foreground)
            .child(
                h_flex()
                    .gap_3()
                    .child(crate::projects::tilde(&self.root))
                    .when(!self.frameworks.is_empty(), |this| {
                        let names: Vec<&str> = self.frameworks.iter().map(|f| f.name()).collect();
                        this.child(names.join(", "))
                    })
                    .when_some(self.message.clone(), |this, m| this.child(m))
                    .when_some(self.docs.read(cx).status(), |this, m| this.child(m))
                    // The problem the caret is in, instead of who changed the line.
                    .when_some(problem_note.clone(), |this, problem| {
                        this.child(
                            div()
                                .max_w(px(560.))
                                .truncate()
                                .text_color(theme.foreground)
                                .child(problem),
                        )
                    })
                    .when_some(
                        blame_note.filter(|_| problem_note.is_none()),
                        |this, (who, summary)| {
                            this.child(
                                div()
                                    .id("status-blame")
                                    .max_w(px(420.))
                                    .truncate()
                                    .cursor_pointer()
                                    .hover(|s| s.text_color(theme.foreground))
                                    .child(if summary.is_empty() {
                                        who
                                    } else {
                                        format!("{who} · {summary}")
                                    })
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.run_action("git-blame", window, cx)
                                    })),
                            )
                        },
                    ),
            )
            .child(right)
    }
}

impl Render for Workspace {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let left_open = self.left_open;
        let left_tool = self.left_tool;
        let right = self.right;
        let bottom_open = self.bottom_open;

        let left_stripe = v_flex()
            .w(rems(2.75))
            .h_full()
            .flex_none()
            .items_center()
            .py_1()
            .gap_1()
            .border_r_1()
            .border_color(theme.border)
            .bg(theme.title_bar)
            .child(Self::stripe_button(
                "stripe-project",
                IconName::FolderTree,
                "Project",
                &ToggleProject,
                left_open && left_tool == LeftTool::Project,
                cx,
                |this, window, cx| this.on_toggle_project(&ToggleProject, window, cx),
            ))
            .child(Self::stripe_button(
                "stripe-search",
                IconName::Search,
                "Search",
                &ToggleSearch,
                left_open && left_tool == LeftTool::Search,
                cx,
                |this, window, cx| this.on_toggle_search(&ToggleSearch, window, cx),
            ))
            .child(div().flex_1())
            .child(Self::stripe_button(
                "stripe-git",
                IconName::GitGraph,
                "Git",
                &ToggleGit,
                bottom_open && self.bottom_tool == BottomTool::Git,
                cx,
                |this, window, cx| this.on_toggle_git(&ToggleGit, window, cx),
            ))
            .child(Self::stripe_button(
                "stripe-problems",
                IconName::TriangleAlert,
                "Problems",
                &ToggleProblems,
                bottom_open && self.bottom_tool == BottomTool::Problems,
                cx,
                |this, window, cx| this.on_toggle_problems(&ToggleProblems, window, cx),
            ))
            .child(Self::stripe_button(
                "stripe-debug",
                IconName::Bug,
                "Debug",
                &debugger::ToggleDebugWindow,
                bottom_open && self.bottom_tool == BottomTool::Debug,
                cx,
                |this, window, cx| {
                    this.on_toggle_debug_window(&debugger::ToggleDebugWindow, window, cx)
                },
            ))
            .child(Self::stripe_button(
                "stripe-terminal",
                IconName::SquareTerminal,
                "Terminal",
                &ToggleTerminal,
                bottom_open && self.bottom_tool == BottomTool::Terminal,
                cx,
                |this, window, cx| this.on_toggle_terminal(&ToggleTerminal, window, cx),
            ));

        let right_stripe = v_flex()
            .w(rems(2.75))
            .h_full()
            .flex_none()
            .items_center()
            .py_1()
            .gap_1()
            .border_l_1()
            .border_color(theme.border)
            .bg(theme.title_bar)
            .child(Self::stripe_button(
                "stripe-structure",
                IconName::ListTree,
                "Structure",
                &ToggleStructure,
                right == Some(RightTool::Structure),
                cx,
                |this, window, cx| this.on_toggle_structure(&ToggleStructure, window, cx),
            ))
            .child(Self::stripe_button(
                "stripe-docs",
                IconName::BookOpen,
                "Documentation",
                &ToggleDocs,
                right == Some(RightTool::Docs),
                cx,
                |this, window, cx| this.on_toggle_docs(&ToggleDocs, window, cx),
            ))
            .child(Self::stripe_button(
                "stripe-agent",
                IconName::MessageSquareText,
                "Agent",
                &ToggleAgent,
                right == Some(RightTool::Agent),
                cx,
                |this, window, cx| this.on_toggle_agent(&ToggleAgent, window, cx),
            ))
            .child(Self::stripe_button(
                "stripe-agent-sessions",
                IconName::Bot,
                "Agent Sessions",
                &ToggleAgentSessions,
                right == Some(RightTool::Sessions),
                cx,
                |this, window, cx| this.on_toggle_agent_sessions(&ToggleAgentSessions, window, cx),
            ))
            .child(Self::stripe_button(
                "stripe-databases",
                IconName::Database,
                "Databases",
                &ToggleDatabases,
                right == Some(RightTool::Databases),
                cx,
                |this, window, cx| this.on_toggle_databases(&ToggleDatabases, window, cx),
            ))
            .child(Self::stripe_button(
                "stripe-containers",
                IconName::Container,
                "Containers",
                &ToggleContainers,
                right == Some(RightTool::Containers),
                cx,
                |this, window, cx| this.on_toggle_containers(&ToggleContainers, window, cx),
            ))
            .child(div().flex_1())
            .child({
                let unread = self.notifications.read(cx).unread();
                div()
                    .relative()
                    .child(Self::stripe_button(
                        "stripe-notifications",
                        IconName::Bell,
                        "Notifications",
                        &ToggleNotifications,
                        right == Some(RightTool::Notifications),
                        cx,
                        |this, window, cx| {
                            this.on_toggle_notifications(&ToggleNotifications, window, cx)
                        },
                    ))
                    .when(unread > 0, |this| {
                        this.child(
                            div()
                                .absolute()
                                .top(px(1.))
                                .right(px(1.))
                                .min_w(px(14.))
                                .h(px(14.))
                                .px(px(3.))
                                .rounded_full()
                                .bg(theme.danger)
                                .text_color(theme.danger_foreground)
                                .text_size(px(9.))
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(if unread > 9 {
                                    "9+".to_string()
                                } else {
                                    unread.to_string()
                                }),
                        )
                    })
            });

        let left_title = match left_tool {
            LeftTool::Project => "Project",
            LeftTool::Search => "Search",
        };
        let locate = (left_tool == LeftTool::Project).then(|| {
            Button::new("select-opened-file")
                .icon(IconName::LocateFixed)
                .ghost()
                .xsmall()
                .tooltip_with_action("Select Opened File", &SelectInProject, Some(CONTEXT))
                .on_click(cx.listener(|this, _, window, cx| {
                    this.on_select_in_project(&SelectInProject, window, cx)
                }))
                .into_any_element()
        });
        let project_tool = v_flex()
            .size_full()
            .child(self.tool_header_with(
                "hide-project",
                left_title,
                locate,
                cx,
                |this, window, cx| {
                    this.left_open = false;
                    this.focus_editor(window, cx);
                    cx.notify();
                },
            ))
            .map(|this| match left_tool {
                LeftTool::Project => {
                    this.child(div().flex_1().min_h_0().child(self.project.clone()))
                }
                LeftTool::Search => this
                    .child(
                        self.tree_search
                            .update(cx, |search, cx| search.render_bar(cx).into_any_element()),
                    )
                    .child(div().flex_1().min_h_0().child(self.tree_search.clone())),
            });

        let right_tool = right.map(|tool| {
            let (title, body): (&str, AnyView) = match tool {
                RightTool::Structure => ("Structure", self.structure.clone().into()),
                RightTool::Docs => ("Documentation", self.docs.clone().into()),
                RightTool::Notifications => ("Notifications", self.notifications.clone().into()),
                RightTool::Sessions => ("Agent Sessions", self.agent_sessions.clone().into()),
                RightTool::Agent => ("Agent", self.agent_panel.clone().into()),
                RightTool::Databases => ("Databases", self.databases.clone().into()),
                RightTool::Containers => ("Containers", self.containers.clone().into()),
            };
            v_flex()
                .size_full()
                .child(
                    self.tool_header("hide-right", title, cx, |this, window, cx| {
                        this.right = None;
                        this.focus_editor(window, cx);
                        cx.notify();
                    }),
                )
                .child(div().flex_1().min_h_0().child(body))
        });

        let center = h_resizable("workspace-columns")
            .when(left_open, |this| {
                this.child(
                    resizable_panel()
                        .size(px(280.))
                        .size_range(px(160.)..px(640.))
                        .child(project_tool),
                )
            })
            .child(
                resizable_panel().size_range(px(240.)..Pixels::MAX).child(
                    v_flex()
                        .size_full()
                        .child(
                            div()
                                .relative()
                                .flex_1()
                                .min_h_0()
                                .child(self.editor.clone())
                                // Changes Claude Code proposes, over the editor.
                                .children(self.render_proposal(cx)),
                        )
                        .children(self.render_breadcrumbs(cx)),
                ),
            )
            .when_some(right_tool, |this, tool| {
                this.child(
                    resizable_panel()
                        .size(px(340.))
                        .size_range(px(200.)..px(900.))
                        .child(tool),
                )
            });

        let bottom: AnyView = match self.bottom_tool {
            BottomTool::Terminal => self.terminal.clone().into(),
            BottomTool::Git => self.git_panel.clone().into(),
            BottomTool::Debug => self.debugger.clone().into(),
            BottomTool::Problems => self.problems_panel.clone().into(),
            BottomTool::Usages => self.usages_panel.clone().into(),
        };
        let main = v_resizable("workspace-rows")
            .child(
                resizable_panel()
                    .size_range(px(120.)..Pixels::MAX)
                    .child(center),
            )
            .when(bottom_open, |this| {
                this.child(
                    resizable_panel()
                        .size(px(300.))
                        .size_range(px(100.)..px(1200.))
                        .child(bottom),
                )
            });

        let _ = window;
        v_flex()
            .id("workspace")
            .key_context(CONTEXT)
            .track_focus(&self.focus_handle)
            .on_drop(cx.listener(|this, paths: &ExternalPaths, window, cx| {
                this.on_drop_paths(paths.paths(), window, cx)
            }))
            // A tree row let go over the editor opens the file.
            .on_drop(cx.listener(|this, entry: &DraggedEntry, window, cx| {
                if entry.path().is_file() {
                    this.open_file(entry.path(), window, cx);
                }
            }))
            .on_action(cx.listener(Self::on_open_folder))
            .on_action(cx.listener(Self::on_go_to_file))
            .on_action(cx.listener(Self::on_recent_files))
            .on_action(cx.listener(Self::on_switch_file))
            .on_action(cx.listener(Self::on_hide_tool_windows))
            .on_action(cx.listener(Self::on_save_as))
            .on_action(cx.listener(Self::on_new_untitled_file))
            .on_action(cx.listener(Self::on_new_scratch_file))
            .on_action(cx.listener(Self::on_scratch_files))
            .on_action(cx.listener(Self::on_navigate_back))
            .on_action(cx.listener(Self::on_navigate_forward))
            .on_action(cx.listener(Self::on_reopen_closed_tab))
            .on_action(cx.listener(Self::on_find_in_files))
            .on_action(cx.listener(Self::on_replace_in_files))
            .on_action(cx.listener(Self::on_paste_from_history))
            .on_action(cx.listener(Self::on_insert_snippet))
            .on_action(
                cx.listener(|this, _: &crate::editor::ResolveConflicts, window, cx| {
                    this.resolve_active_conflicts(window, cx)
                }),
            )
            .on_action(cx.listener(
                |this, _: &crate::editor::CompareWithClipboard, window, cx| {
                    this.compare_with_clipboard(window, cx)
                },
            ))
            .on_action(
                cx.listener(|this, _: &crate::editor::CompareWithFile, window, cx| {
                    this.on_compare_with_file(window, cx)
                }),
            )
            .on_action(cx.listener(Self::on_file_structure))
            .on_action(cx.listener(Self::on_go_to_symbol))
            .on_action(cx.listener(Self::on_find_action))
            .on_action(cx.listener(Self::on_run_task))
            .on_action(cx.listener(Self::on_rerun))
            .on_action(cx.listener(Self::on_rerun_last))
            .on_action(cx.listener(Self::on_run_current_file))
            .on_action(cx.listener(Self::on_run_context))
            .on_action(cx.listener(Self::on_run_file_tests))
            .on_action(cx.listener(Self::on_run_project_tests))
            .on_action(cx.listener(Self::on_run_named))
            .on_action(cx.listener(Self::on_build))
            .on_action(cx.listener(Self::on_toggle_project))
            .on_action(cx.listener(Self::on_toggle_search))
            .on_action(cx.listener(Self::on_toggle_structure))
            .on_action(cx.listener(Self::on_toggle_docs))
            .on_action(cx.listener(Self::on_toggle_terminal))
            .on_action(cx.listener(Self::on_toggle_git))
            .on_action(cx.listener(Self::on_git_commit))
            .on_action(cx.listener(Self::on_git_push))
            .on_action(cx.listener(Self::on_git_pull))
            .on_action(cx.listener(Self::on_debug))
            .on_action(cx.listener(Self::on_resume))
            .on_action(cx.listener(Self::on_step_over))
            .on_action(cx.listener(Self::on_step_into))
            .on_action(cx.listener(Self::on_step_out))
            .on_action(cx.listener(Self::on_stop_debug))
            .on_action(cx.listener(Self::on_listen_xdebug))
            .on_action(cx.listener(Self::on_toggle_breakpoint))
            .on_action(cx.listener(Self::on_edit_breakpoint))
            .on_action(cx.listener(Self::on_add_to_watches))
            .on_action(cx.listener(Self::on_toggle_debug_window))
            .on_action(cx.listener(Self::on_new_terminal))
            .on_action(cx.listener(Self::on_new_terminal_or_agent))
            .on_action(cx.listener(Self::on_toggle_notifications))
            .on_action(cx.listener(Self::on_toggle_agent_sessions))
            .on_action(cx.listener(Self::on_toggle_agent))
            .on_action(cx.listener(Self::on_run_sql))
            .on_action(cx.listener(Self::on_toggle_databases))
            .on_action(cx.listener(Self::on_toggle_containers))
            .on_action(cx.listener(Self::on_zoom_in))
            .on_action(cx.listener(Self::on_open_in_browser))
            .on_action(cx.listener(Self::on_preview_in_browser))
            .on_action(cx.listener(Self::on_zoom_out))
            .on_action(cx.listener(Self::on_reset_zoom))
            .on_action(cx.listener(Self::on_select_in_project))
            .on_action(cx.listener(Self::on_focus_editor))
            .on_action(cx.listener(Self::on_open_settings))
            .on_action(cx.listener(|this, _: &MentionInClaude, window, cx| {
                this.mention_in_claude(window, cx)
            }))
            .on_action(
                cx.listener(|_, _: &ShowShortcuts, window, cx| crate::shortcuts::open(window, cx)),
            )
            .on_action(cx.listener(Self::on_edit_tasks))
            .on_action(cx.listener(Self::on_format))
            .on_action(cx.listener(Self::on_optimize_imports))
            .on_action(cx.listener(Self::on_rename_symbol))
            .on_action(
                cx.listener(|this, _: &crate::editor::FindUsages, window, cx| {
                    this.show_locations(crate::lsp::LocationKind::Usages, true, window, cx)
                }),
            )
            .on_action(
                cx.listener(|this, _: &crate::editor::ShowUsages, window, cx| {
                    this.show_locations(crate::lsp::LocationKind::Usages, false, window, cx)
                }),
            )
            .on_action(cx.listener(Self::on_toggle_problems))
            .on_action(cx.listener(Self::on_toggle_usages))
            .on_action(
                cx.listener(|this, _: &crate::editor::ParameterInfo, _, cx| {
                    let editor = this.editor.clone();
                    if let Some(id) = editor.read(cx).active_tab().map(|t| t.id) {
                        this.lsp
                            .update(cx, |lsp, cx| lsp.signature_help(&editor, id, true, cx));
                    }
                }),
            )
            .on_action(
                cx.listener(|this, _: &crate::editor::GoToImplementation, window, cx| {
                    this.show_locations(
                        crate::lsp::LocationKind::Implementations,
                        false,
                        window,
                        cx,
                    )
                }),
            )
            .on_action(
                cx.listener(|this, _: &crate::editor::GoToTypeDeclaration, window, cx| {
                    this.show_locations(crate::lsp::LocationKind::TypeDefinition, false, window, cx)
                }),
            )
            .on_action(
                cx.listener(|this, _: &crate::editor::ShowLocalHistory, window, cx| {
                    this.run_action("local-history", window, cx)
                }),
            )
            .on_action(
                cx.listener(|this, _: &crate::editor::ShowGitHistory, window, cx| {
                    this.run_action("git-file-history", window, cx)
                }),
            )
            .on_action(
                cx.listener(|this, _: &crate::editor::OpenOnRemote, window, cx| {
                    this.run_action("git-open-file-remote", window, cx)
                }),
            )
            .on_action(
                cx.listener(|this, _: &crate::editor::CopyRemoteLink, window, cx| {
                    this.run_action("git-copy-file-link", window, cx)
                }),
            )
            .on_action(
                cx.listener(|this, _: &crate::editor::ShowGitDiff, window, cx| {
                    this.run_action("git-file-diff", window, cx)
                }),
            )
            .size_full()
            .bg(theme.background)
            .text_color(theme.foreground)
            .child(self.render_title_bar(cx))
            .child(
                h_flex()
                    .flex_1()
                    .min_h_0()
                    .child(left_stripe)
                    .child(div().flex_1().min_w_0().h_full().child(main))
                    .child(right_stripe),
            )
            .child(self.render_status_bar(cx))
    }
}

fn task_menu_item(workspace: &WeakEntity<Workspace>, task: &TaskDef) -> PopupMenuItem {
    let workspace = workspace.clone();
    let task = task.clone();
    PopupMenuItem::new(task.name.clone()).on_click(move |_, window, cx| {
        let task = task.clone();
        _ = workspace.update(cx, |ws, cx| ws.run_task(task, window, cx));
    })
}

fn menu_item(
    workspace: &WeakEntity<Workspace>,
    label: impl Into<SharedString>,
    f: impl Fn(&mut Workspace, &mut Window, &mut Context<Workspace>) + 'static,
) -> PopupMenuItem {
    let workspace = workspace.clone();
    PopupMenuItem::new(label.into()).on_click(move |_, window, cx| {
        _ = workspace.update(cx, |ws, cx| f(ws, window, cx));
    })
}

/// Items filtered by every word of the query.
/// The path typed in a field: in the project unless it is a full one;
/// "~/" is the home folder.
fn typed_path(root: &Path, typed: &str) -> PathBuf {
    match typed.strip_prefix("~/").zip(dirs::home_dir()) {
        Some((rest, home)) => home.join(rest),
        None => root.join(typed),
    }
}

/// A language's file extensions, for a list: ".js, .mjs, .cjs".
fn extensions_note(language: &crate::languages::LanguageDef) -> String {
    language
        .extensions
        .iter()
        .take(4)
        .map(|extension| format!(".{extension}"))
        .collect::<Vec<_>>()
        .join(", ")
}

fn filtered_source(items: Vec<PickerItem>) -> search::Source {
    let items = Rc::new(items);
    Rc::new(move |query: String, _: &mut App| {
        let words: Vec<String> = query.split_whitespace().map(str::to_lowercase).collect();
        let mut filtered: Vec<PickerItem> = items
            .iter()
            .filter(|item| {
                let hay = format!("{} {}", item.label, item.detail).to_lowercase();
                words.iter().all(|w| hay.contains(w.as_str()))
            })
            .cloned()
            .collect();
        // The list's own order within a rank: the sort is stable.
        filtered.sort_by_key(|item| label_rank(&item.label, &query));
        Task::ready(filtered)
    })
}

/// How well a picker entry's label answers what was typed; lower is first.
/// "find in file" is Find in File before Find in Files…, whichever the list
/// names first.
fn label_rank(label: &str, query: &str) -> u8 {
    let query = query.trim().to_lowercase();
    let label = label.trim_end_matches('…').to_lowercase();
    if query.is_empty() || label == query {
        0
    } else if label.starts_with(&query) {
        1
    } else if label.contains(&query) {
        2
    } else {
        3
    }
}

/// A new project's `.devixar/debug.toml`.
const DEBUG_TEMPLATE: &str = "# Debugging settings for this project.\n\
\n\
[xdebug]\n\
# Where PHP's files are on the server or in the container (left) and in\n\
# this project (right). DDEV projects map /var/www/html to the project\n\
# without this.\n\
# path_mappings = { \"/var/www/html\" = \".\" }\n";

/// (id, label, shortcut) for Find Action. The shortcut is shown when the
/// keymap has none for the id; otherwise the keymap's are.
pub(crate) const ACTIONS: &[(&str, &str, &str)] = &[
    ("go-to-file", "Go to File…", "Ctrl+Shift+N"),
    ("recent-files", "Recent Files", "Ctrl+E"),
    ("find-in-files", "Find in Files…", "Ctrl+Shift+F"),
    ("replace-in-files", "Replace in Files…", "Ctrl+Shift+R"),
    ("search-tree", "Search in Project Tree", ""),
    ("code-style-settings", "Settings: Code Style", ""),
    ("editor-settings", "Settings: Editor (File Types)", ""),
    ("import-settings", "Import from JetBrains or VS Code…", ""),
    (
        "import-projects",
        "Import Projects from JetBrains or VS Code…",
        "",
    ),
    ("keymap-file", "Edit keymap.toml", ""),
    (
        "project-code-style",
        "Project Code Style (.devixar/code_style.toml)",
        "",
    ),
    (
        "vcs-settings",
        "Settings: Version Control (Local History)",
        "",
    ),
    ("rename-project", "Rename Project…", ""),
    ("reindex-project", "Reindex Project", ""),
    ("close-project", "Close Project", ""),
    ("new-window", "Projects… (New Window)", ""),
    ("format", "Reformat Code", "Ctrl+Alt+L"),
    ("parameter-info", "Parameter Info", "Ctrl+P"),
    ("optimize-imports", "Optimize Imports", "Ctrl+Alt+O"),
    ("auto-indent", "Auto-Indent Lines", "Ctrl+Alt+I"),
    ("navigate-back", "Navigate Back", "Ctrl+Alt+Left"),
    ("navigate-forward", "Navigate Forward", "Ctrl+Alt+Right"),
    ("reopen-closed-tab", "Reopen Closed Tab", ""),
    ("join-lines", "Join Lines", "Ctrl+Shift+J"),
    ("toggle-case", "Toggle Case", "Ctrl+Shift+U"),
    ("sort-lines", "Sort Lines", ""),
    ("next-page", "Next Page of Large File", ""),
    ("previous-page", "Previous Page of Large File", ""),
    ("start-new-line", "Start New Line", "Shift+Enter"),
    (
        "start-new-line-above",
        "Start New Line Before Current",
        "Ctrl+Alt+Enter",
    ),
    ("soft-wrap", "Soft Wrap in This Tab: On/Off", ""),
    ("next-problem", "Next Problem in File", "F2"),
    ("previous-problem", "Previous Problem in File", "Shift+F2"),
    ("collapse", "Collapse", "Ctrl+Shift+["),
    ("expand", "Expand", "Ctrl+Shift+]"),
    ("collapse-all", "Collapse All", ""),
    ("expand-all", "Expand All", ""),
    ("find", "Find in File", "Ctrl+F"),
    ("git-resolve", "Git: Resolve Conflicts…", "Ctrl+Alt+Shift+M"),
    ("compare-file", "Compare with File…", ""),
    ("compare-clipboard", "Compare with Clipboard", ""),
    ("paste-from-history", "Paste from History…", "Ctrl+Shift+V"),
    ("insert-snippet", "Insert Snippet…", "Ctrl+J"),
    ("snippets-file", "Edit snippets.toml", ""),
    ("rollback-lines", "Git: Rollback Lines", "Ctrl+Alt+Z"),
    (
        "previous-change",
        "Previous Change",
        "Ctrl+Alt+Shift+Up, Alt+Shift+F5",
    ),
    ("next-change", "Next Change", "Ctrl+Alt+Shift+Down, Alt+F5"),
    ("git-pull", "Git: Pull", "Ctrl+T"),
    ("git-push", "Git: Push", "Ctrl+Shift+K"),
    ("git-commit", "Git: Commit…", "Ctrl+K"),
    ("switch-file", "Switch File", "Ctrl+Tab"),
    ("toggle-problems", "Problems Tool Window", "Alt+6"),
    ("toggle-usages", "Usages Tool Window", ""),
    (
        "show-usages",
        "Show Usages (in a list to choose from)",
        "Ctrl+Alt+F7",
    ),
    ("go-to-symbol", "Go to Symbol…", "Ctrl+Alt+Shift+N"),
    ("copy-path", "Copy Path", "Ctrl+Shift+C"),
    ("copy-relative-path", "Copy Path in Project", ""),
    (
        "copy-reference",
        "Copy Reference (path:line)",
        "Ctrl+Alt+Shift+C",
    ),
    ("split-right", "Split Right", ""),
    ("split-down", "Split Down", ""),
    (
        "move-tab-to-other-group",
        "Move Tab to the Other Editor Group",
        "",
    ),
    ("focus-other-group", "Go to the Other Editor Group", ""),
    ("unsplit", "Unsplit the Editor", ""),
    ("save-as", "Save As…", ""),
    ("new-untitled-file", "New Untitled File", ""),
    (
        "new-scratch-file",
        "New Scratch File…",
        "Ctrl+Alt+Shift+Insert",
    ),
    ("scratch-files", "Scratch Files…", ""),
    ("reopen-with-encoding", "Reopen with Encoding…", ""),
    ("save-with-encoding", "Save with Encoding…", ""),
    ("line-endings", "Change Line Endings (LF, CRLF)…", ""),
    ("change-language", "Change Language of This File…", ""),
    ("scratch-folder", "Scratch Files: Show Folder", ""),
    ("select-next-occurrence", "Select Next Occurrence", "Alt+J"),
    ("unselect-occurrence", "Unselect Occurrence", "Alt+Shift+J"),
    (
        "select-all-occurrences",
        "Select All Occurrences",
        "Ctrl+Alt+Shift+J",
    ),
    ("expand-selection", "Expand Selection", "Alt+Up"),
    ("shrink-selection", "Shrink Selection", "Alt+Down"),
    ("find-next", "Find Next", "F3"),
    ("find-previous", "Find Previous", "Shift+F3"),
    (
        "go-to-matching-bracket",
        "Go to Matching Bracket",
        "Ctrl+Shift+\\",
    ),
    ("add-caret-above", "Add Caret Above", "Ctrl+Alt+Up"),
    ("add-caret-below", "Add Caret Below", "Ctrl+Alt+Down"),
    ("replace", "Replace in File", "Ctrl+R"),
    ("go-to-line", "Go to Line…", "Ctrl+G"),
    ("go-to-definition", "Go to Definition", "Ctrl+B"),
    ("completion", "Completion", "Ctrl+Space"),
    ("quick-docs", "Quick Documentation", "Ctrl+Q"),
    ("comment-line", "Comment Line", "Ctrl+/"),
    ("comment-block", "Comment Block", "Ctrl+Shift+/"),
    ("duplicate-line", "Duplicate Line", "Ctrl+D"),
    ("delete-line", "Delete Line", "Ctrl+Y"),
    ("move-line-up", "Move Line Up", "Alt+Shift+Up"),
    ("move-line-down", "Move Line Down", "Alt+Shift+Down"),
    ("save", "Save", "Ctrl+S"),
    ("save-all", "Save All", "Ctrl+Shift+S"),
    ("close-tab", "Close Tab", "Ctrl+F4"),
    ("next-tab", "Next Editor Tab", "Alt+Right"),
    ("previous-tab", "Previous Editor Tab", "Alt+Left"),
    (
        "select-in-project",
        "Select Current File in Project",
        "Alt+F1",
    ),
    (
        "hide-tool-windows",
        "Hide All Tool Windows",
        "Ctrl+Shift+F12",
    ),
    ("local-history", "Local History of Current File…", ""),
    ("git-file-history", "Git: History of Current File", ""),
    ("git-add-remote", "Git: Add Remote…", ""),
    ("setup", "Set Up Devixar… (import, look, languages, AI)", ""),
    (
        "git-open-remote",
        "Git: Open Branch on GitHub, GitLab or Gitea",
        "",
    ),
    (
        "git-new-request",
        "Git: Create Pull Request (Merge Request)",
        "",
    ),
    (
        "git-open-file-remote",
        "Git: Open File on GitHub, GitLab or Gitea",
        "",
    ),
    (
        "git-copy-file-link",
        "Git: Copy Link to File on GitHub, GitLab or Gitea",
        "",
    ),
    ("git-file-diff", "Git: Changes in Current File", ""),
    ("file-structure", "File Structure", "Ctrl+F12"),
    ("run-task", "Run Task…", "Alt+Shift+F10"),
    ("rerun", "Run", "Shift+F10"),
    ("rerun-last", "Rerun Last Task", "Ctrl+F5"),
    (
        "run-context",
        "Run Test at Cursor (or Current File)",
        "Ctrl+Shift+F10",
    ),
    ("run-file-tests", "Run Tests for Current File", ""),
    ("run-project-tests", "Run Project Tests", ""),
    ("run-file", "Run Current File", ""),
    ("md-preview", "Markdown: Toggle Preview", "Ctrl+Shift+M"),
    ("build", "Build", "Ctrl+F9"),
    ("edit-tasks", "Edit Project Tasks (tasks.toml)", ""),
    ("toggle-project", "Project Tool Window", "Alt+1"),
    ("toggle-structure", "Structure Tool Window", "Alt+7"),
    ("toggle-docs", "Documentation Tool Window", "Alt+8"),
    ("toggle-terminal", "Terminal Tool Window", "Alt+F12"),
    ("toggle-git", "Git Tool Window", "Alt+9"),
    ("debug", "Debug (test or program at the cursor)", "Shift+F9"),
    ("debug-resume", "Debug: Resume Program", "F9"),
    ("step-over", "Debug: Step Over", "F8"),
    ("step-into", "Debug: Step Into", "F7"),
    ("step-out", "Debug: Step Out", "Shift+F8"),
    ("debug-stop", "Debug: Stop", "Ctrl+F2"),
    ("toggle-breakpoint", "Toggle Line Breakpoint", "Ctrl+F8"),
    (
        "edit-breakpoint",
        "Edit Breakpoint (Condition, Hit Count, Log)…",
        "Ctrl+Shift+F8",
    ),
    ("add-to-watches", "Debug: Add to Watches", ""),
    ("toggle-debug", "Debug Tool Window", "Alt+5"),
    (
        "listen-xdebug",
        "Start/Stop Listening for PHP Debug Connections",
        "",
    ),
    (
        "debug-config",
        "Edit Project Debug Settings (debug.toml)",
        "",
    ),
    ("debugger-settings", "Settings: Debugger", ""),
    ("git-branches", "Git: Branches…", ""),
    ("git-new-branch", "Git: New Branch…", ""),
    ("git-fetch", "Git: Fetch", ""),
    (
        "docs-project",
        "Edit Project Documentation Settings (docs.toml)",
        "",
    ),
    (
        "new-terminal-or-agent",
        "New Terminal or Coding Agent…",
        "Ctrl+Shift+T",
    ),
    ("new-terminal", "New Terminal Tab", ""),
    ("toggle-search", "Search Tool Window", "Alt+3"),
    ("toggle-notifications", "Notifications Tool Window", ""),
    ("toggle-agent", "Agent Tool Window", ""),
    ("toggle-agent-sessions", "Agent Sessions Tool Window", ""),
    ("toggle-databases", "Databases Tool Window", ""),
    ("run-sql", "Run SQL Statement", "Ctrl+Enter"),
    ("toggle-containers", "Containers Tool Window", ""),
    ("preview-in-browser", "Preview in Browser", "Alt+F2"),
    ("open-in-browser", "Open in Browser", ""),
    ("zoom-in", "Zoom In", "Ctrl+="),
    ("zoom-out", "Zoom Out", "Ctrl+-"),
    ("reset-zoom", "Reset Zoom", "Ctrl+0"),
    ("find-usages", "Find Usages", "Alt+F7"),
    ("rename-symbol", "Rename Symbol…", "Shift+F6"),
    (
        "code-actions",
        "Quick Fixes and Refactorings (Show Context Actions)",
        "Alt+Enter",
    ),
    ("go-to-implementation", "Go to Implementation", "Ctrl+Alt+B"),
    (
        "go-to-type-declaration",
        "Go to Type Declaration",
        "Ctrl+Shift+B",
    ),
    ("agent", "Start Coding Agent…", ""),
    ("mention-in-claude", "Mention in Claude Code", "Ctrl+Alt+K"),
    ("agents-settings", "Settings: Coding Agents", ""),
    ("about", "About Devixar", ""),
    ("check-updates", "Check for Updates", ""),
    ("licenses", "Open-Source Licenses", ""),
    ("new-project", "New Project…", ""),
    ("open-folder", "Open Folder…", ""),
    ("settings", "Settings…", "Ctrl+Alt+S"),
    ("shortcuts", "Keyboard Shortcuts", "F1"),
    ("settings-file", "Edit settings.toml", ""),
    ("keymap", "Keymap", ""),
    ("syntax-theme", "Syntax Theme…", ""),
    ("new-theme", "Create Theme…", ""),
    ("appearance-settings", "Settings: Appearance", ""),
    ("git-blame", "Git: Annotate with Git Blame", ""),
    ("git-rollback", "Git: Rollback Current File…", ""),
    ("git-rollback-all", "Git: Rollback Changes in Project…", ""),
    (
        "git-get-from-branch",
        "Git: Get Current File from Branch…",
        "",
    ),
    ("themes-folder", "Open Themes Folder", ""),
    ("docs-manage", "Documentation: Manage Docsets…", ""),
    ("docs-update", "Documentation: Update All Now", ""),
    ("docs-settings", "Documentation: Settings", ""),
    ("lsp-status", "Language Servers: Status", ""),
    ("lsp-restart", "Language Servers: Restart", ""),
    ("trust-project", "Trust Project…", ""),
    ("trusted-projects", "Trusted Projects", ""),
    ("extensions", "Extensions", ""),
    ("extensions-folder", "Open Extensions Folder", ""),
    ("refresh-tree", "Reload Project Tree", ""),
];

/// The arrows beside the branch: commits to push and to pull.
fn sync_label((ahead, behind): (u32, u32)) -> Option<SharedString> {
    match (ahead, behind) {
        (0, 0) => None,
        (ahead, 0) => Some(format!("↑{ahead}").into()),
        (0, behind) => Some(format!("↓{behind}").into()),
        (ahead, behind) => Some(format!("↑{ahead} ↓{behind}").into()),
    }
}

/// Whether a change in `.git` (`rel`, inside it) moves a branch: a switch,
/// a commit, a push, a fetch. Objects alone do not.
fn moves_branches(rel: &Path) -> bool {
    rel.ends_with("HEAD")
        || rel.starts_with("refs")
        || rel == Path::new("packed-refs")
        || rel == Path::new("FETCH_HEAD")
}

/// The question before ending programs that run in the terminal.
fn busy_alert(
    alert: gpui_kit::component::dialog::AlertDialog,
    busy: &[SharedString],
    what: &'static str,
) -> gpui_kit::component::dialog::AlertDialog {
    let names: Vec<String> = busy.iter().map(|name| format!("“{name}”")).collect();
    alert
        .title("Programs are still running")
        .description(format!(
            "In the terminal: {}. {what} ends them.",
            names.join(", ")
        ))
        .confirm()
        .ok_text(what)
        .ok_variant(gpui_kit::component::button::ButtonVariant::Danger)
}

/// Before a window closes or its project goes: files whose edits would be
/// lost, and programs still running in the terminal.
fn leave_alert(
    alert: gpui_kit::component::dialog::AlertDialog,
    unsaved: &[String],
    busy: &[SharedString],
    what: &'static str,
) -> gpui_kit::component::dialog::AlertDialog {
    if unsaved.is_empty() {
        return busy_alert(alert, busy, what);
    }
    let quoted = |names: Vec<String>| -> String {
        let mut names: Vec<String> = names.into_iter().map(|n| format!("“{n}”")).collect();
        if names.len() > 5 {
            let more = names.len() - 4;
            names.truncate(4);
            names.push(format!("{more} more"));
        }
        names.join(", ")
    };
    let mut description = format!(
        "Not saved: {}. The tab or a notification says why. {what} loses the changes.",
        quoted(unsaved.to_vec())
    );
    if !busy.is_empty() {
        description.push_str(&format!(
            " It also ends what still runs in the terminal: {}.",
            quoted(busy.iter().map(|b| b.to_string()).collect())
        ));
    }
    alert
        .title("Unsaved changes")
        .description(description)
        .confirm()
        .ok_text(what)
        .ok_variant(gpui_kit::component::button::ButtonVariant::Danger)
}

fn read_branch(root: &Path) -> Option<String> {
    let head = std::fs::read_to_string(root.join(".git/HEAD")).ok()?;
    let head = head.trim();
    match head.strip_prefix("ref: refs/heads/") {
        Some(branch) => Some(branch.to_string()),
        None => Some(head.chars().take(8).collect()),
    }
}

/// Folders a breadcrumb shows before the file; more are cut to "…".
const CRUMB_FOLDERS: usize = 3;

/// The folders above a file, relative to the project: the last `keep`, and
/// whether any were cut.
fn crumb_folders(rel: &Path, keep: usize) -> (bool, Vec<PathBuf>) {
    let mut folders: Vec<PathBuf> = rel.ancestors().skip(1).map(Path::to_path_buf).collect();
    folders.retain(|folder| !folder.as_os_str().is_empty());
    folders.reverse();
    let cut = folders.len() > keep;
    let start = folders.len().saturating_sub(keep);
    (cut, folders.split_off(start))
}

/// The most files one drop opens.
const MAX_DROPPED_FILES: usize = 20;

/// What a drop opens: its files, and the first folder.
fn split_drop(paths: &[PathBuf]) -> (Vec<PathBuf>, Option<PathBuf>) {
    let files = paths
        .iter()
        .filter(|path| path.is_file())
        .cloned()
        .collect();
    let folder = paths.iter().find(|path| path.is_dir()).cloned();
    (files, folder)
}

#[cfg(test)]
mod tests {
    use super::label_rank;

    #[test]
    fn breadcrumbs_show_the_last_folders() {
        use std::path::{Path, PathBuf};
        let (cut, folders) = super::crumb_folders(Path::new("main.rs"), 3);
        assert!(!cut && folders.is_empty());
        let (cut, folders) = super::crumb_folders(Path::new("src/editor/mod.rs"), 3);
        assert!(!cut);
        assert_eq!(folders, [PathBuf::from("src"), PathBuf::from("src/editor")]);
        let (cut, folders) = super::crumb_folders(Path::new("a/b/c/d/e.rs"), 3);
        assert!(cut);
        assert_eq!(
            folders,
            [
                PathBuf::from("a/b"),
                PathBuf::from("a/b/c"),
                PathBuf::from("a/b/c/d")
            ]
        );
    }

    #[test]
    fn a_drop_opens_files_and_one_folder() {
        let dir = std::env::temp_dir().join(format!("devixar-drop-{}", std::process::id()));
        let (a, b) = (dir.join("a"), dir.join("b"));
        std::fs::create_dir_all(&a).unwrap();
        std::fs::create_dir_all(&b).unwrap();
        let file = dir.join("one.txt");
        std::fs::write(&file, "x").unwrap();
        let missing = dir.join("gone.txt");
        let (files, folder) = super::split_drop(&[a.clone(), file.clone(), missing, b.clone()]);
        assert_eq!(files, [file]);
        assert_eq!(folder, Some(a));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_branch_shows_what_to_push_and_pull() {
        use super::sync_label;
        assert_eq!(sync_label((0, 0)), None);
        assert_eq!(sync_label((1, 0)).as_deref(), Some("↑1"));
        assert_eq!(sync_label((0, 7)).as_deref(), Some("↓7"));
        assert_eq!(sync_label((1, 7)).as_deref(), Some("↑1 ↓7"));
    }

    #[test]
    fn refs_moving_in_git_count_as_a_branch_change() {
        use super::moves_branches;
        use std::path::Path;
        for rel in [
            "HEAD",
            "logs/HEAD",
            "refs/remotes/origin/main",
            "refs/heads/dev",
            "packed-refs",
            "FETCH_HEAD",
        ] {
            assert!(moves_branches(Path::new(rel)), "{rel}");
        }
        for rel in ["objects/ab/cdef", "index", "ORIG_HEAD.lock", "config"] {
            assert!(!moves_branches(Path::new(rel)), "{rel}");
        }
    }

    #[test]
    fn an_exact_title_comes_first() {
        let query = "find in file";
        assert!(label_rank("Find in File", query) < label_rank("Find in Files…", query));
        assert!(label_rank("Find in Files…", query) < label_rank("Replace: Find in File", query));
        assert!(label_rank("Replace: Find in File", query) < label_rank("File: Find in", query));
        // A title's trailing "…" is not part of what is typed.
        assert_eq!(label_rank("Go to File…", "Go to File"), 0);
        // Nothing typed: the list's own order.
        assert_eq!(label_rank("Anything", ""), label_rank("Else", " "));
    }
}

/// A page of the repository's website.
#[derive(Clone, Copy)]
enum RemotePage {
    /// The branch, or the repository when it was not pushed.
    Repository,
    /// A new pull (merge) request of the branch.
    Request,
    /// The active file at its selected lines; `copy`: the link, not opened.
    File { copy: bool },
}
