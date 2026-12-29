//! Contract tests for the public test infrastructure interfaces.

use kostacon_core::mempool::Mempool;
use kostacon_core::params::MIN_FEE;
use kostacon_core::storage::Storage;
use kostacon_net::transport::{split_host_port, Transport};
use kostacon_test_utils::{
    FuzzCorpus, MockStorage, MockTransport, PropertyTestHarness, TestFixture, TEST_SEED,
};
use proptest::prelude::*;
use std::cell::RefCell;
use std::io::{Read, Write};
use std::time::Duration;

#[test]
fn fixture_is_deterministic_and_builds_a_consensus_valid_transaction() {
    let fixture = TestFixture::new();
    assert_eq!(fixture.wallet.seed_bytes(), TEST_SEED);
    assert_eq!(fixture.blocks.len(), 18);
    assert_eq!(fixture.next_height, 18);
    assert_eq!(
        fixture.blocks[0].hash(),
        kostacon_test_utils::genesis_block().hash()
    );

    // Keys, addresses and the shape of the chain are deterministic. Proofs and
    // signatures use the production OsRng, so block hashes are intentionally
    // not asserted to be byte-identical across fixture constructions.
    let other = TestFixture::new();
    assert_eq!(fixture.blocks.len(), other.blocks.len());
    assert_eq!(fixture.next_height, other.next_height);
    assert_eq!(fixture.tip().header.timestamp, other.tip().header.timestamp);
    assert_eq!(
        fixture.wallet.address_at(0).encode(),
        other.wallet.address_at(0).encode()
    );

    let tx = fixture.build_transaction(100_000_000, Some(MIN_FEE));
    let mut mempool = Mempool::new();
    mempool
        .add_at(tx, &fixture.state, fixture.next_height, 1_700_000_000)
        .expect("fixture transaction must pass consensus validation");
    assert_eq!(mempool.len(), 1);
}

#[test]
fn fixture_mined_block_validates_and_advances_state() {
    let mut fixture = TestFixture::new();
    let tx = fixture.build_transaction(100_000_000, Some(MIN_FEE));
    let block = fixture.mine_next_block(vec![tx]);
    assert_eq!(block.header.height, 18);
    assert_eq!(block.transactions.len(), 2);
    assert_eq!(fixture.next_height, 19);
    assert_eq!(fixture.state.height, 18);
    assert!(block.has_valid_merkle_root());
}

#[test]
fn mock_storage_roundtrips_blocks_finality_and_injected_failures() {
    let fixture = TestFixture::new();
    let storage = MockStorage::with_blocks(&fixture.blocks);
    assert_eq!(storage.load_all_blocks().unwrap().len(), 18);
    assert_eq!(storage.load_tip_hash().unwrap(), Some(fixture.tip().hash()));
    assert_eq!(storage.integrity_check().unwrap(), "ok");

    let record = kostacon_core::FinalityHaltRecord {
        reason: "test halt".into(),
        block_hash: None,
        height: Some(18),
        detected_at: 1_700_000_000,
    };
    storage.save_finality_halt(&record).unwrap();
    assert_eq!(storage.load_finality_halt().unwrap(), Some(record));
    storage.clear_finality_halt().unwrap();
    assert!(storage.load_finality_halt().unwrap().is_none());

    let before = storage.load_tip_hash().unwrap();
    storage.set_fail_set_canonical(true);
    assert!(storage.set_canonical_chain(&fixture.blocks).is_err());
    assert_eq!(
        storage.load_tip_hash().unwrap(),
        before,
        "failed canonical update must not change the tip"
    );
    storage.set_fail_set_canonical(false);

    storage.set_fail_save_block(true);
    assert!(storage.save_block(fixture.tip()).is_err());
    storage.set_fail_save_block(false);

    storage.set_fail_integrity(true);
    assert!(storage.integrity_check().is_err());
    storage.set_fail_integrity(false);

    storage.set_fail_meta(true);
    assert!(storage.get_meta("k").is_err());
    assert!(storage.set_meta("k", "v").is_err());
    storage.set_fail_meta(false);
}

#[test]
fn mock_transport_binds_dials_and_moves_bytes_both_ways() {
    let transport = MockTransport::new();
    let listener = transport.bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr_string().unwrap();
    let (_, port) = split_host_port(&addr).unwrap();
    assert!(transport.supports_onion());

    let mut client = transport.dial(&addr, Duration::from_millis(10)).unwrap();
    let (mut server, peer) = loop {
        match listener.accept().unwrap() {
            Some(pair) => break pair,
            None => std::thread::yield_now(),
        }
    };
    assert!(peer.starts_with("127.0.0.1:"));
    client.write_all(b"ping").unwrap();
    let mut buf = [0u8; 4];
    for attempt in 0..10_000 {
        match server.read(&mut buf) {
            Ok(4) => break,
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                assert!(attempt < 9_999, "mock stream never delivered bytes");
                std::thread::yield_now();
            }
            other => panic!("unexpected read result: {other:?}"),
        }
    }
    assert_eq!(&buf, b"ping");
    server.write_all(b"pong").unwrap();
    let mut reply = [0u8; 4];
    loop {
        match client.read(&mut reply) {
            Ok(4) => break,
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => std::thread::yield_now(),
            other => panic!("unexpected reply read: {other:?}"),
        }
    }
    assert_eq!(&reply, b"pong");
    assert_eq!(transport.dials(), vec![addr]);

    let missing = match transport.dial(
        &format!("127.0.0.1:{}", port.wrapping_add(1)),
        Duration::from_millis(10),
    ) {
        Ok(_) => panic!("dial to an unbound mock port must fail"),
        Err(error) => error,
    };
    assert_eq!(missing.kind(), std::io::ErrorKind::ConnectionRefused);

    let onion = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa.onion:18080";
    let no_onion = MockTransport::with_onion(false);
    assert!(!no_onion.supports_onion());
    assert!(no_onion.dial(onion, Duration::from_millis(1)).is_err());
    // Unused mutable binding is intentional: the transport records failed dials.
    assert_eq!(no_onion.dials().len(), 1);
}

#[test]
fn property_harness_is_reproducible() {
    let harness = PropertyTestHarness::new(64);
    let seen = RefCell::new(Vec::new());
    harness
        .run(any::<u32>(), |value| {
            seen.borrow_mut().push(value);
            Ok(())
        })
        .unwrap();
    let again = RefCell::new(Vec::new());
    harness
        .run(any::<u32>(), |value| {
            again.borrow_mut().push(value);
            Ok(())
        })
        .unwrap();
    assert_eq!(
        *seen.borrow(),
        *again.borrow(),
        "fixed-seed harness must be reproducible"
    );
    assert_eq!(seen.borrow().len(), 64);
}

#[test]
fn fuzz_corpus_loads_synthetic_mutates_deterministically_and_replays() {
    let corpus = FuzzCorpus::bundled().unwrap();
    assert!(corpus.len() >= 19, "checked-in corpus must be loaded");
    assert!(corpus.seeds().iter().any(|s| s.name.starts_with("frame/")));
    let first = &corpus.seeds()[0];
    assert_eq!(
        corpus.mutate(0, 12345),
        corpus.mutate(0, 12345),
        "mutation must be deterministic"
    );
    assert!(!first.name.is_empty());

    let synthetic = FuzzCorpus::synthetic(1_000);
    assert_eq!(synthetic.len(), 1_000);
    let mut seen = 0usize;
    synthetic.replay(|_name, _bytes| seen += 1);
    assert_eq!(seen, 2_000, "each seed is replayed with one mutation");
    assert!(FuzzCorpus::from_dir("definitely-missing-corpus-dir").is_err());
}
