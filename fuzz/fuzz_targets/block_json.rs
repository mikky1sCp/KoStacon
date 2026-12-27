#![no_main]
//! Feed arbitrary bytes as a JSON block into serde and the public block
//! helpers (hash/txids). Must never panic; errors are expected.

use kostacon_core::types::Block;
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    if let Ok(block) = serde_json::from_slice::<Block>(data) {
        let _ = block.hash();
        let _ = block.txids();
        for tx in &block.transactions {
            let _ = tx.txid();
        }
    }
});
