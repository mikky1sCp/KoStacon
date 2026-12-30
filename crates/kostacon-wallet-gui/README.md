# kostacon-wallet-gui — KoStacon Wallet GUI (v0.5.1)

A complete, functional **local web GUI (loopback)** for the KoStacon Wallet, built directly on
`kostacon-wallet-core`. It is the v0.5.1 GUI layer: a desktop-style wallet UI served from a
Rust `std::net` HTTP server bound to `127.0.0.1` only, opened in the system browser.

> **Why a browser and not a native window?**
> The requested native toolkits (egui / Tauri / Leptos) are **not available in the offline
> build cache** and cannot be downloaded in this environment. No web framework is cached
> either. The GUI is therefore implemented as a self-contained loopback HTTP server +
> embedded single-page application. It is explicitly called a *local web GUI (loopback)*
> everywhere — it is not egui and does not pretend to be. Everything (key derivation,
> transaction building, signing, address book, settings) still happens in-process through
> `kostacon-wallet-core`; the browser is only the presentation layer.

## Run

```powershell
# from the workspace root, offline
$env:CARGO_NET_OFFLINE='true'
cargo run --offline -p kostacon-wallet-gui -- --home C:\temp\kostacon-demo --node http://127.0.0.1:18081 --port 0 --no-open
```

The binary prints the URL on stdout:

```
KoStacon Wallet 0.5.1 — local web GUI (loopback only)
URL: http://127.0.0.1:<ephemeral-port>/
...
```

Open the `URL:` line in a browser. Without `--no-open` the binary asks the OS to open the
default browser (best effort, failures ignored). The printed URL never contains the session
token or any secret.

### CLI

| Option | Meaning |
| --- | --- |
| `--home <DIR>` | Wallet data directory. Default: `$KOSTACON_HOME`, else `~/.kostacon`. |
| `--node <URL>` | One-run override of the node JSON-RPC URL. **Not** persisted to settings. |
| `--rpc-token <TOKEN>` | Bearer token for the node RPC. Falls back to `$KOSTACON_RPC_TOKEN`. Never persisted/logged. |
| `--port <u16>` | Loopback TCP port. `0` (default) picks an ephemeral port. |
| `--no-open` | Do not launch the system browser. |
| `--help`, `-h` | Usage. |
| `--version`, `-V` | Version. |

Both `--flag value` and `--flag=value` spellings are accepted. Unknown arguments and bad
port values exit with status 2.

### For screenshots

```powershell
# A funded demo requires a node with coins for the wallet, or use the offline state:
cargo run --offline -p kostacon-wallet-gui -- --home C:\temp\kostacon-shot --port 0 --no-open
```

Copy the printed `URL:` into the screenshot browser. To capture populated screens, run a
node and pass `--node http://127.0.0.1:<rpc-port>` (or set the node URL in Settings), restore a
funded seed phrase through the onboarding screen, and use Refresh on the Dashboard. With no
node reachable the Dashboard shows its offline warning, which is also a valid state to show.

## What is implemented

All features work end-to-end against `WalletManager` / `RpcChainClient`; there are no mocked
API responses in the SPA.

* **Onboarding** - create wallet (24-word BIP39 mnemonic generated locally), restore from a
  seed phrase (optional BIP39 passphrase, start height; default address gap 20), import an
  encrypted `.kbackup`. Password strength meter comes from `core::password_strength` via a
  local API call. New wallets must reveal the seed with the wallet password **and** the
  literal phrase `SHOW SEED`, see all 24 words, and tick an explicit "I saved the seed phrase"
  confirmation before the dashboard opens. The pending-backup flag (wallet name only, never
  the seed) lives in `sessionStorage` so a reload cannot skip the gate accidentally.
* **Local devnet onboarding (v0.5.1)** - the welcome screen probes `/api/node/test`; when the
  node is unreachable it offers a one-click **Start local devnet** card (`POST /api/devnet/up`).
  If the user starts the devnet there, `POST /api/devnet/faucet` automatically sends 10 test
  KST after wallet create/restore/import. `GET /api/devnet/status` reports configured/running
  state. See `API.md`.
* **Human-readable errors (v0.5.1)** - error responses can carry an `error.hint` next step
  (from `kostacon_wallet_core::humanize`); the SPA appends it to localized errors.
* **Lock screen** — wallet selector when several wallets exist, password unlock, auto-lock
  notice, link to create/restore. Auto-lock is enforced by the server (`expire_if_idle`), the
  SPA polls `POST /api/tick` every 5 seconds and drops all sensitive UI state when locked.
* **Dashboard** — total / available / immature / spent balance, chain height, node status,
  sync spinner, offline warning with retry, recent transactions, quick actions.
* **Send** — recipient (or contact quick-pick), paste `kostacon:` URI → Apply (validated by
  `PaymentUri`), amount, optional fee, server-side validation quote, review step, explicit
  `SEND` confirmation, success panel with txid.
* **Receive** — current address, locally generated QR (canvas drawn from the core QR matrix
  with a 4-module quiet zone), optional amount → regenerated payment URI/QR, copy buttons
  guarded by a warning dialog, new subaddress.
* **History** — filter all/received/coinbase/spent, table with type, amount, height, address
  index, status (confirmed / immature / spent), txid, client-side CSV and JSON export.
* **Subaddresses** — table with current marker, create, copy.
* **Contacts** — add/edit/remove, file or textarea import, merge/replace mode, JSON export.
* **Settings** — node URL + Test connection, theme (dark/light, persisted via core), language
  (EN/RU, catalog from the core FTL files), auto-lock seconds, colour flag, change password
  (with strength meter), lock now, reset interface preferences, danger-zone seed export and
  encrypted backup export (downloads `.kbackup`).
* **Help** — about, version/protocol, security rules, shortcuts, testnet notice, clear
  clipboard.
* **Themes and languages** — CSS-variable dark/light themes; every visible label comes from
  the `en`/`ru` catalogs returned by `GET /api/i18n`. A unit test verifies every literal key
  used by the HTML/JS exists in both catalogs.
* **Persistent testnet banner** and local-only footer on every screen. No external fonts,
  images, CDNs, links or telemetry.

### Explicit non-goals / limitations

* **Remove wallet is API-only.** `POST /api/wallets/remove` is implemented and tested, but the
  SPA does not surface it because the shipped core catalogs have no strings for a remove-wallet
  flow, and the GUI does not invent translations outside the core FTL files.
* **Address gap and send "note"** are not exposed in the SPA (gap uses the core default 20;
  wallet-core's `send_transaction` has no note parameter, so the UI does not pretend to store
  one).
* **HTTPS node URLs**: `RpcChainClient::new` is used without a CA certificate path, so an
  `https://` node reports the core's "HTTPS requires a CA certificate path" error. Use
  `http://` for the local node. Extending `GuiConfig`/settings with a CA bundle would be a
  small follow-up in this crate (the binary itself does not need it for testnet use).
* **Browser auto-open** is best effort only. If it fails, open the printed URL manually.
* **HTTP server scope**: one request per connection, `Connection: close`, no keep-alive, no
  chunked request bodies (rejected with 501), 2 MiB body limit. This is intentional for a
  loopback UI.
* **Session lifetime**: the session token is fresh per process. After restarting the binary
  the old tab's token is invalid; reload the new printed URL.
* Data directory / wallet files are not encrypted by the GUI beyond what wallet-core does
  (Argon2id + AES-256-GCM wallet files v3).

## Security model

1. **Loopback only** — `TcpListener::bind(("127.0.0.1", port))`. No other interface is exposed.
2. **256-bit session token** — 32 bytes from `rand::rngs::OsRng`, hex encoded. It is held in
   memory, injected only into the served HTML bootstrap
   `<meta name="kostacon-token" content="...">`, and required in the `X-Kostacon-Token` header
   on every `/api/*` request. Compared with `core::constant_time_eq`. It is not put in URLs,
   cookies, logs or the printed output.
3. **Host allow-list (DNS rebinding)** — every request must carry exactly one `Host` header
   equal to `127.0.0.1:<port>` or `localhost:<port>` (case-insensitive hostname), otherwise
   `403 forbidden_host`. This applies to static assets too. Multiple `Host` headers are
   rejected.
4. **Origin check (CSRF)** — state-changing API requests (`POST`/`PUT`/`PATCH`/`DELETE`) with
   an `Origin` header must match `http://127.0.0.1:<port>` or `http://localhost:<port>`.
   An absent `Origin` is allowed (non-browser clients; they still need the token header).
   `Origin: null`, foreign origins and duplicated Origin headers get `403 forbidden_origin`.
5. **No CORS** — no `Access-Control-*` headers are ever emitted; `OPTIONS` is not granted.
6. **Response headers on everything** (including static assets):
   `Content-Security-Policy: default-src 'self'; script-src 'self' 'unsafe-inline'; style-src 'self' 'unsafe-inline'; img-src 'self' data:; connect-src 'self'; frame-ancestors 'none'; base-uri 'none'`,
   `X-Content-Type-Options: nosniff`, `Referrer-Policy: no-referrer`, `X-Frame-Options: DENY`,
   `Cache-Control: no-store`, `Cross-Origin-Resource-Policy: same-origin`,
   `Cross-Origin-Opener-Policy: same-origin`, `Permissions-Policy`.
   Handlers cannot override reserved headers.
7. **No static file serving** — only four fixed in-memory routes (`/`, `/index.html`,
   `/app.css`, `/app.js`, `/favicon.svg`). There is no path-to-disk mapping, so traversal
   requests simply 404.
8. **Strict parsing** — request line ≤ 8 KiB, header line ≤ 8 KiB, header total ≤ 32 KiB,
   ≤ 100 headers, body ≤ 2 MiB; `Content-Length` is validated (conflicts and non-digits
   rejected) and `Transfer-Encoding` is rejected. Malformed input produces structured JSON
   errors with proper statuses (400/401/403/404/405/408/409/413/415/431/501/502/505, etc.).
9. **No secrets in logs or persistence** — the crate does no logging. Passwords, mnemonics,
   hex seeds and backup passwords stay in memory for the request/connection lifetime. The
   seed export handler copies core's zeroizing buffers into temporary `Zeroizing<String>`s;
   the SPA keeps seed-export results only in a JS variable in memory, never in
   `localStorage`, `sessionStorage`, URLs or the DOM attribute tree. Clipboard writes only
   happen after an explicit warning dialog; seed copy requires that extra confirmation.
10. **Auto-lock** — every manager lock in the API runs `expire_if_idle()` first; `POST
    /api/tick` performs only that check plus a state snapshot and never counts as activity.
    The frontend polling tick cannot keep a session alive. Seed/password operations also
    re-verify the password (and explicit confirmation phrase) in wallet-core.
11. **Bounded resources** — thread per connection with socket read/write timeouts, at most 64
    concurrent connections (503 + JSON beyond that). `Drop for GuiServer` stops the accept
    loop, wakes it via a self-connection and joins worker threads.

`#![forbid(unsafe_code)]` is set in both the library and binary.

## API

See [`API.md`](API.md) for the complete endpoint list, request/response shapes, status codes
and the state object. All mutations are synchronous and return the fresh state; the SPA is
driven entirely by those responses (no incremental client-side wallet model).

## Code layout

```
crates/kostacon-wallet-gui/
├── Cargo.toml
├── README.md
├── API.md
├── src/
│   ├── lib.rs            public exports: GuiConfig, GuiServer, open_in_browser; forbid(unsafe_code)
│   ├── main.rs           CLI parsing, startup, browser launch
│   ├── guard.rs          OsRng session token, constant-time compare, Host/Origin checks
│   ├── http.rs           bounded HTTP/1.1 parser/writer, security headers, MIME types
│   ├── server.rs         GuiServer, routing, API handlers, catalogs, state snapshots
│   ├── server/tests.rs   unit tests for gate, parser, QR validation, assets/i18n keys
│   └── assets/
│       ├── index.html    SPA shell with {{KOSTACON_TOKEN}} bootstrap meta
│       ├── app.css       dark/light variable themes, responsive layout (~1000 lines)
│       ├── app.js        SPA: onboarding, lock, dashboard, send/receive/history/…, modals
│       └── favicon.svg   inline asset served at /favicon.svg
└── tests/
    └── gui_integration.rs   real server + MemoryRpcServer end-to-end tests
```

## API summary

| Method | Path | Purpose |
| --- | --- | --- |
| GET | `/` , `/index.html` | SPA HTML with session token injected |
| GET | `/app.css`, `/app.js`, `/favicon.svg` | Embedded assets (no token required, Host-checked) |
| GET | `/api/state` | Wallet list, settings, lock status, effective node, auto-lock countdown |
| GET/POST | `/api/tick` | Apply the idle auto-lock timer, return state |
| POST | `/api/sync` | Sync node → height, balance, history, state |
| GET | `/api/balance`, `/api/history` | Sync and return balance/history |
| POST | `/api/rescan` | Rescan from `from_height` (default 0) |
| GET | `/api/addresses`, `/api/address/current` | Address list / current |
| POST | `/api/address/new` | Allocate the next deterministic subaddress |
| POST | `/api/send/validate` | Server-side quote / field validation (no broadcast) |
| POST | `/api/send` | Validate, require confirmation phrase `SEND`, broadcast |
| POST | `/api/wallets/create` / `restore` / `import` | Onboarding mutations |
| POST | `/api/wallets/unlock` / `lock` / `remove` / `default` | Session & wallet management |
| POST | `/api/password/strength`, `/api/password/change` | Password advice / change |
| POST | `/api/seed/export` | Reveal mnemonic + seed hex (password + `SHOW SEED`) |
| POST | `/api/backup/export` | Encrypted backup JSON + suggested filename |
| POST | `/api/contacts/add`, `edit`, `remove`, `import`; GET `list`, `export` | Address book |
| GET/PATCH/POST | `/api/settings` | Read/patch core settings |
| POST | `/api/node/test` | Test the effective node connection (`getinfo`) |
| GET | `/api/qr` | Receive payment URI + QR matrix (`address`+`amount`+`label`+`message`, or `uri`) |
| GET | `/api/i18n?language=en\|ru` | Core FTL catalog as `{language, messages}` |

## Tests

```powershell
$env:CARGO_NET_OFFLINE='true'
cargo test --offline -p kostacon-wallet-gui
cargo clippy --offline -p kostacon-wallet-gui --all-targets -- -D warnings
```

The integration tests start the real `GuiServer` on an ephemeral loopback port, with the real
`RpcChainClient` talking to a `MemoryRpcServer` (core `test-support` feature) and a tiny
`std::net::TcpStream` HTTP client — no `reqwest`/`hyper`, no external network. They cover:

* SPA bootstrap/token injection, CSP and all security headers, no external references;
* missing/wrong token (401), bad Host (403), cross-origin POST (403), 2 MiB body limit (413);
* create/restore wallet and that **wallet files never contain the password or mnemonic**;
* sync → history non-empty and available/immature/total balance;
* addresses (default gap 20), new subaddress, QR matrix validity (also compared to core's
  encoder), bad QR inputs;
* send field validation (address/amount/fee/confirmation) and broadcast → pending on
  `MemoryChain` (with the real confirmation phrase);
* contacts add/list/edit/remove/import/export, duplicate handling, merge vs replace;
* settings patch persisted in `settings.json`, invalid patches, node test, node override
  precedence;
* password change and old-password rejection; lock and API enforcement while locked;
* seed export gated by password + `SHOW SEED`; seed/mnemonic never written to disk or state;
* backup export, import under a new name with a new password, same seed round-trip,
  tampered checksum and tampered ciphertext rejection, wrong backup password;
* wallet removal confirmation and password checks;
* auto-lock expiry via `/api/tick` and via plain request timestamps;
* RU catalog fetch from the real server.

## Notes for reviewers

* `GuiConfig::default()` does **not** open a browser; only `main.rs` calls
  `open_in_browser(url)` when `--no-open` is absent. Embedders/tests never spawn windows.
* The crate adds `rand.workspace`, `zeroize`, `serde_json` and (dev) `kostacon-wallet` +
  `tempfile` — all already in the workspace/offline cache. No new external crates.
* The workspace root, other crates, docs and CI were not modified by this crate's work.
