//! Fee-prioritized, bounded in-memory mempool for confidential transactions.
//!
//! The mempool tracks key images as well as transaction ids, so a second
//! transaction spending the same output is rejected before mining even though
//! the real input is hidden inside a ring.
//!
//! ## Fee prioritization without revealing fees
//! Each transaction carries a public `fee_tier` (`0..=MAX_FEE_TIER`) and a
//! Bulletproof over `C_fee - threshold(tier)*H`. Miners and relay order the
//! mempool by `fee_tier` descending, then arrival time ascending. The exact fee
//! stays hidden; only the tier leaks.
//!
//! ## Limits, eviction and expiry
//! * bounded by transaction count and approximate byte size,
//! * deterministic eviction: a new transaction with a strictly higher fee tier
//!   evicts the worst (lowest tier, oldest) entry when the pool is full;
//! * entries expire after `ttl_secs` (default one hour) and are pruned lazily
//!   on insert and explicitly via [`Mempool::prune_expired`].
//! * RBF replacement history (`old txid -> replacement txid`) is bounded to
//!   [`MAX_RBF_HISTORY`] entries; pruning is deterministic by old-txid order.

use crate::error::CoreError;
use crate::params::MAX_FEE_TIER;
use crate::types::{ChainState, Hash32, Transaction};
use crate::validation::validate_regular_transaction;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

pub const DEFAULT_MEMPOOL_MAX_TXS: usize = 1024;
pub const DEFAULT_MEMPOOL_MAX_BYTES: usize = 16 * 1024 * 1024;
pub const DEFAULT_MEMPOOL_TTL_SECS: u64 = 3600;
/// Version tag of the persisted mempool snapshot format (v0.6.0).
pub const MEMPOOL_SNAPSHOT_VERSION: u32 = 1;
/// Upper bound on retained Replace-By-Fee history (`old txid -> new txid`).
///
/// The snapshot format stores `replaced_by` as an unordered map, so pruning is
/// deterministic by key: whenever the map would exceed this bound, the entries
/// with the lexicographically smallest old txids are dropped. The bound is
/// enforced on insertion and on every snapshot load/restore path.
pub const MAX_RBF_HISTORY: usize = 1024;

/// Trim a `replaced_by` map to [`MAX_RBF_HISTORY`], keeping the
/// lexicographically largest old txids so snapshot round-trips prune the same
/// entries.
pub fn trim_replaced_by_history(map: &mut HashMap<Hash32, Hash32>) {
    if map.len() <= MAX_RBF_HISTORY {
        return;
    }
    let mut keys: Vec<Hash32> = map.keys().copied().collect();
    keys.sort_unstable();
    let excess = map.len() - MAX_RBF_HISTORY;
    for key in keys.into_iter().take(excess) {
        map.remove(&key);
    }
}

fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

#[derive(Clone, Debug)]
pub struct MempoolConfig {
    pub max_txs: usize,
    pub max_bytes: usize,
    pub ttl_secs: u64,
}

impl Default for MempoolConfig {
    fn default() -> Self {
        Self {
            max_txs: DEFAULT_MEMPOOL_MAX_TXS,
            max_bytes: DEFAULT_MEMPOOL_MAX_BYTES,
            ttl_secs: DEFAULT_MEMPOOL_TTL_SECS,
        }
    }
}

#[derive(Clone, Debug)]
struct Entry {
    tx: Transaction,
    fee_tier: u8,
    received_at: u64,
    seq: u64,
    bytes: usize,
}

/// Public metadata for one mempool entry (no private transaction data beyond
/// what the chain-facing RPC already exposes).
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct MempoolEntryInfo {
    pub txid: Hash32,
    pub fee_tier: u8,
    pub bytes: usize,
    pub received_at: u64,
    pub seq: u64,
}

/// One persisted mempool entry (v0.6.0 mempool persistence). `received_at` is
/// preserved across restarts so TTL expiry continues to count from the
/// original arrival time.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct MempoolSnapshotEntry {
    pub tx: Transaction,
    pub fee_tier: u8,
    pub received_at: u64,
    pub seq: u64,
    pub bytes: usize,
}

/// Portable, storage-agnostic mempool snapshot. `Mempool::save_to_path` /
/// `load_from_path` write it atomically (temp file + rename) and the node
/// storage trait persists the same structure in schema v4's `mempool` table.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct MempoolSnapshot {
    pub version: u32,
    pub next_seq: u64,
    pub evicted_total: u64,
    pub expired_total: u64,
    #[serde(default)]
    pub rbf_replacements: u64,
    #[serde(default, with = "replaced_by_hex")]
    pub replaced_by: HashMap<Hash32, Hash32>,
    pub entries: Vec<MempoolSnapshotEntry>,
}

/// JSON-safe encoding for the RBF history map. `serde_json` requires map keys
/// to be strings, while the in-memory map is keyed by 32-byte txids. Storing
/// both keys and values as lowercase hex keeps the snapshot portable and
/// avoids the v0.6/v0.7 pre-release bug where a non-empty `replaced_by` map
/// could not be serialized (empty maps serialized as `{}` and hid the issue).
pub mod replaced_by_hex {
    use super::Hash32;
    use kostacon_crypto::hash::{hex_decode_32, hex_encode};
    use serde::ser::SerializeMap;
    use serde::{Deserialize, Deserializer, Serializer};
    use std::collections::HashMap;

    pub fn serialize<S>(map: &HashMap<Hash32, Hash32>, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        let mut state = serializer.serialize_map(Some(map.len()))?;
        for (old, new) in map {
            state.serialize_entry(&hex_encode(old), &hex_encode(new))?;
        }
        state.end()
    }

    pub fn deserialize<'de, D>(deserializer: D) -> Result<HashMap<Hash32, Hash32>, D::Error>
    where
        D: Deserializer<'de>,
    {
        let raw = HashMap::<String, String>::deserialize(deserializer)?;
        let mut map = HashMap::with_capacity(raw.len());
        for (old, new) in raw {
            let old = hex_decode_32(&old).map_err(serde::de::Error::custom)?;
            let new = hex_decode_32(&new).map_err(serde::de::Error::custom)?;
            map.insert(old, new);
        }
        Ok(map)
    }
}

impl Default for MempoolSnapshot {
    fn default() -> Self {
        Self {
            version: MEMPOOL_SNAPSHOT_VERSION,
            next_seq: 0,
            evicted_total: 0,
            expired_total: 0,
            rbf_replacements: 0,
            replaced_by: HashMap::new(),
            entries: Vec::new(),
        }
    }
}

/// Priority key: higher tier first, then earlier arrival (FIFO within a tier).
fn priority_key(e: &Entry) -> (std::cmp::Reverse<u8>, u64, u64) {
    (std::cmp::Reverse(e.fee_tier), e.received_at, e.seq)
}

#[derive(Clone, Debug, Default)]
pub struct Mempool {
    config: MempoolConfig,
    txs: HashMap<Hash32, Entry>,
    txids: HashSet<Hash32>,
    spent_key_images: HashSet<[u8; 32]>,
    total_bytes: usize,
    next_seq: u64,
    evicted_total: u64,
    expired_total: u64,
    rbf_replacements: u64,
    /// Old txid -> replacement txid for accepted Replace-By-Fee transactions.
    replaced_by: HashMap<Hash32, Hash32>,
}

impl Mempool {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with_config(config: MempoolConfig) -> Self {
        Self {
            config,
            ..Self::default()
        }
    }

    pub fn config(&self) -> &MempoolConfig {
        &self.config
    }

    pub fn len(&self) -> usize {
        self.txs.len()
    }

    pub fn is_empty(&self) -> bool {
        self.txs.is_empty()
    }

    pub fn total_bytes(&self) -> usize {
        self.total_bytes
    }

    pub fn evicted_total(&self) -> u64 {
        self.evicted_total
    }

    pub fn expired_total(&self) -> u64 {
        self.expired_total
    }

    /// Number of accepted Replace-By-Fee replacements since creation.
    pub fn rbf_replacements(&self) -> u64 {
        self.rbf_replacements
    }

    /// Replacement txid for a txid that was evicted by RBF, if any.
    pub fn replaced_by(&self, old_txid: &Hash32) -> Option<&Hash32> {
        self.replaced_by.get(old_txid)
    }

    /// Snapshot of every retained entry (with original arrival timestamps) plus
    /// counters, suitable for persistence across restarts.
    pub fn snapshot(&self) -> MempoolSnapshot {
        let mut entries: Vec<MempoolSnapshotEntry> = self
            .txs
            .iter()
            .map(|(txid, e)| {
                let _ = txid;
                MempoolSnapshotEntry {
                    tx: e.tx.clone(),
                    fee_tier: e.fee_tier,
                    received_at: e.received_at,
                    seq: e.seq,
                    bytes: e.bytes,
                }
            })
            .collect();
        entries.sort_by_key(|e| e.seq);
        let mut replaced_by = self.replaced_by.clone();
        trim_replaced_by_history(&mut replaced_by);
        MempoolSnapshot {
            version: MEMPOOL_SNAPSHOT_VERSION,
            next_seq: self.next_seq,
            evicted_total: self.evicted_total,
            expired_total: self.expired_total,
            rbf_replacements: self.rbf_replacements,
            replaced_by,
            entries,
        }
    }

    /// Build a pool from a snapshot without validation (used by tests and as
    /// the first step of [`Mempool::restore_snapshot_at`]). Derived indexes
    /// (`txids`, `spent_key_images`, `total_bytes`) are recomputed.
    pub fn from_snapshot(config: MempoolConfig, snapshot: &MempoolSnapshot) -> Self {
        if snapshot.version != MEMPOOL_SNAPSHOT_VERSION {
            // Reject an unsupported snapshot by returning an empty pool.
            return Mempool::with_config(config);
        }
        let mut replaced_by = snapshot.replaced_by.clone();
        trim_replaced_by_history(&mut replaced_by);
        let mut pool = Mempool {
            config,
            evicted_total: snapshot.evicted_total,
            expired_total: snapshot.expired_total,
            rbf_replacements: snapshot.rbf_replacements,
            replaced_by,
            next_seq: snapshot.next_seq,
            ..Self::default()
        };
        let mut entries: Vec<MempoolSnapshotEntry> = snapshot.entries.clone();
        entries.sort_by_key(|e| e.seq);
        for e in entries {
            let txid = e.tx.txid();
            if pool.txs.contains_key(&txid) {
                continue;
            }
            let bytes = e.tx.weight_bytes();
            for input in &e.tx.inputs {
                pool.spent_key_images.insert(input.key_image);
            }
            pool.txids.insert(txid);
            pool.total_bytes = pool.total_bytes.saturating_add(bytes);
            pool.next_seq = pool.next_seq.max(e.seq.saturating_add(1));
            pool.txs.insert(
                txid,
                Entry {
                    fee_tier: e.fee_tier,
                    received_at: e.received_at,
                    seq: e.seq,
                    bytes,
                    tx: e.tx,
                },
            );
        }
        pool
    }

    /// Restore a persisted snapshot against the current chain state: expired
    /// entries (TTL counted from the original `received_at`), transactions
    /// that are now invalid or already mined, and conflicting duplicates are
    /// dropped. Returns the number of transactions kept.
    pub fn restore_snapshot_at(
        &mut self,
        snapshot: &MempoolSnapshot,
        state: &ChainState,
        next_height: u64,
        now: u64,
    ) -> usize {
        if snapshot.version != MEMPOOL_SNAPSHOT_VERSION {
            // Reject an unsupported snapshot without touching the live pool.
            return 0;
        }
        let config = self.config.clone();
        let mut replaced_by = snapshot.replaced_by.clone();
        trim_replaced_by_history(&mut replaced_by);
        let mut restored = Mempool {
            config,
            evicted_total: snapshot.evicted_total,
            expired_total: snapshot.expired_total,
            rbf_replacements: snapshot.rbf_replacements,
            replaced_by,
            ..Self::default()
        };
        let mut entries: Vec<MempoolSnapshotEntry> = snapshot.entries.clone();
        // Earlier arrivals first so within-tier FIFO order and seq numbering
        // are preserved after a restart.
        entries.sort_by_key(|e| (e.received_at, e.seq));
        for e in entries {
            if restored.config.ttl_secs > 0
                && now.saturating_sub(e.received_at) > restored.config.ttl_secs
            {
                restored.expired_total = restored.expired_total.saturating_add(1);
                continue;
            }
            // Keep the original arrival time so TTL still expires relative to
            // first receipt, and restore the original sequence number so FIFO
            // tie-breaking and audit records stay stable across restarts.
            let prev_seq = e.seq;
            let txid = e.tx.txid();
            if restored
                .add_at(e.tx, state, next_height, e.received_at)
                .is_ok()
            {
                if let Some(entry) = restored.txs.get_mut(&txid) {
                    entry.seq = prev_seq;
                }
            }
        }
        // Preserve the snapshot's sequence counter if it is ahead (e.g. after
        // expiry) so new entries never reuse an old seq.
        restored.next_seq = restored.next_seq.max(snapshot.next_seq);
        *self = restored;
        self.len()
    }

    /// Persist this mempool atomically to `path` (JSON snapshot written to a
    /// sibling temp file, fsynced, then renamed over the destination).
    pub fn save_to_path(&self, path: impl AsRef<Path>) -> Result<(), CoreError> {
        let path = path.as_ref();
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                std::fs::create_dir_all(parent)
                    .map_err(|e| CoreError::Storage(format!("create mempool snapshot dir: {e}")))?;
            }
        }
        let data = serde_json::to_vec(&self.snapshot())
            .map_err(|e| CoreError::Storage(format!("serialize mempool snapshot: {e}")))?;
        let mut tmp = path.as_os_str().to_os_string();
        tmp.push(".tmp");
        let tmp = std::path::PathBuf::from(tmp);
        {
            use std::io::Write;
            let mut f = std::fs::File::create(&tmp)
                .map_err(|e| CoreError::Storage(format!("create mempool snapshot tmp: {e}")))?;
            f.write_all(&data)
                .map_err(|e| CoreError::Storage(format!("write mempool snapshot: {e}")))?;
            f.sync_all()
                .map_err(|e| CoreError::Storage(format!("fsync mempool snapshot: {e}")))?;
        }
        std::fs::rename(&tmp, path)
            .map_err(|e| CoreError::Storage(format!("rename mempool snapshot: {e}")))?;
        Ok(())
    }

    /// Read a snapshot file. A missing file is `Ok(None)`; a corrupt/truncated
    /// file is an explicit error (callers treat it as an empty pool and log).
    pub fn load_from_path(path: impl AsRef<Path>) -> Result<Option<MempoolSnapshot>, CoreError> {
        let path = path.as_ref();
        if !path.exists() {
            return Ok(None);
        }
        let data = std::fs::read(path)
            .map_err(|e| CoreError::Storage(format!("read mempool snapshot: {e}")))?;
        let mut snapshot: MempoolSnapshot = serde_json::from_slice(&data)
            .map_err(|e| CoreError::Storage(format!("parse mempool snapshot: {e}")))?;
        if snapshot.version != MEMPOOL_SNAPSHOT_VERSION {
            return Err(CoreError::Storage(format!(
                "unsupported mempool snapshot version {} (expected {MEMPOOL_SNAPSHOT_VERSION})",
                snapshot.version
            )));
        }
        trim_replaced_by_history(&mut snapshot.replaced_by);
        Ok(Some(snapshot))
    }

    pub fn contains(&self, txid: &Hash32) -> bool {
        self.txs.contains_key(txid)
    }

    pub fn get(&self, txid: &Hash32) -> Option<&Transaction> {
        self.txs.get(txid).map(|e| &e.tx)
    }

    pub fn fee_tier(&self, txid: &Hash32) -> Option<u8> {
        self.txs.get(txid).map(|e| e.fee_tier)
    }

    pub fn spent_key_images(&self) -> &HashSet<[u8; 32]> {
        &self.spent_key_images
    }

    pub fn txids(&self) -> &HashSet<Hash32> {
        &self.txids
    }

    /// Transaction ids in inclusion order: fee tier descending, arrival ascending.
    pub fn ordered_txids(&self) -> Vec<Hash32> {
        let mut entries: Vec<(&Hash32, &Entry)> = self.txs.iter().collect();
        entries.sort_by_key(|(_, e)| priority_key(e));
        entries.into_iter().map(|(id, _)| *id).collect()
    }

    /// Mempool entries in inclusion order (fee tier descending, arrival asc).
    pub fn entries_in_order(&self) -> Vec<MempoolEntryInfo> {
        let mut entries: Vec<(&Hash32, &Entry)> = self.txs.iter().collect();
        entries.sort_by_key(|(_, e)| priority_key(e));
        entries
            .into_iter()
            .map(|(id, e)| MempoolEntryInfo {
                txid: *id,
                fee_tier: e.fee_tier,
                bytes: e.bytes,
                received_at: e.received_at,
                seq: e.seq,
            })
            .collect()
    }

    /// Metadata for a single mempool entry.
    pub fn entry_info(&self, txid: &Hash32) -> Option<MempoolEntryInfo> {
        self.txs.get(txid).map(|e| MempoolEntryInfo {
            txid: *txid,
            fee_tier: e.fee_tier,
            bytes: e.bytes,
            received_at: e.received_at,
            seq: e.seq,
        })
    }

    fn prune_expired_locked(&mut self, now: u64) -> usize {
        let ttl = self.config.ttl_secs;
        if ttl == 0 {
            return 0;
        }
        let expired: Vec<Hash32> = self
            .txs
            .iter()
            .filter(|(_, e)| now.saturating_sub(e.received_at) > ttl)
            .map(|(id, _)| *id)
            .collect();
        for txid in &expired {
            self.remove_entry(txid);
        }
        self.expired_total = self.expired_total.saturating_add(expired.len() as u64);
        expired.len()
    }

    /// Remove expired entries using the current wall clock. Returns count removed.
    pub fn prune_expired(&mut self, now: u64) -> usize {
        self.prune_expired_locked(now)
    }

    fn remove_entry(&mut self, txid: &Hash32) -> Option<Entry> {
        let entry = self.txs.remove(txid)?;
        self.txids.remove(txid);
        self.total_bytes = self.total_bytes.saturating_sub(entry.bytes);
        for input in &entry.tx.inputs {
            // Only remove a key image if no other retained tx references it
            // (should not happen with validation, but keep the set consistent).
            if !self.txs.values().any(|other| {
                other
                    .tx
                    .inputs
                    .iter()
                    .any(|i| i.key_image == input.key_image)
            }) {
                self.spent_key_images.remove(&input.key_image);
            }
        }
        Some(entry)
    }

    /// Plan the capacity evictions required to admit an entry of
    /// `incoming_bytes` / `incoming_fee_tier`, optionally treating `replaced`
    /// as already removed for RBF. The pool is not mutated, so an error leaves
    /// every entry, mapping and counter untouched.
    fn plan_capacity_evictions(
        &self,
        replaced: Option<Hash32>,
        incoming_bytes: usize,
        incoming_fee_tier: u8,
    ) -> Result<Vec<Hash32>, CoreError> {
        let mut remaining_len = self
            .txs
            .len()
            .saturating_sub(usize::from(replaced.is_some()));
        let mut remaining_bytes = self.total_bytes;
        let mut excluded: HashSet<Hash32> = HashSet::new();
        if let Some(replaced_id) = replaced {
            excluded.insert(replaced_id);
            if let Some(entry) = self.txs.get(&replaced_id) {
                remaining_bytes = remaining_bytes.saturating_sub(entry.bytes);
            }
        }
        let mut plan = Vec::new();
        while remaining_len >= self.config.max_txs
            || remaining_bytes.saturating_add(incoming_bytes) > self.config.max_bytes
        {
            let worst = self
                .txs
                .iter()
                .filter(|(id, _)| !excluded.contains(*id))
                .max_by_key(|(_, e)| (std::cmp::Reverse(e.fee_tier), e.received_at, e.seq));
            let Some((worst_id, worst_entry)) = worst else {
                break;
            };
            if incoming_fee_tier > worst_entry.fee_tier {
                excluded.insert(*worst_id);
                plan.push(*worst_id);
                remaining_len = remaining_len.saturating_sub(1);
                remaining_bytes = remaining_bytes.saturating_sub(worst_entry.bytes);
            } else {
                return Err(CoreError::InvalidTransaction(format!(
                    "mempool full (max_txs={}, max_bytes={}); fee tier {} cannot evict tier {}",
                    self.config.max_txs,
                    self.config.max_bytes,
                    incoming_fee_tier,
                    worst_entry.fee_tier
                )));
            }
        }
        if remaining_len >= self.config.max_txs
            || remaining_bytes.saturating_add(incoming_bytes) > self.config.max_bytes
        {
            return Err(CoreError::InvalidTransaction(
                "mempool full and transaction exceeds remaining capacity".into(),
            ));
        }
        Ok(plan)
    }

    /// Validate against the active chain plus every other mempool transaction
    /// and insert using the current wall clock.
    pub fn add(
        &mut self,
        tx: Transaction,
        state: &ChainState,
        next_height: u64,
    ) -> Result<Hash32, CoreError> {
        self.add_at(tx, state, next_height, unix_now())
    }

    /// Validate and insert with an explicit timestamp (deterministic tests).
    pub fn add_at(
        &mut self,
        tx: Transaction,
        state: &ChainState,
        next_height: u64,
        now: u64,
    ) -> Result<Hash32, CoreError> {
        let txid = tx.txid();
        if self.txs.contains_key(&txid) {
            return Err(CoreError::InvalidTransaction(
                "transaction already in mempool".into(),
            ));
        }
        if tx.fee_tier > MAX_FEE_TIER {
            return Err(CoreError::InvalidTransaction(format!(
                "fee tier {} exceeds maximum {}",
                tx.fee_tier, MAX_FEE_TIER
            )));
        }
        self.prune_expired_locked(now);

        // Replace-By-Fee (v0.6.0): a replacement must spend exactly the same
        // key images (the same real inputs) and declare a strictly higher
        // public fee tier. The exact fee is hidden, so the tier is the only
        // sound, consensus-verifiable ordering signal; equal or lower tiers
        // never replace. Any other key-image conflict is rejected as before.
        let new_key_images: HashSet<[u8; 32]> = tx.inputs.iter().map(|i| i.key_image).collect();
        let conflicts: Vec<Hash32> = self
            .txs
            .iter()
            .filter(|(_, e)| {
                e.tx.inputs
                    .iter()
                    .any(|i| new_key_images.contains(&i.key_image))
            })
            .map(|(id, _)| *id)
            .collect();
        let mut replace_id: Option<Hash32> = None;
        if !conflicts.is_empty() {
            if conflicts.len() == 1 {
                let old_id = conflicts[0];
                if let Some(old) = self.txs.get(&old_id) {
                    let old_key_images: HashSet<[u8; 32]> =
                        old.tx.inputs.iter().map(|i| i.key_image).collect();
                    if old_key_images == new_key_images && tx.fee_tier > old.fee_tier {
                        replace_id = Some(old_id);
                    }
                }
            }
            if replace_id.is_none() {
                return Err(CoreError::InvalidTransaction(format!(
                    "input key image already spent in mempool ({} conflicting tx(s)); \
                     RBF requires the identical input set and a strictly higher fee tier",
                    conflicts.len()
                )));
            }
        }

        // Validate against chain state plus mempool entries other than the
        // transaction being replaced.
        let replaced_txid = replace_id;
        let replaced_key_images: HashSet<[u8; 32]> = replaced_txid
            .and_then(|id| self.txs.get(&id))
            .map(|e| e.tx.inputs.iter().map(|i| i.key_image).collect())
            .unwrap_or_default();
        let extra_key_images: HashSet<[u8; 32]> = self
            .spent_key_images
            .difference(&replaced_key_images)
            .copied()
            .collect();
        let extra_txids: HashSet<Hash32> = self
            .txids
            .iter()
            .filter(|id| Some(**id) != replaced_txid)
            .copied()
            .collect();
        validate_regular_transaction(&tx, state, &extra_key_images, &extra_txids, next_height)?;
        let bytes = tx.weight_bytes();
        if self.config.max_txs == 0 || bytes > self.config.max_bytes {
            return Err(CoreError::InvalidTransaction(format!(
                "transaction size {bytes} exceeds mempool byte limit {}",
                self.config.max_bytes
            )));
        }
        // Plan all capacity evictions before mutating anything. RBF removes
        // the old entry first, so planning must use the same post-removal
        // view: if eviction cannot succeed, the original transaction, its
        // replaced_by mapping and the counters all remain intact.
        let evictions = self.plan_capacity_evictions(replace_id, bytes, tx.fee_tier)?;

        // The replaced transaction is removed only after validation and the
        // capacity plan both succeeded.
        if let Some(old_id) = replace_id {
            self.remove_entry(&old_id);
            self.replaced_by.insert(old_id, txid);
            trim_replaced_by_history(&mut self.replaced_by);
            self.rbf_replacements = self.rbf_replacements.saturating_add(1);
        }

        // Evict lower-priority entries planned above. A new entry is accepted
        // only if it has a strictly higher fee tier than each evicted entry;
        // equal-tier transactions do not displace each other.
        for evicted_id in &evictions {
            if self.remove_entry(evicted_id).is_some() {
                self.evicted_total = self.evicted_total.saturating_add(1);
            }
        }

        for input in &tx.inputs {
            self.spent_key_images.insert(input.key_image);
        }
        let seq = self.next_seq;
        self.next_seq = self.next_seq.wrapping_add(1);
        self.txids.insert(txid);
        self.total_bytes = self.total_bytes.saturating_add(bytes);
        self.txs.insert(
            txid,
            Entry {
                fee_tier: tx.fee_tier,
                received_at: now,
                seq,
                bytes,
                tx,
            },
        );
        Ok(txid)
    }

    /// Remove transactions that are now in a block, preserving fee-priority order.
    pub fn remove_included(&mut self, included: &HashSet<Hash32>) {
        let remove: Vec<Hash32> = included
            .iter()
            .filter(|id| self.txs.contains_key(*id))
            .copied()
            .collect();
        for txid in remove {
            self.remove_entry(&txid);
        }
    }

    /// Drop all transactions.
    pub fn clear(&mut self) {
        self.txs.clear();
        self.txids.clear();
        self.spent_key_images.clear();
        self.total_bytes = 0;
        self.next_seq = 0;
    }

    /// Rebuild the mempool against a (possibly new) chain state from a list of
    /// candidate transactions. Invalid or conflicting candidates are dropped.
    /// Returns the number of accepted transactions.
    pub fn rebuild(
        &mut self,
        candidates: Vec<Transaction>,
        state: &ChainState,
        next_height: u64,
    ) -> usize {
        self.rebuild_at(candidates, state, next_height, unix_now())
    }

    pub fn rebuild_at(
        &mut self,
        candidates: Vec<Transaction>,
        state: &ChainState,
        next_height: u64,
        now: u64,
    ) -> usize {
        let config = self.config.clone();
        let evicted = self.evicted_total;
        let expired = self.expired_total;
        *self = Mempool {
            config,
            evicted_total: evicted,
            expired_total: expired,
            ..Self::default()
        };
        // Earlier candidates keep their order within the same fee tier.
        for tx in candidates {
            let _ = self.add_at(tx, state, next_height, now);
        }
        self.len()
    }

    pub fn transactions_in_order(&self) -> Vec<Transaction> {
        self.ordered_txids()
            .into_iter()
            .filter_map(|txid| self.txs.get(&txid).map(|e| e.tx.clone()))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_mempool_defaults() {
        let p = Mempool::new();
        assert!(p.is_empty());
        assert_eq!(p.len(), 0);
        assert_eq!(p.total_bytes(), 0);
        assert_eq!(p.config().ttl_secs, DEFAULT_MEMPOOL_TTL_SECS);
    }

    #[test]
    fn fee_priority_eviction_and_expiry_with_synthetic_entries() {
        // Insert Entry directly through a small helper using no validation:
        // craft a mempool with a config and push entries manually.
        let cfg = MempoolConfig {
            max_txs: 2,
            max_bytes: 10_000_000,
            ttl_secs: 100,
        };
        let mut pool = Mempool::with_config(cfg);
        let mk = |tag: u8, fee_tier: u8| {
            let mut tx = Transaction {
                version: 2,
                coinbase_height: None,
                fee_tier,
                inputs: vec![],
                outputs: vec![],
                fee_commitment: None,
                fee_range_proof: None,
                tx_pub_key: [tag; 32],
                coinbase_proof: None,
            };
            // Give each a distinct txid via tx_pub_key.
            tx.tx_pub_key[0] = tag;
            tx
        };
        let insert_raw = |pool: &mut Mempool, tx: Transaction, now: u64| -> Hash32 {
            let txid = tx.txid();
            let bytes = tx.weight_bytes();
            let seq = pool.next_seq;
            pool.next_seq += 1;
            pool.txids.insert(txid);
            pool.total_bytes += bytes;
            pool.txs.insert(
                txid,
                Entry {
                    fee_tier: tx.fee_tier,
                    received_at: now,
                    seq,
                    bytes,
                    tx,
                },
            );
            txid
        };
        let t0 = insert_raw(&mut pool, mk(1, 0), 1000);
        let t1 = insert_raw(&mut pool, mk(2, 2), 1001);
        let t2 = insert_raw(&mut pool, mk(3, 1), 1002);
        assert_eq!(pool.ordered_txids(), vec![t1, t2, t0]);
        // Worst entry is the tier-0 oldest one.
        assert_eq!(pool.ordered_txids().last().copied(), Some(t0));
        // Expiry: TTL 100, at t=1200 all entries older than 100s are gone.
        assert_eq!(pool.prune_expired(1200), 3);
        assert!(pool.is_empty());
        assert_eq!(pool.total_bytes(), 0);
        // Fresh entry has priority over old; direct eviction check.
        let old = insert_raw(&mut pool, mk(4, 0), 2000);
        let _new = insert_raw(&mut pool, mk(5, 1), 2001);
        assert_eq!(pool.ordered_txids().last().copied(), Some(old));
    }
}
