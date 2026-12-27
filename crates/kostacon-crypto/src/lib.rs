//! KoStacon privacy cryptography (v0.2.0).
//!
//! Everything on chain is public; privacy comes from five primitives:
//!
//! | Goal | Primitive | Module |
//! |------|-----------|--------|
//! | Hide recipient | one-time stealth keys `P = Hs(rA || i)G + B` / `+ D` for subaddresses | [`stealth`] |
//! | Hide sender | CLSAG linkable ring signature, ring size 8..=16, key image `I = x Hp(P)` | [`ring`] |
//! | Hide amount | Pedersen commitments `C = vH + yG` | [`commitment`] |
//! | Bound amounts | logarithmic Bulletproofs range proof (672 bytes, 64-bit) | [`range`] |
//! | Hidden coinbase | Schnorr subsidy-equality proof for confidential coinbase | [`coinbase`] |
//!
//! v0.2.0 changes the commitment convention to `value*H + blind*G` so that the
//! CLSAG commitment-difference term lives on `G`, the same generator as
//! one-time spend keys. All domains were bumped to `/v2`; proofs and signatures
//! from v0.1.0 are intentionally rejected rather than silently mixed.

pub mod coinbase;
pub mod commitment;
pub mod error;
pub mod hash;
pub mod keys;
pub mod range;
pub mod ring;
pub mod stealth;

pub use commitment::{blind_generator, value_generator, Commitment};
pub use error::CryptoError;
pub use keys::{Address, Subaddress};
pub use range::{
    BitDecompositionRangeProof, BulletproofRangeProof, RangeProof, RangeProofScheme, RANGE_BITS,
};
pub use ring::{
    ClsagSignature, RingSignature, DEFAULT_RING_SIZE, MAX_RING_SIZE, MIN_RING_SIZE, RING_SIZE,
};
pub use stealth::{derive_output, DerivedOutput, RecoveredOutput};

pub type Hash32 = [u8; 32];
pub type Bytes32 = [u8; 32];

// Re-export the scalar type used in public crypto APIs.
pub use curve25519_dalek::scalar::Scalar;

/// Protocol-wide constants exposed for tests and higher layers.
pub mod consts {
    pub const ADDRESS_PREFIX: &str = "kst1";
    pub const SUBADDRESS_PREFIX: &str = "ksub1";
    pub const RING_SIZE: usize = super::DEFAULT_RING_SIZE;
    pub const MIN_RING_SIZE: usize = super::MIN_RING_SIZE;
    pub const MAX_RING_SIZE: usize = super::MAX_RING_SIZE;
    pub const RANGE_BITS: usize = 64;
    pub const ENC_AMOUNT_LEN: usize = 8;
}
