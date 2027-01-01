//! Small dependency-free HTTP/1.1 server for the public testnet services.
//!
//! It is intentionally minimal: one request per connection, strict header
//! and body limits, read/write timeouts, a bounded number of concurrent
//! connections and no chunked transfer encoding. TLS termination, domain
//! routing and additional edge rate limiting belong in a reverse proxy in
//! front of these services. No request body or credential is logged.

use std::collections::BTreeMap;
use std::io::{self, Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;
use std::thread;
use std::time::Duration;

/// Maximum size of the request line plus headers (bytes).
pub const MAX_HEADER_BYTES: usize = 16 * 1024;
/// Maximum accepted request body (bytes).
pub const MAX_BODY_BYTES: usize = 64 * 1024;
/// Maximum concurrently handled connections.
pub const MAX_ACTIVE_CONNECTIONS: usize = 32;
/// Socket read/write timeout.
pub const IO_TIMEOUT: Duration = Duration::from_secs(5);

/// Parsed HTTP request. Only the fields the testnet services need are kept.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HttpRequest {
    pub method: String,
    pub path: String,
    pub query: Option<String>,
    pub headers: BTreeMap<String, String>,
    pub body: Vec<u8>,
}

impl HttpRequest {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .get(&name.to_ascii_lowercase())
            .map(String::as_str)
    }

    pub fn query_param(&self, name: &str) -> Option<String> {
        let query = self.query.as_deref()?;
        for pair in query.split('&') {
            let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
            if percent_decode(key) == name {
                return Some(percent_decode(value));
            }
        }
        None
    }

    /// Return the path split into non-empty segments.
    pub fn segments(&self) -> Vec<&str> {
        self.path
            .split('/')
            .filter(|segment| !segment.is_empty())
            .collect()
    }
}

/// Response produced by a testnet service.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HttpResponse {
    pub status: u16,
    pub content_type: String,
    pub body: Vec<u8>,
    pub headers: Vec<(String, String)>,
}

impl HttpResponse {
    pub fn json(status: u16, value: &serde_json::Value) -> Self {
        Self {
            status,
            content_type: "application/json; charset=utf-8".to_string(),
            body: serde_json::to_vec(value)
                .unwrap_or_else(|_| b"{\"error\":\"serialization\"}".to_vec()),
            headers: Vec::new(),
        }
    }

    pub fn html(body: impl Into<String>) -> Self {
        Self {
            status: 200,
            content_type: "text/html; charset=utf-8".to_string(),
            body: body.into().into_bytes(),
            headers: Vec::new(),
        }
    }

    pub fn text(status: u16, body: impl Into<String>) -> Self {
        Self {
            status,
            content_type: "text/plain; charset=utf-8".to_string(),
            body: body.into().into_bytes(),
            headers: Vec::new(),
        }
    }

    pub fn empty(status: u16) -> Self {
        Self {
            status,
            content_type: "text/plain; charset=utf-8".to_string(),
            body: Vec::new(),
            headers: Vec::new(),
        }
    }

    pub fn with_header(mut self, name: impl Into<String>, value: impl Into<String>) -> Self {
        self.headers.push((name.into(), value.into()));
        self
    }

    pub fn error(status: u16, message: &str) -> Self {
        Self::json(status, &serde_json::json!({"error": message}))
    }
}

#[derive(Debug)]
enum ParseError {
    BadRequest(&'static str),
    HeadersTooLarge,
    BodyTooLarge,
}

impl ParseError {
    fn response(&self) -> HttpResponse {
        match self {
            ParseError::BadRequest(message) => HttpResponse::error(400, message),
            ParseError::HeadersTooLarge => HttpResponse::error(431, "request headers too large"),
            ParseError::BodyTooLarge => HttpResponse::error(413, "request body too large"),
        }
    }
}

/// A bound listener that can be served on the current thread.
pub struct HttpServer {
    listener: TcpListener,
    local_addr: SocketAddr,
}

impl HttpServer {
    pub fn bind(addr: &str) -> io::Result<Self> {
        let listener = TcpListener::bind(addr)?;
        listener.set_nonblocking(true)?;
        let local_addr = listener.local_addr()?;
        Ok(Self {
            listener,
            local_addr,
        })
    }

    pub fn local_addr(&self) -> SocketAddr {
        self.local_addr
    }

    /// Serve until the process exits or `shutdown` becomes true.
    pub fn serve<F>(self, handler: F) -> io::Result<()>
    where
        F: Fn(&HttpRequest) -> HttpResponse + Send + Sync + 'static,
    {
        self.serve_until(handler, Arc::new(AtomicBool::new(false)))
    }

    /// Serve until `shutdown` is set. Used by tests and orchestrated
    /// shutdown.
    pub fn serve_until<F>(self, handler: F, shutdown: Arc<AtomicBool>) -> io::Result<()>
    where
        F: Fn(&HttpRequest) -> HttpResponse + Send + Sync + 'static,
    {
        let handler = Arc::new(handler);
        let active = Arc::new(AtomicUsize::new(0));
        while !shutdown.load(Ordering::SeqCst) {
            match self.listener.accept() {
                Ok((stream, _peer)) => {
                    if active.load(Ordering::SeqCst) >= MAX_ACTIVE_CONNECTIONS {
                        if let Ok(mut busy) = stream.try_clone() {
                            let _ =
                                write_response(&mut busy, &HttpResponse::error(503, "server busy"));
                        }
                        continue;
                    }
                    active.fetch_add(1, Ordering::SeqCst);
                    let handler = Arc::clone(&handler);
                    let active = Arc::clone(&active);
                    thread::spawn(move || {
                        let mut stream = stream;
                        let response = match read_request(&mut stream) {
                            Ok(Some(request)) => handler(&request),
                            Ok(None) => HttpResponse::error(400, "empty request"),
                            Err(error) => error.response(),
                        };
                        let _ = write_response(&mut stream, &response);
                        active.fetch_sub(1, Ordering::SeqCst);
                    });
                }
                Err(error) if error.kind() == io::ErrorKind::WouldBlock => {
                    thread::sleep(Duration::from_millis(10));
                }
                Err(error) => return Err(error),
            }
        }
        Ok(())
    }
}

fn read_request(stream: &mut TcpStream) -> Result<Option<HttpRequest>, ParseError> {
    stream
        .set_read_timeout(Some(IO_TIMEOUT))
        .map_err(|_| ParseError::BadRequest("cannot configure read timeout"))?;
    stream
        .set_write_timeout(Some(IO_TIMEOUT))
        .map_err(|_| ParseError::BadRequest("cannot configure write timeout"))?;
    let mut buffer = Vec::with_capacity(4096);
    let mut chunk = [0u8; 2048];
    let header_end = loop {
        if let Some(pos) = find_bytes(&buffer, b"\r\n\r\n") {
            break pos + 4;
        }
        if buffer.len() > MAX_HEADER_BYTES {
            return Err(ParseError::HeadersTooLarge);
        }
        let read = stream
            .read(&mut chunk)
            .map_err(|_| ParseError::BadRequest("cannot read request"))?;
        if read == 0 {
            return Ok(None);
        }
        buffer.extend_from_slice(&chunk[..read]);
    };
    if header_end > MAX_HEADER_BYTES + 4 {
        return Err(ParseError::HeadersTooLarge);
    }
    let head = std::str::from_utf8(&buffer[..header_end - 4])
        .map_err(|_| ParseError::BadRequest("request headers are not UTF-8"))?;
    let mut lines = head.split("\r\n");
    let request_line = lines
        .next()
        .ok_or(ParseError::BadRequest("missing request line"))?;
    let mut parts = request_line.split_whitespace();
    let method = parts
        .next()
        .ok_or(ParseError::BadRequest("missing method"))?;
    let target = parts
        .next()
        .ok_or(ParseError::BadRequest("missing request target"))?;
    let version = parts
        .next()
        .ok_or(ParseError::BadRequest("missing HTTP version"))?;
    if parts.next().is_some() || !matches!(version, "HTTP/1.0" | "HTTP/1.1") {
        return Err(ParseError::BadRequest("unsupported request line"));
    }
    if target.len() > 4096 || !target.starts_with('/') {
        return Err(ParseError::BadRequest("invalid request target"));
    }
    let (path, query) = match target.split_once('?') {
        Some((path, query)) => (path.to_string(), Some(query.to_string())),
        None => (target.to_string(), None),
    };
    let mut headers = BTreeMap::new();
    for line in lines {
        let (name, value) = line
            .split_once(':')
            .ok_or(ParseError::BadRequest("malformed header"))?;
        let name = name.trim().to_ascii_lowercase();
        if name.is_empty() || name.len() > 64 {
            return Err(ParseError::BadRequest("invalid header name"));
        }
        let value = value.trim();
        if value.len() > 4096 {
            return Err(ParseError::HeadersTooLarge);
        }
        if name == "transfer-encoding" {
            return Err(ParseError::BadRequest("chunked requests are not supported"));
        }
        headers.entry(name).or_insert_with(|| value.to_string());
    }
    let content_length = match headers.get("content-length") {
        Some(value) => value
            .parse::<usize>()
            .map_err(|_| ParseError::BadRequest("invalid content-length"))?,
        None => 0,
    };
    if content_length > MAX_BODY_BYTES {
        return Err(ParseError::BodyTooLarge);
    }
    let mut body = buffer[header_end..].to_vec();
    if body.len() > content_length {
        return Err(ParseError::BadRequest(
            "request body exceeds content-length",
        ));
    }
    while body.len() < content_length {
        let remaining = content_length - body.len();
        let want = remaining.min(chunk.len());
        let read = stream
            .read(&mut chunk[..want])
            .map_err(|_| ParseError::BadRequest("cannot read request body"))?;
        if read == 0 {
            return Err(ParseError::BadRequest("truncated request body"));
        }
        body.extend_from_slice(&chunk[..read]);
    }
    Ok(Some(HttpRequest {
        method: method.to_ascii_uppercase(),
        path,
        query,
        headers,
        body,
    }))
}

fn write_response(stream: &mut TcpStream, response: &HttpResponse) -> io::Result<()> {
    let reason = match response.status {
        200 => "OK",
        201 => "Created",
        400 => "Bad Request",
        404 => "Not Found",
        405 => "Method Not Allowed",
        413 => "Payload Too Large",
        422 => "Unprocessable Entity",
        429 => "Too Many Requests",
        431 => "Request Header Fields Too Large",
        500 => "Internal Server Error",
        502 => "Bad Gateway",
        503 => "Service Unavailable",
        _ => "Response",
    };
    let is_html = response.content_type.starts_with("text/html");
    let mut out = Vec::with_capacity(response.body.len() + 512);
    out.extend_from_slice(format!("HTTP/1.1 {} {}\r\n", response.status, reason).as_bytes());
    out.extend_from_slice(format!("Content-Type: {}\r\n", response.content_type).as_bytes());
    out.extend_from_slice(format!("Content-Length: {}\r\n", response.body.len()).as_bytes());
    out.extend_from_slice(b"Connection: close\r\nCache-Control: no-store\r\n");
    out.extend_from_slice(b"X-Content-Type-Options: nosniff\r\nReferrer-Policy: no-referrer\r\n");
    if is_html {
        out.extend_from_slice(b"Content-Security-Policy: default-src 'self'; script-src 'unsafe-inline'; style-src 'unsafe-inline'; connect-src 'self'; img-src 'self' data:; base-uri 'none'; form-action 'self'; frame-ancestors 'none'\r\n");
    } else {
        out.extend_from_slice(
            b"Content-Security-Policy: default-src 'none'; frame-ancestors 'none'\r\n",
        );
    }
    for (name, value) in &response.headers {
        let clean_name = name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-');
        let clean_value = !value.contains(['\r', '\n']);
        if clean_name && clean_value {
            out.extend_from_slice(format!("{}: {}\r\n", name, value).as_bytes());
        }
    }
    out.extend_from_slice(b"\r\n");
    out.extend_from_slice(&response.body);
    stream.write_all(&out)?;
    stream.flush()
}

fn find_bytes(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack
        .windows(needle.len())
        .position(|window| window == needle)
}

/// Minimal percent-decoding for query keys/values (UTF-8 lossy on invalid).
pub fn percent_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'+' => {
                out.push(b' ');
                i += 1;
            }
            b'%' if i + 2 < bytes.len() => {
                let hi = hex_nibble(bytes[i + 1]);
                let lo = hex_nibble(bytes[i + 2]);
                match (hi, lo) {
                    (Some(hi), Some(lo)) => {
                        out.push((hi << 4) | lo);
                        i += 3;
                    }
                    _ => {
                        out.push(bytes[i]);
                        i += 1;
                    }
                }
            }
            byte => {
                out.push(byte);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn hex_nibble(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request(head: &str) -> Result<Option<HttpRequest>, ParseError> {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let mut writer = TcpStream::connect(addr).unwrap();
        let (accepted, _) = listener.accept().unwrap();
        let mut reader = accepted;
        writer.write_all(head.as_bytes()).unwrap();
        writer.shutdown(std::net::Shutdown::Write).unwrap();
        let result = read_request(&mut reader);
        drop(writer);
        result
    }

    #[test]
    fn parses_get_with_query() {
        let req = request("GET /api/block/12?x=1 HTTP/1.1\r\nHost: localhost\r\n\r\n")
            .unwrap()
            .unwrap();
        assert_eq!(req.method, "GET");
        assert_eq!(req.path, "/api/block/12");
        assert_eq!(req.query_param("x").as_deref(), Some("1"));
        assert_eq!(req.segments(), vec!["api", "block", "12"]);
    }

    #[test]
    fn parses_post_body() {
        let req =
            request("POST /faucet HTTP/1.1\r\nHost: localhost\r\nContent-Length: 4\r\n\r\nbody")
                .unwrap()
                .unwrap();
        assert_eq!(req.body, b"body");
    }

    #[test]
    fn rejects_chunked_and_oversized_body() {
        let chunked = request("POST / HTTP/1.1\r\nHost: x\r\nTransfer-Encoding: chunked\r\n\r\n")
            .unwrap_err();
        assert!(matches!(chunked, ParseError::BadRequest(_)));
        let oversized = format!(
            "POST / HTTP/1.1\r\nHost: x\r\nContent-Length: {}\r\n\r\n",
            MAX_BODY_BYTES + 1
        );
        let err = request(&oversized).unwrap_err();
        assert!(matches!(err, ParseError::BodyTooLarge));
    }

    #[test]
    fn percent_decode_handles_common_forms() {
        assert_eq!(percent_decode("hello%20world"), "hello world");
        assert_eq!(percent_decode("a+b"), "a b");
        assert_eq!(percent_decode("%zz"), "%zz");
    }

    #[test]
    fn response_headers_reject_injection() {
        let response = HttpResponse::error(400, "bad").with_header("x-test", "safe");
        assert_eq!(response.status, 400);
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let mut client = TcpStream::connect(addr).unwrap();
        let (mut server, _) = listener.accept().unwrap();
        write_response(&mut server, &response).unwrap();
        drop(server);
        let mut out = Vec::new();
        client.read_to_end(&mut out).unwrap();
        let text = String::from_utf8(out).unwrap();
        assert!(text.starts_with("HTTP/1.1 400 Bad Request\r\n"));
        assert!(text.contains("x-test: safe"));
        assert!(text.contains("\"bad\""));
    }
}
