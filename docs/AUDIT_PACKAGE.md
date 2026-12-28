# KoStacon v0.3.0 — External Audit Package

## 1. Purpose and status

This package is the entry point for an independent review of KoStacon v0.3.0,
an **audit-ready release candidate for a test network**. It is not evidence
that an audit has occurred. No external audit, independent cryptographic
review, machine-checked proof or production soak test has been completed for
this release. The package exists so a reviewer can find the claims, code,
tests, threat assumptions and known gaps without reverse-engineering the
repository.

Release identity: workspace version `0.3.0`; transaction/block version 3;
`PROTOCOL_VERSION = "0.3.0"`; P2P protocol 3; RPC API 3; storage schema
`"3"`; wallet file v3. Repository root: the KoStacon workspace containing
`Cargo.toml`, `crates/`, `docs/`, `fuzz/` and `.github/workflows/ci.yml`.

## 2. Package contents

| Document | What a reviewer gets |
|----------|----------------------|
| [ARCHITECTURE.md](ARCHITECTURE.md) | Component diagram, crate boundaries, runtime flows, trust boundaries, concurrency, feature flags, changes from v0.2.0 |
| [SPEC.md](SPEC.md) | Formal protocol description: parameters, data structures, encodings/domains, Pedersen, stealth/subaddress, CLSAG, Bulletproofs, fee and coinbase proofs, key images, validation, PoW/PoUW, LWMA, Dandelion++, P2P v3, transports, SPV, storage v3, wallet, versioning |
| [THREAT_MODEL.md](THREAT_MODEL.md) | Assets, adversaries, trust boundaries, cryptographic assumptions, attack catalogue and mitigations/residual risks for double spends, inflation, decoys, Dandelion++, cover traffic, finality, eclipse, Tor, wallet, RPC, PoUW, SPV, storage, parser DoS, mempool, version migration |
| [INVARIANTS.md](INVARIANTS.md) | Invariant register with IDs, enforcement points, manual proof sketches for value conservation, coinbase, key-image uniqueness, decoy selection, PoUW binding, finality persistence, storage and wallet encryption; explicit formal-tool gaps |
| [TRACEABILITY.md](TRACEABILITY.md) | Acceptance-criteria/requirement-to-code-to-test matrix, commands, and known verification gaps |
| [MIGRATION.md](MIGRATION.md) | v0.2.0 → v0.3.0 breakages, archival schema migration, wallet upgrade/restore, RPC/P2P client migration, pitfalls |
| [TESTNET.md](TESTNET.md) | Reproducible operator/test scenarios: two-node PoW, PoUW, subaddress payment, Dandelion/cover traffic, Tor, TLS/mTLS, wallet export/seed/restore, SPV, finality recovery |
| [PERFORMANCE.md](PERFORMANCE.md) + [bench/](bench/) | Methodology, release-build results, raw reports, environment and explicit limits of the measurements |
| [RPC.md](RPC.md) | API v3 transport, TLS/mTLS, auth, rate limiting, errors, methods, endpoints, metrics, privacy rules |
| [fuzz/README.md](../fuzz/README.md) | Corpus layout, deterministic replay/mutation harness, optional coverage-guided targets |
| [README.md](../README.md) | Project overview, quick start, architecture summary, acceptance mapping and limitations |

Code review entry points:

| Boundary | Paths |
|----------|-------|
| Privacy primitives | `crates/kostacon-crypto/src/{commitment,ring,range,stealth,keys,coinbase,hash}.rs`; property tests `crates/kostacon-crypto/tests/properties.rs`; review path: generator derivation → equations/transcripts → canonical parsing → tests |
| Validation and consensus | `crates/kostacon-core/src/{validation,consensus,params,encode,types,state,mempool}.rs`; PoUW module in `consensus.rs`; tests in-module and `crates/kostacon-node/tests/pouw_feature.rs` |
| Decoys and wallet | `crates/kostacon-wallet/src/decoy.rs`, `src/lib.rs`, `src/bip39.rs`; wallet tests in-module and node v2_features wallet tests |
| Dandelion/P2P/Tor | `crates/kostacon-net/src/{network,protocol,transport}.rs`; `crates/kostacon-net/tests/network.rs`; node `service.rs` handlers |
| Finality/fork choice/mining | `crates/kostacon-node/src/service.rs`; tests in `service::tests`, `tests/v2_features.rs`, `tests/integration.rs` |
| SPV | `crates/kostacon-spv/src/lib.rs`, `tests/integration.rs`, `examples/spv_sync.rs` |
| Storage | `crates/kostacon-storage/src/lib.rs`, `tests/sqlite.rs` |
| RPC/TLS | `crates/kostacon-rpc/src/lib.rs`, `crates/kostacon-node/src/rpc_backend.rs`, `tests/tls_integration.rs` |
| Daemon/config/migration | `crates/kostacon-node/src/main.rs`, `src/genesis.rs`, `genesis.json` |
| Fuzz corpus | `fuzz/corpus/` and `crates/kostacon-node/tests/fuzz_corpus.rs` |

All library crates, the daemon and benchmarks forbid `unsafe` code.

## 3. Claims and non-claims

### Claimed for this release

* Ristretto255 Pedersen commitments, CLSAG (rings 8..=16), single-value
  64-bit Bulletproofs, stealth addresses, Monero-style subaddresses, key
  images and confidential coinbase are implemented as described and covered by
  unit/property/integration tests.
* Decoy selection is gamma-weighted over mature outputs with real-input
  exclusion and is tested empirically/statistically.
* Dandelion++ has per-epoch stem peer reshuffling, per-hop fluff probability
  and a five-node origin-privacy scenario; cover traffic is compile-time and
  runtime opt-in and emits valid self-transfers.
* A Tor SOCKS5 transport (feature `tor`) handles `.onion` peers; TCP remains
  the default.
* A real feature-gated matmul PoUW engine implements mining, validation and
  cost-aware LWMA and has a two-node sync test; SHA-256 PoW remains the
  default.
* Wallets are encrypted by default under daemon policy, support BIP39 restore
  with a birth height, history export and encrypted export/import.
* Finality-depth halts persist across restart until a confirmed reset.
* An SPV client verifies headers and transaction inclusion proofs and scans
  outputs via view keys; it is tested against a real full node.
* RPC API v3 supports TLS, optional mTLS admin gating, per-IP rate limiting,
  health/readiness and expanded Prometheus metrics.
* Storage schema v3 includes explicit v2 archival migration and extended
  integrity checks.
* Release-candidate tests, deterministic fuzzing, property tests and benchmark
  results are present, and CI covers the feature matrix.

### Not claimed

* No independent audit has been performed. No claim that the crypto/consensus
  has no vulnerabilities.
* No formal machine-checked verification (Kani/Prusti/etc.); manual proof
  sketches only.
* No mainnet readiness, no real-value safety, no production TPS/soak
  guarantee. Benchmark results are single-workstation, small-chain, initial
  difficulty.
* No compatibility with Monero, Pearl or other networks, and no ML-training
  utility for PoUW. PoUW's "useful" computation is a deterministic matmul
  circuit only.
* No ZK-SNARK/STARK, GUI, mobile, hardware wallet, embedded Tor/arti/I2P,
  checkpoint/signed finality, peer reputation/banning, SPV fork following,
  UTXO pruning, or post-quantum security.
* Tor is not embedded; the local SOCKS5 proxy/Tor network is trusted for
  circuit privacy. Tor does not defeat global passive correlation.
* The SPV client does not validate CLSAG/ring existence or follow forks.
* Decoy gamma selection and cover traffic are heuristics, not anonymity
  proofs.

## 4. Suggested review order and questions for auditors

1. **Crypto review:** verify `H`/vector generator derivation, CLSAG aggregation
   and round challenges, key-image domain/binding, Bulletproofs transcript and
   range relation, stealth/subaddress ECDH and key derivation, coinbase
   Schnorr. Check canonical encoding and identity/non-canonical rejection.
   Look for signing/verification edge cases (e.g. zero commitment delta, zero
   scalars, wrong sizes, index handling, domain tags `/v2` vs chain `/v3`).
2. **Consensus/state review:** transaction validation ordering, overflow/
   wraparound in values, fee commitment offset, ring membership/maturity,
   duplicate key images/txids, block header rules, coinbase schedule,
   fork-choice work/tie-break, finality-depth boundary (depth > 12), halt
   persistence ordering, side-branch handling after reset.
3. **PoUW review:** exactness of seed/root/target binding, matrix derivation
   bias (modulo reduction), arithmetic overflow bounds, difficulty formula and
   cost units, engine mixing, mining/verification DoS asymmetry, genesis
   trust-anchor exception, timestamp manipulation, PoUW's lack of ML utility
   and relation to Pearl.
4. **Decoy/wallet review:** gamma sampling/weighting correctness and
   independence, maturity/exclusion/without-replacement logic, sampling RNG,
   address/subaddress derivation and restore-index behavior, coin selection/
   change, fee witness consistency, Argon2id/AEAD parameter validation, v2
   envelope migration, export/import replacement, seed disclosure gates.
5. **Network review:** Dandelion epoch/p_fluff state machine, duplicate/fluff
   handling, origin/source logging, eclipse caps/slot reservations, peer
   discovery bounds, frame parsing/length caps, headers-first validation
   before body download, `.onion` validation/SOCKS5 parsing, Tor–clearnet
   mixing.
6. **SPV review:** header validation (especially difficulty/PoUW and timestamp
   rules), Merkle branch/depth binding, proof txid/root/header binding,
   transaction validation without UTXO set, view scanning false positives,
   documented trust gaps and request privacy.
7. **RPC/storage review:** TLS config/verification, mTLS admin enforcement
   (batches), auth ordering, API version checks, rate-limit/map bounds,
   health/ready semantics and information leak, secrets in RPC/logs,
   SQLite transaction boundaries, migration archival behavior, integrity
   checks and their limits.
8. **Tests/CI/performance review:** whether tests actually assert the claimed
   properties, feature-gated coverage, fuzz corpus relevance, CI matrix,
   benchmark methodology and interpretation limits.

Questions we would like an auditor to answer explicitly:

* Can any sequence of accepted transactions/blocks violate value conservation
  under the stated assumptions? Are there hidden arithmetic/encoding paths?
* Can two different one-time outputs share a key image or a spend be
  replayed without detection? Does ring/decoys affect linkability?
* Can a malicious header/proof pass PoW, PoUW or SPV verification without the
  claimed work/data? Can engines be mixed?
* Can a remote party learn the origin of a stem/fluff transaction under the
  stated adversary, beyond documented residual risks?
* Can a halt be cleared without confirmation or lost on restart? Can a
  too-deep reorg still change the active chain?
* Can unauthenticated or admin RPC/wallet operations leak secrets or bypass
  TLS/mTLS/rate limits?
* Can v0.2.0 data be silently reinterpreted, or migration lose/corrupt the
  operator's data?
* Are the performance and anonymity claims overstated relative to measured
  evidence?

## 5. Reproducing the evidence

Environment for the checked-in performance reports: Windows 10 Pro 22H2,
Intel Core i3-12100 (4 cores/8 logical CPUs), rustc/cargo 1.99.1, release
profile. Other hosts will differ. See `docs/PERFORMANCE.md` and
`docs/bench/environment.txt`.

```powershell
cargo fmt --all -- --check
cargo clippy --offline --workspace --all-targets -- -D warnings
cargo test --offline --workspace --all-targets
cargo test --offline -p kostacon-node --test fuzz_corpus -- --nocapture

cargo test --offline -p kostacon-core --no-default-features --features pouw
cargo test --offline -p kostacon-node --no-default-features --features pouw
cargo test --offline -p kostacon-net --features tor
cargo test --offline -p kostacon-rpc --features tls
cargo test --offline -p kostacon-node --features tls --test tls_integration
cargo test --offline -p kostacon-node --features cover_traffic --test v2_features

cargo build --offline --release -p kostacon-node --features pouw --example bench
target\release\examples\bench.exe --engine pow --blocks 18 --validations 200
target\release\examples\bench.exe --engine pouw --blocks 18 --validations 200
```

The repository is offline-buildable with the pinned dependencies in
`Cargo.lock`; feature tests requiring external crates (libFuzzer targets, real
Tor, Kani) are optional and documented as such. `cargo-fuzz` lives in the
separate `fuzz/` workspace so the default offline build does not fetch it.

## 6. Known gap register (release-blocking for mainnet)

| Gap | Severity for mainnet | Current status |
|-----|----------------------|----------------|
| No independent external audit | Critical | Package ready; audit not performed |
| Custom CLSAG/Bulletproofs not independently reviewed/machine-verified | Critical | Manual review/property tests only |
| PoUW parameter set/security not analyzed for production; not Pearl; no ML utility | High | Testnet 32×32 GF(2^31-1) only |
| Decoy distribution heuristic; small rings; young-chain anonymity | High | Gamma model + 10-block maturity; not proven |
| Dandelion++ lacks per-hop delay/fluff timeout; stem graph not authenticated; plaintext TCP by default | High | Epochs + p_fluff; Tor optional |
| Tor only via external SOCKS5; no global passive-observer protection | Medium/High | Optional, documented |
| SPV does not check CLSAG/ring existence, no fork following/multi-peer | High | Header/proof validation + view scan only |
| Persistent halt can be cleared by operator/datadir compromise; no cryptographic finality | High | SQLite flag + exact confirmation phrase |
| RPC exposed beyond loopback without TLS/token is unsafe; per-IP rate limit only; no per-method auth beyond mTLS admin | High | TLS/mTLS/token/limits available |
| Wallet keys in process memory, direct non-atomic save, no zeroization/secure element | High | Argon2id/AES-GCM at rest |
| SPV/wallet/e2e performance; load benchmark is single-host and small-chain | Medium | Documented benchmark only |
| Fuzzing is deterministic offline, no coverage-guided CI campaign | Medium | Corpus + cargo-fuzz targets |
| No Kani/formal verification; manual proofs not machine-checked | Medium | Manual invariant document |
| No checkpoints, fee market, peer reputation/banning, Ban list, UTXO pruning | Medium | Out of scope |
| No multi-engine testnet/fork-choice cross-check beyond core/trait tests | Medium | Shared contract + two-node PoUW sync |

Residual-risk detail and mitigations are in
[THREAT_MODEL.md](THREAT_MODEL.md); do not treat this package as a
certification.
