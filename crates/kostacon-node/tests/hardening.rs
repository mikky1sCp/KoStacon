//! v0.4.0 regression and security hardening tests built on `kostacon-test-utils`.

use kostacon_core::consensus::{ConsensusEngine, Sha256Pow};
use kostacon_core::mempool::Mempool;
use kostacon_core::params::{MIN_FEE, TX_VERSION};
use kostacon_core::types::ChainState;
use kostacon_core::validation::{validate_block, validate_regular_transaction};
use kostacon_crypto::commitment::Commitment;
use kostacon_test_utils::TestFixture;
use std::collections::HashSet;

fn validate(tx: &kostacon_core::Transaction, fixture: &TestFixture) -> Result<(), String> {
    validate_regular_transaction(
        tx,
        &fixture.state,
        &HashSet::new(),
        &HashSet::new(),
        fixture.next_height,
    )
    .map_err(|e| e.to_string())
}

#[test]
fn fixture_transaction_is_valid_and_ring_policy_edges_are_rejected() {
    let fixture = TestFixture::new();
    let tx = fixture.build_transaction(100_000_000, Some(MIN_FEE));
    assert!(validate(&tx, &fixture).is_ok());
    assert_eq!(tx.inputs[0].ring.len(), 8);

    // Duplicate ring members are rejected before signature verification.
    let mut duplicate = tx.clone();
    duplicate.inputs[0].ring[1] = duplicate.inputs[0].ring[0].clone();
    let err = validate(&duplicate, &fixture).unwrap_err();
    assert!(err.contains("duplicate ring member"), "{err}");

    // Ring of one and ring of 32 are outside consensus policy (8..=16).
    for size in [1usize, 32] {
        let mut bad = tx.clone();
        let member = bad.inputs[0].ring[0].clone();
        bad.inputs[0].ring = vec![member; size];
        bad.inputs[0].signature.s = vec![[0u8; 32]; size];
        let err = validate(&bad, &fixture).unwrap_err();
        assert!(err.contains("ring size"), "size {size}: {err}");
    }

    // An unsupported chain artifact version is rejected explicitly.
    let mut old = tx.clone();
    old.version = TX_VERSION - 1;
    let err = validate(&old, &fixture).unwrap_err();
    assert!(err.contains("unsupported tx version"), "{err}");
}

#[test]
fn forged_range_proof_fee_tier_and_balance_are_rejected() {
    let fixture = TestFixture::new();
    let tx = fixture.build_transaction(100_000_000, Some(MIN_FEE));
    assert!(validate(&tx, &fixture).is_ok());

    // Replace an output commitment with a different opening. The old range
    // proof must not verify against the new commitment.
    let mut forged_output = tx.clone();
    let replacement =
        Commitment::commit(100_000_001, &kostacon_crypto::Scalar::from(9u64)).unwrap();
    forged_output.outputs[0].commitment = replacement;
    let err = validate(&forged_output, &fixture).unwrap_err();
    assert!(err.contains("range proof failed"), "{err}");

    // Claim the top fee tier without paying its threshold. The public tier is
    // in range, but the fee-offset proof no longer verifies.
    let mut forged_fee = tx.clone();
    forged_fee.fee_tier = 4;
    let err = validate(&forged_fee, &fixture).unwrap_err();
    assert!(err.contains("fee range proof failed"), "{err}");

    // Tamper with the fee commitment: both the range proof and the balance
    // equation must fail closed.
    let mut forged_balance = tx.clone();
    forged_balance.fee_commitment = Some(
        forged_balance
            .fee_commitment
            .unwrap()
            .add(&Commitment::commit(1, &kostacon_crypto::Scalar::ONE).unwrap())
            .unwrap(),
    );
    assert!(validate(&forged_balance, &fixture).is_err());
}

#[test]
fn second_transaction_spending_the_same_output_is_rejected_by_mempool() {
    let fixture = TestFixture::new();
    let first = fixture.build_transaction(100_000_000, Some(MIN_FEE));
    let second = fixture.build_transaction(200_000_000, Some(MIN_FEE));
    assert_ne!(first.txid(), second.txid());
    assert_eq!(
        first.inputs[0].key_image, second.inputs[0].key_image,
        "same owned output must yield the same key image"
    );

    let mut mempool = Mempool::new();
    mempool
        .add_at(first, &fixture.state, fixture.next_height, 1_700_000_000)
        .unwrap();
    let err = mempool
        .add_at(second, &fixture.state, fixture.next_height, 1_700_000_001)
        .unwrap_err()
        .to_string();
    assert!(err.contains("key image already spent"), "{err}");
    assert_eq!(mempool.len(), 1);
}

#[test]
fn block_with_extra_coinbase_or_bad_merkle_root_is_rejected() {
    let mut fixture = TestFixture::new();
    let tx = fixture.build_transaction(100_000_000, Some(MIN_FEE));
    let block = fixture.mine_next_block(vec![tx]);
    let parent_headers: Vec<_> = fixture.blocks[..fixture.blocks.len() - 1]
        .iter()
        .map(|b| b.header.clone())
        .collect();
    let parent_state = ChainState::from_blocks(&fixture.blocks[..fixture.blocks.len() - 1]);

    validate_block(&block, &parent_headers, &parent_state, &Sha256Pow, None)
        .expect("mined fixture block must validate");

    let mut extra_coinbase = block.clone();
    extra_coinbase
        .transactions
        .push(extra_coinbase.transactions[0].clone());
    // Recompute the Merkle root so the only violation is the extra coinbase.
    extra_coinbase.header.merkle_root = extra_coinbase.merkle_root();
    Sha256Pow.mine(&mut extra_coinbase.header).unwrap();
    let err = validate_block(
        &extra_coinbase,
        &parent_headers,
        &parent_state,
        &Sha256Pow,
        None,
    )
    .unwrap_err()
    .to_string();
    assert!(err.contains("additional coinbase"), "{err}");

    let mut bad_merkle = block.clone();
    bad_merkle.header.merkle_root[0] ^= 1;
    // Re-mine so the header still satisfies PoW; validation must catch Merkle.
    Sha256Pow.mine(&mut bad_merkle.header).unwrap();
    let err = validate_block(
        &bad_merkle,
        &parent_headers,
        &parent_state,
        &Sha256Pow,
        None,
    )
    .unwrap_err()
    .to_string();
    assert!(err.contains("merkle root mismatch"), "{err}");
}

#[test]
fn mined_block_at_wrong_difficulty_or_timestamp_is_rejected() {
    let mut fixture = TestFixture::new();
    let tx = fixture.build_transaction(100_000_000, Some(MIN_FEE));
    let block = fixture.mine_next_block(vec![tx]);
    let parent_headers: Vec<_> = fixture.blocks[..fixture.blocks.len() - 1]
        .iter()
        .map(|b| b.header.clone())
        .collect();
    let parent_state = ChainState::from_blocks(&fixture.blocks[..fixture.blocks.len() - 1]);

    let mut wrong_bits = block.clone();
    wrong_bits.header.difficulty_bits += 1;
    Sha256Pow.mine(&mut wrong_bits.header).unwrap();
    let err = validate_block(
        &wrong_bits,
        &parent_headers,
        &parent_state,
        &Sha256Pow,
        None,
    )
    .unwrap_err()
    .to_string();
    assert!(err.contains("difficulty bits"), "{err}");

    let mut old_timestamp = block.clone();
    old_timestamp.header.timestamp = parent_headers.last().unwrap().timestamp - 1;
    Sha256Pow.mine(&mut old_timestamp.header).unwrap();
    let err = validate_block(
        &old_timestamp,
        &parent_headers,
        &parent_state,
        &Sha256Pow,
        None,
    )
    .unwrap_err()
    .to_string();
    assert!(err.contains("timestamp older than parent"), "{err}");
}
