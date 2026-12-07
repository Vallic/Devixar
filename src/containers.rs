//! The Containers tool window: Docker and Podman containers, grouped by
//! their Compose project (DDEV's too), this project's first. Start, stop and
//! restart them; logs and a shell open in terminal tabs. The list refreshes
//! every few seconds while the window shows.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Icon, Selectable as _, Sizable as _, WindowExt as _,
    h_flex, v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use serde_json::Value;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Engine {
    Docker,
    Podman,
}

impl Engine {
    pub fn bin(self) -> &'static str {
        match self {
            Engine::Docker => "docker",
            Engine::Podman => "podman",
        }
    }

    /// The engines installed here.
    pub fn installed() -> Vec<Engine> {
        [Engine::Docker, Engine::Podman]
            .into_iter()
            .filter(|e| crate::languages::which(e.bin()).is_some())
            .collect()
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Container {
    pub engine: Engine,
    pub id: String,
    pub name: String,
    pub image: String,
    /// "running", "exited", "paused", "restarting", "created" …
    pub state: String,
    /// "Up 2 hours (healthy)".
    pub status: String,
    pub ports: String,
    /// The Compose project and service, from the container's labels.
    pub project: Option<String>,
    pub service: Option<String>,
    /// The folder the Compose project was started from.
    pub working_dir: Option<PathBuf>,
}

impl Container {
    pub fn running(&self) -> bool {
        self.state == "running"
    }

    /// Whether the container belongs to the project in `root`: started from
    /// it (or its `.ddev` folder), or a Compose project named after it.
    pub fn belongs_to(&self, root: &Path) -> bool {
        if self
            .working_dir
            .as_deref()
            .is_some_and(|dir| dir.starts_with(root))
        {
            return true;
        }
        let folder = root
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or_default()
            .to_lowercase();
        self.project
            .as_deref()
            .is_some_and(|p| !folder.is_empty() && p == compose_name(&folder))
    }

    /// The service name for Compose containers, else the container's name.
    pub fn label(&self) -> &str {
        self.service.as_deref().unwrap_or(&self.name)
    }
}

/// The project name Compose makes of a folder's name.
fn compose_name(folder: &str) -> String {
    folder
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'))
        .collect::<String>()
        .to_lowercase()
}

const DOCKER_FORMAT: &str = concat!(
    "{{.ID}}\t{{.Names}}\t{{.Image}}\t{{.State}}\t{{.Status}}\t{{.Ports}}\t",
    "{{.Label \"com.docker.compose.project\"}}\t{{.Label \"com.docker.compose.service\"}}\t",
    "{{.Label \"com.docker.compose.project.working_dir\"}}"
);

/// The containers of one engine, running or not.
pub fn list(engine: Engine) -> anyhow::Result<Vec<Container>> {
    let output = match engine {
        Engine::Docker => Command::new("docker")
            .args(["ps", "-a", "--no-trunc", "--format", DOCKER_FORMAT])
            .output(),
        Engine::Podman => Command::new("podman")
            .args(["ps", "-a", "--format", "json"])
            .output(),
    }
    .map_err(|err| anyhow::anyhow!("{}: {err}", engine.bin()))?;
    if !output.status.success() {
        let message = String::from_utf8_lossy(&output.stderr).trim().to_string();
        anyhow::bail!("{}: {}", engine.bin(), first_line(&message));
    }
    let text = String::from_utf8_lossy(&output.stdout);
    Ok(match engine {
        Engine::Docker => parse_docker(&text),
        Engine::Podman => parse_podman(&text),
    })
}

fn first_line(text: &str) -> &str {
    text.lines().find(|l| !l.trim().is_empty()).unwrap_or(text)
}

fn non_empty(s: &str) -> Option<String> {
    let s = s.trim();
    (!s.is_empty() && s != "<no value>").then(|| s.to_string())
}

fn parse_docker(text: &str) -> Vec<Container> {
    text.lines()
        .filter_map(|line| {
            let f: Vec<&str> = line.split('\t').collect();
            if f.len() < 9 {
                return None;
            }
            Some(Container {
                engine: Engine::Docker,
                id: f[0].chars().take(12).collect(),
                name: f[1].split(',').next().unwrap_or(f[1]).to_string(),
                image: f[2].to_string(),
                state: f[3].to_lowercase(),
                status: f[4].to_string(),
                ports: f[5].to_string(),
                project: non_empty(f[6]),
                service: non_empty(f[7]),
                working_dir: non_empty(f[8]).map(PathBuf::from),
            })
        })
        .collect()
}

fn parse_podman(text: &str) -> Vec<Container> {
    let Ok(Value::Array(items)) = serde_json::from_str::<Value>(text) else {
        return Vec::new();
    };
    items
        .iter()
        .map(|c| {
            let label = |key: &str| c["Labels"][key].as_str().and_then(non_empty);
            let ports = c["Ports"]
                .as_array()
                .map(|ports| {
                    ports
                        .iter()
                        .filter_map(|p| {
                            let host = p["host_port"].as_u64()?;
                            let inside = p["container_port"].as_u64()?;
                            Some(format!(
                                "{host}->{inside}/{}",
                                p["protocol"].as_str().unwrap_or("tcp")
                            ))
                        })
                        .collect::<Vec<_>>()
                        .join(", ")
                })
                .unwrap_or_default();
            Container {
                engine: Engine::Podman,
                id: c["Id"]
                    .as_str()
                    .unwrap_or_default()
                    .chars()
                    .take(12)
                    .collect(),
                name: c["Names"][0].as_str().unwrap_or_default().to_string(),
                image: c["Image"].as_str().unwrap_or_default().to_string(),
                state: c["State"].as_str().unwrap_or_default().to_lowercase(),
                status: c["Status"].as_str().unwrap_or_default().to_string(),
                ports,
                project: label("com.docker.compose.project")
                    .or_else(|| label("io.podman.compose.project")),
                service: label("com.docker.compose.service")
                    .or_else(|| label("io.podman.compose.service")),
                working_dir: label("com.docker.compose.project.working_dir")
                    .or_else(|| label("io.podman.compose.project.working_dir"))
                    .map(PathBuf::from),
            }
        })
        .collect()
}

/// Every engine's containers; the errors of engines that failed.
pub fn list_all() -> (Vec<Container>, Vec<String>) {
    let (mut all, mut errors) = (Vec::new(), Vec::new());
    for engine in Engine::installed() {
        match list(engine) {
            Ok(containers) => all.extend(containers),
            Err(err) => errors.push(err.to_string()),
        }
    }
    (all, errors)
}

/// A group of containers: one Compose project, or the rest.
#[derive(Clone, Debug)]
struct Group {
    title: String,
    this_project: bool,
    containers: Vec<Container>,
}

fn group(containers: Vec<Container>, root: &Path) -> Vec<Group> {
    let mut groups: Vec<Group> = Vec::new();
    for container in containers {
        let title = container
            .project
            .clone()
            .unwrap_or_else(|| "Other containers".into());
        let this_project = container.belongs_to(root);
        match groups.iter_mut().find(|g| g.title == title) {
            Some(group) => {
                group.this_project |= this_project;
                group.containers.push(container);
            }
            None => groups.push(Group {
                title,
                this_project,
                containers: vec![container],
            }),
        }
    }
    for group in &mut groups {
        group
            .containers
            .sort_by(|a, b| (!a.running(), a.label()).cmp(&(!b.running(), b.label())));
    }
    // This project's first, the loose containers last.
    groups.sort_by_key(|g| {
        (
            !g.this_project,
            g.title == "Other containers",
            g.title.clone(),
        )
    });
    groups
}

enum Row {
    Group(usize),
    Container(usize, usize),
}

pub enum ContainersEvent {
    /// Run a command in a terminal tab: logs, a shell.
    Terminal { name: String, command: String },
}

pub struct ContainersPanel {
    root: PathBuf,
    engines: Vec<Engine>,
    groups: Vec<Group>,
    errors: Vec<String>,
    loaded: bool,
    loading: bool,
    /// Commands running (start/stop …), by container name.
    busy: Vec<String>,
    /// Stopped containers are listed too (old ones pile up).
    show_stopped: bool,
    /// Groups folded, by title.
    folded: std::collections::HashSet<String>,
    last_render: Instant,
    focus_handle: FocusHandle,
    scroll: UniformListScrollHandle,
    task: Task<()>,
    _poll: Task<()>,
}

impl EventEmitter<ContainersEvent> for ContainersPanel {}

impl Focusable for ContainersPanel {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl ContainersPanel {
    pub fn new(root: PathBuf, cx: &mut Context<Self>) -> Self {
        // Every 3 s, while the window was drawn lately (it is showing).
        let poll = cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_secs(3)).await;
                let Ok(showing) = this.update(cx, |this, _| {
                    this.last_render.elapsed() < Duration::from_secs(2)
                }) else {
                    return;
                };
                if showing {
                    _ = this.update(cx, |this, cx| this.refresh(cx));
                }
            }
        });
        Self {
            root,
            engines: Vec::new(),
            groups: Vec::new(),
            errors: Vec::new(),
            loaded: false,
            loading: false,
            busy: Vec::new(),
            show_stopped: false,
            folded: Default::default(),
            last_render: Instant::now() - Duration::from_secs(60),
            focus_handle: cx.focus_handle(),
            scroll: UniformListScrollHandle::new(),
            task: Task::ready(()),
            _poll: poll,
        }
    }

    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        if self.loading {
            return;
        }
        self.loading = true;
        let root = self.root.clone();
        self.task = cx.spawn(async move |this, cx| {
            let (engines, groups, errors) = cx
                .background_spawn(async move {
                    let engines = Engine::installed();
                    let (containers, errors) = list_all();
                    (engines, group(containers, &root), errors)
                })
                .await;
            _ = this.update(cx, |this, cx| {
                this.engines = engines;
                this.groups = groups;
                this.errors = errors;
                this.loaded = true;
                this.loading = false;
                cx.notify();
            });
        });
        cx.notify();
    }

    fn rows(&self) -> Vec<Row> {
        let mut rows = Vec::new();
        for (g, group) in self.groups.iter().enumerate() {
            let shown: Vec<usize> = (0..group.containers.len())
                .filter(|&c| self.show_stopped || group.containers[c].running())
                .collect();
            // Other projects with nothing running take no room.
            if shown.is_empty() && !group.this_project && !self.show_stopped {
                continue;
            }
            rows.push(Row::Group(g));
            if !self.folded.contains(&group.title) {
                rows.extend(shown.into_iter().map(|c| Row::Container(g, c)));
            }
        }
        rows
    }

    /// `docker start|stop|restart` on containers, then a refresh.
    fn run(
        &mut self,
        verb: &'static str,
        containers: Vec<Container>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let names: Vec<String> = containers.iter().map(|c| c.name.clone()).collect();
        self.busy.extend(names.iter().cloned());
        cx.notify();
        let mut by_engine: Vec<(Engine, Vec<String>)> = Vec::new();
        for c in &containers {
            match by_engine.iter_mut().find(|(e, _)| *e == c.engine) {
                Some((_, list)) => list.push(c.name.clone()),
                None => by_engine.push((c.engine, vec![c.name.clone()])),
            }
        }
        cx.spawn_in(window, async move |this, cx| {
            let result = cx
                .background_spawn(async move {
                    for (engine, names) in by_engine {
                        let output = Command::new(engine.bin()).arg(verb).args(&names).output()?;
                        if !output.status.success() {
                            let message =
                                String::from_utf8_lossy(&output.stderr).trim().to_string();
                            anyhow::bail!("{} {verb}: {}", engine.bin(), first_line(&message));
                        }
                    }
                    anyhow::Ok(())
                })
                .await;
            _ = this.update_in(cx, |this, window, cx| {
                this.busy.retain(|n| !names.contains(n));
                if let Err(err) = result {
                    window.push_notification(err.to_string(), cx);
                }
                this.loading = false;
                this.refresh(cx);
            });
        })
        .detach();
    }

    fn logs(&self, c: &Container, cx: &mut Context<Self>) {
        cx.emit(ContainersEvent::Terminal {
            name: format!("Logs: {}", c.label()),
            command: format!("{} logs -f --tail 500 {}", c.engine.bin(), c.name),
        });
    }

    fn shell(&self, c: &Container, cx: &mut Context<Self>) {
        cx.emit(ContainersEvent::Terminal {
            name: format!("Shell: {}", c.label()),
            command: format!(
                "{} exec -it {} sh -c 'if command -v bash >/dev/null; then exec bash; else exec sh; fi'",
                c.engine.bin(),
                c.name
            ),
        });
    }

    fn render_group(&self, g: usize, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let group = &self.groups[g];
        let running = group.containers.iter().filter(|c| c.running()).count();
        let (all, stopped): (Vec<Container>, Vec<Container>) = (
            group.containers.clone(),
            group
                .containers
                .iter()
                .filter(|c| !c.running())
                .cloned()
                .collect(),
        );
        let some_running = running > 0;
        let (title, folded) = (group.title.clone(), self.folded.contains(&group.title));
        h_flex()
            .id(("container-group", g))
            .h(px(ROW))
            .w_full()
            .overflow_hidden()
            .px_2()
            .gap_1()
            .cursor_pointer()
            .on_click(cx.listener(move |this, _, _, cx| {
                if !this.folded.remove(&title) {
                    this.folded.insert(title.clone());
                }
                cx.notify();
            }))
            .bg(theme.muted)
            .border_t_1()
            .border_color(theme.border)
            .child(
                Icon::new(if folded {
                    IconName::ChevronRight
                } else {
                    IconName::ChevronDown
                })
                .size_3p5()
                .text_color(theme.muted_foreground),
            )
            .child(
                div()
                    .min_w_0()
                    .text_sm()
                    .font_weight(FontWeight::SEMIBOLD)
                    .truncate()
                    .child(group.title.clone()),
            )
            .when(group.this_project, |this| {
                this.child(
                    div()
                        .flex_none()
                        .text_xs()
                        .text_color(theme.blue)
                        .child("this project"),
                )
            })
            .child(div().flex_1())
            .child(
                div()
                    .flex_none()
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child(format!("{running}/{}", group.containers.len())),
            )
            .child(
                Button::new(("group-start", g))
                    .icon(IconName::Play)
                    .ghost()
                    .xsmall()
                    .tooltip("Start all")
                    .disabled(stopped.is_empty())
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.run("start", stopped.clone(), window, cx)
                    })),
            )
            .child(
                Button::new(("group-stop", g))
                    .icon(IconName::Square)
                    .ghost()
                    .xsmall()
                    .tooltip("Stop all")
                    .disabled(!some_running)
                    .on_click(cx.listener(move |this, _, window, cx| {
                        let running = all.iter().filter(|c| c.running()).cloned().collect();
                        this.run("stop", running, window, cx)
                    })),
            )
            .into_any_element()
    }

    fn render_container(&self, g: usize, c: usize, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let container = self.groups[g].containers[c].clone();
        let busy = self.busy.contains(&container.name);
        let dot = match container.state.as_str() {
            "running" => theme.green,
            "paused" | "restarting" => theme.yellow,
            "dead" => theme.red,
            _ => theme.muted_foreground,
        };
        let both = self.engines.len() > 1;
        let detail = [
            Some(container.status.clone()),
            (!container.ports.is_empty()).then(|| container.ports.clone()),
            both.then(|| container.engine.bin().to_string()),
        ]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(" · ");
        let id = (g * 10_000 + c) as u64;
        let (start, logs, shell, restart) = (
            container.clone(),
            container.clone(),
            container.clone(),
            container.clone(),
        );
        let running = container.running();
        h_flex()
            .id(SharedString::from(format!("container-{}", container.name)))
            .h(px(ROW))
            .w_full()
            .overflow_hidden()
            .pl(px(22.))
            .pr_2()
            .gap_2()
            .hover(|s| s.bg(theme.list_hover))
            .tooltip({
                let text = format!("{}\n{}", container.name, container.image);
                move |window, cx| {
                    gpui_kit::component::tooltip::Tooltip::new(text.clone()).build(window, cx)
                }
            })
            .child(div().flex_none().size_2().rounded_full().bg(dot))
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            .text_sm()
                            .truncate()
                            .child(container.label().to_string()),
                    )
                    .child(
                        div()
                            .text_xs()
                            .truncate()
                            .text_color(theme.muted_foreground)
                            .child(format!("{} · {detail}", short_image(&container.image))),
                    ),
            )
            .child(
                h_flex()
                    .flex_none()
                    .gap_0p5()
                    .child(
                        Button::new(("container-power", id))
                            .icon(if running {
                                IconName::Square
                            } else {
                                IconName::Play
                            })
                            .ghost()
                            .xsmall()
                            .loading(busy)
                            .tooltip(if running { "Stop" } else { "Start" })
                            .on_click(cx.listener(move |this, _, window, cx| {
                                let verb = if start.running() { "stop" } else { "start" };
                                this.run(verb, vec![start.clone()], window, cx)
                            })),
                    )
                    .child(
                        Button::new(("container-restart", id))
                            .icon(IconName::RefreshCw)
                            .ghost()
                            .xsmall()
                            .tooltip("Restart")
                            .disabled(busy || !running)
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.run("restart", vec![restart.clone()], window, cx)
                            })),
                    )
                    .child(
                        Button::new(("container-logs", id))
                            .icon(IconName::ScrollText)
                            .ghost()
                            .xsmall()
                            .tooltip("Logs")
                            .on_click(cx.listener(move |this, _, _, cx| this.logs(&logs, cx))),
                    )
                    .child(
                        Button::new(("container-shell", id))
                            .icon(IconName::SquareTerminal)
                            .ghost()
                            .xsmall()
                            .tooltip("Shell")
                            .disabled(!running)
                            .on_click(cx.listener(move |this, _, _, cx| this.shell(&shell, cx))),
                    ),
            )
            .into_any_element()
    }
}

/// Every row's height: the list draws rows of one height.
const ROW: f32 = 40.;

/// `ddev/ddev-dbserver-mysql-8.0:v1.25.6-foreo-built` → `ddev-dbserver-mysql-8.0:v1.25.6-foreo-built`.
fn short_image(image: &str) -> &str {
    let image = image.rsplit('/').next().unwrap_or(image);
    if image.starts_with("sha256:") {
        &image[..19.min(image.len())]
    } else {
        image
    }
}

impl Render for ContainersPanel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.last_render = Instant::now();
        if !self.loaded && !self.loading {
            self.refresh(cx);
        }
        let theme = cx.theme().clone();
        let rows = std::rc::Rc::new(self.rows());
        let total: usize = self.groups.iter().map(|g| g.containers.len()).sum();
        let running: usize = self
            .groups
            .iter()
            .flat_map(|g| &g.containers)
            .filter(|c| c.running())
            .count();
        let status = if self.engines.is_empty() && self.loaded {
            "Neither Docker nor Podman is installed.".to_string()
        } else if !self.loaded {
            "Reading containers…".to_string()
        } else if total == 0 && self.errors.is_empty() {
            "No containers.".to_string()
        } else {
            let engines = self
                .engines
                .iter()
                .map(|e| e.bin())
                .collect::<Vec<_>>()
                .join(" and ");
            format!("{running} of {total} running · {engines}")
        };
        let count = rows.len();
        v_flex()
            .size_full()
            .track_focus(&self.focus_handle)
            .child(
                h_flex()
                    .px_3()
                    .py_1()
                    .gap_2()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child(status),
                    )
                    .child(
                        Button::new("containers-stopped")
                            .icon(IconName::Eye)
                            .ghost()
                            .xsmall()
                            .selected(self.show_stopped)
                            .tooltip(if self.show_stopped {
                                "Hide stopped containers"
                            } else {
                                "Show stopped containers"
                            })
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.show_stopped = !this.show_stopped;
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("containers-refresh")
                            .icon(IconName::RefreshCw)
                            .ghost()
                            .xsmall()
                            .tooltip("Refresh")
                            .loading(self.loading)
                            .on_click(cx.listener(|this, _, _, cx| this.refresh(cx))),
                    ),
            )
            .children(self.errors.iter().map(|err| {
                div()
                    .px_3()
                    .pb_1()
                    .text_xs()
                    .text_color(theme.danger)
                    .child(err.clone())
            }))
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .child(
                        uniform_list(
                            "containers",
                            count,
                            cx.processor(move |this, range: std::ops::Range<usize>, _, cx| {
                                range
                                    .map(|ix| match rows[ix] {
                                        Row::Group(g) => this.render_group(g, cx),
                                        Row::Container(g, c) => this.render_container(g, c, cx),
                                    })
                                    .collect()
                            }),
                        )
                        .track_scroll(&self.scroll)
                        .size_full(),
                    )
                    .vertical_scrollbar(&self.scroll),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::{Engine, group, parse_docker, parse_podman};
    use std::path::Path;

    #[test]
    fn docker_lines_and_podman_json_become_containers() {
        let line = "0123456789abcdef\tshop-db-1\tpostgres:18\trunning\tUp 2 hours\t0.0.0.0:5432->5432/tcp\tshop\tdb\t/home/u/shop\n\
                    fedcba9876543210\tlonely\tredis\texited\tExited (0) 3 days ago\t\t\t\t\n";
        let docker = parse_docker(line);
        assert_eq!(docker.len(), 2);
        assert_eq!(
            (
                docker[0].id.as_str(),
                docker[0].label(),
                docker[0].running()
            ),
            ("0123456789ab", "db", true)
        );
        assert_eq!(
            (docker[1].project.as_deref(), docker[1].label()),
            (None, "lonely")
        );
        let json = r#"[{"Id":"abcdef1234567890","Names":["web-app-1"],"Image":"docker.io/library/nginx:1","State":"running","Status":"Up 5 minutes",
            "Ports":[{"host_ip":"","container_port":80,"host_port":8080,"range":1,"protocol":"tcp"}],
            "Labels":{"io.podman.compose.project":"web","com.docker.compose.service":"app"}}]"#;
        let podman = parse_podman(json);
        assert_eq!(podman[0].engine, Engine::Podman);
        assert_eq!(
            (
                podman[0].project.as_deref(),
                podman[0].label(),
                podman[0].ports.as_str()
            ),
            (Some("web"), "app", "8080->80/tcp")
        );
    }

    #[test]
    fn this_projects_containers_come_first() {
        let lines = "1\tother-db-1\tmysql\trunning\tUp\t\tother\tdb\t/home/u/other\n\
                     2\tddev-shop-db\tddev-db\trunning\tUp\t\tddev-shop\tdb\t/home/u/shop/.ddev\n\
                     3\tloose\tredis\texited\tExited\t\t\t\t\n";
        let groups = group(parse_docker(lines), Path::new("/home/u/shop"));
        let titles: Vec<(&str, bool)> = groups
            .iter()
            .map(|g| (g.title.as_str(), g.this_project))
            .collect();
        assert_eq!(
            titles,
            [
                ("ddev-shop", true),
                ("other", false),
                ("Other containers", false)
            ]
        );
    }
}
