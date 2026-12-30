//! A deliberately small server-side HTTP/1.1 parser and writer for the local
//! web GUI.
//!
//! Only what the SPA needs is supported: one request per connection, an
//! optional JSON body bounded by [`MAX_BODY_BYTES`], path+query targets and
//! `Connection: close`. Chunked request bodies and pipelining are rejected.
//! There is no static-file lookup: the server only ever returns in-memory
//! assets for a fixed set of routes, so no request can reach the filesystem.

use serde_json::Value;
use std::io::{BufRead, ErrorKind, Write};

/// Maximum accepted request body (2 MiB). Backup import payloads are tiny in
/// practice; anything larger is rejected before it is read.
pub const MAX_BODY_BYTES: usize = 2 * 1024 * 1024;
/// Maximum bytes of the request line, excluding CRLF.
pub const MAX_REQUEST_LINE_BYTES: usize = 8 * 1024;
/// Maximum bytes of a single header line, excluding CRLF.
pub const MAX_HEADER_LINE_BYTES: usize = 8 * 1024;
/// Maximum total bytes of all header lines (excluding the final empty line).
pub const MAX_HEADER_BYTES: usize = 32 * 1024;
/// Maximum number of header fields.
pub const MAX_HEADERS: usize = 100;

pub const MIME_HTML: &str = "text/html; charset=utf-8";
pub const MIME_CSS: &str = "text/css; charset=utf-8";
pub const MIME_JS: &str = "text/javascript; charset=utf-8";
pub const MIME_JSON: &str = "application/json; charset=utf-8";
pub const MIME_SVG: &str = "image/svg+xml; charset=utf-8";
pub const MIME_TEXT: &str = "text/plain; charset=utf-8";

/// The exact Content-Security-Policy required for the embedded SPA. No
/// external origins are ever allowed in any directive.
pub const CONTENT_SECURITY_POLICY: &str = "default-src 'self'; script-src 'self' 'unsafe-inline'; style-src 'self' 'unsafe-inline'; img-src 'self' data:; connect-src 'self'; frame-ancestors 'none'; base-uri 'none'";

/// Protocol-level request errors with a matching HTTP status.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HttpError {
    /// Malformed request line, header, query string or body framing.
    BadRequest(&'static str),
    /// The request line exceeded [`MAX_REQUEST_LINE_BYTES`].
    RequestLineTooLong,
    /// Headers exceeded [`MAX_HEADER_BYTES`] or a header line was too long.
    HeadersTooLarge,
    /// More than [`MAX_HEADERS`] header fields were supplied.
    TooManyHeaders,
    /// Only HTTP/1.0 and HTTP/1.1 are accepted.
    UnsupportedHttpVersion,
    /// The declared body exceeds the configured limit.
    PayloadTooLarge,
    /// `Transfer-Encoding` (chunked bodies) is not supported.
    UnsupportedTransferEncoding,
    /// The connection ended before the declared body was received.
    IncompleteBody,
}

impl HttpError {
    pub fn status(self) -> u16 {
        match self {
            Self::BadRequest(_) => 400,
            Self::RequestLineTooLong | Self::HeadersTooLarge | Self::TooManyHeaders => 431,
            Self::UnsupportedHttpVersion => 505,
            Self::PayloadTooLarge => 413,
            Self::UnsupportedTransferEncoding => 501,
            Self::IncompleteBody => 400,
        }
    }

    pub fn code(self) -> &'static str {
        match self {
            Self::BadRequest(_) => "bad_request",
            Self::RequestLineTooLong => "request_line_too_long",
            Self::HeadersTooLarge => "headers_too_large",
            Self::TooManyHeaders => "too_many_headers",
            Self::UnsupportedHttpVersion => "unsupported_http_version",
            Self::PayloadTooLarge => "payload_too_large",
            Self::UnsupportedTransferEncoding => "unsupported_transfer_encoding",
            Self::IncompleteBody => "incomplete_body",
        }
    }

    pub fn message(self) -> &'static str {
        match self {
            Self::BadRequest(message) => message,
            Self::RequestLineTooLong => "request line is too long",
            Self::HeadersTooLarge => "request headers are too large",
            Self::TooManyHeaders => "too many request headers",
            Self::UnsupportedHttpVersion => "only HTTP/1.0 and HTTP/1.1 are supported",
            Self::PayloadTooLarge => "request body exceeds the 2 MiB limit",
            Self::UnsupportedTransferEncoding => {
                "chunked/transfer-encoded request bodies are not supported"
            }
            Self::IncompleteBody => "request body ended before Content-Length bytes were received",
        }
    }
}

/// Failure while reading a request from the socket.
#[derive(Debug)]
pub enum ReadError {
    /// The peer closed/reset the connection or a socket timeout fired.
    Io(std::io::Error),
    /// The bytes received were not a valid request.
    Http(HttpError),
}

impl From<std::io::Error> for ReadError {
    fn from(err: std::io::Error) -> Self {
        Self::Io(err)
    }
}

/// A fully read HTTP request. Header names are stored lowercase.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Request {
    pub method: String,
    /// Raw request target (path plus optional `?query`).
    pub target: String,
    /// Raw path component (not percent-decoded; routes are fixed strings).
    pub path: String,
    /// Percent-decoded query parameters in order, duplicates preserved.
    pub query: Vec<(String, String)>,
    pub version: String,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl Request {
    /// First header value with this lowercase name.
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(header_name, _)| header_name == name)
            .map(|(_, value)| value.as_str())
    }

    /// Every value of a (lowercase) header name, in order.
    pub fn header_values(&self, name: &str) -> Vec<&str> {
        self.headers
            .iter()
            .filter(|(header_name, _)| header_name == name)
            .map(|(_, value)| value.as_str())
            .collect()
    }

    /// First query parameter value with this exact (case-sensitive) name.
    pub fn query_value(&self, name: &str) -> Option<&str> {
        self.query
            .iter()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.as_str())
    }
}

/// Read one complete request from `reader`.
///
/// Returns `Ok(None)` when the peer closed the connection cleanly before
/// sending anything. The caller is expected to close the connection after
/// writing the response.
pub fn read_request<R: BufRead>(
    reader: &mut R,
    max_body: usize,
) -> Result<Option<Request>, ReadError> {
    let first_line = match read_line(reader, MAX_REQUEST_LINE_BYTES)? {
        LineRead::Eof => return Ok(None),
        LineRead::Incomplete => {
            return Err(ReadError::Http(HttpError::BadRequest(
                "incomplete request line",
            )))
        }
        LineRead::TooLong => return Err(ReadError::Http(HttpError::RequestLineTooLong)),
        LineRead::Line(line) => line,
    };
    let first_line = strip_cr(&first_line);
    if first_line.is_empty() {
        return Err(ReadError::Http(HttpError::BadRequest("empty request line")));
    }
    let text = std::str::from_utf8(first_line)
        .map_err(|_| ReadError::Http(HttpError::BadRequest("request line is not valid UTF-8")))?;
    let mut parts = text.split(' ');
    let (Some(method), Some(target), Some(version), None) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return Err(ReadError::Http(HttpError::BadRequest(
            "malformed request line; expected 'METHOD target HTTP/1.x'",
        )));
    };
    if !is_method(method) {
        return Err(ReadError::Http(HttpError::BadRequest(
            "invalid HTTP method",
        )));
    }
    if version != "HTTP/1.1" && version != "HTTP/1.0" {
        return Err(ReadError::Http(HttpError::UnsupportedHttpVersion));
    }
    if !target.starts_with('/') {
        return Err(ReadError::Http(HttpError::BadRequest(
            "request target must be an origin-form path starting with '/'",
        )));
    }
    if !target
        .bytes()
        .all(|byte| byte.is_ascii_graphic() && byte != b'#')
    {
        return Err(ReadError::Http(HttpError::BadRequest(
            "request target contains unsupported characters",
        )));
    }
    let (path, query_raw) = match target.split_once('?') {
        Some((path, query)) => (path, Some(query)),
        None => (target, None),
    };
    if path.is_empty() {
        return Err(ReadError::Http(HttpError::BadRequest(
            "request path is empty",
        )));
    }
    let query = match query_raw {
        Some(raw) if !raw.is_empty() => parse_query(raw).map_err(ReadError::Http)?,
        _ => Vec::new(),
    };

    let (headers, content_length) = read_headers(reader, max_body)?;

    let mut body = vec![0u8; content_length];
    if content_length > 0 {
        reader.read_exact(&mut body).map_err(|err| {
            if err.kind() == ErrorKind::UnexpectedEof {
                ReadError::Http(HttpError::IncompleteBody)
            } else {
                ReadError::Io(err)
            }
        })?;
    }
    Ok(Some(Request {
        method: method.to_string(),
        target: target.to_string(),
        path: path.to_string(),
        query,
        version: version.to_string(),
        headers,
        body,
    }))
}

fn read_headers<R: BufRead>(
    reader: &mut R,
    max_body: usize,
) -> Result<(Vec<(String, String)>, usize), ReadError> {
    let mut headers: Vec<(String, String)> = Vec::new();
    let mut total = 0usize;
    let mut content_length: Option<usize> = None;
    loop {
        match read_line(reader, MAX_HEADER_LINE_BYTES)? {
            LineRead::Eof | LineRead::Incomplete => {
                return Err(ReadError::Http(HttpError::BadRequest(
                    "incomplete request headers",
                )))
            }
            LineRead::TooLong => return Err(ReadError::Http(HttpError::HeadersTooLarge)),
            LineRead::Line(line) => {
                let line = strip_cr(&line);
                total += line.len() + 2;
                if total > MAX_HEADER_BYTES {
                    return Err(ReadError::Http(HttpError::HeadersTooLarge));
                }
                if line.is_empty() {
                    break;
                }
                if headers.len() >= MAX_HEADERS {
                    return Err(ReadError::Http(HttpError::TooManyHeaders));
                }
                if line[0] == b' ' || line[0] == b'\t' {
                    return Err(ReadError::Http(HttpError::BadRequest(
                        "obsolete header line folding is not supported",
                    )));
                }
                let text = std::str::from_utf8(line).map_err(|_| {
                    ReadError::Http(HttpError::BadRequest("request header is not valid UTF-8"))
                })?;
                let Some((name, value)) = text.split_once(':') else {
                    return Err(ReadError::Http(HttpError::BadRequest(
                        "malformed header line; expected 'Name: value'",
                    )));
                };
                if name.is_empty() || !name.bytes().all(is_tchar) {
                    return Err(ReadError::Http(HttpError::BadRequest(
                        "invalid header name",
                    )));
                }
                let value = value.trim_matches([' ', '\t']);
                if value
                    .bytes()
                    .any(|byte| (byte < 0x20 && byte != b'\t') || byte == 0x7f)
                {
                    return Err(ReadError::Http(HttpError::BadRequest(
                        "invalid control character in header value",
                    )));
                }
                let name = name.to_ascii_lowercase();
                if name == "transfer-encoding" {
                    return Err(ReadError::Http(HttpError::UnsupportedTransferEncoding));
                }
                if name == "content-length" {
                    if value.is_empty() || !value.bytes().all(|byte| byte.is_ascii_digit()) {
                        return Err(ReadError::Http(HttpError::BadRequest(
                            "invalid Content-Length header",
                        )));
                    }
                    let parsed: usize = value
                        .parse()
                        .map_err(|_| ReadError::Http(HttpError::PayloadTooLarge))?;
                    if parsed > max_body {
                        return Err(ReadError::Http(HttpError::PayloadTooLarge));
                    }
                    match content_length {
                        Some(previous) if previous != parsed => {
                            return Err(ReadError::Http(HttpError::BadRequest(
                                "conflicting Content-Length headers",
                            )))
                        }
                        _ => content_length = Some(parsed),
                    }
                }
                headers.push((name, value.to_string()));
            }
        }
    }
    Ok((headers, content_length.unwrap_or(0)))
}

enum LineRead {
    Eof,
    Incomplete,
    TooLong,
    Line(Vec<u8>),
}

/// Read up to and including `\n`. `limit` bounds the line without the LF.
fn read_line<R: BufRead>(reader: &mut R, limit: usize) -> Result<LineRead, std::io::Error> {
    let mut line = Vec::new();
    loop {
        let available = reader.fill_buf()?;
        if available.is_empty() {
            return Ok(if line.is_empty() {
                LineRead::Eof
            } else {
                LineRead::Incomplete
            });
        }
        if let Some(position) = available.iter().position(|byte| *byte == b'\n') {
            if line.len() + position > limit {
                return Ok(LineRead::TooLong);
            }
            line.extend_from_slice(&available[..position]);
            reader.consume(position + 1);
            return Ok(LineRead::Line(line));
        }
        if line.len() + available.len() > limit {
            return Ok(LineRead::TooLong);
        }
        let consumed = available.len();
        line.extend_from_slice(available);
        reader.consume(consumed);
    }
}

fn strip_cr(line: &[u8]) -> &[u8] {
    line.strip_suffix(b"\r").unwrap_or(line)
}

fn is_method(method: &str) -> bool {
    !method.is_empty() && method.len() <= 16 && method.bytes().all(|byte| byte.is_ascii_uppercase())
}

fn is_tchar(byte: u8) -> bool {
    byte.is_ascii_alphanumeric()
        || matches!(
            byte,
            b'!' | b'#'
                | b'$'
                | b'%'
                | b'&'
                | b'\''
                | b'*'
                | b'+'
                | b'-'
                | b'.'
                | b'^'
                | b'_'
                | b'`'
                | b'|'
                | b'~'
        )
}

fn hex_value(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

/// Decode an `application/x-www-form-urlencoded` component (`+` is a space).
/// Returns `None` for malformed escapes or non-UTF-8 output.
fn percent_decode(input: &str) -> Option<String> {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        match bytes[index] {
            b'%' => {
                let high = hex_value(*bytes.get(index + 1)?)?;
                let low = hex_value(*bytes.get(index + 2)?)?;
                out.push((high << 4) | low);
                index += 3;
            }
            b'+' => {
                out.push(b' ');
                index += 1;
            }
            byte => {
                out.push(byte);
                index += 1;
            }
        }
    }
    String::from_utf8(out).ok()
}

fn parse_query(raw: &str) -> Result<Vec<(String, String)>, HttpError> {
    let mut out = Vec::new();
    for pair in raw.split('&') {
        if pair.is_empty() {
            return Err(HttpError::BadRequest("empty query parameter"));
        }
        let (raw_key, raw_value) = pair.split_once('=').unwrap_or((pair, ""));
        let key = percent_decode(raw_key).ok_or(HttpError::BadRequest(
            "invalid percent-encoding in query string",
        ))?;
        let value = percent_decode(raw_value).ok_or(HttpError::BadRequest(
            "invalid percent-encoding in query string",
        ))?;
        if key.is_empty() {
            return Err(HttpError::BadRequest("empty query parameter name"));
        }
        if key.chars().any(char::is_control) || value.chars().any(char::is_control) {
            return Err(HttpError::BadRequest(
                "query parameters must not contain control characters",
            ));
        }
        out.push((key, value));
    }
    Ok(out)
}

/// HTTP response with the security headers attached at render time.
pub type Response = HttpResponse;

/// HTTP response with the security headers attached at render time.
#[derive(Debug, Clone)]
pub struct HttpResponse {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl HttpResponse {
    pub fn new(status: u16) -> Self {
        Self {
            status,
            headers: Vec::new(),
            body: Vec::new(),
        }
    }

    /// JSON response. Serialization failure produces a fixed structured error
    /// instead of panicking.
    pub fn json(status: u16, value: &Value) -> Self {
        let body = serde_json::to_vec(value).unwrap_or_else(|_| {
            br#"{"ok":false,"error":{"code":"serialization_error","message":"response could not be serialized"}}"#.to_vec()
        });
        Self::text(status, MIME_JSON, body)
    }

    pub fn text(status: u16, content_type: &str, body: impl Into<Vec<u8>>) -> Self {
        Self::new(status)
            .header("Content-Type", content_type)
            .body(body)
    }

    pub fn body(mut self, body: impl Into<Vec<u8>>) -> Self {
        self.body = body.into();
        self
    }

    pub fn header(mut self, name: &str, value: impl Into<String>) -> Self {
        self.headers.push((name.to_string(), value.into()));
        self
    }

    /// The complete header list as it appears on the wire: mandatory security
    /// headers first, then caller-supplied extras. Reserved protocol/security
    /// headers cannot be overridden by handlers.
    pub fn effective_headers(&self) -> Vec<(String, String)> {
        let content_type = self
            .headers
            .iter()
            .find(|(name, _)| name.eq_ignore_ascii_case("content-type"))
            .map(|(_, value)| value.clone())
            .unwrap_or_else(|| MIME_TEXT.to_string());
        let mut headers = vec![
            ("Content-Type".to_string(), content_type),
            ("Content-Length".to_string(), self.body.len().to_string()),
            ("Connection".to_string(), "close".to_string()),
            ("Cache-Control".to_string(), "no-store".to_string()),
            (
                "Content-Security-Policy".to_string(),
                CONTENT_SECURITY_POLICY.to_string(),
            ),
            ("X-Content-Type-Options".to_string(), "nosniff".to_string()),
            ("Referrer-Policy".to_string(), "no-referrer".to_string()),
            ("X-Frame-Options".to_string(), "DENY".to_string()),
            (
                "Cross-Origin-Resource-Policy".to_string(),
                "same-origin".to_string(),
            ),
            (
                "Cross-Origin-Opener-Policy".to_string(),
                "same-origin".to_string(),
            ),
            (
                "Permissions-Policy".to_string(),
                "camera=(), microphone=(), geolocation=()".to_string(),
            ),
        ];
        const RESERVED: [&str; 11] = [
            "content-type",
            "content-length",
            "connection",
            "cache-control",
            "content-security-policy",
            "x-content-type-options",
            "referrer-policy",
            "x-frame-options",
            "cross-origin-resource-policy",
            "cross-origin-opener-policy",
            "permissions-policy",
        ];
        for (name, value) in &self.headers {
            let lower = name.to_ascii_lowercase();
            if !RESERVED.contains(&lower.as_str()) {
                headers.push((name.clone(), value.clone()));
            }
        }
        headers
    }

    /// Value of a header as sent on the wire (first match, case-insensitive).
    #[cfg(test)]
    pub fn header_value(&self, name: &str) -> Option<String> {
        self.effective_headers()
            .into_iter()
            .find(|(header_name, _)| header_name.eq_ignore_ascii_case(name))
            .map(|(_, value)| value)
    }

    /// Serialize status line, headers and body.
    pub fn render(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(512 + self.body.len());
        out.extend_from_slice(
            format!(
                "HTTP/1.1 {} {}\r\n",
                self.status,
                reason_phrase(self.status)
            )
            .as_bytes(),
        );
        for (name, value) in self.effective_headers() {
            out.extend_from_slice(name.as_bytes());
            out.extend_from_slice(b": ");
            out.extend_from_slice(value.as_bytes());
            out.extend_from_slice(b"\r\n");
        }
        out.extend_from_slice(b"\r\n");
        out.extend_from_slice(&self.body);
        out
    }
}

/// Send one rendered response and flush it.
pub fn write_response<W: Write>(writer: &mut W, response: &Response) -> std::io::Result<()> {
    writer.write_all(&response.render())?;
    writer.flush()
}

pub fn reason_phrase(status: u16) -> &'static str {
    match status {
        200 => "OK",
        400 => "Bad Request",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        408 => "Request Timeout",
        409 => "Conflict",
        411 => "Length Required",
        413 => "Payload Too Large",
        415 => "Unsupported Media Type",
        431 => "Request Header Fields Too Large",
        500 => "Internal Server Error",
        501 => "Not Implemented",
        502 => "Bad Gateway",
        503 => "Service Unavailable",
        505 => "HTTP Version Not Supported",
        _ => "Error",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    fn parse(raw: &[u8]) -> Result<Option<Request>, ReadError> {
        let mut cursor = Cursor::new(raw.to_vec());
        read_request(&mut cursor, MAX_BODY_BYTES)
    }

    fn parse_ok(raw: &str) -> Request {
        match parse(raw.as_bytes()) {
            Ok(Some(request)) => request,
            other => panic!("expected a request, got {other:?}"),
        }
    }

    fn parse_http_err(raw: &[u8]) -> HttpError {
        match parse(raw) {
            Err(ReadError::Http(err)) => err,
            other => panic!("expected an HTTP error, got {other:?}"),
        }
    }

    const HOST: &str = "Host: 127.0.0.1:4000\r\n";

    #[test]
    fn parses_a_simple_get_and_exposes_headers_and_query() {
        let request = parse_ok(&format!(
            "GET /api/qr?address=kst1abc&amount=1.25&label=Hello%20World+again HTTP/1.1\r\n{HOST}Accept: */*\r\n\r\n"
        ));
        assert_eq!(request.method, "GET");
        assert_eq!(request.path, "/api/qr");
        assert_eq!(request.version, "HTTP/1.1");
        assert!(request.body.is_empty());
        assert_eq!(request.query_value("address"), Some("kst1abc"));
        assert_eq!(request.query_value("amount"), Some("1.25"));
        assert_eq!(request.query_value("label"), Some("Hello World again"));
        assert_eq!(request.query_value("missing"), None);
        assert_eq!(request.header("host"), Some("127.0.0.1:4000"));
        assert_eq!(request.header("accept"), Some("*/*"));
        assert_eq!(request.header_values("accept"), vec!["*/*"]);
        // Header names are normalized to lowercase.
        assert!(request
            .headers
            .iter()
            .all(|(name, _)| name == &name.to_ascii_lowercase()));
    }

    #[test]
    fn parses_post_with_json_body_and_preserves_duplicate_headers() {
        let body = r#"{"name":"main","password":"Secret-Passw0rd!-Long"}"#;
        let raw = format!(
            "POST /api/wallets/create HTTP/1.1\r\n{HOST}Content-Type: application/json; charset=utf-8\r\nContent-Length: {}\r\nX-Test: one\r\nX-Test: two\r\n\r\n{body}",
            body.len()
        );
        let request = parse_ok(&raw);
        assert_eq!(request.method, "POST");
        assert_eq!(request.path, "/api/wallets/create");
        assert_eq!(
            request.header("content-type"),
            Some("application/json; charset=utf-8")
        );
        assert_eq!(request.header_values("x-test"), vec!["one", "two"]);
        assert_eq!(request.body, body.as_bytes());
    }

    #[test]
    fn empty_body_and_missing_query_are_fine() {
        let request = parse_ok(&format!("GET / HTTP/1.0\r\n{HOST}\r\n"));
        assert_eq!(request.version, "HTTP/1.0");
        assert_eq!(request.path, "/");
        assert!(request.query.is_empty());
        assert!(request.body.is_empty());
    }

    #[test]
    fn clean_eof_returns_none_but_partial_input_is_bad_request() {
        assert!(matches!(parse(b""), Ok(None)));
        assert!(matches!(
            parse(b"GET / HTTP/1.1\r\n"),
            Err(ReadError::Http(HttpError::BadRequest(_)))
        ));
        assert!(matches!(
            parse(b"GET / HTTP/1.1\r\nHost: x\r\n"),
            Err(ReadError::Http(HttpError::BadRequest(_)))
        ));
    }

    #[test]
    fn rejects_malformed_or_unsupported_request_lines() {
        for raw in [
            "GET /\r\n\r\n",
            "get / HTTP/1.1\r\nHost: x\r\n\r\n",
            "GET  / HTTP/1.1\r\nHost: x\r\n\r\n",
            "GET / HTTP/1.1 extra\r\nHost: x\r\n\r\n",
            "GET / HTTP/2.0\r\nHost: x\r\n\r\n",
            "GET / HTTP/0.9\r\nHost: x\r\n\r\n",
            "GET http://evil.example/ HTTP/1.1\r\nHost: x\r\n\r\n",
            "GET /#frag HTTP/1.1\r\nHost: x\r\n\r\n",
            "GET /with space HTTP/1.1\r\nHost: x\r\n\r\n",
            "GE T / HTTP/1.1\r\nHost: x\r\n\r\n",
            "GET / HTTP/1.1\r\nHost: x\r\nBad Header\r\n\r\n",
            "GET / HTTP/1.1\r\nHost: x\r\n: empty-name\r\n\r\n",
            "GET / HTTP/1.1\r\nHost: x\r\n folded: yes\r\n\r\n",
            "GET /?a=%ZZ HTTP/1.1\r\nHost: x\r\n\r\n",
            "GET /?a=%2 HTTP/1.1\r\nHost: x\r\n\r\n",
            "GET /?=value HTTP/1.1\r\nHost: x\r\n\r\n",
            "GET /?a=1&&b=2 HTTP/1.1\r\nHost: x\r\n\r\n",
            "GET /?a=%00 HTTP/1.1\r\nHost: x\r\n\r\n",
        ] {
            match parse(raw.as_bytes()) {
                Err(ReadError::Http(HttpError::BadRequest(_))) => {}
                Err(ReadError::Http(HttpError::UnsupportedHttpVersion))
                    if raw.contains("HTTP/2") || raw.contains("HTTP/0.9") => {}
                other => panic!("{raw:?} should be a bad request, got {other:?}"),
            }
        }
    }

    #[test]
    fn enforces_request_line_and_header_limits() {
        let long_target = "a".repeat(MAX_REQUEST_LINE_BYTES + 10);
        let raw = format!("GET /{long_target} HTTP/1.1\r\n{HOST}\r\n");
        assert_eq!(
            parse_http_err(raw.as_bytes()),
            HttpError::RequestLineTooLong
        );

        let long_header = format!("X-Long: {}\r\n", "b".repeat(MAX_HEADER_LINE_BYTES + 1));
        let raw = format!("GET / HTTP/1.1\r\n{HOST}{long_header}\r\n");
        assert_eq!(parse_http_err(raw.as_bytes()), HttpError::HeadersTooLarge);

        let mut many = String::from("GET / HTTP/1.1\r\n");
        for index in 0..=MAX_HEADERS {
            many.push_str(&format!("X-{index}: v\r\n"));
        }
        many.push_str("\r\n");
        assert_eq!(parse_http_err(many.as_bytes()), HttpError::TooManyHeaders);

        // Total header size limit with under-limit individual lines.
        let mut total = String::from("GET / HTTP/1.1\r\n");
        for _ in 0..9 {
            total.push_str(&format!("X-Pad: {}\r\n", "c".repeat(4000)));
        }
        total.push_str("\r\n");
        assert_eq!(parse_http_err(total.as_bytes()), HttpError::HeadersTooLarge);
    }

    #[test]
    fn enforces_body_limits_before_reading_and_detects_truncation() {
        let oversized = format!(
            "POST /api/x HTTP/1.1\r\n{HOST}Content-Length: {}\r\n\r\n",
            MAX_BODY_BYTES + 1
        );
        assert_eq!(
            parse_http_err(oversized.as_bytes()),
            HttpError::PayloadTooLarge
        );

        // A custom (small) limit is honoured before the body is read.
        let mut cursor =
            Cursor::new(b"POST /api/x HTTP/1.1\r\nContent-Length: 5\r\n\r\nhello".to_vec());
        assert!(matches!(
            read_request(&mut cursor, 4),
            Err(ReadError::Http(HttpError::PayloadTooLarge))
        ));

        // The exact limit (boundary value) is accepted.
        let mut cursor =
            Cursor::new(b"POST /api/x HTTP/1.1\r\nContent-Length: 4\r\n\r\nhell".to_vec());
        let request = read_request(&mut cursor, 4).unwrap().unwrap();
        assert_eq!(request.body, b"hell");

        // Declared 10 bytes, only 3 supplied.
        let truncated = format!("POST /api/x HTTP/1.1\r\n{HOST}Content-Length: 10\r\n\r\nabc");
        assert_eq!(
            parse_http_err(truncated.as_bytes()),
            HttpError::IncompleteBody
        );
    }

    #[test]
    fn accepts_a_body_at_the_2mib_limit() {
        // Declared length only: the parser rejects >2 MiB before reading, so
        // this test does not need to allocate or transfer a huge body.
        let at_limit =
            format!("POST /api/x HTTP/1.1\r\n{HOST}Content-Length: {MAX_BODY_BYTES}\r\n\r\n");
        // EOF arrives immediately, which proves the length passed the limit
        // check and failed only when the body was read.
        assert_eq!(
            parse_http_err(at_limit.as_bytes()),
            HttpError::IncompleteBody
        );
    }

    #[test]
    fn rejects_bad_body_framing_headers() {
        for headers in [
            "Content-Length: abc\r\n",
            "Content-Length: -1\r\n",
            "Content-Length: +5\r\n",
            "Content-Length: 5\r\nContent-Length: 6\r\n",
            "Content-Length: \r\n",
        ] {
            let raw = format!("POST /api/x HTTP/1.1\r\n{HOST}{headers}\r\nhello");
            assert!(
                matches!(
                    parse(raw.as_bytes()),
                    Err(ReadError::Http(HttpError::BadRequest(_)))
                ),
                "{headers:?} must be rejected"
            );
        }
        let chunked =
            format!("POST /api/x HTTP/1.1\r\n{HOST}Transfer-Encoding: chunked\r\n\r\n0\r\n\r\n");
        assert_eq!(
            parse_http_err(chunked.as_bytes()),
            HttpError::UnsupportedTransferEncoding
        );
        // Same-length duplicate Content-Length is tolerated (RFC 7230).
        let duplicate = format!(
            "POST /api/x HTTP/1.1\r\n{HOST}Content-Length: 2\r\nContent-Length: 2\r\n\r\nok"
        );
        assert_eq!(parse_ok(&duplicate).body, b"ok");
        // Control characters in header values are rejected.
        let raw = format!("GET / HTTP/1.1\r\n{HOST}X-Test: a\u{0001}b\r\n\r\n");
        assert!(matches!(
            parse(raw.as_bytes()),
            Err(ReadError::Http(HttpError::BadRequest(_)))
        ));
    }

    #[test]
    fn query_decoding_handles_utf8_plus_and_percent_escapes() {
        let request = parse_ok(&format!(
            "GET /api/qr?label=%D0%BF%D1%80%D0%B8%D0%B2%D0%B5%D1%82+%D0%BC%D0%B8%D1%80&uri=kostacon%3Akst1abc%3Famount%3D1&flag HTTP/1.1\r\n{HOST}\r\n"
        ));
        assert_eq!(request.query_value("label"), Some("привет мир"));
        assert_eq!(
            request.query_value("uri"),
            Some("kostacon:kst1abc?amount=1")
        );
        assert_eq!(request.query_value("flag"), Some(""));
        assert_eq!(request.query.len(), 3);
    }

    #[test]
    fn http_errors_map_to_proper_statuses() {
        assert_eq!(HttpError::BadRequest("x").status(), 400);
        assert_eq!(HttpError::RequestLineTooLong.status(), 431);
        assert_eq!(HttpError::HeadersTooLarge.status(), 431);
        assert_eq!(HttpError::TooManyHeaders.status(), 431);
        assert_eq!(HttpError::UnsupportedHttpVersion.status(), 505);
        assert_eq!(HttpError::PayloadTooLarge.status(), 413);
        assert_eq!(HttpError::UnsupportedTransferEncoding.status(), 501);
        assert_eq!(HttpError::IncompleteBody.status(), 400);
        for error in [
            HttpError::BadRequest("x"),
            HttpError::RequestLineTooLong,
            HttpError::HeadersTooLarge,
            HttpError::TooManyHeaders,
            HttpError::UnsupportedHttpVersion,
            HttpError::PayloadTooLarge,
            HttpError::UnsupportedTransferEncoding,
            HttpError::IncompleteBody,
        ] {
            assert!(!error.code().is_empty());
            assert!(!error.message().is_empty());
        }
    }

    #[test]
    fn mime_types_are_explicit_and_textual() {
        assert_eq!(MIME_HTML, "text/html; charset=utf-8");
        assert_eq!(MIME_CSS, "text/css; charset=utf-8");
        assert_eq!(MIME_JS, "text/javascript; charset=utf-8");
        assert_eq!(MIME_JSON, "application/json; charset=utf-8");
        assert_eq!(MIME_SVG, "image/svg+xml; charset=utf-8");
        assert!(MIME_TEXT.starts_with("text/plain"));
    }

    #[test]
    fn json_response_carries_security_headers_and_no_cors() {
        let response = Response::json(200, &serde_json::json!({"ok": true}));
        assert_eq!(
            response.header_value("Content-Type").as_deref(),
            Some(MIME_JSON)
        );
        assert_eq!(
            response.header_value("Cache-Control").as_deref(),
            Some("no-store")
        );
        assert_eq!(
            response.header_value("Content-Security-Policy").as_deref(),
            Some(CONTENT_SECURITY_POLICY)
        );
        let headers = response.effective_headers();
        let lookup = |name: &str| {
            headers
                .iter()
                .find(|(header, _)| header.eq_ignore_ascii_case(name))
                .map(|(_, value)| value.as_str())
        };
        assert_eq!(lookup("X-Content-Type-Options"), Some("nosniff"));
        assert_eq!(lookup("Referrer-Policy"), Some("no-referrer"));
        assert_eq!(lookup("X-Frame-Options"), Some("DENY"));
        assert_eq!(lookup("Connection"), Some("close"));
        assert!(lookup("Access-Control-Allow-Origin").is_none());
        assert!(lookup("Access-Control-Allow-Credentials").is_none());
        assert_eq!(
            lookup("Content-Length").map(str::to_string),
            Some(response.body.len().to_string())
        );
        // The rendered wire format has a proper status line and CRLF framing.
        let rendered = String::from_utf8(response.render()).unwrap();
        assert!(rendered.starts_with("HTTP/1.1 200 OK\r\n"));
        assert!(rendered.ends_with("\r\n\r\n{\"ok\":true}"));
    }

    #[test]
    fn handlers_can_add_allow_but_cannot_override_reserved_headers() {
        let response = Response::json(405, &serde_json::json!({"ok": false}))
            .header("Allow", "GET")
            .header("Cache-Control", "public, max-age=9999");
        assert_eq!(response.header_value("Allow").as_deref(), Some("GET"));
        // Cache-Control is reserved: the forced no-store value wins.
        assert_eq!(
            response.header_value("Cache-Control").as_deref(),
            Some("no-store")
        );
        let cache_control_headers = response
            .effective_headers()
            .into_iter()
            .filter(|(name, _)| name.eq_ignore_ascii_case("cache-control"))
            .count();
        assert_eq!(cache_control_headers, 1);
        // The server itself never emits CORS headers.
        assert!(response
            .effective_headers()
            .iter()
            .all(|(name, _)| !name.to_ascii_lowercase().starts_with("access-control-")));
    }

    #[test]
    fn reason_phrases_and_status_defaults_are_defined() {
        for (status, phrase) in [
            (200, "OK"),
            (400, "Bad Request"),
            (401, "Unauthorized"),
            (403, "Forbidden"),
            (404, "Not Found"),
            (405, "Method Not Allowed"),
            (409, "Conflict"),
            (413, "Payload Too Large"),
            (415, "Unsupported Media Type"),
            (431, "Request Header Fields Too Large"),
            (500, "Internal Server Error"),
            (502, "Bad Gateway"),
            (505, "HTTP Version Not Supported"),
        ] {
            assert_eq!(reason_phrase(status), phrase);
        }
        let unknown = Response::new(599);
        assert!(String::from_utf8(unknown.render())
            .unwrap()
            .starts_with("HTTP/1.1 599 Error\r\n"));
    }
}
