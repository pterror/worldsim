//! Just enough HTTP to serve a static web client from the WebSocket port: GET and HEAD of files under one
//! directory, one request per connection.

use std::io::{ErrorKind, Read, Write};
use std::net::TcpStream;
use std::path::{Component, Path, PathBuf};
use std::time::{Duration, Instant};

const MAX_HEAD: usize = 16 * 1024;
const HEAD_TIMEOUT: Duration = Duration::from_secs(5);

/// The request head (request line and headers), read without consuming it, so that a WebSocket handshake
/// can still read it afterwards.
pub struct Head {
    pub text: String,
    /// Length in bytes, including the blank line that ends it.
    pub len: usize,
}

pub fn head(stream: &TcpStream) -> std::io::Result<Head> {
    let mut buf = vec![0u8; MAX_HEAD];
    let started = Instant::now();
    stream.set_read_timeout(Some(HEAD_TIMEOUT))?;
    loop {
        let n = stream.peek(&mut buf)?;
        if n == 0 {
            return Err(ErrorKind::UnexpectedEof.into());
        }
        if let Some(end) = buf[..n].windows(4).position(|w| w == b"\r\n\r\n") {
            stream.set_read_timeout(None)?;
            return Ok(Head {
                text: String::from_utf8_lossy(&buf[..end]).into_owned(),
                len: end + 4,
            });
        }
        if n == MAX_HEAD || started.elapsed() > HEAD_TIMEOUT {
            return Err(std::io::Error::new(
                ErrorKind::InvalidData,
                "request head too large or too slow",
            ));
        }
        std::thread::sleep(Duration::from_millis(2));
    }
}

pub fn is_websocket(head: &Head) -> bool {
    head.text.lines().skip(1).any(|l| {
        l.split_once(':').is_some_and(|(k, v)| {
            k.trim().eq_ignore_ascii_case("upgrade") && v.trim().eq_ignore_ascii_case("websocket")
        })
    })
}

fn content_type(path: &Path) -> &'static str {
    match path.extension().and_then(|e| e.to_str()).unwrap_or("") {
        "html" => "text/html; charset=utf-8",
        "js" | "mjs" => "text/javascript; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "json" => "application/json",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "ico" => "image/x-icon",
        "woff2" => "font/woff2",
        _ => "application/octet-stream",
    }
}

/// Maps a request target to a file under `root`, refusing anything that would leave it.
pub fn resolve(root: &Path, target: &str) -> Option<PathBuf> {
    let path = target.split(['?', '#']).next().unwrap_or("/");
    let mut out = root.to_path_buf();
    for c in Path::new(path.trim_start_matches('/')).components() {
        match c {
            Component::Normal(s) => out.push(s),
            Component::CurDir => {}
            _ => return None,
        }
    }
    if out.is_dir() {
        out.push("index.html");
    }
    Some(out)
}

pub fn serve_file(mut stream: TcpStream, head: &Head, root: &Path) -> std::io::Result<()> {
    // Consume the request: closing a socket with unread input resets it, losing the response.
    stream.read_exact(&mut vec![0u8; head.len])?;
    let mut words = head.text.lines().next().unwrap_or("").split_whitespace();
    let method = words.next().unwrap_or("");
    let target = words.next().unwrap_or("/");
    let respond = |stream: &mut TcpStream, status: &str, ctype: &str, body: &[u8], send: bool| {
        write!(
            stream,
            "HTTP/1.1 {status}\r\nContent-Type: {ctype}\r\nContent-Length: {}\r\nCache-Control: no-cache\r\nConnection: close\r\n\r\n",
            body.len()
        )?;
        if send {
            stream.write_all(body)?;
        }
        stream.flush()
    };
    if method != "GET" && method != "HEAD" {
        return respond(
            &mut stream,
            "405 Method Not Allowed",
            "text/plain",
            b"",
            false,
        );
    }
    match resolve(root, target).and_then(|p| std::fs::read(&p).ok().map(|b| (p, b))) {
        Some((path, body)) => respond(
            &mut stream,
            "200 OK",
            content_type(&path),
            &body,
            method == "GET",
        ),
        None => respond(
            &mut stream,
            "404 Not Found",
            "text/plain",
            b"not found",
            method == "GET",
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn requests_cannot_leave_the_root() {
        let root = Path::new("/srv/client");
        assert_eq!(
            resolve(root, "/app.js?v=1"),
            Some(PathBuf::from("/srv/client/app.js"))
        );
        assert_eq!(resolve(root, "/../secret"), None);
        assert_eq!(resolve(root, "/a/../../b"), None);
    }

    #[test]
    fn recognises_websocket_upgrades() {
        let head = |text: &str| Head {
            text: text.to_string(),
            len: text.len() + 4,
        };
        assert!(is_websocket(&head(
            "GET / HTTP/1.1\r\nHost: x\r\nUpgrade: websocket\r\nConnection: Upgrade"
        )));
        assert!(!is_websocket(&head("GET /index.html HTTP/1.1\r\nHost: x")));
    }
}
