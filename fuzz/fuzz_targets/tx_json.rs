#![no_main]
//! Feed arbitrary bytes as a JSON transaction into serde and the public
//! transaction helpers (txid/weight). Must never panic; errors are expected.

use kostacon_core::types::Transaction;
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    if let Ok(tx) = serde_json::from_slice::<Transaction>(data) {
        let _ = tx.txid();
        let _ = tx.weight_bytes();
        let _ = tx.is_coinbase();
        let _ = tx.sighash();
    }
});
