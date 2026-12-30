//! Black-box CLI integration tests. Each test spawns the real
//! `kostacon-wallet-cli` binary, talks to a loopback JSON-RPC test server
//! (wallet-core `MemoryRpcServer`) and checks the complete user scenario.

use kostacon_wallet::Wallet as LowLevelWallet;
use kostacon_wallet_core::{MemoryChain, MemoryRpcServer};
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

const PASSWORD: &str = "Correct-Horse-Battery-Staple-42!";
const NEW_PASSWORD: &str = "A-Different-Strong-Pass-77!";
const BACKUP_PASSWORD: &str = "Backup-Passphrase-99!";
const WEAK_PASSWORD: &str = "short";

fn bin() -> &'static str {
    env!("CARGO_BIN_EXE_kostacon-wallet-cli")
}

fn run(home: &Path, args: &[&str], envs: &[(&str, &str)]) -> Output {
    let mut command = Command::new(bin());
    command
        .arg("--home")
        .arg(home)
        .arg("--no-color")
        .args(args)
        .env("NO_COLOR", "1")
        .env_remove("KOSTACON_HOME")
        .env_remove("KOSTACON_WALLET_PASSWORD")
        .env_remove("KOSTACON_NEW_WALLET_PASSWORD")
        .env_remove("KOSTACON_BACKUP_PASSWORD")
        .env_remove("KOSTACON_RPC_TOKEN")
        .env_remove("KOSTACON_RPC_CA");
    for (key, value) in envs {
        command.env(key, value);
    }
    command.output().expect("spawn kostacon-wallet-cli")
}

fn stdout(output: &Output) -> String {
    String::from_utf8_lossy(&output.stdout).into_owned()
}

fn stderr(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

fn ok_json(home: &Path, args: &[&str], envs: &[(&str, &str)]) -> Value {
    let output = run(home, args, envs);
    assert!(
        output.status.success(),
        "command {args:?} failed\nstdout: {}\nstderr: {}",
        stdout(&output),
        stderr(&output)
    );
    serde_json::from_str(&stdout(&output)).unwrap_or_else(|e| {
        panic!(
            "command {args:?} did not print valid JSON: {e}\nstdout: {}",
            stdout(&output)
        )
    })
}

fn ok_text(home: &Path, args: &[&str], envs: &[(&str, &str)]) -> String {
    let output = run(home, args, envs);
    assert!(
        output.status.success(),
        "command {args:?} failed\nstdout: {}\nstderr: {}",
        stdout(&output),
        stderr(&output)
    );
    stdout(&output)
}

fn fails(home: &Path, args: &[&str], envs: &[(&str, &str)]) -> String {
    let output = run(home, args, envs);
    assert!(
        !output.status.success(),
        "command {args:?} unexpectedly succeeded\nstdout: {}",
        stdout(&output)
    );
    format!("{}{}", stdout(&output), stderr(&output))
}

fn wallet_env(pw: &'static str) -> Vec<(&'static str, &'static str)> {
    vec![("KOSTACON_WALLET_PASSWORD", pw)]
}

fn create_wallet(home: &Path, name: &str) -> Value {
    ok_json(
        home,
        &["create", "--name", name, "--json"],
        &wallet_env(PASSWORD),
    )
}

fn export_seed(home: &Path) -> Value {
    ok_json(
        home,
        &["--json", "export", "--confirm", "SHOW SEED"],
        &wallet_env(PASSWORD),
    )
}

fn write_private(path: &Path, content: &str) {
    std::fs::write(path, content).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600)).unwrap();
    }
}

fn no_secret_in_tree(root: &Path, secrets: &[&str]) {
    fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
        if let Ok(entries) = std::fs::read_dir(dir) {
            for entry in entries.flatten() {
                let path = entry.path();
                if path.is_dir() {
                    walk(&path, out);
                } else if path.is_file() {
                    out.push(path);
                }
            }
        }
    }
    let mut files = Vec::new();
    walk(root, &mut files);
    for file in files {
        let bytes = std::fs::read(&file).unwrap();
        let text = String::from_utf8_lossy(&bytes);
        for secret in secrets {
            assert!(
                !text.contains(secret),
                "{} contains a plaintext secret ({})",
                file.display(),
                &secret[..secret.len().min(12)]
            );
        }
    }
}

/// Bootstrap a gap-20 wallet from a fresh phrase so that restore comparisons
/// are not affected by the address-gap policy (the fixture wallet also uses
/// indices 0..=2 for its coinbases).
struct ChainFixture {
    _temp: tempfile::TempDir,
    home: PathBuf,
    phrase: String,
    seed_hex: String,
    _server: MemoryRpcServer,
    chain: MemoryChain,
    url: String,
}

fn chain_fixture() -> ChainFixture {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path().join("data");
    create_wallet(&home, "bootstrap");
    let exported = export_seed(&home);
    let phrase = exported["mnemonic"].as_str().unwrap().to_string();
    let seed_hex = exported["seed_hex"].as_str().unwrap().to_string();
    ok_json(
        &home,
        &["delete", "--name", "bootstrap", "--yes", "--json"],
        &wallet_env(PASSWORD),
    );
    let phrase_file = temp.path().join("alice.mnemonic");
    write_private(&phrase_file, &format!("{phrase}\n"));
    let imported = ok_json(
        &home,
        &[
            "import",
            "--name",
            "alice",
            "--mnemonic-file",
            phrase_file.to_str().unwrap(),
            "--address-gap",
            "20",
            "--json",
        ],
        &wallet_env(PASSWORD),
    );
    assert_eq!(imported["wallet"]["name"], "alice");
    let bytes = kostacon_crypto::hash::hex_decode(&seed_hex).unwrap();
    let mut seed = [0u8; 32];
    seed.copy_from_slice(&bytes);
    let chain = MemoryChain::from_seed(seed, 18);
    let server = MemoryRpcServer::start(chain.clone()).unwrap();
    let url = server.url();
    ChainFixture {
        _temp: temp,
        home,
        phrase,
        seed_hex,
        _server: server,
        chain,
        url,
    }
}

#[test]
fn cli_create_receive_send_restore_from_seed_end_to_end() {
    let fx = chain_fixture();
    let home = &fx.home;
    let env = wallet_env(PASSWORD);

    // The new wallet is encrypted on disk and never stores the password.
    no_secret_in_tree(
        &fx.home,
        &[PASSWORD, fx.phrase.as_str(), fx.seed_hex.as_str()],
    );
    let address = ok_json(home, &["address", "--json"], &env);
    assert_eq!(
        address["index"], 20,
        "gap 20 means current address is index 20"
    );
    assert_eq!(address["is_subaddress"], true);
    let address_before = address["address"].as_str().unwrap().to_string();

    // Receive: sync from the node. Coinbases pay the main address (index 0).
    let first = ok_json(home, &["balance", "--node", &fx.url, "--json"], &env);
    assert_eq!(first["height"], 17);
    assert!(first["balance"]["total"].as_u64().unwrap() > 0);
    assert!(first["balance"]["available"].as_u64().unwrap() > 0);

    // A fresh subaddress becomes the receiving address and is persisted.
    let new_addr = ok_json(home, &["subaddress", "new", "--json"], &env);
    assert_eq!(new_addr["index"], 21);
    assert_eq!(new_addr["is_subaddress"], true);
    let listed = ok_json(home, &["subaddress", "list", "--json"], &env);
    assert_eq!(listed.as_array().unwrap().len(), 22);
    assert_eq!(listed.as_array().unwrap().last().unwrap()["index"], 21);
    let current = ok_json(home, &["address", "--json"], &env);
    assert_eq!(current["address"], new_addr["address"]);
    let _ = address_before;

    let history = ok_json(home, &["history", "--node", &fx.url, "--json"], &env);
    let history = history.as_array().unwrap();
    assert!(!history.is_empty());
    assert!(history.iter().all(|r| r["kind"] == "coinbase"));
    assert_eq!(history[0]["height"], 17, "newest output first");

    // History filters and CSV output.
    let coinbase = ok_json(
        home,
        &[
            "history", "--node", &fx.url, "--filter", "coinbase", "--limit", "3", "--json",
        ],
        &env,
    );
    assert_eq!(coinbase.as_array().unwrap().len(), 3);
    let csv = ok_text(
        home,
        &[
            "history", "--node", &fx.url, "--filter", "coinbase", "--limit", "2", "--csv",
        ],
        &env,
    );
    let csv_lines: Vec<&str> = csv.lines().collect();
    assert_eq!(csv_lines.len(), 3);
    assert!(csv_lines[0].starts_with("txid,output_index,address_index,kind,amount_atomic"));

    // Send: a non-interactive call without --yes is refused before broadcast.
    let recipient = LowLevelWallet::from_seed([0x99; 32]).address_at(0).encode();
    let refused = fails(
        home,
        &[
            "send", "--to", &recipient, "--amount", "5", "--node", &fx.url,
        ],
        &env,
    );
    assert!(
        refused.to_ascii_lowercase().contains("confirmation"),
        "{refused}"
    );
    assert_eq!(fx.chain.pending_len(), 0);

    // Invalid address and insufficient amount leave the mempool empty.
    let bad_addr = fails(
        home,
        &[
            "send",
            "--to",
            "kst1not-an-address",
            "--amount",
            "5",
            "--node",
            &fx.url,
            "--yes",
        ],
        &env,
    );
    assert!(
        bad_addr.to_ascii_lowercase().contains("address"),
        "{bad_addr}"
    );
    let too_much = fails(
        home,
        &[
            "send", "--to", &recipient, "--amount", "999999", "--node", &fx.url, "--yes",
        ],
        &env,
    );
    assert!(
        too_much.to_ascii_lowercase().contains("insufficient"),
        "{too_much}"
    );
    assert_eq!(fx.chain.pending_len(), 0);

    // Confirmed send builds and signs locally, then submits the raw transaction.
    let receipt = ok_json(
        home,
        &[
            "send", "--to", &recipient, "--amount", "5", "--node", &fx.url, "--yes", "--json",
        ],
        &env,
    );
    let txid = receipt["txid"].as_str().unwrap().to_string();
    assert_eq!(txid.len(), 64);
    assert_eq!(receipt["amount_atomic"], 500_000_000u64);
    assert_eq!(receipt["status"], "submitted");
    assert_eq!(fx.chain.pending_len(), 1);

    // Pending transaction is not yet in the balance/history.
    let pending = ok_json(home, &["balance", "--node", &fx.url, "--json"], &env);
    assert_eq!(pending["height"], 17);
    assert_eq!(pending["balance"], first["balance"]);

    // Mine it: the original wallet sees its change output.
    let mined = fx.chain.mine_pending().expect("pending tx mined");
    assert_eq!(mined.header.height, 18);
    let after = ok_json(home, &["balance", "--node", &fx.url, "--json"], &env);
    assert_eq!(after["height"], 18);
    assert_ne!(after["balance"], first["balance"]);
    let after_history = ok_json(home, &["history", "--node", &fx.url, "--json"], &env);
    assert!(after_history
        .as_array()
        .unwrap()
        .iter()
        .any(|r| r["txid"] == txid));

    // Restore from the seed phrase in a second wallet and compare the full state.
    let restore_file = fx._temp.path().join("restore.mnemonic");
    write_private(&restore_file, &format!("{}\n", fx.phrase));
    let restored = ok_json(
        home,
        &[
            "import",
            "--name",
            "restored",
            "--mnemonic-file",
            restore_file.to_str().unwrap(),
            "--start-height",
            "0",
            "--address-gap",
            "20",
            "--json",
        ],
        &env,
    );
    assert_eq!(restored["wallet"]["name"], "restored");
    assert_eq!(restored["wallet"]["has_mnemonic"], true);
    let restored_balance = ok_json(home, &["balance", "--node", &fx.url, "--json"], &env);
    assert_eq!(restored_balance["height"], 18);
    assert_eq!(restored_balance["balance"], after["balance"]);
    let restored_history = ok_json(home, &["history", "--node", &fx.url, "--json"], &env);
    assert_eq!(restored_history, after_history);

    // The encrypted backup export works too (content is checked in the next test).
    // Seed disclosure without re-confirmation is refused.
    let no_confirm = fails(home, &["--json", "export"], &env);
    assert!(
        no_confirm.to_ascii_lowercase().contains("confirmation"),
        "{no_confirm}"
    );
    let wrong_confirm = fails(home, &["--json", "export", "--confirm", "show seed"], &env);
    assert!(
        wrong_confirm.to_ascii_lowercase().contains("incorrect"),
        "{wrong_confirm}"
    );

    // Wrong password on another process cannot unlock the wallet.
    let wrong_pw = fails(
        home,
        &["balance", "--node", &fx.url, "--json"],
        &[("KOSTACON_WALLET_PASSWORD", "Wrong-Password-123!")],
    );
    assert!(
        wrong_pw.to_ascii_lowercase().contains("password") || wrong_pw.contains("decryption"),
        "{wrong_pw}"
    );
}

#[test]
fn cli_backup_export_delete_import_roundtrip_verifies_checksum_and_version() {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path().join("data");
    let created = create_wallet(&home, "vault");
    let address = created["address"]["address"].as_str().unwrap().to_string();
    let exported = export_seed(&home);
    let seed_hex = exported["seed_hex"].as_str().unwrap().to_string();
    let mut seed = [0u8; 32];
    seed.copy_from_slice(&kostacon_crypto::hash::hex_decode(&seed_hex).unwrap());
    let chain = MemoryChain::from_seed(seed, 18);
    let server = MemoryRpcServer::start(chain.clone()).unwrap();
    let url = server.url();
    let before = ok_json(
        &home,
        &["balance", "--node", &url, "--json"],
        &wallet_env(PASSWORD),
    );

    let backup_path = temp.path().join("vault.kbackup");
    let backup = ok_json(
        &home,
        &[
            "backup",
            "--out",
            backup_path.to_str().unwrap(),
            "--yes",
            "--json",
        ],
        &[
            ("KOSTACON_WALLET_PASSWORD", PASSWORD),
            ("KOSTACON_BACKUP_PASSWORD", BACKUP_PASSWORD),
        ],
    );
    assert_eq!(backup["exported"], true);
    assert_eq!(backup["backup"]["format"], "kostacon-wallet-backup");
    assert_eq!(backup["backup"]["format_version"], 1);
    assert_eq!(backup["backup"]["checksum"].as_str().unwrap().len(), 64);
    let backup_text = std::fs::read_to_string(&backup_path).unwrap();
    assert!(backup_text.contains("kostacon-wallet-backup"));
    assert!(!backup_text.contains(PASSWORD));
    assert!(!backup_text.contains(BACKUP_PASSWORD));

    // Refuse to overwrite an existing backup.
    let overwrite = fails(
        &home,
        &["backup", "--out", backup_path.to_str().unwrap(), "--yes"],
        &[
            ("KOSTACON_WALLET_PASSWORD", PASSWORD),
            ("KOSTACON_BACKUP_PASSWORD", BACKUP_PASSWORD),
        ],
    );
    assert!(
        overwrite.to_ascii_lowercase().contains("overwrite"),
        "{overwrite}"
    );

    // Backup confirmation phrase is required in interactive mode and --yes is
    // the explicit non-interactive equivalent; without either it fails.
    let no_confirm = fails(
        &home,
        &[
            "backup",
            "--out",
            temp.path().join("x.kbackup").to_str().unwrap(),
        ],
        &[
            ("KOSTACON_WALLET_PASSWORD", PASSWORD),
            ("KOSTACON_BACKUP_PASSWORD", BACKUP_PASSWORD),
        ],
    );
    assert!(
        no_confirm.to_ascii_lowercase().contains("confirmation"),
        "{no_confirm}"
    );

    // Delete the wallet and its contacts/book directory.
    ok_json(
        &home,
        &["delete", "--name", "vault", "--yes", "--json"],
        &wallet_env(PASSWORD),
    );
    assert!(!home.join("wallets").join("vault").exists());

    // Wrong backup passphrase fails and creates nothing.
    let wrong = fails(
        &home,
        &[
            "import",
            "--name",
            "restored",
            "--backup-file",
            backup_path.to_str().unwrap(),
            "--json",
        ],
        &[
            ("KOSTACON_WALLET_PASSWORD", NEW_PASSWORD),
            ("KOSTACON_BACKUP_PASSWORD", "Wrong-Backup-Pass-1!"),
        ],
    );
    assert!(wrong.to_ascii_lowercase().contains("password"), "{wrong}");
    assert!(!home.join("wallets").join("restored").exists());

    // Tampered file is rejected by the checksum before decryption.
    let tampered_path = temp.path().join("tampered.kbackup");
    let tampered = backup_text.replacen("kostacon-wallet-backup", "kostacon-wallet-backuP", 1);
    std::fs::write(&tampered_path, tampered).unwrap();
    let tampered_err = fails(
        &home,
        &[
            "import",
            "--name",
            "restored",
            "--backup-file",
            tampered_path.to_str().unwrap(),
        ],
        &[
            ("KOSTACON_WALLET_PASSWORD", NEW_PASSWORD),
            ("KOSTACON_BACKUP_PASSWORD", BACKUP_PASSWORD),
        ],
    );
    assert!(
        tampered_err.to_ascii_lowercase().contains("checksum")
            || tampered_err.to_ascii_lowercase().contains("format"),
        "{tampered_err}"
    );

    // Restore with a new wallet-encryption password; the backup passphrase is
    // independent and is not stored as the new wallet password.
    let restored = ok_json(
        &home,
        &[
            "import",
            "--name",
            "restored",
            "--backup-file",
            backup_path.to_str().unwrap(),
            "--json",
        ],
        &[
            ("KOSTACON_WALLET_PASSWORD", NEW_PASSWORD),
            ("KOSTACON_BACKUP_PASSWORD", BACKUP_PASSWORD),
        ],
    );
    assert_eq!(restored["wallet"]["name"], "restored");
    let address_after = ok_json(&home, &["address", "--json"], &wallet_env(NEW_PASSWORD));
    assert_eq!(address_after["address"], address);
    let after = ok_json(
        &home,
        &["balance", "--node", &url, "--json"],
        &wallet_env(NEW_PASSWORD),
    );
    assert_eq!(after["balance"], before["balance"]);

    // The old password does not open the restored wallet, but the new one does.
    let old_pw = fails(&home, &["address", "--json"], &wallet_env(PASSWORD));
    assert!(
        old_pw.to_ascii_lowercase().contains("password") || old_pw.contains("decryption"),
        "{old_pw}"
    );
}

#[test]
fn cli_contacts_settings_and_multi_wallet_work_without_unlocking() {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path().join("data");
    let created_one = create_wallet(&home, "one");
    let address_one = created_one["address"]["address"]
        .as_str()
        .unwrap()
        .to_string();
    let _created_two = create_wallet(&home, "two");
    let bob = LowLevelWallet::from_seed([0xb0; 32]).address_at(0).encode();

    // Both wallets are listed; "two" is the most recently opened default.
    let wallets = ok_json(&home, &["wallets", "--json"], &wallet_env(PASSWORD));
    let wallets = wallets.as_array().unwrap();
    assert_eq!(wallets.len(), 2);
    assert_eq!(wallets[0]["name"], "one");
    assert_eq!(wallets[1]["name"], "two");
    assert_eq!(wallets[1]["is_default"], true);

    // Contacts are available without a wallet password and are per-wallet.
    let added = ok_json(
        &home,
        &["contacts", "add", "Bob", &bob, "--note", "rent", "--json"],
        &[],
    );
    assert_eq!(added["name"], "Bob");
    assert_eq!(added["id"], 1);
    let listed = ok_json(&home, &["contacts", "list", "--json"], &[]);
    assert_eq!(listed.as_array().unwrap().len(), 1);
    let contact_file = temp.path().join("contacts.json");
    ok_text(
        &home,
        &[
            "contacts",
            "export",
            "--out",
            contact_file.to_str().unwrap(),
        ],
        &[],
    );

    // Switch to "one": it has its own empty address book.
    let opened = ok_json(
        &home,
        &["open", "--name", "one", "--json"],
        &wallet_env(PASSWORD),
    );
    assert_eq!(opened["wallet"]["name"], "one");
    assert_eq!(
        ok_json(&home, &["contacts", "list", "--json"], &[])
            .as_array()
            .unwrap()
            .len(),
        0
    );
    // add then edit + remove in "one"
    ok_json(
        &home,
        &["contacts", "add", "Alice", &address_one, "--json"],
        &[],
    );
    let edited = ok_json(
        &home,
        &[
            "contacts", "edit", "1", "--name", "Alice B.", "--note", "friend", "--json",
        ],
        &[],
    );
    assert_eq!(edited["name"], "Alice B.");
    assert_eq!(edited["note"], "friend");
    let removed = ok_json(&home, &["contacts", "remove", "1", "--json"], &[]);
    assert_eq!(removed["removed"], true);
    assert_eq!(
        ok_json(&home, &["contacts", "list", "--json"], &[])
            .as_array()
            .unwrap()
            .len(),
        0
    );

    // Import the exported book into "one" (merge), then into a fresh wallet
    // with replace semantics, and verify duplicates are skipped.
    let imported = ok_json(
        &home,
        &[
            "contacts",
            "import",
            contact_file.to_str().unwrap(),
            "--json",
        ],
        &[],
    );
    assert_eq!(imported["imported"], 1);
    let reimport = ok_json(
        &home,
        &[
            "contacts",
            "import",
            contact_file.to_str().unwrap(),
            "--json",
        ],
        &[],
    );
    assert_eq!(reimport["imported"], 0);
    assert_eq!(reimport["skipped"], 1);

    // Contacts JSON without ids/version wrapper is accepted on import.
    let raw = serde_json::json!([{"name": "Carol", "address": bob, "note": ""}]).to_string();
    let raw_file = temp.path().join("raw-contacts.json");
    std::fs::write(&raw_file, raw).unwrap();
    let imported = ok_json(
        &home,
        &[
            "contacts",
            "import",
            raw_file.to_str().unwrap(),
            "--replace",
            "--json",
        ],
        &[],
    );
    assert_eq!(imported["imported"], 1);
    let listed = ok_json(&home, &["contacts", "list", "--json"], &[]);
    assert_eq!(listed.as_array().unwrap().len(), 1);
    assert_eq!(listed[0]["name"], "Carol");

    // Settings: updates persist and are visible to a new process.
    let settings = ok_json(
        &home,
        &[
            "settings",
            "--node",
            "http://127.0.0.1:19999",
            "--theme",
            "light",
            "--language",
            "ru",
            "--autolock",
            "45",
            "--color",
            "off",
            "--json",
        ],
        &[],
    );
    assert_eq!(settings["node_url"], "http://127.0.0.1:19999");
    assert_eq!(settings["theme"], "light");
    assert_eq!(settings["language"], "ru");
    assert_eq!(settings["autolock_secs"], 45);
    assert_eq!(settings["color"], false);
    let reread = ok_json(&home, &["settings", "--json"], &[]);
    assert_eq!(reread, settings);
    // Invalid settings are rejected without rewriting the file.
    let bad = fails(&home, &["settings", "--node", "ftp://bad", "--json"], &[]);
    assert!(bad.to_ascii_lowercase().contains("node url"), "{bad}");
    assert_eq!(
        ok_json(&home, &["settings", "--json"], &[])["node_url"],
        "http://127.0.0.1:19999"
    );

    // Delete "one" with --yes; "two" and its default status remain visible.
    ok_json(
        &home,
        &["delete", "--name", "one", "--yes", "--json"],
        &wallet_env(PASSWORD),
    );
    let remaining = ok_json(&home, &["wallets", "--json"], &wallet_env(PASSWORD));
    assert_eq!(remaining.as_array().unwrap().len(), 1);
    assert_eq!(remaining[0]["name"], "two");
    // Without explicit confirmation a non-interactive delete is refused.
    let no_delete = fails(&home, &["delete", "--name", "two"], &wallet_env(PASSWORD));
    assert!(
        no_delete.to_ascii_lowercase().contains("confirmation"),
        "{no_delete}"
    );
}

#[test]
fn cli_rejects_weak_passwords_and_unsafe_seed_handling() {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path().join("data");
    let weak = fails(
        &home,
        &["create", "--name", "weak", "--json"],
        &[("KOSTACON_WALLET_PASSWORD", WEAK_PASSWORD)],
    );
    assert!(weak.to_ascii_lowercase().contains("password"), "{weak}");
    assert!(!home.join("wallets").join("weak").exists());

    // README/help must not advertise a --password command-line flag.
    let help = ok_text(&home, &["--help"], &[]);
    assert!(help.contains("--password-file"));
    assert!(help.contains("--password-stdin"));
    assert!(!help.contains("--password <PASSWORD>"));
    assert!(help.contains("SHOW SEED"));

    create_wallet(&home, "safe");
    // Cannot overwrite another wallet by a fresh import with the same name.
    let export = export_seed(&home);
    let phrase = export["mnemonic"].as_str().unwrap();
    let file = temp.path().join("phrase.txt");
    write_private(&file, &format!("{phrase}\n"));
    let duplicate = fails(
        &home,
        &[
            "import",
            "--name",
            "safe",
            "--mnemonic-file",
            file.to_str().unwrap(),
        ],
        &wallet_env(PASSWORD),
    );
    assert!(
        duplicate.to_ascii_lowercase().contains("already exists"),
        "{duplicate}"
    );

    // Export to a file never prints the phrase; permissions are 0600 on Unix.
    let out = temp.path().join("seed.txt");
    let exported = ok_json(
        &home,
        &[
            "export",
            "--out",
            out.to_str().unwrap(),
            "--confirm",
            "SHOW SEED",
            "--json",
        ],
        &wallet_env(PASSWORD),
    );
    assert_eq!(exported["exported"], true);
    assert!(!exported.to_string().contains(phrase));
    let text = std::fs::read_to_string(&out).unwrap();
    assert_eq!(text.trim(), phrase);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(&out).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
    }
    // Refuses to overwrite the export file on a second run.
    let overwrite = fails(
        &home,
        &[
            "export",
            "--out",
            out.to_str().unwrap(),
            "--confirm",
            "SHOW SEED",
        ],
        &wallet_env(PASSWORD),
    );
    assert!(
        overwrite.to_ascii_lowercase().contains("overwrite"),
        "{overwrite}"
    );

    // Seed phrase/password are absent from the data tree (only the explicit
    // export file above contains the phrase and it lives outside `home`).
    let seed_hex = export["seed_hex"].as_str().unwrap();
    no_secret_in_tree(&home, &[PASSWORD, phrase, seed_hex]);

    // REPL/onboarding cannot run without a terminal; no hang in CI.
    let output = run(&home, &[], &wallet_env(PASSWORD));
    assert!(!output.status.success());
    assert!(stderr(&output).to_ascii_lowercase().contains("terminal"));
}

#[test]
fn cli_import_rejects_bad_mnemonic_and_missing_source() {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path().join("data");
    let bad_file = temp.path().join("bad.mnemonic");
    std::fs::write(&bad_file, "not a valid bip39 seed phrase at all\n").unwrap();
    let bad = fails(
        &home,
        &[
            "import",
            "--name",
            "bad",
            "--mnemonic-file",
            bad_file.to_str().unwrap(),
        ],
        &wallet_env(PASSWORD),
    );
    assert!(
        bad.to_ascii_lowercase().contains("seed phrase")
            || bad.to_ascii_lowercase().contains("mnemonic"),
        "{bad}"
    );
    assert!(!home.join("wallets").join("bad").exists());
    let missing = fails(&home, &["import", "--name", "none"], &wallet_env(PASSWORD));
    assert!(
        missing.to_ascii_lowercase().contains("mnemonic-file")
            || missing.to_ascii_lowercase().contains("backup-file"),
        "{missing}"
    );
    // Check that seed restoration allocates the requested gap addresses.
    let phrase = LowLevelWallet::new_random().mnemonic();
    let good_file = temp.path().join("good.mnemonic");
    write_private(&good_file, &format!("{phrase}\n"));
    let imported = ok_json(
        &home,
        &[
            "import",
            "--name",
            "good",
            "--mnemonic-file",
            good_file.to_str().unwrap(),
            "--address-gap",
            "3",
            "--start-height",
            "7",
            "--json",
        ],
        &wallet_env(PASSWORD),
    );
    assert_eq!(imported["wallet"]["restore_height"], 7);
    assert_eq!(imported["wallet"]["address_count"], 4);
    let addresses = ok_json(
        &home,
        &["subaddress", "list", "--json"],
        &wallet_env(PASSWORD),
    );
    assert_eq!(addresses.as_array().unwrap().len(), 4);
}
