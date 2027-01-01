# Migrating to KoStacon v0.7.0

v0.7.0 is the **Audit & Stabilization Release**, a testnet-only release with
**no external audit** commissioned. The protocol surface is frozen for v0.7.x
([PROTOCOL_FREEZE.md](PROTOCOL_FREEZE.md)).

**Upgrading from v0.6.x:** no migration is required. v0.7.0 keeps storage schema
`"4"`, RPC API v4 (`[4, 3]`), P2P protocol 3, transaction/block format 3 and
the wallet file format unchanged. Replace the binaries and restart; existing
datadirs and wallets open as-is. The eight internal-review fixes (AUD-001..
AUD-008) are compatible hardening changes, and the new testnet services are
optional off-chain binaries.

**Upgrading from v0.5.x (or v0.3.0/v0.4.0):** use the **additive storage
upgrade** documented in §2 from schema `"3"` to `"4"` — stop the node, back up
the datadir, run the schema 3 -> 4 migration, and restart. Chain tables, the
finality-halt record, operator metadata and the wallet file are preserved, so
the node continues on the same chain without resyncing. That schema upgrade and
the v0.6.0 policy/local features (rings 8..=32, calibrated decoys, RBF,
persistent mempool, peer scoring, watch-only wallets, parallel batch
verification, SPV proof caching/pipelining) were introduced in v0.6.0 and are
carried forward unchanged in v0.7.0.

Transaction format 3, block format 3, P2P protocol 3, the `/v3` chain hash
domains, the embedded genesis and the `/v2` wallet/crypto domains are unchanged
from v0.5.x/v0.6.x. v0.7.0 keeps the human `PROTOCOL_VERSION` at `"0.7.0"`,
RPC API at v4 (accepting v3 requests) and storage schema at `"4"`. See
[`docs/SPEC.md`](SPEC.md) for the protocol details and
[`docs/RPC.md`](RPC.md) for RPC method details.

v0.2.0 data is still handled only by the explicit archival migration described
in §3. v0.1.0 (schema 1) data has no in-place migration and requires a fresh
datadir.

## 1. Compatibility matrix

The matrix compares the schema-3 (v0.5.x) baseline with the schema-4 surface
first introduced in v0.6.0 and carried unchanged in v0.7.0, plus the v0.7.0
delta:

| Artifact | v0.5.x (before) | v0.7.0 | Upgrade behaviour |
|----------|------------------|--------|-------------------|
| Chain genesis / chain id | v3 genesis | Same v3 genesis | No reset, no re-genesis. A v0.3.0-v0.5.x datadir keeps its chain. |
| Blocks / headers | Version 3, `/v3` domains, `pouw_root` | Unchanged | Same chain is preserved by the schema 4 migration; v0.5.x and v0.7.0 nodes interoperate. |
| Transactions | Version 3, rings `8..=16` | Version 3, rings `8..=32` | Encoding unchanged. v0.5.x validators still enforce a maximum of 16, so rings 17..=32 require v0.6.0+ validators (carried unchanged in v0.7.0); the default ring 16 remains accepted by v0.5.x. |
| CLSAG / Bulletproofs | Single-proof verification, `/v2` domains | Same proofs; parallel batch fan-out added | No transaction or proof format change. Batch verification is parallel fan-out with per-proof semantics, not algebraic batching; range-proof aggregation is not implemented. |
| Wallet decoy selection | Wallet-side static gamma policy | Wallet-side calibrated gamma policy plus temporal window (age law 10..=`max(10, height/10)`+jitter) | Wallet behaviour only; consensus rings are still valid if members exist, are unlocked and are unique. |
| P2P | Protocol 3, human protocol `0.3.0`, v3 messages | Protocol 3, human protocol `0.7.0`, same messages, plus local peer scoring/rate limiting | Handshake checks protocol 3 and chain id, so v0.5.x peers remain compatible. v2 peers are rejected. Peer scoring/rate limiting do not change the wire format. |
| RPC | API v3 | API v4, accepts v3 requests (`SUPPORTED_API_VERSIONS = [4, 3]`) | Existing v3 clients keep working. v1/v2 requests are rejected. v4 requests sent to a v0.5.x server fail because it accepts only v3. |
| Storage | SQLite schema `"3"` | SQLite schema `"4"` | Explicit additive in-place `migrate_v3_to_v4`; chain preserved. v0.5.x cannot open schema 4. |
| Mempool | In-memory | Persisted in schema 4 `mempool` + RBF policy | Migration creates an empty `mempool` table; previously pending v0.5.x transactions are not carried over. |
| Peer reputation | Not persisted | Persisted in schema 4 `peer_scores` | Migration creates an empty `peer_scores` table. |
| Wallet file | Version 3 (Argon2id + AES-256-GCM) | Version 3, unchanged | Copy/open the wallet file as before; node password and file format are unchanged. v2 wallet files are still read and upgraded; v1 is rejected. |
| Wallet seed phrase | BIP39 with `/v2` derivation | Unchanged | The same phrase restores the same main address and deterministic subaddresses. |
| RPC errors/codes | Standard codes plus KoStacon codes | Unchanged; new v4 error cases use existing codes | Watch-only and peer methods use `-32602`, `-32012` and `-32000` as documented in [`docs/RPC.md`](RPC.md). |

## 2. Storage schema v3 -> v4 (v0.5.x -> v0.7.0)

The implementation is [`crates/kostacon-storage/src/lib.rs`](../crates/kostacon-storage/src/lib.rs):
`SCHEMA_VERSION` is `"4"`, `SCHEMA_VERSION_V0_3` is `"3"`, and the migration
entry point is `SqliteStorage::migrate_v3_to_v4`. The daemon reaches it through
`--migrate-storage` in [`crates/kostacon-node/src/main.rs`](../crates/kostacon-node/src/main.rs).

### 2.1 What the migration changes

Schema 4 is additive over schema 3. `migrate_v3_to_v4` runs in one SQLite
transaction and:

1. requires the database's `schema_version` to be `"3"`;
2. counts the existing chain rows it is about to preserve;
3. creates the new `mempool`, `peer_scores` and `schema_migrations` tables
   with `IF NOT EXISTS`;
4. inserts the version-4 audit row into `schema_migrations`;
5. sets `meta.schema_version = "4"` and `meta.schema_migrated_from = "3"`.

The following tables are **not modified**: `blocks`, `transactions`, `canonical`,
`outputs`, `key_images`, `finality_halt` and ordinary operator `meta` keys. In
particular the embedded genesis, block hashes, canonical chain, UTXO/output
rows, spent key images, finality-halt record and operator metadata stay exactly
as they were. The chain keeps its tip and does **not** need to resync.

The new `mempool` table starts empty (v0.5.x kept its mempool only in memory),
and the new `peer_scores` table starts empty (v0.5.x had no persisted peer
reputation). The `V3ToV4Report` returned by the library reports
`blocks_preserved`, `transactions_preserved`, `outputs_preserved`,
`key_images_preserved`, `finality_halt_preserved`, `mempool_table_created` and
`peer_scores_table_created`.

### 2.2 Back up first (required for rollback)

There is no down migration. The only supported rollback is restoring a
pre-migration backup, so take one before running the command.

1. Stop the node and make sure no other process is writing `chain.sqlite`.
2. Copy the **whole datadir** (or at least `chain.sqlite` together with any
   `chain.sqlite-wal` and `chain.sqlite-shm` files). Copying only `chain.sqlite`
   while WAL/SHM sidecars are present can lose recent commits.
3. Keep `wallet.json` and `contacts.json` with the backup if you want a complete
   restore point. The migration does not touch them, but rollback procedures
   and human error are simpler with a full copy.
4. Record the current height and tip hash (`getblockcount`,
   `getbestblockhash`, or from the node log) so you can verify the chain after
   the upgrade.

PowerShell example:

```powershell
$datadir = 'C:\kostacon\data'
$backup  = 'C:\kostacon\data-backup-before-v0.7.0'
# Stop the node first; then copy the entire datadir, including -wal/-shm.
Copy-Item -Recurse -Force $datadir $backup
```

### 2.3 Run the migration

Use the v0.7.0 `kostacond` binary against the old datadir. The command reads
`<datadir>/chain.sqlite`, prints what was preserved and exits before the normal
wallet-password policy is checked. It does not need the wallet password and does
not modify `wallet.json`.

```powershell
kostacond --datadir C:\kostacon\data --migrate-storage
```

Using the workspace build:

```powershell
cargo run --offline -p kostacon-node --bin kostacond -- `
    --datadir C:\kostacon\data --migrate-storage
```

The daemon first attempts `SqliteStorage::migrate_v3_to_v4(path)` and, if that
returns an error, falls back to `SqliteStorage::migrate_v2_to_v3(path)` (§3).
For a schema-3 database the successful output begins
`storage migration complete (schema v3 -> v4): <path>` and lists the preserved
block/transaction/output/key-image counts, whether the finality halt was
preserved, and whether the mempool and peer-score tables were created. It ends
with `note: chain data preserved; no resync required.`.

Library/integrator form:

```rust
let report = kostacon_storage::SqliteStorage::migrate_v3_to_v4(&db_path)?;
let storage = kostacon_storage::SqliteStorage::open(&db_path)?;
```

`SqliteStorage::open` alone does **not** auto-upgrade: on a schema-3 database it
returns an error instructing you to run `migrate_v3_to_v4` (or
`kostacond --migrate-storage`). This is deliberate so an operator cannot
silently mutate storage on startup.

### 2.4 Idempotence and error behaviour

The migration is one-shot: after success it is not a successful no-op. The
schema-version guard rejects a second run, and the CLI then also tries the v2
path, which rejects the already-current database. No data is changed by these
refusals.

| Database `schema_version` | `SqliteStorage::migrate_v3_to_v4` | `kostacond --migrate-storage` outcome |
|---------------------------|-------------------------------------|---------------------------------------|
| `"3"` | Succeeds in one transaction; returns `V3ToV4Report` | Succeeds: schema v3 -> v4; chain preserved. |
| `"4"` | Error: `database is already at storage schema version 4; nothing to migrate` | v3->v4 fails; fallback v2->v3 also fails (`already at the current storage schema version 4`); command exits non-zero. The database is unchanged. |
| `"2"` | Error: expected schema version 3, found `Some("2")` | v3->v4 fails; fallback `migrate_v2_to_v3` succeeds and lands on schema 4 with archived v2 tables (§3). |
| `"1"` | Error: expected schema version 3, found `Some("1")` | Both migrations fail; resync from a fresh datadir. |
| Missing/unknown | Error naming the expected schema 3 and the version found (`None` or the unknown value) | Both attempts fail; a missing schema marker is not treated as a new database. |

Additional error properties:

* The actual schema change is atomic (single SQLite transaction). An error or
  interruption before commit rolls the transaction back; fix the cause and
  retry.
* An unsupported or missing schema version is rejected before any chain rows are
  touched.
* A missing `meta` table is created before the version check, so an empty SQLite
  database fails with an explicit expected-version error rather than being
  silently initialized as schema 4; a non-SQLite file fails at that step.
* Do not hand-edit `schema_version` to skip the guard. Use the migration (or
  restore the backup).

### 2.5 Verify chain preservation after restarting

Start the v0.7.0 node normally with the same datadir and wallet configuration
(the same `KOSTACOND_WALLET_PASSWORD` / `--no-encryption` choice as before; the
wallet file is unchanged). Then check:

* `getinfo`: `version` and `protocol_version` are `0.7.0`, `api_version` is 4,
  `p2p_protocol_version` is 3, and `height`/`best_block_hash` match the values
  recorded before migration.
* `getdiagnostics`: `storage.schema_version` is `"4"` and
  `storage.expected_schema_version` is `"4"`; `storage.integrity` is `ok`.
* `getready`: HTTP 200 with `ready: true` and `storage_schema_version: "4"`
  (assuming the node is not finality-halted).
* Wallet balance and owned outputs are unchanged; the wallet did not need
  re-importing.
* `getrawmempool` is initially empty even if v0.5.x had pending transactions,
  because the old mempool was memory-only. Transactions will be re-sent or
  re-discovered through normal relay; the migrated node never invents them.

`check_integrity` (via `/ready` or service diagnostics) verifies SQLite
integrity, stored block/header consistency, canonical rows, outputs and key
images against the chain and stored proofs. It reports errors instead of
repairing data.

### 2.6 Rollback

v0.7.0 provides no `migrate_v4_to_v3` / down migration. To roll back to v0.5.x:

1. Stop the v0.7.0 node.
2. Restore the pre-migration backup into the datadir, replacing
   `chain.sqlite` and its `-wal`/`-shm` sidecars together. Keep `wallet.json`
   (wallet file version 3 is shared with v0.5.x).
3. Start the v0.5.x binary against the restored datadir with the same wallet
   password.

v0.5.x refuses to open a schema-4 database
(`unsupported storage schema version 4 (this build supports 3)`), so restoring
the backup is required; deleting the three new tables or editing
`schema_version` by hand is not a supported rollback. Any blocks, transactions,
mempool/RBF history or peer-reputation changes made after the backup are lost
when the backup is restored and must be re-synced or re-mined under v0.5.x.
Do not run v0.5.x and v0.7.0 against the same datadir at the same time, and do
not attempt rollback before confirming the backup restores cleanly.

Because wallet files are unchanged, rolling back the software does not change
the wallet file or BIP39 recovery. v0.7.0-only features (RBF, persisted mempool,
peer scores, watch-only runtime state, calibrated decoys) have no v0.5.x
equivalent; they are not needed for chain validity.

## 3. Migrating from v0.2.0 (schema 2) and older

v0.2.0 chain artifacts are incompatible with the current v3 chain format
(genesis, block header, transaction hash domains and coinbase maturity changed
in v0.3.0). Their old coins are not spendable on the current chain and there is
no state conversion. The v2 archival migration is retained in v0.7.0, but it
now lands directly on **schema 4**.

`SqliteStorage::migrate_v2_to_v3(path)` (daemon `--migrate-storage` fallback)
uses one SQLite transaction to:

1. require `schema_version = "2"` (a schema-3 database gets an instruction to
   run `migrate_v3_to_v4`; a schema-4 database gets the already-current error;
   schema 1 is rejected with resync text);
2. rename the old chain tables to `<name>_v2_archive`: `blocks`, `transactions`,
   `canonical`, `outputs`, `key_images`. Archive rows are retained;
3. drop old v2 index names and create the fresh **schema-4** table set
   (chain tables, `finality_halt`, `mempool`, `peer_scores` and
   `schema_migrations`, including the `blocks.pouw_root` column and partial
   index, `outputs.enc_amount`, `outputs.range_proof` and the decoy/unlock
   indexes);
4. preserve ordinary operator `meta` keys, clear `tip_hash`, `tip_height` and
   `chain_id`, and preserve a v2 halt record under the
   `finality_halt_v2_archive` meta key rather than carrying a halt into a chain
   that is about to resync;
5. record `schema_version = "4"`, `schema_migrated_from = "2"`, the archive
   suffix meta key, and a version-4 `schema_migrations` row.

The command is the same:

```powershell
# Back up the datadir first, including chain.sqlite, -wal and -shm.
kostacond --datadir C:\kostacon\old-v2-data --migrate-storage
```

The daemon's v3->v4 attempt fails on the schema-2 database, and the fallback
prints the archived row counts, preserved operator keys, the archived v2 halt
flag and a note that the fresh tables start empty and the chain must be
resynced from the v3 genesis. The command finishes before wallet-password
checks and does not touch `wallet.json`. The library form is
`SqliteStorage::migrate_v2_to_v3(path)`.

After the v2 migration the chain tables are empty and the node syncs the v3
genesis chain from peers or re-mines it; the old v2 chain is available only as
`*_v2_archive` audit tables and is never validated as current state. If the old
chain is not needed, use a fresh datadir instead. Never point v0.7.0 at an
unmigrated schema-2 database and expect it to open.

Wallet handling for very old wallets:

* **BIP39 recovery:** the 24-word phrase (plus optional passphrase) restores the
  same main address and deterministic subaddresses because the `/v2` wallet and
  subaddress derivation is unchanged. Re-allocate any subaddresses that were in
  use before scanning/spending; see [`docs/SPEC.md`](SPEC.md) §12.1.
* **v2 encrypted wallet** (PBKDF2-HMAC-SHA512 + AES-256-GCM) is still readable
  and is re-encrypted as Argon2id v3 by the node on open.
* **v2 plaintext wallet:** start once with `--no-encryption` to load it, then
  use the admin RPC `encryptwallet` with a non-empty password, stop and restart
  without `--no-encryption`. `--no-encryption` is development-only.
* **v1 wallets** are rejected with migration text; restore from the phrase into
  a new encrypted wallet. Never copy a v1 file forward.

Wallet upgrade carries keys only; balances are recomputed by scanning the
current chain. v0.2.0 coins do not carry over.

## 4. RPC client migration (v0.5.x -> v0.7.0)

* API v4 is current. Existing clients that send
  `X-KoStacon-API-Version: 3` or `"api_version": 3` continue to be accepted
  with the same method shapes. Omitting the version now means v4.
* New methods: `createwatchwallet`, `watchonlyaddaddress`,
  `watchonlyoutputs`, `watchonlybalance`, `watchonlysend`, `getpeerscores` and
  `banpeer`. `watchonlysend` always fails; the other watch-only methods operate
  on an in-memory view-key-only wallet that disappears on restart.
* `createwatchwallet` and `banpeer` are in `ADMIN_METHODS` (and are additionally
  mTLS-gated when `--require-mtls-admin` is configured). The other new methods
  are ordinary bearer-authenticated RPCs.
* Version-bearing response fields now report the running v0.7.0 node:
  `getinfo`/`getdiagnostics` show `api_version: 4`, `protocol_version: "0.7.0"`,
  `p2p_protocol_version: 3`; `/ready` and diagnostics show storage schema `"4"`.
  A client that declares API v3 still receives these v4-era values.
* v0.5.x servers accept only API v3. If one client must talk to both versions,
  send `api_version: 3` (or omit it) when talking to v0.5.x and use v4 methods
  only after confirming the server is v0.7.0+.
* A batch request is checked per item for body `api_version`; unsupported
  values produce `-32600` only for those items. An unsupported
  `X-KoStacon-API-Version` header rejects the whole HTTP request with HTTP 400.
* RBF is not a new RPC: clients continue to use `sendrawtransaction`; a
  conflicting transaction is accepted only as an RBF replacement (identical
  key-image input set, strictly higher public fee tier). Exact fees remain
  hidden.

## 5. Node operator checklist

1. Read the release notes and stop every v0.5.x node using the datadir. Back up
   the whole datadir including SQLite WAL/SHM sidecars, wallet file and
   contacts; record the tip height/hash.
2. Build/install v0.7.0. The node's default feature is `pow`. Add `pouw`, `tor`,
   `tls` or `cover_traffic` only if required:
   - `--features pouw --consensus pouw` for matmul PoUW;
   - `--features tor --transport tor --tor-proxy 127.0.0.1:9050` for onion
     peer transport (external Tor/arti SOCKS5);
   - `--features tls --tls-cert ... --tls-key ...` (plus `--tls-client-ca` and
     `--require-mtls-admin` for admin mTLS);
   - `--features cover_traffic --cover-traffic` for the opt-in self-transfer
     emitter (compile-time feature plus runtime opt-in; off by default).
     `--cover-traffic-amount-atomic <N>` / config
     `cover_traffic_amount_atomic` sets the moved value in atomic units
     (default `100_000_000`, i.e. 1 KST; `0` makes every tick skip) and
     `--cover-traffic-interval <SECS>` / `cover_traffic_interval_secs` sets
     the period (default 60). The reserve remains `10 * MIN_FEE`.
   `batch_verify`, `rbf` and `watch_only` are accepted compatibility-only
   feature names that gate no code in v0.7.0; those features are always
   compiled. See [`docs/SPEC.md`](SPEC.md) §13.1.
3. Run `kostacond --datadir <datadir> --migrate-storage` (or
   `SqliteStorage::migrate_v3_to_v4`). Confirm the v3 -> v4 report and the
   `no resync required` note. Do not run it twice.
4. Start v0.7.0 with the same wallet configuration. Verify version/API fields,
   unchanged height/tip, schema `"4"`, storage integrity `ok` and wallet
   balance. The mempool/peer-score tables start empty.
5. Optional: raise existing wallets' new-transaction ring size from the stored
   value (v0.5.x wallets typically store 8) with `setringsize` up to 32. The
   RPC change applies to new transactions in that process and is not written to
   the wallet file by the call. Remember that rings above 16 are rejected by
   v0.5.x validators.
6. Update RPC clients only where they need v4 methods or the new version fields;
   v3 requests remain accepted. Review admin/mTLS allowances for
   `createwatchwallet` and `banpeer`.
7. Verify `/health`, `/ready`, `/metrics` and `getpeerscores`; no new Prometheus
   series were added in v0.7.0, but `kostacon_build_info` now reports version
   `0.7.0`, protocol `0.7.0` and API version `4`.
8. Keep the backup until the upgraded node has been observed on the chain you
   expect. Rollback means restoring the backup and the v0.5.x binary (§2.6).

## 6. Library and integrator migration

* Storage: `kostacon-storage` now writes/expects `SCHEMA_VERSION = "4"`.
  `SqliteStorage::open` refuses schema 3; call
  `SqliteStorage::migrate_v3_to_v4(&path)` first. The `Storage` trait adds
  defaulted `save_mempool_snapshot`, `load_mempool_snapshot`,
  `save_peer_scores` and `load_peer_scores` methods; SQLite overrides them with
  the schema-4 tables. The default implementations store JSON under meta keys.
* Crypto: `kostacon-crypto::batch` exposes `BatchVerifier`,
  `ClsagBatchVerifier`, `RangeBatchVerifier`, `verify_clsag_batch`,
  `verify_range_batch`, `ClsagBatchItem`, `RangeBatchItem` and
  `BatchVerifyError`. Batches are parallel fan-out only; there is no algebraic
  batching or proof aggregation. `MIN_RING_SIZE`, `DEFAULT_RING_SIZE`,
  `MAX_RING_SIZE` and `SUPPORTED_RING_SIZES` are 8, 16, 32 and [8, 16, 32].
* Core: default ring size and maximum are 16 and 32; `Mempool` gains snapshots
  (`MempoolSnapshot`, `MempoolSnapshotEntry`, `MEMPOOL_SNAPSHOT_VERSION`),
  RBF accounting (`replaced_by`, `rbf_replacements`), persistence and eviction
  behavior; `validate_regular_transaction` now calls the batch verifiers and
  keeps the same accept/reject semantics, reporting the lowest failing index
  within each batch.
* Wallet: `Wallet::set_ring_size` accepts `8..=32`; the default is 16;
  transaction construction degrades on small chains and uses the calibrated
  decoy policy. New APIs include `allocate_one_time_subaddress`,
  `one_time_subaddress_at`, `is_one_time_subaddress`, `scan_blocks_parallel`,
  `WalletScanState`, `scan_incremental`, `scan_incremental_parallel`, the
  `decoy::DecoyPolicy`/`GammaDecoySelector` types and the `watch_only::WatchOnlyWallet`
  module. Wallet file format v3 and BIP39 derivation are unchanged.
* SPV: `SPVClient::verify_tx_proof` now takes `&mut self` because verified
  proofs are cached; `verify_tx_proofs_batch` and `verified_proof_count` are
  new. `validate_spv_transaction` checks output and fee range proofs in a
  parallel batch and still does not verify CLSAG. `TxProof` is unchanged.
* RPC: `RPC_API_VERSION = 4` and `SUPPORTED_API_VERSIONS = [4, 3]`;
  `ADMIN_METHODS` adds `createwatchwallet` and `banpeer`.
* P2P: `kostacon-net::scoring` adds `PeerScoring`, `PeerScore`, `PeerEvent`,
  `TokenBucket`, `RateLimitConfig` and network methods for scoring/banning.
  Handshake protocol and wire messages are unchanged.

## 7. Known pitfalls

* **Migration is not idempotent in the success sense.** A second run on schema 4
  returns an error; it does not silently no-op. The CLI's fallback makes the
  already-upgraded case exit non-zero. Check the schema before rerunning.
* **Backup must include WAL/SHM.** Copying only `chain.sqlite` from a running or
  uncleanly stopped node can miss committed data.
* **No down migration.** Restoring the backup is the only supported rollback;
  v0.5.x rejects schema 4.
* **Mempool is not carried across the upgrade.** It was memory-only in v0.5.x;
  the new `mempool` table starts empty. RBF replacement history also starts
  empty.
* **v0.5.x wallets keep their stored ring size** (typically 8) after upgrade;
  the new default of 16 applies to new wallets/files without a stored value.
  `setringsize` is an in-process setting, not a wallet-file rewrite.
* **Rings above 16 need v0.7.0+ validators.** v0.5.x still enforces its old
  16-member consensus maximum even though the wire format is unchanged.
* **v4 RPC requests need a v0.7.0 server.** v0.5.x accepts only API v3. v0.7.0
  accepts both. A response from v0.7.0 reports API 4 even when the request
  declared v3.
* **Watch-only state is not persistent.** After restart, watch-only calls fail
  until `createwatchwallet` is called again. `watchonlysend` always fails.
* **Feature flags are not all gates.** `cover_traffic` requires the Cargo
  feature and the runtime opt-in; its amount (default 100,000,000 atomic) is
  configurable and `0` skips every tick, while the 10 x `MIN_FEE` reserve is
  fixed. `batch_verify`, `rbf` and `watch_only` gate nothing in v0.7.0; the
  code is always compiled.
* **No proof aggregation.** Batch verification is parallel fan-out with
  per-proof semantics; proofs and transactions keep their old formats.
* **Testnet only, no external audit.** Do not treat v0.7.0 as audited for real
  funds.
