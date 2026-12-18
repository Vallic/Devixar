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
| [Agent](ai-agents.md#the-agent-tool-window) | right (the speech bubble) | Find Action |
| Agent Sessions | right (the robot) | Find Action |
| [Databases](databases.md) | right (the cylinder) | Find Action |
| [Containers](databases.md#containers) | right (the box) | Find Action |
| Notifications | right, at the bottom (the bell) | Find Action |
| Terminal | bottom | Alt+F12 |
| Git (changes and log) | bottom | Alt+9 |
| Debug | bottom | Alt+5 |
| Problems | bottom (the triangle on the left) | Alt+6 |
| Usages | bottom | Alt+F7 |

The title bar has the branch switcher next to Tasks, and the gear that opens
[Settings](settings.md).

**Files in the project tree.** Ctrl+click and Shift+click (or Shift+Up and
Shift+Down) select several rows; the right-click menu and Delete then act
on all of them; Delete moves to the trash (a file that cannot go there is
deleted for good only after a second question). Ctrl+C or Ctrl+X and then Ctrl+V copy or move files into
the selected folder (a file's folder when a file is selected), and Ctrl+D
duplicates: a copy that would take an existing name is called `a copy.txt`,
then `a copy 2.txt`. Drag rows onto a folder to move them, after a
question; open tabs follow, and language servers may update the imports
that name them. When you rename or move one file or folder and no
language server changed anything, Devixar looks for what names it as text
and lists the places to update, as Rename does: its name (a Twig
`include 'partials/line.html.twig'`, a `require`), its path from the
project's folder after a move, and for a folder, `css/` in the files
beside it (`css/cart.css` in a `.libraries.yml`). Files dropped from a file manager are copied in. Copied
files paste into other apps as their paths; on macOS and Windows files
copied in a file manager paste into the tree, on Linux the file manager's
text does when it is only paths.

**Dropping files on the window.** Files dragged from a file manager onto
the editor open in tabs (up to 20 at once), and a folder opens as a
project, in this window or another as [Settings](settings.md) say. On the
start screen a file opens with the project it belongs to. A row of the
project tree dropped on the editor opens the file. Dropped on the terminal,
files and tree rows type their paths, quoted for the shell, without Enter.

Ctrl+Shift+F12 hides every tool window for a full-width editor, and brings
the same ones back.

**Split editor.** Split Right and Split Down, in a tab's menu and in Find
Action, show two files side by side or one above the other; the divider
can be dragged. Move Tab to the Other Group, Go to the Other Group and
Unsplit are in Find Action too. Ctrl+Enter (or Ctrl+click) in Go to File,
Recent Files and the other choosers opens the file in the other group. A
split shows a file once, so it needs two open files; closing a group's
last tab ends it, and it comes back with the project.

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
Tab is in Find Action too.

**Switching files.** A quick Ctrl+Tab goes back to the file you used
before. Hold Ctrl and the list of recent files stays open: Tab moves down
it, Shift+Tab up, and letting go of Ctrl opens the selected file. Ctrl+E
opens the same list, to search in and pick with Enter.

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
Ctrl+Shift+V (Paste from History) lists the last 20 texts copied or cut in
the editor, newest first, and pastes the one you pick. They are kept in
memory only, for every window, and gone when Devixar closes.

**Folding.** Ctrl+Shift+[ collapses the block the caret is in and
Ctrl+Shift+] expands it, as the arrows beside the line numbers do. Collapse
All and Expand All are in Find Action.

**Long lines.** Markdown and plain text files wrap at the editor's width;
code does not. Settings → Editor → Soft wrap changes that to all files or
none, and Find Action → Soft Wrap in This Tab switches the open tab. A file
with a line longer than 64 KB (minified code, JSON on one line) always
wraps: unwrapped, a line that long would make the editor slow.

**Problems.** F2 goes to the next error in the file and Shift+F2 to the
previous one (to warnings when there are no errors). The status bar counts
them, and shows what the problem at the caret says. The Problems tool
window (Alt+6, or a click on the count) lists what the language servers
report, by file: for the open files, and for the whole project where the
server checks it all (Rust's and Go's). Enter or a click goes there.

**Typing.** Home goes to the first character of the line, and pressed
again to its start. Backspace in a line's indentation removes one level of
it. Enter continues a `///` or `/** */` doc comment and a Markdown list or
quote; Enter on an empty item ends the list. Ctrl+Up and Ctrl+Down scroll
by a line without moving the caret.

**Selecting.**

| | Keys |
| --- | --- |
| Select the word at the caret, then add its next occurrence with a caret of its own | Alt+J |
| Take the last one back / select all occurrences | Alt+Shift+J / Ctrl+Alt+Shift+J |
| Expand the selection to the word, expression, block… / shrink it | Alt+Up / Alt+Down |
| Add a caret above / below | Ctrl+Alt+Up / Ctrl+Alt+Down |
| Select a page up / down | Shift+PageUp / Shift+PageDown |

**Brackets and the word at the caret.** The bracket that matches the one
at the caret is framed, and Ctrl+Shift+\ jumps to it. The other places the
word at the caret (or the selected text) is written in the file are
marked; Settings → Editor turns that off.

**Right margin.** A line at the column the file's
[code style](code-style.md) lets lines reach (`max_line_length`); Settings →
Editor turns it off.

## Snippets and Emmet

Type a snippet's prefix and press Tab: `fore` in PHP writes a `foreach`,
`log` in JavaScript a `console.log()`, `iferr` in Go an error check. Tab
then moves to the next place to fill in, Shift+Tab back, and the last Tab
leaves the caret where the snippet ends. Ctrl+J lists the snippets of the
file's language to pick one.

Devixar comes with snippets for PHP, JavaScript and TypeScript, Rust, Go,
Python and Bash. Your own go in `~/.config/devixar/snippets.toml` ("Edit
snippets.toml" in Find Action); one with the same prefix replaces the
built-in one, and saving the file applies it:

```toml
[php.pubf]
description = "public function"
body = '''
public function ${1:name}($2): ${3:void}
{
	$0
}'''
```

`$1`, `$2`… are the places to fill in, `${1:text}` with a default,
`${1|one,two|}` with a choice; `$0` is where the caret ends. A leading tab
in the body is one indent of the file, spaces or tabs as its code style
says. Languages are named as in the status bar's language list; JavaScript
snippets also work in TypeScript, HTML ones in Twig, CSS ones in SCSS.

**Emmet.** In HTML and Twig, Tab after an abbreviation writes the markup:
`ul>li.item$*3` gives a list of three items `item1` to `item3`,
`div#main>p+a[href]` a `div` with a paragraph and a link, `!` a whole HTML5
page; Tab then goes through the places to fill in. A plain word expands
only when it is an HTML tag, so Tab after other words indents as usual.
Settings → Editor → Emmet turns it off.

## Search

- **The Search tool window** (Alt+3, the magnifier under the project icon)
  finds text in the project's files and keeps the results while you open
  them. Aa matches case (a capital letter in the text does too), W whole
  words, .* a regular expression, +ign also looks in what `.gitignore`
  leaves out. "File names…" takes the text to Go to File.
- **File mask**: the funnel button opens a field for gitignore-style
  globs, separated by commas: `*.php, *.inc` looks in those files only,
  `!tests/**` leaves the top-level `tests` folder out (`!**/tests/**` any
  `tests` folder).
- **Replace in Files** (Ctrl+Shift+R, or the replace button): type the
  replacement and press Enter or "Replace All…". A list of the files with
  matches comes first, each with a checkbox and its count; nothing changes,
  and nothing is saved, before you press Replace. Files open in a tab change
  there, where Ctrl+Z undoes it, and their matches are counted in the tab,
  unsaved edits included; the others change on disk after their content
  went to Local History. A file that changed after the list was made is
  left as it is, and the note after Replace says how many. With a regular expression, `$1` or `${name}` put in a group
  (`${1}x` when letters follow). Files over 2 MB and files that are not
  UTF-8 are left alone, and the list says how many.
- **Go to File** (Ctrl+Shift+N): fuzzy; `file:line` works.
- **Go to Symbol** (Ctrl+Alt+Shift+N): a function, class or method anywhere
  in the project by name, from the running language servers, or from the
  project's files themselves where none runs.
- **Recent Files** (Ctrl+E).
- **Find in Files** (Ctrl+Shift+F): smart case, `re:` for a regex, `w:` for
  whole words.
- **File Structure popup** (Ctrl+F12).
- **Find Action** (Ctrl+Shift+A): run a command by its name.

Go to File and Find in Files skip what `.gitignore` leaves out (`vendor`,
`node_modules`, a Drupal site's `web/core`); "Include ignored files"
(Alt+I) looks there too.

**In a file**: Find (Ctrl+F) opens the find bar, Replace (Ctrl+R) with a
replace field. It matches case, whole words or a regular expression,
counts and marks every match, and F3 / Shift+F3 go to the next and
previous one, also after the bar is closed. Replacing with a regular
expression takes `$1` groups. Go to Line is Ctrl+G.

## Structure

The Structure tool window (Alt+7) shows the structure of the current file and
follows the cursor.

**Breadcrumbs** under the editor show the folders and the file of the open
tab, then the class, function or heading the caret is in. Click a folder or
the file to show it in the project tree, a symbol to go to its name. They
can be turned off in Settings → Editor.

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
error can be read. Double-click a tab, or right-click it, to give it a name
of your own; programs then no longer change it.

Right-click in the terminal for Copy, Paste, Select All, Find, Clear Buffer
(the output and its scrollback), and Rename, New and Close Tab. In a program
that reads the mouse (Vim, htop, lazygit) the right button is the
program's: there the menu opens with Shift+right-click.

Ctrl+Shift+F (Cmd+F on macOS) finds text in the output, scrollback
included: every match on screen is marked, Enter goes to the one above
(older output) and Shift+Enter to the one below. Aa matches case and .*
takes a regular expression. Escape closes the bar and you type in the
terminal again. Ctrl+F stays with the shell.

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
in. Shift+click and dragging select text as always. In a program that reads
the mouse itself (Vim, htop, lazygit, Claude Code's full-screen view) a
click on a link opens it too; every other click is the program's, and so is
a drag that starts on a link.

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

## Files

- **New Untitled File** (Find Action) opens an empty file; Ctrl+S asks
  where to save it. **Save As…** saves any file under another name.
- **Scratch files** (Ctrl+Alt+Shift+Insert): a file of a language you
  choose, kept in Devixar's own folder rather than the project, for trying
  something out. Scratch Files… (Find Action) lists them.
- **Copy Path** (Ctrl+Shift+C), Copy Path in Project, and **Copy
  Reference** (Ctrl+Alt+Shift+C), which copies `src/cart.php:12` for the
  caret's line; also in the tab's and the editor's menus.
- **Encodings and line endings.** A file that is not UTF-8 is read in the
  encoding set in Settings → Editor (Windows-1252 unless changed) and saved
  back in it; UTF-16 and a byte order mark are recognized and kept. Click
  the status bar's encoding to reopen or save in another, its line endings
  to switch between LF and CRLF, its language to highlight the file as
  another.
- A file opens again where it was left: the caret and scroll position are
  remembered for the last 60 files of a project. Two open files of the
  same name show their folders in the tab.
- **Large files.** Files up to 8 MB open for editing. Larger ones, up to
  256 MB, open read-only, without highlighting, folding, Structure or Git
  marks; their lines longer than 4,096 characters are shown broken into
  rows.
- **Very large files**, over 256 MB (logs, database dumps), are shown a
  page of 8 MB at a time, read-only. The bar above the text says where the
  page is in the file; First, Previous, Next and Last move between pages,
  and a click on the strip under them goes to that point of the file.
  Previous Page and Next Page of Large File are in Find Action, for a
  shortcut in keymap.toml (`previous-page`, `next-page`). Find searches the
  page shown, and line numbers count from the page's first line. When the
  file grows, as a log does, the page is read again.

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
  Neither do Save All and closing the window. Ctrl+S in such a tab asks you
  to choose first (Load Disk Version or Keep My Changes); in a deleted
  file's tab it creates the file again.
- Closing the window or the project saves every modified file. A file that
  could not be saved, or waits for its banner, is named in a question
  before its edits are lost; so are programs still running in the terminal.
- A save never leaves half a file: the new content is written beside it and
  then takes its place. Permissions and symbolic links stay; a file with
  other hard links, or another owner, is written in place.
- Saves after a pause in typing skip trimming trailing whitespace and
  adding the final newline, which would move text under the cursor; the
  other saves do them. Devixar's own settings, keymap and themes wait for
  an explicit save (Ctrl+S), so a half-typed line is not applied.
- **Reformat on save**: with `format_on_save = true` in a
  [code style](code-style.md) (or Settings → Code Style), Ctrl+S
  reformats the file before saving it. Autosave doesn't.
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

Find Usages lists every place with a preview of its line in the Usages
tool window at the bottom, where it stays while you go through it with Up,
Down and Enter. Show Usages (Ctrl+Alt+F7) shows them in a list to choose
from instead; type to filter.
Find Usages and Refactor → Rename… are also in the editor's right-click
menu. Rename changes the name everywhere the language server knows of, in
open and closed files, and says how many places changed; Ctrl+Z undoes it
in an open file.

Where no language server can rename (intelephense without its paid
licence, or a file with no server), Rename finds the name by text instead:
as a whole word, in the project's files without what `.gitignore` leaves
out. It lists each place with its line, to untick what is something else
before anything changes, as text can't tell one class's `total()` from
another's. A PHP or shell `$variable` is renamed in its own file only;
renaming a function, variables with its name are listed but not ticked.
Open files change in their tab, where Ctrl+Z undoes it; the others change
on disk, with their content before kept in Local History.

Alt+Enter offers what the server has for the cursor or the
selection: fixes for the problem on the line, extract method or variable,
inline, add the missing import, and so on, depending on the language
server.

The completion list holds what fits what is typed, the best fits first:
the whole name, its beginning, the beginnings of its words (`gt` for
`grandTotal`), a piece inside it, then its letters in order. Files without
a language server complete the words already in the file from the third
letter on (not in comments and strings; in Markdown and plain text only
with Ctrl+Space). Settings → Editor → Complete words from the file turns
that off.

A completion that needs an import brings it: choosing `Order` adds
`use App\Entity\Order;` (PHP), or the language's equivalent, with the
name, in PHP, Python, TypeScript, JavaScript and Rust; the list shows the
module a name comes from. A function or method gets its parentheses, `load()`, with the caret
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
