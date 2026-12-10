//! Updates from GitHub Releases.
//!
//! Each release carries `latest.json` (version, notes, one signed download per
//! package type). Devixar reads it at startup and twice a day when
//! `check_for_updates` is on, or when you press Check Now in Settings → About.
//! A download is installed only when its minisign signature matches the key
//! built into this binary (`packaging/minisign.pub`).
//!
//! How it installs depends on how Devixar was installed:
//! - AppImage: the file is replaced; restart to use it.
//! - .deb / .rpm: the package is installed with `pkexec` (apt, dnf, zypper or rpm).
//! - macOS app: the bundle is replaced; restart to use it.
//! - Windows installer: the new installer runs and Devixar closes.
//! - zip or built from source: the release page opens.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{Context as _, Result, anyhow, bail};
use gpui_kit::*;
use serde::Deserialize;

use crate::settings::Settings;

pub const REPOSITORY: &str = "https://github.com/Vallic/Devixar";
const MANIFEST_URL: &str = "https://github.com/Vallic/Devixar/releases/latest/download/latest.json";
const PUBLIC_KEY: &str = include_str!("../packaging/minisign.pub");
const INTERVAL: Duration = Duration::from_secs(12 * 60 * 60);
const FIRST_CHECK: Duration = Duration::from_secs(20);

/// How this copy of Devixar was installed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Package {
    AppImage,
    Deb,
    Rpm,
    MacApp,
    WindowsInstaller,
    WindowsZip,
    Source,
}

impl Package {
    pub fn label(self) -> &'static str {
        match self {
            Package::AppImage => "AppImage",
            Package::Deb => "Debian package",
            Package::Rpm => "RPM package",
            Package::MacApp => "macOS app",
            Package::WindowsInstaller => "Windows installer",
            Package::WindowsZip => "Windows zip",
            Package::Source => "Built from source",
        }
    }

    /// The `platforms` key in latest.json; None when updates come from the
    /// release page instead.
    fn platform_key(self) -> Option<String> {
        let arch = std::env::consts::ARCH;
        match self {
            Package::AppImage => Some(format!("linux-{arch}-appimage")),
            Package::Deb => Some(format!("linux-{arch}-deb")),
            Package::Rpm => Some(format!("linux-{arch}-rpm")),
            Package::MacApp => Some("macos-universal-app".into()),
            Package::WindowsInstaller => Some(format!("windows-{arch}-msi")),
            Package::WindowsZip | Package::Source => None,
        }
    }
}

/// Whether installing an update quits Devixar (the Windows installer
/// replaces it while it is closed).
pub fn install_quits() -> bool {
    matches!(package(), Package::WindowsInstaller)
}

pub fn package() -> Package {
    // Found once: it cannot change while the app runs, the About page asks on
    // every frame it draws, and finding out may mean running `rpm`.
    static PACKAGE: std::sync::OnceLock<Package> = std::sync::OnceLock::new();
    *PACKAGE.get_or_init(|| {
        let exe = std::env::current_exe().unwrap_or_default();
        detect_package(&exe, std::env::var_os("APPIMAGE").is_some())
    })
}

fn detect_package(exe: &Path, appimage: bool) -> Package {
    let text = exe.to_string_lossy().replace('\\', "/");
    if text.contains("/target/") || text.contains("/.cargo/bin/") {
        return Package::Source;
    }
    if cfg!(target_os = "linux") {
        if appimage {
            return Package::AppImage;
        }
        if text.starts_with("/usr/") {
            if Path::new("/var/lib/dpkg/info/devixar.list").exists() {
                return Package::Deb;
            }
            let rpm = std::process::Command::new("rpm")
                .args(["-q", "--quiet", "devixar"])
                .status();
            if rpm.is_ok_and(|s| s.success()) {
                return Package::Rpm;
            }
        }
        return Package::Source;
    }
    if cfg!(target_os = "macos") {
        return if text.contains(".app/Contents/MacOS/") {
            Package::MacApp
        } else {
            Package::Source
        };
    }
    if cfg!(windows) {
        return if text.to_lowercase().contains("/programs/devixar/") {
            Package::WindowsInstaller
        } else {
            Package::WindowsZip
        };
    }
    Package::Source
}

#[derive(Clone, Debug, Deserialize)]
struct Manifest {
    version: String,
    #[serde(default)]
    notes: String,
    #[serde(default)]
    platforms: HashMap<String, Asset>,
}

#[derive(Clone, Debug, Deserialize)]
pub struct Asset {
    pub url: String,
    pub signature: String,
}

#[derive(Clone, Debug)]
pub struct Release {
    pub version: String,
    pub notes: String,
    /// The download for this package type, when there is one.
    pub asset: Option<Asset>,
}

impl Release {
    pub fn page(&self) -> String {
        format!("{REPOSITORY}/releases/tag/v{}", self.version)
    }
}

#[derive(Clone, Debug, Default)]
pub enum Status {
    #[default]
    Idle,
    Checking,
    UpToDate,
    Available(Release),
    Installing(Release),
    /// Installed; takes effect after a restart.
    Ready(Release),
    Failed(String),
}

#[derive(Default)]
pub struct Updater {
    pub status: Status,
    task: Option<Task<()>>,
}

impl Global for Updater {}

impl Updater {
    pub fn status(cx: &App) -> Status {
        cx.try_global::<Updater>()
            .map(|u| u.status.clone())
            .unwrap_or_default()
    }
}

/// Starts the periodic check.
pub fn init(cx: &mut App) {
    cx.set_global(Updater::default());
    cx.spawn(async move |cx| {
        cx.background_executor().timer(FIRST_CHECK).await;
        loop {
            let enabled = cx.update(|cx| Settings::global(cx).check_for_updates);
            if enabled {
                cx.update(|cx| check(false, cx));
            }
            cx.background_executor().timer(INTERVAL).await;
        }
    })
    .detach();
}

fn set_status(status: Status, cx: &mut App) {
    cx.global_mut::<Updater>().status = status;
    cx.refresh_windows();
}

/// Reads latest.json. `manual`: from Check Now, so problems are shown.
pub fn check(manual: bool, cx: &mut App) {
    if matches!(
        Updater::status(cx),
        Status::Checking | Status::Installing(_) | Status::Ready(_)
    ) {
        return;
    }
    if manual {
        set_status(Status::Checking, cx);
    }
    let task = cx.spawn(async move |cx| {
        let result = cx.background_spawn(async move { fetch_release() }).await;
        cx.update(|cx| {
            let status = match result {
                Ok(Some(release)) => {
                    notify(
                        format!(
                            "Devixar {} is available: Settings → About.",
                            release.version
                        ),
                        cx,
                    );
                    Status::Available(release)
                }
                Ok(None) => Status::UpToDate,
                Err(err) if manual => Status::Failed(format!("{err:#}")),
                Err(err) => {
                    log::info!("update check: {err:#}");
                    Status::Idle
                }
            };
            set_status(status, cx);
        });
    });
    cx.global_mut::<Updater>().task = Some(task);
}

fn fetch_release() -> Result<Option<Release>> {
    // Development aid: DEVIXAR_UPDATE_URL points the check at another latest.json.
    let url = std::env::var("DEVIXAR_UPDATE_URL").unwrap_or_else(|_| MANIFEST_URL.to_string());
    let bytes = crate::docs::get(&url, 1024 * 1024)?;
    let manifest: Manifest = serde_json::from_slice(&bytes).context("latest.json")?;
    if !is_newer(&manifest.version, crate::VERSION) {
        return Ok(None);
    }
    let asset = package()
        .platform_key()
        .and_then(|key| manifest.platforms.get(&key).cloned());
    Ok(Some(Release {
        version: manifest.version.trim_start_matches('v').to_string(),
        notes: manifest.notes,
        asset,
    }))
}

/// Whether version `a` is newer than `b` ("1.10.0" > "1.9.2"; a pre-release
/// suffix counts as older than the release).
pub fn is_newer(a: &str, b: &str) -> bool {
    fn parse(v: &str) -> (Vec<u64>, bool) {
        let v = v.trim().trim_start_matches('v');
        let (core, pre) = match v.split_once('-') {
            Some((core, _)) => (core, true),
            None => (v, false),
        };
        (
            core.split('.').map(|p| p.parse().unwrap_or(0)).collect(),
            pre,
        )
    }
    let ((mut a, a_pre), (mut b, b_pre)) = (parse(a), parse(b));
    let len = a.len().max(b.len());
    a.resize(len, 0);
    b.resize(len, 0);
    match a.cmp(&b) {
        std::cmp::Ordering::Equal => b_pre && !a_pre,
        order => order == std::cmp::Ordering::Greater,
    }
}

/// Whether this build can verify downloads (a release build with the key).
pub fn can_verify() -> bool {
    minisign_verify::PublicKey::decode(PUBLIC_KEY).is_ok()
}

fn verify(bytes: &[u8], signature: &str) -> Result<()> {
    verify_with(PUBLIC_KEY, bytes, signature)
}

fn verify_with(public_key: &str, bytes: &[u8], signature: &str) -> Result<()> {
    let key = minisign_verify::PublicKey::decode(public_key)
        .map_err(|_| anyhow!("this build has no update key"))?;
    let signature =
        minisign_verify::Signature::decode(signature).map_err(|e| anyhow!("bad signature: {e}"))?;
    key.verify(bytes, &signature, false)
        .map_err(|_| anyhow!("the download's signature does not match"))
}

/// Downloads, verifies and installs the available release, or opens its
/// page when this package type has no download.
pub fn install(cx: &mut App) {
    let Status::Available(release) = Updater::status(cx) else {
        return;
    };
    let pkg = package();
    let Some(asset) = release.asset.clone().filter(|_| can_verify()) else {
        cx.open_url(&release.page());
        return;
    };
    set_status(Status::Installing(release.clone()), cx);
    let task = cx.spawn(async move |cx| {
        let done = release.clone();
        let result = cx
            .background_spawn(async move { download_and_install(pkg, &asset, &done.version) })
            .await;
        cx.update(|cx| match result {
            Ok(Installed::Restart) => set_status(Status::Ready(release), cx),
            Ok(Installed::Quit) => cx.quit(),
            Err(err) => set_status(Status::Failed(format!("{err:#}")), cx),
        });
    });
    cx.global_mut::<Updater>().task = Some(task);
}

enum Installed {
    /// In place; restart to use it.
    Restart,
    /// An installer took over; Devixar must close.
    Quit,
}

fn download_and_install(pkg: Package, asset: &Asset, version: &str) -> Result<Installed> {
    let bytes = crate::docs::get(&asset.url, 1024 * 1024 * 1024)?;
    verify(&bytes, &asset.signature)?;
    let name = asset
        .url
        .rsplit('/')
        .next()
        .filter(|n| !n.is_empty())
        .unwrap_or("devixar-update");
    match pkg {
        Package::AppImage => {
            let target =
                PathBuf::from(std::env::var_os("APPIMAGE").context("APPIMAGE is not set")?);
            let part = target.with_extension("update.part");
            std::fs::write(&part, &bytes).with_context(|| format!("{}", part.display()))?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt as _;
                std::fs::set_permissions(&part, std::fs::Permissions::from_mode(0o755))?;
            }
            std::fs::rename(&part, &target)
                .with_context(|| format!("replace {}", target.display()))?;
            Ok(Installed::Restart)
        }
        Package::Deb | Package::Rpm => {
            let file = save_download(name, &bytes)?;
            let file = file.to_string_lossy().to_string();
            let args: Vec<&str> = if pkg == Package::Deb {
                if crate::languages::which("apt-get").is_some() {
                    vec!["apt-get", "install", "-y", &file]
                } else {
                    vec!["dpkg", "-i", &file]
                }
            } else if crate::languages::which("dnf").is_some() {
                vec!["dnf", "install", "-y", &file]
            } else if crate::languages::which("zypper").is_some() {
                vec![
                    "zypper",
                    "--non-interactive",
                    "install",
                    "--allow-unsigned-rpm",
                    &file,
                ]
            } else {
                vec!["rpm", "-U", &file]
            };
            let status = std::process::Command::new("pkexec")
                .args(&args)
                .status()
                .context("pkexec")?;
            if !status.success() {
                bail!("{} did not finish ({status})", args[0]);
            }
            Ok(Installed::Restart)
        }
        Package::MacApp => {
            let exe = std::env::current_exe()?;
            let bundle = exe
                .ancestors()
                .find(|p| p.extension().is_some_and(|e| e == "app"))
                .context("not inside an .app bundle")?
                .to_path_buf();
            let parent = bundle.parent().context("bundle has no folder")?;
            let staging = parent.join(format!(".devixar-update-{version}"));
            let _ = std::fs::remove_dir_all(&staging);
            std::fs::create_dir_all(&staging)?;
            let archive = staging.join(name);
            std::fs::write(&archive, &bytes)?;
            let status = std::process::Command::new("tar")
                .arg("-xzf")
                .arg(&archive)
                .arg("-C")
                .arg(&staging)
                .status()?;
            if !status.success() {
                bail!("could not unpack the update");
            }
            let new = staging.join(bundle.file_name().context("bundle name")?);
            if !new.exists() {
                bail!("the update has no {}", new.display());
            }
            let old = parent.join(format!(".devixar-old-{version}.app"));
            std::fs::rename(&bundle, &old)?;
            if let Err(err) = std::fs::rename(&new, &bundle) {
                let _ = std::fs::rename(&old, &bundle);
                return Err(err.into());
            }
            let _ = std::fs::remove_dir_all(&old);
            let _ = std::fs::remove_dir_all(&staging);
            Ok(Installed::Restart)
        }
        Package::WindowsInstaller => {
            let file = save_download(name, &bytes)?;
            std::process::Command::new("msiexec")
                .arg("/i")
                .arg(&file)
                .arg("/passive")
                .spawn()
                .context("msiexec")?;
            Ok(Installed::Quit)
        }
        Package::WindowsZip | Package::Source => {
            bail!("no installer for this kind of installation")
        }
    }
}

fn save_download(name: &str, bytes: &[u8]) -> Result<PathBuf> {
    let dir = dirs::cache_dir()
        .unwrap_or_else(std::env::temp_dir)
        .join(crate::APP_NAME)
        .join("updates");
    std::fs::create_dir_all(&dir)?;
    let file = dir.join(name);
    std::fs::write(&file, bytes).with_context(|| format!("{}", file.display()))?;
    Ok(file)
}

/// Starts the installed (new) Devixar and quits this one.
pub fn restart(cx: &mut App) {
    let program = std::env::var_os("APPIMAGE")
        .map(PathBuf::from)
        .or_else(|| std::env::current_exe().ok());
    if let Some(program) = program {
        let mut command = if cfg!(target_os = "macos")
            && let Some(bundle) = program
                .ancestors()
                .find(|p| p.extension().is_some_and(|e| e == "app"))
        {
            let mut open = std::process::Command::new("open");
            open.arg("-n").arg(bundle);
            open
        } else {
            std::process::Command::new(program)
        };
        if let Err(err) = command.spawn() {
            log::warn!("restart: {err}");
            return;
        }
    }
    cx.quit();
}

fn notify(message: String, cx: &mut App) {
    if let Some(window) = cx.active_window().or_else(|| cx.windows().first().copied()) {
        let _ = window.update(cx, |_, window, cx| {
            use gpui_kit::component::WindowExt as _;
            window.push_notification(message, cx);
        });
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::{Manifest, Package, detect_package, is_newer, verify, verify_with};

    #[test]
    fn compares_versions() {
        assert!(is_newer("0.2.0", "0.1.9"));
        assert!(is_newer("v1.10.0", "1.9.2"));
        assert!(is_newer("1.0.0", "1.0.0-beta.1"));
        assert!(!is_newer("1.0.0-beta.2", "1.0.0"));
        assert!(!is_newer("0.1.0", "0.1.0"));
        assert!(!is_newer("0.1", "0.1.0"));
    }

    #[test]
    fn reads_the_manifest() {
        let text = r#"{"version":"0.2.0","pub_date":"2027-01-01T00:00:00Z","notes":"- New","platforms":{
            "linux-x86_64-appimage":{"url":"https://example.invalid/a.AppImage","signature":"untrusted comment: x\nRWQ..."}}}"#;
        let manifest: Manifest = serde_json::from_str(text).unwrap();
        assert_eq!(manifest.version, "0.2.0");
        assert!(manifest.platforms.contains_key("linux-x86_64-appimage"));
    }

    #[test]
    fn tells_package_types_apart() {
        assert_eq!(
            detect_package(
                Path::new("/home/u/src/devixar/target/release/devixar"),
                false
            ),
            Package::Source
        );
        assert_eq!(
            detect_package(Path::new("/home/u/.cargo/bin/devixar"), true),
            Package::Source
        );
        if cfg!(target_os = "linux") {
            assert_eq!(
                detect_package(Path::new("/tmp/.mount_Devixa/usr/bin/devixar"), true),
                Package::AppImage
            );
        }
    }

    #[test]
    fn verifies_signatures() {
        // A throwaway key pair made only for this test (`minisign -G -W`).
        const KEY: &str = "untrusted comment: minisign public key 35A0AF57DE5BC1A2\n\
                           RWSiwVveV6+gNXfcjhIGfBZKp/sD63xi0GTTkOFp7h71VWX0B7fL6ale\n";
        const SIGNATURE: &str = "untrusted comment: signature from minisign secret key\n\
            RUSiwVveV6+gNZ7HAoK+Ih2gxTO7iLJkAj47q4PErRsqf0KAUFYhQ2Lv3AZBxH06eYt5nx0HZNWLqJXcNVAm43/vHhiOR0zYPgY=\n\
            trusted comment: timestamp:1796601506\tfile:data.bin\thashed\n\
            AlHfjjX0RsGHQVudEQ/ncwhIF1OOdsRMUrYP08DHpakQqVj1bpIONjjmSBuoM2MorXu04CahzmvVV+dRgwKpDQ==\n";
        verify_with(KEY, b"devixar update test", SIGNATURE).unwrap();
        assert!(verify_with(KEY, b"devixar update test!", SIGNATURE).is_err());
        assert!(verify_with(KEY, b"devixar update test", "not a signature").is_err());
        // The release key, or the placeholder, does not accept the test key's signature.
        assert!(verify(b"devixar update test", SIGNATURE).is_err());
    }
}
