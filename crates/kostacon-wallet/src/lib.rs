//! Deterministic embedded wallet (v0.2.0): BIP39 seed phrases, encrypted
//! storage, Monero-style subaddresses, scanning, balance and private tx building.
//!
//! Key derivation:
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
//! ## Wallet file v2
//! * `save_encrypted(path, password)` writes AES-256-GCM ciphertext with a
//!   PBKDF2-HMAC-SHA512 key (210,000 iterations, per-file random salt/nonce).
//! * `load_encrypted(path, password)` decrypts and authenticates it.
//! * `save`/`load` keep a plaintext v2 development format with an explicit
//!   warning; the daemon uses encryption whenever a wallet password is set.
//! * v0.1.0 wallet files (version 1) are rejected with an explicit migration
//!   error: restore from the BIP39 mnemonic via `Wallet::from_mnemonic` and
//!   save a v2 wallet.

pub mod bip39;

use aes_gcm::aead::{Aead, KeyInit};
use aes_gcm::{Aes256Gcm, Nonce};
use kostacon_core::builder::build_coinbase;
use kostacon_core::error::CoreError;
use kostacon_core::params::{
    block_subsidy, fee_tier_for_fee, fee_tier_threshold, COINBASE_MATURITY, MAX_RING_SIZE,
    MAX_TX_OUTPUTS, MIN_RING_SIZE, TX_VERSION,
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

pub const WALLET_FILE_VERSION: u32 = 2;
pub const DEFAULT_KDF_ITERATIONS: u32 = 210_000;
pub const ENCRYPTED_WALLET_CIPHER: &str = "aes-256-gcm";
pub const ENCRYPTED_WALLET_KDF: &str = "pbkdf2-hmac-sha512";
pub const WALLET_PLAINTEXT_WARNING: &str =
    "WARNING: wallet file contains an unencrypted private seed; protect it with filesystem permissions or full-disk encryption, or use Wallet::save_encrypted";
pub const WALLET_V1_MIGRATION: &str =
    "wallet file version 1 (KoStacon v0.1.0) is incompatible with v0.2.0; restore the wallet from its BIP39 seed phrase with Wallet::from_mnemonic(phrase, passphrase) and save a new v2 wallet";

#[derive(Clone, Debug, Serialize, Deserialize)]
struct WalletPayload {
    version: u32,
    seed: [u8; 32],
    next_index: u32,
    #[serde(default)]
    mnemonic: Option<String>,
    #[serde(default)]
    warning: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct EncryptedWalletFile {
    version: u32,
    cipher: String,
    kdf: String,
    iterations: u32,
    salt: String,
    nonce: String,
    ciphertext: String,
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
    /// Sum of unspent owned outputs, including immature coinbase outputs.
    pub total: u64,
    /// Sum of unspent owned outputs spendable in the next block.
    pub available: u64,
    /// Sum of unspent coinbase outputs still locked by maturity.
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

pub struct Wallet {
    seed: [u8; 32],
    next_index: u32,
    ring_size: usize,
    mnemonic: Option<String>,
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

fn derive_encryption_key(
    password: &str,
    salt: &[u8],
    iterations: u32,
) -> Result<[u8; 32], CoreError> {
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
        }
    }

    /// Raw dev/test seed wallet (the seed is used directly as the root secret).
    pub fn from_seed(seed: [u8; 32]) -> Self {
        Self {
            seed,
            next_index: 0,
            ring_size: DEFAULT_RING_SIZE,
            mnemonic: None,
        }
    }

    pub fn from_seed_hex(hex_seed: &str) -> Result<Self, CoreError> {
        let seed = kostacon_crypto::hash::hex_decode_32(hex_seed)
            .map_err(|e| wallet_err(format!("invalid seed hex: {e}")))?;
        Ok(Self::from_seed(seed))
    }

    /// Restore a wallet from a BIP39 mnemonic and optional passphrase.
    pub fn from_mnemonic(phrase: &str, passphrase: &str) -> Result<Self, CoreError> {
        let normalized = bip39::normalize_mnemonic(phrase);
        let seed = bip39::wallet_seed_from_mnemonic(&normalized, passphrase)?;
        Ok(Self {
            seed,
            next_index: 0,
            ring_size: DEFAULT_RING_SIZE,
            mnemonic: Some(normalized),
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

    pub fn seed_hex(&self) -> String {
        hex_encode(&self.seed)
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
    // Wallet file v2: plaintext (dev) and encrypted (recommended)
    // ------------------------------------------------------------------

    fn payload(&self) -> WalletPayload {
        WalletPayload {
            version: WALLET_FILE_VERSION,
            seed: self.seed,
            next_index: self.next_index,
            mnemonic: self.mnemonic.clone(),
            warning: None,
        }
    }

    fn from_payload(file: WalletPayload) -> Result<Self, CoreError> {
        if file.version != WALLET_FILE_VERSION {
            return Err(wallet_err(if file.version == 1 {
                WALLET_V1_MIGRATION.to_string()
            } else {
                format!("unsupported wallet file version {}", file.version)
            }));
        }
        Ok(Self {
            seed: file.seed,
            next_index: file.next_index,
            ring_size: DEFAULT_RING_SIZE,
            mnemonic: file.mnemonic,
        })
    }

    /// Load a plaintext v2 wallet. Encrypted files return an explicit error
    /// directing the caller to `load_encrypted`; v1 files return migration text.
    pub fn load(path: impl AsRef<Path>) -> Result<Self, CoreError> {
        let data =
            std::fs::read(path.as_ref()).map_err(|e| wallet_err(format!("read wallet: {e}")))?;
        let value: serde_json::Value =
            serde_json::from_slice(&data).map_err(|e| wallet_err(format!("parse wallet: {e}")))?;
        let version = value.get("version").and_then(|v| v.as_u64());
        if version != Some(WALLET_FILE_VERSION as u64) {
            return Err(wallet_err(match version {
                Some(1) => WALLET_V1_MIGRATION.to_string(),
                Some(other) => format!("unsupported wallet file version {other}"),
                None => "wallet file is missing a version field".to_string(),
            }));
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

    /// Save a plaintext v2 wallet (development convenience). Prefer
    /// `save_encrypted` for anything with value.
    pub fn save(&self, path: impl AsRef<Path>) -> Result<(), CoreError> {
        let path = path.as_ref();
        ensure_parent(path)?;
        let mut file = self.payload();
        file.warning = Some(WALLET_PLAINTEXT_WARNING.to_string());
        let data = serde_json::to_vec_pretty(&file).map_err(|e| wallet_err(e.to_string()))?;
        std::fs::write(path, data).map_err(|e| wallet_err(format!("write wallet: {e}")))?;
        Ok(())
    }

    /// Save an AES-256-GCM encrypted wallet with PBKDF2-HMAC-SHA512
    /// (`DEFAULT_KDF_ITERATIONS` iterations).
    pub fn save_encrypted(&self, path: impl AsRef<Path>, password: &str) -> Result<(), CoreError> {
        self.save_encrypted_with_iterations(path, password, DEFAULT_KDF_ITERATIONS)
    }

    /// Same as `save_encrypted` with an explicit KDF iteration count (tests).
    pub fn save_encrypted_with_iterations(
        &self,
        path: impl AsRef<Path>,
        password: &str,
        iterations: u32,
    ) -> Result<(), CoreError> {
        let path = path.as_ref();
        ensure_parent(path)?;
        let mut salt = [0u8; 16];
        let mut nonce = [0u8; 12];
        let mut rng = OsRng;
        rng.fill_bytes(&mut salt);
        rng.fill_bytes(&mut nonce);
        let key = derive_encryption_key(password, &salt, iterations)?;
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
            iterations,
            salt: hex_encode(&salt),
            nonce: hex_encode(&nonce),
            ciphertext: hex_encode(&ciphertext),
        };
        let data = serde_json::to_vec_pretty(&file).map_err(|e| wallet_err(e.to_string()))?;
        std::fs::write(path, data).map_err(|e| wallet_err(format!("write wallet: {e}")))?;
        Ok(())
    }

    /// Decrypt and authenticate a v2 encrypted wallet file.
    pub fn load_encrypted(path: impl AsRef<Path>, password: &str) -> Result<Self, CoreError> {
        let data =
            std::fs::read(path.as_ref()).map_err(|e| wallet_err(format!("read wallet: {e}")))?;
        let value: serde_json::Value =
            serde_json::from_slice(&data).map_err(|e| wallet_err(format!("parse wallet: {e}")))?;
        match value.get("version").and_then(|v| v.as_u64()) {
            Some(v) if v == WALLET_FILE_VERSION as u64 => {}
            Some(1) => return Err(wallet_err(WALLET_V1_MIGRATION)),
            Some(other) => {
                return Err(wallet_err(format!(
                    "unsupported wallet file version {other}"
                )))
            }
            None => return Err(wallet_err("wallet file is missing a version field")),
        }
        let file: EncryptedWalletFile = serde_json::from_value(value)
            .map_err(|e| wallet_err(format!("wallet file is not encrypted: {e}")))?;
        if file.cipher != ENCRYPTED_WALLET_CIPHER {
            return Err(wallet_err(format!(
                "unsupported wallet cipher: {}",
                file.cipher
            )));
        }
        if file.kdf != ENCRYPTED_WALLET_KDF {
            return Err(wallet_err(format!("unsupported wallet KDF: {}", file.kdf)));
        }
        let salt = hex_decode(&file.salt).map_err(|e| wallet_err(format!("bad salt: {e}")))?;
        let nonce = hex_decode(&file.nonce).map_err(|e| wallet_err(format!("bad nonce: {e}")))?;
        if nonce.len() != 12 {
            return Err(wallet_err("bad wallet nonce length"));
        }
        let ciphertext =
            hex_decode(&file.ciphertext).map_err(|e| wallet_err(format!("bad ciphertext: {e}")))?;
        let key = derive_encryption_key(password, &salt, file.iterations)?;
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

    /// True if the file is an encrypted v2 wallet.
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

    /// Scan one active-chain block for owned outputs (main + subaddresses).
    /// `spent_key_images` is the chain's spent-key-image set.
    pub fn scan_block(
        &self,
        block: &Block,
        spent_key_images: &HashSet<[u8; 32]>,
        out: &mut Vec<OwnedOutput>,
    ) {
        let height = block.header.height;
        for tx in &block.transactions {
            let txid = tx.txid();
            let coinbase = tx.is_coinbase();
            for (i, output) in tx.outputs.iter().enumerate() {
                for addr_idx in 0..self.next_index {
                    let (a, b) = self.secrets_at(addr_idx);
                    let addr = self.address_at(addr_idx);
                    let spend_secret = if addr_idx == 0 {
                        b
                    } else {
                        Address::subaddress(&a, &b, 0, addr_idx).spend_secret
                    };
                    let Ok(Some(rec)) = recover_output_with_spend(
                        &a,
                        &spend_secret,
                        &addr,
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
                    let unlock_height = if coinbase {
                        height.saturating_add(COINBASE_MATURITY)
                    } else {
                        height
                    };
                    out.push(OwnedOutput {
                        outpoint: OutPoint {
                            txid,
                            index: i as u32,
                        },
                        address_index: addr_idx,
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
        for block in blocks {
            self.scan_block(block, spent_key_images, &mut out);
        }
        out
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
    ///   CLSAG ring signatures of `self.ring_size` members (8..=16).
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
        let ring_size = self.ring_size;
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
        spendable.sort_by(|a, b| b.amount.cmp(&a.amount));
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

        // Ring member candidates: every output on chain unlocked at inclusion.
        // Spent outputs remain valid decoys.
        let eligible: Vec<OutPoint> = state
            .outputs
            .values()
            .filter(|m| m.unlock_height <= next_height)
            .map(|m| m.outpoint.clone())
            .collect();
        if eligible.len() < ring_size {
            return Err(wallet_err(format!(
                "not enough unlocked outputs for a ring of {ring_size}: have {} (mine more blocks)",
                eligible.len()
            )));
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

            let mut ring: Vec<OutPoint> = Vec::with_capacity(ring_size);
            while ring.len() < ring_size - 1 {
                let pick = &eligible[rng2.gen_range(0..eligible.len())];
                if pick == &owned_out.outpoint || ring.contains(pick) {
                    continue;
                }
                ring.push(pick.clone());
            }
            let real_pos = rng2.gen_range(0..ring_size);
            ring.insert(real_pos, owned_out.outpoint.clone());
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
}

use curve25519_dalek::traits::Identity;

#[cfg(test)]
mod tests {
    use super::*;
    use kostacon_core::mempool::Mempool;
    use kostacon_core::params::RING_SIZE;
    use kostacon_core::types::BlockHeader;
    use kostacon_core::validation::validate_regular_transaction;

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
        let loaded = Wallet::load(&path).unwrap();
        assert_eq!(loaded.next_index(), 2);
        assert_eq!(loaded.address_at(1), a1.1);
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn mnemonic_restore_and_encrypted_wallet() {
        let wallet = Wallet::new_random();
        let phrase = wallet.mnemonic();
        assert_eq!(phrase.split_whitespace().count(), 24);
        let restored = Wallet::from_mnemonic(&phrase, "").unwrap();
        assert_eq!(restored.secrets_at(0), wallet.secrets_at(0));
        assert_eq!(restored.address_at(0), wallet.address_at(0));
        // Passphrase changes the restored wallet.
        let other = Wallet::from_mnemonic(&phrase, "secret").unwrap();
        assert_ne!(other.address_at(0), wallet.address_at(0));

        let mut w = Wallet::new_random();
        w.set_ring_size(10).unwrap();
        let (_, addr) = w.allocate_address();
        let path = temp_path("enc");
        w.save_encrypted_with_iterations(&path, "hunter2", 2000)
            .unwrap();
        // File must not contain the raw seed hex or plaintext mnemonic.
        let raw = std::fs::read_to_string(&path).unwrap();
        assert!(!raw.contains(&w.seed_hex()));
        assert!(!raw.contains("seed"));
        assert!(Wallet::is_encrypted(&path).unwrap());
        assert!(Wallet::load(&path).is_err());
        assert!(Wallet::load_encrypted(&path, "wrong").is_err());
        let loaded = Wallet::load_encrypted(&path, "hunter2").unwrap();
        assert_eq!(loaded.next_index(), 1);
        assert_eq!(loaded.address_at(0), addr);
        assert_eq!(loaded.mnemonic(), w.mnemonic());
        assert_eq!(loaded.secrets_at(0), w.secrets_at(0));
        let _ = std::fs::remove_file(&path);

        // Legacy v1 file is rejected with an explicit migration error.
        let old = temp_path("v1");
        std::fs::write(
            &old,
            r#"{"version":1,"seed":[1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1],"next_index":1,"warning":"x"}"#,
        )
        .unwrap();
        let err = Wallet::load(&old)
            .err()
            .expect("v1 wallet must be rejected")
            .to_string();
        assert!(err.contains("version 1"), "unexpected error: {err}");
        assert!(
            err.contains("from_mnemonic"),
            "missing migration hint: {err}"
        );
        let _ = std::fs::remove_file(&old);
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

        // Heights 0..=8: 9 coinbases. At next_height=9, coinbases 0..=4 are
        // unlocked (unlock heights 5..=9), giving 5 unlocked ring candidates
        // but the default ring is 8, so use a height with 8+ unlocked outputs.
        let (blocks, state) = make_chain(&alice, 12);
        let next_height = 12;
        let owned = alice.scan_blocks(&blocks, &state.key_images);
        assert_eq!(owned.len(), 12);
        let bal = alice.balance_from_owned(&owned, next_height);
        assert_eq!(bal.available, 8 * block_subsidy(0));

        // Send to Bob's subaddress (index 1) with default ring size 8.
        assert_eq!(alice.ring_size(), RING_SIZE);
        let tx = alice
            .build_transaction(&blocks, &state, &bob_sub, 10_0000_0000, None, next_height)
            .unwrap();
        assert!(tx.inputs.len() >= 1);
        assert_eq!(tx.inputs[0].ring.len(), RING_SIZE);
        assert_eq!(tx.inputs[0].signature.s.len(), RING_SIZE);
        assert_eq!(tx.outputs.len(), 2);
        assert_eq!(tx.fee_tier, 0);
        validate_regular_transaction(&tx, &state, &HashSet::new(), &HashSet::new(), next_height)
            .unwrap();

        // Bob recognizes exactly one output on his subaddress and decrypts it.
        let bob_owned = bob.scan_blocks(
            &[Block {
                header: BlockHeader {
                    version: 2,
                    height: next_height,
                    prev_hash: blocks.last().unwrap().hash(),
                    merkle_root: [0u8; 32],
                    timestamp: 1_767_225_600 + next_height * 2,
                    difficulty_bits: 4,
                    nonce: 0,
                },
                transactions: vec![tx.clone()],
            }],
            &HashSet::new(),
        );
        assert_eq!(bob_owned.len(), 1);
        assert_eq!(bob_owned[0].amount, 10_0000_0000);
        assert_eq!(bob_owned[0].address_index, 1);
    }

    #[test]
    fn configurable_ring_size_and_higher_fee_tier() {
        let mut alice = Wallet::from_seed([5u8; 32]);
        alice.allocate_address();
        alice.set_ring_size(10).unwrap();
        assert!(alice.set_ring_size(4).is_err());
        assert!(alice.set_ring_size(17).is_err());
        let bob = Wallet::from_seed([6u8; 32]);
        let bob_addr = bob.address_at(0);
        let (blocks, state) = make_chain(&alice, 14);
        let next_height = 14;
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
        let (blocks, state) = make_chain(&alice, 12);
        let next_height = 12;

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
        assert!(
            err.to_string().contains("double spend"),
            "unexpected error: {err}"
        );
    }
}
