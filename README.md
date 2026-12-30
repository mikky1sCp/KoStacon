# KoStacon v0.5.0 — Wallet & UX Release

[![CI](https://github.com/mikky1sCp/KoStacon/actions/workflows/ci.yml/badge.svg)](https://github.com/mikky1sCp/KoStacon/actions/workflows/ci.yml)
[![codecov](https://codecov.io/gh/mikky1sCp/KoStacon/branch/main/graph/badge.svg)](https://codecov.io/gh/mikky1sCp/KoStacon)
[![nightly fuzz + mutation](https://github.com/mikky1sCp/KoStacon/actions/workflows/nightly.yml/badge.svg)](https://github.com/mikky1sCp/KoStacon/actions/workflows/nightly.yml)

KoStacon is a privacy-focused proof-of-work blockchain written in Rust. **v0.5.0
is the Wallet & UX Release**: the v0.4.0 node, protocol `0.3.0`, transaction/block
format v3, wallet file v3, storage schema `"3"`, cryptography and consensus are
unchanged. The release adds a shared local wallet engine and three real user
interfaces on top of it — CLI, TUI and a local desktop-style GUI — plus payment
URIs/QR, checksummed backups, onboarding, contacts, multi-wallet management and
backwards-compatible RPC v3 methods.

> **Testnet only — not audited for real funds.** v0.5.0 introduces no new
> cryptographic or consensus invariants, so no external cryptography audit is
> required for this UX release. The software is still an unaudited testnet
> wallet; do not use it with real value. See [SECURITY.md](SECURITY.md).

## What's new in v0.5.0

| Area | Delivered |
|------|-----------|
| Shared wallet engine | New `kostacon-wallet-core` crate on top of the unchanged low-level `kostacon-wallet`: keys/BIP39, Argon2id + AEAD encryption, subaddresses, scanning, local transaction building/signing, history, multi-wallet, contacts, settings, spend confirmations and auto-lock |
| CLI | `kostacon-wallet-cli`: clap-based non-interactive commands and a REPL with first-run onboarding, completion, tables, optional colour, progress bar and JSON output |
| TUI | `kostacon-wallet-tui`: Dashboard, Send, Receive (terminal QR), History, Subaddresses, Contacts, Settings, Help and onboarding; keyboard navigation and footer hints |
| GUI | `kostacon-wallet-gui`: onboarding, dashboard, send, receive (QR), history, subaddresses, contacts, settings, help; EN/RU, dark/light, local-only encryption, loopback HTTP server + embedded SPA |
| QR / URI | `kostacon:<address>?amount=<KST>&token=kst&label=<name>&message=<text>` parser/serializer, BIP21-style validation, local QR encoder (byte mode, EC level M, versions 1–40), terminal and canvas rendering |
| Backup / restore | Encrypted `.kbackup` with format version and SHA-256 checksum; mnemonic restore with birth height and an address-discovery gap; tamper/version/wrong-password checks |
| Address book | Per-wallet contacts with add/list/edit/remove/import/export; checksum-validated addresses; duplicate-address protection |
| Security UX | Password only in prompts/files/env or `Zeroizing` memory; no plaintext password persisted; zeroized session passphrase; seed only after password re-entry + `SHOW SEED`/`SHOW_SEED` confirmation; explicit `SEND`/`BACKUP`/`DELETE` confirmations; configurable auto-lock; clipboard warnings |
| RPC v3 | New `contacts_add`, `contacts_list`, `contacts_edit`, `contacts_remove`, `backup_export`, `backup_import`, `seed_export`; existing methods and `RPC_API_VERSION = 3` unchanged |
| Docs / CI | This README, [USER_GUIDE.md](USER_GUIDE.md), [SECURITY.md](SECURITY.md), updated [CHANGELOG.md](CHANGELOG.md), RPC docs, UX tests, cross-platform UX build job and explicit UX coverage report |

### UI stack note

The environment used to prepare this release was fully offline: `ratatui`,
`crossterm`, `egui`, `eframe`, `qrcode` and `rustyline` were not present in the
local Cargo cache and could not be downloaded. Rather than add unbuildable
dependencies or ship fake "egui/ratatui" code, v0.5.0 uses:

* **TUI:** the cached cross-platform `console` crate for key input and terminal
  control, plus a small in-crate cell/ANSI renderer. It is a real interactive
  TUI, not a ratatui application.
* **GUI:** a local-only loopback HTTP server (std `TcpListener`) serving an
  embedded HTML/CSS/JS desktop-style SPA, opened in the system browser. There is
  no web framework, CDN, cloud service or telemetry; all logic still goes
  through `wallet-core`. It is not an egui/tauri application.
* **CLI:** `clap` + `dialoguer` (with command completion) are available in the
  cache and are used; `rustyline` is not used.

This deviation is intentional and documented so the build is reproducible
offline on Linux, macOS and Windows. A future release can swap the presentation
layers without changing `wallet-core`.

## Architecture

```text
                        local user (one machine)
   ┌───────────────────────┬───────────────────────┬───────────────────────┐
   │  kostacon-wallet-cli  │  kostacon-wallet-tui  │  kostacon-wallet-gui  │
   │  clap + REPL + JSON   │  console/ANSI + QR    │  127.0.0.1 SPA + API  │
   └───────────┬───────────┴───────────┬───────────┴───────────┬───────────┘
               │                       │                       │
               └───────────────────────┼───────────────────────┘
                                       │  one shared Rust API
                              ┌────────v─────────┐
                              │ kostacon-wallet- │  unlocked session, zeroized passphrase
                              │      core        │  auto-lock, multi-wallet, history,
                              │ (new in 0.5.0)   │  contacts, backup, settings, forms,
                              └───┬─────┬────┬───┘  URI, QR, i18n, chain sync
                                  │     │    │
              ┌───────────────────┘     │    └────────────────────┐
              │                         │                         │
     ┌────────v─────────┐     ┌─────────v─────────┐     ┌─────────v──────────┐
     │ kostacon-wallet  │     │ JSON-RPC v3 client│     │ files under        │
     │ (unchanged v0.5) │     │ getblock/getblock │     │ $KOSTACON_HOME /   │
     │ BIP39, Argon2id, │     │ count/sendrawtx   │     │ ~/.kostacon        │
     │ subaddress, scan, │     │ (optional TLS)    │     │ wallets/, settings │
     │ tx builder, history│    └─────────┬─────────┘     └────────────────────┘
     └──────────────────┘               │
                              ┌─────────v─────────┐
                              │   kostacond node  │  REST of v0.4.0 architecture:
                              │  (protocol 0.3.0) │  validation, LWMA/PoUW, mempool,
                              │ RPC API v3 + new  │  storage schema v3, P2P v3, Tor,
                              │ UX methods        │  Dandelion++, SPV
                              └───────────────────┘
```

The wallet is **local**: it fetches active-chain blocks over JSON-RPC, scans
outputs and builds/signs transactions on the user's machine. Private keys never
go to the node. Only the signed raw transaction is sent. No cloud sync, no
telemetry, no exchange-rate service. The GUI's browser page is served only on
`127.0.0.1` and calls only its loopback API.

### Workspace crates

| Crate | Status | Responsibility |
|-------|--------|----------------|
| `kostacon-crypto` | unchanged | Ristretto255 primitives: Pedersen, CLSAG, Bulletproofs, stealth/subaddress, key images, coinbase proof |
| `kostacon-core` | unchanged | v3 types/encodings, validation, LWMA/cost-aware LWMA, mempool, chain state, consensus engines |
| `kostacon-storage` | unchanged | SQLite schema `"3"`, atomic chain updates, finality halt, migration |
| `kostacon-wallet` | unchanged | Low-level v3 wallet: BIP39, Argon2id + AES-256-GCM, addresses, gamma decoys, scanning, transaction builder, history export |
| `kostacon-net` | unchanged | P2P v3, Tor transport feature, Dandelion++ epochs, SPV proof hook, eclipse limits |
| `kostacon-rpc` | **extended** | Transport/API v3; `ADMIN_METHODS` now also gates `backup_export`, `backup_import`, `seed_export` |
| `kostacon-node` | **extended** | Adds RPC v3 UX methods; embedded wallet/API otherwise unchanged; software agent `kostacond/0.5.0` |
| `kostacon-spv` | unchanged | Header sync, PoW/PoUW/difficulty validation, Merkle proofs, view-key scanning |
| `kostacon-test-utils` | unchanged | Deterministic fixtures, mocks, property harness, fuzz corpus |
| **`kostacon-wallet-core`** | **new** | Shared local wallet engine: multi-wallet sessions, sync, send, rescan, backup/restore, contacts, settings, forms, URI, QR, i18n |
| **`kostacon-wallet-cli`** | **new** | CLI + REPL wallet frontend |
| **`kostacon-wallet-tui`** | **new** | Interactive terminal wallet |
| **`kostacon-wallet-gui`** | **new** | Local loopback GUI wallet |

### Wallet data layout

```text
$KOSTACON_HOME (default ~/.kostacon, override per command with --home <dir>)
├── settings.json                 node URL, theme, language, auto-lock, colour (no secrets)
└── wallets/
    └── <name>/
        ├── wallet.v3.json        unchanged Argon2id + AES-256-GCM v3 wallet envelope
        ├── meta.json             public metadata: created_at, restore height, address count
        └── contacts.json         address book for this wallet
```

The wallet password is never written to `settings.json`, `meta.json`, backups,
logs or the address book. Up to 500 subaddresses can be pre-allocated on mnemonic
restore (`--address-gap`, default 20, plus the main address). Outputs received
on addresses beyond the gap are not discovered by a default restore; use a
sufficient gap or rescan a wallet whose addresses were allocated.

## Build, test and run

Requirements: Rust stable (edition 2021; built locally with rustc 1.99.1) and the
pinned dependencies cached (the repository ships `Cargo.lock`). All commands
below work offline.

```powershell
# Whole workspace (wallet-core integration tests need --features test-support)
cargo test --offline --locked --workspace --all-targets
cargo test --offline --locked -p kostacon-wallet-core --features test-support

# New UX crates individually
cargo test --offline --locked -p kostacon-wallet-cli
cargo test --offline --locked -p kostacon-wallet-tui
cargo test --offline --locked -p kostacon-wallet-gui
cargo test --offline --locked -p kostacon-node --test ux_rpc

# Release binaries
cargo build --offline --locked --release -p kostacon-node --bin kostacond
cargo build --offline --locked --release -p kostacon-wallet-cli
cargo build --offline --locked --release -p kostacon-wallet-tui
cargo build --offline --locked --release -p kostacon-wallet-gui
```

Binaries are written to `target/release/` (`kostacond`, `kostacon-wallet-cli`,
`kostacon-wallet-tui`, `kostacon-wallet-gui`). In the examples below
`kostacon-wallet-cli` means that binary (on Windows add `.exe`).

### Start a local node

```powershell
$env:KOSTACOND_WALLET_PASSWORD = "node-wallet-password-123!"
$env:KOSTACOND_RPC_TOKEN       = "local-demo-token"
cargo run --offline --locked -p kostacon-node --bin kostacond -- `
    --datadir node-a --listen 127.0.0.1:18080 --rpc 127.0.0.1:18081
```

`getblock(..., 0)` is what the wallet uses for sync, so the wallet needs the raw
block data and the normal RPC access; no wallet-specific node extension is
required for syncing or sending. `generateblocks` is a testnet mining helper.

## CLI

Run `kostacon-wallet-cli --help`, or start the REPL with no subcommand. A
first-run onboarding wizard appears when the data directory has no wallets:
create or restore, password strength/confirmation, seed explanation and a
`SHOW SEED` + password-gated reveal with a "saved on paper" acknowledgement.

### Non-interactive quick start

```powershell
# Use a dedicated data directory for the demo.
$home = ".\wallet-data"
$env:KOSTACON_WALLET_PASSWORD = "my-wallet-passphrase-123!"

# Create (24-word BIP39 seed, main address allocated, encrypted v3 file).
$cli = "target\release\kostacon-wallet-cli"
$info = & $cli --home $home create --name main --json | ConvertFrom-Json
$addr = $info.address.address
$info.wallet.name, $addr

# Receive testnet coins: mine 20 blocks to the CLI address through the node.
$env:KOSTACON_RPC_TOKEN = "local-demo-token"
$headers = @{ Authorization = "Bearer $env:KOSTACON_RPC_TOKEN" }
$body = @{ jsonrpc = "2.0"; id = 1; method = "generateblocks"; params = @(20, $addr) } | ConvertTo-Json
Invoke-RestMethod -Uri http://127.0.0.1:18081/ -Method Post -ContentType application/json -Headers $headers -Body $body | Out-Null

# Sync locally and show balances.
& $cli --home $home balance --node http://127.0.0.1:18081

# Fresh receiving subaddress.
$sub = (& $cli --home $home --json subaddress new | ConvertFrom-Json).address

# Send 5 KST (self-transfer to the new subaddress; in real use this is a recipient).
& $cli --home $home send --to $sub --amount 5 --node http://127.0.0.1:18081 --yes

# Mine one block including the transaction, then resync and inspect history.
$body = @{ jsonrpc = "2.0"; id = 2; method = "generateblocks"; params = @(1) } | ConvertTo-Json
Invoke-RestMethod -Uri http://127.0.0.1:18081/ -Method Post -ContentType application/json -Headers $headers -Body $body | Out-Null
& $cli --home $home balance --node http://127.0.0.1:18081
& $cli --home $home history --node http://127.0.0.1:18081 --limit 10
```

Security rules for the CLI:

* Passwords are read from a hidden prompt, `KOSTACON_WALLET_PASSWORD`,
  `--password-file` (first line) or `--password-stdin`. There is deliberately no
  `--password <value>` flag.
* Backup passphrases use `KOSTACON_BACKUP_PASSWORD` or
  `--backup-password-file`.
* `--node`, `--rpc-token`, `--rpc-ca`, `--home`, `--json` and `--no-color` are
  global flags. `KOSTACON_RPC_TOKEN`, `KOSTACON_RPC_CA` and `NO_COLOR` are also
  honoured. HTTPS node URLs require `--rpc-ca`.
* Every command accepts `--json` for automation. Errors go to stderr with a
  non-zero exit code.
* For a non-interactive terminal/CI, commands that need interactive input fail
  with a clear message instead of hanging.

### Commands

| Command | Purpose |
|---------|---------|
| `create --name <name>` | Create a new random wallet (24-word BIP39). The seed is not printed automatically; use `export`. |
| `open --name <name>` / `unlock [--name]` | Decrypt a wallet into the session and make it the default |
| `close` / `lock` | Drop and zeroize the decrypted session |
| `wallets` | List wallets, default/active state, address count and restore height |
| `balance` | Sync with the node and show total/available/immature/spent |
| `address [--new]` | Show the current receiving address or create a fresh subaddress |
| `subaddress new` / `subaddress list` | Manage deterministic subaddresses |
| `history [--filter all\|received\|coinbase\|spent] [--limit N] [--csv]` | Sync and show history (newest first) |
| `send --to <addr> --amount <KST> [--fee <KST>] [--uri <kostacon:...>]` | Validate, review, confirm with `SEND`, sign locally, broadcast. Non-interactive requires `--yes` |
| `rescan [--from <height>]` | Scan from a block height with a progress bar |
| `export [--out <file>] [--confirm "SHOW SEED"]` | Reveal/export the seed phrase after password re-entry and `SHOW SEED` confirmation; files are written mode 0600 on Unix |
| `backup [--out <file>] [--yes] [--confirm "BACKUP"]` | Write an encrypted, checksummed `.kbackup` |
| `import --name <name> (--mnemonic-file <file> \| --backup-file <file>) [--start-height N] [--address-gap N]` | Restore from a BIP39 mnemonic or a `.kbackup` |
| `contacts add <name> <address> [--note <text>]`, `list`, `edit <id> ...`, `remove <id>`, `import <file> [--replace]`, `export [--out <file>]` | Per-wallet address book; works while the wallet is locked |
| `settings [--node URL] [--theme dark\|light] [--language en\|ru] [--autolock SECS] [--color on\|off]` | Show or update local preferences |
| `change-password --new-password-file <file>` | Re-encrypt the wallet; current password comes from the normal password source, new from file or `KOSTACON_NEW_WALLET_PASSWORD` |
| `delete --name <name> --yes` | Permanently remove a wallet directory after password verification |
| `repl` | Explicitly enter the REPL (same as no subcommand) |

Unlocking is per process/REPL session. A non-interactive command that needs keys
unlocks the current/default wallet itself using the configured password source;
`open` in a one-shot invocation therefore mainly verifies the password and
switches the default wallet. Auto-lock applies inside long-running sessions.

## TUI

```powershell
$env:KOSTACON_RPC_TOKEN = "local-demo-token"
target\release\kostacon-wallet-tui --home .\wallet-data --node http://127.0.0.1:18081
```

If the data directory is empty, the onboarding wizard runs first. Otherwise the
wallet starts locked and asks for the password when a screen needs it.

* Screens: **Dashboard**, **Send**, **Receive**, **History**, **Subaddresses**,
  **Contacts**, **Settings**, **Help** (plus onboarding and lock/unlock states).
* `Tab` / `Shift+Tab` cycles screens; number keys jump to a screen; arrow
  keys move/select; `Enter` opens or submits; `Esc` cancels/returns; `r`
  refreshes/syncs; `l` locks; `?` opens Help; `q` quits. The footer always shows
  the keys available on the current screen.
* Receive shows the current address and a scannable terminal QR rendered as
  ANSI half-blocks (works on dark and light terminal themes). `Send` validates
  the address checksum, dust limit, fee and available balance before a separate
  review/`SEND` step.
* Settings cover node URL, theme, language (English/Русский), colour, auto-lock
  and wallet password change. Text fields are masked for passwords.

Full keyboard/flow details are in [USER_GUIDE.md](USER_GUIDE.md). A TUI demo GIF
is in `docs/demo/` (see [Screenshots and demos](#screenshots-and-demos)).

## GUI

```powershell
$env:KOSTACON_RPC_TOKEN = "local-demo-token"
target\release\kostacon-wallet-gui --home .\wallet-data --node http://127.0.0.1:18081
```

The binary binds **only** `127.0.0.1` on an ephemeral port, prints the URL and
opens the system browser (`--no-open` disables that). To use a fixed loopback
port pass `--port 18443`. The server stops when the process exits.
In v0.5.0 the GUI expects an `http://` node URL (e.g. a local node on loopback);
HTTPS with a custom CA is wired in the CLI via `--rpc-ca`/`KOSTACON_RPC_CA`.

The embedded SPA provides onboarding (create, restore from seed, import backup,
password strength and seed backup acknowledgement), lock/unlock, dashboard,
send with review and `SEND` confirmation, receive with locally generated QR,
history with filters and CSV/JSON export, subaddresses, contacts, settings
(node, dark/light theme, English/Русский, auto-lock, password change, seed
export, backup export) and Help. Everything is in English and Russian.

Loopback security:

* A random 256-bit token is generated at startup and injected only into the
  served page; every `/api/*` call must carry `X-Kostacon-Token`.
* Requests with a non-loopback `Host` header are rejected (DNS-rebinding guard);
  state-changing requests with a foreign `Origin` are rejected (CSRF guard).
* No CORS, no external resources/CDNs/fonts, CSP and `no-store` on API
  responses. The page is served from the same loopback origin.
* The wallet password is kept only in the Rust `WalletManager` session, never in
  the browser's `localStorage`/`sessionStorage` or in URLs. Seed phrases are
  returned once per explicit password + `SHOW SEED` action and are not stored by
  the server or the page.
* Clipboard copy requires a user click and displays a warning modal. Network
  access is limited to the configured node JSON-RPC endpoint.

The GUI is a loopback web app rather than an egui/tauri desktop shell because
those crates were unavailable in the offline build environment. See
[Screenshots and demos](#screenshots-and-demos) for captures.

## End-to-end: create → receive → send → restore

This is the acceptance scenario covered by CLI and wallet-core integration
tests. `USER_GUIDE.md` gives the same flow with GUI/TUI click paths.

```powershell
# 1) Fresh data directory, create wallet.
$home = ".\wallet-data"
$env:KOSTACON_WALLET_PASSWORD = "my-wallet-passphrase-123!"
$cli = "target\release\kostacon-wallet-cli"
& $cli --home $home create --name main

# 2) Back up the seed immediately, with explicit confirmation.
& $cli --home $home export --out .\main.seed --confirm "SHOW SEED"
# Store .\main.seed offline and delete it after writing the paper backup.

# 3) Receive: fund the main address, sync, check balance/history.
$addr = (& $cli --home $home address --json | ConvertFrom-Json).address
$env:KOSTACON_RPC_TOKEN = "local-demo-token"
$headers = @{ Authorization = "Bearer $env:KOSTACON_RPC_TOKEN" }
$body = @{ jsonrpc = "2.0"; id = 1; method = "generateblocks"; params = @(20, $addr) } | ConvertTo-Json
Invoke-RestMethod -Uri http://127.0.0.1:18081/ -Method Post -ContentType application/json -Headers $headers -Body $body | Out-Null
& $cli --home $home balance --node http://127.0.0.1:18081

# 4) Send to another wallet's address (here: a fresh subaddress of the same wallet).
$to = (& $cli --home $home --json subaddress new | ConvertFrom-Json).address
& $cli --home $home send --to $to --amount 5 --node http://127.0.0.1:18081 --yes
$body = @{ jsonrpc = "2.0"; id = 2; method = "generateblocks"; params = @(1) } | ConvertTo-Json
Invoke-RestMethod -Uri http://127.0.0.1:18081/ -Method Post -ContentType application/json -Headers $headers -Body $body | Out-Null
& $cli --home $home balance --node http://127.0.0.1:18081

# 5) Restore from the seed phrase into a new wallet name in the same (or another) data directory.
& $cli --home $home import --name restored --mnemonic-file .\main.seed `
    --start-height 0 --address-gap 20 --node http://127.0.0.1:18081
& $cli --home $home balance --node http://127.0.0.1:18081
& $cli --home $home history --node http://127.0.0.1:18081 --json
```

The restored wallet in the integration tests has the same balance and history
as the original because the original used the same 20-address discovery gap.
If you created more than 20 subaddresses before the backup, restore with a
larger `--address-gap` (up to 500) or rescan after allocating addresses. A
non-zero `--start-height` skips earlier blocks and is faster, but it must not be
higher than the first block containing one of the wallet's outputs.

For the encrypted-backup cycle:

```powershell
$env:KOSTACON_BACKUP_PASSWORD = "separate-backup-passphrase-99!"
& $cli --home $home backup --out .\main.kbackup --yes

# Verify by restoring into a new name (checksum/version/wrong-password checks run first).
& $cli --home $home import --name from-backup --backup-file .\main.kbackup

# Full delete + restore (use --yes only after reading the warning):
& $cli --home $home delete --name main --yes
& $cli --home $home import --name main --backup-file .\main.kbackup
```

`backup` uses its own passphrase and does not store the wallet password. The
`.kbackup` format (`kostacon-wallet-backup`, version 1) wraps the unchanged v3
encrypted wallet with a SHA-256 checksum over the envelope. `import` verifies
format, version and checksum before decrypting; wrong passwords and tampering
leave existing files untouched.

## Payment URI and QR

```text
kostacon:<address>?amount=<KST>&token=kst&label=<name>&message=<text>
```

* Address: canonical `kst1...` main address or `ksub1...` subaddress; the
  checksum is validated.
* `amount`: decimal KST, up to 8 fractional digits, greater than zero. Parsed
  to atomic units; no floating point.
* `token`: only `kst` (case-insensitive) in v0.5.0. Tokens are a v0.6.0+
  protocol feature; other asset codes are rejected.
* `label`/`message`: UTF-8, percent-encoded, maximum 100/500 characters;
  control characters are rejected. Query keys are case-insensitive, duplicate
  or unknown keys are rejected. There is no token, contract, NFT or governance
  field.
* Generator/parser: `kostacon_wallet_core::PaymentUri`; QR:
  `kostacon_wallet_core::QrCode` (byte mode, EC level M, auto version 1–40,
  UTF-8, local only). GUI draws the matrix on a canvas; TUI renders ANSI
  half-blocks; both add the 4-module quiet zone.

Try a URI in the GUI's Receive screen, or paste it into Send → "Apply URI" in
the TUI; the CLI accepts `send --uri "kostacon:..."` (fills `--to`/`--amount`,
detecting conflicts).

## RPC API v3 extension (backwards compatible)

`RPC_API_VERSION` remains **3**. All existing methods, parameter forms, error
shapes and admin gating are unchanged. The new methods are additive; the node's
embedded wallet still exists, but new backup/seed helpers now go through
`kostacon-wallet-core` formats and logic.

| Method | Params | Result |
|--------|--------|--------|
| `contacts_add` | `{name, address, note?}` or `[name, address, note?]` | Contact `{id, name, address, note, created_at}` |
| `contacts_list` | `[]` | `{count, contacts: [...]}` |
| `contacts_edit` | `{id, name?, address?, note?}` or `[id, name?, address?, note?]` | Updated contact |
| `contacts_remove` | `[id]` or `{id}` | `{removed: true, contact: {...}}` |
| `backup_export` | `[password]` or `{password}` | `{exported, format:"kostacon-wallet-backup", format_version:1, wallet_name:"kostacond", checksum, backup, warning}` where `backup` is the full JSON document string |
| `backup_import` | `{backup, password}` or `[backup, password]` | `{imported, checksum_verified, format_version, address_count, restore_height, ring_size, has_mnemonic, note}` |
| `seed_export` | `{password}` for encrypted wallets; `{confirmation:"SHOW_SEED"}` for plaintext dev wallets; positional forms too | `{exported:true, seed_hex, mnemonic?, restore_height, encrypted_wallet, warning}` |

Examples (local node, no token; add `Authorization: Bearer ...` if configured):

```bash
# Address book
curl -s -X POST http://127.0.0.1:18081/ -H "Content-Type: application/json" \
  -d '{"jsonrpc":"2.0","id":1,"method":"contacts_add","params":{"name":"Alice","address":"kst1...","note":"rent"}}'
curl -s -X POST http://127.0.0.1:18081/ -H "Content-Type: application/json" \
  -d '{"jsonrpc":"2.0","id":2,"method":"contacts_list","params":[]}'
curl -s -X POST http://127.0.0.1:18081/ -H "Content-Type: application/json" \
  -d '{"jsonrpc":"2.0","id":3,"method":"contacts_remove","params":[1]}'

# Checksummed backup (remember the passphrase; never put it in logs)
curl -s -X POST http://127.0.0.1:18081/ -H "Content-Type: application/json" \
  -d '{"jsonrpc":"2.0","id":4,"method":"backup_export","params":{"password":"<backup-passphrase>"}}'
curl -s -X POST http://127.0.0.1:18081/ -H "Content-Type: application/json" \
  -d '{"jsonrpc":"2.0","id":5,"method":"backup_import","params":{"backup":"<full .kbackup JSON string>","password":"<backup-passphrase>"}}'

# Seed export: password-confirmed for encrypted nodes; SHOW_SEED for plaintext dev nodes
curl -s -X POST http://127.0.0.1:18081/ -H "Content-Type: application/json" \
  -d '{"jsonrpc":"2.0","id":6,"method":"seed_export","params":{"password":"<node-wallet-password>"}}'
```

`backup_export`, `backup_import` and `seed_export` are in `ADMIN_METHODS` (bearer
plus optional mTLS gate, like `exportwallet`/`importwallet`/`getseed`). Contacts
are public metadata next to the node wallet (`contacts.json`) and do not require
unlocking. The full method reference with auth, TLS, metrics and error codes is
in [docs/RPC.md](docs/RPC.md).

## Security model (summary)

* Keys: BIP39 seed → wallet seed → view/spend keys; main/subaddress derivation
  and transaction cryptography are unchanged. `wallet-core` never invents new
  cryptographic operations.
* At rest: v3 wallet files use Argon2id (m=64 MiB, t=3, p=4) + AES-256-GCM;
  backups wrap that envelope with a separate Argon2id-derived key, SHA-256
  checksum and version. Wallet files and CLI exports are written with mode 0600
  on Unix.
* In memory: unlocked session password is a `Zeroizing<String>` wrapper with
  redacted `Debug`; it is dropped on lock/close/timeout. Seed export values are
  zeroizing and redacted in `Debug`. Seed phrases are never logged, persisted in
  settings/meta or put into QR/URI.
* Confirmations: `SEND` for broadcast, `SHOW SEED` plus password re-entry for
  seed disclosure, `BACKUP` for backup export, `DELETE` for deletion. The
  GUI/TUI/CLI also have their own interactive confirmation flows.
* Auto-lock: configurable seconds (default 300; 0 disables) checked before
  operations; locked sessions cannot sync/send/export or allocate addresses.
* Clipboard: address/seed/contact copy actions show a warning; seed export does
  not auto-copy. Web copy uses an explicit click and never stores seed in
  browser storage.
* Node: new secret-bearing RPC methods are admin-gated. Old methods are not
  changed. The daemon never logs seed/backup/password contents in the new code
  paths.

Read [SECURITY.md](SECURITY.md) for seed storage, compromise response and
operational guidance.

## Testing and CI

* `wallet-core`: unit tests for security/zeroized Debug, auto-lock, forms,
  password strength, contacts, backup tamper/version/wrong-password, URI and QR
  reference vectors, Fluent catalogs; property tests for URI round-trip/token
  rejection/QR determinism; integration tests on a funded deterministic chain
  (create → receive → send → mine → restore; backup → delete → import; rescan
  progress; auto-lock; contacts; loopback RPC client).
* CLI: binary-level integration tests (real process, real temp data dirs,
  loopback JSON-RPC test node) for the full lifecycle, backups, contacts,
  settings, multi-wallet, weak passwords and unsafe seed/send confirmation
  refusal.
* TUI: headless renderer/key-handling tests and scenario tests with the same
  `wallet-core` and `MemoryChain`.
* GUI: server auth/Host/CSRF/limit/content-type unit tests and loopback API
  integration tests against `MemoryChain` (wallet create, sync, QR, contacts,
  settings, send, backup/seed export, lock), frontend asset checks.
* RPC: `crates/kostacon-node/tests/ux_rpc.rs` covers new methods, admin list,
  unchanged API version/old method shapes, tamper/version/password failures and
  contacts persistence.
* CI runs fmt, clippy (`-D warnings`), the existing feature/property matrix,
  new `wallet-core --features test-support`, GUI and wallet-core tests, a
  cross-platform build of all UX binaries on Ubuntu/macOS/Windows, the v0.4.0
  security coverage gate for protocol/crypto/node/storage/SPV/low-level wallet
  crates, and a separate **informational** UX coverage report (no threshold yet;
  UI shells cannot dilute the security gate). Coverage/mutation/fuzz numeric
  results remain CI artifacts and are not claimed from this offline environment.

Local verification commands are listed in [Build, test and run](#build-test-and-run).
In the offline preparation environment the final tree passed
`cargo test --offline --locked --workspace --all-targets` with **336 passed and
0 failed**, and workspace-wide `clippy -D warnings` and `cargo fmt --check`
passed. Remote GitHub Actions runs and coverage/mutation/fuzz numbers are CI
artifacts and are not claimed from this environment.
See [docs/TEST_PLAN.md](docs/TEST_PLAN.md), [docs/TRACEABILITY.md](docs/TRACEABILITY.md)
and [docs/INVARIANTS.md](docs/INVARIANTS.md) for the unchanged protocol test
strategy and evidence.

## Screenshots and demos

| Asset | Description |
|-------|-------------|
| `docs/screenshots/gui-onboarding.png` | GUI onboarding: create/restore, password strength, seed warning |
| `docs/screenshots/gui-onboarding-create.png` | GUI onboarding create form with password strength meter |
| `docs/screenshots/gui-dashboard.png` | GUI dashboard: balances, sync status, recent transactions |
| `docs/screenshots/gui-receive.png` | GUI Receive: address and locally generated QR |
| `docs/screenshots/gui-send.png` | GUI Send: validation and review form |
| `docs/screenshots/gui-history.png` | GUI History: filters, statuses and export actions |
| `docs/screenshots/gui-contacts.png` | GUI address book |
| `docs/screenshots/gui-settings-light-ru.png` | GUI Settings in light theme and Russian |
| `docs/demo/tui-demo.gif` | TUI navigation demo (frames from `examples/demo_frames.rs`, rendered by `scripts/tui_frames_to_gif.py`; see [docs/DEMO.md](docs/DEMO.md)) |
| `docs/demo/tui-dashboard.png` | Poster frame from the real headless TUI demo |

The GUI screens are real captures of the loopback SPA rendered from the release
binary with a temporary wallet, generated by the offline scripts in
`scripts/`. If an asset is missing in a source checkout, run the demo script
from [docs/DEMO.md](docs/DEMO.md) locally; assets are committed under `docs/`.

## Documentation

* [USER_GUIDE.md](USER_GUIDE.md) — step-by-step create, receive, send, restore,
  contacts, backup and security workflows for CLI, TUI and GUI.
* [SECURITY.md](SECURITY.md) — seed/password storage, auto-lock, release UX
  threat notes, what to do if a device or seed is compromised, and testnet
  limitations.
* [CHANGELOG.md](CHANGELOG.md) — v0.5.0 changes, security notes and verification.
* [docs/RPC.md](docs/RPC.md) — full RPC API v3 reference including UX additions.
* [docs/UX_ARCHITECTURE.md](docs/UX_ARCHITECTURE.md) — v0.5.0 layers, shared
  traits/API, flows, threat boundaries and implementation phases.
* [docs/DEMO.md](docs/DEMO.md) — how the real GUI screenshots and TUI GIF are
  generated offline (and how to regenerate them).
* [docs/TEST_PLAN.md](docs/TEST_PLAN.md), [docs/TRACEABILITY.md](docs/TRACEABILITY.md),
  [docs/INVARIANTS.md](docs/INVARIANTS.md) — unchanged protocol test strategy and
  v0.5.0 UX verification mapping.
* [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md), [docs/THREAT_MODEL.md](docs/THREAT_MODEL.md),
  [docs/TESTNET.md](docs/TESTNET.md), [docs/MIGRATION.md](docs/MIGRATION.md) —
  existing node/network/operator documentation (protocol still 0.3.0).
* [docs/README_v0.4.0.md](docs/README_v0.4.0.md) — archived v0.4.0 README for
  the previous release's feature matrix and quality gates.

## Out of scope for v0.5.0

* Tokens, smart contracts, NFTs, governance, exchange/rates integration — no
  protocol changes here; planned for v0.6.0+ only.
* Mobile client and hardware wallets — deferred.
* Cloud sync, telemetry, analytics, external QR/URI services — deliberately not
  implemented. The GUI/TUI/CLI make no network calls other than JSON-RPC to the
  node URL you configure.
* External audit of the UX release — not required because no new cryptographic
  or consensus invariants were added; the code is tested and reviewed, and the
  software remains testnet-only.

## License

MIT. See [LICENSE](LICENSE) and third-party notices (including the QR encoder
port attribution) in `crates/kostacon-wallet-core/NOTICE.md`.
