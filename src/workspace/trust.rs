//! Restricted mode in a window: the trust prompt when an untrusted project
//! opens, the gate before what would run the project's code, and what
//! changes when the project is trusted ([`crate::trust`]).

use std::cell::Cell;
use std::rc::Rc;

use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::{ActiveTheme as _, Sizable as _, WindowExt as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::{Workspace, WorkspaceEvent};

impl Workspace {
    pub(crate) fn is_trusted(&self) -> bool {
        self.trusted
    }

    /// Asks whether to trust the project. `opening`: it was just opened, and
    /// can still be left unopened. `reason`: what was tried, which waits for
    /// the answer.
    pub(crate) fn ask_trust(
        &mut self,
        opening: bool,
        reason: Option<&'static str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let name = self.project_name().clone();
        let root = self.root.clone();
        let parent = crate::trust::suggested_parent(&root);
        let whole = Rc::new(Cell::new(false));
        let this = cx.entity().downgrade();
        let trust = {
            let whole = whole.clone();
            let parent = parent.clone();
            let this = this.clone();
            Rc::new(move |window: &mut Window, cx: &mut App| {
                let folder = match (&parent, whole.get()) {
                    (Some(parent), true) => parent.clone(),
                    _ => root.clone(),
                };
                if let Err(err) = crate::trust::trust(&folder) {
                    window.push_notification(
                        format!("Could not save the trusted projects: {err}"),
                        cx,
                    );
                    return;
                }
                _ = this.update(cx, |_, cx| cx.notify());
                crate::app_root::update_workspaces(window, cx, |ws, window, cx| {
                    ws.trust_changed(window, cx)
                });
            })
        };
        let parent_label =
            parent.map(|p| format!("Trust every project in {}", crate::projects::tilde(&p)));
        window.open_dialog(cx, move |dialog, _, cx| {
            let muted = cx.theme().muted_foreground;
            let trust = trust.clone();
            let this = this.clone();
            let whole = whole.clone();
            dialog
                .title(format!("Trust “{name}”?"))
                .w(px(540.))
                .child(
                    v_flex()
                        .gap_3()
                        .text_sm()
                        .when_some(reason, |this, reason| {
                            this.child(div().child(format!("{reason} needs a trusted project.")))
                        })
                        .child(div().child(
                            "Opening a project can run its code: language servers may run its \
                             build scripts, Git runs commands set in its configuration, and its \
                             .devixar files name commands for tasks, formatting, debugging and \
                             database passwords.",
                        ))
                        .child(div().text_color(muted).child(
                            "Trust it if you know where it comes from. In restricted mode you can \
                             read and edit its files, and none of that runs.",
                        ))
                        .when_some(parent_label.clone(), |this, label| {
                            this.child(
                                Checkbox::new("trust-whole-folder")
                                    .label(label)
                                    .checked(whole.get())
                                    .small()
                                    .on_click(move |checked, window, _| {
                                        whole.set(*checked);
                                        window.refresh();
                                    }),
                            )
                        }),
                )
                // Enter and Escape leave it restricted.
                .on_ok(|_, _, _| true)
                .footer(
                    h_flex()
                        .justify_end()
                        .gap_2()
                        .when(opening, |footer| {
                            let this = this.clone();
                            footer.child(
                                Button::new("trust-dont-open")
                                    .label("Don't Open")
                                    .ghost()
                                    .small()
                                    .on_click(move |_, window, cx| {
                                        window.close_dialog(cx);
                                        _ = this.update(cx, |_, cx| {
                                            cx.emit(WorkspaceEvent::CloseProject)
                                        });
                                    }),
                            )
                        })
                        .child(
                            Button::new("trust-restricted")
                                .label("Restricted Mode")
                                .small()
                                .on_click(|_, window, cx| window.close_dialog(cx)),
                        )
                        .child(
                            Button::new("trust-project")
                                .label("Trust Project")
                                .primary()
                                .small()
                                .on_click(move |_, window, cx| {
                                    window.close_dialog(cx);
                                    trust(window, cx);
                                }),
                        ),
                )
        });
    }

    /// The trusted list changed: start what restricted mode held back, or
    /// stop it.
    pub(crate) fn trust_changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let trusted = crate::trust::is_trusted(&self.root);
        if trusted == self.trusted {
            return;
        }
        self.trusted = trusted;
        self.lsp
            .update(cx, |lsp, cx| lsp.set_restricted(!trusted, cx));
        if trusted {
            self.open_documents_on_servers(window, cx);
            self.message =
                Some("Trusted: language servers, Git, tasks and the formatter run".into());
        } else {
            self.message = Some("Restricted mode: its language servers stopped".into());
        }
        self.refresh_git(cx);
        self.refresh_tree_git(cx);
        cx.notify();
    }

    /// Whether `what` may run: in restricted mode it does not, and the trust
    /// prompt asks.
    pub(crate) fn allowed(
        &mut self,
        what: &'static str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.trusted {
            return true;
        }
        self.ask_trust(false, Some(what), window, cx);
        false
    }

    /// The status bar item that says the window is restricted.
    pub(crate) fn restricted_status(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if self.trusted {
            return None;
        }
        let warning = cx.theme().warning;
        Some(
            h_flex()
                .id("status-restricted")
                .gap_1()
                .cursor_pointer()
                .text_color(warning)
                .tooltip(|window, cx| {
                    gpui_kit::component::tooltip::Tooltip::new(
                        "Language servers, Git, tasks, formatters and the debugger are off. Click to trust the project.",
                    )
                    .build(window, cx)
                })
                .on_click(cx.listener(|this, _, window, cx| this.ask_trust(false, None, window, cx)))
                .child(gpui_kit::component::Icon::new(IconName::ShieldAlert).xsmall())
                .child("Restricted Mode")
                .into_any_element(),
        )
    }
}
