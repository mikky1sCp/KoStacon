//! Error type for the shared wallet UX layer.

use kostacon_core::error::CoreError;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum WalletError {
    #[error("I/O error: {0}")]
    Io(String),
    #[error("wallet '{0}' not found")]
    WalletNotFound(String),
    #[error("wallet '{0}' already exists")]
    WalletAlreadyExists(String),
    #[error("no wallet is open; create, restore or open a wallet first")]
    NoActiveWallet,
    #[error("wallet is locked")]
    Locked,
    #[error("invalid wallet password")]
    InvalidPassword,
    #[error("invalid input: {0}")]
    InvalidInput(String),
    #[error("invalid backup: {0}")]
    Backup(String),
    #[error("address book error: {0}")]
    Contact(String),
    #[error("node/chain error: {0}")]
    Chain(String),
    #[error("wallet error: {0}")]
    Core(String),
    #[error("serialization error: {0}")]
    Serde(String),
    #[error("operation requires explicit confirmation: {0}")]
    ConfirmationRequired(String),
}

impl WalletError {
    pub fn io(context: &str, err: impl std::fmt::Display) -> Self {
        Self::Io(format!("{context}: {err}"))
    }

    /// Stable machine-readable code for frontends and RPC mapping.
    pub fn code(&self) -> &'static str {
        match self {
            Self::Io(_) => "io",
            Self::WalletNotFound(_) => "wallet_not_found",
            Self::WalletAlreadyExists(_) => "wallet_already_exists",
            Self::NoActiveWallet => "no_active_wallet",
            Self::Locked => "locked",
            Self::InvalidPassword => "invalid_password",
            Self::InvalidInput(_) => "invalid_input",
            Self::Backup(_) => "invalid_backup",
            Self::Contact(_) => "contact_error",
            Self::Chain(_) => "chain_error",
            Self::Core(_) => "wallet_error",
            Self::Serde(_) => "serde_error",
            Self::ConfirmationRequired(_) => "confirmation_required",
        }
    }
}

impl From<CoreError> for WalletError {
    fn from(err: CoreError) -> Self {
        Self::Core(err.to_string())
    }
}

impl From<serde_json::Error> for WalletError {
    fn from(err: serde_json::Error) -> Self {
        Self::Serde(err.to_string())
    }
}

impl From<std::io::Error> for WalletError {
    fn from(err: std::io::Error) -> Self {
        Self::Io(err.to_string())
    }
}
