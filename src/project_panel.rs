//! The Project tool window: a lazily loaded file tree.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::menu::{ContextMenuExt as _, PopupMenuItem};
use gpui_kit::component::{ActiveTheme as _, Icon, WindowExt as _, h_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use ignore::gitignore::{Gitignore, GitignoreBuilder};

actions!(
    project_panel,
    [
        SelectNext,
        SelectPrevious,
        ExpandSelected,
        CollapseSelected,
        OpenSelected,
        DeleteSelected,
        RenameSelected
    ]
);

const CONTEXT: &str = "ProjectPanel";

pub fn init(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("down", SelectNext, Some(CONTEXT)),
        KeyBinding::new("up", SelectPrevious, Some(CONTEXT)),
        KeyBinding::new("right", ExpandSelected, Some(CONTEXT)),
        KeyBinding::new("left", CollapseSelected, Some(CONTEXT)),
        KeyBinding::new("enter", OpenSelected, Some(CONTEXT)),
        KeyBinding::new("f4", OpenSelected, Some(CONTEXT)),
        KeyBinding::new("delete", DeleteSelected, Some(CONTEXT)),
        KeyBinding::new("shift-f6", RenameSelected, Some(CONTEXT)),
    ]);
}

/// Folders hidden from the tree.
const HIDDEN: &[&str] = &[".git"];

#[derive(Clone)]
struct Entry {
    path: PathBuf,
    name: SharedString,
    depth: usize,
    is_dir: bool,
    ignored: bool,
}

type MenuAction = Box<dyn Fn(&mut ProjectPanel, &mut Window, &mut Context<ProjectPanel>)>;

fn menu_entry(
    panel: WeakEntity<ProjectPanel>,
    label: &'static str,
    f: MenuAction,
) -> PopupMenuItem {
    let f = std::rc::Rc::new(f);
    PopupMenuItem::new(label).on_click(move |_, window, cx| {
        let f = f.clone();
        _ = panel.update(cx, |this, cx| f(this, window, cx));
    })
}

pub enum ProjectPanelEvent {
    OpenFile(PathBuf),
    OpenTerminal(PathBuf),
    FindInFolder(PathBuf),
    /// Files were created, renamed or deleted from the tree.
    FilesChanged,
    GitHistory(PathBuf),
    GitDiff(PathBuf),
    /// Undo the uncommitted changes of a file or folder.
    GitRollback(PathBuf),
    /// Replace a file or folder with its version on another branch.
    GitGetFromBranch(PathBuf),
    GitBlame(PathBuf),
    LocalHistory(PathBuf),
    Reformat(PathBuf),
    /// Open a web page in the browser: as a file, or served (`true`).
    OpenInBrowser(PathBuf, bool),
}

pub struct ProjectPanel {
    root: PathBuf,
    children: HashMap<PathBuf, Vec<(PathBuf, bool)>>,
    expanded: HashSet<PathBuf>,
    entries: Vec<Entry>,
    selected: Option<PathBuf>,
    gitignore: Gitignore,
    /// Git state of changed files and the folders above them.
    git_states: HashMap<PathBuf, crate::git::FileState>,
    focus_handle: FocusHandle,
    scroll_handle: UniformListScrollHandle,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<ProjectPanelEvent> for ProjectPanel {}

impl Focusable for ProjectPanel {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl ProjectPanel {
    pub fn new(root: PathBuf, expanded: Vec<PathBuf>, cx: &mut Context<Self>) -> Self {
        let mut this = Self {
            gitignore: load_gitignore(&root),
            git_states: HashMap::new(),
            root: root.clone(),
            children: HashMap::new(),
            expanded: HashSet::new(),
            entries: Vec::new(),
            selected: None,
            focus_handle: cx.focus_handle(),
            scroll_handle: UniformListScrollHandle::new(),
            _subscriptions: Vec::new(),
        };
        this.expanded.insert(root);
        this.expanded
            .extend(expanded.into_iter().filter(|p| p.is_dir()));
        this.rebuild();
        this
    }

    /// New git states from `git status`; the tree colors files by them.
    pub fn set_git_states(
        &mut self,
        states: HashMap<PathBuf, crate::git::FileState>,
        cx: &mut Context<Self>,
    ) {
        if states != self.git_states {
            self.git_states = states;
            cx.notify();
        }
    }

    pub fn expanded_dirs(&self) -> Vec<PathBuf> {
        let mut dirs: Vec<_> = self
            .expanded
            .iter()
            .filter(|p| **p != self.root)
            .cloned()
            .collect();
        dirs.sort();
        dirs
    }

    /// Re-reads the folders the tree shows; called when files change on disk.
    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        self.gitignore = load_gitignore(&self.root);
        self.children.clear();
        self.expanded.retain(|p| p.is_dir());
        self.rebuild();
        cx.notify();
    }

    /// Re-reads only the folders that contain `paths`.
    pub fn refresh_paths(&mut self, paths: &[PathBuf], cx: &mut Context<Self>) {
        let mut changed = false;
        for path in paths {
            if path.file_name().is_some_and(|n| n == ".gitignore") {
                self.gitignore = load_gitignore(&self.root);
            }
            if let Some(parent) = path.parent()
                && self.children.remove(parent).is_some()
            {
                changed = true;
            }
            if self.children.remove(path).is_some() {
                changed = true;
            }
        }
        if changed {
            self.expanded.retain(|p| p.is_dir());
            self.rebuild();
            cx.notify();
        }
    }

    /// Expands the folders above `path` and selects it.
    pub fn reveal(&mut self, path: &Path, cx: &mut Context<Self>) {
        if !path.starts_with(&self.root) {
            return;
        }
        let mut dir = path.parent();
        while let Some(d) = dir {
            if !d.starts_with(&self.root) {
                break;
            }
            self.expanded.insert(d.to_path_buf());
            dir = d.parent();
        }
        self.rebuild();
        self.select_path(Some(path.to_path_buf()));
        cx.notify();
    }

    fn select_path(&mut self, path: Option<PathBuf>) {
        self.selected = path;
        if let Some(ix) = self.selected_index() {
            self.scroll_handle
                .scroll_to_item(ix, ScrollStrategy::Center);
        }
    }

    fn selected_index(&self) -> Option<usize> {
        let selected = self.selected.as_ref()?;
        self.entries.iter().position(|e| &e.path == selected)
    }

    fn read_children(&mut self, dir: &Path) -> Vec<(PathBuf, bool)> {
        if let Some(children) = self.children.get(dir) {
            return children.clone();
        }
        let mut children: Vec<(PathBuf, bool)> = std::fs::read_dir(dir)
            .map(|entries| {
                entries
                    .flatten()
                    .filter(|e| !HIDDEN.iter().any(|h| e.file_name() == *h))
                    .map(|e| {
                        let path = e.path();
                        // Follow symlinks to decide folder or file.
                        let is_dir = path.is_dir();
                        (path, is_dir)
                    })
                    .collect()
            })
            .unwrap_or_default();
        children.sort_by(|(a, a_dir), (b, b_dir)| {
            b_dir.cmp(a_dir).then_with(|| {
                let a = a.file_name().map(|n| n.to_string_lossy().to_lowercase());
                let b = b.file_name().map(|n| n.to_string_lossy().to_lowercase());
                a.cmp(&b)
            })
        });
        self.children.insert(dir.to_path_buf(), children.clone());
        children
    }

    fn rebuild(&mut self) {
        let mut entries = Vec::new();
        let root = self.root.clone();
        let root_name = root
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_else(|| root.display().to_string());
        entries.push(Entry {
            path: root.clone(),
            name: root_name.into(),
            depth: 0,
            is_dir: true,
            ignored: false,
        });
        if self.expanded.contains(&root) {
            self.push_children(&root, 1, false, &mut entries);
        }
        self.entries = entries;
    }

    fn push_children(
        &mut self,
        dir: &Path,
        depth: usize,
        parent_ignored: bool,
        entries: &mut Vec<Entry>,
    ) {
        for (path, is_dir) in self.read_children(dir) {
            let ignored = parent_ignored
                || self
                    .gitignore
                    .matched_path_or_any_parents(&path, is_dir)
                    .is_ignore();
            let name = path
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_default();
            entries.push(Entry {
                path: path.clone(),
                name: name.into(),
                depth,
                is_dir,
                ignored,
            });
            if is_dir && self.expanded.contains(&path) {
                self.push_children(&path, depth + 1, ignored, entries);
            }
        }
    }

    fn toggle(&mut self, path: &Path, cx: &mut Context<Self>) {
        if !self.expanded.remove(path) {
            self.expanded.insert(path.to_path_buf());
        }
        self.rebuild();
        cx.notify();
    }

    fn activate(&mut self, ix: usize, cx: &mut Context<Self>) {
        let Some(entry) = self.entries.get(ix).cloned() else {
            return;
        };
        self.selected = Some(entry.path.clone());
        if entry.is_dir {
            self.toggle(&entry.path, cx);
        } else {
            cx.emit(ProjectPanelEvent::OpenFile(entry.path));
        }
        cx.notify();
    }

    // ------------------------------------------------------------ keyboard

    fn select_next(&mut self, _: &SelectNext, _: &mut Window, cx: &mut Context<Self>) {
        let ix = self
            .selected_index()
            .map_or(0, |ix| (ix + 1).min(self.entries.len() - 1));
        self.select_path(self.entries.get(ix).map(|e| e.path.clone()));
        cx.notify();
    }

    fn select_previous(&mut self, _: &SelectPrevious, _: &mut Window, cx: &mut Context<Self>) {
        let ix = self.selected_index().map_or(0, |ix| ix.saturating_sub(1));
        self.select_path(self.entries.get(ix).map(|e| e.path.clone()));
        cx.notify();
    }

    fn expand_selected(&mut self, _: &ExpandSelected, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(ix) = self.selected_index() {
            let entry = self.entries[ix].clone();
            if entry.is_dir && !self.expanded.contains(&entry.path) {
                self.toggle(&entry.path, cx);
            } else if entry.is_dir {
                self.select_path(self.entries.get(ix + 1).map(|e| e.path.clone()));
                cx.notify();
            }
        }
    }

    fn collapse_selected(&mut self, _: &CollapseSelected, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(ix) = self.selected_index() {
            let entry = self.entries[ix].clone();
            if entry.is_dir && self.expanded.contains(&entry.path) && entry.depth > 0 {
                self.toggle(&entry.path, cx);
            } else if let Some(parent) = entry.path.parent()
                && parent.starts_with(&self.root)
            {
                self.select_path(Some(parent.to_path_buf()));
                cx.notify();
            }
        }
    }

    fn open_selected(&mut self, _: &OpenSelected, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(ix) = self.selected_index() {
            self.activate(ix, cx);
        }
    }

    fn delete_selected(&mut self, _: &DeleteSelected, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(path) = self.selected.clone() {
            self.confirm_delete(path, window, cx);
        }
    }

    fn rename_selected(&mut self, _: &RenameSelected, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(path) = self.selected.clone() {
            self.prompt_rename(path, window, cx);
        }
    }

    // ------------------------------------------------------- file operations

    fn target_dir(path: &Path) -> PathBuf {
        if path.is_dir() {
            path.to_path_buf()
        } else {
            path.parent().map(Path::to_path_buf).unwrap_or_default()
        }
    }

    fn prompt_name(
        &mut self,
        title: &'static str,
        initial: String,
        window: &mut Window,
        cx: &mut Context<Self>,
        on_submit: impl Fn(&mut Self, String, &mut Context<Self>) -> Result<(), String> + 'static,
    ) {
        let input = cx.new(|cx| InputState::new(window, cx).default_value(initial));
        let field = input.clone();
        let this = cx.entity().downgrade();
        let on_submit = std::rc::Rc::new(on_submit);
        let submit = {
            let input = input.clone();
            let this = this.clone();
            let on_submit = on_submit.clone();
            move |window: &mut Window, cx: &mut App| -> bool {
                let name = input.read(cx).value().trim().to_string();
                if name.is_empty() {
                    return false;
                }
                let result = this
                    .update(cx, |panel, cx| on_submit(panel, name, cx))
                    .unwrap_or(Ok(()));
                match result {
                    Ok(()) => true,
                    Err(err) => {
                        window.push_notification(err, cx);
                        false
                    }
                }
            }
        };
        // Enter in the field confirms through the dialog: a one-line field
        // passes the key on, and the dialog's own Enter is its OK button. A
        // listener for the field's Enter here would run `submit` a second
        // time, and inside an update of this panel, which `submit` updates.
        window.open_dialog(cx, move |dialog, _, _| {
            let submit = submit.clone();
            dialog
                .title(title)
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

    pub fn new_file(&mut self, base: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        let dir = Self::target_dir(&base);
        self.prompt_name(
            "New File",
            String::new(),
            window,
            cx,
            move |panel, name, cx| {
                let path = dir.join(&name);
                if path.exists() {
                    return Err(format!("{name} already exists"));
                }
                if let Some(parent) = path.parent() {
                    std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
                }
                std::fs::write(&path, "").map_err(|e| e.to_string())?;
                panel.after_change(&path, cx);
                cx.emit(ProjectPanelEvent::OpenFile(path));
                Ok(())
            },
        );
    }

    pub fn new_folder(&mut self, base: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        let dir = Self::target_dir(&base);
        self.prompt_name(
            "New Folder",
            String::new(),
            window,
            cx,
            move |panel, name, cx| {
                let path = dir.join(&name);
                std::fs::create_dir_all(&path).map_err(|e| e.to_string())?;
                panel.expanded.insert(path.clone());
                panel.after_change(&path, cx);
                Ok(())
            },
        );
    }

    fn prompt_rename(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        if path == self.root {
            return;
        }
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_default();
        self.prompt_name("Rename", name, window, cx, move |panel, new_name, cx| {
            let target = path.with_file_name(&new_name);
            if target.exists() {
                return Err(format!("{new_name} already exists"));
            }
            std::fs::rename(&path, &target).map_err(|e| e.to_string())?;
            if panel.expanded.remove(&path) {
                panel.expanded.insert(target.clone());
            }
            panel.after_change(&target, cx);
            Ok(())
        });
    }

    fn confirm_delete(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        if path == self.root {
            return;
        }
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_default();
        let kind = if path.is_dir() { "folder" } else { "file" };
        let this = cx.entity().downgrade();
        window.open_alert_dialog(cx, move |alert, _, _| {
            let path = path.clone();
            let this = this.clone();
            alert
                .title(format!("Delete {kind} “{name}”?"))
                .description("It is moved to the trash when possible.")
                .confirm()
                .ok_text("Delete")
                .ok_variant(gpui_kit::component::button::ButtonVariant::Danger)
                .on_ok(move |_, window, cx| {
                    match delete_path(&path) {
                        Ok(()) => {
                            _ = this.update(cx, |panel, cx| panel.after_change(&path, cx));
                        }
                        Err(err) => window.push_notification(err, cx),
                    }
                    true
                })
        });
    }

    fn after_change(&mut self, path: &Path, cx: &mut Context<Self>) {
        self.refresh_paths(&[path.to_path_buf()], cx);
        self.rebuild();
        if path.exists() {
            self.select_path(Some(path.to_path_buf()));
        }
        cx.emit(ProjectPanelEvent::FilesChanged);
        cx.notify();
    }

    fn render_entry(
        &self,
        ix: usize,
        entry: Entry,
        focused: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = cx.theme();
        let selected = self.selected.as_ref() == Some(&entry.path);
        let expanded = entry.is_dir && self.expanded.contains(&entry.path);
        let icon = if entry.is_dir {
            Icon::new(if expanded {
                gpui_kit::assets::IconName::FolderOpen
            } else {
                gpui_kit::assets::IconName::Folder
            })
            .text_color(theme.info)
        } else {
            Icon::new(crate::file_icons::icon(&entry.path))
                .text_color(crate::file_icons::color(&entry.path, theme))
        };
        let chevron = if entry.is_dir {
            Icon::new(if expanded {
                gpui_kit::assets::IconName::ChevronDown
            } else {
                gpui_kit::assets::IconName::ChevronRight
            })
            .size_3()
            .text_color(theme.muted_foreground)
            .into_any_element()
        } else {
            div().size_3().into_any_element()
        };
        let extra = crate::themes::extra(cx);
        let git_state = self.git_states.get(&entry.path).copied();
        let text_color = match git_state {
            Some(state) => extra.git(state),
            None if entry.ignored => extra.git_ignored,
            None => theme.foreground,
        };
        let path = entry.path.clone();
        let is_dir = entry.is_dir;
        let is_root = entry.depth == 0;

        h_flex()
            .id(SharedString::from(entry.path.to_string_lossy().to_string()))
            .h(px(24.))
            .w_full()
            .pl(px(6. + entry.depth as f32 * 14.))
            .pr_2()
            .gap_1()
            .text_sm()
            .text_color(text_color)
            .when(selected, |this| {
                this.bg(if focused {
                    theme.list_active
                } else {
                    theme.list_hover
                })
            })
            .hover(|this| this.bg(theme.list_hover))
            .child(chevron)
            .child(icon.size_4())
            .child(
                div()
                    .truncate()
                    .when(is_root, |this| this.font_weight(FontWeight::SEMIBOLD))
                    .child(entry.name.clone()),
            )
            .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                window.focus(&this.focus_handle, cx);
                if event.click_count() >= 2 || this.entries.get(ix).is_some_and(|e| e.is_dir) {
                    this.activate(ix, cx);
                } else {
                    this.selected = this.entries.get(ix).map(|e| e.path.clone());
                    cx.notify();
                }
            }))
            .context_menu({
                let panel = cx.entity().downgrade();
                move |menu, window, cx| {
                    let item = |label: &'static str, f: MenuAction| {
                        let panel = panel.clone();
                        let f = std::rc::Rc::new(f);
                        PopupMenuItem::new(label).on_click(move |_, window, cx| {
                            let f = f.clone();
                            _ = panel.update(cx, |this, cx| f(this, window, cx));
                        })
                    };
                    let p = path.clone();
                    let mut menu = menu
                        .item(item("New File…", {
                            let p = p.clone();
                            Box::new(move |this, window, cx| this.new_file(p.clone(), window, cx))
                        }))
                        .item(item("New Folder…", {
                            let p = p.clone();
                            Box::new(move |this, window, cx| this.new_folder(p.clone(), window, cx))
                        }))
                        .separator();
                    if !is_root {
                        menu = menu
                            .item(item("Rename…   Shift+F6", {
                                let p = p.clone();
                                Box::new(move |this, window, cx| {
                                    this.prompt_rename(p.clone(), window, cx)
                                })
                            }))
                            .item(item("Delete…   Delete", {
                                let p = p.clone();
                                Box::new(move |this, window, cx| {
                                    this.confirm_delete(p.clone(), window, cx)
                                })
                            }))
                            .separator();
                    }
                    menu = menu
                        .item(item("Copy Path", {
                            let p = p.clone();
                            Box::new(move |_, _, cx| {
                                cx.write_to_clipboard(ClipboardItem::new_string(
                                    p.display().to_string(),
                                ))
                            })
                        }))
                        .item(item("Copy Relative Path", {
                            let p = p.clone();
                            Box::new(move |this, _, cx| {
                                let rel = p.strip_prefix(&this.root).unwrap_or(&p);
                                cx.write_to_clipboard(ClipboardItem::new_string(
                                    rel.display().to_string(),
                                ))
                            })
                        }))
                        .separator();
                    if !is_dir && crate::web_preview::is_web_page(&p) {
                        menu = menu
                            .item(item("Preview in Browser   Alt+F2", {
                                let p = p.clone();
                                Box::new(move |_, _, cx| {
                                    cx.emit(ProjectPanelEvent::OpenInBrowser(p.clone(), true))
                                })
                            }))
                            .item(item("Open in Browser", {
                                let p = p.clone();
                                Box::new(move |_, _, cx| {
                                    cx.emit(ProjectPanelEvent::OpenInBrowser(p.clone(), false))
                                })
                            }))
                            .separator();
                    }
                    menu = menu
                        .item(item("Open in Terminal", {
                            let p = p.clone();
                            Box::new(move |_, _, cx| {
                                cx.emit(ProjectPanelEvent::OpenTerminal(Self::target_dir(&p)))
                            })
                        }))
                        .item(item("Find in Folder…", {
                            let p = p.clone();
                            Box::new(move |_, _, cx| {
                                cx.emit(ProjectPanelEvent::FindInFolder(Self::target_dir(&p)))
                            })
                        }))
                        .item(item("Open in File Manager", {
                            let p = p.clone();
                            Box::new(move |_, _, cx| {
                                let dir = if is_dir {
                                    p.clone()
                                } else {
                                    Self::target_dir(&p)
                                };
                                cx.open_with_system(&dir);
                            })
                        }))
                        .separator();
                    if !is_dir {
                        menu = menu
                            .item(item("Reformat File   Ctrl+Alt+L", {
                                let p = p.clone();
                                Box::new(move |_, _, cx| {
                                    cx.emit(ProjectPanelEvent::Reformat(p.clone()))
                                })
                            }))
                            .item(item("Show Changes (Git Diff)", {
                                let p = p.clone();
                                Box::new(move |_, _, cx| {
                                    cx.emit(ProjectPanelEvent::GitDiff(p.clone()))
                                })
                            }));
                    }
                    let gp = p.clone();
                    let git_panel = panel.clone();
                    menu.submenu("Git", window, cx, move |sub, _, _| {
                        let p = gp.clone();
                        let item = |label: &'static str, f: MenuAction| {
                            menu_entry(git_panel.clone(), label, f)
                        };
                        let mut sub = sub;
                        if !is_dir {
                            sub = sub
                                .item(item("Show Diff", {
                                    let p = p.clone();
                                    Box::new(move |_, _, cx| {
                                        cx.emit(ProjectPanelEvent::GitDiff(p.clone()))
                                    })
                                }))
                                .item(item("Annotate with Git Blame", {
                                    let p = p.clone();
                                    Box::new(move |_, _, cx| {
                                        cx.emit(ProjectPanelEvent::GitBlame(p.clone()))
                                    })
                                }));
                        }
                        sub.item(item("Show History", {
                            let p = p.clone();
                            Box::new(move |_, _, cx| {
                                cx.emit(ProjectPanelEvent::GitHistory(p.clone()))
                            })
                        }))
                        .separator()
                        .item(item("Rollback…", {
                            let p = p.clone();
                            Box::new(move |_, _, cx| {
                                cx.emit(ProjectPanelEvent::GitRollback(p.clone()))
                            })
                        }))
                        .item(item("Get from Branch…", {
                            let p = p.clone();
                            Box::new(move |_, _, cx| {
                                cx.emit(ProjectPanelEvent::GitGetFromBranch(p.clone()))
                            })
                        }))
                    })
                    .item(item("Local History…", {
                        let p = p.clone();
                        Box::new(move |_, _, cx| {
                            cx.emit(ProjectPanelEvent::LocalHistory(p.clone()))
                        })
                    }))
                }
            })
            .into_any_element()
    }
}

impl Render for ProjectPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let count = self.entries.len();
        let focused = self.focus_handle.contains_focused(window, cx);
        div()
            .id("project-panel")
            .key_context(CONTEXT)
            .track_focus(&self.focus_handle)
            .on_action(cx.listener(Self::select_next))
            .on_action(cx.listener(Self::select_previous))
            .on_action(cx.listener(Self::expand_selected))
            .on_action(cx.listener(Self::collapse_selected))
            .on_action(cx.listener(Self::open_selected))
            .on_action(cx.listener(Self::delete_selected))
            .on_action(cx.listener(Self::rename_selected))
            .size_full()
            .bg(cx.theme().sidebar)
            .child(crate::scrollbar::list(
                uniform_list(
                    "project-entries",
                    count,
                    cx.processor(move |this, range: std::ops::Range<usize>, _, cx| {
                        let mut items = Vec::with_capacity(range.len());
                        for ix in range {
                            if let Some(entry) = this.entries.get(ix).cloned() {
                                items.push(this.render_entry(ix, entry, focused, cx));
                            }
                        }
                        items
                    }),
                )
                .track_scroll(&self.scroll_handle)
                .size_full(),
                &self.scroll_handle,
            ))
    }
}

fn load_gitignore(root: &Path) -> Gitignore {
    let mut builder = GitignoreBuilder::new(root);
    builder.add(root.join(".gitignore"));
    builder.add(root.join(".git/info/exclude"));
    builder.build().unwrap_or_else(|_| Gitignore::empty())
}

fn delete_path(path: &Path) -> Result<(), String> {
    // Prefer the trash so a mistake can be undone.
    if let Ok(status) = std::process::Command::new("gio")
        .arg("trash")
        .arg(path)
        .status()
        && status.success()
    {
        return Ok(());
    }
    let result = if path.is_dir() {
        std::fs::remove_dir_all(path)
    } else {
        std::fs::remove_file(path)
    };
    result.map_err(|e| format!("Could not delete {}: {e}", path.display()))
}
