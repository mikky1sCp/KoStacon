//! Seed-node health-check helpers (`GET /health`).
//!
//! This client speaks plain HTTP and is intended for operators on a private
//! monitoring network or a loopback/localhost RPC endpoint. Public seed RPC
//! must not be exposed just to make monitoring work; use a private interface
//! or reverse-proxy/TLS terminator and a local tunnel.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::io::{Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::time::{Duration, Instant};

/// A named seed health endpoint. `url` may be a base URL or end in `/health`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct HealthTarget {
    pub name: String,
    pub url: String,
}

impl HealthTarget {
    pub fn new(name: impl Into<String>, url: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            url: url.into(),
        }
    }

    /// Parse `name=url` for CLI use.
    pub fn parse(value: &str) -> Result<Self, String> {
        let (name, url) = value
            .split_once('=')
            .ok_or_else(|| format!("health target must be NAME=URL, got '{value}'"))?;
        let name = name.trim();
        let url = url.trim();
        if name.is_empty() || url.is_empty() {
            return Err(format!("health target must be NAME=URL, got '{value}'"));
        }
        if name.len() > 64 || name.chars().any(|c| c.is_control()) {
            return Err("health target name is too long or contains control characters".into());
        }
        Ok(Self::new(name, url))
    }

    /// Full health URL; a trailing `/health` is not duplicated.
    pub fn health_url(&self) -> String {
        let base = self.url.trim_end_matches('/');
        if base.ends_with("/health") {
            base.to_string()
        } else {
            format!("{base}/health")
        }
    }
}

/// Result of one health probe.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct HealthCheck {
    pub name: String,
    pub url: String,
    pub healthy: bool,
    pub http_status: Option<u16>,
    pub node_status: Option<String>,
    pub version: Option<String>,
    pub protocol_version: Option<String>,
    pub height: Option<u64>,
    pub peer_count: Option<u64>,
    pub latency_ms: u64,
    pub error: Option<String>,
}

/// Probe one target. Network errors are returned as an unhealthy check rather
/// than an error, so a monitoring loop can report all seeds.
pub fn check_target(target: &HealthTarget, timeout: Duration) -> HealthCheck {
    let started = Instant::now();
    let url = target.health_url();
    let mut check = HealthCheck {
        name: target.name.clone(),
        url: url.clone(),
        healthy: false,
        http_status: None,
        node_status: None,
        version: None,
        protocol_version: None,
        height: None,
        peer_count: None,
        latency_ms: 0,
        error: None,
    };
    match http_get_json(&url, timeout) {
        Ok((status, body)) => {
            check.http_status = Some(status);
            check.node_status = body
                .get("status")
                .and_then(Value::as_str)
                .map(str::to_string);
            check.version = body
                .get("version")
                .and_then(Value::as_str)
                .map(str::to_string);
            check.protocol_version = body
                .get("protocol_version")
                .and_then(Value::as_str)
                .map(str::to_string);
            check.height = body.get("height").and_then(Value::as_u64);
            check.peer_count = body.get("peer_count").and_then(Value::as_u64);
            let body_healthy = body
                .get("healthy")
                .and_then(Value::as_bool)
                .unwrap_or_else(|| check.node_status.as_deref() == Some("ok"));
            check.healthy = status == 200 && body_healthy;
            if !check.healthy {
                check.error = Some(format!(
                    "node reported status {} (HTTP {status})",
                    check.node_status.as_deref().unwrap_or("unknown")
                ));
            }
        }
        Err(error) => check.error = Some(error),
    }
    check.latency_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
    check
}

fn http_get_json(url: &str, timeout: Duration) -> Result<(u16, Value), String> {
    if !url.starts_with("http://") {
        return Err(
            "health URL must start with http:// (use a local TLS reverse proxy for HTTPS)".into(),
        );
    }
    let (addr, path) = parse_http_url(url)?;
    let socket = addr
        .to_socket_addrs()
        .map_err(|e| format!("resolve health target: {e}"))?
        .next()
        .ok_or_else(|| "health target resolved to no addresses".to_string())?;
    let mut stream = TcpStream::connect_timeout(&socket, timeout)
        .map_err(|e| format!("connect health target: {e}"))?;
    stream
        .set_read_timeout(Some(timeout))
        .map_err(|e| format!("set health read timeout: {e}"))?;
    stream
        .set_write_timeout(Some(timeout))
        .map_err(|e| format!("set health write timeout: {e}"))?;
    let host = host_header(&addr);
    write!(
        stream,
        "GET {path} HTTP/1.1\r\nHost: {host}\r\nAccept: application/json\r\nConnection: close\r\nUser-Agent: kostacon-testnet-health/{}\r\n\r\n",
        env!("CARGO_PKG_VERSION")
    )
    .map_err(|e| format!("write health request: {e}"))?;
    stream
        .flush()
        .map_err(|e| format!("flush health request: {e}"))?;
    let mut raw = Vec::new();
    stream
        .take(256 * 1024)
        .read_to_end(&mut raw)
        .map_err(|e| format!("read health response: {e}"))?;
    let text = String::from_utf8_lossy(&raw);
    let (head, body) = text
        .split_once("\r\n\r\n")
        .ok_or_else(|| "malformed health HTTP response".to_string())?;
    let status = head
        .lines()
        .next()
        .and_then(|line| line.split_whitespace().nth(1))
        .and_then(|code| code.parse::<u16>().ok())
        .ok_or_else(|| "missing health HTTP status".to_string())?;
    let value: Value =
        serde_json::from_str(body).map_err(|_| "health response is not JSON".to_string())?;
    Ok((status, value))
}

fn parse_http_url(url: &str) -> Result<(String, String), String> {
    let rest = url
        .strip_prefix("http://")
        .ok_or_else(|| "only http:// URLs are supported".to_string())?;
    let (authority, path) = match rest.split_once('/') {
        Some((authority, path)) => (authority, format!("/{path}")),
        None => (rest, "/".to_string()),
    };
    if authority.contains('@') {
        return Err("credentials in health URLs are not supported".into());
    }
    let addr = if authority.starts_with('[') {
        let (host, tail) = authority
            .split_once(']')
            .ok_or_else(|| "invalid IPv6 health URL".to_string())?;
        let port = tail.strip_prefix(':').unwrap_or(":80");
        format!("[{host}]:{port}")
    } else if authority.contains(':') {
        authority.to_string()
    } else {
        format!("{authority}:80")
    };
    if addr.contains(char::is_whitespace) || path.contains(['\r', '\n']) {
        return Err("invalid health URL".into());
    }
    Ok((addr, path))
}

fn host_header(addr: &str) -> &str {
    addr
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;
    use std::thread;

    fn spawn_health_server(status_line: &'static str, body: &'static str) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        thread::spawn(move || {
            if let Ok((mut stream, _)) = listener.accept() {
                let mut buf = [0u8; 2048];
                let _ = stream.read(&mut buf);
                let response = format!(
                    "HTTP/1.1 {status_line}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = stream.write_all(response.as_bytes());
                // Half-close the write side and drain until the client
                // closes so Windows does not turn the close into a RST
                // while response/request bytes are still in flight.
                let _ = stream.shutdown(std::net::Shutdown::Write);
                let mut drain = [0u8; 256];
                while matches!(stream.read(&mut drain), Ok(n) if n > 0) {}
            }
        });
        format!("http://{addr}")
    }

    #[test]
    fn parses_health_targets() {
        let target = HealthTarget::parse("seed-a=http://127.0.0.1:18181").unwrap();
        assert_eq!(target.name, "seed-a");
        assert_eq!(target.health_url(), "http://127.0.0.1:18181/health");
        let target = HealthTarget::parse("seed-b=http://127.0.0.1:18182/health").unwrap();
        assert_eq!(target.health_url(), "http://127.0.0.1:18182/health");
        assert!(HealthTarget::parse("bad").is_err());
        assert!(HealthTarget::parse("=http://x").is_err());
    }

    #[test]
    fn healthy_node_is_reported_with_fields() {
        let url = spawn_health_server(
            "200 OK",
            "{\"status\":\"ok\",\"healthy\":true,\"version\":\"0.7.0\",\"protocol_version\":\"0.7.0\",\"height\":42,\"peer_count\":3}",
        );
        let check = check_target(&HealthTarget::new("seed-a", url), Duration::from_secs(2));
        assert!(check.healthy, "{:?}", check);
        assert_eq!(check.http_status, Some(200));
        assert_eq!(check.height, Some(42));
        assert_eq!(check.peer_count, Some(3));
        assert_eq!(check.protocol_version.as_deref(), Some("0.7.0"));
    }

    #[test]
    fn halted_node_is_unhealthy_even_if_http_200() {
        let url = spawn_health_server("200 OK", "{\"status\":\"halted\",\"healthy\":false}");
        let check = check_target(&HealthTarget::new("seed-a", url), Duration::from_secs(2));
        assert!(!check.healthy);
        assert!(
            check.error.as_deref().unwrap().contains("halted"),
            "unexpected health check: {check:?}"
        );
    }

    #[test]
    fn connection_failure_is_reported_not_panicked() {
        // Bind then drop to obtain a very likely closed port on loopback.
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        drop(listener);
        let check = check_target(
            &HealthTarget::new("down", format!("http://{addr}")),
            Duration::from_millis(250),
        );
        assert!(!check.healthy);
        assert!(check.error.is_some());
    }
}
