# Changelog

All notable changes to Devixar are recorded here. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and versions follow
[Semantic Versioning](https://semver.org/).

A release's section is its release notes: the GitHub release shows it, and so
does the app when it offers the update (docs/releasing.md).

## [0.3.2] - 2026-12-18

### Added

- Resolve Conflicts… shows a file's conflicts side by side, as JetBrains
  does: the current change on the left, the incoming one on the right and
  the result between them. » and « put a side's lines in the result (both,
  in the order you take them), × leaves them out, and the pen edits the
  result by hand. While a conflict is open, the result shows the text both
  sides changed, which Devixar asks Git for. **Unified** shows each
  conflict's two sides one above the other, as before; switching keeps the
  choices.
- The project tree's Git menu has Resolve Conflicts… for a file in
  conflict, or for a folder with one.
- Rename (Shift+F6) works where the language server can't, such as
  intelephense without its licence: Devixar finds the name by text in the
  project's files and lists each place to untick before anything changes.
  A PHP or shell `$variable` is renamed in its own file only.
- Renaming or moving a file or folder in the project tree offers to update
  what names it as text, such as a Twig `include`, a `require` or a path
  in a `.libraries.yml`, when no language server did.
- The editor's right-click menu has Find Usages, and Refactor → Rename….
- New Project…, on the start screen, in the project's menu and in Find
  Action: makes a folder for a new project, with a Git repository and a
  language's own starter if you want (`cargo init`, `go mod init`,
  `npm init`, `uv init` or `composer init`, those installed), and opens it.

## [0.3.1] - 2026-12-17

### Added

- Devixar Agent in a terminal queues messages as the Agent tool window
  does: what you type while it works shows beside the spinner, Enter
  queues it, and queued messages are sent together when the turn ends (or
  come back to the prompt box when you stop it).
- Settings → Coding Agents → Devixar Agent → Model calls per prompt
  (`agent_max_steps`): how far Devixar Agent goes on its own for one
  prompt; 0 for no limit.
- Devixar Agent stops when the model makes the same calls three times in
  a row with the same results, instead of going round until the limit.
- Sandbox: Allowed commands (`allowed_commands`, Claude Code's
  `permissions.allow`): commands that run without asking, in the sandbox
  or outside it, such as `ddev *`. Each command of the line must be one.
- Sandbox: Denied and Allowed commands may be patterns (`docker run *`),
  and Claude Code's `Bash(…)` rules can be pasted as they are. Hidden and
  Protected files take patterns too (`**/.env` in every folder of the
  project) and Claude Code's `Read(…)` and `Edit(…)` rules.
- Devixar Agent reads your own `AGENTS.md` in Devixar's settings folder,
  for every project, and passes on what MCP servers say about their
  tools. An extension hook `on = ["agent"]` adds what it prints to the
  agent's instructions when a conversation begins; it takes Claude Code's
  SessionStart hook input and output.

### Changed

- Devixar Agent makes up to 200 model calls for one prompt, up from 60,
  which stopped longer tasks partway; at the limit it says that "go on"
  carries on.
- Denied commands: an entry's words follow the program past its options,
  so `docker run` no longer refuses `docker exec web npm run build` or
  `docker compose run`; short options are found by their letters, in any
  order and bundle (`rm -rf` refuses `rm -fr`, `rm -r` refuses `rm -rf`);
  and `sudo` refuses `sudo make`, which it did not.
- Excluded commands: each command of the line counts, so
  `cd web && docker compose up` runs outside the sandbox.

### Fixed

- Devixar Agent in a terminal: ↑ and ↓ move in the `/` list, and Enter
  runs the highlighted command (`/` then Enter ran nothing). `/mode` and
  `/model` open a list to choose from, with ↑ ↓ and Enter; typing narrows
  the models. `/mode` no longer just moved to the next mode.
- Terminal: a character the font lacks, drawn from another font wider than
  its cell, no longer pushes the rest of its line out of place (the space
  after it went missing). Plan mode's mark in the chat is ‖, which fonts
  have: ⏸ was blank in Devixar's terminal.
- Devixar Agent's model lists (`/model`, the Agent tool window, Settings)
  leave out models that do not chat: embeddings such as `BAAI/bge-m3`
  (with its organization in front, it got through), rerankers, speech,
  images and moderation, by name or by what the provider's list says.
  A model listed under two spellings (`Qwen/Qwen4-35B-A3B` and
  `qwen/qwen4-35b-a3b`, `zai-org/GLM-5.3` and `z-ai/glm-5.3`) is listed
  once, in the spelling of settings.toml's `model` when it is one of them.

## [0.3.0] - 2026-12-16

### Added

- Devixar Agent in a terminal tab: the terminal's + menu lists Devixar
  Agent (NAME) for each AI provider, a chat in the project folder
  (`devixar --chat NAME`) in the manner of Claude Code and Codex: a prompt
  box with history and `/` commands, a spinner (Esc stops the turn),
  Markdown answers, tool calls with their results, diffs and a menu for
  each question, and the mode (Shift+Tab), model and context under the
  prompt. `--yes` allows everything.
- Devixar Agent saves its conversations, by project, in Devixar's data
  folder (`agent-sessions/`), and resumes them: in the Agent tool window
  from the button beside +, in Agent Sessions, and with `devixar --chat
  NAME --continue` or `--resume ID`. Over ACP it answers `session/list`
  and `session/load`, and the Agent tool window lists and loads earlier
  conversations of any agent that does.
- MCP servers: `[[mcp_servers]]` in settings.toml, such as
  `npx -y @modelcontextprotocol/server-memory`. The Agent tool window
  passes them to its agents, which start them and use their tools, Devixar
  Agent included.
- A sandbox for Devixar Agent's commands (bubblewrap on Linux, sandbox-exec
  on macOS), with settings after Claude Code's: commands write only to the
  project, the temporary folder and package caches, cannot read `~/.ssh`
  and other secrets nor change `.devixar` and `.git/hooks`, and the
  network can be turned off or kept to `allowed_domains` (through a
  filtering proxy, HTTP and SOCKS5), and on Linux the desktop session's
  sockets (D-Bus, ssh-agent, the keyring) stay out of reach unless
  `allow_session_sockets`. It can stand in for asking; leaving it asks.
  `denied_commands` are never run, sandbox or not, wherever they appear in
  the command line (`ssh`, `git push`).
  Settings → Coding Agents → Sandbox (Writable folders, Hidden files,
  Protected files and Excluded commands too), and
  `[sandbox]` in settings.toml; a
  change applies from the next prompt, also to conversations open.

### Fixed

- The start screen's shortcuts no longer spill over the title bar when the
  editor area is short.
- Agent tool window: a long model name (OpenCode's) no longer runs under
  Send; it is cut, and its tooltip has it whole. Devixar Agent's searches
  show what they found, and a command the sandbox stopped says so in a
  line, not in the note meant for the model.
- Stopping Devixar Agent takes effect at once, also while the model is
  still reading a long prompt.
- Always Allow for a command in the sandbox no longer lets Devixar Agent
  run the same command outside it without asking.
- A resumed Devixar Agent conversation shows each tool call with its own
  result, also when the model's server reuses call ids in every turn.
- The terminal chat no longer shows a command refused in Plan mode as one
  in `denied_commands`; the Agent window now says why a command was not
  run in Plan mode or outside the sandbox.
- In the Linux sandbox without network (or with `allowed_domains`),
  commands can no longer look names up through systemd-resolved, the
  system bus, nscd or avahi, which carried queries, and data in them, out
  of it.
- In the Linux sandbox, a protected path not there yet (`.devixar` in a
  project without one) can no longer be made by a command, such as a
  `.devixar/tasks.toml` that Devixar would run later.
- Devixar Agent's search leaves out the files of the sandbox's
  `deny_read`, as read_file did; before, it showed their matching lines.
- In the Linux sandbox, a file in `allow_write` is writable (only folders
  were), and a cache folder not made yet (`~/.npm/` before the first
  `npm install`) is made, so the first install no longer fails.
- Starting Devixar just as another one quits makes the new one the one that
  runs, so later starts hand their files to it; before, it ran on its own
  after a five-second wait.

## [0.2.6] - 2026-12-15

### Added

- A setup on the first start, in four steps that can each be skipped:
  import from JetBrains IDEs and VS Code, theme, font size and keymap, the
  languages you use (their language servers installed and their docs
  downloaded from there, one by one or with Install All), and the coding
  agents and AI models. Set Up… on the start screen shows it again.
- `devixar --install-script LANGUAGE…` (Linux and macOS), and Save Script
  in the setup: a shell script that installs the languages' servers, and
  first the tools they need (Node, Go, pipx, …) from brew, dnf, apt, pacman
  or zypper.
- VersionLock in Used by, on the website and in Settings → About.
- Devixar Agent: Devixar's own coding agent in the Agent tool window, for
  models without an agent of their own. It works with Ollama, local and
  remote, and with any service with an OpenAI-compatible API, such as
  Hetzner's Inference API, OpenRouter, Mistral or vLLM: Settings → Coding
  Agents → Add AI Provider…. It reads, searches and changes the project's
  files through the editor and runs commands, asking first; the mode and
  the model are chosen under the input box. API keys typed in are kept in
  `secrets.toml`, readable only by you.
- Lumo Code, Proton's coding agent: in the Agent tool window (`lumo acp`)
  and in the terminal's agent menu (`lumo`).
- The website's link previews use a social card of their own
  (`docs/images/social-preview.png`), also the GitHub repository's.

### Fixed

- Switching to another project window no longer freezes Devixar for a
  second or more: each language server that started asked for its
  settings, and Devixar read and compiled SchemaStore's catalog (over 3,000
  file patterns) every time. It is read once now, and again only when it
  changes.
- Opening a project, or restoring several at the start, no longer freezes
  Devixar while it sets up watching the project's files: a large tree
  (`node_modules`, `vendor`) took seconds, now spent in the background.
- A window that goes idle in the background no longer freezes Devixar for
  up to a second while it stops its language servers: their processes end
  off the UI thread (a project closing or servers restarting did the same).
- Downloading documentation asks DevDocs again when a request goes
  unanswered for 10 seconds, as happens now and then, instead of failing
  after 30 seconds.
- Devixar Agent: a command that runs past its time limit is stopped with
  everything it started, and one that leaves something running in the
  background (a server, `cmd &`) no longer holds up the agent.

## [0.2.5] - 2026-12-12

### Added

- Shift+click in the terminal moves the end of the selection there: click
  where it starts, scroll, Shift+click where it ends.
- Database connections only for you, in one project: the Databases tool
  window's plus button adds a connection either to the project's
  `.devixar/databases.toml`, which can be committed, or to your own
  `databases.toml`, which is in no project. There `projects` lists the
  project folders a connection shows in, so production and your own
  accounts stay out of the repository.
- Databases through SSH: `ssh = "user@host"` (or a Host of
  `~/.ssh/config`) reaches a database only that server can, through a
  tunnel Devixar keeps open while it runs. It signs in with your SSH agent
  or `ssh_key` and follows `~/.ssh/config`, ProxyJump included.

### Fixed

- Selecting in the terminal reaches output out of sight: dragging past the
  top or bottom of the terminal scrolls it, faster the farther the pointer
  is, and scrolling with the wheel while dragging takes the selection
  along. The selection also follows the pointer off the terminal's sides
  and ends where the button is let go, over the terminal or not.
- Saving your own `databases.toml` in Devixar updates the Databases tool
  window.
- A database error from MariaDB's client is no longer hidden behind its
  warning about signing in without a password.

## [0.2.4] - 2026-12-11

### Added

- The Git tool window's log can show one branch, local or remote, instead
  of all of them, and be searched by message, author or hash.
- Add Remote… (`git remote add`) in the branch switcher of a repository
  without a remote, and in Find Action; it can push the current branch
  there right away.
- Links to GitHub, GitLab and Gitea (Forgejo, Codeberg): the branch
  switcher opens the branch on the website, starts a pull (merge) request,
  and opens or copies a link to the active file at the selected lines; the
  editor's right-click menu has the file links too, and a commit's
  right-click menu in the log opens it there. Servers whose name does not
  say what they are go in settings.toml under `[git_hosts]`.
- Files over 256 MB, such as logs and database dumps of many gigabytes,
  open read-only a page of 8 MB at a time. The bar above the text shows
  where the page is in the file, with First, Previous, Next and Last, and a
  strip to click anywhere in the file. Previous Page and Next Page of Large
  File are in Find Action and can get shortcuts in keymap.toml. A 10 GB
  file opens in about a second, in 0.2 GB of memory.

### Changed

- Editor tabs are the size of the terminal's tabs: one look for both, the
  names easier to read and the close button further from them.
- Files up to 256 MB are read whole (up to 64 MB before; larger ones did
  not open), read-only above 8 MB as before.
- A file with a line longer than 64 KB, such as minified code, always
  wraps. Unwrapped, typing in it was slow and the window could freeze.

### Fixed

- A large file (over 8 MB) made of one long line, such as a `.phpcs-cache`
  or minified code, froze the window when opened or clicked. Its lines
  longer than 4,096 characters are now shown broken into rows; the file
  stays read-only. The read-only bar now says why a file is read-only.
- Large files opened much faster and took far less memory: the Structure
  view parsed all of a large file, again at every keystroke. A 60 MB file
  took 9 seconds and 2.4 GB of memory to open, and now takes under one
  second and 0.4 GB.
- The caret's line and column were counted from the start of the line at
  every caret blink, slow in a line of megabytes.
- A read-only file (a large one, or one not all valid text in its
  encoding) took typing all the same, and was then marked as changed.
- The first push of a branch always went to `origin`, also in a repository
  whose only remote has another name.

## [0.2.3] - 2026-12-10

### Added

- Git: Resolve Conflicts has a shortcut, Ctrl+Alt+Shift+M, and can be bound
  in keymap.toml (`git-resolve`). With no conflict in the open file it opens
  the project's first conflicted file.
- A conflicted file shows a bar above the editor with Resolve Conflicts… and
  Mark Resolved.
- The conflict resolver has a bar above the diff for the conflict in focus:
  previous/next, Accept Current, Accept Incoming, Accept Both or Undo, and
  All Current / All Incoming. Choosing a side moves on to the next open
  conflict.

### Fixed

- The conflict resolver's Accept buttons sat at the right end of the rows,
  past the longest line, out of sight in files with long lines.
- Update checks, DevDocs and language server downloads could wait forever
  on a server that stopped answering. They now give up after a stall: 15
  seconds to connect, 30 for an answer, a minute without data.

## [0.2.2] - 2026-12-09

### Added

- Mistral Vibe: in the Agent tool window when `vibe-acp` is installed, and
  in the terminal's + menu as `vibe`.

### Changed

- Saving writes the new content beside the file and then puts it in the
  file's place, so a crash, a full disk or a power cut leaves the old
  content or the new one, never half a file. Permissions, symbolic links
  and hard links stay as they were. Settings, Replace in Files and
  agents' and language servers' edits save the same way.
- Delete in the project tree moves to the trash on every system: the
  Recycle Bin on Windows, the Trash on macOS, and on Linux without GNOME's
  `gio` too. What cannot go to the trash is deleted for good only after a
  second question.
- Replace in Files saves nothing before you confirm. It counts the matches
  of an open file in its tab, unsaved edits included, and leaves alone a
  file that changed after the list was made, saying how many.
- With `autosave = false`, tasks, git operations, Replace in Files and Open
  in Browser no longer save every modified file first, as
  docs/editor.md says.
- Find in Files reads files on every core and skips a file with no match
  after one pass over it: a search of a 130,000-file tree went from about
  4 seconds to 0.2. Typing a new query stops the search for the old one,
  which kept reading the whole project before. Results come in file order.
- Go to File lists the project's files on every core too (0.6 seconds to
  0.15 for the same tree), and Replace in Files counts only in files that
  have a match.
- The terminal no longer allocates for every cell each time it draws, the
  project tree opens a folder without asking the system about each entry
  again, and finding a file's language no longer builds a string for every
  known extension.
- The Claude Code, Gemini CLI and Xdebug listeners no longer wake up ten
  times a second while nothing connects, and a Gemini CLI connection four
  times a second instead of forty.
- A Markdown, SVG or table preview follows typing once it pauses, rather
  than copying and parsing the whole file on every key, and not at all
  while it is hidden: it catches up when shown.

### Fixed

- Closing a tab, choosing Save, lost its edits when the save failed (a
  character its encoding cannot write, a write error): the tab now stays
  open, modified.
- Closing the window, Close Project and Open Project lost the edits of
  files that could not be saved. They now ask, naming the files.
- Save All, and closing the window, overwrote a file that had changed on
  disk while it had edits here, or created a deleted one again. Such a file
  now waits for its banner's choice. Ctrl+S also checks the file on disk
  first, before the watcher has said it changed.
- Restart Now after an update saved only the window it was clicked in; it
  saves every window, and does not restart while a file is left unsaved.
  So does the Windows installer, which closes Devixar.
- The formatter command (`formatter` in a code style) ran after a save
  that failed, and its result replaced edits made while it ran.
- Go to File and Find in Files opened the wrong file, or none, for a file
  name that is not UTF-8. On Windows they showed `src\main.rs` as a file
  name with no folder; `file:line` now also takes a name with a colon.
- The first file added to a project with no files did not reach the
  language servers.
- Language servers and debug adapters that write `content-length` in lower
  case were not understood; a language server's message that is not JSON
  ended the connection.
- Two Devixars started at the same moment could both run, the second
  taking the first's place for later starts.

## [0.2.1] - 2026-12-09

### Added

- The Agent tool window takes messages while the agent works. Claude
  reads one before it finishes its turn; other agents get them, together,
  when the turn ends, listed above the input until then, each with a button
  to take it back. Stop puts the waiting messages back in the input.
- The start screen can list projects latest opened first: Most Recent First
  in its menu, or `project_grouping = "recent"`.
- On Windows, Ctrl+V pastes in the terminal, as in Windows Terminal
  (Ctrl+Shift+V still does).
- The Containers tool window links each running container's pages, on a
  line under it: its site through DDEV's router (`shop.ddev.site`, Mailpit
  on `shop.ddev.site:8026`, phpMyAdmin), a Traefik `Host(…)` rule or
  nginx-proxy's `VIRTUAL_HOST`, else the ports it publishes here
  (`localhost:8080`). Database and other non-web ports are listed, not
  linked.
- Query results can be exported: saved or copied as CSV or as `INSERT`
  statements into the table the query reads. With a filter, only the rows
  it leaves.
- Completion in `.sql` files offers the database's tables after `FROM`,
  `JOIN`, `INTO` and `UPDATE`, the columns of the tables a statement reads
  elsewhere (an alias's after `u.`), and SQL's keywords. Names that must be
  quoted go in quoted. A SQL language server (`sqls`) no longer replaces it.
- AppImages carry update information, with a `.zsync` file next to each
  download, so AppImage managers can find and install new versions too.

### Changed

- A query's rows show under its `.sql` file's text, which keeps the top
  third (drag the border to change it), instead of in a tab of their own.
  Over them are their count and how long the query took.
- The project menu's New Window is now Projects…: it opens the start screen,
  with your projects, in a new window.
- A table opens from the Databases tool window as its query
  (`SELECT * FROM users LIMIT 500`) with the rows below. Change the query and
  run it again; the table opens with it next time.
- On macOS the shortcuts are JetBrains' macOS keymap: Cmd where Windows and
  Linux have Ctrl, and that keymap's own keys where it has them: Settings
  Cmd+, Go to File Cmd+Shift+O, Go to Line Cmd+L, the tool windows Cmd+1 to
  Cmd+9, Quick Documentation F1, Keyboard Shortcuts Cmd+? (F1 is a media key
  on a Mac keyboard). Control stays where JetBrains keeps it (Ctrl+Space,
  Ctrl+Tab). The list is in docs/keymap.md.
- Menus, tooltips, hints and Find Action show a command's keys as the keymap
  has them, keymap.toml's and the VS Code preset's included, instead of the
  default Windows and Linux keys.
- The Containers tool window lists this project's containers; the globe
  button shows every project's.
- The Databases and Containers tool windows' buttons are the size of the
  Terminal's and Git's. New query console has a pen icon, which stays sharp
  at that size.
- The terminal's tabs look like the editor's: each in its own box, with an
  icon, the inactive ones muted, room between the name and its close
  button. The header is a size up, its buttons the size of the others.
- The Agent tool window's settings say what they are: the model, effort and
  mode with an icon beside their value, on/off settings (Fast mode,
  Ultracode) as switches named for themselves, any other setting with its
  name ("Agent: Default").
- An available update's release notes show under it in Settings → About, the
  width of the page, as headings and lists.
- Settings → Keymap no longer lists every shortcut: it opens Keyboard
  Shortcuts, which now shows each command's id for keymap.toml, and lists
  the commands without a shortcut too.

### Fixed

- On macOS, the terminal of a task failed once the task ended ("zsh: can't
  set tty pgrp", "error on TTY read: Input/output error"): zsh had kept the
  terminal for the task. The shell after a task now gets it back.
- On macOS, Cmd+C and Cmd+V copy and paste in the terminal, as in Terminal
  and iTerm2 (its menu said Ctrl+Shift+C and Ctrl+Shift+V).
- A Markdown, SVG or table preview kept the old text when its file changed
  on disk: the editor reloaded, the preview did not.

## [0.2.0] - 2026-12-09

### Added

- Settings → Extensions installs an extension from a git URL (cloned) or a
  folder (linked), and updates (`git pull`), opens, removes and turns off
  each one. Changes apply at once in every window, without a restart;
  Reload reads the extensions again after editing one by hand.
- Extension hooks and status bar items. An extension's `[[hook]]` runs a
  command when a file is opened, focused, edited or saved, or its caret
  moves, with the file, line and project filled in and an optional
  throttle; a `[[status]]` item shows the first line of a command's output
  in the status bar, run again every few minutes, with a link to open on a
  click. A failing command is reported once, with the extension's `help`.
  WakaTime is now an extension:
  [devixar-wakatime](https://github.com/valicm/devixar-wakatime), cloned
  into the extensions folder. `wakatime-cli` is found in `~/.wakatime/`,
  where WakaTime installs it.
- Settings → Language Servers: a button beside Install copies the install
  command.
- Trusted projects. Opening a project can run its code (language servers run
  build scripts, Git runs commands from a repository's configuration, and
  `.devixar/` files name commands), so a project opened for the first time
  asks whether to trust it, or a whole folder of projects. Until then it is
  in restricted mode: files can be read and edited, and language servers,
  Git, tasks, formatter commands, the debugger and the project's
  `databases.toml` don't run. Projects opened before are trusted. Settings →
  Trusted Projects lists the trusted folders.
- `devixar://` links open a file at a line in Devixar:
  `devixar://open?file=PATH&line=N&column=N` (as JetBrains IDEs take, for
  Xdebug's `file_link_format` and Symfony's `framework.ide`) or
  `devixar://file/PATH:N:N` (as VS Code takes). The packages register the
  link handler. A link opens only a local file or folder, and its project
  opens restricted until trusted.

### Changed

- SCSS uses [Some Sass](https://github.com/wkillerud/some-sass)
  (`some-sass-language-server`) first: it follows `@use`, `@forward` and
  `@import` across the project, for completions, go to definition, find
  references and rename. vscode-css-language-server is used where it is not
  installed. Indented `.sass` files are their own language, Sass, sent to
  Some Sass as such.
- SCSS highlighting uses the current tree-sitter-scss grammar.

### Fixed

- `devixar --install-desktop` run from an AppImage pointed the launcher
  entry at the AppImage's temporary mount, which is gone once it closes; it
  starts the AppImage file now.
- Go to Declaration (Ctrl+B, or Ctrl+click) to a definition in another file
  closed Devixar (since 0.1.4).
- Enter in a Settings text field (a coding agent, a file association, an
  Ollama host, a language's docsets) closed Settings after adding it.
- The Agent tool window did not list Claude Code (or Codex) unless Zed's
  ACP adapter for it was installed. Where Claude Code or Codex is installed
  and its adapter is not, npx now runs the adapter
  (`@agentclientprotocol/claude-agent-acp`, `@agentclientprotocol/codex-acp`).

## [0.1.6] - 2026-12-09

### Added

- The Agent tool window (the speech bubble on the right): a conversation
  with a coding agent that speaks the Agent Client Protocol, such as
  Antigravity (`agy acp`), Gemini CLI, OpenCode, Kimi Code, or Claude Code
  and Codex through Zed's adapters. It shows the agent's replies, thinking,
  tool calls and plan. Each change the agent wants to make shows as a diff
  over the editor, with Accept and Reject. The agent reads and writes files
  through the editor, unsaved edits included. Its model, mode and thinking
  level can be picked under the input box. Your own agents go in
  `settings.toml` under `[acp_agents]`.

### Fixed

- Claude Code could not connect to the editor: `/ide` answered "Couldn't
  connect to Devixar". Current Claude Code asks for the `mcp` WebSocket
  protocol when it connects and drops a connection that does not agree to
  it; the editor now agrees.

## [0.1.5] - 2026-12-09

### Added

- Claude Code connects to the editor, as it does to VS Code and JetBrains:
  started in a Devixar terminal (or with `/ide` elsewhere), it shows each
  change it wants to make as a diff over the editor, with Accept and
  Reject; answering in Claude Code works too, and the keyboard stays in the
  terminal. It also sees the selected lines, the open files and the errors
  the language servers report, and can open files. Ctrl+Alt+K mentions the
  open file and the selected lines in Claude Code's prompt. Settings →
  Coding Agents turns it off.
- Gemini CLI connects to the editor the same way, once its IDE mode is on
  (`/ide enable` in Gemini CLI): its changes show as diffs over the editor
  with Accept and Reject, and it knows which files are open, where the
  cursor is and what is selected. Settings → Coding Agents turns it off.

### Fixed

- Right-click in the editor showed no menu, in every window, while a popup
  was open in any Devixar window, such as the memory popup or a dropdown
  in another project's window. The menu now opens on the press, whatever
  else is open; a right-click on a breakpoint still edits the breakpoint.
- Terminal: in a program that reads the mouse, such as Claude Code's
  full-screen view, a click on a link did nothing: only Ctrl+click opened
  it. A click opens it now; other clicks, and drags, are still the
  program's. Programs that ask to be told of every pointer move (mode 1003)
  are told now, not only while a button is held.
- Windows: Devixar kept the project folder as `\\?\C:\…`, so a file a
  language server pointed to (`C:\…`) didn't match its open tab, and Go to
  Definition could open the file a second time.
- Windows: Xdebug got wrong file addresses, both for PHP running on Windows
  itself (`file://C%3A%5C…`) and through a path mapping (`/var/www/html/src\a.php`),
  so breakpoints didn't stop and stops didn't open the file.

## [0.1.4] - 2026-12-08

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
- Split editor: two files side by side or one above the other. Split
  Right and Split Down are in a tab's menu and in Find Action, with Move
  Tab to the Other Group, Go to the Other Group and Unsplit; the divider
  can be dragged. Ctrl+Enter (or Ctrl+click) in Go to File, Recent Files
  and the other choosers opens the file beside the one shown. A split
  shows a file once, so it needs two open files; closing a group's last
  tab ends the split, and the split comes back with the project.
- Find in file has its own bar (Ctrl+F, Ctrl+R to replace) with match
  case, whole words and regular expressions, a count of the matches,
  which are all marked, F3 and Shift+F3 for the next and previous one
  also after the bar is closed, and `$1` groups when replacing with a
  regular expression.
- Selecting: Select Next Occurrence (Alt+J) selects the word at the caret
  and then adds its next occurrence with a caret of its own, Alt+Shift+J
  takes the last one back and Ctrl+Alt+Shift+J selects them all. Expand
  Selection (Alt+Up) grows the selection to the word, the expression, the
  block and so on by the file's syntax, and Shrink Selection (Alt+Down)
  goes back. Add Caret Above and Below are Ctrl+Alt+Up and Ctrl+Alt+Down.
  Shift+PageUp and Shift+PageDown select a page.
- The bracket that matches the one at the caret is framed, Go to Matching
  Bracket (Ctrl+Shift+\) jumps to it, and the other places the word at
  the caret is written in the file are marked (Settings → Editor →
  Highlight the word at the caret).
- Typing: Home goes to the first character of the line and then to its
  start, Backspace in a line's indentation removes one level of it, and
  Enter continues a `///` or `/** */` doc comment and a Markdown list or
  quote (Enter on an empty item ends it). Ctrl+Up and Ctrl+Down scroll by
  a line.
- Completion:
  - Names that need an import are completed with it in TypeScript,
    JavaScript and Rust as well: choosing `HashMap` or a function another
    module exports adds the `use` or `import` line, as PHP and Python did
    already. The list shows which module a name comes from.
  - The list holds what fits what is typed, the best fits first: the
    whole name, its beginning, the beginnings of its words (`gt` for
    `grandTotal` or `grand_total`), a piece inside it, then its letters in
    their order; what matched is marked.
  - Files without a language server complete the words already in the
    file from the third letter on, and so does a file whose server has
    nothing to offer; Ctrl+Space asks from the first letter. Not while
    typing a comment or a string, and in Markdown and plain text only
    with Ctrl+Space (Settings → Editor → Complete words from the file).
- Files:
  - New Untitled File (Find Action) opens an empty file that Ctrl+S asks
    a name and place for, and Save As… saves any file under another name.
  - Scratch files (Ctrl+Alt+Shift+Insert): a file of a language you
    choose, kept in Devixar's own folder and not in the project, for
    trying something out. Scratch Files… lists them.
  - Encodings: a file that is not UTF-8 is read in the encoding set in
    Settings → Editor (Windows-1252 unless changed) instead of as
    replacement characters, and saved back in it; UTF-16 and a byte order
    mark are recognized and kept. The status bar shows the encoding, the
    line endings and the language, and a click on each changes it:
    reopen or save in another encoding, switch between LF and CRLF, or
    highlight the file as another language.
  - A file opens again where it was left: the caret and the scroll
    position are remembered for the last 60 files of a project.
  - Reformat on save (Settings → Code Style, or `format_on_save` in a
    project's code style): saving a file reformats it first.
  - Two open files of the same name show their folders in the tab.
  - Copy Path (Ctrl+Shift+C), Copy Path in Project and Copy Reference
    (Ctrl+Alt+Shift+C), which copies `src/cart.php:12` for the caret's
    line; also in the tab's and the editor's menus.
- A line at the right margin, at the column the file's code style lets
  lines reach (`max_line_length`); Settings → Editor → Show the right
  margin turns it off.
- Go to Symbol (Ctrl+Alt+Shift+N): a function, class or method anywhere in
  the project by name, from the language servers that are running, or,
  without one, from the project's files themselves.
- Problems tool window (Alt+6, also a button on the left and a click on
  the status bar's count): the errors and warnings the language servers
  report, by file; Enter or a click goes there. It lists what the servers
  report: for the open files, and for the whole project where the server
  checks it all (Rust's and Go's).
- Renaming a file or folder in the project tree also changes the imports
  that name it, where the language server knows how (TypeScript's and
  Rust's), and its open tabs follow it, also into another language when
  the extension changes.
- The language servers hear of the project's files created, changed and
  deleted outside the editor: by an agent in the terminal, a `git
  checkout` or another tool. A class an agent just wrote is known at
  once, without restarting the server (PHP's, Python's and Go's servers
  ask for this).
- Go to File and Find in Files have "Include ignored files" (Alt+I), and
  the Search tool window a `+ign` toggle: they then also look in what
  `.gitignore` leaves out, such as `vendor`, `node_modules` or a Drupal
  site's `web/core`.
- Commit, push and pull. In the Git tool window each changed file has a
  checkbox (ticked is staged) and under the list there is a commit
  message with Commit, Commit and Push, and Amend. Ctrl+K goes to the
  message, Ctrl+Enter commits. Push (Ctrl+Shift+K) and Pull (Ctrl+T) run
  in a terminal tab, where passwords and SSH questions can be answered.
  The branch in the title bar shows the commits to push and to pull
  (↑1 ↓7).
- Project tree: select several rows with Ctrl+click, Shift+click and
  Shift+Up/Down (Ctrl+A for all); the menu and Delete act on all of them.
  Copy, cut, paste and duplicate files and folders (Ctrl+C, Ctrl+X,
  Ctrl+V, Ctrl+D); copies never overwrite (`a copy.txt`). Drag rows onto a
  folder to move them, after a question; drop files from a file manager
  to copy them in.
- Replace in Files (Ctrl+Shift+R) in the Search tool window, and a file
  mask (`*.php, !tests/**`) for search and replace. Replace All lists the
  files with their number of matches to tick or untick first; open files
  change in their tab (Ctrl+Z undoes it), the others on disk after their
  content is kept in Local History.
- The gutter marks lines added, changed and deleted since the last
  commit. Alt+F5 / Alt+Shift+F5 jump between them, and Ctrl+Alt+Z
  (Git: Rollback Lines) puts the lines at the caret back as committed.
- Ctrl+Tab switches files as in JetBrains and VS Code: a quick press goes
  back to the file used before; with Ctrl held, Tab steps through the
  recent files and letting go opens the one selected. It used to open the
  Recent Files list and wait for Enter.
- Project tree: folders that only hold one folder share a row
  (`src/main/java`), and "Always select the opened file" makes the tree
  follow the tab you switch to. Both are in Settings → Project Tree; the
  crosshair in the tree's header selects the opened file once (Alt+F1).
- Terminal: Ctrl+Shift+F (Cmd+F on macOS) finds text in the output and
  its scrollback, marking every match on screen; Enter and Shift+Enter go
  up and down, with match case and regular expressions. A right-click menu
  has Copy, Paste, Select All, Find, Clear Buffer and the tab commands
  (Shift+right-click in programs that read the mouse). A tab can be
  renamed by double-clicking it, or from its menu, and keeps that name.
  Clear now empties the scrollback too.
- Breadcrumbs under the editor: the folders and file of the open tab, and
  the class, function or heading the caret is in; a click goes there.
  Settings → Editor turns them off.
- Merge conflicts: a click on a conflicted file in the Git tool window
  shows its conflicts side by side with Accept Current, Accept Incoming and
  Accept Both; Apply writes the result and marks the file resolved
  (`git add`). The ✓ beside it marks a file resolved as it is.
- Snippets: type a prefix and press Tab (`fore` in PHP, `log` in
  JavaScript, `iferr` in Go), then Tab and Shift+Tab move between the places
  to fill in. Ctrl+J lists the snippets of the file's language. Devixar
  brings snippets for PHP, JavaScript and TypeScript, Rust, Go, Python and
  Bash; your own go in `snippets.toml` (Find Action → Edit snippets.toml),
  in the tab-stop syntax VS Code and others use.
- Emmet in HTML and Twig: Tab after `ul>li.item$*3`, `div#main>p+a[href]`
  or `!` writes the markup. Settings → Editor → Emmet turns it off.
- Breakpoints with a condition, a hit count (`5`, `>= 5`, `% 5`) and, in
  Go, a log message printed instead of stopping: right-click a breakpoint,
  or Ctrl+Shift+F8 on its line. They have a ring in the gutter, apply to a
  running session too, and one the debugger refuses (a typo in the
  condition) says why.
- Watches in the Debug window: an expression typed in its field, or Add to
  Watches in the editor's menu while paused (the selection, or the
  variable at the caret, such as `$this->name`), is evaluated at every stop
  in the selected frame, and kept with the project. The field used to
  evaluate once; in PHP it read variables in the top frame only.
- Compare with Clipboard and Compare with File… (the editor's right-click
  menu and Find Action): the open file, or the selection, against the
  clipboard or another file, in the diff view.
- Paste from History (Ctrl+Shift+V): the last 20 texts copied or cut in
  the editor, newest first, to paste one. Kept in memory only.
- Files dragged from a file manager open: on the editor in tabs, a folder
  as a project, and on the start screen with their project. Dropped on the
  terminal, files and project tree rows type their quoted paths.
- Closing a terminal tab in which a program still runs (a dev server, a
  build, an agent) asks first, and so do Close Project, opening another
  project in the window, and closing the window, naming the tabs. Not on
  Windows, whose console cannot tell.
- Usages tool window: Find Usages (Alt+F7) now lists the usages in the
  bottom area, where they stay while you go through them with Up, Down
  and Enter. Show Usages (Ctrl+Alt+F7) still shows them in a list to
  choose from.
- The new commands are in Find Action, the shortcuts popup (F1) and
  Settings → Keymap, and the JetBrains and VS Code keymap imports know
  them.
- Find Action now lists every command, also those that have a shortcut of
  their own: Find and Replace in File, Go to Line, Comment Line and Block,
  Duplicate, Delete and Move Line, Save, Save All, Close Tab and the rest.
  An entry whose title is what was typed comes first: "find in file"
  selects Find in File, not Find in Files….

### Fixed

- After Ctrl+S trimmed trailing spaces or added the final newline, the tab
  still showed the file as modified, until the next autosave.
- Windows: the file addresses Devixar sends language servers are written as
  they expect (`file:///C:/…`), and the ones they send back are read as
  Windows paths. Both were wrong (`file://C%3A%5C…`, `/C:/…`).
- With TypeScript 7's language server, no errors were shown: it reports a
  file's problems only when asked, and Devixar did not ask. It now asks a
  moment after typing stops, for the open files.
- The completion list showed everything a language server sent, in the
  order it came: with TypeScript's, Python's and Rust's servers that was
  hundreds of names that had nothing to do with what was typed. See
  Completion above.
- The status bar's indent showed the default size, not the size the
  file's code style sets.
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

[Unreleased]: https://github.com/Vallic/Devixar/compare/v0.3.2...HEAD
[0.3.2]: https://github.com/Vallic/Devixar/releases/tag/v0.3.2
[0.3.1]: https://github.com/Vallic/Devixar/releases/tag/v0.3.1
[0.3.0]: https://github.com/Vallic/Devixar/releases/tag/v0.3.0
[0.2.6]: https://github.com/Vallic/Devixar/releases/tag/v0.2.6
[0.2.5]: https://github.com/Vallic/Devixar/releases/tag/v0.2.5
[0.2.4]: https://github.com/Vallic/Devixar/releases/tag/v0.2.4
[0.2.3]: https://github.com/Vallic/Devixar/releases/tag/v0.2.3
[0.2.2]: https://github.com/Vallic/Devixar/releases/tag/v0.2.2
[0.2.1]: https://github.com/Vallic/Devixar/releases/tag/v0.2.1
[0.2.0]: https://github.com/Vallic/Devixar/releases/tag/v0.2.0
[0.1.6]: https://github.com/Vallic/Devixar/releases/tag/v0.1.6
[0.1.5]: https://github.com/Vallic/Devixar/releases/tag/v0.1.5
[0.1.4]: https://github.com/Vallic/Devixar/releases/tag/v0.1.4
[0.1.3]: https://github.com/Vallic/Devixar/releases/tag/v0.1.3
[0.1.2]: https://github.com/Vallic/Devixar/releases/tag/v0.1.2
[0.1.1]: https://github.com/Vallic/Devixar/releases/tag/v0.1.1
[0.1.0]: https://github.com/Vallic/Devixar/releases/tag/v0.1.0
