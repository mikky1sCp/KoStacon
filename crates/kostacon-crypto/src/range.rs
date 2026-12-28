//! Single-value Bulletproofs range proofs (KoStacon v0.3.0).
//!
//! Proves that a Pedersen commitment `V = v*H + gamma*G` opens to a 64-bit
//! value `0 <= v < 2^64` without revealing `v` or `gamma`.
//! This is one proof per commitment (not aggregated, and not Bulletproofs+).
//!
//! This is a real single-value Bulletproofs proof over Ristretto255:
//! * bit commitments are compressed with a vector Pedersen commitment
//!   `A = alpha*G + <aL, G_i> + <aR, H_i>` and a blinding vector commitment `S`;
//! * the 64-bit value check becomes the inner product
//!   `<l, r> = t_hat` with `t_hat = delta(y,z) + z^2 v + t1 x + t2 x^2`;
//! * a logarithmic inner-product argument (IPA) recurses over 64 -> 32 -> ... -> 1
//!   with one `L` and one `R` group element per round.
//!
//! Proof size is fixed: `(9 + 2*log2(64)) * 32 = 672` bytes (plus tiny JSON
//! array framing), compared with ~10 KB for v0.1.0's 64-bit OR-proof. The
//! verifier is linear in the bit width (64 scalar multiplications in the IPA
//! final-fold check plus 64 for `P`), while proof size is logarithmic.
//!
//! Generators are domain-separated hash-to-points so nobody knows their
//! discrete logs relative to each other. The non-interactive transcript uses
//! SHA-512 hash-to-scalar with every public point/scalar absorbed in order;
//! changing any field, commitment, or proof byte invalidates it.
//!
//! ## Generators and convention
//! Commitments are `V = value*H + blind*G`:
//! * `value_generator() = H = hash_to_point("KoStacon/generator/H/v1")`
//! * `blind_generator() = G = RISTRETTO_BASEPOINT_POINT`
//! * `G_i`, `H_i` are independent hash-to-point generators (`i = 0..63`).
//!
//! `Q` in the IPA is the blind generator `G`; the vector bases `G_i` are
//! separate random-oracle points. No transparent or truncating fallback exists.
//!
//! The [`RangeProofScheme`] trait remains the replacement point for future
//! proving systems (for example aggregated Bulletproofs+ proofs) without
//! touching transaction validation or storage interfaces.

use crate::commitment::{blind_generator, value_generator, Commitment};
use crate::error::CryptoError;
use crate::hash::{
    compress_point, decompress_point, hash_to_point, hash_to_scalar, random_scalar,
    scalar_from_canonical, scalar_to_bytes,
};
use curve25519_dalek::ristretto::RistrettoPoint;
use curve25519_dalek::scalar::Scalar;
use curve25519_dalek::traits::Identity;
use serde::{Deserialize, Serialize};
use std::sync::OnceLock;

pub const RANGE_BITS: usize = 64;

const D_Y: &str = "KoStacon/bp/y/v2";
const D_Z: &str = "KoStacon/bp/z/v2";
const D_X: &str = "KoStacon/bp/x/v2";
const D_IPA: &str = "KoStacon/bp/ipa/v2";
const D_IPA_ROUND: &str = "KoStacon/bp/ipa-round/v2";
const D_GEN: &str = "KoStacon/bp/generator/v2";

/// Compact logarithmic range proof.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RangeProof {
    // Round-1 commitments A, S and polynomial commitments T1, T2.
    pub a: [u8; 32],
    pub s: [u8; 32],
    pub t1: [u8; 32],
    pub t2: [u8; 32],
    // Blinding/response scalars and the inner-product value t_hat.
    pub taux: [u8; 32],
    pub mu: [u8; 32],
    pub t_hat: [u8; 32],
    // Final IPA scalars.
    pub ip_a: [u8; 32],
    pub ip_b: [u8; 32],
    // IPA round commitments L_0..L_5 and R_0..R_5.
    pub l: Vec<[u8; 32]>,
    pub r: Vec<[u8; 32]>,
}

impl RangeProof {
    /// A structurally empty placeholder for tests/deserialization fixtures.
    /// It never verifies.
    pub fn empty() -> Self {
        Self {
            a: [0u8; 32],
            s: [0u8; 32],
            t1: [0u8; 32],
            t2: [0u8; 32],
            taux: [0u8; 32],
            mu: [0u8; 32],
            t_hat: [0u8; 32],
            ip_a: [0u8; 32],
            ip_b: [0u8; 32],
            l: Vec::new(),
            r: Vec::new(),
        }
    }

    /// Consensus proof byte size (points/scalars only; JSON overhead excluded).
    pub fn byte_len(&self) -> usize {
        (9 + self.l.len() + self.r.len()) * 32
    }

    pub fn is_well_formed(&self) -> bool {
        self.l.len() == self.r.len()
            && self.l.len() == (RANGE_BITS as u32).trailing_zeros() as usize
    }
}

/// Interface that alternative range proof systems can implement.
pub trait RangeProofScheme {
    type Proof: Clone;

    /// Prove that `commitment` opens to `value` with `blind`, for
    /// `0 <= value < 2^64`.
    fn prove(
        value: u64,
        blind: &Scalar,
        commitment: &Commitment,
    ) -> Result<Self::Proof, CryptoError>;

    /// Verify that `commitment` commits to a value in `[0, 2^64)`.
    fn verify(commitment: &Commitment, proof: &Self::Proof) -> bool;
}

#[derive(Clone, Copy, Debug, Default)]
pub struct BulletproofRangeProof;

/// Alias kept for callers migrating from v0.1.0 test names.
pub type BitDecompositionRangeProof = BulletproofRangeProof;

fn gen_point(label: &str, index: u32) -> RistrettoPoint {
    let idx = index.to_le_bytes();
    hash_to_point(D_GEN, &[label.as_bytes(), &idx])
}

fn generators() -> &'static (Vec<RistrettoPoint>, Vec<RistrettoPoint>) {
    static GENS: OnceLock<(Vec<RistrettoPoint>, Vec<RistrettoPoint>)> = OnceLock::new();
    GENS.get_or_init(|| {
        let mut g = Vec::with_capacity(RANGE_BITS);
        let mut h = Vec::with_capacity(RANGE_BITS);
        for i in 0..RANGE_BITS as u32 {
            g.push(gen_point("G", i));
            h.push(gen_point("H", i));
        }
        (g, h)
    })
}

fn chal(domain: &str, parts: &[&[u8]]) -> Scalar {
    hash_to_scalar(domain, parts)
}

fn dot(a: &[Scalar], b: &[Scalar]) -> Scalar {
    debug_assert_eq!(a.len(), b.len());
    let mut acc = Scalar::ZERO;
    for (x, y) in a.iter().zip(b.iter()) {
        acc += x * y;
    }
    acc
}

fn dot_point(a: &[Scalar], g: &[RistrettoPoint]) -> RistrettoPoint {
    debug_assert_eq!(a.len(), g.len());
    let mut acc = RistrettoPoint::identity();
    for (x, p) in a.iter().zip(g.iter()) {
        acc += x * p;
    }
    acc
}

fn sum_points(g: &[RistrettoPoint]) -> RistrettoPoint {
    let mut acc = RistrettoPoint::identity();
    for p in g {
        acc += p;
    }
    acc
}

fn powers(base: Scalar, n: usize) -> Vec<Scalar> {
    let mut out = Vec::with_capacity(n);
    let mut cur = Scalar::ONE;
    for _ in 0..n {
        out.push(cur);
        cur *= base;
    }
    out
}

fn scalar_bytes(s: &Scalar) -> [u8; 32] {
    scalar_to_bytes(s)
}

fn check_y(y: &Scalar) -> bool {
    *y != Scalar::ZERO && *y != Scalar::ONE
}

impl RangeProofScheme for BulletproofRangeProof {
    type Proof = RangeProof;

    fn prove(
        value: u64,
        blind: &Scalar,
        commitment: &Commitment,
    ) -> Result<RangeProof, CryptoError> {
        if Commitment::commit(value, blind)? != *commitment {
            return Err(CryptoError::RangeProof(
                "commitment does not match value/blinding".into(),
            ));
        }
        let n = RANGE_BITS;
        let (gvec, hvec) = generators();
        let value_gen = value_generator();
        let blind_gen = blind_generator();

        // Bit vectors: aL = bits(value), aR = aL - 1.
        let mut a_l = Vec::with_capacity(n);
        let mut a_r = Vec::with_capacity(n);
        for i in 0..n {
            let bit = Scalar::from((value >> i) & 1);
            a_l.push(bit);
            a_r.push(bit - Scalar::ONE);
        }
        let s_l: Vec<Scalar> = (0..n).map(|_| random_scalar()).collect();
        let s_r: Vec<Scalar> = (0..n).map(|_| random_scalar()).collect();
        let alpha = random_scalar();
        let rho = random_scalar();

        let a_point = alpha * blind_gen + dot_point(&a_l, gvec) + dot_point(&a_r, hvec);
        let s_point = rho * blind_gen + dot_point(&s_l, gvec) + dot_point(&s_r, hvec);
        let v_bytes = commitment.to_bytes();
        let a_bytes = compress_point(&a_point);
        let s_bytes = compress_point(&s_point);

        let y_bytes = scalar_bytes(&{
            let y = chal(D_Y, &[&v_bytes, &a_bytes, &s_bytes]);
            if !check_y(&y) {
                return Err(CryptoError::RangeProof(
                    "unusable Fiat-Shamir challenge".into(),
                ));
            }
            y
        });
        let y =
            scalar_from_canonical(&y_bytes).map_err(|_| CryptoError::RangeProof("bad y".into()))?;
        let z = chal(D_Z, &[&y_bytes]);
        let z2 = z * z;
        let y_n = powers(y, n);
        let two_n = powers(Scalar::from(2u64), n);

        let mut l0 = Vec::with_capacity(n);
        let mut r0 = Vec::with_capacity(n);
        let mut r1 = Vec::with_capacity(n);
        for i in 0..n {
            l0.push(a_l[i] - z);
            r0.push(y_n[i] * (a_r[i] + z) + z2 * two_n[i]);
            r1.push(y_n[i] * s_r[i]);
        }
        let t1 = dot(&s_l, &r0) + dot(&l0, &r1);
        let t2 = dot(&s_l, &r1);
        let tau1 = random_scalar();
        let tau2 = random_scalar();
        let t1_point = t1 * value_gen + tau1 * blind_gen;
        let t2_point = t2 * value_gen + tau2 * blind_gen;
        let t1_bytes = compress_point(&t1_point);
        let t2_bytes = compress_point(&t2_point);

        let z_bytes = scalar_bytes(&z);
        let x = chal(D_X, &[&z_bytes, &t1_bytes, &t2_bytes]);
        let x_bytes = scalar_bytes(&x);

        let mut l = Vec::with_capacity(n);
        let mut r = Vec::with_capacity(n);
        for i in 0..n {
            l.push(l0[i] + x * s_l[i]);
            r.push(r0[i] + x * r1[i]);
        }
        let t_hat = dot(&l, &r);
        let tau_x = tau2 * x * x + tau1 * x + z2 * blind;
        let mu = alpha + rho * x;
        let taux_bytes = scalar_bytes(&tau_x);
        let mu_bytes = scalar_bytes(&mu);
        let that_bytes = scalar_bytes(&t_hat);

        // P = A + xS - z*sum(G_i) + z^2 * sum(2^i H'_i), H'_i = y^{-i} H_i.
        let y_inv = y.invert();
        let inv_pows = powers(y_inv, n);
        let h_prime: Vec<RistrettoPoint> = (0..n).map(|i| inv_pows[i] * hvec[i]).collect();
        let mut p = a_point + x * s_point - z * sum_points(gvec);
        for i in 0..n {
            p += (z * y_n[i] + z2 * two_n[i]) * h_prime[i];
        }

        // IPA proves <l, r> = t_hat with Q = blind generator and blinding mu.
        let q = blind_gen;
        let x_ipa = chal(D_IPA, &[&x_bytes, &taux_bytes, &mu_bytes, &that_bytes]);
        let x_ipa_bytes = scalar_bytes(&x_ipa);
        let mut p_ipa = p + t_hat * q;
        let mut a = l;
        let mut b = r;
        let mut g = gvec.clone();
        let mut h = h_prime;
        let rounds = n.trailing_zeros() as usize;
        let mut l_rounds = Vec::with_capacity(rounds);
        let mut r_rounds = Vec::with_capacity(rounds);
        for round in 0..rounds {
            let half = a.len() / 2;
            let c_l = dot(&a[..half], &b[half..]);
            let c_r = dot(&a[half..], &b[..half]);
            let l_point =
                dot_point(&a[..half], &g[half..]) + dot_point(&b[half..], &h[..half]) + c_l * q;
            let r_point =
                dot_point(&a[half..], &g[..half]) + dot_point(&b[..half], &h[half..]) + c_r * q;
            let lb = compress_point(&l_point);
            let rb = compress_point(&r_point);
            let round_bytes = (round as u32).to_le_bytes();
            let e = chal(D_IPA_ROUND, &[&x_ipa_bytes, &round_bytes, &lb, &rb]);
            if e == Scalar::ZERO {
                return Err(CryptoError::RangeProof("unusable IPA challenge".into()));
            }
            let e_inv = e.invert();
            let e2 = e * e;
            let e_inv2 = e_inv * e_inv;
            l_rounds.push(lb);
            r_rounds.push(rb);
            let mut ng = Vec::with_capacity(half);
            let mut nh = Vec::with_capacity(half);
            let mut na = Vec::with_capacity(half);
            let mut nb = Vec::with_capacity(half);
            for j in 0..half {
                ng.push(e_inv * g[j] + e * g[half + j]);
                nh.push(e * h[j] + e_inv * h[half + j]);
                na.push(e * a[j] + e_inv * a[half + j]);
                nb.push(e_inv * b[j] + e * b[half + j]);
            }
            p_ipa = e2 * l_point + p_ipa + e_inv2 * r_point;
            g = ng;
            h = nh;
            a = na;
            b = nb;
        }
        debug_assert_eq!(a.len(), 1);
        debug_assert_eq!(b.len(), 1);
        debug_assert_eq!(
            p_ipa,
            a[0] * g[0] + b[0] * h[0] + (a[0] * b[0] + mu) * q,
            "IPA prover self-check"
        );

        Ok(RangeProof {
            a: a_bytes,
            s: s_bytes,
            t1: t1_bytes,
            t2: t2_bytes,
            taux: taux_bytes,
            mu: mu_bytes,
            t_hat: that_bytes,
            ip_a: scalar_bytes(&a[0]),
            ip_b: scalar_bytes(&b[0]),
            l: l_rounds,
            r: r_rounds,
        })
    }

    fn verify(commitment: &Commitment, proof: &RangeProof) -> bool {
        verify_inner(commitment, proof).is_ok()
    }
}

fn verify_inner(commitment: &Commitment, proof: &RangeProof) -> Result<(), CryptoError> {
    let n = RANGE_BITS;
    let rounds = n.trailing_zeros() as usize;
    if proof.l.len() != rounds || proof.r.len() != rounds {
        return Err(CryptoError::RangeProof("bad IPA vector length".into()));
    }
    let v_point = commitment.point()?;
    let a_point = decompress_point(&proof.a)?;
    let s_point = decompress_point(&proof.s)?;
    let t1_point = decompress_point(&proof.t1)?;
    let t2_point = decompress_point(&proof.t2)?;
    let taux = scalar_from_canonical(&proof.taux)?;
    let mu = scalar_from_canonical(&proof.mu)?;
    let t_hat = scalar_from_canonical(&proof.t_hat)?;
    let ip_a = scalar_from_canonical(&proof.ip_a)?;
    let ip_b = scalar_from_canonical(&proof.ip_b)?;

    let value_gen = value_generator();
    let blind_gen = blind_generator();
    let (gvec, hvec) = generators();

    let v_bytes = commitment.to_bytes();
    let a_bytes = compress_point(&a_point);
    let s_bytes = compress_point(&s_point);
    let y = chal(D_Y, &[&v_bytes, &a_bytes, &s_bytes]);
    if !check_y(&y) {
        return Err(CryptoError::RangeProof("unusable y".into()));
    }
    let y_bytes = scalar_bytes(&y);
    let z = chal(D_Z, &[&y_bytes]);
    let z2 = z * z;
    let z3 = z2 * z;
    let z_bytes = scalar_bytes(&z);

    let t1_bytes = compress_point(&t1_point);
    let t2_bytes = compress_point(&t2_point);
    let x = chal(D_X, &[&z_bytes, &t1_bytes, &t2_bytes]);
    let x_bytes = scalar_bytes(&x);

    // 1. Value-consistency check:
    // t_hat*H + tau_x*G == z^2 V + delta(y,z)*H + x*T1 + x^2*T2.
    let y_n = powers(y, n);
    let mut sum_y = Scalar::ZERO;
    for p in &y_n {
        sum_y += p;
    }
    let delta = (z - z2) * sum_y - z3 * Scalar::from(u64::MAX);
    let lhs = t_hat * value_gen + taux * blind_gen;
    let rhs = z2 * v_point + delta * value_gen + x * t1_point + x * x * t2_point;
    if lhs != rhs {
        return Err(CryptoError::RangeProof(
            "t_hat commitment equation failed".into(),
        ));
    }

    // 2. Recompute the IPA statement P.
    let two_n = powers(Scalar::from(2u64), n);
    let y_inv = y.invert();
    let inv_pows = powers(y_inv, n);
    let h_prime: Vec<RistrettoPoint> = (0..n).map(|i| inv_pows[i] * hvec[i]).collect();
    let mut p = a_point + x * s_point - z * sum_points(gvec);
    for i in 0..n {
        p += (z * y_n[i] + z2 * two_n[i]) * h_prime[i];
    }
    let q = blind_gen;
    let taux_bytes = scalar_bytes(&taux);
    let mu_bytes = scalar_bytes(&mu);
    let that_bytes = scalar_bytes(&t_hat);
    let x_ipa = chal(D_IPA, &[&x_bytes, &taux_bytes, &mu_bytes, &that_bytes]);
    let x_ipa_bytes = scalar_bytes(&x_ipa);
    let mut cur_p = p + t_hat * q;
    let mut cur_g = gvec.clone();
    let mut cur_h = h_prime;

    // 3. Fold the logarithmic inner-product argument.
    for round in 0..rounds {
        let l_point = decompress_point(&proof.l[round])?;
        let r_point = decompress_point(&proof.r[round])?;
        let lb = compress_point(&l_point);
        let rb = compress_point(&r_point);
        let round_bytes = (round as u32).to_le_bytes();
        let e = chal(D_IPA_ROUND, &[&x_ipa_bytes, &round_bytes, &lb, &rb]);
        if e == Scalar::ZERO {
            return Err(CryptoError::RangeProof("unusable IPA challenge".into()));
        }
        let e_inv = e.invert();
        let e2 = e * e;
        let e_inv2 = e_inv * e_inv;
        cur_p = e2 * l_point + cur_p + e_inv2 * r_point;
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
    if cur_p != ip_a * cur_g[0] + ip_b * cur_h[0] + (ip_a * ip_b + mu) * q {
        return Err(CryptoError::RangeProof("IPA final check failed".into()));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hash::random_scalar;

    #[test]
    fn logarithmic_range_proof_accepts_boundaries_and_is_compact() {
        for value in [
            0u64,
            1,
            2,
            255,
            1_000_000,
            1u64 << 32,
            u64::MAX - 1,
            u64::MAX,
        ] {
            let blind = random_scalar();
            let c = Commitment::commit(value, &blind).unwrap();
            let proof = BulletproofRangeProof::prove(value, &blind, &c).unwrap();
            assert_eq!(proof.l.len(), 6);
            assert_eq!(proof.r.len(), 6);
            assert!(proof.byte_len() < 700, "proof should be logarithmic");
            assert!(
                BulletproofRangeProof::verify(&c, &proof),
                "valid proof rejected for value {value}"
            );
        }
    }

    #[test]
    fn tampering_wrong_commitment_and_replay_against_shifted_commitment_fail() {
        let blind = random_scalar();
        let c = Commitment::commit(1000, &blind).unwrap();
        let proof = BulletproofRangeProof::prove(1000, &blind, &c).unwrap();

        let c2 = Commitment::commit(1001, &blind).unwrap();
        assert!(!BulletproofRangeProof::verify(&c2, &proof));

        // Shifted commitment (same value, different blind): proof is bound to V.
        let shifted_point = c.point().unwrap() + Scalar::from(5u64) * blind_generator();
        let shifted = Commitment::from_point(&shifted_point);
        assert!(!BulletproofRangeProof::verify(&shifted, &proof));

        // Tamper with each component in turn.
        for mutate in 0..8u8 {
            let mut bad = proof.clone();
            match mutate {
                0 => bad.a[0] ^= 1,
                1 => bad.s[0] ^= 1,
                2 => bad.t1[0] ^= 1,
                3 => bad.t2[0] ^= 1,
                4 => bad.taux[0] ^= 1,
                5 => bad.mu[0] ^= 1,
                6 => bad.t_hat[0] ^= 1,
                _ => bad.l[2][0] ^= 1,
            }
            assert!(
                !BulletproofRangeProof::verify(&c, &bad),
                "tampered proof (case {mutate}) verified"
            );
        }
        let mut bad = proof.clone();
        bad.r[4][3] ^= 1;
        assert!(!BulletproofRangeProof::verify(&c, &bad));
        let mut bad = proof.clone();
        bad.ip_a[0] ^= 1;
        assert!(!BulletproofRangeProof::verify(&c, &bad));
        let mut bad = proof.clone();
        bad.ip_b[0] ^= 1;
        assert!(!BulletproofRangeProof::verify(&c, &bad));

        // Truncated / empty proof never verifies.
        assert!(!BulletproofRangeProof::verify(&c, &RangeProof::empty()));
        let mut short = proof.clone();
        short.l.pop();
        short.r.pop();
        assert!(!BulletproofRangeProof::verify(&c, &short));
    }

    #[test]
    fn proof_uses_fresh_randomness() {
        let blind = random_scalar();
        let c = Commitment::commit(77, &blind).unwrap();
        let p1 = BulletproofRangeProof::prove(77, &blind, &c).unwrap();
        let p2 = BulletproofRangeProof::prove(77, &blind, &c).unwrap();
        assert_ne!(p1, p2);
        assert!(BulletproofRangeProof::verify(&c, &p1));
        assert!(BulletproofRangeProof::verify(&c, &p2));
    }
}
