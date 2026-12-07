# Git and local history

## Branches

The branch switcher sits next to Tasks in the title bar: local branches,
remote branches, a new branch, and fetch.

## In the project tree and the tabs

Changed files have the colors of the Git window: modified blue, new green,
untracked orange, conflicts red, ignored grey. A folder takes the color of
what changed inside it, and an editor tab the color of its file. Both themes have their own shades; a theme can set
them (see [Themes](themes.md)).

Right-click a file or folder → Git:

- **Show Diff** and **Show History**.
- **Annotate with Git Blame** (files): each line with the commit that last
  changed it, shaded by age. Click a line for its commit; Show Diff opens
  what that commit changed in the file.
- **Rollback…**: throws away the uncommitted changes, staged or not, of the
  file or everything in the folder, after a confirmation that lists them.
  For a folder or the project the list has a checkbox per file, all ticked:
  untick the ones to keep (All and None tick or untick the lot). New files
  that were added to Git are only unstaged, unless you tick "Also delete
  files added since the last commit". Untracked files are never touched.
  Find Action → "Git: Rollback Changes in Project…" opens it for
  everything.
- **Get from Branch…**: replaces the file or folder with its version on
  another branch or tag (`git checkout <branch> -- <path>`).

Before Rollback and Get from Branch change anything, the files are saved
in Local History, so both can be undone from there.

## Who changed this line

The status bar shows who last changed the line at the cursor and when,
with the commit summary; click it for the whole file's blame. It is off
with `line_blame = false`.

## The Git tool window

The Git tool window at the bottom (Alt+9) has the changed files and the
commit log, drawn as a branch graph.

- Click a file to see its diff.
- Click a commit to see its message and changed files, and any of those
  files for its diff.

Diffs show side by side or unified. Right-click a file or folder for its
Git history or its diff.

Git is used through the `git` command. Version control has its own section
in the [Settings](settings.md) window.

## Local history

Devixar keeps a copy of each file as you save it, or as a tool changes it,
3 days by default. Saves after a pause in typing add at most one version
per file every 5 minutes. Right-click → Local History… to compare or restore a
version.

```toml
local_history_days = 3    # 0 turns local history off
```
