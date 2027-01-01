# KoStacon v0.7.0 — Audit Report and Finding Register

> **Status: UNAUDITED TESTNET RELEASE.** No external cryptographic, consensus,
> wallet or infrastructure audit was commissioned for v0.7.0. This document is
> an honest internal review record and release-gate artifact, **not** an
> auditor's report. `kostacon-audit` records `AuditStatus::NotCommissioned`,
> `auditor = None`, `report_url = None` and a release posture of
> `UnauditedTestnet` (`crates/kostacon-audit/src/lib.rs`).

| Field | Value |
|---|---|
| Release | `0.7.0` — Audit & Stabilization Release |
| Protocol identity | `PROTOCOL_VERSION = "0.7.0"` (human-readable only) |
| Wire formats frozen at | `TX_VERSION = 3`, `BLOCK_VERSION = 3`, P2P protocol `3` |
| RPC API | v4, accepting v3 (`SUPPORTED_API_VERSIONS = [4, 3]`) |
| Storage schema | `"4"` |
| External audit status | **Not commissioned / not completed** |
| External auditor | None |
| Public external report | None |
| Internal review scope | Findings AUD-001 through AUD-008, all `Fixed` |
| Release posture | **Unaudited testnet only; not for real funds** |
| Machine-readable gate | `cargo test -p kostacon-audit` |

## 1. Purpose and scope

This report closes the v0.7.0 internal audit-readiness loop. It records:

1. the frozen release identity and audit scope;
2. the eight internal-review findings and their remediations;
3. the regression tests that keep each fix from regressing;
4. the formal-verification status (see [FORMAL_VERIFICATION.md](FORMAL_VERIFICATION.md));
5. the factual statement that no external audit occurred; and
6. what must happen before any future release may be called audited.

The structured scope is defined by `AuditScope::v070()` in
`crates/kostacon-audit/src/lib.rs`. It covers cryptography, consensus, P2P,
SPV, transaction policy/mempool, storage, RPC and the new v0.7.0 testnet
services. Out of scope for v0.7.0: new assets/tokens/contracts/VM/NFTs/
governance, mainnet custody, proof aggregation and algebraic batching,
production hardware-wallet firmware, auto-update, and hosting/DNS/TLS
provisioning for a public deployment.

## 2. Release identity and frozen surface

v0.7.0 is an audit-and-stabilization release. It deliberately does **not**
raise transaction, block or P2P encodings and does not add chain features:

* `PROTOCOL_VERSION = "0.7.0"` is a human-readable identity used in
  diagnostics/RPC/agent strings, not a wire-format change.
* `TX_VERSION = 3`, `BLOCK_VERSION = 3`, `P2P_PROTOCOL_VERSION = 3`.
* RPC API v4 remains the current API and v3 requests remain accepted.
* Storage schema remains `"4"`; wallet file format remains v3.
* The frozen interface rules and change process are specified in
  [PROTOCOL_FREEZE.md](PROTOCOL_FREEZE.md).

No audit finding forced a schema or RPC API migration. The mempool snapshot
fix in AUD-004 changes only the JSON encoding of the RBF replacement map
(hex string keys/values) so non-empty history can be persisted; the SQLite
schema v4 table and in-memory types are unchanged.

## 3. External audit status

**No external audit has been performed or commissioned.** There is no
auditor name, engagement letter, external report URL, re-test statement or
external sign-off to cite. The earlier v0.3–v0.6 audit packages were
preparation documents; they were never evidence that an audit occurred.

The `kostacon-audit` release gate makes an audited claim fail closed:

* `AuditReport::unaudited_v070()` returns `ReleasePosture::UnauditedTestnet`;
* `assess()` reports `AuditNotCompleted { status: NotCommissioned }` and
  `ReportNotPublished`;
* `is_audited_release()` is `false`;
* all four Kani obligations are `NotRun` and `proven_count()` is `0`.

The gate also blocks an audited claim if any Critical/High finding is open or
deferred, if a fixed Critical/High finding lacks a regression test, if a
Medium finding is open, or if a deferred/accepted Medium/Low finding lacks a
disposition note.

## 4. Internal review findings

These findings came from internal review during v0.7.0 stabilization. They
are **not** external-auditor findings. Every entry is `Fixed` and test-backed.

| ID | Severity | Component | Finding | Remediation | Regression evidence |
|---|---|---|---|---|---|
| AUD-001 | High | `core/mempool` | RBF capacity failure could leave a partial mutation (original entry or replacement mapping changed before a later capacity error). | Plan all capacity evictions before mutating the pool; commit replacement atomically and keep the original entry/mapping on failure. | `rbf_byte_capacity_eviction_failure_keeps_original_and_mapping` (`crates/kostacon-core/tests/v7_mempool_hardening.rs`) |
| AUD-002 | Medium | `core/mempool` | Persisted RBF replacement history was unbounded and not trimmed on snapshot/restore/load paths. | Add `MAX_RBF_HISTORY = 1024` with deterministic lexicographic pruning on insertion, snapshot, restore, SQLite load and file load. | `rbf_history_is_bounded_on_snapshot_restore_and_load`, `mempool_snapshot_load_rejects_wrong_version_and_bounds_rbf_history` |
| AUD-003 | Medium | `core/mempool` | Unknown mempool snapshot versions could be imported by restore/from-snapshot/load paths. | Reject unknown versions in `from_snapshot`/`restore_snapshot_at` without touching the live pool; return an explicit error from file and SQLite loaders. | `snapshot_version_is_enforced_on_load_restore_and_from_snapshot`, `mempool_snapshot_load_rejects_wrong_version_and_bounds_rbf_history` |
| AUD-004 | High | `core/mempool` | Non-empty `replaced_by` maps (32-byte keys) could not be serialized to JSON, so a pool with RBF history failed to persist. | Add a dedicated serde adapter encoding map keys/values as lowercase hex strings, preserving the in-memory type and schema v4. | `rbf_history_is_bounded_on_snapshot_restore_and_load`, `snapshot_version_is_enforced_on_load_restore_and_from_snapshot`, `mempool_snapshot_load_rejects_wrong_version_and_bounds_rbf_history` |
| AUD-005 | High | `rpc` | JSON-RPC batch cost was charged as one request, concurrent connections were unbounded, request/TLS reads had no absolute deadline, and wallet-reading methods were not classified as admin methods for mTLS gating. | Cap batches at `MAX_BATCH_ITEMS = 64` and charge each item against the per-IP bucket; cap concurrent connections at 64; enforce absolute request/TLS-handshake deadlines; include wallet-read methods in `ADMIN_METHODS`. | `batch_items_are_capped_and_charged_against_the_rate_limit`, `mtls_is_required_for_admin_methods_only`, `jsonrpc_single_batch_and_errors` (`crates/kostacon-rpc/src/lib.rs`) |
| AUD-006 | Medium | `net/protocol` | Attacker-controlled frame lengths could trigger large preallocation; decoded large frames pinned capacity per connection; `Version.listen_addr` was unbounded. | Reserve from received bytes only, release/compact large buffers after decoding, bound `listen_addr` to 128 bytes, and validate IP/onion/DNS syntax without resolving it. | `version_listen_addr_length_and_format_are_enforced`, `frame_reader_never_preallocates_from_an_untrusted_length`, `frame_reader_releases_a_large_buffer_after_decoding`, `worst_case_block_fits_in_frame_limit` (`crates/kostacon-net/tests/frame_bound_probe.rs` and unit tests) |
| AUD-007 | Medium | `net/transport` | Gossip/`ListenAddr` validation accepted DNS names via local resolution, enabling attacker-chosen DNS lookups and hostname aliases for per-IP limit bypass. | Accept only IP literals and valid v3 `.onion` addresses in peer gossip; hostnames remain allowed only for operator-configured seeds and syntactically valid listen announcements. | `host_port_and_onion_validation` (`crates/kostacon-net/src/transport.rs`) |
| AUD-008 | High | `spv` | The verified-proof cache could return success before re-verifying Merkle branch, leaf index and tx count for a cached tuple. | Consult the verified-proof cache only after txid binding, header lookup and full Merkle verification; add future-timestamp bound and duplicate-ring-member rejection to SPV validation. | `spv_syncs_headers_fetches_proof_and_recognizes_confidential_output`, `spv_header_rejects_timestamp_beyond_future_drift_bound`, `spv_validation_rejects_duplicate_ring_outpoints_without_a_utxo_set` (`crates/kostacon-spv/tests/integration.rs`) |

No Critical finding was identified in the internal review. No finding is
currently open, deferred or accepted as risk. The internal finding list is
also encoded in `crates/kostacon-audit/src/lib.rs` (`AuditReport::unaudited_v070`).

## 5. Gate evaluation

Evaluated by `AuditReport::unaudited_v070().assess()`:

```text
posture:    UnauditedTestnet
violations: [AuditNotCompleted { status: NotCommissioned }, ReportNotPublished]
proven:     0 / 8 formal obligations
findings:   8 total, 8 fixed, 0 open
```

This is the expected and truthful result for v0.7.0. The release may be
published only with the testnet-only/unaudited warning in README and
SECURITY/documents; it must not be described as audited, certified, proven or
mainnet-ready.

## 6. Formal verification status

The formal-verification register is maintained in
[FORMAL_VERIFICATION.md](FORMAL_VERIFICATION.md) and represented by
`FormalVerificationHarness::v070()`:

* FV-01..FV-04: property/differential/statistical hypotheses passed in the
  test suites (not machine-checked proofs over curve arithmetic or unbounded
  state).
* FV-05..FV-08: Kani harnesses committed for bounded pure helpers, but **not
  run** in the packaging environment (`kani` not installed). Outcomes remain
  `NotRun`; they are not claimed as proven.
* Prusti is not used: the toolchain/dependencies are not available offline and
  the invariants are dominated by stateful storage/mempool behaviour and
  curve arithmetic that are better covered by state-transition and
  property/differential tests.

## 7. What an external audit must cover next

Before any future release claims an external audit, an independent auditor
should review at minimum:

1. CLSAG, Bulletproofs, Pedersen commitments, stealth/subaddress derivation,
   canonical parsing, key-image derivation and constant-time handling.
2. Consensus/PoUW math, transaction/block validation, fee/coinbase rules,
   finality and LWMA edge cases.
3. Mempool persistence/RBF, snapshot version handling and crash recovery.
4. P2P framing, gossip validation, peer scoring, bans, Dandelion++ and Tor.
5. RPC HTTP/TLS transport, authentication/mTLS admin gating, rate limits,
   batch accounting, request deadlines and privacy-safe responses.
6. SPV proof validation, cache semantics and header sync.
7. SQLite schema v4 migration/corruption handling and WAL/backup behaviour.
8. v0.7.0 testnet services: faucet rate-limit persistence and node-RPC trust
   boundary, explorer allowlists, seed health and bootstrap configuration.
9. Privacy claims: decoy statistics, subaddress linkability, cover traffic,
   watch-only semantics and residual temporal/network risks.

The auditor must deliver a written report labelled by severity, reproducible
findings, reviewed commit/file list, re-test statements for fixed findings and
a public-disclosure recommendation. `docs/AUDIT_REPORT.md` may be updated
with that external report only when `kostacon-audit` records
`AuditStatus::Completed` and a published report URL; until then the status
table above must remain "Not commissioned".

## 8. Limitations and non-claims

* No external audit, independent cryptographic proof, mainnet readiness or
  real-value safety is claimed.
* Kani and Prusti proofs were not executed; property/differential/statistical
  tests are sampled evidence, not unbounded proofs.
* Fuzz, coverage and mutation campaigns are defined in CI/nightly workflows,
  but their numeric results are CI/long-running artifacts and are not claimed
  as locally executed in this packaging environment. See
  [TEST_PLAN.md](TEST_PLAN.md) and [TRACEABILITY.md](TRACEABILITY.md).
* v0.7.0 is **testnet-only** regardless of a future audit outcome. A completed
  audit would not turn testnet coins into real-value assets.

## 9. Related documents

* [AUDIT_PACKAGE.md](AUDIT_PACKAGE.md) — full audit package and reproduction guide.
* [FORMAL_VERIFICATION.md](FORMAL_VERIFICATION.md) — obligation register and harnesses.
* [TEST_PLAN.md](TEST_PLAN.md) — test strategy, gates and evidence matrix.
* [TRACEABILITY.md](TRACEABILITY.md) — requirements-to-tests traceability.
* [PROTOCOL_FREEZE.md](PROTOCOL_FREEZE.md) — frozen protocol/schema/RPC surface.
* [BUG_BOUNTY.md](BUG_BOUNTY.md) — how to report new findings.
* [../SECURITY.md](../SECURITY.md) — user-facing security posture and checklist.
