//! Stateful multi-wallet manager used by every KoStacon UX frontend.
//!
//! Layout under `<data-dir>` (default `~/.kostacon`, override with
//! `KOSTACON_HOME`):
//! ```text
//! settings.json                 node URL, theme, language, auto-lock, colour
//! wallets/<name>/wallet.v3.json Argon2id + AES-256-GCM wallet file (unchanged format)
//! wallets/<name>/meta.json      public metadata (no secrets)
//! wallets/<name>/contacts.json  address book
//! ```
//! The wallet password is held only in an unlocked [`WalletSession`], wrapped
//! in [`crate::SecretString`] and zeroized on lock/drop. It is never written to
//! settings, metadata, logs or backups.

use crate::backup::{build_backup, open_backup};
use crate::chain::ChainClient;
use crate::contacts::{Contact, ContactBook, ContactDraft, ContactImportReport};
use crate::error::WalletError;
use crate::form::{validate_new_password, validate_send_atomic};
use crate::security::{constant_time_eq, unix_now, SecretString};
use crate::settings::{validate_node_url, validate_wallet_name, Settings, SettingsPatch, Theme};
use kostacon_core::params::MIN_FEE;
use kostacon_core::types::{Block, ChainState};
use kostacon_crypto::Address;
use kostacon_wallet::{Balance, HistoryRecord, Wallet};
use serde::{Deserialize, Serialize};
use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use zeroize::Zeroizing;

pub use crate::settings::DEFAULT_AUTOLOCK_SECS;
pub const WALLET_FORMAT: &str = "kostacon-wallet-v3";
pub const WALLET_FILE_NAME: &str = "wallet.v3.json";
pub const META_FILE_NAME: &str = "meta.json";
pub const CONTACTS_FILE_NAME: &str = "contacts.json";
pub const SETTINGS_FILE_NAME: &str = "settings.json";
/// Number of subaddresses pre-allocated on BIP39 restore (plus the main
/// address) so outputs received on freshly created subaddresses are found.
pub const RESTORE_ADDRESS_GAP: u32 = 20;
pub const MAX_RESTORE_ADDRESS_GAP: u32 = 500;
/// Explicit phrase required to disclose the seed phrase.
pub const SEED_CONFIRM_PHRASE: &str = "SHOW SEED";
/// Explicit phrase required to broadcast a transaction.
pub const SEND_CONFIRM_PHRASE: &str = "SEND";
pub const SEED_EXPORT_WARNING: &str = "The seed phrase and hex seed are bearer secrets: anyone who obtains them can spend every coin in this wallet. Never share, photograph, paste into a website/chat or log them. KoStacon support will never ask for this phrase.";

fn wallet_err(message: impl Into<String>) -> WalletError {
    WalletError::InvalidInput(message.into())
}

fn invalid_password_core(err: &kostacon_core::error::CoreError) -> bool {
    let text = err.to_string();
    text.contains("decryption failed") || text.contains("password")
}

fn io_context(context: &str, err: std::io::Error) -> WalletError {
    WalletError::Io(format!("{context}: {err}"))
}

/// Default data directory: `$KOSTACON_HOME`, else `$HOME/.kostacon` (or
/// `%USERPROFILE%\.kostacon` on Windows).
pub fn default_data_dir() -> Result<PathBuf, WalletError> {
    if let Some(custom) = std::env::var_os("KOSTACON_HOME") {
        if !custom.is_empty() {
            return Ok(PathBuf::from(custom));
        }
    }
    let home = std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .ok_or_else(|| {
            WalletError::InvalidInput("cannot determine home directory; set KOSTACON_HOME".into())
        })?;
    Ok(PathBuf::from(home).join(".kostacon"))
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct WalletMeta {
    pub name: String,
    pub created_at: u64,
    pub restore_height: u64,
    pub has_mnemonic: bool,
    pub encrypted: bool,
    pub address_count: u32,
    pub network: String,
    pub format: String,
}

impl WalletMeta {
    fn from_wallet(name: &str, wallet: &Wallet, created_at: u64) -> Self {
        Self {
            name: name.to_string(),
            created_at,
            restore_height: wallet.restore_height(),
            has_mnemonic: wallet.has_mnemonic(),
            encrypted: true,
            address_count: wallet.next_index(),
            network: "testnet".to_string(),
            format: WALLET_FORMAT.to_string(),
        }
    }
}

/// Public description of a wallet directory (never contains key material).
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct WalletSummary {
    pub name: String,
    pub created_at: u64,
    pub restore_height: u64,
    pub has_mnemonic: bool,
    pub encrypted: bool,
    pub address_count: u32,
    pub network: String,
    pub is_default: bool,
    pub is_active: bool,
    pub unlocked: bool,
}

/// Public view of one deterministic address.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct AddressInfo {
    pub index: u32,
    pub address: String,
    pub major: u32,
    pub minor: u32,
    pub is_subaddress: bool,
    pub is_current: bool,
}

/// A result of `seed_export`. Debug is redacted and the fields zeroize on drop.
pub struct SeedExport {
    mnemonic: Option<Zeroizing<String>>,
    seed_hex: Zeroizing<String>,
    restore_height: u64,
    encrypted_wallet: bool,
    has_mnemonic: bool,
}

impl fmt::Debug for SeedExport {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SeedExport")
            .field("mnemonic", &self.mnemonic.as_ref().map(|_| "[REDACTED]"))
            .field("seed_hex", &"[REDACTED]")
            .field("restore_height", &self.restore_height)
            .field("encrypted_wallet", &self.encrypted_wallet)
            .field("has_mnemonic", &self.has_mnemonic)
            .finish()
    }
}

impl SeedExport {
    pub fn mnemonic(&self) -> Option<&str> {
        self.mnemonic.as_deref().map(String::as_str)
    }

    pub fn seed_hex(&self) -> &str {
        self.seed_hex.as_str()
    }

    pub fn restore_height(&self) -> u64 {
        self.restore_height
    }

    pub fn encrypted_wallet(&self) -> bool {
        self.encrypted_wallet
    }

    pub fn has_mnemonic(&self) -> bool {
        self.has_mnemonic
    }

    pub fn warning(&self) -> &'static str {
        SEED_EXPORT_WARNING
    }
}

/// Non-secret summary of a successful sync/rescan.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct SyncSummary {
    /// Height of the synced active-chain tip.
    pub height: u64,
    pub balance: Balance,
    pub history: Vec<HistoryRecord>,
}

/// Result of a locally built and broadcast transaction.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct SendReceipt {
    pub txid: String,
    pub recipient: String,
    pub amount_atomic: u64,
    pub fee_atomic: u64,
    /// Chain height at which the transaction was built (the next block
    /// including it will have height `built_at_height + 1`).
    pub built_at_height: u64,
    pub status: String,
}

/// An unlocked wallet session. Holds the decrypted wallet and its password for
/// autosave; both are dropped/zeroized by `WalletManager::lock`.
pub struct WalletSession {
    name: String,
    wallet: Wallet,
    password: SecretString,
    created_at: u64,
    last_activity: Instant,
}

impl fmt::Debug for WalletSession {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("WalletSession")
            .field("name", &self.name)
            .field("wallet", &"[unlocked wallet]")
            .field("password", &self.password)
            .field("autolock", &self.last_activity)
            .finish()
    }
}

impl WalletSession {
    pub fn name(&self) -> &str {
        &self.name
    }

    fn touch(&mut self) {
        self.last_activity = Instant::now();
    }
}

struct ChainCache {
    blocks: Vec<Block>,
    state: ChainState,
}

/// Multi-wallet manager. Cheap to create; call [`WalletManager::open`] once per
/// process/frontend. Network access happens only through the [`ChainClient`]
/// passed to sync/send/rescan methods.
pub struct WalletManager {
    root: PathBuf,
    settings: Settings,
    active: Option<WalletSession>,
    chain_cache: Option<ChainCache>,
}

impl fmt::Debug for WalletManager {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("WalletManager")
            .field("root", &self.root)
            .field("active", &self.active.as_ref().map(|s| s.name.as_str()))
            .field("settings", &self.settings)
            .finish()
    }
}

fn write_private(path: &Path, data: &[u8]) -> Result<(), WalletError> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| io_context("create data directory", e))?;
    }
    fs::write(path, data).map_err(|e| io_context(&format!("write {}", path.display()), e))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(path, fs::Permissions::from_mode(0o600));
    }
    Ok(())
}

fn read_settings_file(path: &Path) -> Result<Settings, WalletError> {
    match fs::read(path) {
        Ok(bytes) => {
            let settings: Settings = serde_json::from_slice(&bytes)
                .map_err(|e| WalletError::InvalidInput(format!("parse {}: {e}", path.display())))?;
            settings.validate()?;
            Ok(settings)
        }
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(Settings::default()),
        Err(err) => Err(io_context(&format!("read {}", path.display()), err)),
    }
}

fn write_meta(root: &Path, name: &str, meta: &WalletMeta) -> Result<(), WalletError> {
    let path = root.join("wallets").join(name).join(META_FILE_NAME);
    let data = serde_json::to_vec_pretty(meta)?;
    write_private(&path, &data)
}

fn read_meta_or_default(root: &Path, name: &str, wallet_file: &Path) -> WalletMeta {
    let path = root.join("wallets").join(name).join(META_FILE_NAME);
    if let Ok(bytes) = fs::read(&path) {
        if let Ok(mut meta) = serde_json::from_slice::<WalletMeta>(&bytes) {
            meta.name = name.to_string();
            return meta;
        }
    }
    WalletMeta {
        name: name.to_string(),
        created_at: 0,
        restore_height: 0,
        has_mnemonic: false,
        encrypted: Wallet::is_encrypted(wallet_file).unwrap_or(true),
        address_count: 0,
        network: "testnet".to_string(),
        format: WALLET_FORMAT.to_string(),
    }
}

fn wallet_file_for(root: &Path, name: &str) -> Result<PathBuf, WalletError> {
    validate_wallet_name(name)?;
    Ok(root.join("wallets").join(name).join(WALLET_FILE_NAME))
}

fn persist_wallet_files(
    root: &Path,
    name: &str,
    wallet: &Wallet,
    password: &str,
    created_at: u64,
) -> Result<WalletMeta, WalletError> {
    let dir = root.join("wallets").join(name);
    fs::create_dir_all(&dir).map_err(|e| io_context("create wallet directory", e))?;
    let encrypted = wallet
        .encrypt_json(password)
        .map_err(|e| WalletError::Core(e.to_string()))?;
    write_private(&dir.join(WALLET_FILE_NAME), encrypted.as_bytes())?;
    let meta = WalletMeta::from_wallet(name, wallet, created_at);
    write_meta(root, name, &meta)?;
    Ok(meta)
}

impl WalletManager {
    /// Open the data directory (creating it and default settings if needed).
    /// No wallet is unlocked and no network call is made.
    pub fn open(root: impl AsRef<Path>) -> Result<Self, WalletError> {
        let root = root.as_ref().to_path_buf();
        fs::create_dir_all(root.join("wallets"))
            .map_err(|e| io_context("create wallets directory", e))?;
        let settings = read_settings_file(&root.join(SETTINGS_FILE_NAME))?;
        Ok(Self {
            root,
            settings,
            active: None,
            chain_cache: None,
        })
    }

    /// Open the default data directory (`$KOSTACON_HOME` or `~/.kostacon`).
    pub fn open_default() -> Result<Self, WalletError> {
        Self::open(default_data_dir()?)
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn settings(&self) -> &Settings {
        &self.settings
    }

    pub fn settings_path(&self) -> PathBuf {
        self.root.join(SETTINGS_FILE_NAME)
    }

    /// Validate and persist a partial settings update. Changing the node URL
    /// invalidates the in-memory chain cache.
    pub fn update_settings(&mut self, patch: &SettingsPatch) -> Result<Settings, WalletError> {
        let mut candidate = self.settings.clone();
        patch.apply(&mut candidate)?;
        let node_changed = candidate.node_url != self.settings.node_url;
        self.save_settings_to(&candidate)?;
        self.settings = candidate;
        if node_changed {
            self.chain_cache = None;
        }
        if self.expire_if_idle() {
            // The new auto-lock value may already cover the idle time; the
            // session is locked immediately and the caller learns the setting
            // was still saved.
        }
        Ok(self.settings.clone())
    }

    fn save_settings_to(&self, settings: &Settings) -> Result<(), WalletError> {
        settings.validate()?;
        let data = serde_json::to_vec_pretty(settings)?;
        write_private(&self.root.join(SETTINGS_FILE_NAME), &data)
    }

    fn save_settings(&self) -> Result<(), WalletError> {
        self.save_settings_to(&self.settings)
    }

    pub fn wallet_directory(&self, name: &str) -> Result<PathBuf, WalletError> {
        validate_wallet_name(name)?;
        Ok(self.root.join("wallets").join(name))
    }

    pub fn wallet_path(&self, name: &str) -> Result<PathBuf, WalletError> {
        wallet_file_for(&self.root, name)
    }

    pub fn wallet_exists(&self, name: &str) -> bool {
        wallet_file_for(&self.root, name)
            .map(|p| p.is_file())
            .unwrap_or(false)
    }

    /// All wallet directories with public metadata, sorted by name.
    pub fn list_wallets(&self) -> Result<Vec<WalletSummary>, WalletError> {
        let wallets_dir = self.root.join("wallets");
        let mut names = Vec::new();
        let entries = match fs::read_dir(&wallets_dir) {
            Ok(entries) => entries,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(err) => return Err(io_context("read wallets directory", err)),
        };
        for entry in entries {
            let entry = entry.map_err(|e| io_context("read wallets directory entry", e))?;
            let path = entry.path();
            if !path.is_dir() {
                continue;
            }
            let Some(name) = entry.file_name().to_str().map(str::to_string) else {
                continue;
            };
            if validate_wallet_name(&name).is_err() {
                continue;
            }
            let file = path.join(WALLET_FILE_NAME);
            if !file.is_file() {
                continue;
            }
            names.push((name, file));
        }
        names.sort_by(|a, b| a.0.cmp(&b.0));
        let active_name = self.active.as_ref().map(|s| s.name.clone());
        Ok(names
            .into_iter()
            .map(|(name, file)| {
                let meta = read_meta_or_default(&self.root, &name, &file);
                WalletSummary {
                    is_active: active_name.as_deref() == Some(name.as_str()),
                    is_default: self.settings.default_wallet.as_deref() == Some(name.as_str()),
                    unlocked: active_name.as_deref() == Some(name.as_str()),
                    name,
                    created_at: meta.created_at,
                    restore_height: meta.restore_height,
                    has_mnemonic: meta.has_mnemonic,
                    encrypted: meta.encrypted,
                    address_count: meta.address_count,
                    network: meta.network,
                }
            })
            .collect())
    }

    /// Name of the current wallet: the unlocked one, else the configured
    /// default if its wallet file still exists.
    pub fn current_wallet_name(&self) -> Option<String> {
        if let Some(session) = &self.active {
            return Some(session.name.clone());
        }
        let name = self.settings.default_wallet.clone()?;
        if self.wallet_exists(&name) {
            Some(name)
        } else {
            None
        }
    }

    pub fn active_wallet_name(&self) -> Option<&str> {
        self.active.as_ref().map(|s| s.name.as_str())
    }

    pub fn is_unlocked(&self) -> bool {
        self.active.is_some()
    }

    /// True when no wallet session is unlocked. Note that a default wallet may
    /// exist while locked; use [`WalletManager::current_wallet_name`] for that.
    pub fn is_locked(&self) -> bool {
        self.active.is_none()
    }

    fn install_new_wallet(
        &mut self,
        name: &str,
        mut wallet: Wallet,
        password: &str,
        requested_created_at: Option<u64>,
    ) -> Result<WalletSummary, WalletError> {
        validate_wallet_name(name)?;
        if self.wallet_exists(name) {
            return Err(WalletError::WalletAlreadyExists(name.to_string()));
        }
        validate_new_password(password).map_err(|e| wallet_err(e.message))?;
        if wallet.next_index() == 0 {
            wallet.allocate_address();
        }
        let created_at = requested_created_at.unwrap_or_else(unix_now);
        let meta = persist_wallet_files(&self.root, name, &wallet, password, created_at)?;
        self.activate_session(name, wallet, password, created_at);
        self.settings.default_wallet = Some(name.to_string());
        self.save_settings()?;
        Ok(WalletSummary {
            name: name.to_string(),
            created_at: meta.created_at,
            restore_height: meta.restore_height,
            has_mnemonic: meta.has_mnemonic,
            encrypted: meta.encrypted,
            address_count: meta.address_count,
            network: meta.network,
            is_default: true,
            is_active: true,
            unlocked: true,
        })
    }

    fn activate_session(&mut self, name: &str, wallet: Wallet, password: &str, created_at: u64) {
        self.active = Some(WalletSession {
            name: name.to_string(),
            wallet,
            password: SecretString::new(password),
            created_at,
            last_activity: Instant::now(),
        });
    }

    /// Create a new random wallet with a fresh 24-word BIP39 mnemonic and the
    /// main address allocated. The password policy is enforced; the wallet is
    /// left unlocked and becomes the default wallet.
    pub fn create_wallet(
        &mut self,
        name: &str,
        password: &str,
    ) -> Result<WalletSummary, WalletError> {
        validate_wallet_name(name)?;
        validate_new_password(password).map_err(|e| wallet_err(e.message))?;
        if self.wallet_exists(name) {
            return Err(WalletError::WalletAlreadyExists(name.to_string()));
        }
        let wallet = Wallet::new_random();
        self.install_new_wallet(name, wallet, password, None)
    }

    /// Restore a wallet from a BIP39 seed phrase. `address_gap` subaddresses
    /// (plus the main address) are allocated so existing outputs are found.
    /// `start_height = 0` means a full scan from genesis.
    pub fn restore_from_mnemonic(
        &mut self,
        name: &str,
        phrase: &str,
        passphrase: &str,
        start_height: u64,
        password: &str,
        address_gap: u32,
    ) -> Result<WalletSummary, WalletError> {
        validate_wallet_name(name)?;
        validate_new_password(password).map_err(|e| wallet_err(e.message))?;
        if self.wallet_exists(name) {
            return Err(WalletError::WalletAlreadyExists(name.to_string()));
        }
        if address_gap > MAX_RESTORE_ADDRESS_GAP {
            return Err(wallet_err(format!(
                "address_gap must not exceed {MAX_RESTORE_ADDRESS_GAP}"
            )));
        }
        let mut wallet =
            Wallet::from_mnemonic_at(phrase, passphrase, start_height).map_err(|e| {
                WalletError::InvalidInput(format!("cannot restore from seed phrase: {e}"))
            })?;
        // Main address plus `address_gap` subaddresses.
        for _ in 0..=address_gap {
            wallet.allocate_address();
        }
        self.install_new_wallet(name, wallet, password, None)
    }

    /// Unlock a wallet (and make it the default). Decryption errors caused by
    /// a bad password are reported as [`WalletError::InvalidPassword`].
    pub fn unlock(&mut self, name: &str, password: &str) -> Result<WalletSummary, WalletError> {
        validate_wallet_name(name)?;
        let file = wallet_file_for(&self.root, name)?;
        if !file.is_file() {
            return Err(WalletError::WalletNotFound(name.to_string()));
        }
        let wallet = Wallet::load_encrypted(&file, password).map_err(|err| {
            if invalid_password_core(&err) {
                WalletError::InvalidPassword
            } else {
                WalletError::Core(err.to_string())
            }
        })?;
        let meta = read_meta_or_default(&self.root, name, &file);
        let created_at = if meta.created_at == 0 {
            unix_now()
        } else {
            meta.created_at
        };
        // Refresh public metadata without rewriting the encrypted wallet.
        let refreshed = WalletMeta::from_wallet(name, &wallet, created_at);
        let _ = write_meta(&self.root, name, &refreshed);
        self.activate_session(name, wallet, password, created_at);
        if self.settings.default_wallet.as_deref() != Some(name) {
            self.settings.default_wallet = Some(name.to_string());
            self.save_settings()?;
        }
        self.summary_for(name)
            .ok_or_else(|| WalletError::WalletNotFound(name.to_string()))
    }

    /// Alias for [`WalletManager::unlock`] used by "switch wallet" flows.
    pub fn switch_wallet(
        &mut self,
        name: &str,
        password: &str,
    ) -> Result<WalletSummary, WalletError> {
        self.unlock(name, password)
    }

    /// Lock the wallet and drop its decrypted material. Returns true if a
    /// session was actually unlocked. The wallet remains the default, so a
    /// later command can unlock it again with the password.
    pub fn lock(&mut self) -> bool {
        self.active.take().is_some()
    }

    /// Alias for [`WalletManager::lock`] (non-interactive CLI `close`).
    pub fn close(&mut self) -> bool {
        self.lock()
    }

    fn summary_for(&self, name: &str) -> Option<WalletSummary> {
        let file = wallet_file_for(&self.root, name).ok()?;
        if !file.is_file() {
            return None;
        }
        let meta = read_meta_or_default(&self.root, name, &file);
        let active = self.active.as_ref().is_some_and(|s| s.name == name);
        Some(WalletSummary {
            name: name.to_string(),
            created_at: meta.created_at,
            restore_height: meta.restore_height,
            has_mnemonic: meta.has_mnemonic,
            encrypted: meta.encrypted,
            address_count: meta.address_count,
            network: meta.network,
            is_default: self.settings.default_wallet.as_deref() == Some(name),
            is_active: active,
            unlocked: active,
        })
    }

    /// Permanently remove a wallet directory after verifying its password.
    /// The address book and backups inside that directory are removed too.
    /// Callers must collect explicit confirmation before calling this.
    pub fn remove_wallet(&mut self, name: &str, password: &str) -> Result<(), WalletError> {
        validate_wallet_name(name)?;
        let file = wallet_file_for(&self.root, name)?;
        if !file.is_file() {
            return Err(WalletError::WalletNotFound(name.to_string()));
        }
        Wallet::load_encrypted(&file, password).map_err(|err| {
            if invalid_password_core(&err) {
                WalletError::InvalidPassword
            } else {
                WalletError::Core(err.to_string())
            }
        })?;
        if self.active.as_ref().is_some_and(|s| s.name == name) {
            self.lock();
        }
        let dir = self.wallet_directory(name)?;
        fs::remove_dir_all(&dir).map_err(|e| io_context("remove wallet directory", e))?;
        if self.settings.default_wallet.as_deref() == Some(name) {
            self.settings.default_wallet = None;
            self.save_settings()?;
        }
        Ok(())
    }

    /// Verify a password against the unlocked session without dropping it.
    pub fn confirm_password(&mut self, password: &str) -> Result<(), WalletError> {
        self.require_unlocked()?;
        let session = self.active.as_ref().ok_or(WalletError::Locked)?;
        if !constant_time_eq(session.password.expose().as_bytes(), password.as_bytes()) {
            return Err(WalletError::InvalidPassword);
        }
        self.touch();
        Ok(())
    }

    fn touch(&mut self) {
        if let Some(session) = self.active.as_mut() {
            session.touch();
        }
    }

    fn require_unlocked(&mut self) -> Result<(), WalletError> {
        self.expire_if_idle();
        if self.active.is_some() {
            Ok(())
        } else if self.current_wallet_name().is_some() {
            Err(WalletError::Locked)
        } else {
            Err(WalletError::NoActiveWallet)
        }
    }

    /// Check the auto-lock timer against the current instant. Returns true if
    /// this call locked an idle session.
    pub fn expire_if_idle(&mut self) -> bool {
        self.check_autolock_at(Instant::now())
    }

    /// Deterministic variant of [`WalletManager::expire_if_idle`] for tests:
    /// `now` is compared with the last user activity in the active session.
    pub fn check_autolock_at(&mut self, now: Instant) -> bool {
        let secs = self.settings.autolock_secs;
        if secs == 0 {
            return false;
        }
        let expired = self.active.as_ref().is_some_and(|s| {
            now.saturating_duration_since(s.last_activity) >= Duration::from_secs(secs)
        });
        if expired {
            self.lock();
        }
        expired
    }

    /// Remaining time before auto-lock, or `None` when locked or disabled.
    pub fn autolock_remaining(&self) -> Option<Duration> {
        let secs = self.settings.autolock_secs;
        if secs == 0 {
            return None;
        }
        let session = self.active.as_ref()?;
        let limit = Duration::from_secs(secs);
        Some(limit.saturating_sub(session.last_activity.elapsed()))
    }

    /// Persist the active wallet after an address allocation and refresh meta.
    fn persist_active(&mut self) -> Result<(), WalletError> {
        let root = self.root.clone();
        let session = self.active.as_ref().ok_or(WalletError::Locked)?;
        let encrypted = session
            .wallet
            .encrypt_json(session.password.expose())
            .map_err(|e| WalletError::Core(e.to_string()))?;
        let dir = root.join("wallets").join(&session.name);
        write_private(&dir.join(WALLET_FILE_NAME), encrypted.as_bytes())?;
        let meta = WalletMeta::from_wallet(&session.name, &session.wallet, session.created_at);
        write_meta(&root, &session.name, &meta)
    }

    fn address_infos(&self, session: &WalletSession) -> Vec<AddressInfo> {
        let last = session.wallet.next_index().saturating_sub(1);
        session
            .wallet
            .subaddress_views()
            .into_iter()
            .map(|view| AddressInfo {
                index: view.index,
                address: view.address,
                major: view.major,
                minor: view.minor,
                is_subaddress: view.is_subaddress,
                is_current: view.index == last,
            })
            .collect()
    }

    /// All allocated addresses; the current receiving address is marked
    /// `is_current`. The CLI/GUI should call [`WalletManager::new_subaddress`]
    /// before displaying a fresh receive address when desired.
    pub fn addresses(&mut self) -> Result<Vec<AddressInfo>, WalletError> {
        self.require_unlocked()?;
        let session = self.active.as_ref().ok_or(WalletError::Locked)?;
        let infos = self.address_infos(session);
        self.touch();
        Ok(infos)
    }

    /// The current receiving address (the most recently allocated index).
    pub fn current_address(&mut self) -> Result<AddressInfo, WalletError> {
        self.require_unlocked()?;
        let session = self.active.as_ref().ok_or(WalletError::Locked)?;
        let mut infos = self.address_infos(session);
        let current = infos.pop().ok_or_else(|| {
            WalletError::Core("wallet has no address; create a subaddress first".into())
        })?;
        self.touch();
        Ok(current)
    }

    /// Allocate and persist the next deterministic subaddress.
    pub fn new_subaddress(&mut self) -> Result<AddressInfo, WalletError> {
        self.require_unlocked()?;
        let index = {
            let session = self.active.as_mut().ok_or(WalletError::Locked)?;
            let (index, _) = session.wallet.allocate_address();
            index
        };
        // If persistence fails, report the error rather than handing out an
        // address that might be lost on restart without the caller knowing.
        self.persist_active()?;
        self.touch();
        self.require_unlocked()?;
        let session = self.active.as_ref().ok_or(WalletError::Locked)?;
        self.address_infos(session)
            .into_iter()
            .find(|a| a.index == index)
            .ok_or_else(|| WalletError::Core("allocated address is missing".into()))
    }

    // ------------------------------------------------------------------
    // Backup / seed / password
    // ------------------------------------------------------------------

    /// Export an encrypted, checksummed backup JSON string. The backup has its
    /// own passphrase and does not expose the wallet session password.
    pub fn export_backup(&mut self, backup_password: &str) -> Result<String, WalletError> {
        self.require_unlocked()?;
        let session = self.active.as_ref().ok_or(WalletError::Locked)?;
        let file = build_backup(&session.wallet, &session.name, backup_password, unix_now())
            .map_err(|e| WalletError::Backup(e.to_string()))?;
        let json = serde_json::to_string_pretty(&file)?;
        self.touch();
        Ok(json)
    }

    /// Restore a wallet from a backup produced by [`WalletManager::export_backup`].
    /// The backup is verified and decrypted before any new files are written.
    /// `new_password` protects the new wallet file; it may differ from the
    /// backup passphrase.
    pub fn import_backup(
        &mut self,
        name: &str,
        backup_json: &str,
        backup_password: &str,
        new_password: &str,
    ) -> Result<WalletSummary, WalletError> {
        validate_wallet_name(name)?;
        validate_new_password(new_password).map_err(|e| wallet_err(e.message))?;
        if self.wallet_exists(name) {
            return Err(WalletError::WalletAlreadyExists(name.to_string()));
        }
        let (wallet, _info) = open_backup(backup_json, backup_password).map_err(|e| match e {
            WalletError::InvalidPassword => WalletError::InvalidPassword,
            other => WalletError::Backup(other.to_string()),
        })?;
        self.install_new_wallet(name, wallet, new_password, None)
    }

    /// Reveal the mnemonic and hex seed. Requires the exact session password in
    /// constant time and the explicit confirmation phrase [`SEED_CONFIRM_PHRASE`].
    /// The returned value is redacted in Debug and zeroizes on drop.
    pub fn seed_export(
        &mut self,
        password: &str,
        confirm_phrase: &str,
    ) -> Result<SeedExport, WalletError> {
        self.require_unlocked()?;
        if confirm_phrase.trim() != SEED_CONFIRM_PHRASE {
            return Err(WalletError::ConfirmationRequired(format!(
                "type '{SEED_CONFIRM_PHRASE}' to reveal the seed phrase"
            )));
        }
        let session = self.active.as_ref().ok_or(WalletError::Locked)?;
        if !constant_time_eq(session.password.expose().as_bytes(), password.as_bytes()) {
            return Err(WalletError::InvalidPassword);
        }
        let has_mnemonic = session.wallet.has_mnemonic();
        let export = SeedExport {
            mnemonic: has_mnemonic.then(|| Zeroizing::new(session.wallet.mnemonic())),
            seed_hex: Zeroizing::new(session.wallet.seed_hex()),
            restore_height: session.wallet.restore_height(),
            encrypted_wallet: true,
            has_mnemonic,
        };
        self.touch();
        Ok(export)
    }

    /// Change the wallet encryption password. The current password is verified
    /// and the new password must satisfy the onboarding policy. A failed write
    /// leaves the old encrypted wallet untouched.
    pub fn change_password(
        &mut self,
        current_password: &str,
        new_password: &str,
    ) -> Result<(), WalletError> {
        self.require_unlocked()?;
        validate_new_password(new_password).map_err(|e| wallet_err(e.message))?;
        let (name, wallet, created_at, encrypted) = {
            let session = self.active.as_ref().ok_or(WalletError::Locked)?;
            if !constant_time_eq(
                session.password.expose().as_bytes(),
                current_password.as_bytes(),
            ) {
                return Err(WalletError::InvalidPassword);
            }
            let encrypted = session
                .wallet
                .encrypt_json(new_password)
                .map_err(|e| WalletError::Core(e.to_string()))?;
            (
                session.name.clone(),
                session.wallet.clone(),
                session.created_at,
                encrypted,
            )
        };
        let dir = self.wallet_directory(&name)?;
        write_private(&dir.join(WALLET_FILE_NAME), encrypted.as_bytes())?;
        let meta = WalletMeta::from_wallet(&name, &wallet, created_at);
        write_meta(&self.root, &name, &meta)?;
        if let Some(session) = self.active.as_mut() {
            session.password = SecretString::new(new_password);
            session.touch();
        }
        Ok(())
    }

    // ------------------------------------------------------------------
    // Chain sync and local transaction building
    // ------------------------------------------------------------------

    fn rebuild_chain_cache(
        &mut self,
        chain: &dyn ChainClient,
        remote: u64,
    ) -> Result<(), WalletError> {
        let mut blocks = Vec::with_capacity(remote as usize + 1);
        let mut expected_prev = None;
        for height in 0..=remote {
            let block = chain.block(height)?;
            if block.header.height != height {
                return Err(WalletError::Chain(format!(
                    "node returned height {} while {height} was requested",
                    block.header.height
                )));
            }
            if let Some(prev) = expected_prev {
                if block.header.prev_hash != prev {
                    return Err(WalletError::Chain(format!(
                        "node active chain is not contiguous at height {height}"
                    )));
                }
            }
            expected_prev = Some(block.hash());
            blocks.push(block);
        }
        let state = ChainState::from_blocks(&blocks);
        self.chain_cache = Some(ChainCache { blocks, state });
        Ok(())
    }

    /// Bring the in-memory chain cache up to the node tip. A changed tip hash at
    /// an already cached height triggers a full rebuild (reorg-safe).
    fn refresh_chain(&mut self, chain: &dyn ChainClient) -> Result<(), WalletError> {
        let remote = chain.height()?;
        let mut cached = self.chain_cache.take();
        let tip_ok = if let Some(cache) = cached.as_ref() {
            if cache.state.height > remote {
                false
            } else {
                match chain.block(cache.state.height) {
                    Ok(block) => block.hash() == cache.state.tip_hash,
                    Err(_) => false,
                }
            }
        } else {
            false
        };
        if !tip_ok {
            cached = None;
        }
        let Some(mut cache) = cached else {
            return self.rebuild_chain_cache(chain, remote);
        };
        if cache.state.height < remote {
            let start = cache.state.height + 1;
            let mut pending = Vec::new();
            let mut prev = cache.state.tip_hash;
            let mut complete = true;
            for height in start..=remote {
                let block = chain.block(height)?;
                if block.header.height != height || block.header.prev_hash != prev {
                    complete = false;
                    break;
                }
                prev = block.hash();
                pending.push(block);
            }
            if complete {
                for block in pending {
                    cache.state.apply_block(&block);
                    cache.blocks.push(block);
                }
            } else {
                return self.rebuild_chain_cache(chain, remote);
            }
        }
        self.chain_cache = Some(cache);
        Ok(())
    }

    fn sync_internal(
        &mut self,
        chain: &dyn ChainClient,
        scan_from: Option<u64>,
        mut progress: Option<&mut dyn FnMut(u64, u64)>,
    ) -> Result<SyncSummary, WalletError> {
        self.require_unlocked()?;
        self.refresh_chain(chain)?;
        let summary = {
            let session = self.active.as_mut().ok_or(WalletError::Locked)?;
            let cache = self.chain_cache.as_ref().ok_or_else(|| {
                WalletError::Chain("internal error: chain cache was not built".into())
            })?;
            let start = scan_from.unwrap_or_else(|| session.wallet.restore_height());
            let eligible: Vec<&Block> = cache
                .blocks
                .iter()
                .filter(|b| b.header.height >= start)
                .collect();
            let total = eligible.len() as u64;
            if let Some(cb) = progress.as_mut() {
                cb(0, total);
            }
            let mut owned = Vec::new();
            for (i, block) in eligible.iter().enumerate() {
                session
                    .wallet
                    .scan_block(block, &cache.state.key_images, &mut owned);
                if let Some(cb) = progress.as_mut() {
                    cb(i as u64 + 1, total);
                }
            }
            let next_height = cache.state.height.saturating_add(1);
            let balance = session.wallet.balance_from_owned(&owned, next_height);
            let history = session.wallet.history_records(&owned);
            SyncSummary {
                height: cache.state.height,
                balance,
                history,
            }
        };
        self.touch();
        Ok(summary)
    }

    /// Sync and return balance, history and chain height.
    pub fn sync(&mut self, chain: &dyn ChainClient) -> Result<SyncSummary, WalletError> {
        self.sync_internal(chain, None, None)
    }

    /// Sync with a scan progress callback `(done_blocks, total_blocks)`.
    pub fn sync_with_progress(
        &mut self,
        chain: &dyn ChainClient,
        progress: &mut dyn FnMut(u64, u64),
    ) -> Result<SyncSummary, WalletError> {
        self.sync_internal(chain, None, Some(progress))
    }

    /// Current spendable/total balance after syncing with `chain`.
    pub fn balance(&mut self, chain: &dyn ChainClient) -> Result<Balance, WalletError> {
        Ok(self.sync(chain)?.balance)
    }

    /// Full wallet history after syncing with `chain`.
    pub fn history(&mut self, chain: &dyn ChainClient) -> Result<Vec<HistoryRecord>, WalletError> {
        Ok(self.sync(chain)?.history)
    }

    /// Re-scan blocks with height `>= from_height` (use `0` for a full scan),
    /// regardless of the wallet's stored restore height. This does not change
    /// the stored birth height or the allocated address set.
    pub fn rescan(
        &mut self,
        chain: &dyn ChainClient,
        from_height: u64,
        progress: &mut dyn FnMut(u64, u64),
    ) -> Result<SyncSummary, WalletError> {
        self.sync_internal(chain, Some(from_height), Some(progress))
    }

    /// Validate and locally build a transaction, broadcast it through `chain`,
    /// and return its txid. Requires the explicit `SEND` confirmation phrase.
    /// The wallet must be synced first; this method syncs automatically.
    pub fn send_transaction(
        &mut self,
        chain: &dyn ChainClient,
        to: &Address,
        amount_atomic: u64,
        fee_atomic: Option<u64>,
        confirmation: &str,
    ) -> Result<SendReceipt, WalletError> {
        self.require_unlocked()?;
        if confirmation.trim() != SEND_CONFIRM_PHRASE {
            return Err(WalletError::ConfirmationRequired(format!(
                "type '{SEND_CONFIRM_PHRASE}' to confirm sending funds"
            )));
        }
        let summary = self.sync_internal(chain, None, None)?;
        let fee = fee_atomic.unwrap_or(MIN_FEE);
        let validated =
            validate_send_atomic(&to.encode(), amount_atomic, fee, summary.balance.available)
                .map_err(|e| wallet_err(e.message))?;
        let built_at_height;
        let tx = {
            let session = self.active.as_ref().ok_or(WalletError::Locked)?;
            let cache = self.chain_cache.as_ref().ok_or_else(|| {
                WalletError::Chain("internal error: chain cache was not built".into())
            })?;
            built_at_height = cache.state.height;
            let next_height = cache.state.height.saturating_add(1);
            session
                .wallet
                .build_transaction(
                    &cache.blocks,
                    &cache.state,
                    &validated.address,
                    validated.amount_atomic,
                    Some(validated.fee_atomic),
                    next_height,
                )
                .map_err(|e| WalletError::Core(e.to_string()))?
        };
        let txid = chain.send_raw_transaction(&tx)?;
        self.touch();
        Ok(SendReceipt {
            txid,
            recipient: validated.address_string,
            amount_atomic: validated.amount_atomic,
            fee_atomic: validated.fee_atomic,
            built_at_height,
            status: "submitted".to_string(),
        })
    }

    // ------------------------------------------------------------------
    // Address book (per wallet, public metadata; available while locked)
    // ------------------------------------------------------------------

    /// Address book of the current wallet. A missing wallet or invalid name is
    /// an error; a missing contacts file is an empty book.
    pub fn contacts_book(&self) -> Result<ContactBook, WalletError> {
        let name = self
            .current_wallet_name()
            .ok_or(WalletError::NoActiveWallet)?;
        ContactBook::open(self.wallet_directory(&name)?.join(CONTACTS_FILE_NAME))
    }

    pub fn contacts(&self) -> Result<Vec<Contact>, WalletError> {
        Ok(self.contacts_book()?.contacts().to_vec())
    }

    pub fn contacts_add(&self, draft: &ContactDraft) -> Result<Contact, WalletError> {
        let mut book = self.contacts_book()?;
        book.add(draft)
    }

    pub fn contacts_edit(&self, id: u64, draft: &ContactDraft) -> Result<Contact, WalletError> {
        let mut book = self.contacts_book()?;
        book.edit(id, draft)
    }

    pub fn contacts_remove(&self, id: u64) -> Result<Contact, WalletError> {
        let mut book = self.contacts_book()?;
        book.remove(id)
    }

    pub fn contacts_export_json(&self) -> Result<String, WalletError> {
        self.contacts_book()?.export_json()
    }

    pub fn contacts_import_json(
        &self,
        json: &str,
        replace: bool,
    ) -> Result<ContactImportReport, WalletError> {
        let mut book = self.contacts_book()?;
        book.import_json(json, replace)
    }

    /// Change the default wallet name in settings without unlocking. Only
    /// valid when the wallet file exists.
    pub fn set_default_wallet(&mut self, name: &str) -> Result<(), WalletError> {
        validate_wallet_name(name)?;
        if !self.wallet_exists(name) {
            return Err(WalletError::WalletNotFound(name.to_string()));
        }
        if self.settings.default_wallet.as_deref() != Some(name) {
            self.settings.default_wallet = Some(name.to_string());
            self.save_settings()?;
        }
        Ok(())
    }

    /// Semantic settings helper for UI screens: apply an optional theme,
    /// language, auto-lock or colour change.
    pub fn set_theme(&mut self, theme: Theme) -> Result<(), WalletError> {
        self.update_settings(&SettingsPatch {
            theme: Some(theme),
            ..Default::default()
        })
        .map(|_| ())
    }

    pub fn set_language(&mut self, language: crate::i18n::Language) -> Result<(), WalletError> {
        self.update_settings(&SettingsPatch {
            language: Some(language),
            ..Default::default()
        })
        .map(|_| ())
    }

    pub fn set_autolock_secs(&mut self, secs: u64) -> Result<(), WalletError> {
        self.update_settings(&SettingsPatch {
            autolock_secs: Some(secs),
            ..Default::default()
        })
        .map(|_| ())
    }

    pub fn set_node_url(&mut self, url: &str) -> Result<(), WalletError> {
        let url = validate_node_url(url)?;
        self.update_settings(&SettingsPatch {
            node_url: Some(url),
            ..Default::default()
        })
        .map(|_| ())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    static COUNTER: AtomicU64 = AtomicU64::new(0);

    fn manager(dir: &tempfile::TempDir) -> WalletManager {
        let n = COUNTER.fetch_add(1, Ordering::Relaxed);
        WalletManager::open(dir.path().join(format!("kostacon-{n}"))).unwrap()
    }

    const PASSWORD: &str = "Correct-Horse-Battery-Staple-42!";

    #[test]
    fn create_wallet_persists_metadata_and_never_writes_the_password() {
        let dir = tempfile::tempdir().unwrap();
        let mut mgr = manager(&dir);
        let summary = mgr.create_wallet("main", PASSWORD).unwrap();
        assert_eq!(summary.name, "main");
        assert_eq!(summary.address_count, 1);
        assert!(summary.has_mnemonic);
        assert!(summary.encrypted);
        assert!(summary.unlocked);
        assert_eq!(mgr.current_address().unwrap().index, 0);
        assert!(mgr.wallet_exists("main"));

        // Settings and metadata must never contain the password or seed.
        for file in [
            "settings.json",
            "wallets/main/meta.json",
            "wallets/main/wallet.v3.json",
        ] {
            let bytes = fs::read(mgr.root().join(file)).unwrap();
            let text = String::from_utf8_lossy(&bytes);
            assert!(!text.contains(PASSWORD), "{file} leaked the password");
        }
        let wallet_text =
            fs::read_to_string(mgr.root().join("wallets/main/wallet.v3.json")).unwrap();
        let seed = mgr.seed_export(PASSWORD, SEED_CONFIRM_PHRASE).unwrap();
        assert!(!wallet_text.contains(seed.mnemonic().unwrap()));
        assert!(!wallet_text.contains(seed.seed_hex()));
        assert!(!format!("{seed:?}").contains(seed.seed_hex()));
        assert!(!format!("{seed:?}").contains("abandon"));
    }

    #[test]
    fn duplicate_wallet_name_is_rejected_without_touching_existing_files() {
        let dir = tempfile::tempdir().unwrap();
        let mut mgr = manager(&dir);
        mgr.create_wallet("main", PASSWORD).unwrap();
        let before = fs::read(mgr.wallet_path("main").unwrap()).unwrap();
        let err = mgr.create_wallet("main", PASSWORD).unwrap_err();
        assert!(matches!(err, WalletError::WalletAlreadyExists(_)));
        assert_eq!(fs::read(mgr.wallet_path("main").unwrap()).unwrap(), before);
    }

    #[test]
    fn lock_and_unlock_roundtrip_and_wrong_password_does_not_unlock() {
        let dir = tempfile::tempdir().unwrap();
        let mut mgr = manager(&dir);
        mgr.create_wallet("main", PASSWORD).unwrap();
        let address = mgr.current_address().unwrap().address;
        assert!(mgr.is_unlocked());
        assert!(mgr.lock());
        assert!(mgr.is_locked());
        assert!(!mgr.is_unlocked());
        assert!(matches!(mgr.current_address(), Err(WalletError::Locked)));

        // Wrong password must not replace the session or default wallet.
        assert!(matches!(
            mgr.unlock("main", "wrong-password-1!"),
            Err(WalletError::InvalidPassword)
        ));
        assert!(mgr.is_locked());

        let summary = mgr.unlock("main", PASSWORD).unwrap();
        assert!(summary.unlocked);
        assert_eq!(mgr.current_address().unwrap().address, address);
    }

    #[test]
    fn auto_lock_uses_measured_idle_time_and_can_be_disabled() {
        let dir = tempfile::tempdir().unwrap();
        let mut mgr = manager(&dir);
        mgr.create_wallet("main", PASSWORD).unwrap();
        mgr.set_autolock_secs(10).unwrap();
        let now = Instant::now();
        // No idle time has passed yet.
        assert!(!mgr.check_autolock_at(now));
        assert!(mgr.is_unlocked());
        // 9.9 s after the last activity the session stays unlocked.
        assert!(!mgr.check_autolock_at(now + Duration::from_millis(9_900)));
        assert!(mgr.is_unlocked());
        // Ten seconds or more locks and destroys the session.
        assert!(mgr.check_autolock_at(now + Duration::from_secs(10)));
        assert!(mgr.is_locked());
        // Locking an idle session twice is a no-op.
        assert!(!mgr.check_autolock_at(now + Duration::from_secs(20)));

        mgr.unlock("main", PASSWORD).unwrap();
        mgr.set_autolock_secs(0).unwrap();
        assert!(!mgr.check_autolock_at(Instant::now() + Duration::from_secs(86_400)));
        assert!(mgr.is_unlocked());
        assert!(mgr.autolock_remaining().is_none());
    }

    #[test]
    fn session_debug_never_contains_password_or_seed() {
        let dir = tempfile::tempdir().unwrap();
        let mut mgr = manager(&dir);
        mgr.create_wallet("main", PASSWORD).unwrap();
        let debug = format!("{:?}", mgr);
        assert!(!debug.contains(PASSWORD));
        assert!(debug.contains("main"));
        let session_debug = format!("{:?}", mgr.active.as_ref().unwrap());
        assert!(!session_debug.contains(PASSWORD));
        assert!(session_debug.contains("[unlocked wallet]"));
        assert!(session_debug.contains("[REDACTED]"));
    }

    #[test]
    fn weak_new_passwords_are_rejected_and_change_password_requires_current() {
        let dir = tempfile::tempdir().unwrap();
        let mut mgr = manager(&dir);
        assert!(matches!(
            mgr.create_wallet("weak", "short"),
            Err(WalletError::InvalidInput(_))
        ));
        mgr.create_wallet("main", PASSWORD).unwrap();
        assert!(matches!(
            mgr.change_password("wrong-current-1!", "Another-Strong-Pass-99!"),
            Err(WalletError::InvalidPassword)
        ));
        assert!(matches!(
            mgr.change_password(PASSWORD, "short"),
            Err(WalletError::InvalidInput(_))
        ));
        mgr.change_password(PASSWORD, "Another-Strong-Pass-99!")
            .unwrap();
        // Old password no longer opens the file; new one does.
        mgr.lock();
        assert!(matches!(
            mgr.unlock("main", PASSWORD),
            Err(WalletError::InvalidPassword)
        ));
        mgr.unlock("main", "Another-Strong-Pass-99!").unwrap();
        assert!(mgr.is_unlocked());
    }

    #[test]
    fn seed_export_requires_password_and_confirmation_phrase() {
        let dir = tempfile::tempdir().unwrap();
        let mut mgr = manager(&dir);
        mgr.create_wallet("main", PASSWORD).unwrap();
        assert!(matches!(
            mgr.seed_export(PASSWORD, "show"),
            Err(WalletError::ConfirmationRequired(_))
        ));
        assert!(matches!(
            mgr.seed_export("wrong-password-1!", SEED_CONFIRM_PHRASE),
            Err(WalletError::InvalidPassword)
        ));
        let reveal = mgr.seed_export(PASSWORD, SEED_CONFIRM_PHRASE).unwrap();
        let phrase = reveal.mnemonic().unwrap().to_string();
        assert_eq!(phrase.split_whitespace().count(), 24);
        assert_eq!(reveal.seed_hex().len(), 64);
        assert!(reveal.warning().contains("Never share"));
        assert!(reveal.has_mnemonic());
        // Locked wallets cannot export seeds.
        mgr.lock();
        assert!(matches!(
            mgr.seed_export(PASSWORD, SEED_CONFIRM_PHRASE),
            Err(WalletError::Locked)
        ));
    }

    #[test]
    fn address_book_is_per_wallet_and_multi_wallet_switching_works() {
        let dir = tempfile::tempdir().unwrap();
        let mut mgr = manager(&dir);
        let alice_phrase = Wallet::new_random().mnemonic();
        let alice_wallet = Wallet::from_mnemonic(&alice_phrase, "").unwrap();
        mgr.create_wallet("alice", PASSWORD).unwrap();
        let alice_addr = mgr.current_address().unwrap().address;
        let bob_addr = mgr.current_address().unwrap().address;
        mgr.contacts_add(&ContactDraft {
            name: "Bob".into(),
            address: bob_addr,
            note: "alice's own".into(),
        })
        .unwrap();
        assert_eq!(mgr.contacts().unwrap().len(), 1);

        mgr.create_wallet("bob", PASSWORD).unwrap();
        assert_eq!(mgr.current_wallet_name().as_deref(), Some("bob"));
        assert!(mgr.contacts().unwrap().is_empty());
        let names: Vec<String> = mgr
            .list_wallets()
            .unwrap()
            .into_iter()
            .map(|w| w.name)
            .collect();
        assert_eq!(names, vec!["alice", "bob"]);
        assert_eq!(mgr.list_wallets().unwrap()[0].address_count, 1);

        mgr.switch_wallet("alice", PASSWORD).unwrap();
        assert_eq!(mgr.current_wallet_name().as_deref(), Some("alice"));
        assert_eq!(mgr.contacts().unwrap()[0].name, "Bob");
        assert_eq!(mgr.current_address().unwrap().address, alice_addr);
        assert!(mgr
            .list_wallets()
            .unwrap()
            .iter()
            .any(|w| w.name == "bob" && !w.is_active));
        // The fixture wallet is unused except to prove seed-restored addresses
        // differ from the freshly generated wallet address.
        assert_ne!(alice_wallet.address_at(0).encode(), alice_addr);
    }
}
