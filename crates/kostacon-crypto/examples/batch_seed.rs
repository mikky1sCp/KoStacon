//! Tiny helper used to generate a deterministic valid corpus seed for the
//! batch-verification fuzz target:
//! `cargo run -p kostacon-crypto --example batch_seed > fuzz/corpus/batch/valid.json`

use kostacon_crypto::commitment::{blind_generator, Commitment};
use kostacon_crypto::hash::random_scalar;
use kostacon_crypto::{BulletproofRangeProof, RangeProofScheme};

fn main() {
    let mut items = Vec::new();
    for value in [0u64, 1, 42, 1_000_000, u64::MAX] {
        let blind = random_scalar();
        let commitment = Commitment::commit(value, &blind).unwrap();
        let proof = BulletproofRangeProof::prove(value, &blind, &commitment).unwrap();
        items.push(serde_json::json!({ "commitment": commitment, "proof": proof }));
    }
    let _ = blind_generator();
    println!("{}", serde_json::to_string(&items).unwrap());
}
