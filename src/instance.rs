//! One Devixar per user: starting it again while it runs hands the folders
//! and files to the running one, which opens them, and exits.
//!
//! The running Devixar listens on a Unix socket in its data folder (only
//! its user can connect), or on Windows on a loopback port written to a
//! file there with a random token the caller must send. A request is one
//! line of JSON; the answer is `ok`.

use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::{Deserialize, Serialize};

/// A folder or file to open; for a file, maybe a line and column (from 0).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Target {
    pub path: PathBuf,
    #[serde(default)]
    pub at: Option<(u32, u32)>,
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct Request {
    /// Windows only: proves the caller could read the data folder.
    #[serde(default)]
    token: String,
    /// Nothing to open: bring a window to the front.
    #[serde(default)]
    targets: Vec<Target>,
}

pub enum Claim {
    /// A running Devixar took the targets: this one exits.
    Forwarded,
    /// This is the one that runs: it listens for later starts.
    Primary(Server),
    /// Neither (no data folder, say): run without listening.
    Alone,
}

pub struct Server {
    #[cfg(unix)]
    listener: std::os::unix::net::UnixListener,
    #[cfg(windows)]
    listener: std::net::TcpListener,
    #[cfg(windows)]
    token: String,
}

/// Hands `targets` to a running Devixar, or makes this one the one that
/// runs.
pub fn claim(targets: &[Target]) -> Claim {
    claim_in(&crate::settings::data_dir(), targets)
}

/// The longest wait for a running Devixar's answer; it answers from a
/// thread of its own, so only one that hangs or crashed takes this long.
const ANSWER: Duration = Duration::from_secs(5);

fn send(stream: &mut (impl Read + Write), request: &Request) -> std::io::Result<()> {
    let mut line = serde_json::to_string(request)?;
    line.push('\n');
    stream.write_all(line.as_bytes())?;
    stream.flush()?;
    let mut answer = String::new();
    BufReader::new(stream).take(16).read_line(&mut answer)?;
    if answer.trim() == "ok" {
        Ok(())
    } else {
        Err(std::io::Error::other("no answer"))
    }
}

/// Reads one request from a connection, answers it, and hands its targets
/// on when the token matches.
fn answer(
    stream: &mut (impl Read + Write),
    token: &str,
    tx: &smol::channel::Sender<Vec<Target>>,
) -> std::io::Result<()> {
    let mut line = String::new();
    BufReader::new(&mut *stream)
        .take(1 << 20)
        .read_line(&mut line)?;
    let request: Request = serde_json::from_str(&line)?;
    if request.token != token {
        return Err(std::io::Error::other("wrong token"));
    }
    stream.write_all(b"ok\n")?;
    stream.flush()?;
    let _ = tx.try_send(request.targets);
    Ok(())
}

#[cfg(unix)]
fn claim_in(dir: &Path, targets: &[Target]) -> Claim {
    use std::os::unix::fs::PermissionsExt as _;
    use std::os::unix::net::{UnixListener, UnixStream};

    let path = dir.join("instance.sock");
    let bind = || -> std::io::Result<UnixListener> {
        let listener = UnixListener::bind(&path)?;
        // Only this user may connect.
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600))?;
        Ok(listener)
    };
    if let Err(err) = std::fs::create_dir_all(dir) {
        log::warn!("{}: {err}", dir.display());
        return Claim::Alone;
    }
    match bind() {
        Ok(listener) => return Claim::Primary(Server { listener }),
        Err(err) if err.kind() == std::io::ErrorKind::AddrInUse => {}
        Err(err) => {
            log::warn!("{}: {err}", path.display());
            return Claim::Alone;
        }
    }
    let request = Request {
        token: String::new(),
        targets: targets.to_vec(),
    };
    let forwarded = UnixStream::connect(&path).and_then(|mut stream| {
        stream.set_read_timeout(Some(ANSWER))?;
        stream.set_write_timeout(Some(ANSWER))?;
        send(&mut stream, &request)
    });
    if forwarded.is_ok() {
        return Claim::Forwarded;
    }
    // Nobody answers: the socket of a Devixar that crashed.
    let _ = std::fs::remove_file(&path);
    match bind() {
        Ok(listener) => Claim::Primary(Server { listener }),
        Err(err) => {
            log::warn!("{}: {err}", path.display());
            Claim::Alone
        }
    }
}

#[cfg(windows)]
fn claim_in(dir: &Path, targets: &[Target]) -> Claim {
    use std::net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream};

    #[derive(Serialize, Deserialize)]
    struct Address {
        port: u16,
        token: String,
    }

    let path = dir.join("instance.json");
    if let Some(address) = std::fs::read_to_string(&path)
        .ok()
        .and_then(|text| serde_json::from_str::<Address>(&text).ok())
    {
        let request = Request {
            token: address.token,
            targets: targets.to_vec(),
        };
        let at = SocketAddr::from((Ipv4Addr::LOCALHOST, address.port));
        let forwarded =
            TcpStream::connect_timeout(&at, Duration::from_secs(1)).and_then(|mut stream| {
                stream.set_read_timeout(Some(ANSWER))?;
                stream.set_write_timeout(Some(ANSWER))?;
                send(&mut stream, &request)
            });
        if forwarded.is_ok() {
            return Claim::Forwarded;
        }
    }
    let listener = match TcpListener::bind((Ipv4Addr::LOCALHOST, 0)) {
        Ok(listener) => listener,
        Err(err) => {
            log::warn!("could not listen for other starts: {err}");
            return Claim::Alone;
        }
    };
    let token = random_token();
    let address = Address {
        port: listener.local_addr().map(|a| a.port()).unwrap_or_default(),
        token: token.clone(),
    };
    let written = std::fs::create_dir_all(dir)
        .and_then(|()| std::fs::write(&path, serde_json::to_string(&address).unwrap_or_default()));
    match written {
        Ok(()) => Claim::Primary(Server { listener, token }),
        Err(err) => {
            log::warn!("{}: {err}", path.display());
            Claim::Alone
        }
    }
}

/// 128 bits from the keys the standard library seeds its hash maps with,
/// which come from the system's random source.
#[cfg(windows)]
fn random_token() -> String {
    use std::hash::{BuildHasher as _, Hasher as _};
    let part = || {
        let mut hasher = std::collections::hash_map::RandomState::new().build_hasher();
        hasher.write_u128(std::process::id() as u128);
        hasher.finish()
    };
    format!("{:016x}{:016x}", part(), part())
}

impl Server {
    /// Answers later starts from a thread of its own; their targets come
    /// out of `tx`.
    pub fn serve(self, tx: smol::channel::Sender<Vec<Target>>) {
        let spawned = std::thread::Builder::new()
            .name("devixar-instance".into())
            .spawn(move || {
                #[cfg(unix)]
                let token = String::new();
                #[cfg(windows)]
                let token = self.token.clone();
                for stream in self.listener.incoming() {
                    let Ok(mut stream) = stream else { continue };
                    let _ = stream.set_read_timeout(Some(ANSWER));
                    let _ = stream.set_write_timeout(Some(ANSWER));
                    if let Err(err) = answer(&mut stream, &token, &tx) {
                        log::warn!("a start of Devixar: {err}");
                    }
                }
            });
        if let Err(err) = spawned {
            log::warn!("could not listen for other starts: {err}");
        }
    }
}

/// The path in a `file://` URL, as macOS hands over files opened with
/// Devixar from Finder.
pub fn file_url_path(url: &str) -> Option<PathBuf> {
    let rest = url.strip_prefix("file://")?;
    // An empty host or "localhost"; the path starts at the next slash.
    let path = &rest[rest.find('/')?..];
    let bytes = path.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let hex = |b: u8| (b as char).to_digit(16);
        match bytes[i] {
            b'%' if i + 2 < bytes.len() => match (hex(bytes[i + 1]), hex(bytes[i + 2])) {
                (Some(hi), Some(lo)) => {
                    decoded.push((hi * 16 + lo) as u8);
                    i += 3;
                    continue;
                }
                _ => decoded.push(b'%'),
            },
            b => decoded.push(b),
        }
        i += 1;
    }
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStringExt as _;
        Some(PathBuf::from(std::ffi::OsString::from_vec(decoded)))
    }
    #[cfg(not(unix))]
    {
        Some(PathBuf::from(String::from_utf8(decoded).ok()?))
    }
}

#[cfg(test)]
mod tests {
    use super::{Claim, Target, claim_in, file_url_path};
    use std::path::PathBuf;

    fn dir(name: &str) -> PathBuf {
        std::env::temp_dir().join(format!("devixar-instance-{name}-{}", std::process::id()))
    }

    #[test]
    fn a_second_start_hands_its_targets_to_the_first() {
        let dir = dir("hand");
        let Claim::Primary(server) = claim_in(&dir, &[]) else {
            panic!("the first start should run");
        };
        let (tx, rx) = smol::channel::unbounded();
        server.serve(tx);

        let targets = vec![
            Target {
                path: PathBuf::from("/work/shop"),
                at: None,
            },
            Target {
                path: PathBuf::from("/work/shop/src/main.rs"),
                at: Some((11, 4)),
            },
        ];
        assert!(matches!(claim_in(&dir, &targets), Claim::Forwarded));
        assert_eq!(smol::block_on(rx.recv()).unwrap(), targets);
        // No targets: the running one just comes to the front.
        assert!(matches!(claim_in(&dir, &[]), Claim::Forwarded));
        assert!(smol::block_on(rx.recv()).unwrap().is_empty());
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_start_after_a_crash_runs_itself() {
        let dir = dir("crash");
        // What a Devixar that crashed leaves behind.
        let Claim::Primary(server) = claim_in(&dir, &[]) else {
            panic!("the first start should run");
        };
        drop(server);
        assert!(matches!(claim_in(&dir, &[]), Claim::Primary(_)));
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn reads_file_urls() {
        assert_eq!(
            file_url_path("file:///Users/ana/My%20Shop/src/main.rs"),
            Some(PathBuf::from("/Users/ana/My Shop/src/main.rs"))
        );
        assert_eq!(
            file_url_path("file://localhost/tmp/a%25b"),
            Some(PathBuf::from("/tmp/a%b"))
        );
        assert_eq!(
            file_url_path("file:///tmp/%E2%9C%93.md"),
            Some(PathBuf::from("/tmp/✓.md"))
        );
        assert_eq!(
            file_url_path("file:///tmp/50%"),
            Some(PathBuf::from("/tmp/50%"))
        );
        assert_eq!(file_url_path("https://devixar.com/"), None);
    }
}
