//! Stealth addresses and encrypted output amounts.
//!
//! Sender picks ephemeral `r`, publishes `R = rG` once per transaction and
//! derives, for a main address `(A = aG, B = bG)` or subaddress
//! `(C = aD, D = B + mG, base A)` and output index `i`. The shared secret is
//! always `rA` (main and subaddress), the spend key added into `P_i` is `B`
//! for main and `D` for subaddresses:
//!
//! ```text
//! shared_i   = rA = aR                 (ECDH, never published)
//! s_i        = Hs("KoStacon/stealth/v2"  || shared_i || i)
//! P_i        = s_i G + B               (one-time output key, published)
//! spend_i    = s_i + b mod l           (only recipient can compute)
//! blind_i    = Hs("KoStacon/blind/v2"   || shared_i || i)
//! mask_i     = H256("KoStacon/amount/v2" || shared_i || i)[0..8]
//! enc_amount = amount XOR mask_i        (published, 8 bytes)
//! C_i        = amount * H + blind_i * G (published)
//! ```
//!
//! The recipient scans every output with `aR` (view key only) to recognize
//! `P_i` and decrypt the amount; spending additionally requires `b`.
//! The sender can build the range proof because it knows `blind_i`; the
//! recipient can verify the decrypted opening against `C_i`.

use crate::commitment::Commitment;
use crate::error::CryptoError;
use crate::hash::{
    compress_point, decompress_non_identity, generator_g, hash256, hash64, hash_to_scalar,
};
use crate::keys::Address;
use curve25519_dalek::ristretto::RistrettoPoint;
use curve25519_dalek::scalar::Scalar;

#[derive(Clone, Debug)]
pub struct DerivedOutput {
    pub stealth_pub: [u8; 32],
    pub blinding: Scalar,
    pub enc_amount: [u8; 8],
    pub commitment: Commitment,
}

#[derive(Clone, Debug)]
pub struct RecoveredOutput {
    pub amount: u64,
    pub blinding: Scalar,
    /// One-time private spend key `x = s_i + b`; only available when the spend
    /// secret was supplied.
    pub spend_key: Option<Scalar>,
    pub stealth_pub: [u8; 32],
}

fn shared_scalar_bytes(shared: &RistrettoPoint, _index: u32) -> [u8; 32] {
    compress_point(shared)
}

fn idx_bytes(index: u32) -> [u8; 4] {
    index.to_le_bytes()
}

fn amount_mask(shared: &RistrettoPoint, index: u32) -> [u8; 8] {
    let idx = idx_bytes(index);
    let shared_bytes = shared_scalar_bytes(shared, index);
    let h = hash256("KoStacon/amount/v2", &[&shared_bytes, &idx]);
    let mut out = [0u8; 8];
    out.copy_from_slice(&h[..8]);
    out
}

fn xor8(a: &[u8; 8], b: &[u8; 8]) -> [u8; 8] {
    let mut out = [0u8; 8];
    for i in 0..8 {
        out[i] = a[i] ^ b[i];
    }
    out
}

/// Derive the shared secret scalar `s_i` and output blinding from ECDH shared point.
fn derive_from_shared(shared: &RistrettoPoint, index: u32) -> (Scalar, Scalar) {
    let shared_bytes = shared_scalar_bytes(shared, index);
    let idx = idx_bytes(index);
    let s = hash_to_scalar("KoStacon/stealth/v2", &[&shared_bytes, &idx]);
    let blind = hash_to_scalar("KoStacon/blind/v2", &[&shared_bytes, &idx]);
    (s, blind)
}

/// Sender side: derive output key, blinding, encrypted amount and commitment.
/// `index` is the output's position in the transaction (0-based).
pub fn derive_output(
    recipient: &Address,
    ephemeral_r: &Scalar,
    index: u32,
    amount: u64,
) -> Result<DerivedOutput, CryptoError> {
    recipient.validate()?;
    if *ephemeral_r == Scalar::ZERO {
        return Err(CryptoError::InvalidScalar);
    }
    let a_point = decompress_non_identity(recipient.ecdh_view_pub())?;
    let b_point = decompress_non_identity(&recipient.spend_pub)?;
    let shared = ephemeral_r * a_point;
    let (s, blind) = derive_from_shared(&shared, index);
    let stealth = s * generator_g() + b_point;
    let stealth_pub = compress_point(&stealth);
    let enc = xor8(&amount.to_le_bytes(), &amount_mask(&shared, index));
    let commitment = Commitment::commit(amount, &blind)?;
    Ok(DerivedOutput {
        stealth_pub,
        blinding: blind,
        enc_amount: enc,
        commitment,
    })
}

fn recover_inner(
    view_secret: &Scalar,
    spend_pub: &[u8; 32],
    tx_pub_key: &[u8; 32],
    index: u32,
    stealth_pub: &[u8; 32],
    enc_amount: &[u8; 8],
    commitment: &Commitment,
) -> Result<Option<(u64, Scalar, Scalar)>, CryptoError> {
    let r_point = decompress_non_identity(tx_pub_key)?;
    let b_point = decompress_non_identity(spend_pub)?;
    let shared = view_secret * r_point;
    let (s, blind) = derive_from_shared(&shared, index);
    let expected = s * generator_g() + b_point;
    if compress_point(&expected) != *stealth_pub {
        return Ok(None);
    }
    let amount = u64::from_le_bytes(xor8(enc_amount, &amount_mask(&shared, index)));
    // A malicious sender could encrypt an amount different from the commitment.
    // The recipient rejects such an output instead of trusting the decrypted value.
    if Commitment::commit(amount, &blind)? != *commitment {
        return Ok(None);
    }
    Ok(Some((amount, blind, s)))
}

/// View-key-only recognition: identifies owned outputs and decrypts amounts and
/// blindings, but cannot derive the one-time spend key.
#[allow(clippy::too_many_arguments)]
pub fn recover_output_view(
    view_secret: &Scalar,
    address: &Address,
    tx_pub_key: &[u8; 32],
    index: u32,
    stealth_pub: &[u8; 32],
    enc_amount: &[u8; 8],
    commitment: &Commitment,
) -> Result<Option<RecoveredOutput>, CryptoError> {
    address.validate()?;
    let Some((amount, blind, _s)) = recover_inner(
        view_secret,
        &address.spend_pub,
        tx_pub_key,
        index,
        stealth_pub,
        enc_amount,
        commitment,
    )?
    else {
        return Ok(None);
    };
    Ok(Some(RecoveredOutput {
        amount,
        blinding: blind,
        spend_key: None,
        stealth_pub: *stealth_pub,
    }))
}

/// Full wallet scan: view key recognizes the output, spend key derives `x = s + b`.
#[allow(clippy::too_many_arguments)]
pub fn recover_output_with_spend(
    view_secret: &Scalar,
    spend_secret: &Scalar,
    address: &Address,
    tx_pub_key: &[u8; 32],
    index: u32,
    stealth_pub: &[u8; 32],
    enc_amount: &[u8; 8],
    commitment: &Commitment,
) -> Result<Option<RecoveredOutput>, CryptoError> {
    address.validate()?;
    let Some((amount, blind, s)) = recover_inner(
        view_secret,
        &address.spend_pub,
        tx_pub_key,
        index,
        stealth_pub,
        enc_amount,
        commitment,
    )?
    else {
        return Ok(None);
    };
    Ok(Some(RecoveredOutput {
        amount,
        blinding: blind,
        spend_key: Some(s + spend_secret),
        stealth_pub: *stealth_pub,
    }))
}

/// Verify that a stealth key is a canonical, non-identity Ristretto point.
pub fn validate_stealth_pub(bytes: &[u8; 32]) -> Result<(), CryptoError> {
    decompress_non_identity(bytes).map(|_| ())
}

/// Length of the encrypted amount field (little-endian u64 XOR mask).
pub const ENC_AMOUNT_LEN: usize = 8;

// Re-exported to make the keystream construction visible to auditors/tests.
pub fn debug_keystream(shared: &RistrettoPoint, index: u32) -> [u8; 64] {
    let shared_bytes = compress_point(shared);
    let idx = index.to_le_bytes();
    hash64("KoStacon/keystream/v1", &[&shared_bytes, &idx])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hash::random_scalar;

    #[test]
    fn stealth_roundtrip_view_and_spend() {
        let a = random_scalar();
        let b = random_scalar();
        let addr = Address::from_secret(&a, &b);
        let r = random_scalar();
        let amount = 123_456_789u64;
        let out = derive_output(&addr, &r, 3, amount).unwrap();
        let tx_pub = compress_point(&(r * generator_g()));

        // View-only scan works.
        let v = recover_output_view(
            &a,
            &addr,
            &tx_pub,
            3,
            &out.stealth_pub,
            &out.enc_amount,
            &out.commitment,
        )
        .unwrap()
        .expect("owned by view key");
        assert_eq!(v.amount, amount);
        assert_eq!(v.blinding, out.blinding);
        assert!(v.spend_key.is_none());

        // Wrong index does not recognize the output.
        assert!(recover_output_view(
            &a,
            &addr,
            &tx_pub,
            2,
            &out.stealth_pub,
            &out.enc_amount,
            &out.commitment
        )
        .unwrap()
        .is_none());

        // Full scan yields a spend key x with xG == stealth_pub.
        let full = recover_output_with_spend(
            &a,
            &b,
            &addr,
            &tx_pub,
            3,
            &out.stealth_pub,
            &out.enc_amount,
            &out.commitment,
        )
        .unwrap()
        .unwrap();
        let x = full.spend_key.unwrap();
        assert_eq!(compress_point(&(x * generator_g())), out.stealth_pub);
    }

    #[test]
    fn other_wallet_cannot_recognize_or_decrypt() {
        let addr = Address::from_secret(&random_scalar(), &random_scalar());
        let other = Address::from_secret(&random_scalar(), &random_scalar());
        let (a2, b2) = (random_scalar(), random_scalar());
        let _ = (a2, b2);
        let r = random_scalar();
        let out = derive_output(&addr, &r, 0, 42).unwrap();
        let tx_pub = compress_point(&(r * generator_g()));
        // Using another wallet's keys must not recognize the output.
        let other_a = random_scalar();
        let other_b = random_scalar();
        let res = recover_output_view(
            &other_a,
            &other,
            &tx_pub,
            0,
            &out.stealth_pub,
            &out.enc_amount,
            &out.commitment,
        )
        .unwrap();
        assert!(res.is_none());
        let _ = other_b;
    }
}
