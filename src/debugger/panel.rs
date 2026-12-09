//! The Debug window: toolbar, call stack, variables and console.

use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::Input;
use gpui_kit::component::{ActiveTheme as _, Disableable as _, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::{Command, Debugger, NodePath, RunState};

impl Debugger {
    fn tool_button(
        &self,
        id: &'static str,
        icon: IconName,
        tooltip: String,
        enabled: bool,
        cx: &mut Context<Self>,
        f: fn(&mut Self, &mut Context<Self>),
    ) -> Button {
        Button::new(id)
            .icon(icon)
            .ghost()
            .xsmall()
            .disabled(!enabled)
            .tooltip(tooltip)
            .on_click(cx.listener(move |this, _, _, cx| f(this, cx)))
    }

    fn render_toolbar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let paused = self.state == RunState::Paused;
        let listening = self.xdebug_port.is_some();
        h_flex()
            .h(px(32.))
            .flex_none()
            .px_2()
            .gap_1()
            .border_b_1()
            .border_color(theme.border)
            .child(
                div()
                    .text_sm()
                    .font_weight(FontWeight::SEMIBOLD)
                    .pr_2()
                    .child("Debug"),
            )
            .child(self.tool_button(
                "debug-resume",
                IconName::Play,
                crate::shortcuts::hint("Resume Program", "debug-resume", cx),
                paused,
                cx,
                |d, cx| d.step(Command::Resume, cx),
            ))
            .child(self.tool_button(
                "debug-over",
                IconName::RedoDot,
                crate::shortcuts::hint("Step Over", "step-over", cx),
                paused,
                cx,
                |d, cx| d.step(Command::StepOver, cx),
            ))
            .child(self.tool_button(
                "debug-into",
                IconName::ArrowDownToDot,
                crate::shortcuts::hint("Step Into", "step-into", cx),
                paused,
                cx,
                |d, cx| d.step(Command::StepInto, cx),
            ))
            .child(self.tool_button(
                "debug-out",
                IconName::ArrowUpFromDot,
                crate::shortcuts::hint("Step Out", "step-out", cx),
                paused,
                cx,
                |d, cx| d.step(Command::StepOut, cx),
            ))
            .child(self.tool_button(
                "debug-stop",
                IconName::Square,
                crate::shortcuts::hint("Stop", "debug-stop", cx),
                self.handle.is_some(),
                cx,
                |d, cx| d.stop(cx),
            ))
            .child(div().w(px(1.)).h(px(16.)).mx_1().bg(theme.border))
            .child(
                Button::new("debug-listen")
                    .icon(if listening {
                        IconName::Phone
                    } else {
                        IconName::PhoneOff
                    })
                    .ghost()
                    .xsmall()
                    .toggled(listening)
                    .tooltip(if listening {
                        "Stop Listening for PHP Debug Connections"
                    } else {
                        "Start Listening for PHP Debug Connections (Xdebug)"
                    })
                    .on_click(cx.listener(|this, _, _, cx| this.toggle_listening(cx))),
            )
            .when(!self.title.is_empty(), |this| {
                this.child(div().pl_2().text_sm().truncate().child(self.title.clone()))
            })
            .child(div().flex_1())
            .child(
                div()
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .truncate()
                    .child(self.status.clone()),
            )
    }

    fn render_frames(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let mut list = v_flex()
            .id("debug-frames")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .py_1();
        if self.frames.is_empty() {
            let debug = crate::shortcuts::key("debug", cx);
            let hint = match (self.state, self.xdebug_port) {
                (RunState::Running, _) => "Running…".to_string(),
                (_, Some(port)) => format!(
                    "Waiting for PHP on port {port}. {debug} runs the PHP file or test at the cursor with Xdebug; \
                     web requests come in when Xdebug is on (ddev xdebug on, or a browser Xdebug helper)."
                ),
                _ => format!(
                    "{debug} debugs the Go test or program at the cursor (Delve), or the PHP file or test \
                     (Xdebug). Click in the gutter or press {} for a breakpoint.",
                    crate::shortcuts::key("toggle-breakpoint", cx)
                ),
            };
            return list.child(
                div()
                    .px_3()
                    .py_2()
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child(hint),
            );
        }
        for (ix, frame) in self.frames.iter().enumerate() {
            let location = match &frame.path {
                Some(path) => format!(
                    "{}:{}",
                    path.strip_prefix(&self.root).unwrap_or(path).display(),
                    frame.line + 1
                ),
                None => format!("{}:{}", frame.source, frame.line + 1),
            };
            let selected = ix == self.selected;
            list = list.child(
                h_flex()
                    .id(("debug-frame", ix))
                    .px_3()
                    .py_0p5()
                    .gap_2()
                    .text_xs()
                    .cursor_pointer()
                    .when(selected, |this| this.bg(theme.list_active))
                    .hover(|this| this.bg(theme.list_hover))
                    .when(frame.path.is_none(), |this| {
                        this.text_color(theme.muted_foreground)
                    })
                    .child(
                        div()
                            .flex_none()
                            .font_weight(FontWeight::MEDIUM)
                            .child(frame.name.clone()),
                    )
                    .child(
                        div()
                            .text_color(theme.muted_foreground)
                            .truncate()
                            .child(location),
                    )
                    .on_click(cx.listener(move |this, _, _, cx| this.select_frame(ix, cx))),
            );
        }
        list
    }

    fn render_variables(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let mono = theme.mono_font_family.clone();
        let mut list = v_flex()
            .id("debug-vars")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .py_1();
        for (path, depth, node) in self.rows() {
            let expandable = node.var.children.is_some();
            let icon = if node.loading {
                Some(IconName::Loader)
            } else if expandable {
                Some(if node.expanded {
                    IconName::ChevronDown
                } else {
                    IconName::ChevronRight
                })
            } else {
                None
            };
            let scope = node.var.value.is_empty()
                && node.var.kind.is_empty()
                && depth == 0
                && !path.evaluated;
            let key: SharedString = format!("{}-{:?}", path.evaluated, path.indexes).into();
            let toggle_path: NodePath = path.clone();
            // A watch: its own row, with edit and remove.
            let watch = (path.evaluated && depth == 0).then(|| path.indexes[0]);
            let waiting = watch.is_some() && node.var.value.is_empty() && !node.error;
            list =
                list.child(
                    h_flex()
                        .id(ElementId::Name(key))
                        .pl(px(8. + depth as f32 * 14.))
                        .pr_2()
                        .py_0p5()
                        .gap_1()
                        .text_xs()
                        .font_family(mono.clone())
                        .hover(|this| this.bg(theme.list_hover))
                        .when(expandable, |this| this.cursor_pointer())
                        .child(
                            div()
                                .w(px(12.))
                                .flex_none()
                                .children(icon.map(|i| i.into_element())),
                        )
                        .child(
                            div()
                                .flex_none()
                                .when(scope, |this| this.font_weight(FontWeight::SEMIBOLD))
                                .text_color(if path.evaluated {
                                    theme.primary
                                } else {
                                    theme.foreground
                                })
                                .child(node.var.name.clone()),
                        )
                        .when(!scope, |this| {
                            this.child(
                                div()
                                    .flex_none()
                                    .text_color(theme.muted_foreground)
                                    .child(if node.error { ":" } else { "=" }),
                            )
                            .child(
                                div()
                                    .truncate()
                                    .when(node.error, |this| this.text_color(theme.danger))
                                    .when(waiting, |this| this.text_color(theme.muted_foreground))
                                    .child(if waiting {
                                        "–".to_string()
                                    } else {
                                        node.var.value.clone()
                                    }),
                            )
                            .when(!node.var.kind.is_empty(), |this| {
                                this.child(
                                    div()
                                        .flex_none()
                                        .text_color(theme.muted_foreground)
                                        .child(format!("{{{}}}", node.var.kind)),
                                )
                            })
                        })
                        .when_some(watch, |this, ix| {
                            let expression = node.var.name.clone();
                            this.child(div().flex_1())
                                .child(
                                    Button::new(("watch-edit", ix))
                                        .icon(IconName::SquarePen)
                                        .ghost()
                                        .xsmall()
                                        .tooltip("Edit the watch")
                                        .on_click(cx.listener(move |_, _, window, cx| {
                                            cx.stop_propagation();
                                            let debugger = cx.entity().downgrade();
                                            crate::search::prompt_text(
                                                "Edit Watch",
                                                expression.clone(),
                                                window,
                                                cx,
                                                move |text, _, cx| {
                                                    _ = debugger.update(cx, |debugger, cx| {
                                                        debugger.rename_watch(ix, text, cx)
                                                    });
                                                    true
                                                },
                                            );
                                        })),
                                )
                                .child(
                                    Button::new(("watch-remove", ix))
                                        .icon(IconName::Close)
                                        .ghost()
                                        .xsmall()
                                        .tooltip("Remove the watch")
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            cx.stop_propagation();
                                            this.remove_watch(ix, cx)
                                        })),
                                )
                        })
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.toggle_node(toggle_path.clone(), cx)
                        })),
                );
        }
        v_flex()
            .flex_1()
            .min_w_0()
            .h_full()
            .border_r_1()
            .border_color(theme.border)
            .child(
                div()
                    .p_1()
                    .border_b_1()
                    .border_color(theme.border)
                    .child(Input::new(&self.eval_input).xsmall()),
            )
            .child(list)
    }

    fn render_console(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let mut lines = v_flex()
            .id("debug-console")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .track_scroll(&self.console_scroll)
            .px_2()
            .py_1()
            .font_family(theme.mono_font_family.clone())
            .text_xs();
        for (ix, (line, error)) in self.console.iter().enumerate() {
            lines = lines.child(
                div()
                    .id(("console-line", ix))
                    .when(*error, |this| this.text_color(theme.danger))
                    .child(line.clone()),
            );
        }
        v_flex()
            .w(relative(0.38))
            .h_full()
            .child(
                h_flex()
                    .h(px(26.))
                    .px_2()
                    .border_b_1()
                    .border_color(theme.border)
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child(div().flex_1().child("Console"))
                    .child(
                        Button::new("debug-clear-console")
                            .icon(IconName::Delete)
                            .ghost()
                            .xsmall()
                            .tooltip("Clear")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.console.clear();
                                cx.notify();
                            })),
                    ),
            )
            .child(lines)
    }
}

impl Render for Debugger {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        v_flex()
            .id("debugger")
            .key_context("Debugger")
            .track_focus(&self.focus_handle)
            .size_full()
            .bg(theme.background)
            .child(self.render_toolbar(cx))
            .child(
                h_flex()
                    .flex_1()
                    .min_h_0()
                    .items_start()
                    .child(
                        v_flex()
                            .w(px(300.))
                            .flex_none()
                            .h_full()
                            .border_r_1()
                            .border_color(theme.border)
                            .child(
                                div()
                                    .h(px(26.))
                                    .flex_none()
                                    .px_3()
                                    .flex()
                                    .items_center()
                                    .border_b_1()
                                    .border_color(theme.border)
                                    .text_xs()
                                    .text_color(theme.muted_foreground)
                                    .child("Frames"),
                            )
                            .child(self.render_frames(cx)),
                    )
                    .child(self.render_variables(cx))
                    .child(self.render_console(cx)),
            )
    }
}
