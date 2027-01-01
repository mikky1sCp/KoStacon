//! v0.7.0 network hardening properties (AUD-006/AUD-007).
//!
//! These complement `parser_properties.rs` with explicit coverage of the
//! bounded `Version.listen_addr`, gossip address filtering without DNS
//! resolution, frame buffering/allocation discipline and frame-length
//! boundaries introduced by the v0.7.0 audit fixes.

use kostacon_core::types::Hash32;
use kostacon_net::protocol::{
    encode_frame, read_frame, FrameReader, Message, VersionMessage, MAX_FRAME_BYTES,
    MAX_LISTEN_ADDR_BYTES,
};
use kostacon_net::transport::{
    is_onion_host, is_valid_listen_addr, is_valid_peer_addr, split_host_port,
};
use proptest::prelude::*;
use std::io::Cursor;

fn valid_ipv4_strategy() -> impl Strategy<Value = String> {
    (
        any::<u8>(),
        any::<u8>(),
        any::<u8>(),
        any::<u8>(),
        1u16..=u16::MAX,
    )
        .prop_map(|(a, b, c, d, port)| format!("{a}.{b}.{c}.{d}:{port}"))
}

fn valid_onion_label() -> impl Strategy<Value = String> {
    "[a-z2-7]{56}".prop_map(|label| format!("{label}.onion"))
}

fn valid_listen_host() -> impl Strategy<Value = String> {
    prop_oneof![
        valid_ipv4_strategy().prop_map(|a| a.rsplit_once(':').unwrap().0.to_string()),
        "[a-z0-9]([a-z0-9-]{0,20}[a-z0-9])?".prop_map(|l| format!("{l}.test")),
    ]
}

fn small_message() -> impl Strategy<Value = Message> {
    prop_oneof![
        any::<u64>().prop_map(|nonce| Message::Ping { nonce }),
        (any::<u64>(), any::<u32>())
            .prop_map(|(from_height, limit)| Message::GetHeaders { from_height, limit }),
        (any::<u64>(), any::<u32>())
            .prop_map(|(from_height, limit)| Message::GetBlocks { from_height, limit }),
        any::<Hash32>().prop_map(|txid| Message::GetTxProof { txid }),
        any::<Hash32>().prop_map(|hash| Message::GetBlock { hash }),
    ]
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(96))]

    #[test]
    fn prop_valid_listen_addr_version_roundtrips(
        host in valid_listen_host(),
        port in 1u16..=u16::MAX,
        agent in "[ -~]{0,32}",
        height in any::<u64>(),
    ) {
        let addr = format!("{host}:{port}");
        prop_assume!(addr.len() <= MAX_LISTEN_ADDR_BYTES);
        prop_assert!(is_valid_listen_addr(&addr));
        let msg = Message::Version(VersionMessage {
            protocol: 3,
            chain_id: [9u8; 32],
            height,
            tip: [3u8; 32],
            listen_addr: Some(addr),
            agent,
        });
        let frame = encode_frame(&msg).unwrap();
        let decoded = read_frame(&mut Cursor::new(&frame)).unwrap();
        let got = format!("{decoded:?}");
        let want = format!("{msg:?}");
        prop_assert_eq!(got, want);
    }

    #[test]
    fn prop_version_listen_addr_over_limit_is_rejected(
        extra in 1usize..=64,
        port in 1u16..=u16::MAX,
    ) {
        let host = "a".repeat(MAX_LISTEN_ADDR_BYTES + extra);
        let addr = format!("{host}:{port}");
        prop_assert!(addr.len() > MAX_LISTEN_ADDR_BYTES);
        let msg = Message::Version(VersionMessage {
            protocol: 3,
            chain_id: [1u8; 32],
            height: 0,
            tip: [0u8; 32],
            listen_addr: Some(addr),
            agent: "proptest".into(),
        });
        prop_assert!(encode_frame(&msg).is_err());
    }

    #[test]
    fn prop_gossip_rejects_hostnames_without_resolution(
        label in "[a-z][a-z0-9-]{0,15}",
        suffix in prop_oneof![Just("com"), Just("org"), Just("test")],
        port in 1u16..=u16::MAX,
    ) {
        let addr = format!("{label}.{suffix}:{port}");
        prop_assert!(!is_valid_peer_addr(&addr, false));
        prop_assert!(!is_valid_peer_addr(&addr, true));
    }

    #[test]
    fn prop_gossip_accepts_ipv4_literals(
        addr in valid_ipv4_strategy(),
    ) {
        let (host, port) = split_host_port(&addr).unwrap();
        prop_assert!(host.parse::<std::net::Ipv4Addr>().is_ok());
        prop_assert!(port > 0);
        prop_assert!(is_valid_peer_addr(&addr, false));
        prop_assert!(is_valid_peer_addr(&addr, true));
    }

    #[test]
    fn prop_gossip_accepts_ipv6_literals(
        segments in prop::collection::vec(any::<u16>(), 8),
        port in 1u16..=u16::MAX,
    ) {
        let host = segments
            .iter()
            .map(|s| format!("{s:x}"))
            .collect::<Vec<_>>()
            .join(":");
        let addr = format!("[{host}]:{port}");
        let (parsed_host, parsed_port) = split_host_port(&addr).unwrap();
        prop_assert_eq!(parsed_host, host);
        prop_assert_eq!(parsed_port, port);
        prop_assert!(is_valid_peer_addr(&addr, false));
        prop_assert!(is_valid_peer_addr(&addr, true));
    }

    #[test]
    fn prop_gossip_onion_requires_allow_flag(
        label in valid_onion_label(),
        port in 1u16..=u16::MAX,
    ) {
        let addr = format!("{label}:{port}");
        prop_assert!(is_onion_host(&label));
        prop_assert!(is_valid_peer_addr(&addr, true));
        prop_assert!(!is_valid_peer_addr(&addr, false));
    }

    #[test]
    fn prop_gossip_rejects_malformed_onion_even_when_allowed(
        label in "[A-Za-z0-9]{1,64}",
        port in 1u16..=u16::MAX,
    ) {
        let host = format!("{label}.onion");
        prop_assume!(!is_onion_host(&host));
        let addr = format!("{host}:{port}");
        prop_assert!(!is_valid_peer_addr(&addr, true));
        prop_assert!(!is_valid_peer_addr(&addr, false));
    }

    #[test]
    fn prop_split_host_port_rejects_invalid_forms(
        host in "[a-z0-9.-]{1,24}",
        port in 1u16..=u16::MAX,
    ) {
        let zero_port = format!("{host}:0");
        let no_port = host.clone();
        let bare_v6 = format!("::{port}");
        let valid = format!("{host}:{port}");
        prop_assert!(split_host_port(&zero_port).is_none());
        prop_assert!(split_host_port(&no_port).is_none());
        prop_assert!(split_host_port(":80").is_none());
        prop_assert!(split_host_port(&bare_v6).is_none());
        prop_assert_eq!(split_host_port(&valid), Some((host, port)));
    }

    #[test]
    fn prop_frame_reader_buffers_only_received_partial_bytes(
        len in 1u32..=4096,
        prefix_part in 0usize..=4,
        payload_len in 0usize..=64,
        payload in prop::collection::vec(any::<u8>(), 0..=64),
    ) {
        prop_assume!(payload_len <= payload.len());
        let mut wire = len.to_be_bytes().to_vec();
        wire.extend_from_slice(&payload[..payload_len]);
        let prefix = prefix_part.min(wire.len());
        let mut reader = FrameReader::new();
        reader.push(&wire[..prefix]);
        prop_assert_eq!(reader.buffered(), prefix);
        prop_assert!(reader.next_frame().unwrap().is_none());
        reader.push(&wire[prefix..]);
        prop_assert_eq!(reader.buffered(), wire.len());
        let complete = wire.len() >= 4 + len as usize;
        if complete {
            // The claimed length is fully buffered: the reader must either
            // decode a valid frame or reject the (random) payload, never ask
            // for more bytes or panic.
            prop_assert!(!matches!(reader.next_frame(), Ok(None)));
        } else {
            prop_assert!(reader.next_frame().unwrap().is_none());
        }
    }

    #[test]
    fn prop_frame_reader_rejects_invalid_length_prefixes_without_growing_buffer(
        len in prop_oneof![Just(0u32), (MAX_FRAME_BYTES as u32 + 1)..=u32::MAX],
    ) {
        let mut reader = FrameReader::new();
        reader.push(&len.to_be_bytes());
        prop_assert!(reader.next_frame().is_err());
        prop_assert_eq!(reader.buffered(), 4);
        prop_assert!(read_frame(&mut Cursor::new(len.to_be_bytes())).is_err());
    }

    #[test]
    fn prop_frame_length_prefix_equals_payload_length_and_roundtrips(
        msg in small_message(),
    ) {
        let frame = encode_frame(&msg).unwrap();
        let declared = u32::from_be_bytes([frame[0], frame[1], frame[2], frame[3]]) as usize;
        prop_assert_eq!(declared, frame.len() - 4);
        prop_assert!(declared > 0 && declared <= MAX_FRAME_BYTES);
        let decoded = read_frame(&mut Cursor::new(&frame)).unwrap();
        prop_assert_eq!(format!("{decoded:?}"), format!("{msg:?}"));
    }

    #[test]
    fn prop_getheader_and_getblocks_limits_are_preserved(
        from_height in any::<u64>(),
        limit in any::<u32>(),
    ) {
        for msg in [
            Message::GetHeaders { from_height, limit },
            Message::GetBlocks { from_height, limit },
        ] {
            let frame = encode_frame(&msg).unwrap();
            let decoded = read_frame(&mut Cursor::new(&frame)).unwrap();
            prop_assert_eq!(format!("{decoded:?}"), format!("{msg:?}"));
        }
    }
}
