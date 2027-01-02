//! Black-box tests for the unified `kostacon` launcher.

use std::fs;
use std::process::Command;

fn kostacon() -> Command {
    Command::new(env!("CARGO_BIN_EXE_kostacon"))
}

#[test]
fn version_reports_software_protocol_schema_channel_and_audit_status() {
    let output = kostacon().arg("--version").output().unwrap();
    assert!(output.status.success());
    let text = String::from_utf8_lossy(&output.stdout);
    for expected in [
        "kostacon 0.8.0",
        "channel: stable",
        "protocol: 0.7.0",
        "tx v3, block v3, p2p v3",
        "rpc api: v4",
        "storage schema: 4",
        "wallet file: v3",
        "TESTNET",
        "audit: unaudited",
    ] {
        assert!(text.contains(expected), "missing {expected:?} in:\n{text}");
    }
}

#[test]
fn no_auto_update_flag_disables_update_commands_before_any_network_access() {
    let output = kostacon()
        .args(["--no-auto-update", "update", "check"])
        .output()
        .unwrap();
    assert!(output.status.success());
    let text = String::from_utf8_lossy(&output.stdout);
    assert!(text.contains("disabled for this invocation"), "{text}");
}

#[test]
fn update_rejects_a_manifest_with_a_bad_signature() {
    let dir = tempfile::tempdir().unwrap();
    let manifest = dir.path().join("manifest.json");
    let signature = dir.path().join("manifest.json.minisig");
    // A structurally valid manifest signed by a throwaway key: the launcher
    // must reject it because the pinned release key did not sign it.
    let artifact = serde_json::json!({
        "component": "all",
        "target": kostacon_dist::host_target(),
        "binary": "kostacon",
        "url": "https://example.invalid/kostacon",
        "sha256": "0".repeat(64),
        "size": 1
    });
    let document = serde_json::json!({
        "schema": 1,
        "version": "9.9.9",
        "channel": "stable",
        "protocol_version": "0.7.0",
        "min_compatible_version": "0.8.0",
        "published_at": "2027-01-02T00:00:00Z",
        "artifacts": [artifact]
    });
    fs::write(&manifest, serde_json::to_vec(&document).unwrap()).unwrap();
    let (seed, _public) = kostacon_dist::generate_keypair();
    fs::write(
        &signature,
        kostacon_dist::sign_bytes(&seed, &fs::read(&manifest).unwrap(), "test", "test").unwrap(),
    )
    .unwrap();
    let output = kostacon()
        .arg("update")
        .arg("verify-manifest")
        .arg("--manifest")
        .arg(&manifest)
        .arg("--signature")
        .arg(&signature)
        .output()
        .unwrap();
    assert!(!output.status.success());
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(text.contains("refusing manifest"), "{text}");
}

#[test]
fn unknown_command_is_reported_clearly() {
    let output = kostacon().arg("definitely-not-a-command").output().unwrap();
    assert_eq!(output.status.code(), Some(2));
    let text = String::from_utf8_lossy(&output.stderr);
    assert!(text.contains("unknown command"), "{text}");
}
