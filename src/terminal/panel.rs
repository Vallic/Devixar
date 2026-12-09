//! The bottom tool window: terminal tabs.

use std::path::PathBuf;
use std::rc::Rc;

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::tab::{Tab, TabBar};
use gpui_kit::component::{
    ActiveTheme as _, Icon, IconName, Sizable as _, WindowExt as _, h_flex, v_flex,
};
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
    crate::keymap::bind_built_in(
        cx,
        [
            KeyBinding::new("ctrl-pagedown", NextTerminalTab, Some("TerminalPanel")),
            KeyBinding::new("ctrl-pageup", PreviousTerminalTab, Some("TerminalPanel")),
            KeyBinding::new("ctrl-f4", CloseTerminalTab, Some("TerminalPanel")),
        ],
    );
}

struct TerminalTab {
    id: u64,
    /// The name a task gave its tab; the shell's title otherwise. Tasks find
    /// their tab again by it.
    name: Option<SharedString>,
    /// The name the user gave the tab: it wins over the task's name and over
    /// the titles programs send.
    renamed: Option<SharedString>,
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
    /// Variables the window gives every terminal it starts, such as the
    /// port Claude Code connects to the editor on.
    extra_env: Vec<(String, String)>,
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
            extra_env: Vec::new(),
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

    /// Variables every terminal started from now on gets.
    pub fn set_extra_env(&mut self, env: Vec<(String, String)>) {
        self.extra_env = env;
    }

    /// `own` with the window's variables, which `own` can override.
    fn env_with(&self, own: &[(String, String)]) -> Vec<(String, String)> {
        let mut env = self.extra_env.clone();
        env.extend_from_slice(own);
        env
    }

    /// Opens a tab running `agent` in the project folder.
    pub fn start_agent(&mut self, agent: &Agent, window: &mut Window, cx: &mut Context<Self>) {
        let launch = Launch {
            cwd: Some(self.default_cwd.clone()),
            command: Some(agent.command.clone()),
            task: false,
            env: self.env_with(&agent.env),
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
            env: self.env_with(&[]),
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
        let subscription = cx.subscribe_in(
            &view,
            window,
            move |this, _, event: &TerminalEvent, window, cx| match event {
                TerminalEvent::TitleChanged => cx.notify(),
                TerminalEvent::RenameTab => this.rename_tab(id, window, cx),
                TerminalEvent::NewTab => {
                    this.new_terminal(None, None, None, window, cx);
                }
                TerminalEvent::CloseTab => this.request_close(id, window, cx),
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
            renamed: None,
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
            env: self.env_with(&[]),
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

    /// Asks for a new name for the tab.
    fn rename_tab(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tab) = self.tabs.iter().find(|tab| tab.id == id) else {
            return;
        };
        let current = self.tab_label(tab, cx).to_string();
        let current = current
            .strip_suffix(EXITED)
            .map(str::to_string)
            .unwrap_or(current);
        let this = cx.entity().downgrade();
        crate::search::prompt_text(
            "Rename Terminal Tab",
            current,
            window,
            cx,
            move |name, _, cx| {
                _ = this.update(cx, |panel, cx| {
                    if let Some(tab) = panel.tabs.iter_mut().find(|tab| tab.id == id) {
                        tab.renamed = Some(name.into());
                    }
                    cx.notify();
                });
                true
            },
        );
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
        if let Some(id) = self.tabs.get(self.active).map(|tab| tab.id) {
            self.request_close(id, window, cx);
        }
    }

    /// Closes a tab, after asking when a program still runs in it.
    fn request_close(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tab) = self.tabs.iter().find(|tab| tab.id == id) else {
            return;
        };
        if !running(tab, cx) {
            self.close_tab(id, window, cx);
            return;
        }
        let label = self.tab_label(tab, cx);
        let this = cx.entity().downgrade();
        window.open_alert_dialog(cx, move |alert, _, _| {
            let this = this.clone();
            alert
                .title(format!("Close “{label}”?"))
                .description(
                    "A program is still running in this terminal. Closing the tab ends it.",
                )
                .confirm()
                .ok_text("Close")
                .ok_variant(gpui_kit::component::button::ButtonVariant::Danger)
                .on_ok(move |_, window, cx| {
                    _ = this.update(cx, |panel, cx| panel.close_tab(id, window, cx));
                    true
                })
        });
    }

    fn close_tab(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        let Some(ix) = self.tabs.iter().position(|tab| tab.id == id) else {
            return;
        };
        self.remove_tab(ix, cx);
        if !self.tabs.is_empty() {
            self.activate(self.active, window, cx);
        }
    }

    /// The tabs in which a program still runs: a server, a build, an agent.
    pub fn busy_tabs(&self, cx: &App) -> Vec<SharedString> {
        self.tabs
            .iter()
            .filter(|tab| running(tab, cx))
            .map(|tab| self.tab_label(tab, cx))
            .collect()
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
        let view = tab.view.read(cx);
        label_of(
            tab.renamed.as_deref(),
            tab.name.as_deref(),
            &view.title(),
            view.has_exited(),
        )
        .into()
    }
}

const EXITED: &str = " (exited)";

/// A tab's label: the user's name for it, else the task's, else the title
/// the program sent.
fn label_of(renamed: Option<&str>, name: Option<&str>, title: &str, exited: bool) -> String {
    let mut label = match renamed.or(name) {
        Some(name) => name.to_string(),
        None => shorten_title(title),
    };
    if exited {
        label.push_str(EXITED);
    }
    label
}

/// Whether a program other than the shell runs in the tab's foreground.
/// Windows' console cannot tell: there it is never so.
fn running(tab: &TerminalTab, cx: &App) -> bool {
    let view = tab.view.read(cx);
    // An ended shell's terminal may since be another's.
    !view.has_exited() && view.is_busy()
}

impl Render for TerminalPanel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let this = cx.entity().downgrade();
        let ids: Rc<Vec<u64>> = Rc::new(self.tabs.iter().map(|tab| tab.id).collect());
        // The editor's tabs, a size up: told apart at a glance, the names
        // readable, the close button not next to the name.
        let mut bar = TabBar::new("terminal-tabs")
            .selected_index(self.active)
            .context_menu({
                let this = this.clone();
                move |ix, menu, _, cx| {
                    let Some(&id) = ids.get(ix) else {
                        return menu;
                    };
                    let close = crate::shortcuts::menu_label("Close Tab", &CloseTerminalTab, cx);
                    let item =
                        |label: &str, f: fn(&mut Self, u64, &mut Window, &mut Context<Self>)| {
                            let this = this.clone();
                            PopupMenuItem::new(label.to_string()).on_click(move |_, window, cx| {
                                _ = this.update(cx, |panel, cx| f(panel, id, window, cx));
                            })
                        };
                    menu.item(item("Rename…", Self::rename_tab))
                        .separator()
                        .item(item(&close, Self::request_close))
                }
            });

        let close_tip = match crate::shortcuts::action_key(&CloseTerminalTab, cx) {
            keys if keys.is_empty() => "Close tab".to_string(),
            keys => format!("Close tab ({keys})"),
        };
        for tab in &self.tabs {
            let label = self.tab_label(tab, cx);
            let (this, id) = (this.clone(), tab.id);
            let on_click = {
                let this = this.clone();
                move |event: &ClickEvent, window: &mut Window, cx: &mut App| {
                    _ = this.update(cx, |panel, cx| {
                        if let Some(ix) = panel.tabs.iter().position(|tab| tab.id == id) {
                            panel.activate(ix, window, cx);
                        }
                        // A double click renames, as in JetBrains IDEs.
                        if event.click_count() >= 2 {
                            panel.rename_tab(id, window, cx);
                        }
                    });
                }
            };
            bar = bar.child(
                Tab::new()
                    .prefix(
                        Icon::new(IconName::SquareTerminal)
                            .size_4()
                            .text_color(cx.theme().muted_foreground)
                            .ml_2(),
                    )
                    .child(label)
                    .on_click(on_click)
                    .suffix(
                        div().pl_2().child(
                            Button::new(("close-terminal", tab.id))
                                .icon(IconName::Close)
                                .ghost()
                                .small()
                                .tooltip(close_tip.clone())
                                .on_click(move |_, window, cx| {
                                    _ = this.update(cx, |panel, cx| {
                                        panel.request_close(id, window, cx)
                                    });
                                }),
                        ),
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
                    .text_sm()
                    .font_weight(FontWeight::SEMIBOLD)
                    .pr_2()
                    .child("Terminal"),
            )
            .child(div().flex_1().min_w_0().child(bar))
            .child(
                Button::new("new-terminal")
                    .icon(IconName::Plus)
                    .ghost()
                    .small()
                    .tooltip(crate::shortcuts::hint(
                        "New terminal tab",
                        "new-terminal-or-agent",
                        cx,
                    ))
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.new_terminal(None, None, None, window, cx);
                    })),
            )
            .child(self.render_agents_menu(this.clone()))
            .child(
                Button::new("clear-terminal")
                    .icon(IconName::Delete)
                    .ghost()
                    .small()
                    .tooltip("Clear the output and its scrollback")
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
                .child(format!(
                    "No terminal open. Press {} or + to start one.",
                    crate::shortcuts::key("toggle-terminal", cx)
                ))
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
            .small()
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
                    .item(item(
                        crate::shortcuts::hint("Terminal", "new-terminal-or-agent", cx).into(),
                        None,
                    ))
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

#[cfg(test)]
mod tests {
    use super::{label_of, shorten_title};

    #[test]
    fn a_tab_is_called_what_the_user_named_it() {
        assert_eq!(
            label_of(Some("api"), Some("npm run dev"), "~/x", false),
            "api"
        );
        assert_eq!(
            label_of(None, Some("npm run dev"), "~/x", false),
            "npm run dev"
        );
        assert_eq!(label_of(None, None, "user@host: ~/x", false), "~/x");
        assert_eq!(label_of(Some("api"), None, "", true), "api (exited)");
    }

    #[test]
    fn long_titles_keep_their_end() {
        assert_eq!(shorten_title(""), "Local");
        assert_eq!(shorten_title("user@host: ~/src"), "~/src");
        let long = "/home/someone/projects/a/very/long/folder/name";
        let short = shorten_title(long);
        assert_eq!(short.chars().count(), 28);
        assert!(short.starts_with('…') && short.ends_with("folder/name"));
    }
}
