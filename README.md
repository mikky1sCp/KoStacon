# KoStacon v0.5.1 - Distribution & UX Release

[![CI](https://github.com/mikky1sCp/KoStacon/actions/workflows/ci.yml/badge.svg)](https://github.com/mikky1sCp/KoStacon/actions/workflows/ci.yml)
[![codecov](https://codecov.io/gh/mikky1sCp/KoStacon/branch/main/graph/badge.svg)](https://codecov.io/gh/mikky1sCp/KoStacon)
[![nightly fuzz + mutation](https://github.com/mikky1sCp/KoStacon/actions/workflows/nightly.yml/badge.svg)](https://github.com/mikky1sCp/KoStacon/actions/workflows/nightly.yml)

KoStacon is a privacy-focused proof-of-work blockchain written in Rust.
**v0.5.1 is the Distribution & UX Release**: it makes the v0.5.0 wallet
practical to install and try in minutes. Prebuilt archives, installers, Docker
images, a one-command local test network (`kostacon-devnet`), diagnostics
(`kostacon-doctor`), guided onboarding and human-readable errors are added.

> **Testnet only - not audited for real funds.** v0.5.1 adds distribution and
> onboarding tooling only. Protocol `0.3.0`, transaction/block format v3,
> wallet file v3, storage schema `"3"`, RPC API v3, consensus and cryptography
> are unchanged from v0.5.0. Coins have no real value. See
> [SECURITY.md](SECURITY.md).

## 5-minute quick start

Install the prebuilt binaries (Linux x86_64 glibc/musl and macOS Intel/ARM):

```sh
curl -fsSL https://raw.githubusercontent.com/mikky1sCp/KoStacon/main/install.sh | sh
```

On Windows PowerShell (no admin rights required):

```powershell
powershell -ExecutionPolicy Bypass -File .\install.ps1
```

Then start a throwaway local devnet, which launches a loopback node, creates a
wallet, mines 20 blocks and prints the wallet home, address, testnet seed and
next steps:

```sh
kostacon-devnet up
kostacon-devnet status
kostacon-devnet faucet <your-kst1-address>
kostacon-wallet-gui --home <printed-wallet-home>
```

Stop and remove the devnet when finished:

```sh
kostacon-devnet down
```

Check your installation at any time:

```sh
kostacon-doctor
```

The complete walkthrough with screenshots and the GUI/TUI/CLI flows is in
[QUICKSTART.md](QUICKSTART.md). Common questions are answered in
[FAQ.md](FAQ.md). The full wallet workflow lives in
[USER_GUIDE.md](USER_GUIDE.md).

## What's new in v0.5.1

| Area | Delivered |
|------|-----------|
| Prebuilt releases | GitHub Release archives for Linux x86_64 glibc and musl, macOS Intel (`x86_64-apple-darwin`) and Apple Silicon (`aarch64-apple-darwin`), Windows x86_64; each archive contains `kostacond`, `kostacon-node` alias, `kostacon-wallet-cli`, `kostacon-wallet-tui`, `kostacon-wallet-gui`, `kostacon-devnet`, `kostacon-doctor`, README, QUICKSTART, LICENSE and installers; `SHA256SUMS` is published with every release |
| Installers | `install.sh` (`curl \| sh`, verifies SHA-256, installs to `~/.local/bin`, updates PATH when needed, prints the next step, detects glibc/musl); `install.ps1` and `install.bat` for Windows (no admin rights, checksum verified, user PATH updated) |
| Local devnet | New `kostacon-devnet` binary: `up` (idempotent, loopback RPC/P2P, throwaway encrypted wallet, N mined blocks, prints address + seed once), `faucet` (sends test KST and confirms with 10 blocks), `status` (node, height, peers, balance), `down` (confirmation or `--yes`, removes only devnet-owned files) |
| Diagnostics | New `kostacon-doctor` binary: checks node reachability, version/protocol/RPC match, chain height, peers, wallet settings and local devnet state; prints `[OK]/[WARN]/[FAIL]/[SKIP]` report, recommendations and `--json`; exit code 1 on failures |
| Onboarding | CLI and TUI first-run flows let you choose a local devnet or an existing node; the GUI onboarding probes the node and offers one-click local devnet when unreachable, then automatically faucets 10 test KST after wallet creation/restore/import |
| Human-readable errors | New `kostacon_wallet_core::humanize` layer maps connection refused, wrong password, invalid address, insufficient funds, RPC token rejection and wallet state errors to a clear title, detail and next step in CLI, TUI, GUI (`error.hint` in API) and doctor |
| Docker | `kostacon/kostacon-node` and `kostacon/kostacon-wallet` images plus `docker-compose.yml` with node, wallet tools and faucet services (RPC published on loopback only) |
| Docs | Rewritten README, new [QUICKSTART.md](QUICKSTART.md) and [FAQ.md](FAQ.md), refreshed [USER_GUIDE.md](USER_GUIDE.md), [SECURITY.md](SECURITY.md), GUI API docs and [CHANGELOG.md](CHANGELOG.md); CI link checker (`scripts/check_docs.py`) |
| CI / release | New `release.yml` tag workflow (build matrix, checksummed archives, binary smoke tests `--version`/`--help`, Docker smoke tests, GitHub Release publish), install-script test, docs job and local devnet end-to-end job (`up -> faucet -> send -> down`) |

No protocol, schema, RPC API, wallet format or cryptographic change was made in
v0.5.1. The software version is `0.5.1`; `PROTOCOL_VERSION` remains `0.3.0`,
RPC API version 3, schema `"3"`, wallet format v3.

## Architecture

```text
                       local user (one machine)
  +----------------------+  +----------------------+  +----------------------+
  | kostacon-wallet-cli  |  | kostacon-wallet-tui  |  | kostacon-wallet-gui  |
  | clap + REPL + JSON   |  | console/ANSI + QR    |  | 127.0.0.1 SPA + API |
  +----------+-----------+  +----------+-----------+  +----------+-----------+
             |                         |                         |
             +-------------------------+-------------------------+
                                       | one shared Rust API
                          +------------v-------------+
                          |   kostacon-wallet-core   |  unlocked session, zeroized
                          | humanize errors, forms,  |  passphrase, auto-lock,
                          | URI, QR, i18n, sync      |  contacts, backup, settings
                          +-----+----------+---------+
                                |          |
              +-----------------+          +------------------+
              |                                               |
   +----------v-----------+                        +----------v-----------+
   |    kostacon-wallet   |                        | JSON-RPC v3 client   |
   | BIP39, Argon2id,     |                        | getblockcount,       |
   | AEAD, subaddresses   |                        | getblock, sendrawtx  |
   +----------------------+                        +----------+-----------+
                                                              |
                        +-------------------------------------+------------------+
                        |                                                    |
             +----------v-----------+                            +-----------v----------+
             |   kostacond node     |                            |   kostacon-devnet    |
             | protocol 0.3.0       | <---- loopback ----------> | up / faucet / status |
             | RPC API v3           |      127.0.0.1:18081       | down                 |
             +----------------------+                            +----------------------+
```

The wallet is **local**: it fetches active-chain blocks over JSON-RPC, scans
outputs and signs transactions on the user's machine. Private keys never go to
the node. No cloud sync, telemetry or exchange-rate service is used. The GUI
binds `127.0.0.1` only and calls only its loopback API.

### Workspace crates

| Crate | Status in v0.5.1 | Responsibility |
|-------|------------------|----------------|
| `kostacon-crypto` | unchanged | Ristretto255 primitives, CLSAG, Bulletproofs, stealth/subaddress, key images |
| `kostacon-core` | unchanged | v3 types/encodings, validation, LWMA/cost-aware LWMA, consensus, mempool |
| `kostacon-storage` | unchanged | SQLite schema `"3"`, atomic chain updates, finality halt, migration |
| `kostacon-wallet` | unchanged | Low-level v3 wallet: BIP39, Argon2id + AES-256-GCM, decoys, scanning, tx builder |
| `kostacon-net` | unchanged | P2P v3, Tor transport feature, Dandelion++, SPV proof hook |
| `kostacon-rpc` | unchanged | JSON-RPC v3 transport/API, admin method gating |
| `kostacon-node` | version only | Adds no protocol or RPC behaviour in v0.5.1; agent string `kostacond/0.5.1` |
| `kostacon-spv` | version only | Header sync, proof and difficulty validation |
| `kostacon-test-utils` | unchanged | Deterministic fixtures, mocks, property harness |
| `kostacon-wallet-core` | **extended** | Adds `humanize` error presentation module; all v0.5.0 wallet/session logic unchanged |
| `kostacon-wallet-cli` | **extended** | Devnet/existing-node onboarding, humanized errors |
| `kostacon-wallet-tui` | **extended** | Onboarding devnet toggle (`d`), humanized errors |
| `kostacon-wallet-gui` | **extended** | Devnet onboarding card + auto-faucet, `/api/devnet/*`, error `hint` field |
| **`kostacon-devnet`** | **new** | Library + `kostacon-devnet` and `kostacon-doctor` binaries |

### Wallet data layout

```text
$KOSTACON_HOME (default ~/.kostacon, override per command with --home <dir>)
|-- settings.json              node URL, theme, language, auto-lock, colour
|-- wallets/
|   `-- <name>/
|       |-- wallet.v3.json     unchanged Argon2id + AES-256-GCM v3 wallet
|       |-- meta.json          public metadata: timestamps, restore height, address count
|       `-- contacts.json      per-wallet address book
`-- devnet/                    optional local test network (kostacon-devnet)
    |-- devnet.json            state: pid, RPC URL, wallet address (never the seed)
    |-- password.txt           throwaway devnet password (mode 0600 on Unix)
    |-- node.log               kostacond output
    |-- node/                  node datadir (chain.sqlite, node wallet)
    `-- wallet/                wallet-core home with the "devnet" wallet
```

The devnet seed is shown once by `up` and is never persisted by the tooling;
the wallet password is a public throwaway value printed by `up`. Never reuse
that password for anything else.

## Prebuilt releases and installers

Each GitHub Release tag `vX.Y.Z` publishes:

| Target | Archive |
|--------|---------|
| Linux x86_64 (glibc) | `kostacon-v0.5.1-x86_64-unknown-linux-gnu.tar.gz` |
| Linux x86_64 (musl) | `kostacon-v0.5.1-x86_64-unknown-linux-musl.tar.gz` |
| macOS Intel | `kostacon-v0.5.1-x86_64-apple-darwin.tar.gz` |
| macOS Apple Silicon | `kostacon-v0.5.1-aarch64-apple-darwin.tar.gz` |
| Windows x86_64 | `kostacon-v0.5.1-x86_64-pc-windows-msvc.zip` |

Every archive contains the six binaries (`kostacond`, `kostacon-node` alias,
`kostacon-wallet-cli`, `kostacon-wallet-tui`, `kostacon-wallet-gui`,
`kostacon-devnet`, `kostacon-doctor`), `README.md`, `QUICKSTART.md`, `LICENSE`,
`RELEASE.txt` and the platform installer scripts. A release-wide `SHA256SUMS`
file is attached to the release. Checksum verification is mandatory in the
installers. Release signing is optional and not enabled by default; when no
detached signature is published, trust is anchored by HTTPS plus the SHA-256
checksum in `SHA256SUMS` (verify it independently if this matters to you).

### Linux and macOS

```sh
# Install the latest version into ~/.local/bin
curl -fsSL https://raw.githubusercontent.com/mikky1sCp/KoStacon/main/install.sh | sh

# Pin a version, choose a directory or only print the plan
sh install.sh --version 0.5.1 --bin-dir "$HOME/.local/bin"
sh install.sh --dry-run
```

The script detects Linux x86_64 glibc vs musl (override with
`KOSTACON_LIBC=glibc|musl`), and macOS Intel vs ARM, downloads the archive and
`SHA256SUMS`, refuses to install on a checksum mismatch, installs all binaries,
adds the directory to your shell profile when needed, and prints the next
command. On macOS you can also unpack the matching `.tar.gz` from the releases
page or use the same script; a Homebrew tap is not required for v0.5.1.

### Windows

```powershell
powershell -ExecutionPolicy Bypass -File .\install.ps1
```

or double-click/run `install.bat` from an extracted release archive. The
script installs into `%LOCALAPPDATA%\KoStacon\bin` without admin rights, checks
SHA-256 against `SHA256SUMS`, updates the user PATH, and prints the next step.
Scoop/winget manifests are optional and not shipped in this release; the zip
archive can always be extracted manually.

### Docker

```sh
docker build -f docker/Dockerfile.node   -t kostacon/kostacon-node:0.5.1 .
docker build -f docker/Dockerfile.wallet -t kostacon/kostacon-wallet:0.5.1 .
docker compose up -d
docker compose exec faucet kostacon-devnet --dir /devnet/devnet faucet <kst1-address>
docker compose down -v
```

`docker-compose.yml` starts a node, a wallet tools container (CLI/TUI/GUI and
devnet binaries) and a faucet container. The node RPC/P2P ports are published on
`127.0.0.1` only. The compose node uses a fixed throwaway password and no RPC
token inside the compose network; do not expose it publicly.

## Build, test and run from source

Requirements: Rust stable (edition 2021; tested with rustc 1.99.1) and the
pinned dependencies from `Cargo.lock`. All commands work offline once cached.

```sh
cargo test --offline --locked --workspace --all-targets
cargo test --offline --locked -p kostacon-wallet-core --features test-support

# Release binaries
cargo build --offline --locked --release \
  -p kostacon-node --bin kostacond \
  -p kostacon-devnet \
  -p kostacon-wallet-cli -p kostacon-wallet-tui -p kostacon-wallet-gui

# Package a release archive for the host target (or pass --target/--bin-dir)
python3 scripts/package_release.py --target x86_64-unknown-linux-gnu --out dist
python3 scripts/package_release.py --skip-build --target <target> \
  --bin-dir target/<target>/release --out dist

# Documentation link check
python3 scripts/check_docs.py
```

Binaries are written to `target/release/` (on Windows add `.exe`).

## Local devnet (`kostacon-devnet`)

The devnet is a single loopback `kostacond` node, a throwaway encrypted
wallet and a faucet. It uses RPC `127.0.0.1:18081` and P2P
`127.0.0.1:18080` by default, matching the wallet defaults, so no RPC token or
configuration is needed.

```sh
kostacon-devnet up                 # node + wallet + 20 blocks; prints address + seed once
kostacon-devnet status             # node state, height, peers, wallet balance
kostacon-devnet faucet <address>   # send 10 test KST and mine 10 confirmation blocks
kostacon-devnet down               # ask for confirmation, stop node, delete devnet data
kostacon-devnet down --yes         # non-interactive cleanup
kostacon-devnet down --yes --keep-data
```

Options for `up`: `--blocks N`, `--listen ADDR`, `--rpc ADDR`, `--dir DIR`,
`--wallet-name NAME`, `--node-bin PATH`, `--node-url URL` (use an already
running node instead of spawning one), `--mine-to ADDRESS`. Global `--json`
prints machine-readable output. `up` is idempotent while the node is healthy.

`faucet` mines 10 blocks after sending because every wallet output (including
non-coinbase receives) locks until 10 confirmations; the recipient can spend
the test coins immediately.

## Diagnostics (`kostacon-doctor`)

```text
KoStacon doctor v0.5.1 (TESTNET ONLY)
Node: http://127.0.0.1:18081
[OK]   Node reachable     getinfo answered (height 20, 0 peers)
[OK]   Version            node 0.5.1, wallet tools 0.5.1; protocol 0.3.0, RPC API v3
[OK]   RPC API            api_version=3, protocol_version=0.3.0
[OK]   Chain height       height 20, mempool 0 transaction(s)
[WARN] Peers              0 connected peer(s)
[OK]   Wallet             1 wallet(s); default: devnet
[OK]   Local devnet       state in ~/.kostacon/devnet: ...
Overall: WARN (exit 0)
```

`kostacon-doctor --json` returns the same checks as structured data for scripts
and bug reports. Exit code is `0` for OK/WARN and `1` when any check fails.
Checks cover node reachability, version/protocol/RPC compatibility, chain
height, peers, wallet data directory/settings and local devnet state.

## Wallet interfaces

* **CLI** (`kostacon-wallet-cli`): scriptable commands, `--json`, REPL with
  onboarding. Passwords come from a hidden prompt, `KOSTACON_WALLET_PASSWORD`,
  `--password-file` or `--password-stdin` - never `--password`.
* **TUI** (`kostacon-wallet-tui`): Dashboard, Send, Receive (terminal QR),
  History, Subaddresses, Contacts, Settings, Help and onboarding. Press `d` on
  onboarding to start a local devnet instead of using an existing node.
* **GUI** (`kostacon-wallet-gui`): loopback-only web app served on `127.0.0.1`
  with a random per-process token. First-run onboarding detects an unreachable
  node and offers **Start local devnet**; after creating/restoring/importing a
  wallet it sends 10 test KST from the devnet faucet. See
  [docs/screenshots/gui-onboarding.png](docs/screenshots/gui-onboarding.png).

Errors in all three interfaces use the shared `humanize` mapping: for example,
a stopped node gives a short title plus "Run `kostacon-devnet up` ... or run
`kostacon-doctor`", wrong password explains that passwords are case-sensitive
and how to restore, invalid addresses mention `kst1`/`ksub1`, and insufficient
funds explains the 10-block unlock rule and the devnet faucet.

## Documentation

* [QUICKSTART.md](QUICKSTART.md) - 5-minute install to first test transaction.
* [USER_GUIDE.md](USER_GUIDE.md) - full create, receive, send, restore, backup,
  contacts, settings and troubleshooting workflows for all three interfaces.
* [FAQ.md](FAQ.md) - common questions about testnet, devnet, errors, backups,
  Docker, Windows and privacy.
* [SECURITY.md](SECURITY.md) - seed/password storage, auto-lock, devnet and
  installer security notes, threat review, compromise checklist.
* [CHANGELOG.md](CHANGELOG.md) - release history and v0.5.1 verification notes.
* [crates/kostacon-wallet-gui/API.md](crates/kostacon-wallet-gui/API.md) - GUI
  loopback HTTP API reference including `/api/devnet/*` and error `hint`.
* [docs/RPC.md](docs/RPC.md) - full node JSON-RPC v3 reference.
* [docs/UX_ARCHITECTURE.md](docs/UX_ARCHITECTURE.md) - wallet UX layers and
  flows.
* [docs/DEMO.md](docs/DEMO.md) - screenshots and TUI demo generation.
* [docs/TEST_PLAN.md](docs/TEST_PLAN.md), [docs/TRACEABILITY.md](docs/TRACEABILITY.md),
  [docs/INVARIANTS.md](docs/INVARIANTS.md) - protocol and UX verification.
* [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md), [docs/THREAT_MODEL.md](docs/THREAT_MODEL.md),
  [docs/TESTNET.md](docs/TESTNET.md), [docs/MIGRATION.md](docs/MIGRATION.md) -
  node/network/operator documentation.
* [docs/README_v0.4.0.md](docs/README_v0.4.0.md) - archived v0.4.0 README.

## Out of scope for v0.5.1

* Tokens, smart contracts, NFTs, governance, exchange/rate integration - no
  protocol changes; planned for later releases only.
* A public testnet, mobile client, hardware wallet, auto-update or telemetry.
* Protocol, schema, RPC API, wallet format or cryptography changes - v0.5.1 is
  distribution and onboarding tooling only.
* A Homebrew tap, Scoop/Winget manifests, signed Windows MSI installers and
  detached release signatures - documented as optional/not shipped; the
  scripts, archives and checksums are the supported path.

## License

See [LICENSE](LICENSE) and third-party notices (including the QR encoder port
attribution) in `crates/kostacon-wallet-core/NOTICE.md`.
