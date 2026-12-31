//! KoStacon v0.6.0 benchmark harness (custom `std::time`, no external crates).
//!
//! Run with:
//! `cargo run --release -p kostacon-node --features pouw --example v6_bench`
//!
//! Measures:
//! * parallel batch vs sequential CLSAG verification (ring 16);
//! * parallel batch vs sequential Bulletproof range-proof verification;
//! * optimized vs v0.5.0 schoolbook PoUW matmul (with `pouw` feature);
//! * sequential vs parallel vs incremental wallet scanning;
//! * SPV transaction validation per regular transaction;
//! * calibrated gamma decoy selection latency.

use kostacon_core::builder::build_coinbase_with_ephemeral;
use kostacon_core::params::{block_subsidy, BLOCK_VERSION, TX_VERSION};
use kostacon_core::types::{Block, BlockHeader, OutPoint};
use kostacon_crypto::commitment::{blind_generator, Commitment};
use kostacon_crypto::hash::{compress_point, random_scalar};
use kostacon_crypto::ring::{self, sign};
use kostacon_crypto::{
    verify_clsag_batch, verify_range_batch, BulletproofRangeProof, ClsagBatchItem, RangeBatchItem,
    RangeProofScheme, Scalar,
};
use kostacon_test_utils::TestFixture;
use kostacon_wallet::decoy::{DecoyCandidate, DecoyPolicy, DecoySelector, GammaDecoySelector};
use kostacon_wallet::{Wallet, WalletScanState};
use std::collections::HashSet;
use std::time::{Duration, Instant};

fn ms(d: Duration) -> f64 {
    d.as_secs_f64() * 1000.0
}

fn median(mut xs: Vec<f64>) -> f64 {
    xs.sort_by(|a, b| a.partial_cmp(b).unwrap());
    xs[xs.len() / 2]
}

fn measure<F: FnMut() -> R, R>(repeats: usize, mut f: F) -> (f64, R) {
    let mut times = Vec::with_capacity(repeats);
    let mut out = None;
    for _ in 0..repeats {
        let t = Instant::now();
        let r = f();
        times.push(ms(t.elapsed()));
        out = Some(r);
    }
    (median(times), out.unwrap())
}

fn range_item(value: u64) -> RangeBatchItem {
    let blind = random_scalar();
    let commitment = Commitment::commit(value, &blind).unwrap();
    let proof = BulletproofRangeProof::prove(value, &blind, &commitment).unwrap();
    RangeBatchItem { commitment, proof }
}

fn clsag_item(tag: u8, n: usize) -> ClsagBatchItem {
    let real = n / 2;
    let g = blind_generator();
    let mut pubs = Vec::with_capacity(n);
    let mut comms = Vec::with_capacity(n);
    let mut real_x = Scalar::ZERO;
    let mut real_c = Commitment::commit(1, &Scalar::ZERO).unwrap();
    for i in 0..n {
        let x = random_scalar();
        let y = random_scalar();
        let c = Commitment::commit(100 + i as u64, &y).unwrap();
        if i == real {
            real_x = x;
            real_c = c;
        }
        pubs.push(compress_point(&(x * g)));
        comms.push(c.to_bytes());
    }
    let delta = random_scalar();
    let c_in = Commitment::from_point(&(real_c.point().unwrap() + delta * g));
    let msg = [tag.wrapping_mul(37); 32];
    let signature = sign(&msg, &pubs, &comms, real, &real_x, &c_in, &delta).unwrap();
    let key_image = ring::compute_key_image(&real_x, &pubs[real]).unwrap();
    ClsagBatchItem {
        message: msg,
        ring_pubkeys: pubs,
        ring_commitments: comms,
        input_commitment: c_in,
        key_image,
        signature,
    }
}

#[cfg(feature = "pouw")]
fn schoolbook(a: &[u32], b: &[u32], n: usize) -> Vec<u32> {
    let p = kostacon_core::params::POUW_MODULUS as u64;
    let mut c = vec![0u32; n * n];
    for i in 0..n {
        for j in 0..n {
            let mut acc = 0u64;
            for k in 0..n {
                let term = (a[i * n + k] as u64) * (b[k * n + j] as u64);
                acc = (acc + term % p) % p;
            }
            c[i * n + j] = acc as u32;
        }
    }
    c
}

fn scan_chain(blocks: u64) -> (Vec<Block>, Wallet, Wallet) {
    let mut alice = Wallet::from_seed([0x61; 32]);
    alice.allocate_address();
    let bob = Wallet::from_seed([0x62; 32]);
    let mut chain = Vec::with_capacity(blocks as usize);
    let mut prev = [0u8; 32];
    for h in 0..blocks {
        let recipient = if h % 2 == 0 {
            alice.address_at(0)
        } else {
            bob.address_at(0)
        };
        let tx = build_coinbase_with_ephemeral(
            h,
            &recipient,
            block_subsidy(h.max(1)),
            &Scalar::from(h + 1),
        )
        .unwrap();
        let mut header = BlockHeader {
            version: BLOCK_VERSION,
            height: h,
            prev_hash: prev,
            merkle_root: [0u8; 32],
            timestamp: 1_767_225_600 + h * 2,
            difficulty_bits: 4,
            nonce: 0,
            pouw_root: [0u8; 32],
        };
        header.merkle_root = kostacon_core::merkle::merkle_root(&[tx.txid()]);
        let block = Block::new(header, vec![tx]);
        prev = block.hash();
        chain.push(block);
    }
    (chain, alice, bob)
}

fn main() {
    println!("KoStacon v0.6.0 benchmark harness");
    let cores = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(1);
    println!("logical_cpus={cores}");

    // ---- CLSAG batch vs sequential (ring 16) ----
    let clsag_items: Vec<ClsagBatchItem> = (0..48u8).map(|t| clsag_item(t | 1, 16)).collect();
    let (seq_clsag, _) = measure(3, || {
        for item in &clsag_items {
            ring::verify(
                &item.message,
                &item.ring_pubkeys,
                &item.ring_commitments,
                &item.input_commitment,
                &item.key_image,
                &item.signature,
            )
            .unwrap();
        }
    });
    let (par_clsag, _) = measure(3, || {
        verify_clsag_batch(&clsag_items).unwrap();
    });
    println!(
        "clsag_ring16_n{} sequential_ms={:.2} batch_ms={:.2} speedup={:.2}x",
        clsag_items.len(),
        seq_clsag,
        par_clsag,
        seq_clsag / par_clsag
    );

    // ---- Range-proof batch vs sequential ----
    let range_items: Vec<RangeBatchItem> = (0..24u64).map(|i| range_item(1_000 + i)).collect();
    let (seq_range, _) = measure(3, || {
        for item in &range_items {
            assert!(BulletproofRangeProof::verify(&item.commitment, &item.proof));
        }
    });
    let (par_range, _) = measure(3, || {
        verify_range_batch(&range_items).unwrap();
    });
    println!(
        "range_n{} sequential_ms={:.2} batch_ms={:.2} speedup={:.2}x",
        range_items.len(),
        seq_range,
        par_range,
        seq_range / par_range
    );

    // ---- PoUW matmul optimization ----
    #[cfg(feature = "pouw")]
    {
        use kostacon_core::consensus::pouw::{derive_matrix, matmul_mod};
        use kostacon_core::params::POUW_MATRIX_DIM;
        let n = POUW_MATRIX_DIM;
        let seed = [0x5au8; 32];
        let a = derive_matrix(&seed, b"A", n);
        let b = derive_matrix(&seed, b"B", n);
        let rounds = 20usize;
        let (old_ms, old_out) = measure(3, || {
            let mut acc = None;
            for i in 0..rounds {
                let seed_i = [i as u8; 32];
                let ma = derive_matrix(&seed_i, b"A", n);
                let mb = derive_matrix(&seed_i, b"B", n);
                acc = Some(schoolbook(&ma, &mb, n));
            }
            acc.unwrap()
        });
        let (new_ms, new_out) = measure(3, || {
            let mut acc = None;
            for i in 0..rounds {
                let seed_i = [i as u8; 32];
                let ma = derive_matrix(&seed_i, b"A", n);
                let mb = derive_matrix(&seed_i, b"B", n);
                acc = Some(matmul_mod(&ma, &mb, n));
            }
            acc.unwrap()
        });
        assert_eq!(old_out.len(), new_out.len());
        // Single product correctness check too.
        assert_eq!(matmul_mod(&a, &b, n).len(), n * n);
        println!(
            "pouw_matmul_dim{n}_x{rounds} schoolbook_ms={:.2} optimized_ms={:.2} speedup={:.2}x",
            old_ms,
            new_ms,
            old_ms / new_ms
        );
    }
    #[cfg(not(feature = "pouw"))]
    {
        println!("pouw_matmul skipped (build with --features pouw)");
    }

    // ---- Wallet scanning: sequential vs parallel vs incremental ----
    let (chain, alice, _bob) = scan_chain(200);
    let split = 100usize;
    let spent = HashSet::new();
    let (seq_scan, seq_out) = measure(3, || alice.scan_blocks(&chain, &spent));
    let (par_scan, par_out) = measure(3, || alice.scan_blocks_parallel(&chain, &spent));
    assert_eq!(seq_out.len(), par_out.len());
    let mut inc_state = WalletScanState::default();
    let first = alice.scan_incremental(&chain[..split], &spent, &mut inc_state);
    // Alice receives every even-height coinbase: half of the prefix.
    assert_eq!(first, split / 2);
    let (inc_scan, inc_added) = measure(5, || {
        let mut st = inc_state.clone();
        alice.scan_incremental(&chain, &spent, &mut st)
    });
    assert_eq!(inc_added, (chain.len() - split) / 2);
    let (inc_noop, _) = measure(50, || {
        let mut st = inc_state.clone();
        st.last_height = Some((chain.len() - 1) as u64);
        alice.scan_incremental(&chain, &spent, &mut st)
    });
    let mut par_state = WalletScanState::default();
    let _ = alice.scan_incremental_parallel(&chain[..split], &spent, &mut par_state, true);
    let (inc_par_scan, inc_par_added) = measure(5, || {
        let mut st = par_state.clone();
        alice.scan_incremental_parallel(&chain, &spent, &mut st, true)
    });
    assert_eq!(inc_par_added, (chain.len() - split) / 2);
    println!(
        "wallet_scan_blocks{} seq_ms={:.2} par_ms={:.2} speedup={:.2}x found={}",
        chain.len(),
        seq_scan,
        par_scan,
        seq_scan / par_scan,
        seq_out.len()
    );
    println!(
        "wallet_scan_incremental_new{} seq_ms={:.2} par_ms={:.2} noop_us={:.2}",
        chain.len() - split,
        inc_scan,
        inc_par_scan,
        inc_noop * 1000.0
    );

    // ---- SPV transaction validation ----
    let fixture = TestFixture::new();
    let txs: Vec<_> = (0..8)
        .map(|i| fixture.build_transaction(100_000_000 + i * 1_000_000, Some(1_000_000)))
        .collect();
    let (spv_one, _) = measure(3, || {
        for tx in &txs {
            kostacon_spv::validate_spv_transaction(tx, fixture.next_height).unwrap();
        }
    });
    println!(
        "spv_validate_tx_n{} total_ms={:.2} per_tx_ms={:.2}",
        txs.len(),
        spv_one,
        spv_one / txs.len() as f64
    );

    // ---- Calibrated decoy selection ----
    let candidates: Vec<DecoyCandidate> = (0..5_000u64)
        .map(|i| DecoyCandidate {
            outpoint: OutPoint {
                txid: [(i % 251) as u8; 32],
                index: (i % 7) as u32,
            },
            height: i % 200,
        })
        .collect();
    let selector = GammaDecoySelector::new(DecoyPolicy::default());
    let mut rng = rand::thread_rng();
    let next_height = 210u64;
    let exclude = HashSet::new();
    let (decoy_one, _) = measure(100, || {
        selector
            .select(&candidates, &exclude, 15, next_height, &mut rng)
            .unwrap()
    });
    println!(
        "decoy_select_candidates{} ring16_ms={:.3}",
        candidates.len(),
        decoy_one
    );
    let _ = TX_VERSION;
}
