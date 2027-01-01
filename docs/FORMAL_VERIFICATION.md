# KoStacon v0.7.0 — Formal Verification Status

> **No machine-checked proof is claimed for v0.7.0.** Kani and Prusti were not
> available in the packaging environment. Four bounded Kani harnesses are
> committed but **not run** (`NotRun`); the remaining obligations are covered
> by property, differential and statistical tests (`HypothesisPassed`), not by
> unbounded proofs. See [AUDIT_REPORT.md](AUDIT_REPORT.md) and
> [AUDIT_PACKAGE.md](AUDIT_PACKAGE.md) for the release posture.

## 1. Status at a glance

| Field | Value |
|---|---|
| Structured register | `FormalVerificationHarness::v070()` in `crates/kostacon-audit/src/lib.rs` |
| Obligations | 8 (`FV-01` .. `FV-08`) |
| Proven by model checker | **0** |
| Property/differential/statistical hypotheses passed | 4 (`FV-01` .. `FV-04`) |
| Tools configured but not run | 4 Kani obligations (`FV-05` .. `FV-08`) |
| Prusti obligations | 0 (documented non-applicability, see §3) |
| Fully machine-checked? | **No** (`is_fully_machine_checked() == false`) |
| Packaging toolchain | rustc 1.99.1 / cargo 1.99.1; Kani, Prusti, cargo-fuzz, cargo-mutants and cargo-llvm-cov unavailable offline |

The register is validated by `cargo test -p kostacon-audit`. A unit test
asserts `proven_count() == 0`, that at least one Kani obligation has outcome
`NotRun`, and that at least one property obligation has outcome
`HypothesisPassed`.

## 2. Obligation register (FV-01 .. FV-08)

| ID | Invariant / obligation | Method | Outcome | Command | Notes |
|---|---|---|---|---|---|
| FV-01 | Pedersen commitment balance: `sum(inputs) = sum(outputs) + fee` | Property test | HypothesisPassed | `cargo test -p kostacon-crypto --test properties --test differential` | Homomorphism/validation fixtures; not an unbounded proof over Ristretto255 group arithmetic. |
| FV-02 | A key image cannot be accepted twice by chain state or mempool | Property test | HypothesisPassed | `cargo test -p kostacon-core --test consensus_properties` | Stateful across SQLite, mempool and block connection; bounded state-transition tests plus manual argument. |
| FV-03 | CLSAG verifies iff the signature is valid (completeness/soundness) | Differential test | HypothesisPassed | `cargo test -p kostacon-crypto --test differential --test properties` | Generated signatures over supported ring sizes and independent reference equations, including negative mutations. No cryptographic proof claimed. |
| FV-04 | Batch verification accepts exactly the all-valid input and reports the lowest failing index | Property test | HypothesisPassed | `cargo test -p kostacon-crypto --test v6_batch_ring` | Bounded batches with valid/mutated CLSAG and Bulletproof items, mixed ring sizes and worker panics. Thread interleavings are not formally verified. |
| FV-05 | `RangeProof::is_well_formed` accepts exactly the fixed IPA round shape (6 left + 6 right for 64-bit proofs) | Kani model check | **NotRun** | `cargo kani -p kostacon-crypto --harness proof_range_proof_shape` | Harness committed inline at `crates/kostacon-crypto/src/lib.rs` (`#[cfg(kani)] mod formal_verification`). Not executed here. |
| FV-06 | Block subsidy never exceeds the initial subsidy and reaches zero | Kani model check | **NotRun** | `cargo kani -p kostacon-core --harness proof_block_subsidy_bounded` | Harness committed inline at `crates/kostacon-core/src/lib.rs`. Not executed here. |
| FV-07 | Fee-tier lookup returns the highest affordable tier and never exceeds `MAX_FEE_TIER` | Kani model check | **NotRun** | `cargo kani -p kostacon-core --harness proof_fee_tier_bounds` | Harness committed inline at `crates/kostacon-core/src/lib.rs`. Not executed here. |
| FV-08 | `batch_workers` returns 1 for empty/singleton batches and at most `len` for larger batches | Kani model check | **NotRun** | `cargo kani -p kostacon-crypto --harness proof_batch_workers_bounded` | Harness committed inline at `crates/kostacon-crypto/src/lib.rs`; pure helper `batch_workers_for` was split out to make the harness tractable. Not executed here. |

The harness source paths are inline `#[cfg(kani)]` modules, not separate
`formal_verification.rs` files. This matches the scope strings in
`crates/kostacon-audit/src/lib.rs`.

## 3. Why some obligations are not Kani/Prusti targets

### 3.1 Ristretto255 / CLSAG / Bulletproofs arithmetic

Kani is a bit-precise bounded model checker. Curve25519-dalek field and group
operations use wide arithmetic, inversion, square roots and non-linear
relations; the resulting SAT queries for full CLSAG or Bulletproof equations
are not tractable for this project. The project therefore does **not** claim a
machine-checked proof of the cryptographic constructions. Instead:

* `crates/kostacon-crypto/tests/properties.rs`,
  `hardening_properties.rs` and `differential.rs` exercise CLSAG, range
  proofs, commitments, stealth/subaddresses and key images with generated
  inputs and independent reference equations;
* negative/mutation tests require tampered proofs and signatures to reject;
* the manual security argument is recorded in
  [INVARIANTS.md](INVARIANTS.md) and [SPEC.md](SPEC.md).

### 3.2 Stateful consensus, mempool and storage invariants

Key-image uniqueness, mempool persistence/RBF and chain-state transitions are
stateful across SQLite, in-memory maps and block connection. They are not pure
functions and cannot be stated to Kani without an abstract state machine that
would be larger than the covered code. They are covered by:

* consensus/state-transition tests and property suites in `kostacon-core`;
* mempool/snapshot regressions in
  `crates/kostacon-core/tests/v7_mempool_hardening.rs` and
  `crates/kostacon-storage/tests/sqlite.rs`;
* integration/load and adversarial tests in `kostacon-node`.

The AUD-001..AUD-004 fixes are regression-tested; see
[AUDIT_REPORT.md](AUDIT_REPORT.md).

### 3.3 Prusti

Prusti deductive verification was not used in v0.7.0:

* Prusti is tied to specific nightly Rust toolchains and was not available in
  the offline packaging environment;
* its contract language is a poor fit for the dominant obligations (curve
  arithmetic through external crates, SQLite/IO, thread pools and
  serde-based wire parsing);
* adding proof annotations without executing the verifier would not produce
  evidence and could mislead readers.

This is a documented non-applicability, not a claim that Prusti is impossible.
A future release may add Prusti contracts for pure scalar/bounds helpers if a
pinned toolchain is available in CI.

### 3.4 Kani harness local status

The Kani harnesses are compiled only under `cfg(kani)` and are not part of the
default cargo test build. In this environment:

```text
$ kani --version
kani: command not found
$ cargo kani --version
error: no such command: `kani`
```

The nightly workflow defines a `formal` job (`cargo kani -p kostacon-crypto`
and `cargo kani -p kostacon-core`) for CI where Kani is installed. Its results
are not available in this packaging environment, so every Kani obligation
remains `NotRun`. If CI later succeeds, this document and
`FormalVerificationHarness::v070()` must be updated with the exact command
output and commit before changing an outcome to `Proven`.

## 4. Test evidence used as fallback

| Area | Suites / tests |
|---|---|
| Crypto properties and differential checks | `crates/kostacon-crypto/tests/properties.rs`, `hardening_properties.rs`, `differential.rs` |
| Batch equivalence and ring policy | `crates/kostacon-crypto/tests/v6_batch_ring.rs`, `v6_batch_ring` property cases |
| Consensus properties and PoUW | `crates/kostacon-core/tests/consensus_properties.rs`, `v6_core` |
| Parsers and build/consensus determinism | `crates/kostacon-core/tests/parser_properties.rs` |
| P2P framing and address validation | `crates/kostacon-net/tests/parser_properties.rs`, `frame_bound_probe.rs` |
| Mempool/RBF/snapshot hardening | `crates/kostacon-core/tests/v7_mempool_hardening.rs`, `crates/kostacon-storage/tests/sqlite.rs` |
| Decoy properties and 100k statistical runs | `crates/kostacon-wallet/src/decoy.rs`, `crates/kostacon-wallet/tests/decoy_properties.rs`, `v6_privacy_stats.rs` |
| Cover-traffic distribution | `crates/kostacon-node/tests/v6_features.rs` (feature `cover_traffic`) |

These are sampled/property tests and statistical checks. They do not prove
universal correctness; passing them only means no counterexample was found
within the generated inputs and seeds. Consult
[docs/TEST_PLAN.md](TEST_PLAN.md) for the exact test procedures and
CI-invoked commands.

## 5. Reproducing the status

```sh
# Machine-readable register and honesty gate
cargo test --locked -p kostacon-audit

# Fallback property/differential suites referenced above
cargo test --locked -p kostacon-crypto --test properties --test hardening_properties --test differential
cargo test --locked -p kostacon-core --test consensus_properties --test parser_properties
cargo test --locked -p kostacon-net --test parser_properties --test frame_bound_probe
cargo test --locked -p kostacon-core --test v7_mempool_hardening

# Only on a machine with Kani installed (not run in packaging):
cargo kani -p kostacon-crypto
cargo kani -p kostacon-core
```

No output from the last two commands is claimed in this package.

## 6. Exit criteria for a future "proven" claim

Before any outcome in this register may change from `NotRun` or
`HypothesisPassed` to `Proven`:

1. pin and install Kani (or Prusti) in CI and record the exact tool version;
2. execute every listed harness on the exact release commit;
3. attach the command output and artifact to the release evidence;
4. update this register and `FormalVerificationHarness` in the same change;
5. keep non-proven area statements in README/SECURITY/AUDIT_PACKAGE honest —
   proving one bounded helper does not prove endpoint security.

Until then, the formal-verification result for v0.7.0 is: **0 proven, 4
test-backed hypotheses passed, 4 Kani obligations not run.**
