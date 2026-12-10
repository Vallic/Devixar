//! `devixar --install-server NAME`: downloads a language server that is
//! released as one executable into Devixar's own folder
//! ([`servers_dir`]), which the server lookup searches. The Install buttons
//! run it as a terminal task, so progress and errors show there.

use std::io::{Read as _, Write as _};
use std::path::PathBuf;

use anyhow::{Context as _, Result, anyhow, bail};

use crate::languages::{Languages, ServerDef, servers_dir};

/// Downloads the server `name`, as the built-in languages or an extension
/// define it, and returns where it was put.
pub fn run(name: &str) -> Result<PathBuf> {
    let mut languages = Languages::builtin();
    let disabled = crate::settings::Settings::load().disabled_extensions;
    languages.extend(crate::extensions::Extensions::load(&disabled).languages);
    let def: ServerDef = languages
        .all()
        .iter()
        .flat_map(|language| language.servers.iter())
        .find(|server| server.command == name)
        .cloned()
        .ok_or_else(|| anyhow!("no language server is named “{name}”"))?;
    let download = def.download.as_ref().ok_or_else(|| {
        let ways = def.install_ways();
        anyhow!(
            "{name} is not downloaded by Devixar{}",
            if ways.is_empty() {
                String::new()
            } else {
                format!("; install it with: {ways}")
            }
        )
    })?;
    let url = download.url_here().ok_or_else(|| {
        anyhow!(
            "{name} has no download for {}-{}",
            std::env::consts::OS,
            std::env::consts::ARCH
        )
    })?;

    let dir = servers_dir();
    std::fs::create_dir_all(&dir).with_context(|| format!("creating {}", dir.display()))?;
    let file_name = if cfg!(windows) {
        format!("{name}.exe")
    } else {
        name.to_string()
    };
    let target = dir.join(&file_name);
    let partial = dir.join(format!(".{file_name}.part"));

    println!("Downloading {url}");
    // ureq has no timeouts by default: a server that stops answering would
    // hang the download for good. These end only a stall, never a slow but
    // steady download.
    let mut response = ureq::get(&url)
        .config()
        .timeout_connect(Some(std::time::Duration::from_secs(15)))
        .timeout_recv_response(Some(std::time::Duration::from_secs(30)))
        .timeout_per_read(Some(std::time::Duration::from_secs(60)))
        .build()
        .header(
            "User-Agent",
            concat!(env!("CARGO_PKG_NAME"), "/", env!("CARGO_PKG_VERSION")),
        )
        .call()
        .with_context(|| format!("GET {url}"))?;
    let total: Option<u64> = response
        .headers()
        .get("content-length")
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.parse().ok());
    let mut reader = response.body_mut().as_reader();
    let mut out = std::fs::File::create(&partial)
        .with_context(|| format!("creating {}", partial.display()))?;
    let mut buf = vec![0u8; 64 * 1024];
    let (mut done, mut shown) = (0u64, 0u64);
    loop {
        let n = reader.read(&mut buf).context("downloading")?;
        if n == 0 {
            break;
        }
        out.write_all(&buf[..n]).context("writing the download")?;
        done += n as u64;
        // A progress line every 2 MB.
        if done - shown >= 2 << 20 {
            shown = done;
            match total {
                Some(total) => print!("\r{} of {} MB", done >> 20, total >> 20),
                None => print!("\r{} MB", done >> 20),
            }
            _ = std::io::stdout().flush();
        }
    }
    out.flush()?;
    drop(out);
    if shown > 0 {
        println!();
    }
    if done == 0 {
        _ = std::fs::remove_file(&partial);
        bail!("the download was empty");
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        std::fs::set_permissions(&partial, std::fs::Permissions::from_mode(0o755))?;
    }
    std::fs::rename(&partial, &target)
        .with_context(|| format!("moving it to {}", target.display()))?;
    println!(
        "Installed {name} ({} MB) to {}",
        done >> 20,
        target.display()
    );
    Ok(target)
}
