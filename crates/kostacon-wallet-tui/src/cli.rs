//! Command-line parsing for the TUI binary. Arguments are parsed manually (no
//! extra dependency) and the RPC token is redacted from `Debug` output.
#![forbid(unsafe_code)]

use kostacon_wallet_core::SecretString;
use std::fmt;
use std::path::PathBuf;

/// Run-time options for one TUI session.
#[derive(Clone, Default)]
pub struct CliOptions {
    /// Data directory (`--home`). The manager's default is used when absent.
    pub home: Option<PathBuf>,
    /// Node URL override for this run (`--node`); never persisted.
    pub node: Option<String>,
    /// Optional RPC bearer token (`--rpc-token`); `KOSTACON_RPC_TOKEN` wins.
    pub rpc_token: Option<SecretString>,
    /// Disable colour (`--no-color` or `NO_COLOR`).
    pub no_color: bool,
}

impl fmt::Debug for CliOptions {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CliOptions")
            .field("home", &self.home)
            .field("node", &self.node)
            .field("rpc_token", &self.rpc_token.as_ref().map(|_| "[REDACTED]"))
            .field("no_color", &self.no_color)
            .finish()
    }
}

/// Result of parsing the command line.
#[derive(Debug)]
pub enum CliAction {
    Run(CliOptions),
    Help,
    Version,
}

pub const VERSION_LINE: &str = concat!("kostacon-wallet-tui ", env!("CARGO_PKG_VERSION"));

pub fn help_text() -> String {
    let mut text = String::new();
    text.push_str(VERSION_LINE);
    text.push_str(
        "\nKoStacon Wallet terminal interface (dependency-light console/ANSI renderer)\n\n",
    );
    text.push_str("USAGE:\n    kostacon-wallet-tui [OPTIONS]\n\n");
    text.push_str("OPTIONS:\n");
    text.push_str(
        "    --home <DIR>          Data directory (default: $KOSTACON_HOME or ~/.kostacon)\n",
    );
    text.push_str("    --node <URL>          Node JSON-RPC URL for this run only (not saved)\n");
    text.push_str(
        "    --rpc-token <TOKEN>   RPC bearer token (prefer the KOSTACON_RPC_TOKEN env var)\n",
    );
    text.push_str("    --no-color            Disable ANSI colours (also honours NO_COLOR)\n");
    text.push_str("    -h, --help            Show this help and exit\n");
    text.push_str("    -V, --version         Show the version and exit\n\n");
    text.push_str("ENVIRONMENT:\n");
    text.push_str("    KOSTACON_HOME         Default data directory when --home is absent\n");
    text.push_str(
        "    KOSTACON_RPC_TOKEN    RPC bearer token; takes precedence over --rpc-token\n",
    );
    text.push_str("    NO_COLOR              Disable colour when set to any non-empty value\n\n");
    text.push_str("KEYS (inside the TUI):\n");
    text.push_str("    Tab / Shift+Tab or 1-8   switch screens\n");
    text.push_str("    Arrows, Enter, Esc       navigate, activate, cancel/back\n");
    text.push_str("    r refresh/sync, l lock, ? help, q quit\n\n");
    text.push_str("KoStacon v0.5.0 is TESTNET ONLY. Funds have no real value.\n");
    text
}

/// Parse arguments (without the program name).
pub fn parse_args<I, S>(args: I) -> Result<CliAction, String>
where
    I: IntoIterator<Item = S>,
    S: AsRef<str>,
{
    let args: Vec<String> = args.into_iter().map(|a| a.as_ref().to_string()).collect();
    let mut options = CliOptions::default();
    let mut index = 0;
    while index < args.len() {
        let arg = args[index].as_str();
        let (name, inline) = match arg.split_once('=') {
            Some((name, value)) => (name, Some(value)),
            None => (arg, None),
        };
        let mut take_value = |name: &str| -> Result<String, String> {
            if let Some(value) = inline {
                if value.is_empty() {
                    return Err(format!("{name} requires a non-empty value"));
                }
                return Ok(value.to_string());
            }
            index += 1;
            match args.get(index) {
                Some(value) if !value.is_empty() => Ok(value.clone()),
                _ => Err(format!("{name} requires a value")),
            }
        };
        match name {
            "-h" | "--help" => return Ok(CliAction::Help),
            "-V" | "--version" => return Ok(CliAction::Version),
            "--no-color" => options.no_color = true,
            "--home" => options.home = Some(PathBuf::from(take_value("--home")?)),
            "--node" => options.node = Some(take_value("--node")?),
            "--rpc-token" => {
                options.rpc_token = Some(SecretString::new(take_value("--rpc-token")?));
            }
            other => {
                if other.starts_with('-') {
                    return Err(format!("unknown option '{other}'"));
                }
                return Err(format!("unexpected argument '{other}'"));
            }
        }
        index += 1;
    }
    Ok(CliAction::Run(options))
}

/// Default data directory when `--home` is absent: `$KOSTACON_HOME`, else
/// `$HOME/.kostacon` (or `%USERPROFILE%\.kostacon` on Windows).
pub fn default_home() -> Result<PathBuf, String> {
    if let Some(custom) = std::env::var_os("KOSTACON_HOME") {
        if !custom.is_empty() {
            return Ok(PathBuf::from(custom));
        }
    }
    let home = std::env::var_os("HOME")
        .filter(|value| !value.is_empty())
        .or_else(|| std::env::var_os("USERPROFILE").filter(|value| !value.is_empty()))
        .ok_or_else(|| "cannot determine the home directory; pass --home <DIR>".to_string())?;
    Ok(PathBuf::from(home).join(".kostacon"))
}

/// NO_COLOR follows the informal standard: any non-empty value disables colour.
pub fn no_color_from_env() -> bool {
    std::env::var_os("NO_COLOR").is_some_and(|value| !value.is_empty())
}

/// `KOSTACON_RPC_TOKEN` takes precedence over the command-line value.
pub fn resolve_rpc_token(
    cli_token: Option<SecretString>,
    env_token: Option<String>,
) -> Option<SecretString> {
    match env_token.filter(|token| !token.is_empty()) {
        Some(token) => Some(SecretString::new(token)),
        None => cli_token,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(args: &[&str]) -> CliOptions {
        match parse_args(args).unwrap() {
            CliAction::Run(options) => options,
            other => panic!("expected Run, got {other:?}"),
        }
    }

    #[test]
    fn parses_all_options_in_both_syntaxes() {
        let options = run(&[
            "--home",
            "/tmp/wallet",
            "--node=http://127.0.0.1:18081",
            "--rpc-token",
            "secret-token",
            "--no-color",
        ]);
        assert_eq!(
            options.home.as_deref(),
            Some(std::path::Path::new("/tmp/wallet"))
        );
        assert_eq!(options.node.as_deref(), Some("http://127.0.0.1:18081"));
        assert!(options.no_color);
        assert_eq!(
            options.rpc_token.as_ref().map(|t| t.expose()),
            Some("secret-token")
        );
        let debug = format!("{options:?}");
        assert!(!debug.contains("secret-token"));
        assert!(debug.contains("REDACTED"));
    }

    #[test]
    fn empty_invocation_produces_defaults() {
        let options = run(&[]);
        assert!(options.home.is_none());
        assert!(options.node.is_none());
        assert!(options.rpc_token.is_none());
        assert!(!options.no_color);
    }

    #[test]
    fn help_and_version_short_circuit() {
        assert!(matches!(parse_args(["--help"]).unwrap(), CliAction::Help));
        assert!(matches!(parse_args(["-h"]).unwrap(), CliAction::Help));
        assert!(matches!(
            parse_args(["--version"]).unwrap(),
            CliAction::Version
        ));
        assert!(matches!(parse_args(["-V"]).unwrap(), CliAction::Version));
        // Options after --help do not need to parse.
        assert!(matches!(
            parse_args(["--help", "--bogus"]).unwrap(),
            CliAction::Help
        ));
    }

    #[test]
    fn malformed_arguments_are_rejected_without_echoing_values() {
        for args in [
            vec!["--home"],
            vec!["--node"],
            vec!["--rpc-token"],
            vec!["--home="],
            vec!["--unknown"],
            vec!["positional"],
        ] {
            assert!(parse_args(args.clone()).is_err(), "{args:?} should fail");
        }
        let error = parse_args(["--rpc-token"]).unwrap_err();
        assert!(error.contains("--rpc-token"));
    }

    #[test]
    fn environment_token_wins_over_cli_token() {
        let cli = Some(SecretString::new("cli-token"));
        let resolved = resolve_rpc_token(cli.clone(), Some("env-token".to_string())).unwrap();
        assert_eq!(resolved.expose(), "env-token");
        let resolved = resolve_rpc_token(cli.clone(), Some(String::new())).unwrap();
        assert_eq!(resolved.expose(), "cli-token");
        let resolved = resolve_rpc_token(cli, None).unwrap();
        assert_eq!(resolved.expose(), "cli-token");
        assert!(resolve_rpc_token(None, None).is_none());
    }

    #[test]
    fn help_text_documents_every_flag() {
        let help = help_text();
        for flag in [
            "--home",
            "--node",
            "--rpc-token",
            "--no-color",
            "--help",
            "--version",
        ] {
            assert!(help.contains(flag), "help is missing {flag}");
        }
        assert!(help.contains("TESTNET"));
    }
}
