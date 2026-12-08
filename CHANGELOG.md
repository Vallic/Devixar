# Changelog

All notable changes to Devixar are recorded here. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and versions follow
[Semantic Versioning](https://semver.org/).

A release's section is its release notes: the GitHub release shows it, and so
does the app when it offers the update (docs/releasing.md).

## [Unreleased]

### Added

- Links in the terminal open with a click: a link the program marked (as
  `gh`, Claude Code and `ls --hyperlink` do), a web address, and a file
  with a line number, as compilers and stack traces print them
  (`src/main.rs:12:5`), which opens in the editor at that line. Ctrl+click
  (Cmd+click on macOS) also opens any other path that names a file. The
  pointer over a link marks it, and a marked link whose text is not its
  address shows where it leads. Shift+click and dragging still select
  text, and a program that reads the mouse itself gets the plain clicks.
- Navigate Back and Forward (Ctrl+Alt+Left / Ctrl+Alt+Right, also
  Ctrl+Alt+- / Ctrl+Shift+- and the mouse's back and forward buttons):
  back to where the caret was before the last jump, in this file or
  another.
- Tabs: a middle click closes a tab, the tab's menu closes the tabs to its
  left or right and reopens the one closed last (Reopen Closed Tab, also
  in Find Action), and Ctrl+Tab opens Recent Files.
- Line commands: Join Lines (Ctrl+Shift+J), Toggle Case (Ctrl+Shift+U),
  Start New Line below or above from anywhere in the line (Shift+Enter,
  Ctrl+Alt+Enter) and Sort Lines (Find Action). With nothing selected,
  Ctrl+C copies the whole line and Ctrl+X cuts it, and Ctrl+V puts it back
  as a line of its own.
- Problems: F2 and Shift+F2 go to the next and previous error in the file,
  the status bar counts the file's errors and warnings, and shows what the
  problem at the caret says.
- Folding from the keyboard: Ctrl+Shift+[ collapses the block at the caret
  and Ctrl+Shift+] expands it; Collapse All and Expand All are in Find
  Action.
- Soft wrap: Markdown and plain text files wrap long lines. Settings →
  Editor → Soft wrap sets it for all files or none, and Find Action → Soft
  Wrap in This Tab switches one tab.
- Hide All Tool Windows (Ctrl+Shift+F12) leaves only the editor, and
  brings the same tool windows back.
- The new commands are in Find Action, the shortcuts popup (F1) and
  Settings → Keymap, and the JetBrains and VS Code keymap imports know
  them.
- Find Action now lists every command, also those that have a shortcut of
  their own: Find and Replace in File, Go to Line, Comment Line and Block,
  Duplicate, Delete and Move Line, Save, Save All, Close Tab and the rest.
  An entry whose title is what was typed comes first: "find in file"
  selects Find in File, not Find in Files….

### Fixed

- Devixar crashed when Enter was pressed in the project tree's New File,
  New Folder or Rename dialog, or in Git: New Branch. Every version so far
  did.
- Shortcuts stopped working until a click after a window opened from Find
  Action was closed (Find Action → Settings…, then Escape). Closing Find
  Action, Go to File and the other choosers with Escape now puts the
  cursor back where it was, in the editor, the terminal or the project
  tree, and after Go to Line you can type at the new line at once.
- A terminal lost nearly all its scrollback, and Devixar took some 190 MB
  more memory for good, when its view was squeezed to a sliver: the window
  resized to almost nothing (a tiling window manager does that), or a panel
  dragged almost shut. Such a view now keeps the terminal as it was.
- On Linux, memory that Devixar had freed stayed counted as its own:
  opening and closing one large file forty times left 321 MB in use where
  158 MB were needed. It now goes back to the system a moment after a
  tab, a terminal or a project is closed, and when Devixar goes to the
  background.
- The Settings window read the theme files, settings.toml and keymap.toml,
  looked for other editors and searched PATH for every language server and
  coding agent again for each frame it drew, and on an RPM install the
  About page ran `rpm` each time. It now looks when it opens, when a
  setting changes and every second and a half.
- Comment Block (Ctrl+Shift+/) did nothing on Linux and macOS, and neither
  did any shortcut of your own, of the VS Code preset or of an imported
  keymap that is Shift with a symbol key (such as `ctrl-shift-[`).
- With the cursor in the find bar's field, Ctrl+Y deleted a line of the
  file and Ctrl+D duplicated one, and the other line commands acted on the
  file as well. They now apply only in the file's text.
- Auto-Indent Lines (Ctrl+Alt+I) closed Devixar when a line had a
  character outside plain ASCII, such as “…”, “é” or “č”, outside a string.
- Comment with Line Comment put the cursor inside a character on the next
  line when that line began with such characters, and took a line that
  began with a no-break space for commented already.
- Windows: Open in File Manager, Open in Browser and the links in About,
  Documentation and the update window are handed straight to the system.
  They went through `cmd`, which cut a path or an address at an `&` (a
  folder named `R&D` did not open) and would have run what followed it as
  a command.
- Windows: Run on a Next.js page opens the page in the browser. The command
  it typed was `cmd`'s form of `start`, which PowerShell does not take.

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
