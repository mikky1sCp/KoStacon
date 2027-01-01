//! KoStacon core: data structures, consensus, validation, chain state, mempool.
//!
//! Layering:
//! * [`crypto`](kostacon_crypto) — Ristretto privacy primitives, no chain types.
//! * `kostacon-core` (this crate) — transaction/block format, validation rules,
//!   `ConsensusEngine`, chain state, mempool and the `Storage` trait.
//! * `kostacon-storage` — SQLite implementation.
//! * `kostacon-wallet` — key derivation, scanning, transaction construction.
//! * `kostacon-net` — length-prefixed P2P gossip and sync.
//! * `kostacon-rpc` — JSON-RPC 2.0 transport.
//! * `kostacon-node` — binary wiring all components together.

#![forbid(unsafe_code)]
#![allow(unexpected_cfgs)] // `cfg(kani)` is supplied by `cargo kani`.

pub mod builder;
pub mod consensus;
pub mod encode;
pub mod error;
pub mod mempool;
pub mod merkle;
pub mod params;
pub mod state;
pub mod storage;
pub mod types;
pub mod validation;

/// Kani harnesses for bounded consensus arithmetic. Full block validation,
/// UTXO/key-image state transitions and curve equations are outside the Kani
/// model used for v0.7.0; see docs/FORMAL_VERIFICATION.md.
#[cfg(kani)]
mod formal_verification {
    use super::params::{
        block_subsidy, fee_tier_for_fee, fee_tier_threshold, INITIAL_SUBSIDY, MAX_FEE_TIER, MIN_FEE,
    };

    #[kani::proof]
    fn proof_block_subsidy_bounded() {
        let height: u64 = kani::any();
        let subsidy = block_subsidy(height);
        assert!(subsidy <= INITIAL_SUBSIDY);
        if height >= 64u64.saturating_mul(100_000) {
            assert_eq!(subsidy, 0);
        }
    }

    #[kani::proof]
    fn proof_fee_tier_bounds() {
        let fee: u64 = kani::any();
        let tier = fee_tier_for_fee(fee);
        assert!(tier <= MAX_FEE_TIER);
        if fee >= MIN_FEE {
            let threshold = fee_tier_threshold(tier).unwrap();
            assert!(fee >= threshold);
        }
        if tier < MAX_FEE_TIER {
            let next = fee_tier_threshold(tier + 1).unwrap();
            assert!(fee < next);
        }
    }
}

pub use error::CoreError;
pub use mempool::{Mempool, MempoolConfig, MempoolEntryInfo};
pub use storage::{FinalityHaltRecord, Storage};
pub use types::{
    Block, BlockHeader, ChainState, Hash32, OutPoint, OutputMeta, Transaction, TxInput, TxOutput,
    TxProof,
};
