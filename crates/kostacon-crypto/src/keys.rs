//! Addresses and key helpers.
//!
//! An address is a pair of Ristretto public keys `(A, B) = (aG, bG)`:
//! * `A` is the public view key. It lets a wallet recognize incoming outputs
//!   (via ECDH with the transaction public key) without being able to spend.
//! * `B` is the public spend key. It is added into every one-time output key,
//!   so only the holder of `b` (together with the view key) can derive the
//!   one-time spend secret.
//!
//! Text form: `kst1` + hex(A) + hex(B). This is a v0.1.0 encoding; a checksummed
//! base58 format can be introduced without changing consensus because addresses
//! never appear on chain (only one-time stealth keys do).

use crate::error::CryptoError;
use crate::hash::{
    compress_point, decompress_non_identity, hex_decode_32, hex_encode, scalar_to_bytes,
};
use curve25519_dalek::scalar::Scalar;
use serde::{Deserialize, Serialize};

pub const ADDRESS_PREFIX: &str = "kst1";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Address {
    /// Compressed Ristretto public view key A = aG.
    pub view_pub: [u8; 32],
    /// Compressed Ristretto public spend key B = bG.
    pub spend_pub: [u8; 32],
}

impl Address {
    pub fn from_secret(view_secret: &Scalar, spend_secret: &Scalar) -> Self {
        let view_pub = compress_point(&(view_secret * crate::hash::generator_g()));
        let spend_pub = compress_point(&(spend_secret * crate::hash::generator_g()));
        Self { view_pub, spend_pub }
    }

    /// Validate that both keys are canonical, non-identity Ristretto points.
    pub fn validate(&self) -> Result<(), CryptoError> {
        decompress_non_identity(&self.view_pub)?;
        decompress_non_identity(&self.spend_pub)?;
        Ok(())
    }

    pub fn encode(&self) -> String {
        format!(
            "{}{}{}",
            ADDRESS_PREFIX,
            hex_encode(&self.view_pub),
            hex_encode(&self.spend_pub)
        )
    }

    pub fn decode(s: &str) -> Result<Self, CryptoError> {
        let rest = s
            .strip_prefix(ADDRESS_PREFIX)
            .ok_or_else(|| CryptoError::InvalidAddress("missing kst1 prefix".into()))?;
        if rest.len() != 128 {
            return Err(CryptoError::InvalidAddress(
                "expected 128 hex characters after kst1".into(),
            ));
        }
        let view_pub = hex_decode_32(&rest[..64])
            .map_err(|_| CryptoError::InvalidAddress("bad view key hex".into()))?;
        let spend_pub = hex_decode_32(&rest[64..])
            .map_err(|_| CryptoError::InvalidAddress("bad spend key hex".into()))?;
        let addr = Self { view_pub, spend_pub };
        addr.validate()?;
        Ok(addr)
    }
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
        assert!(Address::decode("kst1deadbeef").is_err());
        assert!(Address::decode(&format!("kst1{}", "00".repeat(64))).is_err());
    }
}
