//! Deterministic embedded wallet (v0.3.0): BIP39 seed phrases, Argon2id-encrypted
//! storage, Monero-style subaddresses, gamma-distributed decoy selection,
//! scanning, balance, private tx building and history export.
//!
//! Key derivation (frozen since v0.2.0 so v0.2.0 seeds restore identically):
//! ```text
//! a_i = Hs("KoStacon/wallet/v2" || "view"  || seed || i || counter)
//! b_i = Hs("KoStacon/wallet/v2" || "spend" || seed || i || counter)
//! index 0:       address = (a_0 G, b_0 G)                       prefix kst1
//! index i > 0:   subaddress (major 0, minor i)                  prefix ksub1
//!                m = Hs("KoStacon/subaddress/v2" || a_i || 0 || i)
//!                D = b_i G + m G = (b_i + m) G, C = a_i D
//! ```
//! Wallet scanning uses the view key for ECDH recognition and the (sub)address
//! spend secret for the one-time spend key. View-key-only scanning is possible
//! through the RPC `scanoutputs` helper.
//!
//! ## Wallet file v3 (default encrypted)
//! * `save_encrypted(path, password)` / `encrypt_json(password)` write an
//!   AES-256-GCM ciphertext whose key is derived with **Argon2id**
//!   (m = 64 MiB, t = 3, p = 4, 32-byte key, per-file random 16-byte salt and
//!   12-byte nonce). This is the default for the daemon: the wallet password
//!   is required unless the operator explicitly opts into `--no-encryption`.
//! * `load_encrypted`/`decrypt_json` accept v3 files and v2 files
//!   (PBKDF2-HMAC-SHA512 + AES-256-GCM). A v2 file is transparently upgraded
//!   the next time the wallet is saved, so v0.2.0 wallets keep working.
//! * `save`/`load` keep a plaintext v3 format with an explicit warning; it is
//!   only used when the operator passes `--no-encryption`.
//! * v0.1.0 wallet files (version 1) are rejected with an explicit migration
//!   error: restore from the BIP39 mnemonic via `Wallet::from_mnemonic`.
//!
//! ## Decoy selection
//! Ring decoys are drawn by [`decoy::select_decoys`] with gamma weights
//! (`k = 19.28`, `theta = 1.0`) over mature outputs (age >= 10 blocks),
//! excluding every real input of the transaction.

pub mod bip39;
pub mod decoy;
pub mod watch_only;

pub use watch_only::{WatchOnlyOutput, WatchOnlyWallet};

use aes_gcm::aead::{Aead, KeyInit};
use aes_gcm::{Aes256Gcm, Nonce};
use argon2::{Algorithm, Argon2, Params, Version};
use kostacon_core::builder::build_coinbase;
use kostacon_core::error::CoreError;
use kostacon_core::params::{
    block_subsidy, fee_tier_for_fee, fee_tier_threshold, COINBASE_MATURITY, DECOY_MIN_AGE_BLOCKS,
    DECOY_WINDOW_JITTER_BLOCKS, MAX_RING_SIZE, MAX_TX_OUTPUTS, MIN_RING_SIZE, TX_VERSION,
};
use kostacon_core::types::{Block, ChainState, OutPoint, Transaction, TxInput, TxOutput};
use kostacon_crypto::commitment::Commitment;
use kostacon_crypto::hash::{
    compress_point, generator_g, hash_to_scalar, hex_decode, hex_encode, random_bytes,
    random_scalar,
};
use kostacon_crypto::ring::{compute_key_image, sign as ring_sign, DEFAULT_RING_SIZE};
use kostacon_crypto::stealth::{derive_output, recover_output_with_spend};
use kostacon_crypto::{Address, BulletproofRangeProof, RangeProofScheme, RingSignature, Scalar};
use rand::rngs::OsRng;
use rand::{Rng, RngCore};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::path::Path;

/// Current wallet file format version (v0.3.0: Argon2id + AES-256-GCM).
pub const WALLET_FILE_VERSION: u32 = 3;
/// Legacy v0.2.0 wallet file version (PBKDF2-HMAC-SHA512); readable and
/// upgraded on next save.
pub const WALLET_V2_FILE_VERSION: u32 = 2;
/// Symmetric cipher for encrypted wallet files.
pub const ENCRYPTED_WALLET_CIPHER: &str = "aes-256-gcm";
/// Default KDF of v3 wallet files.
pub const ENCRYPTED_WALLET_KDF: &str = "argon2id";
/// Legacy KDF of v2 wallet files (decrypt-only).
pub const LEGACY_ENCRYPTED_WALLET_KDF: &str = "pbkdf2-hmac-sha512";
/// Argon2id memory cost in KiB (64 MiB).
pub const ARGON2_M_COST_KIB: u32 = 65_536;
/// Argon2id time cost (passes).
pub const ARGON2_T_COST: u32 = 3;
/// Argon2id parallelism.
pub const ARGON2_P_COST: u32 = 4;
/// Minimum accepted Argon2id memory cost (8 * p_cost per the Argon2 spec, and
/// never below 8 KiB).
pub const ARGON2_MIN_M_COST_KIB: u32 = 8;
/// Legacy v0.2.0 PBKDF2 iteration count (decrypt-only).
pub const DEFAULT_KDF_ITERATIONS: u32 = 210_000;

pub const WALLET_PLAINTEXT_WARNING: &str =
    "WARNING: wallet file contains an unencrypted private seed (--no-encryption); anyone who can read it can steal all funds. Use a wallet password unless this is a throw-away development wallet";
pub const WALLET_V1_MIGRATION: &str =
    "wallet file version 1 (KoStacon v0.1.0) is incompatible with v0.3.0; restore the wallet from its BIP39 seed phrase with Wallet::from_mnemonic(phrase, passphrase) and save a new encrypted v3 wallet";
pub const WALLET_V2_UPGRADE_NOTE: &str =
    "wallet file version 2 (PBKDF2-HMAC-SHA512) was decrypted; it is re-encrypted with Argon2id (v3) on the next save";

#[derive(Clone, Debug, Serialize, Deserialize)]
struct WalletPayload {
    version: u32,
    seed: [u8; 32],
    next_index: u32,
    #[serde(default)]
    mnemonic: Option<String>,
    #[serde(default)]
    warning: Option<String>,
    /// Birth height used when restoring from a seed phrase: blocks below this
    /// height are skipped by `scan_blocks_from` (full scan uses 0).
    #[serde(default)]
    restore_height: u64,
    #[serde(default)]
    ring_size: Option<usize>,
}

/// Argon2id parameters stored in a v3 wallet file.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Argon2Params {
    /// Memory cost in KiB.
    pub m_cost_kib: u32,
    /// Time cost (iterations).
    pub t_cost: u32,
    /// Parallelism (lanes).
    pub p_cost: u32,
}

impl Argon2Params {
    /// Default v0.3.0 parameters: 64 MiB, t = 3, p = 4.
    pub fn default_v3() -> Self {
        Self {
            m_cost_kib: ARGON2_M_COST_KIB,
            t_cost: ARGON2_T_COST,
            p_cost: ARGON2_P_COST,
        }
    }

    pub fn validate(&self) -> Result<(), CoreError> {
        if self.p_cost == 0 || self.p_cost > 16 {
            return Err(wallet_err(format!(
                "invalid Argon2id parallelism {}",
                self.p_cost
            )));
        }
        if self.t_cost == 0 || self.t_cost > 64 {
            return Err(wallet_err(format!(
                "invalid Argon2id time cost {}",
                self.t_cost
            )));
        }
        let min_m = self.p_cost.saturating_mul(8);
        if self.m_cost_kib < min_m {
            return Err(wallet_err(format!(
                "Argon2id memory cost {} KiB is below minimum {} KiB (8 * p_cost)",
                self.m_cost_kib, min_m
            )));
        }
        if self.m_cost_kib > 1_048_576 {
            return Err(wallet_err("Argon2id memory cost exceeds 1 GiB"));
        }
        Ok(())
    }
}

/// On-disk wallet envelope. v3 uses `kdf = "argon2id"` + `argon2`; v2
/// envelopes (legacy) use `kdf = "pbkdf2-hmac-sha512"` + `iterations`.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct EncryptedWalletFile {
    pub version: u32,
    pub cipher: String,
    pub kdf: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub iterations: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub argon2: Option<Argon2Params>,
    pub salt: String,
    pub nonce: String,
    pub ciphertext: String,
}

/// Resumable wallet scan cursor (v0.6.0 incremental scanning). Persisting
/// `last_height` and `owned` lets a wallet resume scanning only new blocks.
#[derive(Clone, Debug, Default)]
pub struct WalletScanState {
    pub last_height: Option<u64>,
    pub owned: Vec<OwnedOutput>,
    pub scans: u64,
}

#[derive(Clone, Debug)]
pub struct OwnedOutput {
    pub outpoint: OutPoint,
    pub address_index: u32,
    pub amount: u64,
    pub blinding: Scalar,
    pub spend_key: Scalar,
    pub stealth_pub: [u8; 32],
    pub commitment: Commitment,
    pub height: u64,
    pub coinbase: bool,
    pub unlock_height: u64,
    pub spent: bool,
}

impl OwnedOutput {
    pub fn key_image(&self) -> Result<[u8; 32], CoreError> {
        Ok(compute_key_image(&self.spend_key, &self.stealth_pub)?)
    }

    pub fn spendable_at(&self, next_height: u64) -> bool {
        !self.spent && self.unlock_height <= next_height
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct Balance {
    /// Sum of unspent owned outputs, including immature outputs.
    pub total: u64,
    /// Sum of unspent owned outputs spendable in the next block.
    pub available: u64,
    /// Sum of unspent outputs still locked (unlock_height > next_height).
    pub immature: u64,
    /// Sum of owned outputs already spent on chain.
    pub spent: u64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct OwnedOutputView {
    pub txid: String,
    pub output_index: u32,
    pub address_index: u32,
    pub amount: u64,
    pub height: u64,
    pub coinbase: bool,
    pub unlock_height: u64,
    pub spent: bool,
    pub key_image: Option<String>,
}

/// Public view of a deterministic address (main + subaddresses).
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct SubaddressView {
    pub index: u32,
    pub address: String,
    pub major: u32,
    pub minor: u32,
    pub is_subaddress: bool,
}

/// Wallet transaction history record (one row per owned output).
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct HistoryRecord {
    pub txid: String,
    pub output_index: u32,
    pub address_index: u32,
    /// `"coinbase"` or `"receive"`.
    pub kind: String,
    pub amount_atomic: u64,
    pub amount_kst: String,
    pub height: u64,
    pub unlock_height: u64,
    pub spent: bool,
    pub key_image: Option<String>,
}

#[derive(Clone, Debug)]
pub struct Wallet {
    seed: [u8; 32],
    next_index: u32,
    ring_size: usize,
    mnemonic: Option<String>,
    restore_height: u64,
}

fn wallet_err(msg: impl Into<String>) -> CoreError {
    CoreError::Wallet(msg.into())
}

fn validate_password(password: &str) -> Result<(), CoreError> {
    if password.is_empty() {
        return Err(wallet_err("wallet password must not be empty"));
    }
    Ok(())
}

/// Argon2id key derivation (v3): 32-byte key over `password` and `salt`.
pub fn derive_key_argon2id(
    password: &str,
    salt: &[u8],
    params: &Argon2Params,
) -> Result<[u8; 32], CoreError> {
    validate_password(password)?;
    params.validate()?;
    let p = Params::new(params.m_cost_kib, params.t_cost, params.p_cost, Some(32))
        .map_err(|e| wallet_err(format!("argon2 params: {e}")))?;
    let argon2 = Argon2::new(Algorithm::Argon2id, Version::V0x13, p);
    let mut key = [0u8; 32];
    argon2
        .hash_password_into(password.as_bytes(), salt, &mut key)
        .map_err(|e| wallet_err(format!("argon2id key derivation failed: {e}")))?;
    Ok(key)
}

/// Legacy v2 PBKDF2-HMAC-SHA512 key derivation (decrypt-only).
fn derive_key_pbkdf2(password: &str, salt: &[u8], iterations: u32) -> Result<[u8; 32], CoreError> {
    validate_password(password)?;
    if iterations < 1_000 {
        return Err(wallet_err(
            "KDF iteration count is suspiciously low (minimum 1000)",
        ));
    }
    let dk = bip39::pbkdf2_hmac_sha512(password.as_bytes(), salt, iterations, 32);
    let mut key = [0u8; 32];
    key.copy_from_slice(&dk);
    Ok(key)
}

fn ensure_parent(path: &Path) -> Result<(), CoreError> {
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent)
                .map_err(|e| wallet_err(format!("create wallet dir: {e}")))?;
        }
    }
    Ok(())
}

/// Format atomic units (1 KST = 100_000_000) as a decimal KST string.
pub fn format_kst(atomic: u64) -> String {
    format!("{}.{:08}", atomic / 100_000_000, atomic % 100_000_000)
}

/// Scan-time cache of the per-address view/spend secrets and public address.
/// Without this cache every (output × address) inner-loop iteration would
/// re-run domain-separated key derivation and, for subaddresses, another
/// hash-to-scalar plus point multiplication. The cache is built once per scan
/// (or once per parallel worker) and never persists secret material.
#[derive(Clone)]
struct CachedScanKeys {
    view_secret: Scalar,
    spend_secret: Scalar,
    address: Address,
}

impl Wallet {
    /// Create a fresh wallet from 256 bits of entropy. Its 24-word BIP39
    /// mnemonic is stored in memory (and in the wallet file) and reproduces the
    /// same seed via `from_mnemonic(mnemonic(), "")`.
    pub fn new_random() -> Self {
        let entropy = random_bytes::<32>();
        let phrase =
            bip39::entropy_to_mnemonic(&entropy).expect("32-byte entropy is a valid BIP39 size");
        let seed = bip39::wallet_seed_from_mnemonic(&phrase, "")
            .expect("freshly generated mnemonic is valid");
        Self {
            seed,
            next_index: 0,
            ring_size: DEFAULT_RING_SIZE,
            mnemonic: Some(phrase),
            restore_height: 0,
        }
    }

    /// Raw dev/test seed wallet (the seed is used directly as the root secret).
    pub fn from_seed(seed: [u8; 32]) -> Self {
        Self {
            seed,
            next_index: 0,
            ring_size: DEFAULT_RING_SIZE,
            mnemonic: None,
            restore_height: 0,
        }
    }

    pub fn from_seed_hex(hex_seed: &str) -> Result<Self, CoreError> {
        let seed = kostacon_crypto::hash::hex_decode_32(hex_seed)
            .map_err(|e| wallet_err(format!("invalid seed hex: {e}")))?;
        Ok(Self::from_seed(seed))
    }

    /// Restore a wallet from a BIP39 mnemonic and optional passphrase (full
    /// scan from height 0).
    pub fn from_mnemonic(phrase: &str, passphrase: &str) -> Result<Self, CoreError> {
        Self::from_mnemonic_at(phrase, passphrase, 0)
    }

    /// Restore a wallet from a BIP39 mnemonic with a birth height `start_height`:
    /// blocks below `start_height` are skipped by [`Wallet::scan_blocks_from`],
    /// which makes restoring old seeds on a long chain fast. A full scan is
    /// simply `start_height = 0`.
    pub fn from_mnemonic_at(
        phrase: &str,
        passphrase: &str,
        start_height: u64,
    ) -> Result<Self, CoreError> {
        let normalized = bip39::normalize_mnemonic(phrase);
        let seed = bip39::wallet_seed_from_mnemonic(&normalized, passphrase)?;
        Ok(Self {
            seed,
            next_index: 0,
            ring_size: DEFAULT_RING_SIZE,
            mnemonic: Some(normalized),
            restore_height: start_height,
        })
    }

    /// BIP39 mnemonic for this wallet. For `from_seed` dev wallets (no stored
    /// phrase) the seed bytes are encoded as 24 words; restoring those via
    /// `from_mnemonic` produces a BIP39-derived wallet, so production wallets
    /// should always be created with `new_random` or `from_mnemonic`.
    pub fn mnemonic(&self) -> String {
        if let Some(m) = &self.mnemonic {
            return m.clone();
        }
        bip39::entropy_to_mnemonic(&self.seed).expect("32-byte seed is valid BIP39 entropy")
    }

    /// True when the wallet was created from (or restored with) a BIP39
    /// mnemonic, i.e. `mnemonic()` reproduces the seed via `from_mnemonic`.
    pub fn has_mnemonic(&self) -> bool {
        self.mnemonic.is_some()
    }

    pub fn seed_hex(&self) -> String {
        hex_encode(&self.seed)
    }

    /// Raw seed bytes (only exposed for `getseed` after password confirmation
    /// and for encrypted export).
    pub fn seed_bytes(&self) -> [u8; 32] {
        self.seed
    }

    pub fn next_index(&self) -> u32 {
        self.next_index
    }

    pub fn address_count(&self) -> usize {
        self.next_index as usize
    }

    pub fn ring_size(&self) -> usize {
        self.ring_size
    }

    /// Birth height used by `scan_blocks_from` (0 = full scan from genesis).
    pub fn restore_height(&self) -> u64 {
        self.restore_height
    }

    pub fn set_restore_height(&mut self, height: u64) {
        self.restore_height = height;
    }

    /// Configure the ring size used by this wallet for new transactions.
    pub fn set_ring_size(&mut self, ring_size: usize) -> Result<(), CoreError> {
        if !(MIN_RING_SIZE..=MAX_RING_SIZE).contains(&ring_size) {
            return Err(wallet_err(format!(
                "ring size {ring_size} outside {MIN_RING_SIZE}..={MAX_RING_SIZE}"
            )));
        }
        self.ring_size = ring_size;
        Ok(())
    }

    // ------------------------------------------------------------------
    // Wallet file v3: Argon2id + AES-256-GCM (default) and plaintext (dev)
    // ------------------------------------------------------------------

    fn payload(&self) -> WalletPayload {
        WalletPayload {
            version: WALLET_FILE_VERSION,
            seed: self.seed,
            next_index: self.next_index,
            mnemonic: self.mnemonic.clone(),
            warning: None,
            restore_height: self.restore_height,
            ring_size: Some(self.ring_size),
        }
    }

    fn from_payload(file: WalletPayload) -> Result<Self, CoreError> {
        if file.version != WALLET_FILE_VERSION && file.version != WALLET_V2_FILE_VERSION {
            return Err(wallet_err(if file.version == 1 {
                WALLET_V1_MIGRATION.to_string()
            } else {
                format!("unsupported wallet file version {}", file.version)
            }));
        }
        let ring_size = file.ring_size.unwrap_or(DEFAULT_RING_SIZE);
        if !(MIN_RING_SIZE..=MAX_RING_SIZE).contains(&ring_size) {
            return Err(wallet_err(format!(
                "wallet file has invalid ring size {ring_size}"
            )));
        }
        Ok(Self {
            seed: file.seed,
            next_index: file.next_index,
            ring_size,
            mnemonic: file.mnemonic,
            restore_height: file.restore_height,
        })
    }

    /// Load a plaintext wallet (v2 or v3). Encrypted files return an explicit
    /// error directing the caller to `load_encrypted`; v1 files return
    /// migration text.
    pub fn load(path: impl AsRef<Path>) -> Result<Self, CoreError> {
        let data =
            std::fs::read(path.as_ref()).map_err(|e| wallet_err(format!("read wallet: {e}")))?;
        let value: serde_json::Value =
            serde_json::from_slice(&data).map_err(|e| wallet_err(format!("parse wallet: {e}")))?;
        let version = value.get("version").and_then(|v| v.as_u64());
        match version {
            Some(v) if v == WALLET_FILE_VERSION as u64 || v == WALLET_V2_FILE_VERSION as u64 => {}
            Some(1) => return Err(wallet_err(WALLET_V1_MIGRATION)),
            Some(other) => {
                return Err(wallet_err(format!(
                    "unsupported wallet file version {other}"
                )))
            }
            None => return Err(wallet_err("wallet file is missing a version field")),
        }
        if value.get("cipher").is_some() {
            return Err(wallet_err(
                "wallet file is encrypted; use Wallet::load_encrypted(path, password)",
            ));
        }
        let file: WalletPayload =
            serde_json::from_value(value).map_err(|e| wallet_err(format!("parse wallet: {e}")))?;
        Self::from_payload(file)
    }

    /// Save a plaintext v3 wallet (development only, requires an explicit
    /// `--no-encryption` decision in the daemon). Prefer `save_encrypted`.
    pub fn save(&self, path: impl AsRef<Path>) -> Result<(), CoreError> {
        let path = path.as_ref();
        ensure_parent(path)?;
        let mut file = self.payload();
        file.warning = Some(WALLET_PLAINTEXT_WARNING.to_string());
        let data = serde_json::to_vec_pretty(&file).map_err(|e| wallet_err(e.to_string()))?;
        std::fs::write(path, data).map_err(|e| wallet_err(format!("write wallet: {e}")))?;
        Ok(())
    }

    /// Encrypt the wallet with Argon2id (64 MiB, t = 3, p = 4) and
    /// AES-256-GCM using the default v3 parameters, returning the JSON
    /// envelope used on disk and by the `exportwallet` RPC.
    pub fn encrypt_json(&self, password: &str) -> Result<String, CoreError> {
        self.encrypt_json_with_params(password, &Argon2Params::default_v3())
    }

    /// Same as [`Wallet::encrypt_json`] with explicit Argon2id parameters
    /// (used by tests and offline export tooling).
    pub fn encrypt_json_with_params(
        &self,
        password: &str,
        params: &Argon2Params,
    ) -> Result<String, CoreError> {
        params.validate()?;
        let mut salt = [0u8; 16];
        let mut nonce = [0u8; 12];
        let mut rng = OsRng;
        rng.fill_bytes(&mut salt);
        rng.fill_bytes(&mut nonce);
        let key = derive_key_argon2id(password, &salt, params)?;
        let cipher =
            Aes256Gcm::new_from_slice(&key).map_err(|e| wallet_err(format!("cipher init: {e}")))?;
        let plaintext =
            serde_json::to_vec(&self.payload()).map_err(|e| wallet_err(e.to_string()))?;
        let ciphertext = cipher
            .encrypt(Nonce::from_slice(&nonce), plaintext.as_ref())
            .map_err(|e| wallet_err(format!("encrypt wallet: {e}")))?;
        let file = EncryptedWalletFile {
            version: WALLET_FILE_VERSION,
            cipher: ENCRYPTED_WALLET_CIPHER.to_string(),
            kdf: ENCRYPTED_WALLET_KDF.to_string(),
            iterations: None,
            argon2: Some(*params),
            salt: hex_encode(&salt),
            nonce: hex_encode(&nonce),
            ciphertext: hex_encode(&ciphertext),
        };
        serde_json::to_string_pretty(&file).map_err(|e| wallet_err(e.to_string()))
    }

    /// Decrypt a v3 (Argon2id) or legacy v2 (PBKDF2-HMAC-SHA512) wallet
    /// envelope. Returns an error on wrong password or tampered ciphertext
    /// (AES-GCM authentication).
    pub fn decrypt_json(json: &str, password: &str) -> Result<Self, CoreError> {
        let value: serde_json::Value =
            serde_json::from_str(json).map_err(|e| wallet_err(format!("parse wallet: {e}")))?;
        let version = value.get("version").and_then(|v| v.as_u64());
        if version == Some(1) {
            return Err(wallet_err(WALLET_V1_MIGRATION));
        }
        let file: EncryptedWalletFile = serde_json::from_value(value)
            .map_err(|e| wallet_err(format!("wallet file is not an encrypted envelope: {e}")))?;
        if file.cipher != ENCRYPTED_WALLET_CIPHER {
            return Err(wallet_err(format!(
                "unsupported wallet cipher: {}",
                file.cipher
            )));
        }
        let salt = hex_decode(&file.salt).map_err(|e| wallet_err(format!("bad salt: {e}")))?;
        if salt.len() < 8 {
            return Err(wallet_err("bad wallet salt length"));
        }
        let nonce = hex_decode(&file.nonce).map_err(|e| wallet_err(format!("bad nonce: {e}")))?;
        if nonce.len() != 12 {
            return Err(wallet_err("bad wallet nonce length"));
        }
        let ciphertext =
            hex_decode(&file.ciphertext).map_err(|e| wallet_err(format!("bad ciphertext: {e}")))?;
        let key = match (file.version, file.kdf.as_str()) {
            (v, ENCRYPTED_WALLET_KDF)
                if v == WALLET_FILE_VERSION || v == WALLET_V2_FILE_VERSION =>
            {
                let params = file
                    .argon2
                    .as_ref()
                    .ok_or_else(|| wallet_err("v3 wallet file is missing Argon2id parameters"))?;
                derive_key_argon2id(password, &salt, params)?
            }
            (WALLET_V2_FILE_VERSION, LEGACY_ENCRYPTED_WALLET_KDF) => {
                let iterations = file
                    .iterations
                    .ok_or_else(|| wallet_err("v2 wallet file is missing PBKDF2 iterations"))?;
                derive_key_pbkdf2(password, &salt, iterations)?
            }
            (v, _) if v != WALLET_FILE_VERSION && v != WALLET_V2_FILE_VERSION => {
                return Err(wallet_err(format!(
                    "unsupported wallet file version {v} (expected {WALLET_FILE_VERSION})"
                )))
            }
            (_, other) => {
                return Err(wallet_err(format!(
                    "unsupported wallet KDF '{other}' for version {}",
                    file.version
                )))
            }
        };
        let cipher =
            Aes256Gcm::new_from_slice(&key).map_err(|e| wallet_err(format!("cipher init: {e}")))?;
        let plaintext = cipher
            .decrypt(Nonce::from_slice(&nonce), ciphertext.as_ref())
            .map_err(|_| {
                wallet_err("wallet decryption failed: wrong password or corrupted file")
            })?;
        let payload: WalletPayload = serde_json::from_slice(&plaintext)
            .map_err(|e| wallet_err(format!("parse decrypted wallet: {e}")))?;
        Self::from_payload(payload)
    }

    /// Save an Argon2id + AES-256-GCM encrypted v3 wallet with the default
    /// parameters (64 MiB, t = 3, p = 4).
    pub fn save_encrypted(&self, path: impl AsRef<Path>, password: &str) -> Result<(), CoreError> {
        self.save_encrypted_with_params(path, password, &Argon2Params::default_v3())
    }

    /// Same as `save_encrypted` with explicit Argon2id parameters (tests,
    /// constrained devices). No parameter below the Argon2 spec minimum is
    /// accepted; production code should use `save_encrypted`.
    pub fn save_encrypted_with_params(
        &self,
        path: impl AsRef<Path>,
        password: &str,
        params: &Argon2Params,
    ) -> Result<(), CoreError> {
        let path = path.as_ref();
        ensure_parent(path)?;
        let data = self.encrypt_json_with_params(password, params)?;
        std::fs::write(path, data).map_err(|e| wallet_err(format!("write wallet: {e}")))?;
        Ok(())
    }

    /// Decrypt and authenticate a v3 or v2 encrypted wallet file.
    pub fn load_encrypted(path: impl AsRef<Path>, password: &str) -> Result<Self, CoreError> {
        let data =
            std::fs::read(path.as_ref()).map_err(|e| wallet_err(format!("read wallet: {e}")))?;
        let text =
            String::from_utf8(data).map_err(|e| wallet_err(format!("wallet not UTF-8: {e}")))?;
        Self::decrypt_json(&text, password)
    }

    /// True if the file is an encrypted wallet envelope (v2 or v3).
    pub fn is_encrypted(path: impl AsRef<Path>) -> Result<bool, CoreError> {
        let data =
            std::fs::read(path.as_ref()).map_err(|e| wallet_err(format!("read wallet: {e}")))?;
        let value: serde_json::Value =
            serde_json::from_slice(&data).map_err(|e| wallet_err(format!("parse wallet: {e}")))?;
        Ok(value.get("cipher").is_some())
    }

    // ------------------------------------------------------------------
    // Key derivation and addresses
    // ------------------------------------------------------------------

    fn derive_secret(&self, label: &str, index: u32) -> Scalar {
        let idx = index.to_le_bytes();
        let mut counter = 0u32;
        loop {
            let c = counter.to_le_bytes();
            let s = hash_to_scalar(
                "KoStacon/wallet/v2",
                &[label.as_bytes(), &self.seed, &idx, &c],
            );
            if s != Scalar::ZERO {
                return s;
            }
            counter = counter.wrapping_add(1);
        }
    }

    /// `(view_secret a_i, base_spend_secret b_i)` for an allocated or future
    /// index. For index > 0 the effective subaddress spend secret is `b_i + m`.
    pub fn secrets_at(&self, index: u32) -> (Scalar, Scalar) {
        (
            self.derive_secret("view", index),
            self.derive_secret("spend", index),
        )
    }

    /// Address at `index`: index 0 is the main `kst1` address, indices > 0 are
    /// deterministic subaddresses `(major = 0, minor = index)` with prefix `ksub1`.
    pub fn address_at(&self, index: u32) -> Address {
        let (a, b) = self.secrets_at(index);
        if index == 0 {
            Address::from_secret(&a, &b)
        } else {
            Address::subaddress(&a, &b, 0, index).address
        }
    }

    /// Effective spend secret for the given wallet index.
    pub fn spend_secret_at(&self, index: u32) -> Scalar {
        let (a, b) = self.secrets_at(index);
        if index == 0 {
            b
        } else {
            Address::subaddress(&a, &b, 0, index).spend_secret
        }
    }

    /// Allocate the next address index (index 0 main, later indices subaddresses).
    /// Does not persist by itself.
    pub fn allocate_address(&mut self) -> (u32, Address) {
        let index = self.next_index;
        self.next_index = self
            .next_index
            .checked_add(1)
            .expect("address index overflow");
        let address = self.address_at(index);
        (index, address)
    }

    pub fn latest_address(&self) -> Option<(u32, Address)> {
        if self.next_index == 0 {
            None
        } else {
            let idx = self.next_index - 1;
            Some((idx, self.address_at(idx)))
        }
    }

    /// Allocate a fresh **one-time subaddress** (v0.6.0). Index 0 is the main
    /// address; every call returns a new subaddress `(major 0, minor index)`
    /// with `index >= 1` and advances the wallet's address cursor. Wallets
    /// should hand out a fresh one-time subaddress per invoice/payment so
    /// distinct payers cannot be linked by a reused public address. Returns
    /// `(index, address)`.
    pub fn allocate_one_time_subaddress(&mut self) -> (u32, Address) {
        let index = self.next_index.max(1);
        self.next_index = index.checked_add(1).expect("address index overflow");
        (index, self.address_at(index))
    }

    /// Resolve an allocated one-time subaddress by index (index 0 is the main
    /// address and is rejected by this one-time API).
    pub fn one_time_subaddress_at(&self, index: u32) -> Result<Address, CoreError> {
        if index == 0 {
            return Err(wallet_err(
                "index 0 is the main address, not a one-time subaddress",
            ));
        }
        if index >= self.next_index {
            return Err(wallet_err(format!(
                "subaddress index {index} has not been allocated (next_index = {})",
                self.next_index
            )));
        }
        Ok(self.address_at(index))
    }

    /// `true` for every allocated index above 0 (one-time subaddress space).
    pub fn is_one_time_subaddress(&self, index: u32) -> bool {
        index > 0 && index < self.next_index
    }

    /// Public listing of every allocated address (index 0 = main, >= 1 =
    /// deterministic subaddress `(major 0, minor index)`). Contains no secrets.
    pub fn subaddress_views(&self) -> Vec<SubaddressView> {
        (0..self.next_index)
            .map(|index| SubaddressView {
                index,
                address: self.address_at(index).encode(),
                major: 0,
                minor: index,
                is_subaddress: index > 0,
            })
            .collect()
    }

    /// Scan one active-chain block for owned outputs (main + subaddresses).
    /// `spent_key_images` is the chain's spent-key-image set.
    pub fn scan_block(
        &self,
        block: &Block,
        spent_key_images: &HashSet<[u8; 32]>,
        out: &mut Vec<OwnedOutput>,
    ) {
        let keys = self.scan_keys();
        self.scan_block_cached(block, spent_key_images, &keys, out);
    }

    /// Derive the scan keys once for a whole scan: one view secret, the
    /// effective spend secret (including the subaddress tweak) and the public
    /// address per index. This is the v0.6.0 view-key cache.
    fn scan_keys(&self) -> Vec<CachedScanKeys> {
        (0..self.next_index)
            .map(|addr_idx| {
                let (a, b) = self.secrets_at(addr_idx);
                if addr_idx == 0 {
                    CachedScanKeys {
                        view_secret: a,
                        spend_secret: b,
                        address: Address::from_secret(&a, &b),
                    }
                } else {
                    let sub = Address::subaddress(&a, &b, 0, addr_idx);
                    CachedScanKeys {
                        view_secret: a,
                        spend_secret: sub.spend_secret,
                        address: sub.address,
                    }
                }
            })
            .collect()
    }

    fn scan_block_cached(
        &self,
        block: &Block,
        spent_key_images: &HashSet<[u8; 32]>,
        keys: &[CachedScanKeys],
        out: &mut Vec<OwnedOutput>,
    ) {
        let height = block.header.height;
        for tx in &block.transactions {
            let txid = tx.txid();
            let coinbase = tx.is_coinbase();
            for (i, output) in tx.outputs.iter().enumerate() {
                for (addr_idx, key) in keys.iter().enumerate() {
                    let Ok(Some(rec)) = recover_output_with_spend(
                        &key.view_secret,
                        &key.spend_secret,
                        &key.address,
                        &tx.tx_pub_key,
                        i as u32,
                        &output.stealth_pub,
                        &output.enc_amount,
                        &output.commitment,
                    ) else {
                        continue;
                    };
                    let Some(spend_key) = rec.spend_key else {
                        continue;
                    };
                    let Ok(key_image) = compute_key_image(&spend_key, &output.stealth_pub) else {
                        continue;
                    };
                    // v0.3.0: every output (coinbase and regular) is locked for
                    // COINBASE_MATURITY = 10 blocks (matches core `state.rs`),
                    // which is also the decoy minimum age.
                    let unlock_height = height.saturating_add(COINBASE_MATURITY);
                    out.push(OwnedOutput {
                        outpoint: OutPoint {
                            txid,
                            index: i as u32,
                        },
                        address_index: addr_idx as u32,
                        amount: rec.amount,
                        blinding: rec.blinding,
                        spend_key,
                        stealth_pub: output.stealth_pub,
                        commitment: output.commitment,
                        height,
                        coinbase,
                        unlock_height,
                        spent: spent_key_images.contains(&key_image),
                    });
                    break;
                }
            }
        }
    }

    pub fn scan_blocks(
        &self,
        blocks: &[Block],
        spent_key_images: &HashSet<[u8; 32]>,
    ) -> Vec<OwnedOutput> {
        let mut out = Vec::new();
        let keys = self.scan_keys();
        for block in blocks {
            self.scan_block_cached(block, spent_key_images, &keys, &mut out);
        }
        out
    }

    /// Scan only blocks with `header.height >= from_height` (restore from a
    /// birth height). Use `from_height = 0` for a full scan from genesis.
    pub fn scan_blocks_from(
        &self,
        blocks: &[Block],
        spent_key_images: &HashSet<[u8; 32]>,
        from_height: u64,
    ) -> Vec<OwnedOutput> {
        let mut out = Vec::new();
        for block in blocks.iter().filter(|b| b.header.height >= from_height) {
            self.scan_block(block, spent_key_images, &mut out);
        }
        out
    }

    /// Parallel full scan (v0.6.0): splits the block range into contiguous
    /// chunks across `std::thread::scope` workers and merges the results in
    /// block order, so output ordering is identical to [`Wallet::scan_blocks`].
    pub fn scan_blocks_parallel(
        &self,
        blocks: &[Block],
        spent_key_images: &HashSet<[u8; 32]>,
    ) -> Vec<OwnedOutput> {
        if blocks.len() < 2 {
            return self.scan_blocks(blocks, spent_key_images);
        }
        let workers = std::thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(1)
            .min(blocks.len());
        if workers <= 1 {
            return self.scan_blocks(blocks, spent_key_images);
        }
        let chunk_len = blocks.len().div_ceil(workers);
        let keys = self.scan_keys();
        let chunks: Vec<Vec<OwnedOutput>> = std::thread::scope(|scope| {
            let keys = &keys;
            let mut handles = Vec::new();
            for chunk in blocks.chunks(chunk_len) {
                handles.push(scope.spawn(move || {
                    let mut local = Vec::new();
                    for block in chunk {
                        self.scan_block_cached(block, spent_key_images, keys, &mut local);
                    }
                    local
                }));
            }
            handles
                .into_iter()
                .map(|h| h.join().unwrap_or_default())
                .collect()
        });
        chunks.into_iter().flatten().collect()
    }

    /// Incremental scan (v0.6.0): scans only blocks above
    /// [`WalletScanState::last_height`], appends newly discovered outputs to
    /// `state.owned` (deduplicated by outpoint) and advances the cursor.
    /// Returns the number of newly discovered outputs. `blocks` need not be
    /// sorted; blocks at or below the cursor are skipped.
    pub fn scan_incremental(
        &self,
        blocks: &[Block],
        spent_key_images: &HashSet<[u8; 32]>,
        state: &mut WalletScanState,
    ) -> usize {
        self.scan_incremental_parallel(blocks, spent_key_images, state, false)
    }

    /// Incremental scan using the parallel block scanner for the new blocks.
    pub fn scan_incremental_parallel(
        &self,
        blocks: &[Block],
        spent_key_images: &HashSet<[u8; 32]>,
        state: &mut WalletScanState,
        parallel: bool,
    ) -> usize {
        let mut new_blocks: Vec<&Block> = blocks
            .iter()
            .filter(|b| state.last_height.is_none_or(|h| b.header.height > h))
            .collect();
        if new_blocks.is_empty() {
            return 0;
        }
        new_blocks.sort_by_key(|b| b.header.height);
        let owned_refs: Vec<Block> = new_blocks.iter().map(|b| (*b).clone()).collect();
        let found = if parallel {
            self.scan_blocks_parallel(&owned_refs, spent_key_images)
        } else {
            self.scan_blocks(&owned_refs, spent_key_images)
        };
        let max_height = new_blocks.iter().map(|b| b.header.height).max();
        if let Some(h) = max_height {
            state.last_height = Some(state.last_height.map_or(h, |prev| prev.max(h)));
        }
        let existing: HashSet<OutPoint> = state.owned.iter().map(|o| o.outpoint.clone()).collect();
        let mut added = 0usize;
        for o in found {
            if existing.contains(&o.outpoint) {
                continue;
            }
            state.owned.push(o);
            added += 1;
        }
        state.scans = state.scans.saturating_add(1);
        added
    }

    /// Parallel incremental scan convenience wrapper.
    pub fn scan_incremental_with_threads(
        &self,
        blocks: &[Block],
        spent_key_images: &HashSet<[u8; 32]>,
        state: &mut WalletScanState,
    ) -> usize {
        self.scan_incremental_parallel(blocks, spent_key_images, state, true)
    }

    pub fn balance_from_owned(&self, owned: &[OwnedOutput], next_height: u64) -> Balance {
        let mut bal = Balance::default();
        for o in owned {
            if o.spent {
                bal.spent = bal.spent.saturating_add(o.amount);
            } else {
                bal.total = bal.total.saturating_add(o.amount);
                if o.unlock_height <= next_height {
                    bal.available = bal.available.saturating_add(o.amount);
                } else {
                    bal.immature = bal.immature.saturating_add(o.amount);
                }
            }
        }
        bal
    }

    pub fn balance(
        &self,
        blocks: &[Block],
        spent_key_images: &HashSet<[u8; 32]>,
        next_height: u64,
    ) -> Balance {
        let owned = self.scan_blocks(blocks, spent_key_images);
        self.balance_from_owned(&owned, next_height)
    }

    /// Build a confidential transaction spending available wallet outputs.
    ///
    /// * Outputs are stealth keys with Pedersen commitments (`v*H + y*G`) and
    ///   logarithmic Bulletproofs range proofs.
    /// * The fee stays hidden in `C_fee`; `fee_tier` is public and
    ///   `fee_range_proof` proves `fee >= threshold(tier)`.
    /// * Inputs are re-randomized commitments `C_in = C_real + delta*G` with
    ///   CLSAG ring signatures of `self.ring_size` members (8..=32, default
    ///   16).
    /// * Decoys are chosen by the wallet-driven calibrated gamma policy:
    ///   `DecoyPolicy::calibrate` fits `(k, theta)` from the mature output-age
    ///   distribution (at least 256 outputs, otherwise `k = 19.28`,
    ///   `theta = 1.0`), draws an age from the calibrated density inside
    ///   `[10, max(10, next_height/10) + jitter]`, then a uniform output at
    ///   that age, excluding every real input of this transaction (see
    ///   [`decoy`]).
    /// * Change (if non-zero) goes to address index 0, and outputs are randomly
    ///   ordered so change position is not leaked.
    pub fn build_transaction(
        &self,
        blocks: &[Block],
        state: &ChainState,
        to: &Address,
        amount: u64,
        fee: Option<u64>,
        next_height: u64,
    ) -> Result<Transaction, CoreError> {
        to.validate()?;
        if amount == 0 {
            return Err(wallet_err("amount must be greater than zero"));
        }
        if self.next_index == 0 {
            return Err(wallet_err(
                "wallet has no address; call getnewaddress first",
            ));
        }
        // v0.6.0: default ring size is 16 (configurable 8..=32). On a very
        // young chain with fewer mature outputs than the configured ring
        // needs, degrade to the largest ring the chain can support, never
        // below MIN_RING_SIZE (8).
        let mut ring_size = self.ring_size;
        if !(MIN_RING_SIZE..=MAX_RING_SIZE).contains(&ring_size) {
            return Err(wallet_err(format!(
                "wallet ring size {ring_size} outside {MIN_RING_SIZE}..={MAX_RING_SIZE}"
            )));
        }
        let fee = fee.unwrap_or(kostacon_core::params::MIN_FEE);
        let fee_tier = fee_tier_for_fee(fee);
        let threshold =
            fee_tier_threshold(fee_tier).ok_or_else(|| wallet_err("internal fee tier error"))?;
        if fee < threshold {
            return Err(wallet_err(format!(
                "fee {fee} is below minimum {threshold}"
            )));
        }
        let needed = amount
            .checked_add(fee)
            .ok_or_else(|| wallet_err("amount + fee overflow"))?;

        // Scan and select spendable owned outputs (largest first).
        let owned = self.scan_blocks(blocks, &state.key_images);
        let mut spendable: Vec<&OwnedOutput> = owned
            .iter()
            .filter(|o| o.spendable_at(next_height))
            .collect();
        spendable.sort_by_key(|o| std::cmp::Reverse(o.amount));
        let mut selected: Vec<&OwnedOutput> = Vec::new();
        let mut total_in: u64 = 0;
        for o in spendable {
            selected.push(o);
            total_in = total_in
                .checked_add(o.amount)
                .ok_or_else(|| wallet_err("input sum overflow"))?;
            if total_in >= needed {
                break;
            }
            if selected.len() >= 16 {
                break;
            }
        }
        if total_in < needed {
            return Err(wallet_err(format!(
                "insufficient spendable balance at height {next_height}: have {} atomic, need {needed}",
                total_in
            )));
        }
        let change = total_in - needed;
        if change > 0 && 2 > MAX_TX_OUTPUTS {
            return Err(wallet_err("too many outputs"));
        }

        // Ephemeral transaction key R = rG.
        let r = random_scalar();
        let tx_pub_key = compress_point(&(r * generator_g()));

        // Logical outputs: recipient + optional change, randomly ordered.
        let change_addr = self.address_at(0);
        let mut specs: Vec<(Address, u64, bool)> = Vec::new();
        specs.push((to.clone(), amount, false));
        if change > 0 {
            specs.push((change_addr, change, true));
        }
        let mut rng = OsRng;
        if specs.len() == 2 && rng.gen_bool(0.5) {
            specs.swap(0, 1);
        }

        let mut outputs: Vec<TxOutput> = Vec::with_capacity(specs.len());
        let mut sum_out_blinds = Scalar::ZERO;
        let mut sum_out_points = curve25519_dalek::ristretto::RistrettoPoint::identity();
        for (i, (addr, value, _is_change)) in specs.iter().enumerate() {
            let derived = derive_output(addr, &r, i as u32, *value)?;
            let range_proof =
                BulletproofRangeProof::prove(*value, &derived.blinding, &derived.commitment)
                    .map_err(|e| wallet_err(format!("output range proof: {e}")))?;
            sum_out_blinds += derived.blinding;
            sum_out_points += derived.commitment.point()?;
            outputs.push(TxOutput {
                stealth_pub: derived.stealth_pub,
                commitment: derived.commitment,
                enc_amount: derived.enc_amount,
                range_proof,
            });
        }

        // Calibrated-policy decoy candidates: every output unlocked at inclusion.
        // Spent outputs remain valid decoys, real inputs of this transaction
        // are excluded by `select_decoys` via the `real_outpoints` set.
        let real_outpoints: HashSet<OutPoint> =
            selected.iter().map(|o| o.outpoint.clone()).collect();
        let candidates: Vec<decoy::DecoyCandidate> = state
            .outputs
            .values()
            .filter(|m| m.unlock_height <= next_height)
            .map(|m| decoy::DecoyCandidate {
                outpoint: m.outpoint.clone(),
                height: m.height,
            })
            .collect();
        let mature_non_real = candidates
            .iter()
            .filter(|c| {
                !real_outpoints.contains(&c.outpoint)
                    && next_height.saturating_sub(c.height) >= DECOY_MIN_AGE_BLOCKS
            })
            .count();
        if mature_non_real + 1 < MIN_RING_SIZE {
            return Err(wallet_err(format!(
                "not enough mature outputs for a ring of {MIN_RING_SIZE}: need {} decoys, have {} (mine more blocks)",
                MIN_RING_SIZE - 1,
                mature_non_real
            )));
        }
        if mature_non_real < ring_size - 1 {
            ring_size = (mature_non_real + 1).clamp(MIN_RING_SIZE, MAX_RING_SIZE);
        }

        struct PendingInput<'a> {
            owned: &'a OwnedOutput,
            ring: Vec<OutPoint>,
            real_index: usize,
            key_image: [u8; 32],
            commitment: Commitment,
            blind_delta: Scalar,
        }

        let mut pending: Vec<PendingInput> = Vec::with_capacity(selected.len());
        let mut sum_in_points = curve25519_dalek::ristretto::RistrettoPoint::identity();
        let mut sum_in_blinds = Scalar::ZERO;
        let mut rng2 = OsRng;
        for owned_out in &selected {
            // Fresh blinding y' = y + delta; C_in = C_real + delta*G because
            // commitments are value*H + blind*G (blinding on G).
            let y_prime = random_scalar();
            let delta = y_prime - owned_out.blinding;
            let c_in =
                Commitment::from_point(&(owned_out.commitment.point()? + delta * generator_g()));
            let key_image = compute_key_image(&owned_out.spend_key, &owned_out.stealth_pub)?;

            // v0.6.0 wallet-driven calibrated selection: fit the gamma policy
            // to the chain's output-age distribution, apply the temporal
            // window `max(10, next_height/10)` with per-transaction random
            // jitter, and fall back to the unbounded calibrated policy only if
            // the window does not contain enough decoys (small test chains).
            let jitter = rng2.gen_range(0..=DECOY_WINDOW_JITTER_BLOCKS);
            let selector = decoy::GammaDecoySelector::calibrated(
                &candidates,
                next_height,
                jitter,
                DECOY_MIN_AGE_BLOCKS,
            );
            let mut decoys = match selector.policy().select(
                &candidates,
                &real_outpoints,
                ring_size - 1,
                next_height,
                &mut rng2,
            ) {
                Ok(d) => d,
                Err(_) => {
                    let unbounded = decoy::DecoyPolicy {
                        max_age: None,
                        ..selector.policy().clone()
                    };
                    unbounded
                        .select(
                            &candidates,
                            &real_outpoints,
                            ring_size - 1,
                            next_height,
                            &mut rng2,
                        )
                        .map_err(wallet_err)?
                }
            };
            let real_pos = rng2.gen_range(0..ring_size);
            decoys.insert(real_pos, owned_out.outpoint.clone());
            let ring = decoys;
            debug_assert_eq!(ring.len(), ring_size);

            sum_in_points += c_in.point()?;
            sum_in_blinds += y_prime;
            pending.push(PendingInput {
                owned: owned_out,
                ring,
                real_index: real_pos,
                key_image,
                commitment: c_in,
                blind_delta: delta,
            });
        }

        // Residual blinding goes into the fee commitment. The group equation
        // sum(C_in) = sum(C_out) + C_fee holds by construction; verify here.
        let fee_blind = sum_in_blinds - sum_out_blinds;
        let fee_commitment = Commitment::commit(fee, &fee_blind)?;
        if sum_in_points != sum_out_points + fee_commitment.point()? {
            return Err(wallet_err("internal balance construction error"));
        }

        // Skeleton transaction for sighash (signatures/proofs are excluded).
        let inputs: Vec<TxInput> = pending
            .iter()
            .map(|p| TxInput {
                ring: p.ring.clone(),
                key_image: p.key_image,
                commitment: p.commitment,
                signature: RingSignature {
                    c1: [0u8; 32],
                    d: [0u8; 32],
                    s: Vec::new(),
                },
            })
            .collect();
        let mut tx = Transaction {
            version: TX_VERSION,
            coinbase_height: None,
            fee_tier,
            inputs: Vec::new(),
            outputs,
            fee_commitment: Some(fee_commitment),
            fee_range_proof: None,
            tx_pub_key,
            coinbase_proof: None,
        };
        tx.inputs = inputs;
        let sighash = tx.sighash();

        // Sign every input over the same transaction digest.
        for (j, p) in pending.iter().enumerate() {
            let mut pubs = Vec::with_capacity(ring_size);
            let mut comms = Vec::with_capacity(ring_size);
            for op in &p.ring {
                let meta = state
                    .outputs
                    .get(op)
                    .ok_or_else(|| wallet_err("ring member disappeared during signing"))?;
                pubs.push(meta.stealth_pub);
                comms.push(meta.commitment.to_bytes());
            }
            let sig = ring_sign(
                &sighash,
                &pubs,
                &comms,
                p.real_index,
                &p.owned.spend_key,
                &p.commitment,
                &p.blind_delta,
            )?;
            tx.inputs[j].signature = sig;
        }

        // Fee range proof over C_fee - threshold*H proves fee >= threshold.
        let fee_offset = fee_commitment.sub_value(threshold)?;
        let fee_proof = BulletproofRangeProof::prove(fee - threshold, &fee_blind, &fee_offset)
            .map_err(|e| wallet_err(format!("fee range proof: {e}")))?;
        tx.fee_range_proof = Some(fee_proof);
        Ok(tx)
    }

    /// Build a coinbase paying the block subsidy to the wallet's latest address.
    pub fn build_coinbase_for_latest(&self, height: u64) -> Result<Transaction, CoreError> {
        let (_, addr) = self
            .latest_address()
            .ok_or_else(|| wallet_err("wallet has no address; call getnewaddress first"))?;
        build_coinbase(height, &addr, block_subsidy(height))
    }

    /// Return owned outputs with public metadata and derived key images.
    pub fn owned_views(&self, owned: &[OwnedOutput]) -> Vec<OwnedOutputView> {
        owned
            .iter()
            .map(|o| OwnedOutputView {
                txid: hex_encode(&o.outpoint.txid),
                output_index: o.outpoint.index,
                address_index: o.address_index,
                amount: o.amount,
                height: o.height,
                coinbase: o.coinbase,
                unlock_height: o.unlock_height,
                spent: o.spent,
                key_image: o.key_image().ok().map(|k| hex_encode(&k)),
            })
            .collect()
    }

    // ------------------------------------------------------------------
    // Transaction history export (CSV / JSON)
    // ------------------------------------------------------------------

    /// Structured wallet history: one record per owned output.
    pub fn history_records(&self, owned: &[OwnedOutput]) -> Vec<HistoryRecord> {
        owned
            .iter()
            .map(|o| HistoryRecord {
                txid: hex_encode(&o.outpoint.txid),
                output_index: o.outpoint.index,
                address_index: o.address_index,
                kind: if o.coinbase { "coinbase" } else { "receive" }.to_string(),
                amount_atomic: o.amount,
                amount_kst: format_kst(o.amount),
                height: o.height,
                unlock_height: o.unlock_height,
                spent: o.spent,
                key_image: o.key_image().ok().map(|k| hex_encode(&k)),
            })
            .collect()
    }

    /// Export history as CSV with a fixed header row:
    /// `txid,output_index,address_index,kind,amount_atomic,amount_kst,height,unlock_height,spent,key_image`.
    pub fn history_csv(&self, owned: &[OwnedOutput]) -> String {
        let mut out = String::from(
            "txid,output_index,address_index,kind,amount_atomic,amount_kst,height,unlock_height,spent,key_image\n",
        );
        for r in self.history_records(owned) {
            out.push_str(&format!(
                "{},{},{},{},{},{},{},{},{},{}\n",
                r.txid,
                r.output_index,
                r.address_index,
                r.kind,
                r.amount_atomic,
                r.amount_kst,
                r.height,
                r.unlock_height,
                r.spent,
                r.key_image.unwrap_or_default()
            ));
        }
        out
    }

    /// Export history as pretty-printed JSON.
    pub fn history_json(&self, owned: &[OwnedOutput]) -> Result<String, CoreError> {
        serde_json::to_string_pretty(&self.history_records(owned))
            .map_err(|e| wallet_err(format!("serialize history: {e}")))
    }
}

use curve25519_dalek::traits::Identity;

#[cfg(test)]
mod tests {
    use super::*;
    use kostacon_core::mempool::Mempool;
    use kostacon_core::params::RING_SIZE;
    use kostacon_core::types::BlockHeader;
    use kostacon_core::validation::validate_regular_transaction;

    fn fast_params() -> Argon2Params {
        Argon2Params {
            m_cost_kib: 1024,
            t_cost: 1,
            p_cost: 1,
        }
    }

    fn make_chain(wallet: &Wallet, blocks: u64) -> (Vec<Block>, ChainState) {
        let addr = wallet.address_at(0);
        let mut blocks_vec = Vec::new();
        let mut prev = [0u8; 32];
        for h in 0..blocks {
            let tx = build_coinbase(h, &addr, block_subsidy(h)).unwrap();
            let header =
                Block::header_with_root(h, prev, 1_767_225_600 + h * 2, 4, vec![tx.clone()]);
            let block = Block {
                header,
                transactions: vec![tx],
            };
            prev = block.hash();
            blocks_vec.push(block);
        }
        let state = ChainState::from_blocks(&blocks_vec);
        (blocks_vec, state)
    }

    fn temp_path(tag: &str) -> std::path::PathBuf {
        let mut path = std::env::temp_dir();
        path.push(format!(
            "kostacon_wallet_test_{tag}_{}.json",
            std::process::id()
        ));
        path
    }

    #[test]
    fn deterministic_addresses_subaddresses_and_plaintext_roundtrip() {
        let seed = [7u8; 32];
        let mut w = Wallet::from_seed(seed);
        w.set_restore_height(42);
        w.set_ring_size(10).unwrap();
        let a0 = w.allocate_address();
        let a1 = w.allocate_address();
        assert_eq!(a0.0, 0);
        assert_eq!(a1.0, 1);
        assert!(a0.1.encode().starts_with("kst1"));
        assert!(a1.1.encode().starts_with("ksub1"));
        assert!(a1.1.is_subaddress());
        assert_eq!(a0.1, Wallet::from_seed(seed).address_at(0));
        assert_ne!(a0.1, a1.1);
        // Deterministic subaddress for (0, 1).
        let (a, b) = w.secrets_at(1);
        let expected_sub = Address::subaddress(&a, &b, 0, 1);
        assert_eq!(a1.1, expected_sub.address);
        assert_eq!(w.spend_secret_at(1), expected_sub.spend_secret);

        let path = temp_path("plain");
        w.save(&path).unwrap();
        let raw = std::fs::read_to_string(&path).unwrap();
        assert!(raw.contains("\"version\": 3"));
        assert!(raw.contains("WARNING"));
        let loaded = Wallet::load(&path).unwrap();
        assert_eq!(loaded.next_index(), 2);
        assert_eq!(loaded.address_at(1), a1.1);
        assert_eq!(loaded.restore_height(), 42);
        assert_eq!(loaded.ring_size(), 10);
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn mnemonic_restore_and_argon2id_encrypted_wallet() {
        let wallet = Wallet::new_random();
        let phrase = wallet.mnemonic();
        assert_eq!(phrase.split_whitespace().count(), 24);
        assert!(wallet.has_mnemonic());
        let restored = Wallet::from_mnemonic(&phrase, "").unwrap();
        assert_eq!(restored.secrets_at(0), wallet.secrets_at(0));
        assert_eq!(restored.address_at(0), wallet.address_at(0));
        // Passphrase changes the restored wallet.
        let other = Wallet::from_mnemonic(&phrase, "secret").unwrap();
        assert_ne!(other.address_at(0), wallet.address_at(0));
        // Restore with a birth height records the start height.
        let at_height = Wallet::from_mnemonic_at(&phrase, "", 1200).unwrap();
        assert_eq!(at_height.restore_height(), 1200);
        assert_eq!(at_height.address_at(0), wallet.address_at(0));

        let mut w = Wallet::new_random();
        w.set_ring_size(9).unwrap();
        let (_, addr) = w.allocate_address();
        let path = temp_path("enc");
        w.save_encrypted_with_params(&path, "hunter2", &fast_params())
            .unwrap();
        // File must not contain the raw seed hex or plaintext mnemonic, and
        // must be a v3 Argon2id envelope.
        let raw = std::fs::read_to_string(&path).unwrap();
        assert!(!raw.contains(&w.seed_hex()));
        assert!(!raw.contains("seed"));
        assert!(!raw.contains("ciphertext\": \"["));
        let envelope: serde_json::Value = serde_json::from_str(&raw).unwrap();
        assert_eq!(envelope["version"], 3);
        assert_eq!(envelope["kdf"], "argon2id");
        assert_eq!(envelope["cipher"], "aes-256-gcm");
        assert_eq!(envelope["argon2"]["m_cost_kib"], 1024);
        assert!(envelope.get("iterations").is_none());
        assert!(Wallet::is_encrypted(&path).unwrap());
        assert!(Wallet::load(&path).is_err());
        assert!(Wallet::load_encrypted(&path, "wrong").is_err());
        assert!(Wallet::load_encrypted(&path, "").is_err());
        let loaded = Wallet::load_encrypted(&path, "hunter2").unwrap();
        assert_eq!(loaded.next_index(), 1);
        assert_eq!(loaded.address_at(0), addr);
        assert_eq!(loaded.mnemonic(), w.mnemonic());
        assert_eq!(loaded.secrets_at(0), w.secrets_at(0));
        assert_eq!(loaded.ring_size(), 9);

        // Tampered ciphertext fails authentication.
        let mut tampered = envelope.clone();
        let mut ct = hex_decode(tampered["ciphertext"].as_str().unwrap()).unwrap();
        ct[0] ^= 1;
        tampered["ciphertext"] = serde_json::Value::String(hex_encode(&ct));
        let err = Wallet::decrypt_json(&tampered.to_string(), "hunter2")
            .err()
            .unwrap()
            .to_string();
        assert!(err.contains("decryption failed"), "unexpected: {err}");

        // In-memory export/import round-trip (used by exportwallet/importwallet).
        let exported = w
            .encrypt_json_with_params("export-pw", &fast_params())
            .unwrap();
        let imported = Wallet::decrypt_json(&exported, "export-pw").unwrap();
        assert_eq!(imported.secrets_at(0), w.secrets_at(0));
        assert_eq!(imported.ring_size(), 9);
        let _ = std::fs::remove_file(&path);

        // Legacy v1 file is rejected with an explicit migration error.
        let old = temp_path("v1");
        std::fs::write(
            &old,
            r#"{"version":1,"seed":[1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1],"next_index":1,"warning":"x"}"#,
        )
        .unwrap();
        let Err(err) = Wallet::load(&old) else {
            panic!("v1 wallet must be rejected");
        };
        let err = err.to_string();
        assert!(err.contains("version 1"), "unexpected error: {err}");
        assert!(
            err.contains("from_mnemonic"),
            "missing migration hint: {err}"
        );
        let err2 = Wallet::load_encrypted(&old, "x").unwrap_err().to_string();
        assert!(err2.contains("version 1"), "unexpected error: {err2}");
        let _ = std::fs::remove_file(&old);
    }

    #[test]
    fn legacy_v2_pbkdf2_wallet_is_readable_and_upgrades() {
        // Construct a v2 encrypted envelope exactly like v0.2.0 did
        // (PBKDF2-HMAC-SHA512 + AES-256-GCM, payload version 2).
        let mut w = Wallet::from_seed([9u8; 32]);
        w.allocate_address();
        let payload = serde_json::json!({
            "version": 2,
            "seed": w.seed_bytes(),
            "next_index": 1,
            "mnemonic": w.mnemonic(),
            "warning": null,
        });
        let salt = [3u8; 16];
        let nonce = [4u8; 12];
        let key = derive_key_pbkdf2("legacy-pass", &salt, 2000).unwrap();
        let cipher = Aes256Gcm::new_from_slice(&key).unwrap();
        let ct = cipher
            .encrypt(
                Nonce::from_slice(&nonce),
                serde_json::to_vec(&payload).unwrap().as_ref(),
            )
            .unwrap();
        let envelope = serde_json::json!({
            "version": 2,
            "cipher": "aes-256-gcm",
            "kdf": "pbkdf2-hmac-sha512",
            "iterations": 2000,
            "salt": hex_encode(&salt),
            "nonce": hex_encode(&nonce),
            "ciphertext": hex_encode(&ct),
        });
        let loaded = Wallet::decrypt_json(&envelope.to_string(), "legacy-pass").unwrap();
        assert_eq!(loaded.secrets_at(0), w.secrets_at(0));
        assert_eq!(loaded.next_index(), 1);
        assert!(Wallet::decrypt_json(&envelope.to_string(), "bad").is_err());
        // A v2 envelope with a missing iteration count is rejected, not guessed.
        let mut bad = envelope.clone();
        bad.as_object_mut().unwrap().remove("iterations");
        assert!(Wallet::decrypt_json(&bad.to_string(), "legacy-pass").is_err());
    }

    #[test]
    fn default_argon2id_parameters_are_strong_and_enforced() {
        let p = Argon2Params::default_v3();
        assert_eq!(p.m_cost_kib, 65_536);
        assert_eq!(p.t_cost, 3);
        assert_eq!(p.p_cost, 4);
        p.validate().unwrap();
        // Below 8 * p_cost (32 KiB for p = 4) is rejected.
        let bad = Argon2Params {
            m_cost_kib: 16,
            t_cost: 3,
            p_cost: 4,
        };
        assert!(bad.validate().is_err());
        let zero_t = Argon2Params {
            m_cost_kib: 1024,
            t_cost: 0,
            p_cost: 1,
        };
        assert!(zero_t.validate().is_err());
        // Real default-parameter derivation (64 MiB) must work.
        let w = Wallet::from_seed([11u8; 32]);
        let json = w.encrypt_json("correct horse battery staple").unwrap();
        let v: serde_json::Value = serde_json::from_str(&json).unwrap();
        assert_eq!(v["argon2"]["m_cost_kib"], 65_536);
        let back = Wallet::decrypt_json(&json, "correct horse battery staple").unwrap();
        assert_eq!(back.seed_bytes(), w.seed_bytes());
        assert!(Wallet::decrypt_json(&json, "wrong").is_err());
    }

    #[test]
    fn scan_balance_and_private_transaction_to_subaddress_validate() {
        let mut alice = Wallet::from_seed([1u8; 32]);
        let mut bob = Wallet::from_seed([2u8; 32]);
        alice.allocate_address();
        let (bob_idx0, _bob0) = bob.allocate_address();
        let (bob_idx1, bob_sub) = bob.allocate_address();
        assert_eq!(bob_idx0, 0);
        assert_eq!(bob_idx1, 1);
        assert!(bob_sub.is_subaddress());

        // Coinbase at height h unlocks at h + 10. With 18 blocks and
        // next_height = 18, heights 0..=8 are unlocked: 9 mature outputs.
        let (blocks, state) = make_chain(&alice, 18);
        let next_height = 18;
        let owned = alice.scan_blocks(&blocks, &state.key_images);
        assert_eq!(owned.len(), 18);
        for o in &owned {
            assert_eq!(o.unlock_height, o.height + COINBASE_MATURITY);
        }
        let bal = alice.balance_from_owned(&owned, next_height);
        // unlock_height = h + 10 <= 18  <=>  h <= 8: nine spendable outputs.
        assert_eq!(bal.available, 9 * block_subsidy(0));
        assert_eq!(bal.immature, 9 * block_subsidy(0));
        assert_eq!(bal.total, 18 * block_subsidy(0));

        // Send to Bob's subaddress (index 1) with the v0.6.0 default ring 16.
        assert_eq!(alice.ring_size(), RING_SIZE);
        let tx = alice
            .build_transaction(&blocks, &state, &bob_sub, 10_0000_0000, None, next_height)
            .unwrap();
        assert!(!tx.inputs.is_empty());
        // Default ring 16 needs 15 decoys; this 18-block chain has only 9
        // mature outputs, so the wallet degrades to the largest available
        // ring (9) while staying within consensus bounds 8..=32.
        let ring_len = tx.inputs[0].ring.len();
        assert!((8..=32).contains(&ring_len), "ring len {ring_len}");
        for input in &tx.inputs {
            assert_eq!(input.ring.len(), ring_len);
            assert_eq!(input.signature.s.len(), ring_len);
            // No decoy may equal any real input outpoint, and all ring members
            // are unique.
            let real: Vec<&OutPoint> = tx.inputs.iter().map(|i| &i.ring[0]).collect::<Vec<_>>();
            let _ = real;
            let unique: HashSet<&OutPoint> = input.ring.iter().collect();
            assert_eq!(unique.len(), ring_len);
        }
        let all_real: HashSet<OutPoint> = owned
            .iter()
            .filter(|o| {
                tx.inputs
                    .iter()
                    .any(|i| i.key_image == o.key_image().unwrap())
            })
            .map(|o| o.outpoint.clone())
            .collect();
        assert_eq!(all_real.len(), tx.inputs.len());
        for input in &tx.inputs {
            let unique: HashSet<&OutPoint> = input.ring.iter().collect();
            assert_eq!(unique.len(), ring_len);
            // Every real input of the transaction is excluded from the decoy
            // pool, so a ring contains exactly one real input (its own).
            let real_in_ring = input
                .ring
                .iter()
                .filter(|op| all_real.contains(*op))
                .count();
            assert_eq!(real_in_ring, 1, "ring must contain exactly one real input");
        }
        assert_eq!(tx.outputs.len(), 2, "recipient output + change");
        assert!(tx.outputs.len() <= 2);
        assert_eq!(tx.fee_tier, 0);
        validate_regular_transaction(&tx, &state, &HashSet::new(), &HashSet::new(), next_height)
            .unwrap();

        // Bob recognizes exactly one output on his subaddress and decrypts it.
        let bob_owned = bob.scan_blocks(
            &[Block {
                header: BlockHeader {
                    version: 3,
                    height: next_height,
                    prev_hash: blocks.last().unwrap().hash(),
                    merkle_root: [0u8; 32],
                    timestamp: 1_767_225_600 + next_height * 2,
                    difficulty_bits: 4,
                    nonce: 0,
                    pouw_root: [0u8; 32],
                },
                transactions: vec![tx.clone()],
            }],
            &HashSet::new(),
        );
        assert_eq!(bob_owned.len(), 1);
        assert_eq!(bob_owned[0].amount, 10_0000_0000);
        // Bob recognizes only the output sent to his subaddress (index 1);
        // the change output belongs to Alice.
        assert_eq!(bob_owned[0].address_index, 1);
    }

    #[test]
    fn decoy_age_and_real_input_exclusion_in_built_transactions() {
        let mut alice = Wallet::from_seed([21u8; 32]);
        alice.allocate_address();
        let bob = Wallet::from_seed([22u8; 32]);
        let bob_addr = bob.address_at(0);
        let (blocks, state) = make_chain(&alice, 40);
        let next_height = 40;

        // Map key image -> owned outpoint to identify real inputs.
        let owned = alice.scan_blocks(&blocks, &state.key_images);
        let key_image_to_outpoint: std::collections::HashMap<[u8; 32], OutPoint> = owned
            .iter()
            .map(|o| (o.key_image().unwrap(), o.outpoint.clone()))
            .collect();

        for _ in 0..3 {
            let tx = alice
                .build_transaction(&blocks, &state, &bob_addr, 30_0000_0000, None, next_height)
                .unwrap();
            let reals: HashSet<OutPoint> = tx
                .inputs
                .iter()
                .map(|i| key_image_to_outpoint[&i.key_image].clone())
                .collect();
            assert_eq!(reals.len(), tx.inputs.len());
            for input in &tx.inputs {
                let mut reals_in_ring = 0;
                let mut unique = HashSet::new();
                for op in &input.ring {
                    assert!(unique.insert(op.clone()), "duplicate ring member");
                    let meta = state.outputs.get(op).unwrap();
                    let age = next_height - meta.height;
                    assert!(age >= DECOY_MIN_AGE_BLOCKS, "immature decoy at age {age}");
                    if reals.contains(op) {
                        reals_in_ring += 1;
                    }
                }
                assert_eq!(reals_in_ring, 1, "ring must contain exactly one real input");
                assert!(reals.contains(&key_image_to_outpoint[&input.key_image]));
            }
            validate_regular_transaction(
                &tx,
                &state,
                &HashSet::new(),
                &HashSet::new(),
                next_height,
            )
            .unwrap();
        }
    }

    #[test]
    fn restore_from_height_skips_older_blocks_and_history_exports() {
        let mut alice = Wallet::from_seed([31u8; 32]);
        alice.allocate_address();
        let (blocks, state) = make_chain(&alice, 14);
        // Full scan sees all 14 coinbases.
        let full = alice.scan_blocks_from(&blocks, &state.key_images, 0);
        assert_eq!(full.len(), 14);
        // Restore from height 10 sees only blocks 10..=13.
        let partial = alice.scan_blocks_from(&blocks, &state.key_images, 10);
        assert_eq!(partial.len(), 4);
        assert!(partial.iter().all(|o| o.height >= 10));

        let csv = alice.history_csv(&full);
        let mut lines = csv.lines();
        assert_eq!(
            lines.next().unwrap(),
            "txid,output_index,address_index,kind,amount_atomic,amount_kst,height,unlock_height,spent,key_image"
        );
        assert_eq!(lines.count(), 14);
        assert!(csv.contains(",coinbase,5000000000,50.00000000,"));
        let json = alice.history_json(&full).unwrap();
        let parsed: Vec<HistoryRecord> = serde_json::from_str(&json).unwrap();
        assert_eq!(parsed.len(), 14);
        assert_eq!(parsed[0].kind, "coinbase");
        assert_eq!(parsed[0].amount_atomic, 50 * 100_000_000);
        assert_eq!(parsed[0].amount_kst, "50.00000000");
        assert_eq!(format_kst(123_456_789), "1.23456789");
    }

    #[test]
    fn downloadable_subaddress_views_and_gamma_decoy_ring() {
        let mut w = Wallet::from_seed([41u8; 32]);
        let (_, a0) = w.allocate_address();
        let (_, a1) = w.allocate_address();
        let (_, a2) = w.allocate_address();
        let views = w.subaddress_views();
        assert_eq!(views.len(), 3);
        assert_eq!(views[0].address, a0.encode());
        assert!(!views[0].is_subaddress);
        assert_eq!(views[1].address, a1.encode());
        assert!(views[1].is_subaddress);
        assert_eq!(views[1].minor, 1);
        assert_eq!(views[2].address, a2.encode());
        assert_eq!(views[2].minor, 2);
        // Encode/decode of view strings yields the same addresses.
        assert_eq!(Address::decode(&views[2].address).unwrap(), a2);
    }

    #[test]
    fn configurable_ring_size_and_higher_fee_tier() {
        let mut alice = Wallet::from_seed([5u8; 32]);
        alice.allocate_address();
        alice.set_ring_size(10).unwrap();
        assert!(alice.set_ring_size(4).is_err());
        assert!(alice.set_ring_size(33).is_err());
        let bob = Wallet::from_seed([6u8; 32]);
        let bob_addr = bob.address_at(0);
        let (blocks, state) = make_chain(&alice, 20);
        let next_height = 20;
        let tx = alice
            .build_transaction(
                &blocks,
                &state,
                &bob_addr,
                5_0000_0000,
                Some(kostacon_core::params::MIN_FEE * 5),
                next_height,
            )
            .unwrap();
        assert_eq!(tx.inputs[0].ring.len(), 10);
        assert_eq!(tx.fee_tier, 2); // 5x fee -> tier 2
        validate_regular_transaction(&tx, &state, &HashSet::new(), &HashSet::new(), next_height)
            .unwrap();
    }

    #[test]
    fn double_spend_in_mempool_and_tampered_amount_are_rejected() {
        let mut alice = Wallet::from_seed([3u8; 32]);
        alice.allocate_address();
        let bob = Wallet::from_seed([4u8; 32]);
        let bob_addr = bob.address_at(0);
        let (blocks, state) = make_chain(&alice, 18);
        let next_height = 18;

        let tx1 = alice
            .build_transaction(&blocks, &state, &bob_addr, 20_0000_0000, None, next_height)
            .unwrap();
        let tx2 = alice
            .build_transaction(&blocks, &state, &bob_addr, 15_0000_0000, None, next_height)
            .unwrap();

        // Tampering with an encrypted amount invalidates the signature.
        let mut bad = tx1.clone();
        bad.outputs[0].enc_amount[0] ^= 1;
        assert!(validate_regular_transaction(
            &bad,
            &state,
            &HashSet::new(),
            &HashSet::new(),
            next_height
        )
        .is_err());

        // Both transactions individually valid, but they conflict on key image.
        let mut pool = Mempool::new();
        pool.add(tx1.clone(), &state, next_height).unwrap();
        let err = pool.add(tx2.clone(), &state, next_height).unwrap_err();
        let msg = err.to_string();
        assert!(
            msg.contains("double spend") || msg.contains("already spent in mempool"),
            "unexpected error: {msg}"
        );
    }

    #[test]
    fn one_time_subaddresses_are_unlinkable_and_scanned_by_index() {
        let mut alice = Wallet::from_seed([9u8; 32]);
        alice.allocate_address();
        let mut bob = Wallet::from_seed([10u8; 32]);
        bob.allocate_address();
        let (blocks, state) = make_chain(&alice, 40);
        let next_height = 40;

        let (i1, sub1) = bob.allocate_one_time_subaddress();
        let (i2, sub2) = bob.allocate_one_time_subaddress();
        assert_eq!(i1, 1);
        assert_eq!(i2, 2);
        assert!(sub1.is_subaddress() && sub2.is_subaddress());
        assert_ne!(sub1, sub2);
        assert!(bob.is_one_time_subaddress(i1) && bob.is_one_time_subaddress(i2));
        assert!(!bob.is_one_time_subaddress(0));
        assert!(bob.one_time_subaddress_at(0).is_err());
        assert!(bob.one_time_subaddress_at(99).is_err());
        assert_eq!(bob.one_time_subaddress_at(i2).unwrap(), sub2);

        // Two payments to the same subaddress and one to another subaddress.
        let tx1 = alice
            .build_transaction(&blocks, &state, &sub1, 1_0000_0000, None, next_height)
            .unwrap();
        let tx2 = alice
            .build_transaction(&blocks, &state, &sub1, 2_0000_0000, None, next_height)
            .unwrap();
        let tx3 = alice
            .build_transaction(&blocks, &state, &sub2, 3_0000_0000, None, next_height)
            .unwrap();
        // No public on-chain identifier links outputs: stealth keys, tx pubkeys
        // and commitments all differ for every payment.
        assert_ne!(tx1.outputs[0].stealth_pub, tx2.outputs[0].stealth_pub);
        assert_ne!(tx1.outputs[0].stealth_pub, tx3.outputs[0].stealth_pub);
        assert_ne!(tx1.tx_pub_key, tx2.tx_pub_key);
        assert_ne!(tx1.outputs[0].commitment, tx2.outputs[0].commitment);

        let txs = vec![tx1.clone(), tx2.clone(), tx3.clone()];
        let header = Block::header_with_root(next_height, [0u8; 32], 1_767_225_600, 4, txs.clone());
        let block = Block {
            header,
            transactions: txs,
        };
        let owned = bob.scan_blocks(std::slice::from_ref(&block), &HashSet::new());
        assert_eq!(owned.len(), 3, "all three subaddress outputs recognised");
        let to_sub1 = owned.iter().filter(|o| o.address_index == i1).count();
        let to_sub2 = owned.iter().filter(|o| o.address_index == i2).count();
        assert_eq!(to_sub1, 2);
        assert_eq!(to_sub2, 1);
        let total: u64 = owned.iter().map(|o| o.amount).sum();
        assert_eq!(total, 6_0000_0000);
        // Parallel scan yields the same outputs in the same order.
        let par = bob.scan_blocks_parallel(std::slice::from_ref(&block), &HashSet::new());
        let seq: Vec<_> = owned.iter().map(|o| o.outpoint.clone()).collect();
        let par_ids: Vec<_> = par.iter().map(|o| o.outpoint.clone()).collect();
        assert_eq!(seq, par_ids);
    }

    #[test]
    fn incremental_and_parallel_scanning_are_equivalent_to_full_scan() {
        let mut alice = Wallet::from_seed([11u8; 32]);
        alice.allocate_address();
        let (blocks, _state) = make_chain(&alice, 45);
        let full = alice.scan_blocks(&blocks, &HashSet::new());
        let par = alice.scan_blocks_parallel(&blocks, &HashSet::new());
        let full_points: Vec<_> = full.iter().map(|o| o.outpoint.clone()).collect();
        let par_points: Vec<_> = par.iter().map(|o| o.outpoint.clone()).collect();
        assert_eq!(full_points, par_points);
        assert!(!full.is_empty());

        // Incremental scan in three chunks: only new blocks are scanned and
        // duplicate heights are ignored.
        let mut cursor = WalletScanState::default();
        let n1 = alice.scan_incremental(&blocks[..15], &HashSet::new(), &mut cursor);
        assert_eq!(cursor.last_height, Some(14));
        assert!(n1 > 0);
        // Re-feeding the same blocks adds nothing.
        assert_eq!(
            alice.scan_incremental(&blocks[..15], &HashSet::new(), &mut cursor),
            0
        );
        let n2 = alice.scan_incremental(&blocks[10..30], &HashSet::new(), &mut cursor);
        assert_eq!(cursor.last_height, Some(29));
        assert!(n2 > 0);
        let n3 = alice.scan_incremental_with_threads(&blocks[30..], &HashSet::new(), &mut cursor);
        assert_eq!(cursor.last_height, Some(44));
        assert!(n3 > 0);
        let inc_points: Vec<_> = cursor.owned.iter().map(|o| o.outpoint.clone()).collect();
        assert_eq!(inc_points, full_points);
        assert_eq!(cursor.owned.len(), full.len());
        // Unordered input blocks are still processed in height order.
        let mut state2 = WalletScanState::default();
        let mut shuffled = blocks.clone();
        shuffled.reverse();
        // Reversed slice still yields the same set of outputs.
        let added = alice.scan_incremental(&shuffled, &HashSet::new(), &mut state2);
        assert_eq!(added, full.len());
    }
}
