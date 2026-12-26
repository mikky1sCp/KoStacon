//! KoStacon P2P networking (TCP + length-prefixed JSON, gossip + sync).
//!
//! v0.1.0 uses configured seed peers only. The protocol supports by-hash block
//! fetching, so a node can attach side branches learned from a peer and perform
//! a heaviest-chain reorganization. Dandelion++ stem/fluff propagation and
//! automatic peer discovery are left for later versions.

pub mod network;
pub mod protocol;

pub use network::{Network, NetworkConfig, NodeApi, PeerInfo};
pub use protocol::{
    encode_frame, read_frame, write_frame, FrameReader, Message, VersionMessage, MAX_FRAME_BYTES,
};
