//! `kostacond` — KoStacon v0.2.0 full node daemon.
//!
//! Wires together: embedded genesis, SQLite storage (schema v2), chain service
//! (CLSAG rings, Bulletproofs, LWMA, finality-depth halt, fee-tiered mempool),
//! embedded wallet (BIP39 seed, subaddresses, optional AES-256-GCM at rest),
//! P2P network (headers-first sync, Dandelion++, eclipse protections) and
//! JSON-RPC API v2 over HTTP/1.1. Everything is standard library + workspace
//! crates; there is no async runtime and no external service.
//!
//! Build/run:
//! ```text
//! cargo run --offline -p kostacon-node --bin kostacond -- --datadir node-a \
//!     --listen 127.0.0.1:18080 --rpc 127.0.0.1:18081
//! KOSTACOND_WALLET_PASSWORD=... KOSTACOND_RPC_TOKEN=... cargo run --offline \
//!     -p kostacon-node --bin kostacond -- --datadir node-b --seed 127.0.0.1:18080
//! ```
//!
//! Consensus engine selection is a compile-time feature:
//! * default (`pow`): SHA-256 PoW with LWMA difficulty;
//! * `--features pouw` (or `--no-default-features --features pouw`): selects
//!   [`PouwEngine`], which intentionally refuses to start with an explicit
//!   "not implemented in v0.2.0" error. The rest of the node is unaware of
//!   which engine is compiled in; only the `ConsensusEngine` object changes.

use kostacon_core::consensus::ConsensusEngine;
#[cfg(feature = "pouw")]
use kostacon_core::consensus::PouwEngine;
#[cfg(feature = "pow")]
use kostacon_core::consensus::Sha256Pow;
use kostacon_net::network::{DandelionConfig, NetworkConfig, NodeApi};
use kostacon_net::Network;
use kostacon_node::genesis::genesis_block;
use kostacon_node::rpc_backend::NodeRpcBackend;
use kostacon_node::service::{NodeService, AGENT};
use kostacon_rpc::{RpcConfig, RpcServer};
use kostacon_storage::SqliteStorage;
use std::io::Write;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

const USAGE: &str = "\
kostacond 0.2.0 — KoStacon private blockchain full node

USAGE:
    kostacond [OPTIONS]

OPTIONS:
    -d, --datadir <DIR>          Data directory for chain.sqlite and wallet.json
                                 [default: kostacond-data]
    -l, --listen <ADDR>          P2P listen address [default: 127.0.0.1:18080]
    -r, --rpc <ADDR>             JSON-RPC HTTP listen address [default: 127.0.0.1:18081]
    -s, --seed <ADDR>            Anchor/seed peer address; may be repeated
                                 (aliases: --peer, --connect, --addnode)
        --max-outbound <N>       Maximum outbound P2P connections [default: 8]
        --max-inbound <N>        Maximum inbound P2P connections [default: 64]
        --max-outbound-per-ip <N> Outbound connections per remote IP [default: 4]
        --stem-hops <N>          Dandelion++ stem hops before fluff [default: 4]
        --no-dandelion           Disable Dandelion++ (transactions fluff directly)
    -h, --help                   Print help
    -V, --version                Print version

ENVIRONMENT:
    KOSTACOND_WALLET_PASSWORD    Password for an encrypted (AES-256-GCM) wallet file.
                                 When set on first start, the new wallet is created
                                 encrypted. Never passed on the command line.
    KOSTACOND_RPC_TOKEN          Bearer token required for POST / and GET /metrics.
                                 GET /health stays unauthenticated for probes.

FEATURES:
    pow (default)   SHA-256 PoW consensus engine with LWMA difficulty.
    pouw            Proof-of-useful-work placeholder: compiles the wiring but
                    deliberately exits with 'not implemented in v0.2.0'.

PRIVACY: without KOSTACOND_WALLET_PASSWORD the wallet file stores an UNENCRYPTED
seed and prints a warning. The network is a development network; do not use it
with real value.
";

struct Cli {
    datadir: PathBuf,
    listen: String,
    rpc: String,
    seeds: Vec<String>,
    network: NetworkConfig,
}

fn parse_u32_arg(name: &str, v: &str) -> Result<u32, String> {
    v.trim()
        .parse::<u32>()
        .map_err(|_| format!("{name} expects a non-negative integer, got '{v}'"))
}

fn parse_args() -> Result<Option<Cli>, String> {
    let mut cli = Cli {
        datadir: PathBuf::from("kostacond-data"),
        listen: "127.0.0.1:18080".to_string(),
        rpc: "127.0.0.1:18081".to_string(),
        seeds: Vec::new(),
        network: NetworkConfig::default(),
    };
    let mut args = std::env::args().skip(1);
    let mut pending: Vec<(String, Option<String>)> = Vec::new();
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "-h" | "--help" => {
                print!("{USAGE}");
                return Ok(None);
            }
            "-V" | "--version" => {
                println!("kostacond {}", env!("CARGO_PKG_VERSION"));
                return Ok(None);
            }
            "-d" | "--datadir" => {
                let v = args.next().ok_or("--datadir requires a value")?;
                cli.datadir = PathBuf::from(v);
            }
            "-l" | "--listen" => {
                cli.listen = args.next().ok_or("--listen requires a value")?;
            }
            "-r" | "--rpc" => {
                cli.rpc = args.next().ok_or("--rpc requires a value")?;
            }
            "-s" | "--seed" | "--peer" | "--connect" => {
                let v = args.next().ok_or("--seed/--peer requires a value")?;
                for part in v.split(',') {
                    let part = part.trim();
                    if !part.is_empty() {
                        cli.seeds.push(part.to_string());
                    }
                }
            }
            "-a" | "--addnode" => {
                // Bitcoin-style alias for --seed.
                let v = args.next().ok_or("--addnode requires a value")?;
                if !v.trim().is_empty() {
                    cli.seeds.push(v.trim().to_string());
                }
            }
            "--max-outbound" | "--max-inbound" | "--max-outbound-per-ip" | "--stem-hops" => {
                let v = args
                    .next()
                    .ok_or_else(|| format!("{arg} requires a value"))?;
                pending.push((arg.clone(), Some(v)));
            }
            "--no-dandelion" => pending.push((arg.clone(), None)),
            other => {
                let mut handled = true;
                let mut pair: Option<(String, String)> = None;
                for flag in [
                    "--datadir=",
                    "--listen=",
                    "--rpc=",
                    "--seed=",
                    "--peer=",
                    "--connect=",
                    "--addnode=",
                    "--max-outbound=",
                    "--max-inbound=",
                    "--max-outbound-per-ip=",
                    "--stem-hops=",
                ] {
                    if let Some(v) = other.strip_prefix(flag) {
                        pair = Some((flag.trim_end_matches('=').to_string(), v.to_string()));
                        break;
                    }
                }
                if let Some((flag, v)) = pair {
                    match flag.as_str() {
                        "--datadir" => cli.datadir = PathBuf::from(v),
                        "--listen" => cli.listen = v,
                        "--rpc" => cli.rpc = v,
                        "--seed" | "--peer" | "--connect" | "--addnode" => {
                            if !v.trim().is_empty() {
                                cli.seeds.push(v.trim().to_string());
                            }
                        }
                        other => pending.push((other.to_string(), Some(v))),
                    }
                } else {
                    handled = false;
                }
                if !handled {
                    return Err(format!("unknown argument: {other}\n\n{USAGE}"));
                }
            }
        }
    }

    cli.network.listen_addr = cli.listen.clone();
    cli.network.seed_peers = cli.seeds.clone();
    for (flag, value) in pending {
        match flag.as_str() {
            "--no-dandelion" => cli.network.dandelion.enabled = false,
            "--max-outbound" => {
                cli.network.max_outbound =
                    parse_u32_arg(&flag, value.as_deref().unwrap_or(""))? as usize
            }
            "--max-inbound" => {
                cli.network.max_inbound =
                    parse_u32_arg(&flag, value.as_deref().unwrap_or(""))? as usize
            }
            "--max-outbound-per-ip" => {
                cli.network.max_outbound_per_ip =
                    parse_u32_arg(&flag, value.as_deref().unwrap_or(""))? as usize
            }
            "--stem-hops" => {
                let hops = parse_u32_arg(&flag, value.as_deref().unwrap_or(""))?;
                if hops > u8::MAX as u32 {
                    return Err("--stem-hops must be <= 255".into());
                }
                cli.network.dandelion = DandelionConfig {
                    stem_hops: hops as u8,
                    ..cli.network.dandelion.clone()
                };
            }
            _ => {}
        }
    }
    if cli.network.max_outbound == 0 {
        return Err("--max-outbound must be at least 1".into());
    }
    if cli.network.max_outbound_per_ip == 0 {
        return Err("--max-outbound-per-ip must be at least 1".into());
    }
    Ok(Some(cli))
}

/// Select the consensus engine compiled into this binary.
fn select_engine() -> Arc<dyn ConsensusEngine> {
    #[cfg(feature = "pouw")]
    {
        // Feature-gated PoUW placeholder. `PouwEngine::check_supported`
        // returns an explicit "not implemented in v0.2.0" error which
        // `NodeService::open` propagates, so the daemon exits with a clear
        // message instead of pretending to reach consensus.
        eprintln!(
            "[consensus] feature 'pouw' selected: {}",
            kostacon_core::consensus::POUW_NOT_IMPLEMENTED
        );
        Arc::new(PouwEngine)
    }
    #[cfg(all(feature = "pow", not(feature = "pouw")))]
    {
        Arc::new(Sha256Pow)
    }
    #[cfg(not(any(feature = "pow", feature = "pouw")))]
    {
        compile_error!(
            "kostacon-node requires at least one of the 'pow' (default) or 'pouw' features"
        );
    }
}

fn run() -> Result<(), String> {
    let Some(cli) = parse_args()? else {
        return Ok(());
    };
    std::fs::create_dir_all(&cli.datadir)
        .map_err(|e| format!("create data dir {}: {e}", cli.datadir.display()))?;
    let db_path = cli.datadir.join("chain.sqlite");
    let wallet_path = cli.datadir.join("wallet.json");

    let storage = Arc::new(
        SqliteStorage::open(&db_path)
            .map_err(|e| format!("open storage {}: {e}", db_path.display()))?,
    );
    let engine = select_engine();
    let genesis = genesis_block();
    let wallet_password = std::env::var("KOSTACOND_WALLET_PASSWORD")
        .ok()
        .filter(|p| !p.is_empty());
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

    let rpc_token = std::env::var("KOSTACOND_RPC_TOKEN")
        .ok()
        .filter(|t| !t.is_empty());
    let rpc_config = RpcConfig {
        auth_token: rpc_token.clone(),
    };
    let backend = Arc::new(NodeRpcBackend::new(service.clone()));
    let rpc_server = RpcServer::start_with_config(&cli.rpc, backend, rpc_config)
        .map_err(|e| format!("start RPC: {e}"))?;
    let rpc_addr = rpc_server.local_addr();

    let api: Arc<dyn NodeApi> = service.clone();
    let network =
        Network::start(cli.network.clone(), api).map_err(|e| format!("start P2P: {e}"))?;
    let p2p_addr = network.local_addr();
    service.set_network(&network);
    service.set_listen_addr(&p2p_addr.to_string());

    println!("{AGENT} started");
    println!("  protocol:   {}", kostacon_core::params::PROTOCOL_VERSION);
    println!("  rpc api:    v{}", kostacon_rpc::RPC_API_VERSION);
    println!(
        "  chain_id:   {}",
        kostacon_crypto::hash::hex_encode(&service.chain_id)
    );
    println!("  datadir:    {}", cli.datadir.display());
    println!("  p2p listen: {p2p_addr}");
    println!("  rpc url:    http://{rpc_addr}/");
    println!(
        "  rpc auth:   {}",
        if rpc_token.is_some() {
            "bearer token required for POST / and /metrics"
        } else {
            "disabled (loopback/trusted use)"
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
            "AES-256-GCM encrypted at rest"
        } else {
            "PLAINTEXT SEED - dev network only"
        }
    );
    let d = &cli.network.dandelion;
    println!(
        "  dandelion:  {} (stem_hops={} fluff_probability={}%)",
        if d.enabled { "enabled" } else { "disabled" },
        d.stem_hops,
        d.fluff_probability_percent
    );
    let _ = std::io::stdout().flush();

    loop {
        std::thread::sleep(Duration::from_secs(3600));
        // Reference variables so they stay alive for the process lifetime.
        let _ = &rpc_server;
        let _ = &network;
    }
}

fn main() {
    if let Err(e) = run() {
        eprintln!("fatal: {e}");
        std::process::exit(1);
    }
}
