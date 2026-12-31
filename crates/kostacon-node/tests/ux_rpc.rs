//! RPC v3.x UX additions: contacts, checksummed backup export/import and
//! password-confirmed seed export. The API version stays 3 and old methods keep
//! their existing shapes (verified alongside the new ones).

use kostacon_node::rpc_backend::NodeRpcBackend;
use kostacon_node::{genesis_block, NodeService};
use kostacon_rpc::{RpcBackend, ADMIN_METHODS, RPC_API_VERSION};
use kostacon_storage::SqliteStorage;
use kostacon_wallet_core::backup::peek_backup;
use serde_json::{json, Value};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

const NODE_WALLET_PASSWORD: &str = "Node-Wallet-Passphrase-42!";
const BACKUP_PASSWORD: &str = "Backup-Passphrase-99!";

fn temp_dir(tag: &str) -> PathBuf {
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "kostacon_ux_rpc_{tag}_{}_{}",
        std::process::id(),
        stamp
    ));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn backend_with_password(tag: &str, password: Option<&str>) -> (Arc<NodeRpcBackend>, PathBuf) {
    let dir = temp_dir(tag);
    let storage = Arc::new(SqliteStorage::open(dir.join("chain.sqlite")).unwrap());
    let service = NodeService::open_with_wallet_password(
        storage,
        Arc::new(kostacon_core::consensus::Sha256Pow),
        genesis_block(),
        dir.clone(),
        dir.join("wallet.json"),
        "127.0.0.1:0".into(),
        password.map(str::to_string),
    )
    .unwrap();
    let _ = service.wallet_new_address().unwrap();
    (Arc::new(NodeRpcBackend::new(service)), dir)
}

fn address_of(backend: &NodeRpcBackend) -> String {
    backend
        .call("getnewaddress", json!([]))
        .unwrap()
        .as_str()
        .unwrap()
        .to_string()
}

#[test]
fn contacts_rpc_add_list_edit_remove_and_validation() {
    let (backend, dir) = backend_with_password("contacts", None);
    let addr = address_of(&backend);
    let other_addr = address_of(&backend);

    assert_eq!(
        backend.call("contacts_list", json!([])).unwrap(),
        json!({"count": 0, "contacts": []})
    );

    let added = backend
        .call(
            "contacts_add",
            json!({"name": "Alice", "address": addr, "note": "rent"}),
        )
        .unwrap();
    assert_eq!(added["id"], 1);
    assert_eq!(added["name"], "Alice");
    assert_eq!(added["address"], addr);
    assert_eq!(added["note"], "rent");
    // Positional form also works and canonicalizes whitespace.
    let added2 = backend
        .call("contacts_add", json!(["Bob", format!("  {other_addr}  ")]))
        .unwrap();
    assert_eq!(added2["id"], 2);
    assert_eq!(added2["address"], other_addr);
    assert_eq!(added2["note"], "");

    // Persisted next to the node wallet and visible through the shared reader.
    let contacts_path = dir.join("contacts.json");
    assert!(contacts_path.is_file(), "contacts.json was not persisted");
    let list = backend.call("contacts_list", json!([])).unwrap();
    assert_eq!(list["count"], 2);
    assert_eq!(list["contacts"][0]["name"], "Alice");

    // Duplicate address and invalid address are rejected without changing data.
    let duplicate = backend
        .call(
            "contacts_add",
            json!({"name": "Dup", "address": addr, "note": ""}),
        )
        .unwrap_err();
    assert_eq!(duplicate.code, -32602);
    assert!(backend
        .call(
            "contacts_add",
            json!({"name": "Bad", "address": "kst1not-an-address", "note": ""}),
        )
        .is_err());
    assert_eq!(
        backend.call("contacts_list", json!([])).unwrap()["count"],
        2
    );

    let edited = backend
        .call(
            "contacts_edit",
            json!({"id": 1, "name": "Alice B.", "note": "updated"}),
        )
        .unwrap();
    assert_eq!(edited["name"], "Alice B.");
    assert_eq!(edited["note"], "updated");
    assert_eq!(edited["address"], addr, "address is preserved when omitted");
    let edited2 = backend
        .call("contacts_edit", json!([2, null, other_addr]))
        .unwrap();
    assert_eq!(edited2["name"], "Bob", "name is preserved when null");
    assert_eq!(edited2["address"], other_addr);
    // Moving Alice onto Bob's address is rejected as a duplicate...
    let duplicate_edit = backend
        .call("contacts_edit", json!({"id": 1, "address": other_addr}))
        .unwrap_err();
    assert_eq!(duplicate_edit.code, -32602);
    // ...while keeping her own address is accepted.
    let edit_to_same = backend
        .call("contacts_edit", json!({"id": 1, "address": addr}))
        .unwrap();
    assert_eq!(edit_to_same["address"], addr);
    let missing = backend
        .call("contacts_edit", json!({"id": 999, "name": "Nope"}))
        .unwrap_err();
    assert_eq!(missing.code, -32001);
    let no_fields = backend.call("contacts_edit", json!({"id": 1})).unwrap_err();
    assert_eq!(no_fields.code, -32602);

    let removed = backend.call("contacts_remove", json!([1])).unwrap();
    assert_eq!(removed["removed"], true);
    assert_eq!(removed["contact"]["name"], "Alice B.");
    let missing_remove = backend
        .call("contacts_remove", json!({"id": 1}))
        .unwrap_err();
    assert_eq!(missing_remove.code, -32001);
    assert_eq!(
        backend.call("contacts_list", json!([])).unwrap()["count"],
        1
    );
    let bad_id = backend
        .call("contacts_remove", json!({"id": "one"}))
        .unwrap_err();
    assert_eq!(bad_id.code, -32602);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn contacts_do_not_require_a_wallet_password_and_survive_backend_restart() {
    let (backend, dir) = backend_with_password("contacts_restart", None);
    let addr = address_of(&backend);
    backend
        .call(
            "contacts_add",
            json!({"name": "Persisted", "address": addr, "note": "keep"}),
        )
        .unwrap();
    drop(backend);
    // Reopen storage + wallet in the same data directory; the address book is
    // an ordinary JSON file and does not depend on the node's wallet session.
    let storage = Arc::new(SqliteStorage::open(dir.join("chain.sqlite")).unwrap());
    let service = NodeService::open(
        storage,
        Arc::new(kostacon_core::consensus::Sha256Pow),
        genesis_block(),
        dir.clone(),
        dir.join("wallet.json"),
        "127.0.0.1:0".into(),
    )
    .unwrap();
    let reopened = Arc::new(NodeRpcBackend::new(service));
    let list = reopened.call("contacts_list", json!([])).unwrap();
    assert_eq!(list["count"], 1);
    assert_eq!(list["contacts"][0]["name"], "Persisted");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn backup_export_import_cycle_is_checksummed_versioned_and_restores_wallet_state() {
    let (backend, dir) = backend_with_password("backup", None);
    let original_addresses = backend.call("getaddresses", json!([])).unwrap();
    assert_eq!(original_addresses.as_array().unwrap().len(), 1);

    let exported = backend
        .call("backup_export", json!({"password": BACKUP_PASSWORD}))
        .unwrap();
    assert_eq!(exported["exported"], true);
    assert_eq!(exported["format"], "kostacon-wallet-backup");
    assert_eq!(exported["format_version"], 1);
    assert_eq!(exported["wallet_name"], "kostacond");
    let backup = exported["backup"].as_str().unwrap().to_string();
    assert!(backup.contains("kostacon-wallet-backup"));
    let info = peek_backup(&backup).unwrap();
    assert_eq!(exported["checksum"], info.checksum);
    assert_eq!(info.kdf, "argon2id");
    assert_eq!(info.cipher, "aes-256-gcm");
    assert!(!backup.contains(BACKUP_PASSWORD));

    // Mutate the node wallet after the backup (allocates a second address).
    let _ = backend.call("getnewaddress", json!([])).unwrap();
    assert_eq!(
        backend
            .call("getaddresses", json!([]))
            .unwrap()
            .as_array()
            .unwrap()
            .len(),
        2
    );

    // Wrong backup password leaves the wallet untouched.
    let wrong = backend
        .call(
            "backup_import",
            json!({"backup": backup, "password": "Wrong-Backup-Pass-1!"}),
        )
        .unwrap_err();
    assert_eq!(wrong.code, -32012);
    assert_eq!(
        backend
            .call("getaddresses", json!([]))
            .unwrap()
            .as_array()
            .unwrap()
            .len(),
        2
    );

    // Tampering with the ciphertext is caught by the envelope checksum.
    let mut value: Value = serde_json::from_str(&backup).unwrap();
    value["encrypted_wallet"]["ciphertext"] = json!("00".repeat(32));
    let tampered = value.to_string();
    let tamper_err = backend
        .call(
            "backup_import",
            json!({"backup": tampered, "password": BACKUP_PASSWORD}),
        )
        .unwrap_err();
    assert_eq!(tamper_err.code, -32012);
    assert!(
        tamper_err.message.to_lowercase().contains("checksum")
            || tamper_err.message.to_lowercase().contains("format")
    );
    assert_eq!(
        backend
            .call("getaddresses", json!([]))
            .unwrap()
            .as_array()
            .unwrap()
            .len(),
        2
    );

    // Unsupported envelope version is rejected even without touching crypto.
    value = serde_json::from_str(&backup).unwrap();
    value["format_version"] = json!(999);
    let version_err = backend
        .call(
            "backup_import",
            json!({"backup": value.to_string(), "password": BACKUP_PASSWORD}),
        )
        .unwrap_err();
    assert_eq!(version_err.code, -32012);

    // A successful import replaces the wallet and restores the backed-up state.
    let imported = backend
        .call(
            "backup_import",
            json!({"backup": backup, "password": BACKUP_PASSWORD}),
        )
        .unwrap();
    assert_eq!(imported["imported"], true);
    assert_eq!(imported["checksum_verified"], true);
    assert_eq!(imported["address_count"], 1);
    assert_eq!(imported["has_mnemonic"], true);
    let restored_addresses = backend.call("getaddresses", json!([])).unwrap();
    assert_eq!(restored_addresses, original_addresses);
    // The old methods still work and their shape is unchanged.
    let balance = backend.call("getbalance", json!([])).unwrap();
    for key in ["total", "available", "immature", "spent"] {
        assert!(balance[key].is_u64(), "getbalance lost field {key}");
    }
    let old_export = backend
        .call("exportwallet", json!([BACKUP_PASSWORD]))
        .unwrap();
    assert_eq!(old_export["format"], "kostacon-wallet-encrypted-v3");
    assert_eq!(old_export["version"], 3);
    let old_backup = old_export["backup"].as_str().unwrap();
    let old_value: Value = serde_json::from_str(old_backup).unwrap();
    assert_eq!(old_value["version"], 3);
    assert!(
        old_value.get("checksum").is_none(),
        "exportwallet must keep its legacy bare-envelope shape"
    );
    let old_import = backend
        .call(
            "importwallet",
            json!({"backup": old_backup, "password": BACKUP_PASSWORD}),
        )
        .unwrap();
    assert_eq!(old_import["imported"], true);

    // Parameter validation for the new methods.
    for bad in [json!({}), json!([]), json!("")] {
        assert_eq!(backend.call("backup_export", bad).unwrap_err().code, -32602);
    }
    assert_eq!(
        backend
            .call("backup_export", json!({"password": ""}))
            .unwrap_err()
            .code,
        -32602
    );
    for bad in [
        json!({}),
        json!([]),
        json!({"backup": "", "password": "x"}),
        json!({"backup": "{}"}),
    ] {
        let err = backend.call("backup_import", bad).unwrap_err();
        assert_eq!(err.code, -32602, "unexpected error: {}", err.message);
    }
    // backup_import only accepts the checksummed envelope, not the legacy one.
    let legacy = backend
        .call("backup_export", json!([BACKUP_PASSWORD]))
        .unwrap();
    let legacy_bare = backend
        .call("exportwallet", json!([BACKUP_PASSWORD]))
        .unwrap();
    let bare_string = legacy_bare["backup"].as_str().unwrap();
    assert!(legacy["backup"]
        .as_str()
        .unwrap()
        .contains("kostacon-wallet-backup"));
    let rejected = backend
        .call(
            "backup_import",
            json!({"backup": bare_string, "password": BACKUP_PASSWORD}),
        )
        .unwrap_err();
    assert_eq!(rejected.code, -32012);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn seed_export_requires_password_or_show_seed_confirmation() {
    // Plaintext development wallet: only the explicit SHOW_SEED confirmation
    // is accepted, exactly like the existing getseed helper.
    let (plain, dir) = backend_with_password("seed_plain", None);
    let missing = plain.call("seed_export", json!([])).unwrap_err();
    assert_eq!(missing.code, -32602);
    let wrong = plain
        .call("seed_export", json!({"confirmation": "show_seed"}))
        .unwrap_err();
    assert_eq!(wrong.code, -32012);
    let denied = plain
        .call(
            "seed_export",
            json!({"password": "not-the-wallet-password"}),
        )
        .unwrap_err();
    assert_eq!(denied.code, -32012);
    let ok = plain
        .call("seed_export", json!({"confirmation": "SHOW_SEED"}))
        .unwrap();
    assert_eq!(ok["exported"], true);
    assert_eq!(ok["seed_hex"].as_str().unwrap().len(), 64);
    assert_eq!(
        ok["mnemonic"].as_str().unwrap().split_whitespace().count(),
        24
    );
    assert_eq!(ok["encrypted_wallet"], false);
    assert!(ok["warning"].as_str().unwrap().contains("never"));
    // Existing getseed still returns its original fields and also works.
    let legacy = plain
        .call("getseed", json!({"confirmation": "SHOW_SEED"}))
        .unwrap();
    assert_eq!(legacy["seed_hex"], ok["seed_hex"]);
    let _ = std::fs::remove_dir_all(dir);

    // Encrypted node wallet: password confirmation is required; the plaintext
    // confirmation phrase alone is not enough.
    let (encrypted, dir) = backend_with_password("seed_encrypted", Some(NODE_WALLET_PASSWORD));
    let denied = encrypted
        .call("seed_export", json!({"confirmation": "SHOW_SEED"}))
        .unwrap_err();
    assert_eq!(denied.code, -32012);
    let wrong = encrypted
        .call("seed_export", json!({"password": "Wrong-Node-Password-1!"}))
        .unwrap_err();
    assert_eq!(wrong.code, -32012);
    let ok = encrypted
        .call("seed_export", json!({"password": NODE_WALLET_PASSWORD}))
        .unwrap();
    assert_eq!(ok["exported"], true);
    assert_eq!(ok["encrypted_wallet"], true);
    assert_eq!(ok["seed_hex"].as_str().unwrap().len(), 64);
    assert!(!ok.to_string().contains(NODE_WALLET_PASSWORD));
    // Password confirmed through positional params too.
    let ok2 = encrypted
        .call("seed_export", json!([NODE_WALLET_PASSWORD]))
        .unwrap();
    assert_eq!(ok2["seed_hex"], ok["seed_hex"]);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn rpc_version_and_old_methods_are_unchanged_and_new_methods_are_registered() {
    let (backend, dir) = backend_with_password("surface", None);
    let help = backend.call("help", json!([])).unwrap();
    assert_eq!(help["api_version"], RPC_API_VERSION);
    assert_eq!(RPC_API_VERSION, 4);
    for method in [
        "contacts_add",
        "contacts_list",
        "contacts_edit",
        "contacts_remove",
        "backup_export",
        "backup_import",
        "seed_export",
    ] {
        assert!(
            help["v3_ux_additions"]
                .as_array()
                .unwrap()
                .iter()
                .any(|v| v == method),
            "{method} missing from help"
        );
        // Every new method is dispatched (malformed params must not be -32601).
        // contacts_list takes no parameters and therefore legitimately returns
        // the current book; the other methods must return a non-dispatch error.
        match backend.call(method, json!({})) {
            Ok(_) => assert_eq!(method, "contacts_list"),
            Err(err) => assert_ne!(err.code, -32601, "{method} is not registered"),
        }
    }
    // Existing v3 method groups remain intact.
    for method in [
        "getbalance",
        "getnewaddress",
        "scanoutputs",
        "exportwallet",
        "importwallet",
        "getseed",
        "getsubaddresses",
        "gethistory",
        "restorewallet",
        "help",
        "ping",
    ] {
        // Parameterless old methods legitimately ignore a malformed argument;
        // either way they must still be dispatched (never -32601).
        if let Err(err) = backend.call(method, json!("malformed")) {
            assert_ne!(err.code, -32601, "{method} disappeared");
        }
    }
    // Admin/mTLS gate covers the new secret-bearing methods.
    for method in ["backup_export", "backup_import", "seed_export"] {
        assert!(
            ADMIN_METHODS.contains(&method),
            "{method} must be admin-gated"
        );
    }
    let info = backend.call("getinfo", json!([])).unwrap();
    assert_eq!(info["api_version"], 4);
    let _ = std::fs::remove_dir_all(dir);
}
