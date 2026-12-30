//! Loopback session guard: the random session token plus the Host and Origin
//! checks that protect the local API from DNS-rebinding and cross-site requests.
//!
//! Everything here is pure and unit-testable; the server calls these helpers
//! on every request.

use kostacon_wallet_core::constant_time_eq;
use rand::rngs::OsRng;
use rand::RngCore;

/// Number of random bytes in a session token (256 bits).
pub const TOKEN_BYTES: usize = 32;

const HEX_DIGITS: &[u8; 16] = b"0123456789abcdef";

/// Generate a fresh 256-bit session token rendered as 64 lowercase hex chars.
///
/// The token lives only in this process and in the bootstrap `<meta>` tag of
/// the served HTML. It is never persisted, printed or logged.
pub fn generate_session_token() -> String {
    let mut bytes = [0u8; TOKEN_BYTES];
    OsRng.fill_bytes(&mut bytes);
    let mut token = String::with_capacity(TOKEN_BYTES * 2);
    for byte in bytes {
        token.push(char::from(HEX_DIGITS[usize::from(byte >> 4)]));
        token.push(char::from(HEX_DIGITS[usize::from(byte & 0x0f)]));
    }
    token
}

/// Constant-time comparison of the expected token with an optionally missing
/// header value. An empty expected token never matches anything.
pub fn token_matches(expected: &str, provided: Option<&str>) -> bool {
    if expected.is_empty() {
        return false;
    }
    // Compare even when the header is missing so the work done does not depend
    // on whether a token was supplied.
    let provided = provided.unwrap_or("");
    constant_time_eq(provided.as_bytes(), expected.as_bytes())
}

/// The request's `Host` header must name exactly the loopback interface and
/// the port this server is bound to. This blocks DNS-rebinding attacks where a
/// remote hostname resolves to 127.0.0.1.
pub fn host_allowed(host: Option<&str>, port: u16) -> bool {
    let Some(host) = host else {
        return false;
    };
    let lower = host.trim().to_ascii_lowercase();
    if lower.is_empty() {
        return false;
    }
    lower == format!("127.0.0.1:{port}") || lower == format!("localhost:{port}")
}

/// State-changing browser requests must either omit `Origin` (non-browser
/// clients, curl, tests) or carry exactly this server's origin. A missing
/// `Origin` is allowed because the session token header already cannot be sent
/// cross-origin without a CORS preflight, which this server never grants.
pub fn origin_allowed(origin: Option<&str>, port: u16) -> bool {
    let Some(origin) = origin else {
        return true;
    };
    let candidate = origin.trim();
    candidate.eq_ignore_ascii_case(&format!("http://127.0.0.1:{port}"))
        || candidate.eq_ignore_ascii_case(&format!("http://localhost:{port}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generated_tokens_are_256_bit_lowercase_hex_and_unique() {
        let first = generate_session_token();
        let second = generate_session_token();
        assert_eq!(first.len(), TOKEN_BYTES * 2);
        assert!(first
            .bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase()));
        assert_ne!(first, second, "two OsRng tokens must not collide");
    }

    #[test]
    fn token_check_is_constant_time_style_and_rejects_missing_or_wrong() {
        let expected = "a".repeat(64);
        assert!(token_matches(&expected, Some(&expected)));
        let mut wrong = expected.clone();
        wrong.replace_range(63..64, "b");
        assert!(!token_matches(&expected, Some(&wrong)));
        assert!(!token_matches(&expected, Some("short")));
        assert!(!token_matches(&expected, Some(&expected[..63])));
        assert!(!token_matches(&expected, Some("")));
        assert!(!token_matches(&expected, None));
        // An empty server token must never authenticate.
        assert!(!token_matches("", Some("")));
    }

    #[test]
    fn host_must_be_exact_loopback_with_the_bound_port() {
        assert!(host_allowed(Some("127.0.0.1:43210"), 43210));
        assert!(host_allowed(Some("localhost:43210"), 43210));
        assert!(host_allowed(Some("LOCALHOST:43210"), 43210));
        assert!(host_allowed(Some(" 127.0.0.1:43210 "), 43210));

        for bad in [
            None,
            Some(""),
            Some("127.0.0.1"),
            Some("127.0.0.1:1"),
            Some("127.0.0.1:43211"),
            Some("localhost"),
            Some("localhost:43211"),
            Some("evil.example:43210"),
            Some("127.0.0.1.evil.example:43210"),
            Some("127.0.0.1:43210.evil.example"),
            Some("127.0.0.1:43210@evil.example"),
            Some("[::1]:43210"),
            Some("localhost.:43210"),
            Some("127.0.0.2:43210"),
        ] {
            assert!(!host_allowed(bad, 43210), "{bad:?} must be rejected");
        }
    }

    #[test]
    fn origin_is_optional_but_must_be_same_origin_when_present() {
        assert!(origin_allowed(None, 43210));
        assert!(origin_allowed(Some("http://127.0.0.1:43210"), 43210));
        assert!(origin_allowed(Some("http://localhost:43210"), 43210));
        assert!(origin_allowed(Some("HTTP://LOCALHOST:43210"), 43210));

        for bad in [
            Some("null"),
            Some(""),
            Some("http://127.0.0.1:43211"),
            Some("http://127.0.0.1"),
            Some("https://127.0.0.1:43210"),
            Some("http://localhost:43211"),
            Some("http://evil.example:43210"),
            Some("http://evil.example"),
            Some("http://127.0.0.1:43210.evil.example"),
            Some("http://127.0.0.1:43210/"),
            Some("file://"),
            Some("ws://127.0.0.1:43210"),
        ] {
            assert!(!origin_allowed(bad, 43210), "{bad:?} must be rejected");
        }
    }
}
