# Updates

Devixar looks for a new release at startup and twice a day, from
[GitHub Releases](https://github.com/Vallic/Devixar/releases). When there is
one, a notification says so, the status bar shows **Update to X.Y.Z**, and
Settings → About offers to install it. Turn the check off there, or with
`check_for_updates = false` in `settings.toml`; **Check Now** works either way.

Every download is signed. Devixar installs it only when its
[minisign](https://jedisct1.github.io/minisign/) signature matches the key
built into the app; anything else is refused.

How the update is installed depends on how Devixar was installed:

| Installed as | Update |
| --- | --- |
| AppImage | The AppImage file is replaced under the same name; restart to use the new version. |
| `.deb` / `.rpm` | The new package is installed with `pkexec` (apt, dnf, zypper or rpm), which asks for your password. |
| macOS app | The app bundle is replaced; restart to use it. |
| Windows installer | The new installer runs and Devixar closes. |
| Windows zip | The release page opens; download it from there. |
| Built from source | The release page opens; update with `git pull` and `cargo build --release`. |

Settings → About shows which of these applies, the version, and the release
notes of a new version.

An updated AppImage keeps its file name, so a name with a version in it, such
as `Devixar-0.1.0-x86_64.AppImage`, can show an older version than the one
inside; Settings → About shows the one you run. Devixar doesn't rename the
file: the app launcher entry, AppImage managers, docks and scripts start it by
its path. Give it a name without a version instead, as
[Getting started](getting-started.md#install-a-release) shows.

AppImage managers can update Devixar too. Each AppImage carries update
information that points to the latest release (dev builds: the `dev`
pre-release), with a `.zsync` file next to it for each download.
