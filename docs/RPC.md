# KoStacon JSON-RPC API v4 (v0.7.0)

KoStacon exposes a dependency-free HTTP/1.1 + JSON-RPC 2.0 server (optionally
TLS via rustls). API version **4** is current in v0.7.0 and is additive over v3:
the server also accepts requests declaring API version **3**
(`SUPPORTED_API_VERSIONS = [4, 3]`), with the same methods and request/response
shapes. Requests that omit the version are treated as v4. All v0.3.0–v0.5.x
methods, request forms and response shapes below remain valid. Requests
declaring v1/v2 are rejected; see §3 and [`docs/MIGRATION.md`](MIGRATION.md).

v0.6.0 added the v4 watch-only wallet surface (`createwatchwallet`,
`watchonlyaddaddress`, `watchonlyoutputs`, `watchonlybalance`,
`watchonlysend`) and peer reputation methods (`getpeerscores`, `banpeer`); see
§5.3.2. These are carried unchanged in v0.7.0. The v0.5.0 UX methods
(`contacts_*`, `backup_export`, `backup_import`, `seed_export`) remain
available, as does the rest of the v3 surface.

v0.7.0 is the Audit & Stabilization Release and keeps API v4 unchanged (no
method, request shape or error code removed). It hardens the transport and
dispatch (AUD-005): JSON-RPC batches are capped at `MAX_BATCH_ITEMS = 64` and
every item is charged to the per-IP rate limiter; concurrent connections are
capped at `MAX_CONCURRENT_CONNECTIONS = 64`; request and TLS-handshake reads
have absolute deadlines (an over-deadline HTTP request receives HTTP 408); and
wallet-read/chain-info methods (`getinfo`, `getblockchaininfo`, `getbalance`,
`getwalletinfo`, `getwalletoutputs`, `gethistory`, `getsubaddresses`,
`getaddresses`, `watchonlybalance`, `watchonlyoutputs`) join `ADMIN_METHODS`
for mTLS gating when `require_mtls_for_admin` is enabled. v0.7.0 remains
testnet-only and has **not** undergone an external audit; the protocol surface
is frozen for v0.7.x ([PROTOCOL_FREEZE.md](PROTOCOL_FREEZE.md)).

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
| `createwatchwallet` | Installs a view-key-only watch wallet from a view secret and address (v0.6.0 API v4) |
| `banpeer` | Persists a peer ban and changes P2P admission policy (v0.6.0 API v4) |
| `getinfo`, `getblockchaininfo` | Chain/operator information exposed to the wallet control plane (v0.7.0 AUD-005) |
| `getbalance`, `getwalletinfo`, `getwalletoutputs`, `gethistory`, `getsubaddresses`, `getaddresses` | Wallet-read methods; gated when mTLS admin is configured (v0.7.0 AUD-005) |
| `watchonlybalance`, `watchonlyoutputs` | Watch-only wallet reads; gated when mTLS admin is configured (v0.7.0 AUD-005) |

The bearer token is not accepted in the URL/query string and is not logged.
Secrets/passwords belong in request bodies over TLS, never in command-line
flags. `watchonlyaddaddress`, `watchonlyoutputs`, `watchonlybalance`,
`watchonlysend` and `getpeerscores` are not in `ADMIN_METHODS`; they still
require the normal bearer token when one is configured, and `watchonlysend`
always fails.

## 3. API versioning and errors

The constants are `RPC_API_VERSION = 4` and `SUPPORTED_API_VERSIONS = &[4, 3]`
in `crates/kostacon-rpc/src/lib.rs`. Send `X-KoStacon-API-Version: 4` (or `3`) or include `"api_version": 4` (or
`3`) in the JSON body. Numbers and numeric strings are accepted. Omitting the
version means the current version, 4. The header and body are validated
independently; either may name any supported version. An unsupported header
value gets HTTP 400 with JSON-RPC code `-32600` before dispatch, so no method in
that HTTP request runs. An unsupported body value gets a JSON-RPC `-32600` error
for that request; in a batch, each item is checked separately and only the
offending items get the error. The server's message names the current version
and accepted list, for example: `unsupported API version '2'; this server
implements KoStacon RPC API version 4 (supported: [4, 3])`. v0.5.x servers
implement only version 3, so clients interoperating with them should send 3 (or
omit the version in their requests).

JSON-RPC errors follow standard codes: `-32700` parse error, `-32600` invalid
request/version, `-32601` method not found, `-32602` invalid params,
`-32000` server/core error. KoStacon-specific codes:

| Code | Meaning |
|------|---------|
| `-32001` | Unauthorized (bearer/mTLS/admin) or missing/not-found resource in some helpers |
| `-32029` | RPC rate limit exceeded (HTTP 429, `Retry-After`) |
| `-32012` | Wallet/backup failure (wrong password, checksum/format error, refused confirmation, restoring an invalid backup, missing watch-only wallet, refused watch-only spend) |
| `-32010` | Transaction validation failure (`CoreError::InvalidTransaction`); the message carries the reason |
| `-32013` | Block/consensus validation failure (`CoreError::InvalidBlock` / `Consensus`) |
| `-32000` | Server/core error; message carries the explicit reason (for `banpeer`, a missing P2P network) |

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
| `getblock` | `[height_or_hash, verbosity?]` (1 default; 0 raw hex, 1 summary, 2 full txs) or `{height, verbosity}` / `{hash, verbosity}` | Block summary/full JSON or hex. No plaintext amounts/addresses/keys |
| `getrawtransaction` | `[txid, verbose?]` (verbose default true) or `{txid, verbose}` | Transaction JSON (with `block_height`, `block_hash`, `confirmations`, `in_mempool`) or raw hex. Mempool txids are supported; unknown txids return `-32000` |
| `sendrawtransaction` | `[tx_or_hex]` | Fully validates, admits to mempool and relays; returns txid hex. Accepts a v3 transaction object (CLSAG `{c1,d,s[]}`, Bulletproofs fields) or hex-encoded raw JSON; rejects v2/legacy shapes. A key-image conflict is accepted only as an RBF replacement (§5.3.2) |
| `getmempoolinfo` / `getrawmempool` | `[]` | `{size, bytes, order, entries, txids}`; entries contain `txid`, `fee_tier`, `bytes`, `received_at`, `seq`; no amounts |
| `getinfo` / `getblockchaininfo` | `[]` | Node/chain/wallet/privacy/consensus summary (see below) |
| `getpeers` | `[]` | `{count, peers: [PeerInfo...]}` |
| `ping` | `[]` | `"pong"` |

`getinfo` includes `version` (`"0.7.0"`), `protocol_version` `"0.7.0"`,
`api_version` 4, `p2p_protocol_version` 3, `chain_id`, `height`, `blocks`,
`best_block_hash`,
`tip_difficulty_bits`, `next_difficulty_bits`, `engine`, `engine_pouw`,
mempool/peer counts, wallet encryption/KDF metadata, `finality_halt`,
`finality_halt_record`, privacy capabilities, and consensus parameters/current
subsidy/fee tiers. `privacy` reports the wallet's current `ring_size`, the
default 16, minimum 8 and maximum 32, the wallet decoy-policy description, and
`cover_traffic: {compiled, default, sent, skipped}`. Cover-traffic amount and
interval are node configuration, not RPC settings: the amount defaults to
`100_000_000` atomic (1 KST) via `--cover-traffic-amount-atomic` / config
`cover_traffic_amount_atomic` (0 skips every tick), the interval defaults to 60
seconds via `--cover-traffic-interval` / `cover_traffic_interval_secs`, and the
reserve stays `10 * MIN_FEE`. The `privacy.decoy_selection` string (also
returned by `getnetworkinfo`) is `wallet-driven calibrated gamma age law (method
of moments, >=256 outputs; fallback k=19.28 theta=1.0), ages
10..=max(10, height/10)+jitter(0..=32), uniform output per age bucket, real
inputs excluded`. Wallet balance is included in `getinfo` in this testnet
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
| `setringsize` | `[ring_size]` or `{ring_size}` | Sets wallet ring size `8..=32` for new transactions in this process; not written to the wallet file by this method. Returns `{ring_size, min_ring_size:8, max_ring_size:32, note}` |
| `encryptwallet` | `[password]` or string | Re-saves plaintext wallet as Argon2id v3 AES-256-GCM; switches service to encrypted persistence. Empty password rejected |
| `sendtransaction` / `sendtoaddress` | `{to, amount, fee?}` or `[to, amount, fee?]` | Builds private tx with current wallet ring size, submits, relays via Dandelion++; returns txid. `amount` in atomic units; optional fee >= MIN_FEE |
| `createtransaction` / `createrawtransaction` | same as send | Builds but does not submit; returns full transaction JSON |
| `gethistory` | `{format:"json"}` or `{format:"csv"}`; positional `[format]` | JSON records or CSV string; owner-only output history |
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

`getseed` field is `seed_hex` since v0.3.0. `encrypted_wallet` reflects the file,
not the backup password. On successful `getseed`, treat the response as a
bearer secret.

### 5.3.1 v0.5.0 UX additions (still present in API v4)

All additions are additive. Existing clients that do not call them are
unaffected. `help` now advertises `api_version: 4` and still lists the
`v3_ux_additions` array alongside the earlier method groups.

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

### 5.3.2 v0.7.0 additions (API v4)

All additions are additive. `help` now returns `api_version: 4`,
`p2p_protocol_version: 3` and a `v4_additions` array alongside the earlier
method groups.

**Watch-only wallet.** The node can hold one in-memory view-key-only wallet. It
scans the active chain and reports recognised outputs and balance but has no
spend key, cannot create key images and can never sign a transaction. Watch-only
state is **not persisted**: a restart removes it, and later calls that require an
existing watch-only wallet (`watchonlyaddaddress`, `watchonlyoutputs`,
`watchonlybalance`, `watchonlysend`) fail with `-32012` and `no watch-only
wallet; call createwatchwallet first` (after parameter/address validation).

| Method | Params | Result |
|--------|--------|--------|
| `createwatchwallet` | `{view_key, address}` or `[view_key, address]` | Admin + optional mTLS. Installs (replacing any previous) a view-key-only wallet. Returns `{created:true, can_spend:false, can_scan:true, address}`. The hex view key must be non-zero and match the address's ECDH view public key |
| `watchonlyaddaddress` | `{view_key, address}` or `[view_key, address]` | Adds another watched address with the view key that controls it. Requires an existing watch-only wallet. Returns `{added:true, address, can_spend:false}` |
| `watchonlyoutputs` | `[]` | Rescans the active chain. Returns `{outputs:[{txid, output_index, address_index, amount, height, coinbase, unlock_height, spent:null, commitment}], balance:{total, available, immature, spent:0}, next_height, can_spend:false}`; amounts are atomic units |
| `watchonlybalance` | `[]` | Rescans and returns `{total, available, immature, spent:0, can_spend:false}` |
| `watchonlysend` | named object with `to` (or `address`) and `amount` | **Always an error**; never builds or submits a transaction. A syntactically invalid/unknown destination is `-32602`; a missing watch-only wallet or the spend attempt is `-32012` |
| `getpeerscores` | `[]` | Array of peer reputation records sorted by `addr`: `{addr, score, events, banned_until, updated_at}`. Empty when no P2P network is attached |
| `banpeer` | `{address, seconds?}` (or `addr`) or `[address, seconds?]` | Admin + optional mTLS. Bans the address for `seconds` (default 3600; values are clamped to at least 1) and persists peer scores. Returns the peer record `{addr, score, events, banned_until, updated_at}`. `-32000` if the P2P network is not started; `-32602` if the address is missing |

View keys are hex-encoded 32-byte view secrets. In the built-in wallet every address index
has its own derived view key, so a subaddress generally needs its own
`view_key` (a key for the main address does not validate against a subaddress).
Missing parameters or wrong JSON types give `-32602`; invalid or mismatched
view keys/addresses reported by the watch-only wallet are `-32012`.

`watchonlyoutputs` and `watchonlybalance` rescan the active chain on every call.
An output is accepted only when ECDH recovery yields an `(amount, blinding)`
pair that opens the on-chain Pedersen commitment and the output's Bulletproof
verifies. Because a watch-only wallet has no key images, it cannot detect
spends: each output reports `spent:null`, the `spent` balance is 0, and every
recognised output is counted as total. `available`/`immature` follow the
output's unlock height (`height + 10`). These are owner surfaces:
`createwatchwallet` is admin/mTLS-gated, while `watchonlyaddaddress` and the
read methods are ordinary bearer-authenticated RPCs.

**`watchonlysend` refusal.** A watch-only wallet has no spend key, so a request
with a valid destination always fails with `-32012` and a message such as
`watch-only wallet has no spend key and cannot create transactions; use the
spending wallet or a hardware signer`. No transaction is created, admitted or
relayed, and the normal spending wallet is never consulted. The call still
fails before that point if the address is invalid (`-32602`) or no watch-only
wallet exists (`-32012`). The refusal message suggests a hardware signer, but
hardware-wallet support is **planned only** in v0.7.0: there is no
`HardwareSigner` implementation or device transport. See
[`docs/HARDWARE_WALLET.md`](HARDWARE_WALLET.md).

**Peer reputation.** `getpeerscores` returns the in-memory reputation table
(restored from the schema v4 `peer_scores` table at startup), including expired
records, sorted by address. The table starts new addresses at 100, caps scores
at 200, adds 1 for a valid message, subtracts 10 for a handshake failure and
subtracts 25 for a rate-limit excess; a score at or below 0 bans the address for
3600 seconds. `banpeer` sets the score to at most -25 and
sets `banned_until = now + max(seconds, 1)`. The scores are stored in the schema
v4 `peer_scores` table and loaded when the node attaches its network at startup.
A ban refuses new inbound connections from that address; it does not forcibly
close connections that are already open. See §8.1 of
[`docs/SPEC.md`](SPEC.md) for the P2P rate-limit defaults (200 messages/second,
burst 400 per connection).

**Mempool and RBF.** RBF is not a separate RPC method. `sendrawtransaction`
accepts a replacement only when exactly one pending transaction conflicts on key
images, the new transaction's key-image set is identical to that transaction's,
and its public `fee_tier` is strictly higher. Exact fees are hidden, so a higher
actual fee at the same or lower tier cannot replace. A successful replacement
returns the new txid, removes the old pending entry, and retains the old-to-new
txid mapping in the persisted mempool snapshot; a failed replacement leaves the
old entry intact. Pending transactions are persisted in schema v4 and restored
after restart (TTL default 3600 seconds, max 1024 transactions / 16 MiB);
expired, mined, invalid or conflicting snapshot entries are dropped on restore.

Implementation references for this section: handlers in
`crates/kostacon-node/src/rpc_backend.rs`; watch-only wallet in
`crates/kostacon-wallet/src/watch_only.rs`; peer scoring/banning in
`crates/kostacon-net/src/scoring.rs` and `network.rs`; RBF and snapshots in
`crates/kostacon-core/src/mempool.rs`; batch verifiers used by validation in
`crates/kostacon-crypto/src/batch.rs`.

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
| `getdiagnostics` | `[]` | Agent/version, health, chain (height/tip/known blocks/side tips/halt), storage (schema `"4"`, expected schema, integrity, prunable side branches), mempool, network stats/peers, wallet encryption metadata, privacy counters |
| `getnetworkinfo` | `[]` | Network stats, Dandelion config/epoch/counters, eclipse limits, transport, `p2p_protocol_version`, privacy (including `decoy_selection` and `cover_traffic` counters), peers. v0.7.0 network stats add `rate_limited_messages`, `peer_bans` and `banned_connections_rejected` |
| `getfinalityhalt` | `[]` | `{halted, finality_halt, record}`; also present in health/getinfo/diagnostics |
| `help` | `[]` | Method lists and API/protocol versions (`api_version: 4`, `p2p_protocol_version: 3`, including a `v4_additions` array) |

### 5.6 Health and readiness bodies

`GET /health` (never authenticated):

```json
{
  "status": "ok",
  "healthy": true,
  "agent": "kostacond/0.7.0",
  "version": "0.7.0",
  "protocol_version": "0.7.0",
  "api_version": 4,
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
  "storage_schema_version": "4",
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
$body = '{"jsonrpc":"2.0","id":1,"api_version":4,"method":"getblockcount","params":[]}'
curl.exe -s -X POST $url -H "Authorization: Bearer change-me" -H "Content-Type: application/json" -d $body
```

TLS (server CA and SAN must match):

```powershell
curl.exe -s --cacert rpc.crt -X POST https://127.0.0.1:18089/ `
  -H "Authorization: Bearer change-me" -H "Content-Type: application/json" `
  -d '{"jsonrpc":"2.0","id":1,"api_version":4,"method":"gethealth","params":[]}'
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
  `getseed`, export) and the watch-only owner methods (`watchonlyoutputs`,
  `watchonlybalance`), intended for the local owner/authorized admin. Watch-only
  state is in-memory only, and `watchonlysend` never creates a transaction.
* `scanoutputs` with only a view key returns `spent: null`; with the spend key
  it derives key images and spent state locally, but the caller has supplied
  the secrets over RPC.
* `getseed` and reset-halt require password/phrase confirmation; admin methods
  are gated by mTLS when configured. Bearer tokens, passwords and seeds must
  never be logged; the server does not include them in responses except the
  explicit `getseed`/backup result.
* `createwatchwallet` and `watchonlyaddaddress` accept view-key material over
  RPC (`createwatchwallet` is admin/mTLS-gated; the add and query methods are
  ordinary bearer-authenticated calls). `getpeerscores` and `banpeer` expose and
  change peer address reputation, not wallet data. Peer records are persisted in
  schema v4.
* The RPC server refuses to start with TLS configured if compiled without the
  `tls` feature and refuses empty auth tokens or `require_mtls_for_admin`
  without a TLS client CA.
