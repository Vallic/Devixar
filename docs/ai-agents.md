# Working with AI coding tools

Devixar is built to sit next to a coding agent. The agent runs in a terminal
tab inside the project folder and edits files there; open files reload as
they change, and unsaved edits in the editor are never overwritten without
asking. Agents that speak the Agent Client Protocol can also run in
[the Agent tool window](#the-agent-tool-window), without a terminal.

## Starting an agent

- The **⌄** next to the terminal's **+** lists a plain shell, every coding
  agent found on this computer, your own agents, and the local Ollama models.
  Each starts in a new terminal tab named after it.
- **Ctrl+Shift+T** opens a list with Terminal first, then every agent and
  model: type a few letters to filter, Enter to start. Enter right away
  gives a plain shell.
- **Find Action → Start Coding Agent** (Ctrl+Shift+A, then type "agent")
  lists only the agents.

When the agent exits, its tab stays open with the shell, so you can read the
output or start it again.

The agent gets every key, as in a terminal of its own: Tab, Shift+Tab and
Escape are its, and so is Shift+Enter, which starts a new line in Claude
Code (Enter sends). That works through the kitty keyboard protocol, which
the agents turn on themselves; see [the terminal](editor.md#terminal).

## Agents Devixar finds

These are listed when their command is on `PATH` or in the usual per-user
folders (`~/.local/bin`, `~/.npm-global/bin`, `~/.bun/bin`, the agents' own
install folders):

| Agent | Command |
| --- | --- |
| Claude Code | `claude` |
| Codex | `codex` |
| Gemini CLI | `gemini` |
| Kimi | `kimi` |
| Antigravity | `agy` |
| OpenCode | `opencode` |
| GitHub Copilot | `copilot` |
| Cursor Agent | `cursor-agent` |
| Amp | `amp` |
| Aider | `aider` |
| Qwen Code | `qwen` |
| Goose | `goose session` |
| Crush | `crush` |
| Mistral Vibe | `vibe` |
| Lumo Code | `lumo` |

Settings → Coding Agents shows which of them were found, and where.

## Claude Code in the editor

Claude Code started in a terminal tab of a Devixar window connects to that
window, as it does to VS Code and the JetBrains IDEs:

- **Its edits show as diffs.** Before Claude Code changes or creates a file,
  the change shows over the editor, side by side or unified, with
  **Accept** and **Reject**. You can also answer in Claude Code's own
  prompt, as usual; the diff closes either way. The keyboard stays in the
  terminal.
- **It sees what you see:** the file and the lines you have selected, which
  files are open, and the errors and warnings the language servers report.
- **Ctrl+Alt+K** (or Find Action → Mention in Claude Code) adds the open
  file to Claude Code's prompt as an @-mention, with the selected lines.
- **It can open files** in the editor, selecting the text it points at.

In a terminal outside Devixar, run `/ide` in Claude Code and pick Devixar:
the window of the project you started it in is listed.

How it connects: each window listens on a port on this computer only, and
writes it, with a random token Claude Code has to send back, to
`~/.claude/ide/PORT.lock` (readable only by you). Its terminals carry the
port in `CLAUDE_CODE_SSE_PORT`. Closing the window removes the file. This is
the same protocol Claude Code's VS Code and JetBrains plugins use; it is not
documented by Anthropic, so a Claude Code update could change it.

To turn it off: Settings → Coding Agents → Claude Code, or
`claude_code_ide = false` in `settings.toml`. It is only started where
Claude Code has been set up (`~/.claude` exists).

## Gemini CLI in the editor

Gemini CLI started in a terminal tab of a Devixar window connects to that
window too, once its IDE mode is on: run `/ide enable` in Gemini CLI once,
and it remembers. When Gemini CLI offers to connect to Devixar, answer No
and run `/ide enable` instead: its Yes looks for an editor extension, which
Devixar does not need.

- **Its edits show as diffs**, as Claude Code's do, with **Accept** and
  **Reject**. Answering in Gemini CLI's own prompt works too; the diff
  closes either way.
- **It knows what you see:** which files are open, the one you are in,
  where the cursor is and what is selected (up to 10 files, as many as
  Gemini CLI keeps).

Gemini CLI's own folder trust still applies: Devixar does not tell it to
trust the project.

How it connects: each window listens on a port on this computer only, and
writes it, with a random token Gemini CLI has to send back, to
`gemini/ide/gemini-ide-server-PID-PORT.json` in the temporary folder
(readable only by you). Its terminals carry the port in
`GEMINI_CLI_IDE_SERVER_PORT`. Closing the window removes the file. This is
the protocol of Gemini CLI's own VS Code companion.

To turn it off: Settings → Coding Agents → Gemini CLI, or
`gemini_cli_ide = false` in `settings.toml`. It is only started where
Gemini CLI has been set up (`~/.gemini` exists).

## The Agent tool window

The Agent tool window (the speech bubble on the right, or Find Action →
Agent Tool Window) talks to a coding agent directly, over the
[Agent Client Protocol](https://agentclientprotocol.com) (ACP), the one
Zed's agent panel speaks. Devixar starts the agent in the project folder the
first time the window opens. Its replies, its thinking, the tools it runs
and its plan show as a conversation. Type below and press Enter to send;
Shift+Enter starts a new line, Escape goes back to the editor.

The list at the top has each of these agents found on this computer, and
your own. Picking one starts it, and the window starts it again next time.
**+** starts a new conversation. With an agent that keeps its
conversations and lists them (ACP's `session/list` and `session/load`, as
Devixar Agent does), the button beside it lists the earlier ones in this
project; picking one shows it again and goes on with it.

| Agent | Started with |
| --- | --- |
| Antigravity | `agy acp` |
| Gemini CLI | `gemini --acp` |
| Claude Code | `claude-agent-acp` or `claude-code-acp`, Zed's adapter for it |
| Codex | `codex-acp`, Zed's adapter for it |
| OpenCode | `opencode acp` |
| Kimi Code | `kimi acp` |
| Mistral Vibe | `vibe-acp` |
| Lumo Code | `lumo acp` |

Lumo Code is Proton's coding agent. With Lumo itself (its default) it needs
a Proton plan that includes the Lumo API; when the account has none, the
Agent window says so in Lumo's words. Lumo Code also runs a local or other
model through its own providers (`lumo providers` lists them), still signed
in to Proton:

```toml
[acp_agents]
"Lumo (Ollama)" = "lumo --provider ollama --model qwen3.5:4b acp"
```

Claude Code and Codex do not speak ACP themselves. Where Claude Code or
Codex is installed and its adapter is not, Devixar runs the adapter with
`npx -y @agentclientprotocol/claude-agent-acp` (or `…/codex-acp`), so it
needs Node.js; the first start downloads it and takes a little longer. To
install the adapter once instead: `npm install -g
@agentclientprotocol/claude-agent-acp`. It signs in with your Claude Code
login.

- **It asks before it acts.** When the agent wants to run a tool or change a
  file, the tool in the conversation shows its choices, in its own words:
  Allow, Always Allow, Reject. A change to a file also shows as a diff over
  the editor, as Claude Code's do: **Accept** allows it once, **Reject**
  turns it down. **Stop** ends the agent's turn and cancels what it asked.
- **Files go through the editor.** The agent reads an open file as it is in
  its tab, unsaved edits included. A file it writes that is open is changed
  in its tab and saved, as one edit Undo takes back; other files are read
  and written on disk. In a tool, a change (the file with its **+**/**−**
  counts) shows that change over the editor again on a click, and a
  `file:line` opens the file there.
- **The agent's own choices** are under the input box: the model, the mode
  (ask first, accept edits, plan) and how much it thinks, as far as the
  agent offers them. Next to **Send**, the share of the model's context in
  use.
- **Signing in:** an agent that needs it says so, with its ways to sign in
  as buttons. Signing in by running the agent once in a terminal works too;
  then start a new conversation.

Each agent keeps its own settings, sign-in and quota, as in a terminal.
Text starting with `/` goes to the agent as typed, for its own commands.
Not there yet: earlier conversations of agents that do not list them
(Agent Sessions resumes those in a terminal), attaching files or images, and the editor running commands for
the agent, which runs them itself.

Your own agents go in `settings.toml`; one with the name of a found agent
takes its place:

```toml
[acp_agents]
"Gemini (Flash)" = "gemini --acp -m gemini-2.5-flash"
```

## Devixar Agent: your own models

Devixar has an agent of its own for the Agent tool window, for models that
come without one: Ollama's, and those of any service with an
OpenAI-compatible API, such as [Hetzner's Inference
API](https://docs.hetzner.com/ai/inference-api/), OpenRouter, Mistral,
DeepSeek, or a vLLM or LM Studio server of your own. It is listed as
**Devixar Agent (Ollama)** where Ollama is installed (also one for each
server in `ollama_hosts`), and as **Devixar Agent (NAME)** for each provider
you add.

To add one: Settings → Coding Agents → Devixar Agent → **Add AI
Provider…** (also on the first-run setup's AI step). Its buttons fill in
Hetzner, OpenRouter, Mistral, OpenAI or DeepSeek; give the API key and,
if you like, the model to start with. Adding it asks the service for its
models at once and says how many there are. Models that do not chat
(embeddings such as `bge-m3`, rerankers, speech, images) are left out of
the list, and a model under two spellings (`zai-org/GLM-5.3` and
`z-ai/glm-5.3`: the same name after the last `/`) is in it once. A
`models` list in its settings (below) is offered as it is.

- **What it can do:** read, list and search the project's files, change
  them (`edit_file` replaces text found once, `write_file` creates a file)
  and run shell commands in the project folder. Files outside the project
  folder are refused.
- **It asks first,** as the other agents do: a change shows as a diff over
  the editor with **Accept** and **Reject**, a command with Allow, Always
  Allow and Reject. Rejecting ends its turn, so you can say what you want
  instead. Files are read and written through the editor, unsaved edits
  included.
- **Under the input box:** the mode (Ask: edits and commands ask;
  Accept edits: commands ask; Plan: read-only) and the model, from the
  service's list. With `context_window` set, the share of it in use shows
  next to Send.
- **Its instructions:** the project's `AGENTS.md` (or `CLAUDE.md`, or
  `.github/copilot-instructions.md`); your own `AGENTS.md` in Devixar's
  settings folder (`~/.config/devixar/AGENTS.md`, on macOS
  `~/Library/Application Support/devixar/`), for every project; what each
  MCP server says about its tools; and what extensions' `agent` hooks
  print when a conversation begins or is resumed
  ([Extensions](extensions.md#hooks)), as Claude Code's SessionStart
  hooks do.
- **How far it goes on its own:** at most 200 model calls for one prompt
  (each round of reading, searching, editing or running a command is one),
  then it stops and "go on" carries on. Settings → Coding Agents → Devixar
  Agent → **Model calls per prompt** (`agent_max_steps`; 0: no limit)
  changes it, also for the conversations open; Esc stops it any time. It
  also stops when the model makes the same calls three times in a row and
  gets the same results each time, as it is going round in circles; the
  model is told why, should you say "go on".

The model must support tool calls (function calling): most current ones do,
the smallest local ones often don't, and the service then says so.

In `settings.toml`:

```toml
[[ai_providers]]
name = "Hetzner"
base_url = "https://inference.hetzner.com/v1"  # /chat/completions and /models are added
api_key_env = "HETZNER_INFERENCE_TOKEN"         # or api_key_command, or the key in secrets.toml
# model = "…"                                   # the one to start with; else the first listed
# models = ["…", "…"]                           # the list to offer, instead of asking /models
# context_window = 128000                       # optional, for the share in use
```

The key can come from three places, in this order: `api_key_command` (the
output of a command, such as `secret-tool lookup service hetzner`),
`api_key_env` (an environment variable), or the key typed into Add AI
Provider…, which is kept in `secrets.toml` next to `settings.toml`,
readable only by you, so `settings.toml` stays free of it. `api_key` in
`settings.toml` works too, but is best left out of a file people share.

Devixar Agent is `devixar --acp-agent NAME`: any other editor that speaks
ACP, such as Zed, can start it too.

### Sandbox

Devixar Agent's commands run in a sandbox where the system has one: on
Linux bubblewrap (`bwrap`, installed with Flatpak, or `bubblewrap` from
the package manager), on macOS the system's `sandbox-exec`. Windows has
none; commands there run as they are, asking first. In the sandbox a
command:

- writes only to the project folder, the temporary folder and package
  managers' caches (`~/.cache`, `~/.cargo/registry`, `~/.npm`, …;
  Settings → Coding Agents → Sandbox → **Writable folders**, `allow_write`
  in settings.toml; empty: only the project and the temporary folder). An
  `allow_write` entry ending in `/` is a folder: one not made yet, such
  as `~/.npm/` before the first `npm install`, is made when its parent
  is there (on Linux the sandbox can only open what exists);
- cannot read `~/.ssh`, `~/.aws`, `~/.gnupg`, the keyring and other
  secrets (Settings → Coding Agents → Sandbox → **Hidden files**,
  `deny_read` in settings.toml; also kept from the agent's `read_file`
  and `search`). Add `**/.env` to hide every `.env` in the project;
- cannot change the project's `.devixar`, `.git/hooks`, `.git/config`,
  `.vscode` and `.idea`, which could make Devixar, Git or another editor
  run something later, nor make one that is not there yet (while a
  command runs on Linux, an empty folder holds its place). The list is
  Settings → Coding Agents → Sandbox → **Protected files**, `deny_write`
  in settings.toml: in the project unless it starts with `~/` or `/`;
- reaches the network only while **Network in the sandbox** is on, and
  with **Allowed domains** only those hosts. Off, it reaches no server on
  your computer either (localhost: a database, a dev server), and on Linux
  cannot look names up through the system's resolver (systemd-resolved,
  nscd, avahi), which would carry data out in DNS queries;
- on Linux, cannot reach your desktop session's sockets in
  `/run/user/UID` and X11's (the D-Bus session bus, through which
  `systemd-run --user` would run anything outside the sandbox, the
  keyring, ssh-agent, gpg-agent, Wayland, podman), unless **Session
  sockets in the sandbox** is on. On macOS only their variables
  (`SSH_AUTH_SOCK` and the like) are unset.

The same lists hold for the agent's own read_file, search, edit_file and
write_file, also with the sandbox off or missing (like `denied_commands`;
the switch says where commands run, and an empty list lifts one). When the sandbox stops a command, the agent may run it again
outside it, which always asks, and says so. Settings → Coding Agents →
Sandbox turns it on and off and has the switches; the lists are in
`settings.toml`, after Claude Code's sandbox settings. A change applies
from the next prompt, also to conversations already open:

```toml
[sandbox]
enabled = true             # Claude Code: sandbox.enabled
auto_allow = false         # autoAllowBashIfSandboxed: sandboxed commands don't ask
allow_unsandboxed = true   # allowUnsandboxedCommands
excluded_commands = ["docker", "podman"]   # excludedCommands: always outside, asking
denied_commands = ["ssh", "scp", "git push", "docker run *"]   # permissions.deny Bash(…): never run
allowed_commands = ["ddev *", "npm test"]   # permissions.allow Bash(…): run without asking
network = true
allowed_domains = ["github.com", "*.github.com", "registry.npmjs.org"]  # allowedDomains; empty: any
allow_session_sockets = false   # D-Bus, ssh-agent, Wayland… reachable from commands
allow_write = ["~/.cache/", "~/.cargo/registry/", "~/.npm/", "~/.npmrc"]  # besides the project and /tmp
deny_read = ["~/.ssh", "~/.aws", "~/.gnupg", "**/.env", "**/.env.*"]
deny_write = [".devixar", ".git/hooks", ".git/config"]    # in the project unless ~/ or absolute
```

Entries of `deny_read` and `deny_write` may be patterns: `*` and `?`
stand for any characters but `/`, and `**` for any folders. `**/.env` is
`.env` in the project's folder and every one below it, `.env.*` is
`.env.local` in its top folder only, `~/.config/*/token` one in each of
those folders. Claude Code's `Read(…)` and `Edit(…)` rules can be pasted as
they are (`Read(.env)`, with no `/`, is `.env` in any folder, as in
`.gitignore`). For the agent's own tools a pattern holds for files made
later too; for commands it hides what it matches when the command starts,
looked for in every folder below its first wildcard except `.git` and
`node_modules`. Keep `**` inside the project: `~/**/token` would look
through your whole home folder before each command.

With `allowed_domains`, the command has no network of its own: it gets
`HTTP_PROXY`, `HTTPS_PROXY` and `ALL_PROXY` (HTTP and SOCKS5) pointing to
a proxy in Devixar, which connects only to the listed hosts.
`github.com` is that host, `*.github.com` its subdomains. curl, git over
HTTPS, cargo, npm, pip and Go use the proxy; a program that ignores these
variables reaches nothing. A refused host shows under the command,
and the agent is told, so it can say what the task needs or ask to run
the command outside the sandbox. Loopback (`localhost`) is not sent through
the proxy: on Linux it is the sandbox's own, so a server the command starts
can be reached, but not ones running on your computer.

`denied_commands` (Settings → Coding Agents → Sandbox → **Denied
commands**) are never run, in the sandbox or outside it, and also with the
sandbox off or missing: the agent is told so and asked not to get around
them, and the model hears the list from the start. An entry is one of:

- a program: `ssh`, or `sudo`, which refuses `sudo make`;
- a program and words that follow it, past its options: `git push`
  refuses `git -C repo push origin` but not `git log push`, and
  `docker run` refuses `docker run alpine` but not
  `docker exec web npm run build` or `docker compose run`. Options in the
  entry are found anywhere in the command, short ones by their letters in
  any order and bundle: `rm -rf` refuses `rm -fr x`, `rm -r -f x` and
  `rm -rfv x`, and `rm -r` all of those (not `rm -Rf`: `R` is another
  letter). A word after an option must come right after it:
  `find -exec rm` refuses `find . -exec rm {} \;`;
- a pattern for the whole command, with `*` for any text: `docker run *`,
  `* --version`. A `*` after a space matches nothing too (`git push *` is
  `git push` alone as well).

Claude Code's `Bash(…)` rules, `:*` included, can be pasted as they are.
Each command of the line counts: after `;`, `&&` and `|`, in `$(…)` and
backquotes, after `sudo`, `env` or `timeout 10`, and in `sh -c '…'`. A
script or program that runs one itself (a Makefile, `git` reaching a
server over ssh) is not seen; there the sandbox is what holds, which hides
`~/.ssh` and ssh-agent.

`allowed_commands` (Settings → Coding Agents → Sandbox → **Allowed
commands**) run without asking, in the sandbox or outside it: with
`ddev *`, ddev, which runs outside because it needs docker, no longer asks
each time. They are written as `denied_commands` are, but an entry without
`*` allows that command only (`npm test`, not `npm test -- --watch`). Each
command of the line must be one: `npm test && curl example.com` asks.
`cd` needs no entry, nor `env`, `timeout 10` or `nice` in front; `sudo`
does. Denied commands are still refused, Plan mode still runs none, and a
command the model asks to run outside the sandbox still asks.

`excluded_commands` (Settings → Coding Agents → Sandbox → **Excluded
commands**, docker and podman unless changed) always run outside the
sandbox, and ask first even with `auto_allow`: programs that need what the
sandbox takes away, such as their sockets. Allowed commands among them
do not ask. Each command of the line counts, as for `denied_commands`:
`cd web && docker compose up` runs outside too. An empty list runs
everything in it.

A protected path the project does not have yet cannot be created either:
on Linux an empty read-only folder holds its place while a command runs,
unless its parent folder is missing too (`.git/hooks` with no `.git`).

### In a terminal tab

The same agent also runs as a terminal chat: the terminal's **+** menu (and
Ctrl+Shift+T) lists **Devixar Agent (NAME)** for each provider, which runs
`devixar --chat NAME` in the project folder. It draws into the terminal's
scrollback, as Claude Code and Codex do:

- a card with the model, the folder and the MCP servers in use;
- the prompt in a box: Enter sends, `\` then Enter (or Alt+Enter) starts a
  new line, ↑ and ↓ go through earlier prompts, Esc clears it, Ctrl+C
  twice quits; typing `/` lists the commands: ↑ and ↓ move in the list,
  Tab completes the highlighted one and Enter runs it;
- under it the mode (Shift+Tab cycles Ask, Accept edits and Plan), the
  model and the context in use;
- while it works, a spinner with the time taken and the model's latest
  thought; Esc stops the turn. What you type meanwhile shows beside it,
  and Enter queues it: queued messages are sent together once the turn
  ends, or come back to the prompt box when you stop it (as in the Agent
  tool window);
- answers drawn from their Markdown, each tool call as `● Read(src/main.rs)`
  with its result under it, and a command's first lines of output;
- an edit shows its numbered diff and asks in a menu: Yes, Yes for the rest
  of the session, or No (Esc), with ↑↓ and Enter or 1 2 3.

Edits are written straight to disk, and the editor reloads them. The
commands: `/mode` and `/model` open a list to choose from (↑ ↓ and Enter,
Esc keeps the one in use; typing narrows the models, and `/model glm`
starts with the list narrowed), `/mode plan` and `/model NAME` choose
straight away, `/clear` (a new conversation; the last stays saved), `/thinking` (show the model's thinking in full), `/help` and
`/exit`. `devixar --chat NAME --yes` asks nothing. With its input or output not a terminal, it reads
lines and writes the same transcript without colors.

### Saved conversations

Devixar Agent saves each conversation after every prompt, in the Agent
tool window and in a terminal alike. They are kept in Devixar's data
folder, not in the project, a folder per project:
`~/.local/share/devixar/agent-sessions/<project>/<id>.jsonl` (on macOS
`~/Library/Application Support/devixar/…`, on Windows `%APPDATA%\devixar\…`).
The first line names it (title, provider, model, time); each further line is
one message, as the model was sent it.

Resume one:

- in the Agent tool window, from the button beside **+**;
- in Agent Sessions, which opens it in a terminal tab;
- in a terminal, `devixar --chat NAME --continue` for the project's latest,
  or `devixar --chat NAME --resume ID` for another.

The conversation is drawn again, and the model gets it back as it was, so it
goes on where it stopped. Delete a file to forget a conversation.

## MCP servers

MCP servers (Model Context Protocol), such as the reference
[memory server](https://github.com/modelcontextprotocol/servers/tree/main/src/memory), give agents
more tools. Ones listed in `settings.toml` reach every agent of the Agent
tool window: they are passed in its `session/new`, and Claude Code's,
Gemini CLI's and the other agents' adapters start them. Devixar Agent
starts them too, in the tool window and in a terminal tab, and offers
their tools to the model as `server__tool` (`memory__search_nodes`), with
what each server says about using them. These run without asking.

```toml
[[mcp_servers]]
name = "memory"
command = "npx -y @modelcontextprotocol/server-memory"
# cwd = "."                     # the project folder by default
# env = { MEMORY_FILE_PATH = "/home/me/memory.json" }
# disabled = true               # off, without taking it out
```

A server whose program is not found is left out, and the log says so.
Agents in terminal tabs read their own MCP configuration (`.mcp.json` for
Claude Code, `.codex/config.toml`, `.gemini/settings.json`), not this one.

## Agent sessions

The Agent Sessions tool window (the robot on the right) lists the coding
agents' earlier sessions in this project, newest first, with their titles.
Click one to resume it in a terminal tab:

| Agent | Read from | Resumed with |
| --- | --- | --- |
| Claude Code | `~/.claude/projects/` | `claude --resume ID` |
| Codex | `~/.codex/sessions/` | `codex resume ID` |
| Gemini CLI | `~/.gemini/tmp/` | `gemini --resume ID` |
| Kimi Code | `~/.kimi-code/sessions/` | `kimi --session ID` |
| Devixar Agent | `~/.local/share/devixar/agent-sessions/` | `devixar --chat NAME --resume ID` |

The list is read when the window opens; the refresh button reads it again.
OpenCode keeps its sessions in a database behind its own service, so they
are not listed.

## Your own agents and models

Any command that runs in a terminal can be an agent: an agent with a local
model, one with extra flags, a wrapper script. Add them in Settings → Coding
Agents as `Name = command`, or in `settings.toml`:

```toml
[agents]
"Aider (local)" = "aider --model ollama_chat/qwen3"
"Codex on Ollama" = "codex --oss -m gpt-oss:20b"
"Claude (Opus)" = "claude --model opus"
```

## Ollama

When [Ollama](https://ollama.com) is installed and running, the menu has an
**Ollama** submenu with every model from `ollama list`; picking one runs
`ollama run <model>` in a new tab. Embedding models are left out. Turn the
submenu off with Settings → Coding Agents → "List local models", or
`ollama_models_in_menu = false`.

### Ollama on another computer

A GPU box or a server running Ollama works too. Start Ollama there so it
listens on the network (`OLLAMA_HOST=0.0.0.0 ollama serve`), then add it in
Settings → Coding Agents → Ollama servers, or in `settings.toml`:

```toml
ollama_hosts = ["gpu-box", "http://10.0.0.5:11434"]
```

Port 11434 is used when none is given. Adding a server checks it at once
and says how many models it has. Its models appear as "model @ gpu-box" and
run with this computer's `ollama run`, in a tab with `OLLAMA_HOST` pointed
at the server, so the Ollama client must be installed here as well.
Ollama has no login of its own: reach a server over your LAN, a VPN or an
SSH tunnel rather than the open internet.

Agents that talk to Ollama themselves can use a remote server through
their own settings, for example
`"Aider (gpu-box)" = "OLLAMA_API_BASE=http://gpu-box:11434 aider --model ollama_chat/qwen3"`
under `[agents]`.
