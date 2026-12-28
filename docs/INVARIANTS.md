# KoStacon v0.3.0 — Protocol Invariants and Verification Notes

This document records the protocol invariants that the v0.3.0 code is intended
to preserve, where each is enforced, the manual proof sketch or assumption
behind it, and the tests that exercise it. The proofs are **human-written
reasoning**, not machine-checked proofs. Kani or another formal tool was not
available in the offline release environment and was not run; this is an
explicit audit gap. The Rust crates forbid `unsafe` code, and arithmetic that
depends on consensus bounds is checked or range-limited as described below.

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

## 1. Invariant register

| ID | Invariant | Primary enforcement | Tests (non-exhaustive) |
|----|-----------|---------------------|------------------------|
| INV-1 | Every output value and the hidden fee delta lies in `[0, 2^64)`; no negative, wrapped or trivially overflowing value is accepted. | `BulletproofRangeProof::verify` in `core::validation` for every output and fee offset | `range::tests::logarithmic_range_proof_accepts_boundaries_and_is_compact`, `range::tests::tampering_wrong_commitment_and_replay_against_shifted_commitment_fail`, `properties::bulletproofs_accept_every_value_and_reject_shifted_or_tampered` |
| INV-2 | For every regular transaction, `sum(C_in) = sum(C_out) + C_fee` in the Ristretto group; under A3 this prevents a net value increase. | `validate_regular_transaction` after proof checks | `properties::pedersen_homomorphism_and_binding`, `integration` (balance/tamper), `wallet` double-spend/balance tests |
| INV-3 | Each block has exactly one coinbase, it commits to exactly `block_subsidy(height)` and cannot carry inputs/fees; total supply is bounded by the subsidy schedule. | `validate_coinbase`, `validate_block`, `Block` structure | `coinbase::tests::coinbase_proof_binds_height_subsidy_and_pubkey`, `crypto` coinbase/wallet tests, genesis tests |
| INV-4 | A one-time output can be spent at most once on the active chain and at most once in the mempool/candidate block. Key images are globally unique and deterministic per `(x,P)`. | CLSAG key image `I = x Hp(P)`; checks in validation, mempool, chain state, storage | `ring::tests::key_image_is_deterministic_and_rerandomized_input_does_not_change_it`, `properties::key_image_is_deterministic_and_bound_to_key`, integration mempool+chain double-spend tests |
| INV-5 | A CLSAG signature cannot be produced for a ring without the real one-time spend key and the commitment difference; altering the message, ring, key image, `C_in`, `D` or a response invalidates it. | `ring::sign`/`ring:verify` equations and canonical encodings | `ring::tests::valid_clsag_verifies_*`, `ring::tests::signer_must_know_*`, `properties::clsag_verifies_for_random_rings_indices_and_messages` |
| INV-6 | Ring decoys are mature (age >= 10), unique within a ring, never any real input of the transaction, and selected with CSPRNG randomness weighted by the gamma law rather than "the newest outputs". | `wallet::decoy::decoy_weight`, `select_decoys`, `Wallet::build_transaction` | `decoy::tests::*` (PDF/mode, empirical chi-square, exclusion, maturity, sample-age distribution, proptest), `wallet` decoy tests |
| INV-7 | The public fee tier is within `0..=4` and the hidden fee covers that tier's threshold (`fee >= threshold(tier)`), so tiers cannot be claimed without paying. | `validate_regular_transaction` fee commitment offset + range proof | `wallet::tests::configurable_ring_size_and_higher_fee_tier`, integration tampered fee proofs, `properties` range tests |
| INV-8 | Dandelion++ does not ship the origin identity or a source address in stem/fluff messages; with an honest stem path, the origin is not the direct sender of the first fluff seen by nodes outside the path. This is probabilistic, not a deterministic secrecy invariant. | `Network::relay_transaction`, `pick_stem_forward`, `NodeService::handle_stem/fluff`; message fields are `{tx,hops}` / `{tx}` | `network` epoch/p_fluff tests; node 5-node `dandelion_stem_chain_then_fluff_hides_origin` |
| INV-9 | A finality-depth reorg attempt never switches the active chain, persists a halt record, and the halt keeps refusing blocks/transactions/mining until an explicit confirmed reset and remains across restart. | `NodeService::import_block_locked`, `open_with_wallet_password`, `storage` finality table, RPC `resetfinalityhalt` | `service::tests::deep_reorg_halts_and_shallow_reorg_succeeds`, `service::tests::finality_halt_survives_restart_and_needs_confirmed_reset`, `sqlite::tests::finality_halt_is_persisted_*` |
| INV-10 | Canonical chain state is committed atomically; on reopen, storage agrees with the decoded block tree, commitments/proofs, key images, and `pouw_root`. | SQLite transactions in `set_canonical_chain`, `check_integrity` | `sqlite::tests::reorg_rebuilds_canonical_state_*`, `sqlite::tests::extended_integrity_detects_*`, `sqlite::tests::persists_blocks_*` |
| INV-11 | A PoUW block header is accepted only if its `pouw_root` recomputes from the derived matrices/product for its nonce and all bound header fields, and its Blake3 target hash meets the declared leading-zero target. Difficulty is the active engine's LWMA/cost-aware LWMA value. | `PouwEngine::verify_pow`, `pouw::expected_pouw_root`, `target_hash`, `validate_block`, `expected_difficulty_bits` | `consensus::tests::pouw_*`, `prop_pouw_matmul_matches_independent_wide_reference`, `pouw_feature::tests::*`, `service` engine wiring |
| INV-12 | Encrypted wallet files never expose the seed/mnemonic in plaintext; wrong password and any ciphertext/salt/nonce tamper fail authentication; the daemon requires a password unless the explicit plaintext opt-in is present. | `Wallet::encrypt_json*`/`decrypt_json`, `save_encrypted*`, `NodeService::open_*`, CLI policy | `wallet::tests::mnemonic_restore_and_argon2id_encrypted_wallet`, `default_argon2id_parameters_are_strong_and_enforced`, node wallet encryption/restart tests |
| INV-13 | An SPV inclusion proof is accepted only for the requested txid, an already-accepted header at its height, that header's block hash and Merkle root, a valid branch of the correct depth, and a structurally/confidentially valid transaction. | `SPVClient::verify_tx_proof`, `validate_spv_transaction`, `verify_merkle_branch` | `spv/tests/integration.rs`, Merkle tests, `fuzz_corpus` txproof frames |
| INV-14 | v0.2.0 chain/wire/RPC/storage artifacts are rejected explicitly at version boundaries, never reinterpreted as v0.3.0. Crypto `/v2` domains and BIP39 address derivation remain deliberately stable. | Version checks in validation, handshake, RPC parser, storage open, wallet version checks | legacy rejection tests in core, rpc, storage, wallet, integration |
| INV-15 | Optional cover traffic is a valid consensus transaction, moves a fixed amount back to the wallet, never runs unless compiled and explicitly enabled, and keeps the documented reserve (otherwise it skips). | `NodeService::emit_cover_traffic`, `COVER_TRAFFIC_RESERVE`, feature config | `v2_features::cover_traffic_*` (both feature states), mempool/mining assertions |
| INV-16 | A successful `getseed` requires proof of the node wallet password (or the explicit `SHOW_SEED` acknowledgement for a plaintext dev wallet); resetting a halt requires the exact reset phrase. | `NodeService::wallet_reveal_seed`, `reset_finality_halt`, RPC admin gate | `v2_features::wallet_rpc_export_import_*`, service halt restart test, RPC unit tests |

## 2. Selected proofs and proof sketches

### 2.1 Balance and inflation (`INV-1`, `INV-2`, `INV-3`, `INV-7`)

Let a regular transaction have input re-randomized commitments
`C_in,j = C_real,j + delta_j G`, output commitments `C_out,i`, and fee
commitment `C_fee`. The validation predicate checks equality in the
prime-order group:

`sum_j C_in,j = sum_i C_out,i + C_fee`.

Suppose the real inputs open as `v_in * H + y_in * G`, outputs as `v_out * H +
y_out * G`, and the fee as `f * H + y_f * G` (A3). Rearranging the equality
gives `(sum v_in - sum v_out - f) H = (sum y_out + y_f - sum y_in) G`. If the
scalar difference of values were non-zero, this would exhibit `log_G(H)`,
contradicting A1 (and the `delta_j G` terms cancel because the verifier
uses the published re-randomized `C_in` directly, while the wallet sets
`C_in = C_real + delta G` with the same `delta` used in CLSAG). Thus
`sum v_in = sum v_out + f` in `Z_l`. Because every `v_out` and `f` is proven
to be in `[0, 2^64)` (INV-1) and the group order `l ≈ 2^252` exceeds
`2^64 + 2^64`, the integer equality (not only modulo `l`) holds: there is no
wraparound inflation. The single-value proof for the fee offset
`C_fee - threshold(t) H` proves `f - threshold(t) in [0, 2^64)`, hence
`f >= threshold(t)` for `t <= 4` (INV-7). A coinbase has no inputs/fee; its one
output is bound to the height's public subsidy by the Schnorr equality proof
(INV-3), and one output must fit in `[0, 2^64)`; the subsidy schedule is a
deterministic function of height and is bounded. The block structure rejects
additional coinbases. Therefore accepted blocks cannot create value beyond
the schedule (given A1–A4).

The proof is a reduction-style manual argument, not a mechanized theorem. It
assumes the proof systems are sound; the serialized arithmetic
`u64` handling and overflow edges are exercised by property tests, but the
absence of an external proof-system audit is a residual risk.

### 2.2 Key images and double spend (`INV-4`)

For one-time public key `P = xG`, `Hp(P)` is a hash-to-point in the same
prime-order group. The key image is `I = x Hp(P)`. For a fixed `(x,P)` this is
deterministic, independent of ring, ring index and `C_in`. A signature under
CLSAG with real index `r` satisfies the verification equations and publishes
`I`; by CLSAG linkability (A5), any two accepting signatures for the same
`(P,x)` reveal the same `I`. The wallet can create `I` only using `x`.
Acceptance requires `I` not to be in the active chain's key-image set, not in
the mempool, and not duplicated in the transaction or earlier in the candidate
block. SQLite writes key images atomically with the canonical chain.

Consequently the same output cannot be spent twice in accepted blocks without
either breaking CLSAG linkability (A5) or finding two different
`(x,P)` openings for the same one-time output (A1). A reorg can re-expose an
output after a discarded spend; that is handled by finality depth 12 and
halt-on-deep-reorg, and is an explicit environmental caveat rather than a
break of the invariant on a single chain.

### 2.3 CLSAG unforgeability intuition (`INV-5`)

For the real index, `C_real - C_in = -delta G = z G`; the public `D = z Hp(P)`
lets the signer cancel `c mu_C (C_real - C_in)` and `c mu_C D` terms via
`s_real = a - c(mu_P x + mu_C z)`. The simulated decoy branches are uniform
`s_i` values. A forged signature that closes the challenge chain without a
real opening would require finding `(x,z)` for one member or a collision in
the random-oracle challenge; both are excluded by A1/A5. The implementation
additionally rejects non-canonical scalars and identity points and binds the
full ring, message, `C_in`, key image, `D`, and all member public keys and
commitments into the aggregation and round hashes. This is a standard
Fiat-Shamir argument adapted from the CLSAG paper; it is not a new proof and
has not been machine-checked.

### 2.4 Decoy distribution and exclusions (`INV-6`)

For a transaction at next height `h`, an output included at height `t` has age
`a = h - t`. The selector assigns weight
`w = Gamma-PDF(a; k=19.28, theta=1.0)` if `a >= 10`, else `0`. It builds the
pool of all state outputs with positive weight, removes every outpoint in the
real-input exclusion set, and draws without replacement proportional to `w`
(RNG uniform in `[0, sum w)` with swap-remove; the RNG is `OsRng` in
production). Therefore:

* an immature output has zero probability of selection;
* a real input has zero probability (explicit set removal) of appearing as a
  decoy;
* no output can appear twice (swap-remove);
* the marginal probability of each mature non-real candidate is `w / sum w`.

The tests compare the empirical distribution over many draws to the weights
with a chi-square test and check the mean/variance of the sampler. The gamma
law models the age distribution of spent outputs in Monero-style chains; it
is a heuristic for chain-reaction resistance, not a proved anonymity
guarantee. Maturity and exclusion are deterministic properties; distribution
fit is statistical and test-level.

### 2.5 PoUW header binding (`INV-11`)

The seed hashes all non-derived header fields except `pouw_root` plus nonce.
`A` and `B` are deterministic functions of that seed; `C=A*B mod p` is
deterministic; `pouw_root` commits to `seed` and every `C` entry. The Blake3
target hash includes `encode_header`, which includes `pouw_root`, nonce,
height, parent, Merkle root, timestamp, version and difficulty. Thus changing
any bound header field or nonce changes the seed/root and/or target input;
acceptance requires recomputing the expected root and meeting the target.
Difficulty is recomputed from parent headers under the same engine and must
equal the header field. The matmul property test compares the consensus kernel
to an independent `u128` reference on arbitrary small matrices. The engine
domain tag differs from SHA-256 PoW, and SHA-256 rejects nonzero `pouw_root`.

This is an exact-predicate argument, not a statement that the predicate is
economically useful or resistant to ASICs/outsourcing. It also does not claim
that the matrix product has ML value. `INV-11` covers deterministic
verification; the security of using this predicate for fork choice rests on
the target difficulty and on the coinbase/transaction rules above.

### 2.6 Finality-halt safety and persistence (`INV-9`)

On a candidate best tip whose active-chain replacement depth exceeds 12, the
fork-choice branch stores a reason, writes a `FinalityHaltRecord` through the
`Storage` trait, sets `inner.finality_halt`, and returns an error without
calling `set_canonical_chain` for the competing chain. Every block-import,
transaction-submit and mining entry checks the in-memory flag before
proceeding. `NodeService::open` loads `storage.load_finality_halt()` and
restores the flag before serving any request. Only
`reset_finality_halt("RESET_FINALITY_HALT")` clears the storage record and the
in-memory flag; other inputs fail. The active chain remains the pre-attempt
chain. This establishes the fail-closed persistence claim by construction.

One subtlety: the triggering side-branch block may already have been inserted
into the block archive before fork choice detected the too-deep reorg. It is
not active, and the halt prevents further imports; after a confirmed reset the
operator must still choose a safe branch (see `docs/TESTNET.md`). The node
does not automatically roll back or replay refused blocks.

### 2.7 Storage integrity (`INV-10`)

`set_canonical_chain` performs canonical/output/key-image updates in a single
SQLite transaction. `check_integrity` reads back all stored blocks and checks
their stored hash/height/parent/`pouw_root` against recomputation, validates
the canonical chain and derived outputs/key images, and verifies stored
commitments and range proofs. SQLite's own `PRAGMA integrity_check` is also
run. The tests inject corrupt commitment/range proof/key image rows and
expect an error, and test that a failed reorg leaves the previous state
intact. This detects the checked corruption classes; it is not a formal proof
of crash consistency of every SQLite/OS/filesystem combination.

### 2.8 Wallet encryption (`INV-12`)

The v3 envelope stores only the Argon2id parameters, random salt/nonce and
AES-256-GCM ciphertext. The key is derived with the stated Argon2id parameters
and the ciphertext is authenticated. Therefore any modification to the
envelope (cipher, KDF, params, salt, nonce, ciphertext) or a wrong password
fails before a `Wallet` is returned (A6). The plaintext payload is serialized
only inside the encryption routine. The daemon refuses to create/open a wallet
without a password unless the operator passed `--no-encryption`; an existing
encrypted file cannot be opened without the correct password. Atomic file
replacement during save is not implemented (residual risk).

## 3. Formal-tool status and counterexample hunting

* **Kani / Prusti / Creusot:** not available or run in the offline environment.
  No bounded model-checking claims are made. The manual arguments above are the
  formal-verification component of this release candidate.
* **Proptest:** crypto properties are in
  `crates/kostacon-crypto/tests/properties.rs`; decoy properties in
  `crates/kostacon-wallet/src/decoy.rs`; PoUW matmul properties in
  `crates/kostacon-core/src/consensus.rs` (feature-gated). They search random
  inputs, not all inputs.
* **Deterministic fuzzing:** `crates/kostacon-node/tests/fuzz_corpus.rs` replays
  and mutates transaction/block/frame/RPC corpus artifacts, asserting
  rejection/error instead of panic. Coverage-guided libFuzzer targets are
  provided but require external crates/network.
* **Known limits:** no proof of the Bulletproofs/CLSAG implementations against
  their specifications beyond manual review and tests; no proof of liveness,
  fairness or network-level anonymity; no side-channel/constant-time
  verification of the whole application; no formal model of SQLite.

## 4. Invariant-to-test traceability

`docs/TRACEABILITY.md` maps release requirements to concrete modules and test
names. For the invariant table above, the test names are the ones used by
`cargo test -- --list`; cfg-gated tests (`pouw`, `tor`, `tls`,
`cover_traffic`) require the corresponding feature when not enabled by
default.
