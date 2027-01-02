//! Error type shared by the release, signature, manifest and updater modules.

use std::fmt;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DistError {
    InvalidPublicKey(String),
    InvalidSignature(String),
    KeyIdMismatch {
        expected: String,
        actual: String,
    },
    SignatureVerificationFailed,
    CommentSignatureFailed,
    InvalidManifest(String),
    UnsupportedManifestSchema(u32),
    UnsupportedChannel(String),
    UnsupportedTarget(String),
    VersionTooOld {
        current: String,
        minimum: String,
    },
    ChecksumMismatch {
        expected: String,
        actual: String,
    },
    Io(String),
    Command(String),
    HealthCheckFailed {
        binary: String,
        detail: String,
        rolled_back: bool,
    },
    RollbackFailed {
        binary: String,
        detail: String,
    },
}

impl fmt::Display for DistError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidPublicKey(detail) => write!(f, "invalid release public key: {detail}"),
            Self::InvalidSignature(detail) => write!(f, "invalid minisign signature: {detail}"),
            Self::KeyIdMismatch { expected, actual } => write!(
                f,
                "signature key id {actual} does not match the pinned release key id {expected}"
            ),
            Self::SignatureVerificationFailed => {
                write!(f, "signature verification failed: artifact was modified or signed by another key")
            }
            Self::CommentSignatureFailed => {
                write!(f, "trusted-comment signature verification failed")
            }
            Self::InvalidManifest(detail) => write!(f, "invalid update manifest: {detail}"),
            Self::UnsupportedManifestSchema(version) => {
                write!(f, "unsupported update manifest schema {version} (expected 1)")
            }
            Self::UnsupportedChannel(channel) => write!(f, "unsupported channel '{channel}'"),
            Self::UnsupportedTarget(target) => write!(f, "no update artifacts for target '{target}'"),
            Self::VersionTooOld { current, minimum } => write!(
                f,
                "installed version {current} is older than the minimum compatible version {minimum}; reinstall this release or migrate first"
            ),
            Self::ChecksumMismatch { expected, actual } => {
                write!(f, "SHA-256 mismatch (expected {expected}, got {actual})")
            }
            Self::Io(detail) => write!(f, "I/O error: {detail}"),
            Self::Command(detail) => write!(f, "command failed: {detail}"),
            Self::HealthCheckFailed {
                binary,
                detail,
                rolled_back,
            } => write!(
                f,
                "health check failed for {binary}: {detail}; {}",
                if *rolled_back {
                    "the previous version was restored"
                } else {
                    "ROLLBACK FAILED - reinstall the previous release manually"
                }
            ),
            Self::RollbackFailed { binary, detail } => write!(
                f,
                "could not roll back {binary}: {detail}; restore the .bak file manually"
            ),
        }
    }
}

impl std::error::Error for DistError {}

impl From<std::io::Error> for DistError {
    fn from(error: std::io::Error) -> Self {
        Self::Io(error.to_string())
    }
}
