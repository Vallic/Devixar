# Working with AI coding tools

Devixar is built to sit next to a coding agent. The agent runs in a terminal
tab inside the project folder and edits files there; open files reload as
they change, and unsaved edits in the editor are never overwritten without
asking.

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

Settings → Coding Agents shows which of them were found, and where.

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
