# Tasks and running

Tasks run in their own [terminal tab](editor.md#terminal). Running a task
again starts it over in the same tab once the last run has finished, or in
a new tab while it still runs. On Linux and macOS the tab ends with
"Process finished with exit code N", and a failed task shows up in
[Notifications](editor.md#notifications) until it passes again.

| Action | Keys |
| --- | --- |
| Run Task… | Alt+Shift+F10 |
| Run (last task while it fits the open file, else the file's run task) | Shift+F10 |
| Rerun last task | Ctrl+F5 |
| Run test at cursor, else the file's tests, else the file | Ctrl+Shift+F10 |
| Build (the open file's project part) | Ctrl+F9 |

## Tasks found in the project

- Package scripts: `npm`, `pnpm`, `yarn` and `bun`.
- Cargo, Go, Composer, Python (uv, Poetry, venv), CMake, Meson, Makefile and
  justfile targets, Docker Compose and DDEV.
- Framework commands for Drupal (drush), Laravel (artisan), Symfony
  (console) and Django (manage.py); see [Frameworks](#frameworks).
- Linters and formatters the project has installed: ESLint, Prettier, Biome,
  Stylelint, golangci-lint, PHPStan, Psalm, PHP-CS-Fixer, Rector,
  PHP_CodeSniffer with the Drupal standard, Ruff, Black, mypy, SQLFluff,
  markdownlint.

In a DDEV project, PHP commands run inside the container.

## Build and Run follow the open file

In a repo with a Go backend and a TypeScript frontend, Ctrl+F9 builds the
part the open file belongs to. Shift+F10 runs the last task while it fits
the open file, else the file's run task.

## Run the test at the cursor

Ctrl+Shift+F10 runs the test the cursor is in, with each ecosystem's runner:
`go test -run`, `cargo test` with the module path, pytest node ids (or Django
and unittest), PHPUnit `--filter` (Drupal's core config and DDEV included),
Pest (`it(…)`/`test(…)`), `artisan test`, Vitest, Jest, Mocha, Bun and
`node --test`. In a test file but outside a test it runs the file's tests;
outside a test file it runs the file (Run current file, with the language's
`run_file` command from [`assets/languages.toml`](../assets/languages.toml)).

Find Action also has "Run Tests for Current File" (a source file's package,
module or matching test file) and "Run Project Tests".

To debug the test at the cursor instead, see [Debugging](debugging.md).

## Project tasks

`.devixar/tasks.toml` in the project root (Find Action → "Edit Project Tasks"
creates a commented example):

```toml
[[task]]
name = "serve"
command = "php -S localhost:8000 -t web"
cwd = "."              # relative to the project root
key = "ctrl-alt-r"     # optional shortcut

[[task]]
name = "build"         # a task named "build" is used by Ctrl+F9
command = "make -j"
kind = "build"         # build, run, test, lint, format, install or other
languages = ["c"]      # optional: the files it is for, in a mixed repo
```

Without `kind`, the name decides: `build`, `run`/`dev`/`start`, `test`,
`lint`, `fmt`/`format`, `install`.

Commands can use `${file}`, `${relfile}`, `${dir}`, `${stem}`, `${root}` and
`${line}`.

The project's tasks are also listed in the Settings window.
[Extensions](extensions.md) can add tasks for every project.

## Vallic Cloud

A project with a `vallic.yaml` (or `vallic.yml`) gets a **Vallic Cloud**
group of tasks that run the [`vallic`](https://vallic.com) command line. It
works out the project and environment from the git remote and the current
branch, so the tasks need no settings:

| Task | Command |
| --- | --- |
| Status | `vallic status` |
| Deploy | `vallic deploy --wait` |
| Build and Deploy | `vallic build --deploy` |
| Follow Logs | `vallic logs --follow` |
| Open in Browser | `vallic url --open` |
| SSH | `vallic ssh` |
| Database Prompt | `vallic sql` |
| Database Tunnel | `vallic tunnel db` |
| Database Dump | `vallic db dump --gzip --timestamp` |
| Backups | `vallic backup list` |
| Activity | `vallic activity list` |
| Metrics | `vallic metrics` |
| Validate vallic.yaml | `vallic validate` |

In a Drupal project there are also Drush Status, Drush Clear Cache and Drush
Login Link, which run `vallic drush` in the environment.

## Frameworks

Frameworks are recognized in the project or its top-level folders (a
Next.js front end in `frontend/` next to a Drupal back end counts too), and
shown in the status bar. They bring their tasks, docs and
[formatter](code-style.md#framework-formatters). Their commands run in DDEV
when the project has `.ddev/`, and Laravel's in Sail when it uses Sail.

| Framework | Recognized by | Tasks | Docs |
| --- | --- | --- | --- |
| Drupal | a web root with `core/`, or a module or theme (`*.info.yml`) | drush cr, updb, cim, cex, deploy, uli, status, watchdog; phpcs/phpcbf with the Drupal standard; PHPUnit for custom modules | none on DevDocs |
| Laravel | `artisan` | artisan serve, test, migrate (status, fresh --seed), db:seed, tinker, route:list, queue:work, schedule:work, optimize:clear, about, pail, horizon; Pint; Sail up/stop | Laravel |
| Symfony | `bin/console` with `symfony.lock` or `config/bundles.php` | cache:clear, debug:router, debug:container, lint:container/yaml/twig, Doctrine migrations, make:migration, messenger:consume; `symfony serve` and check:security | Symfony, Twig |
| WordPress | `wp-load.php` (Bedrock too), a theme's `style.css` or a plugin's header | WP-CLI (DDEV's, `vendor/bin/wp` or `wp`): cache flush, rewrite flush, cron, core update-db, plugin/theme list, db export, verify-checksums, shell, server; wp-env start/stop; phpcs/phpcbf with the WordPress standard | WordPress |
| Next.js | `next` in `package.json`, or `next.config.*` | next dev, build and start when no script runs them | Next.js, React |

Test at the cursor (Ctrl+Shift+F10) knows Pest (`it(…)`/`test(…)`) and
`artisan test` besides PHPUnit. In a Next.js app, Run current file
(Ctrl+Shift+F10 outside a test) opens the page or route handler in the
browser at `localhost` and the dev script's port; a dynamic segment such as
`[slug]` cuts the path there. The [Documentation](documentation.md) panel
ranks the frameworks' docsets after the language's, and offers them first
for download.
