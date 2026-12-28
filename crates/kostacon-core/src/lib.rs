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

pub use error::CoreError;
pub use mempool::{Mempool, MempoolConfig, MempoolEntryInfo};
pub use storage::{FinalityHaltRecord, Storage};
pub use types::{
    Block, BlockHeader, ChainState, Hash32, OutPoint, OutputMeta, Transaction, TxInput, TxOutput,
    TxProof,
};
