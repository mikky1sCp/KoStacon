//! KoStacon privacy cryptography (v0.6.0; primitive domains unchanged from v0.3.0).
//!
//! Everything on chain is public; privacy comes from five primitives:
//!
//! | Goal | Primitive | Module |
//! |------|-----------|--------|
//! | Hide recipient | one-time stealth keys `P = Hs(rA || i)G + B` / `+ D` for subaddresses | [`stealth`] |
//! | Hide sender | CLSAG linkable ring signature, ring size 8..=32 (default 16; parallel batch verification), key image `I = x Hp(P)` | [`ring`], [`batch`] |
//! | Hide amount | Pedersen commitments `C = vH + yG` | [`commitment`] |
//! | Bound amounts | logarithmic Bulletproofs range proof (672 bytes, 64-bit) | [`range`] |
//! | Hidden coinbase | Schnorr subsidy-equality proof for confidential coinbase | [`coinbase`] |
//!
//! The commitment convention is `value*H + blind*G` so that the CLSAG
//! commitment-difference term lives on `G`, the same generator as one-time
//! spend keys. Primitive hash-to-point/scalar domains in this crate remain at
//! their `/v2` values in v0.3.0 (see `docs/SPEC.md` §4.8); chain-visible
//! block/transaction domains are `/v3` in `kostacon-core`.

#![forbid(unsafe_code)]
#![allow(unexpected_cfgs)] // `cfg(kani)` is supplied by `cargo kani`.

pub mod batch;
pub mod coinbase;
pub mod commitment;
pub mod error;
pub mod hash;
pub mod keys;
pub mod range;
pub mod ring;
pub mod stealth;

/// Kani harnesses for the pure, bounded parts of the cryptography. These are
/// compiled only under `cargo kani`; ordinary cargo builds do not include
/// them. Full curve/group correctness (CLSAG and Bulletproof equations) is
/// intentionally not stated here: see docs/FORMAL_VERIFICATION.md for why
/// Kani is not applied to curve25519-dalek arithmetic and which property /
/// differential suites are used instead.
#[cfg(kani)]
mod formal_verification {
    use super::batch::batch_workers_for;
    use super::range::{RangeProof, RANGE_BITS};

    #[kani::proof]
    fn proof_batch_workers_bounded() {
        let len: usize = kani::any();
        let parallelism: usize = kani::any();
        kani::assume(len <= 4096);
        kani::assume(parallelism <= 64);
        let workers = batch_workers_for(len, parallelism);
        assert!(workers >= 1);
        if len < 2 {
            assert_eq!(workers, 1);
        } else {
            assert!(workers <= len);
        }
    }

    #[kani::proof]
    fn proof_range_proof_shape() {
        let l_len: usize = kani::any();
        let r_len: usize = kani::any();
        kani::assume(l_len <= 16);
        kani::assume(r_len <= 16);
        let proof = RangeProof {
            l: vec![[0u8; 32]; l_len],
            r: vec![[0u8; 32]; r_len],
            ..RangeProof::empty()
        };
        let expected = l_len == (RANGE_BITS as u32).trailing_zeros() as usize
            && r_len == (RANGE_BITS as u32).trailing_zeros() as usize;
        assert_eq!(proof.is_well_formed(), expected);
    }
}

pub use batch::{
    verify_clsag_batch, verify_range_batch, BatchVerifier, BatchVerifyError, ClsagBatchItem,
    ClsagBatchVerifier, RangeBatchItem, RangeBatchVerifier,
};
pub use commitment::{blind_generator, value_generator, Commitment};
pub use error::CryptoError;
pub use keys::{Address, Subaddress};
pub use range::{
    BitDecompositionRangeProof, BulletproofRangeProof, RangeProof, RangeProofScheme, RANGE_BITS,
};
pub use ring::{
    ClsagSignature, RingSignature, DEFAULT_RING_SIZE, MAX_RING_SIZE, MIN_RING_SIZE, RING_SIZE,
    SUPPORTED_RING_SIZES,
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
