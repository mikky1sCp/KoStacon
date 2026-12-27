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

use crate::error::CoreError;
use crate::params::MAX_FEE_TIER;
use crate::types::{ChainState, Hash32, Transaction};
use crate::validation::validate_regular_transaction;
use std::collections::{HashMap, HashSet};
use std::time::{SystemTime, UNIX_EPOCH};

pub const DEFAULT_MEMPOOL_MAX_TXS: usize = 1024;
pub const DEFAULT_MEMPOOL_MAX_BYTES: usize = 16 * 1024 * 1024;
pub const DEFAULT_MEMPOOL_TTL_SECS: u64 = 3600;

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

    /// Index of the worst-priority entry (lowest fee tier, then oldest).
    fn worst_txid(&self) -> Option<Hash32> {
        self.txs
            .iter()
            .max_by_key(|(_, e)| {
                // Reverse of priority: lowest fee tier, then latest arrival,
                // then largest sequence number.
                (std::cmp::Reverse(e.fee_tier), e.received_at, e.seq)
            })
            .map(|(id, _)| *id)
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
        validate_regular_transaction(&tx, state, &self.spent_key_images, &self.txids, next_height)?;
        let bytes = tx.weight_bytes();
        if self.config.max_txs == 0 || bytes > self.config.max_bytes {
            return Err(CoreError::InvalidTransaction(format!(
                "transaction size {bytes} exceeds mempool byte limit {}",
                self.config.max_bytes
            )));
        }

        // Evict lower-priority entries while over limits. A new entry is
        // accepted only if it has a strictly higher fee tier than the worst
        // retained entry; equal-tier transactions do not displace each other.
        while self.txs.len() >= self.config.max_txs
            || self.total_bytes.saturating_add(bytes) > self.config.max_bytes
        {
            let Some(worst_id) = self.worst_txid() else {
                break;
            };
            let worst_tier = self.txs.get(&worst_id).map(|e| e.fee_tier).unwrap_or(0);
            if tx.fee_tier > worst_tier {
                if self.remove_entry(&worst_id).is_some() {
                    self.evicted_total = self.evicted_total.saturating_add(1);
                }
            } else {
                return Err(CoreError::InvalidTransaction(format!(
                    "mempool full (max_txs={}, max_bytes={}); fee tier {} cannot evict tier {}",
                    self.config.max_txs, self.config.max_bytes, tx.fee_tier, worst_tier
                )));
            }
        }
        if self.txs.len() >= self.config.max_txs
            || self.total_bytes.saturating_add(bytes) > self.config.max_bytes
        {
            return Err(CoreError::InvalidTransaction(
                "mempool full and transaction exceeds remaining capacity".into(),
            ));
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
        assert_eq!(pool.worst_txid(), Some(t0));
        // Expiry: TTL 100, at t=1200 all entries older than 100s are gone.
        assert_eq!(pool.prune_expired(1200), 3);
        assert!(pool.is_empty());
        assert_eq!(pool.total_bytes(), 0);
        // Fresh entry has priority over old; direct eviction check.
        let old = insert_raw(&mut pool, mk(4, 0), 2000);
        let _new = insert_raw(&mut pool, mk(5, 1), 2001);
        assert_eq!(pool.worst_txid(), Some(old));
    }
}
