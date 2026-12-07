# Databases and containers

Two tool windows on the right side bar: **Databases** (the cylinder) and
**Containers** (the box). Find Action opens them too: "Databases Tool Window"
and "Containers Tool Window".

## Databases

The Databases tool window lists the project's databases. Click one to see
its tables and views, and a table to see its columns, with the primary key
marked and the type beside each. Double-click a table (or select it and
press F4 or Enter) to open its first 500 rows in a table tab. Right-click a
table to copy its name or a `SELECT`. The arrow keys move through the tree
and open and close its items.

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

The plus button opens `.devixar/databases.toml` for connections of your own,
with a commented example the first time. Connections for every project go in
`~/.config/devixar/databases.toml`.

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

`password = "…"` works too, but keep passwords out of files you commit:
`password_env` reads an environment variable, `password_command` runs a
command (a keyring lookup, a password manager's CLI) when the connection is
used. The list follows changes to `databases.toml` and the `.env` files; the
refresh button looks again, for containers that started since.

### How Devixar talks to databases

Devixar runs each database's own command-line client: `mysql` or `mariadb`,
`psql`, `sqlite3`. For a database in a container it runs the client inside
that container (`docker exec`, `podman exec`), where it always is, so
nothing needs installing for DDEV or Compose databases. For a database on
this machine or another host, the client must be installed here; the error
says which package has it. Passwords go to the client through its
environment, never its command line.

### Running SQL

In a `.sql` file, **Ctrl+Enter** runs the statement at the caret, or every
selected statement one after the other. The button at the top right of the
file shows the database it runs on, and runs it too. The rows of a query
open in a table tab named after the database; running again replaces them.
For other statements a notice says what they did ("3 rows affected",
"CREATE TABLE"); an error shows in a notice with the database's message.

A `.sql` file runs on the database last clicked in the Databases tool window
(right-click → "Run .sql Files Here" to choose without opening it). A
**query console** belongs to its database: right-click a database → "New
Query Console", or select it and click the console button. Consoles are kept
outside the project, in `~/.local/share/devixar/consoles/`.

Results are kept in `~/.cache/devixar/query-results/`. They are CSV files,
so the [table view](editor.md#csv-and-tsv-files) filters, sorts and copies
them; NULL is dimmed.

## Containers

The Containers tool window lists Docker and Podman containers, grouped by
their Compose project; DDEV projects are Compose projects too. This
project's group comes first. Each container shows its state (green:
running), image, status and ports, and has buttons to stop or start it,
restart it, follow its logs and open a shell in it; logs and shells open in
terminal tabs. A group's buttons start or stop all of its containers. Click
a group to fold it.

Stopped containers are hidden, as old ones pile up; the eye button shows
them. Other projects' groups with nothing running are hidden with them. The
list refreshes every three seconds while the window is open.
