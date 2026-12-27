//! Proof that a coinbase commitment hides exactly the protocol subsidy.
//!
//! With the v0.2.0 Pedersen convention `C = blind * G + value * H`, a coinbase
//! publishes `C = y * G + subsidy * H` and a Schnorr proof of knowledge of `y`
//! for the point `C - subsidy * H` with base `G`. If the proof verifies, the
//! committed value is exactly `subsidy` (in the prime-order group with `subsidy`
//! a small public integer), so the coinbase stays fully confidential: neither
//! the blinding factor nor any value other than the public subsidy is revealed.

use crate::commitment::Commitment;
use crate::commitment::{blind_generator, value_generator};
use crate::error::CryptoError;
use crate::hash::{
    compress_point, decompress_non_identity, hash_to_scalar, random_scalar, scalar_from_canonical,
    scalar_to_bytes,
};
use curve25519_dalek::traits::Identity;
use serde::{Deserialize, Serialize};

const DOMAIN: &str = "KoStacon/coinbase-proof/v2";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CoinbaseProof {
    pub r: [u8; 32],
    pub s: [u8; 32],
}

fn challenge(
    height: u64,
    commitment: &[u8; 32],
    tx_pub_key: &[u8; 32],
    r: &[u8; 32],
) -> curve25519_dalek::scalar::Scalar {
    let h = height.to_le_bytes();
    hash_to_scalar(DOMAIN, &[&h, commitment, tx_pub_key, r])
}

pub fn prove(
    height: u64,
    commitment: &Commitment,
    blind: &crate::Scalar,
    subsidy: u64,
    tx_pub_key: &[u8; 32],
) -> Result<CoinbaseProof, CryptoError> {
    let expected = Commitment::commit(subsidy, blind)?;
    if expected != *commitment {
        return Err(CryptoError::Signature(
            "coinbase commitment does not match subsidy and blind".into(),
        ));
    }
    let k = random_scalar();
    let r_point = k * blind_generator();
    if r_point == curve25519_dalek::ristretto::RistrettoPoint::identity() {
        return Err(CryptoError::IdentityPoint);
    }
    let r = compress_point(&r_point);
    let c = challenge(height, &commitment.to_bytes(), tx_pub_key, &r);
    let s = k + c * blind;
    Ok(CoinbaseProof {
        r,
        s: scalar_to_bytes(&s),
    })
}

pub fn verify(
    height: u64,
    commitment: &Commitment,
    subsidy: u64,
    tx_pub_key: &[u8; 32],
    proof: &CoinbaseProof,
) -> bool {
    let Ok(c_point) = commitment.non_identity_point() else {
        return false;
    };
    let Ok(r_point) = decompress_non_identity(&proof.r) else {
        return false;
    };
    let Ok(s) = scalar_from_canonical(&proof.s) else {
        return false;
    };
    let g = blind_generator();
    let h = value_generator();
    let c = challenge(height, &commitment.to_bytes(), tx_pub_key, &proof.r);
    let target = c_point - curve25519_dalek::scalar::Scalar::from(subsidy) * h;
    s * g == r_point + c * target
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hash::random_scalar;

    #[test]
    fn coinbase_proof_binds_height_subsidy_and_pubkey() {
        let blind = random_scalar();
        let subsidy = 5_000_000_000u64;
        let c = Commitment::commit(subsidy, &blind).unwrap();
        let r = [3u8; 32];
        let proof = prove(7, &c, &blind, subsidy, &r).unwrap();
        assert!(verify(7, &c, subsidy, &r, &proof));
        assert!(!verify(8, &c, subsidy, &r, &proof));
        assert!(!verify(7, &c, subsidy + 1, &r, &proof));
        let mut r2 = r;
        r2[0] ^= 1;
        assert!(!verify(7, &c, subsidy, &r2, &proof));
        // Commitment to a larger amount must not verify.
        let c_big = Commitment::commit(subsidy + 1, &blind).unwrap();
        assert!(!verify(7, &c_big, subsidy, &r, &proof));
    }
}
