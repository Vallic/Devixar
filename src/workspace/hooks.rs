//! The window's side of extension hooks and status items
//! ([`crate::hooks`]): hooks run on the editor's events, and each status
//! item's command runs every few minutes, its output in the status bar.

use std::time::Instant;

use gpui_kit::component::ActiveTheme as _;
use gpui_kit::component::input::RopeExt as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::Workspace;
use crate::hooks::{self, Event};

/// A status item and its latest output.
pub(crate) struct StatusItem {
    status: hooks::Status,
    text: Option<String>,
    /// A failure was reported: once is enough.
    reported: bool,
}

impl Workspace {
    /// Runs the hooks for `event` on tab `id`, or on the active tab.
    pub(crate) fn fire_hooks(&mut self, event: Event, id: Option<u64>, cx: &mut Context<Self>) {
        if !self.hooks.wants(event) {
            return;
        }
        let editor = self.editor.read(cx);
        let tab = match id {
            Some(id) => editor.tabs().iter().find(|t| t.id == id),
            None => editor.active_tab(),
        };
        let Some(tab) = tab.filter(|t| !t.image_only) else {
            return;
        };
        // What you type is an edit; a file reloaded from disk is not.
        if event == Event::Edit && !tab.dirty {
            return;
        }
        let due = self.hooks.due(event, &tab.path, Instant::now());
        if due.is_empty() {
            return;
        }
        let state = tab.state.read(cx);
        let position = state.cursor_position();
        let context = hooks::Context {
            event: Some(event),
            file: Some(tab.path.clone()),
            line: position.line + 1,
            column: position.character + 1,
            lines: state.text().lines_len(),
            language: tab
                .language
                .as_ref()
                .map(|l| l.id.clone())
                .unwrap_or_default(),
            root: self.root.clone(),
        };
        let runs: Vec<_> = due
            .into_iter()
            .map(|index| {
                let hook = self.hooks.hook(index);
                (
                    index,
                    hooks::command(&hook.def.command, &context, &hook.dir),
                )
            })
            .collect();
        for (index, command) in runs {
            cx.spawn(async move |this, cx| {
                let result = match command {
                    Ok(command) => cx
                        .background_spawn(hooks::run(command, hooks::TIMEOUT))
                        .await
                        .and_then(|outcome| {
                            if outcome.success {
                                Ok(())
                            } else {
                                Err(outcome.failure())
                            }
                        }),
                    Err(err) => Err(err),
                };
                _ = this.update(cx, |this, cx| this.hook_finished(index, result, cx));
            })
            .detach();
        }
    }

    fn hook_finished(&mut self, index: usize, result: Result<(), String>, cx: &mut Context<Self>) {
        let Some(err) = self.hooks.finished(index, result) else {
            return;
        };
        let hook = self.hooks.hook(index);
        let notice = hooks::failure_notice(
            format!("hook:{}:{index}", hook.extension),
            &hook.extension,
            "hook",
            &err,
            &hook.help,
        );
        self.notify_user(notice, cx);
    }

    /// Extensions were installed, turned on or off, or removed: their hooks,
    /// status items, tasks and languages change.
    pub(crate) fn extensions_changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.hooks = hooks::Hooks::new(&crate::extensions::Extensions::global(cx).hooks);
        self.start_status_items(cx);
        self.reload_tasks(cx);
        self.retype_files(window, cx);
        cx.notify();
    }

    /// Starts the extensions' status items, each running again every so
    /// often, in place of those running.
    pub(crate) fn start_status_items(&mut self, cx: &mut Context<Self>) {
        self.status_tasks.clear();
        self.status_items.clear();
        let statuses = crate::extensions::Extensions::global(cx).statuses.clone();
        for status in statuses {
            let index = self.status_items.len();
            let every = status.def.every();
            self.status_items.push(StatusItem {
                status,
                text: None,
                reported: false,
            });
            self.status_tasks.push(cx.spawn(async move |this, cx| {
                loop {
                    let Ok(command) = this.update(cx, |this, _| this.status_command(index)) else {
                        break;
                    };
                    let result = match command {
                        Ok(command) => {
                            cx.background_spawn(hooks::run(command, hooks::TIMEOUT))
                                .await
                        }
                        Err(err) => Err(err),
                    };
                    if this
                        .update(cx, |this, cx| this.status_finished(index, result, cx))
                        .is_err()
                    {
                        break;
                    }
                    cx.background_executor().timer(every).await;
                }
            }));
        }
    }

    fn status_command(&self, index: usize) -> Result<hooks::Command, String> {
        let status = &self.status_items[index].status;
        let context = hooks::Context {
            root: self.root.clone(),
            ..Default::default()
        };
        hooks::command(&status.def.command, &context, &status.dir)
    }

    fn status_finished(
        &mut self,
        index: usize,
        result: Result<hooks::Outcome, String>,
        cx: &mut Context<Self>,
    ) {
        let item = &mut self.status_items[index];
        let result = result.and_then(|outcome| {
            if outcome.success {
                Ok(outcome.first_line())
            } else {
                Err(outcome.failure())
            }
        });
        match result {
            Ok(text) => {
                if item.text != text {
                    item.text = text;
                    cx.notify();
                }
            }
            Err(err) => {
                log::warn!("{} status item failed: {err}", item.status.extension);
                if item.text.take().is_some() {
                    cx.notify();
                }
                if !item.reported {
                    item.reported = true;
                    let status = &item.status;
                    let notice = hooks::failure_notice(
                        format!("status:{}:{index}", status.extension),
                        &status.extension,
                        "status bar item",
                        &err,
                        &status.help,
                    );
                    self.notify_user(notice, cx);
                }
            }
        }
    }

    /// The status items that have something to show.
    pub(crate) fn status_item_elements(&self, cx: &App) -> Vec<AnyElement> {
        let theme = cx.theme();
        let hover = theme.foreground;
        self.status_items
            .iter()
            .enumerate()
            .filter_map(|(index, item)| {
                let text = item.text.clone()?;
                let def = &item.status.def;
                let tip = def
                    .tooltip
                    .clone()
                    .unwrap_or_else(|| item.status.extension.clone());
                let url = def.url.clone();
                Some(
                    div()
                        .id(("status-extension", index))
                        .tooltip(move |window, cx| {
                            gpui_kit::component::tooltip::Tooltip::new(tip.clone())
                                .build(window, cx)
                        })
                        .when_some(url, |this, url| {
                            this.cursor_pointer()
                                .hover(move |s| s.text_color(hover))
                                .on_click(move |_, _, cx| cx.open_url(&url))
                        })
                        .child(text)
                        .into_any_element(),
                )
            })
            .collect()
    }
}
