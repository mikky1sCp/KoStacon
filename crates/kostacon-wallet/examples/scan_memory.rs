//! Measures one wallet scan over 100,000 synthetic outputs and then waits a
//! few seconds so an external profiler can sample peak working set:
//! `cargo run --release -p kostacon-wallet --example scan_memory`.

use kostacon_core::params::{BLOCK_VERSION, TX_VERSION};
use kostacon_core::types::{Block, BlockHeader, Transaction, TxOutput};
use kostacon_crypto::hash::{compress_point, generator_g};
use kostacon_crypto::range::RangeProof;
use kostacon_crypto::stealth::derive_output;
use kostacon_crypto::Scalar;
use kostacon_wallet::Wallet;
use std::collections::HashSet;
use std::time::Instant;

const OUTPUTS: usize = 100_000;
const PER_TX: usize = 16;

fn main() {
    let bob = Wallet::from_seed([0x42; 32]);
    let mut alice = Wallet::from_seed([0x41; 32]);
    alice.allocate_address();
    let blocks = OUTPUTS.div_ceil(PER_TX);
    let mut chain = Vec::with_capacity(blocks);
    let mut prev = [0u8; 32];
    let t0 = Instant::now();
    for h in 0..blocks {
        let r = Scalar::from((h + 1) as u64);
        let mut outputs = Vec::with_capacity(PER_TX);
        for i in 0..PER_TX {
            let d = derive_output(&bob.address_at(0), &r, i as u32, 1_000 + i as u64).unwrap();
            outputs.push(TxOutput {
                stealth_pub: d.stealth_pub,
                commitment: d.commitment,
                enc_amount: d.enc_amount,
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
    let build_ms = t0.elapsed().as_secs_f64() * 1000.0;
    let serialized: usize = chain
        .iter()
        .flat_map(|b| b.transactions.iter())
        .map(|tx| tx.weight_bytes())
        .sum();
    let kept = chain.len();
    let owned = alice.scan_blocks(&chain, &HashSet::new());
    println!(
        "outputs={OUTPUTS} blocks={kept} serialized_chain_bytes={serialized} owned={} scan_done=1 build_ms={build_ms:.1}",
        owned.len()
    );
    // Hold the mapping alive long enough for an external working-set sampler.
    std::thread::sleep(std::time::Duration::from_secs(3));
    println!("chain_kept_alive={}", chain.len());
}
