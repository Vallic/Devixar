//! The split editor. The tabs stay one list; each tab is in one of two
//! groups, which are shown side by side or one above the other, each with
//! its own tab bar. A file has one tab, so a split shows two files.
//!
//! The free functions are the arithmetic of that, over the tabs' groups.

use std::path::{Path, PathBuf};

use gpui_kit::component::WindowExt as _;
use gpui_kit::*;

use super::{EditorPane, FocusOtherGroup, MoveTabToOtherGroup, SplitDown, SplitRight, Unsplit};

/// The tab after `active`, or before it, among those of its group, going
/// round at the ends.
pub fn step(groups: &[u8], active: usize, forward: bool) -> Option<usize> {
    let group = *groups.get(active)?;
    let members: Vec<usize> = (0..groups.len())
        .filter(|&ix| groups[ix] == group)
        .collect();
    let at = members.iter().position(|&ix| ix == active)?;
    let next = if forward {
        at + 1
    } else {
        at + members.len() - 1
    };
    Some(members[next % members.len()])
}

/// After tabs closed or moved: a split with an empty side is none, and
/// what is left is the first group. Returns whether the split stays.
pub fn settle(groups: &mut [u8], split: bool) -> bool {
    let stays = split && groups.contains(&0) && groups.contains(&1);
    if !stays {
        groups.fill(0);
    }
    stays
}

/// The tab `group` shows once the one it showed is gone: the one of the
/// group used last (`recency`: lower is later, `None` is never), else the
/// one nearest to index `near`.
pub fn successor(
    groups: &[u8],
    group: u8,
    recency: &[Option<usize>],
    near: usize,
) -> Option<usize> {
    let members = (0..groups.len()).filter(|&ix| groups[ix] == group);
    members
        .clone()
        .filter_map(|ix| recency.get(ix).copied().flatten().map(|rank| (rank, ix)))
        .min()
        .map(|(_, ix)| ix)
        .or_else(|| members.min_by_key(|&ix| ix.abs_diff(near)))
}

impl EditorPane {
    /// The group the active tab is in.
    pub(super) fn active_group(&self) -> u8 {
        self.tabs.get(self.active).map_or(0, |tab| tab.group)
    }

    pub(super) fn index_of(&self, id: u64) -> Option<usize> {
        self.tabs.iter().position(|tab| tab.id == id)
    }

    /// The tab `group` shows.
    pub(super) fn shown_tab(&self, group: u8) -> Option<usize> {
        self.index_of(self.shown[group as usize]?)
    }

    fn groups(&self) -> Vec<u8> {
        self.tabs.iter().map(|tab| tab.group).collect()
    }

    /// The tab for `group` to show when the one it showed is gone.
    pub(super) fn pick_for(&self, group: u8, near: usize) -> Option<u64> {
        let recency: Vec<Option<usize>> = self
            .tabs
            .iter()
            .map(|tab| self.recent.iter().position(|path| path == &tab.path))
            .collect();
        successor(&self.groups(), group, &recency, near).map(|ix| self.tabs[ix].id)
    }

    /// Next Tab and Previous Tab stay in the active group.
    pub(super) fn step_tab(&mut self, forward: bool, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(ix) = step(&self.groups(), self.active, forward) {
            self.switch_to(ix, window, cx);
        }
    }

    /// After tabs closed or moved: no split with an empty side, and each
    /// group shows one of its tabs.
    pub(super) fn settle_groups(&mut self) {
        let mut groups = self.groups();
        let first_empty = !groups.contains(&0);
        if !settle(&mut groups, self.split.is_some()) {
            if first_empty {
                self.shown[0] = self.shown[1];
            }
            self.shown[1] = None;
            self.split = None;
            for (tab, group) in self.tabs.iter_mut().zip(groups) {
                tab.group = group;
            }
        }
        for group in 0..2u8 {
            let shows = self
                .shown_tab(group)
                .is_some_and(|ix| self.tabs[ix].group == group);
            if !shows {
                self.shown[group as usize] = self.pick_for(group, 0);
            }
        }
    }

    /// A click in a group: the commands act on the tab it shows from now on.
    pub(super) fn activate_group(
        &mut self,
        group: u8,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(ix) = self.shown_tab(group)
            && ix != self.active
        {
            self.switch_to(ix, window, cx);
        }
    }

    /// Puts the tab `ix` into `group`, last in its bar, and goes to it.
    fn move_tab(&mut self, ix: usize, group: u8, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tab) = self.tabs.get(ix) else {
            return;
        };
        let (id, from) = (tab.id, tab.group);
        if from == group {
            return;
        }
        let mut tab = self.tabs.remove(ix);
        tab.group = group;
        self.tabs.push(tab);
        self.shown[group as usize] = Some(id);
        if self.shown[from as usize] == Some(id) {
            self.shown[from as usize] = self.pick_for(from, ix);
        }
        self.settle_groups();
        if let Some(ix) = self.index_of(id) {
            self.set_active(ix, window, cx);
        }
        cx.notify();
    }

    /// Split Right (`Axis::Horizontal`) and Split Down: the tab `ix` goes
    /// into a second group. An editor that is split already turns that way.
    pub fn split_tab(
        &mut self,
        ix: usize,
        axis: Axis,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.split.is_some() {
            self.split = Some(axis);
            cx.notify();
            return;
        }
        if self.tabs.len() < 2 {
            window.push_notification(
                "Open a second file first: a split shows two files, each once.",
                cx,
            );
            return;
        }
        self.split = Some(axis);
        self.move_tab(ix, 1, window, cx);
    }

    /// The tab `ix` goes to the other group; with one group, to a new one
    /// on the right.
    pub fn move_to_other_group(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        match (self.split, self.tabs.get(ix)) {
            (Some(_), Some(tab)) => self.move_tab(ix, 1 - tab.group, window, cx),
            (None, Some(_)) => self.split_tab(ix, Axis::Horizontal, window, cx),
            _ => {}
        }
    }

    /// One group again, with every tab.
    pub fn unsplit(&mut self, cx: &mut Context<Self>) {
        if self.split.take().is_none() {
            return;
        }
        let active = self.tabs.get(self.active).map(|tab| tab.id);
        self.settle_groups();
        self.shown[0] = active;
        cx.notify();
    }

    /// Opens `path` in the group beside the active one; with one group, in
    /// a new one on the right.
    pub fn open_beside(&mut self, path: &Path, window: &mut Window, cx: &mut Context<Self>) {
        let from = self.active_group();
        if self.open(path, window, cx).is_none() || self.tabs.len() < 2 {
            return;
        }
        if self.tabs[self.active].group == from {
            self.split.get_or_insert(Axis::Horizontal);
            self.move_tab(self.active, 1 - from, window, cx);
        }
    }

    /// For the session: which way the editor is split, the files of the
    /// second group, and the file the group without the keyboard shows.
    pub fn split_state(&self) -> (Option<String>, Vec<PathBuf>, Option<PathBuf>) {
        let Some(axis) = self.split else {
            return (None, Vec::new(), None);
        };
        let way = match axis {
            Axis::Horizontal => "right",
            Axis::Vertical => "down",
        };
        (
            Some(way.to_string()),
            self.tabs
                .iter()
                .filter(|tab| tab.group == 1)
                .map(|tab| tab.path.clone())
                .collect(),
            self.shown_tab(1 - self.active_group())
                .map(|ix| self.tabs[ix].path.clone()),
        )
    }

    /// Splits the editor as [`Self::split_state`] said, once the session's
    /// files are open and the active one is shown.
    pub fn restore_split(
        &mut self,
        way: Option<&str>,
        second: &[PathBuf],
        shown: Option<&Path>,
        cx: &mut Context<Self>,
    ) {
        let axis = match way {
            Some("right") => Axis::Horizontal,
            Some("down") => Axis::Vertical,
            _ => return,
        };
        for tab in &mut self.tabs {
            tab.group = second.contains(&tab.path) as u8;
        }
        self.split = Some(axis);
        self.shown = [None, None];
        if let Some(tab) = self.tabs.get(self.active) {
            self.shown[tab.group as usize] = Some(tab.id);
        }
        if let Some(tab) = self
            .tabs
            .iter()
            .find(|tab| Some(tab.path.as_path()) == shown)
            && self.shown[tab.group as usize].is_none()
        {
            self.shown[tab.group as usize] = Some(tab.id);
        }
        self.settle_groups();
        cx.notify();
    }

    pub(super) fn on_split_right(
        &mut self,
        _: &SplitRight,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.split_tab(self.active, Axis::Horizontal, window, cx);
    }

    pub(super) fn on_split_down(
        &mut self,
        _: &SplitDown,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.split_tab(self.active, Axis::Vertical, window, cx);
    }

    pub(super) fn on_move_tab_to_other_group(
        &mut self,
        _: &MoveTabToOtherGroup,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.move_to_other_group(self.active, window, cx);
    }

    pub(super) fn on_focus_other_group(
        &mut self,
        _: &FocusOtherGroup,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.split.is_some() {
            self.activate_group(1 - self.active_group(), window, cx);
        }
    }

    pub(super) fn on_unsplit(&mut self, _: &Unsplit, _: &mut Window, cx: &mut Context<Self>) {
        self.unsplit(cx);
    }
}

#[cfg(test)]
mod tests {
    use super::{settle, step, successor};

    #[test]
    fn steps_inside_the_group() {
        let groups = [0, 1, 0, 1, 0];
        assert_eq!(step(&groups, 0, true), Some(2));
        assert_eq!(step(&groups, 4, true), Some(0));
        assert_eq!(step(&groups, 0, false), Some(4));
        assert_eq!(step(&groups, 3, true), Some(1));
        assert_eq!(step(&groups, 1, false), Some(3));
        // Alone in its group, a tab is its own neighbour; no tab, no step.
        assert_eq!(step(&[0, 1], 1, true), Some(1));
        assert_eq!(step(&groups, 9, true), None);
        assert_eq!(step(&[], 0, true), None);
    }

    #[test]
    fn a_split_needs_both_sides() {
        let mut groups = [0, 1, 0];
        assert!(settle(&mut groups, true));
        assert_eq!(groups, [0, 1, 0]);
        // The second group emptied.
        let mut groups = [0, 0];
        assert!(!settle(&mut groups, true));
        // The first emptied: the second is the only one, so the first.
        let mut groups = [1, 1];
        assert!(!settle(&mut groups, true));
        assert_eq!(groups, [0, 0]);
        // Unsplit: every tab into the one group.
        let mut groups = [0, 1, 1];
        assert!(!settle(&mut groups, false));
        assert_eq!(groups, [0, 0, 0]);
        assert!(!settle(&mut [], true));
    }

    #[test]
    fn shows_the_tab_used_last_or_the_nearest() {
        let groups = [0, 1, 0, 1, 0];
        // Tab 4 was used after tab 0; tab 2 never.
        let recency = [Some(3), Some(0), None, None, Some(1)];
        assert_eq!(successor(&groups, 0, &recency, 2), Some(4));
        assert_eq!(successor(&groups, 1, &recency, 3), Some(1));
        // Nothing used yet: the neighbour.
        let never = [None; 5];
        assert_eq!(successor(&groups, 0, &never, 2), Some(2));
        assert_eq!(successor(&groups, 1, &never, 4), Some(3));
        assert_eq!(successor(&groups, 1, &never, 0), Some(1));
        assert_eq!(successor(&[0, 0], 1, &[None, None], 0), None);
    }
}
