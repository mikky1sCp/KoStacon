# KoStacon v0.4.0 — Threat Model

> **v0.4.0 scope.** No protocol or API mitigation changed in v0.4.0. This
> release adds tests, fuzzing, coverage/mutation gates and fixes three
> non-protocol defects (yanked dependency/lockfile; gamma weight underflow;
> malformed `.onion` names falling through to DNS).
> The attack catalogue below remains the v0.3.0 model. Section 8 maps each
> mitigation area to the tests that exercise it; operational mitigations are
> marked manual.

## 0. Status and scope

This threat model covers KoStacon v0.3.0, an **audit-ready release candidate
for a test network**. KoStacon's cryptography, consensus, wallet, P2P, storage
and RPC have not been independently audited; do not use this release with real
value. "Audit-ready" means the implementation, specifications, invariants and
tests are assembled for review, not that a review has been completed.

The model covers a full node and its embedded wallet, optional Tor SOCKS5
transport, optional TLS RPC, optional cover traffic, PoW and matmul PoUW
engines, and the SPV client. ZK-SNARK/STARKs, hardware wallets, GUI/mobile
clients and an SPV wallet that follows forks are out of scope (see §7).

## 1. Assets

| Asset | Description |
|-------|-------------|
| Funds | Authority over owned outputs; integrity of one-time keys and key images |
| Supply integrity | No inflation; outputs plus fees are funded by inputs; coinbase equals the subsidy |
| Sender privacy | Which output in a ring is the real spend; which node originated a transaction |
| Recipient privacy | Which output belongs to which address; linkage between a main address and its subaddresses |
| Amount privacy | Output values and fee amounts (the fee tier is public) |
| Origin privacy | Which node/peer first broadcast a transaction; network metadata of peers |
| Chain integrity and liveness | Active chain continuity, finality behaviour, resistance to partitioning/DoS |
| Wallet secrets | BIP39 phrase, seed, view/spend keys, wallet password, exported backups |
| Node/RPC surface | RPC listener, bearer token, TLS/mTLS keys, metrics, P2P listener, datadir |
| Availability | Mempool, peer slots, CPU used by proof verification/mining/PoUW, disk space |

## 2. Adversaries and trust boundaries

| Adversary | Capability |
|-----------|------------|
| Passive network observer | Sees TCP metadata and P2P frames on a clearnet link |
| Active network attacker / MITM | Drops, delays, reorders, injects or modifies clearnet P2P frames; runs many IPs |
| Malicious peer | Sends arbitrary/malformed frames, bogus headers/blocks/transactions/SPV proofs, fake peer lists |
| Malicious miner / pool | Crafts blocks/transactions/commitments; attacks fork choice, PoUW grinding, double spends, censorship |
| Chain analyst | Reads the full chain, mempool, RPC chain data and metrics |
| Wallet-file thief | Obtains `wallet.json` (encrypted or plaintext), an exported backup, or a datadir copy |
| Hostile local RPC client | Reaches the RPC port (loopback or a misconfigured/exposed listener) |
| Spammer / DoS attacker | Floods RPC/mempool, opens many connections, sends large frames, triggers expensive verification |
| Tor-level adversary | Runs relays/guards, observes traffic volumes/timing, attempts end-to-end correlation; can run an onion-service peer |
| SPV peer adversary | Serves a malicious header chain/proof, withholds or correlates requested txids |
| Buggy/malicious wallet or SPV implementation | Submits malformed/legacy artifacts or trusts unvalidated proofs |

Trust boundaries:

* **Trusted:** local process, datadir, environment-supplied wallet password,
  operator-supplied TLS/PKI material, embedded genesis, local Tor SOCKS5 proxy.
* **Untrusted:** all P2P input, RPC requests, peer addresses, SQLite rows
  re-read after a crash, imported wallet backups until authenticated, SPV
  proofs. The public chain is adversarial input.
* RPC loopback is a local trust boundary only when bound to loopback and
  protected by the OS. Exposing RPC beyond loopback requires TLS, a bearer
  token and, for admin methods, mTLS.

## 3. Cryptographic foundations

* Ristretto255 (`curve25519-dalek 4.1.3`), prime-order group of order `l`.
* Pedersen commitments `C = vH + yG`; `H` is hash-to-point under
  `KoStacon/generator/H/v1`. Pedersen binding assumes `log_G(H)` is unknown.
* CLSAG ring signatures with ring size 8..=16, key image `I = x Hp(P)` and a
  re-randomized input commitment difference on `G`.
* Single-value Bulletproofs (64-bit IPA), not Bulletproofs+ and not
  aggregated across outputs. Domain-separated hash-to-point generators.
* Stealth addresses and Monero-style subaddresses over Ristretto255, with the
  master view key `A` carried by subaddresses for ECDH.
* SHA-256 for chain hashing, identity/id domains `/v3`; SHA-512 hash-to-scalar
  in proofs; Blake3 for PoUW derivation/root/target; BLAKE2b/HMAC-SHA512 for
  BIP39 seed derivation; Argon2id for wallet KDF; AES-256-GCM for wallet
  encryption.
* Security assumptions: discrete-log hardness, random-oracle/Fiat-Shamir
  heuristics, Bulletproof/CLSAG soundness, collision resistance of SHA-256 and
  Blake3, authenticated encryption security, Argon2id as a memory-hard KDF.
  These are standard assumptions but the custom implementations have not been
  externally audited.

Protocol domains are split deliberately: chain artifacts use `/v3`, while
CLSAG/Bulletproofs/stealth/coinbase/subaddress/wallet domains remain `/v2`;
merkle and `H` domains remain `/v1`. This preserves v0.2.0 BIP39 address
derivation without allowing old chain artifacts into a v0.3.0 chain. See
`docs/SPEC.md` §4.8.

## 4. Attack catalogue and mitigations

### 4.1 Double spend and key-image reuse

**Attack.** Spend the same output twice in one transaction, in the mempool, or
in competing blocks.

**Mitigation.**

* Key image `I = x Hp(P)`, domain `KoStacon/key-image/v2`, is deterministic in
  the one-time secret and key and independent of ring/ring index / commitment
  re-randomization.
* `validate_regular_transaction` rejects invalid/identity key images,
  duplicates within the transaction, key images already in chain state, and
  key images in the mempool or earlier in the block.
* `Mempool::add` runs the same validation before relay; blocks repeat it, so a
  miner cannot include a conflicting spend.
* SQLite stores key images atomically with canonical chain updates; a restart
  must reload them. Reorg rebuilds state from the new chain and revalidates
  mempool candidates.
* CLSAG property tests and node integration tests exercise deterministic
  images, tampering, mempool conflicts and block-level reuse.

**Residual risk.** A reorg can make a previously spent output unspent again if
the spend disappears from the new chain; this is inherent to probabilistic
finality. Reorgs deeper than 12 are refused and halt the node (§4.6). Cross-chain
replay is out of scope because only one active genesis/network exists per
deployment, and protocol/chain ids are checked at handshake.

### 4.2 Inflation, range proofs, fee forgery and coinbase

**Attack.** Commit to a value outside 64 bits so sums wrap; forge a range proof;
claim a fee below the tier threshold; mint an arbitrary coinbase; exploit
`u64` overflow in arithmetic.

**Mitigation.**

* Every output and the fee offset carries a canonical 672-byte, 64-bit
  single-value Bulletproofs proof. Non-canonical points/scalars, malformed L/R
  lengths, identity points and transcript tampering are rejected.
* Validation checks `sum(C_in) = sum(C_out) + C_fee` in the group after the
  range checks. Since the group order exceeds the sum of two 64-bit ranges,
  honest openings imply integer conservation (see `docs/INVARIANTS.md` §2.1).
* Fee tiers 0..=4 are public; the proof is over `C_fee - threshold(t)*H`,
  showing `fee >= threshold(t)`.
* Coinbase validation requires exactly one output, no inputs/fee fields, the
  height-bound Schnorr subsidy-equality proof, and a range proof. No second
  coinbase is allowed; the subsidy is deterministic by height.
* Public amounts do not exist in the transaction format, so no new transparent
  path can bypass these checks.

**Residual risk.** Standard proof-system assumptions; no external audit or
machine-checked proof of the CLSAG/Bulletproofs code. A soundness failure in a
primitive or a bug in validation would be critical. The fee tier leaks a
coarse bracket; unusual amounts may be guessable if the analyst knows the
recipient/amount. The proof systems have no trusted setup but depend on
correct generator derivation. Batch verification is not implemented.

### 4.3 Chain analysis: sender, recipient, amount and decoys

**Attack.** Link an output to an address or a spend to its real input using
ring/decoy heuristics (chain reactions, temporal/spent-output age, most-recent
output selection), link subaddresses with the main address, or guess amounts.

**Mitigation.**

* Stealth addresses: one-time key `P_i = s_i G + B` or `+ D`; the shared secret
  is `rA`, and the view key is required to recognize outputs. No recipient
  address appears in a transaction.
* Subaddresses: `ksub1` encodes `(C,D,A)`; the spend key is `b+m`; without the
  view key, outputs to different subaddresses provide no public link to the
  main address or to each other beyond their own spending behavior.
* Decoys: weighted selection from mature outputs (age >= 10), without
  replacement, excluding every real input; weights follow Gamma(19.28, 1.0)
  over ages. This replaces the v0.2.0 "most recent outputs" policy and reduces
  temporal/chain-reaction heuristics.
* Output ordering is randomized; change goes to address index 0 and is not
  labeled on chain. Amounts are Pedersen commitments and encrypted amounts;
  fees are hidden except for the coarse public tier.
* Chain RPCs and metrics never return plaintext amounts, addresses or keys
  (`assert_no_private_keys` integration checks); view-key scanning is explicit.
* Property tests verify ownership recognition, wrong index/key rejection, and
  decoy maturity/exclusion/distribution (`docs/INVARIANTS.md` INV-6).

**Residual risks.**

* Gamma decoy selection is a statistical heuristic, not an anonymity proof.
  An analyst with global chain data, spending-time observations or a
  non-uniform real-spend age distribution can still apply likelihood/temporal
  attacks. The Monero-style gamma parameters may not match KoStacon's actual
  output/spend distribution; calibration is future work.
* Small rings (8) provide limited anonymity; a ring of 8 leaks more than a
  larger ring. `setringsize` allows 8..=16, and 16 is recommended for
  testnet measurements.
* A 10-block minimum maturity delays decoys only modestly; young-chain and
  low-activity periods have small anonymity sets. Coinbase-only chains reveal
  that coinbase outputs are likely the spent inputs in early blocks.
* Subaddresses are linked if the view key or spending patterns leak; view-only
  disclosure reveals all incoming outputs for its addresses. There is no
  fixed-ring/post-quantum or ZK scheme.
* Fee tier leaks a coarse bracket; amount guessing remains possible when the
  analyst knows candidate values.
* The wallet file and RPC responses are only as protected as the endpoint;
  a compromised host sees keys/amounts in memory.

### 4.4 Dandelion++: origin hiding and deanonymization

**Attack.** Learn which node originated a transaction; exploit stem
propagation (black-hole/drop, timing, spy peers), correlate stem hops,
observe a node's only outbound peer, or use repeated epochs/traffic patterns.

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
  discovered pool) reduces the chance that the origin's only/first outbound
  peers are all attacker-controlled.
* Optional cover traffic (§4.5) masks traffic volume/timing.

**Residual risks.**

* Epoch graph rotation is a shuffled order of all outbound peers, not a
  disjoint subgraph with authenticated links; a spy controlling enough
  outbound peers sees stems directly. There is no anonymous routing for
  clearnet TCP; use the Tor transport (§4.5).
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
* Mempool contents are public via RPC to authorized callers; a global
  observer of mempool timing can correlate. Cover traffic is opt-in and
  timing/volume limited.

### 4.5 Cover traffic (new)

**Attack.** Distinguish cover self-transfers from real payments by amount,
timing, output pattern, frequency, or detect that they come from the node's own
wallet; correlate cover and real traffic; drain the wallet via fees.

**Mitigation.**

* Compile-time `cover_traffic` and explicit runtime opt-in; default off.
* Emits a normal, consensus-valid self-transfer (CLSAG ring 8/configured,
  Bulletproofs, stealth outputs, hidden fee tier, Dandelion++), of a fixed
  1 KST amount back to the wallet's latest address; it uses the same wallet
  builder and gamma decoys as a payment.
* Never runs while finality-halted; skips when the spendable balance cannot
  cover `COVER_TRAFFIC_RESERVE + fee + amount`, so it cannot drain the wallet.
  Stats are aggregate counters (`sent`, `skipped`); logs have no amounts,
  addresses or txids.
* Tests cover compile-time absence (no emission, skip counter), enabled
  emission, mempool admission, ring/output shape, mining and reserve.

**Residual risks.** A self-transfer is a real transaction, not a cryptographic
dummy; an analyst may identify its repeated amount/interval or link the
recipient output back to the sender's address via the wallet's address reuse,
fee/change heuristics or timing. The fixed 1 KST amount and 60 s default are
observable patterns, and there is no padding of real traffic to cover. A
compromised RPC caller can invoke or detect the emission counters. The
mechanism is camouflage, not a proven anonymity system; operators should
randomize intervals/turn it off if the pattern is worse than no cover.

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

### 4.7 Eclipse attacks, connectivity, and peer discovery

**Attack.** Fill a victim's outbound/inbound slots with attacker nodes to
isolate it, feed a false chain, or observe transactions that would otherwise
be stem-hidden.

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

**Residual risks.** No authenticated peer identities, prefix bucketing, proof-
of-work handshake, reputation or ban list; a Sybil attacker with many IPs can
still occupy slots. Clearnet P2P is plaintext and unauthenticated beyond
protocol/chain-id; a MITM can drop/delay/modify frames. A stalled peer
occupies a slot until timeout. Discovered-peer gossip is unauthenticated and
can be poisoned (bounded). If started with no seeds and isolated, only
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

### 4.9 Wallet file, keys, passwords, exports and seed disclosure

**Attack.** Steal `wallet.json` or a backup and spend funds; brute-force weak
passwords; downgrade to plaintext; extract secrets via an unauthenticated RPC;
recover old seed material from the file; tamper with the file.

**Mitigation.**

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
  `getseed`, `exportwallet`, `importwallet`, `encryptwallet`, `restorewallet`
  and `setringsize` are admin methods, optionally requiring mTLS.
* `exportwallet` encrypts the portable payload under a separate backup
  password; `importwallet` authenticates before replacing the embedded wallet.
  A wrong backup password does not overwrite the existing wallet.
* Wallet history/ownership RPCs are local-owner surfaces; chain RPCs and
  metrics expose no plaintext financial field.
* Tests cover Argon2id defaults/tamper/wrong password/legacy v2 upgrade,
  encrypted restart, default plaintext refusal, seed confirmation, export/
  import and history.

**Residual risks.** A weak user password is brute-forceable offline; Argon2id
raises cost but does not fix weak entropy. Seeds/keys/passwords exist in
process memory and swap; no secure element, zeroization, auto-lock or
memory-scrubbing guarantee. Wallet files are written directly rather than via
temp+fsync+rename, so a crash during save can corrupt the wallet; BIP39 phrase
backup is essential. Backups, old plaintext copies, filesystem snapshots and
crash dumps may retain secrets. `--no-encryption` and plaintext dev wallets are
unsafe by definition. Import/export backup strings and `getseed` responses are
bearer secrets; authorized RPC clients/operators can exfiltrate them. Argon2id
derivation is memory-expensive and not benchmarked for constrained devices.

### 4.10 RPC exposure: TLS, auth, mTLS, rate limiting, metrics

**Attack.** Expose the RPC listener; steal a bearer token in transit; call
admin methods from an unauthorized client; DoS via request floods or oversized
bodies; leak balances/addresses through health/metrics/diagnostics; reuse
stale API clients.

**Mitigation.**

* Default bind is loopback. `KOSTACOND_RPC_TOKEN` enables constant-time bearer
  auth for `POST /`, `/metrics` and `/ready`; missing/wrong returns HTTP 401 /
  JSON-RPC `-32001` with `WWW-Authenticate`. `/health` remains unauthenticated
  and exposes only liveness/status counters.
* TLS (feature `tls`, rustls/ring) uses PEM certificate/key and serves TLS
  1.2/1.3 only; plaintext on a TLS listener is refused. Without the feature,
  configuring TLS fails explicitly. Clients verify the CA via the HTTPS helper.
* Optional mTLS (`client_ca_path`) plus `require_mtls_for_admin` requires a
  verified client certificate for all `ADMIN_METHODS`, including in batch
  requests. Tested with rcgen PKI at the RPC and node layers.
* Per-IP token-bucket rate limiting (default 100 req/s, burst 200; configurable;
  0 disables) applies to JSON-RPC and metrics; health/ready bypass. 429 includes
  `Retry-After`; bucket map size is bounded/cleaned. Request bodies capped at
  32 MiB and headers at 64 KiB.
* API version 3 is required when a version is supplied; v2 is rejected with
  HTTP 400 / `-32600`. New `/ready` reports finality halt or storage-integrity
  not-ready; `/health` reports halted status. Prometheus metrics cover height,
  mempool, peers, block time, rejected transactions, stem/fluff, epochs,
  hop fluffs, finality halt, wallet encryption, storage schema and more.
* RPC formatting omits plaintext chain amounts/addresses/keys; metrics has no
  wallet balances/keys. Errors may reveal validation reasons but not secrets.

**Residual risks.** Without TLS, bearer tokens and admin responses travel in
clear text; use TLS whenever RPC is not strictly loopback/trusted. Even with
TLS, a valid token-holder controls the wallet; per-method permissions beyond
the admin set, CSRF/DNS-rebinding defenses, client-cert revocation and
multi-tenant isolation are not implemented. Rate limiting is per-IP and
in-memory (restarts reset it, distributed clients evade it); no global CPU/
admission control for expensive methods (`generateblocks`/PoUW mining,
Bulletproof scans). `/health`, `/ready` and CORS preflight bypass rate limits.
Loopback services can still be reached by local malware. Logs and errors may
contain truncated txids/addresses/peer addresses and timing; protect logs.
TLS key file permissions and test PKI are operator responsibilities; the
embedded TLS stack depends on rustls/ring.

### 4.11 PoUW attacks (feature `pouw`)

**Attack.** Mine invalid matmul results; grind headers/nonces to bias the
challenge or target; exploit verification cost asymmetry for DoS; outsource or
reuse work; centralize mining; manipulate difficulty across engines; or
overstate the "useful" nature of the computation.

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
  other. Engine selection is explicit at node startup; unavailable engines
  are startup errors; both share transaction/block validation and engine
  contract tests.
* Cost-aware LWMA uses `cost_unit = DIM^3` so changing dimension changes
  work accounting; min/max clamp prevents runaway bits. Target 10 s/finality
  depth 12 apply to the PoUW network.
* Matrix/product tests compare the kernel to an independent wide reference
  and verify tampering of each bound field. Two-node PoUW mining/sync test
  covers end-to-end P2P acceptance.

**Residual risks.**

* **Verification cost asymmetry:** verification is one matmul (~0.05 ms
  measured), mining averages `2^initial_bits` attempts; at testnet
  parameters this is modest, but block/header validation still costs a fixed
  matmul per header. An attacker can send many valid-difficulty headers/blocks
  or SPV requests to consume CPU; there is no separate PoUW admission fee,
  rate limit for P2P header batches, or parallel verification. ASICs/GPUs/
  BLAS could make matmul mining far faster than the portable Rust benchmark;
  that is expected for a PoW predicate and shifts security to difficulty
  retargeting.
* **Not Pearl and not ML-useful:** the product is not used for ML training or
  inference; Pearl compatibility, NTT-based constructions and production
  parameters are absent. Calling it "useful work" is only about deterministic
  arithmetic. The testnet 32×32 degree is far below any meaningful compute
  market; parameters may change in v0.4.0.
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
* **DoS through finality:** a PoUW header with valid root but insufficient
  target is cheaply rejected after one matmul; a flood still consumes CPU.

### 4.12 SPV client attacks and limitations

**Attack.** Serve a false header chain or malicious Merkle proof; hide/alter
transactions; correlate txid requests to the wallet; eclipse the client;
supply a well-formed transaction with nonexistent ring members/invalid CLSAG
or reused key images; exploit view-only scanning to misreport amounts.

**Mitigation.**

* The SPV client validates the supplied genesis under the configured engine,
  checks handshake protocol/chain id, and validates every header for version,
  sequential height, parent link, non-decreasing timestamp, expected
  difficulty from its accepted chain, engine PoW/PoUW predicate, and non-zero
  Merkle root before appending. It requests only headers first, then a
  `TxProof`.
* `verify_tx_proof` checks the requested txid matches the proof transaction,
  the referenced height is within the accepted chain, the block hash and
  Merkle root match the accepted header, the Merkle branch has the exact
  depth for `tx_count` and verifies, and then checks transaction
  validity without the UTXO set: coinbase subsidy proof for coinbases; for
  regular txs version/shape, stealth/commitment/key-image points, duplicate
  key images, all output Bulletproofs, fee commitment/tier proof, and
  confidential balance.
* View scanning uses the wallet's view secret to recognize the one-time key
  and accepts an output only when the decrypted `(amount, blinding)` opens the
  commitment and the output range proof verifies. Foreign keys/index tests
  reject false positives.
* The test against a real full node covers header sync, tx proof fetching,
  output recognition, tampered tx/root rejection and `None` for unknown txids.

**Residual risks.**

* Trust in the header chain and peer: header-only clients cannot verify full
  block validity; ring membership/existence/maturity and CLSAG signatures are
  not checked, and cross-transaction key-image reuse is invisible. A malicious
  peer could feed headers whose transactions reference nonexistent/non-mature
  inputs while individual proofs are well-formed. SPV is weaker than a full
  node.
* No fork following: the accepted header chain is append-only; a reorg or a
  peer serving a better fork requires reconnecting with another peer/state
  reset. A malicious peer can withhold or delay headers.
* Eclipse/Sybil on the single SPV peer is unmitigated; no multi-peer header
  comparison, checkpoints or authenticated peer identities. ZK proofs of
  header validity are out of scope.
* Privacy: each `GetTxProof` reveals which txid the client is interested in to
  the queried peer. No bloom filters/PIR; Tor/reverse proxy is an operational
  mitigation, not built into the SPV client (plain TCP only). `.onion` peers
  are not dialled by this client.
* View-only scanning reports no spent status/key images (without spend key)
  and may report outputs that are already spent by another path; wallet
  software must not treat it as a final balance. `tx_count` is informational;
  the Merkle root/branch binds inclusion, and duplicated-last-node trees do
  not cryptographically commit to a unique leaf count.
* The SPV client currently has a single peer connection, no persistent header
  store, no chainwork selection, and no rate limiting; production use would
  need these plus hardened peer diversity.

### 4.13 Storage corruption, migration and data loss

**Attack/accident.** Crash mid-write, truncated/corrupted DB, downgrade/upgrade
attempts, manual tampering, partially migrated schema v2 data, wrong
`pouw_root`/commitment rows.

**Mitigation.**

* `open` checks schema version before table use. v1 and unknown versions are
  rejected. v2 is rejected with instructions to run the explicit
  `migrate_v2_to_v3`; migration archives v2 chain tables, preserves operator
  meta, clears chain state for a fresh v3 sync, records migration metadata,
  and runs transactionally. v2 is never silently reinterpreted.
* WAL mode, one SQLite transaction per canonical-chain update, atomic
  blocks/outputs/key-images/canonical updates. `check_integrity` runs SQLite
  integrity check plus block hash/height/parent/`pouw_root`, canonical chain,
  commitment, range-proof and key-image checks; corruption is reported.
* Extended tests cover v2 archive migration counts/columns/metadata, v1
  rejection, reorg rebuild, persistence of `pouw_root`, decoy index semantics,
  finality-halt persistence and injected corrupt commitment/proof/key-image
  rows.

**Residual risks.** No backup/automation or automatic repair; local disk
compromise defeats integrity checks. SQLite WAL/SHM may retain deleted data.
Chain data is unencrypted. A crash between block insert and canonical switch
may leave unreferenced side data (it is re-read and integrity-checked);
filesystem-level atomicity/durability depends on OS/SQLite settings
(`synchronous=NORMAL`). Migration preserves only archived tables and operator
meta, not chain continuity: v2 coins are not spendable on v3; a fresh v0.3
genesis sync is required.

### 4.14 P2P/parser DoS and malformed input

**Attack.** Huge/malformed frames, invalid lengths, unknown messages, deeply
nested/large JSON, malicious headers/blocks/proofs, thousands of peer
addresses, simultaneous connections.

**Mitigation.**

* 4-byte big-endian length; zero or >64 MiB rejected before allocation; JSON
  decode failures are errors. `FrameReader` tolerates partial reads but caps
  frames. Frame fuzzing/replay.
* Consensus bounds: input/output counts, ring 8..=16, tx/block limits, fee
  tiers, timestamp drift, future drift, ring resolution/maturity, max header
  batch (node 512, SPV 64), sync batch limits. Headers are validated before
  body requests; invalid prefix stops download.
* Mempool bounds (1024 txs / 16 MiB / 3600 s by default), fee-tier eviction,
  duplicate/key-image rejection, flush/bounds on seen sets.
* Peer caps, pending slot reservations, bounded discovered pool, per-IP
  outbound limit.
* Deterministic corpus replay/mutation covers P2P frames (including
  `GetHeaders`/`Headers`/`GetTxProof`/`TxProof`), transaction/block/RPC
  parsing, proof verification and frame length edge cases; no-unsafe crates.

**Residual risks.** No per-peer banscores or strict handshake/slowloris rate
limits beyond socket timeouts; attacker with many IPs can still spend CPU.
64 MiB frames are generous. Validation (Bulletproofs/CLSAG, SPV transaction,
PoUW matmul) is CPU-heavy; mempool admission has a base fee only, no dynamic
verification-cost pricing. Fuzzing in the offline suite is deterministic
mutation, not coverage-guided; libFuzzer targets need external crates. No
per-message authentication; MITM can drop/delay/supply valid-looking bogus
data that validation then rejects.

### 4.15 Mempool manipulation, spam, and transaction relay

**Attack.** Flood mempool with low-fee transactions to evict honest ones; hold
conflicting transactions; relay invalid txs; exploit TTL/seen caches.

**Mitigation.**

* Admission requires full consensus validation against chain+mempool
  key-image sets; duplicates/conflicting key images rejected. Fee-tier
  priority and eviction: a newcomer is accepted only if its tier is strictly
  higher than the worst retained entry when full; TTL expiry; bounded tx/byte
  sizes. Entries carry no plaintext amounts.
* Locally forwarded transactions are Dandelion++; fluff relay is bounded by
  per-txid seen set. `getrawmempool` exposes txids/tier/size/arrival/key
  images (public data), no amounts.
* Mining takes mempool txs in priority order and validates each block.

**Residual risks.** Fee tiers are coarse; a top-tier spammer can crowd out
others. No RBF/package relay/fee estimation; TTL is wall-clock/lazy; a
conflicting transaction held outside the mempool can still be mined later if
it wins through a peer. Mempool is in-memory and lost on restart. Dandelion
privacy depends on peers not being spies/eclipsed (§4.4).

### 4.16 Version downgrade, mixed-engine, and migration attacks

**Attack.** Replay v0.2.0 blocks/txs/proofs, connect a v0.2 peer, use a v0.2
wallet/DB, or mix PoW/PoUW nodes to bypass validation; exploit different
interpretations of `/v2` crypto domains.

**Mitigation.**

* Block/tx version 3 checks reject old versions with explicit errors; `/v3`
  domains for block hash/txid/sighash; new genesis; P2P protocol 3 rejects v2
  handshakes; RPC API 3 rejects v2; storage v2 requires explicit migration;
  wallet v1 rejected, v2 envelopes decrypted and upgraded. Header
  `pouw_root` and engine-specific predicates prevent PoW/PoUW mixing.
* The different domain versions are documented (§3) so reviewers do not
  assume all primitives were re-domained.

**Residual risks.** A user can deliberately restore a v0.2 mnemonic on v0.3
(addresses unchanged) and expect old coins; the v0.3 chain is a new genesis,
so old coins are not migrated. Operators must follow `docs/MIGRATION.md`.
Compatibility of tools that hard-code `/v2` proof tags is by design, not a
downgrade of chain versioning. No replay protection across independently
deployed chains with the same genesis and transaction format (one-network
assumption); cross-chain replay would need a chain-id commitment in the
sighash (not present).

## 5. Side channels and implementation notes

* Secret-dependent scalar multiplication uses `curve25519-dalek`, which aims
  at constant-time group operations; hash-to-scalar uses wide reduction.
  Application-level timing (Argon2id, decoy scanning, DB I/O, RPC responses)
  is not audited for constant time.
* Randomness comes from `OsRng` for keys, blinds, nonces, salts and wallet
  encryption; Dandelion fluff decisions use `thread_rng` (process RNG).
* RPC bearer-token comparison is constant-time; wallet password confirmation
  is constant-time byte comparison. Passwords and seeds are not logged by the
  node; wallet warnings mention the path only. Some logs include truncated
  txids, heights, peer addresses/agents, RPC-wallet addresses from
  `getnewaddress` and aggregate counters; protect stderr/operator logs.
* No zeroization guarantee for in-memory secrets; Rust may copy them.
* No `unsafe` code in workspace crates; dependencies are not audited here.
* Timing/volume metadata (block arrival, RPC calls, Tor circuit traffic) is
  outside the cryptographic privacy claims.

## 6. Explicitly out of scope / deferred

* ZK-SNARK/STARK or other new transparent/transparent-setup privacy systems
  (not included; no claim of post-quantum/privacy against quantum adversaries).
* GUI and mobile clients (deferred; no mobile threat model).
* Hardware wallets, secure elements, HSM-backed RPC, memory zeroization,
  auto-lock; secure boot/remote attestation.
* Embedded Tor/arti or I2P transport (only SOCKS5-based Tor for `.onion` peers);
  no mixnet/network-level anonymity for clearnet.
* Full Monero wire/wallet compatibility; Base58 address format; full
  Bulletproofs+ aggregation/batch verification; ring sizes above 16.
* Mainnet-grade Sybil resistance, checkpoints, signed finality, a Dandelion++
  authenticated stem graph, peer reputation/banning, or production fee market.
* SPV multi-peer header selection, compact filters/PIR, persistent light
  client storage, fork following, or trust-minimized SPV.
* Full formal verification with Kani/Prusti/etc.; only manual proofs and
  property/deterministic fuzz tests are included.
* Production-scale performance/soak, multi-host network, GPU/ASIC/PoUW
  parameter validation, Argon2id constrained-device benchmarks.

## 7. Mainnet-readiness caveats

Before any real-value use, at minimum: independent audit of crypto (CLSAG,
Bulletproofs, Pedersen, stealth, coinbase), consensus/PoUW, wallet KDF/AEAD and
all networking/parsing code; resolve all critical/high audit findings; a
mainnet genesis ceremony and trusted distribution of the genesis hash; a
calibrated decoy distribution and larger ring size/anonymity analysis;
authenticated/encrypted P2P or mandatory Tor for anonymity claims; hardened
peer reputation/DoS controls and per-peer rate limits; mature fee market and
block-weight policy; checkpoint/finality design that survives an operator
restart but resists forgery; atomic wallet saves; per-method authorization and
secret isolation for RPC; secure key storage; memory-hard KDF benchmarking;
coverage-guided fuzzing in CI; multi-host load/soak testing; and a complete
external audit of the audit package and implementation. None of these is
claimed complete in v0.3.0.

## 8. v0.4.0 mitigation-to-test map

The table maps each threat-model measure to a positive test and a negative or
abuse test. Test names are `cargo test -- --list` names; feature-gated tests
require the named feature. CI coverage, mutation and nightly fuzz jobs are
additional evidence gates (`docs/TEST_PLAN.md` §2); they were not run in the
offline preparation environment.

| Threat area | Measure | Positive test | Negative / abuse test |
|---|---|---|---|
| §4.1 Double spend | Key image deterministic; mempool/chain duplicate rejection | `key_image_is_deterministic_and_rerandomized_input_does_not_change_it`; `prop_key_image_deterministic_linkable_and_key_bound` | `second_transaction_spending_the_same_output_is_rejected_by_mempool`; `double_spend_in_mempool_and_tampered_amount_are_rejected` |
| §4.2 Inflation/range/fee/coinbase | 64-bit range proofs, balance equation, fee threshold, one coinbase | `logarithmic_range_proof_accepts_boundaries_and_is_compact`; `coinbase_proof_binds_height_subsidy_and_pubkey` | `forged_range_proof_fee_tier_and_balance_are_rejected`; `block_with_extra_coinbase_or_bad_merkle_root_is_rejected` |
| §4.3 Chain analysis | Gamma decoys, maturity, exclusion, stealth/subaddress recognition | `select_decoys_empirical_distribution_matches_gamma`; `prop_stealth_roundtrip_and_foreign_key_rejection` | `prop_selection_never_returns_real_inputs`; `other_wallet_cannot_recognize_or_decrypt` |
| §4.4 Dandelion++ | Epoch stem peers, p_fluff, no source fields, 5-node origin hiding | `dandelion_stem_chain_then_fluff_hides_origin`; `dandelion_epochs_rotate_by_blocks_and_use_epoch_stem_peers` | `per_hop_fluff_probability_one_hundred_always_fluffs_and_zero_never_does`; fluff-only observer assertions in the 5-node test |
| §4.5 Cover traffic | Feature + runtime opt-in, valid self-transfer, reserve | `cover_traffic_emits_a_consensus_valid_self_transfer_without_autostart` (`cover_traffic`) | `cover_traffic_is_unavailable_without_the_feature`; reserve/finality-halt checks |
| §4.6 Deep reorg/finality halt | Refuse > finality, persist halt, require phrase, survive restart | `deep_reorg_halts_and_shallow_reorg_succeeds`; `finality_halt_survives_restart_and_needs_confirmed_reset` | wrong phrase/refused mining/import/health/ready assertions in the restart test; `finality_halt_is_persisted_in_its_table_and_survives_reopen` |
| §4.7 Eclipse/discovery | Outbound/inbound caps, per-IP cap, bounded deduplicated peer pool | `max_outbound_and_max_inbound_caps_are_enforced`; `discovered_peer_pool_is_bounded_and_deduplicated` | `per_ip_outbound_limit_blocks_single_host_eclipse`; `handshake_rejects_wrong_chain_id_and_protocol_version` |
| §4.8 Tor | `.onion` validation, SOCKS5 domain connect, TCP refuses onion | `tor_transport_bootstraps_and_connects_to_onion_seed_through_mock_socks5` (`tor`) | `tcp_transport_refuses_onion_addresses_with_explicit_error`; `prop_invalid_onion_labels_are_rejected`; proxy-failure test |
| §4.9 Wallet secrets | Argon2id + AEAD, tamper/wrong-password failure, seed disclosure gate | `mnemonic_restore_and_argon2id_encrypted_wallet`; `wallet_rpc_export_import_seed_history_and_subaddresses_roundtrip` | `default_argon2id_parameters_are_strong_and_enforced`; `legacy_v2_pbkdf2_wallet_is_readable_and_upgrades`; `assert_no_private_keys` |
| §4.10 RPC exposure | TLS/mTLS, bearer auth, rate limit, admin gate, API version | `tls_listener_serves_https_and_refuses_plaintext`; `node_rpc_over_tls_with_admin_mtls_end_to_end` | `mtls_is_required_for_admin_methods_only`; `bearer_auth_protects_rpc_metrics_and_ready_but_not_health`; `rate_limit_returns_429_with_retry_after_and_health_bypasses_it`; `every_registered_rpc_method_handles_empty_and_malformed_params` |
| §4.11 PoUW | Matmul root/target binding, Blake3, cost-aware LWMA, engine separation | `pouw_matmul_is_a_valid_ring_product`; `prop_pouw_matmul_is_distributive`; `shared_engine_contract_pow_and_pouw` | `pouw_verify_detects_tampering_of_every_bound_field`; `prop_pouw_verify_binds_every_static_header_field`; `pouw_engine_mines_verifies_and_rejects_tampered_headers` |
| §4.12 SPV | Header/proof/Merkle binding, view scan, full-node integration | `spv_syncs_headers_fetches_proof_and_recognizes_confidential_output` | tampered proof/root/txid/foreign-wallet assertions in that test; `rejects_tampered_branch_index_or_count`; `prop_invalid_json_is_rejected_but_never_panics` |
| §4.13 Storage | Schema boundary, explicit migration, atomic canonical update, integrity checks | `persists_blocks_canonical_outputs_key_images_and_pouw_root_across_reopen`; `schema_v2_database_requires_explicit_migration_which_archives_and_resets_chain` | `schema_v1_database_is_rejected_with_explicit_migration_error`; `extended_integrity_detects_corrupted_commitment_range_proof_and_key_image`; `storage_v3_mutated_block_rows_are_rejected_without_panicking` |
| §4.14 Parser DoS | Frame caps, JSON errors, no panic on malformed input | `prop_message_frame_roundtrip`; `prop_frame_reader_handles_arbitrary_chunking` | `prop_frame_reader_rejects_oversized_and_zero_length`; `prop_invalid_json_is_rejected_but_never_panics`; `rejects_zero_and_oversized_lengths_and_unknown_messages`; nightly `cargo-fuzz` targets |
| §4.15 Mempool | Bounded pool, TTL, fee priority, duplicate rejection | `prop_selection_returns_requested_count_without_replacement` (policy core); mempool unit tests | `second_transaction_spending_the_same_output_is_rejected_by_mempool`; forged range/fee tests |
| §4.16 Version/mixed engine | Explicit version boundaries, engine predicates, v2 migration | `embedded_genesis_is_valid_and_stable`; `schema_v2_database_requires_explicit_migration_which_archives_and_resets_chain` | `handshake_rejects_wrong_chain_id_and_protocol_version`; `reject_old_tx_version`; `reject_old_block_version`; `rpc_v2_auth_versioning_diagnostics_metrics_and_ring_size` |

### 8.1 Residual-risk updates

* The v0.3.0 residual risk "no coverage-guided fuzzing in CI" is now addressed
  by `.github/workflows/nightly.yml` (seven targets, 3,600 s each, 1,000
  generated seeds per target). A completed green campaign is still required
  before the release gate is considered evidenced.
* Coverage and mutation thresholds are enforced fail-closed by
  `scripts/check_coverage.py` and `scripts/check_mutants.py`; they do not
  replace independent review.
* The gamma underflow fix changes only numerically negligible tail weights and
  is covered by a regression test; it does not change decoy policy or
  protocol.
* Ring size 32 remains unsupported by design (consensus maximum 16). A test
  explicitly asserts rejection rather than silently accepting an out-of-policy
  ring.
