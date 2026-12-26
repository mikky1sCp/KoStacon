//! Storage abstraction implemented by `kostacon-storage` (SQLite in v0.1.0).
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
}
