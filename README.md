# KoStacon v0.2.0

KoStacon is a privacy-focused proof-of-work blockchain written in Rust: a full
node, embedded wallet, P2P network, consensus engine, storage layer and JSON-RPC
API, built as a seven-crate workspace on the standard library plus a small set of
pinned, offline-vendored crates (no async runtime, no external services).

**v0.2.0 is a development-network release.** It delivers real privacy
cryptography (CLSAG ring signatures, Bulletproofs range proofs, stealth
addresses and Monero-style subaddresses), BIP39 seed-phrase recovery, encrypted
wallet files, Dandelion++ transaction propagation, eclipse protections,
headers-first sync, LWMA difficulty, a finality-depth reorg halt, a fee-tiered
mempool and a versioned, optionally authenticated RPC API. It has **not** been
audited for mainnet operation — do not use it with real value.

> This document was rewritten in English for v0.2.0. The previous v0.1.0 Russian
> README was replaced; v0.1.0 data and wire formats are intentionally
> incompatible (see [docs/MIGRATION.md](docs/MIGRATION.md)).

## Workspace layout

| Crate | Responsibility |
|-------|----------------|
| `kostacon-crypto` | Ristretto255 crypto: `C = value*H + blind*G`, Bulletproofs (64-bit, 672 bytes), CLSAG (`RingSignature`, ring 8..=16), stealth outputs, `kst1` / `ksub1` addresses, confidential-coinbase proof, key images. |
| `kostacon-core` | Types, encoding (`/v2` domains), params, validation, LWMA difficulty, fee-tiered mempool (eviction + TTL), confidential coinbase, `ConsensusEngine` trait (`Sha256Pow`, feature-gated `PouwEngine`), storage trait, chain state. |
| `kostacon-storage` | SQLite persistence, schema version `"2"`, explicit v1 rejection, indexes, side-branch pruning, integrity check, atomic migrations. |
| `kostacon-wallet` | BIP39 (English wordlist, 24-word / 256-bit), deterministic wallet from seed, main + subaddresses, encrypted/plaintext v2 wallet file (AES-256-GCM + PBKDF2-HMAC-SHA512, 210 000 iterations), scanning, balance, private transaction builder, fee tiers, ring-size selection. |
| `kostacon-rpc` | Dependency-free HTTP/1.1 + JSON-RPC 2.0 server and client: API v2 negotiation, optional bearer auth, `/health`, Prometheus `/metrics`. |
| `kostacon-net` | TCP P2P: headers-first sync, Dandelion++ stem/fluff, peer discovery, eclipse limits (global outbound/inbound caps, per-IP outbound cap, bounded discovered pool). |
| `kostacon-node` | `NodeService` (chain + wallet + mempool + P2P glue), `NodeRpcBackend` (all RPC methods), RPC formatting (no plaintext amounts/addresses/keys), `kostacond` daemon, embedded genesis. |

```
                 +-------------------- kostacond (kostacon-node) --------------------+
                 |                                                                    |
   HTTP JSON-RPC |  kostacon-rpc server (v2, bearer auth)                             |
   /health ----+->  NodeRpcBackend  --->  NodeService  --->  kostacon-core           |
   /metrics ---+                            |   |   |         (validation, mempool,  |
                                            |   |   |          LWMA, ConsensusEngine)|
                                            |   |   +--> kostacon-storage (SQLite)   |
                                            |   +------> kostacon-wallet (BIP39,     |
                                            |            subaddresses, encryption)   |
                                            +---------> kostacon-net (P2P, Dandelion,|
                                                                  headers-first)     |
                 +-------------------- kostacon-crypto (Ristretto255) ----------------+
                               ^ used by core, wallet, node
```

## What is new in v0.2.0 (deltas from v0.1.0)

| Area | v0.1.0 | v0.2.0 |
|------|--------|--------|
| Commitment | `C = value*G + blind*H` | `C = value*H + blind*G` (Monero convention, all hashes `/v2`) |
| Ring signatures | bLSAG `{c0, s[], t}`, ring size 4 | CLSAG `{c1, d, s[]}` with key image `I = x*Hp(P)`, ring 8 by default, configurable 8..=16 (`setringsize`), consensus accepts 8..=16 |
| Range proofs | 64-bit bit-decomposition (~10 KB) | 64-bit Bulletproofs IPA, 672 bytes, `RangeProof {a,s,t1,t2,taux,mu,t_hat,ip_a,ip_b,l[6],r[6]}` |
| Addresses | `kst1` main only | `kst1` main + `ksub1` Monero-style subaddresses (view key `a`, spend key `b_i + m`) |
| Wallet recovery | raw hex seed | BIP39 24-word phrase, optional passphrase, deterministic address regeneration |
| Wallet file | plaintext v1 | v2 plaintext (with warning) or AES-256-GCM encrypted; v1 rejected with migration instructions |
| Transactions | v1 | version 2, confidential fee commitment + hidden-fee tier range proof, `MIN_FEE = 0.01 KST`, tiers 1x/2x/5x/10x/100x |
| Mempool | FIFO | fee-tier priority, eviction of low-fee entries, TTL expiry, key-image double-spend rejection in mempool and blocks |
| Coinbase | transparent | confidential coinbase output (Schnorr subsidy-equality proof, `CoinbaseProof`); genesis pays a burn address |
| Difficulty | epoch retarget | LWMA (window 20, clamped solvetimes, target 2 s) |
| Finality | none | reorg deeper than `FINALITY_DEPTH = 12` halts the node (`finality_halt`, `/health` 503, metric gauge 1) instead of switching |
| P2P wire | v1 | `P2P_PROTOCOL_VERSION = 2`, headers-first (`GetHeaders`/`Headers`/`GetBlocks`/`Blocks`), Dandelion++ (`StemTx`/`FluffTx`), `GetPeers`/`Peers` |
| Eclipse protection | none | `max_outbound = 8`, `max_inbound = 64`, `max_outbound_per_ip = 4`, anchor seeds always retried, bounded discovered pool (64), slot reservation before handshake |
| Consensus engine | hard-wired PoW | `ConsensusEngine` trait + cargo features: `pow` (default, SHA-256 + LWMA) and `pouw` (compiles, fails explicitly with "not implemented in v0.2.0") |
| RPC | unversioned | API v2: `X-KoStacon-API-Version` header or `api_version` body field, optional bearer token (`KOSTACOND_RPC_TOKEN`), `GET /health`, `GET /metrics`, new diagnostics/network/wallet methods |
| Storage | schema v1 | schema `"2"` with indexes, pruning of stale side branches, integrity check, v1 databases rejected explicitly |
| Tests | unit + integration | + CLSAG/Bulletproof/reorg/wallet tests, RPC v2/auth/metrics end-to-end, subaddress+seed-restore+encrypted-restart, 5-node Dandelion++ chain, headers-first tampering, eclipse limits, PoUW feature tests, deterministic fuzz corpus |

## Quick start

All commands work **offline** with the crates already present in the local cargo
registry (`cargo ... --offline`).

```powershell
# Build and test everything (default `pow` engine)
cargo test --offline --workspace --all-targets

# Run a node (node A)
cargo run --offline -p kostacon-node --bin kostacond -- `
    --datadir node-a --listen 127.0.0.1:18080 --rpc 127.0.0.1:18081

# Run a second node connected to A (new terminal)
cargo run --offline -p kostacon-node --bin kostacond -- `
    --datadir node-b --listen 127.0.0.1:18082 --rpc 127.0.0.1:18083 --seed 127.0.0.1:18080

# Optional: RPC auth and an encrypted wallet on first start
$env:KOSTACOND_RPC_TOKEN = "change-me"
$env:KOSTACOND_WALLET_PASSWORD = "correct horse battery staple"
cargo run --offline -p kostacon-node --bin kostacond -- --datadir node-c --rpc 127.0.0.1:18084

# Help / version
cargo run --offline -p kostacon-node --bin kostacond -- --help
```

CLI options: `--datadir/-d`, `--listen/-l`, `--rpc/-r`, `--seed/--peer/--connect/-s`
(repeatable, comma-separated), `--addnode/-a`, `--max-outbound`,
`--max-inbound`, `--max-outbound-per-ip`, `--stem-hops`, `--no-dandelion`,
`--help/-h`, `--version/-V`.

Environment:

* `KOSTACOND_WALLET_PASSWORD` — if set when a new wallet is created, or when
  reopening an encrypted wallet, the wallet file is AES-256-GCM encrypted. If
  the wallet is encrypted and the variable is missing or wrong, startup fails
  with an explicit error. The password is never accepted as a CLI flag.
* `KOSTACOND_RPC_TOKEN` — if set, `POST /` and `GET /metrics` require
  `Authorization: Bearer <token>`; `GET /health` stays unauthenticated.

### First private transaction (PowerShell + curl)

```powershell
# 1. Allocate the main address (index 0) and mine 12 blocks so 8 coinbases unlock
curl.exe -s -X POST http://127.0.0.1:18081/ -H "Content-Type: application/json" `
  -d '{"jsonrpc":"2.0","id":1,"method":"getnewaddress","params":[]}'
curl.exe -s -X POST http://127.0.0.1:18081/ -H "Content-Type: application/json" `
  -d '{"jsonrpc":"2.0","id":2,"method":"generateblocks","params":[12]}'

# 2. On the recipient node call getnewaddress twice: the first call returns the
#    main address (index 0, kst1...), the second returns a subaddress (index 1, ksub1...).
#    Copy the ksub1... string, then send 5 KST (500000000 atomic) from node A.
curl.exe -s -X POST http://127.0.0.1:18083/ -H "Content-Type: application/json" `
  -d '{"jsonrpc":"2.0","id":3,"method":"getnewaddress","params":[]}'
curl.exe -s -X POST http://127.0.0.1:18083/ -H "Content-Type: application/json" `
  -d '{"jsonrpc":"2.0","id":4,"method":"getnewaddress","params":[]}'
curl.exe -s -X POST http://127.0.0.1:18081/ -H "Content-Type: application/json" `
  -d '{"jsonrpc":"2.0","id":5,"method":"sendtransaction","params":{"to":"ksub1...","amount":500000000}}'

# 3. Inspect: balance, mempool, diagnostics, health, metrics
curl.exe -s -X POST http://127.0.0.1:18081/ -H "Content-Type: application/json" `
  -d '{"jsonrpc":"2.0","id":5,"method":"getbalance","params":[]}'
curl.exe -s -X POST http://127.0.0.1:18081/ -H "Content-Type: application/json" `
  -d '{"jsonrpc":"2.0","id":6,"method":"getrawmempool","params":[]}'
curl.exe -s http://127.0.0.1:18081/health
curl.exe -s http://127.0.0.1:18081/metrics
```

With `KOSTACOND_RPC_TOKEN` set, add `-H "Authorization: Bearer change-me"`.
With an API version check, add `-H "X-KoStacon-API-Version: 2"` or include
`"api_version":2` in the request body. A wrong header yields HTTP 400 with
JSON-RPC error `-32600` (`unsupported API version '1'; this server implements
KoStacon RPC API version 2`); a wrong body `api_version` yields a JSON-RPC error
object with `-32600` and `unsupported API version ...`.

See [docs/RPC.md](docs/RPC.md) for every method, parameter shape and response.

### Seed recovery and encrypted wallet (runnable example)

```powershell
# Print the deterministic main address + first two subaddresses for a BIP39 phrase
cargo run --offline -p kostacon-wallet --example seed_restore -- `
  "abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon about"

# Output (deterministic for phrase + passphrase):
# BIP39 restore ok (12 words)
# main    index 0  kst1...
# sub     index 1  ksub1...
# sub     index 2  ksub1...

# Restore and save an encrypted v2 wallet file (third argument = output path)
$env:KOSTACON_NEW_WALLET_PASSWORD = "correct horse battery staple"
cargo run --offline -p kostacon-wallet --example seed_restore -- "<words>" "" restored-wallet.json
```

In code (see `crates/kostacon-wallet/examples/seed_restore.rs`):

```rust
use kostacon_wallet::Wallet;
let mut w = Wallet::from_mnemonic(&phrase, "")?; // optional BIP39 passphrase
assert_eq!(w.address_at(0).encode(), original_main_address); // index 0 = main
assert_eq!(w.address_at(1).encode(), original_subaddress);  // index 1 = subaddress (0,1)
w.allocate_address(); // next index
// Persist: plaintext (prints a warning) or encrypted (AES-256-GCM):
w.save_encrypted("wallet.json", "correct horse battery staple")?;
let restored = Wallet::load_encrypted("wallet.json", "correct horse battery staple")?;
assert_eq!(restored.mnemonic().split_whitespace().count(), 24);
```

On a running node, the same keys can be used without importing them into the
wallet file via the view-only or view+spend `scanoutputs` RPC, and
`NodeService::wallet_restore_from_mnemonic(phrase, passphrase)` replaces the
embedded wallet with the deterministically restored one (the next
`getnewaddress` reproduces the original main address, then subaddresses).

## Privacy model at a glance

* **Stealth addresses** — every output pays a one-time key `P = Hs(rA || i)G + B`
  (main) or `P = Hs(rA || i)G + D` (subaddress, with `D = B + Hs(a || major || minor)G`).
  A block observer cannot link outputs to a published address.
* **Subaddresses** — `ksub1` encodes `(C, D, A)`; a subaddress output is
  spendable with `b_i + m`; the wallet recognises outputs to all its allocated
  subaddresses and reports them with their address index.
* **CLSAG** — each input is signed against `ring_size` (default 8, configurable
  10, 12, ... up to 16) decoy outputs resolved deterministically from the chain;
  the key image `I = x*Hp(P)` is unique per spent output and is rejected if it
  already exists in the mempool or chain.
* **Bulletproofs** — every output and the confidential fee carry a 672-byte
  logarithmic range proof; values cannot wrap or be inflated.
* **Confidential fee** — the fee `C_fee` is a Pedersen commitment; a range proof
  over `C_fee - threshold(tier)*H` shows `fee >= threshold` without revealing
  the amount. Tiers are public priority labels, not the fee itself.
* **Confidential coinbase** — a Schnorr proof ties the coinbase commitment to the
  public subsidy (`value == subsidy`), so miners cannot inflate the money supply.
* **Dandelion++** — a locally submitted transaction goes as a `StemTx` to one
  outbound peer per hop (`--stem-hops`, default 4, `hops` counted), then fluffs
  to all peers. Observers learn of the transaction from a diffuser, not
  necessarily from the origin.
* **RPC privacy** — chain RPCs never return plaintext amounts, addresses or
  keys; `/metrics` contains no balances, addresses or keys.

## Acceptance criteria mapping (v0.2.0)

| # | Criterion | Where it is implemented | Where it is tested |
|---|-----------|-------------------------|--------------------|
| 1 | CLSAG ring >= 8 (configurable) + non-linear range proof | `kostacon-crypto/src/ring.rs`, `range.rs`; `kostacon-core/src/validation.rs` | `cargo test -p kostacon-crypto`, `tests/integration.rs`, `tests/v2_features.rs::rpc_v2_auth_versioning_diagnostics_metrics_and_ring_size` |
| 2 | Key-image double spend rejected in mempool and block | `core/src/mempool.rs`, `validation.rs`, `state.rs` | `integration.rs` (mempool + block), `wallet` tests |
| 3 | Subaddress recognition | `crypto/src/keys.rs`, `stealth.rs`, `wallet/src/lib.rs` | `wallet` unit tests, `v2_features.rs::subaddress_payment_seed_restore_and_encrypted_wallet_restart` |
| 4 | Wallet restore from seed | `wallet/src/bip39.rs`, `Wallet::from_mnemonic`, `NodeService::wallet_restore_from_mnemonic` | `wallet` unit tests, `v2_features.rs` (second node restores and resyncs the same balance) |
| 5 | Dandelion++ stem/fluff hides origin | `net/src/network.rs`, `net/src/protocol.rs`, `node/src/service.rs` | `v2_features.rs::dandelion_stem_chain_then_fluff_hides_origin` (5 nodes) |
| 6 | Reorg deeper than finality depth halts with warning | `node/src/service.rs` (`finality_halt`) | `kostacon-node` lib test `deep_reorg_halts_and_shallow_reorg_succeeds`, `/health` + metrics assertions |
| 7 | Feature-gated `pouw` error | `core/src/consensus.rs` (`PouwEngine`, `POUW_NOT_IMPLEMENTED`), `node/src/main.rs` | `cargo test -p kostacon-core --features pouw`, `cargo test -p kostacon-node --no-default-features --features pouw --test pouw_feature` |
| 8 | Confidential coinbase kept and documented | `crypto/src/coinbase.rs`, `core/src/validation.rs::validate_coinbase` | `crypto` + `wallet` tests, `integration.rs` |
| 9 | Wallet + diagnostic RPCs on a versioned API | `node/src/rpc_backend.rs`, `rpc/src/lib.rs` | `kostacon-rpc` unit tests, `v2_features.rs` (auth, version, `/health`, `/metrics`, `getdiagnostics`, `getnetworkinfo`, `validateaddress`, `setringsize`, `encryptwallet`) |
| 10 | Threat model documented | [docs/THREAT_MODEL.md](docs/THREAT_MODEL.md) | — |
| 11 | Unit/integration/fuzz tests pass offline | `crates/*/tests`, `fuzz/corpus` | `cargo test --offline --workspace --all-targets`; fuzz replay in `node/tests/fuzz_corpus.rs` |

## Consensus engines (`pow` / `pouw`)

`ConsensusEngine` (`kostacon-core/src/consensus.rs`) isolates PoW from storage,
P2P, wallet and RPC:

* `pow` (default): `Sha256Pow` — SHA-256 over the `/v2` header preimage, leading
  zero bits = `difficulty_bits`, LWMA difficulty, each block adjusts.
* `pouw` (feature-gated): `PouwEngine` — wired through the same trait and the
  same node binary, but **no Proof-of-Useful-Work / matmul PoUW is implemented
  in v0.2.0**. `check_supported()` and `mine()` return
  `POUW_NOT_IMPLEMENTED` = `proof-of-useful-work (matmul PoUW) is not implemented
  in v0.2.0; use the default pow feature`. `kostacond` built with `--features
  pouw` prints this error and exits with status 1; `NodeService::open` fails
  with the same error.

```powershell
cargo test  --offline -p kostacon-core --no-default-features --features pouw
cargo test  --offline -p kostacon-node --no-default-features --features pouw   # runs tests/pouw_feature.rs
cargo run   --offline -p kostacon-node --bin kostacond --no-default-features --features pouw -- --datadir tmp
# -> exits 1 with: feature 'pouw' selected: proof-of-useful-work (matmul PoUW) is not implemented in v0.2.0; use the default `pow` feature
```

A real PoUW engine only has to implement `ConsensusEngine`; P2P, storage and RPC
layers are unchanged.

## Storage

* SQLite database `chain.sqlite` in `--datadir`, schema version `"2"` stored in
  `meta` (`PRAGMA user_version` is set as well, `journal_mode=WAL`, foreign keys
  on, `synchronous=NORMAL`).
* Opening a v1 database fails with an explicit error pointing to
  `docs/MIGRATION.md`; it never silently upgrades or mixes formats.
* Indexes for height/hash lookups, outputs, key images; side branches are
  pruned; `check_integrity()` runs `PRAGMA integrity_check` (exposed as
  `getdiagnostics.storage.integrity == "ok"`).
* Blocks, outputs, key images and side branches are updated in a single
  transaction per imported block.

## Testing and fuzzing

```powershell
cargo test --offline --workspace --all-targets                 # 51 tests (default pow) + 2 doc-test harnesses
cargo test --offline -p kostacon-core --features pouw
cargo test --offline -p kostacon-node --no-default-features --features pouw
cargo test --offline -p kostacon-node --features pouw --test pouw_feature
```

Coverage highlights (all offline, real loopback TCP / HTTP / SQLite):

* `kostacon-crypto`: commitments, Bulletproofs soundness/tamper/serialization,
  CLSAG sign/verify/key-image/linkability/tamper/ring sizes, stealth + main and
  subaddress derivations, coinbase proofs (13 tests).
* `kostacon-core`: LWMA, mempool fee ordering/eviction/TTL/key images, v1
  rejection, confidential coinbase (7 tests).
* `kostacon-wallet`: BIP39 vectors + restore, encryption roundtrip/wrong
  password/tamper, subaddress scan + balance + private tx validation, fee
  tiers, ring size, double-spend (8 tests).
* `kostacon-storage`: schema v2, v1 rejection, prune, indexes, integrity (5).
* `kostacon-rpc`: HTTP/JSON-RPC, auth, API version header/body, `/health`,
  `/metrics` (3).
* `kostacon-net`: frame protocol (3), eclipse limits, handshake rejection,
  bounded peer pool (4).
* `kostacon-node`: deep/shallow reorg (2 lib), full two-node integration
  (1), v2 features: RPC v2 + ring 10 + wallet encryption, subaddress + seed
  restore + encrypted restart, Dandelion++ 5-node chain, headers-first
  tampering + live sync (4), deterministic fuzz corpus (1), PoUW placeholder
  (2 with `--features pouw`). Total: 51 tests with default features, 2 more
  under `pouw`.

### Fuzz corpus

`fuzz/corpus/` contains a real chain (genesis + 12 blocks), a real private
transaction (raw serde, RPC-formatted and as P2P `StemTx`/`FluffTx` frames),
the coinbase, the genesis block and all P2P message frames.
`crates/kostacon-node/tests/fuzz_corpus.rs` replays them and applies several
thousand deterministic byte-level and JSON-aware mutations through `serde`, the
validation path, the RPC parser, Bulletproofs/CLSAG verification and the P2P
frame reader, asserting errors (never panics) for malformed input. No external
fuzzing crate is required for the offline suite; regenerate the corpus with:

```powershell
$env:KOSTACON_DUMP_CORPUS = "1"
cargo test --offline -p kostacon-node --test fuzz_corpus -- --nocapture
Remove-Item Env:KOSTACON_DUMP_CORPUS
```

The optional `fuzz/` cargo-fuzz targets (`tx_json`, `block_json`, `frame`) and
instructions are in [fuzz/README.md](fuzz/README.md); they need network access
to fetch `libfuzzer-sys`/`cargo-fuzz` and are not part of the offline build.

## Documentation

* [docs/RPC.md](docs/RPC.md) — API v2 transport, auth, versioning, error codes,
  methods, `/health`, `/metrics`.
* [docs/THREAT_MODEL.md](docs/THREAT_MODEL.md) — assets, adversaries, attacks,
  mitigations and residual risks.
* [docs/MIGRATION.md](docs/MIGRATION.md) — v0.1.0 → v0.2.0 incompatibilities and
  explicit rejection behaviour (chain, wallet, storage, P2P, RPC).
* [fuzz/README.md](fuzz/README.md) — corpus layout and optional cargo-fuzz.

## Known limitations and out of scope (v0.2.0)

* Development network only: fixed low initial difficulty (12 bits), no
  checkpointing, no block-weight/fee market economy beyond 5 fee tiers, no
  mainnet genesis ceremony.
* A reorg deeper than 12 blocks **halts** the node (operator intervention /
  resync required); the halt flag is in-memory and not persisted across
  restarts (the competing side branch and active chain are persisted).
* `/metrics` and JSON-RPC are plain HTTP (bind to loopback or put behind a TLS
  reverse proxy); bearer tokens are compared in constant time but travel in
  clear text otherwise.
* Dandelion++ is the hop-counted stem-then-fluff variant; it is not a full
  academic Dandelion++ with per-epoch stem-graph reshuffling. There is no
  cover-traffic padding or network-layer anonymity (Tor/I2P).
* Default wallet file is plaintext JSON unless `KOSTACOND_WALLET_PASSWORD` is
  set (an explicit warning is printed and returned by `getwalletinfo`).
* Ring members are the most recent eligible outputs (deterministic decoy
  selection); chain-reaction / temporal analysis resistance is limited.
* No SPV/light client, no standalone CLI wallet binary (the wallet is embedded
  in the node with JSON-RPC and a library API), no GUI/mobile clients, no
  ZK-SNARK/STARKs, no Monero wire or wallet compatibility.
* `pouw` is a placeholder: matmul PoUW is intentionally not implemented.
* The fuzz corpus uses deterministic in-repo mutation rather than
  coverage-guided libFuzzer (external crates are not available offline).
