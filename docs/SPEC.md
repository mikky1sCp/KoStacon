# KoStacon v0.3.0 — Protocol Specification

Status: **release candidate for a development/test network**. This document
describes what the code implements. It is not an independent security audit and
does not claim compatibility with Monero, Pearl or any other chain.

## 1. Conventions

* `G` is the Ristretto255 basepoint; `l` is the prime order of the Ristretto255
  group. `H` is a nothing-up-my-sleeve hash-to-point generator.
* `Hs(domain, parts...)` is a domain-separated hash-to-scalar reducing to
  `Z_l`; `H256` is SHA-256. `Blake3` is used only by PoUW.
* Scalars and group elements use canonical compressed encodings. Non-canonical
  scalars, identity points where a non-identity point is required, and
  malformed proofs are rejected.
* `1 KST = 100_000_000` atomic units. Values are 64-bit unsigned integers
  (`u64`); all additions that could exceed range are checked or bounded by
  validation.
* `||` is concatenation. Integer byte order in protocol encodings is
  little-endian unless stated otherwise; P2P frame lengths are big-endian.
* "v0.2.0" and "v0.3.0" refer to incompatible protocol/storage eras. v0.3.0
  artifacts are identified by version 3 fields and `/v3` chain hash domains.

## 2. Parameters

| Parameter | Value in v0.3.0 | Notes |
|-----------|-----------------|-------|
| Curve / group | Ristretto255 | `curve25519-dalek 4.1.3` |
| Atomic units per KST | `10^8` | Display only |
| Transaction version | `3` | `TX_VERSION` |
| Block header version | `3` | `BLOCK_VERSION` |
| Protocol version (human) | `"0.3.0"` | `PROTOCOL_VERSION` |
| P2P wire version | `3` | `P2P_PROTOCOL_VERSION`; v2 peers are rejected |
| RPC API version | `3` | `RPC_API_VERSION`; v2 requests are rejected |
| Storage schema | `"3"` | `SCHEMA_VERSION` |
| Ring size | `8..=16`, default `8` | Consensus range |
| Bulletproof range | `[0, 2^64)` | `RANGE_BITS = 64` |
| Max inputs / outputs | `16` / `16` | Per transaction |
| Max transactions / block | `256` | Including coinbase |
| Output unlock | `h + 10` for every output | `COINBASE_MATURITY = 10` |
| Decoy minimum age | `>= 10` blocks | `DECOY_MIN_AGE_BLOCKS = 10` |
| Decoy weights | Gamma shape `k = 19.28`, scale `theta = 1.0` | Age measured in blocks from the tip used for inclusion |
| Fee tiers | multipliers `1, 2, 5, 10, 100` of `MIN_FEE` | `MAX_FEE_TIER = 4` |
| Minimum fee | `1_000_000` atomic (0.01 KST) | Fees are burned |
| Initial subsidy | `50 * 10^8` atomic | Halves every 100 000 blocks |
| Supply bound | `10_000_000 KST` | 50 KST × 100 000 × 2 |
| SHA-256 PoW difficulty | 12 initial, 4..=32 bits | Leading zero bits; target 2 s |
| SHA-256 LWMA window | 20 | Every block |
| PoUW initial difficulty | 8 bits, 4..=24 bits | Leading zero Blake3 bits; target 10 s |
| PoUW LWMA window | 10 | Every block; cost-aware |
| PoUW matrix dimension | 32 × 32 | Testnet parameter; may change in a future hard fork |
| PoUW field | `GF(2^31 - 1)`, modulus `0x7FFF_FFFF` | Mersenne prime |
| Finality depth | 12 | Reorg deeper than this halts |
| Max future timestamp drift | 120 s | New blocks |
| Genesis timestamp | 2026-01-01T00:00:00Z (`1_767_225_600`) | Embedded trust anchor |

PoUW parameters are deliberately small for testnet. Changing `POUW_MATRIX_DIM`
or any consensus parameter requires a new genesis/protocol version; a running
network cannot "negotiate" them.

## 3. Data structures

### 3.1 OutPoint

`OutPoint { txid: [u8; 32], index: u32 }` identifies output `index` of the
transaction with id `txid` (the txid commits to the coinbase height, fee tier,
inputs, outputs, fee fields, transaction public key and coinbase proof).

### 3.2 Transaction

```text
Transaction {
  version: u8,                       // must be 3
  coinbase_height: Option<u64>,      // Some(h) only for coinbase
  fee_tier: u8,                      // 0..=4, public
  inputs: Vec<TxInput>,              // 1..=16 regular, empty coinbase
  outputs: Vec<TxOutput>,            // 1..=16 regular, exactly 1 coinbase
  fee_commitment: Option<Commitment>,
  fee_range_proof: Option<RangeProof>,
  tx_pub_key: [u8; 32],              // ephemereal R = rG
  coinbase_proof: Option<CoinbaseProof>,
}

TxInput { ring: Vec<OutPoint>, key_image: [u8; 32],
          commitment: Commitment, signature: RingSignature }
TxOutput { stealth_pub: [u8; 32], commitment: Commitment,
           enc_amount: [u8; 8], range_proof: RangeProof }
```

`fee_tier` is public; the exact fee is hidden in `fee_commitment`. There is no
plaintext amount, sender or recipient field. `fee_commitment` and
`fee_range_proof` are required for regular transactions and forbidden for
coinbases. A coinbase carries `coinbase_height`, exactly one output, and a
`coinbase_proof`.

### 3.3 Block and header

```text
BlockHeader {
  version: u32,             // 3
  height: u64,
  prev_hash: [u8; 32],
  merkle_root: [u8; 32],
  timestamp: u64,           // Unix seconds
  difficulty_bits: u32,     // leading zero bits of the active engine's target
  nonce: u64,
  pouw_root: [u8; 32],      // zero for SHA-256 PoW; matmul commitment for PoUW
}
Block { header: BlockHeader, transactions: Vec<Transaction> }
```

The block hash is
`H256("KoStacon/block-hash/v3" || encode_header(header))`. The header encoding
is little-endian, length-fixed, and includes `pouw_root`. `merkle_root` is
computed over txids using the domain-separated binary Merkle tree below. A
block must have at least the coinbase and at most 256 transactions. The
coinbase must be first; no other coinbase is allowed. Every output (coinbase or
regular) is stored with `unlock_height = inclusion_height + 10`.

### 3.4 Transaction ids and signatures

* Full canonical encoding `encode_tx_full` commits to every field, including
  range proofs and coinbase proofs.
* `txid = H256("KoStacon/txid/v3" || encode_tx_full(tx))`.
* `sighash = H256("KoStacon/sighash/v3" || encode_tx_sighash(tx))` includes
  each input's ring, key image and input
  commitment, all outputs' stealth key/commitment/encrypted amount, the fee
  commitment, the transaction public key, fee tier and version, but excludes
  CLSAG signatures, Bulletproofs and coinbase proof (the proofs are checked
  against the committed statements). Every input signs the same transaction-wide
  sighash.
* Textual JSON is not consensus encoding. Parsing rejects missing required
  fields, wrong versions and values outside bounds.

### 3.5 TxProof

`TxProof { tx, block_hash, block_height, leaf_index, tx_count, branch:
Vec<[u8;32]>, merkle_root }` is an SPV inclusion proof for one confirmed
transaction. It is sent only in response to `GetTxProof { txid }` and is
checked against the client's accepted header at `block_height`.

### 3.6 Merkle tree

Leaves are `H256("KoStacon/merkle-leaf/v1" || txid)`. Internal nodes are
`H256("KoStacon/merkle-node/v1" || left || right)`. An odd node at a level is
duplicated as its own right sibling. Empty input has a defined domain-separated
root. A branch must have exactly the depth implied by `tx_count`; indices and
counts are bounds-checked.

## 4. Cryptographic primitives

### 4.1 Pedersen commitments

`C = v * H + y * G`, where `v` is the value and `y` the blinding scalar. `H =
hash_to_point("KoStacon/generator/H/v1")`; `G` is the Ristretto basepoint.
No party is known to know `log_G(H)`.

* Homomorphism: `C(v1,y1) + C(v2,y2) = C(v1+v2, y1+y2)` in the group.
* Hiding: for fixed `v`, `yG` is uniform over the prime-order group.
* Binding: an opening to a different value implies a discrete-log relation
  between `G` and `H`.
* Input re-randomization: `C_in = C_real + delta*G`; CLSAG uses the known
  difference on `G`.

Commitments of outputs, the fee and input re-randomizations are compressed
Ristretto points. Identity or non-canonical points are rejected where a
non-identity point is required.

### 4.2 Stealth addresses and subaddresses

Main address `(A, B) = (aG, bG)`, encoded `kst1 || hex(A) || hex(B)`.

Subaddress `(major, minor) != (0, 0)`:

```text
m = Hs("KoStacon/subaddress/v2" || a || major || minor)
D = bG + mG = (b + m)G       // spend public key
C = aD                        // subaddress view public key
address = ksub1 || hex(C) || hex(D) || hex(A)
```

The base view public key `A` travels with the subaddress so a sender can
compute `rA` for any output. Sending to an address `(view_pub, spend_pub)`
where `view_pub` is the ECDH base (`A` for main, the embedded `A` for a
subaddress) and `spend_pub` is `B` or `D`:

```text
ephemeral r <- random nonzero scalar, R = rG    (one R per transaction)
shared = r * A = aR
s_i    = Hs("KoStacon/stealth/v2" || compressed(shared) || i)
blind_i= Hs("KoStacon/blind/v2"  || compressed(shared) || i)
P_i    = s_i G + spend_pub
mask_i = H256("KoStacon/amount/v2" || compressed(shared) || i)[0..8]
enc_amount_i = amount_i (LE u64) XOR mask_i
C_i    = amount_i * H + blind_i * G
```

Index `i` is the output's position in the transaction. The owner recovers
`shared = aR` with the view key, checks `P_i` against the candidate address,
decrypts the amount and accepts it only if `C_i` opens to the decrypted value
and blinding. Spending additionally derives the one-time secret
`x_i = s_i + b` (main) or `s_i + d` (subaddress) and key image
`I = x_i * Hp(P_i)`.

Property tests cover recognition by main/subaddress owners, failure for a
wrong output index and a foreign view key, and deterministic address
derivation. The address text format is hex-based and is not Monero Base58.

### 4.3 CLSAG

Implemented in `kostacon-crypto/src/ring.rs` following CLSAG (ePrint 2019/654)
with KoStacon domain tags. Ring members have one-time keys `P_i` and
commitments `C_i`. The signer publishes `C_in = C_real + delta*G` and key image
`I = x Hp(P_real)`. Let `z = -delta`, `D = z Hp(P_real)`,

```text
mu_P = Hs("KoStacon/clsag/agg-p/v2" || P[] || C[] || I || D || C_in)
mu_C = Hs("KoStacon/clsag/agg-c/v2" || P[] || C[] || I || D || C_in)
L_i  = s_i G + c_i mu_P P_i + c_i mu_C (C_i - C_in)
R_i  = s_i Hp(P_i) + c_i mu_P I + c_i mu_C D
c_{i+1} = Hs("KoStacon/clsag/round/v2" || message || C_in || P[] || C[] || L_i || R_i)
```

The signature is `{c1, D, s[0..n]}`. Verification recomputes the chain from
`c1` and checks that the final challenge equals `c1`. Signing closes the real
member with `s_real = a - c(mu_P x + mu_C z)`. `Hp(P) =
hash_to_point("KoStacon/key-image/v2" || P)`.

Consensus accepts ring sizes `8..=16`; the crypto module accepts `2..=16` so
primitive tests can cover small rings. `I` is deterministic in `(x, P)` and is
independent of the ring, ring index and `C_in`; key-image reuse is therefore
linkable. The wallet's fresh commitment `delta` must be non-zero in practice so
`D` is not the identity (the signer rejects identity `D`).

The implementation has been manually checked against the published CLSAG
equations and exercised by property tests but has **not** been independently
audited. It does not include batch verification.

### 4.4 Bulletproofs range proofs

Single-value, non-aggregated Bulletproofs (IPA) over Ristretto255 with 64 bit
decomposition. It is **not** Bulletproofs+ and does not aggregate multiple
outputs. A proof proves `C = vH + yG` opens with `0 <= v < 2^64` without
revealing `v` or `y`.

Generators `G_i`, `H_i` (`i = 0..63`) and `H` are derived by domain-separated
hash-to-point from `"KoStacon/generator/H/v1"` (H) and
`"KoStacon/bp/generator/v2"` (vector bases). Fiat-Shamir challenges use
SHA-512 hash-to-scalar with domains `KoStacon/bp/{y,z,x,ipa,ipa-round}/v2`.
Round commitments `A`, `S`, `T1`, `T2`, final scalars `taux`, `mu`, `t_hat`,
IPA scalars `ip_a`, `ip_b`, and six `L`/`R` pairs are serialized. The canonical
proof size is `(9 + 2*6) * 32 = 672` bytes.

Validation checks proof well-formedness, generator-derived base points,
canonical scalars/points, the linear relation for `t_hat`, the binding of
`A`/`S`/`T1`/`T2`, and the inner-product argument. A proof is bound to the
commitment and transcript; a proof for a different commitment, value or
tampered byte fails. The suite uses property tests over random 64-bit values
and shifted/tampered commitments. It is not externally audited and there is no
batch verification or aggregation.

### 4.5 Fee proof

The public tier `t` selects `threshold(t) = MIN_FEE *
FEE_TIER_MULTIPLIERS[t]`. The fee commitment is `C_fee = fee*H + y_fee*G`.
The transaction carries a range proof for `C_fee - threshold(t)*H`, proving
`0 <= fee - threshold(t) < 2^64`. The verifier cannot learn the exact fee.
Validation requires `t <= 4`. The balance equation below is checked in the
group, so under the binding assumptions the declared fee must be the value
committed in `C_fee`.

### 4.6 Confidential coinbase

Each coinbase output has one commitment `C = subsidy*H + y*G`. A Schnorr proof
(`r = kG`, challenge `c = Hs("KoStacon/coinbase-proof/v2" || height ||
C || tx_pub_key || r)`, response `s = k + c*y`) proves knowledge of the
blinding of `C - subsidy*H`. The verifier checks `sG == rG + c(C -
subsidy*H)`. A proof cannot be replayed at another height, to another
commitment or with another transaction public key. The range proof additionally
bounds the output to 64 bits. `validate_coinbase` fixes `coinbase_height`,
disallows inputs/fee fields, and checks the subsidy for that height.

### 4.7 Key images and double-spend detection

`I = x * Hp(P)`. Consensus rules:

* a key image must be a valid non-identity Ristretto point;
* no duplicate key image within a transaction;
* no key image already in the active chain's spent set;
* no key image already in the mempool or earlier in the candidate block.

The chain and mempool checks are enforced by
`validate_regular_transaction` and `Mempool::add`; SQLite stores spent key
images atomically with the canonical chain. A reorg rebuilds chain state from
the new canonical chain and revalidates mempool candidates.

### 4.8 Hash domains and versioning

Consensus-visible chain domains are version 3: block hash `/v3`, header
encoding includes `pouw_root`, txid `/v3`, sighash `/v3`. Crypto primitive
domains (CLSAG, Bulletproofs, stealth, key image, coinbase proof, subaddress,
wallet derivation) remain `/v2` and are intentionally unchanged in v0.3.0 so
v0.2.0 BIP39 phrases restore to the same addresses; the changed transaction
and block versions prevent old chain artifacts entering a v0.3.0 chain. Merkle
domains and the H generator remain `/v1`. This split is deliberate and must be
kept in mind when reviewing "v3" claims.

## 5. Transaction validation

For a regular transaction at next inclusion height `h`:

1. Version is 3; coinbase fields are absent; `1..=16` inputs and outputs;
   `fee_tier <= 4`.
2. `tx_pub_key` is a canonical non-identity point.
3. For every output: stealth key is a valid non-identity point; commitment is
   non-identity; its Bulletproof verifies. Output values are thereby in
   `[0, 2^64)`.
4. A fee commitment exists and is non-identity; `C_fee - threshold*H` has a
   valid fee range proof.
5. For every input: ring size is `8..=16`, key image is a valid point, and is
   not spent in chain/mempool/earlier inputs. Every ring member resolves to an
   existing output with `unlock_height <= h`; ring members are unique.
6. Every input's CLSAG verifies over `sighash` with the resolved member
   stealth keys and commitments, the input's re-randomized commitment and key
   image.
7. Confidential balance: `sum(C_in) == sum(C_out) + C_fee` in the group.
8. The transaction was not already in the chain or earlier in the block/mempool.

A block additionally checks: version/height/parent link, timestamp >= parent
and <= local time + 120 s, expected difficulty under the active engine, the
engine's PoW/PoUW predicate, valid Merkle root, non-empty transaction list,
first transaction is coinbase, coinbase validity, no additional coinbase, and
validation of each regular transaction against the pre-block state with
intra-block key-image/txid tracking.

Validation errors are explicit (legacy version, ring size, key image, range
proof, fee proof, balance mismatch).

## 6. Consensus

### 6.1 ConsensusEngine trait

```rust
pub trait ConsensusEngine: Send + Sync {
    fn name(&self) -> &'static str;
    fn is_pouw(&self) -> bool { false }
    fn check_supported(&self) -> Result<(), CoreError> { Ok(()) }
    fn initial_difficulty_bits(&self) -> u32;
    fn expected_difficulty_bits(&self, parent_chain: &[BlockHeader]) -> u32;
    fn block_work(&self, difficulty_bits: u32) -> u128;
    fn verify_pow(&self, header: &BlockHeader) -> bool;
    fn mine(&self, header: &mut BlockHeader) -> Result<(), CoreError>;
}
```

`engine` is selected at node startup (`--consensus` / `consensus` config key).
`pow` requires the `pow` feature; `pouw` requires `pouw`. With `pouw` compiled,
`consensus = "pouw"` is required to use it when `pow` is also available; the
default requested name is `"pow"`. Compilation with only `pouw` uses PoUW for
that name. Unknown names and unavailable engines are explicit startup errors.
`engine.check_supported()` is called at open, validation, mining and genesis
checks. Both engines use the same block/transaction rules; a header made by one
engine fails the other's predicate.

### 6.2 SHA-256 PoW

`Sha256Pow` computes `H256("KoStacon/block-hash/v3" || encode_header(header))`
and requires `difficulty_bits` leading zero bits (big-endian bit order). It
requires `pouw_root == 0`. Mining increments `nonce` until the predicate holds.

### 6.3 PoUW matmul engine

`PouwEngine` (feature `pouw`) is a real consensus engine; the v0.2.0
`POUW_NOT_IMPLEMENTED` placeholder has been removed.

For header `h`, define static input
`S = version_le || height_le || prev_hash || merkle_root || timestamp_le ||
difficulty_bits_le` (i.e. every header field except nonce and `pouw_root`).

```text
seed = Blake3("KoStacon/pouw/v3/seed" || S || nonce_le)              (32 bytes)
A = derive_matrix(seed, "A")       // n x n, row-major, 32-bit LE chunks mod p
B = derive_matrix(seed, "B")       // domain "KoStacon/pouw/v3/matrix"
C = A * B mod p                    // p = 2^31 - 1
pouw_root = Blake3("KoStacon/pouw/v3/root" || seed || LE32(C_0..C_{n^2-1}))
target_hash = Blake3("KoStacon/pouw/v3/target" || encode_header(h_with_root))
```

Verification recomputes `A`, `B`, `C`, checks `pouw_root` equality, then
checks `difficulty_bits` leading zero bits of `target_hash`. Mining sets
`pouw_root = 0` while searching, tries nonce values, updates `pouw_root` and
tests the target. Both mining and verification use the same `matmul_mod`
kernel (schoolbook over GF(p), four products accumulated in `u64` then reduced
mod p), so a node validates with one matrix multiplication while a miner
performs one per nonce guess. There is no special hardware or verifiable delay
assumption; the work is a verifiable, memory-light delay function built from
matmul.

`POUW_MATRIX_DIM = 32`, so each attempt costs `32^3 = 32768` field
multiplications plus 2 × 1024 field elements of matrix generation and a
Blake3-based root. This is **not Pearl**: Pearl uses NTT-friendly fields and
different work/verification constructions; KoStacon's dev parameters are not
interchangeable with Pearl and the multiplication result is not used to train
or serve an ML model. The compute is "useful" only in the narrow sense of being
a deterministic arithmetic circuit whose output is checked by consensus. This
distinction is part of the audit scope.

### 6.4 Difficulty (LWMA)

For both engines, with parent chain headers `h_0..h_{n-1}`, target `T`,
window `W`, solvetimes `st_i = clamp(t_i - t_{i-1}, 1, 6T)`, weights `w_i = i`
for `i = 1..=min(n-1, W)`:

```text
D_i = 2^{bits_i} * cost_unit            (cost_unit = 1 for PoW, n^3 for PoUW)
next_D = T * (sum_i w_i * D_i / st_i) / (sum_i w_i)
next_bits = ceil(log2(next_D / cost_unit))
```

The result is clamped to the engine's min/max bits. Fewer than two parent
headers returns the engine's initial bits. `POUW_TARGET_BLOCK_TIME_SECS = 10`
and `POUW_LWMA_WINDOW = 10`; PoW uses 2 s and 20. Cost-aware retargeting means
a change of matrix dimension changes the work unit, not the target security
level. Cumulative work for fork choice is the sum of
`ConsensusEngine::block_work(difficulty_bits) = 2^bits` over the chain (capped
at 127 bits per block); the fixed per-engine cost unit is the same for every
block of that engine. Nodes with different engines do not share a network:
their block predicates differ even though the embedded genesis is common.

### 6.5 Fork choice, finality, and halt

All valid blocks (canonical and side branches) are kept. The best tip is the
greatest cumulative work; ties choose the lexicographically smaller hash. If
the best tip implies replacing `depth > FINALITY_DEPTH` active blocks, the node
does not switch, persists a `FinalityHaltRecord` (`reason`, candidate
`block_hash`, candidate `height`, `detected_at`), sets its in-memory halt and
rejects the block with a consensus error. While halted, block imports,
transaction submission and mining are refused. Health returns HTTP 503
(`status: "halted"`), readiness returns HTTP 503, and the
`kostacon_finality_halted` metric is 1. The halt is restored on the next
`NodeService::open`. Only `resetfinalityhalt` with confirmation phrase
`RESET_FINALITY_HALT` clears the persisted record and in-memory flag; the node
stays on its current active chain and does not automatically replay refused
blocks.

Reorgs of depth <= 12 are applied: candidate txs from disconnected blocks are
re-added to the mempool if valid against the new state.

## 7. Dandelion++

Configuration (`DandelionConfig`): enabled (default true), `stem_hops = 4`,
origin `fluff_probability_percent = 10`, `per_hop_fluff_probability_percent =
10` (p_fluff = 0.1), `epoch_secs = 600`, `epoch_blocks = 300`.

At each epoch rotation (time or observed active-height advancement) the node
redraws its stem peer set by shuffling current outbound peer ids with a
per-process random salt mixed with the epoch counter. Selection for an
origin/forward uses `h = LE64(txid[0..8]) XOR splitmix64(epoch ^ constant)`
over the candidate peer list, excluding the peer that delivered the stem. If
no peer remains, the transaction is fluffed. Stem/Dandelion messages count
hops. On receiving a stem a node validates/admits the transaction, then fluffs
with probability p_fluff or when `hops >= stem_hops`; fluff is broadcast to all
peers except the sender and is relayed at most once per txid per node. Local
origin fluffs with the origin probability. If no outbound peer exists the
transaction is fluffed. With Dandelion disabled all transactions fluff
immediately.

Epochs are bounded by the wall-clock timer and active height; `epoch_blocks =
0` disables height rotation. Logging is aggregate-only: peer counts, epoch,
stem/fluff counters, rejection and handshake counters; no IPs, txids or source
IDs are written by the network summary. `GetPeers`/`Peers` address gossip uses
the same peer caps.

### 7.1 Cover traffic

Feature `cover_traffic` (compile-time) plus `--cover-traffic`/config opt-in
(runtime; default off). With the feature, `NodeService::emit_cover_traffic`
builds a normal self-transfer of a fixed `1 KST` from mature wallet outputs to
the latest wallet address with the minimum fee. It leaves
`COVER_TRAFFIC_RESERVE = 0.1 KST` (10 × MIN_FEE) plus fee and amount
unspent, and skips when halted, unfunded or unable to build. The transaction is
fully consensus-valid and indistinguishable in form from a payment; it is not
a magic "dummy" type. Value returns to the wallet except the burned fee. A
background thread (if explicitly started by CLI) calls this once per
`cover_traffic_interval` (default 60 s). Without the compile-time feature the
method returns `None` and increments the skipped counter.

## 8. P2P v3

Each frame is a 4-byte big-endian payload length followed by UTF-8 JSON. Length
0, length > 64 MiB, unknown message types and malformed JSON are rejected before
dispatch. Handshake messages carry `protocol = 3`, `chain_id` (genesis hash),
height/tip, listen address and agent string; mismatched protocol or chain id
disconnects. Peer connection caps and per-IP outbound caps apply before
handshake completion.

Messages:

| Message | Direction / payload | Purpose |
|---------|---------------------|---------|
| `Version` | both; `VersionMessage` | Handshake |
| `GetHeaders{from_height, limit}` / `Headers{headers}` | both | Headers-first sync |
| `GetBlocks{from_height, limit}` / `Blocks{blocks}` | both | Fetch bodies after valid headers |
| `GetBlock{hash}` / `Block{block}` | both | Side-branch or unknown parent |
| `NewBlock{block}` | both | Announce new block |
| `StemTx{tx,hops}` | relay | Dandelion++ stem |
| `FluffTx{tx}` | relay | Diffusion |
| `NewTx{tx}` | accepted input alias | Legacy fluff alias; never emitted by v0.3.0 |
| `GetTxProof{txid}` / `TxProof{proof: Option<TxProof>}` | SPV | Inclusion proof |
| `GetPeers` / `Peers{addrs}` | both | Peer discovery |
| `Ping{nonce}` / `Pong{nonce}` | both | Liveness |

Header batches are validated for version, continuity, PoW/PoUW, expected
difficulty, timestamp and Merkle root before any body request. The node serves
`TxProof` only for confirmed active-chain transactions and answers `None` for
unknown/mempool-only txids. `GetTxProof` exposes the transaction and branch to
the requesting peer; SPV privacy limits are in `docs/THREAT_MODEL.md`.

## 9. Transport and network anonymity

`Transport` provides `bind`, `dial`, `name`, `supports_onion`. `TcpTransport`
(default) binds/dials TCP and rejects `.onion` hosts explicitly.
`TorTransport` (feature `tor`) binds a local TCP listener (intended to be
published as a Tor hidden service by the operator) and dials `.onion:port`
through an external local SOCKS5 proxy (RFC 1928, no-auth, domain-name
`CONNECT`), while clearnet peers still use direct TCP. `.onion` validation
accepts 56 lowercase base32 (v3) characters plus `.onion`. Tor proxies are not
embedded; arti/system Tor can provide the local SOCKS5 endpoint. Tor protects
peer IP addresses and link metadata from other peers but does not hide the
fact or timing of local RPC/transactions, and a global passive Tor observer or
correlation of traffic volumes remains out of scope.

## 10. SPV

`SPVClient` stores accepted headers only. It validates the genesis under the
engine, handshakes with a full node, requests headers in batches, and checks
each new header as described in §6/§4 and the structural header rules. It
fetches `TxProof` for a txid, verifies txid, block hash/height against the
accepted header, Merkle root and branch, then validates the transaction without
the UTXO set:

* coinbase: full coinbase validation for the height;
* regular: version, shape, fee tier bound, transaction public key, non-identity
  commitments/stealth keys/key images, unique key images, output and fee
  Bulletproofs, and `sum(C_in) = sum(C_out) + C_fee`.

It explicitly **does not** verify CLSAG signatures or that ring members exist
and are mature (those require the full chain state/UTXO set), does not detect
cross-transaction key-image reuse, does not verify coinbase equality for other
transactions beyond each coinbase's own subsidy proof when that tx is supplied,
does not follow forks, and does not hide which txids it requests. View scanning
uses the wallet's view secret and accepts an output only if the decrypted
opening matches the commitment and the output range proof verifies. SPV clients
should be treated as having weaker guarantees than full nodes.

## 11. Storage schema v3

SQLite (`journal_mode=WAL`, foreign keys on, synchronous normal):

* `blocks(hash TEXT PK, height, parent_hash, data BLOB, pouw_root BLOB NOT
  NULL 32 bytes)`
* `transactions(block_hash, tx_index, txid, data BLOB, PK(block_hash,
  tx_index))`
* `canonical(height INTEGER PK, hash TEXT)`
* `outputs(txid, idx, stealth_pub, commitment, height, coinbase, unlock_height,
  enc_amount, range_proof, PK(txid, idx))`
* `key_images(key_image BLOB PK, txid)`
* `finality_halt(id CHECK id=1, reason, block_hash, height, detected_at)`
* `meta(key TEXT PK, value)`

Indexes include `idx_blocks_pouw` (partial index on non-zero POW root),
`idx_outputs_unlock_height(unlock_height, height)`,
`idx_outputs_height_unlock(height, unlock_height)`, plus lookup indexes.
Canonical updates occur in one SQLite transaction. Decoy selection reads the
outputs of the active chain; the indexes support the height/unlock pool and
the deterministic candidate set. The RNG draw itself is not persisted: given
the chain and wallet RNG, a selection is reproducible only at the level of the
candidate set/weight function, not as a stored random tape.

`open` rejects schema v1 and requires explicit `migrate_v2_to_v3` for schema v2.
Migration archives v2 chain tables as `<table>_v2_archive`, creates fresh v3
tables and `finality_halt`, preserves operator meta keys, archives any v2 halt
record, removes chain identity/tip keys so the node resyncs from the v3
genesis, and records `schema_migrated_from = "2"`. It never silently reinterprets
v2 chain rows. See `docs/MIGRATION.md`.

`check_integrity` verifies SQLite's `PRAGMA integrity_check`, stored block
hash/height/parent/`pouw_root` consistency with decoded headers, canonical
rows, outputs/key images against the chain, commitments, range proofs and
stored key-image uniqueness. It reports errors rather than repairing data.

## 12. Wallet

### 12.1 Key derivation and BIP39

Wallet seeds are 256 bits. BIP39 English 24-word mnemonics and optional
passphrases produce the seed; `Wallet::from_mnemonic` and
`Wallet::from_mnemonic_at(phrase, passphrase, start_height)` restore the
deterministic keys. Key-derived domains are `/v2` (unchanged from v0.2.0):

```text
(a_i, b_i) = (Hs("KoStacon/wallet/v2" || "view" || seed || i || counter),
              Hs("KoStacon/wallet/v2" || "spend" || seed || i || counter))
```

Index 0 is the main address; index `i > 0` is subaddress `(major=0, minor=i)`.
`next_index` records the number of allocated addresses. Restores start at
index 1, so subaddresses allocated before a restore must be re-allocated (the
phrase always reproduces them); `restore_height` skips blocks below the stated
birth height when scanning. With no passphrase, restoration is deterministic
for the same phrase. The restore height is persisted in the wallet payload.

### 12.2 File format and encryption

Wallet file v3: JSON envelope with `version=3`, `cipher="aes-256-gcm"`,
`kdf="argon2id"`, `argon2 {m_cost_kib, t_cost, p_cost}`, random salt (16
bytes) and nonce (12 bytes), and hex ciphertext of the serialized wallet
payload. Defaults: `m = 65_536 KiB`, `t = 3`, `p = 4`; parameters are bounded
(p 1..=16, t 1..=64, m >= 8p, m <= 1 GiB) and password must be non-empty.
Legacy v2 PBKDF2-HMAC-SHA512 envelopes are decryptable for migration and are
re-encrypted with Argon2id by the node. Plaintext v3 is allowed only through
the library `save` path and the daemon's explicit `--no-encryption`; it emits a
warning. v1 files are rejected with migration instructions. Saving writes the
file directly (no atomic rename yet), so a crash during save can corrupt it;
the BIP39 phrase is the recovery root.

### 12.3 Scanning, balance, history, exports

`scan_block(s)` recovers owned outputs across all allocated addresses, reports
amounts, blindings, spend keys, commitments, heights, coinbase flags, unlock
heights and spent status. `scan_blocks_from` skips blocks below the birth
height. Balance separates `total`, `available` (spendable at next height),
`immature` and `spent`. History is one record per owned output, exportable as
CSV or pretty JSON for the owner. CSV columns:
`txid,output_index,address_index,kind,amount_atomic,amount_kst,height,unlock_height,spent,key_image`.
Wallet export/import is an Argon2id + AES-256-GCM backup envelope of the whole
payload; export requires a non-empty backup password, import authenticates
before replacing the embedded wallet. `getseed` discloses seed/mnemonic only
after proving the node wallet password (constant-time comparison) or, for
plaintext dev wallets, the explicit `SHOW_SEED` confirmation; it is an admin
method.

### 12.4 Transaction construction

The wallet selects mature inputs largest-first up to 16, needs `amount + fee`,
creates a fresh `r`, randomly orders recipient and change outputs (change to
index 0), and uses the gamma decoy selector. Every real input of the
transaction is in the decoy exclusion set. Each input gets a fresh re-randomized
commitment, a ring of `ring_size` (default 8) from current chain outputs with
unlock height <= next height and age >= 10 blocks, and a CLSAG signature. Fee
is hidden in a commitment with tier range proof. Change is output index 0's
address (not revealed on chain). Output ordering is randomized.

### 12.5 RPC methods

RPC API v3 exposes chain, mempool, wallet, diagnostic, finality and network
methods. See [`docs/RPC.md`](RPC.md) for exact parameters and shapes. Methods
that touch secrets or irreversible state are in `ADMIN_METHODS`:
`exportwallet`, `importwallet`, `getseed`, `resetfinalityhalt`, `encryptwallet`,
`restorewallet`, `setringsize`. Chain methods never return plaintext amounts,
addresses or keys; `/metrics` has no balance/address/key series.

## 13. Versioning and compatibility

v0.3.0 is not wire- or chain-compatible with v0.2.0:

* block version 3, header field `pouw_root`, `/v3` block/tx/sighash/txid
  domains, new embedded genesis;
* P2P protocol 3; v2 peers are rejected at handshake;
* RPC API 3; v2 is rejected with HTTP 400 / JSON-RPC `-32600`;
* storage schema 3; v2 opens only through explicit archival migration;
* wallet file v3 for new/rewritten wallets; v2 encrypted envelopes are readable
  and upgraded, plaintext v2 payloads load and upgrade on save;
* cryptographic primitive domains remain `/v2` as described in §4.8, and
  BIP39 seed derivation/addresses are unchanged so v0.2.0 phrases restore
  their deterministic addresses.

See `docs/MIGRATION.md` for the operator procedure.
