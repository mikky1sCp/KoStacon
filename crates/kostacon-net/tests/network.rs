//! Network-layer tests over real loopback TCP sockets with a mock `NodeApi`:
//! eclipse-protection connection limits (per-IP outbound diversity, global
//! outbound cap, inbound cap), handshake rejection (protocol / chain id), and
//! the bounded discovered-peer pool.

use kostacon_core::params::P2P_PROTOCOL_VERSION;
use kostacon_net::{Message, Network, NetworkConfig, NodeApi, VersionMessage};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const CHAIN: [u8; 32] = [7u8; 32];

struct MockApi {
    chain_id: [u8; 32],
    protocol: u32,
    seen: Arc<Mutex<Vec<(u64, Message)>>>,
}

impl NodeApi for MockApi {
    fn local_version(&self) -> VersionMessage {
        VersionMessage {
            protocol: self.protocol,
            chain_id: self.chain_id,
            height: 0,
            tip: [0u8; 32],
            listen_addr: None,
            agent: "mock-node/0.3.0".into(),
        }
    }

    fn on_peer_connected(&self, _remote: &VersionMessage) -> Vec<Message> {
        Vec::new()
    }

    fn on_message(&self, message: Message) -> Vec<Message> {
        self.seen.lock().unwrap().push((0, message));
        Vec::new()
    }

    fn on_peer_message(&self, peer_id: u64, message: Message) -> Vec<Message> {
        self.seen.lock().unwrap().push((peer_id, message));
        Vec::new()
    }
}

type SeenMessages = Arc<Mutex<Vec<(u64, Message)>>>;

fn start(chain_id: [u8; 32], config: NetworkConfig) -> (Arc<Network>, SeenMessages) {
    let seen = Arc::new(Mutex::new(Vec::new()));
    let api: Arc<dyn NodeApi> = Arc::new(MockApi {
        chain_id,
        protocol: P2P_PROTOCOL_VERSION,
        seen: seen.clone(),
    });
    let net = Network::start(config, api).expect("start mock network");
    (net, seen)
}

fn cfg(seeds: Vec<String>) -> NetworkConfig {
    NetworkConfig {
        listen_addr: "127.0.0.1:0".to_string(),
        seed_peers: seeds,
        ..NetworkConfig::default()
    }
}

fn wait_for<F: FnMut() -> bool>(mut predicate: F, timeout: Duration) -> bool {
    let deadline = Instant::now() + timeout;
    loop {
        if predicate() {
            return true;
        }
        if Instant::now() >= deadline {
            return false;
        }
        std::thread::sleep(Duration::from_millis(25));
    }
}

#[test]
fn per_ip_outbound_limit_blocks_single_host_eclipse() {
    // Three honest peers, all on loopback (same IP as seen by the dialer).
    let s1 = start(CHAIN, cfg(vec![])).0;
    let s2 = start(CHAIN, cfg(vec![])).0;
    let s3 = start(CHAIN, cfg(vec![])).0;
    let seeds = vec![
        s1.local_addr().to_string(),
        s2.local_addr().to_string(),
        s3.local_addr().to_string(),
    ];
    let mut c = cfg(seeds);
    c.max_outbound = 8;
    c.max_outbound_per_ip = 1;
    let client = start(CHAIN, c).0;

    assert!(
        wait_for(|| client.peer_count() == 1, Duration::from_secs(5)),
        "client did not connect to one peer: stats={:?}",
        client.stats()
    );
    // Let several dial loops run: the other two same-IP seeds must stay blocked.
    std::thread::sleep(Duration::from_millis(900));
    let stats = client.stats();
    assert_eq!(
        stats.outbound_peers, 1,
        "per-IP limit must cap outbound at 1: {stats:?}"
    );
    assert_eq!(client.peer_count(), 1);
    assert!(
        stats.outbound_rejected_per_ip >= 2,
        "rejections by per-IP diversity must be counted: {stats:?}"
    );
    assert_eq!(
        stats.outbound_rejected_limit, 0,
        "global cap was not reached: {stats:?}"
    );

    for n in [client, s1, s2, s3] {
        n.shutdown();
    }
}

#[test]
fn max_outbound_and_max_inbound_caps_are_enforced() {
    // --- global outbound cap ---
    let s1 = start(CHAIN, cfg(vec![])).0;
    let s2 = start(CHAIN, cfg(vec![])).0;
    let s3 = start(CHAIN, cfg(vec![])).0;
    let mut c = cfg(vec![
        s1.local_addr().to_string(),
        s2.local_addr().to_string(),
        s3.local_addr().to_string(),
    ]);
    c.max_outbound = 2;
    c.max_outbound_per_ip = 8;
    let client = start(CHAIN, c).0;
    assert!(
        wait_for(
            || client.stats().outbound_peers == 2,
            Duration::from_secs(5)
        ),
        "client did not fill its 2 outbound slots: {:?}",
        client.stats()
    );
    std::thread::sleep(Duration::from_millis(800));
    let stats = client.stats();
    assert_eq!(stats.outbound_peers, 2, "outbound cap must hold: {stats:?}");
    assert!(
        stats.outbound_rejected_limit >= 1,
        "third dial must be rejected by the cap: {stats:?}"
    );
    assert_eq!(stats.outbound_rejected_per_ip, 0);
    for n in [client, s1, s2, s3] {
        n.shutdown();
    }

    // --- inbound cap: a single inbound slot accepts one client only ---
    let mut sc = cfg(vec![]);
    sc.max_inbound = 1;
    let server = start(CHAIN, sc).0;
    let server_addr = server.local_addr().to_string();
    let c1 = start(CHAIN, cfg(vec![server_addr.clone()])).0;
    assert!(wait_for(
        || c1.peer_count() == 1 && server.peer_count() == 1,
        Duration::from_secs(5)
    ));
    let c2 = start(CHAIN, cfg(vec![server_addr])).0;
    assert!(
        wait_for(
            || server.stats().inbound_rejected_limit >= 1,
            Duration::from_secs(5)
        ),
        "second inbound connection was not rejected: {:?}",
        server.stats()
    );
    std::thread::sleep(Duration::from_millis(500));
    let stats = server.stats();
    assert_eq!(stats.inbound_peers, 1, "inbound cap must hold: {stats:?}");
    assert_eq!(server.peer_count(), 1);
    assert_eq!(c1.peer_count(), 1, "first client keeps its slot");
    assert_eq!(
        c2.peer_count(),
        0,
        "second client must not hold a peer slot"
    );
    for n in [c2, c1, server] {
        n.shutdown();
    }
}

#[test]
fn handshake_rejects_wrong_chain_id_and_protocol_version() {
    let server = start(CHAIN, cfg(vec![])).0;
    let addr = server.local_addr().to_string();

    // Different chain id -> rejected in both directions.
    let wrong_chain = start([9u8; 32], cfg(vec![addr.clone()])).0;
    std::thread::sleep(Duration::from_millis(700));
    assert_eq!(
        wrong_chain.peer_count(),
        0,
        "different chain id must not connect"
    );
    assert_eq!(server.peer_count(), 0);

    // Different P2P protocol version -> rejected.
    let mut pc = cfg(vec![addr.clone()]);
    pc.max_outbound = 1;
    let seen = Arc::new(Mutex::new(Vec::new()));
    let bad_proto_api: Arc<dyn NodeApi> = Arc::new(MockApi {
        chain_id: CHAIN,
        protocol: P2P_PROTOCOL_VERSION + 1,
        seen,
    });
    let bad_proto = Network::start(pc, bad_proto_api).unwrap();
    std::thread::sleep(Duration::from_millis(700));
    assert_eq!(
        bad_proto.peer_count(),
        0,
        "wrong protocol version must not connect"
    );
    assert_eq!(server.peer_count(), 0);

    // Same chain id and protocol -> connects.
    let good = start(CHAIN, cfg(vec![addr])).0;
    assert!(
        wait_for(
            || good.peer_count() == 1 && server.peer_count() == 1,
            Duration::from_secs(5)
        ),
        "valid peer did not connect"
    );
    for n in [good, bad_proto, wrong_chain, server] {
        n.shutdown();
    }
}

#[test]
fn discovered_peer_pool_is_bounded_and_deduplicated() {
    let mut c = cfg(vec![]);
    c.max_outbound = 1;
    let (net, _seen) = start(CHAIN, c);

    let added = net.add_peer_candidates(vec![
        "".into(),
        "not-an-address".into(),
        "127.0.0.1:1".into(),
        "127.0.0.1:1".into(),
        "  127.0.0.1:2  ".into(),
    ]);
    assert_eq!(added, 2, "only valid, new addresses are added");
    assert_eq!(net.stats().discovered_peers, 2);

    // Feed far more than the bound; the pool never exceeds MAX_DISCOVERED_PEERS.
    let many: Vec<String> = (1000..1200).map(|p| format!("127.0.0.1:{p}")).collect();
    let added = net.add_peer_candidates(many);
    assert_eq!(added, 62, "pool must stop at MAX_DISCOVERED_PEERS (64)");
    assert_eq!(net.stats().discovered_peers, 64);
    assert_eq!(
        net.add_peer_candidates(vec!["127.0.0.1:1000".into()]),
        0,
        "pool stays full and deduplicated"
    );
    net.shutdown();
}

#[test]
fn dandelion_epochs_rotate_by_blocks_and_use_epoch_stem_peers() {
    // Two honest peers so the client has outbound connections.
    let (p1, p1_seen) = start(CHAIN, cfg(vec![]));
    let (p2, p2_seen) = start(CHAIN, cfg(vec![]));
    let mut c = cfg(vec![
        p1.local_addr().to_string(),
        p2.local_addr().to_string(),
    ]);
    c.dandelion.stem_hops = 2;
    c.dandelion.fluff_probability_percent = 0; // always originate on the stem
    c.dandelion.per_hop_fluff_probability_percent = 0;
    c.dandelion.epoch_blocks = 5;
    let (client, _seen) = start(CHAIN, c);
    assert!(wait_for(
        || client.stats().outbound_peers == 2,
        Duration::from_secs(5)
    ));
    let stats = client.stats();
    assert_eq!(stats.dandelion_epoch, 0);
    assert_eq!(stats.epoch_blocks, 5);
    assert_eq!(stats.per_hop_fluff_probability_percent, 0);

    // Observing 4 new blocks does not rotate; the 5th does.
    client.note_block_height(4);
    assert_eq!(client.current_epoch(), 0);
    client.note_block_height(5);
    assert_eq!(client.current_epoch(), 1);
    assert_eq!(client.stats().epoch_rotations, 1);
    let stem_peers = client.epoch_stem_peers();
    assert_eq!(
        stem_peers.len(),
        2,
        "epoch snapshot must hold both outbound peers"
    );
    // Without new blocks, re-noting the same height does not rotate again.
    client.note_block_height(5);
    assert_eq!(client.current_epoch(), 1);
    // Observing 5 more blocks rotates to epoch 2.
    client.note_block_height(10);
    assert_eq!(client.current_epoch(), 2);
    assert_eq!(client.stats().epoch_rotations, 2);

    // Force rotation is deterministic in epoch number.
    client.force_epoch_rotation(11);
    assert_eq!(client.current_epoch(), 3);

    // A locally originated tx goes to exactly one stem peer as StemTx, and the
    // chosen peer is part of the epoch stem set.
    let tx = dummy_tx(1);
    let fluffed = client.relay_transaction(&tx, true);
    assert!(
        !fluffed,
        "p_fluff/origin-fluff are 0 and peers exist -> stem phase"
    );
    let target = client
        .pick_stem_forward(&tx.txid(), None)
        .expect("a stem peer must be selected");
    assert!(client.epoch_stem_peers().contains(&target));
    let seen_stem = |seen: &Arc<Mutex<Vec<(u64, Message)>>>| {
        seen.lock()
            .unwrap()
            .iter()
            .any(|(_, m)| matches!(m, Message::StemTx { hops: 0, tx: t } if t.txid() == tx.txid()))
    };
    assert!(
        wait_for(
            || seen_stem(&p1_seen) ^ seen_stem(&p2_seen),
            Duration::from_secs(5)
        ),
        "exactly one peer must receive StemTx(hops=0)"
    );
    assert_eq!(client.stats().stem_sent, 1);
    assert_eq!(client.stats().fluff_sent, 0);
    for n in [client, p1, p2] {
        n.shutdown();
    }
}

#[test]
fn per_hop_fluff_probability_one_hundred_always_fluffs_and_zero_never_does() {
    let p1 = start(CHAIN, cfg(vec![])).0;
    let mut c = cfg(vec![p1.local_addr().to_string()]);
    c.dandelion.per_hop_fluff_probability_percent = 100;
    let (client, _seen) = start(CHAIN, c);
    assert!(wait_for(
        || client.stats().outbound_peers == 1,
        Duration::from_secs(5)
    ));
    let before = client.stats().hop_fluffs;
    for _ in 0..8 {
        // 100% per-hop fluff always returns true and increments hop_fluffs.
        assert!(client.should_fluff_at_hop());
    }
    assert_eq!(client.stats().hop_fluffs, before + 8);
    // Non-local relay respects per-hop fluff (100%) and broadcasts as fluff.
    let tx = dummy_tx(2);
    assert!(client.relay_transaction(&tx, false));
    assert_eq!(client.stats().fluff_sent, 1);

    let mut c2 = cfg(vec![p1.local_addr().to_string()]);
    c2.dandelion.per_hop_fluff_probability_percent = 0;
    let (client2, _seen2) = start(CHAIN, c2);
    assert!(wait_for(
        || client2.stats().outbound_peers == 1,
        Duration::from_secs(5)
    ));
    for _ in 0..8 {
        assert!(!client2.should_fluff_at_hop());
    }
    assert_eq!(client2.stats().hop_fluffs, 0);
    for n in [client2, client, p1] {
        n.shutdown();
    }
}

#[test]
fn default_config_disables_cover_traffic_and_uses_tcp() {
    let c = NetworkConfig::default();
    assert_eq!(c.transport, kostacon_net::TransportChoice::Tcp);
    assert_eq!(c.dandelion.epoch_secs, 600);
    assert_eq!(c.dandelion.epoch_blocks, 300);
    assert_eq!(c.dandelion.per_hop_fluff_probability_percent, 10);
    let (net, _seen) = start(CHAIN, cfg(vec![]));
    assert_eq!(net.transport_name(), "tcp");
    assert_eq!(net.stats().transport, "tcp");
    // Onion gossip is rejected on plain TCP.
    let onion = format!("{}.onion:18080", "a".repeat(56));
    assert_eq!(net.add_peer_candidates(vec![onion]), 0);
    // Requesting Tor without the feature fails explicitly at start.
    let mut t = cfg(vec![]);
    t.transport = kostacon_net::TransportChoice::Tor {
        proxy_addr: "127.0.0.1:9050".into(),
    };
    let seen = Arc::new(Mutex::new(Vec::new()));
    let api: Arc<dyn NodeApi> = Arc::new(MockApi {
        chain_id: CHAIN,
        protocol: P2P_PROTOCOL_VERSION,
        seen,
    });
    let res = Network::start(t, api);
    #[cfg(not(feature = "tor"))]
    assert!(
        res.is_err(),
        "tor transport must be refused without the feature"
    );
    #[cfg(feature = "tor")]
    {
        // With the feature it starts (the proxy is dialled lazily).
        assert!(res.is_ok());
        res.unwrap().shutdown();
    }
    net.shutdown();
}

fn dummy_tx(nonce: u8) -> kostacon_core::types::Transaction {
    use kostacon_core::types::Transaction;
    Transaction {
        version: kostacon_core::params::TX_VERSION,
        coinbase_height: None,
        fee_tier: nonce,
        inputs: Vec::new(),
        outputs: Vec::new(),
        fee_commitment: None,
        fee_range_proof: None,
        tx_pub_key: [nonce; 32],
        coinbase_proof: None,
    }
}

#[cfg(feature = "tor")]
#[test]
fn tor_transport_bootstraps_and_connects_to_onion_seed_through_mock_socks5() {
    use kostacon_net::transport::testing::MockSocks5;
    use kostacon_net::{TorTransport, Transport, TransportChoice};

    // Server listens on loopback TCP; the mock SOCKS5 proxy maps an .onion
    // address to that listener, mimicking a Tor hidden service.
    let server = start(CHAIN, cfg(vec![])).0;
    let server_addr = server.local_addr();
    let mock = MockSocks5::start(Some(server_addr));
    let tor = Arc::new(TorTransport::new(&mock.addr.to_string()).unwrap());
    assert!(tor.supports_onion());
    assert_eq!(tor.name(), "tor");

    let onion_host = format!("{}.onion", "d".repeat(56));
    let onion_addr = format!("{onion_host}:18080");
    let mut c = cfg(vec![onion_addr.clone()]);
    c.transport = TransportChoice::Tor {
        proxy_addr: mock.addr.to_string(),
    };
    // start_with_transport with the real TorTransport (same code path as
    // `Network::start` with TransportChoice::Tor).
    let seen = Arc::new(Mutex::new(Vec::new()));
    let api: Arc<dyn NodeApi> = Arc::new(MockApi {
        chain_id: CHAIN,
        protocol: P2P_PROTOCOL_VERSION,
        seen,
    });
    let client = Network::start_with_transport(c.clone(), api, tor.clone()).unwrap();
    assert_eq!(client.transport_name(), "tor");
    assert!(
        wait_for(
            || client.peer_count() == 1 && server.peer_count() == 1,
            Duration::from_secs(8)
        ),
        "client did not connect to onion seed through mock SOCKS5: client={:?} server={:?}",
        client.stats(),
        server.stats()
    );
    let reqs = mock.requests.lock().unwrap().clone();
    assert!(
        reqs.iter().any(|(h, p)| h == &onion_host && *p == 18080),
        "SOCKS5 CONNECT must carry the .onion host and port: {reqs:?}"
    );
    // Gossiped .onion peers are accepted by the Tor transport...
    let other_onion = format!("{}.onion:18081", "e".repeat(56));
    assert_eq!(client.add_peer_candidates(vec![other_onion]), 1);

    // ...and `Network::start` with TransportChoice::Tor uses the same TorTransport.
    let api2: Arc<dyn NodeApi> = Arc::new(MockApi {
        chain_id: CHAIN,
        protocol: P2P_PROTOCOL_VERSION,
        seen: Arc::new(Mutex::new(Vec::new())),
    });
    c.seed_peers = vec![onion_addr];
    c.max_outbound = 2;
    let client2 = Network::start(c, api2).expect("tor transport via config");
    assert_eq!(client2.transport_name(), "tor");
    assert!(wait_for(
        || client2.peer_count() == 1,
        Duration::from_secs(8)
    ));

    client2.shutdown();
    client.shutdown();
    server.shutdown();
}
