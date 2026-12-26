//! Deterministic binary encoding used for txids, sighashes and block hashes.
//!
//! JSON is used only for transport/storage; consensus-critical hashes always
//! use this length-prefixed little-endian encoding, independent of serde.

use crate::types::{BlockHeader, Hash32, OutPoint, RangeProof, RingSignature, Transaction, TxInput, TxOutput};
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

fn range_proof(w: &mut Vec<u8>, rp: &RangeProof) {
    u32w(w, rp.commitments.len() as u32);
    for c in &rp.commitments {
        fixed(w, c.as_bytes());
    }
    u32w(w, rp.bits.len() as u32);
    for b in &rp.bits {
        fixed(w, &b.c0);
        fixed(w, &b.s0);
        fixed(w, &b.s1);
        fixed(w, &b.a0);
        fixed(w, &b.a1);
    }
}

fn ring_signature(w: &mut Vec<u8>, sig: &RingSignature) {
    fixed(w, &sig.c0);
    u32w(w, sig.s.len() as u32);
    for s in &sig.s {
        fixed(w, s);
    }
    u32w(w, sig.t.len() as u32);
    for t in &sig.t {
        fixed(w, t);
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
    hash256("KoStacon/txid/v1", &[&encode_tx_full(tx)])
}

pub fn sighash(tx: &Transaction) -> Hash32 {
    hash256("KoStacon/sighash/v1", &[&encode_tx_sighash(tx)])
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
    w
}

pub fn header_hash(h: &BlockHeader) -> Hash32 {
    hash256("KoStacon/block-hash/v1", &[&encode_header(h)])
}
