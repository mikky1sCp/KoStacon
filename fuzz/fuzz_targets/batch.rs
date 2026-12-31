#![no_main]
//! v0.6.0 batch-verification differential fuzz target.
//!
//! Decodes up to 32 (commitment, Bulletproof range proof) pairs and asserts
//! the batch verifier's accept/reject result is exactly the AND of the
//! independent verifiers. A batch that is weaker (accepts something invalid)
//! or stronger (rejects something valid) is an immediate fuzz failure.

use kostacon_crypto::{
    verify_range_batch, BulletproofRangeProof, Commitment, RangeBatchItem, RangeProof,
    RangeProofScheme,
};
use libfuzzer_sys::fuzz_target;
use serde::Deserialize;

#[derive(Deserialize)]
struct Input {
    commitment: Commitment,
    proof: RangeProof,
}

fuzz_target!(|data: &[u8]| {
    let Ok(raw) = serde_json::from_slice::<Vec<Input>>(data) else {
        return;
    };
    if raw.len() > 32 {
        return;
    }
    let items: Vec<RangeBatchItem> = raw
        .into_iter()
        .map(|i| RangeBatchItem {
            commitment: i.commitment,
            proof: i.proof,
        })
        .collect();
    let expected = items
        .iter()
        .all(|i| BulletproofRangeProof::verify(&i.commitment, &i.proof));
    let batch = verify_range_batch(&items).is_ok();
    assert_eq!(
        batch, expected,
        "batch result differs from independent verification"
    );
});
