//! Consensus property tests (v0.4.0): LWMA bounds/convergence, PoW predicate,
//! mining/verification and feature-gated PoUW matmul properties.

use kostacon_core::consensus::{hash_meets_bits, ConsensusEngine, Sha256Pow};
use kostacon_core::encode::{encode_header, header_hash};
use kostacon_core::params::{
    BLOCK_VERSION, INITIAL_DIFFICULTY_BITS, LWMA_WINDOW, MAX_DIFFICULTY_BITS, MIN_DIFFICULTY_BITS,
    TARGET_BLOCK_TIME_SECS,
};
use kostacon_core::types::BlockHeader;
use proptest::prelude::*;

fn header(height: u64, timestamp: u64, bits: u32) -> BlockHeader {
    BlockHeader {
        version: BLOCK_VERSION,
        height,
        prev_hash: [0x11; 32],
        merkle_root: [0x22; 32],
        timestamp,
        difficulty_bits: bits,
        nonce: 0,
        pouw_root: [0u8; 32],
    }
}

fn independent_meets_bits(hash: &[u8; 32], bits: u32) -> bool {
    if bits > 256 {
        return false;
    }
    (0..bits as usize).all(|i| hash[i / 8] & (0x80 >> (i % 8)) == 0)
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(64))]

    #[test]
    fn prop_sha256_lwma_steady_state_preserves_difficulty(
        bits in MIN_DIFFICULTY_BITS..=MAX_DIFFICULTY_BITS,
        n in (LWMA_WINDOW + 1)..=(LWMA_WINDOW + 8),
    ) {
        let chain: Vec<BlockHeader> = (0..n as u64)
            .map(|i| header(i, 1_767_225_600 + i * TARGET_BLOCK_TIME_SECS, bits))
            .collect();
        prop_assert_eq!(Sha256Pow.expected_difficulty_bits(&chain), bits);
    }

    #[test]
    fn prop_sha256_lwma_is_always_clamped_and_deterministic(
        n in 0usize..48,
        bits in MIN_DIFFICULTY_BITS..=MAX_DIFFICULTY_BITS,
        start in 1_767_225_600u64..1_800_000_000,
        deltas in prop::collection::vec(0u64..10_000, 48),
    ) {
        let mut ts = start;
        let chain: Vec<BlockHeader> = (0..n as u64)
            .map(|i| {
                ts = ts.saturating_add(deltas[i as usize]);
                header(i, ts, bits)
            })
            .collect();
        let a = Sha256Pow.expected_difficulty_bits(&chain);
        let b = Sha256Pow.expected_difficulty_bits(&chain);
        prop_assert_eq!(a, b);
        prop_assert!((MIN_DIFFICULTY_BITS..=MAX_DIFFICULTY_BITS).contains(&a));
        if chain.len() < 2 {
            prop_assert_eq!(a, INITIAL_DIFFICULTY_BITS);
        }
    }

    #[test]
    fn prop_sha256_lwma_reacts_to_fast_and_slow_blocks(
        bits in 6u32..=24,
        n in 3usize..=(LWMA_WINDOW + 2),
    ) {
        let fast: Vec<BlockHeader> = (0..n as u64)
            .map(|i| header(i, 1_767_225_600 + i, bits))
            .collect();
        let next_fast = Sha256Pow.expected_difficulty_bits(&fast);
        prop_assert!(next_fast >= bits, "fast blocks must not lower difficulty");
        prop_assert!(next_fast <= MAX_DIFFICULTY_BITS);

        let slow: Vec<BlockHeader> = (0..n as u64)
            .map(|i| header(i, 1_767_225_600 + i * 30, bits))
            .collect();
        let next_slow = Sha256Pow.expected_difficulty_bits(&slow);
        prop_assert!(next_slow <= bits, "slow blocks must not raise difficulty");
        prop_assert!(next_slow >= MIN_DIFFICULTY_BITS);
    }

    #[test]
    fn prop_hash_predicate_matches_independent_leading_zero_scan(
        hash in any::<[u8; 32]>(),
        bits in 0u32..=256,
    ) {
        prop_assert_eq!(hash_meets_bits(&hash, bits), independent_meets_bits(&hash, bits));
        if hash_meets_bits(&hash, bits) && bits > 0 {
            prop_assert!(hash_meets_bits(&hash, bits - 1));
        }
    }

    #[test]
    fn prop_hash_predicate_rejects_impossible_difficulty(hash in any::<[u8; 32]>()) {
        prop_assert!(!hash_meets_bits(&hash, 257));
        prop_assert!(!hash_meets_bits(&hash, u32::MAX));
        prop_assert!(hash_meets_bits(&hash, 0));
    }

    #[test]
    fn prop_sha256_mine_verify_matches_independent_predicate(
        bits in 4u32..=10,
        seed in any::<[u8; 32]>(),
        timestamp in 1_767_225_600u64..1_800_000_000,
        nonce_seed in any::<u64>(),
    ) {
        let mut h = header(1, timestamp, bits);
        h.prev_hash = seed;
        h.merkle_root = [seed[0].wrapping_add(1); 32];
        h.nonce = nonce_seed;
        Sha256Pow.mine(&mut h).unwrap();
        prop_assert_eq!(h.pouw_root, [0u8; 32]);
        let independent = hash_meets_bits(&header_hash(&h), bits) && h.pouw_root == [0u8; 32];
        prop_assert!(independent);
        prop_assert_eq!(Sha256Pow.verify_pow(&h), independent);
        prop_assert_eq!(Sha256Pow.verify_pow(&h), true);
        let mut mixed = h.clone();
        mixed.pouw_root[0] = 1;
        prop_assert!(!Sha256Pow.verify_pow(&mixed));
    }

    #[test]
    fn prop_block_work_is_exact_and_monotone(bits in 0u32..=200) {
        let expected = 1u128 << bits.min(127);
        prop_assert_eq!(Sha256Pow.block_work(bits), expected);
        if bits < 127 {
            prop_assert!(Sha256Pow.block_work(bits + 1) >= Sha256Pow.block_work(bits));
        }
    }

    #[test]
    fn prop_header_encoding_is_deterministic_and_field_bound(
        version in any::<u32>(),
        height in any::<u64>(),
        prev in any::<[u8; 32]>(),
        merkle in any::<[u8; 32]>(),
        timestamp in any::<u64>(),
        bits in any::<u32>(),
        nonce in any::<u64>(),
        pouw in any::<[u8; 32]>(),
    ) {
        let h = BlockHeader {
            version,
            height,
            prev_hash: prev,
            merkle_root: merkle,
            timestamp,
            difficulty_bits: bits,
            nonce,
            pouw_root: pouw,
        };
        let encoded = encode_header(&h);
        prop_assert_eq!(encoded.clone(), encode_header(&h));
        let base = header_hash(&h);
        prop_assert_eq!(base, header_hash(&h));

        let mut changed = h.clone();
        changed.height = changed.height.wrapping_add(1);
        prop_assert_ne!(encode_header(&changed), encoded);
        prop_assert_ne!(header_hash(&changed), base);
        let mut changed = h.clone();
        changed.nonce = changed.nonce.wrapping_add(1);
        prop_assert_ne!(header_hash(&changed), base);
        let mut changed = h.clone();
        changed.pouw_root[0] ^= 1;
        prop_assert_ne!(header_hash(&changed), base);
    }
}

#[cfg(feature = "pouw")]
mod pouw_properties {
    use super::*;
    use kostacon_core::consensus::pouw;
    use kostacon_core::consensus::PouwEngine;
    use kostacon_core::params::{
        POUW_INITIAL_DIFFICULTY_BITS, POUW_LWMA_WINDOW, POUW_MAX_DIFFICULTY_BITS,
        POUW_MIN_DIFFICULTY_BITS, POUW_MODULUS, POUW_TARGET_BLOCK_TIME_SECS,
    };

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(32))]

        #[test]
        fn prop_pouw_lwma_steady_state_preserves_difficulty(
            bits in POUW_MIN_DIFFICULTY_BITS..=POUW_MAX_DIFFICULTY_BITS,
        ) {
            let chain: Vec<BlockHeader> = (0..(POUW_LWMA_WINDOW + 4) as u64)
                .map(|i| header(i, 1_767_225_600 + i * POUW_TARGET_BLOCK_TIME_SECS, bits))
                .collect();
            prop_assert_eq!(PouwEngine.expected_difficulty_bits(&chain), bits);
        }

        #[test]
        fn prop_pouw_lwma_is_bounded_and_deterministic(
            n in 0usize..30,
            bits in POUW_MIN_DIFFICULTY_BITS..=POUW_MAX_DIFFICULTY_BITS,
            deltas in prop::collection::vec(0u64..500, 30),
        ) {
            let mut ts = 1_767_225_600u64;
            let chain: Vec<BlockHeader> = (0..n as u64)
                .map(|i| {
                    ts = ts.saturating_add(deltas[i as usize]);
                    header(i, ts, bits)
                })
                .collect();
            let a = PouwEngine.expected_difficulty_bits(&chain);
            prop_assert_eq!(a, PouwEngine.expected_difficulty_bits(&chain));
            prop_assert!((POUW_MIN_DIFFICULTY_BITS..=POUW_MAX_DIFFICULTY_BITS).contains(&a));
            if chain.len() < 2 {
                prop_assert_eq!(a, POUW_INITIAL_DIFFICULTY_BITS);
            }
        }

        #[test]
        fn prop_pouw_matmul_is_distributive(
            n in 1usize..=4,
            a in prop::collection::vec(any::<u32>(), 16),
            b in prop::collection::vec(any::<u32>(), 16),
            c in prop::collection::vec(any::<u32>(), 16),
        ) {
            let p = POUW_MODULUS as u64;
            let take = |v: &[u32]| -> Vec<u32> {
                v[..n * n].iter().map(|x| x % POUW_MODULUS).collect()
            };
            let (a, b, c) = (take(&a), take(&b), take(&c));
            let bpc: Vec<u32> = b
                .iter()
                .zip(&c)
                .map(|(x, y)| ((*x as u64 + *y as u64) % p) as u32)
                .collect();
            let left = pouw::matmul_mod(&a, &bpc, n);
            let ab = pouw::matmul_mod(&a, &b, n);
            let ac = pouw::matmul_mod(&a, &c, n);
            for i in 0..n * n {
                prop_assert_eq!(left[i] as u64, (ab[i] as u64 + ac[i] as u64) % p);
                prop_assert!(left[i] < POUW_MODULUS);
            }
        }

        #[test]
        fn prop_pouw_root_binds_seed_and_product(
            seed in any::<[u8; 32]>(),
            product in prop::collection::vec(0u32..POUW_MODULUS, 1..16),
        ) {
            let root = pouw::root_from_product(&seed, &product);
            prop_assert_eq!(root, pouw::root_from_product(&seed, &product));
            let mut other = seed;
            other[31] ^= 1;
            prop_assert_ne!(root, pouw::root_from_product(&other, &product));
            let mut changed = product.clone();
            changed[0] = (changed[0] + 1) % POUW_MODULUS;
            prop_assert_ne!(root, pouw::root_from_product(&seed, &changed));
        }

        #[test]
        fn prop_pouw_verify_binds_every_static_header_field(
            bits in 4u32..=6,
            seed in any::<[u8; 32]>(),
            timestamp in 1_767_225_600u64..1_800_000_000,
        ) {
            let mut h = header(7, timestamp, bits);
            h.prev_hash = seed;
            h.merkle_root = [seed[0].wrapping_add(9); 32];
            PouwEngine.mine(&mut h).unwrap();
            prop_assert!(PouwEngine.verify_pow(&h));
            prop_assert_ne!(h.pouw_root, [0u8; 32]);
            prop_assert_eq!(pouw::expected_pouw_root(&h), h.pouw_root);

            let mut changed = h.clone();
            changed.height += 1;
            prop_assert!(!PouwEngine.verify_pow(&changed));
            let mut changed = h.clone();
            changed.prev_hash[0] ^= 1;
            prop_assert!(!PouwEngine.verify_pow(&changed));
            let mut changed = h.clone();
            changed.merkle_root[0] ^= 1;
            prop_assert!(!PouwEngine.verify_pow(&changed));
            let mut changed = h.clone();
            changed.timestamp += 1;
            prop_assert!(!PouwEngine.verify_pow(&changed));
            let mut changed = h.clone();
            changed.pouw_root[0] ^= 1;
            prop_assert!(!PouwEngine.verify_pow(&changed));
            // Engine domains are mutually exclusive.
            prop_assert!(!Sha256Pow.verify_pow(&h));
        }
    }
}
