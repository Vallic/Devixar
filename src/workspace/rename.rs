//! Renaming where no language server can: the name at the caret, and what
//! refers to a renamed or moved file, found by text and chosen place by
//! place before anything changes ([`crate::text_rename`]).

use std::cell::RefCell;
use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};
use std::rc::Rc;

use gpui_kit::component::WindowExt as _;
use gpui_kit::*;

use super::Workspace;
use crate::search;
use crate::settings::Settings;
use crate::text_rename::{self, Finder, MAX_PLACES, Place};

/// The words of a dialog that lists places to change.
struct Wording {
    /// From the number of places ticked and of their files.
    title: Rc<dyn Fn(usize, usize) -> String>,
    description: String,
    ok: &'static str,
    cancel: &'static str,
    /// What the note after says was done, before the count:
    /// "Renamed “a” to “b”".
    done: String,
}

fn plural(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

fn shown_name(path: &Path) -> String {
    path.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default()
}

impl Workspace {
    /// Shift+F6 where no language server can rename: asks for the new name,
    /// then lists the places with the old one.
    pub(super) fn rename_by_text(
        &mut self,
        path: PathBuf,
        text: String,
        offset: usize,
        reason: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((name, variable)) = text_rename::name_at(&text, offset, &path) else {
            window.push_notification("Nothing to rename here.", cx);
            return;
        };
        let this = cx.entity().downgrade();
        let current = name.clone();
        search::prompt_text(
            format!("Rename “{name}”"),
            name,
            window,
            cx,
            move |mut new_name, window, cx| {
                // `$total` stays a variable.
                if current.starts_with('$') && !new_name.starts_with('$') {
                    new_name.insert(0, '$');
                }
                if new_name == current {
                    return true;
                }
                let (path, current, reason) = (path.clone(), current.clone(), reason.clone());
                _ = this.update(cx, |ws, cx| {
                    ws.find_for_rename(path, current, new_name, variable, reason, window, cx)
                });
                true
            },
        );
    }

    #[allow(clippy::too_many_arguments)]
    fn find_for_rename(
        &mut self,
        path: PathBuf,
        name: String,
        with: String,
        variable: bool,
        reason: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let finder = Finder::Symbol {
            name: name.clone(),
            with: with.clone(),
        };
        let found = finder.found();
        let open = self.open_texts(cx);
        let root = self.root.clone();
        let task = cx.background_spawn(async move {
            if variable {
                text_rename::find(&root, &finder, Some(&path), None, &open)
            } else {
                text_rename::find(&root, &finder, None, Some(&path), &open)
            }
        });
        self._background
            .push(cx.spawn_in(window, async move |this, cx| {
                let (places, more) = task.await;
                _ = this.update_in(cx, |ws, window, cx| {
                    if places.is_empty() {
                        window.push_notification(format!("No “{name}” found to rename."), cx);
                        return;
                    }
                    let mut description = if variable {
                        format!("{reason} These are the places of “{name}” in this file.")
                    } else {
                        format!(
                            "{reason} These are the places with the same name in the project's files, found as text: untick any that are something else."
                        )
                    };
                    if places.iter().any(|p| !p.likely) {
                        description.push_str(&format!(
                            " Variables named ${name} are listed but not ticked."
                        ));
                    }
                    let (old, new) = (name.clone(), with.clone());
                    let wording = Wording {
                        title: Rc::new(move |n, files| {
                            format!(
                                "Rename “{old}” to “{new}”: {} in {}",
                                plural(n, "place", "places"),
                                plural(files, "file", "files")
                            )
                        }),
                        description,
                        ok: "Rename",
                        cancel: "Cancel",
                        done: format!("Renamed “{name}” to “{with}”"),
                    };
                    ws.confirm_places(places, more, found, wording, window, cx);
                });
            }));
    }

    /// After a file or folder was renamed or moved and no language server
    /// changed what names it: lists the places with its old name or path,
    /// if there are any.
    pub(super) fn offer_reference_update(
        &mut self,
        from: PathBuf,
        to: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(finder) = Finder::file(&self.root, &from, &to, to.is_dir()) else {
            return;
        };
        let renamed = shown_name(&from) != shown_name(&to);
        let found = finder.found();
        let open = self.open_texts(cx);
        let root = self.root.clone();
        let rel = |p: &Path| search::shown_path(p.strip_prefix(&root).unwrap_or(p)).into_owned();
        let (old, new) = if renamed {
            (shown_name(&from), shown_name(&to))
        } else {
            (rel(&from), rel(&to))
        };
        let task = cx.background_spawn({
            let root = root.clone();
            async move { text_rename::find(&root, &finder, None, None, &open) }
        });
        self._background
            .push(cx.spawn_in(window, async move |this, cx| {
                let (places, more) = task.await;
                if places.is_empty() {
                    return;
                }
                _ = this.update_in(cx, |ws, window, cx| {
                    let what = if renamed { "name" } else { "path" };
                    let title_old = old.clone();
                    let wording = Wording {
                        title: Rc::new(move |n, files| {
                            format!(
                                "Update references to “{title_old}”: {} in {}",
                                plural(n, "place", "places"),
                                plural(files, "file", "files")
                            )
                        }),
                        description: format!(
                            "No language server changed what refers to it. These places have its old {what} as text, which becomes “{new}”: untick any that mean something else."
                        ),
                        ok: "Update",
                        cancel: "Skip",
                        done: format!("Updated the references to “{new}”"),
                    };
                    ws.confirm_places(places, more, found, wording, window, cx);
                });
            }));
    }

    /// The dialog that lists `places` to tick, and changes the ticked ones.
    fn confirm_places(
        &mut self,
        places: Vec<Place>,
        more: bool,
        found: String,
        wording: Wording,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let chosen = Rc::new(RefCell::new(
            places.iter().map(|p| p.likely).collect::<Vec<_>>(),
        ));
        let places = Rc::new(places);
        let scroll = UniformListScrollHandle::new();
        let this = cx.entity().downgrade();
        let mut description = wording.description.clone();
        let open = self.open_texts(cx);
        let in_tabs = places.iter().filter(|p| open.contains_key(&p.path)).count();
        let undo = crate::shortcuts::native_text("Ctrl+Z");
        description.push_str(&if in_tabs == places.len() {
            format!(" They change in their tab, where {undo} undoes it.")
        } else if in_tabs == 0 {
            " The files change on disk; their current content is kept in Local History.".into()
        } else {
            format!(
                " Open files change in their tab, where {undo} undoes it. The others change on disk; their current content is kept in Local History."
            )
        });
        if more {
            description.push_str(&format!(" Only the first {MAX_PLACES} places are listed."));
        }
        let wording = Rc::new(wording);
        let found = Rc::new(found);
        window.open_alert_dialog(cx, move |alert, _, cx| {
            let (ticked, files) = {
                let chosen = chosen.borrow();
                let ticked: Vec<&Place> = places
                    .iter()
                    .zip(chosen.iter())
                    .filter(|(_, on)| **on)
                    .map(|(p, _)| p)
                    .collect();
                let files = ticked.iter().map(|p| &p.path).collect::<HashSet<_>>().len();
                (ticked.len(), files)
            };
            let (all, picks, this, wording, found) = (
                places.clone(),
                chosen.clone(),
                this.clone(),
                wording.clone(),
                found.clone(),
            );
            alert
                .width(px(800.))
                .title((wording.title)(ticked, files))
                .description(description.clone())
                .child(text_rename::choices(
                    places.clone(),
                    chosen.clone(),
                    &scroll,
                    cx,
                ))
                .confirm()
                .ok_text(wording.ok)
                .cancel_text(wording.cancel)
                .on_ok(move |_, window, cx| {
                    let picked: Vec<Place> = all
                        .iter()
                        .zip(picks.borrow().iter())
                        .filter(|(_, on)| **on)
                        .map(|(p, _)| p.clone())
                        .collect();
                    if picked.is_empty() {
                        window.push_notification("No place is ticked.", cx);
                        return false;
                    }
                    let done = wording.done.clone();
                    _ = this.update(cx, |ws, cx| {
                        ws.apply_places(picked, &found, done, window, cx)
                    });
                    true
                })
        });
    }

    /// Changes `places`: in an open file's tab, where Ctrl+Z undoes it, else
    /// on disk, keeping the content before in Local History. A file that
    /// changed since its places were found is left as it is.
    fn apply_places(
        &mut self,
        places: Vec<Place>,
        found: &str,
        done: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut by_file: BTreeMap<PathBuf, Vec<Place>> = BTreeMap::new();
        for place in places {
            by_file.entry(place.path.clone()).or_default().push(place);
        }
        let open = self.open_texts(cx);
        let root = self.root.clone();
        let days = Settings::global(cx).local_history_days;
        let (mut files, mut count, mut failed, mut stale) = (0usize, 0usize, 0usize, 0usize);
        let mut on_disk = Vec::new();
        for (path, places) in by_file {
            let Some(text) = open.get(&path) else {
                on_disk.push((path, places));
                continue;
            };
            let list: Vec<&Place> = places.iter().collect();
            let new_text = (search::content_hash(text) == places[0].hash)
                .then(|| text_rename::apply(text, &list, found))
                .flatten();
            let Some(new_text) = new_text else {
                stale += 1;
                continue;
            };
            // What the tab had, edits not saved included.
            let crlf = self
                .editor
                .read(cx)
                .tabs()
                .iter()
                .find(|tab| tab.path == path)
                .is_some_and(|tab| tab.crlf);
            let kept = if crlf {
                text.replace('\n', "\r\n")
            } else {
                text.clone()
            };
            crate::local_history::record_bytes(&root, &path, kept.as_bytes(), days);
            let changed = self.editor.update(cx, |editor, cx| {
                editor.replace_in_open(&path, |_| Some(new_text.clone()), window, cx)
            });
            match changed {
                Some(true) => {
                    files += 1;
                    count += places.len();
                }
                Some(false) => {}
                None => failed += 1,
            }
        }
        let found = found.to_string();
        let days = days.max(1);
        let work = cx.background_spawn(async move {
            let (mut files, mut count, mut failed, mut stale) = (0usize, 0usize, 0usize, 0usize);
            for (path, places) in on_disk {
                let Some(text) = std::fs::read(&path)
                    .ok()
                    .and_then(|bytes| search::replaceable_text(bytes).ok())
                else {
                    failed += 1;
                    continue;
                };
                let list: Vec<&Place> = places.iter().collect();
                let new_text = (search::content_hash(&text) == places[0].hash)
                    .then(|| text_rename::apply(&text, &list, &found))
                    .flatten();
                let Some(new_text) = new_text else {
                    stale += 1;
                    continue;
                };
                crate::local_history::record_bytes(&root, &path, text.as_bytes(), days);
                if crate::safe_write::write(&path, new_text).is_err() {
                    failed += 1;
                    continue;
                }
                files += 1;
                count += places.len();
            }
            (files, count, failed, stale)
        });
        self._background
            .push(cx.spawn_in(window, async move |this, cx| {
                let (disk_files, disk_count, disk_failed, disk_stale) = work.await;
                _ = this.update_in(cx, |ws, window, cx| {
                    let (files, count, failed, stale) = (
                        files + disk_files,
                        count + disk_count,
                        failed + disk_failed,
                        stale + disk_stale,
                    );
                    let mut note = format!(
                        "{done}: {} in {}.",
                        plural(count, "place", "places"),
                        plural(files, "file", "files")
                    );
                    if failed > 0 {
                        note.push_str(&format!(
                            " {} could not be changed.",
                            plural(failed, "file", "files")
                        ));
                    }
                    if stale > 0 {
                        note.push_str(&format!(
                            " {} changed after the list was made and {} left as {}.",
                            plural(stale, "file", "files"),
                            if stale == 1 { "was" } else { "were" },
                            if stale == 1 { "it is" } else { "they are" },
                        ));
                    }
                    window.push_notification(note, cx);
                    ws.tree_search.update(cx, |search, cx| search.rerun(cx));
                });
            }));
    }
}
