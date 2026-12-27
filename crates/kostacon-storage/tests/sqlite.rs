//! SQLite storage contract tests: persistence across reopen, canonical state
//! rebuilds, reorg switching and atomic rollback of an invalid chain.

use kostacon_core::storage::Storage;
use kostacon_core::types::{Block, BlockHeader, OutPoint, Transaction, TxInput, TxOutput};
use kostacon_crypto::coinbase::CoinbaseProof;
use kostacon_crypto::hash::{hex_decode_32, hex_encode};
use kostacon_crypto::{Commitment, RangeProof, RingSignature};
use kostacon_storage::SqliteStorage;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

fn empty_range_proof() -> RangeProof {
    RangeProof::empty()
}

fn output(seed: u8) -> TxOutput {
    TxOutput {
        stealth_pub: [seed; 32],
        commitment: Commitment([seed.wrapping_add(1); 32]),
        enc_amount: [seed; 8],
        range_proof: empty_range_proof(),
    }
}

fn coinbase_tx(height: u64, seed: u8) -> Transaction {
    Transaction {
        version: 2,
        coinbase_height: Some(height),
        fee_tier: 0,
        inputs: Vec::new(),
        outputs: vec![output(seed)],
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
    Transaction {
        version: 2,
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
            key_image: [key_image; 32],
            commitment: Commitment([key_image; 32]),
            signature: RingSignature {
                c1: [key_image; 32],
                d: [key_image.wrapping_add(1); 32],
                s: vec![[key_image; 32]; 4],
            },
        }],
        outputs: output_seeds.iter().map(|s| output(*s)).collect(),
        fee_commitment: Some(Commitment([key_image.wrapping_add(9); 32])),
        fee_range_proof: Some(empty_range_proof()),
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
fn persists_blocks_canonical_outputs_and_key_images_across_reopen() {
    let path = temp_db("persist");
    let genesis_txs = vec![coinbase_tx(0, 10)];
    let chain = branch(
        genesis_txs.clone(),
        &[
            (1, vec![coinbase_tx(1, 11)]),
            (2, vec![coinbase_tx(2, 12)]),
            (3, vec![coinbase_tx(3, 13), regular_tx(0xAA, &[0x21, 0x22])]),
        ],
    );
    assert_eq!(chain.len(), 4);
    let tip3 = chain[3].hash();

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
        assert_eq!(store.load_tip_hash().unwrap(), Some(tip3));
        assert_eq!(store.get_meta("tip_height").unwrap().as_deref(), Some("3"));
        // 4 coinbase outputs + 2 regular outputs.
        assert_eq!(store.canonical_output_count().unwrap(), 6);
        assert_eq!(store.canonical_key_image_count().unwrap(), 1);
    }

    // Reopen from disk: every derived table and metadata value is restored.
    let store = SqliteStorage::open(&path).unwrap();
    let all = store.load_all_blocks().unwrap();
    assert_eq!(all.len(), 4);
    assert_eq!(all[0].hash(), chain[0].hash());
    assert_eq!(all[3].hash(), tip3);
    assert_eq!(store.load_tip_hash().unwrap(), Some(tip3));
    assert_eq!(
        store.get_meta("chain_id").unwrap().as_deref(),
        Some(hex_encode(&chain[0].hash()).as_str())
    );
    assert_eq!(store.get_meta("tip_height").unwrap().as_deref(), Some("3"));
    assert_eq!(store.canonical_output_count().unwrap(), 6);
    assert_eq!(store.canonical_key_image_count().unwrap(), 1);
    // Stored transaction bodies round-trip (coinbase proof / key image intact).
    let block3 = &all[3];
    assert_eq!(block3.transactions.len(), 2);
    assert!(block3.transactions[0].is_coinbase());
    assert_eq!(block3.transactions[1].inputs[0].key_image, [0xAA; 32]);
    assert_eq!(block3.transactions[1].fee_tier, 1);
    assert_eq!(
        store.get_meta("schema_version").unwrap().as_deref(),
        Some("2")
    );
    assert_eq!(store.check_integrity().unwrap(), "ok");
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
        Ok(_) => panic!("v0.1.0 database must not open as v0.2.0"),
        Err(e) => e.to_string(),
    };
    assert!(
        err.contains("storage schema version 1"),
        "unexpected error: {err}"
    );
    assert!(
        err.contains("incompatible with v0.2.0"),
        "unexpected error: {err}"
    );
    assert!(err.contains("resync"), "unexpected error: {err}");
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
            rusqlite::params![[0x11u8; 32].as_slice()],
            |r| r.get(0),
        )
        .unwrap();
    let k2: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM key_images WHERE key_image = ?1",
            rusqlite::params![[0x22u8; 32].as_slice()],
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
fn tip_hash_meta_roundtrip_and_missing_db_is_empty() {
    let path = temp_db("empty");
    let store = SqliteStorage::open(&path).unwrap();
    assert_eq!(store.load_tip_hash().unwrap(), None);
    assert_eq!(store.load_all_blocks().unwrap().len(), 0);
    assert_eq!(store.get_meta("tip_hash").unwrap(), None);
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
