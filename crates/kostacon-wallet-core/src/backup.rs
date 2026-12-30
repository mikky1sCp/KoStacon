//! Checksummed, encrypted wallet backups.
//!
//! A backup wraps the unchanged v3 `EncryptedWalletFile` (Argon2id + AES-256-GCM
//! from `kostacon-wallet`) in a small JSON envelope carrying a format version
//! and a SHA-256 checksum over all envelope fields except the checksum itself.
//! The passphrase is never stored in the envelope and is not a wallet
//! password: it only protects this export.

use crate::error::WalletError;
use crate::security::{constant_time_eq, unix_now};
use kostacon_crypto::hash::hex_encode;
use kostacon_wallet::Wallet;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::fmt;

pub const BACKUP_FORMAT: &str = "kostacon-wallet-backup";
pub const BACKUP_FORMAT_VERSION: u32 = 1;
/// Hard cap for imported backup documents (an encrypted v3 wallet is only a
/// few KiB; this prevents unbounded JSON allocations from a mistaken file).
pub const MAX_BACKUP_BYTES: usize = 8 * 1024 * 1024;

#[derive(Serialize, Deserialize)]
struct BackupBody {
    format: String,
    format_version: u32,
    created_at: u64,
    wallet_name: String,
    encrypted_wallet: serde_json::Value,
}

/// Verified envelope. Its `Debug` implementation never prints ciphertext
/// internals or key material.
#[derive(Clone, Serialize, Deserialize)]
pub struct BackupFile {
    pub format: String,
    pub format_version: u32,
    pub created_at: u64,
    pub wallet_name: String,
    pub encrypted_wallet: serde_json::Value,
    pub checksum: String,
}

impl fmt::Debug for BackupFile {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("BackupFile")
            .field("format", &self.format)
            .field("format_version", &self.format_version)
            .field("created_at", &self.created_at)
            .field("wallet_name", &self.wallet_name)
            .field("encrypted_wallet", &"[encrypted v3 wallet]")
            .field("checksum", &self.checksum)
            .finish()
    }
}

/// Non-secret metadata of a verified backup.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct BackupInfo {
    pub format: String,
    pub format_version: u32,
    pub created_at: u64,
    pub wallet_name: String,
    pub cipher: String,
    pub kdf: String,
    pub checksum: String,
}

fn body_of(file: &BackupFile) -> BackupBody {
    BackupBody {
        format: file.format.clone(),
        format_version: file.format_version,
        created_at: file.created_at,
        wallet_name: file.wallet_name.clone(),
        encrypted_wallet: file.encrypted_wallet.clone(),
    }
}

fn checksum_of(body: &BackupBody) -> Result<String, WalletError> {
    let bytes = serde_json::to_vec(body)?;
    Ok(hex_encode(&Sha256::digest(&bytes)))
}

impl BackupFile {
    /// Verify format, version and checksum. No decryption happens here.
    pub fn parse_verified(json: &str) -> Result<Self, WalletError> {
        if json.len() > MAX_BACKUP_BYTES {
            return Err(WalletError::Backup(format!(
                "backup is larger than {} bytes",
                MAX_BACKUP_BYTES
            )));
        }
        let value: serde_json::Value =
            serde_json::from_str(json).map_err(|e| WalletError::Backup(format!("parse: {e}")))?;
        let file: BackupFile = serde_json::from_value(value)
            .map_err(|e| WalletError::Backup(format!("envelope: {e}")))?;
        if file.format != BACKUP_FORMAT {
            return Err(WalletError::Backup(format!(
                "unsupported backup format '{}' (expected '{BACKUP_FORMAT}')",
                file.format
            )));
        }
        if file.format_version != BACKUP_FORMAT_VERSION {
            return Err(WalletError::Backup(format!(
                "unsupported backup format version {} (this build reads version {BACKUP_FORMAT_VERSION})",
                file.format_version
            )));
        }
        let wallet_version = file
            .encrypted_wallet
            .get("version")
            .and_then(|v| v.as_u64());
        if wallet_version != Some(kostacon_wallet::WALLET_FILE_VERSION as u64) {
            return Err(WalletError::Backup(format!(
                "backup payload must be an encrypted v{} wallet (found {:?})",
                kostacon_wallet::WALLET_FILE_VERSION,
                wallet_version
            )));
        }
        let cipher = file
            .encrypted_wallet
            .get("cipher")
            .and_then(|v| v.as_str())
            .unwrap_or("");
        let kdf = file
            .encrypted_wallet
            .get("kdf")
            .and_then(|v| v.as_str())
            .unwrap_or("");
        if cipher != kostacon_wallet::ENCRYPTED_WALLET_CIPHER
            || kdf != kostacon_wallet::ENCRYPTED_WALLET_KDF
        {
            return Err(WalletError::Backup(format!(
                "unsupported wallet cipher/KDF inside backup: cipher='{cipher}', kdf='{kdf}'"
            )));
        }
        let expected = checksum_of(&body_of(&file))?;
        if !constant_time_eq(expected.as_bytes(), file.checksum.as_bytes()) {
            return Err(WalletError::Backup(
                "checksum mismatch: the backup file is corrupted or was modified".into(),
            ));
        }
        if file.wallet_name.chars().count() > 64 || file.wallet_name.contains(['/', '\\']) {
            return Err(WalletError::Backup("invalid wallet name in backup".into()));
        }
        Ok(file)
    }

    pub fn info(&self) -> BackupInfo {
        BackupInfo {
            format: self.format.clone(),
            format_version: self.format_version,
            created_at: self.created_at,
            wallet_name: self.wallet_name.clone(),
            cipher: self
                .encrypted_wallet
                .get("cipher")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string(),
            kdf: self
                .encrypted_wallet
                .get("kdf")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string(),
            checksum: self.checksum.clone(),
        }
    }

    /// Decrypt the wrapped wallet. A wrong passphrase or tampered ciphertext
    /// is reported as [`WalletError::InvalidPassword`].
    pub fn decrypt(&self, password: &str) -> Result<Wallet, WalletError> {
        let encrypted = serde_json::to_string(&self.encrypted_wallet)?;
        Wallet::decrypt_json(&encrypted, password).map_err(|e| {
            let text = e.to_string();
            if text.contains("decryption failed") || text.contains("password") {
                WalletError::InvalidPassword
            } else {
                WalletError::Backup(format!("decrypt wallet: {text}"))
            }
        })
    }
}

/// Build an encrypted backup for `wallet` under a dedicated backup passphrase.
pub fn build_backup(
    wallet: &Wallet,
    wallet_name: &str,
    backup_password: &str,
    created_at: u64,
) -> Result<BackupFile, WalletError> {
    if backup_password.is_empty() {
        return Err(WalletError::InvalidInput(
            "backup password must not be empty".into(),
        ));
    }
    let encrypted = wallet.encrypt_json(backup_password)?;
    let encrypted_wallet: serde_json::Value = serde_json::from_str(&encrypted)?;
    let mut file = BackupFile {
        format: BACKUP_FORMAT.to_string(),
        format_version: BACKUP_FORMAT_VERSION,
        created_at,
        wallet_name: wallet_name.to_string(),
        encrypted_wallet,
        checksum: String::new(),
    };
    file.checksum = checksum_of(&body_of(&file))?;
    Ok(file)
}

/// One-call helper for tests and RPC layers: serialize a fresh backup.
pub fn create_backup(
    wallet: &Wallet,
    wallet_name: &str,
    backup_password: &str,
) -> Result<String, WalletError> {
    let file = build_backup(wallet, wallet_name, backup_password, unix_now())?;
    Ok(serde_json::to_string_pretty(&file)?)
}

/// Verify and decrypt a backup document.
pub fn open_backup(json: &str, backup_password: &str) -> Result<(Wallet, BackupInfo), WalletError> {
    let file = BackupFile::parse_verified(json)?;
    let info = file.info();
    let wallet = file.decrypt(backup_password)?;
    Ok((wallet, info))
}

/// Verify a backup without decrypting it.
pub fn peek_backup(json: &str) -> Result<BackupInfo, WalletError> {
    Ok(BackupFile::parse_verified(json)?.info())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_wallet() -> Wallet {
        let mnemonic = kostacon_wallet::Wallet::new_random().mnemonic();
        Wallet::from_mnemonic(&mnemonic, "").unwrap()
    }

    #[test]
    fn backup_roundtrip_preserves_wallet_key_material() {
        let mut wallet = test_wallet();
        wallet.allocate_address();
        wallet.allocate_address();
        let json = create_backup(&wallet, "main", "backup-pass-123!").unwrap();
        let info = peek_backup(&json).unwrap();
        assert_eq!(info.format, BACKUP_FORMAT);
        assert_eq!(info.format_version, 1);
        assert_eq!(info.wallet_name, "main");
        assert_eq!(info.kdf, "argon2id");
        assert_eq!(info.cipher, "aes-256-gcm");
        let (restored, _) = open_backup(&json, "backup-pass-123!").unwrap();
        assert_eq!(restored.seed_bytes(), wallet.seed_bytes());
        assert_eq!(restored.next_index(), wallet.next_index());
        assert_eq!(
            restored.address_at(0).encode(),
            wallet.address_at(0).encode()
        );
        assert_eq!(
            restored.address_at(2).encode(),
            wallet.address_at(2).encode()
        );
        assert_eq!(restored.restore_height(), wallet.restore_height());
    }

    #[test]
    fn wrong_password_is_rejected() {
        let wallet = test_wallet();
        let json = create_backup(&wallet, "main", "right-password-1!").unwrap();
        assert!(matches!(
            open_backup(&json, "wrong-password-1!"),
            Err(WalletError::InvalidPassword)
        ));
    }

    #[test]
    fn detects_tampered_payload_checksum_version_and_format() {
        let wallet = test_wallet();
        let json = create_backup(&wallet, "main", "backup-pass-123!").unwrap();
        let mut value: serde_json::Value = serde_json::from_str(&json).unwrap();

        let mut tampered = value.clone();
        tampered["encrypted_wallet"]["ciphertext"] = serde_json::json!("00".repeat(32));
        assert!(matches!(
            peek_backup(&tampered.to_string()),
            Err(WalletError::Backup(_))
        ));

        let mut bad_checksum = value.clone();
        bad_checksum["checksum"] = serde_json::json!("00".repeat(32));
        assert!(peek_backup(&bad_checksum.to_string()).is_err());

        let mut bad_version = value.clone();
        bad_version["format_version"] = serde_json::json!(999);
        assert!(peek_backup(&bad_version.to_string()).is_err());

        let mut bad_format = value.clone();
        bad_format["format"] = serde_json::json!("something-else");
        assert!(peek_backup(&bad_format.to_string()).is_err());

        // Recomputing the envelope checksum after changing the wallet version
        // still fails the payload version/cipher checks.
        let mut bad_payload = value.clone();
        bad_payload["encrypted_wallet"]["version"] = serde_json::json!(2);
        let file: BackupFile = serde_json::from_value(bad_payload).unwrap();
        let recomputed = checksum_of(&body_of(&file)).unwrap();
        let mut bad_payload_file = serde_json::to_value(file).unwrap();
        bad_payload_file["checksum"] = serde_json::json!(recomputed);
        assert!(peek_backup(&bad_payload_file.to_string()).is_err());

        // Sanity: the original value remains valid.
        value["format"] = serde_json::json!(BACKUP_FORMAT);
        assert!(peek_backup(&value.to_string()).is_ok());
    }

    #[test]
    fn debug_output_does_not_contain_ciphertext() {
        let wallet = test_wallet();
        let file = build_backup(&wallet, "main", "backup-pass-123!", 1).unwrap();
        let debug = format!("{file:?}");
        assert!(debug.contains("[encrypted v3 wallet]"));
        assert!(!debug.contains("ciphertext"));
        let json = serde_json::to_string(&file).unwrap();
        let ciphertext = file
            .encrypted_wallet
            .get("ciphertext")
            .and_then(|v| v.as_str())
            .unwrap();
        assert!(!debug.contains(ciphertext));
        assert!(json.contains(ciphertext));
    }

    #[test]
    fn empty_backup_password_is_rejected() {
        let wallet = test_wallet();
        assert!(create_backup(&wallet, "main", "").is_err());
    }
}
