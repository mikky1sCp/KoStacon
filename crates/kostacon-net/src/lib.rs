//! KoStacon P2P networking v0.3.0.
//!
//! * pluggable [`Transport`] abstraction: [`TcpTransport`] (default) and
//!   [`TorTransport`] (`tor` feature) which dials `.onion:port` peers through a
//!   local SOCKS5 proxy (tor/arti) while clearnet peers use direct TCP;
//! * headers-first sync (`GetHeaders`/`Headers`, then `GetBlocks`/`Blocks`) and
//!   SPV inclusion proofs (`GetTxProof`/`TxProof`);
//! * Dandelion++ transaction propagation (`StemTx` along one outbound peer,
//!   then `FluffTx` diffusion) with epochs (time or block based rotation),
//!   per-hop fluff probability `p_fluff` (default 0.1) and aggregate-only
//!   logging;
//! * peer discovery (`GetPeers`/`Peers`) and eclipse resistance (outbound and
//!   inbound connection limits, per-IP outbound diversity limit, anchor/seed
//!   peers that are always retried, bounded discovered-peer pool).
//!
//! The node supplies a [`NodeApi`] callback implementation; the network layer
//! never touches chain state directly.

#![forbid(unsafe_code)]

pub mod network;
pub mod protocol;
pub mod scoring;
pub mod transport;

pub use network::{
    DandelionConfig, Network, NetworkConfig, NetworkStats, NodeApi, PeerInfo, RateLimitConfig,
};
pub use protocol::{
    encode_frame, read_frame, write_frame, FrameReader, Message, VersionMessage, MAX_FRAME_BYTES,
};
pub use scoring::{
    PeerEvent, PeerScore, PeerScoring, TokenBucket, BAN_SECS, BAN_THRESHOLD, INITIAL_SCORE,
    MAX_SCORE, VIOLATION_PENALTY,
};
#[cfg(feature = "tor")]
pub use transport::TorTransport;
pub use transport::{
    is_onion_addr, is_onion_host, is_valid_peer_addr, split_host_port, Connection, Listener,
    TcpTransport, Transport, TransportChoice,
};
