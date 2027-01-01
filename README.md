# KoStacon v0.7.0 - Audit & Stabilization Release

[![CI](https://github.com/mikky1sCp/KoStacon/actions/workflows/ci.yml/badge.svg)](https://github.com/mikky1sCp/KoStacon/actions/workflows/ci.yml)
[![codecov](https://codecov.io/gh/mikky1sCp/KoStacon/branch/main/graph/badge.svg)](https://codecov.io/gh/mikky1sCp/KoStacon)
[![nightly fuzz + mutation](https://github.com/mikky1sCp/KoStacon/actions/workflows/nightly.yml/badge.svg)](https://github.com/mikky1sCp/KoStacon/actions/workflows/nightly.yml)

KoStacon is a privacy-focused proof-of-work blockchain written in Rust.
**v0.7.0 is the Audit & Stabilization Release**: it fixes internal-review
findings in the mempool/RBF, RPC, P2P and SPV code, adds the audit-readiness
crate and documentation, formalizes the protocol freeze, strengthens
test/CI/docs gates, and ships the software for a public testnet and local
rehearsal (`--network testnet`, `kostacon-faucet`, `kostacon-explorer`,
`kostacon-testnet-health`, Docker rehearsal). It adds no new chain features,
asset types, tokens, contracts, VM, NFTs or governance, and no proof
aggregation, algebraic batch verification, GPU acceleration or
hardware-wallet implementation. All v0.7.0 changes preserve the frozen
transaction/block/P2P/RPC/storage formats.

> **UNAUDITED TESTNET ONLY - NOT FOR REAL FUNDS.** No external audit has been
> commissioned or completed for v0.7.0. `kostacon-audit` records
> `AuditStatus::NotCommissioned`, release posture `UnauditedTestnet`, and all
> Kani obligations as `NotRun`; no machine-checked proof is claimed. Internal
> review findings AUD-001..AUD-008 are fixed with regression tests. The
> human-readable protocol identity is `0.7.0`; transaction/block format v3,
> P2P protocol 3, RPC API v4 (v3 accepted), storage schema `"4"` and wallet
> file v3 are unchanged. Testnet coins have no real value. See
> [SECURITY.md](SECURITY.md), [docs/AUDIT_PACKAGE.md](docs/AUDIT_PACKAGE.md),
> [docs/AUDIT_REPORT.md](docs/AUDIT_REPORT.md) and
> [docs/FORMAL_VERIFICATION.md](docs/FORMAL_VERIFICATION.md).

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

### Public testnet preset (one line)

v0.7.0 ships the testnet client software with built-in bootstrap defaults:

```sh
KOSTACOND_WALLET_PASSWORD='choose-a-strong-test-password' \
  kostacond --network testnet
```

This selects the testnet datadir and the compiled-in seed list
(`seed1/2/3.testnet.kostacon.org:18080`, DNS seed
`seed.testnet.kostacon.org:18080`; override with
`KOSTACON_TESTNET_SEEDS`), starts P2P on `127.0.0.1:18080` and RPC on
`127.0.0.1:18081`. **The public hostnames are reserved defaults, not verified
live services.** The repository ships `kostacon-faucet`, `kostacon-explorer`
and `kostacon-testnet-health` for operators, plus a reproducible three-seed
Docker rehearsal. See [docs/TESTNET.md](docs/TESTNET.md). `--network mainnet`
is rejected: v0.7.0 is testnet-only.

## What's new in v0.7.0

| Area | Delivered |
|------|-----------|
| Internal findings | AUD-001..AUD-008 fixed with regression tests: atomic RBF capacity failure, bounded RBF history (`MAX_RBF_HISTORY = 1024`), unknown snapshot version rejection, JSON-safe RBF snapshot encoding, RPC batch/connection/deadline/admin hardening, P2P frame preallocation/buffer release/`listen_addr` validation, gossip hostname-resolution removal, and SPV proof-cache ordering with future-timestamp/duplicate-ring checks. See [docs/AUDIT_REPORT.md](docs/AUDIT_REPORT.md). |
| Audit readiness | New `kostacon-audit` crate (`AuditScope::v070`, `AuditReport::unaudited_v070`, formal harness register, fail-closed gate), [docs/AUDIT_PACKAGE.md](docs/AUDIT_PACKAGE.md), [docs/AUDIT_REPORT.md](docs/AUDIT_REPORT.md), [docs/FORMAL_VERIFICATION.md](docs/FORMAL_VERIFICATION.md), and [docs/BUG_BOUNTY.md](docs/BUG_BOUNTY.md). |
| Protocol freeze | v0.7.x freezes protocol identity, wire formats, consensus/mempool rules, RPC v4, schema v4 and wallet/subaddress formats; later changes require an explicit hard fork and CHANGELOG entry. See [PROTOCOL_FREEZE.md](PROTOCOL_FREEZE.md) and [docs/PROTOCOL_FREEZE.md](docs/PROTOCOL_FREEZE.md). |
| Public testnet software | `--network testnet` preset with built-in seed/DNS defaults and `KOSTACON_TESTNET_SEEDS`; new `kostacon-faucet` (persisted per-address/hourly limits, private node RPC), `kostacon-explorer` (public read-only RPC allowlist, no wallet reads), `kostacon-testnet-health`; `docker-compose.testnet.yml` and `docker/Dockerfile.testnet` three-seed rehearsal. |
| RPC hardening | JSON-RPC batches capped at 64 items and charged per item against the rate limit, concurrent connections capped at 64, absolute request/TLS read deadlines (HTTP 408), wallet-read methods classified as admin for mTLS gating. API v4/v3 behavior unchanged. |
| Mempool/storage fixes | Atomic replacement capacity planning, deterministic bounded RBF history on snapshot/restore/load, snapshot version rejection without mutating live state, and hex-string JSON encoding for the RBF replacement map (schema v4 unchanged). |
| Network/SPV hardening | Frame buffers grow only from received bytes and are released after large decode; `Version.listen_addr` bounded to 128 bytes; gossip accepts only IP literals and valid v3 `.onion` addresses; SPV cache is consulted only after full Merkle verification; future header timestamps and duplicate ring members are rejected. |
| Formal verification | Eight-obligation register: FV-01..FV-04 test-backed hypotheses (`HypothesisPassed`); FV-05..FV-08 have committed inline `#[cfg(kani)]` harnesses but Kani was unavailable, so outcomes are **`NotRun`** — **0 proven**. Prusti non-applicability documented. |
| Testing/CI/docs | GC tests for v0.7 fixes; CI `v7_depth`; nightly Kani job; coverage thresholds updated to global 92/88/96 and crypto 96/92; mutation threshold 85%; required-doc and link checker updated; packaging/installers include testnet binaries and new docs. |
| Carried forward from v0.6.0 | Rings `8..=32` (default 16), calibrated decoys, one-time subaddresses, parallel batch verification, persistent mempool/RBF, peer scoring/bans, watch-only RPCs, SPV validation/pipelining, opt-in cover traffic, RPC API v4 and storage schema v4. No new chain feature was added in v0.7.0. |

The software version is `0.7.0` (daemon agent `kostacond/0.7.0`, SPV agent
`kostacon-spv/0.7.0`); `PROTOCOL_VERSION` is `0.7.0`, `TX_VERSION` and
`BLOCK_VERSION` are 3, `P2P_PROTOCOL_VERSION` is 3, the RPC API is v4 (v3
compatible) and the storage schema is `"4"`. v0.6.x datadirs and wallets need
no migration; the v0.5.x -> v0.6.0 schema v3 -> v4 path still applies. See
[MIGRATION.md](docs/MIGRATION.md).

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
             | protocol 0.7.0       | <---- loopback ----------> | up / faucet / status |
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

| Crate | Status in v0.7.0 | Responsibility |
|-------|------------------|----------------|
| `kostacon-crypto` | **hardened/unchanged math** | Ristretto255, CLSAG and Bulletproof math unchanged; adds FV-08 pure worker-count helper for the Kani harness; ring sizes `8..=32` and parallel batch verification retained |
| `kostacon-core` | **hardened** | RBF capacity atomicity, bounded RBF history, snapshot version enforcement and JSON-safe RBF encoding; v3 types/encodings and consensus math unchanged |
| `kostacon-storage` | **hardened** | Schema `"4"` unchanged; JSON-safe RBF metadata encoding, mempool snapshot version/history enforcement on load; migrations unchanged |
| `kostacon-wallet` | retained | Calibrated gamma decoy policy, one-time subaddresses, watch-only module, cached scan keys; wallet file v3 |
| `kostacon-net` | **hardened** | P2P protocol 3 wire unchanged; bounded frame allocation/buffer release, bounded/validated `listen_addr`, IP/onion-only gossip; scoring and bans retained |
| `kostacon-rpc` | **hardened** | API v4 with v3 compatibility; batch item/connection caps, per-item rate charging, absolute request/TLS deadlines, wallet-read admin mTLS gating; methods unchanged |
| `kostacon-node` | **extended** | `--network testnet` preset, testnet bootstrap defaults, v0.7 hardening integration; agent string `kostacond/0.7.0` |
| `kostacon-spv` | **hardened** | Cache consulted only after full Merkle verification, future-timestamp bound and duplicate-ring-member rejection; agent `kostacon-spv/0.7.0` |
| `kostacon-audit` | **new** | Audit scope/report/gate, internal finding register AUD-001..008, formal-verification obligation register and honesty tests |
| `kostacon-testnet` | **new** | Testnet config seeds/DNS/env override, `kostacon-faucet`, `kostacon-explorer`, `kostacon-testnet-health` and shared bounded HTTP helpers |
| `kostacon-test-utils` | retained | Deterministic fixtures pin ring size 8 so existing tests stay stable |
| `kostacon-wallet-core`, `-cli`, `-tui`, `-gui` | retained | UX unchanged; version `0.7.0` |
| `kostacon-devnet` | retained | Local devnet tooling unchanged from v0.6.0 |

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
| Linux x86_64 (glibc) | `kostacon-v0.7.0-x86_64-unknown-linux-gnu.tar.gz` |
| Linux x86_64 (musl) | `kostacon-v0.7.0-x86_64-unknown-linux-musl.tar.gz` |
| macOS Intel | `kostacon-v0.7.0-x86_64-apple-darwin.tar.gz` |
| macOS Apple Silicon | `kostacon-v0.7.0-aarch64-apple-darwin.tar.gz` |
| Windows x86_64 | `kostacon-v0.7.0-x86_64-pc-windows-msvc.zip` |

Every archive contains the release binaries (`kostacond`, `kostacon-node`
alias, `kostacon-wallet-cli`, `kostacon-wallet-tui`, `kostacon-wallet-gui`,
`kostacon-devnet`, `kostacon-doctor`, `kostacon-faucet`, `kostacon-explorer`,
`kostacon-testnet-health`), `README.md`, `QUICKSTART.md`, the security, audit
and freeze documents, `LICENSE`, `RELEASE.txt` and the platform installer
scripts. A release-wide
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
sh install.sh --version 0.7.0 --bin-dir "$HOME/.local/bin"
sh install.sh --dry-run
```

The script detects Linux x86_64 glibc vs musl (override with
`KOSTACON_LIBC=glibc|musl`), and macOS Intel vs ARM, downloads the archive and
`SHA256SUMS`, refuses to install on a checksum mismatch, installs all binaries,
adds the directory to your shell profile when needed, and prints the next
command. On macOS you can also unpack the matching `.tar.gz` from the releases
page or use the same script; a Homebrew tap is not required for v0.7.0.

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
docker build -f docker/Dockerfile.node   -t kostacon/kostacon-node:0.7.0 .
docker build -f docker/Dockerfile.wallet -t kostacon/kostacon-wallet:0.7.0 .
docker compose up -d
docker compose exec faucet kostacon-devnet --dir /devnet/devnet faucet <kst1-address>
docker compose down -v
```

`docker-compose.yml` starts a node, a wallet tools container (CLI/TUI/GUI and
devnet binaries) and a faucet container. The node RPC/P2P ports are published on
`127.0.0.1` only. The compose node uses a fixed throwaway password and no RPC
token inside the compose network; do not expose it publicly.

For the v0.7.0 three-seed testnet rehearsal (nodes + `kostacon-faucet` +
`kostacon-explorer`, all host ports loopback-only):

```sh
docker compose -f docker-compose.testnet.yml up -d --build
curl http://127.0.0.1:28183/status
curl http://127.0.0.1:28185/api/status
kostacon-testnet-health --target a=http://127.0.0.1:28181 \
  --target b=http://127.0.0.1:28182 --target c=http://127.0.0.1:28184
docker compose -f docker-compose.testnet.yml down -v
```

See [docs/TESTNET.md](docs/TESTNET.md) for faucet/explorer API details and
public-deployment caveats.

## Build, test and run from source

Requirements: Rust stable (edition 2021; tested with rustc 1.99.1) and the
pinned dependencies from `Cargo.lock`. All commands work offline once cached.

```sh
cargo test --offline --locked --workspace --all-targets
cargo test --offline --locked -p kostacon-wallet-core --features test-support

# v0.6 inherited depth suites (also run by CI)
cargo test --offline --locked -p kostacon-crypto --test v6_batch_ring
cargo test --offline --locked -p kostacon-node --test v6_core_mempool
cargo test --offline --locked -p kostacon-node --features cover_traffic --test v6_features cover_traffic
cargo test --offline --locked -p kostacon-wallet --test v6_privacy_stats

# v0.7 audit/stabilization suites (also run by CI's v7_depth job)
cargo test --offline --locked -p kostacon-audit
cargo test --offline --locked -p kostacon-testnet
cargo test --offline --locked -p kostacon-core --test v7_mempool_hardening
cargo test --offline --locked -p kostacon-net --test frame_bound_probe
cargo test --offline --locked -p kostacon-rpc --lib
cargo test --offline --locked -p kostacon-spv --test integration

# Release binaries
cargo build --offline --locked --release \
  -p kostacon-node --bin kostacond \
  -p kostacon-devnet \
  -p kostacon-testnet --bins \
  -p kostacon-wallet-cli -p kostacon-wallet-tui -p kostacon-wallet-gui

# Package a release archive for the host target (or pass --target/--bin-dir)
python3 scripts/package_release.py --target x86_64-unknown-linux-gnu --out dist
python3 scripts/package_release.py --skip-build --target <target> \
  --bin-dir target/<target>/release --out dist

# Documentation link check
python3 scripts/check_docs.py
```

Binaries are written to `target/release/` (on Windows add `.exe`).

The latest recorded measurements are the v0.6.0 engineering numbers carried
forward unchanged for v0.7.0 (no cryptographic, decoy or consensus algorithm
changed): batch verification N=1/10/100/1000, SPV 100,000-header sync at
267.9 ms on the benchmark host, scanning and load in
[docs/BENCHMARKS.md](docs/BENCHMARKS.md); quantitative privacy analysis in
[docs/PRIVACY_ANALYSIS.md](docs/PRIVACY_ANALYSIS.md). Formal verification did
not run in packaging (Kani unavailable): 0 proven, 4 test-backed hypotheses,
4 Kani harnesses `NotRun`. See [docs/FORMAL_VERIFICATION.md](docs/FORMAL_VERIFICATION.md)
and [docs/AUDIT_REPORT.md](docs/AUDIT_REPORT.md). No external audit has
occurred.

## Upgrading an existing datadir

**From v0.6.0 to v0.7.0:** no migration is required. The schema remains
`"4"`, wire formats are unchanged and wallet files remain v3. Back up first
and keep the testnet/unaudited warning.

**From v0.5.x (schema `"3"`):** v0.7.0 does not open a schema `"3"` datadir
until the explicit additive migration runs. Stop the node, back up the whole
datadir (including `chain.sqlite-wal`/`-shm`), then run the migration with the
v0.7.0 binary and restart:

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
KoStacon doctor v0.7.0 (TESTNET ONLY)
Node: http://127.0.0.1:18081
[OK]   Node reachable     getinfo answered (height 20, 0 peers)
[OK]   Version            node 0.7.0, wallet tools 0.7.0; protocol 0.7.0 (expected 0.7.0), RPC API v4
[OK]   RPC API            api_version=4, protocol_version=0.7.0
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
* [SECURITY.md](SECURITY.md) - seed/password storage, v0.7.0 threat review
  (rings, decoys, RBF, watch-only, cover traffic, peer scoring), compromise
  checklist and safe operating checklist.
* [CHANGELOG.md](CHANGELOG.md) - release history and v0.7.0 verification notes.
* [crates/kostacon-wallet-gui/API.md](crates/kostacon-wallet-gui/API.md) - GUI
  loopback HTTP API reference including `/api/devnet/*` and error `hint`.
* [docs/RPC.md](docs/RPC.md) - full node JSON-RPC v4 reference (v3 requests
  accepted), including watch-only, peer, RBF and migration notes.
* [docs/MIGRATION.md](docs/MIGRATION.md) - v0.5.x -> v0.7.0 compatibility matrix
  and schema v3 -> v4 runbook.
* [docs/BENCHMARKS.md](docs/BENCHMARKS.md) - v0.7.0 benchmark results,
  methodology and non-claims.
* [docs/PRIVACY_ANALYSIS.md](docs/PRIVACY_ANALYSIS.md) - v0.7.0 quantitative
  privacy analysis (engineering analysis, not an audit).
* [docs/AUDIT_PACKAGE.md](docs/AUDIT_PACKAGE.md) - v0.7.0 audit package and
  assurance gaps (not evidence that an audit occurred).
* [docs/AUDIT_REPORT.md](docs/AUDIT_REPORT.md) - honest audit status
  (`NotCommissioned`) and internal findings AUD-001..AUD-008 with regression
  tests.
* [docs/FORMAL_VERIFICATION.md](docs/FORMAL_VERIFICATION.md) - FV-01..FV-08
  register, committed Kani harnesses (`NotRun`) and fallback evidence.
* [docs/BUG_BOUNTY.md](docs/BUG_BOUNTY.md) - disclosure/bounty scope, severity,
  process and safe harbor.
* [docs/PROTOCOL_FREEZE.md](docs/PROTOCOL_FREEZE.md) - frozen v0.7.x protocol
  surface and hard-fork process.
* [docs/SPEC.md](docs/SPEC.md), [docs/INVARIANTS.md](docs/INVARIANTS.md),
  [docs/TRACEABILITY.md](docs/TRACEABILITY.md),
  [docs/THREAT_MODEL.md](docs/THREAT_MODEL.md) - protocol specification,
  invariants, verification traceability and threat model.
* [docs/HARDWARE_WALLET.md](docs/HARDWARE_WALLET.md) - design-only hardware
  signer interface planned for a later release; **not implemented in v0.7.0**.
* [docs/UX_ARCHITECTURE.md](docs/UX_ARCHITECTURE.md) - wallet UX layers and
  flows; [docs/DEMO.md](docs/DEMO.md) - screenshots and TUI demo generation.
* [docs/TEST_PLAN.md](docs/TEST_PLAN.md), [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md),
  [docs/TESTNET.md](docs/TESTNET.md) - test strategy, architecture and
  node/network/operator documentation.
* [docs/README_v0.4.0.md](docs/README_v0.4.0.md) - archived v0.4.0 README.

## Out of scope for v0.7.0

* Tokens, smart contracts, NFTs, governance, exchange/rate integration - no new
  asset types or protocol changes for them.
* Proof aggregation, algebraic batch verification, GPU PoUW acceleration, a
  hardware-wallet implementation, a mobile client, auto-update or telemetry.
  Batch verification is parallel fan-out only; the hardware-signer interface
  is a design plan.
* Mainnet readiness, real-value custody or a completed external audit -
  v0.7.0 is unaudited testnet-only software. The public testnet preset,
  faucet, explorer and health tool are shipped, but the public hostnames are
  reserved defaults and hosting/DNS/TLS operation is an operator task; no
  external audit has been commissioned. A separate independent audit is
  required before any mainnet consideration.
* A Homebrew tap, Scoop/Winget manifests, signed Windows MSI installers and
  detached release signatures - documented as optional/not shipped; the
  scripts, archives and checksums are the supported path.

## License

See [LICENSE](LICENSE) and third-party notices (including the QR encoder port
attribution) in [crates/kostacon-wallet-core/NOTICE.md](crates/kostacon-wallet-core/NOTICE.md).
