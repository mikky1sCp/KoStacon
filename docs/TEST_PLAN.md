# KoStacon v0.7.0 — Test Plan

> **Audit & Stabilization Release — testnet only, NOT externally audited.**
> This document defines the v0.7.0 acceptance matrix and the commands that
> produce its evidence. CI workflows and their attached artifacts are the
> authoritative run records; the local v0.7.0 working-tree run recorded in §7
> is separate from CI-only gates (coverage, mutation, fuzz campaign, Kani).
> No external audit was commissioned or completed. Recorded engineering
> measurements are in [BENCHMARKS.md](BENCHMARKS.md) and
> [PRIVACY_ANALYSIS.md](PRIVACY_ANALYSIS.md); they are single-host v0.6.0
> measurements and statistical evidence carried forward unchanged for v0.7.0,
> not audit findings or proofs.

The v0.4.0 plan remains the baseline for coverage, mutation, fuzz and property
gates and is preserved as the historical Appendix A at the end of this file.
v0.5.0 and v0.5.1 added wallet frontends, the devnet and packaging without
changing the protocol or replacing this plan. v0.6.0 added the Protocol Depth
features mapped below; **v0.7.0 is the Audit & Stabilization Release**: it
fixes internal-review findings AUD-001..AUD-008, hardens RPC/mempool/net/SPV,
freezes the protocol surface, adds audit/formal registers and off-chain testnet
operator software, and raises the evidence gates. It changes no transaction,
block, P2P wire or storage-schema format.

## 1. Purpose, scope and release identity

v0.7.0 keeps the v0.6.0 protocol, policy, RPC and storage surfaces frozen:

| Item | v0.7.0 value |
|---|---|
| Software version | `0.7.0` |
| Protocol version | `PROTOCOL_VERSION = "0.7.0"` |
| Transaction / block format | 3 (unchanged) |
| P2P protocol | 3 (unchanged) |
| RPC API | 4; requests carrying API version 3 or 4 are accepted |
| Storage schema | `"4"`; schema 3 migrates in place via explicit `migrate_v3_to_v4`; schema 2 keeps the archival migration path; schema 1 is rejected |
| Wallet file | v3 (unchanged) |
| Ring policy | consensus 8..=32; wallet default 16; offered 8/16/32 |

In scope for this plan (v0.7.0 delta):

* audit readiness and internal-review findings AUD-001..AUD-008 with
  regression tests: atomic RBF capacity eviction, bounded RBF history
  (`MAX_RBF_HISTORY = 1024`), snapshot version rejection, JSON-safe
  `replaced_by`, RPC batch/concurrency/deadline/admin limits, P2P frame/listen
  address/gossip validation, SPV cache ordering/future timestamp/duplicate
  rings;
* audit, formal-verification, freeze and bug-bounty artifacts
  (`kostacon-audit`; `docs/AUDIT_REPORT.md`, `FORMAL_VERIFICATION.md`,
  `BUG_BOUNTY.md`, `PROTOCOL_FREEZE.md`, `TESTNET.md`, `AUDIT_PACKAGE.md`) with
  honesty gates (`AuditStatus::NotCommissioned`, 0 proven, 4 Kani `NotRun`);
* off-chain testnet operator software: `--network testnet` preset with
  reserved seed/DNS defaults and `KOSTACON_TESTNET_SEEDS`, `kostacon-faucet`,
  `kostacon-explorer`, `kostacon-testnet-health`, Docker rehearsal;
* stronger evidence gates: ≥20 property tests per module family, 4-hour fuzz
  with ≥1,000 generated inputs, 100% differential, coverage 92/88/96
  (crypto 96/92), mutation ≥85%; new property suites `v7_net_properties` and
  `v7_wallet_properties`.

Carried forward unchanged from v0.6.0 and still in scope:

* calibrated, wallet-side age-first decoy selection, the temporal window and
  its 100,000-sample statistical tests;
* ring sizes 8..=32 and parallel batch verification of CLSAG and Bulletproof
  range proofs;
* one-time subaddresses and their linkability/uniformity statistics;
* persistent mempool snapshots, replace-by-fee (RBF) rules and recovery from
  expired, mined, conflicting, invalid or corrupt entries;
* watch-only wallets and their RPC surface;
* opt-in cover traffic and its statistical indistinguishability checks;
* peer scoring, token-bucket rate limiting, bans and their persistence;
* partition healing within finality depth, and persistence of node state;
* SPV range-proof/commitment validation and pipelined 64-header sync;
* storage schema migration (v1, v2 and v3 paths) and extended integrity checks;
* PoUW matmul kernel optimization shown bit-identical to schoolbook by
  differential tests, and the supporting wallet scanning changes.

Out of scope: external audit (not commissioned), mainnet readiness,
machine-checked verification (Kani/Prusti not run; 0 proven), proof aggregation
and algebraic multi-scalar batching (batch verification is a parallel fan-out
of the unchanged individual verifiers), GPU acceleration, a new consensus
dimension (32×32 remains), and hardware-wallet implementation (design-only in
[HARDWARE_WALLET.md](HARDWARE_WALLET.md)). See
[PRIVACY_ANALYSIS.md](PRIVACY_ANALYSIS.md) §10 and
[BENCHMARKS.md](BENCHMARKS.md) §1 for the batch/aggregation non-claims.

## 2. Verification posture and tool availability

**No machine-checked proof is claimed for v0.7.0, and no external audit was
commissioned or completed.** Kani, Prusti, cargo-fuzz, cargo-mutants and
cargo-llvm-cov were **not installed** in the offline development environment
used to prepare this release. None was run locally, and no local Kani,
fuzz-campaign, mutation or coverage result is claimed. Formal verification in
`kostacon-audit` records 4 test-backed `HypothesisPassed` obligations and 4
Kani `NotRun` obligations (`proven_count() == 0`); Prusti non-applicability is
documented in [FORMAL_VERIFICATION.md](FORMAL_VERIFICATION.md). The assurance
argument rests on manual proof sketches in [INVARIANTS.md](INVARIANTS.md) plus
property, differential and statistical tests. CI installs cargo-fuzz,
cargo-mutants, cargo-llvm-cov and Kani and runs the corresponding jobs; the CI
artifacts, not this document, are their evidence.

Coverage gates are defined in CI for the protocol, cryptography, node, storage,
SPV and low-level wallet crates; the v0.5.x UX and devnet crates are measured
separately and informationally. No local v0.7.0 coverage number is claimed.

The benchmark and privacy results recorded on 2026-12-31 are v0.6.0
measurements (see [BENCHMARKS.md](BENCHMARKS.md) and
[PRIVACY_ANALYSIS.md](PRIVACY_ANALYSIS.md)), carried forward unchanged for
v0.7.0 because no algorithm changed; they were produced on one development
host and are engineering measurements, not independent performance
certification, anonymity proofs or audit evidence.

## 3. Quality gates

The table below defines the gates; it does not record that any CI-only gate has
been met. A release candidate must satisfy every applicable row.

| Area | Gate for v0.7.0 | Evidence source |
|---|---|---|
| Default and feature tests | Workspace default tests and the CI matrix (pouw-only core/node, pouw-on-pow, tor, RPC TLS, node TLS, cover traffic, UX/devnet, all-features compile) must pass | CI `tests` job; local run in §7 |
| v0.7 audit/stabilization suites | `kostacon-audit`, `kostacon-testnet`, `v7_mempool_hardening`, `frame_bound_probe`, `v7_net_properties`, `v7_wallet_properties` and the v0.7 RPC/SPV/storage regression tests must pass | CI `v7_depth`; local run in §7 |
| v0.6 depth suites | Every command in §5.1 (v0.6 block) must pass, including the feature-gated cover-traffic statistics | CI `v6_depth` matrix |
| Decoy and subaddress statistics | Deterministic 100,000-sample calibration/chi-square/KS tests and the 4,096-subaddress linkability/uniformity tests must pass their documented limits | `wallet --lib 100k`, `v6_privacy_stats`; interpretation in [PRIVACY_ANALYSIS.md](PRIVACY_ANALYSIS.md) §6 |
| Batch and ring semantics | Batch acceptance must equal the AND of individual verifications, reporting the lowest failing index; rings 8/16/32 must verify and oversized rings must be rejected | `v6_batch_ring`; `batch` fuzz target |
| PoUW matmul | Optimized kernel must be bit-identical to an independent schoolbook reference on the tested sizes, including the 32×32 consensus dimension; wrong dimensions must be rejected | `v6_core`; consensus property suites |
| Durable node state | Mempool snapshot roundtrip and filtering, RBF rules and v0.7 atomicity/bounds/version/history fixes, score/ban persistence across restart and partition healing within finality depth must pass | `v6_core_mempool`, `v7_mempool_hardening`, `v6_features` |
| Migration | Schema v3→v4 must migrate in place and preserve chain data; v2 must require explicit archival migration; v1 must be rejected | `storage --test sqlite` |
| SPV | Header sync, proof verification, range-proof/commitment validation, cache-after-verification ordering, future timestamp bound, duplicate-ring rejection and tamper rejection must pass | `spv --test integration`; `kostacon-spv` unit tests |
| Property and differential | Fixed-seed property and differential suites must pass; ≥20 property tests per module family (crypto 20, core 24, wallet 23, net 22) and 100% differential agreement | CI `property` job; `v7_net_properties`, `v7_wallet_properties` |
| Fuzz | Nightly: 0 crashes, 14,400 s (4 h) and ≥1,000 generated inputs per target across all 8 targets, including `batch` | CI nightly `fuzz` matrix |
| Mutation | Nightly: mutation score ≥85% for `kostacon-crypto` and `kostacon-core` | CI nightly `mutation` matrix |
| Formal verification | 4 Kani harnesses (`NotRun`), 4 test-backed hypotheses, Prusti non-applicability documented, 0 proven; honesty gate tests must pass | `kostacon-audit`; CI `formal` job; [FORMAL_VERIFICATION.md](FORMAL_VERIFICATION.md) |
| Load | Retained v0.4 release PoW/PoUW scenarios must finish within the 10-minute per-engine bound; v0.6 benchmark/load examples are v0.6.0 measurements carried forward, not pass/fail gates | CI `load` job; [BENCHMARKS.md](BENCHMARKS.md) §7 |
| Documentation | Docs required files, local-link, version-pin and lockfile checks must pass | `scripts/check_docs.py`, `scripts/check_lockfile.py`; CI `docs` job |

Thresholds (CI-defined, not measured locally): workspace line ≥92%, branch
≥88%, function ≥96%, and `kostacon-crypto` line ≥96%, branch ≥92%; mutation
score ≥85%; fuzz 4 h per target. The workspace coverage commands are in §5.5
with the CI filter that keeps the v0.5.x UX/devnet crates out of the security
coverage gate.

## 4. Requirements test matrix

Each row maps an acceptance area to the concrete checked-in tests and the
command that runs them. File links point at the test file; test names are
Rust functions. Commands are written for CI (Linux, locked dependencies); in
the offline workspace add `--offline` to each `cargo` command. Feature-gated
tests need the named feature. Repository-level traceability lives in
[TRACEABILITY.md](TRACEABILITY.md).

v0.7.0 Audit & Stabilization rows:

| Acceptance area | Concrete tests | Command | Claim boundary / notes |
|---|---|---|---|
| Audit/freeze honesty gate | [`kostacon-audit/src/lib.rs`](../crates/kostacon-audit/src/lib.rs): `unaudited_default_is_never_reported_as_audited`, `open_critical_or_high_finding_blocks_the_audited_claim`, `fixed_high_finding_needs_a_regression_test`, `formal_register_is_complete_and_honest_about_not_run_proofs`, `formal_register_rejects_duplicate_obligation_ids`, `scope_pins_frozen_versions_from_the_crates`; `AuditReport::unaudited_v070()` records AUD-001..AUD-008 as fixed internal findings and 4 Kani `NotRun` | `cargo test --locked -p kostacon-audit` | Asserts `NotCommissioned`/`UnauditedTestnet`, `is_audited_release() == false`, `proven_count() == 0`. Internal findings are not external-auditor findings. |
| v0.7 mempool/RBF/storage hardening | [`kostacon-core/tests/v7_mempool_hardening.rs`](../crates/kostacon-core/tests/v7_mempool_hardening.rs): `rbf_byte_capacity_eviction_failure_keeps_original_and_mapping`, `snapshot_version_is_enforced_on_load_restore_and_from_snapshot`, `rbf_history_is_bounded_on_snapshot_restore_and_load`; [`kostacon-storage/tests/sqlite.rs`](../crates/kostacon-storage/tests/sqlite.rs): `mempool_snapshot_load_rejects_wrong_version_and_bounds_rbf_history` | `cargo test --locked -p kostacon-core --test v7_mempool_hardening`; `cargo test --locked -p kostacon-storage --test sqlite` | AUD-001..AUD-003 fixes; schema v4 and JSON key/type unchanged (`replaced_by_hex` adapter only). |
| v0.7 P2P frame/address/gossip hardening | [`kostacon-net/tests/frame_bound_probe.rs`](../crates/kostacon-net/tests/frame_bound_probe.rs); [`kostacon-net/tests/v7_net_properties.rs`](../crates/kostacon-net/tests/v7_net_properties.rs) (12 proptests); unit tests `frame_reader_never_preallocates_from_an_untrusted_length`, `frame_reader_releases_a_large_buffer_after_decoding`, `version_listen_addr_length_and_format_are_enforced`, `host_port_and_onion_validation` | `cargo test --locked -p kostacon-net --test frame_bound_probe`; `cargo test --locked -p kostacon-net --test v7_net_properties` | AUD-006/AUD-007 fixes; no DNS resolution for gossip; `MAX_LISTEN_ADDR_BYTES = 128`; invalid length prefix rejected without buffer growth. |
| v0.7 RPC limits and admin gating | `kostacon-rpc/src/lib.rs` tests: `batch_items_are_capped_and_charged_against_the_rate_limit`, `mtls_is_required_for_admin_methods_only`, `jsonrpc_single_batch_and_errors`, `rate_limit_returns_429_with_retry_after_and_health_bypasses_it` | `cargo test --locked -p kostacon-rpc` | AUD-005 fix; batch cap 64 with per-item rate charging, 64 concurrent connections, HTTP 408 read deadlines, wallet/chain-info methods in `ADMIN_METHODS`. |
| v0.7 SPV cache/validation hardening | `kostacon-spv/src/lib.rs`: `spv_header_rejects_timestamp_beyond_future_drift_bound`; [`kostacon-spv/tests/integration.rs`](../crates/kostacon-spv/tests/integration.rs): `spv_validation_rejects_duplicate_ring_outpoints_without_a_utxo_set` | `cargo test --locked -p kostacon-spv` | AUD-008 fix; cache consulted only after txid/header/Merkle verification; SPV still does not verify CLSAG/rings/forks. |
| Testnet operator software | `kostacon-testnet/src/{config,faucet,explorer,health}.rs` unit/HTTP tests: `cooldown_and_retry_after_are_exact`, `rate_limit_survives_restart`, `failed_send_rolls_back_the_reservation`, `corrupt_state_fails_closed`, `status_is_allowlisted_and_calls_only_public_methods`, `address_balance_is_explicitly_unsupported`, `halted_node_is_unhealthy_even_if_http_200`; `kostacond` testnet preset tests | `cargo test --locked -p kostacon-testnet`; Docker rehearsal in [TESTNET.md](TESTNET.md) | Off-chain operator tools; compiled-in seed/DNS hostnames are reserved defaults, **not verified live services**. Faucet holds no keys and uses private node RPC; explorer uses only allowlisted public RPCs and no wallet/balance RPCs. |
| v0.7 wallet/network property expansion | [`kostacon-wallet/tests/v7_wallet_properties.rs`](../crates/kostacon-wallet/tests/v7_wallet_properties.rs) (11 proptests); [`kostacon-net/tests/v7_net_properties.rs`](../crates/kostacon-net/tests/v7_net_properties.rs) (12 proptests) | `cargo test --locked -p kostacon-wallet --test v7_wallet_properties`; `cargo test --locked -p kostacon-net --test v7_net_properties` | Brings each module family to ≥20 property tests: crypto 20, core 24, wallet 23, net 22 (counts are static `fn prop_`/proptest counts in the tree). |

v0.6.0 rows carried forward unchanged:

| Acceptance area | Concrete tests | Command | Claim boundary / notes |
|---|---|---|---|
| Decoy selection and statistics (100k) | [`kostacon-wallet/src/decoy.rs`](../crates/kostacon-wallet/src/decoy.rs): `wallet_driven_calibrated_decoy_chi_square_100k_samples`, `calibrated_decoy_ages_match_actual_gamma_output_distribution_100k`, `gamma_sampler_ks_test_100k_samples_against_integrated_cdf`, `calibrated_policy_respects_temporal_window_and_jitter`. [`kostacon-wallet/tests/v6_privacy_stats.rs`](../crates/kostacon-wallet/tests/v6_privacy_stats.rs): `one_time_subaddresses_have_no_shared_linkability_tag`, `one_time_subaddress_public_keys_pass_uniformity_chi_square`. | `cargo test --locked -p kostacon-wallet --lib 100k -- --nocapture` and `cargo test --locked -p kostacon-wallet --test v6_privacy_stats -- --nocapture` | Synthetic Gamma(32,1) **output** ages, not real spend ages; a privacy heuristic, not a proof. Recorded values and limits are in [PRIVACY_ANALYSIS.md](PRIVACY_ANALYSIS.md) §6.1–6.2. |
| Ring policy and batch verification | [`kostacon-crypto/tests/v6_batch_ring.rs`](../crates/kostacon-crypto/tests/v6_batch_ring.rs): `ring_size_constants_cover_default_min_max_and_offered_sizes`, `clsag_batch_matches_single_verification_for_rings_8_16_and_32`, `clsag_batch_accepts_mixed_ring_sizes_and_reports_lowest_failure`, `range_batch_matches_single_verification_for_valid_and_tampered_proofs`, `prop_batch_equals_all_singles_for_range_proofs`, `prop_batch_equals_all_singles_for_clsag`, `oversized_ring_is_rejected_by_single_and_batch_verifiers`. [`kostacon-wallet/tests/v6_wallet.rs`](../crates/kostacon-wallet/tests/v6_wallet.rs): `wallet_builds_valid_transactions_for_ring_sizes_8_16_and_32`, `wallet_degrades_ring_on_a_small_chain_but_never_below_eight`. | `cargo test --locked -p kostacon-crypto --test v6_batch_ring` and `cargo test --locked -p kostacon-wallet --test v6_wallet` | Batch is parallel fan-out of the individual checks; there is no algebraic batching and no proof aggregation. Wallet ring degradation never goes below 8. |
| Mempool persistence and RBF | [`kostacon-node/tests/v6_core_mempool.rs`](../crates/kostacon-node/tests/v6_core_mempool.rs): `mempool_snapshot_roundtrip_preserves_order_counters_and_file_format`, `mempool_restore_drops_expired_and_now_conflicting_transactions`, `mempool_snapshot_restore_drops_invalid_entries_and_keeps_counters`, `rbf_replaces_identical_inputs_only_with_strictly_higher_fee_tier`, `rbf_rejects_conflicting_input_sets`, `rbf_replacement_failure_leaves_original_intact`. | `cargo test --locked -p kostacon-node --test v6_core_mempool` | Covers snapshot format/order/counters, expiry and conflict filtering, and the RBF replacement rules. There is no crash/power-loss injection between chain commit and snapshot commit. |
| Restart, partition healing, watch-only and cover statistics | [`kostacon-node/tests/v6_features.rs`](../crates/kostacon-node/tests/v6_features.rs): `mempool_survives_restart_and_recovers_from_expired_or_corrupt_snapshot`, `peer_bans_and_scores_persist_across_restart`, `partitioned_nodes_heal_to_the_heaviest_chain_and_resume_sync`, `watch_only_rpc_scans_balances_multi_address_and_refuses_spend`, `cover_traffic_is_indistinguishable_from_wallet_self_transfer`, `cover_traffic_distribution_matches_real_self_transfers`, `two_sample_ks_detects_shifted_age_distributions`. | `cargo test --locked -p kostacon-node --test v6_features -- --skip cover_traffic_distribution` and `cargo test --locked -p kostacon-node --features cover_traffic --test v6_features cover_traffic` | Cover-traffic tests are compiled only with `cover_traffic` and are off by default at runtime; they compare self-transfers in small samples. The partition test is an 18-vs-2 fork within finality depth; a deeper losing branch halts. Watch-only state is in-memory and not persisted. |
| Peer scoring and DoS limits | [`kostacon-net/tests/scoring.rs`](../crates/kostacon-net/tests/scoring.rs): `rate_limit_drops_connection_penalizes_score_and_eventually_bans`, `disabled_rate_limit_allows_bursts`, `operator_ban_is_enforced_and_scores_can_be_persisted_and_reloaded`, `scoring_events_are_bounded_and_expire_after_ban_window`; cross-restart persistence in `v6_features` above. | `cargo test --locked -p kostacon-net --test scoring` | Functional flooding/limit behaviour over a real TCP peer, not a throughput benchmark. Scoring is address-keyed and the limiter counts messages, not bytes. |
| SPV range proofs and header sync | [`kostacon-spv/tests/integration.rs`](../crates/kostacon-spv/tests/integration.rs): `spv_syncs_headers_fetches_proof_and_recognizes_confidential_output`; SPV unit test `rejects_tampered_branch_index_or_count`; 100k-header measurement via [`spv_sync_100k.rs`](../crates/kostacon-spv/examples/spv_sync_100k.rs). | `cargo test --locked -p kostacon-spv --test integration`; `cargo run --locked --release -p kostacon-spv --example spv_sync_100k` | Integration test covers header sync, proof fetch, view recognition, range-proof validation and tamper rejection. SPV does not verify CLSAG, ring existence/maturity, cross-transaction key images or forks, and there is no dedicated test for under-delivery of a prefetched header batch. |
| Storage migration (v1/v2/v3 → v4) | [`kostacon-storage/tests/sqlite.rs`](../crates/kostacon-storage/tests/sqlite.rs): `schema_v3_to_v4_migration_is_in_place_and_preserves_chain_data`, `schema_v2_database_requires_explicit_migration_which_archives_and_resets_chain`, `schema_v1_database_is_rejected_with_explicit_migration_error`; supporting `persists_blocks_canonical_outputs_key_images_and_pouw_root_across_reopen`, `reorg_rebuilds_canonical_state_and_rolls_back_invalid_chain`, `extended_integrity_detects_corrupted_commitment_range_proof_and_key_image`. | `cargo test --locked -p kostacon-storage --test sqlite` | v4 is an additive in-place migration; the v2 path archives and requires a fresh sync; v1 is rejected. There is no fault injection at the commit boundary. |
| PoUW matmul optimization | [`kostacon-core/tests/v6_core.rs`](../crates/kostacon-core/tests/v6_core.rs): `matmul_optimized_matches_schoolbook_for_small_and_edge_sizes`, `matmul_optimized_handles_boundary_and_extreme_field_values`, `matmul_consensus_dimension_is_bit_identical_and_in_range`, `matmul_rejects_wrong_dimensions`. | `cargo test --locked -p kostacon-core --features pouw --test v6_core` | Differential comparison against a test-local schoolbook reference. The consensus dimension stays 32×32; the 64×64 and 128×128 benchmark cases are headroom measurements only. |

Supporting suites not repeated in the table: the full workspace/feature
commands in §5.2 cover RPC API version handling and the new watch-only/ban
RPC methods (`kostacon-rpc` unit tests, `kostacon-node/tests/rpc_methods.rs`,
`kostacon-node/tests/integration.rs`), wallet subaddress/scan equivalence
(`v6_wallet`), and the retained v0.4/v0.5 suites. Their absence from the
table is not a waiver.

## 5. Procedures

### 5.1 Focused v0.7.0 suites

```bash
# v0.7.0 audit/stabilization, mempool/RBF/storage, P2P, RPC, SPV
cargo test --locked -p kostacon-audit
cargo test --locked -p kostacon-testnet
cargo test --locked -p kostacon-core --test v7_mempool_hardening
cargo test --locked -p kostacon-net --test frame_bound_probe
cargo test --locked -p kostacon-net --test v7_net_properties
cargo test --locked -p kostacon-wallet --test v7_wallet_properties
cargo test --locked -p kostacon-storage --test sqlite
cargo test --locked -p kostacon-rpc
cargo test --locked -p kostacon-spv --test integration

# v0.7 feature flags compile together (CI job v7_depth)
cargo check --locked -p kostacon-node --all-targets --features "pouw tor tls cover_traffic batch_verify rbf watch_only"
```

v0.6.0 carried-forward depth suites:

```bash
# Ring policy and batch verification
cargo test --locked -p kostacon-crypto --test v6_batch_ring

# PoUW matmul differential tests
cargo test --locked -p kostacon-core --features pouw --test v6_core

# Mempool persistence and RBF
cargo test --locked -p kostacon-node --test v6_core_mempool

# Persistent mempool, partition healing, watch-only and peer-ban persistence
cargo test --locked -p kostacon-node --test v6_features -- --skip cover_traffic_distribution

# Cover-traffic statistical tests (feature-gated)
cargo test --locked -p kostacon-node --features cover_traffic --test v6_features cover_traffic

# Decoy statistics (100k), privacy statistics and wallet/scan equivalence
cargo test --locked -p kostacon-wallet --lib 100k -- --nocapture
cargo test --locked -p kostacon-wallet --test v6_privacy_stats -- --nocapture
cargo test --locked -p kostacon-wallet --test v6_wallet

# Peer scoring, SPV range proofs and storage migration
cargo test --locked -p kostacon-net --test scoring
cargo test --locked -p kostacon-spv --test integration
cargo test --locked -p kostacon-storage --test sqlite

# v0.6 policy feature flags compile together (CI job v6_depth)
cargo check --locked -p kostacon-node --all-targets --features "pouw tor tls cover_traffic batch_verify rbf watch_only"
```

The offline workspace runs the same commands with `--offline` added; CI
enforces `--locked`. The decoy and property runs inherit
`PROPTEST_RNG_ALGORITHM=chacha` and `PROPTEST_RNG_SEED=1729` from the workflow
environment.

### 5.2 Default, feature and property suites

```bash
cargo test --locked --workspace --all-targets
cargo test --locked -p kostacon-core --no-default-features --features pouw
cargo test --locked -p kostacon-node --no-default-features --features pouw
cargo test --locked -p kostacon-node --features pouw --test pouw_feature
cargo test --locked -p kostacon-net --features tor
cargo test --locked -p kostacon-rpc --features tls
cargo test --locked -p kostacon-node --features tls --test tls_integration
cargo test --locked -p kostacon-node --features cover_traffic --test v2_features
cargo test --locked -p kostacon-wallet-core --features test-support
cargo test --locked -p kostacon-wallet-gui
cargo test --locked -p kostacon-devnet
cargo check --locked --workspace --all-targets --all-features
```

Fixed-seed property and differential suites (also the CI `property` job):

```bash
cargo test --locked -p kostacon-crypto --test properties
cargo test --locked -p kostacon-crypto --test hardening_properties
cargo test --locked -p kostacon-crypto --test differential
cargo test --locked -p kostacon-core --test consensus_properties
cargo test --locked -p kostacon-core --test parser_properties
cargo test --locked -p kostacon-core --no-default-features --features pouw --test consensus_properties
cargo test --locked -p kostacon-net --test parser_properties
cargo test --locked -p kostacon-net --test v7_net_properties
cargo test --locked -p kostacon-wallet --test decoy_properties
cargo test --locked -p kostacon-wallet --test v7_wallet_properties
```

Property counts per module family in the v0.7.0 tree (≥20 required):
`kostacon-crypto` 20 (`properties.rs` 6, `hardening_properties.rs` 12,
`v6_batch_ring.rs` 2); `kostacon-core` 24; `kostacon-wallet` 23 (12 existing +
11 in `v7_wallet_properties.rs`); `kostacon-net` 23 (10 existing + 13 in
`v7_net_properties.rs`).

### 5.3 Benchmarks, load and measurement commands

```bash
# Criterion: batch verification, PoUW matmul, wallet scanning
cargo bench --locked -p kostacon-crypto --bench batch_verify -- --warm-up-time 1 --measurement-time 2
cargo bench --locked -p kostacon-core --features pouw --bench matmul -- --warm-up-time 1 --measurement-time 2 --sample-size 20
cargo bench --locked -p kostacon-wallet --bench scanning -- --warm-up-time 1 --measurement-time 2

# SPV: 100,000 headers over real loopback TCP (default is 100,000)
SPV_BENCH_HEADERS=100000 cargo run --locked --release -p kostacon-spv --example spv_sync_100k

# Node: v0.6 cross-check and bounded RBF/cover-generation load
cargo run --locked --release -p kostacon-node --features pouw --example v6_bench
cargo run --locked --release -p kostacon-node --example v6_load

# Wallet: 100,000-output scan held for external working-set sampling
cargo run --locked --release -p kostacon-wallet --example scan_memory
```

In PowerShell set the SPV variable with `$env:SPV_BENCH_HEADERS="100000"`
before the same `cargo run` command. The CI `benches` job compiles all three
Criterion benches with `--no-run` and runs a bounded PoUW matmul sample; it
imposes no timing threshold. The recorded tables, machine details, raw-log
locations and interpretation limits are in [BENCHMARKS.md](BENCHMARKS.md).
Those numbers are single-host measurements, not TPS or mainnet-capacity
claims. The retained v0.4.0 load gate uses the release `bench` example with
`--engine pow` and `--engine pouw`, `--blocks 18 --validations 200`, and a
600-second timeout per engine (CI `load` job).

### 5.4 Fuzzing and nightly mutation

Nightly CI (`.github/workflows/nightly.yml`) runs one 14,400-second (4-hour)
cargo-fuzz job per target. The targets are `tx_json`, `block_json`, `frame`,
`rpc`, `storage`, `spv`, `onion` and the `batch` target
([`fuzz/fuzz_targets/batch.rs`](../fuzz/fuzz_targets/batch.rs)). The `batch`
target decodes up to 32 commitment/range-proof pairs and fails if batch
acceptance differs from the AND of the independent single verifiers. The
workflow first generates at least 1,000 deterministic inputs per target, then
runs (from the `fuzz/` directory):

```bash
cd fuzz
cargo fuzz run <target> generated_corpus/<target> -- \
  -max_total_time=14400 -rss_limit_mb=4096 -timeout=30
```

`fuzz/` is a separate cargo workspace so the offline main-workspace build does
not resolve `libfuzzer-sys`. `cargo-fuzz` was not installed in the offline
development environment, so **this campaign runs only in nightly CI** and no
local fuzz result is claimed. The checked-in `fuzz/corpus/` remains the small
regression corpus; generated corpora are artifacts. A crash, panic, OOM or
timeout fails the gate. The deterministic offline replay/mutation harness
still runs in the default suite:

```bash
cargo test --locked -p kostacon-node --test fuzz_corpus -- --nocapture
```

Nightly mutation installs `cargo-mutants` and runs, for `kostacon-crypto` and
`kostacon-core` (consensus core, including `src/consensus.rs`), with all
features and a 180-second per-mutant timeout:

```bash
cargo mutants --package kostacon-crypto --all-features --timeout 180 --output target/mutants-crypto
python3 scripts/check_mutants.py target/mutants-crypto 85
cargo mutants --package kostacon-core --all-features --timeout 180 --output target/mutants-consensus-core
python3 scripts/check_mutants.py target/mutants-consensus-core 85
```

`check_mutants.py` computes `(caught + timeout) / (caught + timeout + missed)`
and requires ≥85%; unviable mutants and a failed baseline do not count as
detected. `cargo-mutants` was not installed in the offline development
environment, so **mutation is a nightly CI gate only** and no local v0.7.0
mutation score is claimed.

### 5.5 Coverage

The CI `coverage` job runs the workspace security-crate measurements with the
v0.7.0 filter that excludes the informatively measured UX/devnet crates; the
gate thresholds are line ≥92%, branch ≥88%, function ≥96% (crypto line ≥96%,
branch ≥92%):

```bash
cargo llvm-cov --locked --workspace --all-features --branch \
  --ignore-filename-regex '(^|[\\/])(tests|examples)([\\/]|$)|[\\/]crates[\\/]kostacon-(wallet-(core|cli|tui|gui)|devnet)[\\/]' \
  --lcov --output-path target/lcov.info
python3 scripts/check_coverage.py target/lcov.info

cargo llvm-cov --locked -p kostacon-crypto --all-features --branch \
  --ignore-filename-regex '(^|[\\/])(tests|examples)([\\/]|$)' \
  --lcov --output-path target/lcov-crypto.info
python3 scripts/check_coverage.py target/lcov-crypto.info \
  --global-line 0 --global-branch 0 --global-function 0
```

`kostacon-wallet-core`, `kostacon-wallet-cli`, `kostacon-wallet-tui`,
`kostacon-wallet-gui` and `kostacon-devnet` are measured in the informational
`ux_coverage` job. Coverage artifacts and the Codecov upload are attached to
the workflow run. No v0.7.0 local coverage measurement is claimed.

## 6. CI layout

[`.github/workflows/ci.yml`](../.github/workflows/ci.yml):

* `fmt` (including lockfile/version-pin and installer syntax checks), `clippy`
  (all targets/features, `-D warnings`);
* `tests`: default workspace, pouw-only core/node, pouw-on-pow, tor, RPC TLS,
  node TLS, cover traffic, wallet-core UX, wallet GUI, all-features compile;
* `devnet`, `docs` and `install-test`: end-to-end devnet, documentation/link
  check, and prebuilt install/checksum tests;
* `property`: fixed-seed crypto/differential/consensus/parser/decoy and
  `v7_net_properties`/`v7_wallet_properties` suites;
* `v7_depth`: the v0.7 audit/testnet/hardening suites and the combined
  `pouw tor tls cover_traffic batch_verify rbf watch_only` compile;
* `v6_depth`: the carried-forward v0.6 matrix in §5.1, including the
  feature-gated cover-traffic statistics and the same combined compile;
* `formal`: Kani harnesses for the four deferred obligations (CI-defined; may
  fail/be skipped in environments without Kani; **not executed locally**);
* `benches`: compile all three Criterion benches and run a bounded PoUW matmul
  sample;
* `coverage`: workspace security-crate thresholds (92/88/96) and crypto
  thresholds (96/92), artifacts, Codecov; `ux_coverage`: informational
  UX/devnet report;
* `load`: bounded release PoW/PoUW benchmarks.

[`.github/workflows/nightly.yml`](../.github/workflows/nightly.yml):

* `fuzz`: 4-hour (14,400 s) cargo-fuzz jobs for `tx_json`, `block_json`,
  `frame`, `rpc`, `storage`, `spv`, `onion` and `batch`, with ≥1,000 generated
  inputs per target, generated corpora and artifact upload;
* `mutation`: `kostacon-crypto` and `kostacon-core` campaigns with the ≥85%
  gate and uploaded reports.

## 7. Entry and exit criteria

Entry: the v0.6.0 baseline suites are green in CI and the release identity
matches the table in §1. Test files named in §4 exist in the release tree.

Exit for a v0.7.0 release candidate:

1. all CI jobs are green on the release commit, including `v7_depth`,
   `v6_depth`, the feature matrix, `property`, `formal`, `benches`,
   `coverage` thresholds for the retained crates, `docs` and `load`;
2. the nightly fuzz matrix (all 8 targets, 4 h each, ≥1,000 inputs) and the
   ≥85% mutation campaigns are green, with artifacts attached to the release;
3. every invariant INV-17 through INV-36 has positive and negative
   traceability, with known gaps explicitly listed in
   [TRACEABILITY.md](TRACEABILITY.md) rather than implied;
4. no open invariant violation remains, and every fixed defect (including the
   internal-review findings AUD-001..AUD-008) has a regression test and a
   `CHANGELOG.md` entry;
5. benchmark and privacy measurements are recorded in
   [BENCHMARKS.md](BENCHMARKS.md) and [PRIVACY_ANALYSIS.md](PRIVACY_ANALYSIS.md)
   with their commands, host details and limitations (v0.6.0 results carried
   forward unchanged for v0.7.0); they are evidence of measured behaviour, not
   of audit completion;
6. release notes and docs make no claim of machine-checked proof, external
   audit, mainnet readiness, proof aggregation, anonymity guarantees or live
   public testnet hosting beyond what was verified.

**Status at the time of writing: CI-only gates not asserted.** In the offline
development environment Kani, Prusti, cargo-fuzz, cargo-mutants and
cargo-llvm-cov were not installed, so coverage, mutation, fuzz-campaign and
formal jobs remain pending CI (Kani obligations are recorded as `NotRun`), and
the assurance argument rests on manual proof sketches plus property,
differential and statistical tests. CI results and artifacts are the
authoritative record for those gates. The local working-tree `cargo test`
results for v0.7.0 are recorded below.

### 7.1 Local working-tree verification (v0.7.0)

Run with `TMP`/`TEMP` redirected to `target/tmp` because the environment's
normal temp directory is not writable for test binaries. See the final
release report for exact counts from:

```powershell
cargo test --offline --locked --workspace --all-targets
```

Recorded local result (2027-01-01, `rustc 1.99.1`): **487 passed, 0 failed**
across 71 test binaries (`cargo test --offline --locked --workspace
--all-targets`, exit 0), including `kostacon-audit` (13), `kostacon-testnet`
(36), `v7_mempool_hardening`, `frame_bound_probe`, `v7_net_properties` (12),
`v7_wallet_properties` (11) and the RPC/SPV/storage regressions. During
verification one flaky Windows test server (the health-check loopback helper
closing while request bytes were in flight) was made deterministic with a
half-close/drain; it then passed 10/10 repeated runs. This file deliberately
does not claim any coverage, mutation, fuzz-campaign or Kani result locally —
those remain CI-only/`NotRun`.

## 8. Defect and evidence policy

Any failing property, differential, statistical or fuzz case must be minimized
and recorded in `CHANGELOG.md` with severity and a regression test. An
invariant violation is fixed even if it requires a documented breaking change
and migration. Test names, commands and gate definitions in this plan must
match the checked-in files and workflows; if they drift, the code and workflow
win and this plan is updated. Results are only recorded with a reproducible
command and an artifact; totals are never inferred from the existence of a
test.

# Appendix A — Historical v0.4.0 test plan

> **Historical record — retained for release lineage.** Everything in this
> appendix describes the v0.4.0 plan and its local results from 2026-12-30.
> It is superseded for v0.7.0 by the sections above: the current protocol
> version is 0.7.0, RPC API is 4, storage schema is 4, decoy statistics use
> 100,000 samples, and CI has additional v6_depth, benches and UX jobs.
> Kani, cargo-fuzz and cargo-mutants were not available locally for v0.7.0
> either. Section numbers and gate statements below are local to this
> appendix. v0.5.0 and v0.5.1 added wallet frontends, the devnet and
> packaging without protocol changes and did not replace this plan.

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

