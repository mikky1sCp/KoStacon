//! Persistent user settings (non-secret): node URL, theme, language, auto-lock,
//! colour output. No password, seed or private key is ever stored here.

use crate::error::WalletError;
use serde::{Deserialize, Serialize};

pub const DEFAULT_NODE_URL: &str = "http://127.0.0.1:18081";
pub const DEFAULT_AUTOLOCK_SECS: u64 = 300;
pub const MAX_AUTOLOCK_SECS: u64 = 86_400;

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Theme {
    #[default]
    Dark,
    Light,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct Settings {
    pub default_wallet: Option<String>,
    pub node_url: String,
    pub theme: Theme,
    pub language: crate::i18n::Language,
    /// Idle time before an unlocked session is locked. `0` disables auto-lock.
    pub autolock_secs: u64,
    pub color: bool,
    /// Whether `kostacon update auto` (for example from a user-created timer)
    /// may check for and install signed updates. Manual `update check/apply`
    /// remains available when this is false. Defaults to true (opt-out).
    pub auto_update: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            default_wallet: None,
            node_url: DEFAULT_NODE_URL.to_string(),
            theme: Theme::Dark,
            language: crate::i18n::Language::En,
            autolock_secs: DEFAULT_AUTOLOCK_SECS,
            color: true,
            auto_update: true,
        }
    }
}

impl Settings {
    pub fn validate(&self) -> Result<(), WalletError> {
        validate_node_url(&self.node_url)?;
        if self.autolock_secs > MAX_AUTOLOCK_SECS {
            return Err(WalletError::InvalidInput(format!(
                "autolock_secs must be between 0 and {MAX_AUTOLOCK_SECS} (got {})",
                self.autolock_secs
            )));
        }
        if let Some(name) = &self.default_wallet {
            validate_wallet_name(name)?;
        }
        Ok(())
    }
}

/// Partial update used by CLI/GUI settings screens. Unset fields are unchanged.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct SettingsPatch {
    pub node_url: Option<String>,
    pub theme: Option<Theme>,
    pub language: Option<crate::i18n::Language>,
    pub autolock_secs: Option<u64>,
    pub color: Option<bool>,
    pub auto_update: Option<bool>,
}

impl SettingsPatch {
    pub fn is_empty(&self) -> bool {
        self.node_url.is_none()
            && self.theme.is_none()
            && self.language.is_none()
            && self.autolock_secs.is_none()
            && self.color.is_none()
            && self.auto_update.is_none()
    }

    pub fn apply(&self, settings: &mut Settings) -> Result<(), WalletError> {
        let mut candidate = settings.clone();
        if let Some(node_url) = &self.node_url {
            candidate.node_url = node_url.trim().to_string();
        }
        if let Some(theme) = self.theme {
            candidate.theme = theme;
        }
        if let Some(language) = self.language {
            candidate.language = language;
        }
        if let Some(autolock_secs) = self.autolock_secs {
            candidate.autolock_secs = autolock_secs;
        }
        if let Some(color) = self.color {
            candidate.color = color;
        }
        if let Some(auto_update) = self.auto_update {
            candidate.auto_update = auto_update;
        }
        candidate.validate()?;
        *settings = candidate;
        Ok(())
    }
}

/// Validate and normalize a loopback/remote HTTP(S) JSON-RPC endpoint URL.
/// Credentials embedded in the URL are rejected so they are not written to
/// `settings.json` or shown in process listings.
pub fn validate_node_url(url: &str) -> Result<String, WalletError> {
    let url = url.trim();
    if url.is_empty() {
        return Err(WalletError::InvalidInput(
            "node URL must not be empty".into(),
        ));
    }
    let rest = if let Some(rest) = url.strip_prefix("http://") {
        rest
    } else if let Some(rest) = url.strip_prefix("https://") {
        rest
    } else {
        return Err(WalletError::InvalidInput(
            "node URL must start with http:// or https://".into(),
        ));
    };
    if rest.is_empty() || rest.starts_with('/') {
        return Err(WalletError::InvalidInput(
            "node URL must include a host".into(),
        ));
    }
    if rest.contains('@') {
        return Err(WalletError::InvalidInput(
            "credentials in node URLs are not supported; use KOSTACON_RPC_TOKEN".into(),
        ));
    }
    if url.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err(WalletError::InvalidInput(
            "node URL must not contain whitespace or control characters".into(),
        ));
    }
    if url.len() > 512 {
        return Err(WalletError::InvalidInput("node URL is too long".into()));
    }
    Ok(url.to_string())
}

/// Wallet names are directory names, so only a strict ASCII allow-list is
/// accepted (no path separators, `.`/`..`, control characters or spaces).
pub fn validate_wallet_name(name: &str) -> Result<(), WalletError> {
    if name.is_empty() || name.len() > 32 {
        return Err(WalletError::InvalidInput(
            "wallet name must contain 1..=32 characters".into(),
        ));
    }
    if !name
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
    {
        return Err(WalletError::InvalidInput(
            "wallet name may contain only ASCII letters, digits, '_' and '-'".into(),
        ));
    }
    if name == "." || name == ".." {
        return Err(WalletError::InvalidInput("invalid wallet name".into()));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_wallet_names_and_rejects_traversal() {
        for ok in ["main", "test_wallet-1", "A1"] {
            validate_wallet_name(ok).unwrap();
        }
        for bad in [
            "",
            "../main",
            "a/b",
            "a\\b",
            "has space",
            ".hidden",
            &"x".repeat(33),
        ] {
            assert!(
                validate_wallet_name(bad).is_err(),
                "{bad:?} should be rejected"
            );
        }
    }

    #[test]
    fn rejects_credentials_and_non_http_urls() {
        assert!(validate_node_url("http://user:pass@127.0.0.1:18081").is_err());
        assert!(validate_node_url("ftp://127.0.0.1").is_err());
        assert!(validate_node_url("https://node.example:18081").is_ok());
        assert!(validate_node_url("http://").is_err());
    }

    #[test]
    fn patch_validates_before_applying() {
        let mut settings = Settings::default();
        let bad = SettingsPatch {
            autolock_secs: Some(u64::MAX),
            ..Default::default()
        };
        assert!(bad.apply(&mut settings).is_err());
        assert_eq!(settings.autolock_secs, DEFAULT_AUTOLOCK_SECS);
        let good = SettingsPatch {
            theme: Some(Theme::Light),
            language: Some(crate::i18n::Language::Ru),
            ..Default::default()
        };
        good.apply(&mut settings).unwrap();
        assert_eq!(settings.theme, Theme::Light);
        assert_eq!(settings.language, crate::i18n::Language::Ru);
    }
}
