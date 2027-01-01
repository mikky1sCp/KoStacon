//! KoStacon v0.7.0 public-testnet infrastructure.
//!
//! This crate is **testnet-only tooling**. It does not change consensus,
//! transaction formats, P2P messages, RPC API versions or storage schema.
//! It contains:
//!
//! * [`TestnetConfig`] — the `--network testnet` defaults (built-in seeds and
//!   DNS seeds, with an operator environment override);
//! * [`faucet`] — a separately deployed, rate-limited test-coin faucet that
//!   asks a *privately reachable* node wallet to send a transaction;
//! * [`explorer`] — a read-only explorer that calls only public chain RPCs
//!   and deliberately never requests wallet balance data;
//! * [`health`] — seed-node health-check helpers.
//!
//! Coins on the test network have no value. A public deployment still has to
//! provision DNS, seed hosts, TLS termination and a funded faucet wallet;
//! this crate supplies the software, not the hosting.

#![forbid(unsafe_code)]

pub mod config;
pub mod explorer;
pub mod faucet;
pub mod health;
pub mod http;

pub use config::TestnetConfig;
pub use explorer::{Explorer, ExplorerBackend, ExplorerConfig, NodeRpcExplorer};
pub use faucet::{
    Faucet, FaucetBackend, FaucetConfig, FaucetError, FaucetGrant, NodeRpcFaucet, ATOMIC_PER_KST,
};
pub use health::{check_target, HealthCheck, HealthTarget};
pub use http::{HttpRequest, HttpResponse, HttpServer};
