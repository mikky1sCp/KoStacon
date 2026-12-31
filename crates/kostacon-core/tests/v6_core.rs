//! v0.6.0 core acceptance tests: PoUW matmul differential correctness.
//! (Mempool persistence and RBF tests live in
//! `kostacon-node/tests/v6_core_mempool.rs` because they need the shared
//! deterministic `TestFixture` wallet.)

#[cfg(feature = "pouw")]
mod pouw {
    use kostacon_core::consensus::pouw::{derive_matrix, matmul_mod};
    use kostacon_core::params::{POUW_MATRIX_DIM, POUW_MODULUS};

    /// Reference v0.5.0 schoolbook kernel: triple loop, reduce every product.
    fn schoolbook(a: &[u32], b: &[u32], n: usize) -> Vec<u32> {
        let p = POUW_MODULUS as u64;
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

    fn lcg(state: &mut u64) -> u32 {
        *state = state
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        ((*state >> 33) as u32) % POUW_MODULUS
    }

    fn matrix(state: &mut u64, n: usize) -> Vec<u32> {
        (0..n * n).map(|_| lcg(state)).collect()
    }

    fn rng_seed(n: u64) -> u64 {
        0xfeed_face_cafe_beefu64 ^ n.wrapping_mul(0x9e37_79b9_7f4a_7c15)
    }

    #[test]
    fn matmul_optimized_matches_schoolbook_for_small_and_edge_sizes() {
        let mut rng = 0x1234_5678_9abc_def0u64;
        for n in 0..=9 {
            let a = matrix(&mut rng, n);
            let b = matrix(&mut rng, n);
            assert_eq!(matmul_mod(&a, &b, n), schoolbook(&a, &b, n), "n={n}");
        }
        // Explicitly cover remainder paths of the 4-wide accumulator.
        for n in [3usize, 4, 5, 6, 7, 8] {
            for round in 0..8 {
                rng = rng.wrapping_add((round as u64).wrapping_mul(0x9e37_79b9_7f4a_7c15));
                let a = matrix(&mut rng, n);
                let b = matrix(&mut rng, n);
                assert_eq!(matmul_mod(&a, &b, n), schoolbook(&a, &b, n));
            }
        }
    }

    #[test]
    fn matmul_optimized_handles_boundary_and_extreme_field_values() {
        let p = POUW_MODULUS;
        assert_eq!(p, (1u32 << 31) - 1);
        for n in [1usize, 2, 3, 4, 5, 8] {
            let all_max = vec![p - 1; n * n];
            let ones = vec![1u32; n * n];
            let zeros = vec![0u32; n * n];
            for (a, b) in [
                (&all_max, &all_max),
                (&all_max, &ones),
                (&ones, &all_max),
                (&all_max, &zeros),
                (&zeros, &all_max),
            ] {
                let got = matmul_mod(a, b, n);
                assert_eq!(got, schoolbook(a, b, n), "n={n}");
                assert!(got.iter().all(|&v| v < p), "all outputs reduced mod p");
            }
            let mut id = vec![0u32; n * n];
            for i in 0..n {
                id[i * n + i] = 1;
            }
            let a = matrix(&mut rng_seed(n as u64), n);
            assert_eq!(matmul_mod(&a, &id, n), a);
            assert_eq!(matmul_mod(&id, &a, n), a);
        }
    }

    #[test]
    fn matmul_consensus_dimension_is_bit_identical_and_in_range() {
        let mut rng = rng_seed(32);
        let n = POUW_MATRIX_DIM;
        assert_eq!(n, 32);
        for _ in 0..3 {
            let a = matrix(&mut rng, n);
            let b = matrix(&mut rng, n);
            let got = matmul_mod(&a, &b, n);
            let expected = schoolbook(&a, &b, n);
            assert_eq!(got, expected);
            assert_eq!(got.len(), n * n);
            assert!(got.iter().all(|&v| v < POUW_MODULUS));
            assert_eq!(matmul_mod(&a, &b, n), got);
        }
        // The XOF matrix sampler produces deterministic full-size matrices.
        let seed = [0x5au8; 32];
        let m1 = derive_matrix(&seed, b"A", n);
        let m2 = derive_matrix(&seed, b"A", n);
        assert_eq!(m1, m2);
        assert_eq!(m1.len(), n * n);
        assert!(m1.iter().all(|&v| v < POUW_MODULUS));
    }

    #[test]
    #[should_panic(expected = "matrix A has wrong dimensions")]
    fn matmul_rejects_wrong_dimensions() {
        let _ = matmul_mod(&[1, 2, 3], &[1, 2, 3, 4], 2);
    }
}
