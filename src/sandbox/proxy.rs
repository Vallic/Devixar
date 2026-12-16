//! The sandbox's network filter, after Claude Code's: with
//! `allowed_domains`, a sandboxed command reaches the network only through
//! this proxy, which connects only to the allowed hosts. It speaks HTTP
//! (CONNECT for HTTPS, absolute `http://` requests) and SOCKS5 on the same
//! address, told apart by the first byte.
//!
//! On Linux the command has no network of its own (bubblewrap's
//! `--unshare-net`): the proxy listens on a Unix socket, and inside the
//! sandbox Devixar itself (`--sandbox-net`, see [`bridge`]) listens on
//! 127.0.0.1:[`PORT`] and passes each connection on to that socket. On
//! macOS the proxy listens on a loopback port, the one the sandbox profile
//! lets commands reach.

use std::io::{self, Read, Write};
use std::net::{Shutdown, TcpListener, TcpStream, ToSocketAddrs};
#[cfg(unix)]
use std::path::PathBuf;
#[cfg(unix)]
use std::sync::atomic::AtomicUsize;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// The port the proxy has inside a Linux sandbox, which has a network of
/// its own where any port is free.
#[cfg(unix)]
pub const PORT: u16 = 3128;

/// The longest request head taken.
const HEAD_LIMIT: usize = 64 * 1024;

/// How long a client has to send its request, and a host to answer.
const TIMEOUT: Duration = Duration::from_secs(30);

/// Which hosts may be reached: `example.com` is that host, `*.example.com`
/// its subdomains (not itself), as in Claude Code's `allowedDomains`.
#[derive(Clone, Debug, Default)]
pub struct Rules(Vec<String>);

impl Rules {
    pub fn new(patterns: &[String]) -> Self {
        Self(
            patterns
                .iter()
                .map(|p| normal(p))
                .filter(|p| !p.is_empty())
                .collect(),
        )
    }

    pub fn allows(&self, host: &str) -> bool {
        let host = normal(host);
        self.0
            .iter()
            .any(|pattern| match pattern.strip_prefix("*.") {
                Some(base) => host.len() > base.len() + 1 && host.ends_with(&format!(".{base}")),
                None => host == *pattern,
            })
    }
}

/// A host as compared: lower case, without a final dot or IPv6 brackets.
fn normal(host: &str) -> String {
    host.trim()
        .trim_start_matches('[')
        .trim_end_matches(']')
        .trim_end_matches('.')
        .to_ascii_lowercase()
}

/// Where the proxy listens.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Address {
    /// A Unix socket, in a folder of its own.
    #[cfg(unix)]
    Socket(PathBuf),
    /// A loopback port.
    Port(u16),
}

/// A running proxy: it stops when dropped.
#[derive(Debug)]
pub struct Proxy {
    pub address: Address,
    blocked: Arc<Mutex<Vec<String>>>,
    stop: Arc<AtomicBool>,
}

impl Proxy {
    /// A proxy letting through what `rules` allow: on a Unix socket with
    /// `socket`, else on a loopback port.
    pub fn start(rules: Rules, socket: bool) -> io::Result<Self> {
        let blocked = Arc::new(Mutex::new(Vec::new()));
        let stop = Arc::new(AtomicBool::new(false));
        let rules = Arc::new(rules);
        let serve = {
            let (blocked, stop, rules) = (blocked.clone(), stop.clone(), rules.clone());
            move |client: Conn| {
                if stop.load(Ordering::SeqCst) {
                    return false;
                }
                let (blocked, rules) = (blocked.clone(), rules.clone());
                std::thread::Builder::new()
                    .name("sandbox-proxy".into())
                    .spawn(move || {
                        if let Err(err) = handle(client, &rules, &blocked) {
                            log::debug!("sandbox proxy: {err}");
                        }
                    })
                    .is_ok()
            }
        };
        #[cfg(unix)]
        if socket {
            let dir = socket_dir()?;
            let path = dir.join("proxy.sock");
            let listener = std::os::unix::net::UnixListener::bind(&path)?;
            std::thread::Builder::new()
                .name("sandbox-proxy-accept".into())
                .spawn(move || {
                    for client in listener.incoming().flatten() {
                        if !serve(Conn::Unix(client)) {
                            break;
                        }
                    }
                })?;
            return Ok(Self {
                address: Address::Socket(path),
                blocked,
                stop,
            });
        }
        _ = socket;
        let listener = TcpListener::bind(("127.0.0.1", 0))?;
        let port = listener.local_addr()?.port();
        std::thread::Builder::new()
            .name("sandbox-proxy-accept".into())
            .spawn(move || {
                for client in listener.incoming().flatten() {
                    if !serve(Conn::Tcp(client)) {
                        break;
                    }
                }
            })?;
        Ok(Self {
            address: Address::Port(port),
            blocked,
            stop,
        })
    }

    /// The hosts refused since the last call, each once.
    pub fn take_blocked(&self) -> Vec<String> {
        std::mem::take(&mut *self.blocked.lock().unwrap())
    }
}

impl Drop for Proxy {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        // Wake the accepting thread, which then sees `stop`.
        match &self.address {
            #[cfg(unix)]
            Address::Socket(path) => {
                _ = std::os::unix::net::UnixStream::connect(path);
                if let Some(dir) = path.parent() {
                    _ = std::fs::remove_file(path);
                    _ = std::fs::remove_dir(dir);
                }
            }
            Address::Port(port) => _ = TcpStream::connect(("127.0.0.1", *port)),
        }
    }
}

/// A new folder, only the user's, for a proxy's socket: in the temporary
/// folder, or in /tmp where that path would be too long for a socket.
#[cfg(unix)]
fn socket_dir() -> io::Result<PathBuf> {
    use std::os::unix::fs::DirBuilderExt;
    static COUNT: AtomicUsize = AtomicUsize::new(0);
    let name = format!(
        "devixar-net-{}-{}",
        std::process::id(),
        COUNT.fetch_add(1, Ordering::SeqCst)
    );
    let mut dir = std::env::temp_dir().join(&name);
    // sun_path holds 108 bytes on Linux, 104 on macOS.
    if dir.as_os_str().len() + "/proxy.sock".len() >= 100 {
        dir = PathBuf::from("/tmp").join(&name);
    }
    _ = std::fs::remove_dir_all(&dir);
    std::fs::DirBuilder::new().mode(0o700).create(&dir)?;
    Ok(dir)
}

/// The variables that send a command's network use to a proxy at
/// `127.0.0.1:port`: the common ones in both cases, and Node's switch to
/// honour them. Loopback stays direct: in a Linux sandbox that is the
/// sandbox's own.
pub fn env(port: u16) -> Vec<(&'static str, String)> {
    let http = format!("http://127.0.0.1:{port}");
    let socks = format!("socks5h://127.0.0.1:{port}");
    let local = "localhost,127.0.0.1,::1".to_string();
    vec![
        ("HTTP_PROXY", http.clone()),
        ("HTTPS_PROXY", http.clone()),
        ("http_proxy", http.clone()),
        ("https_proxy", http),
        ("ALL_PROXY", socks.clone()),
        ("all_proxy", socks),
        ("NO_PROXY", local.clone()),
        ("no_proxy", local),
        ("NODE_USE_ENV_PROXY", "1".into()),
    ]
}

/// One side of a connection: the client's or the host's.
enum Conn {
    Tcp(TcpStream),
    #[cfg(unix)]
    Unix(std::os::unix::net::UnixStream),
}

impl Conn {
    fn try_clone(&self) -> io::Result<Self> {
        Ok(match self {
            Conn::Tcp(s) => Conn::Tcp(s.try_clone()?),
            #[cfg(unix)]
            Conn::Unix(s) => Conn::Unix(s.try_clone()?),
        })
    }

    fn shutdown_write(&self) {
        match self {
            Conn::Tcp(s) => _ = s.shutdown(Shutdown::Write),
            #[cfg(unix)]
            Conn::Unix(s) => _ = s.shutdown(Shutdown::Write),
        }
    }

    fn set_read_timeout(&self, timeout: Option<Duration>) -> io::Result<()> {
        match self {
            Conn::Tcp(s) => s.set_read_timeout(timeout),
            #[cfg(unix)]
            Conn::Unix(s) => s.set_read_timeout(timeout),
        }
    }
}

impl Read for Conn {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        match self {
            Conn::Tcp(s) => s.read(buf),
            #[cfg(unix)]
            Conn::Unix(s) => s.read(buf),
        }
    }
}

impl Write for Conn {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        match self {
            Conn::Tcp(s) => s.write(buf),
            #[cfg(unix)]
            Conn::Unix(s) => s.write(buf),
        }
    }

    fn flush(&mut self) -> io::Result<()> {
        match self {
            Conn::Tcp(s) => s.flush(),
            #[cfg(unix)]
            Conn::Unix(s) => s.flush(),
        }
    }
}

/// One client: SOCKS5 when it starts with 5, else HTTP.
fn handle(mut client: Conn, rules: &Rules, blocked: &Mutex<Vec<String>>) -> io::Result<()> {
    client.set_read_timeout(Some(TIMEOUT))?;
    let mut first = [0u8; 1];
    client.read_exact(&mut first)?;
    let refuse = |host: &str| {
        let mut list = blocked.lock().unwrap();
        let host = normal(host);
        if !list.contains(&host) {
            list.push(host);
        }
    };
    if first[0] == 5 {
        socks(client, rules, &refuse)
    } else {
        http(client, first[0], rules, &refuse)
    }
}

/// SOCKS5, CONNECT only, without authentication.
fn socks(mut client: Conn, rules: &Rules, refuse: &dyn Fn(&str)) -> io::Result<()> {
    let reply = |client: &mut Conn, code: u8| client.write_all(&[5, code, 0, 1, 0, 0, 0, 0, 0, 0]);
    let mut count = [0u8; 1];
    client.read_exact(&mut count)?;
    let mut methods = vec![0u8; count[0] as usize];
    client.read_exact(&mut methods)?;
    client.write_all(&[5, 0])?;
    let mut head = [0u8; 4];
    client.read_exact(&mut head)?;
    let host = match head[3] {
        1 => {
            let mut ip = [0u8; 4];
            client.read_exact(&mut ip)?;
            std::net::Ipv4Addr::from(ip).to_string()
        }
        3 => {
            let mut len = [0u8; 1];
            client.read_exact(&mut len)?;
            let mut name = vec![0u8; len[0] as usize];
            client.read_exact(&mut name)?;
            String::from_utf8_lossy(&name).into_owned()
        }
        4 => {
            let mut ip = [0u8; 16];
            client.read_exact(&mut ip)?;
            std::net::Ipv6Addr::from(ip).to_string()
        }
        // Address type not supported.
        _ => return reply(&mut client, 8),
    };
    let mut port = [0u8; 2];
    client.read_exact(&mut port)?;
    let port = u16::from_be_bytes(port);
    if head[0] != 5 || head[1] != 1 {
        // Command not supported.
        return reply(&mut client, 7);
    }
    if !rules.allows(&host) {
        refuse(&host);
        // Connection not allowed by ruleset.
        return reply(&mut client, 2);
    }
    match connect(&host, port) {
        Ok(host) => {
            reply(&mut client, 0)?;
            pipe(client, Conn::Tcp(host))
        }
        // Connection refused.
        Err(_) => reply(&mut client, 5),
    }
}

/// An HTTP proxy request: CONNECT for a tunnel, or an absolute `http://`
/// request, sent on with `Connection: close`.
fn http(mut client: Conn, first: u8, rules: &Rules, refuse: &dyn Fn(&str)) -> io::Result<()> {
    let mut data = vec![first];
    let end = loop {
        if let Some(at) = data.windows(4).position(|w| w == b"\r\n\r\n") {
            break at + 4;
        }
        if data.len() > HEAD_LIMIT {
            return answer(&mut client, "431 Request Header Fields Too Large", "");
        }
        let mut buf = [0u8; 4096];
        let n = client.read(&mut buf)?;
        if n == 0 {
            return Ok(());
        }
        data.extend_from_slice(&buf[..n]);
    };
    let (head, rest) = data.split_at(end);
    let head = String::from_utf8_lossy(head).into_owned();
    let mut lines = head.split("\r\n");
    let request = lines.next().unwrap_or_default();
    let mut words = request.split(' ');
    let (method, target, version) = (
        words.next().unwrap_or_default(),
        words.next().unwrap_or_default(),
        words.next().unwrap_or("HTTP/1.1"),
    );
    let tunnel = method.eq_ignore_ascii_case("CONNECT");
    let (authority, path) = if tunnel {
        (target, "")
    } else {
        let Some(after) = target
            .get(..7)
            .filter(|s| s.eq_ignore_ascii_case("http://"))
            .map(|_| &target[7..])
        else {
            return answer(
                &mut client,
                "400 Bad Request",
                "Devixar's sandbox proxy takes CONNECT and absolute http:// requests.\n",
            );
        };
        match after.find(['/', '?']) {
            Some(at) => (&after[..at], &after[at..]),
            None => (after, "/"),
        }
    };
    let authority = authority.rsplit('@').next().unwrap_or(authority);
    let Some((host, port)) = host_port(authority, if tunnel { 443 } else { 80 }) else {
        return answer(&mut client, "400 Bad Request", "No host in the request.\n");
    };
    if !rules.allows(&host) {
        refuse(&host);
        return answer(
            &mut client,
            "403 Forbidden",
            &format!("Blocked by Devixar's sandbox: {host} is not in [sandbox] allowed_domains.\n"),
        );
    }
    let mut upstream = match connect(&host, port) {
        Ok(stream) => Conn::Tcp(stream),
        Err(err) => {
            return answer(
                &mut client,
                "502 Bad Gateway",
                &format!("Devixar's sandbox proxy could not reach {host}:{port}: {err}\n"),
            );
        }
    };
    if tunnel {
        client.write_all(b"HTTP/1.1 200 Connection Established\r\n\r\n")?;
    } else {
        let mut out = format!("{method} {path} {version}\r\n");
        for line in lines.filter(|l| !l.is_empty()) {
            let name = line.split(':').next().unwrap_or_default().trim();
            if [
                "proxy-connection",
                "proxy-authorization",
                "connection",
                "keep-alive",
            ]
            .iter()
            .any(|h| name.eq_ignore_ascii_case(h))
            {
                continue;
            }
            out.push_str(line);
            out.push_str("\r\n");
        }
        out.push_str("Connection: close\r\n\r\n");
        upstream.write_all(out.as_bytes())?;
    }
    upstream.write_all(rest)?;
    pipe(client, upstream)
}

/// A short answer of the proxy's own, closing the connection.
fn answer(client: &mut Conn, status: &str, body: &str) -> io::Result<()> {
    client.write_all(
        format!(
            "HTTP/1.1 {status}\r\nContent-Type: text/plain\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        )
        .as_bytes(),
    )
}

/// `host:port`, `[v6]:port` or a bare host, with `default` as the port.
fn host_port(authority: &str, default: u16) -> Option<(String, u16)> {
    let (host, port) = if let Some(rest) = authority.strip_prefix('[') {
        let (host, after) = rest.split_once(']')?;
        (host, after.strip_prefix(':'))
    } else {
        match authority.rsplit_once(':') {
            Some((host, port)) if !host.contains(':') => (host, Some(port)),
            _ => (authority, None),
        }
    };
    let port = match port {
        Some(port) => port.parse().ok()?,
        None => default,
    };
    (!host.is_empty()).then(|| (host.to_string(), port))
}

/// A connection to the host, by any of its addresses.
fn connect(host: &str, port: u16) -> io::Result<TcpStream> {
    let mut last = io::Error::new(io::ErrorKind::NotFound, "no address");
    for address in (host, port).to_socket_addrs()? {
        match TcpStream::connect_timeout(&address, TIMEOUT) {
            Ok(stream) => return Ok(stream),
            Err(err) => last = err,
        }
    }
    Err(last)
}

/// Copies both ways until both sides are done.
fn pipe(a: Conn, b: Conn) -> io::Result<()> {
    a.set_read_timeout(None)?;
    b.set_read_timeout(None)?;
    let (mut a_in, mut b_out) = (a.try_clone()?, b.try_clone()?);
    let forth = std::thread::spawn(move || {
        _ = io::copy(&mut a_in, &mut b_out);
        b_out.shutdown_write();
    });
    let (mut b_in, mut a_out) = (b, a);
    _ = io::copy(&mut b_in, &mut a_out);
    a_out.shutdown_write();
    _ = forth.join();
    Ok(())
}

/// Inside a Linux sandbox (`devixar --sandbox-net SOCKET PROGRAM ARGS…`):
/// listen on 127.0.0.1:[`PORT`], pass each connection to the proxy's
/// `socket`, run the program and give its exit code.
#[cfg(unix)]
pub fn bridge(
    socket: &std::path::Path,
    program: &std::ffi::OsStr,
    args: &[std::ffi::OsString],
) -> i32 {
    use std::os::unix::process::ExitStatusExt;
    let listener = match TcpListener::bind(("127.0.0.1", PORT)) {
        Ok(listener) => listener,
        Err(err) => {
            eprintln!("devixar: the sandbox's network filter: {err}");
            return 125;
        }
    };
    let socket = socket.to_path_buf();
    std::thread::spawn(move || {
        for client in listener.incoming().flatten() {
            let socket = socket.clone();
            std::thread::spawn(move || {
                if let Ok(proxy) = std::os::unix::net::UnixStream::connect(&socket) {
                    _ = pipe(Conn::Tcp(client), Conn::Unix(proxy));
                }
            });
        }
    });
    match std::process::Command::new(program).args(args).status() {
        Ok(status) => status
            .code()
            .or_else(|| status.signal().map(|s| 128 + s))
            .unwrap_or(1),
        Err(err) => {
            eprintln!("devixar: {}: {err}", program.to_string_lossy());
            127
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rules_take_hosts_and_subdomains() {
        let rules = Rules::new(&["GitHub.com".into(), "*.npmjs.org".into(), " ".into()]);
        assert!(rules.allows("github.com"));
        assert!(rules.allows("GITHUB.COM."));
        assert!(!rules.allows("api.github.com"), "a subdomain needs *.");
        assert!(!rules.allows("evilgithub.com"));
        assert!(rules.allows("registry.npmjs.org"));
        assert!(!rules.allows("npmjs.org"), "*. is subdomains only");
        assert!(!rules.allows("npmjs.org.evil.com"));
        assert!(!rules.allows(""));
        assert!(Rules::new(&["::1".into()]).allows("[::1]"));
    }

    #[test]
    fn authorities_split_into_host_and_port() {
        assert_eq!(host_port("a.com:8443", 443), Some(("a.com".into(), 8443)));
        assert_eq!(host_port("a.com", 80), Some(("a.com".into(), 80)));
        assert_eq!(host_port("[::1]:9", 80), Some(("::1".into(), 9)));
        assert_eq!(host_port("[::1]", 80), Some(("::1".into(), 80)));
        assert_eq!(host_port("a.com:x", 80), None);
        assert_eq!(host_port(":80", 80), None);
    }

    /// A host on loopback answering every connection with what it was
    /// sent first, after `hello `.
    fn echo_host() -> u16 {
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        std::thread::spawn(move || {
            for mut stream in listener.incoming().flatten() {
                std::thread::spawn(move || {
                    let mut buf = [0u8; 4096];
                    let n = stream.read(&mut buf).unwrap_or(0);
                    _ = stream.write_all(b"hello ");
                    _ = stream.write_all(&buf[..n]);
                });
            }
        });
        port
    }

    fn client(proxy: &Proxy) -> Conn {
        let conn = match &proxy.address {
            #[cfg(unix)]
            Address::Socket(path) => {
                Conn::Unix(std::os::unix::net::UnixStream::connect(path).unwrap())
            }
            Address::Port(port) => Conn::Tcp(TcpStream::connect(("127.0.0.1", *port)).unwrap()),
        };
        conn.set_read_timeout(Some(Duration::from_secs(10)))
            .unwrap();
        conn
    }

    fn all(mut conn: Conn) -> String {
        let mut out = Vec::new();
        _ = conn.read_to_end(&mut out);
        String::from_utf8_lossy(&out).into_owned()
    }

    #[test]
    fn the_proxy_lets_through_only_allowed_hosts() {
        let port = echo_host();
        for socket in [false, cfg!(unix)] {
            let proxy = Proxy::start(Rules::new(&["127.0.0.1".into()]), socket).unwrap();

            // CONNECT, then what is sent goes to the host as it is.
            let mut c = client(&proxy);
            c.write_all(
                format!("CONNECT 127.0.0.1:{port} HTTP/1.1\r\nHost: x\r\n\r\nping").as_bytes(),
            )
            .unwrap();
            let out = all(c);
            assert!(out.starts_with("HTTP/1.1 200"), "{out}");
            assert!(out.ends_with("hello ping"), "{out}");

            // A plain request: sent on in origin form, closing.
            let mut c = client(&proxy);
            c.write_all(
                format!(
                    "GET http://127.0.0.1:{port}/a?b HTTP/1.1\r\nHost: x\r\nProxy-Connection: keep-alive\r\n\r\n"
                )
                .as_bytes(),
            )
            .unwrap();
            let out = all(c);
            assert!(
                out.starts_with("hello GET /a?b HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n"),
                "{out}"
            );

            // SOCKS5 by name.
            let mut c = client(&proxy);
            let mut hello = vec![5, 1, 0, 5, 1, 0, 3, 9];
            hello.extend_from_slice(b"127.0.0.1");
            hello.extend_from_slice(&port.to_be_bytes());
            hello.extend_from_slice(b"socks");
            c.write_all(&hello).unwrap();
            let out = all(c);
            assert!(out.ends_with("hello socks"), "{out:?}");

            // Refused: a 403 saying why, and the host noted once.
            for _ in 0..2 {
                let mut c = client(&proxy);
                c.write_all(b"CONNECT example.com:443 HTTP/1.1\r\n\r\n")
                    .unwrap();
                let out = all(c);
                assert!(out.starts_with("HTTP/1.1 403"), "{out}");
                assert!(out.contains("example.com is not in [sandbox] allowed_domains"));
            }
            let mut c = client(&proxy);
            let mut hello = vec![5, 1, 0, 5, 1, 0, 1, 10, 0, 0, 1];
            hello.extend_from_slice(&443u16.to_be_bytes());
            c.write_all(&hello).unwrap();
            let mut reply = [0u8; 4];
            c.read_exact(&mut reply[..2]).unwrap();
            c.read_exact(&mut reply).unwrap();
            assert_eq!(reply[1], 2, "SOCKS: not allowed by ruleset");
            assert_eq!(proxy.take_blocked(), vec!["example.com", "10.0.0.1"]);
            assert!(proxy.take_blocked().is_empty());

            #[cfg(unix)]
            if let Address::Socket(path) = &proxy.address {
                let dir = path.parent().unwrap().to_path_buf();
                drop(proxy);
                assert!(!dir.exists(), "the socket's folder goes with it");
            }
        }
    }
}
