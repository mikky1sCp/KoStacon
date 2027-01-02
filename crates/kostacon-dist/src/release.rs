//! Single source of truth for the user-facing release identity.
//!
//! The software version advances with each release while the frozen protocol
//! identity stays at `0.7.0` (see `PROTOCOL_FREEZE.md`). These values are
//! presentation/metadata only; they never alter consensus, wire, RPC, schema or
//! wallet formats.

use serde::{Deserialize, Serialize};
use std::fmt;
use std::str::FromStr;

/// Software version of this build (`CARGO_PKG_VERSION`).
pub const SOFTWARE_VERSION: &str = env!("CARGO_PKG_VERSION");

/// Human-readable protocol identity, frozen by v0.7.0.
pub const PROTOCOL_VERSION: &str = "0.7.0";
pub const TX_VERSION: u8 = 3;
pub const BLOCK_VERSION: u32 = 3;
pub const P2P_PROTOCOL_VERSION: u32 = 3;
pub const RPC_API_VERSION: u32 = 4;
pub const RPC_API_VERSIONS_ACCEPTED: &[u32] = &[4, 3];
pub const STORAGE_SCHEMA_VERSION: &str = "4";
pub const WALLET_FILE_VERSION: u32 = 3;
pub const NETWORK: &str = "testnet";

/// The release channel this binary was built for.
pub const RELEASE_CHANNEL: Channel = Channel::Stable;

/// External audit status. This is intentionally a string (not a boolean) so
/// every surface prints the same honest wording.
pub const AUDIT_STATUS: &str = "unaudited";
pub const AUDIT_NOTE: &str = "No external security audit has been commissioned or completed.";

/// Pinned minisign public key for release signatures and update manifests.
/// The matching secret key is never stored in the repository; CI receives it
/// as an encrypted repository secret. Rotating the key requires a release.
pub const RELEASE_PUBLIC_KEY: &str = include_str!("../../../keys/release-key.pub");

/// Update channel. Both channels serve the testnet-only build in v0.8.0.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Channel {
    #[default]
    Stable,
    Beta,
}

impl Channel {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Stable => "stable",
            Self::Beta => "beta",
        }
    }
}

impl fmt::Display for Channel {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for Channel {
    type Err = String;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value.trim().to_ascii_lowercase().as_str() {
            "stable" => Ok(Self::Stable),
            "beta" => Ok(Self::Beta),
            other => Err(format!(
                "unknown update channel '{other}' (expected stable or beta)"
            )),
        }
    }
}

/// Machine-readable release metadata embedded in every binary and in the
/// signed update manifest.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReleaseInfo {
    pub version: String,
    pub channel: Channel,
    pub protocol_version: String,
    pub tx_version: u8,
    pub block_version: u32,
    pub p2p_protocol_version: u32,
    pub rpc_api_version: u32,
    pub rpc_api_versions_accepted: Vec<u32>,
    pub storage_schema_version: String,
    pub wallet_file_version: u32,
    pub network: String,
    pub audit_status: String,
    pub audit_note: String,
}

impl ReleaseInfo {
    pub fn current() -> Self {
        Self {
            version: SOFTWARE_VERSION.to_string(),
            channel: RELEASE_CHANNEL,
            protocol_version: PROTOCOL_VERSION.to_string(),
            tx_version: TX_VERSION,
            block_version: BLOCK_VERSION,
            p2p_protocol_version: P2P_PROTOCOL_VERSION,
            rpc_api_version: RPC_API_VERSION,
            rpc_api_versions_accepted: RPC_API_VERSIONS_ACCEPTED.to_vec(),
            storage_schema_version: STORAGE_SCHEMA_VERSION.to_string(),
            wallet_file_version: WALLET_FILE_VERSION,
            network: NETWORK.to_string(),
            audit_status: AUDIT_STATUS.to_string(),
            audit_note: AUDIT_NOTE.to_string(),
        }
    }

    /// `kostacon --version` output. It deliberately includes the audit status
    /// and the testnet warning so a version string can never be mistaken for a
    /// production-ready release.
    pub fn render_version(&self) -> String {
        format!(
            "kostacon {version}\n\
             channel: {channel}\n\
             protocol: {protocol} (tx v{tx}, block v{block}, p2p v{p2p})\n\
             rpc api: v{rpc} (accepts v{accepted})\n\
             storage schema: {schema}\n\
             wallet file: v{wallet}\n\
             network: {network} ONLY - coins have no real value\n\
             audit: {audit} - {audit_note}\n\
             auto-update: opt-out available (--no-auto-update; manifest signatures are verified)",
            version = self.version,
            channel = self.channel,
            protocol = self.protocol_version,
            tx = self.tx_version,
            block = self.block_version,
            p2p = self.p2p_protocol_version,
            rpc = self.rpc_api_version,
            accepted = self
                .rpc_api_versions_accepted
                .iter()
                .map(u32::to_string)
                .collect::<Vec<_>>()
                .join(", v"),
            schema = self.storage_schema_version,
            wallet = self.wallet_file_version,
            network = self.network.to_ascii_uppercase(),
            audit = self.audit_status,
            audit_note = self.audit_note,
        )
    }

    /// Short single-line form used by updater and doctor output.
    pub fn one_line(&self) -> String {
        format!(
            "kostacon {} ({}, protocol {}, {} testnet, audit: {})",
            self.version, self.channel, self.protocol_version, self.network, self.audit_status
        )
    }
}

/// Parse a numeric semver-like version (`MAJOR.MINOR.PATCH`, optional leading
/// `v`). Pre-release/build suffixes are rejected for release versions so the
/// updater's ordering is unambiguous.
pub fn parse_version(value: &str) -> Option<(u64, u64, u64)> {
    let value = value.trim().trim_start_matches('v');
    let mut parts = value.split('.');
    let major = parts.next()?.parse().ok()?;
    let minor = parts.next()?.parse().ok()?;
    let patch = parts.next()?.parse().ok()?;
    if parts.next().is_some() {
        return None;
    }
    Some((major, minor, patch))
}

/// Compare two release versions. Invalid versions compare as `None`.
pub fn compare_versions(left: &str, right: &str) -> Option<std::cmp::Ordering> {
    Some(parse_version(left)?.cmp(&parse_version(right)?))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cmp::Ordering;

    #[test]
    fn version_output_contains_every_acceptance_field() {
        let text = ReleaseInfo::current().render_version();
        assert!(text.contains("channel: stable"));
        assert!(text.contains("protocol: 0.7.0"));
        assert!(text.contains("tx v3, block v3, p2p v3"));
        assert!(text.contains("rpc api: v4 (accepts v4, v3)"));
        assert!(text.contains("storage schema: 4"));
        assert!(text.contains("wallet file: v3"));
        assert!(text.contains("TESTNET") || text.contains("ONLY"));
        assert!(text.contains("audit: unaudited"));
        assert!(text.contains("auto-update"));
    }

    #[test]
    fn versions_compare_numerically_not_lexicographically() {
        assert_eq!(compare_versions("0.8.0", "0.7.0"), Some(Ordering::Greater));
        assert_eq!(compare_versions("0.10.0", "0.9.9"), Some(Ordering::Greater));
        assert_eq!(compare_versions("v0.8.0", "0.8.0"), Some(Ordering::Equal));
        assert_eq!(compare_versions("0.8.0", "0.8.1"), Some(Ordering::Less));
        assert_eq!(compare_versions("0.8", "0.8.0"), None);
        assert_eq!(compare_versions("0.8.0-beta", "0.8.0"), None);
    }

    #[test]
    fn channel_parses_and_renders() {
        assert_eq!("stable".parse::<Channel>(), Ok(Channel::Stable));
        assert_eq!(" BETA ".parse::<Channel>(), Ok(Channel::Beta));
        assert!("nightly".parse::<Channel>().is_err());
        assert_eq!(Channel::Beta.to_string(), "beta");
    }
}
