//! Core data structures: transactions, blocks, outputs and cryptographic wrappers.

use crate::encode;
use crate::merkle::merkle_root;
use crate::params::{BLOCK_VERSION, TX_VERSION};
use kostacon_crypto::coinbase::CoinbaseProof;
pub use kostacon_crypto::{Commitment, RangeProof, RingSignature};
use serde::{Deserialize, Serialize};

pub type Hash32 = [u8; 32];

/// Reference to a transaction output.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct OutPoint {
    pub txid: Hash32,
    pub index: u32,
}

/// A confidential transaction input. The ring contains between `MIN_RING_SIZE`
/// and `MAX_RING_SIZE` outpoints, one of which is the real output being spent.
/// `commitment` is the freshly re-randomized Pedersen commitment
/// `C_real + delta*G` carried into the balance equation; `signature` is a
/// CLSAG signature over the ring.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TxInput {
    pub ring: Vec<OutPoint>,
    pub key_image: [u8; 32],
    pub commitment: Commitment,
    pub signature: RingSignature,
}

/// A confidential transaction output. There is no recipient address in
/// plaintext: `stealth_pub` is a one-time key; `commitment` hides the amount;
/// `enc_amount` is an 8-byte XOR-encrypted amount under the ECDH shared secret;
/// `range_proof` is a logarithmic Bulletproofs range proof for `commitment`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TxOutput {
    pub stealth_pub: [u8; 32],
    pub commitment: Commitment,
    pub enc_amount: [u8; 8],
    pub range_proof: RangeProof,
}

/// A private transaction.
///
/// Regular transactions have inputs, outputs, `fee_tier`, `fee_commitment` and
/// `fee_range_proof`; coinbase transactions have none of those, set
/// `coinbase_height`, and carry exactly one `coinbase_proof`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Transaction {
    pub version: u8,
    pub coinbase_height: Option<u64>,
    /// Public fee-priority tier in `0..=MAX_FEE_TIER`. The fee itself remains
    /// hidden; `fee_range_proof` proves `fee >= tier_threshold(fee_tier)`.
    #[serde(default)]
    pub fee_tier: u8,
    pub inputs: Vec<TxInput>,
    pub outputs: Vec<TxOutput>,
    pub fee_commitment: Option<Commitment>,
    pub fee_range_proof: Option<RangeProof>,
    pub tx_pub_key: [u8; 32],
    pub coinbase_proof: Option<CoinbaseProof>,
}

impl Transaction {
    pub fn is_coinbase(&self) -> bool {
        self.coinbase_height.is_some()
    }

    pub fn txid(&self) -> Hash32 {
        encode::txid(self)
    }

    /// Digest signed by all input ring signatures.
    pub fn sighash(&self) -> Hash32 {
        encode::sighash(self)
    }

    /// Canonical proof bytes (range proofs + coinbase proof), excluding JSON
    /// and signature overhead. Used for mempool byte accounting.
    pub fn total_proof_bytes(&self) -> usize {
        let out: usize = self.outputs.iter().map(|o| o.range_proof.byte_len()).sum();
        let fee = self
            .fee_range_proof
            .as_ref()
            .map(|p| p.byte_len())
            .unwrap_or(0);
        let cb = self.coinbase_proof.as_ref().map(|_| 64).unwrap_or(0);
        out + fee + cb
    }

    /// Approximate serialized size used for mempool byte limits.
    pub fn weight_bytes(&self) -> usize {
        let sigs: usize = self
            .inputs
            .iter()
            .map(|i| i.signature.byte_len() + i.ring.len() * 36)
            .sum();
        self.total_proof_bytes() + sigs + self.outputs.len() * 44 + self.inputs.len() * 36 + 128
    }
}

/// Block header. `merkle_root` commits to the transactions, and the block hash
/// (chain identity / parent link) is
/// `SHA-256("KoStacon/block-hash/v3" || encode_header(header))`.
///
/// `pouw_root` is the Blake3 commitment to the matmul product `C = A*B` for
/// the PoUW engine (`ConsensusEngine::is_pouw`). The SHA-256 PoW engine
/// requires it to be all-zero and hashes it as part of the header, so a header
/// mined by one engine can never be replayed under the other.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BlockHeader {
    pub version: u32,
    pub height: u64,
    pub prev_hash: Hash32,
    pub merkle_root: Hash32,
    pub timestamp: u64,
    pub difficulty_bits: u32,
    pub nonce: u64,
    #[serde(default)]
    pub pouw_root: Hash32,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Block {
    pub header: BlockHeader,
    pub transactions: Vec<Transaction>,
}

impl Block {
    pub fn hash(&self) -> Hash32 {
        encode::header_hash(&self.header)
    }

    pub fn txids(&self) -> Vec<Hash32> {
        self.transactions.iter().map(|t| t.txid()).collect()
    }

    pub fn merkle_root(&self) -> Hash32 {
        merkle_root(&self.txids())
    }

    pub fn has_valid_merkle_root(&self) -> bool {
        self.merkle_root() == self.header.merkle_root
    }

    /// Genesis-style empty header helper used by tests/tools.
    pub fn new(header: BlockHeader, transactions: Vec<Transaction>) -> Self {
        Self {
            header,
            transactions,
        }
    }

    pub fn header_with_root(
        height: u64,
        prev_hash: Hash32,
        timestamp: u64,
        difficulty_bits: u32,
        transactions: Vec<Transaction>,
    ) -> BlockHeader {
        let txids: Vec<Hash32> = transactions.iter().map(|t| t.txid()).collect();
        BlockHeader {
            version: BLOCK_VERSION,
            height,
            prev_hash,
            merkle_root: merkle_root(&txids),
            timestamp,
            difficulty_bits,
            nonce: 0,
            pouw_root: [0u8; 32],
        }
    }

    pub fn from_parts(header: BlockHeader, transactions: Vec<Transaction>) -> Self {
        Self {
            header,
            transactions,
        }
    }
}

impl Transaction {
    #[allow(clippy::too_many_arguments)]
    pub fn new_regular(
        inputs: Vec<TxInput>,
        outputs: Vec<TxOutput>,
        fee_tier: u8,
        fee_commitment: Commitment,
        fee_range_proof: RangeProof,
        tx_pub_key: [u8; 32],
    ) -> Self {
        Transaction {
            version: TX_VERSION,
            coinbase_height: None,
            fee_tier,
            inputs,
            outputs,
            fee_commitment: Some(fee_commitment),
            fee_range_proof: Some(fee_range_proof),
            tx_pub_key,
            coinbase_proof: None,
        }
    }
}

/// Inclusion proof for one transaction in a block, served by full nodes to SPV
/// clients (`GetTxProof` / `TxProof`, `GetTxProofs` / `TxProofs`).
///
/// The proof carries the whole transaction (SPV clients need the outputs,
/// commitments, encrypted amounts and range proofs to scan with a view key)
/// plus the Merkle branch from its txid to the header's `merkle_root`. An SPV
/// client accepts it only after verifying the branch against a header that it
/// already validated for PoW, difficulty and continuity.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TxProof {
    pub tx: Transaction,
    pub block_hash: Hash32,
    pub block_height: u64,
    pub leaf_index: u32,
    pub tx_count: u32,
    pub branch: Vec<Hash32>,
    pub merkle_root: Hash32,
}

/// Metadata stored for every output ever created. Spent outputs are intentionally
/// retained because ring signatures may use them as decoys.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct OutputMeta {
    pub outpoint: OutPoint,
    pub stealth_pub: [u8; 32],
    pub commitment: Commitment,
    pub height: u64,
    pub coinbase: bool,
    pub unlock_height: u64,
}

/// Validation state derived from the active chain.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ChainState {
    pub height: u64,
    pub tip_hash: Hash32,
    pub outputs: std::collections::HashMap<OutPoint, OutputMeta>,
    pub key_images: std::collections::HashSet<[u8; 32]>,
    pub txids: std::collections::HashSet<Hash32>,
}
