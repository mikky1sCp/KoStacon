//! KoStacon Wallet Core (v0.5.1) — the single local wallet engine shared by the
//! CLI, TUI, local GUI and RPC UX helpers.
//!
//! The crate does **not** implement new cryptography. All primitives, key
//! derivation, address encoding, transaction building and the v3 wallet file
//! format come unchanged from `kostacon-wallet` / `kostacon-crypto` /
//! `kostacon-core`. This layer adds:
//!
//! * multi-wallet storage under `<data-dir>/wallets/<name>/`;
//! * explicit locked/unlocked sessions with Argon2id-backed unlock, zeroized
//!   password material and an idle auto-lock timer;
//! * local chain sync through a small [`chain::ChainClient`] trait
//!   ([`chain::RpcChainClient`] in production, [`chain::MemoryChain`] in tests);
//! * balance, history, subaddress management, local transaction building and
//!   broadcast;
//! * checksummed encrypted backups and BIP39 restore;
//! * an address book, settings, payment URI parsing, QR generation, send-form
//!   validation, password strength estimation and EN/RU Fluent catalogs.
//!
//! The wallet never contacts a cloud service and performs no telemetry. The
//! only network traffic is JSON-RPC to the node URL configured by the user.

#![forbid(unsafe_code)]

pub mod backup;
pub mod chain;
pub mod contacts;
pub mod error;
pub mod form;
pub mod humanize;
pub mod i18n;
pub mod qr;
mod qr_tables;
pub mod security;
pub mod settings;
mod store;
#[cfg(feature = "test-support")]
mod test_rpc;
pub mod uri;

pub use backup::{BackupInfo, BACKUP_FORMAT, BACKUP_FORMAT_VERSION};
#[cfg(feature = "test-support")]
pub use chain::MemoryChain;
pub use chain::{ChainClient, RpcChainClient};
pub use contacts::{Contact, ContactBook, ContactDraft};
pub use error::WalletError;
pub use form::{
    format_atomic_kst, parse_kst_to_atomic, password_strength, validate_address, validate_mnemonic,
    validate_new_password, validate_send, validate_send_atomic, validate_send_with_fee, Field,
    FieldError, PasswordLabel, PasswordStrength, SendForm, ValidatedSend, ATOMIC_PER_KST,
    DUST_LIMIT_ATOMIC, MAX_PASSWORD_LEN, MIN_PASSWORD_LEN,
};
pub use humanize::{
    humanize_error, humanize_message, is_node_unreachable, ErrorCategory, HumanError,
};
pub use i18n::{Language, Translator};
pub use qr::{render_ansi_half_blocks, QrCode, QrError};
pub use security::{constant_time_eq, unix_now, SecretString};
pub use settings::{Settings, SettingsPatch, Theme};
pub use store::{
    AddressInfo, SeedExport, SendReceipt, SyncSummary, WalletManager, WalletMeta, WalletSession,
    WalletSummary, CONTACTS_FILE_NAME, DEFAULT_AUTOLOCK_SECS, MAX_RESTORE_ADDRESS_GAP,
    META_FILE_NAME, RESTORE_ADDRESS_GAP, SEED_CONFIRM_PHRASE, SEED_EXPORT_WARNING,
    SEND_CONFIRM_PHRASE, SETTINGS_FILE_NAME, WALLET_FILE_NAME, WALLET_FORMAT,
};
#[cfg(feature = "test-support")]
pub use test_rpc::MemoryRpcServer;
pub use uri::PaymentUri;
// Read-only public history/balance records from the low-level wallet crate.
pub use kostacon_wallet::{Balance, HistoryRecord};

/// Version of the wallet-core UX layer (software version, not protocol).
pub const WALLET_CORE_VERSION: &str = env!("CARGO_PKG_VERSION");
