#![cfg(feature = "pow")]
//! v0.6.0 node-level acceptance tests (real TCP P2P, HTTP JSON-RPC, SQLite):
//!
//! * watch-only wallet over RPC (`createwatchwallet`, `watchonlyaddaddress`,
//!   `watchonlyoutputs`, `watchonlybalance`, `watchonlysend`) including
//!   per-index subaddress view keys and non-persistence across restart;
//! * persistent mempool across restarts, mined cleanup, TTL expiry and corrupt
//!   snapshot recovery after a simulated crash;
//! * peer reputation / ban persistence across restart;
//! * network partition and healing between independently mined forks;
//! * cover-traffic indistinguishability from a normal wallet self-transfer.

use kostacon_core::consensus::{ConsensusEngine, Sha256Pow};
use kostacon_crypto::keys::encode_secret;
use kostacon_net::network::{Network, NetworkConfig, NodeApi};
use kostacon_node::genesis::genesis_block;
use kostacon_node::rpc_backend::NodeRpcBackend;
use kostacon_node::service::NodeService;
use kostacon_rpc::{call_http_with_token, RpcConfig, RpcServer};
use kostacon_storage::SqliteStorage;
use kostacon_wallet::Wallet;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const KST: u64 = 100_000_000;

struct TestNode {
    service: Arc<NodeService>,
    rpc: RpcServer,
    network: Option<Arc<Network>>,
    url: String,
    p2p_addr: String,
}

impl TestNode {
    fn start(data_dir: &Path) -> Self {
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
        let rpc = RpcServer::start_with_config("127.0.0.1:0", backend, RpcConfig::default())
            .expect("start RPC");
        let url = rpc.url();
        let api: Arc<dyn NodeApi> = service.clone();
        let network = Network::start(
            NetworkConfig {
                listen_addr: "127.0.0.1:0".to_string(),
                seed_peers: Vec::new(),
                ..NetworkConfig::default()
            },
            api,
        )
        .expect("start P2P");
        let p2p_addr = network.local_addr().to_string();
        service.set_network(&network);
        service.set_listen_addr(&p2p_addr);
        Self {
            service,
            rpc,
            network: Some(network),
            url,
            p2p_addr,
        }
    }

    fn call(&self, method: &str, params: Value) -> Result<Value, String> {
        call_http_with_token(&self.url, method, params, None)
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
        std::env::temp_dir().join(format!("kostacon_v6_{tag}_{}_{stamp}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn view_key_for(wallet_path: &Path, index: u32) -> String {
    let wallet = Wallet::load(wallet_path).expect("load node wallet");
    let (view_secret, _) = wallet.secrets_at(index);
    encode_secret(&view_secret)
}

// ======================================================================
// 1. Watch-only wallet over RPC (per-index view keys)
// ======================================================================
#[test]
fn watch_only_rpc_scans_balances_multi_address_and_refuses_spend() {
    let dir = test_dir("watchonly");
    let node = TestNode::start(&dir);
    let main = node
        .rpc("getnewaddress", json!([]))
        .as_str()
        .unwrap()
        .to_string();
    let sub = node
        .rpc("getnewaddress", json!([]))
        .as_str()
        .unwrap()
        .to_string();
    assert!(main.starts_with("kst1"));
    assert!(sub.starts_with("ksub1"));

    // v0.6.0 default ring 16; 20 blocks give 11 mature coinbases at next
    // height 21, enough to build the spending transactions below.
    assert_eq!(
        node.rpc("generateblocks", json!([20]))
            .as_array()
            .unwrap()
            .len(),
        20
    );
    let wallet_path = dir.join("wallet.json");
    let view0 = view_key_for(&wallet_path, 0);
    let view1 = view_key_for(&wallet_path, 1);
    assert_ne!(view0, view1, "per-index derived view keys are independent");

    // No watch-only wallet before creation.
    let err = node.call("watchonlyoutputs", json!([])).unwrap_err();
    assert!(err.contains("no watch-only wallet"), "{err}");

    // Wrong view key for the main address is rejected explicitly.
    let err = node
        .call(
            "createwatchwallet",
            json!({"view_key": view1, "address": main}),
        )
        .unwrap_err();
    assert!(err.contains("view key does not correspond"), "{err}");

    // Create from the main address's view key (both object and positional
    // forms are supported by v4).
    let created = node.rpc(
        "createwatchwallet",
        json!({"view_key": view0, "address": main}),
    );
    assert_eq!(created["created"], true);
    assert_eq!(created["can_spend"], false);
    assert_eq!(created["can_scan"], true);
    assert_eq!(created["address"], main);
    assert!(node.service.watch_only_exists());

    // The subaddress has its own view key: adding it with the main view key
    // through the shared-key path fails, while watchonlyaddaddress with the
    // matching key succeeds.
    assert!(node
        .call("watchonlyaddaddress", json!([view0, sub]))
        .is_err());
    let added = node.rpc(
        "watchonlyaddaddress",
        json!({"view_key": view1, "address": sub}),
    );
    assert_eq!(added["added"], true);
    assert_eq!(added["can_spend"], false);
    assert_eq!(added["address"], sub);

    // Scan recognizes all 11 mature coinbases with the regular balance shape.
    let scanned = node.rpc("watchonlyoutputs", json!([]));
    assert_eq!(scanned["can_spend"], false);
    assert_eq!(scanned["next_height"], 21);
    let outputs = scanned["outputs"].as_array().unwrap();
    assert_eq!(outputs.len(), 20, "all coinbase outputs recognised");
    let coinbase_sum: u64 = outputs.iter().map(|o| o["amount"].as_u64().unwrap()).sum();
    assert_eq!(coinbase_sum, 20 * 50 * KST);
    let bal = node.rpc("watchonlybalance", json!([]));
    let node_bal = node.rpc("getbalance", json!([]));
    assert_eq!(bal["can_spend"], false);
    assert_eq!(bal["spent"], 0);
    assert_eq!(bal["total"], node_bal["total"]);
    assert_eq!(bal["available"], node_bal["available"]);
    assert_eq!(bal["immature"], node_bal["immature"]);
    assert_eq!(bal["available"], 11 * 50 * KST);

    // Pay 5 KST to the watched subaddress, mine, and rescan: the watch-only
    // wallet recognises the output at address_index 1.
    let txid = node
        .rpc("sendtransaction", json!({"to": sub, "amount": 5 * KST}))
        .as_str()
        .unwrap()
        .to_string();
    assert_eq!(
        node.rpc("generateblocks", json!([1]))
            .as_array()
            .unwrap()
            .len(),
        1
    );
    let scanned = node.rpc("watchonlyoutputs", json!([]));
    let outputs = scanned["outputs"].as_array().unwrap();
    let found = outputs
        .iter()
        .find(|o| o["txid"] == json!(txid) && o["address_index"] == json!(1))
        .expect("watch-only wallet must recognise payment to watched subaddress");
    assert_eq!(found["amount"], 5 * KST);
    assert_eq!(found["spent"], Value::Null);
    let bal_after = node.rpc("watchonlybalance", json!([]));
    let node_bal_after = node.rpc("getbalance", json!([]));
    // A watch-only wallet has no key images, so it cannot detect spends: its
    // gross total/unspent-view equals the spending wallet's unspent balance
    // plus the value of previously spent owned outputs (`spent`).
    let spent = node_bal_after["spent"].as_u64().unwrap();
    assert!(spent >= 50 * KST, "one coinbase input spent: {spent}");
    assert_eq!(
        bal_after["total"].as_u64().unwrap(),
        node_bal_after["total"].as_u64().unwrap() + spent
    );
    assert_eq!(
        bal_after["available"].as_u64().unwrap(),
        node_bal_after["available"].as_u64().unwrap() + spent
    );

    // watchonlysend can never sign/spend.
    let err = node
        .call("watchonlysend", json!({"to": main, "amount": KST}))
        .unwrap_err();
    assert!(err.contains("spend") || err.contains("watch-only"), "{err}");

    // Watch-only state is in-memory only: a restart does not persist it.
    node.shutdown();
    let restarted = TestNode::start(&dir);
    assert!(!restarted.service.watch_only_exists());
    let err = restarted.call("watchonlybalance", json!([])).unwrap_err();
    assert!(err.contains("no watch-only wallet"), "{err}");
    // The chain and regular wallet survived the restart.
    assert_eq!(restarted.rpc("getblockcount", json!([])), 21);
    assert_eq!(
        restarted.rpc("getbalance", json!([]))["available"],
        node_bal_after["available"]
    );
    restarted.shutdown();
    let _ = std::fs::remove_dir_all(&dir);
}

// ======================================================================
// 2. Persistent mempool, crash recovery and TTL cleanup
// ======================================================================
#[test]
fn mempool_survives_restart_and_recovers_from_expired_or_corrupt_snapshot() {
    let dir = test_dir("mempool");
    let node = TestNode::start(&dir);
    let main = node
        .rpc("getnewaddress", json!([]))
        .as_str()
        .unwrap()
        .to_string();
    let recipient = node
        .rpc("getnewaddress", json!([]))
        .as_str()
        .unwrap()
        .to_string();
    node.rpc("generateblocks", json!([20]));
    let txid = node
        .rpc("sendtransaction", json!({"to": recipient, "amount": KST}))
        .as_str()
        .unwrap()
        .to_string();
    assert_eq!(node.rpc("getrawmempool", json!([]))["txids"], json!([txid]));
    let tier = node.rpc("getrawmempool", json!([]))["entries"][0]["fee_tier"].clone();
    let received_at = node.rpc("getrawmempool", json!([]))["entries"][0]["received_at"].clone();
    node.shutdown();

    // Restart: the pending transaction is restored with arrival order and
    // original receipt time, and can still be mined.
    let node = TestNode::start(&dir);
    let pool = node.rpc("getrawmempool", json!([]));
    assert_eq!(pool["size"], 1, "{pool}");
    assert_eq!(pool["txids"], json!([txid]));
    assert_eq!(pool["entries"][0]["fee_tier"], tier);
    assert_eq!(pool["entries"][0]["received_at"], received_at);
    assert_eq!(
        node.rpc("generateblocks", json!([1]))
            .as_array()
            .unwrap()
            .len(),
        1
    );
    assert_eq!(node.rpc("getrawmempool", json!([]))["size"], 0);
    let height = node.rpc("getblockcount", json!([]));
    let tip = node.rpc("getbestblockhash", json!([]));
    node.shutdown();

    // Mining persisted the emptied mempool: restart stays empty.
    let node = TestNode::start(&dir);
    assert_eq!(node.rpc("getrawmempool", json!([]))["size"], 0);
    assert_eq!(node.rpc("getblockcount", json!([])), height);
    assert_eq!(node.rpc("getbestblockhash", json!([])), tip);

    // Submit a new pending tx, then simulate an expired snapshot entry by
    // rewriting its persisted arrival time while the node is down.
    let tx_expired = node
        .rpc(
            "sendtransaction",
            json!({"to": recipient, "amount": 2 * KST}),
        )
        .as_str()
        .unwrap()
        .to_string();
    assert_eq!(
        node.rpc("getrawmempool", json!([]))["txids"],
        json!([tx_expired])
    );
    node.shutdown();
    {
        let conn = rusqlite::Connection::open(dir.join("chain.sqlite")).unwrap();
        let changed = conn
            .execute("UPDATE mempool SET received_at = 0", [])
            .unwrap();
        assert_eq!(changed, 1);
    }
    let node = TestNode::start(&dir);
    assert_eq!(
        node.rpc("getrawmempool", json!([]))["size"],
        0,
        "expired snapshot entry must be dropped on restore"
    );
    assert_eq!(node.rpc("getblockcount", json!([])), height);

    // Submit another pending tx, then corrupt its persisted transaction blob
    // (simulated crash/partial write). The node must still open with the
    // chain intact and an empty mempool.
    let tx_corrupt = node
        .rpc(
            "sendtransaction",
            json!({"to": recipient, "amount": 3 * KST}),
        )
        .as_str()
        .unwrap()
        .to_string();
    assert_eq!(
        node.rpc("getrawmempool", json!([]))["txids"],
        json!([tx_corrupt])
    );
    node.shutdown();
    {
        let conn = rusqlite::Connection::open(dir.join("chain.sqlite")).unwrap();
        let changed = conn.execute("UPDATE mempool SET data = X'7B'", []).unwrap();
        assert_eq!(changed, 1);
    }
    let node = TestNode::start(&dir);
    assert_eq!(node.rpc("getrawmempool", json!([]))["size"], 0);
    assert_eq!(node.rpc("getblockcount", json!([])), height);
    assert_eq!(node.rpc("getbestblockhash", json!([])), tip);
    // The recovered node is fully functional and can accept new transactions.
    let tx_after = node
        .rpc("sendtransaction", json!({"to": main, "amount": KST}))
        .as_str()
        .unwrap()
        .to_string();
    assert_eq!(
        node.rpc("getrawmempool", json!([]))["txids"],
        json!([tx_after])
    );
    assert_eq!(
        node.rpc("generateblocks", json!([1]))
            .as_array()
            .unwrap()
            .len(),
        1
    );
    node.shutdown();
    let _ = std::fs::remove_dir_all(&dir);
}

// ======================================================================
// 3. Peer scoring / ban persistence across restart
// ======================================================================
#[test]
fn peer_bans_and_scores_persist_across_restart() {
    let dir = test_dir("peer_scores");
    let node = TestNode::start(&dir);
    let banned_addr = "203.0.113.50:4444";
    let banned = node.rpc("banpeer", json!({"address": banned_addr, "seconds": 3600}));
    assert_eq!(banned["addr"], banned_addr);
    assert!(banned["score"].as_i64().unwrap() <= 0);
    let banned_until = banned["banned_until"].as_u64().unwrap();
    assert!(banned_until > 0);
    assert!(node
        .service
        .network_handle()
        .unwrap()
        .is_peer_banned(banned_addr));

    let scores = node.rpc("getpeerscores", json!([]));
    let list = scores.as_array().unwrap();
    assert_eq!(list.len(), 1);
    assert_eq!(list[0]["addr"], banned_addr);
    assert_eq!(list[0]["score"], banned["score"]);
    assert_eq!(list[0]["events"], banned["events"]);
    assert_eq!(list[0]["banned_until"], banned["banned_until"]);
    node.shutdown();

    // Reputation is persisted in schema v4 `peer_scores` and restored before
    // the network starts accepting connections.
    let node = TestNode::start(&dir);
    assert!(node
        .service
        .network_handle()
        .unwrap()
        .is_peer_banned(banned_addr));
    let scores = node.rpc("getpeerscores", json!([]));
    let list = scores.as_array().unwrap();
    assert!(list.iter().any(|r| {
        r["addr"] == banned_addr
            && r["banned_until"] == banned["banned_until"]
            && r["score"] == banned["score"]
    }));
    // An unbanned address is unaffected.
    let other = node.service.network_handle().unwrap();
    assert!(!other.is_peer_banned("203.0.113.99:1"));
    node.shutdown();
    let _ = std::fs::remove_dir_all(&dir);
}

// ======================================================================
// 4. Network partition and healing
// ======================================================================
#[test]
fn partitioned_nodes_heal_to_the_heaviest_chain_and_resume_sync() {
    let dir_a = test_dir("part_a");
    let dir_b = test_dir("part_b");
    let a = TestNode::start(&dir_a);
    let b = TestNode::start(&dir_b);
    assert_eq!(a.service.peer_count(), 0);
    assert_eq!(b.service.peer_count(), 0);

    // Isolated forks with different accumulated work.
    let addr_a = a
        .rpc("getnewaddress", json!([]))
        .as_str()
        .unwrap()
        .to_string();
    let addr_b = b
        .rpc("getnewaddress", json!([]))
        .as_str()
        .unwrap()
        .to_string();
    a.rpc("generateblocks", json!([18]));
    b.rpc("generateblocks", json!([2]));
    let a_tip = a.rpc("getbestblockhash", json!([]));
    let b_tip_before = b.rpc("getbestblockhash", json!([]));
    assert_ne!(a_tip, b_tip_before);
    assert_eq!(a.service.height(), 18);
    assert_eq!(b.service.height(), 2);

    // Heal the partition: both sides learn each other as a peer and exchange
    // headers/blocks. B's shorter fork must reorganize onto A's chain.
    assert_eq!(
        a.network
            .as_ref()
            .unwrap()
            .add_peer_candidates(vec![b.p2p_addr.clone()]),
        1
    );
    assert_eq!(
        b.network
            .as_ref()
            .unwrap()
            .add_peer_candidates(vec![a.p2p_addr.clone()]),
        1
    );
    assert!(
        wait_for(
            || a.service.peer_count() >= 1 && b.service.peer_count() >= 1,
            Duration::from_secs(20)
        ),
        "nodes did not connect after healing: a={} b={}",
        a.service.peer_count(),
        b.service.peer_count()
    );
    assert!(
        wait_for(
            || b.rpc("getbestblockhash", json!([])) == a_tip,
            Duration::from_secs(90)
        ),
        "B did not converge to A's heavier chain: height={} tip={} expected={}",
        b.service.height(),
        b.rpc("getbestblockhash", json!([])),
        a_tip
    );
    assert_eq!(a.rpc("getbestblockhash", json!([])), a_tip);
    assert_eq!(b.rpc("getblockcount", json!([])), 18);
    // B's orphaned fork blocks are retained as a non-canonical side branch.
    assert!(
        b.service.known_block_count() > 19,
        "expected orphaned blocks retained: known={}",
        b.service.known_block_count()
    );
    assert!(b.service.side_tip_count() >= 1);
    // On the healed chain B's fork-only coinbases are orphaned: A's address
    // owns the mature outputs, B's fork coinbases are not spendable.
    assert!(b.rpc("getbalance", json!([]))["total"] == json!(0));

    // Transactions and new blocks flow normally after healing: A pays B's
    // address, B sees it in the mempool, A mines, B syncs and sees maturity.
    let txid = a
        .rpc("sendtransaction", json!({"to": addr_b, "amount": KST}))
        .as_str()
        .unwrap()
        .to_string();
    assert!(
        wait_for(
            || b.rpc("getrawmempool", json!([]))["txids"] == json!([txid]),
            Duration::from_secs(30)
        ),
        "transaction did not propagate after healing: {}",
        b.rpc("getrawmempool", json!([]))
    );
    assert!(addr_a.starts_with("kst1"));
    a.rpc("generateblocks", json!([10]));
    assert!(
        wait_for(
            || b.rpc("getblockcount", json!([])) == json!(28),
            Duration::from_secs(60)
        ),
        "B did not sync post-healing blocks: height={}",
        b.service.height()
    );
    assert_eq!(b.rpc("getrawmempool", json!([]))["size"], 0);
    assert_eq!(b.rpc("getbalance", json!([]))["available"], KST);
    assert_eq!(
        b.rpc("getbestblockhash", json!([])),
        a.rpc("getbestblockhash", json!([]))
    );

    b.shutdown();
    a.shutdown();
    let _ = std::fs::remove_dir_all(&dir_a);
    let _ = std::fs::remove_dir_all(&dir_b);
}

// ======================================================================
// 5. Cover-traffic indistinguishability (feature: cover_traffic)
// ======================================================================
#[cfg(feature = "cover_traffic")]
fn json_keys(v: &Value) -> Vec<String> {
    let mut keys: Vec<String> = v
        .as_object()
        .expect("JSON object")
        .keys()
        .cloned()
        .collect();
    keys.sort();
    keys
}

#[cfg(feature = "cover_traffic")]
#[test]
fn cover_traffic_is_indistinguishable_from_wallet_self_transfer() {
    use kostacon_core::params::{MIN_FEE, TX_VERSION};
    use kostacon_crypto::hash::hex_decode_32;
    let dir = test_dir("cover_indist");
    let node = TestNode::start(&dir);
    let main = node
        .rpc("getnewaddress", json!([]))
        .as_str()
        .unwrap()
        .to_string();
    // 30 blocks with the v0.6.0 default ring 16.
    node.rpc("generateblocks", json!([30]));

    // Ordinary user self-transfer of the same 1 KST amount, tier 0.
    let normal_id = node
        .rpc(
            "sendtransaction",
            json!({"to": main, "amount": 100_000_000, "fee": MIN_FEE}),
        )
        .as_str()
        .unwrap()
        .to_string();
    let normal_txid = hex_decode_32(&normal_id).unwrap();
    let (normal_tx, confirmed, _) = node.service.find_transaction(&normal_txid).unwrap();
    assert!(confirmed.is_none());
    // Mine it so the cover tick spends a distinct real input.
    node.rpc("generateblocks", json!([1]));

    let cover_id = node
        .service
        .emit_cover_traffic()
        .unwrap()
        .expect("cover traffic emitted");
    let (cover_tx, confirmed, _) = node.service.find_transaction(&cover_id).unwrap();
    assert!(confirmed.is_none());
    assert_eq!(node.service.cover_traffic_stats(), (1, 0));

    // Identical consensus-visible shape: version, fee tier, input/output
    // counts, ring size, signature width, confidential fee fields, no
    // coinbase markers, identical wire weight.
    for tx in [&normal_tx, &cover_tx] {
        assert_eq!(tx.version, TX_VERSION);
        assert_eq!(tx.fee_tier, 0);
        assert!(!tx.is_coinbase());
        assert!(tx.coinbase_height.is_none());
        assert!(tx.coinbase_proof.is_none());
        assert!(tx.fee_commitment.is_some());
        assert!(tx.fee_range_proof.is_some());
        assert_eq!(tx.inputs.len(), 1);
        assert_eq!(tx.inputs[0].ring.len(), 16);
        assert_eq!(tx.inputs[0].signature.s.len(), 16);
        assert_eq!(tx.outputs.len(), 2);
    }
    assert_eq!(normal_tx.weight_bytes(), cover_tx.weight_bytes());

    // Same JSON schema at every level, and no cover-specific metadata field.
    let normal_json = serde_json::to_value(&normal_tx).unwrap();
    let cover_json = serde_json::to_value(&cover_tx).unwrap();
    assert_eq!(json_keys(&normal_json), json_keys(&cover_json));
    assert_eq!(
        json_keys(&normal_json["inputs"][0]),
        json_keys(&cover_json["inputs"][0])
    );
    assert_eq!(
        json_keys(&normal_json["inputs"][0]["signature"]),
        json_keys(&cover_json["inputs"][0]["signature"])
    );
    assert_eq!(
        json_keys(&normal_json["outputs"][0]),
        json_keys(&cover_json["outputs"][0])
    );
    assert_eq!(
        json_keys(&normal_json["outputs"][1]),
        json_keys(&cover_json["outputs"][1])
    );
    let cover_text = serde_json::to_string(&cover_json).unwrap();
    assert!(!cover_text.contains("cover"));
    assert!(!normal_json.to_string().contains("cover"));
    assert_ne!(normal_tx.txid(), cover_tx.txid());
    assert_ne!(
        normal_tx.inputs[0].ring, cover_tx.inputs[0].ring,
        "rings are independently randomized"
    );
    // Both are accepted into the same mempool as ordinary transactions.
    assert_eq!(node.service.mempool_len(), 1);
    assert!(node.service.mempool_txids().contains(&cover_id));
    node.shutdown();
    let _ = std::fs::remove_dir_all(&dir);
}

/// Two-sample Kolmogorov-Smirnov helper for the cover-traffic distribution
/// comparison (two-sided, asymptotic p-value corrected for finite samples).
#[cfg(feature = "cover_traffic")]
fn two_sample_ks(mut a: Vec<f64>, mut b: Vec<f64>) -> (f64, f64) {
    use kostacon_wallet::decoy::kolmogorov_sf;
    a.sort_by(|x, y| x.partial_cmp(y).unwrap());
    b.sort_by(|x, y| x.partial_cmp(y).unwrap());
    let (na, nb) = (a.len() as f64, b.len() as f64);
    let (mut ia, mut ib) = (0usize, 0usize);
    let mut d = 0.0f64;
    while ia < a.len() || ib < b.len() {
        let next = match (a.get(ia), b.get(ib)) {
            (Some(x), Some(y)) => x.min(*y),
            (Some(x), None) => *x,
            (None, Some(y)) => *y,
            (None, None) => break,
        };
        while ia < a.len() && a[ia] <= next {
            ia += 1;
        }
        while ib < b.len() && b[ib] <= next {
            ib += 1;
        }
        d = d.max((ia as f64 / na - ib as f64 / nb).abs());
    }
    let ne = (na * nb / (na + nb)).sqrt();
    let p = kolmogorov_sf((ne + 0.12 + 0.11 / ne) * d);
    (d, p)
}

/// v0.6.0 statistical cover-traffic test: 16 cover self-transfers and 16
/// ordinary wallet self-transfers, interleaved on the same chain, must have
/// statistically indistinguishable ring-age distributions and identical
/// consensus-visible shape (ring size, transaction weight, output count).
#[cfg(feature = "cover_traffic")]
#[test]
fn cover_traffic_distribution_matches_real_self_transfers() {
    use kostacon_core::params::MIN_FEE;
    use kostacon_crypto::hash::hex_decode_32;
    use kostacon_node::service::COVER_TRAFFIC_AMOUNT;

    let dir = test_dir("cover_stats");
    let node = TestNode::start(&dir);
    let main = node
        .rpc("getnewaddress", json!([]))
        .as_str()
        .unwrap()
        .to_string();
    node.rpc("generateblocks", json!([30]));

    // Configurable value: default 1 KST, settable per service; reset before
    // the interleaved emission loop so both classes use the same parameters.
    assert_eq!(node.service.cover_traffic_amount(), COVER_TRAFFIC_AMOUNT);
    node.service.set_cover_traffic_amount(2 * KST);
    assert_eq!(node.service.cover_traffic_amount(), 2 * KST);
    node.service.set_cover_traffic_amount(COVER_TRAFFIC_AMOUNT);

    const ROUNDS: usize = 16;
    let mut cover_ages: Vec<f64> = Vec::new();
    let mut normal_ages: Vec<f64> = Vec::new();
    let mut cover_weights: Vec<f64> = Vec::new();
    let mut normal_weights: Vec<f64> = Vec::new();
    let mut cover_rings: Vec<usize> = Vec::new();
    let mut normal_rings: Vec<usize> = Vec::new();

    for _ in 0..ROUNDS {
        // Ordinary user self-transfer.
        let normal = node
            .rpc(
                "sendtransaction",
                json!({"to": main, "amount": 100_000_000, "fee": MIN_FEE}),
            )
            .as_str()
            .unwrap()
            .to_string();
        let normal_txid = hex_decode_32(&normal).unwrap();
        let (tx, _, _) = node.service.find_transaction(&normal_txid).unwrap();
        let next_height = node.service.height() + 1;
        for input in &tx.inputs {
            normal_rings.push(input.ring.len());
        }
        for input_ages in node.service.ring_member_ages(&tx, next_height).unwrap() {
            for age in input_ages.into_iter().flatten() {
                normal_ages.push(age as f64);
            }
        }
        normal_weights.push(tx.weight_bytes() as f64);
        node.rpc("generateblocks", json!([1]));

        // Cover self-transfer through the public emitter.
        let cover_txid = node
            .service
            .emit_cover_traffic()
            .unwrap()
            .expect("cover traffic emitted");
        let (tx, _, _) = node.service.find_transaction(&cover_txid).unwrap();
        let next_height = node.service.height() + 1;
        for input in &tx.inputs {
            cover_rings.push(input.ring.len());
        }
        for input_ages in node.service.ring_member_ages(&tx, next_height).unwrap() {
            for age in input_ages.into_iter().flatten() {
                cover_ages.push(age as f64);
            }
        }
        cover_weights.push(tx.weight_bytes() as f64);
        node.rpc("generateblocks", json!([1]));
    }

    assert_eq!(cover_rings.len(), ROUNDS);
    assert_eq!(normal_rings.len(), ROUNDS);
    assert_eq!(cover_rings, normal_rings, "ring-size distributions differ");
    assert_eq!(
        cover_weights, normal_weights,
        "wire-weight distributions differ"
    );
    assert!(cover_rings.iter().all(|&n| n == 16));
    assert_eq!(node.service.cover_traffic_stats(), (ROUNDS as u64, 0));
    assert!(cover_ages.len() >= ROUNDS * 16);
    assert_eq!(cover_ages.len(), normal_ages.len());

    let (d, p) = two_sample_ks(cover_ages.clone(), normal_ages.clone());
    let mean = |xs: &[f64]| xs.iter().sum::<f64>() / xs.len() as f64;
    eprintln!(
        "cover vs real self-transfers: n={} ring members each, mean_age cover={:.2} normal={:.2}, KS D={:.4} p={:.4}",
        cover_ages.len(),
        mean(&cover_ages),
        mean(&normal_ages),
        d,
        p
    );
    // Two-sample KS over 256 pooled ring members. With identical policies the
    // p-value is approximately uniform, so require p > 1e-4 (0.01% false
    // rejection per run) rather than a looser exploratory threshold; this
    // keeps the nightly/all-features run deterministic in practice while still
    // rejecting the large shifts seen for genuinely different distributions.
    assert!(
        p > 0.0001,
        "cover-traffic ring ages are distinguishable from real self-transfers (KS D={d}, p={p})"
    );
    node.shutdown();
    let _ = std::fs::remove_dir_all(&dir);
}

#[cfg(feature = "cover_traffic")]
#[test]
fn two_sample_ks_detects_shifted_age_distributions() {
    let a: Vec<f64> = (0..200).map(|i| (i % 40) as f64).collect();
    let b: Vec<f64> = (0..200).map(|i| 30.0 + (i % 40) as f64).collect();
    let (d_same, p_same) = two_sample_ks(a.clone(), a.clone());
    assert_eq!(d_same, 0.0);
    assert!(p_same > 0.99);
    let (d_shift, p_shift) = two_sample_ks(a, b);
    assert!(d_shift > 0.7, "D={d_shift}");
    assert!(p_shift < 1e-6, "p={p_shift}");
}
