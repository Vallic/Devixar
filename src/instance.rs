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
    /// Held while this Devixar runs; see [`Lock`].
    _lock: Option<std::fs::File>,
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

/// Which Devixar runs is told by a lock on `instance.lock` in the data
/// folder, held as long as it runs: a socket that does not answer yet may
/// belong to one still starting, and is not taken from it.
enum Lock {
    /// This one holds it: no other runs.
    Held(std::fs::File),
    /// Another Devixar holds it.
    Taken,
    /// The lock file cannot be used (a file system without locks).
    Unavailable,
}

fn lock(dir: &Path) -> Lock {
    let file = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(dir.join("instance.lock"));
    let Ok(file) = file else {
        return Lock::Unavailable;
    };
    match file.try_lock() {
        Ok(()) => Lock::Held(file),
        Err(std::fs::TryLockError::WouldBlock) => Lock::Taken,
        Err(std::fs::TryLockError::Error(_)) => Lock::Unavailable,
    }
}

fn claim_in(dir: &Path, targets: &[Target]) -> Claim {
    if let Err(err) = std::fs::create_dir_all(dir) {
        log::warn!("{}: {err}", dir.display());
        return Claim::Alone;
    }
    match lock(dir) {
        Lock::Held(lock) => listen(dir, Some(lock)),
        Lock::Taken => {
            // It may be starting still: it listens in a moment.
            let deadline = std::time::Instant::now() + ANSWER;
            loop {
                match forward(dir, targets) {
                    Ok(()) => return Claim::Forwarded,
                    Err(_) if std::time::Instant::now() < deadline => {
                        // Or it was quitting, or a process starting just
                        // then had the lock a moment: then this one runs.
                        if let Lock::Held(held) = lock(dir) {
                            return listen(dir, Some(held));
                        }
                        std::thread::sleep(Duration::from_millis(100));
                    }
                    Err(err) => {
                        log::warn!("the running Devixar does not answer: {err}");
                        return Claim::Alone;
                    }
                }
            }
        }
        Lock::Unavailable => {
            if forward(dir, targets).is_ok() {
                return Claim::Forwarded;
            }
            listen(dir, None)
        }
    }
}

/// Hands `targets` to the running Devixar.
#[cfg(unix)]
fn forward(dir: &Path, targets: &[Target]) -> std::io::Result<()> {
    let mut stream = std::os::unix::net::UnixStream::connect(dir.join("instance.sock"))?;
    stream.set_read_timeout(Some(ANSWER))?;
    stream.set_write_timeout(Some(ANSWER))?;
    let request = Request {
        token: String::new(),
        targets: targets.to_vec(),
    };
    send(&mut stream, &request)
}

/// Starts listening for later starts. A socket left there is one of a
/// Devixar that crashed: the lock says none runs.
#[cfg(unix)]
fn listen(dir: &Path, lock: Option<std::fs::File>) -> Claim {
    use std::os::unix::fs::PermissionsExt as _;
    use std::os::unix::net::UnixListener;

    let path = dir.join("instance.sock");
    let _ = std::fs::remove_file(&path);
    let bound = UnixListener::bind(&path).and_then(|listener| {
        // Only this user may connect.
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600))?;
        Ok(listener)
    });
    match bound {
        Ok(listener) => Claim::Primary(Server {
            listener,
            _lock: lock,
        }),
        Err(err) => {
            log::warn!("{}: {err}", path.display());
            Claim::Alone
        }
    }
}

#[cfg(windows)]
#[derive(Serialize, Deserialize)]
struct Address {
    port: u16,
    token: String,
}

#[cfg(windows)]
fn forward(dir: &Path, targets: &[Target]) -> std::io::Result<()> {
    use std::net::{Ipv4Addr, SocketAddr, TcpStream};

    let text = std::fs::read_to_string(dir.join("instance.json"))?;
    let address: Address = serde_json::from_str(&text)?;
    let request = Request {
        token: address.token,
        targets: targets.to_vec(),
    };
    let at = SocketAddr::from((Ipv4Addr::LOCALHOST, address.port));
    let mut stream = TcpStream::connect_timeout(&at, Duration::from_secs(1))?;
    stream.set_read_timeout(Some(ANSWER))?;
    stream.set_write_timeout(Some(ANSWER))?;
    send(&mut stream, &request)
}

#[cfg(windows)]
fn listen(dir: &Path, lock: Option<std::fs::File>) -> Claim {
    use std::net::{Ipv4Addr, TcpListener};

    let path = dir.join("instance.json");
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
    match std::fs::write(&path, serde_json::to_string(&address).unwrap_or_default()) {
        Ok(()) => Claim::Primary(Server {
            listener,
            token,
            _lock: lock,
        }),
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
                // All of it, its lock too, for as long as the thread runs
                // (a closure would take only the fields it uses).
                let server = self;
                #[cfg(unix)]
                let token = String::new();
                #[cfg(windows)]
                let token = server.token.clone();
                for stream in server.listener.incoming() {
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
/// Devixar from Finder, and Linux desktops may with `Exec=devixar %U`.
pub fn file_url_path(url: &str) -> Option<PathBuf> {
    let rest = url.strip_prefix("file://")?;
    // An empty host or "localhost"; the path starts at the next slash.
    decoded_path(&rest[rest.find('/')?..])
}

/// `%XX` escapes decoded; a `+` stays a plus, as in a path (`c++`).
fn decoded_path(text: &str) -> Option<PathBuf> {
    let bytes = text.as_bytes();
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
        let text = String::from_utf8(decoded).ok()?;
        // `/C:/Users/…` from a URL's path: the drive comes first.
        let text = match text.as_bytes() {
            [b'/', drive, b':', ..] if drive.is_ascii_alphabetic() => text[1..].to_string(),
            _ => text,
        };
        Some(PathBuf::from(text))
    }
}

/// The scheme of Devixar's links.
pub const LINK_SCHEME: &str = "devixar://";

/// What a `devixar://` link opens, from a web page, an error page or a
/// stack trace:
///
/// - `devixar://open?file=PATH&line=12&column=5`, as JetBrains IDEs take
///   (Xdebug's `file_link_format`, Symfony's `framework.ide`);
/// - `devixar://file/PATH:12:5`, as VS Code takes.
///
/// Lines and columns count from 1, and both may be left out. The path is a
/// local, absolute one: a link opens a file or a folder, and nothing else.
pub fn link_target(url: &str) -> Result<Target, String> {
    let rest = url
        .strip_prefix(LINK_SCHEME)
        .ok_or_else(|| format!("not a {LINK_SCHEME} link"))?;
    let (path, line, column) = if let Some(query) = rest
        .strip_prefix("open?")
        .or_else(|| rest.strip_prefix("open/?"))
    {
        let (mut file, mut line, mut column) = (None, None, None);
        for pair in query.split('&') {
            let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
            match key {
                "file" | "path" => file = decoded_path(value),
                "line" => line = value.parse::<u32>().ok(),
                "column" | "col" => column = value.parse::<u32>().ok(),
                _ => {}
            }
        }
        (file.ok_or("the link names no file")?, line, column)
    } else if let Some(rest) = rest.strip_prefix("file") {
        // The path after the host keeps its slash: `file/home/me/a.rs:12`.
        let (path, line, column) = split_numbers(rest);
        let path = decoded_path(path).ok_or("the link's path is not valid")?;
        (path, line, column)
    } else {
        return Err(format!(
            "{url}: expected {LINK_SCHEME}open?file=… or {LINK_SCHEME}file/…"
        ));
    };
    let text = path.to_string_lossy();
    // `\\server\share` or `//server/share`: Windows would sign in to the
    // server to open it, handing it the user's credentials.
    if text.starts_with("\\\\") || text.starts_with("//") {
        return Err(format!(
            "{}: a network path, not opened from a link",
            path.display()
        ));
    }
    if !path.is_absolute() {
        return Err(format!("{}: not an absolute path", path.display()));
    }
    Ok(Target {
        path,
        at: line.map(|line| {
            (
                line.saturating_sub(1),
                column.unwrap_or(1).saturating_sub(1),
            )
        }),
    })
}

/// `/a.rs:12:5` → `/a.rs`, 12, 5: up to two numbers at the end.
fn split_numbers(text: &str) -> (&str, Option<u32>, Option<u32>) {
    let number = |s: &str| {
        (!s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()))
            .then(|| s.parse().ok())
            .flatten()
    };
    match text
        .rsplit_once(':')
        .and_then(|(head, last)| Some((head, number(last)?)))
    {
        Some((head, last)) => match head
            .rsplit_once(':')
            .and_then(|(path, line)| Some((path, number(line)?)))
        {
            Some((path, line)) => (path, Some(line), Some(last)),
            None => (head, Some(last), None),
        },
        None => (text, None, None),
    }
}

#[cfg(test)]
mod tests {
    #[cfg(unix)]
    use super::link_target;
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
    fn a_start_waits_for_one_still_starting() {
        let dir = dir("starting");
        std::fs::create_dir_all(&dir).unwrap();
        // Two start at once: the first has the lock, and listens a moment
        // later. The second must not run too.
        let super::Lock::Held(lock) = super::lock(&dir) else {
            panic!("the lock should be free");
        };
        let (tx, rx) = smol::channel::unbounded();
        let first = {
            let dir = dir.clone();
            std::thread::spawn(move || {
                std::thread::sleep(std::time::Duration::from_millis(400));
                let Claim::Primary(server) = super::listen(&dir, Some(lock)) else {
                    panic!("the first start should listen");
                };
                server.serve(tx);
                std::thread::sleep(std::time::Duration::from_secs(1));
            })
        };
        assert!(matches!(claim_in(&dir, &[]), Claim::Forwarded));
        assert!(smol::block_on(rx.recv()).unwrap().is_empty());
        first.join().unwrap();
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

    #[test]
    #[cfg(unix)]
    fn reads_devixar_links() {
        let target = |path: &str, at| Target {
            path: PathBuf::from(path),
            at,
        };
        // JetBrains style, as Xdebug and Symfony fill it in.
        assert_eq!(
            link_target("devixar://open?file=/srv/shop/src/Kernel.php&line=12").unwrap(),
            target("/srv/shop/src/Kernel.php", Some((11, 0)))
        );
        assert_eq!(
            link_target("devixar://open?file=%2Fhome%2Fana%2FMy%20Shop%2Fa.c++&line=3&column=7")
                .unwrap(),
            target("/home/ana/My Shop/a.c++", Some((2, 6)))
        );
        assert_eq!(
            link_target("devixar://open?file=/srv/shop").unwrap(),
            target("/srv/shop", None)
        );
        // VS Code style.
        assert_eq!(
            link_target("devixar://file/home/ana/a.rs:40:2").unwrap(),
            target("/home/ana/a.rs", Some((39, 1)))
        );
        assert_eq!(
            link_target("devixar://file/home/ana/a.rs:40").unwrap(),
            target("/home/ana/a.rs", Some((39, 0)))
        );
        assert_eq!(
            link_target("devixar://file/home/ana/notes").unwrap(),
            target("/home/ana/notes", None)
        );
        // Only local, absolute paths.
        for bad in [
            "devixar://open?file=src/a.rs",
            "devixar://open?line=3",
            "devixar://open?file=//server/share/a.rs",
            "devixar://file//server/share/a.rs",
            "devixar://run?cmd=ls",
            "https://devixar.com/",
        ] {
            assert!(link_target(bad).is_err(), "{bad}");
        }
    }
}
