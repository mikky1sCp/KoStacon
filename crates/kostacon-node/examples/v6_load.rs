//! Bounded load benchmark for v0.6.0 RBF and cover-traffic generation.
//!
//! Run: `cargo run --release -p kostacon-node --example v6_load`
//!
//! * RBF path: pre-build 16 (tier-1, tier-2) transactions with identical
//!   key images; time `Mempool::add_at(old)` + `add_at(replacement)` including
//!   full validation, proof checks and eviction of the old transaction.
//! * Cover generation: time 16 self-transfer constructions with the same
//!   wallet builder used by `NodeService::emit_cover_traffic` (mining, network
//!   propagation and the mempool insertion are outside this number).

use kostacon_core::mempool::Mempool;
use kostacon_core::params::MIN_FEE;
use kostacon_test_utils::TestFixture;
use kostacon_wallet::Wallet;
use std::time::Instant;

fn wallet_tx(
    wallet: &Wallet,
    fixture: &TestFixture,
    amount: u64,
    fee: u64,
) -> kostacon_core::types::Transaction {
    wallet
        .build_transaction(
            &fixture.blocks,
            &fixture.state,
            &fixture.recipient,
            amount,
            Some(fee),
            fixture.next_height,
        )
        .expect("wallet transaction")
}

fn main() {
    let mut fixture = TestFixture::new();
    // TestFixture uses the legacy ring 8 for speed; this load benchmark
    // measures the v0.6.0 wallet default ring 16.
    fixture.wallet.set_ring_size(16).unwrap();
    // Mature at least 16 outputs so the wallet can build a ring of 16.
    for _ in 0..20 {
        fixture.mine_empty_block();
    }
    const N: usize = 16;
    let amount = 100_000_000u64;
    let mut pairs = Vec::with_capacity(N);
    for _ in 0..N {
        let old = wallet_tx(&fixture.wallet, &fixture, amount, 2 * MIN_FEE); // tier 1
        let new = wallet_tx(&fixture.wallet, &fixture, amount, 5 * MIN_FEE); // tier 2
        let old_images: Vec<_> = old.inputs.iter().map(|i| i.key_image).collect();
        let new_images: Vec<_> = new.inputs.iter().map(|i| i.key_image).collect();
        assert_eq!(
            old_images, new_images,
            "RBF pair must spend the same inputs"
        );
        assert!(new.fee_tier > old.fee_tier);
        assert_eq!(old.inputs[0].ring.len(), 16, "default ring size");
        pairs.push((old, new));
    }
    let t_rbf = Instant::now();
    for (old, new) in pairs {
        let mut pool = Mempool::new();
        let old_id = pool
            .add_at(old, &fixture.state, fixture.next_height, 10)
            .expect("tier-1 original accepted");
        let new_id = pool
            .add_at(new, &fixture.state, fixture.next_height, 11)
            .expect("tier-2 replacement accepted");
        assert!(!pool.contains(&old_id));
        assert!(pool.contains(&new_id));
        assert_eq!(pool.rbf_replacements(), 1);
        assert_eq!(pool.replaced_by(&old_id), Some(&new_id));
    }
    let rbf_secs = t_rbf.elapsed().as_secs_f64();
    println!(
        "rbf_replacements={N} elapsed_ms={:.2} replacements_per_sec={:.1} (includes full tx validation of both txs)",
        rbf_secs * 1000.0,
        N as f64 / rbf_secs
    );

    let t_cover = Instant::now();
    for _ in 0..N {
        let tx = wallet_tx(&fixture.wallet, &fixture, 100_000_000, MIN_FEE);
        assert_eq!(tx.inputs.len(), 1);
        assert_eq!(tx.fee_tier, 0);
        assert_eq!(
            tx.inputs[0].ring.len(),
            16,
            "cover builder default ring size"
        );
    }
    let cover_secs = t_cover.elapsed().as_secs_f64();
    println!(
        "cover_tx_generation={N} elapsed_ms={:.2} tx_per_sec={:.2} (wallet builder only)",
        cover_secs * 1000.0,
        N as f64 / cover_secs
    );
}
