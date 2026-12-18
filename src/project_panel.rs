//! The Project tool window: a lazily loaded file tree. Rows can be
//! selected several at a time (Ctrl+click, Shift+click), copied, cut,
//! pasted and duplicated, and dragged onto a folder to move them; files
//! dropped from another app are copied in.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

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
        RenameSelected,
        ExtendNext,
        ExtendPrevious,
        SelectAllEntries,
        CopyFiles,
        CutFiles,
        PasteFiles,
        DuplicateFiles
    ]
);

const CONTEXT: &str = "ProjectPanel";

pub fn init(cx: &mut App) {
    crate::keymap::bind_built_in(
        cx,
        [
            KeyBinding::new("down", SelectNext, Some(CONTEXT)),
            KeyBinding::new("up", SelectPrevious, Some(CONTEXT)),
            KeyBinding::new("right", ExpandSelected, Some(CONTEXT)),
            KeyBinding::new("left", CollapseSelected, Some(CONTEXT)),
            KeyBinding::new("enter", OpenSelected, Some(CONTEXT)),
            KeyBinding::new("f4", OpenSelected, Some(CONTEXT)),
            KeyBinding::new("delete", DeleteSelected, Some(CONTEXT)),
            KeyBinding::new("shift-f6", RenameSelected, Some(CONTEXT)),
            KeyBinding::new("shift-down", ExtendNext, Some(CONTEXT)),
            KeyBinding::new("shift-up", ExtendPrevious, Some(CONTEXT)),
        ],
    );
    crate::keymap::bind_built_in(
        cx,
        [
            KeyBinding::new("ctrl-a", SelectAllEntries, Some(CONTEXT)),
            KeyBinding::new("ctrl-c", CopyFiles, Some(CONTEXT)),
            KeyBinding::new("ctrl-x", CutFiles, Some(CONTEXT)),
            KeyBinding::new("ctrl-v", PasteFiles, Some(CONTEXT)),
            KeyBinding::new("ctrl-d", DuplicateFiles, Some(CONTEXT)),
        ],
    );
}

/// Files copied or cut in the tree, as the clipboard carries them next to
/// their paths as text.
#[derive(Serialize, Deserialize)]
struct FileClip {
    paths: Vec<PathBuf>,
    cut: bool,
}

/// What was cut last, in any window. The clipboard keeps only the paths on
/// X11, not whether they were cut: a paste of these same paths moves them.
#[derive(Default)]
struct CutPaths(Vec<PathBuf>);

impl Global for CutPaths {}

/// A row being dragged.
#[derive(Clone)]
pub struct DraggedEntry {
    path: PathBuf,
}

impl DraggedEntry {
    pub fn path(&self) -> &Path {
        &self.path
    }
}

/// What follows the pointer while dragging: the name, or how many rows.
struct DragLabel(SharedString);

impl Render for DragLabel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        div()
            .px_2()
            .py_0p5()
            .rounded_md()
            .border_1()
            .border_color(theme.border)
            .bg(theme.popover)
            .text_sm()
            .text_color(theme.popover_foreground)
            .child(self.0.clone())
    }
}

/// Folders hidden from the tree.
const HIDDEN: &[&str] = &[".git"];

/// The most folders one row folds together; a link to a folder above
/// would fold forever.
const MAX_FOLDED: usize = 32;

#[derive(Clone)]
struct Entry {
    /// For a row of folded folders, the deepest one.
    path: PathBuf,
    name: SharedString,
    depth: usize,
    is_dir: bool,
    ignored: bool,
    /// For a row of folded folders (`src/main/java`), the first one.
    top: Option<PathBuf>,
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
    /// Rename or move a file or folder, which the workspace does: the
    /// language servers may change the imports that name it.
    Rename {
        from: PathBuf,
        to: PathBuf,
        /// When no language server changes what names it, offer the
        /// places that name it as text: for one file, not for many moved.
        references: bool,
    },
    GitHistory(PathBuf),
    GitDiff(PathBuf),
    /// Undo the uncommitted changes of a file or folder.
    GitRollback(PathBuf),
    /// Replace a file or folder with its version on another branch.
    GitGetFromBranch(PathBuf),
    GitBlame(PathBuf),
    /// Resolve the merge conflicts of a file, or of the first one in a
    /// folder.
    GitResolve(PathBuf),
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
    /// The row the keyboard is on.
    selected: Option<PathBuf>,
    /// The rows selected, the keyboard's too, when there is more than one.
    marked: HashSet<PathBuf>,
    /// Where a Shift+click or Shift+Up/Down range starts.
    anchor: Option<PathBuf>,
    /// Rows cut to the clipboard, drawn faded until pasted.
    cut: HashSet<PathBuf>,
    gitignore: Gitignore,
    /// Git state of changed files and the folders above them.
    git_states: HashMap<PathBuf, crate::git::FileState>,
    /// Folders that only hold one folder share a row.
    compact: bool,
    /// Each folder's only child folder, when it has nothing else.
    only_child: HashMap<PathBuf, Option<PathBuf>>,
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
            compact: crate::settings::Settings::global(cx).compact_folders,
            only_child: HashMap::new(),
            root: root.clone(),
            children: HashMap::new(),
            expanded: HashSet::new(),
            entries: Vec::new(),
            selected: None,
            marked: HashSet::new(),
            anchor: None,
            cut: HashSet::new(),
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

    /// Folds folders that only hold one folder into one row, or stops.
    pub fn set_compact(&mut self, compact: bool, cx: &mut Context<Self>) {
        if self.compact != compact {
            self.compact = compact;
            self.rebuild();
            cx.notify();
        }
    }

    /// Re-reads the folders the tree shows; called when files change on disk.
    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        self.gitignore = load_gitignore(&self.root);
        self.children.clear();
        self.only_child.clear();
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
            if let Some(parent) = path.parent() {
                changed |= self.children.remove(parent).is_some();
                changed |= self.only_child.remove(parent).is_some();
            }
            changed |= self.children.remove(path).is_some();
            changed |= self.only_child.remove(path).is_some();
        }
        if changed {
            self.expanded.retain(|p| p.is_dir());
            self.rebuild();
            cx.notify();
        }
    }

    /// Expands the folders above `path` and selects it.
    pub fn reveal(&mut self, path: &Path, cx: &mut Context<Self>) {
        self.show(path, ScrollStrategy::Center, cx);
    }

    /// Selects the file of the tab that became active, when the tree
    /// follows the editor: quietly, and nothing when it is selected already.
    pub fn follow(&mut self, path: &Path, cx: &mut Context<Self>) {
        if self.selected.as_deref() == Some(path) && self.selected_index().is_some() {
            return;
        }
        self.show(path, ScrollStrategy::Nearest, cx);
    }

    fn show(&mut self, path: &Path, scroll: ScrollStrategy, cx: &mut Context<Self>) {
        if !path.starts_with(&self.root) {
            return;
        }
        let mut opened = false;
        let mut dir = path.parent();
        while let Some(d) = dir {
            if !d.starts_with(&self.root) {
                break;
            }
            opened |= self.expanded.insert(d.to_path_buf());
            dir = d.parent();
        }
        if opened {
            self.rebuild();
        }
        self.set_lead(Some(path.to_path_buf()));
        if let Some(ix) = self.selected_index() {
            self.scroll_handle.scroll_to_item(ix, scroll);
        }
        cx.notify();
    }

    /// One row selected, and nothing else.
    fn set_lead(&mut self, path: Option<PathBuf>) {
        self.marked.clear();
        self.anchor.clone_from(&path);
        self.selected = path;
    }

    fn select_path(&mut self, path: Option<PathBuf>) {
        self.set_lead(path);
        if let Some(ix) = self.selected_index() {
            self.scroll_handle
                .scroll_to_item(ix, ScrollStrategy::Center);
        }
    }

    fn is_selected(&self, path: &Path) -> bool {
        self.selected.as_deref() == Some(path) || self.marked.contains(path)
    }

    /// The selected rows, in the tree's order.
    fn selection(&self) -> Vec<PathBuf> {
        if self.marked.is_empty() {
            return self.selected.iter().cloned().collect();
        }
        self.entries
            .iter()
            .filter(|e| self.marked.contains(&e.path))
            .map(|e| e.path.clone())
            .collect()
    }

    /// What a menu or a drag on `row` acts on: the selection when the row
    /// is part of it, else the row.
    fn targets(&self, row: &Path) -> Vec<PathBuf> {
        if self.marked.contains(row) {
            self.selection()
        } else {
            vec![row.to_path_buf()]
        }
    }

    /// Ctrl+click: the row joins the selection, or leaves it.
    fn toggle_mark(&mut self, ix: usize) {
        let Some(path) = self.entries.get(ix).map(|e| e.path.clone()) else {
            return;
        };
        if self.marked.is_empty()
            && let Some(lead) = &self.selected
        {
            self.marked.insert(lead.clone());
        }
        if self.marked.remove(&path) {
            if self.selected.as_ref() == Some(&path) {
                self.selected = self.selection().last().cloned();
            }
        } else {
            self.marked.insert(path.clone());
            self.selected = Some(path.clone());
        }
        self.anchor = Some(path);
        if self.marked.len() <= 1 {
            self.marked.clear();
        }
    }

    /// Shift+click and Shift+Up/Down: the rows from the anchor to `ix`.
    fn select_range(&mut self, ix: usize) {
        let Some(path) = self.entries.get(ix).map(|e| e.path.clone()) else {
            return;
        };
        let start = self
            .anchor
            .as_ref()
            .and_then(|a| self.entries.iter().position(|e| &e.path == a))
            .or_else(|| self.selected_index())
            .unwrap_or(ix);
        if self.anchor.is_none() {
            self.anchor = Some(self.entries[start].path.clone());
        }
        let (from, to) = (start.min(ix), start.max(ix));
        self.marked = self.entries[from..=to]
            .iter()
            .map(|e| e.path.clone())
            .collect();
        if self.marked.len() <= 1 {
            self.marked.clear();
        }
        self.selected = Some(path);
    }

    fn extend(&mut self, delta: isize, cx: &mut Context<Self>) {
        if self.entries.is_empty() {
            return;
        }
        let last = self.entries.len() as isize - 1;
        let ix = self
            .selected_index()
            .map_or(0, |ix| (ix as isize + delta).clamp(0, last) as usize);
        self.select_range(ix);
        self.scroll_handle
            .scroll_to_item(ix, ScrollStrategy::Nearest);
        cx.notify();
    }

    fn extend_next(&mut self, _: &ExtendNext, _: &mut Window, cx: &mut Context<Self>) {
        self.extend(1, cx);
    }

    fn extend_previous(&mut self, _: &ExtendPrevious, _: &mut Window, cx: &mut Context<Self>) {
        self.extend(-1, cx);
    }

    fn select_all(&mut self, _: &SelectAllEntries, _: &mut Window, cx: &mut Context<Self>) {
        // The project folder itself is not part of "all".
        self.marked = self
            .entries
            .iter()
            .skip(1)
            .map(|e| e.path.clone())
            .collect();
        if self.marked.len() <= 1 {
            self.marked.clear();
        }
        cx.notify();
    }

    fn selected_index(&self) -> Option<usize> {
        let selected = self.selected.as_ref()?;
        self.entries
            .iter()
            .position(|e| &e.path == selected)
            .or_else(|| {
                // A folder folded into a row with the folders below it.
                self.entries.iter().position(|e| {
                    e.top.as_ref().is_some_and(|top| {
                        selected.starts_with(top) && e.path.starts_with(selected)
                    })
                })
            })
    }

    /// The folder `dir` holds when it holds nothing but that one folder.
    fn only_dir_child(&mut self, dir: &Path) -> Option<PathBuf> {
        if let Some(known) = self.only_child.get(dir) {
            return known.clone();
        }
        let found = match self.children.get(dir) {
            Some(children) => match children.as_slice() {
                [(path, true)] => Some(path.clone()),
                _ => None,
            },
            None => read_only_dir_child(dir),
        }
        // A link is not followed: it may point back up.
        .filter(|path| !path.is_symlink());
        self.only_child.insert(dir.to_path_buf(), found.clone());
        found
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
                        // The entry's type comes with the folder's listing;
                        // only a link is followed to decide folder or file.
                        let is_dir = match e.file_type() {
                            Ok(kind) if kind.is_symlink() => path.is_dir(),
                            Ok(kind) => kind.is_dir(),
                            Err(_) => path.is_dir(),
                        };
                        (path, is_dir)
                    })
                    .collect()
            })
            .unwrap_or_default();
        // Folders first, then by name, case ignored: each name lowered once.
        children.sort_by_cached_key(|(path, is_dir)| {
            (
                !*is_dir,
                path.file_name().map(|n| n.to_string_lossy().to_lowercase()),
            )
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
            top: None,
        });
        if self.expanded.contains(&root) {
            self.push_children(&root, 1, false, &mut entries);
        }
        self.entries = entries;
        // Rows a collapsed folder hides leave the selection: Delete must
        // not act on what cannot be seen.
        if !self.marked.is_empty() {
            let shown: HashSet<&Path> = self.entries.iter().map(|e| e.path.as_path()).collect();
            self.marked.retain(|p| shown.contains(p.as_path()));
            if self.marked.len() <= 1 {
                self.marked.clear();
            }
        }
        if self
            .anchor
            .as_ref()
            .is_some_and(|a| !self.entries.iter().any(|e| &e.path == a))
        {
            self.anchor = None;
        }
    }

    fn push_children(
        &mut self,
        dir: &Path,
        depth: usize,
        parent_ignored: bool,
        entries: &mut Vec<Entry>,
    ) {
        for (path, is_dir) in self.read_children(dir) {
            let mut name = path
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_default();
            let (mut path, mut top) = (path, None);
            if is_dir && self.compact {
                let first = path.clone();
                for _ in 0..MAX_FOLDED {
                    let Some(child) = self.only_dir_child(&path) else {
                        break;
                    };
                    name.push('/');
                    name.push_str(&child.file_name().unwrap_or_default().to_string_lossy());
                    path = child;
                    top = Some(first.clone());
                }
            }
            let ignored = parent_ignored
                || self
                    .gitignore
                    .matched_path_or_any_parents(&path, is_dir)
                    .is_ignore();
            entries.push(Entry {
                path: path.clone(),
                name: name.into(),
                depth,
                is_dir,
                ignored,
                top,
            });
            if is_dir && self.expanded.contains(&path) {
                self.push_children(&path, depth + 1, ignored, entries);
            }
        }
    }

    fn toggle(&mut self, entry: &Entry, cx: &mut Context<Self>) {
        // A row of folded folders opens and closes all of them, so it keeps
        // its state when a folder in the middle gains a second child.
        let folders = folded(entry.top.as_deref(), &entry.path);
        if self.expanded.contains(&entry.path) {
            for folder in &folders {
                self.expanded.remove(folder);
            }
        } else {
            self.expanded.extend(folders);
        }
        self.rebuild();
        cx.notify();
    }

    fn activate(&mut self, ix: usize, cx: &mut Context<Self>) {
        let Some(entry) = self.entries.get(ix).cloned() else {
            return;
        };
        self.set_lead(Some(entry.path.clone()));
        if entry.is_dir {
            self.toggle(&entry, cx);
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
                self.toggle(&entry, cx);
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
                self.toggle(&entry, cx);
            } else if let Some(parent) = parent_row(&self.entries, ix) {
                // The row above, not the path's parent: that may be folded.
                self.select_path(Some(self.entries[parent].path.clone()));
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
        self.confirm_delete(self.selection(), window, cx);
    }

    fn rename_selected(&mut self, _: &RenameSelected, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(path) = self.selected.clone() {
            self.prompt_rename(path, window, cx);
        }
    }

    // ------------------------------------------------------- file operations

    /// Copy or Cut: the selected files go to the clipboard, as paths that
    /// paste as text elsewhere.
    fn clip(&mut self, paths: Vec<PathBuf>, cut: bool, cx: &mut Context<Self>) {
        let paths: Vec<PathBuf> = top_level(paths)
            .into_iter()
            .filter(|p| p != &self.root)
            .collect();
        if paths.is_empty() {
            return;
        }
        let text = paths
            .iter()
            .map(|p| p.display().to_string())
            .collect::<Vec<_>>()
            .join("\n");
        cx.write_to_clipboard(ClipboardItem::new_string_with_json_metadata(
            text,
            FileClip {
                paths: paths.clone(),
                cut,
            },
        ));
        cx.set_global(CutPaths(if cut { paths.clone() } else { Vec::new() }));
        self.cut = if cut {
            paths.into_iter().collect()
        } else {
            HashSet::new()
        };
        cx.notify();
    }

    fn copy_files(&mut self, _: &CopyFiles, _: &mut Window, cx: &mut Context<Self>) {
        self.clip(self.selection(), false, cx);
    }

    fn cut_files(&mut self, _: &CutFiles, _: &mut Window, cx: &mut Context<Self>) {
        self.clip(self.selection(), true, cx);
    }

    fn paste_files(&mut self, _: &PasteFiles, window: &mut Window, cx: &mut Context<Self>) {
        let dest = self
            .selected
            .as_deref()
            .map_or_else(|| self.root.clone(), Self::target_dir);
        self.paste_into(dest, window, cx);
    }

    fn paste_into(&mut self, dest: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        let Some((paths, cut)) = cx.read_from_clipboard().and_then(|item| clip_files(&item)) else {
            window.push_notification("The clipboard holds no files.", cx);
            return;
        };
        let cut = cut
            || cx
                .try_global::<CutPaths>()
                .is_some_and(|c| !c.0.is_empty() && c.0 == paths);
        self.transfer(paths, dest, cut, window, cx);
    }

    fn duplicate_files(&mut self, _: &DuplicateFiles, window: &mut Window, cx: &mut Context<Self>) {
        self.duplicate(self.selection(), window, cx);
    }

    /// Copies next to themselves: `a.txt` becomes `a copy.txt`.
    fn duplicate(&mut self, paths: Vec<PathBuf>, window: &mut Window, cx: &mut Context<Self>) {
        let mut jobs = Vec::new();
        for path in top_level(paths) {
            if path == self.root {
                continue;
            }
            let (Some(parent), Some(name)) = (path.parent(), path.file_name()) else {
                continue;
            };
            let to = free_name(parent, &name.to_string_lossy(), path.is_dir(), &|p| {
                p.exists() || jobs.iter().any(|(_, t): &(PathBuf, PathBuf)| t == p)
            });
            jobs.push((path, to));
        }
        self.copy_jobs(jobs, window, cx);
    }

    /// Paste, or a drop: copies `paths` into `dest`, or moves them there
    /// when they were cut.
    fn transfer(
        &mut self,
        paths: Vec<PathBuf>,
        dest: PathBuf,
        cut: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let paths = top_level(paths);
        if paths.iter().any(|p| dest.starts_with(p)) {
            window.push_notification("A folder cannot go into itself.", cx);
            return;
        }
        if cut {
            let (pairs, taken) = move_pairs(&paths, &dest);
            if let Some(name) = taken.first() {
                window.push_notification(
                    format!("“{name}” is in “{}” already.", self.shown(&dest)),
                    cx,
                );
                return;
            }
            // What is on the clipboard now is where the files went, to
            // paste as copies from there on.
            let moved: Vec<PathBuf> = pairs.iter().map(|(_, to)| to.clone()).collect();
            self.clip(moved, false, cx);
            self.move_paths(pairs, cx);
            return;
        }
        let mut jobs: Vec<(PathBuf, PathBuf)> = Vec::new();
        for path in paths {
            let Some(name) = path.file_name() else {
                continue;
            };
            let to = free_name(&dest, &name.to_string_lossy(), path.is_dir(), &|p| {
                p.exists() || jobs.iter().any(|(_, t)| t == p)
            });
            jobs.push((path, to));
        }
        self.copy_jobs(jobs, window, cx);
    }

    /// Copies in the background, then shows the first copy.
    fn copy_jobs(
        &mut self,
        jobs: Vec<(PathBuf, PathBuf)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if jobs.is_empty() {
            return;
        }
        let copies: Vec<PathBuf> = jobs.iter().map(|(_, to)| to.clone()).collect();
        cx.spawn_in(window, async move |this, cx| {
            let errors = cx
                .background_spawn(async move {
                    jobs.iter()
                        .filter_map(|(from, to)| {
                            copy_tree(from, to)
                                .err()
                                .map(|err| format!("Could not copy {}: {err}", from.display()))
                        })
                        .collect::<Vec<_>>()
                })
                .await;
            _ = this.update_in(cx, |panel, window, cx| {
                if let Some(err) = errors.first() {
                    window.push_notification(err.clone(), cx);
                }
                panel.refresh_paths(&copies, cx);
                if let Some(first) = copies.iter().find(|p| p.exists()) {
                    panel.reveal(first, cx);
                }
                cx.emit(ProjectPanelEvent::FilesChanged);
            });
        })
        .detach();
    }

    /// Moves go through the workspace, as a rename does: open tabs follow
    /// and language servers may fix the imports that name the files.
    fn move_paths(&mut self, pairs: Vec<(PathBuf, PathBuf)>, cx: &mut Context<Self>) {
        self.cut.clear();
        let references = pairs.len() == 1;
        for (from, to) in pairs {
            cx.emit(ProjectPanelEvent::Rename {
                from,
                to,
                references,
            });
        }
        cx.notify();
    }

    /// A drop of `dragged` on the row `row`, whose folder is `dest`.
    fn drop_entries(
        &mut self,
        dragged: &Path,
        row: &Path,
        dest: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let sources: Vec<PathBuf> = top_level(self.targets(dragged))
            .into_iter()
            .filter(|p| p != &self.root && valid_drop(p, &dest))
            .collect();
        if sources.is_empty() {
            // Let go where it started: a click that moved a little.
            if dragged == row {
                self.set_lead(Some(row.to_path_buf()));
                cx.notify();
            }
            return;
        }
        let (pairs, taken) = move_pairs(&sources, &dest);
        let to = self.shown(&dest);
        if let Some(name) = taken.first() {
            window.push_notification(format!("“{name}” is in “{to}” already."), cx);
            return;
        }
        let title = match pairs.as_slice() {
            [(from, _)] => format!(
                "Move “{}” to “{to}”?",
                from.file_name().unwrap_or_default().to_string_lossy()
            ),
            _ => format!("Move {} items to “{to}”?", pairs.len()),
        };
        let description =
            "Open files follow, and language servers may update the imports that name them.";
        let this = cx.entity().downgrade();
        let pairs = std::rc::Rc::new(pairs);
        window.open_alert_dialog(cx, move |alert, _, _| {
            let (this, pairs) = (this.clone(), pairs.clone());
            alert
                .title(title.clone())
                .description(description)
                .confirm()
                .ok_text("Move")
                .on_ok(move |_, _, cx| {
                    let pairs = pairs.to_vec();
                    _ = this.update(cx, |panel, cx| panel.move_paths(pairs, cx));
                    true
                })
        });
    }

    /// A folder as the dialogs name it: relative to the project.
    fn shown(&self, dir: &Path) -> String {
        if dir == self.root {
            return self
                .root
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_default();
        }
        dir.strip_prefix(&self.root)
            .unwrap_or(dir)
            .display()
            .to_string()
    }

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
            cx.emit(ProjectPanelEvent::Rename {
                from: path.clone(),
                to: target,
                references: true,
            });
            let _ = panel;
            Ok(())
        });
    }

    /// `from` was renamed to `to`: folders open under it stay open.
    pub fn renamed(&mut self, from: &Path, to: &Path, cx: &mut Context<Self>) {
        self.expanded = std::mem::take(&mut self.expanded)
            .into_iter()
            .map(|path| moved(&path, from, to).unwrap_or(path))
            .collect();
        self.refresh_paths(&[from.to_path_buf()], cx);
        self.after_change(to, cx);
        // Moved into a closed folder: open it, to show where it went.
        if to.exists() {
            self.reveal(to, cx);
        }
    }

    fn confirm_delete(&mut self, paths: Vec<PathBuf>, window: &mut Window, cx: &mut Context<Self>) {
        let paths: Vec<PathBuf> = top_level(paths)
            .into_iter()
            .filter(|p| p != &self.root)
            .collect();
        let name = |p: &Path| {
            p.file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_default()
        };
        let (title, description) = match paths.as_slice() {
            [] => return,
            [path] => (
                format!(
                    "Delete {} “{}”?",
                    if path.is_dir() { "folder" } else { "file" },
                    name(path)
                ),
                "It is moved to the trash.".to_string(),
            ),
            _ => {
                let mut names: Vec<String> = paths.iter().take(5).map(|p| name(p)).collect();
                if paths.len() > 5 {
                    names.push("…".into());
                }
                (
                    format!("Delete {} items?", paths.len()),
                    format!("{}. They are moved to the trash.", names.join(", ")),
                )
            }
        };
        let this = cx.entity().downgrade();
        let paths = std::rc::Rc::new(paths);
        window.open_alert_dialog(cx, move |alert, _, _| {
            let (paths, this) = (paths.clone(), this.clone());
            alert
                .title(title.clone())
                .description(description.clone())
                .confirm()
                .ok_text("Delete")
                .ok_variant(gpui_kit::component::button::ButtonVariant::Danger)
                .on_ok(move |_, window, cx| {
                    let mut kept = Vec::new();
                    for path in paths.iter() {
                        if let Err(err) = trash_path(path) {
                            kept.push((path.clone(), err));
                        }
                    }
                    let paths = paths.to_vec();
                    _ = this.update(cx, |panel, cx| panel.deleted(&paths, cx));
                    if !kept.is_empty() {
                        // Asked once this question has closed.
                        let this = this.clone();
                        window.defer(cx, move |window, cx| {
                            _ = this.update(cx, |panel, cx| {
                                panel.confirm_permanent_delete(kept, window, cx)
                            });
                        });
                    }
                    true
                })
        });
    }

    /// What could not go to the trash (none on its drive, say) may be
    /// deleted for good instead: asked, as that cannot be undone.
    fn confirm_permanent_delete(
        &mut self,
        kept: Vec<(PathBuf, String)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let names: Vec<String> = kept
            .iter()
            .take(5)
            .map(|(p, _)| format!("“{}”", p.file_name().unwrap_or_default().to_string_lossy()))
            .collect();
        let more = kept.len().saturating_sub(names.len());
        let title = if kept.len() == 1 {
            "Delete it for good?".to_string()
        } else {
            format!("Delete {} items for good?", kept.len())
        };
        let description = format!(
            "{}{} could not be moved to the trash: {}. Deleted now, {} cannot be brought back.",
            names.join(", "),
            if more > 0 {
                format!(" and {more} more")
            } else {
                String::new()
            },
            kept[0].1,
            if kept.len() == 1 { "it" } else { "they" },
        );
        let this = cx.entity().downgrade();
        let paths: std::rc::Rc<Vec<PathBuf>> =
            std::rc::Rc::new(kept.into_iter().map(|(p, _)| p).collect());
        window.open_alert_dialog(cx, move |alert, _, _| {
            let (paths, this) = (paths.clone(), this.clone());
            alert
                .title(title.clone())
                .description(description.clone())
                .confirm()
                .ok_text("Delete for Good")
                .ok_variant(gpui_kit::component::button::ButtonVariant::Danger)
                .on_ok(move |_, window, cx| {
                    let errors: Vec<String> = paths
                        .iter()
                        .filter_map(|path| delete_permanently(path).err())
                        .collect();
                    if let Some(err) = errors.first() {
                        window.push_notification(err.clone(), cx);
                    }
                    _ = this.update(cx, |panel, cx| panel.deleted(&paths, cx));
                    true
                })
        });
    }

    fn deleted(&mut self, paths: &[PathBuf], cx: &mut Context<Self>) {
        self.marked.clear();
        self.cut.retain(|p| p.exists());
        self.refresh_paths(paths, cx);
        if let Some(first) = paths.first() {
            self.after_change(first, cx);
        }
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
        let selected = self.is_selected(&entry.path);
        let faded = self.cut.contains(&entry.path);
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
        // Where a drop on this row goes: the folder, or the file's folder.
        let dest = if is_dir {
            path.clone()
        } else {
            path.parent()
                .map_or_else(|| self.root.clone(), Path::to_path_buf)
        };
        let drag_label: SharedString = if self.marked.contains(&path) {
            format!("{} items", self.marked.len()).into()
        } else {
            entry.name.clone()
        };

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
            .when(faded, |this| this.opacity(0.5))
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
                let modifiers = event.modifiers();
                if modifiers.secondary(cx) {
                    this.toggle_mark(ix);
                } else if modifiers.shift {
                    this.select_range(ix);
                } else if event.click_count() >= 2 || this.entries.get(ix).is_some_and(|e| e.is_dir)
                {
                    this.activate(ix, cx);
                } else {
                    this.set_lead(this.entries.get(ix).map(|e| e.path.clone()));
                }
                cx.notify();
            }))
            // A right click on a row outside the selection selects it, so
            // the menu acts on what is highlighted.
            .on_mouse_down(
                MouseButton::Right,
                cx.listener({
                    let path = path.clone();
                    move |this, _: &MouseDownEvent, window, cx| {
                        if !this.is_selected(&path) {
                            this.set_lead(Some(path.clone()));
                        }
                        window.focus(&this.focus_handle, cx);
                        cx.notify();
                    }
                }),
            )
            .when(!is_root, |row| {
                row.on_drag(DraggedEntry { path: path.clone() }, move |_, _, _, cx| {
                    let label = drag_label.clone();
                    cx.new(|_| DragLabel(label))
                })
            })
            .drag_over::<DraggedEntry>(|style, _, _, cx| style.bg(cx.theme().drop_target))
            .drag_over::<ExternalPaths>(|style, _, _, cx| style.bg(cx.theme().drop_target))
            .can_drop({
                let (row, dest) = (path.clone(), dest.clone());
                move |dragged, _, _| {
                    dragged
                        .downcast_ref::<DraggedEntry>()
                        .is_none_or(|d| d.path == row || valid_drop(&d.path, &dest))
                }
            })
            .on_drop(cx.listener({
                let (row, dest) = (path.clone(), dest.clone());
                move |this, dragged: &DraggedEntry, window, cx| {
                    this.drop_entries(&dragged.path.clone(), &row, dest.clone(), window, cx)
                }
            }))
            .on_drop(cx.listener({
                let dest = dest.clone();
                move |this, dropped: &ExternalPaths, window, cx| {
                    this.transfer(dropped.paths().to_vec(), dest.clone(), false, window, cx)
                }
            }))
            .context_menu({
                let panel = cx.entity().downgrade();
                move |menu, window, cx| {
                    use crate::shortcuts::menu_label;
                    let paste_label = menu_label("Paste", &PasteFiles, cx);
                    let cut_label = menu_label("Cut", &CutFiles, cx);
                    let copy_label = menu_label("Copy", &CopyFiles, cx);
                    let duplicate_label = menu_label("Duplicate", &DuplicateFiles, cx);
                    let browser_label = menu_label(
                        "Preview in Browser",
                        &crate::workspace::PreviewInBrowser,
                        cx,
                    );
                    let format_label = menu_label("Reformat File", &crate::lsp::FormatDocument, cx);
                    let item = |label: &str, f: MenuAction| {
                        let panel = panel.clone();
                        let f = std::rc::Rc::new(f);
                        PopupMenuItem::new(label.to_string()).on_click(move |_, window, cx| {
                            let f = f.clone();
                            _ = panel.update(cx, |this, cx| f(this, window, cx));
                        })
                    };
                    let p = path.clone();
                    let targets = panel
                        .upgrade()
                        .map(|panel| panel.read(cx).targets(&p))
                        .unwrap_or_else(|| vec![p.clone()]);
                    let can_paste = cx
                        .read_from_clipboard()
                        .is_some_and(|item| clip_files(&item).is_some());
                    let paste = {
                        let dest = dest.clone();
                        item(
                            &paste_label,
                            Box::new(move |this, window, cx| {
                                this.paste_into(dest.clone(), window, cx)
                            }),
                        )
                        .disabled(!can_paste)
                    };
                    if targets.len() > 1 {
                        let all = |f: fn(
                            &mut ProjectPanel,
                            Vec<PathBuf>,
                            &mut Window,
                            &mut Context<ProjectPanel>,
                        )|
                         -> MenuAction {
                            let targets = targets.clone();
                            Box::new(move |this, window, cx| f(this, targets.clone(), window, cx))
                        };
                        let paths_text = |relative: bool| -> MenuAction {
                            let targets = targets.clone();
                            Box::new(move |this, _, cx| {
                                let text = targets
                                    .iter()
                                    .map(|p| {
                                        let p = if relative {
                                            p.strip_prefix(&this.root).unwrap_or(p)
                                        } else {
                                            p
                                        };
                                        p.display().to_string()
                                    })
                                    .collect::<Vec<_>>()
                                    .join("\n");
                                cx.write_to_clipboard(ClipboardItem::new_string(text));
                            })
                        };
                        return menu
                            .item(item(
                                &cut_label,
                                all(|this, t, _, cx| this.clip(t, true, cx)),
                            ))
                            .item(item(
                                &copy_label,
                                all(|this, t, _, cx| this.clip(t, false, cx)),
                            ))
                            .item(item(
                                &duplicate_label,
                                all(|this, t, window, cx| this.duplicate(t, window, cx)),
                            ))
                            .separator()
                            .item(item(
                                "Delete…   Delete",
                                all(|this, t, window, cx| this.confirm_delete(t, window, cx)),
                            ))
                            .separator()
                            .item(item("Copy Paths", paths_text(false)))
                            .item(item("Copy Relative Paths", paths_text(true)));
                    }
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
                                    this.confirm_delete(vec![p.clone()], window, cx)
                                })
                            }))
                            .separator()
                            .item(item(&cut_label, {
                                let p = p.clone();
                                Box::new(move |this, _, cx| this.clip(vec![p.clone()], true, cx))
                            }))
                            .item(item(&copy_label, {
                                let p = p.clone();
                                Box::new(move |this, _, cx| this.clip(vec![p.clone()], false, cx))
                            }))
                            .item(paste)
                            .item(item(&duplicate_label, {
                                let p = p.clone();
                                Box::new(move |this, window, cx| {
                                    this.duplicate(vec![p.clone()], window, cx)
                                })
                            }))
                            .separator();
                    } else {
                        menu = menu.item(paste).separator();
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
                            .item(item(&browser_label, {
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
                            .item(item(&format_label, {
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
                    let in_conflict = git_state == Some(crate::git::FileState::Conflict);
                    menu.submenu("Git", window, cx, move |sub, _, _| {
                        let p = gp.clone();
                        let item = |label: &'static str, f: MenuAction| {
                            menu_entry(git_panel.clone(), label, f)
                        };
                        let mut sub = sub;
                        if in_conflict {
                            sub = sub
                                .item(item("Resolve Conflicts…", {
                                    let p = p.clone();
                                    Box::new(move |_, _, cx| {
                                        cx.emit(ProjectPanelEvent::GitResolve(p.clone()))
                                    })
                                }))
                                .separator();
                        }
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
            .on_action(cx.listener(Self::extend_next))
            .on_action(cx.listener(Self::extend_previous))
            .on_action(cx.listener(Self::select_all))
            .on_action(cx.listener(Self::copy_files))
            .on_action(cx.listener(Self::cut_files))
            .on_action(cx.listener(Self::paste_files))
            .on_action(cx.listener(Self::duplicate_files))
            // A drop below the last row goes to the project folder.
            .on_drop(cx.listener(|this, dragged: &DraggedEntry, window, cx| {
                let root = this.root.clone();
                this.drop_entries(&dragged.path.clone(), &root, root.clone(), window, cx)
            }))
            .on_drop(cx.listener(|this, dropped: &ExternalPaths, window, cx| {
                let root = this.root.clone();
                this.transfer(dropped.paths().to_vec(), root, false, window, cx)
            }))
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

/// Moves `path` to the trash, where a mistake can be undone. A link goes,
/// what it leads to stays.
pub(crate) fn trash_path(path: &Path) -> Result<(), String> {
    #[allow(unused_mut)]
    let mut trash = trash::TrashContext::default();
    // Through Finder it would ask for permission to control it, and take a
    // second.
    #[cfg(target_os = "macos")]
    {
        use trash::macos::{DeleteMethod, TrashContextExtMacos as _};
        trash.set_delete_method(DeleteMethod::NsFileManager);
    }
    trash.delete(path).map_err(|err| trash_error(&err))
}

fn trash_error(err: &trash::Error) -> String {
    match err {
        trash::Error::Unknown { description } => description.clone(),
        trash::Error::Os { description, .. } => description.clone(),
        #[cfg(all(unix, not(target_os = "macos")))]
        trash::Error::FileSystem { path, source } => format!("{}: {source}", path.display()),
        other => other.to_string(),
    }
}

/// Deletes `path` for good: no trash.
pub(crate) fn delete_permanently(path: &Path) -> Result<(), String> {
    // A link to a folder goes as a file: what it leads to stays.
    let is_dir = std::fs::symlink_metadata(path).is_ok_and(|meta| meta.is_dir());
    let result = if is_dir {
        std::fs::remove_dir_all(path)
    } else {
        std::fs::remove_file(path)
    };
    result.map_err(|e| format!("Could not delete {}: {e}", path.display()))
}

/// The trash, or where there is none, deleted for good: for what Devixar
/// keeps itself (an extension's folder).
pub(crate) fn delete_path(path: &Path) -> Result<(), String> {
    trash_path(path).or_else(|_| delete_permanently(path))
}

/// `paths` without repeats and without those inside another of them.
fn top_level(paths: Vec<PathBuf>) -> Vec<PathBuf> {
    let mut unique: Vec<PathBuf> = Vec::with_capacity(paths.len());
    for path in paths {
        if !unique.contains(&path) {
            unique.push(path);
        }
    }
    unique
        .iter()
        .filter(|p| !unique.iter().any(|o| o != *p && p.starts_with(o)))
        .cloned()
        .collect()
}

/// A name in `dir` that is free: `name`, else `a copy.txt`, `a copy 2.txt`
/// and on. A folder's name keeps its dots: `jquery.ui copy`.
fn free_name(dir: &Path, name: &str, is_dir: bool, exists: &dyn Fn(&Path) -> bool) -> PathBuf {
    let first = dir.join(name);
    if !exists(&first) {
        return first;
    }
    // The extension starts at the first dot that does not start the name:
    // `x.tar.gz`, `.env`.
    let split = if is_dir {
        None
    } else {
        name.char_indices()
            .skip(1)
            .find(|(_, c)| *c == '.')
            .map(|(i, _)| i)
    };
    let (stem, ext) = split.map_or((name, ""), |i| name.split_at(i));
    (1..)
        .map(|n| {
            dir.join(if n == 1 {
                format!("{stem} copy{ext}")
            } else {
                format!("{stem} copy {n}{ext}")
            })
        })
        .find(|path| !exists(path))
        .expect("an unused name")
}

/// Copies a file or a folder with all it holds; links stay links on Unix.
/// Never overwrites: a folder that exists already is an error.
fn copy_tree(from: &Path, to: &Path) -> std::io::Result<()> {
    let meta = std::fs::symlink_metadata(from)?;
    if meta.file_type().is_symlink() {
        #[cfg(unix)]
        return std::os::unix::fs::symlink(std::fs::read_link(from)?, to);
        #[cfg(not(unix))]
        return std::fs::copy(from, to).map(|_| ());
    }
    if meta.is_dir() {
        std::fs::create_dir(to)?;
        for entry in std::fs::read_dir(from)? {
            let entry = entry?;
            copy_tree(&entry.path(), &to.join(entry.file_name()))?;
        }
        return Ok(());
    }
    if to.exists() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::AlreadyExists,
            "the name is taken",
        ));
    }
    std::fs::copy(from, to).map(|_| ())
}

/// Whether `src` can move into the folder `dest`: not into itself or a
/// folder in it, and not where it is already.
fn valid_drop(src: &Path, dest: &Path) -> bool {
    !dest.starts_with(src) && src.parent() != Some(dest)
}

/// Where each of `paths` goes when moved into `dest`, and the names that
/// are taken there. Those in `dest` already stay.
fn move_pairs(paths: &[PathBuf], dest: &Path) -> (Vec<(PathBuf, PathBuf)>, Vec<String>) {
    let (mut pairs, mut taken) = (Vec::new(), Vec::new());
    for path in paths {
        let Some(name) = path.file_name() else {
            continue;
        };
        if path.parent() == Some(dest) {
            continue;
        }
        let to = dest.join(name);
        if to.exists() {
            taken.push(name.to_string_lossy().to_string());
        } else {
            pairs.push((path.clone(), to));
        }
    }
    (pairs, taken)
}

/// Files on the clipboard: Devixar's own copy or cut, a file manager's
/// list, or text that is nothing but existing absolute paths or `file://`
/// addresses (what file managers on Linux offer to other apps).
fn clip_files(item: &ClipboardItem) -> Option<(Vec<PathBuf>, bool)> {
    let mut text = None;
    for entry in item.entries() {
        match entry {
            ClipboardEntry::ExternalPaths(paths) => return Some((paths.paths().to_vec(), false)),
            ClipboardEntry::String(string) => {
                if let Some(clip) = string.metadata_json::<FileClip>() {
                    return Some((clip.paths, clip.cut));
                }
                text.get_or_insert_with(|| string.text.clone());
            }
            _ => {}
        }
    }
    parse_paths(&text?, &|p| p.exists()).map(|paths| (paths, false))
}

fn parse_paths(text: &str, exists: &dyn Fn(&Path) -> bool) -> Option<Vec<PathBuf>> {
    let mut paths = Vec::new();
    for (ix, line) in text
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .enumerate()
    {
        // GNOME's copied-files format starts with what to do.
        if ix == 0 && matches!(line, "copy" | "cut") {
            continue;
        }
        let path = if line.starts_with("file://") {
            line.parse::<lsp_types::Uri>()
                .ok()
                .and_then(|uri| crate::lsp::uri_to_path(&uri))?
        } else {
            PathBuf::from(line)
        };
        if !path.is_absolute() || !exists(&path) {
            return None;
        }
        paths.push(path);
    }
    (!paths.is_empty()).then_some(paths)
}

/// Where `path` is after `from` was renamed to `to`: `None` when it is not
/// `from` or in it.
pub fn moved(path: &Path, from: &Path, to: &Path) -> Option<PathBuf> {
    let rest = path.strip_prefix(from).ok()?;
    Some(if rest.as_os_str().is_empty() {
        to.to_path_buf()
    } else {
        to.join(rest)
    })
}

/// The folder `dir` holds when it holds nothing else. Two names are enough
/// to know: a collapsed node_modules is not listed.
fn read_only_dir_child(dir: &Path) -> Option<PathBuf> {
    let mut entries = std::fs::read_dir(dir)
        .ok()?
        .flatten()
        .filter(|e| !HIDDEN.iter().any(|h| e.file_name() == *h));
    let first = entries.next()?;
    if entries.next().is_some() {
        return None;
    }
    let path = first.path();
    path.is_dir().then_some(path)
}

/// The folders a row stands for: `top` down to `tip`, or just `tip`.
fn folded(top: Option<&Path>, tip: &Path) -> Vec<PathBuf> {
    let Some(top) = top.filter(|top| tip.starts_with(top)) else {
        return vec![tip.to_path_buf()];
    };
    let mut folders: Vec<PathBuf> = tip
        .ancestors()
        .take_while(|dir| dir.starts_with(top))
        .map(Path::to_path_buf)
        .collect();
    folders.reverse();
    folders
}

/// The row of the folder that holds row `ix`: the nearest one above it
/// that is less deep.
fn parent_row(entries: &[Entry], ix: usize) -> Option<usize> {
    let depth = entries.get(ix)?.depth;
    entries[..ix].iter().rposition(|e| e.depth < depth)
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_folded_row_stands_for_its_folders() {
        use super::folded;
        use std::path::{Path, PathBuf};
        let tip = Path::new("/work/src/main/java");
        assert_eq!(
            folded(None, tip),
            vec![PathBuf::from("/work/src/main/java")]
        );
        assert_eq!(
            folded(Some(Path::new("/work/src")), tip),
            ["/work/src", "/work/src/main", "/work/src/main/java"].map(PathBuf::from)
        );
    }

    #[test]
    fn the_row_above_that_is_less_deep_holds_a_row() {
        use super::{Entry, parent_row};
        let row = |depth| Entry {
            path: Default::default(),
            name: Default::default(),
            depth,
            is_dir: true,
            ignored: false,
            top: None,
        };
        let rows = [row(0), row(1), row(2), row(2), row(1)];
        assert_eq!(parent_row(&rows, 3), Some(1));
        assert_eq!(parent_row(&rows, 4), Some(0));
        assert_eq!(parent_row(&rows, 0), None);
    }

    #[test]
    fn folders_with_one_folder_fold_and_others_do_not() {
        let dir = std::env::temp_dir().join(format!("devixar-fold-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("one/inner")).unwrap();
        std::fs::create_dir_all(dir.join("file/inner")).unwrap();
        std::fs::write(dir.join("file/readme.md"), "").unwrap();
        std::fs::create_dir_all(dir.join("git/.git")).unwrap();
        std::fs::create_dir_all(dir.join("git/src")).unwrap();
        std::fs::create_dir_all(dir.join("lone")).unwrap();
        std::fs::write(dir.join("lone/only.txt"), "").unwrap();
        let probe = |path: &str| super::read_only_dir_child(&dir.join(path));
        assert_eq!(probe("one"), Some(dir.join("one/inner")));
        assert_eq!(probe("file"), None);
        // .git is hidden from the tree, so src is the only child.
        assert_eq!(probe("git"), Some(dir.join("git/src")));
        assert_eq!(probe("lone"), None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn paths_follow_a_rename() {
        use super::moved;
        use std::path::{Path, PathBuf};
        let (from, to) = (Path::new("/work/src/old"), Path::new("/work/lib/new"));
        assert_eq!(moved(from, from, to), Some(PathBuf::from("/work/lib/new")));
        assert_eq!(
            moved(Path::new("/work/src/old/a/b.rs"), from, to),
            Some(PathBuf::from("/work/lib/new/a/b.rs"))
        );
        assert_eq!(moved(Path::new("/work/src/older/b.rs"), from, to), None);
        assert_eq!(moved(Path::new("/work/src"), from, to), None);
    }

    #[test]
    fn keeps_the_outermost_of_nested_paths() {
        use super::top_level;
        use std::path::PathBuf;
        let p = |s: &str| PathBuf::from(s);
        assert_eq!(
            top_level(vec![
                p("/w/src/a.rs"),
                p("/w/src"),
                p("/w/srcs"),
                p("/w/src"),
                p("/w/b")
            ]),
            [p("/w/src"), p("/w/srcs"), p("/w/b")]
        );
    }

    #[test]
    fn copies_get_free_names() {
        use super::free_name;
        use std::path::{Path, PathBuf};
        let dir = Path::new("/w");
        let taken = |names: &'static [&'static str]| {
            move |p: &Path| names.iter().any(|n| p == Path::new("/w").join(n))
        };
        let name = |n: &str, is_dir: bool, exists: &dyn Fn(&Path) -> bool| {
            free_name(dir, n, is_dir, exists)
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap()
        };
        assert_eq!(
            free_name(dir, "a.txt", false, &taken(&[])),
            PathBuf::from("/w/a.txt")
        );
        assert_eq!(name("a.txt", false, &taken(&["a.txt"])), "a copy.txt");
        assert_eq!(
            name("a.txt", false, &taken(&["a.txt", "a copy.txt"])),
            "a copy 2.txt"
        );
        assert_eq!(
            name("x.tar.gz", false, &taken(&["x.tar.gz"])),
            "x copy.tar.gz"
        );
        assert_eq!(name(".env", false, &taken(&[".env"])), ".env copy");
        assert_eq!(
            name("jquery.ui", true, &taken(&["jquery.ui"])),
            "jquery.ui copy"
        );
    }

    #[test]
    fn moves_go_somewhere_new() {
        use super::{move_pairs, valid_drop};
        use std::path::Path;
        let (src, a) = (Path::new("/w/src"), Path::new("/w/src/a.rs"));
        assert!(!valid_drop(src, src));
        assert!(!valid_drop(src, Path::new("/w/src/ui")));
        assert!(!valid_drop(a, src));
        assert!(valid_drop(a, Path::new("/w/srcs")));
        assert!(valid_drop(src, Path::new("/w/lib")));
        // A name taken in the folder stops the move; one there already stays.
        let dir = std::env::temp_dir().join(format!("devixar-move-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("to")).unwrap();
        std::fs::write(dir.join("to/b.rs"), "").unwrap();
        let (pairs, taken) = move_pairs(
            &[dir.join("a.rs"), dir.join("b.rs"), dir.join("to/c.rs")],
            &dir.join("to"),
        );
        assert_eq!(pairs, [(dir.join("a.rs"), dir.join("to/a.rs"))]);
        assert_eq!(taken, ["b.rs"]);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn reads_files_from_clipboard_text() {
        use super::{FileClip, clip_files, parse_paths};
        use gpui_kit::ClipboardItem;
        use std::path::{Path, PathBuf};
        // Absolute paths as the system writes them.
        #[cfg(not(windows))]
        let (w, a, b, url, elsewhere) = (
            "/w",
            "/w/a.rs",
            "/w/b c.rs",
            "file:///w/b%20c.rs",
            "/elsewhere/a.rs",
        );
        #[cfg(windows)]
        let (w, a, b, url, elsewhere) = (
            r"C:\w",
            r"C:\w\a.rs",
            r"C:\w\b c.rs",
            "file:///C:/w/b%20c.rs",
            r"C:\elsewhere\a.rs",
        );
        let exists = |p: &Path| p.starts_with(w);
        assert_eq!(
            parse_paths(&format!("{a}\r\n\n{b}\n"), &exists),
            Some(vec![PathBuf::from(a), PathBuf::from(b)])
        );
        assert_eq!(
            parse_paths(&format!("copy\n{url}"), &exists),
            Some(vec![PathBuf::from(b)])
        );
        // Text that is not only existing absolute paths is text.
        assert_eq!(parse_paths(&format!("{a}\nhello"), &exists), None);
        assert_eq!(parse_paths("w/a.rs", &exists), None);
        assert_eq!(parse_paths(elsewhere, &exists), None);
        assert_eq!(parse_paths("", &exists), None);
        let ours = ClipboardItem::new_string_with_json_metadata(
            "/nowhere/a.rs".into(),
            FileClip {
                paths: vec![PathBuf::from("/nowhere/a.rs")],
                cut: true,
            },
        );
        assert_eq!(
            clip_files(&ours),
            Some((vec![PathBuf::from("/nowhere/a.rs")], true))
        );
        assert_eq!(clip_files(&ClipboardItem::new_string("hello".into())), None);
    }

    #[test]
    fn copies_folders_without_overwriting() {
        use super::copy_tree;
        let dir = std::env::temp_dir().join(format!("devixar-copy-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("src/ui")).unwrap();
        std::fs::write(dir.join("src/ui/a.rs"), "fn a() {}").unwrap();
        std::fs::write(dir.join("b.rs"), "b").unwrap();
        copy_tree(&dir.join("src"), &dir.join("src copy")).unwrap();
        assert_eq!(
            std::fs::read_to_string(dir.join("src copy/ui/a.rs")).unwrap(),
            "fn a() {}"
        );
        assert!(copy_tree(&dir.join("src"), &dir.join("src copy")).is_err());
        assert!(copy_tree(&dir.join("b.rs"), &dir.join("src/ui/a.rs")).is_err());
        assert_eq!(
            std::fs::read_to_string(dir.join("src/ui/a.rs")).unwrap(),
            "fn a() {}"
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
