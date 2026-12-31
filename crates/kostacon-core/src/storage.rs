//! Storage abstraction implemented by `kostacon-storage` (SQLite in v0.3.0).
//!
//! The chain service treats storage as a durable block archive plus an atomic
//! "active chain" marker. All tables (blocks, transactions, outputs, key images,
//! canonical heights, metadata) live behind this trait so RocksDB/LevelDB can
//! be substituted without touching consensus logic.
use crate::error::CoreError;
use crate::mempool::MempoolSnapshot;
use crate::types::{Block, Hash32};
use serde::{Deserialize, Serialize};

/// Persisted reputation record for one peer address (v0.6.0 peer scoring).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PeerScoreRecord {
    pub addr: String,
    pub score: i64,
    pub events: u64,
    pub banned_until: u64,
    pub updated_at: u64,
}

/// Persistent record of a finality-depth halt (INV-FINALITY-HALT).
///
/// `block_hash` is the hex encoded candidate tip that attempted to reorganize
/// deeper than the finality depth, `height` is its height and `detected_at` is
/// the Unix timestamp (seconds) at which the node halted. `reason` is the
/// operator-facing explanation that is also returned by `getfinalityhalt`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct FinalityHaltRecord {
    pub reason: String,
    #[serde(default)]
    pub block_hash: Option<String>,
    #[serde(default)]
    pub height: Option<u64>,
    #[serde(default)]
    pub detected_at: u64,
}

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

    // ------------------------------------------------------------------
    // Persistent finality halt (v0.3.0)
    // ------------------------------------------------------------------

    /// Persist the finality halt record. Default implementation stores a JSON
    /// record under the `finality_halt` meta key so alternative backends get
    /// persistence without extra work; SQLite overrides it with a dedicated
    /// table and mirrors the meta key for inspection.
    fn save_finality_halt(&self, record: &FinalityHaltRecord) -> Result<(), CoreError> {
        let json = serde_json::to_string(record)
            .map_err(|e| CoreError::Storage(format!("serialize finality halt: {e}")))?;
        self.set_meta("finality_halt", &json)
    }

    /// Load the persisted finality halt record, if the node halted previously.
    fn load_finality_halt(&self) -> Result<Option<FinalityHaltRecord>, CoreError> {
        match self.get_meta("finality_halt")? {
            None => Ok(None),
            Some(s) if s.trim().is_empty() => Ok(None),
            Some(s) => serde_json::from_str(&s)
                .map(Some)
                .map_err(|e| CoreError::Storage(format!("parse finality halt record: {e}"))),
        }
    }

    /// Clear the persisted finality halt (only after explicit operator
    /// confirmation via the `resetfinalityhalt` RPC).
    fn clear_finality_halt(&self) -> Result<(), CoreError> {
        self.set_meta("finality_halt", "")
    }

    // ------------------------------------------------------------------
    // Persistent mempool (v0.6.0, schema 4)
    // ------------------------------------------------------------------

    /// Persist the mempool snapshot. The default implementation stores JSON
    /// under the `mempool_snapshot` meta key; SQLite overrides it with the
    /// dedicated `mempool` table from schema v4.
    fn save_mempool_snapshot(&self, snapshot: &MempoolSnapshot) -> Result<(), CoreError> {
        let json = serde_json::to_string(snapshot)
            .map_err(|e| CoreError::Storage(format!("serialize mempool snapshot: {e}")))?;
        self.set_meta("mempool_snapshot", &json)
    }

    /// Load the persisted mempool snapshot, if any.
    fn load_mempool_snapshot(&self) -> Result<Option<MempoolSnapshot>, CoreError> {
        match self.get_meta("mempool_snapshot")? {
            None => Ok(None),
            Some(s) if s.trim().is_empty() => Ok(None),
            Some(s) => serde_json::from_str(&s)
                .map(Some)
                .map_err(|e| CoreError::Storage(format!("parse mempool snapshot: {e}"))),
        }
    }

    /// Persist peer reputation records (schema v4 `peer_scores` table in
    /// SQLite; JSON under `peer_scores` meta for other backends).
    fn save_peer_scores(&self, records: &[PeerScoreRecord]) -> Result<(), CoreError> {
        let json = serde_json::to_string(records)
            .map_err(|e| CoreError::Storage(format!("serialize peer scores: {e}")))?;
        self.set_meta("peer_scores", &json)
    }

    /// Load persisted peer reputation records.
    fn load_peer_scores(&self) -> Result<Vec<PeerScoreRecord>, CoreError> {
        match self.get_meta("peer_scores")? {
            None => Ok(Vec::new()),
            Some(s) if s.trim().is_empty() => Ok(Vec::new()),
            Some(s) => serde_json::from_str(&s)
                .map_err(|e| CoreError::Storage(format!("parse peer scores: {e}"))),
        }
    }
}
