# KoStacon v0.7.0 — Requirements-to-Implementation-and-Test Traceability

> **v0.7.0 note.** This document keeps the v0.4.0 requirement matrix as
> release lineage, carries the v0.6.0 policy/storage/networking delta unchanged,
> and maps the v0.7.0 Audit & Stabilization delta. v0.5.0 and v0.5.1 added wallet
> frontends, devnet and packaging without protocol changes; v0.6.0 added the
> calibrated decoys, rings 8..=32, batch verification, one-time subaddresses,
> watch-only, persistent mempool/RBF, peer scoring/bans, partition healing,
> SPV batching and schema v4; v0.7.0 adds the internal-review fixes
> AUD-001..AUD-008, protocol freeze, audit/formal registers and off-chain
> testnet operator software without changing the wire format, consensus
> rules or storage schema. This is a testnet-only, **unaudited** release (no
> external audit commissioned). No machine-checked proof exists; all four
> Kani obligations are `NotRun` (tool unavailable). Test names are Rust
> function names and were checked against the checked-in files; this document
> does not assert that unused CI-only gates were executed.

This matrix maps the v0.7.0 release requirements, the retained v0.4.0
acceptance criteria, the v0.6.0 delta and the invariant register to
implementation boundaries and tests. Feature-gated tests need the named cargo
feature. The default suite plus feature suites is defined by
`.github/workflows/ci.yml`; see `docs/TEST_PLAN.md` for the gate definitions.

Legend: **U** = unit test, **P** = property-based test (proptest),
**I** = integration test over sockets/files/threads, **F** = deterministic
fuzz/corpus replay/mutation, **M** = manual/documentation check, **B** =
benchmark measurement.

## 1. Release lineage and current identity

| Item | v0.7.0 value |
|---|---|
| Software version | `0.7.0` |
| Protocol version string | `PROTOCOL_VERSION = "0.7.0"` |
| Transaction / block format | 3 (unchanged from v0.3.0) |
| P2P protocol | 3 |
| RPC API | 4; request API versions 3 and 4 accepted |
| Storage schema | `"4"`; schema 3 migrates in place by explicit `migrate_v3_to_v4` |
| Wallet file | v3 (Argon2id + AES-256-GCM), unchanged |
| Ring policy | consensus 8..=32; wallet default 16; offered 8/16/32 |
| Decoy policy | wallet-driven; static Gamma(19.28, 1.0) until calibration, then method-of-moments gamma; temporal window |

| Release | Scope relevant to this matrix |
|---|---|
| v0.4.0 | Coverage/hardening: property, differential, parser, decoy and consensus tests; deterministic fuzz corpus; coverage/mutation/fuzz gates. Protocol unchanged |
| v0.5.0 / v0.5.1 | wallet-core, CLI, TUI, GUI, devnet, installers and packaging; no protocol, transaction/block, P2P-wire or storage-schema change |
| v0.6.0 | Protocol Depth & Hardening Release: calibrated decoys and temporal window; rings 8..=32; batch verification; one-time subaddresses; watch-only; persistent mempool and RBF; peer scoring/rate limiting/bans; partition-healing coverage; SPV range batch and pipelined headers; schema v4; PoUW kernel optimization; RPC API 4 |
| v0.7.0 | Audit & Stabilization Release: internal-review findings AUD-001..AUD-008 fixed with regressions; RPC/mempool/net/SPV hardening; audit/formal/freeze registers; testnet preset, faucet, explorer, health, Docker rehearsal; stronger coverage/mutation/fuzz gates and ≥20 property tests per module. No wire/consensus/schema change; no external audit |

## 2. v0.7.0 delta traceability (Audit & Stabilization)

| # | Requirement | Implementation boundary | Tests (primary) | Documentation map |
|---|---|---|---|---|
| 1 | AUD-001: RBF capacity eviction is atomic — plan evictions before mutation; keep original tx and mapping if capacity cannot be made | `kostacon-core/src/mempool.rs` (`Mempool::replace` capacity planning) | `rbf_byte_capacity_eviction_failure_keeps_original_and_mapping` | AUDIT_REPORT §3 AUD-001; INV-29; THREAT_MODEL §9.1 |
| 2 | AUD-002: RBF replacement history bounded at `MAX_RBF_HISTORY = 1024` on insertion/snapshot/restore/SQLite/file load | `mempool.rs` (`trim_rbf_history`, snapshot/restore), `kostacon-storage/src/lib.rs` load path | `rbf_history_is_bounded_on_snapshot_restore_and_load`; `mempool_snapshot_load_rejects_wrong_version_and_bounds_rbf_history` | INV-30 |
| 3 | AUD-003/AUD-004: snapshot version rejected without mutating live state; JSON `replaced_by` hex-string map lossless in schema v4 | `mempool.rs` (`from_snapshot`, `replaced_by_hex`, `MEMPOOL_SNAPSHOT_VERSION`), storage mempool meta JSON | `snapshot_version_is_enforced_on_load_restore_and_from_snapshot`; `rbf_history_is_bounded_on_snapshot_restore_and_load`; `mempool_snapshot_load_rejects_wrong_version_and_bounds_rbf_history` | INV-31 |
| 4 | AUD-005: RPC batch cap 64 with per-item rate charging, 64 concurrent connections, absolute request/TLS deadlines (HTTP 408), wallet/chain-info methods in `ADMIN_METHODS` | `kostacon-rpc/src/lib.rs` (`MAX_BATCH_ITEMS`, `MAX_CONCURRENT_CONNECTIONS`, `REQUEST_DEADLINE`, `TLS_HANDSHAKE_DEADLINE`, `ADMIN_METHODS`) | `batch_items_are_capped_and_charged_against_the_rate_limit`; `mtls_is_required_for_admin_methods_only`; `jsonrpc_single_batch_and_errors`; `rate_limit_returns_429_with_retry_after_and_health_bypasses_it` | INV-32; SPEC §12; RPC.md |
| 5 | AUD-006/AUD-007: frame readers allocate from received bytes only and release large buffers; `Version.listen_addr` ≤128 bytes syntax-only; gossip accepts IP literals and valid v3 `.onion` only, never resolves DNS | `kostacon-net/src/protocol.rs` (`FrameReader`, `validate_message`, `MAX_LISTEN_ADDR_BYTES`), `transport.rs` (`is_valid_peer_addr`, `is_valid_listen_addr`, `split_host_port`) | `frame_reader_never_preallocates_from_an_untrusted_length`; `frame_reader_releases_a_large_buffer_after_decoding`; `version_listen_addr_length_and_format_are_enforced`; `host_port_and_onion_validation`; `v7_net_properties` (12 proptests); `frame_bound_probe` | INV-33; SPEC §10, §13.1 |
| 6 | AUD-008: SPV cache consulted only after txid/header/Merkle verification; future header timestamp bound; duplicate ring members rejected without a UTXO set | `kostacon-spv/src/lib.rs` (`verify_and_cache` ordering, timestamp predicate, duplicate-ring check) | `spv_syncs_headers_fetches_proof_and_recognizes_confidential_output`; `spv_header_rejects_timestamp_beyond_future_drift_bound`; `spv_validation_rejects_duplicate_ring_outpoints_without_a_utxo_set` | INV-34; THREAT_MODEL §4.12 |
| 7 | Audit/freeze honesty gate: `NotCommissioned`/`UnauditedTestnet`, 0 proven, 4 Kani `NotRun`; audited claim fails closed; frozen versions pinned; changes require hard fork + CHANGELOG | `crates/kostacon-audit/src/lib.rs` (`AuditReport::unaudited_v070`, `AuditReport::assess`, `FormalVerificationHarness::validate`, `AuditScope::v070`); `PROTOCOL_FREEZE.md` | `unaudited_default_is_never_reported_as_audited`; `open_critical_or_high_finding_blocks_the_audited_claim`; `fixed_high_finding_needs_a_regression_test`; `formal_register_is_complete_and_honest_about_not_run_proofs`; `scope_pins_frozen_versions_from_the_crates`; `formal_register_rejects_duplicate_obligation_ids` | AUDIT_REPORT; FORMAL_VERIFICATION; PROTOCOL_FREEZE; INV-36 |
| 8 | Public testnet operator software: compiled `--network testnet` preset with reserved seed/DNS defaults and `KOSTACON_TESTNET_SEEDS` override; faucet (validated address, persisted cooldown/hourly cap, rollback, fail-closed, no keys, private RPC); explorer (read-only public allowlist, no wallet/balance RPCs); health; Docker rehearsal | `crates/kostacon-testnet/src/{config,faucet,explorer,health,http}.rs`; `crates/kostacon-node/src/main.rs` preset; `docker/Dockerfile.testnet`; `docker-compose.testnet.yml` | `kostacon-testnet` unit/HTTP tests (`cooldown_and_retry_after_are_exact`, `rate_limit_survives_restart`, `failed_send_rolls_back_the_reservation`, `corrupt_state_fails_closed`, `status_is_allowlisted_and_calls_only_public_methods`, `address_balance_is_explicitly_unsupported`, `halted_node_is_unhealthy_even_if_http_200`); node preset tests | TESTNET.md; SPEC §13.2; INV-35 |
| 9 | Evidence gates: ≥20 property tests per module family, 4h fuzz with ≥1000 generated inputs, 100% differential, privacy tests ≥100k samples, coverage 92/88/96 (crypto 96/92), mutation ≥85% | `crates/kostacon-net/tests/v7_net_properties.rs`; `crates/kostacon-wallet/tests/v7_wallet_properties.rs`; crypto/core existing property suites; `.github/workflows/nightly.yml`; `scripts/check_coverage.py`; `scripts/check_mutants.py` | `v7_net_properties` (12 proptests); `v7_wallet_properties` (11 proptests); crypto 20; core 24; wallet 23; net 22 | TEST_PLAN §5.5; §7 gates |

## 3. v0.6.0 delta traceability (carried forward unchanged)

| # | Requirement | Implementation boundary | Tests (primary) | Documentation map |
|---|---|---|---|---|
| 1 | Wallet-driven decoy selection: calibrated gamma age law, temporal cap plus jitter, age-bucket-uniform output choice, no duplicates/real inputs | `kostacon-wallet/src/decoy.rs` (`DecoyPolicy`, `calibrate`, `sample_decoy_age_from`, `select`, `default_max_decoy_age`, `GammaDecoySelector`); `kostacon-wallet/src/lib.rs` (`build_transaction`); `kostacon-core/src/params.rs` decoy constants | `wallet_driven_calibrated_decoy_chi_square_100k_samples`; `calibrated_decoy_ages_match_actual_gamma_output_distribution_100k`; `calibrated_policy_respects_temporal_window_and_jitter`; `wallet_decoys_respect_age_exclusion_and_exist_in_chain_state`; `prop_selection_never_returns_real_inputs`; `prop_immature_and_future_outputs_have_zero_weight` | THREAT_MODEL §4.3; INVARIANTS §2.4, §2.9; INV-6, INV-17 |
| 2 | Variable rings 8..=32, default 16, degradation never below 8, over-size/duplicate rejected | `kostacon-crypto/src/ring.rs` (`MIN_RING_SIZE` 8, `DEFAULT_RING_SIZE` 16, `MAX_RING_SIZE` 32, `SUPPORTED_RING_SIZES` 8/16/32); `kostacon-core/src/validation.rs` ring checks; `kostacon-wallet/src/lib.rs` degradation; RPC `setringsize` | `ring_size_constants_cover_default_min_max_and_offered_sizes`; `wallet_builds_valid_transactions_for_ring_sizes_8_16_and_32`; `wallet_degrades_ring_on_a_small_chain_but_never_below_eight`; `fixture_transaction_is_valid_and_ring_policy_edges_are_rejected`; `oversized_ring_is_rejected_by_single_and_batch_verifiers`; `rpc_v2_auth_versioning_diagnostics_metrics_and_ring_size` | THREAT_MODEL §4.2, §4.3; INVARIANTS §2.10; INV-5, INV-18 |
| 3 | Batch verification is parallel fan-out, not algebraic batching; no proof aggregation; deterministic lowest failure index | `kostacon-crypto/src/batch.rs` (`verify_clsag_batch`, `verify_range_batch`, worker chunks); `kostacon-core/src/validation.rs`; `kostacon-spv/src/lib.rs` | `clsag_batch_matches_single_verification_for_rings_8_16_and_32`; `range_batch_matches_single_verification_for_valid_and_tampered_proofs`; `clsag_batch_accepts_mixed_ring_sizes_and_reports_lowest_failure`; `prop_batch_equals_all_singles_for_clsag`; `prop_batch_equals_all_singles_for_range_proofs`; fuzz target `fuzz/fuzz_targets/batch.rs` | THREAT_MODEL §4.2; INVARIANTS §2.10; INV-19 |
| 4 | One-time subaddresses with independent per-index view/spend keys and no shared tag; 4096-address linkability/uniformity test | `kostacon-wallet/src/lib.rs` (`derive_secret`, `secrets_at`, `address_at`, `allocate_one_time_subaddress`, `one_time_subaddress_at`, `is_one_time_subaddress`) | `one_time_subaddresses_are_distinct_and_reject_reuse`; `one_time_subaddresses_have_no_shared_linkability_tag`; `one_time_subaddress_public_keys_pass_uniformity_chi_square`; `one_time_subaddresses_are_unlinkable_and_scanned_by_index` | THREAT_MODEL §4.3, §4.9; INVARIANTS §2.11; INV-20 |
| 5 | Watch-only wallet: view-key scanning, no spend authority, no spent-status determination; node RPC surface | `kostacon-wallet/src/watch_only.rs`; `kostacon-node/src/service.rs` watch-only state/RPC scan; `rpc_backend.rs` `createwatchwallet`, `watchonlyaddaddress`, `watchonlyoutputs`, `watchonlybalance`, `watchonlysend` | `watch_only_wallet_scans_subaddresses_and_cannot_spend`; `watch_only_rpc_scans_balances_multi_address_and_refuses_spend` | THREAT_MODEL §4.9; INVARIANTS §2.11; INV-21 |
| 6 | Persistent mempool and crash recovery through SQLite transactions plus snapshot; TTL/now-mined/invalid filtering | `kostacon-core/src/mempool.rs` (`MempoolSnapshot`, `restore_snapshot_at`, `save_to_path`, `load_from_path`); `kostacon-storage/src/lib.rs` (schema-4 `mempool` table, `save_mempool_snapshot`, `load_mempool_snapshot`); `kostacon-node/src/service.rs` `open` restore and `persist_mempool` | `mempool_snapshot_roundtrip_preserves_order_counters_and_file_format`; `mempool_restore_drops_expired_and_now_conflicting_transactions`; `mempool_snapshot_restore_drops_invalid_entries_and_keeps_counters`; `mempool_survives_restart_and_recovers_from_expired_or_corrupt_snapshot` | THREAT_MODEL §4.13, §4.15; INVARIANTS §2.12; INV-23 |
| 7 | RBF: identical key-image set and strictly higher public fee tier; validate before replace; exact fee remains hidden | `kostacon-core/src/mempool.rs` `Mempool::add_at`; persisted `replaced_by`/`rbf_replacements` in `MempoolSnapshot` | `rbf_replaces_identical_inputs_only_with_strictly_higher_fee_tier`; `rbf_rejects_conflicting_input_sets`; `rbf_replacement_failure_leaves_original_intact` | THREAT_MODEL §4.15; INVARIANTS §2.12; INV-22 |
| 8 | Peer scoring, per-connection token-bucket rate limiting and P2P bans; scores/bans persist in schema v4 | `kostacon-net/src/scoring.rs` (`PeerScoring`, `PeerEvent`, `TokenBucket`, constants); `kostacon-net/src/network.rs` accept/read/score paths; `kostacon-core/src/storage.rs` and `kostacon-storage/src/lib.rs` `peer_scores`; `kostacon-node/src/service.rs` `persist_peer_scores`/`set_network`; RPC `banpeer`/`getpeerscores` | `rate_limit_drops_connection_penalizes_score_and_eventually_bans`; `disabled_rate_limit_allows_bursts`; `operator_ban_is_enforced_and_scores_can_be_persisted_and_reloaded`; `scoring_events_are_bounded_and_expire_after_ban_window`; `peer_bans_and_scores_persist_across_restart` | THREAT_MODEL §4.14; INVARIANTS §2.13; INV-24 |
| 9 | Partition recovery: headers-first fork discovery, heaviest-chain reorg within finality depth, mempool rebuild, sync resume | `kostacon-node/src/service.rs` (`on_peer_connected`, `handle_headers`, `import_block_locked`, `handle_blocks`/message loop); `FINALITY_DEPTH` 12 | `partitioned_nodes_heal_to_the_heaviest_chain_and_resume_sync`; `headers_first_validates_before_requesting_bodies` | THREAT_MODEL §4.7; INVARIANTS §2.14; INV-25 |
| 10 | Cover traffic opt-in real self-transfer, reserve/floor and aggregate statistics; shape matches a wallet self-transfer | `kostacon-node/src/service.rs` (`COVER_TRAFFIC_RESERVE`, `COVER_TRAFFIC_AMOUNT`, `emit_cover_traffic`, `cover_traffic_stats`, `start_cover_traffic`); `main.rs` `--cover-traffic`/interval; metrics | `cover_traffic_emits_a_consensus_valid_self_transfer_without_autostart` (feature); `cover_traffic_is_unavailable_without_the_feature` (no feature); `cover_traffic_is_indistinguishable_from_wallet_self_transfer` (feature) | THREAT_MODEL §4.5; INVARIANTS register; INV-15 |
| 11 | SPV verifies range proofs and commitments/balance; parallel range batch; pipelined 64-header sync | `kostacon-spv/src/lib.rs` (`validate_spv_transaction`, `verify_tx_proof`, `verify_tx_proofs_batch`, `sync_headers`, `verified_proofs` cache); `verify_range_batch` | `spv_syncs_headers_fetches_proof_and_recognizes_confidential_output`; `rejects_tampered_branch_index_or_count` | THREAT_MODEL §4.12; INVARIANTS §2.15; INV-13, INV-26, INV-27 |
| 12 | Schema v4 migration: explicit, additive, in-place, data-preserving; v2 archival path; v1 rejection | `kostacon-storage/src/lib.rs` (`SCHEMA_VERSION` 4, `migrate_v3_to_v4`, `migrate_v2_to_v3`, `open` schema gate); `kostacon-core/src/storage.rs` trait additions | `schema_v3_to_v4_migration_is_in_place_and_preserves_chain_data`; `schema_v2_database_requires_explicit_migration_which_archives_and_resets_chain`; `schema_v1_database_is_rejected_with_explicit_migration_error` | THREAT_MODEL §4.13, §4.16; INVARIANTS §2.16; INV-28 |
| 13 | PoUW matmul kernel optimization is bit-identical to schoolbook (no protocol change) | `kostacon-core/src/consensus.rs` `pouw::matmul_mod` (transpose B, 4-way accumulation) | `matmul_optimized_matches_schoolbook_for_small_and_edge_sizes`; `matmul_optimized_handles_boundary_and_extreme_field_values`; `matmul_consensus_dimension_is_bit_identical_and_in_range`; `matmul_rejects_wrong_dimensions` | THREAT_MODEL §4.11; INVARIANTS §2.5; INV-11 |
| 14 | Supporting RPC API 4 and v0.6 methods (watch-only, peer bans/scores), diagnostics, v3 compatibility | `kostacon-rpc/src/lib.rs` `RPC_API_VERSION` 4, supported [4, 3], admin list; `kostacon-node/src/rpc_backend.rs` handlers/help/metrics | `watch_only_rpc_scans_balances_multi_address_and_refuses_spend`; `peer_bans_and_scores_persist_across_restart`; `rpc_v2_auth_versioning_diagnostics_metrics_and_ring_size`; `every_registered_rpc_method_handles_empty_and_malformed_params` | THREAT_MODEL §4.10, §4.16; INVARIANTS register; INV-14 |
| 15 | Supporting wallet scanning: per-scan key cache, parallel/incremental scan equivalence (not a protocol invariant) | `kostacon-wallet/src/lib.rs` (`CachedScanKeys`, `scan_blocks_parallel`, `scan_incremental`, `scan_incremental_with_threads`, `WalletScanState`) | `parallel_and_incremental_scanning_match_the_full_scan`; `incremental_and_parallel_scanning_are_equivalent_to_full_scan` | THREAT_MODEL §6 (side channels/implementation notes); no new invariant ID |

## 4. Retained v0.4.0 acceptance criteria (as updated for v0.7)

The v0.4.0 release established the proof/test baseline; the rows below retain
that acceptance matrix and update the current version boundaries and tests.
Status is “implemented with checked-in tests”; none of these rows is an
external-audit or machine-proof claim.

| # | Acceptance criterion | Implementation (current) | Tests / evidence (current) | Status |
|---|---|---|---|---|
| 1 | Gamma-distributed probabilistic decoy selection with statistical tests | `wallet/src/decoy.rs` (static + calibrated policies, age-bucket selection, temporal window); called by `Wallet::build_transaction` | Unit/statistical: `select_decoys_empirical_distribution_matches_gamma`; `gamma_sampler_ks_test_against_gamma_cdf_with_twenty_thousand_samples`; `wallet_driven_calibrated_decoy_chi_square_100k_samples`; `calibrated_decoy_ages_match_actual_gamma_output_distribution_100k`; property: `prop_selection_never_returns_real_inputs`; integration: `wallet_decoys_respect_age_exclusion_and_exist_in_chain_state` | Implemented, statistically tested; heuristic, not proof |
| 2 | CLSAG, Bulletproofs, Pedersen, stealth and subaddresses reviewed and property-tested | `crypto/src/{ring,range,commitment,stealth,keys}.rs`; `batch.rs`; `core/src/validation.rs`; `wallet/src/lib.rs` per-index derivation | P `prop_clsag_valid_for_rings_8_to_16` (range now to 32); `prop_bulletproof_accepts_boundaries_and_rejects_shifted_value`; `prop_pedersen_additive_homomorphism`; `prop_stealth_roundtrip_and_foreign_key_rejection`; `stealth_outputs_are_recoverable_by_main_and_subaddresses`; `address_and_subaddress_roundtrip`; `prop_key_image_deterministic_linkable_and_key_bound`; differential suite; U ring/range/keys/stealth tests | Implemented/tested; no external audit; manual review |
| 3 | Dandelion++ epochs and p_fluff; cover traffic behind compile/runtime feature; 5+ node origin test | `net/src/network.rs` epoch/stem logic; `node/src/service.rs` `handle_stem`/`handle_fluff`/`emit_cover_traffic`; `main.rs` flags | I `dandelion_stem_chain_then_fluff_hides_origin`; U `dandelion_epochs_rotate_by_blocks_and_use_epoch_stem_peers`; `per_hop_fluff_probability_one_hundred_always_fluffs_and_zero_never_does`; I `cover_traffic_emits_a_consensus_valid_self_transfer_without_autostart` (feature); `cover_traffic_is_unavailable_without_the_feature` (no feature) | Implemented/tested; probabilistic anonymity |
| 4 | Tor transport with feature and mock-SOCKS5/two-node test | `net/src/transport.rs`; `net/src/network.rs`; `main.rs --transport tor` | U `tor_transport_dials_onion_through_socks5_and_reports_failures`; `tcp_transport_refuses_onion_addresses_with_explicit_error`; I `tor_transport_bootstraps_and_connects_to_onion_seed_through_mock_socks5` (`tor`) | Implemented/tested with mock Tor; no embedded arti |
| 5 | PoUW engine end-to-end: mining, validation, difficulty, two-node scenario | `core/src/consensus.rs` (`pouw` module, cost-aware LWMA, optimized matmul); `params.rs`; node engine selection | `pouw_matmul_is_a_valid_ring_product`; `prop_pouw_matmul_matches_independent_wide_reference`; `pouw_verify_detects_tampering_of_every_bound_field`; `pouw_lwma_is_cost_aware_and_clamped`; `pouw_engine_mines_verifies_and_rejects_tampered_headers`; v0.6 matmul differential tests | Implemented/tested; testnet parameters, not Pearl-compatible/ML-useful |
| 6 | Wallet encrypted by default; seed restore; export/import | `wallet/src/lib.rs`; node password policy; RPC wallet methods | U `mnemonic_restore_and_argon2id_encrypted_wallet`; `legacy_v2_pbkdf2_wallet_is_readable_and_upgrades`; `default_argon2id_parameters_are_strong_and_enforced`; I `subaddress_payment_seed_restore_and_encrypted_wallet_restart`; `wallet_rpc_export_import_seed_history_and_subaddresses_roundtrip` | Implemented/tested; non-atomic save and in-memory secrets remain |
| 7 | Persistent finality halt, integration with restart and partition healing | `service.rs` finality guard/halt/open/reset; storage `finality_halt` table and meta; v0.6 partition test | U/I `deep_reorg_halts_and_shallow_reorg_succeeds`; `finality_halt_survives_restart_and_needs_confirmed_reset`; `finality_halt_is_persisted_in_its_table_and_survives_reopen`; v0.6 `partitioned_nodes_heal_to_the_heaviest_chain_and_resume_sync` | Implemented/tested; depth 12 is policy, not cryptographic finality |
| 8 | SPV client syncs headers and recognizes outputs; integration with full node | `spv/src/lib.rs`; node `transaction_proof`/proof handling; v0.6 range batch/cache/pipelining | I `spv_syncs_headers_fetches_proof_and_recognizes_confidential_output` (header sync, proof, view scan, cache, batch, tamper, range-proof rejection); U Merkle tests | Implemented/tested; no CLSAG/UTXO/fork following |
| 9 | RPC TLS, rate limiting, expanded Prometheus metrics; v0.6 API 4 and new methods | `rpc/src/lib.rs` (TLS/mTLS, token bucket, endpoints, `RPC_API_VERSION` 4); `rpc_backend.rs` metrics/health/ready/watch-only/ban handlers | U `tls_listener_serves_https_and_refuses_plaintext`; `mtls_is_required_for_admin_methods_only`; `bearer_auth_protects_rpc_metrics_and_ready_but_not_health`; `rate_limit_returns_429_with_retry_after_and_health_bypasses_it`; I `node_rpc_over_tls_with_admin_mtls_end_to_end`; `watch_only_rpc_scans_balances_multi_address_and_refuses_spend` | Implemented/tested; per-IP request limit is not per-method authorization |
| 10 | Schema v4 with v3 in-place migration, v2 archival migration and extended integrity | `storage/src/lib.rs` (`SCHEMA_VERSION` 4, `migrate_v3_to_v4`, `migrate_v2_to_v3`, `check_integrity`); `--migrate-storage` | I `schema_v3_to_v4_migration_is_in_place_and_preserves_chain_data`; `schema_v2_database_requires_explicit_migration_which_archives_and_resets_chain`; `schema_v1_database_is_rejected_with_explicit_migration_error`; `reorg_rebuilds_canonical_state_and_rolls_back_invalid_chain`; `extended_integrity_detects_corrupted_commitment_range_proof_and_key_image` | Implemented/tested; v2 archive requires fresh sync; no fault injection at commit boundary |
| 11 | Property, fuzz and load tests pass; results documented | Property suites; per-module proptests including `v7_net_properties`/`v7_wallet_properties`; `node/tests/fuzz_corpus.rs`; `fuzz/` incl. batch target; benches; `docs/PERFORMANCE.md`, `docs/bench/` | P tests in §2, §3 and §5; F `fuzz_corpus_replay_and_deterministic_mutation`; batch fuzz target; B release runs; CI feature matrix | Tests present; CI-only campaigns not asserted here; load evidence is single-host v0.6.0 (carried forward) |
| 12 | Audit package: specification, threat model, invariants, traceability, limitations | `docs/{ARCHITECTURE,SPEC,THREAT_MODEL,INVARIANTS,TRACEABILITY,MIGRATION,TESTNET,PERFORMANCE,RPC,AUDIT_PACKAGE,AUDIT_REPORT,FORMAL_VERIFICATION,BUG_BOUNTY,PROTOCOL_FREEZE,TESTNET}.md`, `docs/bench/`, `fuzz/README.md` | M by reviewer; this matrix; `scripts/check_docs.py`; audit-package checklist | Package assembled for review; **external audit not commissioned** |
| 13 | All unit/integration tests pass; CI green | CI workflows and local commands in §7 | CI jobs: default tests, feature matrix, fmt, clippy, fuzz corpus, coverage/mutation gates, `v7_depth`, `formal` | Local v0.7 workspace run recorded in TEST_PLAN §7; CI-only gates not asserted here; see §8 |

## 5. v0.6 invariant traceability (INV-17 through INV-28; carried forward)

Each row names the threat-model analysis, the invariant proof sketch, and at
least one positive test. Negative/boundary tests are listed where they exist;
a missing negative test is stated rather than implied.

| ID | THREAT_MODEL section | INVARIANTS sketch | Positive test(s) | Negative / boundary test(s) |
|---|---|---|---|---|
| INV-17 | §4.3 (fresh/old-decoy analysis, calibration) | §2.4, §2.9 | `wallet_driven_calibrated_decoy_chi_square_100k_samples`; `calibrated_decoy_ages_match_actual_gamma_output_distribution_100k`; `calibrated_policy_respects_temporal_window_and_jitter`; `wallet_decoys_respect_age_exclusion_and_exist_in_chain_state` | `prop_immature_and_future_outputs_have_zero_weight`; `prop_selection_never_returns_real_inputs`; `prop_selection_fails_when_pool_is_too_small`; no dedicated test for the unbounded fallback |
| INV-18 | §4.2, §4.3 | §2.10 | `ring_size_constants_cover_default_min_max_and_offered_sizes`; `wallet_builds_valid_transactions_for_ring_sizes_8_16_and_32`; `wallet_degrades_ring_on_a_small_chain_but_never_below_eight` | `fixture_transaction_is_valid_and_ring_policy_edges_are_rejected`; `oversized_ring_is_rejected_by_single_and_batch_verifiers`; `prop_clsag_policy_boundaries` |
| INV-19 | §4.2 | §2.10 | `clsag_batch_matches_single_verification_for_rings_8_16_and_32`; `range_batch_matches_single_verification_for_valid_and_tampered_proofs`; `prop_batch_equals_all_singles_for_clsag`; `prop_batch_equals_all_singles_for_range_proofs` | Tampered signature/key-image/commitment/proof assertions in those tests; `clsag_batch_accepts_mixed_ring_sizes_and_reports_lowest_failure`; batch fuzz target |
| INV-20 | §4.3, §4.9 | §2.11 | `one_time_subaddresses_are_distinct_and_reject_reuse`; `one_time_subaddresses_have_no_shared_linkability_tag`; `one_time_subaddress_public_keys_pass_uniformity_chi_square` | Reuse/allocated-index/main-address assertions in those tests; main-only watch case in `watch_only_wallet_scans_subaddresses_and_cannot_spend` |
| INV-21 | §4.9 | §2.11 | `watch_only_wallet_scans_subaddresses_and_cannot_spend`; `watch_only_rpc_scans_balances_multi_address_and_refuses_spend` | Wrong/foreign view key, tampered range proof, `watchonlysend` refusal, missing-wallet and after-restart absence assertions in those tests |
| INV-22 | §4.15 | §2.12 | `rbf_replaces_identical_inputs_only_with_strictly_higher_fee_tier` | Equal/lower tiers and non-identical input sets in that test; `rbf_rejects_conflicting_input_sets`; `rbf_replacement_failure_leaves_original_intact` |
| INV-23 | §4.13, §4.15 | §2.12 | `mempool_snapshot_roundtrip_preserves_order_counters_and_file_format`; `mempool_restore_drops_expired_and_now_conflicting_transactions`; `mempool_snapshot_restore_drops_invalid_entries_and_keeps_counters` | Corrupt file, wrong version, expired, now-mined, tampered and corrupt SQLite blob assertions; `mempool_survives_restart_and_recovers_from_expired_or_corrupt_snapshot` |
| INV-24 | §4.14 | §2.13 | `rate_limit_drops_connection_penalizes_score_and_eventually_bans`; `disabled_rate_limit_allows_bursts`; `operator_ban_is_enforced_and_scores_can_be_persisted_and_reloaded`; `peer_bans_and_scores_persist_across_restart` | Banned-inbound refusal, score threshold, bounded events and expiry in those tests; `scoring_events_are_bounded_and_expire_after_ban_window` |
| INV-25 | §4.7 | §2.14 | `partitioned_nodes_heal_to_the_heaviest_chain_and_resume_sync`; `headers_first_validates_before_requesting_bodies` | Deep-reorg halt in `deep_reorg_halts_and_shallow_reorg_succeeds`; no 13+-block partition-healing test |
| INV-26 | §4.12 | §2.15 | `spv_syncs_headers_fetches_proof_and_recognizes_confidential_output` | Tampered range proof/txid/root and foreign-wallet assertions; `rejects_tampered_branch_index_or_count` |
| INV-27 | §4.12 | §2.15 | `spv_syncs_headers_fetches_proof_and_recognizes_confidential_output` | No dedicated pipelining under-delivery/invalid-batch test; header-validation predicate is exercised through the sync test |
| INV-28 | §4.13 | §2.16 | `schema_v3_to_v4_migration_is_in_place_and_preserves_chain_data` | Direct-open refusal and second-migration refusal in that test; `schema_v1_database_is_rejected_with_explicit_migration_error`; v2 path in `schema_v2_database_requires_explicit_migration_which_archives_and_resets_chain` |

### 5.1 v0.7 invariant traceability (INV-29 through INV-36)

| ID | THREAT_MODEL section | INVARIANTS sketch | Positive test(s) | Negative / boundary test(s) |
|---|---|---|---|---|
| INV-29 | §4.15, §9.1 | §6 (v0.7 update) | `rbf_byte_capacity_eviction_failure_keeps_original_and_mapping` | Capacity-failure assertions keep original and mapping; equal/lower-tier and conflicting-input tests carried from v0.6 |
| INV-30 | §4.15, §9.1 | §6 (v0.7 update) | `rbf_history_is_bounded_on_snapshot_restore_and_load`; `mempool_snapshot_load_rejects_wrong_version_and_bounds_rbf_history` | Over-cap history is trimmed to exactly `MAX_RBF_HISTORY = 1024` on every path |
| INV-31 | §4.15, §9.1 | §6 (v0.7 update) | `rbf_history_is_bounded_on_snapshot_restore_and_load`; `snapshot_version_is_enforced_on_load_restore_and_from_snapshot` | Wrong/unknown snapshot version rejected without mutating live state in memory, file and SQLite paths; JSON `replaced_by` round-trips as hex strings |
| INV-32 | §4.10, §9.1 | §6 (v0.7 update) | `batch_items_are_capped_and_charged_against_the_rate_limit`; `mtls_is_required_for_admin_methods_only`; `jsonrpc_single_batch_and_errors`; `rate_limit_returns_429_with_retry_after_and_health_bypasses_it` | 65-item batch rejected; batch over-limit charges every item; 65th connection refused; stalled request/TLS read timed out with HTTP 408; admin method without mTLS refused |
| INV-33 | §4.14, §9.1 | §6 (v0.7 update) | `frame_reader_never_preallocates_from_an_untrusted_length`; `frame_reader_releases_a_large_buffer_after_decoding`; `version_listen_addr_length_and_format_are_enforced`; `host_port_and_onion_validation`; `v7_net_properties` | `prop_version_listen_addr_over_limit_is_rejected`; `prop_gossip_rejects_hostnames_without_resolution`; `prop_gossip_rejects_malformed_onion_even_when_allowed`; `prop_frame_reader_rejects_invalid_length_prefixes_without_growing_buffer`; `frame_bound_probe` |
| INV-34 | §4.12, §9.1 | §6 (v0.7 update) | `spv_syncs_headers_fetches_proof_and_recognizes_confidential_output` | `spv_header_rejects_timestamp_beyond_future_drift_bound`; `spv_validation_rejects_duplicate_ring_outpoints_without_a_utxo_set`; tampered txid/root/branch/index/count assertions; SPV still does not verify CLSAG/rings/forks |
| INV-35 | §4.17, §9.1 | §6 (v0.7 update) | `kostacon-testnet` faucet/explorer/health/config tests (see §2 row 8); Docker rehearsal in `TESTNET.md` | `failed_send_rolls_back_the_reservation`; `corrupt_state_fails_closed`; `address_balance_is_explicitly_unsupported`; `halted_node_is_unhealthy_even_if_http_200`; compiled-in hostnames are reserved and not verified live |
| INV-36 | §4.16, §9.1 | §6 (v0.7 update) | `unaudited_default_is_never_reported_as_audited`; `formal_register_is_complete_and_honest_about_not_run_proofs`; `scope_pins_frozen_versions_from_the_crates` | `open_critical_or_high_finding_blocks_the_audited_claim`; `fixed_high_finding_needs_a_regression_test`; `formal_register_rejects_duplicate_obligation_ids`; frozen versions require hard fork + CHANGELOG |

## 6. Retained invariant traceability (INV-1 through INV-16)

The v0.4 positive/negative matrix is retained with v0.6 updates. Tests are
Rust function names; some are unit tests inside the named source files.

| ID | Positive test(s) | Negative / boundary test(s) |
|---|---|---|
| INV-1 | `logarithmic_range_proof_accepts_boundaries_and_is_compact`; `prop_bulletproof_accepts_boundaries_and_rejects_shifted_value` | `tampering_wrong_commitment_and_replay_against_shifted_commitment_fail`; `prop_bulletproof_rejects_every_component_tamper`; `forged_range_proof_fee_tier_and_balance_are_rejected` |
| INV-2 | `prop_pedersen_additive_homomorphism`; `prop_pedersen_hiding_and_generator_separation`; `differential_pedersen_and_schnorr_match_direct_group_equations`; `scan_balance_and_private_transaction_to_subaddress_validate` | `forged_range_proof_fee_tier_and_balance_are_rejected`; `double_spend_in_mempool_and_tampered_amount_are_rejected` |
| INV-3 | `coinbase_proof_binds_height_subsidy_and_pubkey`; `prop_coinbase_schnorr_binds_height_subsidy_key_and_proof`; `embedded_genesis_is_valid_and_stable` | `block_with_extra_coinbase_or_bad_merkle_root_is_rejected`; height/subsidy/key tamper assertions in the coinbase test |
| INV-4 | `key_image_is_deterministic_and_rerandomized_input_does_not_change_it`; `prop_key_image_deterministic_linkable_and_key_bound` | `second_transaction_spending_the_same_output_is_rejected_by_mempool`; `double_spend_in_mempool_and_tampered_amount_are_rejected`; `signer_must_know_real_spend_key_and_commitment_delta` |
| INV-5 | `valid_clsag_verifies_for_default_and_configured_ring_sizes`; `prop_clsag_valid_for_rings_8_to_16` (range now to 32); `differential_clsag_matches_reference_on_valid_and_tampered_signatures` | `tampering_with_response_or_ring_is_rejected`; `prop_clsag_rejects_noncanonical_scalar_and_identity_points`; `fixture_transaction_is_valid_and_ring_policy_edges_are_rejected`; `oversized_ring_is_rejected_by_single_and_batch_verifiers`; `prop_clsag_policy_boundaries` |
| INV-6 | `select_decoys_empirical_distribution_matches_gamma`; `gamma_sampler_ks_test_against_gamma_cdf_with_twenty_thousand_samples`; `sampled_decoy_age_chi_square_against_truncated_gamma_cdf`; `prop_selection_returns_requested_count_without_replacement`; `wallet_decoys_respect_age_exclusion_and_exist_in_chain_state` | `prop_immature_and_future_outputs_have_zero_weight`; `prop_selection_never_returns_real_inputs`; `prop_selection_fails_when_pool_is_too_small`; `old_mature_decoy_weights_do_not_underflow_to_zero` |
| INV-7 | `configurable_ring_size_and_higher_fee_tier`; `prop_clsag_valid_for_rings_8_to_16` (fee-bearing fixture path) | `forged_range_proof_fee_tier_and_balance_are_rejected` |
| INV-8 | `dandelion_stem_chain_then_fluff_hides_origin`; `dandelion_epochs_rotate_by_blocks_and_use_epoch_stem_peers` | `per_hop_fluff_probability_one_hundred_always_fluffs_and_zero_never_does`; origin/observer assertions in the 5-node test |
| INV-9 | `deep_reorg_halts_and_shallow_reorg_succeeds`; `finality_halt_survives_restart_and_needs_confirmed_reset`; `finality_halt_is_persisted_in_its_table_and_survives_reopen` | Wrong reset phrase, refused import/mining and health/ready assertions in those tests; deep-reorg refusal |
| INV-10 | `persists_blocks_canonical_outputs_key_images_and_pouw_root_across_reopen`; `reorg_rebuilds_canonical_state_and_rolls_back_invalid_chain` | `extended_integrity_detects_corrupted_commitment_range_proof_and_key_image`; `storage_v3_mutated_block_rows_are_rejected_without_panicking`; `mock_storage_roundtrips_blocks_finality_and_injected_failures` |
| INV-11 | `pouw_matmul_is_a_valid_ring_product`; `prop_pouw_matmul_is_distributive`; `prop_pouw_matmul_matches_independent_wide_reference`; `shared_engine_contract_pow_and_pouw`; v0.6 matmul differential tests | `pouw_verify_detects_tampering_of_every_bound_field`; `prop_pouw_verify_binds_every_static_header_field`; `pouw_engine_mines_verifies_and_rejects_tampered_headers`; `matmul_rejects_wrong_dimensions` |
| INV-12 | `mnemonic_restore_and_argon2id_encrypted_wallet`; `subaddress_payment_seed_restore_and_encrypted_wallet_restart`; `wallet_rpc_export_import_seed_history_and_subaddresses_roundtrip` | `default_argon2id_parameters_are_strong_and_enforced`; `legacy_v2_pbkdf2_wallet_is_readable_and_upgrades`; `assert_no_private_keys` |
| INV-13 | `spv_syncs_headers_fetches_proof_and_recognizes_confidential_output`; `prop_merkle_root_depends_on_every_leaf_and_is_deterministic` | Tampered proof/txid/root/foreign-wallet assertions in the SPV integration test; `rejects_tampered_branch_index_or_count` |
| INV-14 | `embedded_genesis_is_valid_and_stable`; `schema_v2_database_requires_explicit_migration_which_archives_and_resets_chain`; `schema_v3_to_v4_migration_is_in_place_and_preserves_chain_data` | `schema_v1_database_is_rejected_with_explicit_migration_error`; `handshake_rejects_wrong_chain_id_and_protocol_version`; `reject_old_tx_version`; `reject_old_block_version`; `rpc_v2_auth_versioning_diagnostics_metrics_and_ring_size` |
| INV-15 | `cover_traffic_emits_a_consensus_valid_self_transfer_without_autostart` (feature); `cover_traffic_is_indistinguishable_from_wallet_self_transfer` (feature) | `cover_traffic_is_unavailable_without_the_feature`; reserve/finality-halt assertions in the feature test |
| INV-16 | `wallet_rpc_export_import_seed_history_and_subaddresses_roundtrip`; `finality_halt_survives_restart_and_needs_confirmed_reset` | Wrong-password/wrong-phrase assertions in those tests; `every_registered_rpc_method_handles_empty_and_malformed_params` |

## 7. Verification commands

These are the commands a reviewer should run; they are listed as intended
evidence. Commands use the offline lockfile.
Feature suites require the named feature.

Focused v0.7 suites:

~~~powershell
cargo test --offline --locked -p kostacon-audit
cargo test --offline --locked -p kostacon-testnet
cargo test --offline --locked -p kostacon-core --test v7_mempool_hardening
cargo test --offline --locked -p kostacon-net --test frame_bound_probe
cargo test --offline --locked -p kostacon-net --test v7_net_properties
cargo test --offline --locked -p kostacon-wallet --test v7_wallet_properties
cargo test --offline --locked -p kostacon-storage --test sqlite
cargo test --offline --locked -p kostacon-spv --test integration
cargo test --offline --locked -p kostacon-rpc
~~~

Focused v0.6 suites (carried forward):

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

Default and feature suites:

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
~~~

Deterministic fuzz corpus and optional fuzz target:

~~~powershell
cargo test --offline --locked -p kostacon-node --test fuzz_corpus -- --nocapture
# fuzz/ is a separate cargo-fuzz workspace; the v0.6 batch target needs
# libfuzzer-sys/network and is not part of the default offline workspace build.
~~~

The coverage/mutation/fuzz/formal gates and their procedures remain in
`docs/TEST_PLAN.md` §2 and the workflow files; they require external cargo
tools and CI artifacts. A completed green run of those gates is not claimed
by this matrix.

## 8. Evidence status, retained quality gates and known gaps

**What is verified here.** All test names in this document were checked
against the checked-in Rust sources; the v0.6 and v0.7 test files exist and
are referenced by the named modules. The feature list has been updated for
v0.7.0: internal findings AUD-001..AUD-008 with regression tests, RPC/mempool/
net/SPV hardening, audit/formal/freeze registers, testnet operator binaries and
new property suites. This document does **not** assert CI-only coverage
percentages, mutation scores, fuzz-campaign runs or Kani results; those are CI
artifacts or explicitly `NotRun`. Local `cargo test` evidence from the v0.7.0
working tree is recorded in `docs/TEST_PLAN.md` §7.

**Quality gates (v0.7.0 definitions).**

| Area | Gate | Evidence source | v0.7 status |
|---|---|---|---|
| Workspace line / branch / function coverage | 92% / 88% / 96% | `scripts/check_coverage.py`, CI `coverage` job | CI-defined; not asserted here |
| `kostacon-crypto` line / branch coverage | 96% / 92% | crypto-only CI run | CI-defined; not asserted here |
| Crypto and core/consensus mutation score | >= 85% | `scripts/check_mutants.py`, nightly `mutation` job | CI-defined; not asserted here |
| Property tests | >= 20 per module family | property suites in §2/§3/§5; `v7_net_properties`; `v7_wallet_properties` | crypto 20, core 24, wallet 23, net 22 in working tree; vitest/rust property suites present |
| Fuzz campaign | 0 crashes, 4 h (14,400 s), ≥1,000 generated inputs per target, 8 targets including `batch` | nightly cargo-fuzz matrix (`.github/workflows/nightly.yml`) | CI-defined; not executed locally; deterministic corpus tests exist |
| Differential agreement | 100% | `crypto/tests/differential.rs`; batch and matmul differential tests | Tests exist; exact agreement required by assertions |
| Formal verification | 4 Kani harnesses (`NotRun`), 4 test-backed hypotheses (`HypothesisPassed`), Prusti non-applicability documented, 0 proven | `kostacon-audit` register; `FORMAL_VERIFICATION.md`; CI `formal` job | CI-defined; not executed locally; honesty gate tested |
| Load | <= 10 min per scenario | release `bench`, CI load | v0.6.0 single-host results in `PERFORMANCE.md` carried forward; no new v0.7 campaign |

**Known gaps and explicit non-claims (v0.7.0).**

* **No external audit** was commissioned or completed; the audit package is a
  review-readiness artifact (`AuditStatus::NotCommissioned`). AUD-001..AUD-008
  are internal-review findings, not auditor findings. No machine-checked proof
  (0 proven; Kani NotRun; Prusti non-applicability documented).
* Decoy calibration is tested against synthetic **output-age supply**, not
  observed real-spend ages. Fresh-decoy and old-decoy exposure is quantified
  in `docs/THREAT_MODEL.md` §4.3 but not measured on a live economy. The
  temporal-cap fallback and the interaction with oldest-first input selection
  have no dedicated end-to-end privacy test.
* Watch-only `address_index` is the watched-entry position, not a recovered
  derivation index; watch-only state is not persisted across restart. There
  is no hardware-wallet implementation; the design-only interface plan is
  `docs/HARDWARE_WALLET.md`.
* SPV pipelining has no dedicated test for under-delivery after prefetch or
  an invalid header in a prefetched batch; SPV still does not verify CLSAG,
  ring existence/maturity, cross-transaction key images or fork following.
* Partition healing is tested for an 18-vs-2 fork; a losing branch deeper
  than 12 blocks halts (INV-9) and has no automatic-healing test.
* Mempool persistence/crash tests cover expiry, mined/conflicting entries,
  tampering and a corrupt SQLite blob, but not a crash injected between
  in-memory mutation, chain commit and snapshot commit. Power-loss durability
  with SQLite `synchronous = NORMAL` is not measured.
* Peer scoring is address-keyed (the address string includes the source
  port), inbound has no per-IP cap, the rate limit counts messages rather
  than bytes, and the peer-score table has no documented eviction. Bans are
  effectively sticky for an address string after expiry; there is no unban
  RPC.
* The v0.5 wallet-core/CLI/TUI/GUI frontends and devnet tooling were added
  under their own release scope; their tests are not counted as protocol
  evidence. The v0.7.0 faucet/explorer/health binaries are off-chain operator
  tools with their own trust boundaries and are not consensus evidence.
* Compiled-in public testnet defaults (`seed1/2/3.testnet.kostacon.org:18080`,
  `seed.testnet.kostacon.org:18080`) are **reserved hostnames, not verified
  live services**; no public testnet hosting, faucet funds or explorer uptime
  is claimed. Docker rehearsals are local/CI-defined, not asserted here.
* No new assets, contracts or VM are part of v0.7.0. The v0.7.x protocol
  surface is frozen; any change requires an explicit hard fork plus CHANGELOG
  entry (`docs/PROTOCOL_FREEZE.md`).

A v0.8.0+ mainnet gate would require the external audit (not commissioned for
v0.7.0), completed coverage/mutation/fuzz/formal artifacts, empirical decoy
calibration and the other items in `docs/THREAT_MODEL.md` §8; none is claimed
here.

