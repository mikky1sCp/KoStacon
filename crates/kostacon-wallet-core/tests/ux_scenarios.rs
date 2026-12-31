//! End-to-end wallet-core scenarios with a funded deterministic chain.
//! Run with `--features test-support` (CI does this for wallet-core).

#![cfg(feature = "test-support")]

use kostacon_crypto::hash::hex_decode;
use kostacon_wallet::Wallet as LowLevelWallet;
use kostacon_wallet_core::{
    ChainClient, ContactDraft, MemoryChain, MemoryRpcServer, RpcChainClient, WalletError,
    WalletManager, RESTORE_ADDRESS_GAP, SEED_CONFIRM_PHRASE, SEND_CONFIRM_PHRASE,
};
use std::path::Path;
use std::time::Instant;

const PASSWORD: &str = "Correct-Horse-Battery-Staple-42!";
const BACKUP_PASSWORD: &str = "Backup-Passphrase-99!";

fn manager(root: &Path) -> WalletManager {
    WalletManager::open(root).unwrap()
}

fn seed_of(mgr: &mut WalletManager) -> [u8; 32] {
    let seed = mgr.seed_export(PASSWORD, SEED_CONFIRM_PHRASE).unwrap();
    let bytes = hex_decode(seed.seed_hex()).unwrap();
    let mut out = [0u8; 32];
    out.copy_from_slice(&bytes);
    out
}

#[test]
fn create_receive_spend_and_restore_from_seed_keeps_balance_and_history() {
    let dir = tempfile::tempdir().unwrap();
    let mut wallet = manager(&dir.path().join("alice"));
    // Start both the funding fixture and the original wallet from the same
    // phrase. The original also gets the default 20-address gap so that the
    // test isolates restore correctness from the address-gap policy.
    let phrase = LowLevelWallet::new_random().mnemonic();
    wallet
        .restore_from_mnemonic("alice", &phrase, "", 0, PASSWORD, RESTORE_ADDRESS_GAP)
        .unwrap();
    let seed = seed_of(&mut wallet);
    // 18 funding blocks + genesis; the fixture wallet derives the same address
    // from the same root seed as the BIP39 wallet created above.
    let chain = MemoryChain::from_seed(seed, 18);

    // Receive: sync finds all coinbase outputs, including spendable ones.
    let first = wallet.sync(&chain).unwrap();
    assert_eq!(first.height, 17);
    assert!(first.balance.total > 0);
    assert!(first.balance.available > 0);
    assert!(!first.history.is_empty());
    assert!(first.history.iter().all(|r| r.kind == "coinbase"));
    let original_balance = first.balance.clone();
    let original_history = first.history.clone();

    // A fresh subaddress is persisted and is the new receiving address.
    let sub = wallet.new_subaddress().unwrap();
    assert_eq!(sub.index, RESTORE_ADDRESS_GAP + 1);
    assert!(sub.is_subaddress);
    assert_eq!(wallet.current_address().unwrap().address, sub.address);
    let reverted = WalletManager::open(dir.path().join("alice")).unwrap();
    assert_eq!(reverted.contacts_book().unwrap().len(), 0);
    let mut reopened = WalletManager::open(dir.path().join("alice")).unwrap();
    reopened.unlock("alice", PASSWORD).unwrap();
    assert!(reopened.addresses().unwrap().len() >= RESTORE_ADDRESS_GAP as usize + 2);

    // Send: no confirmation phrase -> rejected before any network access.
    let recipient = LowLevelWallet::from_seed([0x99; 32]).address_at(0);
    let insufficient = wallet.send_transaction(&chain, &recipient, 1_000_000, None, "send");
    assert!(matches!(
        insufficient,
        Err(WalletError::ConfirmationRequired(_))
    ));
    assert_eq!(chain.pending_len(), 0);

    let amount = 5_0000_0000u64; // 5 KST
    let receipt = wallet
        .send_transaction(&chain, &recipient, amount, None, SEND_CONFIRM_PHRASE)
        .unwrap();
    assert_eq!(receipt.status, "submitted");
    assert_eq!(receipt.amount_atomic, amount);
    assert_eq!(receipt.txid.len(), 64);
    assert_eq!(chain.pending_len(), 1);
    // Balance is unchanged until the transaction is mined (it is still in the
    // mempool and the change output is not yet on chain).
    let pending_sync = wallet.sync(&chain).unwrap();
    assert_eq!(pending_sync.balance, original_balance);
    assert_eq!(pending_sync.height, 17);

    // Mine the transaction, then the original wallet sees the change output.
    let mined = chain.mine_pending().expect("pending transaction mined");
    assert_eq!(mined.header.height, 18);
    let after = wallet.sync(&chain).unwrap();
    assert_eq!(after.height, 18);
    assert_ne!(after.balance.total, original_balance.total);
    assert!(after.history.len() > original_history.len());
    assert!(after.history.iter().any(|r| r.txid == receipt.txid));
    let final_balance = after.balance.clone();

    // Restore from the seed phrase in a completely separate data directory.
    // A 0 start height = full scan from genesis; the default gap must discover
    // the main address, the fixture's coinbase and the change output.
    let mut restored_mgr = manager(&dir.path().join("restored"));
    let summary = restored_mgr
        .restore_from_mnemonic("restored", &phrase, "", 0, PASSWORD, RESTORE_ADDRESS_GAP)
        .unwrap();
    assert!(summary.unlocked);
    let restored = restored_mgr.sync(&chain).unwrap();
    assert_eq!(restored.height, after.height);
    assert_eq!(
        restored.balance, final_balance,
        "restored balance must match"
    );
    assert_eq!(
        restored.history, after.history,
        "restored history must match"
    );
    assert_eq!(
        restored_mgr.current_address().unwrap().index,
        RESTORE_ADDRESS_GAP
    );
}

#[test]
fn backup_delete_restore_cycle_preserves_address_and_funds() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("wallet");
    let mut mgr = manager(&root);
    mgr.create_wallet("vault", PASSWORD).unwrap();
    let address = mgr.current_address().unwrap().address;
    let seed = seed_of(&mut mgr);
    let chain = MemoryChain::from_seed(seed, 18);
    let before = mgr.sync(&chain).unwrap();
    let backup = mgr.export_backup(BACKUP_PASSWORD).unwrap();
    assert!(!backup.contains(PASSWORD));
    assert!(backup.contains("kostacon-wallet-backup"));
    assert!(backup.contains("checksum"));

    // Wrong backup passphrase leaves the wallet store untouched.
    assert!(matches!(
        mgr.import_backup("copy", &backup, "Wrong-Backup-Pass-1!", PASSWORD),
        Err(WalletError::InvalidPassword)
    ));
    assert!(!mgr.wallet_exists("copy"));

    // Delete the only wallet; its directory (and contacts) are gone.
    mgr.remove_wallet("vault", PASSWORD).unwrap();
    assert!(!mgr.wallet_exists("vault"));
    assert!(matches!(
        mgr.unlock("vault", PASSWORD),
        Err(WalletError::WalletNotFound(_))
    ));
    assert!(mgr.list_wallets().unwrap().is_empty());

    // Restoring from the backup uses a *different* wallet encryption password.
    let new_password = "A-Different-Strong-Pass-77!";
    let restored = mgr
        .import_backup("vault-restored", &backup, BACKUP_PASSWORD, new_password)
        .unwrap();
    assert!(restored.unlocked);
    assert_eq!(mgr.current_address().unwrap().address, address);
    let after = mgr.sync(&chain).unwrap();
    assert_eq!(after.balance, before.balance);
    assert_eq!(after.history, before.history);

    // The new password (not the backup passphrase, not the old wallet password)
    // opens the restored wallet in a fresh process.
    mgr.lock();
    assert!(mgr.unlock("vault-restored", new_password).is_ok());
    assert_eq!(mgr.current_address().unwrap().address, address);
}

#[test]
fn tampered_backup_is_rejected_before_writing_anything() {
    let dir = tempfile::tempdir().unwrap();
    let mut mgr = manager(dir.path());
    mgr.create_wallet("vault", PASSWORD).unwrap();
    let backup = mgr.export_backup(BACKUP_PASSWORD).unwrap();
    let mut value: serde_json::Value = serde_json::from_str(&backup).unwrap();
    value["encrypted_wallet"]["ciphertext"] = serde_json::json!("00".repeat(64));
    let tampered = value.to_string();
    let err = mgr
        .import_backup("copy", &tampered, BACKUP_PASSWORD, PASSWORD)
        .unwrap_err();
    assert!(matches!(err, WalletError::Backup(_)));
    assert!(!mgr.wallet_exists("copy"));
}

#[test]
fn rescan_reports_monotonic_progress_and_full_history() {
    let dir = tempfile::tempdir().unwrap();
    let mut mgr = manager(dir.path());
    mgr.create_wallet("alice", PASSWORD).unwrap();
    let seed = seed_of(&mut mgr);
    let chain = MemoryChain::from_seed(seed, 18);
    let mut progress: Vec<(u64, u64)> = Vec::new();
    let summary = mgr
        .rescan(&chain, 0, &mut |done, total| progress.push((done, total)))
        .unwrap();
    assert_eq!(summary.height, 17);
    assert_eq!(progress.first(), Some(&(0, 18)));
    assert_eq!(progress.last(), Some(&(18, 18)));
    assert!(progress.windows(2).all(|w| w[0].0 <= w[1].0));
    assert!(progress.windows(2).all(|w| w[0].1 == w[1].1));
    assert!(!summary.history.is_empty());

    // Rescan from a birth height only visits the tail and still sees change
    // outputs created later (spent state comes from key images).
    let mut tail = Vec::new();
    let partial = mgr
        .rescan(&chain, 10, &mut |done, total| tail.push((done, total)))
        .unwrap();
    assert_eq!(tail.first(), Some(&(0, 8)));
    assert_eq!(tail.last(), Some(&(8, 8)));
    // Coinbases below height 10 are not rediscovered by this partial scan.
    assert!(partial.history.len() < summary.history.len());
}

#[test]
fn autolock_locks_between_operations_and_blocks_spending() {
    let dir = tempfile::tempdir().unwrap();
    let mut mgr = manager(dir.path());
    mgr.create_wallet("alice", PASSWORD).unwrap();
    let seed = seed_of(&mut mgr);
    let chain = MemoryChain::from_seed(seed, 18);
    mgr.set_autolock_secs(30).unwrap();
    assert!(mgr.is_unlocked());
    // Simulate 31 idle seconds: the very next operation sees a locked wallet.
    assert!(mgr.check_autolock_at(Instant::now() + std::time::Duration::from_secs(31)));
    assert!(mgr.is_locked());
    let recipient = LowLevelWallet::from_seed([0x77; 32]).address_at(0);
    let err = mgr
        .sync(&chain)
        .expect_err("sync on an auto-locked wallet must fail");
    assert!(matches!(err, WalletError::Locked));
    let err = mgr
        .send_transaction(&chain, &recipient, 2_000_000, None, SEND_CONFIRM_PHRASE)
        .expect_err("send on an auto-locked wallet must fail");
    assert!(matches!(err, WalletError::Locked));
    assert_eq!(chain.pending_len(), 0);
}

#[test]
fn rpc_chain_client_syncs_and_broadcasts_against_loopback_server() {
    let dir = tempfile::tempdir().unwrap();
    let mut mgr = manager(dir.path());
    mgr.create_wallet("alice", PASSWORD).unwrap();
    let seed = seed_of(&mut mgr);
    let chain = MemoryChain::from_seed(seed, 18);
    let server = MemoryRpcServer::start(chain.clone()).unwrap();
    assert!(server.url().starts_with("http://127.0.0.1:"));
    let client = RpcChainClient::new(&server.url(), None).unwrap();
    assert_eq!(client.height().unwrap(), 17);
    assert!(client.node_info().unwrap()["api_version"].as_u64() == Some(4));
    let synced = mgr.sync(&client).unwrap();
    assert_eq!(synced.height, 17);
    assert!(synced.balance.available > 0);
    assert!(server.requests() > 0);
    // The block cache avoids re-fetching every block on the second sync.
    let before_requests = server.requests();
    mgr.sync(&client).unwrap();
    let delta = server.requests() - before_requests;
    // One `getblockcount` + one `getblock` at the cached tip height.
    assert_eq!(delta, 2);

    let recipient = LowLevelWallet::from_seed([0x55; 32]).address_at(0);
    let receipt = mgr
        .send_transaction(&client, &recipient, 3_0000_0000, None, SEND_CONFIRM_PHRASE)
        .unwrap();
    assert_eq!(receipt.txid.len(), 64);
    assert_eq!(chain.pending_len(), 1);
    let _ = server.requests();

    // Through HTTPS-less production path, a wrong URL scheme is rejected at
    // construction time and never persisted.
    assert!(RpcChainClient::new("ftp://127.0.0.1:18081", None).is_err());
    // Deleting the chain server makes sync fail cleanly, not panic.
    drop(server);
    assert!(mgr.sync(&client).is_err());
}

#[test]
fn contacts_are_available_while_locked_and_crud_persists() {
    let dir = tempfile::tempdir().unwrap();
    let mut mgr = manager(dir.path());
    mgr.create_wallet("alice", PASSWORD).unwrap();
    let addr = mgr.current_address().unwrap().address;
    let bob = LowLevelWallet::from_seed([0xa1; 32]).address_at(0).encode();
    let contact = mgr
        .contacts_add(&ContactDraft {
            name: "Bob".into(),
            address: bob.clone(),
            note: "monthly".into(),
        })
        .unwrap();
    mgr.lock();
    // Address-book reads/writes do not require the wallet password.
    assert_eq!(mgr.contacts().unwrap().len(), 1);
    let edited = mgr
        .contacts_edit(
            contact.id,
            &ContactDraft {
                name: "Bob B.".into(),
                address: bob.clone(),
                note: "new note".into(),
            },
        )
        .unwrap();
    assert_eq!(edited.name, "Bob B.");
    let exported = mgr.contacts_export_json().unwrap();
    assert!(exported.contains("Bob B."));
    let mut fresh = manager(&dir.path().join("other"));
    fresh.create_wallet("other", PASSWORD).unwrap();
    let report = fresh.contacts_import_json(&exported, false).unwrap();
    assert_eq!(report.imported, 1);
    assert!(fresh.contacts_remove(1).is_ok());
    assert!(fresh.contacts().unwrap().is_empty());
    // The original wallet's own address is a valid contact target too.
    let self_contact = mgr
        .contacts_add(&ContactDraft {
            name: "Myself".into(),
            address: addr,
            note: String::new(),
        })
        .unwrap();
    assert_ne!(self_contact.id, contact.id);
}
