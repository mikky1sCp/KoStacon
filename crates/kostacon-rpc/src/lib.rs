//! Minimal JSON-RPC 2.0 server over HTTP/1.1 (std::net only).
//!
//! The transport is deliberately independent from the node: any type
//! implementing [`RpcBackend`] can be served. The node implements `call` by
//! dispatching to its service methods and formatting privacy-safe public JSON.
//!
//! Supported HTTP: `POST /` with a single or batch JSON-RPC 2.0 request,
//! `OPTIONS /` for CORS preflight, `GET /health` for liveness. Requests are
//! capped at 32 MiB (transactions carry ~kilobyte range proofs and P2P is
//! separate).

use serde_json::{json, Value};
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use std::time::Duration;

pub const MAX_REQUEST_BYTES: usize = 32 * 1024 * 1024;
pub const MAX_HEADER_BYTES: usize = 64 * 1024;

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
        let mut obj = serde_json::Map::new();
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
}

pub struct RpcServer {
    addr: SocketAddr,
    shutdown: Arc<AtomicBool>,
    join: Option<JoinHandle<()>>,
}

impl RpcServer {
    pub fn start(addr: &str, backend: Arc<dyn RpcBackend>) -> Result<Self, String> {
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
                    thread::spawn(move || {
                        let _ = handle_connection(stream, backend);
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

fn handle_connection(mut stream: TcpStream, backend: Arc<dyn RpcBackend>) -> std::io::Result<()> {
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
            return write_http(&mut stream, 431, "text/plain", b"request headers too large");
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
    let _path = parts.next().unwrap_or("/");
    let mut content_length: usize = 0;
    for line in lines {
        if let Some((k, v)) = line.split_once(':') {
            if k.trim().eq_ignore_ascii_case("content-length") {
                content_length = v.trim().parse::<usize>().unwrap_or(usize::MAX);
            }
        }
    }

    if method == "OPTIONS" {
        return write_cors_preflight(&mut stream);
    }
    if method == "GET" {
        return write_http(&mut stream, 200, "text/plain", b"KoStacon JSON-RPC 2.0: POST /");
    }
    if method != "POST" {
        return write_http(&mut stream, 405, "text/plain", b"method not allowed");
    }
    if content_length == usize::MAX || content_length > MAX_REQUEST_BYTES {
        return write_http(&mut stream, 413, "text/plain", b"request too large");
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
    write_http(&mut stream, 200, "application/json", &payload)
}

/// Blocking JSON-RPC client helper used by tests, operator scripts and
/// multi-process demos. Sends one request over HTTP/1.1 and returns the full
/// JSON-RPC response object (`result` or `error`).
pub fn call_http_raw(url: &str, method: &str, params: Value) -> Result<Value, String> {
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
    let req = format!(
        "POST / HTTP/1.1\r\nHost: {addr}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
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
        return Err(format!("HTTP error: {status}: {}", payload.trim()));
    }
    serde_json::from_str(payload).map_err(|e| format!("invalid JSON-RPC response: {e}"))
}

/// Send a request and unwrap `result`, returning the error message for JSON-RPC
/// errors.
pub fn call_http(url: &str, method: &str, params: Value) -> Result<Value, String> {
    let response = call_http_raw(url, method, params)?;
    if let Some(err) = response.get("error") {
        return Err(format!(
            "RPC error {}: {}",
            err.get("code").and_then(|v| v.as_i64()).unwrap_or(0),
            err.get("message").and_then(|v| v.as_str()).unwrap_or("unknown error")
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

fn write_http(stream: &mut TcpStream, status: u16, content_type: &str, body: &[u8]) -> std::io::Result<()> {
    let reason = match status {
        200 => "OK",
        204 => "No Content",
        405 => "Method Not Allowed",
        413 => "Payload Too Large",
        431 => "Request Header Fields Too Large",
        _ => "Error",
    };
    let headers = format!(
        "HTTP/1.1 {status} {reason}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nAccess-Control-Allow-Origin: *\r\nAccess-Control-Allow-Headers: content-type\r\nAccess-Control-Allow-Methods: POST, GET, OPTIONS\r\nConnection: close\r\n\r\n",
        body.len()
    );
    stream.write_all(headers.as_bytes())?;
    stream.write_all(body)?;
    stream.flush()
}

fn write_cors_preflight(stream: &mut TcpStream) -> std::io::Result<()> {
    let headers = "HTTP/1.1 204 No Content\r\nAccess-Control-Allow-Origin: *\r\nAccess-Control-Allow-Headers: content-type\r\nAccess-Control-Allow-Methods: POST, GET, OPTIONS\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";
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
    }

    fn http_call(url: &str, body: &str) -> Value {
        let addr = url.trim_start_matches("http://").trim_end_matches('/');
        let mut stream = TcpStream::connect(addr).unwrap();
        let req = format!(
            "POST / HTTP/1.1\r\nHost: {addr}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        );
        stream.write_all(req.as_bytes()).unwrap();
        let mut resp = String::new();
        stream.read_to_string(&mut resp).unwrap();
        let (_, payload) = resp.split_once("\r\n\r\n").unwrap();
        serde_json::from_str(payload).unwrap()
    }

    #[test]
    fn jsonrpc_single_batch_and_errors() {
        let server = RpcServer::start("127.0.0.1:0", Arc::new(Echo)).unwrap();
        let url = server.url();

        let v = http_call(&url, r#"{"jsonrpc":"2.0","id":1,"method":"echo","params":{"x":5}}"#);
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
    }
}
