# Migrating from KoStacon v0.1.0 to v0.2.0

KoStacon v0.2.0 is a **hard, explicit break** with v0.1.0. Backward
compatibility was not a goal: the commitment convention, hash domains, header
format, transaction format, proof systems, address format, wallet file, storage
schema, P2P protocol and RPC API all changed.

The design rule is: **every v0.1.0 artefact is either rejected with an explicit
version/migration error, or never accepted in the first place.** Nothing from a
v0.1.0 chain or wallet is silently reinterpreted as v0.2.0 data, and there is no
in-place chain upgrade or replay.

| Artefact | v0.1.0 | v0.2.0 | Behaviour on contact with v0.2.0 |
|----------|--------|--------|----------------------------------|
| Chain | v1 blocks, old genesis | v2 blocks, new genesis `0009dc63…cf4ec0` | Fresh sync from the v0.2.0 genesis; a DB with v1 schema or wrong genesis refuses to open |
| Commitment | `value*G + blind*H` | `value*H + blind*G` | Old commitments are just group elements; proofs over them fail |
| Ring signature | bLSAG `{c0, s[], t}` | CLSAG `{c1, d, s[]}` | RPC parse error: `legacy v0.1.0 ring signature (c0/t) is not accepted; expected CLSAG {c1, d, s[]}` |
| Range proof | 64-bit bit-decomposition `{bit_commitments, bits}` (or legacy `{bits}`) | 672-byte Bulletproofs | RPC parse error: `legacy v0.1.0 bit-decomposition range proof is not accepted; expected a 672-byte Bulletproofs proof` |
| Transaction | version 1, transparent coinbase, no fee tier proof | version 2, confidential coinbase, fee commitment + tier proof | `unsupported tx version 1 (KoStacon v0.1.0 bLSAG/bit-decomposition format); v0.2.0 requires transaction version 2 (CLSAG + Bulletproofs)` |
| Block header | version 1, old hash domains | version 2, `/v2` domains | `unsupported block version 1 (KoStacon v0.1.0 format); v0.2.0 requires block version 2 (new hash domains + header version)` |
| Address | `kst1` main only, keys derived under v1 domains | `kst1` main + `ksub1` subaddresses, `/v2` derivation | Old `kst1` text has the same two-key layout and may decode, but no v0.2.0 wallet can derive its spend key (v0.1.0 seed cannot be imported); generate fresh v0.2.0 addresses and do not send funds to v0.1.0 addresses |
| Wallet file | JSON version 1 (hex seed) | JSON version 2 (plaintext or AES-256-GCM) | `Wallet::load` error: `wallet file version 1 (KoStacon v0.1.0) is incompatible with v0.2.0; restore the wallet from its BIP39 seed phrase with Wallet::from_mnemonic(phrase, passphrase) and save a new v2 wallet` |
| Storage | SQLite schema version `1` | SQLite schema version `"2"` | `SqliteStorage::open` error: `storage schema version 1 belongs to KoStacon v0.1.0 and is incompatible with v0.2.0 (commitments, CLSAG signatures, Bulletproofs and header hashes changed); export nothing from this DB and resync from the v0.2.0 genesis, restoring wallets from their BIP39 seed phrase. Refusing to open 1 as 2.` |
| P2P wire | protocol 1, `NewTx`, gossip-only block sync | protocol 2, headers-first, `StemTx`/`FluffTx`, `GetPeers`/`Peers` | Handshake rejects: `[p2p] reject <addr>: protocol <n> != 2` or `[p2p] reject <addr>: different chain id` |
| RPC | unversioned | API v2, optional bearer auth, `/health`, `/metrics` | A v0.1.0 client that sends `X-KoStacon-API-Version: 1` gets HTTP 400 / `-32600`; without the header it is treated as v2 and old payload shapes fail validation with explicit messages |
| Genesis | old file | new embedded `/v2` genesis (timestamp 2026-01-01T00:00:00Z, founder payout `[0x42;32]`) | A DB created with another genesis fails with `database was created with a different genesis block (chain id mismatch)` |

Hash domains were bumped from v1 to `/v2` (header/txid/merkle/sighash, key
images, generators, subaddresses), so v0.1.0 signatures and proofs cannot be
replayed even if their byte layout happened to parse.

## 1. Migration path for node operators

There is no state migration: v0.1.0 testnet/devnet coins do not carry over.

1. **Stop** the v0.1.0 node. Keep a copy of the old datadir for audit if needed.
2. **Start v0.2.0 with a fresh datadir** (do not point it at the old
   `chain.sqlite`; it will refuse with the schema-version message above):

   ```powershell
   cargo run --offline -p kostacon-node --bin kostacond -- `
       --datadir node-v2 --listen 127.0.0.1:18080 --rpc 127.0.0.1:18081
   ```

3. **Resync** from the v0.2.0 genesis peers (`--seed <addr>`).
4. **Recreate wallets** (see below): v0.1.0 wallet files are rejected with
   `WALLET_V1_MIGRATION`. v0.2.0 wallets are BIP39-derived; a v0.1.0 hex seed is
   not a BIP39 phrase and cannot be imported as one. Allocate new addresses
   (main + subaddresses) and distribute those.
5. **Protect the new wallet**: start with `KOSTACOND_WALLET_PASSWORD` set, or
   call `encryptwallet` over authenticated RPC. The plaintext v2 wallet prints
   `WALLET_PLAINTEXT_WARNING` and reports `encrypted_at_rest: false`.
6. **Back up the 24-word phrase** offline; it is the only recovery path
   (`Wallet::from_mnemonic` / `seed_restore` example / `NodeService::wallet_restore_from_mnemonic`).
7. **Update clients and scripts** for RPC v2 (see [RPC.md](RPC.md)):
   * send `X-KoStacon-API-Version: 2` (or `"api_version": 2`);
   * set `Authorization: Bearer <token>` if `KOSTACOND_RPC_TOKEN` is configured;
   * parse the new `entries`/`txids` shape of `getrawmempool`;
   * use `sendrawtransaction` with v2 transactions (`{c1,d,s[]}` signatures,
     Bulletproofs proofs, `fee_tier`, `fee_commitment`, `fee_range_proof`);
   * make sure rings contain 8..=16 members and fees are at least `MIN_FEE`
     (1 000 000 atomic = 0.01 KST), with tiers 1x/2x/5x/10x/100x;
   * replace any reliance on transparent coinbase amounts: coinbase outputs are
     confidential now, and chain RPCs never return plaintext amounts.
8. **Update monitoring**: `/health` is the unauthenticated liveness endpoint
   (HTTP 503 when halted); `/metrics` is Prometheus text and can require the
   bearer token.
9. **Update tooling that builds on the crates**: recompile against v0.2.0; the
   wall-clock/API changes are listed below.

## 2. Migration path for wallets

A v0.1.0 wallet file (`"version": 1`, hex seed) is not readable by v0.2.0:

```text
wallet file version 1 (KoStacon v0.1.0) is incompatible with v0.2.0; restore
the wallet from its BIP39 seed phrase with Wallet::from_mnemonic(phrase,
passphrase) and save a new v2 wallet
```

v0.1.0 did not use BIP39 phrases, so in practice you create a new v0.2.0 wallet
and sweep/redistribute value on the new chain. For v0.2.0 wallets the recovery
procedure is:

```powershell
# 1. Restore from the 24-word phrase (+ optional BIP39 passphrase) and print addresses
cargo run --offline -p kostacon-wallet --example seed_restore -- "<24 words>" "" restored.json

# 2. Or, in Rust:
#    let mut w = Wallet::from_mnemonic(&phrase, "")?;
#    let main = w.address_at(0);            // kst1...
#    let sub1 = w.address_at(1);            // ksub1... (major 0, minor 1)
#    w.save_encrypted("wallet.json", &password)?;
```

Address allocation is deterministic: index 0 is the main address, index `i > 0`
is subaddress `(major 0, minor i)`. Restoring the same phrase and passphrase
reproduces the same addresses in the same order. `NodeService::wallet_restore_from_mnemonic`
replaces the embedded wallet and persists it (encrypted when a wallet password
is configured); the next `getnewaddress` call returns the original main address
again. To observe funds without importing keys, use `scanoutputs` with the view
key (view-only) or view + spend key (with spent state).

Wallet file v2 formats:

* plaintext: `{"version":2, "cipher":"none", "seed_hex":..., "mnemonic":..., "next_index":..., "ring_size":..., "warning":...}` (exact field names are internal to `kostacon-wallet`; treat the file as opaque);
* encrypted: `{"version":2, "cipher":"aes-256-gcm", "kdf":"pbkdf2-hmac-sha512", "iterations":210000, "salt":..., "nonce":..., "ciphertext":...}` — no seed, mnemonic or keys in clear text.

## 3. What did not change

* Amount unit: atomic `u64`, 1 KST = 100 000 000 atomic, 8 decimals.
* Block subsidy schedule: 50 KST initial, halving every 100 000 blocks, supply
  cap 10 000 000 KST; coinbase maturity 5 blocks.
* Default ports (`127.0.0.1:18080` P2P, `127.0.0.1:18081` RPC), datadir layout
  (`chain.sqlite`, `wallet.json`), CLI flag names and `kostacond` binary name.
* JSON-RPC 2.0 over HTTP/1.1 with the same core method names (`getblockcount`,
  `getblock`, `getrawtransaction`, `sendrawtransaction`, `getbalance`,
  `getnewaddress`, `scanoutputs`, helpers such as `generateblocks`,
  `getpeers`, `ping`, `help`).
* `ConsensusEngine` remains the only place PoW lives; `pow` is the default
  feature and `pouw` is selectable but deliberately unimplemented.

## 4. Library/API changes summary (for Rust integrators)

* `kostacon-crypto`:
  * `Commitment` convention is `value*H + blind*G`; `Commitment::sub_value`
    exists for fee proofs;
  * `RingSignature` is CLSAG `{c1, d, s: Vec<[u8;32]>}`; `ClsagSignature` alias;
    `DEFAULT_RING_SIZE = RING_SIZE = 8`, `MIN_RING_SIZE = 8`,
    `MAX_RING_SIZE = 16`;
  * `RangeProof` is the 672-byte Bulletproofs struct; `BulletproofRangeProof`
    implements `RangeProofScheme`; `RangeProof::empty()` and
    `is_well_formed()` exist; `BitDecompositionRangeProof` is only an alias name;
  * addresses: `Address::subaddress(a, b, major, minor) -> Subaddress`,
    `Address::is_subaddress()`, `ecdh_view_pub()`; `kst1`/`ksub1` prefixes.
* `kostacon-core`:
  * `TX_VERSION = 2`, `BLOCK_VERSION = 2`, `PROTOCOL_VERSION = "0.2.0"`,
    `P2P_PROTOCOL_VERSION = 2`, `FEE_TIER_MULTIPLIERS = [1,2,5,10,100]`,
    `FINALITY_DEPTH = 12`, LWMA constants (`LWMA_WINDOW = 20`),
    `ConsensusEngine::check_supported()`, `PouwEngine` under `pouw`;
  * `Transaction` gained `fee_tier`, `fee_commitment`, `fee_range_proof`;
  * `Mempool` is fee-prioritised with eviction/TTL (`MempoolEntryInfo`).
* `kostacon-wallet`: `Wallet::{from_mnemonic, mnemonic, seed_hex, load_encrypted,
  save_encrypted, is_encrypted, secrets_at, spend_secret_at, address_at,
  allocate_address, set_ring_size}`, `WALLET_PLAINTEXT_WARNING`,
  `WALLET_V1_MIGRATION`, `ENCRYPTED_WALLET_CIPHER`, `ENCRYPTED_WALLET_KDF`,
  `DEFAULT_KDF_ITERATIONS`.
* `kostacon-storage`: `SCHEMA_VERSION = "2"`; v1 rejected; `prune` and
  `check_integrity`.
* `kostacon-net`: `Message` variants `GetHeaders`, `Headers`, `GetBlocks`,
  `Blocks`, `StemTx { tx, hops }`, `FluffTx { tx }`, `GetPeers`, `Peers`, ...;
  `NetworkConfig` adds `max_outbound`, `max_inbound`, `max_outbound_per_ip`,
  `dandelion`; `Network::stats()`, `NetworkStats`, `DandelionConfig`.
* `kostacon-rpc`: `RPC_API_VERSION = 2`, `RpcConfig { auth_token }`,
  `RpcServer::start_with_config`, `call_http_raw_with_token`,
  `call_http_with_token`, `/health`, `/metrics` on `RpcBackend`.
* `kostacon-node`: `NodeService::{open_with_wallet_password,
  wallet_restore_from_mnemonic, encrypt_wallet_file, wallet_is_encrypted,
  submit_transaction, mine_blocks, wallet_build_transaction, scan_outputs,
  p2p_node_stats, network_stats, finality_halt, wallet_set_ring_size}`;
  `NodeRpcBackend::{new, health, metrics}`; genesis hash
  `0009dc6315a6d9873935752405b4b8aace652b6ad977c3e40291412050cf4ec0`.

## 5. Why not silently upgrade?

An automatic upgrade of a v0.1.0 chain would require re-validating every block
under new proof systems and a new hash domain, which is impossible without the
old secrets and would silently change consensus rules. An automatic wallet
reinterpretation would risk treating a v1 hex seed as a BIP39 phrase or
mistaking old fields for v2 ones. Explicit rejection with actionable messages
(plus a fresh genesis and documented restore path) is the only safe behaviour
and is what the test-suite asserts:

* `crates/kostacon-storage/tests/sqlite.rs` — v1 DB rejected, schema reported;
* `crates/kostacon-wallet/src/lib.rs` tests — v1 wallet file rejected with
  `WALLET_V1_MIGRATION`;
* `crates/kostacon-node/tests/integration.rs` — legacy signature/range-proof
  JSON rejected with explicit messages; v1 tx/block version rejected by
  validation;
* `crates/kostacon-node/src/service.rs` tests — wrong genesis rejected.
