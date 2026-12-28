//! Derived chain state: all outputs ever created and all spent key images.
//!
//! Outputs are never deleted: a spent output is still a valid decoy in a future
//! ring. Double-spend prevention therefore uses key images, not UTXO deletion.
//! (A production node can prune old outputs outside the decoy window; v0.3.0
//! keeps every canonical output, which is also what lets wallets scan history.)

use crate::params::COINBASE_MATURITY;
use crate::types::{Block, ChainState, OutPoint, OutputMeta};
use std::collections::{HashMap, HashSet};

impl ChainState {
    pub fn new() -> Self {
        Self::default()
    }

    /// Apply an already-validated block to the state. This function performs no
    /// consensus checks; call `validation::validate_block` first.
    pub fn apply_block(&mut self, block: &Block) {
        let block_hash = block.hash();
        let height = block.header.height;
        for tx in &block.transactions {
            let txid = tx.txid();
            let coinbase = tx.is_coinbase();
            for (i, out) in tx.outputs.iter().enumerate() {
                let outpoint = OutPoint {
                    txid,
                    index: i as u32,
                };
                // v0.3.0: every output (coinbase and regular) is locked for
                // COINBASE_MATURITY (10) blocks. This is both the spend unlock
                // rule enforced by `validate_regular_transaction` and the
                // minimum decoy age (DECOY_MIN_AGE_BLOCKS == COINBASE_MATURITY).
                let _ = coinbase;
                let unlock_height = height.saturating_add(COINBASE_MATURITY);
                self.outputs.insert(
                    outpoint.clone(),
                    OutputMeta {
                        outpoint,
                        stealth_pub: out.stealth_pub,
                        commitment: out.commitment,
                        height,
                        coinbase,
                        unlock_height,
                    },
                );
            }
            for input in &tx.inputs {
                self.key_images.insert(input.key_image);
            }
            self.txids.insert(txid);
        }
        self.height = height;
        self.tip_hash = block_hash;
    }

    /// Rebuild state from an ordered chain starting at genesis.
    pub fn from_blocks(blocks: &[Block]) -> Self {
        let mut state = Self::new();
        for block in blocks {
            state.apply_block(block);
        }
        state
    }

    pub fn output(&self, outpoint: &OutPoint) -> Option<&OutputMeta> {
        self.outputs.get(outpoint)
    }

    pub fn is_key_image_spent(&self, key_image: &[u8; 32]) -> bool {
        self.key_images.contains(key_image)
    }

    /// Test helper: list all outputs.
    pub fn all_outputs(&self) -> &HashMap<OutPoint, OutputMeta> {
        &self.outputs
    }

    pub fn all_key_images(&self) -> &HashSet<[u8; 32]> {
        &self.key_images
    }
}
