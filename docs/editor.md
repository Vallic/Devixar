# The editor

## The window

Project tree on the left, editor tabs in the middle, Structure,
Documentation, Databases, Containers and Notifications on the right,
terminal tabs at the bottom.

| Tool window | Where | Keys |
| --- | --- | --- |
| Project | left | Alt+1 |
| Search (text in files) | left (the magnifier) | Alt+3 |
| Structure | right | Alt+7 |
| Documentation | right (the book icon) | Alt+8 |
| Agent Sessions | right (the robot) | Find Action |
| [Databases](databases.md) | right (the cylinder) | Find Action |
| [Containers](databases.md#containers) | right (the box) | Find Action |
| Notifications | right, at the bottom (the bell) | Find Action |
| Terminal | bottom | Alt+F12 |
| Git (changes and log) | bottom | Alt+9 |
| Debug | bottom | Alt+5 |

The title bar has the branch switcher next to Tasks, and the gear that opens
[Settings](settings.md).

Ctrl+Shift+F12 hides every tool window for a full-width editor, and brings
the same ones back.

See [Keymap](keymap.md) for all shortcuts.

## Moving around and editing

**Back and forward.** Ctrl+Alt+Left returns to where the caret was before
the last jump: another file, Go to Definition, Go to Line, a search
result, a click further than ten lines away. Ctrl+Alt+Right goes forward
again. The mouse's back and forward buttons do the same, and so do
Ctrl+Alt+- and Ctrl+Shift+-, for desktops that keep Ctrl+Alt+arrows for
themselves.

**Tabs.** A middle click closes a tab. Its menu (right click) closes the
tabs to its left or right, and reopens the tab closed last; Reopen Closed
Tab is in Find Action too. Ctrl+Tab opens Recent Files, as Ctrl+E does.

**Lines.**

| | Keys |
| --- | --- |
| Join the line with the next one, or the selected lines | Ctrl+Shift+J |
| Upper or lower case for the selection, or the word at the caret | Ctrl+Shift+U |
| Start a new line below, from anywhere in the line | Shift+Enter |
| Start a new line above | Ctrl+Alt+Enter |
| Sort the selected lines | Find Action → Sort Lines |

With nothing selected, Ctrl+C copies the whole line and Ctrl+X cuts it;
Ctrl+V then puts it above the line the caret is in, whole.

**Folding.** Ctrl+Shift+[ collapses the block the caret is in and
Ctrl+Shift+] expands it, as the arrows beside the line numbers do. Collapse
All and Expand All are in Find Action.

**Long lines.** Markdown and plain text files wrap at the editor's width;
code does not. Settings → Editor → Soft wrap changes that to all files or
none, and Find Action → Soft Wrap in This Tab switches the open tab.

**Problems.** F2 goes to the next error in the file and Shift+F2 to the
previous one (to warnings when there are no errors). The status bar counts
them, and shows what the problem at the caret says.

## Search

- **The Search tool window** (Alt+3, the magnifier under the project icon)
  finds text in the project's files and keeps the results while you open
  them. Aa matches case (a capital letter in the text does too), W whole
  words, .* a regular expression. "File names…" takes the text to Go to
  File.
- **Go to File** (Ctrl+Shift+N): fuzzy; `file:line` works.
- **Recent Files** (Ctrl+E).
- **Find in Files** (Ctrl+Shift+F): smart case, `re:` for a regex, `w:` for
  whole words.
- **File Structure popup** (Ctrl+F12).
- **Find Action** (Ctrl+Shift+A): run a command by its name.

In a file: Find (Ctrl+F), Replace (Ctrl+R) and Go to Line (Ctrl+G).

## Structure

The Structure tool window (Alt+7) shows the structure of the current file and
follows the cursor.

## Markdown preview

A Markdown file can show its preview beside the editor or instead of it:
Ctrl+Shift+M switches between editor, side by side and preview only, as do
the three buttons at the top right of the file. Relative links open in the
editor; relative images show.

## Images

PNG, JPEG, GIF (animated too), WebP, BMP, TIFF, ICO and Netpbm files open as
pictures, fitted to the tab but never shown larger than their own size. The
toolbar above the image shows its size in pixels, format and file size, and
zooms it:

- **Ctrl+=** / **Ctrl+-**, or Ctrl and the mouse wheel, zoom in and out
  (5% to 3200%); the image scrolls when it is larger than the tab.
- **Ctrl+0** fits it to the tab again; **Ctrl+1** shows it at its actual
  size.
- The last button switches what shows through transparent parts: a
  checkerboard, white or black.

While an image has the focus, these keys zoom the image rather than the
window. An image reloads when it changes on disk.

SVG files open as text, with the drawing beside the code as you type, like
Markdown's preview: the same three buttons and Ctrl+Shift+M switch between
code, side by side and the drawing alone.

## CSV and TSV files

`.csv`, `.tsv` and `.psv` files open as a table: the first row as the
column names, numbers right-aligned, a value's line breaks shown as ↵. The
toolbar filters the rows (any cell containing the text, in any case), counts
them, and switches the delimiter (comma, semicolon, tab or pipe; Devixar
finds the one the file uses) and whether the first row is a header. Click a
column's name to sort by it, numbers as numbers; drag its edge to widen it,
or double-click the edge to fit its values. Ctrl+C copies the selected cell,
Ctrl+Shift+C its row with tabs between the cells, as spreadsheets paste
them; the right-click menu has both.

The three buttons at the top right (or Ctrl+Shift+M) switch between the
table, the text beside it, and the text alone; in the text each column has
its own color. The table follows the text as you edit it and as the file
changes on disk. Up to a million rows are shown.

## Web pages in the browser

Devixar has no browser inside, so an HTML (or SVG) file opens in yours,
from the two buttons at the top right of the file, the project tree's
right-click menu or Find Action:

- **Preview in Browser** (Alt+F2) serves the project from a small web
  server on `127.0.0.1`, so the page loads its CSS, scripts and images the
  way a web server would, root-relative paths included, and reloads by
  itself when you save or a tool changes a file. The server answers only
  this computer's browser, only for the project's files, and never hidden
  ones such as `.env` or `.git`. A folder without an `index.html` shows its
  files.
- **Open in Browser** opens the file itself (`file://`).

For a site that needs its own server (PHP, a framework's dev server), run
it as a [task](tasks.md) and open its address.

## Zoom and sizes

**Ctrl+=** and **Ctrl+-** zoom the whole window, the interface, the editor
and the terminal together, in steps from 50% to 300%; **Ctrl+0** goes back
to 100%. The status bar shows the zoom while it isn't 100%; click it to
reset. The zoom is kept in `settings.toml`.

Settings → Appearance sets the sizes the zoom starts from: the editor's
font size, the terminal's (0 is the editor's), and the interface size, the
base of the interface's text and spacing (16 by default). It also says when
scrollbars show: always (the default), on hover, while scrolling, or as the
system does.

## Terminal

Terminal tabs at the bottom, on alacritty's terminal engine: one per
[task](tasks.md), or as many shells as you like. Alt+F12 shows the terminal.
Ctrl+Shift+T asks what to open: Terminal (Enter) or one of your
[coding agents](ai-agents.md). The + button opens a shell right away.
Ctrl+PgDn / Ctrl+PgUp switch tabs and Ctrl+F4 closes one. Typing `exit` (or
Ctrl+D) closes the tab, a task's or an agent's tab too, and the terminal
with its last tab. A shell that fails as it starts keeps its tab, so its
error can be read.

Keys go to the program in the terminal: Tab completes in the shell, and
Shift+Tab and Escape are that program's too. The terminal speaks the
[kitty keyboard protocol](https://sw.kovidgoyal.net/kitty/keyboard-protocol/),
which programs such as Claude Code, Neovim, Helix and fish turn on to tell
keys apart that look the same otherwise: Shift+Enter from Enter, Ctrl+I from
Tab, Escape from the start of a key's code. In Claude Code, Shift+Enter
starts a new line and Enter sends. A program that does not ask for it gets
the usual xterm keys.

Alt with a key is sent as Alt (Escape first, as terminals do). A character
your keyboard layout types with AltGr, or with Option on a Mac (@ [ ] { } |
on many layouts), is typed as that character; Option with Enter, Backspace
or an arrow key is Alt.

Links open with a click. The pointer over one marks it:

- a link the program marked, as `gh`, Claude Code and `ls --hyperlink` do.
  When its text is not the address itself (`PR #421`), the corner of the
  terminal shows where it leads;
- a web address, in your browser;
- a file with a line number, as compilers, test runners and stack traces
  print them (`src/main.rs:12:5`, `app.ts(12,5)`, `File "main.py", line 12`):
  it opens in the editor at that line.

Ctrl+click (Cmd+click on macOS) also opens any other path that names a file,
such as the ones `git status` lists; a plain click on those stays a click,
so that clicking into the terminal does not open files. Paths are looked for
in the folder the terminal's program is in, and in the one the tab started
in. Shift+click and dragging select text as always. A program that reads the
mouse itself (Vim, htop, lazygit) gets the plain clicks: there, links open
with Ctrl+click.

Only web and mail addresses are handed to the system. A file opens in the
editor and is never run, a folder opens in the file manager, and a
`file://` link to another computer (over SSH) is not followed.

The shell is yours (`$SHELL`). On macOS it starts as a login shell, as in
Terminal, so `~/.zprofile` runs too (where Homebrew puts `/opt/homebrew/bin`
on PATH). Devixar started from Finder or the Dock takes the environment your
login shell sets up, so language servers, tasks and the Containers window
find the same tools as a terminal does.

## Notifications

The bell at the bottom of the right stripe collects what needs your
attention, with a red count of the unread ones:

- a language server that is not installed, with a button that installs it
  in a terminal tab (Devixar restarts the servers when it succeeds);
- a language server that stopped, with Restart;
- a [task](tasks.md) that failed, with its exit code, Show Output and
  Run Again (Linux and macOS);
- a new Devixar release.

A notice stays until you dismiss it; a failed task's goes away when the
task passes. Short confirmations still pop up and fade.

## Saving and reloading

- Files changed on disk reload automatically; unsaved edits are never
  overwritten without asking. This is what lets AI coding tools edit files
  from the terminal while you have them open (see
  [Working with AI coding tools](ai-agents.md)).
- **Autosave.** Devixar saves a file 3 seconds after you stop typing
  (`autosave_delay`), and saves every modified file when the window loses
  focus, when you click into the terminal (where tools and agents read the
  files), before tasks and git operations, and when you close a tab
  (`autosave`). Both are in Settings → Editor; `autosave_delay = 0` turns
  the first off.
- Autosave never overwrites a file that changed on disk while you had
  unsaved edits in it, or one that was deleted: the tab's banner asks.
- Saves after a pause in typing skip trimming trailing whitespace and
  adding the final newline, which would move text under the cursor; the
  other saves do them. Devixar's own settings, keymap and themes wait for
  an explicit save (Ctrl+S), so a half-typed line is not applied.
- The session (open files, expanded folders) is restored per project.
- [Local history](git.md#local-history) keeps a copy of each file as you
  save it, or as a tool changes it.

## Language features

Completion, hover docs, go to definition, diagnostics and formatting come from
language servers; see [Languages](languages.md). Reformat, Optimize Imports,
Auto-Indent Lines and comment toggling are in [Code style](code-style.md).

| | Keys |
| --- | --- |
| Go to Definition | Ctrl+B or Ctrl+click |
| Go to Implementation | Ctrl+Alt+B |
| Go to Type Declaration | Ctrl+Shift+B |
| Find Usages | Alt+F7 |
| Rename Symbol | Shift+F6 |
| Quick fixes and refactorings | Alt+Enter (also Ctrl+. and Ctrl+Alt+Shift+T) |
| Parameter Info | Ctrl+P |

Find Usages lists every place with a preview of its line; type to filter.
Rename changes the name everywhere the language server knows of, in open
and closed files, and says how many places changed; Ctrl+Z undoes it in
an open file. Alt+Enter offers what the server has for the cursor or the
selection: fixes for the problem on the line, extract method or variable,
inline, add the missing import, and so on, depending on the language
server.

A completion that needs an import brings it: choosing `Order` adds
`use App\Entity\Order;` (PHP), or the language's equivalent, with the
name. A function or method gets its parentheses, `load()`, with the caret
between them when it takes parameters (in languages that call with
parentheses, and not where one follows already).

Parameter Info shows the signature of the call the caret is in, above the
line, with the current parameter in color. It opens when you type `(` or
`,`, after choosing a function from completion, and with Ctrl+P; it follows
the caret, and closes with Escape or when the caret leaves the call. (Names
before each argument, as PhpStorm draws them inside the line, need inlay
hints, which the editor can't draw and free intelephense doesn't give.)

What the language server finds unused (an import, a variable) is grey, and
what it marks deprecated is struck through. In PHP, a name written with its
namespace though the file imports it shows the namespace in grey:
`\App\Entity\` in `\App\Entity\Order::load()`; Alt+Enter shortens it.

## The status bar

From left to right: the project folder, its frameworks, what the problem
at the caret says, or else who last changed the current line (see
[Git](git.md#who-changed-this-line)), then the file's errors and warnings
(click for the next one), the cursor position, line endings, indentation,
the language, the version the
project uses (such as PHP 8.3+ from `composer.json`, Go 1.24 from
`go.mod`, Node 22 from `.nvmrc`; hover for where it comes from; the
installed one when the project does not say), the schema of a YAML or
JSON file, the language server, the memory in use, and the zoom when it
isn't 100%.

**Memory in use** is what Devixar and the programs it started take
together, in every window. Click it for the parts: Devixar itself, each
language server, each terminal tab with what runs in it (a coding agent, a
dev server), and anything else, such as a debugger. Each program counts
with the programs it started in turn. Restart Language Servers, in the same
popup, gives back what a server has built up; a window left in the
background stops its servers by itself after a while
([Languages](languages.md#idle-windows)). The numbers are what the
system calls resident memory, as `top` shows it; they update every few
seconds while a Devixar window is in front, and a program started just now
can take a little longer to be listed. Settings → Appearance → Status Bar
turns the indicator off (`memory_indicator` in [settings](settings.md)).

Closing a project, or its window, stops its language servers.
