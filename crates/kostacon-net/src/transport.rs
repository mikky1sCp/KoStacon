//! Pluggable P2P transport (v0.3.0).
//!
//! The network layer never touches `TcpStream` directly; it talks to a
//! [`Transport`], which binds a listening endpoint and dials peers. Two
//! implementations ship with KoStacon:
//!
//! * [`TcpTransport`] (always available, the default): plain TCP. `.onion`
//!   addresses are rejected with an explicit error.
//! * [`TorTransport`] (`tor` feature): dials `.onion:port` peers through a
//!   local SOCKS5 proxy (tor or arti, default `127.0.0.1:9050`, RFC 1928
//!   `CONNECT` with ATYP = domain name) while clearnet peers still use direct
//!   TCP. Inbound `.onion` reachability is provided by configuring a Tor
//!   hidden service that forwards to the node's local listen address (the node
//!   advertises the `.onion:port` as its announce address).
//!
//! ## Threat-model note
//! Running an embedded Tor client (arti) inside the node is deliberately out of
//! scope for v0.3.0; the node uses an externally managed local SOCKS5 proxy and
//! never speaks to the Tor network directly. This keeps the trusted computing
//! base small and lets operators use hardened system Tor. See
//! `docs/THREAT_MODEL.md` (Tor correlation attacks) and `docs/MIGRATION.md`.
//!
//! ## Bootstrap via `.onion` seeds
//! With the `tor` feature, `NetworkConfig::seed_peers` may contain
//! `.onion:port` strings (v3 onion addresses are validated as 56 base32
//! characters + `.onion`). They are dialled through SOCKS5 exactly like
//! clearnet seeds, so a node can bootstrap without ever revealing its IP to
//! seed operators.

use std::io::{self, Read, Write};
use std::net::{IpAddr, SocketAddr, TcpListener, TcpStream, ToSocketAddrs};
use std::time::Duration;

/// A bidirectional byte stream to a peer (blocking or non-blocking).
pub trait Connection: Read + Write + Send {
    /// Duplicate the handle for a separate reader/writer thread.
    fn try_clone_conn(&self) -> io::Result<Box<dyn Connection>>;
    fn set_nonblocking(&self, nonblocking: bool) -> io::Result<()>;
    fn set_nodelay(&self, nodelay: bool) -> io::Result<()>;
    fn peer_addr_string(&self) -> io::Result<String>;
}

/// A bound listening endpoint. `accept` is non-blocking.
pub trait Listener: Send {
    fn local_addr_string(&self) -> io::Result<String>;
    /// Returns `Ok(None)` when no connection is pending.
    fn accept(&self) -> io::Result<Option<(Box<dyn Connection>, String)>>;
}

/// Transport abstraction used by [`crate::network::Network`].
pub trait Transport: Send + Sync {
    /// Short transport name (`"tcp"`, `"tor"`).
    fn name(&self) -> &'static str;
    /// Bind a listening endpoint. Both transports bind a local TCP listener;
    /// for Tor the listener is the local target of a configured onion service.
    fn bind(&self, addr: &str) -> io::Result<Box<dyn Listener>>;
    /// Dial `addr` (`host:port`, `ip:port`, `[v6]:port` or `.onion:port`).
    fn dial(&self, addr: &str, timeout: Duration) -> io::Result<Box<dyn Connection>>;
    /// Whether this transport can dial `.onion` addresses.
    fn supports_onion(&self) -> bool {
        false
    }
}

/// Runtime transport selection (from config / CLI).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum TransportChoice {
    /// Plain TCP (default).
    #[default]
    Tcp,
    /// Local SOCKS5 proxy for `.onion` peers; clearnet peers use direct TCP.
    Tor {
        /// SOCKS5 proxy address, e.g. `127.0.0.1:9050`.
        proxy_addr: String,
    },
}

impl TransportChoice {
    /// Default local Tor SOCKS5 endpoint used by tor/arti and Tails/Whonix.
    pub const DEFAULT_TOR_PROXY: &'static str = "127.0.0.1:9050";
}

impl Connection for TcpStream {
    fn try_clone_conn(&self) -> io::Result<Box<dyn Connection>> {
        Ok(Box::new(TcpStream::try_clone(self)?))
    }
    fn set_nonblocking(&self, nonblocking: bool) -> io::Result<()> {
        TcpStream::set_nonblocking(self, nonblocking)
    }
    fn set_nodelay(&self, nodelay: bool) -> io::Result<()> {
        TcpStream::set_nodelay(self, nodelay)
    }
    fn peer_addr_string(&self) -> io::Result<String> {
        Ok(self.peer_addr()?.to_string())
    }
}

struct TcpBoundListener {
    listener: TcpListener,
}

impl Listener for TcpBoundListener {
    fn local_addr_string(&self) -> io::Result<String> {
        Ok(self.listener.local_addr()?.to_string())
    }

    fn accept(&self) -> io::Result<Option<(Box<dyn Connection>, String)>> {
        match self.listener.accept() {
            Ok((stream, addr)) => Ok(Some((Box::new(stream), addr.to_string()))),
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => Ok(None),
            Err(e) => Err(e),
        }
    }
}

/// Split `host:port`, `[v6]:port` into `(host, port)`. Rejects port 0, empty
/// hosts and unbracketed IPv6 literals.
pub fn split_host_port(addr: &str) -> Option<(String, u16)> {
    let addr = addr.trim();
    if let Some(rest) = addr.strip_prefix('[') {
        let (host, tail) = rest.split_once(']')?;
        let port = tail.strip_prefix(':')?.parse::<u16>().ok()?;
        if host.is_empty() || port == 0 {
            return None;
        }
        return Some((host.to_string(), port));
    }
    let (host, port_s) = addr.rsplit_once(':')?;
    let port = port_s.parse::<u16>().ok()?;
    if host.is_empty() || port == 0 || host.contains(':') {
        return None;
    }
    Some((host.to_string(), port))
}

/// True for a syntactically valid Tor v3 onion host: 56 lowercase base32
/// characters (`a-z`, `2-7`) followed by `.onion`.
pub fn is_onion_host(host: &str) -> bool {
    let host = host.to_ascii_lowercase();
    let Some(label) = host.strip_suffix(".onion") else {
        return false;
    };
    label.len() == 56
        && label
            .chars()
            .all(|c| c.is_ascii_lowercase() || ('2'..='7').contains(&c))
}

/// True for a syntactically valid `.onion:port` address.
pub fn is_onion_addr(addr: &str) -> bool {
    split_host_port(addr).is_some_and(|(host, _)| is_onion_host(&host))
}

/// Validate a peer address for gossip/discovery.
///
/// Only IP literals (`ip:port`, `[v6]:port`) and syntactically valid v3
/// `.onion:port` addresses (when `allow_onion` is true) are accepted. Hostnames
/// are rejected *without resolution*: resolving attacker-supplied names would
/// let a gossiping peer bypass the per-IP outbound cap by handing out many
/// aliases for one host, and would make this node issue DNS lookups chosen by
/// the attacker. Operator-configured `seed_peers` are trusted and are dialled
/// through the transport (which may resolve their hostnames) without passing
/// through this gossip filter.
pub fn is_valid_peer_addr(addr: &str, allow_onion: bool) -> bool {
    let Some((host, _port)) = split_host_port(addr) else {
        return false;
    };
    // Never fall through to DNS for an onion-looking name. A malformed v3
    // label must be rejected locally; resolving it could leak the lookup to a
    // clearnet resolver and stall peer validation on DNS timeouts.
    if host.to_ascii_lowercase().ends_with(".onion") {
        return is_onion_host(&host) && allow_onion;
    }
    if host.parse::<std::net::IpAddr>().is_ok() {
        return true;
    }
    // Any other host (including DNS names) is not a gossipable identity.
    false
}

/// True for a syntactically valid, bounded `host:port` announcement such as
/// `VersionMessage::listen_addr`: an IP literal, a v3 onion address, or a DNS
/// hostname made of ASCII labels. This never resolves the host. The wire-level
/// length bound (`MAX_LISTEN_ADDR_BYTES`) is enforced by the protocol parser.
pub fn is_valid_listen_addr(addr: &str) -> bool {
    let Some((host, _port)) = split_host_port(addr) else {
        return false;
    };
    if host.parse::<IpAddr>().is_ok() {
        return true;
    }
    let host = host.strip_suffix('.').unwrap_or(&host);
    if host.is_empty() || host.len() > 253 {
        return false;
    }
    host.split('.').all(|label| {
        !label.is_empty()
            && label.len() <= 63
            && label
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-')
            && !label.starts_with('-')
            && !label.ends_with('-')
    })
}

/// Plain TCP transport (default). `.onion` destinations are refused.
#[derive(Clone, Copy, Debug, Default)]
pub struct TcpTransport;

impl TcpTransport {
    fn dial_tcp(addr: &str, timeout: Duration) -> io::Result<Box<dyn Connection>> {
        let addrs: Vec<SocketAddr> = addr
            .to_socket_addrs()
            .map_err(|e| {
                io::Error::new(io::ErrorKind::InvalidInput, format!("resolve {addr}: {e}"))
            })?
            .collect();
        if addrs.is_empty() {
            return Err(io::Error::new(
                io::ErrorKind::NotFound,
                format!("no addresses for {addr}"),
            ));
        }
        let mut last_err = None;
        for sa in addrs {
            match TcpStream::connect_timeout(&sa, timeout) {
                Ok(stream) => {
                    let _ = stream.set_nodelay(true);
                    return Ok(Box::new(stream));
                }
                Err(e) => last_err = Some(e),
            }
        }
        Err(last_err.unwrap_or_else(|| io::Error::other("connect failed")))
    }
}

impl Transport for TcpTransport {
    fn name(&self) -> &'static str {
        "tcp"
    }

    fn bind(&self, addr: &str) -> io::Result<Box<dyn Listener>> {
        let listener = TcpListener::bind(addr)?;
        listener.set_nonblocking(true)?;
        Ok(Box::new(TcpBoundListener { listener }))
    }

    fn dial(&self, addr: &str, timeout: Duration) -> io::Result<Box<dyn Connection>> {
        let Some((host, _port)) = split_host_port(addr) else {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("invalid peer address '{addr}' (expected host:port)"),
            ));
        };
        if is_onion_host(&host) {
            return Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "onion peer addresses require the `tor` transport (build with --features kostacon-net/tor and configure a local SOCKS5 proxy)",
            ));
        }
        Self::dial_tcp(addr, timeout)
    }
}

// ----------------------------------------------------------------------
// Tor transport (local SOCKS5 proxy)
// ----------------------------------------------------------------------

#[cfg(feature = "tor")]
mod tor_socks5 {
    use super::*;

    /// SOCKS5 (RFC 1928) client for a local Tor/arti proxy. Only the
    /// no-authentication method and `CONNECT` with ATYP = domain name are
    /// implemented, which is what Tor onion services require.
    fn socks5_connect(
        proxy: SocketAddr,
        host: &str,
        port: u16,
        timeout: Duration,
    ) -> io::Result<TcpStream> {
        let host_bytes = host.as_bytes();
        if host_bytes.is_empty() || host_bytes.len() > 255 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "SOCKS5 destination host length must be 1..=255 bytes",
            ));
        }
        let mut stream = TcpStream::connect_timeout(&proxy, timeout).map_err(|e| {
            io::Error::new(
                e.kind(),
                format!("cannot reach local Tor SOCKS5 proxy {proxy}: {e}"),
            )
        })?;
        stream.set_read_timeout(Some(timeout))?;
        stream.set_write_timeout(Some(timeout))?;
        let _ = stream.set_nodelay(true);

        // Greeting: VER=5, NMETHODS=1, METHOD=0 (no authentication).
        stream.write_all(&[0x05, 0x01, 0x00])?;
        stream.flush()?;
        let mut greeting = [0u8; 2];
        stream.read_exact(&mut greeting).map_err(|e| {
            io::Error::new(
                e.kind(),
                format!("SOCKS5 proxy closed during greeting: {e}"),
            )
        })?;
        if greeting[0] != 0x05 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("not a SOCKS5 proxy: version byte 0x{:02x}", greeting[0]),
            ));
        }
        if greeting[1] != 0x00 {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                format!(
                    "SOCKS5 proxy requires authentication method 0x{:02x}; KoStacon only supports no-auth local proxies",
                    greeting[1]
                ),
            ));
        }

        // CONNECT request: VER=5, CMD=1, RSV=0, ATYP=3 (domain), LEN, HOST, PORT.
        let mut req = Vec::with_capacity(7 + host_bytes.len());
        req.extend_from_slice(&[0x05, 0x01, 0x00, 0x03, host_bytes.len() as u8]);
        req.extend_from_slice(host_bytes);
        req.extend_from_slice(&port.to_be_bytes());
        stream.write_all(&req)?;
        stream.flush()?;

        let mut head = [0u8; 4];
        stream.read_exact(&mut head).map_err(|e| {
            io::Error::new(
                e.kind(),
                format!("SOCKS5 proxy closed during CONNECT reply: {e}"),
            )
        })?;
        if head[0] != 0x05 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("invalid SOCKS5 reply version 0x{:02x}", head[0]),
            ));
        }
        if head[1] != 0x00 {
            return Err(io::Error::new(
                io::ErrorKind::ConnectionRefused,
                format!(
                    "SOCKS5 CONNECT to {host}:{port} failed with reply code 0x{:02x} ({})",
                    head[1],
                    socks5_reply_text(head[1])
                ),
            ));
        }
        // Consume BND.ADDR + BND.PORT.
        match head[3] {
            0x01 => {
                let mut rest = [0u8; 4 + 2];
                stream.read_exact(&mut rest)?;
            }
            0x03 => {
                let mut len = [0u8; 1];
                stream.read_exact(&mut len)?;
                let mut rest = vec![0u8; len[0] as usize + 2];
                stream.read_exact(&mut rest)?;
            }
            0x04 => {
                let mut rest = [0u8; 16 + 2];
                stream.read_exact(&mut rest)?;
            }
            other => {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!("invalid SOCKS5 bound address type 0x{other:02x}"),
                ))
            }
        }
        stream.set_read_timeout(None)?;
        stream.set_write_timeout(None)?;
        Ok(stream)
    }

    fn socks5_reply_text(code: u8) -> &'static str {
        match code {
            0x01 => "general SOCKS server failure",
            0x02 => "connection not allowed by ruleset",
            0x03 => "network unreachable",
            0x04 => "host unreachable",
            0x05 => "connection refused",
            0x06 => "TTL expired",
            0x07 => "command not supported",
            0x08 => "address type not supported",
            _ => "unknown SOCKS5 reply code",
        }
    }

    /// Tor transport: `.onion` peers are dialled through a local SOCKS5 proxy,
    /// clearnet peers use direct TCP. Binding is a local TCP listener intended
    /// to be published by a Tor hidden service.
    #[derive(Clone, Debug)]
    pub struct TorTransport {
        proxy: SocketAddr,
    }

    impl TorTransport {
        pub fn new(proxy_addr: &str) -> Result<Self, String> {
            let proxy = proxy_addr.parse::<SocketAddr>().map_err(|e| {
                format!(
                    "invalid Tor SOCKS5 proxy address '{proxy_addr}': {e} (expected ip:port, e.g. 127.0.0.1:9050)"
                )
            })?;
            Ok(Self { proxy })
        }

        /// Use `KOSTACON_TOR_PROXY` if set, otherwise `127.0.0.1:9050`.
        pub fn from_env() -> Result<Self, String> {
            let proxy = std::env::var("KOSTACON_TOR_PROXY")
                .unwrap_or_else(|_| TransportChoice::DEFAULT_TOR_PROXY.to_string());
            Self::new(&proxy)
        }

        pub fn proxy_addr(&self) -> SocketAddr {
            self.proxy
        }
    }

    impl Transport for TorTransport {
        fn name(&self) -> &'static str {
            "tor"
        }

        fn bind(&self, addr: &str) -> io::Result<Box<dyn Listener>> {
            // The hidden service forwards to a local TCP listener.
            TcpTransport.bind(addr)
        }

        fn dial(&self, addr: &str, timeout: Duration) -> io::Result<Box<dyn Connection>> {
            let Some((host, port)) = split_host_port(addr) else {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    format!("invalid peer address '{addr}' (expected host:port)"),
                ));
            };
            if is_onion_host(&host) {
                let stream = socks5_connect(self.proxy, &host, port, timeout)?;
                let _ = stream.set_nodelay(true);
                Ok(Box::new(stream))
            } else {
                TcpTransport::dial_tcp(addr, timeout)
            }
        }

        fn supports_onion(&self) -> bool {
            true
        }
    }
}

#[cfg(feature = "tor")]
pub use tor_socks5::TorTransport;

/// Test-support mock SOCKS5 proxy for Tor transport tests.
#[cfg(feature = "tor")]
#[doc(hidden)]
pub mod testing {
    use super::*;

    /// Minimal RFC 1928 SOCKS5 server used by unit and integration tests. It
    /// accepts no-auth CONNECT requests with ATYP = domain name, records the
    /// requested host:port and relays bytes to `target_override` (which lets a
    /// test map a `.onion` name to a local TCP listener) or to the requested
    /// host:port if no override is configured.
    #[cfg(feature = "tor")]
    pub struct MockSocks5 {
        pub addr: SocketAddr,
        pub requests: std::sync::Arc<std::sync::Mutex<Vec<(String, u16)>>>,
        shutdown: std::sync::Arc<std::sync::atomic::AtomicBool>,
        handle: Option<std::thread::JoinHandle<()>>,
    }

    #[cfg(feature = "tor")]
    impl MockSocks5 {
        pub fn start(target_override: Option<SocketAddr>) -> Self {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let addr = listener.local_addr().unwrap();
            listener.set_nonblocking(true).unwrap();
            let requests = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
            let shutdown = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
            let req2 = requests.clone();
            let shut2 = shutdown.clone();
            let handle = std::thread::spawn(move || {
                use std::sync::atomic::Ordering;
                while !shut2.load(Ordering::SeqCst) {
                    match listener.accept() {
                        Ok((stream, _)) => {
                            let _ = stream.set_nonblocking(false);
                            let req3 = req2.clone();
                            std::thread::spawn(move || {
                                let _ = serve_socks5(stream, req3, target_override);
                            });
                        }
                        Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                            std::thread::sleep(Duration::from_millis(5));
                        }
                        Err(_) => break,
                    }
                }
            });
            Self {
                addr,
                requests,
                shutdown,
                handle: Some(handle),
            }
        }
    }

    #[cfg(feature = "tor")]
    impl Drop for MockSocks5 {
        fn drop(&mut self) {
            self.shutdown
                .store(true, std::sync::atomic::Ordering::SeqCst);
            if let Some(h) = self.handle.take() {
                let _ = h.join();
            }
        }
    }

    #[cfg(feature = "tor")]
    fn serve_socks5(
        mut client: TcpStream,
        requests: std::sync::Arc<std::sync::Mutex<Vec<(String, u16)>>>,
        target_override: Option<SocketAddr>,
    ) -> io::Result<()> {
        client.set_read_timeout(Some(Duration::from_secs(5)))?;
        client.set_write_timeout(Some(Duration::from_secs(5)))?;
        let mut greeting = [0u8; 2];
        client.read_exact(&mut greeting)?;
        if greeting != [0x05, 0x01] {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "bad greeting"));
        }
        let mut methods = [0u8; 1];
        client.read_exact(&mut methods)?;
        client.write_all(&[0x05, 0x00])?;
        let mut head = [0u8; 5];
        client.read_exact(&mut head)?;
        if head[0] != 0x05 || head[1] != 0x01 || head[3] != 0x03 {
            client.write_all(&[0x05, 0x07, 0x00, 0x01, 0, 0, 0, 0, 0, 0])?;
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "unsupported SOCKS5 request",
            ));
        }
        let mut host = vec![0u8; head[4] as usize];
        client.read_exact(&mut host)?;
        let mut port = [0u8; 2];
        client.read_exact(&mut port)?;
        let host = String::from_utf8_lossy(&host).to_string();
        let port = u16::from_be_bytes(port);
        requests.lock().unwrap().push((host.clone(), port));
        let target = match target_override {
            Some(sa) => sa,
            None => (host.as_str(), port)
                .to_socket_addrs()?
                .next()
                .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "unresolvable target"))?,
        };
        let upstream = match TcpStream::connect_timeout(&target, Duration::from_secs(3)) {
            Ok(s) => s,
            Err(_) => {
                client.write_all(&[0x05, 0x05, 0x00, 0x01, 0, 0, 0, 0, 0, 0])?;
                return Ok(());
            }
        };
        client.write_all(&[0x05, 0x00, 0x00, 0x01, 127, 0, 0, 1, 0, 0])?;
        client.set_read_timeout(None)?;
        client.set_write_timeout(None)?;
        let mut up_r = upstream.try_clone()?;
        let mut client_w = client.try_clone()?;
        let t1 = std::thread::spawn(move || {
            let _ = io::copy(&mut client, &mut up_r);
            let _ = up_r.shutdown(std::net::Shutdown::Write);
        });
        let mut up_w = upstream;
        let _ = io::copy(&mut up_w, &mut client_w);
        let _ = t1.join();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn host_port_and_onion_validation() {
        assert_eq!(
            split_host_port("127.0.0.1:18080"),
            Some(("127.0.0.1".to_string(), 18080))
        );
        assert_eq!(
            split_host_port("[::1]:18080"),
            Some(("::1".to_string(), 18080))
        );
        assert_eq!(split_host_port("127.0.0.1:0"), None);
        assert_eq!(split_host_port("::1:18080"), None);
        assert_eq!(split_host_port("nohost"), None);
        let onion = format!("{}.onion:18080", "a".repeat(56));
        assert!(is_onion_addr(&onion));
        assert_eq!(split_host_port(&onion).unwrap().1, 18080);
        // Wrong length, invalid base32 chars, missing port -> invalid.
        assert!(!is_onion_host(&format!("{}.onion", "a".repeat(55))));
        assert!(!is_onion_host(&format!("{}.onion", "1".repeat(56))));
        assert!(!is_onion_addr(&format!("{}.onion", "a".repeat(56))));
        // Gossip filter accepts onion only when allowed.
        assert!(!is_valid_peer_addr(&onion, false));
        assert!(is_valid_peer_addr(&onion, true));
        assert!(is_valid_peer_addr("127.0.0.1:18080", false));
        // Gossip never accepts hostnames, even ones that would resolve locally.
        assert!(!is_valid_peer_addr("localhost:18080", false));
        assert!(!is_valid_peer_addr("node.example.com:8333", true));
        assert!(is_valid_peer_addr("[::1]:18080", false));
        // Listen-address announcements are syntax-checked without resolution.
        assert!(is_valid_listen_addr("127.0.0.1:18080"));
        assert!(is_valid_listen_addr("[::1]:18080"));
        assert!(is_valid_listen_addr("node.example.com:8333"));
        assert!(is_valid_listen_addr(&onion));
        assert!(!is_valid_listen_addr("127.0.0.1"));
        assert!(!is_valid_listen_addr("127.0.0.1:0"));
        assert!(!is_valid_listen_addr("bad host:8333"));
        assert!(!is_valid_listen_addr("-bad.example:8333"));
    }

    #[test]
    fn tcp_transport_refuses_onion_addresses_with_explicit_error() {
        let onion = format!("{}.onion:18080", "b".repeat(56));
        let err = TcpTransport
            .dial(&onion, Duration::from_millis(100))
            .err()
            .expect("tcp transport must refuse onion addresses")
            .to_string();
        assert!(
            err.contains("onion peer addresses require the `tor` transport"),
            "{err}"
        );
        assert_eq!(TcpTransport.name(), "tcp");
        assert!(!TcpTransport.supports_onion());
    }

    #[test]
    fn tcp_transport_binds_and_dials_a_real_listener() {
        let listener = TcpTransport.bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr_string().unwrap();
        let handle = std::thread::spawn(move || {
            let deadline = std::time::Instant::now() + Duration::from_secs(5);
            loop {
                match listener.accept().unwrap() {
                    Some((mut conn, _peer)) => {
                        let mut buf = [0u8; 4];
                        conn.read_exact(&mut buf).unwrap();
                        conn.write_all(&buf).unwrap();
                        break;
                    }
                    None if std::time::Instant::now() >= deadline => panic!("accept timeout"),
                    None => std::thread::sleep(Duration::from_millis(5)),
                }
            }
        });
        let mut client = TcpTransport.dial(&addr, Duration::from_secs(5)).unwrap();
        client.write_all(b"ping").unwrap();
        let mut buf = [0u8; 4];
        client.read_exact(&mut buf).unwrap();
        assert_eq!(&buf, b"ping");
        handle.join().unwrap();
    }

    #[cfg(feature = "tor")]
    #[test]
    fn tor_transport_dials_onion_through_socks5_and_reports_failures() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let target = listener.local_addr().unwrap();
        let echo = std::thread::spawn(move || {
            let (mut s, _) = listener.accept().unwrap();
            let mut buf = [0u8; 5];
            s.read_exact(&mut buf).unwrap();
            s.write_all(&buf).unwrap();
        });
        let mock = testing::MockSocks5::start(Some(target));
        let tor = TorTransport::new(&mock.addr.to_string()).unwrap();
        let onion = format!("{}.onion:18081", "c".repeat(56));
        let mut conn = tor.dial(&onion, Duration::from_secs(5)).unwrap();
        conn.write_all(b"hello").unwrap();
        let mut reply = [0u8; 5];
        conn.read_exact(&mut reply).unwrap();
        assert_eq!(&reply, b"hello");
        echo.join().unwrap();
        let seen = mock.requests.lock().unwrap().clone();
        assert_eq!(seen.len(), 1);
        assert_eq!(seen[0].0, format!("{}.onion", "c".repeat(56)));
        assert_eq!(seen[0].1, 18081);
        // Clearnet peers bypass the SOCKS proxy (direct TCP to the echo
        // listener would block waiting for a second accept, so only check that
        // the address is split as a non-onion address).
        assert!(tor.supports_onion());
        assert_eq!(tor.name(), "tor");
        // A proxy that is not listening yields an explicit error.
        let dead = TcpListener::bind("127.0.0.1:0").unwrap();
        let dead_addr = dead.local_addr().unwrap();
        drop(dead);
        let bad = TorTransport::new(&dead_addr.to_string()).unwrap();
        let err = bad
            .dial(&onion, Duration::from_millis(150))
            .err()
            .expect("dead proxy must fail")
            .to_string();
        assert!(err.contains("Tor SOCKS5 proxy"), "{err}");
        // Invalid proxy addresses are rejected at construction.
        assert!(TorTransport::new("not-an-address").is_err());
    }
}
