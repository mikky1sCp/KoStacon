//! Signed update manifest (schema 1).
//!
//! The manifest is a small JSON document published next to a detached
//! minisign signature (`update-manifest.json.minisig`). The client verifies
//! the signature with the public key compiled into the binary *before*
//! trusting any version, URL, checksum or compatibility field.

use crate::error::DistError;
use crate::minisign::{verify_bytes, PublicKey};
use crate::release::{compare_versions, parse_version, Channel, PROTOCOL_VERSION};
use serde::{Deserialize, Serialize};
use std::cmp::Ordering;

pub const MANIFEST_SCHEMA: u32 = 1;
pub const MANIFEST_FILE_NAME: &str = "update-manifest.json";
pub const MANIFEST_SIGNATURE_FILE_NAME: &str = "update-manifest.json.minisig";

/// Target triple used for build/update artifact selection.
pub fn host_target() -> &'static str {
    if cfg!(all(target_arch = "x86_64", target_os = "windows")) {
        "x86_64-pc-windows-msvc"
    } else if cfg!(all(target_arch = "x86_64", target_os = "macos")) {
        "x86_64-apple-darwin"
    } else if cfg!(all(target_arch = "aarch64", target_os = "macos")) {
        "aarch64-apple-darwin"
    } else if cfg!(all(
        target_arch = "x86_64",
        target_os = "linux",
        target_env = "musl"
    )) {
        "x86_64-unknown-linux-musl"
    } else if cfg!(all(target_arch = "x86_64", target_os = "linux")) {
        "x86_64-unknown-linux-gnu"
    } else {
        "unsupported"
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Component {
    /// Unified launcher plus CLI/TUI/devnet/diagnostics/faucet/explorer tools.
    All,
    Node,
    Wallet,
    Cli,
}

impl Component {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::All => "all",
            Self::Node => "node",
            Self::Wallet => "wallet",
            Self::Cli => "cli",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpdateArtifact {
    pub component: Component,
    /// Rust target triple, e.g. `x86_64-pc-windows-msvc`.
    pub target: String,
    /// File name installed into the KoStacon install directory.
    pub binary: String,
    /// Download URL of the single verified binary (not an archive).
    pub url: String,
    /// Lowercase SHA-256 of the binary.
    pub sha256: String,
    #[serde(default)]
    pub size: Option<u64>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpdateManifest {
    pub schema: u32,
    pub version: String,
    pub channel: Channel,
    /// Frozen protocol identity; changing this requires a manual migration.
    pub protocol_version: String,
    /// Oldest installed version that may update in place to `version`.
    pub min_compatible_version: String,
    pub published_at: String,
    #[serde(default)]
    pub notes_url: Option<String>,
    pub artifacts: Vec<UpdateArtifact>,
}

impl UpdateManifest {
    /// Validate structural fields without trusting the source of the manifest.
    pub fn validate(&self) -> Result<(), DistError> {
        if self.schema != MANIFEST_SCHEMA {
            return Err(DistError::UnsupportedManifestSchema(self.schema));
        }
        if parse_version(&self.version).is_none() {
            return Err(DistError::InvalidManifest(format!(
                "version '{}' is not MAJOR.MINOR.PATCH",
                self.version
            )));
        }
        if parse_version(&self.min_compatible_version).is_none() {
            return Err(DistError::InvalidManifest(format!(
                "min_compatible_version '{}' is not MAJOR.MINOR.PATCH",
                self.min_compatible_version
            )));
        }
        if compare_versions(&self.min_compatible_version, &self.version) == Some(Ordering::Greater)
        {
            return Err(DistError::InvalidManifest(
                "min_compatible_version is newer than the manifest version".into(),
            ));
        }
        if self.artifacts.is_empty() {
            return Err(DistError::InvalidManifest(
                "manifest contains no artifacts".into(),
            ));
        }
        let mut seen = std::collections::BTreeSet::new();
        for artifact in &self.artifacts {
            if artifact.target.trim().is_empty()
                || artifact.binary.trim().is_empty()
                || artifact.url.trim().is_empty()
            {
                return Err(DistError::InvalidManifest(
                    "artifact target, binary and url must be non-empty".into(),
                ));
            }
            if artifact.binary.contains(['/', '\\']) || artifact.binary.contains("..") {
                return Err(DistError::InvalidManifest(format!(
                    "artifact binary '{}' must be a plain file name",
                    artifact.binary
                )));
            }
            if artifact.sha256.len() != 64
                || !artifact
                    .sha256
                    .bytes()
                    .all(|byte| byte.is_ascii_hexdigit() && !byte.is_ascii_uppercase())
            {
                return Err(DistError::InvalidManifest(format!(
                    "artifact '{}' has an invalid sha256",
                    artifact.binary
                )));
            }
            if !(artifact.url.starts_with("https://")
                || artifact.url.starts_with("http://127.0.0.1")
                || artifact.url.starts_with("http://localhost")
                || artifact.url.starts_with("file://"))
            {
                return Err(DistError::InvalidManifest(format!(
                    "artifact '{}' must use https (or a loopback/file URL for local testing)",
                    artifact.binary
                )));
            }
            let key = format!(
                "{}:{}:{}",
                artifact.target,
                artifact.component.as_str(),
                artifact.binary
            );
            if !seen.insert(key) {
                return Err(DistError::InvalidManifest(format!(
                    "duplicate artifact entry '{}'",
                    artifact.binary
                )));
            }
        }
        Ok(())
    }

    /// Artifacts for the current host target.
    pub fn artifacts_for_host(&self) -> Vec<&UpdateArtifact> {
        let target = host_target();
        self.artifacts
            .iter()
            .filter(|artifact| artifact.target == target)
            .collect()
    }

    /// Find a single artifact by target and installed file name.
    pub fn artifact(&self, target: &str, binary: &str) -> Option<&UpdateArtifact> {
        self.artifacts
            .iter()
            .find(|artifact| artifact.target == target && artifact.binary == binary)
    }

    /// Decide what an installed version/channel should do.
    pub fn decision(
        &self,
        current_version: &str,
        installed_channel: Channel,
    ) -> Result<UpdateDecision, DistError> {
        self.validate()?;
        // Software updates must never silently change the frozen protocol.
        // A manifest for another protocol requires a manual migration path.
        if self.protocol_version != PROTOCOL_VERSION {
            return Ok(UpdateDecision::ProtocolMismatch {
                installed: PROTOCOL_VERSION.to_string(),
                offered: self.protocol_version.clone(),
            });
        }
        let current = parse_version(current_version).ok_or_else(|| {
            DistError::InvalidManifest(format!("invalid installed version '{current_version}'"))
        })?;
        let latest = parse_version(&self.version).expect("validated above");
        let minimum = parse_version(&self.min_compatible_version).expect("validated above");
        if self.channel != installed_channel {
            return Ok(UpdateDecision::ChannelMismatch {
                installed: installed_channel,
                offered: self.channel,
            });
        }
        if current < minimum {
            return Ok(UpdateDecision::TooOld {
                current: current_version.to_string(),
                minimum: self.min_compatible_version.clone(),
            });
        }
        match latest.cmp(&current) {
            Ordering::Greater => Ok(UpdateDecision::Available {
                current: current_version.to_string(),
                latest: self.version.clone(),
            }),
            _ => Ok(UpdateDecision::UpToDate {
                current: current_version.to_string(),
                latest: self.version.clone(),
            }),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UpdateDecision {
    UpToDate {
        current: String,
        latest: String,
    },
    Available {
        current: String,
        latest: String,
    },
    TooOld {
        current: String,
        minimum: String,
    },
    ChannelMismatch {
        installed: Channel,
        offered: Channel,
    },
    ProtocolMismatch {
        installed: String,
        offered: String,
    },
}

impl UpdateDecision {
    pub fn is_available(&self) -> bool {
        matches!(self, Self::Available { .. })
    }
}

/// Verify the detached minisign signature first, then parse and validate the
/// manifest. Returns the trusted manifest.
pub fn verify_and_parse_manifest(
    manifest_json: &[u8],
    signature_text: &str,
    public_key: &PublicKey,
) -> Result<UpdateManifest, DistError> {
    verify_bytes(public_key, manifest_json, signature_text)?;
    let manifest: UpdateManifest = serde_json::from_slice(manifest_json)
        .map_err(|error| DistError::InvalidManifest(error.to_string()))?;
    manifest.validate()?;
    Ok(manifest)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::minisign::{generate_keypair, sign_bytes};

    fn artifact(name: &str) -> UpdateArtifact {
        UpdateArtifact {
            component: Component::All,
            target: "x86_64-pc-windows-msvc".into(),
            binary: name.into(),
            url: format!("https://github.com/mikky1sCp/KoStacon/releases/download/v0.8.0/{name}"),
            sha256: "a".repeat(64),
            size: Some(42),
        }
    }

    fn manifest(version: &str, min: &str, channel: Channel) -> UpdateManifest {
        UpdateManifest {
            schema: 1,
            version: version.into(),
            channel,
            protocol_version: "0.7.0".into(),
            min_compatible_version: min.into(),
            published_at: "2027-01-01T00:00:00Z".into(),
            notes_url: None,
            artifacts: vec![artifact("kostacon.exe")],
        }
    }

    #[test]
    fn decision_distinguishes_update_uptodate_old_and_channel() {
        let m = manifest("0.8.0", "0.7.0", Channel::Stable);
        assert!(matches!(
            m.decision("0.7.0", Channel::Stable).unwrap(),
            UpdateDecision::Available { .. }
        ));
        assert!(matches!(
            m.decision("0.8.0", Channel::Stable).unwrap(),
            UpdateDecision::UpToDate { .. }
        ));
        assert!(matches!(
            m.decision("0.8.1", Channel::Stable).unwrap(),
            UpdateDecision::UpToDate { .. }
        ));
        assert!(matches!(
            m.decision("0.6.0", Channel::Stable).unwrap(),
            UpdateDecision::TooOld { .. }
        ));
        assert!(matches!(
            m.decision("0.7.0", Channel::Beta).unwrap(),
            UpdateDecision::ChannelMismatch { .. }
        ));
    }

    #[test]
    fn signature_is_verified_before_the_manifest_is_trusted() {
        let (seed, public) = generate_keypair();
        let text = serde_json::to_vec(&manifest("0.8.0", "0.7.0", Channel::Stable)).unwrap();
        let sig = sign_bytes(
            &seed,
            &text,
            "timestamp:1\tfile:update-manifest.json",
            "test",
        )
        .unwrap();
        let parsed = verify_and_parse_manifest(&text, &sig, &public).unwrap();
        assert_eq!(parsed.version, "0.8.0");

        let tampered = String::from_utf8(text.clone())
            .unwrap()
            .replace("0.8.0", "9.9.9");
        assert_eq!(
            verify_and_parse_manifest(tampered.as_bytes(), &sig, &public),
            Err(DistError::SignatureVerificationFailed)
        );
        let (_other_seed, other_public) = generate_keypair();
        assert!(verify_and_parse_manifest(&text, &sig, &other_public).is_err());
    }

    #[test]
    fn structural_validation_rejects_dangerous_or_broken_manifests() {
        let mut m = manifest("0.8.0", "0.7.0", Channel::Stable);
        m.schema = 2;
        assert_eq!(m.validate(), Err(DistError::UnsupportedManifestSchema(2)));

        let mut m = manifest("0.8.0", "0.7.0", Channel::Stable);
        m.version = "latest".into();
        assert!(m.validate().is_err());

        let m = manifest("0.8.0", "0.9.0", Channel::Stable);
        assert!(m.validate().is_err());

        let mut m = manifest("0.8.0", "0.7.0", Channel::Stable);
        m.artifacts[0].binary = "../evil.exe".into();
        assert!(m.validate().is_err());

        let mut m = manifest("0.8.0", "0.7.0", Channel::Stable);
        m.artifacts[0].sha256 = "ABC".into();
        assert!(m.validate().is_err());

        let mut m = manifest("0.8.0", "0.7.0", Channel::Stable);
        m.artifacts[0].url = "http://evil.example/payload.exe".into();
        assert!(m.validate().is_err());

        let mut m = manifest("0.8.0", "0.7.0", Channel::Stable);
        m.artifacts.push(m.artifacts[0].clone());
        assert!(m.validate().is_err());

        let mut m = manifest("0.8.0", "0.7.0", Channel::Stable);
        m.artifacts.clear();
        assert!(m.validate().is_err());
    }

    #[test]
    fn artifact_lookup_is_target_specific() {
        let m = manifest("0.8.0", "0.7.0", Channel::Stable);
        assert!(m
            .artifact("x86_64-pc-windows-msvc", "kostacon.exe")
            .is_some());
        assert!(m.artifact("aarch64-apple-darwin", "kostacon.exe").is_none());
        let host_artifacts = m.artifacts_for_host();
        if host_target() == "x86_64-pc-windows-msvc" {
            assert_eq!(host_artifacts.len(), 1);
        }
    }

    #[test]
    fn protocol_mismatch_is_not_offered_as_an_in_place_update() {
        let mut m = manifest("0.8.0", "0.7.0", Channel::Stable);
        m.protocol_version = "0.8.0".into();
        assert_eq!(
            m.decision("0.7.0", Channel::Stable),
            Ok(UpdateDecision::ProtocolMismatch {
                installed: "0.7.0".into(),
                offered: "0.8.0".into(),
            })
        );
    }
}
