# Getting started

## Install a release

Packages are published on the
[Releases page](https://github.com/Vallic/Devixar/releases):

| System | Package |
| --- | --- |
| Debian, Ubuntu | `.deb` |
| Fedora and other RPM-based distributions | `.rpm` |
| Any Linux | AppImage |
| macOS | a universal `.dmg` (Apple silicon and Intel) |
| Windows | an `.msi` installer, or a `.zip` |

The Linux packages are built for x86_64 and aarch64. The macOS and Windows
builds are new and less tested than the Linux ones.

The AppImage runs from wherever you keep it. Save it under a name without the
version: updates replace the file and keep its name, so the launcher entry,
AppImage managers and anything else that starts it keep finding it. Then add
it to the app launcher:

```sh
mkdir -p ~/Applications
mv ~/Downloads/Devixar-X.Y.Z-x86_64.AppImage ~/Applications/Devixar.AppImage
chmod +x ~/Applications/Devixar.AppImage
~/Applications/Devixar.AppImage --install-desktop
```

Devixar checks for new versions; see [Updates](updates.md).

## Build from source

A recent stable Rust (developed with 1.100). On Linux, the development
packages for the window system, fonts and Vulkan:

Fedora:

```sh
sudo dnf install libxkbcommon-x11-devel libxkbcommon-devel wayland-devel \
    libxcb-devel fontconfig-devel freetype-devel vulkan-loader
```

Debian/Ubuntu:

```sh
sudo apt install libxkbcommon-dev libxkbcommon-x11-dev libxcb1-dev \
    libwayland-dev libfontconfig-dev libfreetype-dev libvulkan1
```

Then:

```sh
git clone https://github.com/Vallic/Devixar.git
cd Devixar
cargo build --release
./target/release/devixar [FOLDER | FILE]
```

### Add it to the app launcher (Linux)

To install it and add it to your desktop's app launcher (GNOME, KDE and
others), for your user only:

```sh
cargo install --path .        # puts devixar in ~/.cargo/bin
devixar --install-desktop     # launcher entry and icon in ~/.local/share
```

The entry also makes Devixar the handler of [`devixar://` links](#links).
`devixar --uninstall-desktop` removes it again.
`devixar --version` prints the version.

## Opening projects

```sh
devixar [FOLDER | FILE | FILE:LINE[:COLUMN]]...
```

A folder opens as a project; a file opens in the editor, at a line and
column when given as compilers, tests and coding agents print them
(`src/main.rs:12:5`). Without an argument
Devixar shows the start screen with your projects
(`reopen_last_project = true` in [settings](settings.md) opens the projects
that were open when Devixar closed instead, each in its own window).

A project you haven't trusted yet opens in restricted mode first
([Trusted projects](trusted-projects.md)).

## Links

`devixar://` links open a file at a line, from an error page, a stack trace
or a web page, in the running Devixar (or a new one):

```text
devixar://open?file=/home/me/shop/src/Kernel.php&line=12&column=5
devixar://file/home/me/shop/src/Kernel.php:12:5
```

The first is the form JetBrains IDEs take, the second VS Code's; the line
and column count from 1 and can be left out. A link only opens a file or a
folder: a local, absolute path, never one on the network. Its project opens
in restricted mode until you trust it.

For PHP's error pages:

```ini
; php.ini, Xdebug's stack traces
xdebug.file_link_format = "devixar://open?file=%f&line=%l"
```

```yaml
# Symfony, config/packages/framework.yaml. Under DDEV or Docker the paths
# are the container's: map them to the project on this computer.
framework:
    ide: 'devixar://open?file=%%f&line=%%l&/var/www/html/>/home/me/shop/'
```

The packages register the link handler: the `.deb` and `.rpm` on Linux,
the app on macOS, and the installer (`.msi`) on Windows. An AppImage, or
Devixar built from source, does it with `devixar --install-desktop`; the
Windows zip doesn't.

## Windows

Each window shows one project. The project's menu (its name at the top
left) has New Project…, Open Folder… and Recent Projects; Devixar asks whether to open the
project in a new window or in this one, in place of its project. Tick
"Remember my choice" to stop asking, or set it in Settings → Appearance →
Open projects (`open_project_in` in [settings](settings.md)). A project that
is open in another window already comes to the front instead.

Devixar runs once: starting it again while it runs (`devixar FOLDER`, a
file opened with Devixar from the file manager or Finder, the app icon)
hands the folders and files to the running Devixar, which opens each in the
window that shows its project, else in a new window, and exits. A file
opens in the window whose project holds it.

Projects… in the same menu (in Find Action, "Projects… (New Window)") opens
a window with the start screen. Close Project closes the window when other windows are open; in the
last window it goes back to the start screen. Closing the last window quits
Devixar.

## The first start

The first time Devixar starts, it offers a short setup in place of the start
screen, in four steps; each can be passed over, and **Skip Setup** leaves
at once:

1. **Import** the projects, settings, code style and shortcuts of the
   JetBrains IDEs and VS Code found here ([more](import.md)).
2. **Look & Keymap:** light, dark or the desktop's mode, the editor's font
   size, and the JetBrains keymap alone or with VS Code's shortcuts.
3. **Languages:** pick the ones you use; each shows whether its language
   server is there, with **Install** where Devixar knows how, and
   **Download Docs** for its offline documentation. **Install All** does
   all of them one after another; on Linux and macOS, **Save Script**
   writes a [script](languages.md) that also installs the tools the
   servers need (Node, Go, pipx, …), to run in a terminal.
4. **AI:** the coding agents found, the Ollama models, and **Add AI
   Provider…** for [Devixar Agent](ai-agents.md#devixar-agent-your-own-models)
   with a model service such as Hetzner's Inference API.

All of it is in Settings later. **Set Up…** on the start screen, or Find
Action → Set Up Devixar…, shows it again.

## The start screen

The start screen lists your projects, grouped by language or by folder, or
as one list with the latest opened first (`project_grouping = "language"`,
`"location"` or `"recent"` in [settings](settings.md)). Projects can have names of your own: Rename… in a
project's menu.

**New Project…** (also in the project's menu and in Find Action) makes a
folder for a new project and opens it. Give it a name and the folder to put
it in: the folder of the project you opened last is filled in, and
**Browse…** picks another. **Start with** fills it using a language's own
tool, if it is installed: `cargo init` for Rust, `go mod init` for Go,
`npm init` for Node.js, `uv init` for Python or `composer init` for PHP.
**Create a Git repository** runs `git init` first. A name that is taken
already (unless the folder is empty) is refused. The new project is
[trusted](trusted-projects.md), since you made it. If the tool fails, the
project still opens, and a message says what went wrong.

**Import…** brings over the projects of JetBrains IDEs and VS Code: it lists
the folders on their lists that still exist, and you tick the ones you want.
See [Importing projects and settings](import.md).

Each project's session (open files, expanded folders) is restored when you
open it again.

## Next

- [The editor](editor.md): the window, search, Markdown preview, terminal.
- [Keymap](keymap.md): the shortcuts.
- [Languages](languages.md): install the language servers you need.
- [Importing projects and settings](import.md) from JetBrains IDEs or VS Code.
