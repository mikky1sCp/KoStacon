//! `kostacond` — KoStacon v0.1.0 full node daemon.
//!
//! Wires together: embedded genesis, SQLite storage, chain service, embedded
//! plaintext wallet, P2P network (TCP + length-prefixed JSON) and JSON-RPC 2.0
//! over HTTP/1.1. Everything is standard library + workspace crates; there is
//! no async runtime and no external service.
//!
//! Example (two nodes, manual):
//! ```text
//! kostacond --datadir node-a --listen 127.0.0.1:18080 --rpc 127.0.0.1:18081
//! kostacond --datadir node-b --listen 127.0.0.1:18090 --rpc 127.0.0.1:18091 \
//!           --seed 127.0.0.1:18080
//! ```

use kostacon_core::consensus::{ConsensusEngine, Sha256Pow};
use kostacon_net::network::{NetworkConfig, NodeApi};
use kostacon_net::Network;
use kostacon_node::genesis::genesis_block;
use kostacon_node::rpc_backend::NodeRpcBackend;
use kostacon_node::service::{NodeService, AGENT};
use kostacon_rpc::RpcServer;
use kostacon_storage::SqliteStorage;
use std::io::Write;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

const USAGE: &str = "\
kostacond 0.1.0 — KoStacon private blockchain full node

USAGE:
    kostacond [OPTIONS]

OPTIONS:
    -d, --datadir <DIR>     Data directory for chain.sqlite and wallet.json
                            [default: kostacond-data]
    -l, --listen <ADDR>     P2P listen address [default: 127.0.0.1:18080]
    -r, --rpc <ADDR>        JSON-RPC HTTP listen address [default: 127.0.0.1:18081]
    -s, --seed <ADDR>       Seed peer address; may be repeated (also --peer, --connect)
    -h, --help              Print help
    -V, --version           Print version

PRIVACY: wallet.json stores an UNENCRYPTED seed. Use filesystem permissions or
disk encryption. Development network only; do not use with real value.
";

struct Cli {
    datadir: PathBuf,
    listen: String,
    rpc: String,
    seeds: Vec<String>,
}

fn parse_args() -> Result<Option<Cli>, String> {
    let mut cli = Cli {
        datadir: PathBuf::from("kostacond-data"),
        listen: "127.0.0.1:18080".to_string(),
        rpc: "127.0.0.1:18081".to_string(),
        seeds: Vec::new(),
    };
    let mut args = std::env::args().skip(1);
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
            other => {
                if let Some(v) = other.strip_prefix("--datadir=") {
                    cli.datadir = PathBuf::from(v);
                } else if let Some(v) = other.strip_prefix("--listen=") {
                    cli.listen = v.to_string();
                } else if let Some(v) = other.strip_prefix("--rpc=") {
                    cli.rpc = v.to_string();
                } else if let Some(v) = other
                    .strip_prefix("--seed=")
                    .or_else(|| other.strip_prefix("--peer="))
                    .or_else(|| other.strip_prefix("--connect="))
                {
                    cli.seeds.push(v.trim().to_string());
                } else {
                    return Err(format!("unknown argument: {other}\n\n{USAGE}"));
                }
            }
        }
    }
    Ok(Some(cli))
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
        SqliteStorage::open(&db_path).map_err(|e| format!("open storage {}: {e}", db_path.display()))?,
    );
    let engine: Arc<dyn ConsensusEngine> = Arc::new(Sha256Pow);
    let genesis = genesis_block();
    let service = NodeService::open(
        storage,
        engine,
        genesis,
        cli.datadir.clone(),
        wallet_path.clone(),
        cli.listen.clone(),
    )
    .map_err(|e| format!("open node service: {e}"))?;

    let backend = Arc::new(NodeRpcBackend::new(service.clone()));
    let rpc_server = RpcServer::start(&cli.rpc, backend).map_err(|e| format!("start RPC: {e}"))?;
    let rpc_addr = rpc_server.local_addr();

    let api: Arc<dyn NodeApi> = service.clone();
    let network = Network::start(
        NetworkConfig {
            listen_addr: cli.listen.clone(),
            seed_peers: cli.seeds.clone(),
        },
        api,
    )
    .map_err(|e| format!("start P2P: {e}"))?;
    let p2p_addr = network.local_addr();
    service.set_network(&network);
    service.set_listen_addr(&p2p_addr.to_string());

    println!("{AGENT} started");
    println!("  chain_id:   {}", kostacon_crypto::hash::hex_encode(&service.chain_id));
    println!("  datadir:    {}", cli.datadir.display());
    println!("  p2p listen: {p2p_addr}");
    println!("  rpc url:    http://{rpc_addr}/");
    println!("  seeds:      {}", if cli.seeds.is_empty() { "(none)".to_string() } else { cli.seeds.join(", ") });
    println!("  height:     {}", service.height());
    println!("  wallet:     {} (PLAINTEXT SEED - dev network only)", wallet_path.display());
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
