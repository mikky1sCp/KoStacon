#![no_main]
//! Fuzz the SPV transaction validator with arbitrary JSON transactions.

use kostacon_core::types::Transaction;
use kostacon_spv::validate_spv_transaction;
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    if let Ok(tx) = serde_json::from_slice::<Transaction>(data) {
        let _ = validate_spv_transaction(&tx, 1);
        let _ = validate_spv_transaction(&tx, 0);
        let _ = tx.txid();
        let _ = tx.sighash();
    }
});
