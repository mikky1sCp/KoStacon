# KoStacon v0.4.0 — Architecture (protocol v0.3.0)

KoStacon is a privacy-focused proof-of-work blockchain implemented as a
nine-crate Rust workspace (eight product crates plus the test-only
`kostacon-test-utils`). The protocol remains v0.3.0; v0.4.0 is the test
coverage and hardening release. It is an **audit-ready release candidate for a
test network**, not an audited or mainnet-ready system. "Audit-ready" means that
the code boundaries, specifications, invariants, threat model, tests and
reproduction instructions are assembled for an independent reviewer; it does
not mean an audit has taken place.

## 1. Component diagram

```text
                         operator / wallet client
                                   |
                      HTTP/1.1 (+ optional TLS 1.2/1.3)
                      JSON-RPC 2.0, API v3, bearer, rate limit
                                   |
          +------------------------v-------------------------+
          |              kostacon-node                      |
          |                                                |
          |  kostacond (CLI) ---- NodeService (Arc)        |
          |     |                    |   |   |             |
          |     |                    |   |   +--> Wallet   |
          |     |                    |   +------> Storage  |
          |     |                    +----------> Network  |
          |     |                                 |         |
          |     +---- RpcServer <-- NodeRpcBackend+         |
          |             |                                 |
          |             +--> kostacon-rpc (HTTP/TLS)       |
          +-------------|---------------------------------+
                        |                    |
          +-------------v------+   +---------v----------------+
          | kostacon-wallet    |   | kostacon-net             |
          | BIP39, keys, UTXO  |   | Transport: TCP / Tor     |
          | scanning, builder, |   | SOCKS5, P2P v3, sync,    |
          | Argon2id envelope  |   | Dandelion++, SPV proofs  |
          +--------+-----------+   +---------+----------------+
                   |                         |
                   +------------+------------+
                                |
          +---------------------v---------------------+
          | kostacon-core                             |
          | transaction/block types, /v3 encoding,    |
          | validation, LWMA / cost-aware LWMA,        |
          | ConsensusEngine (Sha256Pow, PouwEngine),   |
          | mempool, ChainState, Storage trait         |
          +---------------------+---------------------+
                                |
          +---------------------v---------------------+
          | kostacon-storage (SQLite, schema v3)      |
          +-------------------------------------------+

          +-------------------------------------------+
          | kostacon-crypto (Ristretto255)            |
          | Pedersen, CLSAG, Bulletproofs, stealth,   |
          | subaddress, key image, coinbase proof     |
          +-------------------------------------------+
            shared by core, wallet, storage, node

          +-------------------------------------------+
          | kostacon-spv                              |
          | header-only client, proof verification,   |
          | view-key output scanning                  |
          +-------------------------------------------+
            consumes core + crypto + net + wallet;
            tested against kostacon-node as a dev-dependency
```

Arrows show compile-time dependencies and request flow. P2P peers and the SPV
client are outside the node's trusted boundary; the datadir and the local
process are inside it.

## 2. Crates and review boundaries

| Crate | Responsibility | Primary review surfaces |
|-------|----------------|--------------------------|
| `kostacon-crypto` | Ristretto255 privacy primitives; no I/O, no chain types | Generator derivation, CLSAG equations, Bulletproofs transcript, stealth/subaddress derivation, coinbase Schnorr proof |
| `kostacon-core` | Wire-independent data model, `/v3` encodings, validation, difficulty, mempool, chain state, consensus engines, storage trait | Transaction/block validation, amount and key-image invariants, engine contracts, PoUW matmul/root/target, fork choice inputs |
| `kostacon-storage` | SQLite schema v3, atomic canonical chain updates, finality halt persistence, integrity checks, explicit v2 migration | Schema constraints, transaction boundaries, decoy indexes, archive migration |
| `kostacon-wallet` | BIP39, deterministic keys, subaddresses, gamma decoy selection, scanning, private transaction builder, Argon2id wallet envelopes, exports | Key derivation, decoy policy, balance construction, KDF/AEAD, no secret leakage in errors |
| `kostacon-net` | Transport abstraction, TCP and Tor SOCKS5 transport, length-prefixed v3 protocol, peer management, headers-first sync hooks, Dandelion++ epochs, SPV proof serving hook | Frame limits, handshake, connection caps, stem/fluff state machine, `.onion` validation |
| `kostacon-rpc` | Dependency-free HTTP/JSON-RPC server and client with TLS, bearer auth, mTLS admin gate, per-IP rate limiting | HTTP parsing, auth ordering, TLS configuration, rate-limit bypass set, request limits |
| `kostacon-node` | Wiring: chain tree and fork choice, finality guard, wallet operations, mining, P2P callbacks, RPC backend, daemon | Reorg/halt transitions, persistence ordering, RPC method authorization and privacy formatting, SPV proofs |
| `kostacon-spv` | Header-only SPV client and proof/view-key scanning | Header continuity/PoW/difficulty, Merkle branch, proof-bound transaction validation, documented limits |
| `kostacon-test-utils` | Test-only fixtures, mock storage/transport, property harness, fuzz corpus | No product code; deterministic interfaces reviewed by its own contract tests |

All nine library crates, the daemon binary and the benchmark example carry
`#![forbid(unsafe_code)]`. No workspace source uses an `unsafe` block. Third-party
dependencies are still trusted code and are listed in `Cargo.lock`.

## 3. What changed from v0.2.0

| Area | v0.2.0 | v0.3.0 |
|------|--------|--------|
| Decoy selection | Most recent eligible outputs | Weighted sampling by gamma density (`k = 19.28`, `theta = 1.0`) over outputs at least 10 blocks old; all real inputs excluded; without replacement |
| Ring/output maturity | Coinbase maturity 5; ring decoys could be young | Every output locked for 10 blocks; decoys must be at least 10 blocks old |
| CLSAG / Bulletproofs / stealth | Existing primitives, limited property coverage | Same audited-scope primitives with expanded `proptest` coverage, corrected documentation and `forbid(unsafe_code)`; not externally audited |
| Dandelion++ | Hop-counted stem then fluff | Per-epoch randomized stem peer order (time or block rotation), per-hop `p_fluff` (default 0.1), origin fluff probability, aggregate-only logging, optional cover traffic |
| Network transport | Plain TCP only | `Transport` abstraction; default TCP; feature-gated `TorTransport` using a local SOCKS5 proxy for `.onion` peers; clearnet still direct |
| Consensus | Hard-wired SHA-256 PoW; `pouw` placeholder | `Sha256Pow` and a real feature-gated matmul `PouwEngine` behind one trait; runtime selection (`--consensus` / config); shared contract tests and two-node sync test |
| Block/transaction format | Version 2, `/v2` block/tx domains | Version 3, `/v3` block/tx/sighash/txid domains, header `pouw_root` field, new genesis |
| Wallet at rest | Plaintext unless a password env var was set | Password required by default; Argon2id (64 MiB, t=3, p=4) + AES-256-GCM v3 envelope; explicit `--no-encryption`; legacy v2 PBKDF2 envelopes readable and upgraded |
| Wallet features | BIP39 restore, subaddresses, view-key scan | Birth-height restore, CSV/JSON history, encrypted export/import, password-confirmed seed disclosure, subaddress listing, fixed self-transfer cover traffic |
| Finality | In-memory halt flag | Durable `finality_halt` row restored at startup; health/readiness/metrics reflect it; `resetfinalityhalt` requires the exact phrase |
| Light client | None | `kostacon-spv`: header sync with full PoW/difficulty continuity, Merkle inclusion proofs via `GetTxProof`/`TxProof`, view-key scanning, proof transaction validation |
| RPC | API v2 over HTTP, bearer auth, `/health`, `/metrics` | API v3 over HTTP or rustls TLS, optional mTLS admin gate, per-IP token-bucket limits, `/health` and `/ready`, expanded metrics |
| Storage | Schema v2 | Schema v3 (`pouw_root`, range proof/encrypted amount columns, `finality_halt`, explicit decoy indexes); v2 requires explicit `migrate_v2_to_v3` archival migration |
| P2P protocol | v2 | v3 (adds SPV proof messages and PoUW header semantics; incompatible handshake) |
| Tests / CI | 51 tests, basic fuzz corpus | Expanded deterministic fuzz corpus, property tests (crypto, decoy, PoUW matmul, wallet), SPV/TLS/cover-traffic/wallet-RPC/finality-restart/two-node PoUW tests, feature-matrix CI |

## 4. Runtime flows

### 4.1 Block import and fork choice

`NodeService::import_block` locks the node state, checks the persistent halt,
resolves the parent, and calls `validate_block` with the parent chain and
derived state. A valid block is inserted into the in-memory block tree and
saved to SQLite. `best_tip` selects the tip with greatest cumulative work
(`ConsensusEngine::block_work` summed over ancestors); ties go to the
lexicographically smaller hash. A switch that would replace more than
`FINALITY_DEPTH = 12` active blocks is refused, the candidate is not made
active, and a `FinalityHaltRecord` is persisted. Otherwise the new canonical
chain is committed with `set_canonical_chain` before in-memory state is swapped.
Mempool candidates are rebuilt against the new state.

### 4.2 Sending a private transaction

The wallet scans the active chain for owned outputs using its view/spend keys,
selects mature inputs, creates a fresh ephemeral key `r`, derives one-time
stealth outputs and Pedersen commitments, draws gamma-weighted decoys, signs
each input with CLSAG over a fresh input commitment, proves output values and
the fee tier with Bulletproofs, and submits the transaction. Validation repeats
the range, balance, ring, key-image and signature checks before mempool
admission. The node stores no transparent amount, sender or recipient in a
transaction.

### 4.3 Originating and relaying with Dandelion++

A local transaction is fluffed immediately with probability
`fluff_probability_percent` (default 10), or if no outbound peer exists. It is
otherwise sent as one `StemTx{hops:0}` to a peer selected from the current
epoch's shuffled outbound set. A relay adds one hop, validates/admits the
transaction without normal gossip, and fluffs with probability `p_fluff`
(default 10%) or at `hops >= stem_hops` (default 4). Fluff is ordinary
broadcast-except-sender with a per-txid seen cache. Epochs rotate after
`epoch_secs` (600) or `epoch_blocks` (300) observed blocks and redraw the order
of outbound stem peers using a per-process random salt.

### 4.4 PoUW mining and verification

For a header, the PoUW engine derives two `32 x 32` matrices over
`GF(2^31 - 1)` from `Blake3("KoStacon/pouw/v3/seed" || static_header_fields ||
nonce)`, computes `C = A * B`, records
`pouw_root = Blake3("KoStacon/pouw/v3/root" || seed || C)` in the header, and
checks `Blake3("KoStacon/pouw/v3/target" || encode_header(header))` against the
leading-zero-bit target. Mining searches nonces; verification recomputes one
matrix product and checks the target. The two engines are mutually exclusive:
SHA-256 PoW requires a zero `pouw_root`; PoUW requires the recomputed root.

### 4.5 SPV

The SPV client validates the supplied genesis, performs the v3 handshake,
requests headers in batches, and validates every header's height, parent hash,
timestamp monotonicity, expected difficulty under the configured engine, PoW
or PoUW, and non-zero Merkle root before appending it. It fetches a whole
transaction plus Merkle branch via `GetTxProof`, verifies the branch against
the accepted header and validates the confidential transaction's shape, range
proofs, commitments and key images (but not ring existence/CLSAG, which need
the UTXO set). It scans outputs with view keys. It does not follow forks or
maintain a UTXO set.

## 5. Trust boundaries and state

* **Trusted:** local process memory, datadir, wallet password source
  (`KOSTACOND_WALLET_PASSWORD` environment variable), operator-supplied TLS/PKI
  files, embedded genesis.
* **Untrusted:** every P2P byte, every RPC request body, peer addresses, RPC
  parameters, remote SPV proofs, SQLite rows re-read after a crash, wallet files
  supplied for import (authenticated before use).
* **Inside the process:** secrets exist in `Wallet`, `NodeService` and
  temporarily in buffers. Encryption protects the wallet file at rest, not
  process memory. SQLite stores public chain data (commitments, key images,
  proofs), never wallet seeds.
* **Outside the process:** Tor/I2P network-level adversaries are outside the
  boundary. The Tor transport delegates `.onion` resolution and circuits to a
  local SOCKS5 proxy; no Tor implementation is embedded.

Persistent state:

* `chain.sqlite`: `blocks`, `transactions`, `canonical`, `outputs`,
  `key_images`, `finality_halt`, `meta` (schema v3).
* `wallet.json`: encrypted v3 envelope (or plaintext v3 with explicit
  `--no-encryption`).
* No checkpoint file, no separate P2P ban database, no persisted mempool.

Concurrency:

* `NodeService` serializes chain/mempool state with one mutex and wallet state
  with another; P2P connection threads and RPC threads call into the service.
  Lock ordering never holds the wallet lock while acquiring the node lock in
  transaction construction; scans take a block/state snapshot first.
* `Network` uses per-peer writer mutexes, atomics for counters, and mutexes for
  peer/epoch maps. Dandelion/lookup decisions are made under short locks; no
  network I/O is performed while holding `NodeService::inner`.
* The RPC server spawns one thread per accepted connection; the P2P network
  spawns one thread per connection plus listener/maintenance threads. There is
  no async runtime.
* PoUW mining and validation are CPU-bound and synchronous with respect to the
  importing caller. This is a deliberate simplicity/audit trade-off and a
  documented liveness/DoS surface.

## 6. Feature flags

| Flag | Crate(s) | Default | Effect when enabled | Runtime switch |
|------|----------|---------|---------------------|----------------|
| `pow` | core, node | on | Compiles `Sha256Pow` | `--consensus pow` (default) |
| `pouw` | core, node | off | Compiles `PouwEngine` and matmul module | `--consensus pouw` / `consensus = "pouw"` |
| `tor` | net, node | off | Compiles `TorTransport`, `.onion` dialing via SOCKS5, test mock | `--transport tor` + `--tor-proxy` |
| `tls` | rpc, node | off | Compiles rustls server, TLS/mTLS support, HTTPS client helpers | `--tls-cert` + `--tls-key` (+ `--tls-client-ca`, `--require-mtls-admin`) |
| `cover_traffic` | node | off | Compiles the self-transfer emitter and background task | `--cover-traffic`; default runtime off even when compiled |

Builds that request an unavailable feature fail explicitly (for example
`consensus = "pouw"` without `--features pouw`, or TLS config without the
`tls` feature). A build must contain at least one of `pow` or `pouw`.

## 7. Known architectural limits

See `docs/AUDIT_PACKAGE.md` for the complete list. The most important are:
no external audit, no independent formal verification tool run, a development
PoUW parameter set that is not Pearl-compatible and is not a proof of ML
utility, no onion service hosting inside the node, no UTXO pruning, SPV clients
that do not follow forks, and RPC/wallet secrets held in process memory.
