//! `kostacon-devnet` — one-command local KoStacon test network.

#![forbid(unsafe_code)]

use clap::{Parser, Subcommand};
use kostacon_devnet::up::parse_amount_kst;
use kostacon_devnet::{
    default_devnet_dir, faucet, status, stop, up, DevnetInfo, DevnetOptions, DevnetStatus,
    FaucetInfo,
};
use kostacon_wallet_core::format_atomic_kst;
use std::io::IsTerminal;
use std::path::PathBuf;
use std::process::ExitCode;

const VERSION: &str = env!("CARGO_PKG_VERSION");

#[derive(Debug, Parser)]
#[command(
    name = "kostacon-devnet",
    version,
    about = "One-command local KoStacon test network (devnet)",
    after_help = "The local devnet is TESTNET ONLY. Coins have no real value and the devnet wallet password is a public throwaway value."
)]
struct Cli {
    /// Devnet directory (default: $KOSTACON_HOME/devnet or ~/.kostacon/devnet)
    #[arg(long, global = true)]
    dir: Option<PathBuf>,
    /// Emit machine-readable JSON
    #[arg(long, global = true)]
    json: bool,
    #[command(subcommand)]
    command: Commands,
}

#[derive(Debug, Subcommand)]
enum Commands {
    /// Start a local node, create a wallet, mine blocks and print address + seed
    Up {
        /// Number of initial blocks to mine to the wallet
        #[arg(long, default_value_t = kostacon_devnet::up::DEFAULT_BLOCKS)]
        blocks: u64,
        /// P2P listen address for the local node
        #[arg(long, default_value = "127.0.0.1:18080")]
        listen: String,
        /// JSON-RPC listen address for the local node
        #[arg(long, default_value = "127.0.0.1:18081")]
        rpc: String,
        /// Path to the kostacond / kostacon-node binary (default: next to this binary or on PATH)
        #[arg(long)]
        node_bin: Option<PathBuf>,
        /// Use an already running node instead of spawning kostacond
        #[arg(long)]
        node_url: Option<String>,
        /// Mine the initial blocks to this address instead of the devnet wallet
        #[arg(long)]
        mine_to: Option<String>,
        /// Wallet name inside the devnet directory
        #[arg(long, default_value = "devnet")]
        wallet_name: String,
    },
    /// Send test KST from the devnet faucet to an address (confirms immediately)
    Faucet {
        /// Recipient address (kst1... or ksub1...)
        address: String,
        /// Amount in KST (default: 10)
        #[arg(long, default_value = "10")]
        amount: String,
    },
    /// Show node state, chain height and devnet wallet balance
    Status,
    /// Stop the devnet node and delete its data
    Down {
        /// Do not ask for confirmation
        #[arg(long, short = 'y')]
        yes: bool,
        /// Stop the node but keep the data directory
        #[arg(long)]
        keep_data: bool,
    },
}

fn print_up(info: &DevnetInfo, json: bool) {
    if json {
        let value = serde_json::json!({
            "dir": info.dir,
            "rpc_url": info.rpc_url,
            "p2p_addr": info.p2p_addr,
            "pid": info.pid,
            "height": info.height,
            "blocks_mined": info.blocks_mined,
            "wallet_name": info.wallet_name,
            "wallet_home": info.wallet_home,
            "password_file": info.password_file,
            "address": info.address,
            "seed_phrase": info.seed_phrase,
            "balance": {
                "available_atomic": info.available_atomic,
                "total_atomic": info.total_atomic,
                "available_kst": format_atomic_kst(info.available_atomic),
                "total_kst": format_atomic_kst(info.total_atomic),
            },
            "already_running": info.already_running,
        });
        println!("{}", serde_json::to_string_pretty(&value).unwrap());
        return;
    }
    if info.already_running {
        println!("KoStacon local devnet is already running (testnet only).");
    } else {
        println!("KoStacon local devnet is running (testnet only, coins have no value).");
    }
    println!();
    println!("  Node RPC:      {}", info.rpc_url);
    println!("  Devnet dir:    {}", info.dir.display());
    println!("  Chain height:  {}", info.height);
    println!(
        "  Wallet:        {} (home: {})",
        info.wallet_name,
        info.wallet_home.display()
    );
    println!("  Address:       {}", info.address);
    println!(
        "  Balance:       {} KST available ({} KST total)",
        format_atomic_kst(info.available_atomic),
        format_atomic_kst(info.total_atomic)
    );
    println!(
        "  Wallet password: {} (also in {})",
        kostacon_devnet::DEVNET_PASSWORD,
        info.password_file.display()
    );
    if let Some(seed) = &info.seed_phrase {
        println!("  Seed phrase:   {seed}");
        println!("                 Test-only seed: never use it for anything of value.");
    } else if info.already_running {
        println!("  Seed phrase:   hidden (already shown by the first 'up')");
    }
    println!();
    println!("Next steps:");
    println!("  • Open the wallet with the devnet home:");
    println!(
        "      kostacon-wallet-tui --home \"{}\"",
        info.wallet_home.display()
    );
    println!(
        "      kostacon-wallet-gui --home \"{}\"",
        info.wallet_home.display()
    );
    println!(
        "      kostacon-wallet-cli --home \"{}\" --password-file \"{}\" balance",
        info.wallet_home.display(),
        info.password_file.display()
    );
    println!("  • Send test coins to any address:");
    println!("      kostacon-devnet faucet <address>");
    println!("  • Check the node:   kostacon-devnet status");
    println!("  • Stop + clean up:  kostacon-devnet down");
}

fn print_status(status: &DevnetStatus, json: bool) {
    if json {
        println!(
            "{}",
            serde_json::to_string_pretty(status).unwrap_or_default()
        );
        return;
    }
    println!("KoStacon local devnet status");
    println!("  Directory: {}", status.dir.display());
    println!(
        "  State:     {}",
        if status.running {
            "running"
        } else {
            "stopped / unreachable"
        }
    );
    println!("  Node RPC:  {}", status.rpc_url);
    if let Some(pid) = status.pid {
        println!("  PID:       {pid}");
    }
    if let Some(version) = &status.node_version {
        println!("  Version:   {version}");
    }
    if let Some(height) = status.height {
        println!("  Height:    {height}");
    }
    if let Some(peers) = status.peer_count {
        println!("  Peers:     {peers}");
    }
    println!("  Wallet:    {}", status.wallet_name);
    println!("  Address:   {}", status.address);
    if let Some(available) = &status.available_kst {
        println!(
            "  Balance:   {} KST available ({} KST total)",
            available,
            status.total_kst.as_deref().unwrap_or("?")
        );
    }
    println!("  Note:      {}", status.message);
    println!("  (testnet only — coins have no value)");
}

fn print_faucet(info: &FaucetInfo, json: bool) {
    if json {
        println!("{}", serde_json::to_string_pretty(info).unwrap_or_default());
        return;
    }
    println!("Faucet sent {} KST (test coins, no value)", info.amount_kst);
    println!("  To:      {}", info.to);
    println!("  Txid:    {}", info.txid);
    println!("  Block:   {}", info.block_height);
    println!(
        "  Faucet balance: {} KST available",
        info.faucet_available_kst
    );
    println!(
        "The transaction is confirmed and 10 blocks were mined so the coins are immediately spendable."
    );
    println!("Refresh/sync your wallet balance to see the new funds.");
}

fn run(cli: Cli) -> Result<(), String> {
    let dir = cli.dir.unwrap_or_else(default_devnet_dir);
    match cli.command {
        Commands::Up {
            blocks,
            listen,
            rpc,
            node_bin,
            node_url,
            mine_to,
            wallet_name,
        } => {
            let opts = DevnetOptions {
                dir,
                blocks,
                listen,
                rpc,
                node_bin,
                node_url,
                mine_to,
                wallet_name,
            };
            let info = up(&opts).map_err(|e| e.to_string())?;
            print_up(&info, cli.json);
            Ok(())
        }
        Commands::Faucet { address, amount } => {
            let atomic = parse_amount_kst(&amount).map_err(|e| e.to_string())?;
            let info = faucet(&dir, &address, atomic).map_err(|e| e.to_string())?;
            print_faucet(&info, cli.json);
            Ok(())
        }
        Commands::Status => {
            let status = status(&dir).map_err(|e| e.to_string())?;
            let running = status.running;
            print_status(&status, cli.json);
            if running {
                Ok(())
            } else {
                Err("the local devnet is not running".to_string())
            }
        }
        Commands::Down { yes, keep_data } => {
            if !yes {
                let interactive = std::io::stdin().is_terminal();
                if !interactive {
                    return Err(
                        "confirmation required: re-run with --yes to stop and delete the local devnet"
                            .to_string(),
                    );
                }
                eprint!(
                    "Stop the local devnet in {} and delete its data? [y/N] ",
                    dir.display()
                );
                use std::io::Write;
                let _ = std::io::stderr().flush();
                let mut line = String::new();
                std::io::stdin()
                    .read_line(&mut line)
                    .map_err(|e| format!("read confirmation: {e}"))?;
                let answer = line.trim().to_ascii_lowercase();
                if answer != "y" && answer != "yes" {
                    println!("Cancelled; nothing was changed.");
                    return Ok(());
                }
            }
            let report = stop(&dir, !keep_data).map_err(|e| e.to_string())?;
            if cli.json {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&report).unwrap_or_default()
                );
            } else {
                println!("{}", report.message);
                if let Some(pid) = report.stopped_pid {
                    println!("  Stopped PID: {pid}");
                }
                println!("  Directory:   {}", report.dir.display());
            }
            Ok(())
        }
    }
}

fn main() -> ExitCode {
    let cli = match Cli::try_parse() {
        Ok(cli) => cli,
        Err(err) => {
            let code = err.exit_code();
            let _ = err.print();
            return ExitCode::from(code as u8);
        }
    };
    match run(cli) {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("error: {message}");
            eprintln!(
                "(KoStacon v{VERSION} is testnet-only; run 'kostacon-devnet --help' for usage)"
            );
            ExitCode::from(1)
        }
    }
}
