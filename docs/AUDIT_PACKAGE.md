# KoStacon v0.7.0 — Audit Package

> **TRUTH STATEMENT: NO EXTERNAL AUDIT HAS BEEN COMMISSIONED OR PERFORMED.**
> v0.7.0 is an **unaudited testnet-only** release. This package is the
> preparation and evidence bundle for a future independent audit; it is not
> an audit report, an audit opinion or a certificate. The machine-readable
> status is `AuditStatus::NotCommissioned` in `crates/kostacon-audit`, with
> release posture `UnauditedTestnet` and all Kani outcomes `NotRun`.

| Field | v0.7.0 value |
|---|---|
| Release | `0.7.0` — Audit & Stabilization Release |
| Software version / protocol identity | `0.7.0` / `PROTOCOL_VERSION = "0.7.0"` (human-readable only) |
| Frozen wire formats | `TX_VERSION = 3`, `BLOCK_VERSION = 3`, P2P protocol `3` |
| RPC API | v4, accepts `[4, 3]` |
| Storage schema | `"4"` |
| Wallet file | v3 (`wallet.v3.json`) |
| Network posture | **Testnet only** (`mainnet` rejected; coins have no value) |
| External audit status | **Not commissioned / not completed** |
| External auditor / report URL | None / none |
| Internal review findings | AUD-001..AUD-008, all `Fixed` (see [AUDIT_REPORT.md](AUDIT_REPORT.md)) |
| Formal verification | 0 proven; 4 test-backed hypotheses; 4 Kani harnesses `NotRun` ([FORMAL_VERIFICATION.md](FORMAL_VERIFICATION.md)) |
| Release gate | `cargo test -p kostacon-audit`; posture `UnauditedTestnet` |
| Change policy after release | [PROTOCOL_FREEZE.md](PROTOCOL_FREEZE.md) (hard fork + CHANGELOG only) |

## 1. Purpose and status

This document gives an independent reviewer everything needed to evaluate
v0.7.0: scope, entry points, changed files, build/reproduce commands, test
evidence status, formal-verification limits, internal findings, privacy/protocol
caveats and the remaining work before an external audit or mainnet can be
considered.

It does **not** claim that an external audit occurred. Earlier v0.3–v0.6 audit
packages were likewise preparation documents. The v0.7.0 audit gate in
`kostacon-audit` refuses to report `Audited` while:

* `status != Completed`;
* no public report URL exists;
* a Critical/High finding is open/deferred/not resolved or a fixed Critical/High
  finding lacks regression tests;
* a Medium finding is open or a deferred/accepted Medium/Low finding lacks a
  disposition note; or
* the scope is invalid/missing required areas.

`AuditReport::unaudited_v070()` currently has only two gate violations:
`AuditNotCompleted { status: NotCommissioned }` and `ReportNotPublished`. All
eight internal findings are fixed and test-backed.

## 2. Package contents and review entry points

| Document / path | Purpose |
|---|---|
| [AUDIT_REPORT.md](AUDIT_REPORT.md) | Honest status, internal finding register (AUD-001..008), gate evaluation, limitations |
| [FORMAL_VERIFICATION.md](FORMAL_VERIFICATION.md) | FV-01..FV-08 register, Kani harness locations, tool availability, fallbacks |
| [PROTOCOL_FREEZE.md](PROTOCOL_FREEZE.md) | Frozen protocol/RPC/schema/identity surface and hard-fork process |
| [SPEC.md](SPEC.md) | Normative protocol, crypto, validation, mempool, P2P, SPV, storage, wallet, RPC/versioning specification |
| [THREAT_MODEL.md](THREAT_MODEL.md) | Assets, adversaries, attack catalogue, residual risks and mitigation-to-test map |
| [INVARIANTS.md](INVARIANTS.md) | Invariant register, proof sketches, automated-test status |
| [TRACEABILITY.md](TRACEABILITY.md) | Requirements → implementation → tests/gates traceability |
| [TEST_PLAN.md](TEST_PLAN.md) | Test categories, procedures, CI layout, gates and evidence status |
| [TESTNET.md](TESTNET.md) | v0.7.0 testnet preset, Docker rehearsal, faucet/explorer/health, operator runbook |
| [BUG_BOUNTY.md](BUG_BOUNTY.md) | Disclosure/bounty scope, severity, process, safe harbor |
| [HARDWARE_WALLET.md](HARDWARE_WALLET.md) | Design-only hardware signer interface (not shipped) |
| [BENCHMARKS.md](BENCHMARKS.md) | Benchmark methodology/results and limitations |
| [PRIVACY_ANALYSIS.md](PRIVACY_ANALYSIS.md) | Decoy/subaddress/cover-traffic/watch-only privacy analysis and residual risks |
| [MIGRATION.md](MIGRATION.md) | Compatibility and datadir migration runbook |
| [ARCHITECTURE.md](ARCHITECTURE.md), [RPC.md](RPC.md), [PERFORMANCE.md](PERFORMANCE.md) | Architecture, RPC reference and performance notes |
| [../SECURITY.md](../SECURITY.md), [../README.md](../README.md) | User-facing security posture and release overview |
| [../CHANGELOG.md](../CHANGELOG.md) | Release history, v0.7.0 changes and verification notes |
| `crates/kostacon-audit/` | Machine-checkable scope, finding register, gate and formal harness metadata |
| `crates/kostacon-testnet/` | v0.7.0-only testnet services (config, faucet, explorer, health, HTTP) |
| `crates/kostacon-core/tests/v7_mempool_hardening.rs` | AUD-001..004 regression tests and snapshot/RBF checks |
| `crates/kostacon-net/tests/frame_bound_probe.rs` | Frame preallocation/buffer-release and listen_addr bounds |
| `scripts/` | `check_docs.py`, `check_coverage.py`, `check_mutants.py`, `check_lockfile.py`, `package_release.py`, installers |
| `.github/workflows/` | CI (`v7_depth`, property, coverage, devnet, install-test), nightly fuzz/mutation/formal, release packaging |

## 3. Audit scope (`AuditScope::v070`)

In scope:

1. **cryptography** — CLSAG, Bulletproofs, Pedersen commitments,
   Schnorr/stealth/subaddresses, decoy selection, batch verification,
   key images, hash domains.
2. **consensus** — PoW, PoUW, LWMA/cost-aware LWMA, block/transaction
   validation, fees, coinbase maturity, finality, fork choice.
3. **p2p** — handshake, framing, Dandelion++, Tor transport, peer scoring,
   bans, per-connection rate limiting.
4. **spv** — header validation, range-proof/fee-proof/Pedersen balance,
   verified-proof cache, pipelining.
5. **transactions_policy** — RBF, watch-only RPC surface, feature-gated cover
   traffic, batch-verification integration.
6. **storage** — schema v4, v2/v3→v4 migrations, mempool/peer-score
   persistence, crash/corruption behavior.
7. **rpc** — HTTP/TLS transport, bearer/mTLS auth, admin method classification,
   rate limiting, batch/deadline limits, privacy-safe formatting.
8. **testnet_services** — v0.7.0-only surface: compiled bootstrap constants,
   seed override, faucet rate-limit persistence and node-RPC trust boundary,
   explorer allowlists, seed health checks.

Out of scope for v0.7.0: new assets/tokens/smart contracts/VM/NFTs/governance,
mainnet operation/real-value custody, proof aggregation and algebraic batching,
production hardware-wallet firmware, auto-update, and hosting/DNS/TLS
provisioning for any future public testnet.

## 4. Release identity and what changed in v0.7.0

v0.7.0 is an audit-and-stabilization release; it adds **no** new chain
features. Frozen identity: `PROTOCOL_VERSION = "0.7.0"`, `TX_VERSION = 3`,
`BLOCK_VERSION = 3`, `P2P_PROTOCOL_VERSION = 3`, RPC v4 (`[4, 3]`), schema
`"4"`, wallet v3. See [PROTOCOL_FREEZE.md](PROTOCOL_FREEZE.md).

Main changes (full list in [../CHANGELOG.md](../CHANGELOG.md)):

* **Internal audit/stabilization findings fixed**: atomic RBF capacity
  failure, bounded RBF history (`MAX_RBF_HISTORY = 1024`), snapshot version
  enforcement, JSON-safe RBF snapshot encoding, RPC batch/concurrency/deadline/
  admin gating, P2P frame preallocation/buffer release and `listen_addr`
  validation, gossip hostname resolution removal, SPV proof-cache ordering and
  future-timestamp/duplicate-ring-member checks.
* **Public testnet software**: `--network testnet` preset, built-in seed/DNS
  defaults plus `KOSTACON_TESTNET_SEEDS`, `kostacon-faucet`,
  `kostacon-explorer`, `kostacon-testnet-health`, three-seed Docker compose
  rehearsal, packaging/installer inclusion.
* **Audit/verification tooling**: `kostacon-audit` crate and gate,
  `docs/AUDIT_REPORT.md`, `docs/FORMAL_VERIFICATION.md`,
  `docs/BUG_BOUNTY.md`, `docs/PROTOCOL_FREEZE.md`, v0.7 regression suites,
  CI `v7_depth` job and nightly Kani job.
* **Docs/gates**: v0.7 thresholds in `scripts/check_coverage.py` (global
  92/88/96, crypto 96/92) and `scripts/check_mutants.py` (85), required docs
  in `scripts/check_docs.py`, updated README/QUICKSTART/FAQ/USER_GUIDE/
  SECURITY/SPEC/THREAT_MODEL/INVARIANTS/TRACEABILITY/TEST_PLAN/BENCHMARKS/
  PRIVACY_ANALYSIS and testnet runbook.

No audit finding forced a schema v4 or RPC API v4 migration. The AUD-004
mempool fix changes only the JSON snapshot encoding of the RBF replacement map
to lowercase hex keys/values; in-memory types and SQLite schema v4 are
unchanged.

## 5. Changed crypto/protocol/security files (review focus)

| Area | Files (entry points) | Reviewer questions |
|---|---|---|
| Mempool/RBF/snapshot | `crates/kostacon-core/src/mempool.rs`, `crates/kostacon-core/tests/v7_mempool_hardening.rs`, `crates/kostacon-storage/src/lib.rs`, `crates/kostacon-storage/tests/sqlite.rs` | Is replacement capacity planning atomic? Is RBF history bounded deterministically on all paths? Are unknown snapshot versions rejected without mutating live state? Is hex serde representation stable/validated? |
| P2P frame/handshake | `crates/kostacon-net/src/protocol.rs`, `crates/kostacon-net/src/transport.rs`, `crates/kostacon-net/tests/frame_bound_probe.rs` | No preallocation from untrusted length? Large buffer released after decode? `listen_addr` bounded/validated without DNS resolution? Gossip accepts only IP/onion? |
| RPC hardening | `crates/kostacon-rpc/src/lib.rs`, `crates/kostacon-node/src/rpc_backend.rs`, `rpc_format.rs` | Batch cap 64 and per-item rate charge? Connection cap 64? Absolute request/TLS deadline? Admin mTLS classification includes wallet-read methods? |
| SPV | `crates/kostacon-spv/src/lib.rs`, `crates/kostacon-spv/tests/integration.rs` | Cache consulted only after full Merkle verification? Future timestamp bounded? Duplicate ring outpoints rejected without UTXO set? |
| Testnet services | `crates/kostacon-testnet/src/*`, `crates/kostacon-testnet/src/bin/*`, `crates/kostacon-node/src/main.rs`, `docker-compose.testnet.yml`, `docker/Dockerfile.testnet` | Faucet rate-limit atomicity/fail-closed? No key custody/token leakage? Explorer allowlist and no wallet reads? `--network testnet` defaults/override safe? Rehearsal ports credentials/loopback safe? |
| Audit metadata | `crates/kostacon-audit/src/lib.rs`, `scripts/check_docs.py`, `scripts/check_coverage.py`, `scripts/check_mutants.py`, workflows | Scope/version pins? Finding gate fail-closed? Formal status honest? Docs/CI thresholds consistent? |
| Packaging/install | `scripts/package_release.py`, `install.sh`, `install.ps1`, `docker/Dockerfile.*`, `.github/workflows/release.yml` | New binaries included? Checksums mandatory? Docs included? Docker smoke tests? |

Crypto primitive files (`ring.rs`, `range.rs`, `commitment.rs`, `stealth.rs`,
`keys.rs`, `hash.rs`, `batch.rs`) are semantically unchanged from v0.6.0
except the pure `batch_workers_for` helper used by the FV-08 Kani harness.
Wallet key handling, decoy policy, watch-only and cover traffic are unchanged
from v0.6.0; their v0.6 evidence remains relevant and is summarized in
[PRIVACY_ANALYSIS.md](PRIVACY_ANALYSIS.md).

## 6. Internal findings and remediation

All findings are internal-review findings, not external-auditor findings.
Full descriptions, remediation and regression tests are in
[AUDIT_REPORT.md](AUDIT_REPORT.md) §4.

| ID | Severity | Summary | Status |
|---|---|---|---|
| AUD-001 | High | RBF capacity failure could partially mutate pool | Fixed + regression test |
| AUD-002 | Medium | Unbounded persisted RBF replacement history | Fixed + regression test |
| AUD-003 | Medium | Unknown mempool snapshot version accepted on restore/load | Fixed + regression test |
| AUD-004 | High | Non-empty RBF history could not serialize to JSON | Fixed + regression test |
| AUD-005 | High | RPC batch cost/connection cap/deadline/wallet-read admin gating | Fixed + regression tests |
| AUD-006 | Medium | P2P frame preallocation/buffer pinning/`listen_addr` bounds | Fixed + regression tests |
| AUD-007 | Medium | Gossip resolved attacker-chosen hostnames | Fixed + regression test |
| AUD-008 | High | SPV proof cache could bypass re-verification | Fixed + regression tests |

No Critical finding was identified internally. No finding is open, deferred or
accepted as risk.

## 7. Formal verification

See [FORMAL_VERIFICATION.md](FORMAL_VERIFICATION.md). Summary:

* FV-01..FV-04 (Pedersen balance, key-image uniqueness, CLSAG
  completeness/soundness, batch equivalence) are **HypothesisPassed** via
  property/differential/statistical tests; they are not unbounded proofs.
* FV-05..FV-08 (range-proof shape, subsidy bound, fee-tier bound, worker-count
  bound) have committed Kani harnesses in inline `#[cfg(kani)]` modules at
  `crates/kostacon-crypto/src/lib.rs` and `crates/kostacon-core/src/lib.rs`,
  but Kani was unavailable in the packaging environment. Outcomes are
  **NotRun**, not proven.
* Prusti is not applied (unavailable offline; poor fit for curve/stateful/
  IO/SQLite obligations). Non-applicability is documented; fallback tests are
  named.
* `FormalVerificationHarness::v070()` reports 0 proven, 4 hypothesis-passed,
  4 not-run; `is_fully_machine_checked()` is false.

## 8. Verification evidence status

The following table separates **what was actually run for this package** from
**CI/nightly-defined gates whose numeric results are not claimed here**. No
unexecuted tool result is presented as a pass.

| Gate / evidence | Requirement | Definition | Status for this package |
|---|---|---|---|
| Workspace tests | all tests pass | `cargo test --locked --workspace --all-targets` | Run locally on the final tree (see CHANGELOG verification notes); CI also runs it |
| v0.7 regression suites | mempool/RBF, frame bounds, audit, testnet | `cargo test -p kostacon-core --test v7_mempool_hardening`, `-p kostacon-net --test frame_bound_probe`, `-p kostacon-audit`, `-p kostacon-testnet`, node bin tests | Run locally / CI `v7_depth` |
| Property tests | ≥20 per crypto/consensus/decoy/parser family (v0.7 target; suites organized as listed) | `properties`, `hardening_properties`, `differential`, `consensus_properties`, `parser_properties` (core/net), `decoy_properties` | Suites exist and run under CI `property`; local counts/summary in TRACEABILITY/TEST_PLAN. Tests are sampled. |
| Differential tests | 100% agreement on generated valid cases and rejection of tampered cases | `crates/kostacon-crypto/tests/differential.rs` | Suite exists; CI property job; sampled evidence |
| Privacy statistics | ≥100k samples; χ²/KS; subaddress; cover traffic | `decoy.rs` 100k tests, `v6_privacy_stats.rs` (4,096 subaddresses), `v6_features.rs` cover-traffic tests | Deterministic suite exists; v0.6 numbers recorded in PRIVACY_ANALYSIS; cover-traffic feature-gated in CI |
| Fuzzing | 0 crashes, ≥4h, ≥1000 inputs | `fuzz/` targets (tx_json, block_json, frame, rpc, storage, spv, onion, batch), `scripts/generate_fuzz_corpus.py`, nightly workflow | CI/nightly-defined; not run locally (cargo-fuzz unavailable/offline). No 4h result is claimed here. |
| Coverage | global line/branch/function ≥92/88/96; crypto ≥96/92 | `cargo llvm-cov --workspace --lcov --output-path target/lcov.info`; `scripts/check_coverage.py` | Thresholds enforced in script/CI; local cargo-llvm-cov unavailable, numeric result not claimed |
| Mutation | ≥85% crypto and core | `cargo mutants`; `scripts/check_mutants.py` | Nightly workflow and threshold script; local cargo-mutants unavailable, numeric result not claimed |
| Kani | bounded helpers proven or documented fallback | `cargo kani -p kostacon-crypto`, `-p kostacon-core` | Not run locally; nightly `formal` job configured; outcomes `NotRun` |
| Docs/links | all required docs/installers/compose/workflows exist, local links valid | `python scripts/check_docs.py` | Run locally; must pass before release |
| Lockfile/versions | all workspace packages at 0.7.0, pinned deps | `python scripts/check_lockfile.py` | Run locally; must pass before release |
| Packaging/install | archive includes new binaries/docs; checksum enforced | `scripts/package_release.py`, `install.sh`, `install.ps1`; CI `install-test` | CI-defined/release workflow; scripts updated for v0.7.0 |

## 9. Reproducing the build and checks

Requirements: Rust stable (edition 2021; tested with rustc/cargo 1.99.1), pinned
`Cargo.lock`, Python 3. Commands work offline once the cargo cache is present.

```sh
# Full tests (Windows note: if the local temp dir is restricted, point TMP/TEMP
# at a writable directory such as target/tmp)
cargo test --offline --locked --workspace --all-targets

# v0.7 focused checks
cargo test --offline --locked -p kostacon-core --test v7_mempool_hardening
cargo test --offline --locked -p kostacon-net --test frame_bound_probe --lib
cargo test --offline --locked -p kostacon-audit
cargo test --offline --locked -p kostacon-testnet

# Docs, lockfile, scripts
python scripts/check_docs.py
python scripts/check_lockfile.py
python scripts/generate_fuzz_corpus.py --count 1000 --targets tx_json,frame,rpc,storage,spv,onion,batch
```

CI/nightly-only gates (require tools not bundled in the offline packaging
environment): `cargo llvm-cov` + `scripts/check_coverage.py`, `cargo mutants` +
`scripts/check_mutants.py`, `cargo fuzz run ... -max_total_time=14400`,
`cargo kani -p kostacon-crypto` / `-p kostacon-core`. See
[TEST_PLAN.md](TEST_PLAN.md) for procedures and exact workflows.

## 10. Testnet services audit notes

* **Bootstrap validation**: `validate_seed` checks `host:port`/`[v6]:port`
  shape without DNS resolution; `TestnetConfig::validate` rejects non-testnet
  networks/empty seed sets/zero ports; runtime validates the built-in preset
  and protocol identity before starting. `KOSTACON_TESTNET_SEEDS` is parsed
  and deduplicated preserving order. Hostnames are operator seed inputs, not
  gossip inputs.
* **Faucet**: `Faucet::grant_at` validates address via the backend, enforces
  per-address cooldown and optional sliding hourly cap, persists state before
  send, rolls back on send failure, keeps grant with warning on mining failure;
  corrupt state fails closed. State file schema is `FAUCET_STATE_SCHEMA = 1`
  (not chain storage). `NodeRpcFaucet` validations require 64-hex txid/block
  hashes and boolean `isvalid`. HTTP POST endpoint accepts JSON/form address;
  GET grant is rejected; errors are sanitized; no address/body logging.
* **Explorer**: chain-public allowlist, strict 64-hex txid/block selectors,
  read-only GET, HTML escaping, no wallet-read RPCs, no address balances.
* **Health**: parses `NAME=URL`, HTTP GET `/health`, extracts node fields,
  treats halted/unhealthy as failure; timeout bounds checked; JSON/text output.
* **Docker rehearsal**: all host ports bound to `127.0.0.1`, node RPC not
  published publicly, throwaway credentials documented as local-only,
  `--bootstrap-blocks` documented as startup-only rehearsal behavior.
* **Public deployment**: DNS/seed/faucet/explorer hostnames are reserved
  defaults and not verified live in this package; operators must deploy and
  health-check them and update status before claiming availability.

## 11. Claims and non-claims

### Claimed for this release (with limits)

* v0.7.0 is an unaudited, testnet-only stabilization release; README,
  SECURITY, AUDIT_PACKAGE and AUDIT_REPORT state this truthfully.
* Protocol identity is `0.7.0`; frozen wire/RPC/schema formats are unchanged
  from v0.6.0 except the JSON-safe RBF snapshot encoding fix (no schema/RPC
  migration).
* The eight internal findings AUD-001..008 are fixed and covered by named
  regression tests; the audit gate reports `UnauditedTestnet` with only the
  expected audit-not-completed/unpublished-report violations.
* `kostacon-testnet` implements the bootstrap defaults, faucet, explorer and
  health probe; the Docker rehearsal provides a reproducible three-seed test
  network; `--network testnet` works without manual `--seed`.
* Formal-verification status is honestly recorded: 0 proven, 4 test-backed
  hypotheses, 4 Kani obligations not run; Prusti non-applicability documented.
* Existing v0.6 privacy statistics (100k decoy χ²/KS, 4,096 subaddresses,
  cover-traffic shape/distribution) and v0.6 benchmarks remain the latest
  recorded measurements; they are testnet/engineering evidence, not audits.
* Test/docs/gate thresholds are updated for v0.7.0 (coverage 92/88/96 global,
  96/92 crypto; mutation 85%; docs required list; CI v7_depth).

### Not claimed

* **No external audit**, auditor sign-off, certification, C4-style review,
  bug-bounty payout guarantee or independent reproduction.
* **No machine-checked proof** of CLSAG, Bulletproofs, consensus or stateful
  invariants; Kani harnesses were not executed in packaging.
* **No mainnet readiness**, real-value safety, exchange integration, tokens,
  smart contracts, VM, NFTs or governance.
* **No live public testnet hosting guarantee**: reserved hostnames are not
  verified reachable; faucet/explorer public URLs are not operated by this
  package.
* **No proof aggregation/algebraic batching, GPU acceleration or hardware
  wallet implementation** (hardware interface is design-only).
* **No local fuzz/coverage/mutation numeric pass claimed** unless a tool run is
  recorded in CHANGELOG; those gates are CI/nightly-defined and may be pending
  in the packaging environment.
* **No claim that statistical privacy tests prove anonymity** or that decoy
  policy defeats a global chain analyst.

## 12. Pre-mainnet future audit scope and logistics

Before any future mainnet consideration (not v0.7.0), commission an
independent auditor. Suggested review order:

1. Read [PROTOCOL_FREEZE.md](PROTOCOL_FREEZE.md), [AUDIT_REPORT.md](AUDIT_REPORT.md)
   and [FORMAL_VERIFICATION.md](FORMAL_VERIFICATION.md) first.
2. Cryptography/key handling (`crates/kostacon-crypto`, wallet
   `decoy.rs`/`lib.rs`, `watch_only.rs`).
3. Consensus/validation/PoUW/mempool (`crates/kostacon-core`), storage
   (`crates/kostacon-storage`), SPV (`crates/kostacon-spv`).
4. P2P/Dandelion++/Tor (`crates/kostacon-net`) and RPC HTTP/TLS auth
   (`crates/kostacon-rpc`, `crates/kostacon-node/src/rpc_*`).
5. v0.7 testnet services (`crates/kostacon-testnet`) and deployment scripts.
6. Reproduce tests, property/differential/statistical suites, fuzz/corpus,
   coverage/mutation/Kani gates, and review the honest limitations in
   [THREAT_MODEL.md](THREAT_MODEL.md), [INVARIANTS.md](INVARIANTS.md) and
   [PRIVACY_ANALYSIS.md](PRIVACY_ANALYSIS.md).

Expected auditor deliverables: written severity-labelled report tied to source
locations; PoCs/reproduction; reviewed commit/file list and uncovered areas;
re-test statement for remediated Critical/High findings; public-disclosure
recommendation and redacted report suitable for `docs/AUDIT_REPORT.md`. Access
to source at the exact tagged commit and build instructions in §9 should be
provided. The engagement should explicitly state whether it covers only
v0.7.0 or also the testnet infrastructure and docs.

## 13. Release exit criteria for an "audited" claim

All must hold before `AuditStatus` becomes `Completed` / posture `Audited`:

- [ ] External auditor engaged; report delivered, public URL recorded,
      auditor named in `AuditReport`.
- [ ] Scope covers all in-scope areas in §3 at the exact release commit.
- [ ] No open/deferred Critical/High finding; fixed Critical/High findings
      have regression tests; Medium/Low deferred/accepted items have written
      disposition notes; `kostacon-audit` gate returns no violations.
- [ ] Auditor re-test statement for every remediated Critical/High finding.
- [ ] Formal-verification register updated with actual tool runs (or
      documented non-applicability); no unexecuted proof claimed.
- [ ] Fuzz/coverage/mutation results for the release recorded from actual
      runs; docs/changelog synchronized.
- [ ] `PROTOCOL_FREEZE.md` and CHANGELOG record any hard-fork/migration.
- [ ] Truthful testnet/mainnet posture statement updated; an audit alone does
      not make testnet coins real-value or authorize mainnet operation.

Until every item is satisfied, v0.7.0 remains **unaudited testnet software**.

## 14. Related documents

* [AUDIT_REPORT.md](AUDIT_REPORT.md),
  [FORMAL_VERIFICATION.md](FORMAL_VERIFICATION.md)
* [PROTOCOL_FREEZE.md](PROTOCOL_FREEZE.md),
  [SPEC.md](SPEC.md), [INVARIANTS.md](INVARIANTS.md),
  [TRACEABILITY.md](TRACEABILITY.md), [TEST_PLAN.md](TEST_PLAN.md)
* [TESTNET.md](TESTNET.md), [BUG_BOUNTY.md](BUG_BOUNTY.md),
  [HARDWARE_WALLET.md](HARDWARE_WALLET.md),
  [HARDWARE_WALLET.md](HARDWARE_WALLET.md)
* [BENCHMARKS.md](BENCHMARKS.md), [PRIVACY_ANALYSIS.md](PRIVACY_ANALYSIS.md),
  [THREAT_MODEL.md](THREAT_MODEL.md)
* [../README.md](../README.md), [../SECURITY.md](../SECURITY.md),
  [../CHANGELOG.md](../CHANGELOG.md), [../BUG_BOUNTY.md](../BUG_BOUNTY.md),
  [../PROTOCOL_FREEZE.md](../PROTOCOL_FREEZE.md)
