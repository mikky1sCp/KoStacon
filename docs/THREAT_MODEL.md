# KoStacon v0.7.0 — Threat Model

> **v0.7.0 scope.** KoStacon 0.7.0 is the **Audit & Stabilization Release**:
> testnet-only, **no external audit commissioned or completed**, and no new
> assets, contracts or VM. It fixes eight internal-review findings
> (AUD-001..AUD-008) in mempool/RBF, RPC, P2P framing/gossip and SPV,
> freezes the v0.7.x protocol surface, adds the audit/formal-verification
> register and testnet operator software (`--network testnet`,
> `kostacon-faucet`, `kostacon-explorer`, `kostacon-testnet-health`, Docker
> rehearsal), and adds regression/property tests and CI/docs gates. The
> v0.6.0 features are carried forward unchanged: wallet-driven calibrated
> decoys with a temporal window, variable rings 8..=32 (default 16), one-time
> subaddresses with independent per-index view/spend keys, an in-memory
> watch-only wallet, a persistent mempool with RBF, peer
> scoring/rate limiting/bans, partition-healing coverage, SPV range-proof
> batch verification with pipelined header sync, and storage schema v4.
> Transaction/block/P2P wire formats are unchanged. No Kani/Prusti/Creusot
> proof was executed (Kani was unavailable); all four Kani obligations are
> `NotRun` and `proven_count() == 0`. The formal-verification content is
> manual proof sketches plus property, differential and statistical tests.
> Section 9 lists tests; their names were checked against the checked-in
> files, but this document is not a test report.

## 0. Status and scope

This threat model covers KoStacon v0.7.0, an **unaudited testnet** release
prepared for review but not audited. The cryptography, consensus, wallet, P2P,
storage, RPC, PoUW, SPV and testnet-service implementations have not been
independently audited; do not use this release with real value. The audit
package, specifications, invariant register, tests and this model are assembled
for review; **no external review has been commissioned or occurred**
(`AuditStatus::NotCommissioned`). No machine-checked proof is claimed (0
proven; four Kani harnesses `NotRun`). See [AUDIT_REPORT.md](AUDIT_REPORT.md)
and [FORMAL_VERIFICATION.md](FORMAL_VERIFICATION.md).

Release identity:

| Item | v0.7.0 value |
|---|---|
| Software version | `0.7.0` |
| Protocol version string | `PROTOCOL_VERSION = "0.7.0"` |
| Transaction / block format | 3 |
| P2P protocol | 3 (`P2P_PROTOCOL_VERSION = 3`) |
| RPC API | 4; request API versions 3 and 4 are accepted |
| Storage schema | `"4"`; schema 3 migrates in place by explicit `migrate_v3_to_v4` |
| Wallet file | v3 (Argon2id + AES-256-GCM), unchanged |
| Ring policy | consensus 8..=32; wallet default 16; offered 8/16/32 |
| Decoy policy | wallet-driven; static Gamma(19.28, 1.0) until calibration, then method-of-moments gamma; default temporal window |

v0.6.0 was the release that turned several v0.4.0 “future work” items into
tested mechanisms (persistent mempool, RBF, peer reputation, watch-only,
variable rings, decoy calibration); v0.7.0 keeps those mechanisms, fixes the
internal-review findings listed in [AUDIT_REPORT.md](AUDIT_REPORT.md), freezes
the protocol surface, and ships testnet operator software. It explicitly
leaves open authenticated P2P identities, SPV multi-peer selection, an external
audit and machine-checked proofs. It does **not** add a new proof system, a new
signature scheme, aggregated proofs, a hardware wallet, a guaranteed hosted
public testnet, or a mainnet launch. The compiled-in testnet seed/faucet/
explorer hostnames are reserved defaults, not verified live services; the
faucet/explorer/health binaries are off-chain operator tools with their own
trust boundaries (a faucet with access to a node wallet can be drained by
anyone who can reach that node's RPC).

The model covers a full node and its embedded wallet, the watch-only wallet,
optional Tor SOCKS5 transport, optional TLS RPC, optional cover traffic, the
PoW and PoUW engines, and the SPV client. It does not re-model the v0.5
wallet-core/CLI/TUI/GUI frontends or the devnet/packaging tooling; those call
the low-level wallet and RPC and are covered outside these four documents.
Hardware-wallet support and mobile clients do not exist in this tree.

Release lineage relevant to this document:

| Release | Contribution |
|---|---|
| v0.4.0 | Tests, deterministic fuzzing, property/differential suites, coverage/mutation gates; protocol unchanged |
| v0.5.0 / v0.5.1 | Wallet-core/CLI/TUI/GUI, devnet, installers and packaging; no protocol, transaction/block, P2P-wire or storage-schema change |
| v0.7.0 | The policy, storage, networking and verification changes modelled here; RPC API 4 and schema v4 |

## 1. Assets

| Asset | Description |
|---|---|
| Funds | Authority over owned outputs; integrity of one-time keys and key images |
| Supply integrity | No inflation; outputs plus fees are funded by inputs; coinbase equals the subsidy |
| Sender privacy | Which output in a ring is the real spend; which node originated a transaction |
| Recipient privacy | Which output belongs to which address; linkage between a main address and its subaddresses |
| Amount privacy | Output values and fee amounts (the fee tier is public) |
| Origin privacy | Which node or peer first broadcast a transaction; network metadata of peers |
| Chain integrity and liveness | Active-chain continuity, finality behaviour, resistance to partitioning/DoS |
| Wallet secrets | BIP39 phrase, seed, view and spend keys, view-only keys, wallet password, backups |
| Node/RPC surface | RPC listener, bearer token, TLS/mTLS keys, metrics, P2P listener, datadir |
| Availability | Mempool, peer slots, CPU used by proof verification/mining/PoUW, disk space, SQLite |
| Persistent state | Chain, mempool snapshot, peer reputation and ban records (all unencrypted at rest) |

## 2. Adversaries and trust boundaries

| Adversary | Capability |
|---|---|
| Passive network observer | Sees TCP metadata and P2P frames on a clearnet link |
| Active network attacker / MITM | Drops, delays, reorders, injects or modifies clearnet P2P frames; runs many IPs and source ports |
| Malicious peer | Sends arbitrary/malformed frames, bogus headers/blocks/transactions/SPV proofs, fake peer lists, or floods messages |
| Malicious miner / pool | Crafts blocks/transactions/commitments; attacks fork choice, PoUW grinding, double spends, censorship |
| Chain analyst | Reads the full chain, mempool, RPC chain data and metrics; may hold published addresses; may observe timing |
| Wallet-file thief | Obtains `wallet.json` (encrypted or plaintext), an exported backup, or a datadir copy |
| View-key holder | Holds a view secret and address; is semi-trusted for incoming-output privacy but has no spend authority |
| Hostile local RPC client | Reaches the RPC port (loopback or an exposed listener) |
| Spammer / DoS attacker | Floods RPC/mempool, opens many connections from one or many IPs/ports, sends large frames, triggers expensive verification |
| Tor-level adversary | Runs relays/guards, observes traffic volumes/timing, attempts end-to-end correlation; can run an onion-service peer |
| SPV peer adversary | Serves a malicious header chain/proof, withholds or correlates requested txids |
| Buggy/malicious wallet or SPV implementation | Submits malformed/legacy artifacts or trusts unvalidated proofs |

Trust boundaries:

* **Trusted:** the local process, datadir, environment-supplied wallet
  password, operator-supplied TLS/PKI material, embedded genesis, local Tor
  SOCKS5 proxy.
* **Untrusted:** all P2P input, RPC requests, peer addresses, SQLite chain and
  mempool rows re-read after a crash, restored mempool snapshots, persisted
  peer scores, imported wallet backups until authenticated, SPV proofs. The
  public chain and the mempool are adversarial input.
* Loopback RPC is a local trust boundary only when bound to loopback and
  protected by the OS. Exposing RPC beyond loopback requires TLS, a bearer
  token and, for admin methods, mTLS.
* A watch-only wallet is trusted with view material for the addresses it is
  given, but the operator must not treat it as a spending or balance authority.

## 3. Cryptographic foundations

* Ristretto255 (`curve25519-dalek 4.1.3`), prime-order group of order `l`.
* Pedersen commitments `C = vH + yG`; `H` is hash-to-point under
  `KoStacon/generator/H/v1`. Pedersen binding assumes `log_G(H)` is unknown.
* CLSAG ring signatures with ring size **8..=32** under consensus policy (the
  primitive accepts 2..=32; wallets default to 16 and offer 8/16/32). Key
  image `I = x Hp(P)` and a re-randomized input commitment difference on `G`.
* Single-value Bulletproofs (64-bit IPA), not Bulletproofs+ and **not
  aggregated across outputs or transactions**. v0.6 “batch verification” is a
  parallel fan-out of the same individual verifiers; it is not algebraic
  batching and produces no aggregate proof.
* Stealth addresses and subaddresses over Ristretto255. The crypto subaddress
  constructor supports the classic shared-view construction, but the built-in
  wallet derives an **independent view/spend key pair for every address index**
  (existing `KoStacon/wallet/v2` derivation) and v0.6 exposes one-time
  subaddress allocation. No public tag is shared between indices.
* SHA-256 for chain hashing, identity/id domains `/v3`; SHA-512 hash-to-scalar
  in proofs; Blake3 for PoUW derivation/root/target; BLAKE2b/HMAC-SHA512 for
  BIP39 seed derivation; Argon2id for wallet KDF; AES-256-GCM for wallet
  encryption.
* Security assumptions: discrete-log hardness, random-oracle/Fiat-Shamir
  heuristics, Bulletproof/CLSAG soundness, collision resistance of SHA-256 and
  Blake3, authenticated-encryption security, Argon2id as a memory-hard KDF.
  These are standard assumptions, but the custom implementations have not been
  externally audited.

Protocol domains are split deliberately: chain artifacts use `/v3`, while
CLSAG/Bulletproofs/stealth/coinbase/subaddress/wallet domains remain `/v2`;
Merkle and `H` domains remain `/v1`. This preserves BIP39 address derivation
without allowing old chain artifacts into a v0.3+ chain. v0.6 does not change
these domains.

## 4. Attack catalogue and mitigations

### 4.1 Double spend and key-image reuse

**Attack.** Spend the same output twice in one transaction, in the mempool, in
competing transactions, or in competing blocks.

**Mitigation.**

* Key image `I = x Hp(P)`, domain `KoStacon/key-image/v2`, is deterministic in
  the one-time secret and key and independent of ring/ring index/commitment
  re-randomization.
* `validate_regular_transaction` rejects invalid/identity key images,
  duplicates within a transaction, key images already in chain state, and key
  images in the mempool or earlier in the block.
* `Mempool::add` runs the same validation before relay; blocks repeat it, so a
  miner cannot include a conflicting spend. RBF (§4.15) is the only permitted
  conflict and still uses the identical key-image set.
* SQLite stores key images atomically with canonical chain updates; a restart
  reloads them. Reorg rebuilds state from the new chain and revalidates
  mempool candidates.
* CLSAG property tests and node integration tests exercise deterministic
  images, tampering, mempool conflicts and block-level reuse.

**Residual risk.** A reorg can make a previously spent output unspent again if
the spend disappears from the new chain; this is inherent to probabilistic
finality. Reorgs deeper than 12 halt the node (§4.6). Cross-chain replay is out
of scope because only one active genesis/network exists per deployment, and
protocol/chain ids are checked at handshake.

### 4.2 Inflation, range proofs, fee forgery, coinbase and batch verification

**Attack.** Commit to a value outside 64 bits so sums wrap; forge a range proof;
claim a fee below the tier threshold; mint an arbitrary coinbase; exploit
`u64` overflow; or exploit a batch verifier that accepts something an
individual verifier would reject.

**Mitigation.**

* Every output and the fee offset carries a canonical 672-byte, 64-bit
  single-value Bulletproofs proof. Non-canonical points/scalars, malformed L/R
  lengths, identity points and transcript tampering are rejected.
* Validation checks `sum(C_in) = sum(C_out) + C_fee` in the group after range
  checks. Since the group order exceeds the sum of two 64-bit ranges, honest
  openings imply integer conservation (see `docs/INVARIANTS.md` §2.1).
* Fee tiers 0..=4 are public; the proof is over `C_fee - threshold(t)*H`,
  showing `fee >= threshold(t)`. Thresholds are 0.01, 0.02, 0.05, 0.10 and
  1.00 KST.
* Coinbase validation requires exactly one output, no inputs/fee fields, the
  height-bound Schnorr subsidy-equality proof, and a range proof. No second
  coinbase is allowed; the subsidy is deterministic by height.
* Public amounts do not exist in the transaction format, so no new transparent
  path can bypass these checks.
* **v0.6 batch verification.** Consensus validation collects every output
  range proof plus the fee proof into one `RangeBatchItem` batch, and every
  input CLSAG into one `ClsagBatchItem` batch
  (`crates/kostacon-core/src/validation.rs`). SPV uses the same range batch for
  its outputs plus fee. Batches fan the checks out over `std::thread::scope`
  workers; each item is still checked by the unchanged single-proof verifier.
  A batch returns `Ok` only if every item returns `Ok` and otherwise reports the
  **lowest failing index**. A panicking worker is converted to an item error
  (fail closed), never to success. There is no randomized multi-scalar
  batching and no proof aggregation; transaction size and on-chain proof data
  are unchanged.
* Batch size is bounded by consensus: at most 16 inputs and 16 outputs per
  transaction, hence at most 16 CLSAG items and 17 range items per batch.
  Block validation still validates transaction by transaction
  (`validate_block` loops over `validate_regular_transaction`), so the fan-out
  is per transaction, not per block.

**Residual risk.** Standard proof-system assumptions; no external audit or
machine-checked proof of the CLSAG/Bulletproofs code. A soundness failure in a
primitive or a bug in validation would be critical. Batch equality is tested
on ordinary and tampered inputs, but the parallel-thread scheduling itself is
not formally verified. The fee tier leaks a coarse bracket; unusual amounts
may be guessable if the analyst knows the recipient/amount. The proof systems
have no trusted setup but depend on correct generator derivation. No proof
aggregation or Bulletproofs+ speed-up is claimed.

### 4.3 Chain analysis: sender, recipient, amount, decoys and temporal analysis

**Attack.** Link an output to an address or a spend to its real input using
ring/decoy heuristics (chain reactions, spend-age or output-age heuristics,
the known wallet decoy policy, most-recent-output heuristics), link
subaddresses with the main address, or guess amounts.

**Mitigation.**

* Stealth addresses: one-time key `P_i = s_i G + B` or `+ D`; the shared
  secret is `rA`, and the view key is required to recognize outputs. No
  recipient address appears in a transaction.
* The built-in wallet derives independent view and spend secrets per index
  (`KoStacon/wallet/v2`, labels `view` and `spend`) and v0.6 exposes
  `allocate_one_time_subaddress` / `one_time_subaddress_at`. A one-time
  subaddress at index `i > 0` is `(major 0, minor i)` with its own `a_i, b_i`;
  it does not carry the main address's `A`. The v0.6 statistical tests
  (`v6_privacy_stats.rs`, 4096 generated one-time subaddresses) assert that no
  two sampled addresses share an encoding, ECDH view public key, view public
  key or spend public key, and that no sampled one-time subaddress shares
  those values with the main address. The byte-uniformity chi-square test is
  a bias check on the 4096 public keys, not a proof of unlinkability.
* **Decoy policy (v0.6).** Decoy choice is wallet-driven. The node validates
  only that every ring member is a known, unlocked output and that the ring
  has 8..=32 distinct members; it cannot check the decoy age law, the
  temporal cap, or which member is real. The wallet:
  1. builds the candidate set from all outputs unlocked at the inclusion
     height and removes every real input;
  2. groups eligible candidates by age `a = next_height - height` and applies
     the selected gamma law to **ages**, not to individual outputs;
  3. draws an age, then a uniformly random output within that age bucket
     (swap-remove), without replacement;
  4. excludes ages below 10 and above the temporal window
     `max(10, floor(next_height/10)) + j`, where `j` is uniform in 0..=32 per
     transaction, and
  5. if the window cannot supply the required decoys, retries with the same
     calibrated age law **without** the cap (small-chain fallback).
  The gamma parameters are method-of-moments estimates from eligible outputs
  inside the window: `k = mean²/variance` clamped to 1.5..=64 and
  `theta = variance/mean` (at least 0.05), with the static (19.28, 1.0)
  fallback when fewer than 256 outputs are eligible or the fit is degenerate.
  Because an age is drawn first and an output is then chosen uniformly within
  that age, the probability mass assigned to age `a` is `p(a)`; before any
  bucket is depleted, an output at that age with `m_a` candidates has
  selection probability `p(a)/m_a`, not a per-output gamma weight. This
  avoids the supply-distortion of directly weighting outputs by the gamma
  density (bucket depletion slightly changes later draws).
* Output ordering is randomized; change goes to address index 0 and is not
  labelled on chain. Amounts are Pedersen commitments and encrypted amounts;
  fees are hidden except for the coarse public tier.
* Chain RPCs and metrics never return plaintext amounts, addresses or keys
  (`assert_no_private_keys` integration checks); view-key scanning is explicit.
* Property tests verify ownership recognition, wrong index/key rejection,
  decoy maturity/exclusion, no duplicates and that selected outputs are mature
  and not from the future (`docs/INVARIANTS.md` INV-6, INV-17).

**Quantitative temporal analysis.** Let `n` be the ring size, `p(a)` the decoy
age distribution, and `q(a)` the real-spend age distribution as modelled by an
analyst. For a ring member of age `a`, Bayes gives

    P(member is real | its age is a) = q(a) / (q(a) + (n - 1) p(a)).

If the wallet's decoy law equals the analyst's spend-age law, this is `1/n`:
12.5% for a ring of 8, 6.25% for the default 16, and 3.125% for 32. Any
mismatch between decoy and real-spend ages is therefore the privacy question,
not the ring size alone.

*Fresh-decoy analysis.* Define “fresh” as ages 10..=19 (the first ten eligible
ages). Let `p_F` be the decoy probability of a fresh age and `q_F` the
real-spend probability of a fresh age. Then
`P(real | fresh member) = q_F / (q_F + (n - 1) p_F)`, and if the real input is
fresh and every decoy is older, the real input is the **only** fresh member
and is identified with certainty. That event has probability
`q_F (1 - p_F)^(n - 1)`. The following table is an illustrative calculation
from the policy code for a one-output-per-block chain, not a measurement of
the testnet. `H` is the next height and `n = 16`; `q_F` is set to 0.5 only to
show the scale.

| Regime (one output per block) | decoy `p_F` | P(real is the fresh member) | P(real fresh and no fresh decoy) |
|---|---:|---:|---:|
| `H ≈ 1,000`, static 19.28/1.0; 91 eligible, below the 256 calibration threshold | 0.549 | 0.057 | 0.000003 |
| `H ≈ 2,650`, calibrated on a uniform supply of ages 10..265 | 0.0051 | 0.868 | 0.46 |
| `H ≈ 3,000`, calibrated on a uniform supply of ages 10..300 | 0.0038 | 0.898 | 0.47 |
| `H ≈ 10,000`, calibrated on a uniform supply of ages 10..1,000 | 0.00017 | 0.995 | 0.50 |

The direction is the important result: once calibration sees a chain whose
supply is dominated by many ages, the fitted shape falls to roughly 3 and the
density at the youngest eligible ages collapses. If real spends are
concentrated in those young ages, a fresh member is far more likely to be the
real input than a naive 1/16 guess suggests. The tests do not measure real
spend ages; the numbers above are a model with stated assumptions.

*Old-decoy analysis.* The cap is `C = max(10, floor(H/10)) + j` with
`j in 0..=32`. Every decoy in a capped selection has age `<= C`. If the real
input has age `A_real > C`, it is the only member older than the cap and is
identified with certainty by age alone. For an analyst who does not know the
jitter, `A_real > C_max = max(10, floor(H/10)) + 32` makes this independent of
the jitter. Under a uniform real-spend-age model on 10..`H`:

| `H` | `C` | `C_max` | P(`A_real > C_max`) under uniform ages |
|---:|---:|---:|---:|
| 300 | 30 | 62 | 81.8% |
| 1,000 | 100 | 132 | 87.6% |
| 10,000 | 1,000 | 1,032 | 89.8% |
| 100,000 | 10,000 | 10,032 | 90.0% |

Under a Gamma(19.28, 1.0) real-spend-age model the tail beyond `H/10` is
negligible for `H >= 1,000`, so this table is not a prediction for that model;
it describes the risk to long-held outputs. The risk is not hypothetical for
the current wallet: spendable outputs are sorted by amount descending and
ties keep scan (oldest-first) order, so equal-value coinbases are consumed
oldest-first. On a coinbase-heavy chain a real input can therefore be much
older than `H/10`. The cap also has a small-chain **fallback**: when the
window cannot supply `ring-1` decoys, the wallet removes the cap entirely.
That avoids failed spends but gives up old-decoy protection; the fallback
branch has no dedicated negative test. Both effects are residual risks, not
anonymity proofs.

**Decoy calibration.** The estimator is exact only for the distribution it is
given: eligibility is defined by the output-age supply inside the window, and
the tests check that decoy ages match that supply (the 100k-sample
`calibrated_decoy_ages_match_actual_gamma_output_distribution_100k` recovers
the synthetic Gamma(32, 1.0) supply to within 0.25 in `k` and 0.02 in
`theta`; the 100k-sample chi-square/KS checks use conservative mean-plus-eight-
sigma and `p > 0.001` thresholds). They do **not** show that output-age supply
equals real-spend ages. A uniform supply on 10..`W` has mean ≈ `W/2` and
variance ≈ `W²/12`, so method of moments gives `k ≈ 3` and `theta ≈ W/6`; the
fitted mode is then near `W/3`, far from the fresh ages. Real chains with
growing transaction volume have younger supply than this toy model, so the
actual `k` may be larger; the sign of the risk is what matters. Calibration
must be revisited against observed spend ages on a mature chain before any
mainnet anonymity claim.

Bigger rings reduce `1/n` and the fresh-member posterior, but they do not fix
a distribution mismatch: with `p_F≈0.0002` and `q_F=0.5`, the fresh-member
posterior is about 0.998 for `n=8`, 0.995 for `n=16` and 0.990 for `n=32`.
Bigger rings reduce the posterior only slightly in this regime; ring size is
not a substitute for calibration correctness.

**Subaddresses and recipient privacy (v0.6).** `ksub1` encodes the address
`(C, D, A)`; for the built-in wallet each index has its own `A_i = a_i G` and
effective spend key `b_i + m_i`. The 4096-address tests show no shared public
tag among sampled one-time subaddresses and no shared tag with the main
address. A view key for one index does not recognize payments to other
indices: the node and wallet tests construct a main-only watch and assert that
subaddress payments are not recognized, and the node sends a payment to a
subaddress watched with its own view key. This limits collateral view-key
exposure compared with a single shared view key. It does not hide from a
holder of the relevant view keys that all watched outputs belong to the same
wallet, nor does it hide the amounts those keys can decrypt. A payer who is
given the same one-time subaddress for two invoices can link them; the API
allocates a fresh index per call but cannot force the payer to use a fresh one.

**Residual risks.**

* Decoy selection is a statistical heuristic, not an anonymity proof. The
  calibration target is the **output-age supply**, not measured spent-output
  ages; the fresh-decoy and old-decoy tables above quantify the exposure when
  those differ. The temporal cap excludes old decoys but makes a real input
  older than the cap uniquely identifiable, and the wallet's oldest-first tie
  order for equal-value inputs can produce exactly that case. The small-chain
  fallback removes the cap.
* The temporal window's jitter is only 0..=32 blocks. It prevents a fixed
  cutoff assumption but does not hide the cap from an analyst who knows the
  policy; it adds at most 32 blocks of uncertainty.
* If the ring is 8, the naive anonymity set is 8 and the posterior for a
  distinctive age can be much higher than 1/8. Default 16 reduces but does not
  remove this. Ring degradation on young chains can drop below the configured
  size (never below 8), and early chains have small anonymity sets.
* A malicious or buggy wallet can choose bad decoys; consensus does not
  enforce the gamma law, the cap, calibration or the age-bucket construction.
  Only wallet-generated rings get these properties.
* Calibration is performed from the wallet's view of candidate outputs; an
  attacker who can feed a node a distorted chain view (eclipse) can bias the
  fitted shape. This is not separately tested.
* Gamma selection models spent-output age in Monero-style chains; KoStacon's
  coinbase-heavy early economy and largest-first input selection may not match
  that model. The residuals above should be treated as **high** for mainnet.
* Subaddresses are linked if the relevant view keys leak; a view-key holder
  sees all incoming outputs and amounts for the watched addresses. As in
  v0.4, outputs are not protected against a holder of the main spend key or a
  compromised host. There is no fixed-ring/post-quantum or ZK scheme.
* Fee tier leaks a coarse bracket; amount guessing remains possible when the
  analyst knows candidate values.
* The wallet file and RPC responses are only as protected as the endpoint; a
  compromised host sees keys/amounts in memory.

### 4.4 Dandelion++: origin hiding and deanonymization

**Attack.** Learn which node originated a transaction; exploit stem
propagation (black-hole/drop, timing, spy peers), correlate stem hops, observe
a node's only outbound peer, or use repeated epochs/traffic patterns.

**Mitigation.**

* Stem peer order is redrawn at epochs (time 600 s or 300 observed blocks,
  configurable), using a per-process random salt and epoch counter over current
  outbound peers. The origin chooses one epoch stem peer.
* Stem messages carry only the transaction and a hop counter; no source
  identity/address fields. Relays exclude the peer that delivered the stem
  and forward to one epoch stem peer; they fluff with probability `p_fluff`
  (default 10%) or at `hops >= stem_hops` (default 4). Origin immediate fluff
  probability is 10% by default.
* Fluff broadcasts exclude the sender and are relayed once per txid per node.
  The 5-node test checks that a node beyond the stem path learns only via
  fluff and sees `stem_received = 0`; epoch and p_fluff unit tests check
  rotation and boundary probabilities.
* Network summaries log only aggregate counters/epoch/peer counts, never
  addresses/IPs/txids/source identities. The node does not log transaction
  origins (mempool logs truncated txid, not source).
* Eclipse protection (`max_outbound`, per-IP cap, anchor seeds, bounded
  discovered pool, and v0.6 inbound/score limits) reduces the chance that the
  origin's only/first outbound peers are all attacker-controlled.
* Optional cover traffic (§4.5) masks traffic volume/timing.

**Residual risks.**

* Epoch graph rotation is a shuffled order of all outbound peers, not a
  disjoint subgraph with authenticated links; a spy controlling enough
  outbound peers sees stems directly. There is no anonymous routing for
  clearnet TCP; use the Tor transport (§4.8).
* No random per-hop delay or periodic fluff timeout is added to stems, so
  timing correlation by well-placed peers remains. A black-hole stem peer can
  drop the transaction; the origin keeps it in its mempool but does not
  automatically re-fluff it beyond normal relay of a locally submitted tx, so
  liveness may depend on peer selection.
* `p_fluff` and origin fluff use the process RNG and are not verifiable; a
  node can deviate. The origin still reveals the transaction to the first stem
  peer; Dandelion++ is not sender anonymity against that peer.
* P2P is plaintext TCP by default. Without Tor, a link observer sees every
  frame and timing even though the message fields do not contain a source.
* A node with a single outbound peer, or one eclipsed, cannot hide its stem
  path. Defaults improve this only probabilistically.
* Mempool contents are public via RPC to authorized callers; a global observer
  of mempool timing can correlate. Cover traffic is opt-in and limited.

### 4.5 Cover traffic

**Attack.** Distinguish cover self-transfers from real payments by amount,
timing, output pattern, frequency, fee tier, destination or the fact that they
come from the node's own wallet; correlate cover and real traffic; drain the
wallet through fees.

**Mitigation (v0.6).**

* Compile-time `cover_traffic` feature plus explicit runtime opt-in
  (`--cover-traffic` / config); default off. A binary without the feature
  reports `compiled: false` and every emission is a counted skip.
* The emitter advances on a caller-supplied interval (CLI default 60 s) and
  produces a normal, consensus-valid **self-transfer** through the same wallet
  builder: by default 1 KST back to the wallet's latest address, `MIN_FEE`
  (tier 0), default ring 16, current calibrated decoys, Bulletproofs, stealth
  outputs, Dandelion++ relay. It is a real spend, not a dummy. The amount is
  configurable in atomic units (`--cover-traffic-amount-atomic`,
  `cover_traffic_amount_atomic`, `NodeService::set_cover_traffic_amount`);
  `0` skips every tick, the default is 100,000,000 atomic (1 KST).
* It skips while finality-halted, when the wallet has no address, when the
  spendable balance is below `COVER_TRAFFIC_RESERVE + fee + amount`, or when
  construction fails (e.g. insufficient mature decoys). At the defaults the
  check is `available >= 0.1 KST + 0.01 KST + 1 KST = 1.11 KST`; a larger
  configured amount raises the floor by the same amount.
* Statistics are aggregate-only: `(sent, skipped)` counters exposed through
  diagnostics/metrics and a periodic log line with the aggregate count. No
  amount, address or txid is logged by the emitter.
* Tests cover compile-time absence, enabled emission, mempool admission,
  ring/output shape, mining, reserve, and v0.6 shape indistinguishability.

**Quantitative view.** Each emitted self-transfer burns `MIN_FEE` = 0.01 KST
(fees are burned) and returns its configured amount (default 1 KST) to the
wallet. The reserve prevents a tick when available funds are below
`reserve + fee + amount` (1.11 KST at the defaults), but it does **not** cap
total burn: each tick can consume 0.01 KST of everything above that floor. At
the default 60 s interval there are at most 1,440 ticks/day; a continuously
emitting node could burn up to 14.4 KST/day and eventually leave only the
≈1.11 KST floor (higher if the configured amount is larger). The v0.4
statement “it cannot drain the wallet” should be read with that qualification.
For a wallet with `B` KST available and default settings, the maximum burn
over emissions is about `B - 1.11` KST, subject to fee and output dynamics.
Operationally, enable cover only on a funded, carefully monitored test wallet.

On indistinguishability: the v0.6 tests assert the same consensus-visible
shape as a user self-transfer of the same amount at tier 0 — version, input
count, output count, ring 16, signature width, confidential fee fields, wire
weight, JSON schema, and no cover-specific metadata field — and compare the
ring-age distributions of 16 default-amount cover and 16 ordinary
self-transfers (KS). They do not assert that cover cannot be told apart from
an arbitrary payment: the default amount is 1 KST, the tier is 0, the interval
is regular, and the recipient is the wallet itself. A non-default configured
amount is not covered by the statistical test and may change the public
shape/output count. If a node emits `lambda_c` cover transactions per minute
and has `lambda_r` ordinary 1 KST tier-0 payments per minute, a Bayesian
observer who knows the emission is enabled estimates
`P(cover | 1 KST tier-0 payment) = lambda_c / (lambda_c + lambda_r)`. With
`lambda_c = 1/min` and `lambda_r = 0.01/min`, that is about 99%; the cover
mechanism primarily adds plausible deniability to the wallet's overall
activity, not a proof that a given payment is a payment. An observer with RPC
or metrics access can also see the compiled flag and sent/skipped counters.

**Residual risks.** A self-transfer is a real transaction; an analyst may
identify its repeated amount/interval, its tier-0 fee, its self-transfer
nature, or link the recipient output to the wallet through timing, change
heuristics or the wallet's own behavior. There is no padding of real traffic
to a common amount or schedule, and no mixing with other users. The feature is
off by default; enabling it on a wallet with a distinctive balance or pattern
can make the wallet more conspicuous. The emitter's stats are visible to an
RPC caller. The mechanism is camouflage, not a proven anonymity system.

### 4.6 Deep reorganisation and persistent finality halt

**Attack.** Present a longer competing chain replacing more than 12 blocks
(history rewrite, exchange double spend, chain split exploitation); clear a
halt by restarting the process; trigger a halt to censor liveness.

**Mitigation.**

* Fork choice is cumulative work with lower-hash tie-break. A best tip that
  would replace more than `FINALITY_DEPTH = 12` active blocks is refused; the
  active chain is not switched, the candidate block is rejected with a
  consensus error, and a `FinalityHaltRecord` is persisted in SQLite.
* While halted, block imports, transaction submission and mining refuse with
  an explicit error. The flag is restored by `NodeService::open` before
  service; `/health` (503, halted), `/ready` (503), `kostacon_finality_halted
  1`, `getfinalityhalt`/diagnostics and stderr warnings expose it.
* Only `resetfinalityhalt` with `RESET_FINALITY_HALT` clears storage and
  memory; the node stays on its current active chain. Operator runbook is in
  `docs/TESTNET.md`.
* Tests cover a deep reorg/halt, shallow reorg success, halt persistence in
  storage, restart restoring the halt, health/ready/metrics, refused mining/
  imports, wrong confirmation leaving the halt, confirmed reset, and reset
  persistence across restart.

**Residual risks.** Depth 12 is a parameter, not a cryptographic finality
guarantee; a majority-work attacker can mine a competing chain within the
window. Restart/reload keeps the halt but an operator can delete the SQLite
row or datadir; process/datadir trust is assumed. After a halt, liveness stops
until intervention. A confirmed reset does not choose the safe branch
automatically; the operator must verify an independent chain (see runbook).
The side-branch block that triggered the halt may already be archived, though
not active.

### 4.7 Eclipse, connectivity, partition recovery and peer discovery

**Attack.** Fill a victim's outbound/inbound slots with attacker nodes to
isolate it, feed a false chain, or observe transactions that would otherwise
be stem-hidden. Partition the network so two groups mine independently, then
heal and try to force an unsafe reorg or suppress propagation.

**Mitigation.**

* Connection caps (`max_outbound = 8`, `max_inbound = 64`, per-IP outbound
  diversity `max_outbound_per_ip = 4`), slot reservations before handshake
  (`pending_*`, RAII guards), and rejection counters.
* Anchor seed peers always retried; gossiped candidates go to a deduplicated
  bounded pool (64); invalid/empty/duplicate addresses ignored. `.onion`
  addresses accepted only by a transport that supports onion peers.
* Handshake requires `P2P_PROTOCOL_VERSION = 3` and identical `chain_id`
  (genesis hash); wrong values are rejected. Non-zero `pouw_root` headers are
  rejected by SHA-256 nodes and vice versa, so different consensus engine
  networks cannot mix blocks even with the same genesis.
* The Tor transport hides the node's IP from peers and allows `.onion`-only
  bootstrap without clearnet seed exposure.
* **Partition recovery (v0.6).** On an inbound handshake the node compares
  the peer's height/tip with its own. If the peer is higher it requests
  headers first; if heights are equal/lower but the tip differs it requests
  headers around its own tip height to locate the fork point, then fetches
  bodies by hash. Header batches are validated for version, height, parent
  link, timestamp, expected difficulty and PoW before any body is requested.
  Every valid block is retained, including side branches. Fork choice then
  selects the heaviest valid chain; a recombination at depth `<= 12` is
  applied automatically. On a reorg the canonical state is rebuilt, the
  mempool is rebuilt from still-valid transactions, and sync resumes.
* The v0.6 test `partitioned_nodes_heal_to_the_heaviest_chain_and_resume_sync`
  creates two isolated nodes, mines 18 blocks on A and 2 on B, connects them,
  and asserts B converges to A's tip at height 18, retains its orphaned fork
  blocks as a non-canonical side branch, loses its fork-only coinbase balance,
  then receives a post-heal transaction, relays it to the mempool, and syncs
  ten more blocks to height 28. Header-first validation is separately exercised
  by `headers_first_validates_before_requesting_bodies`.

**Quantitative view.** Automatic healing is bounded by the finality depth:
if the losing side's divergent branch has more than 12 blocks, importing the
heavier chain is exactly the deep-reorg case that persists a halt. A partition
that lets either side build more than 12 blocks since the fork point will
therefore halt the losing node on healing rather than reorganize it. At the
2 s target block time, 12 divergent blocks corresponds to roughly 24 s of
expected chain time; during a real partition the hash rate is split across
sides and wall-clock time is typically longer (timestamp variance makes the
bound inexact). The test covers an 18-vs-2 fork, i.e. a 2-block losing
branch, inside the automatic window. There is no test for a losing branch of
13+ blocks and no automatic recovery from such a halt; operator intervention
is required (§4.6). Outbound slot exhaustion is bounded by 8 outbound / 4 per
IP; inbound slots have a total cap of 64 but **no per-IP inbound cap**
(§4.14).

**Residual risks.** No authenticated peer identities, prefix bucketing,
proof-of-work handshake or cryptographic ban list; a Sybil attacker with many
IPs/source ports can still occupy slots. Clearnet P2P is plaintext and
unauthenticated beyond protocol/chain-id; a MITM can drop/delay/modify frames.
A stalled peer occupies a slot until timeout. Discovered-peer gossip is
unauthenticated and can be poisoned (bounded). A partition deeper than 12
blocks is not auto-healed. If started with no seeds and isolated, only
`GetPeers`/`Peers` discovery remains.

### 4.8 Network anonymity via Tor (feature `tor`)

**Attack.** Correlate a node's IP with its transactions, eclipse it, observe
the timing/volume of onion connections, or compromise the local SOCKS5 proxy.

**Mitigation.**

* Feature-gated `TorTransport` dials `.onion:port` through a local SOCKS5 proxy
  (no-auth, RFC 1928 CONNECT with domain address); clearnet peers use direct
  TCP. The v3 onion hostname format is validated (56 lowercase base32
  characters + `.onion`). Bootstrap seeds may be `.onion`; clearnet seeds do
  not reveal the onion peer's IP. `TcpTransport` rejects onion addresses
  explicitly rather than silently leaking DNS.
* Operators can publish a hidden service forwarding to the node's local
  listen address and use `.onion` announce addresses. No Tor client is
  embedded; the local proxy (system Tor/arti) is trusted for circuit privacy.
* Tests use a mock SOCKS5 proxy and two real P2P Network instances; they assert
  the `.onion` target/port reaches the proxy and peers handshake, plus explicit
  failure behavior when the proxy is unavailable or wrong.

**What Tor does not solve.** A global passive Tor-level observer or
end-to-end traffic correlation, compromised guards/exit relays (onion
services avoid exits but not correlation), traffic volume/timing analysis,
malicious onion peers, application-level leaks (RPC txids, mempool timing,
IP leaks from other processes), and local SOCKS5/OS compromise. The node does
not hide that it runs a blockchain node from the local network or the hidden
service operator. Tor is optional and off by default; mixing onion and
clearnet peers is allowed by design, and a clearnet leak elsewhere can
deanonymize.

### 4.9 Wallet file, keys, passwords, exports, seed disclosure and watch-only

**Attack.** Steal `wallet.json` or a backup and spend funds; brute-force weak
passwords; downgrade to plaintext; extract secrets via an unauthenticated RPC;
recover old seed material from the file; tamper with the file; or use a
view-only credential as if it were spending authority.

**Mitigation (v0.3–v0.5 baseline, unchanged in v0.6).**

* Default daemon policy requires `KOSTACOND_WALLET_PASSWORD`; new wallets are
  created encrypted with Argon2id (m=64 MiB, t=3, p=4) + AES-256-GCM v3
  envelope. Only the explicit `--no-encryption` flag allows a plaintext
  development wallet and prints a warning. Missing/wrong password fails
  startup; the password is never a CLI argument.
* Each envelope has a random 16-byte salt and 12-byte nonce; seed, mnemonic and
  metadata exist only as AEAD ciphertext. Any tamper or wrong password fails
  authentication. v1 files are rejected; v2 PBKDF2 envelopes are decrypted and
  re-encrypted to Argon2id on open.
* `getseed` requires the node wallet password with constant-time comparison
  (or the explicit `SHOW_SEED` acknowledgement for a plaintext dev wallet);
  `getseed`, `exportwallet`, `importwallet`, `backup_export`, `backup_import`,
  `seed_export`, `resetfinalityhalt`, `encryptwallet`, `restorewallet`,
  `setringsize`, `createwatchwallet` and `banpeer` are admin methods,
  optionally requiring mTLS. `watchonlyaddaddress` is available only after a
  watch-only wallet exists in memory.
* `exportwallet` encrypts the portable payload under a separate backup
  password; `importwallet` authenticates before replacing the embedded wallet.
  A wrong backup password does not overwrite the existing wallet.
* Wallet history/ownership RPCs are local-owner surfaces; chain RPCs and
  metrics expose no plaintext financial field.
* Tests cover Argon2id defaults/tamper/wrong password/legacy v2 upgrade,
  encrypted restart, default plaintext refusal, seed confirmation, export/
  import and history.

**Watch-only wallet (v0.6).** `WatchOnlyWallet` stores one `(view_secret,
address)` pair per watched address and never a spend secret. It recognizes
outputs via ECDH, decrypts the amount/blinding, and accepts an output only if
the recovered opening matches the commitment and the output's Bulletproof
range proof verifies. It can report total/available/immature amounts for
watched addresses. It cannot compute key images, sign CLSAG or build a
transaction: `can_spend()` is constant `false` and `try_spend` is a hard error
(“watch-only wallet has no spend key”); the `watchonlysend` RPC is refused the
same way. Each address must be added with its matching view key; a wrong view
key is rejected. Because the built-in wallet has independent per-index view
keys, a main-only watch does not recognize subaddress payments; the operator
must supply each index's view key. The node's watch-only wallet is in-memory
only and is not persisted across restart. `WatchOnlyOutput.spent` is always
`None` and `watchonlybalance` reports `spent = 0`: without key images it cannot
know whether an output has been spent. Its gross total therefore equals the
spending wallet's unspent total plus the value of previously spent owned
outputs; the node test asserts that relationship after a spend. The v0.6 tests
also check that a tampered range proof is dropped, foreign view keys recognize
nothing, and the real wallet's spent count is nonzero while the watch-only
count is zero.

**Quantitative view.** For the addresses for which it is given view keys, the
watch-only holder gets 100% visibility of incoming outputs and amounts
(subject to the range-proof checks) and 0% spend authority. It gets no
information about spent status, so a balance can be overstated by the total
value of all watched outputs already spent—unbounded over the wallet's
history and growing with every spend if the wallet is watched long-term. The
node RPC's `address_index` is the watch-only entry position, so callers that
add addresses out of wallet index order may see labels that do not match the
spending wallet's indices. The view-only state is lost on restart; an operator
must recreate it from the view keys, which means the exposure is not a
persistent credential in the datadir.

**Residual risks.** A weak user password is brute-forceable offline; Argon2id
raises cost but does not fix weak entropy. Seeds/keys/passwords exist in
process memory and swap; no secure element, zeroization, auto-lock or
memory-scrubbing guarantee. Wallet files are written directly rather than via
an atomic replacement. A view-key holder learns all incoming outputs/amounts
for the watched addresses, and can often infer change and transaction
relationships by recognizing outputs to watched addresses; this is the
intended watch-only trust model but should be an explicit disclosure. A
watch-only balance is gross, not spendable, and must not be used as a final
balance. The `address_index` label is local positional metadata, not a proof
of derivation index.

### 4.10 RPC exposure

**Attack.** Reach the RPC port from an untrusted network, bypass auth/mTLS,
invoke admin methods accidentally, exhaust the listener with requests, or read
secrets from responses/logs.

**Mitigation.**

* RPC API 4; request headers/`api_version` 4 and 3 are accepted. API v2
  clients are rejected. The server keeps the v0.3 TLS, bearer-token,
  per-IP token-bucket, health/readiness and metrics surfaces; admin methods
  can require mTLS with a verified client certificate.
* New v0.6 methods are `createwatchwallet`, `watchonlyaddaddress`,
  `watchonlyoutputs`, `watchonlybalance`, `watchonlysend`, `banpeer` and
  `getpeerscores`. `createwatchwallet` and `banpeer` are in the admin list;
  watch-only output methods require an existing in-memory watch wallet;
  `watchonlysend` refuses to spend. Watch-only output responses contain
  amounts and outpoints to the local caller, like the existing owner history
  methods; chain RPCs still never return plaintext amounts/addresses/keys.
* Bearer-token comparison is constant-time; wallet password confirmation is
  constant-time byte comparison. Secrets are not written to node logs;
  logs can contain truncated txids, heights, peer addresses/agents, addresses
  returned by `getnewaddress` and aggregate counters.
* Tests cover TLS listener refusal of plaintext, mTLS admin gating, bearer
  protection of metrics/ready (but not health), per-IP rate limiting and the
  full registered-method malformed-parameter sweep.

**Residual risks.** The RPC exposes a powerful local surface. Binding beyond
loopback without TLS and a token, or allowing admin methods without mTLS, can
lead to wallet/seed/window manipulation. The rate limit is per IP and token
bucket based, not a defense against a local process. New watch-only methods
can leak all incoming outputs/amounts for watched addresses to any caller
authorized for the endpoint; the watch-only wallet is not a separate privilege
domain from the embedded spending wallet. Peer-ban and watch-wallet admin
methods inherit the same mTLS policy as other admin methods; operators who
disable mTLS lose that separation. mTLS is the only per-method authorization
boundary; there is no per-method RBAC.

### 4.11 PoUW attacks (feature `pouw`)

**Attack.** Mine invalid matmul results; grind headers/nonces to bias the
challenge or target; exploit verification cost asymmetry for DoS; outsource or
reuse work; centralize mining; manipulate difficulty across engines; or
overstate the “useful” nature of the computation.

**Mitigation.**

* `PouwEngine::verify_pow` deterministically recomputes `A`, `B`, `C` from the
  seed committing to all static header fields and nonce, checks `pouw_root`,
  then checks the Blake3 target hash (which includes the encoded header and
  its `pouw_root`). `validate_block` checks the expected cost-aware LWMA
  difficulty and engine predicate; elaboration is in `docs/SPEC.md` §6.3.
* The seed and matrices are derived from the header with domain-separated
  Blake3; no external data or prover-chosen work is accepted. A miner cannot
  claim a result other than the unique product for that header/nonce.
* SHA-256 and PoUW predicates are mutually exclusive (`pouw_root == 0` vs
  recomputed root), so a block from one engine cannot be replayed under the
  other. Engine selection is explicit at node startup; unavailable engines are
  startup errors; both share transaction/block validation and engine contract
  tests.
* Cost-aware LWMA uses `cost_unit = DIM^3` so changing dimension changes work
  accounting; min/max clamp prevents runaway bits. Target 10 s/finality depth
  12 apply to the PoUW network.
* **v0.6 kernel optimization.** `matmul_mod` now transposes B once and
  accumulates four products per modular reduction. The result is required to
  be bit-identical to the v0.5 schoolbook kernel. The v0.6 differential tests
  compare the optimized kernel with the independent schoolbook loop for
  dimensions 0..=9, the explicit remainder dimensions and the consensus
  dimension 32, including all-max, all-ones and all-zeros boundary matrices,
  identity matrices, determinism and range checks. This is a performance/
  correctness change, not a consensus change.

**Residual risks.**

* **Verification cost asymmetry:** at testnet parameters one verification
  costs one 32×32 matmul; mining averages many attempts. An attacker can send
  many valid-difficulty headers/blocks to consume CPU; there is no separate
  PoUW admission fee or block-level batch for PoUW headers. The v0.6 default
  200 msg/s per-connection rate limit and peer scoring raise the cost of
  flooding but do not make verification free. Fuzzing/benchmark evidence is
  bounded; no production-scale GPU/ASIC analysis exists.
* **Not Pearl and not ML-useful:** the product is not used for ML training or
  inference; Pearl compatibility, NTT-based constructions and production
  parameters are absent. Calling it “useful work” is only about deterministic
  arithmetic.
* **Grinding/selfish mining:** like any PoW, a miner can withhold blocks and
  execute selfish-mining/reorg strategies within the finality window. Header
  nonce/seed grinding cannot forge a product for the wrong header due to
  binding, but it can search nonces as intended. There is no checkpointing or
  anti-selfish-mining rule.
* **Outsourcing/replay/centralization:** matmul work is not bound to a useful
  external dataset, so work can be outsourced/ASIC-accelerated and pooled;
  no unique-work registry or proof-of-personhood exists. A single pool can
  dominate a small testnet.
* **Difficulty manipulation:** cost-aware LWMA is deterministic and clamped,
  but timestamps are miner-controlled within the 120 s future bound; as with
  any LWMA, manipulation within bounds can bias retargeting. No median-time
  rule beyond monotonicity is enforced, and there are no checkpoints.
* **Genesis:** the embedded genesis is a shared, engine-agnostic trust anchor
  created with SHA-256 and zero `pouw_root`; PoUW nodes start from it without
  validating a matmul proof for height 0. This is intentional but means the
  genesis is not PoUW-mined and must be distributed/verified out of band.

### 4.12 SPV client attacks and limitations

**Attack.** Serve a false header chain or malicious Merkle proof; hide/alter
transactions; correlate txid requests to the wallet; eclipse the client;
supply a well-formed transaction with nonexistent ring members, invalid CLSAG
or reused key images; exploit view-only scanning to misreport amounts.

**Mitigation (v0.6 emphasis).**

* The SPV client validates the supplied genesis under the configured engine,
  checks handshake protocol/chain id, and validates every header for version,
  sequential height, parent link, non-decreasing timestamp, expected
  difficulty from its accepted chain, engine PoW/PoUW predicate, and non-zero
  Merkle root before appending. It requests only headers first, then a
  `TxProof`.
* **Pipelined header sync (v0.6).** While the current 64-header batch is being
  validated, the client sends the next `GetHeaders` only if the peer's
  advertised height reaches the prefetch point. TCP ordering keeps the
  response mapping unambiguous. Each header is still validated before it is
  appended; the first invalid header returns an error and the chain stops at
  the last valid height. A peer that under-delivers before its advertised tip
  makes the next header check fail as a broken chain. The prefetch is bounded
  to one batch (64 headers) and gives no acceptance shortcut.
* `verify_tx_proof` checks the requested txid matches the proof transaction,
  the referenced height is within the accepted chain, the block hash and
  Merkle root match the accepted header, the Merkle branch has the exact
  depth for `tx_count` and verifies, and then checks transaction validity
  without the UTXO set.
* **SPV transaction validation (v0.6).** Coinbases run full
  `validate_coinbase`. Regular transactions check version/shape, ring sizes
  8..=32, stealth keys, non-identity commitments, valid transaction public
  key, fee-tier bound, fee commitment and threshold proof, well-formed input
  commitments and key images, no duplicate key image inside the transaction,
  and the confidential balance equation. All output range proofs plus the fee
  range proof are verified in one parallel `verify_range_batch` call with the
  same accept/reject semantics as individual verification and the lowest
  failing index reported. The integration test proves the valid coinbase
  proof is accepted, a tampered range proof is rejected by
  `validate_spv_transaction`, and the view scan yields no output for it.
* View scanning uses the wallet's view secret to recognize the one-time key
  and accepts an output only when the decrypted `(amount, blinding)` opens the
  commitment and the output range proof verifies. Foreign keys/index tests
  reject false positives.
* The v0.6 integration test also checks the proof cache (cache hit reuses a
  verified tuple; a cached txid with a tampered tx is rejected), the sequential
  proof-list helper over two real proofs (it stops at the first failing proof,
  returning index 0 for the tampered entry), and pipelined header sync
  reporting at least one round with all 3 headers accepted. The proof-list
  helper iterates proofs in order; the parallel batch is over the range proofs
  inside each transaction, not across transactions.

**Quantitative view.** The header chain is the client's only source of
inclusion certainty: each accepted header has expected difficulty and PoW, but
the client has one peer and no multi-peer comparison, so against an eclipsing
peer its liveness/view is fully controlled (probability 1 that a single
byzantine peer can withhold/delay); forging a header still requires the
network's work. At most 64 headers are in flight ahead of validation, so the
pipelining adds no unbounded buffering. Per proof, SPV verifies at most 17
range proofs (16 outputs plus fee) for the default consensus limits; it does
**not** verify CLSAG, ring-member existence, ring maturity, or cross-
transaction key-image uniqueness. A malicious miner can include a
transaction with invalid signatures or a reused key image, and an SPV client
with only that peer cannot distinguish it from a valid transaction. The proof
cache is keyed by txid and holds (height, block hash, Merkle root); it has no
size eviction, so a long-lived client accumulates entries, but each is small
and only for proofs it verified.

**Residual risks.**

* SPV is weaker than a full node: header-only clients cannot verify full
  block validity; ring membership/existence/maturity and CLSAG signatures are
  not checked, and cross-transaction key-image reuse is invisible. A malicious
  peer could feed headers whose transactions reference nonexistent/non-mature
  inputs while individual proofs are well-formed. The range-proof/balance
  checks rule out value inflation but not double spends or invalid signatures.
* No fork following: the accepted header chain is append-only; a reorg or a
  peer serving a better fork requires reconnecting with another peer/state
  reset. A malicious peer can withhold or delay headers. Pipelining does not
  change this.
* Eclipse/Sybil on the single SPV peer is unmitigated; no multi-peer header
  comparison, checkpoints or authenticated peer identities. ZK proofs of
  header validity are out of scope.
* Privacy: each `GetTxProof` reveals which txid the client is interested in to
  the queried peer. No bloom filters/PIR; Tor/reverse proxy is an operational
  mitigation, not built into the SPV client (plain TCP only). `.onion` peers
  are not dialled by this client. Range-proof batching is local and does not
  hide the request pattern.
* View-only scanning reports no spent status/key images (without spend key)
  and may report outputs that are already spent by another path; wallet
  software must not treat it as a final balance. `tx_count` is informational;
  the Merkle root/branch binds inclusion, and duplicated-last-node trees do
  not cryptographically commit to a unique leaf count.
* The SPV client currently has a single peer connection, no persistent header
  store, no chainwork selection, and no rate limiting; production use would
  need these plus hardened peer diversity. There is no dedicated test for a
  peer that under-delivers after a prefetch or serves an invalid header in a
  pipelined batch; the normal header-validation tests cover the validation
  predicate, not those transport edge cases.

### 4.13 Storage corruption, crash recovery and schema migration

**Attack/accident.** Crash mid-write, truncated/corrupted DB, downgrade/upgrade
attempts, manual tampering, partially migrated schema data, wrong
`pouw_root`/commitment rows, or a node restart losing pending transactions or
peer reputation.

**Mitigation.**

* `open` checks schema version before table use. v1 and unknown versions are
  rejected. Schema 2 (v0.2.0) is rejected with instructions to run
  `migrate_v2_to_v3`, which in v0.6 archives the v2 chain tables, preserves
  operator meta, clears chain state for a fresh sync, records migration
  metadata and lands directly on schema 4; it still requires a fresh chain
  sync. Schema 3 (v0.3.0–v0.5.x) is rejected on direct open with instructions
  to run `migrate_v3_to_v4` (or the daemon's `--migrate-storage`). Neither is
  silently reinterpreted.
* **Schema v4 (v0.6).** `migrate_v3_to_v4` is an explicit, single-transaction,
  additive in-place migration. It creates `mempool`, `peer_scores` and
  `schema_migrations` and records schema 4/`schema_migrated_from = 3`. Chain
  tables (blocks, transactions, canonical, outputs, key_images), the finality
  halt and operator meta keys are preserved verbatim; no resync is needed.
  Re-running it refuses (“already at storage schema version 4”). The test
  simulates a schema-3 database, asserts direct open fails, runs the
  migration, checks block/output counts, the finality halt, operator meta,
  `check_integrity = "ok"`, usable mempool/peer-score tables, and a second
  migration refusal.
* WAL mode, `synchronous = NORMAL`, one SQLite transaction per canonical-chain
  update, atomic blocks/outputs/key-images/canonical updates.
  `check_integrity` runs SQLite's integrity check plus block
  hash/height/parent/`pouw_root`, canonical-chain, commitment, range-proof and
  key-image checks.
* **Persistent mempool and crash recovery (v0.6).** The mempool snapshot (up
  to 1024 txs / 16 MiB by default) is stored in the schema-4 `mempool` table
  plus a compact meta record for counters/RBF history, written in one SQLite
  transaction. The file-based `Mempool::save_to_path` writes a JSON snapshot
  to a sibling temp file, fsyncs and renames it. On `NodeService::open` the
  snapshot is restored against the current chain: entries are sorted by
  original `(received_at, seq)`, TTL-expired entries are dropped (TTL counted
  from first receipt), and each survivor is revalidated against current chain
  state (so now-mined/conflicting/tampered transactions are dropped). Original
  arrival time, sequence, counters, RBF replacement count/map and ordering are
  preserved for survivors. A corrupt SQLite mempool blob makes the snapshot
  load fail; the node then opens with an empty mempool and the chain intact.
  The node test rewrites a row's arrival time to simulate expiry, rewrites its
  data blob to `X'7B'` to simulate a partial/corrupt write, and verifies the chain
  height/tip remain intact and the node accepts new transactions afterwards.
* Peer reputation is persisted in schema-4 `peer_scores` and loaded when the
  service attaches its network handle at startup. The listener is started
  first, so there is a narrow window in which inbound connections can arrive
  before the loaded bans take effect. Peer disconnect and operator `banpeer`
  trigger a save; scores are also exposed by `getpeerscores`.
* Extended tests cover v2 archive migration counts/columns/metadata, v1
  rejection, reorg rebuild, persistence of `pouw_root`, decoy index semantics,
  finality-halt persistence, injected corrupt commitment/proof/key-image rows
  and the v3→v4 migration above.

**Quantitative view.** The chain and mempool are separate SQLite transactions.
A crash between a chain commit and a mempool snapshot can leave a snapshot
containing transactions that are now mined or conflicting; restore drops them
by revalidation. A crash before a mempool snapshot commit loses the most
recent in-memory mempool mutation (pending transactions), not chain state; a
wallet can rebroadcast. Because each successful admission and each
active-tip change (including mining and reorgs) rewrites the snapshot, the
exposure window is one mutation and snapshot serialization, not the whole TTL. Under default `synchronous = NORMAL`, a power failure can
still lose recently committed transactions that the OS had not flushed, while
leaving the database structurally consistent. Worst-case restore is bounded
by the mempool limits (1024 txs / 16 MiB), and the default TTL is 3,600 s, so
a downtime longer than that empties the restored pool. Peer-score crash loss
is bounded by the last disconnect/operator save; automatic score updates
between those saves are not durable. There is no injected crash test at commit
boundaries and no fsync benchmark; the proof of crash consistency is the
SQLite transaction boundary plus the revalidation tests.

**Migration cost.** Schema v3→v4 creates three tables, inserts one migration
row and two meta values, and counts chain rows for its report; it copies no
chain rows and needs no resync. Its cost is dominated by those count queries
(linear in the number of blocks, transactions, outputs and key images) and
the DDL, plus disk space for later mempool/peer-score rows. Schema v2→v4
renames the old chain tables to archives, creates fresh tables and requires a
full resync; archive rows remain on disk, so disk use is roughly old archives
plus the new chain. Both migrations are explicitly offline: the node must be
stopped, and there is no online migration. A 1,000,000-block archive moves no
block payload with a rename, but the resync and any later compaction are
proportional to chain size; these figures are operation estimates, not
benchmarks measured in this release.

**Residual risks.** No backup/automation or automatic repair; local disk
compromise defeats integrity checks. SQLite WAL/SHM may retain deleted data;
chain, mempool and peer-score tables are unencrypted. The mempool snapshot
contains full pending transactions and peer addresses. A crash between block
insert and canonical switch may leave unreferenced side data (it is re-read
and integrity-checked); filesystem-level atomicity/durability depends on
OS/SQLite settings. Migration preserves old tables and operator meta, but the
v2→v4 path does not preserve chain continuity; a v2 archive migration still
requires a fresh sync. The v3→v4 migration has no fault-injection test at the
DDL/commit boundary; the single transaction is the design argument, not a
mechanically checked guarantee. Restoring a corrupt snapshot silently yields
an empty mempool (the node does not surface the snapshot error as fatal);
pending transactions may need rebroadcast. There is no automatic mempool
migration from file snapshots to SQLite; the two formats are separate.

### 4.14 P2P/parser DoS, peer scoring, rate limiting and bans

**Attack.** Huge/malformed frames, invalid lengths, unknown messages, deeply
nested/large JSON, malicious headers/blocks/proofs, thousands of peer
addresses, simultaneous connections, or message floods that consume CPU,
slots or disk. Reconnect from new source ports to evade an address-keyed ban.

**Mitigation.**

* 4-byte big-endian length; zero or >64 MiB rejected before allocation; JSON
  decode failures are errors. `FrameReader` tolerates partial reads but caps
  frames. Frame fuzzing/replay.
* Consensus bounds: input/output counts, ring 8..=32, tx/block limits, fee
  tiers, timestamp drift, ring resolution/maturity, max header batch (node
  512, SPV 64), sync batch limits. Headers are validated before body requests;
  invalid prefix stops download. Side-branch body requests are capped at 64
  per header batch.
* Mempool bounds (1024 txs / 16 MiB / 3600 s by default), fee-tier eviction,
  duplicate/key-image rejection, flush/bounds on seen sets.
* Peer caps, pending slot reservations, bounded discovered pool, per-IP
  outbound limit.
* **Peer scoring (v0.6).** Scores are keyed by remote address string, start
  at 100, and range up to 200. A valid message adds 1; an invalid message or
  rate-limit excess subtracts 25; a handshake failure subtracts 10. A score
  at or below 0 imposes a ban for 3,600 s; an operator ban can set an arbitrary
  positive duration. Banned inbound connections are refused in the accept
  loop before consuming an inbound slot. Bans and scores are exposed over RPC
  and persisted in schema v4.
* **Per-connection token bucket (v0.6).** Enabled by default at 200
  messages/second sustained and a 400-message burst. A violation drops the
  connection and records a rate-limited event; the next connection from the
  same identity can accumulate more violations and be banned. Handshake
  failures are penalized separately. The limiter can be disabled explicitly;
  a disabled limiter still scores valid messages but never rate-limits.
* **Partition/peer discovery** is covered in §4.7.
* Deterministic corpus replay/mutation covers P2P frames (including
  `GetHeaders`/`Headers`/`GetTxProof`/`TxProof`), transaction/block/RPC
  parsing, proof verification and frame length edge cases; no-unsafe crates.
  v0.6 adds a batch-verification differential fuzz target (up to 32
  commitment/range-proof pairs; the batch result must equal the conjunction of
  independent verifiers).

**Quantitative view.** The defaults imply a theoretical per-connection burst
of 400 messages and a sustained 200 messages/s. With all 64 inbound slots
occupied, that is up to 25,600 messages in a burst and 12,800 messages/s
across the node, before PoW and validation work; each frame can be up to
64 MiB, so this is not a byte-rate guarantee. The limiter is per connection,
not per IP or per byte. A single host has no per-IP inbound cap, so it can
occupy the 64 inbound slots with 64 connections. Ban enforcement requires four
rate-limited/invalid events from score 100 (4 × 25) or ten handshake failures
(10 × 10) from a *single address string*; the address includes the source
port, so reconnecting with a new ephemeral port creates a new identity. Valid
messages recover +1 per message (up to 200), so a peer with a low but positive
score can repair it; a banned identity (score below 0) does not earn points
while banned, and after the ban expires its next recorded event re-applies a
ban, so bans are effectively sticky for that address string. There is no
expiry/forgiveness for the score itself. The peer-score map and `peer_scores`
table have no visible size eviction in v0.6, so a long-running node with many
distinct addresses grows them; the table contains remote addresses.

**Residual risks.** No cryptographic peer identities; address-keyed scoring
is evadable by source-port/IP rotation and can penalize NAT-shared peers.
No per-IP inbound cap; inbound slot exhaustion remains cheap. Rate limiting
counts messages, not bytes or verification cost, and 64 MiB frames remain
generous. Validation (Bulletproofs/CLSAG, SPV transaction, PoUW matmul) is
CPU-heavy and batch fan-out can occupy all cores for one large transaction;
mempool admission has a base fee and tier but no dynamic verification-cost
pricing. Fuzzing in the offline suite is deterministic mutation, not
coverage-guided; libFuzzer targets need external crates. Ban expiry is not a
rehabilitation policy, and an address ban may lock out an innocent peer behind
a shared NAT. Peer scores are persisted only on disconnect/operator action;
a crash can lose recent automatic penalties, and persisted bans are loaded
only after the listener starts (a narrow pre-load accept window). Persisted
peer addresses and mempool data are unencrypted at rest.

### 4.15 Mempool manipulation, spam, persistent mempool and RBF

**Attack.** Flood the mempool with low-fee transactions to evict honest ones;
hold conflicting transactions; relay invalid txs; exploit TTL/seen caches;
replace another user's transaction; or lose/duplicate transactions across a
restart.

**Mitigation.**

* Admission requires full consensus validation against chain+mempool
  key-image sets; duplicates/conflicting key images rejected. Fee-tier
  priority and eviction: a newcomer is accepted only if its tier is strictly
  higher than the worst retained entry when full; TTL expiry; bounded tx/byte
  sizes. Entries carry no plaintext amounts.
* Locally forwarded transactions are Dandelion++; fluff relay is bounded by a
  per-txid seen set. `getrawmempool` exposes txids/tier/size/arrival/key
  images (public data), no amounts.
* Mining takes mempool txs in priority order and validates each block.
* **Persistent mempool (v0.6).** The snapshot (transactions plus
  arrival/sequence metadata, counters, RBF replacement map, format version 1)
  is stored in SQLite schema v4 and restored with revalidation; see §4.13.
  The file-based JSON snapshot is written atomically (temp file, fsync,
  rename). A missing snapshot is not an error; a corrupt/wrong-version file
  is an explicit error for the file API; a corrupt SQLite blob causes the node
  to skip restoration and start with an empty mempool.
* **Replace-By-Fee (v0.6).** A mempool entry may be replaced only when the
  replacement spends **exactly the same key-image set** (the identical real
  inputs) and declares a **strictly higher public fee tier**. The replacement
  is fully validated against chain state plus every mempool entry except the
  one being replaced; the old entry is removed only after validation succeeds.
  If the replacement fails validation, the original remains. Any other
  key-image conflict is rejected exactly as in v0.5 (the error names RBF).
  RBF counters and the old→new txid map are persisted in the snapshot.
* Tests cover snapshot round-trip/order/counters/version errors, expired and
  now-mined entries, invalid/tampered entries, the identical-key-image and
  higher-tier requirements, non-identical conflicts, failed-replacement
  atomicity, and node restart recovery with TTL expiry and a corrupt blob.

**Quantitative view.** Fee tiers are fixed public brackets: tier 0
[0.01, 0.02) KST, tier 1 [0.02, 0.05), tier 2 [0.05, 0.10), tier 3
[0.10, 1.00), tier 4 at least 1.00 KST. The exact fee never enters the wire
format. RBF uses only the tier, so there is no way to signal a fee bump within
a tier: a replacement must jump to a strictly higher tier. From an initial
tier 0 a given input set can be replaced at most four times (0→1→2→3→4);
from tier 4 there is no RBF step. The minimum extra fee for a tier jump is
the gap between the two thresholds (for example 0.01 KST for 0→1, 0.03 KST
for 1→2, 0.05 KST for 2→3 and 0.90 KST for 3→4). A mempool observer learns
that a replacement occurred and a lower bound on the fee increase from the
tier change, but not the exact fee. RBF is a node-local relay policy, not
consensus: a miner can include either the original or the replacement, and
nodes that do not implement RBF ignore the rule. The replacement must be
signed by the same spend authority because it needs the same key images;
without the spend key an attacker cannot replace someone else's transaction.
The persisted replaced-by map has no pruning in v0.6; it grows by one entry
per accepted replacement and is included in every snapshot.

**Residual risks.** Fee tiers are coarse; a top-tier spammer can crowd out
others. There is no package relay or fee estimation. TTL is wall-clock/lazy;
a conflicting transaction held outside the mempool can still be mined later
if it wins through a peer. A node-local RBF policy gives no guarantee that a
replacement propagates or is mined. RBF does not allow replacing a transaction
that changes the input set (no CPFP/package). A crash between the in-memory
RBF replacement and the snapshot commit can restore the old transaction
(which is still valid against the chain) and lose the replacement; the
replaced-by history is then inconsistent with what was relayed. The
replaced-by map's unbounded growth is a small memory/disk concern under
sustained replacements. Mempool persistence is best-effort and logs on
failure; the node does not fail closed if the snapshot cannot be written.
Dandelion privacy depends on peers not being spies/eclipsed (§4.4).

### 4.16 Version downgrade, mixed-engine, and migration attacks

**Attack.** Replay v0.2.0 blocks/txs/proofs, connect a v0.2 peer, use a v0.2
wallet/DB, mix PoW/PoUW nodes to bypass validation, downgrade RPC clients, or
exploit different interpretations of `/v2` crypto domains.

**Mitigation.**

* Block/tx version 3 checks reject old versions with explicit errors; `/v3`
  domains for block hash/txid/sighash; new genesis; P2P protocol 3 rejects v2
  handshakes; RPC API 4 accepts only API 4 and 3 (v2 rejected); storage v2
  requires explicit migration; v1 rejected; schema 3 requires explicit
  v3→v4 migration; wallet v1 rejected, v2 envelopes decrypted and upgraded.
  Header `pouw_root` and engine-specific predicates prevent PoW/PoUW mixing.
* v0.6 keeps transaction/block format 3 and P2P wire version 3. The
  human-readable protocol version is 0.7.0. RPC API 4 adds watch-only and peer
  management methods; clients that send API 3 remain accepted. Storage schema
  4 is not readable by v0.5 binaries; a backup must be kept before migration.
* The different domain versions are documented (§3) so reviewers do not
  assume all primitives were re-domained.

**Residual risks.** A user can deliberately restore a v0.2 mnemonic on v0.3+
(addresses unchanged) and expect old coins; the chain is a new genesis, so old
coins are not migrated. Operators must follow `docs/MIGRATION.md`.
Compatibility of tools that hard-code `/v2` proof tags is by design, not a
downgrade of chain versioning. No replay protection across independently
deployed chains with the same genesis and transaction format (one-network
assumption); cross-chain replay would need a chain-id commitment in the
sighash (not present). A v0.5 node that opens a schema-4 database should fail
rather than reinterpret it; operators must use a copy/backup and the v0.6
migration path. RPC API 3 clients cannot call the new v0.6 methods, which is a
compatibility limitation, not a security boundary.

## 5. Residual-risk register (release summary)

| Risk | Why it remains | Mainnet relevance |
|---|---|---|
| No independent external audit | No review has been completed | Critical |
| Decoy calibration target is output-age supply, not observed spend ages | Tests validate the estimator against synthetic supply; no real spend-age data | High |
| Temporal cap exposes real inputs older than the cap | Cap excludes old decoys by construction; wallet input order can select old outputs | High |
| Small-chain fallback removes the cap | Needed for liveness when the window has too few decoys; not separately tested | Medium |
| Ring size is only 8..=32, default 16 | Anonymity set is small; bigger rings do not fix distribution mismatch | High |
| Subaddress privacy is computational, not information-theoretic | Independent keys avoid shared tags, but a view-key holder links all watched outputs | Medium/High |
| Watch-only cannot determine spent status | No key images without spend key; gross balances can overstate | Medium |
| RBF is node-local and tier-only | No consensus enforcement; no within-tier bump; at most four tier jumps | Medium |
| Mempool persistence is best-effort | Separate transaction from chain; crash can lose recent pending txs/reputation | Medium |
| Peer scores/bans are address-keyed | Source-port/IP rotation evades; NAT collateral; sticky bans | High for DoS resistance |
| No per-IP inbound limit; rate limit counts messages | 64 slots can be filled from one host; 64 MiB frames | High |
| Partition deeper than 12 blocks halts instead of healing | Finality-depth design; requires operator | High |
| SPV does not validate CLSAG/ring existence/cross-tx key images | Header-only trust model; one peer and no fork following | High |
| SPV pipelining edge cases lack dedicated tests | Normal validation tests only | Medium |
| Schema v3→v4 has no commit-boundary fault injection | SQLite transaction argument; migration test covers happy path/refusals | Medium |
| Storage/mempool/peer data unencrypted | Datadir trust; SQLite WAL/SHM may retain deleted data | Medium |
| Cover traffic is periodic and fixed-amount | Real self-transfers; timing/amount/fee pattern; wallet-specific observation | Medium |
| Tor/network-level anonymity | Global passive correlation, local proxy trust | Medium/High |
| No machine-checked proofs | Kani unavailable/not run; manual proofs + property/differential/statistical tests | High for assurance |
| No hardware wallet implementation | Plan/interface-level only; watch-only is not a hardware signer | Medium |
| PoUW parameters and economic security | Testnet 32×32 only; no ASIC/GPU/production analysis | High (if PoUW is deployed) |

## 6. Side channels and implementation notes

* Secret-dependent scalar multiplication uses `curve25519-dalek`, which aims
  at constant-time group operations; hash-to-scalar uses wide reduction.
  Application-level timing (Argon2id, decoy scanning, DB I/O, RPC responses,
  batch worker scheduling) is not audited for constant time.
* Randomness comes from `OsRng` for keys, blinds, nonces, salts, wallet
  encryption and (in production) decoy selection; Dandelion fluff decisions
  use `thread_rng` (process RNG). The decoy selector takes a caller-supplied
  RNG; tests use deterministic PRNGs. The wallet's scan cache derives keys
  once per scan and never writes them to disk.
* RPC bearer-token comparison is constant-time; wallet password confirmation
  is constant-time byte comparison. Passwords and seeds are not logged by the
  node; wallet warnings mention the path only. Some logs include truncated
  txids, heights, peer addresses/agents, RPC-wallet addresses from
  `getnewaddress`, aggregate counters and cover-traffic counts; protect
  stderr/operator logs.
* The SQLite datadir, mempool snapshot, peer-score table and WAL/SHM files are
  unencrypted and contain pending transactions, public addresses and peer
  metadata. Protect the datadir.
* No zeroization guarantee for in-memory secrets; Rust may copy them.
* No `unsafe` code in workspace crates; dependencies are not audited here.
* Timing/volume metadata (block arrival, RPC calls, Tor circuit traffic) is
  outside the cryptographic privacy claims. Batch verification changes
  parallel scheduling, not the wire format; timing differences are not a
  claimed defense.

## 7. Explicitly out of scope / deferred

* Independent external audit or certification of any kind.
* ZK-SNARK/STARK or other new transparent/setup-based privacy systems; no
  post-quantum security.
* New assets, tokens, smart contracts, a VM, or application-layer economics.
* **Hardware wallets:** no implementation is present. The design-only plan
  and proposed interface are in `docs/HARDWARE_WALLET.md`; there is no device
  transport, firmware, signing app, implemented signing flow or audit. The
  watch-only wallet is a view-key scanner, not a hardware wallet.
* Mobile clients; the v0.5 wallet-core/CLI/TUI/GUI frontends and devnet tooling
  are outside this protocol threat model.
* Embedded Tor/arti or I2P transport; no mixnet/network-level anonymity for
  clearnet.
* Full Monero wire/wallet compatibility; Base58 address format; Bulletproofs+
  aggregation or algebraic batch verification; proof aggregation across
  outputs or transactions; ring sizes above 32.
* Mainnet-grade Sybil resistance, checkpoints, signed finality, an
  authenticated Dandelion++ stem graph, or a production fee market.
* Per-IP inbound admission control, authenticated peer identities, or
  cryptographically enforced ban lists.
* SPV multi-peer header selection, compact filters/PIR, persistent light
  client storage, fork following, or trust-minimized SPV.
* Full formal verification with Kani/Prusti/Creusot/etc.; only manual proofs
  and property/differential/statistical tests are included. Kani was not run
  in this environment (tool unavailable); no bounded model-checking claim is
  made.
* Production-scale performance/soak, multi-host network, GPU/ASIC/PoUW
  parameter validation, Argon2id constrained-device benchmarks.

## 8. Mainnet-readiness caveats

Before any real-value use, at minimum: an independent audit of crypto
(CLSAG, Bulletproofs, Pedersen, stealth, coinbase), consensus/PoUW, wallet
KDF/AEAD, watch-only handling and all networking/parsing code; resolve all
critical/high audit findings; a mainnet genesis ceremony and trusted
distribution of the genesis hash; an empirically calibrated decoy law based
on observed spend ages, a temporal-window design that does not expose
long-held inputs, and a larger-ring anonymity analysis; a decision on whether
cover traffic is acceptable in a real fee market; an inbound Sybil/DoS policy
and authenticated peer identities (or mandatory Tor) for anonymity claims;
a mature fee market and block-weight policy; a checkpoint/finality design
that survives an operator restart but resists forgery; atomic wallet saves;
per-method authorization and secret isolation for RPC; secure key storage;
memory-hard KDF benchmarking; coverage-guided fuzzing in CI; multi-host
load/soak testing; well-defined hardware-signer and watch-only interfaces;
and a complete external audit of the audit package and implementation. None
of these is claimed complete in v0.7.0.

## 9. v0.7 mitigation-to-test map

Test names are Rust function names (`cargo test -- --list`); feature-gated
tests require the named feature. This table records intended evidence from
the checked-in tests, not a claim that every suite was executed for this
documentation update. The v0.7.0 internal findings and regressions are in
§9.1; the v0.6.0 measures carried forward are in §9.2; retained v0.4–v0.5
evidence is in §9.3.

### 9.1 v0.7 measures (audit/stabilization and testnet services)

| Threat area | Measure | Positive test(s) | Negative / abuse test(s) |
|---|---|---|---|
| §4.15/§4.13 AUD-001 RBF atomicity | Plan capacity evictions before mutation; commit replacement atomically; keep original and mapping on failure | `rbf_byte_capacity_eviction_failure_keeps_original_and_mapping`; `rbf_replaces_identical_inputs_only_with_strictly_higher_fee_tier` | Capacity-failure, equal/lower-tier and conflicting-input assertions in those tests |
| §4.15/§4.13 AUD-002 bounded RBF history | `MAX_RBF_HISTORY = 1024` deterministic lexicographic pruning on insertion/snapshot/restore/SQLite/file load | `rbf_history_is_bounded_on_snapshot_restore_and_load`; `mempool_snapshot_load_rejects_wrong_version_and_bounds_rbf_history` | Over-cap history is trimmed to 1024 on every path; snapshot/load tests assert exact bound |
| §4.15/§4.13 AUD-003 snapshot version | Unknown snapshot versions rejected without mutating live state; explicit loader errors | `snapshot_version_is_enforced_on_load_restore_and_from_snapshot`; `mempool_snapshot_load_rejects_wrong_version_and_bounds_rbf_history` | Wrong/unknown version in-memory, file and SQLite paths; live state unchanged |
| §4.15/§4.13 AUD-004 JSON RBF map | Hex-string serde adapter for `replaced_by` keys/values on JSON snapshot/SQLite meta paths; in-memory type and schema v4 unchanged | `rbf_history_is_bounded_on_snapshot_restore_and_load`; `snapshot_version_is_enforced_on_load_restore_and_from_snapshot`; `mempool_snapshot_load_rejects_wrong_version_and_bounds_rbf_history` | Non-empty replacement maps round-trip; corrupt/truncated JSON rejected without panic |
| §4.10 AUD-005 RPC bounds/admin gating | `MAX_BATCH_ITEMS = 64` with per-item rate-limit charging; `MAX_CONCURRENT_CONNECTIONS = 64`; absolute request/TLS deadlines (HTTP 408); wallet-read/chain-info methods in `ADMIN_METHODS` | `batch_items_are_capped_and_charged_against_the_rate_limit`; `mtls_is_required_for_admin_methods_only`; `jsonrpc_single_batch_and_errors`; `rate_limit_returns_429_with_retry_after_and_health_bypasses_it` | 65-item batch rejected; batch over-limit charged per item; 65th concurrent connection refused; stalled request/TLS handshake timed out; admin method without mTLS refused |
| §4.14/§4.12 AUD-006/AUD-007 P2P framing/gossip | Reserve only received bytes; release large buffers on decode; `listen_addr` ≤128 bytes with syntax-only validation; gossip accepts only IP literals and valid v3 `.onion` addresses (no DNS resolution) | `frame_reader_never_preallocates_from_an_untrusted_length`; `frame_reader_releases_a_large_buffer_after_decoding`; `version_listen_addr_length_and_format_are_enforced`; `host_port_and_onion_validation`; `prop_valid_listen_addr_version_roundtrips`; `prop_gossip_accepts_ipv4_literals`; `prop_gossip_accepts_ipv6_literals`; `prop_gossip_onion_requires_allow_flag` | `prop_version_listen_addr_over_limit_is_rejected`; `prop_gossip_rejects_hostnames_without_resolution`; `prop_gossip_rejects_malformed_onion_even_when_allowed`; `prop_frame_reader_rejects_invalid_length_prefixes_without_growing_buffer`; `worst_case_block_fits_in_frame_limit` |
| §4.12 AUD-008 SPV cache/validation | Cache consulted only after txid binding, header lookup and full Merkle verification; future timestamp bound; duplicate ring member rejection | `spv_syncs_headers_fetches_proof_and_recognizes_confidential_output`; `spv_header_rejects_timestamp_beyond_future_drift_bound`; `spv_validation_rejects_duplicate_ring_outpoints_without_a_utxo_set` | Tampered txid/root/branch/index/count, future timestamp, duplicate ring members and foreign-wallet assertions in those tests; SPV still does not verify CLSAG/rings/forks |
| §4.17 Testnet operator services | Faucet validates address, persists per-address cooldown + hourly cap, reserves before send with rollback, fails closed on corrupt state, holds no keys, private node RPC; explorer is read-only with public RPC allowlist and no wallet/balance RPCs; health checks `/health`, height, peers, protocol and halt | `kostacon-testnet` suite: `kostacon_testnet::config::tests`, `faucet::tests`, `explorer::tests`, `health::tests`; Docker rehearsal in [TESTNET.md](TESTNET.md) | Invalid address, rate-limit/cooldown, corrupt state fail-closed, send-failure rollback, explorer selector/txid validation and forbidden wallet RPC assertions; compiled-in public hostnames are reserved and not verified live |
| Audit/freeze honesty gate | `AuditStatus::NotCommissioned`, posture `UnauditedTestnet`, 0 proven, 4 Kani `NotRun`; frozen protocol/schema/RPC versions pinned | `kostacon-audit` tests (`audit_report_*`, `formal_harness_*`, `scope_*`); `kostacon-node` version/preset tests | Audited claim fails closed; open/deferred serious finding or missing regression test blocks; `PROTOCOL_FREEZE.md` change process |

### 9.2 v0.6 measures (carried forward unchanged)

| Threat area | Measure | Positive test(s) | Negative / abuse test(s) |
|---|---|---|---|
| §4.3 Decoy calibration/window | Calibrated gamma, temporal cap, age-bucket uniform, exclusions | `wallet_driven_calibrated_decoy_chi_square_100k_samples`; `calibrated_decoy_ages_match_actual_gamma_output_distribution_100k`; `calibrated_policy_respects_temporal_window_and_jitter`; `wallet_decoys_respect_age_exclusion_and_exist_in_chain_state` | `prop_immature_and_future_outputs_have_zero_weight`; `prop_selection_never_returns_real_inputs`; `prop_selection_fails_when_pool_is_too_small` |
| §4.3/§4.2 Ring policy | Rings 8..=32, default 16, degradation never below 8, no duplicate members | `ring_size_constants_cover_default_min_max_and_offered_sizes`; `wallet_builds_valid_transactions_for_ring_sizes_8_16_and_32`; `wallet_degrades_ring_on_a_small_chain_but_never_below_eight` | `fixture_transaction_is_valid_and_ring_policy_edges_are_rejected`; `oversized_ring_is_rejected_by_single_and_batch_verifiers` |
| §4.2 Batch verification | Parallel fan-out, batch equals conjunction of singles, lowest failure index, fail closed on worker panic | `clsag_batch_matches_single_verification_for_rings_8_16_and_32`; `range_batch_matches_single_verification_for_valid_and_tampered_proofs`; `prop_batch_equals_all_singles_for_clsag`; `prop_batch_equals_all_singles_for_range_proofs` | Tampered signature/key-image/commitment/proof assertions in the same tests; `clsag_batch_accepts_mixed_ring_sizes_and_reports_lowest_failure`; `oversized_ring_is_rejected_by_single_and_batch_verifiers` |
| §4.3/§4.9 One-time subaddresses | Independent per-index keys, no shared public tag, fresh allocation per invoice | `one_time_subaddresses_are_distinct_and_reject_reuse`; `one_time_subaddresses_have_no_shared_linkability_tag`; `one_time_subaddress_public_keys_pass_uniformity_chi_square` | Reuse/allocated-index and main-address assertions in `one_time_subaddresses_are_distinct_and_reject_reuse`; main-only watch does not recognize subaddress payments in `watch_only_wallet_scans_subaddresses_and_cannot_spend` |
| §4.9 Watch-only | View-only scanning, hard refusal to spend, unknown spent status, per-index view keys, no persistence | `watch_only_wallet_scans_subaddresses_and_cannot_spend`; `watch_only_rpc_scans_balances_multi_address_and_refuses_spend` | Wrong/foreign view keys, tampered range proof, `watchonlysend` refusal, missing-wallet errors and after-restart absence in those tests |
| §4.13/§4.15 Persistent mempool | Snapshot round-trip, tags/counters, revalidation, TTL from original receipt, corrupt-blob fallback | `mempool_snapshot_roundtrip_preserves_order_counters_and_file_format`; `mempool_restore_drops_expired_and_now_conflicting_transactions`; `mempool_snapshot_restore_drops_invalid_entries_and_keeps_counters`; `mempool_survives_restart_and_recovers_from_expired_or_corrupt_snapshot` | Corrupt file, wrong version, expired entry, now-mined entry, tampered transaction and corrupt SQLite blob assertions in those tests |
| §4.15 RBF | Identical key-image set, strictly higher tier, validate-before-replace | `rbf_replaces_identical_inputs_only_with_strictly_higher_fee_tier` | Equal/lower tiers, conflicting input sets and failed replacement leaving the original in that test and in `rbf_rejects_conflicting_input_sets`, `rbf_replacement_failure_leaves_original_intact` |
| §4.14 Scoring/rate limit/ban | Token bucket, penalties, ban enforcement, persistence, expiry | `rate_limit_drops_connection_penalizes_score_and_eventually_bans`; `disabled_rate_limit_allows_bursts`; `operator_ban_is_enforced_and_scores_can_be_persisted_and_reloaded`; `peer_bans_and_scores_persist_across_restart` | Banned inbound refusal, score at or below 0, bounded events and expiry assertions in those tests and in `scoring_events_are_bounded_and_expire_after_ban_window` |
| §4.7 Partition healing | Reconnect, headers-first fork discovery, heaviest-chain reorg within depth, mempool/sync resume | `partitioned_nodes_heal_to_the_heaviest_chain_and_resume_sync`; `headers_first_validates_before_requesting_bodies` | Deep-reorg refusal in `deep_reorg_halts_and_shallow_reorg_succeeds`; no dedicated test for a 13+-block losing branch |
| §4.5 Cover traffic | Opt-in self-transfer, reserve, aggregate stats, shape indistinguishable from a wallet self-transfer | `cover_traffic_emits_a_consensus_valid_self_transfer_without_autostart` (feature); `cover_traffic_is_indistinguishable_from_wallet_self_transfer` (feature) | `cover_traffic_is_unavailable_without_the_feature`; reserve/finality-halt/skip assertions in the feature tests |
| §4.12 SPV | Range proof and commitment/balance checks, range batch, proof cache, pipelined headers | `spv_syncs_headers_fetches_proof_and_recognizes_confidential_output` | Tampered txid/root/range proof and foreign-wallet assertions in that test; `rejects_tampered_branch_index_or_count`; no dedicated pipelining edge-case test |
| §4.13 Schema v4 migration | Additive in-place v3→v4, preserve chain/halt/meta, refuse direct open and rerun | `schema_v3_to_v4_migration_is_in_place_and_preserves_chain_data` | Direct-open refusal, second-migration refusal and v1 rejection in that test and `schema_v1_database_is_rejected_with_explicit_migration_error`; v2 archive path in `schema_v2_database_requires_explicit_migration_which_archives_and_resets_chain` |
| §4.11 PoUW kernel | Optimized matmul bit-identical to schoolbook; range checks | `matmul_optimized_matches_schoolbook_for_small_and_edge_sizes`; `matmul_optimized_handles_boundary_and_extreme_field_values`; `matmul_consensus_dimension_is_bit_identical_and_in_range` | `matmul_rejects_wrong_dimensions`; retained `pouw_verify_detects_tampering_of_every_bound_field` |

### 9.3 Retained v0.4–v0.5 evidence (selected)

| Threat area | Positive test(s) | Negative / abuse test(s) |
|---|---|---|
| §4.1 Double spend | `key_image_is_deterministic_and_rerandomized_input_does_not_change_it`; `prop_key_image_deterministic_linkable_and_key_bound` | `second_transaction_spending_the_same_output_is_rejected_by_mempool`; `double_spend_in_mempool_and_tampered_amount_are_rejected` |
| §4.2 Range/fee/coinbase | `logarithmic_range_proof_accepts_boundaries_and_is_compact`; `prop_bulletproof_accepts_boundaries_and_rejects_shifted_value` | `forged_range_proof_fee_tier_and_balance_are_rejected`; `prop_bulletproof_rejects_every_component_tamper` |
| §4.4 Dandelion++ | `dandelion_stem_chain_then_fluff_hides_origin`; `dandelion_epochs_rotate_by_blocks_and_use_epoch_stem_peers` | `per_hop_fluff_probability_one_hundred_always_fluffs_and_zero_never_does`; observer assertions in the 5-node test |
| §4.6 Finality halt | `deep_reorg_halts_and_shallow_reorg_succeeds`; `finality_halt_survives_restart_and_needs_confirmed_reset` | Wrong reset phrase/refused import/mining assertions in those tests; `finality_halt_is_persisted_in_its_table_and_survives_reopen` |
| §4.7 Eclipse/Tor | `max_outbound_and_max_inbound_caps_are_enforced`; `discovered_peer_pool_is_bounded_and_deduplicated`; `tor_transport_bootstraps_and_connects_to_onion_seed_through_mock_socks5` (`tor`) | `per_ip_outbound_limit_blocks_single_host_eclipse`; `handshake_rejects_wrong_chain_id_and_protocol_version`; `tcp_transport_refuses_onion_addresses_with_explicit_error`; `prop_invalid_onion_labels_are_rejected` |
| §4.9 Wallet encryption | `mnemonic_restore_and_argon2id_encrypted_wallet`; `subaddress_payment_seed_restore_and_encrypted_wallet_restart` | `default_argon2id_parameters_are_strong_and_enforced`; `legacy_v2_pbkdf2_wallet_is_readable_and_upgrades`; `assert_no_private_keys` |
| §4.10 RPC | `tls_listener_serves_https_and_refuses_plaintext`; `node_rpc_over_tls_with_admin_mtls_end_to_end` | `mtls_is_required_for_admin_methods_only`; `bearer_auth_protects_rpc_metrics_and_ready_but_not_health`; `rate_limit_returns_429_with_retry_after_and_health_bypasses_it`; `every_registered_rpc_method_handles_empty_and_malformed_params` |
| §4.11 PoUW | `prop_pouw_matmul_matches_independent_wide_reference`; `pouw_matmul_is_a_valid_ring_product`; `shared_engine_contract_pow_and_pouw` | `pouw_verify_detects_tampering_of_every_bound_field`; `prop_pouw_verify_binds_every_static_header_field`; `pouw_engine_mines_verifies_and_rejects_tampered_headers` |
| §4.14 Parser DoS | `prop_message_frame_roundtrip`; `prop_frame_reader_handles_arbitrary_chunking` | `prop_frame_reader_rejects_oversized_and_zero_length`; `prop_invalid_json_is_rejected_but_never_panics`; `rejects_zero_and_oversized_lengths_and_unknown_messages` |
| §4.13 Storage integrity | `persists_blocks_canonical_outputs_key_images_and_pouw_root_across_reopen`; `reorg_rebuilds_canonical_state_and_rolls_back_invalid_chain` | `extended_integrity_detects_corrupted_commitment_range_proof_and_key_image`; `storage_v3_mutated_block_rows_are_rejected_without_panicking` |
| §4.16 Versions | `embedded_genesis_is_valid_and_stable` | `handshake_rejects_wrong_chain_id_and_protocol_version`; `reject_old_tx_version`; `reject_old_block_version`; `rpc_v2_auth_versioning_diagnostics_metrics_and_ring_size` |

The full invariant-level matrix, including the v0.6 IDs INV-17 through
INV-28 and the v0.7 IDs INV-29 through INV-36, is in `docs/TRACEABILITY.md`.
The coverage/mutation/fuzz gates and the v0.7 thresholds (line 92%, branch 88%,
function 96%, crypto line 96%/branch 92%, mutation 85%, four-hour fuzz with
≥1,000 inputs) remain CI-defined as described in `docs/TEST_PLAN.md` and
`docs/AUDIT_PACKAGE.md`; this document does not fabricate results for those
jobs.

