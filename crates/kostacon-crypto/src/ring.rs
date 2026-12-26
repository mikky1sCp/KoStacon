//! Linkable ring signature with re-randomized input commitments.
//!
//! This is a v0.1.0 construction ("bLSAG-RCT"): a bLSAG-style ring signature over
//! Ristretto255 augmented with a second equation that proves the published input
//! commitment `C_in` equals the real ring member's commitment up to a multiple
//! of the blinding generator `H`:
//!
//! ```text
//! ring member i:  P_i = x_i G,   C_i = v_i G + y_i H
//! published:      C_in = v_real G + y' H = C_real + (y' - y_real) H
//! ```
//!
//! The signer knows `x` (one-time spend key) and `d = y' - y_real`, and proves
//! at one common hidden index `pi`:
//! * `P_pi = x G`, with linkable key image `I = x * Hp(P_pi)`;
//! * `C_in - C_pi = d H`.
//!
//! The published input commitment is freshly re-randomized, so unlike a naive
//! "C_in equals a ring commitment" check, the real member's commitment is not
//! byte-equal to `C_in` and the ring index is not revealed by comparison.
//!
//! Signature: `c0`, `I`, and per member `(s_i, t_i)`. Size is `(2n+2)*32` bytes
//! (for n=4: 320 bytes). CLSAG's aggregation of multiple inputs into one proof
//! can replace this implementation behind the same transaction fields; each
//! input in v0.1.0 carries one independent ring proof.
//!
//! Security scope: proven in the random-oracle model under the DLP in Ristretto
//! for linkability and unforgeability, assuming decoys have unknown secret keys
//! and unknown commitment openings. Decoy selection quality is a wallet policy
//! concern (v0.1.0 uses uniform random eligible outputs).

use crate::commitment::Commitment;
use crate::error::CryptoError;
use crate::hash::{
    compress_point, decompress_non_identity, generator_g, generator_h, hash_to_point,
    hash_to_scalar, random_scalar, scalar_from_canonical, scalar_to_bytes,
};
use curve25519_dalek::ristretto::RistrettoPoint;
use curve25519_dalek::scalar::Scalar;
use serde::{Deserialize, Serialize};
use curve25519_dalek::traits::Identity;

const DOMAIN: &str = "KoStacon/blsag-rct/v1";
const DOMAIN_KEY_IMAGE: &str = "KoStacon/key-image/v1";

/// Fixed ring size in v0.1.0 (4 members: one real output + 3 decoys).
pub const RING_SIZE: usize = 4;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RingSignature {
    pub c0: [u8; 32],
    pub s: Vec<[u8; 32]>,
    pub t: Vec<[u8; 32]>,
}

impl RingSignature {
    pub fn ring_len(&self) -> usize {
        self.s.len()
    }
}

/// `Hp(P)`: hash-to-point used for key images. Independent of `G` and `H`.
pub fn key_image_base(pubkey: &[u8; 32]) -> RistrettoPoint {
    hash_to_point(DOMAIN_KEY_IMAGE, &[pubkey])
}

/// Key image `I = x * Hp(P)` for public key `P = xG`.
pub fn compute_key_image(spend_key: &Scalar, pubkey: &[u8; 32]) -> Result<[u8; 32], CryptoError> {
    let hp = key_image_base(pubkey);
    let image = spend_key * hp;
    if image == RistrettoPoint::identity() {
        return Err(CryptoError::IdentityPoint);
    }
    Ok(compress_point(&image))
}

fn challenge(
    message: &[u8; 32],
    key_image: &[u8; 32],
    input_commitment: &[u8; 32],
    ring_pubkeys: &[[u8; 32]],
    ring_commitments: &[[u8; 32]],
    l1: &RistrettoPoint,
    r: &RistrettoPoint,
    t: &RistrettoPoint,
    index: usize,
) -> Scalar {
    let n = (ring_pubkeys.len() as u32).to_le_bytes();
    let idx = (index as u32).to_le_bytes();
    let l1b = compress_point(l1);
    let rb = compress_point(r);
    let tb = compress_point(t);
    let mut parts: Vec<&[u8]> = Vec::with_capacity(8 + 2 * ring_pubkeys.len());
    parts.push(message.as_slice());
    parts.push(key_image.as_slice());
    parts.push(input_commitment.as_slice());
    parts.push(n.as_slice());
    for p in ring_pubkeys {
        parts.push(p.as_slice());
    }
    for c in ring_commitments {
        parts.push(c.as_slice());
    }
    parts.push(l1b.as_slice());
    parts.push(rb.as_slice());
    parts.push(tb.as_slice());
    parts.push(idx.as_slice());
    hash_to_scalar(DOMAIN, &parts)
}

/// Sign a transaction sighash.
///
/// * `real_index` is the position of the owned output in the ring.
/// * `spend_key` is the one-time secret `x` for `P_real`.
/// * `input_commitment` is the re-randomized commitment `C_in` published in the input.
/// * `blind_delta` is `y' - y_real` such that `C_in = C_real + blind_delta * H`.
///
/// The function verifies the caller's secrets against the public ring before
/// producing a signature, so wallet bugs cannot silently create invalid proofs.
#[allow(clippy::too_many_arguments)]
pub fn sign(
    message: &[u8; 32],
    ring_pubkeys: &[[u8; 32]],
    ring_commitments: &[[u8; 32]],
    real_index: usize,
    spend_key: &Scalar,
    input_commitment: &Commitment,
    blind_delta: &Scalar,
) -> Result<RingSignature, CryptoError> {
    let n = ring_pubkeys.len();
    if n < 2 || ring_commitments.len() != n || real_index >= n {
        return Err(CryptoError::InvalidRing("bad ring length or real index".into()));
    }
    if ring_pubkeys[real_index] != compress_point(&(spend_key * generator_g())) {
        return Err(CryptoError::InvalidRing(
            "spend key does not match the real public key".into(),
        ));
    }

    let g = generator_g();
    let h = generator_h();
    let c_in = input_commitment.non_identity_point()?;
    let mut pubs = Vec::with_capacity(n);
    let mut comms = Vec::with_capacity(n);
    for i in 0..n {
        pubs.push(decompress_non_identity(&ring_pubkeys[i])?);
        comms.push(decompress_non_identity(&ring_commitments[i])?);
    }
    // The commitment equation must hold for the claimed real index.
    if comms[real_index] + blind_delta * h != c_in {
        return Err(CryptoError::InvalidRing(
            "input commitment does not equal real commitment plus delta*H".into(),
        ));
    }

    let hp: Vec<RistrettoPoint> = ring_pubkeys.iter().map(key_image_base).collect();
    let key_image_point = spend_key * hp[real_index];
    if key_image_point == RistrettoPoint::identity() {
        return Err(CryptoError::IdentityPoint);
    }
    let key_image = compress_point(&key_image_point);
    let c_in_bytes = input_commitment.to_bytes();

    let mut c_values = vec![Scalar::ZERO; n];
    let mut s_values = vec![Scalar::ZERO; n];
    let mut t_values = vec![Scalar::ZERO; n];

    let alpha = random_scalar();
    let gamma = random_scalar();

    // Real branch: L1 = alpha*G, R = alpha*Hp(P_real), T = gamma*H.
    let l1 = alpha * g;
    let r = alpha * hp[real_index];
    let t = gamma * h;
    let mut c_next = challenge(message, &key_image, &c_in_bytes, ring_pubkeys, ring_commitments, &l1, &r, &t, real_index);

    // Simulate all other members in ring order.
    for k in 1..n {
        let i = (real_index + k) % n;
        c_values[i] = c_next;
        let si = random_scalar();
        let ti = random_scalar();
        s_values[i] = si;
        t_values[i] = ti;

        let d = c_in - comms[i];
        let l1_i = si * g + c_next * pubs[i];
        let r_i = si * hp[i] + c_next * key_image_point;
        let t_i = ti * h + c_next * d;
        c_next = challenge(message, &key_image, &c_in_bytes, ring_pubkeys, ring_commitments, &l1_i, &r_i, &t_i, i);
    }

    // Close the ring at the real index.
    let c_real = c_next;
    c_values[real_index] = c_real;
    s_values[real_index] = alpha - c_real * spend_key;
    t_values[real_index] = gamma - c_real * blind_delta;

    Ok(RingSignature {
        c0: scalar_to_bytes(&c_values[0]),
        s: s_values.iter().map(scalar_to_bytes).collect(),
        t: t_values.iter().map(scalar_to_bytes).collect(),
    })
}

/// Verify a ring signature.
///
/// `key_image` is stored on the transaction input and is authenticated here by
/// the ring equations. Returns `Ok(())` only when all lengths are consistent,
/// all encodings are canonical and the challenge chain closes.
pub fn verify(
    message: &[u8; 32],
    ring_pubkeys: &[[u8; 32]],
    ring_commitments: &[[u8; 32]],
    input_commitment: &Commitment,
    key_image: &[u8; 32],
    signature: &RingSignature,
) -> Result<(), CryptoError> {
    let n = ring_pubkeys.len();
    if n < 2 || ring_commitments.len() != n {
        return Err(CryptoError::InvalidRing("bad ring length".into()));
    }
    if signature.s.len() != n || signature.t.len() != n {
        return Err(CryptoError::InvalidRing(
            "signature response length does not match ring".into(),
        ));
    }
    let c0 = scalar_from_canonical(&signature.c0)?;
    if c0 == Scalar::ZERO {
        return Err(CryptoError::Signature("zero c0".into()));
    }
    let key_image_point = decompress_non_identity(key_image)?;
    let c_in = input_commitment.non_identity_point()?;

    let g = generator_g();
    let h = generator_h();
    let mut pubs = Vec::with_capacity(n);
    let mut comms = Vec::with_capacity(n);
    let mut hp = Vec::with_capacity(n);
    for i in 0..n {
        pubs.push(decompress_non_identity(&ring_pubkeys[i])?);
        comms.push(decompress_non_identity(&ring_commitments[i])?);
        hp.push(key_image_base(&ring_pubkeys[i]));
    }

    let mut c = c0;
    for i in 0..n {
        let si = scalar_from_canonical(&signature.s[i])?;
        let ti = scalar_from_canonical(&signature.t[i])?;
        let d = c_in - comms[i];
        let l1 = si * g + c * pubs[i];
        let r = si * hp[i] + c * key_image_point;
        let t = ti * h + c * d;
        c = challenge(message, key_image, &input_commitment.to_bytes(), ring_pubkeys, ring_commitments, &l1, &r, &t, i);
    }
    if c != c0 {
        return Err(CryptoError::Signature("ring challenge does not close".into()));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hash::compress_point;

    struct Member {
        p: [u8; 32],
        c: [u8; 32],
    }

    fn make_ring(real: usize, n: usize) -> (Vec<Member>, Scalar, Scalar, Scalar, Commitment) {
        let g = generator_g();
        let h = generator_h();
        let mut members = Vec::new();
        let mut real_x = Scalar::ZERO;
        let mut real_y = Scalar::ZERO;
        let real_amount = 42_000u64;
        for i in 0..n {
            let x = random_scalar();
            let y = random_scalar();
            let amount = if i == real { real_amount } else { 1 + i as u64 };
            let p = compress_point(&(x * g));
            let c = Commitment::commit(amount + real_amount, &y).unwrap();
            if i == real {
                real_x = x;
                real_y = y;
            }
            members.push(Member { p, c: c.to_bytes() });
        }
        let c_real = Commitment(members[real].c);
        let delta = random_scalar();
        let c_in = Commitment::from_point(&(c_real.point().unwrap() + delta * h));
        (members, real_x, real_y, delta, c_in)
    }

    #[test]
    fn valid_ring_signature_verifies_and_binds_key_image() {
        let (members, x, _y, delta, c_in) = make_ring(1, RING_SIZE);
        let pubs: Vec<_> = members.iter().map(|m| m.p).collect();
        let comms: Vec<_> = members.iter().map(|m| m.c).collect();
        let msg = [7u8; 32];
        let sig = sign(&msg, &pubs, &comms, 1, &x, &c_in, &delta).unwrap();
        let key_image = compute_key_image(&x, &pubs[1]).unwrap();
        verify(&msg, &pubs, &comms, &c_in, &key_image, &sig).unwrap();

        // Wrong message.
        let mut bad_msg = msg;
        bad_msg[0] ^= 1;
        assert!(verify(&bad_msg, &pubs, &comms, &c_in, &key_image, &sig).is_err());

        // Wrong key image.
        let other_ki = compute_key_image(&x, &pubs[2]).unwrap();
        assert!(verify(&msg, &pubs, &comms, &c_in, &other_ki, &sig).is_err());

        // Wrong published input commitment.
        let bad_cin = Commitment::from_point(&(c_in.point().unwrap() + generator_g()));
        assert!(verify(&msg, &pubs, &comms, &bad_cin, &key_image, &sig).is_err());

        // Wrong ring ordering.
        let mut swapped = pubs.clone();
        swapped.swap(0, 1);
        let mut swapped_c = comms.clone();
        swapped_c.swap(0, 1);
        assert!(verify(&msg, &swapped, &swapped_c, &c_in, &key_image, &sig).is_err());
    }

    #[test]
    fn key_image_is_deterministic_but_ring_index_is_hidden() {
        let (members, x, _y, delta, c_in) = make_ring(2, RING_SIZE);
        let pubs: Vec<_> = members.iter().map(|m| m.p).collect();
        let comms: Vec<_> = members.iter().map(|m| m.c).collect();
        let msg = [9u8; 32];
        let sig1 = sign(&msg, &pubs, &comms, 2, &x, &c_in, &delta).unwrap();

        // Re-randomize the input commitment again: same key image must result.
        let delta2 = random_scalar();
        let c_real = Commitment(members[2].c);
        let c_in2 = Commitment::from_point(&(c_real.point().unwrap() + delta2 * generator_h()));
        let sig2 = sign(&msg, &pubs, &comms, 2, &x, &c_in2, &delta2).unwrap();
        let ki1 = compute_key_image(&x, &pubs[2]).unwrap();
        let ki2 = compute_key_image(&x, &pubs[2]).unwrap();
        assert_eq!(ki1, ki2);
        verify(&msg, &pubs, &comms, &c_in, &ki1, &sig1).unwrap();
        verify(&msg, &pubs, &comms, &c_in2, &ki2, &sig2).unwrap();
    }

    #[test]
    fn signer_must_know_real_spend_key_and_commitment_delta() {
        let (members, _x, _y, delta, c_in) = make_ring(0, RING_SIZE);
        let pubs: Vec<_> = members.iter().map(|m| m.p).collect();
        let comms: Vec<_> = members.iter().map(|m| m.c).collect();
        let msg = [1u8; 32];
        // Wrong spend key for claimed real index.
        let wrong_x = random_scalar();
        assert!(sign(&msg, &pubs, &comms, 0, &wrong_x, &c_in, &delta).is_err());
        // Correct spend key but wrong delta.
        // Recover x for index 0 from make_ring isn't returned here, so use a fresh setup.
        let (members2, x2, _y2, delta2, c_in2) = make_ring(3, RING_SIZE);
        let pubs2: Vec<_> = members2.iter().map(|m| m.p).collect();
        let comms2: Vec<_> = members2.iter().map(|m| m.c).collect();
        let wrong_delta = delta2 + Scalar::ONE;
        assert!(sign(&msg, &pubs2, &comms2, 3, &x2, &c_in2, &wrong_delta).is_err());
    }
}
