# KoStacon v0.4.0 — Test Plan

## 1. Purpose and scope

v0.4.0 is the **Test Coverage & Hardening Release**. It adds no protocol or
API features. The protocol remains v0.3.0 (`PROTOCOL_VERSION = "0.3.0"`, P2P
protocol 3, transaction/block version 3, RPC API 3, storage schema 3, wallet
file v3); the software version is `0.4.0`.

The plan covers:

* measurable line, branch and function coverage with `cargo-llvm-cov`;
* mutation testing of cryptography and consensus code with `cargo-mutants`;
* property tests for crypto, consensus, decoy selection and parsers;
* differential checks against independent equation-level verifiers;
* coverage-guided fuzzing of all parser boundaries;
* unit, integration, feature-flag and security tests;
* deterministic, bounded load measurements for PoW and PoUW;
* the audit-package traceability from each invariant to positive and negative
  tests.

Out of scope: external audit, formal machine-checked proofs, mainnet
readiness, multi-host soak testing, tokens/contracts/NFT/governance and any
new protocol feature.

## 2. Quality gates

| Gate | Threshold | Tool | Enforced in |
|---|---|---|---|
| Workspace line coverage | >= 90% | cargo-llvm-cov + `scripts/check_coverage.py` | `CI / coverage` |
| Workspace branch coverage | >= 85% | same | same |
| Workspace function coverage | >= 95% | same | same |
| Crypto line coverage | >= 95% | same, crypto-only run | same |
| Crypto branch coverage | >= 90% | same, crypto-only run | same |
| Crypto mutation score | >= 80% | cargo-mutants + `scripts/check_mutants.py` | `Nightly / mutation` |
| Core/consensus mutation score | >= 80% | same | same |
| Property tests | >= 10 per crypto/consensus/decoy/parser module | proptest | `CI / property` |
| Fuzz campaign | 0 crashes, >= 3600 s per target, >= 1000 seeds/target | cargo-fuzz | `Nightly / fuzz` |
| Differential agreement | 100% on valid and mutated cases | independent test verifiers | `CI / property` |
| Load scenario | completes within 10 minutes per engine | release `bench` | `CI / load` |

The local offline workspace used for v0.4.0 preparation did not have
`cargo-llvm-cov`, `cargo-mutants`, `cargo-fuzz`, LLVM coverage binaries or
network access. Therefore no numeric coverage/mutation/fuzz-campaign result is
claimed in this document or in the audit package. The CI jobs are the
authoritative measurement; a release is accepted only when those jobs are
green and their artifacts are attached to the release.

## 3. Strategy

### 3.1 Layers

| Layer | Purpose | Examples |
|---|---|---|
| Unit | One function/module, boundaries and error paths | `ring::tests::*`, `range::tests::*`, `consensus::tests::*`, `protocol::tests::*` |
| Property | Invariants over generated inputs | `tests/properties.rs`, `tests/hardening_properties.rs`, `tests/consensus_properties.rs`, `tests/parser_properties.rs`, `tests/decoy_properties.rs` |
| Differential | Compare implementation to an independently written verifier | `crypto/tests/differential.rs` |
| Integration | Real sockets/files/threads, feature-gated paths | `node/tests/*.rs`, `net/tests/network.rs`, `spv/tests/integration.rs`, `storage/tests/sqlite.rs` |
| Fuzz | Parser panic/robustness and corpus mutation | `fuzz/fuzz_targets/*`, `node/tests/fuzz_corpus.rs` |
| Load | Bounded TPS/block-time/CPU/memory measurement | `node/examples/bench.rs`, `CI / load` |
| Audit | Static mapping of claims to tests | `INVARIANTS.md`, `TRACEABILITY.md`, `THREAT_MODEL.md`, `AUDIT_PACKAGE.md` |

### 3.2 Determinism

* All proptest suites run with `PROPTEST_RNG_ALGORITHM=chacha` and
  `PROPTEST_RNG_SEED=1729` in CI; `PropertyTestHarness` fixes the seed and
  disables failure-file persistence.
* Timestamps in fixtures and consensus tests are fixed constants
  (`GENESIS_TIMESTAMP`, `TARGET_BLOCK_TIME_SECS`).
* Keys and seeds in fixtures use fixed constants (`TEST_SEED = [0x42; 32]`,
  explicit scalar derivations).
* Decoy statistical tests use fixed `StdRng` seeds and fixed sample counts
  (20,000 or more), not wall-clock time.
* Fuzz corpus generation is deterministic from seed `0x4B4F535441434F4E`.
* Cryptographic proofs/signatures intentionally use production `OsRng`; tests
  assert semantic properties, not proof byte equality. Reproducibility tests
  for decoy selection use an explicit seeded RNG.
* No test depends on external network, DNS (except deliberately invalid
  addresses, whose result is stable), real Tor, or a wall-clock sleep for
  correctness.

## 4. Categories and coverage by module

The target matrix below is also the review checklist. A row is complete only
when the named positive and negative tests exist and pass in CI.

| Module | Positive coverage | Negative / edge coverage |
|---|---|---|
| CLSAG | Rings 8 and 16, every real index, random messages; differential verifier | Ring 1/2/17/32 policy boundaries, duplicate ring members, wrong message/image/commitment/response, non-canonical scalar, identity points |
| Bulletproofs | Values 0, 1, 2, 2^63-1, 2^63, u64::MAX-1, u64::MAX; differential verifier | Shifted value/commitment, every proof component tamper, wrong length, forged balance/range proof |
| Pedersen | `C(v1)+C(v2)=C(v1+v2)`, `sub_value`, generator domain separation, hiding | Wrong blind/value, identity/non-canonical point, balance mismatch |
| Stealth/subaddress | Main and subaddress derivation, view/spend recovery, roundtrip | Foreign view/spend key, wrong index, invalid address, no plaintext recipient |
| Key images | Deterministic, independent of ring/C_in, linkable | Different key, identity, duplicate in transaction/mempool/chain |
| Decoy selection | Age >= 10, positive weights, gamma PDF/CDF, chi-square, KS on continuous gamma, reproducibility | Immature/future weights zero, real-input exclusion, without replacement, insufficient pool, old-age underflow regression |
| Dandelion++ | 5-node stem-then-fluff origin scenario, epoch rotation, p_fluff boundaries | No source fields, no origin identity, fluff-only observer, config/cover-traffic default off |
| Tor | Transport abstraction, mock SOCKS5, onion bootstrap, two-node handshake | TCP rejects onion, invalid onion host/port, proxy failure, onion disabled |
| Consensus | SHA-256 PoW, PoUW matmul, Blake3 root/target, LWMA steady state, mine/verify, finality halt and reset | Wrong difficulty/timestamp/merkle/extra coinbase, tampered PoUW fields, engine mixing, deep reorg, restart, wrong reset phrase |
| Mempool | Fee-tier ordering, admission of valid tx, TTL/eviction | Duplicate txid, duplicate key image, fee/range forgery, size limits |
| P2P | Handshake, headers-first sync, SPV messages, peer discovery | Wrong protocol/chain id, malformed/oversized frames, rate/connection caps, eclipse per-IP limit, poisoned peer pool |
| SPV | Header sync, GetTxProof/TxProof, view scan, full-node integration | Tampered branch/index/count, foreign wallet, wrong txid/root/header, invalid transaction |
| Wallet | BIP39 vector, seed restore, Argon2id/AES-GCM, subaddresses, export/import, history | Wrong password, ciphertext tamper, v1 reject, v2 upgrade, no plaintext seed in RPC/logs, wrong backup password |
| RPC | Every registered method with empty/malformed params, read-only shapes, TLS/mTLS, bearer, rate limit | Unknown method, invalid version, missing/wrong token, plaintext on TLS listener, admin without mTLS, 429/Retry-After |
| Storage | v3 roundtrip, canonical state, indexes, finality halt, migration report | v1 reject, v2 requires explicit migration, corrupted commitment/range proof/key image, failed canonical update rollback, mutated stored rows |
| Security | Double-spend rejection, range/balance forgery rejection, finality halt, eclipse caps, SPV proof binding | Reorg > finality, coinbase extra, malformed parser input, mutation/DoS bounds |

## 5. Test infrastructure

The shared crate `kostacon-test-utils` (publish = false) provides:

* **`TestFixture`** — deterministic keys/addresses, synthetic mature blocks,
  chain state, valid confidential transaction builder and fully mined/validated
  next-block helper.
* **`MockStorage`** — in-memory `Storage` with block/meta/tip state and
  injectable failures for `save_block`, `set_canonical_chain`, `get_meta`,
  `set_meta` and `integrity_check`.
* **`MockTransport`** — in-memory `Transport`/`Connection`/`Listener` with
  shared listeners, non-blocking byte queues, onion support switch and dial
  recording.
* **`PropertyTestHarness`** — fixed-seed proptest config/runner.
* **`FuzzCorpus`** — recursive corpus loader, deterministic mutator,
  `synthetic(count)` generator and replay helper.

Contract tests for these interfaces live in
`crates/kostacon-test-utils/tests/interfaces.rs`.

## 6. Procedures

### 6.1 Unit, integration, feature and property tests

```bash
cargo test --locked --workspace --all-targets
cargo test --locked -p kostacon-core --no-default-features --features pouw
cargo test --locked -p kostacon-node --no-default-features --features pouw
cargo test --locked -p kostacon-net --features tor
cargo test --locked -p kostacon-rpc --features tls
cargo test --locked -p kostacon-node --features tls --test tls_integration
cargo test --locked -p kostacon-node --features cover_traffic --test v2_features

PROPTEST_RNG_ALGORITHM=chacha PROPTEST_RNG_SEED=1729 \
  cargo test --locked -p kostacon-crypto --test properties --test hardening_properties --test differential
PROPTEST_RNG_ALGORITHM=chacha PROPTEST_RNG_SEED=1729 \
  cargo test --locked -p kostacon-wallet --test decoy_properties
```

### 6.2 Coverage

The CI coverage job runs:

```bash
cargo llvm-cov --locked --workspace --all-features --branch \
  --ignore-filename-regex '(^|[\\/])(tests|examples)([\\/]|$)' \
  --lcov --output-path target/lcov.info
python3 scripts/check_coverage.py target/lcov.info

cargo llvm-cov --locked -p kostacon-crypto --all-features --branch \
  --ignore-filename-regex '(^|[\\/])(tests|examples)([\\/]|$)' \
  --lcov --output-path target/lcov-crypto.info
python3 scripts/check_coverage.py target/lcov-crypto.info \
  --global-line 0 --global-branch 0 --global-function 0
```

`check_coverage.py` parses LCOV, prints a per-crate Markdown table, writes it
to the GitHub step summary and fails on any gate. Coverage artifacts and the
Codecov upload are attached to the workflow run.

### 6.3 Mutation

Nightly runs `cargo mutants` for `kostacon-crypto` and `kostacon-core` (the
consensus crate, including `src/consensus.rs`) with all features and a
180-second per-mutant timeout. `check_mutants.py` computes
`(caught + timeout) / (caught + timeout + missed)` and requires >= 80%.
Unviable mutants and a failed baseline do not count as detected.

### 6.4 Fuzzing

`scripts/generate_fuzz_corpus.py --count 1000` creates 1,000 deterministic
inputs per target: `tx_json`, `block_json`, `frame`, `rpc`, `storage`, `spv`,
`onion`. The nightly matrix runs each target for 3,600 seconds:

```bash
cargo fuzz run <target> generated_corpus/<target> -- \
  -max_total_time=3600 -rss_limit_mb=4096 -timeout=30
```

The checked-in `fuzz/corpus/` remains the small high-value regression corpus;
the generated corpus is an artifact, not committed source. A crash, panic,
OOM or timeout is a failed gate. The deterministic offline replay/mutation
harness (`node/tests/fuzz_corpus.rs`) also runs in the default test suite.

### 6.5 Load

The release benchmark runs one scenario per engine with `--blocks 18
--validations 200`, bounded by `timeout 600` (10 minutes) per scenario. It
reports raw mine/verify latency, node block-production time, validation TPS
and transaction size. CPU/memory are sampled externally as described in
`PERFORMANCE.md`; memory is process working set, not a mainnet capacity claim.

## 7. CI layout

`.github/workflows/ci.yml`:

* `fmt`, `clippy` (all targets/features, `-D warnings`);
* `tests` matrix: default workspace, pouw-only core/node, pouw-on-pow,
  tor, TLS RPC/node, cover traffic, all-features compile;
* `property`: fixed-seed crypto/differential/consensus/parser/decoy suites;
* `coverage`: workspace + crypto thresholds, artifacts, Codecov;
* `load`: bounded release PoW/PoUW benchmark.

`.github/workflows/nightly.yml`:

* `fuzz`: one-hour cargo-fuzz job per parser target, corpus generated first;
* `mutation`: crypto and consensus-core campaigns with >= 80% gate.

## 8. Defect policy

Any failing property/differential/fuzz case is minimized and recorded in
`CHANGELOG.md` with severity and a regression test. An invariant violation is
fixed even if it requires a documented breaking change and migration; v0.4.0
found no protocol/API-breaking bug. The decoy underflow, the malformed-onion
DNS fallthrough and the yanked dependency/lockfile issue are the three fixed
findings of this release.

## 9. Entry and exit criteria

Entry: v0.3.0 baseline suite green; protocol/API/schema/version constants
unchanged.

Exit for a release candidate:

1. all CI jobs (including nightly fuzz and mutation) green on the release
   commit;
2. coverage and mutation thresholds met from attached artifacts;
3. every invariant has positive and negative traceability;
4. every fixed bug has a regression test and CHANGELOG entry;
5. load scenarios complete within their 10-minute bound;
6. audit-package documents list the measured results and any residual gaps.

Local offline verification for this branch establishes (1) compilation and
functional test correctness only. Numeric CI gates remain pending until the
workflows run in an environment with network/toolchain access; they are not
silently waived.

Local verification recorded on 2026-12-30:

* `cargo test --offline --workspace --all-targets`: **162 passed, 0 failed**
  across 32 test binaries;
* feature suites: `pouw-core` 36, `pouw-node` 14, `pouw_feature` 3, `tor` 26,
  `rpc tls` 9, `node tls` 1, `cover_traffic` 6 — all passed;
* `cargo fmt --all -- --check` and
  `cargo clippy --offline --workspace --all-targets --all-features -- -D warnings`:
  exit 0;
* release benchmark: PoW 28.47 tx/s validation, 39.478 ms average node block;
  PoUW 27.43 tx/s, 49.210 ms average node block (single workstation, initial
  difficulty; see `PERFORMANCE.md` §3.5).

Coverage, mutation and one-hour fuzz-campaign numbers are **not** included in
this local record because the required external tools were unavailable.
