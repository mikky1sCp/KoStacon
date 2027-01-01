//! SQLite-backed storage, schema version 4 (KoStacon v0.6.0, bundled SQLite).
//!
//! Schema 4 is additive over schema 3: it adds the persistent `mempool` table
//! (v0.6.0 mempool persistence / RBF), the `peer_scores` table (v0.6.0 peer
//! reputation) and a `schema_migrations` audit log. Chain tables, outputs,
//! key images and the canonical chain are unchanged, so [`SqliteStorage::migrate_v3_to_v4`]
//! upgrades a v0.5.0 database in place in one transaction without resyncing.
//!
//! Tables:
//! * `blocks` вЂ” every known block (canonical and side branches), JSON encoded,
//!   plus the denormalized `pouw_root` header field (32 zero bytes for SHA-256
//!   PoW blocks, non-zero for PoUW blocks) so PoUW blocks are queryable and
//!   auditable at the SQL layer.
//! * `transactions` вЂ” every transaction keyed by `(block_hash, tx_index)`.
//! * `canonical` вЂ” active chain `height -> block_hash`.
//! * `outputs` вЂ” all outputs of the active chain (stealth key, commitment,
//!   encrypted amount, Bulletproof range proof, unlock height). Every output in
//!   v0.3.0 is locked for `COINBASE_MATURITY` (10) blocks; spent outputs are
//!   retained as future decoys.
//! * `key_images` вЂ” spent key images of the active chain.
//! * `finality_halt` вЂ” single-row persistent finality-depth halt record
//!   (restored on restart; cleared only by `resetfinalityhalt`).
//! * `meta` вЂ” chain id, active tip, schema version, migration metadata.
//!
//! ## Schema migration (v2 -> v3)
//! `open()` never silently reinterprets a v0.2.0 (schema 2) database: v0.3.0
//! changes the genesis block, transaction format and header hash domain, so
//! v2 chain rows are not valid v3 blocks. [`SqliteStorage::migrate_v2_to_v3`]
//! performs an explicit, single-transaction migration that:
//! 1. renames the v2 chain tables to `<table>_v2_archive` (kept read-only for
//!    audit; never deleted),
//! 2. creates fresh v3 tables, indexes and the `finality_halt` table,
//! 3. preserves operator `meta` keys, moves any v2 `finality_halt` record to
//!    `finality_halt_v2_archive`, clears chain state keys (`tip_hash`,
//!    `tip_height`, `chain_id`) so the node resyncs from the v3 genesis, and
//! 4. sets `schema_version = 3` and records `schema_migrated_from = 2`.
//!
//! Schema 1 (v0.1.0) databases are rejected outright.
//!
//! `set_canonical_chain` runs in one SQLite transaction, so a crash during a
//! reorg leaves either the old or the new active state, never a partial one.

#![forbid(unsafe_code)]

use kostacon_core::mempool::{
    trim_replaced_by_history, MempoolSnapshot, MempoolSnapshotEntry, MEMPOOL_SNAPSHOT_VERSION,
};
use kostacon_core::params::{COINBASE_MATURITY, DECOY_MIN_AGE_BLOCKS};
use kostacon_core::storage::{FinalityHaltRecord, PeerScoreRecord, Storage};
use kostacon_core::types::{Block, Hash32};
use kostacon_core::CoreError;
use kostacon_crypto::hash::{decompress_non_identity, hex_decode_32, hex_encode};
use kostacon_crypto::{BulletproofRangeProof, Commitment, RangeProof, RangeProofScheme};
use rusqlite::{params, Connection, OptionalExtension};
use std::path::Path;
use std::sync::Mutex;

/// Current storage schema version written by v0.6.0.
pub const SCHEMA_VERSION: &str = "4";
/// Schema version written by KoStacon v0.3.0-v0.5.x. Migrated in place with
/// [`SqliteStorage::migrate_v3_to_v4`].
pub const SCHEMA_VERSION_V0_3: &str = "3";
/// Schema version written by KoStacon v0.2.0. Migrated explicitly with
/// [`SqliteStorage::migrate_v2_to_v3`] (which now lands directly on schema 4).
pub const SCHEMA_VERSION_V0_2: &str = "2";
/// Schema version written by KoStacon v0.1.0. Rejected with an explicit error.
pub const SCHEMA_VERSION_V0_1: &str = "1";
/// Suffix of archived v0.2.0 chain tables created by `migrate_v2_to_v3`.
pub const V2_ARCHIVE_SUFFIX: &str = "_v2_archive";

/// Outcome of [`SqliteStorage::migrate_v3_to_v4`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct V3ToV4Report {
    pub blocks_preserved: u64,
    pub transactions_preserved: u64,
    pub outputs_preserved: u64,
    pub key_images_preserved: u64,
    pub finality_halt_preserved: bool,
    pub mempool_table_created: bool,
    pub peer_scores_table_created: bool,
}

/// Outcome of [`SqliteStorage::migrate_v2_to_v3`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MigrationReport {
    pub archived_blocks: u64,
    pub archived_transactions: u64,
    pub archived_canonical: u64,
    pub archived_outputs: u64,
    pub archived_key_images: u64,
    /// True if the v2 database carried a finality halt record (preserved under
    /// the `finality_halt_v2_archive` meta key).
    pub archived_finality_halt: bool,
    /// Operator meta keys preserved verbatim across the migration.
    pub preserved_meta_keys: Vec<String>,
}

pub struct SqliteStorage {
    conn: Mutex<Connection>,
}

fn storage_err(e: impl std::fmt::Display) -> CoreError {
    CoreError::Storage(e.to_string())
}

/// Schema v4 = v3 chain tables + v0.6.0 mempool / peer-score tables.
const V4_SCHEMA_SQL: &str = r#"
CREATE TABLE IF NOT EXISTS mempool (
    txid TEXT PRIMARY KEY,
    fee_tier INTEGER NOT NULL,
    received_at INTEGER NOT NULL,
    seq INTEGER NOT NULL,
    bytes INTEGER NOT NULL,
    data BLOB NOT NULL
);
CREATE TABLE IF NOT EXISTS peer_scores (
    addr TEXT PRIMARY KEY,
    score INTEGER NOT NULL,
    events INTEGER NOT NULL,
    banned_until INTEGER NOT NULL,
    updated_at INTEGER NOT NULL
);
CREATE TABLE IF NOT EXISTS schema_migrations (
    version INTEGER PRIMARY KEY,
    applied_at INTEGER NOT NULL,
    note TEXT NOT NULL
);
"#;

const V3_SCHEMA_SQL: &str = r#"
CREATE TABLE IF NOT EXISTS blocks (
    hash TEXT PRIMARY KEY,
    height INTEGER NOT NULL,
    parent_hash TEXT NOT NULL,
    data BLOB NOT NULL,
    pouw_root BLOB NOT NULL DEFAULT X'0000000000000000000000000000000000000000000000000000000000000000'
);
CREATE TABLE IF NOT EXISTS transactions (
    block_hash TEXT NOT NULL,
    tx_index INTEGER NOT NULL,
    txid TEXT NOT NULL,
    data BLOB NOT NULL,
    PRIMARY KEY (block_hash, tx_index)
);
CREATE TABLE IF NOT EXISTS canonical (
    height INTEGER PRIMARY KEY,
    hash TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS outputs (
    txid TEXT NOT NULL,
    idx INTEGER NOT NULL,
    stealth_pub BLOB NOT NULL,
    commitment BLOB NOT NULL,
    height INTEGER NOT NULL,
    coinbase INTEGER NOT NULL,
    unlock_height INTEGER NOT NULL,
    enc_amount BLOB NOT NULL DEFAULT X'',
    range_proof BLOB,
    PRIMARY KEY (txid, idx)
);
CREATE TABLE IF NOT EXISTS key_images (
    key_image BLOB PRIMARY KEY,
    txid TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS finality_halt (
    id INTEGER PRIMARY KEY CHECK (id = 1),
    reason TEXT NOT NULL,
    block_hash TEXT,
    height INTEGER,
    detected_at INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_blocks_height ON blocks(height);
CREATE INDEX IF NOT EXISTS idx_blocks_parent ON blocks(parent_hash);
-- Partial index over PoUW blocks (non-zero pouw_root).
CREATE INDEX IF NOT EXISTS idx_blocks_pouw ON blocks(height) WHERE pouw_root != X'0000000000000000000000000000000000000000000000000000000000000000';
CREATE INDEX IF NOT EXISTS idx_transactions_txid ON transactions(txid);
CREATE INDEX IF NOT EXISTS idx_outputs_height ON outputs(height);
CREATE INDEX IF NOT EXISTS idx_outputs_unlock_height ON outputs(unlock_height, height);
CREATE INDEX IF NOT EXISTS idx_outputs_height_unlock ON outputs(height, unlock_height);
CREATE INDEX IF NOT EXISTS idx_outputs_commitment ON outputs(commitment);
CREATE INDEX IF NOT EXISTS idx_key_images_txid ON key_images(txid);
"#;

const V2_INDEXES_TO_DROP: &[&str] = &[
    "idx_blocks_height",
    "idx_blocks_parent",
    "idx_transactions_txid",
    "idx_outputs_height",
    "idx_outputs_commitment",
    "idx_key_images_txid",
];

const V2_CHAIN_TABLES: &[&str] = &[
    "blocks",
    "transactions",
    "canonical",
    "outputs",
    "key_images",
];

fn table_exists(conn: &Connection, name: &str) -> Result<bool, CoreError> {
    conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name=?1)",
        params![name],
        |r| r.get::<_, i64>(0),
    )
    .map(|v| v != 0)
    .map_err(storage_err)
}

fn table_row_count(conn: &Connection, name: &str) -> Result<u64, CoreError> {
    conn.query_row(&format!("SELECT COUNT(*) FROM {name}"), [], |r| {
        r.get::<_, i64>(0)
    })
    .map(|v| v as u64)
    .map_err(storage_err)
}

fn read_schema_version(conn: &Connection) -> Result<Option<String>, CoreError> {
    conn.query_row(
        "SELECT value FROM meta WHERE key='schema_version'",
        [],
        |r| r.get(0),
    )
    .optional()
    .map_err(storage_err)
}

#[allow(dead_code)]
fn create_v3_objects(conn: &Connection) -> Result<(), CoreError> {
    conn.execute_batch(V3_SCHEMA_SQL).map_err(storage_err)
}

/// Create the full current (schema 4) object set, idempotently.
fn create_schema_objects(conn: &Connection) -> Result<(), CoreError> {
    conn.execute_batch(V3_SCHEMA_SQL).map_err(storage_err)?;
    conn.execute_batch(V4_SCHEMA_SQL).map_err(storage_err)
}

fn unix_now_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

impl SqliteStorage {
    pub fn open(path: impl AsRef<Path>) -> Result<Self, CoreError> {
        let conn = Connection::open(path).map_err(storage_err)?;
        conn.pragma_update(None, "journal_mode", "WAL")
            .map_err(storage_err)?;
        conn.pragma_update(None, "synchronous", "NORMAL")
            .map_err(storage_err)?;
        let s = Self {
            conn: Mutex::new(conn),
        };
        s.init_schema()?;
        Ok(s)
    }

    pub fn open_in_memory() -> Result<Self, CoreError> {
        let conn = Connection::open_in_memory().map_err(storage_err)?;
        let s = Self {
            conn: Mutex::new(conn),
        };
        s.init_schema()?;
        Ok(s)
    }

    fn init_schema(&self) -> Result<(), CoreError> {
        let conn = self
            .conn
            .lock()
            .map_err(|_| CoreError::Storage("storage mutex poisoned".into()))?;
        conn.execute_batch(
            r#"
            CREATE TABLE IF NOT EXISTS meta (
                key TEXT PRIMARY KEY,
                value TEXT NOT NULL
            );
            "#,
        )
        .map_err(storage_err)?;
        let existing = read_schema_version(&conn)?;
        match existing.as_deref() {
            None => {
                // A database with chain tables but no schema_version is not a
                // database this build created; refuse to guess its format.
                if table_exists(&conn, "blocks")? {
                    return Err(CoreError::Storage(
                        "database has no schema_version meta key but already contains chain tables; refusing to open (export/resync from genesis)".into(),
                    ));
                }
                create_schema_objects(&conn)?;
                conn.execute(
                    "INSERT OR REPLACE INTO meta(key, value) VALUES('schema_version', ?1)",
                    params![SCHEMA_VERSION],
                )
                .map_err(storage_err)?;
            }
            Some(SCHEMA_VERSION) => {
                create_schema_objects(&conn)?;
            }
            Some(SCHEMA_VERSION_V0_3) => {
                return Err(CoreError::Storage(
                    "storage schema version 3 belongs to KoStacon v0.3.0-v0.5.x and is upgraded in place by v0.6.0 \
                     (adds the mempool, peer_scores and schema_migrations tables; chain data is preserved); run the \
                     explicit migration `SqliteStorage::migrate_v3_to_v4(path)` (kostacond `--migrate-storage`)"
                        .into(),
                ));
            }
            Some(SCHEMA_VERSION_V0_2) => {
                return Err(CoreError::Storage(format!(
                    "storage schema version 2 belongs to KoStacon v0.2.0 and cannot be opened directly by v0.6.0 \
                     (genesis, transaction format and header hash domain changed); run the explicit migration \
                     `SqliteStorage::migrate_v2_to_v3(path)` (kostacond `--migrate-storage`) which archives the \
                     v0.2.0 chain tables to `*{V2_ARCHIVE_SUFFIX}` and lets the node resync from the v0.3.0 genesis; \
                     wallet.json is upgraded separately on load"
                )));
            }
            Some(SCHEMA_VERSION_V0_1) => {
                return Err(CoreError::Storage(
                    "storage schema version 1 belongs to KoStacon v0.1.0 and is incompatible with v0.3.0 \
                     (commitments, CLSAG signatures, Bulletproofs, header hashes and genesis changed); \
                     there is no in-place migration: remove the old database, resync from the v0.3.0 genesis \
                     and restore wallets from their BIP39 seed phrase"
                        .to_string(),
                ));
            }
            Some(other) => {
                return Err(CoreError::Storage(format!(
                    "unsupported storage schema version {other} (this build supports {SCHEMA_VERSION})"
                )));
            }
        }
        Ok(())
    }

    /// Explicit schema migration from KoStacon v0.2.0 (schema 2) to v0.3.0
    /// (schema 3). Runs in a single SQLite transaction. See the module docs for
    /// details; returns the row counts of the archived v2 tables.
    pub fn migrate_v2_to_v3(path: impl AsRef<Path>) -> Result<MigrationReport, CoreError> {
        let mut conn = Connection::open(path.as_ref()).map_err(storage_err)?;
        conn.pragma_update(None, "journal_mode", "WAL")
            .map_err(storage_err)?;
        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS meta (key TEXT PRIMARY KEY, value TEXT NOT NULL);",
        )
        .map_err(storage_err)?;
        let version = read_schema_version(&conn)?;
        match version.as_deref() {
            Some(SCHEMA_VERSION_V0_2) => {}
            Some(SCHEMA_VERSION) => {
                return Err(CoreError::Storage(
                    "database is already at the current storage schema version 4; nothing to migrate".into(),
                ))
            }
            Some(SCHEMA_VERSION_V0_3) => {
                return Err(CoreError::Storage(
                    "database is at schema version 3; run `SqliteStorage::migrate_v3_to_v4` (in-place upgrade, chain data preserved) instead of the v2 archive migration".into(),
                ))
            }
            Some(SCHEMA_VERSION_V0_1) => {
                return Err(CoreError::Storage(
                    "storage schema version 1 (v0.1.0) has no in-place migration; resync from the v0.3.0 genesis".into(),
                ))
            }
            other => {
                return Err(CoreError::Storage(format!(
                    "expected storage schema version 2 for migration, found {other:?}"
                )))
            }
        }
        let tx = conn.transaction().map_err(storage_err)?;
        let mut report = MigrationReport::default();
        // Drop v2 index names first: SQLite keeps index names attached to
        // renamed tables and the v3 schema reuses those names.
        for idx in V2_INDEXES_TO_DROP {
            tx.execute_batch(&format!("DROP INDEX IF EXISTS {idx};"))
                .map_err(storage_err)?;
        }
        for table in V2_CHAIN_TABLES {
            if !table_exists(&tx, table)? {
                continue;
            }
            let archive = format!("{table}{V2_ARCHIVE_SUFFIX}");
            if table_exists(&tx, &archive)? {
                return Err(CoreError::Storage(format!(
                    "cannot migrate: archive table {archive} already exists"
                )));
            }
            let count = table_row_count(&tx, table)?;
            match *table {
                "blocks" => report.archived_blocks = count,
                "transactions" => report.archived_transactions = count,
                "canonical" => report.archived_canonical = count,
                "outputs" => report.archived_outputs = count,
                "key_images" => report.archived_key_images = count,
                _ => {}
            }
            tx.execute_batch(&format!("ALTER TABLE {table} RENAME TO {archive};"))
                .map_err(storage_err)?;
        }
        // Create the fresh current schema (blocks/outputs no longer exist here).
        create_schema_objects(&tx)?;
        // Preserve operator meta keys; drop chain-state keys and archive the
        // v2 finality halt record rather than carrying a halt into a chain that
        // is about to be resynced from genesis.
        let meta_rows: Vec<(String, String)> = {
            let mut stmt = tx
                .prepare("SELECT key, value FROM meta WHERE key != 'schema_version'")
                .map_err(storage_err)?;
            let rows = stmt
                .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))
                .map_err(storage_err)?;
            let mut out = Vec::new();
            for row in rows {
                out.push(row.map_err(storage_err)?);
            }
            out
        };
        for (key, value) in meta_rows {
            match key.as_str() {
                "tip_hash" | "tip_height" | "chain_id" => {
                    tx.execute("DELETE FROM meta WHERE key=?1", params![key])
                        .map_err(storage_err)?;
                }
                "finality_halt" if !value.trim().is_empty() => {
                    tx.execute(
                        "INSERT OR REPLACE INTO meta(key, value) VALUES('finality_halt_v2_archive', ?1)",
                        params![value],
                    )
                    .map_err(storage_err)?;
                    tx.execute("DELETE FROM meta WHERE key='finality_halt'", [])
                        .map_err(storage_err)?;
                    report.archived_finality_halt = true;
                }
                "finality_halt" => {
                    tx.execute("DELETE FROM meta WHERE key='finality_halt'", [])
                        .map_err(storage_err)?;
                }
                other => report.preserved_meta_keys.push(other.to_string()),
            }
        }
        tx.execute(
            "INSERT OR REPLACE INTO meta(key, value) VALUES('schema_version', ?1)",
            params![SCHEMA_VERSION],
        )
        .map_err(storage_err)?;
        tx.execute(
            "INSERT OR REPLACE INTO meta(key, value) VALUES('schema_migrated_from', ?1)",
            params![SCHEMA_VERSION_V0_2],
        )
        .map_err(storage_err)?;
        tx.execute(
            "INSERT OR REPLACE INTO meta(key, value) VALUES('schema_migration_archive_suffix', ?1)",
            params![V2_ARCHIVE_SUFFIX],
        )
        .map_err(storage_err)?;
        tx.execute(
            "INSERT OR REPLACE INTO schema_migrations(version, applied_at, note) VALUES(4, ?1, ?2)",
            params![
                unix_now_secs() as i64,
                "migrate_v2_to_v3: v2 chain tables archived, fresh v4 chain tables created"
            ],
        )
        .map_err(storage_err)?;
        tx.commit().map_err(storage_err)?;
        Ok(report)
    }

    /// In-place schema migration from KoStacon v0.5.x (schema 3) to v0.6.0
    /// (schema 4). Additive and atomic: chain tables (`blocks`, `transactions`,
    /// `canonical`, `outputs`, `key_images`), the finality halt record and all
    /// operator meta keys are preserved verbatim; only the new `mempool`,
    /// `peer_scores` and `schema_migrations` tables are created. The node can
    /// therefore resume on the same chain without resyncing.
    pub fn migrate_v3_to_v4(path: impl AsRef<Path>) -> Result<V3ToV4Report, CoreError> {
        let mut conn = Connection::open(path.as_ref()).map_err(storage_err)?;
        conn.pragma_update(None, "journal_mode", "WAL")
            .map_err(storage_err)?;
        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS meta (key TEXT PRIMARY KEY, value TEXT NOT NULL);",
        )
        .map_err(storage_err)?;
        let version = read_schema_version(&conn)?;
        match version.as_deref() {
            Some(SCHEMA_VERSION_V0_3) => {}
            Some(SCHEMA_VERSION) => {
                return Err(CoreError::Storage(
                    "database is already at storage schema version 4; nothing to migrate".into(),
                ))
            }
            other => {
                return Err(CoreError::Storage(format!(
                    "expected storage schema version 3 for v3->v4 migration, found {other:?}"
                )))
            }
        }
        let tx = conn.transaction().map_err(storage_err)?;
        let mut report = V3ToV4Report::default();
        // Count what is preserved (diagnostic evidence that nothing was lost).
        for (table, slot) in [
            ("blocks", &mut report.blocks_preserved),
            ("transactions", &mut report.transactions_preserved),
            ("outputs", &mut report.outputs_preserved),
            ("key_images", &mut report.key_images_preserved),
        ] {
            if table_exists(&tx, table)? {
                *slot = table_row_count(&tx, table)?;
            }
        }
        report.finality_halt_preserved = tx
            .query_row("SELECT COUNT(*) FROM finality_halt WHERE id = 1", [], |r| {
                r.get::<_, i64>(0)
            })
            .map(|n| n > 0)
            .unwrap_or(false);
        let had_mempool = table_exists(&tx, "mempool")?;
        let had_peer_scores = table_exists(&tx, "peer_scores")?;
        tx.execute_batch(V4_SCHEMA_SQL).map_err(storage_err)?;
        report.mempool_table_created = !had_mempool;
        report.peer_scores_table_created = !had_peer_scores;
        tx.execute(
            "INSERT OR REPLACE INTO schema_migrations(version, applied_at, note) VALUES(4, ?1, ?2)",
            params![
                unix_now_secs() as i64,
                "migrate_v3_to_v4: additive mempool/peer_scores/schema_migrations tables"
            ],
        )
        .map_err(storage_err)?;
        tx.execute(
            "INSERT OR REPLACE INTO meta(key, value) VALUES('schema_version', ?1)",
            params![SCHEMA_VERSION],
        )
        .map_err(storage_err)?;
        tx.execute(
            "INSERT OR REPLACE INTO meta(key, value) VALUES('schema_migrated_from', ?1)",
            params![SCHEMA_VERSION_V0_3],
        )
        .map_err(storage_err)?;
        tx.commit().map_err(storage_err)?;
        Ok(report)
    }

    /// Run SQLite's `PRAGMA integrity_check` plus v0.3.0 semantic checks over
    /// every stored block, output commitment, Bulletproof range proof, key
    /// image and the persistent finality halt row. Returns `"ok"` only when
    /// all checks pass.
    pub fn check_integrity(&self) -> Result<String, CoreError> {
        let conn = self
            .conn
            .lock()
            .map_err(|_| CoreError::Storage("storage mutex poisoned".into()))?;
        // 1. SQLite structural integrity.
        let pragma: Vec<String> = {
            let mut stmt = conn
                .prepare("PRAGMA integrity_check")
                .map_err(storage_err)?;
            let rows = stmt
                .query_map([], |r| r.get::<_, String>(0))
                .map_err(storage_err)?;
            let mut out = Vec::new();
            for row in rows {
                out.push(row.map_err(storage_err)?);
            }
            out
        };
        if pragma.len() != 1 || pragma[0] != "ok" {
            return Err(CoreError::Storage(format!(
                "sqlite integrity_check failed: {}",
                pragma.join("; ")
            )));
        }
        // 2. Schema version.
        let version = read_schema_version(&conn)?;
        if version.as_deref() != Some(SCHEMA_VERSION) {
            return Err(CoreError::Storage(format!(
                "schema_version is {version:?}, expected {SCHEMA_VERSION}"
            )));
        }
        // 3. Blocks: serialized block hash/height/parent/pouw_root must match
        // the denormalized columns, and the JSON must round-trip as a Block.
        {
            let mut stmt = conn
                .prepare("SELECT hash, height, parent_hash, data, pouw_root FROM blocks")
                .map_err(storage_err)?;
            let rows = stmt
                .query_map([], |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, i64>(1)?,
                        r.get::<_, String>(2)?,
                        r.get::<_, Vec<u8>>(3)?,
                        r.get::<_, Vec<u8>>(4)?,
                    ))
                })
                .map_err(storage_err)?;
            for row in rows {
                let (hash, height, parent, data, pouw_root) = row.map_err(storage_err)?;
                if pouw_root.len() != 32 {
                    return Err(CoreError::Storage(format!(
                        "block {hash}: pouw_root column has {} bytes, expected 32",
                        pouw_root.len()
                    )));
                }
                let block: Block = serde_json::from_slice(&data).map_err(|e| {
                    CoreError::Storage(format!("block {hash}: undecodable block data: {e}"))
                })?;
                if hex_encode(&block.hash()) != hash {
                    return Err(CoreError::Storage(format!(
                        "block {hash}: stored hash does not match header hash {}",
                        hex_encode(&block.hash())
                    )));
                }
                if block.header.height as i64 != height {
                    return Err(CoreError::Storage(format!(
                        "block {hash}: stored height {height} != header height {}",
                        block.header.height
                    )));
                }
                if hex_encode(&block.header.prev_hash) != parent {
                    return Err(CoreError::Storage(format!(
                        "block {hash}: stored parent_hash does not match header prev_hash"
                    )));
                }
                if block.header.pouw_root.as_slice() != pouw_root.as_slice() {
                    return Err(CoreError::Storage(format!(
                        "block {hash}: stored pouw_root does not match header pouw_root"
                    )));
                }
            }
        }
        // 4. Canonical chain: contiguous heights starting at 0, every hash in
        // blocks, count consistent with meta tip_height.
        {
            let mut stmt = conn
                .prepare("SELECT height, hash FROM canonical ORDER BY height ASC")
                .map_err(storage_err)?;
            let rows = stmt
                .query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))
                .map_err(storage_err)?;
            let mut count = 0i64;
            for (expected, row) in rows.enumerate() {
                let (height, hash) = row.map_err(storage_err)?;
                if height != expected as i64 {
                    return Err(CoreError::Storage(format!(
                        "canonical table is not contiguous: expected height {expected}, found {height}"
                    )));
                }
                let exists: i64 = conn
                    .query_row(
                        "SELECT COUNT(*) FROM blocks WHERE hash=?1",
                        params![hash],
                        |r| r.get(0),
                    )
                    .map_err(storage_err)?;
                if exists != 1 {
                    return Err(CoreError::Storage(format!(
                        "canonical height {height} references missing block {hash}"
                    )));
                }
                count += 1;
            }
            let tip_height: Option<String> = conn
                .query_row("SELECT value FROM meta WHERE key='tip_height'", [], |r| {
                    r.get(0)
                })
                .optional()
                .map_err(storage_err)?;
            if let Some(t) = tip_height {
                let tip: i64 = t.parse().map_err(|_| {
                    CoreError::Storage(format!("meta tip_height is not a number: {t}"))
                })?;
                if tip + 1 != count {
                    return Err(CoreError::Storage(format!(
                        "canonical height count mismatch: meta tip_height={tip} but canonical has {count} rows"
                    )));
                }
            }
        }
        // 5. Outputs: commitments decode to non-identity Ristretto points, range
        // proofs are well formed and verify against those commitments, unlock
        // height follows the v0.3.0 maturity rule.
        {
            let mut stmt = conn
                .prepare(
                    "SELECT txid, idx, stealth_pub, commitment, height, coinbase, unlock_height, enc_amount, range_proof \
                     FROM outputs ORDER BY height ASC, txid ASC, idx ASC",
                )
                .map_err(storage_err)?;
            let rows = stmt
                .query_map([], |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, i64>(1)?,
                        r.get::<_, Vec<u8>>(2)?,
                        r.get::<_, Vec<u8>>(3)?,
                        r.get::<_, i64>(4)?,
                        r.get::<_, i64>(5)?,
                        r.get::<_, i64>(6)?,
                        r.get::<_, Vec<u8>>(7)?,
                        r.get::<_, Option<Vec<u8>>>(8)?,
                    ))
                })
                .map_err(storage_err)?;
            for row in rows {
                let (
                    txid,
                    idx,
                    stealth_pub,
                    commitment,
                    height,
                    coinbase,
                    unlock_height,
                    enc_amount,
                    range_proof,
                ) = row.map_err(storage_err)?;
                let label = format!("output {txid}:{idx}");
                if stealth_pub.len() != 32 {
                    return Err(CoreError::Storage(format!(
                        "{label}: stealth_pub has {} bytes, expected 32",
                        stealth_pub.len()
                    )));
                }
                if enc_amount.len() != 8 {
                    return Err(CoreError::Storage(format!(
                        "{label}: enc_amount has {} bytes, expected 8",
                        enc_amount.len()
                    )));
                }
                if !(0..=1).contains(&coinbase) {
                    return Err(CoreError::Storage(format!(
                        "{label}: coinbase flag {coinbase} is not 0/1"
                    )));
                }
                let expected_unlock = height.saturating_add(COINBASE_MATURITY as i64);
                if unlock_height != expected_unlock {
                    return Err(CoreError::Storage(format!(
                        "{label}: unlock_height {unlock_height} != height {height} + {COINBASE_MATURITY}"
                    )));
                }
                if commitment.len() != 32 {
                    return Err(CoreError::Storage(format!(
                        "{label}: commitment has {} bytes, expected 32",
                        commitment.len()
                    )));
                }
                let mut cbytes = [0u8; 32];
                cbytes.copy_from_slice(&commitment);
                decompress_non_identity(&cbytes).map_err(|e| {
                    CoreError::Storage(format!("{label}: invalid commitment point: {e}"))
                })?;
                let Some(rp_bytes) = range_proof else {
                    return Err(CoreError::Storage(format!("{label}: missing range proof")));
                };
                let proof: RangeProof = serde_json::from_slice(&rp_bytes).map_err(|e| {
                    CoreError::Storage(format!("{label}: undecodable range proof: {e}"))
                })?;
                if !proof.is_well_formed() {
                    return Err(CoreError::Storage(format!(
                        "{label}: range proof is not well formed"
                    )));
                }
                let comm = Commitment::from_bytes(cbytes);
                if !BulletproofRangeProof::verify(&comm, &proof) {
                    return Err(CoreError::Storage(format!(
                        "{label}: range proof does not verify against commitment"
                    )));
                }
            }
        }
        // 6. Key images: 32 bytes, valid non-identity Ristretto points, each
        // referenced by a stored transaction that actually contains it.
        {
            let mut stmt = conn
                .prepare(
                    "SELECT k.key_image, k.txid, t.data FROM key_images k \
                     LEFT JOIN transactions t ON t.txid = k.txid AND t.block_hash IN (SELECT hash FROM canonical)",
                )
                .map_err(storage_err)?;
            let rows = stmt
                .query_map([], |r| {
                    Ok((
                        r.get::<_, Vec<u8>>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, Option<Vec<u8>>>(2)?,
                    ))
                })
                .map_err(storage_err)?;
            for row in rows {
                let (ki, txid, tx_data) = row.map_err(storage_err)?;
                if ki.len() != 32 {
                    return Err(CoreError::Storage(format!(
                        "key image for txid {txid} has {} bytes, expected 32",
                        ki.len()
                    )));
                }
                let mut kbytes = [0u8; 32];
                kbytes.copy_from_slice(&ki);
                decompress_non_identity(&kbytes).map_err(|e| {
                    CoreError::Storage(format!(
                        "key image {}: invalid point: {e}",
                        hex_encode(&kbytes)
                    ))
                })?;
                let Some(tx_data) = tx_data else {
                    return Err(CoreError::Storage(format!(
                        "key image {} references transaction {txid} missing from the canonical chain",
                        hex_encode(&kbytes)
                    )));
                };
                let tx_obj: kostacon_core::types::Transaction = serde_json::from_slice(&tx_data)
                    .map_err(|e| {
                        CoreError::Storage(format!(
                            "key image {}: transaction {txid} undecodable: {e}",
                            hex_encode(&kbytes)
                        ))
                    })?;
                if !tx_obj.inputs.iter().any(|i| i.key_image == kbytes) {
                    return Err(CoreError::Storage(format!(
                        "key image {} not found in transaction {txid}",
                        hex_encode(&kbytes)
                    )));
                }
            }
        }
        // 7. Finality halt table: at most one row (id = 1 enforced by CHECK)
        // and it must decode into a FinalityHaltRecord.
        {
            let row: Option<(String, Option<String>, Option<i64>, i64)> = conn
                .query_row(
                    "SELECT reason, block_hash, height, detected_at FROM finality_halt WHERE id = 1",
                    [],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
                )
                .optional()
                .map_err(storage_err)?;
            if let Some((reason, _, height, detected_at)) = row {
                if reason.trim().is_empty() {
                    return Err(CoreError::Storage(
                        "finality_halt row has an empty reason".into(),
                    ));
                }
                if height.is_some_and(|h| h < 0) {
                    return Err(CoreError::Storage(
                        "finality_halt row has a negative height".into(),
                    ));
                }
                if detected_at < 0 {
                    return Err(CoreError::Storage(
                        "finality_halt row has a negative detected_at".into(),
                    ));
                }
            }
        }
        Ok("ok".into())
    }

    /// Prune non-canonical side-branch blocks (and their transactions) below
    /// `below_height`. Canonical blocks and the `outputs` history used as
    /// decoys are retained. Runs in one SQLite transaction and returns the
    /// number of removed blocks.
    pub fn prune_noncanonical_below(&self, below_height: u64) -> Result<usize, CoreError> {
        let mut conn = self
            .conn
            .lock()
            .map_err(|_| CoreError::Storage("storage mutex poisoned".into()))?;
        let tx = conn.transaction().map_err(storage_err)?;
        let removed = tx
            .execute(
                "DELETE FROM blocks WHERE height < ?1 AND hash NOT IN (SELECT hash FROM canonical)",
                params![below_height as i64],
            )
            .map_err(storage_err)?;
        tx.execute(
            "DELETE FROM transactions WHERE block_hash NOT IN (SELECT hash FROM blocks)",
            [],
        )
        .map_err(storage_err)?;
        tx.commit().map_err(storage_err)?;
        Ok(removed)
    }

    /// Extra diagnostic helper: count outputs in canonical state table.
    pub fn canonical_output_count(&self) -> Result<u64, CoreError> {
        let conn = self
            .conn
            .lock()
            .map_err(|_| CoreError::Storage("storage mutex poisoned".into()))?;
        conn.query_row("SELECT COUNT(*) FROM outputs", [], |r| r.get::<_, i64>(0))
            .map(|v| v as u64)
            .map_err(storage_err)
    }

    /// Extra diagnostic helper: count key images in canonical state table.
    pub fn canonical_key_image_count(&self) -> Result<u64, CoreError> {
        let conn = self
            .conn
            .lock()
            .map_err(|_| CoreError::Storage("storage mutex poisoned".into()))?;
        conn.query_row("SELECT COUNT(*) FROM key_images", [], |r| {
            r.get::<_, i64>(0)
        })
        .map(|v| v as u64)
        .map_err(storage_err)
    }

    /// Decoy-selection helper backed by `idx_outputs_unlock_height`: returns
    /// `(txid, output_index, height)` for canonical outputs that are mature
    /// at `tip_height` (age >= `min_age_blocks`, never below
    /// `DECOY_MIN_AGE_BLOCKS`, and unlocked). Spent outputs are kept (as
    /// consensus decoys require) вЂ” callers exclude real inputs themselves.
    pub fn decoy_candidates(
        &self,
        tip_height: u64,
        min_age_blocks: u64,
    ) -> Result<Vec<(String, u32, u64)>, CoreError> {
        let min_age = min_age_blocks.max(DECOY_MIN_AGE_BLOCKS);
        if tip_height < min_age {
            return Ok(Vec::new());
        }
        let max_height = (tip_height - min_age) as i64;
        let conn = self
            .conn
            .lock()
            .map_err(|_| CoreError::Storage("storage mutex poisoned".into()))?;
        let mut stmt = conn
            .prepare(
                "SELECT txid, idx, height FROM outputs \
                 WHERE height <= ?1 AND unlock_height <= ?2 \
                 ORDER BY height ASC, txid ASC, idx ASC",
            )
            .map_err(storage_err)?;
        let rows = stmt
            .query_map(params![max_height, tip_height as i64], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, i64>(1)?,
                    r.get::<_, i64>(2)?,
                ))
            })
            .map_err(storage_err)?;
        let mut out = Vec::new();
        for row in rows {
            let (txid, idx, height) = row.map_err(storage_err)?;
            out.push((txid, idx as u32, height as u64));
        }
        Ok(out)
    }

    /// Return the persisted finality halt record (from the `finality_halt`
    /// table), if any.
    pub fn finality_halt_record(&self) -> Result<Option<FinalityHaltRecord>, CoreError> {
        let conn = self
            .conn
            .lock()
            .map_err(|_| CoreError::Storage("storage mutex poisoned".into()))?;
        conn.query_row(
            "SELECT reason, block_hash, height, detected_at FROM finality_halt WHERE id = 1",
            [],
            |r| {
                Ok(FinalityHaltRecord {
                    reason: r.get(0)?,
                    block_hash: r.get(1)?,
                    height: r.get::<_, Option<i64>>(2)?.map(|h| h.max(0) as u64),
                    detected_at: r.get::<_, i64>(3)?.max(0) as u64,
                })
            },
        )
        .optional()
        .map_err(storage_err)
    }

    /// True if the database is at schema version 3.
    pub fn schema_version(&self) -> Result<Option<String>, CoreError> {
        let conn = self
            .conn
            .lock()
            .map_err(|_| CoreError::Storage("storage mutex poisoned".into()))?;
        read_schema_version(&conn)
    }
}

impl Storage for SqliteStorage {
    fn load_all_blocks(&self) -> Result<Vec<Block>, CoreError> {
        let conn = self
            .conn
            .lock()
            .map_err(|_| CoreError::Storage("storage mutex poisoned".into()))?;
        let mut stmt = conn
            .prepare("SELECT data FROM blocks ORDER BY height ASC, rowid ASC")
            .map_err(storage_err)?;
        let rows = stmt
            .query_map([], |row| row.get::<_, Vec<u8>>(0))
            .map_err(storage_err)?;
        let mut blocks = Vec::new();
        for row in rows {
            let data = row.map_err(storage_err)?;
            let block: Block = serde_json::from_slice(&data).map_err(storage_err)?;
            blocks.push(block);
        }
        Ok(blocks)
    }

    fn load_tip_hash(&self) -> Result<Option<Hash32>, CoreError> {
        let conn = self
            .conn
            .lock()
            .map_err(|_| CoreError::Storage("storage mutex poisoned".into()))?;
        let value: Option<String> = conn
            .query_row("SELECT value FROM meta WHERE key='tip_hash'", [], |r| {
                r.get(0)
            })
            .optional()
            .map_err(storage_err)?;
        match value {
            None => Ok(None),
            Some(s) => Ok(Some(
                hex_decode_32(&s).map_err(|e| CoreError::Storage(e.to_string()))?,
            )),
        }
    }

    fn save_block(&self, block: &Block) -> Result<(), CoreError> {
        let hash = hex_encode(&block.hash());
        let parent = hex_encode(&block.header.prev_hash);
        let data = serde_json::to_vec(block).map_err(storage_err)?;
        let mut conn = self
            .conn
            .lock()
            .map_err(|_| CoreError::Storage("storage mutex poisoned".into()))?;
        let tx = conn.transaction().map_err(storage_err)?;
        tx.execute(
            "INSERT OR IGNORE INTO blocks(hash, height, parent_hash, data, pouw_root) VALUES(?1, ?2, ?3, ?4, ?5)",
            params![
                hash,
                block.header.height as i64,
                parent,
                data,
                block.header.pouw_root.as_slice()
            ],
        )
        .map_err(storage_err)?;
        for (idx, tx_obj) in block.transactions.iter().enumerate() {
            let txid = hex_encode(&tx_obj.txid());
            let tx_data = serde_json::to_vec(tx_obj).map_err(storage_err)?;
            tx.execute(
                "INSERT OR REPLACE INTO transactions(block_hash, tx_index, txid, data) VALUES(?1, ?2, ?3, ?4)",
                params![hash, idx as i64, txid, tx_data],
            )
            .map_err(storage_err)?;
        }
        tx.commit().map_err(storage_err)?;
        Ok(())
    }

    fn set_canonical_chain(&self, blocks: &[Block]) -> Result<(), CoreError> {
        let mut conn = self
            .conn
            .lock()
            .map_err(|_| CoreError::Storage("storage mutex poisoned".into()))?;
        let tx = conn.transaction().map_err(storage_err)?;
        tx.execute("DELETE FROM canonical", [])
            .map_err(storage_err)?;
        tx.execute("DELETE FROM outputs", []).map_err(storage_err)?;
        tx.execute("DELETE FROM key_images", [])
            .map_err(storage_err)?;
        for (index, block) in blocks.iter().enumerate() {
            if block.header.height as usize != index {
                return Err(CoreError::Storage(format!(
                    "canonical chain is not contiguous at index {index}: block height {}",
                    block.header.height
                )));
            }
            let hash = hex_encode(&block.hash());
            tx.execute(
                "INSERT INTO canonical(height, hash) VALUES(?1, ?2)",
                params![block.header.height as i64, hash],
            )
            .map_err(storage_err)?;
            for tx_obj in &block.transactions {
                let txid_hex = hex_encode(&tx_obj.txid());
                let coinbase = tx_obj.is_coinbase();
                for (i, out) in tx_obj.outputs.iter().enumerate() {
                    // v0.3.0: all outputs (coinbase and regular) unlock after
                    // COINBASE_MATURITY (10) blocks.
                    let unlock_height = block.header.height.saturating_add(COINBASE_MATURITY);
                    let range_proof = serde_json::to_vec(&out.range_proof).map_err(storage_err)?;
                    tx.execute(
                        "INSERT OR REPLACE INTO outputs(txid, idx, stealth_pub, commitment, height, coinbase, unlock_height, enc_amount, range_proof)
                         VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
                        params![
                            txid_hex,
                            i as i64,
                            out.stealth_pub.as_slice(),
                            out.commitment.as_bytes().as_slice(),
                            block.header.height as i64,
                            if coinbase { 1i64 } else { 0i64 },
                            unlock_height as i64,
                            out.enc_amount.as_slice(),
                            range_proof
                        ],
                    )
                    .map_err(storage_err)?;
                }
                for input in &tx_obj.inputs {
                    tx.execute(
                        "INSERT OR REPLACE INTO key_images(key_image, txid) VALUES(?1, ?2)",
                        params![input.key_image.as_slice(), txid_hex],
                    )
                    .map_err(storage_err)?;
                }
            }
        }
        let tip = blocks
            .last()
            .map(|b| hex_encode(&b.hash()))
            .ok_or_else(|| CoreError::Storage("canonical chain must not be empty".into()))?;
        tx.execute(
            "INSERT OR REPLACE INTO meta(key, value) VALUES('tip_hash', ?1)",
            params![tip],
        )
        .map_err(storage_err)?;
        tx.execute(
            "INSERT OR REPLACE INTO meta(key, value) VALUES('tip_height', ?1)",
            params![(blocks.len() as u64).saturating_sub(1).to_string()],
        )
        .map_err(storage_err)?;
        tx.execute(
            "INSERT OR REPLACE INTO meta(key, value) VALUES('chain_id', ?1)",
            params![hex_encode(&blocks[0].hash())],
        )
        .map_err(storage_err)?;
        tx.commit().map_err(storage_err)?;
        Ok(())
    }

    fn get_meta(&self, key: &str) -> Result<Option<String>, CoreError> {
        let conn = self
            .conn
            .lock()
            .map_err(|_| CoreError::Storage("storage mutex poisoned".into()))?;
        conn.query_row("SELECT value FROM meta WHERE key=?1", params![key], |r| {
            r.get(0)
        })
        .optional()
        .map_err(storage_err)
    }

    fn integrity_check(&self) -> Result<String, CoreError> {
        SqliteStorage::check_integrity(self)
    }

    fn prune_noncanonical_below(&self, below_height: u64) -> Result<usize, CoreError> {
        SqliteStorage::prune_noncanonical_below(self, below_height)
    }

    fn set_meta(&self, key: &str, value: &str) -> Result<(), CoreError> {
        let conn = self
            .conn
            .lock()
            .map_err(|_| CoreError::Storage("storage mutex poisoned".into()))?;
        conn.execute(
            "INSERT OR REPLACE INTO meta(key, value) VALUES(?1, ?2)",
            params![key, value],
        )
        .map_err(storage_err)?;
        Ok(())
    }

    fn save_finality_halt(&self, record: &FinalityHaltRecord) -> Result<(), CoreError> {
        let mut conn = self
            .conn
            .lock()
            .map_err(|_| CoreError::Storage("storage mutex poisoned".into()))?;
        let json = serde_json::to_string(record)
            .map_err(|e| CoreError::Storage(format!("serialize finality halt: {e}")))?;
        let tx = conn.transaction().map_err(storage_err)?;
        tx.execute(
            "INSERT OR REPLACE INTO finality_halt(id, reason, block_hash, height, detected_at) VALUES(1, ?1, ?2, ?3, ?4)",
            params![
                record.reason,
                record.block_hash,
                record.height.map(|h| h as i64),
                record.detected_at as i64
            ],
        )
        .map_err(storage_err)?;
        // Mirror the record under the meta key so operators inspecting the DB
        // or alternative backends see the same JSON representation.
        tx.execute(
            "INSERT OR REPLACE INTO meta(key, value) VALUES('finality_halt', ?1)",
            params![json],
        )
        .map_err(storage_err)?;
        tx.commit().map_err(storage_err)?;
        Ok(())
    }

    fn load_finality_halt(&self) -> Result<Option<FinalityHaltRecord>, CoreError> {
        // The table is authoritative for SQLite; fall back to the meta key if
        // a record was written by an older code path before the table existed.
        if let Some(record) = self.finality_halt_record()? {
            return Ok(Some(record));
        }
        let conn = self
            .conn
            .lock()
            .map_err(|_| CoreError::Storage("storage mutex poisoned".into()))?;
        let value: Option<String> = conn
            .query_row(
                "SELECT value FROM meta WHERE key='finality_halt'",
                [],
                |r| r.get(0),
            )
            .optional()
            .map_err(storage_err)?;
        match value {
            Some(s) if !s.trim().is_empty() => serde_json::from_str(&s)
                .map(Some)
                .map_err(|e| CoreError::Storage(format!("parse finality halt record: {e}"))),
            _ => Ok(None),
        }
    }

    fn clear_finality_halt(&self) -> Result<(), CoreError> {
        let mut conn = self
            .conn
            .lock()
            .map_err(|_| CoreError::Storage("storage mutex poisoned".into()))?;
        let tx = conn.transaction().map_err(storage_err)?;
        tx.execute("DELETE FROM finality_halt WHERE id = 1", [])
            .map_err(storage_err)?;
        tx.execute("DELETE FROM meta WHERE key='finality_halt'", [])
            .map_err(storage_err)?;
        tx.commit().map_err(storage_err)?;
        Ok(())
    }

    fn save_mempool_snapshot(&self, snapshot: &MempoolSnapshot) -> Result<(), CoreError> {
        let mut conn = self
            .conn
            .lock()
            .map_err(|_| CoreError::Storage("storage mutex poisoned".into()))?;
        let tx = conn.transaction().map_err(storage_err)?;
        tx.execute("DELETE FROM mempool", []).map_err(storage_err)?;
        for e in &snapshot.entries {
            let txid = hex_encode(&e.tx.txid());
            let data = serde_json::to_vec(&e.tx)
                .map_err(|err| CoreError::Storage(format!("serialize mempool tx: {err}")))?;
            tx.execute(
                "INSERT OR REPLACE INTO mempool(txid, fee_tier, received_at, seq, bytes, data) \
                 VALUES(?1, ?2, ?3, ?4, ?5, ?6)",
                params![
                    txid,
                    e.fee_tier as i64,
                    e.received_at as i64,
                    e.seq as i64,
                    e.bytes as i64,
                    data
                ],
            )
            .map_err(storage_err)?;
        }
        // Counters and RBF history live in a compact meta record so the table
        // stays purely relational (one row per pending transaction).
        #[derive(serde::Serialize)]
        struct MempoolMeta<'a> {
            version: u32,
            next_seq: u64,
            evicted_total: u64,
            expired_total: u64,
            rbf_replacements: u64,
            #[serde(with = "kostacon_core::mempool::replaced_by_hex")]
            replaced_by: &'a std::collections::HashMap<Hash32, Hash32>,
        }
        let meta = serde_json::to_string(&MempoolMeta {
            version: snapshot.version,
            next_seq: snapshot.next_seq,
            evicted_total: snapshot.evicted_total,
            expired_total: snapshot.expired_total,
            rbf_replacements: snapshot.rbf_replacements,
            replaced_by: &snapshot.replaced_by,
        })
        .map_err(|e| CoreError::Storage(format!("serialize mempool meta: {e}")))?;
        tx.execute(
            "INSERT OR REPLACE INTO meta(key, value) VALUES('mempool_snapshot_meta', ?1)",
            params![meta],
        )
        .map_err(storage_err)?;
        tx.commit().map_err(storage_err)?;
        Ok(())
    }

    fn load_mempool_snapshot(&self) -> Result<Option<MempoolSnapshot>, CoreError> {
        let conn = self
            .conn
            .lock()
            .map_err(|_| CoreError::Storage("storage mutex poisoned".into()))?;
        let meta_json: Option<String> = conn
            .query_row(
                "SELECT value FROM meta WHERE key='mempool_snapshot_meta'",
                [],
                |r| r.get(0),
            )
            .optional()
            .map_err(storage_err)?;
        let mut stmt = conn
            .prepare("SELECT fee_tier, received_at, seq, bytes, data FROM mempool ORDER BY seq ASC")
            .map_err(storage_err)?;
        let rows = stmt
            .query_map([], |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, i64>(1)?,
                    r.get::<_, i64>(2)?,
                    r.get::<_, i64>(3)?,
                    r.get::<_, Vec<u8>>(4)?,
                ))
            })
            .map_err(storage_err)?;
        let mut entries = Vec::new();
        for row in rows {
            let (fee_tier, received_at, seq, bytes, data) = row.map_err(storage_err)?;
            let tx: kostacon_core::types::Transaction =
                serde_json::from_slice(&data).map_err(|e| {
                    CoreError::Storage(format!("stored mempool transaction undecodable: {e}"))
                })?;
            entries.push(MempoolSnapshotEntry {
                tx,
                fee_tier: fee_tier.clamp(0, 255) as u8,
                received_at: received_at.max(0) as u64,
                seq: seq.max(0) as u64,
                bytes: bytes.max(0) as usize,
            });
        }
        if entries.is_empty() && meta_json.is_none() {
            return Ok(None);
        }
        let mut snapshot = MempoolSnapshot {
            version: MEMPOOL_SNAPSHOT_VERSION,
            entries,
            ..MempoolSnapshot::default()
        };
        if let Some(json) = meta_json {
            #[derive(serde::Deserialize)]
            struct MempoolMeta {
                version: u32,
                #[serde(default)]
                next_seq: u64,
                #[serde(default)]
                evicted_total: u64,
                #[serde(default)]
                expired_total: u64,
                #[serde(default)]
                rbf_replacements: u64,
                #[serde(default, with = "kostacon_core::mempool::replaced_by_hex")]
                replaced_by: std::collections::HashMap<Hash32, Hash32>,
            }
            let m: MempoolMeta = serde_json::from_str(&json)
                .map_err(|e| CoreError::Storage(format!("parse mempool meta: {e}")))?;
            if m.version != MEMPOOL_SNAPSHOT_VERSION {
                return Err(CoreError::Storage(format!(
                    "unsupported mempool snapshot version {} (expected {MEMPOOL_SNAPSHOT_VERSION})",
                    m.version
                )));
            }
            snapshot.version = m.version;
            snapshot.next_seq = m.next_seq;
            snapshot.evicted_total = m.evicted_total;
            snapshot.expired_total = m.expired_total;
            snapshot.rbf_replacements = m.rbf_replacements;
            snapshot.replaced_by = m.replaced_by;
        }
        trim_replaced_by_history(&mut snapshot.replaced_by);
        Ok(Some(snapshot))
    }

    fn save_peer_scores(&self, records: &[PeerScoreRecord]) -> Result<(), CoreError> {
        let mut conn = self
            .conn
            .lock()
            .map_err(|_| CoreError::Storage("storage mutex poisoned".into()))?;
        let tx = conn.transaction().map_err(storage_err)?;
        tx.execute("DELETE FROM peer_scores", [])
            .map_err(storage_err)?;
        for r in records {
            tx.execute(
                "INSERT OR REPLACE INTO peer_scores(addr, score, events, banned_until, updated_at) \
                 VALUES(?1, ?2, ?3, ?4, ?5)",
                params![
                    r.addr,
                    r.score,
                    r.events as i64,
                    r.banned_until as i64,
                    r.updated_at as i64
                ],
            )
            .map_err(storage_err)?;
        }
        tx.commit().map_err(storage_err)?;
        Ok(())
    }

    fn load_peer_scores(&self) -> Result<Vec<PeerScoreRecord>, CoreError> {
        let conn = self
            .conn
            .lock()
            .map_err(|_| CoreError::Storage("storage mutex poisoned".into()))?;
        let mut stmt = conn
            .prepare("SELECT addr, score, events, banned_until, updated_at FROM peer_scores")
            .map_err(storage_err)?;
        let rows = stmt
            .query_map([], |r| {
                Ok(PeerScoreRecord {
                    addr: r.get(0)?,
                    score: r.get(1)?,
                    events: r.get::<_, i64>(2)?.max(0) as u64,
                    banned_until: r.get::<_, i64>(3)?.max(0) as u64,
                    updated_at: r.get::<_, i64>(4)?.max(0) as u64,
                })
            })
            .map_err(storage_err)?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row.map_err(storage_err)?);
        }
        Ok(out)
    }
}
