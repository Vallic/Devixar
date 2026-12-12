# Databases and containers

Two tool windows on the right side bar: **Databases** (the cylinder) and
**Containers** (the box). Find Action opens them too: "Databases Tool Window"
and "Containers Tool Window".

## Databases

The Databases tool window lists the project's databases: MySQL, MariaDB,
PostgreSQL and SQLite. Click one to see its tables and views, and a table to
see its columns, with the primary key marked and the type beside each.
Double-click a table (or select it and press F4 or Enter) to open it: its
query, `SELECT * FROM users LIMIT 500`, at the top of a tab, and the rows it
gives below. Change the query (remove the `LIMIT`, add a `WHERE`) and press
Ctrl+Enter to run it again; the table opens with it the next time. A query
changed to do more than read is opened and left for you to run. Right-click
a table to copy its name or a `SELECT`. The arrow keys move through the
tree and open and close its items.

### Where connections come from

Devixar finds these without being told:

| Found from | Connection |
| --- | --- |
| `.ddev/config.yaml` | DDEV's database (MariaDB, MySQL or PostgreSQL), signed in as `ddev mysql` and `ddev psql` do |
| `.env`, `.env.local` | Laravel's `DB_CONNECTION`, `DB_HOST` … and Symfony's `DATABASE_URL` |
| Compose containers | A MySQL, MariaDB or PostgreSQL container of the project, with the user and database it was started with |
| SQLite files | `*.sqlite`, `*.sqlite3`, `*.db` files (real SQLite ones) up to three folders deep |

A `.env` host that names one of the project's Compose services (Laravel
Sail's `mysql`, a `db` service) is reached inside that service's container.

The plus button adds a connection of your own, in one of two places:

- **For Everyone with the Project** opens `.devixar/databases.toml`, with a
  commented example the first time. It is part of the project and can be
  committed: everyone who opens the project gets these connections.
- **Only for Me, in This Project** opens your own
  `~/.config/devixar/databases.toml`, with a commented example for this
  project. That file is in no project, so it is never committed: the place
  for production, your own accounts, and anything else others should not
  see.

In your own `databases.toml`, `projects` lists the project folders a
connection shows in; a connection without it shows in every project. It is
read in restricted mode too: it is yours, not the project's.

```toml
[[database]]
name = "Shop production"
projects = ["~/Sites/shop"]          # only in this project
type = "mysql"
user = "app"
database = "shop"
password_command = "secret-tool lookup service shop-production"
ssh = "deploy@shop.example.com"      # through SSH, see below
```

In a project's `.devixar/databases.toml`:

```toml
[[database]]
name = "Staging"
type = "postgres"                   # mysql, mariadb, postgres, sqlite
host = "127.0.0.1"
port = 5432
user = "app"
database = "app"
password_env = "STAGING_DB_PASSWORD"
# password_command = "secret-tool lookup service staging-db"
# url = "mysql://app@127.0.0.1:3306/app"   # instead of host, port, user, database
# container = "myapp-db-1"          # run the client inside this container
# engine = "podman"                 # docker (default) or podman

[[database]]
name = "Local data"
path = "var/data.db"                # SQLite, relative to the project
```

`password = "…"` works too, but keep passwords out of files you commit
(in your own file it stays on your machine, readable by your account):
`password_env` reads an environment variable, `password_command` runs a
command (a keyring lookup, a password manager's CLI) when the connection is
used. The list follows changes to `databases.toml` and the `.env` files; the
refresh button looks again, for containers that started since.

### Through SSH

A database only a server can reach (one that listens on the server's
localhost, or sits behind a bastion) is reached through an SSH tunnel:

```toml
ssh = "deploy@shop.example.com"     # or a Host of ~/.ssh/config, or ssh://user@host:2222
# ssh_port = 2222
# ssh_key = "~/.ssh/id_ed25519"     # else your SSH agent's keys and ~/.ssh/config's
host = "127.0.0.1"                  # as the SSH server sees it (the default)
port = 3306                         # the default for the type
```

Devixar opens the tunnel with your `ssh` the first time the connection is
used, and keeps it open until it quits; a tunnel that dropped (the network
changed, the laptop slept) opens again with the next statement. Your
`~/.ssh/config` applies, ProxyJump included. Nothing is asked while it
connects: sign in with a key in your SSH agent (`ssh-add`) or `ssh_key`,
and accept a new server's host key once with `ssh` in a terminal; the error
says which one is missing. The database's client runs on this machine, so
it must be installed here. `ssh` works with MySQL, MariaDB and PostgreSQL
on a host, not with `container` or SQLite files.

### How Devixar talks to databases

Devixar runs each database's own command-line client: `mysql` or `mariadb`,
`psql`, `sqlite3`. For a database in a container it runs the client inside
that container (`docker exec`, `podman exec`), where it always is, so
nothing needs installing for DDEV or Compose databases. For a database on
this machine or another host, the client must be installed here; the error
says which package has it; through SSH, it connects to the tunnel's end
on 127.0.0.1. Passwords go to the client through its environment, never
its command line.

### Running SQL

In a `.sql` file, **Ctrl+Enter** runs the statement at the caret, or every
selected statement one after the other. The button at the top right of the
file shows the database it runs on, and runs it too. The rows of a query
show under the file's text, which keeps the top third; drag the border
between them to change that, and click × on the rows to close them. Running
again replaces the rows. For other statements a notice says what they did
("3 rows affected", "CREATE TABLE"); an error shows in a notice with the
database's message.

A `.sql` file runs on the database last clicked in the Databases tool window
(right-click → "Run .sql Files Here" to choose without opening it). A
**query console** belongs to its database: right-click a database → "New
Query Console", or select it and click the console button. Consoles are kept
outside the project, in `~/.local/share/devixar/consoles/`.

Rows are filtered with the field above them (a row stays when any of its
cells contains the text) and sorted by clicking a column's name; numbers
sort as numbers and NULL is dimmed. Ctrl+C copies the selected cell,
Ctrl+Shift+C its row. Running the same query again keeps the filter and the
sort. Over the rows are their count and how long the query took.

**Export** saves the rows shown, or copies them:

- as CSV, with the column names first and NULL as an empty field;
- as `INSERT` statements into the table the query reads (`result` when it
  reads more than one), with NULL as `NULL` and numbers unquoted.

With a filter, only the rows it leaves are exported. A table opens with its
first 500 rows: remove the `LIMIT` to export all of them.

### Completion

In a `.sql` file, typing offers the tables of the database it runs on after
`FROM`, `JOIN`, `INTO` and `UPDATE`, and elsewhere the columns of the tables
the statement reads, each with its type and table. After a table's name or
alias and a dot (`u.` in `FROM users u`) it offers that table's columns;
in PostgreSQL, after a schema's name, that schema's tables. SQL's keywords
are offered as typed, in the same case, and the file's own words from three
letters on. Names that must be quoted (`order`, `User` in PostgreSQL) go in
quoted. Ctrl+Space offers everything that fits where the caret is.

The tables and columns are read from the database the first time a `.sql`
file asks for them, and again after a `CREATE`, `ALTER`, `DROP` or `RENAME`
runs, or after the refresh button. With a SQL language server such as
`sqls`, completion stays this one; hover, formatting and diagnostics come
from the server.

## Containers

The Containers tool window lists this project's Docker and Podman
containers, grouped by their Compose project; DDEV projects are Compose
projects too. The globe button shows every project's, this project's group
first. Each container shows its state (green: running), status and the
pages it serves, and has buttons to stop or start it, restart it, follow its
logs and open a shell in it; logs and shells open in terminal tabs. A
group's buttons start or stop all of its containers. Click a group to fold
it.

A running container's pages are links, on a line under it, that open in
the browser:

- its site name through a router: DDEV's (`https://shop.ddev.site`, and
  the other ports DDEV routes, such as Mailpit's `shop.ddev.site:8026` or
  phpMyAdmin's),
  a Traefik `Host(…)` rule, or nginx-proxy's `VIRTUAL_HOST`;
- else the ports it publishes on this machine (`localhost:8080`).

Ports of databases, caches and queues (3306, 5432, 6379, 5672 …) are listed
as `localhost:24325 → 3306` instead: there is no page to open.

Stopped containers are hidden, as old ones pile up; the eye button shows
them. Other projects' groups with nothing running are hidden with them. The
list refreshes every three seconds while the window is open.
