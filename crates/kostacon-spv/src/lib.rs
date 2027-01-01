//! KoStacon SPV (Simplified Payment Verification) client — v0.3.0.
//!
//! An SPV client stores **block headers only** and fetches Merkle inclusion
//! proofs for transactions of interest from full nodes over the v3 P2P
//! protocol (`GetTxProof` -> `TxProof`). It never downloads full blocks or
//! maintains a UTXO set. This module is a synchronous, standard-library-only
//! client intended for wallets, tests and audit review.
//!
//! ## What the client verifies
//!
//! 1. **Trusted genesis**: [`SPVClient::connect`] validates the supplied
//!    genesis block with [`kostacon_core::validation::validate_genesis`] under
//!    the configured consensus engine. The genesis hash is the network
//!    `chain_id`.
//! 2. **Handshake**: the peer must speak [`P2P_PROTOCOL_VERSION`] with the same
//!    `chain_id`.
//! 3. **Headers** ([`SPVClient::sync_headers`]): for every header in
//!    height order the client checks block version, sequential height,
//!    `prev_hash` linkage to the previous accepted header, non-decreasing
//!    timestamp, **difficulty continuity** (`engine.expected_difficulty_bits`
//!    over the accepted header chain — LWMA for PoW, cost-aware LWMA for PoUW),
//!    **proof of work** (`engine.verify_pow`: SHA-256 target for PoW; matmul
//!    root recomputation + Blake3 target for PoUW) and a non-zero Merkle root.
//! 4. **Inclusion proof** ([`SPVClient::fetch_tx_proof`]): `txid(tx) == txid`
//!    requested; the proof's `block_hash` equals the hash of the accepted
//!    header at `block_height`; the header's `merkle_root` equals the proof's
//!    root; [`kostacon_core::merkle::verify_merkle_branch`] accepts the branch;
//!    and the transaction passes [`validate_spv_transaction`] (full coinbase
//!    validation for coinbase transactions; for regular transactions:
//!    version/shape, stealth keys, Pedersen commitment well-formedness,
//!    Bulletproofs range proofs for every output and the fee,
//!    `sum(C_in) == sum(C_out) + C_fee`, well-formed key images and no
//!    duplicate key image inside the transaction).
//! 5. **View-key output scanning** ([`SPVClient::scan_transaction_view`]):
//!    outputs are recognised with the wallet's per-address **view secrets**
//!    via `kostacon_crypto::stealth::recover_output_view`; ownership is
//!    accepted only when the recovered `(amount, blinding)` opens the
//!    on-chain Pedersen commitment and the output's range proof verifies.
//!
//! ## Documented limits (read before relying on SPV)
//!
//! * A header-only client **cannot verify full block validity**: coinbase
//!   subsidy/equality for other coinbases, ring member existence/maturity and
//!   CLSAG signatures depend on the chain's UTXO set. The client verifies PoW
//!   and difficulty on every header, so forging a header requires the
//!   network's work; a malicious peer could still relay headers whose
//!   transactions are individually well-formed but reference non-existent
//!   ring members. Use `tx_count` only as informational (Merkle branches do
//!   not cryptographically bind it in the duplicated-last tree; the root is
//!   what is verified).
//! * Regular transactions are validated for **confidential balance and range
//!   proofs**, not for CLSAG validity. Key images are checked for encoding and
//!   intra-transaction uniqueness only.
//! * The client learns which `txid`s it asks for, so the queried peer can
//!   correlate requests with the wallet unless the connection itself is
//!   anonymised (e.g. routed through Tor at the network layer).
//! * Output scanning is **view-only**: owned outputs are reported with
//!   amount, blinding and address index. Spent status is unknown (no key
//!   images are derivable without the spend key and spent key images are not
//!   part of proofs); a wallet must treat recognised outputs as unspent until
//!   it can spend them or consult a full node.
//! * No bloom filters / private information retrieval: requests are explicit
//!   per transaction.
//! * Reorg handling: headers are append-only in this client. A peer serving a
//!   fork with more work cannot be followed without reconnecting with a
//!   different peer or extending this client (documented limitation).
//! * `.onion` peers are not dialled directly by the SPV client (plain TCP
//!   only; run it behind a Tor proxy / torsocks if needed).

#![forbid(unsafe_code)]

use kostacon_core::consensus::ConsensusEngine;
use kostacon_core::encode::header_hash;
use kostacon_core::error::CoreError;
use kostacon_core::merkle::verify_merkle_branch;
use kostacon_core::params::{
    block_subsidy, fee_tier_threshold, BLOCK_VERSION, MAX_FEE_TIER, MAX_FUTURE_DRIFT_SECS,
    MAX_RING_SIZE, MAX_TX_INPUTS, MAX_TX_OUTPUTS, MIN_RING_SIZE, P2P_PROTOCOL_VERSION, TX_VERSION,
};
use kostacon_core::types::{Block, BlockHeader, Hash32, OutPoint, Transaction, TxProof};
use kostacon_core::validation::{validate_coinbase, validate_genesis};
use kostacon_crypto::batch::{verify_range_batch, RangeBatchItem};
use kostacon_crypto::hash::{decompress_non_identity, hex_encode};
use kostacon_crypto::stealth::{recover_output_view, validate_stealth_pub};
use kostacon_crypto::{hash::scalar_to_bytes, BulletproofRangeProof, RangeProofScheme};
use kostacon_net::protocol::{read_frame, write_frame, Message, VersionMessage};
use kostacon_wallet::Wallet;
use serde::{Deserialize, Serialize};
use std::io::Write;
use std::net::TcpStream;
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// User agent advertised by the SPV client in the P2P `Version` handshake.
pub const SPV_AGENT: &str = concat!("kostacon-spv/", env!("CARGO_PKG_VERSION"));
/// Maximum headers requested per `GetHeaders` round.
pub const SPV_HEADER_BATCH: u32 = 64;
/// Default socket read timeout.
pub const SPV_DEFAULT_TIMEOUT: Duration = Duration::from_secs(30);

/// Output recognised as owned by the wallet via view-key scanning.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SpvOutput {
    pub txid: String,
    pub output_index: u32,
    pub address_index: u32,
    pub amount: u64,
    pub height: u64,
    pub coinbase: bool,
    /// Hex-encoded Pedersen commitment of the output.
    pub commitment: String,
    /// Hex-encoded blinding factor recovered with the view key.
    pub blinding: String,
    /// Hex-encoded one-time stealth public key of the output.
    pub stealth_pub: String,
    /// Always `None` in view-only SPV scanning (documented limitation).
    pub spent: Option<bool>,
    /// Always `None` in view-only SPV scanning (no spend key / key images).
    pub key_image: Option<String>,
}

/// Result of [`SPVClient::sync_headers`].
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct HeadersSyncReport {
    /// Number of headers accepted in this sync call.
    pub accepted: u64,
    /// Height before the sync started.
    pub from_height: u64,
    /// Height after the sync finished.
    pub to_height: u64,
    /// Number of `GetHeaders` rounds performed.
    pub rounds: u32,
    /// Height advertised by the peer in its `Version` message.
    pub peer_height: u64,
}

/// SPV transaction verification failure is reported as
/// [`CoreError::InvalidTransaction`] / [`CoreError::InvalidBlock`] /
/// [`CoreError::Consensus`]; transport and protocol problems as
/// [`CoreError::Network`].
fn net_err(msg: impl Into<String>) -> CoreError {
    CoreError::Network(msg.into())
}

fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// Header-only SPV client connected to a single full-node peer over TCP.
pub struct SPVClient {
    engine: Arc<dyn ConsensusEngine>,
    stream: TcpStream,
    chain_id: Hash32,
    /// Accepted header chain `0..=tip` (index = height).
    headers: Vec<BlockHeader>,
    /// Parallel header hashes (`hashes[i] == header_hash(&headers[i])`).
    hashes: Vec<Hash32>,
    peer_height: u64,
    peer_agent: String,
    /// Cache of verified (txid -> block height) SPV proofs (v0.6.0). A proof
    /// already verified against the accepted header chain is not re-verified
    /// on repeated queries.
    verified_proofs: std::collections::HashMap<Hash32, (u64, Hash32, Hash32)>,
}

impl SPVClient {
    /// Connect to `peer_addr` (`host:port`), validate `genesis` under `engine`
    /// and perform the v3 P2P version handshake.
    pub fn connect(
        peer_addr: &str,
        genesis: &Block,
        engine: Arc<dyn ConsensusEngine>,
    ) -> Result<Self, CoreError> {
        validate_genesis(genesis, engine.as_ref())?;
        let chain_id = genesis.hash();
        let mut stream = TcpStream::connect(peer_addr)
            .map_err(|e| net_err(format!("connect SPV peer {peer_addr}: {e}")))?;
        let _ = stream.set_nodelay(true);
        stream
            .set_read_timeout(Some(SPV_DEFAULT_TIMEOUT))
            .map_err(|e| net_err(e.to_string()))?;
        stream
            .set_write_timeout(Some(Duration::from_secs(10)))
            .map_err(|e| net_err(e.to_string()))?;

        let version = VersionMessage {
            protocol: P2P_PROTOCOL_VERSION,
            chain_id,
            height: 0,
            tip: [0u8; 32],
            listen_addr: None,
            agent: SPV_AGENT.to_string(),
        };
        write_frame(&mut stream, &Message::Version(version))
            .map_err(|e| net_err(format!("send Version: {e}")))?;
        stream.flush().map_err(|e| net_err(e.to_string()))?;

        // The full node sends its Version first after accepting the socket.
        let mut client = Self {
            engine,
            stream,
            chain_id,
            headers: vec![genesis.header.clone()],
            hashes: vec![chain_id],
            peer_height: 0,
            peer_agent: String::new(),
            verified_proofs: std::collections::HashMap::new(),
        };
        let remote = match read_frame(&mut client.stream)
            .map_err(|e| net_err(format!("read peer Version: {e}")))?
        {
            Message::Version(v) => v,
            other => {
                return Err(net_err(format!(
                    "expected Version as first message from peer, got {other:?}"
                )))
            }
        };
        if remote.protocol != P2P_PROTOCOL_VERSION {
            return Err(net_err(format!(
                "peer speaks P2P protocol {}, this SPV client requires {}",
                remote.protocol, P2P_PROTOCOL_VERSION
            )));
        }
        if remote.chain_id != chain_id {
            return Err(net_err(format!(
                "peer chain_id {} does not match genesis hash {}",
                hex_encode(&remote.chain_id),
                hex_encode(&chain_id)
            )));
        }
        client.peer_height = remote.height;
        client.peer_agent = remote.agent;
        Ok(client)
    }

    /// Accepted header at `height`, if synced that far.
    pub fn header_at(&self, height: u64) -> Option<&BlockHeader> {
        self.headers.get(height as usize)
    }

    /// Hash of the accepted header at `height`.
    pub fn hash_at(&self, height: u64) -> Option<Hash32> {
        self.hashes.get(height as usize).copied()
    }

    /// All accepted headers (index = height).
    pub fn headers(&self) -> &[BlockHeader] {
        &self.headers
    }

    /// Height of the best accepted header.
    pub fn height(&self) -> u64 {
        (self.headers.len() as u64).saturating_sub(1)
    }

    /// Hash of the best accepted header.
    pub fn tip_hash(&self) -> Hash32 {
        *self
            .hashes
            .last()
            .expect("genesis header is always present")
    }

    pub fn chain_id(&self) -> Hash32 {
        self.chain_id
    }

    /// Height advertised by the peer in its `Version` handshake (static).
    pub fn peer_height(&self) -> u64 {
        self.peer_height
    }

    pub fn peer_agent(&self) -> &str {
        &self.peer_agent
    }

    /// True when the accepted header height is at least the peer's advertised
    /// height. A stale advertised height does not mean the chain stopped.
    pub fn is_synced_to_peer_height(&self) -> bool {
        self.height() >= self.peer_height
    }

    /// Send `msg` to the peer.
    fn send(&mut self, msg: &Message) -> Result<(), CoreError> {
        write_frame(&mut self.stream, msg).map_err(|e| net_err(format!("send P2P frame: {e}")))?;
        self.stream.flush().map_err(|e| net_err(e.to_string()))
    }

    /// Read frames until `predicate` matches, answering maintenance requests
    /// (Ping -> Pong, GetHeaders/GetPeers -> empty responses) and ignoring
    /// unrelated gossip (NewBlock, transactions, block bodies).
    fn read_until<F>(&mut self, mut predicate: F) -> Result<Message, CoreError>
    where
        F: FnMut(&Message) -> bool,
    {
        // Bounded loop: unrelated gossip must not stall the client forever.
        for _ in 0..10_000 {
            let msg = read_frame(&mut self.stream)
                .map_err(|e| net_err(format!("read P2P frame: {e}")))?;
            if predicate(&msg) {
                return Ok(msg);
            }
            match &msg {
                Message::Ping { nonce } => {
                    let nonce = *nonce;
                    self.send(&Message::Pong { nonce })?;
                }
                Message::GetHeaders { .. } => {
                    // SPV clients do not serve header ranges.
                    self.send(&Message::Headers {
                        headers: Vec::new(),
                    })?;
                }
                Message::GetPeers => {
                    self.send(&Message::Peers { addrs: Vec::new() })?;
                }
                Message::GetTxProof { .. } => {
                    // SPV clients do not serve proofs; answer "unknown".
                    self.send(&Message::TxProof { proof: None })?;
                }
                _ => {}
            }
        }
        Err(net_err(
            "too many unrelated P2P messages while waiting for a reply",
        ))
    }

    /// Synchronise headers from the current height to the peer's tip.
    ///
    /// Batches `GetHeaders { from_height, limit: SPV_HEADER_BATCH }` until the
    /// peer returns an empty `Headers` message. Each header is validated
    /// before it is appended; on the first invalid header the error is
    /// returned and the chain stops at the last valid height.
    ///
    /// v0.6.0 pipelining: while the current batch is being validated the next
    /// `GetHeaders` request is already on the wire, so header download and
    /// validation overlap and one full round-trip is hidden per batch. The
    /// next request is only sent when the peer's advertised height can cover
    /// it; TCP's ordered responses keep the mapping unambiguous. A peer that
    /// under-delivers before its advertised tip causes the next header check
    /// to fail as a broken chain (same outcome as the non-pipelined loop).
    pub fn sync_headers(&mut self) -> Result<HeadersSyncReport, CoreError> {
        let from_height = self.height();
        let mut accepted = 0u64;
        let mut rounds = 0u32;
        let mut pending: Option<Vec<BlockHeader>> = None;
        loop {
            let next = self.headers.len() as u64;
            if pending.is_none() {
                self.send(&Message::GetHeaders {
                    from_height: next,
                    limit: SPV_HEADER_BATCH,
                })?;
                rounds = rounds.saturating_add(1);
                let batch = match self.read_until(|m| matches!(m, Message::Headers { .. }))? {
                    Message::Headers { headers } => headers,
                    _ => unreachable!("predicate matched Headers"),
                };
                pending = Some(batch);
            }
            let batch = pending.take().expect("batch was just ensured");
            if batch.is_empty() {
                break;
            }
            // The first header after this batch has height
            // `next + batch.len()`. Request it now when the peer advertises
            // that height, then validate this batch while it is in flight.
            let prefetch_from = next + batch.len() as u64;
            let prefetched = self.peer_height >= prefetch_from;
            if prefetched {
                self.send(&Message::GetHeaders {
                    from_height: prefetch_from,
                    limit: SPV_HEADER_BATCH,
                })?;
                rounds = rounds.saturating_add(1);
            }
            for header in batch {
                self.validate_next_header(&header)?;
                self.hashes.push(header_hash(&header));
                self.headers.push(header);
                accepted += 1;
            }
            if prefetched {
                pending = Some(
                    match self.read_until(|m| matches!(m, Message::Headers { .. }))? {
                        Message::Headers { headers } => headers,
                        _ => unreachable!("predicate matched Headers"),
                    },
                );
            }
        }
        Ok(HeadersSyncReport {
            accepted,
            from_height,
            to_height: self.height(),
            rounds,
            peer_height: self.peer_height,
        })
    }

    /// Validate `header` as the direct child of the current accepted tip.
    fn validate_next_header(&self, header: &BlockHeader) -> Result<(), CoreError> {
        self.validate_next_header_at(header, unix_now())
    }

    /// Timestamp bound variant with an explicit `now` for deterministic tests.
    fn validate_next_header_at(&self, header: &BlockHeader, now: u64) -> Result<(), CoreError> {
        let expected_height = self.headers.len() as u64;
        if header.version != BLOCK_VERSION {
            return Err(CoreError::Consensus(format!(
                "SPV header at height {expected_height}: block version {} is not {BLOCK_VERSION}",
                header.version
            )));
        }
        if header.height != expected_height {
            return Err(CoreError::Consensus(format!(
                "SPV header height {} does not follow accepted height {}",
                header.height, expected_height
            )));
        }
        let parent = self
            .headers
            .last()
            .ok_or_else(|| CoreError::Consensus("SPV header chain has no genesis".into()))?;
        let expected_prev = *self.hashes.last().expect("parallel hashes");
        if header.prev_hash != expected_prev {
            return Err(CoreError::Consensus(format!(
                "SPV header at height {}: prev_hash {} does not match accepted tip {}",
                header.height,
                hex_encode(&header.prev_hash),
                hex_encode(&expected_prev)
            )));
        }
        if header.timestamp < parent.timestamp {
            return Err(CoreError::Consensus(format!(
                "SPV header at height {}: timestamp older than parent",
                header.height
            )));
        }
        if header.timestamp > now.saturating_add(MAX_FUTURE_DRIFT_SECS) {
            return Err(CoreError::Consensus(format!(
                "SPV header at height {}: timestamp too far in the future",
                header.height
            )));
        }
        // Difficulty continuity: the same LWMA / cost-aware LWMA rule the full
        // node enforces for the active engine.
        let expected_bits = self.engine.expected_difficulty_bits(&self.headers);
        if header.difficulty_bits != expected_bits {
            return Err(CoreError::Consensus(format!(
                "SPV header at height {}: difficulty bits {} != expected {}",
                header.height, header.difficulty_bits, expected_bits
            )));
        }
        if !self.engine.verify_pow(header) {
            return Err(CoreError::Consensus(format!(
                "SPV header at height {}: proof of work does not meet target (engine {})",
                header.height,
                self.engine.name()
            )));
        }
        if header.merkle_root == [0u8; 32] {
            return Err(CoreError::Consensus(format!(
                "SPV header at height {}: zero merkle root",
                header.height
            )));
        }
        Ok(())
    }

    /// Fetch and verify a Merkle inclusion proof for `txid`.
    ///
    /// Returns `Ok(None)` when the peer explicitly answers that the txid is
    /// unknown (`TxProof { proof: None }`). Returns an error when the proof is
    /// malformed or fails any SPV check.
    /// Number of SPV proofs in the verified-proof cache.
    pub fn verified_proof_count(&self) -> usize {
        self.verified_proofs.len()
    }

    /// Verify a batch of proofs against the accepted header chain (v0.6.0).
    /// Stops at the first invalid proof and returns its index.
    pub fn verify_tx_proofs_batch(
        &mut self,
        proofs: &[(Hash32, TxProof)],
    ) -> Result<(), (usize, CoreError)> {
        for (i, (txid, proof)) in proofs.iter().enumerate() {
            self.verify_tx_proof(txid, proof).map_err(|e| (i, e))?;
        }
        Ok(())
    }

    pub fn fetch_tx_proof(&mut self, txid: &Hash32) -> Result<Option<TxProof>, CoreError> {
        self.send(&Message::GetTxProof { txid: *txid })?;
        let proof = match self.read_until(|m| matches!(m, Message::TxProof { .. }))? {
            Message::TxProof { proof, .. } => proof,
            _ => unreachable!("predicate matched TxProof"),
        };
        let Some(proof) = proof else {
            return Ok(None);
        };
        self.verify_tx_proof(txid, &proof)?;
        Ok(Some(proof))
    }

    /// Verify a proof received out-of-band against the accepted header chain.
    pub fn verify_tx_proof(&mut self, txid: &Hash32, proof: &TxProof) -> Result<(), CoreError> {
        let actual_txid = proof.tx.txid();
        if actual_txid != *txid {
            return Err(CoreError::InvalidTransaction(format!(
                "SPV proof txid mismatch: requested {}, proof carries {}",
                hex_encode(txid),
                hex_encode(&actual_txid)
            )));
        }
        let Some(header) = self.headers.get(proof.block_height as usize) else {
            return Err(CoreError::InvalidBlock(format!(
                "SPV proof references block height {} above synced tip {}",
                proof.block_height,
                self.height()
            )));
        };
        let expected_hash = self.hashes[proof.block_height as usize];
        if proof.block_hash != expected_hash {
            return Err(CoreError::InvalidBlock(format!(
                "SPV proof block_hash {} does not match accepted header {} at height {}",
                hex_encode(&proof.block_hash),
                hex_encode(&expected_hash),
                proof.block_height
            )));
        }
        if header.merkle_root != proof.merkle_root {
            return Err(CoreError::InvalidBlock(format!(
                "SPV proof merkle_root {} does not match header merkle root {}",
                hex_encode(&proof.merkle_root),
                hex_encode(&header.merkle_root)
            )));
        }
        if !verify_merkle_branch(
            txid,
            proof.leaf_index,
            proof.tx_count,
            &proof.branch,
            &header.merkle_root,
        ) {
            return Err(CoreError::InvalidBlock(format!(
                "SPV Merkle branch invalid for txid {} (leaf {} of {}, root {})",
                hex_encode(txid),
                proof.leaf_index,
                proof.tx_count,
                hex_encode(&header.merkle_root)
            )));
        }
        // Cached verification is consulted only after the txid, accepted
        // header binding and Merkle branch (including leaf index, tx count and
        // branch length) have been checked. A cache hit therefore never
        // bypasses structural or Merkle verification; it only avoids repeating
        // the expensive transaction range-proof validation for the identical
        // verified proof tuple.
        if self.verified_proofs.get(txid)
            == Some(&(proof.block_height, proof.block_hash, proof.merkle_root))
        {
            return Ok(());
        }
        validate_spv_transaction(&proof.tx, proof.block_height)?;
        self.verified_proofs.insert(
            *txid,
            (proof.block_height, proof.block_hash, proof.merkle_root),
        );
        Ok(())
    }

    /// View-key scan of a transaction received in a verified proof.
    ///
    /// Every allocated wallet address (main + subaddresses) is tried with its
    /// view secret; an output is accepted only if ECDH recognition succeeds,
    /// the recovered `(amount, blinding)` opens the on-chain Pedersen
    /// commitment, and the output's Bulletproof range proof verifies. No spend
    /// secret or spend key is used.
    pub fn scan_transaction_view(
        &self,
        wallet: &Wallet,
        tx: &Transaction,
        height: u64,
    ) -> Vec<SpvOutput> {
        let txid = tx.txid();
        let coinbase = tx.is_coinbase();
        // Collect candidate outputs whose ECDH recognition + Pedersen opening
        // succeed, then verify their range proofs in one parallel batch
        // (v0.6.0 SPV range-proof integration).
        struct Candidate {
            out: SpvOutput,
            commitment: kostacon_crypto::commitment::Commitment,
            proof: kostacon_crypto::range::RangeProof,
        }
        let mut candidates: Vec<Candidate> = Vec::new();
        for (i, output) in tx.outputs.iter().enumerate() {
            for addr_idx in 0..wallet.address_count() {
                let addr_idx = addr_idx as u32;
                let (view_secret, _base_spend) = wallet.secrets_at(addr_idx);
                let address = wallet.address_at(addr_idx);
                let Ok(Some(rec)) = recover_output_view(
                    &view_secret,
                    &address,
                    &tx.tx_pub_key,
                    i as u32,
                    &output.stealth_pub,
                    &output.enc_amount,
                    &output.commitment,
                ) else {
                    continue;
                };
                candidates.push(Candidate {
                    out: SpvOutput {
                        txid: hex_encode(&txid),
                        output_index: i as u32,
                        address_index: addr_idx,
                        amount: rec.amount,
                        height,
                        coinbase,
                        commitment: hex_encode(output.commitment.as_bytes()),
                        blinding: hex_encode(&scalar_to_bytes(&rec.blinding)),
                        stealth_pub: hex_encode(&output.stealth_pub),
                        spent: None,
                        key_image: None,
                    },
                    commitment: output.commitment,
                    proof: output.range_proof.clone(),
                });
                break;
            }
        }
        if candidates.is_empty() {
            return Vec::new();
        }
        let batch: Vec<RangeBatchItem> = candidates
            .iter()
            .map(|c| RangeBatchItem {
                commitment: c.commitment,
                proof: c.proof.clone(),
            })
            .collect();
        // A caller-supplied unverified transaction must not produce a false
        // positive: if any range proof fails, fall back to per-candidate
        // verification so valid outputs are still reported and invalid ones
        // are dropped.
        let all_valid = verify_range_batch(&batch).is_ok();
        let mut out = Vec::new();
        for (i, c) in candidates.into_iter().enumerate() {
            let ok = if all_valid {
                true
            } else {
                BulletproofRangeProof::verify(&c.commitment, &c.proof)
            };
            let _ = i;
            if ok {
                out.push(c.out);
            }
        }
        out
    }

    /// Fetch a proof for `txid`, verify it, and view-key scan it against
    /// `wallet`. Returns `Ok(None)` if the peer does not know the txid.
    pub fn fetch_and_scan(
        &mut self,
        wallet: &Wallet,
        txid: &Hash32,
    ) -> Result<Option<(TxProof, Vec<SpvOutput>)>, CoreError> {
        let Some(proof) = self.fetch_tx_proof(txid)? else {
            return Ok(None);
        };
        let found = self.scan_transaction_view(wallet, &proof.tx, proof.block_height);
        Ok(Some((proof, found)))
    }
}

/// Validate a transaction contained in an SPV proof without a UTXO set.
///
/// * **Coinbase**: full [`validate_coinbase`] with the deterministic subsidy
///   for `height`.
/// * **Regular**: version and shape (non-coinbase fields, input/output counts
///   and ring sizes), valid transaction public key, fee tier bound, every
///   output's stealth key / non-identity commitment / Bulletproof range proof,
///   fee commitment and fee-tier range proof (`fee >= threshold`), valid
///   input commitments and key images, no duplicate key image inside the
///   transaction, and the confidential balance equation
///   `sum(C_in) == sum(C_out) + C_fee`.
///
/// **Not checked** (documented SPV limits): whether ring members exist and
/// are unlocked at `height`, CLSAG signature validity against those members,
/// and whether key images were already spent elsewhere on the chain.
pub fn validate_spv_transaction(tx: &Transaction, height: u64) -> Result<(), CoreError> {
    if tx.is_coinbase() {
        return validate_coinbase(tx, height, block_subsidy(height))
            .map_err(|e| CoreError::InvalidTransaction(format!("SPV coinbase: {e}")));
    }
    if tx.version != TX_VERSION {
        return Err(CoreError::InvalidTransaction(format!(
            "SPV tx: version {} is not {TX_VERSION}",
            tx.version
        )));
    }
    if tx.coinbase_proof.is_some() {
        return Err(CoreError::InvalidTransaction(
            "SPV tx: regular transaction must not carry a coinbase proof".into(),
        ));
    }
    if tx.inputs.is_empty() || tx.inputs.len() > MAX_TX_INPUTS {
        return Err(CoreError::InvalidTransaction(format!(
            "SPV tx: input count {} outside 1..={MAX_TX_INPUTS}",
            tx.inputs.len()
        )));
    }
    if tx.outputs.is_empty() || tx.outputs.len() > MAX_TX_OUTPUTS {
        return Err(CoreError::InvalidTransaction(format!(
            "SPV tx: output count {} outside 1..={MAX_TX_OUTPUTS}",
            tx.outputs.len()
        )));
    }
    if tx.fee_tier > MAX_FEE_TIER {
        return Err(CoreError::InvalidTransaction(format!(
            "SPV tx: fee tier {} exceeds maximum {MAX_FEE_TIER}",
            tx.fee_tier
        )));
    }
    decompress_non_identity(&tx.tx_pub_key).map_err(|_| {
        CoreError::InvalidTransaction("SPV tx: invalid transaction public key".into())
    })?;

    let fee_commitment = tx
        .fee_commitment
        .as_ref()
        .ok_or_else(|| CoreError::InvalidTransaction("SPV tx: missing fee commitment".into()))?;
    let fee_proof = tx
        .fee_range_proof
        .as_ref()
        .ok_or_else(|| CoreError::InvalidTransaction("SPV tx: missing fee range proof".into()))?;
    let fee_point = fee_commitment
        .non_identity_point()
        .map_err(|_| CoreError::InvalidTransaction("SPV tx: invalid fee commitment".into()))?;

    use curve25519_dalek::traits::Identity;
    let mut sum_out = curve25519_dalek::ristretto::RistrettoPoint::identity();
    let mut range_batch: Vec<RangeBatchItem> = Vec::with_capacity(tx.outputs.len() + 1);
    for (i, out) in tx.outputs.iter().enumerate() {
        validate_stealth_pub(&out.stealth_pub).map_err(|_| {
            CoreError::InvalidTransaction(format!("SPV tx: output {i}: invalid stealth key"))
        })?;
        let c = out.commitment.non_identity_point().map_err(|_| {
            CoreError::InvalidTransaction(format!(
                "SPV tx: output {i}: invalid/identity commitment"
            ))
        })?;
        sum_out += c;
        range_batch.push(RangeBatchItem {
            commitment: out.commitment,
            proof: out.range_proof.clone(),
        });
    }

    let threshold = fee_tier_threshold(tx.fee_tier).ok_or_else(|| {
        CoreError::InvalidTransaction(format!("SPV tx: invalid fee tier {}", tx.fee_tier))
    })?;
    let fee_offset = fee_commitment.sub_value(threshold).map_err(|_| {
        CoreError::InvalidTransaction("SPV tx: fee commitment arithmetic failed".into())
    })?;
    range_batch.push(RangeBatchItem {
        commitment: fee_offset,
        proof: fee_proof.clone(),
    });
    // v0.6.0: all output range proofs plus the fee range proof are verified in
    // one parallel batch with identical accept/reject semantics.
    if let Err(e) = verify_range_batch(&range_batch) {
        let kostacon_crypto::BatchVerifyError::Item { index, .. } = &e;
        let index = *index;
        if index < tx.outputs.len() {
            return Err(CoreError::InvalidTransaction(format!(
                "SPV tx: output {index}: range proof failed"
            )));
        }
        return Err(CoreError::InvalidTransaction(format!(
            "SPV tx: fee range proof failed (fee below tier {} threshold {threshold}): {e}",
            tx.fee_tier
        )));
    }

    let mut sum_in = curve25519_dalek::ristretto::RistrettoPoint::identity();
    let mut key_images: std::collections::HashSet<[u8; 32]> = std::collections::HashSet::new();
    for (idx, input) in tx.inputs.iter().enumerate() {
        let ring_len = input.ring.len();
        if !(MIN_RING_SIZE..=MAX_RING_SIZE).contains(&ring_len) {
            return Err(CoreError::InvalidTransaction(format!(
                "SPV tx: input {idx}: ring size {ring_len} outside {MIN_RING_SIZE}..={MAX_RING_SIZE}"
            )));
        }
        let mut seen_outpoints: std::collections::HashSet<&OutPoint> =
            std::collections::HashSet::new();
        for (member_idx, op) in input.ring.iter().enumerate() {
            if !seen_outpoints.insert(op) {
                return Err(CoreError::InvalidTransaction(format!(
                    "SPV tx: input {idx}: duplicate ring member at position {member_idx}"
                )));
            }
        }
        decompress_non_identity(&input.key_image).map_err(|_| {
            CoreError::InvalidTransaction(format!("SPV tx: input {idx}: invalid key image"))
        })?;
        if !key_images.insert(input.key_image) {
            return Err(CoreError::InvalidTransaction(format!(
                "SPV tx: input {idx}: duplicate key image inside transaction"
            )));
        }
        let c_in = input.commitment.non_identity_point().map_err(|_| {
            CoreError::InvalidTransaction(format!("SPV tx: input {idx}: invalid input commitment"))
        })?;
        sum_in += c_in;
    }
    if sum_in != sum_out + fee_point {
        return Err(CoreError::InvalidTransaction(
            "SPV tx: commitment balance mismatch: sum(C_in) != sum(C_out) + C_fee".into(),
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use kostacon_core::consensus::Sha256Pow;
    use std::net::{TcpListener, TcpStream};

    fn client_with_parent(parent: BlockHeader, parent_hash: Hash32) -> SPVClient {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let stream = TcpStream::connect(addr).unwrap();
        let (_peer, _) = listener.accept().unwrap();
        SPVClient {
            engine: Arc::new(Sha256Pow),
            stream,
            chain_id: parent_hash,
            headers: vec![parent],
            hashes: vec![parent_hash],
            peer_height: 0,
            peer_agent: String::new(),
            verified_proofs: std::collections::HashMap::new(),
        }
    }

    fn parent_header() -> BlockHeader {
        BlockHeader {
            version: BLOCK_VERSION,
            height: 0,
            prev_hash: [0u8; 32],
            merkle_root: [0x11; 32],
            timestamp: 1_767_225_600,
            difficulty_bits: 0,
            nonce: 0,
            pouw_root: [0u8; 32],
        }
    }

    fn next_header(parent: &BlockHeader, parent_hash: Hash32, timestamp: u64) -> BlockHeader {
        BlockHeader {
            version: BLOCK_VERSION,
            height: parent.height + 1,
            prev_hash: parent_hash,
            merkle_root: [0x22; 32],
            timestamp,
            difficulty_bits: 0,
            nonce: 0,
            pouw_root: [0u8; 32],
        }
    }

    #[test]
    fn spv_header_rejects_timestamp_beyond_future_drift_bound() {
        let parent = parent_header();
        let parent_hash = header_hash(&parent);
        let client = client_with_parent(parent.clone(), parent_hash);
        let now = parent.timestamp + 10_000;
        let mut header = next_header(&parent, parent_hash, now + MAX_FUTURE_DRIFT_SECS + 1);
        let err = client
            .validate_next_header_at(&header, now)
            .unwrap_err()
            .to_string();
        assert!(err.contains("future"), "{err}");

        // Exactly at the drift bound is not a timestamp failure; the synthetic
        // header proceeds to the difficulty check and fails there instead.
        header.timestamp = now + MAX_FUTURE_DRIFT_SECS;
        let err = client
            .validate_next_header_at(&header, now)
            .unwrap_err()
            .to_string();
        assert!(!err.contains("future"), "{err}");

        // Older-than-parent timestamps remain rejected.
        header.timestamp = parent.timestamp - 1;
        let err = client
            .validate_next_header_at(&header, now)
            .unwrap_err()
            .to_string();
        assert!(err.contains("older than parent"), "{err}");
    }
}
