# Releasing

Releases are built by [`.github/workflows/release.yml`](../.github/workflows/release.yml)
and published on the [Releases page](https://github.com/Vallic/Devixar/releases).
Work goes into `develop`; `develop` goes into `main` when it's time to release.

`develop` is the default branch, so a new pull request goes there unless
another base is picked. `main` is protected (Settings → Rules → Rulesets →
"Protect main"): it changes only through a pull request, merged with
**Create a merge commit**, the only method it allows, and it can't be
force-pushed or deleted. No approval is required, so a maintainer can merge
their own pull request.

| Branch | Each push builds | Version |
| --- | --- | --- |
| `main` | a **draft** release `vX.Y.Z`, with the `## [X.Y.Z]` section of `CHANGELOG.md` as its notes | the one in `Cargo.toml` |
| `develop` | the `dev` **pre-release**, replaced each time | `X.Y.Z-dev.<run number>`: the one in `Cargo.toml`, or the patch version after it once that one is published |

Actions → Release → Run workflow does the same for either branch. A push to
`main` whose version is published already builds nothing.

Each run also runs [CI](../.github/workflows/ci.yml): the signing key check,
the version and changelog check, clippy and the tests on Linux, macOS and
Windows, alongside the builds. The last job, which signs and publishes, waits
for it: a release or dev build whose tests fail is never published, and the
previous dev build stays. Pull requests run CI on its own.

## What a release contains

| Asset | For |
| --- | --- |
| `devixar_X.Y.Z_amd64.deb`, `devixar_X.Y.Z_arm64.deb` | Debian, Ubuntu |
| `devixar-X.Y.Z-1.x86_64.rpm`, `devixar-X.Y.Z-1.aarch64.rpm` | Fedora, openSUSE and other RPM distributions |
| `Devixar-X.Y.Z-x86_64.AppImage`, `Devixar-X.Y.Z-aarch64.AppImage` | any Linux |
| `Devixar-X.Y.Z-x86_64.AppImage.zsync`, `Devixar-X.Y.Z-aarch64.AppImage.zsync` | AppImage managers, for updates |
| `Devixar-X.Y.Z-macos-universal.dmg` | macOS 12 or later, Apple silicon and Intel |
| `Devixar-X.Y.Z-macos-universal.app.tar.gz` | the macOS app, for the updater |
| `Devixar-X.Y.Z-windows-x86_64.msi` | Windows: installs for the current user, no administrator rights needed |
| `Devixar-X.Y.Z-windows-x86_64.zip` | Windows, portable: `devixar.exe` and the license |

Each of them also has a minisign signature, `<asset>.minisig`, and a release
has `latest.json`: the version, the notes and, per package type, the download
and its signature. Installed apps read
`https://github.com/Vallic/Devixar/releases/latest/download/latest.json`,
which GitHub serves from the latest **published** release only, so nothing
reaches users until you publish the draft. The app installs a download only
if its signature matches the public key it was built with,
`packaging/minisign.pub` ([Updates](updates.md)).

The asset names and `latest.json`'s platform keys (`linux-x86_64-appimage`,
`linux-aarch64-deb`, `macos-universal-app`, `windows-x86_64-msi`, …) are what
`src/update.rs` looks for: change them together.

Dev builds have no `latest.json`: they are never offered as updates, and are
installed by hand. Their deb and rpm versions are `X.Y.Z~dev.N`, which sort
before `X.Y.Z`, so the release replaces them.

## Cutting a release

As you work, write each change's note under `## [Unreleased]` at the top of
`CHANGELOG.md` (add the heading when it isn't there). The notes become the
release's description, and what the app shows with the update.

When it's time, on `develop`:

1. Run `packaging/release.py patch`, or `minor`, `major`, or a version such
   as `0.2.0` (numbers only: the Windows installer takes nothing else). It
   does the bookkeeping and commits nothing:
   - sets the version in `Cargo.toml` and `Cargo.lock`;
   - makes `## [Unreleased]` the section `## [X.Y.Z] - <today>`;
   - writes, from the changelog's headings, the links at its end and the
     release list in `packaging/linux/dev.devixar.Devixar.metainfo.xml`
     (software centers show it).
2. Commit, open a pull request from `develop` into `main`, and merge it once
   CI passes. Merge with **Create a merge commit**: `develop` lives on, and
   squashing or rebasing would leave `main` with commits `develop` doesn't
   have, so the next pull request would list everything again.

The push to `main` builds the draft release `vX.Y.Z` (about half an hour).
Then:

1. Open the draft, check the notes, and try the packages (at least one per
   system).
2. Publish it. That creates the tag `vX.Y.Z`; installed apps find the update
   at their next check (at start and twice a day), or at once with Check Now
   in Settings → About.

Pushing to `main` again before publishing builds the draft again.

Nothing needs changing after a release. `Cargo.toml` keeps the released
version until the next release is prepared, and dev builds in between count
as the patch version after it (`0.1.3-dev.N` once 0.1.2 is published), so
they sort after the release they follow, as packages and for the updater.

### The release script

| Command | What it does |
| --- | --- |
| `packaging/release.py` | Shows where things stand: the version, whether it is out, whether notes are waiting, and what to run. Changes nothing. |
| `packaging/release.py patch` (`minor`, `major`, `X.Y.Z`) | Prepares that release, as above. |
| `packaging/release.py X.Y.Z`, the version already prepared | Adds notes written since under `[Unreleased]` to its section, kind by kind, and sets today's date. For changes that land while the pull request is open. |
| `packaging/release.py --sync` | Writes the links and the release list again, after a heading or a date was changed by hand. |
| `packaging/release.py --check` | What CI runs; see below. |

The script asks git whether a version is out: its tag exists, here or on
`origin` (a tag is made when a draft is published). A released version's
section is never changed, and the next release isn't prepared while the
current one is still a draft: publish it first.

CI's **Version and changelog** job runs the script's tests and
`--check`: `Cargo.lock` has `Cargo.toml`'s version, the releases in the
changelog are dated and newest first, and the links and the release list
are theirs. On a pull request into `main` it runs `--check --release` too,
which fails when the version in `Cargo.toml` has no notes, or notes are
still under `[Unreleased]` and would be in no release. The Plan job of the
release itself stops as well when `CHANGELOG.md` has no section for the
version.

## One-time setup

Repository secrets, in Settings → Secrets and variables → Actions (or with
`gh secret set`).

### Update signing key (minisign)

Make the key pair yourself, on your own machine, and keep the secret key out
of the repository:

```sh
rm packaging/minisign.pub          # the placeholder
minisign -G -p packaging/minisign.pub -s ~/.minisign/devixar.key
git add packaging/minisign.pub && git commit -m "Update signing key"

gh secret set MINISIGN_SECRET_KEY < ~/.minisign/devixar.key
gh secret set MINISIGN_PASSWORD    # asks for the password you gave minisign
```

`packaging/minisign.pub` is compiled into the app; `MINISIGN_SECRET_KEY` is the
whole secret key file. [`packaging/check-update-key.sh`](../packaging/check-update-key.sh)
guards both:

- CI fails while `packaging/minisign.pub` is the placeholder or not a minisign
  public key, so a build with it can't be merged unnoticed.
- The release's Plan job checks the same, and signs a test file with
  `MINISIGN_SECRET_KEY` and `MINISIGN_PASSWORD` and verifies it with
  `packaging/minisign.pub`: a wrong secret, password or public key fails
  within a minute instead of after the builds. A release (`main`) also fails
  without `MINISIGN_SECRET_KEY`.
- The Sign job checks every asset's signature against `packaging/minisign.pub`
  again before publishing.

A dev build without `MINISIGN_SECRET_KEY` is published without `.minisig`
files (the workflow warns); dev builds are never offered as updates anyway.

Run the script yourself to see the key id the app is built with:
`packaging/check-update-key.sh`.

Back the key and its password up (password manager, offline copy). If it is
lost, installed apps can't verify anything signed with a new key: their users
have to install the next release by hand. Anyone with the key who can also
publish releases can ship code to every user, so keep it secret.

### macOS signing and notarization

A release's macOS app and disk image are signed with Vallic d.o.o.'s
Developer ID and notarized by Apple, so they open without a warning. The Plan
job fails a release (`main`) that lacks what that needs. Dev builds are signed
with whatever is set and only warn; with nothing set they are signed ad hoc:
they run, but Gatekeeper blocks the first launch of a downloaded copy until
the user clicks Open Anyway in System Settings → Privacy & Security (or runs
`xattr -dr com.apple.quarantine /Applications/Devixar.app`).

| Name | Kind | Value |
| --- | --- | --- |
| `APPLE_CERTIFICATE` | secret | the Developer ID Application certificate with its private key: a `.p12`, base64 |
| `APPLE_CERTIFICATE_PASSWORD` | secret | the `.p12`'s password |
| `APPLE_SIGNING_IDENTITY` | variable | the certificate's name: `Developer ID Application: Vallic d.o.o. (TEAMID)` |
| `APPLE_API_KEY` | variable | an App Store Connect API key's id, for notarizing |
| `APPLE_API_ISSUER` | variable | the API keys' issuer id |
| `APPLE_API_KEY_P8` | secret | the key's `.p8` file, as text |

The same certificate and API key can sign several apps: MorphGate's release
workflow uses these same names.

Instead of the API key, an Apple Account can notarize: `APPLE_ID` (secret),
`APPLE_PASSWORD` (secret: an app-specific password from account.apple.com →
Sign-In and Security) and `APPLE_TEAM_ID` (variable). The API key comes first
when both are set.

With the files at hand (`~/.apple` below):

```sh
cd ~/.apple
base64 -w0 developer-id.p12 | gh secret set APPLE_CERTIFICATE -R Vallic/Devixar   # macOS: base64 -i
tr -d '\n' < developer-id.p12.password | gh secret set APPLE_CERTIFICATE_PASSWORD -R Vallic/Devixar
gh secret set APPLE_API_KEY_P8 -R Vallic/Devixar < AuthKey_KEYID.p8
gh variable set APPLE_SIGNING_IDENTITY -R Vallic/Devixar \
  --body "$(openssl x509 -in developer-id.pem -noout -subject -nameopt multiline | sed -n 's/^ *commonName *= //p')"
gh variable set APPLE_API_KEY -R Vallic/Devixar --body KEYID
gh variable set APPLE_API_ISSUER -R Vallic/Devixar --body ISSUER-ID
```

The next release or dev build shows whether it worked: the macOS job's log
has notarytool's "Accepted", and on a Mac
`spctl -a -vv -t install Devixar-*.dmg` says "Notarized Developer ID".

#### Making the certificate and the API key

Both need a membership of the Apple Developer Program (99 USD a year), and
only the account's Account Holder can make a Developer ID certificate. No Mac
is needed: the certificate request and the `.p12` are made with openssl.

```sh
mkdir -p ~/.apple && cd ~/.apple && umask 077

# 1. A private key and a certificate signing request (the email: your Apple Account's).
openssl genrsa -out developer-id.key 2048
openssl req -new -key developer-id.key -out developer-id.csr \
  -subj "/emailAddress=you@example.com/CN=Vallic d.o.o./C=HR"

# 2. On developer.apple.com → Certificates → +: "Developer ID Application",
#    profile type "G2 Sub-CA", upload developer-id.csr, download it as developer-id.cer.

# 3. The certificate, Apple's intermediate and the key in one .p12. 3DES and SHA-1: macOS's
#    `security import` doesn't read OpenSSL 3's default encryption.
curl -fsSLO https://www.apple.com/certificateauthority/DeveloperIDG2CA.cer
openssl x509 -inform DER -in developer-id.cer -out developer-id.pem
openssl x509 -inform DER -in DeveloperIDG2CA.cer -out developer-id-g2-ca.pem
openssl rand -base64 24 > developer-id.p12.password
openssl pkcs12 -export -inkey developer-id.key -in developer-id.pem \
  -certfile developer-id-g2-ca.pem -name "Developer ID Application" \
  -certpbe PBE-SHA1-3DES -keypbe PBE-SHA1-3DES -macalg sha1 \
  -passout file:developer-id.p12.password -out developer-id.p12
```

The API key: App Store Connect → Users and Access → Integrations → App Store
Connect API → Team Keys → +, with the Developer role. Its `.p8` downloads
once; the key id is in its name (`AuthKey_KEYID.p8`), the issuer id above the
list.

Keep `developer-id.key`, the `.p12`, its password and the `.p8` backed up and
out of the repository. The certificate's end date:
`openssl x509 -in developer-id.pem -noout -enddate`. Renew it before then
(steps 1 to 3, then `APPLE_CERTIFICATE` and its password again); copies
signed earlier keep working, as their signatures carry a secure timestamp.

### Windows

The MSI and the exe are not code-signed: SmartScreen warns on first run
("Windows protected your PC" → More info → Run anyway) until the downloads
build up a reputation or a signing certificate is added.

### Runners

Linux aarch64 builds on GitHub's `ubuntu-22.04-arm` runners, which are free
for public repositories only; in a private repository that job waits for a
runner that never comes.

## The website

[devixar.com](https://devixar.com) is built from this repository by
[`site/`](../site) and published on GitHub Pages by
[`pages.yml`](../.github/workflows/pages.yml):

- the landing page, with the features of [README.md](../README.md) and the
  downloads of the latest published release (GitHub's
  `releases/latest`: no drafts, no `dev`);
- every page of `docs/`, with a sidebar from [docs/README.md](README.md)
  and a search;
- the [changelog](../CHANGELOG.md).

A push to `main` that changes any of them deploys the site, and publishing
a release redeploys it, so the download buttons always lead to the newest
version. Pushes to `develop` and pull requests only build it; the build
fails on a link to a page or `#section` that doesn't exist.

To see it locally:

```sh
gh api repos/Vallic/Devixar/releases/latest > /tmp/release.json   # optional
cargo run --manifest-path site/Cargo.toml -- --release /tmp/release.json --out _site
xdg-open _site/index.html
```

Links between pages are relative, so the files work from disk. The layout
is in `site/templates/`, the styles and script in `site/static/`; the
logos of the products that use Devixar are in `site/static/logos/`.

One-time setup: Settings → Pages → Source: **GitHub Actions**, and the
custom domain `devixar.com`, whose DNS points at GitHub Pages.

## Building packages locally

Each package needs a release build first; the release workflow is the
reference for every step below. Paths are from the repository root, and the
version is the one in `Cargo.toml`.

### Linux

With the development packages from
[Getting started](getting-started.md#build-from-source):

```sh
cargo build --release --locked
strip target/release/devixar
cargo install --locked cargo-deb cargo-generate-rpm

cargo deb --no-build -o target/devixar_0.1.0_amd64.deb
cargo generate-rpm -o target/devixar-0.1.0-1.x86_64.rpm
```

Their contents are listed in `[package.metadata.deb]` and
`[package.metadata.generate-rpm]` in `Cargo.toml`.

AppImage, with [appimagetool](https://github.com/AppImage/appimagetool/releases)
(`appimagetool-x86_64.AppImage` or `-aarch64`):

```sh
appdir=target/Devixar.AppDir
rm -rf "$appdir"
install -Dm755 target/release/devixar "$appdir/usr/bin/devixar"
install -Dm644 packaging/linux/devixar.desktop "$appdir/usr/share/applications/devixar.desktop"
install -Dm644 assets/devixar.svg "$appdir/usr/share/icons/hicolor/scalable/apps/devixar.svg"
cp packaging/linux/devixar.desktop "$appdir/devixar.desktop"
cp assets/icons/devixar-256.png "$appdir/devixar.png"
ln -s devixar.png "$appdir/.DirIcon"
ln -s usr/bin/devixar "$appdir/AppRun"
ARCH=x86_64 ./appimagetool-x86_64.AppImage --no-appstream "$appdir" target/Devixar-0.1.0-x86_64.AppImage
```

A release build also embeds update information with `-u`, such as
`gh-releases-zsync|Vallic|Devixar|latest|Devixar-*-x86_64.AppImage.zsync`
(`dev` instead of `latest` for dev builds). AppImage managers read it to find
newer builds. With it, appimagetool also writes the AppImage's `.zsync` file,
into the current directory, or into `$OWD` when that is set.

### macOS

```sh
rustup target add aarch64-apple-darwin x86_64-apple-darwin
export MACOSX_DEPLOYMENT_TARGET=12.0
cargo build --release --locked --target aarch64-apple-darwin
cargo build --release --locked --target x86_64-apple-darwin

app=target/Devixar.app
rm -rf "$app" && mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
lipo -create -output "$app/Contents/MacOS/devixar" \
  target/aarch64-apple-darwin/release/devixar target/x86_64-apple-darwin/release/devixar
sed "s/@VERSION@/0.1.0/g" packaging/macos/Info.plist > "$app/Contents/Info.plist"
cp assets/icons/devixar.icns "$app/Contents/Resources/"
cp LICENSE "$app/Contents/Resources/"
codesign --force --sign - "$app"    # or --options runtime --timestamp --sign "Developer ID Application: …"

hdiutil create -volname Devixar -srcfolder "$app" -ov -format UDZO target/Devixar-0.1.0-macos-universal.dmg
```

### Windows

With the [.NET SDK](https://dotnet.microsoft.com/download) (6 or later) for
the WiX Toolset, in Git Bash:

```sh
cargo build --release --locked
dotnet tool install --global wix --version 5.0.2
export PATH="$HOME/.dotnet/tools:$PATH"
wix build packaging/windows/devixar.wxs -arch x64 -d Version=0.1.0 \
  -d "ExePath=$(cygpath -w "$PWD/target/release/devixar.exe")" \
  -d "IconPath=$(cygpath -w "$PWD/assets/icons/devixar.ico")" \
  -d "LicensePath=$(cygpath -w "$PWD/LICENSE")" \
  -o target/msi/Devixar-0.1.0-windows-x86_64.msi
```

The portable zip is `devixar.exe` and `LICENSE` (as `LICENSE.txt`) at the top
level.

The exe's icon comes from `assets/icons/devixar.ico` (`build.rs`). The MSI's
`UpgradeCode` in `packaging/windows/devixar.wxs` must never change: it is how
a new version replaces the installed one.

### Icons

`assets/icons/` is made from `assets/devixar.svg`: PNGs at 16 to 1024 pixels,
`devixar.ico` (16 to 256) and `devixar.icns`. After changing the SVG, render it
again, e.g. with ImageMagick and Pillow:

```sh
for s in 16 24 32 48 64 128 256 512 1024; do
  magick -background none -density $((s * 96 / 128)) assets/devixar.svg PNG32:/tmp/devixar-$s.png
done
python3 - <<'EOF'
from PIL import Image
load = lambda s: Image.open(f"/tmp/devixar-{s}.png").convert("RGBA")
for s in (16, 32, 48, 64, 128, 256, 512, 1024):
    load(s).save(f"assets/icons/devixar-{s}.png", optimize=True)
ico = (16, 24, 32, 48, 64, 128, 256)
load(256).save("assets/icons/devixar.ico", sizes=[(s, s) for s in ico], append_images=[load(s) for s in ico if s != 256])
load(1024).save("assets/icons/devixar.icns", append_images=[load(s) for s in (16, 32, 64, 128, 256, 512)])
EOF
```

### Signing and trying an update

```sh
minisign -S -s ~/.minisign/devixar.key -m target/Devixar-0.1.0-x86_64.AppImage
```

To try the updater without publishing anything, serve a `latest.json` (same
format as a release's, with a version above the running one and signatures
from the key the build carries) and point the app at it:
`DEVIXAR_UPDATE_URL=http://127.0.0.1:8000/latest.json devixar`.
