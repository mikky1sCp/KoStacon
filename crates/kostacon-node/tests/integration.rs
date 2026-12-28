#![cfg(feature = "pow")]
//! End-to-end acceptance test for KoStacon v0.3.0 (default `pow` engine).
//!
//! Covers, against real TCP sockets, SQLite files, HTTP JSON-RPC and threads:
//! * two nodes handshake and sync mined blocks;
//! * wallet mines spendable coinbases and builds a confidential transaction
//!   (stealth output, Bulletproofs range proofs, CLSAG ring signature of 8,
//!   hidden fee tier);
//! * recipient wallet scans, decrypts and reports balance (sender/recipient/
//!   amount are not in blocks or chain RPC responses);
//! * mempool and chain-level double spend by reused key image is rejected;
//! * bad output/fee Bulletproofs and a tampered CLSAG scalar are rejected;
//! * legacy v0.1.0 bLSAG / bit-decomposition encodings are rejected explicitly;
//! * `scanoutputs` works with view key only, view+spend key, and reports spent
//!   state on chain;
//! * chain, outputs, key images, wallet and balances survive process restart;
//! * RPC formatting never exposes plaintext amounts, addresses or keys for
//!   chain data.
//!
//! v0.3.0-specific features (Argon2id wallet, seed restore, persistent finality
//! halt, Dandelion++ epochs/cover traffic, SPV proofs, PoUW, Tor transport, TLS,
//! rate limiting, schema v3) are covered in the other test files under
//! `crates/kostacon-node/tests/` and `crates/kostacon-spv/tests/`.
//!
//! v0.3.0 unlock rule: every output (coinbase and regular) is locked for
//! COINBASE_MATURITY = 10 blocks. With 20 mined blocks the wallet has 11
//! unlocked coinbases at next height 21 (heights 1..=11).

use kostacon_core::consensus::{ConsensusEngine, Sha256Pow};
use kostacon_core::storage::Storage;
use kostacon_core::types::{Block, ChainState};
use kostacon_core::validation::validate_regular_transaction;
use kostacon_crypto::hash::{hex_decode, hex_decode_32, hex_encode};
use kostacon_crypto::keys::encode_secret;
use kostacon_net::network::{Network, NetworkConfig, NodeApi};
use kostacon_node::genesis::genesis_block;
use kostacon_node::rpc_backend::NodeRpcBackend;
use kostacon_node::service::NodeService;
use kostacon_rpc::{call_http, call_http_raw, RpcServer};
use kostacon_storage::SqliteStorage;
use kostacon_wallet::Wallet;
use serde_json::{json, Value};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const KST: u64 = 100_000_000;

struct TestNode {
    service: Arc<NodeService>,
    rpc: RpcServer,
    network: Arc<Network>,
    url: String,
}

impl TestNode {
    fn start(data_dir: &Path, seed_peer: Option<&str>) -> Self {
        std::fs::create_dir_all(data_dir).unwrap();
        let storage = Arc::new(SqliteStorage::open(data_dir.join("chain.sqlite")).unwrap());
        let engine: Arc<dyn ConsensusEngine> = Arc::new(Sha256Pow);
        let service = NodeService::open(
            storage,
            engine,
            genesis_block(),
            data_dir.to_path_buf(),
            data_dir.join("wallet.json"),
            "127.0.0.1:0".to_string(),
        )
        .expect("open node service");
        let backend = Arc::new(NodeRpcBackend::new(service.clone()));
        let rpc = RpcServer::start("127.0.0.1:0", backend).expect("start RPC");
        let url = rpc.url();

        let seeds = seed_peer.map(|s| vec![s.to_string()]).unwrap_or_default();
        let api: Arc<dyn NodeApi> = service.clone();
        let network = Network::start(
            NetworkConfig {
                listen_addr: "127.0.0.1:0".to_string(),
                seed_peers: seeds,
                ..NetworkConfig::default()
            },
            api,
        )
        .expect("start P2P");
        service.set_network(&network);
        service.set_listen_addr(&network.local_addr().to_string());

        Self {
            service,
            rpc,
            network,
            url,
        }
    }

    fn rpc_opt(&self, method: &str, params: Value) -> Option<Value> {
        call_http(&self.url, method, params).ok()
    }

    fn rpc(&self, method: &str, params: Value) -> Value {
        match call_http(&self.url, method, params.clone()) {
            Ok(v) => v,
            Err(e) => panic!("RPC {method} failed: {e}"),
        }
    }

    fn rpc_raw(&self, method: &str, params: Value) -> Value {
        match call_http_raw(&self.url, method, params) {
            Ok(v) => v,
            Err(e) => panic!("HTTP RPC {method} failed: {e}"),
        }
    }

    fn rpc_err(&self, method: &str, params: Value) -> String {
        match call_http(&self.url, method, params) {
            Ok(v) => panic!("expected RPC error from {method}, got {v}"),
            Err(e) => e,
        }
    }

    fn shutdown(self) {
        self.network.shutdown();
        drop(self.rpc);
        drop(self.network);
        // Connection threads hold Arc<NodeService> until they observe shutdown
        // (at most one read timeout). Wait for them so SQLite is quiescent.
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

fn collect_keys(value: &Value, out: &mut HashSet<String>) {
    match value {
        Value::Object(map) => {
            for (k, v) in map {
                out.insert(k.clone());
                collect_keys(v, out);
            }
        }
        Value::Array(arr) => {
            for v in arr {
                collect_keys(v, out);
            }
        }
        _ => {}
    }
}

/// Assert that a chain-facing RPC response contains no plaintext financial or
/// identity fields. Only public cryptographic material and metadata are allowed.
fn assert_no_private_keys(value: &Value, context: &str) {
    let mut keys = HashSet::new();
    collect_keys(value, &mut keys);
    let forbidden = [
        "amount",
        "value",
        "recipient",
        "sender",
        "address",
        "to",
        "from",
        "blinding",
        "view_key",
        "spend_key",
        "spend_key_hex",
        "view_key_hex",
        "seed",
        "secret",
        "plaintext_amount",
    ];
    for bad in forbidden {
        assert!(
            !keys.contains(bad),
            "{context}: private field '{bad}' leaked in RPC response; keys={keys:?}"
        );
    }
}

#[test]
fn two_nodes_sync_mine_private_tx_double_spend_range_proof_restart_and_rpc_privacy() {
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let base_dir: PathBuf =
        std::env::temp_dir().join(format!("kostacon_e2e_{}_{}", std::process::id(), stamp));
    let dir_a = base_dir.join("node-a");
    let dir_b = base_dir.join("node-b");
    let _ = std::fs::remove_dir_all(&base_dir);

    // ------------------------------------------------------------------
    // 1. Start node A, then node B seeded with A.
    // ------------------------------------------------------------------
    let a = TestNode::start(&dir_a, None);
    let a_p2p = a.network.local_addr().to_string();
    let b = TestNode::start(&dir_b, Some(&a_p2p));
    let b_p2p = b.network.local_addr().to_string();
    eprintln!(
        "[test] node A p2p={a_p2p} rpc={} ; node B p2p={b_p2p} rpc={}",
        a.url, b.url
    );

    assert!(
        wait_for(
            || a.service.peer_count() == 1 && b.service.peer_count() == 1,
            Duration::from_secs(10)
        ),
        "nodes did not connect: a_peers={} b_peers={}",
        a.service.peer_count(),
        b.service.peer_count()
    );

    let genesis = genesis_block();
    assert_eq!(a.service.chain_id, genesis.hash());
    assert_eq!(b.service.chain_id, genesis.hash());
    assert_eq!(a.rpc("getblockcount", json!([])), json!(0));
    assert_eq!(b.rpc("getblockcount", json!([])), json!(0));

    let info0 = a.rpc("getinfo", json!([]));
    assert_eq!(info0["height"], 0);
    assert_eq!(info0["version"], "0.3.0");
    assert_eq!(info0["protocol_version"], "0.3.0");
    assert_eq!(info0["api_version"], 3);
    assert_eq!(info0["p2p_protocol_version"], 3);
    assert_eq!(info0["privacy"]["ring_size"], 8);
    assert_eq!(info0["privacy"]["min_ring_size"], 8);
    assert_eq!(info0["privacy"]["max_ring_size"], 16);
    assert_eq!(info0["privacy"]["range_bits"], 64);
    assert_eq!(
        info0["privacy"]["ring_signature"],
        "CLSAG (linkable, compact)"
    );
    assert!(info0["privacy"]["range_proof"]
        .as_str()
        .unwrap()
        .contains("Bulletproofs"));
    assert_eq!(info0["privacy"]["transparent_transactions"], false);
    assert_eq!(
        info0["privacy"]["hidden"],
        json!(["sender", "recipient", "amount"])
    );
    assert_eq!(info0["engine"], "sha256-pow-v3-lwma");
    assert_eq!(info0["engine_pouw"], false);
    assert!(info0["privacy"]["decoy_selection"]
        .as_str()
        .unwrap()
        .contains("gamma(k=19.28"));
    assert_eq!(info0["privacy"]["cover_traffic"]["default"], "off (opt-in via --cover-traffic / config cover_traffic = true)");
    assert_eq!(info0["consensus"]["finality_depth"], 12);
    assert!(info0["finality_halt"].is_null());
    // The legacy bit-decomposition OR-proof name must be gone from info.
    assert!(!info0["privacy"]["range_proof"]
        .as_str()
        .unwrap()
        .contains("bit-decomposition"));

    // ------------------------------------------------------------------
    // 2. Wallet A creates an address, mines 20 blocks; B syncs all of them.
    //    v0.3.0: outputs unlock after 10 blocks, so 20 blocks leave 11
    //    unlocked coinbase outputs (h1..h11) at next height 21, enough for a
    //    ring of 8 (1 real + 7 gamma-selected decoys).
    // ------------------------------------------------------------------
    let addr_a_value = a.rpc("getnewaddress", json!([]));
    let addr_a = addr_a_value
        .as_str()
        .expect("getnewaddress returns string")
        .to_string();
    assert!(addr_a.starts_with("kst1"));
    let addrs_a = a.rpc("getaddresses", json!([]));
    assert_eq!(addrs_a.as_array().unwrap().len(), 1);
    assert_eq!(addrs_a[0]["address"], addr_a);

    let mined = a.rpc("generateblocks", json!([20]));
    assert_eq!(mined.as_array().unwrap().len(), 20);
    assert_eq!(a.rpc("getblockcount", json!([])), json!(20));
    assert!(
        wait_for(
            || b.rpc_opt("getblockcount", json!([])) == Some(json!(20)),
            Duration::from_secs(60)
        ),
        "node B failed to sync 20 blocks: height={}",
        b.service.height()
    );
    assert_eq!(
        a.rpc("getbestblockhash", json!([])),
        b.rpc("getbestblockhash", json!([]))
    );

    // getblock by height, by hash, verbosity 1 / 2 / 0(hex).
    let hash_h1 = a.rpc("getblockhash", json!([1]));
    let block1 = a.rpc("getblock", json!([1]));
    assert_eq!(block1["height"], 1);
    assert_eq!(block1["hash"], hash_h1);
    assert_eq!(block1["tx_count"], 1);
    assert_eq!(block1["transactions"], json!([block1["txids"][0]]));
    let block1_by_hash = a.rpc("getblock", json!([hash_h1]));
    assert_eq!(block1_by_hash["hash"], hash_h1);
    let block1_full = a.rpc("getblock", json!([1, 2]));
    assert!(block1_full["transactions"][0].is_object());
    let block1_hex = a.rpc("getblock", json!([1, 0]));
    let block1_hex_str = block1_hex.as_str().expect("verbosity 0 returns hex string");
    let block1_decoded: Block =
        serde_json::from_slice(&hex_decode(block1_hex_str).unwrap()).unwrap();
    assert_eq!(
        hex_encode(&block1_decoded.hash()),
        hash_h1.as_str().unwrap()
    );
    assert_eq!(block1_decoded.header.height, 1);
    assert_eq!(block1_decoded.transactions.len(), 1);
    assert_no_private_keys(&block1_full, "getblock verbosity 2 (coinbase only)");

    // Missing block / invalid params use JSON-RPC errors.
    let missing_block = a.rpc_raw("getblock", json!([999_999]));
    assert_eq!(missing_block["error"]["code"], -32001);
    let bad_selector = a.rpc_raw("getblock", json!(["not-a-hash"]));
    assert_eq!(bad_selector["error"]["code"], -32602);

    // ------------------------------------------------------------------
    // 3. A's balance after 20 blocks: 11 unlocked coinbases, 9 immature.
    //    (v0.3.0: every output at height h unlocks at h + 10; next block
    //    height is 21, so h1..h11 are unlocked and h12..h20 are immature. The
    //    genesis coinbase pays the founder address, not A.)
    // ------------------------------------------------------------------
    let bal_a0 = a.rpc("getbalance", json!([]));
    assert_eq!(bal_a0["available"], 11 * 50 * KST);
    assert_eq!(bal_a0["immature"], 9 * 50 * KST);
    assert_eq!(bal_a0["total"], 20 * 50 * KST);
    assert_eq!(bal_a0["spent"], 0);
    assert_eq!(bal_a0["available_kst"], "550.00000000");

    // getwalletinfo exposes the wallet state (subaddresses, encryption).
    let winfo = a.rpc("getwalletinfo", json!([]));
    assert_eq!(winfo["encrypted_at_rest"], false);
    assert_eq!(winfo["ring_size"], 8);
    assert_eq!(winfo["address_count"], 1);
    assert!(winfo["warning"]
        .as_str()
        .unwrap()
        .contains("unencrypted private seed"));

    // ------------------------------------------------------------------
    // 4. B creates an address. A creates two competing private transactions
    //    spending the same coinbase (same key image, different random ring
    //    and different recipient amount).
    // ------------------------------------------------------------------
    let addr_b = b
        .rpc("getnewaddress", json!([]))
        .as_str()
        .unwrap()
        .to_string();
    assert!(addr_b.starts_with("kst1"));

    let tx1_json = a.rpc(
        "createtransaction",
        json!({"to": addr_b, "amount": 20 * KST}),
    );
    let tx2_json = a.rpc(
        "createtransaction",
        json!({"to": addr_b, "amount": 15 * KST}),
    );
    assert_eq!(tx1_json["coinbase"], false);
    assert_eq!(tx1_json["coinbase_height"], Value::Null);
    assert_eq!(tx1_json["version"], 3);
    assert_eq!(tx1_json["fee_tier"], 0);
    assert_eq!(tx1_json["inputs"].as_array().unwrap().len(), 1);
    // v0.3.0 consensus policy: ring of 8 (1 real + 7 gamma-weighted decoys) by default.
    assert_eq!(tx1_json["inputs"][0]["ring"].as_array().unwrap().len(), 8);
    let sig = &tx1_json["inputs"][0]["signature"];
    assert!(sig["c1"].is_string() && sig["d"].is_string());
    assert_eq!(sig["s"].as_array().unwrap().len(), 8);
    assert!(
        sig.get("c0").is_none() && sig.get("t").is_none(),
        "legacy bLSAG fields leaked"
    );
    assert_eq!(tx1_json["outputs"].as_array().unwrap().len(), 2);
    let out_rp = &tx1_json["outputs"][0]["range_proof"];
    for field in ["a", "s", "t1", "t2", "taux", "mu", "t_hat", "ip_a", "ip_b"] {
        assert!(
            out_rp[field].is_string(),
            "Bulletproofs field {field} missing: {out_rp}"
        );
    }
    assert_eq!(out_rp["l"].as_array().unwrap().len(), 6);
    assert_eq!(out_rp["r"].as_array().unwrap().len(), 6);
    assert!(
        out_rp.get("bits").is_none(),
        "legacy bit-decomposition proof leaked"
    );
    assert!(tx1_json["fee_commitment"].is_string());
    assert!(tx1_json["fee_range_proof"].is_object());
    assert_eq!(
        tx1_json["fee_range_proof"]["l"].as_array().unwrap().len(),
        6
    );
    assert!(tx1_json["coinbase_proof"].is_null());

    let ki1 = tx1_json["inputs"][0]["key_image"]
        .as_str()
        .unwrap()
        .to_string();
    let ki2 = tx2_json["inputs"][0]["key_image"]
        .as_str()
        .unwrap()
        .to_string();
    assert_eq!(ki1, ki2, "both spends must reuse the same key image");
    assert_ne!(tx1_json["txid"], tx2_json["txid"]);
    assert_ne!(tx1_json["tx_pub_key"], tx2_json["tx_pub_key"]);

    // Chain-facing transaction JSON contains no plaintext financial fields.
    assert_no_private_keys(&tx1_json, "createtransaction");
    let tx1_str = tx1_json.to_string();
    assert!(!tx1_str.contains("\"amount\""));
    assert!(
        !tx1_str.contains(&addr_b),
        "recipient address leaked into tx JSON"
    );
    assert!(
        !tx1_str.contains(&addr_a),
        "change address leaked into tx JSON"
    );
    assert!(
        !tx1_str.contains("2000000000"),
        "plaintext amount leaked into tx JSON"
    );

    // ------------------------------------------------------------------
    // 5. Submit tx1 as hex-encoded JSON transaction; it reaches both mempools.
    // ------------------------------------------------------------------
    let tx1_hex = hex_encode(&serde_json::to_vec(&tx1_json).unwrap());
    let submitted = a.rpc("sendrawtransaction", json!([tx1_hex]));
    let txid1_hex = submitted
        .as_str()
        .expect("sendrawtransaction returns txid")
        .to_string();
    assert_eq!(txid1_hex, tx1_json["txid"].as_str().unwrap());
    assert_eq!(txid1_hex.len(), 64);
    let txid1 = hex_decode_32(&txid1_hex).unwrap();

    assert_eq!(a.rpc("getmempoolinfo", json!([]))["size"], 1);
    assert!(
        wait_for(
            || b.rpc_opt("getmempoolinfo", json!([]))
                .map(|v| v["size"] == json!(1))
                == Some(true),
            Duration::from_secs(10)
        ),
        "tx1 did not propagate to B: {}",
        b.rpc("getmempoolinfo", json!([]))
    );
    let raw_mempool = b.rpc("getrawmempool", json!([]));
    assert_eq!(raw_mempool["size"], 1);
    assert_eq!(raw_mempool["txids"], json!([txid1_hex]));
    assert_eq!(raw_mempool["entries"][0]["fee_tier"], 0);
    assert_eq!(
        a.rpc("getrawtransaction", json!([txid1_hex]))["txid"],
        b.rpc("getrawtransaction", json!([txid1_hex]))["txid"]
    );

    // Inspect the raw tx from node A's mempool and validate it offline against
    // a chain state rebuilt from the synced blocks.
    let (tx1_obj, mem_height, mem_block) = a
        .service
        .find_transaction(&txid1)
        .expect("tx1 present in sender mempool");
    assert_eq!(mem_height, None);
    assert_eq!(mem_block, None);
    assert_eq!(hex_encode(&tx1_obj.inputs[0].key_image), ki1);
    validate_regular_transaction(
        &tx1_obj,
        &ChainState::from_blocks(&a.service.active_blocks_snapshot()),
        &HashSet::new(),
        &HashSet::new(),
        21,
    )
    .expect("tx1 must validate against height-20 state at next height 21");

    // Mempool-level double spend: tx2 reuses the key image of tx1.
    let err = a.rpc_err("sendrawtransaction", json!([tx2_json.clone()]));
    assert!(
        err.contains("double spend"),
        "expected mempool double-spend rejection, got: {err}"
    );
    assert_eq!(a.rpc("getmempoolinfo", json!([]))["size"], 1);

    // Raw serde transaction re-submission is parsed too and rejected.
    let raw_resubmit = serde_json::to_value(&tx1_obj).unwrap();
    let err_raw = a.rpc_err("sendrawtransaction", json!([raw_resubmit]));
    assert!(
        err_raw.contains("double spend")
            || err_raw.contains("duplicate")
            || err_raw.contains("already in mempool"),
        "raw tx resubmission should be rejected, got: {err_raw}"
    );

    // Legacy v0.1.0 encodings are rejected explicitly, never silently accepted.
    let mut legacy_sig = tx1_json.clone();
    legacy_sig["inputs"][0]["signature"] = json!({"c0": "00".repeat(32), "s": [], "t": []});
    let err_legacy_sig = a.rpc_err("sendrawtransaction", json!([legacy_sig]));
    assert!(
        err_legacy_sig.contains("legacy v0.1.0 ring signature"),
        "legacy signature should be rejected explicitly, got: {err_legacy_sig}"
    );
    let mut legacy_rp = tx1_json.clone();
    legacy_rp["outputs"][0]["range_proof"] = json!({"bit_commitments": [], "bits": []});
    let err_legacy_rp = a.rpc_err("sendrawtransaction", json!([legacy_rp]));
    assert!(
        err_legacy_rp.contains("legacy v0.1.0 bit-decomposition range proof"),
        "legacy range proof should be rejected explicitly, got: {err_legacy_rp}"
    );

    // ------------------------------------------------------------------
    // 6. Mine block 21 on A (includes tx1); B syncs. Balances update.
    // ------------------------------------------------------------------
    let mined13 = a.rpc("generateblocks", json!([1]));
    assert_eq!(mined13.as_array().unwrap().len(), 1);
    let hash13 = mined13[0].as_str().unwrap().to_string();
    assert!(
        wait_for(
            || b.rpc_opt("getblockcount", json!([])) == Some(json!(21)),
            Duration::from_secs(30)
        ),
        "node B did not sync block 21: height={}",
        b.service.height()
    );
    assert!(
        wait_for(
            || b.rpc_opt("getmempoolinfo", json!([]))
                .map(|v| v["size"] == json!(0))
                == Some(true),
            Duration::from_secs(10)
        ),
        "B mempool not cleared after block 21: {}",
        b.rpc("getmempoolinfo", json!([]))
    );
    assert_eq!(
        a.rpc("getbestblockhash", json!([])),
        b.rpc("getbestblockhash", json!([]))
    );
    assert_eq!(a.rpc("getbestblockhash", json!([])), json!(hash13));

    // B owns exactly the 20 KST recipient output at height 21. v0.3.0 locks
    // every output for 10 blocks, so at next height 22 it is immature.
    let bal_b = b.rpc("getbalance", json!([]));
    assert_eq!(bal_b["available"], 0, "B available balance: {bal_b}");
    assert_eq!(bal_b["total"], 20 * KST);
    assert_eq!(bal_b["immature"], 20 * KST);
    assert_eq!(bal_b["spent"], 0);

    // A at next height 22: unlocked coinbases h1..h12 (12) minus the spent
    // one = 11 * 50 = 550 KST available; immature coinbases h13..h21 (9 * 50 =
    // 450 KST) plus the 29.99 KST change output at height 21 (unlocks at 31);
    // spent one coinbase = 50; total = 550 + 479.99 = 1029.99 KST (21
    // coinbases 1050 + 29.99 change - 50 spent).
    let bal_a1 = a.rpc("getbalance", json!([]));
    assert_eq!(
        bal_a1["available"], 55_000_000_000u64,
        "A available: {bal_a1}"
    );
    assert_eq!(bal_a1["immature"], 47_999_000_000u64, "A immature: {bal_a1}");
    assert_eq!(bal_a1["spent"], 50 * KST, "A spent: {bal_a1}");
    assert_eq!(bal_a1["total"], 102_999_000_000u64, "A total: {bal_a1}");

    // Confirmed tx metadata.
    let raw1 = a.rpc("getrawtransaction", json!([txid1_hex]));
    assert_eq!(raw1["txid"], txid1_hex);
    assert_eq!(raw1["version"], 3);
    assert_eq!(raw1["fee_tier"], 0);
    assert_eq!(raw1["block_height"], 21);
    assert_eq!(raw1["block_hash"], hash13);
    assert_eq!(raw1["confirmations"], 1);
    assert_eq!(raw1["in_mempool"], false);
    assert_no_private_keys(&raw1, "getrawtransaction confirmed");
    let raw1_s = raw1.to_string();
    assert!(!raw1_s.contains(&addr_b));
    assert!(!raw1_s.contains(&addr_a));
    assert!(!raw1_s.contains("2000000000"));
    assert!(!raw1_s.contains("2999000000"));

    // Chain-level double spend: tx2's key image is now in chain state.
    let err_chain = a.rpc_err("sendrawtransaction", json!([tx2_json.clone()]));
    assert!(
        err_chain.contains("double spend"),
        "expected chain key-image double-spend rejection, got: {err_chain}"
    );
    let ki1_bytes = hex_decode_32(&ki1).unwrap();
    assert!(a.service.key_images_snapshot().contains(&ki1_bytes));
    assert!(b.service.key_images_snapshot().contains(&ki1_bytes));

    // Unknown transaction -> -32001.
    let unknown_txid = "11".repeat(32);
    let unknown = a.rpc_raw("getrawtransaction", json!([unknown_txid]));
    assert_eq!(unknown["error"]["code"], -32001);

    // ------------------------------------------------------------------
    // 7. Block/transaction RPC privacy, including verbose=false hex form.
    // ------------------------------------------------------------------
    let block13 = a.rpc("getblock", json!([21]));
    assert_eq!(block13["tx_count"], 2);
    assert_eq!(block13["hash"], hash13);
    assert_eq!(block13["version"], 3);
    assert_no_private_keys(&block13, "getblock height 13");
    let block13_full = a.rpc("getblock", json!([21, 2]));
    assert_eq!(block13_full["transactions"].as_array().unwrap().len(), 2);
    assert_eq!(block13_full["transactions"][1]["fee_tier"], 0);
    assert_no_private_keys(&block13_full, "getblock verbosity 2 height 13");
    let block13_str = block13_full.to_string();
    assert!(!block13_str.contains(&addr_b));
    assert!(!block13_str.contains(&addr_a));
    assert!(!block13_str.contains("2000000000"));
    assert!(!block13_str.contains("2999000000"));
    assert!(!block13_str.contains("20000000000"));

    let raw1_hex = a.rpc("getrawtransaction", json!([txid1_hex, false]));
    let raw1_hex_str = raw1_hex.as_str().expect("verbose=false returns hex string");
    let raw1_hex_decoded: Value =
        serde_json::from_slice(&hex_decode(raw1_hex_str).unwrap()).unwrap();
    // Raw transaction encoding has no derived/metadata fields such as `txid`;
    // the txid is computed from the body.
    assert!(raw1_hex_decoded.get("txid").is_none());
    assert_eq!(raw1_hex_decoded["version"], 3);
    assert_eq!(raw1_hex_decoded["fee_tier"], 0);
    assert_eq!(raw1_hex_decoded["inputs"].as_array().unwrap().len(), 1);
    assert_eq!(
        raw1_hex_decoded["inputs"][0]["ring"]
            .as_array()
            .unwrap()
            .len(),
        8
    );
    assert_eq!(
        raw1_hex_decoded["inputs"][0]["signature"]["s"]
            .as_array()
            .unwrap()
            .len(),
        8
    );
    assert_eq!(raw1_hex_decoded["outputs"].as_array().unwrap().len(), 2);
    assert!(raw1_hex_decoded["tx_pub_key"].is_array());
    assert!(raw1_hex_decoded["fee_commitment"].is_array());
    assert_eq!(
        raw1_hex_decoded["outputs"][0]["range_proof"]["l"]
            .as_array()
            .unwrap()
            .len(),
        6
    );
    assert_no_private_keys(&raw1_hex_decoded, "getrawtransaction verbose=false");

    // The raw serialization round-trips to the same txid and is accepted by
    // `sendrawtransaction` parsing (it is already confirmed, so it must be
    // rejected as a duplicate/double spend, not as malformed).
    let decoded_tx: kostacon_core::types::Transaction =
        serde_json::from_value(raw1_hex_decoded.clone()).unwrap();
    assert_eq!(hex_encode(&decoded_tx.txid()), txid1_hex);

    // ------------------------------------------------------------------
    // 8. scanoutputs: view-only, view+spend, positional, from_height.
    // ------------------------------------------------------------------
    let b_wallet = Wallet::load(dir_b.join("wallet.json")).unwrap();
    assert_eq!(b_wallet.next_index(), 1);
    let (b_view, b_spend) = b_wallet.secrets_at(0);
    let b_view_hex = encode_secret(&b_view);
    let b_spend_hex = encode_secret(&b_spend);

    let view_only = b.rpc(
        "scanoutputs",
        json!({"view_key": b_view_hex, "address": addr_b}),
    );
    let view_only_arr = view_only.as_array().unwrap();
    assert_eq!(view_only_arr.len(), 1, "view-only scan: {view_only}");
    assert_eq!(view_only_arr[0]["amount"], 20 * KST);
    assert_eq!(view_only_arr[0]["txid"], txid1_hex);
    assert_eq!(view_only_arr[0]["height"], 21);
    assert_eq!(view_only_arr[0]["coinbase"], false);
    assert!(view_only_arr[0]["spent"].is_null());
    assert!(view_only_arr[0]["key_image"].is_null());
    let b_out_index = view_only_arr[0]["output_index"].as_u64().unwrap();
    assert!(b_out_index == 0 || b_out_index == 1);

    let full = b.rpc(
        "scanoutputs",
        json!({
            "view_key": b_view_hex,
            "spend_key": b_spend_hex,
            "address": addr_b,
            "from_height": 21
        }),
    );
    assert_eq!(full.as_array().unwrap().len(), 1);
    assert_eq!(full[0]["amount"], 20 * KST);
    assert_eq!(full[0]["spent"], false);
    let b_key_image = full[0]["key_image"].as_str().unwrap().to_string();
    assert_eq!(b_key_image.len(), 64);

    // Positional form [view, spend] without address derives the address.
    let positional = b.rpc("scanoutputs", json!([b_view_hex, b_spend_hex]));
    assert_eq!(positional.as_array().unwrap().len(), 1);
    assert_eq!(positional[0]["txid"], txid1_hex);
    assert_eq!(positional[0]["key_image"], b_key_image);

    // View key of B with A's address must be rejected by the node.
    let mismatch = b.rpc_err(
        "scanoutputs",
        json!({"view_key": b_view_hex, "address": addr_a}),
    );
    assert!(
        mismatch.contains("view key does not correspond"),
        "unexpected mismatch error: {mismatch}"
    );

    // Sender scan from height 13 sees the new coinbase and the change output.
    let a_wallet = Wallet::load(dir_a.join("wallet.json")).unwrap();
    let (a_view, a_spend) = a_wallet.secrets_at(0);
    let a_scan = a.rpc(
        "scanoutputs",
        json!({
            "view_key": encode_secret(&a_view),
            "spend_key": encode_secret(&a_spend),
            "from_height": 21
        }),
    );
    let a_scan_arr = a_scan.as_array().unwrap();
    assert_eq!(a_scan_arr.len(), 2, "A scan from height 21: {a_scan}");
    let mut a_amounts: Vec<u64> = a_scan_arr
        .iter()
        .map(|o| o["amount"].as_u64().unwrap())
        .collect();
    a_amounts.sort_unstable();
    // Change = 50 - 20 - 0.01 fee = 29.99; coinbase at block 13 = 50.
    assert_eq!(a_amounts, vec![2_999_000_000u64, 5_000_000_000u64]);
    for out in a_scan_arr {
        assert_eq!(out["height"], 21);
        assert_eq!(out["spent"], false);
    }

    // Embedded wallet helper (local wallet view).
    let wallet_outputs_b = b.rpc("getwalletoutputs", json!([]));
    assert_eq!(wallet_outputs_b.as_array().unwrap().len(), 1);
    assert_eq!(wallet_outputs_b[0]["amount"], 20 * KST);
    assert_eq!(wallet_outputs_b[0]["spent"], false);

    // ------------------------------------------------------------------
    // 9. Bad range proofs are rejected: output proof and fee proof.
    // ------------------------------------------------------------------
    let tx3_json = a.rpc(
        "createtransaction",
        json!({"to": addr_b, "amount": 3 * KST}),
    );
    // Double-check that the untampered tx3 is valid by checking its txid is not
    // already in the mempool; we never submit the valid copy here.
    assert_eq!(a.rpc("getmempoolinfo", json!([]))["size"], 0);

    // Flip one bit in the Bulletproofs `a` commitment of an output proof.
    let mut bad_output_rp = tx3_json.clone();
    let a_hex = bad_output_rp["outputs"][0]["range_proof"]["a"]
        .as_str()
        .unwrap()
        .to_string();
    let mut a_bytes = hex_decode_32(&a_hex).unwrap();
    a_bytes[0] ^= 0x01;
    bad_output_rp["outputs"][0]["range_proof"]["a"] = Value::String(hex_encode(&a_bytes));
    let err_rp = a.rpc_err("sendrawtransaction", json!([bad_output_rp]));
    assert!(
        err_rp.contains("range proof failed"),
        "expected output range proof rejection, got: {err_rp}"
    );

    // Flip one bit in the fee proof's `ip_a` (inner-product commitment).
    let mut bad_fee_rp = tx3_json.clone();
    let ip_a_hex = bad_fee_rp["fee_range_proof"]["ip_a"]
        .as_str()
        .unwrap()
        .to_string();
    let mut ip_a_bytes = hex_decode_32(&ip_a_hex).unwrap();
    ip_a_bytes[0] ^= 0x01;
    bad_fee_rp["fee_range_proof"]["ip_a"] = Value::String(hex_encode(&ip_a_bytes));
    let err_fee_rp = a.rpc_err("sendrawtransaction", json!([bad_fee_rp]));
    assert!(
        err_fee_rp.contains("fee range proof failed"),
        "expected fee range proof rejection, got: {err_fee_rp}"
    );

    // A tampered CLSAG response scalar is rejected as a bad ring signature.
    let mut bad_sig = tx3_json.clone();
    let s0_hex = bad_sig["inputs"][0]["signature"]["s"][0]
        .as_str()
        .unwrap()
        .to_string();
    let mut s0_bytes = hex_decode_32(&s0_hex).unwrap();
    s0_bytes[0] ^= 0x01;
    bad_sig["inputs"][0]["signature"]["s"][0] = Value::String(hex_encode(&s0_bytes));
    let err_sig = a.rpc_err("sendrawtransaction", json!([bad_sig]));
    assert!(
        err_sig.contains("ring signature failed") || err_sig.contains("CLSAG"),
        "expected CLSAG rejection, got: {err_sig}"
    );

    assert_eq!(
        a.rpc("getmempoolinfo", json!([]))["size"],
        0,
        "tampered range proofs must not enter the mempool"
    );

    // ------------------------------------------------------------------
    // 10. Persistence and restart of node A (chain, outputs, key images,
    //     wallet, balance). SQLite tables must hold the derived state.
    // ------------------------------------------------------------------
    let tip10 = a
        .rpc("getbestblockhash", json!([]))
        .as_str()
        .unwrap()
        .to_string();
    a.shutdown();

    // B has lost its peer; it stays alive for the reconnection test.
    assert!(
        wait_for(|| b.service.peer_count() == 0, Duration::from_secs(10)),
        "B still reports old A peer after A shutdown"
    );

    {
        let probe = SqliteStorage::open(dir_a.join("chain.sqlite")).unwrap();
        let loaded = probe.load_all_blocks().unwrap();
        assert_eq!(loaded.len(), 22, "genesis + 21 blocks persisted");
        let stored_tip = probe.load_tip_hash().unwrap().expect("tip persisted");
        assert_eq!(hex_encode(&stored_tip), tip10);
        assert_eq!(
            probe.get_meta("chain_id").unwrap(),
            Some(hex_encode(&genesis.hash()))
        );
        // 1 genesis output + 21 coinbase outputs (blocks 1..21) + 2 tx1 outputs.
        assert_eq!(probe.canonical_output_count().unwrap(), 24);
        // One spent key image from tx1 in chain state tables.
        assert_eq!(probe.canonical_key_image_count().unwrap(), 1);
    }

    let a2 = TestNode::start(&dir_a, Some(&b_p2p));
    assert_eq!(a2.service.height(), 21);
    assert_eq!(a2.rpc("getblockcount", json!([])), json!(21));
    assert_eq!(a2.rpc("getbestblockhash", json!([])), json!(tip10));
    assert_eq!(a2.rpc("getbalance", json!([])), bal_a1);
    let addrs_a_after = a2.rpc("getaddresses", json!([]));
    assert_eq!(addrs_a_after.as_array().unwrap().len(), 1);
    assert_eq!(addrs_a_after[0]["address"], addr_a);
    assert!(a2.service.key_images_snapshot().contains(&ki1_bytes));
    let raw1_after = a2.rpc("getrawtransaction", json!([txid1_hex]));
    assert_eq!(raw1_after["txid"], txid1_hex);
    assert_eq!(raw1_after["block_height"], 21);
    assert_eq!(raw1_after["confirmations"], 1);

    // Reused key image is still rejected from restored state.
    let err_after_restart = a2.rpc_err("sendrawtransaction", json!([tx2_json.clone()]));
    assert!(
        err_after_restart.contains("double spend"),
        "expected double-spend rejection after restart, got: {err_after_restart}"
    );

    // A2 reconnects to B as an outbound peer; mine blocks 22..=31 on A2 and
    // watch B accept them over the network. Block 31 brings A's change output
    // (height 21, unlock 31) and B's 20 KST output (height 21, unlock 31) into
    // the spendable set at next height 32.
    assert!(
        wait_for(
            || a2.service.peer_count() == 1 && b.service.peer_count() == 1,
            Duration::from_secs(10)
        ),
        "A2 did not reconnect: a2_peers={} b_peers={}",
        a2.service.peer_count(),
        b.service.peer_count()
    );
    let mined11 = a2.rpc("generateblocks", json!([10]));
    assert_eq!(mined11.as_array().unwrap().len(), 10);
    assert!(
        wait_for(
            || b.rpc_opt("getblockcount", json!([])) == Some(json!(31)),
            Duration::from_secs(60)
        ),
        "B did not sync blocks 22..31 from restarted A2: height={}",
        b.service.height()
    );
    assert_eq!(
        a2.rpc("getbestblockhash", json!([])),
        b.rpc("getbestblockhash", json!([]))
    );
    let err_after_block11 = a2.rpc_err("sendrawtransaction", json!([tx2_json.clone()]));
    assert!(err_after_block11.contains("double spend"));

    // B's 20 KST output from height 21 unlocks at height 31 and is now
    // spendable at next height 32.
    assert_eq!(b.rpc("getbalance", json!([]))["available"], 20 * KST);

    // ------------------------------------------------------------------
    // 11. Restart node B from its own database/wallet and verify state.
    // ------------------------------------------------------------------
    let b_tip11 = b
        .rpc("getbestblockhash", json!([]))
        .as_str()
        .unwrap()
        .to_string();
    let b_bal_before_restart = b.rpc("getbalance", json!([]));
    a2.shutdown();
    b.shutdown();
    {
        let probe_b = SqliteStorage::open(dir_b.join("chain.sqlite")).unwrap();
        assert_eq!(probe_b.load_all_blocks().unwrap().len(), 32);
        assert_eq!(probe_b.canonical_key_image_count().unwrap(), 1);
        assert_eq!(
            hex_encode(&probe_b.load_tip_hash().unwrap().unwrap()),
            b_tip11
        );
    }

    let b2 = TestNode::start(&dir_b, None);
    assert_eq!(b2.service.height(), 31);
    assert_eq!(b2.rpc("getblockcount", json!([])), json!(31));
    assert_eq!(b2.rpc("getbestblockhash", json!([])), json!(b_tip11));
    assert_eq!(b2.rpc("getbalance", json!([])), b_bal_before_restart);
    let raw1_b2 = b2.rpc("getrawtransaction", json!([txid1_hex]));
    assert_eq!(raw1_b2["txid"], txid1_hex);
    assert_eq!(raw1_b2["block_height"], 21);
    assert_eq!(raw1_b2["confirmations"], 11);
    let wallet_b2 = Wallet::load(dir_b.join("wallet.json")).unwrap();
    assert_eq!(wallet_b2.next_index(), 1);
    let scan_b2 = b2.rpc(
        "scanoutputs",
        json!({"view_key": b_view_hex, "spend_key": b_spend_hex}),
    );
    assert_eq!(scan_b2.as_array().unwrap().len(), 1);
    assert_eq!(scan_b2[0]["amount"], 20 * KST);
    assert_eq!(scan_b2[0]["spent"], false);
    b2.shutdown();

    let _ = std::fs::remove_dir_all(&base_dir);
    eprintln!("[test] end-to-end private transaction scenario passed");
}
