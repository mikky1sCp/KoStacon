#![no_main]
//! Fuzz the JSON-RPC method/params parser through the real node backend.
//! Input layout: one selector byte followed by a JSON params value. The
//! selector chooses a read-only or parser-heavy method; the backend is created
//! once in an isolated temporary directory.

use kostacon_node::rpc_backend::NodeRpcBackend;
use kostacon_node::{genesis_block, NodeService};
use kostacon_rpc::RpcBackend;
use kostacon_storage::SqliteStorage;
use libfuzzer_sys::fuzz_target;
use std::sync::{Arc, OnceLock};

const METHODS: &[&str] = &[
    "getblock",
    "getblockhash",
    "getrawtransaction",
    "getrawmempool",
    "getinfo",
    "getpeers",
    "gettxproof",
    "sendrawtransaction",
    "getbalance",
    "validateaddress",
    "getheaders",
    "getblocks",
    "submitblock",
    "getblocktemplate",
    "getmetrics",
    // v0.6.0 watch-only / peer-reputation RPC surface
    "createwatchwallet",
    "watchonlyaddaddress",
    "watchonlyoutputs",
    "watchonlybalance",
    "watchonlysend",
    "getpeerscores",
    "banpeer",
];

fn backend() -> &'static Arc<NodeRpcBackend> {
    static BACKEND: OnceLock<Arc<NodeRpcBackend>> = OnceLock::new();
    BACKEND.get_or_init(|| {
        let dir = std::env::temp_dir().join(format!(
            "kostacon-fuzz-rpc-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        std::fs::create_dir_all(&dir).expect("create fuzz datadir");
        let storage = Arc::new(
            SqliteStorage::open(dir.join("chain.sqlite")).expect("open fuzz storage"),
        );
        let service = NodeService::open(
            storage,
            Arc::new(kostacon_core::consensus::Sha256Pow),
            genesis_block(),
            dir.clone(),
            dir.join("wallet.json"),
            "127.0.0.1:0".into(),
        )
        .expect("open fuzz node");
        Arc::new(NodeRpcBackend::new(service))
    })
}

fuzz_target!(|data: &[u8]| {
    let Some((selector, payload)) = data.split_first() else {
        return;
    };
    let method = METHODS[*selector as usize % METHODS.len()];
    if let Ok(params) = serde_json::from_slice::<serde_json::Value>(payload) {
        let _ = backend().call(method, params);
    }
});
