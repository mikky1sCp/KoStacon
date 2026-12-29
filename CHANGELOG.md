# Changelog

All notable changes to KoStacon are recorded here. Severity uses
Critical / High / Medium / Low. "Test" names are Rust test functions or CI
checks that fail if the regression returns.

## [0.4.0] — 2026-12-30 — Test Coverage & Hardening

No protocol, transaction/block format, RPC API, P2P wire protocol, storage
schema or wallet format change. `PROTOCOL_VERSION` remains `0.3.0`, P2P
protocol 3, RPC API 3, schema `"3"` and wallet file v3. The software version is
`0.4.0`; the daemon agent string is `kostacond/0.4.0`.

### Fixed

* **[High, build/reproducibility]** Offline build could not resolve the
  workspace. No `Cargo.lock` was committed and the pinned
  `serde = "=1.0.229"` was yanked from crates.io, so a clean offline build
  failed before compiling any crate. Updated the pin to the available
  `1.0.230`, committed `Cargo.lock`, and made CI use `--locked` for tests,
  checks, coverage and load builds. Regression check:
  `scripts/check_lockfile.py` (CI `fmt` job) fails if the lockfile is missing,
  the serde pin and lock disagree, or a workspace package version is not
  locked; all CI cargo jobs also use `--locked`. No protocol/API impact.
* **[Low, decoy selection/numerical]** Gamma weights underflowed to zero for
  old mature outputs. `gamma_pdf` computed `exp(log_p)` without handling
  underflow; at `k = 19.28` the weight became exactly `0.0` around age 830,
  so `select_decoys` silently dropped mature outputs from the eligible pool.
  A finite log-density now clamps to the smallest positive `f64`, preserving
  strict positivity and the documented gamma support. Regression tests:
  `old_mature_decoy_weights_do_not_underflow_to_zero`,
  `prop_mature_weights_are_positive_finite_and_bounded`. Probability of such
  outputs being selected remains numerically negligible; no protocol change.
* **[Medium, P2P privacy/DoS]** Malformed `.onion` peer names fell through to
  DNS resolution. `is_valid_peer_addr` only special-cased syntactically valid
  v3 onion hosts; an invalid `.onion` label was treated like a clearnet DNS
  name, causing a resolver lookup (potential leak/stall) instead of a local
  rejection. Any host ending in `.onion` is now accepted only if it is a
  valid v3 onion and onion support is enabled; no DNS is attempted otherwise.
  Regression test: `prop_invalid_onion_labels_are_rejected`. No protocol/API
  change.

### Added

* Shared `kostacon-test-utils` crate with `TestFixture`, `MockStorage`,
  `MockTransport`, `PropertyTestHarness`, `FuzzCorpus` and contract tests.
* Property suites: crypto hardening (13), consensus (8 default + 5 PoUW),
  core parsers (10), P2P/onion parsers (10), decoy (11 properties + 5
  statistical/regression tests).
* Differential verifiers for CLSAG, Bulletproofs, Pedersen and Schnorr
  (independent equation-level implementations, valid + tampered cases).
* Regression/security integration tests for ring policy (8/16 accepted, 1/32
  rejected), duplicate ring members, forged range/fee/balance, mempool
  key-image double spend, extra coinbase, bad Merkle root, wrong difficulty
  and timestamp, RPC method registration and malformed params.
* Fuzz targets for RPC, storage, SPV and `.onion` (alongside existing
  tx/block/frame), deterministic 1,000-seed-per-target corpus generator and
  nightly one-hour fuzz jobs.
* `cargo-llvm-cov` coverage workflow with line/branch/function gates and
  Codecov badge/upload; `cargo-mutants` nightly campaigns with a >= 80% score
  gate; bounded release load job.
* `docs/TEST_PLAN.md`; updated invariant, traceability, threat-model and audit
  package documents for v0.4.0.

### Verification status

Local offline verification: full workspace tests (**162 passed, 0 failed**),
feature-gated suites and new hardening/property/differential tests pass;
rustfmt/clippy pass locally and run in CI.
Coverage, mutation and fuzz-campaign numeric results are produced only by the
nightly/CI jobs and are not claimed here. See `docs/TEST_PLAN.md` §2.

## [0.3.0] — Audit-ready release candidate

See the v0.3.0 audit package in `docs/AUDIT_PACKAGE.md` and
`docs/MIGRATION.md`. Major features: gamma decoys, Dandelion++ epochs,
optional Tor transport, matmul PoUW, persistent finality halt, SPV client,
RPC API v3 TLS/mTLS and storage schema v3.
