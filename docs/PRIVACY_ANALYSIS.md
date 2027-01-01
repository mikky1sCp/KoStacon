# KoStacon v0.6.0 — Quantitative Privacy Analysis

| Field | Value |
|---|---|
| Document date | 2026-12-31 |
| Scope | KoStacon v0.6.0 ("Protocol Depth & Hardening") measurements carried forward unchanged for v0.7.0 ("Audit & Stabilization"), testnet only |
| Audit status | **No external audit has been commissioned or performed.** This is an engineering analysis, not an assurance report |
| v0.7.0 note | No wallet, decoy, subaddress, cover-traffic or proof algorithm changed in v0.7.0; no new privacy campaign was run. The v0.6.0 quantitative results below remain the current evidence, and the v0.7.0 protocol surface is frozen ([PROTOCOL_FREEZE.md](PROTOCOL_FREEZE.md)) |
| Evidence | Inspected working tree of 2026-12-31 (HEAD `552fbaa` plus v0.6.0 working-tree changes); deterministic tests run on 2026-12-31 |
| Mainnet | **Not ready.** A separate independent audit is required before any mainnet consideration |

**Non-claims.** Nothing here proves anonymity, unlinkability or indistinguishability. KoStacon is **not** byte-compatible with Monero; "Monero-style" below describes a design idea (gamma-shaped decoy ages), not a wire format, key derivation or anonymity set. The two statistical runs below use synthetic chains, not KoStacon testnet or mainnet chain data.

## 1. Bottom line

* **Decoy selection is now age-first and wallet-side.** v0.6 calibrates `Gamma(k, theta)` to mature output ages and draws an **age** proportional to that density over the available ages, then a uniform output inside the chosen age bucket
  (`decoy.rs:342-453`). This fixes the v0.3 supply-normalisation bias where every output, rather than every age, carried a gamma weight. The old `select_decoys` remains in the crate for tests and property tests but is not called by
  `Wallet::build_transaction`.
* **The deterministic 100k test passes on its synthetic chain.** With 200,000 outputs drawn from `Gamma(32, 1)` (rounded, kept in ``10..=100``) and 100,000 decoys, calibration gives `k=31.836`, `theta=1.0055`; Pearson chi-square is `7.01`
  with `df=11`, limit `48.52`; discrete Kolmogorov-Smirnov gives `D=0.00309`, and the corrected KS helper yields the upper-tail `p=0.5492` (an earlier doubled/clamped version printed `p=1.0000`; that was a test-harness bug with no protocol impact, fixed in this release). The test shows the sampler and calibration are consistent with a known
  **output-age** law; it says nothing about real spend ages, a real chain or an adversary.
* **The temporal floor and cap are wallet policy, not consensus.** The 10-block minimum still lives. Decoy ages are capped at `max(10, floor(H/10)) + jitter`, jitter uniform in `0..=32` per wallet input. Real inputs are not age-restricted:
  an input older than the applicable cap is identifiable as the real spend if it appears in a ring, and a real spend far younger than the fitted output-age law gets little cover.
* **One-time subaddresses pass the stated linkability predicates.** For 4,096 per-index subaddresses no two share an encoding, ECDH view key, view public key or spend public key, and none shares one with the main address. SHA-256-extracted
  first-byte chi-square is `279.75` (view) and `232.75` (spend) with `df=255`, limit `435.67`. This is empirical evidence for one seed, not a proof of unlinkability.
* **Watch-only, cover traffic and batch verification have bounded claims.** Watch-only cannot know spend status (`spent` is always `None`) or produce key images. Cover traffic is a real, opt-in self-transfer (default 1 KST, configurable per node) that depends on
  spendable volume. Batch verification is a parallel fan-out of the unchanged individual checks, not algebraic batching; there is no proof aggregation.
* **Release posture.** Testnet only, no external audit. Mainnet requires the separate audit described in Section 12.

## 2. Scope, sources and method

This analysis covers the privacy-relevant behaviour of the v0.6.0 wallet and node code: decoy selection, one-time subaddresses, view-only scanning, optional cover traffic, and the batch-verification API. Network origin privacy (Dandelion++,
optional Tor) and general RPC/TLS hardening are out of scope except where they interact with the items above; see the v0.6.0 `docs/THREAT_MODEL.md` for the network discussion.

Primary sources inspected:

* `crates/kostacon-wallet/src/decoy.rs` — legacy `select_decoys`, `DecoyPolicy::calibrate`, `sample_decoy_age_from`, `select`, `default_max_decoy_age`, tests.
* `crates/kostacon-wallet/src/lib.rs` — per-index key derivation, `allocate_one_time_subaddress`, cached scan keys, `build_transaction` call site.
* `crates/kostacon-wallet/src/watch_only.rs` — view-key-only wallet and its balance semantics.
* `crates/kostacon-wallet/tests/v6_privacy_stats.rs` — 4,096-subaddress linkability and byte-uniformity tests.
* `crates/kostacon-wallet/src/decoy.rs:1041-1158` and `:897-1038` — the 100k decoy tests.
* `crates/kostacon-node/src/service.rs` — cover-traffic constants and amount configuration, `emit_cover_traffic`, watch-only scan.
* `crates/kostacon-node/tests/v6_features.rs` — cover-traffic shape/distribution and watch-only RPC tests.
* `crates/kostacon-core/src/validation.rs`, `crates/kostacon-crypto/src/{batch,ring,range}.rs`, `crates/kostacon-crypto/src/keys.rs`, `crates/kostacon-core/src/params.rs`.

The decoy and subaddress output lines quoted in Section 6 were reproduced on 2026-12-31 by executing the built debug test binaries; both tests returned `ok`. Line numbers refer to the inspected snapshot and may drift after edits. Where
older documents conflict with the code, the code wins. In the inspected working tree, `docs/THREAT_MODEL.md`, `docs/SPEC.md` and `docs/INVARIANTS.md` carry v0.6.0 updates (including `DecoyPolicy` in INV-6/INV-17); this analysis records the
privacy evidence and residual risks as of the snapshot.

## 3. Privacy surface and the node's trust boundary

| Surface | v0.6.0 mechanism | Main residual issue |
|---|---|---|
| Recipient | One-time stealth output keys; per-index one-time subaddresses | View-key disclosure; address reuse; wallet-side key handling |
| Sender | CLSAG ring, default 16, consensus accepts 8..=32 | Decoys are wallet-chosen and statistical; ring 8 is allowed |
| Amount and fee | Pedersen commitments, Bulletproofs, encrypted amounts, hidden fee tiers | Value guessing; fee tier is a coarse public bracket |
| Timing and origin | Dandelion++ stem/fluff; optional Tor; optional cover traffic (off by default) | Global network observer; cover-traffic patterns; out of scope here |
| Chain reader | View-key-only wallet; view-key scanning RPC | Cannot see spends; gross incoming balance; key management burden |

**The node does not choose or judge decoys.** `validate_tx` checks that each ring has 8..=32 members (`validation.rs:231-237`), that every member exists, that no outpoint repeats within a ring, that each member's `unlock_height` is at most
the inclusion height, that each key image is valid and unspent, that the CLSAG signatures verify (through the parallel batch helper), and that commitments balance (`validation.rs:238-306`). It has no rule for the decoy age distribution, the
calibration parameters, the temporal window or the jitter, and it cannot tell which ring member is real. The comments state the design explicitly: the wallet chooses decoys and the node only validates known, mature outputs
(`decoy.rs:468-469`).

Two consequences follow. First, every output (coinbase or regular) unlocks at `height + 10` (`params.rs:25-28`, `state.rs:35`), so the **10-block floor is enforced by consensus as maturity**, while the old-age cap is only a wallet policy.
Second, anonymity properties are properties of the released wallet and can be silently weakened by another wallet implementation, a configuration change or a bug; the network will still accept its rings. Consensus cannot be used as evidence
that decoy selection is honest.

## 4. Decoy selection in v0.6.0

### 4.1 Current wallet algorithm

`Wallet::build_transaction` (`lib.rs:1080-1274`) scans the chain, selects spendable owned outputs (largest first, up to 16 inputs), and for each real input builds a ring as follows:

1. **Candidate pool.** All `state.outputs` whose `unlock_height <= next_height`, where the service passes `next_height = state.height + 1`. Spent outputs remain eligible decoys; only the real inputs of this transaction are excluded
  (`real_outpoints`; `lib.rs:1187-1200`).
2. **Temporal window.** `jitter` is drawn uniformly from `0..=32` *for each input* (`lib.rs:1246`), and `max_age = max(10, floor(next_height/10)) + jitter` (`default_max_decoy_age`, `decoy.rs:459-466`). The window is recomputed per input
  although the comment calls it per-transaction.
3. **Calibration.** `GammaDecoySelector::calibrated` calls `DecoyPolicy::calibrate` with that `max_age` and fits `(k, theta)` from candidate ages in `[10, max_age]` (Section 4.2).
4. **Age draw.** `sample_decoy_age_from` assigns each distinct available age in the window the log-density `log_gamma_pdf(age; k, theta)`, subtracts the maximum log-weight for numerical stability, and samples one age with probability
  proportional to the resulting weight. Age buckets with no eligible output are not in the available list at all (`decoy.rs:342-390`).
5. **Output draw.** One output is selected uniformly from the age bucket, swap-removed, and the bucket is removed from the available-age list when empty; draws continue without replacement (`decoy.rs:400-453`).
6. **Fallback.** If the window contains fewer than `ring_size - 1` eligible decoys, the wallet retries with `max_age = None` using the same calibrated `(k, theta)` (`lib.rs:1253-1269`). If there are still too few mature non-real outputs,
  the ring size is degraded to `clamp(mature_non_real + 1, 8, 32)`; fewer than 7 available decoys is an error (`lib.rs:1208-1217`).
7. **Real position.** The real outpoint is inserted at a uniformly random ring position (`lib.rs:1271-1273`).
8. **Randomness.** Production calls use `OsRng` (`lib.rs:1231, 1258`). The `GammaDecoySelector` trait adapter seeds a `StdRng` from the caller-provided CSPRNG; tests use deterministic PRNGs.

Two statistical details matter. First, age weights are over **distinct ages**, not outputs: with enough supply at every age the nominal law is `P(age=a) ∝ Gamma(a; k, theta)` over the window, independent of how many outputs have age `a`;
conditional on age, outputs are uniform. Second, without-replacement draws renormalise over remaining non-empty ages after each pick, so the 15 (or up to 31) decoy ages are not exactly i.i.d. from the nominal law. The effect is small when
buckets are large and larger on thin chains.

### 4.2 Calibration and its target

`DecoyPolicy::calibrate` (`decoy.rs:271-311`) collects the age of every candidate with `10 <= age <= max_age`, including real inputs and spent outputs, and computes the population mean and variance. With fewer than
`DECOY_CALIBRATION_MIN_OUTPUTS = 256` ages, or a non-finite or non-positive mean/variance, it falls back to the static `k = 19.28`, `theta = 1.0`. Otherwise:

```text
k     = clamp(mean^2 / variance, 1.5, 64.0)
theta = max(variance / mean, 0.05)
```

The fit is by moments and targets the **output-age distribution inside the temporal window**. It is not a fit to the ages of real spends, which the chain does not reveal and which depend on user behaviour and on the wallet's amount-first
input selection. A chain with Gamma-shaped output ages will produce decoys that look like that Gamma law; whether real spends follow the same law is an empirical assumption. The `theta` floor means a degenerate chain can fall outside an
exact moment match, and clipping `k` similarly limits the fitted family.

### 4.3 Legacy selector and the supply-normalisation fix

The v0.3 function `select_decoys` (`decoy.rs:169-215`) gives each candidate output weight `gamma_pdf(age; 19.28, 1.0)` and draws outputs proportional to those weights. Its age law is therefore `P(age) ∝ gamma(age) × N(age)`, where `N(age)`
is the number of outputs at that age. If the chain's supply is skewed toward certain ages (for example a young chain or a burst of coinbases), those ages are over-represented relative to the intended Gamma target: the sampler normalises
over outputs rather than over ages. This is the supply-normalisation issue fixed in v0.6.0. The legacy path remains for `decoy_properties.rs` and older tests; a repository-wide search finds no production call site outside tests.

## 5. Temporal analysis (~150 words)

The 10-block floor lives: no decoy or ring member may be younger than 10 blocks, so outputs in their first 10 blocks add no cover and an age-10 real spend can hide only among decoys aged 10 or more. The old-decoy attack is bounded by the
policy cap `max(10, H/10)+j` (H = inclusion height, `j` uniform in `0..=32` per wallet input): at H=100,000 the cutoff lies in [10,000, 10,032], so any ring member older than the applicable cutoff is the real input under honest selection.
Calibration fits Gamma(k, theta) by moments to mature output ages inside the window, starting at 256 outputs, with k clamped to [1.5, 64]; it follows output ages, not spending ages. The v0.3 supply-normalisation fault—P(age) proportional to
gamma(age) times supply(age), because each output carried a gamma weight—is fixed: v0.6 draws age proportional to gamma(age) over available ages, then a uniform output in that age bucket.

## 6. Test evidence

### 6.1 Deterministic 100k decoy run (2026-12-31)

Test `decoy::tests::calibrated_decoy_ages_match_actual_gamma_output_distribution_100k` (`decoy.rs:1041-1158`). Chain: 200,000 outputs whose ages are `sample_gamma(32, 1)` rounded to blocks and rejected unless in `10..=100`; `next_height =
10,000`; `max_age = 100`; outpoints are unique per output. Policy: calibrated from those candidates. Sample: 100,000 decoy ages via `sample_decoy_age_from` over the deduplicated available ages. Seed: `0xD3C0_6A6E_1001`. The run printed,
verbatim:

```text
decoy vs actual output ages: k=31.836 theta=1.0055 chi2=7.01 (df=11, limit=48.52) KS D=0.00309 p=0.5492
```

| Quantity | Deterministic run value | Test criterion | Result |
|---|---|---|---|
| Generating output law | Gamma(32, 1), rounded, truncated to 10..=100 | Test setup | — |
| Sample sizes | 200,000 outputs; 100,000 decoys | Test setup | — |
| Calibrated shape / scale | `k = 31.836`, `theta = 1.0055` | `abs(k-32) < 0.25`, `abs(theta-1) < 0.02` | Pass |
| Pearson chi-square, 5-block bins | `7.01`; `df = 11`; limit `48.52` | chi-square < limit | Pass |
| Discrete two-sample KS | `D = 0.00309`; `p = 0.5492` | p > 0.001 | Pass |
| Non-empty bins | 12 of 18 (ages 10..~69) | `df = used_bins - 1 = 11` | — |

The limit is the test's rule of thumb, mean plus eight standard deviations of a chi-square variable: `11 + 8 * sqrt(22) = 48.52`. Only 12 of the 18 five-block bins contain outputs; empty bins must contain zero decoys or the test fails. The
fitted `theta` slightly above 1 and `k` slightly below 32 are moment estimates from the synthetic sample, not a bias claim about the sampler.

**Interpretation.** On this synthetic chain the policy's decoy ages track the actual output-age histogram at 5-block resolution, with a largest CDF gap of about 0.3%. The generating shape and scale are recovered within the test's
tolerances. This supports the correctness of calibration and age-first sampling when the output law belongs to the fitted Gamma family.

**What it does not show.** The outputs are synthetic and generated from the same Gamma family (and sampler) as the decoy target, so the test is close to a self-consistency check. It uses `max_age = 100`; at `next_height = 10,000` the
production window would be about `1,000 + jitter`, not 100. It compares decoys with **output** ages, not with real **spend** ages. It does not model a chain analyst, a non-Gamma chain, a changing supply, or ring-size degradation. Two tail
bins have expected counts below 5 (2.5 and 0.5), so the chi-square p-value approximation is weak; the deterministic statistic and the 8-sigma rule are the useful outputs.

**KS p-value note.** The measured `p=0.5492` is the upper-tail two-sample KS p-value from the corrected `kolmogorov_sf` helper. An earlier version of the helper multiplied the Kolmogorov series by two and clamped the result, printing
`p=1.0000`; that was a test-harness bug with no protocol impact, fixed in this release. The companion test `gamma_sampler_ks_test_100k_samples_against_integrated_cdf` prints `gamma sampler 100k KS: D=0.00293 p=0.3573`. The deterministic
`k`, `theta`, chi-square and `D` remain the primary reproducibility evidence; with `p=0.5492` the test does not reject equality of the decoy and actual output-age distributions.

### 6.2 One-time subaddress tests (2026-12-31)

Tests in `crates/kostacon-wallet/tests/v6_privacy_stats.rs`: 4,096 addresses from one wallet seed `[0x6B; 32]`, each allocated with `allocate_one_time_subaddress`. The run printed, verbatim:

```text
one-time subaddress byte uniformity: view_chi2=279.75 spend_chi2=232.75 (df=255, limit=435.67)
```

| Check | Result |
|---|---|
| Addresses tested | 4,096 one-time subaddresses (all `ksub1`, all `is_subaddress`) |
| Unique encodings / ECDH view pub / view pub / spend pub | 4,096 each (no collisions) |
| Any shared ECDH view, view or spend public key with the main address | None |
| SHA-256 first-byte chi-square of `ecdh_view_pub` | `279.75`; `df = 255`; limit `435.67` |
| SHA-256 first-byte chi-square of `spend_pub` | `232.75`; `df = 255`; limit `435.67` |
| Non-empty byte buckets | More than 200 of 256 for both histograms |

The limit is `255 + 8*sqrt(510) ≈ 435.67`. The first-byte histogram is deliberately taken after SHA-256 because raw compressed Ristretto bytes contain structural bits; the extractor is a uniformity probe, not a key-derivation security
proof. The distinctness checks cover the four linkability predicates named in the test: complete encoding, ECDH view key (`ecdh_view_pub`), spend key and view key.

**Basis of the claim.** The built-in wallet derives an independent view/spend pair per index with domain-separated hashes (`lib.rs:5-16`). For index `i > 0`, `m = Hs("KoStacon/subaddress/v2" || a_i || 0 || i)`, `D = (b_i + m)G`, `C = a_i
D`, and the encoded `ksub1` address carries `(C, D, A_i)` with `A_i = a_i G` (`keys.rs:94-124, 126-142`). Because `a_i` and `b_i` are fresh per index, subaddresses do not share the `A` tag, `C`, `D` or a common spend key with each other or
with the main address. This is why the test finds no shared linkability tag.

**Residual subaddress issues.** The test uses one seed, one sample and the first byte of one extractor; it does not simulate a chain analyst or correlate payments by amount, time or transaction graph. The public `A_i` field means
linkability returns if the same view key is reused across subaddresses (for example a shared-view-key watch-only setup or an imported address); per-index view keys are required for the tested property. A payer who reuses an address links
its payments regardless of key derivation, and anyone with a view key sees all incoming outputs for the addresses it controls.

### 6.3 Other relevant tests

| Test / location | What it verifies | Limit |
|---|---|---|
| `decoy.rs` property test for legacy `select_decoys` | No overlap with real inputs, uniqueness, maturity | Exercises the legacy selector, not the v0.6 policy path |
| `calibrated_policy_respects_temporal_window_and_jitter` | Window, jitter, 256-output fallback | Synthetic candidates; 200 ring draws |
| `wallet_driven_calibrated_decoy_chi_square_100k_samples` | Calibration and bin fit on a 256-age chain | Same Gamma-family setting |
| `v6_features::cover_traffic_is_indistinguishable_from_wallet_self_transfer` | Matching version, tier, input/output counts, ring size 16, weight and JSON shape; no cover metadata; both enter the mempool | Compares an ordinary 1-KST **self-transfer** with cover traffic at the default 1-KST amount; not arbitrary payments or non-default amounts; feature-gated |
| `v6_features::cover_traffic_distribution_matches_real_self_transfers` | 16 ordinary and 16 cover self-transfers; ring ages pass a KS check at p > 0.0001 (0.01% false-rejection threshold); equal ring sizes and weights | Small samples, same builder, self-transfers only; feature-gated |
| `v6_wallet::one_time_subaddresses_are_distinct_and_reject_reuse` | Sequential allocation, uniqueness, no secret reuse with main | Small sample; superseded in scale by Section 6.2 |
| `v6_wallet::watch_only_wallet_scans_subaddresses_and_cannot_spend`; `v6_features::watch_only_rpc_scans_balances_multi_address_and_refuses_spend` | View-key recognition, range-proof verification, `spent=None`, gross balance, spend refusal, no persistence | No spend detection; in-memory only |
| `batch.rs` unit tests; `v6_batch_ring.rs` | Batched results equal independent verification; lowest failing index | Performance path, not privacy |

## 7. Privacy metrics at a glance

| Metric | v0.6.0 value | Evidence | Privacy reading |
|---|---|---|---|
| Default ring size | 16 (15 decoys); consensus accepts 8..=32; offered 8, 16, 32 | `ring.rs:59-73` | Ring 8 is still valid and gives only 7 decoys |
| Decoy minimum age | 10 blocks, equal to maturity | `params.rs:25-28, 64-70`; `decoy.rs` | First 10 blocks add no decoy cover; floor is consensus-enforced |
| Temporal decoy cap | `max(10, floor(H/10)) + j`, `j ∈ [0,32]` per input | `decoy.rs:459-466`; `lib.rs:1246` | Hard old-age cutoff with up to 32 blocks of per-input jitter |
| Window fallback | Unbounded calibrated policy if the window pool is too small | `lib.rs:1253-1269` | Temporal cutoff is best-effort on small chains |
| Calibration trigger | At least 256 mature outputs in the window | `params.rs:92`; `decoy.rs:288-293` | Small chains use static `k=19.28, theta=1.0` |
| Fitted parameter bounds | `k ∈ [1.5, 64]`, `theta >= 0.05` | `decoy.rs:303-304` | Moment fit to output ages, not spend ages |
| 100k calibration result | `k=31.836`, `theta=1.0055` vs true 32, 1 | Section 6.1 | Within test tolerances on synthetic Gamma(32,1) output ages |
| 100k goodness-of-fit | chi-square 7.01, df 11, limit 48.52; D 0.00309, p 0.5492 | Section 6.1 | Consistent at bin/CDF level; KS does not reject |
| One-time subaddresses | 4,096 distinct; no shared `A`, `C` or `D` | Section 6.2 | Per-index independent view/spend keys; one seed |
| Subaddress byte uniformity | chi-square 279.75 (view), 232.75 (spend); df 255, limit 435.67 | Section 6.2 | No first-byte bias detected; probe only |
| Watch-only spend status | Unknown; `spent = None` always | `watch_only.rs:35-36, 194, 213-224` | Gross received balance; cannot see spends |
| Watch-only persistence | In-memory only in the node service | `v6_features.rs` watch-only test | Restart requires recreating and rescanning |
| Cover traffic | Opt-in; default 1 KST, configurable in atomic units (0 skips every tick); fee 0.01 KST; reserve 0.1 KST; needs reserve + fee + amount (1.11 KST at default) | `service.rs:82-94, 2036-2106`; `main.rs:89-90, 711` | Real self-transfer; skips when underfunded; fee is burned |
| Cover interval | Default 60 s, configurable | `main.rs:88, 174` | Regular pattern; operator must randomise or disable |
| Batch verification | Parallel fan-out of identical individual checks | `batch.rs:1-24, 121-184` | No algebraic batching; no privacy gain |
| Proof aggregation | None; one range proof per output, one CLSAG per input | `range.rs:5`; `validation.rs` | Size is linear; no aggregated proofs |

## 8. Watch-only wallets

`WatchOnlyWallet` stores `(view secret, address)` entries and no spend secret (`watch_only.rs:39-49`). `can_spend` is always false, and `try_spend` returns a hard error because no CLSAG signature or key image can be produced
(`watch_only.rs:90-93, 226-233`). Scanning tries `recover_output_view` for each entry and output, then verifies the output's Bulletproof range proof before accepting ownership; recognised outputs carry `address_index` (position in the
entries vector), amount, blinding, commitment, height and `spent: None` (`watch_only.rs:153-200`).

`balance_from_owned` adds every recognised output to `total`, and to `available` if mature or `immature` otherwise; it never subtracts spends (`watch_only.rs:210-224`). The RPC test confirms the consequence: after a spend by the regular
wallet, watch-only `total` equals the regular wallet's total plus the value of spent owned outputs. A watch-only balance is therefore **gross received value, not spendable balance**. The node's `watch_only_scan` re-scans the active chain on
every call and keeps the state in memory (`service.rs:1941-1973`); the node test checks that a restart loses the watch-only wallet.

Operationally, the built-in wallet derives one view key per address index, so watching several one-time subaddresses requires each address's view key (`new` checks `addr.ecdh_view_pub() == a*G`; `add_address_with_view_key` adds another
pair, `watch_only.rs:56-83, 123-147`). `add_address` only works for addresses sharing the first entry's view key. Privacy consequences: a view-key leak exposes all incoming outputs for the watched addresses (but not spends); holding a view
key is deliberately a read-only capability; the wallet offers no forward secrecy, no spend visibility and no persistence guarantee. It is a useful audit/merchant tool, not a stronger privacy mode for the owner.

## 9. Cover traffic

Cover traffic is compiled only with the `cover_traffic` feature and enabled only by explicit runtime opt-in; both are off by default (`service.rs:2029-2034`; `main.rs:709-722`). With the feature absent, `emit_cover_traffic` increments the
skipped counter and returns `Ok(None)`. With it present, the emitter skips on a finality halt, a missing address, a zero configured amount, insufficient balance or a failed build; otherwise it pays the configured `cover_traffic_amount` to
the wallet's latest address, using fee `MIN_FEE = 1,000,000` atomic (0.01 KST), through the same `wallet_build_transaction` path as a user payment (`service.rs:2057-2124`). The amount defaults to `COVER_TRAFFIC_AMOUNT = 100,000,000` atomic
(1 KST) and is configurable per node through `set_cover_traffic_amount`/`cover_traffic_amount`, `--cover-traffic-amount-atomic <N>` or the `cover_traffic_amount_atomic` config key; a value of zero makes every tick skip
(`service.rs:2036-2047`; `main.rs:89-90, 324-326, 444-447, 711`). It proceeds only when available balance is at least `reserve + fee + amount`, where `COVER_TRAFFIC_RESERVE = 10 * MIN_FEE` (0.1 KST) is fixed; at the default 1 KST that is
`10,000,000 + 1,000,000 + 100,000,000 = 111,000,000` atomic (1.11 KST), so a wallet that passes the check can cover the payment and fee while keeping the 0.1 KST reserve (`service.rs:2095-2106`). The default interval is 60 s and is
configurable with `--cover-traffic-interval` (`main.rs:88, 317-318, 444`). The transaction is submitted with `broadcast = true`, i.e. relayed via Dandelion++ like a local payment, and is a real, consensus-valid transaction.

**What it hides.** For the tested case (the default 1-KST amount), a cover transaction and an ordinary 1-KST wallet self-transfer have the same public shape: version, fee tier 0, one input, ring size 16, two outputs, identical wire weight and identical JSON schema,
with no cover-specific field; their rings differ because decoys are randomised (`v6_features.rs:589-677`). The same ring builder, decoy policy, CLSAG and Bulletproofs are used. A distant observer who does not know the wallet sees an
ordinary transaction, and if cover emissions are not otherwise distinguishable, the added traffic can blur timing/volume patterns.

**Residual risks and limits.** It is a **real self-transfer**, not a dummy: it spends real inputs, burns the fee, requires mature spendable outputs and is volume-dependent; it cannot hide a wallet's overall volume, add cover when the wallet
is underfunded, or prevent the cover transaction from being linked to the wallet by an analyst who defeats the ring. The amount is confidential on-chain, but the default 1-KST value and default 60 s period are known policy constants, and an operator-chosen non-default amount may change the transaction's public shape/output count; repeated equal amounts
and periodic emissions remain visible as patterns. The test only compares default-1-KST self-transfers with each other (16 rounds each; small sample), not cover traffic with arbitrary third-party payments of varied amounts or output counts,
and it does not exercise non-default `--cover-traffic-amount-atomic` settings. There is no padding of real traffic, no mix network or anonymous routing beyond the existing Dandelion++/optional Tor, and no protection against a global passive observer. Counters (`sent`, `skipped`) are aggregate and exposed
through the service, so a compromised local RPC caller can see that cover traffic is active. Feature-gated tests do not run in a default build. Operators should randomise intervals or disable the feature if its pattern is more distinctive
than no cover traffic.

## 10. Batch verification and proof aggregation

`crates/kostacon-crypto/src/batch.rs` implements "batch" verification as a CPU fan-out: each CLSAG and each range proof is checked with the same single-proof verifier, worker threads split contiguous chunks, and the lowest failing index is
reported. The API documents `verify_batch(items).is_ok()` iff every item verifies individually (`batch.rs:1-24`), and the implementation uses `std::thread::scope` with no algebraic combination (`batch.rs:121-184`). There is **no randomised
multi-scalar batching and no proof aggregation**: one CLSAG is stored per input and one Bulletproof per output; `range.rs:5` states that this is one proof per commitment, not aggregated and not Bulletproofs+. The CLSAG "aggregation" hashes
are internal to one ring signature and are not aggregation across inputs or transactions. Batch verification is a performance/DoS measure; it neither weakens the individual checks nor improves privacy.

## 11. Limitations and residual risks

* **Statistical, not cryptographic, unlinkability.** Gamma decoy selection is a heuristic; it does not provide an anonymity proof. A global analyst with full chain data, spend-time observations or a real spend-age law different from the
  fitted output-age law can still apply likelihood or temporal attacks.
* **Calibration targets output ages.** The moments are taken from outputs in the window, not from spends. The wallet selects inputs by amount (largest first), so real spend ages may be older or younger than the fitted law (Sections
  4.1-4.2). The 100k test validates the sampler against a synthetic output law, not this assumption.
* **Old real inputs can be exposed.** The temporal cap applies to decoys, not to real inputs. If a real input is older than the applicable cap `max(10, H/10)+j`, a ring containing it identifies it; at `H = 1,000,000` the cutoff is only
  about 100,000 blocks plus jitter. Inputs just past the maturity floor can likewise be conspicuous if real spends are much younger than the fitted output-age law.
* **Small chains and degraded rings.** Below 256 outputs in the window the static `(19.28, 1.0)` policy is used. When decoys are scarce, ring size degrades toward the consensus minimum 8 and may fall below the default 16; below 7 available
  decoys no transaction can be built. Coinbase-only or young chains have small anonymity sets, and coinbase outputs are the likely first spends.
* **Window fallback.** If the window pool is insufficient, the wallet selects from all mature outputs. The temporal-window analysis then no longer applies to that transaction; this is documented and intentional for small chains, but it
  weakens the old-age bound.
* **Wallet-driven, node-validated only structurally.** The node does not police the age distribution, calibration, window or jitter. Third-party wallets can produce weaker rings that consensus accepts; release wallets can regress silently.
  Users and analysts cannot assume all network rings follow v0.6.0 policy.
* **Subaddress unlinkability depends on key management.** The tested property relies on fresh per-index view/spend keys. Shared view keys (which expose the same `A_i` tag), imported addresses, reused receiving addresses, amount/time
  correlation, transaction-graph analysis and view-key disclosure can still link payments. The 4,096-address test is one seed and one extractor; it is not a formal analysis.
* **View-key exposure.** A watch-only wallet, an exported view key or a compromised host with a view key reveals incoming outputs for the watched addresses. Watch-only wallets also cannot detect spends, report a gross balance, are in-memory
  in the node service and rescan the whole active chain on each call.
* **Cover traffic is camouflage, not an anonymity system.** It is off by default, feature-gated, a real self-transfer, and defaults to a fixed 1-KST amount and a fixed 60 s period (both configurable; an amount of zero skips every tick). It
  needs at least reserve + fee + amount available (1.11 KST at the default), burns fees and cannot add cover when the wallet lacks volume. Its tests cover only the default-1-KST self-transfer in small samples; non-default amounts and
  intervals are untested, and nothing establishes indistinguishability from arbitrary payments or against a global observer.
* **No proof aggregation or algebraic batching.** Every input and output keeps its own proof; batch verification is parallel fan-out. There is no reduced-size aggregated proof and no privacy benefit from the batch API.
* **Amount and fee leakage.** Values are hidden by commitments and range proofs, but an analyst who can guess candidate amounts, observe the coarse public fee tier or correlate change/inputs can still infer information. Output ordering is
  randomised and change goes to address index 0, but change heuristics are not eliminated.
* **Network-layer privacy is out of scope and weaker than the on-chain design.** Dandelion++ reduces but does not eliminate origin correlation; P2P is plaintext TCP by default with optional Tor. A network observer can still correlate timing
  and volume regardless of decoy quality.
* **Test-harness history and snapshot drift.** The KS survival helper was corrected in this release: an earlier version doubled the series sum and clamped p to 1.0, a test-harness bug with no protocol impact; the corrected run gives
  `p=0.5492` (gamma sampler `p=0.3573`). `docs/THREAT_MODEL.md`, `docs/SPEC.md` and `docs/INVARIANTS.md` carry v0.6.0 updates in the inspected working tree. Findings here are tied to the inspected snapshot and must be refreshed if code or
  documentation changes.
* **No external audit; testnet only.** No independent review of the cryptography, wallet key handling, consensus integration or these statistical claims has occurred. No mainnet or real-value use is justified.

## 12. Required before mainnet: separate independent audit

A separate, independent audit is required before any mainnet launch. At minimum it should cover:

1. **Cryptography and key handling.** Independent review of CLSAG, Bulletproofs, stealth derivation, per-index subaddress key derivation and domains, generator derivation, canonical parsing, constant-time behaviour, key storage and the
  view/spend key boundary.
2. **Decoy policy as implemented.** Reproduce the 100k tests independently; add a regression test for the corrected KS p-value helper; evaluate age-first sampling, without-replacement effects, calibration fallback and ring degradation. Commission an empirical
  study of real spend ages versus output ages on testnet data, and model temporal, chain-reaction, most-recent and old-input heuristics under a non-Gamma spend law.
3. **Temporal window and floor.** Decide whether the old-age cap and 10-block floor should be consensus rules or remain wallet policy; quantify the exposure of real inputs outside the cap and of spends near maturity; assess the 0..=32
  per-input jitter as a privacy parameter.
4. **Subaddress and watch-only claims.** Review the per-index key derivation, the public `A_i` field and shared-view-key cases; expand the statistical evidence beyond one seed/first-byte probe; review watch-only key handling, gross-balance
  semantics, non-persistence and the RPC surface that accepts view keys.
5. **Cover traffic.** Test against varied third-party payment shapes, larger samples and an adaptive observer; evaluate amount/interval randomisation, padding, output patterns and fee effects; include the configurable amount (zero and non-default values) in those tests; decide whether the feature can support any
  indistinguishability claim or should remain an opt-in camouflage aid.
6. **Batch verification and proof sizes.** Confirm that the parallel fan-out preserves accept/reject semantics on all inputs; review the absence of algebraic batching and aggregation as a size/perf limitation; audit denial-of-service and
  resource-exhaustion behaviour.
7. **Release hygiene.** Produce reproducible test logs and artifacts, keep `docs/THREAT_MODEL.md`, `docs/SPEC.md`, `docs/INVARIANTS.md` and this analysis synchronized with v0.6.0, and re-run the privacy metrics after every change.

Until that audit is complete and its findings are resolved, KoStacon v0.6.0 should be treated as a testnet-only release. Nothing in this document is an audit opinion or a mainnet-readiness statement.

## 13. Source index

* [`crates/kostacon-wallet/src/decoy.rs`](../crates/kostacon-wallet/src/decoy.rs) — legacy selector (169-215), policy and calibration (236-466), tests (630-1264).
* [`crates/kostacon-wallet/src/lib.rs`](../crates/kostacon-wallet/src/lib.rs) — key derivation (5-16), subaddress allocation (763-811), cached/parallel scan (813-973), transaction builder (1080-1274).
* [`crates/kostacon-wallet/src/watch_only.rs`](../crates/kostacon-wallet/src/watch_only.rs) — whole file (254 lines).
* [`crates/kostacon-wallet/tests/v6_privacy_stats.rs`](../crates/kostacon-wallet/tests/v6_privacy_stats.rs) — whole file (100 lines).
* [`crates/kostacon-wallet/tests/v6_wallet.rs`](../crates/kostacon-wallet/tests/v6_wallet.rs) — subaddress and watch-only tests (199-349).
* [`crates/kostacon-node/src/service.rs`](../crates/kostacon-node/src/service.rs) — cover-traffic constants (82-94), watch-only RPC (1917-2023), cover amount configuration (2036-2047), emitter (2049-2124).
* [`crates/kostacon-node/tests/v6_features.rs`](../crates/kostacon-node/tests/v6_features.rs) — watch-only RPC test (141-286), cover-traffic tests (573-818).
* [`crates/kostacon-core/src/validation.rs`](../crates/kostacon-core/src/validation.rs) — ring validation (225-306).
* [`crates/kostacon-core/src/params.rs`](../crates/kostacon-core/src/params.rs) — maturity, decoy and window constants (25-96).
* [`crates/kostacon-crypto/src/keys.rs`](../crates/kostacon-crypto/src/keys.rs) — address/subaddress encoding (40-124, 126-194).
* [`crates/kostacon-crypto/src/batch.rs`](../crates/kostacon-crypto/src/batch.rs), [`ring.rs`](../crates/kostacon-crypto/src/ring.rs), [`range.rs`](../crates/kostacon-crypto/src/range.rs) — batch semantics and ring constants.
* [`crates/kostacon-node/src/main.rs`](../crates/kostacon-node/src/main.rs) — cover-traffic flags, 60 s default and configurable amount (86-90, 147-175, 317-326, 444-447, 709-722).
