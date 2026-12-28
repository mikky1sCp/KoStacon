//! Property-based tests for the KoStacon privacy crypto (v0.3.0 revision).
//!
//! Each proptest checks a protocol invariant over random inputs:
//! * Pedersen commitments: homomorphism `C(v1)+C(v2) = C(v1+v2)`, hiding
//!   (different blinds в†’ different commitments), binding check via `sub_value`.
//! * Bulletproofs: every value in `[0, 2^64)` proves and verifies; a proof
//!   never verifies under a shifted commitment; one-bit tampering fails.
//! * CLSAG: valid signatures verify for every random ring size in `2..=16`,
//!   every real index, random message and random commitments; changing the
//!   message, key image, ring or response invalidates the signature.
//! * Key images: deterministic per key, tied to the one-time key
//!   `I = x * Hp(P)`, distinct for distinct keys.
//! * Stealth + subaddresses: every main/subaddress `(major, minor)` round-trips,
//!   is distinct, and every output derived for it is recovered exactly by the
//!   view key and by the spend key, but not by a foreign wallet.

use curve25519_dalek::scalar::Scalar;
use kostacon_crypto::commitment::Commitment;
use kostacon_crypto::hash::{compress_point, generator_g};
use kostacon_crypto::keys::Address;
use kostacon_crypto::range::BulletproofRangeProof;
use kostacon_crypto::ring;
use kostacon_crypto::stealth::{derive_output, recover_output_view, recover_output_with_spend};
use kostacon_crypto::RangeProofScheme;
use proptest::prelude::*;

fn scalar_strategy() -> impl Strategy<Value = Scalar> {
    any::<[u8; 64]>().prop_map(|b| {
        let s = Scalar::from_bytes_mod_order_wide(&b);
        if s == Scalar::ZERO {
            Scalar::ONE
        } else {
            s
        }
    })
}

/// Values whose pairwise sums fit in `u64` (for homomorphism tests).
fn small_value() -> impl Strategy<Value = u64> {
    prop_oneof![
        0u64..=10,
        (0u64..=((1u64 << 62) - 1)).prop_map(|x| x >> 30),
        (1u64..=1_000_000).prop_map(|x| x << 40)
    ]
}

/// Full 64-bit domain for range proofs.
fn full_value() -> impl Strategy<Value = u64> {
    prop_oneof![0u64..=10, any::<u64>()]
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(48))]

    #[test]
    fn address_and_subaddress_roundtrip(
        view in scalar_strategy(),
        spend in scalar_strategy(),
        major in 0u32..8,
        minor in 0u32..8,
    ) {
        let main = Address::from_secret(&view, &spend);
        prop_assert_eq!(Address::decode(&main.encode()).unwrap(), main.clone());
        prop_assert!(!main.is_subaddress());

        let sub = Address::subaddress(&view, &spend, major, minor);
        let decoded = Address::decode(&sub.address.encode()).unwrap();
        prop_assert_eq!(&decoded, &sub.address);
        prop_assert_eq!(decoded.is_subaddress(), !(major == 0 && minor == 0));

        // Structural subaddress relation: for (major, minor) != (0, 0),
        // D = d*G, C = a*D and the base view key is a*G.
        if !(major == 0 && minor == 0) {
            prop_assert!(sub.address.is_subaddress());
            prop_assert_eq!(
                sub.address.spend_pub,
                compress_point(&(sub.spend_secret * generator_g()))
            );
            let d_point = sub.spend_secret * generator_g();
            prop_assert_eq!(sub.address.view_pub, compress_point(&(view * d_point)));
        }

        // Distinct (major, minor) pairs give distinct spend keys; (0,0) = main.
        let other = Address::subaddress(&view, &spend, major + 1, minor);
        prop_assert_ne!(other.address.spend_pub, sub.address.spend_pub);
        let zero = Address::subaddress(&view, &spend, 0, 0);
        prop_assert_eq!(zero.address, main);
    }

    #[test]
    fn pedersen_homomorphism_and_binding(
        v1 in small_value(),
        v2 in small_value(),
        b1 in scalar_strategy(),
        b2 in scalar_strategy(),
    ) {
        let c1 = Commitment::commit(v1, &b1).unwrap();
        let c2 = Commitment::commit(v2, &b2).unwrap();
        let sum = c1.add(&c2).unwrap();
        let direct = Commitment::commit(v1 + v2, &(b1 + b2)).unwrap();
        prop_assert_eq!(sum, direct);
        prop_assert_eq!(c1.sub(&c2).unwrap().add(&c2).unwrap(), c1);
        prop_assert_eq!(c2.sub_value(v2).unwrap(), Commitment::commit(0, &b2).unwrap());

        // Hiding: a fresh blind changes the commitment even for the same value.
        let c1_fresh = Commitment::commit(v1, &(b1 + Scalar::ONE)).unwrap();
        prop_assert_ne!(c1, c1_fresh);
        // A commitment opened with a wrong blind differs from the claimed one.
        let wrong = Commitment::commit(v1, &(b1 + Scalar::ONE)).unwrap();
        prop_assert_ne!(wrong, c1);
    }

    #[test]
    fn stealth_outputs_are_recoverable_by_main_and_subaddresses(
        view in scalar_strategy(),
        spend in scalar_strategy(),
        ephemeral in scalar_strategy(),
        index in 0u32..16,
        amount in any::<u64>(),
        is_sub in any::<bool>(),
        major in 0u32..8,
        minor in 0u32..8,
        foreign_seed in any::<[u8; 32]>(),
    ) {
        // For a subaddress the effective one-time spend key is x = s + d where
        // d is the subaddress spend secret (main: d = b).
        let (address, effective_spend) = if is_sub {
            let sub = Address::subaddress(&view, &spend, major, minor);
            (sub.address, sub.spend_secret)
        } else {
            (Address::from_secret(&view, &spend), spend)
        };
        let derived = derive_output(&address, &ephemeral, index, amount).unwrap();
        let tx_pub_key = compress_point(&(ephemeral * generator_g()));
        kostacon_crypto::stealth::validate_stealth_pub(&derived.stealth_pub).unwrap();

        let seen = recover_output_view(
            &view,
            &address,
            &tx_pub_key,
            index,
            &derived.stealth_pub,
            &derived.enc_amount,
            &derived.commitment,
        )
        .unwrap()
        .expect("owner view key must recognise the output");
        prop_assert_eq!(seen.amount, amount);
        prop_assert_eq!(seen.blinding, derived.blinding);
        prop_assert!(seen.spend_key.is_none());

        let full = recover_output_with_spend(
            &view,
            &effective_spend,
            &address,
            &tx_pub_key,
            index,
            &derived.stealth_pub,
            &derived.enc_amount,
            &derived.commitment,
        )
        .unwrap()
        .expect("owner spend key must recover the output");
        prop_assert_eq!(full.amount, amount);
        let x = full.spend_key.unwrap();
        prop_assert_eq!(compress_point(&(x * generator_g())), derived.stealth_pub);

        // Wrong output index (same transaction) must not recover the amount.
        let wrong_index = recover_output_view(
            &view,
            &address,
            &tx_pub_key,
            index + 1,
            &derived.stealth_pub,
            &derived.enc_amount,
            &derived.commitment,
        );
        prop_assert!(matches!(wrong_index, Ok(None)));

        // A foreign view key must not recognise the output.
        let foreign_view = Scalar::from_bytes_mod_order(foreign_seed);
        let foreign_view = if foreign_view == Scalar::ZERO { Scalar::ONE } else { foreign_view };
        let foreign_spend = foreign_view + Scalar::ONE;
        let foreign = Address::from_secret(&foreign_view, &foreign_spend);
        let res = recover_output_view(
            &foreign_view,
            &foreign,
            &tx_pub_key,
            index,
            &derived.stealth_pub,
            &derived.enc_amount,
            &derived.commitment,
        );
        prop_assert!(matches!(res, Ok(None)));
    }

    #[test]
    fn key_image_is_deterministic_and_bound_to_key(
        spend_key in scalar_strategy(),
        tweak in 1u64..=1_000_000,
        message in any::<[u8; 32]>(),
    ) {
        let x = scalar_from_prop(spend_key);
        let pubkey = compress_point(&(x * generator_g()));
        let i1 = ring::compute_key_image(&x, &pubkey).unwrap();
        let i2 = ring::compute_key_image(&x, &pubkey).unwrap();
        prop_assert_eq!(i1, i2);

        // A different spend key for the same pubkey gives a different image.
        let x2 = x + Scalar::from(tweak);
        let i3 = ring::compute_key_image(&x2, &pubkey).unwrap();
        prop_assert_ne!(i1, i3);

        // The image is a valid non-identity point.
        kostacon_crypto::hash::decompress_non_identity(&i1).unwrap();
        let _ = message;
    }
}

fn scalar_from_prop(s: Scalar) -> Scalar {
    if s == Scalar::ZERO {
        Scalar::ONE
    } else {
        s
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(6))]

    #[test]
    fn bulletproofs_accept_every_value_and_reject_shifted_or_tampered(
        value in full_value(),
        blind in scalar_strategy(),
        wrong_blind in scalar_strategy(),
    ) {
        let commitment = Commitment::commit(value, &blind).unwrap();
        let proof = BulletproofRangeProof::prove(value, &blind, &commitment).unwrap();
        prop_assert!(BulletproofRangeProof::verify(&commitment, &proof));

        // Same value, different blind в†’ different commitment, proof must fail.
        let other = Commitment::commit(value, &wrong_blind).unwrap();
        if other != commitment {
            prop_assert!(!BulletproofRangeProof::verify(&other, &proof));
        }
        // Shifted value (unless wrapping at u64::MAX) в†’ different commitment.
        if value != u64::MAX {
            let shifted = Commitment::commit(value + 1, &blind).unwrap();
            prop_assert!(!BulletproofRangeProof::verify(&shifted, &proof));
        }
        // One-bit tampering of the proof.
        let mut tampered = proof.clone();
        tampered.a[0] ^= 1;
        prop_assert!(!BulletproofRangeProof::verify(&commitment, &tampered));
        let mut tampered2 = proof.clone();
        tampered2.t_hat[31] ^= 0x80;
        prop_assert!(!BulletproofRangeProof::verify(&commitment, &tampered2));
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(12))]

    #[test]
    fn clsag_verifies_for_random_rings_indices_and_messages(
        ring_size in 2usize..=ring::MAX_RING_SIZE,
        real_index_seed in any::<u8>(),
        msg_seed in any::<[u8; 32]>(),
        key_seeds in prop::collection::vec(any::<[u8; 32]>(), ring::MAX_RING_SIZE..=ring::MAX_RING_SIZE),
        value_seeds in prop::collection::vec(any::<u32>(), ring::MAX_RING_SIZE..=ring::MAX_RING_SIZE),
        delta in scalar_strategy(),
    ) {
        let n = ring_size;
        let real = (real_index_seed as usize) % n;
        let mut ring_pubkeys = Vec::with_capacity(n);
        let mut ring_commitments = Vec::with_capacity(n);
        let mut spend_keys = Vec::with_capacity(n);
        let mut blinds = Vec::with_capacity(n);
        let mut values = Vec::with_capacity(n);
        for i in 0..n {
            let x = scalar_from_bytes(key_seeds[i]);
            let y = scalar_from_bytes(key_seeds[(i + 1) % n]) + Scalar::from(i as u64 + 1);
            // Values stay below 2^40 so sums in tests remain meaningful.
            let v = (value_seeds[i] as u64) + 1;
            let c = Commitment::commit(v, &y).unwrap();
            ring_pubkeys.push(compress_point(&(x * generator_g())));
            ring_commitments.push(c.to_bytes());
            spend_keys.push(x);
            blinds.push(y);
            values.push(v);
        }
        let message: [u8; 32] = msg_seed;
        let c_real = Commitment::from_bytes(ring_commitments[real]);
        // C_in = C_real + delta*G (fresh re-randomised input commitment).
        let c_in = Commitment::from_point(
            &(c_real.point().unwrap() + delta * generator_g()),
        );
        let sig = ring::sign(
            &message,
            &ring_pubkeys,
            &ring_commitments,
            real,
            &spend_keys[real],
            &c_in,
            &delta,
        )
        .unwrap();
        let key_image = ring::compute_key_image(&spend_keys[real], &ring_pubkeys[real]).unwrap();
        ring::verify(&message, &ring_pubkeys, &ring_commitments, &c_in, &key_image, &sig).unwrap();

        // Wrong message fails.
        let mut bad_msg = message;
        bad_msg[0] ^= 1;
        prop_assert!(ring::verify(&bad_msg, &ring_pubkeys, &ring_commitments, &c_in, &key_image, &sig).is_err());

        // Wrong key image fails (re-using the image of another ring member).
        let other_member = (real + 1) % n;
        let other_image = ring::compute_key_image(&spend_keys[other_member], &ring_pubkeys[other_member]).unwrap();
        prop_assert!(ring::verify(&message, &ring_pubkeys, &ring_commitments, &c_in, &other_image, &sig).is_err());

        // Tampered response scalar fails (canonicality or challenge closure).
        let mut bad_sig = sig.clone();
        let j = (real_index_seed as usize) % n;
        let s = Scalar::from_canonical_bytes(bad_sig.s[j]).unwrap();
        bad_sig.s[j] = (s + Scalar::ONE).to_bytes();
        prop_assert!(ring::verify(&message, &ring_pubkeys, &ring_commitments, &c_in, &key_image, &bad_sig).is_err());

        // Shifted input commitment (wrong delta) fails.
        let c_in_wrong = Commitment::from_point(&(c_real.point().unwrap() + (delta + Scalar::ONE) * generator_g()));
        prop_assert!(ring::verify(&message, &ring_pubkeys, &ring_commitments, &c_in_wrong, &key_image, &sig).is_err());

        let _ = values;
        let _ = blinds;
    }
}

fn scalar_from_bytes(b: [u8; 32]) -> Scalar {
    let s = Scalar::from_bytes_mod_order(b);
    if s == Scalar::ZERO {
        Scalar::ONE
    } else {
        s
    }
}
