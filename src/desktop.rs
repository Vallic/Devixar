//! `--install-desktop`: a launcher entry and icon for the current user, so
//! the app shows up in the desktop's app grid and its windows get the icon.
//! Nothing outside the user's own data folder is touched.

use std::path::{Path, PathBuf};

use anyhow::{Context as _, Result};

use crate::{APP_NAME, APP_TITLE};

const ICON: &str = include_str!("../assets/devixar.svg");

/// Source file types offered in "Open With", and `devixar://` links. Folders
/// are left out on purpose: the file manager should stay the default for
/// them.
const MIME_TYPES: &str = "text/plain;text/x-rust;text/x-go;text/x-python;text/x-csrc;text/x-chdr;text/x-c++src;\
text/x-c++hdr;text/x-shellscript;application/x-shellscript;application/x-php;text/javascript;application/javascript;\
application/x-typescript;application/json;text/css;text/html;application/sql;text/x-sql;text/markdown;\
application/toml;application/x-yaml;text/x-makefile;x-scheme-handler/devixar;";

fn paths() -> Result<(PathBuf, PathBuf)> {
    let data = dirs::data_dir().context("no data folder (XDG_DATA_HOME or ~/.local/share)")?;
    Ok((
        data.join("applications")
            .join(format!("{APP_NAME}.desktop")),
        data.join("icons/hicolor/scalable/apps")
            .join(format!("{APP_NAME}.svg")),
    ))
}

/// A program path for `Exec=`, quoted as the desktop entry spec asks.
fn exec_quote(path: &Path) -> String {
    let s = path.to_string_lossy();
    if s.chars()
        .all(|c| c.is_ascii_alphanumeric() || "/._-+".contains(c))
    {
        return s.into_owned();
    }
    let mut quoted = String::from("\"");
    for c in s.chars() {
        match c {
            // Escaped for the quoting rules, then the backslash once more
            // for the string value itself.
            '"' | '`' | '$' => quoted.push_str(&format!("\\\\{c}")),
            '\\' => quoted.push_str("\\\\\\\\"),
            _ => quoted.push(c),
        }
    }
    quoted.push('"');
    quoted
}

fn entry(exe: &Path, icon: &Path) -> String {
    format!(
        "[Desktop Entry]\n\
         Type=Application\n\
         Name={APP_TITLE}\n\
         GenericName=Code Editor\n\
         Comment=Fast native code editor\n\
         Exec={exec} %U\n\
         Icon={icon}\n\
         Terminal=false\n\
         StartupNotify=true\n\
         StartupWMClass={APP_NAME}\n\
         Categories=Development;IDE;TextEditor;\n\
         Keywords=editor;code;ide;programming;\n\
         MimeType={MIME_TYPES}\n",
        exec = exec_quote(exe),
        icon = icon.display(),
    )
}

pub fn install() -> Result<()> {
    // Run from an AppImage, the program is inside its mount, which goes when
    // it closes: the entry starts the AppImage file instead.
    let exe = match std::env::var_os("APPIMAGE") {
        Some(appimage) => dunce::canonicalize(PathBuf::from(appimage))?,
        None => dunce::canonicalize(&std::env::current_exe()?)?,
    };
    let (desktop, icon) = paths()?;
    for path in [&desktop, &icon] {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
        }
    }
    std::fs::write(&icon, ICON).with_context(|| format!("writing {}", icon.display()))?;
    std::fs::write(&desktop, entry(&exe, &icon))
        .with_context(|| format!("writing {}", desktop.display()))?;
    refresh(&desktop);
    println!("Added {APP_TITLE} to the app launcher:");
    println!("  {}", desktop.display());
    println!("  {}", icon.display());
    println!(
        "It starts {}; run this again if you move the program.",
        exe.display()
    );
    Ok(())
}

pub fn uninstall() -> Result<()> {
    let (desktop, icon) = paths()?;
    for path in [&desktop, &icon] {
        match std::fs::remove_file(path) {
            Ok(()) => println!("Removed {}", path.display()),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
            Err(err) => return Err(err).with_context(|| format!("removing {}", path.display())),
        }
    }
    refresh(&desktop);
    Ok(())
}

/// Updates the "Open With" cache when the tool is there; desktops also
/// notice the change on their own.
fn refresh(desktop: &Path) {
    if let Some(dir) = desktop.parent() {
        let _ = std::process::Command::new("update-desktop-database")
            .arg(dir)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status();
    }
}

#[cfg(test)]
mod tests {
    use super::{entry, exec_quote};
    use std::path::Path;

    #[test]
    fn quotes_exec_paths() {
        assert_eq!(
            exec_quote(Path::new("/home/u/.cargo/bin/devixar")),
            "/home/u/.cargo/bin/devixar"
        );
        assert_eq!(
            exec_quote(Path::new("/home/u/my apps/devixar")),
            "\"/home/u/my apps/devixar\""
        );
        assert_eq!(exec_quote(Path::new("/x/$a")), "\"/x/\\\\$a\"");
    }

    #[test]
    fn entry_has_required_keys() {
        let text = entry(Path::new("/opt/devixar"), Path::new("/i/devixar.svg"));
        assert!(text.starts_with("[Desktop Entry]\n"));
        for key in [
            "Type=Application\n",
            "Name=Devixar\n",
            "Exec=/opt/devixar %U\n",
            "x-scheme-handler/devixar;",
            "Icon=/i/devixar.svg\n",
        ] {
            assert!(text.contains(key), "{key}");
        }
        assert!(!text.contains("inode/directory"));
    }
}
