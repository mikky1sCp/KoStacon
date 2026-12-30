//! `kostacon-wallet-gui` — start the local web GUI (loopback) for the KoStacon
//! wallet. Arguments are parsed by hand so the crate needs no CLI dependency.

#![forbid(unsafe_code)]

use kostacon_wallet_core::SecretString;
use kostacon_wallet_gui::{open_in_browser, GuiConfig, GuiServer};
use std::io::Write;
use std::path::PathBuf;
use std::process::ExitCode;

const PACKAGE: &str = env!("CARGO_PKG_NAME");
const VERSION: &str = env!("CARGO_PKG_VERSION");

const HELP: &str = "\
KoStacon Wallet — local web GUI (loopback)

USAGE:
    kostacon-wallet-gui [OPTIONS]

OPTIONS:
    --home <DIR>          Wallet data directory (default: $KOSTACON_HOME or ~/.kostacon)
    --node <URL>          Override the node JSON-RPC URL for this run (not saved)
    --rpc-token <TOKEN>   Bearer token for the node RPC (or $KOSTACON_RPC_TOKEN)
    --port <PORT>         Loopback TCP port, 0 = ephemeral (default: 0)
    --no-open             Do not open the system browser automatically
    -h, --help            Print this help and exit
    -V, --version         Print the version and exit

The server binds 127.0.0.1 only. The printed URL never contains secrets or the
session token; the token is injected into the served HTML bootstrap meta tag.
";

/// Parsed command-line options.
#[derive(Debug, Default, PartialEq, Eq)]
struct Cli {
    home: Option<PathBuf>,
    node: Option<String>,
    rpc_token: Option<SecretString>,
    port: u16,
    no_open: bool,
}

#[derive(Debug, PartialEq, Eq)]
enum Parsed {
    Run(Cli),
    Help,
    Version,
}

/// Fetch the value for an option, either `--flag=value` or `--flag value`.
fn option_value(
    flag: &str,
    inline: Option<String>,
    args: &mut impl Iterator<Item = String>,
) -> Result<String, String> {
    match inline {
        Some(value) => Ok(value),
        None => args
            .next()
            .ok_or_else(|| format!("option '{flag}' requires a value")),
    }
}

/// Parse arguments (without the program name). Supports `--flag value` and
/// `--flag=value`. Help/version short-circuit wherever they appear.
fn parse_args(args: impl IntoIterator<Item = String>) -> Result<Parsed, String> {
    let mut cli = Cli::default();
    let mut args = args.into_iter();
    while let Some(arg) = args.next() {
        if arg == "-h" || arg == "--help" {
            return Ok(Parsed::Help);
        }
        if arg == "-V" || arg == "--version" {
            return Ok(Parsed::Version);
        }
        let (flag, inline) = match arg.split_once('=') {
            Some((flag, value)) if flag.starts_with("--") => (flag, Some(value.to_string())),
            _ => (arg.as_str(), None),
        };
        match flag {
            "--home" => {
                let value = option_value(flag, inline, &mut args)?;
                cli.home = Some(PathBuf::from(value));
            }
            "--node" => {
                cli.node = Some(option_value(flag, inline, &mut args)?);
            }
            "--rpc-token" => {
                let value = option_value(flag, inline, &mut args)?;
                // An empty token is the same as no token.
                cli.rpc_token = if value.is_empty() {
                    None
                } else {
                    Some(SecretString::new(value))
                };
            }
            "--port" => {
                let value = option_value(flag, inline, &mut args)?;
                cli.port = value.parse::<u16>().map_err(|_| {
                    format!(
                        "invalid value '{value}' for --port: expected an integer between 0 and 65535"
                    )
                })?;
            }
            "--no-open" => {
                if inline.is_some() {
                    return Err("option '--no-open' does not take a value".to_string());
                }
                cli.no_open = true;
            }
            other => return Err(format!("unknown argument '{other}'")),
        }
    }
    Ok(Parsed::Run(cli))
}

fn run(cli: Cli) -> Result<(), String> {
    let config = GuiConfig {
        home: cli.home,
        node: cli.node,
        rpc_token: cli.rpc_token,
        port: cli.port,
    };
    // Keep the server alive for the lifetime of this loop. Dropping it stops
    // the accept loop and joins the worker threads.
    let _server = GuiServer::start(&config).map_err(|error| error.to_string())?;
    let url = _server.url();
    // stdout carries the URL for humans and launcher scripts; no secrets.
    println!("KoStacon Wallet {VERSION} — local web GUI (loopback only)");
    println!("URL: {url}");
    if cli.no_open {
        println!("Browser auto-open is disabled (--no-open); open the URL above manually.");
    } else {
        println!("Opening the system browser (best effort); use --no-open to disable.");
        open_in_browser(&url);
    }
    println!("Press Ctrl+C to stop.");
    let _ = std::io::stdout().flush();
    loop {
        std::thread::park();
    }
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match parse_args(args) {
        Ok(Parsed::Help) => {
            print!("{HELP}");
            ExitCode::SUCCESS
        }
        Ok(Parsed::Version) => {
            println!("{PACKAGE} {VERSION}");
            ExitCode::SUCCESS
        }
        Ok(Parsed::Run(cli)) => match run(cli) {
            Ok(()) => ExitCode::SUCCESS,
            Err(message) => {
                eprintln!("error: {message}");
                ExitCode::from(1)
            }
        },
        Err(message) => {
            eprintln!("error: {message}");
            eprintln!();
            eprintln!("Try '{PACKAGE} --help' for usage.");
            ExitCode::from(2)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(list: &[&str]) -> Vec<String> {
        list.iter().map(|value| value.to_string()).collect()
    }

    fn run_cli(list: &[&str]) -> Cli {
        match parse_args(args(list)) {
            Ok(Parsed::Run(cli)) => cli,
            other => panic!("expected runnable CLI, got {other:?}"),
        }
    }

    #[test]
    fn defaults_are_ephemeral_port_and_browser_open_enabled() {
        let cli = run_cli(&[]);
        assert_eq!(cli, Cli::default());
        assert_eq!(cli.port, 0);
        assert!(!cli.no_open);
        assert!(cli.home.is_none());
        assert!(cli.node.is_none());
        assert!(cli.rpc_token.is_none());
    }

    #[test]
    fn parses_all_documented_options_in_both_spellings() {
        let cli = run_cli(&[
            "--home",
            "/tmp/wallet-data",
            "--node=http://127.0.0.1:18081",
            "--rpc-token",
            "rpc-secret-token",
            "--port=9123",
            "--no-open",
        ]);
        assert_eq!(cli.home, Some(PathBuf::from("/tmp/wallet-data")));
        assert_eq!(cli.node.as_deref(), Some("http://127.0.0.1:18081"));
        assert_eq!(
            cli.rpc_token.as_ref().map(SecretString::expose),
            Some("rpc-secret-token")
        );
        assert_eq!(cli.port, 9123);
        assert!(cli.no_open);

        let cli = run_cli(&[
            "--port",
            "0",
            "--home=/data",
            "--node",
            "https://node.example",
        ]);
        assert_eq!(cli.port, 0);
        assert_eq!(cli.home, Some(PathBuf::from("/data")));
        assert_eq!(cli.node.as_deref(), Some("https://node.example"));
        assert!(!cli.no_open);
    }

    #[test]
    fn help_and_version_short_circuit() {
        assert_eq!(parse_args(args(&["--help"])), Ok(Parsed::Help));
        assert_eq!(parse_args(args(&["-h"])), Ok(Parsed::Help));
        assert_eq!(
            parse_args(args(&["--port", "1", "--help"])),
            Ok(Parsed::Help)
        );
        assert_eq!(parse_args(args(&["--version"])), Ok(Parsed::Version));
        assert_eq!(parse_args(args(&["-V"])), Ok(Parsed::Version));
    }

    #[test]
    fn rejects_unknown_arguments_missing_values_and_bad_ports() {
        for bad in [
            vec!["--bogus"],
            vec!["positional"],
            vec!["--home"],
            vec!["--node"],
            vec!["--rpc-token"],
            vec!["--port"],
            vec!["--port", "abc"],
            vec!["--port", "70000"],
            vec!["--port", "-1"],
            vec!["--port=999999"],
            vec!["--no-open=yes"],
        ] {
            assert!(
                parse_args(args(&bad)).is_err(),
                "{bad:?} should be rejected"
            );
        }
    }

    #[test]
    fn empty_rpc_token_means_no_token() {
        let cli = run_cli(&["--rpc-token="]);
        assert!(cli.rpc_token.is_none());
    }

    #[test]
    fn cli_debug_never_prints_the_rpc_token() {
        let cli = run_cli(&["--rpc-token", "super-secret-rpc-token-value"]);
        let debug = format!("{cli:?}");
        assert!(!debug.contains("super-secret-rpc-token-value"));
        assert!(debug.contains("[REDACTED]"));
    }
}
