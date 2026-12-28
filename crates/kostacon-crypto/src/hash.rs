//! Domain-separated hashing helpers.
//!
//! Every hash in KoStacon is domain separated and every variable-length input is
//! length-prefixed. This avoids the classic "hash(a || b)" collision where two
//! different field splits produce the same preimage.
//!
//! * `hash_to_scalar` maps to the Ristretto255 scalar field (mod l) using SHA-512.
//! * `hash_to_point` maps 64 uniform bytes to a Ristretto point with the
//!   `from_uniform_bytes` one-way map from the Ristretto RFC.
//! * `generator_h()` returns the second Pedersen generator `H`. Its discrete
//!   logarithm with respect to `G` is unknown because it is derived by hashing.

use crate::error::CryptoError;
use curve25519_dalek::constants::RISTRETTO_BASEPOINT_POINT;
use curve25519_dalek::ristretto::{CompressedRistretto, RistrettoPoint};
use curve25519_dalek::scalar::Scalar;
use curve25519_dalek::traits::Identity;
use rand::rngs::OsRng;
use rand::RngCore;
use sha2::{Digest, Sha256, Sha512};
use std::sync::OnceLock;

/// First Pedersen generator: the Ristretto255 basepoint `G`.
pub fn generator_g() -> RistrettoPoint {
    RISTRETTO_BASEPOINT_POINT
}

/// Second Pedersen generator `H` with unknown discrete log base `G`.
///
/// Generated as `from_uniform_bytes(SHA-512("KoStacon/generator/H/v1"))`, so no
/// party knows `h` such that `H = h G`.
pub fn generator_h() -> RistrettoPoint {
    static H: OnceLock<RistrettoPoint> = OnceLock::new();
    *H.get_or_init(|| {
        let p = hash_to_point("KoStacon/generator/H/v1", &[]);
        debug_assert!(p != RistrettoPoint::identity());
        p
    })
}

fn absorb<D: Digest>(h: &mut D, data: &[u8]) {
    h.update((data.len() as u64).to_be_bytes());
    h.update(data);
}

fn hash512(domain: &str, parts: &[&[u8]]) -> [u8; 64] {
    let mut h = Sha512::new();
    absorb(&mut h, domain.as_bytes());
    for p in parts {
        absorb(&mut h, p);
    }
    let out = h.finalize();
    let mut bytes = [0u8; 64];
    bytes.copy_from_slice(&out);
    bytes
}

/// SHA-256 with KoStacon length-prefix framing. Used for PoW, txids, block hashes.
pub fn hash256(domain: &str, parts: &[&[u8]]) -> [u8; 32] {
    let mut h = Sha256::new();
    absorb(&mut h, domain.as_bytes());
    for p in parts {
        absorb(&mut h, p);
    }
    let out = h.finalize();
    let mut bytes = [0u8; 32];
    bytes.copy_from_slice(&out);
    bytes
}

/// Hash to a Ristretto scalar (mod l) with a 512-bit uniform preimage.
pub fn hash_to_scalar(domain: &str, parts: &[&[u8]]) -> Scalar {
    let bytes = hash512(domain, parts);
    Scalar::from_bytes_mod_order_wide(&bytes)
}

/// Hash to a Ristretto point using the RFC 9496 one-way map.
pub fn hash_to_point(domain: &str, parts: &[&[u8]]) -> RistrettoPoint {
    let bytes = hash512(domain, parts);
    RistrettoPoint::from_uniform_bytes(&bytes)
}

/// Uniform 512-bit hash used as encryption keystream material.
pub fn hash64(domain: &str, parts: &[&[u8]]) -> [u8; 64] {
    hash512(domain, parts)
}

/// Aggregate hash for a single byte string (merkle leaves / internal nodes).
pub fn digest_concat(domain: &str, data: &[u8]) -> [u8; 32] {
    hash256(domain, &[data])
}

pub fn compress_point(p: &RistrettoPoint) -> [u8; 32] {
    p.compress().to_bytes()
}

/// Decode a compressed Ristretto point. The identity is a valid group element
/// here; callers that require a non-identity element check it explicitly.
pub fn decompress_point(bytes: &[u8; 32]) -> Result<RistrettoPoint, CryptoError> {
    CompressedRistretto(*bytes)
        .decompress()
        .ok_or(CryptoError::InvalidPoint)
}

/// Decode a point and reject the identity.
pub fn decompress_non_identity(bytes: &[u8; 32]) -> Result<RistrettoPoint, CryptoError> {
    let p = decompress_point(bytes)?;
    if p == RistrettoPoint::identity() {
        return Err(CryptoError::IdentityPoint);
    }
    Ok(p)
}

/// Canonical scalar decoding: rejects non-canonical encodings (>= l).
pub fn scalar_from_canonical(bytes: &[u8; 32]) -> Result<Scalar, CryptoError> {
    Option::<Scalar>::from(Scalar::from_canonical_bytes(*bytes)).ok_or(CryptoError::InvalidScalar)
}

pub fn scalar_to_bytes(s: &Scalar) -> [u8; 32] {
    s.to_bytes()
}

/// Cryptographically secure random scalar in `[1, l-1]`.
pub fn random_scalar() -> Scalar {
    let mut rng = OsRng;
    random_nonzero_scalar(&mut rng)
}

/// Random non-zero scalar from an arbitrary RNG (used by deterministic tests/genesis tool).
pub fn random_nonzero_scalar<R: RngCore>(rng: &mut R) -> Scalar {
    loop {
        let mut buf = [0u8; 64];
        rng.fill_bytes(&mut buf);
        let s = Scalar::from_bytes_mod_order_wide(&buf);
        if s != Scalar::ZERO {
            return s;
        }
    }
}

pub fn random_bytes<const N: usize>() -> [u8; N] {
    let mut out = [0u8; N];
    OsRng.fill_bytes(&mut out);
    out
}

/// Lower-case hexadecimal encoding (no external dependency).
pub fn hex_encode(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        out.push(HEX[(b >> 4) as usize] as char);
        out.push(HEX[(b & 0x0f) as usize] as char);
    }
    out
}

pub fn hex_decode(s: &str) -> Result<Vec<u8>, CryptoError> {
    if !s.len().is_multiple_of(2) {
        return Err(CryptoError::InvalidEncoding("odd hex length".into()));
    }
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(s.len() / 2);
    let nib = |c: u8| -> Option<u8> {
        match c {
            b'0'..=b'9' => Some(c - b'0'),
            b'a'..=b'f' => Some(c - b'a' + 10),
            b'A'..=b'F' => Some(c - b'A' + 10),
            _ => None,
        }
    };
    for chunk in bytes.as_chunks::<2>().0 {
        let hi =
            nib(chunk[0]).ok_or_else(|| CryptoError::InvalidEncoding("bad hex digit".into()))?;
        let lo =
            nib(chunk[1]).ok_or_else(|| CryptoError::InvalidEncoding("bad hex digit".into()))?;
        out.push((hi << 4) | lo);
    }
    Ok(out)
}

pub fn hex_decode_32(s: &str) -> Result<[u8; 32], CryptoError> {
    let v = hex_decode(s)?;
    if v.len() != 32 {
        return Err(CryptoError::InvalidEncoding(format!(
            "expected 32 bytes, got {}",
            v.len()
        )));
    }
    let mut out = [0u8; 32];
    out.copy_from_slice(&v);
    Ok(out)
}
