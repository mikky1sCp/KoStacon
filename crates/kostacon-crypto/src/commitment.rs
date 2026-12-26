//! Pedersen commitments over Ristretto255.
//!
//! `C = value * G + blind * H`, where `G` is the Ristretto basepoint and `H` is
//! a nothing-up-my-sleeve generator with unknown discrete logarithm base `G`.
//!
//! Properties used by the protocol:
//! * Hiding: for a fixed value, `blind * H` is uniform in the prime-order group.
//! * Binding: opening to a different value requires knowing `log_G(H)`.
//! * Homomorphic: `C1 + C2 = (v1+v2)G + (b1+b2)H`.
//!
//! A transaction proves value conservation by checking the group equation
//! `sum(C_in_rerandomized) = sum(C_out) + C_fee` and range proofs on every
//! output and on the fee offset.

use crate::error::CryptoError;
use crate::hash::{compress_point, decompress_point, decompress_non_identity, generator_g, generator_h};
use curve25519_dalek::ristretto::RistrettoPoint;
use curve25519_dalek::scalar::Scalar;
use serde::{Deserialize, Serialize};
use curve25519_dalek::traits::Identity;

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
        self.point().map(|p| p == RistrettoPoint::identity()).unwrap_or(false)
    }

    /// Pedersen commitment to a `u64` value.
    pub fn commit(value: u64, blind: &Scalar) -> Result<Self, CryptoError> {
        Ok(Self::from_point(&(Scalar::from(value) * generator_g() + blind * generator_h())))
    }

    /// Commit to a scalar value (used for derived offsets). The caller is
    /// responsible for keeping the scalar in the intended small range.
    pub fn commit_scalar(value: &Scalar, blind: &Scalar) -> Self {
        Self::from_point(&(value * generator_g() + blind * generator_h()))
    }

    pub fn add(&self, other: &Self) -> Result<Self, CryptoError> {
        Ok(Self::from_point(&(self.point()? + other.point()?)))
    }

    pub fn sub(&self, other: &Self) -> Result<Self, CryptoError> {
        Ok(Self::from_point(&(self.point()? - other.point()?)))
    }

    /// `C - value * G` (homomorphic subtraction of a public value).
    pub fn sub_value(&self, value: u64) -> Result<Self, CryptoError> {
        Ok(Self::from_point(&(self.point()? - Scalar::from(value) * generator_g())))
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
        assert_eq!(c2.sub_value(250).unwrap(), Commitment::commit(0, &b2).unwrap());
    }
}
