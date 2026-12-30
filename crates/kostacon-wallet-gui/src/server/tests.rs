//! Unit tests for the HTTP server, request gate, API helpers and embedded SPA
//! assets. Integration tests that exercise the real binary/stack live in
//! `tests/gui_integration.rs`.

use super::*;
use crate::http::{read_request, HttpError, CONTENT_SECURITY_POLICY, MAX_BODY_BYTES};
use serde_json::json;
use std::collections::BTreeSet;
use std::io::Cursor;
use std::path::Path;

const TEST_TOKEN: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

/// Build a `Shared` around a temporary data directory and a non-contacted RPC
/// endpoint (no unit test here performs network I/O).
fn test_shared(home: &Path, port: u16) -> Arc<Shared> {
    let manager = WalletManager::open(home).expect("open temp wallet manager");
    let chain = build_rpc_chain("http://127.0.0.1:1", None, false).expect("rpc client");
    Arc::new(Shared {
        manager: Mutex::new(manager),
        chain: Mutex::new(chain),
        rpc_token: None,
        token: TEST_TOKEN.to_string(),
        port,
        catalogs: Mutex::new(HashMap::new()),
    })
}

/// Serialize a request and run it through the real HTTP parser so tests also
/// exercise header parsing (and so duplicate headers stay duplicates).
fn build_request(method: &str, target: &str, headers: &[(&str, &str)], body: &[u8]) -> Request {
    let mut raw = format!("{method} {target} HTTP/1.1\r\n");
    for (name, value) in headers {
        raw.push_str(name);
        raw.push_str(": ");
        raw.push_str(value);
        raw.push_str("\r\n");
    }
    if !body.is_empty() {
        raw.push_str("Content-Length: ");
        raw.push_str(&body.len().to_string());
        raw.push_str("\r\nContent-Type: application/json\r\n");
    }
    raw.push_str("\r\n");
    let mut bytes = raw.into_bytes();
    bytes.extend_from_slice(body);
    let mut cursor = Cursor::new(bytes);
    read_request(&mut cursor, MAX_BODY_BYTES)
        .expect("request must parse")
        .expect("request must be present")
}

fn host_value(port: u16) -> String {
    format!("127.0.0.1:{port}")
}

fn authed_request(shared: &Shared, method: &str, target: &str, body: &[u8]) -> Request {
    let host = host_value(shared.port);
    build_request(
        method,
        target,
        &[
            ("Host", host.as_str()),
            ("X-Kostacon-Token", shared.token.as_str()),
        ],
        body,
    )
}

fn route_json(shared: &Arc<Shared>, request: &Request) -> (u16, Value, Response) {
    let response = route(shared, request);
    let value: Value = serde_json::from_slice(&response.body).expect("response must be JSON");
    (response.status, value, response)
}

fn api_call(
    shared: &Arc<Shared>,
    method: &str,
    target: &str,
    body: Option<Value>,
) -> (u16, Value, Response) {
    let bytes = match body {
        Some(value) => serde_json::to_vec(&value).expect("body serializes"),
        None => Vec::new(),
    };
    let request = authed_request(shared, method, target, &bytes);
    route_json(shared, &request)
}

fn error_code(value: &Value) -> &str {
    value["error"]["code"].as_str().unwrap_or("")
}

fn query(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
    pairs
        .iter()
        .map(|(key, value)| (key.to_string(), value.to_string()))
        .collect()
}

#[test]
fn state_endpoint_requires_token_and_loopback_host() {
    let dir = tempfile::tempdir().unwrap();
    let port = 43210;
    let shared = test_shared(dir.path(), port);
    let host = host_value(port);

    // Valid request: structured success plus the mandated security headers.
    let request = authed_request(&shared, "GET", "/api/state", b"");
    let (status, value, response) = route_json(&shared, &request);
    assert_eq!(status, 200);
    assert_eq!(value["ok"], true);
    assert_eq!(value["data"]["unlocked"], false);
    assert_eq!(value["data"]["wallets"], json!([]));
    assert_eq!(value["data"]["active_wallet"], Value::Null);
    assert_eq!(value["data"]["settings"]["theme"], "dark");
    assert_eq!(value["data"]["settings"]["language"], "en");
    assert_eq!(value["data"]["settings"]["autolock_secs"], 300);
    assert_eq!(value["data"]["node"]["overridden"], false);
    assert_eq!(
        response.header_value("Content-Security-Policy").as_deref(),
        Some(CONTENT_SECURITY_POLICY)
    );
    assert_eq!(
        response.header_value("Cache-Control").as_deref(),
        Some("no-store")
    );
    assert_eq!(
        response.header_value("X-Content-Type-Options").as_deref(),
        Some("nosniff")
    );
    assert_eq!(
        response.header_value("Referrer-Policy").as_deref(),
        Some("no-referrer")
    );
    assert!(response
        .effective_headers()
        .iter()
        .all(|(name, _)| !name.to_ascii_lowercase().starts_with("access-control-")));

    // Missing / wrong / duplicated token headers are all 401, without a body.
    let missing = build_request("GET", "/api/state", &[("Host", host.as_str())], b"");
    let (status, value, _) = route_json(&shared, &missing);
    assert_eq!(status, 401);
    assert_eq!(error_code(&value), "unauthorized");
    assert_eq!(value["ok"], false);

    let wrong = build_request(
        "GET",
        "/api/state",
        &[
            ("Host", host.as_str()),
            ("X-Kostacon-Token", &"0".repeat(64)),
        ],
        b"",
    );
    assert_eq!(route_json(&shared, &wrong).0, 401);

    let duplicate = build_request(
        "GET",
        "/api/state",
        &[
            ("Host", host.as_str()),
            ("X-Kostacon-Token", TEST_TOKEN),
            ("X-Kostacon-Token", TEST_TOKEN),
        ],
        b"",
    );
    assert_eq!(route_json(&shared, &duplicate).0, 401);

    // A token in the query string is not accepted; it must be a header.
    let query_token = build_request(
        "GET",
        &format!("/api/state?token={TEST_TOKEN}"),
        &[("Host", host.as_str())],
        b"",
    );
    assert_eq!(route_json(&shared, &query_token).0, 401);

    // DNS-rebinding style Host headers are rejected even with a valid token.
    for bad_host in [
        format!("evil.example:{port}"),
        format!("127.0.0.1.evil.example:{port}"),
        "127.0.0.1".to_string(),
        format!("127.0.0.1:{}", port + 1),
        "localhost".to_string(),
        format!("[::1]:{port}"),
    ] {
        let request = build_request(
            "GET",
            "/api/state",
            &[
                ("Host", bad_host.as_str()),
                ("X-Kostacon-Token", TEST_TOKEN),
            ],
            b"",
        );
        let (status, value, _) = route_json(&shared, &request);
        assert_eq!(status, 403, "host {bad_host:?} must be rejected");
        assert_eq!(error_code(&value), "forbidden_host");
    }

    // No Host header at all is also a 403.
    let no_host = build_request(
        "GET",
        "/api/state",
        &[("X-Kostacon-Token", TEST_TOKEN)],
        b"",
    );
    assert_eq!(route_json(&shared, &no_host).0, 403);

    // localhost with the right port is accepted.
    let localhost = format!("localhost:{port}");
    let request = build_request(
        "GET",
        "/api/state",
        &[
            ("Host", localhost.as_str()),
            ("X-Kostacon-Token", TEST_TOKEN),
        ],
        b"",
    );
    assert_eq!(route_json(&shared, &request).0, 200);
}

#[test]
fn state_changing_posts_validate_origin_but_gets_do_not() {
    let dir = tempfile::tempdir().unwrap();
    let port = 43211;
    let shared = test_shared(dir.path(), port);
    let host = host_value(port);
    let origin_ok_ip = format!("http://127.0.0.1:{port}");
    let origin_ok_localhost = format!("http://localhost:{port}");

    let post_with_origin = |origin: Option<&str>| {
        let mut headers = vec![("Host", host.as_str()), ("X-Kostacon-Token", TEST_TOKEN)];
        if let Some(origin) = origin {
            headers.push(("Origin", origin));
        }
        route_json(
            &shared,
            &build_request("POST", "/api/wallets/lock", &headers, b"{}"),
        )
    };

    // Absent Origin is allowed (non-browser API client / test harness).
    let (status, value, _) = post_with_origin(None);
    assert_eq!(status, 200);
    assert_eq!(value["data"]["locked"], true);
    assert_eq!(value["data"]["state"]["unlocked"], false);

    assert_eq!(post_with_origin(Some(&origin_ok_ip)).0, 200);
    assert_eq!(post_with_origin(Some(&origin_ok_localhost)).0, 200);

    for bad_origin in [
        "http://evil.example:43211".to_string(),
        "null".to_string(),
        format!("https://127.0.0.1:{port}"),
        format!("http://127.0.0.1:{}", port + 1),
        format!("http://127.0.0.1:{port}.evil.example"),
        String::new(),
    ] {
        let (status, value, _) = post_with_origin(Some(&bad_origin));
        assert_eq!(status, 403, "origin {bad_origin:?} must be rejected");
        assert_eq!(error_code(&value), "forbidden_origin");
    }

    // Two Origin headers are never legitimate.
    let duplicate = route_json(
        &shared,
        &build_request(
            "POST",
            "/api/wallets/lock",
            &[
                ("Host", host.as_str()),
                ("X-Kostacon-Token", TEST_TOKEN),
                ("Origin", &origin_ok_ip),
                ("Origin", &origin_ok_localhost),
            ],
            b"{}",
        ),
    );
    assert_eq!(duplicate.0, 403);
    assert_eq!(error_code(&duplicate.1), "forbidden_origin");

    // Reads are not Origin-gated (they are token-gated instead).
    let read_with_evil_origin = route_json(
        &shared,
        &build_request(
            "GET",
            "/api/state",
            &[
                ("Host", host.as_str()),
                ("X-Kostacon-Token", TEST_TOKEN),
                ("Origin", "http://evil.example"),
            ],
            b"",
        ),
    );
    assert_eq!(read_with_evil_origin.0, 200);
}

#[test]
fn static_routes_serve_only_fixed_embedded_assets() {
    let dir = tempfile::tempdir().unwrap();
    let port = 43212;
    let shared = test_shared(dir.path(), port);
    let host = host_value(port);

    let get = |path: &str| {
        route(
            &shared,
            &build_request("GET", path, &[("Host", host.as_str())], b""),
        )
    };

    let html = get("/");
    assert_eq!(html.status, 200);
    assert_eq!(
        html.header_value("Content-Type").as_deref(),
        Some(http::MIME_HTML)
    );
    let html_text = String::from_utf8(html.body.clone()).unwrap();
    assert!(html_text.contains(&format!("name=\"kostacon-token\" content=\"{TEST_TOKEN}\"")));
    assert!(!html_text.contains(TOKEN_PLACEHOLDER));
    assert!(html_text.contains("/app.css") && html_text.contains("/app.js"));

    let index = get("/index.html");
    assert_eq!(index.status, 200);
    assert_eq!(
        index.header_value("Content-Type").as_deref(),
        Some(http::MIME_HTML)
    );

    let css = get("/app.css");
    assert_eq!(css.status, 200);
    assert_eq!(
        css.header_value("Content-Type").as_deref(),
        Some(http::MIME_CSS)
    );
    assert!(css.body.windows(9).any(|window| window == b"--accent:"));

    let js = get("/app.js");
    assert_eq!(js.status, 200);
    assert_eq!(
        js.header_value("Content-Type").as_deref(),
        Some(http::MIME_JS)
    );
    assert!(!js.body.is_empty());

    let icon = get("/favicon.svg");
    assert_eq!(icon.status, 200);
    assert_eq!(
        icon.header_value("Content-Type").as_deref(),
        Some(http::MIME_SVG)
    );
    assert!(icon.body.starts_with(b"<svg"));

    // Path traversal / unknown paths never reach a file: only fixed routes exist.
    for path in [
        "/../Cargo.toml",
        "/assets/../index.html",
        "/app.js/extra",
        "/app.js%2f..%2fCargo.toml",
        "//app.js",
        "/assets/app.css",
    ] {
        let response = get(path);
        assert_eq!(response.status, 404, "{path} must not resolve");
        let value: Value = serde_json::from_slice(&response.body).unwrap();
        assert_eq!(error_code(&value), "not_found");
    }

    // Static assets are not auth-gated but are Host-gated.
    let bad_host = route_json(
        &shared,
        &build_request("GET", "/", &[("Host", "evil.example")], b""),
    );
    assert_eq!(bad_host.0, 403);

    // Static routes only allow GET.
    let post = route_json(
        &shared,
        &build_request(
            "POST",
            "/",
            &[("Host", host.as_str()), ("X-Kostacon-Token", TEST_TOKEN)],
            b"{}",
        ),
    );
    assert_eq!(post.0, 405);
    assert_eq!(post.2.header_value("Allow").as_deref(), Some("GET"));
    assert_eq!(error_code(&post.1), "method_not_allowed");
}

#[test]
fn unknown_api_paths_and_wrong_methods_are_structured_errors() {
    let dir = tempfile::tempdir().unwrap();
    let shared = test_shared(dir.path(), 43213);

    let (status, value, _) = api_call(&shared, "GET", "/api/does-not-exist", None);
    assert_eq!(status, 404);
    assert_eq!(error_code(&value), "not_found");

    // `/api` itself is treated as an API path and therefore needs a token.
    let no_token = route_json(
        &shared,
        &build_request("GET", "/api", &[("Host", "127.0.0.1:43213")], b""),
    );
    assert_eq!(no_token.0, 401);

    let (status, value, response) = api_call(&shared, "POST", "/api/state", Some(json!({})));
    assert_eq!(status, 405);
    assert_eq!(error_code(&value), "method_not_allowed");
    assert_eq!(response.header_value("Allow").as_deref(), Some("GET"));

    let (status, value, response) = api_call(&shared, "OPTIONS", "/api/state", None);
    assert_eq!(status, 405);
    assert_eq!(error_code(&value), "method_not_allowed");
    assert_eq!(response.header_value("Allow").as_deref(), Some("GET"));

    let (status, _, response) = api_call(&shared, "PUT", "/api/settings", Some(json!({})));
    assert_eq!(status, 405);
    assert_eq!(
        response.header_value("Allow").as_deref(),
        Some("GET, PATCH, POST")
    );
}

#[test]
fn json_bodies_are_type_checked_and_size_limited() {
    let dir = tempfile::tempdir().unwrap();
    let shared = test_shared(dir.path(), 43214);
    let host = host_value(43214);
    let base = [("Host", host.as_str()), ("X-Kostacon-Token", TEST_TOKEN)];

    // Wrong media type (non-empty body) => 415.
    let mut headers = base.to_vec();
    headers.push(("Content-Type", "text/plain"));
    let bytes = b"{\"password\":\"x\"}";
    let mut raw = "POST /api/password/strength HTTP/1.1\r\n".to_string();
    for (name, value) in &headers {
        raw.push_str(name);
        raw.push_str(": ");
        raw.push_str(value);
        raw.push_str("\r\n");
    }
    raw.push_str(&format!("Content-Length: {}\r\n\r\n", bytes.len()));
    let mut raw_bytes = raw.into_bytes();
    raw_bytes.extend_from_slice(bytes);
    let mut cursor = Cursor::new(raw_bytes);
    let request = read_request(&mut cursor, MAX_BODY_BYTES).unwrap().unwrap();
    let (status, value, _) = route_json(&shared, &request);
    assert_eq!(status, 415);
    assert_eq!(error_code(&value), "unsupported_media_type");

    // Malformed JSON => 400 invalid_json.
    let mut headers = base.to_vec();
    headers.push(("Content-Type", "application/json"));
    let bad = b"{not json";
    let mut cursor = Cursor::new({
        let mut raw = "POST /api/password/strength HTTP/1.1\r\n".to_string();
        for (name, value) in &headers {
            raw.push_str(name);
            raw.push_str(": ");
            raw.push_str(value);
            raw.push_str("\r\n");
        }
        raw.push_str(&format!("Content-Length: {}\r\n\r\n", bad.len()));
        let mut bytes = raw.into_bytes();
        bytes.extend_from_slice(bad);
        bytes
    });
    let request = read_request(&mut cursor, MAX_BODY_BYTES).unwrap().unwrap();
    let (status, value, _) = route_json(&shared, &request);
    assert_eq!(status, 400);
    assert_eq!(error_code(&value), "invalid_json");

    // A JSON array is not an object.
    let (status, value, _) = api_call(
        &shared,
        "POST",
        "/api/password/strength",
        Some(json!(["x"])),
    );
    assert_eq!(status, 400);
    assert_eq!(error_code(&value), "invalid_json");

    // Empty body is treated as `{}` (the lock endpoint needs no fields).
    let (status, value, _) = api_call(&shared, "POST", "/api/wallets/lock", None);
    assert_eq!(status, 200);
    assert_eq!(value["data"]["locked"], true);
    assert_eq!(value["data"]["was_unlocked"], false);

    // Over-limit body: declared Content-Length > 2 MiB is rejected before reading.
    let raw = format!(
        "POST /api/password/strength HTTP/1.1\r\nHost: {host}\r\nX-Kostacon-Token: {TEST_TOKEN}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n",
        MAX_BODY_BYTES + 1
    );
    let mut cursor = Cursor::new(raw.into_bytes());
    let error = read_request(&mut cursor, MAX_BODY_BYTES).unwrap_err();
    match error {
        ReadError::Http(err) => assert_eq!(err, HttpError::PayloadTooLarge),
        other => panic!("expected payload error, got {other:?}"),
    }
}

#[test]
fn settings_patch_parser_is_strict_and_field_specific() {
    let patch = parse_settings_patch(&json!({
        "node_url": " http://127.0.0.1:18081 ",
        "theme": "light",
        "language": "ru",
        "autolock_secs": 0,
        "color": false
    }))
    .expect("valid patch");
    assert_eq!(patch.node_url.as_deref(), Some("http://127.0.0.1:18081"));
    assert_eq!(patch.theme, Some(Theme::Light));
    assert_eq!(patch.language, Some(Language::Ru));
    assert_eq!(patch.autolock_secs, Some(0));
    assert_eq!(patch.color, Some(false));

    let cases: [(Value, &str, &str); 12] = [
        (json!({}), "empty_patch", ""),
        (json!({"unknown": true}), "unknown_field", "unknown"),
        (json!({"theme": "neon"}), "invalid_theme", "theme"),
        (json!({"theme": 3}), "invalid_theme", "theme"),
        (json!({"language": "de"}), "invalid_language", "language"),
        (
            json!({"autolock_secs": 86401}),
            "invalid_autolock",
            "autolock_secs",
        ),
        (
            json!({"autolock_secs": -1}),
            "invalid_type",
            "autolock_secs",
        ),
        (
            json!({"autolock_secs": "300"}),
            "invalid_type",
            "autolock_secs",
        ),
        (json!({"color": "yes"}), "invalid_type", "color"),
        (
            json!({"node_url": "ftp://node"}),
            "invalid_node_url",
            "node_url",
        ),
        (
            json!({"node_url": "http://user:pw@127.0.0.1:18081"}),
            "invalid_node_url",
            "node_url",
        ),
        (
            json!({"node_url": "http://127.0.0.1:18081", "theme": "dark", "extra": 1}),
            "unknown_field",
            "extra",
        ),
    ];
    for (body, code, field) in cases {
        let err = parse_settings_patch(&body).expect_err("patch must be rejected");
        assert_eq!(err.code, code, "body {body}");
        assert_eq!(err.status, 400);
        if field.is_empty() {
            assert!(err.field.is_none());
        } else {
            assert_eq!(err.field.as_deref(), Some(field), "body {body}");
        }
    }
}

#[test]
fn settings_patch_endpoint_persists_and_serves_catalogs() {
    let dir = tempfile::tempdir().unwrap();
    let shared = test_shared(dir.path(), 43215);

    let (status, value, _) = api_call(
        &shared,
        "PATCH",
        "/api/settings",
        Some(json!({"theme": "light", "language": "ru", "autolock_secs": 900, "color": false})),
    );
    assert_eq!(status, 200);
    assert_eq!(value["data"]["settings"]["theme"], "light");
    assert_eq!(value["data"]["settings"]["language"], "ru");
    assert_eq!(value["data"]["settings"]["autolock_secs"], 900);
    assert_eq!(value["data"]["settings"]["color"], false);
    assert_eq!(value["data"]["state"]["settings"]["theme"], "light");

    // Persisted on disk in the core settings file.
    let on_disk = std::fs::read_to_string(dir.path().join("settings.json")).unwrap();
    let parsed: Value = serde_json::from_str(&on_disk).unwrap();
    assert_eq!(parsed["theme"], "light");
    assert_eq!(parsed["language"], "ru");
    assert_eq!(parsed["autolock_secs"], 900);

    let (status, value, _) = api_call(&shared, "GET", "/api/settings", None);
    assert_eq!(status, 200);
    assert_eq!(value["data"]["settings"]["language"], "ru");

    let (status, value, _) = api_call(
        &shared,
        "POST",
        "/api/settings",
        Some(json!({"theme": "dark"})),
    );
    assert_eq!(status, 200);
    assert_eq!(value["data"]["settings"]["theme"], "dark");

    let (status, value, _) = api_call(
        &shared,
        "PATCH",
        "/api/settings",
        Some(json!({"autolock_secs": 999999})),
    );
    assert_eq!(status, 400);
    assert_eq!(error_code(&value), "invalid_autolock");
    assert_eq!(value["error"]["field"], "autolock_secs");

    // i18n: both catalogs are served from the core FTL files and cached.
    let (status, value, response) = api_call(&shared, "GET", "/api/i18n?language=ru", None);
    assert_eq!(status, 200);
    assert_eq!(value["data"]["language"], "ru");
    assert_eq!(value["data"]["messages"]["nav.dashboard"], "Обзор");
    assert_eq!(
        response.header_value("Cache-Control").as_deref(),
        Some("no-store")
    );
    let ru_count = value["data"]["messages"].as_object().unwrap().len();
    assert!(ru_count >= 250, "expected the full catalog, got {ru_count}");

    // Second call is a cache hit with the same payload.
    let (_, again, _) = api_call(&shared, "GET", "/api/i18n?language=ru", None);
    assert_eq!(again, value);

    let (_, english, _) = api_call(&shared, "GET", "/api/i18n?language=en", None);
    assert_eq!(english["data"]["language"], "en");
    assert_eq!(english["data"]["messages"]["nav.dashboard"], "Dashboard");

    // Missing language falls back to the saved setting (currently ru).
    let (_, defaulted, _) = api_call(&shared, "GET", "/api/i18n", None);
    assert_eq!(defaulted["data"]["language"], "ru");

    let (status, value, _) = api_call(&shared, "GET", "/api/i18n?language=de", None);
    assert_eq!(status, 400);
    assert_eq!(error_code(&value), "invalid_language");
    assert_eq!(value["error"]["field"], "language");
}

#[test]
fn password_strength_reports_policy_errors_without_side_effects() {
    let dir = tempfile::tempdir().unwrap();
    let shared = test_shared(dir.path(), 43216);

    let (status, value, _) = api_call(
        &shared,
        "POST",
        "/api/password/strength",
        Some(json!({"password": "short"})),
    );
    assert_eq!(status, 200);
    assert_eq!(value["data"]["score"], 0);
    assert_eq!(value["data"]["label"], "weak");
    assert_eq!(value["data"]["valid"], false);
    assert_eq!(value["data"]["error"]["code"], "password_too_short");
    assert_eq!(value["data"]["error"]["field"], "password");

    let (status, value, _) = api_call(
        &shared,
        "POST",
        "/api/password/strength",
        Some(json!({"password": "Correct-Horse-Battery-Staple-42!"})),
    );
    assert_eq!(status, 200);
    assert_eq!(value["data"]["score"], 4);
    assert_eq!(value["data"]["label"], "strong");
    assert_eq!(value["data"]["valid"], true);
    assert_eq!(value["data"]["error"], Value::Null);

    // A missing field is a structured 400.
    let (status, value, _) = api_call(&shared, "POST", "/api/password/strength", Some(json!({})));
    assert_eq!(status, 400);
    assert_eq!(error_code(&value), "required");
    assert_eq!(value["error"]["field"], "password");
}

#[test]
fn qr_endpoint_validates_payment_inputs_with_core() {
    let valid_address = kostacon_wallet::Wallet::from_seed([7u8; 32])
        .address_at(0)
        .encode();

    // address + amount + label + message
    let payload = build_qr_payload(&query(&[
        ("address", valid_address.as_str()),
        ("amount", "1.25"),
        ("label", "Привет & Co"),
        ("message", "invoice #42"),
    ]))
    .expect("valid QR request");
    let size = payload["size"].as_u64().unwrap() as usize;
    assert!(size >= 21);
    assert_eq!(payload["modules"].as_array().unwrap().len(), size);
    for row in payload["modules"].as_array().unwrap() {
        assert_eq!(row.as_array().unwrap().len(), size);
        assert!(row
            .as_array()
            .unwrap()
            .iter()
            .all(|cell| cell == &json!(0) || cell == &json!(1)));
    }
    let version = payload["version"].as_u64().unwrap();
    assert!((1..=40).contains(&version));
    assert_eq!(size, 17 + 4 * version as usize);
    let uri = payload["uri"].as_str().unwrap();
    assert!(uri.starts_with(&format!("kostacon:{valid_address}?")));
    assert!(uri.contains("amount=1.25"));
    assert!(uri.contains("token=kst"));
    assert_eq!(payload["payment"]["address"], valid_address);
    assert_eq!(payload["payment"]["amount_kst"], "1.25");
    assert_eq!(payload["payment"]["token"], "kst");
    assert_eq!(payload["payment"]["label"], "Привет & Co");
    // The matrix is exactly what wallet-core's encoder produces for the URI.
    let expected = QrCode::encode(uri).unwrap();
    assert_eq!(payload["size"], expected.size());
    assert_eq!(payload["version"], expected.version());

    // `uri=` parses the same request back through PaymentUri.
    let uri_payload = build_qr_payload(&query(&[("uri", uri)])).expect("valid URI");
    assert_eq!(uri_payload["size"], payload["size"]);
    assert_eq!(uri_payload["modules"], payload["modules"]);
    assert_eq!(uri_payload["payment"]["label"], "Привет & Co");

    // Address only is fine (amount optional).
    let bare = build_qr_payload(&query(&[("address", valid_address.as_str())])).unwrap();
    assert!(!bare["uri"].as_str().unwrap().contains("amount="));

    // ---- invalid inputs, each with a field-specific error ----
    type QrCase = (Vec<(String, String)>, u16, &'static str, &'static str);
    let cases: Vec<QrCase> = vec![
        (query(&[]), 400, "address_required", "address"),
        (
            query(&[("address", "kst1notanaddress")]),
            400,
            "invalid_address",
            "address",
        ),
        (
            query(&[("address", "kst1notanaddress"), ("amount", "1")]),
            400,
            "invalid_address",
            "address",
        ),
        (
            query(&[("uri", "bitcoin:bc1qxyz")]),
            400,
            "invalid_uri",
            "uri",
        ),
        (query(&[("uri", "")]), 400, "invalid_uri", "uri"),
        (
            query(&[("address", valid_address.as_str()), ("uri", "kostacon:x")]),
            400,
            "invalid_query",
            "uri",
        ),
        (
            query(&[("address", valid_address.as_str()), ("amount", "0")]),
            400,
            "invalid_amount",
            "amount",
        ),
        (
            query(&[("address", valid_address.as_str()), ("amount", "-1")]),
            400,
            "invalid_amount",
            "amount",
        ),
        (
            query(&[("address", valid_address.as_str()), ("amount", "1e3")]),
            400,
            "invalid_amount",
            "amount",
        ),
        (
            query(&[
                ("address", valid_address.as_str()),
                ("amount", "1.123456789"),
            ]),
            400,
            "invalid_amount",
            "amount",
        ),
        (
            query(&[("address", valid_address.as_str()), ("fee", "1")]),
            400,
            "invalid_query",
            "fee",
        ),
        (
            query(&[
                ("address", valid_address.as_str()),
                ("address", valid_address.as_str()),
            ]),
            400,
            "invalid_query",
            "address",
        ),
        (
            query(&[
                ("address", valid_address.as_str()),
                ("label", "control\u{0007}char"),
            ]),
            400,
            "invalid_label",
            "label",
        ),
        (
            query(&[
                ("address", valid_address.as_str()),
                ("message", "control\u{0007}char"),
            ]),
            400,
            "invalid_message",
            "message",
        ),
    ];
    for (params, status, code, field) in cases {
        let err = build_qr_payload(&params).expect_err("query must be rejected");
        assert_eq!(err.status, status, "params {params:?}");
        assert_eq!(err.code, code, "params {params:?}");
        assert_eq!(err.field.as_deref(), Some(field), "params {params:?}");
    }

    // Length limits are enforced on label and message as well.
    let long_label = "я".repeat(MAX_LABEL_CHARS + 1);
    let err = build_qr_payload(&query(&[
        ("address", valid_address.as_str()),
        ("label", long_label.as_str()),
    ]))
    .unwrap_err();
    assert_eq!(err.code, "invalid_label");
    let long_message = "m".repeat(MAX_MESSAGE_CHARS + 1);
    let err = build_qr_payload(&query(&[
        ("address", valid_address.as_str()),
        ("message", long_message.as_str()),
    ]))
    .unwrap_err();
    assert_eq!(err.code, "invalid_message");
}

#[test]
fn error_mapping_is_structured_and_does_not_leak_secrets() {
    let cases: Vec<(WalletError, u16, &str, Option<&str>)> = vec![
        (WalletError::Locked, 401, "locked", None),
        (WalletError::NoActiveWallet, 409, "no_active_wallet", None),
        (WalletError::InvalidPassword, 401, "invalid_password", None),
        (
            WalletError::WalletNotFound("main".into()),
            404,
            "wallet_not_found",
            None,
        ),
        (
            WalletError::WalletAlreadyExists("main".into()),
            409,
            "wallet_already_exists",
            Some("name"),
        ),
        (
            WalletError::ConfirmationRequired("type SEND".into()),
            400,
            "confirmation_required",
            None,
        ),
        (
            WalletError::InvalidInput("bad".into()),
            400,
            "invalid_input",
            None,
        ),
        (
            WalletError::Backup("bad".into()),
            400,
            "invalid_backup",
            None,
        ),
        (
            WalletError::Chain("offline".into()),
            502,
            "chain_error",
            None,
        ),
        (
            WalletError::Core("build failed".into()),
            400,
            "wallet_error",
            None,
        ),
        (WalletError::Io("disk".into()), 500, "io", None),
        (WalletError::Serde("json".into()), 500, "serde_error", None),
        (
            WalletError::Contact("boom".into()),
            400,
            "contact_error",
            None,
        ),
    ];
    for (error, status, code, field) in cases {
        let mapped = wallet_api_error(error);
        assert_eq!(mapped.status, status, "{code}");
        assert_eq!(mapped.code, code);
        assert_eq!(mapped.field.as_deref(), field, "{code}");
        let body: Value = serde_json::from_slice(&mapped.into_response().body).unwrap();
        assert_eq!(body["ok"], false);
        assert_eq!(body["error"]["code"], code);
        assert!(body["error"]["message"]
            .as_str()
            .is_some_and(|m| !m.is_empty()));
    }
    // Field association for send-path errors.
    let mapped = send_wallet_error(WalletError::InvalidInput(
        "insufficient spendable balance: need 1 KST".into(),
    ));
    assert_eq!(
        (mapped.status, mapped.code.as_str(), mapped.field.as_deref()),
        (400, "insufficient_funds", Some("amount"))
    );
    let mapped = send_wallet_error(WalletError::ConfirmationRequired("type SEND".into()));
    assert_eq!(
        (mapped.code.as_str(), mapped.field.as_deref()),
        ("confirmation_required", Some("confirm"))
    );

    // Address book errors get mapped to the offending field.
    let mapped = contact_api_error(WalletError::Contact(
        "a contact with this address already exists".into(),
    ));
    assert_eq!(
        (mapped.status, mapped.code.as_str(), mapped.field.as_deref()),
        (409, "contact_exists", Some("address"))
    );
    let mapped = contact_api_error(WalletError::Contact("contact 9 not found".into()));
    assert_eq!(
        (mapped.status, mapped.code.as_str(), mapped.field.as_deref()),
        (404, "contact_not_found", Some("id"))
    );
    let mapped = contact_api_error(WalletError::Contact("invalid contacts JSON: x".into()));
    assert_eq!(
        (mapped.status, mapped.code.as_str(), mapped.field.as_deref()),
        (400, "invalid_contacts", Some("json"))
    );

    let mapped = import_backup_error(WalletError::InvalidPassword);
    assert_eq!(
        (mapped.status, mapped.code.as_str(), mapped.field.as_deref()),
        (400, "invalid_password", Some("backup_password"))
    );
    let mapped = import_backup_error(WalletError::Backup("checksum mismatch".into()));
    assert_eq!(
        (mapped.status, mapped.code.as_str(), mapped.field.as_deref()),
        (400, "invalid_backup", Some("backup"))
    );
}

#[test]
fn humanized_errors_include_next_steps() {
    // Wrong password, bad address and insufficient funds all carry a hint in
    // the JSON error object so the SPA can show what to do next.
    let password = wallet_api_error(WalletError::InvalidPassword);
    let body: Value = serde_json::from_slice(&password.into_response().body).unwrap();
    assert_eq!(body["error"]["code"], "invalid_password");
    assert!(body["error"]["hint"]
        .as_str()
        .is_some_and(|hint| hint.contains("seed phrase")));

    let address = ApiError::from_field(
        400,
        FieldError {
            field: Field::Address,
            code: "invalid_address".into(),
            message: "invalid address: bad checksum".into(),
        },
    );
    let body: Value = serde_json::from_slice(&address.into_response().body).unwrap();
    assert_eq!(body["error"]["field"], "address");
    assert!(body["error"]["hint"]
        .as_str()
        .is_some_and(|hint| hint.contains("kst1")));

    let funds = send_wallet_error(WalletError::InvalidInput(
        "insufficient spendable balance: need 5 KST".into(),
    ));
    let body: Value = serde_json::from_slice(&funds.into_response().body).unwrap();
    assert_eq!(body["error"]["code"], "insufficient_funds");
    assert!(body["error"]["hint"]
        .as_str()
        .is_some_and(|hint| hint.contains("kostacon-devnet faucet")));

    let node = devnet_api_error(kostacon_devnet::DevnetError::new(
        "connection refused (os error 111)",
    ));
    let body: Value = serde_json::from_slice(&node.into_response().body).unwrap();
    assert_eq!(body["error"]["code"], "devnet_error");
    assert!(body["error"]["hint"]
        .as_str()
        .is_some_and(|hint| hint.contains("kostacon-devnet up")));
}

#[test]
fn devnet_status_only_accepts_get() {
    let dir = tempfile::tempdir().unwrap();
    let shared = test_shared(dir.path(), 43218);
    let (status, value, response) = api_call(&shared, "POST", "/api/devnet/status", None);
    assert_eq!(status, 405);
    assert_eq!(error_code(&value), "method_not_allowed");
    assert_eq!(response.header_value("Allow").as_deref(), Some("GET"));
}

#[test]
fn node_test_reports_an_unreachable_node_without_panicking() {
    let dir = tempfile::tempdir().unwrap();
    let shared = test_shared(dir.path(), 43217);
    // The test `Shared` points at 127.0.0.1:1, where nothing listens.
    let (status, value, _) = api_call(&shared, "POST", "/api/node/test", Some(json!({})));
    assert_eq!(status, 200);
    assert_eq!(value["data"]["reachable"], false);
    assert_eq!(value["data"]["url"], "http://127.0.0.1:1");
    assert!(value["data"]["error"]
        .as_str()
        .is_some_and(|m| !m.is_empty()));
}

#[test]
fn frontend_assets_are_self_contained_and_fully_translated() {
    let html = render_index_html("deadbeefcafe");
    assert!(html.contains("content=\"deadbeefcafe\""));
    assert!(!html.contains(TOKEN_PLACEHOLDER));
    for (name, asset) in [
        ("index.html", &html),
        ("app.css", &APP_CSS.to_string()),
        ("app.js", &APP_JS.to_string()),
    ] {
        assert!(
            !asset.contains("http://"),
            "{name} must not reference external resources"
        );
        assert!(
            !asset.contains("https://"),
            "{name} must not reference external resources"
        );
    }
    // The SVG favicon is served as its own asset; its XML namespace is not a
    // network reference and the HTML shell never embeds it inline.
    assert!(FAVICON_SVG.starts_with("<svg"));
    assert!(html.contains("/app.css") && html.contains("/app.js") && html.contains("/favicon.svg"));

    // No external font/CDN/import hints in CSS either.
    assert!(!APP_CSS.contains("@import"));
    assert!(!APP_CSS.contains("url("));

    // Every literal translation key used by the shell and the script exists in
    // both embedded catalogs.
    let en = load_catalog(Language::En).expect("en catalog");
    let ru = load_catalog(Language::Ru).expect("ru catalog");
    assert_eq!(en.len(), ru.len());
    let mut keys: BTreeSet<String> = BTreeSet::new();
    keys.extend(extract_data_i18n_keys(&html));
    keys.extend(extract_script_keys(APP_JS));
    assert!(
        keys.len() > 100,
        "expected the SPA to use many catalog keys, found {}",
        keys.len()
    );
    for key in &keys {
        assert!(en.contains_key(key), "English catalog misses key {key}");
        assert!(ru.contains_key(key), "Russian catalog misses key {key}");
        assert!(
            !ru[key].trim().is_empty(),
            "Russian translation for {key} is empty"
        );
        assert_ne!(&ru[key], key, "Russian catalog did not translate {key}");
    }

    // Secrets are not persisted: no localStorage at all, and sessionStorage is
    // only used for the non-secret pending-seed-backup wallet name flag.
    assert!(!APP_JS.contains("localStorage"));
    assert!(APP_JS.contains("sessionStorage"));
    assert!(APP_JS.contains("kostacon.pendingSeedBackup"));
    // The seed/password fields never become URL fragments or query parameters.
    assert!(!APP_JS.contains("location.search"));
    assert!(!APP_JS.contains("document.cookie"));
}

fn extract_data_i18n_keys(html: &str) -> Vec<String> {
    extract_quoted_values(html, "data-i18n=\"")
}

fn extract_quoted_values(source: &str, opener: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut rest = source;
    while let Some(start) = rest.find(opener) {
        let after = &rest[start + opener.len()..];
        if let Some(end) = after.find('"') {
            out.push(after[..end].to_string());
            rest = &after[end + 1..];
        } else {
            break;
        }
    }
    out
}

/// Pull literal `t('key')` / `e('key')` calls out of the script. Dynamic calls
/// (variables, ternaries) are skipped; those keys are checked through the
/// catalogs they select from.
fn extract_script_keys(script: &str) -> Vec<String> {
    let bytes = script.as_bytes();
    let mut keys = BTreeSet::new();
    for opener in ["t('", "e('"] {
        let mut start = 0usize;
        while let Some(found) = script[start..].find(opener) {
            let absolute = start + found;
            let boundary_ok = absolute == 0 || {
                let previous = bytes[absolute - 1];
                !(previous.is_ascii_alphanumeric()
                    || previous == b'_'
                    || previous == b'.'
                    || previous == b'$')
            };
            if boundary_ok {
                let after = &script[absolute + opener.len()..];
                if let Some(end) = after.find('\'') {
                    let key = &after[..end];
                    if !key.is_empty()
                        && key.chars().all(|ch| {
                            ch.is_ascii_lowercase() || ch.is_ascii_digit() || ch == '.' || ch == '_'
                        })
                    {
                        keys.insert(key.to_string());
                    }
                    start = absolute + opener.len() + end + 1;
                    continue;
                }
            }
            start = absolute + opener.len();
        }
    }
    keys.into_iter().collect()
}
