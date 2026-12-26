//! KoStacon privacy cryptography (v0.1.0).
//!
//! Everything on chain is public; privacy comes from four primitives:
//!
//! | Goal | Primitive | Module |
//! |------|-----------|--------|
//! | Hide recipient | one-time stealth keys `P = Hs(rA||i)G + B` | [`stealth`] |
//! | Hide sender | linkable ring signature over 4 outputs + key image `I = x Hp(P)` | [`ring`] |
//! | Hide amount | Pedersen commitments `C = vG + yH` | [`commitment`] |
//! | Bound amounts | 64-bit zero-knowledge range proof | [`range`] |
//!
//! A confidential coinbase uses [`coinbase`] to prove its hidden value equals
//! the public subsidy.

pub mod coinbase;
pub mod commitment;
pub mod error;
pub mod hash;
pub mod keys;
pub mod range;
pub mod ring;
pub mod stealth;

pub use commitment::Commitment;
pub use error::CryptoError;
pub use keys::Address;
pub use range::{BitDecompositionRangeProof, RangeProof, RangeProofScheme, RANGE_BITS};
pub use ring::{RingSignature, RING_SIZE};
pub use stealth::{derive_output, DerivedOutput, RecoveredOutput};

pub type Hash32 = [u8; 32];
pub type Bytes32 = [u8; 32];

// Re-export the scalar type used in public crypto APIs.
pub use curve25519_dalek::scalar::Scalar;

/// Protocol-wide constants exposed for tests and higher layers.
pub mod consts {
    pub const ADDRESS_PREFIX: &str = "kst1";
    pub const RING_SIZE: usize = 4;
    pub const RANGE_BITS: usize = 64;
    pub const ENC_AMOUNT_LEN: usize = 8;
}
