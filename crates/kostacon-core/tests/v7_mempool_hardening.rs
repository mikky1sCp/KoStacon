//! v0.7.0 mempool audit regressions: atomic RBF capacity failures, bounded
//! replacement history and snapshot-version enforcement on load/restore.

use kostacon_core::mempool::{
    trim_replaced_by_history, Mempool, MempoolConfig, MempoolSnapshot, MempoolSnapshotEntry,
    MAX_RBF_HISTORY, MEMPOOL_SNAPSHOT_VERSION,
};
use kostacon_core::params::{fee_tier_threshold, MIN_FEE, MIN_RING_SIZE, TX_VERSION};
use kostacon_core::types::{
    ChainState, Commitment, OutPoint, OutputMeta, RingSignature, Transaction, TxInput, TxOutput,
};
use kostacon_crypto::hash::{compress_point, generator_g};
use kostacon_crypto::ring::{compute_key_image, sign as ring_sign};
use kostacon_crypto::{BulletproofRangeProof, RangeProofScheme, Scalar};
use std::time::{SystemTime, UNIX_EPOCH};

const RING: usize = MIN_RING_SIZE;
const INPUT_VALUE: u64 = 1_000_000_000;
const NEXT_HEIGHT: u64 = 100;

struct RingMember {
    outpoint: OutPoint,
    spend_key: Scalar,
    blind: Scalar,
    value: u64,
    stealth_pub: [u8; 32],
    commitment: Commitment,
}

/// Deterministic ring outputs in a synthetic chain state, so the regular
/// transaction validation path (including CLSAG and range proofs) is exercised
/// without any wallet or UTXO dependency.
fn ring_state() -> (ChainState, Vec<RingMember>) {
    let mut state = ChainState {
        height: NEXT_HEIGHT - 1,
        ..Default::default()
    };
    let mut members = Vec::new();
    for i in 0..RING {
        let spend_key = Scalar::from(2 + i as u64);
        let stealth_pub = compress_point(&(spend_key * generator_g()));
        let blind = Scalar::from(100 + i as u64);
        let value = INPUT_VALUE + i as u64;
        let commitment = Commitment::commit(value, &blind).unwrap();
        let outpoint = OutPoint {
            txid: [i as u8 + 1; 32],
            index: i as u32,
        };
        state.outputs.insert(
            outpoint.clone(),
            OutputMeta {
                outpoint: outpoint.clone(),
                stealth_pub,
                commitment,
                height: 1,
                coinbase: false,
                unlock_height: 0,
            },
        );
        members.push(RingMember {
            outpoint,
            spend_key,
            blind,
            value,
            stealth_pub,
            commitment,
        });
    }
    (state, members)
}

/// Build a fully valid regular confidential transaction spending
/// `members[real_index]` with the requested public fee tier and outputs.
fn build_tx(
    members: &[RingMember],
    real_index: usize,
    fee_tier: u8,
    fee: u64,
    output_amounts: &[u64],
    blinding_seed: u64,
) -> Transaction {
    let real = &members[real_index];
    assert_eq!(
        real.value,
        output_amounts.iter().sum::<u64>() + fee,
        "outputs plus fee must consume the real input"
    );
    let input_blind = Scalar::from(blinding_seed);
    let input_commitment = Commitment::commit(real.value, &input_blind).unwrap();
    let delta = input_blind - real.blind;
    let key_image = compute_key_image(&real.spend_key, &real.stealth_pub).unwrap();

    let mut outputs = Vec::new();
    let mut sum_out_blind = Scalar::ZERO;
    for (j, &amount) in output_amounts.iter().enumerate() {
        let out_blind = Scalar::from(blinding_seed + 1_000 + j as u64);
        sum_out_blind += out_blind;
        let commitment = Commitment::commit(amount, &out_blind).unwrap();
        let range_proof = BulletproofRangeProof::prove(amount, &out_blind, &commitment).unwrap();
        outputs.push(TxOutput {
            stealth_pub: compress_point(&(Scalar::from(10_000 + j as u64) * generator_g())),
            commitment,
            enc_amount: [j as u8; 8],
            range_proof,
        });
    }
    let fee_blind = input_blind - sum_out_blind;
    let fee_commitment = Commitment::commit(fee, &fee_blind).unwrap();
    let threshold = fee_tier_threshold(fee_tier).unwrap();
    let fee_offset = fee_commitment.sub_value(threshold).unwrap();
    let fee_range_proof =
        BulletproofRangeProof::prove(fee - threshold, &fee_blind, &fee_offset).unwrap();

    // Real member first, then every other member as a decoy.
    let mut ring = vec![real.outpoint.clone()];
    let mut ring_pubkeys = vec![real.stealth_pub];
    let mut ring_commitments = vec![real.commitment.to_bytes()];
    for (i, member) in members.iter().enumerate() {
        if i == real_index {
            continue;
        }
        ring.push(member.outpoint.clone());
        ring_pubkeys.push(member.stealth_pub);
        ring_commitments.push(member.commitment.to_bytes());
    }

    let mut tx = Transaction {
        version: TX_VERSION,
        coinbase_height: None,
        fee_tier,
        inputs: vec![TxInput {
            ring,
            key_image,
            commitment: input_commitment,
            signature: RingSignature {
                c1: [0u8; 32],
                d: [0u8; 32],
                s: Vec::new(),
            },
        }],
        outputs,
        fee_commitment: Some(fee_commitment),
        fee_range_proof: None,
        tx_pub_key: compress_point(&(Scalar::from(4_242u64) * generator_g())),
        coinbase_proof: None,
    };
    let sighash = tx.sighash();
    let signature = ring_sign(
        &sighash,
        &ring_pubkeys,
        &ring_commitments,
        0,
        &real.spend_key,
        &input_commitment,
        &delta,
    )
    .unwrap();
    tx.inputs[0].signature = signature;
    tx.fee_range_proof = Some(fee_range_proof);
    tx
}

fn temp_snapshot_path(tag: &str) -> std::path::PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let mut path = std::env::temp_dir();
    path.push(format!(
        "kostacon_v7_mempool_{tag}_{}_{nanos}.json",
        std::process::id()
    ));
    path
}

#[test]
fn rbf_byte_capacity_eviction_failure_keeps_original_and_mapping() {
    let (state, members) = ring_state();
    let fee0 = MIN_FEE;
    let fee1 = fee_tier_threshold(1).unwrap();
    let fee2 = fee_tier_threshold(2).unwrap();
    let old = build_tx(&members, 0, 0, fee0, &[members[0].value - fee0], 11);
    let other = build_tx(&members, 1, 2, fee2, &[members[1].value - fee2], 22);
    let split = 400_000_000;
    let replacement = build_tx(
        &members,
        0,
        1,
        fee1,
        &[split, members[0].value - fee1 - split],
        33,
    );
    let old_id = old.txid();
    let other_id = other.txid();
    let replacement_id = replacement.txid();
    let old_bytes = old.weight_bytes();
    let other_bytes = other.weight_bytes();
    let replacement_bytes = replacement.weight_bytes();
    assert!(
        replacement_bytes > old_bytes + 1,
        "two-output replacement must be larger than the original"
    );

    // Just below the bytes needed after the old entry is removed, so the
    // replacement would have to evict `other` (tier 2) to fit. The replacement
    // only pays tier 1 and therefore cannot evict it.
    let max_bytes = other_bytes + replacement_bytes - 1;
    assert!(
        old_bytes + other_bytes <= max_bytes,
        "original and other must fit before the replacement"
    );
    let mut pool = Mempool::with_config(MempoolConfig {
        max_txs: 16,
        max_bytes,
        ttl_secs: 3_600,
    });
    pool.add_at(old.clone(), &state, NEXT_HEIGHT, 10_000)
        .unwrap();
    pool.add_at(other.clone(), &state, NEXT_HEIGHT, 10_001)
        .unwrap();
    assert_eq!(pool.len(), 2);
    assert_eq!(pool.total_bytes(), old_bytes + other_bytes);

    let err = pool
        .add_at(replacement.clone(), &state, NEXT_HEIGHT, 10_002)
        .unwrap_err()
        .to_string();
    assert!(err.contains("mempool full"), "{err}");

    assert!(
        pool.contains(&old_id),
        "byte-limited RBF failure must not remove the original transaction"
    );
    assert!(pool.contains(&other_id));
    assert!(!pool.contains(&replacement_id));
    assert_eq!(pool.len(), 2);
    assert_eq!(pool.total_bytes(), old_bytes + other_bytes);
    assert_eq!(pool.rbf_replacements(), 0);
    assert_eq!(pool.replaced_by(&old_id), None);
    assert_eq!(pool.evicted_total(), 0);
    assert_eq!(pool.expired_total(), 0);
    assert_eq!(pool.spent_key_images().len(), 2);
    let snapshot = pool.snapshot();
    assert!(snapshot.replaced_by.is_empty());
    assert_eq!(snapshot.next_seq, 2);
}

#[test]
fn snapshot_version_is_enforced_on_load_restore_and_from_snapshot() {
    let (state, members) = ring_state();
    let fee = MIN_FEE;
    let tx = build_tx(&members, 0, 0, fee, &[members[0].value - fee], 44);
    let wrong_version = MEMPOOL_SNAPSHOT_VERSION + 1;
    let mut snapshot = MempoolSnapshot {
        version: wrong_version,
        next_seq: 7,
        evicted_total: 3,
        expired_total: 1,
        rbf_replacements: 2,
        replaced_by: std::collections::HashMap::new(),
        entries: vec![MempoolSnapshotEntry {
            tx: tx.clone(),
            fee_tier: 0,
            received_at: 100,
            seq: 5,
            bytes: 1,
        }],
    };
    snapshot.replaced_by.insert([1u8; 32], [2u8; 32]);

    // from_snapshot rejects the unsupported version instead of importing it.
    let pool = Mempool::from_snapshot(MempoolConfig::default(), &snapshot);
    assert!(pool.is_empty());
    let imported = pool.snapshot();
    assert_eq!(imported.version, MEMPOOL_SNAPSHOT_VERSION);
    assert_eq!(imported.next_seq, 0);
    assert_eq!(imported.evicted_total, 0);
    assert_eq!(imported.expired_total, 0);
    assert_eq!(imported.rbf_replacements, 0);
    assert!(imported.replaced_by.is_empty());

    // restore_snapshot_at rejects it and leaves the live pool untouched.
    let mut restored = Mempool::new();
    let kept = restored.restore_snapshot_at(&snapshot, &state, NEXT_HEIGHT, 200);
    assert_eq!(kept, 0);
    assert!(restored.is_empty());
    let ignored = restored.snapshot();
    assert_eq!(ignored.next_seq, 0);
    assert_eq!(ignored.evicted_total, 0);
    assert_eq!(ignored.expired_total, 0);
    assert_eq!(ignored.rbf_replacements, 0);
    assert!(ignored.replaced_by.is_empty());

    // load_from_path rejects it as an explicit error.
    let path = temp_snapshot_path("wrong_version");
    std::fs::write(&path, serde_json::to_vec(&snapshot).unwrap()).unwrap();
    let err = Mempool::load_from_path(&path).unwrap_err().to_string();
    assert!(
        err.contains("unsupported mempool snapshot version"),
        "{err}"
    );
    std::fs::remove_file(&path).ok();
}

#[test]
fn rbf_history_is_bounded_on_snapshot_restore_and_load() {
    let mut snapshot = MempoolSnapshot::default();
    let total = MAX_RBF_HISTORY + 32;
    for i in 0..total {
        let mut old = [0u8; 32];
        old[..8].copy_from_slice(&(i as u64).to_be_bytes());
        let mut new = [0xAAu8; 32];
        new[8..16].copy_from_slice(&(i as u64).to_be_bytes());
        snapshot.replaced_by.insert(old, new);
    }
    assert_eq!(snapshot.replaced_by.len(), total);
    let state = ChainState::default();

    // Kept keys are deterministic: the lexicographically largest old txids.
    let mut keys: Vec<[u8; 32]> = snapshot.replaced_by.keys().copied().collect();
    keys.sort_unstable();
    let mut kept_keys = keys.clone();
    kept_keys.reverse();
    kept_keys.truncate(MAX_RBF_HISTORY);
    let dropped_keys: Vec<[u8; 32]> = keys.into_iter().take(total - MAX_RBF_HISTORY).collect();

    let mut restored = Mempool::new();
    restored.restore_snapshot_at(&snapshot, &state, 1, 1_000);
    let restored_snap = restored.snapshot();
    assert_eq!(restored_snap.replaced_by.len(), MAX_RBF_HISTORY);
    for key in &kept_keys {
        assert!(restored.replaced_by(key).is_some());
    }
    for key in &dropped_keys {
        assert!(!restored.replaced_by(key).is_some());
    }

    let from_snapshot = Mempool::from_snapshot(MempoolConfig::default(), &snapshot);
    assert_eq!(from_snapshot.snapshot().replaced_by.len(), MAX_RBF_HISTORY);
    for key in &kept_keys {
        assert!(from_snapshot.replaced_by(key).is_some());
    }
    for key in &dropped_keys {
        assert!(from_snapshot.replaced_by(key).is_none());
    }

    // The file load path also trims oversized legacy snapshots.
    let path = temp_snapshot_path("history_bound");
    std::fs::write(&path, serde_json::to_vec(&snapshot).unwrap()).unwrap();
    let loaded = Mempool::load_from_path(&path)
        .unwrap()
        .expect("snapshot file");
    assert_eq!(loaded.replaced_by.len(), MAX_RBF_HISTORY);
    for key in &kept_keys {
        assert!(loaded.replaced_by.contains_key(key));
    }
    for key in &dropped_keys {
        assert!(!loaded.replaced_by.contains_key(key));
    }
    std::fs::remove_file(&path).ok();

    // The public helper is idempotent once the bound holds.
    let mut map = loaded.replaced_by.clone();
    trim_replaced_by_history(&mut map);
    assert_eq!(map.len(), MAX_RBF_HISTORY);
}
