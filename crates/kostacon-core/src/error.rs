//! Core protocol errors.

use thiserror::Error;

#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum CoreError {
    #[error("invalid block: {0}")]
    InvalidBlock(String),
    #[error("invalid transaction: {0}")]
    InvalidTransaction(String),
    #[error("consensus error: {0}")]
    Consensus(String),
    #[error("storage error: {0}")]
    Storage(String),
    #[error("not found: {0}")]
    NotFound(String),
    #[error("wallet error: {0}")]
    Wallet(String),
    #[error("network error: {0}")]
    Network(String),
}

impl From<kostacon_crypto::CryptoError> for CoreError {
    fn from(e: kostacon_crypto::CryptoError) -> Self {
        CoreError::InvalidTransaction(e.to_string())
    }
}
