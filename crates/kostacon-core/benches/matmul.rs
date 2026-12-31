//! PoUW matmul benchmark: v0.5.0 schoolbook reference versus the v0.6.0
//! cache-friendly, 4-way-unrolled kernel. Requires the `pouw` feature.
//!
//! Run: `cargo bench -p kostacon-core --features pouw --bench matmul`

use criterion::{black_box, criterion_group, criterion_main, BenchmarkId, Criterion};
use kostacon_core::consensus::pouw::matmul_mod;
use kostacon_core::params::POUW_MODULUS;

fn schoolbook(a: &[u32], b: &[u32], n: usize) -> Vec<u32> {
    let p = POUW_MODULUS as u64;
    let mut c = vec![0u32; n * n];
    for i in 0..n {
        for j in 0..n {
            let mut acc = 0u64;
            for k in 0..n {
                acc = (acc + (a[i * n + k] as u64) * (b[k * n + j] as u64) % p) % p;
            }
            c[i * n + j] = acc as u32;
        }
    }
    c
}

fn matrices(n: usize, seed: u64) -> (Vec<u32>, Vec<u32>) {
    let mut state = seed;
    let mut next = || {
        state = state
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        ((state >> 33) as u32) % POUW_MODULUS
    };
    (
        (0..n * n).map(|_| next()).collect(),
        (0..n * n).map(|_| next()).collect(),
    )
}

fn bench_matmul(c: &mut Criterion) {
    let mut group = c.benchmark_group("pouw_matmul");
    group.sample_size(20);
    for n in [32usize, 64, 128] {
        let (a, b) = matrices(n, 0x51A7_0C0F_EE01 + n as u64);
        let expected = schoolbook(&a, &b, n);
        assert_eq!(matmul_mod(&a, &b, n), expected);
        group.bench_with_input(BenchmarkId::new("schoolbook", n), &n, |bench, _| {
            bench.iter(|| schoolbook(black_box(&a), black_box(&b), n));
        });
        group.bench_with_input(BenchmarkId::new("optimized", n), &n, |bench, _| {
            bench.iter(|| matmul_mod(black_box(&a), black_box(&b), n));
        });
    }
    group.finish();
}

criterion_group!(benches, bench_matmul);
criterion_main!(benches);
