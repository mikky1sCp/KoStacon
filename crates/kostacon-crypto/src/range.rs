//! Zero-knowledge range proofs for Pedersen commitments.
//!
//! v0.1.0 uses a 64-bit bit-decomposition OR-proof. It is larger than
//! Bulletproofs but is a real zero-knowledge range proof, not a placeholder:
//!
//! For `C = v*G + r*H`, `0 <= v < 2^64`:
//! 1. The prover chooses random blindings `r_i` with `sum(2^i r_i) = r` and
//!    publishes `C_i = bit_i*G + r_i*H` for `i = 0..63`.
//! 2. For each `C_i` a disjunctive Schnorr proof shows that `C_i` opens to
//!    either 0 or 1 (i.e. `C_i = r_i H` or `C_i - G = r_i H`).
//! 3. The verifier checks `sum(2^i C_i) == C`.
//!
//! Since `2^64 < l` (the Ristretto255 group order), a valid proof implies the
//! committed value is in `[0, 2^64)`. Soundness relies on the discrete log
//! relation between `G` and `H`, exactly like Pedersen commitments.
//!
//! The [`RangeProofScheme`] trait is the replacement point for Bulletproofs:
//! a future implementation can use logarithmic-size proofs without changing
//! transaction validation or storage interfaces.

use crate::commitment::Commitment;
use crate::error::CryptoError;
use crate::hash::{
    compress_point, decompress_point, generator_g, generator_h, hash_to_scalar, random_scalar,
    scalar_from_canonical, scalar_to_bytes,
};
use curve25519_dalek::ristretto::RistrettoPoint;
use curve25519_dalek::scalar::Scalar;
use serde::{Deserialize, Serialize};
use curve25519_dalek::traits::Identity;

pub const RANGE_BITS: usize = 64;
const DOMAIN: &str = "KoStacon/range-proof/v1";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BitProof {
    pub c0: [u8; 32],
    pub s0: [u8; 32],
    pub s1: [u8; 32],
    pub a0: [u8; 32],
    pub a1: [u8; 32],
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RangeProof {
    /// 64 bit-commitments `C_i`, in little-endian bit order.
    pub commitments: Vec<Commitment>,
    /// 64 disjunctive Schnorr proofs, one per bit commitment.
    pub bits: Vec<BitProof>,
}

/// Interface that a future Bulletproofs implementation can implement.
pub trait RangeProofScheme {
    type Proof: Clone;

    /// Prove that `commitment` opens to `value` with `blind`, for
    /// `0 <= value < 2^64`.
    fn prove(value: u64, blind: &Scalar, commitment: &Commitment) -> Result<Self::Proof, CryptoError>;

    /// Verify that `commitment` commits to a value in `[0, 2^64)`.
    fn verify(commitment: &Commitment, proof: &Self::Proof) -> bool;
}

#[derive(Clone, Copy, Debug, Default)]
pub struct BitDecompositionRangeProof;

fn challenge(commitment: &[u8; 32], index: usize, ci: &[u8; 32], a0: &[u8; 32], a1: &[u8; 32]) -> Scalar {
    let idx = (index as u32).to_le_bytes();
    hash_to_scalar(DOMAIN, &[commitment, &idx, ci, a0, a1])
}

impl RangeProofScheme for BitDecompositionRangeProof {
    type Proof = RangeProof;

    fn prove(value: u64, blind: &Scalar, commitment: &Commitment) -> Result<RangeProof, CryptoError> {
        // Refuse to produce a proof for a commitment that does not match the
        // stated opening; this catches caller bugs early.
        if Commitment::commit(value, blind)? != *commitment {
            return Err(CryptoError::RangeProof(
                "commitment does not match value/blinding".into(),
            ));
        }

        let c_bytes = commitment.to_bytes();
        let h = generator_h();
        let g = generator_g();

        // r_0..r_63 with sum 2^i r_i = blind. Solve for the top bit so the
        // aggregate blinding equals the output's ECDH-derived blinding.
        let mut blinds = vec![Scalar::ZERO; RANGE_BITS];
        let mut weight = Scalar::ONE;
        let mut weighted_sum = Scalar::ZERO;
        for r in blinds.iter_mut().take(RANGE_BITS - 1) {
            let ri = random_scalar();
            *r = ri;
            weighted_sum += weight * ri;
            weight += weight; // weight = 2^(i+1)
        }
        // Now weight = 2^63.
        blinds[RANGE_BITS - 1] = (blind - weighted_sum) * weight.invert();

        let mut commitments = Vec::with_capacity(RANGE_BITS);
        let mut bits = Vec::with_capacity(RANGE_BITS);
        for i in 0..RANGE_BITS {
            let bit = (value >> i) & 1;
            let ri = blinds[i];
            let ci = Commitment::commit(bit, &ri)?;
            let t0 = ci.point()?;
            let t1 = t0 - g;

            let (a0, a1, c0, s0, s1) = if bit == 0 {
                // Real branch 0: C_i = ri*H. Simulate branch 1.
                let k = random_scalar();
                let a0 = k * h;
                let c1 = random_scalar();
                let s1 = random_scalar();
                let a1 = s1 * h - c1 * t1;
                let (a0b, a1b) = (compress_point(&a0), compress_point(&a1));
                let c = challenge(&c_bytes, i, &ci.to_bytes(), &a0b, &a1b);
                let c0 = c - c1;
                let s0 = k + c0 * ri;
                (a0b, a1b, c0, s0, s1)
            } else {
                // Real branch 1: C_i - G = ri*H. Simulate branch 0.
                let k = random_scalar();
                let a1 = k * h;
                let c0 = random_scalar();
                let s0 = random_scalar();
                let a0 = s0 * h - c0 * t0;
                let (a0b, a1b) = (compress_point(&a0), compress_point(&a1));
                let c = challenge(&c_bytes, i, &ci.to_bytes(), &a0b, &a1b);
                let c1 = c - c0;
                let s1 = k + c1 * ri;
                (a0b, a1b, c0, s0, s1)
            };

            commitments.push(ci);
            bits.push(BitProof {
                c0: scalar_to_bytes(&c0),
                s0: scalar_to_bytes(&s0),
                s1: scalar_to_bytes(&s1),
                a0,
                a1,
            });
        }

        Ok(RangeProof { commitments, bits })
    }

    fn verify(commitment: &Commitment, proof: &RangeProof) -> bool {
        if proof.bits.len() != RANGE_BITS || proof.commitments.len() != RANGE_BITS {
            return false;
        }
        let Ok(c_point) = commitment.point() else {
            return false;
        };
        let c_bytes = commitment.to_bytes();
        let g = generator_g();
        let h = generator_h();

        // 1. Recompute sum 2^i C_i and require equality with C.
        let mut sum = RistrettoPoint::identity();
        let mut weight = Scalar::ONE;
        let mut ci_points: Vec<RistrettoPoint> = Vec::with_capacity(RANGE_BITS);
        for ci in &proof.commitments {
            let Ok(p) = ci.point() else {
                return false;
            };
            sum += weight * p;
            ci_points.push(p);
            weight += weight;
        }
        if sum != c_point {
            return false;
        }

        // 2. Verify each 0/1 disjunction.
        for i in 0..RANGE_BITS {
            let bp = &proof.bits[i];
            let Ok(c0) = scalar_from_canonical(&bp.c0) else {
                return false;
            };
            let Ok(s0) = scalar_from_canonical(&bp.s0) else {
                return false;
            };
            let Ok(s1) = scalar_from_canonical(&bp.s1) else {
                return false;
            };
            let Ok(a0) = decompress_point(&bp.a0) else {
                return false;
            };
            let Ok(a1) = decompress_point(&bp.a1) else {
                return false;
            };
            let ci = ci_points[i];
            let c = challenge(&c_bytes, i, &proof.commitments[i].to_bytes(), &bp.a0, &bp.a1);
            let c1 = c - c0;
            // s0*H == A0 + c0*C_i  (branch "bit = 0")
            if s0 * h != a0 + c0 * ci {
                return false;
            }
            // s1*H == A1 + c1*(C_i - G)  (branch "bit = 1")
            if s1 * h != a1 + c1 * (ci - g) {
                return false;
            }
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn range_proof_accepts_valid_boundaries_and_rejects_wrong_openings() {
        for value in [0u64, 1, 2, 255, 1_000_000, u64::MAX - 1, u64::MAX] {
            let blind = random_scalar();
            let c = Commitment::commit(value, &blind).unwrap();
            let proof = BitDecompositionRangeProof::prove(value, &blind, &c).unwrap();
            assert!(
                BitDecompositionRangeProof::verify(&c, &proof),
                "valid proof rejected for value {value}"
            );
        }

        let blind = random_scalar();
        let c = Commitment::commit(1000, &blind).unwrap();
        let proof = BitDecompositionRangeProof::prove(1000, &blind, &c).unwrap();

        // A different commitment must not verify with this proof.
        let c2 = Commitment::commit(1001, &blind).unwrap();
        assert!(!BitDecompositionRangeProof::verify(&c2, &proof));

        // Tampering with a single bit proof is detected.
        let mut bad = proof.clone();
        bad.bits[17].s0[0] ^= 1;
        assert!(!BitDecompositionRangeProof::verify(&c, &bad));

        // A proof generated for C cannot be replayed against C + delta*H.
        let shifted = Commitment::from_point(&(c.point().unwrap() + Scalar::from(5u64) * generator_h()));
        assert!(!BitDecompositionRangeProof::verify(&shifted, &proof));
    }

    #[test]
    fn proof_uses_fresh_randomness() {
        let blind = random_scalar();
        let c = Commitment::commit(77, &blind).unwrap();
        let p1 = BitDecompositionRangeProof::prove(77, &blind, &c).unwrap();
        let p2 = BitDecompositionRangeProof::prove(77, &blind, &c).unwrap();
        assert_ne!(p1, p2);
        assert!(BitDecompositionRangeProof::verify(&c, &p1));
        assert!(BitDecompositionRangeProof::verify(&c, &p2));
    }
}
