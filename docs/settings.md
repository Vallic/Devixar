# Settings

## The Settings window

Ctrl+Alt+S (or the gear in the title bar) opens the Settings window on
About (version, updates, links). Then: appearance and themes, editor and
file types, code style, version control, debugger, coding agents and
Ollama servers, language servers with their status and install hints,
documentation, extensions, the keymap, import, and the project's tasks.
Changes apply at once.

## settings.toml

What you change in the Settings window is written to
`~/.config/devixar/settings.toml` straight away, keeping your comments in it,
and applied without a restart. You can also edit the file itself ("Edit
settings.toml" in the Settings window):

```toml
theme = "system"          # "system", "dark" or "light"
ui_theme = "Devixar"      # the interface theme, yours from themes/
syntax_theme = "Devixar"  # a family follows the mode; "Gruvbox Dark" is fixed
mono_font = ""            # an installed font's family name; empty: JetBrains Mono when installed
ui_font = ""              # empty: Inter or the system font, with a real bold (themes.md)
editor_font_size = 14.0
terminal_font_size = 0.0  # 0: the editor's size
ui_font_size = 16.0       # the interface's base size: its text and spacing scale with it
zoom = 100                # percent, the whole window (Ctrl+= / Ctrl+- / Ctrl+0)
scrollbars = "always"     # "always", "hover", "scrolling" (then they fade) or "system"
tab_size = 4
autosave = true           # save when leaving the window, going to the terminal, before tasks
autosave_delay = 3        # also save 3 seconds after typing stops; 0 turns it off
show_whitespace = false
soft_wrap = "text"        # wrap long lines in "text" (Markdown, plain text), "all" files, or "off"
highlight_occurrences = true   # mark the other places the word at the caret is written
right_margin = true       # a line at the code style's max_line_length
word_completion = true    # complete words from the file where no language server does
breadcrumbs = true        # folders, file and symbols of the caret, under the editor
emmet = true              # HTML and Twig: Tab after ul>li*3 writes the markup (editor.md)
legacy_encoding = "windows-1252"  # what files that are not UTF-8 are read as
select_opened_file = false     # the project tree follows the tab you switch to
compact_folders = true    # folders holding one folder share a row: src/main/java
local_history_days = 3    # 0 turns local history off
project_grouping = "language"  # start screen: "language", "location" or "recent"
reopen_last_project = false    # true: open the projects that were open at the last close
open_project_in = "ask"        # from a project's window: "ask", "new_window" or "current_window"
xdebug_port = 9003
dlv_path = ""             # empty: dlv on PATH or in ~/go/bin
check_for_updates = true  # see updates.md
line_blame = true         # who changed the current line, in the status bar
memory_indicator = true   # memory of Devixar and the programs it started, in the status bar
idle_servers_minutes = 30 # a window in the background this long stops its language servers; 0: never
schema_store = true       # YAML and JSON schemas from SchemaStore
ollama_models_in_menu = true
claude_code_ide = true    # Claude Code's edits as diffs in the editor, see ai-agents.md
gemini_cli_ide = true     # Gemini CLI's edits as diffs in the editor, see ai-agents.md
ollama_hosts = []         # Ollama on other computers, see ai-agents.md
ai_providers = []         # model services for Devixar Agent, see ai-agents.md
agent_max_steps = 200     # Devixar Agent's model calls for one prompt; 0: no limit
mcp_servers = []          # MCP servers for the Agent tool window's agents, see ai-agents.md

[agents]                  # your own coding agents, see ai-agents.md
"Aider (local)" = "aider --model ollama_chat/qwen3"

[git_hosts]               # Git servers by kind, for links to them, see git.md
"git.example.com" = "gitlab"

[file_associations]       # like VS Code's files.associations
"*.tpl" = "html"
"Jenkinsfile" = "kotlin"

[schemas]                 # your own YAML/JSON schemas, see languages.md
"schemas/pipeline.json" = ["pipelines/*.yml"]

[code_style.default]
trim_trailing_whitespace = true
insert_final_newline = true

[code_style.php]
preset = "drupal"         # phpcbf with Drupal's rules, 2 spaces, 80 columns

[sandbox]                 # Devixar Agent's commands, see ai-agents.md
enabled = true
auto_allow = false
network = true
allowed_domains = []      # with network: only these hosts, such as "github.com", "*.npmjs.org"
allow_session_sockets = false   # D-Bus, ssh-agent, Wayland… reachable from commands
denied_commands = []      # never run, sandbox or not, such as "ssh", "git push", "docker run *"
allowed_commands = []     # run without asking, such as "ddev *", "npm test"
allow_write = ["~/.cache/", "~/.cargo/registry/", "~/.npm/"]   # besides the project and /tmp, and more caches; `/`: a folder, made when missing
deny_read = ["~/.ssh", "~/.aws", "**/.env"]   # and more secrets; patterns too

[docs]
auto_update = true
update_interval_days = 7
catalog_url = "https://devdocs.io/docs.json"
documents_url = "https://documents.devdocs.io"

[docs.languages]          # docsets per language, see documentation.md
php = ["php", "symfony"]
```

Saving the file applies it too. The tab size applies to files opened
afterwards; everything else changes at once.

More on each part: [Themes](themes.md), [Languages](languages.md#file-associations),
[Code style](code-style.md), [Offline documentation](documentation.md),
[Debugging](debugging.md), [Local history](git.md#local-history),
[the start screen](getting-started.md#the-start-screen).

## Where files are kept

The paths in these docs are the Linux ones. On macOS and Windows the
folders are elsewhere:

| What | Linux | macOS | Windows |
| --- | --- | --- | --- |
| `settings.toml`, `keymap.toml`, `trusted.toml`, `themes/`, `extensions/` | `~/.config/devixar/` | `~/Library/Application Support/devixar/` | `%APPDATA%\devixar\` |
| Docsets, local history, sessions, downloaded language servers | `~/.local/share/devixar/` | `~/Library/Application Support/devixar/` | `%APPDATA%\devixar\` |

On Linux, `XDG_CONFIG_HOME` and `XDG_DATA_HOME` move them.

A project can have its own settings in a `.devixar/` folder at its root:

| File | What |
| --- | --- |
| `.devixar/tasks.toml` | [Project tasks](tasks.md#project-tasks) |
| `.devixar/code_style.toml` | [Project code style](code-style.md) |
| `.devixar/debug.toml` | [Xdebug path mappings](debugging.md#containers-and-path-mappings) |
