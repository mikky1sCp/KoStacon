#![cfg(feature = "tls")]
//! Node-level TLS/mTLS integration test (rustls + rcgen test PKI).
//!
//! Exercises the exact `RpcServer` + `NodeRpcBackend` path the daemon uses:
//! plaintext is refused on a TLS listener, ordinary RPC works over HTTPS, and
//! password/confirmation-protected admin methods additionally require a
//! verified client certificate when `require_mtls_for_admin` is set.

use kostacon_core::consensus::{ConsensusEngine, Sha256Pow};
use kostacon_node::genesis::genesis_block;
use kostacon_node::rpc_backend::NodeRpcBackend;
use kostacon_node::service::NodeService;
use kostacon_rpc::{
    call_https_raw_with_token, call_https_with_token, RpcConfig, RpcServer, TlsConfig,
};
use kostacon_storage::SqliteStorage;
use serde_json::json;
use std::io::{Read, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

struct Pki {
    dir: PathBuf,
    ca_pem: PathBuf,
    server_cert: PathBuf,
    server_key: PathBuf,
    client_cert: PathBuf,
    client_key: PathBuf,
    other_ca_pem: PathBuf,
}

fn generate_pki(tag: &str) -> Pki {
    use rcgen::{
        BasicConstraints, CertificateParams, ExtendedKeyUsagePurpose, IsCa, KeyPair,
        KeyUsagePurpose,
    };
    let dir = std::env::temp_dir().join(format!(
        "kostacon_node_tls_{tag}_{}_{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&dir).unwrap();

    let mut ca_params = CertificateParams::new(Vec::<String>::new()).unwrap();
    ca_params.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
    ca_params.key_usages = vec![
        KeyUsagePurpose::KeyCertSign,
        KeyUsagePurpose::CrlSign,
        KeyUsagePurpose::DigitalSignature,
    ];
    let ca_key = KeyPair::generate().unwrap();
    let ca_cert = ca_params.self_signed(&ca_key).unwrap();

    let mut other_ca_params = CertificateParams::new(Vec::<String>::new()).unwrap();
    other_ca_params.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
    let other_ca_key = KeyPair::generate().unwrap();
    let other_ca_cert = other_ca_params.self_signed(&other_ca_key).unwrap();

    let mut server_params =
        CertificateParams::new(vec!["localhost".to_string(), "127.0.0.1".to_string()]).unwrap();
    server_params.key_usages = vec![KeyUsagePurpose::DigitalSignature];
    server_params.extended_key_usages = vec![ExtendedKeyUsagePurpose::ServerAuth];
    let server_key = KeyPair::generate().unwrap();
    let server_cert = server_params
        .signed_by(&server_key, &ca_cert, &ca_key)
        .unwrap();

    let mut client_params = CertificateParams::new(vec!["kostacon-admin".to_string()]).unwrap();
    client_params.key_usages = vec![KeyUsagePurpose::DigitalSignature];
    client_params.extended_key_usages = vec![ExtendedKeyUsagePurpose::ClientAuth];
    let client_key = KeyPair::generate().unwrap();
    let client_cert = client_params
        .signed_by(&client_key, &ca_cert, &ca_key)
        .unwrap();

    let write = |name: &str, data: &str| -> PathBuf {
        let p = dir.join(name);
        std::fs::write(&p, data).unwrap();
        p
    };
    Pki {
        ca_pem: write("ca.pem", &ca_cert.pem()),
        server_cert: write("server.pem", &server_cert.pem()),
        server_key: write("server.key", &server_key.serialize_pem()),
        client_cert: write("client.pem", &client_cert.pem()),
        client_key: write("client.key", &client_key.serialize_pem()),
        other_ca_pem: write("other-ca.pem", &other_ca_cert.pem()),
        dir,
    }
}

fn temp_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "kostacon_node_tls_data_{tag}_{}_{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn start_node(dir: &Path) -> Arc<NodeService> {
    let storage = Arc::new(SqliteStorage::open(dir.join("chain.sqlite")).unwrap());
    let engine: Arc<dyn ConsensusEngine> = Arc::new(Sha256Pow);
    NodeService::open(
        storage,
        engine,
        genesis_block(),
        dir.to_path_buf(),
        dir.join("wallet.json"),
        "127.0.0.1:0".to_string(),
    )
    .unwrap()
}

#[test]
fn node_rpc_over_tls_with_admin_mtls_end_to_end() {
    let pki = generate_pki("e2e");
    let dir = temp_dir("e2e");
    let service = start_node(&dir);
    let backend = Arc::new(NodeRpcBackend::new(service.clone()));
    let server = RpcServer::start_with_config(
        "127.0.0.1:0",
        backend,
        RpcConfig {
            auth_token: Some("rpc-token".into()),
            tls: Some(TlsConfig {
                cert_path: pki.server_cert.clone(),
                key_path: pki.server_key.clone(),
                client_ca_path: Some(pki.ca_pem.clone()),
            }),
            rate_limit: kostacon_rpc::RateLimitConfig::disabled(),
            require_mtls_for_admin: true,
        },
    )
    .unwrap();
    assert!(server.tls_enabled());
    let url = server.url();
    assert!(url.starts_with("https://"), "{url}");

    // A plaintext HTTP request to the TLS port is not served.
    let addr = url.trim_start_matches("https://").trim_end_matches('/');
    let mut plain = TcpStream::connect(addr).unwrap();
    plain
        .set_read_timeout(Some(std::time::Duration::from_secs(4)))
        .unwrap();
    let req = format!(
        "POST / HTTP/1.1\r\nHost: {addr}\r\nContent-Type: application/json\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{{}}"
    );
    let _ = plain.write_all(req.as_bytes());
    let mut response = Vec::new();
    let _ = plain.read_to_end(&mut response);
    assert!(
        !String::from_utf8_lossy(&response).contains("HTTP/1.1 200"),
        "plaintext must not be served on a TLS RPC listener"
    );

    // Ordinary node RPC works over HTTPS and returns real chain data.
    let count = call_https_with_token(
        &url,
        "getblockcount",
        json!([]),
        Some("rpc-token"),
        &pki.ca_pem,
        None,
    )
    .unwrap();
    assert_eq!(count, json!(0));
    let info = call_https_with_token(
        &url,
        "getwalletinfo",
        json!([]),
        Some("rpc-token"),
        &pki.ca_pem,
        None,
    )
    .unwrap();
    assert_eq!(info["encrypted_at_rest"], false);

    // Wrong bearer token is still rejected inside TLS.
    let raw = call_https_raw_with_token(
        &url,
        "getblockcount",
        json!([]),
        Some("wrong"),
        &pki.ca_pem,
        None,
    )
    .unwrap();
    assert_eq!(raw["error"]["code"], -32001);
    // An untrusted server CA fails at the TLS layer.
    assert!(call_https_raw_with_token(
        &url,
        "getblockcount",
        json!([]),
        Some("rpc-token"),
        &pki.other_ca_pem,
        None
    )
    .is_err());

    // Admin method: authenticated bearer alone is not enough under mTLS.
    let raw = call_https_raw_with_token(
        &url,
        "getseed",
        json!({"confirmation": "SHOW_SEED"}),
        Some("rpc-token"),
        &pki.ca_pem,
        None,
    )
    .unwrap();
    assert_eq!(raw["error"]["code"], -32001);
    assert!(raw["error"]["message"]
        .as_str()
        .unwrap()
        .contains("mutually authenticated"));

    // With the client certificate the real node returns the wallet seed after
    // the explicit plaintext confirmation phrase.
    let seed = call_https_with_token(
        &url,
        "getseed",
        json!({"confirmation": "SHOW_SEED"}),
        Some("rpc-token"),
        &pki.ca_pem,
        Some((&pki.client_cert, &pki.client_key)),
    )
    .unwrap();
    assert_eq!(seed["seed_hex"].as_str().unwrap().len(), 64);
    assert_eq!(
        seed["mnemonic"]
            .as_str()
            .unwrap()
            .split_whitespace()
            .count(),
        24
    );
    assert_eq!(seed["encrypted_wallet"], false);

    drop(server);
    drop(service);
    let _ = std::fs::remove_dir_all(&dir);
    let _ = std::fs::remove_dir_all(&pki.dir);
}
