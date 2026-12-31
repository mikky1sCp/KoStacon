# KoStacon v0.6.0 — External Audit Package

## 1. Purpose and status

This package is the entry point for an independent review of KoStacon
v0.6.0, an **audit-ready release candidate for a test network**. It is not
evidence that an audit has occurred. **No external audit, independent
cryptographic review, machine-checked proof or production soak test has been
completed for this release.** Kani was not run because the tool was
unavailable; no Prusti/Creusot or other mechanized verification was run. The
package exists so a reviewer can find the claims, code, tests, threat
assumptions and known gaps without reverse-engineering the repository.

Release identity: workspace version `0.6.0`; `PROTOCOL_VERSION = "0.6.0"`;
transaction/block version 3; P2P protocol 3; RPC API 4 (request API versions
3 and 4 accepted); storage schema `"4"` with an explicit in-place
`migrate_v3_to_v4` from schema 3; wallet file v3. Ring policy is 8..=32 with
wallet default 16; decoys are wallet-driven. Repository root: the KoStacon
workspace containing `Cargo.toml`, `crates/`, `docs/`, `fuzz/` and
`.github/workflows/ci.yml`.

v0.6.0 is the **Protocol Depth & Hardening Release**. It is testnet-only and
adds no new assets, tokens, contracts, VM or proof aggregation. The v0.6
changes are concentrated in crypto batch verification (parallel fan-out),
variable ring sizes, wallet-driven calibrated decoys with a temporal window,
one-time subaddresses, a watch-only wallet, persistent mempool and RBF, peer
scoring/rate limiting/bans, partition-healing coverage, a pipelined
range-batch SPV path, cover-traffic measurement and storage schema v4. v0.4.0
supplied test/fuzz/CI hardening; v0.5.0 and v0.5.1 supplied wallet frontends,
devnet and packaging without protocol changes. The v0.6 delta is what this
package asks a reviewer to scrutinise; the baseline remains subject to the
existing external-audit gap.

The four v0.6 documents in this set are the authoritative v0.6 delta:
[THREAT_MODEL.md](THREAT_MODEL.md), [INVARIANTS.md](INVARIANTS.md),
[TRACEABILITY.md](TRACEABILITY.md) and this package. Companion documents
(`SPEC.md`, `ARCHITECTURE.md`, `RPC.md`, `TESTNET.md`, `MIGRATION.md`,
`PERFORMANCE.md`, `TEST_PLAN.md`) describe baseline mechanisms and may be
revised separately; where a companion still carries an older version
boundary, the code and these four v0.6 documents govern.

## 2. Package contents and review entry points

| Document | What a reviewer gets |
|---|---|
| [THREAT_MODEL.md](THREAT_MODEL.md) | Assets, adversaries, trust boundaries, cryptographic assumptions, attack catalogue and residual risks. v0.6 adds quantitative temporal analysis (fresh and old decoys), decoy calibration, cover-traffic cost/identifiability, RBF fee-tier limits, watch-only knowledge limits, DoS/scoring limits, partition bounds, crash windows, SPV trust limits and schema-migration analysis |
| [INVARIANTS.md](INVARIANTS.md) | Invariant register INV-1..INV-16 (retained/updated) and INV-17..INV-28 (new v0.6), enforcement points, manual proof sketches and explicit formal-tool gaps |
| [TRACEABILITY.md](TRACEABILITY.md) | v0.6 delta matrix, retained v0.4 acceptance criteria, invariant-to-test matrices, commands, evidence status and known gaps |
| [SPEC.md](SPEC.md) | Baseline protocol description: parameters, data structures, encodings/domains, Pedersen, stealth/subaddress, CLSAG, Bulletproofs, fee and coinbase proofs, key images, validation, PoW/PoUW, LWMA, Dandelion++, P2P, transports, SPV, storage, wallet, versioning |
| [ARCHITECTURE.md](ARCHITECTURE.md) | Component diagram, crate boundaries, runtime flows, trust boundaries, concurrency, feature flags |
| [TEST_PLAN.md](TEST_PLAN.md) | Test strategy, categories, coverage/mutation/fuzz procedures, gates, determinism rules, entry/exit criteria |
| [PRIVACY_ANALYSIS.md](PRIVACY_ANALYSIS.md) | v0.6 quantitative privacy analysis (decoy and subaddress statistical runs, bounded claims); engineering analysis, not an assurance report |
| [HARDWARE_WALLET.md](HARDWARE_WALLET.md) | Design-only hardware-signer interface (`HardwareSigner` trait) planned for a later release; no implementation in v0.6.0 |
| [CHANGELOG.md](../CHANGELOG.md) | Historical fixes (severity and regression tests), release notes and verification status; v0.6 release notes are maintained separately from this package |
| [MIGRATION.md](MIGRATION.md) | Schema and protocol migration guidance |
| [TESTNET.md](TESTNET.md) | Reproducible operator/test scenarios and the finality-halt recovery runbook |
| [PERFORMANCE.md](PERFORMANCE.md) + [bench/](bench/) | Methodology, release-build results, raw reports, environment and limits of the measurements |
| [RPC.md](RPC.md) | RPC transport, TLS/mTLS, auth, rate limiting, methods, endpoints, metrics and privacy rules |
| [fuzz/README.md](../fuzz/README.md) | Corpus layout, deterministic replay/mutation harness, optional coverage-guided targets |
| [README.md](../README.md) | Project overview, quick start and limitations |

Code review entry points (v0.6 files in bold in the tables below):

| Boundary | Paths |
|---|---|
| Privacy primitives | `crates/kostacon-crypto/src/{commitment,ring,range,stealth,keys,coinbase,hash,batch}.rs`; tests `crates/kostacon-crypto/tests/{properties,differential,hardening_properties,v6_batch_ring}.rs` |
| Validation and consensus | `crates/kostacon-core/src/{validation,consensus,params,encode,types,state,mempool}.rs`; PoUW module in `consensus.rs`; tests in-module, `v6_core.rs`, `crates/kostacon-node/tests/{pouw_feature,v6_core_mempool}.rs` |
| Decoys and wallet | `crates/kostacon-wallet/src/{decoy,watch_only,lib}.rs`, `src/bip39.rs`; tests in-module and `tests/{v6_wallet,v6_privacy_stats,decoy_properties}.rs`, node `v6_features.rs` |
| Dandelion/P2P/Tor | `crates/kostacon-net/src/{network,protocol,transport,scoring}.rs`; `crates/kostacon-net/tests/{network,scoring}.rs`; node handlers in `service.rs` |
| Finality/fork choice/partition | `crates/kostacon-node/src/service.rs`; tests in `service::tests`, `tests/v2_features.rs`, `tests/v6_features.rs`, `tests/integration.rs` |
| SPV | `crates/kostacon-spv/src/lib.rs`, `tests/integration.rs`, `examples/spv_sync.rs` |
| Storage | `crates/kostacon-storage/src/lib.rs`, `tests/sqlite.rs` |
| RPC/TLS | `crates/kostacon-rpc/src/lib.rs`, `crates/kostacon-node/src/rpc_backend.rs`, `tests/tls_integration.rs` |
| Daemon/config/migration | `crates/kostacon-node/src/main.rs`, `src/genesis.rs`, `genesis.json` |
| Fuzz corpus | `fuzz/corpus/` and `crates/kostacon-node/tests/fuzz_corpus.rs`; v0.6 `fuzz/fuzz_targets/batch.rs` and `fuzz/corpus/batch/` |
| Test infrastructure | `crates/kostacon-test-utils/`; property/differential suites listed in [TEST_PLAN.md](TEST_PLAN.md) |

All library crates, the daemon and benchmarks forbid `unsafe` code. The
test-only `kostacon-test-utils` crate is also `#![forbid(unsafe_code)]`.

## 3. Changed crypto, decoy and wallet files (exhaustive)

The table lists every file changed or added under `crates/kostacon-crypto`,
`crates/kostacon-wallet` and the crypto-adjacent core files in the v0.6
working-tree delta against the v0.5.1 baseline. “New” means added in v0.6.

| File | Change | What to review |
|---|---|---|
| `crates/kostacon-crypto/src/batch.rs` (new) | Parallel `verify_clsag_batch`/`verify_range_batch`; worker chunks, lowest failing index, worker panic → error | No algebraic/randomized batching, no aggregation; equivalence with single verifiers; panic handling; thread-count behavior; determinism of failure index |
| `crates/kostacon-crypto/src/lib.rs` | Adds `batch` module/API exports and `SUPPORTED_RING_SIZES` export | No primitive/domain change; public API naming |
| `crates/kostacon-crypto/src/ring.rs` | `DEFAULT_RING_SIZE` 8 → 16; `MAX_RING_SIZE` 16 → 32; adds `SUPPORTED_RING_SIZES = [8,16,32]` | CLSAG equations unchanged for all lengths; canonical encodings; ring length bounds; compatibility of old 8..=16 rings |
| `crates/kostacon-crypto/src/error.rs` | Adds `CryptoError::Internal` for a failed batch worker | Fail-closed behavior; error surface |
| `crates/kostacon-crypto/tests/hardening_properties.rs` | Ring boundary property updated to 1/2/32/33 (32 accepted, 33 rejected) | Boundary coverage; retained property coverage |
| `crates/kostacon-crypto/tests/v6_batch_ring.rs` (new) | Batch-vs-single tests for CLSAG/range; mixed ring sizes; lowest failing index; property tests; oversized ring rejection | Whether tests actually assert equivalence and failure indices |
| `crates/kostacon-crypto/benches/batch_verify.rs` (new) | Batch benchmarking | Claims of performance are not security evidence; measure on reviewer hardware |
| `crates/kostacon-crypto/examples/batch_seed.rs` (new) | Batch example/seed utility | Does not affect consensus; check for misleading claims |
| `crates/kostacon-crypto/Cargo.toml` | Benchmark/example metadata for the new targets | No dependency/security change beyond target wiring |
| `fuzz/fuzz_targets/batch.rs` (new) | Differential fuzz target: up to 32 range proofs; batch result must equal independent verifiers | Whether the oracle is genuinely independent; input caps |
| `fuzz/corpus/batch/valid.json` (new) | Batch fuzz corpus seed | Corpus validity, determinism |
| `crates/kostacon-wallet/src/decoy.rs` | v0.6 calibrated `DecoyPolicy`, temporal window/jitter, age-bucket sampling, log-density weights, statistics helpers/tests; old `select_decoys` retained for compatibility/tests | Calibration estimator and threshold, age-vs-output weighting, window arithmetic and clamp, fallback branch, bucket depletion/without-replacement behavior, statistical test methodology and thresholds |
| `crates/kostacon-wallet/src/lib.rs` | Default ring 16; `build_transaction` uses the calibrated selector and unbounded fallback; one-time subaddress API; `watch_only` module/export; scan key cache; parallel/incremental scanning and tests | No real-input/duplicate decoys; ring degradation floor; one-time index semantics; per-index keys; scan equivalence and dedup; cache lifetime (memory only); stale comments noted in §8 |
| `crates/kostacon-wallet/src/watch_only.rs` (new) | View-key-only wallet; `can_spend() == false`; `try_spend` hard error; `spent = None`; output scan verifies commitment opening and range proof; per-address view keys; `address_index` is entry position | No path to spend/key images; spend-status semantics; foreign/wrong view-key rejection; range-proof check; whether RPC callers can misread gross balance |
| `crates/kostacon-wallet/tests/v6_wallet.rs` (new) | Rings 8/16/32; degradation; decoy age/exclusion; one-time subaddress distinctness; watch-only scanning/spend refusal; parallel/incremental scan equality | Tests assert the claimed behavior; main-only watch case; spent-status math |
| `crates/kostacon-wallet/tests/v6_privacy_stats.rs` (new) | 4096 one-time subaddresses: encoding/ECDH-view/view/spend key distinctness vs each other and main; SHA-256 first-byte chi-square uniformity | Statistical test design, extractor choice, thresholds; it is not a proof of unlinkability |
| `crates/kostacon-wallet/benches/scanning.rs` (new) | Scan benchmarking | Performance-only; not privacy evidence |
| `crates/kostacon-wallet/Cargo.toml` | Benchmark/test metadata for new targets | No dependency/security change beyond target wiring |

Crypto-adjacent core enforcement (changed in v0.6):

| File | Change | What to review |
|---|---|---|
| `crates/kostacon-core/src/params.rs` | `PROTOCOL_VERSION` 0.6.0; ring re-exports incl. `SUPPORTED_RING_SIZES`; decoy window/calibration constants | Constants match wallet/consensus; no unintended protocol encoding change |
| `crates/kostacon-core/src/validation.rs` | Rings 8..=32; range and CLSAG verification via batch helpers; lowest failure index | Batch use preserves single-verification semantics; ordering of checks; no aggregation |
| `crates/kostacon-core/src/consensus.rs` | PoUW `matmul_mod` kernel: transpose B, 4-way accumulation per reduction | Bit-identical result vs schoolbook; overflow bounds; no PoUW predicate/consensus change |
| `crates/kostacon-core/tests/v6_core.rs` (new) | Differential matmul tests for 0..=9, remainder sizes, consensus 32, extreme values, identity/zero/max matrices, determinism and range | Test oracle independence; explicit remainder paths |
| `crates/kostacon-core/tests/hardening.rs` | Ring-policy edges updated to 1/33; duplicate-ring checks | Test still matches consensus policy |
| `crates/kostacon-core/benches/matmul.rs` (new) | Matmul benchmarking | Performance-only |

The old decoy selector (`select_decoys`, per-output gamma weights) and its
v0.4 property/statistical tests remain in `decoy.rs`/`tests/decoy_properties.rs`.
The wallet's `build_transaction` uses the new age-first `DecoyPolicy`; a
reviewer should confirm no production path still uses the old per-output
selector. (The module comments are stale; see §8.)

## 4. Other changed protocol and test files

This list is supplied for completeness; the crypto/decoy files above are the
required exhaustive set. Files are relative to the workspace root.

* **Core:** `crates/kostacon-core/{Cargo.toml,src/mempool.rs,src/storage.rs,src/params.rs,src/validation.rs,src/consensus.rs}`.
  Mempool adds snapshot types and RBF; storage trait adds mempool/peer-score
  methods; params/validation/consensus are described above.
* **Networking:** `crates/kostacon-net/src/{lib.rs,network.rs,scoring.rs}` and
  `crates/kostacon-net/tests/scoring.rs`. Adds peer score/event/ban types,
  token bucket, accept-loop ban check, message-loop rate limiting and
  score metrics; tests cover bans, penalties, persistence and expiry.
* **Node:** `crates/kostacon-node/{Cargo.toml,src/main.rs,src/rpc_backend.rs,src/service.rs}`,
  `examples/v6_bench.rs`, and tests
  `tests/{v6_core_mempool.rs,v6_features.rs,v2_features.rs,hardening.rs,integration.rs,ux_rpc.rs}`.
  Node changes add watch-only RPC/state, mempool snapshot restore/persist,
  peer-score persist/load, cover-traffic stats, finality/partition coverage,
  RPC API 4 handlers and feature wiring.
* **RPC:** `crates/kostacon-rpc/src/lib.rs` (RPC API 4, supported versions
  4/3, admin list additions `createwatchwallet`/`banpeer` and tests).
* **SPV:** `crates/kostacon-spv/src/lib.rs` and `tests/integration.rs`
  (range batch in transaction validation and view scanning, proof cache,
  `verify_tx_proofs_batch`, pipelined header sync).
* **Storage:** `crates/kostacon-storage/{Cargo.toml,src/lib.rs,tests/sqlite.rs}`
  (schema 4, `migrate_v3_to_v4`, mempool/peer-score tables, schema-migration
  log, migration tests).
* **Test infrastructure:** `crates/kostacon-test-utils/src/lib.rs`
  (fixture/default updates), `crates/kostacon-devnet/src/up.rs` and
  `crates/kostacon-wallet-core/{src/test_rpc.rs,tests/ux_scenarios.rs}`
  (supporting assumptions/fixtures), `crates/kostacon-node/tests/ux_rpc.rs`.
* **Fuzz/tooling:** `fuzz/Cargo.toml`, `fuzz/fuzz_targets/rpc.rs`,
  `scripts/generate_fuzz_corpus.py`, `.github/workflows/nightly.yml`.
* **Build/release:** `Cargo.toml` and `Cargo.lock` (version and new targets),
  plus the crate manifests listed above.

## 5. Claims and non-claims

### Claimed for this release (subject to the limitations in §8)

* Ristretto255 Pedersen commitments, CLSAG (rings 8..=32, default 16),
  single-value 64-bit Bulletproofs, stealth addresses, per-index key
  derivation, key images and confidential coinbase are implemented as
  described and covered by unit/property/integration tests. The prior
  cryptographic primitives are unchanged; v0.6 adds parallel batch checking
  of the same predicates and extends the ring range.
* Wallet-driven decoy selection uses a gamma age law calibrated from eligible
  output ages (method of moments, static fallback), age-bucket-uniform output
  choice and a temporal window with bounded jitter, with real-input exclusion
  and no duplicates. It is tested statistically and by property tests.
* Batch verification is a parallel fan-out whose acceptance equals the
  conjunction of single verifications and which reports the lowest failing
  index; it is not algebraic batching and performs no proof aggregation.
* One-time subaddresses use independent per-index view/spend keys; the
  4096-address tests find no shared public linkability tag among sampled
  addresses, and a view key for one index does not recognize other indices.
* A watch-only wallet scans watched addresses, verifies commitments and range
  proofs, refuses all spending, and cannot determine spent status.
* The mempool snapshot persists across restart and is revalidated against
  current chain state; RBF accepts only the identical key-image set at a
  strictly higher public fee tier; failed replacements leave the original.
* Peer scoring, per-connection token-bucket rate limiting and address-keyed
  bans are implemented and persisted in schema v4.
* Partition recovery within the 12-block finality depth is covered by a
  two-node test; deeper replacements still halt.
* Cover traffic is compile-time and runtime opt-in, emits a real
  self-transfer of the configured amount (default 1 KST; atomic-unit flag/config;
  0 skips) with aggregate-only statistics, and is tested for shape
  indistinguishability from a wallet self-transfer plus a 16-vs-16 ring-age KS
  test at the default amount. Non-default amounts are not statistically tested.
* SPV validates headers, Merkle inclusion, range proofs/commitments and the
  confidential balance, verifies output/fee range proofs in a parallel batch,
  caches verified proofs and pipelines up to one next 64-header batch.
* Storage schema v4 is additive and migrates from schema 3 in place after an
  explicit call, preserving chain data, the finality halt and operator meta;
  v2 still requires archival migration and resync.
* RPC API 4 supports v3 and v4 requests and adds watch-only and peer
  management methods; `createwatchwallet` and `banpeer` are admin-gated.
* The PoUW matmul kernel optimization is tested to be bit-identical to the
  schoolbook kernel; the PoUW predicate and consensus rules are unchanged.

### Not claimed

* **No independent external audit has been performed.** No claim that the
  cryptography, consensus, wallet, networking or storage has no
  vulnerabilities. This package is not a certification.
* **No machine-checked proof** (Kani/Prusti/Creusot or other). Manual proof
  sketches plus property, differential and statistical tests only. Kani was
  not run because it was unavailable.
* **No mainnet readiness, real-value safety or production TPS/soak
  guarantee.** Benchmark results are single-workstation, small-chain and
  initial-difficulty where present.
* **No new assets, tokens, smart contracts or VM.** No ZK-SNARK/STARK, no
  post-quantum security.
* **No proof aggregation, Bulletproofs+ or algebraic batch verification.**
  Batch verification verifies every proof separately and only parallelizes
  the work.
* **No hardware-wallet implementation.** A design-only interface plan is in
  [HARDWARE_WALLET.md](HARDWARE_WALLET.md) (a planned `HardwareSigner` trait for
  a later release); v0.6.0 implements no Ledger/Trezor transport, device
  firmware or signing app. The watch-only wallet is not a hardware wallet and
  no device protocol is included.
* **No mobile client, no embedded Tor/arti/I2P**, no mixnet, no
  checkpoint/signed finality, no authenticated Dandelion++ stem graph, no
  production fee market, no SPV fork following or multi-peer header
  selection, no compact filters/PIR.
* **No authenticated peer identities or Sybil-resistant banning.** Peer
  scores and bans are address-keyed (source port included), inbound has no
  per-IP cap, and the rate limit counts messages, not bytes.
* **No guarantee that decoy selection hides real spends.** Gamma calibration
  and the temporal window are heuristics; the v0.6 tests validate the fitted
  law against output-age supply, not real-spend ages. See §8.
* **No compatibility with Monero or Pearl**, and no ML-training utility for
  PoUW. PoUW's “useful” computation is a deterministic matmul circuit only.
* **No persistence of watch-only state across restart**, and no guarantee
  that a watch-only balance is a spendable or final balance.
* **No atomic wallet save, memory zeroization or secure element.** Secrets
  exist in process memory.

## 6. Pre-mainnet audit scope

Before real-value use, an independent auditor should cover at least the
following. This is the explicit pre-mainnet scope; **none of it has been
externally completed**.

1. **Crypto and decoy layer (primary v0.6 focus):** every changed file in §3
   — `batch.rs` equivalence and fail-closed behavior; ring-range constants
   and validation; the PoUW matmul differential; the calibrated decoy
   estimator, temporal window and fallback; age-bucket sampling; one-time
   subaddress key separation and the 4096-address tests; watch-only scan and
   spend boundary. Include the existing carry-over review of CLSAG,
   Bulletproofs, Pedersen, stealth/subaddress, coinbase and generator
   derivation.
2. **Consensus/value conservation:** validation order and batch integration,
   key-image uniqueness under RBF, range/fee proofs, coinbase schedule,
   PoW/PoUW engine separation, fork choice, finality-depth guard and
   partition/reorg behavior.
3. **Mempool/RBF/persistence:** identical-key-image and strictly-higher-tier
   rule, validation-before-replace, snapshot restore revalidation/TTL/counters,
   corruption handling, reorg rebuild, and crash behavior at the chain/snapshot
   boundary.
4. **Networking:** peer scoring/penalty arithmetic and ban enforcement,
   address-keyed identity limitations, token-bucket/per-connection semantics,
   inbound slot handling, discovery caps, Dandelion++, partition recovery and
   cover-traffic noticeability.
5. **SPV:** header validation and pipelining, Merkle/proof binding, range
   batch and commitment/balance checks, view scanning, proof cache and the
   documented absence of CLSAG/UTXO/cross-transaction key-image checks and
   fork following.
6. **Storage and migration:** schema gate, v3→v4 transaction/atomicity and
   preservation claims, v2 archival path, downgrade behavior, integrity
   checks, unencrypted-at-rest exposure and SQLite durability settings.
7. **RPC/wallet secrets:** API 4 compatibility, TLS/mTLS/bearer enforcement,
   admin gating of `createwatchwallet`/`banpeer`, watch-only output exposure,
   wallet KDF/AEAD, export/import, seed disclosure and log/response privacy.
8. **Tests/claims/evidence:** whether tests assert the claims, whether the
   statistical tests are sound, CI feature coverage, fuzz targets,
   deterministic corpus, benchmark methodology and the limits of every
   “anonymous” or “verified” statement.

Separately, before any mainnet launch, the v0.5 wallet frontends
(wallet-core/CLI/TUI/GUI), devnet tooling and installers require their own
security/UX review; they are outside this protocol audit scope. Hardware
wallet support is absent and would need a separate design/audit. Mobile,
embedded Tor and production/multi-host performance remain out of scope.

## 7. Suggested review order and questions for auditors

1. **Crypto/batch/ring:** read `batch.rs`, `ring.rs`, the range verifier and
   `validation.rs` batch call sites. Check no aggregated/randomized equation
   is used, worker panics fail closed, lowest-index reporting is correct, ring
   bounds are enforced at every boundary, and CLSAG/range equations are
   unchanged. Check the v0.6 matmul kernel against the schoolbook oracle for
   remainder sizes and overflow.
2. **Decoys/wallet:** read `decoy.rs` and `build_transaction`. Recompute the
   calibration estimator, window arithmetic and fallback; verify the age-first
   vs per-output distinction; check input selection's interaction with old
   inputs and the temporal cap; check one-time subaddress index semantics and
   whether any view key/tag links indices; check watch-only cannot reach a
   spend or key-image path.
3. **Mempool/RBF/persistence:** read `mempool.rs` (`add_at`, snapshot,
   restore) and storage/node persistence. Check conflict detection, exact
   key-image-set equality, tier-only ordering, validation exclusions,
   removal-after-validation, TTL/sequence restoration and crash windows.
4. **Networking:** read `scoring.rs`, network accept/read paths and node
   persistence. Check score transitions, ban checks before slots, token-bucket
   edge cases, whether source-port/IP rotation evades enforcement, whether
   inbound/peer-score state is bounded, and whether partition handling can
   bypass the finality guard.
5. **SPV:** read `validate_spv_transaction`, `verify_tx_proof`,
   `sync_headers` and the range batch. Check the missing CLSAG/UTXO checks are
   correctly disclosed, pipelining cannot accept an unvalidated header, and
   the proof cache cannot return a false success.
6. **Storage/RPC:** read the schema gate, `migrate_v3_to_v4`, RPC API 4
   parsing, admin list and watch-only handlers. Check direct-open/refusal
   paths, data preservation, mTLS gating and response privacy.

Questions we would like an auditor to answer explicitly:

* **Batch/rings:** Can any batch accept a proof set that single verification
  would reject, or reject one that singles accept? Can a worker panic or an
  empty/mixed batch turn into acceptance? Is any form of algebraic batching or
  proof aggregation actually used? Are all consensus and wallet ring bounds
  consistent at 8..=32, and is any old 8..=16 assumption still enforced?
* **Decoys:** Is the calibration estimator statistically sound for the
  distribution it targets? Does age-first selection actually give the claimed
  age marginal after bucket depletion? Under what real-spend-age distribution
  can the fresh-decoy or old-decoy attack identify the real input? Does the
  oldest-first input order or the small-chain fallback break the temporal-cap
  claim? Does the temporal cap make long-held inputs uniquely identifiable?
  Are the 100k-sample chi-square/KS thresholds and test data meaningful?
* **Subaddresses/watch-only:** Do per-index keys truly avoid a shared public
  linkability tag, including ECDH view keys? Can a view key for one index
  recognize another index? Can a watch-only wallet ever create a key image,
  sign, spend or derive spent status? Does any RPC leak more than the intended
  watched-output data? Is the gross-balance/`spent = None` presentation
  unambiguous?
* **Mempool/RBF:** Can a transaction with a non-identical input set or an
  equal/lower tier replace an entry under any ordering or race? Is the old
  entry ever removed before validation? Does restore ever accept a stale,
  mined, conflicting or tampered transaction? What is lost on a crash between
  chain commit and snapshot commit? Is the replaced-by map bounded?
* **Peer scoring/DoS:** What is the cost of evading an address-keyed ban by
  changing source port/IP? Can one host fill inbound slots? Is the rate limit
  effective against byte-heavy or verification-expensive messages? Are the
  score table, ban table or persisted state bounded? Does ban expiry
  rehabilitate a peer? Are NAT-shared peers falsely banned?
* **Partition/SPV:** What happens with a losing branch of 13 or more blocks?
  Can a peer manipulate the headers-first/fork-discovery path to bypass the
  finality guard? Can a malicious SPV peer make the client accept an invalid
  spend or a false balance, and are those limits accurately documented? Can
  pipelined header delivery cause a header to be accepted without validation
  or unbounded buffering?
* **Crash/migration/RPC:** Does v3→v4 preserve every chain row, halt, meta key
  and integrity check, and is the migration atomic under a crash? Is the v2
  archival path safe and clearly non-upgrading for coins? Can a direct open or
  rerun silently reinterpret data? Are the new admin methods correctly gated,
  and can watch-only/peer-management RPC leak secrets or bypass auth?
* **Claims/evidence:** Do the tests actually assert the properties, or do they
  restate implementation formulas? Are the statistical and fuzz tests
  meaningful, and are they in the default/feature CI matrix? Are the
  statements in the four v0.6 documents consistent with the code, especially
  where comments still use older ring/gamma wording?

## 8. Reproducing the evidence, limitations and stale documentation

The checked-in performance reports use Windows 10 Pro 22H2, Intel Core
i3-12100 (4 cores/8 logical CPUs), rustc/cargo 1.99.1 and a release profile;
other hosts will differ. v0.6 did not add a production soak claim. The
following commands reproduce the intended evidence; they are not asserted as
already run for this documentation update.

Focused v0.6 suites:

~~~powershell
cargo test --offline --locked -p kostacon-crypto --test v6_batch_ring
cargo test --offline --locked -p kostacon-core --features pouw --test v6_core
cargo test --offline --locked -p kostacon-net --test scoring
cargo test --offline --locked -p kostacon-node --test v6_core_mempool
cargo test --offline --locked -p kostacon-node --test v6_features
cargo test --offline --locked -p kostacon-node --features cover_traffic --test v6_features cover_traffic_is_indistinguishable_from_wallet_self_transfer -- --nocapture
cargo test --offline --locked -p kostacon-wallet --test v6_wallet
cargo test --offline --locked -p kostacon-wallet --test v6_privacy_stats
cargo test --offline --locked -p kostacon-wallet --lib decoy::tests -- --nocapture
cargo test --offline --locked -p kostacon-spv --test integration
cargo test --offline --locked -p kostacon-storage --test sqlite
~~~

Default, feature, format and lint checks:

~~~powershell
cargo fmt --all -- --check
cargo clippy --offline --locked --workspace --all-targets --all-features -- -D warnings
cargo test --offline --locked --workspace --all-targets
cargo test --offline --locked -p kostacon-core --no-default-features --features pouw
cargo test --offline --locked -p kostacon-node --no-default-features --features pouw
cargo test --offline --locked -p kostacon-net --features tor
cargo test --offline --locked -p kostacon-rpc --features tls
cargo test --offline --locked -p kostacon-node --features tls --test tls_integration
cargo test --offline --locked -p kostacon-node --features cover_traffic --test v2_features
cargo test --offline --locked -p kostacon-node --no-default-features --features pouw,tor,tls,cover_traffic --no-run
cargo test --offline --locked -p kostacon-node --test fuzz_corpus -- --nocapture
~~~

Coverage, mutation and nightly fuzz gates are defined by
`scripts/check_coverage.py`, `scripts/check_mutants.py` and
`.github/workflows/`; they require external tools/CI artifacts and are not
claimed here. The `fuzz/` workspace is separate from the offline workspace
build; the v0.6 batch target needs `libfuzzer-sys`.

**Evidence status.** Test names in this package and in the three companion
v0.6 documents were checked against the checked-in Rust sources; the v0.6
tests and fuzz target exist. No v0.6 test, coverage, mutation or fuzz-campaign
result is asserted by these documents. Earlier release results recorded in
[CHANGELOG.md](../CHANGELOG.md) do not establish v0.6 status. A release gate is
not satisfied until the relevant CI jobs and the external audit are complete
and their artifacts attached.

**Limitations and known gaps (mainnet-blocking; severity is for real-value
use).**

| Gap | Why it matters | Current status |
|---|---|---|
| No independent external audit | Unknown implementation/protocol defects; critical for real funds | Package ready; audit not performed |
| No machine-checked proof; Kani unavailable/not run | Assurance rests on manual arguments and tests | Manual proofs + property/differential/statistical tests only |
| Calibration targets output-age supply, not observed spend ages | Fresh-decoy attacks when real spends are younger than supply; the v0.6 health/static test does not measure real spending | Quantified in THREAT_MODEL §4.3; empirical calibration deferred |
| Temporal cap exposes real inputs older than the cap; oldest-first tie order can select old inputs; small-chain fallback removes cap | Age alone can identify the real input for long-held outputs | Documented; no dedicated end-to-end privacy test for fallback/old-input interaction |
| Ring default 16, range 8..=32 | Small anonymity set; larger rings do not fix distribution mismatch | Implemented/tested; no anonymity proof |
| Watch-only gross balance, entry-position `address_index`, no persistence | Operators may mistake gross for spendable; labels may not match derivation indices | Documented/tested for core claims; UX disclosure incomplete |
| RBF is node-local and tier-only; replaced-by map unbounded; crash can revert a replacement | No consensus finality; fee bump within tier impossible; memory growth | Implemented/tested for acceptance; residual documented |
| Mempool persistence is best-effort; chain/snapshot separate transactions; `synchronous = NORMAL` | Recent pending txs or score updates can be lost on a crash | Restore tests cover stale/corrupt/expired; no commit-boundary fault injection |
| Peer scoring/bans are address-keyed; no per-IP inbound cap; rate limit per message; sticky bans; unbounded score table | Port/IP rotation evades bans; one host can fill inbound slots; byte-heavy flood cost | Scoring/rate tests pass in code; DoS resistance is incomplete |
| Partition deeper than 12 blocks halts; no automatic healing test | Liveness requires operator; possible chain-split confusion | v0.6 tests an 18-vs-2 fork only |
| SPV lacks CLSAG/UTXO checks, multi-peer selection, fork following; pipelining edge cases untested | Malicious miner/peer can feed invalid spends or withhold; privacy/availability limited | Documented; range-proof/commitment validation and batch test present |
| Schema v3→v4 has no commit-boundary fault-injection test; v2 archive ends at v4 but requires resync | Migration failure behavior argued, not fault-tested; v2 coins not preserved | v3→v4 preservation/refusal tests present |
| Unencrypted chain, mempool, peer-score data and WAL/SHM; wallet secrets in memory; no secure element | Datadir/host compromise exposes data; no zeroization | Documented; outside v0.6 cryptographic claims |
| Cover traffic default 1 KST (configurable atomic amount)/tier 0/interval; burn above floor; observable stats | Not indistinguishability from arbitrary payments; can cost funds; non-default amounts may change shape and are untested statistically | Tested for shape + default-amount ring-age KS; residual in THREAT_MODEL §4.5 |
| Tor is external SOCKS5 only; no global passive-observer protection | Network metadata remains; local proxy trusted | Optional, documented |
| No hardware-wallet implementation; no mobile; v0.5 frontends/devnet not re-audited here | End-user security depends on separate frontend review | Plan/interface-level only for hardware; separate UX review required |
| Stale inline documentation | Older wording may remain in less-travelled comments/tests despite the v0.6 audit pass | The v0.6 pass corrected the default-ring, `wallet_set_ring_size`, wallet builder/decoy, schema/RPC and `--migrate-storage` help examples. Auditors should grep for `8..=16`, `schema v3`, `RPC API v3` and `gamma(k=19.28` and treat v0.6 code plus tests as authoritative |
| CI coverage/mutation/fuzz results not attached for v0.6 | Release gate evidence incomplete | Gates defined; pending CI |
| No checkpoints, signed finality, production fee market, authenticated peer identity, SPV fork following or UTXO pruning | Production security/liveness assumptions remain | Out of scope for v0.6 |

Residual-risk detail and mitigations are in
[THREAT_MODEL.md](THREAT_MODEL.md); invariant-level evidence is in
[INVARIANTS.md](INVARIANTS.md) and [TRACEABILITY.md](TRACEABILITY.md). Do not
treat this package as a certification.
