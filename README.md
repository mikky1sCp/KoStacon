# KoStacon v0.6.0 - Protocol Depth & Hardening Release

[![CI](https://github.com/mikky1sCp/KoStacon/actions/workflows/ci.yml/badge.svg)](https://github.com/mikky1sCp/KoStacon/actions/workflows/ci.yml)
[![codecov](https://codecov.io/gh/mikky1sCp/KoStacon/branch/main/graph/badge.svg)](https://codecov.io/gh/mikky1sCp/KoStacon)
[![nightly fuzz + mutation](https://github.com/mikky1sCp/KoStacon/actions/workflows/nightly.yml/badge.svg)](https://github.com/mikky1sCp/KoStacon/actions/workflows/nightly.yml)

KoStacon is a privacy-focused proof-of-work blockchain written in Rust.
**v0.6.0 is the Protocol Depth & Hardening Release**: it adds variable ring
sizes, wallet-driven calibrated decoy selection, one-time subaddresses,
parallel batch verification, a persistent mempool with RBF, peer scoring and
rate limiting, watch-only RPCs, SPV proof validation and header pipelining,
opt-in cover traffic and storage schema v4. It adds no new asset types,
tokens, contracts, VM, NFTs or governance, and no proof aggregation, algebraic
batch verification, GPU acceleration or hardware-wallet implementation.

> **Testnet only - not audited for real funds.** v0.6.0 raises the
> human-readable protocol identity to `0.6.0`, the RPC API to v4 (v3 requests
> are still accepted) and the storage schema to `"4"`. Transaction/block
> format v3, P2P protocol 3 (v0.5.x peers remain wire-compatible) and wallet
> file v3 are unchanged. Consensus now accepts ring sizes `8..=32` (wallet
> default 16), and wallet decoy selection changed; **a separate independent
> audit of these cryptographic and decoy changes is required before mainnet.**
> Coins have no real value. See [SECURITY.md](SECURITY.md).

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

## What's new in v0.6.0

| Area | Delivered |
|------|-----------|
| Rings | Consensus accepts any per-input ring size `8..=32` (wallet default 16; presets 8/16/32), carried implicitly by the input's ring length. The wallet degrades on young chains but never below 8. Transaction/block encoding is unchanged; rings 17..=32 need v0.6.0 validators. |
| Decoys | Wallet-driven calibrated gamma selection: method-of-moments calibration over at least 256 outputs, age-first sampling with a uniform output inside the chosen age bucket, minimum age 10, temporal cap `max(10, height/10)` plus 0..=32 jitter per input, and an unbounded fallback. Wallet policy only; consensus does not validate decoy ages. |
| Subaddresses | One-time subaddress per index with independent view/spend keys (`allocate_one_time_subaddress`); no shared public key material with the main address or between subaddresses. |
| Batch verification | Parallel fan-out of the unchanged CLSAG and Bulletproof verifiers (batch = logical AND of independent checks; worker panic = failure). **Not** algebraic batching and **not** proof aggregation; no wire-format change. |
| Mempool, RBF, storage | Schema v4 adds `mempool`, `peer_scores` and `schema_migrations`. Pending transactions persist across restarts with TTL/eviction and corrupt-snapshot handling. RBF via `sendrawtransaction` requires an identical key-image set and a strictly higher public fee tier; old-to-new txid mapping is kept. |
| Network hardening | Peer scoring (valid +1, handshake -10, violation/rate-limit -25, ban at <= 0 for 3600 s), persisted bans, per-connection token bucket (default 200 msg/s, burst 400), `getpeerscores`/`banpeer` RPCs, partition/healing and DDoS tests. |
| Watch-only | `createwatchwallet`, `watchonlyaddaddress`, `watchonlyoutputs`, `watchonlybalance` and `watchonlysend` (always refused). Sees outputs and gross balance; cannot know spent status (no spend key) and cannot spend. In-memory only. |
| SPV | Validates output range proofs, the fee-offset proof and Pedersen balance; verified-proof cache; pipelined header requests. Benchmark: 100,000 headers over loopback TCP in 267.9 ms ([docs/BENCHMARKS.md](docs/BENCHMARKS.md)). |
| Cover traffic | Opt-in at compile time (`cover_traffic`) **and** at run time (`--cover-traffic`): a real self-transfer from the same wallet builder, default 1 KST and configurable in atomic units via `--cover-traffic-amount-atomic <N>` (0 skips every tick), default 60 s via `--cover-traffic-interval <SECS>`, `10 * MIN_FEE` reserve; statistical test added. Off by default. |
| RPC / schema | RPC API v4 accepting v3 requests (`SUPPORTED_API_VERSIONS = [4, 3]`), new watch-only and peer methods, storage schema `"4"`, wallet file v3 unchanged. |
| Assurance | Kani was not available/run; manual proofs and property/differential/statistical tests are the claimed assurance. New `batch` fuzz target and RPC fuzz coverage, CI `v6_depth` and Criterion compile jobs, [docs/BENCHMARKS.md](docs/BENCHMARKS.md), [docs/PRIVACY_ANALYSIS.md](docs/PRIVACY_ANALYSIS.md), [docs/AUDIT_PACKAGE.md](docs/AUDIT_PACKAGE.md); hardware-wallet interface is design-only ([docs/HARDWARE_WALLET.md](docs/HARDWARE_WALLET.md)). |

The software version is `0.6.0` (daemon agent `kostacond/0.6.0`, SPV agent
`kostacon-spv/0.6.0`); `PROTOCOL_VERSION` is `0.6.0`, `TX_VERSION` and
`BLOCK_VERSION` are 3, `P2P_PROTOCOL_VERSION` is 3, the RPC API is v4 (v3
compatible) and the storage schema is `"4"`. See
[MIGRATION.md](docs/MIGRATION.md) before upgrading an existing datadir.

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
   |    kostacon-wallet   |                        | JSON-RPC v4 client   |
   | BIP39, Argon2id,     |                        | getblockcount,       |
   | AEAD, subaddresses   |                        | getblock, sendrawtx  |
   +----------------------+                        +----------+-----------+
                                                              |
                        +-------------------------------------+------------------+
                        |                                                    |
             +----------v-----------+                            +-----------v----------+
             |   kostacond node     |                            |   kostacon-devnet    |
             | protocol 0.6.0       | <---- loopback ----------> | up / faucet / status |
             | RPC API v4 (v3 ok)   |      127.0.0.1:18081       | down                 |
             +----------------------+                            +----------------------+
```

The wallet is **local**: it fetches active-chain blocks over JSON-RPC, scans
outputs and signs transactions on the user's machine. Private keys never go to
the node. No cloud sync, telemetry or exchange-rate service is used. The GUI
binds `127.0.0.1` only and calls only its loopback API. The node additionally
offers a view-key-only watch-only RPC surface and SPV clients validate proofs
without the UTXO set; neither is a hardware signer.

### Workspace crates

| Crate | Status in v0.6.0 | Responsibility |
|-------|------------------|----------------|
| `kostacon-crypto` | **extended** | Unchanged Ristretto255, CLSAG and Bulletproof math; adds parallel batch-verification helpers and ring sizes up to 32 |
| `kostacon-core` | **extended** | Ring policy `8..=32`, RBF mempool policy and snapshot, batch-backed validation; v3 types/encodings and consensus math unchanged |
| `kostacon-storage` | **extended** | SQLite schema `"4"`: additive `migrate_v3_to_v4`, `mempool`, `peer_scores` and `schema_migrations` tables; v2 archival path lands on schema 4 |
| `kostacon-wallet` | **extended** | Calibrated gamma decoy policy with temporal window, one-time subaddresses, watch-only module, cached scan keys; wallet file v3 |
| `kostacon-net` | **extended** | P2P protocol 3 wire unchanged; peer scoring, persisted bans and per-connection token bucket |
| `kostacon-rpc` | **extended** | API v4 with v3 compatibility, watch-only/peer methods, admin method gating |
| `kostacon-node` | **extended** | Persistent mempool/RBF, watch-only RPCs, opt-in cover traffic, `--migrate-storage`; agent string `kostacond/0.6.0` |
| `kostacon-spv` | **extended** | Range-proof/fee-proof/Pedersen-balance validation, verified-proof cache, pipelined header requests; agent `kostacon-spv/0.6.0` |
| `kostacon-test-utils` | **updated** | Deterministic fixtures pin ring size 8 so existing tests stay stable |
| `kostacon-wallet-core`, `-cli`, `-tui`, `-gui` | version only | UX unchanged from v0.5.1 except version strings; version `0.6.0` |
| `kostacon-devnet` | **fixed** | Windows `down` now retries file locks and falls back to PowerShell `Stop-Process` |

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
    |-- node/                  node datadir (chain.sqlite - schema 4, node wallet)
    `-- wallet/                wallet-core home with the "devnet" wallet
```

The devnet seed is shown once by `up` and is never persisted by the tooling;
the wallet password is a public throwaway value printed by `up`. Never reuse
that password for anything else.

## Prebuilt releases and installers

Each GitHub Release tag `vX.Y.Z` publishes:

| Target | Archive |
|--------|---------|
| Linux x86_64 (glibc) | `kostacon-v0.6.0-x86_64-unknown-linux-gnu.tar.gz` |
| Linux x86_64 (musl) | `kostacon-v0.6.0-x86_64-unknown-linux-musl.tar.gz` |
| macOS Intel | `kostacon-v0.6.0-x86_64-apple-darwin.tar.gz` |
| macOS Apple Silicon | `kostacon-v0.6.0-aarch64-apple-darwin.tar.gz` |
| Windows x86_64 | `kostacon-v0.6.0-x86_64-pc-windows-msvc.zip` |

Every archive contains the release binaries (`kostacond`, `kostacon-node`
alias, `kostacon-wallet-cli`, `kostacon-wallet-tui`, `kostacon-wallet-gui`,
`kostacon-devnet`, `kostacon-doctor`), `README.md`, `QUICKSTART.md`,
`LICENSE`, `RELEASE.txt` and the platform installer scripts. A release-wide
`SHA256SUMS` file is attached to the release. Checksum verification is
mandatory in the installers. Release signing is optional and not enabled by
default; when no detached signature is published, trust is anchored by HTTPS
plus the SHA-256 checksum in `SHA256SUMS` (verify it independently if this
matters to you).

### Linux and macOS

```sh
# Install the latest version into ~/.local/bin
curl -fsSL https://raw.githubusercontent.com/mikky1sCp/KoStacon/main/install.sh | sh

# Pin a version, choose a directory or only print the plan
sh install.sh --version 0.6.0 --bin-dir "$HOME/.local/bin"
sh install.sh --dry-run
```

The script detects Linux x86_64 glibc vs musl (override with
`KOSTACON_LIBC=glibc|musl`), and macOS Intel vs ARM, downloads the archive and
`SHA256SUMS`, refuses to install on a checksum mismatch, installs all binaries,
adds the directory to your shell profile when needed, and prints the next
command. On macOS you can also unpack the matching `.tar.gz` from the releases
page or use the same script; a Homebrew tap is not required for v0.6.0.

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
docker build -f docker/Dockerfile.node   -t kostacon/kostacon-node:0.6.0 .
docker build -f docker/Dockerfile.wallet -t kostacon/kostacon-wallet:0.6.0 .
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

# v0.6 depth suites (also run by CI's v6_depth job)
cargo test --offline --locked -p kostacon-crypto --test v6_batch_ring
cargo test --offline --locked -p kostacon-node --test v6_core_mempool
cargo test --offline --locked -p kostacon-node --features cover_traffic --test v6_features cover_traffic
cargo test --offline --locked -p kostacon-wallet --test v6_privacy_stats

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

Published v0.6.0 measurements and their limits are in
[docs/BENCHMARKS.md](docs/BENCHMARKS.md) (batch verification N=1/10/100/1000,
SPV 100,000-header sync at 267.9 ms on the benchmark host, scanning, load) and
[docs/PRIVACY_ANALYSIS.md](docs/PRIVACY_ANALYSIS.md). Formal verification did
not run (Kani unavailable); see [docs/AUDIT_PACKAGE.md](docs/AUDIT_PACKAGE.md).

## Upgrading an existing datadir

v0.6.0 does not open a schema `"3"` datadir until the explicit additive
migration runs. Stop the node, back up the whole datadir (including
`chain.sqlite-wal`/`-shm`), then run the migration with the v0.6.0 binary and
restart:

```sh
kostacond --datadir <dir> --migrate-storage
```

The chain, outputs, key images, finality-halt record and operator metadata are
preserved; no resync is needed. There is no down migration, v0.5.x cannot open
schema 4, and the old in-memory mempool and peer reputation are not carried
over. Schema v2 uses the explicit archival `migrate_v2_to_v3` path (it now
lands on schema 4); schema v1 requires a fresh datadir. Details and the
compatibility matrix are in [docs/MIGRATION.md](docs/MIGRATION.md).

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
the test coins immediately. On Windows, `down` retries transient file locks
after stopping the node and falls back to PowerShell `Stop-Process` when
`taskkill` cannot stop it.

## Diagnostics (`kostacon-doctor`)

```text
KoStacon doctor v0.6.0 (TESTNET ONLY)
Node: http://127.0.0.1:18081
[OK]   Node reachable     getinfo answered (height 20, 0 peers)
[OK]   Version            node 0.6.0, wallet tools 0.6.0; protocol 0.6.0 (expected 0.6.0), RPC API v4
[OK]   RPC API            api_version=4, protocol_version=0.6.0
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
* **Watch-only RPC** (node): `createwatchwallet`, `watchonlyaddaddress`,
  `watchonlyoutputs`, `watchonlybalance` and the always-refused
  `watchonlysend`. View-key-only, in-memory, gross balance, cannot determine
  spent status and cannot spend. Not a hardware wallet.

Errors in all three wallet interfaces use the shared `humanize` mapping: for
example, a stopped node gives a short title plus "Run `kostacon-devnet up` ...
or run `kostacon-doctor`", wrong password explains that passwords are
case-sensitive and how to restore, invalid addresses mention `kst1`/`ksub1`,
and insufficient funds explains the 10-block unlock rule and the devnet faucet.

## Documentation

* [QUICKSTART.md](QUICKSTART.md) - 5-minute install to first test transaction.
* [USER_GUIDE.md](USER_GUIDE.md) - full create, receive, send, restore, backup,
  contacts, settings and troubleshooting workflows for all three interfaces.
* [FAQ.md](FAQ.md) - common questions about testnet, devnet, errors, backups,
  Docker, Windows and privacy.
* [SECURITY.md](SECURITY.md) - seed/password storage, v0.6.0 threat review
  (rings, decoys, RBF, watch-only, cover traffic, peer scoring), compromise
  checklist and safe operating checklist.
* [CHANGELOG.md](CHANGELOG.md) - release history and v0.6.0 verification notes.
* [crates/kostacon-wallet-gui/API.md](crates/kostacon-wallet-gui/API.md) - GUI
  loopback HTTP API reference including `/api/devnet/*` and error `hint`.
* [docs/RPC.md](docs/RPC.md) - full node JSON-RPC v4 reference (v3 requests
  accepted), including watch-only, peer, RBF and migration notes.
* [docs/MIGRATION.md](docs/MIGRATION.md) - v0.5.x -> v0.6.0 compatibility matrix
  and schema v3 -> v4 runbook.
* [docs/BENCHMARKS.md](docs/BENCHMARKS.md) - v0.6.0 benchmark results,
  methodology and non-claims.
* [docs/PRIVACY_ANALYSIS.md](docs/PRIVACY_ANALYSIS.md) - v0.6.0 quantitative
  privacy analysis (engineering analysis, not an audit).
* [docs/AUDIT_PACKAGE.md](docs/AUDIT_PACKAGE.md) - v0.6.0 external-audit
  package and assurance gaps (not evidence that an audit occurred).
* [docs/SPEC.md](docs/SPEC.md), [docs/INVARIANTS.md](docs/INVARIANTS.md),
  [docs/TRACEABILITY.md](docs/TRACEABILITY.md),
  [docs/THREAT_MODEL.md](docs/THREAT_MODEL.md) - protocol specification,
  invariants, verification traceability and threat model.
* [docs/HARDWARE_WALLET.md](docs/HARDWARE_WALLET.md) - design-only hardware
  signer interface planned for a later release; **not implemented in v0.6.0**.
* [docs/UX_ARCHITECTURE.md](docs/UX_ARCHITECTURE.md) - wallet UX layers and
  flows; [docs/DEMO.md](docs/DEMO.md) - screenshots and TUI demo generation.
* [docs/TEST_PLAN.md](docs/TEST_PLAN.md), [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md),
  [docs/TESTNET.md](docs/TESTNET.md) - test strategy, architecture and
  node/network/operator documentation.
* [docs/README_v0.4.0.md](docs/README_v0.4.0.md) - archived v0.4.0 README.

## Out of scope for v0.6.0

* Tokens, smart contracts, NFTs, governance, exchange/rate integration - no new
  asset types or protocol changes for them.
* Proof aggregation, algebraic batch verification, GPU PoUW acceleration, a
  hardware-wallet implementation, a mobile client, auto-update or telemetry.
  Batch verification is parallel fan-out only; the hardware-signer interface
  is a design plan.
* A public testnet, mainnet readiness or an external audit - v0.6.0 is
  testnet-only and a separate independent audit of the cryptographic and decoy
  changes is required before mainnet.
* A Homebrew tap, Scoop/Winget manifests, signed Windows MSI installers and
  detached release signatures - documented as optional/not shipped; the
  scripts, archives and checksums are the supported path.

## License

See [LICENSE](LICENSE) and third-party notices (including the QR encoder port
attribution) in [crates/kostacon-wallet-core/NOTICE.md](crates/kostacon-wallet-core/NOTICE.md).
