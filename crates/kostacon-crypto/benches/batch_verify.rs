//! Criterion benchmarks for v0.6.0 batch verification (CLSAG and Bulletproofs).
//!
//! Run: `cargo bench -p kostacon-crypto --bench batch_verify`
//! (optionally `-- --sample-size 10` on slow machines).

use criterion::{black_box, criterion_group, criterion_main, BenchmarkId, Criterion};
use kostacon_crypto::commitment::{blind_generator, Commitment};
use kostacon_crypto::hash::{compress_point, random_scalar};
use kostacon_crypto::ring::{self, sign};
use kostacon_crypto::{
    verify_clsag_batch, verify_range_batch, BulletproofRangeProof, ClsagBatchItem, RangeBatchItem,
    RangeProofScheme, Scalar,
};

const COUNTS: [usize; 4] = [1, 10, 100, 1000];

fn range_item(value: u64) -> RangeBatchItem {
    let blind = random_scalar();
    let commitment = Commitment::commit(value, &blind).unwrap();
    let proof = BulletproofRangeProof::prove(value, &blind, &commitment).unwrap();
    RangeBatchItem { commitment, proof }
}

fn clsag_item(tag: u64) -> ClsagBatchItem {
    let n = 16usize;
    let real = (tag as usize) % n;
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
    let msg = [(tag as u8).wrapping_mul(37).max(1); 32];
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

fn verify_clsag_single(item: &ClsagBatchItem) {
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

fn bench_clsag(c: &mut Criterion) {
    let mut group = c.benchmark_group("clsag_ring16_batch");
    group.sample_size(10);
    // Build 1000 signatures once and reuse prefixes for every N.
    let all: Vec<ClsagBatchItem> = (0..COUNTS[3] as u64).map(clsag_item).collect();
    for n in COUNTS {
        let items = &all[..n];
        group.bench_with_input(BenchmarkId::new("independent", n), &items, |b, items| {
            b.iter(|| {
                for item in items.iter() {
                    verify_clsag_single(black_box(item));
                }
            })
        });
        group.bench_with_input(BenchmarkId::new("batch", n), &items, |b, items| {
            b.iter(|| verify_clsag_batch(black_box(items)).unwrap());
        });
    }
    group.finish();
}

fn bench_range(c: &mut Criterion) {
    let mut group = c.benchmark_group("bulletproof_batch");
    group.sample_size(10);
    let all: Vec<RangeBatchItem> = (0..COUNTS[3] as u64)
        .map(|i| range_item(1_000 + i))
        .collect();
    for n in COUNTS {
        let items = &all[..n];
        group.bench_with_input(BenchmarkId::new("independent", n), &items, |b, items| {
            b.iter(|| {
                for item in items.iter() {
                    assert!(BulletproofRangeProof::verify(
                        black_box(&item.commitment),
                        black_box(&item.proof)
                    ));
                }
            })
        });
        group.bench_with_input(BenchmarkId::new("batch", n), &items, |b, items| {
            b.iter(|| verify_range_batch(black_box(items)).unwrap());
        });
    }
    group.finish();
}

criterion_group!(benches, bench_clsag, bench_range);
criterion_main!(benches);
