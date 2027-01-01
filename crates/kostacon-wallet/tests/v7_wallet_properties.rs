//! v0.7.0 wallet properties.
//!
//! v0.7.0 does not change wallet formats or cryptography, but the audit and
//! stabilization release keeps the v0.6.0 address/subaddress/decoy helpers
//! under property tests: deterministic per-index key derivation, one-time
//! subaddress allocation and resolution, temporal decoy window bounds and
//! watch-only view-key validation.

use kostacon_core::params::{
    DECOY_GAMMA_K_MAX, DECOY_GAMMA_K_MIN, DECOY_MIN_AGE_BLOCKS, DECOY_WINDOW_JITTER_BLOCKS,
};
use kostacon_core::types::OutPoint;
use kostacon_crypto::keys::encode_secret;
use kostacon_wallet::decoy::{default_max_decoy_age, gamma_pdf, DecoyCandidate, DecoyPolicy};
use kostacon_wallet::watch_only::WatchOnlyWallet;
use kostacon_wallet::Wallet;
use proptest::prelude::*;
use rand::rngs::StdRng;
use rand::{Rng, SeedableRng};
use std::collections::HashSet;

fn candidate(i: u64, age: u64, next_height: u64) -> DecoyCandidate {
    let mut txid = [0u8; 32];
    txid[..8].copy_from_slice(&i.to_le_bytes());
    txid[8..16].copy_from_slice(&age.to_le_bytes());
    DecoyCandidate {
        outpoint: OutPoint {
            txid,
            index: (i % 4) as u32,
        },
        height: next_height.saturating_sub(age),
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(64))]

    #[test]
    fn prop_address_encoding_roundtrips_for_wallet_indices(
        seed in any::<[u8; 32]>(),
        index in 0u32..=10_000,
    ) {
        let wallet = Wallet::from_seed(seed);
        let address = wallet.address_at(index);
        address.validate().unwrap();
        let encoded = address.encode();
        let decoded = kostacon_crypto::Address::decode(&encoded).unwrap();
        prop_assert_eq!(decoded.encode(), encoded);
        prop_assert_eq!(decoded.is_subaddress(), index > 0);
        prop_assert_eq!(decoded.view_pub, address.view_pub);
        prop_assert_eq!(decoded.spend_pub, address.spend_pub);
    }

    #[test]
    fn prop_secret_derivation_is_seed_deterministic(
        seed in any::<[u8; 32]>(),
        other_seed in any::<[u8; 32]>(),
        index in 0u32..=1_000,
    ) {
        prop_assume!(seed != other_seed);
        let a = Wallet::from_seed(seed);
        let b = Wallet::from_seed(seed);
        let c = Wallet::from_seed(other_seed);
        prop_assert_eq!(a.secrets_at(index), b.secrets_at(index));
        prop_assert_ne!(a.secrets_at(index), c.secrets_at(index));
        prop_assert_eq!(a.address_at(index).encode(), b.address_at(index).encode());
    }

    #[test]
    fn prop_one_time_subaddresses_are_allocated_in_order_and_distinct(
        seed in any::<[u8; 32]>(),
        allocations in 1usize..=8,
    ) {
        let mut wallet = Wallet::from_seed(seed);
        let mut previous = 0u32;
        let mut encodings = HashSet::new();
        for _ in 0..allocations {
            let (index, address) = wallet.allocate_one_time_subaddress();
            prop_assert!(index >= 1);
            prop_assert!(index > previous);
            prop_assert!(address.is_subaddress());
            prop_assert!(wallet.is_one_time_subaddress(index));
            prop_assert!(encodings.insert(address.encode()));
            previous = index;
        }
        prop_assert_eq!(wallet.next_index(), previous + 1);
    }

    #[test]
    fn prop_one_time_subaddress_at_matches_allocated_range(
        seed in any::<[u8; 32]>(),
        allocations in 1usize..=8,
    ) {
        let mut wallet = Wallet::from_seed(seed);
        let mut allocated = Vec::new();
        for _ in 0..allocations {
            allocated.push(wallet.allocate_one_time_subaddress());
        }
        prop_assert!(wallet.one_time_subaddress_at(0).is_err());
        for (index, address) in &allocated {
            prop_assert_eq!(
                wallet.one_time_subaddress_at(*index).unwrap().encode(),
                address.encode()
            );
            prop_assert_eq!(
                wallet.address_at(*index).encode(),
                address.encode()
            );
        }
        prop_assert!(wallet
            .one_time_subaddress_at(wallet.next_index())
            .is_err());
        prop_assert!(wallet
            .one_time_subaddress_at(wallet.next_index() + 1)
            .is_err());
    }

    #[test]
    fn prop_is_one_time_subaddress_matches_allocation_range(
        seed in any::<[u8; 32]>(),
        allocations in 1usize..=8,
        probe in 0u32..=20,
    ) {
        let mut wallet = Wallet::from_seed(seed);
        for _ in 0..allocations {
            wallet.allocate_one_time_subaddress();
        }
        let next = wallet.next_index();
        prop_assert!(!wallet.is_one_time_subaddress(0));
        prop_assert_eq!(
            wallet.is_one_time_subaddress(probe),
            probe > 0 && probe < next
        );
    }

    #[test]
    fn prop_subaddress_keys_are_distinct_across_indices(
        seed in any::<[u8; 32]>(),
        allocations in 2usize..=8,
    ) {
        let mut wallet = Wallet::from_seed(seed);
        let mut view_keys = HashSet::new();
        let mut spend_keys = HashSet::new();
        let mut ecdh_keys = HashSet::new();
        for _ in 0..allocations {
            let (_, address) = wallet.allocate_one_time_subaddress();
            prop_assert!(view_keys.insert(address.view_pub));
            prop_assert!(spend_keys.insert(address.spend_pub));
            prop_assert!(ecdh_keys.insert(*address.ecdh_view_pub()));
        }
        let main = wallet.address_at(0);
        prop_assert!(!view_keys.contains(&main.view_pub));
        prop_assert!(!spend_keys.contains(&main.spend_pub));
        prop_assert!(!ecdh_keys.contains(main.ecdh_view_pub()));
    }

    #[test]
    fn prop_default_max_decoy_age_is_bounded_and_monotonic(
        next_height in 0u64..=1_000_000,
        jitter in 0u64..=128,
    ) {
        let cap = default_max_decoy_age(next_height, jitter);
        prop_assert!(cap >= DECOY_MIN_AGE_BLOCKS);
        let expected = (next_height / 10)
            .max(DECOY_MIN_AGE_BLOCKS)
            .saturating_add(jitter.min(DECOY_WINDOW_JITTER_BLOCKS));
        prop_assert_eq!(cap, expected);
        prop_assert!(cap >= default_max_decoy_age(next_height, 0));
        prop_assert!(cap <= next_height / 10 + DECOY_WINDOW_JITTER_BLOCKS + DECOY_MIN_AGE_BLOCKS);
    }

    #[test]
    fn prop_temporal_policy_zeroes_weights_outside_window(
        next_height in 10u64..=1_000_000,
        jitter in 0u64..=DECOY_WINDOW_JITTER_BLOCKS,
        offset in 0u64..=200,
    ) {
        let cap = default_max_decoy_age(next_height, jitter);
        let policy = DecoyPolicy::temporal_default(next_height);
        let age = offset;
        let height = next_height.saturating_sub(age);
        let w = policy.weight(height, next_height);
        if height >= next_height || age < DECOY_MIN_AGE_BLOCKS || age > policy.max_age.unwrap() {
            prop_assert_eq!(w, 0.0);
        } else if age <= cap {
            prop_assert!(w.is_finite());
            prop_assert!(w >= 0.0);
        }
    }

    #[test]
    fn prop_policy_select_respects_window_exclusions_and_uniqueness(
        seed in any::<u64>(),
        next_height in 100u64..=100_000,
        jitter in 0u64..=DECOY_WINDOW_JITTER_BLOCKS,
        raws in prop::collection::vec(1u64..=500u64, 12..48),
        count in 1usize..=8,
    ) {
        let pool: Vec<DecoyCandidate> = raws
            .iter()
            .enumerate()
            .map(|(i, age)| candidate(i as u64, *age, next_height))
            .collect();
        let excluded: HashSet<OutPoint> = pool
            .iter()
            .take(2.min(pool.len()))
            .map(|c| c.outpoint.clone())
            .collect();
        let policy = DecoyPolicy::temporal_default(next_height);
        // Add the caller's per-input jitter, as the wallet does.
        let policy = DecoyPolicy {
            max_age: Some(default_max_decoy_age(next_height, jitter)),
            ..policy
        };
        let eligible = pool
            .iter()
            .filter(|c| !excluded.contains(&c.outpoint))
            .filter(|c| c.height < next_height)
            .filter(|c| {
                let age = next_height - c.height;
                age >= policy.min_age && policy.max_age.is_some_and(|cap| age <= cap)
            })
            .count();
        let mut rng = StdRng::seed_from_u64(seed);
        let result = policy.select(&pool, &excluded, count, next_height, &mut rng);
        if eligible < count {
            prop_assert!(result.is_err());
        } else {
            let picks = result.unwrap();
            prop_assert_eq!(picks.len(), count);
            let unique: HashSet<OutPoint> = picks.iter().cloned().collect();
            prop_assert_eq!(unique.len(), count);
            for pick in &picks {
                prop_assert!(!excluded.contains(pick));
                let c = pool.iter().find(|c| &c.outpoint == pick).unwrap();
                let age = next_height - c.height;
                prop_assert!(age >= policy.min_age);
                prop_assert!(age <= policy.max_age.unwrap());
            }
        }
    }

    #[test]
    fn prop_calibrate_parameters_are_clamped_and_deterministic(
        seed in any::<u64>(),
        next_height in 1_000u64..=100_000,
        max_age in 10u64..=20_000,
    ) {
        let mut rng = StdRng::seed_from_u64(seed);
        let candidates: Vec<DecoyCandidate> = (0..320u64)
            .filter_map(|i| {
                let age = DECOY_MIN_AGE_BLOCKS + (rng.gen::<u64>() % max_age);
                (age <= max_age).then(|| candidate(i, age, next_height))
            })
            .collect();
        let a = DecoyPolicy::calibrate(&candidates, next_height, Some(max_age));
        let b = DecoyPolicy::calibrate(&candidates, next_height, Some(max_age));
        prop_assert_eq!(a.clone(), b);
        prop_assert!(a.k >= DECOY_GAMMA_K_MIN && a.k <= DECOY_GAMMA_K_MAX);
        prop_assert!(a.theta >= 0.05 && a.theta.is_finite());
        prop_assert_eq!(a.min_age, DECOY_MIN_AGE_BLOCKS);
        prop_assert_eq!(a.max_age, Some(max_age));
        prop_assert!(gamma_pdf(1.0, a.k, a.theta).is_finite());
    }

    #[test]
    fn prop_watch_only_validates_view_key_and_never_spends(
        seed in any::<[u8; 32]>(),
        other_seed in any::<[u8; 32]>(),
        index in 0u32..=100,
    ) {
        prop_assume!(seed != other_seed);
        let wallet = Wallet::from_seed(seed);
        let other = Wallet::from_seed(other_seed);
        let (view_secret, _) = wallet.secrets_at(index);
        let view_key = encode_secret(&view_secret);
        let address = wallet.address_at(index);
        let watcher = WatchOnlyWallet::from_address(&view_key, address.clone()).unwrap();
        prop_assert!(!watcher.can_spend());
        prop_assert_eq!(watcher.address_count(), 1);
        prop_assert!(WatchOnlyWallet::from_address(&view_key, other.address_at(index)).is_err());
        prop_assert!(WatchOnlyWallet::from_address("00", address).is_err());
    }
}
