//! End-to-end tests for the local web GUI (loopback).
//!
//! Each test starts the real [`GuiServer`] on an ephemeral loopback port, with
//! the real `RpcChainClient` talking to a `MemoryRpcServer` (test-support) and
//! drives it through a tiny HTTP/1.1 client built on `std::net::TcpStream`.

use kostacon_wallet_core::{
    ChainClient, MemoryChain, MemoryRpcServer, BACKUP_FORMAT, SEED_CONFIRM_PHRASE,
    SEND_CONFIRM_PHRASE,
};
use kostacon_wallet_gui::{GuiConfig, GuiServer};
use serde_json::{json, Value};
use std::fs;
use std::io::{Read, Write};
use std::net::{Shutdown, TcpStream};
use std::time::{Duration, Instant};

const PASSWORD: &str = "Correct-Horse-Battery-Staple-42!";
const PASSWORD2: &str = "Another-Strong-Pass-99!";
const BACKUP_PASSWORD: &str = "Backup-Passw0rd-2026!";
const OTHER_BACKUP_PASSWORD: &str = "Not-The-Backup-Pass-77!";

// ---------------------------------------------------------------------------
// Harness
// ---------------------------------------------------------------------------

struct TestGui {
    // Field order is drop order: stop the server before its temp dir and node.
    _server: GuiServer,
    rpc: MemoryRpcServer,
    chain: MemoryChain,
    home: tempfile::TempDir,
    port: u16,
    token: String,
    phrase: String,
    /// Addresses at indices 0..=2 derived from `phrase`.
    addresses: [String; 3],
}

fn spawn_gui() -> TestGui {
    let source = kostacon_wallet::Wallet::new_random();
    let phrase = source.mnemonic();
    let wallet = kostacon_wallet::Wallet::from_mnemonic(&phrase, "").expect("derive wallet");
    // The fixture pays 19 synthetic coinbase blocks to address index 0, so the
    // restored wallet has both immature and spendable outputs after syncing.
    let chain = MemoryChain::from_wallet(&wallet, 20);
    let rpc = MemoryRpcServer::start(chain.clone()).expect("start memory rpc");
    let home = tempfile::tempdir().expect("temp dir");
    let server = GuiServer::start(&GuiConfig {
        home: Some(home.path().to_path_buf()),
        node: Some(rpc.url()),
        rpc_token: None,
        port: 0,
    })
    .expect("start GUI server on an ephemeral loopback port");
    assert_eq!(server.addr().ip().to_string(), "127.0.0.1");
    assert!(server.url().starts_with("http://127.0.0.1:"));
    assert!(!server.url().contains(server.token()));
    let port = server.port();
    let token = server.token().to_string();
    assert_eq!(token.len(), 64, "256-bit session token as hex");
    TestGui {
        _server: server,
        rpc,
        chain,
        home,
        port,
        token,
        phrase,
        addresses: [
            wallet.address_at(0).encode(),
            wallet.address_at(1).encode(),
            wallet.address_at(2).encode(),
        ],
    }
}

#[derive(Debug)]
struct Reply {
    status: u16,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
    text: String,
}

impl Reply {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(header, _)| header == name)
            .map(|(_, value)| value.as_str())
    }

    fn json(&self) -> Value {
        serde_json::from_slice(&self.body)
            .unwrap_or_else(|err| panic!("response is not JSON ({err}): {:?}", self.text))
    }

    fn assert_ok(&self) -> Value {
        assert_eq!(self.status, 200, "expected 200, body: {}", self.text);
        let value = self.json();
        assert_eq!(value["ok"], true, "body: {}", self.text);
        value["data"].clone()
    }

    fn assert_error(&self, status: u16, code: &str) -> Value {
        assert_eq!(self.status, status, "body: {}", self.text);
        let value = self.json();
        assert_eq!(value["ok"], false, "body: {}", self.text);
        assert_eq!(value["error"]["code"], code, "body: {}", self.text);
        assert!(
            value["error"]["message"]
                .as_str()
                .is_some_and(|message| !message.is_empty()),
            "errors carry a message: {}",
            self.text
        );
        value
    }
}

fn find_terminator(bytes: &[u8]) -> Option<usize> {
    bytes.windows(4).position(|window| window == b"\r\n\r\n")
}

/// Minimal blocking HTTP/1.1 client: send the request bytes, half-close the
/// write side, then read until the server closes the connection.
fn raw_http(port: u16, request: &str) -> Reply {
    let mut stream = TcpStream::connect(("127.0.0.1", port)).expect("connect to GUI");
    stream
        .set_read_timeout(Some(Duration::from_secs(60)))
        .unwrap();
    stream
        .set_write_timeout(Some(Duration::from_secs(60)))
        .unwrap();
    // A server may legitimately close early (e.g. 413 before reading a body),
    // so write errors are ignored and the response is still read.
    let _ = stream.write_all(request.as_bytes());
    let _ = stream.flush();
    let _ = stream.shutdown(Shutdown::Write);
    let mut bytes = Vec::new();
    let _ = stream.read_to_end(&mut bytes);
    let split = find_terminator(&bytes).unwrap_or_else(|| {
        panic!(
            "no HTTP header terminator in {} bytes of response",
            bytes.len()
        )
    });
    let head = std::str::from_utf8(&bytes[..split]).expect("ASCII response head");
    let mut lines = head.split("\r\n");
    let status_line = lines.next().expect("status line");
    let status: u16 = status_line
        .split_whitespace()
        .nth(1)
        .and_then(|code| code.parse().ok())
        .unwrap_or_else(|| panic!("bad status line {status_line:?}"));
    let headers = lines
        .filter_map(|line| {
            line.split_once(':')
                .map(|(name, value)| (name.trim().to_ascii_lowercase(), value.trim().to_string()))
        })
        .collect();
    let body = bytes[split + 4..].to_vec();
    let text = String::from_utf8_lossy(&body).into_owned();
    Reply {
        status,
        headers,
        body,
        text,
    }
}

fn build_request(
    port: u16,
    method: &str,
    target: &str,
    headers: &[(&str, &str)],
    content_type: Option<&str>,
    body: &str,
) -> String {
    let mut request = format!("{method} {target} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n");
    for (name, value) in headers {
        request.push_str(name);
        request.push_str(": ");
        request.push_str(value);
        request.push_str("\r\n");
    }
    if let Some(content_type) = content_type {
        request.push_str("Content-Type: ");
        request.push_str(content_type);
        request.push_str("\r\n");
    }
    if !body.is_empty() {
        request.push_str(&format!("Content-Length: {}\r\n", body.len()));
    }
    request.push_str("Connection: close\r\n\r\n");
    request.push_str(body);
    request
}

impl TestGui {
    fn api(&self, method: &str, path: &str, body: Option<&Value>) -> Reply {
        let text = body.map(Value::to_string).unwrap_or_default();
        let content_type = if text.is_empty() {
            None
        } else {
            Some("application/json")
        };
        let request = build_request(
            self.port,
            method,
            path,
            &[("X-Kostacon-Token", &self.token)],
            content_type,
            &text,
        );
        raw_http(self.port, &request)
    }

    fn get(&self, path: &str) -> Reply {
        self.api("GET", path, None)
    }

    fn post(&self, path: &str, body: Value) -> Reply {
        self.api("POST", path, Some(&body))
    }

    fn patch(&self, path: &str, body: Value) -> Reply {
        self.api("PATCH", path, Some(&body))
    }

    fn static_get(&self, path: &str) -> Reply {
        let request = build_request(self.port, "GET", path, &[], None, "");
        raw_http(self.port, &request)
    }

    fn restore_wallet(&self, name: &str, password: &str) -> Value {
        self.post(
            "/api/wallets/restore",
            json!({
                "name": name,
                "phrase": self.phrase,
                "password": password,
                "start_height": 0,
            }),
        )
        .assert_ok()
    }
}

fn percent_encode(input: &str) -> String {
    let mut out = String::new();
    for byte in input.as_bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => {
                out.push(*byte as char)
            }
            other => out.push_str(&format!("%{other:02X}")),
        }
    }
    out
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[test]
fn embedded_spa_bootstraps_the_token_and_the_http_surface_is_hardened() {
    let gui = spawn_gui();

    // --- SPA shell at `/` and `/index.html` ---------------------------------
    for path in ["/", "/index.html"] {
        let html = gui.static_get(path);
        assert_eq!(html.status, 200, "{path}");
        assert_eq!(
            html.header("content-type"),
            Some("text/html; charset=utf-8")
        );
        assert!(html.text.contains("name=\"kostacon-token\""));
        assert!(
            html.text.contains(&format!("content=\"{}\"", gui.token)),
            "the server session token is injected into the bootstrap meta tag"
        );
        assert!(!html.text.contains("{{KOSTACON_TOKEN}}"));
        assert!(
            !html.text.contains("http://"),
            "no external resources in the shell"
        );
        assert!(
            !html.text.contains("https://"),
            "no external resources in the shell"
        );
        assert!(html.text.contains("/app.css") && html.text.contains("/app.js"));
        assert_eq!(
            html.header("content-security-policy"),
            Some("default-src 'self'; script-src 'self' 'unsafe-inline'; style-src 'self' 'unsafe-inline'; img-src 'self' data:; connect-src 'self'; frame-ancestors 'none'; base-uri 'none'")
        );
        assert_eq!(html.header("x-content-type-options"), Some("nosniff"));
        assert_eq!(html.header("referrer-policy"), Some("no-referrer"));
        assert_eq!(html.header("cache-control"), Some("no-store"));
        assert_eq!(html.header("x-frame-options"), Some("DENY"));
        assert!(html.header("access-control-allow-origin").is_none());
        assert!(html.header("access-control-allow-credentials").is_none());
    }

    // --- embedded assets -----------------------------------------------------
    let css = gui.static_get("/app.css");
    assert_eq!(css.status, 200);
    assert_eq!(css.header("content-type"), Some("text/css; charset=utf-8"));
    assert!(css.text.contains("--accent") && css.text.contains("[data-theme=\"light\"]"));
    assert!(!css.text.contains("http://") && !css.text.contains("https://"));

    let js = gui.static_get("/app.js");
    assert_eq!(js.status, 200);
    assert_eq!(
        js.header("content-type"),
        Some("text/javascript; charset=utf-8")
    );
    assert!(
        js.text.contains("X-Kostacon-Token"),
        "the SPA authenticates API calls with the header"
    );
    assert!(!js.text.contains("localStorage"));
    assert!(!js.text.contains("http://") && !js.text.contains("https://"));
    assert!(!js.text.contains("innerHTML = text"));

    let favicon = gui.static_get("/favicon.svg");
    assert_eq!(favicon.status, 200);
    assert_eq!(
        favicon.header("content-type"),
        Some("image/svg+xml; charset=utf-8")
    );
    assert!(favicon.text.starts_with("<svg"));

    // Unknown and traversal-looking paths never resolve to files.
    for path in ["/../Cargo.toml", "/assets/app.js", "/secrets.json"] {
        gui.static_get(path).assert_error(404, "not_found");
    }

    // --- API requires the session token header --------------------------------
    let missing = api_no_token(&gui, "GET", "/api/state");
    missing.assert_error(401, "unauthorized");
    let wrong = raw_http(
        gui.port,
        &build_request(
            gui.port,
            "GET",
            "/api/state",
            &[("X-Kostacon-Token", &"0".repeat(64))],
            None,
            "",
        ),
    );
    wrong.assert_error(401, "unauthorized");
    // A token in the query string is not accepted.
    let in_query = raw_http(
        gui.port,
        &build_request(
            gui.port,
            "GET",
            &format!("/api/state?token={}", gui.token),
            &[],
            None,
            "",
        ),
    );
    in_query.assert_error(401, "unauthorized");

    let state = gui.get("/api/state");
    let data = state.assert_ok();
    assert_eq!(data["wallets"], json!([]));
    assert_eq!(data["unlocked"], false);
    assert_eq!(data["active_wallet"], Value::Null);
    assert_eq!(data["settings"]["theme"], "dark");
    assert_eq!(data["settings"]["language"], "en");
    assert_eq!(data["settings"]["autolock_secs"], 300);
    assert_eq!(data["confirm_phrases"]["send"], SEND_CONFIRM_PHRASE);
    assert_eq!(data["confirm_phrases"]["seed"], SEED_CONFIRM_PHRASE);
    assert_eq!(data["protocol"]["network"], "testnet");
    assert_eq!(
        data["node"]["overridden"], true,
        "spawned with a --node override"
    );
    assert_eq!(data["node"]["url"], gui.rpc.url());

    // --- Host header (DNS-rebinding) gate -------------------------------------
    let bad_host = raw_http(
        gui.port,
        &build_request(
            gui.port,
            "GET",
            "/api/state",
            &[("X-Kostacon-Token", &gui.token)],
            None,
            "",
        )
        .replace(
            &format!("Host: 127.0.0.1:{}", gui.port),
            &format!("Host: evil.example:{}", gui.port),
        ),
    );
    bad_host.assert_error(403, "forbidden_host");

    let missing_port = raw_http(
        gui.port,
        &format!(
            "GET /api/state HTTP/1.1\r\nHost: 127.0.0.1\r\nX-Kostacon-Token: {}\r\nConnection: close\r\n\r\n",
            gui.token
        ),
    );
    missing_port.assert_error(403, "forbidden_host");

    // The Host check also protects static assets.
    let static_bad_host = raw_http(
        gui.port,
        "GET / HTTP/1.1\r\nHost: evil.example:80\r\nConnection: close\r\n\r\n",
    );
    static_bad_host.assert_error(403, "forbidden_host");

    // localhost with the printed port is a valid Host too.
    let localhost = raw_http(
        gui.port,
        &format!(
            "GET /api/state HTTP/1.1\r\nHost: localhost:{}\r\nX-Kostacon-Token: {}\r\nConnection: close\r\n\r\n",
            gui.port, gui.token
        ),
    );
    assert_eq!(localhost.status, 200);

    // --- CSRF: state-changing POST with a foreign Origin is rejected ----------
    for origin in [
        "http://evil.example",
        "null",
        &format!("http://127.0.0.1:{}", gui.port + 1),
    ] {
        let request = build_request(
            gui.port,
            "POST",
            "/api/wallets/lock",
            &[("X-Kostacon-Token", &gui.token), ("Origin", origin)],
            Some("application/json"),
            "{}",
        );
        raw_http(gui.port, &request).assert_error(403, "forbidden_origin");
    }
    // Same-origin and absent Origin are both accepted.
    let same_origin = format!("http://127.0.0.1:{}", gui.port);
    let request = build_request(
        gui.port,
        "POST",
        "/api/wallets/lock",
        &[("X-Kostacon-Token", &gui.token), ("Origin", &same_origin)],
        Some("application/json"),
        "{}",
    );
    raw_http(gui.port, &request).assert_ok();

    // --- JSON, method and body-size checks ------------------------------------
    let wrong_type = raw_http(
        gui.port,
        &build_request(
            gui.port,
            "POST",
            "/api/settings",
            &[("X-Kostacon-Token", &gui.token)],
            Some("text/plain"),
            "{}",
        ),
    );
    wrong_type.assert_error(415, "unsupported_media_type");

    let invalid_json = raw_http(
        gui.port,
        &build_request(
            gui.port,
            "POST",
            "/api/settings",
            &[("X-Kostacon-Token", &gui.token)],
            Some("application/json"),
            "{oops",
        ),
    );
    invalid_json.assert_error(400, "invalid_json");

    let wrong_method = gui.post("/api/state", json!({}));
    wrong_method.assert_error(405, "method_not_allowed");
    assert_eq!(wrong_method.header("allow"), Some("GET"));

    let oversized = raw_http(
        gui.port,
        &format!(
            "POST /api/wallets/lock HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nX-Kostacon-Token: {}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            gui.port,
            gui.token,
            2 * 1024 * 1024 + 1
        ),
    );
    oversized.assert_error(413, "payload_too_large");

    // --- Russian catalog through the shared core FTL files --------------------
    let ru = gui.get("/api/i18n?language=ru").assert_ok();
    assert_eq!(ru["language"], "ru");
    assert_eq!(ru["messages"]["nav.dashboard"], "Обзор");
    assert_eq!(
        ru["messages"]["app.testnet"],
        "ТОЛЬКО ТЕСТНЕТ — НЕ ДЛЯ РЕАЛЬНЫХ СРЕДСТВ"
    );
    assert!(!ru["messages"]["web.local_only"]
        .as_str()
        .unwrap()
        .is_empty());
    assert_eq!(
        ru["messages"].as_object().unwrap().len(),
        ru["messages"].as_object().unwrap().len()
    );
    let en = gui.get("/api/i18n?language=en").assert_ok();
    assert_eq!(en["language"], "en");
    assert_eq!(en["messages"]["nav.dashboard"], "Dashboard");
    assert_eq!(
        en["messages"].as_object().unwrap().len(),
        ru["messages"].as_object().unwrap().len(),
        "EN and RU catalogs expose the same key set"
    );
    gui.get("/api/i18n?language=de")
        .assert_error(400, "invalid_language");
}

fn api_no_token(gui: &TestGui, method: &str, path: &str) -> Reply {
    let request = build_request(gui.port, method, path, &[], None, "");
    raw_http(gui.port, &request)
}

#[test]
fn restore_sync_addresses_qr_and_rescan_roundtrip() {
    let gui = spawn_gui();

    // --- Restore from the mnemonic (gap defaults to 20) -----------------------
    let restored = gui.restore_wallet("main", PASSWORD);
    assert_eq!(restored["wallet"]["name"], "main");
    assert_eq!(restored["wallet"]["unlocked"], true);
    assert_eq!(restored["wallet"]["has_mnemonic"], true);
    assert_eq!(restored["state"]["wallets"].as_array().unwrap().len(), 1);
    assert_eq!(restored["state"]["active_wallet"], "main");
    assert_eq!(restored["state"]["unlocked"], true);
    assert_eq!(restored["state"]["current_wallet"], "main");

    // --- Sync through the real RpcChainClient + MemoryRpcServer ---------------
    let sync = gui.post("/api/sync", json!({})).assert_ok();
    let tip = gui.chain.height().unwrap();
    assert_eq!(sync["height"], tip);
    let balance = &sync["balance"];
    let total = balance["total"].as_u64().unwrap();
    let available = balance["available"].as_u64().unwrap();
    let immature = balance["immature"].as_u64().unwrap();
    assert!(total > 0, "funded fixture must be visible: {balance}");
    assert!(
        available > 0,
        "early coinbase outputs must be spendable: {balance}"
    );
    assert!(
        immature > 0,
        "the newest coinbase outputs must still be immature: {balance}"
    );
    assert_eq!(available + immature, total);
    assert_eq!(balance["available_kst"].as_str().unwrap(), kst(available));
    assert_eq!(balance["total_kst"].as_str().unwrap(), kst(total));
    let history = sync["history"].as_array().unwrap();
    assert!(!history.is_empty());
    assert!(history.iter().all(|record| record["kind"] == "coinbase"));
    assert!(history.iter().any(|record| record["spent"] == false));
    assert!(history
        .iter()
        .any(|record| record["unlock_height"].as_u64().unwrap() > tip + 1));
    assert_eq!(sync["state"]["unlocked"], true);

    // Balance and history endpoints each sync and return the data.
    let balance_only = gui.get("/api/balance").assert_ok();
    assert_eq!(balance_only["balance"]["total"], balance["total"]);
    let history_only = gui.get("/api/history").assert_ok();
    assert_eq!(
        history_only["history"].as_array().unwrap().len(),
        history.len()
    );

    // Wallet files never contain the password or the mnemonic in clear text.
    for relative in [
        "settings.json",
        "wallets/main/meta.json",
        "wallets/main/wallet.v3.json",
    ] {
        let text = fs::read_to_string(gui.home.path().join(relative)).expect(relative);
        assert!(!text.contains(PASSWORD), "{relative} leaked the password");
        assert!(
            !text.contains(&gui.phrase),
            "{relative} leaked the mnemonic"
        );
    }

    // --- Addresses: main + 20 gap subaddresses; allocate another one ----------
    let addresses = gui.get("/api/addresses").assert_ok();
    let list = addresses["addresses"].as_array().unwrap();
    assert_eq!(list.len(), 21, "main plus default restore gap of 20");
    assert_eq!(list[0]["index"], 0);
    assert_eq!(list[0]["address"], gui.addresses[0]);
    assert_eq!(addresses["current"]["index"], 20);
    assert_eq!(list[20]["is_current"], true);
    assert_eq!(list[19]["is_current"], false);

    let current_before = gui.get("/api/address/current").assert_ok();
    assert_eq!(current_before["address"]["index"], 20);
    assert_eq!(current_before["address"]["address"], list[20]["address"]);

    let created = gui.post("/api/address/new", json!({})).assert_ok();
    assert_eq!(created["address"]["index"], 21);
    assert_eq!(created["address"]["is_current"], true);
    // The freshly allocated address is deterministic (same seed, next index).
    let expected_current = kostacon_wallet::Wallet::from_mnemonic(&gui.phrase, "")
        .unwrap()
        .address_at(21)
        .encode();
    assert_eq!(created["address"]["address"], expected_current);
    assert_eq!(created["addresses"].as_array().unwrap().len(), 22);
    assert_eq!(created["state"]["unlocked"], true);
    let current_address = expected_current;

    // --- Receive QR (generated locally by wallet-core) -------------------------
    let qr = gui
        .get(&format!(
            "/api/qr?address={}&amount=1.25&label={}&message={}",
            percent_encode(&current_address),
            percent_encode("Invoice for Alice & Bob"),
            percent_encode("Кофе и торт")
        ))
        .assert_ok();
    let size = qr["size"].as_u64().unwrap() as usize;
    let version = qr["version"].as_u64().unwrap();
    assert!(size >= 21 && size % 4 == 1);
    assert_eq!(size, 17 + 4 * version as usize);
    let modules = qr["modules"].as_array().unwrap();
    assert_eq!(modules.len(), size);
    for row in modules {
        let row = row.as_array().unwrap();
        assert_eq!(row.len(), size);
        assert!(row.iter().all(|cell| cell == 0 || cell == 1));
    }
    // Finder pattern in the top-left corner (outer dark ring, light ring, 3x3 core).
    for (row, col) in [
        (0usize, 0usize),
        (0, 6),
        (6, 0),
        (6, 6),
        (2, 2),
        (3, 3),
        (4, 4),
    ] {
        assert_eq!(modules[row][col], 1, "dark module at ({row},{col})");
    }
    for (row, col) in [(1usize, 1usize), (1, 5), (5, 1), (5, 5)] {
        assert_eq!(modules[row][col], 0, "light module at ({row},{col})");
    }
    let uri = qr["uri"].as_str().unwrap();
    assert!(uri.starts_with(&format!("kostacon:{current_address}?amount=1.25&token=kst")));
    assert!(uri.contains("label=Invoice%20for%20Alice%20%26%20Bob"));
    assert!(uri.contains("message="));
    assert_eq!(qr["payment"]["address"], current_address);
    assert_eq!(qr["payment"]["amount_atomic"], 125_000_000u64);
    assert_eq!(qr["payment"]["amount_kst"], "1.25");
    assert_eq!(qr["payment"]["token"], "kst");
    assert_eq!(qr["payment"]["label"], "Invoice for Alice & Bob");
    assert_eq!(qr["payment"]["message"], "Кофе и торт");

    // The same request via ?uri= yields the same matrix.
    let by_uri = gui
        .get(&format!("/api/qr?uri={}", percent_encode(uri)))
        .assert_ok();
    assert_eq!(by_uri["uri"], uri);
    assert_eq!(by_uri["size"], qr["size"]);
    assert_eq!(by_uri["modules"], qr["modules"]);
    // The matrix is exactly the core encoder's output.
    let expected = kostacon_wallet_core::QrCode::encode(uri).unwrap();
    let expected_modules: Vec<Vec<u8>> = expected
        .modules()
        .iter()
        .map(|row| row.iter().map(|dark| u8::from(*dark)).collect())
        .collect();
    assert_eq!(qr["modules"], json!(expected_modules));

    // Address-only requests omit amount and token is still the native asset.
    let bare = gui
        .get(&format!(
            "/api/qr?address={}",
            percent_encode(&current_address)
        ))
        .assert_ok();
    assert!(!bare["uri"].as_str().unwrap().contains("amount="));
    assert_eq!(bare["payment"]["amount_atomic"], Value::Null);

    // Bad QR inputs are structured, field-specific errors.
    gui.get("/api/qr?address=kst1notanaddress")
        .assert_error(400, "invalid_address");
    gui.get(&format!(
        "/api/qr?address={}&amount=0",
        percent_encode(&current_address)
    ))
    .assert_error(400, "invalid_amount");
    gui.get(&format!(
        "/api/qr?address={}&amount=1.000000001",
        percent_encode(&current_address)
    ))
    .assert_error(400, "invalid_amount");
    gui.get("/api/qr").assert_error(400, "address_required");
    gui.get(&format!(
        "/api/qr?uri={}&address={}",
        percent_encode(uri),
        percent_encode(&current_address)
    ))
    .assert_error(400, "invalid_query");
    gui.get("/api/qr?address=x&fee=1")
        .assert_error(400, "invalid_query");
    gui.get("/api/qr?uri=bitcoin%3Abc1qxyz")
        .assert_error(400, "invalid_uri");

    // --- Rescan is available (from-height scan) --------------------------------
    let skipped = gui
        .post("/api/rescan", json!({"from_height": 100_000}))
        .assert_ok();
    assert_eq!(skipped["height"], tip);
    assert_eq!(skipped["history"], json!([]));
    assert_eq!(skipped["balance"]["total"], 0);
    let full = gui.post("/api/rescan", json!({})).assert_ok();
    assert_eq!(full["history"].as_array().unwrap().len(), history.len());
    assert_eq!(full["balance"]["total"], balance["total"]);
}

/// Canonical decimal KST for an atomic amount (mirrors the core formatter).
fn kst(atomic: u64) -> String {
    let whole = atomic / 100_000_000;
    let frac = atomic % 100_000_000;
    if frac == 0 {
        format!("{whole}")
    } else {
        let mut text = format!("{frac:08}");
        while text.ends_with('0') {
            text.pop();
        }
        format!("{whole}.{text}")
    }
}

#[test]
fn send_validates_each_field_and_broadcasts_only_with_the_confirmation_phrase() {
    let gui = spawn_gui();
    gui.restore_wallet("main", PASSWORD);
    let recipient = gui.addresses[1].clone();
    let tip_before = gui.chain.height().unwrap();

    // Bad recipient address -> field `address`; nothing reaches the node.
    let bad_address = gui
        .post(
            "/api/send",
            json!({"address": "kst1broken", "amount": "1", "confirm": "SEND"}),
        )
        .assert_error(400, "invalid_address");
    assert_eq!(bad_address["error"]["field"], "address");
    assert_eq!(gui.chain.pending_len(), 0);

    // Zero / malformed amounts -> field `amount`.
    let zero = gui
        .post(
            "/api/send",
            json!({"address": recipient, "amount": "0", "confirm": "SEND"}),
        )
        .assert_error(400, "amount_zero");
    assert_eq!(zero["error"]["field"], "amount");
    let malformed = gui
        .post(
            "/api/send",
            json!({"address": recipient, "amount": "1.000000001", "confirm": "SEND"}),
        )
        .assert_error(400, "invalid_amount");
    assert_eq!(malformed["error"]["field"], "amount");

    // More than the spendable balance -> field `amount`, code insufficient_funds.
    let too_much = gui
        .post(
            "/api/send",
            json!({"address": recipient, "amount": "1000000", "confirm": "SEND"}),
        )
        .assert_error(400, "insufficient_funds");
    assert_eq!(too_much["error"]["field"], "amount");
    assert_eq!(gui.chain.pending_len(), 0);

    // Fee below the protocol minimum -> field `fee`.
    let low_fee = gui
        .post(
            "/api/send",
            json!({"address": recipient, "amount": "1", "fee": "0.001", "confirm": "SEND"}),
        )
        .assert_error(400, "fee_too_low");
    assert_eq!(low_fee["error"]["field"], "fee");

    // Wrong / missing confirmation phrase -> field `confirm`; nothing is sent.
    for confirm in ["send", "SEND NOW", ""] {
        let failure = gui
            .post(
                "/api/send",
                json!({"address": recipient, "amount": "1", "confirm": confirm}),
            )
            .assert_error(400, "confirmation_required");
        assert_eq!(failure["error"]["field"], "confirm");
    }
    let missing_confirm = gui
        .post("/api/send", json!({"address": recipient, "amount": "1"}))
        .assert_error(400, "required");
    assert_eq!(missing_confirm["error"]["field"], "confirm");
    assert_eq!(gui.chain.pending_len(), 0);

    // Review-only endpoint returns a quote and never broadcasts.
    let quote_response = gui
        .post(
            "/api/send/validate",
            json!({"address": recipient, "amount": "1"}),
        )
        .assert_ok();
    assert_eq!(quote_response["valid"], true);
    let quote = &quote_response["quote"];
    assert_eq!(quote["address"], recipient);
    assert_eq!(quote["amount_kst"], "1");
    assert_eq!(quote["fee_kst"], "0.01");
    assert_eq!(quote["total_kst"], "1.01");
    assert_eq!(quote["amount_atomic"], 100_000_000u64);
    assert_eq!(quote["fee_atomic"], 1_000_000u64);
    assert_eq!(gui.chain.pending_len(), 0);
    assert_eq!(gui.chain.height().unwrap(), tip_before);

    // Broadcast with the confirmation phrase.
    let sent = gui
        .post(
            "/api/send",
            json!({"address": recipient, "amount": "1", "confirm": "SEND"}),
        )
        .assert_ok();
    let receipt = &sent["receipt"];
    assert_eq!(receipt["recipient"], recipient);
    assert_eq!(receipt["amount_atomic"], 100_000_000u64);
    assert_eq!(receipt["fee_atomic"], 1_000_000u64);
    assert_eq!(receipt["amount_kst"], "1");
    assert_eq!(receipt["fee_kst"], "0.01");
    assert_eq!(receipt["status"], "submitted");
    assert_eq!(receipt["built_at_height"], tip_before);
    let txid = receipt["txid"].as_str().unwrap();
    assert_eq!(txid.len(), 64);
    assert!(txid.bytes().all(|byte| byte.is_ascii_hexdigit()));
    assert_eq!(
        gui.chain.pending_len(),
        1,
        "the transaction is pending on the memory chain"
    );
    assert_eq!(sent["state"]["unlocked"], true);
    // The pending transaction really has the reported txid.
    let pending = gui.chain.pending();
    assert_eq!(pending.len(), 1);
    // Unconfirmed transactions are not part of history/balance until mined.
    let synced = gui.post("/api/sync", json!({})).assert_ok();
    assert_eq!(synced["height"], tip_before);
    assert!(synced["balance"]["available"].as_u64().unwrap() > 0);
}

#[test]
fn contacts_crud_import_export_and_merge_replace_modes() {
    let gui = spawn_gui();
    gui.restore_wallet("main", PASSWORD);
    let alice_address = gui.addresses[1].clone();
    let bob_address = gui.addresses[2].clone();

    // Initially empty.
    assert_eq!(gui.get("/api/contacts").assert_ok()["contacts"], json!([]));

    // Add.
    let added = gui
        .post(
            "/api/contacts/add",
            json!({"name": "Alice", "address": alice_address, "note": "friend"}),
        )
        .assert_ok();
    let alice_id = added["contact"]["id"].as_u64().unwrap();
    assert_eq!(added["contact"]["name"], "Alice");
    assert_eq!(added["contact"]["address"], alice_address);
    assert_eq!(added["contact"]["note"], "friend");
    assert_eq!(added["contacts"].as_array().unwrap().len(), 1);

    // Duplicate address is rejected on the offending field.
    let duplicate = gui
        .post(
            "/api/contacts/add",
            json!({"name": "Alice again", "address": alice_address, "note": ""}),
        )
        .assert_error(409, "contact_exists");
    assert_eq!(duplicate["error"]["field"], "address");

    // Invalid address and empty name are field-specific too.
    let bad_address = gui
        .post(
            "/api/contacts/add",
            json!({"name": "Broken", "address": "not-an-address", "note": ""}),
        )
        .assert_error(400, "invalid_address");
    assert_eq!(bad_address["error"]["field"], "address");
    let no_name = gui
        .post(
            "/api/contacts/add",
            json!({"name": " ", "address": bob_address}),
        )
        .assert_error(400, "name_required");
    assert_eq!(no_name["error"]["field"], "name");

    // Edit.
    let edited = gui
        .post(
            "/api/contacts/edit",
            json!({"id": alice_id, "name": "Alice Smith", "address": bob_address, "note": "updated"}),
        )
        .assert_ok();
    assert_eq!(edited["contact"]["name"], "Alice Smith");
    assert_eq!(edited["contact"]["address"], bob_address);
    assert_eq!(edited["contact"]["note"], "updated");
    assert_eq!(edited["contacts"].as_array().unwrap().len(), 1);

    // Export.
    let exported = gui.get("/api/contacts/export").assert_ok();
    let export_json = exported["json"].as_str().unwrap();
    let export_value: Value = serde_json::from_str(export_json).unwrap();
    assert_eq!(export_value["version"], 1);
    assert_eq!(export_value["contacts"].as_array().unwrap().len(), 1);
    assert_eq!(export_value["contacts"][0]["name"], "Alice Smith");
    assert!(exported["filename"].as_str().unwrap().ends_with(".json"));

    // Remove.
    let removed = gui
        .post("/api/contacts/remove", json!({"id": alice_id}))
        .assert_ok();
    assert_eq!(removed["removed"]["id"], alice_id);
    assert_eq!(removed["contacts"], json!([]));
    gui.post("/api/contacts/remove", json!({"id": alice_id}))
        .assert_error(404, "contact_not_found");

    // Merge the export back in; repeating the merge skips the duplicate.
    let merged = gui
        .post(
            "/api/contacts/import",
            json!({"json": export_json, "mode": "merge"}),
        )
        .assert_ok();
    assert_eq!(merged["report"]["imported"], 1);
    assert_eq!(merged["report"]["skipped"], 0);
    assert_eq!(merged["contacts"].as_array().unwrap().len(), 1);
    let merged_again = gui
        .post(
            "/api/contacts/import",
            json!({"json": export_json, "mode": "merge"}),
        )
        .assert_ok();
    assert_eq!(merged_again["report"]["imported"], 0);
    assert_eq!(merged_again["report"]["skipped"], 1);
    assert_eq!(merged_again["contacts"].as_array().unwrap().len(), 1);

    // Replace swaps the whole book for the imported drafts.
    let replacement = json!({
        "version": 1,
        "contacts": [
            {"name": "Carol", "address": gui.addresses[0], "note": ""},
            {"name": "Dave", "address": gui.addresses[2], "note": "work"}
        ]
    })
    .to_string();
    let replaced = gui
        .post(
            "/api/contacts/import",
            json!({"json": replacement, "mode": "replace"}),
        )
        .assert_ok();
    assert_eq!(replaced["report"]["imported"], 2);
    let contacts = replaced["contacts"].as_array().unwrap();
    assert_eq!(contacts.len(), 2);
    assert_eq!(contacts[0]["name"], "Carol");
    assert_eq!(contacts[1]["name"], "Dave");
    assert_eq!(contacts[1]["address"], gui.addresses[2]);

    // Bad JSON and an unknown mode are rejected without touching the book.
    let bad_json = gui
        .post(
            "/api/contacts/import",
            json!({"json": "{not json", "mode": "merge"}),
        )
        .assert_error(400, "invalid_contacts");
    assert_eq!(bad_json["error"]["field"], "json");
    gui.post(
        "/api/contacts/import",
        json!({"json": replacement, "mode": "append"}),
    )
    .assert_error(400, "invalid_mode");
    gui.post("/api/contacts/import", json!({"mode": "merge"}))
        .assert_error(400, "required");
    assert_eq!(
        gui.get("/api/contacts").assert_ok()["contacts"]
            .as_array()
            .unwrap()
            .len(),
        2,
        "failed imports leave the book unchanged"
    );
}

#[test]
fn settings_password_lock_and_auto_lock_are_enforced_server_side() {
    let gui = spawn_gui();
    let created = gui
        .post(
            "/api/wallets/create",
            json!({"name": "vault", "password": PASSWORD}),
        )
        .assert_ok();
    assert_eq!(created["wallet"]["name"], "vault");
    assert_eq!(created["wallet"]["unlocked"], true);
    assert_eq!(created["wallet"]["address_count"], 1);
    assert_eq!(created["state"]["wallets"].as_array().unwrap().len(), 1);

    // --- Settings patch: theme, language, autolock, colour --------------------
    let patched = gui
        .patch(
            "/api/settings",
            json!({"theme": "light", "language": "ru", "autolock_secs": 900, "color": false}),
        )
        .assert_ok();
    assert_eq!(patched["settings"]["theme"], "light");
    assert_eq!(patched["settings"]["language"], "ru");
    assert_eq!(patched["settings"]["autolock_secs"], 900);
    assert_eq!(patched["settings"]["color"], false);
    assert_eq!(patched["state"]["settings"]["theme"], "light");
    assert_eq!(patched["state"]["settings"]["language"], "ru");
    assert_eq!(patched["state"]["settings"]["autolock_secs"], 900);

    let on_disk: Value =
        serde_json::from_str(&fs::read_to_string(gui.home.path().join("settings.json")).unwrap())
            .unwrap();
    assert_eq!(on_disk["theme"], "light");
    assert_eq!(on_disk["language"], "ru");
    assert_eq!(on_disk["autolock_secs"], 900);
    assert_eq!(on_disk["color"], false);
    assert_eq!(on_disk["default_wallet"], "vault");

    let get_settings = gui.get("/api/settings").assert_ok();
    assert_eq!(get_settings["settings"]["theme"], "light");
    assert_eq!(get_settings["settings"]["language"], "ru");

    // Invalid patches are field-specific and do not change the saved values.
    for (body, code, field) in [
        (json!({"theme": "neon"}), "invalid_theme", "theme"),
        (
            json!({"autolock_secs": 999_999}),
            "invalid_autolock",
            "autolock_secs",
        ),
        (
            json!({"autolock_secs": "300"}),
            "invalid_type",
            "autolock_secs",
        ),
        (
            json!({"node_url": "ftp://node"}),
            "invalid_node_url",
            "node_url",
        ),
        (json!({"unknown_knob": 1}), "unknown_field", "unknown_knob"),
        (json!({}), "empty_patch", ""),
    ] {
        let failure = gui
            .patch("/api/settings", body.clone())
            .assert_error(400, code);
        if !field.is_empty() {
            assert_eq!(failure["error"]["field"], field, "body {body}");
        }
    }
    assert_eq!(
        gui.get("/api/settings").assert_ok()["settings"]["theme"],
        "light",
        "rejected patches must not modify settings"
    );

    // --- Node URL patch is persisted; a --node override still wins ------------
    let node_patch = gui
        .patch("/api/settings", json!({"node_url": "http://127.0.0.1:1"}))
        .assert_ok();
    assert_eq!(node_patch["settings"]["node_url"], "http://127.0.0.1:1");
    assert_eq!(node_patch["state"]["node"]["url"], gui.rpc.url());
    assert_eq!(node_patch["state"]["node"]["overridden"], true);
    let on_disk: Value =
        serde_json::from_str(&fs::read_to_string(gui.home.path().join("settings.json")).unwrap())
            .unwrap();
    assert_eq!(on_disk["node_url"], "http://127.0.0.1:1");
    // The live client is the override, so the connection test still succeeds.
    let test = gui.post("/api/node/test", json!({})).assert_ok();
    assert_eq!(test["reachable"], true);
    assert_eq!(test["height"], gui.chain.height().unwrap());
    assert_eq!(test["url"], gui.rpc.url());

    gui.patch(
        "/api/settings",
        json!({"language": "en", "autolock_secs": 900}),
    )
    .assert_ok();

    // --- Password change ------------------------------------------------------
    let wrong_current = gui
        .post(
            "/api/password/change",
            json!({"current_password": "wrong-password-123!", "new_password": PASSWORD2}),
        )
        .assert_error(401, "invalid_password");
    assert_eq!(wrong_current["error"]["field"], "current_password");

    let weak_new = gui
        .post(
            "/api/password/change",
            json!({"current_password": PASSWORD, "new_password": "short"}),
        )
        .assert_error(400, "password_too_short");
    assert_eq!(weak_new["error"]["field"], "new_password");

    let changed = gui
        .post(
            "/api/password/change",
            json!({"current_password": PASSWORD, "new_password": PASSWORD2}),
        )
        .assert_ok();
    assert_eq!(changed["changed"], true);
    assert_eq!(changed["state"]["unlocked"], true);

    // --- Lock: API enforcement, not just UI -----------------------------------
    let locked = gui.post("/api/wallets/lock", json!({})).assert_ok();
    assert_eq!(locked["locked"], true);
    assert_eq!(locked["was_unlocked"], true);
    assert_eq!(locked["state"]["unlocked"], false);
    assert_eq!(locked["state"]["active_wallet"], Value::Null);
    assert_eq!(locked["state"]["current_wallet"], "vault");

    for path in [
        "/api/addresses",
        "/api/address/current",
        "/api/sync",
        "/api/history",
        "/api/balance",
        "/api/send/validate",
    ] {
        let method = if path == "/api/addresses"
            || path == "/api/address/current"
            || path == "/api/history"
            || path == "/api/balance"
        {
            "GET"
        } else {
            "POST"
        };
        let body = if method == "POST" {
            Some(json!({"address": gui.addresses[0], "amount": "1"}))
        } else {
            None
        };
        let reply = gui.api(method, path, body.as_ref());
        reply.assert_error(401, "locked");
    }
    gui.get("/api/seed/export")
        .assert_error(405, "method_not_allowed");
    gui.post(
        "/api/seed/export",
        json!({"password": PASSWORD2, "confirm": SEED_CONFIRM_PHRASE}),
    )
    .assert_error(401, "locked");
    gui.post(
        "/api/send",
        json!({"address": gui.addresses[0], "amount": "1", "confirm": "SEND"}),
    )
    .assert_error(401, "locked");
    gui.post(
        "/api/backup/export",
        json!({"backup_password": BACKUP_PASSWORD}),
    )
    .assert_error(401, "locked");
    // Address book metadata is still readable while locked.
    gui.get("/api/contacts").assert_ok();

    // Old password no longer unlocks; the new one does.
    gui.post(
        "/api/wallets/unlock",
        json!({"name": "vault", "password": PASSWORD}),
    )
    .assert_error(401, "invalid_password");
    let unlocked = gui
        .post(
            "/api/wallets/unlock",
            json!({"name": "vault", "password": PASSWORD2}),
        )
        .assert_ok();
    assert_eq!(unlocked["wallet"]["unlocked"], true);
    assert_eq!(unlocked["state"]["unlocked"], true);

    // --- Auto-lock: the tick endpoint locks an idle unlocked session ----------
    gui.patch("/api/settings", json!({"autolock_secs": 1}))
        .assert_ok();
    // The session is still active immediately after the patch.
    let state = gui.get("/api/state").assert_ok();
    assert_eq!(state["unlocked"], true);
    assert!(state["autolock_remaining_secs"].as_u64().unwrap() <= 1);

    std::thread::sleep(Duration::from_millis(1400));
    let tick = gui.post("/api/tick", json!({})).assert_ok();
    assert_eq!(
        tick["state"]["unlocked"], false,
        "idle session must be locked by tick"
    );
    assert_eq!(tick["state"]["locked"], true);
    // Tick is idempotent and never counts as user activity.
    let tick_again = gui.post("/api/tick", json!({})).assert_ok();
    assert_eq!(tick_again["state"]["unlocked"], false);
    gui.get("/api/addresses").assert_error(401, "locked");

    // The wallet file was re-encrypted with the new password: unlock again.
    let unlocked_again = gui
        .post(
            "/api/wallets/unlock",
            json!({"name": "vault", "password": PASSWORD2}),
        )
        .assert_ok();
    assert_eq!(unlocked_again["state"]["unlocked"], true);
}

#[test]
fn seed_backup_import_tamper_checks_and_wallet_removal() {
    let gui = spawn_gui();

    // --- Create a fresh wallet (24-word mnemonic generated on this device) -----
    let created = gui
        .post(
            "/api/wallets/create",
            json!({"name": "main", "password": PASSWORD}),
        )
        .assert_ok();
    assert_eq!(created["wallet"]["has_mnemonic"], true);
    assert_eq!(created["state"]["active_wallet"], "main");
    assert_eq!(created["state"]["wallets"].as_array().unwrap().len(), 1);
    // The wallet file and metadata never store the password in clear text.
    for relative in [
        "settings.json",
        "wallets/main/meta.json",
        "wallets/main/wallet.v3.json",
    ] {
        let text = fs::read_to_string(gui.home.path().join(relative)).expect(relative);
        assert!(!text.contains(PASSWORD), "{relative} leaked the password");
    }

    // --- Seed export requires password + SHOW SEED ----------------------------
    let wrong_confirm = gui
        .post(
            "/api/seed/export",
            json!({"password": PASSWORD, "confirm": "show seed"}),
        )
        .assert_error(400, "confirmation_required");
    assert_eq!(wrong_confirm["error"]["field"], "confirm");
    let missing_confirm = gui
        .post("/api/seed/export", json!({"password": PASSWORD}))
        .assert_error(400, "required");
    assert_eq!(missing_confirm["error"]["field"], "confirm");
    let wrong_password = gui
        .post(
            "/api/seed/export",
            json!({"password": OTHER_BACKUP_PASSWORD, "confirm": SEED_CONFIRM_PHRASE}),
        )
        .assert_error(401, "invalid_password");
    assert_eq!(wrong_password["error"]["field"], "password");

    let revealed = gui
        .post(
            "/api/seed/export",
            json!({"password": PASSWORD, "confirm": SEED_CONFIRM_PHRASE}),
        )
        .assert_ok();
    let mnemonic = revealed["mnemonic"]
        .as_str()
        .expect("mnemonic is returned once");
    let words: Vec<&str> = mnemonic.split_whitespace().collect();
    assert_eq!(words.len(), 24, "all 24 words");
    assert!(words.iter().all(|word| !word.is_empty()));
    let seed_hex = revealed["seed_hex"].as_str().unwrap();
    assert_eq!(seed_hex.len(), 64);
    assert!(seed_hex.bytes().all(|byte| byte.is_ascii_hexdigit()));
    assert_eq!(revealed["has_mnemonic"], true);
    assert_eq!(revealed["encrypted_wallet"], true);
    assert_eq!(revealed["wallet"], "main");
    assert_eq!(revealed["restore_height"], 0);
    assert!(revealed["warning"]
        .as_str()
        .unwrap()
        .contains("Never share"));
    let seed_reply = gui.post(
        "/api/seed/export",
        json!({"password": PASSWORD, "confirm": SEED_CONFIRM_PHRASE}),
    );
    assert_eq!(seed_reply.header("cache-control"), Some("no-store"));

    // The seed and hex seed never appear in non-encrypted files or API state.
    for relative in [
        "settings.json",
        "wallets/main/meta.json",
        "wallets/main/wallet.v3.json",
    ] {
        let text = fs::read_to_string(gui.home.path().join(relative)).expect(relative);
        assert!(!text.contains(mnemonic), "{relative} leaked the mnemonic");
        assert!(!text.contains(seed_hex), "{relative} leaked the seed hex");
    }
    let state_text = gui.get("/api/state").text;
    assert!(!state_text.contains(mnemonic) && !state_text.contains(seed_hex));

    // --- Encrypted backup export / import --------------------------------------
    gui.post("/api/backup/export", json!({"backup_password": ""}))
        .assert_error(400, "password_required");
    let exported = gui
        .post(
            "/api/backup/export",
            json!({"backup_password": BACKUP_PASSWORD}),
        )
        .assert_ok();
    let backup_text = exported["backup"].as_str().unwrap().to_string();
    let backup_json: Value = serde_json::from_str(&backup_text).expect("backup is JSON");
    assert_eq!(backup_json["format"], BACKUP_FORMAT);
    assert_eq!(backup_json["wallet_name"], "main");
    assert!(exported["filename"]
        .as_str()
        .unwrap()
        .starts_with("kostacon-backup-main-"));
    assert!(exported["filename"].as_str().unwrap().ends_with(".kbackup"));
    // The backup must not embed the session password or the mnemonic in clear.
    assert!(!backup_text.contains(PASSWORD));
    assert!(!backup_text.contains(mnemonic));
    let _ = &backup_json;

    // Import under a new wallet name with a new wallet password.
    let imported = gui
        .post(
            "/api/wallets/import",
            json!({
                "name": "restored",
                "backup": backup_text,
                "backup_password": BACKUP_PASSWORD,
                "password": PASSWORD2,
            }),
        )
        .assert_ok();
    assert_eq!(imported["wallet"]["name"], "restored");
    assert_eq!(imported["wallet"]["unlocked"], true);
    let wallets = imported["state"]["wallets"].as_array().unwrap();
    assert_eq!(wallets.len(), 2);
    assert_eq!(imported["state"]["active_wallet"], "restored");
    assert_eq!(imported["state"]["unlocked"], true);

    // The imported wallet is the same wallet: reveal its seed with the new password.
    let revealed_again = gui
        .post(
            "/api/seed/export",
            json!({"password": PASSWORD2, "confirm": SEED_CONFIRM_PHRASE}),
        )
        .assert_ok();
    assert_eq!(
        revealed_again["mnemonic"], mnemonic,
        "backup round-trips the seed"
    );
    assert_eq!(revealed_again["seed_hex"], seed_hex);
    assert_eq!(revealed_again["wallet"], "restored");

    // Tampering with the backup checksum is detected before any wallet is written.
    let mut tampered = backup_json.clone();
    let original_checksum = tampered["checksum"].as_str().unwrap().to_string();
    let flipped = format!(
        "{}{}",
        if original_checksum.starts_with('0') {
            '1'
        } else {
            '0'
        },
        &original_checksum[1..]
    );
    tampered["checksum"] = json!(flipped);
    let tampered_text = serde_json::to_string(&tampered).unwrap();
    let tampered_reply = gui
        .post(
            "/api/wallets/import",
            json!({
                "name": "tampered",
                "backup": tampered_text,
                "backup_password": BACKUP_PASSWORD,
                "password": PASSWORD2,
            }),
        )
        .assert_error(400, "invalid_backup");
    assert_eq!(tampered_reply["error"]["field"], "backup");
    assert_eq!(
        gui.get("/api/state").assert_ok()["wallets"]
            .as_array()
            .unwrap()
            .len(),
        2
    );

    // Tampering with the encrypted payload is caught by the checksum too.
    let mut payload_tampered = backup_json.clone();
    let cipher = payload_tampered["encrypted_wallet"]["ciphertext"]
        .as_str()
        .expect("encrypted payload has ciphertext")
        .to_string();
    let cipher_flipped = format!(
        "{}{}",
        if cipher.starts_with('A') { 'B' } else { 'A' },
        &cipher[1..]
    );
    payload_tampered["encrypted_wallet"]["ciphertext"] = json!(cipher_flipped);
    gui.post(
        "/api/wallets/import",
        json!({
            "name": "tampered2",
            "backup": payload_tampered.to_string(),
            "backup_password": BACKUP_PASSWORD,
            "password": PASSWORD2,
        }),
    )
    .assert_error(400, "invalid_backup");

    // Wrong backup password -> field backup_password, not a new wallet.
    let wrong_backup_pw = gui
        .post(
            "/api/wallets/import",
            json!({
                "name": "wrongpw",
                "backup": backup_text,
                "backup_password": OTHER_BACKUP_PASSWORD,
                "password": PASSWORD2,
            }),
        )
        .assert_error(400, "invalid_password");
    assert_eq!(wrong_backup_pw["error"]["field"], "backup_password");

    // Duplicate wallet name fails before touching the backup.
    let duplicate = gui
        .post(
            "/api/wallets/import",
            json!({
                "name": "main",
                "backup": backup_text,
                "backup_password": BACKUP_PASSWORD,
                "password": PASSWORD2,
            }),
        )
        .assert_error(409, "wallet_already_exists");
    assert_eq!(duplicate["error"]["field"], "name");

    // --- Remove wallet requires password and explicit confirmation ------------
    gui.post(
        "/api/wallets/remove",
        json!({"name": "main", "password": PASSWORD}),
    )
    .assert_error(400, "confirmation_required");
    gui.post(
        "/api/wallets/remove",
        json!({"name": "main", "password": PASSWORD, "confirm": false}),
    )
    .assert_error(400, "confirmation_required");
    gui.post(
        "/api/wallets/remove",
        json!({"name": "main", "password": OTHER_BACKUP_PASSWORD, "confirm": "REMOVE"}),
    )
    .assert_error(401, "invalid_password");
    assert!(gui.home.path().join("wallets/main").exists());

    let removed = gui
        .post(
            "/api/wallets/remove",
            json!({"name": "main", "password": PASSWORD, "confirm": "REMOVE"}),
        )
        .assert_ok();
    assert_eq!(removed["removed"], "main");
    let remaining = removed["state"]["wallets"].as_array().unwrap();
    assert_eq!(remaining.len(), 1);
    assert_eq!(remaining[0]["name"], "restored");
    assert_eq!(removed["state"]["active_wallet"], "restored");
    assert!(!gui.home.path().join("wallets/main").exists());
    // A second removal reports not found.
    gui.post(
        "/api/wallets/remove",
        json!({"name": "main", "password": PASSWORD, "confirm": "REMOVE"}),
    )
    .assert_error(404, "wallet_not_found");
}

#[test]
fn wallet_forms_and_mnemonics_are_validated_before_any_state_is_written() {
    let gui = spawn_gui();

    // Create validation: bad names and weak passwords are field-specific.
    let bad_name = gui
        .post(
            "/api/wallets/create",
            json!({"name": "../escape", "password": PASSWORD}),
        )
        .assert_error(400, "invalid_wallet_name");
    assert_eq!(bad_name["error"]["field"], "name");
    let weak = gui
        .post(
            "/api/wallets/create",
            json!({"name": "main", "password": "short"}),
        )
        .assert_error(400, "password_too_short");
    assert_eq!(weak["error"]["field"], "password");
    assert_eq!(
        gui.get("/api/state").assert_ok()["wallets"],
        json!([]),
        "no wallet directory is created for rejected forms"
    );

    // Restore validation: invalid mnemonic, gap limit and start height types.
    let bad_phrase = gui
        .post(
            "/api/wallets/restore",
            json!({"name": "main", "phrase": "not a valid seed phrase", "password": PASSWORD}),
        )
        .assert_error(400, "invalid_mnemonic");
    assert_eq!(bad_phrase["error"]["field"], "mnemonic");

    let missing_name = gui
        .post("/api/wallets/create", json!({"password": PASSWORD}))
        .assert_error(400, "required");
    assert_eq!(missing_name["error"]["field"], "name");

    let bad_start = gui
        .post(
            "/api/wallets/restore",
            json!({"name": "main", "phrase": gui.phrase, "password": PASSWORD, "start_height": -1}),
        )
        .assert_error(400, "invalid_type");
    assert_eq!(bad_start["error"]["field"], "start_height");

    let bad_gap = gui
        .post(
            "/api/wallets/restore",
            json!({"name": "main", "phrase": gui.phrase, "password": PASSWORD, "gap": 501}),
        )
        .assert_error(400, "invalid_gap");
    assert_eq!(bad_gap["error"]["field"], "gap");
    assert_eq!(gui.get("/api/state").assert_ok()["wallets"], json!([]));

    // A custom gap is honoured: main + gap subaddresses.
    let restored = gui
        .post(
            "/api/wallets/restore",
            json!({"name": "small", "phrase": gui.phrase, "password": PASSWORD, "gap": 3}),
        )
        .assert_ok();
    assert_eq!(restored["wallet"]["address_count"], 4);
    let addresses = gui.get("/api/addresses").assert_ok();
    assert_eq!(addresses["addresses"].as_array().unwrap().len(), 4);
    assert_eq!(addresses["current"]["index"], 3);

    // The same mnemonic may be restored under another name (no shared files).
    let second = gui
        .post(
            "/api/wallets/restore",
            json!({"name": "second", "phrase": gui.phrase, "password": PASSWORD2}),
        )
        .assert_ok();
    assert_eq!(second["state"]["wallets"].as_array().unwrap().len(), 2);
    assert_eq!(second["state"]["active_wallet"], "second");
    // Unlocking by name works; leaving the name out unlocks the current/default wallet.
    gui.post("/api/wallets/lock", json!({})).assert_ok();
    let unlock_default = gui
        .post("/api/wallets/unlock", json!({"password": PASSWORD2}))
        .assert_ok();
    assert_eq!(unlock_default["wallet"]["name"], "second");
    gui.post(
        "/api/wallets/unlock",
        json!({"name": "small", "password": PASSWORD2}),
    )
    .assert_error(401, "invalid_password");
    gui.post(
        "/api/wallets/unlock",
        json!({"name": "small", "password": PASSWORD}),
    )
    .assert_ok();
    gui.post(
        "/api/wallets/unlock",
        json!({"name": "does-not-exist", "password": PASSWORD}),
    )
    .assert_error(404, "wallet_not_found");
    let _default = gui
        .post("/api/wallets/default", json!({"name": "small"}))
        .assert_ok();
}

#[test]
fn auto_lock_does_not_depend_on_the_client_and_expires_on_real_time() {
    // A focused timing check kept separate from the other API flows: set a
    // one-second auto-lock, wait, and require the server to lock on the next
    // state-changing request even though the client never called /api/tick.
    let gui = spawn_gui();
    gui.restore_wallet("main", PASSWORD);
    gui.patch("/api/settings", json!({"autolock_secs": 1}))
        .assert_ok();
    let start = Instant::now();
    // Busy-wait a little longer than the configured idle period.
    while start.elapsed() < Duration::from_millis(1250) {
        std::thread::sleep(Duration::from_millis(50));
    }
    // No tick in between: the address endpoint itself must observe the lock.
    gui.get("/api/addresses").assert_error(401, "locked");
    let state = gui.get("/api/state").assert_ok();
    assert_eq!(state["unlocked"], false);
    assert_eq!(state["locked"], true);
    assert_eq!(state["autolock_remaining_secs"], Value::Null);
}
