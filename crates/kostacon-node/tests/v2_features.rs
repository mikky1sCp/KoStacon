#![cfg(feature = "pow")]
//! KoStacon v0.3.0 feature acceptance tests (real TCP P2P, HTTP JSON-RPC,
//! SQLite storage, embedded wallet):
//!
//! * RPC API v3: bearer auth, `X-KoStacon-API-Version` / body `api_version`
//!   negotiation (v2 is rejected with an explicit message), unauthenticated
//!   `/health`, `/ready`, authenticated Prometheus `/metrics`,
//!   diagnostics/network/wallet methods, `setringsize` (ring of 10 on the
//!   wire), `encryptwallet` (Argon2id + AES-256-GCM);
//! * subaddress (`ksub1`) payment, recognition by the wallet and by
//!   `scanoutputs`, BIP39 seed-phrase restore into a fresh node, encrypted
//!   wallet restart with the right/wrong/missing password;
//! * Dandelion++ across a 5-node chain: stem forwarding up to `stem_hops`, then
//!   a fluff that reaches a node which never saw the origin;
//! * headers-first: valid header batches are PoW/difficulty/continuity checked
//!   before any body is requested; tampered headers produce no body request.
//!
//! v0.3.0 unlock rule: every output (coinbase and regular) unlocks 10 blocks
//! after its inclusion height, so tests mine 20 blocks to obtain 11 mature
//! coinbases at next height 21.

use kostacon_core::consensus::{ConsensusEngine, Sha256Pow};
use kostacon_core::types::BlockHeader;
use kostacon_crypto::keys::encode_secret;
use kostacon_net::network::{DandelionConfig, Network, NetworkConfig, NodeApi};
use kostacon_net::protocol::Message;
use kostacon_node::genesis::genesis_block;
use kostacon_node::rpc_backend::NodeRpcBackend;
use kostacon_node::service::NodeService;
use kostacon_rpc::{call_http_raw_with_token, call_http_with_token, RpcConfig, RpcServer};
use kostacon_storage::SqliteStorage;
use kostacon_wallet::Wallet;
use serde_json::{json, Value};
use std::io::{Read, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const KST: u64 = 100_000_000;

#[derive(Default)]
struct StartOpts<'a> {
    seed: Option<&'a str>,
    rpc_token: Option<&'a str>,
    wallet_password: Option<&'a str>,
    dandelion: Option<DandelionConfig>,
    max_outbound: Option<usize>,
}

struct TestNode {
    service: Arc<NodeService>,
    rpc: RpcServer,
    network: Option<Arc<Network>>,
    url: String,
    p2p_addr: String,
    token: Option<String>,
}

impl TestNode {
    fn start(data_dir: &Path, opts: StartOpts<'_>) -> Self {
        std::fs::create_dir_all(data_dir).unwrap();
        let storage = Arc::new(SqliteStorage::open(data_dir.join("chain.sqlite")).unwrap());
        let engine: Arc<dyn ConsensusEngine> = Arc::new(Sha256Pow);
        let service = NodeService::open_with_wallet_password(
            storage,
            engine,
            genesis_block(),
            data_dir.to_path_buf(),
            data_dir.join("wallet.json"),
            "127.0.0.1:0".to_string(),
            opts.wallet_password.map(str::to_string),
        )
        .expect("open node service");
        let backend = Arc::new(NodeRpcBackend::new(service.clone()));
        let rpc = RpcServer::start_with_config(
            "127.0.0.1:0",
            backend,
            RpcConfig {
                auth_token: opts.rpc_token.map(str::to_string),
                ..RpcConfig::default()
            },
        )
        .expect("start RPC");
        let url = rpc.url();
        let mut net_cfg = NetworkConfig {
            listen_addr: "127.0.0.1:0".to_string(),
            seed_peers: opts.seed.map(|s| vec![s.to_string()]).unwrap_or_default(),
            ..NetworkConfig::default()
        };
        if let Some(d) = opts.dandelion {
            net_cfg.dandelion = d;
        }
        if let Some(n) = opts.max_outbound {
            net_cfg.max_outbound = n;
        }
        let api: Arc<dyn NodeApi> = service.clone();
        let network = Network::start(net_cfg, api).expect("start P2P");
        let p2p_addr = network.local_addr().to_string();
        service.set_network(&network);
        service.set_listen_addr(&p2p_addr);
        Self {
            service,
            rpc,
            network: Some(network),
            url,
            p2p_addr,
            token: opts.rpc_token.map(str::to_string),
        }
    }

    fn call(&self, method: &str, params: Value) -> Result<Value, String> {
        call_http_with_token(&self.url, method, params, self.token.as_deref())
    }

    fn rpc(&self, method: &str, params: Value) -> Value {
        match self.call(method, params.clone()) {
            Ok(v) => v,
            Err(e) => panic!("RPC {method} failed: {e}"),
        }
    }

    fn shutdown(mut self) {
        if let Some(net) = self.network.take() {
            net.shutdown();
            drop(net);
        }
        drop(self.rpc);
        let deadline = Instant::now() + Duration::from_secs(5);
        while Arc::strong_count(&self.service) > 1 && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(50));
        }
        drop(self.service);
    }
}

fn wait_for<F: FnMut() -> bool>(mut predicate: F, timeout: Duration) -> bool {
    let deadline = Instant::now() + timeout;
    loop {
        if predicate() {
            return true;
        }
        if Instant::now() >= deadline {
            return false;
        }
        std::thread::sleep(Duration::from_millis(40));
    }
}

fn test_dir(tag: &str) -> PathBuf {
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir =
        std::env::temp_dir().join(format!("kostacon_v2_{tag}_{}_{stamp}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn addr_of(url: &str) -> &str {
    url.strip_prefix("http://")
        .unwrap_or(url)
        .trim_end_matches('/')
}

/// Minimal HTTP/1.1 client that lets a test control raw headers.
fn raw_http(addr: &str, method: &str, path: &str, headers: &str, body: &str) -> (String, String) {
    let req = format!(
        "{method} {path} HTTP/1.1\r\nHost: {addr}\r\nContent-Type: application/json\r\n{headers}Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    let mut stream = TcpStream::connect(addr).expect("connect HTTP");
    stream
        .set_read_timeout(Some(Duration::from_secs(30)))
        .unwrap();
    stream.write_all(req.as_bytes()).unwrap();
    stream.flush().unwrap();
    let mut buf = Vec::new();
    stream.read_to_end(&mut buf).unwrap();
    let text = String::from_utf8_lossy(&buf).into_owned();
    match text.split_once("\r\n\r\n") {
        Some((head, body)) => (
            head.lines().next().unwrap_or("").to_string(),
            body.to_string(),
        ),
        None => (text, String::new()),
    }
}

// ======================================================================
// 1. RPC API v2: auth, versioning, health, metrics, diagnostics, wallet
// ======================================================================
#[test]
fn rpc_v2_auth_versioning_diagnostics_metrics_and_ring_size() {
    let dir = test_dir("rpc");
    let node = TestNode::start(
        &dir,
        StartOpts {
            rpc_token: Some("s3cret"),
            ..Default::default()
        },
    );
    let url = node.url.clone();
    let addr = addr_of(&url).to_string();

    // --- Bearer auth protects POST / ---
    let no_token = call_http_raw_with_token(&url, "getinfo", json!([]), None).unwrap();
    assert_eq!(no_token["error"]["code"], -32001, "{no_token}");
    let wrong_token = call_http_raw_with_token(&url, "getinfo", json!([]), Some("nope")).unwrap();
    assert_eq!(wrong_token["error"]["code"], -32001, "{wrong_token}");
    assert!(call_http_with_token(&url, "getinfo", json!([]), None).is_err());

    // --- API version negotiation: header and body ---
    let body = r#"{"jsonrpc":"2.0","id":1,"method":"getinfo","params":[]}"#;
    let auth = "Authorization: Bearer s3cret\r\n";
    let (status, resp) = raw_http(
        &addr,
        "POST",
        "/",
        &format!("{auth}X-KoStacon-API-Version: 1\r\n"),
        body,
    );
    assert!(status.contains(" 400 "), "{status} {resp}");
    assert!(resp.contains("unsupported API version '1'"), "{resp}");
    let (status, resp) = raw_http(
        &addr,
        "POST",
        "/",
        &format!("{auth}X-KoStacon-API-Version: 2\r\n"),
        body,
    );
    assert!(status.contains(" 400 "), "{status} {resp}");
    assert!(resp.contains("unsupported API version '2'"), "{resp}");
    let (status, resp) = raw_http(
        &addr,
        "POST",
        "/",
        &format!("{auth}X-KoStacon-API-Version: 3\r\n"),
        body,
    );
    assert!(status.contains(" 200 "), "{status} {resp}");
    let v: Value = serde_json::from_str(&resp).unwrap();
    assert_eq!(v["result"]["api_version"], 4, "{v}");
    let (status, resp) = raw_http(
        &addr,
        "POST",
        "/",
        auth,
        r#"{"jsonrpc":"2.0","id":1,"api_version":1,"method":"getinfo","params":[]}"#,
    );
    assert!(status.contains(" 200 "), "{status}");
    assert!(resp.contains("unsupported API version 1"), "{resp}");
    let (status, resp) = raw_http(
        &addr,
        "POST",
        "/",
        auth,
        r#"{"jsonrpc":"2.0","id":1,"api_version":2,"method":"getinfo","params":[]}"#,
    );
    assert!(status.contains(" 200 "), "{status}");
    assert!(resp.contains("unsupported API version 2"), "{resp}");
    let (status, resp) = raw_http(
        &addr,
        "POST",
        "/",
        auth,
        r#"{"jsonrpc":"2.0","id":1,"api_version":3,"method":"getinfo","params":[]}"#,
    );
    assert!(status.contains(" 200 "), "{status}");
    assert!(resp.contains("\"api_version\":4"), "{resp}");

    // --- /health is unauthenticated, /metrics requires the token ---
    let (status, body) = raw_http(&addr, "GET", "/health", "", "");
    assert!(status.contains(" 200 "), "{status} {body}");
    let health: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(health["status"], "ok");
    assert_eq!(health["healthy"], true);
    assert_eq!(health["api_version"], 4);
    assert_eq!(health["protocol_version"], "0.7.0");
    assert_eq!(health["engine"], "sha256-pow-v3-lwma");
    assert!(health.get("wallet_encrypted").is_some(), "{health}");
    assert!(health["finality_halt"].is_null());
    let (status, _) = raw_http(&addr, "GET", "/metrics", "", "");
    assert!(status.contains(" 401 "), "{status}");
    let (status, metrics) = raw_http(&addr, "GET", "/metrics", auth, "");
    assert!(status.contains(" 200 "), "{status} {metrics}");
    assert!(metrics.contains("kostacon_block_height 0"));
    assert!(metrics.contains("kostacon_build_info{"));
    assert!(metrics.contains("kostacon_finality_halted 0"));
    assert!(metrics.contains("kostacon_p2p_stem_received_total 0"));
    assert!(metrics.contains("kostacon_wallet_encrypted 0"));
    assert!(metrics.contains("kostacon_block_time_seconds 0.000"));
    assert!(metrics.contains("kostacon_last_block_time_seconds 0.000"));
    assert!(metrics.contains("kostacon_transactions_rejected_total 0"));
    // Metrics must never leak balances or addresses.
    assert!(!metrics.contains("kostacon_wallet_balance"));
    assert!(!metrics.contains("ksub1"));
    assert!(!metrics.contains("kst1"));

    // --- Authenticated JSON-RPC v2 methods ---
    let info = node.rpc("getinfo", json!([]));
    assert_eq!(info["api_version"], 4);
    assert_eq!(info["version"], env!("CARGO_PKG_VERSION"));
    assert_eq!(info["p2p_protocol_version"], 3);
    assert_eq!(info["privacy"]["ring_size"], 16);
    assert_eq!(info["privacy"]["min_ring_size"], 8);
    assert_eq!(info["mempool_size"], 0);

    let diag = node.rpc("getdiagnostics", json!([]));
    assert_eq!(diag["api_version"], 4);
    assert_eq!(diag["healthy"], true);
    assert_eq!(diag["chain"]["height"], 0);
    assert_eq!(diag["chain"]["known_blocks"], 1);
    assert_eq!(diag["chain"]["finality_depth"], 12);
    assert_eq!(diag["storage"]["schema_version"], "4");
    assert_eq!(diag["storage"]["expected_schema_version"], "4");
    assert_eq!(diag["storage"]["integrity"], "ok");
    assert_eq!(diag["wallet"]["encrypted_at_rest"], false);
    assert_eq!(diag["wallet"]["ring_size"], 16);
    assert!(diag["network"]["stats"].is_object());
    assert!(diag["network"]["node"].is_object());

    let net = node.rpc("getnetworkinfo", json!([]));
    assert_eq!(net["p2p_protocol_version"], 3);
    assert_eq!(net["dandelion"]["enabled"], true);
    assert_eq!(net["dandelion"]["stem_hops"], 4);
    assert_eq!(net["dandelion"]["epoch_secs"], 600);
    assert_eq!(net["dandelion"]["epoch_blocks"], 300);
    assert_eq!(net["dandelion"]["per_hop_fluff_probability_percent"], 10);
    assert_eq!(net["privacy"]["cover_traffic"]["default"], "off");
    assert_eq!(net["eclipse_protection"]["max_outbound"], 8);
    assert_eq!(net["eclipse_protection"]["max_inbound"], 64);
    assert_eq!(net["eclipse_protection"]["max_outbound_per_ip"], 4);

    let rpc_health = node.rpc("gethealth", json!([]));
    assert_eq!(rpc_health["status"], "ok");
    let rpc_metrics = node.rpc("getmetrics", json!([]));
    assert_eq!(rpc_metrics["format"], "prometheus_text");
    assert!(rpc_metrics["content"]
        .as_str()
        .unwrap()
        .contains("kostacon_blocks_total 1"));

    let help = node.rpc("help", json!([]));
    assert_eq!(help["api_version"], 4);
    for m in [
        "getdiagnostics",
        "getnetworkinfo",
        "gethealth",
        "getmetrics",
        "validateaddress",
        "encryptwallet",
        "setringsize",
    ] {
        assert!(
            help["diagnostics_and_wallet_v2"]
                .as_array()
                .unwrap()
                .contains(&json!(m)),
            "{m}"
        );
    }
    for m in [
        "exportwallet",
        "importwallet",
        "getseed",
        "getsubaddresses",
        "gethistory",
        "restorewallet",
        "resetfinalityhalt",
    ] {
        assert!(
            help["v3_additions"].as_array().unwrap().contains(&json!(m)),
            "{m}"
        );
    }

    // --- validateaddress: main, subaddress, invalid ---
    let main = node.rpc("getnewaddress", json!([]));
    let main = main.as_str().unwrap().to_string();
    let sub = node.rpc("getnewaddress", json!([]));
    let sub = sub.as_str().unwrap().to_string();
    assert!(main.starts_with("kst1"));
    assert!(sub.starts_with("ksub1"));
    let v_main = node.rpc("validateaddress", json!({"address": main}));
    assert_eq!(v_main["isvalid"], true);
    assert_eq!(v_main["is_subaddress"], false);
    assert_eq!(v_main["type"], "main");
    let v_sub = node.rpc("validateaddress", json!([sub]));
    assert_eq!(v_sub["isvalid"], true);
    assert_eq!(v_sub["is_subaddress"], true);
    assert_eq!(v_sub["type"], "subaddress");
    let v_bad = node.rpc("validateaddress", json!({"address": "kst1nothex"}));
    assert_eq!(v_bad["isvalid"], false);
    assert!(v_bad["error"].as_str().unwrap().len() > 3);

    // --- setringsize: bounds, configured ring size on the wire ---
    let e = node.call("setringsize", json!([7])).unwrap_err();
    assert!(e.contains("ring size 7 outside 8..=32"), "{e}");
    let e = node
        .call("setringsize", json!({"ring_size": 33}))
        .unwrap_err();
    assert!(e.contains("ring size 33 outside 8..=32"), "{e}");
    let ok = node.rpc("setringsize", json!({"ring_size": 10}));
    assert_eq!(ok["ring_size"], 10);
    assert_eq!(ok["min_ring_size"], 8);
    assert_eq!(ok["max_ring_size"], 32);
    assert_eq!(node.rpc("getwalletinfo", json!([]))["ring_size"], 10);

    // 20 blocks -> 11 unlocked coinbases at next height 21 (v0.3.0 maturity
    // 10), enough for ring 10 (1 real + 9 gamma-selected decoys).
    assert_eq!(
        node.rpc("generateblocks", json!([20]))
            .as_array()
            .unwrap()
            .len(),
        20
    );
    assert_eq!(
        node.rpc("getbalance", json!([]))["available"],
        11 * 50 * KST
    );
    let tx = node.rpc("createtransaction", json!({"to": sub, "amount": 3 * KST}));
    assert_eq!(tx["inputs"][0]["ring"].as_array().unwrap().len(), 10);
    assert_eq!(
        tx["inputs"][0]["signature"]["s"].as_array().unwrap().len(),
        10
    );

    // --- encryptwallet: refuses empty password, encrypts the wallet file ---
    let e = node.call("encryptwallet", json!("")).unwrap_err();
    assert!(e.contains("must not be empty"), "{e}");
    assert!(!node.service.wallet_is_encrypted());
    let enc = node.rpc("encryptwallet", json!("s3cret wallet pass"));
    assert_eq!(enc["encrypted"], true);
    assert_eq!(enc["cipher"], "aes-256-gcm");
    assert_eq!(enc["kdf"], "argon2id");
    assert_eq!(enc["file_version"], 3);
    assert_eq!(enc["argon2"]["m_cost_kib"], 65_536);
    assert_eq!(enc["argon2"]["t_cost"], 3);
    assert_eq!(enc["argon2"]["p_cost"], 4);
    assert!(
        enc.get("iterations").is_none(),
        "legacy PBKDF2 field must be gone: {enc}"
    );
    assert!(node.service.wallet_is_encrypted());
    assert_eq!(
        node.rpc("getwalletinfo", json!([]))["encrypted_at_rest"],
        true
    );
    let raw_file = std::fs::read_to_string(dir.join("wallet.json")).unwrap();
    assert!(!raw_file.contains("\"seed\""));
    assert!(!raw_file.contains("abandon"));
    assert!(Wallet::is_encrypted(dir.join("wallet.json")).unwrap());
    assert!(Wallet::load(dir.join("wallet.json")).is_err());
    assert!(Wallet::load_encrypted(dir.join("wallet.json"), "wrong").is_err());
    assert!(Wallet::load_encrypted(dir.join("wallet.json"), "s3cret wallet pass").is_ok());
    let diag = node.rpc("getdiagnostics", json!([]));
    assert_eq!(diag["wallet"]["encrypted_at_rest"], true);

    node.shutdown();
    let _ = std::fs::remove_dir_all(&dir);
}

// ======================================================================
// 2. Subaddress payment, BIP39 restore, encrypted wallet restart
// ======================================================================
#[test]
fn subaddress_payment_seed_restore_and_encrypted_wallet_restart() {
    let dir_a = test_dir("sub_a");
    let dir_b = test_dir("sub_b");
    let a = TestNode::start(&dir_a, StartOpts::default());

    let addr_main = a
        .rpc("getnewaddress", json!([]))
        .as_str()
        .unwrap()
        .to_string();
    assert!(addr_main.starts_with("kst1"));
    assert_eq!(
        a.rpc("generateblocks", json!([20]))
            .as_array()
            .unwrap()
            .len(),
        20
    );
    let addr_sub = a
        .rpc("getnewaddress", json!([]))
        .as_str()
        .unwrap()
        .to_string();
    assert!(
        addr_sub.starts_with("ksub1"),
        "index 1 must be a subaddress: {addr_sub}"
    );
    let v = a.rpc("validateaddress", json!({"address": addr_sub}));
    assert_eq!(v["isvalid"], true);
    assert_eq!(v["is_subaddress"], true);

    let bal_before = a.rpc("getbalance", json!([]));
    assert_eq!(bal_before["available"], 11 * 50 * KST);

    // Pay 5 KST to our own subaddress; mine it.
    let txid = a
        .rpc(
            "sendtransaction",
            json!({"to": addr_sub, "amount": 5 * KST}),
        )
        .as_str()
        .unwrap()
        .to_string();
    assert_eq!(txid.len(), 64);
    assert_eq!(
        a.rpc("generateblocks", json!([1]))
            .as_array()
            .unwrap()
            .len(),
        1
    );

    // Next height 22: 12 unlocked coinbases (h1..h12) minus 1 spent = 11 * 50
    // KST = 550 KST available. The 44.99 KST change and the 5 KST subaddress
    // output were created at height 21 and unlock at height 31 (v0.3.0 rule:
    // every output is locked for 10 blocks), so they are immature now.
    let bal_after = a.rpc("getbalance", json!([]));
    assert_eq!(bal_after["available"], 55_000_000_000u64, "{bal_after}");
    assert_eq!(bal_after["available_kst"], "550.00000000");
    assert_eq!(bal_after["spent"], 50 * KST);
    assert_eq!(
        bal_after["immature"], 49_999_000_000u64,
        "9 locked coinbases (450 KST) + 44.99 change + 5 subaddress: {bal_after}"
    );
    assert_eq!(bal_after["total"], 104_999_000_000u64, "{bal_after}");

    // Wallet-side recognition: the 5 KST output is owned at address_index 1.
    let owned = a.rpc("getwalletoutputs", json!([]));
    let sub_out = owned
        .as_array()
        .unwrap()
        .iter()
        .find(|o| o["amount"] == json!(5 * KST))
        .unwrap_or_else(|| panic!("subaddress output not recognized: {owned}"));
    assert_eq!(sub_out["address_index"], 1);
    assert_eq!(sub_out["spent"], false);
    assert_eq!(sub_out["txid"], txid);

    // ---- BIP39 seed phrase restore into a fresh node ----
    let phrase = Wallet::load(dir_a.join("wallet.json")).unwrap().mnemonic();
    assert_eq!(
        phrase.split_whitespace().count(),
        24,
        "expected 24-word BIP39 phrase"
    );
    let restored = Wallet::from_mnemonic(&phrase, "").unwrap();

    // Node B starts with a random wallet and is seeded to A's P2P address.
    let seed = a.p2p_addr.clone();
    let b = TestNode::start(
        &dir_b,
        StartOpts {
            seed: Some(&seed),
            ..Default::default()
        },
    );
    let fingerprint = b
        .service
        .wallet_restore_from_mnemonic(&phrase, "")
        .expect("restore wallet from mnemonic");
    assert_eq!(fingerprint.len(), 32);
    // Deterministic addresses come back in the same order: main then subaddress.
    assert_eq!(b.rpc("getnewaddress", json!([])), json!(addr_main));
    assert_eq!(b.rpc("getnewaddress", json!([])), json!(addr_sub));
    assert!(
        wait_for(
            || b.rpc("getblockcount", json!([])) == json!(21),
            Duration::from_secs(90)
        ),
        "node B did not sync 21 blocks: height={}",
        b.service.height()
    );
    // The restored wallet sees the same balance, including the subaddress output.
    let bal_b = b.rpc("getbalance", json!([]));
    assert_eq!(
        bal_b, bal_after,
        "restored wallet balance must match sender balance"
    );
    let owned_b = b.rpc("getwalletoutputs", json!([]));
    assert!(owned_b
        .as_array()
        .unwrap()
        .iter()
        .any(|o| o["amount"] == json!(5 * KST) && o["address_index"] == json!(1)));

    // scanoutputs for the subaddress: view-only and view+spend-subaddress.
    let (sub_view, _) = restored.secrets_at(1);
    let sub_spend = restored.spend_secret_at(1);
    let view_only = b.rpc(
        "scanoutputs",
        json!({"view_key": encode_secret(&sub_view), "address": addr_sub}),
    );
    // The wallet's default address is its latest allocated one, so block 21's
    // coinbase (50 KST) also pays the subaddress. The subaddress scan must
    // therefore see both the payment and the coinbase, and nothing else.
    let view_only = view_only.as_array().unwrap();
    assert_eq!(view_only.len(), 2, "{view_only:?}");
    let sub_payment = view_only
        .iter()
        .find(|o| o["txid"] == json!(txid))
        .unwrap_or_else(|| panic!("subaddress payment not found: {view_only:?}"));
    assert_eq!(sub_payment["amount"], 5 * KST);
    assert_eq!(sub_payment["height"], 21);
    assert_eq!(sub_payment["coinbase"], false);
    assert!(sub_payment["spent"].is_null());
    let sub_coinbase = view_only
        .iter()
        .find(|o| o["coinbase"] == json!(true))
        .unwrap();
    assert_eq!(sub_coinbase["amount"], 50 * KST);
    let full = b.rpc(
        "scanoutputs",
        json!({
            "view_key": encode_secret(&sub_view),
            "spend_key": encode_secret(&sub_spend),
            "address": addr_sub,
        }),
    );
    let full = full.as_array().unwrap();
    assert_eq!(full.len(), 2);
    let full_payment = full.iter().find(|o| o["txid"] == json!(txid)).unwrap();
    assert_eq!(full_payment["amount"], 5 * KST);
    assert_eq!(full_payment["spent"], false);
    assert!(full_payment["key_image"].is_string());
    let full_coinbase = full.iter().find(|o| o["coinbase"] == json!(true)).unwrap();
    assert_eq!(full_coinbase["amount"], 50 * KST);
    assert_eq!(full_coinbase["spent"], false);
    assert!(full_coinbase["key_image"].is_string());
    // The main address's view key does not match the subaddress.
    let (main_view, _) = restored.secrets_at(0);
    let err = b
        .call(
            "scanoutputs",
            json!({"view_key": encode_secret(&main_view), "address": addr_sub}),
        )
        .unwrap_err();
    assert!(err.contains("view key does not correspond"), "{err}");
    // A wrong passphrase yields a different wallet.
    let other = Wallet::from_mnemonic(&phrase, "other passphrase").unwrap();
    assert_ne!(other.address_at(0).encode(), addr_main);
    // Garbage mnemonics are rejected.
    assert!(Wallet::from_mnemonic("not a valid bip39 phrase at all", "").is_err());

    // ---- Encrypt A's wallet, then restart with/without the password ----
    let password = "correct horse battery staple";
    let enc = a.rpc("encryptwallet", json!(password));
    assert_eq!(enc["encrypted"], true);
    assert!(a.service.wallet_is_encrypted());
    let raw = std::fs::read_to_string(dir_a.join("wallet.json")).unwrap();
    assert!(
        !raw.contains(&phrase),
        "plaintext mnemonic must not remain in encrypted wallet file"
    );
    assert!(!raw.contains("\"seed\""));
    let chk = Wallet::load_encrypted(dir_a.join("wallet.json"), password).unwrap();
    assert_eq!(chk.mnemonic(), phrase);
    assert_eq!(chk.address_at(1).encode(), addr_sub);
    let bal_at_shutdown = a.rpc("getbalance", json!([]));
    a.shutdown();
    b.shutdown();

    // Re-open A's data directory directly to observe the password errors.
    let open_with = |pw: Option<&str>| {
        let storage = Arc::new(SqliteStorage::open(dir_a.join("chain.sqlite")).unwrap());
        let engine: Arc<dyn ConsensusEngine> = Arc::new(Sha256Pow);
        NodeService::open_with_wallet_password(
            storage,
            engine,
            genesis_block(),
            dir_a.clone(),
            dir_a.join("wallet.json"),
            "127.0.0.1:0".to_string(),
            pw.map(str::to_string),
        )
    };
    let err = match open_with(None) {
        Ok(_) => panic!("encrypted wallet must not open without a password"),
        Err(e) => e.to_string(),
    };
    assert!(
        err.contains("encrypted") && err.contains("KOSTACOND_WALLET_PASSWORD"),
        "{err}"
    );
    assert!(
        open_with(Some("wrong password")).is_err(),
        "wrong password must fail"
    );

    // Restart via the daemon-equivalent path with the password.
    let a2 = TestNode::start(
        &dir_a,
        StartOpts {
            wallet_password: Some(password),
            ..Default::default()
        },
    );
    let winfo = a2.rpc("getwalletinfo", json!([]));
    assert_eq!(winfo["encrypted_at_rest"], true);
    assert_eq!(winfo["address_count"], 2);
    assert_eq!(
        a2.rpc("getaddresses", json!([])),
        json!([
            {"index": 0, "address": addr_main},
            {"index": 1, "address": addr_sub},
        ])
    );
    assert_eq!(a2.rpc("getbalance", json!([])), bal_at_shutdown);
    assert_eq!(a2.rpc("getblockcount", json!([])), json!(21));
    assert_eq!(
        a2.rpc("getrawtransaction", json!([txid]))["block_height"],
        21
    );
    // The encrypted wallet still sees its subaddress output after restart.
    assert!(a2
        .rpc("getwalletoutputs", json!([]))
        .as_array()
        .unwrap()
        .iter()
        .any(|o| o["amount"] == json!(5 * KST)));
    a2.shutdown();

    let _ = std::fs::remove_dir_all(&dir_a);
    let _ = std::fs::remove_dir_all(&dir_b);
}

// ======================================================================
// 3. Dandelion++: stem chain to the hop limit, then fluff
// ======================================================================
#[test]
fn dandelion_stem_chain_then_fluff_hides_origin() {
    let dirs: Vec<PathBuf> = ["a", "b", "c", "d", "e"]
        .iter()
        .map(|n| test_dir(&format!("dandelion_{n}")))
        .collect();
    let dandelion = DandelionConfig {
        enabled: true,
        stem_hops: 2,
        fluff_probability_percent: 0,
        per_hop_fluff_probability_percent: 0,
        ..DandelionConfig::default()
    };

    // Start from the tail so every upstream node has an outbound connection
    // to the next hop: A -> B -> C -> D -> E. `max_outbound = 1` pins each
    // node's only outbound slot to its configured seed, so gossip-discovered
    // peers can never change the stem path chosen by Dandelion++.
    let tail = |dandelion: DandelionConfig| StartOpts {
        dandelion: Some(dandelion),
        max_outbound: Some(1),
        ..Default::default()
    };
    let e = TestNode::start(&dirs[4], tail(dandelion.clone()));
    let d = TestNode::start(
        &dirs[3],
        StartOpts {
            seed: Some(&e.p2p_addr),
            ..tail(dandelion.clone())
        },
    );
    let c = TestNode::start(
        &dirs[2],
        StartOpts {
            seed: Some(&d.p2p_addr),
            ..tail(dandelion.clone())
        },
    );
    let b = TestNode::start(
        &dirs[1],
        StartOpts {
            seed: Some(&c.p2p_addr),
            ..tail(dandelion.clone())
        },
    );
    let a = TestNode::start(
        &dirs[0],
        StartOpts {
            seed: Some(&b.p2p_addr),
            ..tail(dandelion)
        },
    );

    assert!(
        wait_for(
            || a.service.peer_count() == 1
                && b.service.peer_count() == 2
                && c.service.peer_count() == 2
                && d.service.peer_count() == 2
                && e.service.peer_count() == 1,
            Duration::from_secs(20)
        ),
        "line topology did not form: peers a={} b={} c={} d={} e={}",
        a.service.peer_count(),
        b.service.peer_count(),
        c.service.peer_count(),
        d.service.peer_count(),
        e.service.peer_count()
    );
    // Direction matters for Dandelion: every relay must have an outbound peer
    // further down the line.
    let outbound = |n: &TestNode| {
        n.service
            .network_stats()
            .map(|s| s.outbound_peers)
            .unwrap_or(0)
    };
    assert!(wait_for(
        || outbound(&a) == 1
            && outbound(&b) == 1
            && outbound(&c) == 1
            && outbound(&d) == 1
            && outbound(&e) == 0,
        Duration::from_secs(10)
    ));

    // Allocate A's default (coinbase) address.
    assert!(a
        .rpc("getnewaddress", json!([]))
        .as_str()
        .unwrap()
        .starts_with("kst1"));
    // v0.3.0: 20 blocks give 11 mature coinbases at next height 21 (maturity
    // 10), enough for ring 8 (1 real + 7 gamma-selected decoys).
    assert_eq!(
        a.rpc("generateblocks", json!([20]))
            .as_array()
            .unwrap()
            .len(),
        20
    );
    for (name, n) in [("b", &b), ("c", &c), ("d", &d), ("e", &e)] {
        assert!(
            wait_for(
                || n.rpc("getblockcount", json!([])) == json!(20),
                Duration::from_secs(90)
            ),
            "node {name} did not sync 20 blocks: height={}",
            n.service.height()
        );
    }

    // Origin A submits a private transaction to E's address. A has exactly one
    // outbound peer (B), so the stem must go A -> B; B forwards to C and C
    // forwards to D (stem_hops = 2); D reached the hop limit and fluffs to E.
    let addr_e = e
        .rpc("getnewaddress", json!([]))
        .as_str()
        .unwrap()
        .to_string();
    let txid = a
        .rpc("sendtransaction", json!({"to": addr_e, "amount": KST}))
        .as_str()
        .unwrap()
        .to_string();
    let txid = txid.to_string();

    for (name, n) in [("a", &a), ("b", &b), ("c", &c), ("d", &d), ("e", &e)] {
        assert!(
            wait_for(
                || n.rpc("getmempoolinfo", json!([]))["size"] == json!(1),
                Duration::from_secs(30)
            ),
            "node {name} does not have the transaction: {}",
            n.rpc("getmempoolinfo", json!([]))
        );
        assert_eq!(
            n.rpc("getrawmempool", json!([]))["txids"],
            json!([txid]),
            "node {name}"
        );
    }

    // Give late duplicate messages a moment to arrive before reading counters.
    std::thread::sleep(Duration::from_millis(300));
    let stats = |n: &TestNode| {
        (
            n.service.p2p_node_stats(),
            n.service.network_stats().unwrap(),
        )
    };

    // Origin: the transaction left A as exactly one StemTx to its single
    // outbound peer. (An origin never fluffs at relay time; a later FluffTx
    // relayed back to A by diffusion is a separate counter increment, so we
    // check stem_sent == 1 and that no stem was ever received by A.)
    let (na, net_a) = stats(&a);
    assert_eq!(net_a.stem_sent, 1, "origin sends exactly one stem: {na:?}");
    assert_eq!(na.stem_received, 0);
    assert_eq!(na.stem_forwarded, 0);

    // B and C each learn the transaction only as a stem and forward it along
    // their single outbound slot, increasing `hops` by one per hop.
    let (nb, _) = stats(&b);
    assert_eq!(nb.stem_received, 1, "B stem_received: {nb:?}");
    assert_eq!(nb.stem_forwarded, 1, "B stem_forwarded: {nb:?}");
    let (nc, _) = stats(&c);
    assert_eq!(nc.stem_received, 1, "C stem_received: {nc:?}");
    assert_eq!(nc.stem_forwarded, 1, "C stem_forwarded: {nc:?}");

    // D receives the stem with hops == stem_hops (2) and fluffs instead of
    // forwarding another stem.
    let (nd, net_d) = stats(&d);
    assert_eq!(nd.stem_received, 1, "D stem_received: {nd:?}");
    assert_eq!(nd.stem_forwarded, 0, "D reached stem_hops and must fluff");
    assert!(nd.fluff_relayed >= 1, "D fluff_relayed: {nd:?}");
    assert!(net_d.fluff_sent >= 1, "D fluff_sent: {net_d:?}");
    assert_eq!(
        net_d.stem_sent, 0,
        "D must not send another stem: {net_d:?}"
    );

    // E is three hops away from the origin and never saw a StemTx: it only
    // learns about the transaction through D's fluff diffusion.
    let (ne, _) = stats(&e);
    assert_eq!(ne.stem_received, 0, "E must not see any stem: {ne:?}");
    assert!(ne.fluff_received >= 1, "E fluff_received: {ne:?}");
    assert!(ne.fluff_relayed >= 1, "E fluff_relayed: {ne:?}");

    // Diagnostics expose the same counters.
    let netinfo = a.rpc("getnetworkinfo", json!([]));
    assert_eq!(netinfo["dandelion"]["stem_sent"], 1);
    assert_eq!(netinfo["dandelion"]["stem_received"], 0);
    assert!(
        e.rpc("getnetworkinfo", json!([]))["dandelion"]["fluff_received"]
            .as_u64()
            .unwrap()
            >= 1
    );

    for n in [e, d, c, b, a] {
        n.shutdown();
    }
    for d in &dirs {
        let _ = std::fs::remove_dir_all(d);
    }
}

// ======================================================================
// 4. Headers-first: validate headers (PoW/difficulty/links) before bodies
// ======================================================================
#[test]
fn headers_first_validates_before_requesting_bodies() {
    let dir_a = test_dir("headers_a");
    let dir_b = test_dir("headers_b");
    let a = TestNode::start(&dir_a, StartOpts::default());
    let addr = a
        .rpc("getnewaddress", json!([]))
        .as_str()
        .unwrap()
        .to_string();
    assert_eq!(
        a.rpc("generateblocks", json!([3]))
            .as_array()
            .unwrap()
            .len(),
        3
    );
    let _ = addr;
    let headers: Vec<BlockHeader> = a
        .service
        .active_blocks_snapshot()
        .iter()
        .map(|b| b.header.clone())
        .collect();
    assert_eq!(headers.len(), 4);
    let chain_headers = &headers[1..];

    // B starts at genesis with no peers, so we can drive `on_peer_message` directly.
    let b = TestNode::start(&dir_b, StartOpts::default());
    assert_eq!(b.service.height(), 0);

    // Valid header batch that extends our tip -> batched GetBlocks for bodies.
    let reply = NodeApi::on_peer_message(
        &*b.service,
        7,
        Message::Headers {
            headers: chain_headers.to_vec(),
        },
    );
    assert_eq!(reply.len(), 1, "{reply:?}");
    match &reply[0] {
        Message::GetBlocks { from_height, limit } => {
            assert_eq!(*from_height, 1);
            assert_eq!(*limit, 3);
        }
        other => panic!("expected GetBlocks, got {other:?}"),
    }
    let stats = b.service.p2p_node_stats();
    assert_eq!(stats.headers_received, 1);
    assert_eq!(stats.headers_validated, 3);

    // Tampered proof of work in the first header -> no body request at all.
    let mut bad_pow = chain_headers[0].clone();
    bad_pow.nonce = bad_pow.nonce.wrapping_add(1);
    let reply = NodeApi::on_peer_message(
        &*b.service,
        7,
        Message::Headers {
            headers: vec![bad_pow],
        },
    );
    assert!(
        reply.is_empty(),
        "tampered PoW header must not trigger a body request: {reply:?}"
    );
    assert_eq!(
        b.service.p2p_node_stats().headers_validated,
        3,
        "rejected header must not count as validated"
    );

    // Tampered difficulty in the first header -> expected-difficulty check rejects it.
    let mut bad_bits = chain_headers[0].clone();
    bad_bits.difficulty_bits = bad_bits.difficulty_bits.saturating_add(1);
    let reply = NodeApi::on_peer_message(
        &*b.service,
        7,
        Message::Headers {
            headers: vec![bad_bits],
        },
    );
    assert!(
        reply.is_empty(),
        "wrong-difficulty header must not trigger a body request: {reply:?}"
    );

    // A valid header followed by a tampered third header: only the valid prefix
    // counts, and bodies are requested only for that validated prefix.
    let mut bad_third = chain_headers[2].clone();
    bad_third.nonce = bad_third.nonce.wrapping_add(1);
    let mixed = vec![
        chain_headers[0].clone(),
        chain_headers[1].clone(),
        bad_third,
    ];
    let reply = NodeApi::on_peer_message(&*b.service, 7, Message::Headers { headers: mixed });
    match reply.as_slice() {
        [Message::GetBlocks { from_height, limit }] => {
            assert_eq!(*from_height, 1);
            assert_eq!(*limit, 2, "only the validated prefix may be fetched");
        }
        other => panic!("expected GetBlocks for the 2 validated headers, got {other:?}"),
    }
    assert_eq!(b.service.p2p_node_stats().headers_validated, 5);

    // A header whose parent is unknown requests the parent body first.
    let mut orphan = chain_headers[0].clone();
    orphan.prev_hash = [0x5a; 32];
    let reply = NodeApi::on_peer_message(
        &*b.service,
        7,
        Message::Headers {
            headers: vec![orphan],
        },
    );
    match reply.as_slice() {
        [Message::GetBlock { hash }] => assert_eq!(*hash, [0x5a; 32]),
        other => panic!("expected GetBlock for unknown parent, got {other:?}"),
    }

    // Now connect B to A over real TCP and let headers-first sync run: B asks
    // for headers, validates them, then fetches bodies via GetBlocks.
    let a_p2p = a.p2p_addr.clone();
    let b2_dir = test_dir("headers_b2");
    let b2 = TestNode::start(
        &b2_dir,
        StartOpts {
            seed: Some(&a_p2p),
            ..Default::default()
        },
    );
    assert!(
        wait_for(
            || b2.rpc("getblockcount", json!([])) == json!(3),
            Duration::from_secs(60)
        ),
        "B2 did not sync via headers-first: height={}",
        b2.service.height()
    );
    assert_eq!(
        b2.rpc("getbestblockhash", json!([])),
        a.rpc("getbestblockhash", json!([]))
    );
    let stats = b2.service.p2p_node_stats();
    assert!(
        stats.headers_received >= 1,
        "no headers were requested: {stats:?}"
    );
    assert!(
        stats.headers_validated >= 3,
        "headers were not validated: {stats:?}"
    );
    assert_eq!(stats.blocks_accepted, 3, "bodies accepted: {stats:?}");
    assert!(b2.rpc("getrawmempool", json!([]))["size"] == json!(0));

    b2.shutdown();
    b.shutdown();
    a.shutdown();
    let _ = std::fs::remove_dir_all(&dir_a);
    let _ = std::fs::remove_dir_all(&dir_b);
    let _ = std::fs::remove_dir_all(&b2_dir);
}

// ======================================================================
// 5. Wallet RPCs: export/import, password-confirmed seed, history, subaddresses
// ======================================================================
#[test]
fn wallet_rpc_export_import_seed_history_and_subaddresses_roundtrip() {
    let dir_a = test_dir("wallet_rpc_a");
    let dir_b = test_dir("wallet_rpc_b");
    let node_pw_a = "node A wallet password";
    let node_pw_b = "node B wallet password";
    let backup_pw = "portable backup password";

    let a = TestNode::start(
        &dir_a,
        StartOpts {
            wallet_password: Some(node_pw_a),
            ..Default::default()
        },
    );
    let main = a
        .rpc("getnewaddress", json!([]))
        .as_str()
        .unwrap()
        .to_string();
    let sub = a
        .rpc("getnewaddress", json!([]))
        .as_str()
        .unwrap()
        .to_string();
    assert!(main.starts_with("kst1"));
    assert!(sub.starts_with("ksub1"));
    assert_eq!(
        a.rpc("generateblocks", json!([20]))
            .as_array()
            .unwrap()
            .len(),
        20
    );
    let balance = a.rpc("getbalance", json!([]));
    assert_eq!(balance["total"], 20 * 50 * KST);
    assert_eq!(balance["available"], 11 * 50 * KST);
    let chain_height = a.rpc("getblockcount", json!([]));
    let best_hash = a.rpc("getbestblockhash", json!([]));
    let a_p2p = a.p2p_addr.clone();

    // Subaddress table is complete and ordered (index 0 = main).
    let subs_json = a.rpc("getsubaddresses", json!([]));
    let subs = subs_json.as_array().unwrap();
    assert_eq!(subs.len(), 2);
    assert_eq!(subs[0]["address"], main);
    assert_eq!(subs[0]["is_subaddress"], false);
    assert_eq!(subs[1]["address"], sub);
    assert_eq!(subs[1]["is_subaddress"], true);
    assert_eq!(subs[1]["minor"], 1);

    // History exports the owner-visible rows in both formats.
    let history = a.rpc("gethistory", json!({"format": "json"}));
    assert_eq!(history["format"], "json");
    assert_eq!(history["records"].as_array().unwrap().len(), 20);
    assert!(history["records"][0]["amount_atomic"].is_u64());
    assert_eq!(history["records"][0]["kind"], "coinbase");
    let csv = a.rpc("gethistory", json!({"format": "csv"}));
    let csv_text = csv["csv"].as_str().unwrap();
    assert_eq!(
        csv_text.lines().next().unwrap(),
        "txid,output_index,address_index,kind,amount_atomic,amount_kst,height,unlock_height,spent,key_image"
    );
    assert_eq!(csv_text.lines().count(), 21);
    assert!(a.call("gethistory", json!({"format": "xml"})).is_err());

    // Portable export is an encrypted Argon2id v3 envelope.
    let export = a.rpc("exportwallet", json!(backup_pw));
    assert_eq!(export["format"], "kostacon-wallet-encrypted-v3");
    assert_eq!(export["version"], 3);
    assert_eq!(export["kdf"], "argon2id");
    let backup = export["backup"].as_str().unwrap().to_string();
    let envelope: Value = serde_json::from_str(&backup).unwrap();
    assert_eq!(envelope["version"], 3);
    assert_eq!(envelope["kdf"], "argon2id");
    assert!(envelope.get("ciphertext").is_some());
    assert!(!backup.contains(&main));
    assert!(a.call("exportwallet", json!("")).is_err());

    // getseed needs the node wallet password, not the backup password.
    assert!(a
        .call("getseed", json!({"password": backup_pw}))
        .unwrap_err()
        .contains("confirmation failed"));
    let seed = a.rpc("getseed", json!({"password": node_pw_a}));
    let seed_hex = seed["seed_hex"].as_str().unwrap();
    let mnemonic = seed["mnemonic"].as_str().unwrap();
    assert_eq!(seed_hex.len(), 64);
    assert_eq!(seed["encrypted_wallet"], true);
    assert_eq!(seed["restore_height"], 0);
    assert_eq!(
        Wallet::from_mnemonic(mnemonic, "")
            .unwrap()
            .address_at(0)
            .encode(),
        main
    );

    // A second node syncs the chain, then imports the encrypted backup.
    let b = TestNode::start(
        &dir_b,
        StartOpts {
            seed: Some(&a_p2p),
            wallet_password: Some(node_pw_b),
            ..Default::default()
        },
    );
    assert!(
        wait_for(
            || b.rpc("getblockcount", json!([])) == chain_height,
            Duration::from_secs(90)
        ),
        "node B failed to sync: height={}",
        b.service.height()
    );
    assert_eq!(b.rpc("getbestblockhash", json!([])), best_hash);
    // Wrong backup password must not replace the embedded wallet.
    let err = b
        .call(
            "importwallet",
            json!({"backup": backup, "password": "wrong"}),
        )
        .unwrap_err();
    assert!(err.contains("decryption failed"), "{err}");
    let imported = b.rpc(
        "importwallet",
        json!({"backup": backup, "password": backup_pw}),
    );
    assert_eq!(imported["imported"], true);
    assert_eq!(imported["address_count"], 2);
    assert_eq!(imported["has_mnemonic"], true);
    assert_eq!(b.rpc("getsubaddresses", json!([])), subs_json);
    assert_eq!(b.rpc("getbalance", json!([])), balance);
    assert_eq!(
        b.rpc("getnewaddress", json!([])),
        json!(Wallet::from_mnemonic(mnemonic, "")
            .unwrap()
            .address_at(2)
            .encode())
    );

    // On B the seed is protected by B's node password, not by the backup one.
    assert!(b
        .call("getseed", json!({"password": backup_pw}))
        .unwrap_err()
        .contains("confirmation failed"));
    let seed_b = b.rpc("getseed", json!({"password": node_pw_b}));
    assert_eq!(seed_b["seed_hex"], seed_hex);
    assert_eq!(seed_b["mnemonic"], mnemonic);

    b.shutdown();
    a.shutdown();
    let _ = std::fs::remove_dir_all(&dir_a);
    let _ = std::fs::remove_dir_all(&dir_b);
}

// ======================================================================
// 6. Cover traffic (compile-time feature, runtime opt-in)
// ======================================================================
#[cfg(not(feature = "cover_traffic"))]
#[test]
fn cover_traffic_is_unavailable_without_the_feature() {
    let dir = test_dir("cover_off");
    let node = TestNode::start(&dir, StartOpts::default());
    assert!(!kostacon_node::service::NodeService::cover_traffic_compiled());
    // Even a funded wallet emits nothing without the compile-time feature.
    let _ = node.rpc("getnewaddress", json!([]));
    node.rpc("generateblocks", json!([20]));
    assert!(node.service.emit_cover_traffic().unwrap().is_none());
    assert_eq!(node.service.cover_traffic_stats(), (0, 1));
    assert_eq!(node.rpc("getrawmempool", json!([]))["size"], 0);
    assert_eq!(
        node.rpc("getnetworkinfo", json!([]))["privacy"]["cover_traffic"]["compiled"],
        false
    );
    node.shutdown();
    let _ = std::fs::remove_dir_all(&dir);
}

#[cfg(feature = "cover_traffic")]
#[test]
fn cover_traffic_emits_a_consensus_valid_self_transfer_without_autostart() {
    let dir = test_dir("cover_on");
    let node = TestNode::start(&dir, StartOpts::default());
    assert!(NodeService::cover_traffic_compiled());
    assert_eq!(node.service.cover_traffic_stats(), (0, 0));
    let _ = node.rpc("getnewaddress", json!([]));
    // v0.6.0 default ring size is 16; 30 blocks give 21 mature outputs so the
    // cover transaction uses the full default ring.
    node.rpc("generateblocks", json!([30]));

    // A tick spends real mature outputs and pays the value back to the latest
    // wallet address; it is validated and admitted exactly like a payment.
    let txid = node
        .service
        .emit_cover_traffic()
        .unwrap()
        .expect("funded node must emit cover traffic when opted in");
    assert_eq!(node.service.cover_traffic_stats(), (1, 0));
    assert_eq!(node.rpc("getrawmempool", json!([]))["size"], 1);
    let (tx, confirmed, _) = node.service.find_transaction(&txid).unwrap();
    assert!(confirmed.is_none(), "cover tx starts in the mempool");
    assert!(tx.fee_tier == 0);
    assert_eq!(tx.inputs[0].ring.len(), 16);
    assert_eq!(tx.outputs.len(), 2, "self-payment + reserve change");
    assert!(!tx.is_coinbase());
    // No automatic emitter was started: the metrics counters show exactly the
    // single explicit tick and the feature is not enabled implicitly.
    assert_eq!(
        node.rpc("getnetworkinfo", json!([]))["privacy"]["cover_traffic"]["sent"],
        1
    );
    assert_eq!(
        node.rpc("getnetworkinfo", json!([]))["privacy"]["cover_traffic"]["compiled"],
        true
    );
    // Mining the cover transaction succeeds and the wallet keeps the reserve.
    node.rpc("generateblocks", json!([1]));
    let bal = node.rpc("getbalance", json!([]));
    assert!(bal["total"].as_u64().unwrap() >= 50 * KST);
    assert_eq!(node.service.cover_traffic_stats(), (1, 0));
    node.shutdown();
    let _ = std::fs::remove_dir_all(&dir);
}
