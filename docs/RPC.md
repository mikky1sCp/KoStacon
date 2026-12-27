# KoStacon JSON-RPC API v2

KoStacon v0.2.0 exposes a dependency-free HTTP/1.1 JSON-RPC 2.0 server
(`kostacon-rpc`, backend `kostacon-node::rpc_backend::NodeRpcBackend`). This
document is the reference for the transport, authentication, versioning, error
codes, every method, and the two HTTP endpoints (`/health`, `/metrics`).

Default listen address: `127.0.0.1:18081` (`--rpc`). Amounts are atomic `u64`
with 8 decimals: `1 KST = 100 000 000 atomic`.

## 1. Transport

| Item | Value |
|------|-------|
| Protocol | HTTP/1.1, one request per connection (server closes after response) |
| JSON-RPC endpoint | `POST /` — single request object or non-empty batch array |
| Liveness probe | `GET /health` (unauthenticated) |
| Metrics | `GET /metrics` (bearer-token protected when configured) |
| CORS preflight | `OPTIONS /` (or any path) |
| Other paths / methods | `POST` to a non-`/` path → 404; non-POST/GET/OPTIONS → 405; unknown GET → 200 text hint |
| Max request body | 32 MiB (`MAX_REQUEST_BYTES`); larger → `413` |
| Max request headers | 64 KiB (`MAX_HEADER_BYTES`); larger → `431` |
| Content type (requests) | `application/json` (not enforced; body is parsed as JSON) |
| Responses | `application/json` for RPC/health; `text/plain; version=0.0.4; charset=utf-8` for metrics |

Request object:

```json
{"jsonrpc":"2.0","id":1,"method":"getblockcount","params":[]}
```

* `jsonrpc` must be `"2.0"`, `method` must be a string, `id` is echoed as
  sent (number/string/null; a missing `id` produces `"id": null`).
* `params` may be omitted, an array (positional) or an object (named); each
  method accepts the shapes listed below. Wrong shapes produce
  `-32602 invalid params`.
* Batch requests: a JSON array with at least one element; an empty batch
  returns a single error object `-32600 invalid request: empty batch`.

```powershell
curl.exe -s -X POST http://127.0.0.1:18081/ -H "Content-Type: application/json" `
  -d '{"jsonrpc":"2.0","id":1,"method":"getblockcount","params":[]}'
# {"jsonrpc":"2.0","id":1,"result":0}
```

## 2. Authentication

Set `KOSTACOND_RPC_TOKEN=<token>` (or `RpcConfig { auth_token: Some(..) }` when
embedding `RpcServer::start_with_config`) to require a bearer token on
`POST /` and `GET /metrics`:

```
Authorization: Bearer <token>
```

* Missing or wrong token → HTTP **401**, header
  `WWW-Authenticate: Bearer realm="kostacon-rpc"`, body is a JSON-RPC error
  response with code **-32001**:
  `unauthorized: missing or invalid bearer token (Authorization: Bearer <token>)`.
* `/health` never requires the token so orchestrators can probe liveness.
* Token comparison is constant-time; the token is read from the environment,
  never from a CLI flag, and is not logged.
* Without `KOSTACOND_RPC_TOKEN`, no authentication is performed (default
  loopback-only deployment). Bind to loopback or put a TLS reverse proxy in
  front before exposing the port.

## 3. API version negotiation

* `RPC_API_VERSION = 2`; reported in `getinfo`, `getdiagnostics`, `help`,
  `/health`, and as the `api_version` label of `kostacon_build_info`.
* **Header**: `X-KoStacon-API-Version: 2`. Any other value → HTTP **400** with
  JSON-RPC error **-32600**:
  `unsupported API version '1'; this server implements KoStacon RPC API version 2`.
  Omitting the header defaults to the current version.
* **Body**: `"api_version": 2` (number `2` or string `"2"`). Any other value is
  rejected in the JSON-RPC response with **-32600** and
  `unsupported API version 1; this server implements KoStacon RPC API version 2`
  (HTTP status is 200, the error is in the JSON-RPC body).
* The header check runs before the body is parsed; the body check runs per
  request (and per batch element).

```powershell
# Pin the API version
curl.exe -s -X POST http://127.0.0.1:18081/ -H "Content-Type: application/json" `
  -H "X-KoStacon-API-Version: 2" -d '{"jsonrpc":"2.0","id":1,"method":"getinfo","params":[]}'
```

## 4. Error codes

Every error response is `{"jsonrpc":"2.0","id":<id>,"error":{"code":<i32>,"message":"..."}}`.

| Code | Meaning | Examples |
|------|---------|----------|
| `-32600` | Invalid request / unsupported API version | `jsonrpc must be '2.0'`, `invalid request: empty batch`, `invalid request: method must be a string`, `unsupported API version ...` |
| `-32601` | Method not found | `method not found: foo` |
| `-32602` | Invalid params | `missing 'to' address`, `ring size 7 outside 8..=16`, `missing 'view_key'`, `address must be a kst1... string` |
| `-32000` | Server/application error | consensus/validation/wallet errors, `block not found`, `transaction not found`, `node is halted ...`, `invalid mnemonic ...` |
| `-32001` | Unauthorized (HTTP 401) | missing/invalid bearer token |

"Not found" conditions (unknown block, transaction, or height) are returned as
server errors (`-32000`) with a message such as `transaction not found: <hex>`.
Errors may also be embedded in a successful HTTP response per JSON-RPC 2.0
(e.g. `-32601` for an unknown method). HTTP-level errors (`400`, `401`, `404`,
`405`, `413`, `431`) return plain text except `400` and `401`, which return a
JSON-RPC error object.

## 5. HTTP endpoints

### `GET /health` (never authenticated)

HTTP **200** when healthy, HTTP **503** when halted after a finality-depth
reorg attempt. Body (example at genesis):

```json
{
  "status": "ok",
  "healthy": true,
  "agent": "kostacond/0.2.0",
  "version": "0.2.0",
  "protocol_version": "0.2.0",
  "api_version": 2,
  "uptime_secs": 12,
  "height": 0,
  "best_block_hash": "0009dc6315a6d9873935752405b4b8aace652b6ad977c3e40291412050cf4ec0",
  "engine": "sha256-pow-v2-lwma",
  "finality_halt": null,
  "mempool_size": 0,
  "peer_count": 0
}
```

(`NodeRpcBackend::health_body` produces exactly these fields; it never contains
balances, addresses or keys. When halted, `status` is `"halted"`, `healthy` is
`false`, and `finality_halt` holds the explanation string.)

### `GET /metrics` (bearer token protected when configured)

Prometheus text exposition format. No balances, addresses or keys — the only
wallet series are `kostacon_wallet_encrypted` and `kostacon_wallet_addresses`.

| Metric | Type | Meaning |
|--------|------|---------|
| `kostacon_build_info{version,protocol,api_version,agent,engine}` | gauge | Build/protocol labels, value 1 |
| `kostacon_block_height` | gauge | Active chain height |
| `kostacon_blocks_total` | gauge | Active blocks including genesis (height+1) |
| `kostacon_side_tips` | gauge | Known side-branch tips |
| `kostacon_finality_halted` | gauge | 1 after a finality-depth reorg halt, else 0 |
| `kostacon_uptime_seconds` | gauge | Process uptime |
| `kostacon_mempool_transactions` | gauge | Mempool entries |
| `kostacon_mempool_bytes` | gauge | Approximate mempool size in bytes |
| `kostacon_mempool_transactions_by_tier{tier="0".."4"}` | gauge | Entries per fee tier |
| `kostacon_peers`, `kostacon_peers_outbound`, `kostacon_peers_inbound` | gauge | Connected peers |
| `kostacon_p2p_outbound_rejected_limit_total` | counter | Outbound dials rejected by `max_outbound` |
| `kostacon_p2p_outbound_rejected_per_ip_total` | counter | Outbound dials rejected by per-IP limit |
| `kostacon_p2p_inbound_rejected_limit_total` | counter | Inbound connections rejected by `max_inbound` |
| `kostacon_p2p_discovered_peers_total` | counter | Candidate addresses learned (gauge of pool size) |
| `kostacon_p2p_stem_sent_total`, `kostacon_p2p_fluff_sent_total` | counter | Dandelion++ messages sent |
| `kostacon_p2p_headers_received_total`, `kostacon_p2p_headers_validated_total` | counter | Headers-first validation |
| `kostacon_p2p_blocks_received_total`, `kostacon_p2p_blocks_accepted_total`, `kostacon_p2p_blocks_rejected_total` | counter | Block import from peers |
| `kostacon_p2p_stem_received_total`, `kostacon_p2p_stem_forwarded_total` | counter | Stem messages received / forwarded |
| `kostacon_p2p_fluff_received_total`, `kostacon_p2p_fluff_relayed_total` | counter | Fluff messages received / relayed once |
| `kostacon_p2p_peers_gossiped_total`, `kostacon_p2p_peer_addrs_learned_total` | counter | Peer discovery |
| `kostacon_wallet_encrypted` | gauge | 1 when the wallet file is encrypted at rest |
| `kostacon_wallet_addresses` | gauge | Allocated address count (main + subaddresses) |

```powershell
curl.exe -s http://127.0.0.1:18081/metrics
# With auth: curl.exe -s -H "Authorization: Bearer change-me" http://127.0.0.1:18081/metrics
```

## 6. Methods

Methods accept named (`{...}`) or positional (`[...]`) params unless noted.
`getwalletinfo`, `getaddresses`, `getwalletoutputs`, `getnewaddress`,
`getbalance`, `encryptwallet`, `setringsize`, `validateaddress`,
`getdiagnostics`, `getnetworkinfo`, `gethealth`, `getmetrics` are v0.2.0
wallet/diagnostic additions; the remaining methods existed in v0.1.0 (shapes
adjusted to v2).

### 6.1 Chain and mempool (privacy-safe: no plaintext amounts, addresses or keys)

| Method | Params | Result |
|--------|--------|--------|
| `getblockcount` | `[]` or `{}` | `u64` active height |
| `getbestblockhash` | `[]` | hex tip hash |
| `getblockhash` | `[height]` or `{height}` | hex block hash |
| `getblockheader` | `[height|hash]` or `{height}` / `{hash}` | header JSON (`hash`, `version`, `height`, `prev_hash`, `merkle_root`, `timestamp`, `difficulty_bits`, `nonce`) |
| `getblock` | `[height|hash, verbosity?]` or `{height|hash|block, verbosity?}`; verbosity `0` = raw hex, `1` = JSON with txids/ids, `2`+ = JSON with full transactions | block JSON (v2 formatted; outputs carry commitments/stealth keys/range proofs, no plaintext amounts) |
| `getrawtransaction` | `[txid, verbose?]` or `{txid, verbose?}`; verbose default `true`; `false`/`0` = raw hex | formatted transaction plus `block_height`, `block_hash`, `confirmations` when mined; mempool txs omit block fields |
| `sendrawtransaction` | `[tx]` or `[hex]` where `tx` is a v2-formatted JSON object (`inputs[].ring/commitment/key_image/signature{c1,d,s[]}`, `outputs[]` with `range_proof{a,s,t1,t2,taux,mu,t_hat,ip_a,ip_b,l[6],r[6]}`, `fee_commitment`, `fee_range_proof`, `fee_tier`, `tx_pub_key`) or hex-encoded raw JSON | hex txid; validates fully (ring 8..=16, CLSAG, Bulletproofs, key images, fee tier), adds to mempool, returns `-32000` with the exact validation reason on failure. Legacy v0.1.0 `{c0,s,t}` signatures and `{bit_commitments,bits}` range proofs are rejected with explicit `legacy v0.1.0 ... not accepted` messages |
| `getmempoolinfo`, `getrawmempool` | `[]` | `{size, bytes, order: "fee tier descending, arrival ascending", entries: [{txid: [u8;32], fee_tier, bytes, received_at, seq}], txids: [hex...]}` — `txids` is in priority order; `entries[].txid` is a byte array |
| `ping` | any | `"pong"` |
| `help` | any | method groups (`required`, `helper`, `diagnostics_and_wallet_v2`), `api_version: 2`, `p2p_protocol_version: 2`, units and privacy note |
| `getinfo`, `getblockchaininfo` | `[]` | `version`, `protocol_version`, `api_version`, `p2p_protocol_version`, `agent`, `chain_id`, `height`, `blocks`, `best_block_hash`, `tip_difficulty_bits`, `next_difficulty_bits`, `engine`, `mempool_size`, `mempool_bytes`, `peer_count`, `wallet_address_count`, `balance`, `wallet_warning`, `finality_halt`, `privacy{...}`, `consensus{...}` |

### 6.2 Wallet

| Method | Params | Result |
|--------|--------|--------|
| `getnewaddress` | `[]` | New address string: first call returns the main `kst1...` address (index 0); subsequent calls return `ksub1...` subaddresses `(major 0, minor index)` |
| `getaddresses` | `[]` | `[{index, address}, ...]` |
| `getbalance` | `[]` | `{total, available, immature, spent, total_kst, available_kst, immature_kst, spent_kst, unit}`; `total = available + immature`; coinbases mature after 5 blocks (`COINBASE_MATURITY`) |
| `getwalletinfo` | `[]` | `getbalance` fields + `address_count`, `ring_size`, `encrypted_at_rest`, `warning` (plaintext-seed warning string) |
| `getwalletoutputs` | `[]` | `[{txid, output_index, address_index, amount, height, coinbase, unlock_height, spent, key_image?}]` — local wallet view; `address_index` is 0 for main, >0 for subaddresses |
| `scanoutputs` | `{view_key, spend_key?, address?, from_height?}` or `[view_key, spend_key?, address?, from_height?]` (aliases `viewkey`/`spendkey`) | `[{txid, output_index, height, coinbase, amount, commitment, blinding, stealth_pub, spent, key_image}]`. View key only → no `key_image`, `spent: null` (view-only). With `spend_key` → derives key image and on-chain `spent` boolean. With `address` the view key must correspond to that address (main or subaddress), else `-32000` `view key does not correspond ...` |
| `createtransaction`, `createrawtransaction` | `{to, amount, fee?}` or `[to, amount, fee?]` | unsigned/built v2 transaction JSON ready for inspection or `sendrawtransaction` (uses the wallet's ring size; fee >= `MIN_FEE`; fee tier derived from the fee: 1x/2x/5x/10x/100x `MIN_FEE`) |
| `sendtransaction`, `sendtoaddress` | `{to, amount, fee?}` or `[to, amount, fee?]` | hex txid. Builds, signs, validates, adds to mempool and relays via Dandelion++ (`StemTx` then fluff). `to` may be a `kst1` main address or a `ksub1` subaddress |
| `generateblocks`, `generatetoaddress` | `[count, address?]` or `{count|nblocks|blocks, address?}` or `count`; max 1000 per call | array of mined block hashes; coinbase pays the given address or the wallet's latest address |
| `encryptwallet` | `"password"` or `[password]` or `{password}` (must be non-empty) | Re-saves the wallet file encrypted with AES-256-GCM (PBKDF2-HMAC-SHA512, 210 000 iterations) and returns `{encrypted: true, cipher: "aes-256-gcm", kdf: "pbkdf2-hmac-sha512", iterations: 210000, note}`. On restart set `KOSTACOND_WALLET_PASSWORD` to the same password |
| `setringsize` | `n`, `[n]` or `{ring_size|size}` | `{ring_size, min_ring_size: 8, max_ring_size: 16, note}`; values outside 8..=16 fail with `ring size N outside 8..=16`. Per-process setting, not persisted |
| `validateaddress` | `"addr"`, `[addr]` or `{address}` | Valid: `{address, isvalid: true, is_subaddress, type}` with `type` `"main"` or `"subaddress"`. Invalid: `{address, isvalid: false, error}` (the reason string) |

Example — pay a subaddress and inspect:

```powershell
# On the recipient node: allocate a subaddress (index 1).
# The first getnewaddress call returns the main address (index 0, kst1...);
# the second returns subaddress (major 0, minor 1), ksub1...
curl.exe -s -X POST http://127.0.0.1:18083/ -H "Content-Type: application/json" `
  -d '{"jsonrpc":"2.0","id":1,"method":"getnewaddress","params":[]}'
curl.exe -s -X POST http://127.0.0.1:18083/ -H "Content-Type: application/json" `
  -d '{"jsonrpc":"2.0","id":2,"method":"getnewaddress","params":[]}'
# -> "ksub1d0f0b..."

# On the sender node: send 5 KST (500000000 atomic)
curl.exe -s -X POST http://127.0.0.1:18081/ -H "Content-Type: application/json" `
  -d '{"jsonrpc":"2.0","id":2,"method":"sendtransaction","params":{"to":"ksub1d0f0b...","amount":500000000}}'
# -> "<64-hex txid>"

# Inspect a built transaction with ring size 10 and tier 2 fee (0.05 KST)
curl.exe -s -X POST http://127.0.0.1:18081/ -H "Content-Type: application/json" `
  -d '{"jsonrpc":"2.0","id":3,"method":"createtransaction","params":{"to":"ksub1...","amount":500000000,"fee":5000000}}'

# Validate an address
curl.exe -s -X POST http://127.0.0.1:18081/ -H "Content-Type: application/json" `
  -d '{"jsonrpc":"2.0","id":4,"method":"validateaddress","params":{"address":"ksub1d0f0b..."}}'
# -> {"isvalid":true,"is_subaddress":true,"type":"subaddress",...}
```

### 6.3 Diagnostics and network (v0.2.0)

| Method | Params | Result |
|--------|--------|--------|
| `getdiagnostics` | `[]` | `agent`, `version`, `protocol_version`, `api_version`, `p2p_protocol_version`, `uptime_secs`, `engine`, `healthy`, `health` (same object as `/health`), `chain{chain_id, height, best_block_hash, known_blocks, side_tips, finality_depth, finality_halt}`, `storage{schema_version, expected_schema_version, integrity, prunable_side_branches}`, `mempool{size, bytes, order, entries}`, `network{stats, node, peers}`, `wallet{address_count, ring_size, encrypted_at_rest, plaintext_warning}` |
| `getnetworkinfo` | `[]` | `p2p_protocol_version`, `dandelion{enabled, stem_hops, stem_sent, fluff_sent, stem_received, stem_forwarded, fluff_received, fluff_relayed}`, `eclipse_protection{max_outbound, max_inbound, max_outbound_per_ip, outbound_rejected_limit, outbound_rejected_per_ip, inbound_rejected_limit, discovered_peers}`, `stats` (full `NetworkStats`), `node_stats` (`headers_received`, `headers_validated`, `blocks_received`, `blocks_accepted`, `blocks_rejected`, `peers_gossiped`, `peer_addrs_learned`, ...), `peers` |
| `gethealth` | `[]` | Same object as `GET /health` |
| `getmetrics` | `[]` | `{format: "prometheus_text", content: "<text>"}` — identical text to `GET /metrics` |
| `getpeers` | `[]` | `{count, peers: [{id, addr, listen_addr, height, tip, outbound}]}` |

`getdiagnostics.storage.schema_version` is `"2"` and `expected_schema_version`
is `"2"`; `integrity` is the SQLite `PRAGMA integrity_check` result (`"ok"` for
a healthy database). `getdiagnostics.chain.finality_halt` is `null` normally
and a warning string after a halt. Default Dandelion++ configuration is
`enabled: true`, `stem_hops: 4`, `fluff_probability_percent: 10` (the
probability is a `DandelionConfig`/CLI-level setting; stats expose the
resulting counters, not the probability).

## 7. Privacy rules enforced by the backend

* Chain-facing methods (`getblock`, `getblockheader`, `getrawtransaction`,
  `getrawmempool`, `getmempoolinfo`, `getinfo`, `getdiagnostics`,
  `getnetworkinfo`) never include plaintext output amounts, addresses, view or
  spend keys. Outputs show commitments, stealth public keys, range proofs and
  transaction public keys only.
* Only the local wallet methods (`getbalance`, `getwalletinfo`,
  `getwalletoutputs`, `createtransaction`/`sendtransaction` results) and the
  explicit `scanoutputs` call with supplied keys reveal amounts; there is no
  RPC that exports the mnemonic, seed, spend key or view key.
* `/metrics` and `/health` never expose balances, addresses or keys.
* Error messages never include secret material; validation errors name the
  failing field/index (for example `fee range proof failed (fee below tier 2
  threshold 5000000 or malformed)`).

## 8. Client helpers (Rust)

`kostacon-rpc` exports blocking HTTP helpers used by tests and operators:

```rust
use kostacon_rpc::{call_http, call_http_raw, call_http_raw_with_token, call_http_with_token};
use serde_json::json;

// Without auth
let height = call_http("http://127.0.0.1:18081", "getblockcount", json!([]))?;
// With a bearer token; `call_http_raw_with_token` returns the full JSON-RPC
// object (including {"error":{...}} for HTTP 400/401 error responses).
let v = call_http_raw_with_token(url, "getinfo", json!([]), Some("change-me"))?;
```

## 9. curl recipe with auth and version pinning

```powershell
$token = "change-me"
curl.exe -s -X POST http://127.0.0.1:18081/ `
  -H "Content-Type: application/json" `
  -H "Authorization: Bearer $token" `
  -H "X-KoStacon-API-Version: 2" `
  -d '{"jsonrpc":"2.0","id":1,"method":"getdiagnostics","params":[]}'
curl.exe -s -H "Authorization: Bearer $token" http://127.0.0.1:18081/metrics
curl.exe -s http://127.0.0.1:18081/health   # no token required
```
