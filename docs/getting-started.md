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

`devixar --uninstall-desktop` removes the launcher entry again.
`devixar --version` prints the version.

## Opening projects

```sh
devixar [FOLDER | FILE | FILE:LINE[:COLUMN]]
```

A folder opens as a project; a file opens in the editor, at a line and
column when given as compilers, tests and coding agents print them
(`src/main.rs:12:5`). Without an argument
Devixar shows the start screen with your projects
(`reopen_last_project = true` in [settings](settings.md) opens the last one
instead).

## The start screen

The start screen lists your projects, grouped by language or by folder
(`project_grouping = "language"` or `"location"` in
[settings](settings.md)). Projects can have names of your own: Rename… in a
project's menu.

Each project's session (open files, expanded folders) is restored when you
open it again.

## Next

- [The editor](editor.md): the window, search, Markdown preview, terminal.
- [Keymap](keymap.md): the shortcuts.
- [Languages](languages.md): install the language servers you need.
- [Importing settings](import.md) from JetBrains IDEs or VS Code.
