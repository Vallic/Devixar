//! The memory Devixar and the programs it started use, for the status bar:
//! its own, and each language server, terminal tab and other program with
//! whatever those started in turn. One reading serves every window.

use std::collections::{HashMap, HashSet};
use std::time::Duration;

use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::popover::Popover;
use gpui_kit::component::{ActiveTheme as _, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, System};

use crate::settings::Settings;

/// Between readings while one of Devixar's windows is in front.
const ACTIVE: Duration = Duration::from_secs(5);
/// While none is: nobody is looking.
const IDLE: Duration = Duration::from_secs(30);
/// Every this many readings in a row, the whole process list is read, which
/// finds the programs started since; the others only read again the
/// processes known to be Devixar's. Listing a thousand processes takes tens
/// of milliseconds, which is too much to spend every few seconds.
const FULL_EVERY: u32 = 4;
/// While the indicator is turned off: only the setting is looked at.
const OFF: Duration = Duration::from_secs(2);
/// How long after the last thing that freed much memory it is handed back to
/// the system: ten tabs closed in a row are one hand-back, not ten.
const HAND_BACK_AFTER: Duration = Duration::from_secs(2);

const MB: u64 = 1024 * 1024;

/// A program Devixar started, with everything it started in turn.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Program {
    pub pid: u32,
    /// The process's name, such as "node" for a server written in JavaScript.
    pub name: String,
    pub bytes: u64,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Usage {
    /// Devixar's own process.
    pub app: u64,
    /// Largest first.
    pub programs: Vec<Program>,
}

impl Usage {
    pub fn total(&self) -> u64 {
        self.app + self.programs.iter().map(|p| p.bytes).sum::<u64>()
    }

    /// To whole megabytes, so a reading that would show the same is the same.
    fn rounded(mut self) -> Self {
        self.app = self.app / MB * MB;
        for program in &mut self.programs {
            program.bytes = program.bytes / MB * MB;
        }
        self
    }
}

/// One process, as the system lists it.
struct Process {
    pid: u32,
    parent: Option<u32>,
    bytes: u64,
    name: String,
}

/// What `root` uses and, per program it started, that program's whole tree;
/// and every process that was counted.
fn usage(root: u32, processes: &[Process]) -> (Usage, Vec<u32>) {
    let mut children: HashMap<u32, Vec<&Process>> = HashMap::new();
    for process in processes {
        if let Some(parent) = process.parent
            && parent != process.pid
        {
            children.entry(parent).or_default().push(process);
        }
    }
    let app = processes
        .iter()
        .find(|p| p.pid == root)
        .map_or(0, |p| p.bytes);
    // A process id can be reused while the list is read: count each once.
    let mut seen = HashSet::from([root]);
    let mut programs = Vec::new();
    for child in children.get(&root).into_iter().flatten() {
        if !seen.insert(child.pid) {
            continue;
        }
        let mut bytes = child.bytes;
        let mut pending = vec![child.pid];
        while let Some(pid) = pending.pop() {
            for process in children.get(&pid).into_iter().flatten() {
                if seen.insert(process.pid) {
                    bytes += process.bytes;
                    pending.push(process.pid);
                }
            }
        }
        programs.push(Program {
            pid: child.pid,
            name: child.name.clone(),
            bytes,
        });
    }
    programs.sort_by(|a, b| b.bytes.cmp(&a.bytes).then(a.pid.cmp(&b.pid)));
    (Usage { app, programs }, seen.into_iter().collect())
}

/// Reads the system's process list, which it keeps between readings.
struct Sampler {
    system: System,
    /// Devixar's process and those of the programs it started, as of the
    /// last reading.
    family: Vec<Pid>,
}

impl Sampler {
    fn new() -> Option<Self> {
        match System::new() {
            Ok(system) => Some(Self {
                system,
                family: Vec::new(),
            }),
            Err(err) => {
                log::warn!("memory: the process list is not available: {err}");
                None
            }
        }
    }

    /// `full`: read the whole process list, which finds the programs started
    /// since the last time; else only read Devixar's known processes again.
    fn sample(&mut self, full: bool) -> Usage {
        let which = if full || self.family.is_empty() {
            ProcessesToUpdate::All
        } else {
            ProcessesToUpdate::Some(&self.family)
        };
        self.system.refresh_processes_specifics(
            which,
            true,
            // Threads share their process's memory: without them, nothing
            // is counted twice and there is less to read.
            ProcessRefreshKind::nothing().with_memory().without_tasks(),
        );
        let processes: Vec<Process> = self
            .system
            .processes()
            .values()
            .filter(|p| p.thread_kind().is_none())
            .map(|p| Process {
                pid: p.pid().as_u32(),
                parent: p.parent().map(|pid| pid.as_u32()),
                bytes: p.memory(),
                name: p.name().to_string_lossy().into_owned(),
            })
            .collect();
        let root = std::process::id();
        let (usage, family) = usage(root, &processes);
        self.family = family.into_iter().map(Pid::from_u32).collect();
        usage
    }
}

/// The latest reading; `None` while the indicator is off or before the
/// first one.
#[derive(Default)]
pub struct Monitor {
    usage: Option<Usage>,
    /// What each window's programs are, as of the reading. The popup must
    /// not ask the windows itself: see [`crate::app_root::workspaces`].
    known: Vec<Known>,
}

impl Global for Monitor {}

impl Monitor {
    pub fn usage(cx: &App) -> Option<&Usage> {
        cx.try_global::<Monitor>()?.usage.as_ref()
    }
}

/// The hand-back that is waiting to run; a newer one replaces it.
struct HandBack {
    _waiting: Task<()>,
}

impl Global for HandBack {}

/// Hands the memory Devixar has freed back to the system, in a moment.
///
/// For after something large was closed (a tab, a terminal, a project), and
/// for when Devixar goes to the background. On Linux, glibc keeps what a
/// program frees for the program's next allocations and gives the system
/// back only what is free at the very end of its heap, so what a closed file
/// took stays counted as Devixar's. Opening and closing one 4,000-line file
/// forty times left 321 MB in use where 154 MB were needed.
///
/// It runs off the main thread and takes the allocator's locks in turns, a
/// few milliseconds each; nothing is copied or moved. Other systems'
/// allocators give memory back on their own, and there this does nothing.
pub fn hand_back_soon(cx: &mut App) {
    if !cfg!(all(target_os = "linux", target_env = "gnu")) {
        return;
    }
    let task = cx.spawn(async move |cx| {
        cx.background_executor().timer(HAND_BACK_AFTER).await;
        cx.background_spawn(async {
            let started = std::time::Instant::now();
            hand_back();
            log::debug!("handed freed memory back in {:?}", started.elapsed());
        })
        .await;
    });
    cx.set_global(HandBack { _waiting: task });
}

#[cfg(all(target_os = "linux", target_env = "gnu"))]
fn hand_back() {
    // SAFETY: `malloc_trim` may be called at any time from any thread; it
    // takes the allocator's own locks and touches only memory that is free.
    unsafe { libc::malloc_trim(0) };
}

#[cfg(not(all(target_os = "linux", target_env = "gnu")))]
fn hand_back() {}

/// Starts the readings, which run for as long as Devixar does.
pub fn init(cx: &mut App) {
    cx.set_global(Monitor::default());
    cx.spawn(async move |cx| {
        let mut sampler = None;
        let mut readings = 0u32;
        loop {
            let (enabled, in_front) = cx.update(|cx| {
                (
                    Settings::global(cx).memory_indicator,
                    cx.active_window().is_some(),
                )
            });
            let mut usage = None;
            if enabled && let Some(mut reader) = sampler.take().or_else(Sampler::new) {
                // Readings half a minute apart are few enough to be full.
                let full = !in_front || readings.is_multiple_of(FULL_EVERY);
                readings = readings.wrapping_add(1);
                let (reader, reading) = cx
                    .background_spawn(async move {
                        let reading = reader.sample(full);
                        (reader, reading)
                    })
                    .await;
                sampler = Some(reader);
                usage = Some(reading.rounded());
            }
            cx.update(|cx| {
                let known: Vec<Known> = if usage.is_some() {
                    crate::app_root::workspaces(cx)
                        .iter()
                        .map(|workspace| workspace.read(cx).known_programs(cx))
                        .collect()
                } else {
                    Vec::new()
                };
                let monitor = cx.global::<Monitor>();
                if monitor.usage != usage || monitor.known != known {
                    *cx.global_mut::<Monitor>() = Monitor { usage, known };
                    cx.refresh_windows();
                }
            });
            let wait = match (enabled, in_front) {
                (false, _) => OFF,
                (true, true) => ACTIVE,
                (true, false) => IDLE,
            };
            cx.background_executor().timer(wait).await;
        }
    })
    .detach();
}

/// "850 MB", "1.4 GB".
pub fn size(bytes: u64) -> String {
    if bytes >= 1024 * MB {
        format!("{:.1} GB", bytes as f64 / (1024 * MB) as f64)
    } else {
        format!("{} MB", bytes / MB)
    }
}

/// What a program Devixar started is, as a window knows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Role {
    /// A language server, by its command.
    Server(String),
    /// A terminal tab, by its title: the shell and what runs in it.
    Terminal(String),
}

/// A window's programs: its project's name, and each process with its role.
#[derive(Clone, Debug, PartialEq)]
pub struct Known {
    pub project: String,
    pub programs: Vec<(u32, Role)>,
}

struct Line {
    label: String,
    bytes: u64,
}

/// The reading in groups: language servers, terminals, the rest.
struct Breakdown {
    servers: Vec<Line>,
    terminals: Vec<Line>,
    /// Anything else Devixar runs: a debugger, a database client, git.
    other: Vec<Line>,
}

fn breakdown(usage: &Usage, known: &[Known]) -> Breakdown {
    // Projects are named only when there is more than one to tell apart.
    let several = known.len() > 1;
    let mut roles: HashMap<u32, (Role, &str)> = HashMap::new();
    for window in known {
        for (pid, role) in &window.programs {
            roles.insert(*pid, (role.clone(), window.project.as_str()));
        }
    }
    let mut out = Breakdown {
        servers: Vec::new(),
        terminals: Vec::new(),
        other: Vec::new(),
    };
    for program in &usage.programs {
        let named = |name: &str, project: &str| {
            if several {
                format!("{name} · {project}")
            } else {
                name.to_string()
            }
        };
        let (group, label) = match roles.get(&program.pid) {
            Some((Role::Server(name), project)) => (&mut out.servers, named(name, project)),
            Some((Role::Terminal(name), project)) => (&mut out.terminals, named(name, project)),
            None => (&mut out.other, program.name.clone()),
        };
        group.push(Line {
            label,
            bytes: program.bytes,
        });
    }
    out
}

/// The status bar's memory indicator: the total, and on a click what it is
/// made of. `None` while it is turned off or there is no reading yet.
pub fn indicator(cx: &App) -> Option<impl IntoElement + use<>> {
    let total = Monitor::usage(cx)?.total();
    Some(
        Popover::new("status-memory")
            .anchor(Anchor::BottomRight)
            .trigger(
                Button::new("status-memory-button")
                    .ghost()
                    .xsmall()
                    .icon(IconName::MemoryStick)
                    .label(size(total))
                    .text_color(cx.theme().muted_foreground)
                    .tooltip("Memory in use by Devixar and the programs it started"),
            )
            .content(|_, _, cx| render_breakdown(cx)),
    )
}

fn render_breakdown(cx: &mut App) -> AnyElement {
    let Some(usage) = Monitor::usage(cx).cloned() else {
        return div().child("Memory is not being read.").into_any_element();
    };
    let groups = breakdown(&usage, &cx.global::<Monitor>().known);
    let theme = cx.theme();
    let muted = theme.muted_foreground;

    let row = |label: String, bytes: u64, indent: bool| {
        h_flex()
            .w_full()
            .justify_between()
            .gap_4()
            .when(indent, |this| this.pl_3().text_color(muted))
            .child(div().min_w_0().truncate().child(label))
            .child(div().flex_none().child(size(bytes)))
    };
    let group = |title: &str, lines: &[Line]| {
        let sum = lines.iter().map(|l| l.bytes).sum();
        v_flex()
            .child(row(title.to_string(), sum, false))
            .children(lines.iter().map(|l| row(l.label.clone(), l.bytes, true)))
    };

    v_flex()
        .w(px(300.))
        .gap_1p5()
        .text_sm()
        .child(row("Memory in use".to_string(), usage.total(), false).font_weight(FontWeight::BOLD))
        .child(div().h(px(1.)).bg(theme.border))
        .child(row("Devixar".to_string(), usage.app, false))
        .when(!groups.servers.is_empty(), |this| {
            this.child(group("Language servers", &groups.servers))
        })
        .when(!groups.terminals.is_empty(), |this| {
            this.child(group("Terminals", &groups.terminals))
        })
        .when(!groups.other.is_empty(), |this| {
            this.child(group("Other programs", &groups.other))
        })
        .child(
            div()
                .text_xs()
                .text_color(muted)
                .child("Each with the programs it started, such as an agent in a terminal."),
        )
        .when(!groups.servers.is_empty(), |this| {
            this.child(
                Button::new("memory-restart-servers")
                    .outline()
                    .small()
                    .label("Restart Language Servers")
                    .on_click(|_, window, cx| restart_servers(window, cx)),
            )
        })
        .into_any_element()
}

/// Restarts the language servers of every window, each in its own window.
fn restart_servers(window: &mut Window, cx: &mut App) {
    crate::app_root::update_workspaces(window, cx, |workspace, window, cx| {
        workspace.run_action("lsp-restart", window, cx)
    });
}

#[cfg(test)]
mod tests {
    use super::{Known, Process, Role, breakdown, size, usage};

    fn process(pid: u32, parent: u32, megabytes: u64, name: &str) -> Process {
        Process {
            pid,
            parent: (parent != 0).then_some(parent),
            bytes: megabytes * super::MB,
            name: name.into(),
        }
    }

    fn megabytes(lines: &[super::Line]) -> Vec<(&str, u64)> {
        lines
            .iter()
            .map(|l| (l.label.as_str(), l.bytes / super::MB))
            .collect()
    }

    /// Devixar is 100; it started a server (node, which started a helper), a
    /// shell (in which an agent runs, which started a tool) and git.
    fn processes() -> Vec<Process> {
        vec![
            process(1, 0, 10, "systemd"),
            process(100, 1, 400, "devixar"),
            process(200, 100, 150, "node"),
            process(201, 200, 30, "node"),
            process(300, 100, 5, "bash"),
            process(301, 300, 250, "claude"),
            process(302, 301, 20, "rg"),
            process(400, 100, 8, "git"),
            // Somebody else's.
            process(500, 1, 900, "firefox"),
            process(501, 500, 300, "firefox"),
        ]
    }

    #[test]
    fn a_program_counts_with_everything_it_started() {
        let (usage, mut family) = usage(100, &processes());
        family.sort();
        assert_eq!(family, [100, 200, 201, 300, 301, 302, 400]);
        assert_eq!(usage.app, 400 * super::MB);
        let programs: Vec<(u32, &str, u64)> = usage
            .programs
            .iter()
            .map(|p| (p.pid, p.name.as_str(), p.bytes / super::MB))
            .collect();
        assert_eq!(
            programs,
            [(300, "bash", 275), (200, "node", 180), (400, "git", 8)]
        );
        assert_eq!(usage.total(), 863 * super::MB);
    }

    #[test]
    fn a_process_list_that_loops_is_counted_once() {
        // Process ids are reused: 201's parent is 200, 200's is 201 and 100.
        let mut processes = processes();
        processes.push(process(200, 201, 150, "node"));
        processes.push(process(100, 100, 400, "devixar"));
        let (usage, _) = usage(100, &processes);
        assert_eq!(usage.programs.iter().filter(|p| p.pid == 200).count(), 1);
        assert_eq!(usage.programs[1].bytes, 180 * super::MB);
    }

    #[test]
    fn programs_are_grouped_by_what_the_windows_know() {
        let (usage, _) = usage(100, &processes());
        let one = [Known {
            project: "shop".into(),
            programs: vec![
                (200, Role::Server("intelephense".into())),
                (300, Role::Terminal("Claude Code".into())),
                // Ended since: not in the reading.
                (999, Role::Server("gopls".into())),
            ],
        }];
        let groups = breakdown(&usage, &one);
        assert_eq!(megabytes(&groups.servers), [("intelephense", 180)]);
        assert_eq!(megabytes(&groups.terminals), [("Claude Code", 275)]);
        assert_eq!(megabytes(&groups.other), [("git", 8)]);

        // With two windows, the project tells their programs apart.
        let two = [
            Known {
                project: "shop".into(),
                programs: vec![(200, Role::Server("intelephense".into()))],
            },
            Known {
                project: "api".into(),
                programs: vec![(300, Role::Terminal("Local".into()))],
            },
        ];
        let groups = breakdown(&usage, &two);
        assert_eq!(megabytes(&groups.servers), [("intelephense · shop", 180)]);
        assert_eq!(megabytes(&groups.terminals), [("Local · api", 275)]);
    }

    #[test]
    fn sizes_are_megabytes_then_gigabytes() {
        assert_eq!(size(0), "0 MB");
        assert_eq!(size(850 * super::MB + 900_000), "850 MB");
        assert_eq!(size(1023 * super::MB), "1023 MB");
        assert_eq!(size(1024 * super::MB), "1.0 GB");
        assert_eq!(size(1434 * super::MB), "1.4 GB");
    }

    /// The real process list: this test's own process and a child of it.
    #[test]
    fn reads_this_process_and_its_children() {
        let mut child = std::process::Command::new(if cfg!(windows) { "cmd" } else { "cat" })
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::null())
            .spawn()
            .unwrap();
        let pid = child.id();
        let mut sampler = super::Sampler::new().expect("the process list");
        let usage = sampler.sample(true);
        assert!(usage.app > super::MB, "own memory: {}", usage.app);
        let found = usage.programs.iter().find(|p| p.pid == pid);
        assert!(found.is_some_and(|p| p.bytes > 0), "{:?}", usage.programs);

        // A reading of the known processes only still has the child, until
        // it ends.
        let again = sampler.sample(false);
        assert!(again.programs.iter().any(|p| p.pid == pid));
        child.kill().ok();
        child.wait().ok();
        drop(child);
        let after = sampler.sample(false);
        assert!(
            !after.programs.iter().any(|p| p.pid == pid),
            "{:?}",
            after.programs
        );
        assert!(after.app > super::MB);
    }
}
