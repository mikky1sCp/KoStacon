//! Privacy-safe JSON formatting for RPC responses.
//!
//! Only public on-chain data is ever serialized here: hashes, one-time stealth
//! keys, Pedersen commitments, encrypted amount bytes, range proofs, ring
//! signatures, key images and ring member outpoints. There are deliberately no
//! helper functions that expose plaintext amounts, sender/recipient addresses,
//! wallet seeds, secret keys or blinding factors. Decrypted wallet data is
//! available only through explicit key-bearing wallet RPCs (`scanoutputs` with
//! the caller's view key, or the local wallet helpers).

use kostacon_core::types::{Block, BlockHeader, OutPoint, Transaction, TxInput, TxOutput};
use kostacon_crypto::coinbase::CoinbaseProof;
use kostacon_crypto::hash::hex_encode;
use kostacon_crypto::{Commitment, RangeProof, RingSignature};
use serde_json::{json, Map, Value};

pub fn outpoint_json(op: &OutPoint) -> Value {
    json!({
        "txid": hex_encode(&op.txid),
        "index": op.index,
    })
}

pub fn ring_signature_json(sig: &RingSignature) -> Value {
    json!({
        "c0": hex_encode(&sig.c0),
        "s": sig.s.iter().map(|b| hex_encode(b)).collect::<Vec<_>>(),
        "t": sig.t.iter().map(|b| hex_encode(b)).collect::<Vec<_>>(),
    })
}

pub fn range_proof_json(proof: &RangeProof) -> Value {
    let bits: Vec<Value> = proof
        .bits
        .iter()
        .map(|b| {
            json!({
                "c0": hex_encode(&b.c0),
                "s0": hex_encode(&b.s0),
                "s1": hex_encode(&b.s1),
                "a0": hex_encode(&b.a0),
                "a1": hex_encode(&b.a1),
            })
        })
        .collect();
    json!({
        "bit_commitments": proof.commitments.iter().map(|c| hex_encode(c.as_bytes())).collect::<Vec<_>>(),
        "bits": bits,
    })
}

pub fn coinbase_proof_json(proof: &CoinbaseProof) -> Value {
    json!({
        "r": hex_encode(&proof.r),
        "s": hex_encode(&proof.s),
    })
}

pub fn input_json(input: &TxInput) -> Value {
    json!({
        "ring": input.ring.iter().map(outpoint_json).collect::<Vec<_>>(),
        "key_image": hex_encode(&input.key_image),
        "commitment": hex_encode(input.commitment.as_bytes()),
        "signature": ring_signature_json(&input.signature),
    })
}

pub fn output_json(out: &TxOutput) -> Value {
    json!({
        "stealth_pub": hex_encode(&out.stealth_pub),
        "commitment": hex_encode(out.commitment.as_bytes()),
        "enc_amount": hex_encode(&out.enc_amount),
        "range_proof": range_proof_json(&out.range_proof),
    })
}

/// Full public transaction view. Notice what is absent: there are no amount
/// fields, no addresses, no view/spend keys and no blinding factors.
pub fn transaction_json(tx: &Transaction) -> Value {
    let mut obj = Map::new();
    obj.insert("txid".into(), json!(hex_encode(&tx.txid())));
    obj.insert("version".into(), json!(tx.version));
    obj.insert("coinbase".into(), json!(tx.is_coinbase()));
    obj.insert("coinbase_height".into(), json!(tx.coinbase_height));
    obj.insert(
        "inputs".into(),
        json!(tx.inputs.iter().map(input_json).collect::<Vec<_>>()),
    );
    obj.insert(
        "outputs".into(),
        json!(tx.outputs.iter().map(output_json).collect::<Vec<_>>()),
    );
    obj.insert(
        "fee_commitment".into(),
        match &tx.fee_commitment {
            Some(c) => json!(hex_encode(c.as_bytes())),
            None => Value::Null,
        },
    );
    obj.insert(
        "fee_range_proof".into(),
        match &tx.fee_range_proof {
            Some(p) => range_proof_json(p),
            None => Value::Null,
        },
    );
    obj.insert("tx_pub_key".into(), json!(hex_encode(&tx.tx_pub_key)));
    obj.insert(
        "coinbase_proof".into(),
        match &tx.coinbase_proof {
            Some(p) => coinbase_proof_json(p),
            None => Value::Null,
        },
    );
    Value::Object(obj)
}

pub fn header_json(header: &BlockHeader) -> Value {
    json!({
        "hash": hex_encode(&kostacon_core::encode::header_hash(header)),
        "version": header.version,
        "height": header.height,
        "prev_hash": hex_encode(&header.prev_hash),
        "merkle_root": hex_encode(&header.merkle_root),
        "timestamp": header.timestamp,
        "difficulty_bits": header.difficulty_bits,
        "nonce": header.nonce,
    })
}

/// Block view. `full_transactions = false` returns txids (verbosity 1);
/// `true` returns full public transaction objects (verbosity 2).
pub fn block_json(block: &Block, full_transactions: bool) -> Value {
    let block_hash = block.hash();
    let txids: Vec<String> = block
        .txids()
        .iter()
        .map(|t| hex_encode(t))
        .collect();
    let mut obj = Map::new();
    obj.insert("hash".into(), json!(hex_encode(&block_hash)));
    obj.insert("version".into(), json!(block.header.version));
    obj.insert("height".into(), json!(block.header.height));
    obj.insert("prev_hash".into(), json!(hex_encode(&block.header.prev_hash)));
    obj.insert(
        "merkle_root".into(),
        json!(hex_encode(&block.header.merkle_root)),
    );
    obj.insert("timestamp".into(), json!(block.header.timestamp));
    obj.insert("difficulty_bits".into(), json!(block.header.difficulty_bits));
    obj.insert("nonce".into(), json!(block.header.nonce));
    obj.insert("tx_count".into(), json!(block.transactions.len()));
    if full_transactions {
        obj.insert(
            "transactions".into(),
            json!(block
                .transactions
                .iter()
                .map(transaction_json)
                .collect::<Vec<_>>()),
        );
    } else {
        obj.insert("txids".into(), json!(txids));
        obj.insert("transactions".into(), json!(txids));
    }
    Value::Object(obj)
}

/// Hex-encoded JSON bytes: the transport encoding for "raw" hex strings in
/// `getblock` verbosity 0 and `getrawtransaction` verbose=false.
pub fn raw_hex<T: serde::Serialize>(value: &T) -> Result<String, String> {
    let bytes = serde_json::to_vec(value).map_err(|e| e.to_string())?;
    Ok(hex_encode(&bytes))
}

/// Ensure a commitment byte slice is formatted consistently when needed by
/// callers that only hold a `Commitment`.
pub fn commitment_hex(c: &Commitment) -> String {
    hex_encode(c.as_bytes())
}
