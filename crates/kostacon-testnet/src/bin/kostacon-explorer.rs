//! `kostacon-explorer` — read-only public data explorer for KoStacon testnet.

#![forbid(unsafe_code)]

use clap::Parser;
use kostacon_testnet::{Explorer, ExplorerConfig, HttpServer, NodeRpcExplorer};

#[derive(Debug, Parser)]
#[command(
    name = "kostacon-explorer",
    version,
    about = "Read-only KoStacon testnet explorer (public chain data only)",
    after_help = "The explorer calls only chain-public RPCs and never requests wallet balances. Address balances are intentionally unsupported. Configure an RPC bearer token only through KOSTACOND_RPC_TOKEN."
)]
struct Cli {
    /// Node JSON-RPC URL (HTTP, chain-public RPC endpoint)
    #[arg(long, default_value = "http://127.0.0.1:18081")]
    rpc: String,
    /// Explorer HTTP listen address
    #[arg(long, default_value = "127.0.0.1:18083")]
    bind: String,
    /// Page title
    #[arg(long, default_value = "KoStacon testnet explorer")]
    title: String,
}

fn main() -> std::process::ExitCode {
    let cli = Cli::parse();
    if cli.title.len() > 120 || cli.title.chars().any(|c| c.is_control()) {
        eprintln!("fatal: --title must be at most 120 bytes without control characters");
        return std::process::ExitCode::from(2);
    }
    let token = std::env::var("KOSTACOND_RPC_TOKEN")
        .ok()
        .filter(|value| !value.trim().is_empty());
    let backend = NodeRpcExplorer::new(cli.rpc.trim_end_matches('/'), token);
    let explorer = Explorer::new(backend, ExplorerConfig { title: cli.title });
    let server = match HttpServer::bind(&cli.bind) {
        Ok(server) => server,
        Err(error) => {
            eprintln!("fatal: cannot bind explorer on {}: {error}", cli.bind);
            return std::process::ExitCode::from(2);
        }
    };
    let bind = server.local_addr();
    eprintln!(
        "kostacon-explorer {} listening on http://{bind} (testnet only; read-only public chain data)",
        env!("CARGO_PKG_VERSION")
    );
    if let Err(error) = server.serve(move |request| explorer.handle_http(request)) {
        eprintln!("fatal: explorer server stopped: {error}");
        return std::process::ExitCode::FAILURE;
    }
    std::process::ExitCode::SUCCESS
}
