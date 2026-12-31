//! BIP21-style KoStacon payment URIs:
//! `kostacon:<address>?amount=<KST>&token=kst&label=<name>&message=<text>`.
//!
//! v0.6.0 supports only the native KST asset (`token=kst`, case-insensitive);
//! any other token is rejected because tokens are a v0.6.0+ protocol feature.
//! Unknown query parameters and duplicate keys are rejected to keep signed
//! payment requests unambiguous.

use crate::error::WalletError;
use crate::form::{format_atomic_kst, parse_kst_to_atomic};
use kostacon_crypto::Address;

pub const URI_SCHEME: &str = "kostacon";
pub const NATIVE_TOKEN: &str = "kst";
pub const MAX_LABEL_CHARS: usize = 100;
pub const MAX_MESSAGE_CHARS: usize = 500;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PaymentUri {
    /// Canonical `kst1...` / `ksub1...` address (checksum verified on parse).
    pub address: String,
    /// Amount in atomic units (1 KST = 100,000,000 atomic), if requested.
    pub amount_atomic: Option<u64>,
    /// Asset code as present in the URI. Generated URIs always carry `Some("kst")`.
    pub token: Option<String>,
    pub label: Option<String>,
    pub message: Option<String>,
}

fn uri_err(message: impl Into<String>) -> WalletError {
    WalletError::InvalidInput(format!("payment URI: {}", message.into()))
}

fn percent_encode(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for byte in text.as_bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => {
                out.push(*byte as char)
            }
            _ => out.push_str(&format!("%{byte:02X}")),
        }
    }
    out
}

fn hex_value(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

fn percent_decode(text: &str) -> Result<String, WalletError> {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'%' => {
                if i + 2 >= bytes.len() {
                    return Err(uri_err("incomplete percent-escape"));
                }
                let hi =
                    hex_value(bytes[i + 1]).ok_or_else(|| uri_err("invalid percent-escape"))?;
                let lo =
                    hex_value(bytes[i + 2]).ok_or_else(|| uri_err("invalid percent-escape"))?;
                out.push((hi << 4) | lo);
                i += 3;
            }
            b => {
                out.push(b);
                i += 1;
            }
        }
    }
    let decoded =
        String::from_utf8(out).map_err(|_| uri_err("percent-decoded value is not valid UTF-8"))?;
    if decoded.chars().any(|c| c.is_control()) {
        return Err(uri_err("label/message must not contain control characters"));
    }
    Ok(decoded)
}

fn validate_optional_text(
    value: Option<String>,
    max: usize,
    name: &str,
) -> Result<Option<String>, WalletError> {
    match value {
        None => Ok(None),
        Some(text) if text.is_empty() => Ok(None),
        Some(text) => {
            if text.chars().count() > max {
                return Err(uri_err(format!("{name} is longer than {max} characters")));
            }
            Ok(Some(text))
        }
    }
}

impl PaymentUri {
    pub fn for_address(address: &str) -> Result<Self, WalletError> {
        let decoded = Address::decode(address.trim())
            .map_err(|e| uri_err(format!("invalid address: {e}")))?;
        decoded
            .validate()
            .map_err(|e| uri_err(format!("invalid address: {e}")))?;
        Ok(Self {
            address: decoded.encode(),
            amount_atomic: None,
            token: Some(NATIVE_TOKEN.to_string()),
            label: None,
            message: None,
        })
    }

    /// Parse a `kostacon:` URI. The address checksum, amount precision, token
    /// and all query keys are validated.
    pub fn parse(input: &str) -> Result<Self, WalletError> {
        let text = input.trim();
        let (scheme, rest) = text
            .split_once(':')
            .ok_or_else(|| uri_err("missing 'kostacon:' scheme"))?;
        if !scheme.eq_ignore_ascii_case(URI_SCHEME) {
            return Err(uri_err(format!(
                "unsupported scheme '{scheme}' (expected 'kostacon:')"
            )));
        }
        if rest.is_empty() {
            return Err(uri_err("address is missing"));
        }
        if rest.starts_with("//") {
            return Err(uri_err(
                "expected kostacon:<address>, not a hierarchical URL",
            ));
        }
        let (address_part, query) = match rest.split_once('?') {
            Some((address, query)) => (address, Some(query)),
            None => (rest, None),
        };
        if address_part.contains('/') || address_part.contains('#') {
            return Err(uri_err("unexpected path/fragment after address"));
        }
        let address =
            Address::decode(address_part).map_err(|e| uri_err(format!("invalid address: {e}")))?;
        address
            .validate()
            .map_err(|e| uri_err(format!("invalid address: {e}")))?;

        let mut amount_atomic = None;
        let mut token: Option<String> = None;
        let mut label: Option<String> = None;
        let mut message: Option<String> = None;
        let mut seen: Vec<String> = Vec::new();

        if let Some(query) = query {
            if query.is_empty() {
                return Err(uri_err("empty query string"));
            }
            for pair in query.split('&') {
                if pair.is_empty() {
                    return Err(uri_err("empty query parameter"));
                }
                let (raw_key, raw_value) = pair
                    .split_once('=')
                    .ok_or_else(|| uri_err(format!("parameter '{pair}' has no '='")))?;
                if raw_key.is_empty() {
                    return Err(uri_err("empty query parameter name"));
                }
                let key = raw_key.to_ascii_lowercase();
                if seen.iter().any(|k| k == &key) {
                    return Err(uri_err(format!("duplicate parameter '{key}'")));
                }
                seen.push(key.clone());
                let value = percent_decode(raw_value)?;
                match key.as_str() {
                    "amount" => {
                        if value.is_empty() {
                            return Err(uri_err("amount is empty"));
                        }
                        let atomic = parse_kst_to_atomic(&value)
                            .map_err(|e| uri_err(format!("invalid amount: {e}")))?;
                        if atomic == 0 {
                            return Err(uri_err("amount must be greater than zero"));
                        }
                        amount_atomic = Some(atomic);
                    }
                    "token" => {
                        if value.is_empty() {
                            return Err(uri_err("token is empty"));
                        }
                        if !value.eq_ignore_ascii_case(NATIVE_TOKEN) {
                            return Err(uri_err(format!(
                                "unsupported token '{value}': v0.6.0 supports only native KST"
                            )));
                        }
                        token = Some(NATIVE_TOKEN.to_string());
                    }
                    "label" => label = Some(value),
                    "message" => message = Some(value),
                    other => {
                        return Err(uri_err(format!("unsupported parameter '{other}'")));
                    }
                }
            }
        }
        let label = validate_optional_text(label, MAX_LABEL_CHARS, "label")?;
        let message = validate_optional_text(message, MAX_MESSAGE_CHARS, "message")?;

        Ok(Self {
            address: address.encode(),
            amount_atomic,
            token,
            label,
            message,
        })
    }

    /// Render the canonical URI. Amount and token are always emitted when
    /// present; label and message are percent-encoded as UTF-8.
    pub fn to_uri(&self) -> String {
        let mut out = format!("{URI_SCHEME}:{}", self.address);
        let mut params: Vec<String> = Vec::new();
        if let Some(amount) = self.amount_atomic {
            params.push(format!("amount={}", format_atomic_kst(amount)));
        }
        if let Some(token) = &self.token {
            params.push(format!("token={}", percent_encode(token)));
        }
        if let Some(label) = &self.label {
            if !label.is_empty() {
                params.push(format!("label={}", percent_encode(label)));
            }
        }
        if let Some(message) = &self.message {
            if !message.is_empty() {
                params.push(format!("message={}", percent_encode(message)));
            }
        }
        if !params.is_empty() {
            out.push('?');
            out.push_str(&params.join("&"));
        }
        out
    }

    /// Build a receive URI for a canonical address and optional amount.
    pub fn receive(address: &str, amount_atomic: Option<u64>) -> Result<Self, WalletError> {
        let mut uri = Self::for_address(address)?;
        uri.amount_atomic = amount_atomic;
        Ok(uri)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn address() -> String {
        kostacon_wallet::Wallet::from_seed([11u8; 32])
            .address_at(0)
            .encode()
    }

    #[test]
    fn builds_canonical_uri_in_required_order() {
        let addr = address();
        let uri = PaymentUri {
            address: addr.clone(),
            amount_atomic: Some(125_000_000),
            token: Some("kst".into()),
            label: Some("Alice & Bob".into()),
            message: Some("invoice #42 / спасибо".into()),
        };
        let rendered = uri.to_uri();
        assert!(rendered.starts_with(&format!(
            "kostacon:{addr}?amount=1.25&token=kst&label=Alice%20%26%20Bob&message="
        )));
        assert!(rendered.contains("%2F"));
        assert!(rendered.contains("invoice%20%2342"));
        assert!(rendered.contains("%D1%81%D0%BF%D0%B0%D1%81%D0%B8%D0%B1%D0%BE"));
        let parsed = PaymentUri::parse(&rendered).unwrap();
        assert_eq!(parsed, uri);
        assert_eq!(parsed.amount_atomic, Some(125_000_000));
    }

    #[test]
    fn parses_minimal_uri_and_uppercase_scheme_and_token() {
        let addr = address();
        let parsed = PaymentUri::parse(&format!("kostacon:{addr}")).unwrap();
        assert_eq!(parsed.address, addr);
        assert!(parsed.amount_atomic.is_none());
        assert!(parsed.token.is_none());
        assert!(parsed.label.is_none());
        let parsed = PaymentUri::parse(&format!(
            "KOSTACON:{addr}?AMOUNT=0.00000001&Token=KST&label=hello+world"
        ))
        .unwrap();
        assert_eq!(parsed.amount_atomic, Some(1));
        assert_eq!(parsed.token.as_deref(), Some("kst"));
        // '+' is a literal plus in a URI query, not a space.
        assert_eq!(parsed.label.as_deref(), Some("hello+world"));
    }

    #[test]
    fn optional_fields_empty_become_none_and_roundtrip() {
        let addr = address();
        let parsed = PaymentUri::parse(&format!(
            "kostacon:{addr}?amount=2&token=kst&label=&message="
        ))
        .unwrap();
        assert!(parsed.label.is_none());
        assert!(parsed.message.is_none());
        let minimal = PaymentUri::for_address(&addr).unwrap();
        assert_eq!(
            minimal.to_uri(),
            format!("kostacon:{addr}?token=kst"),
            "receive URIs carry the native token for explicitness"
        );
    }

    #[test]
    fn rejects_invalid_uris() {
        let addr = address();
        let mut bad_addr = addr.clone();
        bad_addr.pop();
        bad_addr.push(if addr.ends_with('1') { '2' } else { '1' });
        let cases = [
            "".to_string(),
            "bitcoin:1BoatSLRHtKNngkdXEeobR76b53LETtpyT".to_string(),
            format!("kostacon:{bad_addr}"),
            "kostacon:".to_string(),
            format!("kostacon://{addr}"),
            format!("kostacon:{addr}/path"),
            format!("kostacon:{addr}#frag"),
            format!("kostacon:{addr}?"),
            format!("kostacon:{addr}?amount="),
            format!("kostacon:{addr}?amount=0"),
            format!("kostacon:{addr}?amount=-1"),
            format!("kostacon:{addr}?amount=1.000000001"),
            format!("kostacon:{addr}?amount=1&amount=2"),
            format!("kostacon:{addr}?amount=1&token=usd"),
            format!("kostacon:{addr}?token="),
            format!("kostacon:{addr}?amount"),
            format!("kostacon:{addr}?amount=1&&label=x"),
            format!("kostacon:{addr}?amount=1&label=%ZZ"),
            format!("kostacon:{addr}?amount=1&label=%2"),
            format!("kostacon:{addr}?amount=1&label=%FF"),
            format!("kostacon:{addr}?amount=1&label=a%0Ab"),
            format!("kostacon:{addr}?amount=1&unknown=1"),
            format!("kostacon:{addr}?label={}", "x".repeat(MAX_LABEL_CHARS + 1)),
            format!(
                "kostacon:{addr}?message={}",
                "x".repeat(MAX_MESSAGE_CHARS + 1)
            ),
        ];
        for case in cases {
            assert!(PaymentUri::parse(&case).is_err(), "should reject {case:?}");
        }
    }

    #[test]
    fn uri_accepts_subaddress_and_no_uppercase_normalization_of_label() {
        let w = kostacon_wallet::Wallet::from_seed([12u8; 32]);
        let sub = w.address_at(7).encode();
        let parsed =
            PaymentUri::parse(&format!("kostacon:{sub}?label=KeepCase&message=a%20b")).unwrap();
        assert_eq!(parsed.address, sub);
        assert_eq!(parsed.label.as_deref(), Some("KeepCase"));
        assert_eq!(parsed.message.as_deref(), Some("a b"));
        assert_eq!(PaymentUri::parse(&parsed.to_uri()).unwrap(), parsed);
    }
}
