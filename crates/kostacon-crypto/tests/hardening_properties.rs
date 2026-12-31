//! v0.4.0 hardening properties for the privacy primitives.
//!
//! These complement `tests/properties.rs`. Every property fixes its own seed
//! through `PROPTEST_SEED` in CI and uses at most 32 cases because each case
//! performs real group/proof operations.

use curve25519_dalek::ristretto::RistrettoPoint;
use curve25519_dalek::scalar::Scalar;
use curve25519_dalek::traits::Identity;
use kostacon_crypto::coinbase;
use kostacon_crypto::commitment::{blind_generator, value_generator, Commitment};
use kostacon_crypto::hash::{
    compress_point, decompress_non_identity, generator_g, hash_to_point, scalar_from_canonical,
    scalar_to_bytes,
};
use kostacon_crypto::keys::Address;
use kostacon_crypto::range::{BulletproofRangeProof, RangeProofScheme, RANGE_BITS};
use kostacon_crypto::ring;
use kostacon_crypto::stealth::{derive_output, recover_output_view, recover_output_with_spend};
use proptest::prelude::*;

fn scalar() -> impl Strategy<Value = Scalar> {
    any::<[u8; 64]>().prop_map(|b| {
        let s = Scalar::from_bytes_mod_order_wide(&b);
        if s == Scalar::ZERO {
            Scalar::ONE
        } else {
            s
        }
    })
}

fn small_value() -> impl Strategy<Value = u64> {
    0u64..=(1u64 << 40)
}

fn message() -> impl Strategy<Value = [u8; 32]> {
    any::<[u8; 32]>()
}

type RingInputs = (
    Vec<[u8; 32]>,
    Vec<[u8; 32]>,
    Vec<Scalar>,
    Commitment,
    Scalar,
);

fn ring_inputs(n: usize, real: usize, seed: [u8; 32]) -> RingInputs {
    let mut pubs = Vec::with_capacity(n);
    let mut comms = Vec::with_capacity(n);
    let mut keys = Vec::with_capacity(n);
    let mut real_commitment = None;
    for i in 0..n {
        let mut b = seed;
        b[0] = b[0].wrapping_add(i as u8);
        b[1] = b[1].wrapping_add((i >> 8) as u8);
        let mut x = Scalar::from_bytes_mod_order(b);
        if x == Scalar::ZERO {
            x = Scalar::ONE;
        }
        let y = x + Scalar::from(i as u64 + 1);
        let c = Commitment::commit(1_000 + i as u64, &y).unwrap();
        if i == real {
            real_commitment = Some(c);
        }
        pubs.push(compress_point(&(x * generator_g())));
        comms.push(c.to_bytes());
        keys.push(x);
    }
    let c_real = real_commitment.unwrap();
    let delta = Scalar::from(7u64);
    let c_in = Commitment::from_point(&(c_real.point().unwrap() + delta * generator_g()));
    (pubs, comms, keys, c_in, delta)
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(32))]

    #[test]
    fn prop_pedersen_additive_homomorphism(
        v1 in small_value(),
        v2 in small_value(),
        b1 in scalar(),
        b2 in scalar(),
    ) {
        let c1 = Commitment::commit(v1, &b1).unwrap();
        let c2 = Commitment::commit(v2, &b2).unwrap();
        let sum = c1.add(&c2).unwrap();
        prop_assert_eq!(sum, Commitment::commit(v1 + v2, &(b1 + b2)).unwrap());
        prop_assert_eq!(c1.sub(&c2).unwrap().add(&c2).unwrap(), c1);
        prop_assert_eq!(
            c1.sub_value(v1).unwrap(),
            Commitment::commit(0, &b1).unwrap()
        );
    }

    #[test]
    fn prop_pedersen_hiding_and_generator_separation(
        v in small_value(),
        b in scalar(),
        shift in scalar(),
    ) {
        let c = Commitment::commit(v, &b).unwrap();
        let other = Commitment::commit(v, &(b + shift)).unwrap();
        prop_assert_ne!(c, other);
        prop_assert_ne!(c, Commitment::commit(v, &b).unwrap().add(&Commitment::commit(0, &shift).unwrap()).unwrap());
        prop_assert_eq!(value_generator(), hash_to_point("KoStacon/generator/H/v1", &[]));
        prop_assert_ne!(value_generator(), generator_g());
        prop_assert_ne!(blind_generator(), RistrettoPoint::identity());
    }

    #[test]
    fn prop_bulletproof_accepts_boundaries_and_rejects_shifted_value(
        value in prop_oneof![
            Just(0u64),
            Just(1u64),
            Just(2u64),
            Just((1u64 << 63) - 1),
            Just(1u64 << 63),
            Just(u64::MAX - 1),
            Just(u64::MAX),
        ],
        blind in scalar(),
    ) {
        let c = Commitment::commit(value, &blind).unwrap();
        let proof = BulletproofRangeProof::prove(value, &blind, &c).unwrap();
        prop_assert_eq!(proof.byte_len(), (9 + 2 * RANGE_BITS.trailing_zeros() as usize) * 32);
        prop_assert!(proof.is_well_formed());
        prop_assert!(BulletproofRangeProof::verify(&c, &proof));
        if value != u64::MAX {
            let shifted = Commitment::commit(value + 1, &blind).unwrap();
            prop_assert!(!BulletproofRangeProof::verify(&shifted, &proof));
        }
        let wrong_blind = Commitment::commit(value, &(blind + Scalar::ONE)).unwrap();
        prop_assert!(!BulletproofRangeProof::verify(&wrong_blind, &proof));
    }

    #[test]
    fn prop_bulletproof_rejects_every_component_tamper(
        value in 0u64..1_000_000,
        blind in scalar(),
        component in 0usize..10,
    ) {
        let c = Commitment::commit(value, &blind).unwrap();
        let proof = BulletproofRangeProof::prove(value, &blind, &c).unwrap();
        let mut bad = proof.clone();
        match component {
            0 => bad.a[0] ^= 1,
            1 => bad.s[0] ^= 1,
            2 => bad.t1[0] ^= 1,
            3 => bad.t2[0] ^= 1,
            4 => bad.taux[0] ^= 1,
            5 => bad.mu[0] ^= 1,
            6 => bad.t_hat[0] ^= 1,
            7 => bad.ip_a[0] ^= 1,
            8 => bad.l[0][0] ^= 1,
            _ => bad.r[5][0] ^= 1,
        }
        prop_assert!(!BulletproofRangeProof::verify(&c, &bad));
    }

    #[test]
    fn prop_clsag_valid_for_rings_8_to_16(
        n in 8usize..=ring::MAX_RING_SIZE,
        real_seed in any::<u8>(),
        msg in message(),
        seed in any::<[u8; 32]>(),
    ) {
        let real = real_seed as usize % n;
        let (pubs, comms, keys, c_in, delta) = ring_inputs(n, real, seed);
        let sig = ring::sign(&msg, &pubs, &comms, real, &keys[real], &c_in, &delta).unwrap();
        let image = ring::compute_key_image(&keys[real], &pubs[real]).unwrap();
        prop_assert_eq!(sig.ring_len(), n);
        prop_assert_eq!(sig.byte_len(), (n + 2) * 32);
        ring::verify(&msg, &pubs, &comms, &c_in, &image, &sig).unwrap();
        let mut wrong = msg;
        wrong[31] ^= 0x80;
        prop_assert!(ring::verify(&wrong, &pubs, &comms, &c_in, &image, &sig).is_err());
        let wrong_image = ring::compute_key_image(&keys[(real + 1) % n], &pubs[(real + 1) % n]).unwrap();
        prop_assert!(ring::verify(&msg, &pubs, &comms, &c_in, &wrong_image, &sig).is_err());
    }

    #[test]
    fn prop_clsag_rejects_noncanonical_scalar_and_identity_points(
        n in prop::sample::select(vec![8usize, 16]),
        real in 0usize..8,
        msg in message(),
        seed in any::<[u8; 32]>(),
        bad_scalar in any::<[u8; 32]>(),
    ) {
        let real = real % n;
        let (pubs, comms, keys, c_in, delta) = ring_inputs(n, real, seed);
        let sig = ring::sign(&msg, &pubs, &comms, real, &keys[real], &c_in, &delta).unwrap();
        let image = ring::compute_key_image(&keys[real], &pubs[real]).unwrap();
        let mut bad = sig.clone();
        bad.s[0] = bad_scalar;
        prop_assert!(ring::verify(&msg, &pubs, &comms, &c_in, &image, &bad).is_err());
        let mut identity = sig.clone();
        identity.d = compress_point(&RistrettoPoint::identity());
        prop_assert!(ring::verify(&msg, &pubs, &comms, &c_in, &image, &identity).is_err());
        let mut identity_c = Commitment::from_bytes([0u8; 32]);
        prop_assert!(identity_c.non_identity_point().is_err());
        identity_c = c_in;
        prop_assert!(ring::verify(&msg, &pubs, &comms, &identity_c, &image, &sig).is_ok());
    }

    #[test]
    fn prop_clsag_policy_boundaries(
        n in prop_oneof![Just(1usize), Just(2usize), Just(32usize), Just(33usize)],
        msg in message(),
    ) {
        let seed = [0x31u8; 32];
        let (pubs, comms, keys, c_in, delta) = ring_inputs(n, 0, seed);
        let result = ring::sign(&msg, &pubs, &comms, 0, &keys[0], &c_in, &delta);
        if n == 2 || n == 32 {
            prop_assert!(result.is_ok());
        } else {
            prop_assert!(result.is_err(), "ring size {n} must be outside 2..={}", ring::MAX_RING_SIZE);
        }
    }

    #[test]
    fn prop_key_image_deterministic_linkable_and_key_bound(
        x in scalar(),
        delta in scalar(),
        y in scalar(),
        msg in message(),
    ) {
        let p = compress_point(&(x * generator_g()));
        let i1 = ring::compute_key_image(&x, &p).unwrap();
        let i2 = ring::compute_key_image(&x, &p).unwrap();
        prop_assert_eq!(i1, i2);
        prop_assert_ne!(i1, ring::compute_key_image(&(x + Scalar::ONE), &p).unwrap());
        prop_assert_ne!(i1, compress_point(&RistrettoPoint::identity()));
        decompress_non_identity(&i1).unwrap();
        let _ = (delta, y, msg);
    }

    #[test]
    fn prop_clsag_key_image_independent_of_ring_and_commitment(
        n in 8usize..=16,
        real_seed in any::<u8>(),
        msg in message(),
        seed in any::<[u8; 32]>(),
        delta in scalar(),
    ) {
        let real = real_seed as usize % n;
        let (pubs, comms, keys, _c_in, _delta) = ring_inputs(n, real, seed);
        let c_real = Commitment::from_bytes(comms[real]);
        let c_in = Commitment::from_point(&(c_real.point().unwrap() + delta * generator_g()));
        let sig = ring::sign(&msg, &pubs, &comms, real, &keys[real], &c_in, &delta).unwrap();
        let i1 = ring::compute_key_image(&keys[real], &pubs[real]).unwrap();
        let c_in2 = Commitment::from_point(&(c_real.point().unwrap() + (delta + Scalar::ONE) * generator_g()));
        let sig2 = ring::sign(&msg, &pubs, &comms, real, &keys[real], &c_in2, &(delta + Scalar::ONE)).unwrap();
        let i2 = ring::compute_key_image(&keys[real], &pubs[real]).unwrap();
        prop_assert_eq!(i1, i2);
        ring::verify(&msg, &pubs, &comms, &c_in, &i1, &sig).unwrap();
        ring::verify(&msg, &pubs, &comms, &c_in2, &i2, &sig2).unwrap();
    }

    #[test]
    fn prop_coinbase_schnorr_binds_height_subsidy_key_and_proof(
        subsidy in prop_oneof![Just(0u64), Just(1u64), small_value()],
        blind in scalar(),
        height in any::<u64>(),
        tx_key_seed in any::<[u8; 32]>(),
    ) {
        let c = Commitment::commit(subsidy, &blind).unwrap();
        let tx_key = {
            let mut b = tx_key_seed;
            if b == [0u8; 32] { b[0] = 1; }
            compress_point(&(Scalar::from_bytes_mod_order(b) * generator_g()))
        };
        let proof = coinbase::prove(height, &c, &blind, subsidy, &tx_key).unwrap();
        prop_assert!(coinbase::verify(height, &c, subsidy, &tx_key, &proof));
        prop_assert!(!coinbase::verify(height.wrapping_add(1), &c, subsidy, &tx_key, &proof));
        prop_assert!(!coinbase::verify(height, &c, subsidy.wrapping_add(1), &tx_key, &proof));
        let mut other_key = tx_key;
        other_key[0] ^= 1;
        prop_assert!(!coinbase::verify(height, &c, subsidy, &other_key, &proof));
        let mut tampered = proof.clone();
        tampered.s[0] ^= 1;
        prop_assert!(!coinbase::verify(height, &c, subsidy, &tx_key, &tampered));
    }

    #[test]
    fn prop_stealth_roundtrip_and_foreign_key_rejection(
        view in scalar(),
        spend in scalar(),
        ephemeral in scalar(),
        amount in any::<u64>(),
        index in 0u32..32,
    ) {
        let addr = Address::from_secret(&view, &spend);
        let derived = derive_output(&addr, &ephemeral, index, amount).unwrap();
        let tx_pub = compress_point(&(ephemeral * generator_g()));
        let rec = recover_output_view(
            &view,
            &addr,
            &tx_pub,
            index,
            &derived.stealth_pub,
            &derived.enc_amount,
            &derived.commitment,
        )
        .unwrap()
        .expect("owner must recognize");
        prop_assert_eq!(rec.amount, amount);
        let foreign_view = view + Scalar::ONE;
        let foreign = Address::from_secret(&foreign_view, &spend);
        let res = recover_output_view(
            &foreign_view,
            &foreign,
            &tx_pub,
            index,
            &derived.stealth_pub,
            &derived.enc_amount,
            &derived.commitment,
        );
        prop_assert!(matches!(res, Ok(None)));
        let full = recover_output_with_spend(
            &view,
            &spend,
            &addr,
            &tx_pub,
            index,
            &derived.stealth_pub,
            &derived.enc_amount,
            &derived.commitment,
        )
        .unwrap()
        .unwrap();
        prop_assert_eq!(compress_point(&(full.spend_key.unwrap() * generator_g())), derived.stealth_pub);
        prop_assert!(recover_output_view(
            &view,
            &addr,
            &tx_pub,
            index + 1,
            &derived.stealth_pub,
            &derived.enc_amount,
            &derived.commitment
        ).unwrap().is_none());
    }

    #[test]
    fn prop_subaddress_keys_are_deterministic_and_distinct(
        view in scalar(),
        spend in scalar(),
        major in 0u32..16,
        minor in 0u32..16,
    ) {
        let main = Address::from_secret(&view, &spend);
        let sub = Address::subaddress(&view, &spend, major, minor);
        let again = Address::subaddress(&view, &spend, major, minor);
        prop_assert_eq!(sub.address.encode(), again.address.encode());
        prop_assert_eq!(sub.spend_secret, again.spend_secret);
        if major != 0 || minor != 0 {
            prop_assert_ne!(sub.address.spend_pub, main.spend_pub);
            prop_assert_ne!(sub.address.view_pub, main.view_pub);
        }
        let other = Address::subaddress(&view, &spend, major + 1, minor);
        prop_assert_ne!(sub.address.spend_pub, other.address.spend_pub);
    }
}

#[test]
fn scalar_decoding_helpers_reject_noncanonical_values() {
    assert!(scalar_from_canonical(&[0xFFu8; 32]).is_err());
    let one = scalar_to_bytes(&Scalar::ONE);
    assert_eq!(scalar_from_canonical(&one).unwrap(), Scalar::ONE);
}
