//! The Notifications tool window (the bell on the right): what needs your
//! attention, kept until you dismiss it. A language server that is missing
//! or stopped, a task that failed, an update. Short confirmations still
//! show as toasts.

use std::time::SystemTime;

use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Level {
    Error,
    Warning,
    Info,
}

/// What a notification's button does; the workspace carries it out.
#[derive(Clone, Debug)]
pub enum NoticeAction {
    /// Runs a command in a terminal tab named `name`, such as an install.
    Run { name: String, command: String },
    /// A Find Action command.
    Action(&'static str),
    /// Shows the terminal tab of a task.
    ShowTask(String),
}

#[derive(Clone, Debug)]
pub struct Notice {
    /// A newer notice with the same key replaces the older one.
    pub key: String,
    pub level: Level,
    pub title: String,
    pub body: String,
    pub actions: Vec<(SharedString, NoticeAction)>,
    pub time: SystemTime,
}

impl Notice {
    pub fn new(
        key: impl Into<String>,
        level: Level,
        title: impl Into<String>,
        body: impl Into<String>,
    ) -> Self {
        Self {
            key: key.into(),
            level,
            title: title.into(),
            body: body.into(),
            actions: Vec::new(),
            time: SystemTime::now(),
        }
    }

    pub fn action(mut self, label: impl Into<SharedString>, action: NoticeAction) -> Self {
        self.actions.push((label.into(), action));
        self
    }
}

pub enum NotificationsEvent {
    Run(NoticeAction),
    /// The unread count changed.
    Changed,
}

pub struct NotificationsPanel {
    notices: Vec<Notice>,
    unread: usize,
    focus_handle: FocusHandle,
    scroll: ScrollHandle,
}

impl EventEmitter<NotificationsEvent> for NotificationsPanel {}

impl Focusable for NotificationsPanel {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl NotificationsPanel {
    pub fn new(cx: &mut Context<Self>) -> Self {
        Self {
            notices: Vec::new(),
            unread: 0,
            focus_handle: cx.focus_handle(),
            scroll: ScrollHandle::new(),
        }
    }

    /// Adds a notice at the top, replacing one with the same key.
    pub fn push(&mut self, notice: Notice, cx: &mut Context<Self>) {
        self.notices.retain(|n| n.key != notice.key);
        self.notices.insert(0, notice);
        self.notices.truncate(100);
        self.unread += 1;
        cx.emit(NotificationsEvent::Changed);
        cx.notify();
    }

    pub fn has(&self, key: &str) -> bool {
        self.notices.iter().any(|n| n.key == key)
    }

    pub fn dismiss(&mut self, key: &str, cx: &mut Context<Self>) {
        let before = self.notices.len();
        self.notices.retain(|n| n.key != key);
        if self.notices.len() != before {
            self.unread = self.unread.min(self.notices.len());
            cx.emit(NotificationsEvent::Changed);
            cx.notify();
        }
    }

    pub fn clear(&mut self, cx: &mut Context<Self>) {
        self.notices.clear();
        self.unread = 0;
        cx.emit(NotificationsEvent::Changed);
        cx.notify();
    }

    pub fn unread(&self) -> usize {
        self.unread
    }

    /// The panel is open: everything counts as read.
    pub fn mark_read(&mut self, cx: &mut Context<Self>) {
        if self.unread > 0 {
            self.unread = 0;
            cx.emit(NotificationsEvent::Changed);
            cx.notify();
        }
    }
}

pub(crate) fn ago(time: SystemTime) -> String {
    let secs = SystemTime::now()
        .duration_since(time)
        .map_or(0, |d| d.as_secs());
    match secs {
        s if s < 60 => "just now".into(),
        s if s < 3600 => format!("{} min ago", s / 60),
        s if s < 86_400 => format!("{} h ago", s / 3600),
        s => format!("{} d ago", s / 86_400),
    }
}

impl Render for NotificationsPanel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let mut list = v_flex().gap_2().p_2();
        if self.notices.is_empty() {
            list = list.child(
                div()
                    .p_2()
                    .text_sm()
                    .text_color(theme.muted_foreground)
                    .child("No notifications."),
            );
        }
        for (ix, notice) in self.notices.iter().enumerate() {
            let (icon, color) = match notice.level {
                Level::Error => (IconName::CircleX, theme.danger),
                Level::Warning => (IconName::TriangleAlert, theme.warning),
                Level::Info => (IconName::Info, theme.info),
            };
            let key = notice.key.clone();
            let buttons = notice
                .actions
                .iter()
                .enumerate()
                .map(|(n, (label, action))| {
                    let action = action.clone();
                    Button::new(("notice-action", ix * 8 + n))
                        .label(label.clone())
                        .small()
                        .when_else(n == 0, |b| b.primary(), |b| b.outline())
                        .on_click(cx.listener(move |_, _, _, cx| {
                            cx.emit(NotificationsEvent::Run(action.clone()))
                        }))
                });
            list = list.child(
                v_flex()
                    .gap_1()
                    .p_2()
                    .rounded(theme.radius)
                    .border_1()
                    .border_color(theme.border)
                    .bg(theme.background)
                    .child(
                        h_flex()
                            .gap_2()
                            .items_start()
                            .child(Icon::new(icon).size_4().text_color(color).mt_0p5())
                            .child(
                                v_flex()
                                    .flex_1()
                                    .min_w_0()
                                    .child(
                                        div()
                                            .text_sm()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .child(notice.title.clone()),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(theme.muted_foreground)
                                            .child(ago(notice.time)),
                                    ),
                            )
                            .child(
                                Button::new(("notice-dismiss", ix))
                                    .icon(IconName::Close)
                                    .ghost()
                                    .xsmall()
                                    .tooltip("Dismiss")
                                    .on_click(
                                        cx.listener(move |this, _, _, cx| this.dismiss(&key, cx)),
                                    ),
                            ),
                    )
                    .when(!notice.body.is_empty(), |card| {
                        card.child(
                            div()
                                .text_xs()
                                .text_color(theme.muted_foreground)
                                .whitespace_normal()
                                .child(notice.body.clone()),
                        )
                    })
                    .when(!notice.actions.is_empty(), |card| {
                        card.child(h_flex().pt_1().gap_2().flex_wrap().children(buttons))
                    }),
            );
        }
        v_flex()
            .id("notifications")
            .key_context("Notifications")
            .track_focus(&self.focus_handle)
            .size_full()
            .when(!self.notices.is_empty(), |this| {
                this.child(
                    h_flex().px_2().pt_2().justify_end().child(
                        Button::new("notices-clear")
                            .label("Clear All")
                            .ghost()
                            .xsmall()
                            .on_click(cx.listener(|this, _, _, cx| this.clear(cx))),
                    ),
                )
            })
            .child(
                div()
                    .id("notices-list")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll)
                    .child(list),
            )
    }
}
