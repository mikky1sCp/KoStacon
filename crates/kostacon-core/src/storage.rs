//! Storage abstraction implemented by `kostacon-storage` (SQLite in v0.2.0).
//!
//! The chain service treats storage as a durable block archive plus an atomic
//! "active chain" marker. All tables (blocks, transactions, outputs, key images,
//! canonical heights, metadata) live behind this trait so RocksDB/LevelDB can
//! be substituted without touching consensus logic.

use crate::error::CoreError;
use crate::types::{Block, Hash32};

pub trait Storage: Send + Sync {
    /// Every known block (canonical and side branches), in unspecified order.
    fn load_all_blocks(&self) -> Result<Vec<Block>, CoreError>;

    /// Hash of the last committed active tip, if the database is initialized.
    fn load_tip_hash(&self) -> Result<Option<Hash32>, CoreError>;

    /// Persist a block and its transactions. Idempotent if the hash already exists.
    fn save_block(&self, block: &Block) -> Result<(), CoreError>;

    /// Atomically mark `blocks` (genesis..=tip) as the active chain and rebuild
    /// the canonical transactions, outputs and key-images tables.
    fn set_canonical_chain(&self, blocks: &[Block]) -> Result<(), CoreError>;

    fn get_meta(&self, key: &str) -> Result<Option<String>, CoreError>;
    fn set_meta(&self, key: &str, value: &str) -> Result<(), CoreError>;

    /// Diagnostics: run a backend integrity check (`"ok"` on success).
    fn integrity_check(&self) -> Result<String, CoreError> {
        Ok("not supported by this storage backend".into())
    }

    /// Diagnostics/pruning: delete non-canonical side-branch blocks below
    /// `below_height`. Canonical blocks and the output history (decoys) are
    /// always retained. Returns the number of removed blocks; backends that do
    /// not support pruning return `Ok(0)`.
    fn prune_noncanonical_below(&self, _below_height: u64) -> Result<usize, CoreError> {
        Ok(0)
    }
}
