//! The Settings dialog (Ctrl+Alt+S, or the gear in the title bar): every
//! option in settings.toml, plus language servers, documentation, extensions,
//! the keymap and the project's tasks, in one place.
//!
//! A change is written to settings.toml at once (its comments are kept) and
//! applied without a restart.

use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::searchable_list::{SearchableListDelegate, SearchableListItem};
use gpui_kit::component::select::{Select, SelectEvent, SelectState};
use gpui_kit::component::setting::{
    NumberFieldOptions, RenderOptions, SelectIndex, SettingField, SettingGroup, SettingItem,
    SettingPage, SettingSection, Settings as SettingsPanel, SettingsState,
};
use gpui_kit::component::tag::Tag;
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, IndexPath, Sizable as _, WindowExt as _, h_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;

use crate::lsp::Health;
use crate::settings::Settings;
use crate::workspace::Workspace;

/// The pages, in the order they are listed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Page {
    About,
    Appearance,
    Editor,
    CodeStyle,
    VersionControl,
    Debugger,
    Agents,
    LanguageServers,
    Documentation,
    Extensions,
    TrustedProjects,
    Keymap,
    Import,
    Tasks,
}

pub fn open(page: Page, workspace: WeakEntity<Workspace>, window: &mut Window, cx: &mut App) {
    let state = cx.new(|cx| SettingsState::new(window, cx));
    let association = cx.new(|cx| InputState::new(window, cx).placeholder("*.install = php"));
    let add_association = association.clone();
    let subscription = window.subscribe(
        &association,
        cx,
        move |_, event: &InputEvent, window, cx| {
            if let InputEvent::PressEnter { .. } = event {
                add_file_association(&add_association, window, cx);
            }
        },
    );
    let agent = cx.new(|cx| InputState::new(window, cx).placeholder("Name = command"));
    let add_agent_input = agent.clone();
    let agent_subscription =
        window.subscribe(&agent, cx, move |_, event: &InputEvent, window, cx| {
            if let InputEvent::PressEnter { .. } = event {
                add_agent(&add_agent_input, window, cx);
            }
        });
    let ollama =
        cx.new(|cx| InputState::new(window, cx).placeholder("gpu-box or http://10.0.0.5:11434"));
    let add_ollama_input = ollama.clone();
    let ollama_subscription =
        window.subscribe(&ollama, cx, move |_, event: &InputEvent, window, cx| {
            if let InputEvent::PressEnter { .. } = event {
                add_ollama_host(&add_ollama_input, window, cx);
            }
        });
    let docs_language = cx.new(|cx| InputState::new(window, cx).placeholder("php = php, symfony"));
    let add_docs_input = docs_language.clone();
    let docs_subscription = window.subscribe(
        &docs_language,
        cx,
        move |_, event: &InputEvent, window, cx| {
            if let InputEvent::PressEnter { .. } = event {
                add_language_docsets(&add_docs_input, window, cx);
            }
        },
    );
    let extension_source = cx.new(|cx| {
        InputState::new(window, cx)
            .placeholder("https://github.com/valicm/devixar-wakatime, or a folder")
    });
    let extension_busy = Rc::new(RefCell::new(None));
    let extension_subscription = window.subscribe(&extension_source, cx, {
        let (input, busy) = (extension_source.clone(), extension_busy.clone());
        move |_, event: &InputEvent, window, cx| {
            if let InputEvent::PressEnter { .. } = event {
                install_extension(&input, &busy, window, cx);
            }
        }
    });
    let (fonts, font_subscriptions) = FontSelects::new(window, cx);
    // Filled before the first frame, but not from here: this runs inside an
    // update of the workspace, which `gather` reads.
    let probed = Rc::new(RefCell::new(Probed::default()));
    cx.defer({
        let (probed, workspace) = (probed.clone(), workspace.clone());
        move |cx| {
            Probed::refresh(&probed, &workspace, cx);
        }
    });
    // A changed setting shows at once (the Go debugger's path, an error in
    // settings.toml); what changes outside the window, within `PROBE_EVERY`.
    let probed_subscription = cx.observe_global::<Settings>({
        let (probed, workspace) = (probed.clone(), workspace.clone());
        move |cx| {
            Probed::refresh(&probed, &workspace, cx);
        }
    });
    let probing = window.spawn(cx, {
        let (probed, workspace) = (Rc::downgrade(&probed), workspace.clone());
        async move |cx| {
            loop {
                cx.background_executor().timer(PROBE_EVERY).await;
                let Some(probed) = probed.upgrade() else {
                    break;
                };
                let refreshed = cx.update(|window, cx| {
                    if Probed::refresh(&probed, &workspace, cx) {
                        window.refresh();
                    }
                });
                if refreshed.is_err() {
                    break;
                }
            }
        }
    });
    // Dropped with the dialog: the subscriptions end, and so does the task.
    let subscription = Rc::new((
        subscription,
        agent_subscription,
        ollama_subscription,
        docs_subscription,
        extension_subscription,
        font_subscriptions,
        probed_subscription,
        probing,
    ));
    let inputs = Inputs {
        association,
        agent,
        ollama,
        docs_language,
        extension_source,
        extension_busy,
        fonts,
        probed,
    };
    state.update(cx, |state, cx| {
        state.set_selected_index(
            SelectIndex {
                page_ix: page as usize,
                group_ix: None,
            },
            cx,
        );
    });
    window.open_dialog(cx, move |dialog, window, cx| {
        let _keep = subscription.clone();
        let height = (window.viewport_size().height - px(220.)).clamp(px(300.), px(680.));
        let panel = SettingsPanel::new("devixar-settings")
            .state(&state)
            .sidebar_width(px(210.))
            .section(
                SettingSection::new(crate::APP_TITLE).pages(general_pages(&workspace, &inputs, cx)),
            )
            .when(workspace.upgrade().is_some(), |panel| {
                panel.section(
                    SettingSection::new(project_heading(&workspace, cx))
                        .page(tasks_page(&workspace, cx)),
                )
            });
        dialog
            .title("Settings")
            .w(px(1000.))
            // Enter in a text field adds what it holds (an agent, a file
            // association, an extension to install); it does not close
            // Settings, which has no OK. Escape does.
            .on_ok(|_, _, _| false)
            .child(div().h(height).child(panel))
            .footer(footer(&workspace, &inputs.probed.borrow(), cx))
    });
}

fn project_heading(workspace: &WeakEntity<Workspace>, cx: &App) -> SharedString {
    workspace
        .upgrade()
        .map(|ws| format!("Project: {}", ws.read(cx).project_name()).into())
        .unwrap_or_else(|| "Project".into())
}

/// Writes one option and applies the new settings.
/// A settings group whose title is bold, with a line above it to set it
/// apart from the group before. (GPUI Kit draws group titles small and
/// muted, so the title is the group's first item.) The title hides while
/// searching, when only matching settings show.
pub(crate) fn section(title: impl Into<SharedString>) -> SettingGroup {
    let title: SharedString = title.into();
    SettingGroup::new().item(SettingItem::render(move |options, _, cx| {
        let theme = cx.theme();
        div()
            .w_full()
            .when(options.group_ix() > 0, |this| {
                this.border_t_1().border_color(theme.border).pt_4()
            })
            .text_lg()
            .font_weight(FontWeight::BOLD)
            .text_color(theme.foreground)
            .child(title.clone())
    }))
}

fn save(key: &str, value: impl Into<toml_edit::Value>, cx: &mut App) {
    match Settings::set(key, value) {
        Ok(()) => cx.set_global(Settings::load()),
        Err(err) => log::warn!("{err}"),
    }
}

/// Runs a Find Action id on the workspace, after closing the dialog.
fn action_button(
    id: &'static str,
    label: &'static str,
    action: &'static str,
    workspace: &WeakEntity<Workspace>,
) -> Button {
    let workspace = workspace.clone();
    Button::new(id)
        .label(label)
        .outline()
        .small()
        .on_click(move |_, window, cx| {
            window.close_dialog(cx);
            _ = workspace.update(cx, |ws, cx| ws.run_action(action, window, cx));
        })
}

fn folder_button(id: &'static str, dir: std::path::PathBuf) -> Button {
    Button::new(id)
        .label("Open Folder")
        .outline()
        .small()
        .on_click(move |_, _, cx| {
            let _ = std::fs::create_dir_all(&dir);
            cx.open_with_system(&dir);
        })
}

/// The settings' text inputs, which live as long as the dialog.
#[derive(Clone)]
struct Inputs {
    association: Entity<InputState>,
    agent: Entity<InputState>,
    ollama: Entity<InputState>,
    docs_language: Entity<InputState>,
    /// A git URL or folder to install an extension from.
    extension_source: Entity<InputState>,
    /// What is being done to extensions in the background, while it is.
    extension_busy: Rc<RefCell<Option<String>>>,
    fonts: FontSelects,
    probed: Rc<RefCell<Probed>>,
}

/// How often an open Settings window looks again at what `Probed` holds, for
/// what changes outside it: a language server that finished installing, a
/// theme file saved by another program.
const PROBE_EVERY: Duration = Duration::from_millis(1500);

/// What the pages show that takes a look at the disk, at PATH or at another
/// editor's files to find out.
///
/// The window builds all its pages again for every frame it draws, so none of
/// this is looked up there: it is gathered when the window opens, when a
/// setting changes and every `PROBE_EVERY`, and the pages read it from here.
#[derive(Default, PartialEq)]
struct Probed {
    ui_themes: Vec<(SharedString, SharedString)>,
    syntax_themes: Vec<(SharedString, SharedString)>,
    agents: Vec<crate::agents::KnownStatus>,
    ollama: bool,
    /// Why Devixar Agent's sandbox cannot be had here; None: it can.
    sandbox_missing: Option<String>,
    /// The Debugger page's note on the Go debugger.
    dlv: String,
    /// Other editors to import from: name, whether it is a JetBrains IDE,
    /// and its settings folder.
    import_sources: Vec<(String, bool, PathBuf)>,
    servers: Vec<crate::lsp::ServerStatus>,
    keymap_preset: SharedString,
    /// Why settings.toml cannot be read, when it cannot.
    file_error: Option<String>,
}

impl Probed {
    fn gather(workspace: &WeakEntity<Workspace>, cx: &App) -> Self {
        let mut import_sources = Vec::new();
        // One per product: its newest version.
        for found in crate::import::jetbrains_products() {
            import_sources.push((found.name, true, found.dir));
        }
        for found in crate::import::vscode_installations() {
            import_sources.push((found.name, false, found.dir));
        }
        let preset = crate::keymap::load()
            .map(|k| k.preset.to_lowercase())
            .unwrap_or_default();
        Self {
            ui_themes: crate::themes::ui_choices(&crate::themes::ui_themes())
                .into_iter()
                .map(|n| (n.clone().into(), n.into()))
                .collect(),
            syntax_themes: crate::themes::choices(&crate::themes::syntax_themes())
                .into_iter()
                .map(|(name, _)| (name.clone().into(), name.into()))
                .collect(),
            agents: crate::agents::known_statuses(),
            ollama: crate::languages::which("ollama").is_some(),
            sandbox_missing: crate::sandbox::availability().err(),
            dlv: crate::debugger::find_dlv(Settings::global(cx))
                .map(|p| format!("In use: {}.", crate::projects::tilde(&p)))
                .unwrap_or_else(|| {
                    "Not found: go install github.com/go-delve/delve/cmd/dlv@latest".into()
                }),
            import_sources,
            servers: workspace
                .upgrade()
                .map(|ws| ws.read(cx).lsp().read(cx).statuses(cx))
                .unwrap_or_default(),
            keymap_preset: if preset == "vscode" {
                "vscode".into()
            } else {
                "default".into()
            },
            file_error: Settings::file_error(),
        }
    }

    /// Gathers again and says whether anything is different.
    fn refresh(shared: &RefCell<Self>, workspace: &WeakEntity<Workspace>, cx: &App) -> bool {
        let fresh = Self::gather(workspace, cx);
        let changed = *shared.borrow() != fresh;
        if changed {
            *shared.borrow_mut() = fresh;
        }
        changed
    }
}

/// One of the two font settings.
#[derive(Clone, Copy, PartialEq)]
enum FontSetting {
    Interface,
    Editor,
}

impl FontSetting {
    fn key(self) -> &'static str {
        match self {
            Self::Interface => "ui_font",
            Self::Editor => "mono_font",
        }
    }

    /// The family the setting names; empty for the default.
    fn value(self, cx: &App) -> SharedString {
        let settings = Settings::global(cx);
        let font = match self {
            Self::Interface => &settings.ui_font,
            Self::Editor => &settings.mono_font,
        };
        font.trim().to_string().into()
    }
}

/// A font to choose in a font setting.
#[derive(Clone)]
struct FontChoice {
    /// The setting's value: the family, or empty for the default.
    family: SharedString,
    title: SharedString,
    /// Shown after the title, muted.
    note: Option<SharedString>,
}

impl SearchableListItem for FontChoice {
    type Value = SharedString;

    fn title(&self) -> SharedString {
        self.title.clone()
    }

    fn value(&self) -> &SharedString {
        &self.family
    }

    fn render(&self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        h_flex()
            .gap_2()
            .child(self.title.clone())
            .when_some(self.note.clone(), |row, note| {
                row.child(
                    div()
                        .text_xs()
                        .text_color(cx.theme().muted_foreground)
                        .child(note),
                )
            })
    }
}

/// The fonts of a font setting: one group without a title, or groups that
/// all have one, as headings. Searching leaves the fonts whose name contains
/// what was typed.
struct FontList {
    groups: Vec<(SharedString, Vec<FontChoice>)>,
    /// What the search leaves: each group to show, with its rows.
    shown: Vec<(usize, Vec<usize>)>,
}

impl FontList {
    fn new(groups: Vec<(SharedString, Vec<FontChoice>)>) -> Self {
        let mut list = Self {
            groups,
            shown: Vec::new(),
        };
        list.search("");
        list
    }

    fn search(&mut self, query: &str) {
        let query = query.trim().to_lowercase();
        self.shown = self
            .groups
            .iter()
            .enumerate()
            .filter_map(|(group, (_, fonts))| {
                let rows: Vec<usize> = fonts
                    .iter()
                    .enumerate()
                    .filter(|(_, font)| font.title.to_lowercase().contains(&query))
                    .map(|(row, _)| row)
                    .collect();
                (!rows.is_empty()).then_some((group, rows))
            })
            .collect();
    }

    /// The setting's choices, from what is installed.
    fn of(setting: FontSetting, cx: &App) -> Self {
        let installed = crate::fonts::installed(cx);
        let lists = crate::fonts::lists(installed, crate::fonts::scanned());
        let (interface_default, editor_default) = crate::themes::default_font_names(cx);
        let default = match setting {
            FontSetting::Interface => interface_default,
            FontSetting::Editor => editor_default,
        };
        Self::build(
            setting,
            &lists,
            installed,
            &default,
            setting.value(cx),
            crate::themes::has_real_bold,
        )
    }

    /// The default, the font the setting names (`current`) when that is not
    /// one of the list, then the fonts to choose from. The editor's has the
    /// monospace fonts first, once the font files are read.
    fn build(
        setting: FontSetting,
        lists: &crate::fonts::Lists,
        installed: &[String],
        default: &str,
        current: SharedString,
        has_real_bold: impl Fn(&str) -> Option<bool>,
    ) -> Self {
        let mut first = vec![FontChoice {
            family: SharedString::default(),
            title: format!("Default ({default})").into(),
            note: None,
        }];
        if !current.is_empty() && !lists.all.iter().any(|family| *family == *current) {
            let note = if installed.iter().any(|family| *family == *current) {
                "has no letters"
            } else {
                "not installed"
            };
            first.push(FontChoice {
                family: current.clone(),
                title: current,
                note: Some(note.into()),
            });
        }
        let choice = |family: &String| FontChoice {
            family: family.clone().into(),
            title: family.clone().into(),
            // The interface is where bold text is: headings, the open tab.
            note: (setting == FontSetting::Interface && has_real_bold(family) == Some(false))
                .then(|| "no bold".into()),
        };
        if setting == FontSetting::Interface || lists.monospace.is_empty() {
            first.extend(lists.all.iter().map(choice));
            return Self::new(vec![(SharedString::default(), first)]);
        }
        // Every group has a heading or none has: the list takes the height
        // of all headings from the first group's.
        first.extend(lists.monospace.iter().map(choice));
        let other = lists
            .all
            .iter()
            .filter(|family| !lists.monospace.contains(family))
            .map(choice)
            .collect();
        Self::new(vec![
            ("Monospace".into(), first),
            ("Other fonts".into(), other),
        ])
    }
}

impl SearchableListDelegate for FontList {
    type Item = FontChoice;

    fn sections_count(&self, _: &App) -> usize {
        self.shown.len()
    }

    fn items_count(&self, section: usize) -> usize {
        self.shown.get(section).map_or(0, |(_, rows)| rows.len())
    }

    fn item(&self, ix: IndexPath) -> Option<&FontChoice> {
        let (group, rows) = self.shown.get(ix.section)?;
        self.groups.get(*group)?.1.get(*rows.get(ix.row)?)
    }

    fn position<V>(&self, value: &V) -> Option<IndexPath>
    where
        Self::Item: SearchableListItem<Value = V>,
        V: PartialEq,
    {
        for (section, (group, rows)) in self.shown.iter().enumerate() {
            let fonts = &self.groups.get(*group)?.1;
            let row = rows
                .iter()
                .position(|row| fonts.get(*row).is_some_and(|font| font.value() == value));
            if let Some(row) = row {
                return Some(IndexPath::default().section(section).row(row));
            }
        }
        None
    }

    fn perform_search(&mut self, query: &str, _: &mut Window, _: &mut App) -> Task<()> {
        self.search(query);
        Task::ready(())
    }

    fn render_section_header(
        &self,
        section: usize,
        _: &mut Window,
        cx: &mut App,
    ) -> Option<AnyElement> {
        let (group, _) = self.shown.get(section)?;
        let title = self.groups.get(*group)?.0.clone();
        (!title.is_empty()).then(|| {
            div()
                .px_2()
                .pt_1p5()
                .pb_0p5()
                .text_xs()
                .text_color(cx.theme().muted_foreground)
                .child(title)
                .into_any_element()
        })
    }
}

/// The lists of the two font settings.
#[derive(Clone)]
struct FontSelects {
    interface: Entity<SelectState<FontList>>,
    editor: Entity<SelectState<FontList>>,
}

impl FontSelects {
    /// The two lists, and what keeps them going while the dialog is open.
    fn new(window: &mut Window, cx: &mut App) -> (Self, Vec<Subscription>) {
        let mut subscriptions = Vec::new();
        let mut select = |setting: FontSetting, cx: &mut App| {
            let list = FontList::of(setting, cx);
            let selected = list.position(&setting.value(cx));
            let state = cx.new(|cx| SelectState::new(list, selected, window, cx).searchable(true));
            subscriptions.push(window.subscribe(
                &state,
                cx,
                move |_, event: &SelectEvent<FontList>, _, cx| {
                    let SelectEvent::Confirm(family) = event;
                    if let Some(family) = family
                        && *family != setting.value(cx)
                    {
                        save(setting.key(), family.to_string(), cx);
                    }
                },
            ));
            state
        };
        let selects = Self {
            interface: select(FontSetting::Interface, cx),
            editor: select(FontSetting::Editor, cx),
        };
        let weak = [
            (selects.interface.downgrade(), FontSetting::Interface),
            (selects.editor.downgrade(), FontSetting::Editor),
        ];
        let handle = window.window_handle();
        // A font set from elsewhere: an import, or the settings file.
        subscriptions.push(cx.observe_global::<Settings>({
            let weak = weak.clone();
            move |cx| {
                _ = handle.update(cx, |_, window, cx| {
                    for (state, setting) in &weak {
                        let Some(state) = state.upgrade() else {
                            continue;
                        };
                        if state.read(cx).selected_value() != Some(&setting.value(cx)) {
                            sync_font_select(&state, *setting, window, cx);
                        }
                    }
                });
            }
        }));
        // Which fonts have letters and which are monospace is in the font
        // files: read once, off the main thread, and the lists follow.
        if crate::fonts::scanned().is_none() {
            cx.spawn(async move |cx| {
                let scan = cx
                    .background_executor()
                    .spawn(async { crate::fonts::scan() })
                    .await;
                crate::fonts::keep_scan(scan);
                _ = handle.update(cx, |_, window, cx| {
                    for (state, setting) in &weak {
                        if let Some(state) = state.upgrade() {
                            sync_font_select(&state, *setting, window, cx);
                        }
                    }
                });
            })
            .detach();
        }
        (selects, subscriptions)
    }
}

/// Puts a font setting's list and its selection in line with the settings.
fn sync_font_select(
    state: &Entity<SelectState<FontList>>,
    setting: FontSetting,
    window: &mut Window,
    cx: &mut App,
) {
    let list = FontList::of(setting, cx);
    let value = setting.value(cx);
    state.update(cx, |state, cx| {
        state.set_items(list, window, cx);
        state.set_selected_value(&value, window, cx);
    });
}

/// A font setting's field: the fonts to choose from, with a search field.
fn font_field(state: &Entity<SelectState<FontList>>, options: &RenderOptions) -> Select<FontList> {
    // Wide enough for the longer names; the list below is as wide.
    Select::new(state)
        .with_size(options.size())
        .map(|select| {
            if options.layout() == Axis::Horizontal {
                select.w_72()
            } else {
                select.w_full()
            }
        })
        .search_placeholder("Search fonts")
}

fn general_pages(workspace: &WeakEntity<Workspace>, inputs: &Inputs, cx: &App) -> Vec<SettingPage> {
    // Same order as `Page`.
    let probed = inputs.probed.borrow();
    vec![
        crate::about::page(cx),
        appearance_page(workspace, &inputs.fonts, &probed, cx),
        editor_page(&inputs.association, cx),
        code_style_page(workspace, cx),
        version_control_page(),
        debugger_page(&probed),
        agents_page(&inputs.agent, &inputs.ollama, &probed, cx),
        servers_page(workspace, &probed),
        docs_page(workspace, &inputs.docs_language, cx),
        extensions_page(inputs, cx),
        trusted_page(workspace, cx),
        keymap_page(workspace, &inputs.probed),
        import_page(&probed),
    ]
}

/// Adds the input's Ollama server to `ollama_hosts`.
fn add_ollama_host(input: &Entity<InputState>, window: &mut Window, cx: &mut App) {
    let host = crate::agents::normalize_host(&input.read(cx).value());
    if host.is_empty() {
        return;
    }
    let mut hosts = Settings::global(cx).ollama_hosts.clone();
    if !hosts
        .iter()
        .any(|h| crate::agents::normalize_host(h) == host)
    {
        hosts.push(host.clone());
    }
    match Settings::set(
        "ollama_hosts",
        hosts
            .iter()
            .map(String::as_str)
            .collect::<toml_edit::Array>(),
    ) {
        Ok(()) => {
            input.update(cx, |input, cx| input.set_value("", window, cx));
            cx.set_global(Settings::load());
            // Tell at once whether the server answers.
            let check = host.clone();
            let task = cx.background_spawn(async move { crate::agents::remote_models(&check) });
            window
                .spawn(cx, async move |cx| {
                    let message = match task.await {
                        Ok(models) => format!(
                            "Ollama at {host}: {} model{}.",
                            models.len(),
                            if models.len() == 1 { "" } else { "s" }
                        ),
                        Err(err) => format!("Ollama at {host} does not answer: {err}"),
                    };
                    _ = cx.update(|window, cx| window.push_notification(message, cx));
                })
                .detach();
        }
        Err(err) => window.push_notification(err, cx),
    }
}

/// Adds "Name = command" from the input to `[agents]`.
fn add_agent(input: &Entity<InputState>, window: &mut Window, cx: &mut App) {
    let text = input.read(cx).value().to_string();
    let Some((name, command)) = crate::agents::parse_entry(&text) else {
        window.push_notification(
            "Write it as Name = command, e.g. Aider (local) = aider --model ollama_chat/qwen3",
            cx,
        );
        return;
    };
    match Settings::set_in(&["agents", &name], command) {
        Ok(()) => {
            input.update(cx, |input, cx| input.set_value("", window, cx));
            cx.set_global(Settings::load());
        }
        Err(err) => window.push_notification(err, cx),
    }
}

fn agents_page(
    input: &Entity<InputState>,
    ollama: &Entity<InputState>,
    probed: &Probed,
    cx: &App,
) -> SettingPage {
    let found = probed.agents.iter().map(|status| {
        let installed = status.path.is_some();
        let detail = match &status.path {
            Some(path) => format!("{} · {}", status.executable, crate::projects::tilde(path)),
            None => format!(
                "`{}` not found on PATH or in your user folders.",
                status.executable
            ),
        };
        SettingItem::new(
            status.name,
            SettingField::render(move |_, _, _| {
                if installed {
                    Tag::success().outline().small().child("Found")
                } else {
                    Tag::secondary().outline().small().child("Not installed")
                }
            }),
        )
        .description(detail)
    });
    let input = input.clone();
    let custom = SettingItem::new(
        "Your agents",
        SettingField::render(move |_, _, cx| {
            let theme = cx.theme().clone();
            let mut list = gpui_kit::component::v_flex().gap_1().w(px(520.));
            for (name, command) in &Settings::global(cx).agents {
                let remove = name.clone();
                list = list.child(
                    h_flex()
                        .gap_2()
                        .text_sm()
                        .child(div().w(px(160.)).overflow_hidden().child(name.clone()))
                        .child(div().flex_1().overflow_hidden().font_family(theme.mono_font_family.clone()).child(command.clone()))
                        .child(
                            Button::new(SharedString::from(format!("agent-remove-{name}")))
                                .icon(IconName::Close)
                                .ghost()
                                .xsmall()
                                .tooltip("Remove")
                                .on_click(move |_, _, cx| {
                                    if let Err(err) = Settings::unset_in(&["agents", &remove]) {
                                        log::warn!("{err}");
                                    }
                                    cx.set_global(Settings::load());
                                }),
                        ),
                );
            }
            let add = input.clone();
            list.child(
                h_flex()
                    .gap_2()
                    .child(div().flex_1().child(Input::new(&input).small()))
                    .child(Button::new("agent-add").label("Add").outline().small().on_click(move |_, window, cx| add_agent(&add, window, cx))),
            )
        }),
    )
    .layout(Axis::Vertical)
    .description(
        "Any command that runs in a terminal: an agent with a local model, a wrapper script, an agent with extra flags. \
         For example: Aider (local) = aider --model ollama_chat/qwen3 · Codex on Ollama = codex --oss -m gpt-oss:20b · \
         Claude (Opus) = claude --model opus",
    );
    SettingPage::new("Coding Agents")
        .icon(IconName::Bot)
        .description(
            "Agents start in a new terminal tab in the project folder, from the ⌄ next to the terminal’s + or Find Action → Start Coding Agent. \
             They edit files there; open files reload as they change.",
        )
        .group(SettingGroup::new().item(custom))
        .group(
            section("Claude Code").item(
                SettingItem::new(
                    "Show its edits in the editor",
                    SettingField::switch(|cx| Settings::global(cx).claude_code_ide, |value, cx| save("claude_code_ide", value, cx)),
                )
                .description(format!(
                    "Claude Code started in a terminal here shows each change as a diff over the editor, to Accept or Reject \
                     (or answer in Claude Code). It also sees the selection and the errors the language servers report; \
                     {} mentions the open file and the selected lines. In a terminal started elsewhere, run /ide.",
                    crate::shortcuts::key("mention-in-claude", cx)
                )),
            ),
        )
        .group(
            section("Gemini CLI").item(
                SettingItem::new(
                    "Show its edits in the editor",
                    SettingField::switch(|cx| Settings::global(cx).gemini_cli_ide, |value, cx| save("gemini_cli_ide", value, cx)),
                )
                .description(
                    // A word joiner and a no-break space keep the command on one line.
                    "Gemini CLI started in a terminal here shows each change as a diff over the editor, to Accept or Reject \
                     (or answer in Gemini CLI). It also knows which files are open, where the cursor is and what is selected. \
                     Turn it on once in Gemini CLI with /\u{2060}ide\u{a0}enable; its own offer to connect looks for an extension \
                     Devixar does not need.",
                ),
            ),
        )
        .group(
            section("Devixar Agent").item(ai_providers_item()).item(
                SettingItem::new(
                    "Model calls per prompt",
                    SettingField::number_input(
                        NumberFieldOptions {
                            min: 0.,
                            max: 10000.,
                            step: 10.,
                        },
                        |cx| Settings::global(cx).agent_max_steps as f64,
                        |value, cx| save("agent_max_steps", value.round() as i64, cx),
                    )
                    .default_value(crate::builtin_agent::DEFAULT_MAX_STEPS as f64),
                )
                .description(
                    "How many times Devixar Agent may call the model for one prompt: each round of \
                     reading, searching, editing or running a command is one. At the limit it stops, \
                     and \"go on\" carries on. 0: no limit; Esc stops it any time.",
                ),
            ),
        )
        .group(sandbox_section(probed.sandbox_missing.as_deref()))
        .group(
            section("Ollama")
                .item(
                    SettingItem::new(
                        "List local models",
                        SettingField::switch(|cx| Settings::global(cx).ollama_models_in_menu, |value, cx| save("ollama_models_in_menu", value, cx)),
                    )
                    .description(if probed.ollama {
                        "Each model from `ollama list` starts a chat with `ollama run <model>`. Embedding models are left out."
                    } else {
                        "Ollama is not installed. With it, each local model gets an entry that runs `ollama run <model>`."
                    }),
                )
                .item(ollama_hosts_item(ollama)),
        )
        .group(section("Found on this computer").items(found))
}

/// The sandbox Devixar Agent's commands run in: on or off, asking or not,
/// network, leaving it. Its lists are in settings.toml.
fn sandbox_section(missing: Option<&str>) -> SettingGroup {
    let switch = |title: &'static str, key: &'static str, get: fn(&Settings) -> bool| {
        SettingItem::new(
            title,
            SettingField::switch(
                move |cx| get(Settings::global(cx)),
                move |value, cx| save(key, value, cx),
            ),
        )
    };
    let about = match missing {
        None => "Devixar Agent's commands can write only to the project, the temporary folder and package \
                   caches, and cannot read ~/.ssh, ~/.aws and other secrets; the project's .devixar, .git/hooks \
                   and .git/config stay read-only. Off: commands run as they are, asking first; Hidden files \
                   and Protected files still hold for the agent's own reads and edits."
            .to_string(),
        Some(why) => format!(
            "Not available here: {why}. Commands run as they are, asking first; Hidden files and Protected \
             files still hold for the agent's own reads and edits."
        ),
    };
    section("Sandbox")
        .item(switch("Run commands in a sandbox", "sandbox.enabled", |s| s.sandbox.enabled).description(about))
        .item(
            switch("Run sandboxed commands without asking", "sandbox.auto_allow", |s| s.sandbox.auto_allow)
                .description("In Ask mode, the sandbox stands in for the question. Commands outside it still ask."),
        )
        .item(
            SettingItem::new(
                "Writable folders",
                list_input("sandbox.allow_write", |s| &s.sandbox.allow_write, false),
            )
            .layout(Axis::Vertical)
            .description(
                "Where sandboxed commands may write besides the project and the temporary folder: \
                 package managers' caches. ~ is your home folder. An entry ending in / is a folder, \
                 made when missing if its parent is there; one without it may be a file. Commas \
                 between them.",
            ),
        )
        .item(
            SettingItem::new(
                "Hidden files",
                list_input("sandbox.deny_read", |s| &s.sandbox.deny_read, false),
            )
            .layout(Axis::Vertical)
            .description(
                "Files and folders that commands, the agent's read_file and its search cannot read: \
                 keys, tokens and other secrets. ~ is your home folder; in the project unless they \
                 start with ~/ or /. Patterns too: **/.env is .env in every folder of the project, \
                 *.pem those in its top folder. Commas between them.",
            ),
        )
        .item(
            SettingItem::new(
                "Protected files",
                list_input("sandbox.deny_write", |s| &s.sandbox.deny_write, false),
            )
            .layout(Axis::Vertical)
            .description(
                "Files and folders that stay read-only, for commands and the agent's own edits: ones \
                 that could make Devixar, Git or another editor run something later. In the project, \
                 unless they start with ~/ or /; patterns such as **/.env too. One not there yet \
                 cannot be made either. Commas between them.",
            ),
        )
        .item(
            switch("Network in the sandbox", "sandbox.network", |s| s.sandbox.network)
                .description(
                    "Off: commands reach no network, not even servers on this computer (localhost), \
                     nor look names up, so nothing they run can send the project anywhere.",
                ),
        )
        .item(
            SettingItem::new(
                "Allowed domains",
                list_input("sandbox.allowed_domains", |s| &s.sandbox.allowed_domains, true),
            )
            .layout(Axis::Vertical)
            .description(
                "With network on, the only hosts sandboxed commands reach, through Devixar's proxy: github.com \
                 is that host, *.npmjs.org its subdomains. Commas between them; empty: any host.",
            ),
        )
        .item(
            SettingItem::new(
                "Denied commands",
                list_input("sandbox.denied_commands", |s| &s.sandbox.denied_commands, false),
            )
            .layout(Axis::Vertical)
            .description(
                "Never run, in the sandbox or outside it, also with the sandbox off: a program (ssh, sudo), \
                 a program and words after it (git push: also git -C repo push; rm -rf: also rm -fr), or a \
                 pattern with * (docker run *). Claude Code's Bash(…) rules can be pasted. Commas between \
                 them. Found anywhere in the command line, after sudo or env, and in sh -c; a script that \
                 runs one itself is not seen.",
            ),
        )
        .item(
            SettingItem::new(
                "Allowed commands",
                list_input("sandbox.allowed_commands", |s| &s.sandbox.allowed_commands, false),
            )
            .layout(Axis::Vertical)
            .description(
                "Run without asking, in the sandbox or outside it (Excluded commands too), written as \
                 Denied commands are: ddev *, npm test. Each command of a line must be one (npm test && \
                 curl x asks). Commas between them. Claude Code's permissions.allow.",
            ),
        )
        .item(
            SettingItem::new(
                "Excluded commands",
                list_input("sandbox.excluded_commands", |s| &s.sandbox.excluded_commands, true),
            )
            .layout(Axis::Vertical)
            .description(
                "Programs that always run outside the sandbox, asking first (unless in Allowed \
                 commands): ones that need what it takes away, such as docker's and podman's sockets. \
                 A command line with one of them runs outside. Commas or spaces between them.",
            ),
        )
        .item(
            switch(
                "Session sockets in the sandbox",
                "sandbox.allow_session_sockets",
                |s| s.sandbox.allow_session_sockets,
            )
            .description(
                "On: commands reach your desktop session's sockets: ssh-agent, gpg-agent, Wayland and \
                 X11, podman, and the D-Bus session bus, through which a program can start anything \
                 outside the sandbox. Off: they see none of them.",
            ),
        )
        .item(
            switch(
                "Let the agent ask to run a command outside the sandbox",
                "sandbox.allow_unsandboxed",
                |s| s.sandbox.allow_unsandboxed,
            )
            .description(
                "When the sandbox stops a command, the agent may run it again outside, after asking. \
                 Off: never outside, except Excluded commands, which always ask.",
            ),
        )
}

/// A list of settings.toml typed as text, commas between its entries (and
/// spaces, with `spaces`). The field shows what it gets, so the text typed
/// is kept while it still says the saved list: otherwise a comma just
/// typed would vanish, as the list has no trace of it.
fn list_input(
    key: &'static str,
    get: fn(&Settings) -> &Vec<String>,
    spaces: bool,
) -> SettingField<SharedString> {
    thread_local! {
        static TYPED: RefCell<std::collections::HashMap<&'static str, String>> = RefCell::default();
    }
    let parse = move |text: &str| -> Vec<String> {
        text.split(|c: char| c == ',' || (spaces && c.is_whitespace()))
            .map(str::trim)
            .filter(|e| !e.is_empty())
            .map(String::from)
            .collect()
    };
    SettingField::input(
        move |cx| {
            let saved = get(Settings::global(cx));
            let typed = TYPED.with(|t| t.borrow().get(key).cloned());
            match typed {
                Some(text) if parse(&text) == *saved => text.into(),
                _ => saved.join(", ").into(),
            }
        },
        move |value, cx| {
            TYPED.with(|t| t.borrow_mut().insert(key, value.to_string()));
            let list = parse(&value);
            if list != *get(Settings::global(cx)) {
                save(key, list.iter().collect::<toml_edit::Array>(), cx);
            }
        },
    )
    .default_value("")
}

/// Devixar's own agent: the model services it can use, with Remove, and
/// Add AI Provider….
fn ai_providers_item() -> SettingItem {
    SettingItem::new(
        "AI providers",
        SettingField::render(move |_, _, cx| {
            let theme = cx.theme().clone();
            let mut list = gpui_kit::component::v_flex().gap_1().w(px(520.));
            for provider in Settings::global(cx).ai_providers.clone() {
                let remove = provider.name.clone();
                let detail = if provider.model.is_empty() {
                    provider.base_url.clone()
                } else {
                    format!("{} · {}", provider.base_url, provider.model)
                };
                list = list.child(
                    h_flex()
                        .gap_2()
                        .text_sm()
                        .child(div().w(px(120.)).overflow_hidden().child(provider.name.clone()))
                        .child(div().flex_1().overflow_hidden().font_family(theme.mono_font_family.clone()).child(detail))
                        .child(
                            Button::new(SharedString::from(format!("ai-provider-remove-{remove}")))
                                .icon(IconName::Close)
                                .ghost()
                                .xsmall()
                                .tooltip("Remove, with its stored key")
                                .on_click(move |_, window, cx| {
                                    if let Err(err) = Settings::remove_ai_provider(&remove) {
                                        window.push_notification(err, cx);
                                        return;
                                    }
                                    if let Err(err) = crate::ai_providers::store_key(&remove, "") {
                                        log::warn!("{err:#}");
                                    }
                                    cx.set_global(Settings::load());
                                }),
                        ),
                );
            }
            list.child(
                h_flex().child(
                    Button::new("ai-provider-add")
                        .label("Add AI Provider…")
                        .outline()
                        .small()
                        .on_click(|_, window, cx| add_ai_provider_dialog(window, cx)),
                ),
            )
        }),
    )
    .layout(Axis::Vertical)
    .description(
        "Devixar's own agent works in the Agent tool window with a model of any service with an OpenAI-compatible API: \
         Hetzner's Inference API, OpenRouter, Mistral, vLLM, LM Studio. It reads and searches the project, changes files \
         through the editor and runs commands, asking first. Ollama, local and the servers below, is offered without this.",
    )
}

/// The Add AI Provider dialog: a service with an OpenAI-compatible API for
/// Devixar's own agent. The key goes to secrets.toml, not settings.toml.
pub(crate) fn add_ai_provider_dialog(window: &mut Window, cx: &mut App) {
    let name = cx.new(|cx| InputState::new(window, cx).placeholder("Hetzner"));
    let url =
        cx.new(|cx| InputState::new(window, cx).placeholder("https://inference.hetzner.com/v1"));
    let key = cx.new(|cx| {
        InputState::new(window, cx)
            .masked(true)
            .placeholder("Empty for a service that needs none")
    });
    let model =
        cx.new(|cx| InputState::new(window, cx).placeholder("Empty: the first the service lists"));
    let submit = {
        let (name, url, key, model) = (name.clone(), url.clone(), key.clone(), model.clone());
        move |window: &mut Window, cx: &mut App| -> bool {
            let provider = crate::ai_providers::AiProvider {
                name: name.read(cx).value().trim().to_string(),
                base_url: url
                    .read(cx)
                    .value()
                    .trim()
                    .trim_end_matches('/')
                    .to_string(),
                model: model.read(cx).value().trim().to_string(),
                ..Default::default()
            };
            let secret = key.read(cx).value().trim().to_string();
            let problem = if provider.name.is_empty() {
                Some("Give the provider a name, as the Agent tool window will list it.")
            } else if !(provider.base_url.starts_with("http://")
                || provider.base_url.starts_with("https://"))
            {
                Some(
                    "Give the API's address, starting with https:// and ending with its version, such as /v1.",
                )
            } else {
                None
            };
            if let Some(problem) = problem {
                window.push_notification(problem, cx);
                return false;
            }
            if let Err(err) = crate::ai_providers::store_key(&provider.name, &secret) {
                window.push_notification(format!("Storing the key: {err:#}"), cx);
                return false;
            }
            if let Err(err) = Settings::put_ai_provider(&provider) {
                window.push_notification(err, cx);
                return false;
            }
            cx.set_global(Settings::load());
            // Tell at once whether the service answers, and with what.
            let task = cx.background_spawn(async move {
                let models = provider.list_models();
                (provider.name, models)
            });
            window
                .spawn(cx, async move |cx| {
                    let (name, models) = task.await;
                    let message = match models {
                        Ok(models) if models.is_empty() => format!(
                            "{name} answers, but lists no models: set one in settings.toml."
                        ),
                        Ok(models) => format!(
                            "{name}: {} model{}. Pick “{}” in the Agent tool window.",
                            models.len(),
                            if models.len() == 1 { "" } else { "s" },
                            crate::builtin_agent::agent_name(&name)
                        ),
                        Err(err) => format!("{err:#}"),
                    };
                    _ = cx.update(|window, cx| window.push_notification(message, cx));
                })
                .detach();
            true
        }
    };
    let focus = name.clone();
    // An alert, for its Add and Cancel buttons: a plain dialog has none.
    window.open_alert_dialog(cx, move |dialog, _, cx| {
        let submit = submit.clone();
        let muted = cx.theme().muted_foreground;
        let mut presets = h_flex().gap_1().flex_wrap();
        for (preset, address) in crate::ai_providers::PRESETS {
            let (name, url) = (name.clone(), url.clone());
            presets = presets.child(
                Button::new(SharedString::from(format!("ai-preset-{preset}")))
                    .label(*preset)
                    .outline()
                    .xsmall()
                    .on_click(move |_, window, cx| {
                        name.update(cx, |state, cx| state.set_value(*preset, window, cx));
                        url.update(cx, |state, cx| state.set_value(*address, window, cx));
                    }),
            );
        }
        let label = |text: &'static str| div().text_sm().text_color(muted).child(text);
        dialog
            .title("Add AI Provider")
            .width(px(540.))
            .child(
                gpui_kit::component::v_flex()
                    .gap_2()
                    .child(presets)
                    .child(label("Name"))
                    .child(Input::new(&name))
                    .child(label("API address (base URL)"))
                    .child(Input::new(&url))
                    .child(label("API key"))
                    .child(Input::new(&key))
                    .child(label("Model"))
                    .child(Input::new(&model))
                    .child(div().text_xs().text_color(muted).child(format!(
                        "The key is kept in {}, which only you can read; settings.toml gets the rest. \
                         To keep it elsewhere, set api_key_env or api_key_command in settings.toml instead.",
                        crate::projects::tilde(&crate::ai_providers::secrets_path())
                    ))),
            )
            .confirm()
            .ok_text("Add")
            .on_ok(move |_, window, cx| submit(window, cx))
    });
    focus.update(cx, |state, cx| state.focus(window, cx));
}

/// Ollama on other computers: a list with Remove, and an input to add one.
fn ollama_hosts_item(input: &Entity<InputState>) -> SettingItem {
    let input = input.clone();
    SettingItem::new(
        "Ollama servers",
        SettingField::render(move |_, _, cx| {
            let theme = cx.theme().clone();
            let mut list = gpui_kit::component::v_flex().gap_1().w(px(520.));
            for host in Settings::global(cx).ollama_hosts.clone() {
                let remove = host.clone();
                list = list.child(
                    h_flex()
                        .gap_2()
                        .text_sm()
                        .child(div().flex_1().overflow_hidden().font_family(theme.mono_font_family.clone()).child(host.clone()))
                        .child(
                            Button::new(SharedString::from(format!("ollama-remove-{host}")))
                                .icon(IconName::Close)
                                .ghost()
                                .xsmall()
                                .tooltip("Remove")
                                .on_click(move |_, window, cx| {
                                    let hosts: toml_edit::Array = Settings::global(cx)
                                        .ollama_hosts
                                        .iter()
                                        .filter(|h| **h != remove)
                                        .map(String::as_str)
                                        .collect();
                                    match Settings::set("ollama_hosts", hosts) {
                                        Ok(()) => cx.set_global(Settings::load()),
                                        Err(err) => window.push_notification(err, cx),
                                    }
                                }),
                        ),
                );
            }
            let add = input.clone();
            list.child(
                h_flex()
                    .gap_2()
                    .child(div().flex_1().child(Input::new(&input).small()))
                    .child(Button::new("ollama-add").label("Add").outline().small().on_click(move |_, window, cx| add_ollama_host(&add, window, cx))),
            )
        }),
    )
    .layout(Axis::Vertical)
    .description(
        "Ollama running on another computer (start it there with OLLAMA_HOST=0.0.0.0). Its models are listed as “model @ host” \
         and run with this computer’s `ollama run`, pointed at the server. Port 11434 when none is given.",
    )
}

fn appearance_page(
    workspace: &WeakEntity<Workspace>,
    fonts: &FontSelects,
    probed: &Probed,
    cx: &App,
) -> SettingPage {
    use crate::shortcuts::key;
    let zoom = format!(
        "The whole window: interface, editor and terminal. {} and {} zoom in and out, {} goes back to 100%.",
        key("zoom-in", cx),
        key("zoom-out", cx),
        key("reset-zoom", cx)
    );
    let follow = format!(
        "Switching tabs selects that file in the project tree, opening the folders above it. Off: {} or the crosshair in the tree's header does it once.",
        key("select-in-project", cx)
    );
    let ui_themes = probed.ui_themes.clone();
    let workspace = workspace.clone();
    let syntax = probed.syntax_themes.clone();
    let (interface_font, editor_font) = (fonts.interface.clone(), fonts.editor.clone());
    // Where bold text needs a font file of its own, the list says which
    // fonts have none.
    let bold_note = if crate::themes::has_real_bold("").is_some() {
        " With a font marked “no bold”, bold text looks regular."
    } else {
        ""
    };
    SettingPage::new("Appearance")
        .icon(IconName::Palette)
        .group(
            section("Theme").items([
                SettingItem::new(
                    "Theme",
                    SettingField::dropdown(
                        vec![
                            ("system".into(), "Follow system".into()),
                            ("light".into(), "Light".into()),
                            ("dark".into(), "Dark".into()),
                        ],
                        |cx| Settings::global(cx).theme.clone().into(),
                        |value, cx| save("theme", value.to_string(), cx),
                    )
                    .default_value("system"),
                )
                .description("Light, dark, or the same as the desktop."),
                SettingItem::new(
                    "Interface theme",
                    SettingField::scrollable_dropdown(
                        ui_themes,
                        |cx| Settings::global(cx).ui_theme.clone().into(),
                        |value, cx| save("ui_theme", value.to_string(), cx),
                    )
                    .default_value(crate::themes::DEFAULT_UI),
                )
                .description("Panels, tabs, tree, terminal and git colors. Yours come from theme JSON files in the themes folder; a theme with only a dark or only a light variant is used in both modes."),
                SettingItem::new(
                    "Syntax colors",
                    SettingField::scrollable_dropdown(
                        syntax,
                        |cx| Settings::global(cx).syntax_theme.clone().into(),
                        |value, cx| save("syntax_theme", value.to_string(), cx),
                    )
                    .default_value(crate::themes::DEFAULT_SYNTAX),
                )
                .description("A family such as Gruvbox follows the light or dark mode; a full name such as Gruvbox Dark stays fixed."),
                SettingItem::new(
                    "Your own themes",
                    SettingField::render(move |_, _, _| {
                        h_flex()
                            .gap_2()
                            .child(action_button("new-theme", "Create Theme…", "new-theme", &workspace))
                            .child(folder_button("themes-folder", crate::themes::themes_dir()))
                    }),
                )
                .description(format!(
                    "{}: syntax schemes as .toml in the format of the built-in ones, and themes as GPUI Kit theme JSON. Create Theme writes one with every color Devixar uses, to change as you like; it applies when you save it.",
                    crate::themes::themes_dir().display()
                )),
            ]),
        )
        .group(
            section("Fonts").items([
                SettingItem::new(
                    "Interface font",
                    SettingField::render(move |options, _, _| {
                        font_field(&interface_font, options)
                    }),
                )
                .description(format!(
                    "One of the fonts installed on this computer. Default: Inter when it is installed, else the system font.{bold_note}"
                )),
                SettingItem::new(
                    "Editor font",
                    SettingField::render(move |options, _, _| font_field(&editor_font, options)),
                )
                .description(
                    "Editor and terminal, monospace fonts first. Default: JetBrains Mono when it is installed, else the system's monospace font.",
                ),
                SettingItem::new(
                    "Editor font size",
                    SettingField::number_input(
                        NumberFieldOptions { min: 8., max: 36., step: 1. },
                        |cx| Settings::global(cx).editor_font_size as f64,
                        |value, cx| save("editor_font_size", value.round(), cx),
                    )
                    .default_value(14.),
                ),
                SettingItem::new(
                    "Terminal font size",
                    SettingField::number_input(
                        NumberFieldOptions { min: 0., max: 36., step: 1. },
                        |cx| Settings::global(cx).terminal_font_size as f64,
                        |value, cx| save("terminal_font_size", value.round(), cx),
                    )
                    .default_value(0.),
                )
                .description("0: the editor's size."),
            ]),
        )
        .group(
            section("Size").items([
                SettingItem::new(
                    "Scrollbars",
                    SettingField::dropdown(
                        vec![
                            ("always".into(), "Always shown".into()),
                            ("hover".into(), "On hover".into()),
                            ("scrolling".into(), "While scrolling".into()),
                            ("system".into(), "As the system does".into()),
                        ],
                        |cx| Settings::global(cx).scrollbars.clone().into(),
                        |value, cx| save("scrollbars", value.to_string(), cx),
                    )
                    .default_value("always"),
                )
                .description("When the scrollbars of the editor, the project tree and other lists show."),
                SettingItem::new(
                    "Zoom (%)",
                    SettingField::number_input(
                        NumberFieldOptions { min: 50., max: 300., step: 10. },
                        |cx| Settings::global(cx).zoom as f64,
                        |value, cx| save("zoom", value.round() as i64, cx),
                    )
                    .default_value(100.),
                )
                .description(zoom),
                SettingItem::new(
                    "Interface size",
                    SettingField::number_input(
                        NumberFieldOptions { min: 12., max: 24., step: 1. },
                        |cx| Settings::global(cx).ui_font_size as f64,
                        |value, cx| save("ui_font_size", value.round(), cx),
                    )
                    .default_value(crate::themes::DEFAULT_UI_SIZE as f64),
                )
                .description("The base size of the interface's text and spacing, before zoom; 16 is the default. The editor and terminal keep their own font sizes."),
            ]),
        )
        .group(
            section("Status Bar").items([
                SettingItem::new(
                    "Memory in use",
                    SettingField::switch(
                        |cx| Settings::global(cx).memory_indicator,
                        |value, cx| save("memory_indicator", value, cx),
                    )
                    .default_value(true),
                )
                .description("The memory Devixar and the programs it started use. Click it for what that is made of: Devixar itself, each language server, each terminal tab with what runs in it."),
                SettingItem::new(
                    "Who changed the line",
                    SettingField::switch(
                        |cx| Settings::global(cx).line_blame,
                        |value, cx| save("line_blame", value, cx),
                    )
                    .default_value(true),
                )
                .description("The author, date and commit message of the line at the cursor, from git blame."),
            ]),
        )
        .group(
            section("Project Tree").items([
                SettingItem::new(
                    "Always select the opened file",
                    SettingField::switch(
                        |cx| Settings::global(cx).select_opened_file,
                        |value, cx| save("select_opened_file", value, cx),
                    )
                    .default_value(false),
                )
                .description(follow),
                SettingItem::new(
                    "Compact folders",
                    SettingField::switch(
                        |cx| Settings::global(cx).compact_folders,
                        |value, cx| save("compact_folders", value, cx),
                    )
                    .default_value(true),
                )
                .description("Folders that only hold one folder share a row: src/main/java."),
            ]),
        )
        .group(
            section("Projects and Windows").items([
                SettingItem::new(
                    "Open projects",
                    SettingField::dropdown(
                        vec![
                            ("ask".into(), "Ask each time".into()),
                            ("new_window".into(), "In a new window".into()),
                            ("current_window".into(), "In the current window".into()),
                        ],
                        |cx| Settings::global(cx).open_project_in.clone().into(),
                        |value, cx| save("open_project_in", value.to_string(), cx),
                    )
                    .default_value("ask"),
                )
                .description("Where Open Folder… and Recent Projects open a project from a project's window. A project open in another window already comes to the front instead."),
                SettingItem::new(
                    "Group projects by",
                    SettingField::dropdown(
                        vec![
                            ("language".into(), "Language".into()),
                            ("location".into(), "Location (folder)".into()),
                            ("recent".into(), "Most recent first".into()),
                        ],
                        |cx| Settings::global(cx).project_grouping.clone().into(),
                        |value, cx| save("project_grouping", value.to_string(), cx),
                    )
                    .default_value("language"),
                ),
                SettingItem::new(
                    "Reopen projects at startup",
                    SettingField::switch(
                        |cx| Settings::global(cx).reopen_last_project,
                        |value, cx| save("reopen_last_project", value, cx),
                    )
                    .default_value(false),
                )
                .description("The projects that were open when Devixar closed, each in its own window. Off: start with the list of projects. A folder or file given when starting Devixar always opens."),
            ]),
        )
}

/// Adds "pattern = language" from the input to `file_associations`.
fn add_file_association(input: &Entity<InputState>, window: &mut Window, cx: &mut App) {
    let text = input.read(cx).value().to_string();
    let Some((pattern, language)) = text
        .split_once('=')
        .map(|(p, l)| (p.trim().trim_matches('"'), l.trim().trim_matches('"')))
    else {
        window.push_notification("Write it as pattern = language, e.g. *.install = php", cx);
        return;
    };
    let languages = crate::languages::Languages::global(cx);
    // Accept the language's name too ("PHP", "Terraform / HCL").
    let id = languages
        .all()
        .iter()
        .find(|l| {
            l.id.eq_ignore_ascii_case(language) || l.display_name().eq_ignore_ascii_case(language)
        })
        .map(|l| l.id.clone());
    let Some(id) = id.filter(|_| !pattern.is_empty()) else {
        window.push_notification(format!("No language “{language}”."), cx);
        return;
    };
    match Settings::set_in(&["file_associations", pattern], id) {
        Ok(()) => {
            input.update(cx, |input, cx| input.set_value("", window, cx));
            cx.set_global(Settings::load());
        }
        Err(err) => window.push_notification(err, cx),
    }
}

fn file_types_group(association: &Entity<InputState>) -> SettingGroup {
    let input = association.clone();
    section("File Types").items([SettingItem::new(
        "File associations",
        SettingField::render(move |_, _, cx| {
            let theme = cx.theme().clone();
            let languages = crate::languages::Languages::global(cx);
            let mut list = gpui_kit::component::v_flex().gap_1().w(px(420.));
            for (pattern, id) in &Settings::global(cx).file_associations {
                let name = languages.get(id).map(|l| l.display_name().to_string()).unwrap_or_else(|| format!("{id} (unknown)"));
                let remove = pattern.clone();
                list = list.child(
                    h_flex()
                        .gap_2()
                        .text_sm()
                        .child(div().w(px(180.)).font_family(theme.mono_font_family.clone()).child(pattern.clone()))
                        .child(div().flex_1().child(format!("→ {name}")))
                        .child(
                            Button::new(SharedString::from(format!("assoc-remove-{pattern}")))
                                .icon(IconName::Close)
                                .ghost()
                                .xsmall()
                                .tooltip("Remove")
                                .on_click(move |_, _, cx| {
                                    if let Err(err) = Settings::unset_in(&["file_associations", &remove]) {
                                        log::warn!("{err}");
                                    }
                                    cx.set_global(Settings::load());
                                }),
                        ),
                );
            }
            let add = input.clone();
            list.child(
                h_flex()
                    .gap_2()
                    .child(div().flex_1().child(Input::new(&input).small()))
                    .child(Button::new("assoc-add").label("Add").outline().small().on_click(move |_, window, cx| {
                        add_file_association(&add, window, cx)
                    })),
            )
        }),
    )
    .layout(Axis::Vertical)
    .description(
        "Which language a file is, by name, like VS Code’s files.associations: *.install = php, Jenkinsfile = kotlin, \
         templates/*.html = php. They win over the built-in file types and apply to open files at once. \
         Drupal’s .module, .install, .inc, .theme and .profile are PHP already.",
    )])
}

fn editor_page(association: &Entity<InputState>, cx: &App) -> SettingPage {
    SettingPage::new("Editor").icon(IconName::SquarePen).group(
        SettingGroup::new().items([
            SettingItem::new(
                "Tab size",
                SettingField::number_input(
                    NumberFieldOptions { min: 1., max: 16., step: 1. },
                    |cx| Settings::global(cx).tab_size as f64,
                    |value, cx| save("tab_size", value.round() as i64, cx),
                )
                .default_value(4.),
            )
            .description("Spaces per indent level. Files indented with tabs keep tabs. Applies to files opened afterwards."),
            SettingItem::new(
                "Show whitespace",
                SettingField::switch(
                    |cx| Settings::global(cx).show_whitespace,
                    |value, cx| save("show_whitespace", value, cx),
                )
                .default_value(false),
            ),
            SettingItem::new(
                "Soft wrap",
                SettingField::dropdown(
                    vec![
                        ("text".into(), "Markdown and text files".into()),
                        ("all".into(), "All files".into()),
                        ("off".into(), "Off".into()),
                    ],
                    |cx| Settings::global(cx).soft_wrap.clone().into(),
                    |value, cx| save("soft_wrap", value.to_string(), cx),
                )
                .default_value("text"),
            )
            .description("Wraps lines longer than the editor is wide. One tab is switched with Find Action → Soft Wrap in This Tab."),
            SettingItem::new(
                "Highlight the word at the caret",
                SettingField::switch(
                    |cx| Settings::global(cx).highlight_occurrences,
                    |value, cx| save("highlight_occurrences", value, cx),
                )
                .default_value(true),
            )
            .description("Marks the other places the word at the caret, or the selected text, is written in the file. The bracket matching the one at the caret is always marked."),
            SettingItem::new(
                "Complete words from the file",
                SettingField::switch(
                    |cx| Settings::global(cx).word_completion,
                    |value, cx| save("word_completion", value, cx),
                )
                .default_value(true),
            )
            .description(format!("Where no language server completes: the words already in the file that begin with what is typed, from the third letter on. In Markdown and plain text only when asked for with {}.", crate::shortcuts::key("completion", cx))),
            SettingItem::new(
                "Show breadcrumbs",
                SettingField::switch(
                    |cx| Settings::global(cx).breadcrumbs,
                    |value, cx| save("breadcrumbs", value, cx),
                )
                .default_value(true),
            )
            .description("A line under the editor with the folders and file of the open tab, and the class, function or heading the caret is in. Click one to go there."),
            SettingItem::new(
                "Emmet",
                SettingField::switch(
                    |cx| Settings::global(cx).emmet,
                    |value, cx| save("emmet", value, cx),
                )
                .default_value(true),
            )
            .description("In HTML and Twig: Tab after an abbreviation such as ul>li.item*3 writes the markup. A plain word expands only when it is an HTML tag."),
            SettingItem::new(
                "Show the right margin",
                SettingField::switch(
                    |cx| Settings::global(cx).right_margin,
                    |value, cx| save("right_margin", value, cx),
                )
                .default_value(true),
            )
            .description("A line at the column the file's code style lets lines reach (max_line_length in Code Style, or max_line_length in .editorconfig). Files without one have no line."),
            SettingItem::new(
                "Files that are not UTF-8 are read as",
                SettingField::scrollable_dropdown(
                    crate::editor::encoding::FileEncoding::legacy_choices()
                        .into_iter()
                        .map(|(name, label)| (name.into(), label.into()))
                        .collect(),
                    |cx| Settings::global(cx).legacy_encoding.clone().into(),
                    |value, cx| save("legacy_encoding", value.to_string(), cx),
                )
                .default_value("windows-1252"),
            )
            .description("UTF-8 and files with a byte order mark are recognized. One file is read or saved in another encoding by clicking the encoding in the status bar."),
            SettingItem::new(
                "Save when switching to another app or the terminal",
                SettingField::switch(|cx| Settings::global(cx).autosave, |value, cx| save("autosave", value, cx))
                    .default_value(true),
            )
            .description("Also before tasks and git operations. Files are always saved when the window closes."),
            SettingItem::new(
                "Save after typing stops (seconds)",
                SettingField::number_input(
                    NumberFieldOptions { min: 0., max: 600., step: 1. },
                    |cx| Settings::global(cx).autosave_delay as f64,
                    |value, cx| save("autosave_delay", value.round().max(0.) as i64, cx),
                )
                .default_value(3.),
            )
            .description("0 turns it off. A file that changed on disk while you edited it is never saved automatically: its banner asks."),
        ]),
    )
    .group(file_types_group(association))
}

/// Coding standards per language. The project's own file overrides them.
fn code_style_page(workspace: &WeakEntity<Workspace>, cx: &App) -> SettingPage {
    let languages: Vec<(String, String)> = [
        "php",
        "javascript",
        "typescript",
        "python",
        "go",
        "rust",
        "c",
        "cpp",
        "java",
        "kotlin",
        "swift",
        "bash",
        "sql",
        "css",
        "html",
        "yaml",
        "markdown",
    ]
    .iter()
    .filter_map(|id| {
        crate::languages::Languages::global(cx)
            .get(id)
            .map(|l| (id.to_string(), l.display_name().to_string()))
    })
    .collect();
    let defaults = section("All languages").items([
        SettingItem::new(
            "Trim trailing whitespace on save",
            SettingField::switch(
                |cx| style_of(cx, "default").trim_trailing_whitespace.unwrap_or(false),
                |value, cx| save("code_style.default.trim_trailing_whitespace", value, cx),
            )
            .default_value(false),
        )
        .description("The line with the cursor keeps its spaces."),
        SettingItem::new(
            "Add a final newline on save",
            SettingField::switch(
                |cx| style_of(cx, "default").insert_final_newline.unwrap_or(false),
                |value, cx| save("code_style.default.insert_final_newline", value, cx),
            )
            .default_value(false),
        ),
        SettingItem::new(
            "Reformat on save",
            SettingField::switch(
                |cx| style_of(cx, "default").format_on_save.unwrap_or(false),
                |value, cx| save("code_style.default.format_on_save", value, cx),
            )
            .default_value(false),
        )
        .description(format!("Save ({}) reformats the file first, with the formatter or the language server. Autosave never does. Per language: format_on_save in [code_style.<language>].", crate::shortcuts::key("save", cx))),
        SettingItem::new(
            "Project code style",
            SettingField::render({
                let workspace = workspace.clone();
                move |_, _, _| {
                    let workspace = workspace.clone();
                    h_flex().gap_2().child(
                        Button::new("project-code-style")
                            .label("Edit Project Code Style")
                            .outline()
                            .small()
                            .disabled(workspace.upgrade().is_none())
                            .on_click(move |_, window, cx| {
                                window.close_dialog(cx);
                                _ = workspace.update(cx, |ws, cx| ws.edit_project_code_style(window, cx));
                            }),
                    )
                }
            }),
        )
        .description(".devixar/code_style.toml in the project, shared through the repository. It overrides these settings and .editorconfig."),
    ]);
    let mut items = Vec::new();
    for (id, name) in languages {
        let mut presets: Vec<(SharedString, SharedString)> =
            vec![("".into(), "Language server".into())];
        presets.extend(
            crate::code_style::PRESETS
                .iter()
                .filter(|p| p.languages.contains(&id.as_str()))
                .map(|p| (p.id.into(), p.name.into())),
        );
        let (get_id, set_id) = (id.clone(), id.clone());
        items.push(
            SettingItem::new(
                name.clone(),
                SettingField::dropdown(
                    presets,
                    move |cx| style_of(cx, &get_id).preset.unwrap_or_default().into(),
                    move |value, cx| {
                        let key = format!("code_style.{set_id}.preset");
                        if value.is_empty() {
                            if let Err(err) = Settings::unset(&key) {
                                log::warn!("{err}");
                            }
                            cx.set_global(Settings::load());
                        } else {
                            save(&key, value.to_string(), cx);
                        }
                    },
                )
                .default_value(""),
            )
            .description(preset_description(&id, cx)),
        );
        let (get_id, set_id) = (id.clone(), id.clone());
        items.push(
            SettingItem::new(
                format!("{name} indent"),
                SettingField::number_input(
                    NumberFieldOptions {
                        min: 0.,
                        max: 16.,
                        step: 1.,
                    },
                    move |cx| style_of(cx, &get_id).indent_size.unwrap_or(0) as f64,
                    move |value, cx| {
                        let key = format!("code_style.{set_id}.indent_size");
                        if value < 1. {
                            if let Err(err) = Settings::unset(&key) {
                                log::warn!("{err}");
                            }
                            cx.set_global(Settings::load());
                        } else {
                            save(&key, value.round() as i64, cx);
                        }
                    },
                )
                .default_value(0.),
            )
            .description("Spaces per level; 0 uses the preset or the Editor tab size."),
        );
    }
    SettingPage::new("Code Style")
        .icon(IconName::Wrench)
        .description(format!("Indentation and the formatter Reformat ({}) runs. A preset’s formatter is used from the project’s vendor/bin or node_modules/.bin when it has one, or inside DDEV.", crate::shortcuts::key("format", cx)))
        .group(defaults)
        .group(section("Languages").items(items))
}

/// The global style set for `key` ("default" or a language id), with its
/// preset expanded.
fn style_of(cx: &App, key: &str) -> crate::code_style::Style {
    Settings::global(cx)
        .code_style
        .get(key)
        .cloned()
        .unwrap_or_default()
}

fn preset_description(id: &str, cx: &App) -> String {
    let style = style_of(cx, id);
    let mut resolved = crate::code_style::Style::default();
    resolved.merge(&style);
    match resolved.formatter {
        Some(formatter) => format!("Runs: {formatter}"),
        None => "Reformat asks the language server.".into(),
    }
}

fn version_control_page() -> SettingPage {
    SettingPage::new("Version Control").icon(IconName::GitGraph).group(
        section("Local History").items([SettingItem::new(
            "Keep versions for (days)",
            SettingField::number_input(
                NumberFieldOptions { min: 0., max: 365., step: 1. },
                |cx| Settings::global(cx).local_history_days as f64,
                |value, cx| save("local_history_days", value.round() as i64, cx),
            )
            .default_value(3.),
        )
        .description(
            "A copy of each file is kept when you save it or a tool changes it, separate from git. \
             Right-click a file or folder → Local History… to compare or restore. 0 turns it off.",
        )]),
    )
}

fn debugger_page(probed: &Probed) -> SettingPage {
    let dlv = probed.dlv.clone();
    SettingPage::new("Debugger").icon(IconName::Bug).group(
        SettingGroup::new().items([
            SettingItem::new(
                "Xdebug port",
                SettingField::number_input(
                    NumberFieldOptions { min: 1., max: 65535., step: 1. },
                    |cx| Settings::global(cx).xdebug_port as f64,
                    |value, cx| save("xdebug_port", value.round() as i64, cx),
                )
                .default_value(9003.),
            )
            .description(
                "Where PHP's Xdebug connects (xdebug.client_port). DDEV uses 9003. For DDEV and Docker Compose \
                 projects Devixar also listens on the Docker bridges, so PHP in a container reaches it at \
                 host.docker.internal. Path mappings go in .devixar/debug.toml (DDEV's are automatic).",
            ),
            SettingItem::new(
                "Delve (dlv)",
                SettingField::input(
                    |cx| Settings::global(cx).dlv_path.clone().into(),
                    |value, cx| save("dlv_path", value.to_string(), cx),
                )
                .default_value(""),
            )
            .description(format!("For Go. Empty: dlv on PATH or in ~/go/bin. {dlv}")),
        ]),
    )
}

/// Import from JetBrains IDEs and VS Code: one row per installation found.
fn import_page(probed: &Probed) -> SettingPage {
    let sources = probed.import_sources.clone();
    let mut items: Vec<SettingItem> = Vec::new();
    if sources.is_empty() {
        items.push(
            SettingItem::new("Nothing to import", SettingField::render(|_, _, _| div()))
                .description("No JetBrains IDE or VS Code settings were found on this computer."),
        );
    } else {
        items.push(
            SettingItem::new(
                "Projects of all editors",
                SettingField::render(|_, _, _| {
                    Button::new("import-all-projects")
                        .label("Import…")
                        .outline()
                        .small()
                        .on_click(|_, window, cx| import_projects(window, cx))
                }),
            )
            .description(
                "Only the projects on the lists of the editors below, without their settings. \
                 You pick which ones.",
            ),
        );
    }
    items.extend(
        sources
            .into_iter()
            .enumerate()
            .map(|(ix, (name, jetbrains, dir))| {
                let what = if jetbrains {
                    "Projects, settings, code style and keymap"
                } else {
                    "Projects, settings.json and keybindings.json"
                };
                let description = format!("{what}, from {}", crate::projects::tilde(&dir));
                SettingItem::new(
                    name,
                    SettingField::render(move |_, _, _| {
                        let dir = dir.clone();
                        Button::new(("import", ix))
                            .label("Import…")
                            .outline()
                            .small()
                            .on_click(move |_, window, cx| {
                                let imported = if jetbrains {
                                    crate::import::from_jetbrains(&dir)
                                } else {
                                    crate::import::from_vscode(&dir)
                                };
                                import_dialog(imported, window, cx);
                            })
                    }),
                )
                .description(description)
            }),
    );
    SettingPage::new("Import")
        .icon(IconName::ArrowDown)
        .description("Projects, theme, fonts, editor options, code style, file associations and your own shortcuts. You see what was found and pick the parts to import before anything is written.")
        .group(section("From other editors").items(items))
}

/// Offers the projects of every other editor found, to pick from.
pub(crate) fn import_projects(window: &mut Window, cx: &mut App) {
    import_dialog(crate::import::all_projects(), window, cx);
}

/// Shows what an import holds, part by part with a checkbox each, and
/// carries out the checked parts.
pub(crate) fn import_dialog(
    mut imported: crate::import::Imported,
    window: &mut Window,
    cx: &mut App,
) {
    use std::cell::RefCell;
    use std::rc::Rc;

    use crate::import::{Choice, Value};
    use gpui_kit::component::checkbox::Checkbox;

    // Projects Devixar lists already are not offered again.
    let listed = crate::settings::Session::load().recent_projects;
    let already = imported.without_projects(&listed);

    let settings: Vec<String> = imported
        .settings
        .iter()
        .map(|(key, value)| {
            let value = match value {
                Value::Str(s) => format!("“{s}”"),
                Value::Int(n) => n.to_string(),
                Value::Float(f) => f.to_string(),
                Value::Bool(b) => b.to_string(),
            };
            format!("{key} = {value}")
        })
        .collect();
    let code_style: Vec<String> = imported
        .code_style
        .iter()
        .map(|(language, style)| {
            let mut parts = Vec::new();
            if let Some(n) = style.indent_size {
                parts.push(format!("indent {n}"));
            }
            if let Some(t) = style.hard_tabs {
                parts.push(if t { "tabs".into() } else { "spaces".into() });
            }
            if let Some(n) = style.max_line_length {
                parts.push(format!("line length {n}"));
            }
            if style.trim_trailing_whitespace == Some(true) {
                parts.push("trim trailing spaces".into());
            }
            if style.insert_final_newline == Some(true) {
                parts.push("final newline".into());
            }
            format!("{language}: {}", parts.join(", "))
        })
        .collect();
    let file_types: Vec<String> = imported
        .file_associations
        .iter()
        .map(|(pattern, language)| format!("{pattern} → {language}"))
        .collect();
    let shortcuts: Vec<String> = imported
        .keymap
        .iter()
        .map(|(command, keys)| format!("{command} = {keys}"))
        .collect();
    let projects: Vec<(SharedString, SharedString)> = imported
        .projects
        .iter()
        .map(|project| {
            let name = project
                .name
                .clone()
                .unwrap_or_else(|| crate::settings::folder_name(&project.root));
            (name.into(), crate::projects::tilde(&project.root).into())
        })
        .collect();

    let choice = Rc::new(RefCell::new(Choice::everything(&imported)));
    let imported = Rc::new(imported);
    window.open_dialog(cx, move |dialog, window, cx| {
        let theme = cx.theme().clone();
        let muted = theme.muted_foreground;
        let height = (window.viewport_size().height - px(300.)).max(px(200.));
        let now = choice.borrow().clone();
        // The padding keeps a checkbox's focus ring inside the scrolling area.
        let mut body = gpui_kit::component::v_flex().gap_3().p_1().text_sm();

        if imported.is_empty() {
            body = body.child(div().text_color(muted).child(if already > 0 {
                "Nothing new to import."
            } else {
                "Nothing to import: no projects were found, and the settings there are the defaults."
            }));
        }
        if already > 0 {
            body = body.child(div().text_xs().text_color(muted).child(format!(
                "{already} of the projects found {} in Devixar's list already.",
                if already == 1 { "is" } else { "are" }
            )));
        }

        if !projects.is_empty() {
            let chosen = now.projects.iter().filter(|on| **on).count();
            let all = choice.clone();
            let mut part = gpui_kit::component::v_flex().gap_1().child(
                h_flex().child(
                    Checkbox::new("import-part-projects")
                        .label(format!("Projects ({chosen} of {})", projects.len()))
                        .checked(chosen > 0)
                        .on_click(move |checked, window, _| {
                            all.borrow_mut().projects.fill(*checked);
                            window.refresh();
                        }),
                ),
            );
            for (ix, (name, path)) in projects.iter().enumerate() {
                let one = choice.clone();
                part = part.child(
                    h_flex()
                        .pl_6()
                        .gap_3()
                        .child(
                            Checkbox::new(("import-project", ix))
                                .label(name.clone())
                                .checked(now.projects[ix])
                                .small()
                                .on_click(move |checked, window, _| {
                                    one.borrow_mut().projects[ix] = *checked;
                                    window.refresh();
                                }),
                        )
                        .child(
                            div()
                                .min_w_0()
                                .truncate()
                                .text_xs()
                                .text_color(muted)
                                .child(path.clone()),
                        ),
                );
            }
            body = body.child(part);
        }

        let part = |id: &'static str,
                    title: &str,
                    lines: &[String],
                    on: bool,
                    set: fn(&mut Choice, bool)| {
            let choice = choice.clone();
            gpui_kit::component::v_flex()
                .gap_1()
                .child(
                    h_flex().child(
                        Checkbox::new(id)
                            .label(format!("{title} ({})", lines.len()))
                            .checked(on)
                            .on_click(move |checked, window, _| {
                                set(&mut choice.borrow_mut(), *checked);
                                window.refresh();
                            }),
                    ),
                )
                .children(lines.iter().map(|line| {
                    div()
                        .pl_6()
                        .font_family(theme.mono_font_family.clone())
                        .text_xs()
                        .when(!on, |this| this.text_color(muted))
                        .child(line.clone())
                }))
        };
        if !settings.is_empty() {
            body = body.child(part(
                "import-part-settings",
                "Settings",
                &settings,
                now.settings,
                |choice, on| choice.settings = on,
            ));
        }
        if !code_style.is_empty() {
            body = body.child(part(
                "import-part-code-style",
                "Code style",
                &code_style,
                now.code_style,
                |choice, on| choice.code_style = on,
            ));
        }
        if !file_types.is_empty() {
            body = body.child(part(
                "import-part-file-types",
                "File types",
                &file_types,
                now.file_associations,
                |choice, on| choice.file_associations = on,
            ));
        }
        if !shortcuts.is_empty() {
            body = body.child(part(
                "import-part-shortcuts",
                "Shortcuts",
                &shortcuts,
                now.keymap,
                |choice, on| choice.keymap = on,
            ));
        }

        if !imported.skipped.is_empty() {
            body = body.child(
                gpui_kit::component::v_flex()
                    .gap_1()
                    .child(
                        div()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child("Not imported"),
                    )
                    .children(
                        imported
                            .skipped
                            .iter()
                            .map(|note| div().text_xs().text_color(muted).child(note.clone())),
                    ),
            );
        }

        let chosen = imported.only(&now);
        let label = match chosen.summary() {
            Some(summary) => format!("Import {summary}"),
            None => "Import".to_string(),
        };
        dialog
            .title(format!("Import from {}", imported.source))
            .w(px(720.))
            .child(
                div()
                    .id("import-preview")
                    .max_h(height)
                    .overflow_y_scroll()
                    .child(body),
            )
            .footer(
                h_flex().justify_end().gap_2().child(
                    Button::new("import-now")
                        .label(label)
                        .primary()
                        .small()
                        .disabled(chosen.is_empty())
                        .on_click(move |_, window, cx| {
                            let result = apply_import(&chosen, cx);
                            window.close_dialog(cx);
                            window.push_notification(result, cx);
                        }),
                ),
            )
    });
}

/// Writes an import into settings.toml, keymap.toml and the list of
/// projects; returns a summary.
fn apply_import(imported: &crate::import::Imported, cx: &mut App) -> String {
    use crate::import::Value;
    let mut errors = Vec::new();
    let mut check = |result: Result<(), String>| {
        if let Err(err) = result {
            errors.push(err);
        }
    };
    for (key, value) in &imported.settings {
        check(match value {
            Value::Str(s) => Settings::set(key, s.clone()),
            Value::Int(n) => Settings::set(key, *n),
            Value::Float(f) => Settings::set(key, *f),
            Value::Bool(b) => Settings::set(key, *b),
        });
    }
    for (language, style) in &imported.code_style {
        let base = ["code_style", language.as_str()];
        let set = |field: &str, value: toml_edit::Value| {
            Settings::set_in(&[base[0], base[1], field], value)
        };
        if let Some(n) = style.indent_size {
            check(set("indent_size", (n as i64).into()));
        }
        if let Some(t) = style.hard_tabs {
            check(set("hard_tabs", t.into()));
        }
        if let Some(n) = style.max_line_length {
            check(set("max_line_length", (n as i64).into()));
        }
        if let Some(t) = style.trim_trailing_whitespace {
            check(set("trim_trailing_whitespace", t.into()));
        }
        if let Some(t) = style.insert_final_newline {
            check(set("insert_final_newline", t.into()));
        }
    }
    for (pattern, language) in &imported.file_associations {
        check(Settings::set_in(
            &["file_associations", pattern],
            language.clone(),
        ));
    }
    if !imported.keymap.is_empty() {
        check(crate::keymap::add_bindings(&imported.keymap));
        for problem in crate::keymap::apply(cx) {
            log::warn!("{problem}");
        }
    }
    if !imported.projects.is_empty() {
        // After the projects Devixar has, in the order they were listed.
        let mut session = crate::settings::Session::load();
        for project in &imported.projects {
            session.update_project(&project.root, |known| {
                if known.name.is_none() {
                    known.name = project.name.clone();
                }
            });
            // One Devixar remembers but no longer lists is listed again.
            if !session.recent_projects.contains(&project.root) {
                session.recent_projects.push(project.root.clone());
            }
        }
        session.save();
        crate::welcome::projects_changed(cx);
    }
    cx.set_global(Settings::load());
    let summary = imported.summary().unwrap_or_else(|| "nothing".into());
    if errors.is_empty() {
        format!("Imported from {}: {summary}.", imported.source)
    } else {
        format!("Import finished with problems: {}", errors.join("; "))
    }
}

fn health_tag(health: Health) -> Tag {
    let (tag, label) = match health {
        Health::Running => (Tag::success(), "Running"),
        Health::Starting => (Tag::info(), "Starting"),
        Health::Idle => (Tag::secondary(), "Installed"),
        Health::Failed => (Tag::danger(), "Failed"),
        Health::Missing => (Tag::warning(), "Not installed"),
    };
    tag.outline().small().child(label)
}

fn servers_page(workspace: &WeakEntity<Workspace>, probed: &Probed) -> SettingPage {
    let statuses = probed.servers.clone();
    let items = statuses.into_iter().map(|status| {
        let health = status.health;
        let install = status.install.clone();
        let copy = status.copy.clone();
        let workspace = workspace.clone();
        let id = format!("lsp-install-{}", status.language);
        SettingItem::new(
            status.language,
            SettingField::render(move |_, _, _| {
                let mut row = gpui_kit::component::h_flex()
                    .gap_2()
                    .items_center()
                    .child(health_tag(health));
                if let Some((server, command)) = install.clone() {
                    let workspace = workspace.clone();
                    row = row.child(
                        Button::new(SharedString::from(id.clone()))
                            .label("Install")
                            .outline()
                            .small()
                            .tooltip(format!("Runs {command} in a terminal tab"))
                            .on_click(move |_, window, cx| {
                                let action = crate::notifications::NoticeAction::Run {
                                    name: format!("Install {server}"),
                                    command: command.clone(),
                                };
                                _ = workspace
                                    .update(cx, |ws, cx| ws.run_notice_action(action, window, cx));
                            }),
                    );
                }
                if let Some(copied) = copy.clone() {
                    let tooltip = if install.is_some() {
                        "Copy the install command, to run it yourself"
                    } else {
                        "Copy the install command, to run it once its package manager is installed"
                    };
                    row = row.child(
                        Button::new(SharedString::from(format!("{id}-copy")))
                            .icon(IconName::Copy)
                            .ghost()
                            .small()
                            .tooltip(tooltip)
                            .on_click(move |_, window, cx| {
                                cx.write_to_clipboard(ClipboardItem::new_string(copied.clone()));
                                window.push_notification(format!("Copied: {copied}"), cx);
                            }),
                    );
                }
                row
            }),
        )
        .description(status.detail)
    });
    SettingPage::new("Language Servers")
        .icon(IconName::Blocks)
        .description("Autocomplete, hover help, go to definition and formatting come from these. A server starts when you open a file in its language.")
        .group(SettingGroup::new().items(items))
        .group(SettingGroup::new().item(
            SettingItem::new(
                "Restart all servers",
                SettingField::render({
                    let workspace = workspace.clone();
                    move |_, _, _| {
                        let workspace = workspace.clone();
                        Button::new("lsp-restart").label("Restart").outline().small().on_click(move |_, window, cx| {
                            _ = workspace.update(cx, |ws, cx| ws.run_action("lsp-restart", window, cx));
                        })
                    }
                }),
            )
            .description("After installing a server, or when one is stuck. Servers are defined in languages.toml; extensions can add more."),
        ).item(
            SettingItem::new(
                "Stop in idle windows after (minutes)",
                SettingField::number_input(
                    NumberFieldOptions { min: 0., max: 1440., step: 5. },
                    |cx| Settings::global(cx).idle_servers_minutes as f64,
                    |value, cx| save("idle_servers_minutes", value.round() as i64, cx),
                )
                .default_value(30.),
            )
            .description(
                "A window left in the background this long stops its language servers, which frees their memory, \
                 and starts them again when you come back to it. 0 never stops them.",
            ),
        ))
}

/// "language = docset, docset" from the input to `[docs.languages]`.
fn add_language_docsets(input: &Entity<InputState>, window: &mut Window, cx: &mut App) {
    let text = input.read(cx).value().to_string();
    let Some((language, docsets)) = text.split_once('=') else {
        window.push_notification(
            "Write it as language = docset, docset, e.g. php = php, symfony",
            cx,
        );
        return;
    };
    let language = language.trim();
    let Some(id) = crate::languages::Languages::global(cx)
        .get(language)
        .map(|l| l.id.clone())
    else {
        window.push_notification(format!("“{language}” is not a language Devixar knows."), cx);
        return;
    };
    let docsets: toml_edit::Array = docsets
        .split(',')
        .map(str::trim)
        .filter(|d| !d.is_empty())
        .collect();
    match Settings::set_in(&["docs", "languages", &id], docsets) {
        Ok(()) => {
            input.update(cx, |input, cx| input.set_value("", window, cx));
            cx.set_global(Settings::load());
        }
        Err(err) => window.push_notification(err, cx),
    }
}

fn language_docs_item(input: &Entity<InputState>) -> SettingItem {
    let input = input.clone();
    SettingItem::new(
        "Docsets per language",
        SettingField::render(move |_, _, cx| {
            let theme = cx.theme().clone();
            let mut list = gpui_kit::component::v_flex().gap_1().w(px(520.));
            let mine = Settings::global(cx).docs.languages.clone();
            for language in crate::languages::Languages::global(cx).all().iter().filter(|l| !l.docsets.is_empty() || mine.contains_key(&l.id)) {
                let custom = mine.get(&language.id);
                let docsets = custom.unwrap_or(&language.docsets).join(", ");
                let id = language.id.clone();
                list = list.child(
                    h_flex()
                        .gap_2()
                        .text_sm()
                        .child(div().w(px(140.)).child(language.display_name().to_string()))
                        .child(
                            div()
                                .flex_1()
                                .overflow_hidden()
                                .font_family(theme.mono_font_family.clone())
                                .when(custom.is_none(), |d| d.text_color(theme.muted_foreground))
                                .child(if docsets.is_empty() { "none".to_string() } else { docsets }),
                        )
                        .when(custom.is_some(), |row| {
                            row.child(
                                Button::new(SharedString::from(format!("docs-lang-reset-{id}")))
                                    .icon(IconName::Undo2)
                                    .ghost()
                                    .xsmall()
                                    .tooltip("Back to the built-in docsets")
                                    .on_click(move |_, _, cx| {
                                        if let Err(err) = Settings::unset_in(&["docs", "languages", &id]) {
                                            log::warn!("{err}");
                                        }
                                        cx.set_global(Settings::load());
                                    }),
                            )
                        }),
                );
            }
            let add = input.clone();
            list.child(
                h_flex()
                    .gap_2()
                    .child(div().flex_1().child(Input::new(&input).small()))
                    .child(Button::new("docs-lang-add").label("Set").outline().small().on_click(move |_, window, cx| add_language_docsets(&add, window, cx))),
            )
        }),
    )
    .layout(Axis::Vertical)
    .description(
        "Ranked first in search results for files of the language, and offered in Download recommended. \
         Grey: built in. DevDocs slugs as on devdocs.io; “symfony” means the newest symfony~X.Y.",
    )
}

fn docs_page(
    workspace: &WeakEntity<Workspace>,
    docs_language: &Entity<InputState>,
    cx: &App,
) -> SettingPage {
    let installed = workspace
        .upgrade()
        .map(|ws| ws.read(cx).docs().read(cx).installed_names())
        .unwrap_or_default();
    let installed = if installed.is_empty() {
        "None yet.".to_string()
    } else {
        installed.join(", ")
    };
    let manage = workspace.clone();
    let update = workspace.clone();
    let page = SettingPage::new("Documentation")
        .icon(IconName::BookOpen)
        .description(format!(
            "Offline documentation from DevDocs, shown in the Documentation tool window ({}) and on {}.",
            crate::shortcuts::key("toggle-docs", cx),
            crate::shortcuts::key("quick-docs", cx)
        ))
        .group(
            section("Docsets").items([
                SettingItem::new(
                    "Installed",
                    SettingField::render(move |_, _, _| action_button("docs-manage", "Manage…", "docs-manage", &manage)),
                )
                .description(installed),
                SettingItem::new(
                    "Update now",
                    SettingField::render(move |_, _, _| action_button("docs-update", "Update All", "docs-update", &update)),
                )
                .description("Downloads newer versions of the installed docsets."),
            ]),
        )
        .group(
            section("Updates").items([
                SettingItem::new(
                    "Update automatically",
                    SettingField::switch(
                        |cx| Settings::global(cx).docs.auto_update,
                        |value, cx| save("docs.auto_update", value, cx),
                    )
                    .default_value(true),
                ),
                SettingItem::new(
                    "Check every (days)",
                    SettingField::number_input(
                        NumberFieldOptions { min: 1., max: 365., step: 1. },
                        |cx| Settings::global(cx).docs.update_interval_days as f64,
                        |value, cx| save("docs.update_interval_days", value.round() as i64, cx),
                    )
                    .default_value(7.),
                ),
            ]),
        )
        .group(
            section("Source").items([
                SettingItem::new(
                    "Catalog URL",
                    SettingField::input(
                        |cx| Settings::global(cx).docs.catalog_url.clone().into(),
                        |value, cx| save("docs.catalog_url", value.to_string(), cx),
                    )
                    .default_value("https://devdocs.io/docs.json"),
                )
                .layout(Axis::Vertical),
                SettingItem::new(
                    "Documents URL",
                    SettingField::input(
                        |cx| Settings::global(cx).docs.documents_url.clone().into(),
                        |value, cx| save("docs.documents_url", value.to_string(), cx),
                    )
                    .default_value("https://documents.devdocs.io"),
                )
                .layout(Axis::Vertical)
                .description("A DevDocs-compatible mirror works too."),
            ]),
        )
        .group(section("Languages").item(language_docs_item(docs_language)));
    if workspace.upgrade().is_none() {
        return page;
    }
    let project = workspace.clone();
    page.group(
                section("This project").item(
                    SettingItem::new(
                        "Project documentation",
                        SettingField::render(move |_, _, _| action_button("docs-project", "Edit docs.toml", "docs-project", &project)),
                    )
                    .description(
                        "`.devixar/docs.toml`: docsets ranked first in this project, and web searches shown next to the results \
                         (an internal wiki, a vendor's API). Frameworks add theirs: Drupal API, Symfony, WordPress, Laravel API.",
                    ),
                ),
            )
}

fn trusted_page(workspace: &WeakEntity<Workspace>, cx: &App) -> SettingPage {
    let folders = crate::trust::folders();
    let mut list = section("Trusted folders");
    if folders.is_empty() {
        list = list.item(
            SettingItem::new("None yet", SettingField::render(|_, _, _| div()))
                .description("Trusting a project when it opens adds it here."),
        );
    }
    for (ix, folder) in folders.into_iter().enumerate() {
        let shown = crate::projects::tilde(&folder);
        let missing = !folder.is_dir();
        let item = SettingItem::new(
            shown,
            SettingField::render(move |_, _, _| {
                let folder = folder.clone();
                Button::new(("trusted-remove", ix))
                    .icon(IconName::Trash)
                    .ghost()
                    .small()
                    .tooltip("Stop trusting it: its projects open in restricted mode")
                    .on_click(move |_, window, cx| {
                        if let Err(err) = crate::trust::untrust(&folder) {
                            window.push_notification(
                                format!("Could not save the trusted projects: {err}"),
                                cx,
                            );
                            return;
                        }
                        crate::app_root::update_workspaces(window, cx, |ws, window, cx| {
                            ws.trust_changed(window, cx)
                        });
                        window.refresh();
                    })
            }),
        );
        list = list.item(if missing {
            item.description("This folder no longer exists.")
        } else {
            item
        });
    }
    let here = workspace
        .upgrade()
        .map(|ws| (ws.read(cx).is_trusted(), ws.read(cx).project_name().clone()));
    let mut page = SettingPage::new("Trusted Projects")
        .icon(IconName::ShieldCheck)
        .description(
            "A project in one of these folders may run its own code: language servers (which can run \
             build scripts), Git, tasks, formatters and the debugger. Any other project opens in \
             restricted mode, where you can read and edit its files and none of that runs.",
        );
    if let Some((trusted, name)) = here {
        let workspace = workspace.clone();
        page = page.group(
            SettingGroup::new().item(
                SettingItem::new(
                    format!("This project: {name}"),
                    SettingField::render(move |_, _, _| {
                        let workspace = workspace.clone();
                        h_flex().when(!trusted, |row| {
                            row.child(
                                Button::new("trust-this-project")
                                    .label("Trust…")
                                    .outline()
                                    .small()
                                    .on_click(move |_, window, cx| {
                                        _ = workspace.update(cx, |ws, cx| {
                                            ws.run_action("trust-project", window, cx)
                                        });
                                    }),
                            )
                        })
                    }),
                )
                .description(if trusted {
                    "Trusted."
                } else {
                    "Restricted mode."
                }),
            ),
        );
    }
    page.group(list)
}

fn extensions_page(inputs: &Inputs, cx: &App) -> SettingPage {
    let loaded = crate::extensions::Extensions::global(cx).loaded.clone();
    let dir = crate::settings::extensions_dir();
    let busy = inputs.extension_busy.clone();
    let install = SettingItem::new(
        "Install an extension",
        SettingField::render({
            let (input, busy) = (inputs.extension_source.clone(), busy.clone());
            move |_, _, cx| {
                let note = busy.borrow().clone();
                let add = (input.clone(), busy.clone());
                gpui_kit::component::v_flex()
                    .gap_1()
                    .w(px(520.))
                    .child(
                        h_flex()
                            .gap_2()
                            .child(div().flex_1().child(Input::new(&input).small()))
                            .child(
                                Button::new("extension-install")
                                    .label("Install")
                                    .outline()
                                    .small()
                                    .disabled(note.is_some())
                                    .on_click(move |_, window, cx| {
                                        install_extension(&add.0, &add.1, window, cx)
                                    }),
                            ),
                    )
                    .when_some(note, |this, note| {
                        this.child(
                            div()
                                .text_sm()
                                .text_color(cx.theme().muted_foreground)
                                .child(note),
                        )
                    })
            }
        }),
    )
    .layout(Axis::Vertical)
    .description(
        "A git repository is cloned into the extensions folder. A folder on this computer is linked: \
         edit it there, then Reload below.",
    );
    let mut installed = section("Installed");
    if loaded.is_empty() {
        installed = installed.item(
            SettingItem::new("No extensions yet", SettingField::render(|_, _, _| div())).description(
                "Install one above, or put a folder with an extension.toml in the extensions folder.",
            ),
        );
    }
    for ext in loaded {
        let mut about: Vec<String> = Vec::new();
        if !ext.description.is_empty() {
            about.push(ext.description.clone());
        }
        let adds = ext.adds();
        if !adds.is_empty() {
            about.push(format!("Adds {adds}."));
        }
        about.push(match (&ext.origin, &ext.linked) {
            (_, Some(target)) => format!("Linked to {}.", crate::projects::tilde(target)),
            (Some(origin), None) => format!("From {origin}."),
            (None, None) => format!("In {}.", crate::projects::tilde(&ext.path)),
        });
        if let Some(err) = &ext.error {
            about.push(format!("Error: {err}"));
        }
        let busy = busy.clone();
        installed = installed.item(
            SettingItem::new(
                ext.name.clone(),
                SettingField::render(move |_, _, _| extension_controls(&ext, &busy)),
            )
            .description(about.join(" ")),
        );
    }
    SettingPage::new("Extensions")
        .icon(IconName::Package)
        .description(
            "Extensions add languages, language servers, docsets, tasks, hooks and status bar items. \
             Changes apply at once.",
        )
        .group(SettingGroup::new().item(install))
        .group(installed)
        .group(
            SettingGroup::new().item(
                SettingItem::new(
                    "Extensions folder",
                    SettingField::render({
                        let dir = dir.clone();
                        move |_, _, _| {
                            h_flex()
                                .gap_2()
                                .child(
                                    Button::new("extensions-reload")
                                        .label("Reload")
                                        .outline()
                                        .small()
                                        .tooltip("Read the extensions again, after editing one")
                                        .on_click(|_, window, cx| {
                                            crate::extensions::reload(cx);
                                            window.push_notification("Extensions reloaded.", cx);
                                        }),
                                )
                                .child(folder_button("extensions-folder", dir.clone()))
                        }
                    }),
                )
                .description(dir.display().to_string()),
            ),
        )
}

/// An installed extension's buttons: Update (a clone), Open Folder, Remove,
/// and its switch.
fn extension_controls(
    ext: &crate::extensions::ExtensionInfo,
    busy: &Rc<RefCell<Option<String>>>,
) -> Div {
    let id = |what: &str| SharedString::from(format!("extension-{what}-{}", ext.folder));
    let working = busy.borrow().is_some();
    h_flex()
        .gap_1()
        .items_center()
        .when(ext.error.is_some(), |this| {
            this.child(Tag::danger().outline().small().child("Error"))
        })
        .when(ext.updatable(), |this| {
            let (path, name, busy) = (ext.path.clone(), ext.name.clone(), busy.clone());
            this.child(
                Button::new(id("update"))
                    .icon(IconName::Download)
                    .ghost()
                    .small()
                    .disabled(working)
                    .tooltip("Update: git pull")
                    .on_click(move |_, window, cx| {
                        update_extension(&path, &name, &busy, window, cx)
                    }),
            )
        })
        .child({
            let path = ext.path.clone();
            Button::new(id("folder"))
                .icon(IconName::FolderOpen)
                .ghost()
                .small()
                .tooltip("Open Folder")
                .on_click(move |_, _, cx| cx.open_with_system(&path))
        })
        .child({
            let ext = ext.clone();
            Button::new(id("remove"))
                .icon(IconName::Trash)
                .ghost()
                .small()
                .disabled(working)
                .tooltip("Remove")
                .on_click(move |_, window, cx| remove_extension(&ext, window, cx))
        })
        .child({
            let folder = ext.folder.clone();
            gpui_kit::component::switch::Switch::new(id("enabled"))
                .checked(ext.enabled)
                .disabled(ext.error.is_some())
                .tooltip(if ext.enabled { "Turn off" } else { "Turn on" })
                .on_click(move |enabled, window, cx| {
                    if let Err(err) = crate::extensions::set_enabled(&folder, *enabled, cx) {
                        window.push_notification(err, cx);
                    }
                })
        })
}

fn install_extension(
    input: &Entity<InputState>,
    busy: &Rc<RefCell<Option<String>>>,
    window: &mut Window,
    cx: &mut App,
) {
    if busy.borrow().is_some() {
        return;
    }
    let source = input.read(cx).value().trim().to_string();
    if source.is_empty() {
        window.push_notification("Paste a git URL or the path of a folder.", cx);
        return;
    }
    *busy.borrow_mut() = Some(format!("Installing {source}…"));
    let (input, busy) = (input.clone(), busy.clone());
    window
        .spawn(cx, async move |cx| {
            let result = cx
                .background_spawn(async move { crate::extensions::install(&source) })
                .await;
            _ = cx.update(|window, cx| {
                *busy.borrow_mut() = None;
                match result {
                    Ok(name) => {
                        input.update(cx, |input, cx| input.set_value("", window, cx));
                        crate::extensions::reload(cx);
                        window.push_notification(format!("Installed {name}."), cx);
                    }
                    Err(err) => window.push_notification(err, cx),
                }
                window.refresh();
            });
        })
        .detach();
    window.refresh();
}

fn update_extension(
    path: &std::path::Path,
    name: &str,
    busy: &Rc<RefCell<Option<String>>>,
    window: &mut Window,
    cx: &mut App,
) {
    if busy.borrow().is_some() {
        return;
    }
    *busy.borrow_mut() = Some(format!("Updating {name}…"));
    let (path, name, busy) = (path.to_path_buf(), name.to_string(), busy.clone());
    window
        .spawn(cx, async move |cx| {
            let result = cx
                .background_spawn(async move { crate::extensions::update(&path) })
                .await;
            _ = cx.update(|window, cx| {
                *busy.borrow_mut() = None;
                match result {
                    Ok(said) => {
                        crate::extensions::reload(cx);
                        window.push_notification(format!("{name}: {said}"), cx);
                    }
                    Err(err) => window.push_notification(format!("{name}: {err}"), cx),
                }
                window.refresh();
            });
        })
        .detach();
    window.refresh();
}

fn remove_extension(ext: &crate::extensions::ExtensionInfo, window: &mut Window, cx: &mut App) {
    let title = format!("Remove the extension “{}”?", ext.name);
    let description = match &ext.linked {
        Some(target) => format!(
            "Only the link goes: the folder it leads to, {}, stays.",
            crate::projects::tilde(target)
        ),
        None => format!(
            "Its folder, {}, is moved to the trash when possible.",
            crate::projects::tilde(&ext.path)
        ),
    };
    let ext = Rc::new(ext.clone());
    window.open_alert_dialog(cx, move |alert, _, _| {
        let ext = ext.clone();
        alert
            .title(title.clone())
            .description(description.clone())
            .confirm()
            .ok_text("Remove")
            .ok_variant(gpui_kit::component::button::ButtonVariant::Danger)
            .on_ok(move |_, window, cx| {
                match crate::extensions::remove(&ext, cx) {
                    Ok(()) => window.push_notification(format!("Removed {}.", ext.name), cx),
                    Err(err) => window.push_notification(err, cx),
                }
                true
            })
    });
}

fn keymap_page(workspace: &WeakEntity<Workspace>, probed: &Rc<RefCell<Probed>>) -> SettingPage {
    let (preset, chosen) = (probed.clone(), probed.clone());
    let own = section("Your shortcuts").items([
        SettingItem::new(
            "Keymap",
            SettingField::dropdown(
                vec![("default".into(), "Default".into()), ("vscode".into(), "Default + VS Code".into())],
                move |_| preset.borrow().keymap_preset.clone(),
                move |value, cx| {
                    match crate::keymap::set_preset(&value) {
                        Ok(()) => chosen.borrow_mut().keymap_preset = value.clone(),
                        Err(err) => log::warn!("{err}"),
                    }
                    for problem in crate::keymap::apply(cx) {
                        log::warn!("{problem}");
                    }
                },
            )
            .default_value("default"),
        )
        .description(format!(
            "Default + VS Code adds VS Code’s shortcuts ({}, {}, …) where they don’t clash.",
            crate::shortcuts::native_text("Ctrl+P"),
            crate::shortcuts::native_text("Ctrl+Shift+P")
        )),
        SettingItem::new(
            "keymap.toml",
            SettingField::render({
                let workspace = workspace.clone();
                move |_, _, _| action_button("edit-keymap", "Edit keymap.toml", "keymap-file", &workspace)
            }),
        )
        .description(format!(
            "{}: a command's id and its keys, for example go-to-file = \"ctrl-p\". Keyboard Shortcuts shows each command's id.",
            crate::keymap::keymap_path().display(),
        )),
        SettingItem::new(
            "All shortcuts",
            SettingField::render({
                let workspace = workspace.clone();
                move |_, _, _| action_button("show-shortcuts", "Keyboard Shortcuts", "shortcuts", &workspace)
            }),
        )
        .keywords(["shortcuts", "keys", "keybindings", "hotkeys"])
        .description("Every shortcut as it is now, with your keymap.toml and the keymap above, grouped and with a filter (Help → Keyboard Shortcuts)."),
    ]);
    SettingPage::new("Keymap")
        .icon(IconName::Keyboard)
        .description("Choose a keymap and add your own shortcuts. Find Action runs any command.")
        .group(own)
}

fn tasks_page(workspace: &WeakEntity<Workspace>, cx: &App) -> SettingPage {
    let mut groups: Vec<(String, usize)> = Vec::new();
    if let Some(ws) = workspace.upgrade() {
        for task in ws.read(cx).tasks().iter() {
            match groups.iter_mut().find(|(g, _)| *g == task.group) {
                Some((_, n)) => *n += 1,
                None => groups.push((task.group.clone(), 1)),
            }
        }
    }
    let total: usize = groups.iter().map(|(_, n)| n).sum();
    let detected = if groups.is_empty() {
        "None found in this project.".to_string()
    } else {
        format!(
            "{total} tasks: {}.",
            groups
                .iter()
                .map(|(g, n)| format!("{g} {n}"))
                .collect::<Vec<_>>()
                .join(", ")
        )
    };
    let edit = workspace.clone();
    let run = workspace.clone();
    SettingPage::new("Tasks").icon(IconName::SquarePlay).group(SettingGroup::new().items([
        SettingItem::new(
            "Project tasks file",
            SettingField::render(move |_, _, _| action_button("edit-tasks", "Edit", "edit-tasks", &edit)),
        )
        .description(".devixar/tasks.toml in the project: your own tasks, listed before the detected ones."),
        SettingItem::new(
            "Detected tasks",
            SettingField::render(move |_, _, _| action_button("run-task", "Run Task…", "run-task", &run)),
        )
        .description(detected),
    ]))
}

fn footer(workspace: &WeakEntity<Workspace>, probed: &Probed, cx: &App) -> impl IntoElement {
    let theme = cx.theme();
    let (note, color) = match probed.file_error.clone() {
        Some(err) => (
            format!("settings.toml has an error, so changes are not saved: {err}"),
            theme.danger,
        ),
        None => (
            format!(
                "Changes are saved to {} as you make them.",
                crate::settings::settings_path().display()
            ),
            theme.muted_foreground,
        ),
    };
    h_flex()
        .w_full()
        .gap_3()
        .justify_between()
        .child(
            div()
                .flex_1()
                .min_w_0()
                .text_xs()
                .text_color(color)
                .child(note),
        )
        .child(action_button(
            "settings-file",
            "Edit settings.toml",
            "settings-file",
            workspace,
        ))
}

#[cfg(test)]
mod tests {
    use gpui_kit::SharedString;
    use gpui_kit::component::IndexPath;
    use gpui_kit::component::searchable_list::SearchableListDelegate as _;

    use super::{FontList, FontSetting};
    use crate::fonts::Lists;

    fn names(names: &[&str]) -> Vec<String> {
        names.iter().map(|name| name.to_string()).collect()
    }

    /// The list as rows of text, a heading as `[title]`.
    fn rows(list: &FontList) -> Vec<String> {
        let mut rows = Vec::new();
        for (section, (group, _)) in list.shown.iter().enumerate() {
            let title = &list.groups[*group].0;
            if !title.is_empty() {
                rows.push(format!("[{title}]"));
            }
            for row in 0..list.items_count(section) {
                let font = list.item(IndexPath::default().section(section).row(row));
                let font = font.unwrap();
                rows.push(match &font.note {
                    Some(note) => format!("{} ({note})", font.title),
                    None => font.title.to_string(),
                });
            }
        }
        rows
    }

    fn fonts() -> (Lists, Vec<String>) {
        let lists = Lists {
            all: names(&["Cantarell", "Fira Code", "Inter Variable", "Noto Sans Mono"]),
            monospace: names(&["Fira Code", "Noto Sans Mono"]),
        };
        let mut installed = lists.all.clone();
        installed.push("Noto Color Emoji".into());
        (lists, installed)
    }

    fn no_bold(family: &str) -> Option<bool> {
        Some(family != "Inter Variable")
    }

    #[test]
    fn the_interface_font_list() {
        let (lists, installed) = fonts();
        let list = FontList::build(
            FontSetting::Interface,
            &lists,
            &installed,
            "Cantarell",
            SharedString::default(),
            no_bold,
        );
        assert_eq!(
            rows(&list),
            [
                "Default (Cantarell)",
                "Cantarell",
                "Fira Code",
                "Inter Variable (no bold)",
                "Noto Sans Mono"
            ]
        );
        // The default is the empty setting.
        let empty = SharedString::default();
        assert_eq!(list.position(&empty), Some(IndexPath::default()));
    }

    #[test]
    fn the_editor_font_list_has_monospace_fonts_first() {
        let (lists, installed) = fonts();
        let build = |lists: &Lists, current: &str| {
            FontList::build(
                FontSetting::Editor,
                lists,
                &installed,
                "Noto Sans Mono",
                current.to_string().into(),
                no_bold,
            )
        };
        assert_eq!(
            rows(&build(&lists, "Fira Code")),
            [
                "[Monospace]",
                "Default (Noto Sans Mono)",
                "Fira Code",
                "Noto Sans Mono",
                "[Other fonts]",
                "Cantarell",
                "Inter Variable"
            ]
        );
        // Until the font files are read, one list.
        let unread = Lists {
            all: lists.all.clone(),
            monospace: Vec::new(),
        };
        assert_eq!(
            rows(&build(&unread, "")),
            [
                "Default (Noto Sans Mono)",
                "Cantarell",
                "Fira Code",
                "Inter Variable",
                "Noto Sans Mono"
            ]
        );
    }

    #[test]
    fn a_font_that_is_set_but_not_listed_stays_in_the_list() {
        let (lists, installed) = fonts();
        let build = |current: &str| {
            FontList::build(
                FontSetting::Editor,
                &lists,
                &installed,
                "Noto Sans Mono",
                current.to_string().into(),
                no_bold,
            )
        };
        assert_eq!(
            rows(&build("Menlo"))[..3],
            [
                "[Monospace]",
                "Default (Noto Sans Mono)",
                "Menlo (not installed)"
            ]
        );
        assert_eq!(
            rows(&build("Noto Color Emoji"))[2],
            "Noto Color Emoji (has no letters)"
        );
        let menlo: SharedString = "Menlo".into();
        assert_eq!(
            build("Menlo").position(&menlo),
            Some(IndexPath::default().row(1))
        );
    }

    #[test]
    fn searching_the_font_list() {
        let (lists, installed) = fonts();
        let mut list = FontList::build(
            FontSetting::Editor,
            &lists,
            &installed,
            "Noto Sans Mono",
            SharedString::default(),
            no_bold,
        );
        list.search(" NOTO ");
        assert_eq!(
            rows(&list),
            ["[Monospace]", "Default (Noto Sans Mono)", "Noto Sans Mono"]
        );
        // Positions are those of the rows that are left.
        let noto: SharedString = "Noto Sans Mono".into();
        assert_eq!(list.position(&noto), Some(IndexPath::default().row(1)));
        list.search("inter");
        assert_eq!(rows(&list), ["[Other fonts]", "Inter Variable"]);
        let inter: SharedString = "Inter Variable".into();
        assert_eq!(list.position(&inter), Some(IndexPath::default()));
        assert_eq!(list.position(&noto), None);
        list.search("nothing like it");
        assert!(rows(&list).is_empty());
        list.search("");
        assert_eq!(rows(&list).len(), 7);
    }
}
