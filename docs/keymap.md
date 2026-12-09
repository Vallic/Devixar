# Keymap

The default shortcuts are those of JetBrains IDEs, so they carry over for
anyone switching: their Windows/Linux keymap, listed below, and on macOS
their macOS keymap ([below](#macos)). **F1** (**Cmd+?** on macOS) shows them
all in a searchable popup, with your own shortcuts included, as your system
has them.

| Action | Keys |
| --- | --- |
| Go to File | Ctrl+Shift+N |
| Recent Files | Ctrl+E |
| Switch File (quick press: the file before; held: the list) | Ctrl+Tab |
| Navigate back / forward (also the mouse's back and forward buttons) | Ctrl+Alt+Left / Ctrl+Alt+Right, or Ctrl+Alt+- / Ctrl+Shift+- |
| Find in Files | Ctrl+Shift+F |
| Replace in Files | Ctrl+Shift+R |
| File Structure popup | Ctrl+F12 |
| Find Action | Ctrl+Shift+A |
| Run Task… | Alt+Shift+F10 |
| Run (last task while it fits the open file, else the file's run task) | Shift+F10 |
| Rerun last task | Ctrl+F5 |
| Run test at cursor, else the file's tests, else the file | Ctrl+Shift+F10 |
| Build (the open file's project part) | Ctrl+F9 |
| Project / Search / Structure / Documentation | Alt+1 / Alt+3 / Alt+7 / Alt+8 |
| Terminal / new terminal or coding agent | Alt+F12 / Ctrl+Shift+T |
| Mention the file and selected lines in Claude Code | Ctrl+Alt+K |
| Git (changes and log) | Alt+9 |
| Git: Commit / Push / Pull | Ctrl+K / Ctrl+Shift+K / Ctrl+T |
| Hide all tool windows, and bring them back | Ctrl+Shift+F12 |
| Next / previous terminal tab, close it | Ctrl+PgDn / Ctrl+PgUp, Ctrl+F4 |
| Find in the terminal's output | Ctrl+Shift+F (in the terminal) |
| Open a link in the terminal / any file path in it | Click / Ctrl+click |
| Select file in project tree | Alt+F1 |
| Save / save all | Ctrl+S / Ctrl+Shift+S |
| Close tab | Ctrl+F4, Ctrl+W, middle click |
| Reopen closed tab | Find Action, or the tab's menu |
| Next / previous tab | Alt+Right / Alt+Left |
| Comment line / block | Ctrl+/ / Ctrl+Shift+/ |
| Duplicate line, delete line | Ctrl+D, Ctrl+Y |
| Move line up / down | Alt+Shift+Up / Down |
| Join lines | Ctrl+Shift+J |
| Toggle case (the selection, or the word at the caret) | Ctrl+Shift+U |
| Start a new line below / above, from anywhere in the line | Shift+Enter / Ctrl+Alt+Enter |
| Copy / cut the whole line (nothing selected) | Ctrl+C / Ctrl+X |
| Paste from History (the last 20 copied texts) | Ctrl+Shift+V |
| Insert snippet (or type its prefix, then Tab) | Ctrl+J |
| Select next occurrence / undo / select all | Alt+J / Alt+Shift+J / Ctrl+Alt+Shift+J |
| Expand / shrink selection | Alt+Up / Alt+Down |
| Add caret above / below | Ctrl+Alt+Up / Ctrl+Alt+Down |
| Go to matching bracket | Ctrl+Shift+\ |
| Copy path / copy reference (`path:line`) | Ctrl+Shift+C / Ctrl+Alt+Shift+C |
| New scratch file | Ctrl+Alt+Shift+Insert |
| Collapse / expand the block at the caret | Ctrl+Shift+[ / Ctrl+Shift+] |
| Next / previous problem in the file | F2 / Shift+F2 |
| Next / previous change since the last commit | Alt+F5 / Alt+Shift+F5 (also Ctrl+Alt+Shift+Down / Up) |
| Git: Rollback Lines (changed lines at the caret) | Ctrl+Alt+Z |
| Go to line | Ctrl+G |
| Find / replace in file | Ctrl+F / Ctrl+R |
| Next / previous match | F3 / Shift+F3 |
| Go to symbol in the project | Ctrl+Alt+Shift+N |
| Problems tool window | Alt+6 |
| Hide all tool windows | Ctrl+Shift+F12 |
| Completion | Ctrl+Space |
| Quick documentation (language server) | Ctrl+Q |
| Parameter info (VS Code preset: Ctrl+Shift+Space) | Ctrl+P |
| Run the SQL statement at the caret (`.sql` files) | Ctrl+Enter |
| Markdown preview: editor, side by side, preview only | Ctrl+Shift+M |
| Preview an HTML page in the browser | Alt+F2 |
| Zoom in / out / back to 100% | Ctrl+= / Ctrl+- / Ctrl+0 |
| In an image: zoom in / out, fit to the tab, actual size | Ctrl+= / Ctrl+-, Ctrl+0, Ctrl+1 |
| Go to definition | Ctrl+B, F12, Ctrl+click |
| Go to implementation / type declaration | Ctrl+Alt+B / Ctrl+Shift+B |
| Find usages (the Usages tool window) / in a list to choose from | Alt+F7 / Ctrl+Alt+F7 |
| Rename symbol | Shift+F6 |
| Quick fixes and refactorings | Alt+Enter, Ctrl+. |
| Reformat code (file, or the selected lines) | Ctrl+Alt+L |
| Optimize imports | Ctrl+Alt+O |
| Auto-indent lines | Ctrl+Alt+I |
| Debug the test or program at the cursor | Shift+F9 |
| Step over / into / out | F8 / F7 / Shift+F8 |
| Resume / stop | F9 / Ctrl+F2 |
| Toggle breakpoint | Ctrl+F8, or click the gutter |
| Breakpoint condition, hit count, log message | Ctrl+Shift+F8, or right-click it |
| Debug tool window | Alt+5 |
| Settings | Ctrl+Alt+S |
| Keyboard shortcuts | F1 |

In the project tree: arrows to move and expand, Enter to open, F4 to open,
Delete to move to trash, Shift+F6 to rename, Escape back to the editor.
Ctrl+click, Shift+click and Shift+Up/Down select several rows, Ctrl+A all;
Ctrl+C, Ctrl+X and Ctrl+V copy, cut and paste files, Ctrl+D duplicates.

## Without a mouse

Everything can be reached from the keyboard:

- **Find Action** (Ctrl+Shift+A) lists every command, including those in the
  title bar's menus: Run Task…, Git: Branches…, Rename Project…, Start Coding
  Agent…, Settings pages, About.
- **Tool windows**: Alt+1, Alt+3, Alt+5, Alt+7, Alt+8, Alt+9 and Alt+F12 open a tool
  window and move the focus there; pressed again in it, they hide it. Escape
  goes back to the editor from every tool window except the terminal, where
  Escape, Tab and Shift+Tab belong to the program running in it.
- **Lists**: the project tree, the Structure filter, the search bar, pickers
  and the licenses list move with Up/Down and open with Enter.
- **Pickers and dialogs** close with Escape.

## Your own shortcuts

Your own shortcuts go in `~/.config/devixar/keymap.toml` (Settings → Keymap
→ "Edit keymap.toml"); they are added to the default ones, and saving the
file applies them. `preset = "vscode"` adds VS Code's shortcuts (Ctrl+P,
Ctrl+Shift+P, F2 to rename, Shift+F12 for usages, Ctrl+. for quick fixes, …)
as well.

```toml
preset = "default"

[bindings]
go-to-file = "ctrl-p"
format = ["ctrl-alt-l", "ctrl-shift-i"]
```

Keyboard Shortcuts (F1) shows each command's id. A shortcut for a project
task goes in the task itself (`key` in [`.devixar/tasks.toml`](tasks.md#project-tasks)).

Shortcuts from JetBrains IDEs and VS Code can also be
[imported](import.md). On macOS and Windows the file is in a different
folder; see [Settings](settings.md#where-files-are-kept).

## macOS

On macOS the shortcuts are those of JetBrains' macOS keymap: Cmd where the
table above has Ctrl (Cmd+S, Cmd+Shift+A, Cmd+B, Cmd+/, …), Option for Alt,
and these where that keymap has its own:

| Action | Keys on macOS |
| --- | --- |
| Settings | Cmd+, |
| Keyboard shortcuts | Cmd+? (Cmd+Shift+/) |
| Quick documentation | F1, Ctrl+J |
| Go to File / Go to Symbol | Cmd+Shift+O / Cmd+O, Cmd+Option+O |
| Go to line | Cmd+L |
| Next / previous match | Cmd+G / Cmd+Shift+G |
| Tool windows | Cmd+1, Cmd+3, Cmd+5 … Cmd+9 |
| Next / previous tab (editor and terminal) | Cmd+Shift+] / Cmd+Shift+[ |
| Close tab | Cmd+W |
| Delete line | Cmd+Backspace |
| Comment block | Cmd+Option+/ |
| Collapse / expand the block at the caret | Cmd+Option+[ / Cmd+Option+] |
| Select next occurrence / undo / select all | Ctrl+G / Ctrl+Shift+G / Ctrl+Cmd+G |
| Refactor this (quick fixes and refactorings) | Option+Enter, Ctrl+T |
| New scratch file | Cmd+Shift+N |
| Run Task… / Run / run test at cursor / rerun last | Ctrl+Option+R / Ctrl+R / Ctrl+Shift+R / Cmd+R |
| Debug / resume | Ctrl+D / Cmd+Option+R |
| Move to trash (project tree), open | Cmd+Backspace, Cmd+Down |
| Find in the terminal's output | Cmd+F |
| Copy / paste in the terminal | Cmd+C / Cmd+V |

Control stays Control where JetBrains keeps it: completion (Ctrl+Space),
Switch File (Ctrl+Tab), optimize imports (Ctrl+Option+O), auto-indent
(Ctrl+Option+I), join lines (Ctrl+Shift+J). Ctrl+Up and Ctrl+Down, which
scroll by a line elsewhere, are Mission Control's. Ctrl+Space switches the
input source on a Mac by default: turn that off in System Settings →
Keyboard → Keyboard Shortcuts → Input Sources to complete with it.

Your keymap.toml takes keys as written: `cmd-` for Cmd there. The VS Code
preset follows VS Code on macOS: Cmd where it has Ctrl.

On Windows, Ctrl+V pastes in the terminal as well as Ctrl+Shift+V, as in
Windows Terminal; Ctrl+C copies when text is selected and interrupts
otherwise.
