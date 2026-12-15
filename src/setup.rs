//! The first-run setup: shown once, the first time Devixar starts, in place
//! of the start screen. Four steps, each can be passed over and the whole
//! can be skipped: bring settings over from other editors, pick the look and
//! the keymap, pick the languages you use (their language servers installed
//! and their documentation downloaded), and see the coding agents and AI
//! models there are. Find Action → Set Up Devixar… shows it again.

use std::collections::{BTreeSet, HashMap};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::spinner::Spinner;
use gpui_kit::component::tag::Tag;
use gpui_kit::component::{
    ActiveTheme as _, Sizable as _, TitleBar, WindowExt as _, h_flex, v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::settings::Settings;

/// Show the setup in the next start screen.
static PENDING: AtomicBool = AtomicBool::new(false);

/// Written when the setup is finished or skipped.
fn done_marker() -> PathBuf {
    crate::settings::config_dir().join(".setup-done")
}

/// At startup, before anything writes settings.toml: the setup is due when
/// Devixar has never run here.
pub fn check_first_run() {
    let first = !crate::settings::settings_path().exists() && !done_marker().exists();
    PENDING.store(first, Ordering::SeqCst);
}

/// Shows the setup in the next window's start screen.
pub fn request() {
    PENDING.store(true, Ordering::SeqCst);
}

/// Whether the start screen about to be shown is to be the setup instead.
pub fn take_pending() -> bool {
    PENDING.swap(false, Ordering::SeqCst)
}

pub enum SetupEvent {
    Done,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Step {
    Import,
    Look,
    Languages,
    Ai,
}

const STEPS: [(Step, &str); 4] = [
    (Step::Import, "Import"),
    (Step::Look, "Look & Keymap"),
    (Step::Languages, "Languages"),
    (Step::Ai, "AI"),
];

/// A language with a language server.
struct Language {
    id: String,
    name: String,
    /// The server Devixar starts, when one is installed.
    installed: Option<String>,
    /// The server to install and the command that installs it here.
    installer: Option<(String, String)>,
    /// How to install it otherwise.
    help: String,
    docsets: Vec<String>,
}

enum Job {
    Running,
    Done,
    Failed(String),
}

pub struct Setup {
    step: usize,
    /// Other editors to import from: name, whether a JetBrains IDE, folder.
    import_sources: Vec<(String, bool, PathBuf)>,
    languages: Vec<Language>,
    chosen: BTreeSet<String>,
    installs: HashMap<String, Job>,
    docs: HashMap<String, Job>,
    docs_installed: Vec<String>,
    agents: Vec<(&'static str, PathBuf)>,
    acp_agents: Vec<String>,
    /// The local Ollama's models, once asked; None while asking.
    ollama: Option<Result<Vec<String>, String>>,
    keymap: String,
    _ollama: Option<Task<()>>,
    _subscription: Subscription,
}

impl EventEmitter<SetupEvent> for Setup {}

impl Setup {
    pub fn new(_: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut import_sources = Vec::new();
        for found in crate::import::jetbrains_products() {
            import_sources.push((found.name, true, found.dir));
        }
        for found in crate::import::vscode_installations() {
            import_sources.push((found.name, false, found.dir));
        }
        let ollama_installed = crate::languages::which("ollama").is_some();
        let ollama = ollama_installed.then(|| {
            let task = cx.background_spawn(async { crate::agents::ollama_models() });
            cx.spawn(async move |this, cx| {
                let models = task.await;
                _ = this.update(cx, |this, cx| {
                    this.ollama = Some(Ok(models));
                    cx.notify();
                });
            })
        });
        let keymap = crate::keymap::load()
            .map(|k| k.preset.to_lowercase())
            .unwrap_or_default();
        let mut setup = Self {
            step: 0,
            import_sources,
            languages: Vec::new(),
            chosen: BTreeSet::new(),
            installs: HashMap::new(),
            docs: HashMap::new(),
            docs_installed: Vec::new(),
            agents: Vec::new(),
            acp_agents: Vec::new(),
            ollama: if ollama_installed {
                None
            } else {
                Some(Err("not installed".into()))
            },
            keymap: if keymap == "vscode" {
                "vscode".into()
            } else {
                "default".into()
            },
            _ollama: ollama,
            // Providers added on the AI step show at once.
            _subscription: cx.observe_global::<Settings>(|this, cx| {
                this.acp_agents = crate::acp::agents(Settings::global(cx))
                    .into_iter()
                    .map(|a| a.name)
                    .collect();
                cx.notify();
            }),
        };
        setup.look_around(cx);
        setup
    }

    /// What is installed: language servers, docsets, coding agents.
    fn look_around(&mut self, cx: &App) {
        let mut languages: Vec<Language> = crate::languages::Languages::global(cx)
            .all()
            .iter()
            .filter(|l| !l.servers.is_empty())
            .map(|l| Language {
                id: l.id.clone(),
                name: l.display_name().to_string(),
                installed: l
                    .servers
                    .iter()
                    .find(|s| crate::languages::which(&s.command).is_some())
                    .map(|s| s.command.clone()),
                installer: l
                    .servers
                    .iter()
                    .find_map(|s| s.installer().map(|i| (s.command.clone(), i.command))),
                help: l
                    .servers
                    .first()
                    .map(|s| s.install_ways())
                    .unwrap_or_default(),
                docsets: crate::docs::language_docsets(&l.id, cx),
            })
            .collect();
        languages.sort_by_key(|l| l.name.to_lowercase());
        languages.dedup_by(|a, b| a.name == b.name);
        self.languages = languages;
        self.docs_installed = crate::docs::load_installed()
            .iter()
            .map(|d| d.meta.slug.clone())
            .collect();
        self.agents = crate::agents::known_statuses()
            .into_iter()
            .filter_map(|s| Some((s.name, s.path?)))
            .collect();
        self.acp_agents = crate::acp::agents(Settings::global(cx))
            .into_iter()
            .map(|a| a.name)
            .collect();
    }

    fn finish(&mut self, cx: &mut Context<Self>) {
        let marker = done_marker();
        if let Some(dir) = marker.parent() {
            _ = std::fs::create_dir_all(dir);
        }
        if let Err(err) = std::fs::write(&marker, "") {
            log::warn!("{}: {err}", marker.display());
        }
        cx.emit(SetupEvent::Done);
    }

    fn docset_installed(&self, name: &str) -> bool {
        let prefix = format!("{name}~");
        self.docs_installed
            .iter()
            .any(|slug| slug == name || slug.starts_with(&prefix))
    }

    fn install_server(&mut self, id: String, command: String, cx: &mut Context<Self>) {
        self.installs.insert(id.clone(), Job::Running);
        cx.notify();
        let task = cx.background_spawn(async move { run_shell(&command) });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            _ = this.update(cx, |this, cx| {
                let job = match result {
                    Ok(()) => Job::Done,
                    Err(err) => Job::Failed(err),
                };
                this.installs.insert(id, job);
                this.look_around(cx);
                cx.notify();
            });
        })
        .detach();
    }

    fn download_docs(&mut self, id: String, docsets: Vec<String>, cx: &mut Context<Self>) {
        self.docs.insert(id.clone(), Job::Running);
        cx.notify();
        let settings = Settings::global(cx).docs.clone();
        let task = cx.background_spawn(async move {
            let mut catalog = crate::docs::cached_catalog();
            if catalog.is_empty() {
                catalog = crate::docs::fetch_catalog(&settings.catalog_url)
                    .map_err(|e| format!("{e:#}"))?;
            }
            for name in &docsets {
                let entry = crate::docs::resolve(&catalog, name)
                    .ok_or_else(|| format!("DevDocs has no {name}"))?;
                crate::docs::install(entry, &settings.documents_url)
                    .map_err(|e| format!("{name}: {e:#}"))?;
            }
            Ok::<(), String>(())
        });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            _ = this.update(cx, |this, cx| {
                let job = match result {
                    Ok(()) => Job::Done,
                    Err(err) => Job::Failed(err),
                };
                this.docs.insert(id, job);
                this.look_around(cx);
                cx.notify();
            });
        })
        .detach();
    }

    // ------------------------------------------------------------ steps

    fn render_import(&self, cx: &mut Context<Self>) -> Div {
        let muted = cx.theme().muted_foreground;
        let mut body = v_flex().gap_3().child(lead(
            "Bring your projects, theme, fonts, editor options, code style and shortcuts over from the editor you use now. \
             You see what was found and pick the parts before anything is written.",
            muted,
        ));
        if self.import_sources.is_empty() {
            return body.child(div().text_sm().text_color(muted).child(
                "No JetBrains IDE or VS Code settings were found on this computer. Next is fine.",
            ));
        }
        for (ix, (name, jetbrains, dir)) in self.import_sources.iter().enumerate() {
            let (jetbrains, dir2) = (*jetbrains, dir.clone());
            body = body.child(row(
                name.clone(),
                crate::projects::tilde(dir),
                Button::new(("setup-import", ix))
                    .label("Import…")
                    .outline()
                    .small()
                    .on_click(move |_, window, cx| {
                        let imported = if jetbrains {
                            crate::import::from_jetbrains(&dir2)
                        } else {
                            crate::import::from_vscode(&dir2)
                        };
                        crate::settings_view::import_dialog(imported, window, cx);
                    })
                    .into_any_element(),
                cx,
            ));
        }
        body.child(row(
            "Only the projects".into(),
            "Of all the editors above, without their settings".into(),
            Button::new("setup-import-projects")
                .label("Import…")
                .outline()
                .small()
                .on_click(|_, window, cx| crate::settings_view::import_projects(window, cx))
                .into_any_element(),
            cx,
        ))
    }

    fn render_look(&self, cx: &mut Context<Self>) -> Div {
        let muted = cx.theme().muted_foreground;
        let settings = Settings::global(cx);
        let theme = settings.theme.clone();
        let size = settings.editor_font_size;
        let choice = |id: &'static str, label: &'static str, on: bool| {
            let button = Button::new(id).label(label).small();
            if on {
                button.primary()
            } else {
                button.outline()
            }
        };
        let themes = h_flex().gap_1().children(
            [("system", "System"), ("light", "Light"), ("dark", "Dark")].map(|(value, label)| {
                choice(
                    match value {
                        "system" => "setup-theme-system",
                        "light" => "setup-theme-light",
                        _ => "setup-theme-dark",
                    },
                    label,
                    theme == value,
                )
                .on_click(move |_, window, cx| {
                    set_and_apply("theme", value, window, cx);
                })
            }),
        );
        let sizes = h_flex()
            .gap_1()
            .children([12.0_f32, 13.0, 14.0, 16.0].map(|value| {
                Button::new(SharedString::from(format!("setup-size-{value}")))
                    .label(format!("{value}"))
                    .small()
                    .map(|b| {
                        if (size - value).abs() < 0.1 {
                            b.primary()
                        } else {
                            b.outline()
                        }
                    })
                    .on_click(move |_, window, cx| {
                        set_and_apply("editor_font_size", value as f64, window, cx);
                    })
            }));
        let keymap = self.keymap.clone();
        let keymaps = h_flex().gap_1().children(
            [("default", "JetBrains"), ("vscode", "JetBrains + VS Code")].map(|(value, label)| {
                choice(
                    if value == "default" {
                        "setup-keymap-default"
                    } else {
                        "setup-keymap-vscode"
                    },
                    label,
                    keymap == value,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    match crate::keymap::set_preset(value) {
                        Ok(()) => this.keymap = value.to_string(),
                        Err(err) => log::warn!("{err}"),
                    }
                    for problem in crate::keymap::apply(cx) {
                        log::warn!("{problem}");
                    }
                    cx.notify();
                }))
            }),
        );
        v_flex()
            .gap_3()
            .child(lead(
                "Everything here is in Settings too (the gear on the start screen, or Ctrl+Alt+S in a project).",
                muted,
            ))
            .child(row("Theme".into(), "System follows the desktop's light or dark mode".into(), themes.into_any_element(), cx))
            .child(row("Editor font size".into(), "The terminal follows it".into(), sizes.into_any_element(), cx))
            .child(row(
                "Keymap".into(),
                "JetBrains IDE shortcuts; the second adds VS Code's (Ctrl+P, Ctrl+Shift+P, …) where they don't clash".into(),
                keymaps.into_any_element(),
                cx,
            ))
    }

    fn render_languages(&self, cx: &mut Context<Self>) -> Div {
        let theme = cx.theme().clone();
        let mut chips = h_flex().gap_1().flex_wrap();
        for language in &self.languages {
            let id = language.id.clone();
            let on = self.chosen.contains(&language.id);
            chips = chips.child(
                Button::new(SharedString::from(format!("setup-lang-{}", language.id)))
                    .label(language.name.clone())
                    .xsmall()
                    .map(|b| if on { b.primary() } else { b.outline() })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if !this.chosen.remove(&id) {
                            this.chosen.insert(id.clone());
                        }
                        cx.notify();
                    })),
            );
        }
        let mut body = v_flex()
            .gap_3()
            .child(lead(
                "Pick the languages you work in. Each needs a language server for completion, go to definition, \
                 errors and formatting, and can have its documentation offline. Devixar starts a server when you open a file.",
                theme.muted_foreground,
            ))
            .child(chips);
        for language in self
            .languages
            .iter()
            .filter(|l| self.chosen.contains(&l.id))
        {
            let mut actions = h_flex().gap_1().items_center();
            let mut detail: String;
            match (&language.installed, self.installs.get(&language.id)) {
                (Some(server), _) => {
                    actions = actions.child(Tag::success().outline().small().child("Server ready"));
                    detail = format!("{server} starts when you open a file");
                }
                (None, Some(Job::Running)) => {
                    actions = actions.child(Spinner::new().small());
                    detail = format!(
                        "Installing {}…",
                        language.installer.as_ref().map_or("", |(s, _)| s.as_str())
                    );
                }
                (None, Some(Job::Failed(err))) => {
                    actions = actions.child(Tag::danger().outline().small().child("Failed"));
                    detail = err.clone();
                }
                (None, _) => match &language.installer {
                    Some((server, command)) => {
                        let (id, command2) = (language.id.clone(), command.clone());
                        actions = actions.child(
                            Button::new(SharedString::from(format!(
                                "setup-install-{}",
                                language.id
                            )))
                            .label("Install")
                            .outline()
                            .small()
                            .tooltip(command.clone())
                            .on_click(cx.listener(
                                move |this, _, _, cx| {
                                    this.install_server(id.clone(), command2.clone(), cx)
                                },
                            )),
                        );
                        detail = format!("Installs {server}: {command}");
                    }
                    None => {
                        actions = actions
                            .child(Tag::secondary().outline().small().child("Not installed"));
                        detail = language.help.clone();
                    }
                },
            }
            let wanted: Vec<String> = language
                .docsets
                .iter()
                .filter(|d| !self.docset_installed(d))
                .cloned()
                .collect();
            match self.docs.get(&language.id) {
                Some(Job::Running) => {
                    actions = actions.child(Spinner::new().small());
                }
                Some(Job::Failed(err)) => {
                    let id = language.id.clone();
                    actions = actions.child(
                        Button::new(SharedString::from(format!("setup-docs-{}", language.id)))
                            .label("Retry Docs")
                            .ghost()
                            .small()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.download_docs(id.clone(), wanted.clone(), cx)
                            })),
                    );
                    detail = format!("{detail} · Docs: {err}");
                }
                _ if language.docsets.is_empty() => {}
                _ if wanted.is_empty() => {
                    actions = actions.child(Tag::success().outline().small().child("Docs offline"));
                }
                _ => {
                    let id = language.id.clone();
                    let names = wanted.join(", ");
                    actions = actions.child(
                        Button::new(SharedString::from(format!("setup-docs-{}", language.id)))
                            .label("Download Docs")
                            .ghost()
                            .small()
                            .tooltip(format!("From DevDocs: {names}"))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.download_docs(id.clone(), wanted.clone(), cx)
                            })),
                    );
                }
            }
            body = body.child(row(
                language.name.clone(),
                detail,
                actions.into_any_element(),
                cx,
            ));
        }
        body
    }

    fn render_ai(&self, cx: &mut Context<Self>) -> Div {
        let theme = cx.theme().clone();
        let muted = theme.muted_foreground;
        let agents = if self.agents.is_empty() {
            "None found. Claude Code, Codex, Gemini CLI, OpenCode, Lumo Code and others are listed once installed".to_string()
        } else {
            self.agents
                .iter()
                .map(|(name, _)| *name)
                .collect::<Vec<_>>()
                .join(", ")
        };
        let acp = if self.acp_agents.is_empty() {
            "None yet.".to_string()
        } else {
            self.acp_agents.join(", ")
        };
        let ollama = match &self.ollama {
            None => "Looking…".to_string(),
            Some(Err(_)) => {
                "Not installed. With it, local models run in a terminal tab and with Devixar Agent."
                    .into()
            }
            Some(Ok(models)) if models.is_empty() => {
                "Installed, no models yet: ollama pull qwen3.5:4b".into()
            }
            Some(Ok(models)) => {
                let mut shown = models
                    .iter()
                    .take(6)
                    .cloned()
                    .collect::<Vec<_>>()
                    .join(", ");
                if models.len() > 6 {
                    shown.push_str(&format!(" and {} more", models.len() - 6));
                }
                format!(
                    "{} model{}: {shown}. Each runs in a terminal tab, and with Devixar Agent (Ollama) in the Agent tool window.",
                    models.len(),
                    if models.len() == 1 { "" } else { "s" },
                )
            }
        };
        let providers: Vec<String> = Settings::global(cx)
            .ai_providers
            .iter()
            .map(|p| p.name.clone())
            .collect();
        let providers = if providers.is_empty() {
            "Hetzner's Inference API, OpenRouter, Mistral, a vLLM server: any service with an OpenAI-compatible API, \
             for Devixar's own agent."
                .to_string()
        } else {
            format!("{}.", providers.join(", "))
        };
        v_flex()
            .gap_3()
            .child(lead(
                "Devixar works next to coding agents: they edit the project, the editor shows their changes. \
                 Settings → Coding Agents has all of this.",
                muted,
            ))
            .child(row(
                "Coding agents found".into(),
                format!("{agents}. They start in a terminal tab from the ⌄ next to the terminal's +."),
                div().into_any_element(),
                cx,
            ))
            .child(row(
                "Agent tool window".into(),
                format!("Agents that speak ACP, without a terminal: {acp}"),
                div().into_any_element(),
                cx,
            ))
            .child(row("Ollama".into(), ollama, div().into_any_element(), cx))
            .child(row(
                "AI providers".into(),
                providers,
                Button::new("setup-ai-provider")
                    .label("Add AI Provider…")
                    .outline()
                    .small()
                    .on_click(|_, window, cx| crate::settings_view::add_ai_provider_dialog(window, cx))
                    .into_any_element(),
                cx,
            ))
    }
}

/// Sets a setting and applies the look at once.
fn set_and_apply(key: &str, value: impl Into<toml_edit::Value>, window: &mut Window, cx: &mut App) {
    match Settings::set(key, value) {
        Ok(()) => {
            cx.set_global(Settings::load());
            let settings = Settings::global(cx).clone();
            crate::themes::apply(&settings, Some(window), cx);
            window.refresh();
        }
        Err(err) => window.push_notification(err, cx),
    }
}

/// Runs an install command in the system's shell; its last lines on failure.
fn run_shell(command: &str) -> Result<(), String> {
    let mut child = if cfg!(windows) {
        let mut c = std::process::Command::new("powershell");
        c.args(["-NoProfile", "-Command", command]);
        c
    } else {
        let mut c = std::process::Command::new("sh");
        c.args(["-c", command]);
        c
    };
    crate::platform::no_console_window(&mut child);
    let output = child
        .stdin(std::process::Stdio::null())
        .output()
        .map_err(|e| format!("{command}: {e}"))?;
    if output.status.success() {
        return Ok(());
    }
    let text = String::from_utf8_lossy(&output.stderr);
    let text = if text.trim().is_empty() {
        String::from_utf8_lossy(&output.stdout).into_owned()
    } else {
        text.into_owned()
    };
    let tail: Vec<&str> = text
        .lines()
        .rev()
        .take(3)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect();
    Err(format!("{command} failed: {}", tail.join(" ").trim()))
}

fn lead(text: &'static str, color: Hsla) -> Div {
    div().text_sm().text_color(color).child(text)
}

/// A line of a step: title and detail on the left, controls on the right.
fn row(title: String, detail: String, control: AnyElement, cx: &App) -> Div {
    let theme = cx.theme();
    h_flex()
        .gap_4()
        .py_2()
        .border_b_1()
        .border_color(theme.border)
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .gap_0p5()
                .child(
                    div()
                        .text_sm()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(title),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .child(detail),
                ),
        )
        .child(div().flex_none().child(control))
}

impl Render for Setup {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let (step, title) = STEPS[self.step];
        let body = match step {
            Step::Import => self.render_import(cx),
            Step::Look => self.render_look(cx),
            Step::Languages => self.render_languages(cx),
            Step::Ai => self.render_ai(cx),
        };
        let mut steps = h_flex().gap_2().items_center();
        for (n, (_, name)) in STEPS.iter().enumerate() {
            if n > 0 {
                steps = steps.child(div().text_color(theme.muted_foreground).child("›"));
            }
            steps = steps.child(
                div()
                    .id(("setup-step", n))
                    .text_sm()
                    .cursor_pointer()
                    .when(n == self.step, |d| {
                        d.font_weight(FontWeight::BOLD).text_color(theme.foreground)
                    })
                    .when(n != self.step, |d| d.text_color(theme.muted_foreground))
                    .child(format!("{} {name}", n + 1))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.step = n;
                        cx.notify();
                    })),
            );
        }
        let last = self.step + 1 == STEPS.len();
        let footer = h_flex()
            .gap_2()
            .pt_4()
            .child(
                Button::new("setup-skip")
                    .label("Skip Setup")
                    .ghost()
                    .small()
                    .on_click(cx.listener(|this, _, _, cx| this.finish(cx))),
            )
            .child(div().flex_1())
            .when(self.step > 0, |footer| {
                footer.child(
                    Button::new("setup-back")
                        .label("Back")
                        .outline()
                        .small()
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.step -= 1;
                            cx.notify();
                        })),
                )
            })
            .child(
                Button::new("setup-next")
                    .label(if last { "Finish" } else { "Next" })
                    .primary()
                    .small()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if last {
                            this.finish(cx);
                        } else {
                            this.step += 1;
                            cx.notify();
                        }
                    })),
            );
        v_flex()
            .id("setup")
            .size_full()
            .bg(theme.background)
            .text_color(theme.foreground)
            .child(
                TitleBar::new().child(
                    h_flex()
                        .pl_2()
                        .gap_1p5()
                        .child(img(crate::assets::LOGO).size(px(18.)).flex_none())
                        .child(div().text_sm().font_weight(FontWeight::BOLD).child(crate::APP_TITLE)),
                ),
            )
            .child(
                div()
                    .id("setup-scroll")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .child(
                        v_flex()
                            .mx_auto()
                            .w_full()
                            .max_w(px(760.))
                            .px_8()
                            .py_8()
                            .gap_4()
                            .child(
                                h_flex()
                                    .gap_3()
                                    .child(img(crate::assets::LOGO).size(px(40.)).flex_none())
                                    .child(
                                        v_flex()
                                            .child(div().text_xl().font_weight(FontWeight::BOLD).child(format!("Welcome to {}", crate::APP_TITLE)))
                                            .child(div().text_sm().text_color(theme.muted_foreground).child(
                                                "A few choices to start with. Skip any of them: all are in Settings later.",
                                            )),
                                    ),
                            )
                            .child(steps)
                            .child(div().text_lg().font_weight(FontWeight::SEMIBOLD).child(title))
                            .child(body)
                            .child(footer),
                    ),
            )
    }
}
