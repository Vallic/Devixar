//! What the keys beside the caret do that the editor widget leaves plain:
//! Home to the first character, Backspace through one level of indentation,
//! Enter continuing a comment or a list; and what the text shows around the
//! caret: the bracket that matches the one beside it, and the other places
//! its word is written.

use std::time::Duration;

use gpui_kit::component::ActiveTheme as _;
use gpui_kit::component::input::{
    Backspace, Enter, MoveHome, RangeDecoration, RangeDecorationStyle, RopeExt as _,
    SelectToStartOfLine,
};
use gpui_kit::*;

use super::scan::{self, Syntax};
use super::{
    AddCaretAbove, AddCaretBelow, EditorPane, EditorTab, GoToMatchingBracket, ScrollLineDown,
    ScrollLineUp, SelectPageDown, SelectPageUp, SmartBackspace, SmartEnter, SmartHome,
    SmartHomeSelect, edit_ops,
};
use crate::languages::LanguageDef;
use crate::settings::Settings;

/// Above this size Enter and the marks around the caret stay plain: they
/// read the whole text.
const SCAN_LIMIT: usize = 4 * 1024 * 1024;
/// No more places of a word than this are marked.
const OCCURRENCE_LIMIT: usize = 1000;

/// Whether `'…'` is a string in the language. Where it is one character or
/// a lifetime (and in prose, an apostrophe) it is not.
fn single_quote_strings(language: Option<&LanguageDef>) -> bool {
    language.is_some_and(|language| {
        !matches!(
            language.id.as_str(),
            "rust" | "c" | "cpp" | "java" | "kotlin" | "go" | "swift" | "haskell" | "markdown"
        )
    })
}

impl EditorPane {
    /// The active tab, when its text has one caret: the widget does not say
    /// how many there are, so what could have added one is remembered.
    fn one_caret(&self) -> Option<&EditorTab> {
        self.tabs
            .get(self.active)
            .filter(|tab| !tab.multi && !tab.image_only)
    }

    pub(super) fn on_smart_home(
        &mut self,
        _: &SmartHome,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.smart_home(false, window, cx);
    }

    pub(super) fn on_smart_home_select(
        &mut self,
        _: &SmartHomeSelect,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.smart_home(true, window, cx);
    }

    /// Home goes to the line's first character, and from there to its start.
    /// In a wrapped line Home is the widget's: to the start of the row.
    fn smart_home(&mut self, select: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tab) = self.one_caret().filter(|tab| !tab.soft_wrap) else {
            let plain: Box<dyn Action> = if select {
                Box::new(SelectToStartOfLine)
            } else {
                Box::new(MoveHome)
            };
            window.dispatch_action(plain, cx);
            return;
        };
        tab.state.update(cx, |state, cx| {
            let caret = state.cursor();
            let text = state.text();
            let row = text.offset_to_position(caret).line as usize;
            let start = text.line_start_offset(row);
            let line = text.slice_line(row).to_string();
            let target = start + edit_ops::smart_home(&line, (caret - start).min(line.len()));
            if !select {
                state.set_selected_range(target..target, cx);
                return;
            }
            // The end of the selection that stays where it is.
            let selected = state.selected_range();
            let anchor = if state.is_selection_reversed() {
                selected.end
            } else {
                selected.start
            };
            if target <= anchor {
                state.set_selected_range_with_direction(target..anchor, true, cx);
            } else {
                state.set_selected_range_with_direction(anchor..target, false, cx);
            }
        });
    }

    /// Backspace in a line's indentation goes back one level, not one space.
    pub(super) fn on_smart_backspace(
        &mut self,
        _: &SmartBackspace,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let width = Settings::global(cx).tab_size;
        let done = self
            .one_caret()
            .filter(|tab| !tab.read_only && !tab.hard_tabs)
            .is_some_and(|tab| {
                let width = tab.style.indent_size.unwrap_or(width).max(1);
                tab.state.update(cx, |state, cx| {
                    let selected = state.selected_range();
                    if !selected.is_empty() {
                        return false;
                    }
                    let caret = selected.start;
                    let text = state.text();
                    let row = text.offset_to_position(caret).line as usize;
                    let start = text.line_start_offset(row);
                    if caret < start + 2 {
                        return false;
                    }
                    let line = text.slice_line(row).to_string();
                    let Some(edit) =
                        edit_ops::backspace_unindent(&line, (caret - start).min(line.len()), width)
                    else {
                        return false;
                    };
                    state.set_selected_range(start + edit.range.start..start + edit.range.end, cx);
                    state.replace(edit.text, window, cx);
                    true
                })
            });
        if !done {
            window.dispatch_action(Box::new(Backspace), cx);
        }
    }

    /// Enter in a doc comment or a Markdown list starts the next line of it.
    pub(super) fn on_smart_enter(
        &mut self,
        _: &SmartEnter,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let done = self
            .one_caret()
            .filter(|tab| !tab.read_only)
            .is_some_and(|tab| {
                let language = tab.language.clone();
                tab.state.update(cx, |state, cx| {
                    // Enter in a list of completions or fixes picks one.
                    if state.completion_menu_state().open || state.code_action_menu_state().open {
                        return false;
                    }
                    let Some(edit) = enter_edit(state, language.as_deref()) else {
                        return false;
                    };
                    state.set_selected_range(edit.range.clone(), cx);
                    state.replace(edit.text, window, cx);
                    state.set_selected_range(edit.selection, cx);
                    true
                })
            });
        if !done {
            window.dispatch_action(
                Box::new(Enter {
                    secondary: false,
                    shift: false,
                }),
                cx,
            );
        }
    }

    /// To the bracket that matches the one beside the caret: in front of an
    /// opening one, behind a closing one, so that pressing again goes back.
    pub(super) fn on_go_to_matching_bracket(
        &mut self,
        _: &GoToMatchingBracket,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(tab) = self.tabs.get(self.active).filter(|tab| !tab.image_only) else {
            return;
        };
        let language = tab.language.clone();
        tab.state.update(cx, |state, cx| {
            if state.text().len() > SCAN_LIMIT {
                return;
            }
            let text = state.value();
            let syntax = Syntax {
                line_comment: language.as_ref().and_then(|l| l.line_comment.as_deref()),
                single_quote_strings: single_quote_strings(language.as_deref()),
            };
            if let Some((at, other)) = scan::matching_bracket(&text, state.cursor(), syntax) {
                let target = if other > at { other + 1 } else { other };
                state.set_selected_range(target..target, cx);
            }
        });
    }

    pub(super) fn on_add_caret_above(
        &mut self,
        _: &AddCaretAbove,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.add_caret(Box::new(gpui_kit::base::input::AddCursorAbove), window, cx);
    }

    pub(super) fn on_add_caret_below(
        &mut self,
        _: &AddCaretBelow,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.add_caret(Box::new(gpui_kit::base::input::AddCursorBelow), window, cx);
    }

    fn add_caret(&mut self, action: Box<dyn Action>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tab) = self.tabs.get_mut(self.active).filter(|tab| !tab.image_only) else {
            return;
        };
        tab.multi = true;
        let focus = tab.state.focus_handle(cx);
        if !focus.is_focused(window) {
            // From Find Action: the action goes to what has the keyboard.
            focus.focus(window, cx);
        }
        window.dispatch_action(action, cx);
    }

    pub(super) fn on_select_page_up(
        &mut self,
        _: &SelectPageUp,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.select_page(false, window, cx);
    }

    pub(super) fn on_select_page_down(
        &mut self,
        _: &SelectPageDown,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.select_page(true, window, cx);
    }

    /// Shift+PageUp and PageDown select a page: as many rows as are shown,
    /// each taken the way Shift+Up and Down take one, so the column, wrapped
    /// lines and several carets all keep working.
    fn select_page(&mut self, down: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tab) = self.tabs.get(self.active).filter(|tab| !tab.image_only) else {
            return;
        };
        let state = tab.state.read(cx);
        let Some(line_height) = state.line_height().filter(|height| *height > px(0.)) else {
            return;
        };
        let rows = ((state.input_bounds().size.height / line_height) as usize).clamp(1, 200);
        for _ in 0..rows {
            let step: Box<dyn Action> = if down {
                Box::new(gpui_kit::base::actions::SelectDown)
            } else {
                Box::new(gpui_kit::base::actions::SelectUp)
            };
            window.dispatch_action(step, cx);
        }
    }

    pub(super) fn on_scroll_line_up(
        &mut self,
        _: &ScrollLineUp,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.scroll_line(false, cx);
    }

    pub(super) fn on_scroll_line_down(
        &mut self,
        _: &ScrollLineDown,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.scroll_line(true, cx);
    }

    /// Ctrl+Up and Down move the view by a line and leave the caret.
    fn scroll_line(&mut self, down: bool, cx: &mut Context<Self>) {
        let Some(tab) = self.tabs.get(self.active).filter(|tab| !tab.image_only) else {
            return;
        };
        tab.state.update(cx, |state, cx| {
            if let Some(height) = state.line_height() {
                let height = f64::from(height);
                state.scroll_by_y_f64(if down { -height } else { height }, cx);
            }
        });
    }

    /// Escape takes the extra carets away, unless a popup is what it closes.
    pub(super) fn escape_pressed(&mut self, cx: &mut Context<Self>) {
        let Some(tab) = self.tabs.get_mut(self.active).filter(|tab| tab.multi) else {
            return;
        };
        let state = tab.state.read(cx);
        let popup = state.completion_menu_state().open
            || state.code_action_menu_state().open
            || state.hover_popover().is_some();
        if !popup {
            tab.multi = false;
        }
    }

    /// The caret of tab `id` moved or its text changed: after a pause, mark
    /// the bracket matching the one beside it and the other places its word
    /// (or what is selected) is written.
    pub(super) fn refresh_caret_marks(&mut self, id: u64, cx: &mut Context<Self>) {
        let occurrences = Settings::global(cx).highlight_occurrences;
        let Some(tab) = self.tabs.iter_mut().find(|tab| tab.id == id) else {
            return;
        };
        if tab.image_only || tab.large {
            return;
        }
        let (caret, selected, text) = {
            let state = tab.state.read(cx);
            (state.cursor(), state.selected_range(), state.text().clone())
        };
        let key = (caret, selected.clone(), tab.version);
        if tab.marks_key.as_ref() == Some(&key) {
            return;
        }
        tab.marks_key = Some(key);
        if text.len() > SCAN_LIMIT {
            return;
        }
        let version = tab.version;
        let line_comment = tab.language.as_ref().and_then(|l| l.line_comment.clone());
        let quotes = single_quote_strings(tab.language.as_deref());
        tab.marks_task = cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(70))
                .await;
            let marks = cx
                .background_spawn(async move {
                    let syntax = Syntax {
                        line_comment: line_comment.as_deref(),
                        single_quote_strings: quotes,
                    };
                    scan::caret_marks(
                        &text.to_string(),
                        caret,
                        selected,
                        syntax,
                        if occurrences { OCCURRENCE_LIMIT } else { 0 },
                    )
                })
                .await;
            _ = this.update(cx, |this, cx| {
                let Some(tab) = this
                    .tabs
                    .iter()
                    .find(|tab| tab.id == id && tab.version == version)
                else {
                    return;
                };
                let theme = cx.theme();
                let (frame, fill) = (theme.primary, theme.foreground.opacity(0.12));
                let mut decorations: Vec<RangeDecoration> = marks
                    .occurrences
                    .into_iter()
                    .map(|range| {
                        RangeDecoration::new(range)
                            .with_style(RangeDecorationStyle::Fill)
                            .with_color(fill)
                    })
                    .collect();
                if let Some((at, other)) = marks.brackets {
                    for bracket in [at, other] {
                        decorations.push(
                            RangeDecoration::new(bracket..bracket + 1)
                                .with_style(RangeDecorationStyle::Frame)
                                .with_color(frame),
                        );
                    }
                }
                tab.caret_marks.set(decorations, cx);
            });
        });
    }
}

/// What Enter writes at the caret of `state`, when it continues a comment
/// or a list. The line decides; the whole text is read only for a `/* */`
/// comment, which starts further up.
fn enter_edit(
    state: &super::EditorState,
    language: Option<&LanguageDef>,
) -> Option<edit_ops::Edit> {
    let language = language?;
    let selected = state.selected_range();
    if !selected.is_empty() {
        return None;
    }
    let caret = selected.start;
    let text = state.text();
    let row = text.offset_to_position(caret).line as usize;
    let start = text.line_start_offset(row);
    let line = text.slice_line(row).to_string();
    let at = (caret - start).min(line.len());
    let rest = line.trim_start();
    let block = language
        .block_comment
        .as_ref()
        .is_some_and(|(open, close)| open == "/*" && close == "*/");
    let rules = edit_ops::Continues {
        markdown: language.id == "markdown",
        line_comment: language.line_comment.as_deref(),
        block_comment: false,
    };
    if let Some(edit) = edit_ops::continue_on_enter(&line, at..at, &rules) {
        return Some(edit_ops::Edit {
            range: start + edit.range.start..start + edit.range.end,
            text: edit.text,
            selection: start + edit.selection.start..start + edit.selection.end,
        });
    }
    if !block || !(rest.starts_with("/*") || rest.starts_with('*')) || text.len() > SCAN_LIMIT {
        return None;
    }
    let rules = edit_ops::Continues {
        markdown: false,
        line_comment: None,
        block_comment: true,
    };
    edit_ops::continue_on_enter(&state.value(), caret..caret, &rules)
}
