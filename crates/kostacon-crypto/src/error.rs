//! Cryptographic errors. No error carries secret material.

use thiserror::Error;

#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum CryptoError {
    #[error("invalid Ristretto point encoding")]
    InvalidPoint,
    #[error("point at infinity / identity is not allowed here")]
    IdentityPoint,
    #[error("invalid scalar encoding")]
    InvalidScalar,
    #[error("invalid hex or byte length: {0}")]
    InvalidEncoding(String),
    #[error("invalid address: {0}")]
    InvalidAddress(String),
    #[error("invalid ring: {0}")]
    InvalidRing(String),
    #[error("range proof generation failed: {0}")]
    RangeProof(String),
    #[error("signature verification failed: {0}")]
    Signature(String),
    /// A batched verification worker failed unexpectedly. Treated as a
    /// verification failure (never as success) so a panic cannot accept an
    /// invalid proof.
    #[error("batch verification failed internally: {0}")]
    Internal(String),
}
