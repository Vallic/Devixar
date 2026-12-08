# Changelog

All notable changes to Devixar are recorded here. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and versions follow
[Semantic Versioning](https://semver.org/).

A release's section is its release notes: the GitHub release shows it, and so
does the app when it offers the update (docs/releasing.md).

## [0.1.3] - 2026-12-08

### Added

- Rollback of a folder or the project lists the changed files with a
  checkbox each, all ticked: untick the ones to keep. Find Action has
  "Git: Rollback Changes in Project…".
- JavaScript and TypeScript work with TypeScript 7: it has its own language
  server (`tsc --lsp`), which Devixar uses when typescript-language-server
  cannot start. For any language, when the first server will not start,
  the next installed one is tried.
- Settings → Appearance: the interface font and the editor font are chosen
  from a list of the fonts installed on the computer, with a search field.
  The editor's list has the monospace fonts first, and Default goes back to
  Devixar's own choice. On Linux the interface list marks fonts that have
  no bold of their own.
- A window left in the background for 30 minutes stops its language
  servers and starts them again when you come back to it, which frees their
  memory (several gigabytes for rust-analyzer on a large project).
  Settings → Language Servers sets the time (`idle_servers_minutes`); 0
  never stops them.

### Fixed

- While the memory window was open in one window, the dialogs and
  notifications of the other windows' projects opened in that window:
  Rollback on a file seemed to do nothing, and its confirmation was in
  another project's window.
- A language server that will not start is ended. It used to stay running
  for as long as its file was open, and the memory window listed it under
  Other programs.
- bash-language-server reads shell files only. In a PHP project it also
  read up to 500 `.inc` files as shell scripts, which took about 200 MB
  more memory.
- A font setting that is emptied goes back to the default font at once.
  Without JetBrains Mono (editor font) or, on macOS and Windows, Inter
  (interface font) installed, it took a restart.

## [0.1.2] - 2026-12-07

### Added

- Memory in use in the status bar: Devixar and the programs it started. A
  click lists Devixar itself, each language server and each terminal tab
  with what runs in it, and can restart the language servers
  (`memory_indicator` in the settings turns it off).
- Import of projects from JetBrains IDEs and VS Code: Settings → Import,
  Import… on the start screen, or Import Projects in Find Action. The
  import dialog has a checkbox for every part (projects, settings, code
  style, file types, shortcuts) and for every project, so you pick what
  comes over.
- The terminal speaks the kitty keyboard protocol for programs that ask for
  it: Shift+Enter is a new line in Claude Code, and Neovim, Helix and fish
  tell Ctrl+I from Tab and Escape from Alt.
- Settings → Appearance → Status Bar: switches for the memory indicator and
  for who changed the line.

### Fixed

- Language servers kept running, and their memory stayed in use, after
  their project or window was closed; restarting them could leave a second
  copy. Closing a project now stops its servers, and closed editor tabs
  give their memory back.
- Tab and Shift+Tab in the terminal went to the window instead of the
  program in it: no completion in the shell, and no accepting a suggestion
  or switching modes in Claude Code.
- macOS and Windows: a character typed with Option or AltGr (@ [ ] { } |
  on many keyboard layouts) reached the terminal as an Alt or Ctrl+Alt
  shortcut instead of the character.
- File associations in VS Code's settings were found but not imported.

## [0.1.1] - 2026-12-07

### Added

- A window for each project: open a project in a new window or in the
  current one (Devixar asks, or remembers your choice), New Window, and
  reopening every project that was open at the last close.
- Devixar runs once: starting it again (from a terminal, the file manager,
  Finder or the app icon) hands the folders and files to the running one,
  which opens them in the window of their project or a new one.
- Several folders and files on the command line.
- macOS: "Open With" and the Dock icon take folders too.

### Fixed

- macOS: terminal tabs start a login shell, as Terminal does, so
  `~/.zprofile` runs (Homebrew's PATH); started from Finder or the Dock,
  Devixar takes the login shell's environment, so tools like `ddev`,
  `docker` and Homebrew's language servers are found.
- macOS: files opened with Devixar from Finder open.
- An unknown command-line option is an error instead of a folder name.

## [0.1.0] - 2026-12-07

The first release.

### Added

- A native code editor on GPUI: project tree, editor tabs, Structure and
  Documentation on the right, terminal tabs at the bottom, and a start screen
  with your projects.
- Syntax highlighting with tree-sitter for some 40 languages and file types,
  and light and dark themes with a choice of color schemes.
- Completion, hover docs, go to definition and implementation, find usages,
  rename, quick fixes and refactorings, diagnostics and formatting through
  language servers; YAML and JSON schemas from SchemaStore; Go to File, Find
  in Files, File Structure and Find Action.
- Notifications for missing language servers (with an install button that
  runs a package manager found on the computer, or downloads single-binary
  servers such as marksman itself), failed tasks and updates; the project's language version, the schema and
  the current line's blame in the status bar.
- Tasks, builds and the test at the cursor, found in the project and run in
  terminal tabs; framework support for Drupal, Laravel, Symfony, WordPress
  and Next.js.
- Debugging Go with Delve and PHP with Xdebug.
- Git: branches, changed files colored in the project tree, the commit log
  as a graph, side-by-side or unified diffs, blame, rollback and get from
  branch; local history of every saved file.
- Coding agents in terminal tabs from Ctrl+Shift+T: agent CLIs found on the
  computer, your own commands, and Ollama models, local or remote; the
  Agent Sessions tool window lists Claude Code, Codex, Gemini CLI and Kimi
  Code sessions of the project and resumes them.
- File icons colored by language in the project tree, tabs, Go to File and
  the Git window.
- Zoom for the whole window (Ctrl+= / Ctrl+- / Ctrl+0), and interface,
  editor and terminal sizes in Settings.
- Preview in Browser (Alt+F2) for HTML pages: served from the project by a
  local web server that reloads the page when files change; and Open in
  Browser.
- Databases tool window: DDEV, Laravel and Symfony `.env`, Compose and
  SQLite databases found in the project, plus `.devixar/databases.toml`;
  tables, views and columns; table data and query results in a table tab;
  query consoles and Ctrl+Enter in `.sql` files. The databases' own clients
  run inside their containers, so DDEV and Compose need nothing installed.
- Containers tool window: Docker and Podman containers by Compose project,
  this project's first; start, stop, restart, logs and shell.
- CSV, TSV and PSV files open as a table: filter, sort (numbers as numbers),
  delimiter and header switches, copying cells and rows; each column has its
  own color in the text.
- Editor tabs take the git colors of their files, as the project tree does.
- Scrollbars on the project tree and the other lists, shown always by
  default (Settings → Appearance → Scrollbars).
- Parameter Info (Ctrl+P): the signature of the call at the caret with the
  current parameter marked, opened by `(` and `,`; functions chosen from
  completion get their `()`; unused imports and variables in grey,
  deprecated ones struck through, and PHP namespaces that an import makes
  redundant in grey.
- Completions add the import they need (PHP's `use` lines and the like),
  and Alt+Enter imports a PHP class already typed, or written with its full
  namespace (`\Drupal\node\Entity\Node::load()` becomes `Node::load()`).
  With intelephense, completion waits until its first indexing of a project
  is done.
- An image viewer: PNG, JPEG, GIF, WebP, BMP, TIFF and ICO files open as
  pictures with zoom, fit and actual size; SVG files show their drawing
  beside the code.
- Code style per project (with `.editorconfig`), offline DevDocs
  documentation with docsets per language and project and web searches,
  Markdown preview, your own interface themes, and extensions from TOML
  files.
- JetBrains shortcuts by default, and settings, themes and keymaps imported
  from JetBrains IDEs and VS Code.
- Packages for Linux (AppImage, deb, rpm), macOS (universal app) and Windows
  (installer and zip), with signed updates from inside the app.
- Command line: `FILE:LINE:COLUMN`, `--version`, `--install-server NAME`,
  and on Linux `--install-desktop`.
- Autosave a few seconds after typing stops, and when switching to another
  app or the terminal, before tasks and git operations, and on closing a
  tab; it never overwrites a file changed on disk.

[Unreleased]: https://github.com/Vallic/Devixar/compare/v0.1.3...HEAD
[0.1.3]: https://github.com/Vallic/Devixar/releases/tag/v0.1.3
[0.1.2]: https://github.com/Vallic/Devixar/releases/tag/v0.1.2
[0.1.1]: https://github.com/Vallic/Devixar/releases/tag/v0.1.1
[0.1.0]: https://github.com/Vallic/Devixar/releases/tag/v0.1.0
