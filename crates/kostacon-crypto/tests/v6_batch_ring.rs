//! v0.6.0 batch-verification and variable-ring-size properties.
//!
//! These tests check the batch API against the single-item verifiers across
//! the supported ring sizes (8/16/32), valid and tampered inputs, and verify
//! that a parallel batch always reports the lowest failing index.

use curve25519_dalek::scalar::Scalar;
use kostacon_crypto::batch::{
    verify_clsag_batch, verify_range_batch, BatchVerifyError, ClsagBatchItem, RangeBatchItem,
};
use kostacon_crypto::commitment::{blind_generator, Commitment};
use kostacon_crypto::hash::{compress_point, random_scalar};
use kostacon_crypto::range::{BulletproofRangeProof, RangeProofScheme};
use kostacon_crypto::ring::{self, RingSignature};
use kostacon_crypto::{DEFAULT_RING_SIZE, MAX_RING_SIZE, MIN_RING_SIZE, SUPPORTED_RING_SIZES};
use proptest::prelude::*;

fn range_item(value: u64) -> RangeBatchItem {
    let blind = random_scalar();
    let commitment = Commitment::commit(value, &blind).unwrap();
    let proof = BulletproofRangeProof::prove(value, &blind, &commitment).unwrap();
    RangeBatchItem { commitment, proof }
}

fn clsag_item(n: usize, real: usize, tag: u8) -> ClsagBatchItem {
    let g = blind_generator();
    let mut pubs = Vec::with_capacity(n);
    let mut comms = Vec::with_capacity(n);
    let mut keys = Vec::with_capacity(n);
    let mut real_commitment = None;
    for i in 0..n {
        let x = random_scalar();
        let y = random_scalar();
        let c = Commitment::commit(1_000 + i as u64, &y).unwrap();
        if i == real {
            real_commitment = Some(c);
        }
        pubs.push(compress_point(&(x * g)));
        comms.push(c.to_bytes());
        keys.push(x);
    }
    let delta = random_scalar();
    let c_in = Commitment::from_point(&(real_commitment.unwrap().point().unwrap() + delta * g));
    let msg = [tag; 32];
    let signature = ring::sign(&msg, &pubs, &comms, real, &keys[real], &c_in, &delta).unwrap();
    let key_image = ring::compute_key_image(&keys[real], &pubs[real]).unwrap();
    ClsagBatchItem {
        message: msg,
        ring_pubkeys: pubs,
        ring_commitments: comms,
        input_commitment: c_in,
        key_image,
        signature,
    }
}

fn single_clsag(item: &ClsagBatchItem) -> Result<(), ()> {
    ring::verify(
        &item.message,
        &item.ring_pubkeys,
        &item.ring_commitments,
        &item.input_commitment,
        &item.key_image,
        &item.signature,
    )
    .map_err(|_| ())
}

fn single_range(item: &RangeBatchItem) -> Result<(), ()> {
    if BulletproofRangeProof::verify(&item.commitment, &item.proof) {
        Ok(())
    } else {
        Err(())
    }
}

fn first_single_failure<T>(items: &[T], verify: impl Fn(&T) -> Result<(), ()>) -> Option<usize> {
    items.iter().position(|item| verify(item).is_err())
}

fn batch_failure_index(result: Result<(), BatchVerifyError>) -> Option<usize> {
    match result {
        Ok(()) => None,
        Err(BatchVerifyError::Item { index, .. }) => Some(index),
    }
}

#[test]
fn ring_size_constants_cover_default_min_max_and_offered_sizes() {
    assert_eq!(MIN_RING_SIZE, 8);
    assert_eq!(DEFAULT_RING_SIZE, 16);
    assert_eq!(MAX_RING_SIZE, 32);
    assert_eq!(SUPPORTED_RING_SIZES, [8, 16, 32]);
    assert!(SUPPORTED_RING_SIZES.contains(&DEFAULT_RING_SIZE));
    assert!(SUPPORTED_RING_SIZES
        .iter()
        .all(|n| (MIN_RING_SIZE..=MAX_RING_SIZE).contains(n)));
}

#[test]
fn clsag_batch_matches_single_verification_for_rings_8_16_and_32() {
    for &n in &SUPPORTED_RING_SIZES {
        for real in [0usize, n / 2, n - 1] {
            let item = clsag_item(n, real, 0x33);
            assert!(single_clsag(&item).is_ok(), "n={n} real={real}");
            assert!(verify_clsag_batch(std::slice::from_ref(&item)).is_ok());

            // Tamper with a response scalar at the end of the ring.
            let mut bad = item.clone();
            let mut s = bad.signature.s[n - 1];
            s[0] ^= 1;
            bad.signature.s[n - 1] = s;
            assert!(single_clsag(&bad).is_err());
            match verify_clsag_batch(std::slice::from_ref(&bad)) {
                Err(BatchVerifyError::Item { index: 0, .. }) => {}
                other => panic!("n={n}: expected failure at 0, got {other:?}"),
            }

            // A different key image must also fail.
            let mut bad = item;
            bad.key_image[0] ^= 1;
            assert!(single_clsag(&bad).is_err());
            assert!(batch_failure_index(verify_clsag_batch(&[bad])) == Some(0));
        }
    }
}

#[test]
fn clsag_batch_accepts_mixed_ring_sizes_and_reports_lowest_failure() {
    let mut items = vec![
        clsag_item(8, 3, 1),
        clsag_item(32, 31, 2),
        clsag_item(16, 0, 3),
        clsag_item(16, 15, 4),
        clsag_item(8, 7, 5),
    ];
    assert!(items.iter().all(|i| single_clsag(i).is_ok()));
    assert!(verify_clsag_batch(&items).is_ok());

    // Introduce failures at indices 3 and 1; the batch must report 1.
    items[3].signature.s[0][0] ^= 1;
    items[1].signature.d[0] ^= 1;
    assert_eq!(first_single_failure(&items, single_clsag), Some(1));
    assert_eq!(
        batch_failure_index(verify_clsag_batch(&items)),
        Some(1),
        "parallel workers must still report the lowest failing index"
    );

    // Fix index 1, leaving only index 3 invalid.
    items[1] = clsag_item(32, 31, 2);
    assert_eq!(batch_failure_index(verify_clsag_batch(&items)), Some(3));
}

#[test]
fn range_batch_matches_single_verification_for_valid_and_tampered_proofs() {
    let mut items: Vec<RangeBatchItem> = [0u64, 1, 42, 1_000_000, (1 << 40) + 7]
        .into_iter()
        .map(range_item)
        .collect();
    assert!(items.iter().all(|i| single_range(i).is_ok()));
    assert!(verify_range_batch(&items).is_ok());
    assert!(verify_range_batch(&[]).is_ok());

    // Corrupt two proofs at different positions.
    items[4].proof.t_hat[0] ^= 1;
    items[1].proof.a[0] ^= 1;
    assert_eq!(first_single_failure(&items, single_range), Some(1));
    assert_eq!(batch_failure_index(verify_range_batch(&items)), Some(1));

    // Tamper with the commitment instead of the proof.
    let mut items: Vec<RangeBatchItem> = (10..18).map(range_item).collect();
    items[6].commitment = Commitment::commit(9_999, &random_scalar()).unwrap();
    assert_eq!(first_single_failure(&items, single_range), Some(6));
    assert_eq!(batch_failure_index(verify_range_batch(&items)), Some(6));
    assert!(verify_range_batch(&[]).is_ok());
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(12))]

    #[test]
    fn prop_batch_equals_all_singles_for_range_proofs(
        invalid_mask in prop::collection::vec(any::<bool>(), 1..8),
    ) {
        let mut items: Vec<RangeBatchItem> = (0..invalid_mask.len())
            .map(|i| range_item(i as u64 + 1))
            .collect();
        for (i, invalid) in invalid_mask.iter().enumerate() {
            if *invalid {
                items[i].proof.l[0][0] ^= 1;
            }
        }
        let expected = first_single_failure(&items, single_range);
        let got = batch_failure_index(verify_range_batch(&items));
        prop_assert_eq!(got, expected);
    }

    #[test]
    fn prop_batch_equals_all_singles_for_clsag(
        ring_choice in prop::sample::select(vec![8usize, 16, 32]),
        real_choice in 0usize..32,
        invalid_mask in prop::collection::vec(any::<bool>(), 1..4),
    ) {
        let n = ring_choice;
        let real = real_choice % n;
        let mut items: Vec<ClsagBatchItem> = (0..invalid_mask.len())
            .map(|i| clsag_item(n, (real + i) % n, i as u8 + 10))
            .collect();
        for (i, invalid) in invalid_mask.iter().enumerate() {
            if *invalid {
                items[i].signature.s[0][0] ^= 1;
            }
        }
        let expected = first_single_failure(&items, single_clsag);
        let got = batch_failure_index(verify_clsag_batch(&items));
        prop_assert_eq!(got, expected);
    }
}

/// A signature produced for an unsupported ring size (> MAX_RING_SIZE) is
/// still structurally rejected by the verifier and by the batch API.
#[test]
fn oversized_ring_is_rejected_by_single_and_batch_verifiers() {
    let item = clsag_item(MAX_RING_SIZE, 0, 7);
    assert!(single_clsag(&item).is_ok());
    let mut bad = item;
    let extra = bad.ring_pubkeys[0];
    bad.ring_pubkeys.push(extra);
    bad.ring_commitments.push(bad.ring_commitments[0]);
    bad.signature = RingSignature {
        c1: [0u8; 32],
        d: [0u8; 32],
        s: vec![[0u8; 32]; MAX_RING_SIZE + 1],
    };
    assert!(single_clsag(&bad).is_err());
    assert!(verify_clsag_batch(&[bad]).is_err());
}

// Keep `Scalar` imported for helpers that build deterministic commitments.
#[allow(dead_code)]
fn _scalar_marker(s: &Scalar) -> Scalar {
    *s
}
