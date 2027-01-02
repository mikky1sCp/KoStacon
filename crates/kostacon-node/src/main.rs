//! `kostacond` — KoStacon full node daemon (software v0.8.0, protocol v0.7.0).
//!
//! Wires together: embedded genesis, SQLite storage (schema v4, with explicit
//! in-place v3 -> v4 and archival v2 -> v4 migration via `--migrate-storage`),
//! chain service (CLSAG rings,
//! Bulletproofs, LWMA / cost-aware LWMA, persistent finality halt, fee-tiered
//! mempool), embedded wallet (BIP39 seed, subaddresses, Argon2id +
//! AES-256-GCM at rest by default), P2P network (headers-first sync,
//! Dandelion++ with epochs and per-hop p_fluff, SPV proofs, optional cover
//! traffic, optional Tor SOCKS5 transport for `.onion` peers) and JSON-RPC API
//! v4 (v3 requests accepted) over HTTP/1.1 or TLS (rustls, feature `tls`).
//!
//! Build/run:
//! ```text
//! KOSTACOND_WALLET_PASSWORD=... KOSTACOND_RPC_TOKEN=... \
//!     cargo run --offline -p kostacon-node --bin kostacond -- \
//!     --datadir node-a --listen 127.0.0.1:18080 --rpc 127.0.0.1:18081
//! cargo run --offline -p kostacon-node --features pouw --bin kostacond -- \
//!     --datadir node-pouw --config node.toml   # consensus = "pouw"
//! ```
//!
//! Consensus engine selection:
//! * `consensus = "pow"` (default): SHA-256 PoW with LWMA difficulty;
//! * `consensus = "pouw"`: matmul Proof-of-Useful-Work (GF(2^31-1), 32x32
//!   matrices, Blake3 root/target, cost-aware LWMA). Requires the binary to be
//!   built with `--features pouw`; requesting it without the feature is an
//!   explicit startup error.
//!
//! Wallet encryption:
//! * By default a wallet password is REQUIRED: read from
//!   `KOSTACOND_WALLET_PASSWORD` (never from the command line). New wallets are
//!   written encrypted with Argon2id (m=64 MiB, t=3, p=4) + AES-256-GCM.
//! * `--no-encryption` explicitly opts into a plaintext development wallet
//!   and prints a warning. Not for production or real value.

#![forbid(unsafe_code)]

use kostacon_core::consensus::ConsensusEngine;
use kostacon_net::network::{NetworkConfig, NodeApi};
use kostacon_net::transport::TransportChoice;
use kostacon_net::Network;
use kostacon_node::genesis::genesis_block;
use kostacon_node::rpc_backend::NodeRpcBackend;
#[cfg(feature = "cover_traffic")]
use kostacon_node::service::COVER_TRAFFIC_RESERVE;
use kostacon_node::service::{select_engine, NodeService, AGENT, COVER_TRAFFIC_AMOUNT};
use kostacon_rpc::{RateLimitConfig, RpcConfig, RpcServer, TlsConfig};
use kostacon_storage::SqliteStorage;
use kostacon_testnet::TestnetConfig;
use std::io::Write;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

const USAGE_HEADER: &str = concat!(
    "kostacond ",
    env!("CARGO_PKG_VERSION"),
    " - KoStacon private blockchain full node (TESTNET ONLY, unaudited)"
);
const USAGE_TAIL: &str = "

USAGE:
    kostacond [OPTIONS]
    KOSTACOND_WALLET_PASSWORD=... kostacond [OPTIONS]

OPTIONS:
    -d, --datadir <DIR>          Data directory for chain.sqlite and wallet.json
                                 [default: kostacond-data]
    -c, --config <FILE>          Simple `key = value` config file (see docs/TESTNET.md).
                                 CLI flags override config values.
        --network <NAME>         Network preset: `testnet` or `local` (default `local`).
                                 `testnet` supplies built-in seed/DNS-seed peers and a
                                 separate default datadir, so no --seed is needed.
                                 `mainnet` is not available in v0.7.0. The operator
                                 override KOSTACON_TESTNET_SEEDS replaces the built-in
                                 seed list (used by the local testnet rehearsal).
    -l, --listen <ADDR>          P2P listen address [default: 127.0.0.1:18080]
    -r, --rpc <ADDR>             JSON-RPC listen address [default: 127.0.0.1:18081]
    -s, --seed <ADDR>            Anchor/seed peer address; may be repeated
                                 (aliases: --peer, --connect, --addnode). With
                                 `--transport tor`, `.onion:port` seeds are dialed
                                 through the SOCKS5 proxy.
        --consensus <NAME>       Consensus engine: \"pow\" (default) or \"pouw\"
                                 (pouw requires a binary built with --features pouw)
        --transport <NAME>       P2P transport: \"tcp\" (default) or \"tor\"
                                 (tor requires a binary built with --features tor)
        --tor-proxy <ADDR>       SOCKS5 proxy for the tor transport
                                 [default: $KOSTACON_TOR_PROXY or 127.0.0.1:9050]
        --max-outbound <N>       Maximum outbound P2P connections [default: 8]
        --max-inbound <N>        Maximum inbound P2P connections [default: 64]
        --max-outbound-per-ip <N> Outbound connections per remote IP [default: 4]
        --stem-hops <N>          Dandelion++ stem hops before fluff [default: 4]
        --per-hop-fluff <PCT>    Dandelion++ per-hop fluff probability 0..=100 [default: 10]
        --fluff-probability <PCT> Local-origin immediate fluff probability 0..=100 [default: 10]
        --epoch-secs <N>         Dandelion++ epoch time limit in seconds [default: 600]
        --epoch-blocks <N>       Dandelion++ epoch block limit, 0 disables [default: 300]
        --no-dandelion           Disable Dandelion++ (transactions fluff directly)
        --cover-traffic          Enable optional cover traffic (self-transfers, default OFF;
                                 requires a binary built with --features cover_traffic)
        --cover-traffic-interval <SECS>  Cover traffic period [default: 60]
        --cover-traffic-amount-atomic <N>  Value moved by each cover self-transfer,
                                 in atomic units (1 KST = 100000000) [default: 100000000]
        --no-encryption          Explicitly allow a PLAINTEXT wallet file (dev only;
                                 prints a warning). By default KOSTACOND_WALLET_PASSWORD
                                 is required.
        --tls-cert <PEM>         Enable TLS for JSON-RPC (needs --tls-key and the `tls` feature)
        --tls-key <PEM>          TLS server private key (PEM)
        --tls-client-ca <PEM>    CA bundle to verify client certificates (mTLS)
        --require-mtls-admin     Require a verified client certificate for admin RPC methods
        --rpc-rate-limit <N>     RPC requests/second per IP; 0 disables [default: 100]
        --rpc-burst <N>          RPC burst per IP [default: 200]
        --migrate-storage        Migrate chain.sqlite: v3 -> v4 in place (chain data kept),
                         or v2 -> v4 by archiving v2 tables (resync required).
                                 and exit
    -h, --help                   Print help
    -V, --version                Print version

ENVIRONMENT:
    KOSTACOND_WALLET_PASSWORD    Password for the encrypted wallet file (Argon2id +
                                 AES-256-GCM). REQUIRED unless --no-encryption is given.
                                 Never passed on the command line or logged.
    KOSTACOND_RPC_TOKEN          Bearer token required for POST /, GET /metrics and
                                 GET /ready. GET /health stays unauthenticated.
    KOSTACON_TOR_PROXY           Default SOCKS5 proxy address for --transport tor.
    KOSTACON_TESTNET_SEEDS       Comma/space-separated host:port list that replaces
                                 the built-in testnet seed list (deployment/local rehearsal).

CONFIG FILE KEYS (`key = value`, # comments):
    network, datadir, listen, rpc, seeds = [\"addr\", ...], consensus, transport, tor_proxy,
    max_outbound, max_inbound, max_outbound_per_ip, dandelion_enabled, stem_hops,
    fluff_probability_percent, per_hop_fluff_probability_percent, epoch_secs,
    epoch_blocks, cover_traffic, cover_traffic_interval_secs, tls_cert, tls_key,
    tls_client_ca, require_mtls_admin, rpc_rate_limit, rpc_burst
    (Secrets are never read from the config file: only from the environment.)

FEATURES:
    pow (default)     SHA-256 PoW consensus engine with LWMA difficulty.
    pouw              Matmul Proof-of-Useful-Work engine (GF(2^31-1), 32x32,
                      Blake3 root/target, cost-aware LWMA).
    tor               SOCKS5 transport for .onion peers (local tor/arti proxy).
    tls               TLS 1.2/1.3 for JSON-RPC via rustls (+ optional mTLS).
    cover_traffic     Opt-in cover-traffic self-transfer emitter (default off).

PRIVACY: the default wallet file is encrypted. `--no-encryption` stores the seed
in plaintext for development only. The network is a test network; do not use it
with real value.
";
fn usage() -> String {
    format!("{USAGE_HEADER}{USAGE_TAIL}")
}

#[derive(Clone)]
struct Cli {
    datadir: PathBuf,
    /// Network preset selected by `--network` / `network = ...`.
    network_name: Option<String>,
    /// True when the user explicitly chose a datadir.
    datadir_explicit: bool,
    /// True when the user supplied at least one explicit seed.
    seeds_explicit: bool,
    listen: String,
    rpc: String,
    seeds: Vec<String>,
    network: NetworkConfig,
    consensus: String,
    tls_cert: Option<PathBuf>,
    tls_key: Option<PathBuf>,
    tls_client_ca: Option<PathBuf>,
    require_mtls_admin: bool,
    rpc_rate_limit: u32,
    rpc_burst: u32,
    no_encryption: bool,
    cover_traffic: bool,
    cover_traffic_interval: Duration,
    /// Value moved by each cover self-transfer, in atomic units.
    cover_traffic_amount: u64,
    migrate_storage: bool,
    config_path: Option<PathBuf>,
}

impl Cli {
    fn defaults() -> Self {
        Self {
            datadir: PathBuf::from("kostacond-data"),
            network_name: None,
            datadir_explicit: false,
            seeds_explicit: false,
            listen: "127.0.0.1:18080".to_string(),
            rpc: "127.0.0.1:18081".to_string(),
            seeds: Vec::new(),
            network: NetworkConfig::default(),
            consensus: "pow".to_string(),
            tls_cert: None,
            tls_key: None,
            tls_client_ca: None,
            require_mtls_admin: false,
            rpc_rate_limit: RateLimitConfig::default().max_requests_per_second,
            rpc_burst: RateLimitConfig::default().burst,
            no_encryption: false,
            cover_traffic: false,
            cover_traffic_interval: Duration::from_secs(60),
            cover_traffic_amount: COVER_TRAFFIC_AMOUNT,
            migrate_storage: false,
            config_path: None,
        }
    }
}

fn parse_u32_arg(name: &str, v: &str) -> Result<u32, String> {
    v.trim()
        .parse::<u32>()
        .map_err(|_| format!("{name} expects a non-negative integer, got '{v}'"))
}

fn parse_u64_arg(name: &str, v: &str) -> Result<u64, String> {
    v.trim()
        .parse::<u64>()
        .map_err(|_| format!("{name} expects a non-negative integer, got '{v}'"))
}

fn parse_bool_arg(name: &str, v: &str) -> Result<bool, String> {
    match v.trim().to_ascii_lowercase().as_str() {
        "true" | "1" | "yes" | "on" => Ok(true),
        "false" | "0" | "no" | "off" => Ok(false),
        _ => Err(format!("{name} expects a boolean (true/false), got '{v}'")),
    }
}

fn parse_percent_arg(name: &str, v: &str) -> Result<u8, String> {
    let n = parse_u32_arg(name, v)?;
    if n > 100 {
        return Err(format!("{name} must be in 0..=100, got {n}"));
    }
    Ok(n as u8)
}

fn default_tor_proxy() -> String {
    std::env::var("KOSTACON_TOR_PROXY")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| TransportChoice::DEFAULT_TOR_PROXY.to_string())
}

fn strip_quotes(v: &str) -> String {
    let t = v.trim();
    if t.len() >= 2
        && ((t.starts_with('"') && t.ends_with('"')) || (t.starts_with('\'') && t.ends_with('\'')))
    {
        t[1..t.len() - 1].to_string()
    } else {
        t.to_string()
    }
}

fn parse_list(v: &str, key: &str) -> Result<Vec<String>, String> {
    let t = v.trim();
    let inner = t
        .strip_prefix('[')
        .and_then(|x| x.strip_suffix(']'))
        .ok_or_else(|| format!("config key '{key}' expects a list like [\"a\", \"b\"]"))?;
    let mut out = Vec::new();
    for part in inner.split(',') {
        let item = strip_quotes(part);
        if !item.trim().is_empty() {
            out.push(item.trim().to_string());
        }
    }
    Ok(out)
}

/// Apply one `key = value` setting (shared by the config file and CLI flags
/// that map 1:1 to config keys).
fn apply_setting(cli: &mut Cli, key: &str, value: &str) -> Result<(), String> {
    match key {
        "network" => {
            let v = strip_quotes(value).trim().to_ascii_lowercase();
            match v.as_str() {
                "testnet" => cli.network_name = Some("testnet".to_string()),
                "local" | "default" | "devnet" => cli.network_name = Some("local".to_string()),
                "mainnet" => {
                    return Err("network 'mainnet' is not available: v0.7.0 is testnet-only".into())
                }
                other => {
                    return Err(format!(
                        "network must be 'testnet' or 'local', got '{other}'"
                    ))
                }
            }
        }
        "datadir" => {
            cli.datadir = PathBuf::from(strip_quotes(value));
            cli.datadir_explicit = true;
        }
        "listen" => cli.listen = strip_quotes(value),
        "rpc" => cli.rpc = strip_quotes(value),
        "seeds" | "seed" => {
            let list = parse_list(value, key)?;
            cli.seeds.extend(list);
            cli.seeds_explicit = true;
        }
        "consensus" => {
            let v = strip_quotes(value).trim().to_ascii_lowercase();
            if v != "pow" && v != "pouw" {
                return Err(format!(
                    "consensus must be \"pow\" or \"pouw\", got '{v}' (key '{key}')"
                ));
            }
            cli.consensus = v;
        }
        "transport" => {
            let v = strip_quotes(value).trim().to_ascii_lowercase();
            match v.as_str() {
                "tcp" => cli.network.transport = TransportChoice::Tcp,
                "tor" => {
                    cli.network.transport = TransportChoice::Tor {
                        proxy_addr: default_tor_proxy(),
                    }
                }
                other => {
                    return Err(format!(
                        "transport must be \"tcp\" or \"tor\", got '{other}' (key '{key}')"
                    ))
                }
            }
        }
        "tor_proxy" => {
            let addr = strip_quotes(value);
            if addr.trim().is_empty() {
                return Err("tor_proxy must not be empty".into());
            }
            cli.network.transport = TransportChoice::Tor {
                proxy_addr: addr.trim().to_string(),
            };
        }
        "max_outbound" => cli.network.max_outbound = parse_u32_arg(key, value)? as usize,
        "max_inbound" => cli.network.max_inbound = parse_u32_arg(key, value)? as usize,
        "max_outbound_per_ip" => {
            cli.network.max_outbound_per_ip = parse_u32_arg(key, value)? as usize
        }
        "dandelion_enabled" => cli.network.dandelion.enabled = parse_bool_arg(key, value)?,
        "stem_hops" => {
            let hops = parse_u32_arg(key, value)?;
            if hops > u8::MAX as u32 {
                return Err(format!("{key} must be <= 255"));
            }
            cli.network.dandelion.stem_hops = hops as u8;
        }
        "fluff_probability_percent" => {
            cli.network.dandelion.fluff_probability_percent = parse_percent_arg(key, value)?
        }
        "per_hop_fluff_probability_percent" => {
            cli.network.dandelion.per_hop_fluff_probability_percent = parse_percent_arg(key, value)?
        }
        "epoch_secs" => {
            let n = parse_u64_arg(key, value)?;
            if n == 0 {
                return Err(format!("{key} must be >= 1"));
            }
            cli.network.dandelion.epoch_secs = n;
        }
        "epoch_blocks" => cli.network.dandelion.epoch_blocks = parse_u64_arg(key, value)?,
        "cover_traffic" => cli.cover_traffic = parse_bool_arg(key, value)?,
        "cover_traffic_interval_secs" => {
            let n = parse_u64_arg(key, value)?;
            if n == 0 {
                return Err(format!("{key} must be >= 1"));
            }
            cli.cover_traffic_interval = Duration::from_secs(n);
        }
        "cover_traffic_amount_atomic" => {
            cli.cover_traffic_amount = parse_u64_arg(key, value)?;
        }
        "tls_cert" => cli.tls_cert = Some(PathBuf::from(strip_quotes(value))),
        "tls_key" => cli.tls_key = Some(PathBuf::from(strip_quotes(value))),
        "tls_client_ca" => cli.tls_client_ca = Some(PathBuf::from(strip_quotes(value))),
        "require_mtls_admin" => cli.require_mtls_admin = parse_bool_arg(key, value)?,
        "rpc_rate_limit" => cli.rpc_rate_limit = parse_u32_arg(key, value)?,
        "rpc_burst" => cli.rpc_burst = parse_u32_arg(key, value)?,
        other => return Err(format!("unknown config key '{other}'")),
    }
    Ok(())
}

fn load_config_file(path: &std::path::Path, cli: &mut Cli) -> Result<(), String> {
    let text = std::fs::read_to_string(path)
        .map_err(|e| format!("read config {}: {e}", path.display()))?;
    for (idx, raw) in text.lines().enumerate() {
        // Strip `#` comments only when outside quotes (simple heuristic).
        let mut line = String::new();
        let mut in_double = false;
        let mut in_single = false;
        for ch in raw.chars() {
            match ch {
                '"' if !in_single => in_double = !in_double,
                '\'' if !in_double => in_single = !in_single,
                '#' if !in_double && !in_single => break,
                c => line.push(c),
            }
        }
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let (key, value) = line.split_once('=').ok_or_else(|| {
            format!(
                "config {}:{}: expected `key = value`, got '{line}'",
                path.display(),
                idx + 1
            )
        })?;
        let key = key.trim().to_ascii_lowercase().replace('-', "_");
        apply_setting(cli, &key, value.trim())
            .map_err(|e| format!("config {}:{}: {e}", path.display(), idx + 1))?;
    }
    Ok(())
}

const VALUE_FLAGS: &[&str] = &[
    "--datadir",
    "--config",
    "--listen",
    "--rpc",
    "--seed",
    "--peer",
    "--connect",
    "--addnode",
    "--max-outbound",
    "--max-inbound",
    "--max-outbound-per-ip",
    "--stem-hops",
    "--per-hop-fluff",
    "--fluff-probability",
    "--epoch-secs",
    "--epoch-blocks",
    "--consensus",
    "--network",
    "--transport",
    "--tor-proxy",
    "--cover-traffic-interval",
    "--tls-cert",
    "--tls-key",
    "--tls-client-ca",
    "--rpc-rate-limit",
    "--rpc-burst",
];

fn canonical_flag(flag: &str) -> &str {
    match flag {
        "-d" => "--datadir",
        "-c" => "--config",
        "-l" => "--listen",
        "-r" => "--rpc",
        "-s" => "--seed",
        "-a" => "--addnode",
        other => other,
    }
}

fn apply_flag(cli: &mut Cli, flag: &str, value: Option<&str>) -> Result<(), String> {
    let flag = canonical_flag(flag);
    let val =
        || -> Result<&str, String> { value.ok_or_else(|| format!("{flag} requires a value")) };
    match flag {
        "--datadir" => {
            cli.datadir = PathBuf::from(val()?);
            cli.datadir_explicit = true;
        }
        "--config" => cli.config_path = Some(PathBuf::from(val()?)),
        "--listen" => cli.listen = val()?.to_string(),
        "--rpc" => cli.rpc = val()?.to_string(),
        "--seed" | "--peer" | "--connect" | "--addnode" => {
            for part in val()?.split(',') {
                let part = part.trim();
                if !part.is_empty() {
                    cli.seeds.push(part.to_string());
                }
            }
            cli.seeds_explicit = true;
        }
        "--max-outbound" => cli.network.max_outbound = parse_u32_arg(flag, val()?)? as usize,
        "--max-inbound" => cli.network.max_inbound = parse_u32_arg(flag, val()?)? as usize,
        "--max-outbound-per-ip" => {
            cli.network.max_outbound_per_ip = parse_u32_arg(flag, val()?)? as usize
        }
        "--stem-hops" => apply_setting(cli, "stem_hops", val()?)?,
        "--per-hop-fluff" | "--per-hop-fluff-probability" => {
            apply_setting(cli, "per_hop_fluff_probability_percent", val()?)?
        }
        "--fluff-probability" => apply_setting(cli, "fluff_probability_percent", val()?)?,
        "--epoch-secs" => apply_setting(cli, "epoch_secs", val()?)?,
        "--epoch-blocks" => apply_setting(cli, "epoch_blocks", val()?)?,
        "--consensus" => apply_setting(cli, "consensus", val()?)?,
        "--network" => apply_setting(cli, "network", val()?)?,
        "--transport" => apply_setting(cli, "transport", val()?)?,
        "--tor-proxy" => apply_setting(cli, "tor_proxy", val()?)?,
        "--cover-traffic-interval" => apply_setting(cli, "cover_traffic_interval_secs", val()?)?,
        "--cover-traffic-amount-atomic" => {
            apply_setting(cli, "cover_traffic_amount_atomic", val()?)?
        }
        "--tls-cert" => apply_setting(cli, "tls_cert", val()?)?,
        "--tls-key" => apply_setting(cli, "tls_key", val()?)?,
        "--tls-client-ca" => apply_setting(cli, "tls_client_ca", val()?)?,
        "--rpc-rate-limit" => apply_setting(cli, "rpc_rate_limit", val()?)?,
        "--rpc-burst" => apply_setting(cli, "rpc_burst", val()?)?,
        "--no-dandelion" => cli.network.dandelion.enabled = false,
        "--no-encryption" => cli.no_encryption = true,
        "--cover-traffic" => cli.cover_traffic = true,
        "--require-mtls-admin" => cli.require_mtls_admin = true,
        "--migrate-storage" => cli.migrate_storage = true,
        other => return Err(format!("unknown argument: {other}")),
    }
    Ok(())
}

fn parse_args() -> Result<Option<Cli>, String> {
    let raw: Vec<String> = std::env::args().skip(1).collect();
    for a in &raw {
        if a == "-h" || a == "--help" {
            print!("{}", usage());
            return Ok(None);
        }
        if a == "-V" || a == "--version" {
            println!("kostacond {}", env!("CARGO_PKG_VERSION"));
            return Ok(None);
        }
    }

    // Pass 1: locate `--config` / `-c` so the file becomes the base layer.
    let mut cli = Cli::defaults();
    let mut i = 0;
    while i < raw.len() {
        let a = &raw[i];
        let cfg_path = if a == "--config" || a == "-c" {
            Some(raw.get(i + 1).cloned().ok_or("--config requires a value")?)
        } else {
            a.strip_prefix("--config=").map(|v| v.to_string())
        };
        if let Some(p) = cfg_path {
            let path = PathBuf::from(p);
            cli.config_path = Some(path.clone());
            load_config_file(&path, &mut cli)?;
        }
        i += 1;
    }

    // Pass 2: CLI flags override config file values.
    let mut i = 0;
    while i < raw.len() {
        let a = &raw[i];
        if a == "--config" || a == "-c" {
            i += 2;
            continue;
        }
        if a.starts_with("--config=") {
            i += 1;
            continue;
        }
        if VALUE_FLAGS.contains(&a.as_str())
            || matches!(a.as_str(), "-d" | "-l" | "-r" | "-s" | "-a")
        {
            let v = raw
                .get(i + 1)
                .ok_or_else(|| format!("{a} requires a value"))?;
            apply_flag(&mut cli, a, Some(v)).map_err(|e| format!("{e}\n\n{}", usage()))?;
            i += 2;
            continue;
        }
        if a.starts_with("--") {
            if let Some((flag, value)) = a.split_once('=') {
                apply_flag(&mut cli, flag, Some(value))
                    .map_err(|e| format!("{e}\n\n{}", usage()))?;
            } else {
                apply_flag(&mut cli, a, None).map_err(|e| format!("{e}\n\n{}", usage()))?;
            }
            i += 1;
            continue;
        }
        return Err(format!("unknown argument: {a}\n\n{}", usage()));
    }

    apply_network_preset(&mut cli)?;
    if cli.network.max_outbound == 0 {
        return Err("--max-outbound must be at least 1".into());
    }
    if cli.network.max_outbound_per_ip == 0 {
        return Err("--max-outbound-per-ip must be at least 1".into());
    }
    Ok(Some(cli))
}

/// Apply the selected network preset after config-file and CLI parsing.
/// Explicit `--seed`/`seeds` values always win; otherwise `--network testnet`
/// fills the built-in/DNS seed list (or the KOSTACON_TESTNET_SEEDS override).
fn apply_network_preset(cli: &mut Cli) -> Result<(), String> {
    if cli.network_name.as_deref() != Some("testnet") {
        return Ok(());
    }
    let preset = TestnetConfig::public();
    preset
        .validate()
        .map_err(|error| format!("invalid built-in testnet configuration: {error}"))?;
    if preset.protocol_version != kostacon_core::params::PROTOCOL_VERSION {
        return Err(format!(
            "testnet preset protocol {} does not match binary protocol {}; refusing to start",
            preset.protocol_version,
            kostacon_core::params::PROTOCOL_VERSION
        ));
    }
    if !cli.datadir_explicit {
        cli.datadir = PathBuf::from("kostacond-testnet-data");
    }
    if !cli.seeds_explicit {
        cli.seeds = preset.bootstrap_peers();
    }
    Ok(())
}

fn run() -> Result<(), String> {
    let Some(cli) = parse_args()? else {
        return Ok(());
    };
    std::fs::create_dir_all(&cli.datadir)
        .map_err(|e| format!("create data dir {}: {e}", cli.datadir.display()))?;
    let db_path = cli.datadir.join("chain.sqlite");
    let wallet_path = cli.datadir.join("wallet.json");

    // Explicit storage schema migration (see docs/MIGRATION.md):
    // * v3 -> v4 (v0.5.x -> v0.6.0): additive, in place, chain data preserved;
    // * v2 -> v3 (v0.2.0 -> current): archives old tables, chain resync needed.
    if cli.migrate_storage {
        if let Ok(report) = SqliteStorage::migrate_v3_to_v4(&db_path) {
            println!(
                "storage migration complete (schema v3 -> v4): {}",
                db_path.display()
            );
            println!("  blocks preserved:         {}", report.blocks_preserved);
            println!(
                "  transactions preserved:   {}",
                report.transactions_preserved
            );
            println!("  outputs preserved:        {}", report.outputs_preserved);
            println!(
                "  key images preserved:     {}",
                report.key_images_preserved
            );
            println!(
                "  finality halt preserved:  {}",
                report.finality_halt_preserved
            );
            println!(
                "  mempool table created:    {}",
                report.mempool_table_created
            );
            println!(
                "  peer_scores table created: {}",
                report.peer_scores_table_created
            );
            println!("  note: chain data preserved; no resync required.");
            return Ok(());
        }
        let report = SqliteStorage::migrate_v2_to_v3(&db_path)
            .map_err(|e| format!("migrate storage {}: {e}", db_path.display()))?;
        println!("storage migration complete: {}", db_path.display());
        println!("  archived blocks:          {}", report.archived_blocks);
        println!(
            "  archived transactions:    {}",
            report.archived_transactions
        );
        println!("  archived canonical rows:  {}", report.archived_canonical);
        println!("  archived outputs:         {}", report.archived_outputs);
        println!("  archived key images:      {}", report.archived_key_images);
        println!(
            "  archived finality halt:   {}",
            report.archived_finality_halt
        );
        println!(
            "  preserved operator keys:  {}",
            if report.preserved_meta_keys.is_empty() {
                "(none)".to_string()
            } else {
                report.preserved_meta_keys.join(", ")
            }
        );
        println!(
            "  note: v3 tables start empty; v2 chain data is preserved under *_v2_archive. \
             Chain data must be re-synced or re-imported (v3 block format binds pouw_root)."
        );
        return Ok(());
    }

    // Wallet password policy (v0.3.0): required by default; plaintext only
    // with an explicit --no-encryption acknowledgement.
    let wallet_password = std::env::var("KOSTACOND_WALLET_PASSWORD")
        .ok()
        .filter(|p| !p.is_empty());
    if cli.no_encryption && wallet_password.is_some() {
        return Err(
            "conflicting options: KOSTACOND_WALLET_PASSWORD is set but --no-encryption was given; \
             unset the password variable or drop --no-encryption"
                .into(),
        );
    }
    if wallet_password.is_none() && !cli.no_encryption {
        return Err(
            "wallet encryption is enabled by default: set KOSTACOND_WALLET_PASSWORD in the environment \
             (never on the command line), or pass --no-encryption to explicitly opt into a PLAINTEXT \
             development wallet (not for production or real value)"
                .into(),
        );
    }
    if cli.no_encryption {
        eprintln!("[wallet] WARNING: --no-encryption given: wallet seed/key material will be stored UNENCRYPTED in {} (development only)", wallet_path.display());
    }
    if cli.cover_traffic && !NodeService::cover_traffic_compiled() {
        return Err(
            "cover traffic requested (--cover-traffic / config cover_traffic = true) but this binary \
             was built without the `cover_traffic` feature (rebuild with --features cover_traffic)"
                .into(),
        );
    }
    if cli.require_mtls_admin && (cli.tls_cert.is_none() || cli.tls_client_ca.is_none()) {
        return Err("--require-mtls-admin needs --tls-cert, --tls-key and --tls-client-ca".into());
    }
    match (&cli.tls_cert, &cli.tls_key) {
        (Some(_), Some(_)) | (None, None) => {}
        _ => return Err("--tls-cert and --tls-key must be given together".into()),
    }
    if cli.tls_client_ca.is_some() && cli.tls_cert.is_none() {
        return Err("--tls-client-ca requires --tls-cert and --tls-key (TLS listener)".into());
    }

    let storage = Arc::new(
        SqliteStorage::open(&db_path)
            .map_err(|e| format!("open storage {}: {e}", db_path.display()))?,
    );
    let engine: Arc<dyn ConsensusEngine> =
        select_engine(Some(&cli.consensus)).map_err(|e| format!("select consensus engine: {e}"))?;
    let genesis = genesis_block();
    let service = NodeService::open_with_wallet_password(
        storage,
        engine,
        genesis,
        cli.datadir.clone(),
        wallet_path.clone(),
        cli.listen.clone(),
        wallet_password.clone(),
    )
    .map_err(|e| format!("open node service: {e}"))?;
    if let Some(record) = service.finality_halt_record() {
        eprintln!(
            "[chain] node is FINALITY-HALTED (restored): {} — see docs/TESTNET.md before calling resetfinalityhalt",
            record.reason
        );
    }

    let rpc_token = std::env::var("KOSTACOND_RPC_TOKEN")
        .ok()
        .filter(|t| !t.is_empty());
    let tls = match (&cli.tls_cert, &cli.tls_key) {
        (Some(cert), Some(key)) => Some(TlsConfig {
            cert_path: cert.clone(),
            key_path: key.clone(),
            client_ca_path: cli.tls_client_ca.clone(),
        }),
        _ => None,
    };
    let rpc_config = RpcConfig {
        auth_token: rpc_token.clone(),
        tls: tls.clone(),
        rate_limit: RateLimitConfig {
            max_requests_per_second: cli.rpc_rate_limit,
            burst: cli.rpc_burst,
        },
        require_mtls_for_admin: cli.require_mtls_admin,
    };
    let backend = Arc::new(NodeRpcBackend::new(service.clone()));
    let rpc_server = RpcServer::start_with_config(&cli.rpc, backend, rpc_config)
        .map_err(|e| format!("start RPC: {e}"))?;

    let mut network_config = cli.network.clone();
    network_config.listen_addr = cli.listen.clone();
    network_config.seed_peers = cli.seeds.clone();
    let api: Arc<dyn NodeApi> = service.clone();
    let network =
        Network::start(network_config.clone(), api).map_err(|e| format!("start P2P: {e}"))?;
    let p2p_addr = network.local_addr();
    service.set_network(&network);
    service.set_listen_addr(&p2p_addr.to_string());

    #[cfg(feature = "cover_traffic")]
    let _cover_thread = if cli.cover_traffic {
        service.set_cover_traffic_amount(cli.cover_traffic_amount);
        let handle = service.start_cover_traffic(cli.cover_traffic_interval);
        eprintln!(
            "[privacy] cover traffic ENABLED: self-transfer of {} atomic every {:?} (reserve {} atomic, aggregate-only logs)",
            cli.cover_traffic_amount, cli.cover_traffic_interval, COVER_TRAFFIC_RESERVE
        );
        Some(handle)
    } else {
        None
    };
    #[cfg(not(feature = "cover_traffic"))]
    let _cover_thread: Option<()> = None;

    println!("{AGENT} started");
    println!("  protocol:   {}", kostacon_core::params::PROTOCOL_VERSION);
    println!("  rpc api:    v{}", kostacon_rpc::RPC_API_VERSION);
    println!(
        "  chain_id:   {}",
        kostacon_crypto::hash::hex_encode(&service.chain_id)
    );
    println!(
        "  network:    {}",
        cli.network_name.as_deref().unwrap_or("local")
    );
    println!("  datadir:    {}", cli.datadir.display());
    println!("  consensus:  {}", service.engine_name());
    println!("  transport:  {}", network.transport_name());
    println!("  p2p listen: {p2p_addr}");
    println!("  rpc url:    {}", rpc_server.url());
    println!(
        "  rpc auth:   {}",
        if rpc_token.is_some() {
            "bearer token required for POST /, GET /metrics, GET /ready"
        } else {
            "disabled (loopback/trusted use)"
        }
    );
    println!(
        "  rpc tls:    {}",
        if rpc_server.tls_enabled() {
            if cli.require_mtls_admin {
                "TLS + client-certificate required for admin methods"
            } else if cli.tls_client_ca.is_some() {
                "TLS (optional client certificates)"
            } else {
                "TLS"
            }
        } else {
            "disabled (plain HTTP)"
        }
    );
    println!(
        "  rpc limit:  {}",
        if cli.rpc_rate_limit == 0 {
            "disabled".to_string()
        } else {
            format!(
                "{} req/s per IP, burst {}",
                cli.rpc_rate_limit, cli.rpc_burst
            )
        }
    );
    println!(
        "  seeds:      {}",
        if cli.seeds.is_empty() {
            "(none)".to_string()
        } else {
            cli.seeds.join(", ")
        }
    );
    println!("  height:     {}", service.height());
    println!(
        "  wallet:     {} ({})",
        wallet_path.display(),
        if wallet_password.is_some() {
            "Argon2id + AES-256-GCM encrypted at rest"
        } else {
            "PLAINTEXT SEED - explicit --no-encryption, dev network only"
        }
    );
    let d = &network_config.dandelion;
    println!(
        "  dandelion:  {} (stem_hops={} p_fluff={}% epoch={}s/{}blocks)",
        if d.enabled { "enabled" } else { "disabled" },
        d.stem_hops,
        d.per_hop_fluff_probability_percent,
        d.epoch_secs,
        d.epoch_blocks
    );
    println!(
        "  cover:      {}",
        if cli.cover_traffic {
            "enabled (self-transfers)"
        } else {
            "off (default)"
        }
    );
    let _ = std::io::stdout().flush();

    loop {
        std::thread::sleep(Duration::from_secs(3600));
        // Reference variables so they stay alive for the process lifetime.
        let _ = &rpc_server;
        let _ = &network;
        let _ = &_cover_thread;
    }
}

fn main() {
    if let Err(e) = run() {
        eprintln!("fatal: {e}");
        std::process::exit(1);
    }
}

#[cfg(test)]
mod network_preset_tests {
    use super::*;

    #[test]
    fn network_setting_accepts_testnet_and_rejects_mainnet() {
        let mut cli = Cli::defaults();
        apply_setting(&mut cli, "network", "testnet").unwrap();
        assert_eq!(cli.network_name.as_deref(), Some("testnet"));
        let mut cli = Cli::defaults();
        let err = apply_setting(&mut cli, "network", "mainnet").unwrap_err();
        assert!(err.contains("testnet-only"));
        let mut cli = Cli::defaults();
        assert!(apply_setting(&mut cli, "network", "regtest").is_err());
    }

    #[test]
    fn testnet_preset_sets_separate_datadir_and_bootstrap_peers() {
        let mut cli = Cli::defaults();
        cli.network_name = Some("testnet".into());
        let previous = std::env::var(kostacon_testnet::config::TESTNET_SEEDS_ENV).ok();
        std::env::remove_var(kostacon_testnet::config::TESTNET_SEEDS_ENV);
        apply_network_preset(&mut cli).unwrap();
        assert_eq!(cli.datadir, PathBuf::from("kostacond-testnet-data"));
        assert_eq!(cli.seeds, TestnetConfig::public().built_in_peers());
        assert!(!cli.seeds.is_empty());
        if let Some(previous) = previous {
            std::env::set_var(kostacon_testnet::config::TESTNET_SEEDS_ENV, previous);
        }
    }

    #[test]
    fn explicit_seed_and_datadir_win_over_the_preset() {
        let mut cli = Cli::defaults();
        cli.network_name = Some("testnet".into());
        cli.datadir = PathBuf::from("my-testnet-node");
        cli.datadir_explicit = true;
        cli.seeds = vec!["127.0.0.1:28080".to_string()];
        cli.seeds_explicit = true;
        apply_network_preset(&mut cli).unwrap();
        assert_eq!(cli.datadir, PathBuf::from("my-testnet-node"));
        assert_eq!(cli.seeds, vec!["127.0.0.1:28080"]);
    }

    #[test]
    fn local_mode_leaves_the_classic_defaults_untouched() {
        let mut cli = Cli::defaults();
        cli.network_name = Some("local".into());
        apply_network_preset(&mut cli).unwrap();
        assert_eq!(cli.datadir, PathBuf::from("kostacond-data"));
        assert!(cli.seeds.is_empty());
    }
}
