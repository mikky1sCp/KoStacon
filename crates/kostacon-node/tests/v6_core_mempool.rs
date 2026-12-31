//! v0.6.0 core acceptance tests: mempool snapshot persistence/restore
//! semantics, crash recovery filtering and Replace-By-Fee (RBF).

use kostacon_core::builder::build_coinbase_with_ephemeral;
use kostacon_core::mempool::{Mempool, MempoolConfig, MempoolSnapshot, MEMPOOL_SNAPSHOT_VERSION};
use kostacon_core::params::{
    block_subsidy, fee_tier_threshold, BLOCK_VERSION, COINBASE_MATURITY, GENESIS_TIMESTAMP,
    INITIAL_DIFFICULTY_BITS, MIN_FEE, TARGET_BLOCK_TIME_SECS,
};
use kostacon_core::types::{Block, BlockHeader};
use kostacon_crypto::Scalar;
use kostacon_test_utils::TestFixture;
use kostacon_wallet::Wallet;
use std::time::{SystemTime, UNIX_EPOCH};

fn temp_snapshot_path(tag: &str) -> std::path::PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let mut p = std::env::temp_dir();
    p.push(format!(
        "kostacon_v6_core_{tag}_{}_{nanos}.json",
        std::process::id()
    ));
    p
}

/// Add a synthetic (non-PoW) coinbase block paying `wallet` and mine enough
/// blocks for the coinbase to mature, so `wallet` has a disjoint spendable
/// output from the fixture wallet.
fn add_funded_wallet(fixture: &mut TestFixture, seed: [u8; 32], ephemeral: u64) -> Wallet {
    let mut wallet = Wallet::from_seed(seed);
    wallet.set_ring_size(8).unwrap();
    for _ in 0..3 {
        wallet.allocate_address();
    }
    let height = fixture.next_height;
    let tx = build_coinbase_with_ephemeral(
        height,
        &wallet.address_at(0),
        block_subsidy(height),
        &Scalar::from(ephemeral),
    )
    .expect("coinbase for extra wallet");
    let prev_hash = fixture.state.tip_hash;
    let mut header = BlockHeader {
        version: BLOCK_VERSION,
        height,
        prev_hash,
        merkle_root: [0u8; 32],
        timestamp: GENESIS_TIMESTAMP + height * TARGET_BLOCK_TIME_SECS,
        difficulty_bits: INITIAL_DIFFICULTY_BITS,
        nonce: 0,
        pouw_root: [0u8; 32],
    };
    header.merkle_root = kostacon_core::merkle::merkle_root(&[tx.txid()]);
    let block = Block::new(header, vec![tx]);
    fixture.state.apply_block(&block);
    fixture.blocks.push(block);
    fixture.next_height += 1;
    while fixture.next_height < height + COINBASE_MATURITY {
        fixture.mine_empty_block();
    }
    wallet
}

fn wallet_tx(
    wallet: &Wallet,
    fixture: &TestFixture,
    amount: u64,
    fee: u64,
) -> kostacon_core::types::Transaction {
    wallet
        .build_transaction(
            &fixture.blocks,
            &fixture.state,
            &fixture.recipient,
            amount,
            Some(fee),
            fixture.next_height,
        )
        .expect("wallet transaction")
}

#[test]
fn mempool_snapshot_roundtrip_preserves_order_counters_and_file_format() {
    let mut fixture = TestFixture::new();
    let wallet2 = add_funded_wallet(&mut fixture, [0x77; 32], 0x77);
    let tx_a = wallet_tx(&fixture.wallet, &fixture, 100_000_000, MIN_FEE);
    let tx_b = wallet_tx(
        &wallet2,
        &fixture,
        120_000_000,
        fee_tier_threshold(1).unwrap(),
    );
    let id_a = tx_a.txid();
    let id_b = tx_b.txid();
    let mut pool = Mempool::new();
    pool.add_at(tx_a, &fixture.state, fixture.next_height, 1_000)
        .unwrap();
    pool.add_at(tx_b, &fixture.state, fixture.next_height, 2_000)
        .unwrap();
    assert_eq!(pool.len(), 2);
    assert_eq!(
        pool.ordered_txids(),
        vec![id_b, id_a],
        "tier 1 before tier 0"
    );

    let snapshot = pool.snapshot();
    assert_eq!(snapshot.version, MEMPOOL_SNAPSHOT_VERSION);
    assert_eq!(snapshot.entries.len(), 2);
    assert_eq!(snapshot.next_seq, 2);
    assert_eq!(snapshot.entries[0].received_at, 1_000);
    assert_eq!(snapshot.entries[1].received_at, 2_000);
    assert_eq!(snapshot.entries[0].fee_tier, 0);
    assert_eq!(snapshot.entries[1].fee_tier, 1);

    let path = temp_snapshot_path("roundtrip");
    std::fs::remove_file(&path).ok();
    assert!(
        Mempool::load_from_path(&path).unwrap().is_none(),
        "missing snapshot file is Ok(None)"
    );
    pool.save_to_path(&path).unwrap();
    let mut tmp = path.as_os_str().to_os_string();
    tmp.push(".tmp");
    assert!(!std::path::PathBuf::from(tmp).exists());

    let loaded = Mempool::load_from_path(&path).unwrap().expect("snapshot");
    assert_eq!(loaded.version, MEMPOOL_SNAPSHOT_VERSION);
    assert_eq!(loaded.entries.len(), 2);

    let mut restored = Mempool::new();
    let kept = restored.restore_snapshot_at(&loaded, &fixture.state, fixture.next_height, 2_100);
    assert_eq!(kept, 2);
    assert_eq!(restored.len(), 2);
    assert_eq!(restored.ordered_txids(), vec![id_b, id_a]);
    assert_eq!(restored.fee_tier(&id_a), Some(0));
    assert_eq!(restored.fee_tier(&id_b), Some(1));
    assert_eq!(
        restored.entry_info(&id_a).unwrap().received_at,
        1_000,
        "original arrival time preserved across restart"
    );
    assert_eq!(
        restored.entry_info(&id_a).unwrap().seq,
        pool.entry_info(&id_a).unwrap().seq,
        "sequence preserved so FIFO ties remain stable"
    );
    assert_eq!(
        restored.snapshot().next_seq,
        2,
        "sequence counter preserved across restore"
    );

    // Corrupt file is an explicit error.
    std::fs::write(&path, b"{not-json").unwrap();
    let err = Mempool::load_from_path(&path).unwrap_err().to_string();
    assert!(err.contains("parse mempool snapshot"), "{err}");

    // Wrong snapshot version is an explicit error.
    let mut wrong: MempoolSnapshot = loaded.clone();
    wrong.version = MEMPOOL_SNAPSHOT_VERSION + 1;
    std::fs::write(&path, serde_json::to_vec(&wrong).unwrap()).unwrap();
    let err = Mempool::load_from_path(&path).unwrap_err().to_string();
    assert!(
        err.contains("unsupported mempool snapshot version"),
        "{err}"
    );
    std::fs::remove_file(&path).ok();
}

#[test]
fn mempool_restore_drops_expired_and_now_conflicting_transactions() {
    let mut fixture = TestFixture::new();
    let wallet2 = add_funded_wallet(&mut fixture, [0x78; 32], 0x78);
    let wallet3 = add_funded_wallet(&mut fixture, [0x79; 32], 0x79);
    let config = MempoolConfig {
        ttl_secs: 1_000,
        ..MempoolConfig::default()
    };
    let tx_old = wallet_tx(&fixture.wallet, &fixture, 100_000_000, MIN_FEE);
    let tx_new = wallet_tx(&wallet2, &fixture, 110_000_000, MIN_FEE);
    let tx_mined = wallet_tx(&wallet3, &fixture, 120_000_000, MIN_FEE);
    let old_id = tx_old.txid();
    let new_id = tx_new.txid();
    let mined_id = tx_mined.txid();
    let mut pool = Mempool::with_config(config.clone());
    pool.add_at(tx_old, &fixture.state, fixture.next_height, 10_000)
        .unwrap();
    pool.add_at(tx_new, &fixture.state, fixture.next_height, 10_500)
        .unwrap();
    pool.add_at(
        tx_mined.clone(),
        &fixture.state,
        fixture.next_height,
        10_600,
    )
    .unwrap();
    assert_eq!(pool.len(), 3);
    let snapshot = pool.snapshot();

    // Mine tx_mined while the node was "down" (or right before crash).
    fixture.mine_next_block(vec![tx_mined]);
    assert!(!fixture
        .mine_next_block(vec![])
        .transactions
        .iter()
        .any(|t| t.txid() == mined_id));

    // Restore at 11_001: tx_old (age 1001 > ttl 1000) expired, tx_new (age 501)
    // valid, tx_mined now conflicts with chain state.
    let mut restored = Mempool::with_config(config.clone());
    let kept = restored.restore_snapshot_at(&snapshot, &fixture.state, fixture.next_height, 11_001);
    assert_eq!(kept, 1);
    assert!(
        !restored.contains(&old_id),
        "TTL counted from original arrival"
    );
    assert!(restored.contains(&new_id));
    assert!(!restored.contains(&mined_id), "now-mined tx dropped");
    assert_eq!(restored.expired_total(), 1);
    assert_eq!(restored.entry_info(&new_id).unwrap().received_at, 10_500);
    let ordered = restored.transactions_in_order();
    assert_eq!(ordered.len(), 1);
    fixture.mine_next_block(ordered);

    // Boundary: exactly ttl old is retained (now - received == ttl).
    let mut boundary = Mempool::with_config(config.clone());
    let tx_b = wallet_tx(&fixture.wallet, &fixture, 100_000_000, MIN_FEE);
    let id_b = tx_b.txid();
    let mut p2 = Mempool::with_config(config.clone());
    p2.add_at(tx_b, &fixture.state, fixture.next_height, 20_000)
        .unwrap();
    let snap2 = p2.snapshot();
    assert_eq!(
        boundary.restore_snapshot_at(&snap2, &fixture.state, fixture.next_height, 21_000),
        1
    );
    assert!(boundary.contains(&id_b));
}

#[test]
fn mempool_snapshot_restore_drops_invalid_entries_and_keeps_counters() {
    let fixture = TestFixture::new();
    let tx_ok = fixture.build_transaction(100_000_000, Some(MIN_FEE));
    let tx_bad = fixture.build_transaction(120_000_000, Some(MIN_FEE));
    let ok_id = tx_ok.txid();
    let mut tampered = tx_bad.clone();
    tampered.inputs[0].signature.s[0][0] ^= 1;
    let bad_id = tampered.txid();
    let snapshot = MempoolSnapshot {
        version: MEMPOOL_SNAPSHOT_VERSION,
        next_seq: 7,
        evicted_total: 3,
        expired_total: 1,
        rbf_replacements: 2,
        replaced_by: std::collections::HashMap::new(),
        entries: vec![
            kostacon_core::mempool::MempoolSnapshotEntry {
                tx: tx_ok,
                fee_tier: 0,
                received_at: 100,
                seq: 5,
                bytes: 1,
            },
            kostacon_core::mempool::MempoolSnapshotEntry {
                tx: tampered,
                fee_tier: 0,
                received_at: 101,
                seq: 6,
                bytes: 1,
            },
        ],
    };
    let mut pool = Mempool::new();
    let kept = pool.restore_snapshot_at(&snapshot, &fixture.state, fixture.next_height, 200);
    assert_eq!(kept, 1);
    assert!(pool.contains(&ok_id));
    assert!(!pool.contains(&bad_id));
    assert_eq!(pool.rbf_replacements(), 2);
    let snap = pool.snapshot();
    assert_eq!(snap.evicted_total, 3);
    assert_eq!(snap.expired_total, 1);
    assert_eq!(snap.next_seq, 7);
}

#[test]
fn rbf_replaces_identical_inputs_only_with_strictly_higher_fee_tier() {
    let mut fixture = TestFixture::new();
    let low_fee = MIN_FEE;
    let tier1_fee = fee_tier_threshold(1).unwrap();
    let low = fixture.build_transaction(100_000_000, Some(low_fee));
    let high = fixture.build_transaction(100_000_000, Some(tier1_fee));
    let low_id = low.txid();
    let high_id = high.txid();
    assert_ne!(low_id, high_id);
    assert_eq!(low.fee_tier, 0);
    assert_eq!(high.fee_tier, 1);
    let low_images: Vec<_> = low.inputs.iter().map(|i| i.key_image).collect();
    let high_images: Vec<_> = high.inputs.iter().map(|i| i.key_image).collect();
    assert_eq!(low_images, high_images, "same real inputs spent");

    let mut pool = Mempool::new();
    pool.add_at(low, &fixture.state, fixture.next_height, 1_000)
        .unwrap();
    // Strictly higher tier replaces atomically.
    let replaced = pool
        .add_at(high, &fixture.state, fixture.next_height, 2_000)
        .unwrap();
    assert_eq!(replaced, high_id);
    assert!(!pool.contains(&low_id));
    assert!(pool.contains(&high_id));
    assert_eq!(pool.len(), 1);
    assert_eq!(pool.rbf_replacements(), 1);
    assert_eq!(pool.replaced_by(&low_id), Some(&high_id));
    assert_eq!(pool.fee_tier(&high_id), Some(1));
    assert_eq!(pool.ordered_txids(), vec![high_id]);
    assert_eq!(pool.spent_key_images().len(), high_images.len());

    // Equal or lower tier cannot replace the tier-1 entry.
    let equal_tier = fixture.build_transaction(100_000_000, Some(tier1_fee + MIN_FEE));
    assert_eq!(equal_tier.fee_tier, 1);
    let err = pool
        .add_at(equal_tier, &fixture.state, fixture.next_height, 2_100)
        .unwrap_err()
        .to_string();
    assert!(
        err.contains("RBF requires the identical input set"),
        "{err}"
    );
    let lower = fixture.build_transaction(100_000_000, Some(MIN_FEE));
    let err = pool
        .add_at(lower, &fixture.state, fixture.next_height, 2_200)
        .unwrap_err()
        .to_string();
    assert!(
        err.contains("RBF requires the identical input set"),
        "{err}"
    );
    assert_eq!(pool.len(), 1);
    assert!(pool.contains(&high_id));

    // The replacement is a normal valid mempool transaction and can be mined.
    let replacement_tx = pool.get(&high_id).unwrap().clone();
    fixture.mine_next_block(vec![replacement_tx]);
    let mut included = std::collections::HashSet::new();
    included.insert(high_id);
    pool.remove_included(&included);
    assert!(pool.is_empty());
    assert_eq!(pool.replaced_by(&low_id), Some(&high_id));

    // Snapshot preserves the RBF counter and replacement map.
    let snap = pool.snapshot();
    assert_eq!(snap.rbf_replacements, 1);
    assert_eq!(snap.replaced_by.get(&low_id), Some(&high_id));
}

#[test]
fn rbf_rejects_conflicting_input_sets() {
    let fixture = TestFixture::new();
    // Small tx spends one input; big tx spends at least the same single input
    // plus another one because the amount exceeds one coinbase.
    let small = fixture.build_transaction(100_000_000, Some(MIN_FEE));
    let big = fixture.build_transaction(6_000_000_000, Some(fee_tier_threshold(1).unwrap()));
    assert_eq!(small.inputs.len(), 1);
    assert!(big.inputs.len() >= 2, "big tx uses multiple inputs");
    let shared = small.inputs[0].key_image;
    assert!(
        big.inputs.iter().any(|i| i.key_image == shared),
        "both transactions pick the oldest/largest output"
    );

    let mut pool = Mempool::new();
    pool.add_at(small.clone(), &fixture.state, fixture.next_height, 1_000)
        .unwrap();
    let err = pool
        .add_at(big.clone(), &fixture.state, fixture.next_height, 1_100)
        .unwrap_err()
        .to_string();
    assert!(err.contains("1 conflicting tx"), "{err}");
    assert!(
        err.contains("RBF requires the identical input set"),
        "{err}"
    );
    assert!(pool.contains(&small.txid()));
    assert!(!pool.contains(&big.txid()));
}

#[test]
fn rbf_replacement_failure_leaves_original_intact() {
    let fixture = TestFixture::new();
    let low = fixture.build_transaction(100_000_000, Some(MIN_FEE));
    let low_id = low.txid();
    let mut high = fixture.build_transaction(100_000_000, Some(fee_tier_threshold(1).unwrap()));
    high.inputs[0].signature.s[0][0] ^= 1;
    let mut pool = Mempool::new();
    pool.add_at(low, &fixture.state, fixture.next_height, 1_000)
        .unwrap();
    let err = pool
        .add_at(high, &fixture.state, fixture.next_height, 1_100)
        .unwrap_err()
        .to_string();
    assert!(!err.is_empty());
    assert!(pool.contains(&low_id), "failed replacement must not evict");
    assert_eq!(pool.rbf_replacements(), 0);
    assert_eq!(pool.len(), 1);
}
