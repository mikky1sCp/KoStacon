//! KoStacon node library: service, RPC backend, formatting and embedded genesis.
//!
//! The `kostacond` binary in `src/main.rs` wires SQLite storage, P2P networking
//! and the JSON-RPC server around [`service::NodeService`]. Everything here is
//! also usable in-process by tests and tools.

#![forbid(unsafe_code)]
// The `getinfo` / `metrics` JSON builders are large nested `serde_json::json!`
// literals; give the macro headroom without splitting them into fragments.
#![recursion_limit = "512"]

pub mod genesis;
pub mod rpc_backend;
pub mod rpc_format;
pub mod service;

pub use genesis::{genesis_block, DEV_FOUNDER_SEED_HEX, GENESIS_JSON};
pub use rpc_backend::NodeRpcBackend;
pub use service::{
    select_engine, unix_now, ImportOutcome, NodeService, ScanOutput, SeedReveal, WalletImportInfo,
    WalletScan, AGENT, COVER_TRAFFIC_RESERVE, FINALITY_HALT_RESET_PHRASE,
    GETSEED_PLAINTEXT_CONFIRM, SYNC_BATCH,
};
