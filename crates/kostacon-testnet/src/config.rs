//! Testnet bootstrap configuration and the `--network testnet` defaults.
//!
//! The built-in names below are the **reserved public deployment
//! endpoints** for the v0.7.0 test network. They are code defaults so a user
//! can start with `kostacond --network testnet` and no `--seed`; whether they
//! resolve is an operational property, not something this library can prove.
//! Operators deploy behind the names and verify them with
//! `kostacon-testnet-health`; until then the public testnet status is clearly
//! marked as not live in `docs/TESTNET.md`.

use serde::{Deserialize, Serialize};

/// P2P port of a public testnet seed/node.
pub const TESTNET_P2P_PORT: u16 = 18080;
/// Default JSON-RPC port of a testnet node (loopback/private by default).
pub const TESTNET_RPC_PORT: u16 = 18081;
/// Default faucet service port.
pub const TESTNET_FAUCET_PORT: u16 = 18082;
/// Default explorer service port.
pub const TESTNET_EXPLORER_PORT: u16 = 18083;
/// Environment variable that overrides the bootstrap list without editing
/// code. Intended for operators and the local three-node rehearsal network.
pub const TESTNET_SEEDS_ENV: &str = "KOSTACON_TESTNET_SEEDS";

/// Built-in seed hostnames (P2P, port 18080).
pub const PUBLIC_SEED_HOSTS: &[&str] = &[
    "seed1.testnet.kostacon.org:18080",
    "seed2.testnet.kostacon.org:18080",
    "seed3.testnet.kostacon.org:18080",
];
/// DNS seed whose A/AAAA records may return additional testnet peers.
pub const DNS_SEED_HOSTS: &[&str] = &["seed.testnet.kostacon.org:18080"];

/// Testnet configuration used by `kostacond --network testnet`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TestnetConfig {
    /// Network identifier. Always `"testnet"` in v0.7.0.
    pub network: String,
    /// Human-readable protocol identity (not a wire-format change).
    pub protocol_version: String,
    /// P2P port advertised by the built-in seeds.
    pub p2p_port: u16,
    /// Loopback/private RPC port; never expose this port on a seed.
    pub rpc_port: u16,
    /// Static seed hostnames, each `host:port`.
    pub seeds: Vec<String>,
    /// DNS seed hostnames, each `host:port`.
    pub dns_seeds: Vec<String>,
    /// Planned public faucet endpoint (operational status is documented).
    pub faucet_url: String,
    /// Planned public explorer endpoint (operational status is documented).
    pub explorer_url: String,
}

impl TestnetConfig {
    /// The public-testnet defaults compiled into the daemon.
    pub fn public() -> Self {
        Self {
            network: "testnet".to_string(),
            // Frozen protocol identity: software releases (0.8.0+) keep the
            // v0.7.0 wire/RPC protocol unchanged.
            protocol_version: "0.7.0".to_string(),
            p2p_port: TESTNET_P2P_PORT,
            rpc_port: TESTNET_RPC_PORT,
            seeds: PUBLIC_SEED_HOSTS.iter().map(|s| (*s).to_string()).collect(),
            dns_seeds: DNS_SEED_HOSTS.iter().map(|s| (*s).to_string()).collect(),
            faucet_url: "https://faucet.testnet.kostacon.org".to_string(),
            explorer_url: "https://explorer.testnet.kostacon.org".to_string(),
        }
    }

    /// Parse the built-in static seeds and DNS seeds into one ordered list.
    /// Static seeds come first so an operator can keep a known anchor even if
    /// the DNS seed is temporarily unavailable.
    pub fn built_in_peers(&self) -> Vec<String> {
        let mut out = Vec::with_capacity(self.seeds.len() + self.dns_seeds.len());
        for seed in self.seeds.iter().chain(self.dns_seeds.iter()) {
            if !out.contains(seed) {
                out.push(seed.clone());
            }
        }
        out
    }

    /// Bootstrap peers for the daemon: an explicit operator override
    /// (`KOSTACON_TESTNET_SEEDS`) wins, otherwise the built-in list is used.
    /// This is what makes `kostacond --network testnet` work without a manual
    /// `--seed`.
    pub fn bootstrap_peers(&self) -> Vec<String> {
        match std::env::var(TESTNET_SEEDS_ENV) {
            Ok(value) if !value.trim().is_empty() => parse_seed_list(&value),
            _ => self.built_in_peers(),
        }
    }

    /// Pure helper used by tests and deployment tooling.
    pub fn bootstrap_peers_with_override(&self, override_value: Option<&str>) -> Vec<String> {
        match override_value {
            Some(value) if !value.trim().is_empty() => parse_seed_list(value),
            _ => self.built_in_peers(),
        }
    }

    /// Validate the local configuration shape without performing DNS I/O.
    pub fn validate(&self) -> Result<(), String> {
        if self.network != "testnet" {
            return Err(format!(
                "unsupported network '{}': v0.7.0 is testnet-only",
                self.network
            ));
        }
        if self.seeds.is_empty() && self.dns_seeds.is_empty() {
            return Err("testnet configuration has no seeds or DNS seeds".to_string());
        }
        for seed in self.seeds.iter().chain(self.dns_seeds.iter()) {
            validate_seed(seed)?;
        }
        if self.p2p_port == 0 || self.rpc_port == 0 {
            return Err("testnet ports must be non-zero".to_string());
        }
        Ok(())
    }
}

impl Default for TestnetConfig {
    fn default() -> Self {
        Self::public()
    }
}

/// Split a comma/semicolon/whitespace/newline separated list of `host:port`
/// seeds, dropping empties and duplicates while preserving order.
pub fn parse_seed_list(value: &str) -> Vec<String> {
    let mut out = Vec::new();
    for part in value.split(|c: char| c == ',' || c == ';' || c.is_whitespace()) {
        let part = part.trim();
        if !part.is_empty() && !out.iter().any(|s| s == part) {
            out.push(part.to_string());
        }
    }
    out
}

/// Validate a seed as `host:port` (or `[v6]:port`) without resolving it.
pub fn validate_seed(seed: &str) -> Result<(), String> {
    let seed = seed.trim();
    if seed.is_empty() || seed.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err(format!("invalid testnet seed '{seed}'"));
    }
    let (host, port) = if let Some(rest) = seed.strip_prefix('[') {
        let (host, tail) = rest
            .split_once(']')
            .ok_or_else(|| format!("invalid IPv6 seed '{seed}'"))?;
        let port = tail
            .strip_prefix(':')
            .ok_or_else(|| format!("seed '{seed}' needs a port"))?;
        (host, port)
    } else {
        let (host, port) = seed
            .rsplit_once(':')
            .ok_or_else(|| format!("seed '{seed}' needs host:port"))?;
        (host, port)
    };
    if host.is_empty() || host.contains(char::is_whitespace) {
        return Err(format!("invalid host in seed '{seed}'"));
    }
    let port: u16 = port
        .parse()
        .map_err(|_| format!("invalid port in seed '{seed}'"))?;
    if port == 0 {
        return Err(format!("port must be non-zero in seed '{seed}'"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn public_defaults_are_testnet_only_and_valid_shape() {
        let cfg = TestnetConfig::public();
        assert_eq!(cfg.network, "testnet");
        assert_eq!(cfg.seeds.len(), 3);
        assert_eq!(cfg.dns_seeds.len(), 1);
        cfg.validate().unwrap();
        assert_eq!(cfg.protocol_version, "0.7.0");
    }

    #[test]
    fn built_in_peers_are_ordered_and_deduplicated() {
        let cfg = TestnetConfig::public();
        let peers = cfg.built_in_peers();
        assert_eq!(peers.len(), 4);
        assert_eq!(peers[0], "seed1.testnet.kostacon.org:18080");
        assert_eq!(peers[3], "seed.testnet.kostacon.org:18080");
    }

    #[test]
    fn env_override_parses_and_deduplicates() {
        let cfg = TestnetConfig::public();
        let peers = cfg.bootstrap_peers_with_override(Some(
            "node-a:18080, node-b:18080;node-a:18080\nnode-c:18080",
        ));
        assert_eq!(peers, vec!["node-a:18080", "node-b:18080", "node-c:18080"]);
    }

    #[test]
    fn empty_override_falls_back_to_builtin() {
        let cfg = TestnetConfig::public();
        assert_eq!(
            cfg.bootstrap_peers_with_override(Some("   ")),
            cfg.built_in_peers()
        );
        assert_eq!(
            cfg.bootstrap_peers_with_override(None),
            cfg.built_in_peers()
        );
    }

    #[test]
    fn seed_validation_rejects_bad_shapes() {
        assert!(validate_seed("seed1.testnet.kostacon.org:18080").is_ok());
        assert!(validate_seed("[2001:db8::1]:18080").is_ok());
        for bad in [
            "",
            "host",
            ":18080",
            "host:0",
            "host:notaport",
            "ho st:1",
            "host:99999",
        ] {
            assert!(validate_seed(bad).is_err(), "accepted {bad:?}");
        }
    }

    #[test]
    fn validate_rejects_other_networks_and_empty_seed_sets() {
        let mut cfg = TestnetConfig::public();
        cfg.network = "mainnet".into();
        assert!(cfg.validate().unwrap_err().contains("testnet-only"));
        let mut cfg = TestnetConfig::public();
        cfg.seeds.clear();
        cfg.dns_seeds.clear();
        assert!(cfg.validate().is_err());
    }

    #[test]
    fn environment_override_is_read_at_runtime() {
        let cfg = TestnetConfig::public();
        let previous = std::env::var(TESTNET_SEEDS_ENV).ok();
        std::env::set_var(TESTNET_SEEDS_ENV, "127.0.0.1:28080,127.0.0.1:28081");
        assert_eq!(
            cfg.bootstrap_peers(),
            vec!["127.0.0.1:28080", "127.0.0.1:28081"]
        );
        match previous {
            Some(v) => std::env::set_var(TESTNET_SEEDS_ENV, v),
            None => std::env::remove_var(TESTNET_SEEDS_ENV),
        }
    }
}
