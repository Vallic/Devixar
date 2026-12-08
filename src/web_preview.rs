//! Preview in Browser: a small web server on 127.0.0.1 that serves the
//! project's files, so a page loads its CSS, scripts and images, root-relative
//! paths included, as a web server would serve them. Pages reload by
//! themselves when a file of the project changes.
//!
//! It answers only requests addressed to 127.0.0.1 or localhost (another
//! web page can't reach it by DNS rebinding), only for files inside the
//! project, and never hidden files or folders (`.env`, `.git`).

use std::fs;
use std::io::{self, BufRead as _, BufReader, Write as _};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::thread;
use std::time::Duration;

/// Asked by the pages' reload script; the answer changes with the files.
const VERSION_PATH: &str = "/__devixar/version";

pub struct PreviewServer {
    root: PathBuf,
    addr: SocketAddr,
    version: Arc<AtomicU64>,
    stop: Arc<AtomicBool>,
}

impl PreviewServer {
    /// Serves `root` on a free port of 127.0.0.1.
    pub fn start(root: &Path) -> io::Result<PreviewServer> {
        let root = dunce::canonicalize(root)?;
        let listener = TcpListener::bind(("127.0.0.1", 0))?;
        let addr = listener.local_addr()?;
        let version = Arc::new(AtomicU64::new(1));
        let stop = Arc::new(AtomicBool::new(false));
        let (served, files, stopped) = (root.clone(), version.clone(), stop.clone());
        thread::Builder::new()
            .name("preview-server".into())
            .spawn(move || {
                for stream in listener.incoming() {
                    if stopped.load(Ordering::Relaxed) {
                        break;
                    }
                    let Ok(stream) = stream else { continue };
                    let (root, version) = (served.clone(), files.clone());
                    _ = thread::Builder::new()
                        .name("preview-request".into())
                        .spawn(move || {
                            if let Err(err) = serve(stream, &root, addr.port(), &version) {
                                log::debug!("preview request: {err}");
                            }
                        });
                }
            })?;
        Ok(PreviewServer {
            root,
            addr,
            version,
            stop,
        })
    }

    /// The address of `path` on the server, if it is inside the project.
    pub fn url(&self, path: &Path) -> Option<String> {
        let path = dunce::canonicalize(path).ok()?;
        let relative = path.strip_prefix(&self.root).ok()?;
        let parts: Vec<String> = relative
            .components()
            .map(|c| encode(&c.as_os_str().to_string_lossy()))
            .collect();
        Some(format!(
            "http://127.0.0.1:{}/{}",
            self.addr.port(),
            parts.join("/")
        ))
    }

    /// A file of the project changed: open pages reload.
    pub fn changed(&self) {
        self.version.fetch_add(1, Ordering::Relaxed);
    }
}

impl Drop for PreviewServer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        // Wakes the accept loop, which then sees `stop`.
        _ = TcpStream::connect_timeout(&self.addr, Duration::from_millis(200));
    }
}

fn serve(mut stream: TcpStream, root: &Path, port: u16, version: &AtomicU64) -> io::Result<()> {
    stream.set_read_timeout(Some(Duration::from_secs(10)))?;
    let mut reader = BufReader::new(stream.try_clone()?);
    let mut request = String::new();
    reader.read_line(&mut request)?;
    let mut host = String::new();
    loop {
        let mut header = String::new();
        if reader.read_line(&mut header)? == 0 || header.trim().is_empty() {
            break;
        }
        if let Some((name, value)) = header.split_once(':')
            && name.trim().eq_ignore_ascii_case("host")
        {
            host = value.trim().to_ascii_lowercase();
        }
    }
    let mut words = request.split_whitespace();
    let (method, target) = (words.next().unwrap_or(""), words.next().unwrap_or("/"));
    let head = method == "HEAD";
    if !allowed_host(&host, port) {
        return respond(
            &mut stream,
            "403 Forbidden",
            "text/plain; charset=utf-8",
            b"Only for this computer's browser.\n",
            head,
        );
    }
    if method != "GET" && !head {
        return respond(
            &mut stream,
            "405 Method Not Allowed",
            "text/plain; charset=utf-8",
            b"",
            head,
        );
    }
    let path = target.split(['?', '#']).next().unwrap_or("/");
    if path == VERSION_PATH {
        let body = version.load(Ordering::Relaxed).to_string();
        return respond(
            &mut stream,
            "200 OK",
            "text/plain; charset=utf-8",
            body.as_bytes(),
            head,
        );
    }
    let Some(file) = resolve(root, &decode(path)) else {
        return not_found(&mut stream, head);
    };
    let file = if file.is_dir() {
        if !path.ends_with('/') {
            let location = format!("{path}/");
            let response = format!(
                "HTTP/1.1 301 Moved Permanently\r\nLocation: {location}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
            );
            return stream.write_all(response.as_bytes());
        }
        match ["index.html", "index.htm"]
            .iter()
            .map(|name| file.join(name))
            .find(|f| f.is_file())
        {
            Some(index) => index,
            None => {
                let listing = listing(&file, path, version.load(Ordering::Relaxed));
                return respond(
                    &mut stream,
                    "200 OK",
                    "text/html; charset=utf-8",
                    listing.as_bytes(),
                    head,
                );
            }
        }
    } else {
        file
    };
    let Ok(mut bytes) = fs::read(&file) else {
        return not_found(&mut stream, head);
    };
    let kind = content_type(&file);
    if kind.starts_with("text/html") {
        bytes = with_reload(&bytes, version.load(Ordering::Relaxed));
    }
    respond(&mut stream, "200 OK", kind, &bytes, head)
}

fn allowed_host(host: &str, port: u16) -> bool {
    [format!("127.0.0.1:{port}"), format!("localhost:{port}")]
        .iter()
        .any(|h| h == host)
}

/// The file `path` (decoded, `/`-separated) names under `root`: never
/// outside it, also through links, and never a hidden file or folder.
fn resolve(root: &Path, path: &str) -> Option<PathBuf> {
    let mut file = root.to_path_buf();
    for part in path.split('/') {
        match part {
            "" | "." => {}
            p if p.starts_with('.') || p.contains('\\') || p.contains('\0') => return None,
            p => file.push(p),
        }
    }
    let file = dunce::canonicalize(&file).ok()?;
    file.starts_with(root).then_some(file)
}

fn respond(
    stream: &mut TcpStream,
    status: &str,
    kind: &str,
    body: &[u8],
    head: bool,
) -> io::Result<()> {
    let header = format!(
        "HTTP/1.1 {status}\r\nContent-Type: {kind}\r\nContent-Length: {}\r\nCache-Control: no-store\r\nX-Content-Type-Options: nosniff\r\nConnection: close\r\n\r\n",
        body.len()
    );
    stream.write_all(header.as_bytes())?;
    if !head {
        stream.write_all(body)?;
    }
    stream.flush()
}

fn not_found(stream: &mut TcpStream, head: bool) -> io::Result<()> {
    respond(
        stream,
        "404 Not Found",
        "text/plain; charset=utf-8",
        b"Not found.\n",
        head,
    )
}

/// The page with a script that reloads it when the project's files change.
fn with_reload(page: &[u8], version: u64) -> Vec<u8> {
    let script = format!(
        "<script>(()=>{{const v=\"{version}\";const poll=async()=>{{try{{const r=await fetch(\"{VERSION_PATH}\",{{cache:\"no-store\"}});if((await r.text())!==v){{location.reload();return}}}}catch(e){{}}setTimeout(poll,700)}};setTimeout(poll,700)}})();</script>"
    );
    let text = String::from_utf8_lossy(page);
    let at = text
        .to_ascii_lowercase()
        .rfind("</body>")
        .unwrap_or(text.len());
    let mut out = String::with_capacity(text.len() + script.len());
    out.push_str(&text[..at]);
    out.push_str(&script);
    out.push_str(&text[at..]);
    out.into_bytes()
}

/// A folder without an index page: its files and folders, as links.
fn listing(dir: &Path, path: &str, version: u64) -> String {
    let mut entries: Vec<(bool, String)> = fs::read_dir(dir)
        .map(|read| {
            read.flatten()
                .map(|e| {
                    (
                        e.path().is_dir(),
                        e.file_name().to_string_lossy().to_string(),
                    )
                })
                .filter(|(_, name)| !name.starts_with('.'))
                .collect()
        })
        .unwrap_or_default();
    entries.sort_by(|a, b| {
        b.0.cmp(&a.0)
            .then_with(|| a.1.to_lowercase().cmp(&b.1.to_lowercase()))
    });
    let escape = |s: &str| {
        s.replace('&', "&amp;")
            .replace('<', "&lt;")
            .replace('>', "&gt;")
            .replace('"', "&quot;")
    };
    let mut page = format!(
        "<!DOCTYPE html><meta charset=\"utf-8\"><title>{0}</title><style>body{{font:15px/1.6 system-ui,sans-serif;margin:40px}}a{{text-decoration:none}}</style><h1>{0}</h1><ul>",
        escape(path)
    );
    if path != "/" {
        page.push_str("<li><a href=\"../\">../</a></li>");
    }
    for (is_dir, name) in entries {
        let slash = if is_dir { "/" } else { "" };
        page.push_str(&format!(
            "<li><a href=\"{}{slash}\">{}{slash}</a></li>",
            encode(&name),
            escape(&name)
        ));
    }
    page.push_str("</ul></body>");
    String::from_utf8(with_reload(page.as_bytes(), version)).unwrap_or_default()
}

fn content_type(path: &Path) -> &'static str {
    let ext = path
        .extension()
        .map(|e| e.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    match ext.as_str() {
        "html" | "htm" => "text/html; charset=utf-8",
        "xhtml" => "application/xhtml+xml",
        "css" => "text/css; charset=utf-8",
        "js" | "mjs" | "cjs" => "text/javascript; charset=utf-8",
        "json" | "map" | "webmanifest" => "application/json",
        "xml" => "application/xml",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "avif" => "image/avif",
        "ico" => "image/x-icon",
        "woff" => "font/woff",
        "woff2" => "font/woff2",
        "ttf" => "font/ttf",
        "otf" => "font/otf",
        "wasm" => "application/wasm",
        "pdf" => "application/pdf",
        "mp4" => "video/mp4",
        "webm" => "video/webm",
        "mp3" => "audio/mpeg",
        "txt" | "md" | "csv" => "text/plain; charset=utf-8",
        _ => "application/octet-stream",
    }
}

/// `%20` and the like, back to text.
fn decode(path: &str) -> String {
    let bytes = path.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && let Some(byte) = path
                .get(i + 1..i + 3)
                .and_then(|hex| u8::from_str_radix(hex, 16).ok())
        {
            out.push(byte);
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// A path segment for a URL.
fn encode(segment: &str) -> String {
    let mut out = String::new();
    for byte in segment.bytes() {
        if byte.is_ascii_alphanumeric() || b"-._~".contains(&byte) {
            out.push(byte as char);
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

/// Whether Devixar previews this file in the browser.
pub fn is_web_page(path: &Path) -> bool {
    let ext = path
        .extension()
        .map(|e| e.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    matches!(ext.as_str(), "html" | "htm" | "xhtml" | "svg")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Read as _;

    fn get(port: u16, path: &str, host: &str) -> String {
        let mut stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
        write!(stream, "GET {path} HTTP/1.1\r\nHost: {host}\r\n\r\n").unwrap();
        let mut response = String::new();
        stream.read_to_string(&mut response).unwrap();
        response
    }

    #[test]
    fn serves_the_project_and_nothing_else() {
        let dir = std::env::temp_dir().join(format!("devixar-preview-test-{}", std::process::id()));
        _ = fs::remove_dir_all(&dir);
        let root = dir.join("site");
        fs::create_dir_all(root.join("css")).unwrap();
        fs::write(
            root.join("index.html"),
            "<html><body><h1>Hi</h1></body></html>",
        )
        .unwrap();
        fs::write(root.join("css/my style.css"), "h1{}").unwrap();
        fs::write(root.join(".env"), "SECRET=1").unwrap();
        fs::write(dir.join("outside.txt"), "no").unwrap();
        let server = PreviewServer::start(&root).unwrap();
        let port = server.addr.port();
        let host = format!("127.0.0.1:{port}");

        let page = get(port, "/", &host);
        assert!(page.starts_with("HTTP/1.1 200"), "{page}");
        assert!(
            page.contains("<h1>Hi</h1><script>"),
            "the reload script goes before </body>: {page}"
        );
        assert!(get(port, "/css/my%20style.css", &host).contains("text/css"));
        assert_eq!(
            server.url(&root.join("css/my style.css")).unwrap(),
            format!("http://127.0.0.1:{port}/css/my%20style.css")
        );
        assert!(get(port, "/css", &host).starts_with("HTTP/1.1 301"));

        for refused in [
            "/.env",
            "/../outside.txt",
            "/css/../../outside.txt",
            "/%2e%2e/outside.txt",
            "/missing.html",
        ] {
            assert!(
                get(port, refused, &host).starts_with("HTTP/1.1 404"),
                "{refused}"
            );
        }
        assert!(get(port, "/", "evil.example:80").starts_with("HTTP/1.1 403"));
        assert!(get(port, "/", &format!("localhost:{port}")).starts_with("HTTP/1.1 200"));

        let before = get(port, VERSION_PATH, &host);
        server.changed();
        let after = get(port, VERSION_PATH, &host);
        assert_ne!(
            before.rsplit("\r\n\r\n").next(),
            after.rsplit("\r\n\r\n").next()
        );
        drop(server);
        _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn names_are_encoded_and_decoded() {
        assert_eq!(encode("a b+č.html"), "a%20b%2B%C4%8D.html");
        assert_eq!(decode("/a%20b%2B%C4%8D.html"), "/a b+č.html");
        assert!(is_web_page(Path::new("x/Index.HTML")) && !is_web_page(Path::new("x.php")));
    }
}
