//! Loopback JSON-RPC test server backed by [`MemoryChain`]. Available only
//! with `test-support`; used by CLI/TUI/GUI integration tests to exercise the
//! real `RpcChainClient` without starting a full node or using network access.

use crate::chain::{ChainClient, MemoryChain};
use crate::error::WalletError;
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use std::time::Duration;

/// Minimal HTTP/1.1 JSON-RPC 2.0 server on `127.0.0.1:0`.
pub struct MemoryRpcServer {
    addr: SocketAddr,
    stop: Arc<AtomicBool>,
    requests: Arc<AtomicU64>,
    handle: Option<JoinHandle<()>>,
}

impl std::fmt::Debug for MemoryRpcServer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MemoryRpcServer")
            .field("addr", &self.addr)
            .field("requests", &self.requests.load(Ordering::Relaxed))
            .finish()
    }
}

impl MemoryRpcServer {
    /// Start a server that answers `getblockcount`, `getblock`, `getinfo`,
    /// `sendrawtransaction` and `help` from `chain`.
    pub fn start(chain: MemoryChain) -> Result<Self, WalletError> {
        let listener = TcpListener::bind(("127.0.0.1", 0))
            .map_err(|e| WalletError::Chain(format!("bind test RPC server: {e}")))?;
        let addr = listener
            .local_addr()
            .map_err(|e| WalletError::Chain(format!("test RPC server address: {e}")))?;
        listener
            .set_nonblocking(true)
            .map_err(|e| WalletError::Chain(format!("test RPC nonblocking: {e}")))?;
        let stop = Arc::new(AtomicBool::new(false));
        let requests = Arc::new(AtomicU64::new(0));
        let stop_thread = Arc::clone(&stop);
        let requests_thread = Arc::clone(&requests);
        let handle = thread::spawn(move || {
            while !stop_thread.load(Ordering::Relaxed) {
                match listener.accept() {
                    Ok((stream, _)) => {
                        requests_thread.fetch_add(1, Ordering::Relaxed);
                        let chain = chain.clone();
                        thread::spawn(move || {
                            let _ = handle_connection(stream, &chain);
                        });
                    }
                    Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => {
                        thread::sleep(Duration::from_millis(2));
                    }
                    Err(_) => break,
                }
            }
        });
        Ok(Self {
            addr,
            stop,
            requests,
            handle: Some(handle),
        })
    }

    /// Base URL suitable for `RpcChainClient::new`.
    pub fn url(&self) -> String {
        format!("http://{}", self.addr)
    }

    /// Number of accepted connections so far.
    pub fn requests(&self) -> u64 {
        self.requests.load(Ordering::Relaxed)
    }
}

impl Drop for MemoryRpcServer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        // Wake the non-blocking accept loop quickly.
        let _ = TcpStream::connect_timeout(&self.addr, Duration::from_millis(200));
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

fn handle_connection(mut stream: TcpStream, chain: &MemoryChain) -> std::io::Result<()> {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(10)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(10)));
    let mut reader = BufReader::new(stream.try_clone()?);
    let mut request_line = String::new();
    if reader.read_line(&mut request_line)? == 0 {
        return Ok(());
    }
    let mut content_length = 0usize;
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line)? == 0 {
            break;
        }
        if line == "\r\n" || line == "\n" {
            break;
        }
        if let Some((name, value)) = line.split_once(':') {
            if name.eq_ignore_ascii_case("content-length") {
                content_length = value.trim().parse::<usize>().unwrap_or(0);
            }
        }
    }
    if content_length == 0 || content_length > 8 * 1024 * 1024 {
        let _ = write_http(&mut stream, 400, r#"{"error":"bad request"}"#);
        return Ok(());
    }
    let mut body = vec![0u8; content_length];
    reader.read_exact(&mut body)?;
    let request: Value = match serde_json::from_slice(&body) {
        Ok(value) => value,
        Err(_) => {
            return write_http(
                &mut stream,
                200,
                &json!({"jsonrpc":"2.0","id":null,"error":{"code":-32700,"message":"parse error"}})
                    .to_string(),
            );
        }
    };
    let id = request.get("id").cloned().unwrap_or(Value::Null);
    let method = request
        .get("method")
        .and_then(|m| m.as_str())
        .unwrap_or_default();
    let params = request
        .get("params")
        .cloned()
        .unwrap_or_else(|| Value::Array(Vec::new()));
    let response = match dispatch(method, &params, chain) {
        Ok(result) => json!({"jsonrpc":"2.0","id":id,"result":result}),
        Err((code, message)) => {
            json!({"jsonrpc":"2.0","id":id,"error":{"code":code,"message":message}})
        }
    };
    write_http(&mut stream, 200, &response.to_string())
}

fn dispatch(method: &str, params: &Value, chain: &MemoryChain) -> Result<Value, (i32, String)> {
    let first = || params.get(0).cloned().unwrap_or(Value::Null);
    match method {
        "getblockcount" => chain
            .height()
            .map(Value::from)
            .map_err(|e| (-32000, e.to_string())),
        "getblock" => {
            let height = first()
                .as_u64()
                .ok_or_else(|| (-32602, "height must be an integer".to_string()))?;
            let block = chain.block(height).map_err(|e| (-32001, e.to_string()))?;
            let bytes = serde_json::to_vec(&block).map_err(|e| (-32000, e.to_string()))?;
            let hex: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
            Ok(Value::String(hex))
        }
        "sendrawtransaction" => {
            let tx_value = first();
            let tx = serde_json::from_value(tx_value)
                .map_err(|e| (-32602, format!("invalid transaction: {e}")))?;
            chain
                .send_raw_transaction(&tx)
                .map(Value::String)
                .map_err(|e| (-32000, e.to_string()))
        }
        "getinfo" => {
            let height = chain.height().map_err(|e| (-32000, e.to_string()))?;
            Ok(json!({
                "version": env!("CARGO_PKG_VERSION"),
                "api_version": 4,
                "height": height,
                "agent": "kostacon-wallet-core-test-rpc",
                "network": "testnet",
            }))
        }
        "help" => Ok(json!({
            "api_version": 4,
            "methods": ["getblockcount", "getblock", "getinfo", "sendrawtransaction"],
        })),
        other => Err((-32601, format!("method not found: {other}"))),
    }
}

fn write_http(stream: &mut TcpStream, status: u16, body: &str) -> std::io::Result<()> {
    let reason = match status {
        200 => "OK",
        400 => "Bad Request",
        _ => "Error",
    };
    let head = format!(
        "HTTP/1.1 {status} {reason}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    stream.write_all(head.as_bytes())?;
    stream.write_all(body.as_bytes())?;
    stream.flush()
}
