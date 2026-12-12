//! Database connections and running SQL on them, through each database's
//! own command-line client (mysql/mariadb, psql, sqlite3): on this machine,
//! or inside the database's container (`docker exec`), where the client
//! always is. Results come back as text rows.
//!
//! Connections are found in the project (DDEV, Laravel and Symfony `.env`
//! files, Compose database containers, SQLite files) and read from
//! `.devixar/databases.toml` and the user's `databases.toml`, whose
//! connections can be limited to some projects. A connection can go
//! through an SSH tunnel (crate::ssh_tunnel).

use std::io::{Read as _, Write as _};
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use anyhow::{Context as _, anyhow, bail};
use serde::Deserialize;

use crate::containers::{Container, Engine};
use crate::ssh_tunnel::{self, Ssh};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    MySql,
    MariaDb,
    Postgres,
    Sqlite,
}

impl Kind {
    pub fn parse(name: &str) -> Option<Kind> {
        Some(match name.trim().to_ascii_lowercase().as_str() {
            "mysql" | "mysql2" | "pdo_mysql" => Kind::MySql,
            "mariadb" => Kind::MariaDb,
            "postgres" | "postgresql" | "pgsql" | "pg" | "pdo_pgsql" => Kind::Postgres,
            "sqlite" | "sqlite3" | "pdo_sqlite" => Kind::Sqlite,
            _ => return None,
        })
    }

    pub fn label(self) -> &'static str {
        match self {
            Kind::MySql => "MySQL",
            Kind::MariaDb => "MariaDB",
            Kind::Postgres => "PostgreSQL",
            Kind::Sqlite => "SQLite",
        }
    }

    fn mysql_family(self) -> bool {
        matches!(self, Kind::MySql | Kind::MariaDb)
    }

    fn default_port(self) -> u16 {
        match self {
            Kind::MySql | Kind::MariaDb => 3306,
            Kind::Postgres => 5432,
            Kind::Sqlite => 0,
        }
    }

    /// Quotes a table or column name.
    pub fn quote(self, name: &str) -> String {
        if self.mysql_family() {
            format!("`{}`", name.replace('`', "``"))
        } else {
            format!("\"{}\"", name.replace('"', "\"\""))
        }
    }
}

/// Where the client runs.
#[derive(Clone, Debug, PartialEq)]
pub enum Via {
    Host,
    Container { engine: Engine, name: String },
}

#[derive(Clone, Debug, PartialEq)]
pub enum Secret {
    Plain(String),
    /// Read from this environment variable.
    Env(String),
    /// The output of this shell command, such as `secret-tool lookup …`.
    Command(String),
}

impl Secret {
    fn resolve(&self) -> anyhow::Result<String> {
        match self {
            Secret::Plain(s) => Ok(s.clone()),
            Secret::Env(var) => std::env::var(var)
                .with_context(|| format!("the password variable {var} is not set")),
            Secret::Command(cmd) => {
                let output = Command::new("sh").arg("-c").arg(cmd).output()?;
                if !output.status.success() {
                    bail!(
                        "password_command failed: {}",
                        String::from_utf8_lossy(&output.stderr).trim()
                    );
                }
                Ok(String::from_utf8_lossy(&output.stdout)
                    .trim_end_matches(['\n', '\r'])
                    .to_string())
            }
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Connection {
    /// Stable within the project: for consoles and the chosen connection.
    pub id: String,
    pub name: String,
    /// Where it was found: "DDEV", ".env", "Compose", "SQLite file", "databases.toml".
    pub source: String,
    pub kind: Kind,
    pub via: Via,
    pub host: Option<String>,
    pub port: Option<u16>,
    /// In a container, `None` takes the container's own settings
    /// (MYSQL_USER, POSTGRES_USER …).
    pub user: Option<String>,
    pub password: Option<Secret>,
    pub database: Option<String>,
    /// SQLite.
    pub path: Option<PathBuf>,
    /// Through an SSH tunnel: `host` and `port` are then as the SSH host
    /// sees them.
    pub ssh: Option<Ssh>,
}

impl Connection {
    /// One line about where it is: "ddev-shop-db (container)", "127.0.0.1:5432/app".
    pub fn describe(&self) -> String {
        if let Some(path) = &self.path {
            return path.display().to_string();
        }
        let db = self
            .database
            .as_deref()
            .map(|d| format!("/{d}"))
            .unwrap_or_default();
        match &self.via {
            Via::Container { name, .. } => format!("{} in {name}{db}", self.kind.label()),
            Via::Host => {
                let host = match self.through_ssh() {
                    Some((_, host, _)) => host,
                    None => self.host.as_deref().unwrap_or("localhost"),
                };
                let port = self.port.map(|p| format!(":{p}")).unwrap_or_default();
                let through = self
                    .ssh
                    .as_ref()
                    .map(|ssh| format!(" through {}", ssh.target))
                    .unwrap_or_default();
                format!("{} on {host}{port}{db}{through}", self.kind.label())
            }
        }
    }

    /// Where the database is as the SSH host sees it: its localhost and
    /// the kind's port unless told.
    fn through_ssh(&self) -> Option<(&Ssh, &str, u16)> {
        let ssh = self.ssh.as_ref()?;
        Some((
            ssh,
            self.host.as_deref().unwrap_or("127.0.0.1"),
            self.port.unwrap_or(self.kind.default_port()),
        ))
    }
}

// ------------------------------------------------------------ running SQL

/// What running a statement gave.
#[derive(Clone, Debug, PartialEq)]
pub enum Outcome {
    Rows {
        columns: Vec<String>,
        rows: Vec<Vec<String>>,
        cut: bool,
    },
    /// No rows: "3 rows affected", "CREATE TABLE".
    Done(String),
}

/// The most output read: past it rows are cut.
const MAX_OUTPUT: u64 = 64 * 1024 * 1024;

/// Statements that give rows; after others the count of rows they changed
/// is asked for.
pub fn returns_rows(sql: &str) -> bool {
    let word: String = strip_leading_comments(sql)
        .trim_start_matches(['(', ' ', '\t', '\n', '\r'])
        .chars()
        .take_while(|c| c.is_ascii_alphabetic())
        .collect::<String>()
        .to_ascii_uppercase();
    matches!(
        word.as_str(),
        "SELECT"
            | "SHOW"
            | "DESCRIBE"
            | "DESC"
            | "EXPLAIN"
            | "WITH"
            | "VALUES"
            | "TABLE"
            | "PRAGMA"
            | "HELP"
            | "CALL"
            | "ANALYZE"
    )
}

fn strip_leading_comments(mut sql: &str) -> &str {
    loop {
        let trimmed = sql.trim_start();
        if let Some(rest) = trimmed
            .strip_prefix("--")
            .or_else(|| trimmed.strip_prefix('#'))
        {
            sql = rest.split_once('\n').map_or("", |(_, r)| r);
        } else if let Some(rest) = trimmed.strip_prefix("/*") {
            sql = rest.split_once("*/").map_or("", |(_, r)| r);
        } else {
            return trimmed;
        }
    }
}

/// The client command for `conn`, ready for its SQL on stdin.
fn client_command(conn: &Connection) -> anyhow::Result<Command> {
    let password = conn.password.as_ref().map(Secret::resolve).transpose()?;
    match (&conn.via, conn.kind) {
        (_, Kind::Sqlite) => {
            if conn.via != Via::Host {
                bail!("SQLite connections run on this machine only");
            }
            let path = conn
                .path
                .as_ref()
                .ok_or_else(|| anyhow!("no SQLite file"))?;
            if !path.is_file() {
                bail!("{} does not exist", path.display());
            }
            let bin = crate::languages::which("sqlite3").ok_or_else(|| anyhow!("the sqlite3 client is not installed (dnf install sqlite, apt install sqlite3, brew install sqlite)"))?;
            let mut cmd = Command::new(bin);
            cmd.args(["-bail", "-csv", "-header", "-nullvalue", "NULL"])
                .arg(path);
            Ok(cmd)
        }
        (Via::Host, kind) => {
            // Through SSH the client reaches the tunnel's end here.
            let (host, port) = match conn.through_ssh() {
                Some((ssh, host, port)) => (
                    Some("127.0.0.1".to_string()),
                    Some(ssh_tunnel::open(ssh, host, port)?),
                ),
                None => (conn.host.clone(), conn.port),
            };
            let mut cmd = if kind.mysql_family() {
                let bin = crate::languages::which("mariadb")
                    .or_else(|| crate::languages::which("mysql"))
                    .ok_or_else(|| anyhow!("no MySQL client is installed (dnf install mariadb, apt install mariadb-client, brew install mysql-client)"))?;
                let mut cmd = Command::new(bin);
                cmd.args(["--batch", "--default-character-set=utf8mb4"]);
                if let Some(host) = &host {
                    cmd.arg(format!("--host={host}"));
                    if host != "localhost" {
                        cmd.arg("--protocol=TCP");
                    }
                }
                if let Some(port) = port {
                    cmd.arg(format!("--port={port}"));
                }
                if let Some(user) = &conn.user {
                    cmd.arg(format!("--user={user}"));
                }
                if let Some(password) = &password {
                    cmd.env("MYSQL_PWD", password);
                }
                if let Some(db) = &conn.database {
                    cmd.arg(db);
                }
                cmd
            } else {
                let bin = crate::languages::which("psql")
                    .ok_or_else(|| anyhow!("the psql client is not installed (dnf install postgresql, apt install postgresql-client, brew install libpq)"))?;
                let mut cmd = Command::new(bin);
                cmd.args([
                    "-X",
                    "-w",
                    "--csv",
                    "-P",
                    "null=NULL",
                    "-v",
                    "ON_ERROR_STOP=1",
                ]);
                if let Some(host) = &host {
                    cmd.args(["-h", host]);
                }
                if let Some(port) = port {
                    cmd.args(["-p", &port.to_string()]);
                }
                if let Some(user) = &conn.user {
                    cmd.args(["-U", user]);
                }
                if let Some(db) = &conn.database {
                    cmd.args(["-d", db]);
                }
                if let Some(password) = &password {
                    cmd.env("PGPASSWORD", password);
                }
                cmd
            };
            cmd.env("LC_ALL", "C.UTF-8");
            Ok(cmd)
        }
        (Via::Container { engine, name }, kind) => {
            // The values go through the environment (`-e NAME` copies it
            // from ours), never the command line other users can see.
            let mut cmd = Command::new(engine.bin());
            cmd.args(["exec", "-i"]);
            let mut pass = |var: &str, value: Option<&String>| {
                if let Some(value) = value {
                    cmd.env(var, value);
                    cmd.args(["-e", var]);
                }
            };
            pass("DEVIXAR_USER", conn.user.as_ref());
            pass("DEVIXAR_DB", conn.database.as_ref());
            pass("DEVIXAR_HOST", conn.host.as_ref());
            pass("DEVIXAR_PORT", conn.port.map(|p| p.to_string()).as_ref());
            pass(
                if kind.mysql_family() {
                    "MYSQL_PWD"
                } else {
                    "PGPASSWORD"
                },
                password.as_ref(),
            );
            let script = if kind.mysql_family() {
                r#"c=$(command -v mariadb || command -v mysql) || { echo "no mysql client in the container" >&2; exit 127; }
set -- --batch --default-character-set=utf8mb4
if [ -z "$DEVIXAR_USER$MYSQL_USER$MARIADB_USER" ] && [ -z "${MYSQL_PWD+x}" ] && [ -f "$HOME/.my.cnf" ]; then
  : # The container's own client settings (DDEV's).
else
  : "${DEVIXAR_USER:=${MYSQL_USER:-${MARIADB_USER:-root}}}"
  if [ -z "${MYSQL_PWD+x}" ]; then
    if [ "$DEVIXAR_USER" = root ]; then MYSQL_PWD=${MYSQL_ROOT_PASSWORD:-$MARIADB_ROOT_PASSWORD}; else MYSQL_PWD=${MYSQL_PASSWORD:-$MARIADB_PASSWORD}; fi
    export MYSQL_PWD
  fi
  set -- "$@" --user="$DEVIXAR_USER"
fi
[ -n "$DEVIXAR_HOST" ] && set -- "$@" --host="$DEVIXAR_HOST"
[ -n "$DEVIXAR_PORT" ] && set -- "$@" --port="$DEVIXAR_PORT"
: "${DEVIXAR_DB:=${MYSQL_DATABASE:-$MARIADB_DATABASE}}"
[ -n "$DEVIXAR_DB" ] && set -- "$@" "$DEVIXAR_DB"
exec "$c" "$@""#
            } else {
                r#": "${DEVIXAR_USER:=${POSTGRES_USER:-${PGUSER:-postgres}}}"
: "${DEVIXAR_DB:=${POSTGRES_DB:-${PGDATABASE:-$DEVIXAR_USER}}}"
[ -n "${PGPASSWORD+x}" ] || { PGPASSWORD=$POSTGRES_PASSWORD; export PGPASSWORD; }
exec psql -X -w --csv -P null=NULL -v ON_ERROR_STOP=1 -U "$DEVIXAR_USER" -d "$DEVIXAR_DB" ${DEVIXAR_HOST:+-h "$DEVIXAR_HOST"} ${DEVIXAR_PORT:+-p "$DEVIXAR_PORT"}"#
            };
            cmd.args([name.as_str(), "sh", "-c", script]);
            Ok(cmd)
        }
    }
}

/// Runs one statement.
pub fn run(conn: &Connection, sql: &str) -> anyhow::Result<Outcome> {
    let sql = sql.trim().trim_end_matches(';').trim();
    if sql.is_empty() {
        bail!("no statement to run");
    }
    let rows = returns_rows(sql);
    let mut input = format!("{sql};\n");
    if !rows {
        match conn.kind {
            Kind::MySql | Kind::MariaDb => input.push_str("SELECT ROW_COUNT() AS affected_rows;\n"),
            Kind::Sqlite => input.push_str("SELECT changes() AS affected_rows;\n"),
            Kind::Postgres => {}
        }
    }
    let tunnel = conn.through_ssh();
    if let Some((ssh, host, port)) = tunnel {
        // Only what this statement makes the tunnel say.
        ssh_tunnel::take_messages(ssh, host, port);
    }
    let mut child = client_command(conn)?
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|err| anyhow!("could not start the database client: {err}"))?;
    let mut stdin = child.stdin.take().expect("piped");
    let writer = std::thread::spawn(move || stdin.write_all(input.as_bytes()));
    let mut stdout = Vec::new();
    let mut cut = false;
    if let Some(out) = child.stdout.take() {
        out.take(MAX_OUTPUT).read_to_end(&mut stdout)?;
        cut = stdout.len() as u64 >= MAX_OUTPUT;
    }
    let mut stderr = String::new();
    if let Some(mut err) = child.stderr.take() {
        _ = err.read_to_string(&mut stderr);
    }
    if cut {
        _ = child.kill();
    }
    let status = child.wait()?;
    _ = writer.join();
    if !status.success() && !cut {
        let mut error = clean_error(&stderr, conn);
        // "connect failed: Connection refused": nothing listens at that
        // address on the SSH host.
        if let Some((ssh, host, port)) = tunnel {
            for message in ssh_tunnel::take_messages(ssh, host, port) {
                error.push_str(&format!("\nssh {}: {message}", ssh.target));
            }
        }
        bail!("{error}");
    }
    let text = String::from_utf8_lossy(&stdout);
    let (columns, mut table) = match conn.kind {
        Kind::MySql | Kind::MariaDb => parse_mysql(&text),
        Kind::Postgres | Kind::Sqlite => {
            if !rows && conn.kind == Kind::Postgres {
                // psql prints the command's tag: "UPDATE 3", "CREATE TABLE".
                return Ok(Outcome::Done(
                    text.lines()
                        .rfind(|l| !l.trim().is_empty())
                        .unwrap_or("Done")
                        .trim()
                        .to_string(),
                ));
            }
            let mut parsed = crate::csv_view::parse(&text, b',', usize::MAX);
            if parsed.is_empty() {
                (Vec::new(), Vec::new())
            } else {
                let columns = parsed.remove(0);
                (columns, parsed)
            }
        }
    };
    if cut {
        table.pop();
    }
    if !rows && columns == ["affected_rows"] {
        let n = table
            .first()
            .and_then(|r| r.first())
            .cloned()
            .unwrap_or_default();
        let n = n.parse::<i64>().map(|n| n.max(0)).unwrap_or(0);
        return Ok(Outcome::Done(format!(
            "{n} {} affected",
            if n == 1 { "row" } else { "rows" }
        )));
    }
    if columns.is_empty() {
        return Ok(Outcome::Done("Done".into()));
    }
    Ok(Outcome::Rows {
        columns,
        rows: table,
        cut,
    })
}

/// The client's error without its noise ("ERROR 1146 (42S02) at line 1: …").
fn clean_error(stderr: &str, conn: &Connection) -> String {
    let text = stderr.trim();
    if text.is_empty() {
        return "the database client failed".into();
    }
    if let Via::Container { name, .. } = &conn.via
        && (text.contains("is not running")
            || text.contains("No such container")
            || text.contains("no such container"))
    {
        return format!("the container {name} is not running");
    }
    let re = regex::Regex::new(r"^ERROR (\d+) \(([0-9A-Z]+)\) at line \d+: ").expect("pattern");
    text.lines()
        .filter(|l| {
            !l.starts_with("mysql: [Warning]")
                && !l.contains("Deprecated program name")
                // MariaDB 11.4's client, signing in without a password.
                && !l.starts_with("WARNING: option --ssl-verify-server-cert")
        })
        .map(|l| re.replace(l, "ERROR $1 ($2): ").to_string())
        .collect::<Vec<_>>()
        .join("\n")
}

/// `mysql --batch`: tab-separated, with \t \n \\ \0 escaped; the first line
/// names the columns.
fn parse_mysql(text: &str) -> (Vec<String>, Vec<Vec<String>>) {
    let unescape = |field: &str| {
        let mut out = String::with_capacity(field.len());
        let mut chars = field.chars();
        while let Some(c) = chars.next() {
            if c == '\\' {
                match chars.next() {
                    Some('n') => out.push('\n'),
                    Some('t') => out.push('\t'),
                    Some('r') => out.push('\r'),
                    Some('0') => out.push('\0'),
                    Some('\\') => out.push('\\'),
                    Some(other) => {
                        out.push('\\');
                        out.push(other);
                    }
                    None => out.push('\\'),
                }
            } else {
                out.push(c);
            }
        }
        out
    };
    let mut lines = text.lines();
    let Some(header) = lines.next() else {
        return (Vec::new(), Vec::new());
    };
    let columns = header.split('\t').map(unescape).collect();
    let rows = lines
        .map(|l| l.split('\t').map(unescape).collect())
        .collect();
    (columns, rows)
}

// -------------------------------------------------------------- schema

#[derive(Clone, Debug, PartialEq)]
pub struct Table {
    /// PostgreSQL's schema, when not "public".
    pub schema: Option<String>,
    pub name: String,
    pub view: bool,
}

impl Table {
    pub fn qualified(&self, kind: Kind) -> String {
        match &self.schema {
            Some(schema) => format!("{}.{}", kind.quote(schema), kind.quote(&self.name)),
            None => kind.quote(&self.name),
        }
    }

    pub fn display(&self) -> String {
        match &self.schema {
            Some(schema) => format!("{schema}.{}", self.name),
            None => self.name.clone(),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct ColumnInfo {
    pub name: String,
    pub type_name: String,
    pub key: bool,
    pub nullable: bool,
}

fn literal(s: &str) -> String {
    format!("'{}'", s.replace('\'', "''"))
}

fn rows_of(outcome: Outcome) -> Vec<Vec<String>> {
    match outcome {
        Outcome::Rows { rows, .. } => rows,
        Outcome::Done(_) => Vec::new(),
    }
}

pub fn tables(conn: &Connection) -> anyhow::Result<Vec<Table>> {
    let sql = match conn.kind {
        Kind::MySql | Kind::MariaDb => {
            "SELECT TABLE_NAME, TABLE_TYPE FROM information_schema.TABLES WHERE TABLE_SCHEMA = DATABASE() ORDER BY TABLE_NAME"
        }
        Kind::Postgres => {
            "SELECT table_schema, table_name, table_type FROM information_schema.tables \
             WHERE table_schema NOT IN ('pg_catalog', 'information_schema') ORDER BY table_schema <> 'public', table_schema, table_name"
        }
        Kind::Sqlite => {
            "SELECT name, type FROM sqlite_master WHERE type IN ('table', 'view') AND name NOT LIKE 'sqlite_%' ORDER BY name"
        }
    };
    Ok(rows_of(run(conn, sql)?)
        .into_iter()
        .filter_map(|r| match conn.kind {
            Kind::Postgres => Some(Table {
                schema: (r.first()? != "public").then(|| r[0].clone()),
                name: r.get(1)?.clone(),
                view: r.get(2)?.contains("VIEW"),
            }),
            _ => Some(Table {
                schema: None,
                name: r.first()?.clone(),
                view: r.get(1)?.to_ascii_uppercase().contains("VIEW"),
            }),
        })
        .collect())
}

pub fn columns(conn: &Connection, table: &Table) -> anyhow::Result<Vec<ColumnInfo>> {
    let name = literal(&table.name);
    let sql = match conn.kind {
        Kind::MySql | Kind::MariaDb => format!(
            "SELECT COLUMN_NAME, COLUMN_TYPE, COLUMN_KEY, IS_NULLABLE FROM information_schema.COLUMNS \
             WHERE TABLE_SCHEMA = DATABASE() AND TABLE_NAME = {name} ORDER BY ORDINAL_POSITION"
        ),
        Kind::Postgres => {
            let schema = literal(table.schema.as_deref().unwrap_or("public"));
            format!(
                "SELECT c.column_name, c.data_type, CASE WHEN EXISTS (SELECT 1 FROM information_schema.table_constraints t \
                 JOIN information_schema.key_column_usage k ON k.constraint_name = t.constraint_name AND k.table_schema = t.table_schema \
                 AND k.table_name = t.table_name WHERE t.constraint_type = 'PRIMARY KEY' AND t.table_schema = c.table_schema \
                 AND t.table_name = c.table_name AND k.column_name = c.column_name) THEN 'PRI' ELSE '' END, c.is_nullable \
                 FROM information_schema.columns c WHERE c.table_schema = {schema} AND c.table_name = {name} ORDER BY c.ordinal_position"
            )
        }
        Kind::Sqlite => format!(
            "SELECT name, type, CASE WHEN pk > 0 THEN 'PRI' ELSE '' END, CASE WHEN \"notnull\" THEN 'NO' ELSE 'YES' END \
             FROM pragma_table_info({name})"
        ),
    };
    Ok(rows_of(run(conn, &sql)?)
        .into_iter()
        .filter_map(|r| {
            Some(ColumnInfo {
                name: r.first()?.clone(),
                type_name: r.get(1)?.clone(),
                key: r.get(2)? == "PRI",
                nullable: r.get(3)? == "YES",
            })
        })
        .collect())
}

/// The first rows of a table.
pub fn table_data_sql(kind: Kind, table: &Table) -> String {
    format!("SELECT * FROM {} LIMIT 500", table.qualified(kind))
}

/// A database's tables and views with their columns, for completing names
/// in SQL.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Schema {
    pub tables: Vec<SchemaTable>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct SchemaTable {
    /// As written in SQL: "users", or "audit.log" outside PostgreSQL's
    /// public schema.
    pub name: String,
    /// Name and type.
    pub columns: Vec<(String, String)>,
}

impl Schema {
    pub fn table(&self, name: &str) -> Option<&SchemaTable> {
        let name = name.trim_matches(|c| c == '`' || c == '"');
        self.tables.iter().find(|t| {
            t.name.eq_ignore_ascii_case(name)
                || t.name
                    .rsplit('.')
                    .next()
                    .is_some_and(|n| n.eq_ignore_ascii_case(name))
        })
    }
}

/// Every column of every table, in one query.
pub fn schema(conn: &Connection) -> anyhow::Result<Schema> {
    let sql = match conn.kind {
        Kind::MySql | Kind::MariaDb => {
            "SELECT TABLE_NAME, COLUMN_NAME, COLUMN_TYPE FROM information_schema.COLUMNS \
             WHERE TABLE_SCHEMA = DATABASE() ORDER BY TABLE_NAME, ORDINAL_POSITION"
        }
        Kind::Postgres => {
            "SELECT CASE WHEN table_schema = 'public' THEN table_name ELSE table_schema || '.' || table_name END, \
             column_name, data_type FROM information_schema.columns \
             WHERE table_schema NOT IN ('pg_catalog', 'information_schema') \
             ORDER BY table_schema <> 'public', table_schema, table_name, ordinal_position"
        }
        Kind::Sqlite => {
            "SELECT m.name, p.name, p.type FROM sqlite_master m JOIN pragma_table_info(m.name) p \
             WHERE m.type IN ('table', 'view') AND m.name NOT LIKE 'sqlite_%' ORDER BY m.name, p.cid"
        }
    };
    let mut schema = Schema::default();
    for row in rows_of(run(conn, sql)?) {
        let (Some(table), Some(column)) = (row.first(), row.get(1)) else {
            continue;
        };
        let type_name = row.get(2).cloned().unwrap_or_default();
        match schema.tables.last_mut().filter(|t| t.name == *table) {
            Some(last) => last.columns.push((column.clone(), type_name)),
            None => schema.tables.push(SchemaTable {
                name: table.clone(),
                columns: vec![(column.clone(), type_name)],
            }),
        }
    }
    Ok(schema)
}

/// The table a query reads, when it reads one: `SELECT … FROM users WHERE …`
/// gives "users"; a join, a subquery or no FROM gives nothing.
pub fn source_table(sql: &str) -> Option<String> {
    let lower = sql.to_ascii_lowercase();
    let words: Vec<&str> = lower.split_whitespace().collect();
    if words.first() != Some(&"select") || words.contains(&"join") {
        return None;
    }
    let from = lower.find(" from ").or_else(|| lower.find("\nfrom "))? + " from ".len();
    let name: String = sql[from..]
        .trim_start()
        .chars()
        .take_while(|c| c.is_alphanumeric() || matches!(c, '_' | '.' | '`' | '"' | '$'))
        .collect();
    (!name.is_empty() && !name.starts_with('(')).then_some(name)
}

/// Rows as CSV, the first being the column names; NULL is an empty field.
pub fn csv_text(columns: &[String], rows: &[Vec<String>]) -> String {
    let field = |s: &str| {
        if s == "NULL" {
            String::new()
        } else if s.contains([',', '"', '\n', '\r']) || s.starts_with(' ') || s.ends_with(' ') {
            format!("\"{}\"", s.replace('"', "\"\""))
        } else {
            s.to_string()
        }
    };
    let mut text = String::new();
    for row in std::iter::once(columns).chain(rows.iter().map(Vec::as_slice)) {
        text.push_str(&row.iter().map(|c| field(c)).collect::<Vec<_>>().join(","));
        text.push('\n');
    }
    text
}

/// Rows as INSERT statements into `table` (written as SQL has it already,
/// quoted or not). NULL stays NULL, numbers stay numbers, the rest is
/// quoted.
pub fn insert_statements(
    kind: Kind,
    table: &str,
    columns: &[String],
    rows: &[Vec<String>],
) -> String {
    let names = columns
        .iter()
        .map(|c| kind.quote(c))
        .collect::<Vec<_>>()
        .join(", ");
    let value = |v: &str| {
        let number = !v.is_empty()
            && v.parse::<f64>().is_ok_and(f64::is_finite)
            && !(v.len() > 1 && v.starts_with('0') && !v.starts_with("0."))
            && !v.starts_with('+');
        if v == "NULL" {
            "NULL".to_string()
        } else if number {
            v.to_string()
        } else if kind.mysql_family() {
            format!("'{}'", v.replace('\\', "\\\\").replace('\'', "''"))
        } else {
            format!("'{}'", v.replace('\'', "''"))
        }
    };
    let mut text = String::new();
    for row in rows {
        let values = row.iter().map(|v| value(v)).collect::<Vec<_>>().join(", ");
        text.push_str(&format!(
            "INSERT INTO {table} ({names}) VALUES ({values});\n"
        ));
    }
    text
}

// ---------------------------------------------------------- statements

/// The statements of `text`: ranges between `;`s outside quotes, comments
/// and PostgreSQL's $$-quoting, trimmed, empty ones left out.
pub fn statements(text: &str) -> Vec<Range<usize>> {
    let bytes = text.as_bytes();
    let mut out = Vec::new();
    let (mut start, mut i) = (0, 0);
    let push = |out: &mut Vec<Range<usize>>, range: Range<usize>| {
        let piece = &text[range.clone()];
        let lead = piece.len() - piece.trim_start().len();
        let trimmed = piece.trim();
        if !strip_leading_comments(trimmed).is_empty() {
            out.push(range.start + lead..range.start + lead + trimmed.len());
        }
    };
    while i < bytes.len() {
        match bytes[i] {
            q @ (b'\'' | b'"' | b'`') => {
                i += 1;
                while i < bytes.len() {
                    if bytes[i] == b'\\' && q != b'`' {
                        i += 2;
                        continue;
                    }
                    if bytes[i] == q {
                        if bytes.get(i + 1) == Some(&q) {
                            i += 2;
                            continue;
                        }
                        break;
                    }
                    i += 1;
                }
            }
            b'-' if bytes.get(i + 1) == Some(&b'-') => {
                while i < bytes.len() && bytes[i] != b'\n' {
                    i += 1;
                }
            }
            b'#' => {
                while i < bytes.len() && bytes[i] != b'\n' {
                    i += 1;
                }
            }
            b'/' if bytes.get(i + 1) == Some(&b'*') => {
                i = text[i + 2..]
                    .find("*/")
                    .map_or(bytes.len(), |end| i + 2 + end + 1);
            }
            b'$' => {
                // $$ … $$ or $tag$ … $tag$.
                let tag_end = text[i + 1..].find('$').map(|e| i + 1 + e);
                if let Some(end) = tag_end.filter(|&e| {
                    text[i + 1..e]
                        .chars()
                        .all(|c| c.is_alphanumeric() || c == '_')
                }) {
                    let tag = &text[i..=end];
                    i = text[end + 1..]
                        .find(tag)
                        .map_or(bytes.len(), |close| end + 1 + close + tag.len() - 1);
                }
            }
            b';' => {
                push(&mut out, start..i);
                start = i + 1;
            }
            _ => {}
        }
        i += 1;
    }
    push(&mut out, start..bytes.len());
    out
}

/// The statement the caret is in, or the one just before it.
pub fn statement_at(text: &str, offset: usize) -> Option<Range<usize>> {
    let all = statements(text);
    all.iter()
        .find(|r| r.start <= offset && offset <= r.end)
        .or_else(|| all.iter().rev().find(|r| r.end <= offset))
        .or(all.first())
        .cloned()
}

// ------------------------------------------------------------ detection

/// Every connection of the project in `root`: found and configured.
pub fn detect(root: &Path, containers: &[Container]) -> (Vec<Connection>, Vec<String>) {
    let mut found = Vec::new();
    let mut problems = Vec::new();
    let ddev = ddev(root, containers);
    let has_ddev = ddev.is_some();
    found.extend(ddev);
    found.extend(dotenv_connections(root, containers, has_ddev));
    found.extend(compose_connections(root, containers, &found));
    found.extend(sqlite_files(root));
    for (path, source, yours) in [
        (
            root.join(".devixar/databases.toml"),
            "databases.toml",
            false,
        ),
        (user_config_path(), "your databases.toml", true),
    ] {
        // Its password_command is a shell command, run when connecting.
        if source == "databases.toml" && path.exists() && !crate::trust::is_trusted(root) {
            problems.push(format!(
                "{}: not read in restricted mode; trust the project to use it.",
                path.display()
            ));
            continue;
        }
        match configured(&path, root, source, yours) {
            Ok(list) => found.extend(list),
            Err(err) => problems.push(format!("{}: {err:#}", path.display())),
        }
    }
    let mut seen = std::collections::HashSet::new();
    found.retain(|c| seen.insert(c.id.clone()));
    (found, problems)
}

fn read(path: &Path) -> Option<String> {
    std::fs::read_to_string(path).ok()
}

/// A nested YAML value: `database:` → `  type: postgres`.
fn yaml_nested(text: &str, section: &str, key: &str) -> Option<String> {
    let mut inside = false;
    for line in text.lines() {
        let indented = line.starts_with([' ', '\t']);
        if !indented {
            inside = line
                .trim_end()
                .strip_suffix(':')
                .is_some_and(|k| k.trim() == section);
            continue;
        }
        if inside
            && let Some(rest) = line
                .trim_start()
                .strip_prefix(key)
                .and_then(|r| r.trim_start().strip_prefix(':'))
        {
            let value = rest.split('#').next()?.trim().trim_matches(['"', '\'']);
            return (!value.is_empty()).then(|| value.to_string());
        }
    }
    None
}

fn yaml_top(text: &str, key: &str) -> Option<String> {
    text.lines().find_map(|line| {
        let rest = line.strip_prefix(key)?.trim_start().strip_prefix(':')?;
        let value = rest.split('#').next()?.trim().trim_matches(['"', '\'']);
        (!value.is_empty()).then(|| value.to_string())
    })
}

fn engine_of(name: &str, containers: &[Container]) -> Engine {
    containers
        .iter()
        .find(|c| c.name == name)
        .map_or(Engine::Docker, |c| c.engine)
}

fn ddev(root: &Path, containers: &[Container]) -> Option<Connection> {
    let config = read(&root.join(".ddev/config.yaml"))?;
    let name = yaml_top(&config, "name").unwrap_or_else(|| {
        root.file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("ddev")
            .to_lowercase()
    });
    let kind = yaml_nested(&config, "database", "type")
        .and_then(|t| Kind::parse(&t))
        .unwrap_or(Kind::MariaDb);
    let container = format!("ddev-{name}-db");
    Some(Connection {
        id: "ddev".into(),
        name: format!("DDEV {name}"),
        source: "DDEV".into(),
        kind,
        via: Via::Container {
            engine: engine_of(&container, containers),
            name: container,
        },
        host: None,
        port: None,
        // The container's own client settings sign in (as `ddev mysql`
        // and `ddev psql` do).
        user: None,
        password: None,
        database: Some("db".into()),
        path: None,
        ssh: None,
    })
}

/// `.env` then `.env.local` (later wins), as Laravel and Symfony read them.
fn dotenv(root: &Path) -> std::collections::HashMap<String, String> {
    let mut vars = std::collections::HashMap::new();
    for file in [".env", ".env.local"] {
        let Some(text) = read(&root.join(file)) else {
            continue;
        };
        for line in text.lines() {
            let line = line.trim();
            if line.starts_with('#') || line.is_empty() {
                continue;
            }
            let line = line.strip_prefix("export ").unwrap_or(line);
            let Some((key, value)) = line.split_once('=') else {
                continue;
            };
            let value = value.trim();
            let value = if let Some(v) = value.strip_prefix('"').and_then(|v| v.rsplit_once('"')) {
                v.0.to_string()
            } else if let Some(v) = value.strip_prefix('\'').and_then(|v| v.rsplit_once('\'')) {
                v.0.to_string()
            } else {
                value.split(" #").next().unwrap_or(value).trim().to_string()
            };
            vars.insert(key.trim().to_string(), value);
        }
    }
    vars
}

fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && let Some(byte) = s
                .get(i + 1..i + 3)
                .and_then(|h| u8::from_str_radix(h, 16).ok())
        {
            out.push(byte);
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// A database URL: `mysql://user:pass@host:3306/db?…`, `sqlite:///path`.
struct Url {
    kind: Kind,
    user: Option<String>,
    password: Option<String>,
    host: Option<String>,
    port: Option<u16>,
    database: Option<String>,
}

fn parse_url(url: &str) -> Option<Url> {
    let (scheme, rest) = url.split_once("://")?;
    let kind = Kind::parse(scheme.split('+').next()?)?;
    let rest = rest.split(['?', '#']).next()?;
    if kind == Kind::Sqlite {
        return Some(Url {
            kind,
            user: None,
            password: None,
            host: None,
            port: None,
            database: Some(rest.to_string()),
        });
    }
    let (auth, location) = match rest.rsplit_once('@') {
        Some((auth, location)) => (Some(auth), location),
        None => (None, rest),
    };
    let (user, password) =
        match auth.map(|a| a.split_once(':').map_or((a, None), |(u, p)| (u, Some(p)))) {
            Some((u, p)) => (
                Some(percent_decode(u)).filter(|u| !u.is_empty()),
                p.map(percent_decode),
            ),
            None => (None, None),
        };
    let (hostport, database) = location
        .split_once('/')
        .map_or((location, None), |(h, d)| (h, Some(d)));
    let (host, port) = match hostport.rsplit_once(':') {
        Some((h, p)) if p.chars().all(|c| c.is_ascii_digit()) => (h, p.parse().ok()),
        _ => (hostport, None),
    };
    Some(Url {
        kind,
        user,
        password,
        host: (!host.is_empty()).then(|| host.to_string()),
        port,
        database: database.filter(|d| !d.is_empty()).map(percent_decode),
    })
}

/// A host that names a Compose service (Laravel Sail's `mysql`, `db` …) is
/// reached inside that service's container.
fn service_container<'a>(
    host: &str,
    root: &Path,
    containers: &'a [Container],
) -> Option<&'a Container> {
    let local = matches!(host, "localhost" | "127.0.0.1" | "::1")
        || host.parse::<std::net::IpAddr>().is_ok();
    if local {
        return None;
    }
    containers
        .iter()
        .find(|c| c.belongs_to(root) && c.service.as_deref() == Some(host))
}

fn dotenv_connections(root: &Path, containers: &[Container], has_ddev: bool) -> Vec<Connection> {
    let vars = dotenv(root);
    let get = |k: &str| vars.get(k).filter(|v| !v.is_empty()).cloned();
    let mut out = Vec::new();
    let mut add = |id: &str, name: String, url: Url| {
        // DDEV's own `db` host: the DDEV connection has it.
        if has_ddev && url.host.as_deref() == Some("db") {
            return;
        }
        let mut conn = Connection {
            id: id.into(),
            name,
            source: ".env".into(),
            kind: url.kind,
            via: Via::Host,
            host: url.host.clone(),
            port: url.port,
            user: url.user,
            password: url.password.map(Secret::Plain),
            database: url.database.clone(),
            path: None,
            ssh: None,
        };
        if url.kind == Kind::Sqlite {
            let path = url
                .database
                .unwrap_or_else(|| "database/database.sqlite".into());
            let path = path.replace("%kernel.project_dir%", &root.to_string_lossy());
            let path = PathBuf::from(&path);
            conn.path = Some(if path.is_absolute() {
                path
            } else {
                root.join(path)
            });
            conn.database = None;
            conn.host = None;
        } else if let Some(container) = url
            .host
            .as_deref()
            .and_then(|h| service_container(h, root, containers))
        {
            conn.via = Via::Container {
                engine: container.engine,
                name: container.name.clone(),
            };
            conn.host = None;
            conn.port = None;
        }
        out.push(conn);
    };
    if let Some(kind) = get("DB_CONNECTION").and_then(|k| Kind::parse(&k)) {
        let database = get("DB_DATABASE");
        add(
            "env-laravel",
            format!("{} (.env)", database.as_deref().unwrap_or("Laravel")),
            Url {
                kind,
                user: get("DB_USERNAME"),
                password: get("DB_PASSWORD"),
                host: get("DB_HOST"),
                port: get("DB_PORT").and_then(|p| p.parse().ok()),
                database,
            },
        );
    }
    if let Some(url) = get("DATABASE_URL").and_then(|u| parse_url(&u)) {
        let name = url
            .database
            .clone()
            .unwrap_or_else(|| url.kind.label().into());
        let name = Path::new(&name)
            .file_name()
            .map_or(name.clone(), |n| n.to_string_lossy().into_owned());
        add("env-database-url", format!("{name} (DATABASE_URL)"), url);
    }
    out
}

fn compose_connections(
    root: &Path,
    containers: &[Container],
    found: &[Connection],
) -> Vec<Connection> {
    containers
        .iter()
        .filter(|c| c.belongs_to(root) && !c.name.starts_with("ddev-"))
        .filter_map(|c| {
            let image = c.image.to_ascii_lowercase();
            let kind = if image.contains("mariadb") {
                Kind::MariaDb
            } else if image.contains("mysql") || image.contains("percona") {
                Kind::MySql
            } else if image.contains("postgres")
                || image.contains("postgis")
                || image.contains("timescale")
            {
                Kind::Postgres
            } else {
                return None;
            };
            let covered = found
                .iter()
                .any(|f| matches!(&f.via, Via::Container { name, .. } if *name == c.name));
            (!covered).then(|| Connection {
                id: format!("compose-{}", c.name),
                name: c.label().to_string(),
                source: "Compose".into(),
                kind,
                via: Via::Container {
                    engine: c.engine,
                    name: c.name.clone(),
                },
                host: None,
                port: None,
                user: None,
                password: None,
                database: None,
                path: None,
                ssh: None,
            })
        })
        .collect()
}

/// SQLite files near the top of the project.
fn sqlite_files(root: &Path) -> Vec<Connection> {
    const SKIP: &[&str] = &[
        ".git",
        "node_modules",
        "vendor",
        "target",
        ".ddev",
        ".venv",
        "venv",
        "dist",
        "build",
    ];
    let mut found = Vec::new();
    let mut dirs = vec![(root.to_path_buf(), 0)];
    while let Some((dir, depth)) = dirs.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let name = entry.file_name().to_string_lossy().into_owned();
            if path.is_dir() {
                if depth < 3 && !SKIP.contains(&name.as_str()) && !name.starts_with('.') {
                    dirs.push((path, depth + 1));
                }
                continue;
            }
            let ext = path
                .extension()
                .and_then(|e| e.to_str())
                .unwrap_or_default()
                .to_ascii_lowercase();
            if !matches!(ext.as_str(), "sqlite" | "sqlite3" | "db" | "db3") {
                continue;
            }
            let mut header = [0u8; 16];
            let is_sqlite = std::fs::File::open(&path)
                .and_then(|mut f| f.read_exact(&mut header))
                .is_ok()
                && &header == b"SQLite format 3\0";
            if is_sqlite && found.len() < 10 {
                let relative = path
                    .strip_prefix(root)
                    .unwrap_or(&path)
                    .to_string_lossy()
                    .into_owned();
                found.push(Connection {
                    id: format!("sqlite-{relative}"),
                    name: path
                        .file_name()
                        .map_or(relative.clone(), |n| n.to_string_lossy().into_owned()),
                    source: "SQLite file".into(),
                    kind: Kind::Sqlite,
                    via: Via::Host,
                    host: None,
                    port: None,
                    user: None,
                    password: None,
                    database: None,
                    path: Some(path),
                    ssh: None,
                });
            }
        }
    }
    found.sort_by(|a, b| a.name.cmp(&b.name));
    found
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ConfigFile {
    #[serde(default)]
    database: Vec<ConfigEntry>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ConfigEntry {
    name: String,
    #[serde(rename = "type")]
    kind: Option<String>,
    url: Option<String>,
    host: Option<String>,
    port: Option<u16>,
    user: Option<String>,
    password: Option<String>,
    password_env: Option<String>,
    password_command: Option<String>,
    database: Option<String>,
    path: Option<PathBuf>,
    container: Option<String>,
    engine: Option<String>,
    /// Your own file only: the project folders it shows in; every project
    /// without it.
    projects: Option<Vec<String>>,
    ssh: Option<String>,
    ssh_port: Option<u16>,
    ssh_key: Option<String>,
}

/// The user's own databases.toml: never in a project, so never committed.
pub fn user_config_path() -> PathBuf {
    crate::settings::config_dir().join("databases.toml")
}

/// `~/shop` as the home folder's `shop`.
fn expand_home(path: &str) -> PathBuf {
    let rest = path.strip_prefix("~/").or_else(|| path.strip_prefix("~\\"));
    match (rest, dirs::home_dir()) {
        (Some(rest), Some(home)) => home.join(rest),
        (None, Some(home)) if path == "~" => home,
        _ => PathBuf::from(path),
    }
}

fn same_folder(a: &Path, b: &Path) -> bool {
    let canonical = |p: &Path| p.canonicalize().unwrap_or_else(|_| p.to_path_buf());
    canonical(a) == canonical(b)
}

/// A project folder as written in `projects`: from the home folder, `~/shop`.
fn project_entry(root: &Path) -> String {
    let shown = match dirs::home_dir().and_then(|home| root.strip_prefix(home).ok()) {
        Some(rest) if !rest.as_os_str().is_empty() => format!("~/{}", rest.display()),
        _ => root.display().to_string(),
    };
    toml::Value::String(shown).to_string()
}

/// Whether the user's databases.toml names this project already.
pub fn names_project(text: &str, root: &Path) -> bool {
    text.contains(&project_entry(root)) || text.contains(&root.display().to_string())
}

/// The connections of a databases.toml: the project's, or the user's own
/// (`yours`), where an entry can name the projects it is for.
fn configured(
    path: &Path,
    root: &Path,
    source: &str,
    yours: bool,
) -> anyhow::Result<Vec<Connection>> {
    let Some(text) = read(path) else {
        return Ok(Vec::new());
    };
    let file: ConfigFile = toml::from_str(&text)?;
    file.database
        .into_iter()
        .filter_map(|e| {
            let Some(projects) = &e.projects else {
                return Some(Ok(e));
            };
            if !yours {
                return Some(Err(anyhow!(
                    "{}: projects belongs in your own {}; this file is the project's",
                    e.name,
                    user_config_path().display()
                )));
            }
            let mut folders = projects.iter().map(|p| expand_home(p));
            if let Some(odd) = projects.iter().find(|p| !expand_home(p).is_absolute()) {
                return Some(Err(anyhow!(
                    "{}: projects lists project folders, as /home/me/shop or ~/shop, not {odd:?}",
                    e.name
                )));
            }
            folders.any(|f| same_folder(&f, root)).then_some(Ok(e))
        })
        .map(|e| {
            let e = e?;
            let url = e
                .url
                .as_deref()
                .map(|u| {
                    parse_url(u).ok_or_else(|| anyhow!("{}: url is not a database URL", e.name))
                })
                .transpose()?;
            let kind = match (&e.kind, &url) {
                (Some(k), _) => Kind::parse(k).ok_or_else(|| {
                    anyhow!(
                        "{}: type must be mysql, mariadb, postgres or sqlite",
                        e.name
                    )
                })?,
                (None, Some(url)) => url.kind,
                (None, None) if e.path.is_some() => Kind::Sqlite,
                (None, None) => bail!(
                    "{}: give its type (mysql, mariadb, postgres, sqlite) or url",
                    e.name
                ),
            };
            let password = match (e.password, e.password_env, e.password_command) {
                (Some(p), _, _) => Some(Secret::Plain(p)),
                (_, Some(var), _) => Some(Secret::Env(var)),
                (_, _, Some(cmd)) => Some(Secret::Command(cmd)),
                _ => url
                    .as_ref()
                    .and_then(|u| u.password.clone())
                    .map(Secret::Plain),
            };
            let via = match e.container {
                Some(name) => {
                    let engine = match e.engine.as_deref() {
                        Some("podman") => Engine::Podman,
                        Some("docker") | None => Engine::Docker,
                        Some(other) => {
                            bail!("{}: engine must be docker or podman, not {other}", e.name)
                        }
                    };
                    Via::Container { engine, name }
                }
                None => Via::Host,
            };
            let ssh = match (e.ssh, e.ssh_port, e.ssh_key) {
                (Some(target), port, key) => {
                    if matches!(via, Via::Container { .. }) {
                        bail!("{}: ssh and container do not go together", e.name);
                    }
                    if kind == Kind::Sqlite {
                        bail!(
                            "{}: ssh is for MySQL, MariaDB and PostgreSQL; SQLite files are read here",
                            e.name
                        );
                    }
                    let ssh = Ssh {
                        target,
                        port,
                        key: key.map(|k| expand_home(&k)),
                    };
                    ssh.check().map_err(|err| anyhow!("{}: {err}", e.name))?;
                    Some(ssh)
                }
                (None, None, None) => None,
                (None, ..) => bail!(
                    "{}: ssh_port and ssh_key go with ssh = \"user@host\"",
                    e.name
                ),
            };
            let sqlite_path = e.path.or_else(|| {
                (kind == Kind::Sqlite)
                    .then(|| {
                        url.as_ref()
                            .and_then(|u| u.database.clone())
                            .map(PathBuf::from)
                    })
                    .flatten()
            });
            Ok(Connection {
                id: format!("config-{}", e.name),
                name: e.name,
                source: source.into(),
                kind,
                via,
                host: e.host.or_else(|| url.as_ref().and_then(|u| u.host.clone())),
                port: e.port.or_else(|| url.as_ref().and_then(|u| u.port)),
                user: e.user.or_else(|| url.as_ref().and_then(|u| u.user.clone())),
                password,
                database: e.database.or_else(|| {
                    url.as_ref()
                        .filter(|u| u.kind != Kind::Sqlite)
                        .and_then(|u| u.database.clone())
                }),
                path: sqlite_path.map(|p| if p.is_absolute() { p } else { root.join(p) }),
                ssh,
            })
        })
        .collect()
}

/// The commented example added to a new `.devixar/databases.toml`.
pub const CONFIG_TEMPLATE: &str = r#"# Database connections for the Databases tool window, shared with everyone
# who has the project: this file can be committed. Found by Devixar without
# it: DDEV, Laravel/Symfony .env, Compose database containers, SQLite files.
#
# Keep passwords out of it: use password_env or password_command. A
# connection only you should have (production, your own account) goes in
# your own databases.toml instead, limited to this project: the plus
# button's "Only for Me".
#
# [[database]]
# name = "Staging"
# type = "postgres"                 # mysql, mariadb, postgres, sqlite
# host = "127.0.0.1"
# port = 5432
# user = "app"
# database = "app"
# password_env = "STAGING_DB_PASSWORD"
# # password_command = "secret-tool lookup service staging-db"
# # url = "mysql://app@127.0.0.1:3306/app"   # instead of host, port, user, database
# # container = "myapp-db-1"        # run the client inside this container
# # engine = "podman"               # docker (default) or podman
# # ssh = "deploy@staging.example.com"   # through an SSH tunnel; host is then
# #                                      # as the SSH host sees it
#
# [[database]]
# name = "Local data"
# path = "var/data.db"              # SQLite, relative to the project
"#;

/// The head of a new user's databases.toml.
const USER_CONFIG_HEAD: &str = r#"# Your database connections. This file is in no project, so it is never
# committed. A connection with projects shows only in those projects;
# without projects, in every project. The same keys as a project's
# .devixar/databases.toml, and projects.
"#;

/// The commented example added to the user's databases.toml for a project.
pub fn user_template(root: &Path, new_file: bool) -> String {
    let name = root
        .file_name()
        .map_or("project".into(), |n| n.to_string_lossy().into_owned());
    let mut text = String::new();
    if new_file {
        text.push_str(USER_CONFIG_HEAD);
    }
    text.push_str(&format!(
        r#"
# Only in {name}: remove the # signs and fill in.
#
# [[database]]
# name = "{name} production"
# projects = [{project}]
# type = "mysql"                    # mysql, mariadb, postgres
# host = "127.0.0.1"                # as the SSH host sees it
# port = 3306
# user = "app"
# database = "app"
# password_command = "secret-tool lookup service {name}-production"
# ssh = "deploy@example.com"        # user@host, a Host of ~/.ssh/config, or ssh://user@host:port
# # ssh_key = "~/.ssh/id_ed25519"   # else your SSH agent's keys
"#,
        project = project_entry(root),
    ));
    text
}

// --------------------------------------------------------------- results

/// Where results and query consoles of the project in `root` are kept.
fn project_dir(base: PathBuf, root: &Path) -> PathBuf {
    use std::hash::{Hash as _, Hasher as _};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    root.hash(&mut hasher);
    let name = root
        .file_name()
        .map_or("project".into(), |n| n.to_string_lossy().into_owned());
    base.join(format!("{name}-{:08x}", hasher.finish() as u32))
}

pub fn consoles_root() -> PathBuf {
    crate::settings::data_dir().join("consoles")
}

/// A name for a file: no separators or odd characters.
fn file_name(s: &str) -> String {
    let name: String = s
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || matches!(c, '-' | '_' | '.' | ' ' | '(' | ')') {
                c
            } else {
                '_'
            }
        })
        .collect();
    name.trim().chars().take(80).collect()
}

/// The query console of a connection: a .sql file whose statements run on it.
pub fn console_path(root: &Path, conn: &Connection) -> PathBuf {
    project_dir(consoles_root(), root).join(format!("{}.sql", file_name(&conn.id)))
}

/// The folder of a connection's table consoles.
pub fn table_consoles_dir(root: &Path, conn: &Connection) -> PathBuf {
    project_dir(consoles_root(), root).join(file_name(&conn.id))
}

/// A table's console: its query, opened from the Databases tool window.
pub fn table_console_path(root: &Path, conn: &Connection, table: &Table) -> PathBuf {
    table_consoles_dir(root, conn).join(format!("{}.sql", file_name(&table.display())))
}

/// The connection a console file belongs to: a connection's console, or
/// one of its tables'.
pub fn console_connection<'a>(
    root: &Path,
    path: &Path,
    connections: &'a [Connection],
) -> Option<&'a Connection> {
    let consoles = project_dir(consoles_root(), root);
    let parent = path.parent()?;
    let name = if parent == consoles {
        path.file_stem()?.to_str()?
    } else if parent.parent()? == consoles {
        parent.file_name()?.to_str()?
    } else {
        return None;
    };
    connections.iter().find(|c| file_name(&c.id) == name)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rows_export_as_csv_and_insert_statements() {
        let columns = vec!["id".to_string(), "note".to_string(), "code".to_string()];
        let rows = vec![
            vec![
                "1".to_string(),
                "it's, \"x\"".to_string(),
                "007".to_string(),
            ],
            vec!["2".to_string(), "NULL".to_string(), "1e3".to_string()],
        ];
        assert_eq!(
            csv_text(&columns, &rows),
            "id,note,code\n1,\"it's, \"\"x\"\"\",007\n2,,1e3\n"
        );
        // Leading zeros keep a value text; NULL stays NULL.
        assert_eq!(
            insert_statements(Kind::Postgres, "users", &columns, &rows),
            "INSERT INTO users (\"id\", \"note\", \"code\") VALUES (1, 'it''s, \"x\"', '007');\n\
             INSERT INTO users (\"id\", \"note\", \"code\") VALUES (2, NULL, 1e3);\n"
        );
        let rows = vec![vec!["1".to_string(), "a\\b".to_string(), "x".to_string()]];
        assert!(insert_statements(Kind::MySql, "`t`", &columns, &rows).contains("'a\\\\b'"));
    }

    #[test]
    fn a_query_names_the_table_it_reads() {
        assert_eq!(
            source_table("SELECT * FROM `users` LIMIT 500").as_deref(),
            Some("`users`")
        );
        assert_eq!(
            source_table("select id\nfrom audit.log where id = 1").as_deref(),
            Some("audit.log")
        );
        assert_eq!(source_table("SELECT * FROM a JOIN b ON a.id = b.id"), None);
        assert_eq!(source_table("UPDATE t SET x = 1"), None);
        assert_eq!(source_table("SELECT 1"), None);
    }

    #[test]
    fn table_consoles_run_on_their_connection() {
        let root = Path::new("/work/shop");
        let conn = Connection {
            id: "ddev:db".into(),
            name: "db".into(),
            source: "DDEV".into(),
            kind: Kind::MariaDb,
            via: Via::Host,
            host: None,
            port: None,
            user: None,
            password: None,
            database: None,
            path: None,
            ssh: None,
        };
        let table = Table {
            schema: None,
            name: "users".into(),
            view: false,
        };
        let path = table_console_path(root, &conn, &table);
        let connections = vec![conn.clone()];
        assert_eq!(console_connection(root, &path, &connections), Some(&conn));
        assert_eq!(
            console_connection(root, &console_path(root, &conn), &connections),
            Some(&conn)
        );
        assert_eq!(
            console_connection(root, Path::new("/work/shop/q.sql"), &connections),
            None
        );
    }

    #[test]
    fn statements_split_outside_quotes_comments_and_dollar_quotes() {
        let text = "SELECT ';' AS a; -- a ; comment\nUPDATE t SET x = 'it''s;' WHERE id = 1;\n\nCREATE FUNCTION f() RETURNS int AS $$ SELECT 1; $$ LANGUAGE sql;\n/* ; */ SELECT 2";
        let parts: Vec<&str> = statements(text).into_iter().map(|r| &text[r]).collect();
        assert_eq!(
            parts,
            [
                "SELECT ';' AS a",
                "-- a ; comment\nUPDATE t SET x = 'it''s;' WHERE id = 1",
                "CREATE FUNCTION f() RETURNS int AS $$ SELECT 1; $$ LANGUAGE sql",
                "/* ; */ SELECT 2"
            ]
        );
        let at = |offset| statement_at(text, offset).map(|r| &text[r]);
        assert_eq!(at(3), Some("SELECT ';' AS a"));
        // Just after a statement's `;`, and in the blank line after one.
        assert_eq!(at(16), Some("SELECT ';' AS a"));
        assert!(
            at(text.find("\n\n").unwrap() + 1)
                .unwrap()
                .contains("UPDATE")
        );
        assert!(statements("  ;\n-- only a comment\n").is_empty());
    }

    #[test]
    fn row_statements_are_told_from_changes() {
        assert!(returns_rows("  -- hi\n select 1"));
        assert!(returns_rows("WITH x AS (SELECT 1) SELECT * FROM x"));
        assert!(returns_rows("(SELECT 1) UNION (SELECT 2)"));
        assert!(!returns_rows("/* x */ UPDATE t SET a = 1"));
        assert!(!returns_rows("insert into t values (1)"));
    }

    #[test]
    fn mysql_batch_output_is_unescaped() {
        let (columns, rows) = parse_mysql("id\tnote\n1\ttwo\\nlines\\tand\\\\slash\n2\tNULL\n");
        assert_eq!(columns, ["id", "note"]);
        assert_eq!(
            rows,
            [vec!["1", "two\nlines\tand\\slash"], vec!["2", "NULL"]]
        );
    }

    #[test]
    fn database_urls_are_read() {
        let url = parse_url("mysql://app:p%40ss@127.0.0.1:3306/shop?serverVersion=8.0").unwrap();
        assert_eq!(
            (url.kind, url.user.as_deref(), url.password.as_deref()),
            (Kind::MySql, Some("app"), Some("p@ss"))
        );
        assert_eq!(
            (url.host.as_deref(), url.port, url.database.as_deref()),
            (Some("127.0.0.1"), Some(3306), Some("shop"))
        );
        let url = parse_url("postgresql://db/app").unwrap();
        assert_eq!(
            (url.kind, url.user, url.host.as_deref(), url.port),
            (Kind::Postgres, None, Some("db"), None)
        );
        let url = parse_url("sqlite:///%kernel.project_dir%/var/data.db").unwrap();
        assert_eq!(
            url.database.as_deref(),
            Some("/%kernel.project_dir%/var/data.db")
        );
    }

    #[test]
    fn ddev_env_and_compose_connections_are_found() {
        let root = std::env::temp_dir().join(format!("devixar-db-test-{}", std::process::id()));
        std::fs::create_dir_all(root.join(".ddev")).unwrap();
        std::fs::write(
            root.join(".ddev/config.yaml"),
            "name: shop\ntype: drupal10\ndatabase:\n    type: postgres\n    version: \"16\"\n",
        )
        .unwrap();
        std::fs::write(root.join(".env"), "DB_CONNECTION=mysql\nDB_HOST=mysql\nDB_DATABASE=laravel\nDB_USERNAME=sail\nDB_PASSWORD=\"secret\"\n").unwrap();
        let container = |name: &str, image: &str, service: &str| Container {
            engine: Engine::Docker,
            id: "1".into(),
            name: name.into(),
            image: image.into(),
            state: "running".into(),
            status: String::new(),
            ports: String::new(),
            project: Some("shop".into()),
            service: Some(service.into()),
            working_dir: Some(root.clone()),
            links: Vec::new(),
        };
        let containers = vec![
            container("shop-mysql-1", "mysql:8", "mysql"),
            container("shop-pg-1", "postgres:16", "pg"),
        ];
        let (found, problems) = detect(&root, &containers);
        assert!(problems.is_empty(), "{problems:?}");
        let ddev = &found[0];
        assert_eq!(
            (ddev.kind, &ddev.via),
            (
                Kind::Postgres,
                &Via::Container {
                    engine: Engine::Docker,
                    name: "ddev-shop-db".into()
                }
            )
        );
        let env = found.iter().find(|c| c.source == ".env").unwrap();
        assert_eq!(
            env.via,
            Via::Container {
                engine: Engine::Docker,
                name: "shop-mysql-1".into()
            }
        );
        assert_eq!(
            (env.user.as_deref(), env.password.clone()),
            (Some("sail"), Some(Secret::Plain("secret".into())))
        );
        // The MySQL container is the .env's; the other one is listed apart.
        let compose: Vec<&str> = found
            .iter()
            .filter(|c| c.source == "Compose")
            .map(|c| c.name.as_str())
            .collect();
        assert_eq!(compose, ["pg"]);
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn configured_connections_read_urls_and_secrets() {
        let dir = std::env::temp_dir().join(format!("devixar-db-config-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("databases.toml");
        std::fs::write(
            &file,
            "[[database]]\nname = \"Stage\"\nurl = \"postgres://app@10.0.0.5:5433/app\"\npassword_env = \"STAGE_PW\"\n\n[[database]]\nname = \"Data\"\npath = \"var/data.db\"\n",
        )
        .unwrap();
        let found = configured(&file, Path::new("/p"), "databases.toml", false).unwrap();
        assert_eq!(
            (found[0].kind, found[0].port, found[0].password.clone()),
            (
                Kind::Postgres,
                Some(5433),
                Some(Secret::Env("STAGE_PW".into()))
            )
        );
        assert_eq!(
            (found[1].kind, found[1].path.clone()),
            (Kind::Sqlite, Some(PathBuf::from("/p/var/data.db")))
        );
        std::fs::write(&file, "[[database]]\nname = \"x\"\n").unwrap();
        assert!(configured(&file, Path::new("/p"), "databases.toml", false).is_err());
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn client_warnings_do_not_hide_the_error() {
        let conn = Connection {
            id: "t".into(),
            name: "t".into(),
            source: "test".into(),
            kind: Kind::MariaDb,
            via: Via::Host,
            host: None,
            port: None,
            user: None,
            password: None,
            database: None,
            path: None,
            ssh: None,
        };
        let stderr = "WARNING: option --ssl-verify-server-cert is disabled, because of an insecure passwordless login.\nERROR 2002 (HY000): Can't connect to server on '127.0.0.1' (115)\n";
        assert_eq!(
            clean_error(stderr, &conn),
            "ERROR 2002 (HY000): Can't connect to server on '127.0.0.1' (115)"
        );
    }

    #[test]
    fn your_connections_can_be_limited_to_projects() {
        let dir = std::env::temp_dir().join(format!("devixar-db-scope-{}", std::process::id()));
        let (shop, blog) = (dir.join("shop"), dir.join("blog"));
        std::fs::create_dir_all(&shop).unwrap();
        std::fs::create_dir_all(&blog).unwrap();
        let file = dir.join("databases.toml");
        let write = |text: &str| std::fs::write(&file, text).unwrap();
        write(&format!(
            "[[database]]\nname = \"Everywhere\"\ntype = \"mysql\"\n\n\
             [[database]]\nname = \"Shop production\"\ntype = \"mysql\"\nprojects = [{:?}]\n\
             ssh = \"deploy@shop.example.com\"\nssh_key = \"~/.ssh/shop\"\n",
            shop.display().to_string()
        ));
        let names = |root: &Path| {
            configured(&file, root, "your databases.toml", true)
                .unwrap()
                .into_iter()
                .map(|c| c.name)
                .collect::<Vec<_>>()
        };
        assert_eq!(names(&shop), ["Everywhere", "Shop production"]);
        assert_eq!(names(&blog), ["Everywhere"]);
        let found = configured(&file, &shop, "your databases.toml", true).unwrap();
        let ssh = found[1].ssh.clone().unwrap();
        assert_eq!(ssh.target, "deploy@shop.example.com");
        assert_eq!(ssh.key, Some(dirs::home_dir().unwrap().join(".ssh/shop")));
        // As the SSH host sees it: its localhost, the usual port.
        assert_eq!(
            found[1].through_ssh().map(|(_, host, port)| (host, port)),
            Some(("127.0.0.1", 3306))
        );
        // The project's own file is the project's already.
        assert!(configured(&file, &shop, "databases.toml", false).is_err());

        for wrong in [
            "projects = [\"shop\"]\ntype = \"mysql\"",
            "type = \"mysql\"\nssh = \"x\"\ncontainer = \"db\"",
            "path = \"a.db\"\nssh = \"x\"",
            "type = \"mysql\"\nssh_key = \"~/.ssh/k\"",
            "type = \"mysql\"\nssh = \"-oProxyCommand=sh\"",
        ] {
            write(&format!("[[database]]\nname = \"x\"\n{wrong}\n"));
            assert!(
                configured(&file, &shop, "your databases.toml", true).is_err(),
                "{wrong}"
            );
        }
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn the_example_for_a_project_works_once_uncommented() {
        let dir = std::env::temp_dir().join(format!("devixar-db-example-{}", std::process::id()));
        let root = dir.join("my shop");
        std::fs::create_dir_all(&root).unwrap();
        let text = user_template(&root, true);
        assert!(names_project(&text, &root));
        assert!(!names_project(&text, &dir.join("blog")));
        let uncommented: String = text
            .lines()
            .skip_while(|l| !l.starts_with("# [[database]]"))
            .map(|l| l.strip_prefix("# ").or(l.strip_prefix('#')).unwrap_or(l))
            .map(|l| format!("{l}\n"))
            .collect();
        let file = dir.join("databases.toml");
        std::fs::write(&file, uncommented).unwrap();
        let found = configured(&file, &root, "your databases.toml", true).unwrap();
        assert_eq!(found.len(), 1, "{text}");
        assert!(found[0].ssh.is_some());
        assert!(
            configured(&file, &dir, "your databases.toml", true)
                .unwrap()
                .is_empty()
        );
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn sqlite_files_run_through_the_client() {
        if crate::languages::which("sqlite3").is_none() {
            return;
        }
        let dir = std::env::temp_dir().join(format!("devixar-db-sqlite-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("t.sqlite");
        let conn = Connection {
            id: "t".into(),
            name: "t".into(),
            source: "test".into(),
            kind: Kind::Sqlite,
            via: Via::Host,
            host: None,
            port: None,
            user: None,
            password: None,
            database: None,
            path: Some(path.clone()),
            ssh: None,
        };
        std::fs::write(&path, b"").unwrap();
        assert_eq!(
            run(
                &conn,
                "CREATE TABLE t (id INTEGER PRIMARY KEY, note TEXT NOT NULL, extra TEXT)"
            )
            .unwrap(),
            Outcome::Done("0 rows affected".into())
        );
        assert_eq!(
            run(&conn, "INSERT INTO t (note) VALUES ('a, \"b\"'), ('c')").unwrap(),
            Outcome::Done("2 rows affected".into())
        );
        let Outcome::Rows { columns, rows, .. } =
            run(&conn, "SELECT * FROM t ORDER BY id;").unwrap()
        else {
            panic!()
        };
        assert_eq!(columns, ["id", "note", "extra"]);
        assert_eq!(
            rows,
            [vec!["1", "a, \"b\"", "NULL"], vec!["2", "c", "NULL"]]
        );
        assert_eq!(
            tables(&conn).unwrap(),
            [Table {
                schema: None,
                name: "t".into(),
                view: false
            }]
        );
        let cols = columns_of(&conn);
        assert_eq!(
            cols,
            [
                ("id".to_string(), true, true),
                ("note".into(), false, false),
                ("extra".into(), false, true)
            ]
        );
        // Every table's columns, for completion.
        assert_eq!(
            schema(&conn).unwrap().table("T").map(|t| t.columns.clone()),
            Some(vec![
                ("id".to_string(), "INTEGER".to_string()),
                ("note".into(), "TEXT".into()),
                ("extra".into(), "TEXT".into())
            ])
        );
        assert!(
            run(&conn, "SELECT * FROM missing")
                .unwrap_err()
                .to_string()
                .contains("no such table")
        );
        std::fs::remove_dir_all(&dir).ok();

        fn columns_of(conn: &Connection) -> Vec<(String, bool, bool)> {
            let table = Table {
                schema: None,
                name: "t".into(),
                view: false,
            };
            super::columns(conn, &table)
                .unwrap()
                .into_iter()
                .map(|c| (c.name, c.key, c.nullable))
                .collect()
        }
    }
}

/// `DEVIXAR_DB_ROOT=/path/to/project cargo test real_project -- --ignored --nocapture`:
/// the project's connections, each with its server version and table count.
#[cfg(test)]
mod real_tests {
    #[test]
    #[ignore]
    fn real_project_connections() {
        let root =
            std::path::PathBuf::from(std::env::var("DEVIXAR_DB_ROOT").expect("DEVIXAR_DB_ROOT"));
        crate::trust::trust_here(&root);
        let (containers, _) = crate::containers::list_all();
        let (found, problems) = super::detect(&root, &containers);
        println!("problems: {problems:?}");
        for conn in &found {
            let version = match conn.kind {
                super::Kind::Sqlite => "SELECT sqlite_version()",
                _ => "SELECT version()",
            };
            let version = super::run(conn, version).map(|o| match o {
                super::Outcome::Rows { rows, .. } => rows
                    .first()
                    .and_then(|r| r.first())
                    .cloned()
                    .unwrap_or_default(),
                super::Outcome::Done(d) => d,
            });
            let tables = super::tables(conn).map(|t| t.len());
            println!(
                "{} [{}] {:?}: version {version:?}, tables {tables:?}",
                conn.name, conn.source, conn.via
            );
        }
    }
}
