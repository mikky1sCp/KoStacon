//! KoStacon P2P networking v0.2.0 (TCP + length-prefixed JSON).
//!
//! * headers-first sync (`GetHeaders`/`Headers`, then `GetBlocks`/`Blocks`);
//! * Dandelion++ transaction propagation (`StemTx` along one outbound peer,
//!   then `FluffTx` diffusion);
//! * peer discovery (`GetPeers`/`Peers`) and eclipse resistance (outbound and
//!   inbound connection limits, per-IP outbound diversity limit, anchor/seed
//!   peers that are always retried, bounded discovered-peer pool).
//!
//! The node supplies a [`NodeApi`] callback implementation; the network layer
//! never touches chain state directly.

pub mod network;
pub mod protocol;

pub use network::{DandelionConfig, Network, NetworkConfig, NetworkStats, NodeApi, PeerInfo};
pub use protocol::{
    encode_frame, read_frame, write_frame, FrameReader, Message, VersionMessage, MAX_FRAME_BYTES,
};
