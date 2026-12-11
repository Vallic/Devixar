//! The Git tool window (Alt+9), in the bottom area:
//! changed files on the left, the commit log with its branch graph on the
//! right. Click a changed file for its diff, a commit for its message and
//! files. The log shows one branch or all of them, can be searched by
//! message, author or hash, and can show the history of one file or folder.
//!
//! A file's checkbox is git's index: ticked is staged. Under the list, the
//! message field commits what is staged (Ctrl+Enter), or amends the last
//! commit.

use std::ops::Range;
use std::path::PathBuf;
use std::time::Duration;

use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::input::{Input, InputEvent, InputState, Textarea, TextareaState};
use gpui_kit::component::menu::{ContextMenuExt as _, DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::resizable::{h_resizable, resizable_panel};
use gpui_kit::component::tag::Tag;
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Sizable as _, WindowExt as _, h_flex, v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::git::{self, Area, Branch, Change, LogLine};
use crate::git_remote::Remote;

/// How many commits the log shows.
const LOG_LIMIT: usize = 1000;

pub enum GitPanelEvent {
    OpenFile(PathBuf),
    /// Resolve a conflicted file's conflicts.
    Resolve(PathBuf),
    Hide,
    /// Stage `paths` (or unstage them, with `stage` false).
    Stage {
        paths: Vec<String>,
        stage: bool,
    },
    Commit {
        message: String,
        amend: bool,
        push: bool,
    },
}

enum Row {
    Header(Area, usize),
    File(usize),
}

pub struct GitPanel {
    root: PathBuf,
    changes: Vec<Change>,
    rows: Vec<Row>,
    log: Vec<LogLine>,
    error: Option<SharedString>,
    loaded: bool,
    /// A refresh was asked for while one was running.
    pending: bool,
    selected: Option<usize>,
    /// Show only the commits that touched this path (relative), and whether
    /// it is a file.
    filter: Option<(String, bool)>,
    /// The branch the log shows; `None`: all of them.
    branch: Option<Branch>,
    branches: Vec<Branch>,
    /// Commits whose message or author has this, or whose hash starts so.
    search: Entity<InputState>,
    /// Typing waits a moment before git runs.
    search_delay: Task<()>,
    /// The repository's website, for a commit's page there.
    remote: Option<Remote>,
    changes_scroll: UniformListScrollHandle,
    log_scroll: UniformListScrollHandle,
    focus_handle: FocusHandle,
    refresh: Option<Task<()>>,
    message: Entity<TextareaState>,
    amend: bool,
    /// Git runs for a checkbox or a commit; clicks wait for it.
    busy: bool,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<GitPanelEvent> for GitPanel {}

impl Focusable for GitPanel {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl GitPanel {
    pub fn new(root: PathBuf, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let message = cx.new(|cx| {
            TextareaState::new(window, cx).placeholder(format!(
                "Commit message ({} commits)",
                crate::shortcuts::native_text("Ctrl+Enter")
            ))
        });
        let search =
            cx.new(|cx| InputState::new(window, cx).placeholder("Message, author or hash"));
        let searching = cx.subscribe(&search, |this, _, event: &InputEvent, cx| {
            if let InputEvent::Change = event {
                this.search_delay = cx.spawn(async move |this, cx| {
                    cx.background_executor()
                        .timer(Duration::from_millis(250))
                        .await;
                    _ = this.update(cx, |this, cx| {
                        this.selected = None;
                        this.refresh(cx);
                    });
                });
            }
        });
        let subscription = cx.subscribe_in(
            &message,
            window,
            |this, _, event: &InputEvent, window, cx| {
                if let InputEvent::PressEnter {
                    secondary: true, ..
                } = event
                {
                    this.commit(false, window, cx);
                }
            },
        );
        Self {
            message,
            amend: false,
            busy: false,
            _subscriptions: vec![subscription, searching],
            branch: None,
            branches: Vec::new(),
            search,
            search_delay: Task::ready(()),
            remote: None,
            root,
            changes: Vec::new(),
            rows: Vec::new(),
            log: Vec::new(),
            error: None,
            loaded: false,
            pending: false,
            selected: None,
            filter: None,
            changes_scroll: UniformListScrollHandle::new(),
            log_scroll: UniformListScrollHandle::new(),
            focus_handle: cx.focus_handle(),
            refresh: None,
        }
    }

    /// Reads status and log again, in the background.
    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        if self.refresh.is_some() {
            self.pending = true;
            return;
        }
        let root = self.root.clone();
        let mut filter = git::LogFilter {
            branch: self.branch.as_ref().map(branch_ref),
            path: self.filter.clone(),
            text: self.search.read(cx).value().trim().to_string(),
        };
        let work = cx.background_spawn(async move {
            if !git::is_repo(&root) {
                return Err("This project is not a git repository.".to_string());
            }
            let branches = git::branches(&root).unwrap_or_default();
            // A branch deleted since it was picked: all of them again.
            let gone = filter
                .branch
                .as_ref()
                .is_some_and(|picked| !branches.iter().any(|b| &branch_ref(b) == picked));
            if gone {
                filter.branch = None;
            }
            let log = git::log(&root, &filter, LOG_LIMIT)?;
            Ok((git::status(&root)?, log, branches, gone))
        });
        self.refresh = Some(cx.spawn(async move |this, cx| {
            let result = work.await;
            _ = this.update(cx, |this, cx| {
                match result {
                    Ok((changes, log, branches, gone)) => {
                        this.set_changes(changes);
                        this.log = log;
                        this.branches = branches;
                        if gone {
                            this.branch = None;
                        }
                        this.error = None;
                    }
                    Err(err) => this.error = Some(err.into()),
                }
                this.loaded = true;
                this.refresh = None;
                if std::mem::take(&mut this.pending) {
                    this.refresh(cx);
                }
                cx.notify();
            });
        }));
    }

    fn set_changes(&mut self, changes: Vec<Change>) {
        self.rows.clear();
        let mut area = None;
        for (ix, change) in changes.iter().enumerate() {
            if area != Some(change.area) {
                area = Some(change.area);
                let count = changes.iter().filter(|c| c.area == change.area).count();
                self.rows.push(Row::Header(change.area, count));
            }
            self.rows.push(Row::File(ix));
        }
        self.changes = changes;
    }

    /// Shows only the commits that touched `path` (relative to the root);
    /// `None` shows them all again.
    pub fn set_filter(&mut self, filter: Option<(String, bool)>, cx: &mut Context<Self>) {
        self.filter = filter;
        self.selected = None;
        self.log.clear();
        self.loaded = false;
        self.refresh(cx);
        cx.notify();
    }

    /// The log of one branch; `None` shows all of them.
    fn set_branch(&mut self, branch: Option<Branch>, cx: &mut Context<Self>) {
        self.branch = branch;
        self.selected = None;
        self.refresh(cx);
        cx.notify();
    }

    /// The repository's website, for links to commits.
    pub fn set_remote(&mut self, remote: Option<Remote>, cx: &mut Context<Self>) {
        if remote != self.remote {
            self.remote = remote;
            cx.notify();
        }
    }

    fn render_branch_filter(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let label = match &self.branch {
            Some(branch) => format!("Branch: {}", branch.name),
            None => "Branch: All".to_string(),
        };
        let this = cx.entity().downgrade();
        let branches = self.branches.clone();
        let picked = self.branch.as_ref().map(branch_ref);
        Button::new("git-branch-filter")
            .label(label)
            .ghost()
            .xsmall()
            .dropdown_caret(true)
            .dropdown_menu(move |menu, _, _| {
                let item = |label: String, branch: Option<Branch>| {
                    let this = this.clone();
                    let checked = picked == branch.as_ref().map(branch_ref);
                    PopupMenuItem::new(label)
                        .checked(checked)
                        .on_click(move |_, _, cx| {
                            _ = this.update(cx, |panel, cx| panel.set_branch(branch.clone(), cx));
                        })
                };
                let mut menu = menu
                    .scrollable(true)
                    .max_h(px(480.))
                    .item(item("All Branches".into(), None));
                for remote in [false, true] {
                    let group: Vec<&Branch> =
                        branches.iter().filter(|b| b.remote == remote).collect();
                    if group.is_empty() {
                        continue;
                    }
                    menu = menu.separator().item(PopupMenuItem::label(if remote {
                        "Remote Branches"
                    } else {
                        "Local Branches"
                    }));
                    for branch in group {
                        let label = if branch.current {
                            format!("{} (current)", branch.name)
                        } else {
                            branch.name.clone()
                        };
                        menu = menu.item(item(label, Some(branch.clone())));
                    }
                }
                menu
            })
    }

    fn staged_count(&self) -> usize {
        self.changes
            .iter()
            .filter(|c| c.area == Area::Staged)
            .count()
    }

    /// Ticks or unticks a file, or a whole group. The changes as they were
    /// drawn: a refresh since may have changed the list.
    fn toggle_staged(&mut self, changes: Vec<git::Change>, cx: &mut Context<Self>) {
        if self.busy || changes.is_empty() {
            return;
        }
        let stage = changes[0].area != Area::Staged;
        let paths = git::index_paths(&changes);
        self.busy = true;
        cx.emit(GitPanelEvent::Stage { paths, stage });
        cx.notify();
    }

    fn commit(&mut self, push: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let message = self.message.read(cx).value().trim().to_string();
        let problem = if message.is_empty() {
            Some("Write a commit message first.")
        } else if self.staged_count() == 0 && !self.amend {
            Some("Nothing is staged: tick the files to commit.")
        } else {
            None
        };
        if let Some(problem) = problem {
            window.push_notification(problem, cx);
            return;
        }
        self.busy = true;
        cx.emit(GitPanelEvent::Commit {
            message,
            amend: self.amend,
            push,
        });
        cx.notify();
    }

    /// Git is done with a checkbox or a commit; `committed` empties the
    /// message.
    pub fn finished(&mut self, committed: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.busy = false;
        if committed {
            self.message
                .update(cx, |message, cx| message.set_value("", window, cx));
            self.amend = false;
        }
        self.refresh(cx);
        cx.notify();
    }

    pub fn focus_message(&self, window: &mut Window, cx: &mut Context<Self>) {
        self.message
            .update(cx, |message, cx| message.focus(window, cx));
    }

    /// Amend starts from the last commit's message when nothing is written.
    fn set_amend(&mut self, amend: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.amend = amend;
        cx.notify();
        if !amend || !self.message.read(cx).value().trim().is_empty() {
            return;
        }
        let root = self.root.clone();
        let last = cx.background_spawn(async move { git::last_message(&root) });
        cx.spawn_in(window, async move |this, cx| {
            let Some(last) = last.await else { return };
            _ = this.update_in(cx, |this, window, cx| {
                if this.amend && this.message.read(cx).value().trim().is_empty() {
                    this.message
                        .update(cx, |message, cx| message.set_value(last, window, cx));
                }
            });
        })
        .detach();
    }

    fn render_commit_box(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let staged = self.staged_count();
        v_flex()
            .flex_none()
            .p_2()
            .gap_2()
            .border_t_1()
            .border_color(theme.border)
            .child(Textarea::new(&self.message).h(px(64.)))
            .child(
                h_flex()
                    .gap_2()
                    .child(
                        Checkbox::new("git-amend")
                            .label("Amend")
                            .small()
                            .checked(self.amend)
                            .tooltip("Replace the last commit. If it was pushed already, the next push needs --force.")
                            .on_click(cx.listener(|this, checked: &bool, window, cx| {
                                this.set_amend(*checked, window, cx)
                            })),
                    )
                    .child(div().flex_1())
                    .child(
                        div()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child(format!("{staged} staged")),
                    )
                    .child(
                        Button::new("git-commit-push")
                            .label("Commit and Push")
                            .ghost()
                            .small()
                            .disabled(self.busy)
                            .on_click(cx.listener(|this, _, window, cx| this.commit(true, window, cx))),
                    )
                    .child(
                        Button::new("git-commit")
                            .label("Commit")
                            .primary()
                            .small()
                            .disabled(self.busy)
                            .on_click(cx.listener(|this, _, window, cx| this.commit(false, window, cx))),
                    ),
            )
    }

    fn show_change_diff(&mut self, change_ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(change) = self.changes.get(change_ix) else {
            return;
        };
        let untracked = change.area == Area::Untracked;
        match git::worktree_patch(&self.root, &change.path, untracked) {
            Ok(patch) => crate::diff_view::open(
                format!("{}: changes since the last commit", change.path),
                &patch,
                window,
                cx,
            ),
            Err(err) => window.push_notification(err, cx),
        }
    }

    fn show_commit(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(line) = self.log.get(ix) else { return };
        if line.hash.is_empty() {
            return;
        }
        self.selected = Some(ix);
        cx.notify();
        let title: SharedString = format!("{}  {}", line.short, line.subject).into();
        // The history of one file opens straight on that file's change.
        if let Some((path, true)) = &self.filter {
            match git::commit_patch(&self.root, &line.hash, Some(path)) {
                Ok(patch) if !patch.trim().is_empty() => {
                    crate::diff_view::open(format!("{title}  ({path})"), &patch, window, cx);
                    return;
                }
                _ => {}
            }
        }
        open_commit(self.root.clone(), line.hash.clone(), title, window, cx);
    }

    fn render_change_row(&self, ix: usize, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        match &self.rows[ix] {
            Row::Header(area, count) => {
                let label = match area {
                    Area::Conflict => "Conflicts",
                    Area::Staged => "Staged",
                    Area::Unstaged => "Changes",
                    Area::Untracked => "Unversioned Files",
                };
                let area = *area;
                let group: Vec<git::Change> = self
                    .changes
                    .iter()
                    .filter(|change| change.area == area)
                    .cloned()
                    .collect();
                h_flex()
                    .id(("git-change", ix))
                    .h(px(24.))
                    .px_2()
                    .gap_2()
                    .text_xs()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(theme.muted_foreground)
                    .when(area != Area::Conflict, |row| {
                        row.child(
                            Checkbox::new(("git-stage-all", ix))
                                .small()
                                .checked(area == Area::Staged)
                                .tooltip(if area == Area::Staged {
                                    "Unstage all"
                                } else {
                                    "Stage all"
                                })
                                .on_click(cx.listener(move |this, _: &bool, _, cx| {
                                    this.toggle_staged(group.clone(), cx)
                                })),
                        )
                    })
                    .child(label)
                    .child(format!("{count}"))
                    .into_any_element()
            }
            Row::File(change_ix) => {
                let change = &self.changes[*change_ix];
                let color = match change.code {
                    'A' => theme.success,
                    'D' => theme.danger,
                    'U' => theme.danger,
                    'R' | 'C' => theme.info,
                    '?' => theme.muted_foreground,
                    _ => theme.primary,
                };
                let (dir, name) = match change.path.rsplit_once('/') {
                    Some((dir, name)) => (dir.to_string(), name.to_string()),
                    None => (String::new(), change.path.clone()),
                };
                let path = self.root.join(&change.path);
                let deleted = change.code == 'D';
                let staged = change.area == Area::Staged;
                let conflict = change.area == Area::Conflict;
                let toggled = change.clone();
                h_flex()
                    .id(("git-change", ix))
                    .w_full()
                    .h(px(24.))
                    .px_2()
                    .pl_4()
                    .gap_2()
                    .text_sm()
                    .cursor_pointer()
                    .hover(|s| s.bg(theme.list_hover))
                    .when(!conflict, |row| {
                        row.child(
                            Checkbox::new(("git-stage", ix))
                                .small()
                                .checked(staged)
                                .on_click(cx.listener(move |this, _: &bool, _, cx| {
                                    // Not the row's click: that shows the diff.
                                    cx.stop_propagation();
                                    this.toggle_staged(vec![toggled.clone()], cx)
                                })),
                        )
                    })
                    .child(
                        div()
                            .w(px(12.))
                            .flex_none()
                            .text_color(color)
                            .font_weight(FontWeight::BOLD)
                            .child(change.code.to_string()),
                    )
                    .child(
                        gpui_kit::component::Icon::new(crate::file_icons::icon(&path))
                            .small()
                            .text_color(crate::file_icons::color(&path, theme))
                            .flex_none(),
                    )
                    .child(
                        div()
                            .flex_none()
                            .when(deleted, |d| d.line_through())
                            .text_color(color)
                            .child(name),
                    )
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child(dir),
                    )
                    .child(div().flex_1())
                    .on_click({
                        let change_ix = *change_ix;
                        let path = path.clone();
                        cx.listener(move |this, _, window, cx| {
                            // A conflict: resolving it, rather than a diff
                            // full of markers.
                            if conflict {
                                cx.emit(GitPanelEvent::Resolve(path.clone()));
                            } else {
                                this.show_change_diff(change_ix, window, cx)
                            }
                        })
                    })
                    .when(conflict, |row| {
                        let rel = change.path.clone();
                        row.child(
                            Button::new(("git-resolved", ix))
                                .icon(IconName::Check)
                                .ghost()
                                .xsmall()
                                .tooltip("Mark Resolved (git add): the file as it is now")
                                .on_click(cx.listener(move |_, _, _, cx| {
                                    cx.stop_propagation();
                                    cx.emit(GitPanelEvent::Stage {
                                        paths: vec![rel.clone()],
                                        stage: true,
                                    })
                                })),
                        )
                    })
                    .when(!deleted, |row| {
                        row.child(
                            Button::new(("git-open", ix))
                                .icon(IconName::ExternalLink)
                                .ghost()
                                .xsmall()
                                .tooltip("Open the file")
                                .on_click(cx.listener(move |_, _, _, cx| {
                                    cx.stop_propagation();
                                    cx.emit(GitPanelEvent::OpenFile(path.clone()))
                                })),
                        )
                    })
                    .into_any_element()
            }
        }
    }

    fn render_log_row(&self, ix: usize, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let line = &self.log[ix];
        let lanes = [
            theme.blue,
            theme.green,
            theme.magenta,
            theme.yellow,
            theme.cyan,
            theme.red,
        ];
        let graph: SharedString = line.graph.clone().into();
        let mut highlights = Vec::new();
        for (col, (byte, ch)) in line.graph.char_indices().enumerate() {
            let style = match ch {
                '*' => HighlightStyle {
                    color: Some(theme.foreground),
                    font_weight: Some(FontWeight::BOLD),
                    ..Default::default()
                },
                ' ' => continue,
                _ => HighlightStyle {
                    color: Some(lanes[(col / 2) % lanes.len()]),
                    ..Default::default()
                },
            };
            highlights.push((byte..byte + ch.len_utf8(), style));
        }
        let selected = self.selected == Some(ix);
        let menu = (!line.hash.is_empty()).then(|| {
            let hash = line.hash.clone();
            let remote = self.remote.clone();
            move |menu: gpui_kit::component::menu::PopupMenu, _: &mut Window, _: &mut Context<_>| {
                let copy = hash.clone();
                let menu = menu.item(PopupMenuItem::new("Copy Hash").on_click(move |_, _, cx| {
                    cx.write_to_clipboard(ClipboardItem::new_string(copy.clone()))
                }));
                match &remote {
                    Some(remote) => {
                        let url = remote.commit(&hash);
                        menu.item(
                            PopupMenuItem::new(format!("Open on {}", remote.host.name()))
                                .on_click(move |_, _, cx| cx.open_url(&url)),
                        )
                    }
                    None => menu,
                }
            }
        });
        let row = h_flex()
            .id(("git-log", ix))
            .w_full()
            .h(px(22.))
            .px_2()
            .gap_2()
            .text_sm()
            .when(selected, |row| row.bg(theme.list_active))
            .when(!line.hash.is_empty(), |row| {
                row.cursor_pointer()
                    .hover(|s| s.bg(theme.list_hover))
                    .on_click(
                        cx.listener(move |this, _, window, cx| this.show_commit(ix, window, cx)),
                    )
            })
            .child(
                div()
                    .flex_none()
                    .min_w(px(28.))
                    .font_family(theme.mono_font_family.clone())
                    .whitespace_nowrap()
                    .child(StyledText::new(graph).with_highlights(highlights)),
            )
            .children(line.refs.iter().map(|r| {
                let tag = if r.starts_with("tag: ") {
                    Tag::warning()
                } else if r.contains('/') {
                    Tag::secondary()
                } else {
                    Tag::primary()
                };
                tag.outline()
                    .xsmall()
                    .flex_none()
                    .child(r.trim_start_matches("tag: ").to_string())
            }))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .child(line.subject.clone()),
            )
            .when(!line.hash.is_empty(), |row| {
                row.child(
                    div()
                        .w(px(140.))
                        .flex_none()
                        .truncate()
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .child(line.author.clone()),
                )
                .child(
                    div()
                        .w(px(110.))
                        .flex_none()
                        .truncate()
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .child(line.date.clone()),
                )
                .child(
                    div()
                        .w(px(64.))
                        .flex_none()
                        .text_xs()
                        .font_family(theme.mono_font_family.clone())
                        .text_color(theme.muted_foreground)
                        .child(line.short.clone()),
                )
            });
        match menu {
            Some(menu) => row.context_menu(menu).into_any_element(),
            None => row.into_any_element(),
        }
    }
}

impl Render for GitPanel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let header = h_flex()
            .h(px(32.))
            .flex_none()
            .px_2()
            .gap_2()
            .border_b_1()
            .border_color(theme.border)
            .bg(theme.tab_bar)
            .child(
                div()
                    .text_sm()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child("Git"),
            )
            .child(self.render_branch_filter(cx))
            .child(
                div()
                    .w(px(220.))
                    .child(Input::new(&self.search).xsmall().cleanable(true)),
            )
            .when_some(self.filter.clone(), |this, (path, _)| {
                this.child(
                    h_flex()
                        .gap_1()
                        .pl_2()
                        .text_xs()
                        .child(format!("History of {path}"))
                        .child(
                            Button::new("git-clear-filter")
                                .icon(IconName::Close)
                                .ghost()
                                .xsmall()
                                .tooltip("Show all commits")
                                .on_click(cx.listener(|this, _, _, cx| this.set_filter(None, cx))),
                        ),
                )
            })
            .child(
                div()
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child(format!(
                        "{} changed · {} commits",
                        self.changes.len(),
                        self.log.iter().filter(|l| !l.hash.is_empty()).count()
                    )),
            )
            .child(div().flex_1())
            .child(
                Button::new("git-refresh")
                    .icon(IconName::RefreshCw)
                    .ghost()
                    .xsmall()
                    .tooltip("Refresh")
                    .on_click(cx.listener(|this, _, _, cx| this.refresh(cx))),
            )
            .child(
                Button::new("git-hide")
                    .icon(IconName::Minus)
                    .ghost()
                    .xsmall()
                    .tooltip("Hide")
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(GitPanelEvent::Hide))),
            );

        let body = if let Some(err) = &self.error {
            div()
                .p_3()
                .text_sm()
                .text_color(theme.muted_foreground)
                .child(err.clone())
                .into_any_element()
        } else if !self.loaded {
            div()
                .p_3()
                .text_sm()
                .text_color(theme.muted_foreground)
                .child("Reading the repository…")
                .into_any_element()
        } else {
            let changes = if self.rows.is_empty() {
                div()
                    .p_3()
                    .text_sm()
                    .text_color(theme.muted_foreground)
                    .child("No changes")
                    .into_any_element()
            } else {
                crate::scrollbar::list(
                    uniform_list(
                        "git-changes",
                        self.rows.len(),
                        cx.processor(|this, range: Range<usize>, _, cx| {
                            range.map(|ix| this.render_change_row(ix, cx)).collect()
                        }),
                    )
                    .track_scroll(&self.changes_scroll)
                    .size_full(),
                    &self.changes_scroll,
                )
                .into_any_element()
            };
            let searched = !self.search.read(cx).value().trim().is_empty();
            let log = if self.log.is_empty() {
                div()
                    .p_3()
                    .text_sm()
                    .text_color(theme.muted_foreground)
                    .child(if searched {
                        "No commits have this in their message, author or hash."
                    } else {
                        "No commits"
                    })
                    .into_any_element()
            } else {
                crate::scrollbar::list(
                    uniform_list(
                        "git-log",
                        self.log.len(),
                        cx.processor(|this, range: Range<usize>, _, cx| {
                            range.map(|ix| this.render_log_row(ix, cx)).collect()
                        }),
                    )
                    .track_scroll(&self.log_scroll)
                    .size_full(),
                    &self.log_scroll,
                )
                .into_any_element()
            };
            h_resizable("git-columns")
                .child(
                    resizable_panel()
                        .size(px(360.))
                        .size_range(px(200.)..px(800.))
                        .child(
                            v_flex()
                                .size_full()
                                .bg(theme.sidebar)
                                .child(div().flex_1().min_h_0().child(changes))
                                .child(self.render_commit_box(cx)),
                        ),
                )
                .child(resizable_panel().child(log))
                .into_any_element()
        };

        v_flex()
            .key_context("GitPanel")
            .track_focus(&self.focus_handle)
            .size_full()
            .bg(theme.background)
            .child(header)
            .child(div().flex_1().min_h_0().child(body))
    }
}

/// A commit's message and changed files; click a file for its diff.
pub fn open_commit(
    root: PathBuf,
    hash: String,
    title: SharedString,
    window: &mut Window,
    cx: &mut App,
) {
    let message: SharedString = git::commit_message(&root, &hash)
        .unwrap_or_else(|err| err)
        .into();
    let files = std::rc::Rc::new(git::commit_files(&root, &hash).unwrap_or_default());
    window.open_dialog(cx, move |dialog, window, cx| {
        let theme = cx.theme();
        let height = (window.viewport_size().height - px(260.)).max(px(200.));
        let mut list = v_flex().gap_0p5();
        for (ix, (code, path)) in files.iter().enumerate() {
            let color = match code {
                'A' => theme.success,
                'D' => theme.danger,
                'R' | 'C' => theme.info,
                _ => theme.primary,
            };
            let (root, hash, path) = (root.clone(), hash.clone(), path.clone());
            list = list.child(
                h_flex()
                    .id(("commit-file", ix))
                    .gap_2()
                    .px_1()
                    .rounded(theme.radius)
                    .text_sm()
                    .cursor_pointer()
                    .hover(|s| s.bg(theme.list_hover))
                    .child(
                        div()
                            .w(px(12.))
                            .text_color(color)
                            .font_weight(FontWeight::BOLD)
                            .child(code.to_string()),
                    )
                    .child(path.clone())
                    .on_click(move |_, window, cx| {
                        match git::commit_patch(&root, &hash, Some(&path)) {
                            Ok(patch) => crate::diff_view::open(
                                format!("{}: {path}", &hash[..hash.len().min(9)]),
                                &patch,
                                window,
                                cx,
                            ),
                            Err(err) => window.push_notification(err, cx),
                        }
                    }),
            );
        }
        let all = {
            let (root, hash, title) = (root.clone(), hash.clone(), title.clone());
            Button::new("commit-all")
                .label("Show All Changes")
                .small()
                .outline()
                .on_click(
                    move |_, window, cx| match git::commit_patch(&root, &hash, None) {
                        Ok(patch) => crate::diff_view::open(title.clone(), &patch, window, cx),
                        Err(err) => window.push_notification(err, cx),
                    },
                )
        };
        dialog.title(title.clone()).w(px(860.)).child(
            div()
                .id("commit-details")
                .max_h(height)
                .overflow_y_scroll()
                .child(
                    v_flex()
                        .gap_3()
                        .child(
                            div()
                                .font_family(theme.mono_font_family.clone())
                                .text_xs()
                                .text_color(theme.muted_foreground)
                                .child(message.clone()),
                        )
                        .child(
                            h_flex()
                                .justify_between()
                                .child(
                                    div()
                                        .text_sm()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .child(format!("{} files changed", files.len())),
                                )
                                .child(all),
                        )
                        .child(list),
                ),
        )
    });
}

/// A branch's full ref, as `git log` takes it.
fn branch_ref(branch: &Branch) -> String {
    if branch.remote {
        format!("refs/remotes/{}", branch.name)
    } else {
        format!("refs/heads/{}", branch.name)
    }
}
