//! The bottom tool window: terminal tabs.

use std::path::PathBuf;
use std::rc::Rc;

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::tab::{Tab, TabBar};
use gpui_kit::component::{ActiveTheme as _, IconName, Sizable as _, h_flex, v_flex};
use gpui_kit::*;

use super::{Launch, TerminalEvent, TerminalView};
use crate::agents::{self, Agent, Source};
use crate::settings::Settings;

actions!(
    terminal,
    [NextTerminalTab, PreviousTerminalTab, CloseTerminalTab]
);

pub fn init(cx: &mut App) {
    super::view::init(cx);
    cx.bind_keys([
        KeyBinding::new("ctrl-pagedown", NextTerminalTab, Some("TerminalPanel")),
        KeyBinding::new("ctrl-pageup", PreviousTerminalTab, Some("TerminalPanel")),
        KeyBinding::new("ctrl-f4", CloseTerminalTab, Some("TerminalPanel")),
    ]);
}

struct TerminalTab {
    id: u64,
    /// The name a task gave its tab; the shell's title otherwise.
    name: Option<SharedString>,
    /// What the tab was started with, for a task's report.
    command: String,
    view: Entity<TerminalView>,
    _subscription: Subscription,
}

pub enum TerminalPanelEvent {
    /// The last tab closed; the workspace hides the panel.
    Empty,
    /// "Configure Agents…" in the + menu.
    ConfigureAgents,
    /// A task's command ended.
    TaskFinished {
        name: SharedString,
        command: String,
        code: i32,
    },
    /// A link to a file was followed in a terminal; the line and column
    /// count from 1.
    OpenFile {
        path: PathBuf,
        line: Option<u32>,
        column: Option<u32>,
    },
}

pub struct TerminalPanel {
    tabs: Vec<TerminalTab>,
    active: usize,
    default_cwd: PathBuf,
    next_id: u64,
    focus_handle: FocusHandle,
    /// Coding agents for the + menu, found in the background.
    agents: Rc<Vec<Agent>>,
    agents_task: Task<()>,
    _settings: Subscription,
}

impl EventEmitter<TerminalPanelEvent> for TerminalPanel {}

impl Focusable for TerminalPanel {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        match self.tabs.get(self.active) {
            Some(tab) => tab.view.focus_handle(cx),
            None => self.focus_handle.clone(),
        }
    }
}

impl TerminalPanel {
    /// The panel's own focus, which contains every tab's.
    pub fn root_focus(&self) -> FocusHandle {
        self.focus_handle.clone()
    }

    pub fn new(default_cwd: PathBuf, cx: &mut Context<Self>) -> Self {
        let settings = cx.observe_global::<Settings>(|this, cx| this.refresh_agents(cx));
        let mut panel = Self {
            tabs: Vec::new(),
            active: 0,
            default_cwd,
            next_id: 1,
            focus_handle: cx.focus_handle(),
            agents: Rc::new(Vec::new()),
            agents_task: Task::ready(()),
            _settings: settings,
        };
        panel.refresh_agents(cx);
        panel
    }

    /// Looks for agent CLIs and Ollama models again, off the UI thread.
    pub fn refresh_agents(&mut self, cx: &mut Context<Self>) {
        let settings = Settings::global(cx);
        let options = agents::Options::from_settings(settings);
        self.agents_task = cx.spawn(async move |this, cx| {
            let found = cx
                .background_spawn(async move { agents::detect(&options) })
                .await;
            _ = this.update(cx, |panel, cx| {
                if *panel.agents != found {
                    panel.agents = Rc::new(found);
                    cx.notify();
                }
            });
        });
    }

    /// Opens a tab running `agent` in the project folder.
    pub fn start_agent(&mut self, agent: &Agent, window: &mut Window, cx: &mut Context<Self>) {
        let launch = Launch {
            cwd: Some(self.default_cwd.clone()),
            command: Some(agent.command.clone()),
            task: false,
            env: agent.env.clone(),
        };
        self.open_tab(launch, Some(agent.name.clone().into()), window, cx);
    }

    /// The coding agents found so far (the + menu's list).
    pub fn agents(&self) -> Rc<Vec<Agent>> {
        self.agents.clone()
    }

    pub fn is_empty(&self) -> bool {
        self.tabs.is_empty()
    }

    /// Opens a new shell tab and focuses it.
    pub fn new_terminal(
        &mut self,
        cwd: Option<PathBuf>,
        name: Option<SharedString>,
        command: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<TerminalView> {
        let launch = Launch {
            cwd: Some(cwd.unwrap_or_else(|| self.default_cwd.clone())),
            command,
            ..Default::default()
        };
        self.open_tab(launch, name, window, cx)
    }

    fn open_tab(
        &mut self,
        launch: Launch,
        name: Option<SharedString>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<TerminalView> {
        let command = launch.command.clone().unwrap_or_default();
        let title = name.clone().unwrap_or_else(|| "Local".into());
        let view = cx.new(|cx| TerminalView::new(launch, title, cx));
        let id = self.next_id;
        self.next_id += 1;
        let subscription = cx.subscribe(
            &view,
            move |this, _, event: &TerminalEvent, cx| match event {
                TerminalEvent::TitleChanged => cx.notify(),
                TerminalEvent::TaskFinished(code) => {
                    if let Some(tab) = this.tabs.iter().find(|tab| tab.id == id) {
                        let name = tab.name.clone().unwrap_or_else(|| "Task".into());
                        let command = tab.command.clone();
                        cx.emit(TerminalPanelEvent::TaskFinished {
                            name,
                            command,
                            code: *code,
                        });
                    }
                    cx.notify();
                }
                TerminalEvent::OpenFile { path, line, column } => {
                    cx.emit(TerminalPanelEvent::OpenFile {
                        path: path.clone(),
                        line: *line,
                        column: *column,
                    });
                }
                TerminalEvent::Exited => {
                    // The shell ended: someone typed `exit` (a task's or an
                    // agent's tab keeps a shell after its command, so this is
                    // never the command ending). The tab closes, and the panel
                    // with the last one. A shell that ended as it started stays,
                    // so its error can be read.
                    if let Some(ix) = this.tabs.iter().position(|tab| tab.id == id)
                        && !this.tabs[ix].view.read(cx).ended_at_start()
                    {
                        this.remove_tab(ix, cx);
                    }
                    cx.notify();
                }
            },
        );
        self.tabs.push(TerminalTab {
            id,
            name,
            command,
            view: view.clone(),
            _subscription: subscription,
        });
        self.active = self.tabs.len() - 1;
        view.focus_handle(cx).focus(window, cx);
        // An agent installed since the last look shows up in the menu.
        self.refresh_agents(cx);
        cx.notify();
        view
    }

    /// Runs `command` in the tab named `name`: the same tab again when its
    /// shell is idle, a new tab while the previous run is still going.
    /// Runs `command` in the tab named `name`: the same tab again when its
    /// last run has ended (it starts over there), a new tab while the
    /// previous run is still going. The exit code comes back as
    /// [`TerminalPanelEvent::TaskFinished`] (on Unix).
    pub fn run_task(
        &mut self,
        name: &str,
        command: &str,
        cwd: Option<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let launch = Launch {
            cwd: Some(cwd.unwrap_or_else(|| self.default_cwd.clone())),
            command: Some(command.to_string()),
            task: true,
            env: Vec::new(),
        };
        let reusable = self.tabs.iter().position(|tab| {
            tab.name.as_deref() == Some(name) && {
                let view = tab.view.read(cx);
                view.has_exited() || !view.is_busy()
            }
        });
        match reusable {
            Some(ix) => {
                self.active = ix;
                self.tabs[ix].command = command.to_string();
                let view = self.tabs[ix].view.clone();
                view.update(cx, |view, cx| view.restart(launch, cx));
                view.focus_handle(cx).focus(window, cx);
                cx.notify();
            }
            None => {
                self.open_tab(launch, Some(name.to_string().into()), window, cx);
            }
        }
    }

    /// Brings the tab named `name` to the front.
    pub fn show_tab(&mut self, name: &str, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(ix) = self
            .tabs
            .iter()
            .position(|tab| tab.name.as_deref() == Some(name))
        {
            self.activate(ix, window, cx);
        }
    }

    pub fn close_active(&mut self, cx: &mut Context<Self>) {
        if !self.tabs.is_empty() {
            self.remove_tab(self.active, cx);
        }
    }

    fn remove_tab(&mut self, ix: usize, cx: &mut Context<Self>) {
        self.tabs.remove(ix);
        // A scrollback of ten thousand lines went with it.
        crate::memory::hand_back_soon(cx);
        if self.active >= self.tabs.len() {
            self.active = self.tabs.len().saturating_sub(1);
        }
        if self.tabs.is_empty() {
            cx.emit(TerminalPanelEvent::Empty);
        }
        cx.notify();
    }

    fn activate(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(tab) = self.tabs.get(ix) {
            self.active = ix;
            tab.view.focus_handle(cx).focus(window, cx);
            cx.notify();
        }
    }

    fn on_next(&mut self, _: &NextTerminalTab, window: &mut Window, cx: &mut Context<Self>) {
        if !self.tabs.is_empty() {
            self.activate((self.active + 1) % self.tabs.len(), window, cx);
        }
    }

    fn on_previous(
        &mut self,
        _: &PreviousTerminalTab,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.tabs.is_empty() {
            self.activate(
                (self.active + self.tabs.len() - 1) % self.tabs.len(),
                window,
                cx,
            );
        }
    }

    fn on_close(&mut self, _: &CloseTerminalTab, window: &mut Window, cx: &mut Context<Self>) {
        self.close_active(cx);
        if !self.tabs.is_empty() {
            self.activate(self.active, window, cx);
        }
    }

    /// Each tab's shell process and label, for the memory indicator.
    pub fn processes(&self, cx: &App) -> Vec<(u32, String)> {
        self.tabs
            .iter()
            .filter_map(|tab| {
                let pid = tab.view.read(cx).pid()?;
                Some((pid, self.tab_label(tab, cx).to_string()))
            })
            .collect()
    }

    fn tab_label(&self, tab: &TerminalTab, cx: &App) -> SharedString {
        let mut label = tab.name.clone().unwrap_or_else(|| {
            let title = tab.view.read(cx).title();
            shorten_title(&title).into()
        });
        if tab.view.read(cx).has_exited() {
            label = format!("{label} (exited)").into();
        }
        label
    }
}

impl Render for TerminalPanel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let this = cx.entity().downgrade();
        let mut bar = TabBar::new("terminal-tabs")
            .small()
            .underline()
            .selected_index(self.active)
            .on_click({
                let this = this.clone();
                move |ix, window, cx| {
                    let ix = *ix;
                    _ = this.update(cx, |panel, cx| {
                        panel.active = ix;
                        if let Some(tab) = panel.tabs.get(ix) {
                            tab.view.focus_handle(cx).focus(window, cx);
                        }
                        cx.notify();
                    });
                }
            });

        for (ix, tab) in self.tabs.iter().enumerate() {
            let label = self.tab_label(tab, cx);
            let this = this.clone();
            bar = bar.child(
                Tab::new().label(label).suffix(
                    Button::new(("close-terminal", tab.id))
                        .icon(IconName::Close)
                        .ghost()
                        .xsmall()
                        .on_click(move |_, _, cx| {
                            _ = this.update(cx, |panel, cx| panel.remove_tab(ix, cx));
                        }),
                ),
            );
        }

        let header = h_flex()
            .w_full()
            .items_center()
            .gap_1()
            .pl_2()
            .border_b_1()
            .border_color(cx.theme().border)
            .child(
                div()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .pr_2()
                    .child("Terminal"),
            )
            .child(div().flex_1().min_w_0().child(bar))
            .child(
                Button::new("new-terminal")
                    .icon(IconName::Plus)
                    .ghost()
                    .xsmall()
                    .tooltip("New terminal tab (Ctrl+Shift+T)")
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.new_terminal(None, None, None, window, cx);
                    })),
            )
            .child(self.render_agents_menu(this.clone()))
            .child(
                Button::new("clear-terminal")
                    .icon(IconName::Delete)
                    .ghost()
                    .xsmall()
                    .tooltip("Clear")
                    .on_click(cx.listener(|this, _, _, cx| {
                        if let Some(tab) = this.tabs.get(this.active) {
                            tab.view.update(cx, |view, cx| view.clear(cx));
                        }
                    })),
            );

        let body = match self.tabs.get(self.active) {
            Some(tab) => div()
                .flex_1()
                .min_h_0()
                .child(tab.view.clone())
                .into_any_element(),
            None => div()
                .flex_1()
                .flex()
                .items_center()
                .justify_center()
                .text_color(cx.theme().muted_foreground)
                .child("No terminal open. Press Alt+F12 or + to start one.")
                .into_any_element(),
        };

        v_flex()
            .key_context("TerminalPanel")
            .on_action(cx.listener(Self::on_next))
            .on_action(cx.listener(Self::on_previous))
            .on_action(cx.listener(Self::on_close))
            .size_full()
            .track_focus(&self.focus_handle)
            .bg(cx.theme().background)
            .child(header)
            .child(body)
    }
}

impl TerminalPanel {
    /// The ⌄ next to +: a shell, the coding agents, Ollama models.
    fn render_agents_menu(&self, this: WeakEntity<Self>) -> impl IntoElement + use<> {
        let agents = self.agents.clone();
        Button::new("terminal-agents")
            .icon(IconName::ChevronDown)
            .ghost()
            .xsmall()
            .tooltip("New tab: shell or coding agent")
            .dropdown_menu_with_anchor(Anchor::TopRight, move |menu, window, cx| {
                let item = |label: SharedString, agent: Option<Agent>| {
                    let this = this.clone();
                    PopupMenuItem::new(label).on_click(move |_, window, cx| {
                        _ = this.update(cx, |panel, cx| match &agent {
                            Some(agent) => panel.start_agent(agent, window, cx),
                            None => {
                                panel.new_terminal(None, None, None, window, cx);
                            }
                        });
                    })
                };
                let mut menu = menu
                    .scrollable(true)
                    .min_w(px(240.))
                    .max_h(px(520.))
                    .item(item("Terminal  (Ctrl+Shift+T)".into(), None))
                    .separator();
                let (local, ollama): (Vec<&Agent>, Vec<&Agent>) =
                    agents.iter().partition(|a| a.source != Source::Ollama);
                if local.is_empty() {
                    menu = menu.item(PopupMenuItem::label("No coding agents found"));
                } else {
                    menu = menu.item(PopupMenuItem::label("Coding Agents"));
                    for agent in local {
                        menu = menu.item(item(agent.name.clone().into(), Some(agent.clone())));
                    }
                }
                if !ollama.is_empty() {
                    let models: Vec<Agent> = ollama.into_iter().cloned().collect();
                    let this = this.clone();
                    menu = menu.separator().submenu(
                        format!("Ollama  ({})", models.len()),
                        window,
                        cx,
                        move |sub, _, _| {
                            let mut sub = sub.scrollable(true).min_w(px(220.)).max_h(px(480.));
                            for model in &models {
                                let this = this.clone();
                                let model = model.clone();
                                sub = sub.item(PopupMenuItem::new(model.name.clone()).on_click(
                                    move |_, window, cx| {
                                        _ = this.update(cx, |panel, cx| {
                                            panel.start_agent(&model, window, cx)
                                        });
                                    },
                                ));
                            }
                            sub
                        },
                    );
                }
                let configure = this.clone();
                menu.separator()
                    .item(
                        PopupMenuItem::new("Configure Agents…").on_click(move |_, _, cx| {
                            _ = configure
                                .update(cx, |_, cx| cx.emit(TerminalPanelEvent::ConfigureAgents));
                        }),
                    )
            })
    }
}

/// Shells report titles like `user@host: ~/project`; keep the useful end.
fn shorten_title(title: &str) -> String {
    let title = title.trim();
    if title.is_empty() {
        return "Local".to_string();
    }
    let short = title.rsplit(": ").next().unwrap_or(title);
    if short.chars().count() > 28 {
        let tail: String = short
            .chars()
            .rev()
            .take(27)
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .collect();
        format!("…{tail}")
    } else {
        short.to_string()
    }
}

pub fn shell_quote(s: &str) -> String {
    if s.chars()
        .all(|c| c.is_ascii_alphanumeric() || "/._-+=:,@".contains(c))
    {
        s.to_string()
    } else {
        format!("'{}'", s.replace('\'', "'\\''"))
    }
}
