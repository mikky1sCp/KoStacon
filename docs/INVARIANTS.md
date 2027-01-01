# KoStacon v0.7.0 — Protocol Invariants and Verification Notes

> **v0.7.0 status.** This is the **Audit & Stabilization Release**,
> testnet-only and **unaudited** (no external audit commissioned or
> completed). INV-1 through INV-16 are retained from the v0.3/v0.4 register
> and updated where v0.6 changed the enforcement (ring range, decoy policy,
> SPV validation, storage schema, cover traffic). INV-17 through INV-28 were
> added in v0.6.0 and are carried forward. INV-29 through INV-36 are the
> v0.7.0 hardening, testnet-service and audit-honesty invariants. The proofs
> below are **human-written proof sketches**, not machine-checked proofs.
> Kani was not run because the tool was unavailable; all four Kani
> obligations are `NotRun` and `proven_count() == 0` (see
> [FORMAL_VERIFICATION.md](FORMAL_VERIFICATION.md)). v0.7.0 strengthens the
> evidence with manual arguments, property/differential/statistical tests and
> regression tests for AUD-001..AUD-008, and adds no new assets, contracts or
> VM.

This document records the protocol invariants that the v0.7.0 code is intended
to preserve, where each is enforced, the manual argument or assumption behind
it, and the tests that exercise it. The proofs are reasoning, not a substitute
for an independent audit. The Rust crates forbid `unsafe` code, and arithmetic
that depends on consensus bounds is checked or range-limited as described
below.

Assumptions used throughout:

* **A1 (DL):** discrete logarithms in the Ristretto255 prime-order group are
  infeasible, and `log_G(H)` is unknown for the nothing-up-my-sleeve `H`.
* **A2 (ROM):** SHA-256, SHA-512, Blake3 and hash-to-scalar behave as random
  oracles with the stated domain separation.
* **A3 (Pedersen):** Pedersen commitments are binding under A1/A2 and hiding
  under A1.
* **A4 (Bulletproofs):** the single-value Bulletproofs implementation is
  complete and sound for 64-bit values under A1/A2 (checked against the
  construction and property-tested, not externally audited).
* **A5 (CLSAG):** CLSAG is unforgeable and linkable under A1/A2 and the
  one-time-key/commitment relations (checked against the published equations,
  not externally audited).
* **A6 (PRF/AEAD/KDF):** AES-256-GCM is authenticated encryption; Argon2id is
  a memory-hard password KDF; BIP39/HMAC-SHA512 derivation is as specified.
* **A7 (honest local process):** the operator's process, RNG (`OsRng`) and
  datadir are not concurrently malicious. If they are, all bets are off.
* **A8 (statistics are evidence, not proof):** property, differential and
  statistical tests search or sample inputs. A pass does not establish a
  universal claim; a failure is a counterexample.

## 1. Invariant register

### 1.1 Retained and updated invariants (INV-1 through INV-16)

| ID | Invariant | Primary enforcement | Tests (non-exhaustive) |
|----|-----------|---------------------|------------------------|
| INV-1 | Every output value and the hidden fee delta lies in `[0, 2^64)`; no negative, wrapped or trivially overflowing value is accepted. | `BulletproofRangeProof::verify` in `core::validation` for every output and the fee offset (single or batched) | `range::tests::logarithmic_range_proof_accepts_boundaries_and_is_compact`; `range::tests::tampering_wrong_commitment_and_replay_against_shifted_commitment_fail`; `prop_bulletproof_accepts_boundaries_and_rejects_shifted_value`; `prop_bulletproof_rejects_every_component_tamper` |
| INV-2 | For every regular transaction, `sum(C_in) = sum(C_out) + C_fee` in the Ristretto group; under A3 this prevents a net value increase. | `validate_regular_transaction` after proof checks | `prop_pedersen_additive_homomorphism`; `prop_pedersen_hiding_and_generator_separation`; `differential_pedersen_and_schnorr_match_direct_group_equations`; `forged_range_proof_fee_tier_and_balance_are_rejected`; `double_spend_in_mempool_and_tampered_amount_are_rejected` |
| INV-3 | Each block has exactly one coinbase, it commits to exactly `block_subsidy(height)` and cannot carry inputs/fees; total supply is bounded by the subsidy schedule. | `validate_coinbase`, `validate_block`, `Block` structure | `coinbase::tests::coinbase_proof_binds_height_subsidy_and_pubkey`; `prop_coinbase_schnorr_binds_height_subsidy_key_and_proof`; `block_with_extra_coinbase_or_bad_merkle_root_is_rejected` |
| INV-4 | A one-time output can be spent at most once on the active chain and at most once in the mempool/candidate block. Key images are globally unique and deterministic per `(x,P)`. | CLSAG key image `I = x Hp(P)`; checks in validation, mempool, chain state, storage | `ring::tests::key_image_is_deterministic_and_rerandomized_input_does_not_change_it`; `prop_key_image_deterministic_linkable_and_key_bound`; `second_transaction_spending_the_same_output_is_rejected_by_mempool` |
| INV-5 | A CLSAG signature cannot be produced for a ring without the real one-time spend key and the commitment difference; altering the message, ring, key image, `C_in`, `D` or a response invalidates it. Rings are accepted only in the consensus range 8..=32 (primitive 2..=32), with distinct members. | `ring::sign`/`ring::verify` equations, canonical encodings, `validate_regular_transaction` ring checks | `ring::tests::valid_clsag_verifies_for_default_and_configured_ring_sizes` (8, 10, 12, 32); `prop_clsag_valid_for_rings_8_to_16` (name retained; upper bound follows `MAX_RING_SIZE` = 32); `differential_clsag_matches_reference_on_valid_and_tampered_signatures`; `prop_clsag_rejects_noncanonical_scalar_and_identity_points`; `tampering_with_response_or_ring_is_rejected`; `fixture_transaction_is_valid_and_ring_policy_edges_are_rejected` |
| INV-6 | Ring decoys are mature (age >= 10), unique within a ring, never any real input of the transaction, and selected by the wallet's gamma age law rather than “the newest outputs”. | `wallet::decoy::decoy_weight`, `DecoyPolicy::select`, `Wallet::build_transaction` | `prop_immature_and_future_outputs_have_zero_weight`; `prop_selection_returns_requested_count_without_replacement`; `prop_selection_never_returns_real_inputs`; `prop_selection_fails_when_pool_is_too_small`; `wallet_decoys_respect_age_exclusion_and_exist_in_chain_state`; `wallet_builds_valid_transactions_for_ring_sizes_8_16_and_32` |
| INV-7 | The public fee tier is within 0..=4 and the hidden fee covers that tier's threshold (`fee >= threshold(tier)`), so tiers cannot be claimed without paying. | `validate_regular_transaction` fee commitment offset + range proof | `configurable_ring_size_and_higher_fee_tier`; `forged_range_proof_fee_tier_and_balance_are_rejected` |
| INV-8 | Dandelion++ does not ship the origin identity or a source address in stem/fluff messages; with an honest stem path, the origin is not the direct sender of the first fluff seen by nodes outside the path. This is probabilistic, not a deterministic secrecy invariant. | `Network::relay_transaction`, `pick_stem_forward`, node stem/fluff handlers; message fields are `{tx,hops}` / `{tx}` | `dandelion_epochs_rotate_by_blocks_and_use_epoch_stem_peers`; `per_hop_fluff_probability_one_hundred_always_fluffs_and_zero_never_does`; `dandelion_stem_chain_then_fluff_hides_origin` |
| INV-9 | A finality-depth reorg attempt never switches the active chain, persists a halt record, and the halt keeps refusing blocks/transactions/mining until an explicit confirmed reset and remains across restart. | `NodeService::import_block_locked`, `open_with_wallet_password`, storage finality table, RPC `resetfinalityhalt` | `service::tests::deep_reorg_halts_and_shallow_reorg_succeeds`; `service::tests::finality_halt_survives_restart_and_needs_confirmed_reset`; `sqlite::tests::finality_halt_is_persisted_in_its_table_and_survives_reopen` |
| INV-10 | Canonical chain state is committed atomically; on reopen, storage agrees with the decoded block tree, commitments/proofs, key images and `pouw_root`. | SQLite transactions in `set_canonical_chain`, `check_integrity` | `persists_blocks_canonical_outputs_key_images_and_pouw_root_across_reopen`; `reorg_rebuilds_canonical_state_and_rolls_back_invalid_chain`; `extended_integrity_detects_corrupted_commitment_range_proof_and_key_image`; `mock_storage_roundtrips_blocks_finality_and_injected_failures` |
| INV-11 | A PoUW block header is accepted only if its `pouw_root` recomputes from the derived matrices/product for its nonce and all bound header fields, and its Blake3 target hash meets the declared leading-zero target. Difficulty is the active engine's LWMA/cost-aware LWMA value. | `PouwEngine::verify_pow`, `pouw::expected_pouw_root`, `validate_block`, `expected_difficulty_bits` | `pouw_matmul_is_a_valid_ring_product`; `prop_pouw_matmul_is_distributive`; `prop_pouw_matmul_matches_independent_wide_reference`; `shared_engine_contract_pow_and_pouw`; `pouw_verify_detects_tampering_of_every_bound_field`; `prop_pouw_verify_binds_every_static_header_field`; `pouw_engine_mines_verifies_and_rejects_tampered_headers`; v0.6 `matmul_optimized_matches_schoolbook_for_small_and_edge_sizes` |
| INV-12 | Encrypted wallet files never expose the seed/mnemonic in plaintext; wrong password and any ciphertext/salt/nonce tamper fail authentication; the daemon requires a password unless the explicit plaintext opt-in is present. | `Wallet::encrypt_json*`/`decrypt_json`, `save_encrypted*`, node open policy, CLI policy | `mnemonic_restore_and_argon2id_encrypted_wallet`; `default_argon2id_parameters_are_strong_and_enforced`; `legacy_v2_pbkdf2_wallet_is_readable_and_upgrades`; `subaddress_payment_seed_restore_and_encrypted_wallet_restart` |
| INV-13 | An SPV inclusion proof is accepted only for the requested txid, an already-accepted header at its height, that header's block hash and Merkle root, a valid branch of the correct depth, and a transaction that passes the SPV validation predicate (range proofs, commitments/balance, shape). | `SPVClient::verify_tx_proof`, `validate_spv_transaction`, `verify_merkle_branch`, `verify_range_batch` | `spv_syncs_headers_fetches_proof_and_recognizes_confidential_output`; `rejects_tampered_branch_index_or_count`; `prop_merkle_root_depends_on_every_leaf_and_is_deterministic` |
| INV-14 | v0.2.0 chain/wire/RPC/storage artifacts are rejected explicitly at version boundaries, never reinterpreted as v0.3+; crypto `/v2` domains and BIP39 address derivation remain deliberately stable. v0.6 adds explicit schema 3→4 and RPC API 4 boundaries. | Version checks in validation, handshake, RPC parser, storage open/migration, wallet version checks | `embedded_genesis_is_valid_and_stable`; `schema_v2_database_requires_explicit_migration_which_archives_and_resets_chain`; `schema_v1_database_is_rejected_with_explicit_migration_error`; `handshake_rejects_wrong_chain_id_and_protocol_version`; `reject_old_tx_version`; `reject_old_block_version`; `rpc_v2_auth_versioning_diagnostics_metrics_and_ring_size`; `schema_v3_to_v4_migration_is_in_place_and_preserves_chain_data` |
| INV-15 | Optional cover traffic is a valid consensus transaction; each emission moves the configured amount (default 1 KST; `--cover-traffic-amount-atomic` / `cover_traffic_amount_atomic`; 0 skips) back to the wallet, never runs while halted, disabled, or below `reserve + fee + amount`, and exposes only aggregate counters. It never runs unless compiled and explicitly enabled. Its consensus-visible shape matches a normal wallet self-transfer of the same amount; the statistical age test covers the default amount only. | `NodeService::emit_cover_traffic`, `set_cover_traffic_amount`, reserve/amount constants, feature config, dashboard/metrics counters | `cover_traffic_emits_a_consensus_valid_self_transfer_without_autostart` (feature); `cover_traffic_is_unavailable_without_the_feature` (no feature); `cover_traffic_is_indistinguishable_from_wallet_self_transfer` (feature); `cover_traffic_distribution_matches_real_self_transfers` (feature); `two_sample_ks_detects_shifted_age_distributions` |
| INV-16 | A successful `getseed` requires proof of the node wallet password (or the explicit `SHOW_SEED` acknowledgement for a plaintext dev wallet); resetting a halt requires the exact reset phrase. | `NodeService::wallet_reveal_seed`, `reset_finality_halt`, RPC admin gate | `wallet_rpc_export_import_seed_history_and_subaddresses_roundtrip`; `finality_halt_survives_restart_and_needs_confirmed_reset`; `every_registered_rpc_method_handles_empty_and_malformed_params` |

### 1.2 New v0.6 invariants (INV-17 through INV-28)

| ID | Invariant | Primary enforcement | Tests (non-exhaustive) |
|----|-----------|---------------------|------------------------|
| INV-17 | Wallet decoy selection uses a gamma **age** law calibrated by method of moments from eligible output ages inside the temporal window (static 19.28/1.0 when fewer than 256 outputs are eligible or the fit is degenerate), then draws a uniform output inside the selected age bucket. Decoys are limited to age `max(10, floor(next_height/10)) + jitter` with jitter in 0..=32, except the documented unbounded fallback when the window cannot supply enough decoys. | `DecoyPolicy::calibrate`, `sample_decoy_age_from`, `DecoyPolicy::select`, `default_max_decoy_age`, `GammaDecoySelector::calibrated`, wallet `build_transaction` | `wallet_driven_calibrated_decoy_chi_square_100k_samples`; `calibrated_decoy_ages_match_actual_gamma_output_distribution_100k`; `calibrated_policy_respects_temporal_window_and_jitter`; `wallet_decoys_respect_age_exclusion_and_exist_in_chain_state`; `gamma_sampler_ks_test_100k_samples_against_integrated_cdf` |
| INV-18 | Consensus accepts rings of 8..=32 distinct members; the wallet default is 16 and offers 8/16/32; on a chain with too few mature outputs the wallet degrades the ring but never below 8. Over-size, under-size and duplicate rings are rejected. | `MIN_RING_SIZE`/`DEFAULT_RING_SIZE`/`MAX_RING_SIZE`/`SUPPORTED_RING_SIZES`; `validate_regular_transaction` ring checks; `Wallet::build_transaction` degradation | `ring_size_constants_cover_default_min_max_and_offered_sizes`; `wallet_builds_valid_transactions_for_ring_sizes_8_16_and_32`; `wallet_degrades_ring_on_a_small_chain_but_never_below_eight`; `fixture_transaction_is_valid_and_ring_policy_edges_are_rejected`; `oversized_ring_is_rejected_by_single_and_batch_verifiers`; `prop_clsag_policy_boundaries`; `rpc_v2_auth_versioning_diagnostics_metrics_and_ring_size` |
| INV-19 | Batch verification is a parallel fan-out of the unchanged single-item verifiers: it accepts if and only if every item is individually accepted, reports the lowest failing index, converts a worker panic into an error, and produces no aggregate proof or algebraic batching. | `crates/kostacon-crypto/src/batch.rs` (`verify_clsag_batch`, `verify_range_batch`, worker chunks); used by core validation and SPV | `clsag_batch_matches_single_verification_for_rings_8_16_and_32`; `range_batch_matches_single_verification_for_valid_and_tampered_proofs`; `clsag_batch_accepts_mixed_ring_sizes_and_reports_lowest_failure`; `prop_batch_equals_all_singles_for_clsag`; `prop_batch_equals_all_singles_for_range_proofs` |
| INV-20 | A one-time subaddress at index `i > 0` has its own view/spend key pair and does not share a public linkability tag (encoding, ECDH view key, view key or spend key) with another sampled index or the main address; a view key for one index does not recognize payments to other indices. | Wallet `derive_secret`/`secrets_at`/`address_at`, `allocate_one_time_subaddress`, `one_time_subaddress_at`; per-index scan keys | `one_time_subaddresses_are_distinct_and_reject_reuse`; `one_time_subaddresses_have_no_shared_linkability_tag`; `one_time_subaddress_public_keys_pass_uniformity_chi_square`; `one_time_subaddresses_are_unlinkable_and_scanned_by_index`; `watch_only_wallet_scans_subaddresses_and_cannot_spend` (main-only watch case) |
| INV-21 | A watch-only wallet can recognize/decrypt watched incoming outputs but cannot produce a key image, CLSAG signature or spending transaction; it cannot determine spent status and reports `spent = None / 0`, so its balance is gross. | `WatchOnlyWallet` (`can_spend` returns false, `try_spend` hard error), node watch-only RPC path, `watchonlysend` refusal | `watch_only_wallet_scans_subaddresses_and_cannot_spend`; `watch_only_rpc_scans_balances_multi_address_and_refuses_spend` |
| INV-22 | A mempool replacement must spend exactly the same key-image set and declare a strictly higher public fee tier. It is validated against chain state plus every other mempool entry; the old entry is removed only after validation succeeds, and any failed replacement leaves the original intact. | `Mempool::add_at` conflict/RBF logic in `crates/kostacon-core/src/mempool.rs` | `rbf_replaces_identical_inputs_only_with_strictly_higher_fee_tier`; `rbf_rejects_conflicting_input_sets`; `rbf_replacement_failure_leaves_original_intact` |
| INV-23 | Snapshot restore revalidates each entry against current chain state, drops TTL-expired entries (age greater than TTL from the original `received_at`), now-mined/now-conflicting/now-invalid entries, and preserves original arrival/sequence and counters for survivors. Snapshot version mismatch or corruption is an explicit error; a missing snapshot is not an error. | `Mempool::snapshot`, `restore_snapshot_at`, storage `save_mempool_snapshot`/`load_mempool_snapshot`, `NodeService::open` | `mempool_snapshot_roundtrip_preserves_order_counters_and_file_format`; `mempool_restore_drops_expired_and_now_conflicting_transactions`; `mempool_snapshot_restore_drops_invalid_entries_and_keeps_counters`; `mempool_survives_restart_and_recovers_from_expired_or_corrupt_snapshot` |
| INV-24 | Peer reputation is deterministic: valid messages add 1 up to 200, invalid messages and rate-limit excess subtract 25, handshake failures subtract 10, and a score at or below 0 imposes a ban (default 3,600 s) that refuses inbound connections before a slot is taken. The per-connection token bucket enforces the configured sustained rate and burst. | `crates/kostacon-net/src/scoring.rs`, `TokenBucket`, network accept/read paths, node `persist_peer_scores` and RPC `banpeer`/`getpeerscores` | `rate_limit_drops_connection_penalizes_score_and_eventually_bans`; `disabled_rate_limit_allows_bursts`; `operator_ban_is_enforced_and_scores_can_be_persisted_and_reloaded`; `scoring_events_are_bounded_and_expire_after_ban_window`; `peer_bans_and_scores_persist_across_restart` |
| INV-25 | On reconnect, a node can discover a competing fork from headers and reorganize onto the heaviest valid chain when the active-chain replacement depth is at most 12; orphaned side-branch blocks are retained, the mempool is rebuilt from still-valid transactions, and sync resumes. Replacement deeper than 12 still halts rather than reorganizes. | Headers-first handling and fork choice in `crates/kostacon-node/src/service.rs`; `FINALITY_DEPTH`; storage canonical switch | `partitioned_nodes_heal_to_the_heaviest_chain_and_resume_sync`; `headers_first_validates_before_requesting_bodies`; `deep_reorg_halts_and_shallow_reorg_succeeds` |
| INV-26 | SPV transaction validation verifies every output and fee range proof (via the batch helper, which equals individual verification), commitment well-formedness, the confidential balance equation, fee-tier threshold, ring-size/shape rules and intra-transaction key-image uniqueness. Coinbases use full coinbase validation. SPV does not validate CLSAG, ring existence/maturity, or cross-transaction key-image reuse. | `validate_spv_transaction` and `verify_tx_proof` in `crates/kostacon-spv/src/lib.rs`; `verify_range_batch` | `spv_syncs_headers_fetches_proof_and_recognizes_confidential_output`; `rejects_tampered_branch_index_or_count` |
| INV-27 | SPV header sync validates every header (version, height, parent link, timestamp, expected difficulty, PoW/PoUW predicate, non-zero Merkle root) before appending it. Pipelining prefetches at most one next 64-header batch and never accepts a header without validation; the first invalid header stops the chain. | `SPVClient::sync_headers` and `validate_next_header` | `spv_syncs_headers_fetches_proof_and_recognizes_confidential_output`; no dedicated test for a peer that under-delivers after a prefetch or serves an invalid pipelined header |
| INV-28 | Schema v3→v4 is an explicit, single-transaction, additive migration: it creates the mempool, peer_scores and schema_migrations tables and preserves chain tables, finality halt and operator meta, then records schema 4/`schema_migrated_from = 3`. A direct open of schema 3 and a second migration are refused. Schema 2 still requires the archival v2 migration and a fresh sync; schema 1 is rejected. | `SqliteStorage::migrate_v3_to_v4`, `open` schema gate, `migrate_v2_to_v3` | `schema_v3_to_v4_migration_is_in_place_and_preserves_chain_data`; `schema_v2_database_requires_explicit_migration_which_archives_and_resets_chain`; `schema_v1_database_is_rejected_with_explicit_migration_error`; `persists_blocks_canonical_outputs_key_images_and_pouw_root_across_reopen` |

## 2. Selected proofs and proof sketches

These are manual arguments. They assume A1–A7 and are not machine-checked.

### 2.1 Balance and inflation (INV-1, INV-2, INV-3, INV-7)

Let a regular transaction have input commitments
`C_in,j = C_real,j + delta_j G`, output commitments `C_out,i`, and fee
commitment `C_fee`. Validation checks in the prime-order group:

`sum_j C_in,j = sum_i C_out,i + C_fee`.

If real inputs open as `v_in H + y_in G`, outputs as `v_out H + y_out G`, and
the fee as `f H + y_f G` (A3), rearranging gives
`(sum v_in - sum v_out - f) H = (sum y_out + y_f - sum y_in) G`. A non-zero
scalar difference of values would exhibit `log_G(H)`, contradicting A1. Thus
`sum v_in = sum v_out + f` in `Z_l`. Every output and the fee offset is proven
in `[0, 2^64)` (INV-1); the group order `l ≈ 2^252` exceeds
`2^64 + 2^64`, so the integer equality holds and there is no wraparound
inflation. The fee proof is over `C_fee - threshold(t) H`, proving
`f - threshold(t) in [0, 2^64)` and hence `f >= threshold(t)` for tiers 0..=4
(INV-7).

A coinbase has no inputs or fee; its single output is bound to the height's
public subsidy by the Schnorr equality proof (INV-3), one output must fit in
`[0, 2^64)`, and the subsidy schedule is a deterministic bounded function of
height. `validate_block` rejects additional coinbases. The block structure
therefore cannot create value beyond the schedule.

**v0.6 note.** Output and fee proofs are checked in one parallel range batch.
INV-19 and §2.10 argue that the batch accepts exactly when every individual
range proof accepts, so this argument is unchanged. The argument is a
reduction-style manual argument, not a mechanized theorem. It assumes A3/A4;
the absence of an external proof-system audit remains a residual risk.

### 2.2 Key images and double spend (INV-4)

For one-time public key `P = xG`, `Hp(P)` is a hash-to-point in the same
prime-order group. The key image `I = x Hp(P)` is deterministic in
`(x,P)`, independent of ring, ring index and `C_in`. By CLSAG linkability
(A5), any two accepting signatures for the same `(P,x)` reveal the same
`I`. The wallet can create `I` only with `x`. Acceptance requires `I` not to be
in the active chain's key-image set, not in the mempool, and not duplicated
within the transaction or earlier in the candidate block. SQLite writes key
images atomically with the canonical chain.

The same output cannot be spent twice in accepted blocks without breaking
CLSAG linkability (A5) or finding two different `(x,P)` openings for the same
one-time output (A1). A reorg can re-expose an output after a discarded spend;
finality depth 12 and halt-on-deep-reorg are the environmental caveats.
v0.6 RBF is not an exception: a replacement must use the identical key-image
set, so the output is still represented once.

### 2.3 CLSAG unforgeability intuition (INV-5)

For the real index, `C_real - C_in = -delta G = zG`; the public
`D = z Hp(P)` lets the signer cancel the `c mu_C (C_real - C_in)` and
`c mu_C D` terms via `s_real = a - c(mu_P x + mu_C z)`. Simulated decoy
branches use uniform `s_i` values. A forged signature that closes the
challenge chain without a real opening would require finding `(x,z)` for one
member or a collision in the random-oracle challenge, excluded by A1/A5. The
implementation additionally rejects non-canonical scalars and identity points
and binds the full ring, message, `C_in`, key image, `D` and all member public
keys/commitments into the aggregation and round hashes.

v0.6 raises the accepted ring range to 8..=32 (primitive 2..=32). The
verification equation is parametrized by the ring length; the same argument
applies to any length, and the byte length `(n+2)*32` is checked. The range
change does not alter the relation or the key-image derivation. This is a
standard Fiat-Shamir argument adapted from the CLSAG paper, not a new proof,
and it is not machine-checked.

### 2.4 Decoy distribution and exclusions (INV-6)

For a transaction at next height `h`, an output included at height `t` has age
`a = h - t`. In v0.6 the wallet's `DecoyPolicy::select` groups eligible
candidates by age, removes every outpoint in the real-input exclusion set,
and for each draw samples an age with probability proportional to the
calibrated gamma density over the **non-empty eligible ages inside the
window**, then picks a uniformly random output in that age bucket and removes
it. Therefore:

* an age below 10 or above the temporal window has zero probability (except
  in the documented no-cap fallback);
* a real input has zero probability of appearing as a decoy because it is
  explicitly removed from the candidate buckets;
* no output appears twice because each chosen output is swap-removed and an
  exhausted age is removed from the available set;
* before bucket depletion, the age law assigns mass `p(a)` to age `a` and an
  individual output at that age has probability `p(a)/m_a`, not a per-output
  gamma weight.

Maturity and real-input exclusion are deterministic properties of the
implementation. Distribution fit is statistical and test-level. The older
`select_decoys` helper (per-output gamma weights) remains exported and tested
for compatibility, but v0.6 wallet construction uses `DecoyPolicy`.

### 2.5 PoUW header binding (INV-11)

The seed hashes all non-derived header fields except `pouw_root` plus nonce.
`A` and `B` are deterministic functions of that seed; `C = A*B mod p` is
deterministic; `pouw_root` commits to the seed and every `C` entry. The Blake3
target hash includes `encode_header`, which includes `pouw_root`, nonce,
height, parent, Merkle root, timestamp, version and difficulty. Thus changing
any bound header field or nonce changes the seed/root and/or target input;
acceptance requires recomputing the expected root and meeting the target.
Difficulty is recomputed from parent headers under the same engine and must
equal the header field.

v0.6 changes only the matmul kernel: it transposes B and accumulates four
products per reduction, with a proof obligation of bit-identical output to
the schoolbook kernel. The v0.6 differential tests compare the optimized
kernel with an independent schoolbook loop for `n` 0..=9, the explicit
remainder dimensions and the consensus dimension 32, including all-max,
all-ones, all-zeros and identity matrices. This supports INV-11 without
changing the predicate. It is not a statement that the predicate is
economically useful or ASIC/outsourcing resistant.

### 2.6 Finality-halt safety and persistence (INV-9)

On a candidate best tip whose active-chain replacement depth exceeds 12, the
fork-choice branch stores a reason, writes a `FinalityHaltRecord` through the
`Storage` trait, sets `inner.finality_halt`, and returns an error without
calling `set_canonical_chain` for the competing chain. Every block-import,
transaction-submit and mining entry checks the in-memory flag before
proceeding. `NodeService::open` loads the halt and restores the flag before
serving any request. Only `reset_finality_halt("RESET_FINALITY_HALT")` clears
the storage record and the flag. The active chain remains the pre-attempt
chain. This is the fail-closed persistence argument by construction.

The triggering side-branch block may already be in the block archive before
fork choice detects the too-deep reorg. It is not active, and the halt
prevents further imports; after a confirmed reset the operator must still
choose a safe branch. v0.6 partition recovery (§2.14) uses the same depth
guard: automatic reorg is allowed for depth `<= 12` only.

### 2.7 Storage integrity (INV-10)

`set_canonical_chain` performs canonical/output/key-image updates in a single
SQLite transaction. `check_integrity` reads back all stored blocks and checks
their stored hash/height/parent/`pouw_root` against recomputation, validates
the canonical chain and derived outputs/key images, and verifies stored
commitments and range proofs. SQLite's own `PRAGMA integrity_check` is also
run. Tests inject corrupt commitment/range-proof/key-image rows and expect an
error, and test that a failed reorg leaves the previous state intact. This
detects the checked corruption classes; it is not a formal proof of crash
consistency for every SQLite/OS/filesystem combination.

### 2.8 Wallet encryption (INV-12)

The v3 envelope stores only the Argon2id parameters, random salt/nonce and
AES-256-GCM ciphertext. The key is derived with the stated Argon2id parameters
and the ciphertext is authenticated. Any modification to the envelope
(cipher, KDF, params, salt, nonce, ciphertext) or a wrong password fails before
a `Wallet` is returned (A6). The plaintext payload is serialized only inside
the encryption routine. The daemon refuses to create/open a wallet without a
password unless the operator passed `--no-encryption`; an existing encrypted
file cannot be opened without the correct password. Atomic file replacement
during save is not implemented (residual risk). v0.6 does not change the
envelope format.

### 2.9 Decoy calibration and the temporal window (INV-17)

The selector estimates gamma parameters from eligible candidates inside the
window by method of moments: `k = mean²/variance` clamped to 1.5..=64 and
`theta = variance/mean` (at least 0.05). With fewer than 256 eligible outputs
or a degenerate mean/variance it falls back to the static shape 19.28 and
scale 1.0. The window is
`C = max(10, floor(next_height/10)) + jitter`, with `jitter` drawn uniformly in
0..=32 by the wallet per input. The selector then draws an age from the
truncated gamma law over non-empty ages and a uniform output from that age's
bucket, without replacement.

Why this is the intended invariant: (i) the min-age cut excludes immature
outputs; (ii) the cap cut excludes ages above `C` unless the wallet takes the
documented fallback; (iii) the age-first construction gives the age marginal
`p(a)` regardless of how many outputs exist at each age, and (iv) calibration
is defined only from eligible output ages, so the test oracle is the chain's
output-age supply. The last point is also the limitation: nothing in the
argument makes `p(a)` equal the real-spend age law `q(a)`. If `q != p`, the
Bayes posterior in `docs/THREAT_MODEL.md` §4.3 moves away from `1/n`. The
temporal cap additionally makes any real input older than the cap the unique
old member of its ring. The fallback removes the cap when the window has too
few decoys; it is an explicit liveness trade-off, not a privacy-preserving
selection rule. Tests validate the estimator against synthetic supply and
the window/exclusion properties; they do not establish anonymity.

### 2.10 Variable rings and batch equivalence (INV-18, INV-19)

Consensus validation requires the ring length to be in 8..=32, each member to
resolve to a known output, each to be unlocked at the inclusion height, and
all members to be distinct. The CLSAG primitive accepts 2..=32; the wallet
never asks for fewer than 8, defaults to 16, and clamps a young-chain ring to
the largest size the mature candidate set supports, but not below 8. This is a
direct enumeration of the accepted predicate; tests exercise 8/10/12/16/32,
the degradation path, and the 1/2/32/33/duplicate boundaries.

For the batch layer, the implementation splits the input slice into
contiguous chunks, runs the unchanged single-item verifier on each item in
`std::thread::scope` workers, joins the workers, and scans all failures for
the lowest index. A worker panic is mapped to an error at the chunk base.
Thus:

* if every item passes, every worker reports no failures and the function
  returns `Ok` (an empty batch is accepted vacuously);
* if any item fails, its worker records it and at least one failure is
  returned; the minimum-index scan reports the same index as checking items in
  order;
* a panic cannot produce an empty failure list, so it cannot turn an invalid
  batch into `Ok`;
* no batching equation, random linear combination or aggregate proof is
  formed; the accept predicate is exactly the conjunction of the individual
  predicates.

Tests compare the batch result with all-singles on valid and tampered
signatures/range proofs, mixed ring sizes and multiple failures, and a fuzz
target checks the range batch against the independent verifier. There is no
algebraic proof aggregation; a batch does not reduce proof size, and the
fan-out is per transaction in block validation.

### 2.11 One-time subaddresses and watch-only (INV-20, INV-21)

The wallet's per-index secrets are
`a_i = Hs("KoStacon/wallet/v2" || "view" || seed || i || counter)` and
`b_i = Hs("KoStacon/wallet/v2" || "spend" || seed || i || counter)`. Distinct
indices use distinct index inputs to the random oracle, so under A2 the pairs
are independent (up to negligible collision probability). For index 0 the
address is the main `(a_0 G, b_0 G)`. For `i > 0` the address is the
subaddress `(major 0, minor i)` with public view key `A_i = a_i G` and
`D_i = (b_i + m_i) G`, where `m_i` is derived from `a_i` and the index. Because
`A_i`, `b_i` and `m_i` vary by index, two sampled one-time subaddresses do
not share an ECDH view key, view key, spend key or encoding, and none shares
one with the main address, except with negligible probability. The 4096-sample
tests check exactly these public predicates on generated addresses and a
first-byte SHA-256 uniformity check on the public keys. A view key `a_i` only
matches outputs whose ECDH uses `A_i`, so a main-only view does not recognize
subaddress payments; the wallet tests confirm the same behavior.

Watch-only: the wallet stores `(a_i, address_i)` pairs and no `b_i`. To
recognize an output it runs ECDH with the view secret and accepts only if the
recovered opening matches the Pedersen commitment and the range proof
verifies. Computing `I = x Hp(P)` or a CLSAG response requires the spend
secret, which is absent; the spending entry points return an error. Without
key images, spent status cannot be determined: the scanner never reads the
chain key-image set for ownership status, sets `spent = None`, and the
balance path counts every recognized output as unspent. The invariant is
therefore a capability boundary, not a statement that a view holder cannot
guess. A view-key holder learns all incoming outputs and amounts for its
watched addresses; that is the intended disclosure. Tests also show a
tampered range proof is not recognized and a foreign view key recognizes
nothing.

### 2.12 RBF and mempool snapshot restore (INV-22, INV-23)

`Mempool::add_at` collects all existing entries that share any key image with
the incoming transaction. A replacement is permitted only when there is
exactly one conflicting entry, the old and new key-image sets are equal, and
the new `fee_tier` is strictly greater than the old one. The candidate is then
validated against the chain state and against the mempool excluding the
conflicting entry (so the old entry's own key images do not cause a false
double-spend rejection). Only after validation succeeds is the old entry
removed and the replacement inserted; the replaced-by map and counter are
updated. Therefore a failed replacement leaves the original untouched and no
third party without the spend key can construct a valid replacement. The
public fee tier is the only ordering signal; the exact fee is hidden in the
commitment/proof, so the tier-jump rule is the strongest available
consensus-verifiable policy. RBF is node-local; the argument is about what an
honest node accepts, not consensus finality.

Snapshot restore starts from a fresh pool, sorts entries by original
`(received_at, seq)`, drops entries whose age exceeds TTL, and re-runs the
normal admission validation for each survivor against the current chain
state. That validation drops now-mined, now-conflicting, invalid or
double-spend entries. Survivors keep their original arrival time and sequence;
counters and RBF history are copied from the snapshot, with `next_seq` never
lowered. A missing snapshot is not an error; a corrupt/wrong-version file or
SQLite blob is an error at the loading layer (the node may fall back to an
empty mempool). The invariant is restore-safety, not durability of the latest
in-memory mutation: the mempool snapshot and the chain canonical update are
separate SQLite transactions, so a crash can leave a stale snapshot whose
entries are then filtered, or lose the most recent pending transaction. The
tests cover valid refresh/expiry/mined/conflict/tamper and corrupt-blob
behavior; they do not inject a crash at every commit boundary.

### 2.13 Peer scoring, rate limiting and bans (INV-24)

The scoring table is a map from remote address string to an integer score,
event count and optional ban expiry. The transition is deterministic:
`ValidMessage` adds 1 unless the score is already below the ban threshold
(then no reward), capped at 200; `InvalidMessage` and `RateLimited` subtract
25; `HandshakeFailure` subtracts 10. After each event, a score at or below 0
with no active ban sets a 3,600 s `banned_until` and increments the ban
counter. Operator `ban` sets the score to at most −25 and a caller-supplied
positive duration. The inbound accept loop checks the banned table before
incrementing the pending-slot counter and refuses banned identities. The
token bucket is per connection: it starts with capacity `burst`, refills at
`messages_per_sec`, and a message that arrives when the bucket is empty drops
the connection and records a rate-limited event. Therefore an attacker who
keeps one accepted address is eventually penalized at the configured rate,
but the enforcement is address-keyed and per-connection; it is not an
identity-authenticated Oracle. Source-port rotation changes the key (the
address string includes the port), so the argument does not extend to a
rotating attacker. The tests exercise penalties, ban refusal, disabled
limiting, operator ban, expiry and persistence; they do not establish
Sybil resistance.

### 2.14 Partition recovery (INV-25)

On a new peer, the node requests headers first when the peer is higher and
requests headers around its own tip when heights are equal/lower but tips
differ. `handle_headers` validates version, height continuity, parent links,
timestamps, expected difficulty and PoW for the prefix of a batch, then
requests bodies for unknown blocks (batched `GetBlocks` if the prefix extends
the active tip, per-hash `GetBlock` for side branches, capped per batch). It
stores every valid block, including side branches, and applies fork choice by
cumulative work with a lower-hash tie-break. If the best tip differs, the
common ancestor determines replacement depth. Depth greater than 12 triggers
the finality halt; depth at most 12 proceeds to `set_canonical_chain`, rebuilds
the state, rebuilds the mempool from still-valid pending and disconnected-block
transactions, persists, and resumes sync. So the healing property is
conditional: it guarantees the heaviest valid chain within the finality depth
is adopted, not that arbitrary partitions heal. A losing branch of 13 or more
blocks is a halt case. The v0.6 test uses an 18-block chain against a 2-block
fork and also verifies post-heal transaction relay and block sync. The
headers-first property is separately tested; no test exercises a partition
deeper than 12 that must halt on healing.

### 2.15 SPV transaction and header validation (INV-26, INV-27)

SPV transaction validation is a predicate over one transaction and a claimed
height, with no UTXO set. Coinbases call the full coinbase validator.
Regular transactions check version, non-coinbase fields, input/output counts,
ring lengths in 8..=32, fee tier, stealth keys, non-identity commitments,
fee commitment and threshold, fee proof, input commitment/key-image encoding,
intra-transaction key-image uniqueness, and the group balance equation.
Output range proofs plus the fee proof are passed to the same
`verify_range_batch` used by full nodes. The batch lemma of §2.10 gives
exactly the conjunction of individual range verifications (an empty batch is
accepted vacuously). The separate `verify_tx_proofs_batch` helper iterates
proofs in order and stops at the first failing proof; it is not a parallel
batch across proofs. The missing
checks (CLSAG, ring existence/maturity, cross-transaction key-image reuse)
are exactly what a header-only client cannot evaluate; the invariant is
therefore a validated subset, not full transaction validity. A proof for a
txid binds the txid, accepted header at the claimed height, header's Merkle
root and branch; a malicious peer cannot change the transaction while keeping
the same txid/root.

For headers, `sync_headers` sends `GetHeaders` for the next 64-header batch,
and while validating that batch sends the next request only if the peer's
advertised height reaches the prefetch point. TCP delivers responses in
order, so a returned `Headers` corresponds to the next unread request. Every
header in the current batch still passes `validate_next_header` before being
pushed; on the first failure the function returns and leaves the prefix
already validated. Thus pipelining changes only when the request is sent, not
which headers are accepted. If a peer under-delivers before its advertised
height, the next prefetched header position will be discontinuous and fails
as a broken chain. The prefetch window is one batch; no unbounded buffer is
introduced. The integration test exercises header sync, but there is no
dedicated negative test for the pipelined under-delivery path.

### 2.16 Schema v4 migration (INV-28)

`migrate_v3_to_v4` opens the database, checks the stored schema version is 3,
and starts one SQLite transaction. It counts the chain rows and the finality
halt row for its report, creates the three new tables with
`CREATE TABLE IF NOT EXISTS`, inserts the schema-migration audit row, updates
`meta.schema_version` to 4 and `meta.schema_migrated_from` to 3, then commits.
Because SQLite DDL is transactional, a failure before commit rolls the schema
back; the code performs no destructive DDL on v3 chain tables. The test
constructs a schema-3 database, asserts a direct open is refused, runs the
migration, verifies preserved counts, halt, operator meta and integrity, and
asserts a second run is refused. This is a design argument plus a happy-path
test; there is no injected crash at the DDL/commit boundary. The v2→v4 path
is intentionally different: it archives v2 chain tables and requires a fresh
sync because v2 blocks are not valid v0.3+ blocks. Schema 1 is rejected.

## 3. Formal-tool status and counterexample hunting

* **Kani / Prusti / Creusot:** Kani was not run because the tool was
  unavailable in this environment; the other tools were not used either. The
  v0.7.0 `FormalVerificationHarness` register (`crates/kostacon-audit`)
  records FV-01..FV-04 as test-backed `HypothesisPassed` and FV-05..FV-08 as
  Kani `NotRun` with committed inline `#[cfg(kani)]` harnesses. Prusti
  non-applicability is documented in
  [FORMAL_VERIFICATION.md](FORMAL_VERIFICATION.md). No bounded
  model-checking, deductive-verification or machine-checked claim is made.
  The manual arguments above are reasoning, not proof.
* **Proptest:** crypto properties are in
  `crates/kostacon-crypto/tests/properties.rs` and
  `hardening_properties.rs`; decoy properties in
  `crates/kostacon-wallet/tests/decoy_properties.rs` and the decoy module
  tests; PoUW matmul properties in `crates/kostacon-core/src/consensus.rs`
  (feature-gated). They search random inputs, not all inputs.
* **Differential tests:** `crates/kostacon-crypto/tests/differential.rs`
  compares CLSAG/Bulletproofs/Pedersen/Schnorr against independent
  equation-level verifiers; `v6_batch_ring.rs` compares the batch API with
  single verification and checks the lowest failing index; the v0.6 PoUW
  kernel test compares against an independent schoolbook loop.
* **Statistical tests:** decoy age distributions are checked with Pearson
  chi-square and Kolmogorov-Smirnov tests over up to 100,000 samples, with
  explicit thresholds. These detect large deviations under the stated
  synthetic distributions; they cannot prove real-spend anonymity.
* **Deterministic fuzzing:** `crates/kostacon-node/tests/fuzz_corpus.rs`
  replays and mutates transaction/block/frame/RPC corpus artifacts, asserting
  rejection/error instead of panic. A v0.6 batch target in
  `fuzz/fuzz_targets/batch.rs` asserts the range batch equals the conjunction
  of independent verifiers for up to 32 items. Coverage-guided libFuzzer
  targets require external crates/network.
* **Known limits:** no proof of the Bulletproofs/CLSAG implementations against
  their specifications beyond manual review and tests; no proof of liveness,
  fairness or network-level anonymity; no side-channel/constant-time
  verification of the whole application; no formal model of SQLite, the
  thread pool or the P2P scheduler.

## 4. Invariant-to-test traceability

`docs/TRACEABILITY.md` maps release requirements and the v0.6/v0.7 deltas to
modules, concrete test names and documentation sections. For the register
above, test names are the ones used by `cargo test -- --list`; cfg-gated tests
(`pouw`, `tor`, `tls`, `cover_traffic`) require the corresponding feature when
not enabled by default. INV-17 through INV-28 keep their v0.6 numbers; INV-29
through INV-36 are the v0.7.0 additions. INV-1 through INV-16 keep their
numbers so earlier traceability rows remain meaningful.

## 5. v0.6 verification update

v0.6 adds positive and negative evidence without changing the core
value-conservation, key-image or CLSAG relation. The short form:

| ID | Positive evidence added or confirmed | Negative / boundary evidence added or confirmed |
|---|---|---|
| INV-17 | `wallet_driven_calibrated_decoy_chi_square_100k_samples`; `calibrated_decoy_ages_match_actual_gamma_output_distribution_100k`; `calibrated_policy_respects_temporal_window_and_jitter` | `prop_immature_and_future_outputs_have_zero_weight`; `prop_selection_never_returns_real_inputs`; `prop_selection_fails_when_pool_is_too_small`; small-chain fallback has no dedicated test |
| INV-18 | `ring_size_constants_cover_default_min_max_and_offered_sizes`; `wallet_builds_valid_transactions_for_ring_sizes_8_16_and_32`; `wallet_degrades_ring_on_a_small_chain_but_never_below_eight` | `fixture_transaction_is_valid_and_ring_policy_edges_are_rejected`; `oversized_ring_is_rejected_by_single_and_batch_verifiers`; `prop_clsag_policy_boundaries` |
| INV-19 | `clsag_batch_matches_single_verification_for_rings_8_16_and_32`; `range_batch_matches_single_verification_for_valid_and_tampered_proofs`; `prop_batch_equals_all_singles_for_clsag`; `prop_batch_equals_all_singles_for_range_proofs` | Tampered signature/key-image/commitment/proof assertions; `clsag_batch_accepts_mixed_ring_sizes_and_reports_lowest_failure`; fuzz target in `fuzz/fuzz_targets/batch.rs` |
| INV-20 | `one_time_subaddresses_are_distinct_and_reject_reuse`; `one_time_subaddresses_have_no_shared_linkability_tag`; `one_time_subaddress_public_keys_pass_uniformity_chi_square` | Reuse/allocated-index/main-address assertions in those tests; main-only watch case in `watch_only_wallet_scans_subaddresses_and_cannot_spend` |
| INV-21 | `watch_only_wallet_scans_subaddresses_and_cannot_spend`; `watch_only_rpc_scans_balances_multi_address_and_refuses_spend` | Wrong/foreign view key, tampered range proof, `watchonlysend` refusal and after-restart absence in those tests |
| INV-22 | `rbf_replaces_identical_inputs_only_with_strictly_higher_fee_tier` | Equal/lower tiers and non-identical input sets in that test; `rbf_rejects_conflicting_input_sets`; `rbf_replacement_failure_leaves_original_intact` |
| INV-23 | `mempool_snapshot_roundtrip_preserves_order_counters_and_file_format`; `mempool_restore_drops_expired_and_now_conflicting_transactions`; `mempool_snapshot_restore_drops_invalid_entries_and_keeps_counters` | Corrupt file, wrong version, expired, mined, tampered and corrupt SQLite blob assertions; `mempool_survives_restart_and_recovers_from_expired_or_corrupt_snapshot` |
| INV-24 | `rate_limit_drops_connection_penalizes_score_and_eventually_bans`; `disabled_rate_limit_allows_bursts`; `operator_ban_is_enforced_and_scores_can_be_persisted_and_reloaded`; `peer_bans_and_scores_persist_across_restart` | Banned-inbound refusal, score threshold, bounded events and expiry in those tests; `scoring_events_are_bounded_and_expire_after_ban_window` |
| INV-25 | `partitioned_nodes_heal_to_the_heaviest_chain_and_resume_sync`; `headers_first_validates_before_requesting_bodies` | Deep-reorg halt in `deep_reorg_halts_and_shallow_reorg_succeeds`; no 13+-block partition-healing test |
| INV-26 | `spv_syncs_headers_fetches_proof_and_recognizes_confidential_output` | Tampered range proof/txid/root and foreign-wallet assertions; `rejects_tampered_branch_index_or_count` |
| INV-27 | `spv_syncs_headers_fetches_proof_and_recognizes_confidential_output` | No dedicated pipelining under-delivery/invalid-batch test; normalized header validation tests cover the predicate |
| INV-28 | `schema_v3_to_v4_migration_is_in_place_and_preserves_chain_data` | Direct-open refusal and second-migration refusal in that test; `schema_v1_database_is_rejected_with_explicit_migration_error`; v2 path in `schema_v2_database_requires_explicit_migration_which_archives_and_resets_chain` |

**Ring-size clarification (updated).** Earlier v0.4 notes described ring 32 as
rejected; that is no longer the v0.6 policy. The CLSAG primitive accepts
2..=32, consensus policy accepts **8..=32**, the default is **16**, and
wallets offer 8/16/32. The v0.4 property test named
`prop_clsag_valid_for_rings_8_to_16` is retained with its original name but its
range now follows `MAX_RING_SIZE` = 32. The over-size rejection test is
`oversized_ring_is_rejected_by_single_and_batch_verifiers` (33 members), and
`fixture_transaction_is_valid_and_ring_policy_edges_are_rejected` checks 1
and 33.

**No machine-checked proof.** Kani was not run (tool unavailable), and no
Prusti/Creusot or other mechanized verification was performed. The v0.6
evidence is manual proof sketches plus property, differential and statistical
tests. Coverage, mutation and nightly fuzz-campaign results are CI artifacts,
not values asserted by this document; the offline environment did not have
the external cargo tools. A green v0.7.0 release gate requires those jobs; no
external audit has been commissioned, and neither is claimed here.

## 6. v0.7.0 verification update

v0.7.0 changes no cryptographic construction or wire encoding. It adds eight
internal-review fixes (AUD-001..AUD-008), bounded hardening in RPC/P2P/SPV,
off-chain testnet operator services, and an honest audit/freeze gate. The new
invariants are:

| ID | Invariant | Primary enforcement | Evidence |
|---|---|---|---|
| INV-29 | RBF replacement capacity failure is atomic: the original transaction and old-to-new mapping are unchanged if a capacity eviction cannot make room. | `crates/kostacon-core/src/mempool.rs` (`replace` capacity planning before mutation) | `rbf_byte_capacity_eviction_failure_keeps_original_and_mapping` (`v7_mempool_hardening`) |
| INV-30 | RBF replacement history (`replaced_by`) never exceeds `MAX_RBF_HISTORY = 1024` on insertion, snapshot, restore, SQLite load or file load; pruning is deterministic by old-txid order. | `mempool.rs` (`trim_rbf_history`/`snapshot`/`restore_snapshot_at`), `kostacon-storage` load path | `rbf_history_is_bounded_on_snapshot_restore_and_load`; `mempool_snapshot_load_rejects_wrong_version_and_bounds_rbf_history` |
| INV-31 | Mempool snapshots with an unknown `version` are rejected without mutating live state; JSON encoding of `replaced_by` is a lossless lowercase-hex string map within schema v4. | `mempool.rs` (`from_snapshot`, `replaced_by_hex`, `MEMPOOL_SNAPSHOT_VERSION`), `kostacon-storage` mempool meta save/load | `snapshot_version_is_enforced_on_load_restore_and_from_snapshot`; `mempool_snapshot_load_rejects_wrong_version_and_bounds_rbf_history` |
| INV-32 | RPC limits hold: batches reject >64 items and charge every item to the rate limiter; concurrent connections are capped at 64; request/TLS reads have absolute deadlines (HTTP 408); wallet-read/chain-info and secret/irreversible methods require mTLS when configured. | `crates/kostacon-rpc/src/lib.rs` (`MAX_BATCH_ITEMS`, `MAX_CONCURRENT_CONNECTIONS`, `REQUEST_DEADLINE`, `TLS_HANDSHAKE_DEADLINE`, `ADMIN_METHODS`) | `batch_items_are_capped_and_charged_against_the_rate_limit`; `mtls_is_required_for_admin_methods_only`; `jsonrpc_single_batch_and_errors`; `rate_limit_returns_429_with_retry_after_and_health_bypasses_it` |
| INV-33 | P2P readers allocate from received bytes only and release large decoded buffers; `Version.listen_addr` is ≤128 bytes and syntax-validated without DNS; gossip accepts only IP literals and valid v3 `.onion` addresses; frame length 0 or >`MAX_FRAME_BYTES` is rejected. | `crates/kostacon-net/src/protocol.rs` (`FrameReader`, `validate_message`, `MAX_LISTEN_ADDR_BYTES`), `transport.rs` (`is_valid_peer_addr`, `is_valid_listen_addr`) | `frame_reader_never_preallocates_from_an_untrusted_length`; `frame_reader_releases_a_large_buffer_after_decoding`; `version_listen_addr_length_and_format_are_enforced`; `host_port_and_onion_validation`; `v7_net_properties` property suite |
| INV-34 | SPV consults the verified-proof cache only after txid binding, header lookup and full Merkle branch/index/count verification; future header timestamps beyond drift and duplicate ring members are rejected. | `crates/kostacon-spv/src/lib.rs` (`verify_and_cache` ordering, timestamp predicate, duplicate-ring check) | `spv_syncs_headers_fetches_proof_and_recognizes_confidential_output`; `spv_header_rejects_timestamp_beyond_future_drift_bound`; `spv_validation_rejects_duplicate_ring_outpoints_without_a_utxo_set` |
| INV-35 | Testnet operator services enforce their trust boundary: faucet validates the address, persists per-address cooldown/hourly cap before sending, rolls back on send failure, fails closed on corrupt state and holds no keys; explorer is read-only and calls only allowlisted public RPCs with no wallet/balance reads; health exits non-zero on unhealthy/halted/protocol-mismatched targets; compiled-in seed/DNS defaults are reserved, not asserted live. | `crates/kostacon-testnet/src/{config,faucet,explorer,health,http}.rs`; `kostacond` testnet preset in `crates/kostacon-node/src/main.rs` | `kostacon-testnet` unit/HTTP tests (`cooldown_and_retry_after_are_exact`, `rate_limit_survives_restart`, `failed_send_rolls_back_the_reservation`, `corrupt_state_fails_closed`, `status_is_allowlisted_and_calls_only_public_methods`, `address_balance_is_explicitly_unsupported`, `halted_node_is_unhealthy_even_if_http_200`) and node preset tests |
| INV-36 | Audit/freeze honesty: `AuditReport::unaudited_v070()` reports `NotCommissioned`/`UnauditedTestnet`, `is_audited_release() == false`, `proven_count() == 0`; an audited claim fails closed without a completed audit, report URL and fixed/tested serious findings; frozen protocol/wire/RPC/schema versions are pinned and changes require an explicit hard fork plus CHANGELOG entry. | `crates/kostacon-audit/src/lib.rs` (`AuditReport::assess`, `FormalVerificationHarness::validate`, `AuditScope::v070`); `docs/PROTOCOL_FREEZE.md` | `kostacon-audit` tests (`unaudited_default_is_never_reported_as_audited`, `open_critical_or_high_finding_blocks_the_audited_claim`, `fixed_high_finding_needs_a_regression_test`, `formal_register_is_complete_and_honest_about_not_run_proofs`, `scope_pins_frozen_versions_from_the_crates`) |

**v0.7.0 non-claims.** The AUD-001..AUD-008 fixes are internal-review
findings, not external-auditor findings. The property, differential and
statistical suites sample inputs and do not prove unbounded claims. Kani,
Prusti, cargo-fuzz, cargo-mutants and cargo-llvm-cov were unavailable offline;
their CI workflows are defined but no local numeric result is claimed.

