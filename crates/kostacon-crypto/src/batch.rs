//! Batch verification for CLSAG signatures and Bulletproof range proofs (v0.6.0).
//!
//! ## What "batch" means here
//! Each proof is still verified with the exact same algebraic checks as the
//! single-proof verifier; the batch layer fans the independent checks out over
//! the available CPU cores (`std::thread::scope`, no external dependency) and
//! reports the **lowest failing index**, so
//!
//! ```text
//! verify_batch(items).is_ok()  <=>  items.iter().all(|i| verify(i).is_ok())
//! ```
//!
//! holds for every input (checked by property tests). This is a *parallel*
//! batch verifier, not a randomized multi-scalar batching of the verification
//! equations. It gives a real wall-clock speedup proportional to core count
//! while preserving identical accept/reject semantics and avoiding the
//! soundness caveats of randomized batching (a forged proof can only pass a
//! batch if it passes the individual check). Algebraic batching of the
//! Bulletproof value-consistency equations is left for a future release and
//! flagged in `docs/AUDIT_PACKAGE.md`.
//!
//! Consensus validation uses these helpers for every block: all output and fee
//! range proofs are verified in one range batch and all input CLSAG signatures
//! in one CLSAG batch.

use crate::commitment::Commitment;
use crate::error::CryptoError;
use crate::range::{BulletproofRangeProof, RangeProof, RangeProofScheme};
use crate::ring::{self, RingSignature};
use std::fmt;

/// Failure of a batch verification: the lowest index that failed together with
/// the underlying single-proof error.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BatchVerifyError {
    Item { index: usize, error: CryptoError },
}

impl fmt::Display for BatchVerifyError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            BatchVerifyError::Item { index, error } => {
                write!(f, "batch item {index}: {error}")
            }
        }
    }
}

impl std::error::Error for BatchVerifyError {}

/// One CLSAG verification task.
#[derive(Clone, Debug)]
pub struct ClsagBatchItem {
    pub message: [u8; 32],
    pub ring_pubkeys: Vec<[u8; 32]>,
    pub ring_commitments: Vec<[u8; 32]>,
    pub input_commitment: Commitment,
    pub key_image: [u8; 32],
    pub signature: RingSignature,
}

/// One Bulletproof range-proof verification task.
#[derive(Clone, Debug)]
pub struct RangeBatchItem {
    pub commitment: Commitment,
    pub proof: RangeProof,
}

/// Generic batch verifier interface.
pub trait BatchVerifier<I> {
    /// Verify every item. Returns `Ok(())` only if all items are valid.
    fn verify_batch(&self, items: &[I]) -> Result<(), BatchVerifyError>;
}

/// Parallel batch verifier for CLSAG signatures.
#[derive(Clone, Copy, Debug, Default)]
pub struct ClsagBatchVerifier;

impl BatchVerifier<ClsagBatchItem> for ClsagBatchVerifier {
    fn verify_batch(&self, items: &[ClsagBatchItem]) -> Result<(), BatchVerifyError> {
        run_parallel(items, |item| {
            ring::verify(
                &item.message,
                &item.ring_pubkeys,
                &item.ring_commitments,
                &item.input_commitment,
                &item.key_image,
                &item.signature,
            )
        })
    }
}

/// Parallel batch verifier for Bulletproof range proofs.
#[derive(Clone, Copy, Debug, Default)]
pub struct RangeBatchVerifier;

impl BatchVerifier<RangeBatchItem> for RangeBatchVerifier {
    fn verify_batch(&self, items: &[RangeBatchItem]) -> Result<(), BatchVerifyError> {
        run_parallel(items, |item| {
            if BulletproofRangeProof::verify(&item.commitment, &item.proof) {
                Ok(())
            } else {
                Err(CryptoError::RangeProof("range proof failed".into()))
            }
        })
    }
}

/// Number of worker threads used for a batch of `len` items.
pub fn batch_workers(len: usize) -> usize {
    batch_workers_for(
        len,
        std::thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(1),
    )
}

/// Pure worker-count helper, kept separate from `available_parallelism` so the
/// Kani harness can quantify over both the batch length and parallelism
/// without touching OS threading APIs.
pub(crate) fn batch_workers_for(len: usize, parallelism: usize) -> usize {
    if len < 2 {
        return 1;
    }
    parallelism.max(1).min(len)
}

fn run_parallel<T, F>(items: &[T], verify: F) -> Result<(), BatchVerifyError>
where
    T: Sync,
    F: Fn(&T) -> Result<(), CryptoError> + Sync,
{
    if items.is_empty() {
        return Ok(());
    }
    let workers = batch_workers(items.len());
    if workers == 1 {
        for (index, item) in items.iter().enumerate() {
            verify(item).map_err(|error| BatchVerifyError::Item { index, error })?;
        }
        return Ok(());
    }
    // Contiguous chunks keep error reporting deterministic: the first chunk
    // that contains a failure reports its lowest failing index, and chunks are
    // scanned in index order afterwards.
    let chunk_len = items.len().div_ceil(workers);
    let results: Vec<Vec<(usize, CryptoError)>> = std::thread::scope(|scope| {
        let mut handles = Vec::new();
        for (chunk_idx, chunk) in items.chunks(chunk_len).enumerate() {
            let base = chunk_idx * chunk_len;
            let verify = &verify;
            handles.push((
                base,
                scope.spawn(move || {
                    let mut failures = Vec::new();
                    for (offset, item) in chunk.iter().enumerate() {
                        if let Err(error) = verify(item) {
                            failures.push((base + offset, error));
                        }
                    }
                    failures
                }),
            ));
        }
        handles
            .into_iter()
            .map(|(base, h)| {
                // A panicking worker must never turn into an empty failure
                // list (which the caller would interpret as "all valid").
                h.join().unwrap_or_else(|_| {
                    vec![(
                        base,
                        CryptoError::Internal("verification worker panicked".into()),
                    )]
                })
            })
            .collect()
    });
    let mut first: Option<(usize, CryptoError)> = None;
    for chunk_failures in results {
        for (index, error) in chunk_failures {
            if first.as_ref().is_none_or(|(best, _)| index < *best) {
                first = Some((index, error));
            }
        }
    }
    match first {
        Some((index, error)) => Err(BatchVerifyError::Item { index, error }),
        None => Ok(()),
    }
}

/// Convenience wrapper for CLSAG batch verification.
pub fn verify_clsag_batch(items: &[ClsagBatchItem]) -> Result<(), BatchVerifyError> {
    ClsagBatchVerifier.verify_batch(items)
}

/// Convenience wrapper for range-proof batch verification.
pub fn verify_range_batch(items: &[RangeBatchItem]) -> Result<(), BatchVerifyError> {
    RangeBatchVerifier.verify_batch(items)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commitment::blind_generator;
    use crate::hash::{compress_point, random_scalar};
    use crate::ring::sign;
    use curve25519_dalek::scalar::Scalar;

    fn range_item(value: u64) -> RangeBatchItem {
        let blind = random_scalar();
        let commitment = Commitment::commit(value, &blind).unwrap();
        let proof = BulletproofRangeProof::prove(value, &blind, &commitment).unwrap();
        RangeBatchItem { commitment, proof }
    }

    fn clsag_item(tag: u8) -> ClsagBatchItem {
        let n = 8usize;
        let real = 3usize;
        let g = blind_generator();
        let mut pubs = Vec::new();
        let mut comms = Vec::new();
        let mut real_x = Scalar::ZERO;
        let mut real_c = Commitment::commit(1, &Scalar::ZERO).unwrap();
        for i in 0..n {
            let x = random_scalar();
            let y = random_scalar();
            let c = Commitment::commit(100 + i as u64, &y).unwrap();
            if i == real {
                real_x = x;
                real_c = c;
            }
            pubs.push(compress_point(&(x * g)));
            comms.push(c.to_bytes());
        }
        let delta = random_scalar();
        let c_in = Commitment::from_point(&(real_c.point().unwrap() + delta * g));
        let msg = [tag; 32];
        let signature = sign(&msg, &pubs, &comms, real, &real_x, &c_in, &delta).unwrap();
        let key_image = crate::ring::compute_key_image(&real_x, &pubs[real]).unwrap();
        ClsagBatchItem {
            message: msg,
            ring_pubkeys: pubs,
            ring_commitments: comms,
            input_commitment: c_in,
            key_image,
            signature,
        }
    }

    #[test]
    fn batch_matches_independent_for_valid_and_invalid_range_proofs() {
        let mut items: Vec<_> = (1..=8u64).map(range_item).collect();
        assert!(verify_range_batch(&items).is_ok());
        for item in &items {
            assert!(BulletproofRangeProof::verify(&item.commitment, &item.proof));
        }
        // Corrupt one proof in the middle: batch reports exactly that index.
        let mut bad = items.clone();
        bad[5].proof.t_hat[0] ^= 1;
        match verify_range_batch(&bad) {
            Err(BatchVerifyError::Item { index, .. }) => assert_eq!(index, 5),
            other => panic!("expected failure at 5, got {other:?}"),
        }
        assert!(!BulletproofRangeProof::verify(
            &bad[5].commitment,
            &bad[5].proof
        ));
        // Multiple failures -> lowest index wins, same as sequential scan.
        bad[2].proof.a[0] ^= 1;
        match verify_range_batch(&bad) {
            Err(BatchVerifyError::Item { index, .. }) => assert_eq!(index, 2),
            other => panic!("expected failure at 2, got {other:?}"),
        }
        items.clear();
        assert!(verify_range_batch(&items).is_ok());
    }

    #[test]
    fn batch_matches_independent_for_valid_and_invalid_clsag() {
        let mut items: Vec<_> = (0..8u8).map(clsag_item).collect();
        assert!(verify_clsag_batch(&items).is_ok());
        let mut bad = items.clone();
        bad[4].signature.s[1][0] ^= 1;
        match verify_clsag_batch(&bad) {
            Err(BatchVerifyError::Item { index, .. }) => assert_eq!(index, 4),
            other => panic!("expected failure at 4, got {other:?}"),
        }
        bad[1].key_image[0] ^= 1;
        match verify_clsag_batch(&bad) {
            Err(BatchVerifyError::Item { index, .. }) => assert_eq!(index, 1),
            other => panic!("expected failure at 1, got {other:?}"),
        }
        items.truncate(1);
        assert!(verify_clsag_batch(&items).is_ok());
    }
}
