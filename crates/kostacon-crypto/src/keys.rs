//! Addresses, subaddresses and key helpers (v0.3.0; derivation domains `/v2`).
//!
//! ## Main address
//! An address is a pair of Ristretto public keys `(A, B) = (aG, bG)`:
//! * `A` is the public view key (ECDH recognition without spending);
//! * `B` is the public spend key (added into every one-time output key).
//!
//! Text form: `kst1` + hex(A) + hex(B).
//!
//! ## Monero-style subaddresses
//! For `(major, minor) != (0, 0)` the deterministic subaddress scalar is
//! `m = Hs("KoStacon/subaddress/v2" || a || major || minor)`, the subaddress
//! spend key is `D = B + mG` (secret `d = b + m`), and the subaddress view key
//! is `C = aD`. Sender output derivation uses `D` as the spend key and the
//! master view key `A` for the shared secret (the subaddress tuple carries `A`
//! alongside `(C, D)` so a sender can compute `rA` for any subaddress).
//!
//! Text form: `ksub1` + hex(C) + hex(D) + hex(A). The separate prefix keeps
//! main and subaddress strings distinguishable, exactly like Monero's separate
//! address prefixes; the extra `A` field is a KoStacon extension needed
//! because a transaction carries one shared `tx_pub_key = rG` for all outputs.
//!
//! View-key-only scanning works for both forms: the recipient computes
//! `shared = aR`, checks `P == Hs(shared || i)G + spend_pub`, and decrypts the
//! amount without ever learning the spend secret. Spending a subaddress output
//! needs `d = b + m`.

use crate::error::CryptoError;
use crate::hash::{
    compress_point, decompress_non_identity, generator_g, hash_to_scalar, hex_decode_32,
    hex_encode, scalar_to_bytes,
};
use curve25519_dalek::scalar::Scalar;
use serde::{Deserialize, Serialize};

pub const ADDRESS_PREFIX: &str = "kst1";
pub const SUBADDRESS_PREFIX: &str = "ksub1";
pub const SUBADDRESS_DOMAIN: &str = "KoStacon/subaddress/v2";

/// Two public keys. For a subaddress `view_pub = C = aD`, `spend_pub = D`, and
/// `base_view_pub = Some(A)` (the master view public key used for ECDH).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Address {
    /// Compressed Ristretto public view key: `A` (main) or `C = aD` (sub).
    pub view_pub: [u8; 32],
    /// Compressed Ristretto public spend key: `B` (main) or `D = B + mG` (sub).
    pub spend_pub: [u8; 32],
    /// Master view public key `A` carried by subaddresses for shared-secret
    /// derivation. `None` for main addresses.
    #[serde(default)]
    pub base_view_pub: Option<[u8; 32]>,
}

/// Effective subaddress keys: address plus the subaddress spend secret `d`.
#[derive(Clone, Debug)]
pub struct Subaddress {
    pub address: Address,
    pub spend_secret: Scalar,
    pub major: u32,
    pub minor: u32,
}

impl Address {
    pub fn from_secret(view_secret: &Scalar, spend_secret: &Scalar) -> Self {
        let g = generator_g();
        Self {
            view_pub: compress_point(&(view_secret * g)),
            spend_pub: compress_point(&(spend_secret * g)),
            base_view_pub: None,
        }
    }

    pub fn is_subaddress(&self) -> bool {
        self.base_view_pub.is_some()
    }

    /// Public key used as the ECDH base for `shared = r * ecdh_view_pub()`.
    pub fn ecdh_view_pub(&self) -> &[u8; 32] {
        self.base_view_pub.as_ref().unwrap_or(&self.view_pub)
    }

    /// Validate that all present keys are canonical, non-identity points.
    pub fn validate(&self) -> Result<(), CryptoError> {
        decompress_non_identity(&self.view_pub)?;
        decompress_non_identity(&self.spend_pub)?;
        if let Some(a) = &self.base_view_pub {
            decompress_non_identity(a)?;
        }
        Ok(())
    }

    /// Derive the deterministic subaddress at `(major, minor)`.
    /// `(0, 0)` returns the main address.
    pub fn subaddress(
        view_secret: &Scalar,
        spend_secret: &Scalar,
        major: u32,
        minor: u32,
    ) -> Subaddress {
        let g = generator_g();
        if major == 0 && minor == 0 {
            return Subaddress {
                address: Address::from_secret(view_secret, spend_secret),
                spend_secret: *spend_secret,
                major,
                minor,
            };
        }
        let m = subaddress_scalar(view_secret, major, minor);
        let d = spend_secret + m;
        let d_point = d * g;
        let c_point = view_secret * d_point;
        let a_point = view_secret * g;
        Subaddress {
            address: Address {
                view_pub: compress_point(&c_point),
                spend_pub: compress_point(&d_point),
                base_view_pub: Some(compress_point(&a_point)),
            },
            spend_secret: d,
            major,
            minor,
        }
    }

    pub fn encode(&self) -> String {
        match &self.base_view_pub {
            None => format!(
                "{}{}{}",
                ADDRESS_PREFIX,
                hex_encode(&self.view_pub),
                hex_encode(&self.spend_pub)
            ),
            Some(a) => format!(
                "{}{}{}{}",
                SUBADDRESS_PREFIX,
                hex_encode(&self.view_pub),
                hex_encode(&self.spend_pub),
                hex_encode(a)
            ),
        }
    }

    pub fn decode(s: &str) -> Result<Self, CryptoError> {
        if let Some(rest) = s.strip_prefix(SUBADDRESS_PREFIX) {
            if rest.len() != 192 {
                return Err(CryptoError::InvalidAddress(
                    "expected 192 hex characters after ksub1".into(),
                ));
            }
            let view_pub = hex_decode_32(&rest[..64])
                .map_err(|_| CryptoError::InvalidAddress("bad subaddress view key hex".into()))?;
            let spend_pub = hex_decode_32(&rest[64..128])
                .map_err(|_| CryptoError::InvalidAddress("bad subaddress spend key hex".into()))?;
            let base = hex_decode_32(&rest[128..]).map_err(|_| {
                CryptoError::InvalidAddress("bad subaddress base view key hex".into())
            })?;
            let addr = Self {
                view_pub,
                spend_pub,
                base_view_pub: Some(base),
            };
            addr.validate()?;
            return Ok(addr);
        }
        let rest = s
            .strip_prefix(ADDRESS_PREFIX)
            .ok_or_else(|| CryptoError::InvalidAddress("missing kst1/ksub1 prefix".into()))?;
        if rest.len() != 128 {
            return Err(CryptoError::InvalidAddress(
                "expected 128 hex characters after kst1".into(),
            ));
        }
        let view_pub = hex_decode_32(&rest[..64])
            .map_err(|_| CryptoError::InvalidAddress("bad view key hex".into()))?;
        let spend_pub = hex_decode_32(&rest[64..])
            .map_err(|_| CryptoError::InvalidAddress("bad spend key hex".into()))?;
        let addr = Self {
            view_pub,
            spend_pub,
            base_view_pub: None,
        };
        addr.validate()?;
        Ok(addr)
    }
}

/// `m = Hs("KoStacon/subaddress/v2" || a || major || minor)`.
pub fn subaddress_scalar(view_secret: &Scalar, major: u32, minor: u32) -> Scalar {
    let a = scalar_to_bytes(view_secret);
    let major = major.to_le_bytes();
    let minor = minor.to_le_bytes();
    hash_to_scalar(SUBADDRESS_DOMAIN, &[&a, &major, &minor])
}

impl std::fmt::Display for Address {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.encode())
    }
}

impl std::str::FromStr for Address {
    type Err = CryptoError;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Self::decode(s)
    }
}

/// Encoded secret scalar helper used by wallet files and RPC inputs.
pub fn encode_secret(s: &Scalar) -> String {
    hex_encode(&scalar_to_bytes(s))
}

pub fn decode_secret(s: &str) -> Result<Scalar, CryptoError> {
    let bytes = hex_decode_32(s)?;
    crate::hash::scalar_from_canonical(&bytes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hash::random_scalar;

    #[test]
    fn address_roundtrip_and_rejects_garbage() {
        let a = random_scalar();
        let b = random_scalar();
        let addr = Address::from_secret(&a, &b);
        let text = addr.encode();
        assert!(text.starts_with("kst1"));
        assert_eq!(Address::decode(&text).unwrap(), addr);
        assert!(!addr.is_subaddress());
        assert!(Address::decode("kst1deadbeef").is_err());
        assert!(Address::decode(&format!("kst1{}", "00".repeat(64))).is_err());
    }

    #[test]
    fn subaddress_roundtrip_and_distinct_from_main() {
        let a = random_scalar();
        let b = random_scalar();
        let main = Address::from_secret(&a, &b);
        let sub = Address::subaddress(&a, &b, 0, 1);
        assert!(sub.address.is_subaddress());
        let text = sub.address.encode();
        assert!(text.starts_with("ksub1"));
        assert_eq!(Address::decode(&text).unwrap(), sub.address);
        assert_ne!(sub.address, main);
        // Deterministic: same (a, b, major, minor) gives the same keys.
        assert_eq!(Address::subaddress(&a, &b, 0, 1).address, sub.address);
        // Spend secret d = b + m satisfies dG = D.
        assert_eq!(
            compress_point(&(sub.spend_secret * generator_g())),
            sub.address.spend_pub
        );
        // C = aD by construction.
        let d_point = decompress_non_identity(&sub.address.spend_pub).unwrap();
        assert_eq!(compress_point(&(a * d_point)), sub.address.view_pub);
        // (0, 0) is the main address.
        assert_eq!(Address::subaddress(&a, &b, 0, 0).address, main);
    }
}
