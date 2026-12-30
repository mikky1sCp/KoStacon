//! `kostacon-doctor`: human-readable diagnostics for node, RPC, version,
//! peers, wallet settings and local devnet state.

use crate::state::DevnetPaths;
use crate::up::{default_devnet_dir, rpc_call, rpc_token_from_env};
use kostacon_wallet_core::{humanize_message, WalletManager};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::path::PathBuf;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CheckStatus {
    Ok,
    Warn,
    Fail,
    Skipped,
}

impl CheckStatus {
    pub fn label(self) -> &'static str {
        match self {
            Self::Ok => "OK",
            Self::Warn => "WARN",
            Self::Fail => "FAIL",
            Self::Skipped => "SKIP",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Check {
    pub id: String,
    pub title: String,
    pub status: CheckStatus,
    pub detail: String,
    pub hint: Option<String>,
}

impl Check {
    pub fn new(
        id: &str,
        title: &str,
        status: CheckStatus,
        detail: impl Into<String>,
        hint: Option<&str>,
    ) -> Self {
        Self {
            id: id.to_string(),
            title: title.to_string(),
            status,
            detail: detail.into(),
            hint: hint.map(str::to_string),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DoctorReport {
    pub version: String,
    pub node_url: String,
    pub home: Option<PathBuf>,
    pub overall: CheckStatus,
    pub checks: Vec<Check>,
    pub recommendations: Vec<String>,
}

impl DoctorReport {
    pub fn exit_code(&self) -> i32 {
        if self.overall == CheckStatus::Fail {
            1
        } else {
            0
        }
    }

    pub fn render_text(&self) -> String {
        let mut out = String::new();
        out.push_str(&format!("KoStacon Doctor {}\n", self.version));
        out.push_str(&format!("Node URL: {}\n", self.node_url));
        if let Some(home) = &self.home {
            out.push_str(&format!("Wallet home: {}\n", home.display()));
        }
        out.push('\n');
        for check in &self.checks {
            out.push_str(&format!(
                "[{:<4}] {:<22} {}\n",
                check.status.label(),
                check.title,
                check.detail
            ));
            if let Some(hint) = &check.hint {
                out.push_str(&format!("       -> {hint}\n"));
            }
        }
        out.push('\n');
        out.push_str(&format!(
            "Overall: {} ({} failed, {} warnings)\n",
            self.overall.label(),
            self.checks
                .iter()
                .filter(|c| c.status == CheckStatus::Fail)
                .count(),
            self.checks
                .iter()
                .filter(|c| c.status == CheckStatus::Warn)
                .count()
        ));
        if !self.recommendations.is_empty() {
            out.push_str("\nWhat to do next:\n");
            for (index, hint) in self.recommendations.iter().enumerate() {
                out.push_str(&format!("  {}. {}\n", index + 1, hint));
            }
        }
        out.push_str("\nKoStacon is TESTNET ONLY. Coins have no real value.\n");
        out
    }
}

#[derive(Clone, Debug, Default)]
pub struct DoctorOptions {
    pub home: Option<PathBuf>,
    pub node: Option<String>,
    pub rpc_token: Option<String>,
    pub devnet_dir: Option<PathBuf>,
}

fn overall_and_recommendations(checks: &mut [Check]) -> (CheckStatus, Vec<String>) {
    let mut overall = CheckStatus::Ok;
    for check in checks.iter() {
        match check.status {
            CheckStatus::Fail => overall = CheckStatus::Fail,
            CheckStatus::Warn if overall == CheckStatus::Ok => overall = CheckStatus::Warn,
            _ => {}
        }
    }
    let mut recommendations: Vec<String> = Vec::new();
    for check in checks.iter() {
        if matches!(check.status, CheckStatus::Fail | CheckStatus::Warn) {
            if let Some(hint) = &check.hint {
                if !recommendations.contains(hint) {
                    recommendations.push(hint.clone());
                }
            }
        }
    }
    (overall, recommendations)
}

/// Build a report from already-collected checks (pure; used by unit tests).
pub fn build_report(
    version: &str,
    node_url: &str,
    home: Option<PathBuf>,
    mut checks: Vec<Check>,
) -> DoctorReport {
    let (overall, recommendations) = overall_and_recommendations(&mut checks);
    DoctorReport {
        version: version.to_string(),
        node_url: node_url.to_string(),
        home,
        overall,
        checks,
        recommendations,
    }
}

/// Run all diagnostics against the configured node and wallet directory.
pub fn run_doctor(opts: &DoctorOptions) -> DoctorReport {
    let version = env!("CARGO_PKG_VERSION").to_string();
    let manager = match &opts.home {
        Some(home) => WalletManager::open(home).ok(),
        None => WalletManager::open_default().ok(),
    };
    let home = manager.as_ref().map(|m| m.root().to_path_buf());
    let configured_url = manager
        .as_ref()
        .map(|m| m.settings().node_url.clone())
        .unwrap_or_else(|| kostacon_wallet_core::settings::DEFAULT_NODE_URL.to_string());
    let node_url = opts.node.clone().unwrap_or(configured_url);
    let token = opts.rpc_token.clone().or_else(rpc_token_from_env);

    let mut checks = Vec::new();

    // 1. Node reachability + RPC.
    let info: Option<Value> = match rpc_call(&node_url, token.as_deref(), "getinfo", json!([])) {
        Ok(value) => {
            checks.push(Check::new(
                "node_reachable",
                "Node reachable",
                CheckStatus::Ok,
                format!("getinfo answered from {node_url}"),
                None,
            ));
            Some(value)
        }
        Err(err) => {
            let human = humanize_message(&err);
            let (status, hint) = if human.code == "node_not_running" {
                (
                    CheckStatus::Fail,
                    "Start a local devnet with 'kostacon-devnet up', or start kostacond and check the node URL in Settings.",
                )
            } else if human.code == "node_unauthorized" {
                (
                    CheckStatus::Fail,
                    "Check KOSTACON_RPC_TOKEN (or --rpc-token): it must match the node's RPC token.",
                )
            } else {
                (
                    CheckStatus::Fail,
                    "Check the node URL, then try again. Run with --json for the raw error.",
                )
            };
            checks.push(Check::new(
                "node_reachable",
                "Node reachable",
                status,
                format!("{} ({err})", human.title),
                Some(hint),
            ));
            None
        }
    };

    if let Some(info) = &info {
        // 2. Version / protocol / RPC API compatibility.
        let node_version = info
            .get("version")
            .and_then(Value::as_str)
            .unwrap_or("unknown");
        let api_version = info.get("api_version").and_then(Value::as_u64);
        let protocol_version = info
            .get("protocol_version")
            .and_then(Value::as_str)
            .unwrap_or("unknown");
        let version_matches = node_version == version;
        let api_ok = api_version == Some(kostacon_rpc::RPC_API_VERSION as u64);
        let protocol_ok = protocol_version == kostacon_core_version();
        checks.push(Check::new(
            "node_version",
            "Version",
            if version_matches { CheckStatus::Ok } else { CheckStatus::Warn },
            format!(
                "node {node_version}, wallet tools {version}; protocol {protocol_version} (expected {}), RPC API v{}",
                kostacon_core_version(),
                api_version.map(|v| v.to_string()).unwrap_or_else(|| "?".into())
            ),
            if version_matches {
                None
            } else {
                Some("Update the node and wallet tools to the same KoStacon release.")
            },
        ));
        checks.push(Check::new(
            "rpc_api",
            "RPC API",
            if api_ok && protocol_ok { CheckStatus::Ok } else { CheckStatus::Fail },
            format!(
                "api_version={}, protocol_version={protocol_version}",
                api_version.map(|v| v.to_string()).unwrap_or_else(|| "?".into())
            ),
            if api_ok && protocol_ok {
                None
            } else {
                Some("Protocol/RPC mismatch: install matching KoStacon binaries from the same release.")
            },
        ));

        // 3. Chain height.
        let height = info.get("height").and_then(Value::as_u64).unwrap_or(0);
        let mempool = info
            .get("mempool_size")
            .and_then(Value::as_u64)
            .unwrap_or(0);
        checks.push(Check::new(
            "chain_height",
            "Chain height",
            CheckStatus::Ok,
            format!("height {height}, mempool {mempool} transaction(s)"),
            None,
        ));

        // 4. Peers.
        let peers = info.get("peer_count").and_then(Value::as_u64).unwrap_or(0);
        checks.push(Check::new(
            "peers",
            "Peers",
            if peers > 0 { CheckStatus::Ok } else { CheckStatus::Warn },
            format!("{peers} connected peer(s)"),
            if peers > 0 {
                None
            } else {
                Some("A local devnet works with 0 peers. For a multi-node network pass --seed <host:port> to kostacond; a public testnet is not part of v0.5.1.")
            },
        ));
    } else {
        for (id, title) in [
            ("node_version", "Version"),
            ("rpc_api", "RPC API"),
            ("chain_height", "Chain height"),
            ("peers", "Peers"),
        ] {
            checks.push(Check::new(
                id,
                title,
                CheckStatus::Skipped,
                "skipped: node is not reachable",
                None,
            ));
        }
    }

    // 5. Wallet data directory and settings.
    match &manager {
        Some(manager) => {
            let wallets = manager.list_wallets();
            match wallets {
                Ok(list) if list.is_empty() => checks.push(Check::new(
                    "wallet",
                    "Wallet",
                    CheckStatus::Warn,
                    format!("no wallets in {}", manager.root().display()),
                    Some("Create a wallet in the GUI/TUI/CLI, or run 'kostacon-devnet up' for a ready-to-use devnet wallet."),
                )),
                Ok(list) => {
                    let active = manager.current_wallet_name();
                    let settings_url = &manager.settings().node_url;
                    let mismatch = opts.node.is_none() && settings_url != &node_url;
                    checks.push(Check::new(
                        "wallet",
                        "Wallet",
                        if mismatch { CheckStatus::Warn } else { CheckStatus::Ok },
                        format!(
                            "{} wallet(s) in {}; default: {}; saved node URL: {}",
                            list.len(),
                            manager.root().display(),
                            active.as_deref().unwrap_or("(none)"),
                            settings_url
                        ),
                        if mismatch {
                            Some("The saved node URL differs from the probed node URL. Update it in Settings.")
                        } else {
                            None
                        },
                    ));
                }
                Err(err) => checks.push(Check::new(
                    "wallet",
                    "Wallet",
                    CheckStatus::Warn,
                    format!("could not list wallets: {err}"),
                    Some("Check file permissions on the wallet data directory."),
                )),
            }
        }
        None => checks.push(Check::new(
            "wallet",
            "Wallet",
            CheckStatus::Warn,
            "wallet data directory could not be opened",
            Some("Check KOSTACON_HOME / --home and directory permissions."),
        )),
    }

    // 6. Local devnet state.
    let devnet_dir = opts.devnet_dir.clone().unwrap_or_else(default_devnet_dir);
    let paths = DevnetPaths::new(&devnet_dir);
    match paths.read_state() {
        Some(state) => {
            let healthy = crate::up::is_node_healthy(&state.rpc_url);
            checks.push(Check::new(
                "devnet",
                "Local devnet",
                if healthy { CheckStatus::Ok } else { CheckStatus::Warn },
                format!(
                    "state in {}: rpc {}, wallet {}, mined {} block(s){}",
                    devnet_dir.display(),
                    state.rpc_url,
                    state.address,
                    state.blocks_mined,
                    if healthy { "" } else { " (node not responding)" }
                ),
                if healthy {
                    None
                } else {
                    Some("Run 'kostacon-devnet status' or 'kostacon-devnet down' then 'kostacon-devnet up'.")
                },
            ));
        }
        None => checks.push(Check::new(
            "devnet",
            "Local devnet",
            CheckStatus::Skipped,
            format!("no devnet state in {}", devnet_dir.display()),
            None,
        )),
    }

    build_report(&version, &node_url, home, checks)
}

fn kostacon_core_version() -> &'static str {
    // PROTOCOL_VERSION is unchanged in v0.5.1; keep the expectation explicit
    // in the report so a mismatched node is caught immediately.
    "0.3.0"
}

pub fn render_json(report: &DoctorReport) -> String {
    serde_json::to_string_pretty(report).unwrap_or_else(|_| "{}".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn build_report_aggregates_overall_and_recommendations() {
        let checks = vec![
            Check::new("a", "A", CheckStatus::Ok, "fine", None),
            Check::new(
                "b",
                "B",
                CheckStatus::Warn,
                "no peers",
                Some("Connect to a peer."),
            ),
        ];
        let report = build_report("0.5.1", "http://127.0.0.1:18081", None, checks);
        assert_eq!(report.overall, CheckStatus::Warn);
        assert_eq!(report.recommendations, vec!["Connect to a peer."]);
        assert_eq!(report.exit_code(), 0);
        let text = report.render_text();
        assert!(text.contains("[WARN] B"));
        assert!(text.contains("Connect to a peer."));
        assert!(text.contains("TESTNET ONLY"));
    }

    #[test]
    fn fail_dominates_and_exit_code_is_nonzero() {
        let checks = vec![
            Check::new("a", "A", CheckStatus::Warn, "warn", Some("h1")),
            Check::new("b", "B", CheckStatus::Fail, "boom", Some("h2")),
        ];
        let report = build_report("0.5.1", "http://x", None, checks);
        assert_eq!(report.overall, CheckStatus::Fail);
        assert_eq!(report.exit_code(), 1);
        assert_eq!(report.recommendations, vec!["h1", "h2"]);
    }

    #[test]
    fn unreachable_node_report_is_friendly_and_fails() {
        let dir = tempfile::tempdir().unwrap();
        let opts = DoctorOptions {
            home: Some(dir.path().join("home")),
            node: Some("http://127.0.0.1:1".to_string()),
            rpc_token: None,
            devnet_dir: Some(dir.path().join("devnet")),
        };
        let report = run_doctor(&opts);
        assert_eq!(report.overall, CheckStatus::Fail);
        let reachable = report
            .checks
            .iter()
            .find(|c| c.id == "node_reachable")
            .unwrap();
        assert_eq!(reachable.status, CheckStatus::Fail);
        assert!(reachable
            .hint
            .as_deref()
            .unwrap()
            .contains("kostacon-devnet up"));
        assert!(report
            .checks
            .iter()
            .any(|c| c.id == "peers" && c.status == CheckStatus::Skipped));
        let text = report.render_text();
        assert!(text.contains("Node reachable"));
        assert!(text.contains("Overall: FAIL"));
        assert!(!render_json(&report).is_empty());
    }
}
