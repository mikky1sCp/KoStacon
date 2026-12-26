//! In-memory mempool for confidential transactions.
//!
//! The mempool tracks key images as well as transaction ids, so a second
//! transaction spending the same output is rejected before mining even though
//! the real input is hidden inside a ring.

use crate::error::CoreError;
use crate::types::{ChainState, Hash32, Transaction};
use crate::validation::validate_regular_transaction;
use std::collections::{HashMap, HashSet};

#[derive(Clone, Debug, Default)]
pub struct Mempool {
    order: Vec<Hash32>,
    txs: HashMap<Hash32, Transaction>,
    txids: HashSet<Hash32>,
    spent_key_images: HashSet<[u8; 32]>,
}

impl Mempool {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn len(&self) -> usize {
        self.txs.len()
    }

    pub fn is_empty(&self) -> bool {
        self.txs.is_empty()
    }

    pub fn contains(&self, txid: &Hash32) -> bool {
        self.txs.contains_key(txid)
    }

    pub fn get(&self, txid: &Hash32) -> Option<&Transaction> {
        self.txs.get(txid)
    }

    pub fn spent_key_images(&self) -> &HashSet<[u8; 32]> {
        &self.spent_key_images
    }

    pub fn txids(&self) -> &HashSet<Hash32> {
        &self.txids
    }

    pub fn ordered_txids(&self) -> &[Hash32] {
        &self.order
    }

    /// Validate against the active chain plus every other mempool transaction
    /// and insert. Returns the txid on success.
    pub fn add(&mut self, tx: Transaction, state: &ChainState, next_height: u64) -> Result<Hash32, CoreError> {
        let txid = tx.txid();
        if self.txs.contains_key(&txid) {
            return Err(CoreError::InvalidTransaction("transaction already in mempool".into()));
        }
        validate_regular_transaction(
            &tx,
            state,
            &self.spent_key_images,
            &self.txids,
            next_height,
        )?;
        for input in &tx.inputs {
            self.spent_key_images.insert(input.key_image);
        }
        self.txids.insert(txid);
        self.order.push(txid);
        self.txs.insert(txid, tx);
        Ok(txid)
    }

    /// Remove transactions that are now in a block, preserving order.
    pub fn remove_included(&mut self, included: &HashSet<Hash32>) {
        let mut new_order = Vec::with_capacity(self.order.len());
        let mut new_txs = HashMap::new();
        let mut new_txids = HashSet::new();
        let mut new_spent = HashSet::new();
        for txid in self.order.drain(..) {
            if included.contains(&txid) {
                continue;
            }
            if let Some(tx) = self.txs.remove(&txid) {
                for input in &tx.inputs {
                    new_spent.insert(input.key_image);
                }
                new_txids.insert(txid);
                new_order.push(txid);
                new_txs.insert(txid, tx);
            }
        }
        self.order = new_order;
        self.txs = new_txs;
        self.txids = new_txids;
        self.spent_key_images = new_spent;
    }

    /// Drop all transactions.
    pub fn clear(&mut self) {
        self.order.clear();
        self.txs.clear();
        self.txids.clear();
        self.spent_key_images.clear();
    }

    /// Rebuild the mempool against a (possibly new) chain state from a list of
    /// candidate transactions. Invalid or conflicting candidates are dropped.
    /// Returns the number of accepted transactions.
    pub fn rebuild(&mut self, candidates: Vec<Transaction>, state: &ChainState, next_height: u64) -> usize {
        self.clear();
        for tx in candidates {
            let _ = self.add(tx, state, next_height);
        }
        self.len()
    }

    pub fn transactions_in_order(&self) -> Vec<Transaction> {
        self.order
            .iter()
            .filter_map(|txid| self.txs.get(txid).cloned())
            .collect()
    }
}
