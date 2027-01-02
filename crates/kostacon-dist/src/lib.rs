//! KoStacon v0.8.0 distribution layer: release identity, minisign-compatible
//! signing/verification, signed update manifests and atomic rollback-safe
//! updates.
//!
//! This crate is presentation and distribution tooling only. It does not
//! change the frozen protocol, storage schema, RPC API or wallet format.

#![forbid(unsafe_code)]

pub mod error;
pub mod manifest;
pub mod minisign;
pub mod release;
pub mod updater;

pub use error::DistError;
pub use manifest::{
    host_target, verify_and_parse_manifest, Component, UpdateArtifact, UpdateDecision,
    UpdateManifest, MANIFEST_FILE_NAME, MANIFEST_SCHEMA, MANIFEST_SIGNATURE_FILE_NAME,
};
pub use minisign::{generate_keypair, sign_bytes, verify_bytes, PublicKey};
pub use release::{
    compare_versions, parse_version, Channel, ReleaseInfo, AUDIT_NOTE, AUDIT_STATUS, BLOCK_VERSION,
    NETWORK, P2P_PROTOCOL_VERSION, PROTOCOL_VERSION, RELEASE_CHANNEL, RELEASE_PUBLIC_KEY,
    RPC_API_VERSION, SOFTWARE_VERSION, STORAGE_SCHEMA_VERSION, TX_VERSION, WALLET_FILE_VERSION,
};
pub use updater::{
    apply_plan, backup_path, curl_download, curl_get_text, plan_health_check,
    run_version_health_check, select_installed_artifacts, verify_artifact_file, verify_file_sha256,
    ApplyReport, StagedUpdate, UpdatePlan,
};
