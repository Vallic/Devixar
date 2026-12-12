//! The Databases tool window: the project's connections (found and from
//! databases.toml), their tables and columns. A query console is a .sql file
//! whose statements run with Ctrl+Enter, their rows shown under its text; a
//! table opens in a console of its own, with the query that reads it. The
//! connection last chosen here runs the statements of other .sql files.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::menu::{ContextMenuExt as _, DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _, WindowExt as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::db::{self, ColumnInfo, Connection, Outcome, Schema, Table};
use crate::query_results::Results;

actions!(
    databases,
    [SelectNext, SelectPrevious, Expand, Collapse, OpenSelected]
);

const CONTEXT: &str = "Databases";

pub fn init(cx: &mut App) {
    crate::keymap::bind_built_in(
        cx,
        [
            KeyBinding::new("down", SelectNext, Some(CONTEXT)),
            KeyBinding::new("up", SelectPrevious, Some(CONTEXT)),
            KeyBinding::new("right", Expand, Some(CONTEXT)),
            KeyBinding::new("left", Collapse, Some(CONTEXT)),
            KeyBinding::new("enter", OpenSelected, Some(CONTEXT)),
            KeyBinding::new("f4", OpenSelected, Some(CONTEXT)),
        ],
    );
}

/// The connection .sql files run on, for the editor's Run button.
#[derive(Clone, Default)]
pub struct SqlTarget {
    pub name: Option<SharedString>,
    /// Query consoles run on their own connection.
    pub consoles: HashMap<PathBuf, SharedString>,
    /// So do the consoles of its tables, in a folder of its own.
    pub table_consoles: HashMap<PathBuf, SharedString>,
}

impl SqlTarget {
    /// The name of the connection `path` runs on.
    pub fn connection_for(&self, path: &Path) -> Option<SharedString> {
        self.consoles
            .get(path)
            .or_else(|| self.table_consoles.get(path.parent()?))
            .or(self.name.as_ref())
            .cloned()
    }
}

impl Global for SqlTarget {}

enum Load<T> {
    Loading,
    Ready(T),
    Failed(String),
}

#[derive(Clone)]
enum Row {
    Connection(usize),
    Table(usize, usize),
    Column(usize, usize, usize),
    /// Loading, failed, empty: under a connection (and table).
    Message(usize, Option<usize>, SharedString, bool),
}

pub enum DatabasesEvent {
    /// Open a file: a console, databases.toml.
    Open(PathBuf),
    /// Rows to show under the text of the .sql file that asked for them.
    Results {
        console: PathBuf,
        results: Rc<Results>,
    },
}

pub struct DatabasesPanel {
    root: PathBuf,
    connections: Vec<Connection>,
    problems: Vec<String>,
    loaded: bool,
    loading: bool,
    expanded: HashSet<String>,
    tables: HashMap<String, Load<Vec<Table>>>,
    columns: HashMap<(String, String), Load<Vec<ColumnInfo>>>,
    /// Every table's columns, for completing names in SQL, by connection id.
    schemas: HashMap<String, Load<Arc<Schema>>>,
    selected: usize,
    /// The connection .sql files run on, by id.
    active: Option<String>,
    /// Statements running, by connection id.
    running: HashSet<String>,
    focus_handle: FocusHandle,
    scroll: UniformListScrollHandle,
    task: Task<()>,
}

impl EventEmitter<DatabasesEvent> for DatabasesPanel {}

impl Focusable for DatabasesPanel {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

/// Every row's height: the list draws rows of one height.
const ROW: f32 = 26.;

impl DatabasesPanel {
    pub fn new(root: PathBuf, cx: &mut Context<Self>) -> Self {
        let mut panel = Self {
            root,
            connections: Vec::new(),
            problems: Vec::new(),
            loaded: false,
            loading: false,
            expanded: HashSet::new(),
            tables: HashMap::new(),
            columns: HashMap::new(),
            schemas: HashMap::new(),
            selected: 0,
            active: None,
            running: HashSet::new(),
            focus_handle: cx.focus_handle(),
            scroll: UniformListScrollHandle::new(),
            task: Task::ready(()),
        };
        panel.refresh(cx);
        panel
    }

    pub fn connections(&self) -> &[Connection] {
        &self.connections
    }

    /// Looks for connections again; loaded tables are read again when shown.
    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        self.loading = true;
        let root = self.root.clone();
        self.task = cx.spawn(async move |this, cx| {
            let (connections, problems) = cx
                .background_spawn(async move {
                    let (containers, _) = crate::containers::list_all();
                    db::detect(&root, &containers)
                })
                .await;
            _ = this.update(cx, |this, cx| {
                this.connections = connections;
                this.problems = problems;
                this.loaded = true;
                this.loading = false;
                this.tables.clear();
                this.columns.clear();
                this.schemas.clear();
                // A lone connection opens by itself.
                if this.connections.len() == 1 && this.expanded.is_empty() {
                    this.expanded.insert(this.connections[0].id.clone());
                }
                if this
                    .active
                    .as_ref()
                    .is_none_or(|id| !this.connections.iter().any(|c| &c.id == id))
                {
                    this.active = this.connections.first().map(|c| c.id.clone());
                }
                let expanded: Vec<String> = this
                    .expanded
                    .iter()
                    .filter(|k| !k.contains('\u{1f}'))
                    .cloned()
                    .collect();
                for id in expanded {
                    if let Some(ix) = this.connections.iter().position(|c| c.id == id) {
                        this.load_tables(ix, cx);
                    }
                }
                this.publish_target(cx);
                cx.notify();
            });
        });
        cx.notify();
    }

    /// The connection for .sql files that are not a console.
    pub fn active(&self) -> Option<&Connection> {
        self.active
            .as_ref()
            .and_then(|id| self.connections.iter().find(|c| &c.id == id))
    }

    /// The connection the statements of `path` run on: its console's, or
    /// the one chosen here.
    pub fn connection_for(&self, path: &Path) -> Option<&Connection> {
        db::console_connection(&self.root, path, &self.connections).or_else(|| self.active())
    }

    /// The tables and columns of a connection, for completion: read the
    /// first time they are asked for, `None` until then.
    pub fn schema(&mut self, id: &str, cx: &mut Context<Self>) -> Option<Arc<Schema>> {
        match self.schemas.get(id) {
            Some(Load::Ready(schema)) => return Some(schema.clone()),
            Some(Load::Loading | Load::Failed(_)) => return None,
            None => {}
        }
        let conn = self.connections.iter().find(|c| c.id == id)?.clone();
        self.schemas.insert(conn.id.clone(), Load::Loading);
        cx.spawn(async move |this, cx| {
            let id = conn.id.clone();
            let result = cx.background_spawn(async move { db::schema(&conn) }).await;
            _ = this.update(cx, |this, _| {
                let load = match result {
                    Ok(schema) => Load::Ready(Arc::new(schema)),
                    Err(err) => {
                        log::warn!("reading the schema of {id}: {err:#}");
                        Load::Failed(format!("{err:#}"))
                    }
                };
                this.schemas.insert(id, load);
            });
        })
        .detach();
        None
    }

    fn set_active(&mut self, ix: usize, cx: &mut Context<Self>) {
        if let Some(conn) = self.connections.get(ix) {
            self.active = Some(conn.id.clone());
            self.publish_target(cx);
        }
    }

    fn publish_target(&self, cx: &mut Context<Self>) {
        let consoles = self
            .connections
            .iter()
            .map(|c| (db::console_path(&self.root, c), c.name.clone().into()))
            .collect();
        let table_consoles = self
            .connections
            .iter()
            .map(|c| (db::table_consoles_dir(&self.root, c), c.name.clone().into()))
            .collect();
        cx.set_global(SqlTarget {
            name: self.active().map(|c| c.name.clone().into()),
            consoles,
            table_consoles,
        });
        cx.refresh_windows();
    }

    fn table_key(conn: &Connection, table: &Table) -> String {
        format!("{}\u{1f}{}", conn.id, table.display())
    }

    fn load_tables(&mut self, ix: usize, cx: &mut Context<Self>) {
        let Some(conn) = self.connections.get(ix).cloned() else {
            return;
        };
        self.tables.insert(conn.id.clone(), Load::Loading);
        cx.spawn(async move |this, cx| {
            let id = conn.id.clone();
            let result = cx.background_spawn(async move { db::tables(&conn) }).await;
            _ = this.update(cx, |this, cx| {
                this.tables.insert(
                    id,
                    match result {
                        Ok(tables) => Load::Ready(tables),
                        Err(err) => Load::Failed(format!("{err:#}")),
                    },
                );
                cx.notify();
            });
        })
        .detach();
    }

    fn load_columns(&mut self, ix: usize, table: Table, cx: &mut Context<Self>) {
        let Some(conn) = self.connections.get(ix).cloned() else {
            return;
        };
        let key = (conn.id.clone(), table.display());
        self.columns.insert(key.clone(), Load::Loading);
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_spawn(async move { db::columns(&conn, &table) })
                .await;
            _ = this.update(cx, |this, cx| {
                this.columns.insert(
                    key,
                    match result {
                        Ok(columns) => Load::Ready(columns),
                        Err(err) => Load::Failed(format!("{err:#}")),
                    },
                );
                cx.notify();
            });
        })
        .detach();
    }

    fn rows(&self) -> Vec<Row> {
        let mut rows = Vec::new();
        for (c, conn) in self.connections.iter().enumerate() {
            rows.push(Row::Connection(c));
            if !self.expanded.contains(&conn.id) {
                continue;
            }
            match self.tables.get(&conn.id) {
                None | Some(Load::Loading) => {
                    rows.push(Row::Message(c, None, "Loading…".into(), false))
                }
                Some(Load::Failed(err)) => {
                    rows.push(Row::Message(c, None, err.clone().into(), true))
                }
                Some(Load::Ready(tables)) if tables.is_empty() => {
                    rows.push(Row::Message(c, None, "No tables".into(), false))
                }
                Some(Load::Ready(tables)) => {
                    for (t, table) in tables.iter().enumerate() {
                        rows.push(Row::Table(c, t));
                        if !self.expanded.contains(&Self::table_key(conn, table)) {
                            continue;
                        }
                        match self.columns.get(&(conn.id.clone(), table.display())) {
                            None | Some(Load::Loading) => {
                                rows.push(Row::Message(c, Some(t), "Loading…".into(), false))
                            }
                            Some(Load::Failed(err)) => {
                                rows.push(Row::Message(c, Some(t), err.clone().into(), true))
                            }
                            Some(Load::Ready(columns)) => {
                                rows.extend((0..columns.len()).map(|k| Row::Column(c, t, k)))
                            }
                        }
                    }
                }
            }
        }
        rows
    }

    fn table(&self, c: usize, t: usize) -> Option<(&Connection, &Table)> {
        let conn = self.connections.get(c)?;
        match self.tables.get(&conn.id)? {
            Load::Ready(tables) => Some((conn, tables.get(t)?)),
            _ => None,
        }
    }

    fn toggle_connection(&mut self, c: usize, cx: &mut Context<Self>) {
        let Some(conn) = self.connections.get(c) else {
            return;
        };
        let id = conn.id.clone();
        if !self.expanded.remove(&id) {
            self.expanded.insert(id.clone());
            if !matches!(self.tables.get(&id), Some(Load::Ready(_) | Load::Loading)) {
                self.load_tables(c, cx);
            }
        }
        self.set_active(c, cx);
        cx.notify();
    }

    fn toggle_table(&mut self, c: usize, t: usize, cx: &mut Context<Self>) {
        let Some((conn, table)) = self.table(c, t) else {
            return;
        };
        let (key, table, display) = (
            Self::table_key(conn, table),
            table.clone(),
            (conn.id.clone(), table.display()),
        );
        if !self.expanded.remove(&key) {
            self.expanded.insert(key);
            if !matches!(
                self.columns.get(&display),
                Some(Load::Ready(_) | Load::Loading)
            ) {
                self.load_columns(c, table, cx);
            }
        }
        cx.notify();
    }

    /// A table's console: the query reading its first rows, run, the rows
    /// under it. A console changed to do more than read is opened, not run.
    fn open_table(&mut self, c: usize, t: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some((conn, table)) = self.table(c, t) else {
            return;
        };
        let path = db::table_console_path(&self.root, conn, table);
        let text = match std::fs::read_to_string(&path) {
            Ok(text) => text,
            Err(_) => {
                let text = format!("{};\n", db::table_data_sql(conn.kind, table));
                if let Some(dir) = path.parent() {
                    _ = std::fs::create_dir_all(dir);
                }
                _ = std::fs::write(&path, &text);
                text
            }
        };
        let conn = conn.clone();
        self.set_active(c, cx);
        cx.emit(DatabasesEvent::Open(path.clone()));
        let statements: Vec<String> = db::statements(&text)
            .into_iter()
            .map(|r| text[r].to_string())
            .collect();
        if !statements.is_empty() && statements.iter().all(|s| db::returns_rows(s)) {
            self.run_statements(conn, statements, path, window, cx);
        }
    }

    /// Runs statements one after the other on `conn`: the rows of the last
    /// one giving rows show under the text of `console`; what the others
    /// did shows as a notice.
    pub fn run_statements(
        &mut self,
        conn: Connection,
        statements: Vec<String>,
        console: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if statements.is_empty() {
            window.push_notification("No statement at the caret.", cx);
            return;
        }
        // Tables made, changed or dropped: completion reads them again.
        if statements.iter().any(|s| changes_schema(s)) {
            self.schemas.remove(&conn.id);
        }
        self.running.insert(conn.id.clone());
        cx.notify();
        cx.spawn_in(window, async move |this, cx| {
            let id = conn.id.clone();
            let name = conn.name.clone();
            let kind = conn.kind;
            let result = cx
                .background_spawn(async move {
                    let started = std::time::Instant::now();
                    let mut done = Vec::new();
                    let mut last_rows = None;
                    for sql in &statements {
                        match db::run(&conn, sql) {
                            Ok(Outcome::Rows { columns, rows, cut }) => {
                                last_rows = Some((sql.clone(), columns, rows, cut))
                            }
                            Ok(Outcome::Done(message)) => done.push(message),
                            Err(err) => return Err((err, done.len(), statements.len())),
                        }
                    }
                    Ok((last_rows, done, started.elapsed()))
                })
                .await;
            _ = this.update_in(cx, |this, window, cx| {
                this.running.remove(&id);
                cx.notify();
                match result {
                    Ok((rows, done, elapsed)) => {
                        if let Some((sql, columns, rows, cut)) = rows {
                            let results = Results {
                                columns,
                                rows,
                                cut,
                                kind,
                                sql,
                                connection: name.clone(),
                                elapsed,
                            };
                            cx.emit(DatabasesEvent::Results {
                                console,
                                results: Rc::new(results),
                            });
                        }
                        if !done.is_empty() {
                            window.push_notification(format!("{name}: {}", done.join("; ")), cx);
                        }
                    }
                    Err((err, ran, total)) => {
                        let place = if total > 1 {
                            format!(" (statement {} of {total})", ran + 1)
                        } else {
                            String::new()
                        };
                        window.push_notification(
                            gpui_kit::component::notification::Notification::error(format!(
                                "{name}{place}: {err:#}"
                            )),
                            cx,
                        );
                    }
                }
            });
        })
        .detach();
    }

    /// Opens the connection's query console, making it the first time.
    fn open_console(&mut self, c: usize, cx: &mut Context<Self>) {
        let Some(conn) = self.connections.get(c) else {
            return;
        };
        let path = db::console_path(&self.root, conn);
        if !path.exists() {
            if let Some(dir) = path.parent() {
                _ = std::fs::create_dir_all(dir);
            }
            let header = format!(
                "-- Query console: {} ({}).\n-- {} runs the statement at the caret, or the selected ones.\n\n",
                conn.name,
                conn.describe(),
                crate::shortcuts::native_text("Ctrl+Enter")
            );
            _ = std::fs::write(&path, header);
        }
        self.set_active(c, cx);
        cx.emit(DatabasesEvent::Open(path));
    }

    /// Opens the project's databases.toml: shared, it can be committed.
    fn open_config(&mut self, cx: &mut Context<Self>) {
        let path = self.root.join(".devixar/databases.toml");
        if !path.exists() {
            if let Some(dir) = path.parent() {
                _ = std::fs::create_dir_all(dir);
            }
            _ = std::fs::write(&path, db::CONFIG_TEMPLATE);
        }
        cx.emit(DatabasesEvent::Open(path));
    }

    /// Opens the user's own databases.toml, with an example limited to this
    /// project the first time: in no project, so never committed.
    fn open_user_config(&mut self, cx: &mut Context<Self>) {
        let path = db::user_config_path();
        let text = std::fs::read_to_string(&path).ok();
        if !text
            .as_deref()
            .is_some_and(|text| db::names_project(text, &self.root))
        {
            let mut text = text.unwrap_or_default();
            let example = db::user_template(&self.root, text.is_empty());
            text.push_str(&example);
            if let Some(dir) = path.parent() {
                _ = std::fs::create_dir_all(dir);
            }
            _ = std::fs::write(&path, text);
        }
        cx.emit(DatabasesEvent::Open(path));
    }

    fn select_next(&mut self, _: &SelectNext, _: &mut Window, cx: &mut Context<Self>) {
        let count = self.rows().len();
        if count > 0 {
            self.selected = (self.selected + 1).min(count - 1);
            self.scroll
                .scroll_to_item(self.selected, ScrollStrategy::Nearest);
            cx.notify();
        }
    }

    fn select_previous(&mut self, _: &SelectPrevious, _: &mut Window, cx: &mut Context<Self>) {
        self.selected = self.selected.saturating_sub(1);
        self.scroll
            .scroll_to_item(self.selected, ScrollStrategy::Nearest);
        cx.notify();
    }

    fn expand(&mut self, _: &Expand, _: &mut Window, cx: &mut Context<Self>) {
        match self.rows().get(self.selected).cloned() {
            Some(Row::Connection(c)) if !self.expanded.contains(&self.connections[c].id) => {
                self.toggle_connection(c, cx)
            }
            Some(Row::Table(c, t))
                if self.table(c, t).is_some_and(|(conn, table)| {
                    !self.expanded.contains(&Self::table_key(conn, table))
                }) =>
            {
                self.toggle_table(c, t, cx)
            }
            _ => {}
        }
    }

    fn collapse(&mut self, _: &Collapse, _: &mut Window, cx: &mut Context<Self>) {
        let rows = self.rows();
        match rows.get(self.selected).cloned() {
            Some(Row::Connection(c)) if self.expanded.contains(&self.connections[c].id) => {
                self.toggle_connection(c, cx)
            }
            Some(Row::Table(c, t))
                if self.table(c, t).is_some_and(|(conn, table)| {
                    self.expanded.contains(&Self::table_key(conn, table))
                }) =>
            {
                self.toggle_table(c, t, cx)
            }
            // To the parent row.
            Some(Row::Table(c, _) | Row::Message(c, None, ..)) => {
                self.selected = rows
                    .iter()
                    .position(|r| matches!(r, Row::Connection(x) if *x == c))
                    .unwrap_or(0);
                cx.notify();
            }
            Some(Row::Column(c, t, _) | Row::Message(c, Some(t), ..)) => {
                self.selected = rows
                    .iter()
                    .position(|r| matches!(r, Row::Table(x, y) if *x == c && *y == t))
                    .unwrap_or(0);
                cx.notify();
            }
            _ => {}
        }
    }

    fn open_selected(&mut self, _: &OpenSelected, window: &mut Window, cx: &mut Context<Self>) {
        match self.rows().get(self.selected).cloned() {
            Some(Row::Connection(c)) => self.toggle_connection(c, cx),
            Some(Row::Table(c, t)) => self.open_table(c, t, window, cx),
            _ => {}
        }
    }

    fn render_row(
        &self,
        ix: usize,
        row: &Row,
        focused: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = cx.theme().clone();
        let selected = ix == self.selected;
        let base = h_flex()
            .id(("db-row", ix))
            .h(px(ROW))
            .w_full()
            .overflow_hidden()
            .pr_2()
            .gap_1p5()
            .text_sm()
            .when(selected, |this| {
                this.bg(if focused {
                    theme.list_active
                } else {
                    theme.list_hover
                })
            })
            .hover(|this| this.bg(theme.list_hover));
        let chevron = |open: bool| {
            Icon::new(if open {
                IconName::ChevronDown
            } else {
                IconName::ChevronRight
            })
            .size_3p5()
            .text_color(theme.muted_foreground)
        };
        match row.clone() {
            Row::Connection(c) => {
                let conn = &self.connections[c];
                let open = self.expanded.contains(&conn.id);
                let active = self.active.as_deref() == Some(conn.id.as_str());
                let running = self.running.contains(&conn.id);
                let panel = cx.entity().downgrade();
                base.pl_1()
                    .child(chevron(open))
                    .child(
                        Icon::new(IconName::Database)
                            .size_4()
                            .text_color(if active {
                                theme.blue
                            } else {
                                theme.muted_foreground
                            }),
                    )
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .when(active, |this| this.font_weight(FontWeight::SEMIBOLD))
                            .child(conn.name.clone()),
                    )
                    .child(
                        div()
                            .flex_none()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child(conn.source.clone()),
                    )
                    .child(div().flex_1())
                    .when(running, |this| {
                        this.child(
                            div()
                                .flex_none()
                                .text_xs()
                                .text_color(theme.muted_foreground)
                                .child("running…"),
                        )
                    })
                    .tooltip({
                        let text = format!(
                            "{}\n{}{}",
                            conn.name,
                            conn.describe(),
                            if active { "\n.sql files run here" } else { "" }
                        );
                        move |window, cx| {
                            gpui_kit::component::tooltip::Tooltip::new(text.clone())
                                .build(window, cx)
                        }
                    })
                    .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                        window.focus(&this.focus_handle, cx);
                        this.selected = ix;
                        this.toggle_connection(c, cx);
                    }))
                    .context_menu(move |menu, _, _| {
                        let item = |label: &'static str,
                                    f: fn(
                            &mut DatabasesPanel,
                            usize,
                            &mut Context<DatabasesPanel>,
                        )| {
                            let panel = panel.clone();
                            PopupMenuItem::new(label).on_click(move |_, _, cx| {
                                _ = panel.update(cx, |this, cx| f(this, c, cx));
                            })
                        };
                        menu.item(item("New Query Console", |this, c, cx| {
                            this.open_console(c, cx)
                        }))
                        .item(item("Run .sql Files Here", |this, c, cx| {
                            this.set_active(c, cx);
                            cx.notify();
                        }))
                        .separator()
                        .item(item("Refresh Tables", |this, c, cx| {
                            this.load_tables(c, cx);
                            cx.notify();
                        }))
                    })
                    .into_any_element()
            }
            Row::Table(c, t) => {
                let Some((conn, table)) = self.table(c, t) else {
                    return base.into_any_element();
                };
                let open = self.expanded.contains(&Self::table_key(conn, table));
                let (name, view) = (table.display(), table.view);
                let qualified = table.qualified(conn.kind);
                let panel = cx.entity().downgrade();
                base.pl(px(18.))
                    .child(chevron(open))
                    .child(
                        Icon::new(if view { IconName::Eye } else { IconName::Table })
                            .size_3p5()
                            .text_color(theme.muted_foreground),
                    )
                    .child(div().min_w_0().truncate().child(name.clone()))
                    .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                        window.focus(&this.focus_handle, cx);
                        this.selected = ix;
                        if event.click_count() >= 2 {
                            this.open_table(c, t, window, cx);
                        } else {
                            this.toggle_table(c, t, cx);
                        }
                    }))
                    .context_menu(move |menu, _, _| {
                        let panel = panel.clone();
                        let (copy_name, copy_select) =
                            (name.clone(), format!("SELECT * FROM {qualified}"));
                        menu.item(PopupMenuItem::new("Open Data   F4").on_click(
                            move |_, window, cx| {
                                _ = panel.update(cx, |this, cx| this.open_table(c, t, window, cx));
                            },
                        ))
                        .item(PopupMenuItem::new("Copy Name").on_click(move |_, _, cx| {
                            cx.write_to_clipboard(ClipboardItem::new_string(copy_name.clone()))
                        }))
                        .item(PopupMenuItem::new("Copy SELECT").on_click(move |_, _, cx| {
                            cx.write_to_clipboard(ClipboardItem::new_string(copy_select.clone()))
                        }))
                    })
                    .into_any_element()
            }
            Row::Column(c, t, k) => {
                let Some(column) = self.table(c, t).and_then(|(conn, table)| {
                    match self.columns.get(&(conn.id.clone(), table.display())) {
                        Some(Load::Ready(columns)) => columns.get(k).cloned(),
                        _ => None,
                    }
                }) else {
                    return base.into_any_element();
                };
                let name = column.name.clone();
                base.pl(px(52.))
                    .child(if column.key {
                        Icon::new(IconName::KeyRound)
                            .size_3p5()
                            .text_color(theme.yellow)
                    } else {
                        Icon::new(IconName::Minus)
                            .size_3p5()
                            .text_color(theme.muted_foreground)
                    })
                    .child(div().min_w_0().truncate().child(column.name.clone()))
                    .child(
                        div()
                            .flex_none()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child(format!(
                                "{}{}",
                                column.type_name,
                                if column.nullable { "" } else { " not null" }
                            )),
                    )
                    .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                        window.focus(&this.focus_handle, cx);
                        this.selected = ix;
                        cx.notify();
                    }))
                    .context_menu(move |menu, _, _| {
                        let name = name.clone();
                        menu.item(PopupMenuItem::new("Copy Name").on_click(move |_, _, cx| {
                            cx.write_to_clipboard(ClipboardItem::new_string(name.clone()))
                        }))
                    })
                    .into_any_element()
            }
            Row::Message(_, table, text, error) => base
                .pl(px(if table.is_some() { 52. } else { 36. }))
                .text_xs()
                .text_color(if error {
                    theme.danger
                } else {
                    theme.muted_foreground
                })
                .child(div().min_w_0().truncate().child(text.clone()))
                .tooltip(move |window, cx| {
                    gpui_kit::component::tooltip::Tooltip::new(text.clone()).build(window, cx)
                })
                .into_any_element(),
        }
    }
}

impl Render for DatabasesPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let rows = std::rc::Rc::new(self.rows());
        let count = rows.len();
        let focused = self.focus_handle.contains_focused(window, cx);
        let status = if !self.loaded {
            "Looking for databases…".to_string()
        } else if self.connections.is_empty() {
            "No databases found. Add one with the plus button.".to_string()
        } else {
            let n = self.connections.len();
            format!("{n} {}", if n == 1 { "connection" } else { "connections" })
        };
        let selected_connection = match rows.get(self.selected) {
            Some(
                Row::Connection(c) | Row::Table(c, _) | Row::Column(c, ..) | Row::Message(c, ..),
            ) => Some(*c),
            None => None,
        }
        .or_else(|| {
            self.active
                .as_ref()
                .and_then(|id| self.connections.iter().position(|c| &c.id == id))
        });
        v_flex()
            .size_full()
            .key_context(CONTEXT)
            .track_focus(&self.focus_handle)
            .on_action(cx.listener(Self::select_next))
            .on_action(cx.listener(Self::select_previous))
            .on_action(cx.listener(Self::expand))
            .on_action(cx.listener(Self::collapse))
            .on_action(cx.listener(Self::open_selected))
            .child(
                h_flex()
                    .px_3()
                    .py_1()
                    .gap_1()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child(status),
                    )
                    .child(
                        Button::new("db-console")
                            .icon(IconName::SquarePen)
                            .ghost()
                            .small()
                            .tooltip("New query console")
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if let Some(c) = selected_connection {
                                    this.open_console(c, cx);
                                }
                            })),
                    )
                    .child({
                        let panel = cx.entity().downgrade();
                        Button::new("db-config")
                            .icon(IconName::Plus)
                            .ghost()
                            .small()
                            .tooltip("Add a connection")
                            .dropdown_menu(move |menu, _, _| {
                                let item = |label: &str, yours: bool| {
                                    let panel = panel.clone();
                                    PopupMenuItem::new(label.to_string()).on_click(
                                        move |_, _, cx| {
                                            _ = panel.update(cx, |this, cx| {
                                                if yours {
                                                    this.open_user_config(cx)
                                                } else {
                                                    this.open_config(cx)
                                                }
                                            });
                                        },
                                    )
                                };
                                menu.item(item(
                                    "For Everyone with the Project (.devixar/databases.toml)",
                                    false,
                                ))
                                .item(item(
                                    "Only for Me, in This Project (your databases.toml)",
                                    true,
                                ))
                            })
                    })
                    .child(
                        Button::new("db-refresh")
                            .icon(IconName::RefreshCw)
                            .ghost()
                            .small()
                            .tooltip("Look for databases again")
                            .loading(self.loading)
                            .on_click(cx.listener(|this, _, _, cx| this.refresh(cx))),
                    ),
            )
            .children(self.problems.iter().map(|p| {
                div()
                    .px_3()
                    .pb_1()
                    .text_xs()
                    .text_color(theme.danger)
                    .child(p.clone())
            }))
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .child(
                        uniform_list(
                            "databases",
                            count,
                            cx.processor(move |this, range: std::ops::Range<usize>, _, cx| {
                                range
                                    .map(|ix| this.render_row(ix, &rows[ix], focused, cx))
                                    .collect()
                            }),
                        )
                        .track_scroll(&self.scroll)
                        .size_full(),
                    )
                    .vertical_scrollbar(&self.scroll),
            )
    }
}

/// The statements to run in a .sql file: the selected ones, else the one at
/// the caret.
pub fn statements_to_run(text: &str, selection: std::ops::Range<usize>) -> Vec<String> {
    if selection.start < selection.end {
        let selected = &text[selection];
        return db::statements(selected)
            .into_iter()
            .map(|r| selected[r].to_string())
            .collect();
    }
    db::statement_at(text, selection.start)
        .map(|r| vec![text[r].to_string()])
        .unwrap_or_default()
}

/// Whether a statement makes, changes or drops tables.
fn changes_schema(sql: &str) -> bool {
    let word: String = sql
        .trim_start()
        .chars()
        .take_while(|c| c.is_ascii_alphabetic())
        .collect();
    ["create", "alter", "drop", "rename"]
        .iter()
        .any(|w| word.eq_ignore_ascii_case(w))
}

pub fn console_connection(
    root: &Path,
    path: &Path,
    connections: &[Connection],
) -> Option<Connection> {
    db::console_connection(root, path, connections).cloned()
}
