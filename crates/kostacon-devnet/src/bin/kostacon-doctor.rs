//! `kostacon-doctor` — human-readable KoStacon diagnostics report.

#![forbid(unsafe_code)]

use clap::Parser;
use kostacon_devnet::doctor::{render_json, run_doctor, DoctorOptions};
use std::path::PathBuf;
use std::process::ExitCode;

#[derive(Debug, Parser)]
#[command(
    name = "kostacon-doctor",
    version,
    about = "Check whether the KoStacon node, RPC, version and peers are healthy",
    after_help = "Exit code 0 = healthy or warnings only; 1 = at least one failed check. KoStacon is TESTNET ONLY."
)]
struct Cli {
    /// Wallet data directory (default: $KOSTACON_HOME or ~/.kostacon)
    #[arg(long)]
    home: Option<PathBuf>,
    /// Node JSON-RPC URL (default: wallet settings or http://127.0.0.1:18081)
    #[arg(long)]
    node: Option<String>,
    /// RPC bearer token (prefer KOSTACON_RPC_TOKEN)
    #[arg(long)]
    rpc_token: Option<String>,
    /// Local devnet directory (default: $KOSTACON_HOME/devnet or ~/.kostacon/devnet)
    #[arg(long)]
    devnet_dir: Option<PathBuf>,
    /// Installation directory to inspect (default: directory containing this executable)
    #[arg(long)]
    install_dir: Option<PathBuf>,
    /// Fetch and verify the signed update manifest to report update availability
    #[arg(long)]
    check_updates: bool,
    /// Emit JSON instead of human-readable text
    #[arg(long)]
    json: bool,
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
    let report = run_doctor(&DoctorOptions {
        home: cli.home,
        node: cli.node,
        rpc_token: cli.rpc_token,
        devnet_dir: cli.devnet_dir,
        install_dir: cli.install_dir,
        check_updates: cli.check_updates,
    });
    if cli.json {
        println!("{}", render_json(&report));
    } else {
        print!("{}", report.render_text());
    }
    ExitCode::from(report.exit_code() as u8)
}
