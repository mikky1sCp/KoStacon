# KoStacon v0.4.0

[![CI](https://github.com/mikky1sCp/KoStacon/actions/workflows/ci.yml/badge.svg)](https://github.com/mikky1sCp/KoStacon/actions/workflows/ci.yml)
[![codecov](https://codecov.io/gh/mikky1sCp/KoStacon/branch/main/graph/badge.svg)](https://codecov.io/gh/mikky1sCp/KoStacon)
[![nightly fuzz + mutation](https://github.com/mikky1sCp/KoStacon/actions/workflows/nightly.yml/badge.svg)](https://github.com/mikky1sCp/KoStacon/actions/workflows/nightly.yml)

KoStacon is a privacy-focused proof-of-work blockchain written in Rust: a full
node, embedded wallet, P2P network, pluggable consensus, SQLite storage,
JSON-RPC server and SPV client. It is an **audit-ready release candidate for a
test network**; it has **not** been independently audited and is not safe for
real value.

The workspace has nine crates (including the non-published `kostacon-test-utils`),
pinned offline dependencies, no async runtime
and no workspace `unsafe` code (`#![forbid(unsafe_code)]` in every library,
daemon and benchmark). See [docs/AUDIT_PACKAGE.md](docs/AUDIT_PACKAGE.md) for
the complete review entry point and explicit non-claims.

## Architecture

```text
                    operator / wallet client
                              |
             JSON-RPC 2.0 API v3 (+ optional TLS / mTLS, bearer, rate limit)
                              |
                 +------------v-------------+
                 |        kostacon-node     |
                 | kostacond / NodeService  |
                 | NodeRpcBackend / RpcServer|
                 +--+--------+--------+-----+
                    |        |        |
          +---------v-+ +----v----+ +-v----------+
          | wallet    | | storage | | net        |
          | BIP39,    | | SQLite  | | TCP / Tor  |
          | keys,     | | schema  | | SOCKS5,    |
          | gamma     | | v3      | | P2P v3,    |
          | decoys,   | |         | | Dandelion++,|
          | Argon2id  | |         | | SPV proofs |
          +-----+-----+ +----+----+ +-----+------+
                |              |          |
                +------+-------+----------+
                       |
              +--------v---------+
              |   kostacon-core  |
              | types, /v3 hash, |
              | validation,      |
              | LWMA, mempool,   |
              | ConsensusEngine  |
              | (Sha256Pow /     |
              |  PouwEngine)     |
              +--------+---------+
                       |  (+ kostacon-crypto: Pedersen,
                       |   CLSAG, Bulletproofs, stealth,
                       |   subaddress, key images, coinbase)
              +--------v---------+
              | kostacon-spv     |
              | headers, Merkle  |
              | proofs, view scan|
              +------------------+
```

`kostacon-rpc` is the HTTP/TLS transport used by `kostacon-node`; the SPV crate
is a separate header-only client. Detailed boundaries, runtime flows and trust
zones are in [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md).

| Crate | Responsibility |
|-------|----------------|
| `kostacon-crypto` | Ristretto255 privacy primitives: Pedersen `C = vH + yG`, CLSAG rings 8..=16, single-value 64-bit Bulletproofs, stealth addresses, `kst1`/`ksub1` subaddresses, key images, confidential-coinbase Schnorr proof |
| `kostacon-core` | Version-3 types and encodings, validation, LWMA/cost-aware LWMA, mempool, chain state, `ConsensusEngine` (`Sha256Pow`, feature-gated real `PouwEngine`), storage trait |
| `kostacon-storage` | SQLite schema `"3"`, atomic chain updates, decoy/unlock indexes, persistent finality halt, extended integrity checks, explicit archival v2 → v3 migration |
| `kostacon-wallet` | BIP39, deterministic main/subaddresses, gamma decoy selection, scanning/balance, private transaction builder, Argon2id + AES-256-GCM v3 wallets, CSV/JSON history, encrypted export/import |
| `kostacon-net` | `Transport` abstraction (TCP default, Tor SOCKS5 behind feature `tor`), P2P v3 length-prefixed JSON, headers-first sync, epoch Dandelion++ with per-hop `p_fluff`, SPV proof hook, eclipse limits |
| `kostacon-rpc` | HTTP/1.1 JSON-RPC 2.0 API v3, optional rustls TLS/mTLS, bearer auth, per-IP rate limiting, `/health`, `/ready`, `/metrics` |
| `kostacon-node` | Wiring: chain tree/fork choice/finality guard, wallet/mining operations, P2P callbacks, RPC backend, CLI daemon, optional cover traffic |
| `kostacon-spv` | Header-only SPV client with PoW/PoUW/difficulty validation, Merkle inclusion proofs, transaction validation without UTXO set, view-key output scanning |
| `kostacon-test-utils` | Test-only fixtures, in-memory storage/transport mocks, fixed-seed property harness and deterministic fuzz-corpus utilities |

## What is new in v0.4.0 (from v0.3.0)

v0.4.0 is the **Test Coverage & Hardening Release**: no protocol, API, schema
or wallet-format changes. The protocol remains `0.3.0` (P2P protocol 3, RPC API
3, transaction/block version 3, storage schema `"3"`).

* `kostacon-test-utils` with `TestFixture`, `MockStorage`, `MockTransport`,
  `PropertyTestHarness` and `FuzzCorpus`.
* 10+ fixed-seed property tests per crypto/consensus/decoy/parser family,
  independent differential verifiers for CLSAG, Bulletproofs, Pedersen and
  Schnorr, and a 20,000-sample gamma KS/chi-square suite.
* Fuzz targets for transactions, blocks, P2P frames, RPC, storage, SPV and
  `.onion`; deterministic 1,000-seed-per-target corpus generator.
* CI jobs for fmt, clippy, feature matrix, property, coverage
  (`cargo-llvm-cov`, line >= 90% / branch >= 85% / function >= 95%; crypto
  line >= 95% / branch >= 90%), bounded release load, plus nightly fuzz
  (one hour per target) and mutation (>= 80%).
* Fixed: missing lockfile/yanked `serde` pin, and gamma-density underflow that
  dropped old mature decoy candidates. See [CHANGELOG.md](CHANGELOG.md).
* Ring sizes 8 and 16 are accepted; 1, 2, 17 and 32 are explicitly rejected
  (accepting 32 would change the v0.3.0 consensus policy).

Read [docs/TEST_PLAN.md](docs/TEST_PLAN.md) for the full strategy and
[docs/TRACEABILITY.md](docs/TRACEABILITY.md) for the positive/negative
invariant matrix. Numeric coverage/mutation/fuzz results are CI artifacts and
are not claimed from the offline preparation environment.

## What was new in v0.3.0 (from v0.2.0)

| Area | v0.2.0 | v0.3.0 |
|------|--------|--------|
| Decoys | Deterministic newest-eligible outputs | Gamma-weighted sampling (`k = 19.28`, `theta = 1.0`) over outputs at least 10 blocks old; real inputs excluded; without replacement; statistical/property tests |
| Maturity | Coinbase maturity 5 | Every output locked 10 blocks; decoys must also be >= 10 blocks old |
| Dandelion++ | Hop-counted stem-then-fluff | Epoch-based stem peer reshuffling (time/block), per-hop `p_fluff` (default 0.1), origin fluff probability, aggregate-only logging; optional valid self-transfer cover traffic (compile + runtime opt-in, off by default) |
| Network anonymity | Plain TCP only | Feature-gated `TorTransport` for `.onion` peers via local SOCKS5; clearnet peers use direct TCP |
| Consensus | SHA-256 PoW only; `pouw` placeholder | Real matmul PoUW engine behind one trait and feature flag; runtime `--consensus pow|pouw`; default remains PoW; two-node PoUW sync test |
| Chain format | Version 2, `/v2` block/tx domains | Version 3 (`pouw_root` header field, `/v3` block/txid/sighash domains), new genesis; no v0.2 compatibility |
| Wallet at rest | Plaintext unless env password set | Password required by default; Argon2id (64 MiB, t=3, p=4) + AES-256-GCM v3 envelope; legacy v2 PBKDF2 envelopes readable and upgraded; explicit `--no-encryption` dev opt-in |
| Wallet features | BIP39 restore, subaddresses, scan | Birth-height restore, CSV/JSON history, encrypted `exportwallet`/`importwallet`, password-confirmed `getseed`, `getsubaddresses`, `restorewallet` RPCs |
| Finality | In-memory halt flag | Halt persisted in SQLite, restored after restart, blocks imports/tx/mining, reflected in health/ready/metrics until exact confirmed `resetfinalityhalt` |
| Light client | None | `kostacon-spv`: header sync + `GetTxProof`/`TxProof` + view-key scanning; runnable example |
| RPC | API v2, HTTP, bearer | API v3, HTTP/TLS, optional mTLS admin gate, rate limiting, `/ready`, expanded Prometheus metrics |
| Storage | Schema 2 | Schema 3: `pouw_root`, encrypted amount/range proof columns, decoy/unlock indexes, `finality_halt`, v2 explicit archival migration |
| Tests/quality | 51 tests, basic corpus | Expanded property tests (crypto, decoys, PoUW matmul), deterministic fuzz corpus including P2P SPV messages, SPV/TLS/cover-traffic/wallet-RPC/finality-restart/two-node PoUW tests, feature-matrix CI, release benchmark |

Detailed protocol changes are in [docs/MIGRATION.md](docs/MIGRATION.md).

## Quick start

All commands work **offline** with the pinned crates already in the local
registry.

```powershell
# Full default suite (SHA-256 PoW; no optional features).
cargo test --offline --workspace --all-targets

# Default node A. A wallet password is required unless --no-encryption is explicit.
$env:KOSTACOND_WALLET_PASSWORD = "node-a-password"
$env:KOSTACOND_RPC_TOKEN = "node-a-token"
cargo run --offline -p kostacon-node --bin kostacond -- `
    --datadir node-a --listen 127.0.0.1:18080 --rpc 127.0.0.1:18081

# Node B connected to A (new terminal; set its own password/token as needed).
cargo run --offline -p kostacon-node --bin kostacond -- `
    --datadir node-b --listen 127.0.0.1:18082 --rpc 127.0.0.1:18083 `
    --seed 127.0.0.1:18080

# Help / version.
cargo run --offline -p kostacon-node --bin kostacond -- --help
```

Environment:

* `KOSTACOND_WALLET_PASSWORD` — wallet encryption password. Required by
  default for new or encrypted wallets; never accepted as a CLI flag.
  `--no-encryption` is the explicit development-only plaintext opt-in.
* `KOSTACOND_RPC_TOKEN` — if set, `POST /`, `GET /metrics` and `GET /ready`
  require `Authorization: Bearer <token>`. `/health` stays unauthenticated.
* `KOSTACON_TOR_PROXY` — default SOCKS5 endpoint for `--transport tor`
  (`127.0.0.1:9050` if unset).

### PoUW

```powershell
cargo test --offline -p kostacon-core --no-default-features --features pouw
cargo test --offline -p kostacon-node --no-default-features --features pouw

cargo run --offline -p kostacon-node --features pouw --bin kostacond -- `
    --datadir pouw-a --listen 127.0.0.1:19080 --rpc 127.0.0.1:19081 `
    --consensus pouw
```

With both engines compiled, `--consensus pow` (the default) or
`--consensus pouw` selects the engine; `consensus = "pouw"` does the same in a
config file. Without the `pouw` feature this is an explicit startup error.
PoUW is a testnet 32×32 matmul over `GF(2^31 - 1)` with Blake3 root/target and
cost-aware LWMA; it is not Pearl-compatible and the product has no ML utility.
See [docs/SPEC.md](docs/SPEC.md) §6.3 and [docs/PERFORMANCE.md](docs/PERFORMANCE.md).

### Other features

```powershell
# Tor transport (external Tor/arti SOCKS5 proxy; mock-Tor CI tests).
cargo test --offline -p kostacon-net --features tor
cargo run --offline -p kostacon-node --features tor --bin kostacond -- `
    --datadir tor-node --transport tor --seed "<56-char-onion>.onion:18080"

# TLS RPC (+ optional --tls-client-ca CA.pem --require-mtls-admin).
cargo test --offline -p kostacon-rpc --features tls
cargo run --offline -p kostacon-node --features tls --bin kostacond -- `
    --datadir tls-node --tls-cert rpc.crt --tls-key rpc.key

# Cover traffic (compile-time feature AND runtime opt-in; off by default).
cargo test --offline -p kostacon-node --features cover_traffic --test v2_features cover_traffic
cargo run --offline -p kostacon-node --features cover_traffic --bin kostacond -- `
    --datadir cover-node --cover-traffic --cover-traffic-interval 60
```

### First private transaction

```powershell
# A: allocate main address and mine 20 blocks (11 mature coinbases at next height 21).
curl.exe -s -X POST http://127.0.0.1:18081/ -H "Content-Type: application/json" `
  -d '{"jsonrpc":"2.0","id":1,"method":"getnewaddress","params":[]}'
curl.exe -s -X POST http://127.0.0.1:18081/ -H "Content-Type: application/json" `
  -d '{"jsonrpc":"2.0","id":2,"method":"generateblocks","params":[20]}'

# B: first call = main kst1 address, second = subaddress ksub1...
curl.exe -s -X POST http://127.0.0.1:18083/ -H "Content-Type: application/json" `
  -d '{"jsonrpc":"2.0","id":3,"method":"getnewaddress","params":[]}'
curl.exe -s -X POST http://127.0.0.1:18083/ -H "Content-Type: application/json" `
  -d '{"jsonrpc":"2.0","id":4,"method":"getnewaddress","params":[]}'

# A: send 5 KST to B's ksub1 address; mine it.
curl.exe -s -X POST http://127.0.0.1:18081/ -H "Content-Type: application/json" `
  -d '{"jsonrpc":"2.0","id":5,"method":"sendtransaction","params":{"to":"ksub1...","amount":500000000}}'
curl.exe -s -X POST http://127.0.0.1:18081/ -H "Content-Type: application/json" `
  -d '{"jsonrpc":"2.0","id":6,"method":"generateblocks","params":[1]}'

# Inspect on B.
curl.exe -s -X POST http://127.0.0.1:18083/ -H "Content-Type: application/json" `
  -d '{"jsonrpc":"2.0","id":7,"method":"getbalance","params":[]}'
curl.exe -s -X POST http://127.0.0.1:18083/ -H "Content-Type: application/json" `
  -d '{"jsonrpc":"2.0","id":8,"method":"getwalletoutputs","params":[]}'
```

With a token configured, add `-H "Authorization: Bearer node-a-token"`.
API v3 examples, TLS, auth, full method list and metrics are in
[docs/RPC.md](docs/RPC.md). A complete operator runbook (PoUW, Tor, TLS/mTLS,
cover traffic, export/restore, SPV, finality recovery) is in
[docs/TESTNET.md](docs/TESTNET.md).

### Wallet restore, export and history

```powershell
# Export encrypted portable backup (owner/admin).
curl.exe -s -X POST http://127.0.0.1:18081/ -H "Content-Type: application/json" `
  -d '{"jsonrpc":"2.0","id":1,"method":"exportwallet","params":{"password":"backup-password"}}'

# Password-confirmed seed reveal; never log the response.
curl.exe -s -X POST http://127.0.0.1:18081/ -H "Content-Type: application/json" `
  -d '{"jsonrpc":"2.0","id":2,"method":"getseed","params":{"password":"node-a-password"}}'

# Restore from BIP39 with birth height (use 0 for full scan).
curl.exe -s -X POST http://127.0.0.1:18083/ -H "Content-Type: application/json" `
  -d '{"jsonrpc":"2.0","id":3,"method":"restorewallet","params":{"mnemonic":"<24 words>","passphrase":"","start_height":0}}'

# Owner history as JSON or CSV.
curl.exe -s -X POST http://127.0.0.1:18081/ -H "Content-Type: application/json" `
  -d '{"jsonrpc":"2.0","id":4,"method":"gethistory","params":{"format":"csv"}}'
```

Restoring starts at address index 1; call `getnewaddress` to re-allocate the
subaddress indices you need. All wallet crypto domains remain `/v2` so v0.2.0
BIP39 phrases derive the same addresses on the new chain; old coins do not
carry over (new genesis). See [docs/MIGRATION.md](docs/MIGRATION.md).

### SPV client

```powershell
# Sync headers, verify an inclusion proof and view-scan a confirmed transaction.
cargo run --offline -p kostacon-spv --example spv_sync -- `
    --peer 127.0.0.1:18080 --txid <64-hex-txid> `
    --mnemonic "<24 words>" --addresses 20
```

The SPV client stores headers only, verifies PoW/difficulty/continuity and
Merkle inclusion, validates transaction range proofs/commitments/key images,
and scans outputs with view keys. It does **not** check CLSAG/ring existence,
follow forks, or hide requested txids; see
[docs/THREAT_MODEL.md](docs/THREAT_MODEL.md) §4.12.

## Privacy model at a glance

* **Stealth outputs:** `P_i = s_i G + B` (main) or `+ D` (subaddress), where
  `s_i = Hs(rA || i)`; no recipient address appears on chain. The recipient
  uses the view key to recognize/decrypt and the spend key to spend.
* **Subaddresses:** deterministic `(C, D, A)` `ksub1` addresses, spend key
  `b + m`; no public link from a subaddress output to the main address without
  the view key.
* **CLSAG:** ring size 8..=16 (default 8), key image `I = x Hp(P)`, fresh
  re-randomized input commitment; double spends are linkable/rejected in
  mempool, blocks and SQLite state.
* **Bulletproofs:** single-value 64-bit IPA (672 bytes per proof), not
  Bulletproofs+ and not aggregated.
* **Decoys:** gamma-weighted mature outputs, without replacement, excluding
  all real inputs of the transaction.
* **Amounts/fees:** Pedersen commitments plus encrypted amounts; the exact
  fee is hidden, the fee tier is public.
* **Confidential coinbase:** Schnorr equality proof binds the output to the
  height's subsidy.
* **Dandelion++:** epoch stem-peer reshuffling, per-hop `p_fluff = 0.1` by
  default, stem then fluff diffusion, aggregate-only network logs.
* **Tor (optional):** `.onion` peer transport via a local SOCKS5 proxy.
* **RPC privacy:** chain RPCs and metrics never return plaintext amounts,
  addresses or keys; wallet history/seed/admin methods are owner surfaces and
  optionally mTLS-gated.

Anonymity here is probabilistic and heuristic, not formally proven; see the
threat model for residual analyses (gamma decoys, stem spies/eclipse,
cover-traffic patterns, Tor correlation, fee tiers, SPV, etc.).

## Testing and quality

```powershell
# Full default suite: unit + property + integration + deterministic fuzz replay.
cargo test --offline --workspace --all-targets

# Fuzz corpus replay and mutation only.
cargo test --offline -p kostacon-node --test fuzz_corpus -- --nocapture

# Feature suites.
cargo test --offline -p kostacon-core --no-default-features --features pouw
cargo test --offline -p kostacon-node --no-default-features --features pouw
cargo test --offline -p kostacon-net --features tor
cargo test --offline -p kostacon-rpc --features tls
cargo test --offline -p kostacon-node --features tls --test tls_integration
cargo test --offline -p kostacon-node --features cover_traffic --test v2_features

# Formatting/lints (CI also runs these).
cargo fmt --all -- --check
cargo clippy --offline --workspace --all-targets --all-features -- -D warnings

# v0.4.0 property/differential suites (fixed seed in CI).
cargo test --offline -p kostacon-crypto --test hardening_properties --test differential
cargo test --offline -p kostacon-core --test consensus_properties --test parser_properties
cargo test --offline -p kostacon-wallet --test decoy_properties
cargo test --offline -p kostacon-net --test parser_properties

# Coverage (requires cargo-llvm-cov + llvm-tools-preview; CI enforces thresholds).
cargo llvm-cov --workspace --all-features --branch --lcov --output-path target/lcov.info
python scripts/check_coverage.py target/lcov.info

# Nightly fuzz/mutation procedures (requires cargo-fuzz/cargo-mutants).
python scripts/generate_fuzz_corpus.py --count 1000
cargo mutants --package kostacon-crypto --all-features --output target/mutants-crypto
python scripts/check_mutants.py target/mutants-crypto 80
```

Coverage highlights:

* property (`proptest`) tests for CLSAG, single-value Bulletproofs, Pedersen
  commitments, stealth/subaddresses, key images, gamma decoys and the PoUW
  matmul kernel;
* protocol/crypto unit tests for generator/convention checks, proof
  tampering/replay, identity/non-canonical rejection, ring sizes, BIP39 vectors
  and wallet encryption;
* SQLite schema v3, v2 migration, reorg rebuild, `pouw_root` persistence,
  extended integrity and finality-halt persistence;
* real loopback TCP/HTTP/SQLite: five-node Dandelion++ origin test, two-node
  sync/mining/subaddress/double-spend/restart, SPV against a real full node,
  TLS/admin mTLS RPC, wallet export/import/seed/history, cover traffic,
  persistent finality halt across service restart;
* deterministic fuzz replay/mutation of a v3 chain, private transaction,
  coinbase, blocks, RPC formatter/parser and all v3 P2P frames including
  `GetHeaders`, `Headers`, `GetTxProof`, `TxProof`;
* coverage-guided cargo-fuzz targets in the separate `fuzz/` workspace, with a
  deterministic corpus generator (1,000 seeds per target) and nightly
  one-hour jobs.

The offline harness is deterministic mutation; the coverage-guided campaign
runs in the nightly workflow (requires external crates/network). See
[fuzz/README.md](fuzz/README.md) and [docs/TEST_PLAN.md](docs/TEST_PLAN.md).

### Performance

Reproducible release-build benchmark and results:

```powershell
cargo build --offline --release -p kostacon-node --features pouw --example bench
target\release\examples\bench.exe --engine pow --blocks 18 --validations 200
target\release\examples\bench.exe --engine pouw --blocks 18 --validations 200
```

On the recorded Windows workstation (Intel i3-12100, 8 logical CPUs, Rust
1.99.1, release), median PoW raw mining was ~2.09 ms/header, PoUW raw mining
~8.99 ms/header, node block-production cost ~38 ms (PoW) / ~50 ms (PoUW) at
initial difficulty, and single-thread full confidential-transaction validation
was ~30 tx/s for a 1-input/2-output ring-8 transaction. CPU was ~one core
saturated; working set was about 6.4 MiB for the small-chain benchmark. These are
single-host initial-difficulty measurements, not network TPS or mainnet
capacity. Methodology, raw reports, caveats and limits are in
[docs/PERFORMANCE.md](docs/PERFORMANCE.md) and [`docs/bench/`](docs/bench/).

## Acceptance criteria (v0.3.0 baseline, still applicable)

| # | Criterion | Where | Status |
|---|-----------|-------|--------|
| 1 | Gamma decoy selection with statistical tests | `wallet/src/decoy.rs`; decoy tests | Implemented/tested; heuristic |
| 2 | CLSAG/Bulletproofs/Pedersen/stealth/subaddress reviewed + property tests | `crypto/src/*`, `crypto/tests/properties.rs` | Implemented/tested; **no external audit** |
| 3 | Dandelion++ epochs + p_fluff + cover traffic + 5-node origin test | `net/src/network.rs`, `node/src/service.rs`; `v2_features` | Implemented/tested; cover traffic off by default |
| 4 | Tor transport + mock/nodes test | `net/src/transport.rs`; `net/tests/network.rs` (`--features tor`) | Implemented/tested with mock Tor |
| 5 | Real PoUW end-to-end + two-node sync | `core/src/consensus.rs`, `pouw_feature.rs` | Implemented/tested; testnet parameters, not Pearl |
| 6 | Default wallet encryption, seed restore, export/import | `wallet/src/lib.rs`, node RPCs; wallet tests | Implemented/tested |
| 7 | Persistent finality halt across restart | `node/src/service.rs`, SQLite; service tests | Implemented/tested |
| 8 | SPV headers + proof + output recognition + full-node integration | `spv/src/lib.rs`, `spv/tests/integration.rs` | Implemented/tested; documented limits |
| 9 | TLS RPC, rate limiting, expanded metrics | `rpc/src/lib.rs`, `rpc_backend.rs`; TLS/rate tests | Implemented/tested |
| 10 | Schema v3 + v2 migration + extended integrity | `storage/src/lib.rs`, `sqlite.rs` | Implemented/tested (archival migration) |
| 11 | Property/fuzz/load tests documented | test suites, `fuzz/`, `examples/bench.rs`, `docs/PERFORMANCE.md` | P/F/bench present; single-host load measured |
| 12 | Audit package | `docs/AUDIT_PACKAGE.md` and linked docs | Package present; external audit not performed |
| 13 | All tests/CI green | `.github/workflows/ci.yml` | Local default/feature suites pass; remote CI run not performed here |

Full code and test traceability is in [docs/TRACEABILITY.md](docs/TRACEABILITY.md).

### v0.4.0 acceptance criteria

| # | Criterion | Evidence / gate | Status |
|---|---|---|---|
| 1 | Coverage: line >= 90%, branch >= 85%, function >= 95%; crypto line >= 95%, branch >= 90% | `CI / coverage` + `scripts/check_coverage.py` | Workflow added; numeric result pending CI |
| 2 | Mutation score >= 80% for crypto and core/consensus | `Nightly / mutation` + `scripts/check_mutants.py` | Workflow added; numeric result pending nightly |
| 3 | >= 10 property tests per crypto/consensus/decoy/parser family | suites listed in `docs/TRACEABILITY.md` §4.1 | Implemented; local runs pass |
| 4 | Fuzz: 0 crashes, >= 1 hour, >= 1000 seeds | `Nightly / fuzz` + `scripts/generate_fuzz_corpus.py` | Workflow added; campaign pending |
| 5 | Differential: 100% agreement | `crypto/tests/differential.rs` | Local run passes |
| 6 | Every invariant has positive + negative tests | `docs/TRACEABILITY.md` §4 | Implemented |
| 7 | All found bugs fixed with regression tests | [CHANGELOG.md](CHANGELOG.md) | Three fixes + regression/CI checks |
| 8 | CI green including nightly | `.github/workflows/{ci,nightly}.yml` | Remote runs not available in offline preparation |
| 9 | Audit package updated | `TEST_PLAN`, `TRACEABILITY`, `INVARIANTS`, `THREAT_MODEL`, `AUDIT_PACKAGE`, `CHANGELOG` | Updated |
| 10 | No new features; protocol/API unchanged | version/protocol constants + feature matrix | Protocol/API unchanged; software version 0.4.0 |

## Documentation

* [Audit package index](docs/AUDIT_PACKAGE.md) — scope, claims/non-claims, review order, gap register.
* [Architecture](docs/ARCHITECTURE.md) — components, changes, flows, trust boundaries.
* [Protocol specification](docs/SPEC.md) — parameters, structures, cryptography, consensus, Dandelion++, P2P, SPV, storage, wallet.
* [Threat model](docs/THREAT_MODEL.md) — assets, adversaries, attack catalogue, mitigations and residual risks.
* [Invariants](docs/INVARIANTS.md) — invariant register, manual proofs, formal-tool gaps.
* [Traceability](docs/TRACEABILITY.md) — requirements → implementation → tests.
* [Test plan](docs/TEST_PLAN.md) — v0.4.0 strategy, gates, procedures and CI layout.
* [Changelog](CHANGELOG.md) — v0.4.0 fixes with severity and regression tests.
* [Migration](docs/MIGRATION.md) — v0.2.0 → v0.3.0 operator/wallet/storage/RPC migration.
* [Testnet runbook](docs/TESTNET.md) — commands, scenarios, finality-halt recovery.
* [Performance](docs/PERFORMANCE.md) — measurements, raw reports, caveats.
* [RPC](docs/RPC.md) — API v3 methods, TLS/mTLS, rate limits, errors, endpoints, metrics.
* [Fuzzing](fuzz/README.md) — corpus, replay/mutation, optional libFuzzer targets.

## Known limitations and out of scope (v0.3.0)

* **Not audited; not mainnet-ready.** Independent security audit of crypto,
  consensus, wallet and networking is required before real value. Formal
  proofs are manual only; Kani/Prusti were not run.
* **Testnet-only PoUW.** 32×32 GF(2^31-1) matmul, 10 s target, 8 initial bits;
  parameters may change in a future hard fork. It is not Pearl and has no
  ML-training utility. No GPU/ASIC/BLAS/multithreaded miner is included or
  benchmarked; portable scalar Rust is used.
* **Anonymity is heuristic.** Gamma decoys with 10-block maturity, ring
  defaults of 8, and cover traffic (off by default) do not prove anonymity;
  temporal/chain-reaction/sybil attacks remain. The gamma model is not
  calibrated to KoStacon's actual spend-age distribution. No post-quantum or
  ZK-SNARK/STARK privacy.
* **Dandelion++ simplified vs. research ideal:** epoch stem order is shuffled,
  but there is no authenticated stem subgraph, per-hop randomized delay or
  periodic fluff timeout; black-hole stem peers and timing correlation remain.
  P2P is plaintext TCP by default. Network summaries are aggregate-only.
* **Tor is optional and external:** feature `tor` uses a local SOCKS5 proxy
  (system Tor/arti); no embedded Tor client, no onion announce option, mock
  Tor only in CI. Tor does not defeat global passive correlation. I2P is not
  implemented.
* **SPV is weaker than a full node:** no CLSAG/ring existence/maturity or
  cross-transaction key-image checks, no fork following or multi-peer header
  selection, plain TCP, txid requests visible to the queried peer. The SPV
  example uses the SHA-256 PoW engine; the library accepts either engine.
* **Finality is depth-based, not cryptographic:** depth 12, halt is an
  operator-controlled persistent flag; reset does not choose a safe branch
  automatically. No checkpoints/signed finality. No UTXO pruning.
* **RPC security is opt-in:** no TLS by default; bearer token + per-IP rate
  limit, mTLS admin gate available. No per-method auth beyond the admin set,
  CSRF/DNS-rebinding/global-CPU limits; RPC inputs and loopback trust matter.
  Wallet balances are exposed via owner RPCs (and `getinfo`).
* **Wallet residual risks:** keys/passwords in process memory, no zeroization/
  secure element/auto-lock, direct (non-atomic) wallet save, no hardware
  wallet; weak passwords remain brute-forceable. `--no-encryption` is unsafe.
* **Storage:** schema v2 migration intentionally archives old chain tables and
  requires a new v3 genesis/resync; old coins are not migrated. SQLite is
  unencrypted public chain data. No automatic repair/backup; integrity checks
  detect only checked classes.
* **Fuzzing/CI:** deterministic offline corpus plus nightly coverage-guided
  cargo-fuzz jobs (not run in the offline preparation environment); real-Tor
  and multi-host/soak load are not in CI. The benchmark is single-workstation
  initial difficulty.
* **Deferred features:** ZK-SNARK/STARK, GUI, mobile clients, hardware
  wallets, secure elements, checkpoints/signed finality, peer reputation/
  banning, production fee market, Monero-compatible wire/Base58 formats,
  Bulletproofs+ aggregation/batch verification, ring sizes > 16, P2P
  encryption/authentication, full formal verification.

Do not use v0.4.0 with real funds. For a testnet trial, follow
[docs/TESTNET.md](docs/TESTNET.md) and report security findings through the
project's private disclosure channel (none is configured in this repository;
do not publish exploit details).
