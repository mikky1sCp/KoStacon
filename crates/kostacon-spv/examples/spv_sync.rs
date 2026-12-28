//! Minimal SPV operator/auditor example.
//!
//! Connects to a full node, syncs headers, fetches one inclusion proof and,
//! when a BIP39 mnemonic is supplied, view-scans that transaction for outputs
//! at the first N deterministic addresses. It never sends spend secrets and
//! never downloads full blocks.
//!
//! ```text
//! cargo run --offline -p kostacon-spv --example spv_sync -- \
//!   --peer 127.0.0.1:18080 --mnemonic "<24 words>" --addresses 20
//! ```

#![forbid(unsafe_code)]

use kostacon_core::consensus::Sha256Pow;
use kostacon_crypto::hash::hex_decode_32;
use kostacon_node::genesis::genesis_block;
use kostacon_spv::SPVClient;
use kostacon_wallet::Wallet;
use std::sync::Arc;

fn main() {
    if let Err(e) = run() {
        eprintln!("spv_sync error: {e}");
        std::process::exit(1);
    }
}

fn run() -> Result<(), String> {
    let mut peer: Option<String> = None;
    let mut mnemonic: Option<String> = None;
    let mut passphrase = String::new();
    let mut addresses = 20u32;
    let mut txid_hex: Option<String> = None;
    let mut it = std::env::args().skip(1);
    while let Some(flag) = it.next() {
        let mut value = || {
            it.next()
                .ok_or_else(|| format!("missing value after {flag}"))
        };
        match flag.as_str() {
            "--peer" => peer = Some(value()?),
            "--mnemonic" => mnemonic = Some(value()?),
            "--passphrase" => passphrase = value()?,
            "--addresses" => {
                addresses = value()?
                    .parse()
                    .map_err(|_| "invalid --addresses".to_string())?
            }
            "--txid" => txid_hex = Some(value()?),
            "--help" | "-h" => {
                println!(
                    "spv_sync --peer HOST:PORT [--mnemonic \"<BIP39 words>\"] \
                     [--passphrase STR] [--addresses N] [--txid HEX]"
                );
                return Ok(());
            }
            other => return Err(format!("unknown argument {other} (try --help)")),
        }
    }
    let peer = peer.ok_or("--peer HOST:PORT is required")?;
    if addresses == 0 || addresses > 1000 {
        return Err("--addresses must be in 1..=1000".into());
    }
    let engine: Arc<dyn kostacon_core::consensus::ConsensusEngine> = Arc::new(Sha256Pow);
    let mut client =
        SPVClient::connect(&peer, &genesis_block(), engine).map_err(|e| e.to_string())?;
    println!("peer_agent={}", client.peer_agent());
    println!("peer_height={}", client.peer_height());
    let report = client.sync_headers().map_err(|e| e.to_string())?;
    println!(
        "headers accepted={} from={} to={} rounds={}",
        report.accepted, report.from_height, report.to_height, report.rounds
    );
    println!(
        "synced_to_peer_height={}",
        client.is_synced_to_peer_height()
    );

    let mut wallet = match &mnemonic {
        Some(phrase) => {
            let mut w = Wallet::from_mnemonic_at(phrase, &passphrase, 0)
                .map_err(|e| format!("mnemonic could not be restored: {e}"))?;
            for _ in 0..addresses {
                w.allocate_address();
            }
            Some(w)
        }
        None => None,
    };

    let txid = match txid_hex {
        Some(h) => hex_decode_32(h.trim()).map_err(|e| format!("invalid --txid: {e}"))?,
        None => {
            // Without --txid, scan the newest coinbase transaction of the
            // highest synced block by asking the full node for its header
            // block? SPV only has headers, so require an explicit txid for a
            // proof; print a hint and stop after header sync.
            println!("no --txid supplied: header sync only");
            return Ok(());
        }
    };
    let (proof, found) = if let Some(wallet) = wallet.as_mut() {
        let Some((proof, found)) = client
            .fetch_and_scan(wallet, &txid)
            .map_err(|e| e.to_string())?
        else {
            println!("txid {} not known to peer", hex(&txid));
            return Ok(());
        };
        (proof, found)
    } else {
        let Some(proof) = client.fetch_tx_proof(&txid).map_err(|e| e.to_string())? else {
            println!("txid {} not known to peer", hex(&txid));
            return Ok(());
        };
        (proof, Vec::new())
    };
    println!(
        "inclusion proof verified: height={} block={} leaf={}/{}",
        proof.block_height,
        hex(&proof.block_hash),
        proof.leaf_index,
        proof.tx_count
    );
    println!(
        "recognized_outputs={}",
        serde_json::to_string(&found).map_err(|e| e.to_string())?
    );
    Ok(())
}

fn hex(bytes: &[u8]) -> String {
    const H: &[u8; 16] = b"0123456789abcdef";
    let mut s = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        s.push(H[(b >> 4) as usize] as char);
        s.push(H[(b & 0x0f) as usize] as char);
    }
    s
}
