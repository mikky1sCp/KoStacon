#![cfg(feature = "pouw")]
//! Acceptance tests for the feature-gated `pouw` consensus engine.
//!
//! Built and run with:
//! ```text
//! cargo test --offline -p kostacon-node --no-default-features --features pouw --test pouw_feature
//! cargo test --offline -p kostacon-core --no-default-features --features pouw
//! ```
//!
//! v0.2.0 deliberately does NOT implement Proof-of-Useful-Work (matmul PoUW).
//! The `pouw` feature selects `PouwEngine` through the same `ConsensusEngine`
//! trait used by the P2P, storage, wallet and RPC layers; every consensus
//! operation returns an explicit "not implemented in v0.2.0" error, and node
//! startup fails with that message instead of silently falling back to PoW.

use kostacon_core::consensus::{ConsensusEngine, PouwEngine, POUW_NOT_IMPLEMENTED};
use kostacon_node::genesis::genesis_block;
use kostacon_node::service::NodeService;
use kostacon_storage::SqliteStorage;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

fn test_dir(tag: &str) -> std::path::PathBuf {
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

#[test]
fn pouw_engine_reports_not_implemented_for_every_consensus_entry_point() {
    let engine = PouwEngine;
    assert_eq!(engine.name(), "pouw-matmul-placeholder-v0.2.0");
    assert!(POUW_NOT_IMPLEMENTED.contains("not implemented in v0.2.0"));

    let err = engine.check_supported().unwrap_err().to_string();
    assert!(
        err.contains("not implemented in v0.2.0"),
        "unexpected: {err}"
    );
    assert!(
        err.contains("pouw") || err.contains("proof-of-useful-work"),
        "unexpected: {err}"
    );

    // The engine must not pretend to produce PoW: verification always fails and
    // mining returns the explicit placeholder error.
    assert!(!engine.verify_pow(&genesis_block().header));
    let mut header = genesis_block().header.clone();
    let mine = engine.mine(&mut header).unwrap_err().to_string();
    assert!(
        mine.contains("not implemented in v0.2.0"),
        "unexpected: {mine}"
    );
    // Inert helpers keep the trait object usable for diagnostics.
    assert_eq!(
        engine.expected_difficulty_bits(&[genesis_block().header]),
        kostacon_core::params::INITIAL_DIFFICULTY_BITS
    );
    assert_eq!(engine.block_work(12), 1u128 << 12);
}

#[test]
fn node_service_refuses_to_start_with_pouw_engine() {
    for (tag, password) in [("plain", None), ("pw", Some("pw"))] {
        let dir = test_dir(tag);
        let storage = Arc::new(SqliteStorage::open(dir.join("chain.sqlite")).unwrap());
        let engine: Arc<dyn ConsensusEngine> = Arc::new(PouwEngine);
        let result = NodeService::open_with_wallet_password(
            storage,
            engine,
            genesis_block(),
            dir.clone(),
            dir.join("wallet.json"),
            "127.0.0.1:0".to_string(),
            password.map(str::to_string),
        );
        let err = match result {
            Ok(_) => panic!("NodeService::open must fail under the `pouw` feature"),
            Err(e) => e.to_string(),
        };
        assert!(
            err.contains("not implemented in v0.2.0"),
            "startup error must be the explicit PoUW placeholder error, got: {err}"
        );
        assert!(
            err.contains("proof-of-useful-work") || err.contains("pouw"),
            "startup error must name PoUW, got: {err}"
        );
        // No wallet file was created before the engine check failed.
        assert!(!dir.join("wallet.json").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
