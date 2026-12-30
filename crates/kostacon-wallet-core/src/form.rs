//! UI-independent form validation shared by CLI, TUI and GUI.
//!
//! The dust limit here is a **UX policy**, not consensus: outputs below
//! 0.01 KST (one base fee) are rejected by the wallet forms to avoid creating
//! uneconomical outputs. The transaction builder itself is unchanged.

use crate::error::WalletError;
use kostacon_core::params::MIN_FEE;
use kostacon_crypto::Address;
use serde::{Deserialize, Serialize};
use std::fmt;

/// UX dust limit for recipient outputs: 0.01 KST = 1,000,000 atomic.
pub const DUST_LIMIT_ATOMIC: u64 = MIN_FEE;
pub const ATOMIC_PER_KST: u64 = 100_000_000;
pub const MIN_PASSWORD_LEN: usize = 8;
pub const MAX_PASSWORD_LEN: usize = 128;

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Field {
    Address,
    Amount,
    Fee,
    Password,
    Mnemonic,
    General,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct FieldError {
    pub field: Field,
    pub code: String,
    pub message: String,
}

impl FieldError {
    pub fn new(field: Field, code: &str, message: impl Into<String>) -> Self {
        Self {
            field,
            code: code.to_string(),
            message: message.into(),
        }
    }
}

impl fmt::Display for FieldError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for FieldError {}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ValidatedSend {
    pub address: Address,
    pub address_string: String,
    pub amount_atomic: u64,
    pub fee_atomic: u64,
    pub total_atomic: u64,
}

/// Flat, serializable form model used by the GUI and TUI. Amounts are entered
/// as decimal KST strings and converted to atomic units only after validation.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct SendForm {
    pub address: String,
    pub amount_kst: String,
    #[serde(default)]
    pub fee_kst: String,
    #[serde(default)]
    pub note: String,
}

/// Parse a non-negative decimal KST amount with at most 8 fractional digits.
/// Scientific notation, signs, separators and extra precision are rejected.
pub fn parse_kst_to_atomic(input: &str) -> Result<u64, String> {
    let text = input.trim();
    if text.is_empty() {
        return Err("amount is required".into());
    }
    if text.len() > 32 {
        return Err("amount is too long".into());
    }
    if text.ends_with('.') {
        return Err("amount must not end with a decimal point".into());
    }
    let mut parts = text.split('.');
    let whole = parts.next().unwrap_or("");
    let frac = parts.next();
    if parts.next().is_some() {
        return Err("amount must contain at most one decimal point".into());
    }
    if whole.is_empty() || !whole.bytes().all(|b| b.is_ascii_digit()) {
        return Err("amount must be a plain non-negative decimal number, e.g. 1.25".into());
    }
    let frac = frac.unwrap_or("");
    if !frac.bytes().all(|b| b.is_ascii_digit()) {
        return Err("fractional part must contain digits only".into());
    }
    if frac.len() > 8 {
        return Err(
            "amount has more than 8 decimal places (1 atomic unit = 0.00000001 KST)".into(),
        );
    }
    let whole: u64 = whole
        .parse()
        .map_err(|_| "amount is too large".to_string())?;
    let mut frac_value: u64 = if frac.is_empty() {
        0
    } else {
        frac.parse()
            .map_err(|_| "invalid fractional part".to_string())?
    };
    for _ in frac.len()..8 {
        frac_value = frac_value
            .checked_mul(10)
            .ok_or_else(|| "amount is too large".to_string())?;
    }
    whole
        .checked_mul(ATOMIC_PER_KST)
        .and_then(|v| v.checked_add(frac_value))
        .ok_or_else(|| "amount is too large".to_string())
}

/// Format atomic units as canonical decimal KST without trailing zeroes.
pub fn format_atomic_kst(atomic: u64) -> String {
    let whole = atomic / ATOMIC_PER_KST;
    let frac = atomic % ATOMIC_PER_KST;
    if frac == 0 {
        format!("{whole}")
    } else {
        let mut s = format!("{frac:08}");
        while s.ends_with('0') {
            s.pop();
        }
        format!("{whole}.{s}")
    }
}

fn address_error(message: impl Into<String>) -> FieldError {
    FieldError::new(Field::Address, "invalid_address", message)
}

fn amount_error(code: &str, message: impl Into<String>) -> FieldError {
    FieldError::new(Field::Amount, code, message)
}

/// Validate a recipient address including its checksum.
pub fn validate_address(input: &str) -> Result<Address, FieldError> {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return Err(address_error("recipient address is required"));
    }
    let address =
        Address::decode(trimmed).map_err(|e| address_error(format!("invalid address: {e}")))?;
    address
        .validate()
        .map_err(|e| address_error(format!("invalid address: {e}")))?;
    Ok(address)
}

/// Validate the send form with the protocol default/minimum fee.
pub fn validate_send(
    address: &str,
    amount_kst: &str,
    available_atomic: u64,
) -> Result<ValidatedSend, FieldError> {
    validate_send_with_fee(address, amount_kst, None, available_atomic)
}

/// Validate the send form with an optional custom fee (decimal KST).
pub fn validate_send_with_fee(
    address: &str,
    amount_kst: &str,
    fee_kst: Option<&str>,
    available_atomic: u64,
) -> Result<ValidatedSend, FieldError> {
    let amount_atomic = parse_kst_to_atomic(amount_kst)
        .map_err(|message| amount_error("invalid_amount", message))?;
    let fee_atomic = match fee_kst.map(str::trim).filter(|s| !s.is_empty()) {
        None => MIN_FEE,
        Some(text) => parse_kst_to_atomic(text)
            .map_err(|message| FieldError::new(Field::Fee, "invalid_fee", message))?,
    };
    validate_send_atomic(address, amount_atomic, fee_atomic, available_atomic)
}

/// Validate already-parsed atomic amounts with the same rules as the forms.
/// Used by wallet-core `send_transaction` so every frontend shares one policy.
pub fn validate_send_atomic(
    address: &str,
    amount_atomic: u64,
    fee_atomic: u64,
    available_atomic: u64,
) -> Result<ValidatedSend, FieldError> {
    let decoded = validate_address(address)?;
    if amount_atomic == 0 {
        return Err(amount_error(
            "amount_zero",
            "amount must be greater than zero",
        ));
    }
    if amount_atomic < DUST_LIMIT_ATOMIC {
        return Err(amount_error(
            "below_dust",
            format!(
                "amount is below the wallet dust limit of {} KST",
                format_atomic_kst(DUST_LIMIT_ATOMIC)
            ),
        ));
    }
    if fee_atomic < MIN_FEE {
        return Err(FieldError::new(
            Field::Fee,
            "fee_too_low",
            format!("fee must be at least {} KST", format_atomic_kst(MIN_FEE)),
        ));
    }
    let total_atomic = amount_atomic.checked_add(fee_atomic).ok_or_else(|| {
        amount_error(
            "amount_overflow",
            "amount plus fee overflows the supported range",
        )
    })?;
    if total_atomic > available_atomic {
        return Err(amount_error(
            "insufficient_funds",
            format!(
                "insufficient spendable balance: need {} KST including fee, available {} KST",
                format_atomic_kst(total_atomic),
                format_atomic_kst(available_atomic)
            ),
        ));
    }
    Ok(ValidatedSend {
        address: decoded.clone(),
        address_string: decoded.encode(),
        amount_atomic,
        fee_atomic,
        total_atomic,
    })
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum PasswordLabel {
    Weak,
    Fair,
    Good,
    Strong,
}

impl PasswordLabel {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Weak => "weak",
            Self::Fair => "fair",
            Self::Good => "good",
            Self::Strong => "strong",
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct PasswordStrength {
    /// 0 (unusable) ..= 4 (strongest).
    pub score: u8,
    pub label: PasswordLabel,
    pub feedback: Vec<String>,
}

const COMMON_PASSWORDS: &[&str] = &[
    "password", "passw0rd", "qwerty", "123456", "letmein", "admin", "kostacon", "wallet",
    "bitcoin", "monero",
];

/// Lightweight, dependency-free password strength estimate for the onboarding
/// and settings screens. It is advisory; [`validate_new_password`] enforces
/// the hard minimum policy.
pub fn password_strength(password: &str) -> PasswordStrength {
    let len = password.chars().count();
    let lower = password.chars().any(|c| c.is_lowercase());
    let upper = password.chars().any(|c| c.is_uppercase());
    let digit = password.chars().any(|c| c.is_ascii_digit());
    let symbol = password
        .chars()
        .any(|c| !c.is_alphanumeric() && !c.is_whitespace());
    let classes = [lower, upper, digit, symbol]
        .into_iter()
        .filter(|x| *x)
        .count();
    let distinct = {
        let mut chars: Vec<char> = password.chars().collect();
        chars.sort_unstable();
        chars.dedup();
        chars.len()
    };
    let lowered = password.to_ascii_lowercase();
    let common = COMMON_PASSWORDS.iter().any(|p| lowered.contains(p));

    let mut score: i32 = 0;
    if len >= MIN_PASSWORD_LEN {
        score += 1;
    }
    if len >= 12 {
        score += 1;
    }
    if classes >= 3 && len >= MIN_PASSWORD_LEN {
        score += 1;
    }
    if classes == 4 && len >= 12 && distinct >= 8 {
        score += 1;
    }
    if len < MIN_PASSWORD_LEN || distinct <= 2 {
        score = 0;
    }
    if common {
        score = score.min(1);
    }
    let score = score.clamp(0, 4) as u8;
    let label = match score {
        0 | 1 => PasswordLabel::Weak,
        2 => PasswordLabel::Fair,
        3 => PasswordLabel::Good,
        _ => PasswordLabel::Strong,
    };
    let mut feedback = Vec::new();
    if len < MIN_PASSWORD_LEN {
        feedback.push(format!("use at least {MIN_PASSWORD_LEN} characters"));
    } else if len < 12 {
        feedback.push("12 or more characters are recommended".into());
    }
    if classes < 3 {
        feedback.push("mix upper-case, lower-case, digits and symbols".into());
    }
    if distinct <= 2 {
        feedback.push("avoid repeated characters".into());
    }
    if common {
        feedback.push("avoid common words such as 'password' or 'wallet'".into());
    }
    if len >= 16 && feedback.is_empty() {
        feedback.push("good length; store it in a password manager".into());
    }
    PasswordStrength {
        score,
        label,
        feedback,
    }
}

/// Hard policy for a new wallet, backup or changed password.
pub fn validate_new_password(password: &str) -> Result<PasswordStrength, FieldError> {
    let len = password.chars().count();
    if len < MIN_PASSWORD_LEN {
        return Err(FieldError::new(
            Field::Password,
            "password_too_short",
            format!("password must contain at least {MIN_PASSWORD_LEN} characters"),
        ));
    }
    if len > MAX_PASSWORD_LEN {
        return Err(FieldError::new(
            Field::Password,
            "password_too_long",
            format!("password must not exceed {MAX_PASSWORD_LEN} characters"),
        ));
    }
    let strength = password_strength(password);
    if strength.score < 2 {
        return Err(FieldError::new(
            Field::Password,
            "password_too_weak",
            "password is too weak; use a longer passphrase with a mix of character classes",
        ));
    }
    Ok(strength)
}

/// Validate a BIP39 mnemonic (word list, count and checksum) without deriving
/// or revealing any key material.
pub fn validate_mnemonic(phrase: &str) -> Result<(), FieldError> {
    let normalized = kostacon_wallet::bip39::normalize_mnemonic(phrase);
    if normalized.is_empty() {
        return Err(FieldError::new(
            Field::Mnemonic,
            "mnemonic_empty",
            "seed phrase is required",
        ));
    }
    kostacon_wallet::bip39::mnemonic_to_entropy(&normalized)
        .map(|_| ())
        .map_err(|e| {
            FieldError::new(
                Field::Mnemonic,
                "invalid_mnemonic",
                format!("invalid BIP39 seed phrase: {e}"),
            )
        })
}

/// Convert a validated send form into a [`WalletError`] when needed by a
/// non-form caller.
pub fn validated_send_or_error(
    address: &str,
    amount_kst: &str,
    available_atomic: u64,
) -> Result<ValidatedSend, WalletError> {
    validate_send(address, amount_kst, available_atomic)
        .map_err(|e| WalletError::InvalidInput(e.message))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn address() -> String {
        kostacon_wallet::Wallet::from_seed([3u8; 32])
            .address_at(0)
            .encode()
    }

    #[test]
    fn parses_decimal_amounts_exactly() {
        assert_eq!(parse_kst_to_atomic("1").unwrap(), 100_000_000);
        assert_eq!(parse_kst_to_atomic("0.00000001").unwrap(), 1);
        assert_eq!(parse_kst_to_atomic(" 12.5 ").unwrap(), 1_250_000_000);
        assert_eq!(parse_kst_to_atomic("0.01000000").unwrap(), 1_000_000);
        for bad in [
            "",
            "-1",
            "+1",
            "1,5",
            "1e3",
            ".5",
            "1.",
            "1.2.3",
            "1.000000001",
            "abc",
            "184467440737.09551616",
        ] {
            assert!(
                parse_kst_to_atomic(bad).is_err(),
                "{bad:?} should be rejected"
            );
        }
    }

    #[test]
    fn formats_amounts_without_trailing_zeroes() {
        assert_eq!(format_atomic_kst(0), "0");
        assert_eq!(format_atomic_kst(100_000_000), "1");
        assert_eq!(format_atomic_kst(150_000_000), "1.5");
        assert_eq!(format_atomic_kst(1), "0.00000001");
        assert_eq!(format_atomic_kst(10_000_000), "0.1");
    }

    #[test]
    fn send_form_accepts_valid_amounts_and_rejects_each_invalid_field() {
        let addr = address();
        let available = 5_000_000_000u64; // 50 KST
        let ok = validate_send(&addr, "1.25", available).unwrap();
        assert_eq!(ok.amount_atomic, 125_000_000);
        assert_eq!(ok.fee_atomic, MIN_FEE);
        assert_eq!(ok.total_atomic, 126_000_000);
        assert_eq!(ok.address_string, addr);

        // Invalid address checksum/length.
        let mut bad_addr = addr.clone();
        bad_addr.pop();
        bad_addr.push(if addr.ends_with('1') { '2' } else { '1' });
        assert_eq!(
            validate_send(&bad_addr, "1", available).unwrap_err().field,
            Field::Address
        );
        assert_eq!(
            validate_send("", "1", available).unwrap_err().field,
            Field::Address
        );

        assert_eq!(
            validate_send(&addr, "0", available).unwrap_err().code,
            "amount_zero"
        );
        assert_eq!(
            validate_send(&addr, "0.00999999", available)
                .unwrap_err()
                .code,
            "below_dust"
        );
        assert_eq!(
            validate_send(&addr, "49.995", available).unwrap_err().code,
            "insufficient_funds"
        );
        assert_eq!(
            validate_send(&addr, "1.000000001", available)
                .unwrap_err()
                .field,
            Field::Amount
        );
        // Exactly available including the fee is allowed.
        assert!(validate_send(&addr, "49.99", 5_000_000_000).is_ok());

        // Custom fees: default fee too low, valid fee accepted.
        assert_eq!(
            validate_send_with_fee(&addr, "1", Some("0.005"), available)
                .unwrap_err()
                .field,
            Field::Fee
        );
        let custom = validate_send_with_fee(&addr, "1", Some("0.02"), available).unwrap();
        assert_eq!(custom.fee_atomic, 2_000_000);
        let default = validate_send_with_fee(&addr, "1", Some(""), available).unwrap();
        assert_eq!(default.fee_atomic, MIN_FEE);
    }

    #[test]
    fn password_strength_is_monotonic_and_common_passwords_are_penalized() {
        assert_eq!(password_strength("").score, 0);
        assert_eq!(password_strength("aaaaaaaaaaaa").score, 0);
        assert_eq!(password_strength("password123").label, PasswordLabel::Weak);
        assert_eq!(password_strength("short").label, PasswordLabel::Weak);
        let fair = password_strength("longenoughphrase");
        assert_eq!(fair.label, PasswordLabel::Fair);
        assert!(fair.score >= 2);
        let strong = password_strength("Correct-Horse-Battery-Staple-42!");
        assert_eq!(strong.label, PasswordLabel::Strong);
        assert_eq!(strong.score, 4);
        assert!(strong.feedback.len() <= 1);
    }

    #[test]
    fn new_password_policy_requires_length_and_mix() {
        assert!(validate_new_password("short1!").is_err());
        assert!(validate_new_password("password123").is_err());
        assert!(validate_new_password("longenoughphrase").is_ok());
        assert!(validate_new_password(&"a".repeat(MAX_PASSWORD_LEN + 1)).is_err());
        let err = validate_new_password("weak").unwrap_err();
        assert_eq!(err.field, Field::Password);
    }

    #[test]
    fn mnemonic_validation_accepts_generated_phrase_and_rejects_bad_checksum() {
        let phrase = kostacon_wallet::Wallet::new_random().mnemonic();
        validate_mnemonic(&phrase).unwrap();
        let mut words: Vec<&str> = phrase.split_whitespace().collect();
        words[0] = if words[0] == "abandon" {
            "ability"
        } else {
            "abandon"
        };
        assert!(validate_mnemonic(&words.join(" ")).is_err());
        assert!(validate_mnemonic("").is_err());
        assert!(validate_mnemonic("not a valid phrase").is_err());
    }
}
