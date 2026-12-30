//! Property tests for the payment URI encoder/parser and local QR encoder.

use kostacon_wallet::Wallet;
use kostacon_wallet_core::{PaymentUri, QrCode};
use proptest::prelude::*;

fn address_pool() -> Vec<String> {
    let wallet = Wallet::from_seed([0x5a; 32]);
    (0..12).map(|i| wallet.address_at(i).encode()).collect()
}

fn uri_text() -> impl Strategy<Value = String> {
    // Characters that exercise percent-encoding, query separators and UTF-8
    // while excluding control characters and lone surrogates.
    prop::collection::vec(
        prop::sample::select(vec![
            'a', 'Z', '0', ' ', '&', '?', '=', '%', '/', '+', '#', '-', '_', '.', ',', ':', ';',
            '!', '(', ')', 'П', 'р', 'и', 'в', 'е', 'т', '₿', '😀',
        ]),
        1..40,
    )
    .prop_map(|chars| chars.into_iter().collect())
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(128))]

    #[test]
    fn valid_uri_roundtrips_through_parse(
        address_index in 0usize..12,
        amount in 1u64..=10_000_000_000_000u64,
        label in uri_text(),
        message in uri_text(),
    ) {
        let addresses = address_pool();
        let uri = PaymentUri {
            address: addresses[address_index].clone(),
            amount_atomic: Some(amount),
            token: Some("kst".to_string()),
            label: Some(label.clone()),
            message: Some(message.clone()),
        };
        let rendered = uri.to_uri();
        let parsed = PaymentUri::parse(&rendered).unwrap();
        prop_assert_eq!(&parsed.address, &uri.address);
        prop_assert_eq!(parsed.amount_atomic, Some(amount));
        prop_assert_eq!(parsed.token.as_deref(), Some("kst"));
        // util::chars().count() == MAX is allowed; the text strategy is short.
        prop_assert_eq!(parsed.label.as_deref(), Some(label.as_str()));
        prop_assert_eq!(parsed.message.as_deref(), Some(message.as_str()));
        prop_assert_eq!(parsed, uri);
    }

    #[test]
    fn uri_without_amount_or_optional_fields_roundtrips(address_index in 0usize..12) {
        let addresses = address_pool();
        let uri = PaymentUri::for_address(&addresses[address_index]).unwrap();
        let parsed = PaymentUri::parse(&uri.to_uri()).unwrap();
        prop_assert_eq!(parsed, uri);
    }

    #[test]
    fn arbitrary_input_never_panics(input in prop::collection::vec(any::<char>(), 0..80)) {
        let text: String = input.into_iter().collect();
        let _ = PaymentUri::parse(&text);
        let _ = QrCode::encode(&text);
    }

    #[test]
    fn valid_frame_never_parses_as_foreign_scheme(address_index in 0usize..12) {
        let addresses = address_pool();
        let uri = PaymentUri::for_address(&addresses[address_index]).unwrap().to_uri();
        for scheme in ["http:", "bitcoin:", "kostaconx:", "KOSTACON2:"] {
            let foreign = uri.replacen("kostacon:", scheme, 1);
            prop_assert!(PaymentUri::parse(&foreign).is_err());
        }
    }

    #[test]
    fn unknown_token_is_always_rejected(
        address_index in 0usize..12,
        token in "[a-z]{1,12}",
    ) {
        prop_assume!(token != "kst");
        let addresses = address_pool();
        let text = format!("kostacon:{}?amount=1&token={token}", addresses[address_index]);
        prop_assert!(PaymentUri::parse(&text).is_err());
    }

    #[test]
    fn qr_encoder_is_deterministic_and_sized_by_version(payload in "[ -~]{1,400}") {
        let first = QrCode::encode(&payload).unwrap();
        let second = QrCode::encode(&payload).unwrap();
        prop_assert_eq!(&first, &second);
        prop_assert_eq!(first.size(), first.version() as usize * 4 + 17);
        prop_assert_eq!(first.to_bits().len(), first.size() * first.size());
        // The quiet-zone renderer always adds 4 modules on each side.
        prop_assert_eq!(first.render_ascii().lines().count(), first.size() + 8);
    }
}
