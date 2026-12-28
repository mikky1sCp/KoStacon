#![cfg(feature = "pouw")]
//! Acceptance tests for the real matmul PoUW engine.
//!
//! Run with:
//! ```text
//! cargo test --offline -p kostacon-core --no-default-features --features pouw
//! cargo test --offline -p kostacon-node --no-default-features --features pouw
//! cargo test --offline -p kostacon-node --features pouw --test pouw_feature
//! ```
//!
//! These tests exercise the engine contract, engine selection, node-level
//! mining/validation and a real two-node P2P sync over TCP.

use kostacon_core::consensus::{ConsensusEngine, PouwEngine};
use kostacon_core::params::POUW_INITIAL_DIFFICULTY_BITS;
use kostacon_core::params::POUW_MATRIX_DIM;
use kostacon_core::params::POUW_MODULUS;
use kostacon_core::types::BlockHeader;
use kostacon_net::network::{Network, NetworkConfig, NodeApi};
use kostacon_node::genesis::genesis_block;
use kostacon_node::service::{select_engine, unix_now, NodeService};
use kostacon_storage::SqliteStorage;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

fn test_dir(tag: &str) -> PathBuf {
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "kostacon_pouw_{tag}_{}_{stamp}",
        std::process::id()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn header(height: u64, timestamp: u64, bits: u32) -> BlockHeader {
    BlockHeader {
        version: kostacon_core::params::BLOCK_VERSION,
        height,
        prev_hash: [0x11; 32],
        merkle_root: [0x22; 32],
        timestamp,
        difficulty_bits: bits,
        nonce: 0,
        pouw_root: [0u8; 32],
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
        std::thread::sleep(Duration::from_millis(50));
    }
}

#[test]
fn pouw_engine_mines_verifies_and_rejects_tampered_headers() {
    let engine = PouwEngine;
    assert_eq!(engine.name(), "pouw-matmul-gf2p31m1-v3");
    assert!(engine.is_pouw());
    assert!(engine.check_supported().is_ok());
    assert_eq!(
        engine.initial_difficulty_bits(),
        POUW_INITIAL_DIFFICULTY_BITS
    );
    assert_eq!(POUW_MATRIX_DIM, 32);
    assert_eq!(POUW_MODULUS, 0x7FFF_FFFF);

    // A mined PoUW header carries the matmul root and verifies.
    let mut h = header(1, 1_767_225_601, engine.initial_difficulty_bits());
    engine.mine(&mut h).unwrap();
    assert!(engine.verify_pow(&h));
    assert_ne!(h.pouw_root, [0u8; 32]);

    // Tampering with any bound field invalidates the proof.
    for mutate in [
        (|x: &mut BlockHeader| x.height += 1) as fn(&mut BlockHeader),
        |x: &mut BlockHeader| x.prev_hash[1] ^= 1,
        |x: &mut BlockHeader| x.merkle_root[5] ^= 1,
        |x: &mut BlockHeader| x.timestamp += 1,
        |x: &mut BlockHeader| x.nonce = x.nonce.wrapping_add(1),
        |x: &mut BlockHeader| x.pouw_root[0] ^= 1,
    ] {
        let mut bad = h.clone();
        mutate(&mut bad);
        assert!(!engine.verify_pow(&bad), "tampered PoUW header accepted");
    }

    // The SHA-256 engine must never accept a PoUW header (no engine mixing).
    #[cfg(feature = "pow")]
    {
        use kostacon_core::consensus::Sha256Pow;
        assert!(!Sha256Pow.verify_pow(&h));
    }
}

#[test]
fn select_engine_returns_real_pouw_engine() {
    let engine = select_engine(Some("pouw")).unwrap();
    assert!(engine.is_pouw());
    assert_eq!(engine.name(), "pouw-matmul-gf2p31m1-v3");
    assert!(select_engine(Some("not-an-engine")).is_err());
}

#[test]
fn two_pouw_nodes_mine_validate_and_sync_over_tcp() {
    let dir_a = test_dir("sync_a");
    let dir_b = test_dir("sync_b");
    let storage_a = Arc::new(SqliteStorage::open(dir_a.join("chain.sqlite")).unwrap());
    let engine_a: Arc<dyn ConsensusEngine> = Arc::new(PouwEngine);
    let a = NodeService::open(
        storage_a,
        engine_a,
        genesis_block(),
        dir_a.clone(),
        dir_a.join("wallet.json"),
        "127.0.0.1:0".to_string(),
    )
    .unwrap();

    let api: Arc<dyn NodeApi> = a.clone();
    let net_a = Network::start(
        NetworkConfig {
            listen_addr: "127.0.0.1:0".to_string(),
            ..NetworkConfig::default()
        },
        api,
    )
    .unwrap();
    a.set_network(&net_a);
    let p2p_a = net_a.local_addr().to_string();
    a.set_listen_addr(&p2p_a);

    // Mine two real PoUW blocks on A. The second block is deliberately mined
    // through the same NodeService path used by RPC `generateblocks`.
    let (_, addr) = a.wallet_new_address().unwrap();
    let start = unix_now();
    a.mine_one_at(&addr, Some(start + 1)).unwrap();
    a.mine_one_at(&addr, Some(start + 3)).unwrap();
    assert_eq!(a.height(), 2);
    let block1 = a.get_block_by_height(1).unwrap();
    assert_ne!(block1.header.pouw_root, [0u8; 32]);
    assert!(PouwEngine.verify_pow(&block1.header));

    let storage_b = Arc::new(SqliteStorage::open(dir_b.join("chain.sqlite")).unwrap());
    let engine_b: Arc<dyn ConsensusEngine> = Arc::new(PouwEngine);
    let b = NodeService::open(
        storage_b,
        engine_b,
        genesis_block(),
        dir_b.clone(),
        dir_b.join("wallet.json"),
        "127.0.0.1:0".to_string(),
    )
    .unwrap();
    let api_b: Arc<dyn NodeApi> = b.clone();
    let net_b = Network::start(
        NetworkConfig {
            listen_addr: "127.0.0.1:0".to_string(),
            seed_peers: vec![p2p_a],
            ..NetworkConfig::default()
        },
        api_b,
    )
    .unwrap();
    b.set_network(&net_b);
    b.set_listen_addr(&net_b.local_addr().to_string());

    assert!(
        wait_for(
            || a.peer_count() == 1
                && b.peer_count() == 1
                && b.height() == 2
                && b.tip_hash() == a.tip_hash(),
            Duration::from_secs(90)
        ),
        "PoUW nodes did not sync: a_height={} b_height={} a_peers={} b_peers={}",
        a.height(),
        b.height(),
        a.peer_count(),
        b.peer_count()
    );
    assert_eq!(b.get_block_by_height(1).unwrap().header, block1.header);
    assert_eq!(b.engine_name(), PouwEngine::NAME);
    assert!(b.engine_is_pouw());
    let stats = b.p2p_node_stats();
    assert!(stats.blocks_accepted >= 2, "B accepted blocks: {stats:?}");
    assert!(
        stats.headers_validated >= 2,
        "B validated headers: {stats:?}"
    );

    net_b.shutdown();
    net_a.shutdown();
    drop(net_b);
    drop(net_a);
    let deadline = Instant::now() + Duration::from_secs(5);
    while (Arc::strong_count(&a) > 1 || Arc::strong_count(&b) > 1) && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(50));
    }
    drop(a);
    drop(b);
    let _ = std::fs::remove_dir_all(&dir_a);
    let _ = std::fs::remove_dir_all(&dir_b);
}
