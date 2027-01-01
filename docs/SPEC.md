# KoStacon v0.7.0 — Protocol Specification

Status: **v0.7.0 testnet release ("Audit & Stabilization Release")**, for a
development/test network only. This document describes what the code implements
as of v0.7.0: v0.6.0 wire/policy features are carried forward unchanged, and
v0.7.0 adds internal-review fixes, audit/freeze/process documents and testnet
operator software. It is **not** an independent security audit (no external
audit has been commissioned) and does not claim compatibility with Monero,
Pearl or any other chain. The protocol surface is frozen for v0.7.x; see
[PROTOCOL_FREEZE.md](PROTOCOL_FREEZE.md).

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
  v0.7.0 keeps those transaction, block and P2P wire formats (version 3) while
  the human protocol version is `0.7.0`; see §13.

## 2. Parameters

| Parameter | Value in v0.7.0 | Notes |
|-----------|-----------------|-------|
| Curve / group | Ristretto255 | `curve25519-dalek 4.1.3` |
| Atomic units per KST | `10^8` | Display only |
| Transaction version | `3` | `TX_VERSION`; unchanged from v0.3.0–v0.5.x |
| Block header version | `3` | `BLOCK_VERSION` |
| Protocol version (human) | `"0.7.0"` | `PROTOCOL_VERSION`; wire-compatible with v0.5.x |
| P2P wire version | `3` | `P2P_PROTOCOL_VERSION`; v2 peers are rejected |
| RPC API version | `4` | `RPC_API_VERSION`; `SUPPORTED_API_VERSIONS = [4, 3]` |
| Storage schema | `"4"` | `SCHEMA_VERSION` |
| Ring size | consensus `8..=32`; wallet default `16`; offered presets `[8, 16, 32]` | Carried per input by `TxInput::ring.len()`; see §4.3/§12.4 |
| Bulletproof range | `[0, 2^64)` | `RANGE_BITS = 64` |
| Max inputs / outputs | `16` / `16` | Per transaction |
| Max transactions / block | `256` | Including coinbase |
| Output unlock | `h + 10` for every output | `COINBASE_MATURITY = 10` |
| Decoy minimum age | `>= 10` blocks | `DECOY_MIN_AGE_BLOCKS = 10` |
| Decoy policy | Wallet-calibrated gamma; defaults `k = 19.28`, `theta = 1.0` | Calibration needs at least 256 mature outputs in the window (§12.4) |
| Decoy temporal window | `max(10, next_height/10) + jitter`, jitter `0..=32` | Wallet policy; unbounded fallback if the window lacks decoys |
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

v0.7.0 does not add a transaction version or any transaction field. The ring
size is not a separate field: it is the length of each input's `ring` vector,
so a wallet may choose any consensus-valid size (8..=32) without a format
change. Transaction version 3 and all encodings above are carried forward from
v0.5.x.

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
The `TxProof` format is unchanged in v0.7.0. SPV clients now also verify the
output and fee Bulletproofs and the Pedersen commitment balance equation
(§10); the proof gains no new field.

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

Consensus accepts ring sizes `8..=32`; the crypto module accepts `2..=32` so
primitive tests can cover small rings. The ring size is per input and is the
length of `TxInput::ring`; wallets default to 16 and may use any size in
`8..=32`. `I` is deterministic in `(x, P)` and is
independent of the ring, ring index and `C_in`; key-image reuse is therefore
linkable. The wallet's fresh commitment `delta` must be non-zero in practice so
`D` is not the identity (the signer rejects identity `D`).

The implementation has been manually checked against the published CLSAG
equations and exercised by property tests but has **not** been independently
audited. The single-proof verifier is unchanged in v0.7.0; a parallel batch
fan-out (§4.9) invokes this same verifier once per proof. It is **not**
randomized algebraic batching.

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
and shifted/tampered commitments. It is not externally audited. v0.6.0 added
parallel batch verification of independent proofs (§4.9), carried unchanged
through v0.7.0; there is still no proof aggregation, range-proof aggregation or
multi-scalar batching; each proof remains a 672-byte single-value proof and
the transaction format is unchanged.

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
wallet derivation) remain `/v2` and are intentionally unchanged since v0.2.0 so
v0.2.0 BIP39 phrases restore to the same addresses; the changed transaction
and block versions prevent old chain artifacts entering a v0.3.0 chain. Merkle
domains and the H generator remain `/v1`. This split is deliberate and must be
kept in mind when reviewing "v3" claims. v0.7.0 does not change any of these
domains or the embedded genesis.

### 4.9 Parallel batch verification (v0.7.0)

`kostacon-crypto/src/batch.rs` adds `BatchVerifier`, `ClsagBatchVerifier`,
`RangeBatchVerifier`, `verify_clsag_batch`, `verify_range_batch`, and the
`ClsagBatchItem`/`RangeBatchItem` task types. "Batch" here means **parallel
fan-out of independent verifications**, not a new algebraic verification
equation:

* every item is checked by the same single-proof verifier used before
  (`ring::verify` for CLSAG, `BulletproofRangeProof::verify` for range
  proofs), so an item can only pass if it would pass on its own;
* for two or more items, work is split into contiguous chunks across
  `std::thread::scope` workers (at most the available CPU parallelism); one or
  zero items run sequentially;
* a batch is accepted if and only if every independent verification accepts;
  an empty batch is accepted;
* failures are reported deterministically as `BatchVerifyError::Item { index,
  error }` for the **lowest failing index**, matching a sequential scan;
* if a worker thread panics, its chunk produces a failure at the chunk's base
  index with `CryptoError::Internal("verification worker panicked")`; a worker
  panic is never interpreted as success.

Consensus validation uses these helpers: all output Bulletproofs plus the fee
proof form one range batch, and all input CLSAG signatures form one CLSAG
batch (`kostacon-core/src/validation.rs`). SPV transaction validation and
wallet view scanning use the range batch as well. There is **no** randomized
multi-scalar batching, and **no** range-proof aggregation; the transaction and
`TxProof` formats do not change.

## 5. Transaction validation

For a regular transaction at next inclusion height `h`:

1. Version is 3; coinbase fields are absent; `1..=16` inputs and outputs;
   `fee_tier <= 4`.
2. `tx_pub_key` is a canonical non-identity point.
3. For every output: stealth key is a valid non-identity point; commitment is
   non-identity. The output Bulletproofs and the fee proof below are verified
   together in one parallel range batch (§4.9); every proof must individually
   verify. Output values are thereby in `[0, 2^64)`.
4. A fee commitment exists and is non-identity; `C_fee - threshold*H` has a
   valid fee range proof (included in the same range batch).
5. For every input: ring size is `8..=32` (the length of `input.ring`), key
   image is a valid point, and is
   not spent in chain/mempool/earlier inputs. Every ring member resolves to an
   existing output with `unlock_height <= h`; ring members are unique.
6. Every input's CLSAG is collected and the signatures are verified in one
   parallel CLSAG batch (§4.9); each signature must individually verify over
   `sighash` with the resolved member stealth keys and commitments, the input's
   re-randomized commitment and key image. A failure reports the lowest
   failing input/signature index.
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

Consensus does not apply the wallet's decoy-selection policy. It requires only
that each ring member exist, be unlocked at the inclusion height and be unique
within the input, and that the ring size is in `8..=32`. A member's age, gamma
weight or temporal window is a wallet-side privacy choice (§12.4).

### 5.1 Mempool policy and persistence (v0.7.0)

Mempool rules live in `kostacon-core/src/mempool.rs` and are **node policy, not
consensus**: a miner may include any independently valid transaction. Default
`MempoolConfig` values are `max_txs = 1024`, `max_bytes = 16 MiB` and
`ttl_secs = 3600`. Entries are ordered by fee tier descending and then earlier
arrival (`received_at`, `seq`) first. When the pool is full, the worst-priority
entry is evicted only for a transaction with a strictly higher fee tier;
equal-tier transactions cannot displace each other. Expiry is pruned lazily on
insertion and explicitly through `Mempool::prune_expired`; snapshot restore
applies the TTL immediately (below).

**Replace-By-Fee (RBF).** RBF is a mempool policy, not a new transaction type
or a consensus rule. When a submitted transaction conflicts with pending
transactions on key images, it is accepted as a replacement only if:

* it conflicts with exactly one pending transaction, and
* its key-image input set is identical to that transaction's key-image set, and
* its public `fee_tier` is strictly higher than the old transaction's tier.

The exact fee is hidden in `fee_commitment`, so the public fee tier is the only
sound ordering signal available to the node. A transaction with a higher actual
fee but the same (or lower) tier cannot replace; a lower-tier transaction with
a higher actual fee cannot replace either. This is the RBF fee-tier limitation.
The replacement is validated against chain state and all other mempool entries
(excluding the old transaction). Only after validation succeeds is the old
entry removed, the old-txid to new-txid mapping recorded in `replaced_by`, and
the replacement counter incremented. A failed replacement leaves the original
entry intact. `replaced_by` and the counter are carried in the mempool snapshot;
consensus remains unaware of RBF, so whichever conflicting transaction is mined
first wins.

**Persistence.** Schema v4 adds the `mempool` table (§11). The node saves a
versioned `MempoolSnapshot` (`MEMPOOL_SNAPSHOT_VERSION = 1`) after successful
admission and after an active-chain change rebuilds the mempool. At
`NodeService::open` the snapshot is restored with
`Mempool::restore_snapshot_at`: entries are checked against the current chain
state and `next_height`, and transactions that are expired (TTL counted from
the original `received_at`), already mined, now invalid or conflicting are
dropped. Surviving entries keep their original arrival time and sequence
number, and counters/`replaced_by` are retained. A missing snapshot yields an
empty pool; a corrupt, unparseable or unsupported-version snapshot is ignored
and the node opens with an empty pool while the chain remains intact. Persistence is best effort: a failed
snapshot write is logged and does not block admission. The library also offers
`Mempool::save_to_path`/`load_from_path` (atomic temp-file + rename) for
standalone tools; the node uses the storage trait (`save_mempool_snapshot`,
`load_mempool_snapshot`).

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

Cover traffic is optional and opt-in. The `cover_traffic` Cargo feature is a
real compile-time gate (in `crates/kostacon-node/src/service.rs` and `main.rs`),
and `--cover-traffic`/`cover_traffic = true` is a separate runtime opt-in
(default off). With both, `NodeService::emit_cover_traffic` builds a normal
self-transfer from mature wallet outputs to the wallet's latest/default address
with the minimum fee. The moved value defaults to
`COVER_TRAFFIC_AMOUNT = 100_000_000` atomic (1 KST) and is configurable per
process in atomic units through `--cover-traffic-amount-atomic <N>` / config
`cover_traffic_amount_atomic` / `NodeService::set_cover_traffic_amount`; a value
of 0 makes every tick skip. It emits only when spendable balance is at least
`COVER_TRAFFIC_RESERVE` (10 × `MIN_FEE` = 0.1 KST) plus the fee plus the
configured amount, so the reserve is preserved; it skips (returns `None`,
increments the skipped counter) when halted, unfunded, without an address, or
when transaction construction fails (for example too few mature decoys).

The transaction is a real consensus transaction with version 3, an ordinary
ring/CLSAG, Bulletproofs and Dandelion++ relay. It is **not a new transaction
type** and carries no cover-specific marker or metadata; value returns to the
wallet except the burned fee. A background thread started by the CLI calls it
once per `cover_traffic_interval` (default 60 s;
`--cover-traffic-interval` / config `cover_traffic_interval_secs`). Requesting
runtime cover traffic in a binary built without the feature is a startup error;
without the feature the emitter method itself returns `None` and increments the
skipped counter.

## 8. P2P v3

Each frame is a 4-byte big-endian payload length followed by UTF-8 JSON. Length
0, length > 64 MiB, unknown message types and malformed JSON are rejected before
dispatch. Handshake messages carry `protocol = 3`, `chain_id` (genesis hash),
height/tip, listen address and agent string; mismatched protocol or chain id
disconnects. `PROTOCOL_VERSION` is the human string `"0.7.0"`, but the numeric
`protocol` field remains 3 and the handshake checks protocol and chain id, not
the human version string; v0.5.x peers therefore remain wire-compatible. Peer
connection caps and per-IP outbound caps apply before handshake completion.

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
| `NewTx{tx}` | accepted input alias | Legacy fluff alias; never emitted by v0.7.0 |
| `GetTxProof{txid}` / `TxProof{proof: Option<TxProof>}` | SPV | Inclusion proof |
| `GetPeers` / `Peers{addrs}` | both | Peer discovery |
| `Ping{nonce}` / `Pong{nonce}` | both | Liveness |

Header batches are validated for version, continuity, PoW/PoUW, expected
difficulty, timestamp and Merkle root before any body request. The node serves
`TxProof` only for confirmed active-chain transactions and answers `None` for
unknown/mempool-only txids. `GetTxProof` exposes the transaction and branch to
the requesting peer; SPV privacy limits are in `docs/THREAT_MODEL.md`.

### 8.1 Peer reputation, bans and P2P rate limiting (v0.7.0)

`kostacon-net/src/scoring.rs` adds a per-address `PeerScoring` table. A newly
seen address starts at 100, the score is capped at 200, a valid protocol
message adds 1, a handshake failure subtracts 10, and a rate-limit excess
subtracts 25. The network loop records valid messages, handshake failures and
rate-limit events. A score at or below 0 triggers a ban for `BAN_SECS = 3600`
seconds; banned peers earn no reputation while banned. An explicit ban sets the
score to at most -25 and `banned_until` to now + `max(seconds, 1)`.

The table is consulted before a new inbound connection consumes a slot: a
connection from a banned address is dropped. Already-open connections are not
forcibly closed by the ban call. Each connection also has a token-bucket rate
limiter (`RateLimitConfig`, default 200 messages/second with a burst of 400);
exhausting it counts the message, records a rate-limit event and closes that
connection. These are local peer policies and do not change the v3 wire format.
Reputation records are persisted in schema v4 (`peer_scores`, §11), written on
explicit bans and peer disconnects, and loaded into the network when the
service attaches its network handle at startup. `getpeerscores` and `banpeer`
expose and control the
table over RPC (`docs/RPC.md`).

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

`SPVClient` (`kostacon-spv/src/lib.rs`) stores accepted headers only. It
validates the genesis under the engine, handshakes with a full node, requests
headers in batches, and checks each new header as described in §6/§4 and the
structural header rules. v0.7.0 pipelines header requests: while the current
batch is being validated the next `GetHeaders` request is already on the wire
when the peer's advertised height covers it, hiding one round trip per batch;
TCP's ordered responses keep request/response association unambiguous. It
fetches `TxProof` for a txid, verifies txid, block hash/height against the
accepted header, Merkle root and branch, then validates the transaction without
the UTXO set:

* coinbase: full coinbase validation for the height;
* regular: version, shape, fee tier bound, transaction public key, non-identity
  commitments/stealth keys/key images, unique key images, ring size `8..=32`,
  output and fee Bulletproofs (all checked in one parallel range batch with
  per-proof semantics, §4.9), and `sum(C_in) = sum(C_out) + C_fee`.

It explicitly **does not** verify CLSAG signatures or that ring members exist
and are mature (those require the full chain state/UTXO set), does not detect
cross-transaction key-image reuse, does not verify coinbase equality for other
transactions beyond each coinbase's own subsidy proof when that tx is supplied,
does not follow forks, and does not hide which txids it requests. View scanning
uses the wallet's view secret and accepts an output only if the decrypted
(amount, blinding) Pedersen opening matches the commitment and the output range
proof verifies. View
scanning checks candidate output range proofs in a parallel batch and falls
back to per-candidate checks if the batch reports a failure, so a valid output
is not dropped merely because another candidate is invalid.

`TxProof` keeps its v0.3.0 format. `SPVClient` caches verified proofs by txid
under `(block_height, block_hash, merkle_root)`; a repeated tuple whose
transaction still hashes to the requested txid is accepted from the cache, while
a different height/hash/root or a txid mismatch is re-checked or rejected.
`verify_tx_proofs_batch` checks proofs sequentially and reports the first
failing index. SPV clients should be treated as having weaker guarantees than
full nodes.

## 11. Storage schema v4

SQLite (`journal_mode=WAL`, foreign keys on, synchronous normal). Schema 4 is
additive over schema 3: the chain tables are unchanged and v0.6.0 introduced
the `mempool`, `peer_scores` and `schema_migrations` tables
(`crates/kostacon-storage/src/lib.rs`, `SCHEMA_VERSION = "4"`), unchanged in
v0.7.0. v0.7.0 hardens the schema-4 persistence paths (mempool snapshot
version rejection, bounded RBF history and JSON-safe RBF map encoding) without
changing the schema version or table layout.

Chain tables (unchanged from schema 3):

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

v0.6.0 schema-4 additions (unchanged in v0.7.0):

| Table | Columns | Purpose |
|-------|---------|---------|
| `mempool` | `txid TEXT PK, fee_tier INTEGER, received_at INTEGER, seq INTEGER, bytes INTEGER, data BLOB` | One row per persisted pending transaction; `data` is the serialized transaction. Snapshot counters and the RBF old-to-new txid map live in the `meta` key `mempool_snapshot_meta`. |
| `peer_scores` | `addr TEXT PK, score INTEGER, events INTEGER, banned_until INTEGER, updated_at INTEGER` | Persisted peer reputation and ban expiry (§8.1). |
| `schema_migrations` | `version INTEGER PK, applied_at INTEGER, note TEXT` | Audit log of applied storage migrations. |

Indexes include `idx_blocks_pouw` (partial index on non-zero POW root),
`idx_outputs_unlock_height(unlock_height, height)`,
`idx_outputs_height_unlock(height, unlock_height)`, plus lookup indexes.
Canonical updates occur in one SQLite transaction. Decoy selection is
wallet-driven (§12.4): the storage indexes support the height/unlock pool and
the candidate set exposed to the wallet; the wallet's random draw and jitter
are not persisted as a random tape.

`open` opens schema `"4"` databases (an empty new file is initialized as
schema 4). Existing schema `"3"` databases (written by v0.3.0–v0.5.x) are
refused with an instruction to run the in-place `migrate_v3_to_v4` (daemon
`--migrate-storage`); schema `"2"` is refused and requires explicit
`migrate_v2_to_v3`; schema `"1"` and unknown schemas are rejected. `open` never
silently upgrades or reinterprets data.

* `migrate_v3_to_v4` is additive and runs in one SQLite transaction: it creates
  the three new tables, leaves `blocks`, `transactions`, `canonical`,
  `outputs`, `key_images`, `finality_halt` and ordinary operator `meta` keys
  untouched, sets `schema_version = "4"` and `schema_migrated_from = "3"`, and
  records a `schema_migrations` row for version 4. The chain keeps its tip and
  needs no resync.
* `migrate_v2_to_v3` retains its archival behavior but now creates the full
  schema-4 table set in one transaction: v2 chain tables are renamed to
  `<table>_v2_archive`, a v2 halt record is preserved under
  `finality_halt_v2_archive`, operator meta keys are preserved, chain
  identity/tip keys are cleared, `schema_version = "4"` and
  `schema_migrated_from = "2"` are recorded, and the node resyncs from the v3
  genesis. It never silently reinterprets v2 chain rows.

Command lines, backup, idempotence and rollback are documented in
[`docs/MIGRATION.md`](MIGRATION.md).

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

v0.6.0 added one-time subaddress helpers, unchanged in v0.7.0:
`Wallet::allocate_one_time_subaddress`
returns and allocates the next index at or above 1, `one_time_subaddress_at`
resolves an already allocated index, and `is_one_time_subaddress` reports index
membership. Each index has its own independently derived view and spend key
pair (`i` in the derivation above), so distinct one-time subaddresses share no
on-chain linkable view/spend public key or tag; reusing one address is what
links payments. Restore rules are unchanged.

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
the BIP39 phrase is the recovery root. v0.7.0 does not change the wallet file
format; v0.5.x v3 wallet files open unchanged.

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

v0.6.0 added `scan_blocks_parallel` (contiguous chunks scanned across
`std::thread::scope` workers and merged in block order), `WalletScanState` with
`scan_incremental`/`scan_incremental_parallel` (only blocks above
`last_height`, de-duplicated by outpoint), and a per-scan cache of derived
view/spend keys and addresses (`CachedScanKeys`). The cache is rebuilt for a
scan and never persists secret material; parallel and incremental scans return
the same outputs as a full sequential scan.

### 12.4 Transaction construction

The wallet selects mature inputs largest-first up to 16, needs `amount + fee`,
creates a fresh `r`, randomly orders recipient and change outputs (change to
index 0), and attaches a ring to each input. Every real input of the
transaction is in the decoy exclusion set. Each input gets a fresh
re-randomized commitment, a ring of `ring_size` members from current chain
outputs with unlock height <= next height and age >= 10 blocks, and a CLSAG
signature. Fee is hidden in a commitment with a tier range proof. Change is
output index 0's address (not revealed on chain). Output ordering is
randomized.

**Ring size.** New wallets default to 16 (`DEFAULT_RING_SIZE`), and wallets
offer the presets `SUPPORTED_RING_SIZES = [8, 16, 32]`; the consensus and
wallet range is `8..=32`, and the chosen size is carried implicitly by
`TxInput::ring.len()`. A wallet file stores its ring size, so wallets created
by v0.5.x load their persisted value (typically 8); files without the field use
16. The RPC `setringsize` changes the ring size for new transactions in the
current process. If the chain has fewer mature
decoys than the requested ring needs, the wallet reduces the ring to the
largest it can fill (`mature_non_real + 1`, clamped to `8..=32`) and only
errors when fewer than 8 members can be formed. The wallet never degrades below
the consensus minimum of 8.

**Decoy policy.** Decoy selection is wallet-side
(`kostacon-wallet/src/decoy.rs`); consensus checks only that ring members
exist, are mature/unlocked and are unique (§5). For each input (each ring) the
wallet draws a fresh jitter and sets the temporal cap to
`max_age = max(10, next_height / 10) + jitter`, using integer division and a
jitter drawn uniformly from `0..=32` (`DECOY_WINDOW_JITTER_BLOCKS`). It calibrates a gamma policy from the mature
output-age distribution inside that window by the method of moments. The
static defaults `k = 19.28`, `theta = 1.0` apply when fewer than
`DECOY_CALIBRATION_MIN_OUTPUTS = 256` such outputs exist or the fit is
degenerate; otherwise `k` is clamped to `1.5..=64` and `theta` is floored at
0.05. Candidates are grouped into age buckets. The wallet draws an age with
probability proportional to the calibrated gamma density over the non-empty
eligible ages in the window, then draws one output uniformly from that age
bucket, without replacement. If the window lacks enough decoys for the
requested ring, the wallet retries with the same calibrated `k`/`theta` and
**no upper age cap** (unbounded fallback); if that still lacks decoys, it
fails. Decoys are always at least `DECOY_MIN_AGE_BLOCKS = 10` blocks old and no
real input is ever selected as a decoy. This policy is not enforced by
consensus and no random draw is persisted.

### 12.5 RPC methods

RPC API v4 (current) exposes chain, mempool, wallet, diagnostic, finality,
network, watch-only and peer-management methods. Requests declaring API version
3 are also accepted (`SUPPORTED_API_VERSIONS = [4, 3]`). See
[`docs/RPC.md`](RPC.md) for exact parameters and shapes. New in v0.6.0 (API v4,
unchanged in v0.7.0): `createwatchwallet`, `watchonlyaddaddress`,
`watchonlyoutputs`, `watchonlybalance`, `watchonlysend`, `getpeerscores` and
`banpeer`. Methods that touch secrets or irreversible state are in
`ADMIN_METHODS`: `exportwallet`, `importwallet`, `getseed`,
`resetfinalityhalt`, `encryptwallet`, `restorewallet`, `setringsize`,
`createwatchwallet`, `banpeer` and, as of the v0.7.0 RPC hardening fix
(AUD-005), the wallet-read/chain-info methods (`getinfo`,
`getblockchaininfo`, `getbalance`, `getwalletinfo`, `getwalletoutputs`,
`gethistory`, `getsubaddresses`, `getaddresses`, `watchonlybalance`,
`watchonlyoutputs`; full list in `ADMIN_METHODS` and `docs/RPC.md`). v0.7.0 also caps JSON-RPC
batches at `MAX_BATCH_ITEMS = 64` with per-item rate-limit charging, caps
concurrent connections at `MAX_CONCURRENT_CONNECTIONS = 64`, enforces absolute
request/TLS read deadlines (HTTP 408 on request timeout), and adds SPV bindings
for future timestamps and duplicate ring members. No RPC method name, request
shape or error code was removed. Chain methods never return plaintext amounts,
addresses or keys; `/metrics` has no balance/address/key series. RBF is
exercised through ordinary `sendrawtransaction` admission, not a separate RPC
method.

### 12.6 Watch-only wallets (v0.7.0)

`kostacon-wallet/src/watch_only.rs` implements `WatchOnlyWallet`: a view secret
plus one or more public addresses, and never a spend key. Addresses must match
the supplied view key (`address.ecdh_view_pub() == a*G`); because the built-in
wallet derives an independent view secret per address index, subaddresses
generally need their own view key. Scanning performs ECDH recovery and accepts
an output only when the recovered `(amount, blinding)` opens the Pedersen
commitment and the output's Bulletproof verifies. A watch-only wallet cannot
compute key images or CLSAG signatures; `try_spend` is a hard error, not a
stub.

The node holds at most one watch-only wallet in memory
(`NodeService.watch_only`). `createwatchwallet` replaces any previous one,
`watchonlyaddaddress` extends it with another address and view key, and a
restart clears it; it is not persisted. Spend status is unknown without key
images, so recognised outputs report `spent: null`, the reported `spent`
balance is 0, and every recognised output is counted (maturity is taken from
`height + COINBASE_MATURITY`). These are owner surfaces; the RPC details and
refusal behavior are in [`docs/RPC.md`](RPC.md).

### 12.7 Hardware wallets (planned, not implemented in v0.7.0)

v0.7.0 ships **no** `HardwareSigner` implementation, hardware transport or
device signing app; no hardware-wallet claim is made by this testnet release.
The proposed transport-independent `HardwareSigner` interface (`device_info`,
`export_public_address`, `sign_clsag`, optional `prove_range`), its security
boundary and test plan are described in
[`docs/HARDWARE_WALLET.md`](HARDWARE_WALLET.md). That document is design-only: a
future `HardwareWallet` adapter would replace only the software signing step
and produce byte-identical transactions, so no consensus, P2P, RPC, storage or
wallet-file change is implied by the plan.

## 13. Versioning and compatibility

v0.7.0 is **wire-compatible with v0.5.x and v0.6.x** for chains, blocks and
transactions; it is not compatible with v0.2.0 or earlier (v0.3.0 introduced
the current v3 chain format). Transaction version 3, block version 3, the
`pouw_root` header field, the `/v3` block/tx/sighash/txid domains, the embedded
genesis and the `/v2` crypto primitive domains are unchanged. The v0.7.x
protocol surface is frozen under [PROTOCOL_FREEZE.md](PROTOCOL_FREEZE.md);
changes require an explicit hard fork and a CHANGELOG entry.

* **P2P:** protocol 3; v2 peers are rejected at handshake, while v0.5.x and
  v0.6.x peers (also protocol 3, same chain id) remain compatible.
  `PROTOCOL_VERSION` is the human string `"0.7.0"` and is not part of the
  handshake decision. v0.7.0 also hardens frame handling: readers reserve only
  received bytes and release large buffers after decode, and
  `VersionMessage::listen_addr` is bounded to 128 bytes with syntax-only
  validation (IP literal, v3 onion or DNS hostname, never resolved). Gossip
  accepts only IP literals and valid v3 `.onion` addresses; hostnames are
  allowed only for operator seeds and syntactically valid listen
  announcements.
* **RPC:** API 4 is current; requests declaring API 3 are accepted. Versions 1
  and 2 are rejected with HTTP 400 (header) or JSON-RPC `-32600` (body). A
  v0.5.x server implements only API 3, so clients that need to talk to older
  nodes should declare 3 or omit the version there.
* **Storage:** schema 4. A schema-3 database from v0.3.0–v0.5.x is upgraded in
  place with `migrate_v3_to_v4` (chain preserved, no resync); schema 2 still
  requires the archival `migrate_v2_to_v3`, which now creates schema 4 and
  requires a resync; schema 1 is rejected. v0.5.x cannot open schema 4.
* **Wallet file:** v3 for new/rewritten wallets and unchanged in v0.7.0; v2
  encrypted envelopes are readable and upgraded, plaintext v2 payloads load and
  upgrade on save; v1 is rejected. BIP39 seed derivation and addresses are
  unchanged, so v0.2.0 phrases restore their deterministic addresses.
* **Ring size:** the consensus validation range is `8..=32` (introduced in
  v0.6.0 and unchanged in v0.7.0). v0.5.x validators enforce their own maximum
  of 16, so transactions with rings 17..=32 require v0.6.0+ validators; the
  default of 16 is still accepted by v0.5.x. The size remains implicit in
  `TxInput::ring.len()`.
* **Policies, not encodings:** wallet decoy selection, ring-size defaulting and
  degradation, RBF and mempool persistence, peer scoring, cover traffic and
  watch-only wallets add no transaction/block fields. RBF and mempool
  persistence are node policy; watch-only is local owner functionality; cover
  traffic is an ordinary transaction; parallel batch verification preserves
  per-proof accept/reject semantics.
* **Batch verification:** parallel fan-out only (no randomized algebraic
  batching and no range-proof aggregation); `TxProof` and transaction formats
  are unchanged.

See [`docs/MIGRATION.md`](MIGRATION.md) for the operator procedure, backup,
migration idempotence and rollback.

### 13.1 Build features (v0.7.0)

`kostacon-node` has `default = ["pow"]` and the features below. The `pouw`, `tor`
and `tls` features enable their respective engine/transport/listener; the
cover-traffic feature is a real compile-time gate. The remaining three names
are compatibility-only flags: no code is gated on them and the functionality is
always compiled in v0.7.0.

| Feature | Default | Effect in v0.7.0 |
|---------|---------|------------------|
| `pow` | yes | Enables the SHA-256 PoW engine (`kostacon-core/pow`). |
| `pouw` | no | Enables the matmul PoUW engine (`kostacon-core/pouw`). |
| `tor` | no | Enables `TorTransport` and `.onion` addressing (`kostacon-net/tor`). |
| `tls` | no | Enables the RPC TLS listener (`kostacon-rpc/tls`). |
| `cover_traffic` | no | **Real compile-time gate** for the cover-traffic emitter; runtime `--cover-traffic` / `cover_traffic = true` is still required. |
| `batch_verify` | no | Compatibility-only feature name; gates no code. Parallel batch verification is always compiled. |
| `rbf` | no | Compatibility-only feature name; gates no code. RBF mempool policy is always compiled. |
| `watch_only` | no | Compatibility-only feature name; gates no code. Watch-only wallet and RPCs are always compiled. |

Lower-level crates expose the corresponding `pow`/`pouw` (core), `tor` (net),
`tls` (RPC) and `tls`/`test-support` (wallet-core) features. A build that omits a
real gate fails explicitly when the corresponding option is requested; the
compatibility-only names above do not change behavior.

### 13.2 Testnet preset and operator services (v0.7.0, non-consensus)

`kostacon-testnet` compiles the public-testnet bootstrap defaults into the
`kostacond --network testnet` preset: static seeds
`seed1.testnet.kostacon.org:18080`, `seed2.testnet.kostacon.org:18080`,
`seed3.testnet.kostacon.org:18080` and DNS seed
`seed.testnet.kostacon.org:18080`, overridable with
`KOSTACON_TESTNET_SEEDS`. These hostnames are **reserved defaults and not
verified live services**; the preset does not change genesis or consensus and
`--network mainnet` is rejected as testnet-only. Operator binaries
`kostacon-faucet` (private node RPC, persisted per-address/hourly limits, no
keys), `kostacon-explorer` (read-only public RPC allowlist, no wallet/balance
RPCs) and `kostacon-testnet-health` are off-chain services and not part of the
P2P/consensus protocol. See [TESTNET.md](TESTNET.md).
