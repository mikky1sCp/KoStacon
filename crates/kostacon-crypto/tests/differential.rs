//! Differential checks against independent equation-level verifiers.
//!
//! These reference functions deliberately do not call `ring::verify` or
//! `BulletproofRangeProof::verify`. They recompute CLSAG and Bulletproofs
//! verification from the published equations using only group/hash primitives,
//! then require the implementation and the reference to agree on every valid
//! and mutated input. Pedersen and Schnorr use direct group equations.

use curve25519_dalek::ristretto::RistrettoPoint;
use curve25519_dalek::scalar::Scalar;
use kostacon_crypto::coinbase::{self, CoinbaseProof};
use kostacon_crypto::commitment::{blind_generator, value_generator, Commitment};
use kostacon_crypto::hash::{
    compress_point, decompress_non_identity, decompress_point, generator_g, hash_to_point,
    hash_to_scalar, scalar_from_canonical, scalar_to_bytes,
};
use kostacon_crypto::range::{BulletproofRangeProof, RangeProof, RangeProofScheme, RANGE_BITS};
use kostacon_crypto::ring::{self, RingSignature};

const D_AGG_P: &str = "KoStacon/clsag/agg-p/v2";
const D_AGG_C: &str = "KoStacon/clsag/agg-c/v2";
const D_ROUND: &str = "KoStacon/clsag/round/v2";
const D_KEY_IMAGE: &str = "KoStacon/key-image/v2";

fn reference_key_image_base(pubkey: &[u8; 32]) -> RistrettoPoint {
    hash_to_point(D_KEY_IMAGE, &[pubkey])
}

/// Independent CLSAG verifier implementing the three published equations.
fn reference_clsag_verify(
    message: &[u8; 32],
    pubs: &[[u8; 32]],
    comms: &[[u8; 32]],
    c_in: &Commitment,
    key_image: &[u8; 32],
    sig: &RingSignature,
) -> bool {
    let n = pubs.len();
    if n != comms.len() || sig.s.len() != n || !(2..=ring::MAX_RING_SIZE).contains(&n) {
        return false;
    }
    let Ok(c1) = scalar_from_canonical(&sig.c1) else {
        return false;
    };
    let Ok(image) = decompress_non_identity(key_image) else {
        return false;
    };
    let Ok(d) = decompress_non_identity(&sig.d) else {
        return false;
    };
    let Ok(cin) = c_in.non_identity_point() else {
        return false;
    };
    let g = generator_g();
    let mut p_points = Vec::with_capacity(n);
    let mut c_points = Vec::with_capacity(n);
    let mut hp = Vec::with_capacity(n);
    let mut s = Vec::with_capacity(n);
    for i in 0..n {
        let Ok(p) = decompress_non_identity(&pubs[i]) else {
            return false;
        };
        let Ok(c) = decompress_non_identity(&comms[i]) else {
            return false;
        };
        let Ok(si) = scalar_from_canonical(&sig.s[i]) else {
            return false;
        };
        p_points.push(p);
        c_points.push(c);
        hp.push(reference_key_image_base(&pubs[i]));
        s.push(si);
    }
    let cin_bytes = c_in.to_bytes();
    let mut agg_parts: Vec<&[u8]> = vec![key_image, &sig.d, &cin_bytes];
    agg_parts.extend(pubs.iter().map(|p| p.as_slice()));
    agg_parts.extend(comms.iter().map(|c| c.as_slice()));
    let mu_p = hash_to_scalar(D_AGG_P, &agg_parts);
    let mu_c = hash_to_scalar(D_AGG_C, &agg_parts);

    let mut c = c1;
    for i in 0..n {
        let l = s[i] * g + (c * mu_p) * p_points[i] + (c * mu_c) * (c_points[i] - cin);
        let r = s[i] * hp[i] + (c * mu_p) * image + (c * mu_c) * d;
        let lb = compress_point(&l);
        let rb = compress_point(&r);
        let mut round_parts: Vec<&[u8]> = vec![message.as_slice(), &cin_bytes];
        round_parts.extend(pubs.iter().map(|p| p.as_slice()));
        round_parts.extend(comms.iter().map(|c| c.as_slice()));
        round_parts.push(&lb);
        round_parts.push(&rb);
        c = hash_to_scalar(D_ROUND, &round_parts);
    }
    c == c1
}

const D_Y: &str = "KoStacon/bp/y/v2";
const D_Z: &str = "KoStacon/bp/z/v2";
const D_X: &str = "KoStacon/bp/x/v2";
const D_IPA: &str = "KoStacon/bp/ipa/v2";
const D_IPA_ROUND: &str = "KoStacon/bp/ipa-round/v2";
const D_GEN: &str = "KoStacon/bp/generator/v2";

fn reference_generators() -> (Vec<RistrettoPoint>, Vec<RistrettoPoint>) {
    let mut g = Vec::with_capacity(RANGE_BITS);
    let mut h = Vec::with_capacity(RANGE_BITS);
    for i in 0..RANGE_BITS as u32 {
        let idx = i.to_le_bytes();
        g.push(hash_to_point(D_GEN, &[b"G", &idx]));
        h.push(hash_to_point(D_GEN, &[b"H", &idx]));
    }
    (g, h)
}

fn reference_powers(base: Scalar, n: usize) -> Vec<Scalar> {
    let mut out = Vec::with_capacity(n);
    let mut cur = Scalar::ONE;
    for _ in 0..n {
        out.push(cur);
        cur *= base;
    }
    out
}

/// Independent single-value Bulletproofs verifier from the transcript equations.
fn reference_bulletproof_verify(commitment: &Commitment, proof: &RangeProof) -> bool {
    let n = RANGE_BITS;
    let rounds = n.trailing_zeros() as usize;
    if proof.l.len() != rounds || proof.r.len() != rounds {
        return false;
    }
    let Ok(v) = decompress_point(&commitment.0) else {
        return false;
    };
    let Ok(a_point) = decompress_point(&proof.a) else {
        return false;
    };
    let Ok(s_point) = decompress_point(&proof.s) else {
        return false;
    };
    let Ok(t1_point) = decompress_point(&proof.t1) else {
        return false;
    };
    let Ok(t2_point) = decompress_point(&proof.t2) else {
        return false;
    };
    let Ok(taux) = scalar_from_canonical(&proof.taux) else {
        return false;
    };
    let Ok(mu) = scalar_from_canonical(&proof.mu) else {
        return false;
    };
    let Ok(t_hat) = scalar_from_canonical(&proof.t_hat) else {
        return false;
    };
    let Ok(ip_a) = scalar_from_canonical(&proof.ip_a) else {
        return false;
    };
    let Ok(ip_b) = scalar_from_canonical(&proof.ip_b) else {
        return false;
    };

    let h_gen = value_generator();
    let g_gen = blind_generator();
    let (gvec, hvec) = reference_generators();
    let v_bytes = commitment.to_bytes();
    let a_bytes = compress_point(&a_point);
    let s_bytes = compress_point(&s_point);
    let y = hash_to_scalar(D_Y, &[&v_bytes, &a_bytes, &s_bytes]);
    if y == Scalar::ZERO || y == Scalar::ONE {
        return false;
    }
    let y_bytes = scalar_to_bytes(&y);
    let z = hash_to_scalar(D_Z, &[&y_bytes]);
    let z2 = z * z;
    let z3 = z2 * z;
    let z_bytes = scalar_to_bytes(&z);
    let t1_bytes = compress_point(&t1_point);
    let t2_bytes = compress_point(&t2_point);
    let x = hash_to_scalar(D_X, &[&z_bytes, &t1_bytes, &t2_bytes]);
    let x_bytes = scalar_to_bytes(&x);

    let y_n = reference_powers(y, n);
    let sum_y: Scalar = y_n.iter().copied().sum();
    let delta = (z - z2) * sum_y - z3 * Scalar::from(u64::MAX);
    let lhs = t_hat * h_gen + taux * g_gen;
    let rhs = z2 * v + delta * h_gen + x * t1_point + x * x * t2_point;
    if lhs != rhs {
        return false;
    }

    let two_n = reference_powers(Scalar::from(2u64), n);
    let y_inv = y.invert();
    let inv_pows = reference_powers(y_inv, n);
    let h_prime: Vec<RistrettoPoint> = (0..n).map(|i| inv_pows[i] * hvec[i]).collect();
    let mut p = a_point + x * s_point - z * gvec.iter().copied().sum::<RistrettoPoint>();
    for i in 0..n {
        p += (z * y_n[i] + z2 * two_n[i]) * h_prime[i];
    }
    let taux_bytes = scalar_to_bytes(&taux);
    let mu_bytes = scalar_to_bytes(&mu);
    let that_bytes = scalar_to_bytes(&t_hat);
    let x_ipa = hash_to_scalar(D_IPA, &[&x_bytes, &taux_bytes, &mu_bytes, &that_bytes]);
    let x_ipa_bytes = scalar_to_bytes(&x_ipa);
    let mut cur_p = p + t_hat * g_gen;
    let mut cur_g = gvec;
    let mut cur_h = h_prime;
    for round in 0..rounds {
        let Ok(l) = decompress_point(&proof.l[round]) else {
            return false;
        };
        let Ok(r) = decompress_point(&proof.r[round]) else {
            return false;
        };
        let lb = compress_point(&l);
        let rb = compress_point(&r);
        let round_bytes = (round as u32).to_le_bytes();
        let e = hash_to_scalar(D_IPA_ROUND, &[&x_ipa_bytes, &round_bytes, &lb, &rb]);
        if e == Scalar::ZERO {
            return false;
        }
        let e_inv = e.invert();
        let e2 = e * e;
        let e_inv2 = e_inv * e_inv;
        cur_p = e2 * l + cur_p + e_inv2 * r;
        let half = cur_g.len() / 2;
        let mut ng = Vec::with_capacity(half);
        let mut nh = Vec::with_capacity(half);
        for j in 0..half {
            ng.push(e_inv * cur_g[j] + e * cur_g[half + j]);
            nh.push(e * cur_h[j] + e_inv * cur_h[half + j]);
        }
        cur_g = ng;
        cur_h = nh;
    }
    cur_p == ip_a * cur_g[0] + ip_b * cur_h[0] + (ip_a * ip_b + mu) * g_gen
}

fn reference_schnorr_verify(
    height: u64,
    commitment: &Commitment,
    subsidy: u64,
    tx_pub_key: &[u8; 32],
    proof: &CoinbaseProof,
) -> bool {
    let Ok(c_point) = commitment.non_identity_point() else {
        return false;
    };
    let Ok(r_point) = decompress_non_identity(&proof.r) else {
        return false;
    };
    let Ok(s) = scalar_from_canonical(&proof.s) else {
        return false;
    };
    let h = height.to_le_bytes();
    let commitment_bytes = commitment.to_bytes();
    let c = hash_to_scalar(
        "KoStacon/coinbase-proof/v2",
        &[&h, &commitment_bytes, tx_pub_key, &proof.r],
    );
    let target = c_point - Scalar::from(subsidy) * value_generator();
    s * generator_g() == r_point + c * target
}

type RingInputs = (
    Vec<[u8; 32]>,
    Vec<[u8; 32]>,
    Vec<Scalar>,
    Commitment,
    Scalar,
);

fn make_ring(n: usize, real: usize, seed: u8) -> RingInputs {
    let mut pubs = Vec::with_capacity(n);
    let mut comms = Vec::with_capacity(n);
    let mut keys = Vec::with_capacity(n);
    let mut real_commitment = None;
    for i in 0..n {
        let mut bytes = [seed.wrapping_add(i as u8); 32];
        bytes[1] = i as u8;
        bytes[2] = (i >> 8) as u8;
        let mut x = Scalar::from_bytes_mod_order(bytes);
        if x == Scalar::ZERO {
            x = Scalar::ONE;
        }
        let y = x + Scalar::from(i as u64 + 1);
        let c = Commitment::commit(100 + i as u64, &y).unwrap();
        if i == real {
            real_commitment = Some(c);
        }
        pubs.push(compress_point(&(x * generator_g())));
        comms.push(c.to_bytes());
        keys.push(x);
    }
    let delta = Scalar::from(3u64);
    let c_in = Commitment::from_point(
        &(real_commitment.unwrap().point().unwrap() + delta * generator_g()),
    );
    (pubs, comms, keys, c_in, delta)
}

#[test]
fn differential_clsag_matches_reference_on_valid_and_tampered_signatures() {
    let mut cases = 0usize;
    for n in [8usize, 16] {
        for real in [0usize, n / 2, n - 1] {
            let (pubs, comms, keys, c_in, delta) = make_ring(n, real, 0x11);
            let message = [0x42u8; 32];
            let sig =
                ring::sign(&message, &pubs, &comms, real, &keys[real], &c_in, &delta).unwrap();
            let image = ring::compute_key_image(&keys[real], &pubs[real]).unwrap();
            let ours = ring::verify(&message, &pubs, &comms, &c_in, &image, &sig).is_ok();
            let reference = reference_clsag_verify(&message, &pubs, &comms, &c_in, &image, &sig);
            assert!(
                ours && reference,
                "valid CLSAG must agree (n={n}, real={real})"
            );
            cases += 1;

            let mut bad_message = message;
            bad_message[0] ^= 1;
            let ours = ring::verify(&bad_message, &pubs, &comms, &c_in, &image, &sig).is_ok();
            let reference =
                reference_clsag_verify(&bad_message, &pubs, &comms, &c_in, &image, &sig);
            assert_eq!(ours, reference);
            assert!(!ours);
            cases += 1;

            let other = (real + 1) % n;
            let other_image = ring::compute_key_image(&keys[other], &pubs[other]).unwrap();
            let ours = ring::verify(&message, &pubs, &comms, &c_in, &other_image, &sig).is_ok();
            let reference =
                reference_clsag_verify(&message, &pubs, &comms, &c_in, &other_image, &sig);
            assert_eq!(ours, reference);
            assert!(!ours);
            cases += 1;

            for index in [0usize, n - 1] {
                let mut bad = sig.clone();
                let s = scalar_from_canonical(&bad.s[index]).unwrap();
                bad.s[index] = scalar_to_bytes(&(s + Scalar::ONE));
                let ours = ring::verify(&message, &pubs, &comms, &c_in, &image, &bad).is_ok();
                let reference =
                    reference_clsag_verify(&message, &pubs, &comms, &c_in, &image, &bad);
                assert_eq!(ours, reference);
                assert!(!ours);
                cases += 1;
            }
            let mut bad = sig.clone();
            bad.d[0] ^= 1;
            let ours = ring::verify(&message, &pubs, &comms, &c_in, &image, &bad).is_ok();
            let reference = reference_clsag_verify(&message, &pubs, &comms, &c_in, &image, &bad);
            assert_eq!(ours, reference);
            assert!(!ours);
            cases += 1;
        }
    }
    assert_eq!(cases, 36);
}

#[test]
fn differential_bulletproofs_matches_reference_on_valid_and_tampered_proofs() {
    let mut cases = 0usize;
    for (i, value) in [0u64, 1, 2, 255, 1 << 32, (1 << 63) - 1, u64::MAX]
        .into_iter()
        .enumerate()
    {
        let blind = Scalar::from(i as u64 + 7);
        let c = Commitment::commit(value, &blind).unwrap();
        let proof = BulletproofRangeProof::prove(value, &blind, &c).unwrap();
        assert!(BulletproofRangeProof::verify(&c, &proof));
        assert!(reference_bulletproof_verify(&c, &proof));
        cases += 1;

        if value != u64::MAX {
            let shifted = Commitment::commit(value + 1, &blind).unwrap();
            assert_eq!(
                BulletproofRangeProof::verify(&shifted, &proof),
                reference_bulletproof_verify(&shifted, &proof)
            );
            assert!(!BulletproofRangeProof::verify(&shifted, &proof));
            cases += 1;
        }
        let mut bad = proof.clone();
        bad.t_hat[0] ^= 1;
        assert_eq!(
            BulletproofRangeProof::verify(&c, &bad),
            reference_bulletproof_verify(&c, &bad)
        );
        assert!(!BulletproofRangeProof::verify(&c, &bad));
        cases += 1;
        let mut bad = proof.clone();
        bad.l[3][0] ^= 1;
        assert_eq!(
            BulletproofRangeProof::verify(&c, &bad),
            reference_bulletproof_verify(&c, &bad)
        );
        assert!(!BulletproofRangeProof::verify(&c, &bad));
        cases += 1;
        let mut bad = proof.clone();
        bad.r[5][0] ^= 1;
        assert_eq!(
            BulletproofRangeProof::verify(&c, &bad),
            reference_bulletproof_verify(&c, &bad)
        );
        assert!(!BulletproofRangeProof::verify(&c, &bad));
        cases += 1;
        let mut bad = proof;
        bad.l.pop();
        bad.r.pop();
        assert_eq!(
            BulletproofRangeProof::verify(&c, &bad),
            reference_bulletproof_verify(&c, &bad)
        );
        cases += 1;
    }
    assert!(cases >= 40);
}

#[test]
fn differential_pedersen_and_schnorr_match_direct_group_equations() {
    let g = generator_g();
    let h = value_generator();
    for (i, value) in [0u64, 1, 42, 1_000_000, u64::MAX].into_iter().enumerate() {
        let blind = Scalar::from(i as u64 + 11);
        let c = Commitment::commit(value, &blind).unwrap();
        assert_eq!(c.point().unwrap(), Scalar::from(value) * h + blind * g);

        let c_other = Commitment::commit(value.wrapping_add(1), &blind).unwrap();
        assert_eq!(
            c.add(&c_other).unwrap().point().unwrap(),
            c.point().unwrap() + c_other.point().unwrap()
        );

        let tx_key = compress_point(&(Scalar::from(i as u64 + 3) * g));
        let proof = coinbase::prove(100 + i as u64, &c, &blind, value, &tx_key).unwrap();
        assert!(coinbase::verify(100 + i as u64, &c, value, &tx_key, &proof));
        assert!(reference_schnorr_verify(
            100 + i as u64,
            &c,
            value,
            &tx_key,
            &proof
        ));
        let mut bad = proof.clone();
        bad.s[0] ^= 1;
        assert_eq!(
            coinbase::verify(100 + i as u64, &c, value, &tx_key, &bad),
            reference_schnorr_verify(100 + i as u64, &c, value, &tx_key, &bad)
        );
        assert!(!coinbase::verify(100 + i as u64, &c, value, &tx_key, &bad));
        assert!(!reference_schnorr_verify(
            101 + i as u64,
            &c,
            value,
            &tx_key,
            &proof
        ));
    }
}
