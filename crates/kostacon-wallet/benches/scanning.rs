//! Wallet scanning criterion benchmark over a synthetic chain with 100,000
//! outputs. Run: `cargo bench -p kostacon-wallet --bench scanning`.
//!
//! The chain outputs are paid to an unrelated wallet; the scanning wallet has
//! one address. This isolates the per-output view-key/ECDH work. Use the
//! `v6_bench` example for a multi-address and incremental-scan memory report.

use criterion::{black_box, criterion_group, criterion_main, BenchmarkId, Criterion};
use kostacon_core::params::{BLOCK_VERSION, TX_VERSION};
use kostacon_core::types::{Block, BlockHeader, Transaction, TxOutput};
use kostacon_crypto::hash::{compress_point, generator_g};
use kostacon_crypto::range::RangeProof;
use kostacon_crypto::stealth::derive_output;
use kostacon_crypto::Scalar;
use kostacon_wallet::{Wallet, WalletScanState};
use std::collections::HashSet;

const OUTPUTS: usize = 100_000;
const OUTPUTS_PER_TX: usize = 16;

fn synthetic_chain(recipient: &kostacon_crypto::Address) -> Vec<Block> {
    let blocks = OUTPUTS.div_ceil(OUTPUTS_PER_TX);
    let mut chain = Vec::with_capacity(blocks);
    let mut prev = [0u8; 32];
    for h in 0..blocks {
        let r = Scalar::from((h + 1) as u64);
        let mut outputs = Vec::with_capacity(OUTPUTS_PER_TX);
        for i in 0..OUTPUTS_PER_TX {
            let derived = derive_output(recipient, &r, i as u32, 1_000 + i as u64).unwrap();
            outputs.push(TxOutput {
                stealth_pub: derived.stealth_pub,
                commitment: derived.commitment,
                enc_amount: derived.enc_amount,
                range_proof: RangeProof::empty(),
            });
        }
        let tx = Transaction {
            version: TX_VERSION,
            coinbase_height: None,
            fee_tier: 0,
            inputs: Vec::new(),
            outputs,
            fee_commitment: None,
            fee_range_proof: None,
            tx_pub_key: compress_point(&(r * generator_g())),
            coinbase_proof: None,
        };
        let mut header = BlockHeader {
            version: BLOCK_VERSION,
            height: h as u64,
            prev_hash: prev,
            merkle_root: [0u8; 32],
            timestamp: 1_767_225_600 + h as u64 * 2,
            difficulty_bits: 4,
            nonce: 0,
            pouw_root: [0u8; 32],
        };
        header.merkle_root = kostacon_core::merkle::merkle_root(&[tx.txid()]);
        let block = Block::new(header, vec![tx]);
        prev = block.hash();
        chain.push(block);
    }
    chain
}

fn bench_scan(c: &mut Criterion) {
    let bob = Wallet::from_seed([0x42; 32]);
    let mut alice = Wallet::from_seed([0x41; 32]);
    alice.allocate_address();
    let chain = synthetic_chain(&bob.address_at(0));
    let spent = HashSet::new();
    assert_eq!(chain.len() * OUTPUTS_PER_TX, OUTPUTS);
    let mut group = c.benchmark_group("wallet_scan_100k_outputs");
    group.sample_size(10);
    group.bench_function(BenchmarkId::new("sequential", OUTPUTS), |b| {
        b.iter(|| alice.scan_blocks(black_box(&chain), &spent));
    });
    group.bench_function(BenchmarkId::new("parallel", OUTPUTS), |b| {
        b.iter(|| alice.scan_blocks_parallel(black_box(&chain), &spent));
    });
    let mut state = WalletScanState::default();
    let prefix = chain.len() - 100;
    alice.scan_incremental(&chain[..prefix], &spent, &mut state);
    group.bench_function(BenchmarkId::new("incremental_1600_new", OUTPUTS), |b| {
        b.iter(|| {
            let mut st = state.clone();
            let added = alice.scan_incremental(black_box(&chain), &spent, &mut st);
            black_box(added)
        });
    });
    let mut done = state.clone();
    done.last_height = Some((chain.len() - 1) as u64);
    group.bench_function(BenchmarkId::new("incremental_noop", OUTPUTS), |b| {
        b.iter(|| {
            let mut st = done.clone();
            black_box(alice.scan_incremental(black_box(&chain), &spent, &mut st))
        });
    });
    group.finish();
}

criterion_group!(benches, bench_scan);
criterion_main!(benches);
