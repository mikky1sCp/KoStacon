# kostacon-wallet-gui - HTTP API reference (v0.5.1)

The GUI is served by a loopback-only Rust HTTP server. This document is the contract the
embedded SPA uses; every route below is implemented in `src/server.rs` and exercised by
`tests/gui_integration.rs`.

## Transport, authentication and envelopes

* **Base URL**: `http://127.0.0.1:<port>/` (the binary prints it). The server binds
  `127.0.0.1` only.
* **Host**: every request (static and API) must have exactly one `Host` header equal to
  `127.0.0.1:<port>` or `localhost:<port>`, otherwise `403 forbidden_host`.
* **Session token**: every `/api/*` request must send `X-Kostacon-Token: <token>`. The token is
  a fresh 256-bit random value per process, injected into the SPA shell as
  `<meta name="kostacon-token" content="...">`. Missing, wrong, empty, duplicated or
  query-string-only tokens get `401 unauthorized`. Compare is constant-time. The token is never
  placed in URLs, cookies, logs or the printed `URL:` line.
* **CSRF**: state-changing requests (`POST`, `PUT`, `PATCH`, `DELETE`) that carry an `Origin`
  header must name this server (`http://127.0.0.1:<port>` or `http://localhost:<port>`).
  An absent `Origin` is allowed. Multiple `Origin` headers, `Origin: null` or any foreign
  origin get `403 forbidden_origin`.
* **Bodies**: JSON requests should send `Content-Type: application/json` (a `; charset=utf-8`
  suffix is fine). A non-empty body with another media type gets `415 unsupported_media_type`.
  An empty body is treated as `{}` (so `POST /api/wallets/lock` needs no body).
* **Size limits**: request body ≤ 2,097,152 bytes (`413 payload_too_large`), request line
  ≤ 8 KiB, each header line ≤ 8 KiB, total headers ≤ 32 KiB, ≤ 100 headers. Chunked /
  `Transfer-Encoding` bodies and HTTP versions other than 1.0/1.1 are rejected (501 / 505).
* **Connection model**: one request per connection; responses send `Connection: close`. No
  keep-alive, no WebSocket, no streaming.
* **No CORS**: no `Access-Control-*` headers are emitted and `OPTIONS` is not granted.

### Success envelope

```json
{ "ok": true, "data": { } }
```

`GET /api/state` puts the state object directly in `data`. Every other endpoint that returns
state nests it under its own `data.state`.

### Error envelope

```json
{
  "ok": false,
  "error": {
    "code": "insufficient_funds",
    "message": "insufficient spendable balance for this amount",
    "field": "amount",
    "hint": "Coins mined locally need 10 blocks to mature. On a local devnet send yourself test coins with 'kostacon-devnet faucet <your address>', then wait for the next block."
  }
}
```

`field` is present only when the failure maps to one form input. `message` is English and
human-readable; `code` is stable for frontend localization. `hint` (optional, v0.5.1) is a
concrete next step derived from the shared humanize mapping for connection refused, RPC
token rejection, wrong password, invalid address, insufficient funds and devnet errors. No
stack traces, secrets or server internals are included.

### Status codes used

| Status | When |
| --- | --- |
| 200 | Success (also `POST /api/node/test` when the node is unreachable — see `reachable:false`) |
| 400 | Validation / malformed input / wrong confirmation phrase / bad backup / bad contacts JSON |
| 401 | Missing or invalid session token; invalid wallet/backup/current password; wallet locked |
| 403 | Bad `Host`; foreign `Origin` on a state-changing request |
| 404 | Unknown path, unknown wallet, unknown contact |
| 405 | Known path, wrong HTTP method (with `Allow`) |
| 408 | Request read timeout |
| 409 | Wallet already exists; no active wallet / no wallet exists; duplicate contact address |
| 413 | Body exceeds 2 MiB |
| 415 | Non-empty body without `application/json` |
| 431 | Request line / header limits exceeded |
| 500 | Internal I/O or serialization error |
| 501 | Transfer-Encoding (chunked) request body |
| 502 | Node/chain error while talking to JSON-RPC |
| 503 | More than 64 concurrent connections |
| 505 | HTTP version other than 1.0/1.1 |

### Response headers (all responses, including static assets)

```
Content-Security-Policy: default-src 'self'; script-src 'self' 'unsafe-inline'; style-src 'self' 'unsafe-inline'; img-src 'self' data:; connect-src 'self'; frame-ancestors 'none'; base-uri 'none'
X-Content-Type-Options: nosniff
Referrer-Policy: no-referrer
Cache-Control: no-store
X-Frame-Options: DENY
Cross-Origin-Resource-Policy: same-origin
Cross-Origin-Opener-Policy: same-origin
Permissions-Policy: camera=(), microphone=(), geolocation=()
Connection: close
```

MIME types: HTML `text/html; charset=utf-8`, CSS `text/css; charset=utf-8`, JS
`text/javascript; charset=utf-8`, JSON `application/json; charset=utf-8`, SVG
`image/svg+xml; charset=utf-8`.

## State object

Returned by `GET /api/state` (as `data`) and nested as `state` elsewhere.

```json
{
  "version": "0.5.1",
  "core_version": "0.5.1",
  "protocol": { "network": "testnet", "wallet_format": "kostacon-wallet-v3", "rpc_api": 3 },
  "wallets": [
    {
      "name": "main", "created_at": 1760000000, "restore_height": 0,
      "has_mnemonic": true, "encrypted": true, "address_count": 1,
      "network": "testnet", "is_default": true, "is_active": true, "unlocked": true
    }
  ],
  "settings": {
    "default_wallet": "main", "node_url": "http://127.0.0.1:18081",
    "theme": "dark", "language": "en", "autolock_secs": 300, "color": true
  },
  "unlocked": true,
  "locked": false,
  "active_wallet": "main",
  "current_wallet": "main",
  "node": { "url": "http://127.0.0.1:18081", "overridden": false, "has_token": false },
  "autolock_remaining_secs": 247,
  "confirm_phrases": { "send": "SEND", "seed": "SHOW SEED" },
  "seed_warning": "The seed phrase and hex seed are bearer secrets: …",
  "max_body_bytes": 2097152
}
```

Notes:

* `active_wallet` is `null` while locked; `current_wallet` then names the default wallet (or
  `null` when no wallet exists). Wallet summaries mark `unlocked`/`is_active` only for the
  active session.
* `node.url` is the **effective** node client URL: a `--node` override wins over
  `settings.node_url` (`node.overridden == true`). Changing `settings.node_url` while an
  override is active persists the setting for future runs but keeps serving the override.
* `autolock_remaining_secs` is measured from server-side last activity; `null` when locked or
  when `autolock_secs == 0`.
* `max_body_bytes` is the enforced request-body limit.
* `seed_warning` and `confirm_phrases` mirror the core constants so the UI never hardcodes
  them.

### Shared record shapes

`HistoryRecord` (one per owned output; transaction ids are 64 lowercase hex chars):

```json
{
  "txid": "…64 hex…", "output_index": 0, "address_index": 0,
  "kind": "coinbase", "amount_atomic": 5000000000, "amount_kst": "50",
  "height": 1, "unlock_height": 11, "spent": false, "key_image": "…or null…"
}
```

`AddressInfo`: `{ "index": 0, "address": "kst1…", "major": 0, "minor": 0,
"is_subaddress": false, "is_current": true }`.

`Contact`: `{ "id": 1, "name": "Alice", "address": "kst1…", "note": "…", "created_at": 1760000000 }`.

`Balance`: `{ "total", "available", "immature", "spent", "total_kst", "available_kst",
"immature_kst", "spent_kst" }` — atomics are JSON integers, `*_kst` are canonical decimal KST
strings (computed server-side so JS never does 64-bit math).

## Endpoints

### Static SPA

| Method | Path | Response |
| --- | --- | --- |
| GET | `/` or `/index.html` | HTML shell with the session token injected into `<meta name="kostacon-token">`. `Cache-Control: no-store` etc. as above. No token required, but Host must match. |
| GET | `/app.css`, `/app.js`, `/favicon.svg` | Embedded assets with their MIME types. |
| any other | anything else | `404 not_found` JSON error. Only these fixed in-memory routes exist; there is no path-to-disk mapping. Non-GET on static routes → `405 method_not_allowed` + `Allow: GET`. |

### State / auto-lock / sync

| Method | Path | Body | `data` |
| --- | --- | --- | --- |
| GET | `/api/state` | — | state object (also applies `expire_if_idle` before snapshotting) |
| GET, POST | `/api/tick` | `{}` | `{ "state": … }` — applies the idle timer only; never refreshes activity and never touches the node |
| POST | `/api/sync` | `{}` | `{ "height", "balance": Balance, "history": [HistoryRecord], "state" }` — syncs through `WalletManager::sync` |
| GET | `/api/balance` | — | `{ "height", "balance", "state" }` (syncs) |
| GET | `/api/history` | — | `{ "height", "history", "state" }` (syncs) |
| POST | `/api/rescan` | `{ "from_height"?: u64 }` (default 0) | `{ "from_height", "height", "balance", "history", "state" }` |

All of these require an unlocked wallet except `/api/state`/`/api/tick`, which return the
locked snapshot (`401 locked` when a wallet exists but is locked, `409 no_active_wallet` when
no wallet exists at all).

### Addresses

| Method | Path | Body | `data` |
| --- | --- | --- | --- |
| GET | `/api/addresses` | — | `{ "addresses": [AddressInfo], "current": AddressInfo \| null, "state" }` |
| GET | `/api/address/current` | — | `{ "address": AddressInfo, "state" }` |
| POST | `/api/address/new` | `{}` | `{ "address": AddressInfo, "addresses": [AddressInfo], "state" }` — allocates and persists the next deterministic subaddress |

Requires an unlocked wallet (`401 locked`).

### Send

`POST /api/send/validate`

Request (amounts/fees are decimal KST **strings**, max 8 fractional digits; fee optional,
defaults to the core base fee 0.01 KST):

```json
{ "address": "kst1…", "amount": "1.25", "fee": "0.02" }
```

Success `data`:

```json
{
  "valid": true,
  "quote": {
    "address": "kst1…", "amount_atomic": 125000000, "amount_kst": "1.25",
    "fee_atomic": 2000000, "fee_kst": "0.02",
    "total_atomic": 127000000, "total_kst": "1.27",
    "available_atomic": 5000000000, "available_kst": "50"
  },
  "state": { }
}
```

This endpoint never broadcasts. Field errors use `field`: `address`, `amount`, `fee`.
Representative codes: `invalid_address`, `invalid_amount`, `amount_zero`, `below_dust`,
`amount_overflow`, `fee_too_low`, `insufficient_funds`. A node failure is `502 chain_error`.

`POST /api/send`

```json
{ "address": "kst1…", "amount": "1.25", "fee": "0.02", "confirm": "SEND" }
```

* `confirm` must equal `SEND` (trimmed); every other value gets
  `400 confirmation_required` with `field: "confirm"` and no RPC call is made.
* Success `data`: `{ "receipt": { "txid": "…64 hex…", "recipient": "kst1…",
  "amount_atomic", "fee_atomic", "built_at_height", "status": "submitted", "amount_kst",
  "fee_kst", "total_kst" }, "state": … }`.
* Field validation is the same as `/api/send/validate`. `WalletManager::send_transaction`
  re-syncs and re-validates with wallet-core before building/broadcasting the transaction.

### Wallets and sessions

| Method | Path | Request | `data` |
| --- | --- | --- | --- |
| POST | `/api/wallets/create` | `{ "name", "password" }` | `{ "wallet": WalletSummary, "state" }`. Name: 1–32 chars `[A-Za-z0-9_-]`; password must satisfy `validate_new_password`. Creates a fresh 24-word BIP39 wallet, unlocks it and makes it default. Errors: `invalid_wallet_name` (field `name`), `password_*` (field `password`), `409 wallet_already_exists` (field `name`). |
| POST | `/api/wallets/restore` | `{ "name", "phrase", "password", "passphrase"?, "start_height"?, "gap"? }` | `{ "wallet", "state" }`. Defaults: passphrase `""`, start_height `0`, gap `20` (max `500`). `phrase` is validated by core BIP39 (error field is `mnemonic`); `gap` out of range → `invalid_gap` (field `gap`). |
| POST | `/api/wallets/import` | `{ "name", "backup", "backup_password", "password" }` | `{ "wallet", "state" }`. `backup` is the `.kbackup` file **contents as a string**. The backup is verified/decrypted before anything is written. `400 invalid_backup` (field `backup`) for malformed/tampered data; `400 invalid_password` (field `backup_password`) for a wrong backup password; `409 wallet_already_exists` (field `name`). |
| POST | `/api/wallets/unlock` | `{ "name"?, "password" }` | `{ "wallet", "state" }`. Without `name` the current/default wallet is used. `401 invalid_password` (field `password`), `404 wallet_not_found`, `409 no_wallet` (field `name`) if nothing exists. Unlocking also sets the default wallet (core behavior). |
| POST | `/api/wallets/lock` | `{}` | `{ "locked": true, "was_unlocked": bool, "state" }`. Always succeeds; safe to call when already locked. |
| POST | `/api/wallets/remove` | `{ "name", "password", "confirm": true }` or `"confirm": "REMOVE"` | `{ "removed": name, "state" }`. `confirm` must be boolean `true` or the exact string `REMOVE`, otherwise `400 confirmation_required` (field `confirm`). Wrong password `401 invalid_password` (field `password`). Permanently deletes the wallet directory (wallet file, meta, contacts). |
| POST | `/api/wallets/default` | `{ "name" }` | `{ "default_wallet": name, "state" }` — sets default without unlocking; `404 wallet_not_found` if absent. |

`WalletSummary` fields: `name`, `created_at`, `restore_height`, `has_mnemonic`, `encrypted`,
`address_count`, `network`, `is_default`, `is_active`, `unlocked`.

### Local devnet (v0.5.1 onboarding)

These endpoints require the normal session token and Host/Origin checks, and
operate on the default devnet directory (`$KOSTACON_HOME/devnet` or
`~/.kostacon/devnet`). They are intended for the onboarding flow and local
test coins only; the devnet wallet password is a public throwaway value.

| Method | Path | Body | `data` |
| --- | --- | --- | --- |
| GET | `/api/devnet/status` | - | `{ "configured": bool, "running": bool, "dir": path, ... }`; includes `rpc_url`, `p2p_addr`, `address`, `wallet_name`, `height` when configured. Does not start anything. |
| POST | `/api/devnet/up` | `{}` or `{ "address"?: "kst1..." }` | `{ "dir", "rpc_url", "p2p_addr", "pid", "height", "blocks_mined", "address", "already_running", "node_overridden" }`. Starts the loopback node + devnet wallet and mines 20 blocks (or to `address`). If the node URL was not overridden by `--node`, saves the devnet RPC URL as the wallet settings node URL and updates the in-process client. `502 devnet_error` on failure. |
| POST | `/api/devnet/faucet` | `{ "address"?: "kst1...", "amount"?: "10" }` | `{ "to", "amount_atomic", "amount_kst", "txid", "block_height", "faucet_address", "faucet_available_kst" }`. Defaults to the active wallet's current address and 10 KST. Sends test KST and mines 10 confirmation blocks. `502 devnet_error` on failure. |

`GET` on the POST routes returns `405` with `Allow`; other methods are
rejected by the same method router as every API path.

### Passwords, seed and backup

* `POST /api/password/strength` — request `{ "password" }`. `data`: `{ "score": 0..4, "label":
  "weak"|"fair"|"good"|"strong", "feedback": [..], "valid": bool, "error": null | { "code",
  "message", "field" } }`. `valid/error` come from `validate_new_password`; the endpoint is
  advisory and stores nothing. Password fields are never logged.
* `POST /api/password/change` — request `{ "current_password", "new_password" }`. `data`:
  `{ "changed": true, "state" }`. New password policy errors: `400 password_*` with
  `field: "new_password"`. Wrong current password: `401 invalid_password` with
  `field: "current_password"`. The new password re-encrypts the wallet file (Argon2id +
  AES-256-GCM via core).
* `POST /api/seed/export` — request `{ "password", "confirm": "SHOW SEED" }`. `data`:
  `{ "wallet", "mnemonic": "24 words" | null, "seed_hex": "64 hex", "restore_height",
  "has_mnemonic", "encrypted_wallet", "warning" }`. The confirmation phrase is checked first:
  anything else → `400 confirmation_required` (field `confirm`). Wrong password → `401
  invalid_password` (field `password`). Locked → `401 locked`. The handler copies core's
  zeroizing buffers into temporary `Zeroizing<String>` values for this one response; it does
  not store, cache, log or persist them, and `Cache-Control: no-store` is forced. Clients must
  not put these values in URLs or browser storage.
* `POST /api/backup/export` — request `{ "backup_password" }`. `data`: `{ "backup": "<pretty
  backup JSON string>", "filename": "kostacon-backup-<wallet>-<unix>.kbackup", "wallet" }`.
  Empty password → `400 password_required` (field `backup_password`). The backup has its own
  passphrase and never embeds the wallet session password or mnemonic in clear.

### Receive QR / payment URI

`GET /api/qr` — either:

* `?uri=<percent-encoded kostacon: URI>` (validated by `PaymentUri::parse`), **or**
* `?address=<addr>&amount=<KST>&label=<text>&message=<text>` (only `address` is required;
  label ≤ 100 chars, message ≤ 500; control characters rejected). Mixing `uri` with any of
  the other parameters is rejected.

Success `data`:

```json
{
  "uri": "kostacon:kst1…?amount=1.25&token=kst&label=…&message=…",
  "size": 33,
  "version": 4,
  "modules": [[0,1,…],[…]],
  "payment": {
    "address": "kst1…", "amount_atomic": 125000000, "amount_kst": "1.25",
    "token": "kst", "label": "…", "message": "…"
  }
}
```

`size` is the module count per side (QR versions 1–40; 21..177); `modules` is a `size × size`
array of `0`/`1` (0 light, 1 dark) **without** quiet zone — renderers add the 4-module quiet
zone. `version` is the QR version. Everything is generated locally by `core::QrCode`; no
external service is used. Errors: `invalid_query` (unknown/duplicate/mixed parameters),
`address_required`, `invalid_address`, `invalid_amount`, `invalid_label`, `invalid_message`,
`invalid_uri`, `qr_error` (payload too long for a QR).

### Address book

Contacts are stored per wallet (the current/default wallet) and are readable even while the
wallet is locked. Adding/editing a duplicate address is rejected. Import validates the whole
document before mutating.

| Method | Path | Request | `data` |
| --- | --- | --- | --- |
| GET | `/api/contacts` | — | `{ "contacts": [Contact], "wallet": "name" }` |
| POST | `/api/contacts/add` | `{ "name", "address", "note"? }` | `{ "contact": Contact, "contacts": [Contact] }` |
| POST | `/api/contacts/edit` | `{ "id", "name", "address", "note"? }` | `{ "contact": Contact, "contacts": [Contact] }` |
| POST | `/api/contacts/remove` | `{ "id" }` | `{ "removed": Contact, "contacts": [Contact] }` |
| POST | `/api/contacts/import` | `{ "json": "<contacts JSON string>", "mode"?: "merge" \| "replace" }` (boolean `replace` accepted as an alias when `mode` is absent) | `{ "report": { "imported", "skipped" }, "contacts": [Contact] }` |
| GET | `/api/contacts/export` | — | `{ "json": "<pretty JSON string>", "filename": "kostacon-contacts-<wallet>.json" }` |

Contact error mapping: `invalid_name`/`name_required`/`invalid_note` (fields `name`/`note`),
`invalid_address` (field `address`), `409 contact_exists` (field `address`),
`404 contact_not_found` (field `id`), `400 invalid_contacts` (field `json` for import JSON).
`409 no_active_wallet` if no wallet exists.

### Settings

`GET /api/settings` → `{ "settings": {...}, "state": {...} }`.

`PATCH /api/settings` (or `POST /api/settings`) with any non-empty subset of:

```json
{ "node_url": "http://127.0.0.1:18081", "theme": "dark|light",
  "language": "en|ru", "autolock_secs": 300, "color": true }
```

`data`: `{ "settings": {...}, "state": {...} }`. Validation is strict and field-specific:
unknown keys are rejected (not silently ignored) — `400 unknown_field` (field = key), empty
object → `empty_patch`, `invalid_theme` (field `theme`), `invalid_language` (field
`language`), `invalid_autolock`/`invalid_type` (field `autolock_secs`, range 0..=86400),
`invalid_node_url` (field `node_url`; must be http/https, no credentials), `invalid_type`
(field `color`). `default_wallet` is **not** patchable here (use `/api/wallets/default`).

Notes: changing `autolock_secs`/`theme`/`language`/`color` persists `settings.json` through
wallet-core. When no `--node` override is active, changing `node_url` builds and swaps a new
`RpcChainClient`; with an override active the setting is stored for the next run and the
override keeps serving.

### Node diagnostics

`POST /api/node/test` (body `{}` or empty) → always HTTP 200 with
`{ "reachable": bool, "url": "<effective node URL>", "height": number|null, "info": {...}?,
"error": "…"? }`. For RPC clients it calls `getinfo` and `getblockcount`; an unreachable node
yields `reachable: false` plus `error` (never a 5xx, so the Settings screen can show it
inline). The node bearer token is never returned; only `has_token` appears in state.

### i18n

`GET /api/i18n?language=en|ru` → `data: { "language": "en"|"ru", "messages": { "<dotted
key>": "<text>", … } }`. Catalogs come from `kostacon_wallet_core::i18n::catalog` (parsed from
the embedded core FTL files) and are cached in memory per language after first use. Without
`language`, the saved `settings.language` is used. Unsupported codes → `400 invalid_language`
(field `language`). FTL identifiers have hyphens normalized to dots (`nav-dashboard` →
`nav.dashboard`); underscores are preserved.

### Security and request errors (non-JSON failures)

All of these are returned as the standard error envelope, including on static routes:

* `401 unauthorized` — missing/invalid/duplicate token or token only in query.
* `403 forbidden_host` — Host is not exactly `127.0.0.1:<port>` / `localhost:<port>`.
* `403 forbidden_origin` — foreign/`null`/duplicate `Origin` on POST/PUT/PATCH/DELETE.
* `405 method_not_allowed` — includes `Allow` header.
* `413 payload_too_large` — declared `Content-Length` > 2 MiB (rejected before the body is read).
* `431 request_line_too_long` / `headers_too_large` / `too_many_headers`.
* `505 unsupported_http_version`, `501 unsupported_transfer_encoding`,
  `400 incomplete_body` / `bad_request`.
* `408 request_timeout` if a client stalls mid-request.
* `503 busy` beyond 64 concurrent connections.

## Frontend ↔ API notes

* The SPA identifies the token from the bootstrap meta tag and sends it only as a header.
  It never constructs API URLs with secrets, never uses `innerHTML` with unescaped server or
  user text, and never stores seed/passwords/backup passwords in browser storage.
* After every mutation the SPA replaces its view state from the returned `state` object, so
  server-side auto-lock and wallet switching are reflected immediately.
* The SPA polls `POST /api/tick` every 5 s while unlocked; when it reports `unlocked:false` all
  sensitive in-memory form values and seed results are dropped and the lock screen is shown.
