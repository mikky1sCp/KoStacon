//! Minisign-compatible Ed25519 signatures (legacy and prehashed).
//!
//! Format compatibility:
//! * public key: base64 of `b"Ed" || key_id[8] || ed25519_pubkey[32]`;
//! * signature: `untrusted comment: ...`, base64 of
//!   `alg[2] || key_id[8] || signature[64]`, optional `trusted comment: ...`
//!   and its global signature.
//!
//! `ED` (Blake2b-512 prehash, the modern minisign default) is produced by
//! [`sign_bytes`]; `Ed` (legacy, signature over the raw bytes) is accepted on
//! verification. Key ids are derived from the first 8 bytes of SHA-256 over
//! the Ed25519 public key. The signing seed is stored as 64 lowercase hex
//! characters outside the repository; this is an implementation detail and
//! is not a minisign secret-key box.

use crate::error::DistError;
use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use blake2::Digest;
use ed25519_dalek::{Signature, Signer, SigningKey, VerifyingKey};
use rand::rngs::OsRng;
use sha2::{Sha256, Sha512};

pub const PUBLIC_KEY_ALG: [u8; 2] = *b"Ed";
pub const SIG_ALG_LEGACY: [u8; 2] = *b"Ed";
pub const SIG_ALG_PREHASHED: [u8; 2] = *b"ED";

/// Parsed minisign public key.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PublicKey {
    pub key_id: [u8; 8],
    pub key: [u8; 32],
}

impl PublicKey {
    /// Parse the base64 body (`RW...`) or a complete `.pub` file with comments.
    pub fn parse(text: &str) -> Result<Self, DistError> {
        let encoded = text
            .lines()
            .map(str::trim)
            .find(|line| !line.is_empty() && !line.starts_with("untrusted comment:"))
            .ok_or_else(|| DistError::InvalidPublicKey("no base64 key line".into()))?;
        let bytes = STANDARD
            .decode(encoded)
            .map_err(|error| DistError::InvalidPublicKey(format!("base64: {error}")))?;
        if bytes.len() != 42 {
            return Err(DistError::InvalidPublicKey(format!(
                "expected 42 bytes, found {}",
                bytes.len()
            )));
        }
        if bytes[..2] != PUBLIC_KEY_ALG {
            return Err(DistError::InvalidPublicKey(
                "algorithm must be 'RW' (Ed25519)".into(),
            ));
        }
        let mut key_id = [0u8; 8];
        key_id.copy_from_slice(&bytes[2..10]);
        let mut key = [0u8; 32];
        key.copy_from_slice(&bytes[10..42]);
        // Reject non-canonical curve points at parse time.
        VerifyingKey::from_bytes(&key)
            .map_err(|error| DistError::InvalidPublicKey(format!("Ed25519 point: {error}")))?;
        Ok(Self { key_id, key })
    }

    /// Base64 body without the comment line.
    pub fn to_base64(&self) -> String {
        let mut bytes = Vec::with_capacity(42);
        bytes.extend_from_slice(&PUBLIC_KEY_ALG);
        bytes.extend_from_slice(&self.key_id);
        bytes.extend_from_slice(&self.key);
        STANDARD.encode(bytes)
    }

    /// Complete `.pub` file contents.
    pub fn to_public_file(&self) -> String {
        format!(
            "untrusted comment: minisign public key {}\n{}\n",
            key_id_hex(&self.key_id),
            self.to_base64()
        )
    }
}

/// Parsed detached minisign signature file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SignatureBox {
    pub alg: [u8; 2],
    pub key_id: [u8; 8],
    pub signature: [u8; 64],
    pub trusted_comment: Option<String>,
    pub global_signature: Option<[u8; 64]>,
}

impl SignatureBox {
    pub fn parse(text: &str) -> Result<Self, DistError> {
        let lines: Vec<&str> = text
            .lines()
            .map(|line| line.trim_end_matches('\r'))
            .collect();
        if lines.len() < 2 {
            return Err(DistError::InvalidSignature(
                "signature file needs a comment line and a base64 line".into(),
            ));
        }
        if !lines[0].starts_with("untrusted comment: ") {
            return Err(DistError::InvalidSignature(
                "first line must start with 'untrusted comment: '".into(),
            ));
        }
        let raw = STANDARD
            .decode(lines[1].trim())
            .map_err(|error| DistError::InvalidSignature(format!("base64: {error}")))?;
        if raw.len() != 74 {
            return Err(DistError::InvalidSignature(format!(
                "expected 74 signature bytes, found {}",
                raw.len()
            )));
        }
        let alg = [raw[0], raw[1]];
        if alg != SIG_ALG_PREHASHED && alg != SIG_ALG_LEGACY {
            return Err(DistError::InvalidSignature(
                "unsupported signature algorithm (expected 'ED' or 'Ed')".into(),
            ));
        }
        let mut key_id = [0u8; 8];
        key_id.copy_from_slice(&raw[2..10]);
        let mut signature = [0u8; 64];
        signature.copy_from_slice(&raw[10..74]);

        let mut trusted_comment = None;
        let mut global_signature = None;
        if lines.len() >= 4 && !lines[2].is_empty() {
            let comment = lines[2].strip_prefix("trusted comment: ").ok_or_else(|| {
                DistError::InvalidSignature("third line must start with 'trusted comment: '".into())
            })?;
            if comment.contains(['\r', '\n']) {
                return Err(DistError::InvalidSignature(
                    "trusted comment must be one line".into(),
                ));
            }
            let global = STANDARD
                .decode(lines[3].trim())
                .map_err(|error| DistError::InvalidSignature(format!("global base64: {error}")))?;
            if global.len() != 64 {
                return Err(DistError::InvalidSignature(format!(
                    "expected 64 global signature bytes, found {}",
                    global.len()
                )));
            }
            let mut value = [0u8; 64];
            value.copy_from_slice(&global);
            trusted_comment = Some(comment.to_string());
            global_signature = Some(value);
        } else if lines.len() > 2 && lines.iter().skip(2).any(|line| !line.is_empty()) {
            return Err(DistError::InvalidSignature(
                "trusted comment line is missing its global signature".into(),
            ));
        }
        Ok(Self {
            alg,
            key_id,
            signature,
            trusted_comment,
            global_signature,
        })
    }
}

fn key_id_hex(key_id: &[u8; 8]) -> String {
    key_id.iter().map(|byte| format!("{byte:02X}")).collect()
}

fn prehash(data: &[u8]) -> [u8; 64] {
    let digest = blake2::Blake2b512::digest(data);
    let mut out = [0u8; 64];
    out.copy_from_slice(&digest);
    out
}

fn key_id_for(key: &[u8; 32]) -> [u8; 8] {
    let digest = Sha256::digest(key);
    let mut id = [0u8; 8];
    id.copy_from_slice(&digest[..8]);
    id
}

fn validate_one_line(name: &str, value: &str) -> Result<(), DistError> {
    if value.is_empty() || value.contains(['\r', '\n']) || !value.is_ascii() {
        return Err(DistError::InvalidSignature(format!(
            "{name} must be a non-empty single line of ASCII text"
        )));
    }
    Ok(())
}

/// Generate a new Ed25519 release key. Returns `(secret_seed_hex, public_key)`.
pub fn generate_keypair() -> (String, PublicKey) {
    let signing = SigningKey::generate(&mut OsRng);
    let public = signing.verifying_key().to_bytes();
    let key = PublicKey {
        key_id: key_id_for(&public),
        key: public,
    };
    let seed = signing.to_bytes();
    let hex = seed
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect::<String>();
    (hex, key)
}

/// Decode a 64-character hex signing seed.
pub fn parse_secret_seed(hex_seed: &str) -> Result<[u8; 32], DistError> {
    let trimmed = hex_seed.trim();
    if trimmed.len() != 64 {
        return Err(DistError::InvalidSignature(
            "signing key file must contain exactly 64 hex characters".into(),
        ));
    }
    let mut seed = [0u8; 32];
    for (index, chunk) in trimmed.as_bytes().chunks(2).enumerate() {
        let pair = std::str::from_utf8(chunk)
            .map_err(|_| DistError::InvalidSignature("signing key is not ASCII hex".into()))?;
        seed[index] = u8::from_str_radix(pair, 16)
            .map_err(|_| DistError::InvalidSignature("signing key is not valid hex".into()))?;
    }
    let signing = SigningKey::from_bytes(&seed);
    if signing
        .verifying_key()
        .to_bytes()
        .iter()
        .all(|byte| *byte == 0)
    {
        return Err(DistError::InvalidSignature(
            "signing key does not produce a valid public key".into(),
        ));
    }
    Ok(seed)
}

/// Sign `data` with a minisign-compatible prehashed (`ED`) signature.
pub fn sign_bytes(
    secret_seed_hex: &str,
    data: &[u8],
    trusted_comment: &str,
    untrusted_comment: &str,
) -> Result<String, DistError> {
    validate_one_line("trusted comment", trusted_comment)?;
    validate_one_line("untrusted comment", untrusted_comment)?;
    let seed = parse_secret_seed(secret_seed_hex)?;
    let signing = SigningKey::from_bytes(&seed);
    let verifying = signing.verifying_key().to_bytes();
    let key_id = key_id_for(&verifying);

    let mut raw = Vec::with_capacity(74);
    raw.extend_from_slice(&SIG_ALG_PREHASHED);
    raw.extend_from_slice(&key_id);
    let signature = signing.sign(&prehash(data));
    let sig_bytes = signature.to_bytes();
    raw.extend_from_slice(&sig_bytes);

    let mut global_input = Vec::with_capacity(64 + trusted_comment.len());
    global_input.extend_from_slice(&sig_bytes);
    global_input.extend_from_slice(trusted_comment.as_bytes());
    let global = signing.sign(&global_input).to_bytes();

    Ok(format!(
        "untrusted comment: {untrusted_comment}\n{}\ntrusted comment: {trusted_comment}\n{}\n",
        STANDARD.encode(&raw),
        STANDARD.encode(global)
    ))
}

/// Verify a detached minisign signature over `data` using `public_key`.
pub fn verify_bytes(
    public_key: &PublicKey,
    data: &[u8],
    signature_text: &str,
) -> Result<(), DistError> {
    let parsed = SignatureBox::parse(signature_text)?;
    if parsed.key_id != public_key.key_id {
        return Err(DistError::KeyIdMismatch {
            expected: key_id_hex(&public_key.key_id),
            actual: key_id_hex(&parsed.key_id),
        });
    }
    let verifying = VerifyingKey::from_bytes(&public_key.key)
        .map_err(|error| DistError::InvalidPublicKey(error.to_string()))?;
    let signature = Signature::from_bytes(&parsed.signature);
    let message: Vec<u8> = if parsed.alg == SIG_ALG_PREHASHED {
        prehash(data).to_vec()
    } else {
        data.to_vec()
    };
    verifying
        .verify_strict(&message, &signature)
        .map_err(|_| DistError::SignatureVerificationFailed)?;

    match (&parsed.trusted_comment, &parsed.global_signature) {
        (Some(comment), Some(global)) => {
            let mut global_input = Vec::with_capacity(64 + comment.len());
            global_input.extend_from_slice(&parsed.signature);
            global_input.extend_from_slice(comment.as_bytes());
            let global_signature = Signature::from_bytes(global);
            verifying
                .verify_strict(&global_input, &global_signature)
                .map_err(|_| DistError::CommentSignatureFailed)?;
        }
        (None, None) => {}
        _ => {
            return Err(DistError::InvalidSignature(
                "trusted comment and global signature must be both present or both absent".into(),
            ))
        }
    }
    Ok(())
}

/// SHA-256 as lowercase hex.
pub fn sha256_hex(data: &[u8]) -> String {
    Sha256::digest(data)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

// Keep Sha512 imported for documentation-level API completeness if a future
// key format uses it without pulling another digest trait implementation.
#[allow(dead_code)]
fn _sha512_fingerprint(data: &[u8]) -> [u8; 64] {
    let digest = Sha512::digest(data);
    let mut out = [0u8; 64];
    out.copy_from_slice(&digest);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const TRUSTED: &str = "timestamp:1767225600\tfile:kostacon-v0.8.0.tar.gz";

    #[test]
    fn generated_keypair_signs_and_verifies() {
        let (seed, public) = generate_keypair();
        let data = b"signed release artifact";
        let sig = sign_bytes(&seed, data, TRUSTED, "signature from test key").unwrap();
        verify_bytes(&public, data, &sig).unwrap();
        assert!(sig.contains("untrusted comment: signature from test key"));
        assert!(sig.contains(&format!("trusted comment: {TRUSTED}")));
        assert_eq!(public.key_id, key_id_for(&public.key));
    }

    #[test]
    fn tampering_with_data_signature_or_trusted_comment_is_rejected() {
        let (seed, public) = generate_keypair();
        let data = b"signed release artifact";
        let sig = sign_bytes(&seed, data, TRUSTED, "test").unwrap();
        assert_eq!(
            verify_bytes(&public, b"signed release artifacT", &sig),
            Err(DistError::SignatureVerificationFailed)
        );

        let tampered_comment = sig.replace(TRUSTED, "timestamp:1767225601\tfile:evil");
        assert!(matches!(
            verify_bytes(&public, data, &tampered_comment),
            Err(DistError::SignatureVerificationFailed) | Err(DistError::CommentSignatureFailed)
        ));

        let encoded: Vec<&str> = sig.lines().collect();
        let raw = STANDARD.decode(encoded[1]).unwrap();
        let mut broken = raw.clone();
        broken[20] ^= 0x01;
        let broken_sig = format!(
            "{}\n{}\n{}\n{}\n",
            encoded[0],
            STANDARD.encode(&broken),
            encoded[2],
            encoded[3]
        );
        assert!(verify_bytes(&public, data, &broken_sig).is_err());
    }

    #[test]
    fn another_key_is_rejected_by_key_id_and_signature() {
        let (seed_a, public_a) = generate_keypair();
        let (_seed_b, public_b) = generate_keypair();
        let sig = sign_bytes(&seed_a, b"manifest", TRUSTED, "test").unwrap();
        assert!(matches!(
            verify_bytes(&public_b, b"manifest", &sig),
            Err(DistError::KeyIdMismatch { .. })
        ));
        // Even if the key id matches but the key differs, verification fails.
        let same_id = PublicKey {
            key_id: public_a.key_id,
            key: public_b.key,
        };
        assert_eq!(
            verify_bytes(&same_id, b"manifest", &sig),
            Err(DistError::SignatureVerificationFailed)
        );
    }

    #[test]
    fn legacy_raw_signature_is_accepted() {
        let signing = SigningKey::generate(&mut OsRng);
        let public_bytes = signing.verifying_key().to_bytes();
        let public = PublicKey {
            key_id: key_id_for(&public_bytes),
            key: public_bytes,
        };
        let data = b"legacy data";
        let raw_sig = signing.sign(data).to_bytes();
        let mut raw = Vec::new();
        raw.extend_from_slice(&SIG_ALG_LEGACY);
        raw.extend_from_slice(&public.key_id);
        raw.extend_from_slice(&raw_sig);
        let sig_text = format!("untrusted comment: legacy\n{}\n", STANDARD.encode(raw));
        verify_bytes(&public, data, &sig_text).unwrap();
    }

    #[test]
    fn malformed_inputs_return_clear_errors() {
        let (seed, public) = generate_keypair();
        assert!(PublicKey::parse("not base64").is_err());
        assert!(PublicKey::parse(&STANDARD.encode([0u8; 10])).is_err());
        assert!(SignatureBox::parse("").is_err());
        assert!(SignatureBox::parse("untrusted comment: x\nAAAA\n").is_err());
        assert!(sign_bytes(&seed, b"x", "bad\ncomment", "c").is_err());
        assert!(parse_secret_seed("zz").is_err());
        let sig = sign_bytes(&seed, b"x", TRUSTED, "c").unwrap();
        assert!(verify_bytes(
            &public,
            b"x",
            &sig.replace("trusted comment: ", "trusted: ")
        )
        .is_err());
    }

    #[test]
    fn public_key_file_round_trips() {
        let (_seed, public) = generate_keypair();
        let file = public.to_public_file();
        assert_eq!(PublicKey::parse(&file).unwrap(), public);
        assert!(file.starts_with("untrusted comment: minisign public key "));
    }
}
