//! Rate-limited testnet faucet service.
//!
//! The service is a thin, separately deployable HTTP front end. It never
//! holds keys: it asks a **privately reachable** KoStacon node to send from its
//! embedded wallet through `sendtoaddress`, then optionally calls
//! `generateblocks` so the recipient sees a confirmation. Rate limits are
//! persisted before the transaction is broadcast, so a crash cannot turn into
//! unlimited grants. Addresses and request bodies are never logged.

use crate::http::{percent_decode, HttpRequest, HttpResponse};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

/// Atomic units per KST.
pub const ATOMIC_PER_KST: u64 = 100_000_000;
/// Default faucet amount (10 KST).
pub const DEFAULT_AMOUNT_ATOMIC: u64 = 10 * ATOMIC_PER_KST;
/// Required cooldown between grants to one address (one hour).
pub const DEFAULT_COOLDOWN_SECS: u64 = 3_600;
/// Default global cap inside a sliding one-hour window.
pub const DEFAULT_MAX_GRANTS_PER_HOUR: u32 = 60;
/// Schema of the faucet's private rate-limit file (not chain storage).
pub const FAUCET_STATE_SCHEMA: u32 = 1;

/// Faucet configuration.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FaucetConfig {
    pub amount_atomic: u64,
    pub cooldown_secs: u64,
    /// Sliding one-hour global cap. `0` disables the global cap (the
    /// per-address cooldown still applies).
    pub max_grants_per_hour: u32,
    /// How many blocks to mine after a successful send. `0` leaves
    /// confirmation to a separate miner.
    pub confirm_blocks: u64,
    /// Private persistence file for rate-limit state.
    pub state_file: PathBuf,
}

impl FaucetConfig {
    pub fn new(state_file: impl Into<PathBuf>) -> Self {
        Self {
            amount_atomic: DEFAULT_AMOUNT_ATOMIC,
            cooldown_secs: DEFAULT_COOLDOWN_SECS,
            max_grants_per_hour: DEFAULT_MAX_GRANTS_PER_HOUR,
            confirm_blocks: 1,
            state_file: state_file.into(),
        }
    }

    pub fn validate(&self) -> Result<(), String> {
        if self.amount_atomic == 0 {
            return Err("faucet amount must be greater than zero".into());
        }
        if self.cooldown_secs == 0 {
            return Err("faucet cooldown must be at least one second".into());
        }
        Ok(())
    }
}

/// Backend operations the faucet needs from a node.
pub trait FaucetBackend: Send + Sync {
    fn validate_address(&self, address: &str) -> Result<(), String>;
    fn send(&self, address: &str, amount_atomic: u64) -> Result<String, String>;
    fn generate_blocks(&self, count: u64) -> Result<Vec<String>, String>;
    /// True when the node answers. Used by `/status`; not required for
    /// liveness.
    fn node_healthy(&self) -> bool;
}

/// JSON-RPC backend for a node's embedded wallet. The node RPC endpoint must
/// be loopback/private or behind a trusted tunnel; the faucet never exposes
/// the node bearer token to clients.
#[derive(Clone, Debug)]
pub struct NodeRpcFaucet {
    url: String,
    token: Option<String>,
}

impl NodeRpcFaucet {
    pub fn new(url: impl Into<String>, token: Option<String>) -> Self {
        Self {
            url: url.into(),
            token,
        }
    }

    fn call(&self, method: &str, params: Value) -> Result<Value, String> {
        kostacon_rpc::call_http_with_token(&self.url, method, params, self.token.as_deref())
    }
}

impl FaucetBackend for NodeRpcFaucet {
    fn validate_address(&self, address: &str) -> Result<(), String> {
        let result = self.call("validateaddress", json!([address]))?;
        match result.get("isvalid").and_then(Value::as_bool) {
            Some(true) => Ok(()),
            Some(false) => Err("invalid address".to_string()),
            None => Err("node returned a malformed validateaddress result".to_string()),
        }
    }

    fn send(&self, address: &str, amount_atomic: u64) -> Result<String, String> {
        let result = self.call("sendtoaddress", json!([address, amount_atomic]))?;
        let txid = result
            .as_str()
            .ok_or_else(|| "node returned a non-string txid".to_string())?;
        if txid.len() != 64 || !txid.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err("node returned a malformed txid".to_string());
        }
        Ok(txid.to_string())
    }

    fn generate_blocks(&self, count: u64) -> Result<Vec<String>, String> {
        let result = self.call("generateblocks", json!([count]))?;
        let hashes = result
            .as_array()
            .ok_or_else(|| "node returned a non-array generateblocks result".to_string())?;
        let mut out = Vec::with_capacity(hashes.len());
        for hash in hashes {
            let hash = hash
                .as_str()
                .ok_or_else(|| "node returned a non-string block hash".to_string())?;
            if hash.len() != 64 || !hash.bytes().all(|b| b.is_ascii_hexdigit()) {
                return Err("node returned a malformed block hash".to_string());
            }
            out.push(hash.to_string());
        }
        Ok(out)
    }

    fn node_healthy(&self) -> bool {
        self.call("gethealth", json!([])).is_ok()
    }
}

/// Faucet failure. Messages are safe to return to clients: they contain no
/// internal paths, tokens or request bodies.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FaucetError {
    InvalidAddress(String),
    InvalidInput(String),
    TooSoon { retry_after_secs: u64 },
    GlobalLimit { retry_after_secs: u64 },
    Backend(String),
    State(String),
}

impl FaucetError {
    pub fn status(&self) -> u16 {
        match self {
            FaucetError::InvalidAddress(_) | FaucetError::InvalidInput(_) => 400,
            FaucetError::TooSoon { .. } | FaucetError::GlobalLimit { .. } => 429,
            FaucetError::Backend(_) => 502,
            FaucetError::State(_) => 500,
        }
    }

    pub fn retry_after_secs(&self) -> Option<u64> {
        match self {
            FaucetError::TooSoon { retry_after_secs }
            | FaucetError::GlobalLimit { retry_after_secs } => Some(*retry_after_secs),
            _ => None,
        }
    }

    pub fn public_message(&self) -> String {
        match self {
            FaucetError::InvalidAddress(message) => format!("invalid address: {message}"),
            FaucetError::InvalidInput(message) => message.clone(),
            FaucetError::TooSoon { retry_after_secs } => {
                format!("this address already received test coins; retry after {retry_after_secs} seconds")
            }
            FaucetError::GlobalLimit { retry_after_secs } => {
                format!("faucet hourly budget is exhausted; retry after {retry_after_secs} seconds")
            }
            FaucetError::Backend(_) => {
                "node wallet could not send the test transaction".to_string()
            }
            FaucetError::State(_) => "faucet rate-limit state is unavailable".to_string(),
        }
    }
}

impl fmt::Display for FaucetError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.public_message())
    }
}

impl std::error::Error for FaucetError {}

/// Successful grant returned to the caller.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FaucetGrant {
    pub address: String,
    pub network: String,
    pub amount_atomic: u64,
    pub amount_kst: String,
    pub txid: String,
    pub confirm_blocks_requested: u64,
    /// Block hashes mined after the send (may be empty if confirmation failed
    /// or was disabled). The transaction has already been accepted by the node.
    pub block_hashes: Vec<String>,
    pub warning: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct FaucetState {
    schema: u32,
    last_grants: BTreeMap<String, u64>,
    grant_times: Vec<u64>,
    total_grants: u64,
}

impl Default for FaucetState {
    fn default() -> Self {
        Self {
            schema: FAUCET_STATE_SCHEMA,
            last_grants: BTreeMap::new(),
            grant_times: Vec::new(),
            total_grants: 0,
        }
    }
}

impl FaucetState {
    fn prune(&mut self, now: u64, window_secs: u64) -> Result<(), FaucetError> {
        let oldest = now.saturating_sub(window_secs);
        self.grant_times.retain(|t| *t > oldest && *t <= now);
        let oldest_cooldown = now.saturating_sub(3_600);
        self.last_grants
            .retain(|_, t| *t >= oldest_cooldown && *t <= now);
        Ok(())
    }
}

/// Faucet service state machine and HTTP handler.
pub struct Faucet<B: FaucetBackend> {
    config: FaucetConfig,
    backend: B,
    state: Mutex<FaucetState>,
    started_at: u64,
}

impl<B: FaucetBackend> Faucet<B> {
    /// Open the service, creating parent directories and loading persisted
    /// state. A corrupt state file is a hard startup error: failing closed is
    /// safer than silently forgetting cooldowns.
    pub fn open(config: FaucetConfig, backend: B) -> Result<Self, FaucetError> {
        config.validate().map_err(FaucetError::InvalidInput)?;
        let state = load_state(&config.state_file)?;
        let now = unix_now();
        let mut state = state;
        state
            .prune(now, config.cooldown_secs.max(3_600))
            .map_err(|e| FaucetError::State(e.to_string()))?;
        Ok(Self {
            config,
            backend,
            state: Mutex::new(state),
            started_at: now,
        })
    }

    pub fn config(&self) -> &FaucetConfig {
        &self.config
    }

    /// Grant test coins to `address`. `now` is Unix seconds and exists as a
    /// parameter so cooldown behaviour is deterministic in tests.
    pub fn grant_at(&self, address: &str, now: u64) -> Result<FaucetGrant, FaucetError> {
        let address = address.trim();
        if address.is_empty() || address.len() > 128 || address.chars().any(|c| c.is_control()) {
            return Err(FaucetError::InvalidAddress(
                "expected a kst1... or ksub1... address".into(),
            ));
        }
        if let Err(message) = self.backend.validate_address(address) {
            return Err(FaucetError::InvalidAddress(message));
        }

        // Reserve the grant durably BEFORE broadcasting. If the process dies
        // after this point the address stays rate-limited (conservative).
        let (previous_grant, previous_times) = {
            let mut state = self
                .state
                .lock()
                .map_err(|_| FaucetError::State("rate-limit lock poisoned".into()))?;
            state
                .prune(now, self.config.cooldown_secs.max(3_600))
                .map_err(|e| FaucetError::State(e.to_string()))?;
            if let Some(last) = state.last_grants.get(address).copied() {
                let elapsed = now.saturating_sub(last);
                if elapsed < self.config.cooldown_secs {
                    return Err(FaucetError::TooSoon {
                        retry_after_secs: self.config.cooldown_secs - elapsed,
                    });
                }
            }
            if self.config.max_grants_per_hour > 0
                && state.grant_times.len() >= self.config.max_grants_per_hour as usize
            {
                let oldest = state.grant_times.first().copied().unwrap_or(now);
                let retry_after_secs = oldest.saturating_add(3_600).saturating_sub(now).max(1);
                return Err(FaucetError::GlobalLimit { retry_after_secs });
            }
            let previous_grant = state.last_grants.insert(address.to_string(), now);
            let previous_times = state.grant_times.clone();
            state.grant_times.push(now);
            state.total_grants = state.total_grants.saturating_add(1);
            persist_state(&self.config.state_file, &state)?;
            (previous_grant, previous_times)
        };

        let txid = match self.backend.send(address, self.config.amount_atomic) {
            Ok(txid) => txid,
            Err(error) => {
                // The node did not accept a transaction: roll the reservation
                // back so the user can retry without waiting an hour.
                let rollback = (|| -> Result<(), FaucetError> {
                    let mut state = self
                        .state
                        .lock()
                        .map_err(|_| FaucetError::State("rate-limit lock poisoned".into()))?;
                    match previous_grant {
                        Some(previous) => {
                            state.last_grants.insert(address.to_string(), previous);
                        }
                        None => {
                            state.last_grants.remove(address);
                        }
                    }
                    state.grant_times = previous_times;
                    state.total_grants = state.total_grants.saturating_sub(1);
                    persist_state(&self.config.state_file, &state)
                })();
                let message = match rollback {
                    Ok(()) => error,
                    Err(state_error) => format!(
                        "{error}; additionally failed to roll back rate-limit state: {state_error}"
                    ),
                };
                return Err(FaucetError::Backend(message));
            }
        };

        let mut block_hashes = Vec::new();
        let mut warning = None;
        if self.config.confirm_blocks > 0 {
            match self.backend.generate_blocks(self.config.confirm_blocks) {
                Ok(hashes) => block_hashes = hashes,
                Err(error) => {
                    warning = Some(format!(
                        "transaction was accepted by the node but {0} confirmation block(s) could not be mined: {1}",
                        self.config.confirm_blocks, error
                    ));
                }
            }
        }

        Ok(FaucetGrant {
            address: address.to_string(),
            network: "testnet".to_string(),
            amount_atomic: self.config.amount_atomic,
            amount_kst: format_kst(self.config.amount_atomic),
            txid,
            confirm_blocks_requested: self.config.confirm_blocks,
            block_hashes,
            warning,
        })
    }

    /// HTTP handler used by the binary and tests.
    pub fn handle_http(&self, request: &HttpRequest, now: u64) -> HttpResponse {
        let segments = request.segments();
        match (request.method.as_str(), segments.as_slice()) {
            ("GET", []) => HttpResponse::html(faucet_page(&self.config)),
            ("GET", ["health"]) => HttpResponse::json(
                200,
                &json!({"status": "ok", "service": "kostacon-faucet", "network": "testnet"}),
            ),
            ("GET", ["status"]) => HttpResponse::json(200, &self.status_json(now)),
            ("POST", ["faucet"]) => self.handle_grant_request(request, now),
            (_, ["faucet"]) => {
                HttpResponse::error(405, "use POST /faucet").with_header("Allow", "POST")
            }
            (_, []) => HttpResponse::error(405, "use GET / or POST /faucet")
                .with_header("Allow", "GET, POST"),
            _ => HttpResponse::error(404, "not found"),
        }
    }

    fn status_json(&self, now: u64) -> Value {
        let grants_last_hour = self
            .state
            .lock()
            .map(|state| {
                state
                    .grant_times
                    .iter()
                    .filter(|t| **t > now.saturating_sub(3_600))
                    .count()
            })
            .unwrap_or(0);
        json!({
            "service": "kostacon-faucet",
            "network": "testnet",
            "amount_atomic": self.config.amount_atomic,
            "amount_kst": format_kst(self.config.amount_atomic),
            "cooldown_secs": self.config.cooldown_secs,
            "max_grants_per_hour": self.config.max_grants_per_hour,
            "grants_last_hour": grants_last_hour,
            "confirm_blocks": self.config.confirm_blocks,
            "started_at": self.started_at,
            "node_reachable": self.backend.node_healthy(),
            "warning": "testnet coins only; they have no value",
        })
    }

    fn handle_grant_request(&self, request: &HttpRequest, now: u64) -> HttpResponse {
        let address = match extract_address(request) {
            Ok(address) => address,
            Err(message) => return HttpResponse::error(400, &message),
        };
        match self.grant_at(&address, now) {
            Ok(grant) => {
                HttpResponse::json(200, &serde_json::to_value(grant).unwrap_or(Value::Null))
            }
            Err(error) => {
                let response = HttpResponse::error(error.status(), &error.public_message());
                match error.retry_after_secs() {
                    Some(seconds) => response.with_header("Retry-After", seconds.to_string()),
                    None => response,
                }
            }
        }
    }
}

fn extract_address(request: &HttpRequest) -> Result<String, String> {
    if request.body.len() > 2048 {
        return Err("faucet request is too large".to_string());
    }
    let content_type = request
        .header("content-type")
        .unwrap_or("")
        .to_ascii_lowercase();
    if content_type.contains("application/json") {
        let value: Value = serde_json::from_slice(&request.body)
            .map_err(|_| "request body must be valid JSON".to_string())?;
        let address = value
            .get("address")
            .and_then(Value::as_str)
            .ok_or_else(|| "JSON body must contain an 'address' string".to_string())?;
        return Ok(address.to_string());
    }
    if content_type.contains("application/x-www-form-urlencoded") {
        let body = std::str::from_utf8(&request.body)
            .map_err(|_| "form body must be UTF-8".to_string())?;
        for pair in body.split('&') {
            let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
            if percent_decode(key) == "address" {
                return Ok(percent_decode(value));
            }
        }
        return Err("form body must contain 'address'".to_string());
    }
    Err("use Content-Type: application/json or application/x-www-form-urlencoded".to_string())
}

fn faucet_page(config: &FaucetConfig) -> String {
    format!(
        concat!(
            "<!doctype html><html lang='en'><head><meta charset='utf-8'>",
            "<meta name='viewport' content='width=device-width,initial-scale=1'>",
            "<title>KoStacon testnet faucet</title>",
            "<style>body{{font:16px system-ui;max-width:46rem;margin:3rem auto;padding:0 1rem;background:#0d1117;color:#e6edf3}}code,pre{{background:#161b22;padding:.15rem .3rem;border-radius:.25rem}}input{{width:100%;padding:.7rem;margin:.5rem 0;background:#0d1117;color:#e6edf3;border:1px solid #30363d;border-radius:.35rem}}button{{padding:.7rem 1.2rem;background:#238636;color:#fff;border:0;border-radius:.35rem;cursor:pointer}}pre{{padding:1rem;white-space:pre-wrap;word-break:break-word}}.warn{{border-left:4px solid #d29922;padding:.6rem 1rem;background:#161b22}}</style>",
            "</head><body><h1>KoStacon testnet faucet</h1>",
            "<p class='warn'><strong>Testnet only.</strong> Coins have no value. Never use a real wallet seed or a mainnet address.</p>",
            "<p>Send {amount} KST to a <code>kst1...</code> or <code>ksub1...</code> testnet address. One grant per address every {cooldown} seconds. Confirmations requested: {confirm}.</p>",
            "<form id='faucet'><label for='address'>Testnet address</label>\n",
            "<input id='address' name='address' autocomplete='off' spellcheck='false' placeholder='kst1...' required>",
            "<button type='submit'>Request test KST</button></form><pre id='result' aria-live='polite'>Ready.</pre>",
            "<p>JSON API: <code>POST /faucet</code> with <code>{{\"address\":\"kst1...\"}}</code>. Status: <a href='/status'>/status</a>.</p>",
            "<script>const f=document.getElementById('faucet'),o=document.getElementById('result');f.addEventListener('submit',async e=>{{e.preventDefault();o.textContent='Requesting...';try{{const r=await fetch('/faucet',{{method:'POST',headers:{{'Content-Type':'application/json'}},body:JSON.stringify({{address:document.getElementById('address').value}})}});const j=await r.json();o.textContent=JSON.stringify(j,null,2);}}catch(x){{o.textContent='Request failed: '+x;}}}});</script>",
            "</body></html>"
        ),
        amount = format_kst(config.amount_atomic),
        cooldown = config.cooldown_secs,
        confirm = config.confirm_blocks,
    )
}

fn load_state(path: &Path) -> Result<FaucetState, FaucetError> {
    match std::fs::read_to_string(path) {
        Ok(text) => {
            let state: FaucetState = serde_json::from_str(&text)
                .map_err(|e| FaucetError::State(format!("corrupt faucet rate-limit state: {e}")))?;
            if state.schema != FAUCET_STATE_SCHEMA {
                return Err(FaucetError::State(format!(
                    "unsupported faucet rate-limit state schema {} (expected {FAUCET_STATE_SCHEMA})",
                    state.schema
                )));
            }
            Ok(state)
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(FaucetState::default()),
        Err(error) => Err(FaucetError::State(format!(
            "cannot read faucet state: {error}"
        ))),
    }
}

fn persist_state(path: &Path, state: &FaucetState) -> Result<(), FaucetError> {
    let parent = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    std::fs::create_dir_all(parent)
        .map_err(|e| FaucetError::State(format!("cannot create faucet state directory: {e}")))?;
    let body = serde_json::to_vec_pretty(state)
        .map_err(|e| FaucetError::State(format!("cannot serialize faucet state: {e}")))?;
    let tmp = path.with_extension("json.tmp");
    {
        use std::io::Write;
        let mut file = std::fs::File::create(&tmp).map_err(|e| {
            FaucetError::State(format!("cannot create faucet state temp file: {e}"))
        })?;
        file.write_all(&body)
            .map_err(|e| FaucetError::State(format!("cannot write faucet state: {e}")))?;
        file.sync_all()
            .map_err(|e| FaucetError::State(format!("cannot fsync faucet state: {e}")))?;
    }
    #[cfg(windows)]
    if path.exists() {
        std::fs::remove_file(path)
            .map_err(|e| FaucetError::State(format!("cannot replace faucet state: {e}")))?;
    }
    std::fs::rename(&tmp, path)
        .map_err(|e| FaucetError::State(format!("cannot publish faucet state: {e}")))?;
    Ok(())
}

fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or(0)
}

/// Format atomic units as KST without floating point.
pub fn format_kst(atomic: u64) -> String {
    let whole = atomic / ATOMIC_PER_KST;
    let fraction = atomic % ATOMIC_PER_KST;
    if fraction == 0 {
        format!("{whole}")
    } else {
        let mut fraction = format!("{fraction:08}");
        while fraction.ends_with('0') {
            fraction.pop();
        }
        format!("{whole}.{fraction}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;

    #[derive(Clone)]
    struct MockBackend {
        valid: bool,
        fail_send: bool,
        fail_mine: bool,
        sends: Arc<AtomicUsize>,
        mines: Arc<AtomicUsize>,
    }

    impl MockBackend {
        fn ok() -> Self {
            Self {
                valid: true,
                fail_send: false,
                fail_mine: false,
                sends: Arc::new(AtomicUsize::new(0)),
                mines: Arc::new(AtomicUsize::new(0)),
            }
        }
    }

    impl FaucetBackend for MockBackend {
        fn validate_address(&self, _address: &str) -> Result<(), String> {
            if self.valid {
                Ok(())
            } else {
                Err("bad test address".into())
            }
        }

        fn send(&self, _address: &str, _amount_atomic: u64) -> Result<String, String> {
            self.sends.fetch_add(1, Ordering::SeqCst);
            if self.fail_send {
                Err("mock send failure".into())
            } else {
                Ok("11".repeat(32))
            }
        }

        fn generate_blocks(&self, count: u64) -> Result<Vec<String>, String> {
            self.mines.fetch_add(count as usize, Ordering::SeqCst);
            if self.fail_mine {
                Err("mock mining failure".into())
            } else {
                Ok(vec!["22".repeat(32)])
            }
        }

        fn node_healthy(&self) -> bool {
            true
        }
    }

    fn config(dir: &tempfile::TempDir) -> FaucetConfig {
        FaucetConfig {
            amount_atomic: DEFAULT_AMOUNT_ATOMIC,
            cooldown_secs: 3_600,
            max_grants_per_hour: 10,
            confirm_blocks: 1,
            state_file: dir.path().join("faucet-state.json"),
        }
    }

    #[test]
    fn cooldown_and_retry_after_are_exact() {
        let dir = tempfile::tempdir().unwrap();
        let faucet = Faucet::open(config(&dir), MockBackend::ok()).unwrap();
        let first = faucet.grant_at("kst1test", 1_000).unwrap();
        assert_eq!(first.txid, "11".repeat(32));
        assert_eq!(first.block_hashes, vec!["22".repeat(32)]);
        let err = faucet.grant_at("kst1test", 1_500).unwrap_err();
        assert_eq!(
            err,
            FaucetError::TooSoon {
                retry_after_secs: 3_100
            }
        );
        assert!(faucet.grant_at("kst1test", 4_600).is_ok());
    }

    #[test]
    fn rate_limit_survives_restart() {
        let dir = tempfile::tempdir().unwrap();
        let cfg = config(&dir);
        let now = unix_now();
        {
            let faucet = Faucet::open(cfg.clone(), MockBackend::ok()).unwrap();
            faucet.grant_at("kst1test", now).unwrap();
        }
        let faucet = Faucet::open(cfg, MockBackend::ok()).unwrap();
        assert!(matches!(
            faucet.grant_at("kst1test", now + 100),
            Err(FaucetError::TooSoon { .. })
        ));
    }

    #[test]
    fn failed_send_rolls_back_the_reservation() {
        let dir = tempfile::tempdir().unwrap();
        let mut backend = MockBackend::ok();
        backend.fail_send = true;
        let faucet = Faucet::open(config(&dir), backend).unwrap();
        assert!(matches!(
            faucet.grant_at("kst1test", 100),
            Err(FaucetError::Backend(_))
        ));
        let state = std::fs::read_to_string(dir.path().join("faucet-state.json")).unwrap();
        let state: FaucetState = serde_json::from_str(&state).unwrap();
        assert!(state.last_grants.is_empty());
        assert!(state.grant_times.is_empty());
    }

    #[test]
    fn mining_failure_keeps_the_grant_but_reports_a_warning() {
        let dir = tempfile::tempdir().unwrap();
        let mut backend = MockBackend::ok();
        backend.fail_mine = true;
        let faucet = Faucet::open(config(&dir), backend).unwrap();
        let grant = faucet.grant_at("kst1test", 100).unwrap();
        assert!(grant.block_hashes.is_empty());
        assert!(grant.warning.is_some());
        assert!(matches!(
            faucet.grant_at("kst1test", 101),
            Err(FaucetError::TooSoon { .. })
        ));
    }

    #[test]
    fn invalid_address_never_calls_send_or_records_state() {
        let dir = tempfile::tempdir().unwrap();
        let mut backend = MockBackend::ok();
        backend.valid = false;
        let sends = Arc::clone(&backend.sends);
        let faucet = Faucet::open(config(&dir), backend).unwrap();
        assert!(matches!(
            faucet.grant_at("nope", 100),
            Err(FaucetError::InvalidAddress(_))
        ));
        assert_eq!(sends.load(Ordering::SeqCst), 0);
        assert!(!dir.path().join("faucet-state.json").exists());
    }

    #[test]
    fn global_hourly_cap_is_enforced() {
        let dir = tempfile::tempdir().unwrap();
        let mut cfg = config(&dir);
        cfg.max_grants_per_hour = 1;
        let faucet = Faucet::open(cfg, MockBackend::ok()).unwrap();
        faucet.grant_at("kst1first", 100).unwrap();
        assert!(matches!(
            faucet.grant_at("kst1second", 100),
            Err(FaucetError::GlobalLimit {
                retry_after_secs: 3_600
            })
        ));
        assert!(faucet.grant_at("kst1second", 3_700).is_ok());
    }

    #[test]
    fn corrupt_state_fails_closed() {
        let dir = tempfile::tempdir().unwrap();
        let cfg = config(&dir);
        std::fs::write(&cfg.state_file, "{not-json").unwrap();
        assert!(matches!(
            Faucet::open(cfg, MockBackend::ok()),
            Err(FaucetError::State(_))
        ));
    }

    #[test]
    fn http_post_json_grants_and_reports_retry_after() {
        let dir = tempfile::tempdir().unwrap();
        let faucet = Faucet::open(config(&dir), MockBackend::ok()).unwrap();
        let mut request = HttpRequest {
            method: "POST".into(),
            path: "/faucet".into(),
            query: None,
            headers: BTreeMap::new(),
            body: b"{\"address\":\"kst1test\"}".to_vec(),
        };
        request
            .headers
            .insert("content-type".into(), "application/json".into());
        let ok = faucet.handle_http(&request, 1_000);
        assert_eq!(ok.status, 200);
        let second = faucet.handle_http(&request, 1_001);
        assert_eq!(second.status, 429);
        assert!(second
            .headers
            .iter()
            .any(|(name, value)| name == "Retry-After" && value == "3599"));
        let body: Value = serde_json::from_slice(&second.body).unwrap();
        assert!(body["error"].as_str().unwrap().contains("retry after"));
    }

    #[test]
    fn http_get_faucet_is_rejected() {
        let dir = tempfile::tempdir().unwrap();
        let faucet = Faucet::open(config(&dir), MockBackend::ok()).unwrap();
        let request = HttpRequest {
            method: "GET".into(),
            path: "/faucet".into(),
            query: Some("address=kst1test".into()),
            headers: BTreeMap::new(),
            body: Vec::new(),
        };
        assert_eq!(faucet.handle_http(&request, 1_000).status, 405);
    }

    #[test]
    fn index_html_has_testnet_warning_and_escaped_static_content() {
        let dir = tempfile::tempdir().unwrap();
        let faucet = Faucet::open(config(&dir), MockBackend::ok()).unwrap();
        let request = HttpRequest {
            method: "GET".into(),
            path: "/".into(),
            query: None,
            headers: BTreeMap::new(),
            body: Vec::new(),
        };
        let response = faucet.handle_http(&request, 1_000);
        let html = String::from_utf8(response.body).unwrap();
        assert!(html.contains("Testnet only"));
        assert!(html.contains("kst1"));
        assert!(!html.contains("<script>alert"));
    }

    #[test]
    fn format_kst_is_exact() {
        assert_eq!(format_kst(0), "0");
        assert_eq!(format_kst(10 * ATOMIC_PER_KST), "10");
        assert_eq!(format_kst(1), "0.00000001");
        assert_eq!(format_kst(123_450_000), "1.2345");
    }
}
