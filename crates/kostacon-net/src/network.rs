//! P2P network (v0.3.0): pluggable transport (TCP default, Tor via local
//! SOCKS5 proxy behind the `tor` feature), handshake, peer registry,
//! headers-first sync support, epoch-based Dandelion++ relay with per-hop
//! fluffing, SPV proof serving hook and eclipse protections.
//!
//! The node supplies a [`NodeApi`] callback implementation; the network never
//! touches chain state directly. Onion addresses, when the transport supports
//! them, are handled by [`crate::transport`].
//!
//! ## Sync model (headers-first)
//! 1. Peers exchange `Version` (protocol, chain id, height, tip). A mismatched
//!    chain id or protocol version disconnects immediately.
//! 2. A node behind its peer requests `GetHeaders(from_height)` and receives up
//!    to `limit` headers. The node service validates continuity, PoW/PoUW and
//!    expected difficulty over the header chain *before* asking for bodies,
//!    then fetches the missing blocks (`GetBlocks` for an extension of its
//!    active tip, or `GetBlock` by hash for side branches/forks).
//! 3. Unknown parents are requested by hash (`GetBlock`); orphan blocks are
//!    queued by the node service until their parent connects.
//! 4. New blocks are announced/broadcast with `NewBlock`.
//!
//! ## Dandelion++ with epochs (v0.3.0)
//! * Every node rotates its stem epoch when `epoch_secs` (default 600 s) have
//!   elapsed or `epoch_blocks` (default 300) blocks were observed since the
//!   previous rotation (the node calls [`Network::note_block_height`] whenever
//!   its active tip advances). At rotation a fresh stem peer set is drawn from
//!   the current outbound peers with a per-process random salt.
//! * Origin: a local transaction is fluffed immediately with probability
//!   `fluff_probability_percent` (default 10%); otherwise it is sent as
//!   `StemTx { tx, hops: 0 }` to one peer from the epoch stem set (selected
//!   deterministically from the txid and epoch).
//! * Stem: the node service examines each hop. With per-hop probability
//!   `per_hop_fluff_probability_percent` (p_fluff, default 10% = 0.1) or when
//!   `hops >= stem_hops` or no other stem peer exists, the transaction is
//!   fluffed (`FluffTx` broadcast). Otherwise it is forwarded to another peer
//!   from the epoch stem set, excluding the peer it came from.
//! * Fluff: ordinary diffusion; nodes relay each fluffed txid once.
//!
//! ## Privacy-preserving logging
//! The network emits only rate-limited aggregate summaries (peer counts,
//! epoch, stem/fluff counters, rejection counts). Peer addresses, IPs and txids
//! are never written to logs.
//!
//! ## Eclipse protections
//! * `max_outbound` / `max_inbound` connection caps;
//! * `max_outbound_per_ip`: outbound slots per remote IP address, so one host
//!   cannot fill the entire outbound peer table (`.onion` peers are distinct
//!   identities and are deduplicated by full address);
//! * configured `seed_peers` are anchor peers retried forever (may be
//!   `.onion:port` when the Tor transport is active), while discovered peers
//!   are kept in a bounded candidate pool that is only used for extra outbound
//!   slots;
//! * peer addresses are only ever dialled after they pass the same per-IP and
//!   outbound socket limits (no unsolicited inbound slot guarantees).

use crate::protocol::{encode_frame, FrameReader, Message, VersionMessage};
use crate::scoring::{PeerEvent, PeerScore, PeerScoring, TokenBucket};
use crate::transport::{
    is_onion_host, is_valid_peer_addr, split_host_port, TcpTransport, Transport, TransportChoice,
};
use kostacon_core::params::P2P_PROTOCOL_VERSION;
use kostacon_core::types::Transaction;
use rand::Rng;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::io;
use std::net::{IpAddr, SocketAddr, ToSocketAddrs};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

/// Maximum number of discovered (gossiped) peer candidates kept in memory.
pub const MAX_DISCOVERED_PEERS: usize = 64;

/// Dandelion++ relay configuration (v0.3.0: epochs + per-hop p_fluff).
#[derive(Clone, Debug)]
pub struct DandelionConfig {
    /// Master switch. Even when disabled, `StemTx`/`FluffTx` messages are
    /// understood on the wire; transactions are simply fluffed immediately.
    pub enabled: bool,
    /// Maximum number of stem hops before a transaction is fluffed.
    pub stem_hops: u8,
    /// Probability (0..=100) that a locally originated transaction skips the
    /// stem phase and is fluffed immediately.
    pub fluff_probability_percent: u8,
    /// Per-hop fluff probability `p_fluff` (0..=100). Default 10 = 0.1.
    pub per_hop_fluff_probability_percent: u8,
    /// Maximum length of a Dandelion++ epoch in seconds (default 600 = 10 min).
    pub epoch_secs: u64,
    /// Maximum number of observed blocks in a Dandelion++ epoch (default 300).
    /// A value of 0 disables height-based rotation.
    pub epoch_blocks: u64,
}

impl Default for DandelionConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            stem_hops: 4,
            fluff_probability_percent: 10,
            per_hop_fluff_probability_percent: 10,
            epoch_secs: 600,
            epoch_blocks: 300,
        }
    }
}

/// Per-connection P2P rate limiting configuration (v0.6.0).
#[derive(Clone, Debug, PartialEq)]
pub struct RateLimitConfig {
    /// Master switch (enabled by default).
    pub enabled: bool,
    /// Sustained messages per second allowed per connection.
    pub messages_per_sec: u32,
    /// Maximum burst of messages allowed before throttling.
    pub burst: u32,
}

impl Default for RateLimitConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            messages_per_sec: 200,
            burst: 400,
        }
    }
}

/// Network configuration. `listen_addr` and `seed_peers` keep their v0.1.0
/// meanings; the remaining fields have safe defaults (use `..Default::default()`
/// when constructing). Setting `listen_addr` to `127.0.0.1:0` picks an ephemeral
/// port, useful for tests.
#[derive(Clone, Debug)]
pub struct NetworkConfig {
    pub listen_addr: String,
    pub seed_peers: Vec<String>,
    /// Maximum number of outbound connections maintained simultaneously.
    pub max_outbound: usize,
    /// Maximum number of accepted inbound connections.
    pub max_inbound: usize,
    /// Maximum outbound connections to one remote IP address.
    pub max_outbound_per_ip: usize,
    pub dandelion: DandelionConfig,
    /// `Tcp` (default) or `Tor { proxy_addr }` (requires the `tor` feature).
    pub transport: TransportChoice,
    /// Per-connection token-bucket rate limit (v0.6.0).
    pub rate_limit: RateLimitConfig,
}

impl Default for NetworkConfig {
    fn default() -> Self {
        Self {
            listen_addr: "127.0.0.1:18080".into(),
            seed_peers: Vec::new(),
            max_outbound: 8,
            max_inbound: 64,
            max_outbound_per_ip: 4,
            dandelion: DandelionConfig::default(),
            transport: TransportChoice::Tcp,
            rate_limit: RateLimitConfig::default(),
        }
    }
}

/// Snapshot of network-layer counters for diagnostics/metrics.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct NetworkStats {
    pub outbound_peers: usize,
    pub inbound_peers: usize,
    pub outbound_rejected_limit: u64,
    pub outbound_rejected_per_ip: u64,
    pub inbound_rejected_limit: u64,
    pub discovered_peers: u64,
    pub stem_sent: u64,
    pub fluff_sent: u64,
    pub dandelion_enabled: bool,
    pub max_outbound: usize,
    pub max_inbound: usize,
    pub max_outbound_per_ip: usize,
    pub stem_hops: u8,
    /// Active transport name (`"tcp"` or `"tor"`).
    pub transport: String,
    /// Current Dandelion++ epoch number.
    pub dandelion_epoch: u64,
    /// Total number of epoch rotations performed by this node.
    pub epoch_rotations: u64,
    /// Configured epoch length in seconds.
    pub epoch_secs: u64,
    /// Configured epoch length in blocks.
    pub epoch_blocks: u64,
    /// Per-hop fluff probability (percent).
    pub per_hop_fluff_probability_percent: u8,
    /// Times a stem transaction was fluffed at an intermediate hop.
    pub hop_fluffs: u64,
    /// Handshake failures observed by this node (aggregate counter).
    pub handshake_failures: u64,
    /// Messages rejected by the per-connection rate limiter (v0.6.0).
    pub rate_limited_messages: u64,
    /// Total peer bans issued by the reputation table (v0.6.0).
    pub peer_bans: u64,
    /// Inbound connections refused because the remote address was banned.
    pub banned_connections_rejected: u64,
}

/// Callback interface implemented by the node service.
pub trait NodeApi: Send + Sync {
    /// Local handshake version. `listen_addr` inside should be set by the node.
    fn local_version(&self) -> VersionMessage;

    /// Called after a peer's `Version` was accepted. Return messages to send
    /// immediately to that peer (typically `GetHeaders` / `GetPeers`).
    fn on_peer_connected(&self, remote: &VersionMessage) -> Vec<Message>;

    /// Called for every message received after the handshake when the peer id
    /// is not needed. Return messages to send back to the same peer.
    fn on_message(&self, message: Message) -> Vec<Message>;

    /// Peer-aware message callback. `peer_id` can be passed to
    /// [`Network::send_to`], [`Network::pick_stem_forward`] and
    /// [`Network::broadcast_except`] for Dandelion++ stem forwarding. The
    /// default delegates to [`NodeApi::on_message`], so simple implementations
    /// remain source-compatible.
    fn on_peer_message(&self, _peer_id: u64, message: Message) -> Vec<Message> {
        self.on_message(message)
    }

    fn on_peer_disconnected(&self) {}
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PeerInfo {
    pub id: u64,
    pub addr: String,
    pub listen_addr: Option<String>,
    pub height: u64,
    pub tip: String,
    pub outbound: bool,
}

struct PeerHandle {
    id: u64,
    addr: String,
    listen_addr: Option<String>,
    height: AtomicU64,
    tip: Mutex<[u8; 32]>,
    outbound: bool,
    writer: Mutex<Box<dyn crate::transport::Connection>>,
}

impl PeerHandle {
    fn send(&self, msg: &Message) -> bool {
        let Ok(mut w) = self.writer.lock() else {
            return false;
        };
        let conn: &mut dyn crate::transport::Connection = &mut **w;
        write_frame_nb(conn, msg, Instant::now() + WRITE_TIMEOUT).is_ok()
    }

    fn info(&self) -> PeerInfo {
        PeerInfo {
            id: self.id,
            addr: self.addr.clone(),
            listen_addr: self.listen_addr.clone(),
            height: self.height.load(Ordering::Relaxed),
            tip: hex32(&self.tip.lock().map(|t| *t).unwrap_or([0u8; 32])),
            outbound: self.outbound,
        }
    }
}

/// Releases a connection slot reservation when a connection thread exits
/// (handshake failure, rejection, disconnect or normal shutdown).
struct ConnGuard {
    net: Arc<Network>,
    outbound: bool,
    reserved_addr: Option<String>,
}

impl Drop for ConnGuard {
    fn drop(&mut self) {
        match &self.reserved_addr {
            Some(addr) => {
                if let Ok(mut pending) = self.net.pending_outbound.lock() {
                    if let Some(pos) = pending.iter().position(|a| a == addr) {
                        pending.remove(pos);
                    }
                }
            }
            None => {
                // Every inbound ConnGuard was preceded by exactly one
                // `fetch_add` on the accept path, so plain `fetch_sub` is safe.
                self.net.pending_inbound.fetch_sub(1, Ordering::SeqCst);
            }
        }
        let _ = self.outbound;
    }
}

fn hex32(bytes: &[u8; 32]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut s = String::with_capacity(64);
    for b in bytes {
        s.push(HEX[(b >> 4) as usize] as char);
        s.push(HEX[(b & 0x0f) as usize] as char);
    }
    s
}

/// Resolve `addr` to the first IP address, if possible. `.onion` hosts have no
/// IP identity (returns `None`).
fn ip_of(addr: &str) -> Option<IpAddr> {
    if let Some((host, _)) = split_host_port(addr) {
        if is_onion_host(&host) {
            return None;
        }
    }
    if let Ok(sa) = addr.parse::<SocketAddr>() {
        return Some(sa.ip());
    }
    addr.to_socket_addrs().ok()?.next().map(|sa| sa.ip())
}

fn splitmix64(mut x: u64) -> u64 {
    x = x.wrapping_add(0x9E37_79B9_7F4A_7C15);
    let mut z = x;
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

fn shuffle_ids(ids: &mut [u64], seed: u64) {
    let mut s = seed;
    for i in (1..ids.len()).rev() {
        s = splitmix64(s);
        let j = (s % (i as u64 + 1)) as usize;
        ids.swap(i, j);
    }
}

/// Mutable Dandelion++ epoch state, guarded by a mutex on `Network`.
struct EpochState {
    epoch: u64,
    started: Instant,
    anchor_height: u64,
    /// Outbound peer ids selected for this epoch, in preference order.
    stem_peers: Vec<u64>,
    /// Per-process random salt so epoch peer selection is unpredictable.
    salt: u64,
}

pub struct Network {
    handler: Arc<dyn NodeApi>,
    transport: Arc<dyn Transport>,
    local_addr: SocketAddr,
    seed_peers: Vec<String>,
    discovered: Mutex<Vec<String>>,
    max_outbound: usize,
    max_inbound: usize,
    max_outbound_per_ip: usize,
    dandelion: DandelionConfig,
    epoch: Mutex<EpochState>,
    blocks_observed: AtomicU64,
    peers: Mutex<HashMap<u64, Arc<PeerHandle>>>,
    /// Outbound dials whose transport connection is open but whose handshake
    /// has not completed yet. They consume a slot (and a per-IP slot)
    /// immediately so a single dial pass cannot exceed the limits.
    pending_outbound: Mutex<Vec<String>>,
    /// Accepted inbound connections still in the handshake phase. They count
    /// against `max_inbound` from the moment they are accepted.
    pending_inbound: AtomicU64,
    next_id: AtomicU64,
    shutdown: Arc<AtomicBool>,
    listener_thread: Mutex<Option<JoinHandle<()>>>,
    connector_thread: Mutex<Option<JoinHandle<()>>>,
    outbound_rejected_limit: AtomicU64,
    outbound_rejected_per_ip: AtomicU64,
    inbound_rejected_limit: AtomicU64,
    discovered_peers_total: AtomicU64,
    stem_sent: AtomicU64,
    fluff_sent: AtomicU64,
    epoch_rotations: AtomicU64,
    hop_fluffs: AtomicU64,
    handshake_failures: AtomicU64,
    /// Per-address reputation table (v0.6.0 peer scoring).
    scoring: Mutex<PeerScoring>,
    rate_limit: RateLimitConfig,
    rate_limited_total: AtomicU64,
    banned_rejected: AtomicU64,
}

impl Network {
    /// Start a network with the transport selected by `config.transport`.
    pub fn start(config: NetworkConfig, handler: Arc<dyn NodeApi>) -> Result<Arc<Network>, String> {
        let transport = build_transport(&config.transport)?;
        Self::start_with_transport(config, handler, transport)
    }

    /// Start a network with an explicit [`Transport`] (used by tests with mock
    /// proxies or custom transports). `config.transport` is ignored here; the
    /// supplied transport determines `name()` and `.onion` support.
    pub fn start_with_transport(
        config: NetworkConfig,
        handler: Arc<dyn NodeApi>,
        transport: Arc<dyn Transport>,
    ) -> Result<Arc<Network>, String> {
        let listener = transport
            .bind(&config.listen_addr)
            .map_err(|e| format!("bind P2P {}: {e}", config.listen_addr))?;
        let local_addr: SocketAddr = listener
            .local_addr_string()
            .map_err(|e| e.to_string())?
            .parse()
            .map_err(|e| format!("transport returned a non-TCP listen address: {e}"))?;
        let net = Arc::new(Network {
            handler,
            transport,
            local_addr,
            seed_peers: config.seed_peers,
            discovered: Mutex::new(Vec::new()),
            max_outbound: config.max_outbound,
            max_inbound: config.max_inbound,
            max_outbound_per_ip: config.max_outbound_per_ip.max(1),
            dandelion: config.dandelion,
            epoch: Mutex::new(EpochState {
                epoch: 0,
                started: Instant::now(),
                anchor_height: 0,
                stem_peers: Vec::new(),
                salt: rand::thread_rng().gen::<u64>(),
            }),
            blocks_observed: AtomicU64::new(0),
            peers: Mutex::new(HashMap::new()),
            pending_outbound: Mutex::new(Vec::new()),
            pending_inbound: AtomicU64::new(0),
            next_id: AtomicU64::new(1),
            shutdown: Arc::new(AtomicBool::new(false)),
            listener_thread: Mutex::new(None),
            connector_thread: Mutex::new(None),
            outbound_rejected_limit: AtomicU64::new(0),
            outbound_rejected_per_ip: AtomicU64::new(0),
            inbound_rejected_limit: AtomicU64::new(0),
            discovered_peers_total: AtomicU64::new(0),
            stem_sent: AtomicU64::new(0),
            fluff_sent: AtomicU64::new(0),
            epoch_rotations: AtomicU64::new(0),
            hop_fluffs: AtomicU64::new(0),
            handshake_failures: AtomicU64::new(0),
            scoring: Mutex::new(PeerScoring::new()),
            rate_limit: config.rate_limit,
            rate_limited_total: AtomicU64::new(0),
            banned_rejected: AtomicU64::new(0),
        });

        // Accept loop.
        {
            let net_acc = net.clone();
            let shutdown = net.shutdown.clone();
            let handle = thread::spawn(move || {
                loop {
                    if shutdown.load(Ordering::SeqCst) {
                        break;
                    }
                    match listener.accept() {
                        Ok(Some((conn, peer_addr))) => {
                            // v0.6.0: refuse connections from banned addresses
                            // before consuming an inbound slot.
                            if net_acc.is_peer_banned(&peer_addr) {
                                net_acc.banned_rejected.fetch_add(1, Ordering::Relaxed);
                                drop(conn);
                                continue;
                            }
                            let inbound = net_acc
                                .peers
                                .lock()
                                .map(|p| p.values().filter(|h| !h.outbound).count())
                                .unwrap_or(0)
                                .saturating_add(
                                    net_acc.pending_inbound.load(Ordering::SeqCst) as usize
                                );
                            if inbound >= net_acc.max_inbound {
                                net_acc
                                    .inbound_rejected_limit
                                    .fetch_add(1, Ordering::Relaxed);
                                drop(conn);
                                continue;
                            }
                            // Reserve the slot before the handshake starts; the
                            // connection thread releases it via `ConnGuard`.
                            net_acc.pending_inbound.fetch_add(1, Ordering::SeqCst);
                            net_acc.spawn_connection(conn, peer_addr, false);
                        }
                        Ok(None) => {
                            thread::sleep(Duration::from_millis(10));
                        }
                        Err(_) => break,
                    }
                }
            });
            *net.listener_thread.lock().unwrap() = Some(handle);
        }

        // Connector / periodic peer maintenance loop. Always runs so discovered
        // peers received via `GetPeers`/`Peers` can be dialled even when no
        // seeds were configured, and rotates Dandelion++ epochs.
        {
            let net_conn = net.clone();
            let shutdown = net.shutdown.clone();
            let handle = thread::spawn(move || {
                let mut last_summary = Instant::now();
                while !shutdown.load(Ordering::SeqCst) {
                    net_conn.dial_candidates();
                    net_conn.rotate_if_needed(net_conn.blocks_observed.load(Ordering::Relaxed));
                    if last_summary.elapsed() >= SUMMARY_INTERVAL {
                        last_summary = Instant::now();
                        net_conn.log_aggregate_summary();
                    }
                    // Short sleeps keep shutdown responsive.
                    let started = Instant::now();
                    while started.elapsed() < Duration::from_millis(200) {
                        if shutdown.load(Ordering::SeqCst) {
                            break;
                        }
                        thread::sleep(Duration::from_millis(20));
                    }
                }
            });
            *net.connector_thread.lock().unwrap() = Some(handle);
        }

        Ok(net)
    }

    /// One aggregated P2P summary line; never includes addresses or txids.
    fn log_aggregate_summary(&self) {
        let stats = self.stats();
        eprintln!(
            "[p2p] summary transport={} peers={} outbound={} inbound={} epoch={} stem_sent={} fluff_sent={} hop_fluffs={} rejects={} handshake_failures={}",
            stats.transport,
            stats.outbound_peers + stats.inbound_peers,
            stats.outbound_peers,
            stats.inbound_peers,
            stats.dandelion_epoch,
            stats.stem_sent,
            stats.fluff_sent,
            stats.hop_fluffs,
            stats.outbound_rejected_limit
                + stats.outbound_rejected_per_ip
                + stats.inbound_rejected_limit,
            stats.handshake_failures
        );
    }

    /// Try to fill free outbound slots from anchor seeds first, then discovered
    /// peers, respecting the global outbound cap and the per-IP cap.
    fn dial_candidates(self: &Arc<Self>) {
        let mut candidates: Vec<String> = self.seed_peers.clone();
        if let Ok(extra) = self.discovered.lock() {
            candidates.extend(extra.iter().cloned());
        }
        for cand in candidates {
            if self.shutdown.load(Ordering::SeqCst) {
                break;
            }
            // Count established outbound peers AND in-flight outbound dials
            // (reserved in `pending_outbound`) so one dial pass can never
            // exceed the global or per-IP outbound caps.
            let (outbound_count, already, same_ip) = {
                let Ok(peers) = self.peers.lock() else {
                    return;
                };
                let Ok(pending) = self.pending_outbound.lock() else {
                    return;
                };
                let outbound: Vec<&Arc<PeerHandle>> =
                    peers.values().filter(|p| p.outbound).collect();
                let already =
                    outbound.iter().any(|p| p.addr == cand) || pending.iter().any(|p| p == &cand);
                let cand_ip = ip_of(&cand);
                let same_ip = match cand_ip {
                    Some(ip) => {
                        outbound
                            .iter()
                            .filter(|p| ip_of(&p.addr) == Some(ip))
                            .count()
                            + pending.iter().filter(|p| ip_of(p) == Some(ip)).count()
                    }
                    // `.onion` peers are distinct identities and are deduplicated
                    // by full address in `already`; the per-IP cap does not apply.
                    None => 0,
                };
                (outbound.len() + pending.len(), already, same_ip)
            };
            if already {
                continue;
            }
            if outbound_count >= self.max_outbound {
                self.outbound_rejected_limit.fetch_add(1, Ordering::Relaxed);
                break;
            }
            if same_ip >= self.max_outbound_per_ip {
                self.outbound_rejected_per_ip
                    .fetch_add(1, Ordering::Relaxed);
                continue;
            }
            if let Ok(stream) = self.transport.dial(&cand, Duration::from_millis(800)) {
                // Reserve the slot before the handshake thread starts.
                if let Ok(mut pending) = self.pending_outbound.lock() {
                    pending.push(cand.clone());
                }
                self.spawn_connection(stream, cand, true);
            }
        }
    }

    pub fn local_addr(&self) -> SocketAddr {
        self.local_addr
    }

    pub fn transport_name(&self) -> &'static str {
        self.transport.name()
    }

    pub fn transport(&self) -> Arc<dyn Transport> {
        self.transport.clone()
    }

    pub fn shutdown(&self) {
        self.shutdown.store(true, Ordering::SeqCst);
    }

    fn spawn_connection(
        self: &Arc<Self>,
        conn: Box<dyn crate::transport::Connection>,
        remote_hint: String,
        outbound: bool,
    ) {
        let _ = conn.set_nodelay(true);
        let Ok(write_stream) = conn.try_clone_conn() else {
            // Release the slot reservation that was made before spawning.
            if outbound {
                if let Ok(mut pending) = self.pending_outbound.lock() {
                    if let Some(pos) = pending.iter().position(|a| a == &remote_hint) {
                        pending.remove(pos);
                    }
                }
            } else {
                self.pending_inbound.fetch_sub(1, Ordering::SeqCst);
            }
            return;
        };
        let net = self.clone();
        thread::spawn(move || {
            net.handle_connection(conn, write_stream, remote_hint, outbound);
        });
    }

    fn handle_connection(
        self: Arc<Self>,
        mut reader: Box<dyn crate::transport::Connection>,
        write_stream: Box<dyn crate::transport::Connection>,
        remote_hint: String,
        outbound: bool,
    ) {
        // Reads are non-blocking and assembled incrementally by `FrameReader`,
        // so a slow peer or an OS read timeout can never desynchronize a frame.
        // Non-blocking mode is a property shared with the writer, so every
        // write also goes through a deadline retry loop.
        // Releases the reservation made at accept/dial time on every exit path.
        let _conn_guard = ConnGuard {
            net: self.clone(),
            outbound,
            reserved_addr: if outbound {
                Some(remote_hint.clone())
            } else {
                None
            },
        };
        let _ = reader.set_nonblocking(true);
        let _ = reader.set_nodelay(true);
        let mut writer = write_stream;
        let _ = writer.set_nodelay(true);

        // Handshake: both sides send Version first, then read the peer's Version.
        let local_version = self.handler.local_version();
        if write_frame_nb(
            &mut *writer,
            &Message::Version(local_version.clone()),
            Instant::now() + WRITE_TIMEOUT,
        )
        .is_err()
        {
            self.handshake_failures.fetch_add(1, Ordering::Relaxed);
            self.record_peer_event(&remote_hint, PeerEvent::HandshakeFailure);
            return;
        }
        let mut frames = FrameReader::new();
        let remote_version = match pump_frame(
            &mut *reader,
            &mut frames,
            Instant::now() + HANDSHAKE_TIMEOUT,
            &self.shutdown,
        ) {
            Ok(Some(Message::Version(v))) => v,
            Ok(Some(_)) => {
                self.handshake_failures.fetch_add(1, Ordering::Relaxed);
                self.record_peer_event(&remote_hint, PeerEvent::HandshakeFailure);
                return;
            }
            Ok(None) => return,
            Err(_) => {
                self.handshake_failures.fetch_add(1, Ordering::Relaxed);
                self.record_peer_event(&remote_hint, PeerEvent::HandshakeFailure);
                return;
            }
        };
        if remote_version.protocol != P2P_PROTOCOL_VERSION
            || remote_version.chain_id != local_version.chain_id
        {
            self.handshake_failures.fetch_add(1, Ordering::Relaxed);
            self.record_peer_event(&remote_hint, PeerEvent::HandshakeFailure);
            return;
        }

        // Self-connection guard: an inbound peer whose advertised listen
        // address is our own listen address is ourselves.
        if !outbound {
            if let Some(la) = &remote_version.listen_addr {
                if la == &self.local_addr.to_string() {
                    return;
                }
            }
        }

        let addr = if outbound {
            remote_hint.clone()
        } else {
            reader
                .peer_addr_string()
                .unwrap_or_else(|_| remote_hint.clone())
        };
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let peer = Arc::new(PeerHandle {
            id,
            addr,
            listen_addr: remote_version.listen_addr.clone(),
            height: AtomicU64::new(remote_version.height),
            tip: Mutex::new(remote_version.tip),
            outbound,
            writer: Mutex::new(writer),
        });
        self.peers.lock().unwrap().insert(id, peer.clone());

        for reply in self.handler.on_peer_connected(&remote_version) {
            if !peer.send(&reply) {
                break;
            }
        }

        // v0.6.0 per-connection rate limiter and reputation rewards.
        let mut bucket = if self.rate_limit.enabled {
            Some(TokenBucket::new(
                self.rate_limit.burst,
                self.rate_limit.messages_per_sec as f64,
            ))
        } else {
            None
        };
        loop {
            if self.shutdown.load(Ordering::SeqCst) {
                break;
            }
            let msg = match pump_frame(
                &mut *reader,
                &mut frames,
                Instant::now() + POLL_INTERVAL,
                &self.shutdown,
            ) {
                Ok(Some(msg)) => msg,
                Ok(None) => continue,
                Err(_) => break,
            };
            if let Some(b) = bucket.as_mut() {
                if !b.try_acquire() {
                    self.rate_limited_total.fetch_add(1, Ordering::Relaxed);
                    self.record_peer_event(&peer.addr, PeerEvent::RateLimited);
                    break;
                }
            }
            self.record_peer_event(&peer.addr, PeerEvent::ValidMessage);
            let replies = self.handler.on_peer_message(id, msg);
            let mut failed = false;
            for reply in replies {
                if !peer.send(&reply) {
                    failed = true;
                    break;
                }
            }
            if failed {
                break;
            }
        }

        self.peers.lock().unwrap().remove(&id);
        self.handler.on_peer_disconnected();
    }

    /// Send `msg` to one specific connected peer.
    pub fn send_to(&self, peer_id: u64, msg: &Message) -> bool {
        let peer = self
            .peers
            .lock()
            .ok()
            .and_then(|p| p.get(&peer_id).cloned());
        match peer {
            Some(p) => p.send(msg),
            None => false,
        }
    }

    /// Flood a message to every connected peer.
    pub fn broadcast(&self, msg: &Message) {
        self.broadcast_inner(None, msg);
    }

    /// Flood a message to every connected peer except `except`.
    pub fn broadcast_except(&self, except: Option<u64>, msg: &Message) {
        self.broadcast_inner(except, msg);
    }

    fn broadcast_inner(&self, except: Option<u64>, msg: &Message) {
        let peers: Vec<Arc<PeerHandle>> = self
            .peers
            .lock()
            .map(|p| p.values().cloned().collect())
            .unwrap_or_default();
        for peer in peers {
            if Some(peer.id) == except {
                continue;
            }
            let _ = peer.send(msg);
        }
    }

    // ------------------------------------------------------------------
    // Dandelion++ epochs
    // ------------------------------------------------------------------

    fn rotate_epoch_locked(&self, st: &mut EpochState, height: u64) {
        st.epoch = st.epoch.wrapping_add(1);
        st.started = Instant::now();
        st.anchor_height = height;
        let mut ids = self.outbound_peer_ids();
        shuffle_ids(
            &mut ids,
            st.salt ^ st.epoch.wrapping_mul(0x9E37_79B9_7F4A_7C15),
        );
        st.stem_peers = ids;
        let epoch = st.epoch;
        let stem_peers = st.stem_peers.len();
        self.epoch_rotations.fetch_add(1, Ordering::Relaxed);
        eprintln!(
            "[dandelion] epoch rotated epoch={epoch} stem_peers={stem_peers} anchor_height={height}"
        );
    }

    /// Rotate the Dandelion++ epoch when `epoch_secs` elapsed or `epoch_blocks`
    /// new blocks were observed since the last rotation.
    pub fn rotate_if_needed(&self, height: u64) {
        if !self.dandelion.enabled {
            return;
        }
        let Ok(mut st) = self.epoch.lock() else {
            return;
        };
        let by_time = self.dandelion.epoch_secs > 0
            && st.started.elapsed() >= Duration::from_secs(self.dandelion.epoch_secs);
        let by_blocks = self.dandelion.epoch_blocks > 0
            && height >= st.anchor_height.saturating_add(self.dandelion.epoch_blocks);
        if by_time || by_blocks {
            self.rotate_epoch_locked(&mut st, height);
        }
    }

    /// Record the node's current active height; triggers block-based epoch
    /// rotation when the configured number of blocks has been observed.
    pub fn note_block_height(&self, height: u64) {
        let mut cur = self.blocks_observed.load(Ordering::Relaxed);
        while height > cur {
            match self.blocks_observed.compare_exchange_weak(
                cur,
                height,
                Ordering::SeqCst,
                Ordering::Relaxed,
            ) {
                Ok(_) => break,
                Err(actual) => cur = actual,
            }
        }
        self.rotate_if_needed(height);
    }

    /// Immediately rotate the Dandelion++ epoch (operator tooling and tests).
    pub fn force_epoch_rotation(&self, height: u64) {
        if let Ok(mut st) = self.epoch.lock() {
            self.rotate_epoch_locked(&mut st, height);
        }
    }

    /// Current Dandelion++ epoch number.
    pub fn current_epoch(&self) -> u64 {
        self.epoch.lock().map(|s| s.epoch).unwrap_or(0)
    }

    /// Outbound peer ids captured for the current epoch (empty until the first
    /// rotation or first originated stem transaction).
    pub fn epoch_stem_peers(&self) -> Vec<u64> {
        self.epoch
            .lock()
            .map(|s| s.stem_peers.clone())
            .unwrap_or_default()
    }

    fn peer_is_outbound(&self, id: u64) -> bool {
        self.peers
            .lock()
            .ok()
            .and_then(|p| p.get(&id).map(|h| h.outbound))
            .unwrap_or(false)
    }

    /// Pick the stem peer for `txid` from the current epoch's stem set.
    /// `except` excludes the peer a stem transaction arrived from. Returns
    /// `None` when no outbound peer is available (the caller fluffs).
    pub fn pick_stem_forward(&self, txid: &[u8; 32], except: Option<u64>) -> Option<u64> {
        let (epoch, stem_peers) = match self.epoch.lock() {
            Ok(st) => (st.epoch, st.stem_peers.clone()),
            Err(_) => return None,
        };
        let mut cands: Vec<u64> = stem_peers
            .into_iter()
            .filter(|id| Some(*id) != except && self.peer_is_outbound(*id))
            .collect();
        if cands.is_empty() {
            // Peers connected after the epoch snapshot: extend the epoch stem
            // set from current outbound peers without advancing the epoch.
            let mut ids: Vec<u64> = self
                .outbound_peer_ids()
                .into_iter()
                .filter(|id| Some(*id) != except)
                .collect();
            if ids.is_empty() {
                return None;
            }
            if let Ok(mut st) = self.epoch.lock() {
                if st.stem_peers.is_empty() {
                    shuffle_ids(
                        &mut ids,
                        st.salt ^ st.epoch.wrapping_mul(0x9E37_79B9_7F4A_7C15),
                    );
                    st.stem_peers = ids.clone();
                }
            }
            cands = ids;
        }
        let h = u64::from_le_bytes(txid[0..8].try_into().unwrap_or([0u8; 8]))
            ^ splitmix64(epoch ^ 0xD1A0_DE11_5EED);
        Some(cands[(h % cands.len() as u64) as usize])
    }

    /// Per-hop fluff decision: returns true with probability
    /// `per_hop_fluff_probability_percent / 100` (p_fluff = 0.1 by default).
    pub fn should_fluff_at_hop(&self) -> bool {
        let pct = self.dandelion.per_hop_fluff_probability_percent as u32;
        if pct == 0 {
            return false;
        }
        let fluff = if pct >= 100 {
            true
        } else {
            rand::thread_rng().gen_range(0..100) < pct
        };
        if fluff {
            self.hop_fluffs.fetch_add(1, Ordering::Relaxed);
        }
        fluff
    }

    /// Relay a locally originated transaction using Dandelion++.
    /// Returns `true` when the transaction was fluffed immediately (sent to
    /// all peers), `false` when it entered the stem phase.
    #[allow(clippy::collapsible_match)] // the match guard keeps send/broadcast fallback explicit
    pub fn relay_transaction(&self, tx: &Transaction, local_origin: bool) -> bool {
        let txid = tx.txid();
        let outbound = self.outbound_peer_ids();
        let origin_fluff = if local_origin {
            self.dandelion.fluff_probability_percent as u32
        } else {
            self.dandelion.per_hop_fluff_probability_percent as u32
        };
        let fluff_now = !self.dandelion.enabled
            || outbound.is_empty()
            || (origin_fluff > 0
                && (origin_fluff >= 100 || rand::thread_rng().gen_range(0u32..100) < origin_fluff));
        if fluff_now {
            self.fluff_sent.fetch_add(1, Ordering::Relaxed);
            self.broadcast(&Message::FluffTx { tx: tx.clone() });
            return true;
        }
        self.rotate_if_needed(self.blocks_observed.load(Ordering::Relaxed));
        match self.pick_stem_forward(&txid, None) {
            Some(id) => {
                if self.send_to(
                    id,
                    &Message::StemTx {
                        tx: tx.clone(),
                        hops: 0,
                    },
                ) {
                    self.stem_sent.fetch_add(1, Ordering::Relaxed);
                    false
                } else {
                    self.fluff_sent.fetch_add(1, Ordering::Relaxed);
                    self.broadcast(&Message::FluffTx { tx: tx.clone() });
                    true
                }
            }
            None => {
                self.fluff_sent.fetch_add(1, Ordering::Relaxed);
                self.broadcast(&Message::FluffTx { tx: tx.clone() });
                true
            }
        }
    }

    /// Record that this node fluffed a transaction (for diagnostics).
    pub fn note_fluff_broadcast(&self) {
        self.fluff_sent.fetch_add(1, Ordering::Relaxed);
    }

    /// Record that this node forwarded a stem transaction (for diagnostics).
    pub fn note_stem_forwarded(&self) {
        self.stem_sent.fetch_add(1, Ordering::Relaxed);
    }

    pub fn outbound_peer_ids(&self) -> Vec<u64> {
        self.peers
            .lock()
            .map(|p| {
                let mut ids: Vec<u64> = p.values().filter(|h| h.outbound).map(|h| h.id).collect();
                ids.sort_unstable();
                ids
            })
            .unwrap_or_default()
    }

    /// Pick a random outbound peer, excluding `except`.
    pub fn pick_outbound_except(&self, except: u64) -> Option<u64> {
        let ids: Vec<u64> = self
            .outbound_peer_ids()
            .into_iter()
            .filter(|id| *id != except)
            .collect();
        if ids.is_empty() {
            return None;
        }
        Some(ids[rand::thread_rng().gen_range(0..ids.len())])
    }

    /// Add gossip-discovered peer candidates (bounded, deduplicated). `.onion`
    /// addresses are accepted only when the active transport supports them.
    /// Returns how many were newly added.
    pub fn add_peer_candidates(&self, addrs: Vec<String>) -> usize {
        let allow_onion = self.transport.supports_onion();
        let Ok(mut disc) = self.discovered.lock() else {
            return 0;
        };
        let mut added = 0usize;
        for raw in addrs {
            let addr = raw.trim().to_string();
            if addr.is_empty() || addr.len() > 128 {
                continue;
            }
            if self.seed_peers.iter().any(|s| s == &addr) || disc.iter().any(|s| s == &addr) {
                continue;
            }
            if disc.len() >= MAX_DISCOVERED_PEERS {
                break;
            }
            // Only accept strings that look like host:port / ip:port (or a
            // valid v3 .onion:port with the Tor transport).
            if !is_valid_peer_addr(&addr, allow_onion) {
                continue;
            }
            disc.push(addr);
            added += 1;
        }
        self.discovered_peers_total
            .fetch_add(added as u64, Ordering::Relaxed);
        added
    }

    pub fn dandelion_config(&self) -> &DandelionConfig {
        &self.dandelion
    }

    pub fn peer_count(&self) -> usize {
        self.peers.lock().map(|p| p.len()).unwrap_or(0)
    }

    pub fn peers_info(&self) -> Vec<PeerInfo> {
        self.peers
            .lock()
            .map(|p| p.values().map(|h| h.info()).collect())
            .unwrap_or_default()
    }

    pub fn stats(&self) -> NetworkStats {
        let (outbound_peers, inbound_peers) = self
            .peers
            .lock()
            .map(|p| {
                let out = p.values().filter(|h| h.outbound).count();
                (out, p.len().saturating_sub(out))
            })
            .unwrap_or((0, 0));
        let (epoch, stem_peers_len) = self
            .epoch
            .lock()
            .map(|s| (s.epoch, s.stem_peers.len()))
            .unwrap_or((0, 0));
        let _ = stem_peers_len;
        NetworkStats {
            outbound_peers,
            inbound_peers,
            outbound_rejected_limit: self.outbound_rejected_limit.load(Ordering::Relaxed),
            outbound_rejected_per_ip: self.outbound_rejected_per_ip.load(Ordering::Relaxed),
            inbound_rejected_limit: self.inbound_rejected_limit.load(Ordering::Relaxed),
            discovered_peers: self.discovered_peers_total.load(Ordering::Relaxed),
            stem_sent: self.stem_sent.load(Ordering::Relaxed),
            fluff_sent: self.fluff_sent.load(Ordering::Relaxed),
            dandelion_enabled: self.dandelion.enabled,
            max_outbound: self.max_outbound,
            max_inbound: self.max_inbound,
            max_outbound_per_ip: self.max_outbound_per_ip,
            stem_hops: self.dandelion.stem_hops,
            transport: self.transport.name().to_string(),
            dandelion_epoch: epoch,
            epoch_rotations: self.epoch_rotations.load(Ordering::Relaxed),
            epoch_secs: self.dandelion.epoch_secs,
            epoch_blocks: self.dandelion.epoch_blocks,
            per_hop_fluff_probability_percent: self.dandelion.per_hop_fluff_probability_percent,
            hop_fluffs: self.hop_fluffs.load(Ordering::Relaxed),
            handshake_failures: self.handshake_failures.load(Ordering::Relaxed),
            rate_limited_messages: self.rate_limited_total.load(Ordering::Relaxed),
            peer_bans: self.scoring.lock().map(|s| s.bans_total()).unwrap_or(0),
            banned_connections_rejected: self.banned_rejected.load(Ordering::Relaxed),
        }
    }

    /// Record a reputation event for a peer address (v0.6.0).
    pub fn record_peer_event(&self, addr: &str, event: PeerEvent) -> PeerScore {
        match self.scoring.lock() {
            Ok(mut s) => s.record(addr, event),
            Err(_) => PeerScore {
                addr: addr.to_string(),
                score: 0,
                events: 0,
                banned_until: 0,
                updated_at: 0,
            },
        }
    }

    /// Explicitly ban a peer address for `secs` seconds.
    pub fn ban_peer(&self, addr: &str, secs: u64) -> PeerScore {
        match self.scoring.lock() {
            Ok(mut s) => s.ban(addr, secs),
            Err(_) => PeerScore {
                addr: addr.to_string(),
                score: 0,
                events: 0,
                banned_until: 0,
                updated_at: 0,
            },
        }
    }

    pub fn is_peer_banned(&self, addr: &str) -> bool {
        self.scoring
            .lock()
            .map(|s| s.is_banned(addr))
            .unwrap_or(false)
    }

    pub fn peer_score_of(&self, addr: &str) -> Option<PeerScore> {
        self.scoring
            .lock()
            .ok()
            .and_then(|s| s.score_of(addr).cloned())
    }

    pub fn peer_scoring_snapshot(&self) -> Vec<PeerScore> {
        self.scoring
            .lock()
            .map(|s| s.snapshot())
            .unwrap_or_default()
    }

    /// Restore persisted reputation records (node startup / schema v4).
    pub fn load_peer_scores(&self, records: &[PeerScore]) {
        if let Ok(mut s) = self.scoring.lock() {
            s.load_records(records);
        }
    }

    pub fn rate_limited_total(&self) -> u64 {
        self.rate_limited_total.load(Ordering::Relaxed)
    }
}

fn build_transport(choice: &TransportChoice) -> Result<Arc<dyn Transport>, String> {
    match choice {
        TransportChoice::Tcp => Ok(Arc::new(TcpTransport)),
        TransportChoice::Tor { proxy_addr } => {
            #[cfg(feature = "tor")]
            {
                let tor = crate::transport::TorTransport::new(proxy_addr)
                    .map_err(|e| format!("tor transport: {e}"))?;
                Ok(Arc::new(tor))
            }
            #[cfg(not(feature = "tor"))]
            {
                let _ = proxy_addr;
                Err(
                    "transport 'tor' requested but kostacon-net was built without the `tor` feature (rebuild with --features tor)".into(),
                )
            }
        }
    }
}

impl Drop for Network {
    fn drop(&mut self) {
        self.shutdown.store(true, Ordering::SeqCst);
        if let Ok(mut g) = self.listener_thread.lock() {
            if let Some(h) = g.take() {
                let _ = h.join();
            }
        }
        if let Ok(mut g) = self.connector_thread.lock() {
            if let Some(h) = g.take() {
                let _ = h.join();
            }
        }
    }
}

/// Socket timeouts/tuning (kept short so shutdown stays responsive).
const WRITE_TIMEOUT: Duration = Duration::from_secs(10);
const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(10);
const POLL_INTERVAL: Duration = Duration::from_millis(100);
const READ_CHUNK: usize = 32 * 1024;
const SUMMARY_INTERVAL: Duration = Duration::from_secs(60);

/// Serialize a message into a full frame and write it to a non-blocking
/// connection, retrying `WouldBlock` until `deadline`. Holding the peer's
/// writer mutex for the whole frame keeps frames contiguous on the wire.
fn write_frame_nb(
    stream: &mut dyn crate::transport::Connection,
    msg: &Message,
    deadline: Instant,
) -> io::Result<()> {
    let frame = encode_frame(msg)?;
    let mut data = &frame[..];
    while !data.is_empty() {
        match stream.write(data) {
            Ok(0) => {
                return Err(io::Error::new(
                    io::ErrorKind::WriteZero,
                    "connection write returned 0",
                ))
            }
            Ok(n) => data = &data[n..],
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e)
                if e.kind() == io::ErrorKind::WouldBlock || e.kind() == io::ErrorKind::TimedOut =>
            {
                if Instant::now() >= deadline {
                    return Err(io::Error::new(
                        io::ErrorKind::TimedOut,
                        "timed out writing frame",
                    ));
                }
                thread::sleep(Duration::from_millis(1));
            }
            Err(e) => return Err(e),
        }
    }
    Ok(())
}

/// Wait for the next complete frame until `deadline`, draining a non-blocking
/// connection. Returns `Ok(None)` on deadline expiry or shutdown; any partially
/// received frame stays buffered inside `frames`. An orderly close (`read`
/// returning 0) or an I/O error is reported as `Err`.
fn pump_frame(
    reader: &mut dyn crate::transport::Connection,
    frames: &mut FrameReader,
    deadline: Instant,
    shutdown: &AtomicBool,
) -> io::Result<Option<Message>> {
    let mut scratch = [0u8; READ_CHUNK];
    loop {
        if let Some(msg) = frames.next_frame()? {
            return Ok(Some(msg));
        }
        if shutdown.load(Ordering::SeqCst) || Instant::now() >= deadline {
            return Ok(None);
        }
        match reader.read(&mut scratch) {
            Ok(0) => {
                return Err(io::Error::new(
                    io::ErrorKind::UnexpectedEof,
                    "peer closed connection",
                ))
            }
            Ok(n) => frames.push(&scratch[..n]),
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                // Nothing available yet: pause briefly instead of spinning.
                thread::sleep(Duration::from_millis(2));
            }
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
        }
    }
}
