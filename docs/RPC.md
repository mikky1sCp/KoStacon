# KoStacon JSON-RPC API v3 (v0.5.1)

KoStacon exposes a dependency-free HTTP/1.1 + JSON-RPC 2.0 server (optionally
TLS via rustls). API version **3** is not source-compatible with v0.2.0 API v2;
see `docs/MIGRATION.md`. **v0.5.1 keeps API version 3 unchanged from v0.5.0; v0.5.0 added backwards-compatible
UX methods** (`contacts_*`, `backup_export`, `backup_import`, `seed_export`).
All v0.3.0/v0.4.0 methods, request forms and response shapes below remain valid.

## 1. Transport and endpoints

Default bind: `127.0.0.1:18081`.

| Method and path | Auth | Purpose |
|-----------------|------|---------|
| `POST /` | Bearer (when configured) | Single or batch JSON-RPC 2.0 request |
| `GET /health` | **never** | Liveness JSON; HTTP 200 normally, 503 when finality-halted |
| `GET /ready` | Bearer if configured | Readiness JSON; HTTP 200 only if not halted and storage integrity is `ok`, else 503 |
| `GET /metrics` | Bearer if configured | Prometheus text exposition |
| `OPTIONS /` | none | CORS preflight |

Request body limit: 32 MiB; header limit: 64 KiB (oversized requests are
rejected before dispatch). Each response uses `Connection: close`. The server
is synchronous and spawns a thread per accepted connection; it is intended for
operator/control traffic, not high-concurrency internet exposure.

### TLS (feature `tls`)

Configure `--tls-cert CERT.pem --tls-key KEY.pem` (or `RpcConfig.tls` in
library use). The listener then speaks TLS 1.2/1.3 only; plain HTTP is
refused. If the binary was built without `tls`, configuring TLS is an explicit
startup error. Certificate/key files are PEM; the key may be PKCS#8, PKCS#1 or
SEC1. `--tls-client-ca CA.pem` makes presented client certificates verifiable;
`--require-mtls-admin` requires a verified client certificate for every method
in `ADMIN_METHODS`, in addition to the bearer token.

The Rust helpers `call_https_raw_with_token` / `call_https_with_token` take a
server-CA path and an optional `(client_cert_path, client_key_path)` pair. They
verify the server certificate against the supplied CA and the hostname/SAN.
The `reqwest`/curl equivalent is `curl --cacert CA.pem https://HOST:PORT/`.

Development certificate recipe (OpenSSL):

```powershell
openssl req -x509 -newkey rsa:2048 -nodes -keyout rpc.key -out rpc.crt -days 365 `
  -subj "/CN=localhost" -addext "subjectAltName=DNS:localhost,IP:127.0.0.1"
```

For mTLS tests, the repository uses `rcgen` to generate a test CA, server cert
and client cert; see `crates/kostacon-rpc/src/lib.rs` unit tests and
`crates/kostacon-node/tests/tls_integration.rs`.

## 2. Authentication

Set `KOSTACOND_RPC_TOKEN` (or `RpcConfig::auth_token`) to require
`Authorization: Bearer <token>` on `POST /`, `GET /metrics` and `GET /ready`.
Missing/wrong tokens receive HTTP 401 with `WWW-Authenticate: Bearer` and a
JSON-RPC error `-32001`. Token comparison is constant-time. `/health` remains
unauthenticated.

```http
Authorization: Bearer change-me
Content-Type: application/json
```

With `require_mtls_for_admin` enabled, admin methods additionally require a
client certificate verified against `client_ca_path`. A TLS connection without
a verified client certificate gets `-32001` for an admin method, including
when it is smuggled into a batch; non-admin methods still work. Admin methods:

| Method | Why admin |
|--------|-----------|
| `getseed` | Reveals seed/mnemonic |
| `seed_export` | Reveals seed/mnemonic (v0.5.0 alias with an explicit `exported` flag and the same password/confirmation gate) |
| `exportwallet`, `importwallet` | Exports/imports encrypted wallet material; replaces wallet |
| `backup_export`, `backup_import` | Exports/imports checksummed encrypted backup material; import replaces the wallet |
| `encryptwallet` | Changes wallet-at-rest encryption/password |
| `restorewallet` | Replaces embedded wallet from mnemonic |
| `resetfinalityhalt` | Clears the fail-closed safety halt |
| `setringsize` | Changes wallet transaction policy |

The bearer token is not accepted in the URL/query string and is not logged.
Secrets/passwords belong in request bodies over TLS, never in command-line
flags.

## 3. API versioning and errors

Send `X-KoStacon-API-Version: 3` or include `"api_version": 3` in the JSON body.
Omitting the version means the current version. Header or body version `1`/`2`
gets HTTP 400 (header) or a JSON-RPC error (body) with code `-32600` and a
message like `unsupported API version '2'; this server implements KoStacon RPC
API version 3`. A non-matching `api_version` on a batch is rejected for the
batch.

JSON-RPC errors follow standard codes: `-32700` parse error, `-32600` invalid
request/version, `-32601` method not found, `-32602` invalid params,
`-32000` server/core error. KoStacon-specific codes:

| Code | Meaning |
|------|---------|
| `-32001` | Unauthorized (bearer/mTLS/admin) or missing/not-found resource in some helpers |
| `-32029` | RPC rate limit exceeded (HTTP 429, `Retry-After`) |
| `-32012` | Wallet/backup failure (wrong password, checksum/format error, refused confirmation, restoring an invalid backup) |
| `-32000` | Validation/core error; message carries the explicit reason |

Example error: `{"jsonrpc":"2.0","id":1,"error":{"code":-32602,"message":"..."}}`.

## 4. Rate limiting

Per-IP token bucket for `POST /` and `GET /metrics` (health/ready bypass).
Defaults: sustained 100 requests/s, burst 200. Configure with
`--rpc-rate-limit N --rpc-burst M` (or `RpcConfig.rate_limit`); `N = 0`
disables limiting. Exhausted buckets get HTTP 429, JSON-RPC code `-32029`, and
`Retry-After: <seconds>`. Buckets are cleaned after 60 s and the map is bounded
to keep memory from growing under spoofed IPs. This is a local DoS mitigation,
not authentication; distributed clients or restarts bypass it.

## 5. Methods

Parameters may be a positional JSON array or, where documented, a named
object. Return values below are the `result` field; wrappers omit the JSON-RPC
envelope. Chain-facing methods never return plaintext amounts, recipient
addresses or keys; wallet methods are owner surfaces.

### 5.1 Chain and mempool

| Method | Params | Result |
|--------|--------|--------|
| `getblockcount` | `[]` | Current active height (u64) |
| `getbestblockhash` | `[]` | Tip hash (64-hex) |
| `getblockhash` | `[height]` | Hash at height |
| `getblockheader` | `[height_or_hash]` | Header JSON |
| `getblock` | `[height_or_hash, verbosity?]` (1 default; 0 raw hex, 1 summary, 2 full txs) or `{height|hash, verbosity}` | Block summary/full JSON or hex. No plaintext amounts/addresses/keys |
| `getrawtransaction` | `[txid, verbose?]` (verbose default true) or `{txid, verbose}` | Transaction JSON (with `block_height`, `block_hash`, `confirmations`, `in_mempool`) or raw hex. Mempool txids are supported; unknown txids return `-32000` |
| `sendrawtransaction` | `[tx_or_hex]` | Fully validates, admits to mempool and relays; returns txid hex. Accepts a v3 transaction object (CLSAG `{c1,d,s[]}`, Bulletproofs fields) or hex-encoded raw JSON; rejects v2/legacy shapes |
| `getmempoolinfo` / `getrawmempool` | `[]` | `{size, bytes, order, entries, txids}`; entries contain txid, fee tier, size, arrival time, key images, no amounts |
| `getinfo` / `getblockchaininfo` | `[]` | Node/chain/wallet/privacy/consensus summary (see below) |
| `getpeers` | `[]` | `{count, peers: [PeerInfo...]}` |
| `ping` | `[]` | `"pong"` |

`getinfo` includes `version`, `protocol_version` `"0.3.0"`, `api_version` 3,
`p2p_protocol_version` 3, `chain_id`, `height`, `blocks`, `best_block_hash`,
`tip_difficulty_bits`, `next_difficulty_bits`, `engine`, `engine_pouw`,
mempool/peer counts, wallet encryption/KDF metadata, `finality_halt`,
`finality_halt_record`, privacy capabilities, and consensus parameters/current
subsidy/fee tiers. Wallet balance is included in `getinfo` in this testnet
release (owner RPC); do not expose it to untrusted callers.

### 5.2 Wallet: addresses, balance, scanning

| Method | Params | Result |
|--------|--------|--------|
| `getnewaddress` | `[]` | Next deterministic address string: first call allocates main `kst1...`; subsequent calls allocate `ksub1...` subaddresses (0,1), (0,2), ... . Logs the allocated address to stderr |
| `getaddresses` | `[]` | `[{index, address}]` for all allocated indices |
| `getbalance` | `[]` | `{total, available, immature, spent}` atomic units plus `*_kst` strings; `available` is spendable at next height |
| `getwalletoutputs` | `[]` | Owned outputs with txid, output index, address index, amount, height, coinbase, unlock height, spent, key image (optional) |
| `getwalletinfo` | `[]` | Balance fields, address count, ring size, encryption warning and KDF/cipher/file version metadata |
| `scanoutputs` | `{view_key, spend_key?, address?, from_height?}` or positional `[view_key, spend_key?, address?, from_height?]` | Scan outputs for a view key (+ optional spend key), optional single address and start height; view-only reports `spent: null`; invalid/mismatched keys rejected |
| `validateaddress` | `[address]` (or object) | `{isvalid, is_subaddress, type, ...}` or `{isvalid:false,error}` |
| `setringsize` | `[ring_size]` or `{ring_size}` | Sets wallet ring size 8..=16 for new transactions; persists in memory only |
| `encryptwallet` | `[password]` or string | Re-saves plaintext wallet as Argon2id v3 AES-256-GCM; switches service to encrypted persistence. Empty password rejected |
| `sendtransaction` / `sendtoaddress` | `{to, amount, fee?}` or `[to, amount, fee?]` | Builds private tx with current wallet ring size, submits, relays via Dandelion++; returns txid. `amount` in atomic units; optional fee >= MIN_FEE |
| `createtransaction` / `createrawtransaction` | same as send | Builds but does not submit; returns full transaction JSON |
| `gethistory` | `{format:"json"|"csv"}` or `[format]` | JSON records or CSV string; owner-only output history |
| `restorewallet` | `{mnemonic, passphrase?, start_height?}` or `[mnemonic, passphrase?, start_height?]` | Replaces embedded wallet from BIP39, persists, returns fingerprint/start_height/scan mode. `0` = full scan |

Wallet balance/amounts are in atomic units (1 KST = 100,000,000). Address
index 0 is the main address; index > 0 are subaddresses `(major=0, minor=i)`.

### 5.3 Wallet: encryption, backup, seeds, finality

| Method | Params | Result |
|--------|--------|--------|
| `exportwallet` | `[backup_password]` or `{password}` | Encrypted portable backup: `{format:"kostacon-wallet-encrypted-v3", version:3, cipher, kdf, argon2, backup, warning}`. Backup password independent of node password; required non-empty |
| `importwallet` | `{backup, password}` or `[backup, password]` | Authenticates/decrypts, replaces embedded wallet, persists under current node mode; returns `{imported,address_count,restore_height,ring_size,has_mnemonic,note}`. Wrong password leaves current wallet unchanged |
| `getseed` | `{password}` or `[password]` for encrypted-at-rest node; `{confirmation:"SHOW_SEED"}` for plaintext dev wallet | `{seed_hex, mnemonic?, restore_height, encrypted_wallet, warning}`. Requires constant-time proof of node wallet password; backup password does not work. Admin/mTLS-gated; never log |
| `getsubaddresses` | `[]` | `[{index,address,major,minor,is_subaddress}]` for allocated addresses |
| `backup_export` | `[backup_password]` or `{password}` | v0.5.0: checksummed `kostacon-wallet-backup` format (see §5.3.1) |
| `backup_import` | `{backup, password}` or `[backup, password]` | v0.5.0: verify + decrypt a `.kbackup` document, replace the wallet; never changes state on failure |
| `seed_export` | `{password}` (encrypted) / `{confirmation:"SHOW_SEED"}` (plaintext dev) | v0.5.0: password-confirmed seed disclosure; same security gate as `getseed`, adds `exported:true` |
| `contacts_add` | `{name,address,note?}` or `[name,address,note?]` | v0.5.0: add an address-book entry (checksum validated, duplicate addresses rejected) |
| `contacts_list` | `[]` | v0.5.0: `{count,contacts}` |
| `contacts_edit` | `{id,name?,address?,note?}` or `[id,name?,address?,note?]` | v0.5.0: update supplied fields only |
| `contacts_remove` | `[id]` or `{id}` | v0.5.0: `{removed:true,contact}` |
| `resetfinalityhalt` | `{confirm:"RESET_FINALITY_HALT"}` or `[phrase]` | Clears in-memory + persisted halt, returns `{reset:true, was_halted, previous, note}`. Wrong phrase rejected and halt remains. Admin/mTLS-gated |

`getseed` field is `seed_hex` in v0.3.0. `encrypted_wallet` reflects the file,
not the backup password. On successful `getseed`, treat the response as a
bearer secret.

### 5.3.1 v0.5.0 UX additions (API stays v3)

All additions are additive. Existing clients that do not call them are
unaffected, and `help` still advertises `api_version: 3`; it now also lists a
`v3_ux_additions` array.

**Address book.** The node has one embedded wallet; its contacts file is
`contacts.json` next to the node's `wallet.json`. Addresses are checked with the
same `Address::decode`/checksum logic as `validateaddress`; names are 1–64
characters, notes up to 256 characters. A duplicate address is rejected
(`-32602`), as is a second contact using an address being edited onto another
entry. A missing id is `-32001`. Contacts are public metadata and do not require
the wallet password or mTLS, but normal bearer authentication still applies
when configured.

```json
{"jsonrpc":"2.0","id":1,"method":"contacts_add",
 "params":{"name":"Alice","address":"kst1...","note":"rent"}}
```

**`backup_export`.** Wraps the unchanged encrypted v3 wallet in a checksummed
envelope:

```json
{
  "exported": true,
  "format": "kostacon-wallet-backup",
  "format_version": 1,
  "wallet_name": "kostacond",
  "checksum": "<64 hex chars>",
  "backup": "<full .kbackup JSON document as a string>",
  "warning": "..."
}
```

The checksum is SHA-256 over the format, version, creation time, wallet-name
hint and encrypted wallet envelope. The backup passphrase is independent of the
node's wallet-file password; it is not stored. It is Argon2id + AES-256-GCM via
the same v3 wallet envelope, not a new cipher.

**`backup_import`.** Accepts the full `.kbackup` document string, verifies
format version, encrypted-wallet version, cipher/KDF and checksum, then decrypts
before touching the current wallet. On success the embedded wallet is replaced
and re-saved using the node's current wallet persistence mode (encrypted with the
node password when configured, plaintext for explicit dev nodes). The backup
passphrase is not adopted as the node wallet password. The legacy bare
`exportwallet` envelope is **not** accepted here; use `importwallet` for that.
Wrong password/tamper yields `-32012`, invalid params `-32602`.

**`seed_export`.** Same secret-release policy as `getseed`:

* encrypted-at-rest node: `{password}` must match the node wallet password
  (constant-time comparison); a wrong/missing password is `-32012`;
* plaintext dev node (no password configured): `{confirmation:"SHOW_SEED"}` is
  required; a password alone cannot authorize disclosure;
* response: `{exported:true, seed_hex, mnemonic?, restore_height,
  encrypted_wallet, warning}`. The hex seed length is 64; mnemonics are only
  present when the wallet was created/restored with BIP39.

Never log or persist a successful response. `seed_export` is in
`ADMIN_METHODS` and receives the same optional mTLS gate as `getseed`.

### 5.4 Mining helper

| Method | Params | Result |
|--------|--------|--------|
| `generateblocks` / `generatetoaddress` | `[count]`, `[count, address?]` or `{count, address?}` | Mines up to `MAX_GENERATE_BLOCKS` (see source) using the configured engine, paying subsidy to the given or wallet default address; returns array of block hashes. While finality-halted, mining is refused |

This is a testnet/regtest-style helper. It is not a production mining pool
interface and uses the local CPU; PoUW blocks can take longer depending on
difficulty. Restrict RPC access.

### 5.5 Diagnostics, health and metrics

| Method | Params | Result |
|--------|--------|--------|
| `gethealth` | `[]` | Health JSON (same body as `/health`) |
| `getready` | `[]` | Readiness JSON (same body as `/ready`) |
| `getmetrics` | `[]` | `{format:"prometheus_text", content:"..."}` |
| `getdiagnostics` | `[]` | Agent/version, health, chain (height/tip/known blocks/side tips/halt), storage (schema `"3"`, integrity, prunable side branches), mempool, network stats/peers, wallet encryption metadata, privacy counters |
| `getnetworkinfo` | `[]` | Network stats, Dandelion config/epoch/counters, eclipse limits, transport, protocol/API versions, node privacy stats, peers |
| `getfinalityhalt` | `[]` | `{halted, finality_halt, record}`; also present in health/getinfo/diagnostics |
| `help` | `[]` | Method lists and API/protocol versions |

### 5.6 Health and readiness bodies

`GET /health` (never authenticated):

```json
{
  "status": "ok",
  "healthy": true,
  "agent": "kostacond/0.3.0",
  "version": "0.3.0",
  "protocol_version": "0.3.0",
  "api_version": 3,
  "height": 20,
  "engine": "sha256-pow-v3-lwma",
  "finality_halt": null,
  "mempool_size": 0,
  "peer_count": 1,
  "wallet_encrypted": true
}
```

When halted: HTTP 503, `"status":"halted"`, `"healthy":false`,
`"finality_halt":"<reason>"`, plus the record. `/health` exposes no amounts,
addresses or keys.

`GET /ready` returns:

```json
{
  "ready": true,
  "status": "ready",
  "reasons": [],
  "height": 20,
  "engine": "sha256-pow-v3-lwma",
  "storage_integrity": "ok",
  "storage_schema_version": "3",
  "finality_halt": null,
  "health": { "...": "same health body" }
}
```

Not ready (finality halt and/or storage integrity error) gives HTTP 503,
`"ready": false`, and `reasons` containing `"finality_halt"` and/or
`"storage_integrity"`. A node that is merely still syncing peers is considered
ready if its own storage/chain is healthy.

### 5.7 Prometheus metrics

`GET /metrics` returns Prometheus text 0.0.4. Existing series include:

* `kostacon_block_height`, `kostacon_blocks_total`, `kostacon_side_tips`,
  `kostacon_uptime_seconds`;
* `kostacon_block_time_seconds` (average timestamp interval over the last up to
  20 active-chain intervals, 0 when unknown), `kostacon_last_block_time_seconds`;
* `kostacon_finality_halted` (gauge 1 when halted);
* `kostacon_transactions_rejected_total` (service-level rejected transaction
  submissions; parse errors before the service layer are not included);
* `kostacon_mempool_transactions`, `kostacon_mempool_bytes`,
  `kostacon_mempool_transactions_by_tier{tier="0".."4"}`;
* `kostacon_peers`, `kostacon_peers_outbound`, `kostacon_peers_inbound`;
* P2P counters for outbound/inbound rejections, discovered peers, stem/fluff
  sent/received/relayed, headers received/validated, blocks received/accepted/
  rejected, handshake failures, hop fluffs, peer gossip;
* `kostacon_dandelion_epoch`, `kostacon_dandelion_epochs_total`,
  `kostacon_dandelion_epoch_seconds`, `kostacon_dandelion_epoch_blocks`,
  `kostacon_dandelion_per_hop_fluff_probability`,
  `kostacon_p2p_transport{transport="tcp"|"tor"}`;
* `kostacon_cover_traffic_compiled`, `kostacon_cover_traffic_sent_total`,
  `kostacon_cover_traffic_skipped_total`;
* `kostacon_wallet_encrypted`, `kostacon_wallet_addresses`;
* `kostacon_storage_integrity_ok`, `kostacon_storage_schema_version`;
* `kostacon_build_info{version, protocol, api_version, agent, engine}`.

There are deliberately **no** balance, amount, address or key series. Metrics
are protected by the bearer token when configured. `health`/`ready`/preflight
bypass the rate limiter; metrics and JSON-RPC do not.

## 6. Examples

PowerShell (escape JSON as shown; `curl.exe` is the real executable):

```powershell
$url = "http://127.0.0.1:18081/"
$headers = @{ "Authorization" = "Bearer change-me" }
$body = '{"jsonrpc":"2.0","id":1,"api_version":3,"method":"getblockcount","params":[]}'
curl.exe -s -X POST $url -H "Authorization: Bearer change-me" -H "Content-Type: application/json" -d $body
```

TLS (server CA and SAN must match):

```powershell
curl.exe -s --cacert rpc.crt -X POST https://127.0.0.1:18089/ `
  -H "Authorization: Bearer change-me" -H "Content-Type: application/json" `
  -d '{"jsonrpc":"2.0","id":1,"api_version":3,"method":"gethealth","params":[]}'
```

mTLS admin: pass a client certificate/key signed by the configured client CA.
The curl form is `--cert client.pem --key client.key`; the Rust helper takes
`client_identity: Some((cert_path, key_path))`.

Batch:

```json
[
  {"jsonrpc":"2.0","id":1,"method":"getblockcount","params":[]},
  {"jsonrpc":"2.0","id":2,"method":"getblockhash","params":[0]}
]
```

Check `getblockcount` and `getbestblockhash` first, then use the
`getnewaddress` → `sendtransaction` → `generateblocks` flow in
`docs/TESTNET.md`.

## 7. Privacy rules enforced by the backend

* Chain RPCs and `/metrics` contain no plaintext outputs, sender/recipient
  addresses, view/spend keys, seeds, blindings or amounts. Public crypto
  material (commitments, key images, stealth keys, proofs, txids) is public.
* Wallet balances and owned-output amounts appear only via wallet RPCs
  (`getbalance`, `getwalletoutputs`, `getinfo`, `gethistory`, `scanoutputs`,
  `getseed`, export) intended for the local owner/authorized admin.
* `scanoutputs` with only a view key returns `spent: null`; with the spend key
  it derives key images and spent state locally, but the caller has supplied
  the secrets over RPC.
* `getseed` and reset-halt require password/phrase confirmation; admin methods
  are gated by mTLS when configured. Bearer tokens, passwords and seeds must
  never be logged; the server does not include them in responses except the
  explicit `getseed`/backup result.
* The RPC server refuses to start with TLS configured if compiled without the
  `tls` feature and refuses empty auth tokens or `require_mtls_for_admin`
  without a TLS client CA.
