#![no_main]
//! Feed arbitrary JSON as a block into SQLite schema v3 storage and read it
//! back. The storage layer must reject malformed rows/artifacts without
//! panicking or returning a valid tip for invalid data.

use kostacon_core::types::Block;
use kostacon_core::Storage;
use kostacon_storage::SqliteStorage;
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    if let Ok(block) = serde_json::from_slice::<Block>(data) {
        let storage = SqliteStorage::open_in_memory().expect("in-memory sqlite");
        let _ = storage.save_block(&block);
        let _ = storage.load_all_blocks();
        let _ = storage.load_tip_hash();
        let _ = storage.integrity_check();
    }
});
