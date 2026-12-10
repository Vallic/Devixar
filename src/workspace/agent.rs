//! The window's side of the Agent tool window ([`crate::agent_panel`]): the
//! files its agent reads and writes, through the open tabs; the changes it
//! asks about, over the editor for Accept or Reject; the places it names.

use std::path::Path;

use gpui_kit::*;

use super::ide::{Asker, Proposal};
use super::{RightTool, Workspace};

impl Workspace {
    /// `path` as the agent should read it: an open tab's text, unsaved
    /// changes and all, else the file's.
    pub(crate) fn agent_read(&self, path: &Path, cx: &App) -> Option<String> {
        let editor = self.editor.read(cx);
        if let Some(tab) = editor.tabs().iter().find(|tab| tab.path == path) {
            return Some(tab.text(cx));
        }
        std::fs::read_to_string(path).ok()
    }

    /// Writes `text` for the agent: into the open tab when there is one, as
    /// one edit Ctrl+Z undoes, and saved at once, for what reads the file
    /// next (a build, a test); else to the file, created if new.
    pub(crate) fn agent_write(
        &mut self,
        path: &Path,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let saved = self.editor.update(cx, |editor, cx| {
            editor.replace_and_save(path, text, window, cx)
        });
        match saved {
            Some(true) => Ok(()),
            Some(false) => Err(format!("Could not save {}", path.display())),
            None => {
                if let Some(dir) = path.parent() {
                    std::fs::create_dir_all(dir)
                        .map_err(|err| format!("Could not create {}: {err}", dir.display()))?;
                }
                crate::safe_write::write(path, text)
                    .map_err(|err| format!("Could not write {}: {err}", path.display()))
            }
        }
    }

    /// Shows the change the agent asks about over the editor, for Accept or
    /// Reject; question `key` waits on it.
    pub(crate) fn propose_agent_change(
        &mut self,
        name: &str,
        key: u64,
        path: &Path,
        old: Option<&str>,
        new: &str,
        cx: &mut Context<Self>,
    ) {
        let (old, new) = self.whole_change(path, old, new, cx);
        let proposal = Proposal::new(
            Asker::Acp {
                name: name.to_string(),
                key,
            },
            0,
            format!("acp-{key}"),
            path.to_path_buf(),
            old.as_deref(),
            new,
            cx,
        );
        self.show_proposal(proposal, cx);
    }

    /// Shows a change the agent made or proposed, to look at.
    pub(crate) fn show_agent_change(
        &mut self,
        name: &str,
        path: &Path,
        old: Option<&str>,
        new: &str,
        cx: &mut Context<Self>,
    ) {
        let (old, new) = self.whole_change(path, old, new, cx);
        let proposal = Proposal::new(
            Asker::View {
                name: name.to_string(),
            },
            0,
            "acp-view".to_string(),
            path.to_path_buf(),
            old.as_deref(),
            new,
            cx,
        );
        self.show_proposal_first(proposal, cx);
    }

    /// The agent's question `key` was answered, or is no more.
    pub(crate) fn end_agent_proposal(&mut self, key: u64, cx: &mut Context<Self>) {
        self.close_proposals(
            |p| matches!(&p.agent, Asker::Acp { key: k, .. } if *k == key),
            cx,
        );
    }

    /// Accept or Reject over the editor, for the agent's question `key`.
    pub(super) fn answer_agent_change(&mut self, key: u64, accept: bool, cx: &mut Context<Self>) {
        self.agent_panel
            .update(cx, |panel, cx| panel.answer_change(key, accept, cx));
    }

    /// Opens the Agent tool window, where the agent waits for an answer,
    /// without taking the keyboard from where it is.
    pub(crate) fn reveal_agent_panel(&mut self, cx: &mut Context<Self>) {
        if self.right != Some(RightTool::Agent) {
            self.right = Some(RightTool::Agent);
            cx.notify();
        }
    }

    /// Opens a file the agent names, at its line (1-based) when it gives one.
    pub(crate) fn open_agent_location(
        &mut self,
        path: &Path,
        line: Option<u32>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match line {
            Some(line) => self.open_at(path, line.saturating_sub(1), 0, window, cx),
            None => self.open_file(path, window, cx),
        }
    }

    /// The whole file before and after a change. Agents send either the
    /// whole text or just the part that changes; a part that occurs once in
    /// the file is put back in its place, so the diff shows where it goes.
    fn whole_change(
        &self,
        path: &Path,
        old: Option<&str>,
        new: &str,
        cx: &App,
    ) -> (Option<String>, String) {
        let Some(old) = old else {
            return (None, new.to_string());
        };
        match self.agent_read(path, cx) {
            Some(current)
                if current != old && !old.is_empty() && current.matches(old).count() == 1 =>
            {
                let whole = current.replacen(old, new, 1);
                (Some(current), whole)
            }
            _ => (Some(old.to_string()), new.to_string()),
        }
    }
}
