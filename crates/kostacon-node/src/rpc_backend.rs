//! JSON-RPC backend exposing the node service.
//!
//! Required methods: `getblockcount`, `getblock`, `getrawtransaction`,
//! `sendrawtransaction`, `getbalance`, `getnewaddress`, `scanoutputs`.
//! Helper methods for demos/tests: `generateblocks`, `createtransaction`,
//! `sendtransaction`/`sendtoaddress`, `getaddresses`, `getwalletoutputs`,
//! `getpeers`, `getinfo`, `getblockhash`, `getblockheader`, `getbestblockhash`,
//! `getmempoolinfo`, `getrawmempool`, `getwalletinfo`, `ping`, `help`.
//!
//! All chain-facing responses go through [`crate::rpc_format`] which only
//! serializes public chain data. Plaintext amounts/addresses/blindings leave
//! the wallet only through `scanoutputs` (caller must present a view key) or
//! the explicit local-wallet helpers.

use crate::rpc_format;
use crate::service::{NodeService, ScanOutput, AGENT};
use kostacon_core::consensus::Sha256Pow;
use kostacon_core::error::CoreError;
use kostacon_core::params::{
    block_subsidy, COINBASE_MATURITY, INITIAL_SUBSIDY, MIN_FEE, RING_SIZE,
};
use kostacon_core::types::{Block, OutPoint, Transaction, TxInput, TxOutput};
use kostacon_crypto::coinbase::CoinbaseProof;
use kostacon_crypto::hash::{hex_decode, hex_decode_32, hex_encode};
use kostacon_crypto::range::BitProof;
use kostacon_crypto::{Address, Commitment, RangeProof, RingSignature};
use kostacon_rpc::{RpcBackend, RpcError};
use kostacon_wallet::WALLET_PLAINTEXT_WARNING;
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
        CoreError::InvalidBlock(_) | CoreError::Consensus(_) => RpcError::new(-32013, err.to_string()),
        CoreError::NotFound(_) => RpcError::new(-32001, err.to_string()),
        CoreError::Wallet(_) => RpcError::new(-32012, err.to_string()),
        CoreError::Storage(_) | CoreError::Network(_) => RpcError::server(err.to_string()),
    }
}

fn not_found(msg: impl Into<String>) -> RpcError {
    RpcError::new(-32001, msg.into())
}

fn kst_string(atomic: u64) -> String {
    format!(
        "{}.{:08}",
        atomic / ATOMIC_PER_KST,
        atomic % ATOMIC_PER_KST
    )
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
    hex_decode_32(hex_part).map_err(|e| RpcError::invalid_params(format!("invalid 32-byte hash: {e}")))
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

fn obj_field<'a>(
    obj: &'a Map<String, Value>,
    key: &str,
    ctx: &str,
) -> Result<&'a Value, RpcError> {
    obj.get(key)
        .ok_or_else(|| RpcError::invalid_params(format!("{ctx}: missing field '{key}'")))
}

fn hex32_list(v: &Value, name: &str) -> Result<Vec<[u8; 32]>, RpcError> {
    let arr = v
        .as_array()
        .ok_or_else(|| RpcError::invalid_params(format!("{name} must be an array of hex strings")))?;
    arr.iter()
        .enumerate()
        .map(|(i, item)| hex_array::<32>(item, &format!("{name}[{i}]")))
        .collect()
}

fn parse_ring_signature(v: &Value, name: &str) -> Result<RingSignature, RpcError> {
    let obj = v
        .as_object()
        .ok_or_else(|| RpcError::invalid_params(format!("{name} must be an object")))?;
    Ok(RingSignature {
        c0: hex_array::<32>(obj_field(obj, "c0", name)?, &format!("{name}.c0"))?,
        s: hex32_list(obj_field(obj, "s", name)?, &format!("{name}.s"))?,
        t: hex32_list(obj_field(obj, "t", name)?, &format!("{name}.t"))?,
    })
}

fn parse_range_proof(v: &Value, name: &str) -> Result<RangeProof, RpcError> {
    let obj = v
        .as_object()
        .ok_or_else(|| RpcError::invalid_params(format!("{name} must be an object")))?;
    let commitments_v = obj
        .get("bit_commitments")
        .or_else(|| obj.get("commitments"))
        .ok_or_else(|| RpcError::invalid_params(format!("{name}: missing 'bit_commitments'")))?;
    let commitments = hex32_list(commitments_v, &format!("{name}.bit_commitments"))?
        .into_iter()
        .map(Commitment::from_bytes)
        .collect();
    let bits_v = obj_field(obj, "bits", name)?
        .as_array()
        .ok_or_else(|| RpcError::invalid_params(format!("{name}.bits must be an array")))?;
    let mut bits = Vec::with_capacity(bits_v.len());
    for (i, bit) in bits_v.iter().enumerate() {
        let ctx = format!("{name}.bits[{i}]");
        let bo = bit
            .as_object()
            .ok_or_else(|| RpcError::invalid_params(format!("{ctx} must be an object")))?;
        bits.push(BitProof {
            c0: hex_array::<32>(obj_field(bo, "c0", &ctx)?, &format!("{ctx}.c0"))?,
            s0: hex_array::<32>(obj_field(bo, "s0", &ctx)?, &format!("{ctx}.s0"))?,
            s1: hex_array::<32>(obj_field(bo, "s1", &ctx)?, &format!("{ctx}.s1"))?,
            a0: hex_array::<32>(obj_field(bo, "a0", &ctx)?, &format!("{ctx}.a0"))?,
            a1: hex_array::<32>(obj_field(bo, "a1", &ctx)?, &format!("{ctx}.a1"))?,
        });
    }
    Ok(RangeProof {
        commitments,
        bits,
    })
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
        Some(v) => Some(
            v.as_u64()
                .ok_or_else(|| RpcError::invalid_params("transaction.coinbase_height must be an integer or null"))?,
        ),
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
                index: obj_field(ro, "index", &rctx)?
                    .as_u64()
                    .ok_or_else(|| RpcError::invalid_params(format!("{rctx}.index must be an integer")))? as u32,
            });
        }
        inputs.push(TxInput {
            ring,
            key_image: hex_array::<32>(obj_field(io, "key_image", &ictx)?, &format!("{ictx}.key_image"))?,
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
            stealth_pub: hex_array::<32>(obj_field(oo, "stealth_pub", &octx)?, &format!("{octx}.stealth_pub"))?,
            commitment: Commitment::from_bytes(hex_array::<32>(
                obj_field(oo, "commitment", &octx)?,
                &format!("{octx}.commitment"),
            )?),
            enc_amount: hex_array::<8>(obj_field(oo, "enc_amount", &octx)?, &format!("{octx}.enc_amount"))?,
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
            let po = v
                .as_object()
                .ok_or_else(|| RpcError::invalid_params("transaction.coinbase_proof must be an object or null"))?;
            Some(CoinbaseProof {
                r: hex_array::<32>(obj_field(po, "r", "transaction.coinbase_proof")?, "transaction.coinbase_proof.r")?,
                s: hex_array::<32>(obj_field(po, "s", "transaction.coinbase_proof")?, "transaction.coinbase_proof.s")?,
            })
        }
    };
    Ok(Transaction {
        version: version_u64 as u8,
        coinbase_height,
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
                let value: Value = serde_json::from_str(trimmed)
                    .map_err(|e| RpcError::invalid_params(format!("invalid transaction JSON: {e}")))?;
                match value {
                    Value::Object(obj) => parse_tx_object(&obj),
                    _ => Err(RpcError::invalid_params("transaction JSON must be an object")),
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
                    _ => Err(RpcError::invalid_params("hex payload must decode to a transaction object")),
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
            0 => rpc_format::raw_hex(&block).map(Value::String).map_err(RpcError::server),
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
            return rpc_format::raw_hex(&tx).map(Value::String).map_err(RpcError::server);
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
                    json!(self.service.height().saturating_sub(height).saturating_add(1)),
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
            _ => return Err(RpcError::invalid_params("expected count or [count, address?]")),
        };
        let count = parse_u64_param(&count_value, "count")?;
        if count > MAX_GENERATE_BLOCKS {
            return Err(RpcError::invalid_params(format!(
                "count {count} exceeds maximum {MAX_GENERATE_BLOCKS} per call"
            )));
        }
        let address = match address_value {
            None | Some(Value::Null) => self.service.wallet_default_address().map_err(map_core_error)?,
            Some(Value::String(s)) => parse_address(&s)?,
            Some(_) => {
                return Err(RpcError::invalid_params(
                    "address must be a kst1... string",
                ))
            }
        };
        let hashes = self
            .service
            .mine_blocks(&address, count)
            .map_err(map_core_error)?;
        Ok(json!(hashes.iter().map(|h| hex_encode(h)).collect::<Vec<_>>()))
    }

    fn handle_getinfo(&self) -> Result<Value, RpcError> {
        let height = self.service.height();
        let tip_block = self.service.get_block_by_height(height);
        let tip_bits = tip_block.as_ref().map(|b| b.header.difficulty_bits).unwrap_or(0);
        let balances = NodeRpcBackend::balance_json(&self.service)?;
        Ok(json!({
            "version": env!("CARGO_PKG_VERSION"),
            "agent": AGENT,
            "chain_id": hex_encode(&self.service.chain_id),
            "height": height,
            "blocks": height.saturating_add(1),
            "best_block_hash": hex_encode(&self.service.tip_hash()),
            "tip_difficulty_bits": tip_bits,
            "next_difficulty_bits": self.service.next_difficulty_bits(),
            "engine": self.service.engine_name(),
            "mempool_size": self.service.mempool_len(),
            "peer_count": self.service.peer_count(),
            "wallet_address_count": self.service.wallet_address_count(),
            "balance": balances,
            "wallet_warning": WALLET_PLAINTEXT_WARNING,
            "privacy": {
                "ring_size": RING_SIZE,
                "transparent_transactions": false,
                "hidden": ["sender", "recipient", "amount"],
                "fee": "hidden in Pedersen commitment; burned to keep coinbase subsidy public",
                "range_proof": "64-bit bit-decomposition OR-proof (RangeProofScheme swappable for Bulletproofs)",
            },
            "consensus": {
                "pow": Sha256Pow::NAME,
                "coinbase_maturity": COINBASE_MATURITY,
                "initial_subsidy": INITIAL_SUBSIDY,
                "subsidy_at_height": block_subsidy(height.saturating_add(1)),
                "min_fee": MIN_FEE,
            },
        }))
    }

    fn handle_help(&self) -> Value {
        json!({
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
            "units": "amounts are atomic u64; 1 KST = 100000000 atomic",
            "privacy": "on-chain RPC responses never include plaintext amounts, addresses, or keys",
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
                obj.insert(
                    "address_count".into(),
                    json!(self.service.wallet_address_count()),
                );
                obj.insert("warning".into(), json!(WALLET_PLAINTEXT_WARNING));
                Ok(Value::Object(obj))
            }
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
                let value = serde_json::to_value(peers).map_err(|e| RpcError::server(e.to_string()))?;
                Ok(json!({"count": count, "peers": value}))
            }
            "getmempoolinfo" => {
                let txids = self.service.mempool_txids();
                Ok(json!({
                    "size": txids.len(),
                    "txids": txids.iter().map(|t| hex_encode(t)).collect::<Vec<_>>(),
                }))
            }
            "getrawmempool" => {
                let txids = self.service.mempool_txids();
                Ok(json!(txids.iter().map(|t| hex_encode(t)).collect::<Vec<_>>()))
            }
            "getinfo" | "getblockchaininfo" => self.handle_getinfo(),
            "ping" => Ok(json!("pong")),
            "help" => Ok(self.handle_help()),
            other => Err(RpcError::method_not_found(other)),
        }
    }
}
