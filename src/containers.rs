//! The Containers tool window: Docker and Podman containers, grouped by
//! their Compose project (DDEV's too): this project's, or every project's.
//! Start, stop and restart them; logs and a shell open in terminal tabs; the
//! pages they serve open in the browser, by their site name (DDEV, Traefik,
//! nginx-proxy) or the port published on this machine. The list refreshes
//! every few seconds while the window shows.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Mutex, OnceLock};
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
    /// The pages it serves, while it runs.
    pub links: Vec<Link>,
}

/// A page a container serves: its site name through a router, or a port
/// published on this machine.
#[derive(Clone, Debug, PartialEq)]
pub struct Link {
    pub url: String,
    /// "shop.ddev.site", ":8026", "localhost:8080".
    pub label: String,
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
    let mut containers = match engine {
        Engine::Docker => parse_docker(&text),
        Engine::Podman => parse_podman(&text),
    };
    add_links(engine, &mut containers);
    Ok(containers)
}

/// Ports whose protocol is not the web's: no page to open.
const NOT_WEB: &[u16] = &[
    21, 22, 25, 465, 587, 1025, 1433, 1521, 2181, 3306, 4369, 5432, 5671, 5672, 6379, 9042, 9092,
    11211, 25672, 27017, 33060,
];

/// The ports published on this machine, from `docker ps`'s list
/// ("0.0.0.0:8080->80/tcp, [::]:8080->80/tcp, 9000/tcp"): (here, inside).
/// Ranges and UDP are left out.
fn published(ports: &str) -> Vec<(u16, u16)> {
    let mut found: Vec<(u16, u16)> = Vec::new();
    for item in ports.split(',').map(str::trim) {
        let Some((here, inside)) = item.split_once("->") else {
            continue;
        };
        let (inside, protocol) = inside.split_once('/').unwrap_or((inside, "tcp"));
        let here = here.rsplit(':').next().unwrap_or(here);
        if protocol != "tcp" {
            continue;
        }
        let (Ok(here), Ok(inside)) = (here.parse::<u16>(), inside.parse::<u16>()) else {
            continue;
        };
        if !found.contains(&(here, inside)) {
            found.push((here, inside));
        }
    }
    found
}

/// The published ports that serve pages, on localhost.
fn port_links(ports: &str) -> Vec<Link> {
    published(ports)
        .into_iter()
        .filter(|(_, inside)| !NOT_WEB.contains(inside))
        .map(|(here, inside)| {
            let scheme = if matches!(inside, 443 | 8443) {
                "https"
            } else {
                "http"
            };
            Link {
                url: format!("{scheme}://localhost:{here}"),
                label: format!("localhost:{here}"),
            }
        })
        .collect()
}

/// The site names a router serves the container under, from its
/// environment and labels: DDEV's and nginx-proxy's `VIRTUAL_HOST` (with
/// DDEV's `HTTP_EXPOSE` and `HTTPS_EXPOSE`, "router port:container port"),
/// Traefik's `Host(…)` rules.
fn routed_links(env: &[&str], labels: &serde_json::Map<String, Value>) -> Vec<Link> {
    let var = |name: &str| {
        env.iter()
            .find_map(|e| e.strip_prefix(name)?.strip_prefix('='))
            .map(str::trim)
            .filter(|v| !v.is_empty())
    };
    let mut urls: Vec<(String, String, u16)> = Vec::new();
    if let Some(host) =
        var("VIRTUAL_HOST").and_then(|v| v.split(',').map(str::trim).find(|h| !h.is_empty()))
    {
        // By container port: HTTPS wins over HTTP for the same one.
        let mut by_port: Vec<(String, (&str, u16))> = Vec::new();
        for (scheme, name) in [("http", "HTTP_EXPOSE"), ("https", "HTTPS_EXPOSE")] {
            for pair in var(name).unwrap_or_default().split(',') {
                let Some((router, inside)) = pair.trim().split_once(':') else {
                    continue;
                };
                let Ok(router) = router.parse::<u16>() else {
                    continue;
                };
                match by_port.iter_mut().find(|(port, _)| port == inside) {
                    Some((_, entry)) => *entry = (scheme, router),
                    None => by_port.push((inside.to_string(), (scheme, router))),
                }
            }
        }
        if by_port.is_empty() {
            urls.push(("http".into(), host.to_string(), 80));
        }
        for (_, (scheme, port)) in by_port {
            urls.push((scheme.into(), host.to_string(), port));
        }
    }
    for (key, value) in labels {
        let Some(router) = key
            .strip_prefix("traefik.http.routers.")
            .and_then(|k| k.strip_suffix(".rule"))
        else {
            continue;
        };
        let label = |name: &str| {
            labels
                .get(&format!("traefik.http.routers.{router}.{name}"))
                .and_then(Value::as_str)
                .unwrap_or_default()
        };
        let secure = label("tls") == "true"
            || !label("tls.certresolver").is_empty()
            || label("entrypoints").contains("websecure")
            || label("entrypoints").contains("https");
        let scheme = if secure { "https" } else { "http" };
        let port = if secure { 443 } else { 80 };
        let rule = value.as_str().unwrap_or_default();
        for part in rule.split("Host(").skip(1) {
            let inside = part.split(')').next().unwrap_or_default();
            for host in inside.split(',') {
                let host = host
                    .trim()
                    .trim_matches(|c| c == '`' || c == '"' || c == '\'');
                if !host.is_empty() && !host.contains('{') {
                    urls.push((scheme.into(), host.to_string(), port));
                }
            }
        }
    }
    let mut links: Vec<Link> = Vec::new();
    for (scheme, host, port) in urls {
        let default = matches!((scheme.as_str(), port), ("https", 443) | ("http", 80));
        let url = if default {
            format!("{scheme}://{host}")
        } else {
            format!("{scheme}://{host}:{port}")
        };
        if links.iter().any(|l| l.url == url) {
            continue;
        }
        let label = if default {
            host
        } else {
            format!("{host}:{port}")
        };
        links.push(Link { url, label });
    }
    links
}

/// The site names of containers, by id: what `inspect` gives does not change
/// while the container lives.
fn routes() -> &'static Mutex<HashMap<String, Vec<Link>>> {
    static ROUTES: OnceLock<Mutex<HashMap<String, Vec<Link>>>> = OnceLock::new();
    ROUTES.get_or_init(Default::default)
}

/// The running containers' pages: their site names, else their published
/// ports.
fn add_links(engine: Engine, containers: &mut [Container]) {
    let unknown: Vec<String> = {
        let routes = routes().lock().unwrap();
        containers
            .iter()
            .filter(|c| c.running() && !routes.contains_key(&c.id))
            .map(|c| c.id.clone())
            .collect()
    };
    if !unknown.is_empty()
        && let Ok(output) = Command::new(engine.bin())
            .arg("inspect")
            .args(&unknown)
            .output()
        && let Ok(Value::Array(items)) = serde_json::from_slice::<Value>(&output.stdout)
    {
        let mut routes = routes().lock().unwrap();
        for item in &items {
            let id: String = item["Id"]
                .as_str()
                .unwrap_or_default()
                .chars()
                .take(12)
                .collect();
            let env: Vec<&str> = item["Config"]["Env"]
                .as_array()
                .map(|env| env.iter().filter_map(Value::as_str).collect())
                .unwrap_or_default();
            let empty = serde_json::Map::new();
            let labels = item["Config"]["Labels"].as_object().unwrap_or(&empty);
            routes.insert(id, routed_links(&env, labels));
        }
        // Not inspected (gone meanwhile): asked again next time.
    }
    let routes = routes().lock().unwrap();
    for container in containers.iter_mut().filter(|c| c.running()) {
        container.links = match routes.get(&container.id) {
            Some(links) if !links.is_empty() => links.clone(),
            _ => port_links(&container.ports),
        };
    }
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
                links: Vec::new(),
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
                links: Vec::new(),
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
    /// Every project's containers, not only this project's.
    show_all: bool,
    /// Groups folded, by title.
    folded: std::collections::HashSet<String>,
    last_render: Instant,
    focus_handle: FocusHandle,
    scroll: ScrollHandle,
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
            show_all: false,
            folded: Default::default(),
            last_render: Instant::now() - Duration::from_secs(60),
            focus_handle: cx.focus_handle(),
            scroll: ScrollHandle::new(),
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

    /// The groups listed: this project's, or every one.
    fn in_scope(&self) -> impl Iterator<Item = (usize, &Group)> {
        self.groups
            .iter()
            .enumerate()
            .filter(|(_, g)| self.show_all || g.this_project)
    }

    fn rows(&self) -> Vec<Row> {
        let mut rows = Vec::new();
        for (g, group) in self.in_scope() {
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
            .when(group.this_project && self.show_all, |this| {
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
        // The ports it publishes when they are not pages to open.
        let ports = if container.links.is_empty() {
            published(&container.ports)
                .iter()
                .map(|(here, inside)| format!("localhost:{here} → {inside}"))
                .collect::<Vec<_>>()
                .join(", ")
        } else {
            String::new()
        };
        let detail = [
            Some(container.status.clone()),
            (!ports.is_empty()).then_some(ports),
            both.then(|| container.engine.bin().to_string()),
        ]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(" · ");
        let links = container.links.iter().enumerate().map(|(ix, link)| {
            let url = link.url.clone();
            h_flex()
                .id(SharedString::from(format!(
                    "container-link-{}-{ix}",
                    container.name
                )))
                .flex_none()
                .gap_1()
                .text_xs()
                .text_color(theme.link)
                .cursor_pointer()
                .hover(|s| s.underline())
                .child(Icon::new(IconName::ExternalLink).xsmall())
                .tooltip({
                    let tip = format!("Open {}", link.url);
                    move |window, cx| {
                        gpui_kit::component::tooltip::Tooltip::new(tip.clone()).build(window, cx)
                    }
                })
                .on_click(move |_, _, cx| {
                    cx.stop_propagation();
                    cx.open_url(&url)
                })
                .child(link.label.clone())
        });
        let id = (g * 10_000 + c) as u64;
        let (start, logs, shell, restart) = (
            container.clone(),
            container.clone(),
            container.clone(),
            container.clone(),
        );
        let running = container.running();
        let has_links = !container.links.is_empty();
        let row = h_flex()
            .id(SharedString::from(format!(
                "container-row-{}",
                container.name
            )))
            .h(px(ROW))
            .w_full()
            .overflow_hidden()
            .pl(px(22.))
            .pr_2()
            .gap_2()
            .tooltip({
                let text = format!(
                    "{}\n{}\n{}",
                    container.name, container.image, container.ports
                );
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
                            .min_w_0()
                            .text_xs()
                            .truncate()
                            .text_color(theme.muted_foreground)
                            .child(if has_links {
                                detail
                            } else {
                                format!("{} · {detail}", short_image(&container.image))
                            }),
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
            );
        // The links on a line of their own, as wide as the row, under the
        // name (past the dot), wrapping when they don't fit.
        v_flex()
            .id(SharedString::from(format!("container-{}", container.name)))
            .w_full()
            .hover(|s| s.bg(theme.list_hover))
            .child(row)
            .when(has_links, |this| {
                this.child(
                    h_flex()
                        .flex_wrap()
                        .gap_x_3()
                        .gap_y_1()
                        .pl(px(38.))
                        .pr_2()
                        .pb_2()
                        .children(links),
                )
            })
            .into_any_element()
    }
}

/// A group's and a container's row height; a container's links add a line
/// under it.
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
        let list: Vec<AnyElement> = self
            .rows()
            .into_iter()
            .map(|row| match row {
                Row::Group(g) => self.render_group(g, cx),
                Row::Container(g, c) => self.render_container(g, c, cx),
            })
            .collect();
        let total: usize = self.in_scope().map(|(_, g)| g.containers.len()).sum();
        let running: usize = self
            .in_scope()
            .flat_map(|(_, g)| &g.containers)
            .filter(|c| c.running())
            .count();
        let elsewhere: usize = self
            .groups
            .iter()
            .filter(|g| !g.this_project)
            .map(|g| g.containers.len())
            .sum();
        let status = if self.engines.is_empty() && self.loaded {
            "Neither Docker nor Podman is installed.".to_string()
        } else if !self.loaded {
            "Reading containers…".to_string()
        } else if total == 0 && self.errors.is_empty() {
            if self.show_all {
                "No containers.".to_string()
            } else {
                "No containers of this project.".to_string()
            }
        } else {
            let engines = self
                .engines
                .iter()
                .map(|e| e.bin())
                .collect::<Vec<_>>()
                .join(" and ");
            format!("{running} of {total} running · {engines}")
        };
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
                        Button::new("containers-scope")
                            .icon(IconName::Globe)
                            .ghost()
                            .small()
                            .selected(self.show_all)
                            .tooltip(if self.show_all {
                                "Show this project's containers only"
                            } else {
                                "Show every project's containers"
                            })
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.show_all = !this.show_all;
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("containers-stopped")
                            .icon(IconName::Eye)
                            .ghost()
                            .small()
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
                            .small()
                            .tooltip("Refresh")
                            .loading(self.loading)
                            .on_click(cx.listener(|this, _, _, cx| this.refresh(cx))),
                    ),
            )
            .when(
                self.loaded && !self.show_all && total == 0 && elsewhere > 0,
                |this| {
                    this.child(
                        h_flex().px_3().py_1().child(
                            Button::new("containers-show-all")
                                .label(format!("Show all containers ({elsewhere})"))
                                .outline()
                                .xsmall()
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.show_all = true;
                                    cx.notify();
                                })),
                        ),
                    )
                },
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
                    // Not a uniform list: a row with links is taller. Few
                    // enough rows to draw them all.
                    .child(
                        div()
                            .id("containers")
                            .size_full()
                            .overflow_y_scroll()
                            .track_scroll(&self.scroll)
                            .child(v_flex().w_full().children(list)),
                    )
                    .vertical_scrollbar(&self.scroll),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::{
        Engine, Link, group, parse_docker, parse_podman, port_links, published, routed_links,
    };
    use std::path::Path;

    #[test]
    fn published_ports_become_links_unless_not_web() {
        let ports = "0.0.0.0:8080->80/tcp, [::]:8080->80/tcp, 127.0.0.1:24325->3306/tcp, \
                     8086/tcp, 0.0.0.0:8025-8026->8025-8026/tcp, 127.0.0.1:21481->443/tcp, 0.0.0.0:53->53/udp";
        assert_eq!(published(ports), [(8080, 80), (24325, 3306), (21481, 443)]);
        let urls: Vec<String> = port_links(ports).into_iter().map(|l| l.url).collect();
        assert_eq!(urls, ["http://localhost:8080", "https://localhost:21481"]);
        // Podman's, as parse_podman writes them.
        assert_eq!(published("8080->80/tcp"), [(8080, 80)]);
    }

    #[test]
    fn ddev_and_traefik_name_their_sites() {
        let empty = serde_json::Map::new();
        // DDEV's web container: the site, and Mailpit on 8026.
        let web = [
            "VIRTUAL_HOST=shop.ddev.site,other.ddev.site",
            "HTTP_EXPOSE=80:80,8025:8025",
            "HTTPS_EXPOSE=443:80,8026:8025",
        ];
        assert_eq!(
            routed_links(&web, &empty),
            [
                Link {
                    url: "https://shop.ddev.site".into(),
                    label: "shop.ddev.site".into()
                },
                Link {
                    url: "https://shop.ddev.site:8026".into(),
                    label: "shop.ddev.site:8026".into()
                },
            ]
        );
        // Solr: HTTP only, on its own port.
        let solr = ["VIRTUAL_HOST=shop.ddev.site", "HTTP_EXPOSE=8983:8983"];
        assert_eq!(
            routed_links(&solr, &empty)[0].url,
            "http://shop.ddev.site:8983"
        );
        // nginx-proxy: the host alone.
        assert_eq!(
            routed_links(&["VIRTUAL_HOST=app.localhost"], &empty)[0].url,
            "http://app.localhost"
        );
        // Nothing to go by.
        assert!(routed_links(&["PATH=/usr/bin"], &empty).is_empty());
        let labels: serde_json::Map<String, serde_json::Value> = serde_json::from_str(
            r#"{"traefik.http.routers.app.rule":"Host(`app.test`) || Host(`www.app.test`)",
                "traefik.http.routers.app.tls":"true",
                "traefik.http.routers.api.rule":"Host(`api.test`) && PathPrefix(`/v1`)"}"#,
        )
        .unwrap();
        let mut urls: Vec<String> = routed_links(&[], &labels)
            .into_iter()
            .map(|l| l.url)
            .collect();
        urls.sort();
        assert_eq!(
            urls,
            [
                "http://api.test",
                "https://app.test",
                "https://www.app.test"
            ]
        );
    }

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
