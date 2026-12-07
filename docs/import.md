# Importing projects and settings

Settings → Import brings your setup over from JetBrains IDEs and VS Code
(also VSCodium, Code - OSS and Cursor):

- **Projects**: the folders on the editor's list of projects that still
  exist, with the names you gave them in a JetBrains IDE.
- **Settings**: theme, fonts and editor options.
- **Code style** per language.
- **File types**: VS Code's `files.associations`.
- **Shortcuts**: the ones you changed yourself.

Each editor found is listed with an **Import…** button (for JetBrains IDEs,
the newest version of each). The dialog shows what was found, part by part.
Every part has a checkbox, and so has every project: untick what you don't
want, and the button says what will be imported. Nothing is written before
you press it. What can't be carried over is listed under "Not imported".

**Projects of all editors**, the first entry, lists only the projects, of
every editor at once and each folder once. The start screen's **Import…**
button opens the same list, and so does Import Projects from JetBrains or
VS Code… in Find Action (Ctrl+Shift+A).

Imported projects are added to the [start screen](getting-started.md#the-start-screen)
after the ones Devixar has; projects it lists already are not offered
again. Folders on other computers (SSH, WSL, dev containers) and folders
that no longer exist are left out, and the dialog says how many.

Settings, code style, file types and shortcuts end up in the usual places:
[`settings.toml`](settings.md) and [`keymap.toml`](keymap.md#your-own-shortcuts).

## Where it is read from

| Editor | Folder | Projects from |
| --- | --- | --- |
| JetBrains IDEs | `~/.config/JetBrains/<IDE><version>` (Linux), `~/Library/Application Support/JetBrains/…` (macOS), `%APPDATA%\JetBrains\…` (Windows) | `options/recentProjects.xml` (`recentSolutions.xml` in Rider) |
| VS Code and relatives | `~/.config/Code/User` (Linux), `~/Library/Application Support/Code/User` (macOS), `%APPDATA%\Code\User` (Windows) | `workspaceStorage/*/workspace.json`; the folders of a `.code-workspace` file each become a project |

Nothing in those folders is changed.

## Related

- A project's code style file (`.devixar/code_style.toml`) starts from the
  project's JetBrains code style when `.idea/codeStyles` has one; see
  [Code style](code-style.md).
- `preset = "vscode"` in `keymap.toml` adds VS Code's shortcuts (Ctrl+P,
  Ctrl+Shift+P, …) to the default ones; see [Keymap](keymap.md).
