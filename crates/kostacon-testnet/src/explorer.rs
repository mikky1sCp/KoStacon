//! Read-only public explorer service for the KoStacon testnet.
//!
//! ## Privacy boundary
//! The explorer calls only chain-public RPCs (`getblockcount`,
//! `getbestblockhash`, `getblock`, `getrawtransaction`, `getpeers`,
//! `getmempoolinfo`, `gethealth`). It deliberately does **not** call
//! `getinfo`/`getblockchaininfo` because those owner RPCs include wallet
//! balance, and it never calls `scanoutputs` or any watch-only/wallet method.
//! All responses are rebuilt from an allowlist of public fields, so a node
//! change that accidentally adds an owner field cannot leak through this
//! service. Address balances are not public in a RingCT-style chain and are
//! intentionally unsupported.

use crate::http::{HttpRequest, HttpResponse};
use serde_json::{json, Value};

/// Chain-public RPC operations available to the explorer.
pub trait ExplorerBackend: Send + Sync {
    fn block_count(&self) -> Result<u64, String>;
    fn best_block_hash(&self) -> Result<String, String>;
    fn mempool_info(&self) -> Result<Value, String>;
    fn peers(&self) -> Result<Value, String>;
    fn block(&self, selector: &str) -> Result<Value, String>;
    fn transaction(&self, txid: &str) -> Result<Value, String>;
    fn node_healthy(&self) -> bool;
}

/// JSON-RPC explorer backend. `url` is a chain-public node RPC endpoint.
#[derive(Clone, Debug)]
pub struct NodeRpcExplorer {
    url: String,
    token: Option<String>,
}

impl NodeRpcExplorer {
    pub fn new(url: impl Into<String>, token: Option<String>) -> Self {
        Self {
            url: url.into(),
            token,
        }
    }

    fn call(&self, method: &str, params: Value) -> Result<Value, String> {
        kostacon_rpc::call_http_with_token(&self.url, method, params, self.token.as_deref())
    }
}

impl ExplorerBackend for NodeRpcExplorer {
    fn block_count(&self) -> Result<u64, String> {
        self.call("getblockcount", json!([]))?
            .as_u64()
            .ok_or_else(|| "node returned a non-integer block count".to_string())
    }

    fn best_block_hash(&self) -> Result<String, String> {
        let hash = self.call("getbestblockhash", json!([]))?;
        let hash = hash
            .as_str()
            .ok_or_else(|| "node returned a non-string tip hash".to_string())?;
        if !is_hex32(hash) {
            return Err("node returned a malformed tip hash".to_string());
        }
        Ok(hash.to_string())
    }

    fn mempool_info(&self) -> Result<Value, String> {
        self.call("getmempoolinfo", json!([]))
    }

    fn peers(&self) -> Result<Value, String> {
        self.call("getpeers", json!([]))
    }

    fn block(&self, selector: &str) -> Result<Value, String> {
        // verbosity=2 returns full public transactions (allowlisted again by
        // the explorer before they reach a client).
        let params = if selector.bytes().all(|b| b.is_ascii_digit()) {
            json!([
                selector
                    .parse::<u64>()
                    .map_err(|_| "invalid block height")?,
                2
            ])
        } else {
            json!([selector, 2])
        };
        self.call("getblock", params)
    }

    fn transaction(&self, txid: &str) -> Result<Value, String> {
        self.call("getrawtransaction", json!([txid, true]))
    }

    fn node_healthy(&self) -> bool {
        self.call("gethealth", json!([])).is_ok()
    }
}

/// Explorer display configuration.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExplorerConfig {
    pub title: String,
}

impl Default for ExplorerConfig {
    fn default() -> Self {
        Self {
            title: "KoStacon testnet explorer".to_string(),
        }
    }
}

/// Explorer service and HTTP handler.
pub struct Explorer<B: ExplorerBackend> {
    backend: B,
    config: ExplorerConfig,
}

impl<B: ExplorerBackend> Explorer<B> {
    pub fn new(backend: B, config: ExplorerConfig) -> Self {
        Self { backend, config }
    }

    pub fn handle_http(&self, request: &HttpRequest) -> HttpResponse {
        if request.method != "GET" {
            return HttpResponse::error(405, "explorer is read-only").with_header("Allow", "GET");
        }
        let segments = request.segments();
        match segments.as_slice() {
            [] => HttpResponse::html(self.page()),
            ["health"] => HttpResponse::json(
                200,
                &json!({"status": "ok", "service": "kostacon-explorer", "network": "testnet"}),
            ),
            ["api", "status"] => self.status(),
            ["api", "block", selector] => {
                if !is_block_selector(selector) {
                    return HttpResponse::error(
                        400,
                        "block selector must be a height or 64-hex hash",
                    );
                }
                match self.backend.block(selector) {
                    Ok(block) => match public_block(&block) {
                        Ok(block) => HttpResponse::json(200, &block),
                        Err(error) => HttpResponse::error(502, &error),
                    },
                    Err(error) => rpc_error_response(&error),
                }
            }
            ["api", "tx", txid] => {
                if !is_hex32(txid) {
                    return HttpResponse::error(400, "txid must be 64 hexadecimal characters");
                }
                match self.backend.transaction(txid) {
                    Ok(tx) => match public_transaction(&tx) {
                        Ok(tx) => HttpResponse::json(200, &tx),
                        Err(error) => HttpResponse::error(502, &error),
                    },
                    Err(error) => rpc_error_response(&error),
                }
            }
            ["api", "address", _] => HttpResponse::json(
                422,
                &json!({
                    "error": "address balances are not public",
                    "detail": "KoStacon hides recipient addresses and amounts on-chain. Use your own wallet with your view key; never send a view key to a public explorer.",
                }),
            ),
            ["api", "address"] => HttpResponse::error(400, "missing address"),
            _ => HttpResponse::error(404, "not found"),
        }
    }

    fn status(&self) -> HttpResponse {
        let height = match self.backend.block_count() {
            Ok(height) => height,
            Err(error) => return rpc_error_response(&error),
        };
        let best_block_hash = match self.backend.best_block_hash() {
            Ok(hash) => hash,
            Err(error) => return rpc_error_response(&error),
        };
        let peers = self.backend.peers().unwrap_or(Value::Null);
        let mempool = self.backend.mempool_info().unwrap_or(Value::Null);
        // Rebuild from allowlisted scalar fields only. Never proxy a node
        // object wholesale: it may later grow owner-only fields.
        let peer_count = peers.get("count").and_then(Value::as_u64).unwrap_or(0);
        let mempool_size = mempool.get("size").and_then(Value::as_u64).unwrap_or(0);
        let mempool_bytes = mempool.get("bytes").and_then(Value::as_u64).unwrap_or(0);
        HttpResponse::json(
            200,
            &json!({
                "service": "kostacon-explorer",
                "network": "testnet",
                "title": self.config.title,
                "height": height,
                "block_count": height.saturating_add(1),
                "best_block_hash": best_block_hash,
                "peer_count": peer_count,
                "mempool": {"size": mempool_size, "bytes": mempool_bytes},
                "node_healthy": self.backend.node_healthy(),
                "balance": null,
                "balance_note": "wallet and address balances are intentionally not exposed by this explorer",
            }),
        )
    }

    fn page(&self) -> String {
        concat!(
            concat!(
                "<!doctype html><html lang='en'><head><meta charset='utf-8'>",
                "<meta name='viewport' content='width=device-width,initial-scale=1'>",
                "<title>__TITLE__</title>",
                "<style>body{font:16px system-ui;max-width:68rem;margin:2.5rem auto;padding:0 1rem;background:#0d1117;color:#e6edf3}a{color:#58a6ff}code,pre,input,button{background:#161b22;color:#e6edf3}pre{background:#161b22;padding:1rem;border-radius:.4rem;overflow:auto}input{padding:.55rem;border:1px solid #30363d;border-radius:.35rem;width:22rem;max-width:100%}button{padding:.55rem 1rem;border:1px solid #30363d;border-radius:.35rem;cursor:pointer}table{border-collapse:collapse}td,th{padding:.35rem .7rem;border-bottom:1px solid #30363d;text-align:left}.warn{border-left:4px solid #d29922;padding:.6rem 1rem;background:#161b22}</style>",
                "</head><body><h1>__TITLE__</h1>",
                "<p class='warn'><strong>Testnet only.</strong> Public chain data only. Amounts, recipient addresses and wallet balances are not exposed. No view keys are accepted here.</p>",
                "<div id='status'>Loading status...</div>",
                "<h2>Block</h2><form id='block-form'><input id='block-id' placeholder='height or 64-hex block hash' autocomplete='off' spellcheck='false'><button type='submit'>Open block</button></form>",
                "<h2>Transaction</h2><form id='tx-form'><input id='tx-id' placeholder='64-hex txid' autocomplete='off' spellcheck='false'><button type='submit'>Open transaction</button></form>",
                "<h2>Result</h2><pre id='result' aria-live='polite'>Nothing selected.</pre>",
                "<p>JSON API: <code>/api/status</code>, <code>/api/block/&lt;height-or-hash&gt;</code>, <code>/api/tx/&lt;txid&gt;</code>. Commitments and key images shown here are already public on-chain data.</p>",
                "<script>",
                "const $=id=>document.getElementById(id);",
                "const show=async url=>{const o=$('result');o.textContent='Loading...';try{const r=await fetch(url);const j=await r.json();o.textContent=JSON.stringify(j,null,2);}catch(e){o.textContent='Request failed: '+e;}};",
                "const renderStatus=s=>{const d=$('status');d.textContent='';const t=document.createElement('table');for(const [k,v] of [['height',s.height],['best block',s.best_block_hash],['peers',s.peer_count],['mempool tx',s.mempool&&s.mempool.size],['mempool bytes',s.mempool&&s.mempool.bytes],['node healthy',s.node_healthy]]){const tr=document.createElement('tr');const a=document.createElement('th');a.textContent=k;const b=document.createElement('td');b.textContent=String(v);tr.append(a,b);t.append(tr);}d.append(t);};",
                "fetch('/api/status').then(r=>r.json()).then(renderStatus).catch(e=>{$('status').textContent='Status unavailable.';});",
                "$('block-form').addEventListener('submit',e=>{e.preventDefault();const id=$('block-id').value.trim();if(id)show('/api/block/'+encodeURIComponent(id));});",
                "$('tx-form').addEventListener('submit',e=>{e.preventDefault();const id=$('tx-id').value.trim();if(id)show('/api/tx/'+encodeURIComponent(id));});",
                "</script></body></html>"
            )
        )
        .replace("__TITLE__", &html_escape(&self.config.title))
    }
}

/// Defense-in-depth allowlist for public block JSON. Unknown fields are
/// discarded rather than forwarded.
pub fn public_block(raw: &Value) -> Result<Value, String> {
    let obj = raw.as_object().ok_or("node returned a non-object block")?;
    let tx_source = match obj.get("transactions").and_then(Value::as_array) {
        Some(transactions) => transactions,
        None => return Err("node block is missing the transactions array".into()),
    };
    let mut transactions = Vec::new();
    let mut txids = Vec::new();
    for tx in tx_source {
        match tx {
            Value::String(txid) => {
                if !is_hex32(txid) {
                    return Err("node returned a malformed txid in a block".into());
                }
                txids.push(Value::String(txid.clone()));
            }
            Value::Object(_) => {
                let public = public_transaction(tx)?;
                if let Some(txid) = public.get("txid").and_then(Value::as_str) {
                    txids.push(Value::String(txid.to_string()));
                }
                transactions.push(public);
            }
            _ => return Err("node returned an invalid transaction entry".into()),
        }
    }
    let mut out = serde_json::Map::new();
    for field in [
        "hash",
        "version",
        "height",
        "prev_hash",
        "merkle_root",
        "timestamp",
        "difficulty_bits",
        "nonce",
        "pouw_root",
        "tx_count",
    ] {
        out.insert(
            field.to_string(),
            obj.get(field).cloned().unwrap_or(Value::Null),
        );
    }
    out.insert("txids".into(), Value::Array(txids));
    out.insert("transactions".into(), Value::Array(transactions));
    Ok(Value::Object(out))
}

/// Defense-in-depth allowlist for a public transaction. It never forwards
/// signatures, encrypted amount bytes, wallet outputs, balances or addresses.
pub fn public_transaction(raw: &Value) -> Result<Value, String> {
    let obj = raw
        .as_object()
        .ok_or("node returned a non-object transaction")?;
    let mut out = serde_json::Map::new();
    for field in [
        "txid",
        "version",
        "coinbase",
        "coinbase_height",
        "fee_tier",
        "fee_commitment",
        "block_height",
        "block_hash",
        "confirmations",
        "in_mempool",
    ] {
        out.insert(
            field.to_string(),
            obj.get(field).cloned().unwrap_or(Value::Null),
        );
    }
    let inputs = obj
        .get("inputs")
        .and_then(Value::as_array)
        .ok_or("node transaction is missing inputs")?;
    let outputs = obj
        .get("outputs")
        .and_then(Value::as_array)
        .ok_or("node transaction is missing outputs")?;
    out.insert("input_count".into(), json!(inputs.len()));
    out.insert("output_count".into(), json!(outputs.len()));
    let mut public_inputs = Vec::with_capacity(inputs.len());
    for input in inputs {
        let input = input
            .as_object()
            .ok_or("node transaction input is not an object")?;
        let ring = input
            .get("ring")
            .and_then(Value::as_array)
            .map(|members| {
                members
                    .iter()
                    .filter_map(|member| {
                        Some(json!({
                            "txid": member.get("txid")?.as_str()?,
                            "index": member.get("index")?.as_u64()?,
                        }))
                    })
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        public_inputs.push(json!({
            "key_image": input.get("key_image").cloned().unwrap_or(Value::Null),
            "commitment": input.get("commitment").cloned().unwrap_or(Value::Null),
            "ring": ring,
            "ring_size": ring.len(),
            "signature_present": input.get("signature").is_some(),
        }));
    }
    let mut public_outputs = Vec::with_capacity(outputs.len());
    for output in outputs {
        let output = output
            .as_object()
            .ok_or("node transaction output is not an object")?;
        public_outputs.push(json!({
            "commitment": output.get("commitment").cloned().unwrap_or(Value::Null),
            "range_proof_present": output.get("range_proof").is_some(),
        }));
    }
    out.insert("inputs".into(), Value::Array(public_inputs));
    out.insert("outputs".into(), Value::Array(public_outputs));
    out.insert("amounts_revealed".into(), Value::Bool(false));
    Ok(Value::Object(out))
}

fn is_hex32(value: &str) -> bool {
    value.len() == 64 && value.bytes().all(|b| b.is_ascii_hexdigit())
}

fn is_block_selector(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 64
        && (value.bytes().all(|b| b.is_ascii_digit()) || is_hex32(value))
}

fn rpc_error_response(message: &str) -> HttpResponse {
    if message.to_ascii_lowercase().contains("not found") {
        HttpResponse::error(404, "not found on this node")
    } else {
        HttpResponse::error(502, "node RPC request failed")
    }
}

fn html_escape(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;
    use std::sync::{Arc, Mutex};

    #[derive(Clone)]
    struct MockBackend {
        calls: Arc<Mutex<Vec<String>>>,
        fail_block: bool,
    }

    impl MockBackend {
        fn new() -> Self {
            Self {
                calls: Arc::new(Mutex::new(Vec::new())),
                fail_block: false,
            }
        }
    }

    impl ExplorerBackend for MockBackend {
        fn block_count(&self) -> Result<u64, String> {
            self.calls.lock().unwrap().push("getblockcount".into());
            Ok(42)
        }
        fn best_block_hash(&self) -> Result<String, String> {
            self.calls.lock().unwrap().push("getbestblockhash".into());
            Ok("ab".repeat(32))
        }
        fn mempool_info(&self) -> Result<Value, String> {
            self.calls.lock().unwrap().push("getmempoolinfo".into());
            Ok(json!({"size": 2, "bytes": 1234, "entries": [{"txid": "secret"}], "balance": 999}))
        }
        fn peers(&self) -> Result<Value, String> {
            self.calls.lock().unwrap().push("getpeers".into());
            Ok(json!({"count": 3, "peers": [{"addr": "x"}], "wallet": {"balance": 99}}))
        }
        fn block(&self, selector: &str) -> Result<Value, String> {
            self.calls
                .lock()
                .unwrap()
                .push(format!("getblock:{selector}"));
            if self.fail_block {
                return Err("RPC error -32000: block not found".into());
            }
            Ok(json!({
                "hash": "cd".repeat(32),
                "height": 42,
                "tx_count": 1,
                "balance": 123456,
                "wallet_address": "kst1secret",
                "transactions": [{
                    "txid": "ef".repeat(32),
                    "coinbase": true,
                    "amount": 50_000_000_000u64,
                    "address": "kst1recipient",
                    "view_key": "secret",
                    "inputs": [],
                    "outputs": [{"commitment": "00", "enc_amount": "secret", "range_proof": {"a": "x"}}]
                }]
            }))
        }
        fn transaction(&self, txid: &str) -> Result<Value, String> {
            self.calls
                .lock()
                .unwrap()
                .push(format!("getrawtransaction:{txid}"));
            Ok(json!({
                "txid": txid,
                "version": 3,
                "fee_tier": 0,
                "amount": 1,
                "balance": 2,
                "view_key": "never",
                "inputs": [{"key_image": "aa", "commitment": "bb", "ring": [{"txid": "cc", "index": 0}], "signature": {"c1": "large"}}],
                "outputs": [{"commitment": "dd", "enc_amount": "encrypted", "range_proof": {"a": "x"}, "stealth_pub": "ee"}]
            }))
        }
        fn node_healthy(&self) -> bool {
            self.calls.lock().unwrap().push("gethealth".into());
            true
        }
    }

    fn get(path: &str) -> HttpRequest {
        HttpRequest {
            method: "GET".into(),
            path: path.into(),
            query: None,
            headers: BTreeMap::new(),
            body: Vec::new(),
        }
    }

    #[test]
    fn status_is_allowlisted_and_calls_only_public_methods() {
        let backend = MockBackend::new();
        let calls = Arc::clone(&backend.calls);
        let explorer = Explorer::new(backend, ExplorerConfig::default());
        let response = explorer.handle_http(&get("/api/status"));
        assert_eq!(response.status, 200);
        let body: Value = serde_json::from_slice(&response.body).unwrap();
        assert_eq!(body["height"], 42);
        assert_eq!(body["peer_count"], 3);
        assert_eq!(body["mempool"]["size"], 2);
        assert!(body.get("wallet").is_none());
        assert!(body.get("peers").is_none());
        let calls = calls.lock().unwrap();
        assert!(!calls
            .iter()
            .any(|c| c == "getinfo" || c == "getblockchaininfo"));
        assert!(calls.iter().any(|c| c == "gethealth"));
    }

    #[test]
    fn block_response_strips_owner_and_amount_fields() {
        let explorer = Explorer::new(MockBackend::new(), ExplorerConfig::default());
        let response = explorer.handle_http(&get("/api/block/42"));
        assert_eq!(response.status, 200);
        let body: Value = serde_json::from_slice(&response.body).unwrap();
        assert!(body.get("balance").is_none());
        assert!(body.get("wallet_address").is_none());
        let tx = &body["transactions"][0];
        assert!(tx.get("amount").is_none());
        assert!(tx.get("address").is_none());
        assert!(tx.get("view_key").is_none());
        assert!(tx["outputs"][0].get("enc_amount").is_none());
        assert!(tx["outputs"][0]["range_proof_present"].as_bool().unwrap());
        assert!(tx["inputs"].as_array().unwrap().is_empty());
    }

    #[test]
    fn transaction_response_strips_secrets_and_signatures() {
        let explorer = Explorer::new(MockBackend::new(), ExplorerConfig::default());
        let txid = "ab".repeat(32);
        let response = explorer.handle_http(&get(&format!("/api/tx/{txid}")));
        assert_eq!(response.status, 200);
        let body: Value = serde_json::from_slice(&response.body).unwrap();
        assert!(body.get("amount").is_none());
        assert!(body.get("balance").is_none());
        assert!(body.get("view_key").is_none());
        assert_eq!(body["input_count"], 1);
        assert_eq!(body["output_count"], 1);
        assert!(body["inputs"][0].get("signature").is_none());
        assert_eq!(body["inputs"][0]["signature_present"], true);
        assert_eq!(body["inputs"][0]["key_image"], "aa");
        assert_eq!(body["outputs"][0]["commitment"], "dd");
        assert!(body["outputs"][0].get("enc_amount").is_none());
        assert!(body["outputs"][0].get("stealth_pub").is_none());
        assert_eq!(body["amounts_revealed"], false);
    }

    #[test]
    fn address_balance_is_explicitly_unsupported() {
        let explorer = Explorer::new(MockBackend::new(), ExplorerConfig::default());
        let response = explorer.handle_http(&get("/api/address/kst1anyone"));
        assert_eq!(response.status, 422);
        let body: Value = serde_json::from_slice(&response.body).unwrap();
        assert!(body["error"].as_str().unwrap().contains("not public"));
        assert!(body["detail"].as_str().unwrap().contains("view key"));
    }

    #[test]
    fn malformed_selectors_are_rejected_before_backend_calls() {
        let backend = MockBackend::new();
        let calls = Arc::clone(&backend.calls);
        let explorer = Explorer::new(backend, ExplorerConfig::default());
        assert_eq!(
            explorer
                .handle_http(&get("/api/block/not-a-selector"))
                .status,
            400
        );
        assert_eq!(explorer.handle_http(&get("/api/tx/short")).status, 400);
        assert_eq!(explorer.handle_http(&get("/api/unknown")).status, 404);
        assert!(calls.lock().unwrap().is_empty());
    }

    #[test]
    fn post_is_rejected_as_read_only() {
        let explorer = Explorer::new(MockBackend::new(), ExplorerConfig::default());
        let mut request = get("/api/status");
        request.method = "POST".into();
        assert_eq!(explorer.handle_http(&request).status, 405);
    }

    #[test]
    fn node_not_found_maps_to_404() {
        let mut backend = MockBackend::new();
        backend.fail_block = true;
        let explorer = Explorer::new(backend, ExplorerConfig::default());
        assert_eq!(explorer.handle_http(&get("/api/block/999")).status, 404);
    }

    #[test]
    fn html_warns_testnet_only_and_escapes_title() {
        let explorer = Explorer::new(
            MockBackend::new(),
            ExplorerConfig {
                title: "<script>alert(1)</script>".into(),
            },
        );
        let response = explorer.handle_http(&get("/"));
        let html = String::from_utf8(response.body).unwrap();
        assert!(html.contains("Testnet only"));
        assert!(html.contains("No view keys"));
        assert!(!html.contains("<script>alert(1)</script>"));
        assert!(html.contains("&lt;script&gt;"));
    }

    #[test]
    fn public_block_rejects_malformed_transaction() {
        let raw = json!({"transactions": [{"txid": "zz"}]});
        assert!(public_block(&raw).is_err());
        let raw = json!({"transactions": [42]});
        assert!(public_block(&raw).is_err());
    }
}
