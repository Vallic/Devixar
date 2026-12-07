//! What a window shows: the start screen or a project.

use std::path::PathBuf;

use gpui_kit::*;

use crate::welcome::{Welcome, WelcomeEvent};
use crate::workspace::{Workspace, WorkspaceEvent};

enum Screen {
    Welcome(Entity<Welcome>),
    Project(Entity<Workspace>),
}

pub struct AppRoot {
    screen: Screen,
    _subscription: Subscription,
}

impl AppRoot {
    /// A project, or the start screen when `project` is `None`.
    pub fn new(project: Option<PathBuf>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let (screen, subscription) = match project {
            Some(root) => Self::project(root, window, cx),
            None => Self::welcome(window, cx),
        };
        AppRoot {
            screen,
            _subscription: subscription,
        }
    }

    fn project(
        root: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> (Screen, Subscription) {
        let workspace = cx.new(|cx| Workspace::new(root, window, cx));
        let subscription = cx.subscribe_in(
            &workspace,
            window,
            |this, _, event: &WorkspaceEvent, window, cx| match event {
                WorkspaceEvent::CloseProject => this.show_welcome(window, cx),
            },
        );
        (Screen::Project(workspace), subscription)
    }

    fn welcome(window: &mut Window, cx: &mut Context<Self>) -> (Screen, Subscription) {
        let welcome = cx.new(|cx| Welcome::new(window, cx));
        let subscription = cx.subscribe_in(
            &welcome,
            window,
            |this, _, event: &WelcomeEvent, window, cx| match event {
                WelcomeEvent::Open(root) => this.open_project(root.clone(), window, cx),
            },
        );
        (Screen::Welcome(welcome), subscription)
    }

    pub fn open_project(&mut self, root: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        let (screen, subscription) = Self::project(root, window, cx);
        self.screen = screen;
        self._subscription = subscription;
        cx.notify();
    }

    pub fn show_welcome(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (screen, subscription) = Self::welcome(window, cx);
        self.screen = screen;
        self._subscription = subscription;
        cx.notify();
    }

    pub fn workspace(&self) -> Option<Entity<Workspace>> {
        match &self.screen {
            Screen::Project(workspace) => Some(workspace.clone()),
            Screen::Welcome(_) => None,
        }
    }
}

impl Render for AppRoot {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        match &self.screen {
            Screen::Welcome(welcome) => div().size_full().child(welcome.clone()),
            Screen::Project(workspace) => div().size_full().child(workspace.clone()),
        }
    }
}
