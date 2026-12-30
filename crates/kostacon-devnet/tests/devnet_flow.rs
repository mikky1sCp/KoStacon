//! End-to-end local devnet scenario:
//! `up -> faucet -> send -> status -> down` against a real `kostacond` process.
//!
//! The node binary is located next to the test executable (workspace
//! `target/debug/kostacond`) or via `KOSTACON_TEST_NODE_BIN`. In CI the devnet
//! job builds the binaries and sets `KOSTACON_REQUIRE_DEVNET_TEST=1` so a
//! missing binary is a failure instead of a skip.

use kostacon_devnet::{faucet, is_node_healthy, status, stop, up, DevnetOptions};
use kostacon_wallet_core::{validate_address, RpcChainClient, WalletManager, SEND_CONFIRM_PHRASE};
use serde_json::json;
use std::net::TcpListener;
use std::path::{Path, PathBuf};

fn free_port() -> u16 {
    TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}

fn find_node_bin() -> Option<PathBuf> {
    if let Some(path) = std::env::var_os("KOSTACON_TEST_NODE_BIN") {
        let path = PathBuf::from(path);
        if path.is_file() {
            return Some(path);
        }
    }
    let names: [&str; 2] = if cfg!(windows) {
        ["kostacond.exe", "kostacon-node.exe"]
    } else {
        ["kostacond", "kostacon-node"]
    };
    if let Ok(exe) = std::env::current_exe() {
        let mut dir = exe.parent().map(Path::to_path_buf);
        for _ in 0..5 {
            let Some(current) = dir else { break };
            for name in names {
                let candidate = current.join(name);
                if candidate.is_file() {
                    return Some(candidate);
                }
            }
            dir = current.parent().map(Path::to_path_buf);
        }
    }
    None
}

fn rpc(url: &str, method: &str, params: serde_json::Value) -> serde_json::Value {
    kostacon_rpc::call_http_with_token(url, method, params, None).unwrap()
}

#[test]
fn devnet_up_faucet_send_status_down_end_to_end() {
    let Some(node_bin) = find_node_bin() else {
        if std::env::var("KOSTACON_REQUIRE_DEVNET_TEST").is_ok() {
            panic!("kostacond binary not found; set KOSTACON_TEST_NODE_BIN");
        }
        eprintln!(
            "skipping devnet e2e test: build kostacon-node first (or set KOSTACON_TEST_NODE_BIN)"
        );
        return;
    };

    let tmp = tempfile::tempdir().unwrap();
    let devnet_dir = tmp.path().join("devnet");
    let user_home = tmp.path().join("user-wallet");
    let listen = format!("127.0.0.1:{}", free_port());
    let rpc_addr = format!("127.0.0.1:{}", free_port());

    // Kill the spawned node even if an assertion fails so tests never leave a
    // stray kostacond process behind.
    struct Cleanup(PathBuf);
    impl Drop for Cleanup {
        fn drop(&mut self) {
            let _ = stop(&self.0, true);
        }
    }
    let _cleanup = Cleanup(devnet_dir.clone());

    // 1. up: node + wallet + 20 blocks + address + seed.
    let info = up(&DevnetOptions {
        dir: devnet_dir.clone(),
        blocks: 20,
        listen: listen.clone(),
        rpc: rpc_addr.clone(),
        node_bin: Some(node_bin.clone()),
        node_url: None,
        mine_to: None,
        wallet_name: "devnet".to_string(),
    })
    .expect("devnet up should succeed");
    assert!(
        info.address.starts_with("kst1"),
        "address: {}",
        info.address
    );
    assert!(info.height >= 20, "height: {}", info.height);
    assert!(
        info.available_atomic > 0,
        "devnet wallet should have mature coins"
    );
    let seed = info.seed_phrase.clone().expect("up prints the seed phrase");
    assert!(seed.split_whitespace().count() >= 12);
    assert!(is_node_healthy(&info.rpc_url));
    // The secret must not leak into serialized state on disk.
    let state_text = std::fs::read_to_string(devnet_dir.join("devnet.json")).unwrap();
    assert!(!state_text.contains(&seed));
    assert!(!state_text.contains("seed_phrase"));

    // Second `up` is idempotent and does not reprint the seed.
    let again = up(&DevnetOptions {
        dir: devnet_dir.clone(),
        blocks: 20,
        listen: listen.clone(),
        rpc: rpc_addr.clone(),
        node_bin: Some(node_bin.clone()),
        node_url: None,
        mine_to: None,
        wallet_name: "devnet".to_string(),
    })
    .unwrap();
    assert!(again.already_running);
    assert!(again.seed_phrase.is_none());
    assert!(again.available_atomic > 0);

    // 2. Create a normal user wallet and get test coins via the faucet.
    let mut alice = WalletManager::open(&user_home).unwrap();
    let alice_pass = "Alice-test-pass!2026";
    alice.create_wallet("alice", alice_pass).unwrap();
    let alice_address = alice.current_address().unwrap().address;
    let chain = RpcChainClient::new(&info.rpc_url, None).unwrap();
    let before = alice.sync(&chain).unwrap();
    assert_eq!(before.balance.available, 0);

    let five_kst = 500_000_000u64;
    let faucet_info = faucet(&devnet_dir, &alice_address, five_kst).expect("faucet should send");
    assert_eq!(faucet_info.to, alice_address);
    assert!(!faucet_info.txid.is_empty());
    assert!(faucet_info.block_height >= 30);

    let after_faucet = alice.sync(&chain).unwrap();
    assert_eq!(after_faucet.balance.available, five_kst);

    // 3. Alice sends part of it back (or to the devnet address) and mines a block.
    let devnet_addr = validate_address(&info.address).unwrap();
    let receipt = alice
        .send_transaction(&chain, &devnet_addr, 100_000_000, None, SEND_CONFIRM_PHRASE)
        .expect("send should succeed");
    assert_eq!(receipt.status, "submitted");
    assert!(!receipt.txid.is_empty());
    let mined = rpc(&info.rpc_url, "generateblocks", json!([10, info.address]));
    assert_eq!(mined.as_array().map(|a| a.len()), Some(10));
    let after_send = alice.sync(&chain).unwrap();
    assert!(after_send.balance.available < five_kst);
    assert!(after_send.balance.available > 300_000_000);

    // 4. status reports node height and balances.
    let st = status(&devnet_dir).unwrap();
    assert!(st.running, "{}", st.message);
    assert!(st.height.unwrap_or(0) >= 40, "height: {:?}", st.height);
    assert_eq!(st.address, info.address);
    assert!(st.available_kst.is_some());

    // 5. down stops the node and removes the devnet data.
    let stopped = stop(&devnet_dir, true).unwrap();
    assert!(stopped.data_removed);
    assert!(!is_node_healthy(&info.rpc_url));
    assert!(!devnet_dir.join("devnet.json").exists());
    assert!(!devnet_dir.exists());

    // Down on an already removed devnet is a clean no-op.
    let again = stop(&devnet_dir, false).unwrap();
    assert!(!again.data_removed);

    // Restoring the seed phrase in a fresh home reproduces the same address.
    let restore_home = tmp.path().join("restore");
    let mut restored = WalletManager::open(&restore_home).unwrap();
    restored
        .restore_from_mnemonic("restored", &seed, "", 0, alice_pass, 20)
        .unwrap();
    // Restoring with a gap allocates subaddresses too, so `current_address`
    // points at the last one; the main address must still be the devnet one.
    assert!(restored
        .addresses()
        .unwrap()
        .iter()
        .any(|address| address.address == info.address));
}
