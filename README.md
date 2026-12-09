# Devixar

A fast, native code editor: project tree on the left, editor tabs in the
middle, Structure and Documentation on the right, terminal tabs at the
bottom. Written in Rust on [GPUI](https://www.gpui.rs/) (the GPU UI framework
behind Zed) and [GPUI Kit](https://gpui-kit.com) components. It is meant for
working alongside AI coding tools: they edit files from the terminal, and
the editor reloads them as they change.

[Website](https://devixar.com) ·
[Download](https://github.com/Vallic/Devixar/releases) ·
[Documentation](docs/README.md)

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/screenshot-dark.png">
  <img alt="Devixar: project tree, editor, structure panel and terminal" src="docs/images/screenshot-light.png">
</picture>

## Features

- **Syntax highlighting** with tree-sitter for around 40 languages and file
  types, from PHP, TypeScript, Python, Go and Rust to Dockerfile and nginx.
- **Language servers**, started on demand: completion, hover docs, go to
  definition and implementation, find usages, rename, quick fixes and
  refactorings (Alt+Enter), diagnostics and formatting. A missing server is
  one click to install from Notifications.
- **Schemas** for YAML and JSON from SchemaStore: Drupal services and
  routing, Symfony config, composer.json, GitHub workflows, DDEV and more.
- **Fast search**: Go to File, Recent Files, a Search tool window and Find
  in Files for text, File Structure and Find Action.
- **Previews**: Markdown beside its source, images with zoom, SVG drawings
  as you edit them, CSV files as a sortable, filterable table, and HTML
  pages in your browser, reloading as files change.
- **Autosave** after you stop typing and when you switch to the terminal or
  another app, without ever overwriting a file an agent changed.
- **Tasks** found in the project: package scripts, Cargo, Go, Composer,
  Makefile, Docker Compose, DDEV, linters. Build, Run and the test at the
  cursor follow the open file.
- **Frameworks**: Drupal, Laravel, Symfony, WordPress and Next.js bring their
  tasks, docs and formatter.
- **Debugging** Go with Delve and PHP with Xdebug, DDEV included.
- **Databases**: DDEV, Laravel, Symfony, Compose and SQLite databases found
  in the project, their tables and columns, query consoles and Ctrl+Enter in
  `.sql` files, with nothing to install for databases in containers.
- **Containers**: Docker and Podman containers by Compose project, started,
  stopped and restarted, with logs and shells in terminal tabs.
- **Git**: branch switcher, changed files colored in the project tree and
  the editor tabs, the
  commit log as a branch graph, side-by-side or unified diffs, blame,
  rollback and get from branch; local history of every save.
- **Terminal tabs and coding agents**: Claude Code, Codex, Gemini CLI and
  others found on your computer, your own commands and Ollama models, local
  or on another machine, start in a tab from Ctrl+Shift+T or the terminal's
  menu. Agent Sessions lists their earlier sessions in the project to
  resume. Files they change reload, and unsaved edits are never overwritten
  without asking. The terminal speaks the kitty keyboard protocol, so
  Shift+Enter is a new line in Claude Code. Links in it open with a click:
  web addresses in the browser, `file:line` in the editor at that line.
- **Agent tool window**: Antigravity, Gemini CLI and other agents that speak
  the Agent Client Protocol, as a conversation beside the editor. They read
  and write files through the editor, and each change they want to make
  shows as a diff with Accept and Reject.
- **Memory in use** in the status bar: Devixar and what it started, with
  each language server and terminal tab on a click.
- **Notifications** for missing language servers, failed tasks and updates.
- **Offline documentation** from [DevDocs](https://devdocs.io), with
  docsets per language and project, and web searches of the official
  references (PHP Manual, MDN, Drupal API, …).
- **Code style** per language and project, `.editorconfig`, and formatter
  presets such as Prettier, gofmt, Black, Ruff, PSR-12 and Drupal.
- **Themes and zoom**: light and dark, following the desktop, with syntax
  color schemes such as One, GitHub, Gruvbox, Catppuccin and Tokyo Night;
  your own interface themes from a template with every color; the whole
  window zooms with Ctrl+= and Ctrl+-.
- **Familiar shortcuts**: the JetBrains IDE keymap by default, all of them
  on F1, and everything reachable without a mouse.
- **Import** from JetBrains IDEs and VS Code: their projects, settings, code
  style and shortcuts, each part and each project yours to pick.
- **Vallic Cloud**: a project with `vallic.yaml` gets deploy, logs, SSH and
  database tasks for the `vallic` command line.

## Install

Download a package from the
[Releases page](https://github.com/Vallic/Devixar/releases): `.deb`, `.rpm`
or AppImage for Linux (x86_64 and aarch64), a universal `.dmg` for macOS,
and an `.msi` or `.zip` for Windows. The macOS and Windows builds are new and
less tested than the Linux ones. Devixar checks for new versions; see
[Updates](docs/updates.md).

To build from source you need a recent stable Rust and, on Linux, these
packages:

```sh
sudo dnf install libxkbcommon-x11-devel libxkbcommon-devel wayland-devel libxcb-devel fontconfig-devel freetype-devel vulkan-loader  # Fedora
sudo apt install libxkbcommon-dev libxkbcommon-x11-dev libxcb1-dev libwayland-dev libfontconfig-dev libfreetype-dev libvulkan1      # Debian/Ubuntu
cargo build --release
./target/release/devixar [FOLDER | FILE]
```

More in [Getting started](docs/getting-started.md).

## Documentation

- [Getting started](docs/getting-started.md): install, build, open projects.
- [The editor](docs/editor.md): tool windows, search, Markdown preview, terminal.
- [Keymap](docs/keymap.md): default shortcuts and your own `keymap.toml`.
- [Languages](docs/languages.md): supported languages, file associations, language servers.
- [Offline documentation](docs/documentation.md): DevDocs docsets.
- [Tasks and running](docs/tasks.md): tasks, Build and Run, test at the cursor, frameworks.
- [Debugging](docs/debugging.md): Go with Delve, PHP with Xdebug.
- [Git and local history](docs/git.md): branches, changes, log, diffs, local history.
- [Settings](docs/settings.md): the Settings window, `settings.toml`, where files are kept.
- [Themes](docs/themes.md): light and dark, syntax color schemes, your own themes.
- [Code style](docs/code-style.md): indentation, formatters, presets, `.editorconfig`.
- [Importing projects and settings](docs/import.md): from JetBrains IDEs and VS Code.
- [Extensions](docs/extensions.md): languages, servers, docsets and tasks from TOML files.
- [Working with AI coding tools](docs/ai-agents.md): Devixar alongside AI tools, in the terminal and the Agent tool window.
- [Updates](docs/updates.md): how Devixar checks for new versions.
- [Architecture](docs/architecture.md): the layout of the code, for contributors.
- [Releasing](docs/releasing.md): how releases are built and published.

## License

Devixar is licensed under GPL-3.0-or-later; see [LICENSE](LICENSE). Bundled
third-party parts keep their own licenses: `crates/tree-sitter-dockerfile`
and the highlight queries in `assets/grammars` are MIT. The Vallic Cloud,
MorphGate and Photos.sh logos in `site/static/logos` are their owners'
trademarks, not covered by the GPL.
