# Git and local history

## Branches

The branch switcher sits next to Tasks in the title bar: local branches,
remote branches, a new branch, commit, pull, push and fetch. Beside the
branch's name, ↑ counts the commits not pushed yet and ↓ the ones to pull
(as of the last fetch).

## Commit, push and pull

| Action | Keys |
| --- | --- |
| Commit (opens the Git tool window at the message) | Ctrl+K |
| Push | Ctrl+Shift+K |
| Pull | Ctrl+T |

In the Git tool window, each changed file has a checkbox: ticked means
staged, so what is ticked is what gets committed. A group's own checkbox
stages or unstages the whole group. Write the message under the list and
press Ctrl+Enter or Commit. Amend replaces the last commit instead, and
starts from its message. Commit and Push pushes right after.

Push and pull run in a terminal tab named "Git: Push" or "Git: Pull", so
a password, a key's passphrase or a host-key question is asked there, and
Ctrl+C stops them. The first push of a new branch sets its upstream on
`origin`, or on the only remote when there is no `origin`. Fetch runs in
the background.

A repository without a remote has **Add Remote…** in the branch switcher
(and Find Action → "Git: Add Remote…" adds another one any time): a name,
`origin` to begin with, and the URL the hosting site gives for cloning,
`git@github.com:owner/repo.git` or `https://…`. Tick "Push … there now"
to push the current branch right away and track it.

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

## Changed lines

The editor's gutter marks the lines that differ from the last commit:
green for added lines, blue for changed ones, and a short grey mark where
lines were deleted. The marks follow your typing and update when the file
changes on disk or HEAD moves (a commit, a branch switch, a pull).

| Action | Keys |
| --- | --- |
| Next / previous change | Alt+F5 / Alt+Shift+F5, or Ctrl+Alt+Shift+Down / Up |
| Rollback Lines: the changes at the caret or in the selection go back to the committed text | Ctrl+Alt+Z |

Rollback Lines is one edit, so Ctrl+Z brings the lines back. It is also
in the editor's right-click menu ("Git: Rollback Lines").

Very large files and files in an encoding other than UTF-8 get no marks.

## Who changed this line

The status bar shows who last changed the line at the cursor and when,
with the commit summary; click it for the whole file's blame. It is off
with `line_blame = false`.

## The Git tool window

The Git tool window at the bottom (Alt+9) has the changed files and the
commit log, drawn as a branch graph.

- Tick a file to stage it, untick it to unstage it.
- Click a file to see its diff.
- Click a commit to see its message and changed files, and any of those
  files for its diff. Right-click it to copy its hash or open it on the
  repository's website.
- **Branch:** the log shows all branches, or the one picked here, local
  or remote.
- **Search:** the field next to it keeps the commits whose message or
  author has the text (in any case), or whose hash starts with it. The
  graph is left out while searching.

Diffs show side by side or unified. Right-click a file or folder for its
Git history or its diff.

Git is used through the `git` command. Version control has its own section
in the [Settings](settings.md) window.

## On GitHub, GitLab and Gitea

When the repository's remote is on GitHub, GitLab or Gitea (Forgejo and
Codeberg too), the branch switcher in the title bar has:

- **Open on GitHub**: the branch's page, or the repository's when the
  branch was not pushed.
- **Create Pull Request on GitHub** (a Merge Request on GitLab): of the
  current branch into the remote's default branch. The branch has to be
  pushed first.
- **Open File on GitHub** and **Copy GitHub Link to File**: the active
  file, with the selected lines (or the caret's line) marked.

The editor's right-click menu has the last two too ("Git: Open on GitHub",
"Git: Copy GitHub Link"), and Find Action all four. The remote is the
current branch's, else `origin`. A file link names the branch as it is
on the remote, or the commit when the branch was not pushed; the lines
are the ones in your copy, so a file changed since the last push may be
off by a few.

The kind of host is told by its name (github, gitlab, gitea, forgejo or
codeberg in it). For a server with another name, or an SSH alias from
`~/.ssh/config`, say what it is in settings.toml; after the kind, the web
address when the pages are on another host than the remote's:

```toml
[git_hosts]
"git.example.com" = "gitlab"
"github-work" = "github https://github.com"
```

## Local history

Devixar keeps a copy of each file as you save it, or as a tool changes it,
3 days by default. Saves after a pause in typing add at most one version
per file every 5 minutes. Right-click → Local History… to compare or restore a
version.

```toml
local_history_days = 3    # 0 turns local history off
```

## Merge conflicts

Files with conflicts are listed first in the Git tool window (Alt+9), and an
open one shows a bar above the editor: **Resolve Conflicts…** and **Mark
Resolved**. **Git: Resolve Conflicts…** (Ctrl+Alt+Shift+M, also in the
editor's right-click menu and Find Action) does the same for the open file,
or, when it has no conflicts, for the first conflicted file of the project.
In the project tree, right-click a file in conflict (red), or a folder with
one, → **Git → Resolve Conflicts…**.

The resolver shows the file side by side, as JetBrains does: the current
change on the left (your side, HEAD), the incoming one on the right
(theirs), and the result between them, scrolling together. Each conflict
has its own buttons:

- **»** puts the current lines in the result, **«** the incoming ones. Take
  both and they come in the order you took them.
- **×** leaves that side's lines out.
- The pen edits the conflict's result by hand (**Done** keeps it, **Cancel**
  or Escape drops it), and the arrow undoes the conflict's choices.

While a conflict is open, the result shows the text both sides changed:
from the markers when Git wrote them with it (`merge.conflictStyle` diff3
or zdiff3), else from the three versions Git keeps during the merge. The
changes Git merged by itself are already in all three columns.

**Unified** shows the file in one column instead, each conflict's two sides
one above the other with its own Accept buttons. Switching between the two
keeps the choices made.

The bar above works on the conflict in focus: the arrows (or a click on a
conflict) pick it, then Accept Current, Accept Incoming or Accept Both
decide it and move on to the next open conflict, and Undo takes a choice
back. **All Current** and **All Incoming** decide every conflict at once.
**Apply and Mark Resolved**, once every conflict is resolved, writes the
result into the file (one Ctrl+Z takes it back) and runs `git add` on it.
**Mark Resolved** (or the ✓ beside the file in the Git window) adds the file
as it is, after you edited it by hand. During a rebase, "current" is the
branch being rebased onto; the marker labels in the column names and on the
buttons say which is which.

## Comparing

Right-click in the editor → **Compare with Clipboard** shows the clipboard's
text against the file, or against the selection when there is one.
**Compare with File…** picks another file of the project (as Go to File
does) and shows it against the open one, unsaved changes included. Both are
in Find Action too, and open in the same read-only diff view as the rest.
