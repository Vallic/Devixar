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
  <img alt="Devixar: project tree, editor, structure panel and a test task run in the terminal" src="docs/images/screenshot-light.png">
</picture>

## Features

- **Syntax highlighting** with tree-sitter for around 40 languages and file
  types, from PHP, TypeScript, Python, Go and Rust to Dockerfile and nginx.
- **Language servers**, started on demand: completion, hover docs, go to
  definition, find usages, rename, quick fixes and refactorings
  (Alt+Enter), diagnostics and formatting. `devixar --install-script`
  writes a script that installs them all.
- **Schemas** for YAML and JSON from SchemaStore: Drupal services and
  routing, Symfony config, composer.json, GitHub workflows, DDEV and more.
- **Fast search**: Go to File, Recent Files, a Search tool window and Find
  in Files for text, File Structure and Find Action.
- **Previews**: Markdown beside its source, images with zoom, SVG as you
  edit it, CSV as a sortable, filterable table, and HTML pages in your
  browser, reloading as files change.
- **Autosave** after you stop typing and when you switch to the terminal or
  another app, without ever overwriting a file an agent changed.
- **Code style** per language and project, `.editorconfig`, and formatter
  presets such as Prettier, gofmt, Black, Ruff, PSR-12 and Drupal.
- **Offline documentation** from [DevDocs](https://devdocs.io), with
  docsets per language and project, and web searches of the official
  references (PHP Manual, MDN, Drupal API, …).
- **Tasks** found in the project: package scripts, Cargo, Go, Composer,
  Makefile, Docker Compose, DDEV, linters. Build, Run and the test at the
  cursor follow the open file.
- **Frameworks**: Drupal, Laravel, Symfony, WordPress and Next.js are
  recognized in the project and bring their tasks, documentation and
  formatter.
- **Debugging** Go with Delve and PHP with Xdebug, DDEV included:
  breakpoints with conditions, hit counts and log messages, stepping,
  variables and watches.
- **Databases** found in the project (DDEV, Laravel, Symfony, Compose,
  SQLite): their tables and columns, query consoles and Ctrl+Enter in
  `.sql` files.
- **Git**: branch switcher, changes colored in the project tree and tabs,
  the log as a branch graph, side-by-side or unified diffs, blame, rollback
  and a local history of every save.
- **Containers**: Docker and Podman containers by Compose project, started,
  stopped and restarted, with logs and shells in terminal tabs.
- **Status bar and notifications**: memory in use by Devixar and each
  server it started; notices for failed tasks, updates, and missing
  language servers, installed with one click.
- **Terminal tabs** with the kitty keyboard protocol, so Shift+Enter is a
  new line in Claude Code. Links open with a click: web addresses in
  the browser, `file:line` in the editor.
- **Coding agents**: Claude Code, Codex, Gemini CLI, Lumo Code and others
  found on your computer, and Ollama models, start in a terminal tab from
  Ctrl+Shift+T. Agent Sessions resumes earlier ones.
- **Agents in the editor**: Claude Code and Gemini CLI started in its
  terminal see the open files and the selection, and each edit they want
  shows as a diff with Accept and Reject.
- **Agent tool window**: Claude Code, Codex, Gemini CLI, Antigravity, Lumo
  Code and other agents that speak the Agent Client Protocol, as a
  conversation beside the editor, reading and writing files through it,
  with your MCP servers and earlier conversations to go back to.
- **Devixar Agent**: Devixar's own coding agent for Ollama or any
  OpenAI-compatible API, in the Agent tool window or a terminal tab. Its
  commands run in a sandbox, kept to the project and away from your
  secrets; its conversations are saved and resumed.
- **Themes and zoom**: light and dark, following the desktop, color schemes
  such as One, GitHub, Gruvbox and Tokyo Night, your own themes, and the
  whole window zooms with Ctrl+= and Ctrl+-.
- **Familiar shortcuts**: the JetBrains IDE keymap by default, all of them
  on F1, and everything reachable without a mouse.
- **Setup on the first start**: import, theme, font size and keymap, the
  languages you use with their servers and documentation, and your coding
  agents and AI models, each step skippable.
- **Import** from JetBrains IDEs and VS Code: their projects, settings, code
  style and shortcuts, each part and each project yours to pick.
- **Extensions**, installed from a git URL in Settings: languages,
  servers, docsets, tasks, commands run on open or save, and status bar
  items, such as [WakaTime](https://github.com/valicm/devixar-wakatime).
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
- [Extensions](docs/extensions.md): languages, servers, docsets, tasks, hooks and status bar items, installed from Settings.
- [Working with AI coding tools](docs/ai-agents.md): Devixar alongside AI tools, in the terminal and the Agent tool window.
- [Updates](docs/updates.md): how Devixar checks for new versions.
- [Architecture](docs/architecture.md): the layout of the code, for contributors.
- [Releasing](docs/releasing.md): how releases are built and published.
- [Contributing](CONTRIBUTING.md) and [Security](SECURITY.md): pull requests, bug reports, and reporting a vulnerability.

## Support

Devixar is free. Its development is paid for by Vallic, so the way to
support it is to use one of Vallic's products:

- [Vallic Cloud](https://vallic.com): a cloud platform for web applications.
- [MorphGate](https://morphgate.com): an SSH client for desktop, Android and
  iOS, with an end-to-end encrypted vault.
- [Photos.sh](https://photos.sh): image tools for product photos in
  e-commerce.
- [VersionLock](https://versionlock.com): dependency health for agencies:
  checks what every client site runs, from composer.lock to PHP and the
  database, against security advisories, new releases and end-of-life dates.

Reporting bugs and sending pull requests helps too: see
[Contributing](CONTRIBUTING.md).

## License

Devixar is licensed under GPL-3.0-or-later; see [LICENSE](LICENSE). Bundled
third-party parts keep their own licenses: the highlight queries in
`assets/grammars` are MIT. The Vallic Cloud,
MorphGate, Photos.sh and VersionLock logos in `site/static/logos` are their
owners' trademarks, not covered by the GPL.
