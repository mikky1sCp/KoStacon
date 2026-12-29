# KoStacon v0.4.0 — Requirements-to-Implementation-and-Test Traceability

> **v0.4.0 note.** The protocol and API remain v0.3.0. Sections 1–3 retain the
> v0.3.0 requirement matrix; section 4 adds the v0.4.0 positive/negative
> invariant matrix, and section 5 lists the new test infrastructure and
> quality gates. Numeric coverage/mutation/fuzz results are CI artifacts, not
> local claims; see [TEST_PLAN.md](TEST_PLAN.md) §2.

This matrix maps the v0.3.0 release requirements and acceptance criteria to
source boundaries and the tests that exercise them. Test names are Rust test
function names; feature-gated tests need the named cargo feature. The full
default suite plus feature suites is run by `.github/workflows/ci.yml`.

Legend: **U** = unit test, **P** = property-based test (proptest),
**I** = integration test over sockets/files/threads, **F** = deterministic
fuzz/corpus replay/mutation, **M** = manual/documentation check, **B** =
benchmark measurement.

## 1. Acceptance criteria

| # | Acceptance criterion | Implementation | Tests / evidence | Status |
|---|----------------------|----------------|------------------|--------|
| 1 | Gamma-distributed probabilistic decoy selection with statistical tests | `kostacon-wallet/src/decoy.rs` (`gamma_pdf`, `sample_gamma`, `select_decoys`, `decoy_weight`); called by `Wallet::build_transaction` | U/P `decoy::tests::gamma_pdf_has_mode_near_k_minus_one_and_matches_ln_gamma`, `gamma_sampler_matches_mean_and_variance`, `select_decoys_empirical_distribution_matches_gamma`, `sampled_decoy_age_respects_minimum_and_distribution`, `select_decoys_excludes_real_inputs_and_is_unique`, `decoy_selection_property_never_overlaps_real_inputs`; U `decoy_age_and_real_input_exclusion_in_built_transactions` | Implemented, tested; heuristic not a proof |
| 2 | CLSAG, Bulletproofs, Pedersen, stealth, subaddresses reviewed and property-tested | `kostacon-crypto/src/{ring,range,commitment,stealth,keys}.rs`; `core/src/validation.rs`; corrected docs/comments | P `properties::{clsag_verifies_for_random_rings_indices_and_messages, bulletproofs_accept_every_value_and_reject_shifted_or_tampered, pedersen_homomorphism_and_binding, address_and_subaddress_roundtrip, stealth_outputs_are_recoverable_by_main_and_subaddresses, key_image_is_deterministic_and_bound_to_key}`; U `ring::tests::*`, `range::tests::*`, `keys::tests::*`, `stealth::tests::*`, `commitment::tests::*`; I `two_nodes_sync_mine_private_tx_double_spend_range_proof_restart_and_rpc_privacy`; `docs/INVARIANTS.md` | Implemented/tested; **no external audit**, manually reviewed |
| 3 | Dandelion++ epochs and p_fluff, cover traffic behind feature, 5+ node origin test | `kostacon-net/src/network.rs` (`EpochState`, `rotate_if_needed`, `pick_stem_forward`, `relay_transaction`); `kostacon-node/src/service.rs` (`handle_stem`, `handle_fluff`, `emit_cover_traffic`); `main.rs` flags | I `v2_features::dandelion_stem_chain_then_fluff_hides_origin` (5 nodes; A origin never receives stem; E only fluff); U `kostacon-net/tests/network.rs::{dandelion_epochs_rotate_by_blocks_and_use_epoch_stem_peers, per_hop_fluff_probability_one_hundred_always_fluffs_and_zero_never_does, default_config_disables_cover_traffic_and_uses_tcp}`; `v2_features::cover_traffic_is_unavailable_without_the_feature` (default), `cover_traffic_emits_a_consensus_valid_self_transfer_without_autostart` (`--features cover_traffic`) | Implemented/tested; probabilistic anonymity, see threat model |
| 4 | Tor transport with feature and two-node/mock-SOCKS5 test | `kostacon-net/src/transport.rs` (`Transport`, `TcpTransport`, `TorTransport`, SOCKS5 module, `testing::MockSocks5`); `network.rs::build_transport`; `main.rs --transport tor` | U `transport::tests::{host_port_and_onion_validation, tcp_transport_refuses_onion_addresses_with_explicit_error, tor_transport_dials_onion_through_socks5_and_reports_failures, tcp_transport_binds_and_dials_a_real_listener}`; I `kostacon-net/tests/network.rs::tor_transport_bootstraps_and_connects_to_onion_seed_through_mock_socks5` (two real `Network`s via mock proxy; also `Network::start` with `TransportChoice::Tor`); real Tor not required in CI | Implemented/tested with mock Tor; external Tor SOCKS5, no embedded arti |
| 5 | Real matmul PoUW engine end-to-end: mining, validation, difficulty; two-node scenario | `kostacon-core/src/consensus.rs` (`pouw` module, `PouwEngine`, cost-aware LWMA); `params.rs`; `node/src/service.rs::select_engine`; `main.rs --consensus`; `core/src/validation.rs` | U/P core `pouw_matmul_is_a_valid_ring_product`, `prop_pouw_matmul_matches_independent_wide_reference`, `shared_engine_contract_pow_and_pouw`, `pouw_verify_detects_tampering_of_every_bound_field`, `pouw_lwma_is_cost_aware_and_clamped`, `mines_a_header_below_target`, `lwma_rises_on_fast_blocks_and_falls_on_slow_blocks`; I `pouw_feature::{pouw_engine_mines_verifies_and_rejects_tampered_headers, select_engine_returns_real_pouw_engine, two_pouw_nodes_mine_validate_and_sync_over_tcp}` (`--no-default-features --features pouw` and with default pow); `service::tests::deep_reorg_*` | Implemented/tested; PoUW is not Pearl-compatible/ML-useful, testnet params |
| 6 | Wallet encrypted by default; seed restore; export/import | `kostacon-wallet/src/lib.rs` (Argon2id/AES-GCM, v3 envelope, BIP39 restore, history, export/import); `node/src/main.rs` password policy; `node/src/rpc_backend.rs` wallet RPCs; `service.rs` | U `wallet::tests::{mnemonic_restore_and_argon2id_encrypted_wallet, legacy_v2_pbkdf2_wallet_is_readable_and_upgrades, default_argon2id_parameters_are_strong_and_enforced, restore_from_height_skips_older_blocks_and_history_exports, ...}`; I `v2_features::{subaddress_payment_seed_restore_and_encrypted_wallet_restart, wallet_rpc_export_import_seed_history_and_subaddresses_roundtrip, rpc_v2_auth_versioning_diagnostics_metrics_and_ring_size}`; daemon policy is code-reviewed (see `docs/TESTNET.md` §1) | Implemented/tested; direct writes, memory secrets residual |
| 7 | Persistent finality halt, integration with restart | `service.rs::{import_block_locked, open_with_wallet_password, reset_finality_halt}`; `rpc_backend.rs handle_resetfinalityhalt/getfinalityhalt`; `kostacon-storage` `finality_halt` table/meta | U/I `service::tests::{deep_reorg_halts_and_shallow_reorg_succeeds, finality_halt_survives_restart_and_needs_confirmed_reset}` (restart, 503 health/ready, metrics, refused import/mine, wrong/correct reset, reset persisted); `sqlite::tests::finality_halt_is_persisted_in_its_table_and_survives_reopen` | Implemented/tested |
| 8 | SPV client syncs headers and recognizes outputs; integration with full node | `kostacon-spv/src/lib.rs`; node `transaction_proof`/`GetTxProof` handling; `kostacon-spv/tests/integration.rs`; `examples/spv_sync.rs` | I `spv/tests/integration.rs::spv_syncs_headers_fetches_proof_and_recognizes_confidential_output` (real `NodeService`+`Network`+SQLite; header-only sync, proof, view scan, foreign wallet/tamper rejection, unknown txid); U Merkle/proof tests; F `txproof_some/none` frames | Implemented/tested for SHA-256 full node; documented SPV limits (no CLSAG/UTXO/fork following) |
| 9 | RPC TLS, rate limiting, expanded Prometheus metrics | `kostacon-rpc/src/lib.rs` (TLS/mTLS, token bucket, endpoints, helpers); `rpc_backend.rs` metrics/health/ready; `main.rs` CLI validation | U `kostacon-rpc` tests: `jsonrpc_single_batch_and_errors`, `api_version_header_health_ready_and_metrics`, `bearer_auth_protects_rpc_metrics_and_ready_but_not_health`, `rate_limit_returns_429_with_retry_after_and_health_bypasses_it`, `rate_limit_can_be_disabled`, `tls_listener_serves_https_and_refuses_plaintext`, `mtls_is_required_for_admin_methods_only`, `tls_config_validation_errors_are_explicit`; I `tls_integration::node_rpc_over_tls_with_admin_mtls_end_to_end`; `v2_features::rpc_v2_*` asserts API 3, `/health`, `/ready`, metrics, no secrets | Implemented/tested |
| 10 | Schema v3 with v2 migration and extended `check_integrity` | `kostacon-storage/src/lib.rs` (V3 schema, `migrate_v2_to_v3`, `check_integrity`, decoy indexes); `--migrate-storage`; `docs/MIGRATION.md` | I `sqlite::tests::{schema_v1_database_is_rejected_with_explicit_migration_error, schema_v2_database_requires_explicit_migration_which_archives_and_resets_chain, reorg_rebuilds_canonical_state_and_rolls_back_invalid_chain, persists_blocks_canonical_outputs_key_images_and_pouw_root_across_reopen, extended_integrity_detects_corrupted_commitment_range_proof_and_key_image, decoy_candidates_respect_min_age_and_unlock_rules_using_the_v3_index, finality_halt_is_persisted_in_its_table_and_survives_reopen}` | Implemented/tested; migration archives old chain, requires v3 resync |
| 11 | Property, fuzz, load tests pass; results documented | `properties.rs`; per-module proptests; `kostacon-node/tests/fuzz_corpus.rs`, `fuzz/`; `examples/bench.rs`; `docs/PERFORMANCE.md`, `docs/bench/` | P tests listed in §2; F `fuzz_corpus_replay_and_deterministic_mutation`; B release runs in `docs/bench/`; CI feature matrix; see `docs/PERFORMANCE.md` for measured numbers | P/F run offline; B documented single-machine, no production claim |
| 12 | Audit package: specification, threat model, formal invariants, traceability | `docs/{ARCHITECTURE,SPEC,THREAT_MODEL,INVARIANTS,TRACEABILITY,MIGRATION,TESTNET,PERFORMANCE,RPC,AUDIT_PACKAGE}.md`, `docs/bench/*`, `fuzz/README.md` | M by reviewer; this traceability matrix; `docs/AUDIT_PACKAGE.md` checklist | Package complete for review; external audit not performed |
| 13 | All unit/integration tests pass; CI green | CI `.github/workflows/ci.yml`; local default and feature suites | Local commands in §3; CI jobs: default check/test + release build, feature matrix (pow/pouw/tor/tls/cover), fmt, clippy, fuzz corpus (see CI file) | Default suite green locally; CI workflow updated (remote run not available in this offline workspace) |

## 2. Requirement-level detail

### 1. Cryptography

| Requirement | Implementation | Tests |
|-------------|----------------|-------|
| 1.1 Gamma decoy, mature >= 10, excludes real inputs, statistical tests | `wallet/src/decoy.rs`, `wallet/src/lib.rs::build_transaction`, `core/src/params.rs::{DECOY_GAMMA_K,DECOY_GAMMA_THETA,DECOY_MIN_AGE_BLOCKS}` | Decoy tests listed in §1 row 1; wallet integration test builds transactions and checks age/exclusion; property test excludes real inputs |
| 1.2 CLSAG spec revision, property-based sign/verify random rings/messages | `crypto/src/ring.rs`; docs correction | `properties::clsag_verifies_for_random_rings_indices_and_messages`, `ring::tests::*` (valid sizes, wrong message/image/commitment, responder tampering, key-image determinism, signer knowledge) |
| 1.3 Bulletproofs revision, property tests for valid/invalid range/balance | `crypto/src/range.rs` (single-value IPA) | `properties::bulletproofs_accept_every_value_and_reject_shifted_or_tampered`, `range::tests::{logarithmic_range_proof_accepts_boundaries_and_is_compact, tampering_wrong_commitment_and_replay_against_shifted_commitment_fail, proof_uses_fresh_randomness}`, integration bad output/fee proofs |
| 1.4 Pedersen generator H, homomorphism, no balance forgery | `crypto/src/commitment.rs`, `crypto/src/hash.rs` (`generator_h` hash-to-point), validation balance equation | `commitment::tests::homomorphic_and_binding_sanity`, `properties::pedersen_homomorphism_and_binding`, integration tampered amount/balance, `docs/INVARIANTS.md` §2.1 |
| 1.5 Key images linkability, no reuse, chain/mempool checks | `crypto/src/ring.rs::compute_key_image`; `core/src/validation.rs`, `mempool.rs`, `state.rs`; storage `key_images` | `properties::key_image_is_deterministic_and_bound_to_key`, `ring::tests::key_image_is_deterministic_and_rerandomized_input_does_not_change_it`, integration double-spend (mempool+block), storage key-image persistence/integrity |
| 1.6 Stealth/subaddress spec revision, property tests recognition/no foreign linkage | `crypto/src/{stealth,keys}.rs`; `wallet/src/lib.rs`; `core` validation | `properties::stealth_outputs_are_recoverable_by_main_and_subaddresses`, `properties::address_and_subaddress_roundtrip`, `stealth::tests::*`, `keys::tests::*`, wallet subaddress scan tests, node `dandelion`/`subaddress_payment...` tests |
| 1.7 Invariants tied to tests | `docs/INVARIANTS.md` register/proof sketches; `docs/TRACEABILITY.md` | Manual cross-reference; tests named in both |

### 2. Dandelion++

| Requirement | Implementation | Tests |
|-------------|----------------|-------|
| 2.1 Epoch stem-graph rebuild | `network.rs::{EpochState, rotate_if_needed, force_epoch_rotation, pick_stem_forward, note_block_height}`; node calls `note_block_height` on mined/imported blocks; default 600 s/300 blocks | `network/tests/network.rs::dandelion_epochs_rotate_by_blocks_and_use_epoch_stem_peers`; config test; Dandelion 5-node integration |
| 2.2 Stem phase with p_fluff per hop, default 0.1, fluff gossip | `DandelionConfig::{fluff_probability_percent, per_hop_fluff_probability_percent}`; `should_fluff_at_hop`, `relay_transaction`, node `handle_stem`/`relay_fluff` | `per_hop_fluff_probability_one_hundred_always_fluffs_and_zero_never_does`, p_fluff=0 in 5-node scenario, default config test |
| 2.3 Cover traffic feature, default off, valid form, no real spend/dummy documented | `service.rs::{COVER_TRAFFIC_RESERVE, COVER_TRAFFIC_AMOUNT, emit_cover_traffic, start_cover_traffic}`; `main.rs` `--cover-traffic`; threat model §4.5 | `v2_features::cover_traffic_is_unavailable_without_the_feature`, `cover_traffic_emits_a_consensus_valid_self_transfer_without_autostart` (feature-enabled) |
| 2.4 Aggregate-only logs, no source logging | `network.rs::log_aggregate_summary` (peer counts/epoch/stem/fluff/rejects only); node per-tx logs contain no peer id/source | Code review; summary format; service tests assert counters not logs. Residual: mempool logs truncated txids, RPC getnewaddress logs addresses |
| 2.5 Five+ node test origin privacy and epoch rebuild | `kostacon-node/tests/v2_features.rs` Dandelion test; `network/tests/network.rs` epoch/p_fluff tests | 5-node `dandelion_stem_chain_then_fluff_hides_origin`, epoch rotation test |

### 3. Tor

| Requirement | Implementation | Tests |
|-------------|----------------|-------|
| 3.1 Transport abstraction, TcpTransport default, TorTransport feature `tor` | `net/src/transport.rs`; `Network::start` builds selected transport; node `--transport`/`--tor-proxy` | `transport::tests::{tcp_transport_binds_and_dials_a_real_listener, tor_transport_dials_onion_through_socks5_and_reports_failures}`, `tcp_transport_refuses_onion_addresses_with_explicit_error` |
| 3.2 Onion addressing and `.onion` seed bootstrap | `is_onion_host`/`is_onion_addr`/`is_valid_peer_addr`; Tor SOCKS5 ATYP=domain; `NetworkConfig.seed_peers` accepts onions when transport supports | `network/tests/network.rs::tor_transport_bootstraps_and_connects_to_onion_seed_through_mock_socks5`; `transport` host/onion validation test |
| 3.3 Document attacks covered/remaining | `docs/THREAT_MODEL.md` §4.5/§4.8; `docs/SPEC.md` §9 | Manual |
| 3.4 Mock-Tor CI test | `MockSocks5` test support under `tor`; network integration test (two real `Network`s) | `cargo test -p kostacon-net --features tor`; CI matrix |

### 4. PoUW

| Requirement | Implementation | Tests |
|-------------|----------------|-------|
| 4.1 Matmul task, Blake3 target, validation, LWMA-analog | `core/src/consensus.rs` `pouw` module; `core/src/params.rs` PoUW constants; `service.rs::select_engine`; `validate_block` engine check | Core PoUW unit/property/LWMA tests; service validation; engine contract |
| 4.2 Miner solves matmul, performance/resources documented | `PouwEngine::mine` (reuses static seed hash, derive matrices, matmul, root, target); `examples/bench.rs`; `docs/PERFORMANCE.md` | `pouw_feature` mining/node; performance runs in `docs/bench/`; no SIMD/BLAS claim |
| 4.3 Feature flag, default pow, runtime selection, shared tests | `Cargo.toml` features `pow`/`pouw`; `select_engine`; `--consensus`/config; node shared transaction/block validation | `pouw-core` (no default, pouw), `pouw-node` (no default, pouw), `pouw_feature` tests; shared engine contract test; daemon startup selection via service tests; CI matrix |
| 4.4 Unit/integration tests for matmul/validation/difficulty, two-node sync | `consensus.rs` tests; `node/tests/pouw_feature.rs` | listed in §1 row 5 |
| 4.5 Spec parameters/expected resources/difference from Pearl | `docs/SPEC.md` §6.3, `docs/PERFORMANCE.md`, `docs/THREAT_MODEL.md` §4.11 | Manual; benchmark evidence |

### 5. Wallet

| Requirement | Implementation | Tests |
|-------------|----------------|-------|
| 5.1 Default encryption, Argon2id m=64MB,t=3,p=4, AES-256-GCM, `--no-encryption` warns | `wallet/src/lib.rs::{ARGON2_*, derive_key_argon2id, encrypt_json_with_params, decrypt_json, save_encrypted*, load_encrypted}`; `node/src/main.rs` policy; `service::open_*` | Wallet tests listed §1 row 6; node restart/no-password/wrong-password tests; CLI policy code review |
| 5.2 Seed restore incl. start height, subaddresses | `Wallet::from_mnemonic_at`, `restore_height`; `Wallet::scan_blocks_from`; service `wallet_restore_from_mnemonic_at`; RPC `restorewallet` | `mnemonic_restore_and_argon2id_encrypted_wallet`, `restore_from_height_skips_older_blocks_and_history_exports`, node `subaddress_payment_seed_restore_and_encrypted_wallet_restart` |
| 5.3 History CSV/JSON for owner | `Wallet::{history_records, history_csv, history_json}`; service; RPC `gethistory` | `restore_from_height_skips_older_blocks_and_history_exports`; `wallet_rpc_export_import_seed_history_and_subaddresses_roundtrip` |
| 5.4 RPC exportwallet/importwallet/getseed/getsubaddresses | `rpc_backend` handlers; `service::{wallet_export,wallet_import,wallet_reveal_seed,wallet_subaddresses}`; admin list | `wallet_rpc_export_import_seed_history_and_subaddresses_roundtrip`; RPC mTLS admin tests |
| 5.5 Unit tests encryption/decryption, restore, export/import | wallet unit tests + node integration | listed above |

### 6. Finality

| Requirement | Implementation | Tests |
|-------------|----------------|-------|
| 6.1 Persistent halt in SQLite; refuse until confirmed reset | `service.rs::{import_block_locked, open_with_wallet_password, reset_finality_halt, finality_halt}`; `core/src/storage.rs` trait; `storage/src/lib.rs` dedicated table/meta | `service::tests::finality_halt_survives_restart_and_needs_confirmed_reset`, `deep_reorg_halts...`; `sqlite::tests::finality_halt_is_persisted...`; RPC health/ready/metrics assertions |
| 6.2 Recovery procedure documented | `docs/TESTNET.md` §10 | Manual |
| 6.3 Deep reorg + restart test | service + storage tests above | Implemented |

### 7. SPV

| Requirement | Implementation | Tests |
|-------------|----------------|-------|
| 7.1 Header-only sync, `GetTxProof`/`TxProof`, proof fetch | `spv/src/lib.rs`; `net/src/protocol.rs`; `service.rs::transaction_proof`; node `on_peer_message GetTxProof`; `fuzz/corpus/frame/txproof_*.bin` | SPV integration test; protocol unit roundtrip `spv_tx_proof_messages_roundtrip`; fuzz corpus |
| 7.2 SPV wallet view-key scanning with range proofs/commitments | `SPVClient::scan_transaction_view`, `validate_spv_transaction`, `recover_output_view` | SPV integration test (owned output, foreign wallet none, tampered proof/txid/root) |
| 7.3 SPV limitations documented | `spv/src/lib.rs` module docs; `docs/SPEC.md` §10; `docs/THREAT_MODEL.md` §4.12 | Manual |
| 7.4 SPV + full node integration | `kostacon-spv/tests/integration.rs` | Implemented |

### 8. RPC

| Requirement | Implementation | Tests |
|-------------|----------------|-------|
| 8.1 TLS feature + cert config | `kostacon-rpc/src/lib.rs` `TlsConfig`, `build_server_config`, rustls TLS; `node` CLI; `node` `tls_integration` | RPC TLS tests; node TLS I test; CI feature matrix |
| 8.2 bearer + optional mTLS admin | `RpcConfig`, `ADMIN_METHODS`, verifier in `serve_tls_connection`; `Authorization` constant-time; CLI | RPC bearer/mTLS unit tests; `tls_integration` |
| 8.3 Rate limiting | `RateLimiter`, `RateLimitConfig`, HTTP 429/Retry-After, health/ready bypass | RPC rate-limit unit tests; CLI config |
| 8.4 Prometheus metrics expanded | `rpc_backend.rs::metrics_text` (chain, block/last-block time, mempool, peers, headers/blocks, rejected transactions, stem/fluff, epochs, hop fluffs, handshake failures, finality halt, cover traffic, wallet encryption, storage, build info); `service::average_block_time_secs`, `last_block_time_secs`, `tx_rejected_count` | `v2_features::rpc_v2_*` asserts selected metrics; `service::tests::rejected_transaction_counter_is_exposed_in_metrics`; `tls_integration`; unit; manual metric list |
| 8.5 `/health`, `/ready` | `rpc_backend::{health_body, ready_body}`, RPC server endpoints; CLI/README docs | RPC readiness/auth tests; node finality test checks 503/health/ready; `tls_integration` |
| 8.6 Tests TLS config, rate limit, TLS integration | as above | `kostacon-rpc` unit tests; `node/tests/tls_integration.rs` |

### 9. Storage

| Requirement | Implementation | Tests |
|-------------|----------------|-------|
| 9.1 Schema v3 PoUW/finality/decoy indexes | `storage/src/lib.rs` V3 schema (pouw_root, outputs enc_amount/range_proof, finality_halt, unlock/height indexes), `decoy_candidates` | `persists_blocks_*`, `decoy_candidates_*`, `reorg_*`, migration/integrity tests |
| 9.2 v2 migration explicit or explicit refusal | `migrate_v2_to_v3`; `open` refusal; `--migrate-storage`; migration docs | `schema_v2_database_requires_explicit_migration_which_archives_and_resets_chain`, v1 rejection test |
| 9.3 Extended integrity: key images/commitments/range proofs | `check_integrity`; service diagnostics | `extended_integrity_detects_corrupted_commitment_range_proof_and_key_image`; persistence tests |
| 9.4 Unit tests migration/integrity | sqlite tests | listed |

### 10. Testing, quality and audit package

| Requirement | Implementation | Evidence |
|-------------|----------------|----------|
| 10.1 Property tests on CLSAG, Bulletproofs, Pedersen, stealth/subaddress, decoy, matmul | `crypto/tests/properties.rs`, `wallet/src/decoy.rs` tests, `core/src/consensus.rs` cfg(pouw) proptest | See §1/§2; PoUW proptest runs in `pouw` feature suites |
| 10.2 Fuzz P2P new messages (`GetHeaders`, `Headers`, `GetTxProof`, `TxProof`), RPC parser, storage schema v3 | `fuzz/corpus/frame/*` including `getheaders.bin`, `headers.bin`, `gettxproof.bin`, `txproof_some.bin`, `txproof_none.bin`; `fuzz_corpus.rs` mutations; `fuzz/fuzz_targets/*`; storage tests | `fuzz_corpus_replay_and_deterministic_mutation`; `fuzz/README.md`; storage schema tests |
| 10.3 Formal verification/manual proofs | `docs/INVARIANTS.md` manual proof sketches; `#![forbid(unsafe_code)]`; no Kani run (explicit gap) | Manual; see invariant register |
| 10.4 Load tests for pow and pouw (TPS, block cost, CPU/memory), documented | `crates/kostacon-node/examples/bench.rs`; `docs/PERFORMANCE.md`; raw reports `docs/bench/` | Release measurements (3 repeat runs + resource sample) |
| 10.5 CI: build/test/property/fuzz/lint/fmt/feature flags | `.github/workflows/ci.yml` | CI jobs: fmt, clippy, default workspace tests, feature matrix (pouw, tor, tls, cover_traffic), fuzz-corpus |
| 10.6 Audit package: spec, threat model, invariants, traceability, limitations | `docs/AUDIT_PACKAGE.md` index; `docs/SPEC.md`, `docs/THREAT_MODEL.md`, `docs/INVARIANTS.md`, this file, `docs/MIGRATION.md`, `docs/TESTNET.md`, `docs/PERFORMANCE.md`, `docs/ARCHITECTURE.md`, `docs/RPC.md` | Manual review |

### 11. Documentation

| Requirement | Document |
|-------------|----------|
| 11.1 Updated threat model (decoys, stem graph, Tor correlation, PoUW, SPV, cover traffic, TLS, persistent halt, storage) | `docs/THREAT_MODEL.md` |
| 11.2 Protocol spec: structures, crypto, pow/pouw, Dandelion++, SPV | `docs/SPEC.md` |
| 11.3 Migration guide v0.2.0 → v0.3.0 | `docs/MIGRATION.md` |
| 11.4 Testnet runbook/scenarios | `docs/TESTNET.md` |

## 3. Verification commands and expected coverage

Default (SHA-256 PoW, no optional transports/TLS/cover traffic):

```powershell
cargo fmt --all -- --check
cargo clippy --offline --workspace --all-targets -- -D warnings
cargo test --offline --workspace --all-targets
cargo test --offline -p kostacon-node --test fuzz_corpus -- --nocapture
```

Feature suites:

```powershell
cargo test --offline -p kostacon-core --no-default-features --features pouw
cargo test --offline -p kostacon-node --no-default-features --features pouw
cargo test --offline -p kostacon-node --features pouw --test pouw_feature
cargo test --offline -p kostacon-net --features tor
cargo test --offline -p kostacon-rpc --features tls
cargo test --offline -p kostacon-node --features tls --test tls_integration
cargo test --offline -p kostacon-node --features cover_traffic --test v2_features
cargo test --offline -p kostacon-node --features pouw,tor,tls,cover_traffic --no-run
```

Load/benchmark (release):

```powershell
cargo build --offline --release -p kostacon-node --features pouw --example bench
target\release\examples\bench.exe --engine pow --blocks 18 --validations 200
target\release\examples\bench.exe --engine pouw --blocks 18 --validations 200
```

Known gaps explicitly not claimed as passed: independent external audit;
coverage-guided libFuzzer campaign in CI (offline corpus only); Kani/Prusti
proofs; real-Tor integration (mock SOCKS5 only); real hardware diversity/
multi-host load; production mainnet genesis/economics.

> **v0.4.0 update:** nightly workflows now define one-hour cargo-fuzz jobs and
> mutation campaigns. They were not executed in the offline preparation
> environment, so the gap remains "not yet evidenced by a completed run" until
> the nightly jobs are green. Coverage and mutation thresholds are enforced by
> scripts and fail closed.

## 4. v0.4.0 invariant traceability — positive and negative tests

Each invariant from [INVARIANTS.md](INVARIANTS.md) has at least one test that
exercises the permitted behaviour and one that attempts the forbidden
behaviour. Some tests contain both branches; the specific negative assertion
is named in the last column where helpful. Tests are Rust function names
(`cargo test -- --list`), feature-gated where noted.

| ID | Positive test(s) | Negative test(s) |
|---|---|---|
| INV-1 | `logarithmic_range_proof_accepts_boundaries_and_is_compact`; `prop_bulletproof_accepts_boundaries_and_rejects_shifted_value` | `tampering_wrong_commitment_and_replay_against_shifted_commitment_fail`; `prop_bulletproof_rejects_every_component_tamper`; `forged_range_proof_fee_tier_and_balance_are_rejected` |
| INV-2 | `prop_pedersen_additive_homomorphism`; `differential_pedersen_and_schnorr_match_direct_group_equations`; `scan_balance_and_private_transaction_to_subaddress_validate` | `forged_range_proof_fee_tier_and_balance_are_rejected`; `double_spend_in_mempool_and_tampered_amount_are_rejected` |
| INV-3 | `coinbase_proof_binds_height_subsidy_and_pubkey`; `prop_coinbase_schnorr_binds_height_subsidy_key_and_proof`; `embedded_genesis_is_valid_and_stable` | `block_with_extra_coinbase_or_bad_merkle_root_is_rejected`; `coinbase_proof_binds_height_subsidy_and_pubkey` (height/subsidy/key tamper assertions) |
| INV-4 | `key_image_is_deterministic_and_rerandomized_input_does_not_change_it`; `prop_key_image_deterministic_linkable_and_key_bound` | `second_transaction_spending_the_same_output_is_rejected_by_mempool`; `double_spend_in_mempool_and_tampered_amount_are_rejected`; `signer_must_know_real_spend_key_and_commitment_delta` |
| INV-5 | `valid_clsag_verifies_for_default_and_configured_ring_sizes`; `prop_clsag_valid_for_rings_8_to_16`; `differential_clsag_matches_reference_on_valid_and_tampered_signatures` | `tampering_with_response_or_ring_is_rejected`; `prop_clsag_rejects_noncanonical_scalar_and_identity_points`; `fixture_transaction_is_valid_and_ring_policy_edges_are_rejected` |
| INV-6 | `select_decoys_empirical_distribution_matches_gamma`; `gamma_sampler_ks_test_against_gamma_cdf_with_twenty_thousand_samples`; `sampled_decoy_age_chi_square_against_truncated_gamma_cdf`; `prop_selection_is_reproducible_for_a_fixed_seed` | `prop_immature_and_future_outputs_have_zero_weight`; `prop_selection_never_returns_real_inputs`; `prop_selection_fails_when_pool_is_too_small`; `old_mature_decoy_weights_do_not_underflow_to_zero` |
| INV-7 | `configurable_ring_size_and_higher_fee_tier`; `prop_clsag_valid_for_rings_8_to_16` (fee-bearing fixture path) | `forged_range_proof_fee_tier_and_balance_are_rejected` |
| INV-8 | `dandelion_stem_chain_then_fluff_hides_origin`; `dandelion_epochs_rotate_by_blocks_and_use_epoch_stem_peers` | `per_hop_fluff_probability_one_hundred_always_fluffs_and_zero_never_does`; origin/observer assertions in `dandelion_stem_chain_then_fluff_hides_origin` (E sees only fluff) |
| INV-9 | `deep_reorg_halts_and_shallow_reorg_succeeds`; `finality_halt_survives_restart_and_needs_confirmed_reset`; `finality_halt_is_persisted_in_its_table_and_survives_reopen` | wrong reset phrase, refused import/mining and health/ready assertions in `finality_halt_survives_restart_and_needs_confirmed_reset`; deep-reorg refusal in `deep_reorg_halts_and_shallow_reorg_succeeds` |
| INV-10 | `persists_blocks_canonical_outputs_key_images_and_pouw_root_across_reopen`; `reorg_rebuilds_canonical_state_and_rolls_back_invalid_chain` | `extended_integrity_detects_corrupted_commitment_range_proof_and_key_image`; `storage_v3_mutated_block_rows_are_rejected_without_panicking`; `mock_storage_roundtrips_blocks_finality_and_injected_failures` (failed canonical update preserves tip) |
| INV-11 | `pouw_matmul_is_a_valid_ring_product`; `prop_pouw_matmul_is_distributive`; `prop_pouw_matmul_matches_independent_wide_reference`; `shared_engine_contract_pow_and_pouw` | `pouw_verify_detects_tampering_of_every_bound_field`; `prop_pouw_verify_binds_every_static_header_field`; `pouw_engine_mines_verifies_and_rejects_tampered_headers` |
| INV-12 | `mnemonic_restore_and_argon2id_encrypted_wallet`; `subaddress_payment_seed_restore_and_encrypted_wallet_restart`; `wallet_rpc_export_import_seed_history_and_subaddresses_roundtrip` | `default_argon2id_parameters_are_strong_and_enforced`; `legacy_v2_pbkdf2_wallet_is_readable_and_upgrades`; `assert_no_private_keys` (node integration) |
| INV-13 | `spv_syncs_headers_fetches_proof_and_recognizes_confidential_output`; `prop_merkle_root_depends_on_every_leaf_and_is_deterministic` | tampered proof/txid/root/foreign-wallet assertions in `spv_syncs_headers_fetches_proof_and_recognizes_confidential_output`; `rejects_tampered_branch_index_or_count` |
| INV-14 | `embedded_genesis_is_valid_and_stable`; `schema_v2_database_requires_explicit_migration_which_archives_and_resets_chain` | `schema_v1_database_is_rejected_with_explicit_migration_error`; `handshake_rejects_wrong_chain_id_and_protocol_version`; `reject_old_tx_version`; `reject_old_block_version`; `rpc_v2_auth_versioning_diagnostics_metrics_and_ring_size` |
| INV-15 | `cover_traffic_emits_a_consensus_valid_self_transfer_without_autostart` (`--features cover_traffic`) | `cover_traffic_is_unavailable_without_the_feature`; reserve/finality-halt assertions in the feature test |
| INV-16 | `wallet_rpc_export_import_seed_history_and_subaddresses_roundtrip`; `finality_halt_survives_restart_and_needs_confirmed_reset` | wrong-password/wrong-phrase assertions in those tests; `every_registered_rpc_method_handles_empty_and_malformed_params` |

### 4.1 Additional v0.4.0 test files

| File | Role |
|---|---|
| `crates/kostacon-test-utils/src/lib.rs` | `TestFixture`, `MockStorage`, `MockTransport`, `PropertyTestHarness`, `FuzzCorpus` |
| `crates/kostacon-test-utils/tests/interfaces.rs` | Contract tests for the five interfaces |
| `crates/kostacon-crypto/tests/hardening_properties.rs` | 13 crypto properties (rings, tamper, hiding, stealth, subaddress, Schnorr) |
| `crates/kostacon-crypto/tests/differential.rs` | Independent CLSAG/Bulletproofs/Pedersen/Schnorr verifiers |
| `crates/kostacon-core/tests/consensus_properties.rs` | 8 default + 5 PoUW consensus properties |
| `crates/kostacon-core/tests/parser_properties.rs` | 10 header/transaction/block/JSON/merkle properties |
| `crates/kostacon-net/tests/parser_properties.rs` | 10 frame/onion/host-port properties |
| `crates/kostacon-wallet/tests/decoy_properties.rs` | 11 decoy properties, KS/chi-square, underflow regression |
| `crates/kostacon-node/tests/hardening.rs` | Consensus/mempool/range/fee/coinbase/ring regression tests |
| `crates/kostacon-node/tests/rpc_methods.rs` | Every registered RPC method with empty/malformed params + read-only shapes |
| `fuzz/fuzz_targets/{rpc,storage,spv,onion}.rs` | New parser fuzz targets |
| `scripts/generate_fuzz_corpus.py` | Deterministic 1,000 seeds/target |

## 5. v0.4.0 quality metrics and CI evidence

| Area | Gate | CI job | Local offline result |
|---|---:|---|---|
| Workspace line / branch / function | 90% / 85% / 95% | `coverage` | Not measured (tool absent); gate in `check_coverage.py` |
| `kostacon-crypto` line / branch | 95% / 90% | `coverage` (crypto-only run) | Not measured; gate in `check_coverage.py` |
| Crypto mutation score | >= 80% | `Nightly / mutation` | Not measured; gate in `check_mutants.py` |
| Core/consensus mutation score | >= 80% | `Nightly / mutation` | Not measured; gate in `check_mutants.py` |
| Property tests per module family | >= 10 | `property` | 13 crypto, 8+5 consensus, 10 core parsers, 10 net parsers, 11 decoy |
| Fuzz | 0 crashes / 3600 s / 1000 seeds per target | `Nightly / fuzz` | Not run (tool absent); deterministic corpus/replay tests pass |
| Differential | 100% agreement | `property` | 3 tests, 36 CLSAG + >=40 Bulletproofs + Pedersen/Schnorr cases pass |
| Load | <= 10 min per scenario | `load` | Reproduce locally with release `bench`; see `PERFORMANCE.md` |

The v0.4.0 gate is not satisfied until the coverage, mutation and fuzz jobs
have completed successfully on the release commit and their reports are
attached. This table deliberately does not fabricate those numbers.
