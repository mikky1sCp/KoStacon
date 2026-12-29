//! BIP39 mnemonic generation, validation and seed derivation.
//!
//! The complete 2048-word English wordlist is embedded from
//! `bip39_english.txt` (the standard BIP39 English list) so wallets work fully
//! offline. Seed derivation is PBKDF2-HMAC-SHA512 (2048 iterations, salt
//! `"mnemonic" || passphrase`) implemented locally over `sha2`.
//!
//! Walks: 128..=256 bits of entropy in 32-bit steps are supported; KoStacon
//! wallets use 256-bit entropy (24 words).

use kostacon_core::error::CoreError;
use sha2::{Digest, Sha256, Sha512};

/// Standard BIP39 English wordlist (2048 words, one per line).
pub const WORDLIST_TEXT: &str = include_str!("bip39_english.txt");

fn wordlist() -> Vec<&'static str> {
    let words: Vec<&'static str> = WORDLIST_TEXT.split_whitespace().collect();
    debug_assert_eq!(words.len(), 2048);
    words
}

/// PBKDF2-HMAC-SHA512 (RFC 8018) over `sha2`.
pub fn pbkdf2_hmac_sha512(password: &[u8], salt: &[u8], iterations: u32, dk_len: usize) -> Vec<u8> {
    let mut out = Vec::with_capacity(dk_len);
    let mut block_index = 1u32;
    while out.len() < dk_len {
        let mut salt_block = salt.to_vec();
        salt_block.extend_from_slice(&block_index.to_be_bytes());
        let mut u = hmac_sha512(password, &salt_block);
        let mut t = u;
        for _ in 1..iterations {
            u = hmac_sha512(password, &u);
            for (a, b) in t.iter_mut().zip(u.iter()) {
                *a ^= *b;
            }
        }
        out.extend_from_slice(&t);
        block_index = block_index.wrapping_add(1);
    }
    out.truncate(dk_len);
    out
}

fn hmac_sha512(key: &[u8], data: &[u8]) -> [u8; 64] {
    const BLOCK: usize = 128;
    let mut k = [0u8; BLOCK];
    if key.len() > BLOCK {
        let digest = Sha512::digest(key);
        k[..64].copy_from_slice(&digest);
    } else {
        k[..key.len()].copy_from_slice(key);
    }
    let mut inner = Sha512::new();
    let ipad: Vec<u8> = k.iter().map(|b| b ^ 0x36).collect();
    inner.update(&ipad);
    inner.update(data);
    let inner_digest = inner.finalize();
    let mut outer = Sha512::new();
    let opad: Vec<u8> = k.iter().map(|b| b ^ 0x5c).collect();
    outer.update(&opad);
    outer.update(inner_digest);
    let result = outer.finalize();
    let mut out = [0u8; 64];
    out.copy_from_slice(&result);
    out
}

/// Normalize a mnemonic (trim, lowercase, single spaces).
pub fn normalize_mnemonic(phrase: &str) -> String {
    phrase
        .split_whitespace()
        .map(|w| w.to_ascii_lowercase())
        .collect::<Vec<_>>()
        .join(" ")
}

/// Encode `entropy` (16, 20, 24, 28 or 32 bytes) as a BIP39 mnemonic.
pub fn entropy_to_mnemonic(entropy: &[u8]) -> Result<String, CoreError> {
    let bits = entropy.len() * 8;
    if entropy.len() < 16 || entropy.len() > 32 || !bits.is_multiple_of(32) {
        return Err(CoreError::Wallet(format!(
            "BIP39 entropy must be 16..=32 bytes in 4-byte steps, got {} bytes",
            entropy.len()
        )));
    }
    let checksum_bits = bits / 32;
    let hash = Sha256::digest(entropy);
    let words = wordlist();
    let mut indices: Vec<usize> = Vec::with_capacity((bits + checksum_bits) / 11);
    let mut bit_buffer: u32 = 0;
    let mut bit_count: u32 = 0;
    for &byte in entropy {
        bit_buffer = (bit_buffer << 8) | byte as u32;
        bit_count += 8;
        while bit_count >= 11 {
            bit_count -= 11;
            indices.push(((bit_buffer >> bit_count) & 0x7ff) as usize);
        }
    }
    if checksum_bits > 0 {
        let checksum = hash[0] >> (8 - checksum_bits);
        let combined = (bit_buffer << checksum_bits) | checksum as u32;
        indices.push((combined & 0x7ff) as usize);
    }
    Ok(indices
        .into_iter()
        .map(|i| words[i])
        .collect::<Vec<_>>()
        .join(" "))
}

/// Decode and checksum-validate a BIP39 mnemonic, returning its entropy.
pub fn mnemonic_to_entropy(phrase: &str) -> Result<Vec<u8>, CoreError> {
    let normalized = normalize_mnemonic(phrase);
    let words = wordlist();
    let parts: Vec<&str> = normalized.split(' ').filter(|s| !s.is_empty()).collect();
    if !matches!(parts.len(), 12 | 15 | 18 | 21 | 24) {
        return Err(CoreError::Wallet(format!(
            "BIP39 mnemonic must have 12, 15, 18, 21 or 24 words, got {}",
            parts.len()
        )));
    }
    let mut bits: Vec<u8> = Vec::with_capacity(parts.len() * 11);
    for word in &parts {
        let idx = words.iter().position(|w| w == word).ok_or_else(|| {
            CoreError::Wallet(format!("word is not in the BIP39 English list: {word}"))
        })?;
        for shift in (0..11).rev() {
            bits.push(((idx >> shift) & 1) as u8);
        }
    }
    let total_bits = bits.len();
    let checksum_bits = total_bits / 33;
    let entropy_bits = total_bits - checksum_bits;
    let mut entropy = vec![0u8; entropy_bits / 8];
    for (i, bit) in bits[..entropy_bits].iter().enumerate() {
        if *bit == 1 {
            entropy[i / 8] |= 1 << (7 - (i % 8));
        }
    }
    let hash = Sha256::digest(&entropy);
    for i in 0..checksum_bits {
        let expected = (hash[i / 8] >> (7 - (i % 8))) & 1;
        if bits[entropy_bits + i] != expected {
            return Err(CoreError::Wallet("BIP39 mnemonic checksum mismatch".into()));
        }
    }
    Ok(entropy)
}

/// Derive the 64-byte BIP39 seed: PBKDF2-HMAC-SHA512(mnemonic, "mnemonic" +
/// passphrase, 2048 iterations). The mnemonic is normalized first.
pub fn mnemonic_to_seed(phrase: &str, passphrase: &str) -> Result<[u8; 64], CoreError> {
    // Validate the mnemonic (words + checksum) before deriving.
    let _ = mnemonic_to_entropy(phrase)?;
    let normalized = normalize_mnemonic(phrase);
    let salt = format!("mnemonic{}", passphrase);
    let dk = pbkdf2_hmac_sha512(normalized.as_bytes(), salt.as_bytes(), 2048, 64);
    let mut seed = [0u8; 64];
    seed.copy_from_slice(&dk);
    Ok(seed)
}

/// KoStacon wallet seed from a mnemonic: first 32 bytes of the BIP39 seed.
pub fn wallet_seed_from_mnemonic(phrase: &str, passphrase: &str) -> Result<[u8; 32], CoreError> {
    let seed64 = mnemonic_to_seed(phrase, passphrase)?;
    let mut seed = [0u8; 32];
    seed.copy_from_slice(&seed64[..32]);
    Ok(seed)
}

#[cfg(test)]
mod tests {
    use super::*;

    // Official BIP39 test vector: all-zero 128-bit entropy.
    #[test]
    fn bip39_reference_vector() {
        let entropy = [0u8; 16];
        let mnemonic = entropy_to_mnemonic(&entropy).unwrap();
        assert_eq!(
            mnemonic,
            "abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon about"
        );
        assert_eq!(mnemonic_to_entropy(&mnemonic).unwrap(), entropy);
        let seed = mnemonic_to_seed(&mnemonic, "TREZOR").unwrap();
        let expected = "c55257c360c07c72029aebc1b53c05ed0362ada38ead3e3e9efa3708e53495531f09a6987599d18264c1e1c92f2cf141630c7a3c4ab7c81b2f001698e7463b04";
        assert_eq!(kostacon_crypto::hash::hex_encode(&seed), expected);
    }

    #[test]
    fn wordlist_and_24_word_roundtrip() {
        assert_eq!(WORDLIST_TEXT.split_whitespace().count(), 2048);
        let entropy: [u8; 32] = std::array::from_fn(|i| (i as u8).wrapping_mul(7).wrapping_add(3));
        let m = entropy_to_mnemonic(&entropy).unwrap();
        assert_eq!(m.split_whitespace().count(), 24);
        assert_eq!(mnemonic_to_entropy(&m).unwrap(), entropy);
        let s1 = wallet_seed_from_mnemonic(&m, "").unwrap();
        let s2 = wallet_seed_from_mnemonic(&m, "extra").unwrap();
        assert_ne!(s1, s2);
    }

    #[test]
    fn checksum_typo_and_unknown_words_rejected() {
        let mut m = entropy_to_mnemonic(&[7u8; 16]).unwrap();
        let bad_checksum = format!("{} zoo", m.rsplit_once(' ').unwrap().0);
        assert!(mnemonic_to_entropy(&bad_checksum).is_err());
        m.push_str(" notaword");
        assert!(mnemonic_to_entropy(&m).is_err());
        assert!(mnemonic_to_entropy("abandon abandon").is_err());
    }
}
