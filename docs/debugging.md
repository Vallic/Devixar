# Debugging

Go is debugged with Delve and PHP with Xdebug (DDEV included).

| Action | Keys |
| --- | --- |
| Debug the test or program at the cursor | Shift+F9 |
| Step over / into / out | F8 / F7 / Shift+F8 |
| Resume / stop | F9 / Ctrl+F2 |
| Toggle breakpoint | Ctrl+F8, or click the gutter |
| Debug tool window | Alt+5 |

## What Shift+F9 debugs

Shift+F9 debugs what is at the cursor:

- **Go**, with [Delve](https://github.com/go-delve/delve): the test the cursor
  is in, the tests of a test file, the `main` package the file is in, or else
  the project's `main` package (the root, or the first under `cmd/`). Delve
  is found on `PATH` or in `~/go/bin`;
  `go install github.com/go-delve/delve/cmd/dlv@latest` installs it.
  `dlv_path` in [`settings.toml`](settings.md) points to another one.
- **PHP**, with [Xdebug](https://xdebug.org): Devixar starts listening for
  Xdebug (port 9003, `xdebug_port` in [`settings.toml`](settings.md)) and
  runs the test at the cursor or the file in a terminal with Xdebug on. In a
  DDEV project it runs `ddev xdebug on` first.
  For web requests, click the phone in the Debug window to listen, turn
  Xdebug on (`ddev xdebug on`, or a browser extension that sets the
  `XDEBUG_SESSION` cookie) and load the page. Requests that arrive while
  one is paused wait their turn.

## Breakpoints and the Debug window

Click in the gutter (or Ctrl+F8) for a breakpoint; breakpoints are kept per
project. The Debug window (Alt+5) has the call stack, the variables of the
selected frame, the watches, and the program's output. F8 steps over, F7
into, Shift+F8 out, F9 resumes and Ctrl+F2 stops.

### Conditions, hit counts and log messages

Right-click a breakpoint (or Ctrl+Shift+F8 on its line) to set:

- **Condition**: stop only when it is true, written in the program's
  language: `count > 10` in Go, `$count > 10` in PHP.
- **Hit count**: `5` stops at the 5th hit only, `>= 5` from the 5th on,
  `% 5` at every 5th.
- **Log message** (Go): print a line instead of stopping;
  `{expression}` shows a value: `total is {total}`.

Such a breakpoint has a ring in the gutter. Changes apply to a running
session too. When the debugger refuses one (a typo in the condition),
a notification says why, the breakpoint is drawn faded, and its dialog
shows the reason.

### Watches

Type an expression in the field above the variables and press Enter, or
right-click a variable while paused → Add to Watches (the selection, or
the variable at the caret such as `$this->name` or `cfg.Port`). Watches are
evaluated at every stop, in the selected frame; a variable can be expanded.
They are kept with the project; the pencil edits one, × removes it. In PHP,
expressions that are not plain variables are evaluated in the top frame.

## Containers and path mappings

For DDEV and Docker Compose projects Devixar listens on this machine and on
Docker's bridge networks, so PHP in a container reaches it at
`host.docker.internal`. DDEV's `/var/www/html` maps to the project; other
servers need a mapping in `.devixar/debug.toml` (Find Action → "Edit
Project Debug Settings"):

```toml
[xdebug]
path_mappings = { "/app" = "." }
```
