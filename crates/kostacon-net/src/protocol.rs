//! P2P wire protocol v3: 4-byte big-endian length + JSON payload.
//!
//! v0.3.0 (`P2P_PROTOCOL_VERSION = 3`) messages:
//! * **headers-first sync**: `GetHeaders` / `Headers` announce and transfer
//!   chain headers before block bodies, then `GetBlocks`/`Blocks` or
//!   `GetBlock`/`Block` fetch bodies;
//! * **SPV transaction proofs**: `GetTxProof { txid }` asks a full node for an
//!   inclusion proof; the node answers with `TxProof { proof: Some(..) }`
//!   (transaction, block hash/height, leaf index, tx count, Merkle branch and
//!   Merkle root) or `TxProof { proof: None }` when the txid is unknown;
//! * **Dandelion++**: `StemTx` (single-peer stem, carries hop counter) and
//!   `FluffTx` (normal diffusion). `NewTx` is accepted as a legacy fluff alias
//!   for tooling but never emitted by v0.3.0 nodes;
//! * `GetPeers` / `Peers` address gossip (`.onion:port` addresses are accepted
//!   when the `tor` transport is active) and `Ping` / `Pong` liveness.
//!
//! v0.3.0 is not wire-compatible with v0.2.0: the handshake rejects peers with
//! a different `protocol` value.
//!
//! Two decoding styles are provided:
//! * [`read_frame`] / [`write_frame`] for blocking streams (tests, tools);
//! * [`FrameReader`] for non-blocking connection loops. It tolerates frames
//!   split across arbitrary `read` calls and partial reads, which is essential
//!   on platforms where timing out a socket read mid-frame would corrupt the
//!   stream position (notably Windows `SO_RCVTIMEO`).

use kostacon_core::types::{Block, BlockHeader, Hash32, Transaction, TxProof};
use serde::{Deserialize, Serialize};
use std::io::{self, Read, Write};

/// Hard cap for one frame (a block carries several range proofs).
pub const MAX_FRAME_BYTES: usize = 64 * 1024 * 1024;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct VersionMessage {
    pub protocol: u32,
    pub chain_id: Hash32,
    pub height: u64,
    pub tip: Hash32,
    /// Address this node listens on, for operator diagnostics and discovery.
    pub listen_addr: Option<String>,
    pub agent: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "type", content = "payload", rename_all = "snake_case")]
pub enum Message {
    Version(VersionMessage),
    /// Headers-first sync request: headers from `from_height` up to `limit`.
    GetHeaders {
        from_height: u64,
        limit: u32,
    },
    Headers {
        headers: Vec<BlockHeader>,
    },
    GetBlocks {
        from_height: u64,
        limit: u32,
    },
    Blocks {
        blocks: Vec<Block>,
    },
    GetBlock {
        hash: Hash32,
    },
    Block {
        block: Block,
    },
    NewBlock {
        block: Block,
    },
    /// Dandelion++ stem phase: relay to a single peer. `hops` starts at 0.
    StemTx {
        tx: Transaction,
        hops: u8,
    },
    /// Dandelion++ fluff phase: ordinary diffusion.
    FluffTx {
        tx: Transaction,
    },
    /// Legacy alias for `FluffTx` (accepted, never sent by v0.3.0 nodes).
    NewTx {
        tx: Transaction,
    },
    /// SPV request: inclusion proof for `txid` in the active chain.
    GetTxProof {
        txid: Hash32,
    },
    /// SPV response: `None` when the txid is unknown to the full node.
    TxProof {
        proof: Option<TxProof>,
    },
    GetPeers,
    Peers {
        addrs: Vec<String>,
    },
    Ping {
        nonce: u64,
    },
    Pong {
        nonce: u64,
    },
}

/// Serialize a message into a complete wire frame (length prefix + payload).
pub fn encode_frame(msg: &Message) -> io::Result<Vec<u8>> {
    let payload = serde_json::to_vec(msg)
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e.to_string()))?;
    if payload.is_empty() || payload.len() > MAX_FRAME_BYTES {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("frame too large: {} bytes", payload.len()),
        ));
    }
    let mut frame = Vec::with_capacity(4 + payload.len());
    frame.extend_from_slice(&(payload.len() as u32).to_be_bytes());
    frame.extend_from_slice(&payload);
    Ok(frame)
}

pub fn write_frame<W: Write>(w: &mut W, msg: &Message) -> io::Result<()> {
    let frame = encode_frame(msg)?;
    w.write_all(&frame)?;
    w.flush()
}

/// Blocking frame reader, for streams that are not driven by a non-blocking
/// connection loop. Reads the whole frame before returning, so an idle timeout
/// only applies while no bytes of the length prefix have arrived.
pub fn read_frame<R: Read>(r: &mut R) -> io::Result<Message> {
    let mut len_buf = [0u8; 4];
    let mut got = 0usize;
    while got < 4 {
        match r.read(&mut len_buf[got..]) {
            Ok(0) => {
                return Err(io::Error::new(
                    io::ErrorKind::UnexpectedEof,
                    "peer closed during frame length",
                ))
            }
            Ok(n) => got += n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => {
                if got == 0 {
                    return Err(e);
                }
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!("error in length prefix after {got}/4 bytes: {e}"),
                ));
            }
        }
    }
    let len = u32::from_be_bytes(len_buf) as usize;
    if len == 0 || len > MAX_FRAME_BYTES {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("invalid frame length {len}"),
        ));
    }
    let mut payload = vec![0u8; len];
    let mut filled = 0usize;
    while filled < len {
        match r.read(&mut payload[filled..]) {
            Ok(0) => {
                return Err(io::Error::new(
                    io::ErrorKind::UnexpectedEof,
                    "peer closed mid-frame",
                ))
            }
            Ok(n) => filled += n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!("error in payload after {filled}/{len} bytes: {e}"),
                ));
            }
        }
    }
    decode_payload(&payload)
}

fn decode_payload(payload: &[u8]) -> io::Result<Message> {
    serde_json::from_slice(payload)
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, format!("bad message: {e}")))
}

/// Incremental frame decoder for non-blocking sockets.
///
/// Feed bytes from [`FrameReader::push`] as they arrive and call
/// [`FrameReader::next_frame`] until it returns `Ok(None)`. Incomplete frames
/// stay buffered across calls, so read timeouts and slow senders can never
/// desynchronize the stream.
#[derive(Default)]
pub struct FrameReader {
    buf: Vec<u8>,
    /// Start offset of unconsumed bytes in `buf` (avoids O(n) drains per frame).
    start: usize,
}

impl FrameReader {
    pub fn new() -> Self {
        Self::default()
    }

    /// Append freshly read bytes.
    pub fn push(&mut self, bytes: &[u8]) {
        if self.start > 0 && self.start == self.buf.len() {
            self.buf.clear();
            self.start = 0;
        } else if self.start > 64 * 1024 && self.start * 2 >= self.buf.len() {
            self.buf.drain(..self.start);
            self.start = 0;
        }
        self.buf.extend_from_slice(bytes);
    }

    /// Number of buffered bytes not yet consumed (partial frame, if any).
    pub fn buffered(&self) -> usize {
        self.buf.len() - self.start
    }

    /// Decode the next complete frame, or `Ok(None)` if more bytes are needed.
    /// Returns an error for a malformed length prefix or payload.
    pub fn next_frame(&mut self) -> io::Result<Option<Message>> {
        let avail = &self.buf[self.start..];
        if avail.len() < 4 {
            return Ok(None);
        }
        let len = u32::from_be_bytes([avail[0], avail[1], avail[2], avail[3]]) as usize;
        if len == 0 || len > MAX_FRAME_BYTES {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("invalid frame length {len}"),
            ));
        }
        if avail.len() < 4 + len {
            return Ok(None);
        }
        let msg = decode_payload(&avail[4..4 + len])?;
        self.start += 4 + len;
        Ok(Some(msg))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Message {
        Message::GetHeaders {
            from_height: 7,
            limit: 64,
        }
    }

    #[test]
    fn frame_roundtrip_and_partial_reads() {
        let frame = encode_frame(&sample()).unwrap();
        // One byte at a time: the decoder must reassemble the frame.
        let mut reader = FrameReader::new();
        for (i, b) in frame.iter().enumerate() {
            reader.push(&[*b]);
            let decoded = reader.next_frame().unwrap();
            if i + 1 == frame.len() {
                let msg = decoded.expect("complete frame at last byte");
                assert!(matches!(
                    msg,
                    Message::GetHeaders {
                        from_height: 7,
                        limit: 64
                    }
                ));
            } else {
                assert!(decoded.is_none());
            }
        }
        assert_eq!(reader.buffered(), 0);

        // Two frames in one buffer are returned back to back.
        let mut both = frame.clone();
        both.extend_from_slice(&frame);
        let mut reader = FrameReader::new();
        reader.push(&both);
        assert!(reader.next_frame().unwrap().is_some());
        assert_eq!(reader.buffered(), frame.len());
        assert!(reader.next_frame().unwrap().is_some());
        assert!(reader.next_frame().unwrap().is_none());
        assert_eq!(reader.buffered(), 0);
    }

    #[test]
    fn rejects_zero_and_oversized_lengths_and_unknown_messages() {
        let mut reader = FrameReader::new();
        reader.push(&[0, 0, 0, 0]);
        assert!(reader.next_frame().is_err());
        let mut reader = FrameReader::new();
        reader.push(&[0xff, 0xff, 0xff, 0xff]);
        assert!(reader.next_frame().is_err());
        // Unknown message type rejected.
        let payload = b"{\"type\":\"bogus\"}";
        let mut frame = (payload.len() as u32).to_be_bytes().to_vec();
        frame.extend_from_slice(payload);
        let mut reader = FrameReader::new();
        reader.push(&frame);
        assert!(reader.next_frame().is_err());
        let _ = DecodeProbe;
    }

    struct DecodeProbe;
    impl DecodeProbe {
        #[allow(dead_code)]
        fn _unused(&self) -> VersionMessage {
            VersionMessage {
                protocol: kostacon_core::params::P2P_PROTOCOL_VERSION,
                chain_id: [0u8; 32],
                height: 0,
                tip: [0u8; 32],
                listen_addr: None,
                agent: "test".into(),
            }
        }
    }

    #[test]
    fn spv_tx_proof_messages_roundtrip() {
        let tx = kostacon_core::types::Transaction {
            version: kostacon_core::params::TX_VERSION,
            coinbase_height: None,
            fee_tier: 0,
            inputs: Vec::new(),
            outputs: Vec::new(),
            fee_commitment: None,
            fee_range_proof: None,
            tx_pub_key: [0u8; 32],
            coinbase_proof: None,
        };
        let proof = TxProof {
            tx: tx.clone(),
            block_hash: [7u8; 32],
            block_height: 42,
            leaf_index: 1,
            tx_count: 3,
            branch: vec![[9u8; 32]],
            merkle_root: [5u8; 32],
        };
        for msg in [
            Message::GetTxProof { txid: [3u8; 32] },
            Message::TxProof {
                proof: Some(proof.clone()),
            },
            Message::TxProof { proof: None },
        ] {
            let frame = encode_frame(&msg).unwrap();
            let decoded = read_frame(&mut std::io::Cursor::new(frame)).unwrap();
            let a = serde_json::to_value(&msg).unwrap();
            let b = serde_json::to_value(&decoded).unwrap();
            assert_eq!(a, b);
        }
        // Wire tags are snake_case `get_tx_proof` / `tx_proof`.
        let v = serde_json::to_value(Message::GetTxProof { txid: [0u8; 32] }).unwrap();
        assert_eq!(v["type"], "get_tx_proof");
        let v = serde_json::to_value(Message::TxProof { proof: None }).unwrap();
        assert_eq!(v["type"], "tx_proof");
    }

    #[test]
    fn blocking_read_frame_matches_wire_format() {
        let frame = encode_frame(&sample()).unwrap();
        let mut cursor = std::io::Cursor::new(frame);
        match read_frame(&mut cursor).unwrap() {
            Message::GetHeaders { from_height, limit } => {
                assert_eq!(from_height, 7);
                assert_eq!(limit, 64);
            }
            other => panic!("unexpected message: {other:?}"),
        }
    }
}
