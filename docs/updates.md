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
| AppImage | The AppImage file is replaced; restart to use the new version. |
| `.deb` / `.rpm` | The new package is installed with `pkexec` (apt, dnf, zypper or rpm), which asks for your password. |
| macOS app | The app bundle is replaced; restart to use it. |
| Windows installer | The new installer runs and Devixar closes. |
| Windows zip | The release page opens; download it from there. |
| Built from source | The release page opens; update with `git pull` and `cargo build --release`. |

Settings → About shows which of these applies, the version, and the release
notes of a new version.
