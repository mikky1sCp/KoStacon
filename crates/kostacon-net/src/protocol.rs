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
//!   when the `tor` transport is active; hostnames are never resolved) and
//!   `Ping` / `Pong` liveness.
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

use crate::transport::is_valid_listen_addr;
use kostacon_core::types::{Block, BlockHeader, Hash32, Transaction, TxProof};
use serde::{Deserialize, Serialize};
use std::io::{self, Read, Write};

/// Hard cap for one frame.
///
/// This is not an arbitrary wire limit: a consensus-valid maximum block has
/// up to `MAX_BLOCK_TXS` (256) transactions, each with up to `MAX_TX_INPUTS`
/// (16) inputs of `MAX_RING_SIZE` (32) ring members and up to `MAX_TX_OUTPUTS`
/// (16) outputs with Bulletproof range proofs. Because v3 frames are JSON
/// (byte arrays become number arrays), that worst-case block serializes to
/// roughly 54 MB (see `worst_case_block_fits_in_frame_limit` below). 64 MiB is
/// the smallest power-of-two frame cap that still carries one such block with
/// headroom, so the cap cannot be lowered without rejecting valid blocks.
/// Memory safety therefore comes from `FrameReader`'s bounded, incremental
/// buffering plus the network layer's aggregate framing-memory budget, not
/// from this per-frame constant alone.
pub const MAX_FRAME_BYTES: usize = 64 * 1024 * 1024;

/// Maximum byte length of `VersionMessage::listen_addr` accepted from the wire.
pub const MAX_LISTEN_ADDR_BYTES: usize = 128;

/// Bytes a [`FrameReader`] may retain after its buffer has been consumed.
const FRAME_READER_RETAIN_BYTES: usize = 64 * 1024;

/// Reject messages that are structurally unacceptable before the node sees
/// them. The only currently validated field is the untrusted, unbounded
/// `Version.listen_addr`: it must be a bounded, syntactically valid
/// `host:port` (IP literal, v3 onion or DNS hostname, never resolved here).
fn validate_message(msg: &Message) -> io::Result<()> {
    if let Message::Version(v) = msg {
        if let Some(addr) = &v.listen_addr {
            if addr.len() > MAX_LISTEN_ADDR_BYTES || !is_valid_listen_addr(addr) {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "invalid Version listen_addr",
                ));
            }
        }
    }
    Ok(())
}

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
    validate_message(msg)?;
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
    let msg: Message = serde_json::from_slice(payload)
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, format!("bad message: {e}")))?;
    validate_message(&msg)?;
    Ok(msg)
}

/// Incremental frame decoder for non-blocking sockets.
///
/// Feed bytes from [`FrameReader::push`] as they arrive and call
/// [`FrameReader::next_frame`] until it returns `Ok(None)`. Incomplete frames
/// stay buffered across calls, so read timeouts and slow senders can never
/// desynchronize the stream.
///
/// The reader never allocates based on a length prefix it has not received
/// data for: `push` grows the buffer only by bytes actually read, and consumed
/// bytes are released (the backing allocation is dropped once a large frame
/// is drained) so a single connection cannot pin a multi-megabyte buffer
/// after its frame has been decoded. Callers that accept untrusted peers must
/// still apply an aggregate memory budget across connections; the [`crate`]
/// network loop does so via `FrameReservation`.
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
            self.reset_buffer();
        } else if self.start > 64 * 1024 && self.start * 2 >= self.buf.len() {
            self.compact();
        }
        // Reserve exactly what arrived: a forged length prefix must not make
        // this reader allocate the claimed frame size before it is received.
        self.buf.reserve_exact(bytes.len());
        self.buf.extend_from_slice(bytes);
    }

    /// Drop an empty buffer, freeing a large allocation left by a decoded
    /// frame instead of retaining its capacity on the connection.
    fn reset_buffer(&mut self) {
        if self.buf.capacity() > FRAME_READER_RETAIN_BYTES {
            self.buf = Vec::new();
        } else {
            self.buf.clear();
        }
        self.start = 0;
    }

    /// Drop already-consumed bytes and, when most of the allocation is dead,
    /// move the live tail into an exactly-sized buffer so capacity tracks the
    /// bytes that are actually still pending.
    fn compact(&mut self) {
        let remaining = self.buf.len() - self.start;
        if self.buf.capacity()
            > remaining
                .saturating_mul(2)
                .saturating_add(FRAME_READER_RETAIN_BYTES)
        {
            self.buf = self.buf[self.start..].to_vec();
        } else {
            self.buf.drain(..self.start);
        }
        self.start = 0;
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
        if self.start == self.buf.len() {
            self.reset_buffer();
        } else if self.start > 64 * 1024 && self.start * 2 >= self.buf.len() {
            self.compact();
        }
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

    fn raw_version_frame(listen_addr: Option<String>) -> Vec<u8> {
        let msg = Message::Version(VersionMessage {
            protocol: kostacon_core::params::P2P_PROTOCOL_VERSION,
            chain_id: [1u8; 32],
            height: 0,
            tip: [2u8; 32],
            listen_addr,
            agent: "probe".into(),
        });
        let payload = serde_json::to_vec(&msg).unwrap();
        let mut frame = (payload.len() as u32).to_be_bytes().to_vec();
        frame.extend_from_slice(&payload);
        frame
    }

    fn version_with_listen_addr(listen_addr: Option<String>) -> Message {
        Message::Version(VersionMessage {
            protocol: kostacon_core::params::P2P_PROTOCOL_VERSION,
            chain_id: [1u8; 32],
            height: 0,
            tip: [2u8; 32],
            listen_addr,
            agent: "probe".into(),
        })
    }

    #[test]
    fn version_listen_addr_length_and_format_are_enforced() {
        // Syntactically valid, bounded announcements still round-trip.
        let at_limit = format!("{}.{}:65535", "a".repeat(60), "b".repeat(61));
        assert_eq!(at_limit.len(), MAX_LISTEN_ADDR_BYTES);
        let onion = format!("{}.onion:18080", "a".repeat(56));
        for valid in [
            None,
            Some("127.0.0.1:18080".to_string()),
            Some("[::1]:18080".to_string()),
            Some("node.example.com:8333".to_string()),
            Some(onion),
            Some(at_limit),
        ] {
            let msg = version_with_listen_addr(valid.clone());
            let frame = encode_frame(&msg).expect("valid listen_addr must encode");
            let decoded = read_frame(&mut std::io::Cursor::new(&frame)).unwrap();
            let Message::Version(v) = decoded else {
                panic!("not a Version")
            };
            assert_eq!(v.listen_addr, valid);
        }

        // Overlong, ambiguous, port-less, port-zero and URL-shaped values are
        // rejected both by our encoder and by the wire parser.
        let overlong = format!("{}.{}:65535", "a".repeat(60), "b".repeat(62));
        assert_eq!(overlong.len(), MAX_LISTEN_ADDR_BYTES + 1);
        for invalid in [
            overlong,
            "a".repeat(4096),
            "bad host:8333".to_string(),
            "127.0.0.1".to_string(),
            "127.0.0.1:0".to_string(),
            "127.0.0.1:99999".to_string(),
            "http://127.0.0.1:8333".to_string(),
            "node\n.example:8333".to_string(),
            "[::1]".to_string(),
            "-bad.example:8333".to_string(),
        ] {
            let msg = version_with_listen_addr(Some(invalid.clone()));
            assert!(
                encode_frame(&msg).is_err(),
                "encoder must reject listen_addr {invalid:?}"
            );
            let raw = raw_version_frame(Some(invalid.clone()));
            let mut reader = FrameReader::new();
            reader.push(&raw);
            assert!(
                reader.next_frame().is_err(),
                "FrameReader must reject listen_addr {invalid:?}"
            );
            assert!(
                read_frame(&mut std::io::Cursor::new(&raw)).is_err(),
                "read_frame must reject listen_addr {invalid:?}"
            );
        }
    }

    #[test]
    fn frame_reader_never_preallocates_from_an_untrusted_length() {
        let mut wire = (MAX_FRAME_BYTES as u32).to_be_bytes().to_vec();
        wire.extend_from_slice(&[b'x'; 8]);
        let mut reader = FrameReader::new();
        reader.push(&wire);
        assert_eq!(reader.buffered(), 12);
        // A 64 MiB length prefix with 8 payload bytes must not reserve 64 MiB.
        assert!(
            reader.buf.capacity() < 1024 * 1024,
            "capacity {} follows the claimed length instead of received bytes",
            reader.buf.capacity()
        );
        assert!(reader.next_frame().unwrap().is_none());
    }

    #[test]
    fn frame_reader_releases_a_large_buffer_after_decoding() {
        let addrs = vec!["127.0.0.1:18080".to_string(); 20_000];
        let frame = encode_frame(&Message::Peers { addrs }).unwrap();
        assert!(frame.len() > 256 * 1024);
        let mut reader = FrameReader::new();
        reader.push(&frame);
        let decoded = reader.next_frame().unwrap().expect("complete frame");
        assert!(matches!(decoded, Message::Peers { .. }));
        assert_eq!(reader.buffered(), 0);
        assert!(
            reader.buf.capacity() <= FRAME_READER_RETAIN_BYTES,
            "decoded frame left {} bytes of capacity pinned",
            reader.buf.capacity()
        );
    }

    /// The per-frame cap is justified by the largest consensus-valid block.
    /// This constructs the worst-case JSON encoding (max block transactions,
    /// max inputs/ring size and max outputs/proof size, all byte values 255 so
    /// every array element uses the longest decimal form) and pins the result
    /// below `MAX_FRAME_BYTES`.
    #[test]
    fn worst_case_block_fits_in_frame_limit() {
        use kostacon_core::params::{MAX_BLOCK_TXS, MAX_RING_SIZE, MAX_TX_INPUTS, MAX_TX_OUTPUTS};
        use kostacon_core::types::{
            Commitment, OutPoint, RangeProof, RingSignature, Transaction, TxInput, TxOutput,
        };
        let range_proof = || RangeProof {
            a: [255u8; 32],
            s: [255u8; 32],
            t1: [255u8; 32],
            t2: [255u8; 32],
            taux: [255u8; 32],
            mu: [255u8; 32],
            t_hat: [255u8; 32],
            ip_a: [255u8; 32],
            ip_b: [255u8; 32],
            l: vec![[255u8; 32]; 6],
            r: vec![[255u8; 32]; 6],
        };
        let input = TxInput {
            ring: vec![
                OutPoint {
                    txid: [255u8; 32],
                    index: u32::MAX,
                };
                MAX_RING_SIZE
            ],
            key_image: [255u8; 32],
            commitment: Commitment([255u8; 32]),
            signature: RingSignature {
                c1: [255u8; 32],
                d: [255u8; 32],
                s: vec![[255u8; 32]; MAX_RING_SIZE],
            },
        };
        let output = TxOutput {
            stealth_pub: [255u8; 32],
            commitment: Commitment([255u8; 32]),
            enc_amount: [255u8; 8],
            range_proof: range_proof(),
        };
        let tx = Transaction {
            version: 255,
            coinbase_height: None,
            fee_tier: 255,
            inputs: vec![input; MAX_TX_INPUTS],
            outputs: vec![output; MAX_TX_OUTPUTS],
            fee_commitment: Some(Commitment([255u8; 32])),
            fee_range_proof: Some(range_proof()),
            tx_pub_key: [255u8; 32],
            coinbase_proof: None,
        };
        let block = Block {
            header: BlockHeader {
                version: u32::MAX,
                height: u64::MAX,
                prev_hash: [255u8; 32],
                merkle_root: [255u8; 32],
                timestamp: u64::MAX,
                difficulty_bits: u32::MAX,
                nonce: u64::MAX,
                pouw_root: [255u8; 32],
            },
            transactions: vec![tx; MAX_BLOCK_TXS],
        };
        let frame = encode_frame(&Message::Blocks {
            blocks: vec![block],
        })
        .expect("a maximum-size block must fit one frame");
        // Measured headroom is ~10 MiB; the exact serialized size is deliberately
        // asserted as a floor so shrinking the cap below a valid block fails.
        assert!(frame.len() > 50 * 1024 * 1024);
        assert!(
            frame.len() <= MAX_FRAME_BYTES,
            "maximum block frame {} exceeds MAX_FRAME_BYTES {}",
            frame.len(),
            MAX_FRAME_BYTES
        );
    }
}
