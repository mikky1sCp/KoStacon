# Migrating from KoStacon v0.2.0 to v0.3.0

v0.3.0 is a **hard protocol break** from v0.2.0. It is a new development
network release candidate, not an in-place chain upgrade. There is no bridge,
no state conversion and no cross-version replay: v0.2.0 test coins are not
spendable on v0.3.0, and a v0.3.0 node speaks different block, transaction,
P2P, RPC and storage versions from v0.2.0.

The design rule is: **every v0.2.0 chain/wire/RPC/storage artifact is rejected
with an explicit version error, or handled by an explicit archiving/upgrade
step; it is never silently reinterpreted as v0.3.0 data.** Wallet BIP39 seed
phrases and their deterministic `kst1`/`ksub1` addresses are the intentional
exception for recovery: v0.2.0 and v0.3.0 use the same `/v2` wallet derivation,
so a phrase restores the same addresses on the new chain.

## 1. Compatibility matrix

| Artifact | v0.2.0 | v0.3.0 | Behaviour when v0.3.0 sees v0.2.0 data |
|----------|--------|--------|-----------------------------------------|
| Chain genesis | v2 genesis | v3 genesis with `pouw_root` header field and `/v3` hash domains | Different chain id; old chain cannot sync or be validated. A datadir with the old genesis in a v3 DB fails the genesis/hash check. |
| Blocks / headers | Version 2, `/v2` block hash, no `pouw_root` | Version 3, `/v3` block hash, `pouw_root` field (zero for PoW) | `validate_block`/`validate_genesis` error `unsupported block version 2 ... v0.3.0 requires block version 3 ...`; P2P handshake rejects protocol 2. |
| Transactions | Version 2, `/v2` txid/sighash, ring 8..=16 | Version 3, `/v3` txid/sighash, same crypto primitive domains | Explicit `unsupported tx version 2 (KoStacon v0.1.0/v0.2.0 format ...); v0.3.0 requires transaction version 3`; RPC parser and core validation agree. |
| Ring signatures / range proofs | CLSAG / single-value Bulletproofs; `/v2` primitive domains | Same algorithms/domains, expanded tests/docs | Old proofs remain structurally valid **only** inside a correctly versioned v3 transaction; old v2 transactions/blocks are never reinterpreted. Minimum ring 8..=16. |
| Coinbase maturity and decoys | Maturity 5; deterministic most-recent decoys | Every output locked 10 blocks; gamma decoys age >= 10 | Old v2 blocks cannot enter a v3 chain. New wallet rules apply to all v3 outputs. |
| P2P | `P2P_PROTOCOL_VERSION = 2` | `P2P_PROTOCOL_VERSION = 3` with `GetTxProof`/`TxProof` and epoch Dandelion++ | Handshake rejects wrong protocol / chain id. No v2 peer fallback. |
| RPC | API v2, HTTP only, bearer | API v3, HTTP or TLS, bearer, optional mTLS admin, rate limit, `/ready` | Requests that send `X-KoStacon-API-Version: 2` or `"api_version":2` get HTTP 400 / JSON-RPC `-32600` naming the unsupported version. A client that omits the version is treated as v3 and old shapes fail validation explicitly. |
| Storage | SQLite schema `"2"` | SQLite schema `"3"` | `SqliteStorage::open` refuses schema 2 with an instruction to call `migrate_v2_to_v3`; it never opens it directly. See §3. |
| Wallet file | Version 2: plaintext or PBKDF2-HMAC-SHA512 + AES-256-GCM | Version 3: Argon2id + AES-256-GCM default; plaintext v3 only with explicit `--no-encryption` | `Wallet::load`/`load_encrypted` accept v2 and return a v3 wallet when saved; v2 encrypted envelopes are decrypted and re-encrypted as Argon2id by the node on open. v1 is rejected. |
| Wallet seed phrase | BIP39, `/v2` wallet/subaddress derivation | Same BIP39 and `/v2` wallet derivation | **Compatible for recovery**: restore phrase with v0.3.0 to get the same main/subaddresses on the new chain. Allocate subaddresses again after restore (restore starts at index 1 + re-allocation; see §4). |
| CLI daemon | v0.2.0 flags | v0.3.0 adds consensus/transport/TLS/cover-traffic/migration/rate-limit flags; password required by default | Recheck invocations; see §5. |

## 2. Chain and peer migration

There is no state migration for coins. v0.3.0 starts a new chain from its
embedded v3 genesis. Treat this as a testnet reset:

1. Stop every v0.2.0 node and wallet process. Keep a read-only backup of the
   old datadir, wallet file and BIP39 phrase in case of audit/investigation.
2. Build v0.3.0 with the desired feature set (`pow` is default; add `pouw`,
   `tor`, `tls`, `cover_traffic` as required).
3. Give v0.3.0 a **fresh or explicitly migrated** datadir. Do not point it at
   an un-migrated v2 database and expect it to open.
4. Run all v0.3.0 nodes with the v0.3.0 genesis (embedded in the binary). Use
   `--seed`/`--peer` pointing at v0.3.0 nodes only. Peers from v0.2.0 cannot
   handshake.
5. Announce/configure the new v0.3.0 genesis hash (chain id) as a separate
   network identity. The old chain id is not interchangeable.
6. Do not bridge old and new coins or replay v2 transactions. There is no
   replay-protected bridge; the chains are distinct deployments.

For development networks with a DB:

* If the DB schema is `"2"`, v0.3.0 refuses to open it. Either start with a
  fresh datadir, or use the explicit archival migration in §3. In both cases
  the v0.3.0 chain starts at its genesis and must be synced/re-mined; the
  migration preserves the old rows only as audit archives.

## 3. Storage schema v2 → v3

`SqliteStorage::migrate_v2_to_v3(path)` (daemon flag `--migrate-storage`) uses
one SQLite transaction to:

1. Verify the database is schema `"2"` (schema `"3"` returns an explicit
   already-migrated error; schema `"1"` is rejected with migration text).
2. Rename the old chain tables to `<name>_v2_archive`:
   `blocks`, `transactions`, `canonical`, `outputs`, `key_images`. Archive rows
   are retained and never deleted by the migration.
3. Create fresh v3 tables and indexes, including the `pouw_root` column/partial
   index, `outputs.enc_amount`, `outputs.range_proof`, the decoy/unlock
   indexes, and the `finality_halt` table.
4. Preserve ordinary operator `meta` keys. Chain state keys (`tip_hash`,
   `tip_height`, `chain_id`) are cleared so the node resyncs from the v3
   genesis. A v2 `finality_halt` record is **not** treated as a v3 halt; it is
   preserved under the `finality_halt_v2_archive` meta key for investigation.
5. Set `schema_version = "3"` and `schema_migrated_from = "2"`.

Command (does not need the wallet password; the wallet file is not touched):

```powershell
# BACK UP the datadir first (including chain.sqlite, -wal and -shm files).
cargo run --offline -p kostacon-node --bin kostacond -- `
    --datadir old-datadir --migrate-storage
```

The command prints archived row counts, preserved operator keys and the v2
finality-halt flag. It returns before wallet policy checks. After it finishes,
the v3 tables are empty and the node will sync from the v3 genesis. Start the
node normally with the new wallet/password policy.

Why archival instead of in-place conversion? v2 block headers lack
`pouw_root` and use `/v2` block hashes; v2 transactions/blocks are not valid
v3 artifacts. Reinterpreting old rows would create a chain whose stored hash,
validation and genesis do not agree. Archiving is explicit, auditable and
reversible only by restoring the backup; it is not a coin migration.

If you do not need the old dev-chain data, simply use a fresh datadir and
resync. Never edit `schema_version` in `meta` by hand.

## 4. Wallet migration

### 4.1 Recovery from a BIP39 phrase (recommended)

The v0.2.0 wallet's 24-word BIP39 phrase (plus optional passphrase) restores
the same v0.3.0 main address and deterministic subaddresses because wallet and
subaddress derivation domains remain `/v2`. On the v0.3.0 chain those addresses
start with no coins (new genesis), but reusing them is deterministic and
auditable.

```powershell
# New encrypted wallet on the v0.3.0 node (wallet.json must not already exist
# at that path, or back it up first and use a new datadir/wallet path).
$env:KOSTACOND_WALLET_PASSWORD = "choose a strong, unique password"
cargo run --offline -p kostacon-node --bin kostacond -- `
    --datadir node-v3 --consensus pow

# Restore from the phrase and optional passphrase at a birth height (0 = full scan):
curl.exe -s -X POST http://127.0.0.1:18081/ -H "Content-Type: application/json" `
  -d '{"jsonrpc":"2.0","id":1,"method":"restorewallet","params":{"mnemonic":"<24 words>","passphrase":"","start_height":0}}'
```

The restored wallet begins at address index 1 (main) and does not know how
many subaddresses were previously allocated. Call `getnewaddress` until the
required subaddress indices have been re-allocated, or use
`Wallet::from_mnemonic_at` and `allocate_address` in a tool. Deterministic
keys for any index are unchanged. Use `scanoutputs` with a view key for
view-only recovery without replacing the embedded wallet.

`restorewallet` replaces the embedded wallet and persists it using the node's
current wallet persistence mode. If the current wallet has funds/notes not
backed up, export it first; replacement is destructive.

### 4.2 Copying or upgrading an existing wallet file

* **v2 encrypted wallet (PBKDF2-HMAC-SHA512 + AES-256-GCM):** copy the file to
  the new datadir (backup first). Start the node with
  `KOSTACOND_WALLET_PASSWORD` set to the old password. v0.3.0 decrypts the v2
  envelope and transparently re-encrypts it as an Argon2id v3 envelope on
  open. The old PBKDF2 KDF is decrypt-only.
* **v2 plaintext wallet:** daemon policy requires a password by default. Either
  restore from the mnemonic under the new password (§4.1), or explicitly start
  once with `--no-encryption` to load the existing plaintext wallet, call the
  admin RPC `encryptwallet` with the new password, stop, unset any password
  conflict, and restart without `--no-encryption` and with
  `KOSTACOND_WALLET_PASSWORD` set. `--no-encryption` prints a warning and is
  for development only. Do not leave a plaintext wallet in use.
* **v1 wallets** are rejected with migration text. Restore from the BIP39
  phrase into a new encrypted wallet, or use a raw seed import tool; never
  copy a v1 file forward.
* **Exported backup strings:** v0.3.0 `exportwallet` produces an Argon2id v3
  envelope with the backup password, independent of the node password.
  `importwallet` authenticates before replacing the wallet. Keep backups
  offline; a backup is as sensitive as the seed.

Wallet upgrade does **not** carry old coins; it only carries keys/history
machinery. Balances are recomputed by scanning the v0.3.0 chain at the
restored height.

## 5. Node operator checklist

1. Back up old datadir + wallet + phrase (read-only). Record old chain id and
   final balances for the migration report; they are not claimable on v0.3.0.
2. Upgrade binary; keep the build feature list explicit:
   - default `pow`;
   - `--features pouw --consensus pouw` (or `consensus = "pouw"` in config)
     for matmul PoUW; `pouw` nodes need `--features pouw` at build time;
   - `--features tor --transport tor --tor-proxy 127.0.0.1:9050` for onion
     peer transport (external Tor/arti SOCKS5);
   - `--features tls --tls-cert ... --tls-key ...` (+ `--tls-client-ca`,
     `--require-mtls-admin` for admin mTLS);
   - `--features cover_traffic --cover-traffic` (compile + runtime opt-in;
     default off).
3. Set `KOSTACOND_WALLET_PASSWORD` (required unless `--no-encryption`) and
   `KOSTACOND_RPC_TOKEN`; never put secrets in command-line flags. Set
   `KOSTACOND_TOR_PROXY` if not using the default.
4. If keeping an old v2 DB, run `--migrate-storage` after backup; otherwise
   use a fresh datadir.
5. Restore/reopen the wallet as in §4, then sync v0.3.0 blocks from v0.3.0
   peers.
6. Update every RPC client to API v3, TLS URL if enabled, bearer token and the
   new method/response shapes (`getseed.seed_hex`, `gethistory`, etc.).
7. Re-run `docs/TESTNET.md` smoke checks: health/ready, wallet encryption,
   version pinning, TLS/mTLS, feature flags and finality-halt runbook.

## 6. RPC client migration

* Set `X-KoStacon-API-Version: 3` or `"api_version": 3`; v2 gets an explicit
  unsupported-version response.
* If TLS is enabled, use `https://` with a trusted CA; the provided Rust
  helper `call_https_with_token` verifies the server CA and supports a client
  identity for mTLS admin calls. Plain `call_http*` against a TLS listener
  fails at the TLS layer.
* Admin methods are listed in `docs/RPC.md`; under `--require-mtls-admin` they
  need a client certificate backed by the configured CA in addition to the
  bearer token.
* `getseed` returns `seed_hex` (not `seed`), `mnemonic`, `restore_height`,
  `encrypted_wallet` and a warning; it requires the node wallet password or
  the plaintext-dev confirmation phrase. Never log it.
* `getsubaddresses`, `gethistory`, `exportwallet`, `importwallet`,
  `restorewallet` and `resetfinalityhalt` are new in v0.3.0. `getnewaddress`
  logs the allocated address in v0.3.0; do not treat stderr as secret-free if
  address privacy matters.
* Response field names are documented in [`docs/RPC.md`](RPC.md); old v2
  examples that use `"seed"` or unversioned TLS are obsolete.

## 7. Library/integrator migration

* Recompile against v0.3.0. `CoreError`/`CryptoError` variants and function
  signatures may differ; use the public crate APIs rather than assuming
  v0.2.0 internals.
* `ConsensusEngine` now has `is_pouw()` and real `PouwEngine`; select it with
  `select_engine(Some("pouw"))` only when compiled with `pouw`.
* `BlockHeader` has `pouw_root`; `Transaction`/version constants are v3.
  Storage trait adds finality-halt methods with default meta-backed
  implementations; SQLite overrides with a dedicated table.
* EVM/JS tooling should parse RPC JSON as API v3 and must not implement chain
  validation from v2 assumptions (chain hash domains, header layout and genesis
  changed).
* Fuzz corpora/corpus tests were regenerated for v3; old corpus artifacts
  should be rejected and are not expected to validate.

## 8. Known migration pitfalls

* **Password conflict:** `KOSTACOND_WALLET_PASSWORD` set together with
  `--no-encryption` is a startup error. Unset one.
* **PBKDF2 wallet with empty password:** v3 rejects empty passwords for
  encryption; use the actual v2 password and a strong new node password.
  PBKDF2 wallets with an empty password must be restored from the phrase under
  a non-empty password.
* **Subaddress count:** restoring a phrase does not automatically allocate all
  previously used subaddresses; re-allocate before scanning/spending so the
  wallet scans those indices.
* **Birth height:** a non-zero restore height skips older blocks; if funds
  arrived before it they are missed. Use 0 for a full scan when unsure.
* **Schema archive:** after migration, v2 tables remain under
  `*_v2_archive`; do not drop them if you need the audit trail. The v3 DB is
  not a verification of the v2 chain.
* **No downgrade:** v0.2.0 cannot read v3 schema/wallet files/blocks. Keep
  backups and use a separate datadir for rollback experiments; do not mix
  binaries on one datadir.
* **Feature-specific systems:** Tor `.onion` peers require the Tor SOCKS5
  proxy to be running; TLS requires both cert and key; cover traffic without
  its compile-time feature fails at startup; `pouw` without its feature fails
  startup.
