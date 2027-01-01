//! End-to-end SPV test against a real full node over loopback TCP.
//!
//! The full node is a real `NodeService` + `Network` + SQLite chain; the SPV
//! client connects with the v3 P2P handshake, syncs headers only, requests one
//! inclusion proof (`GetTxProof` -> `TxProof`) and scans the confidential output
//! with the owner's view key. No full blocks are sent to the client.

use kostacon_core::consensus::{ConsensusEngine, Sha256Pow};
use kostacon_net::network::{Network, NetworkConfig, NodeApi};
use kostacon_node::genesis::genesis_block;
use kostacon_node::service::NodeService;
use kostacon_spv::SPVClient;
use kostacon_storage::SqliteStorage;
use kostacon_wallet::Wallet;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const KST: u64 = 100_000_000;

fn test_dir(tag: &str) -> PathBuf {
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir =
        std::env::temp_dir().join(format!("kostacon_spv_{tag}_{}_{stamp}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn spv_syncs_headers_fetches_proof_and_recognizes_confidential_output() {
    let dir = test_dir("full");
    let storage = Arc::new(SqliteStorage::open(dir.join("chain.sqlite")).unwrap());
    let engine: Arc<dyn ConsensusEngine> = Arc::new(Sha256Pow);
    let service = NodeService::open(
        storage,
        engine.clone(),
        genesis_block(),
        dir.clone(),
        dir.join("wallet.json"),
        "127.0.0.1:0".to_string(),
    )
    .unwrap();
    let api: Arc<dyn NodeApi> = service.clone();
    let network = Network::start(
        NetworkConfig {
            listen_addr: "127.0.0.1:0".to_string(),
            ..NetworkConfig::default()
        },
        api,
    )
    .unwrap();
    service.set_network(&network);
    let p2p_addr = network.local_addr().to_string();
    service.set_listen_addr(&p2p_addr);

    // Mine three coinbase-only blocks to the node wallet's main address.
    let (_, address) = service.wallet_new_address().unwrap();
    service.mine_blocks(&address, 3).unwrap();
    assert_eq!(service.height(), 3);
    let tip = service.get_block_by_height(3).unwrap();
    let coinbase_txid = tip.transactions[0].txid();
    let owner_wallet = Wallet::load(dir.join("wallet.json")).unwrap();
    let foreign_wallet = Wallet::from_seed([0x99; 32]);

    let mut client = SPVClient::connect(&p2p_addr, &genesis_block(), engine).unwrap();
    assert_eq!(client.peer_agent(), kostacon_node::service::AGENT);
    assert_eq!(client.height(), 0);
    let report = client.sync_headers().unwrap();
    assert_eq!(report.accepted, 3, "{report:?}");
    assert_eq!(report.from_height, 0);
    assert_eq!(report.to_height, 3);
    assert!(report.rounds >= 1);
    assert!(client.height() >= report.peer_height);
    assert_eq!(client.tip_hash(), service.tip_hash());
    assert_eq!(client.hash_at(3), Some(service.tip_hash()));
    // Header-only client: the accepted header must match the full node's.
    assert_eq!(client.header_at(3).unwrap(), &tip.header);

    // Fetch a real Merkle proof and verify it against the accepted header.
    let proof = client
        .fetch_tx_proof(&coinbase_txid)
        .unwrap()
        .expect("coinbase transaction proof");
    assert_eq!(proof.block_height, 3);
    assert_eq!(proof.block_hash, service.tip_hash());
    assert!(proof.tx.is_coinbase());
    assert!(proof.branch.len() <= 1, "single-tx block branch: {proof:?}");

    // View-key scanning recognises the coinbase output and decrypts the amount.
    let found = client.scan_transaction_view(&owner_wallet, &proof.tx, proof.block_height);
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0].amount, 50 * KST);
    assert_eq!(found[0].address_index, 0);
    assert_eq!(found[0].height, 3);
    assert!(found[0].coinbase);
    assert_eq!(found[0].spent, None);
    assert_eq!(found[0].key_image, None);
    assert_eq!(found[0].txid, hex(&coinbase_txid));

    // A foreign view key must not recognise the output.
    let none = client.scan_transaction_view(&foreign_wallet, &proof.tx, proof.block_height);
    assert!(
        none.is_empty(),
        "foreign wallet recognised output: {none:?}"
    );

    // The proof is bound to the txid and Merkle root; tampering is rejected by
    // the public verifier before scanning.
    let mut bad_proof = proof.clone();
    bad_proof.tx.outputs[0].enc_amount[0] ^= 1;
    let err = client
        .verify_tx_proof(&coinbase_txid, &bad_proof)
        .unwrap_err()
        .to_string();
    assert!(err.contains("txid mismatch"), "unexpected: {err}");

    let mut bad_root = proof.clone();
    bad_root.merkle_root[0] ^= 1;
    let err = client
        .verify_tx_proof(&coinbase_txid, &bad_root)
        .unwrap_err()
        .to_string();
    assert!(err.contains("merkle_root"), "unexpected: {err}");

    // A confirmed txid known to the full node gives a proof; an unknown txid
    // gives an explicit `None` instead of an error.
    assert!(client.fetch_tx_proof(&[0x42; 32]).unwrap().is_none());

    // v0.6.0 SPV proof cache: the proof just verified is cached under its
    // txid; re-verifying the same tuple is a cache hit and does not grow it.
    assert_eq!(client.verified_proof_count(), 1);
    client.verify_tx_proof(&coinbase_txid, &proof).unwrap();
    assert_eq!(client.verified_proof_count(), 1);
    // A cached txid paired with a tampered tx (same height/hash/root) is
    // rejected: the cache key includes the transaction's own txid.
    let err = client
        .verify_tx_proof(&coinbase_txid, &bad_proof)
        .unwrap_err()
        .to_string();
    assert!(err.contains("txid mismatch"), "unexpected: {err}");

    // v0.7.0: a tampered Merkle branch / leaf index / tx count for the
    // already-cached proof tuple (same txid, height, block hash and root) must
    // still fail. The cache is consulted only after all structural Merkle
    // checks have passed.
    let mut bad_branch = proof.clone();
    bad_branch.branch.push([0xAB; 32]);
    let err = client
        .verify_tx_proof(&coinbase_txid, &bad_branch)
        .unwrap_err()
        .to_string();
    assert!(err.contains("Merkle branch invalid"), "unexpected: {err}");
    let mut bad_leaf = proof.clone();
    bad_leaf.leaf_index = proof.leaf_index + 1;
    let err = client
        .verify_tx_proof(&coinbase_txid, &bad_leaf)
        .unwrap_err()
        .to_string();
    assert!(err.contains("Merkle branch invalid"), "unexpected: {err}");
    let mut bad_count = proof.clone();
    bad_count.tx_count = proof.tx_count + 1;
    let err = client
        .verify_tx_proof(&coinbase_txid, &bad_count)
        .unwrap_err()
        .to_string();
    assert!(err.contains("Merkle branch invalid"), "unexpected: {err}");

    // Batch verification over a second real proof (block 2 coinbase).
    let block2 = service.get_block_by_height(2).unwrap();
    let txid2 = block2.transactions[0].txid();
    let proof2 = client
        .fetch_tx_proof(&txid2)
        .unwrap()
        .expect("second coinbase proof");
    assert_eq!(client.verified_proof_count(), 2);
    client
        .verify_tx_proofs_batch(&[(coinbase_txid, proof.clone()), (txid2, proof2.clone())])
        .unwrap();
    assert_eq!(client.verified_proof_count(), 2);
    let mut bad_proof2 = proof2.clone();
    bad_proof2.tx.outputs[0].enc_amount[0] ^= 1;
    let (index, err) = client
        .verify_tx_proofs_batch(&[(txid2, bad_proof2)])
        .unwrap_err();
    assert_eq!(index, 0);
    assert!(
        err.to_string().contains("txid mismatch"),
        "unexpected: {err}"
    );

    // v0.6.0 SPV range-proof verification: the valid coinbase proof passes
    // full SPV tx validation, while a tampered range proof (ECDH metadata
    // untouched) is rejected by both validation and view-key scanning.
    kostacon_spv::validate_spv_transaction(&proof.tx, proof.block_height).unwrap();
    let mut bad_range_proof = proof.clone();
    bad_range_proof.tx.outputs[0].range_proof.a[0] ^= 1;
    let err =
        kostacon_spv::validate_spv_transaction(&bad_range_proof.tx, bad_range_proof.block_height)
            .unwrap_err()
            .to_string();
    assert!(err.contains("range proof failed"), "unexpected: {err}");
    let scanned = client.scan_transaction_view(
        &owner_wallet,
        &bad_range_proof.tx,
        bad_range_proof.block_height,
    );
    assert!(
        scanned.is_empty(),
        "invalid range proof must not yield outputs: {scanned:?}"
    );

    network.shutdown();
    drop(client);
    drop(network);
    let deadline = Instant::now() + Duration::from_secs(5);
    while Arc::strong_count(&service) > 1 && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(50));
    }
    drop(service);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn spv_validation_rejects_duplicate_ring_outpoints_without_a_utxo_set() {
    let dir = test_dir("duplicate_ring");
    let storage = Arc::new(SqliteStorage::open(dir.join("chain.sqlite")).unwrap());
    let engine: Arc<dyn ConsensusEngine> = Arc::new(Sha256Pow);
    let service = NodeService::open(
        storage,
        engine,
        genesis_block(),
        dir.clone(),
        dir.join("wallet.json"),
        "127.0.0.1:0".to_string(),
    )
    .unwrap();
    let (_, address) = service.wallet_new_address().unwrap();
    // Enough blocks that at least eight coinbases are mature for the ring.
    service.mine_blocks(&address, 20).unwrap();
    let tx = service
        .wallet_build_transaction(&address, 1_000_000, None)
        .unwrap();
    assert!(tx.inputs[0].ring.len() >= 2);
    // The valid transaction passes SPV validation without any UTXO set.
    kostacon_spv::validate_spv_transaction(&tx, service.height() + 1).unwrap();

    // Repeating a ring outpoint is rejected structurally, before any chain
    // lookup or CLSAG verification.
    let mut duplicate = tx.clone();
    duplicate.inputs[0].ring[1] = duplicate.inputs[0].ring[0].clone();
    let err = kostacon_spv::validate_spv_transaction(&duplicate, service.height() + 1)
        .unwrap_err()
        .to_string();
    assert!(err.contains("duplicate ring member"), "unexpected: {err}");

    drop(service);
    let _ = std::fs::remove_dir_all(&dir);
}

fn hex(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        out.push(HEX[(b >> 4) as usize] as char);
        out.push(HEX[(b & 0x0f) as usize] as char);
    }
    out
}
