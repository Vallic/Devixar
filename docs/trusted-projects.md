# Trusted projects

Opening a project can run its code. Language servers may run its build
scripts (rust-analyzer does), or its own copy of TypeScript or Python; Git
runs commands a repository's configuration names (`core.fsmonitor`, diff
drivers); and the project's `.devixar/` files name commands for tasks,
formatting, debugging and database passwords.

So the first time you open a project, Devixar asks whether to trust it:

- **Trust Project**: everything works as usual. With **Trust every project
  in ~/Projects** checked, the folder above it is trusted instead, and the
  projects you open from it later are not asked about. That is offered for
  a folder of projects in your home folder, not for Downloads, the desktop
  or the temp folder.
- **Restricted Mode** (also Enter and Escape): you can read and edit the
  files, search, and use the terminal, and none of the project's code runs.
- **Don't Open**: closes it.

Projects you had opened before Devixar 0.2.0 are trusted already.

## Restricted mode

The status bar shows **Restricted Mode**; click it to trust the project.
In restricted mode:

| What | Then |
| --- | --- |
| Language servers | Don't start: no completion, diagnostics or go to definition from them. The status bar says so. |
| Git | Doesn't run: no changes, blame, history or switching branches (the branch's name is read from `.git/HEAD`). |
| Tasks, Build, Run, the test at the cursor, Debug | Ask to trust the project instead. |
| Reformat with a formatter command | Asks to trust the project. On Ctrl+S with `format_on_save`, the file is saved without it. |
| `.devixar/databases.toml` | Not read (a connection's `password_command` is a shell command, and `ssh` signs in to a server). DDEV, `.env` and Compose databases are still found, and so are your own `databases.toml`'s connections for the project. |

Your own things are not the project's, and work as usual: extensions
(which you installed), the terminal, coding agents you start (which ask
their own questions), and docsets.

Trusting the project starts what was held back in the open window: its
language servers start on the open files, and Git runs.

## The list

Settings → Trusted Projects lists the trusted folders, with a button to
take each off; a project in it opens restricted from then on, and an open
window becomes restricted at once. The list is `trusted.toml` in the
config folder ([where files are kept](settings.md#where-files-are-kept)):

```toml
folders = ["/home/me/Projects", "/home/me/work/shop"]
```

Find Action → "Trust Project…" asks again for the open project.
