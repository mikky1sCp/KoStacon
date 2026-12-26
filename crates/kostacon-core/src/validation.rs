//! Stateless + stateful validation of blocks, transactions and coinbase txs.
//!
//! Privacy checks performed here (all mandatory):
//! * every output has a non-identity stealth key and a valid zero-knowledge
//!   range proof for its Pedersen commitment;
//! * every input carries a ring signature of exactly `RING_SIZE` members, with
//!   ring members resolved from chain outputs and required to be unlocked;
//! * the ring proof proves `C_in - C_real` is a multiple of `H`, i.e. the
//!   re-randomized input commitment commits to the same hidden amount;
//! * key images are globally unique within the chain, the mempool and the tx;
//! * `sum(C_in) = sum(C_out) + C_fee` in the group, and the fee offset
//!   `C_fee - MIN_FEE*G` has a valid range proof (fee >= MIN_FEE, hidden fee);
//! * coinbase outputs commit to exactly the block subsidy via a Schnorr proof.
//!
//! No transparent transaction path exists: there are no plaintext amount,
//! sender or recipient fields in `Transaction`.

use crate::consensus::ConsensusEngine;
use crate::error::CoreError;
use crate::params::{
    block_subsidy, BLOCK_VERSION, MAX_BLOCK_TXS, MAX_FUTURE_DRIFT_SECS, MAX_TX_INPUTS,
    MAX_TX_OUTPUTS, MIN_FEE, RING_SIZE, TX_VERSION,
};
use crate::types::{Block, BlockHeader, ChainState, Hash32, OutPoint, Transaction};
use curve25519_dalek::ristretto::RistrettoPoint;
use curve25519_dalek::traits::Identity;
use kostacon_crypto::coinbase as coinbase_proof;
use kostacon_crypto::hash::{decompress_non_identity, hex_encode};
use kostacon_crypto::ring as ring_sig;
use kostacon_crypto::stealth::validate_stealth_pub;
use kostacon_crypto::{BitDecompositionRangeProof, RangeProofScheme};
use std::collections::HashSet;

fn err_block(msg: impl Into<String>) -> CoreError {
    CoreError::InvalidBlock(msg.into())
}

fn err_tx(msg: impl Into<String>) -> CoreError {
    CoreError::InvalidTransaction(msg.into())
}

/// Validate a coinbase transaction for `height`.
///
/// A coinbase has exactly one confidential output. The range proof bounds its
/// value to 64 bits, and the Schnorr equality proof pins the committed value to
/// `block_subsidy(height)` without revealing the blinding factor.
pub fn validate_coinbase(tx: &Transaction, height: u64, expected_subsidy: u64) -> Result<(), CoreError> {
    if tx.version != TX_VERSION {
        return Err(err_tx(format!("coinbase: bad version {}", tx.version)));
    }
    if tx.coinbase_height != Some(height) {
        return Err(err_tx("coinbase: height field does not match block height"));
    }
    if !tx.inputs.is_empty() {
        return Err(err_tx("coinbase: must not have inputs"));
    }
    if tx.outputs.len() != 1 {
        return Err(err_tx("coinbase: must have exactly one output"));
    }
    if tx.fee_commitment.is_some() || tx.fee_range_proof.is_some() {
        return Err(err_tx("coinbase: must not carry fee fields"));
    }
    decompress_non_identity(&tx.tx_pub_key)
        .map_err(|_| err_tx("coinbase: invalid transaction public key"))?;
    let out = &tx.outputs[0];
    validate_stealth_pub(&out.stealth_pub).map_err(|_| err_tx("coinbase: invalid stealth key"))?;
    out.commitment
        .non_identity_point()
        .map_err(|_| err_tx("coinbase: invalid/identity commitment"))?;
    if !BitDecompositionRangeProof::verify(&out.commitment, &out.range_proof) {
        return Err(err_tx("coinbase: range proof failed"));
    }
    let proof = tx
        .coinbase_proof
        .as_ref()
        .ok_or_else(|| err_tx("coinbase: missing subsidy equality proof"))?;
    if !coinbase_proof::verify(height, &out.commitment, expected_subsidy, &tx.tx_pub_key, proof) {
        return Err(err_tx("coinbase: subsidy equality proof failed"));
    }
    Ok(())
}

/// Validate a regular (non-coinbase) transaction against chain state plus
/// optional mempool / earlier-in-block key images and transaction ids.
pub fn validate_regular_transaction(
    tx: &Transaction,
    state: &ChainState,
    extra_key_images: &HashSet<[u8; 32]>,
    extra_txids: &HashSet<Hash32>,
    next_height: u64,
) -> Result<(), CoreError> {
    if tx.version != TX_VERSION {
        return Err(err_tx(format!("unsupported tx version {}", tx.version)));
    }
    if tx.coinbase_height.is_some() || tx.coinbase_proof.is_some() {
        return Err(err_tx("regular tx must not carry coinbase fields"));
    }
    if tx.inputs.is_empty() || tx.inputs.len() > MAX_TX_INPUTS {
        return Err(err_tx(format!(
            "input count {} outside 1..={}",
            tx.inputs.len(),
            MAX_TX_INPUTS
        )));
    }
    if tx.outputs.is_empty() || tx.outputs.len() > MAX_TX_OUTPUTS {
        return Err(err_tx(format!(
            "output count {} outside 1..={}",
            tx.outputs.len(),
            MAX_TX_OUTPUTS
        )));
    }
    let txid = tx.txid();
    if state.txids.contains(&txid) || extra_txids.contains(&txid) {
        return Err(err_tx("duplicate transaction id"));
    }
    decompress_non_identity(&tx.tx_pub_key)
        .map_err(|_| err_tx("invalid transaction public key"))?;

    let fee_commitment = tx
        .fee_commitment
        .as_ref()
        .ok_or_else(|| err_tx("missing fee commitment"))?;
    let fee_proof = tx
        .fee_range_proof
        .as_ref()
        .ok_or_else(|| err_tx("missing fee range proof"))?;
    let fee_point = fee_commitment
        .non_identity_point()
        .map_err(|_| err_tx("invalid fee commitment"))?;

    // Outputs: stealth key, non-identity commitment, 64-bit range proof.
    let mut sum_out = RistrettoPoint::identity();
    for (i, out) in tx.outputs.iter().enumerate() {
        validate_stealth_pub(&out.stealth_pub)
            .map_err(|_| err_tx(format!("output {i}: invalid stealth key")))?;
        let c = out
            .commitment
            .non_identity_point()
            .map_err(|_| err_tx(format!("output {i}: invalid/identity commitment")))?;
        if !BitDecompositionRangeProof::verify(&out.commitment, &out.range_proof) {
            return Err(err_tx(format!("output {i}: range proof failed")));
        }
        sum_out += c;
    }

    // Fee: C_fee - MIN_FEE*G must be a commitment to a value in [0, 2^64).
    // This enforces fee >= MIN_FEE without revealing the fee. Fees are burned
    // in v0.1.0, so no miner needs to learn the fee value.
    let fee_offset = fee_commitment
        .sub_value(MIN_FEE)
        .map_err(|_| err_tx("fee commitment arithmetic failed"))?;
    if !BitDecompositionRangeProof::verify(&fee_offset, fee_proof) {
        return Err(err_tx(
            "fee range proof failed (fee below minimum or malformed)",
        ));
    }

    // Inputs: ring + key image uniqueness + signatures.
    let sighash = tx.sighash();
    let mut sum_in = RistrettoPoint::identity();
    let mut local_key_images: HashSet<[u8; 32]> = HashSet::new();

    for (input_idx, input) in tx.inputs.iter().enumerate() {
        if input.ring.len() != RING_SIZE {
            return Err(err_tx(format!(
                "input {input_idx}: ring size {} != {RING_SIZE}",
                input.ring.len()
            )));
        }
        // Key image: valid non-identity point, not spent anywhere.
        decompress_non_identity(&input.key_image)
            .map_err(|_| err_tx(format!("input {input_idx}: invalid key image")))?;
        if state.key_images.contains(&input.key_image)
            || extra_key_images.contains(&input.key_image)
            || !local_key_images.insert(input.key_image)
        {
            return Err(err_tx(format!(
                "input {input_idx}: key image already spent (double spend rejected)"
            )));
        }
        let c_in = input
            .commitment
            .non_identity_point()
            .map_err(|_| err_tx(format!("input {input_idx}: invalid input commitment")))?;
        sum_in += c_in;

        // Resolve decoys and the real member from the output set. All members
        // must exist and be unlocked at the inclusion height so an immature
        // coinbase cannot hide inside a ring.
        let mut ring_pubkeys: Vec<[u8; 32]> = Vec::with_capacity(RING_SIZE);
        let mut ring_commitments: Vec<[u8; 32]> = Vec::with_capacity(RING_SIZE);
        let mut seen_outpoints: HashSet<&OutPoint> = HashSet::new();
        for (member_idx, op) in input.ring.iter().enumerate() {
            if !seen_outpoints.insert(op) {
                return Err(err_tx(format!(
                    "input {input_idx}: duplicate ring member at position {member_idx}"
                )));
            }
            let meta = state.outputs.get(op).ok_or_else(|| {
                err_tx(format!(
                    "input {input_idx}: ring member {member_idx} references unknown output {}:{}",
                    hex_encode(&op.txid),
                    op.index
                ))
            })?;
            if meta.unlock_height > next_height {
                return Err(err_tx(format!(
                    "input {input_idx}: ring member {member_idx} is not yet spendable (unlock height {})",
                    meta.unlock_height
                )));
            }
            ring_pubkeys.push(meta.stealth_pub);
            ring_commitments.push(meta.commitment.to_bytes());
        }

        ring_sig::verify(
            &sighash,
            &ring_pubkeys,
            &ring_commitments,
            &input.commitment,
            &input.key_image,
            &input.signature,
        )
        .map_err(|e| err_tx(format!("input {input_idx}: ring signature invalid: {e}")))?;
    }

    // Confidential balance equation in the group.
    if sum_in != sum_out + fee_point {
        return Err(err_tx(
            "commitment balance mismatch: sum(C_in) != sum(C_out) + C_fee",
        ));
    }
    Ok(())
}

/// Validate a block on top of `parent_chain` (genesis..=parent) and
/// `parent_state`. `now` enables future-timestamp drift checking for newly mined
/// blocks; pass `None` for offline/historical validation.
pub fn validate_block(
    block: &Block,
    parent_chain: &[BlockHeader],
    parent_state: &ChainState,
    engine: &dyn ConsensusEngine,
    now: Option<u64>,
) -> Result<(), CoreError> {
    let Some(parent) = parent_chain.last() else {
        return Err(err_block("empty parent chain"));
    };
    let parent_hash = crate::encode::header_hash(parent);
    if block.header.version != BLOCK_VERSION {
        return Err(err_block(format!(
            "unsupported block version {}",
            block.header.version
        )));
    }
    if parent_chain.len() as u64 != block.header.height {
        return Err(err_block(format!(
            "height {} does not follow parent chain length {}",
            block.header.height,
            parent_chain.len()
        )));
    }
    if block.header.height != parent.height + 1 {
        return Err(err_block("height does not equal parent height + 1"));
    }
    if block.header.prev_hash != parent_hash {
        return Err(err_block("prev_hash does not match parent block hash"));
    }
    if block.header.timestamp < parent.timestamp {
        return Err(err_block("timestamp older than parent"));
    }
    if let Some(now) = now {
        if block.header.timestamp > now.saturating_add(MAX_FUTURE_DRIFT_SECS) {
            return Err(err_block("timestamp too far in the future"));
        }
    }
    let expected_bits = engine.expected_difficulty_bits(parent_chain);
    if block.header.difficulty_bits != expected_bits {
        return Err(err_block(format!(
            "difficulty bits {} != expected {}",
            block.header.difficulty_bits, expected_bits
        )));
    }
    if !engine.verify_pow(&block.header) {
        return Err(err_block("proof of work does not meet target"));
    }
    if !block.has_valid_merkle_root() {
        return Err(err_block("merkle root mismatch"));
    }
    if block.transactions.is_empty() {
        return Err(err_block("block has no transactions"));
    }
    if block.transactions.len() > MAX_BLOCK_TXS {
        return Err(err_block("too many transactions in block"));
    }
    let coinbase = &block.transactions[0];
    if !coinbase.is_coinbase() {
        return Err(err_block("first transaction is not coinbase"));
    }
    let subsidy = block_subsidy(block.header.height);
    validate_coinbase(coinbase, block.header.height, subsidy)
        .map_err(|e| err_block(format!("coinbase: {e}")))?;

    let mut spent: HashSet<[u8; 32]> = HashSet::new();
    let mut seen_txids: HashSet<Hash32> = HashSet::new();
    seen_txids.insert(coinbase.txid());
    for (idx, tx) in block.transactions.iter().enumerate().skip(1) {
        if tx.is_coinbase() {
            return Err(err_block(format!(
                "transaction {idx}: additional coinbase transaction"
            )));
        }
        validate_regular_transaction(tx, parent_state, &spent, &seen_txids, block.header.height)
            .map_err(|e| err_block(format!("transaction {idx}: {e}")))?;
        for input in &tx.inputs {
            spent.insert(input.key_image);
        }
        seen_txids.insert(tx.txid());
    }
    Ok(())
}

/// Validate a standalone candidate genesis block. The genesis hash is the
/// chain id; every node must load the same genesis block.
pub fn validate_genesis(block: &Block, engine: &dyn ConsensusEngine) -> Result<(), CoreError> {
    if block.header.version != BLOCK_VERSION {
        return Err(err_block("genesis: bad version"));
    }
    if block.header.height != 0 {
        return Err(err_block("genesis: height must be 0"));
    }
    if block.header.prev_hash != [0u8; 32] {
        return Err(err_block("genesis: prev_hash must be zero"));
    }
    if block.header.difficulty_bits != engine.initial_difficulty_bits() {
        return Err(err_block("genesis: unexpected initial difficulty"));
    }
    if !engine.verify_pow(&block.header) {
        return Err(err_block("genesis: proof of work invalid"));
    }
    if !block.has_valid_merkle_root() {
        return Err(err_block("genesis: merkle root mismatch"));
    }
    if block.transactions.len() != 1 {
        return Err(err_block(
            "genesis: exactly one coinbase transaction required",
        ));
    }
    let coinbase = &block.transactions[0];
    if !coinbase.is_coinbase() {
        return Err(err_block("genesis: first transaction must be coinbase"));
    }
    validate_coinbase(coinbase, 0, block_subsidy(0))
        .map_err(|e| err_block(format!("genesis coinbase: {e}")))?;
    Ok(())
}
