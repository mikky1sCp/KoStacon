//! KoStacon node library: service, RPC backend, formatting and embedded genesis.
//!
//! The `kostacond` binary in `src/main.rs` wires SQLite storage, P2P networking
//! and the JSON-RPC server around [`service::NodeService`]. Everything here is
//! also usable in-process by tests and tools.

pub mod genesis;
pub mod rpc_backend;
pub mod rpc_format;
pub mod service;

pub use genesis::{genesis_block, DEV_FOUNDER_SEED_HEX, GENESIS_JSON};
pub use rpc_backend::NodeRpcBackend;
pub use service::{
    unix_now, ImportOutcome, NodeService, ScanOutput, WalletScan, AGENT, SYNC_BATCH,
};
