//! TCP P2P network (v0.2.0): handshake, peer registry, headers-first sync
//! support, Dandelion++ relay, peer discovery and eclipse protections.
//!
//! Transport is standard library TCP with length-prefixed JSON frames from
//! [`crate::protocol`]. The node supplies a [`NodeApi`] callback implementation;
//! the network never touches chain state directly.
//!
//! ## Sync model (headers-first)
//! 1. Peers exchange `Version` (protocol, chain id, height, tip). A mismatched
//!    chain id or protocol version disconnects immediately.
//! 2. A node behind its peer requests `GetHeaders(from_height)` and receives up
//!    to `limit` headers. The node validates continuity, PoW and expected
//!    difficulty over the header chain *before* asking for bodies, then fetches
//!    the missing blocks (`GetBlocks` for an extension of its active tip, or
//!    `GetBlock` by hash for side branches/forks).
//! 3. Unknown parents are requested by hash (`GetBlock`); orphan blocks are
//!    queued by the node service until their parent connects.
//! 4. New blocks are announced/broadcast with `NewBlock`.
//!
//! ## Dandelion++ transaction relay
//! * Origin: with probability `fluff_probability_percent` (or when no outbound
//!   peer exists, or when disabled) the transaction is sent directly to every
//!   peer as `FluffTx`. Otherwise a single random outbound peer receives
//!   `StemTx { tx, hops: 0 }`.
//! * Stem: the node service forwards `StemTx` to another random outbound peer
//!   (excluding the peer it came from) increasing `hops`, until `hops` reaches
//!   `stem_hops` or no other stem peer exists. Then the transaction is
//!   broadcast as `FluffTx`.
//! * Fluff: ordinary diffusion; nodes relay each fluffed transaction id once.
//!
//! ## Eclipse protections
//! * `max_outbound` / `max_inbound` connection caps;
//! * `max_outbound_per_ip`: outbound slots per remote IP address, so one host
//!   cannot fill the entire outbound peer table;
//! * configured `seed_peers` are anchor peers retried forever, while discovered
//!   peers are kept in a bounded candidate pool that is only used for extra
//!   outbound slots;
//! * peer addresses are only ever dialled after they pass the same per-IP and
//!   outbound socket limits (no unsolicited inbound slot guarantees).

use crate::protocol::{encode_frame, FrameReader, Message, VersionMessage};
use kostacon_core::params::P2P_PROTOCOL_VERSION;
use kostacon_core::types::Transaction;
use rand::Rng;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::io::{self, Read, Write};
use std::net::{IpAddr, SocketAddr, TcpListener, TcpStream, ToSocketAddrs};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

/// Maximum number of discovered (gossiped) peer candidates kept in memory.
pub const MAX_DISCOVERED_PEERS: usize = 64;

/// Dandelion++ relay configuration.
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
}

impl Default for DandelionConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            stem_hops: 4,
            fluff_probability_percent: 10,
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
    /// [`Network::send_to`], [`Network::pick_outbound_except`] and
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
    writer: Mutex<TcpStream>,
}

impl PeerHandle {
    fn send(&self, msg: &Message) -> bool {
        let Ok(mut w) = self.writer.lock() else {
            return false;
        };
        write_frame_nb(&mut *w, msg, Instant::now() + WRITE_TIMEOUT).is_ok()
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

/// Resolve `addr` to the first IP address, if possible.
fn ip_of(addr: &str) -> Option<IpAddr> {
    if let Ok(sa) = addr.parse::<SocketAddr>() {
        return Some(sa.ip());
    }
    addr.to_socket_addrs().ok()?.next().map(|sa| sa.ip())
}

pub struct Network {
    handler: Arc<dyn NodeApi>,
    local_addr: SocketAddr,
    seed_peers: Vec<String>,
    discovered: Mutex<Vec<String>>,
    max_outbound: usize,
    max_inbound: usize,
    max_outbound_per_ip: usize,
    dandelion: DandelionConfig,
    peers: Mutex<HashMap<u64, Arc<PeerHandle>>>,
    /// Outbound dials whose TCP connection is open but whose handshake has not
    /// completed yet. They consume a slot (and a per-IP slot) immediately so a
    /// single dial pass cannot exceed `max_outbound` / `max_outbound_per_ip`.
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
}

impl Network {
    pub fn start(config: NetworkConfig, handler: Arc<dyn NodeApi>) -> Result<Arc<Network>, String> {
        let listener = TcpListener::bind(&config.listen_addr)
            .map_err(|e| format!("bind P2P {}: {e}", config.listen_addr))?;
        let local_addr = listener.local_addr().map_err(|e| e.to_string())?;
        listener.set_nonblocking(true).map_err(|e| e.to_string())?;
        let net = Arc::new(Network {
            handler,
            local_addr,
            seed_peers: config.seed_peers,
            discovered: Mutex::new(Vec::new()),
            max_outbound: config.max_outbound,
            max_inbound: config.max_inbound,
            max_outbound_per_ip: config.max_outbound_per_ip.max(1),
            dandelion: config.dandelion,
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
                        Ok((stream, peer_addr)) => {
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
                                eprintln!(
                                    "[p2p] reject inbound {peer_addr}: inbound limit {} reached",
                                    net_acc.max_inbound
                                );
                                drop(stream);
                                continue;
                            }
                            // Reserve the slot before the handshake starts; the
                            // connection thread releases it via `ConnGuard`.
                            net_acc.pending_inbound.fetch_add(1, Ordering::SeqCst);
                            net_acc.spawn_connection(stream, peer_addr.to_string(), false);
                        }
                        Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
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
        // seeds were configured.
        {
            let net_conn = net.clone();
            let shutdown = net.shutdown.clone();
            let handle = thread::spawn(move || {
                while !shutdown.load(Ordering::SeqCst) {
                    net_conn.dial_candidates();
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
            if let Some(stream) = connect_with_timeout(&cand, Duration::from_millis(800)) {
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

    pub fn shutdown(&self) {
        self.shutdown.store(true, Ordering::SeqCst);
    }

    fn spawn_connection(self: &Arc<Self>, stream: TcpStream, remote_hint: String, outbound: bool) {
        let _ = stream.set_nodelay(true);
        let Ok(write_stream) = stream.try_clone() else {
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
            net.handle_connection(stream, write_stream, remote_hint, outbound);
        });
    }

    fn handle_connection(
        self: Arc<Self>,
        mut reader: TcpStream,
        write_stream: TcpStream,
        remote_hint: String,
        outbound: bool,
    ) {
        // Reads are non-blocking and assembled incrementally by `FrameReader`,
        // so a slow peer or an OS read timeout can never desynchronize a frame.
        // Non-blocking mode is a socket property shared with `writer`, so every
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
            &mut writer,
            &Message::Version(local_version.clone()),
            Instant::now() + WRITE_TIMEOUT,
        )
        .is_err()
        {
            return;
        }
        let mut frames = FrameReader::new();
        let remote_version = match pump_frame(
            &mut reader,
            &mut frames,
            Instant::now() + HANDSHAKE_TIMEOUT,
            &self.shutdown,
        ) {
            Ok(Some(Message::Version(v))) => v,
            Ok(Some(_)) => {
                eprintln!("[p2p] reject {remote_hint}: first frame was not Version");
                return;
            }
            Ok(None) => return,
            Err(e) => {
                eprintln!("[p2p] handshake failed {remote_hint}: {e}");
                return;
            }
        };
        if remote_version.protocol != P2P_PROTOCOL_VERSION {
            eprintln!(
                "[p2p] reject {remote_hint}: protocol {} != {P2P_PROTOCOL_VERSION}",
                remote_version.protocol
            );
            return;
        }
        if remote_version.chain_id != local_version.chain_id {
            eprintln!("[p2p] reject {remote_hint}: different chain id");
            return;
        }

        // Self-connection guard: an inbound peer whose advertised listen
        // address is our own listen address is ourselves.
        if !outbound {
            if let Some(la) = &remote_version.listen_addr {
                if la == &self.local_addr.to_string() {
                    eprintln!("[p2p] dropping self-connection from {la}");
                    return;
                }
            }
        }

        let addr = if outbound {
            remote_hint.clone()
        } else {
            reader
                .peer_addr()
                .map(|a| a.to_string())
                .unwrap_or_else(|_| remote_hint.clone())
        };
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let peer = Arc::new(PeerHandle {
            id,
            addr: addr.clone(),
            listen_addr: remote_version.listen_addr.clone(),
            height: AtomicU64::new(remote_version.height),
            tip: Mutex::new(remote_version.tip),
            outbound,
            writer: Mutex::new(writer),
        });
        self.peers.lock().unwrap().insert(id, peer.clone());
        eprintln!(
            "[p2p] connected peer id={id} addr={addr} height={} outbound={outbound}",
            remote_version.height
        );

        for reply in self.handler.on_peer_connected(&remote_version) {
            if !peer.send(&reply) {
                break;
            }
        }

        loop {
            if self.shutdown.load(Ordering::SeqCst) {
                break;
            }
            let msg = match pump_frame(
                &mut reader,
                &mut frames,
                Instant::now() + POLL_INTERVAL,
                &self.shutdown,
            ) {
                Ok(Some(msg)) => msg,
                Ok(None) => continue,
                Err(e) => {
                    eprintln!("[p2p] read loop ended peer id={id} addr={addr}: {e}");
                    break;
                }
            };
            let replies = self.handler.on_peer_message(id, msg);
            let mut failed = false;
            for reply in replies {
                if !peer.send(&reply) {
                    eprintln!("[p2p] write failed peer id={id} addr={addr}");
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
        eprintln!("[p2p] disconnected peer id={id} addr={addr}");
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

    /// Relay a locally originated transaction using Dandelion++.
    /// Returns `true` when the transaction was fluffed immediately (sent to
    /// all peers), `false` when it entered the stem phase.
    pub fn relay_transaction(&self, tx: &Transaction, local_origin: bool) -> bool {
        let outbound = self.outbound_peer_ids();
        let fluff_now = !self.dandelion.enabled
            || outbound.is_empty()
            || (local_origin
                && (self.dandelion.fluff_probability_percent as u32 > 0)
                && rand::thread_rng().gen_range(0u32..100)
                    < self.dandelion.fluff_probability_percent as u32);
        if fluff_now {
            self.fluff_sent.fetch_add(1, Ordering::Relaxed);
            self.broadcast(&Message::FluffTx { tx: tx.clone() });
            return true;
        }
        let pick = rand::thread_rng().gen_range(0..outbound.len());
        let id = outbound[pick];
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

    /// Pick a random outbound peer for stem forwarding, excluding `except`.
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

    /// Add gossip-discovered peer candidates (bounded, deduplicated, never
    /// including obviously empty strings). Returns how many were newly added.
    pub fn add_peer_candidates(&self, addrs: Vec<String>) -> usize {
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
            // Only accept strings that look like host:port or ip:port.
            if ip_of(&addr).is_none() {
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

/// Serialize a message into a full frame and write it to a non-blocking
/// socket, retrying `WouldBlock` until `deadline`. Holding the peer's writer
/// mutex for the whole frame is what keeps frames contiguous on the wire.
fn write_frame_nb(stream: &mut TcpStream, msg: &Message, deadline: Instant) -> io::Result<()> {
    let frame = encode_frame(msg)?;
    let mut data = &frame[..];
    while !data.is_empty() {
        match stream.write(data) {
            Ok(0) => {
                return Err(io::Error::new(
                    io::ErrorKind::WriteZero,
                    "socket write returned 0",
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
/// socket. Returns `Ok(None)` on deadline expiry or shutdown; any partially
/// received frame stays buffered inside `frames`. An orderly close (`read`
/// returning 0) or a socket error is reported as `Err`.
fn pump_frame(
    reader: &mut TcpStream,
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

fn connect_with_timeout(addr: &str, timeout: Duration) -> Option<TcpStream> {
    let addrs: Vec<SocketAddr> = addr.to_socket_addrs().ok()?.collect();
    for sa in addrs {
        if let Ok(stream) = TcpStream::connect_timeout(&sa, timeout) {
            return Some(stream);
        }
    }
    None
}
