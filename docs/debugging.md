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
selected frame, an expression field to evaluate, and the program's output.
F8 steps over, F7 into, Shift+F8 out, F9 resumes and Ctrl+F2 stops.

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
