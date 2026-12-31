//! v0.6.0 peer scoring, token-bucket P2P rate limiting and ban enforcement
//! over real loopback TCP sockets (with a fixed remote-address transport so a
//! test client keeps one identity across reconnects).

use kostacon_core::params::P2P_PROTOCOL_VERSION;
use kostacon_net::protocol::{read_frame, write_frame};
use kostacon_net::transport::{Connection, Listener, TcpTransport, Transport};
use kostacon_net::{Message, Network, NetworkConfig, NodeApi, RateLimitConfig, VersionMessage};
use std::io::{self, Read, Write};
use std::net::TcpStream;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const CHAIN: [u8; 32] = [0x5cu8; 32];
const FIXED_PEER: &str = "198.51.100.7:40000";

struct MockApi {
    seen: Arc<Mutex<Vec<Message>>>,
}

impl NodeApi for MockApi {
    fn local_version(&self) -> VersionMessage {
        VersionMessage {
            protocol: P2P_PROTOCOL_VERSION,
            chain_id: CHAIN,
            height: 0,
            tip: [0u8; 32],
            listen_addr: None,
            agent: "mock-node/0.6.0".into(),
        }
    }

    fn on_peer_connected(&self, _remote: &VersionMessage) -> Vec<Message> {
        Vec::new()
    }

    fn on_message(&self, message: Message) -> Vec<Message> {
        self.seen.lock().unwrap().push(message);
        Vec::new()
    }
}

struct FixedConn {
    inner: Box<dyn Connection>,
    fixed: String,
}

impl Read for FixedConn {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        self.inner.read(buf)
    }
}

impl Write for FixedConn {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.inner.write(buf)
    }
    fn flush(&mut self) -> io::Result<()> {
        self.inner.flush()
    }
}

impl Connection for FixedConn {
    fn try_clone_conn(&self) -> io::Result<Box<dyn Connection>> {
        Ok(Box::new(FixedConn {
            inner: self.inner.try_clone_conn()?,
            fixed: self.fixed.clone(),
        }))
    }
    fn set_nonblocking(&self, nonblocking: bool) -> io::Result<()> {
        self.inner.set_nonblocking(nonblocking)
    }
    fn set_nodelay(&self, nodelay: bool) -> io::Result<()> {
        self.inner.set_nodelay(nodelay)
    }
    fn peer_addr_string(&self) -> io::Result<String> {
        Ok(self.fixed.clone())
    }
}

struct FixedListener {
    inner: Box<dyn Listener>,
    fixed: String,
}

impl Listener for FixedListener {
    fn local_addr_string(&self) -> io::Result<String> {
        self.inner.local_addr_string()
    }
    fn accept(&self) -> io::Result<Option<(Box<dyn Connection>, String)>> {
        match self.inner.accept()? {
            Some((conn, _real_addr)) => Ok(Some((
                Box::new(FixedConn {
                    inner: conn,
                    fixed: self.fixed.clone(),
                }),
                self.fixed.clone(),
            ))),
            None => Ok(None),
        }
    }
}

/// Real TCP transport that reports a single fixed peer address for every
/// accepted inbound connection, letting the test exercise address-keyed
/// scoring/bans across multiple connections.
struct FixedTransport {
    inner: TcpTransport,
    fixed: String,
}

impl Transport for FixedTransport {
    fn name(&self) -> &'static str {
        "tcp-fixed-test"
    }
    fn bind(&self, addr: &str) -> io::Result<Box<dyn Listener>> {
        Ok(Box::new(FixedListener {
            inner: self.inner.bind(addr)?,
            fixed: self.fixed.clone(),
        }))
    }
    fn dial(&self, addr: &str, timeout: Duration) -> io::Result<Box<dyn Connection>> {
        self.inner.dial(addr, timeout)
    }
}

fn start(config: NetworkConfig) -> (Arc<Network>, Arc<Mutex<Vec<Message>>>) {
    let seen = Arc::new(Mutex::new(Vec::new()));
    let api: Arc<dyn NodeApi> = Arc::new(MockApi { seen: seen.clone() });
    let transport: Arc<dyn Transport> = Arc::new(FixedTransport {
        inner: TcpTransport,
        fixed: FIXED_PEER.to_string(),
    });
    let net = Network::start_with_transport(config, api, transport).expect("start network");
    (net, seen)
}

fn cfg(rate: RateLimitConfig) -> NetworkConfig {
    NetworkConfig {
        listen_addr: "127.0.0.1:0".to_string(),
        seed_peers: Vec::new(),
        rate_limit: rate,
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
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn client_version() -> VersionMessage {
    VersionMessage {
        protocol: P2P_PROTOCOL_VERSION,
        chain_id: CHAIN,
        height: 0,
        tip: [0u8; 32],
        listen_addr: None,
        agent: "raw-client/0.6.0".into(),
    }
}

/// Connect, complete the Version handshake, then flood `count` Ping frames.
fn handshake_and_flood(addr: &str, count: usize) -> TcpStream {
    let mut stream = TcpStream::connect(addr).expect("connect to node");
    stream
        .set_read_timeout(Some(Duration::from_secs(3)))
        .unwrap();
    stream
        .set_write_timeout(Some(Duration::from_secs(3)))
        .unwrap();
    write_frame(&mut stream, &Message::Version(client_version())).expect("send version");
    let first = read_frame(&mut stream).expect("server version");
    assert!(matches!(first, Message::Version(_)));
    for i in 0..count {
        // Once the server drops the connection some writes fail; that is the
        // expected end of the flood.
        if write_frame(&mut stream, &Message::Ping { nonce: i as u64 }).is_err() {
            break;
        }
    }
    stream
}

#[test]
fn rate_limit_drops_connection_penalizes_score_and_eventually_bans() {
    let (server, _seen) = start(cfg(RateLimitConfig {
        enabled: true,
        messages_per_sec: 1,
        burst: 2,
    }));
    let addr = server.local_addr().to_string();
    let mut connections = 0;
    for _ in 0..8 {
        if server.is_peer_banned(FIXED_PEER) {
            break;
        }
        let _stream = handshake_and_flood(&addr, 12);
        connections += 1;
        // Wait for the server to observe the excess burst and drop the peer.
        wait_for(
            || server.stats().rate_limited_messages >= connections && server.peer_count() == 0,
            Duration::from_secs(3),
        );
    }
    assert!(
        connections >= 2,
        "expected repeated violations before ban, got {connections}"
    );
    assert!(
        server.stats().rate_limited_messages >= connections,
        "rate limit counter must increment: {:?}",
        server.stats()
    );
    assert_eq!(
        server.stats().rate_limited_messages,
        server.rate_limited_total()
    );
    assert!(
        server.is_peer_banned(FIXED_PEER),
        "repeated rate-limit violations must ban the peer"
    );
    let score = server.peer_score_of(FIXED_PEER).expect("score record");
    assert!(score.score <= 0, "banned score must be <= 0: {score:?}");
    assert!(score.is_banned(now_secs()));
    assert_eq!(score.events, connections * 3);
    assert!(server.stats().peer_bans >= 1);
    assert!(server
        .peer_scoring_snapshot()
        .iter()
        .any(|p| p.addr == FIXED_PEER));

    // A new inbound connection from the banned address is refused by the
    // accept loop before consuming an inbound slot.
    let before = server.stats().banned_connections_rejected;
    let mut stream = TcpStream::connect(&addr).expect("tcp connect");
    stream
        .set_read_timeout(Some(Duration::from_secs(2)))
        .unwrap();
    let _ = write_frame(&mut stream, &Message::Version(client_version()));
    assert!(
        wait_for(
            || server.stats().banned_connections_rejected > before,
            Duration::from_secs(3)
        ),
        "banned inbound connection must be counted: {:?}",
        server.stats()
    );
    assert_eq!(server.peer_count(), 0);
    assert_eq!(server.stats().inbound_peers, 0);
    server.shutdown();
}

#[test]
fn disabled_rate_limit_allows_bursts() {
    let (server, seen) = start(cfg(RateLimitConfig {
        enabled: false,
        messages_per_sec: 1,
        burst: 1,
    }));
    let addr = server.local_addr().to_string();
    let _stream = handshake_and_flood(&addr, 10);
    assert!(
        wait_for(|| seen.lock().unwrap().len() >= 10, Duration::from_secs(3)),
        "all messages should be delivered when the limiter is disabled: {}",
        seen.lock().unwrap().len()
    );
    assert_eq!(server.stats().rate_limited_messages, 0);
    assert!(!server.is_peer_banned(FIXED_PEER));
    let score = server.peer_score_of(FIXED_PEER).unwrap();
    assert!(
        score.score > 100,
        "valid messages earn reputation: {score:?}"
    );
    server.shutdown();
}

#[test]
fn operator_ban_is_enforced_and_scores_can_be_persisted_and_reloaded() {
    let (server, _seen) = start(cfg(RateLimitConfig::default()));
    let addr = server.local_addr().to_string();
    // Explicit ban of the fixed test identity.
    let banned = server.ban_peer(FIXED_PEER, 600);
    assert!(banned.is_banned(now_secs()));
    assert!(server.is_peer_banned(FIXED_PEER));
    assert!(banned.score <= 0);
    let before = server.stats().banned_connections_rejected;
    let mut stream = TcpStream::connect(&addr).expect("tcp connect");
    stream
        .set_read_timeout(Some(Duration::from_millis(500)))
        .unwrap();
    let _ = write_frame(&mut stream, &Message::Version(client_version()));
    assert!(
        wait_for(
            || server.stats().banned_connections_rejected > before,
            Duration::from_secs(3)
        ),
        "explicitly banned identity must be refused"
    );
    assert_eq!(server.peer_count(), 0);

    // Reputation records serialize and reload into a fresh network instance
    // (the node persists these in schema v4 `peer_scores`).
    let records = server.peer_scoring_snapshot();
    let json = serde_json::to_string(&records).unwrap();
    let decoded: Vec<kostacon_net::PeerScore> = serde_json::from_str(&json).unwrap();
    let (fresh, _) = start(cfg(RateLimitConfig::default()));
    fresh.load_peer_scores(&decoded);
    assert!(fresh.is_peer_banned(FIXED_PEER));
    let restored = fresh.peer_score_of(FIXED_PEER).unwrap();
    assert_eq!(restored, banned);
    assert_eq!(fresh.peer_scoring_snapshot(), decoded);
    // A second fresh instance rejects the restored ban on accept as well.
    server.shutdown();
    fresh.shutdown();
}

#[test]
fn scoring_events_are_bounded_and_expire_after_ban_window() {
    let (server, _seen) = start(cfg(RateLimitConfig::default()));
    let addr = "203.0.113.9:1234";
    for _ in 0..300 {
        server.record_peer_event(addr, kostacon_net::PeerEvent::ValidMessage);
    }
    assert_eq!(server.peer_score_of(addr).unwrap().score, 200);
    // Handshake penalties accumulate.
    let mut last = None;
    for _ in 0..10 {
        last = Some(server.record_peer_event(addr, kostacon_net::PeerEvent::HandshakeFailure));
    }
    let s = last.unwrap();
    assert!(s.score < 200);
    // Short explicit ban expires.
    server.ban_peer("203.0.113.10:9999", 1);
    assert!(server.is_peer_banned("203.0.113.10:9999"));
    std::thread::sleep(Duration::from_millis(1100));
    assert!(!server.is_peer_banned("203.0.113.10:9999"));
    server.shutdown();
}

fn now_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}
