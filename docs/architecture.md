# Architecture

Devixar is written in Rust on [GPUI](https://www.gpui.rs/) (the GPU UI
framework behind Zed) and [GPUI Kit](https://gpui-kit.com) components.
Highlighting uses tree-sitter; the terminal uses alacritty's terminal engine.

## Layout of the code

| Path | What |
| --- | --- |
| `src/workspace.rs` | Main window: layout, tool windows, actions, keymap, file watching |
| `src/workspace/ide.rs` | The window's side of the coding agents' connections (Claude Code, Gemini CLI): their tool calls, proposed changes with Accept/Reject, selection and open-file updates |
| `src/workspace/agent.rs` | The window's side of the Agent tool window: files read and written through the editor, its changes shown over the editor |
| `src/workspace/hooks.rs` | The window's side of extension hooks and status bar items: hooks run on the editor's events, status items' output in the status bar |
| `src/editor/` | Editor tabs, loading and saving, line operations (`edit_ops.rs`); the split editor (`groups.rs`); the find bar (`find.rs`); Home, Backspace and Enter (`caret.rs`); matching brackets and the word at the caret (`scan.rs`); selecting occurrences and by syntax (`select.rs`); changed-line marks and Rollback Lines (`changes.rs`); encodings (`encoding.rs`), a tab's encoding, line endings and language (`properties.rs`); tab titles and references (`titles.rs`); images (`image_view.rs`) |
| `src/project_panel.rs` | Project tree |
| `src/terminal/` | Terminal emulator view, PTY backend, tabs; keys as xterm and kitty keyboard protocol codes (`keys.rs`); links in the output and what they open (`links.rs`); find in the output (`find.rs`) |
| `src/lsp.rs` | Language server client: completion, hover, definition, usages, rename, code actions, workspace edits |
| `src/install_script.rs` | `devixar --install-script`: a shell script that installs language servers and the tools they need |
| `src/server_download.rs` | `devixar --install-server`: downloads single-binary language servers into Devixar's own folder |
| `src/notifications.rs` | The Notifications tool window |
| `src/agent_panel.rs` | The Agent tool window: a conversation with an ACP agent, its tool calls, plan and permission questions |
| `src/acp.rs` | Agent Client Protocol client: the agent as a child process speaking JSON-RPC on its stdin and stdout, the agents it knows, the protocol's types |
| `src/agent_sessions.rs` | The Agent Sessions tool window: coding agents' sessions for the project |
| `src/db.rs` | Database connections (found and configured), running SQL through the databases' own clients, splitting statements |
| `src/databases.rs` | The Databases tool window, query consoles, Run SQL |
| `src/containers.rs` | The Containers tool window: Docker and Podman containers by Compose project |
| `src/csv_view.rs` | CSV/TSV files as a table, and their column colors |
| `src/grid.rs` | The table of text cells shared by CSV files and query results |
| `src/php_imports.rs` | PHP imports of fully qualified names, and namespaces an import makes redundant |
| `src/signature.rs` | Parameter Info: the signature popup above the caret |
| `src/scrollbar.rs` | Scrollbars for Devixar's own lists |
| `src/file_icons.rs` | File icons and their colors by language |
| `src/runtimes.rs` | The language version a project uses, for the status bar |
| `src/schemas.rs` | SchemaStore's catalog and your schemas, for the YAML and JSON servers |
| `src/blame_view.rs` | Annotate with Git Blame |
| `src/docs.rs` | DevDocs download, storage, search and viewer |
| `src/search.rs` | Picker popup, fuzzy file search, find in files |
| `src/symbols.rs` | Go to Symbol: the project's classes and functions, from the language servers or the grammars |
| `src/locations_panel.rs` | The Problems and Usages tool windows: places in files, by file |
| `src/matching.rs`, `src/words.rs` | How well a completion fits what is typed; completion from the file's own words |
| `src/snippet.rs`, `assets/snippets.toml`, `src/emmet.rs` | Snippets: built-in and `snippets.toml`, tab stops; Emmet abbreviations for HTML |
| `src/scratch.rs` | Scratch files and untitled files |
| `src/clipboard_history.rs` | Paste from History: the last texts copied in the editor, in memory |
| `src/outline.rs`, `src/structure_panel.rs` | File structure from tree-sitter |
| `src/tasks.rs` | Task detection and `.devixar/tasks.toml` |
| `src/settings.rs`, `src/settings_view.rs` | `settings.toml`, the session, and the Settings window |
| `src/git.rs`, `src/git_panel.rs` | Branches, status and log through `git`; the Git tool window |
| `src/languages.rs`, `assets/languages.toml` | Language definitions |
| `src/extensions.rs` | Extension loading |
| `src/trust.rs`, `src/workspace/trust.rs` | Trusted projects: the list, the trust prompt, restricted mode in a window |
| `src/hooks.rs` | Extension hooks and status bar items: their definitions, placeholders, throttling, running a command with a timeout |
| `src/run_context.rs` | Test at the cursor, per language and test runner |
| `src/themes.rs`, `assets/themes/` | UI theme, syntax color schemes, fonts |
| `src/fonts.rs` | The installed fonts for the font settings: which have letters and which are monospace, read from the font files with `fontdb` |
| `src/desktop.rs`, `assets/devixar.svg` | App launcher entry and icon (`devixar-light.svg` for light backgrounds) |
| `src/app_root.rs` | Windows: what each shows (the start screen or a project), which window shows which project, opening new ones and what other starts hand over |
| `src/instance.rs` | Running once: a second start hands its folders and files to the running Devixar over a socket |
| `src/welcome.rs`, `src/projects.rs` | The start screen and the project list |
| `src/new_project.rs` | New Project…: the dialog, the folder, `git init` and a language's starter (`cargo init`, `go mod init`, …) |
| `src/debugger/` | Breakpoints, the Debug window, Delve (DAP) and Xdebug (DBGp) clients |
| `src/code_style.rs` | Code style: presets, `.editorconfig`, formatters |
| `src/diff_view.rs`, `src/local_history.rs`, `src/local_history_view.rs` | Diffs, and local history |
| `src/merge_view.rs` | Resolving merge conflicts: side by side or unified, and the model of the choices |
| `src/text_rename.rs`, `src/workspace/rename.rs` | Rename by text where no language server can: a symbol, and what names a renamed or moved file, chosen place by place |
| `src/tree_search.rs` | The Search tool window (text in files) |
| `src/grammars.rs`, `assets/grammars/` | Grammars beyond GPUI Kit's (XML, SCSS, HCL, Twig, VCL, Dockerfile, nginx, INI) |
| `crates/tree-sitter-dockerfile/` | The Dockerfile grammar, vendored (its crate needs an older tree-sitter) |
| `site/` | The website builder: landing page, docs and changelog as static files ([Releasing](releasing.md#the-website)) |
| `src/frameworks.rs` | Drupal, Laravel, Symfony, WordPress and Next.js detection |
| `src/import.rs`, `src/keymap.rs` | Import of projects, settings, code style and shortcuts from JetBrains IDEs and VS Code; `keymap.toml` |
| `src/memory.rs` | The status bar's memory indicator: Devixar's process and the programs it started, read with `sysinfo`. Also hands freed memory back to the system on Linux (`malloc_trim`) after a tab, terminal or project closes |
| `src/platform.rs` | What differs between Linux, macOS and Windows: opening files and links, the default shell |
| `src/agents.rs` | Coding agents for the terminal's menu: known agent CLIs, your own, Ollama models |
| `src/agent_ide.rs` | Claude Code's connection to the editor: a WebSocket on this computer, its lock file and token, MCP's JSON-RPC |
| `src/agent_ide/gemini.rs` | Gemini CLI's connection to the editor: MCP over HTTP on this computer, its discovery file and token, an event stream for its notifications |
| `src/shortcuts.rs` | The Keyboard Shortcuts popup (F1), from the live keymap |
| `src/about.rs`, `src/licenses.rs`, `build.rs` | Settings → About, and the open-source license list `build.rs` collects with `cargo metadata` |
| `src/update.rs`, `packaging/` | Signed updates from GitHub Releases; package files for Linux, macOS and Windows; `packaging/release.py`, which prepares a release |

`crates/tree-sitter-dockerfile/` and the highlight queries in
`assets/grammars/` are third-party code under the MIT license; the rest of
Devixar is GPL-3.0-or-later (see [License](../README.md#license)).

## Development

Building is described in [Getting started](getting-started.md#build-from-source).

`DEVIXAR_ACTION=<id>` runs one Find Action command at startup, such as
`settings`, `keymap` or `toggle-git` (the ids are in `ACTIONS` in
[`src/workspace.rs`](../src/workspace.rs)), to look at a screen without
clicking.

Releases are described in [Releasing](releasing.md).
