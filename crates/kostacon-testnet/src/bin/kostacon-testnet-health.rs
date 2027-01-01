//! `kostacon-testnet-health` — probe one or more seed `/health` endpoints.

#![forbid(unsafe_code)]

use clap::Parser;
use kostacon_testnet::{check_target, HealthTarget};
use std::time::Duration;

#[derive(Debug, Parser)]
#[command(
    name = "kostacon-testnet-health",
    version,
    about = "Health-check KoStacon testnet seed RPC endpoints (plain HTTP, private monitoring network)",
    after_help = "Targets are NAME=URL where URL is a node RPC base address, e.g. seed-a=http://127.0.0.1:18181. HTTPS is expected to be terminated by a local reverse proxy/tunnel. Exit code 0 means every target is healthy, 1 means at least one is unhealthy, 2 means usage error."
)]
struct Cli {
    /// Health target as NAME=URL; repeat for each seed
    #[arg(long = "target", required = true, value_name = "NAME=URL")]
    targets: Vec<String>,
    /// Per-target connect/read timeout in milliseconds
    #[arg(long, default_value_t = 3_000)]
    timeout_ms: u64,
    /// Emit a JSON array instead of a text table
    #[arg(long)]
    json: bool,
}

fn main() -> std::process::ExitCode {
    let cli = Cli::parse();
    if cli.timeout_ms == 0 || cli.timeout_ms > 60_000 {
        eprintln!("fatal: --timeout-ms must be in 1..=60000");
        return std::process::ExitCode::from(2);
    }
    let mut targets = Vec::with_capacity(cli.targets.len());
    for raw in &cli.targets {
        match HealthTarget::parse(raw) {
            Ok(target) => targets.push(target),
            Err(error) => {
                eprintln!("fatal: {error}");
                return std::process::ExitCode::from(2);
            }
        }
    }
    let timeout = Duration::from_millis(cli.timeout_ms);
    let checks: Vec<_> = targets
        .iter()
        .map(|target| check_target(target, timeout))
        .collect();
    let unhealthy = checks.iter().filter(|check| !check.healthy).count();
    if cli.json {
        match serde_json::to_string_pretty(&checks) {
            Ok(text) => println!("{text}"),
            Err(error) => {
                eprintln!("fatal: cannot serialize health report: {error}");
                return std::process::ExitCode::from(2);
            }
        }
    } else {
        println!("KoStacon testnet seed health");
        for check in &checks {
            let state = if check.healthy {
                "HEALTHY"
            } else {
                "UNHEALTHY"
            };
            println!(
                "  {state:<9} {:<16} HTTP={:<3} height={:<8} peers={:<4} protocol={:<6} latency={}ms {}",
                check.name,
                check.http_status.map(|s| s.to_string()).unwrap_or_else(|| "-".into()),
                check.height.map(|h| h.to_string()).unwrap_or_else(|| "-".into()),
                check.peer_count.map(|p| p.to_string()).unwrap_or_else(|| "-".into()),
                check.protocol_version.as_deref().unwrap_or("-"),
                check.latency_ms,
                check.error.as_deref().unwrap_or("")
            );
        }
        println!(
            "Summary: {} healthy, {} unhealthy",
            checks.len() - unhealthy,
            unhealthy
        );
    }
    if unhealthy == 0 {
        std::process::ExitCode::SUCCESS
    } else {
        std::process::ExitCode::from(1)
    }
}
