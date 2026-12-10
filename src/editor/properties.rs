//! What a tab's file is besides its text: the encoding it is stored in, its
//! line endings, its language, and the path it is saved at.

use std::path::Path;
use std::sync::Arc;

use gpui_kit::component::WindowExt as _;
use gpui_kit::component::input::TabSize;
use gpui_kit::component::text::TextViewState;
use gpui_kit::*;

use super::encoding::FileEncoding;
use super::{
    CopyPath, CopyReference, CopyRelativePath, EditorPane, EditorPaneEvent, Preview, PreviewLayout,
    Reading, SaveKind, load_file, titles,
};
use crate::code_style;
use crate::languages::{LanguageDef, Languages};
use crate::settings::Settings;

impl EditorPane {
    /// Copy Path: the active file's whole path.
    pub(super) fn on_copy_path(&mut self, _: &CopyPath, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(tab) = self.tabs.get(self.active) {
            cx.write_to_clipboard(ClipboardItem::new_string(tab.path.display().to_string()));
        }
    }

    /// Its path in the project.
    pub(super) fn on_copy_relative_path(
        &mut self,
        _: &CopyRelativePath,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(tab) = self.tabs.get(self.active) {
            let name = titles::reference(&self.root, &tab.path, None);
            cx.write_to_clipboard(ClipboardItem::new_string(name));
        }
    }

    /// Copy Reference: its path in the project and the caret's line, as an
    /// error message or a colleague would name the place.
    pub(super) fn on_copy_reference(
        &mut self,
        _: &CopyReference,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(tab) = self.tabs.get(self.active) {
            let line = (!tab.image_only).then(|| tab.state.read(cx).cursor_position().line + 1);
            let name = titles::reference(&self.root, &tab.path, line);
            cx.write_to_clipboard(ClipboardItem::new_string(name));
        }
    }

    /// The line endings the active file is saved with from now on.
    pub fn set_line_endings(&mut self, crlf: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tab) = self
            .tabs
            .get_mut(self.active)
            .filter(|tab| !tab.read_only && !tab.image_only && tab.crlf != crlf)
        else {
            return;
        };
        tab.crlf = crlf;
        tab.dirty = true;
        self.schedule_idle_save(window, cx);
        cx.notify();
    }

    /// Gives the active file the language `id`, or with `None` the one its
    /// name says.
    pub fn set_language(&mut self, id: Option<&str>, cx: &mut Context<Self>) {
        let ix = self.active;
        let Some(tab) = self.tabs.get(ix).filter(|tab| !tab.image_only) else {
            return;
        };
        let language = match id {
            Some(id) => match Languages::global(cx).get(id) {
                Some(language) => Some(language),
                None => return,
            },
            None => Languages::global(cx).for_path(&tab.path),
        };
        let (tab_id, path) = (tab.id, tab.path.clone());
        self.tabs[ix].language_chosen = id.is_some();
        self.retype(ix, language, cx);
        // To its language's server, like a file opened anew.
        cx.emit(EditorPaneEvent::Closed(path));
        cx.emit(EditorPaneEvent::Opened(tab_id));
    }

    /// Makes the tab a file of `language`: highlighting, code style, preview.
    pub(super) fn retype(
        &mut self,
        ix: usize,
        language: Option<Arc<LanguageDef>>,
        cx: &mut Context<Self>,
    ) {
        let settings = Settings::global(cx);
        let tab = &self.tabs[ix];
        let style = code_style::resolve(
            &tab.path,
            &self.root,
            language.as_deref(),
            &settings.code_style,
        );
        let hard_tabs = style.hard_tabs.unwrap_or(tab.hard_tabs);
        let tab_size = TabSize {
            tab_size: style.indent_size.unwrap_or(settings.tab_size),
            hard_tabs,
        };
        let grammar = match &language {
            Some(language) if !tab.large => language.grammar().to_string(),
            _ => "text".to_string(),
        };
        let markdown = language.as_ref().is_some_and(|l| l.id == "markdown");
        let tab = &mut self.tabs[ix];
        tab.state.update(cx, |state, cx| {
            state.set_highlighter(grammar, cx);
            state.set_tab_size(tab_size, cx);
        });
        tab.hard_tabs = hard_tabs;
        tab.style = style;
        tab.language = language;
        tab.marks_key = None;
        match (&tab.preview, markdown) {
            (Some(Preview::Markdown(_)), false) => {
                tab.preview = None;
                tab.layout = PreviewLayout::default();
            }
            (None, true) => {
                let text = tab.state.read(cx).value().clone();
                tab.preview = Some(Preview::Markdown(cx.new(|cx| {
                    TextViewState::markdown(&text, cx)
                        .scrollable(true)
                        .selectable(true)
                })));
            }
            _ => {}
        }
        cx.notify();
    }

    /// Reads the active file again, as text in `encoding`.
    pub fn reopen_with_encoding(
        &mut self,
        encoding: FileEncoding,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let ix = self.active;
        let Some(tab) = self.tabs.get(ix).filter(|tab| !tab.image_only) else {
            return;
        };
        if tab.dirty {
            window.push_notification(
                "Save the file first: reading it in another encoding drops what is not saved.",
                cx,
            );
            return;
        }
        let loaded = match load_file(&tab.path, Reading::As(encoding)) {
            Ok(loaded) => loaded,
            Err(err) => {
                window.push_notification(err, cx);
                return;
            }
        };
        let read_only = loaded.read_only;
        if read_only && !loaded.large {
            window.push_notification(
                format!(
                    "{} is not all text in {}: it is shown read-only.",
                    tab.file_name(),
                    encoding.name()
                ),
                cx,
            );
        }
        self.show_loaded(ix, loaded, window, cx);
        let tab = &mut self.tabs[ix];
        tab.read_only = read_only;
        tab.state
            .update(cx, |state, cx| state.set_readonly(read_only, cx));
        cx.notify();
    }

    /// Keeps the text and stores the active file in `encoding` from now on.
    pub fn save_with_encoding(
        &mut self,
        encoding: FileEncoding,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let ix = self.active;
        let Some(tab) = self.tabs.get(ix).filter(|tab| !tab.image_only) else {
            return;
        };
        if tab.read_only {
            window.push_notification(
                "This file is read-only here: read it in its encoding first.",
                cx,
            );
            return;
        }
        if let Err(missing) = encoding.encode(&tab.text(cx)) {
            window.push_notification(
                format!("“{missing}” cannot be written in {}.", encoding.name()),
                cx,
            );
            return;
        }
        let tab = &mut self.tabs[ix];
        tab.encoding = encoding;
        tab.dirty = true;
        self.save_tab(ix, SaveKind::Explicit, window, cx);
    }

    /// Saves the tab `id` at `new` and goes on editing it there. False when
    /// that could not be done; the reason is shown.
    pub fn save_as(
        &mut self,
        id: u64,
        new: &Path,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(ix) = self.tabs.iter().position(|tab| tab.id == id) else {
            return false;
        };
        let tab = &self.tabs[ix];
        if tab.image_only || tab.read_only {
            window.push_notification("This file is read-only here: copy it instead.", cx);
            return false;
        }
        let old = tab.path.clone();
        if new == old {
            self.save_tab(ix, SaveKind::Explicit, window, cx);
            return true;
        }
        // Another tab of the file to be written over would close: not with
        // edits of its own.
        let target = dunce::canonicalize(new).unwrap_or_else(|_| new.to_path_buf());
        if let Some(other) = self
            .tabs
            .iter()
            .find(|tab| tab.path == target && tab.id != id && tab.dirty)
        {
            window.push_notification(
                format!(
                    "{} is open with unsaved changes: save or close it first.",
                    other.file_name()
                ),
                cx,
            );
            return false;
        }
        self.apply_save_rules(ix, window, cx);
        let tab = &self.tabs[ix];
        let mut text = tab.text(cx);
        if tab.crlf {
            text = text.replace('\n', "\r\n");
        }
        let bytes = match tab.encoding.encode(&text) {
            Ok(bytes) => bytes,
            Err(missing) => {
                window.push_notification(
                    format!(
                        "“{missing}” cannot be written in {}. Click the encoding in the status bar to save in another.",
                        tab.encoding.name()
                    ),
                    cx,
                );
                return false;
            }
        };
        let written = new
            .parent()
            .map_or(Ok(()), std::fs::create_dir_all)
            .and_then(|()| crate::safe_write::write(new, bytes));
        if let Err(err) = written {
            window.push_notification(format!("Could not save {}: {err}", new.display()), cx);
            return false;
        }
        let new = dunce::canonicalize(new).unwrap_or_else(|_| new.to_path_buf());
        // A tab that shows the file just written over would be out of date.
        if let Some(other) = self
            .tabs
            .iter()
            .position(|tab| tab.path == new && tab.id != id)
        {
            self.tabs[other].dirty = false;
            self.remove_tab(other, window, cx);
        }
        let Some(ix) = self.tabs.iter().position(|tab| tab.id == id) else {
            return false;
        };
        let tab = &mut self.tabs[ix];
        tab.path = new.clone();
        tab.gutter.set_path(new.clone());
        tab.mtime = std::fs::metadata(&new).and_then(|m| m.modified()).ok();
        tab.dirty = false;
        tab.conflict = false;
        tab.deleted = false;
        let language = if tab.language_chosen {
            tab.language.clone()
        } else {
            Languages::global(cx).for_path(&new)
        };
        cx.emit(EditorPaneEvent::Closed(old.clone()));
        self.retype(ix, language, cx);
        self.set_active(ix, window, cx);
        cx.emit(EditorPaneEvent::Opened(id));
        cx.emit(EditorPaneEvent::Saved(id, SaveKind::Explicit));
        // A file without a name has one now: its stand-in goes.
        if crate::scratch::is_untitled(&old) {
            _ = std::fs::remove_file(&old);
            self.recent.retain(|path| path != &old);
            self.closed.retain(|path| path != &old);
            self.places.retain(|place| place.path != old);
        }
        cx.notify();
        true
    }
}
