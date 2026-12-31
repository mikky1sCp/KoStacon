//! CLSAG linkable ring signatures (v0.3.0; primitive domains `/v2`).
//!
//! Implements the Compact Linkable Spontaneous Anonymous Group signature of
//! Goodell, Noether, RandomRun and Blue (IACR ePrint 2019/654), following the
//! Monero reference equations, over Ristretto255 with KoStacon domain tags.
//!
//! ## Relation proved
//! Ring members are one-time output keys `P_i = x_i G` with Pedersen
//! commitments `C_i = v_i H + y_i G` (value on `H`, blinding
//! on `G`). The input publishes a re-randomized commitment
//! `C_in = C_real + z_in G` (the wallet calls `z_in` [`sign`]'s
//! `commitment_delta`) and key image `I = x Hp(P)`. The signer proves knowledge
//! of `(x, -z_in)` with a single aggregated challenge per ring member:
//!
//! ```text
//! mu_P = Hs("KoStacon/clsag/agg-p/v2" || P[] || C[] || I || D || C_in)
//! mu_C = Hs("KoStacon/clsag/agg-c/v2" || P[] || C[] || I || D || C_in)
//! D    = (-z_in) Hp(P_real)          (auxiliary key image)
//! L_i  = s_i G + c_i mu_P P_i + c_i mu_C (C_i - C_in)
//! R_i  = s_i Hp(P_i) + c_i mu_P I + c_i mu_C D
//! c_{i+1} = Hs("KoStacon/clsag/round/v2" || message || C_in || P[] || C[] || L_i || R_i)
//! ```
//!
//! At the real index `C_real - C_in = -z_in G`, so `L_real` and `R_real`
//! cancel with `s_real = a - c(mu_P x + mu_C (-z_in))`. At decoys `C_i - C_in`
//! is a point with unknown discrete logarithm. Key images are deterministic in
//! `(x, P)`, so reusing a one-time output is linkable and rejected as a double
//! spend; re-randomizing `C_in` or changing the ring does not change `I`.
//!
//! Signature size is `(n + 2) * 32` bytes (`c1`, `D`, one scalar `s_i` per ring
//! member): 576 bytes for the v0.6.0 default ring of 16 (320 bytes for ring
//! 8), versus ~1 KB for v0.1.0 bLSAG.
//!
//! Ring size policy lives in consensus validation: v0.6.0 accepts
//! [`MIN_RING_SIZE`] (8) through [`MAX_RING_SIZE`] (32) members; the wallet
//! default is [`DEFAULT_RING_SIZE`] (16). This module accepts any ring of
//! 2..=MAX_RING_SIZE so crypto-level tests and future policy changes do not
//! need a new primitive.
//!
//! Security scope: linkability and unforgeability in the random-oracle model
//! under the discrete-log relation between the generators, assuming decoy
//! output keys and commitments have unknown openings. Decoy selection quality
//! is a wallet policy concern.

use crate::commitment::{blind_generator, Commitment};
use crate::error::CryptoError;
use crate::hash::{
    compress_point, decompress_non_identity, hash_to_point, hash_to_scalar, random_scalar,
    scalar_from_canonical, scalar_to_bytes,
};
use curve25519_dalek::ristretto::RistrettoPoint;
use curve25519_dalek::scalar::Scalar;
use curve25519_dalek::traits::Identity;
use serde::{Deserialize, Serialize};

const DOMAIN_AGG_P: &str = "KoStacon/clsag/agg-p/v2";
const DOMAIN_AGG_C: &str = "KoStacon/clsag/agg-c/v2";
const DOMAIN_ROUND: &str = "KoStacon/clsag/round/v2";
const DOMAIN_KEY_IMAGE: &str = "KoStacon/key-image/v2";

/// Consensus minimum ring size (one real output + 7 decoys).
pub const MIN_RING_SIZE: usize = 8;
/// Default ring size used by wallets unless overridden (v0.6.0 raises the
/// default from 8 to 16; the transaction carries the chosen size explicitly
/// through `TxInput::ring.len()`).
pub const DEFAULT_RING_SIZE: usize = 16;
/// Backwards-compatible name for the default ring size.
pub const RING_SIZE: usize = DEFAULT_RING_SIZE;
/// Ring sizes offered by wallets in v0.6.0. Consensus accepts any size in
/// `MIN_RING_SIZE..=MAX_RING_SIZE` so v0.5.0 rings of 8..=16 remain valid and
/// the wallet can offer 8, 16 and 32 without a hard fork.
pub const SUPPORTED_RING_SIZES: [usize; 3] = [8, 16, 32];
/// Upper bound on ring size (DoS / transaction size control). Raised from 16
/// to 32 in v0.6.0.
pub const MAX_RING_SIZE: usize = 32;
/// Alias used by callers that refer to the primitive by name.
pub type ClsagSignature = RingSignature;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RingSignature {
    /// Challenge fed into member 0 by verification.
    pub c1: [u8; 32],
    /// Auxiliary key image `D = z Hp(P_real)`.
    pub d: [u8; 32],
    /// One response scalar per ring member.
    pub s: Vec<[u8; 32]>,
}

impl RingSignature {
    pub fn ring_len(&self) -> usize {
        self.s.len()
    }

    /// Exact wire size in bytes.
    pub fn byte_len(&self) -> usize {
        (self.s.len() + 2) * 32
    }
}

/// `Hp(P)`: independent hash-to-point used for key images.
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

fn aggregation_hashes(
    ring_pubkeys: &[[u8; 32]],
    ring_commitments: &[[u8; 32]],
    key_image: &[u8; 32],
    d: &[u8; 32],
    c_offset: &[u8; 32],
) -> (Scalar, Scalar) {
    let mut parts: Vec<&[u8]> = Vec::with_capacity(4 + 2 * ring_pubkeys.len());
    parts.push(key_image.as_slice());
    parts.push(d.as_slice());
    parts.push(c_offset.as_slice());
    for p in ring_pubkeys {
        parts.push(p.as_slice());
    }
    for c in ring_commitments {
        parts.push(c.as_slice());
    }
    (
        hash_to_scalar(DOMAIN_AGG_P, &parts),
        hash_to_scalar(DOMAIN_AGG_C, &parts),
    )
}

#[allow(clippy::too_many_arguments)]
fn round_challenge(
    message: &[u8; 32],
    c_offset: &[u8; 32],
    ring_pubkeys: &[[u8; 32]],
    ring_commitments: &[[u8; 32]],
    l: &RistrettoPoint,
    r: &RistrettoPoint,
) -> Scalar {
    let lb = compress_point(l);
    let rb = compress_point(r);
    let mut parts: Vec<&[u8]> = Vec::with_capacity(4 + 2 * ring_pubkeys.len());
    parts.push(message.as_slice());
    parts.push(c_offset.as_slice());
    for p in ring_pubkeys {
        parts.push(p.as_slice());
    }
    for c in ring_commitments {
        parts.push(c.as_slice());
    }
    parts.push(lb.as_slice());
    parts.push(rb.as_slice());
    hash_to_scalar(DOMAIN_ROUND, &parts)
}

fn check_ring_size(n: usize) -> Result<(), CryptoError> {
    if !(2..=MAX_RING_SIZE).contains(&n) {
        return Err(CryptoError::InvalidRing(format!(
            "ring size {n} outside 2..={MAX_RING_SIZE}"
        )));
    }
    Ok(())
}

/// Sign a transaction sighash with CLSAG.
///
/// * `ring_pubkeys[i]` and `ring_commitments[i]` are the one-time output key and
///   Pedersen commitment of member `i`.
/// * `real_index` is the real member's position.
/// * `spend_key` is the one-time secret `x` with `P_real = xG`.
/// * `input_commitment` is the published re-randomized input commitment `C_in`.
/// * `commitment_delta` is the scalar `delta` with `C_in = C_real + delta*G`
///   (the wallet's fresh blinding minus the real output's blinding).
///
/// The caller's secrets are checked against the public ring before signing so
/// wallet bugs cannot silently produce invalid proofs.
#[allow(clippy::too_many_arguments)]
pub fn sign(
    message: &[u8; 32],
    ring_pubkeys: &[[u8; 32]],
    ring_commitments: &[[u8; 32]],
    real_index: usize,
    spend_key: &Scalar,
    input_commitment: &Commitment,
    commitment_delta: &Scalar,
) -> Result<RingSignature, CryptoError> {
    let n = ring_pubkeys.len();
    if n != ring_commitments.len() || real_index >= n {
        return Err(CryptoError::InvalidRing(
            "ring length mismatch or real index out of range".into(),
        ));
    }
    check_ring_size(n)?;

    let g = blind_generator();
    if ring_pubkeys[real_index] != compress_point(&(spend_key * g)) {
        return Err(CryptoError::InvalidRing(
            "spend key does not match the real public key".into(),
        ));
    }

    let c_in = input_commitment.non_identity_point()?;
    let c_in_bytes = input_commitment.to_bytes();

    let mut pubs = Vec::with_capacity(n);
    let mut comms = Vec::with_capacity(n);
    let mut hp = Vec::with_capacity(n);
    for i in 0..n {
        pubs.push(decompress_non_identity(&ring_pubkeys[i])?);
        comms.push(decompress_non_identity(&ring_commitments[i])?);
        hp.push(key_image_base(&ring_pubkeys[i]));
    }

    // The published input commitment must differ from the real output
    // commitment by delta*G. Set z = -delta so C_real - C_in = z*G.
    if comms[real_index] + commitment_delta * g != c_in {
        return Err(CryptoError::InvalidRing(
            "input commitment does not equal real commitment + delta*G".into(),
        ));
    }
    let z = -commitment_delta;

    let key_image_point = spend_key * hp[real_index];
    if key_image_point == RistrettoPoint::identity() {
        return Err(CryptoError::IdentityPoint);
    }
    let key_image = compress_point(&key_image_point);
    let d_point = z * hp[real_index];
    if d_point == RistrettoPoint::identity() {
        return Err(CryptoError::IdentityPoint);
    }
    let d_bytes = compress_point(&d_point);

    let (mu_p, mu_c) = aggregation_hashes(
        ring_pubkeys,
        ring_commitments,
        &key_image,
        &d_bytes,
        &c_in_bytes,
    );

    // Real branch commitment: aG, aHp.
    let a = random_scalar();
    let ag = a * g;
    let ah = a * hp[real_index];
    let mut c = round_challenge(
        message,
        &c_in_bytes,
        ring_pubkeys,
        ring_commitments,
        &ag,
        &ah,
    );

    let mut s_values = vec![Scalar::ZERO; n];
    let mut c1 = c;
    let mut i = (real_index + 1) % n;
    if i == 0 {
        c1 = c;
    }

    while i != real_index {
        let si = random_scalar();
        s_values[i] = si;
        let cp = c * mu_p;
        let cc = c * mu_c;
        // L_i = s_i G + c mu_P P_i + c mu_C (C_i - C_in)
        let l = si * g + cp * pubs[i] + cc * (comms[i] - c_in);
        // R_i = s_i Hp(P_i) + c mu_P I + c mu_C D
        let r = si * hp[i] + cp * key_image_point + cc * d_point;
        c = round_challenge(message, &c_in_bytes, ring_pubkeys, ring_commitments, &l, &r);
        i = (i + 1) % n;
        if i == 0 {
            c1 = c;
        }
    }

    // Close the real branch: s_real = a - c (mu_P x + mu_C z).
    s_values[real_index] = a - c * (mu_p * spend_key + mu_c * z);

    Ok(RingSignature {
        c1: scalar_to_bytes(&c1),
        d: d_bytes,
        s: s_values.iter().map(scalar_to_bytes).collect(),
    })
}

/// Verify a CLSAG signature.
///
/// The key image is stored on the transaction input and is authenticated by
/// the aggregation hashes and ring equations. Returns `Ok(())` only when the
/// ring, encodings and response scalars are canonical and the challenge chain
/// closes.
pub fn verify(
    message: &[u8; 32],
    ring_pubkeys: &[[u8; 32]],
    ring_commitments: &[[u8; 32]],
    input_commitment: &Commitment,
    key_image: &[u8; 32],
    signature: &RingSignature,
) -> Result<(), CryptoError> {
    let n = ring_pubkeys.len();
    if n != ring_commitments.len() {
        return Err(CryptoError::InvalidRing("ring length mismatch".into()));
    }
    check_ring_size(n)?;
    if signature.s.len() != n {
        return Err(CryptoError::InvalidRing(
            "signature response length does not match ring".into(),
        ));
    }
    let c1 = scalar_from_canonical(&signature.c1)?;
    let key_image_point = decompress_non_identity(key_image)?;
    let d_point = decompress_non_identity(&signature.d)?;
    let c_in = input_commitment.non_identity_point()?;
    let c_in_bytes = input_commitment.to_bytes();
    let g = blind_generator();

    let mut pubs = Vec::with_capacity(n);
    let mut comms = Vec::with_capacity(n);
    let mut hp = Vec::with_capacity(n);
    let mut s_values = Vec::with_capacity(n);
    for i in 0..n {
        pubs.push(decompress_non_identity(&ring_pubkeys[i])?);
        comms.push(decompress_non_identity(&ring_commitments[i])?);
        hp.push(key_image_base(&ring_pubkeys[i]));
        s_values.push(scalar_from_canonical(&signature.s[i])?);
    }

    let (mu_p, mu_c) = aggregation_hashes(
        ring_pubkeys,
        ring_commitments,
        key_image,
        &signature.d,
        &c_in_bytes,
    );

    let mut c = c1;
    for i in 0..n {
        let cp = c * mu_p;
        let cc = c * mu_c;
        let l = s_values[i] * g + cp * pubs[i] + cc * (comms[i] - c_in);
        let r = s_values[i] * hp[i] + cp * key_image_point + cc * d_point;
        c = round_challenge(message, &c_in_bytes, ring_pubkeys, ring_commitments, &l, &r);
    }
    if c != c1 {
        return Err(CryptoError::Signature(
            "CLSAG challenge does not close".into(),
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commitment::Commitment;
    use crate::hash::compress_point;

    struct Member {
        p: [u8; 32],
        c: [u8; 32],
    }

    fn make_ring(real: usize, n: usize) -> (Vec<Member>, Scalar, Scalar, Scalar, Commitment) {
        let g = blind_generator();
        let mut members = Vec::new();
        let mut real_x = Scalar::ZERO;
        let mut real_y = Scalar::ZERO;
        let real_amount = 42_000u64;
        for i in 0..n {
            let x = random_scalar();
            let y = random_scalar();
            let amount = if i == real { real_amount } else { 1 + i as u64 };
            let c = Commitment::commit(amount, &y).unwrap();
            if i == real {
                real_x = x;
                real_y = y;
            }
            members.push(Member {
                p: compress_point(&(x * g)),
                c: c.to_bytes(),
            });
        }
        let c_real = Commitment(members[real].c);
        let delta = random_scalar();
        // v0.2.0: C_in = C_real + delta*G.
        let c_in = Commitment::from_point(&(c_real.point().unwrap() + delta * g));
        (members, real_x, real_y, delta, c_in)
    }

    #[test]
    fn valid_clsag_verifies_for_default_and_configured_ring_sizes() {
        for n in [MIN_RING_SIZE, 10, 12, MAX_RING_SIZE] {
            let real = n / 2;
            let (members, x, _y, delta, c_in) = make_ring(real, n);
            let pubs: Vec<_> = members.iter().map(|m| m.p).collect();
            let comms: Vec<_> = members.iter().map(|m| m.c).collect();
            let msg = [7u8; 32];
            let sig = sign(&msg, &pubs, &comms, real, &x, &c_in, &delta).unwrap();
            assert_eq!(sig.s.len(), n);
            assert_eq!(sig.byte_len(), (n + 2) * 32);
            let key_image = compute_key_image(&x, &pubs[real]).unwrap();
            verify(&msg, &pubs, &comms, &c_in, &key_image, &sig).unwrap();

            // Wrong message.
            let mut bad_msg = msg;
            bad_msg[0] ^= 1;
            assert!(verify(&bad_msg, &pubs, &comms, &c_in, &key_image, &sig).is_err());

            // Wrong key image.
            let other_ki = compute_key_image(&x, &pubs[(real + 1) % n]).unwrap();
            assert!(verify(&msg, &pubs, &comms, &c_in, &other_ki, &sig).is_err());

            // Wrong published input commitment.
            let bad_cin = Commitment::from_point(&(c_in.point().unwrap() + g_one()));
            assert!(verify(&msg, &pubs, &comms, &bad_cin, &key_image, &sig).is_err());
        }
    }

    fn g_one() -> RistrettoPoint {
        blind_generator()
    }

    #[test]
    fn key_image_is_deterministic_and_rerandomized_input_does_not_change_it() {
        let (members, x, _y, _delta, c_in) = make_ring(2, RING_SIZE);
        let pubs: Vec<_> = members.iter().map(|m| m.p).collect();
        let comms: Vec<_> = members.iter().map(|m| m.c).collect();
        let msg = [9u8; 32];
        let sig1 = sign(&msg, &pubs, &comms, 2, &x, &c_in, &_delta).unwrap();

        let delta2 = random_scalar();
        let c_real = Commitment(members[2].c);
        let c_in2 = Commitment::from_point(&(c_real.point().unwrap() + delta2 * blind_generator()));
        let sig2 = sign(&msg, &pubs, &comms, 2, &x, &c_in2, &delta2).unwrap();
        let ki1 = compute_key_image(&x, &pubs[2]).unwrap();
        let ki2 = compute_key_image(&x, &pubs[2]).unwrap();
        assert_eq!(ki1, ki2);
        verify(&msg, &pubs, &comms, &c_in, &ki1, &sig1).unwrap();
        verify(&msg, &pubs, &comms, &c_in2, &ki2, &sig2).unwrap();
    }

    #[test]
    fn signer_must_know_real_spend_key_and_commitment_delta() {
        let (members, x, _y, delta, c_in) = make_ring(0, RING_SIZE);
        let pubs: Vec<_> = members.iter().map(|m| m.p).collect();
        let comms: Vec<_> = members.iter().map(|m| m.c).collect();
        let msg = [1u8; 32];
        let wrong_x = random_scalar();
        assert!(sign(&msg, &pubs, &comms, 0, &wrong_x, &c_in, &delta).is_err());
        let wrong_delta = delta + Scalar::ONE;
        assert!(sign(&msg, &pubs, &comms, 0, &x, &c_in, &wrong_delta).is_err());
    }

    #[test]
    fn tampering_with_response_or_ring_is_rejected() {
        let (members, x, _y, delta, c_in) = make_ring(5, MIN_RING_SIZE);
        let pubs: Vec<_> = members.iter().map(|m| m.p).collect();
        let comms: Vec<_> = members.iter().map(|m| m.c).collect();
        let msg = [3u8; 32];
        let sig = sign(&msg, &pubs, &comms, 5, &x, &c_in, &delta).unwrap();
        let ki = compute_key_image(&x, &pubs[5]).unwrap();

        let mut bad = sig.clone();
        bad.s[3][0] ^= 1;
        assert!(verify(&msg, &pubs, &comms, &c_in, &ki, &bad).is_err());

        let mut short = sig.clone();
        short.s.pop();
        assert!(verify(&msg, &pubs, &comms, &c_in, &ki, &short).is_err());

        let mut swapped = pubs.clone();
        swapped.swap(0, 1);
        let mut swapped_c = comms.clone();
        swapped_c.swap(0, 1);
        assert!(verify(&msg, &swapped, &swapped_c, &c_in, &ki, &sig).is_err());
    }
}
