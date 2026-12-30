//! Human-readable error mapping for CLI, TUI, GUI and diagnostics.
//!
//! Raw transport and wallet errors are precise but hostile to a first-time
//! user ("connection refused (os error 111)"). This module turns the common
//! failure classes into a short title, the technical detail (kept for bug
//! reports), and one concrete next step. It never changes error codes or
//! protocol behaviour; it is presentation only.

use crate::error::WalletError;
use serde::{Deserialize, Serialize};

/// Stable machine-readable category of a humanized error.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ErrorCategory {
    NodeNotRunning,
    NodeUnauthorized,
    InvalidPassword,
    InvalidAddress,
    InsufficientFunds,
    WalletLocked,
    NoWallet,
    WalletExists,
    WalletNotFound,
    InvalidMnemonic,
    InvalidInput,
    Other,
}

impl ErrorCategory {
    pub fn code(self) -> &'static str {
        match self {
            Self::NodeNotRunning => "node_not_running",
            Self::NodeUnauthorized => "node_unauthorized",
            Self::InvalidPassword => "invalid_password",
            Self::InvalidAddress => "invalid_address",
            Self::InsufficientFunds => "insufficient_funds",
            Self::WalletLocked => "wallet_locked",
            Self::NoWallet => "no_wallet",
            Self::WalletExists => "wallet_already_exists",
            Self::WalletNotFound => "wallet_not_found",
            Self::InvalidMnemonic => "invalid_mnemonic",
            Self::InvalidInput => "invalid_input",
            Self::Other => "error",
        }
    }
}

/// Presentation-ready error with a "what to do next" hint.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct HumanError {
    pub category: ErrorCategory,
    pub code: String,
    pub title: String,
    pub detail: String,
    pub hint: String,
    pub retryable: bool,
}

impl HumanError {
    /// One-line plain-text rendering for terminals and logs.
    pub fn summary(&self) -> String {
        if self.hint.is_empty() {
            self.title.clone()
        } else {
            format!("{} {}", self.title, self.hint)
        }
    }

    /// Multi-line rendering used by the CLI and doctor.
    pub fn render(&self) -> String {
        let mut out = format!("{}\n", self.title);
        if !self.detail.is_empty() && self.detail != self.title {
            out.push_str(&format!("  Details: {}\n", self.detail));
        }
        if !self.hint.is_empty() {
            out.push_str(&format!("  What to do: {}", self.hint));
        }
        out.trim_end().to_string()
    }
}

fn lower(value: &str) -> String {
    value.to_ascii_lowercase()
}

/// True when an error string looks like a transport failure that usually
/// means "the node is not running" rather than a protocol error.
pub fn is_node_unreachable(message: &str) -> bool {
    let m = lower(message);
    [
        "connection refused",
        "failed to connect",
        "connect rpc",
        "os error 111",
        "os error 10061",
        "os error 110",
        "os error 10060",
        "connection reset",
        "connection timed out",
        "operation timed out",
        "timed out",
        "no route to host",
        "network is unreachable",
        "dns",
        "failed to lookup address",
    ]
    .iter()
    .any(|needle| m.contains(needle))
}

fn is_auth_error(message: &str) -> bool {
    let m = lower(message);
    [
        "401",
        "unauthorized",
        "forbidden",
        "invalid token",
        "bad token",
        "auth token",
        "missing bearer",
        "bearer token",
    ]
    .iter()
    .any(|needle| m.contains(needle))
}

fn is_insufficient_funds(message: &str) -> bool {
    let m = lower(message);
    [
        "insufficient spendable balance",
        "insufficient funds",
        "insufficient balance",
        "not enough spendable",
        "not enough funds",
    ]
    .iter()
    .any(|needle| m.contains(needle))
}

fn is_invalid_address(message: &str) -> bool {
    let m = lower(message);
    let has_address = m.contains("address");
    (has_address
        && (m.contains("invalid")
            || m.contains("checksum")
            || m.contains("malformed")
            || m.contains("wrong")
            || m.contains("bad")
            || m.contains("must start")
            || m.contains("expected")))
        || m.contains("invalid address")
}

fn is_invalid_password(message: &str) -> bool {
    let m = lower(message);
    m.contains("invalid wallet password")
        || m.contains("decryption failed")
        || m.contains("incorrect password")
        || m.contains("wrong password")
        || m.contains("bad password")
}

fn is_mnemonic_error(message: &str) -> bool {
    let m = lower(message);
    m.contains("mnemonic") || m.contains("seed phrase")
}

fn make(
    category: ErrorCategory,
    title: &str,
    detail: impl Into<String>,
    hint: &str,
    retryable: bool,
) -> HumanError {
    HumanError {
        category,
        code: category.code().to_string(),
        title: title.to_string(),
        detail: detail.into(),
        hint: hint.to_string(),
        retryable,
    }
}

/// Map an arbitrary wallet/node error message to a friendly explanation.
/// The original text is preserved in `detail` for diagnostics.
pub fn humanize_message(message: &str) -> HumanError {
    let detail = message.trim().to_string();

    if is_node_unreachable(message) {
        return make(
            ErrorCategory::NodeNotRunning,
            "The KoStacon node is not running or cannot be reached.",
            detail,
            "Run 'kostacon-devnet up' to start a local test network, or start kostacond and check the node URL in Settings. If you already have a node, run 'kostacon-doctor' to diagnose it.",
            true,
        );
    }
    if is_auth_error(message) {
        return make(
            ErrorCategory::NodeUnauthorized,
            "The node rejected the RPC token.",
            detail,
            "Check that KOSTACON_RPC_TOKEN (or --rpc-token) matches the token the node was started with. Local devnet nodes started by 'kostacon-devnet up' do not require a token.",
            false,
        );
    }
    if is_invalid_password(message) {
        return make(
            ErrorCategory::InvalidPassword,
            "Incorrect wallet password.",
            detail,
            "Passwords are case-sensitive. Try again; if you forgot it, restore the wallet from your seed phrase or encrypted backup.",
            false,
        );
    }
    if is_insufficient_funds(message) {
        return make(
            ErrorCategory::InsufficientFunds,
            "Not enough spendable coins.",
            detail,
            "Coins mined locally need 10 blocks to mature. On a local devnet send yourself test coins with 'kostacon-devnet faucet <your address>', then wait for the next block.",
            false,
        );
    }
    if is_invalid_address(message) {
        return make(
            ErrorCategory::InvalidAddress,
            "That address is not valid.",
            detail,
            "Check the address for typos. KoStacon addresses start with kst1 (main) or ksub1 (subaddress). Copy it again from the recipient or scan their QR code.",
            false,
        );
    }
    if is_mnemonic_error(message) {
        return make(
            ErrorCategory::InvalidMnemonic,
            "That seed phrase is not valid.",
            detail,
            "Enter 12-24 BIP39 words in the original order, separated by single spaces.",
            false,
        );
    }
    if detail.to_ascii_lowercase().contains("already exists") {
        return make(
            ErrorCategory::WalletExists,
            "A wallet with that name already exists.",
            detail,
            "Choose another wallet name or open the existing wallet.",
            false,
        );
    }
    if detail.to_ascii_lowercase().contains("not found")
        && detail.to_ascii_lowercase().contains("wallet")
    {
        return make(
            ErrorCategory::WalletNotFound,
            "That wallet was not found.",
            detail,
            "Check the wallet name with 'wallets' / the wallet list, or create a new one.",
            false,
        );
    }
    if detail.to_ascii_lowercase().contains("wallet is locked") {
        return make(
            ErrorCategory::WalletLocked,
            "The wallet is locked.",
            detail,
            "Unlock it with your password, or reopen the app and enter it when prompted.",
            false,
        );
    }
    if detail.to_ascii_lowercase().contains("no active wallet")
        || detail.to_ascii_lowercase().contains("no wallet")
    {
        return make(
            ErrorCategory::NoWallet,
            "No wallet is open yet.",
            detail,
            "Create a wallet or restore one from a seed phrase, then try again.",
            false,
        );
    }
    if detail.to_ascii_lowercase().contains("invalid input") {
        return make(
            ErrorCategory::InvalidInput,
            "Some input is not valid.",
            detail,
            "Fix the highlighted value and try again.",
            false,
        );
    }
    let fallback_title = if detail.is_empty() {
        "Something went wrong.".to_string()
    } else {
        detail.clone()
    };
    make(
        ErrorCategory::Other,
        &fallback_title,
        detail,
        "Run 'kostacon-doctor' for a diagnostic report, or see FAQ.md.",
        false,
    )
}

/// Map a typed wallet error, keeping its stable error code in `detail`.
pub fn humanize_error(err: &WalletError) -> HumanError {
    let text = err.to_string();
    let detail = match err {
        WalletError::Chain(inner) => inner.clone(),
        _ => format!("{text} [{}]", err.code()),
    };
    match err {
        WalletError::InvalidPassword => make(
            ErrorCategory::InvalidPassword,
            "Incorrect wallet password.",
            detail,
            "Passwords are case-sensitive. Try again; if you forgot it, restore the wallet from your seed phrase or encrypted backup.",
            false,
        ),
        WalletError::Locked => make(
            ErrorCategory::WalletLocked,
            "The wallet is locked.",
            detail,
            "Unlock it with your password, or reopen the app and enter it when prompted.",
            false,
        ),
        WalletError::NoActiveWallet => make(
            ErrorCategory::NoWallet,
            "No wallet is open yet.",
            detail,
            "Create a wallet or restore one from a seed phrase, then try again.",
            false,
        ),
        WalletError::WalletAlreadyExists(_) => make(
            ErrorCategory::WalletExists,
            "A wallet with that name already exists.",
            detail,
            "Choose another wallet name or open the existing wallet.",
            false,
        ),
        WalletError::WalletNotFound(_) => make(
            ErrorCategory::WalletNotFound,
            "That wallet was not found.",
            detail,
            "Check the wallet name with 'wallets' / the wallet list, or create a new one.",
            false,
        ),
        WalletError::Chain(inner) => {
            let mut mapped = humanize_message(inner);
            mapped.detail = detail;
            mapped
        }
        _ => humanize_message(&detail),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn connection_refused_becomes_node_not_running_with_action() {
        let h = humanize_message("connection refused 127.0.0.1:18081 (os error 111)");
        assert_eq!(h.category, ErrorCategory::NodeNotRunning);
        assert!(h.title.to_lowercase().contains("not running"));
        assert!(h.hint.contains("kostacon-devnet up"));
        assert!(h.retryable);
        assert!(h.detail.contains("connection refused"));
    }

    #[test]
    fn wrong_password_is_explained() {
        let h = humanize_error(&WalletError::InvalidPassword);
        assert_eq!(h.category, ErrorCategory::InvalidPassword);
        assert_eq!(h.title, "Incorrect wallet password.");
        assert!(h.hint.contains("seed phrase"));
    }

    #[test]
    fn invalid_address_is_explained() {
        let h = humanize_message("invalid address: bad checksum");
        assert_eq!(h.category, ErrorCategory::InvalidAddress);
        assert!(h.hint.contains("kst1"));
    }

    #[test]
    fn insufficient_funds_is_explained() {
        let h = humanize_error(&WalletError::InvalidInput(
            "insufficient spendable balance: have 0, need 100".into(),
        ));
        assert_eq!(h.category, ErrorCategory::InsufficientFunds);
        assert!(h.hint.contains("faucet"));
    }

    #[test]
    fn unauthorized_token_is_explained() {
        let h = humanize_message("RPC error 401: unauthorized");
        assert_eq!(h.category, ErrorCategory::NodeUnauthorized);
        assert!(h.hint.contains("KOSTACON_RPC_TOKEN"));
    }

    #[test]
    fn chain_error_keeps_inner_text_and_maps_category() {
        let err =
            WalletError::Chain("connect RPC http://127.0.0.1:18081: connection refused".into());
        let h = humanize_error(&err);
        assert_eq!(h.category, ErrorCategory::NodeNotRunning);
        assert!(h.detail.contains("connection refused"));
    }

    #[test]
    fn unknown_errors_preserve_detail_with_generic_hint() {
        let h = humanize_message("some new failure");
        assert_eq!(h.category, ErrorCategory::Other);
        assert_eq!(h.title, "some new failure");
        assert!(h.hint.contains("kostacon-doctor"));
        assert!(!h.render().is_empty());
    }

    #[test]
    fn summary_and_render_do_not_panic() {
        let h = humanize_message("");
        assert!(!h.summary().is_empty());
        assert!(!h.render().is_empty());
    }

    #[test]
    fn serializes_with_stable_code() {
        let h = humanize_message("connection refused");
        let value = serde_json::to_value(&h).unwrap();
        assert_eq!(value["category"], "node_not_running");
        assert_eq!(value["code"], "node_not_running");
    }
}
