//! KoStacon one-command local devnet (`kostacon-devnet`) and diagnostics
//! (`kostacon-doctor`).
//!
//! v0.5.1 adds distribution and onboarding tooling only: no protocol, schema,
//! cryptography or RPC API changes. The devnet is a throwaway local test
//! network: one `kostacond` process on loopback, one encrypted
//! `kostacon-wallet-core` wallet, and a faucet that sends test KST from that
//! wallet. It is never intended to hold real value.

#![forbid(unsafe_code)]

pub mod doctor;
pub mod faucet;
pub mod state;
pub mod up;

pub use doctor::{run_doctor, Check, CheckStatus, DoctorOptions, DoctorReport};
pub use faucet::{faucet, FaucetInfo};
pub use state::{DevnetInfo, DevnetPaths, DevnetState, DevnetStatus, DownReport};
pub use up::{
    default_devnet_dir, default_node_bin, ensure_local_node, find_node_bin, is_node_healthy,
    start_node, status, stop, up, DevnetError, DevnetOptions, DEVNET_PASSWORD, DEVNET_WALLET_NAME,
};
