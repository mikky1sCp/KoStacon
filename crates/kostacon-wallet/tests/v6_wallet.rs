//! v0.6.0 wallet acceptance tests: variable ring sizes (8/16/32), calibrated
//! decoy integration, watch-only (view-key-only) scanning and one-time
//! subaddress linkability, plus parallel/incremental scan equivalence.

use kostacon_core::builder::build_coinbase;
use kostacon_core::params::{block_subsidy, DECOY_MIN_AGE_BLOCKS, MIN_FEE, MIN_RING_SIZE};
use kostacon_core::types::{Block, ChainState, Hash32, Transaction};
use kostacon_core::validation::validate_regular_transaction;
use kostacon_crypto::keys::encode_secret;
use kostacon_wallet::watch_only::WatchOnlyWallet;
use kostacon_wallet::{Wallet, WalletScanState};
use std::collections::HashSet;

fn make_chain(wallet: &Wallet, blocks: u64) -> (Vec<Block>, ChainState) {
    let addr = wallet.address_at(0);
    let mut blocks_vec = Vec::new();
    let mut prev: Hash32 = [0u8; 32];
    for h in 0..blocks {
        let tx = build_coinbase(h, &addr, block_subsidy(h)).unwrap();
        let header = Block::header_with_root(h, prev, 1_767_225_600 + h * 2, 4, vec![tx.clone()]);
        let block = Block {
            header,
            transactions: vec![tx],
        };
        prev = block.hash();
        blocks_vec.push(block);
    }
    let state = ChainState::from_blocks(&blocks_vec);
    (blocks_vec, state)
}

/// Append one block containing `txs` plus a coinbase to `wallet`'s main
/// address, updating the chain state. Does not mine PoW (wallet tests do not
/// validate ancestor PoW).
fn append_tx_block(
    wallet: &Wallet,
    blocks: &mut Vec<Block>,
    state: &mut ChainState,
    txs: Vec<Transaction>,
) -> Block {
    let height = blocks.len() as u64;
    let prev = blocks.last().map(|b| b.hash()).unwrap_or([0u8; 32]);
    let coinbase = build_coinbase(height, &wallet.address_at(0), block_subsidy(height)).unwrap();
    let mut all = Vec::with_capacity(txs.len() + 1);
    all.push(coinbase);
    all.extend(txs);
    let header = Block::header_with_root(height, prev, 1_767_225_600 + height * 2, 4, all.clone());
    let block = Block {
        header,
        transactions: all,
    };
    blocks.push(block.clone());
    *state = ChainState::from_blocks(blocks);
    block
}

fn validate_tx(tx: &Transaction, state: &ChainState, next_height: u64) -> Result<(), String> {
    validate_regular_transaction(tx, state, &HashSet::new(), &HashSet::new(), next_height)
        .map_err(|e| e.to_string())
}

#[test]
fn wallet_builds_valid_transactions_for_ring_sizes_8_16_and_32() {
    // 46 blocks => 36 unlocked outputs at next height 46 (h + 10 <= 46).
    let mut alice = Wallet::from_seed([0x31; 32]);
    alice.allocate_address();
    let bob = Wallet::from_seed([0x32; 32]);
    let (blocks, state) = make_chain(&alice, 46);
    let next_height = 46;

    for n in [8usize, 16, 32] {
        alice.set_ring_size(n).unwrap();
        assert_eq!(alice.ring_size(), n);
        let tx = alice
            .build_transaction(
                &blocks,
                &state,
                &bob.address_at(0),
                100_000_000,
                Some(MIN_FEE),
                next_height,
            )
            .unwrap_or_else(|e| panic!("ring {n} build failed: {e}"));
        for input in &tx.inputs {
            assert_eq!(input.ring.len(), n, "ring size requested {n}");
            assert_eq!(input.signature.s.len(), n);
            let unique: HashSet<_> = input.ring.iter().collect();
            assert_eq!(unique.len(), n, "ring members must be distinct");
            // Every ring member must exist in the chain state and be unlocked.
            for op in &input.ring {
                let meta = state
                    .outputs
                    .get(op)
                    .unwrap_or_else(|| panic!("ring member {op:?} missing from state"));
                assert!(meta.unlock_height <= next_height);
            }
        }
        validate_tx(&tx, &state, next_height)
            .unwrap_or_else(|e| panic!("ring {n} validation failed: {e}"));
    }
}

#[test]
fn wallet_degrades_ring_on_a_small_chain_but_never_below_eight() {
    let mut alice = Wallet::from_seed([0x33; 32]);
    alice.allocate_address();
    let bob = Wallet::from_seed([0x34; 32]);
    let (blocks, state) = make_chain(&alice, 18);
    // Next height 18: only 9 unlocked outputs, so ring 16 degrades to 9.
    let tx = alice
        .build_transaction(
            &blocks,
            &state,
            &bob.address_at(0),
            100_000_000,
            Some(MIN_FEE),
            18,
        )
        .unwrap();
    let ring_len = tx.inputs[0].ring.len();
    assert!(
        (MIN_RING_SIZE..16).contains(&ring_len),
        "expected degraded ring in 8..16, got {ring_len}"
    );
    validate_tx(&tx, &state, 18).unwrap();
}

#[test]
fn wallet_decoys_respect_age_exclusion_and_exist_in_chain_state() {
    let mut alice = Wallet::from_seed([0x35; 32]);
    alice.allocate_address();
    alice.set_ring_size(16).unwrap();
    let bob = Wallet::from_seed([0x36; 32]);
    let (blocks, state) = make_chain(&alice, 40);
    let next_height = 40;
    let owned = alice.scan_blocks(&blocks, &state.key_images);

    for round in 0..3 {
        // Vary the payment amount to exercise different input selections.
        let amount = (round as u64 + 1) * 100_000_000;
        let tx = alice
            .build_transaction(
                &blocks,
                &state,
                &bob.address_at(0),
                amount,
                Some(MIN_FEE),
                next_height,
            )
            .unwrap();
        // Real inputs are the owned outpoints whose key images appear in tx.
        let real: HashSet<_> = owned
            .iter()
            .filter(|o| {
                o.key_image()
                    .map(|ki| tx.inputs.iter().any(|i| i.key_image == ki))
                    .unwrap_or(false)
            })
            .map(|o| o.outpoint.clone())
            .collect();
        assert!(!real.is_empty());
        for input in &tx.inputs {
            for member in &input.ring {
                let meta = state.outputs.get(member).expect("ring member exists");
                if !real.contains(member) {
                    // Decoys (which are not real inputs) must be mature.
                    let age = next_height.saturating_sub(meta.height);
                    assert!(
                        age >= DECOY_MIN_AGE_BLOCKS,
                        "decoy age {age} below minimum {DECOY_MIN_AGE_BLOCKS}"
                    );
                }
            }
            // Exactly one ring member is a real input.
            let reals_in_ring = input.ring.iter().filter(|m| real.contains(*m)).count();
            assert_eq!(
                reals_in_ring, 1,
                "each input ring has exactly one real member"
            );
        }
        validate_tx(&tx, &state, next_height).unwrap();
    }
}

#[test]
fn one_time_subaddresses_are_distinct_and_reject_reuse() {
    let mut alice = Wallet::from_seed([0x41; 32]);
    let (idx0, main) = alice.allocate_address();
    assert_eq!(idx0, 0);
    assert!(!alice.is_one_time_subaddress(0));
    assert!(alice.one_time_subaddress_at(0).is_err());
    assert!(
        alice.one_time_subaddress_at(1).is_err(),
        "not allocated yet"
    );

    let (i1, s1) = alice.allocate_one_time_subaddress();
    let (i2, s2) = alice.allocate_one_time_subaddress();
    let (i3, s3) = alice.allocate_one_time_subaddress();
    assert_eq!((i1, i2, i3), (1, 2, 3));
    assert_eq!(s1, alice.one_time_subaddress_at(1).unwrap());
    assert_eq!(s2, alice.address_at(2));
    assert_eq!(s3, alice.address_at(3));
    let all = [main.clone(), s1.clone(), s2.clone(), s3.clone()];
    for a in &all {
        assert!(a.validate().is_ok());
    }
    for i in 0..all.len() {
        for j in (i + 1)..all.len() {
            assert_ne!(all[i], all[j], "addresses/subaddresses must be unique");
            assert_ne!(all[i].encode(), all[j].encode());
        }
    }
    for (idx, addr) in [(1u32, s1.clone()), (2u32, s2.clone()), (3u32, s3.clone())] {
        assert!(addr.is_subaddress());
        assert!(addr.encode().starts_with("ksub1"));
        assert!(alice.is_one_time_subaddress(idx));
        assert!(!alice.is_one_time_subaddress(4));
    }
    // A subaddress never encodes the main address.
    assert!(!s1.encode().contains(&main.encode()));
    // Deterministic derivation for (major 0, minor index) from the wallet's
    // per-index key pair; no index shares a secret with the main address.
    let (a0, b0) = alice.secrets_at(0);
    for (idx, addr) in [(1u32, s1.clone()), (2u32, s2.clone()), (3u32, s3.clone())] {
        let (a, b) = alice.secrets_at(idx);
        let derived = kostacon_crypto::Address::subaddress(&a, &b, 0, idx);
        assert_eq!(addr, derived.address);
        assert_eq!(alice.spend_secret_at(idx), derived.spend_secret);
        assert_ne!(a, a0);
        assert_ne!(b, b0);
        assert_ne!(alice.spend_secret_at(idx), b);
    }
}

#[test]
fn watch_only_wallet_scans_subaddresses_and_cannot_spend() {
    let mut alice = Wallet::from_seed([0x51; 32]);
    let (_, main) = alice.allocate_address();
    let (_, sub1) = alice.allocate_one_time_subaddress();
    let (_, sub2) = alice.allocate_one_time_subaddress();
    let bob = Wallet::from_seed([0x52; 32]);

    let (mut blocks, mut state) = make_chain(&alice, 18);
    let next_height = 18;
    // Pay to sub1 and sub2 in separate blocks; both are recognized by the
    // owner's single view key, linking them only for the key holder.
    let tx1 = alice
        .build_transaction(
            &blocks,
            &state,
            &sub1,
            200_000_000,
            Some(MIN_FEE),
            next_height,
        )
        .unwrap();
    append_tx_block(&alice, &mut blocks, &mut state, vec![tx1]);
    let next_height = blocks.len() as u64;
    let tx2 = alice
        .build_transaction(
            &blocks,
            &state,
            &sub2,
            300_000_000,
            Some(MIN_FEE),
            next_height,
        )
        .unwrap();
    append_tx_block(&alice, &mut blocks, &mut state, vec![tx2]);

    let view_hex = encode_secret(&alice.secrets_at(0).0);
    let view1 = encode_secret(&alice.secrets_at(1).0);
    let view2 = encode_secret(&alice.secrets_at(2).0);
    // The built-in wallet derives one independent view key per address index,
    // so subaddresses are watched by adding each address with its view key.
    let mut watch = WatchOnlyWallet::new(&view_hex, vec![main.clone()]).unwrap();
    assert!(!watch.can_spend());
    assert_eq!(watch.address_count(), 1);
    watch
        .add_address_with_view_key(&view1, sub1.clone())
        .unwrap();
    watch
        .add_address_with_view_key(&view2, sub2.clone())
        .unwrap();
    assert_eq!(watch.address_count(), 3);
    assert!(watch.add_address(sub2.clone()).is_err());
    assert!(watch.add_address(bob.address_at(0)).is_err());
    assert!(watch
        .add_address_with_view_key(&view_hex, sub2.clone())
        .is_err());
    assert!(watch
        .add_address_with_view_key("not-hex", sub2.clone())
        .is_err());

    let found = watch.scan_blocks(&blocks);
    let sub1_outputs: Vec<_> = found
        .iter()
        .filter(|o| o.address_index == 1 && !o.coinbase)
        .collect();
    let sub2_outputs: Vec<_> = found
        .iter()
        .filter(|o| o.address_index == 2 && !o.coinbase)
        .collect();
    assert_eq!(sub1_outputs.len(), 1, "subaddress 1 output recognized");
    assert_eq!(sub1_outputs[0].amount, 200_000_000);
    assert_eq!(sub2_outputs.len(), 1, "subaddress 2 output recognized");
    assert_eq!(sub2_outputs[0].amount, 300_000_000);
    assert!(found.iter().all(|o| o.spent.is_none()));
    assert!(watch.scan_calls() >= 1 && watch.scan_calls() == blocks.len() as u64);
    assert!(watch
        .describe_output(sub1_outputs[0])
        .contains("amount=200000000"));

    let next_height = blocks.len() as u64 + 1;
    let bal = watch.balance_from_owned(&found, next_height);
    let expected_total: u64 = found.iter().map(|o| o.amount).sum();
    let expected_immature: u64 = found
        .iter()
        .filter(|o| o.unlock_height > next_height)
        .map(|o| o.amount)
        .sum();
    assert_eq!(bal.total, expected_total);
    assert_eq!(bal.immature, expected_immature);
    assert_eq!(bal.total, bal.available + bal.immature);
    assert!(
        bal.immature >= 500_000_000,
        "subaddress payments arrived at heights > 18 and are immature"
    );

    // Trying to spend from a watch-only wallet is a hard error.
    let err = watch
        .try_spend(&bob.address_at(0), 100_000_000)
        .expect_err("watch-only wallet must refuse to spend");
    let text = err.to_string();
    assert!(
        text.contains("watch-only wallet has no spend key"),
        "{text}"
    );

    // Wrong view key / unrelated address are both rejected.
    let wrong_view = encode_secret(&bob.secrets_at(0).0);
    let err = WatchOnlyWallet::new(&wrong_view, vec![main.clone()])
        .err()
        .unwrap()
        .to_string();
    assert!(err.contains("view key does not correspond"), "{err}");
    let err = WatchOnlyWallet::new(&view_hex, vec![bob.address_at(0)])
        .err()
        .unwrap()
        .to_string();
    assert!(err.contains("view key does not correspond"), "{err}");
    assert!(WatchOnlyWallet::new(&view_hex, vec![]).is_err());
    assert!(WatchOnlyWallet::new("not-hex", vec![main.clone()]).is_err());

    // A main-only view does not recognize the subaddress payments (the
    // spending wallet must hand out the subaddresses to be watched).
    let mut main_only = WatchOnlyWallet::from_address(&view_hex, main.clone()).unwrap();
    let main_found = main_only.scan_blocks(&blocks);
    assert!(main_found.iter().all(|o| o.address_index == 0));
    assert!(
        !main_found
            .iter()
            .any(|o| o.amount == 200_000_000 || o.amount == 300_000_000),
        "main-only watch must not recognize subaddress payments"
    );

    // Foreign view key recognizes nothing.
    let mut foreign = WatchOnlyWallet::from_address(&wrong_view, bob.address_at(0)).unwrap();
    assert!(foreign.scan_blocks(&blocks).is_empty());

    // A tampered Bulletproof on an owned output must not be reported.
    let mut tampered_blocks = blocks.clone();
    let mut flipped = false;
    for block in &mut tampered_blocks {
        for tx in &mut block.transactions {
            if tx.is_coinbase() {
                // Flip the coinbase range proof of one output.
                tx.outputs[0].range_proof.t_hat[0] ^= 1;
                flipped = true;
                break;
            }
        }
        if flipped {
            break;
        }
    }
    assert!(flipped);
    let mut watch_tampered = WatchOnlyWallet::new(&view_hex, vec![main.clone()]).unwrap();
    watch_tampered
        .add_address_with_view_key(&view1, sub1.clone())
        .unwrap();
    watch_tampered
        .add_address_with_view_key(&view2, sub2.clone())
        .unwrap();
    let tampered_found = watch_tampered.scan_blocks(&tampered_blocks);
    assert_eq!(
        tampered_found.len(),
        found.len() - 1,
        "tampered output must be dropped by range-proof verification"
    );

    // Wallet balance math sanity: the spending wallet sees the same outputs
    // and additionally tracks which of them are spent via key images; the
    // watch-only wallet cannot know spend status, so its gross total equals
    // the spending wallet's unspent total plus spent value.
    let owned = alice.scan_blocks(&blocks, &state.key_images);
    let alice_bal = alice.balance_from_owned(&owned, next_height);
    assert!(alice_bal.spent > 0, "spending wallet knows spent inputs");
    assert_eq!(
        alice_bal.total + alice_bal.spent,
        found.iter().map(|o| o.amount).sum::<u64>()
    );
}

fn owned_key(
    o: &kostacon_wallet::OwnedOutput,
) -> (kostacon_core::types::OutPoint, u32, u64, u64, bool) {
    (
        o.outpoint.clone(),
        o.address_index,
        o.amount,
        o.height,
        o.spent,
    )
}

#[test]
fn parallel_and_incremental_scanning_match_the_full_scan() {
    let mut alice = Wallet::from_seed([0x61; 32]);
    alice.allocate_address();
    alice.allocate_one_time_subaddress();
    let _bob = Wallet::from_seed([0x62; 32]);
    let (mut blocks, mut state) = make_chain(&alice, 20);
    let tx = alice
        .build_transaction(
            &blocks,
            &state,
            &alice.address_at(1),
            100_000_000,
            Some(MIN_FEE),
            20,
        )
        .unwrap();
    append_tx_block(&alice, &mut blocks, &mut state, vec![tx]);
    for _ in 0..8 {
        append_tx_block(&alice, &mut blocks, &mut state, vec![]);
    }

    let full = alice.scan_blocks(&blocks, &state.key_images);
    let full_parallel = alice.scan_blocks_parallel(&blocks, &state.key_images);
    let full_keys: Vec<_> = full.iter().map(owned_key).collect();
    let parallel_keys: Vec<_> = full_parallel.iter().map(owned_key).collect();
    assert_eq!(full_keys, parallel_keys, "block order must be preserved");

    // Incremental sequential: first half then second half.
    let mut inc = WalletScanState::default();
    let split = blocks.len() / 2;
    let a = alice.scan_incremental(&blocks[..split], &state.key_images, &mut inc);
    let b = alice.scan_incremental(&blocks[split..], &state.key_images, &mut inc);
    assert_eq!(a + b, full.len());
    assert_eq!(inc.last_height, Some((blocks.len() - 1) as u64));
    let inc_keys: Vec<_> = inc.owned.iter().map(owned_key).collect();
    assert_eq!(inc_keys, full_keys);
    // Re-scanning already covered blocks adds nothing.
    assert_eq!(
        alice.scan_incremental(&blocks, &state.key_images, &mut inc),
        0
    );
    assert_eq!(inc.owned.len(), full.len());

    // Incremental parallel with unsorted/overlapping input chunks.
    let mut inc_par = WalletScanState::default();
    let mut first: Vec<Block> = blocks[..split].to_vec();
    first.reverse();
    let mut second: Vec<Block> = blocks[split..].to_vec();
    second.reverse();
    alice.scan_incremental_with_threads(&first, &state.key_images, &mut inc_par);
    alice.scan_incremental_with_threads(&second, &state.key_images, &mut inc_par);
    // Feed an overlap: nothing new may be duplicated.
    assert_eq!(
        alice.scan_incremental_parallel(&blocks, &state.key_images, &mut inc_par, true),
        0
    );
    let mut inc_par_keys: Vec<_> = inc_par.owned.iter().map(owned_key).collect();
    inc_par_keys.sort_by(|x, y| {
        x.3.cmp(&y.3)
            .then(x.0.txid.cmp(&y.0.txid))
            .then(x.0.index.cmp(&y.0.index))
    });
    let mut full_sorted = full_keys.clone();
    full_sorted.sort_by(|x, y| {
        x.3.cmp(&y.3)
            .then(x.0.txid.cmp(&y.0.txid))
            .then(x.0.index.cmp(&y.0.index))
    });
    assert_eq!(inc_par_keys, full_sorted);
    assert_eq!(inc.scans, 2);
    assert_eq!(inc_par.scans, 2);

    // Balance computed from incremental state equals full-scan balance.
    let full_bal = alice.balance_from_owned(&full, blocks.len() as u64 + 1);
    let inc_bal = alice.balance_from_owned(&inc.owned, blocks.len() as u64 + 1);
    assert_eq!(full_bal, inc_bal);
}
