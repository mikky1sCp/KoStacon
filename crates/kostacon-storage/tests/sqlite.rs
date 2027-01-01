//! SQLite storage contract tests (schema v3): persistence across reopen,
//! canonical state rebuilds, reorg switching, atomic rollback of an invalid
//! chain, explicit v2 -> v3 migration, persistent finality halt, decoy index
//! and the extended semantic integrity check.

use kostacon_core::params::{COINBASE_MATURITY, DECOY_MIN_AGE_BLOCKS};
use kostacon_core::storage::{FinalityHaltRecord, Storage};
use kostacon_core::types::{Block, BlockHeader, OutPoint, Transaction, TxInput, TxOutput};
use kostacon_crypto::coinbase::CoinbaseProof;
use kostacon_crypto::hash::{
    compress_point, generator_g, hash_to_scalar, hex_decode_32, hex_encode,
};
use kostacon_crypto::{
    BulletproofRangeProof, Commitment, RangeProof, RangeProofScheme, RingSignature, Scalar,
};
use kostacon_storage::{MigrationReport, SqliteStorage, SCHEMA_VERSION, V2_ARCHIVE_SUFFIX};
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

fn point_bytes(seed: u8) -> [u8; 32] {
    let s = Scalar::from(seed as u64 + 1);
    compress_point(&(s * generator_g()))
}

fn output(seed: u8, value: u64) -> TxOutput {
    let blind = hash_to_scalar("KoStacon/test/blind", &[&[seed]]);
    let commitment = Commitment::commit(value, &blind).unwrap();
    let range_proof = BulletproofRangeProof::prove(value, &blind, &commitment).unwrap();
    TxOutput {
        stealth_pub: [seed; 32],
        commitment,
        enc_amount: [seed; 8],
        range_proof,
    }
}

fn coinbase_tx(height: u64, seed: u8) -> Transaction {
    Transaction {
        version: 3,
        coinbase_height: Some(height),
        fee_tier: 0,
        inputs: Vec::new(),
        outputs: vec![output(seed, 50 * 100_000_000 - height)],
        fee_commitment: None,
        fee_range_proof: None,
        tx_pub_key: [0u8; 32],
        coinbase_proof: Some(CoinbaseProof {
            r: [seed; 32],
            s: [seed; 32],
        }),
    }
}

fn regular_tx(key_image: u8, output_seeds: &[u8]) -> Transaction {
    let ki = point_bytes(key_image);
    Transaction {
        version: 3,
        coinbase_height: None,
        fee_tier: 1,
        inputs: vec![TxInput {
            ring: vec![
                OutPoint {
                    txid: [1u8; 32],
                    index: 0,
                },
                OutPoint {
                    txid: [2u8; 32],
                    index: 0,
                },
                OutPoint {
                    txid: [3u8; 32],
                    index: 0,
                },
                OutPoint {
                    txid: [4u8; 32],
                    index: 0,
                },
            ],
            key_image: ki,
            commitment: Commitment::from_bytes(point_bytes(key_image.wrapping_add(50))),
            signature: RingSignature {
                c1: [key_image; 32],
                d: [key_image.wrapping_add(1); 32],
                s: vec![[key_image; 32]; 4],
            },
        }],
        outputs: output_seeds
            .iter()
            .enumerate()
            .map(|(i, s)| output(*s, 10_000 + i as u64 + key_image as u64))
            .collect(),
        fee_commitment: Some(Commitment::from_bytes(point_bytes(
            key_image.wrapping_add(60),
        ))),
        fee_range_proof: Some(RangeProof::empty()),
        tx_pub_key: [key_image; 32],
        coinbase_proof: None,
    }
}

fn block_by(prev: [u8; 32], height: u64, nonce: u64, txs: Vec<Transaction>) -> Block {
    let mut header: BlockHeader =
        Block::header_with_root(height, prev, 1_767_225_600 + height, 12, txs.clone());
    header.nonce = nonce;
    Block::from_parts(header, txs)
}

fn pouw_block_by(prev: [u8; 32], height: u64, nonce: u64, txs: Vec<Transaction>) -> Block {
    let mut header: BlockHeader =
        Block::header_with_root(height, prev, 1_767_225_600 + height * 10, 8, txs.clone());
    header.nonce = nonce;
    header.pouw_root = [0xAB; 32];
    Block::from_parts(header, txs)
}

fn temp_db(tag: &str) -> PathBuf {
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "kostacon_storage_test_{tag}_{}_{}",
        std::process::id(),
        stamp
    ));
    std::fs::create_dir_all(&dir).unwrap();
    dir.join("chain.sqlite")
}

/// Build a branch: genesis (height 0) + `blocks` entries. Each entry gives the
/// nonce and the transactions. Parent links are filled automatically.
fn branch(genesis_txs: Vec<Transaction>, specs: &[(u64, Vec<Transaction>)]) -> Vec<Block> {
    let mut blocks = vec![block_by([0u8; 32], 0, 0, genesis_txs)];
    for (nonce, txs) in specs {
        let prev = blocks.last().unwrap().hash();
        let height = blocks.len() as u64;
        blocks.push(block_by(prev, height, *nonce, txs.clone()));
    }
    blocks
}

#[test]
fn persists_blocks_canonical_outputs_key_images_and_pouw_root_across_reopen() {
    let path = temp_db("persist");
    let genesis_txs = vec![coinbase_tx(0, 10)];
    let mut chain = branch(
        genesis_txs.clone(),
        &[
            (1, vec![coinbase_tx(1, 11)]),
            (2, vec![coinbase_tx(2, 12)]),
            (3, vec![coinbase_tx(3, 13), regular_tx(0xAA, &[0x21, 0x22])]),
        ],
    );
    // Height 4 is a PoUW-style block (non-zero pouw_root column).
    let prev = chain.last().unwrap().hash();
    chain.push(pouw_block_by(prev, 4, 7, vec![coinbase_tx(4, 14)]));
    let tip4 = chain[4].hash();

    {
        let store = SqliteStorage::open(&path).unwrap();
        for b in &chain {
            store.save_block(b).unwrap();
            // Saving twice is idempotent.
            store.save_block(b).unwrap();
        }
        // Rebuild canonical state as blocks arrive, as the node service does.
        for end in 1..=chain.len() {
            store.set_canonical_chain(&chain[..end]).unwrap();
        }
        assert_eq!(store.load_tip_hash().unwrap(), Some(tip4));
        assert_eq!(store.get_meta("tip_height").unwrap().as_deref(), Some("4"));
        // 5 coinbase outputs + 2 regular outputs.
        assert_eq!(store.canonical_output_count().unwrap(), 7);
        assert_eq!(store.canonical_key_image_count().unwrap(), 1);
        assert_eq!(
            store.schema_version().unwrap().as_deref(),
            Some(SCHEMA_VERSION)
        );
    }

    // Reopen from disk: every derived table and metadata value is restored.
    let store = SqliteStorage::open(&path).unwrap();
    let all = store.load_all_blocks().unwrap();
    assert_eq!(all.len(), 5);
    assert_eq!(all[0].hash(), chain[0].hash());
    assert_eq!(all[4].hash(), tip4);
    assert_eq!(store.load_tip_hash().unwrap(), Some(tip4));
    assert_eq!(
        store.get_meta("chain_id").unwrap().as_deref(),
        Some(hex_encode(&chain[0].hash()).as_str())
    );
    assert_eq!(store.get_meta("tip_height").unwrap().as_deref(), Some("4"));
    assert_eq!(store.canonical_output_count().unwrap(), 7);
    assert_eq!(store.canonical_key_image_count().unwrap(), 1);
    assert_eq!(
        store.get_meta("schema_version").unwrap().as_deref(),
        Some(SCHEMA_VERSION)
    );
    // Stored transaction bodies round-trip (coinbase proof / key image intact).
    let block3 = &all[3];
    assert_eq!(block3.transactions.len(), 2);
    assert!(block3.transactions[0].is_coinbase());
    assert_eq!(
        block3.transactions[1].inputs[0].key_image,
        point_bytes(0xAA)
    );
    assert_eq!(block3.transactions[1].fee_tier, 1);
    // PoUW header field is persisted in the header JSON and the SQL column.
    assert_eq!(all[4].header.pouw_root, [0xAB; 32]);
    let conn = rusqlite::Connection::open(&path).unwrap();
    let non_zero_pouw: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM blocks WHERE pouw_root != zeroblob(32)",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(non_zero_pouw, 1);
    // Partial PoUW index exists and the PoUW block is found by hash.
    let has_pouw_index: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM sqlite_master WHERE type='index' AND name='idx_blocks_pouw'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(has_pouw_index, 1);
    let pouw_hash: String = conn
        .query_row(
            "SELECT hash FROM blocks WHERE pouw_root != zeroblob(32)",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(pouw_hash, hex_encode(&tip4));
    drop(conn);

    // Extended semantic integrity: SQLite + blocks + commitments + range
    // proofs + key images + finality halt.
    assert_eq!(store.check_integrity().unwrap(), "ok");
    assert_eq!(store.integrity_check().unwrap(), "ok");
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
}

#[test]
fn schema_v1_database_is_rejected_with_explicit_migration_error() {
    let path = temp_db("v1_reject");
    {
        let store = SqliteStorage::open(&path).unwrap();
        store.set_meta("schema_version", "1").unwrap();
    }
    let err = match SqliteStorage::open(&path) {
        Ok(_) => panic!("v0.1.0 database must not open as v0.3.0"),
        Err(e) => e.to_string(),
    };
    assert!(
        err.contains("storage schema version 1"),
        "unexpected error: {err}"
    );
    assert!(
        err.contains("incompatible with v0.3.0"),
        "unexpected error: {err}"
    );
    assert!(err.contains("resync"), "unexpected error: {err}");
    let err2 = match SqliteStorage::migrate_v2_to_v3(&path) {
        Ok(_) => panic!("v0.1.0 database has no in-place migration"),
        Err(e) => e.to_string(),
    };
    assert!(
        err2.contains("schema version 1"),
        "unexpected error: {err2}"
    );
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
}

/// Create a realistic v0.2.0 (schema 2) database with old columns/indexes and
/// a few rows, then return its path.
fn create_v2_database(path: &PathBuf) -> FinalityHaltRecord {
    let conn = rusqlite::Connection::open(path).unwrap();
    conn.execute_batch(
        r#"
        CREATE TABLE meta (key TEXT PRIMARY KEY, value TEXT NOT NULL);
        CREATE TABLE blocks (
            hash TEXT PRIMARY KEY,
            height INTEGER NOT NULL,
            parent_hash TEXT NOT NULL,
            data BLOB NOT NULL
        );
        CREATE TABLE transactions (
            block_hash TEXT NOT NULL,
            tx_index INTEGER NOT NULL,
            txid TEXT NOT NULL,
            data BLOB NOT NULL,
            PRIMARY KEY (block_hash, tx_index)
        );
        CREATE TABLE canonical (height INTEGER PRIMARY KEY, hash TEXT NOT NULL);
        CREATE TABLE outputs (
            txid TEXT NOT NULL,
            idx INTEGER NOT NULL,
            stealth_pub BLOB NOT NULL,
            commitment BLOB NOT NULL,
            height INTEGER NOT NULL,
            coinbase INTEGER NOT NULL,
            unlock_height INTEGER NOT NULL,
            PRIMARY KEY (txid, idx)
        );
        CREATE TABLE key_images (key_image BLOB PRIMARY KEY, txid TEXT NOT NULL);
        CREATE INDEX idx_blocks_height ON blocks(height);
        CREATE INDEX idx_blocks_parent ON blocks(parent_hash);
        CREATE INDEX idx_transactions_txid ON transactions(txid);
        CREATE INDEX idx_outputs_height ON outputs(height);
        CREATE INDEX idx_outputs_commitment ON outputs(commitment);
        CREATE INDEX idx_key_images_txid ON key_images(txid);
        "#,
    )
    .unwrap();
    conn.execute(
        "INSERT INTO blocks(hash,height,parent_hash,data) VALUES('h0',0,'p0',x'7b7d')",
        [],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO transactions(block_hash,tx_index,txid,data) VALUES('h0',0,'tx0',x'7b7d')",
        [],
    )
    .unwrap();
    conn.execute("INSERT INTO canonical(height,hash) VALUES(0,'h0')", [])
        .unwrap();
    conn.execute(
        "INSERT INTO outputs(txid,idx,stealth_pub,commitment,height,coinbase,unlock_height) VALUES('tx0',0,x'01',x'02',0,1,10)",
        [],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO key_images(key_image,txid) VALUES(x'03','tx0')",
        [],
    )
    .unwrap();
    let halt = FinalityHaltRecord {
        reason: "v2 finality halt".into(),
        block_hash: Some("abc".into()),
        height: Some(99),
        detected_at: 1_700_000_000,
    };
    let halt_json = serde_json::to_string(&halt).unwrap();
    let meta = [
        ("schema_version", "2"),
        ("tip_hash", &hex_encode(&[9u8; 32])),
        ("tip_height", "0"),
        ("chain_id", &hex_encode(&[8u8; 32])),
        ("operator_note", "keep-me"),
        ("finality_halt", &halt_json),
    ];
    for (k, v) in meta {
        conn.execute(
            "INSERT INTO meta(key,value) VALUES(?1,?2)",
            rusqlite::params![k, v],
        )
        .unwrap();
    }
    halt
}

#[test]
fn schema_v2_database_requires_explicit_migration_which_archives_and_resets_chain() {
    let path = temp_db("v2_migrate");
    let halt = create_v2_database(&path);

    // Opening a v2 DB directly must refuse with migration instructions.
    let err = match SqliteStorage::open(&path) {
        Ok(_) => panic!("v0.2.0 database must not open directly as v0.3.0"),
        Err(e) => e.to_string(),
    };
    assert!(
        err.contains("storage schema version 2"),
        "unexpected error: {err}"
    );
    assert!(err.contains("migrate_v2_to_v3"), "unexpected error: {err}");
    assert!(err.contains("archive"), "unexpected error: {err}");

    // Explicit migration: archives v2 tables and resets chain state.
    let report: MigrationReport = SqliteStorage::migrate_v2_to_v3(&path).unwrap();
    assert_eq!(report.archived_blocks, 1);
    assert_eq!(report.archived_transactions, 1);
    assert_eq!(report.archived_canonical, 1);
    assert_eq!(report.archived_outputs, 1);
    assert_eq!(report.archived_key_images, 1);
    assert!(report.archived_finality_halt);
    assert!(report
        .preserved_meta_keys
        .contains(&"operator_note".to_string()));
    assert!(!report.preserved_meta_keys.contains(&"tip_hash".to_string()));
    assert!(!report.preserved_meta_keys.contains(&"chain_id".to_string()));

    // Archive tables contain the original rows.
    let conn = rusqlite::Connection::open(&path).unwrap();
    for (table, expected) in [
        ("blocks", 1i64),
        ("transactions", 1),
        ("canonical", 1),
        ("outputs", 1),
        ("key_images", 1),
    ] {
        let n: i64 = conn
            .query_row(
                &format!("SELECT COUNT(*) FROM {table}{V2_ARCHIVE_SUFFIX}"),
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(n, expected, "archive {table}");
        let n_live: i64 = conn
            .query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |r| r.get(0))
            .unwrap();
        assert_eq!(n_live, 0, "live v3 table {table} must start empty");
    }
    // v3 columns exist on the fresh tables.
    let mut stmt = conn.prepare("PRAGMA table_info(blocks)").unwrap();
    let cols: Vec<String> = stmt
        .query_map([], |r| r.get::<_, String>(1))
        .unwrap()
        .map(|r| r.unwrap())
        .collect();
    assert!(cols.contains(&"pouw_root".to_string()), "cols: {cols:?}");
    drop(stmt);
    let mut stmt = conn.prepare("PRAGMA table_info(outputs)").unwrap();
    let cols: Vec<String> = stmt
        .query_map([], |r| r.get::<_, String>(1))
        .unwrap()
        .map(|r| r.unwrap())
        .collect();
    assert!(cols.contains(&"range_proof".to_string()), "cols: {cols:?}");
    assert!(cols.contains(&"enc_amount".to_string()), "cols: {cols:?}");
    drop(stmt);
    let has_finality_table: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM sqlite_master WHERE type='table' AND name='finality_halt'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(has_finality_table, 1);
    drop(conn);

    // Reopen with the v3 storage: chain is empty, metadata preserved.
    let store = SqliteStorage::open(&path).unwrap();
    assert_eq!(
        store.schema_version().unwrap().as_deref(),
        Some(SCHEMA_VERSION)
    );
    assert_eq!(
        store.get_meta("schema_migrated_from").unwrap().as_deref(),
        Some("2")
    );
    assert_eq!(
        store.get_meta("operator_note").unwrap().as_deref(),
        Some("keep-me")
    );
    assert!(store.get_meta("tip_hash").unwrap().is_none());
    assert!(store.get_meta("chain_id").unwrap().is_none());
    assert_eq!(store.load_tip_hash().unwrap(), None);
    assert!(store.load_all_blocks().unwrap().is_empty());
    // v2 finality halt is archived, not carried into the resynced chain.
    assert!(store.load_finality_halt().unwrap().is_none());
    let archived: String = store
        .get_meta("finality_halt_v2_archive")
        .unwrap()
        .expect("archived halt record");
    assert_eq!(
        serde_json::from_str::<FinalityHaltRecord>(&archived).unwrap(),
        halt
    );
    assert_eq!(store.check_integrity().unwrap(), "ok");

    // A migrated DB is a normal v3 database: it accepts a new chain.
    let chain = branch(vec![coinbase_tx(0, 40)], &[(5, vec![coinbase_tx(1, 41)])]);
    for b in &chain {
        store.save_block(b).unwrap();
    }
    store.set_canonical_chain(&chain).unwrap();
    assert_eq!(store.load_all_blocks().unwrap().len(), 2);
    assert_eq!(store.check_integrity().unwrap(), "ok");

    // Migrating twice is refused (already at the current schema).
    let err = SqliteStorage::migrate_v2_to_v3(&path)
        .unwrap_err()
        .to_string();
    assert!(
        err.contains("already at the current storage schema version"),
        "{err}"
    );
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
}

#[test]
fn schema_v3_to_v4_migration_is_in_place_and_preserves_chain_data() {
    let path = temp_db("v3_to_v4");
    let chain = branch(vec![coinbase_tx(0, 70)], &[(5, vec![coinbase_tx(1, 71)])]);
    let halt = FinalityHaltRecord {
        reason: "operator review".into(),
        block_hash: Some("ab".repeat(32)),
        height: Some(2),
        detected_at: 1_700_000_100,
    };
    {
        let store = SqliteStorage::open(&path).unwrap();
        for b in &chain {
            store.save_block(b).unwrap();
        }
        store.set_canonical_chain(&chain).unwrap();
        store.save_finality_halt(&halt).unwrap();
        store.set_meta("operator_note", "keep-me").unwrap();
    }
    // Simulate a v0.5.x schema-3 database: mark schema 3 and drop the
    // additive v4 tables.
    {
        let conn = rusqlite::Connection::open(&path).unwrap();
        conn.execute(
            "INSERT OR REPLACE INTO meta(key, value) VALUES('schema_version', '3')",
            [],
        )
        .unwrap();
        conn.execute_batch(
            "DROP TABLE IF EXISTS mempool; DROP TABLE IF EXISTS peer_scores; \
             DROP TABLE IF EXISTS schema_migrations; DELETE FROM meta WHERE key='mempool_snapshot_meta';",
        )
        .unwrap();
    }
    // Opening directly must refuse and point at the explicit migration.
    let err = match SqliteStorage::open(&path) {
        Ok(_) => panic!("schema-3 database must not open directly"),
        Err(e) => e.to_string(),
    };
    assert!(err.contains("storage schema version 3"), "{err}");
    assert!(err.contains("migrate_v3_to_v4"), "{err}");

    let report = SqliteStorage::migrate_v3_to_v4(&path).unwrap();
    assert_eq!(report.blocks_preserved, chain.len() as u64);
    assert!(report.outputs_preserved > 0);
    assert!(report.finality_halt_preserved);
    assert!(report.mempool_table_created);
    assert!(report.peer_scores_table_created);

    let store = SqliteStorage::open(&path).unwrap();
    assert_eq!(
        store.schema_version().unwrap().as_deref(),
        Some(SCHEMA_VERSION)
    );
    assert_eq!(
        store.get_meta("schema_migrated_from").unwrap().as_deref(),
        Some("3")
    );
    assert_eq!(
        store.get_meta("operator_note").unwrap().as_deref(),
        Some("keep-me")
    );
    assert_eq!(store.load_all_blocks().unwrap().len(), chain.len());
    assert_eq!(store.load_finality_halt().unwrap(), Some(halt));
    assert_eq!(store.check_integrity().unwrap(), "ok");
    // New schema-4 tables are usable after migration.
    let snapshot = kostacon_core::mempool::MempoolSnapshot::default();
    store.save_mempool_snapshot(&snapshot).unwrap();
    assert!(store.load_mempool_snapshot().unwrap().is_some());
    store
        .save_peer_scores(&[kostacon_core::storage::PeerScoreRecord {
            addr: "10.0.0.1:18080".into(),
            score: 75,
            events: 2,
            banned_until: 0,
            updated_at: 123,
        }])
        .unwrap();
    assert_eq!(store.load_peer_scores().unwrap().len(), 1);
    // Migrating again is refused.
    let err = SqliteStorage::migrate_v3_to_v4(&path)
        .unwrap_err()
        .to_string();
    assert!(err.contains("already at storage schema version 4"), "{err}");
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
}

#[test]
fn finality_halt_is_persisted_in_its_table_and_survives_reopen() {
    let path = temp_db("finality_halt");
    let record = FinalityHaltRecord {
        reason: "reorg depth 13 exceeds FINALITY_DEPTH 12".into(),
        block_hash: Some(hex_encode(&[7u8; 32])),
        height: Some(120),
        detected_at: 1_780_000_000,
    };
    {
        let store = SqliteStorage::open(&path).unwrap();
        assert!(store.load_finality_halt().unwrap().is_none());
        store.save_finality_halt(&record).unwrap();
        assert_eq!(store.load_finality_halt().unwrap(), Some(record.clone()));
        assert_eq!(store.finality_halt_record().unwrap(), Some(record.clone()));
        // Mirror meta key exists for operator inspection.
        let mirror = store.get_meta("finality_halt").unwrap().unwrap();
        assert_eq!(
            serde_json::from_str::<FinalityHaltRecord>(&mirror).unwrap(),
            record
        );
        // Integrity check accepts a well-formed halt row.
        assert_eq!(store.check_integrity().unwrap(), "ok");
    }
    // Reopen: the halt is restored from the finality_halt table.
    let store = SqliteStorage::open(&path).unwrap();
    assert_eq!(store.load_finality_halt().unwrap(), Some(record.clone()));
    // Overwrite with a newer halt record (id=1 is replaced, not duplicated).
    let record2 = FinalityHaltRecord {
        reason: "second halt".into(),
        block_hash: None,
        height: None,
        detected_at: 1_780_000_100,
    };
    store.save_finality_halt(&record2).unwrap();
    let conn = rusqlite::Connection::open(&path).unwrap();
    let rows: i64 = conn
        .query_row("SELECT COUNT(*) FROM finality_halt", [], |r| r.get(0))
        .unwrap();
    assert_eq!(rows, 1);
    drop(conn);
    assert_eq!(store.load_finality_halt().unwrap(), Some(record2));
    // Clear: gone from table, meta mirror and loader; stays cleared on reopen.
    store.clear_finality_halt().unwrap();
    assert!(store.load_finality_halt().unwrap().is_none());
    assert!(store.get_meta("finality_halt").unwrap().is_none());
    drop(store);
    let reopened = SqliteStorage::open(&path).unwrap();
    assert!(reopened.load_finality_halt().unwrap().is_none());
    assert_eq!(reopened.check_integrity().unwrap(), "ok");
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
}

#[test]
fn prune_removes_only_noncanonical_side_branch_blocks() {
    let path = temp_db("prune");
    let genesis_txs = vec![coinbase_tx(0, 70)];
    let chain_a = branch(
        genesis_txs.clone(),
        &[
            (1, vec![coinbase_tx(1, 71)]),
            (2, vec![coinbase_tx(2, 72), regular_tx(0x71, &[0x73])]),
        ],
    );
    let chain_b = branch(
        genesis_txs,
        &[
            (101, vec![coinbase_tx(1, 81)]),
            (
                102,
                vec![
                    coinbase_tx(2, 82),
                    regular_tx(0x72, &[0x74]),
                    regular_tx(0x73, &[0x75]),
                ],
            ),
            (103, vec![coinbase_tx(3, 83)]),
        ],
    );
    let store = SqliteStorage::open(&path).unwrap();
    for b in chain_a.iter().chain(chain_b.iter().skip(1)) {
        store.save_block(b).unwrap();
    }
    store.set_canonical_chain(&chain_b).unwrap();
    assert_eq!(store.load_all_blocks().unwrap().len(), 6);

    // Prune non-canonical blocks below height 3: chain_a's heights 1 and 2 go,
    // every canonical block (including genesis and heights 1..=2) stays.
    let removed = store.prune_noncanonical_below(3).unwrap();
    assert_eq!(removed, 2);
    let remaining = store.load_all_blocks().unwrap();
    assert_eq!(remaining.len(), 4);
    for blk in &chain_b {
        assert!(remaining.iter().any(|b| b.hash() == blk.hash()));
    }
    // Canonical derived state (outputs + key images) is untouched.
    assert_eq!(store.canonical_output_count().unwrap(), 6);
    assert_eq!(store.canonical_key_image_count().unwrap(), 2);
    // Side-branch transactions were removed together with their blocks.
    let conn = rusqlite::Connection::open(&path).unwrap();
    let orphan_txs: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM transactions WHERE block_hash NOT IN (SELECT hash FROM blocks)",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(orphan_txs, 0);
    drop(conn);
    // Nothing left to prune below the canonical archive.
    assert_eq!(store.prune_noncanonical_below(10).unwrap(), 0);
    assert_eq!(store.check_integrity().unwrap(), "ok");
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
}

#[test]
fn reorg_rebuilds_canonical_state_and_rolls_back_invalid_chain() {
    let path = temp_db("reorg");
    let genesis_txs = vec![coinbase_tx(0, 30)];

    // Branch A (shorter, heavier in this fixture doesn't matter to storage):
    // height 2 includes a regular tx spending key image K1.
    let chain_a = branch(
        genesis_txs.clone(),
        &[
            (1, vec![coinbase_tx(1, 31)]),
            (2, vec![coinbase_tx(2, 32), regular_tx(0x11, &[0x41, 0x42])]),
        ],
    );
    // Branch B (longer): diverges at height 1 and spends key image K2 at h=2.
    let chain_b = branch(
        genesis_txs,
        &[
            (101, vec![coinbase_tx(1, 51)]),
            (
                102,
                vec![coinbase_tx(2, 52), regular_tx(0x22, &[0x61, 0x62])],
            ),
            (103, vec![coinbase_tx(3, 53)]),
        ],
    );
    assert_ne!(chain_a[1].hash(), chain_b[1].hash());

    let store = SqliteStorage::open(&path).unwrap();
    for b in chain_a.iter().chain(chain_b.iter().skip(1)) {
        store.save_block(b).unwrap();
    }
    // 3 + 4 - 1 shared genesis = 6 distinct blocks in the archive.
    assert_eq!(store.load_all_blocks().unwrap().len(), 6);

    // Activate branch A.
    store.set_canonical_chain(&chain_a).unwrap();
    assert_eq!(store.load_tip_hash().unwrap(), Some(chain_a[2].hash()));
    // outputs: genesis 1 + h1 1 + h2 (1 coinbase + 2 regular) = 5.
    assert_eq!(store.canonical_output_count().unwrap(), 5);
    assert_eq!(store.canonical_key_image_count().unwrap(), 1);

    // Reorg to branch B: derived tables must be replaced, not merged.
    store.set_canonical_chain(&chain_b).unwrap();
    assert_eq!(store.load_tip_hash().unwrap(), Some(chain_b[3].hash()));
    // outputs: genesis 1 + h1 1 + h2 3 + h3 1 = 6.
    assert_eq!(store.canonical_output_count().unwrap(), 6);
    // Only K2 remains active; K1 from the disconnected branch is gone.
    assert_eq!(store.canonical_key_image_count().unwrap(), 1);
    let conn = rusqlite::Connection::open(&path).unwrap();
    let k1: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM key_images WHERE key_image = ?1",
            rusqlite::params![point_bytes(0x11).as_slice()],
            |r| r.get(0),
        )
        .unwrap();
    let k2: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM key_images WHERE key_image = ?1",
            rusqlite::params![point_bytes(0x22).as_slice()],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!((k1, k2), (0, 1));
    drop(conn);
    assert_eq!(store.get_meta("tip_height").unwrap().as_deref(), Some("3"));
    assert_eq!(
        store.get_meta("chain_id").unwrap().as_deref(),
        Some(hex_encode(&chain_b[0].hash()).as_str())
    );
    assert_eq!(store.check_integrity().unwrap(), "ok");

    // A non-contiguous chain is rejected and leaves the committed state intact
    // (the whole canonical rebuild runs in one SQLite transaction).
    let bad = vec![chain_b[0].clone(), chain_b[2].clone()];
    let err = store.set_canonical_chain(&bad).unwrap_err();
    assert!(
        err.to_string().contains("not contiguous"),
        "unexpected error: {err}"
    );
    assert_eq!(store.load_tip_hash().unwrap(), Some(chain_b[3].hash()));
    assert_eq!(store.canonical_output_count().unwrap(), 6);
    assert_eq!(store.canonical_key_image_count().unwrap(), 1);
    assert_eq!(store.check_integrity().unwrap(), "ok");

    // Chosen tip hash survives reopen; both branches remain available for sync.
    drop(store);
    let reopened = SqliteStorage::open(&path).unwrap();
    assert_eq!(reopened.load_tip_hash().unwrap(), Some(chain_b[3].hash()));
    assert_eq!(reopened.load_all_blocks().unwrap().len(), 6);
    assert_eq!(reopened.canonical_output_count().unwrap(), 6);
    assert_eq!(reopened.canonical_key_image_count().unwrap(), 1);
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
}

#[test]
fn extended_integrity_detects_corrupted_commitment_range_proof_and_key_image() {
    let path = temp_db("integrity");
    let chain = branch(
        vec![coinbase_tx(0, 20)],
        &[
            (1, vec![coinbase_tx(1, 21)]),
            (2, vec![coinbase_tx(2, 22), regular_tx(0x33, &[0x51])]),
        ],
    );
    let store = SqliteStorage::open(&path).unwrap();
    for b in &chain {
        store.save_block(b).unwrap();
    }
    store.set_canonical_chain(&chain).unwrap();
    assert_eq!(store.check_integrity().unwrap(), "ok");
    drop(store);

    // 1. Replace a range proof with a valid proof for a different commitment.
    let raw = rusqlite::Connection::open(&path).unwrap();
    let good: (String, i64, Vec<u8>, Vec<u8>) = raw
        .query_row(
            "SELECT txid, idx, commitment, range_proof FROM outputs ORDER BY height ASC LIMIT 1",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )
        .unwrap();
    let other_proof: Vec<u8> = raw
        .query_row(
            "SELECT range_proof FROM outputs ORDER BY height DESC LIMIT 1",
            [],
            |r| r.get(0),
        )
        .unwrap();
    raw.execute(
        "UPDATE outputs SET range_proof=?1 WHERE txid=?2 AND idx=?3",
        rusqlite::params![other_proof, good.0, good.1],
    )
    .unwrap();
    drop(raw);
    let store = SqliteStorage::open(&path).unwrap();
    let err = store.check_integrity().unwrap_err().to_string();
    assert!(
        err.contains("range proof does not verify"),
        "unexpected error: {err}"
    );

    // 2. Restore the original proof, then corrupt the commitment bytes.
    let raw = rusqlite::Connection::open(&path).unwrap();
    raw.execute(
        "UPDATE outputs SET range_proof=?1, commitment=?2 WHERE txid=?3 AND idx=?4",
        rusqlite::params![good.3, [0xFFu8; 32].as_slice(), good.0, good.1],
    )
    .unwrap();
    drop(raw);
    let err = store.check_integrity().unwrap_err().to_string();
    assert!(
        err.contains("invalid commitment point"),
        "unexpected error: {err}"
    );

    // 3. Restore the commitment, store a structurally malformed range proof
    // (valid JSON, wrong number of IPA rounds) -> "not well formed".
    let raw = rusqlite::Connection::open(&path).unwrap();
    raw.execute(
        "UPDATE outputs SET commitment=?1 WHERE txid=?2 AND idx=?3",
        rusqlite::params![good.2, good.0, good.1],
    )
    .unwrap();
    let mut rp: serde_json::Value = serde_json::from_slice(&good.3).unwrap();
    rp["l"] = serde_json::json!([]);
    rp["r"] = serde_json::json!([]);
    raw.execute(
        "UPDATE outputs SET range_proof=?1 WHERE txid=?2 AND idx=?3",
        rusqlite::params![serde_json::to_vec(&rp).unwrap(), good.0, good.1],
    )
    .unwrap();
    drop(raw);
    let err = store.check_integrity().unwrap_err().to_string();
    assert!(err.contains("not well formed"), "unexpected error: {err}");

    // 4. Restore the proof, then corrupt a key image to another valid point
    // that is not an input of its referenced transaction.
    let raw = rusqlite::Connection::open(&path).unwrap();
    raw.execute(
        "UPDATE outputs SET range_proof=?1 WHERE txid=?2 AND idx=?3",
        rusqlite::params![good.3, good.0, good.1],
    )
    .unwrap();
    let not_in_tx = point_bytes(0x77);
    raw.execute(
        "UPDATE key_images SET key_image=?1",
        rusqlite::params![not_in_tx.as_slice()],
    )
    .unwrap();
    drop(raw);
    let err = store.check_integrity().unwrap_err().to_string();
    assert!(
        err.contains("not found in transaction"),
        "unexpected error: {err}"
    );

    // 5. Key image referencing a transaction outside the canonical chain.
    let raw = rusqlite::Connection::open(&path).unwrap();
    raw.execute("DELETE FROM key_images", []).unwrap();
    raw.execute(
        "INSERT INTO key_images(key_image, txid) VALUES(?1, ?2)",
        rusqlite::params![point_bytes(0x33).as_slice(), "no-such-txid"],
    )
    .unwrap();
    drop(raw);
    let err = store.check_integrity().unwrap_err().to_string();
    assert!(
        err.contains("missing from the canonical chain"),
        "unexpected error: {err}"
    );

    // 6. Removing the dangling key image restores full integrity.
    let raw = rusqlite::Connection::open(&path).unwrap();
    raw.execute("DELETE FROM key_images", []).unwrap();
    drop(raw);
    let store = SqliteStorage::open(&path).unwrap();
    assert_eq!(store.check_integrity().unwrap(), "ok");
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
}
#[test]
fn decoy_candidates_respect_min_age_and_unlock_rules_using_the_v3_index() {
    let path = temp_db("decoy_index");
    let chain = branch(
        vec![coinbase_tx(0, 60)],
        &[
            (1, vec![coinbase_tx(1, 61)]),
            (2, vec![coinbase_tx(2, 62)]),
            (3, vec![coinbase_tx(3, 63)]),
            (4, vec![coinbase_tx(4, 64), regular_tx(0x44, &[0x65])]),
        ],
    );
    let store = SqliteStorage::open(&path).unwrap();
    for b in &chain {
        store.save_block(b).unwrap();
    }
    store.set_canonical_chain(&chain).unwrap();
    // tip = 4: nothing is mature (age < 10).
    assert!(store.decoy_candidates(4, 10).unwrap().is_empty());
    // The helper never accepts a min_age below DECOY_MIN_AGE_BLOCKS.
    assert!(store.decoy_candidates(9, 0).unwrap().is_empty());
    // Push synthetic mature outputs by committing a longer chain.
    let mut long_chain = chain.clone();
    let mut prev = chain.last().unwrap().hash();
    for h in 5..=45u64 {
        let blk = block_by(prev, h, h, vec![coinbase_tx(h, 100 + h as u8)]);
        prev = blk.hash();
        long_chain.push(blk);
    }
    for b in &long_chain[chain.len()..] {
        store.save_block(b).unwrap();
    }
    store.set_canonical_chain(&long_chain).unwrap();
    let tip = 45u64;
    let cands = store.decoy_candidates(tip, DECOY_MIN_AGE_BLOCKS).unwrap();
    // Heights 0..=35 are mature (age >= 10). Outputs: heights 0..=4 -> 1 each
    // except height 4 has 2 outputs (coinbase + regular), heights 5..=35 -> 1.
    // Total = 36 heights + 1 extra = 37.
    assert_eq!(cands.len(), 37);
    for (_, _, h) in &cands {
        assert!(
            *h <= tip - DECOY_MIN_AGE_BLOCKS,
            "immature candidate at {h}"
        );
        assert!(tip - *h >= DECOY_MIN_AGE_BLOCKS);
    }
    assert!(cands.iter().any(|(_, _, h)| *h == 35));
    assert!(!cands.iter().any(|(_, _, h)| *h > 35));
    // A larger min_age shrinks the pool.
    let cands20 = store.decoy_candidates(tip, 20).unwrap();
    assert!(cands20.iter().all(|(_, _, h)| *h <= tip - 20));
    assert!(cands20.len() < cands.len());
    // Query plan uses the decoy-selection index.
    let conn = rusqlite::Connection::open(&path).unwrap();
    let plan: String = conn
        .query_row(
            "EXPLAIN QUERY PLAN SELECT txid, idx, height FROM outputs WHERE height <= 35 AND unlock_height <= 45",
            [],
            |r| r.get(3),
        )
        .unwrap();
    assert!(
        plan.to_lowercase().contains("idx_outputs"),
        "expected an outputs index in plan: {plan}"
    );
    drop(conn);
    // Unlock heights follow the v0.3.0 rule (height + 10 for every output).
    let stmt_check = rusqlite::Connection::open(&path).unwrap();
    let row: (i64, i64, i64) = stmt_check
        .query_row(
            "SELECT height, unlock_height, coinbase FROM outputs ORDER BY height ASC LIMIT 1",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .unwrap();
    assert_eq!(row.1, row.0 + COINBASE_MATURITY as i64);
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
}

#[test]
fn tip_hash_meta_roundtrip_and_missing_db_is_empty() {
    let path = temp_db("empty");
    let store = SqliteStorage::open(&path).unwrap();
    assert_eq!(store.load_tip_hash().unwrap(), None);
    assert_eq!(store.load_all_blocks().unwrap().len(), 0);
    assert_eq!(store.get_meta("tip_hash").unwrap(), None);
    assert_eq!(store.check_integrity().unwrap(), "ok");
    store.set_meta("custom", "value").unwrap();
    assert_eq!(store.get_meta("custom").unwrap().as_deref(), Some("value"));
    // Invalid stored tip hex decodes as an error rather than a panic.
    store.set_meta("tip_hash", "zz").unwrap();
    assert!(store.load_tip_hash().is_err());
    // Valid hex decodes.
    store.set_meta("tip_hash", &hex_encode(&[7u8; 32])).unwrap();
    assert_eq!(store.load_tip_hash().unwrap(), Some([7u8; 32]));
    assert_eq!(hex_decode_32(&hex_encode(&[7u8; 32])).unwrap(), [7u8; 32]);
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
}

#[test]
fn mempool_snapshot_load_rejects_wrong_version_and_bounds_rbf_history() {
    use kostacon_core::mempool::{MempoolSnapshot, MAX_RBF_HISTORY, MEMPOOL_SNAPSHOT_VERSION};

    let path = temp_db("mempool_version_history");
    let store = SqliteStorage::open(&path).unwrap();

    // A stored meta record with an unsupported version must not be loaded.
    let wrong_version = MempoolSnapshot {
        version: MEMPOOL_SNAPSHOT_VERSION + 1,
        ..Default::default()
    };
    store.save_mempool_snapshot(&wrong_version).unwrap();
    let err = store.load_mempool_snapshot().unwrap_err().to_string();
    assert!(
        err.contains("unsupported mempool snapshot version"),
        "{err}"
    );

    // A current-version snapshot with oversized replacement history is
    // bounded on load (schema v4 and the serialized format are unchanged).
    let mut snapshot = MempoolSnapshot::default();
    let total = MAX_RBF_HISTORY + 16;
    for i in 0..total {
        let mut old = [0u8; 32];
        old[..8].copy_from_slice(&(i as u64).to_be_bytes());
        let mut new = [0xCCu8; 32];
        new[8..16].copy_from_slice(&(i as u64).to_be_bytes());
        snapshot.replaced_by.insert(old, new);
    }
    store.save_mempool_snapshot(&snapshot).unwrap();
    let loaded = store
        .load_mempool_snapshot()
        .unwrap()
        .expect("saved mempool snapshot");
    assert_eq!(loaded.version, MEMPOOL_SNAPSHOT_VERSION);
    assert_eq!(loaded.replaced_by.len(), MAX_RBF_HISTORY);
    drop(store);
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
}
