//! Deterministic binary encoding used for txids, sighashes and block hashes.
//!
//! JSON is used only for transport/storage; consensus-critical hashes always
//! use this length-prefixed little-endian encoding, independent of serde.
//! v0.3.0 uses `/v3` hash domains so v0.1.0/v0.2.0 proofs, transactions and
//! blocks can never be replayed into a v0.3.0 chain. The block header encoding
//! also commits to `pouw_root` (zero for SHA-256 PoW, the Blake3 commitment to
//! the matmul product for PoUW).

use crate::types::{
    BlockHeader, Hash32, OutPoint, RangeProof, RingSignature, Transaction, TxInput, TxOutput,
};
use kostacon_crypto::hash::hash256;

fn u8w(w: &mut Vec<u8>, v: u8) {
    w.push(v);
}

fn u32w(w: &mut Vec<u8>, v: u32) {
    w.extend_from_slice(&v.to_le_bytes());
}

fn u64w(w: &mut Vec<u8>, v: u64) {
    w.extend_from_slice(&v.to_le_bytes());
}

fn fixed(w: &mut Vec<u8>, b: &[u8]) {
    w.extend_from_slice(b);
}

fn outpoint(w: &mut Vec<u8>, o: &OutPoint) {
    fixed(w, &o.txid);
    u32w(w, o.index);
}

/// Canonical encoding of a logarithmic Bulletproofs range proof.
pub fn range_proof(w: &mut Vec<u8>, rp: &RangeProof) {
    fixed(w, &rp.a);
    fixed(w, &rp.s);
    fixed(w, &rp.t1);
    fixed(w, &rp.t2);
    fixed(w, &rp.taux);
    fixed(w, &rp.mu);
    fixed(w, &rp.t_hat);
    fixed(w, &rp.ip_a);
    fixed(w, &rp.ip_b);
    u32w(w, rp.l.len() as u32);
    for p in &rp.l {
        fixed(w, p);
    }
    u32w(w, rp.r.len() as u32);
    for p in &rp.r {
        fixed(w, p);
    }
}

/// Canonical encoding of a CLSAG signature.
pub fn ring_signature(w: &mut Vec<u8>, sig: &RingSignature) {
    fixed(w, &sig.c1);
    fixed(w, &sig.d);
    u32w(w, sig.s.len() as u32);
    for s in &sig.s {
        fixed(w, s);
    }
}

fn tx_input_full(w: &mut Vec<u8>, input: &TxInput) {
    u32w(w, input.ring.len() as u32);
    for op in &input.ring {
        outpoint(w, op);
    }
    fixed(w, &input.key_image);
    fixed(w, input.commitment.as_bytes());
    ring_signature(w, &input.signature);
}

/// Input fields committed to by ring signatures. Signatures are excluded so
/// each input can sign the same transaction-wide digest.
fn tx_input_sighash(w: &mut Vec<u8>, input: &TxInput) {
    u32w(w, input.ring.len() as u32);
    for op in &input.ring {
        outpoint(w, op);
    }
    fixed(w, &input.key_image);
    fixed(w, input.commitment.as_bytes());
}

fn tx_output_common(w: &mut Vec<u8>, out: &TxOutput) {
    // Stealth key, amount commitment, encrypted amount. The range proof is
    // checked against the commitment and need not be signed separately.
    fixed(w, &out.stealth_pub);
    fixed(w, out.commitment.as_bytes());
    fixed(w, &out.enc_amount);
}

/// Canonical full transaction serialization; changing any field changes txid.
pub fn encode_tx_full(tx: &Transaction) -> Vec<u8> {
    let mut w = Vec::new();
    u8w(&mut w, tx.version);
    match tx.coinbase_height {
        Some(h) => {
            u8w(&mut w, 1);
            u64w(&mut w, h);
        }
        None => u8w(&mut w, 0),
    }
    u8w(&mut w, tx.fee_tier);
    u32w(&mut w, tx.inputs.len() as u32);
    for input in &tx.inputs {
        tx_input_full(&mut w, input);
    }
    u32w(&mut w, tx.outputs.len() as u32);
    for out in &tx.outputs {
        tx_output_common(&mut w, out);
        range_proof(&mut w, &out.range_proof);
    }
    match &tx.fee_commitment {
        Some(c) => {
            u8w(&mut w, 1);
            fixed(&mut w, c.as_bytes());
        }
        None => u8w(&mut w, 0),
    }
    match &tx.fee_range_proof {
        Some(p) => {
            u8w(&mut w, 1);
            range_proof(&mut w, p);
        }
        None => u8w(&mut w, 0),
    }
    fixed(&mut w, &tx.tx_pub_key);
    match &tx.coinbase_proof {
        Some(p) => {
            u8w(&mut w, 1);
            fixed(&mut w, &p.r);
            fixed(&mut w, &p.s);
        }
        None => u8w(&mut w, 0),
    }
    w
}

/// Transaction-wide digest signed by every input ring signature.
pub fn encode_tx_sighash(tx: &Transaction) -> Vec<u8> {
    let mut w = Vec::new();
    u8w(&mut w, tx.version);
    u8w(&mut w, if tx.coinbase_height.is_some() { 1 } else { 0 });
    u8w(&mut w, tx.fee_tier);
    u32w(&mut w, tx.inputs.len() as u32);
    for input in &tx.inputs {
        tx_input_sighash(&mut w, input);
    }
    u32w(&mut w, tx.outputs.len() as u32);
    for out in &tx.outputs {
        tx_output_common(&mut w, out);
    }
    match &tx.fee_commitment {
        Some(c) => {
            u8w(&mut w, 1);
            fixed(&mut w, c.as_bytes());
        }
        None => u8w(&mut w, 0),
    }
    fixed(&mut w, &tx.tx_pub_key);
    w
}

pub fn txid(tx: &Transaction) -> Hash32 {
    hash256("KoStacon/txid/v3", &[&encode_tx_full(tx)])
}

pub fn sighash(tx: &Transaction) -> Hash32 {
    hash256("KoStacon/sighash/v3", &[&encode_tx_sighash(tx)])
}

pub fn encode_header(h: &BlockHeader) -> Vec<u8> {
    let mut w = Vec::new();
    u32w(&mut w, h.version);
    u64w(&mut w, h.height);
    fixed(&mut w, &h.prev_hash);
    fixed(&mut w, &h.merkle_root);
    u64w(&mut w, h.timestamp);
    u32w(&mut w, h.difficulty_bits);
    u64w(&mut w, h.nonce);
    fixed(&mut w, &h.pouw_root);
    w
}

pub fn header_hash(h: &BlockHeader) -> Hash32 {
    hash256("KoStacon/block-hash/v3", &[&encode_header(h)])
}
