//! P2P and `.onion` parser properties (v0.4.0).

use kostacon_core::types::Hash32;
use kostacon_net::protocol::{
    encode_frame, read_frame, FrameReader, Message, VersionMessage, MAX_FRAME_BYTES,
};
use kostacon_net::transport::{is_onion_addr, is_onion_host, is_valid_peer_addr, split_host_port};
use proptest::prelude::*;
use std::io::Cursor;

fn small_message() -> impl Strategy<Value = Message> {
    prop_oneof![
        any::<u64>().prop_map(|nonce| Message::Ping { nonce }),
        any::<u64>().prop_map(|nonce| Message::Pong { nonce }),
        (any::<u64>(), any::<u32>())
            .prop_map(|(from_height, limit)| Message::GetHeaders { from_height, limit }),
        (any::<u64>(), any::<u32>())
            .prop_map(|(from_height, limit)| Message::GetBlocks { from_height, limit }),
        any::<Hash32>().prop_map(|txid| Message::GetTxProof { txid }),
        any::<Hash32>().prop_map(|hash| Message::GetBlock { hash }),
        prop::collection::vec("[-_a-zA-Z0-9]{1,20}", 0..8)
            .prop_map(|addrs| Message::Peers { addrs }),
        (any::<Hash32>(), any::<u64>()).prop_map(|(chain_id, height)| {
            Message::Version(VersionMessage {
                protocol: 3,
                chain_id,
                height,
                tip: [7u8; 32],
                listen_addr: None,
                agent: "proptest".into(),
            })
        }),
    ]
}

fn valid_onion_label() -> impl Strategy<Value = String> {
    "[a-z2-7]{56}".prop_map(|label| format!("{label}.onion"))
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(128))]

    #[test]
    fn prop_message_frame_roundtrip(msg in small_message()) {
        let frame = encode_frame(&msg).unwrap();
        prop_assert!(frame.len() >= 5);
        let decoded = read_frame(&mut Cursor::new(&frame)).unwrap();
        let decoded_debug = format!("{decoded:?}");
        let message_debug = format!("{msg:?}");
        prop_assert_eq!(decoded_debug, message_debug);
        let mut reader = FrameReader::new();
        reader.push(&frame);
        prop_assert!(reader.next_frame().unwrap().is_some());
        prop_assert!(reader.next_frame().unwrap().is_none());
    }

    #[test]
    fn prop_frame_reader_handles_arbitrary_chunking(
        messages in prop::collection::vec(small_message(), 1..5),
        chunk_sizes in prop::collection::vec(1usize..17, 64),
    ) {
        let mut wire = Vec::new();
        for msg in &messages {
            wire.extend_from_slice(&encode_frame(msg).unwrap());
        }
        let mut reader = FrameReader::new();
        let mut decoded = Vec::new();
        let mut pos = 0usize;
        let mut chunk = 0usize;
        while pos < wire.len() {
            let n = chunk_sizes[chunk % chunk_sizes.len()].min(wire.len() - pos);
            reader.push(&wire[pos..pos + n]);
            pos += n;
            chunk += 1;
            while let Some(msg) = reader.next_frame().unwrap() {
                decoded.push(msg);
            }
        }
        prop_assert_eq!(decoded.len(), messages.len());
        for (a, b) in decoded.iter().zip(&messages) {
            let decoded_debug = format!("{a:?}");
            let expected_debug = format!("{b:?}");
            prop_assert_eq!(decoded_debug, expected_debug);
        }
        prop_assert!(reader.next_frame().unwrap().is_none());
    }

    #[test]
    fn prop_frame_reader_rejects_oversized_and_zero_length(
        len in prop_oneof![Just(0u32), Just(MAX_FRAME_BYTES as u32 + 1), Just(u32::MAX)],
        tail in prop::collection::vec(any::<u8>(), 0..32),
    ) {
        let mut wire = len.to_be_bytes().to_vec();
        wire.extend_from_slice(&tail);
        let mut reader = FrameReader::new();
        reader.push(&wire);
        prop_assert!(reader.next_frame().is_err());
        prop_assert!(read_frame(&mut Cursor::new(&wire)).is_err());
    }

    #[test]
    fn prop_invalid_json_is_rejected_but_never_panics(
        payload in prop::collection::vec(any::<u8>(), 0..128),
    ) {
        let mut wire = (payload.len() as u32).to_be_bytes().to_vec();
        wire.extend_from_slice(&payload);
        let mut reader = FrameReader::new();
        reader.push(&wire);
        let _ = reader.next_frame();
        let _ = read_frame(&mut Cursor::new(&wire));
        // No assertion on validity: arbitrary bytes may accidentally be valid
        // JSON; the property is that neither path panics.
    }

    #[test]
    fn prop_partial_frame_is_buffered_without_error(
        msg in small_message(),
        cut in 1usize..=4,
    ) {
        let frame = encode_frame(&msg).unwrap();
        prop_assume!(frame.len() > cut);
        let mut reader = FrameReader::new();
        reader.push(&frame[..cut]);
        prop_assert!(reader.next_frame().unwrap().is_none());
        reader.push(&frame[cut..]);
        let decoded = reader.next_frame().unwrap().unwrap();
        let decoded_debug = format!("{decoded:?}");
        let message_debug = format!("{msg:?}");
        prop_assert_eq!(decoded_debug, message_debug);
        prop_assert!(reader.next_frame().unwrap().is_none());
    }

    #[test]
    fn prop_frame_never_decodes_more_bytes_than_it_consumed(
        payload in prop::collection::vec(any::<u8>(), 0..128),
    ) {
        let mut wire = (payload.len() as u32).to_be_bytes().to_vec();
        wire.extend_from_slice(&payload);
        let mut reader = FrameReader::new();
        reader.push(&wire);
        if let Ok(Some(msg)) = reader.next_frame() {
            let re = encode_frame(&msg).unwrap();
            prop_assert!(re.len() <= wire.len());
        }
    }

    #[test]
    fn prop_valid_v3_onion_host_and_addr_are_accepted(
        host in valid_onion_label(),
        port in 1u16..=u16::MAX,
    ) {
        prop_assert!(is_onion_host(&host));
        prop_assert!(is_onion_host(&host.to_ascii_uppercase()));
        let addr = format!("{host}:{port}");
        prop_assert!(is_onion_addr(&addr));
        prop_assert_eq!(split_host_port(&addr).unwrap(), (host.clone(), port));
        prop_assert!(is_valid_peer_addr(&addr, true));
        prop_assert!(!is_valid_peer_addr(&addr, false));
    }

    #[test]
    fn prop_invalid_onion_labels_are_rejected(
        label in prop::sample::select(vec![
            "a".repeat(55),
            "a".repeat(57),
            "a".repeat(64),
            format!("0{}", "a".repeat(55)),
            format!("8{}", "a".repeat(55)),
            format!("1{}", "a".repeat(55)),
            format!("-{}", "a".repeat(55)),
        ]),
    ) {
        let host = format!("{label}.onion");
        prop_assert!(!is_onion_host(&host));
        let addr = format!("{}:18080", host);
        prop_assert!(!is_onion_addr(&addr));
        prop_assert!(!is_valid_peer_addr(&addr, true));
    }

    #[test]
    fn prop_host_port_parser_rejects_missing_or_zero_ports(
        host in "[a-z0-9.]{1,20}",
        port in prop_oneof![Just(0u16), Just(1u16), Just(u16::MAX)],
    ) {
        let addr = format!("{host}:{port}");
        if port == 0 {
            prop_assert!(split_host_port(&addr).is_none());
        } else {
            prop_assert_eq!(split_host_port(&addr).unwrap().1, port);
        }
        prop_assert!(split_host_port(&host).is_none());
    }

    #[test]
    fn prop_clearnet_ip_literals_are_valid_peer_addresses(
        a in any::<u8>(),
        b in any::<u8>(),
        c in any::<u8>(),
        d in any::<u8>(),
        port in 1u16..=u16::MAX,
    ) {
        let addr = format!("{a}.{b}.{c}.{d}:{port}");
        prop_assert!(is_valid_peer_addr(&addr, false));
        prop_assert!(is_valid_peer_addr(&addr, true));
        prop_assert!(!is_onion_addr(&addr));
    }
}
