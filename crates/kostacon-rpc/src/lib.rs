//! Minimal JSON-RPC 2.0 server over HTTP/1.1 (std::net only).
//!
//! The transport is deliberately independent from the node: any type
//! implementing [`RpcBackend`] can be served. The node implements `call` by
//! dispatching to its service methods and formatting privacy-safe public JSON.
//!
//! ## Endpoints
//! * `POST /` — single or batch JSON-RPC 2.0 request/response.
//! * `GET /health` — liveness JSON (`{"status":"ok",...}`); HTTP 503 when the
//!   backend reports an unhealthy state (for example a finality-halt).
//! * `GET /metrics` — Prometheus text exposition format (0.0.4).
//! * `OPTIONS /` — CORS preflight.
//!
//! ## API versioning (v0.2.0)
//! * The server speaks [`RPC_API_VERSION`] (`2`).
//! * Clients may send `X-KoStacon-API-Version: 2`; any other value is rejected
//!   with HTTP 400 and JSON-RPC error `-32600` that names the unsupported
//!   version. Omitting the header defaults to the current version.
//! * A request may also carry an `"api_version": 2` member; a different value
//!   is rejected with JSON-RPC error `-32600`.
//!
//! ## Authentication
//! With [`RpcConfig::auth_token`] set, every `POST /` and `GET /metrics`
//! request must carry `Authorization: Bearer <token>`. Missing or wrong tokens
//! receive HTTP 401 with JSON-RPC error `-32001` and a `WWW-Authenticate`
//! header. `GET /health` remains unauthenticated so orchestrators can probe
//! liveness. Token comparison is constant-time.
//!
//! Requests are capped at 32 MiB (transactions carry ~kilobyte Bulletproofs
//! and P2P is separate).

use serde_json::{json, Map, Value};
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use std::time::Duration;

pub const MAX_REQUEST_BYTES: usize = 32 * 1024 * 1024;
pub const MAX_HEADER_BYTES: usize = 64 * 1024;
/// KoStacon JSON-RPC API version implemented by this crate.
pub const RPC_API_VERSION: u32 = 2;
pub const API_VERSION_HEADER: &str = "x-kostacon-api-version";
pub const AUTH_HEADER: &str = "authorization";

/// Server configuration. `Default` has authentication disabled (use only on
/// loopback or trusted networks; production nodes should set `auth_token`).
#[derive(Clone, Debug, Default)]
pub struct RpcConfig {
    /// Bearer token required for `POST /` and `GET /metrics`.
    pub auth_token: Option<String>,
}

#[derive(Clone, Debug)]
pub struct RpcError {
    pub code: i32,
    pub message: String,
    pub data: Option<Value>,
}

impl RpcError {
    pub fn new(code: i32, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
            data: None,
        }
    }

    pub fn server(message: impl Into<String>) -> Self {
        Self::new(-32000, message)
    }

    pub fn invalid_params(message: impl Into<String>) -> Self {
        Self::new(-32602, message)
    }

    pub fn method_not_found(method: &str) -> Self {
        Self::new(-32601, format!("method not found: {method}"))
    }

    pub fn to_json(&self) -> Value {
        let mut obj = Map::new();
        obj.insert("code".into(), json!(self.code));
        obj.insert("message".into(), json!(self.message));
        if let Some(data) = &self.data {
            obj.insert("data".into(), data.clone());
        }
        Value::Object(obj)
    }
}

pub trait RpcBackend: Send + Sync {
    fn call(&self, method: &str, params: Value) -> Result<Value, RpcError>;

    /// Liveness for `GET /health` / `gethealth`. Returns `(healthy, body)`.
    /// Default: healthy with `{"status":"ok"}`.
    fn health(&self) -> (bool, Value) {
        (true, json!({"status": "ok"}))
    }

    /// Prometheus text exposition for `GET /metrics` / `getmetrics`.
    fn metrics(&self) -> String {
        String::new()
    }
}

pub struct RpcServer {
    addr: SocketAddr,
    shutdown: Arc<AtomicBool>,
    join: Option<JoinHandle<()>>,
}

impl RpcServer {
    /// Start an unauthenticated server (backwards-compatible constructor).
    pub fn start(addr: &str, backend: Arc<dyn RpcBackend>) -> Result<Self, String> {
        Self::start_with_config(addr, backend, RpcConfig::default())
    }

    /// Start a server with API token authentication and other transport options.
    pub fn start_with_config(
        addr: &str,
        backend: Arc<dyn RpcBackend>,
        config: RpcConfig,
    ) -> Result<Self, String> {
        if let Some(t) = &config.auth_token {
            if t.is_empty() {
                return Err("RPC auth token must not be empty".into());
            }
        }
        let listener = TcpListener::bind(addr).map_err(|e| format!("bind RPC {addr}: {e}"))?;
        let local = listener.local_addr().map_err(|e| e.to_string())?;
        listener.set_nonblocking(true).map_err(|e| e.to_string())?;
        let shutdown = Arc::new(AtomicBool::new(false));
        let shutdown_thread = shutdown.clone();
        let join = thread::spawn(move || loop {
            if shutdown_thread.load(Ordering::SeqCst) {
                break;
            }
            match listener.accept() {
                Ok((stream, _peer)) => {
                    let backend = backend.clone();
                    let config = config.clone();
                    thread::spawn(move || {
                        let _ = handle_connection(stream, backend, config);
                    });
                }
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    thread::sleep(Duration::from_millis(10));
                }
                Err(_) => break,
            }
        });
        Ok(Self {
            addr: local,
            shutdown,
            join: Some(join),
        })
    }

    pub fn local_addr(&self) -> SocketAddr {
        self.addr
    }

    pub fn url(&self) -> String {
        format!("http://{}/", self.addr)
    }
}

impl Drop for RpcServer {
    fn drop(&mut self) {
        self.shutdown.store(true, Ordering::SeqCst);
        if let Some(join) = self.join.take() {
            let _ = join.join();
        }
    }
}

fn jsonrpc_error_response(code: i32, message: impl Into<String>) -> Vec<u8> {
    serde_json::to_vec(&json!({
        "jsonrpc": "2.0",
        "id": null,
        "error": {"code": code, "message": message.into()}
    }))
    .unwrap_or_else(|_| b"{}".to_vec())
}

/// Constant-time byte comparison for authentication tokens.
fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (x, y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

fn authorized(headers: &[(String, String)], config: &RpcConfig) -> bool {
    let Some(expected) = &config.auth_token else {
        return true;
    };
    let provided = headers
        .iter()
        .find(|(k, _)| k == AUTH_HEADER)
        .map(|(_, v)| v.as_str())
        .unwrap_or("");
    let Some(token) = provided.strip_prefix("Bearer ") else {
        return false;
    };
    constant_time_eq(token.as_bytes(), expected.as_bytes())
}

fn handle_connection(
    mut stream: TcpStream,
    backend: Arc<dyn RpcBackend>,
    config: RpcConfig,
) -> std::io::Result<()> {
    stream.set_read_timeout(Some(Duration::from_secs(15)))?;
    stream.set_write_timeout(Some(Duration::from_secs(30)))?;

    let mut buf: Vec<u8> = Vec::with_capacity(4096);
    let mut tmp = [0u8; 4096];
    let header_end;
    loop {
        if let Some(pos) = find_subslice(&buf, b"\r\n\r\n") {
            header_end = pos + 4;
            break;
        }
        if buf.len() > MAX_HEADER_BYTES {
            return write_http(
                &mut stream,
                431,
                "text/plain",
                b"request headers too large",
                &[],
            );
        }
        let n = stream.read(&mut tmp)?;
        if n == 0 {
            return Ok(());
        }
        buf.extend_from_slice(&tmp[..n]);
    }

    let header_text = String::from_utf8_lossy(&buf[..header_end - 4]).to_string();
    let mut lines = header_text.split("\r\n");
    let request_line = lines.next().unwrap_or("");
    let mut parts = request_line.split_whitespace();
    let method = parts.next().unwrap_or("");
    let path = parts.next().unwrap_or("/");
    let path = path.split('?').next().unwrap_or("/");
    let mut content_length: usize = 0;
    let mut headers: Vec<(String, String)> = Vec::new();
    for line in lines {
        if let Some((k, v)) = line.split_once(':') {
            let key = k.trim().to_ascii_lowercase();
            let value = v.trim().to_string();
            if key == "content-length" {
                content_length = value.parse::<usize>().unwrap_or(usize::MAX);
            }
            headers.push((key, value));
        }
    }
    let header_value = |name: &str| -> Option<&str> {
        headers
            .iter()
            .find(|(k, _)| k == name)
            .map(|(_, v)| v.as_str())
    };

    if method == "OPTIONS" {
        return write_cors_preflight(&mut stream);
    }
    if method == "GET" {
        if path == "/health" {
            let (ok, body) = backend.health();
            let payload = serde_json::to_vec(&body).unwrap_or_else(|_| b"{}".to_vec());
            return write_http(
                &mut stream,
                if ok { 200 } else { 503 },
                "application/json",
                &payload,
                &[],
            );
        }
        if path == "/metrics" {
            if !authorized(&headers, &config) {
                return write_unauthorized(&mut stream);
            }
            let body = backend.metrics();
            return write_http(
                &mut stream,
                200,
                "text/plain; version=0.0.4; charset=utf-8",
                body.as_bytes(),
                &[],
            );
        }
        return write_http(
            &mut stream,
            200,
            "text/plain",
            b"KoStacon JSON-RPC 2.0: POST / ; GET /health ; GET /metrics",
            &[],
        );
    }
    if method != "POST" {
        return write_http(&mut stream, 405, "text/plain", b"method not allowed", &[]);
    }
    if path != "/" {
        return write_http(
            &mut stream,
            404,
            "text/plain",
            b"not found: use POST /",
            &[],
        );
    }
    if !authorized(&headers, &config) {
        return write_unauthorized(&mut stream);
    }
    // API version negotiation via HTTP header (absent = current version).
    if let Some(v) = header_value(API_VERSION_HEADER) {
        let trimmed = v.trim();
        if trimmed != RPC_API_VERSION.to_string() {
            let payload = jsonrpc_error_response(
                -32600,
                format!(
                    "unsupported API version '{trimmed}'; this server implements KoStacon RPC API version {RPC_API_VERSION}"
                ),
            );
            return write_http(&mut stream, 400, "application/json", &payload, &[]);
        }
    }
    if content_length == usize::MAX || content_length > MAX_REQUEST_BYTES {
        return write_http(&mut stream, 413, "text/plain", b"request too large", &[]);
    }

    let mut body = buf[header_end..].to_vec();
    while body.len() < content_length {
        let need = (content_length - body.len()).min(tmp.len());
        let n = stream.read(&mut tmp[..need])?;
        if n == 0 {
            break;
        }
        body.extend_from_slice(&tmp[..n]);
    }
    body.truncate(content_length);

    let response = match serde_json::from_slice::<Value>(&body) {
        Ok(value) => process_json(&backend, value),
        Err(e) => json!({
            "jsonrpc": "2.0",
            "id": null,
            "error": {"code": -32700, "message": format!("parse error: {e}")}
        }),
    };
    let payload = serde_json::to_vec(&response).unwrap_or_else(|_| b"{}".to_vec());
    write_http(&mut stream, 200, "application/json", &payload, &[])
}

fn write_unauthorized(stream: &mut TcpStream) -> std::io::Result<()> {
    let payload = jsonrpc_error_response(
        -32001,
        "unauthorized: missing or invalid bearer token (Authorization: Bearer <token>)",
    );
    write_http(
        stream,
        401,
        "application/json",
        &payload,
        &[("WWW-Authenticate", "Bearer realm=\"kostacon-rpc\"")],
    )
}

/// Blocking JSON-RPC client helper used by tests, operator scripts and
/// multi-process demos. Sends one request over HTTP/1.1 and returns the full
/// JSON-RPC response object (`result` or `error`).
pub fn call_http_raw(url: &str, method: &str, params: Value) -> Result<Value, String> {
    call_http_raw_with_token(url, method, params, None)
}

/// Like [`call_http_raw`] with an optional bearer token.
pub fn call_http_raw_with_token(
    url: &str,
    method: &str,
    params: Value,
    token: Option<&str>,
) -> Result<Value, String> {
    let body = serde_json::json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": method,
        "params": params,
    })
    .to_string();
    let addr = url
        .strip_prefix("http://")
        .unwrap_or(url)
        .trim_end_matches('/');
    let mut stream = TcpStream::connect(addr).map_err(|e| format!("connect RPC {addr}: {e}"))?;
    stream
        .set_read_timeout(Some(Duration::from_secs(180)))
        .map_err(|e| e.to_string())?;
    stream
        .set_write_timeout(Some(Duration::from_secs(30)))
        .map_err(|e| e.to_string())?;
    let auth_line = match token {
        Some(t) => format!("Authorization: Bearer {t}\r\n"),
        None => String::new(),
    };
    let req = format!(
        "POST / HTTP/1.1\r\nHost: {addr}\r\nContent-Type: application/json\r\n{auth_line}Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    stream
        .write_all(req.as_bytes())
        .map_err(|e| format!("write RPC request: {e}"))?;
    stream.flush().map_err(|e| e.to_string())?;
    let mut resp = Vec::new();
    stream
        .read_to_end(&mut resp)
        .map_err(|e| format!("read RPC response: {e}"))?;
    let text = String::from_utf8_lossy(&resp);
    let (head, payload) = text
        .split_once("\r\n\r\n")
        .ok_or_else(|| format!("malformed HTTP response: {}", head_preview(&text)))?;
    let status = head.lines().next().unwrap_or("");
    if !status.contains(" 200 ") {
        // 401 (auth) and 400 (API version) still carry a JSON-RPC error
        // object; surface it so clients can inspect the error code instead of
        // only seeing an HTTP failure.
        if let Ok(value) = serde_json::from_str::<Value>(payload) {
            if value.get("error").is_some() {
                return Ok(value);
            }
        }
        return Err(format!("HTTP error: {status}: {}", payload.trim()));
    }
    serde_json::from_str(payload).map_err(|e| format!("invalid JSON-RPC response: {e}"))
}

/// Send a request and unwrap `result`, returning the error message for JSON-RPC
/// errors.
pub fn call_http(url: &str, method: &str, params: Value) -> Result<Value, String> {
    call_http_with_token(url, method, params, None)
}

/// Like [`call_http`] with an optional bearer token.
pub fn call_http_with_token(
    url: &str,
    method: &str,
    params: Value,
    token: Option<&str>,
) -> Result<Value, String> {
    let response = call_http_raw_with_token(url, method, params, token)?;
    if let Some(err) = response.get("error") {
        return Err(format!(
            "RPC error {}: {}",
            err.get("code").and_then(|v| v.as_i64()).unwrap_or(0),
            err.get("message")
                .and_then(|v| v.as_str())
                .unwrap_or("unknown error")
        ));
    }
    Ok(response.get("result").cloned().unwrap_or(Value::Null))
}

fn head_preview(text: &str) -> String {
    text.chars().take(160).collect()
}

fn find_subslice(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() || haystack.len() < needle.len() {
        return None;
    }
    haystack.windows(needle.len()).position(|w| w == needle)
}

fn check_request_api_version(obj: &Map<String, Value>) -> Result<(), String> {
    let Some(v) = obj.get("api_version") else {
        return Ok(());
    };
    let matches = match v {
        Value::Number(n) => n.as_u64() == Some(RPC_API_VERSION as u64),
        Value::String(s) => s.trim() == RPC_API_VERSION.to_string(),
        _ => false,
    };
    if matches {
        Ok(())
    } else {
        Err(format!(
            "unsupported API version {v}; this server implements KoStacon RPC API version {RPC_API_VERSION}"
        ))
    }
}

fn process_json(backend: &Arc<dyn RpcBackend>, value: Value) -> Value {
    match value {
        Value::Array(items) => {
            if items.is_empty() {
                return json!({
                    "jsonrpc": "2.0", "id": null,
                    "error": {"code": -32600, "message": "invalid request: empty batch"}
                });
            }
            let responses: Vec<Value> = items
                .into_iter()
                .map(|item| process_single(backend, item))
                .filter(|v| !v.is_null())
                .collect();
            if responses.is_empty() {
                Value::Null
            } else {
                Value::Array(responses)
            }
        }
        other => process_single(backend, other),
    }
}

fn process_single(backend: &Arc<dyn RpcBackend>, req: Value) -> Value {
    let Value::Object(obj) = req else {
        return json!({
            "jsonrpc": "2.0", "id": null,
            "error": {"code": -32600, "message": "invalid request: expected object"}
        });
    };
    let id = obj.get("id").cloned().unwrap_or(Value::Null);
    let is_notification = !obj.contains_key("id");
    let jsonrpc = obj.get("jsonrpc").and_then(|v| v.as_str()).unwrap_or("");
    if jsonrpc != "2.0" {
        return json!({
            "jsonrpc": "2.0", "id": id,
            "error": {"code": -32600, "message": "invalid request: jsonrpc must be '2.0'"}
        });
    }
    if let Err(msg) = check_request_api_version(&obj) {
        return json!({
            "jsonrpc": "2.0", "id": id,
            "error": {"code": -32600, "message": msg}
        });
    }
    let Some(method) = obj.get("method").and_then(|v| v.as_str()) else {
        return json!({
            "jsonrpc": "2.0", "id": id,
            "error": {"code": -32600, "message": "invalid request: method must be a string"}
        });
    };
    let params = obj.get("params").cloned().unwrap_or(Value::Null);
    let outcome = backend.call(method, params);
    if is_notification {
        return Value::Null;
    }
    match outcome {
        Ok(result) => json!({"jsonrpc": "2.0", "id": id, "result": result}),
        Err(err) => json!({"jsonrpc": "2.0", "id": id, "error": err.to_json()}),
    }
}

fn write_http(
    stream: &mut TcpStream,
    status: u16,
    content_type: &str,
    body: &[u8],
    extra_headers: &[(&str, &str)],
) -> std::io::Result<()> {
    let reason = match status {
        200 => "OK",
        204 => "No Content",
        400 => "Bad Request",
        401 => "Unauthorized",
        404 => "Not Found",
        405 => "Method Not Allowed",
        413 => "Payload Too Large",
        431 => "Request Header Fields Too Large",
        503 => "Service Unavailable",
        _ => "Error",
    };
    let mut headers = format!(
        "HTTP/1.1 {status} {reason}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nAccess-Control-Allow-Origin: *\r\nAccess-Control-Allow-Headers: content-type, authorization, {API_VERSION_HEADER}\r\nAccess-Control-Allow-Methods: POST, GET, OPTIONS\r\nConnection: close\r\n",
        body.len()
    );
    for (k, v) in extra_headers {
        headers.push_str(&format!("{k}: {v}\r\n"));
    }
    headers.push_str("\r\n");
    stream.write_all(headers.as_bytes())?;
    stream.write_all(body)?;
    stream.flush()
}

fn write_cors_preflight(stream: &mut TcpStream) -> std::io::Result<()> {
    let headers = format!(
        "HTTP/1.1 204 No Content\r\nAccess-Control-Allow-Origin: *\r\nAccess-Control-Allow-Headers: content-type, authorization, {API_VERSION_HEADER}\r\nAccess-Control-Allow-Methods: POST, GET, OPTIONS\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
    );
    stream.write_all(headers.as_bytes())?;
    stream.flush()
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Echo;
    impl RpcBackend for Echo {
        fn call(&self, method: &str, params: Value) -> Result<Value, RpcError> {
            match method {
                "echo" => Ok(params),
                "fail" => Err(RpcError::server("boom")),
                _ => Err(RpcError::method_not_found(method)),
            }
        }

        fn health(&self) -> (bool, Value) {
            (true, json!({"status": "ok", "component": "echo"}))
        }

        fn metrics(&self) -> String {
            "echo_up 1\n".into()
        }
    }

    fn http_request(url: &str, request: &str) -> (String, Value) {
        let addr = url.trim_start_matches("http://").trim_end_matches('/');
        let mut stream = TcpStream::connect(addr).unwrap();
        stream.write_all(request.as_bytes()).unwrap();
        let mut resp = String::new();
        stream.read_to_string(&mut resp).unwrap();
        let (head, payload) = resp.split_once("\r\n\r\n").unwrap();
        let status = head.lines().next().unwrap_or("").to_string();
        let value = serde_json::from_str(payload).unwrap_or(Value::Null);
        (status, value)
    }

    fn http_get(url: &str, path: &str, auth: Option<&str>) -> (String, String) {
        let addr = url.trim_start_matches("http://").trim_end_matches('/');
        let mut stream = TcpStream::connect(addr).unwrap();
        let auth_line = match auth {
            Some(t) => format!("Authorization: Bearer {t}\r\n"),
            None => String::new(),
        };
        let req =
            format!("GET {path} HTTP/1.1\r\nHost: {addr}\r\n{auth_line}Connection: close\r\n\r\n");
        stream.write_all(req.as_bytes()).unwrap();
        let mut resp = String::new();
        stream.read_to_string(&mut resp).unwrap();
        let (head, payload) = resp.split_once("\r\n\r\n").unwrap();
        (
            head.lines().next().unwrap_or("").to_string(),
            payload.to_string(),
        )
    }

    fn http_call(url: &str, body: &str) -> Value {
        let addr = url.trim_start_matches("http://").trim_end_matches('/');
        let req = format!(
            "POST / HTTP/1.1\r\nHost: {addr}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        );
        http_request(url, &req).1
    }

    #[test]
    fn jsonrpc_single_batch_and_errors() {
        let server = RpcServer::start("127.0.0.1:0", Arc::new(Echo)).unwrap();
        let url = server.url();

        let v = http_call(
            &url,
            r#"{"jsonrpc":"2.0","id":1,"method":"echo","params":{"x":5}}"#,
        );
        assert_eq!(v["result"]["x"], 5);
        assert_eq!(v["id"], 1);

        let v = http_call(&url, r#"{"jsonrpc":"2.0","id":"a","method":"nope"}"#);
        assert_eq!(v["error"]["code"], -32601);

        let v = http_call(&url, r#"{"jsonrpc":"2.0","id":2,"method":"fail"}"#);
        assert_eq!(v["error"]["code"], -32000);

        let v = http_call(
            &url,
            r#"[{"jsonrpc":"2.0","id":1,"method":"echo","params":[1]},{"jsonrpc":"2.0","id":2,"method":"fail"}]"#,
        );
        assert!(v.is_array());
        assert_eq!(v[0]["result"][0], 1);
        assert_eq!(v[1]["error"]["code"], -32000);

        let v = http_call(&url, r#"{not json"#);
        assert_eq!(v["error"]["code"], -32700);

        // API version accepted when matching, rejected when different.
        let v = http_call(
            &url,
            r#"{"jsonrpc":"2.0","id":3,"api_version":2,"method":"echo","params":{"ok":true}}"#,
        );
        assert_eq!(v["result"]["ok"], true);
        let v = http_call(
            &url,
            r#"{"jsonrpc":"2.0","id":4,"api_version":1,"method":"echo","params":{}}"#,
        );
        assert_eq!(v["error"]["code"], -32600);
        assert!(v["error"]["message"]
            .as_str()
            .unwrap()
            .contains("unsupported API version 1"));
    }

    #[test]
    fn api_version_header_health_and_metrics() {
        let server = RpcServer::start("127.0.0.1:0", Arc::new(Echo)).unwrap();
        let url = server.url();
        let addr = url.trim_start_matches("http://").trim_end_matches('/');

        let body = r#"{"jsonrpc":"2.0","id":1,"method":"echo","params":{"v":2}}"#;
        let ok = format!(
            "POST / HTTP/1.1\r\nHost: {addr}\r\nContent-Type: application/json\r\nX-KoStacon-API-Version: 2\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        );
        let (status, v) = http_request(&url, &ok);
        assert!(status.contains(" 200 "), "{status}");
        assert_eq!(v["result"]["v"], 2);

        let stale = format!(
            "POST / HTTP/1.1\r\nHost: {addr}\r\nContent-Type: application/json\r\nX-KoStacon-API-Version: 1\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        );
        let (status, v) = http_request(&url, &stale);
        assert!(status.contains(" 400 "), "{status}");
        assert!(v["error"]["message"]
            .as_str()
            .unwrap()
            .contains("unsupported API version '1'"));

        let (status, body) = http_get(&url, "/health", None);
        assert!(status.contains(" 200 "), "{status}");
        let hv: Value = serde_json::from_str(&body).unwrap();
        assert_eq!(hv["status"], "ok");
        assert_eq!(hv["component"], "echo");

        let (status, body) = http_get(&url, "/metrics", None);
        assert!(status.contains(" 200 "), "{status}");
        assert!(body.contains("echo_up 1"));
    }

    #[test]
    fn bearer_auth_protects_rpc_and_metrics_but_not_health() {
        let server = RpcServer::start_with_config(
            "127.0.0.1:0",
            Arc::new(Echo),
            RpcConfig {
                auth_token: Some("s3cret".into()),
            },
        )
        .unwrap();
        let url = server.url();

        assert!(call_http(&url, "echo", json!({"a": 1})).is_err());
        let raw = call_http_raw_with_token(&url, "echo", json!({"a": 1}), Some("wrong")).unwrap();
        assert_eq!(raw["error"]["code"], -32001);
        let ok = call_http_with_token(&url, "echo", json!({"a": 1}), Some("s3cret")).unwrap();
        assert_eq!(ok["a"], 1);

        let (status, _) = http_get(&url, "/metrics", None);
        assert!(status.contains(" 401 "), "{status}");
        let (status, body) = http_get(&url, "/metrics", Some("s3cret"));
        assert!(status.contains(" 200 "), "{status}");
        assert!(body.contains("echo_up"));

        // Health stays open for orchestrators.
        let (status, body) = http_get(&url, "/health", None);
        assert!(status.contains(" 200 "), "{status}");
        assert!(body.contains("\"status\":\"ok\"") || body.contains("\"status\": \"ok\""));

        // POST without token over raw HTTP returns HTTP 401.
        let addr = url.trim_start_matches("http://").trim_end_matches('/');
        let body = r#"{"jsonrpc":"2.0","id":1,"method":"echo"}"#;
        let req = format!(
            "POST / HTTP/1.1\r\nHost: {addr}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        );
        let (status, v) = http_request(&url, &req);
        assert!(status.contains(" 401 "), "{status}");
        assert_eq!(v["error"]["code"], -32001);
    }
}
