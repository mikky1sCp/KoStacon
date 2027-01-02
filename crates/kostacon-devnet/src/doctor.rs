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
    /// Software version (v0.8.0).
    pub version: String,
    /// Frozen protocol identity (0.7.0).
    pub protocol_version: String,
    pub channel: String,
    /// External audit status; always `unaudited` for v0.8.0.
    pub audit_status: String,
    pub node_url: String,
    pub home: Option<PathBuf>,
    pub install_dir: Option<PathBuf>,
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
        out.push_str(&format!(
            "Channel: {} | protocol: {} | audit: {}\n",
            self.channel, self.protocol_version, self.audit_status
        ));
        out.push_str(&format!("Node URL: {}\n", self.node_url));
        if let Some(home) = &self.home {
            out.push_str(&format!("Wallet home: {}\n", home.display()));
        }
        if let Some(install_dir) = &self.install_dir {
            out.push_str(&format!("Install dir: {}\n", install_dir.display()));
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
    pub install_dir: Option<PathBuf>,
    pub check_updates: bool,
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
        protocol_version: kostacon_dist::PROTOCOL_VERSION.to_string(),
        channel: kostacon_dist::RELEASE_CHANNEL.to_string(),
        audit_status: kostacon_dist::AUDIT_STATUS.to_string(),
        node_url: node_url.to_string(),
        home,
        install_dir: None,
        overall,
        checks,
        recommendations,
    }
}

fn resolve_install_dir(opts: &DoctorOptions) -> Option<PathBuf> {
    if let Some(dir) = &opts.install_dir {
        return Some(dir.clone());
    }
    std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(PathBuf::from))
}

fn check_installation(install_dir: Option<PathBuf>) -> Check {
    let Some(dir) = install_dir else {
        return Check::new(
            "installation",
            "Installation",
            CheckStatus::Warn,
            "could not determine the installation directory",
            Some("Run 'kostacon doctor --install-dir <DIR>' or reinstall KoStacon."),
        );
    };
    let suffix = if cfg!(windows) { ".exe" } else { "" };
    let tools = [
        "kostacond",
        "kostacon",
        "kostacon-wallet-gui",
        "kostacon-wallet-cli",
        "kostacon-wallet-tui",
        "kostacon-devnet",
        "kostacon-doctor",
    ];
    let present: Vec<&str> = tools
        .iter()
        .copied()
        .filter(|name| dir.join(format!("{name}{suffix}")).is_file())
        .collect();
    let missing: Vec<&str> = tools
        .iter()
        .copied()
        .filter(|name| !present.contains(name))
        .collect();
    let writable = std::fs::metadata(&dir)
        .map(|meta| !meta.permissions().readonly())
        .unwrap_or(false);
    if present.is_empty() {
        Check::new(
            "installation",
            "Installation",
            CheckStatus::Warn,
            format!("no KoStacon binaries found in {}", dir.display()),
            Some("Reinstall KoStacon with the official installer, or pass --install-dir."),
        )
    } else if missing.is_empty() {
        Check::new(
            "installation",
            "Installation",
            if writable {
                CheckStatus::Ok
            } else {
                CheckStatus::Warn
            },
            format!(
                "{} binaries found in {}{}",
                present.len(),
                dir.display(),
                if writable {
                    ""
                } else {
                    " (directory is read-only)"
                }
            ),
            if writable {
                None
            } else {
                Some("Installing updates requires a writable install directory; reinstall into your user profile.")
            },
        )
    } else {
        Check::new(
            "installation",
            "Installation",
            CheckStatus::Warn,
            format!(
                "{} of {} binaries found in {} (missing: {})",
                present.len(),
                tools.len(),
                dir.display(),
                missing.join(", ")
            ),
            Some("Some components are missing. Reinstall with '--component all' or use the full installer."),
        )
    }
}

fn check_software() -> Check {
    let info = kostacon_dist::ReleaseInfo::current();
    Check::new(
        "software",
        "Software",
        CheckStatus::Ok,
        format!(
            "kostacon {} ({}), protocol {}, storage schema {}, wallet file v{}, tx v{}, block v{}, P2P v{}, RPC v{} (accepts v{})",
            info.version,
            info.channel,
            info.protocol_version,
            info.storage_schema_version,
            info.wallet_file_version,
            info.tx_version,
            info.block_version,
            info.p2p_protocol_version,
            info.rpc_api_version,
            info.rpc_api_versions_accepted
                .iter()
                .map(u32::to_string)
                .collect::<Vec<_>>()
                .join(", v")
        ),
        Some("KoStacon v0.8.0 is UNAUDITED TESTNET-ONLY software; coins have no real value."),
    )
}

fn check_updates(opts: &DoctorOptions, _install_dir: Option<&PathBuf>) -> Check {
    let disabled = std::env::var("KOSTACON_NO_AUTO_UPDATE").as_deref() == Ok("1");
    if disabled {
        return Check::new(
            "updates",
            "Updates",
            CheckStatus::Ok,
            "update checks disabled by KOSTACON_NO_AUTO_UPDATE=1 / --no-auto-update",
            None,
        );
    }
    if !opts.check_updates {
        return Check::new(
            "updates",
            "Updates",
            CheckStatus::Ok,
            format!(
                "auto-update is available and opt-out (run 'kostacon update check'; use --no-auto-update to disable checks). Installed channel: {}",
                kostacon_dist::RELEASE_CHANNEL
            ),
            None,
        );
    }
    let url = std::env::var("KOSTACON_UPDATE_MANIFEST_URL").unwrap_or_else(|_| {
        "https://github.com/mikky1sCp/KoStacon/releases/latest/download/update-manifest.json"
            .to_string()
    });
    let manifest_text = match kostacon_dist::curl_get_text(&url, 1024 * 1024) {
        Ok(text) => text,
        Err(error) => {
            return Check::new(
                "updates",
                "Updates",
                CheckStatus::Warn,
                format!("could not fetch update manifest: {error}"),
                Some("Check your internet connection, or run 'kostacon update check' later. Existing binaries are untouched."),
            )
        }
    };
    let signature = match kostacon_dist::curl_get_text(&format!("{url}.minisig"), 1024 * 1024) {
        Ok(text) => text,
        Err(error) => return Check::new(
            "updates",
            "Updates",
            CheckStatus::Fail,
            format!("update manifest signature could not be downloaded: {error}"),
            Some("The update manifest is rejected without a valid signature; nothing was changed."),
        ),
    };
    let public = match kostacon_dist::PublicKey::parse(kostacon_dist::RELEASE_PUBLIC_KEY) {
        Ok(key) => key,
        Err(error) => {
            return Check::new(
                "updates",
                "Updates",
                CheckStatus::Fail,
                format!("embedded release public key is invalid: {error}"),
                Some("This build cannot verify updates; download the release manually from the official site."),
            )
        }
    };
    let manifest = match kostacon_dist::verify_and_parse_manifest(
        manifest_text.as_bytes(),
        &signature,
        &public,
    ) {
        Ok(manifest) => manifest,
        Err(error) => {
            return Check::new(
                "updates",
                "Updates",
                CheckStatus::Fail,
                format!("update manifest rejected: {error}"),
                Some("Do not install that manifest. Download releases only from the official site and verify signatures."),
            )
        }
    };
    match manifest.decision(kostacon_dist::SOFTWARE_VERSION, kostacon_dist::RELEASE_CHANNEL) {
        Ok(kostacon_dist::UpdateDecision::Available { current, latest }) => Check::new(
            "updates",
            "Updates",
            CheckStatus::Warn,
            format!("update available: {current} -> {latest} (signed manifest verified)"),
            Some("Install the signed update with 'kostacon update apply --yes' or run the official installer again."),
        ),
        Ok(kostacon_dist::UpdateDecision::UpToDate { current, latest }) => Check::new(
            "updates",
            "Updates",
            CheckStatus::Ok,
            format!("up to date: {current} (latest signed manifest: {latest})"),
            None,
        ),
        Ok(kostacon_dist::UpdateDecision::TooOld { current, minimum }) => Check::new(
            "updates",
            "Updates",
            CheckStatus::Warn,
            format!("installed version {current} is older than the minimum compatible version {minimum}"),
            Some("Automatic update is disabled for this older install; download and reinstall the current release."),
        ),
        Ok(kostacon_dist::UpdateDecision::ChannelMismatch { installed, offered }) => Check::new(
            "updates",
            "Updates",
            CheckStatus::Ok,
            format!("installed channel {installed} does not consume the {offered} manifest"),
            None,
        ),
        Ok(kostacon_dist::UpdateDecision::ProtocolMismatch { installed, offered }) => Check::new(
            "updates",
            "Updates",
            CheckStatus::Warn,
            format!("manifest protocol {offered} differs from installed protocol {installed}"),
            Some("In-place update is refused across protocol versions. Follow the migration notes in that release, or reinstall manually."),
        ),
        Err(error) => Check::new(
            "updates",
            "Updates",
            CheckStatus::Fail,
            format!("update decision failed: {error}"),
            Some("Reinstall KoStacon manually from the official release page."),
        ),
    }
}

/// Run all diagnostics against the configured node and wallet directory.
pub fn run_doctor(opts: &DoctorOptions) -> DoctorReport {
    let version = kostacon_dist::SOFTWARE_VERSION.to_string();
    let install_dir = resolve_install_dir(opts);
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

    // 0. Local installation layout and software identity.
    checks.push(check_installation(install_dir.clone()));
    checks.push(check_software());
    checks.push(check_updates(opts, install_dir.as_ref()));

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
            "Chain state",
            if height > 0 { CheckStatus::Ok } else { CheckStatus::Warn },
            format!("height {height}, mempool {mempool} transaction(s)"),
            if height > 0 {
                None
            } else {
                Some("The chain is still at genesis. Start a local devnet ('kostacon-devnet up') or wait for the node to sync.")
            },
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
                Some("A local devnet works with 0 peers. For a multi-node testnet pass --seed <host:port> to kostacond, or use the built-in --network testnet preset.")
            },
        ));
    } else {
        for (id, title) in [
            ("node_version", "Version"),
            ("rpc_api", "RPC API"),
            ("chain_height", "Chain state"),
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
                    Some("Run 'kostacon' and create a wallet in the onboarding screen, or run 'kostacon-devnet up' for a ready-to-use devnet wallet."),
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

    let mut report = build_report(&version, &node_url, home, checks);
    report.install_dir = install_dir;
    report
}

fn kostacon_core_version() -> &'static str {
    // Frozen protocol identity from v0.7.0; software versioning (v0.8.0) is
    // deliberately independent so wire/RPC compatibility stays explicit.
    kostacon_dist::PROTOCOL_VERSION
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
            install_dir: Some(dir.path().join("install")),
            check_updates: false,
        };
        let report = run_doctor(&opts);
        assert_eq!(report.overall, CheckStatus::Fail);
        assert_eq!(report.version, env!("CARGO_PKG_VERSION"));
        assert_eq!(report.protocol_version, "0.7.0");
        assert_eq!(report.audit_status, "unaudited");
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
        assert!(text.contains("Installation"));
        assert!(text.contains("Updates"));
        assert!(!render_json(&report).is_empty());
    }

    #[test]
    fn software_and_installation_checks_report_release_identity_and_missing_tools() {
        let dir = tempfile::tempdir().unwrap();
        let empty = dir.path().join("empty-install");
        std::fs::create_dir_all(&empty).unwrap();
        let check = check_installation(Some(empty.clone()));
        assert_eq!(check.status, CheckStatus::Warn);
        assert!(check.detail.contains("no KoStacon binaries"));
        assert!(check.hint.unwrap().contains("Reinstall"));

        // Fake a complete install directory with the expected tool set.
        let suffix = if cfg!(windows) { ".exe" } else { "" };
        for name in [
            "kostacond",
            "kostacon",
            "kostacon-wallet-gui",
            "kostacon-wallet-cli",
            "kostacon-wallet-tui",
            "kostacon-devnet",
            "kostacon-doctor",
        ] {
            std::fs::write(empty.join(format!("{name}{suffix}")), b"x").unwrap();
        }
        let check = check_installation(Some(empty));
        assert_eq!(check.status, CheckStatus::Ok, "{}", check.detail);

        let software = check_software();
        assert_eq!(software.status, CheckStatus::Ok);
        assert!(software.detail.contains(env!("CARGO_PKG_VERSION")));
        assert!(software.detail.contains("protocol 0.7.0"));
        assert!(software.detail.contains("storage schema 4"));
        assert!(
            software.detail.contains("unaudited") || software.hint.unwrap().contains("UNAUDITED")
        );
    }

    #[test]
    fn update_check_can_be_disabled_without_network() {
        let previous = std::env::var("KOSTACON_NO_AUTO_UPDATE").ok();
        std::env::set_var("KOSTACON_NO_AUTO_UPDATE", "1");
        let report = check_updates(&DoctorOptions::default(), None);
        match previous {
            Some(value) => std::env::set_var("KOSTACON_NO_AUTO_UPDATE", value),
            None => std::env::remove_var("KOSTACON_NO_AUTO_UPDATE"),
        }
        assert_eq!(report.status, CheckStatus::Ok);
        assert!(report.detail.contains("--no-auto-update"));
    }
}
