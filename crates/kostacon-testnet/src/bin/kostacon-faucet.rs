//! `kostacon-faucet` — rate-limited HTTP faucet for the KoStacon testnet.

#![forbid(unsafe_code)]

use clap::Parser;
use kostacon_testnet::{
    Faucet, FaucetBackend, FaucetConfig, HttpServer, NodeRpcFaucet, ATOMIC_PER_KST,
};
use std::path::PathBuf;
use std::process::ExitCode;

#[derive(Debug, Parser)]
#[command(
    name = "kostacon-faucet",
    version,
    about = "Rate-limited KoStacon testnet faucet (testnet coins only)",
    after_help = "The node named by --rpc must have a funded embedded wallet and its JSON-RPC must be loopback/private. The faucet never holds keys and never exposes the node bearer token. Configure the token only through KOSTACOND_RPC_TOKEN."
)]
struct Cli {
    /// Node JSON-RPC URL (HTTP, private/loopback only)
    #[arg(long, default_value = "http://127.0.0.1:18081")]
    rpc: String,
    /// Faucet HTTP listen address
    #[arg(long, default_value = "127.0.0.1:18082")]
    bind: String,
    /// Amount per grant in atomic units (1 KST = 100000000)
    #[arg(long, default_value_t = kostacon_testnet::faucet::DEFAULT_AMOUNT_ATOMIC)]
    amount_atomic: u64,
    /// Per-address cooldown in seconds
    #[arg(long, default_value_t = kostacon_testnet::faucet::DEFAULT_COOLDOWN_SECS)]
    cooldown_secs: u64,
    /// Sliding one-hour global grant cap; 0 disables it
    #[arg(long, default_value_t = kostacon_testnet::faucet::DEFAULT_MAX_GRANTS_PER_HOUR)]
    max_grants_per_hour: u32,
    /// Blocks to mine after a grant; 0 leaves confirmation to another miner
    #[arg(long, default_value_t = 1)]
    confirm_blocks: u64,
    /// Private persistent rate-limit state file
    #[arg(long)]
    state_file: Option<PathBuf>,
    /// Startup-only: mine this many blocks to the node wallet before serving
    /// (local rehearsal bootstrap; keep 0 for a funded public faucet)
    #[arg(long, default_value_t = 0)]
    bootstrap_blocks: u64,
}

fn default_state_file() -> PathBuf {
    if let Some(path) = std::env::var_os("KOSTACON_FAUCET_STATE") {
        if !path.is_empty() {
            return PathBuf::from(path);
        }
    }
    let home = std::env::var_os("HOME")
        .filter(|value| !value.is_empty())
        .or_else(|| std::env::var_os("USERPROFILE").filter(|value| !value.is_empty()))
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."));
    home.join(".kostacon").join("faucet-state.json")
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    let token = std::env::var("KOSTACOND_RPC_TOKEN")
        .ok()
        .filter(|value| !value.trim().is_empty());
    let mut config = FaucetConfig::new(cli.state_file.unwrap_or_else(default_state_file));
    config.amount_atomic = cli.amount_atomic;
    config.cooldown_secs = cli.cooldown_secs;
    config.max_grants_per_hour = cli.max_grants_per_hour;
    config.confirm_blocks = cli.confirm_blocks;
    let backend = NodeRpcFaucet::new(cli.rpc.trim_end_matches('/'), token);
    if cli.bootstrap_blocks > 0 {
        match backend.generate_blocks(cli.bootstrap_blocks) {
            Ok(hashes) => eprintln!(
                "[bootstrap] mined {} block(s) to the faucet node wallet",
                hashes.len()
            ),
            Err(error) => {
                eprintln!(
                    "fatal: bootstrap mining failed ({} block(s) requested): {error}",
                    cli.bootstrap_blocks
                );
                return ExitCode::from(2);
            }
        }
    }
    let faucet = match Faucet::open(config, backend) {
        Ok(faucet) => faucet,
        Err(error) => {
            eprintln!("fatal: cannot open faucet: {error}");
            return ExitCode::from(2);
        }
    };
    let server = match HttpServer::bind(&cli.bind) {
        Ok(server) => server,
        Err(error) => {
            eprintln!("fatal: cannot bind faucet on {}: {error}", cli.bind);
            return ExitCode::from(2);
        }
    };
    let bind = server.local_addr();
    let amount = faucet.config().amount_atomic;
    eprintln!(
        "kostacon-faucet {} listening on http://{bind} (testnet only; {} KST per grant, cooldown {} s, global cap {}/h, confirm_blocks {})",
        env!("CARGO_PKG_VERSION"),
        amount / ATOMIC_PER_KST,
        faucet.config().cooldown_secs,
        faucet.config().max_grants_per_hour,
        faucet.config().confirm_blocks
    );
    if let Err(error) = server.serve(move |request| faucet.handle_http(request, now())) {
        eprintln!("fatal: faucet server stopped: {error}");
        return ExitCode::FAILURE;
    }
    ExitCode::SUCCESS
}

fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or(0)
}
