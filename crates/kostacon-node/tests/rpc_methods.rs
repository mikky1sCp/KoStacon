//! RPC method-registration and malformed-params coverage (v0.4.0).

use kostacon_node::rpc_backend::NodeRpcBackend;
use kostacon_node::{genesis_block, NodeService};
use kostacon_rpc::RpcBackend;
use kostacon_storage::SqliteStorage;
use serde_json::json;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

const READ_ONLY_AND_PARSER_METHODS: &[&str] = &[
    "getblockcount",
    "getbestblockhash",
    "getblock",
    "getblockhash",
    "getblockheader",
    "getrawtransaction",
    "sendrawtransaction",
    "getbalance",
    "getwalletinfo",
    "encryptwallet",
    "setringsize",
    "validateaddress",
    "getdiagnostics",
    "getnetworkinfo",
    "gethealth",
    "getready",
    "getmetrics",
    "getfinalityhalt",
    "resetfinalityhalt",
    "getseed",
    "getsubaddresses",
    "gethistory",
    "exportwallet",
    "importwallet",
    "restorewallet",
    "getnewaddress",
    "getaddresses",
    "getwalletoutputs",
    "scanoutputs",
    "getpeers",
    "ping",
    "help",
];

fn temp_dir() -> PathBuf {
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "kostacon_rpc_methods_{}_{}",
        std::process::id(),
        stamp
    ));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn backend() -> (Arc<NodeRpcBackend>, PathBuf) {
    let dir = temp_dir();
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
    let _ = service.wallet_new_address().unwrap();
    (Arc::new(NodeRpcBackend::new(service)), dir)
}

#[test]
fn every_registered_rpc_method_handles_empty_and_malformed_params() {
    let (backend, dir) = backend();
    for method in READ_ONLY_AND_PARSER_METHODS {
        for params in [json!({}), json!([]), json!("malformed")] {
            let result = backend.call(method, params);
            if let Err(error) = result {
                assert_ne!(
                    error.code, -32601,
                    "method {method} is not registered: {}",
                    error.message
                );
            }
        }
    }
    let err = backend
        .call("definitely_not_a_kostacon_method", json!({}))
        .unwrap_err();
    assert_eq!(err.code, -32601);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn read_only_rpc_methods_return_expected_shapes() {
    let (backend, dir) = backend();
    assert_eq!(backend.call("getblockcount", json!([])).unwrap(), json!(0));
    assert_eq!(backend.call("ping", json!([])).unwrap(), json!("pong"));
    let best = backend.call("getbestblockhash", json!([])).unwrap();
    assert!(best.as_str().unwrap().len() == 64);
    let health = backend.call("gethealth", json!([])).unwrap();
    assert_eq!(health["status"], "ok");
    let ready = backend.call("getready", json!([])).unwrap();
    assert_eq!(ready["ready"], true);
    let metrics = backend.call("getmetrics", json!([])).unwrap();
    assert_eq!(metrics["format"], "prometheus_text");
    assert!(metrics["content"].as_str().is_some());
    let diagnostics = backend.call("getdiagnostics", json!([])).unwrap();
    assert!(diagnostics.is_object());
    let help = backend.call("help", json!([])).unwrap();
    assert!(help["required"].is_array());
    assert!(help["api_version"].is_number());
    let _ = std::fs::remove_dir_all(dir);
}
