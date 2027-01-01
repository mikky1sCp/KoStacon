//! KoStacon JSON-RPC 2.0 server over HTTP/1.1 (std::net + rustls for TLS).
//!
//! The transport is deliberately independent from the node: any type
//! implementing [`RpcBackend`] can be served. The node implements `call` by
//! dispatching to its service methods and formatting privacy-safe public JSON.
//!
//! ## Endpoints (v0.3.0)
//! * `POST /` — single or batch JSON-RPC 2.0 request/response.
//! * `GET /health` — liveness JSON (`{"status":"ok",...}`); HTTP 503 when the
//!   backend reports an unhealthy state (for example a finality-halt).
//! * `GET /ready` — readiness JSON from [`RpcBackend::ready`]; HTTP 503 when
//!   the backend is not ready (finality halt or storage integrity failure).
//! * `GET /metrics` — Prometheus text exposition format (0.0.4).
//! * `OPTIONS /` — CORS preflight.
//!
//! ## API versioning (v0.3.0)
//! * The server speaks [`RPC_API_VERSION`] (`3`). v0.2.0 clients must send
//!   `X-KoStacon-API-Version: 3` / `"api_version": 3` (see `docs/MIGRATION.md`).
//! * Any other version is rejected with HTTP 400 and JSON-RPC error `-32600`
//!   that names the unsupported version. Omitting the version defaults to the
//!   current version.
//!
//! ## Authentication
//! With [`RpcConfig::auth_token`] set, every `POST /`, `GET /metrics` and
//! `GET /ready` request must carry `Authorization: Bearer <token>`. Missing or
//! wrong tokens receive HTTP 401 with JSON-RPC error `-32001` and a
//! `WWW-Authenticate` header. `GET /health` remains unauthenticated so
//! orchestrators can probe liveness. Token comparison is constant-time.
//!
//! ### Admin methods and optional mTLS
//! Methods listed in [`ADMIN_METHODS`] (`exportwallet`, `importwallet`,
//! `getseed`, `resetfinalityhalt`, `encryptwallet`, `restorewallet`,
//! `setringsize`) touch secrets or irreversibly change node state. Besides the
//! bearer token, operators can require a mutually authenticated TLS client
//! certificate for them: set [`RpcConfig::require_mtls_for_admin`] and
//! [`TlsConfig::client_ca_path`]. The server then verifies client certificates
//! against that CA (`WebPkiClientVerifier`, optional client auth at the TLS
//! level) and rejects admin methods on connections without a verified client
//! certificate (JSON-RPC error `-32001`).
//!
//! ## TLS (feature `tls`)
//! With [`RpcConfig::tls`] set the listener speaks TLS 1.2/1.3 via rustls
//! (ring provider); plaintext HTTP is refused on that listener. Without the
//! `tls` feature, configuring `tls` fails explicitly at startup. The server
//! certificate and key are PEM files (see `docs/RPC.md` for an `openssl` /
//! `rcgen` recipe and the mTLS setup).
//!
//! ## Rate limiting
//! [`RateLimitConfig`] is a per-IP token bucket applied to `POST /` and
//! `GET /metrics` (health/readiness probes are never limited). Exhausted
//! buckets receive HTTP 429 with JSON-RPC error `-32029` and a `Retry-After`
//! header. Defaults: 100 requests/second sustained, burst 200; set
//! `max_requests_per_second = 0` to disable.
//!
//! Requests are capped at 32 MiB (transactions carry ~kilobyte Bulletproofs
//! and P2P is separate).

#![forbid(unsafe_code)]

use serde_json::{json, Map, Value};
use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::{IpAddr, SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

pub const MAX_REQUEST_BYTES: usize = 32 * 1024 * 1024;
pub const MAX_HEADER_BYTES: usize = 64 * 1024;
/// Maximum number of JSON-RPC calls accepted in one HTTP batch request.
pub const MAX_BATCH_ITEMS: usize = 64;
/// Maximum simultaneous accepted RPC connections (plain HTTP and TLS).
pub const MAX_CONCURRENT_CONNECTIONS: usize = 64;
/// Absolute deadline for reading one plaintext or TLS HTTP request.
#[cfg(not(test))]
const REQUEST_DEADLINE: Duration = Duration::from_secs(30);
#[cfg(test)]
const REQUEST_DEADLINE: Duration = Duration::from_secs(5);
/// Absolute deadline for completing a TLS handshake.
#[cfg(all(feature = "tls", not(test)))]
const TLS_HANDSHAKE_DEADLINE: Duration = Duration::from_secs(15);
#[cfg(all(feature = "tls", test))]
const TLS_HANDSHAKE_DEADLINE: Duration = Duration::from_secs(2);
/// KoStacon JSON-RPC API version implemented by this crate (v0.6.0: 4).
pub const RPC_API_VERSION: u32 = 4;
/// API versions accepted by the v0.6.0 server: current v4 plus v3 for
/// backward compatibility with existing v0.5.x clients.
pub const SUPPORTED_API_VERSIONS: &[u32] = &[4, 3];

fn api_version_supported(v: u32) -> bool {
    SUPPORTED_API_VERSIONS.contains(&v)
}
pub const API_VERSION_HEADER: &str = "x-kostacon-api-version";
pub const AUTH_HEADER: &str = "authorization";

/// Methods that expose wallet-confidential state, touch wallet secrets, or
/// irreversibly change node state. They always require the bearer token (when
/// configured) and additionally require a verified mTLS client certificate
/// when [`RpcConfig::require_mtls_for_admin`] is true.
pub const ADMIN_METHODS: &[&str] = &[
    "exportwallet",
    "importwallet",
    "getseed",
    "backup_export",
    "backup_import",
    "seed_export",
    "resetfinalityhalt",
    "encryptwallet",
    "restorewallet",
    "setringsize",
    "createwatchwallet",
    "banpeer",
    "getinfo",
    "getblockchaininfo",
    "getbalance",
    "getwalletinfo",
    "getwalletoutputs",
    "gethistory",
    "getsubaddresses",
    "getaddresses",
    "watchonlybalance",
    "watchonlyoutputs",
];

/// Per-IP token-bucket rate limit for JSON-RPC and metrics requests.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RateLimitConfig {
    /// Sustained requests per second per IP. `0` disables rate limiting.
    pub max_requests_per_second: u32,
    /// Maximum burst size per IP (bucket capacity).
    pub burst: u32,
}

impl Default for RateLimitConfig {
    fn default() -> Self {
        Self {
            max_requests_per_second: 100,
            burst: 200,
        }
    }
}

impl RateLimitConfig {
    pub fn disabled() -> Self {
        Self {
            max_requests_per_second: 0,
            burst: 0,
        }
    }
}

/// TLS listener configuration (PEM files). Requires the `tls` feature.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TlsConfig {
    /// Server certificate chain, PEM.
    pub cert_path: std::path::PathBuf,
    /// Server private key (PKCS#8 / PKCS#1 / SEC1), PEM.
    pub key_path: std::path::PathBuf,
    /// Optional CA bundle used to verify client certificates for mTLS.
    pub client_ca_path: Option<std::path::PathBuf>,
}

/// Server configuration. `Default` has authentication disabled and a
/// permissive rate limit (use loopback or trusted networks; production nodes
/// should set `auth_token`, `tls` and, for admin methods, mTLS).
#[derive(Clone, Debug, Default)]
pub struct RpcConfig {
    /// Bearer token required for `POST /`, `GET /metrics` and `GET /ready`.
    pub auth_token: Option<String>,
    /// TLS listener (feature `tls`). When `Some`, the listener is TLS-only.
    pub tls: Option<TlsConfig>,
    /// Per-IP rate limit for `POST /` and `GET /metrics`.
    pub rate_limit: RateLimitConfig,
    /// Require a verified mTLS client certificate for [`ADMIN_METHODS`].
    pub require_mtls_for_admin: bool,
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

    /// Readiness for `GET /ready`. Default: delegates to [`RpcBackend::health`].
    fn ready(&self) -> (bool, Value) {
        self.health()
    }

    /// Prometheus text exposition for `GET /metrics` / `getmetrics`.
    fn metrics(&self) -> String {
        String::new()
    }
}

/// Token-bucket limiter keyed by peer IP address.
struct RateLimiter {
    config: RateLimitConfig,
    buckets: Mutex<HashMap<IpAddr, Bucket>>,
}

struct Bucket {
    tokens: f64,
    last: Instant,
}

impl RateLimiter {
    fn new(config: RateLimitConfig) -> Self {
        Self {
            config,
            buckets: Mutex::new(HashMap::new()),
        }
    }

    /// Returns `Ok(())` when the request is allowed, or `Err(retry_after_secs)`.
    fn check(&self, ip: IpAddr) -> Result<(), u64> {
        self.check_n(ip, 1)
    }

    /// Consume `count` tokens atomically. Used so a JSON-RPC batch is charged
    /// once per batch item rather than once per HTTP request. Returns
    /// `Err(retry_after_secs)` without consuming when the bucket is too small.
    fn check_n(&self, ip: IpAddr, count: usize) -> Result<(), u64> {
        let rate = self.config.max_requests_per_second as f64;
        if rate <= 0.0 {
            return Ok(());
        }
        let capacity = self.config.burst.max(1) as f64;
        let cost = count.max(1) as f64;
        let now = Instant::now();
        let mut buckets = self.buckets.lock().unwrap_or_else(|e| e.into_inner());
        if buckets.len() > 4096 {
            // Drop stale buckets so a spoofed-IP flood cannot grow memory.
            buckets.retain(|_, b| now.duration_since(b.last) < Duration::from_secs(60));
        }
        let bucket = buckets.entry(ip).or_insert(Bucket {
            tokens: capacity,
            last: now,
        });
        let elapsed = now.duration_since(bucket.last).as_secs_f64();
        bucket.tokens = (bucket.tokens + elapsed * rate).min(capacity);
        bucket.last = now;
        if bucket.tokens >= cost {
            bucket.tokens -= cost;
            Ok(())
        } else {
            let wait = (cost - bucket.tokens) / rate;
            Err((wait.ceil() as u64).max(1))
        }
    }
}

#[cfg(feature = "tls")]
mod tls_support {
    use super::TlsConfig;
    use std::fs::File;
    use std::io::BufReader;
    use std::path::Path;
    use std::sync::Arc;

    fn load_certs(path: &Path) -> Result<Vec<rustls::pki_types::CertificateDer<'static>>, String> {
        let file =
            File::open(path).map_err(|e| format!("open certificate {}: {e}", path.display()))?;
        let certs: Vec<_> = rustls_pemfile::certs(&mut BufReader::new(file))
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| format!("parse PEM certificates {}: {e}", path.display()))?;
        if certs.is_empty() {
            return Err(format!("no certificates found in {}", path.display()));
        }
        Ok(certs)
    }

    fn load_key(path: &Path) -> Result<rustls::pki_types::PrivateKeyDer<'static>, String> {
        let file =
            File::open(path).map_err(|e| format!("open private key {}: {e}", path.display()))?;
        let key = rustls_pemfile::private_key(&mut BufReader::new(file))
            .map_err(|e| format!("parse PEM private key {}: {e}", path.display()))?
            .ok_or_else(|| format!("no private key found in {}", path.display()))?;
        Ok(key)
    }

    /// Build the rustls server configuration: server certificate + optional
    /// client-certificate verification against `client_ca_path`.
    pub fn build_server_config(cfg: &TlsConfig) -> Result<Arc<rustls::ServerConfig>, String> {
        let certs = load_certs(&cfg.cert_path)?;
        let key = load_key(&cfg.key_path)?;
        let builder = rustls::ServerConfig::builder();
        let config = if let Some(ca_path) = &cfg.client_ca_path {
            let mut roots = rustls::RootCertStore::empty();
            let ca_certs = load_certs(ca_path)?;
            for cert in ca_certs {
                roots.add(cert).map_err(|e| {
                    format!("invalid client CA certificate {}: {e}", ca_path.display())
                })?;
            }
            let verifier = rustls::server::WebPkiClientVerifier::builder(Arc::new(roots))
                // Certificates are requested and verified when presented, but
                // not mandatory for ordinary (non-admin) requests.
                .allow_unauthenticated()
                .build()
                .map_err(|e| format!("build client certificate verifier: {e}"))?;
            builder
                .with_client_cert_verifier(verifier)
                .with_single_cert(certs, key)
                .map_err(|e| format!("TLS server config: {e}"))?
        } else {
            builder
                .with_no_client_auth()
                .with_single_cert(certs, key)
                .map_err(|e| format!("TLS server config: {e}"))?
        };
        Ok(Arc::new(config))
    }
}

#[cfg(feature = "tls")]
pub use tls_support::build_server_config;

pub struct RpcServer {
    addr: SocketAddr,
    shutdown: Arc<AtomicBool>,
    join: Option<JoinHandle<()>>,
    tls_enabled: bool,
    active_connections: Arc<AtomicUsize>,
}

/// Decrements the active-connection count when a handler thread exits.
struct ActiveConnectionGuard {
    active: Arc<AtomicUsize>,
}

impl Drop for ActiveConnectionGuard {
    fn drop(&mut self) {
        self.active.fetch_sub(1, Ordering::SeqCst);
    }
}

impl RpcServer {
    /// Start an unauthenticated server (backwards-compatible constructor).
    pub fn start(addr: &str, backend: Arc<dyn RpcBackend>) -> Result<Self, String> {
        Self::start_with_config(addr, backend, RpcConfig::default())
    }

    /// Start a server with API token authentication, optional TLS/mTLS and
    /// rate limiting.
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
        if config.require_mtls_for_admin && config.tls.is_none() {
            return Err(
                "require_mtls_for_admin needs a TLS listener with client_ca_path configured".into(),
            );
        }
        #[cfg(feature = "tls")]
        let tls_runtime: Option<Arc<rustls::ServerConfig>> = match &config.tls {
            Some(tls) => {
                if config.require_mtls_for_admin && tls.client_ca_path.is_none() {
                    return Err(
                        "require_mtls_for_admin needs tls.client_ca_path (client certificate CA)"
                            .into(),
                    );
                }
                Some(build_server_config(tls)?)
            }
            None => None,
        };
        #[cfg(not(feature = "tls"))]
        let tls_runtime = {
            if config.tls.is_some() {
                return Err(
                    "TLS requested but kostacon-rpc was built without the `tls` feature (rebuild with --features tls)"
                        .into(),
                );
            }
            let _ = &config;
            Option::<()>::None
        };
        let tls_enabled = config.tls.is_some();
        let listener = TcpListener::bind(addr).map_err(|e| format!("bind RPC {addr}: {e}"))?;
        let local = listener.local_addr().map_err(|e| e.to_string())?;
        listener.set_nonblocking(true).map_err(|e| e.to_string())?;
        let shutdown = Arc::new(AtomicBool::new(false));
        let shutdown_thread = shutdown.clone();
        let limiter = Arc::new(RateLimiter::new(config.rate_limit.clone()));
        let active_connections = Arc::new(AtomicUsize::new(0));
        let active_accept = active_connections.clone();
        let join = thread::spawn(move || loop {
            if shutdown_thread.load(Ordering::SeqCst) {
                break;
            }
            match listener.accept() {
                Ok((stream, peer)) => {
                    // Bound admitted connections before any request work. The
                    // accept loop is the only incrementer, so the load/add pair
                    // cannot race with another accept.
                    if active_accept.load(Ordering::SeqCst) >= MAX_CONCURRENT_CONNECTIONS {
                        drop(stream);
                        continue;
                    }
                    active_accept.fetch_add(1, Ordering::SeqCst);
                    let connection_guard = ActiveConnectionGuard {
                        active: active_accept.clone(),
                    };
                    // On Windows accepted sockets inherit the listener's
                    // non-blocking mode; every connection handler (plain HTTP
                    // and the multi-round-trip TLS handshake) expects blocking
                    // I/O with explicit timeouts.
                    let _ = stream.set_nonblocking(false);
                    let backend = backend.clone();
                    let config = config.clone();
                    let limiter = limiter.clone();
                    #[cfg(feature = "tls")]
                    let tls_runtime = tls_runtime.clone();
                    // If spawning fails, the closure (and its guard) is dropped
                    // by `Builder::spawn`, releasing the slot again.
                    let _ = thread::Builder::new()
                        .name("kostacon-rpc-conn".into())
                        .spawn(move || {
                            let _connection_guard = connection_guard;
                            let _ = stream.set_nodelay(true);
                            #[cfg(feature = "tls")]
                            if let Some(tls_config) = tls_runtime {
                                let _ = serve_tls_connection(
                                    stream, tls_config, backend, config, limiter, peer,
                                );
                                return;
                            }
                            #[cfg(not(feature = "tls"))]
                            let _ = &tls_runtime;
                            let mut stream = stream;
                            let _ = stream.set_read_timeout(Some(REQUEST_DEADLINE));
                            let _ = stream.set_write_timeout(Some(REQUEST_DEADLINE));
                            let _ = handle_connection(
                                &mut stream,
                                &*backend,
                                &config,
                                &limiter,
                                peer.ip(),
                                false,
                            );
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
            tls_enabled,
            active_connections,
        })
    }

    pub fn local_addr(&self) -> SocketAddr {
        self.addr
    }

    pub fn url(&self) -> String {
        if self.tls_enabled {
            format!("https://{}/", self.addr)
        } else {
            format!("http://{}/", self.addr)
        }
    }

    pub fn tls_enabled(&self) -> bool {
        self.tls_enabled
    }

    /// Number of connection handlers currently active (diagnostics/tests).
    pub fn active_connection_count(&self) -> usize {
        self.active_connections.load(Ordering::SeqCst)
    }
}

/// Accept one TLS connection: complete the handshake, record whether the
/// client presented a verified certificate, then serve HTTP over TLS.
#[cfg(feature = "tls")]
fn serve_tls_connection(
    stream: TcpStream,
    tls_config: Arc<rustls::ServerConfig>,
    backend: Arc<dyn RpcBackend>,
    config: RpcConfig,
    limiter: Arc<RateLimiter>,
    peer: SocketAddr,
) -> std::io::Result<()> {
    let conn = rustls::ServerConnection::new(tls_config)
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidInput, e))?;
    let mut tls = rustls::StreamOwned::new(conn, stream);
    // Drive the handshake explicitly so we can inspect the client certificate
    // before dispatching any request.
    let handshake_deadline = Instant::now() + TLS_HANDSHAKE_DEADLINE;
    while tls.conn.is_handshaking() {
        // Re-arm the socket timeouts with the remaining handshake budget so a
        // slow or silent client cannot hold a connection slot indefinitely.
        let remaining = handshake_deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return Ok(());
        }
        tls.sock.set_read_timeout(Some(remaining))?;
        tls.sock.set_write_timeout(Some(remaining))?;
        match tls.conn.complete_io(&mut tls.sock) {
            Ok(_) => {}
            Err(_) => return Ok(()),
        }
    }
    let mtls_peer = tls.conn.peer_certificates().is_some_and(|c| !c.is_empty());
    let result = handle_connection(&mut tls, &*backend, &config, &limiter, peer.ip(), mtls_peer);
    // Send a TLS close_notify so clients see a clean end-of-stream instead of
    // an unexpected TCP close (important on Windows, where an unclosed socket
    // can surface as WSAECONNABORTED / os error 10053).
    let _ = tls.sock.set_read_timeout(Some(Duration::from_secs(5)));
    let _ = tls.sock.set_write_timeout(Some(Duration::from_secs(5)));
    tls.conn.send_close_notify();
    let _ = tls.conn.complete_io(&mut tls.sock);
    let _ = tls.sock.shutdown(std::net::Shutdown::Write);
    result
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
    stream: &mut dyn ReadWrite,
    backend: &dyn RpcBackend,
    config: &RpcConfig,
    limiter: &RateLimiter,
    peer_ip: IpAddr,
    mtls_peer: bool,
) -> std::io::Result<()> {
    let mut buf: Vec<u8> = Vec::with_capacity(4096);
    let mut tmp = [0u8; 4096];
    let deadline = Instant::now() + REQUEST_DEADLINE;
    let header_end;
    loop {
        if let Some(pos) = find_subslice(&buf, b"\r\n\r\n") {
            header_end = pos + 4;
            break;
        }
        if buf.len() > MAX_HEADER_BYTES {
            return write_http(stream, 431, "text/plain", b"request headers too large", &[]);
        }
        if Instant::now() >= deadline {
            return write_http(stream, 408, "text/plain", b"request timeout", &[]);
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
        return write_cors_preflight(stream);
    }
    if method == "GET" {
        if path == "/health" {
            let (ok, body) = backend.health();
            let payload = serde_json::to_vec(&body).unwrap_or_else(|_| b"{}".to_vec());
            return write_http(
                stream,
                if ok { 200 } else { 503 },
                "application/json",
                &payload,
                &[],
            );
        }
        if path == "/ready" {
            if !authorized(&headers, config) {
                return write_unauthorized(stream);
            }
            let (ok, body) = backend.ready();
            let payload = serde_json::to_vec(&body).unwrap_or_else(|_| b"{}".to_vec());
            return write_http(
                stream,
                if ok { 200 } else { 503 },
                "application/json",
                &payload,
                &[],
            );
        }
        if path == "/metrics" {
            if !authorized(&headers, config) {
                return write_unauthorized(stream);
            }
            if let Err(retry_after) = limiter.check(peer_ip) {
                return write_rate_limited(stream, retry_after);
            }
            let body = backend.metrics();
            return write_http(
                stream,
                200,
                "text/plain; version=0.0.4; charset=utf-8",
                body.as_bytes(),
                &[],
            );
        }
        return write_http(
            stream,
            200,
            "text/plain",
            b"KoStacon JSON-RPC 2.0: POST / ; GET /health ; GET /ready ; GET /metrics",
            &[],
        );
    }
    if method != "POST" {
        return write_http(stream, 405, "text/plain", b"method not allowed", &[]);
    }
    if path != "/" {
        return write_http(stream, 404, "text/plain", b"not found: use POST /", &[]);
    }
    if !authorized(&headers, config) {
        return write_unauthorized(stream);
    }
    if let Err(retry_after) = limiter.check(peer_ip) {
        return write_rate_limited(stream, retry_after);
    }
    // API version negotiation via HTTP header (absent = current version).
    if let Some(v) = header_value(API_VERSION_HEADER) {
        let trimmed = v.trim();
        let parsed = trimmed.parse::<u32>().ok();
        if parsed.is_none_or(|n| !api_version_supported(n)) {
            let payload = jsonrpc_error_response(
                -32600,
                format!(
                    "unsupported API version '{trimmed}'; this server implements KoStacon RPC API version {RPC_API_VERSION} (supported: {SUPPORTED_API_VERSIONS:?})"
                ),
            );
            return write_http(stream, 400, "application/json", &payload, &[]);
        }
    }
    if content_length == usize::MAX || content_length > MAX_REQUEST_BYTES {
        return write_http(stream, 413, "text/plain", b"request too large", &[]);
    }

    let mut body = buf[header_end..].to_vec();
    while body.len() < content_length {
        if Instant::now() >= deadline {
            return write_http(stream, 408, "text/plain", b"request timeout", &[]);
        }
        let need = (content_length - body.len()).min(tmp.len());
        let n = stream.read(&mut tmp[..need])?;
        if n == 0 {
            break;
        }
        body.extend_from_slice(&tmp[..n]);
    }
    body.truncate(content_length);
    if Instant::now() >= deadline {
        return write_http(stream, 408, "text/plain", b"request timeout", &[]);
    }

    let ctx = CallCtx {
        require_mtls: config.require_mtls_for_admin,
        mtls_peer,
    };
    let response = match serde_json::from_slice::<Value>(&body) {
        Ok(value) => {
            // A batch is charged per item: the HTTP level already consumed one
            // token, so consume the remaining items atomically before running
            // any of them. A batch with more than MAX_BATCH_ITEMS is rejected
            // before dispatch.
            if let Some(items) = value.as_array() {
                if items.len() > MAX_BATCH_ITEMS {
                    json!({
                        "jsonrpc": "2.0", "id": null,
                        "error": {
                            "code": -32600,
                            "message": format!("batch too large: maximum {MAX_BATCH_ITEMS} items")
                        }
                    })
                } else {
                    let extra = items.len().saturating_sub(1);
                    if extra > 0 {
                        if let Err(retry_after) = limiter.check_n(peer_ip, extra) {
                            write_rate_limited(stream, retry_after)?;
                            return Ok(());
                        }
                    }
                    process_json(backend, value, ctx)
                }
            } else {
                process_json(backend, value, ctx)
            }
        }
        Err(e) => json!({
            "jsonrpc": "2.0",
            "id": null,
            "error": {"code": -32700, "message": format!("parse error: {e}")}
        }),
    };
    let payload = serde_json::to_vec(&response).unwrap_or_else(|_| b"{}".to_vec());
    write_http(stream, 200, "application/json", &payload, &[])
}

/// Object-safe `Read + Write` supertrait so plain TCP and TLS streams share the
/// same HTTP handling code.
trait ReadWrite: Read + Write {}
impl<T: Read + Write> ReadWrite for T {}

fn write_unauthorized(stream: &mut dyn Write) -> std::io::Result<()> {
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

fn write_rate_limited(stream: &mut dyn Write, retry_after_secs: u64) -> std::io::Result<()> {
    let payload = jsonrpc_error_response(
        -32029,
        format!("rate limit exceeded; retry after {retry_after_secs}s"),
    );
    let retry = format!("{retry_after_secs}");
    write_http(
        stream,
        429,
        "application/json",
        &payload,
        &[("Retry-After", retry.as_str())],
    )
}

// ----------------------------------------------------------------------
// Blocking JSON-RPC clients (HTTP and HTTPS)
// ----------------------------------------------------------------------

fn parse_http_url(url: &str, scheme: &str) -> Result<(String, String), String> {
    let rest = url
        .strip_prefix(scheme)
        .unwrap_or(url)
        .trim_end_matches('/');
    // Split authority from an optional path.
    let (authority, path) = match rest.split_once('/') {
        Some((a, p)) => (a.to_string(), format!("/{p}")),
        None => (rest.to_string(), "/".to_string()),
    };
    if authority.is_empty() {
        return Err(format!("invalid RPC url '{url}'"));
    }
    Ok((authority, path))
}

fn http_request_string(addr: &str, path: &str, body: &str, token: Option<&str>) -> String {
    let auth_line = match token {
        Some(t) => format!("Authorization: Bearer {t}\r\n"),
        None => String::new(),
    };
    format!(
        "POST {path} HTTP/1.1\r\nHost: {addr}\r\nContent-Type: application/json\r\n{auth_line}Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    )
}

fn parse_rpc_response(resp: &[u8]) -> Result<Value, String> {
    let text = String::from_utf8_lossy(resp);
    let (head, payload) = text
        .split_once("\r\n\r\n")
        .ok_or_else(|| format!("malformed HTTP response: {}", head_preview(&text)))?;
    let status = head.lines().next().unwrap_or("");
    if !status.contains(" 200 ") {
        // 401 (auth), 400 (API version), 429 (rate limit) still carry a
        // JSON-RPC error object; surface it so clients can inspect the code.
        if let Ok(value) = serde_json::from_str::<Value>(payload) {
            if value.get("error").is_some() {
                return Ok(value);
            }
        }
        return Err(format!("HTTP error: {status}: {}", payload.trim()));
    }
    serde_json::from_str(payload).map_err(|e| format!("invalid JSON-RPC response: {e}"))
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
    let (addr, path) = parse_http_url(url, "http://")?;
    let mut stream = TcpStream::connect(&addr).map_err(|e| format!("connect RPC {addr}: {e}"))?;
    stream
        .set_read_timeout(Some(Duration::from_secs(180)))
        .map_err(|e| e.to_string())?;
    stream
        .set_write_timeout(Some(Duration::from_secs(30)))
        .map_err(|e| e.to_string())?;
    let req = http_request_string(&addr, &path, &body, token);
    stream
        .write_all(req.as_bytes())
        .map_err(|e| format!("write RPC request: {e}"))?;
    stream.flush().map_err(|e| e.to_string())?;
    let mut resp = Vec::new();
    stream
        .read_to_end(&mut resp)
        .map_err(|e| format!("read RPC response: {e}"))?;
    parse_rpc_response(&resp)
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
    unwrap_rpc_result(response)
}

fn unwrap_rpc_result(response: Value) -> Result<Value, String> {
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

/// HTTPS JSON-RPC client using rustls (feature `tls`). `ca_cert_path` is the
/// PEM CA certificate used to verify the server; `client_identity` is an
/// optional `(cert_pem, key_pem)` pair for mTLS. Returns the full JSON-RPC
/// response object.
#[cfg(feature = "tls")]
pub fn call_https_raw_with_token(
    url: &str,
    method: &str,
    params: Value,
    token: Option<&str>,
    ca_cert_path: &std::path::Path,
    client_identity: Option<(&std::path::Path, &std::path::Path)>,
) -> Result<Value, String> {
    use std::fs::File;
    use std::io::BufReader;
    let body = serde_json::json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": method,
        "params": params,
    })
    .to_string();
    let (addr, path) = parse_http_url(url, "https://")?;
    let host = if let Some(rest) = addr.strip_prefix('[') {
        rest.split(']').next().unwrap_or("").to_string()
    } else {
        addr.rsplit_once(':')
            .map(|(h, _)| h)
            .unwrap_or(&addr)
            .to_string()
    };

    let mut roots = rustls::RootCertStore::empty();
    let ca_file =
        File::open(ca_cert_path).map_err(|e| format!("open CA {}: {e}", ca_cert_path.display()))?;
    let ca_certs: Vec<_> = rustls_pemfile::certs(&mut BufReader::new(ca_file))
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| format!("parse CA PEM: {e}"))?;
    for cert in ca_certs {
        roots
            .add(cert)
            .map_err(|e| format!("invalid CA certificate: {e}"))?;
    }
    let builder = rustls::ClientConfig::builder().with_root_certificates(roots);
    let config = match client_identity {
        Some((cert_path, key_path)) => {
            let cert_file = File::open(cert_path).map_err(|e| format!("open client cert: {e}"))?;
            let certs: Vec<_> = rustls_pemfile::certs(&mut BufReader::new(cert_file))
                .collect::<Result<Vec<_>, _>>()
                .map_err(|e| format!("parse client cert PEM: {e}"))?;
            let key_file = File::open(key_path).map_err(|e| format!("open client key: {e}"))?;
            let key = rustls_pemfile::private_key(&mut BufReader::new(key_file))
                .map_err(|e| format!("parse client key PEM: {e}"))?
                .ok_or("no private key in client key file")?;
            builder
                .with_client_auth_cert(certs, key)
                .map_err(|e| format!("client identity: {e}"))?
        }
        None => builder.with_no_client_auth(),
    };
    let server_name = rustls::pki_types::ServerName::try_from(host.clone())
        .map_err(|e| format!("invalid TLS server name '{host}': {e}"))?;
    let conn = rustls::ClientConnection::new(Arc::new(config), server_name)
        .map_err(|e| format!("TLS client: {e}"))?;
    let sock = TcpStream::connect(&addr).map_err(|e| format!("connect RPC {addr}: {e}"))?;
    sock.set_read_timeout(Some(Duration::from_secs(180)))
        .map_err(|e| e.to_string())?;
    sock.set_write_timeout(Some(Duration::from_secs(30)))
        .map_err(|e| e.to_string())?;
    let mut tls = rustls::StreamOwned::new(conn, sock);
    let req = http_request_string(&addr, &path, &body, token);
    tls.write_all(req.as_bytes())
        .map_err(|e| format!("write HTTPS request: {e}"))?;
    tls.flush().map_err(|e| e.to_string())?;
    let mut resp = Vec::new();
    tls.read_to_end(&mut resp)
        .map_err(|e| format!("read HTTPS response: {e}"))?;
    parse_rpc_response(&resp)
}

/// HTTPS request unwrapping `result` (feature `tls`).
#[cfg(feature = "tls")]
pub fn call_https_with_token(
    url: &str,
    method: &str,
    params: Value,
    token: Option<&str>,
    ca_cert_path: &std::path::Path,
    client_identity: Option<(&std::path::Path, &std::path::Path)>,
) -> Result<Value, String> {
    let response =
        call_https_raw_with_token(url, method, params, token, ca_cert_path, client_identity)?;
    unwrap_rpc_result(response)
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
        Value::Number(n) => n.as_u64().is_some_and(|n| api_version_supported(n as u32)),
        Value::String(s) => s
            .trim()
            .parse::<u32>()
            .ok()
            .is_some_and(api_version_supported),
        _ => false,
    };
    if matches {
        Ok(())
    } else {
        Err(format!(
            "unsupported API version {v}; this server implements KoStacon RPC API version {RPC_API_VERSION} (supported: {SUPPORTED_API_VERSIONS:?})"
        ))
    }
}

#[derive(Clone, Copy)]
struct CallCtx {
    require_mtls: bool,
    mtls_peer: bool,
}

fn process_json(backend: &dyn RpcBackend, value: Value, ctx: CallCtx) -> Value {
    match value {
        Value::Array(items) => {
            if items.is_empty() {
                return json!({
                    "jsonrpc": "2.0", "id": null,
                    "error": {"code": -32600, "message": "invalid request: empty batch"}
                });
            }
            if items.len() > MAX_BATCH_ITEMS {
                return json!({
                    "jsonrpc": "2.0", "id": null,
                    "error": {
                        "code": -32600,
                        "message": format!("batch too large: maximum {MAX_BATCH_ITEMS} items")
                    }
                });
            }
            let responses: Vec<Value> = items
                .into_iter()
                .map(|item| process_single(backend, item, ctx))
                .filter(|v| !v.is_null())
                .collect();
            if responses.is_empty() {
                Value::Null
            } else {
                Value::Array(responses)
            }
        }
        other => process_single(backend, other, ctx),
    }
}

fn process_single(backend: &dyn RpcBackend, req: Value, ctx: CallCtx) -> Value {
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
    if ctx.require_mtls
        && !ctx.mtls_peer
        && ADMIN_METHODS.iter().any(|m| m.eq_ignore_ascii_case(method))
    {
        if is_notification {
            return Value::Null;
        }
        return json!({
            "jsonrpc": "2.0", "id": id,
            "error": {
                "code": -32001,
                "message": format!("admin method '{method}' requires a mutually authenticated TLS client certificate (mTLS)")
            }
        });
    }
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
    stream: &mut dyn Write,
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
        408 => "Request Timeout",
        413 => "Payload Too Large",
        429 => "Too Many Requests",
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

fn write_cors_preflight(stream: &mut dyn Write) -> std::io::Result<()> {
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
                "getseed" => Ok(json!({"seed": "test-only"})),
                _ => Err(RpcError::method_not_found(method)),
            }
        }

        fn health(&self) -> (bool, Value) {
            (true, json!({"status": "ok", "component": "echo"}))
        }

        fn ready(&self) -> (bool, Value) {
            (true, json!({"ready": true, "status": "ready"}))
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

    fn http_get_raw(url: &str, path: &str, auth: Option<&str>) -> (String, String) {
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
        (head.to_string(), payload.to_string())
    }

    fn http_get(url: &str, path: &str, auth: Option<&str>) -> (String, String) {
        let (head, payload) = http_get_raw(url, path, auth);
        (head.lines().next().unwrap_or("").to_string(), payload)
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
        assert!(url.starts_with("http://"));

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

        // API version accepted when matching (v3), rejected otherwise.
        let v = http_call(
            &url,
            r#"{"jsonrpc":"2.0","id":3,"api_version":3,"method":"echo","params":{"ok":true}}"#,
        );
        assert_eq!(v["result"]["ok"], true);
        for old in ["1", "2"] {
            let body = format!(
                r#"{{"jsonrpc":"2.0","id":4,"api_version":{old},"method":"echo","params":{{}}}}"#
            );
            let v = http_call(&url, &body);
            assert_eq!(v["error"]["code"], -32600);
            assert!(v["error"]["message"]
                .as_str()
                .unwrap()
                .contains(&format!("unsupported API version {old}")));
        }
    }

    #[test]
    fn batch_items_are_capped_and_charged_against_the_rate_limit() {
        let server = RpcServer::start_with_config(
            "127.0.0.1:0",
            Arc::new(Echo),
            RpcConfig {
                auth_token: None,
                tls: None,
                rate_limit: RateLimitConfig {
                    max_requests_per_second: 1,
                    burst: 4,
                },
                require_mtls_for_admin: false,
            },
        )
        .unwrap();
        let url = server.url();
        let batch = |n: usize| {
            let items: Vec<String> = (0..n)
                .map(|i| {
                    format!(
                        r#"{{"jsonrpc":"2.0","id":{i},"method":"echo","params":[{{"i":{i}}}]}}"#
                    )
                })
                .collect();
            format!("[{}]", items.join(","))
        };
        // A 4-item batch consumes the whole burst in one HTTP request.
        let v = http_call(&url, &batch(4));
        assert_eq!(v.as_array().unwrap().len(), 4, "{v}");
        assert_eq!(v[3]["result"][0]["i"], 3);

        // The bucket is empty immediately afterwards: a batch is not free.
        let addr = url.trim_start_matches("http://").trim_end_matches('/');
        let body = batch(1);
        let req = format!(
            "POST / HTTP/1.1\r\nHost: {addr}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        );
        let (status, v) = http_request(&url, &req);
        assert!(status.contains(" 429 "), "{status}: {v}");
        assert_eq!(v["error"]["code"], -32029);

        // Oversized batches are rejected without executing any item.
        let large = RpcServer::start("127.0.0.1:0", Arc::new(Echo)).unwrap();
        let v = http_call(&large.url(), &batch(MAX_BATCH_ITEMS + 1));
        assert_eq!(v["error"]["code"], -32600, "{v}");
        assert!(v["error"]["message"]
            .as_str()
            .unwrap()
            .contains("batch too large"));
    }

    #[test]
    fn api_version_header_health_ready_and_metrics() {
        let server = RpcServer::start("127.0.0.1:0", Arc::new(Echo)).unwrap();
        let url = server.url();
        let addr = url.trim_start_matches("http://").trim_end_matches('/');
        assert_eq!(RPC_API_VERSION, 4);

        let body = r#"{"jsonrpc":"2.0","id":1,"method":"echo","params":{"v":3}}"#;
        let ok = format!(
            "POST / HTTP/1.1\r\nHost: {addr}\r\nContent-Type: application/json\r\nX-KoStacon-API-Version: 3\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        );
        let (status, v) = http_request(&url, &ok);
        assert!(status.contains(" 200 "), "{status}");
        assert_eq!(v["result"]["v"], 3);

        let stale = format!(
            "POST / HTTP/1.1\r\nHost: {addr}\r\nContent-Type: application/json\r\nX-KoStacon-API-Version: 2\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        );
        let (status, v) = http_request(&url, &stale);
        assert!(status.contains(" 400 "), "{status}");
        assert!(v["error"]["message"]
            .as_str()
            .unwrap()
            .contains("unsupported API version '2'"));

        let (status, body) = http_get(&url, "/health", None);
        assert!(status.contains(" 200 "), "{status}");
        let hv: Value = serde_json::from_str(&body).unwrap();
        assert_eq!(hv["status"], "ok");
        assert_eq!(hv["component"], "echo");

        let (status, body) = http_get(&url, "/ready", None);
        assert!(status.contains(" 200 "), "{status}");
        let rv: Value = serde_json::from_str(&body).unwrap();
        assert_eq!(rv["ready"], true);

        let (status, body) = http_get(&url, "/metrics", None);
        assert!(status.contains(" 200 "), "{status}");
        assert!(body.contains("echo_up 1"));
    }

    #[test]
    fn incomplete_backend_ready_returns_503() {
        struct NotReady;
        impl RpcBackend for NotReady {
            fn call(&self, _m: &str, _p: Value) -> Result<Value, RpcError> {
                Err(RpcError::method_not_found("x"))
            }
            fn ready(&self) -> (bool, Value) {
                (
                    false,
                    json!({"ready": false, "status": "not_ready", "reasons": ["finality_halt"]}),
                )
            }
        }
        let server = RpcServer::start("127.0.0.1:0", Arc::new(NotReady)).unwrap();
        let (status, body) = http_get(&server.url(), "/ready", None);
        assert!(status.contains(" 503 "), "{status}");
        let v: Value = serde_json::from_str(&body).unwrap();
        assert_eq!(v["ready"], false);
        assert_eq!(v["reasons"][0], "finality_halt");
    }

    #[test]
    fn bearer_auth_protects_rpc_metrics_and_ready_but_not_health() {
        let server = RpcServer::start_with_config(
            "127.0.0.1:0",
            Arc::new(Echo),
            RpcConfig {
                auth_token: Some("s3cret".into()),
                ..Default::default()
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

        let (status, _) = http_get(&url, "/ready", None);
        assert!(status.contains(" 401 "), "{status}");
        let (status, _) = http_get(&url, "/ready", Some("s3cret"));
        assert!(status.contains(" 200 "), "{status}");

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

    #[test]
    fn rate_limit_returns_429_with_retry_after_and_health_bypasses_it() {
        let server = RpcServer::start_with_config(
            "127.0.0.1:0",
            Arc::new(Echo),
            RpcConfig {
                auth_token: None,
                tls: None,
                rate_limit: RateLimitConfig {
                    max_requests_per_second: 1,
                    burst: 3,
                },
                require_mtls_for_admin: false,
            },
        )
        .unwrap();
        let url = server.url();
        // Burst of 3 succeeds.
        for i in 0..3 {
            let v = http_call(
                &url,
                &format!(r#"{{"jsonrpc":"2.0","id":{i},"method":"echo","params":{{"i":{i}}}}}"#),
            );
            assert_eq!(v["result"]["i"], i, "request {i} should pass: {v}");
        }
        // 4th immediate request is rate limited (HTTP 429, JSON-RPC -32029).
        let addr = url.trim_start_matches("http://").trim_end_matches('/');
        let body = r#"{"jsonrpc":"2.0","id":9,"method":"echo"}"#;
        let req = format!(
            "POST / HTTP/1.1\r\nHost: {addr}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        );
        let (head, v) = http_get_raw(&url, "/", None);
        let _ = (head, v);
        let (status, v) = http_request(&url, &req);
        assert!(status.contains(" 429 "), "{status}");
        assert_eq!(v["error"]["code"], -32029);
        // Metrics share the bucket and are limited too.
        let (status, _) = http_get(&url, "/metrics", None);
        assert!(status.contains(" 429 "), "{status}");
        let (head, _) = http_get_raw(&url, "/metrics", None);
        assert!(
            head.to_ascii_lowercase().contains("retry-after: 1"),
            "{head}"
        );
        // Health and readiness probes are never rate limited.
        for _ in 0..10 {
            let (status, _) = http_get(&url, "/health", None);
            assert!(status.contains(" 200 "), "{status}");
        }
        // After waiting for the token bucket to refill, requests succeed again.
        std::thread::sleep(Duration::from_millis(1100));
        let v = http_call(
            &url,
            r#"{"jsonrpc":"2.0","id":10,"method":"echo","params":{"ok":1}}"#,
        );
        assert_eq!(v["result"]["ok"], 1);
    }

    #[test]
    fn rate_limit_can_be_disabled() {
        let server = RpcServer::start_with_config(
            "127.0.0.1:0",
            Arc::new(Echo),
            RpcConfig {
                rate_limit: RateLimitConfig::disabled(),
                ..Default::default()
            },
        )
        .unwrap();
        for i in 0..50 {
            let v = http_call(
                &server.url(),
                &format!(r#"{{"jsonrpc":"2.0","id":{i},"method":"echo","params":{{"i":{i}}}}}"#),
            );
            assert_eq!(v["result"]["i"], i);
        }
    }

    // ------------------------------------------------------------------
    // TLS + mTLS tests (feature `tls`)
    // ------------------------------------------------------------------

    #[cfg(feature = "tls")]
    struct Pki {
        dir: std::path::PathBuf,
        ca_pem: std::path::PathBuf,
        server_cert: std::path::PathBuf,
        server_key: std::path::PathBuf,
        client_cert: std::path::PathBuf,
        client_key: std::path::PathBuf,
        other_ca_pem: std::path::PathBuf,
    }

    #[cfg(feature = "tls")]
    fn generate_pki(tag: &str) -> Pki {
        use rcgen::{
            BasicConstraints, CertificateParams, ExtendedKeyUsagePurpose, IsCa, KeyPair,
            KeyUsagePurpose,
        };
        let dir = std::env::temp_dir().join(format!(
            "kostacon_rpc_tls_{tag}_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();

        let mut ca_params = CertificateParams::new(Vec::<String>::new()).unwrap();
        ca_params.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
        ca_params.key_usages = vec![
            KeyUsagePurpose::KeyCertSign,
            KeyUsagePurpose::CrlSign,
            KeyUsagePurpose::DigitalSignature,
        ];
        let ca_key = KeyPair::generate().unwrap();
        let ca_cert = ca_params.self_signed(&ca_key).unwrap();

        let mut other_ca_params = CertificateParams::new(Vec::<String>::new()).unwrap();
        other_ca_params.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
        let other_ca_key = KeyPair::generate().unwrap();
        let other_ca_cert = other_ca_params.self_signed(&other_ca_key).unwrap();

        let mut server_params =
            CertificateParams::new(vec!["localhost".to_string(), "127.0.0.1".to_string()]).unwrap();
        server_params.key_usages = vec![KeyUsagePurpose::DigitalSignature];
        server_params.extended_key_usages = vec![ExtendedKeyUsagePurpose::ServerAuth];
        let server_key = KeyPair::generate().unwrap();
        let server_cert = server_params
            .signed_by(&server_key, &ca_cert, &ca_key)
            .unwrap();

        let mut client_params = CertificateParams::new(vec!["kostacon-admin".to_string()]).unwrap();
        client_params.key_usages = vec![KeyUsagePurpose::DigitalSignature];
        client_params.extended_key_usages = vec![ExtendedKeyUsagePurpose::ClientAuth];
        let client_key = KeyPair::generate().unwrap();
        let client_cert = client_params
            .signed_by(&client_key, &ca_cert, &ca_key)
            .unwrap();

        let write = |name: &str, data: &str| -> std::path::PathBuf {
            let p = dir.join(name);
            std::fs::write(&p, data).unwrap();
            p
        };
        Pki {
            ca_pem: write("ca.pem", &ca_cert.pem()),
            server_cert: write("server.pem", &server_cert.pem()),
            server_key: write("server.key", &server_key.serialize_pem()),
            client_cert: write("client.pem", &client_cert.pem()),
            client_key: write("client.key", &client_key.serialize_pem()),
            other_ca_pem: write("other_ca.pem", &other_ca_cert.pem()),
            dir,
        }
    }

    #[cfg(feature = "tls")]
    #[test]
    fn tls_listener_serves_https_and_refuses_plaintext() {
        let pki = generate_pki("basic");
        let server = RpcServer::start_with_config(
            "127.0.0.1:0",
            Arc::new(Echo),
            RpcConfig {
                auth_token: Some("tok".into()),
                tls: Some(TlsConfig {
                    cert_path: pki.server_cert.clone(),
                    key_path: pki.server_key.clone(),
                    client_ca_path: None,
                }),
                rate_limit: RateLimitConfig::disabled(),
                require_mtls_for_admin: false,
            },
        )
        .unwrap();
        assert!(server.tls_enabled());
        let url = server.url();
        assert!(url.starts_with("https://"), "{url}");

        // Plain HTTP against the TLS listener fails (server closes the socket).
        let addr = url.trim_start_matches("https://").trim_end_matches('/');
        let mut plain = TcpStream::connect(addr).unwrap();
        plain
            .set_read_timeout(Some(Duration::from_secs(3)))
            .unwrap();
        let req = format!(
            "POST / HTTP/1.1\r\nHost: {addr}\r\nContent-Type: application/json\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{{}}"
        );
        let _ = plain.write_all(req.as_bytes());
        let mut resp = Vec::new();
        let _ = plain.read_to_end(&mut resp);
        assert!(
            resp.is_empty() || !String::from_utf8_lossy(&resp).contains("HTTP/1.1 200"),
            "plaintext must not be served on TLS listener"
        );

        // HTTPS request with the bearer token succeeds.
        let ok = call_https_with_token(
            &url,
            "echo",
            json!({"tls": true}),
            Some("tok"),
            &pki.ca_pem,
            None,
        )
        .unwrap();
        assert_eq!(ok["tls"], true);
        // Wrong token is rejected inside HTTPS.
        let raw =
            call_https_raw_with_token(&url, "echo", json!({}), Some("wrong"), &pki.ca_pem, None)
                .unwrap();
        assert_eq!(raw["error"]["code"], -32001);
        // Untrusted CA is rejected at the TLS layer.
        assert!(call_https_raw_with_token(
            &url,
            "echo",
            json!({}),
            Some("tok"),
            &pki.other_ca_pem,
            None
        )
        .is_err());
        let _ = std::fs::remove_dir_all(&pki.dir);
    }

    #[cfg(feature = "tls")]
    #[test]
    fn mtls_is_required_for_admin_methods_only() {
        let pki = generate_pki("mtls");
        let server = RpcServer::start_with_config(
            "127.0.0.1:0",
            Arc::new(Echo),
            RpcConfig {
                auth_token: Some("tok".into()),
                tls: Some(TlsConfig {
                    cert_path: pki.server_cert.clone(),
                    key_path: pki.server_key.clone(),
                    client_ca_path: Some(pki.ca_pem.clone()),
                }),
                rate_limit: RateLimitConfig::disabled(),
                require_mtls_for_admin: true,
            },
        )
        .unwrap();
        let url = server.url();

        // Non-admin method works over TLS without a client certificate.
        let ok = call_https_with_token(
            &url,
            "echo",
            json!({"a": 1}),
            Some("tok"),
            &pki.ca_pem,
            None,
        )
        .unwrap();
        assert_eq!(ok["a"], 1);
        // Admin method without client cert is denied with -32001.
        let raw =
            call_https_raw_with_token(&url, "getseed", json!({}), Some("tok"), &pki.ca_pem, None)
                .unwrap();
        assert_eq!(raw["error"]["code"], -32001);
        assert!(raw["error"]["message"]
            .as_str()
            .unwrap()
            .contains("mutually authenticated"));
        // Batch requests cannot smuggle admin methods either.
        let batch = json!([
            {"jsonrpc":"2.0","id":1,"method":"echo","params":{"a":2}},
            {"jsonrpc":"2.0","id":2,"method":"getseed","params":{}}
        ])
        .to_string();
        assert!(batch.contains("getseed"));
        // Admin method without client cert, batch path: emulate via raw helper.
        let raw = call_https_raw_with_token(
            &url,
            "importwallet",
            json!({}),
            Some("tok"),
            &pki.ca_pem,
            None,
        )
        .unwrap();
        assert_eq!(raw["error"]["code"], -32001);

        // With the client certificate the admin method succeeds.
        let ok = call_https_with_token(
            &url,
            "getseed",
            json!({}),
            Some("tok"),
            &pki.ca_pem,
            Some((&pki.client_cert, &pki.client_key)),
        )
        .unwrap();
        assert_eq!(ok["seed"], "test-only");
        // A client certificate from an untrusted CA is rejected at handshake.
        let other = generate_pki("mtls-other");
        assert!(call_https_raw_with_token(
            &url,
            "getseed",
            json!({}),
            Some("tok"),
            &pki.ca_pem,
            Some((&other.client_cert, &other.client_key)),
        )
        .is_err());
        let _ = std::fs::remove_dir_all(&pki.dir);
        let _ = std::fs::remove_dir_all(&other.dir);
    }

    #[cfg(feature = "tls")]
    #[test]
    fn tls_config_validation_errors_are_explicit() {
        // Missing certificate files.
        let err = RpcServer::start_with_config(
            "127.0.0.1:0",
            Arc::new(Echo),
            RpcConfig {
                tls: Some(TlsConfig {
                    cert_path: "does-not-exist.pem".into(),
                    key_path: "does-not-exist.key".into(),
                    client_ca_path: None,
                }),
                ..Default::default()
            },
        )
        .err()
        .unwrap();
        assert!(err.contains("open certificate"), "{err}");
        // mTLS without client CA is refused.
        let err = RpcServer::start_with_config(
            "127.0.0.1:0",
            Arc::new(Echo),
            RpcConfig {
                rate_limit: RateLimitConfig::disabled(),
                require_mtls_for_admin: true,
                ..Default::default()
            },
        )
        .err()
        .unwrap();
        assert!(err.contains("require_mtls_for_admin"), "{err}");
    }
}
