//! Loopback HTTP server, embedded SPA assets and the JSON API for the local web
//! GUI.
//!
//! The server is deliberately boring: one `Mutex<WalletManager>` guarded by a
//! thread-per-connection HTTP loop, no logging and no network access other
//! than the wallet-core chain client talking to the configured node.

use crate::guard;
use crate::http::{self, ReadError, Request, Response, MAX_BODY_BYTES};
use kostacon_wallet_core::i18n::catalog as load_catalog;
use kostacon_wallet_core::settings::{validate_node_url, validate_wallet_name, MAX_AUTOLOCK_SECS};
use kostacon_wallet_core::uri::{MAX_LABEL_CHARS, MAX_MESSAGE_CHARS};
use kostacon_wallet_core::{
    format_atomic_kst, parse_kst_to_atomic, password_strength, unix_now, validate_address,
    validate_mnemonic, validate_new_password, validate_send_with_fee, ChainClient, ContactDraft,
    ErrorCategory, Field, FieldError, Language, PaymentUri, QrCode, RpcChainClient, SecretString,
    SendReceipt, SettingsPatch, SyncSummary, Theme, ValidatedSend, WalletError, WalletManager,
    MAX_RESTORE_ADDRESS_GAP, RESTORE_ADDRESS_GAP, SEED_CONFIRM_PHRASE, SEED_EXPORT_WARNING,
    SEND_CONFIRM_PHRASE, WALLET_CORE_VERSION, WALLET_FORMAT,
};
use serde_json::{json, Map, Value};
use std::collections::HashMap;
use std::io::{BufReader, ErrorKind};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Duration;
use zeroize::Zeroizing;

const INDEX_HTML: &str = include_str!("assets/index.html");
const APP_CSS: &str = include_str!("assets/app.css");
const APP_JS: &str = include_str!("assets/app.js");
const FAVICON_SVG: &str = include_str!("assets/favicon.svg");

/// Token placeholder inside the embedded HTML shell. Replaced at serve time
/// with the per-process random session token.
const TOKEN_PLACEHOLDER: &str = "{{KOSTACON_TOKEN}}";

/// Upper bound on concurrently handled connections. Loopback browsers only
/// open a handful; this keeps a misbehaving local client from spawning threads
/// without bound.
const MAX_CONNECTIONS: usize = 64;

/// Startup options for [`GuiServer`]. The browser is launched by the binary,
/// not by the library, so embedding the server never opens windows.
#[derive(Clone, Debug, Default)]
pub struct GuiConfig {
    /// Data directory. `None` uses `WalletManager::open_default()`
    /// (`KOSTACON_HOME` or `~/.kostacon`).
    pub home: Option<PathBuf>,
    /// One-run node URL override. It is **not** persisted to settings.
    pub node: Option<String>,
    /// Bearer token for the node JSON-RPC endpoint. When `None`, the server
    /// falls back to the `KOSTACON_RPC_TOKEN` environment variable. The token
    /// is kept in memory only and redacted from `Debug` output.
    pub rpc_token: Option<SecretString>,
    /// Loopback TCP port. `0` asks the OS for an ephemeral port.
    pub port: u16,
}

struct ChainState {
    client: Arc<dyn ChainClient>,
    rpc: Option<Arc<RpcChainClient>>,
    url: String,
    overridden: bool,
    has_token: bool,
}

struct Shared {
    manager: Mutex<WalletManager>,
    chain: Mutex<ChainState>,
    rpc_token: Option<SecretString>,
    token: String,
    port: u16,
    catalogs: Mutex<HashMap<&'static str, Arc<Value>>>,
}

impl Shared {
    fn chain_client(&self) -> Arc<dyn ChainClient> {
        self.chain
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .client
            .clone()
    }
}

fn build_rpc_chain(
    url: &str,
    token: Option<SecretString>,
    overridden: bool,
) -> Result<ChainState, WalletError> {
    let rpc = Arc::new(RpcChainClient::new(url, token)?);
    let has_token = rpc.has_token();
    let effective_url = rpc.url().to_string();
    let client: Arc<dyn ChainClient> = rpc.clone();
    Ok(ChainState {
        client,
        rpc: Some(rpc),
        url: effective_url,
        overridden,
        has_token,
    })
}

/// A running loopback GUI server. Dropping it stops the accept loop, wakes it
/// with a self-connection and joins every connection thread (graceful shutdown
/// for tests and embedders).
pub struct GuiServer {
    addr: SocketAddr,
    token: String,
    stop: Arc<AtomicBool>,
    accept_thread: Option<JoinHandle<()>>,
    connections: Arc<Mutex<Vec<JoinHandle<()>>>>,
}

impl std::fmt::Debug for GuiServer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // The session token is intentionally omitted.
        f.debug_struct("GuiServer")
            .field("addr", &self.addr)
            .field("token", &"[REDACTED]")
            .finish()
    }
}

impl GuiServer {
    /// Open the wallet data directory, build the node client and start serving
    /// on `127.0.0.1:<port>` (IPv4 loopback only).
    pub fn start(config: &GuiConfig) -> Result<Self, WalletError> {
        let manager = match &config.home {
            Some(home) => WalletManager::open(home)?,
            None => WalletManager::open_default()?,
        };
        let rpc_token = config.rpc_token.clone().or_else(|| {
            std::env::var("KOSTACON_RPC_TOKEN")
                .ok()
                .filter(|token| !token.is_empty())
                .map(SecretString::new)
        });
        let overridden = config.node.is_some();
        let node_url = match &config.node {
            Some(url) => url.clone(),
            None => manager.settings().node_url.clone(),
        };
        let chain_state = build_rpc_chain(&node_url, rpc_token.clone(), overridden)?;

        let listener = TcpListener::bind(("127.0.0.1", config.port)).map_err(|err| {
            WalletError::Io(format!(
                "cannot bind loopback 127.0.0.1:{}: {err}",
                config.port
            ))
        })?;
        let addr = listener
            .local_addr()
            .map_err(|err| WalletError::Io(format!("cannot read server address: {err}")))?;
        listener
            .set_nonblocking(true)
            .map_err(|err| WalletError::Io(format!("cannot configure listener: {err}")))?;

        let token = guard::generate_session_token();
        let catalogs = Mutex::new(HashMap::new());
        let shared = Arc::new(Shared {
            manager: Mutex::new(manager),
            chain: Mutex::new(chain_state),
            rpc_token,
            token: token.clone(),
            port: addr.port(),
            catalogs,
        });
        let stop = Arc::new(AtomicBool::new(false));
        let connections: Arc<Mutex<Vec<JoinHandle<()>>>> = Arc::new(Mutex::new(Vec::new()));
        let active = Arc::new(AtomicUsize::new(0));

        let accept_stop = Arc::clone(&stop);
        let accept_shared = Arc::clone(&shared);
        let accept_connections = Arc::clone(&connections);
        let accept_active = Arc::clone(&active);
        let accept_thread = thread::Builder::new()
            .name("kostacon-gui-accept".to_string())
            .spawn(move || {
                while !accept_stop.load(Ordering::SeqCst) {
                    match listener.accept() {
                        Ok((mut stream, _peer)) => {
                            if accept_active.fetch_add(1, Ordering::SeqCst) > MAX_CONNECTIONS {
                                accept_active.fetch_sub(1, Ordering::SeqCst);
                                let response = ApiError::new(
                                    503,
                                    "busy",
                                    "too many concurrent local connections",
                                )
                                .into_response();
                                let _ = http::write_response(&mut stream, &response);
                                continue;
                            }
                            let connection_shared = Arc::clone(&accept_shared);
                            let connection_active = Arc::clone(&accept_active);
                            let spawned = thread::Builder::new()
                                .name("kostacon-gui-http".to_string())
                                .spawn(move || {
                                    handle_connection(stream, &connection_shared);
                                    connection_active.fetch_sub(1, Ordering::SeqCst);
                                });
                            match spawned {
                                Ok(handle) => {
                                    let mut handles = accept_connections
                                        .lock()
                                        .unwrap_or_else(|poisoned| poisoned.into_inner());
                                    handles.push(handle);
                                    if handles.len() > 128 {
                                        // Reap finished threads so a long-running
                                        // server does not accumulate handles.
                                        let mut live = Vec::with_capacity(handles.len());
                                        for handle in handles.drain(..) {
                                            if handle.is_finished() {
                                                let _ = handle.join();
                                            } else {
                                                live.push(handle);
                                            }
                                        }
                                        *handles = live;
                                    }
                                }
                                Err(_) => {
                                    accept_active.fetch_sub(1, Ordering::SeqCst);
                                }
                            }
                        }
                        Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => {
                            thread::sleep(Duration::from_millis(5));
                        }
                        Err(err) if err.kind() == std::io::ErrorKind::Interrupted => continue,
                        Err(_) => break,
                    }
                }
            })
            .map_err(|err| WalletError::Io(format!("cannot start accept thread: {err}")))?;

        Ok(Self {
            addr,
            token,
            stop,
            accept_thread: Some(accept_thread),
            connections,
        })
    }

    /// Socket address actually bound (useful when `port` was 0).
    pub fn addr(&self) -> SocketAddr {
        self.addr
    }

    /// TCP port actually bound.
    pub fn port(&self) -> u16 {
        self.addr.port()
    }

    /// Base URL of the GUI (`http://127.0.0.1:<port>/`). Safe to print: the
    /// session token is never part of the URL.
    pub fn url(&self) -> String {
        format!("http://127.0.0.1:{}/", self.addr.port())
    }

    /// The in-memory session token, used by tests to authenticate `/api/*`
    /// requests (the browser gets it through the bootstrap meta tag).
    pub fn token(&self) -> &str {
        &self.token
    }

    /// Stop accepting connections and join all server threads. Also called by
    /// `Drop`; calling it twice is harmless.
    pub fn shutdown(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        // Wake the non-blocking accept loop promptly.
        let _ = TcpStream::connect_timeout(&self.addr, Duration::from_millis(200));
        if let Some(handle) = self.accept_thread.take() {
            let _ = handle.join();
        }
        let handles: Vec<JoinHandle<()>> = {
            let mut guard = self
                .connections
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            std::mem::take(&mut *guard)
        };
        for handle in handles {
            let _ = handle.join();
        }
    }
}

impl Drop for GuiServer {
    fn drop(&mut self) {
        self.shutdown();
    }
}

fn handle_connection(mut stream: TcpStream, shared: &Arc<Shared>) {
    // Bounded I/O so a stalled local client cannot pin a thread forever.
    let _ = stream.set_read_timeout(Some(Duration::from_secs(10)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(30)));
    let _ = stream.set_nodelay(true);
    let Ok(read_half) = stream.try_clone() else {
        return;
    };
    let mut reader = BufReader::new(read_half);
    let response = match http::read_request(&mut reader, MAX_BODY_BYTES) {
        Ok(Some(request)) => route(shared, &request),
        Ok(None) => return,
        Err(ReadError::Http(err)) => {
            ApiError::new(err.status(), err.code(), err.message()).into_response()
        }
        Err(ReadError::Io(err)) => {
            // A socket timeout is reported as 408; a client that simply went
            // away gets no response.
            if matches!(err.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) {
                let response = ApiError::new(
                    408,
                    "request_timeout",
                    "the request was not completed in time",
                )
                .into_response();
                let _ = http::write_response(&mut stream, &response);
            }
            return;
        }
    };
    let _ = http::write_response(&mut stream, &response);
}

fn is_api_path(path: &str) -> bool {
    path == "/api" || path.starts_with("/api/")
}

fn is_state_changing_method(method: &str) -> bool {
    matches!(method, "POST" | "PUT" | "PATCH" | "DELETE")
}

/// The complete request gate: Host check for everything, session-token check
/// for `/api/*`, same-origin check for state-changing API calls, fixed routes
/// for static assets. No CORS headers are ever produced.
fn route(shared: &Arc<Shared>, request: &Request) -> Response {
    let hosts = request.header_values("host");
    if hosts.len() != 1 || !guard::host_allowed(hosts.first().copied(), shared.port) {
        return ApiError::new(
            403,
            "forbidden_host",
            "invalid Host header; use 127.0.0.1 or localhost with the GUI port",
        )
        .into_response();
    }

    if is_api_path(&request.path) {
        let tokens = request.header_values("x-kostacon-token");
        let provided = if tokens.len() == 1 {
            Some(tokens[0])
        } else {
            None
        };
        if !guard::token_matches(&shared.token, provided) {
            return ApiError::new(
                401,
                "unauthorized",
                "missing or invalid X-Kostacon-Token header",
            )
            .into_response();
        }
        if is_state_changing_method(&request.method) {
            let origins = request.header_values("origin");
            // More than one Origin header is never legitimate. `None` (header
            // absent) is allowed for non-browser API clients; see guard.rs.
            if origins.len() > 1 || !guard::origin_allowed(origins.first().copied(), shared.port) {
                return ApiError::new(
                    403,
                    "forbidden_origin",
                    "cross-origin state-changing requests are not allowed",
                )
                .into_response();
            }
        }
        return match dispatch_api(shared, request) {
            Ok(response) => response,
            Err(error) => error.into_response(),
        };
    }

    static_route(shared, request)
}

fn static_route(shared: &Arc<Shared>, request: &Request) -> Response {
    if request.method != "GET" {
        return ApiError::new(
            405,
            "method_not_allowed",
            "method not allowed for this resource",
        )
        .with_allow("GET")
        .into_response();
    }
    match request.path.as_str() {
        "/" | "/index.html" => {
            Response::text(200, http::MIME_HTML, render_index_html(&shared.token))
        }
        "/app.css" => Response::text(200, http::MIME_CSS, APP_CSS),
        "/app.js" => Response::text(200, http::MIME_JS, APP_JS),
        "/favicon.svg" => Response::text(200, http::MIME_SVG, FAVICON_SVG),
        _ => ApiError::new(404, "not_found", "resource not found").into_response(),
    }
}

/// The SPA shell with the per-process session token injected into the
/// bootstrap `<meta>` tag. The token is hex so no HTML escaping is required.
fn render_index_html(token: &str) -> String {
    INDEX_HTML.replace(TOKEN_PLACEHOLDER, token)
}

// ---------------------------------------------------------------------------
// Structured errors
// ---------------------------------------------------------------------------

/// An API error rendered as `{"ok":false,"error":{"code","message","field"?}}`.
#[derive(Debug)]
struct ApiError {
    status: u16,
    code: String,
    message: String,
    field: Option<String>,
    allow: Option<&'static str>,
    hint: Option<String>,
}

impl ApiError {
    fn new(status: u16, code: &str, message: impl Into<String>) -> Self {
        Self {
            status,
            code: code.to_string(),
            message: message.into(),
            field: None,
            allow: None,
            hint: None,
        }
    }

    fn validation(status: u16, code: &str, message: impl Into<String>, field: &str) -> Self {
        Self {
            status,
            code: code.to_string(),
            message: message.into(),
            field: Some(field.to_string()),
            allow: None,
            hint: None,
        }
    }

    fn with_allow(mut self, allow: &'static str) -> Self {
        self.allow = Some(allow);
        self
    }

    /// Convert a wallet-core form error, keeping its stable code and field.
    fn from_field(status: u16, error: FieldError) -> Self {
        let message = error.message;
        let api = Self::validation(
            status,
            &error.code,
            message.clone(),
            core_field(error.field),
        );
        with_human_hint(api, &message)
    }

    fn into_response(self) -> Response {
        let mut error = Map::new();
        error.insert("code".to_string(), Value::String(self.code));
        error.insert("message".to_string(), Value::String(self.message));
        if let Some(field) = self.field {
            error.insert("field".to_string(), Value::String(field));
        }
        if let Some(hint) = self.hint {
            error.insert("hint".to_string(), Value::String(hint));
        }
        let mut response = Response::json(
            self.status,
            &json!({"ok": false, "error": Value::Object(error)}),
        );
        if let Some(allow) = self.allow {
            response = response.header("Allow", allow);
        }
        response
    }
}

fn ok(data: Value) -> Response {
    Response::json(200, &json!({"ok": true, "data": data}))
}

fn core_field(field: Field) -> &'static str {
    match field {
        Field::Address => "address",
        Field::Amount => "amount",
        Field::Fee => "fee",
        Field::Password => "password",
        Field::Mnemonic => "mnemonic",
        Field::General => "general",
    }
}

/// Attach a concrete next step for the error classes a first-time user hits
/// most often (node down, bad address, wrong password, insufficient funds).
fn with_human_hint(mut api: ApiError, message: &str) -> ApiError {
    let human = kostacon_wallet_core::humanize_message(message);
    if matches!(
        human.category,
        ErrorCategory::NodeNotRunning
            | ErrorCategory::NodeUnauthorized
            | ErrorCategory::InvalidPassword
            | ErrorCategory::InvalidAddress
            | ErrorCategory::InsufficientFunds
    ) {
        api.hint = Some(human.hint);
    }
    api
}

/// Map a wallet-core error to HTTP. Only stable codes and user-facing messages
/// leave the server; secrets are never part of these errors.
fn wallet_api_error(error: WalletError) -> ApiError {
    let code = error.code();
    // v0.5.1: include the humanized explanation and next step alongside the
    // stable machine code so the SPA never has to show raw transport errors.
    let human = kostacon_wallet_core::humanize_error(&error);
    let message = human.title.clone();
    let (status, field) = match &error {
        WalletError::Io(_) => (500, None),
        WalletError::WalletNotFound(_) => (404, None),
        WalletError::WalletAlreadyExists(_) => (409, Some("name")),
        WalletError::NoActiveWallet => (409, None),
        WalletError::Locked => (401, None),
        WalletError::InvalidPassword => (401, None),
        WalletError::InvalidInput(_) => (400, None),
        WalletError::Backup(_) => (400, None),
        WalletError::Contact(_) => (400, None),
        WalletError::Chain(_) => (502, None),
        WalletError::Core(_) => (400, None),
        WalletError::Serde(_) => (500, None),
        WalletError::ConfirmationRequired(_) => (400, None),
    };
    let mut api = match field {
        Some(field) => ApiError::validation(status, code, message, field),
        None => ApiError::new(status, code, message),
    };
    api.hint = Some(human.hint);
    api
}

/// Send-path errors keep their field association so the form can highlight the
/// right input rather than showing a generic banner.
fn send_wallet_error(error: WalletError) -> ApiError {
    if let WalletError::InvalidInput(message) = &error {
        if message.contains("insufficient spendable balance") {
            return with_human_hint(
                ApiError::validation(400, "insufficient_funds", message.clone(), "amount"),
                message,
            );
        }
        if message.contains("below the wallet dust limit") {
            return with_human_hint(
                ApiError::validation(400, "below_dust", message.clone(), "amount"),
                message,
            );
        }
        if message.contains("amount must be greater than zero") {
            return ApiError::validation(400, "amount_zero", message.clone(), "amount");
        }
        if message.contains("fee must be at least") {
            return ApiError::validation(400, "fee_too_low", message.clone(), "fee");
        }
    }
    if let WalletError::ConfirmationRequired(message) = &error {
        return ApiError::validation(400, "confirmation_required", message.clone(), "confirm");
    }
    wallet_api_error(error)
}

fn contact_api_error(error: WalletError) -> ApiError {
    if let WalletError::Contact(message) = &error {
        let lower = message.to_ascii_lowercase();
        let (status, code, field) = if lower.contains("not found") {
            (404, "contact_not_found", "id")
        } else if lower.contains("already exists") || lower.contains("already uses this address") {
            (409, "contact_exists", "address")
        } else if lower.contains("invalid contact address") {
            (400, "invalid_address", "address")
        } else if lower.contains("name must not be empty") {
            (400, "name_required", "name")
        } else if lower.contains("contact name") {
            (400, "invalid_name", "name")
        } else if lower.contains("note") {
            (400, "invalid_note", "note")
        } else {
            (400, "invalid_contacts", "json")
        };
        return ApiError::validation(status, code, message.clone(), field);
    }
    wallet_api_error(error)
}

fn import_backup_error(error: WalletError) -> ApiError {
    match &error {
        WalletError::InvalidPassword => {
            let human = kostacon_wallet_core::humanize_error(&error);
            let mut api =
                ApiError::validation(400, "invalid_password", human.title, "backup_password");
            api.hint = Some(human.hint);
            api
        }
        WalletError::WalletAlreadyExists(_) => {
            ApiError::validation(409, "wallet_already_exists", error.to_string(), "name")
        }
        WalletError::Backup(_) | WalletError::Serde(_) => {
            ApiError::validation(400, "invalid_backup", error.to_string(), "backup")
        }
        _ => wallet_api_error(error),
    }
}

// ---------------------------------------------------------------------------
// Request body helpers
// ---------------------------------------------------------------------------

fn parse_json_body(request: &Request) -> Result<Value, ApiError> {
    if request.body.is_empty() {
        // Empty body == `{}` so body-less POSTs (`lock`, `tick`) work whether or
        // not the client sent a Content-Type header.
        return Ok(Value::Object(Map::new()));
    }
    let content_type = request.header("content-type").unwrap_or("");
    let media_type = content_type.split(';').next().unwrap_or("").trim();
    if !media_type.eq_ignore_ascii_case("application/json") {
        return Err(ApiError::new(
            415,
            "unsupported_media_type",
            "Content-Type must be application/json",
        ));
    }
    let value: Value = serde_json::from_slice(&request.body)
        .map_err(|_| ApiError::new(400, "invalid_json", "request body is not valid JSON"))?;
    match value {
        Value::Object(_) => Ok(value),
        _ => Err(ApiError::new(
            400,
            "invalid_json",
            "request body must be a JSON object",
        )),
    }
}

fn required_str<'a>(body: &'a Value, key: &str, field: &str) -> Result<&'a str, ApiError> {
    match body.get(key) {
        Some(Value::String(value)) => Ok(value.as_str()),
        Some(Value::Null) | None => Err(ApiError::validation(
            400,
            "required",
            format!("'{field}' is required"),
            field,
        )),
        Some(_) => Err(ApiError::validation(
            400,
            "invalid_type",
            format!("'{field}' must be a string"),
            field,
        )),
    }
}

fn optional_str<'a>(body: &'a Value, key: &str, field: &str) -> Result<Option<&'a str>, ApiError> {
    match body.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(value)) => Ok(Some(value.as_str())),
        Some(_) => Err(ApiError::validation(
            400,
            "invalid_type",
            format!("'{field}' must be a string"),
            field,
        )),
    }
}

fn optional_u64(body: &Value, key: &str, field: &str) -> Result<Option<u64>, ApiError> {
    match body.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(value) => value.as_u64().map(Some).ok_or_else(|| {
            ApiError::validation(
                400,
                "invalid_type",
                format!("'{field}' must be a non-negative integer"),
                field,
            )
        }),
    }
}

fn required_u64(body: &Value, key: &str, field: &str) -> Result<u64, ApiError> {
    optional_u64(body, key, field)?.ok_or_else(|| {
        ApiError::validation(400, "required", format!("'{field}' is required"), field)
    })
}

// ---------------------------------------------------------------------------
// State, catalogs and shared helpers
// ---------------------------------------------------------------------------

/// Lock the manager and apply the idle timer before running `action`. Every
/// request that reads or mutates wallet state goes through this so auto-lock is
/// enforced server-side, not just by the UI.
fn with_manager<T>(
    shared: &Shared,
    action: impl FnOnce(&mut WalletManager) -> Result<T, ApiError>,
) -> Result<T, ApiError> {
    let mut manager = shared
        .manager
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    manager.expire_if_idle();
    action(&mut manager)
}

fn state_json(shared: &Shared, manager: &WalletManager) -> Result<Value, ApiError> {
    let wallets = manager.list_wallets().map_err(wallet_api_error)?;
    let settings = serde_json::to_value(manager.settings()).map_err(|_| {
        ApiError::new(
            500,
            "serialization_error",
            "settings could not be serialized",
        )
    })?;
    let (node_url, overridden, has_token) = {
        let chain = shared
            .chain
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        (chain.url.clone(), chain.overridden, chain.has_token)
    };
    let autolock_remaining_secs = manager
        .autolock_remaining()
        .map(|duration| duration.as_secs());
    Ok(json!({
        "version": env!("CARGO_PKG_VERSION"),
        "core_version": WALLET_CORE_VERSION,
        "protocol": {
            "network": "testnet",
            "wallet_format": WALLET_FORMAT,
            "rpc_api": 3,
        },
        "wallets": wallets,
        "settings": settings,
        "unlocked": manager.is_unlocked(),
        "locked": manager.is_locked(),
        "active_wallet": manager.active_wallet_name(),
        "current_wallet": manager.current_wallet_name(),
        "node": {"url": node_url, "overridden": overridden, "has_token": has_token},
        "autolock_remaining_secs": autolock_remaining_secs,
        "confirm_phrases": {"send": SEND_CONFIRM_PHRASE, "seed": SEED_CONFIRM_PHRASE},
        "seed_warning": SEED_EXPORT_WARNING,
        "max_body_bytes": MAX_BODY_BYTES,
    }))
}

/// Return `data` with the fresh `state` object attached.
fn ok_with_state(
    shared: &Shared,
    manager: &WalletManager,
    mut data: Value,
) -> Result<Response, ApiError> {
    let state = state_json(shared, manager)?;
    if let Value::Object(ref mut map) = data {
        map.insert("state".to_string(), state);
    }
    Ok(ok(data))
}

fn catalog_json(shared: &Shared, language: Language) -> Result<Arc<Value>, ApiError> {
    let mut cache = shared
        .catalogs
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(cached) = cache.get(language.code()) {
        return Ok(Arc::clone(cached));
    }
    let messages = load_catalog(language).map_err(|_| {
        ApiError::new(
            500,
            "catalog_error",
            "the embedded translation catalog is invalid",
        )
    })?;
    let value = Arc::new(serde_json::to_value(messages).map_err(|_| {
        ApiError::new(
            500,
            "catalog_error",
            "the embedded translation catalog could not be serialized",
        )
    })?);
    cache.insert(language.code(), Arc::clone(&value));
    Ok(value)
}

/// The four balance values as atomics plus canonical decimal KST strings so
/// JavaScript never has to do 64-bit integer math.
fn balance_json(summary: &SyncSummary) -> Value {
    let balance = &summary.balance;
    json!({
        "total": balance.total,
        "available": balance.available,
        "immature": balance.immature,
        "spent": balance.spent,
        "total_kst": format_atomic_kst(balance.total),
        "available_kst": format_atomic_kst(balance.available),
        "immature_kst": format_atomic_kst(balance.immature),
        "spent_kst": format_atomic_kst(balance.spent),
    })
}

fn sync_payload(summary: &SyncSummary) -> Value {
    json!({
        "height": summary.height,
        "balance": balance_json(summary),
        "history": &summary.history,
    })
}

fn receipt_json(receipt: &SendReceipt) -> Value {
    let mut value = serde_json::to_value(receipt).unwrap_or_else(|_| json!({}));
    if let Value::Object(ref mut map) = value {
        map.insert(
            "amount_kst".to_string(),
            json!(format_atomic_kst(receipt.amount_atomic)),
        );
        map.insert(
            "fee_kst".to_string(),
            json!(format_atomic_kst(receipt.fee_atomic)),
        );
        map.insert(
            "total_kst".to_string(),
            json!(format_atomic_kst(
                receipt.amount_atomic.saturating_add(receipt.fee_atomic)
            )),
        );
    }
    value
}

// ---------------------------------------------------------------------------
// Route dispatch
// ---------------------------------------------------------------------------

fn method_not_allowed(allow: &'static str) -> ApiError {
    ApiError::new(
        405,
        "method_not_allowed",
        "method not allowed for this endpoint",
    )
    .with_allow(allow)
}

fn dispatch_api(shared: &Arc<Shared>, request: &Request) -> Result<Response, ApiError> {
    let method = request.method.as_str();
    match request.path.as_str() {
        "/api/state" => match method {
            "GET" => handle_state(shared),
            _ => Err(method_not_allowed("GET")),
        },
        "/api/tick" => match method {
            "GET" | "POST" => handle_tick(shared),
            _ => Err(method_not_allowed("GET, POST")),
        },
        "/api/sync" => match method {
            "POST" => handle_sync(shared),
            _ => Err(method_not_allowed("POST")),
        },
        "/api/balance" => match method {
            "GET" => handle_balance(shared),
            _ => Err(method_not_allowed("GET")),
        },
        "/api/history" => match method {
            "GET" => handle_history(shared),
            _ => Err(method_not_allowed("GET")),
        },
        "/api/rescan" => match method {
            "POST" => handle_rescan(shared, request),
            _ => Err(method_not_allowed("POST")),
        },
        "/api/addresses" => match method {
            "GET" => handle_addresses(shared),
            _ => Err(method_not_allowed("GET")),
        },
        "/api/address/current" => match method {
            "GET" => handle_current_address(shared),
            _ => Err(method_not_allowed("GET")),
        },
        "/api/address/new" => match method {
            "POST" => handle_new_address(shared, request),
            _ => Err(method_not_allowed("POST")),
        },
        "/api/send" => match method {
            "POST" => handle_send(shared, request),
            _ => Err(method_not_allowed("POST")),
        },
        "/api/send/validate" => match method {
            "POST" => handle_send_validate(shared, request),
            _ => Err(method_not_allowed("POST")),
        },
        "/api/wallets/create" => match method {
            "POST" => handle_wallet_create(shared, request),
            _ => Err(method_not_allowed("POST")),
        },
        "/api/wallets/restore" => match method {
            "POST" => handle_wallet_restore(shared, request),
            _ => Err(method_not_allowed("POST")),
        },
        "/api/wallets/import" => match method {
            "POST" => handle_wallet_import(shared, request),
            _ => Err(method_not_allowed("POST")),
        },
        "/api/wallets/unlock" => match method {
            "POST" => handle_wallet_unlock(shared, request),
            _ => Err(method_not_allowed("POST")),
        },
        "/api/wallets/lock" => match method {
            "POST" => handle_wallet_lock(shared, request),
            _ => Err(method_not_allowed("POST")),
        },
        "/api/wallets/remove" => match method {
            "POST" => handle_wallet_remove(shared, request),
            _ => Err(method_not_allowed("POST")),
        },
        "/api/wallets/default" => match method {
            "POST" => handle_wallet_default(shared, request),
            _ => Err(method_not_allowed("POST")),
        },
        "/api/password/strength" => match method {
            "POST" => handle_password_strength(request),
            _ => Err(method_not_allowed("POST")),
        },
        "/api/password/change" => match method {
            "POST" => handle_password_change(shared, request),
            _ => Err(method_not_allowed("POST")),
        },
        "/api/seed/export" => match method {
            "POST" => handle_seed_export(shared, request),
            _ => Err(method_not_allowed("POST")),
        },
        "/api/backup/export" => match method {
            "POST" => handle_backup_export(shared, request),
            _ => Err(method_not_allowed("POST")),
        },
        "/api/qr" => match method {
            "GET" => handle_qr(request),
            _ => Err(method_not_allowed("GET")),
        },
        "/api/contacts" => match method {
            "GET" => handle_contacts_list(shared),
            _ => Err(method_not_allowed("GET")),
        },
        "/api/contacts/add" => match method {
            "POST" => handle_contacts_add(shared, request),
            _ => Err(method_not_allowed("POST")),
        },
        "/api/contacts/edit" => match method {
            "POST" => handle_contacts_edit(shared, request),
            _ => Err(method_not_allowed("POST")),
        },
        "/api/contacts/remove" => match method {
            "POST" => handle_contacts_remove(shared, request),
            _ => Err(method_not_allowed("POST")),
        },
        "/api/contacts/import" => match method {
            "POST" => handle_contacts_import(shared, request),
            _ => Err(method_not_allowed("POST")),
        },
        "/api/contacts/export" => match method {
            "GET" => handle_contacts_export(shared),
            _ => Err(method_not_allowed("GET")),
        },
        "/api/settings" => match method {
            "GET" => handle_settings_get(shared),
            "PATCH" | "POST" => handle_settings_patch(shared, request),
            _ => Err(method_not_allowed("GET, PATCH, POST")),
        },
        "/api/node/test" => match method {
            "POST" => handle_node_test(shared),
            _ => Err(method_not_allowed("POST")),
        },
        "/api/devnet/status" => match method {
            "GET" => handle_devnet_status(),
            _ => Err(method_not_allowed("GET")),
        },
        "/api/devnet/up" => match method {
            "POST" => handle_devnet_up(shared, request),
            _ => Err(method_not_allowed("POST")),
        },
        "/api/devnet/faucet" => match method {
            "POST" => handle_devnet_faucet(shared, request),
            _ => Err(method_not_allowed("POST")),
        },
        "/api/i18n" => match method {
            "GET" => handle_i18n(shared, request),
            _ => Err(method_not_allowed("GET")),
        },
        _ => Err(ApiError::new(404, "not_found", "unknown API endpoint")),
    }
}

// ---------------------------------------------------------------------------
// State, sync and addresses
// ---------------------------------------------------------------------------

fn handle_state(shared: &Shared) -> Result<Response, ApiError> {
    with_manager(shared, |manager| {
        let state = state_json(shared, manager)?;
        Ok(ok(state))
    })
}

fn handle_tick(shared: &Shared) -> Result<Response, ApiError> {
    with_manager(shared, |manager| {
        // `with_manager` already applied the idle timer; the explicit call
        // documents the contract of this endpoint (it never counts as activity).
        manager.expire_if_idle();
        let state = state_json(shared, manager)?;
        Ok(ok(json!({"state": state})))
    })
}

fn handle_sync(shared: &Shared) -> Result<Response, ApiError> {
    let chain = shared.chain_client();
    with_manager(shared, |manager| {
        let summary = manager.sync(chain.as_ref()).map_err(wallet_api_error)?;
        ok_with_state(shared, manager, sync_payload(&summary))
    })
}

fn handle_balance(shared: &Shared) -> Result<Response, ApiError> {
    let chain = shared.chain_client();
    with_manager(shared, |manager| {
        let summary = manager.sync(chain.as_ref()).map_err(wallet_api_error)?;
        let data = json!({"height": summary.height, "balance": balance_json(&summary)});
        ok_with_state(shared, manager, data)
    })
}

fn handle_history(shared: &Shared) -> Result<Response, ApiError> {
    let chain = shared.chain_client();
    with_manager(shared, |manager| {
        let summary = manager.sync(chain.as_ref()).map_err(wallet_api_error)?;
        let data = json!({"height": summary.height, "history": &summary.history});
        ok_with_state(shared, manager, data)
    })
}

fn handle_rescan(shared: &Shared, request: &Request) -> Result<Response, ApiError> {
    let body = parse_json_body(request)?;
    let from_height = optional_u64(&body, "from_height", "from_height")?.unwrap_or(0);
    let chain = shared.chain_client();
    with_manager(shared, |manager| {
        let mut progress = |_done: u64, _total: u64| {};
        let summary = manager
            .rescan(chain.as_ref(), from_height, &mut progress)
            .map_err(wallet_api_error)?;
        let mut data = sync_payload(&summary);
        if let Value::Object(ref mut map) = data {
            map.insert("from_height".to_string(), json!(from_height));
        }
        ok_with_state(shared, manager, data)
    })
}

fn handle_addresses(shared: &Shared) -> Result<Response, ApiError> {
    with_manager(shared, |manager| {
        let addresses = manager.addresses().map_err(wallet_api_error)?;
        let current = addresses.iter().find(|info| info.is_current).cloned();
        let data = json!({"addresses": addresses, "current": current});
        ok_with_state(shared, manager, data)
    })
}

fn handle_current_address(shared: &Shared) -> Result<Response, ApiError> {
    with_manager(shared, |manager| {
        let address = manager.current_address().map_err(wallet_api_error)?;
        ok_with_state(shared, manager, json!({"address": address}))
    })
}

fn handle_new_address(shared: &Shared, request: &Request) -> Result<Response, ApiError> {
    // The body is optional; parse it only when present to reject malformed JSON.
    let _ = parse_json_body(request)?;
    with_manager(shared, |manager| {
        let address = manager.new_subaddress().map_err(wallet_api_error)?;
        let addresses = manager.addresses().map_err(wallet_api_error)?;
        let data = json!({"address": address, "addresses": addresses});
        ok_with_state(shared, manager, data)
    })
}

// ---------------------------------------------------------------------------
// Wallets
// ---------------------------------------------------------------------------

fn check_wallet_name(name: &str) -> Result<(), ApiError> {
    validate_wallet_name(name)
        .map_err(|err| ApiError::validation(400, "invalid_wallet_name", err.to_string(), "name"))
}

fn handle_wallet_create(shared: &Shared, request: &Request) -> Result<Response, ApiError> {
    let body = parse_json_body(request)?;
    let name = required_str(&body, "name", "name")?;
    let password = required_str(&body, "password", "password")?;
    check_wallet_name(name)?;
    validate_new_password(password).map_err(|err| ApiError::from_field(400, err))?;
    with_manager(shared, |manager| {
        let wallet = manager
            .create_wallet(name, password)
            .map_err(wallet_api_error)?;
        ok_with_state(shared, manager, json!({"wallet": wallet}))
    })
}

fn handle_wallet_restore(shared: &Shared, request: &Request) -> Result<Response, ApiError> {
    let body = parse_json_body(request)?;
    let name = required_str(&body, "name", "name")?;
    let phrase = required_str(&body, "phrase", "mnemonic")?;
    let password = required_str(&body, "password", "password")?;
    let passphrase = optional_str(&body, "passphrase", "passphrase")?.unwrap_or("");
    let start_height = optional_u64(&body, "start_height", "start_height")?.unwrap_or(0);
    let gap = optional_u64(&body, "gap", "gap")?.unwrap_or(u64::from(RESTORE_ADDRESS_GAP));
    check_wallet_name(name)?;
    validate_mnemonic(phrase).map_err(|err| ApiError::from_field(400, err))?;
    validate_new_password(password).map_err(|err| ApiError::from_field(400, err))?;
    if gap > u64::from(MAX_RESTORE_ADDRESS_GAP) {
        return Err(ApiError::validation(
            400,
            "invalid_gap",
            format!("gap must not exceed {MAX_RESTORE_ADDRESS_GAP}"),
            "gap",
        ));
    }
    let gap = u32::try_from(gap).map_err(|_| {
        ApiError::validation(
            400,
            "invalid_gap",
            format!("gap must not exceed {MAX_RESTORE_ADDRESS_GAP}"),
            "gap",
        )
    })?;
    with_manager(shared, |manager| {
        let wallet = manager
            .restore_from_mnemonic(name, phrase, passphrase, start_height, password, gap)
            .map_err(wallet_api_error)?;
        ok_with_state(shared, manager, json!({"wallet": wallet}))
    })
}

fn handle_wallet_import(shared: &Shared, request: &Request) -> Result<Response, ApiError> {
    let body = parse_json_body(request)?;
    let name = required_str(&body, "name", "name")?;
    let backup = required_str(&body, "backup", "backup")?;
    let backup_password = required_str(&body, "backup_password", "backup_password")?;
    let password = required_str(&body, "password", "password")?;
    check_wallet_name(name)?;
    validate_new_password(password).map_err(|err| ApiError::from_field(400, err))?;
    if backup.trim().is_empty() {
        return Err(ApiError::validation(
            400,
            "required",
            "'backup' must contain the backup JSON",
            "backup",
        ));
    }
    with_manager(shared, |manager| {
        let wallet = manager
            .import_backup(name, backup, backup_password, password)
            .map_err(import_backup_error)?;
        ok_with_state(shared, manager, json!({"wallet": wallet}))
    })
}

fn handle_wallet_unlock(shared: &Shared, request: &Request) -> Result<Response, ApiError> {
    let body = parse_json_body(request)?;
    let requested_name = optional_str(&body, "name", "name")?;
    let password = required_str(&body, "password", "password")?;
    with_manager(shared, |manager| {
        let name = match requested_name {
            Some(name) => name.to_string(),
            None => manager.current_wallet_name().ok_or_else(|| {
                ApiError::validation(
                    409,
                    "no_wallet",
                    "no wallet exists yet; create or restore one first",
                    "name",
                )
            })?,
        };
        check_wallet_name(&name)?;
        let wallet = manager
            .unlock(&name, password)
            .map_err(|error| match error {
                WalletError::InvalidPassword => ApiError::validation(
                    401,
                    "invalid_password",
                    "invalid wallet password",
                    "password",
                ),
                other => wallet_api_error(other),
            })?;
        ok_with_state(shared, manager, json!({"wallet": wallet}))
    })
}

fn handle_wallet_lock(shared: &Shared, request: &Request) -> Result<Response, ApiError> {
    let _ = parse_json_body(request)?;
    with_manager(shared, |manager| {
        let was_unlocked = manager.lock();
        let data = json!({"locked": true, "was_unlocked": was_unlocked});
        ok_with_state(shared, manager, data)
    })
}

fn handle_wallet_remove(shared: &Shared, request: &Request) -> Result<Response, ApiError> {
    let body = parse_json_body(request)?;
    let name = required_str(&body, "name", "name")?;
    let password = required_str(&body, "password", "password")?;
    let confirmed = match body.get("confirm") {
        Some(Value::Bool(true)) => true,
        Some(Value::String(value)) => value.trim() == "REMOVE",
        _ => false,
    };
    if !confirmed {
        return Err(ApiError::validation(
            400,
            "confirmation_required",
            "confirm must be true or the string 'REMOVE' to delete the wallet",
            "confirm",
        ));
    }
    check_wallet_name(name)?;
    with_manager(shared, |manager| {
        manager
            .remove_wallet(name, password)
            .map_err(|error| match error {
                WalletError::InvalidPassword => ApiError::validation(
                    401,
                    "invalid_password",
                    "invalid wallet password",
                    "password",
                ),
                other => wallet_api_error(other),
            })?;
        ok_with_state(shared, manager, json!({"removed": name}))
    })
}

fn handle_wallet_default(shared: &Shared, request: &Request) -> Result<Response, ApiError> {
    let body = parse_json_body(request)?;
    let name = required_str(&body, "name", "name")?;
    check_wallet_name(name)?;
    with_manager(shared, |manager| {
        manager.set_default_wallet(name).map_err(wallet_api_error)?;
        ok_with_state(shared, manager, json!({"default_wallet": name}))
    })
}

// ---------------------------------------------------------------------------
// Send
// ---------------------------------------------------------------------------

/// Shared validation for `/api/send` and `/api/send/validate`: core validates
/// every field, and the spendable balance is checked only after a fresh sync.
fn validate_send_form(
    manager: &mut WalletManager,
    chain: &dyn ChainClient,
    body: &Value,
) -> Result<(ValidatedSend, SyncSummary), ApiError> {
    let address = required_str(body, "address", "address")?;
    let amount = required_str(body, "amount", "amount")?;
    let fee = optional_str(body, "fee", "fee")?;
    // Address syntax and amount/fee policy are checked before touching the node
    // so offline users still get precise field errors for typos. The temporary
    // `u64::MAX` available balance skips only the funds check.
    validate_address(address).map_err(|err| ApiError::from_field(400, err))?;
    validate_send_with_fee(address, amount, fee, u64::MAX)
        .map_err(|err| ApiError::from_field(400, err))?;
    let summary = manager.sync(chain).map_err(send_wallet_error)?;
    let validated = validate_send_with_fee(address, amount, fee, summary.balance.available)
        .map_err(|err| ApiError::from_field(400, err))?;
    Ok((validated, summary))
}

fn handle_send_validate(shared: &Shared, request: &Request) -> Result<Response, ApiError> {
    let body = parse_json_body(request)?;
    let chain = shared.chain_client();
    with_manager(shared, |manager| {
        let (validated, summary) = validate_send_form(manager, chain.as_ref(), &body)?;
        let quote = json!({
            "address": validated.address_string,
            "amount_atomic": validated.amount_atomic,
            "amount_kst": format_atomic_kst(validated.amount_atomic),
            "fee_atomic": validated.fee_atomic,
            "fee_kst": format_atomic_kst(validated.fee_atomic),
            "total_atomic": validated.total_atomic,
            "total_kst": format_atomic_kst(validated.total_atomic),
            "available_atomic": summary.balance.available,
            "available_kst": format_atomic_kst(summary.balance.available),
        });
        ok_with_state(shared, manager, json!({"valid": true, "quote": quote}))
    })
}

fn handle_send(shared: &Shared, request: &Request) -> Result<Response, ApiError> {
    let body = parse_json_body(request)?;
    let confirm = required_str(&body, "confirm", "confirm")?;
    if confirm.trim() != SEND_CONFIRM_PHRASE {
        return Err(ApiError::validation(
            400,
            "confirmation_required",
            format!("type '{SEND_CONFIRM_PHRASE}' to confirm sending funds"),
            "confirm",
        ));
    }
    let chain = shared.chain_client();
    with_manager(shared, |manager| {
        let (validated, _summary) = validate_send_form(manager, chain.as_ref(), &body)?;
        let receipt = manager
            .send_transaction(
                chain.as_ref(),
                &validated.address,
                validated.amount_atomic,
                Some(validated.fee_atomic),
                confirm,
            )
            .map_err(send_wallet_error)?;
        let receipt_value = receipt_json(&receipt);
        ok_with_state(shared, manager, json!({"receipt": receipt_value}))
    })
}

// ---------------------------------------------------------------------------
// Passwords, seed and backup
// ---------------------------------------------------------------------------

fn handle_password_strength(request: &Request) -> Result<Response, ApiError> {
    let body = parse_json_body(request)?;
    let password = required_str(&body, "password", "password")?;
    let strength = password_strength(password);
    let mut value = serde_json::to_value(&strength).map_err(|_| {
        ApiError::new(
            500,
            "serialization_error",
            "password strength could not be serialized",
        )
    })?;
    match validate_new_password(password) {
        Ok(_) => {
            value["valid"] = json!(true);
            value["error"] = Value::Null;
        }
        Err(error) => {
            value["valid"] = json!(false);
            value["error"] = json!({
                "code": error.code,
                "message": error.message,
                "field": core_field(error.field),
            });
        }
    }
    Ok(ok(value))
}

fn handle_password_change(shared: &Shared, request: &Request) -> Result<Response, ApiError> {
    let body = parse_json_body(request)?;
    let current_password = required_str(&body, "current_password", "current_password")?;
    let new_password = required_str(&body, "new_password", "new_password")?;
    validate_new_password(new_password).map_err(|error| {
        let mut mapped = ApiError::from_field(400, error);
        mapped.field = Some("new_password".to_string());
        mapped
    })?;
    with_manager(shared, |manager| {
        manager
            .change_password(current_password, new_password)
            .map_err(|error| match error {
                WalletError::InvalidPassword => ApiError::validation(
                    401,
                    "invalid_password",
                    "invalid current password",
                    "current_password",
                ),
                other => wallet_api_error(other),
            })?;
        ok_with_state(shared, manager, json!({"changed": true}))
    })
}

fn handle_seed_export(shared: &Shared, request: &Request) -> Result<Response, ApiError> {
    let body = parse_json_body(request)?;
    let password = required_str(&body, "password", "password")?;
    let confirm = required_str(&body, "confirm", "confirm")?;
    if confirm.trim() != SEED_CONFIRM_PHRASE {
        return Err(ApiError::validation(
            400,
            "confirmation_required",
            format!("type '{SEED_CONFIRM_PHRASE}' to reveal the seed phrase"),
            "confirm",
        ));
    }
    with_manager(shared, |manager| {
        let export = manager
            .seed_export(password, confirm)
            .map_err(|error| match error {
                WalletError::InvalidPassword => ApiError::validation(
                    401,
                    "invalid_password",
                    "invalid wallet password",
                    "password",
                ),
                WalletError::ConfirmationRequired(message) => {
                    ApiError::validation(400, "confirmation_required", message, "confirm")
                }
                other => wallet_api_error(other),
            })?;
        let wallet = manager.active_wallet_name().unwrap_or_default().to_string();
        // Copy the core's zeroizing buffers into temporary zeroizing strings
        // for this single response. Nothing here is stored, logged or cached
        // (the response is `Cache-Control: no-store` like every other reply).
        let data = {
            let mnemonic: Option<Zeroizing<String>> = export
                .mnemonic()
                .map(|phrase| Zeroizing::new(phrase.to_string()));
            let seed_hex: Zeroizing<String> = Zeroizing::new(export.seed_hex().to_string());
            json!({
                "wallet": wallet,
                "mnemonic": mnemonic.as_deref(),
                "seed_hex": seed_hex.as_str(),
                "restore_height": export.restore_height(),
                "has_mnemonic": export.has_mnemonic(),
                "encrypted_wallet": export.encrypted_wallet(),
                "warning": export.warning(),
            })
        };
        Ok(ok(data))
    })
}

fn handle_backup_export(shared: &Shared, request: &Request) -> Result<Response, ApiError> {
    let body = parse_json_body(request)?;
    let backup_password = required_str(&body, "backup_password", "backup_password")?;
    if backup_password.is_empty() {
        return Err(ApiError::validation(
            400,
            "password_required",
            "backup password must not be empty",
            "backup_password",
        ));
    }
    with_manager(shared, |manager| {
        let backup_json = manager
            .export_backup(backup_password)
            .map_err(|error| match error {
                WalletError::InvalidInput(message) => {
                    ApiError::validation(400, "invalid_input", message, "backup_password")
                }
                other => wallet_api_error(other),
            })?;
        let wallet = manager.active_wallet_name().unwrap_or("wallet");
        let filename = format!("kostacon-backup-{wallet}-{}.kbackup", unix_now());
        Ok(ok(json!({
            "backup": backup_json,
            "filename": filename,
            "wallet": wallet,
        })))
    })
}

// ---------------------------------------------------------------------------
// QR / payment requests
// ---------------------------------------------------------------------------

/// Validate receive parameters with wallet-core (`PaymentUri`) and encode the
/// canonical URI into a QR matrix. Never contacts any EXTERNAL service.
fn build_qr_payload(query: &[(String, String)]) -> Result<Value, ApiError> {
    let mut uri: Option<&str> = None;
    let mut address: Option<&str> = None;
    let mut amount: Option<&str> = None;
    let mut label: Option<&str> = None;
    let mut message: Option<&str> = None;
    for (key, value) in query {
        let slot: &mut Option<&str> = match key.as_str() {
            "uri" => &mut uri,
            "address" => &mut address,
            "amount" => &mut amount,
            "label" => &mut label,
            "message" => &mut message,
            other => {
                return Err(ApiError::validation(
                    400,
                    "invalid_query",
                    format!("unsupported query parameter '{other}'"),
                    other,
                ))
            }
        };
        if slot.replace(value.as_str()).is_some() {
            return Err(ApiError::validation(
                400,
                "invalid_query",
                format!("duplicate query parameter '{key}'"),
                key,
            ));
        }
    }

    let payment = if let Some(raw_uri) = uri {
        if address.is_some() || amount.is_some() || label.is_some() || message.is_some() {
            return Err(ApiError::validation(
                400,
                "invalid_query",
                "use either 'uri' or the address/amount/label/message parameters, not both",
                "uri",
            ));
        }
        if raw_uri.trim().is_empty() {
            return Err(ApiError::validation(
                400,
                "invalid_uri",
                "uri must not be empty",
                "uri",
            ));
        }
        PaymentUri::parse(raw_uri)
            .map_err(|err| ApiError::validation(400, "invalid_uri", err.to_string(), "uri"))?
    } else {
        let address = address
            .filter(|value| !value.trim().is_empty())
            .ok_or_else(|| {
                ApiError::validation(
                    400,
                    "address_required",
                    "an 'address' or 'uri' query parameter is required",
                    "address",
                )
            })?;
        let mut payment = PaymentUri::for_address(address).map_err(|err| {
            ApiError::validation(400, "invalid_address", err.to_string(), "address")
        })?;
        if let Some(amount) = amount.filter(|value| !value.trim().is_empty()) {
            let atomic = parse_kst_to_atomic(amount).map_err(|message| {
                ApiError::validation(400, "invalid_amount", message, "amount")
            })?;
            if atomic == 0 {
                return Err(ApiError::validation(
                    400,
                    "invalid_amount",
                    "amount must be greater than zero",
                    "amount",
                ));
            }
            payment.amount_atomic = Some(atomic);
        }
        if let Some(label) = label.filter(|value| !value.is_empty()) {
            if label.chars().count() > MAX_LABEL_CHARS {
                return Err(ApiError::validation(
                    400,
                    "invalid_label",
                    format!("label is longer than {MAX_LABEL_CHARS} characters"),
                    "label",
                ));
            }
            if label.chars().any(char::is_control) {
                return Err(ApiError::validation(
                    400,
                    "invalid_label",
                    "label must not contain control characters",
                    "label",
                ));
            }
            payment.label = Some(label.to_string());
        }
        if let Some(message) = message.filter(|value| !value.is_empty()) {
            if message.chars().count() > MAX_MESSAGE_CHARS {
                return Err(ApiError::validation(
                    400,
                    "invalid_message",
                    format!("message is longer than {MAX_MESSAGE_CHARS} characters"),
                    "message",
                ));
            }
            if message.chars().any(char::is_control) {
                return Err(ApiError::validation(
                    400,
                    "invalid_message",
                    "message must not contain control characters",
                    "message",
                ));
            }
            payment.message = Some(message.to_string());
        }
        // Re-parse the canonical rendering so wallet-core's URI validator stays
        // the single authority for every field combination.
        let rendered = payment.to_uri();
        PaymentUri::parse(&rendered)
            .map_err(|err| ApiError::validation(400, "invalid_uri", err.to_string(), "uri"))?
    };

    let uri = payment.to_uri();
    let qr = QrCode::encode(&uri)
        .map_err(|err| ApiError::validation(400, "qr_error", err.to_string(), "uri"))?;
    let modules: Vec<Vec<u8>> = qr
        .modules()
        .iter()
        .map(|row| row.iter().map(|dark| u8::from(*dark)).collect())
        .collect();
    let payment_view = json!({
        "address": payment.address,
        "amount_atomic": payment.amount_atomic,
        "amount_kst": payment.amount_atomic.map(format_atomic_kst),
        "token": payment.token,
        "label": payment.label,
        "message": payment.message,
    });
    Ok(json!({
        "uri": uri,
        "size": qr.size(),
        "version": qr.version(),
        "modules": modules,
        "payment": payment_view,
    }))
}

fn handle_qr(request: &Request) -> Result<Response, ApiError> {
    let payload = build_qr_payload(&request.query)?;
    Ok(ok(payload))
}

// ---------------------------------------------------------------------------
// Address book
// ---------------------------------------------------------------------------

fn contact_draft_from_body(body: &Value) -> Result<ContactDraft, ApiError> {
    let name = required_str(body, "name", "name")?;
    let address = required_str(body, "address", "address")?;
    let note = optional_str(body, "note", "note")?.unwrap_or("");
    Ok(ContactDraft {
        name: name.to_string(),
        address: address.to_string(),
        note: note.to_string(),
    })
}

fn handle_contacts_list(shared: &Shared) -> Result<Response, ApiError> {
    with_manager(shared, |manager| {
        let contacts = manager.contacts().map_err(contact_api_error)?;
        let wallet = manager.current_wallet_name();
        Ok(ok(json!({"contacts": contacts, "wallet": wallet})))
    })
}

fn handle_contacts_add(shared: &Shared, request: &Request) -> Result<Response, ApiError> {
    let body = parse_json_body(request)?;
    let draft = contact_draft_from_body(&body)?;
    with_manager(shared, |manager| {
        let contact = manager.contacts_add(&draft).map_err(contact_api_error)?;
        let contacts = manager.contacts().map_err(contact_api_error)?;
        Ok(ok(json!({"contact": contact, "contacts": contacts})))
    })
}

fn handle_contacts_edit(shared: &Shared, request: &Request) -> Result<Response, ApiError> {
    let body = parse_json_body(request)?;
    let id = required_u64(&body, "id", "id")?;
    let draft = contact_draft_from_body(&body)?;
    with_manager(shared, |manager| {
        let contact = manager
            .contacts_edit(id, &draft)
            .map_err(contact_api_error)?;
        let contacts = manager.contacts().map_err(contact_api_error)?;
        Ok(ok(json!({"contact": contact, "contacts": contacts})))
    })
}

fn handle_contacts_remove(shared: &Shared, request: &Request) -> Result<Response, ApiError> {
    let body = parse_json_body(request)?;
    let id = required_u64(&body, "id", "id")?;
    with_manager(shared, |manager| {
        let removed = manager.contacts_remove(id).map_err(contact_api_error)?;
        let contacts = manager.contacts().map_err(contact_api_error)?;
        Ok(ok(json!({"removed": removed, "contacts": contacts})))
    })
}

fn handle_contacts_export(shared: &Shared) -> Result<Response, ApiError> {
    with_manager(shared, |manager| {
        let json = manager.contacts_export_json().map_err(contact_api_error)?;
        let wallet = manager.current_wallet_name().unwrap_or_default();
        let filename = format!("kostacon-contacts-{wallet}.json");
        Ok(ok(json!({"json": json, "filename": filename})))
    })
}

fn handle_contacts_import(shared: &Shared, request: &Request) -> Result<Response, ApiError> {
    let body = parse_json_body(request)?;
    let json = required_str(&body, "json", "json")?;
    let replace = match optional_str(&body, "mode", "mode")? {
        None => match body.get("replace") {
            None | Some(Value::Null) => false,
            Some(Value::Bool(flag)) => *flag,
            Some(_) => {
                return Err(ApiError::validation(
                    400,
                    "invalid_type",
                    "'replace' must be a boolean",
                    "mode",
                ))
            }
        },
        Some("merge") => false,
        Some("replace") => true,
        Some(other) => {
            return Err(ApiError::validation(
                400,
                "invalid_mode",
                format!("unsupported import mode '{other}' (expected 'merge' or 'replace')"),
                "mode",
            ))
        }
    };
    with_manager(shared, |manager| {
        let report = manager
            .contacts_import_json(json, replace)
            .map_err(contact_api_error)?;
        let contacts = manager.contacts().map_err(contact_api_error)?;
        Ok(ok(json!({"report": report, "contacts": contacts})))
    })
}

// ---------------------------------------------------------------------------
// Settings, node diagnostics and i18n
// ---------------------------------------------------------------------------

fn handle_settings_get(shared: &Shared) -> Result<Response, ApiError> {
    with_manager(shared, |manager| {
        let settings = serde_json::to_value(manager.settings()).map_err(|_| {
            ApiError::new(
                500,
                "serialization_error",
                "settings could not be serialized",
            )
        })?;
        let state = state_json(shared, manager)?;
        Ok(ok(json!({"settings": settings, "state": state})))
    })
}

fn parse_settings_patch(body: &Value) -> Result<SettingsPatch, ApiError> {
    let Some(object) = body.as_object() else {
        return Err(ApiError::new(
            400,
            "invalid_json",
            "settings patch must be a JSON object",
        ));
    };
    if object.is_empty() {
        return Err(ApiError::new(
            400,
            "empty_patch",
            "no settings were provided",
        ));
    }
    let mut patch = SettingsPatch::default();
    for (key, value) in object {
        match key.as_str() {
            "node_url" => {
                let raw = value.as_str().ok_or_else(|| {
                    ApiError::validation(
                        400,
                        "invalid_type",
                        "'node_url' must be a string",
                        "node_url",
                    )
                })?;
                let normalized = validate_node_url(raw).map_err(|err| {
                    ApiError::validation(400, "invalid_node_url", err.to_string(), "node_url")
                })?;
                patch.node_url = Some(normalized);
            }
            "theme" => {
                patch.theme = Some(match value.as_str() {
                    Some("dark") => Theme::Dark,
                    Some("light") => Theme::Light,
                    _ => {
                        return Err(ApiError::validation(
                            400,
                            "invalid_theme",
                            "theme must be 'dark' or 'light'",
                            "theme",
                        ))
                    }
                });
            }
            "language" => {
                let raw = value.as_str().ok_or_else(|| {
                    ApiError::validation(
                        400,
                        "invalid_type",
                        "'language' must be a string",
                        "language",
                    )
                })?;
                let language = Language::from_code(raw).map_err(|_| {
                    ApiError::validation(
                        400,
                        "invalid_language",
                        "language must be 'en' or 'ru'",
                        "language",
                    )
                })?;
                patch.language = Some(language);
            }
            "autolock_secs" => {
                let secs = value.as_u64().ok_or_else(|| {
                    ApiError::validation(
                        400,
                        "invalid_type",
                        "'autolock_secs' must be a non-negative integer",
                        "autolock_secs",
                    )
                })?;
                if secs > MAX_AUTOLOCK_SECS {
                    return Err(ApiError::validation(
                        400,
                        "invalid_autolock",
                        format!("autolock_secs must be between 0 and {MAX_AUTOLOCK_SECS}"),
                        "autolock_secs",
                    ));
                }
                patch.autolock_secs = Some(secs);
            }
            "color" => {
                let flag = value.as_bool().ok_or_else(|| {
                    ApiError::validation(400, "invalid_type", "'color' must be a boolean", "color")
                })?;
                patch.color = Some(flag);
            }
            "auto_update" => {
                let flag = value.as_bool().ok_or_else(|| {
                    ApiError::validation(
                        400,
                        "invalid_type",
                        "'auto_update' must be a boolean",
                        "auto_update",
                    )
                })?;
                patch.auto_update = Some(flag);
            }
            other => {
                return Err(ApiError::validation(
                    400,
                    "unknown_field",
                    format!("unknown setting '{other}'"),
                    other,
                ))
            }
        }
    }
    Ok(patch)
}

fn handle_settings_patch(shared: &Shared, request: &Request) -> Result<Response, ApiError> {
    let body = parse_json_body(request)?;
    let patch = parse_settings_patch(&body)?;
    with_manager(shared, |manager| {
        let overridden = shared
            .chain
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .overridden;
        // Build the replacement client before persisting anything so a bad URL
        // or TLS configuration can never leave settings and chain out of sync.
        let replacement = match &patch.node_url {
            Some(url) if !overridden => Some(
                build_rpc_chain(url, shared.rpc_token.clone(), false).map_err(wallet_api_error)?,
            ),
            _ => None,
        };
        let settings = manager.update_settings(&patch).map_err(wallet_api_error)?;
        if let Some(chain_state) = replacement {
            *shared
                .chain
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner()) = chain_state;
        }
        let settings_value = serde_json::to_value(&settings).map_err(|_| {
            ApiError::new(
                500,
                "serialization_error",
                "settings could not be serialized",
            )
        })?;
        ok_with_state(shared, manager, json!({"settings": settings_value}))
    })
}

fn handle_node_test(shared: &Shared) -> Result<Response, ApiError> {
    let (rpc, url) = {
        let chain = shared
            .chain
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        (chain.rpc.clone(), chain.url.clone())
    };
    if let Some(rpc) = rpc {
        return match rpc.node_info() {
            Ok(info) => {
                let height = rpc.height().ok();
                Ok(ok(json!({
                    "reachable": true,
                    "url": url,
                    "height": height,
                    "info": info,
                })))
            }
            Err(error) => Ok(ok(json!({
                "reachable": false,
                "url": url,
                "error": error.to_string(),
            }))),
        };
    }
    // Non-RPC chains are only used by embedders/tests; probe the tip height.
    let chain = shared.chain_client();
    match chain.height() {
        Ok(height) => Ok(ok(json!({"reachable": true, "url": url, "height": height}))),
        Err(error) => Ok(ok(json!({
            "reachable": false,
            "url": url,
            "error": error.to_string(),
        }))),
    }
}

// ---------------------------------------------------------------------------
// Local devnet helpers (v0.5.1 onboarding)
// ---------------------------------------------------------------------------

fn devnet_api_error(err: kostacon_devnet::DevnetError) -> ApiError {
    let human = kostacon_wallet_core::humanize_message(&err.to_string());
    let mut api = ApiError::new(502, "devnet_error", human.title);
    api.hint = Some(human.hint);
    api
}

fn handle_devnet_status() -> Result<Response, ApiError> {
    let dir = kostacon_devnet::default_devnet_dir();
    let paths = kostacon_devnet::DevnetPaths::new(&dir);
    match paths.read_state() {
        Some(state) => {
            let healthy = kostacon_devnet::is_node_healthy(&state.rpc_url);
            Ok(ok(json!({
                "configured": true,
                "running": healthy,
                "dir": dir,
                "rpc_url": state.rpc_url,
                "p2p_addr": state.p2p_addr,
                "address": state.address,
                "wallet_name": state.wallet_name,
                "height": if healthy { kostacon_devnet::status(&dir).ok().and_then(|s| s.height) } else { None },
            })))
        }
        None => Ok(ok(json!({
            "configured": false,
            "running": false,
            "dir": dir,
        }))),
    }
}

fn handle_devnet_up(shared: &Shared, request: &Request) -> Result<Response, ApiError> {
    let body = parse_json_body(request)?;
    let address = body
        .get("address")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let opts = kostacon_devnet::DevnetOptions {
        dir: kostacon_devnet::default_devnet_dir(),
        mine_to: address,
        ..Default::default()
    };
    let info = kostacon_devnet::up(&opts).map_err(devnet_api_error)?;
    let overridden = shared
        .chain
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .overridden;
    if !overridden {
        let replacement = build_rpc_chain(&info.rpc_url, shared.rpc_token.clone(), false)
            .map_err(wallet_api_error)?;
        with_manager(shared, |manager| {
            manager
                .set_node_url(&info.rpc_url)
                .map_err(wallet_api_error)?;
            Ok(())
        })?;
        *shared
            .chain
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = replacement;
    }
    Ok(ok(json!({
        "dir": info.dir,
        "rpc_url": info.rpc_url,
        "p2p_addr": info.p2p_addr,
        "pid": info.pid,
        "height": info.height,
        "blocks_mined": info.blocks_mined,
        "address": info.address,
        "already_running": info.already_running,
        "node_overridden": overridden,
    })))
}

fn handle_devnet_faucet(shared: &Shared, request: &Request) -> Result<Response, ApiError> {
    let body = parse_json_body(request)?;
    let address = match body.get("address").and_then(Value::as_str).map(str::trim) {
        Some(value) if !value.is_empty() => value.to_string(),
        _ => with_manager(shared, |manager| {
            let address = manager.current_address().map_err(wallet_api_error)?;
            Ok(address.address)
        })?,
    };
    let amount = body
        .get("amount")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("10")
        .to_string();
    let atomic = kostacon_devnet::up::parse_amount_kst(&amount).map_err(devnet_api_error)?;
    let result = kostacon_devnet::faucet(&kostacon_devnet::default_devnet_dir(), &address, atomic)
        .map_err(devnet_api_error)?;
    Ok(ok(json!({
        "to": result.to,
        "amount_atomic": result.amount_atomic,
        "amount_kst": result.amount_kst,
        "txid": result.txid,
        "block_height": result.block_height,
        "faucet_address": result.faucet_address,
        "faucet_available_kst": result.faucet_available_kst,
    })))
}

fn handle_i18n(shared: &Shared, request: &Request) -> Result<Response, ApiError> {
    let language = match request
        .query_value("language")
        .map(str::trim)
        .filter(|code| !code.is_empty())
    {
        Some(code) => Language::from_code(code).map_err(|_| {
            ApiError::validation(
                400,
                "invalid_language",
                format!("unsupported language '{code}' (supported: en, ru)"),
                "language",
            )
        })?,
        None => with_manager(shared, |manager| Ok(manager.settings().language))?,
    };
    let messages = catalog_json(shared, language)?;
    Ok(ok(json!({
        "language": language.code(),
        "messages": messages.as_ref(),
    })))
}

#[cfg(test)]
mod tests;
