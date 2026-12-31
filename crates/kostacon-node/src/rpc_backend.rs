//! JSON-RPC backend exposing the node service (v0.3.0, RPC API version 3).
//!
//! Required methods: `getblockcount`, `getblock`, `getrawtransaction`,
//! `sendrawtransaction`, `getbalance`, `getnewaddress`, `scanoutputs`.
//! Helper methods: `generateblocks`, `createtransaction`,
//! `sendtransaction`/`sendtoaddress`, `getaddresses`, `getwalletoutputs`,
//! `getwalletinfo`, `getpeers`, `getinfo`, `getblockhash`, `getblockheader`,
//! `getbestblockhash`, `getmempoolinfo`, `getrawmempool`, `ping`, `help`.
//! v0.2.0 additions: `getdiagnostics`, `getnetworkinfo`, `gethealth`,
//! `getmetrics`, `validateaddress`, `encryptwallet`, `setringsize`.
//! v0.3.0 additions (`docs/RPC.md`):
//! * wallet: `exportwallet`, `importwallet`, `getseed` (password-confirmed),
//!   `getsubaddresses`, `gethistory` (JSON or CSV), `restorewallet`
//!   (mnemonic + optional `start_height`);
//! * finality: `getfinalityhalt`, and `resetfinalityhalt` (requires the
//!   confirmation phrase [`crate::service::FINALITY_HALT_RESET_PHRASE`]).
//!
//! All chain-facing responses go through [`crate::rpc_format`] which only
//! serializes public chain data. Plaintext amounts/addresses/blindings leave
//! the wallet only through `scanoutputs` (caller must present a view key) or
//! the explicit local-wallet helpers.

use crate::rpc_format;
use crate::service::{NodeService, ScanOutput, AGENT, FINALITY_HALT_RESET_PHRASE};
use kostacon_core::error::CoreError;
use kostacon_core::params::{
    block_subsidy, COINBASE_MATURITY, FINALITY_DEPTH, INITIAL_SUBSIDY, MAX_FEE_TIER, MAX_RING_SIZE,
    MIN_FEE, MIN_RING_SIZE, P2P_PROTOCOL_VERSION, RING_SIZE,
};
use kostacon_core::types::{Block, OutPoint, Transaction, TxInput, TxOutput};
use kostacon_crypto::coinbase::CoinbaseProof;
use kostacon_crypto::hash::{hex_decode, hex_decode_32, hex_encode};
use kostacon_crypto::range::RANGE_BITS;
use kostacon_crypto::{Address, Commitment, RangeProof, RingSignature};
use kostacon_rpc::{RpcBackend, RpcError, RPC_API_VERSION};
use kostacon_wallet::WALLET_PLAINTEXT_WARNING;
use kostacon_wallet_core::{ContactBook, ContactDraft, WalletError as UxError};
use serde_json::{json, Map, Value};
use std::sync::Arc;

const ATOMIC_PER_KST: u64 = 100_000_000;
const MAX_GENERATE_BLOCKS: u64 = 1000;

pub struct NodeRpcBackend {
    service: Arc<NodeService>,
}

impl NodeRpcBackend {
    pub fn new(service: Arc<NodeService>) -> Self {
        Self { service }
    }
}

fn map_core_error(err: CoreError) -> RpcError {
    match &err {
        CoreError::InvalidTransaction(_) => RpcError::new(-32010, err.to_string()),
        CoreError::InvalidBlock(_) | CoreError::Consensus(_) => {
            RpcError::new(-32013, err.to_string())
        }
        CoreError::NotFound(_) => RpcError::new(-32001, err.to_string()),
        CoreError::Wallet(_) => RpcError::new(-32012, err.to_string()),
        CoreError::Storage(_) | CoreError::Network(_) => RpcError::server(err.to_string()),
    }
}

fn not_found(msg: impl Into<String>) -> RpcError {
    RpcError::new(-32001, msg.into())
}

/// Map wallet-core UX errors onto JSON-RPC errors. Malformed contacts input is
/// an invalid-params error; backup/confirmation/wallet failures use the
/// existing wallet error code (-32012) so v3 clients can handle them uniformly.
fn map_ux_error(err: UxError) -> RpcError {
    match err {
        UxError::InvalidInput(_) | UxError::Contact(_) => RpcError::invalid_params(err.to_string()),
        _ => RpcError::new(-32012, err.to_string()),
    }
}

fn string_param(params: &Value, key: &str) -> Option<String> {
    match params {
        Value::Object(obj) => obj.get(key).and_then(|v| v.as_str()).map(str::to_string),
        Value::Array(arr) => arr.first().and_then(|v| v.as_str()).map(str::to_string),
        Value::String(s) => Some(s.clone()),
        _ => None,
    }
}

fn kst_string(atomic: u64) -> String {
    format!("{}.{:08}", atomic / ATOMIC_PER_KST, atomic % ATOMIC_PER_KST)
}

fn parse_u64_value(v: &Value) -> Option<u64> {
    match v {
        Value::Number(n) => n.as_u64(),
        Value::String(s) => s.trim().parse::<u64>().ok(),
        _ => None,
    }
}

fn parse_u64_param(v: &Value, name: &str) -> Result<u64, RpcError> {
    parse_u64_value(v).ok_or_else(|| {
        RpcError::invalid_params(format!(
            "{name} must be a non-negative integer (atomic units for amounts)"
        ))
    })
}

fn parse_hash32(s: &str) -> Result<[u8; 32], RpcError> {
    let trimmed = s.trim();
    let hex_part = trimmed.strip_prefix("0x").unwrap_or(trimmed);
    hex_decode_32(hex_part)
        .map_err(|e| RpcError::invalid_params(format!("invalid 32-byte hash: {e}")))
}

fn parse_address(s: &str) -> Result<Address, RpcError> {
    Address::decode(s.trim()).map_err(|e| RpcError::invalid_params(format!("invalid address: {e}")))
}

fn parse_verbosity(v: &Value) -> Result<u8, RpcError> {
    match v {
        Value::Number(n) => match n.as_u64() {
            Some(0) => Ok(0),
            Some(1) => Ok(1),
            Some(2) => Ok(2),
            Some(_) => Err(RpcError::invalid_params("verbosity must be 0, 1 or 2")),
            None => Err(RpcError::invalid_params("verbosity must be 0, 1 or 2")),
        },
        Value::Bool(b) => Ok(if *b { 1 } else { 0 }),
        Value::Null => Ok(1),
        _ => Err(RpcError::invalid_params("verbosity must be 0, 1 or 2")),
    }
}

fn hex_array<const N: usize>(v: &Value, name: &str) -> Result<[u8; N], RpcError> {
    let s = v
        .as_str()
        .ok_or_else(|| RpcError::invalid_params(format!("{name} must be a hex string")))?;
    let trimmed = s.trim();
    let hex_part = trimmed.strip_prefix("0x").unwrap_or(trimmed);
    let bytes = hex_decode(hex_part)
        .map_err(|e| RpcError::invalid_params(format!("{name}: invalid hex: {e}")))?;
    if bytes.len() != N {
        return Err(RpcError::invalid_params(format!(
            "{name}: expected {N} bytes, got {}",
            bytes.len()
        )));
    }
    let mut out = [0u8; N];
    out.copy_from_slice(&bytes);
    Ok(out)
}

fn obj_field<'a>(obj: &'a Map<String, Value>, key: &str, ctx: &str) -> Result<&'a Value, RpcError> {
    obj.get(key)
        .ok_or_else(|| RpcError::invalid_params(format!("{ctx}: missing field '{key}'")))
}

fn hex32_list(v: &Value, name: &str) -> Result<Vec<[u8; 32]>, RpcError> {
    let arr = v.as_array().ok_or_else(|| {
        RpcError::invalid_params(format!("{name} must be an array of hex strings"))
    })?;
    arr.iter()
        .enumerate()
        .map(|(i, item)| hex_array::<32>(item, &format!("{name}[{i}]")))
        .collect()
}

/// Parse a CLSAG signature `{c1, d, s[]}`. The legacy v0.1.0 `{c0, s, t}`
/// format is rejected explicitly by the required-field error (no silent
/// migration of unauthenticated signatures).
fn parse_ring_signature(v: &Value, name: &str) -> Result<RingSignature, RpcError> {
    let obj = v
        .as_object()
        .ok_or_else(|| RpcError::invalid_params(format!("{name} must be an object")))?;
    if obj.contains_key("c0") || obj.contains_key("t") {
        return Err(RpcError::invalid_params(format!(
            "{name}: legacy v0.1.0 ring signature (c0/t) is not accepted; expected CLSAG {{c1, d, s[]}}"
        )));
    }
    Ok(RingSignature {
        c1: hex_array::<32>(obj_field(obj, "c1", name)?, &format!("{name}.c1"))?,
        d: hex_array::<32>(obj_field(obj, "d", name)?, &format!("{name}.d"))?,
        s: hex32_list(obj_field(obj, "s", name)?, &format!("{name}.s"))?,
    })
}

/// Parse a flat Bulletproofs range proof `{a,s,t1,t2,taux,mu,t_hat,ip_a,ip_b,l[],r[]}`.
/// The legacy v0.1.0 `{bit_commitments, bits[]}` format is rejected explicitly.
fn parse_range_proof(v: &Value, name: &str) -> Result<RangeProof, RpcError> {
    let obj = v
        .as_object()
        .ok_or_else(|| RpcError::invalid_params(format!("{name} must be an object")))?;
    if obj.contains_key("bit_commitments") || obj.contains_key("bits") {
        return Err(RpcError::invalid_params(format!(
            "{name}: legacy v0.1.0 bit-decomposition range proof is not accepted; expected a 672-byte Bulletproofs proof"
        )));
    }
    let scalar = |key: &str| -> Result<[u8; 32], RpcError> {
        let value = obj_field(obj, key, name)?;
        hex_array::<32>(value, &format!("{name}.{key}"))
    };
    let rounds = |key: &str| -> Result<Vec<[u8; 32]>, RpcError> {
        let value = obj_field(obj, key, name)?;
        hex32_list(value, &format!("{name}.{key}"))
    };
    let proof = RangeProof {
        a: scalar("a")?,
        s: scalar("s")?,
        t1: scalar("t1")?,
        t2: scalar("t2")?,
        taux: scalar("taux")?,
        mu: scalar("mu")?,
        t_hat: scalar("t_hat")?,
        ip_a: scalar("ip_a")?,
        ip_b: scalar("ip_b")?,
        l: rounds("l")?,
        r: rounds("r")?,
    };
    // Structural check only (exact 6 rounds for 64-bit proofs). Cryptographic
    // verification happens in consensus validation; malformed sizes are
    // rejected here with a clear parameter error.
    if proof.l.len() != 6 || proof.r.len() != 6 {
        return Err(RpcError::invalid_params(format!(
            "{name}: expected 6 IPA rounds (64-bit range), got l={} r={}",
            proof.l.len(),
            proof.r.len()
        )));
    }
    Ok(proof)
}

/// Convert the privacy-safe formatted transaction (hex fields, as returned by
/// `createtransaction`/`getrawtransaction`) back into a protocol transaction.
/// Extra RPC metadata fields such as `txid`, `block_hash` and `confirmations`
/// are ignored.
fn parse_formatted_tx(obj: &Map<String, Value>) -> Result<Transaction, RpcError> {
    let ctx = "transaction";
    let version_u64 = obj_field(obj, "version", ctx)?
        .as_u64()
        .ok_or_else(|| RpcError::invalid_params("transaction.version must be an integer"))?;
    if version_u64 > u8::MAX as u64 {
        return Err(RpcError::invalid_params("transaction.version out of range"));
    }
    let coinbase_height = match obj.get("coinbase_height") {
        None | Some(Value::Null) => None,
        Some(v) => Some(v.as_u64().ok_or_else(|| {
            RpcError::invalid_params("transaction.coinbase_height must be an integer or null")
        })?),
    };
    let fee_tier = match obj.get("fee_tier") {
        None | Some(Value::Null) => 0u8,
        Some(v) => match v.as_u64() {
            Some(t) if t <= u8::MAX as u64 => t as u8,
            _ => {
                return Err(RpcError::invalid_params(
                    "transaction.fee_tier must be an integer in 0..=255",
                ))
            }
        },
    };
    let inputs_v = obj_field(obj, "inputs", ctx)?
        .as_array()
        .ok_or_else(|| RpcError::invalid_params("transaction.inputs must be an array"))?;
    let mut inputs = Vec::with_capacity(inputs_v.len());
    for (i, iv) in inputs_v.iter().enumerate() {
        let ictx = format!("transaction.inputs[{i}]");
        let io = iv
            .as_object()
            .ok_or_else(|| RpcError::invalid_params(format!("{ictx} must be an object")))?;
        let ring_v = obj_field(io, "ring", &ictx)?
            .as_array()
            .ok_or_else(|| RpcError::invalid_params(format!("{ictx}.ring must be an array")))?;
        let mut ring = Vec::with_capacity(ring_v.len());
        for (j, rv) in ring_v.iter().enumerate() {
            let rctx = format!("{ictx}.ring[{j}]");
            let ro = rv
                .as_object()
                .ok_or_else(|| RpcError::invalid_params(format!("{rctx} must be an object")))?;
            ring.push(OutPoint {
                txid: hex_array::<32>(obj_field(ro, "txid", &rctx)?, &format!("{rctx}.txid"))?,
                index: obj_field(ro, "index", &rctx)?.as_u64().ok_or_else(|| {
                    RpcError::invalid_params(format!("{rctx}.index must be an integer"))
                })? as u32,
            });
        }
        inputs.push(TxInput {
            ring,
            key_image: hex_array::<32>(
                obj_field(io, "key_image", &ictx)?,
                &format!("{ictx}.key_image"),
            )?,
            commitment: Commitment::from_bytes(hex_array::<32>(
                obj_field(io, "commitment", &ictx)?,
                &format!("{ictx}.commitment"),
            )?),
            signature: parse_ring_signature(
                obj_field(io, "signature", &ictx)?,
                &format!("{ictx}.signature"),
            )?,
        });
    }
    let outputs_v = obj_field(obj, "outputs", ctx)?
        .as_array()
        .ok_or_else(|| RpcError::invalid_params("transaction.outputs must be an array"))?;
    let mut outputs = Vec::with_capacity(outputs_v.len());
    for (i, ov) in outputs_v.iter().enumerate() {
        let octx = format!("transaction.outputs[{i}]");
        let oo = ov
            .as_object()
            .ok_or_else(|| RpcError::invalid_params(format!("{octx} must be an object")))?;
        outputs.push(TxOutput {
            stealth_pub: hex_array::<32>(
                obj_field(oo, "stealth_pub", &octx)?,
                &format!("{octx}.stealth_pub"),
            )?,
            commitment: Commitment::from_bytes(hex_array::<32>(
                obj_field(oo, "commitment", &octx)?,
                &format!("{octx}.commitment"),
            )?),
            enc_amount: hex_array::<8>(
                obj_field(oo, "enc_amount", &octx)?,
                &format!("{octx}.enc_amount"),
            )?,
            range_proof: parse_range_proof(
                obj_field(oo, "range_proof", &octx)?,
                &format!("{octx}.range_proof"),
            )?,
        });
    }
    let fee_commitment = match obj.get("fee_commitment") {
        None | Some(Value::Null) => None,
        Some(v) => Some(Commitment::from_bytes(hex_array::<32>(
            v,
            "transaction.fee_commitment",
        )?)),
    };
    let fee_range_proof = match obj.get("fee_range_proof") {
        None | Some(Value::Null) => None,
        Some(v) => Some(parse_range_proof(v, "transaction.fee_range_proof")?),
    };
    let tx_pub_key = hex_array::<32>(obj_field(obj, "tx_pub_key", ctx)?, "transaction.tx_pub_key")?;
    let coinbase_proof = match obj.get("coinbase_proof") {
        None | Some(Value::Null) => None,
        Some(v) => {
            let po = v.as_object().ok_or_else(|| {
                RpcError::invalid_params("transaction.coinbase_proof must be an object or null")
            })?;
            Some(CoinbaseProof {
                r: hex_array::<32>(
                    obj_field(po, "r", "transaction.coinbase_proof")?,
                    "transaction.coinbase_proof.r",
                )?,
                s: hex_array::<32>(
                    obj_field(po, "s", "transaction.coinbase_proof")?,
                    "transaction.coinbase_proof.s",
                )?,
            })
        }
    };
    Ok(Transaction {
        version: version_u64 as u8,
        coinbase_height,
        fee_tier,
        inputs,
        outputs,
        fee_commitment,
        fee_range_proof,
        tx_pub_key,
        coinbase_proof,
    })
}

fn parse_tx_object(obj: &Map<String, Value>) -> Result<Transaction, RpcError> {
    // In the formatted encoding `tx_pub_key` is a hex string; in the raw serde
    // encoding it is an array of 32 numbers.
    let formatted = obj
        .get("tx_pub_key")
        .map(|v| v.is_string())
        .unwrap_or(false);
    if formatted {
        parse_formatted_tx(obj)
    } else {
        serde_json::from_value(Value::Object(obj.clone()))
            .map_err(|e| RpcError::invalid_params(format!("invalid transaction object: {e}")))
    }
}

fn parse_tx_value(v: &Value) -> Result<Transaction, RpcError> {
    match v {
        Value::Object(obj) => parse_tx_object(obj),
        Value::String(s) => {
            let trimmed = s.trim();
            if trimmed.starts_with('{') {
                let value: Value = serde_json::from_str(trimmed).map_err(|e| {
                    RpcError::invalid_params(format!("invalid transaction JSON: {e}"))
                })?;
                match value {
                    Value::Object(obj) => parse_tx_object(&obj),
                    _ => Err(RpcError::invalid_params(
                        "transaction JSON must be an object",
                    )),
                }
            } else {
                let hex_part = trimmed.strip_prefix("0x").unwrap_or(trimmed);
                let bytes = hex_decode(hex_part).map_err(|e| {
                    RpcError::invalid_params(format!("invalid transaction hex: {e}"))
                })?;
                let value: Value = serde_json::from_slice(&bytes).map_err(|e| {
                    RpcError::invalid_params(format!("hex payload is not a JSON transaction: {e}"))
                })?;
                match value {
                    Value::Object(obj) => parse_tx_object(&obj),
                    _ => Err(RpcError::invalid_params(
                        "hex payload must decode to a transaction object",
                    )),
                }
            }
        }
        _ => Err(RpcError::invalid_params(
            "expected a transaction object, JSON string, or hex-encoded JSON transaction",
        )),
    }
}

impl NodeRpcBackend {
    fn block_by_selector(&self, selector: &Value) -> Result<Block, RpcError> {
        let found = match selector {
            Value::Number(n) => n
                .as_u64()
                .and_then(|h| self.service.get_block_by_height(h)),
            Value::String(s) => {
                let s = s.trim();
                if s == "latest" || s == "tip" {
                    self.service.get_block_by_height(self.service.height())
                } else if let Ok(h) = s.parse::<u64>() {
                    self.service.get_block_by_height(h)
                } else {
                    let hash = parse_hash32(s)?;
                    self.service.get_block_by_hash(&hash)
                }
            }
            _ => {
                return Err(RpcError::invalid_params(
                    "block selector must be a height number, a height string, a 64-hex hash, or 'latest'",
                ))
            }
        };
        found.ok_or_else(|| not_found("block not found"))
    }

    fn build_wallet_tx(&self, params: &Value) -> Result<Transaction, RpcError> {
        let (to_raw, amount, fee) = match params {
            Value::Object(obj) => {
                let to = obj
                    .get("to")
                    .or_else(|| obj.get("address"))
                    .and_then(|v| v.as_str())
                    .ok_or_else(|| RpcError::invalid_params("missing 'to' address"))?;
                let amount_v = obj
                    .get("amount")
                    .ok_or_else(|| RpcError::invalid_params("missing 'amount'"))?;
                let amount = parse_u64_param(amount_v, "amount")?;
                let fee = match obj.get("fee") {
                    None | Some(Value::Null) => None,
                    Some(v) => Some(parse_u64_param(v, "fee")?),
                };
                (to.to_string(), amount, fee)
            }
            Value::Array(arr) => {
                let to = arr
                    .first()
                    .and_then(|v| v.as_str())
                    .ok_or_else(|| RpcError::invalid_params("missing recipient address"))?;
                let amount_v = arr
                    .get(1)
                    .ok_or_else(|| RpcError::invalid_params("missing amount"))?;
                let amount = parse_u64_param(amount_v, "amount")?;
                let fee = match arr.get(2) {
                    None | Some(Value::Null) => None,
                    Some(v) => Some(parse_u64_param(v, "fee")?),
                };
                (to.to_string(), amount, fee)
            }
            _ => {
                return Err(RpcError::invalid_params(
                    "expected {to, amount, fee?} or [to, amount, fee?]",
                ))
            }
        };
        let to = parse_address(&to_raw)?;
        self.service
            .wallet_build_transaction(&to, amount, fee)
            .map_err(map_core_error)
    }

    fn balance_json(service: &NodeService) -> Result<Value, RpcError> {
        let bal = service.wallet_balance().map_err(map_core_error)?;
        Ok(json!({
            "total": bal.total,
            "available": bal.available,
            "immature": bal.immature,
            "spent": bal.spent,
            "total_kst": kst_string(bal.total),
            "available_kst": kst_string(bal.available),
            "immature_kst": kst_string(bal.immature),
            "spent_kst": kst_string(bal.spent),
            "unit": "atomic (1 KST = 100000000 atomic)",
        }))
    }

    fn handle_getblock(&self, params: &Value) -> Result<Value, RpcError> {
        let (selector, verbosity_value) = match params {
            Value::Object(obj) => {
                let sel = obj
                    .get("height")
                    .or_else(|| obj.get("hash"))
                    .or_else(|| obj.get("block"))
                    .cloned()
                    .ok_or_else(|| RpcError::invalid_params("missing 'height' or 'hash'"))?;
                (sel, obj.get("verbosity").cloned())
            }
            Value::Array(arr) => {
                let sel = arr
                    .first()
                    .cloned()
                    .ok_or_else(|| RpcError::invalid_params("missing block height or hash"))?;
                (sel, arr.get(1).cloned())
            }
            Value::Null => {
                return Err(RpcError::invalid_params("missing block height or hash"));
            }
            other => (other.clone(), None),
        };
        let verbosity = match verbosity_value {
            Some(v) => parse_verbosity(&v)?,
            None => 1,
        };
        let block = self.block_by_selector(&selector)?;
        match verbosity {
            0 => rpc_format::raw_hex(&block)
                .map(Value::String)
                .map_err(RpcError::server),
            1 => Ok(rpc_format::block_json(&block, false)),
            _ => Ok(rpc_format::block_json(&block, true)),
        }
    }

    fn handle_getrawtransaction(&self, params: &Value) -> Result<Value, RpcError> {
        let (txid_value, verbose_value) = match params {
            Value::Object(obj) => {
                let txid = obj
                    .get("txid")
                    .cloned()
                    .ok_or_else(|| RpcError::invalid_params("missing 'txid'"))?;
                (txid, obj.get("verbose").cloned())
            }
            Value::Array(arr) => (
                arr.first()
                    .cloned()
                    .ok_or_else(|| RpcError::invalid_params("missing txid"))?,
                arr.get(1).cloned(),
            ),
            Value::String(_) => (params.clone(), None),
            _ => return Err(RpcError::invalid_params("missing txid")),
        };
        let txid_str = txid_value
            .as_str()
            .ok_or_else(|| RpcError::invalid_params("txid must be a hex string"))?;
        let txid = parse_hash32(txid_str)?;
        let verbose = match verbose_value {
            None | Some(Value::Null) => true,
            Some(Value::Bool(b)) => b,
            Some(Value::Number(n)) => n.as_u64().map(|v| v != 0).unwrap_or(true),
            Some(_) => true,
        };
        let (tx, block_height, block_hash) = self
            .service
            .find_transaction(&txid)
            .ok_or_else(|| not_found(format!("transaction not found: {}", hex_encode(&txid))))?;
        if !verbose {
            return rpc_format::raw_hex(&tx)
                .map(Value::String)
                .map_err(RpcError::server);
        }
        let mut obj = match rpc_format::transaction_json(&tx) {
            Value::Object(m) => m,
            _ => Map::new(),
        };
        match (block_height, block_hash) {
            (Some(height), Some(hash)) => {
                obj.insert("block_height".into(), json!(height));
                obj.insert("block_hash".into(), json!(hex_encode(&hash)));
                obj.insert(
                    "confirmations".into(),
                    json!(self
                        .service
                        .height()
                        .saturating_sub(height)
                        .saturating_add(1)),
                );
                obj.insert("in_mempool".into(), json!(false));
            }
            _ => {
                obj.insert("block_height".into(), Value::Null);
                obj.insert("block_hash".into(), Value::Null);
                obj.insert("confirmations".into(), json!(0));
                obj.insert("in_mempool".into(), json!(true));
            }
        }
        Ok(Value::Object(obj))
    }

    fn handle_scanoutputs(&self, params: &Value) -> Result<Value, RpcError> {
        let view_key: String;
        let spend_key: Option<String>;
        let address: Option<String>;
        let from_height: u64;
        match params {
            Value::Object(obj) => {
                let view = obj
                    .get("view_key")
                    .or_else(|| obj.get("viewkey"))
                    .or_else(|| obj.get("view_key_hex"))
                    .and_then(|v| v.as_str())
                    .ok_or_else(|| RpcError::invalid_params("missing 'view_key'"))?;
                view_key = view.to_string();
                spend_key = obj
                    .get("spend_key")
                    .or_else(|| obj.get("spendkey"))
                    .or_else(|| obj.get("spend_key_hex"))
                    .and_then(|v| v.as_str())
                    .filter(|s| !s.is_empty())
                    .map(|s| s.to_string());
                address = obj
                    .get("address")
                    .and_then(|v| v.as_str())
                    .filter(|s| !s.is_empty())
                    .map(|s| s.to_string());
                from_height = match obj.get("from_height") {
                    None | Some(Value::Null) => 0,
                    Some(v) => parse_u64_param(v, "from_height")?,
                };
            }
            Value::Array(arr) => {
                view_key = arr
                    .first()
                    .and_then(|v| v.as_str())
                    .ok_or_else(|| RpcError::invalid_params("missing view key"))?
                    .to_string();
                spend_key = arr
                    .get(1)
                    .and_then(|v| v.as_str())
                    .filter(|s| !s.is_empty())
                    .map(|s| s.to_string());
                address = arr
                    .get(2)
                    .and_then(|v| v.as_str())
                    .filter(|s| !s.is_empty())
                    .map(|s| s.to_string());
                from_height = match arr.get(3) {
                    None | Some(Value::Null) => 0,
                    Some(v) => parse_u64_param(v, "from_height")?,
                };
            }
            _ => {
                return Err(RpcError::invalid_params(
                    "scanoutputs expects {view_key, spend_key?, address?, from_height?} or [view_key, spend_key?, address?, from_height?]",
                ))
            }
        }
        let outputs: Vec<ScanOutput> = self
            .service
            .scan_outputs(
                &view_key,
                spend_key.as_deref(),
                address.as_deref(),
                from_height,
            )
            .map_err(map_core_error)?;
        serde_json::to_value(outputs).map_err(|e| RpcError::server(e.to_string()))
    }

    fn handle_createwatchwallet(&self, params: &Value) -> Result<Value, RpcError> {
        let (view_key, address) = match params {
            Value::Object(obj) => {
                let v = obj
                    .get("view_key")
                    .or_else(|| obj.get("viewkey"))
                    .and_then(|v| v.as_str())
                    .ok_or_else(|| RpcError::invalid_params("missing 'view_key'"))?;
                let a = obj
                    .get("address")
                    .and_then(|v| v.as_str())
                    .ok_or_else(|| RpcError::invalid_params("missing 'address'"))?;
                (v.to_string(), a.to_string())
            }
            Value::Array(arr) => {
                let v = arr
                    .first()
                    .and_then(|v| v.as_str())
                    .ok_or_else(|| RpcError::invalid_params("missing view key"))?;
                let a = arr
                    .get(1)
                    .and_then(|v| v.as_str())
                    .ok_or_else(|| RpcError::invalid_params("missing address"))?;
                (v.to_string(), a.to_string())
            }
            _ => {
                return Err(RpcError::invalid_params(
                    "createwatchwallet expects {view_key, address} or [view_key, address]",
                ))
            }
        };
        self.service
            .create_watch_only_wallet(&view_key, &address)
            .map_err(map_core_error)?;
        Ok(json!({
            "created": true,
            "can_spend": false,
            "can_scan": true,
            "address": address,
        }))
    }

    fn handle_watchonlyaddaddress(&self, params: &Value) -> Result<Value, RpcError> {
        let (view_key, address) = match params {
            Value::Object(obj) => {
                let v = obj
                    .get("view_key")
                    .or_else(|| obj.get("viewkey"))
                    .and_then(|v| v.as_str())
                    .ok_or_else(|| RpcError::invalid_params("missing 'view_key'"))?;
                let a = obj
                    .get("address")
                    .and_then(|v| v.as_str())
                    .ok_or_else(|| RpcError::invalid_params("missing 'address'"))?;
                (v.to_string(), a.to_string())
            }
            Value::Array(arr) => {
                let v = arr
                    .first()
                    .and_then(|v| v.as_str())
                    .ok_or_else(|| RpcError::invalid_params("missing view key"))?;
                let a = arr
                    .get(1)
                    .and_then(|v| v.as_str())
                    .ok_or_else(|| RpcError::invalid_params("missing address"))?;
                (v.to_string(), a.to_string())
            }
            _ => {
                return Err(RpcError::invalid_params(
                    "watchonlyaddaddress expects {view_key, address} or [view_key, address]",
                ))
            }
        };
        self.service
            .watch_only_add_address_with_key(&view_key, &address)
            .map_err(map_core_error)?;
        Ok(json!({ "added": true, "address": address, "can_spend": false }))
    }

    fn handle_watchonlyoutputs(&self) -> Result<Value, RpcError> {
        let scan = self.service.watch_only_scan().map_err(map_core_error)?;
        let outputs: Vec<Value> = scan
            .outputs
            .iter()
            .map(|o| {
                json!({
                    "txid": hex_encode(&o.outpoint.txid),
                    "output_index": o.outpoint.index,
                    "address_index": o.address_index,
                    "amount": o.amount,
                    "height": o.height,
                    "coinbase": o.coinbase,
                    "unlock_height": o.unlock_height,
                    "spent": Value::Null,
                    "commitment": hex_encode(&o.commitment),
                })
            })
            .collect();
        Ok(json!({
            "outputs": outputs,
            "balance": {
                "total": scan.balance.total,
                "available": scan.balance.available,
                "immature": scan.balance.immature,
                "spent": 0,
            },
            "next_height": scan.next_height,
            "can_spend": false,
        }))
    }

    fn handle_banpeer(&self, params: &Value) -> Result<Value, RpcError> {
        let (addr, secs) = match params {
            Value::Object(obj) => {
                let a = obj
                    .get("address")
                    .or_else(|| obj.get("addr"))
                    .and_then(|v| v.as_str())
                    .ok_or_else(|| RpcError::invalid_params("missing 'address'"))?;
                let s = match obj.get("seconds") {
                    None | Some(Value::Null) => 3600,
                    Some(v) => parse_u64_param(v, "seconds")?,
                };
                (a.to_string(), s)
            }
            Value::Array(arr) => {
                let a = arr
                    .first()
                    .and_then(|v| v.as_str())
                    .ok_or_else(|| RpcError::invalid_params("missing peer address"))?;
                let s = match arr.get(1) {
                    None | Some(Value::Null) => 3600,
                    Some(v) => parse_u64_param(v, "seconds")?,
                };
                (a.to_string(), s)
            }
            _ => {
                return Err(RpcError::invalid_params(
                    "banpeer expects {address, seconds?} or [address, seconds?]",
                ))
            }
        };
        let Some(net) = self.service.network_handle() else {
            return Err(RpcError::server("P2P network is not started"));
        };
        let score = net.ban_peer(&addr, secs);
        self.service.persist_peer_scores();
        serde_json::to_value(score).map_err(|e| RpcError::server(e.to_string()))
    }

    fn handle_resetfinalityhalt(&self, params: &Value) -> Result<Value, RpcError> {
        let confirm = match params {
            Value::Array(a) => a.first().and_then(|v| v.as_str()).map(|s| s.to_string()),
            Value::Object(o) => o
                .get("confirm")
                .or_else(|| o.get("confirmation"))
                .and_then(|v| v.as_str())
                .map(|s| s.to_string()),
            Value::String(s) => Some(s.clone()),
            _ => None,
        }
        .ok_or_else(|| {
            RpcError::invalid_params(format!(
                "resetfinalityhalt requires the confirmation phrase \"{FINALITY_HALT_RESET_PHRASE}\""
            ))
        })?;
        let previous = self
            .service
            .reset_finality_halt(&confirm)
            .map_err(map_core_error)?;
        Ok(json!({
            "reset": true,
            "was_halted": previous.is_some(),
            "previous": previous,
            "note": "in-memory and persisted halt cleared; the node stays on its current active chain — verify against an independent source before mining or accepting funds (docs/TESTNET.md)",
        }))
    }

    fn handle_getseed(&self, params: &Value) -> Result<Value, RpcError> {
        let (password, confirmation) = match params {
            Value::Object(o) => (
                o.get("password")
                    .and_then(|v| v.as_str())
                    .filter(|s| !s.is_empty())
                    .map(|s| s.to_string()),
                o.get("confirmation")
                    .or_else(|| o.get("confirm"))
                    .and_then(|v| v.as_str())
                    .map(|s| s.to_string()),
            ),
            Value::Array(a) => (
                a.first()
                    .and_then(|v| v.as_str())
                    .filter(|s| !s.is_empty())
                    .map(|s| s.to_string()),
                a.get(1).and_then(|v| v.as_str()).map(|s| s.to_string()),
            ),
            Value::String(s) if !s.is_empty() => (Some(s.clone()), None),
            _ => (None, None),
        };
        let reveal = self
            .service
            .wallet_reveal_seed(password.as_deref(), confirmation.as_deref())
            .map_err(map_core_error)?;
        let mut obj =
            match serde_json::to_value(&reveal).map_err(|e| RpcError::server(e.to_string()))? {
                Value::Object(m) => m,
                _ => Map::new(),
            };
        obj.insert(
            "warning".into(),
            json!("the seed/mnemonic is a bearer secret: anyone who obtains it can spend all funds; never share or log it"),
        );
        Ok(Value::Object(obj))
    }

    fn handle_getsubaddresses(&self) -> Result<Value, RpcError> {
        let views = self.service.wallet_subaddresses().map_err(map_core_error)?;
        serde_json::to_value(views).map_err(|e| RpcError::server(e.to_string()))
    }

    fn handle_gethistory(&self, params: &Value) -> Result<Value, RpcError> {
        let format = match params {
            Value::Object(o) => o
                .get("format")
                .and_then(|v| v.as_str())
                .unwrap_or("json")
                .to_ascii_lowercase(),
            Value::Array(a) => a
                .first()
                .and_then(|v| v.as_str())
                .unwrap_or("json")
                .to_ascii_lowercase(),
            Value::String(s) => s.to_ascii_lowercase(),
            _ => "json".to_string(),
        };
        match format.as_str() {
            "csv" => {
                let csv = self.service.wallet_history_csv().map_err(map_core_error)?;
                Ok(json!({"format": "csv", "csv": csv}))
            }
            "json" => {
                let records = self.service.wallet_history().map_err(map_core_error)?;
                Ok(json!({"format": "json", "records": records}))
            }
            other => Err(RpcError::invalid_params(format!(
                "gethistory format must be 'json' or 'csv', got '{other}'"
            ))),
        }
    }

    fn handle_exportwallet(&self, params: &Value) -> Result<Value, RpcError> {
        let password = match params {
            Value::Array(a) => a.first().and_then(|v| v.as_str()),
            Value::Object(o) => o.get("password").and_then(|v| v.as_str()),
            Value::String(s) => Some(s.as_str()),
            _ => None,
        }
        .filter(|s| !s.is_empty())
        .ok_or_else(|| {
            RpcError::invalid_params("exportwallet requires a backup password string")
        })?;
        let backup = self
            .service
            .wallet_export(password)
            .map_err(map_core_error)?;
        let p = kostacon_wallet::Argon2Params::default_v3();
        Ok(json!({
            "format": "kostacon-wallet-encrypted-v3",
            "version": kostacon_wallet::WALLET_FILE_VERSION,
            "cipher": kostacon_wallet::ENCRYPTED_WALLET_CIPHER,
            "kdf": kostacon_wallet::ENCRYPTED_WALLET_KDF,
            "argon2": {"m_cost_kib": p.m_cost_kib, "t_cost": p.t_cost, "p_cost": p.p_cost},
            "backup": backup,
            "warning": "the backup is encrypted with the supplied password; anyone holding both can spend all wallet funds",
        }))
    }

    fn handle_importwallet(&self, params: &Value) -> Result<Value, RpcError> {
        let (backup, password) = match params {
            Value::Object(o) => (
                o.get("backup").and_then(|v| v.as_str()),
                o.get("password").and_then(|v| v.as_str()),
            ),
            Value::Array(a) => (
                a.first().and_then(|v| v.as_str()),
                a.get(1).and_then(|v| v.as_str()),
            ),
            _ => (None, None),
        };
        let backup = backup.filter(|s| !s.trim().is_empty()).ok_or_else(|| {
            RpcError::invalid_params("importwallet requires the encrypted backup string")
        })?;
        let password = password
            .filter(|s| !s.is_empty())
            .ok_or_else(|| RpcError::invalid_params("importwallet requires the backup password"))?;
        let info = self
            .service
            .wallet_import(backup, password)
            .map_err(map_core_error)?;
        Ok(json!({
            "imported": true,
            "address_count": info.address_count,
            "restore_height": info.restore_height,
            "ring_size": info.ring_size,
            "has_mnemonic": info.has_mnemonic,
            "note": "embedded wallet replaced and re-saved with the node's current wallet persistence mode; old wallet is not recoverable unless exported separately",
        }))
    }

    fn handle_restorewallet(&self, params: &Value) -> Result<Value, RpcError> {
        let (mnemonic, passphrase, start_height) = match params {
            Value::Object(o) => (
                o.get("mnemonic")
                    .or_else(|| o.get("phrase"))
                    .and_then(|v| v.as_str()),
                o.get("passphrase").and_then(|v| v.as_str()).unwrap_or(""),
                match o.get("start_height").or_else(|| o.get("restore_height")) {
                    None | Some(Value::Null) => 0u64,
                    Some(v) => parse_u64_param(v, "start_height")?,
                },
            ),
            Value::Array(a) => (
                a.first().and_then(|v| v.as_str()),
                a.get(1).and_then(|v| v.as_str()).unwrap_or(""),
                match a.get(2) {
                    None | Some(Value::Null) => 0u64,
                    Some(v) => parse_u64_param(v, "start_height")?,
                },
            ),
            Value::String(s) => (Some(s.as_str()), "", 0u64),
            _ => (None, "", 0u64),
        };
        let mnemonic = mnemonic.filter(|s| !s.trim().is_empty()).ok_or_else(|| {
            RpcError::invalid_params("restorewallet requires a BIP39 mnemonic string")
        })?;
        let fingerprint = self
            .service
            .wallet_restore_from_mnemonic_at(mnemonic, passphrase, start_height)
            .map_err(map_core_error)?;
        Ok(json!({
            "restored": true,
            "fingerprint": hex_encode(&fingerprint),
            "start_height": start_height,
            "scan_mode": if start_height == 0 { "full scan from genesis" } else { "scan from start_height" },
            "note": "wallet replaced and re-saved; call getnewaddress (if needed) and getwalletoutputs to rescan",
        }))
    }

    // ------------------------------------------------------------------
    // v0.5.0 UX additions (RPC API version stays 3)
    // ------------------------------------------------------------------

    fn contacts_path(&self) -> std::path::PathBuf {
        // The node has one embedded wallet. Its address book lives next to the
        // wallet file so every RPC/CLI/GUI process pointed at the same node
        // shares one book. The directory is created by ContactBook on save.
        self.service.wallet_path.with_file_name("contacts.json")
    }

    fn contacts_book(&self) -> Result<ContactBook, RpcError> {
        ContactBook::open(self.contacts_path()).map_err(map_ux_error)
    }

    fn contact_draft_from_params(params: &Value) -> Result<ContactDraft, RpcError> {
        let draft = match params {
            Value::Object(obj) => ContactDraft {
                name: obj
                    .get("name")
                    .and_then(|v| v.as_str())
                    .ok_or_else(|| RpcError::invalid_params("contacts_add: missing 'name'"))?
                    .to_string(),
                address: obj
                    .get("address")
                    .and_then(|v| v.as_str())
                    .ok_or_else(|| RpcError::invalid_params("contacts_add: missing 'address'"))?
                    .to_string(),
                note: obj
                    .get("note")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string(),
            },
            Value::Array(arr) => ContactDraft {
                name: arr
                    .first()
                    .and_then(|v| v.as_str())
                    .ok_or_else(|| RpcError::invalid_params("contacts_add: missing name"))?
                    .to_string(),
                address: arr
                    .get(1)
                    .and_then(|v| v.as_str())
                    .ok_or_else(|| RpcError::invalid_params("contacts_add: missing address"))?
                    .to_string(),
                note: arr
                    .get(2)
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string(),
            },
            _ => {
                return Err(RpcError::invalid_params(
                    "contacts_add expects {name, address, note?} or [name, address, note?]",
                ))
            }
        };
        Ok(draft)
    }

    fn handle_contacts_add(&self, params: &Value) -> Result<Value, RpcError> {
        let draft = Self::contact_draft_from_params(params)?;
        let mut book = self.contacts_book()?;
        let contact = book.add(&draft).map_err(map_ux_error)?;
        serde_json::to_value(contact).map_err(|e| RpcError::server(e.to_string()))
    }

    fn handle_contacts_list(&self) -> Result<Value, RpcError> {
        let book = self.contacts_book()?;
        let contacts = book.contacts().to_vec();
        Ok(json!({
            "count": contacts.len(),
            "contacts": contacts,
        }))
    }

    fn handle_contacts_edit(&self, params: &Value) -> Result<Value, RpcError> {
        let (id, name, address, note) = match params {
            Value::Object(obj) => (
                obj.get("id")
                    .and_then(parse_u64_value)
                    .ok_or_else(|| RpcError::invalid_params("contacts_edit: missing integer 'id'"))?,
                obj.get("name").and_then(|v| v.as_str()).map(str::to_string),
                obj.get("address").and_then(|v| v.as_str()).map(str::to_string),
                obj.get("note").and_then(|v| v.as_str()).map(str::to_string),
            ),
            Value::Array(arr) => (
                arr.first()
                    .and_then(parse_u64_value)
                    .ok_or_else(|| RpcError::invalid_params("contacts_edit: missing integer id"))?,
                arr.get(1).and_then(|v| v.as_str()).map(str::to_string),
                arr.get(2).and_then(|v| v.as_str()).map(str::to_string),
                arr.get(3).and_then(|v| v.as_str()).map(str::to_string),
            ),
            _ => {
                return Err(RpcError::invalid_params(
                    "contacts_edit expects {id, name?, address?, note?} or [id, name?, address?, note?]",
                ))
            }
        };
        if name.is_none() && address.is_none() && note.is_none() {
            return Err(RpcError::invalid_params(
                "contacts_edit requires at least one of 'name', 'address', 'note'",
            ));
        }
        let mut book = self.contacts_book()?;
        let existing = book
            .get(id)
            .cloned()
            .ok_or_else(|| RpcError::new(-32001, format!("contact {id} not found")))?;
        let draft = ContactDraft {
            name: name.unwrap_or(existing.name),
            address: address.unwrap_or(existing.address),
            note: note.unwrap_or(existing.note),
        };
        let updated = book.edit(id, &draft).map_err(map_ux_error)?;
        serde_json::to_value(updated).map_err(|e| RpcError::server(e.to_string()))
    }

    fn handle_contacts_remove(&self, params: &Value) -> Result<Value, RpcError> {
        let id_value = match params {
            Value::Array(arr) => arr.first(),
            Value::Object(obj) => obj.get("id"),
            other => Some(other),
        }
        .ok_or_else(|| RpcError::invalid_params("contacts_remove: missing 'id'"))?;
        let id = parse_u64_value(id_value)
            .ok_or_else(|| RpcError::invalid_params("contacts_remove: 'id' must be an integer"))?;
        let mut book = self.contacts_book()?;
        let removed = book
            .remove(id)
            .map_err(|e| RpcError::new(-32001, e.to_string()))?;
        Ok(json!({"removed": true, "contact": removed}))
    }

    fn handle_backup_export(&self, params: &Value) -> Result<Value, RpcError> {
        let password = string_param(params, "password")
            .filter(|s| !s.is_empty())
            .ok_or_else(|| {
                RpcError::invalid_params("backup_export requires a backup password string")
            })?;
        let backup = self
            .service
            .wallet_export_backup(&password)
            .map_err(map_core_error)?;
        let info = kostacon_wallet_core::backup::peek_backup(&backup).map_err(map_ux_error)?;
        Ok(json!({
            "exported": true,
            "format": info.format,
            "format_version": info.format_version,
            "wallet_name": info.wallet_name,
            "checksum": info.checksum,
            "backup": backup,
            "warning": "the backup is encrypted with the supplied password and protected by a SHA-256 checksum; anyone holding the file and password can spend all wallet funds",
        }))
    }

    fn handle_backup_import(&self, params: &Value) -> Result<Value, RpcError> {
        let (backup, password) = match params {
            Value::Object(obj) => (
                obj.get("backup")
                    .and_then(|v| v.as_str())
                    .map(str::to_string),
                obj.get("password")
                    .and_then(|v| v.as_str())
                    .map(str::to_string),
            ),
            Value::Array(arr) => (
                arr.first().and_then(|v| v.as_str()).map(str::to_string),
                arr.get(1).and_then(|v| v.as_str()).map(str::to_string),
            ),
            _ => (None, None),
        };
        let backup = backup.filter(|s| !s.trim().is_empty()).ok_or_else(|| {
            RpcError::invalid_params("backup_import requires the backup document string")
        })?;
        let password = password.filter(|s| !s.is_empty()).ok_or_else(|| {
            RpcError::invalid_params("backup_import requires the backup password")
        })?;
        let info = self
            .service
            .wallet_import_backup(&backup, &password)
            .map_err(map_core_error)?;
        Ok(json!({
            "imported": true,
            "format_version": kostacon_wallet_core::BACKUP_FORMAT_VERSION,
            "checksum_verified": true,
            "address_count": info.address_count,
            "restore_height": info.restore_height,
            "ring_size": info.ring_size,
            "has_mnemonic": info.has_mnemonic,
            "note": "embedded wallet replaced from a checksummed backup and re-saved with the node's current wallet persistence mode; old wallet is not recoverable unless exported separately",
        }))
    }

    fn handle_seed_export(&self, params: &Value) -> Result<Value, RpcError> {
        let (password, confirmation) = match params {
            Value::Object(obj) => (
                obj.get("password")
                    .and_then(|v| v.as_str())
                    .filter(|s| !s.is_empty())
                    .map(str::to_string),
                obj.get("confirmation")
                    .or_else(|| obj.get("confirm"))
                    .and_then(|v| v.as_str())
                    .map(str::to_string),
            ),
            Value::Array(arr) => (
                arr.first()
                    .and_then(|v| v.as_str())
                    .filter(|s| !s.is_empty())
                    .map(str::to_string),
                arr.get(1).and_then(|v| v.as_str()).map(str::to_string),
            ),
            Value::String(s) if !s.is_empty() => (Some(s.clone()), None),
            _ => (None, None),
        };
        if password.is_none() && confirmation.is_none() {
            return Err(RpcError::invalid_params(
                "seed_export requires {password} for an encrypted node wallet, or {confirmation:\"SHOW_SEED\"} for a plaintext development wallet",
            ));
        }
        let reveal = self
            .service
            .wallet_reveal_seed(password.as_deref(), confirmation.as_deref())
            .map_err(map_core_error)?;
        let mut obj =
            match serde_json::to_value(&reveal).map_err(|e| RpcError::server(e.to_string()))? {
                Value::Object(m) => m,
                _ => Map::new(),
            };
        obj.insert("exported".into(), json!(true));
        obj.insert(
            "warning".into(),
            json!("the seed/mnemonic is a bearer secret: anyone who obtains it can spend all funds; never share, log, photograph or paste it into a website"),
        );
        Ok(Value::Object(obj))
    }

    fn handle_generateblocks(&self, params: &Value) -> Result<Value, RpcError> {
        let (count_value, address_value) = match params {
            Value::Object(obj) => {
                let count = obj
                    .get("count")
                    .or_else(|| obj.get("nblocks"))
                    .or_else(|| obj.get("blocks"))
                    .cloned()
                    .ok_or_else(|| RpcError::invalid_params("missing 'count'"))?;
                (count, obj.get("address").cloned())
            }
            Value::Array(arr) => (
                arr.first()
                    .cloned()
                    .ok_or_else(|| RpcError::invalid_params("missing block count"))?,
                arr.get(1).cloned(),
            ),
            Value::Number(_) => (params.clone(), None),
            _ => {
                return Err(RpcError::invalid_params(
                    "expected count or [count, address?]",
                ))
            }
        };
        let count = parse_u64_param(&count_value, "count")?;
        if count > MAX_GENERATE_BLOCKS {
            return Err(RpcError::invalid_params(format!(
                "count {count} exceeds maximum {MAX_GENERATE_BLOCKS} per call"
            )));
        }
        let address = match address_value {
            None | Some(Value::Null) => self
                .service
                .wallet_default_address()
                .map_err(map_core_error)?,
            Some(Value::String(s)) => parse_address(&s)?,
            Some(_) => return Err(RpcError::invalid_params("address must be a kst1... string")),
        };
        let hashes = self
            .service
            .mine_blocks(&address, count)
            .map_err(map_core_error)?;
        Ok(json!(hashes
            .iter()
            .map(|h| hex_encode(h))
            .collect::<Vec<_>>()))
    }

    fn handle_getinfo(&self) -> Result<Value, RpcError> {
        let height = self.service.height();
        let tip_block = self.service.get_block_by_height(height);
        let tip_bits = tip_block
            .as_ref()
            .map(|b| b.header.difficulty_bits)
            .unwrap_or(0);
        let balances = NodeRpcBackend::balance_json(&self.service)?;
        let fee_tiers: Vec<Value> = (0..=MAX_FEE_TIER)
            .filter_map(|t| {
                kostacon_core::params::fee_tier_threshold(t)
                    .map(|threshold| json!({"tier": t, "min_fee": threshold}))
            })
            .collect();
        Ok(json!({
            "version": env!("CARGO_PKG_VERSION"),
            "protocol_version": kostacon_core::params::PROTOCOL_VERSION,
            "api_version": RPC_API_VERSION,
            "p2p_protocol_version": P2P_PROTOCOL_VERSION,
            "agent": AGENT,
            "chain_id": hex_encode(&self.service.chain_id),
            "height": height,
            "blocks": height.saturating_add(1),
            "best_block_hash": hex_encode(&self.service.tip_hash()),
            "tip_difficulty_bits": tip_bits,
            "next_difficulty_bits": self.service.next_difficulty_bits(),
            "engine": self.service.engine_name(),
            "engine_pouw": self.service.engine_is_pouw(),
            "mempool_size": self.service.mempool_len(),
            "mempool_bytes": self.service.mempool_bytes(),
            "peer_count": self.service.peer_count(),
            "wallet_address_count": self.service.wallet_address_count(),
            "balance": balances,
            "wallet_encrypted": self.service.wallet_is_encrypted(),
            "wallet_warning": if self.service.wallet_is_encrypted() {
                Value::Null
            } else {
                json!(WALLET_PLAINTEXT_WARNING)
            },
            "wallet_kdf": if self.service.wallet_is_encrypted() {
                json!({
                    "kdf": kostacon_wallet::ENCRYPTED_WALLET_KDF,
                    "cipher": kostacon_wallet::ENCRYPTED_WALLET_CIPHER,
                    "argon2": {
                        "m_cost_kib": kostacon_wallet::ARGON2_M_COST_KIB,
                        "t_cost": kostacon_wallet::ARGON2_T_COST,
                        "p_cost": kostacon_wallet::ARGON2_P_COST,
                    },
                    "file_version": kostacon_wallet::WALLET_FILE_VERSION,
                })
            } else {
                Value::Null
            },
            "finality_halt": self.service.finality_halt(),
            "finality_halt_record": self.service.finality_halt_record(),
            "privacy": {
                "ring_signature": "CLSAG (linkable, compact)",
                "ring_size": self.service.wallet_ring_size(),
                "default_ring_size": RING_SIZE,
                "min_ring_size": MIN_RING_SIZE,
                "max_ring_size": MAX_RING_SIZE,
                "range_proof": "Bulletproofs (single-value 64-bit, logarithmic inner-product argument, 6 IPA rounds)",
                "range_proof_bytes": 9 * 32 + 12 * 32,
                "range_bits": RANGE_BITS,
                "range_proof_impl": "bulletproofs-single-value-v2",
                "transparent_transactions": false,
                "hidden": ["sender", "recipient", "amount"],
                "addresses": "main kst1 addresses and Monero-style ksub1 subaddresses",
                "fee": "hidden in a Pedersen commitment plus a fee-tier range proof; fees are burned",
                "tx_relay": "Dandelion++ with epochs (time or block rotation), per-hop p_fluff=0.1, stem then FluffTx diffusion",
                "decoy_selection": "wallet-driven calibrated gamma age law (method of moments, >=256 outputs; fallback k=19.28 theta=1.0), ages 10..=max(10, height/10)+jitter(0..=32), uniform output per age bucket, real inputs excluded",
                "cover_traffic": {
                    "compiled": NodeService::cover_traffic_compiled(),
                    "default": "off (opt-in via --cover-traffic / config cover_traffic = true)",
                    "sent": self.service.cover_traffic_stats().0,
                    "skipped": self.service.cover_traffic_stats().1,
                },
            },
            "consensus": {
                "engine": self.service.engine_name(),
                "pow": self.service.engine_name(),
                "difficulty": if self.service.engine_is_pouw() {
                    "cost-aware LWMA (window 10, solvetime clamp 1..=6x target 10s, D = 2^bits * DIM^3)"
                } else {
                    "LWMA (window 20, solvetime clamp 1..=6x target 2s)"
                },
                "finality_depth": FINALITY_DEPTH,
                "coinbase_maturity": COINBASE_MATURITY,
                "initial_subsidy": INITIAL_SUBSIDY,
                "subsidy_at_height": block_subsidy(height.saturating_add(1)),
                "min_fee": MIN_FEE,
                "fee_tiers": fee_tiers,
            },
        }))
    }

    fn health_body(&self) -> (bool, Value) {
        let halt = self.service.finality_halt();
        let (healthy, status) = match &halt {
            None => (true, "ok"),
            Some(_) => (false, "halted"),
        };
        let body = json!({
            "status": status,
            "healthy": healthy,
            "agent": AGENT,
            "version": env!("CARGO_PKG_VERSION"),
            "protocol_version": kostacon_core::params::PROTOCOL_VERSION,
            "api_version": RPC_API_VERSION,
            "uptime_secs": self.service.uptime_secs(),
            "height": self.service.height(),
            "best_block_hash": hex_encode(&self.service.tip_hash()),
            "engine": self.service.engine_name(),
            "finality_halt": halt,
            "finality_halt_record": self.service.finality_halt_record(),
            "mempool_size": self.service.mempool_len(),
            "peer_count": self.service.peer_count(),
            "wallet_encrypted": self.service.wallet_is_encrypted(),
        });
        (healthy, body)
    }

    /// Readiness for `GET /ready`: the process is up, not finality-halted and
    /// storage reports integrity `"ok"`. Syncing peers do not make a node
    /// unready (it can serve blocks from genesis); a broken database or a
    /// finality halt does. HTTP status is 200 when ready, 503 otherwise.
    fn ready_body(&self) -> (bool, Value) {
        let (healthy, health) = self.health_body();
        let integrity = self.service.storage_integrity_check();
        let storage_ok = matches!(&integrity, Ok(s) if s == "ok");
        let ready = healthy && storage_ok;
        let reasons: Vec<&str> = {
            let mut r = Vec::new();
            if !healthy {
                r.push("finality_halt");
            }
            if !storage_ok {
                r.push("storage_integrity");
            }
            r
        };
        let body = json!({
            "ready": ready,
            "status": if ready { "ready" } else { "not_ready" },
            "reasons": reasons,
            "height": self.service.height(),
            "best_block_hash": hex_encode(&self.service.tip_hash()),
            "engine": self.service.engine_name(),
            "storage_integrity": match &integrity {
                Ok(s) => json!(s),
                Err(e) => json!(format!("error: {e}")),
            },
            "storage_schema_version": self.service.storage_schema_version().ok().flatten(),
            "finality_halt": self.service.finality_halt(),
            "peer_count": self.service.peer_count(),
            "uptime_secs": self.service.uptime_secs(),
            "health": health,
        });
        (ready, body)
    }

    fn diagnostics_json(&self) -> Value {
        let (healthy, health) = self.health_body();
        let storage_schema = self.service.storage_schema_version();
        let integrity = self.service.storage_integrity_check();
        let net_stats = self.service.network_stats();
        let node_stats = self.service.p2p_node_stats();
        let entries = self.service.mempool_entries();
        json!({
            "agent": AGENT,
            "version": env!("CARGO_PKG_VERSION"),
            "protocol_version": kostacon_core::params::PROTOCOL_VERSION,
            "api_version": RPC_API_VERSION,
            "p2p_protocol_version": P2P_PROTOCOL_VERSION,
            "uptime_secs": self.service.uptime_secs(),
            "engine": self.service.engine_name(),
            "healthy": healthy,
            "health": health,
            "chain": {
                "chain_id": hex_encode(&self.service.chain_id),
                "height": self.service.height(),
                "best_block_hash": hex_encode(&self.service.tip_hash()),
                "known_blocks": self.service.known_block_count(),
                "side_tips": self.service.side_tip_count(),
                "finality_depth": FINALITY_DEPTH,
                "finality_halt": self.service.finality_halt(),
                "finality_halt_record": self.service.finality_halt_record(),
            },
            "storage": {
                "schema_version": storage_schema.as_ref().ok().cloned().flatten(),
                "expected_schema_version": kostacon_storage::SCHEMA_VERSION,
                "integrity": match &integrity {
                    Ok(s) => json!(s),
                    Err(e) => json!(format!("error: {e}")),
                },
                "prunable_side_branches": self.service.side_tip_count(),
            },
            "mempool": {
                "size": entries.len(),
                "bytes": self.service.mempool_bytes(),
                "order": "fee tier descending, arrival ascending",
                "entries": entries,
            },
            "network": {
                "stats": net_stats,
                "node": node_stats,
                "peers": self.service.peers_info(),
            },
            "wallet": {
                "address_count": self.service.wallet_address_count(),
                "ring_size": self.service.wallet_ring_size(),
                "encrypted_at_rest": self.service.wallet_is_encrypted(),
                "plaintext_warning": if self.service.wallet_is_encrypted() {
                    Value::Null
                } else {
                    json!(WALLET_PLAINTEXT_WARNING)
                },
                "kdf": if self.service.wallet_is_encrypted() {
                    json!(kostacon_wallet::ENCRYPTED_WALLET_KDF)
                } else {
                    Value::Null
                },
            },
            "privacy": {
                "cover_traffic": {
                    "compiled": NodeService::cover_traffic_compiled(),
                    "default": "off",
                    "sent": self.service.cover_traffic_stats().0,
                    "skipped": self.service.cover_traffic_stats().1,
                },
                "dandelion": {
                    "enabled": net_stats.as_ref().map(|s| s.dandelion_enabled).unwrap_or(true),
                    "epoch": net_stats.as_ref().map(|s| s.dandelion_epoch).unwrap_or(0),
                    "epoch_rotations": net_stats.as_ref().map(|s| s.epoch_rotations).unwrap_or(0),
                    "epoch_secs": net_stats.as_ref().map(|s| s.epoch_secs).unwrap_or(0),
                    "epoch_blocks": net_stats.as_ref().map(|s| s.epoch_blocks).unwrap_or(0),
                    "per_hop_fluff_probability_percent": net_stats
                        .as_ref()
                        .map(|s| s.per_hop_fluff_probability_percent)
                        .unwrap_or(0),
                    "hop_fluffs": net_stats.as_ref().map(|s| s.hop_fluffs).unwrap_or(0),
                    "transport": net_stats.as_ref().map(|s| s.transport.clone()),
                },
            },
        })
    }

    fn metrics_text(&self) -> String {
        let mut out = String::new();
        let health = self.service.finality_halt();
        let height = self.service.height();
        let net = self.service.network_stats();
        let node = self.service.p2p_node_stats();
        let entries = self.service.mempool_entries();
        out.push_str("# HELP kostacon_build_info Build and protocol information.\n# TYPE kostacon_build_info gauge\n");
        out.push_str(&format!(
            "kostacon_build_info{{version=\"{}\",protocol=\"{}\",api_version=\"{}\",agent=\"{}\",engine=\"{}\"}} 1\n",
            env!("CARGO_PKG_VERSION"),
            kostacon_core::params::PROTOCOL_VERSION,
            RPC_API_VERSION,
            AGENT,
            self.service.engine_name(),
        ));
        out.push_str("# HELP kostacon_block_height Current active chain height.\n# TYPE kostacon_block_height gauge\n");
        out.push_str(&format!("kostacon_block_height {height}\n"));
        out.push_str("# HELP kostacon_blocks_total Blocks on the active chain including genesis.\n# TYPE kostacon_blocks_total gauge\n");
        out.push_str(&format!(
            "kostacon_blocks_total {}\n",
            height.saturating_add(1)
        ));
        out.push_str("# HELP kostacon_side_tips Number of known side-branch tips.\n# TYPE kostacon_side_tips gauge\n");
        out.push_str(&format!(
            "kostacon_side_tips {}\n",
            self.service.side_tip_count()
        ));
        out.push_str("# HELP kostacon_finality_halted 1 when the node halted after a too-deep reorg attempt.\n# TYPE kostacon_finality_halted gauge\n");
        out.push_str(&format!(
            "kostacon_finality_halted {}\n",
            if health.is_some() { 1 } else { 0 }
        ));
        out.push_str("# HELP kostacon_block_time_seconds Average inter-block timestamp interval over the last up to 20 active-chain intervals (0 when unknown; not a consensus input).\n# TYPE kostacon_block_time_seconds gauge\n");
        out.push_str(&format!(
            "kostacon_block_time_seconds {:.3}\n",
            self.service.average_block_time_secs()
        ));
        out.push_str("# HELP kostacon_last_block_time_seconds Timestamp interval between the active tip and its parent (0 when unknown).\n# TYPE kostacon_last_block_time_seconds gauge\n");
        out.push_str(&format!(
            "kostacon_last_block_time_seconds {:.3}\n",
            self.service.last_block_time_secs()
        ));
        out.push_str("# HELP kostacon_transactions_rejected_total Transaction submissions rejected by service validation or relay admission.\n# TYPE kostacon_transactions_rejected_total counter\n");
        out.push_str(&format!(
            "kostacon_transactions_rejected_total {}\n",
            self.service.tx_rejected_count()
        ));
        out.push_str("# HELP kostacon_uptime_seconds Node process uptime.\n# TYPE kostacon_uptime_seconds gauge\n");
        out.push_str(&format!(
            "kostacon_uptime_seconds {}\n",
            self.service.uptime_secs()
        ));
        out.push_str("# HELP kostacon_mempool_transactions Transactions waiting in the mempool.\n# TYPE kostacon_mempool_transactions gauge\n");
        out.push_str(&format!(
            "kostacon_mempool_transactions {}\n",
            entries.len()
        ));
        out.push_str("# HELP kostacon_mempool_bytes Approximate bytes used by mempool transactions.\n# TYPE kostacon_mempool_bytes gauge\n");
        out.push_str(&format!(
            "kostacon_mempool_bytes {}\n",
            self.service.mempool_bytes()
        ));
        out.push_str("# HELP kostacon_mempool_transactions_by_tier Mempool transactions per fee tier.\n# TYPE kostacon_mempool_transactions_by_tier gauge\n");
        let mut per_tier = [0usize; (MAX_FEE_TIER + 1) as usize];
        for e in &entries {
            if let Some(slot) = per_tier.get_mut(e.fee_tier as usize) {
                *slot += 1;
            }
        }
        for (tier, count) in per_tier.iter().enumerate() {
            out.push_str(&format!(
                "kostacon_mempool_transactions_by_tier{{tier=\"{tier}\"}} {count}\n"
            ));
        }
        out.push_str("# HELP kostacon_peers Connected P2P peers.\n# TYPE kostacon_peers gauge\n");
        out.push_str(&format!("kostacon_peers {}\n", self.service.peer_count()));
        let (
            outbound,
            inbound,
            rejected_limit,
            rejected_per_ip,
            inbound_rejected,
            discovered,
            stem_sent,
            fluff_sent,
        ) = match &net {
            Some(s) => (
                s.outbound_peers,
                s.inbound_peers,
                s.outbound_rejected_limit,
                s.outbound_rejected_per_ip,
                s.inbound_rejected_limit,
                s.discovered_peers,
                s.stem_sent,
                s.fluff_sent,
            ),
            None => (0, 0, 0, 0, 0, 0, 0, 0),
        };
        out.push_str("# HELP kostacon_peers_outbound Outbound P2P connections.\n# TYPE kostacon_peers_outbound gauge\n");
        out.push_str(&format!("kostacon_peers_outbound {outbound}\n"));
        out.push_str("# HELP kostacon_peers_inbound Inbound P2P connections.\n# TYPE kostacon_peers_inbound gauge\n");
        out.push_str(&format!("kostacon_peers_inbound {inbound}\n"));
        let counters: [(&str, u64, &str); 17] = [
            (
                "kostacon_p2p_outbound_rejected_limit_total",
                rejected_limit,
                "Outbound dials rejected because max_outbound was reached.",
            ),
            (
                "kostacon_p2p_outbound_rejected_per_ip_total",
                rejected_per_ip,
                "Outbound dials rejected by the per-IP diversity limit.",
            ),
            (
                "kostacon_p2p_inbound_rejected_limit_total",
                inbound_rejected,
                "Inbound connections rejected because max_inbound was reached.",
            ),
            (
                "kostacon_p2p_discovered_peers_total",
                discovered,
                "Peer candidates learned from gossiped Peers messages.",
            ),
            (
                "kostacon_p2p_stem_sent_total",
                stem_sent,
                "StemTx messages sent by Dandelion++.",
            ),
            (
                "kostacon_p2p_fluff_sent_total",
                fluff_sent,
                "FluffTx messages sent.",
            ),
            (
                "kostacon_p2p_headers_received_total",
                node.headers_received,
                "Headers batches received.",
            ),
            (
                "kostacon_p2p_headers_validated_total",
                node.headers_validated,
                "Individual headers validated before body requests.",
            ),
            (
                "kostacon_p2p_blocks_received_total",
                node.blocks_received,
                "Blocks received from peers.",
            ),
            (
                "kostacon_p2p_blocks_accepted_total",
                node.blocks_accepted,
                "Blocks accepted from peers.",
            ),
            (
                "kostacon_p2p_blocks_rejected_total",
                node.blocks_rejected,
                "Blocks rejected from peers.",
            ),
            (
                "kostacon_p2p_stem_received_total",
                node.stem_received,
                "StemTx messages received.",
            ),
            (
                "kostacon_p2p_stem_forwarded_total",
                node.stem_forwarded,
                "StemTx messages forwarded to another outbound peer.",
            ),
            (
                "kostacon_p2p_fluff_received_total",
                node.fluff_received,
                "FluffTx messages received.",
            ),
            (
                "kostacon_p2p_fluff_relayed_total",
                node.fluff_relayed,
                "FluffTx messages relayed once.",
            ),
            (
                "kostacon_p2p_peers_gossiped_total",
                node.peers_gossiped,
                "GetPeers requests answered.",
            ),
            (
                "kostacon_p2p_peer_addrs_learned_total",
                node.peer_addrs_learned,
                "Peer addresses added from Peers messages.",
            ),
        ];
        for (name, value, help) in counters {
            out.push_str(&format!(
                "# HELP {name} {help}\n# TYPE {name} counter\n{name} {value}\n"
            ));
        }
        out.push_str("# HELP kostacon_wallet_encrypted 1 when the local wallet file is encrypted at rest.\n# TYPE kostacon_wallet_encrypted gauge\n");
        out.push_str(&format!(
            "kostacon_wallet_encrypted {}\n",
            if self.service.wallet_is_encrypted() {
                1
            } else {
                0
            }
        ));
        out.push_str("# HELP kostacon_wallet_addresses Number of allocated local wallet addresses (main + subaddresses).\n# TYPE kostacon_wallet_addresses gauge\n");
        out.push_str(&format!(
            "kostacon_wallet_addresses {}\n",
            self.service.wallet_address_count()
        ));
        // ---- v0.3.0 metrics: Dandelion++ epochs, transport, cover traffic ----
        let (transport, epoch, rotations, epoch_secs, epoch_blocks, p_fluff, hop_fluffs, hs_fail) =
            match &net {
                Some(s) => (
                    s.transport.as_str(),
                    s.dandelion_epoch,
                    s.epoch_rotations,
                    s.epoch_secs,
                    s.epoch_blocks,
                    s.per_hop_fluff_probability_percent,
                    s.hop_fluffs,
                    s.handshake_failures,
                ),
                None => ("none", 0, 0, 0, 0, 0, 0, 0),
            };
        out.push_str("# HELP kostacon_p2p_transport Active P2P transport (tcp or tor).\n# TYPE kostacon_p2p_transport gauge\n");
        out.push_str(&format!(
            "kostacon_p2p_transport{{transport=\"{transport}\"}} 1\n"
        ));
        out.push_str("# HELP kostacon_dandelion_epoch Current Dandelion++ epoch number.\n# TYPE kostacon_dandelion_epoch gauge\n");
        out.push_str(&format!("kostacon_dandelion_epoch {epoch}\n"));
        out.push_str("# HELP kostacon_dandelion_epochs_total Dandelion++ epoch rotations performed.\n# TYPE kostacon_dandelion_epochs_total counter\n");
        out.push_str(&format!("kostacon_dandelion_epochs_total {rotations}\n"));
        out.push_str("# HELP kostacon_dandelion_epoch_seconds Configured time-based epoch length in seconds.\n# TYPE kostacon_dandelion_epoch_seconds gauge\n");
        out.push_str(&format!("kostacon_dandelion_epoch_seconds {epoch_secs}\n"));
        out.push_str("# HELP kostacon_dandelion_epoch_blocks Configured block-based epoch length.\n# TYPE kostacon_dandelion_epoch_blocks gauge\n");
        out.push_str(&format!("kostacon_dandelion_epoch_blocks {epoch_blocks}\n"));
        out.push_str("# HELP kostacon_dandelion_per_hop_fluff_probability Configured per-hop fluff probability (percent).\n# TYPE kostacon_dandelion_per_hop_fluff_probability gauge\n");
        out.push_str(&format!(
            "kostacon_dandelion_per_hop_fluff_probability {p_fluff}\n"
        ));
        out.push_str("# HELP kostacon_p2p_hop_fluffs_total Stem transactions fluffed at an intermediate hop.\n# TYPE kostacon_p2p_hop_fluffs_total counter\n");
        out.push_str(&format!("kostacon_p2p_hop_fluffs_total {hop_fluffs}\n"));
        out.push_str("# HELP kostacon_p2p_handshake_failures_total Peer handshakes rejected (protocol/chain mismatch, malformed).\n# TYPE kostacon_p2p_handshake_failures_total counter\n");
        out.push_str(&format!(
            "kostacon_p2p_handshake_failures_total {hs_fail}\n"
        ));
        let (cover_sent, cover_skipped) = self.service.cover_traffic_stats();
        out.push_str("# HELP kostacon_cover_traffic_compiled 1 when the binary was built with the cover_traffic feature.\n# TYPE kostacon_cover_traffic_compiled gauge\n");
        out.push_str(&format!(
            "kostacon_cover_traffic_compiled {}\n",
            if NodeService::cover_traffic_compiled() {
                1
            } else {
                0
            }
        ));
        out.push_str("# HELP kostacon_cover_traffic_sent_total Cover-traffic self-transfer transactions emitted.\n# TYPE kostacon_cover_traffic_sent_total counter\n");
        out.push_str(&format!("kostacon_cover_traffic_sent_total {cover_sent}\n"));
        out.push_str("# HELP kostacon_cover_traffic_skipped_total Cover-traffic ticks skipped (disabled, reserve, immature outputs, halted).\n# TYPE kostacon_cover_traffic_skipped_total counter\n");
        out.push_str(&format!(
            "kostacon_cover_traffic_skipped_total {cover_skipped}\n"
        ));
        let integrity_ok = matches!(self.service.storage_integrity_check(), Ok(s) if s == "ok");
        out.push_str("# HELP kostacon_storage_integrity_ok 1 when the storage integrity check passes.\n# TYPE kostacon_storage_integrity_ok gauge\n");
        out.push_str(&format!(
            "kostacon_storage_integrity_ok {}\n",
            if integrity_ok { 1 } else { 0 }
        ));
        out.push_str("# HELP kostacon_storage_schema_version Expected storage schema version.\n# TYPE kostacon_storage_schema_version gauge\n");
        let schema_num: u64 = kostacon_storage::SCHEMA_VERSION.parse().unwrap_or(0);
        out.push_str(&format!("kostacon_storage_schema_version {schema_num}\n"));
        // Deliberately no balance, amount, address or key metrics: Prometheus
        // scrapes must not become a privacy leak.
        out
    }

    fn handle_help(&self) -> Value {
        json!({
            "api_version": RPC_API_VERSION,
            "p2p_protocol_version": P2P_PROTOCOL_VERSION,
            "required": [
                "getblockcount", "getblock", "getrawtransaction", "sendrawtransaction",
                "getbalance", "getnewaddress", "scanoutputs"
            ],
            "helper": [
                "generateblocks", "createtransaction", "sendtransaction", "sendtoaddress",
                "getaddresses", "getwalletoutputs", "getwalletinfo", "getpeers", "getinfo",
                "getblockhash", "getblockheader", "getbestblockhash", "getmempoolinfo",
                "getrawmempool", "ping", "help"
            ],
            "diagnostics_and_wallet_v2": [
                "getdiagnostics", "getnetworkinfo", "gethealth", "getmetrics",
                "validateaddress", "encryptwallet", "setringsize"
            ],
            "v4_additions": [
                "createwatchwallet", "watchonlyaddaddress", "watchonlyoutputs",
                "watchonlybalance", "watchonlysend", "getpeerscores", "banpeer"
            ],
            "v3_additions": [
                "exportwallet", "importwallet", "getseed", "getsubaddresses",
                "gethistory", "restorewallet", "getfinalityhalt", "resetfinalityhalt"
            ],
            "v3_ux_additions": [
                "contacts_add", "contacts_list", "contacts_edit", "contacts_remove",
                "backup_export", "backup_import", "seed_export"
            ],
            "units": "amounts are atomic u64; 1 KST = 100000000 atomic",
            "privacy": "on-chain RPC responses never include plaintext amounts, addresses, or keys",
            "security": "getseed/seed_export require password confirmation (or SHOW_SEED for plaintext dev wallets); backup_export/backup_import/seed_export are admin + mTLS-gated like exportwallet/importwallet/getseed; protect POST / with KOSTACOND_RPC_TOKEN and TLS",
        })
    }
}

impl RpcBackend for NodeRpcBackend {
    fn call(&self, method: &str, params: Value) -> Result<Value, RpcError> {
        match method {
            "getblockcount" => Ok(json!(self.service.height())),
            "getbestblockhash" => Ok(json!(hex_encode(&self.service.tip_hash()))),
            "getblock" => self.handle_getblock(&params),
            "getblockhash" => {
                let selected = match &params {
                    Value::Array(a) => a.first().cloned(),
                    Value::Object(o) => o.get("height").cloned(),
                    other => Some(other.clone()),
                }
                .ok_or_else(|| RpcError::invalid_params("missing height"))?;
                let height = parse_u64_param(&selected, "height")?;
                let block = self
                    .service
                    .get_block_by_height(height)
                    .ok_or_else(|| not_found(format!("block at height {height} not found")))?;
                Ok(json!(hex_encode(&block.hash())))
            }
            "getblockheader" => {
                let selector = match &params {
                    Value::Array(a) => a
                        .first()
                        .cloned()
                        .ok_or_else(|| RpcError::invalid_params("missing block height or hash"))?,
                    Value::Object(o) => o
                        .get("height")
                        .or_else(|| o.get("hash"))
                        .cloned()
                        .ok_or_else(|| RpcError::invalid_params("missing height or hash"))?,
                    other => other.clone(),
                };
                let block = self.block_by_selector(&selector)?;
                Ok(rpc_format::header_json(&block.header))
            }
            "getrawtransaction" => self.handle_getrawtransaction(&params),
            "contacts_add" => self.handle_contacts_add(&params),
            "contacts_list" => self.handle_contacts_list(),
            "contacts_edit" => self.handle_contacts_edit(&params),
            "contacts_remove" => self.handle_contacts_remove(&params),
            "backup_export" => self.handle_backup_export(&params),
            "backup_import" => self.handle_backup_import(&params),
            "seed_export" => self.handle_seed_export(&params),
            "sendrawtransaction" => {
                let first = match &params {
                    Value::Array(a) => a
                        .first()
                        .cloned()
                        .ok_or_else(|| RpcError::invalid_params("missing transaction"))?,
                    Value::Object(_) | Value::String(_) => params.clone(),
                    Value::Null => return Err(RpcError::invalid_params("missing transaction")),
                    _ => params.clone(),
                };
                let tx = parse_tx_value(&first)?;
                let txid = self
                    .service
                    .submit_transaction(tx, true)
                    .map_err(map_core_error)?;
                Ok(json!(hex_encode(&txid)))
            }
            "getbalance" => NodeRpcBackend::balance_json(&self.service),
            "getwalletinfo" => {
                let mut obj = match NodeRpcBackend::balance_json(&self.service)? {
                    Value::Object(m) => m,
                    _ => Map::new(),
                };
                let encrypted = self.service.wallet_is_encrypted();
                obj.insert(
                    "address_count".into(),
                    json!(self.service.wallet_address_count()),
                );
                obj.insert("ring_size".into(), json!(self.service.wallet_ring_size()));
                obj.insert("encrypted_at_rest".into(), json!(encrypted));
                obj.insert(
                    "warning".into(),
                    if encrypted {
                        Value::Null
                    } else {
                        json!(WALLET_PLAINTEXT_WARNING)
                    },
                );
                obj.insert(
                    "kdf".into(),
                    if encrypted {
                        json!({
                            "kdf": kostacon_wallet::ENCRYPTED_WALLET_KDF,
                            "cipher": kostacon_wallet::ENCRYPTED_WALLET_CIPHER,
                            "argon2": {
                                "m_cost_kib": kostacon_wallet::ARGON2_M_COST_KIB,
                                "t_cost": kostacon_wallet::ARGON2_T_COST,
                                "p_cost": kostacon_wallet::ARGON2_P_COST,
                            },
                            "file_version": kostacon_wallet::WALLET_FILE_VERSION,
                        })
                    } else {
                        Value::Null
                    },
                );
                Ok(Value::Object(obj))
            }
            "encryptwallet" => {
                let password = match &params {
                    Value::Array(a) => a.first().and_then(|v| v.as_str()).map(|s| s.to_string()),
                    Value::Object(o) => o
                        .get("password")
                        .and_then(|v| v.as_str())
                        .map(|s| s.to_string()),
                    Value::String(s) => Some(s.clone()),
                    _ => None,
                }
                .ok_or_else(|| {
                    RpcError::invalid_params("encryptwallet requires a password string")
                })?;
                self.service
                    .encrypt_wallet_file(&password)
                    .map_err(map_core_error)?;
                Ok(json!({
                    "encrypted": true,
                    "cipher": kostacon_wallet::ENCRYPTED_WALLET_CIPHER,
                    "kdf": kostacon_wallet::ENCRYPTED_WALLET_KDF,
                    "argon2": {
                        "m_cost_kib": kostacon_wallet::ARGON2_M_COST_KIB,
                        "t_cost": kostacon_wallet::ARGON2_T_COST,
                        "p_cost": kostacon_wallet::ARGON2_P_COST,
                    },
                    "file_version": kostacon_wallet::WALLET_FILE_VERSION,
                    "note": "wallet file re-saved encrypted with Argon2id + AES-256-GCM; on restart set KOSTACOND_WALLET_PASSWORD in the environment",
                }))
            }
            "setringsize" => {
                let n = match &params {
                    Value::Array(a) => a
                        .first()
                        .ok_or_else(|| RpcError::invalid_params("missing ring size"))?,
                    Value::Object(o) => o
                        .get("ring_size")
                        .or_else(|| o.get("size"))
                        .ok_or_else(|| RpcError::invalid_params("missing 'ring_size'"))?,
                    other => other,
                };
                let n = parse_u64_param(n, "ring_size")?;
                let n = usize::try_from(n)
                    .map_err(|_| RpcError::invalid_params("ring_size out of range"))?;
                self.service
                    .wallet_set_ring_size(n)
                    .map_err(map_core_error)?;
                Ok(json!({
                    "ring_size": n,
                    "min_ring_size": MIN_RING_SIZE,
                    "max_ring_size": MAX_RING_SIZE,
                    "note": "applies to new wallet transactions in this process; not persisted in the wallet file",
                }))
            }
            "validateaddress" => {
                let addr_str = match &params {
                    Value::Array(a) => a.first().and_then(|v| v.as_str()),
                    Value::Object(o) => o.get("address").and_then(|v| v.as_str()),
                    Value::String(s) => Some(s.as_str()),
                    _ => None,
                }
                .ok_or_else(|| {
                    RpcError::invalid_params("validateaddress requires an address string")
                })?;
                match Address::decode(addr_str.trim()) {
                    Ok(addr) => Ok(json!({
                        "address": addr.encode(),
                        "isvalid": true,
                        "is_subaddress": addr.is_subaddress(),
                        "type": if addr.is_subaddress() { "subaddress" } else { "main" },
                    })),
                    Err(e) => Ok(json!({
                        "address": addr_str,
                        "isvalid": false,
                        "error": e.to_string(),
                    })),
                }
            }
            "getdiagnostics" => Ok(self.diagnostics_json()),
            "getnetworkinfo" => {
                let p2p = self.service.network_stats();
                let dd = kostacon_net::network::DandelionConfig::default();
                let cover = self.service.cover_traffic_stats();
                Ok(json!({
                    "p2p_protocol_version": P2P_PROTOCOL_VERSION,
                    "dandelion": {
                        "enabled": p2p.as_ref().map(|s| s.dandelion_enabled).unwrap_or(true),
                        "stem_hops": p2p.as_ref().map(|s| s.stem_hops).unwrap_or(dd.stem_hops),
                        "stem_sent": p2p.as_ref().map(|s| s.stem_sent).unwrap_or(0),
                        "fluff_sent": p2p.as_ref().map(|s| s.fluff_sent).unwrap_or(0),
                        "stem_received": self.service.p2p_node_stats().stem_received,
                        "stem_forwarded": self.service.p2p_node_stats().stem_forwarded,
                        "fluff_received": self.service.p2p_node_stats().fluff_received,
                        "fluff_relayed": self.service.p2p_node_stats().fluff_relayed,
                        "epoch": p2p.as_ref().map(|s| s.dandelion_epoch).unwrap_or(0),
                        "epoch_rotations": p2p.as_ref().map(|s| s.epoch_rotations).unwrap_or(0),
                        "epoch_secs": p2p.as_ref().map(|s| s.epoch_secs).unwrap_or(dd.epoch_secs),
                        "epoch_blocks": p2p.as_ref().map(|s| s.epoch_blocks).unwrap_or(dd.epoch_blocks),
                        "per_hop_fluff_probability_percent": p2p
                            .as_ref()
                            .map(|s| s.per_hop_fluff_probability_percent)
                            .unwrap_or(dd.per_hop_fluff_probability_percent),
                        "fluff_probability_percent": dd.fluff_probability_percent,
                        "hop_fluffs": p2p.as_ref().map(|s| s.hop_fluffs).unwrap_or(0),
                    },
                    "privacy": {
                        "tx_relay": "Dandelion++ with epochs (time or block rotation), per-hop p_fluff=0.1, stem then FluffTx diffusion",
                        "decoy_selection": "wallet-driven calibrated gamma age law (method of moments, >=256 outputs; fallback k=19.28 theta=1.0), ages 10..=max(10, height/10)+jitter(0..=32), uniform output per age bucket, real inputs excluded",
                        "cover_traffic": {
                            "compiled": NodeService::cover_traffic_compiled(),
                            "default": "off",
                            "sent": cover.0,
                            "skipped": cover.1,
                        },
                    },
                    "transport": p2p.as_ref().map(|s| s.transport.clone()).unwrap_or_else(|| "tcp".to_string()),
                    "eclipse_protection": {
                        "max_outbound": p2p.as_ref().map(|s| s.max_outbound),
                        "max_inbound": p2p.as_ref().map(|s| s.max_inbound),
                        "max_outbound_per_ip": p2p.as_ref().map(|s| s.max_outbound_per_ip),
                        "outbound_rejected_limit": p2p.as_ref().map(|s| s.outbound_rejected_limit).unwrap_or(0),
                        "outbound_rejected_per_ip": p2p.as_ref().map(|s| s.outbound_rejected_per_ip).unwrap_or(0),
                        "inbound_rejected_limit": p2p.as_ref().map(|s| s.inbound_rejected_limit).unwrap_or(0),
                        "discovered_peers": p2p.as_ref().map(|s| s.discovered_peers).unwrap_or(0),
                    },
                    "stats": p2p,
                    "node_stats": self.service.p2p_node_stats(),
                    "peers": self.service.peers_info(),
                }))
            }
            "gethealth" => Ok(self.health_body().1),
            "getready" => Ok(self.ready_body().1),
            "getmetrics" => {
                Ok(json!({"format": "prometheus_text", "content": self.metrics_text()}))
            }
            "getfinalityhalt" => {
                let reason = self.service.finality_halt();
                Ok(json!({
                    "halted": reason.is_some(),
                    "finality_halt": reason,
                    "record": self.service.finality_halt_record(),
                }))
            }
            "resetfinalityhalt" => self.handle_resetfinalityhalt(&params),
            "getseed" => self.handle_getseed(&params),
            "getsubaddresses" => self.handle_getsubaddresses(),
            "gethistory" => self.handle_gethistory(&params),
            "exportwallet" => self.handle_exportwallet(&params),
            "importwallet" => self.handle_importwallet(&params),
            "restorewallet" => self.handle_restorewallet(&params),
            "getnewaddress" => {
                let (index, addr) = self.service.wallet_new_address().map_err(map_core_error)?;
                eprintln!("[rpc] getnewaddress -> index={index} address={addr}");
                Ok(json!(addr.encode()))
            }
            "getaddresses" => {
                let addrs: Vec<Value> = self
                    .service
                    .wallet_addresses()
                    .into_iter()
                    .map(|(index, addr)| json!({"index": index, "address": addr.encode()}))
                    .collect();
                Ok(json!(addrs))
            }
            "getwalletoutputs" => {
                let outputs = self.service.wallet_owned_views().map_err(map_core_error)?;
                serde_json::to_value(outputs).map_err(|e| RpcError::server(e.to_string()))
            }
            "scanoutputs" => self.handle_scanoutputs(&params),
            "createwatchwallet" => self.handle_createwatchwallet(&params),
            "watchonlyaddaddress" => self.handle_watchonlyaddaddress(&params),
            "watchonlyoutputs" => self.handle_watchonlyoutputs(),
            "watchonlybalance" => {
                let bal = self.service.watch_only_balance().map_err(map_core_error)?;
                Ok(json!({
                    "total": bal.total,
                    "available": bal.available,
                    "immature": bal.immature,
                    "spent": 0,
                    "can_spend": false,
                }))
            }
            "watchonlysend" => {
                // Always fails: watch-only wallets have no spend key.
                let to = params
                    .get("to")
                    .or_else(|| params.get("address"))
                    .and_then(|v| v.as_str())
                    .unwrap_or("");
                let amount = params.get("amount").and_then(|v| v.as_u64()).unwrap_or(0);
                let address = kostacon_crypto::Address::decode(to.trim())
                    .map_err(|e| RpcError::invalid_params(format!("invalid address: {e}")))?;
                self.service
                    .watch_only_try_spend(&address, amount)
                    .map_err(map_core_error)?;
                Ok(Value::Null)
            }
            "getpeerscores" => {
                let records = self.service.peer_score_snapshot();
                serde_json::to_value(records).map_err(|e| RpcError::server(e.to_string()))
            }
            "banpeer" => self.handle_banpeer(&params),
            "createtransaction" | "createrawtransaction" => {
                let tx = self.build_wallet_tx(&params)?;
                Ok(rpc_format::transaction_json(&tx))
            }
            "sendtransaction" | "sendtoaddress" => {
                let tx = self.build_wallet_tx(&params)?;
                let txid = self
                    .service
                    .submit_transaction(tx, true)
                    .map_err(map_core_error)?;
                Ok(json!(hex_encode(&txid)))
            }
            "generateblocks" | "generatetoaddress" => self.handle_generateblocks(&params),
            "getpeers" => {
                let peers = self.service.peers_info();
                let count = peers.len();
                let value =
                    serde_json::to_value(peers).map_err(|e| RpcError::server(e.to_string()))?;
                Ok(json!({"count": count, "peers": value}))
            }
            "getmempoolinfo" | "getrawmempool" => {
                let entries = self.service.mempool_entries();
                let txids: Vec<String> = entries.iter().map(|e| hex_encode(&e.txid)).collect();
                Ok(json!({
                    "size": entries.len(),
                    "bytes": self.service.mempool_bytes(),
                    "order": "fee tier descending, arrival ascending",
                    "entries": entries,
                    "txids": txids,
                }))
            }
            "getinfo" | "getblockchaininfo" => self.handle_getinfo(),
            "ping" => Ok(json!("pong")),
            "help" => Ok(self.handle_help()),
            other => Err(RpcError::method_not_found(other)),
        }
    }

    fn health(&self) -> (bool, Value) {
        self.health_body()
    }

    fn ready(&self) -> (bool, Value) {
        self.ready_body()
    }

    fn metrics(&self) -> String {
        self.metrics_text()
    }
}
