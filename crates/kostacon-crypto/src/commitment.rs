//! Pedersen commitments over Ristretto255 (v0.2.0 base convention).
//!
//! `C = value * H + blind * G`, where `G` is the Ristretto basepoint and `H`
//! is a nothing-up-my-sleeve generator with unknown discrete logarithm base `G`.
//!
//! v0.1.0 used `C = value * G + blind * H`. v0.2.0 deliberately puts the
//! **blinding on `G`** and the **value on `H`**, exactly like Monero's RingCT
//! commitments. That makes CLSAG work without a non-standard proof: a
//! re-randomized input commitment `C_in = C_real + delta * G` differs from the
//! real output commitment by a known multiple of `G`, the same generator used
//! for one-time spend keys.
//!
//! Properties used by the protocol:
//! * Hiding: for a fixed value, `blind * G` is uniform in the prime-order group.
//! * Binding: opening to a different value requires knowing `log_G(H)`.
//! * Homomorphic: `C1 + C2 = (v1+v2) * H + (b1+b2) * G`.

use crate::error::CryptoError;
use crate::hash::{
    compress_point, decompress_non_identity, decompress_point, generator_g, generator_h,
};
use curve25519_dalek::ristretto::RistrettoPoint;
use curve25519_dalek::scalar::Scalar;
use curve25519_dalek::traits::Identity;
use serde::{Deserialize, Serialize};

/// Value generator `H` (nothing-up-my-sleeve hash-to-point, unknown dlog).
pub fn value_generator() -> RistrettoPoint {
    generator_h()
}

/// Blinding generator `G` (Ristretto255 basepoint, same as spend-key base).
pub fn blind_generator() -> RistrettoPoint {
    generator_g()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Commitment(pub [u8; 32]);

impl Commitment {
    pub fn from_point(p: &RistrettoPoint) -> Self {
        Self(compress_point(p))
    }

    pub fn from_bytes(bytes: [u8; 32]) -> Self {
        Self(bytes)
    }

    pub fn as_bytes(&self) -> &[u8; 32] {
        &self.0
    }

    pub fn to_bytes(&self) -> [u8; 32] {
        self.0
    }

    /// Decode without requiring non-identity (used for proof-internal points).
    pub fn point(&self) -> Result<RistrettoPoint, CryptoError> {
        decompress_point(&self.0)
    }

    pub fn non_identity_point(&self) -> Result<RistrettoPoint, CryptoError> {
        decompress_non_identity(&self.0)
    }

    pub fn is_identity(&self) -> bool {
        self.point()
            .map(|p| p == RistrettoPoint::identity())
            .unwrap_or(false)
    }

    /// Pedersen commitment to a `u64` value: `value * H + blind * G`.
    pub fn commit(value: u64, blind: &Scalar) -> Result<Self, CryptoError> {
        Ok(Self::from_point(
            &(Scalar::from(value) * value_generator() + blind * blind_generator()),
        ))
    }

    /// Commit to a scalar value (used for derived offsets). The caller is
    /// responsible for keeping the scalar in the intended small range.
    pub fn commit_scalar(value: &Scalar, blind: &Scalar) -> Self {
        Self::from_point(&(value * value_generator() + blind * blind_generator()))
    }

    pub fn add(&self, other: &Self) -> Result<Self, CryptoError> {
        Ok(Self::from_point(&(self.point()? + other.point()?)))
    }

    pub fn sub(&self, other: &Self) -> Result<Self, CryptoError> {
        Ok(Self::from_point(&(self.point()? - other.point()?)))
    }

    /// `C - value * H` (homomorphic subtraction of a public value).
    pub fn sub_value(&self, value: u64) -> Result<Self, CryptoError> {
        Ok(Self::from_point(
            &(self.point()? - Scalar::from(value) * value_generator()),
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn homomorphic_and_binding_sanity() {
        let b1 = Scalar::from(7u64);
        let b2 = Scalar::from(11u64);
        let c1 = Commitment::commit(100, &b1).unwrap();
        let c2 = Commitment::commit(250, &b2).unwrap();
        let sum = c1.add(&c2).unwrap();
        let direct = Commitment::commit(350, &(b1 + b2)).unwrap();
        assert_eq!(sum, direct);
        assert_ne!(c1, c2);
        assert_eq!(
            c2.sub_value(250).unwrap(),
            Commitment::commit(0, &b2).unwrap()
        );
        // Convention check: C = value*H + blind*G.
        let expected = Commitment::from_point(
            &(Scalar::from(350u64) * value_generator() + (b1 + b2) * blind_generator()),
        );
        assert_eq!(sum, expected);
    }
}
