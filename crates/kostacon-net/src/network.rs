//! TCP P2P network: handshake, peer registry, gossip broadcast and sync driver.
//!
//! Transport is standard library TCP with length-prefixed JSON frames from
//! [`crate::protocol`]. The node supplies a [`NodeApi`] callback implementation;
//! the network never touches chain state directly.
//!
//! Sync model:
//! 1. Peers exchange `Version` (chain id, height, tip). A mismatched chain id or
//!    protocol version disconnects immediately.
//! 2. A node behind its peer requests `GetBlocks(from_height)`; the peer answers
//!    with up to `limit` canonical blocks.
//! 3. If a block arrives whose parent is unknown (fork/branch), the node stores
//!    it as an orphan and sends `GetBlock { hash: prev_hash }`; the peer answers
//!    with `Block`. Once the branch connects to a known ancestor, it is validated
//!    and may trigger a heaviest-chain reorganization in the node.
//! 4. New blocks and transactions are flooded with `NewBlock` / `NewTx`;
//!    duplicates are ignored by the node.

use crate::protocol::{encode_frame, FrameReader, Message, VersionMessage};
use kostacon_core::params::P2P_PROTOCOL_VERSION;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::io::{self, Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream, ToSocketAddrs};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

pub struct NetworkConfig {
    pub listen_addr: String,
    pub seed_peers: Vec<String>,
}

impl Default for NetworkConfig {
    fn default() -> Self {
        Self {
            listen_addr: "127.0.0.1:18080".into(),
            seed_peers: Vec::new(),
        }
    }
}

/// Callback interface implemented by the node service.
pub trait NodeApi: Send + Sync {
    /// Local handshake version. `listen_addr` inside should be set by the node.
    fn local_version(&self) -> VersionMessage;

    /// Called after a peer's `Version` was accepted. Return messages to send
    /// immediately to that peer (typically a `GetBlocks` request).
    fn on_peer_connected(&self, remote: &VersionMessage) -> Vec<Message>;

    /// Called for every message received after the handshake. Return messages to
    /// send back to the same peer.
    fn on_message(&self, message: Message) -> Vec<Message>;

    fn on_peer_disconnected(&self);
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
    seed_addr: Option<String>,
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

fn hex32(bytes: &[u8; 32]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut s = String::with_capacity(64);
    for b in bytes {
        s.push(HEX[(b >> 4) as usize] as char);
        s.push(HEX[(b & 0x0f) as usize] as char);
    }
    s
}

pub struct Network {
    handler: Arc<dyn NodeApi>,
    local_addr: SocketAddr,
    seed_peers: Vec<String>,
    peers: Mutex<HashMap<u64, Arc<PeerHandle>>>,
    next_id: AtomicU64,
    shutdown: Arc<AtomicBool>,
    listener_thread: Mutex<Option<JoinHandle<()>>>,
    connector_thread: Mutex<Option<JoinHandle<()>>>,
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
            peers: Mutex::new(HashMap::new()),
            next_id: AtomicU64::new(1),
            shutdown: Arc::new(AtomicBool::new(false)),
            listener_thread: Mutex::new(None),
            connector_thread: Mutex::new(None),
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
                            net_acc.spawn_connection(stream, peer_addr.to_string(), false, None);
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

        // Connector / periodic peer maintenance loop.
        if !net.seed_peers.is_empty() {
            let net_conn = net.clone();
            let shutdown = net.shutdown.clone();
            let handle = thread::spawn(move || {
                while !shutdown.load(Ordering::SeqCst) {
                    for seed in &net_conn.seed_peers {
                        if shutdown.load(Ordering::SeqCst) {
                            break;
                        }
                        let already = {
                            let peers = net_conn.peers.lock().unwrap();
                            peers.values().any(|p| {
                                p.outbound && p.seed_addr.as_deref() == Some(seed.as_str())
                            })
                        };
                        if already {
                            continue;
                        }
                        if let Some(stream) = connect_with_timeout(seed, Duration::from_millis(1500)) {
                            net_conn.spawn_connection(stream, seed.clone(), true, Some(seed.clone()));
                        }
                    }
                    // Short sleeps keep shutdown responsive.
                    let started = Instant::now();
                    while started.elapsed() < Duration::from_millis(250) {
                        if shutdown.load(Ordering::SeqCst) {
                            break;
                        }
                        thread::sleep(Duration::from_millis(25));
                    }
                }
            });
            *net.connector_thread.lock().unwrap() = Some(handle);
        }

        Ok(net)
    }

    pub fn local_addr(&self) -> SocketAddr {
        self.local_addr
    }

    pub fn shutdown(&self) {
        self.shutdown.store(true, Ordering::SeqCst);
    }

    fn spawn_connection(
        self: &Arc<Self>,
        stream: TcpStream,
        remote_hint: String,
        outbound: bool,
        seed_addr: Option<String>,
    ) {
        let _ = stream.set_nodelay(true);
        let Ok(write_stream) = stream.try_clone() else {
            return;
        };
        let net = self.clone();
        thread::spawn(move || {
            net.handle_connection(stream, write_stream, remote_hint, outbound, seed_addr);
        });
    }

    fn handle_connection(
        self: Arc<Self>,
        mut reader: TcpStream,
        write_stream: TcpStream,
        remote_hint: String,
        outbound: bool,
        seed_addr: Option<String>,
    ) {
        // Reads are non-blocking and assembled incrementally by `FrameReader`,
        // so a slow peer or an OS read timeout can never desynchronize a frame
        // (on Windows a socket read that times out mid-frame cannot simply be
        // resumed). Non-blocking mode is a socket property shared with
        // `writer`, so every write also goes through a deadline retry loop.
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

        let addr = if outbound {
            remote_hint.clone()
        } else {
            reader
                .peer_addr()
                .map(|a| a.to_string())
                .unwrap_or(remote_hint.clone())
        };
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let peer = Arc::new(PeerHandle {
            id,
            addr: addr.clone(),
            listen_addr: remote_version.listen_addr.clone(),
            height: AtomicU64::new(remote_version.height),
            tip: Mutex::new(remote_version.tip),
            outbound,
            seed_addr,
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
            // `pump_frame` returns already-buffered frames immediately and
            // otherwise waits up to `POLL_INTERVAL` for more bytes. Incomplete
            // frames stay in `frames` across polls.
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
            let replies = self.handler.on_message(msg);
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

    /// Flood a message to every connected peer.
    pub fn broadcast(&self, msg: &Message) {
        let peers: Vec<Arc<PeerHandle>> = self
            .peers
            .lock()
            .map(|p| p.values().cloned().collect())
            .unwrap_or_default();
        for peer in peers {
            let _ = peer.send(msg);
        }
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
                if e.kind() == io::ErrorKind::WouldBlock
                    || e.kind() == io::ErrorKind::TimedOut =>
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
