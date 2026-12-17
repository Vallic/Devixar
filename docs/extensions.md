# Extensions

An extension is a folder in `~/.config/devixar/extensions/` with an
`extension.toml`. It can add or extend languages (same format as
[`assets/languages.toml`](../assets/languages.toml)), add tasks and
docsets, run commands when files are opened, edited or saved
([hooks](#hooks)), and show a command's output in the status bar
([status bar items](#status-bar-items)).

## Installing and managing them

Settings → Extensions installs, updates, turns off and removes them, and
each change applies at once, in every window:

- **Install an extension** takes a git URL, such as
  `https://github.com/valicm/devixar-wakatime` (or `github.com/…` without
  the `https://`), and clones it into the extensions folder; it needs git.
  A folder on this computer is linked instead (copied on Windows), so you
  can keep working on it where it is.
- Each installed extension lists what it adds and where it comes from, with
  **Update** (a `git pull`, for a clone), **Open Folder**, **Remove** and a
  switch that turns it off. Removing a link leaves the folder it leads to;
  removing a folder moves it to the trash when possible. An extension that
  is turned off stays listed, and its folder name goes in `settings.toml`
  as `disabled_extensions`.
- **Reload** reads the extensions again, after you edit an
  `extension.toml` by hand. Running language servers keep going until
  they restart.

A folder you add to the extensions folder yourself, or a link to one kept
elsewhere, works the same; choose Reload to load it.

```toml
name = "laravel"
description = "Artisan tasks and Laravel documentation"

# Extends the built-in PHP language: an extra docset and a preferred server.
[[language]]
id = "php"
docsets = ["laravel"]
servers = [
    { command = "phpactor", args = ["language-server"], install = "composer global require phpactor/phpactor" },
]

# A new language whose server is one program per platform.
[[language]]
id = "mylang"
extensions = ["my"]
servers = [
    { command = "mylang-ls", install = ["brew install mylang-ls", "cargo install mylang-ls"], install_help = "see https://example.com/mylang-ls", download = { url = "https://github.com/example/mylang-ls/releases/latest/download/{asset}", assets = { linux-x86_64 = "mylang-ls-linux-x64", macos-aarch64 = "mylang-ls-macos", windows-x86_64 = "mylang-ls.exe" } } },
]

[[task]]
name = "artisan migrate"
command = "php artisan migrate"
key = "ctrl-alt-m"
```

A server's `install` is one command or a list; the Install button runs the
first whose program is on the computer. `install_help` is shown for
installing by hand. `download` is for a server released as a single
program: `{asset}` in `url` becomes the asset for this computer, keyed
`os-arch` as Rust names them (`linux-x86_64`, `linux-aarch64`,
`macos-x86_64`, `macos-aarch64`, `windows-x86_64`), and
`devixar --install-server NAME` downloads it. Archives (zip, tar) are not
unpacked. `wait_for_index = true` holds completion back while the server
reports work in progress (indexing), for a server that answers wrongly in
the meantime, as intelephense does.

A `[[language]]` with the id of a built-in language is merged into it:
lists (file extensions, docsets, servers) are extended, with the
extension's servers first so they win, and other fields are replaced when
the extension sets them. A `[[task]]` takes the same fields as in
[`.devixar/tasks.toml`](tasks.md#project-tasks).

A new language needs a tree-sitter grammar the editor knows; without one it
still gets tasks, a language server and docs, just no highlighting.
Extensions that run code (WASM) are planned.

## Hooks

A `[[hook]]` runs a command when something happens to a file in the
editor, or when Devixar Agent begins a conversation:

| Event | When |
| --- | --- |
| `open` | The file is opened in a tab. |
| `focus` | It becomes the file you are in: another tab, the other side of a split, or back to the window from another app. |
| `edit` | You change its text (reloading it from disk is not an edit). |
| `caret` | The caret moves in it. |
| `save` | It is saved, by hand or by autosave. |
| `agent` | Devixar Agent begins a conversation or resumes one. What the command prints is added to the agent's instructions. |

```toml
[[hook]]
on = ["open", "focus", "edit", "caret"]
throttle = "2m"
command = "my-tracker --file {file} --line {line} --project {project}"
```

`throttle` (`"30s"`, `"2m"`, `"1h"` or seconds) keeps it from running again
for the same file within that time; another file runs it at once. Without
one it runs on every event, except while its last run has not ended yet.

An `agent` hook gives Devixar Agent context of its own, such as notes on
the project from a tool you keep them in. It is run in the project folder
and gets Claude Code's SessionStart hook input on its standard input
(`session_id`, `cwd`, `hook_event_name`, and `source`: `startup` or
`resume`). Its output may be plain text, or Claude Code's JSON with
`hookSpecificOutput.additionalContext`, so a hook written for Claude Code
works as it is:

```toml
[[hook]]
on = ["agent"]
command = "my-notes context --project {root}"
```

## Status bar items

A `[[status]]` runs a command at start and then every so often, and shows
the first line of its output on the right of the status bar. Empty output
shows nothing.

```toml
[[status]]
command = "my-tracker --today"
every = "5m"                         # at least 10 seconds; 5 minutes by default
url = "https://example.com/dashboard" # opened on a click (optional)
tooltip = "Time today"                # the extension's name by default
```

## Commands

Hook and status commands run in the background, in the project folder,
without a shell: the command is split into words (quotes group them), and
the placeholders are filled in each word after, so a path with spaces
stays one argument.

| Placeholder | Is |
| --- | --- |
| `{file}` | The file's path (hooks only). |
| `{line}`, `{column}` | The caret's line and column, from 1 (hooks only). |
| `{lines}` | The number of lines in the file (hooks only). |
| `{language}` | The language's id, such as `php` or `rust` (hooks only). |
| `{event}` | The event, such as `save` (hooks only). |
| `{root}`, `{project}` | The project folder, and its name. |
| `{version}` | Devixar's version. |

The program is looked for on `PATH` and in the usual per-user folders, as
language servers are. `~/bin/tool` is in your home folder, and
`./tool` in the extension's own folder, so an extension can bring a script
of its own. A command that does not finish in 30 seconds is ended.

A command that fails (not found, or ending with an error) is written to
the log, and the first failure of each hook or status item shows as a
notification with the end of its error output and the extension's `help`:

```toml
help = "Install my-tracker first: https://example.com/install"
```

## Example: WakaTime

[WakaTime](https://wakatime.com) tracks coding time from heartbeats its
`wakatime-cli` sends, the way its editor plugins call it. The
[devixar-wakatime](https://github.com/valicm/devixar-wakatime) extension
does it with two hooks and a status bar item; clone it into the
extensions folder as `wakatime`:

```sh
git clone https://github.com/valicm/devixar-wakatime ~/.config/devixar/extensions/wakatime
```

It needs `wakatime-cli` (WakaTime's plugins put it in `~/.wakatime/`, where
Devixar looks too) and your API key in `~/.wakatime.cfg`. Its
`extension.toml`, shortened:

```toml
name = "wakatime"
description = "Coding time on WakaTime"
help = "Install wakatime-cli and put your API key in ~/.wakatime.cfg."

[[hook]]
on = ["open", "focus", "edit", "caret"]
throttle = "2m"
command = "wakatime-cli --entity {file} --lineno {line} --cursorpos {column} --lines-in-file {lines} --alternate-project {project} --plugin 'devixar/{version} devixar-wakatime/0.1.0'"

[[hook]]
on = ["save"]
throttle = "2m"
command = "wakatime-cli --write --entity {file} --lineno {line} --cursorpos {column} --lines-in-file {lines} --alternate-project {project} --plugin 'devixar/{version} devixar-wakatime/0.1.0'"

[[status]]
command = "wakatime-cli --today --today-hide-categories true"
every = "5m"
url = "https://wakatime.com/dashboard"
tooltip = "WakaTime: coding time today"
```
