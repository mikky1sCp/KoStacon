//! SQLite-backed storage (bundled SQLite, no external service).
//!
//! Tables:
//! * `blocks` — every known block (canonical and side branches), JSON encoded.
//! * `transactions` — every transaction keyed by `(block_hash, tx_index)`.
//! * `canonical` — active chain `height -> block_hash`.
//! * `outputs` — all outputs of the active chain (stealth key, commitment,
//!   unlock height); spent outputs are retained as future decoys.
//! * `key_images` — spent key images of the active chain.
//! * `meta` — chain id, active tip, schema version.
//!
//! `set_canonical_chain` runs in one SQLite transaction, so a crash during a
//! reorg leaves either the old or the new active state, never a partial one.

use kostacon_core::params::COINBASE_MATURITY;
use kostacon_core::storage::Storage;
use kostacon_core::types::{Block, Hash32, OutPoint};
use kostacon_core::CoreError;
use kostacon_crypto::hash::{hex_decode_32, hex_encode};
use rusqlite::{params, Connection, OptionalExtension};
use std::path::Path;
use std::sync::Mutex;

pub const SCHEMA_VERSION: &str = "2";
/// Schema version written by KoStacon v0.1.0. Such databases are rejected with
/// an explicit migration error rather than silently misread.
pub const SCHEMA_VERSION_V0_1: &str = "1";

pub struct SqliteStorage {
    conn: Mutex<Connection>,
}

fn storage_err(e: impl std::fmt::Display) -> CoreError {
    CoreError::Storage(e.to_string())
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
        // Version check before touching any table: an existing v0.1.0 database
        // stores blocks/commitments/proofs in the old consensus format, so it
        // must never be reopened as if it were v0.2.0.
        conn.execute_batch(
            r#"
            CREATE TABLE IF NOT EXISTS meta (
                key TEXT PRIMARY KEY,
                value TEXT NOT NULL
            );
            "#,
        )
        .map_err(storage_err)?;
        let existing: Option<String> = conn
            .query_row(
                "SELECT value FROM meta WHERE key='schema_version'",
                [],
                |r| r.get(0),
            )
            .optional()
            .map_err(storage_err)?;
        if let Some(version) = existing.as_deref() {
            if version != SCHEMA_VERSION {
                return Err(CoreError::Storage(if version == SCHEMA_VERSION_V0_1 {
                    format!(
                        "storage schema version 1 belongs to KoStacon v0.1.0 and is incompatible with v0.2.0 \
                         (commitments, CLSAG signatures, Bulletproofs and header hashes changed); \
                         export nothing from this DB and resync from the v0.2.0 genesis, restoring wallets from \
                         their BIP39 seed phrase. Refusing to open {version} as {SCHEMA_VERSION}."
                    )
                } else {
                    format!(
                        "unsupported storage schema version {version} (this build supports {SCHEMA_VERSION})"
                    )
                }));
            }
        }
        conn.execute_batch(
            r#"
            CREATE TABLE IF NOT EXISTS blocks (
                hash TEXT PRIMARY KEY,
                height INTEGER NOT NULL,
                parent_hash TEXT NOT NULL,
                data BLOB NOT NULL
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
                PRIMARY KEY (txid, idx)
            );
            CREATE TABLE IF NOT EXISTS key_images (
                key_image BLOB PRIMARY KEY,
                txid TEXT NOT NULL
            );
            CREATE INDEX IF NOT EXISTS idx_blocks_height ON blocks(height);
            CREATE INDEX IF NOT EXISTS idx_blocks_parent ON blocks(parent_hash);
            CREATE INDEX IF NOT EXISTS idx_transactions_txid ON transactions(txid);
            CREATE INDEX IF NOT EXISTS idx_outputs_height ON outputs(height);
            CREATE INDEX IF NOT EXISTS idx_outputs_commitment ON outputs(commitment);
            CREATE INDEX IF NOT EXISTS idx_key_images_txid ON key_images(txid);
            "#,
        )
        .map_err(storage_err)?;
        conn.execute(
            "INSERT OR REPLACE INTO meta(key, value) VALUES('schema_version', ?1)",
            params![SCHEMA_VERSION],
        )
        .map_err(storage_err)?;
        Ok(())
    }

    /// Run SQLite's `PRAGMA integrity_check` (diagnostics RPC helper).
    pub fn check_integrity(&self) -> Result<String, CoreError> {
        let conn = self
            .conn
            .lock()
            .map_err(|_| CoreError::Storage("storage mutex poisoned".into()))?;
        conn.query_row("PRAGMA integrity_check", [], |r| r.get::<_, String>(0))
            .map_err(storage_err)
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
            "INSERT OR IGNORE INTO blocks(hash, height, parent_hash, data) VALUES(?1, ?2, ?3, ?4)",
            params![hash, block.header.height as i64, parent, data],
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
                    let unlock_height = if coinbase {
                        block.header.height.saturating_add(COINBASE_MATURITY)
                    } else {
                        block.header.height
                    };
                    tx.execute(
                        "INSERT OR REPLACE INTO outputs(txid, idx, stealth_pub, commitment, height, coinbase, unlock_height)
                         VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                        params![
                            txid_hex,
                            i as i64,
                            out.stealth_pub.as_slice(),
                            out.commitment.as_bytes().as_slice(),
                            block.header.height as i64,
                            if coinbase { 1i64 } else { 0i64 },
                            unlock_height as i64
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
}

// Unused import guard: OutPoint is referenced by the schema documentation.
#[allow(dead_code)]
fn _outpoint_type_hint(_: &OutPoint) {}
