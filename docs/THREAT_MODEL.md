# KoStacon v0.2.0 — Threat Model

This document describes what KoStacon v0.2.0 protects, against whom, how each
attack is mitigated in the code, and which risks remain. It is written for the
v0.2.0 development network: cryptographic soundness of the privacy primitives is
implemented and tested, but the network is **not audited and not production
ready** (see the last section).

## 1. Assets

| Asset | Description |
|-------|-------------|
| Funds | Spend authority over owned outputs; integrity of key images and one-time keys |
| Supply integrity | No inflation: outputs + fees <= inputs + subsidy, coinbase <= subsidy |
| Sender privacy | Which output was actually spent (ring members, real spender) |
| Recipient privacy | Who received an output; linkability between a main address and its subaddresses |
| Amount privacy | Values of outputs and fees |
| Origin privacy | Which peer/node first broadcast a transaction |
| Chain integrity & availability | Active chain continuity, finality, resistance to partitioning and DoS |
| Wallet secrets | Seed, spend keys, view keys, BIP39 phrase, wallet password |
| Node/RPC surface | Local RPC, metrics, wallet file, datadir, P2P listener |

## 2. Adversaries and trust boundaries

| Adversary | Capability |
|-----------|------------|
| Passive network observer | Sees TCP traffic metadata and all P2P frames (plaintext JSON over TCP) |
| Active network attacker / MITM | Can drop, delay, reorder, inject or modify P2P frames; can run many IPs |
| Malicious peer | Sends arbitrary/malformed frames, bogus headers/blocks/transactions, fake peer lists |
| Malicious miner / pool | Crafts blocks/transactions/commitments, tries inflation, double spends, censorship |
| Chain analyst | Reads the entire chain, mempool, RPC chain data and metrics |
| Wallet-file thief | Obtains a copy of `wallet.json` (plaintext or encrypted) and/or `chain.sqlite` |
| Hostile local RPC client | Can reach the RPC port (loopback or exposed by misconfiguration) |
| Spammer / DoS attacker | Floods mempool, opens many P2P connections, sends large frames |
| Buggy/malicious wallet software | Submits malformed or legacy-format transactions/signatures |

Trust boundaries: the local process and datadir are trusted to hold secrets;
loopback RPC is a local trust boundary (no TLS); all P2P input is untrusted; the
blockchain itself is public.

## 3. Cryptographic foundations and assumptions

* Group: Ristretto255 via `curve25519-dalek 4.1.3`; scalars mod `l`.
* Generators: `G` = Ristretto basepoint; `H = hash_to_point("KoStacon/generator/H/v1")`
  in the effective group; additional generators for Bulletproofs and fee tiers
  derived by hash-to-point (nothing-up-my-sleeve, no trusted setup).
* Assumptions: hardness of the discrete-log problem and of the
  random-oracle model for Fiat-Shamir (SHA-256, domain separated with `/v2`).
* Commitments: `C = value*H + blind*G` (Monero convention) so the CLSAG
  commitment difference lives on `G`, the generator of one-time spend keys.
* Hash domains were bumped to `/v2` for v0.2.0; v0.1.0 proofs, signatures,
  commitments, addresses, blocks and transactions are rejected, never mixed.

## 4. Attack catalogue and mitigations

### 4.1 Double spend / key-image reuse

**Attack.** Spend the same output twice in one transaction, in the mempool, or
in competing blocks.

**Mitigation.**
* Key image `I = x * Hp(P)` with domain `"KoStacon/key-image/v2"`; CLSAG
  verification recomputes `I` from the signer's one-time secret, so the same
  output always yields the same `I` regardless of ring composition or ring size.
* `validate_regular_transaction` rejects non-canonical/identity key images,
  duplicate key images within one transaction, key images already in the chain
  state, and key images already pending in the mempool (`extra_key_images`).
* Mempool admission (`Mempool::add`) calls the same validation, so a conflicting
  transaction is rejected before relay; block validation repeats the check, so a
  miner cannot include one either.
* Key images are persisted in SQLite and written in the same transaction as the
  block that spends them; a restart cannot forget them.
* The transaction sighash is domain separated (`/v2`), and P2P handshakes
  require the same chain id / genesis hash.

**Residual risk.** A reorg replaces a chain: a key image spent on a discarded
branch becomes unspent again on the new branch. Reorgs deeper than
`FINALITY_DEPTH = 12` halt the node instead (4.5). Cross-chain replay is out of
scope because only one network (same genesis hash) exists.

### 4.2 Inflation / range-proof forgery

**Attack.** Commit to an output `> 2^64 - 1` so that `sum(inputs)` wraps around
mod `l` and creates value; or claim a fee below the tier threshold; or mint an
arbitrary coinbase.

**Mitigation.**
* 64-bit single-value Bulletproofs IPA (672 bytes) for every output commitment
  and for the hidden fee (`fee_range_proof` over `C_fee - threshold(tier)*H`,
  proving `fee >= threshold(tier)` where the tier is public and bounded by
  `MAX_FEE_TIER = 4`).
* `validate_regular_transaction` checks `sum(input commitments) == sum(output
  commitments) + fee_commitment` in the group and requires 1..=16 inputs and
  outputs, ring size 8..=16, valid non-identity points, valid stealth keys,
  valid CLSAG signatures over the sighash, and the fee proof for the declared
  tier. Failure messages distinguish `range proof failed`, `fee range proof
  failed`, ring-size errors and legacy encodings.
* Confidential coinbase (`validate_coinbase`): exactly one output, tier 0, no
  inputs/fee fields, a 64-bit range proof, and a Schnorr `CoinbaseProof`
  proving `value == block_subsidy(height)` against `INITIAL_SUBSIDY = 50 KST`
  halving every 100 000 blocks (supply bounded by 10 000 000 KST). The genesis
  coinbase is validated once at startup and pays a fixed burn-style address.
* Tested with tampered output proofs, tampered fee proofs, tampered CLSAG
  scalars, legacy bLSAG/bit-decomposition encodings and ~1 700 fuzz mutations
  of the validation/RPC path.

**Residual risk.** Standard cryptographic assumptions; no formal verification or
external audit of the Bulletproofs/CLSAG implementations. The proof system has
no trusted setup but relies on correct generator derivation.

### 4.3 Chain analysis, sender/recipient/amount privacy

**Attack.** Link an output to an address or a spend to its real input; learn
amounts/fees; cluster subaddresses with the main address.

**Mitigation.**
* Stealth outputs: `P = Hs(rA || i)G + B` (main) or `P = Hs(rA || i)G + D`
  (subaddress, `D = B + Hs(a || major || minor)G`); only the view key holder can
  test ownership. Transaction public key `tx_pub_key = rG` is per transaction.
* Subaddresses: `ksub1` encodes `(C, D, A)`; the spend key is `b_i + m`. Without
  the view key `a`, nothing links a subaddress output to the main address or to
  another subaddress of the same wallet.
* CLSAG: ring of 8 by default (`setringsize` allows 8..=16; consensus accepts
  8..=16), linkable only through `I` (needed to detect double spends).
* Amounts and fees are Pedersen commitments; only the coarse fee tier is public.
* Chain RPC responses never include plaintext amounts, addresses or keys
  (`getblock`, `getrawtransaction`, `getrawmempool`, `getdiagnostics`);
  `/metrics` has no balance/address/key series.
* Wallet `scanoutputs` requires a view key (view-only: no key image, `spent` is
  `null`) or view+spend key (derives key images and spent state locally).

**Residual risks.**
* Ring member selection is deterministic from recent eligible outputs; an
  analyst can apply chain-reaction / temporal heuristics, especially when rings
  are small (8) or outputs are spent soon after receiving. There is no
  decoy-selection wallet-redistribution or fixed-ring post-quantum scheme.
* Fee tiers leak a coarse fee bracket; unusual amounts can be guessed by
  matching commitments if the recipient address is known to the analyst.
* Subaddress linkage requires the view key (or spending behavior), not the
  public chain alone; however, the view key is stored in the wallet (view-only
  disclosure reveals all incoming outputs for its addresses).

### 4.4 Dandelion++: origin hiding and its attacks

**Attack.** Learn which node originated a transaction; or exploit stem
propagation (black-hole, timing correlation, spy peers) to deanonymise it.

**Mitigation.**
* A locally submitted transaction is relayed as `StemTx{tx, hops: 0}` to one
  outbound peer (`Network::relay_transaction`), unless Dandelion is disabled,
  `fluff_probability_percent` triggers, or there is no outbound peer.
* Each relay node increments `hops` and forwards to one outbound peer other
  than the sender, until `hops >= stem_hops` (default 4, `--stem-hops`), then
  calls `relay_fluff` to all peers except the sender. Each node is counted in
  `stem_received`/`stem_forwarded`/`fluff_relayed` and P2P stats; a fluff is
  relayed at most once per txid (`fluff_seen`).
* A node that receives a `FluffTx` only learns of the transaction from a
  diffuser; the 5-node end-to-end test shows the last node has
  `stem_received = 0` while the origin never receives the stem back.

**Residual risks.**
* Hop-counted stem-then-fluff is a simplified Dandelion++: it lacks
  per-epoch random stem graphs, stem relaying with periodic fluff timeouts,
  and PoW/cover traffic. A black-hole stem relay (malicious outbound peer) can
  drop the transaction; it remains in the origin's mempool and is not
  automatically re-fluffed (the origin's peer slot may need to time out).
* Timing analysis: StemTx forwarding is immediate (no random delay), so a
  well-placed observer or the first-hop peer can correlate origin and timing.
* An adversary controlling the origin's only outbound peer sees the stem
  directly; with `--max-outbound 1` or a heavily eclipsed peer set this is
  easy. Eclipse resistance (4.6) therefore directly supports Dandelion++.
* P2P is plaintext TCP: an observer on the link sees every frame, including
  `StemTx` and `FluffTx` (no transport encryption).
* There is no cover traffic, and the mempool is public via RPC.

### 4.5 Deep reorganisation / finality

**Attack.** Present a longer competing chain that replaces more than 12 blocks
from the node's active tip (history rewrite, exchange double spend, chain split
exploitation).

**Mitigation.**
* Fork choice is cumulative work (LWMA difficulty, tie-break by lower hash).
  When the best tip would reorg more than `FINALITY_DEPTH = 12` blocks, the node
  refuses the switch, logs a `[chain] WARNING`, stores the reason in
  `finality_halt` and returns `CoreError::Consensus("finality halt: ...")`.
* While halted, `import_block`, `submit_transaction` and mining refuse to
  proceed with an explicit "node is halted after a finality-depth reorganization
  attempt" error.
* Operators are alerted through `GET /health` (HTTP 503, `status: "halted"`,
  `healthy: false`, `finality_halt` string), the
  `kostacon_finality_halted 1` Prometheus gauge, `gethealth`,
  `getdiagnostics.chain.finality_halt` and stderr warnings.
* Reorgs of depth <= 12 proceed normally and are tested alongside the halt path.

**Residual risks.**
* The halt flag is in-memory: restarting the process clears the halt, after
  which the node reloads its persisted active chain and side branches. There is
  no signed checkpoint or hard finality; the operator must decide whether to
  resync from trusted peers or investigate a split.
* A halting node stops processing new blocks/transactions until intervention;
  this is fail-safe for funds but a liveness risk under coalition mining or
  partitions.
* `FINALITY_DEPTH = 12` is a parameter, not a cryptographic guarantee; an
  attacker with majority hash power can mine a competing chain within the
  window.

### 4.6 Eclipse attacks and network partitioning

**Attack.** Fill the victim's peer slots with attacker-controlled nodes to
isolate it, feed it a false chain, or see its transactions.

**Mitigation.**
* Connection caps: `max_outbound = 8`, `max_inbound = 64`, and per-IP outbound
  diversity `max_outbound_per_ip = 4`, all configurable via CLI/`NetworkConfig`.
* Slots are reserved *before* the handshake completes (`pending_outbound` /
  `pending_inbound` + RAII `ConnGuard`), so a single dial pass or a burst of
  inbound connects cannot exceed the caps; rejections are counted in
  `NetworkStats` (`outbound_rejected_limit`, `outbound_rejected_per_ip`,
  `inbound_rejected_limit`) and exposed via metrics/`getnetworkinfo`.
* Handshake requires identical `P2P_PROTOCOL_VERSION = 2` and the same
  `chain_id` (genesis hash); mismatches are rejected.
* Anchor/seed peers (`--seed`) are always retried first and are never dropped
  from the candidate list; gossiped candidates go to a deduplicated, bounded
  pool (`MAX_DISCOVERED_PEERS = 64`), so inbound peer lists cannot flush anchors
  or exhaust memory. Invalid/empty/duplicate addresses are ignored.
* Tested with real loopback sockets: per-IP limit with three honest peers on
  the same IP, global outbound cap, single-slot inbound cap, and handshake
  rejection for wrong chain id and wrong protocol version.

**Residual risks.**
* The per-IP cap keys on the attacker-observed IP, not a /16 prefix, and an
  attacker with > `max_outbound_per_ip` distinct IPs can still occupy all
  outbound slots (no authenticated peer identities, no bucketing, no
  proof-of-work handshake).
* Broadcast is plaintext TCP without authentication beyond protocol version and
  chain id; a MITM can drop/delay/modify frames, including gossip and
  Dandelion stems.
* A peer that stalls after connecting occupies a slot until connection
  timeouts/cleanup run; there is no reputation or ban system.
* If the node is started with `--seed` empty (as in the isolated tests) there is
  no discovery mechanism beyond `GetPeers`/`Peers`.

### 4.7 Wallet file and key theft

**Attack.** Steal `wallet.json` (or a backup/disk image/datadir copy) and use
the seed/spend key.

**Mitigation.**
* Wallet file v2 is plain JSON or AES-256-GCM encrypted. Encryption:
  PBKDF2-HMAC-SHA512 (`DEFAULT_KDF_ITERATIONS = 210_000`) derives the key from
  the password and a random salt; AES-256-GCM with a random nonce gives
  confidentiality and tamper detection (any modification fails authentication).
  The seed and mnemonic are not present in plaintext in an encrypted file.
* When `KOSTACOND_WALLET_PASSWORD` is set on first start the wallet is created
  encrypted; when the wallet is encrypted and the variable is missing, startup
  returns an explicit error mentioning `KOSTACOND_WALLET_PASSWORD`; a wrong
  password fails. `encryptwallet` re-saves an existing plaintext wallet
  encrypted (empty password rejected). The password is never accepted as a CLI
  argument.
* Plaintext wallets print the `WALLET_PLAINTEXT_WARNING` and `getwalletinfo`
  exposes `encrypted_at_rest: false` plus the warning, and `getdiagnostics`
  reports `wallet.encrypted_at_rest`.
* v0.1.0 (version 1) wallet files are rejected with `WALLET_V1_MIGRATION`
  (restore from BIP39 phrase, never silently mix formats).

**Residual risks.**
* Weak user passwords are brute-forceable offline at PBKDF2-HMAC-SHA512 cost
  (210 000 iterations is a modest 2020s baseline; no memory-hard KDF).
* Secrets exist in process memory while running (`Wallet` struct, password in
  `NodeService`); memory scraping or same-user malware defeats encryption at
  rest. No secure element, no zeroisation guarantee, no auto-lock timeout.
* The BIP39 passphrase is optional and empty by default; the seed phrase is the
  single point of failure (12/24 words, 128/256-bit entropy).
* Filesystem backups, swap and crash dumps may contain old plaintext versions
  before `encryptwallet`.
* The `NodeService::wallet_restore_from_mnemonic` API accepts the phrase in
  process; there is no RPC method for secret export or import, by design.

### 4.8 RPC exposure and metrics leakage

**Attack.** Use the RPC port to steal funds, query the wallet's view keys, or
learn balances/addresses from monitoring; or bypass API stability with a stale
client.

**Mitigation.**
* Default bind is `127.0.0.1:18081`. `KOSTACOND_RPC_TOKEN` enables bearer auth
  for `POST /` and `GET /metrics` using constant-time comparison; missing or
  wrong token returns HTTP 401 with JSON-RPC error `-32001` and
  `WWW-Authenticate: Bearer`. `GET /health` stays unauthenticated and exposes
  only status/version/height/peer/mempool counters — no amounts, addresses or
  keys.
* `/metrics` is Prometheus text without balance, address or key series (only
  `kostacon_wallet_encrypted`, `kostacon_wallet_addresses` counts, chain/P2P
  counters, mempool sizes by tier).
* API versioning: `RPC_API_VERSION = 2`. A wrong `X-KoStacon-API-Version`
  header is rejected with HTTP 400 + JSON-RPC `-32600`; a wrong body
  `api_version` is rejected with `-32600`; absent means current version.
* Chain RPC formatting omits plaintext amounts, addresses and keys; output
  amounts are only available to the local wallet owner via wallet RPCs
  (`getbalance`, `getwalletoutputs`) or with view/spend keys via `scanoutputs`.
* Request bodies are bounded (`MAX_REQUEST_BYTES`; oversized → HTTP 413); only
  `POST /`, `GET /health`, `GET /metrics` and CORS preflight are served;
  legacy v0.1.0 signature/range-proof encodings and wrong ring sizes/tiers are
  rejected by the parameter parser.
* There is no RPC that exports the mnemonic, seed, spend key or view key.

**Residual risks.**
* No TLS: a bearer token and RPC bodies are exposed to network observers if the
  RPC port is bound beyond loopback. Anyone who reaches the RPC port with a
  valid token (or without a token configured) controls the wallet (including
  `sendtransaction`, `encryptwallet`, `generateblocks`).
* No per-method permissions, rate limiting or CSRF defense beyond JSON-RPC
  content-type; DNS rebinding/browser-based attacks are mitigated only by the
  default loopback bind and CORS handling (verify before exposing).
* Wallet RPCs reveal addresses/balances to any authorized caller; the local
  datadir is trusted.
* Error messages and logs may include txids, addresses allocated by
  `getnewaddress`, or fee tiers; logs go to stderr (operators must protect
  them).

### 4.9 P2P / parser DoS and malformed input

**Attack.** Send huge or malformed frames, deeply nested JSON, invalid numbers,
one million headers, zero-length or overlapping messages; exhaust memory/CPU;
crash the node.

**Mitigation.**
* Framing: 4-byte big-endian length prefix; zero length and lengths >
  `MAX_FRAME_BYTES` (64 MiB) are rejected before allocation; payload must be
  valid JSON for a known `Message` variant (`FrameReader`/`read_frame`).
* Consensus limits: `MAX_TX_INPUTS = 16`, `MAX_TX_OUTPUTS = 16`,
  `MAX_BLOCK_TXS = 256`, ring 8..=16, fee tier 0..=4, coinbase maturity 5,
  timestamps at most `MAX_FUTURE_DRIFT_SECS = 120` ahead of local time, LWMA
  solvetimes clamped, difficulty in 4..=32 bits.
* Headers-first: a header batch is checked for height/prev-hash continuity,
  expected LWMA difficulty and PoW; only the validated prefix triggers
  `GetBlocks`; unknown parents trigger a single `GetBlock`; invalid headers
  never cause body downloads.
* Mempool bounds: `DEFAULT_MEMPOOL_MAX_TXS = 1024`, `DEFAULT_MEMPOOL_MAX_BYTES =
  16 MiB`, `DEFAULT_MEMPOOL_TTL_SECS = 3600`; lowest-fee entries are evicted
  first, expired entries pruned lazily; duplicate txids/tier improvements are
  handled without unbounded growth. Peer-identified blocking is not implemented;
  mempool admission requires full consensus validation.
* Bounded peer structures: connection caps, `pending_*` reservations,
  `MAX_DISCOVERED_PEERS = 64`, `fluff_seen` cleared above 100 000 entries.
* Robustness testing: deterministic fuzz-corpus replay and mutation (serde
  decode, full validation via RPC, Bulletproofs/CLSAG parsing, `FrameReader`
  with adversarial length prefixes 0 / MAX+1 / u32::MAX and split frames),
  asserting errors instead of panics.

**Residual risks.**
* No per-peer rate limits, banscores or handshake timeouts tuned against slowloris
  beyond socket timeouts; a dial-up attacker with many IPs can still cost CPU.
* A valid-but-heavy `Headers`/`Blocks` message up to 64 MiB is parsed in memory;
  64 MiB per frame is generous for a development network.
* Proof verification cost per transaction/block is linear; there is no
  dedicated DoS fee for mempool admission beyond the base fee and tier system.
* Fuzzing is deterministic mutation from a fixed corpus, not coverage-guided
  libFuzzer (external crates unavailable offline); optional cargo-fuzz targets
  are provided for CI with network access.

### 4.10 Mempool manipulation and transaction spam

**Attack.** Flood the mempool with low-fee transactions to evict honest ones,
or keep conflicting transactions to confuse relay.

**Mitigation.**
* Entry priority is fee tier descending, then arrival time; when
  `max_txs`/`max_bytes` is exceeded, a new transaction is accepted only if its
  fee tier is strictly higher than the worst retained entry (lowest tier, then
  oldest), which is evicted; equal- or lower-tier newcomers are rejected, and a
  re-submitted txid is rejected as already in the mempool. Entries expire after
  TTL and are pruned before admission.
* Key-image conflicts are rejected at admission against both chain state and
  current mempool, so conflicting relay cannot occupy space for the same
  output.
* `getrawmempool` returns `{size, bytes, order, entries, txids}` where entries
  expose txid, fee tier, size, arrival time and key images (no amounts).
* Mining takes mempool transactions in priority order into the candidate block
  and runs the normal block-validation/import path; if the tip changed while
  hashing it retries on the new tip.

**Residual risks.**
* Fee tiers are the only fee signal (5 tiers); an attacker willing to pay the
  top tier can crowd out lower-tier transactions. There is no dynamic
  fee-estimation market, RBF policy beyond same-txid tier upgrade, or package
  relay.
* TTL is wall-clock and evaluated lazily; a node with no new transactions may
  keep expired entries until the next access.

### 4.11 Consensus-engine swap (`pouw`)

**Attack/misconfiguration.** Build with `--features pouw` and silently get
weaker or fake consensus; partially wired engine lets invalid blocks through.

**Mitigation.**
* `ConsensusEngine::check_supported()` is called in `NodeService::open`,
  `validate_block`, mining and (through validation) block import. The v0.2.0
  `PouwEngine` returns `POUW_NOT_IMPLEMENTED` from `check_supported`/`mine`,
  `verify_pow` returns `false`, and `kostacond` built with `pouw` prints the
  explicit error and exits with status 1 (no fallback to PoW).
* `pouw` is compile-time selected (`kostacon-node` features `pow` default /
  `pouw`); the P2P, storage, wallet and RPC layers see only the trait.
* Tests cover the explicit error at engine, service and daemon level.

**Residual risk.** A future real PoUW engine must be reviewed like any new
consensus code (difficulty/work accounting, grinding, verification cost); the
trait boundary alone does not prove its soundness.

### 4.12 Storage corruption and data loss

**Attack/accident.** Crash mid-write, truncated DB, downgrade/upgrade attempts,
disk corruption, manual tampering.

**Mitigation.** SQLite schema version `"2"` checked before any table access;
v1 databases rejected with explicit migration text; WAL mode and one
transaction per imported block (blocks, outputs, key images, side branches);
`check_integrity()` runs `PRAGMA integrity_check` (surfaced in
`getdiagnostics.storage.integrity`); indexes for lookups; pruning of stale side
branches.

**Residual risk.** No backup automation, no encrypted storage at rest (SQLite is
plaintext, including key images/outputs; the wallet is separate), and local disk
compromise defeats it. SQLite WAL/SHM files may contain deleted data. Wallet
files are written directly (not via temp-file + rename), so a crash or power
loss during a save can corrupt `wallet.json`; keep the BIP39 phrase backed up
independently — it is the only recovery path.

## 5. Side-channel and implementation notes

* Secret-dependent scalar multiplications use `curve25519-dalek` (which aims at
  constant-time group operations); hash-to-scalar reduces wide hashes with
  `from_bytes_mod_order_wide`. RPC bearer token comparison is constant-time.
* Randomness comes from `rand::rngs::OsRng` (system CSPRNG) for keys, blinds,
  nonces and wallet encryption salt/nonce.
* Debug/display formatting does not print secret scalars in RPC; wallet
  warnings mention the file path only. Logs never print seeds, view/spend keys
  or password material (the RPC token is not logged).

## 6. Explicitly out of scope for v0.2.0

* Mainnet-grade Sybil resistance, checkpoint signing, or a Dandelion++ epoch
  graph; Tor/I2P transport; P2P encryption or peer authentication.
* ZK-SNARK/STARK proofs, ring sizes above 16, post-quantum primitives.
* Full Monero wire or wallet compatibility (address encoding is hex-based
  `kst1`/`ksub1`, not Base58).
* Hardware wallets, secure enclaves, memory zeroisation, GUI/mobile wallets,
  SPV/light clients.
* A real Proof-of-Useful-Work / matmul PoUW implementation (the `pouw` feature
  is an explicit placeholder).
* Formal audit of the custom CLSAG/Bulletproofs code, Bulletproofs+
  multi-exponentiation optimization, or batch verification.

## 7. Mainnet-readiness caveats

Before any real-value use, at minimum: independent security audit of the
cryptography and consensus code; a mainnet genesis ceremony and difficulty
schedule; hardened Dandelion++ and P2P transport; rate limiting/banning and
authenticated peering; TLS and per-method authorization for RPC; a memory-hard
KDF and secure key storage; checkpointing/finality that survives restart;
coverage-guided fuzzing in CI; and a fee market rather than five fixed tiers.
