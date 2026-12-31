//! SPV header-sync benchmark for 100,000 blocks against an in-process mock
//! full-node peer over real loopback TCP frames (no mocks inside the SPV
//! client: connect, pipelined GetHeaders and every header/PoW/LWMA check run
//! for real).
//!
//! Run: `cargo run --release -p kostacon-spv --example spv_sync_100k`
//! Optional env: `SPV_BENCH_HEADERS=100000`.

use kostacon_core::consensus::{ConsensusEngine, Sha256Pow};
use kostacon_core::params::{BLOCK_VERSION, P2P_PROTOCOL_VERSION};
use kostacon_core::types::{BlockHeader, Hash32};
use kostacon_net::protocol::{read_frame, write_frame, Message, VersionMessage};
use kostacon_node::genesis_block;
use kostacon_spv::SPVClient;
use std::net::TcpListener;
use std::sync::Arc;
use std::time::Instant;

const DEFAULT_HEADERS: u64 = 100_000;

fn build_chain(blocks: u64) -> (kostacon_core::types::Block, Vec<BlockHeader>) {
    let genesis = genesis_block();
    let engine = Sha256Pow;
    let mut headers = Vec::with_capacity(blocks as usize + 1);
    headers.push(genesis.header.clone());
    let mut prev = genesis.hash();
    for height in 1..=blocks {
        let mut header = BlockHeader {
            version: BLOCK_VERSION,
            height,
            prev_hash: prev,
            merkle_root: [height as u8 | 1; 32],
            timestamp: genesis.header.timestamp + height * 2,
            difficulty_bits: engine.expected_difficulty_bits(&headers),
            nonce: 0,
            pouw_root: [0u8; 32],
        };
        engine.mine(&mut header).expect("mine header");
        prev = kostacon_core::encode::header_hash(&header);
        headers.push(header);
    }
    (genesis, headers)
}

fn spawn_peer(
    headers: Arc<Vec<BlockHeader>>,
    chain_id: Hash32,
) -> (String, std::thread::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind mock peer");
    let addr = listener.local_addr().unwrap().to_string();
    let handle = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().expect("accept SPV client");
        let _ = stream.set_nodelay(true);
        let tip = headers.last().expect("tip header").clone();
        let version = VersionMessage {
            protocol: P2P_PROTOCOL_VERSION,
            chain_id,
            height: tip.height,
            tip: kostacon_core::encode::header_hash(&tip),
            listen_addr: None,
            agent: "kostacon-mock-peer/0.6.0".to_string(),
        };
        if write_frame(&mut stream, &Message::Version(version)).is_err() {
            return;
        }
        while let Ok(message) = read_frame(&mut stream) {
            match message {
                Message::GetHeaders { from_height, limit } => {
                    let start = (from_height as usize).min(headers.len());
                    let end = start.saturating_add(limit as usize).min(headers.len());
                    let reply = Message::Headers {
                        headers: headers[start..end].to_vec(),
                    };
                    if write_frame(&mut stream, &reply).is_err() {
                        break;
                    }
                }
                Message::Ping { nonce }
                    if write_frame(&mut stream, &Message::Pong { nonce }).is_err() =>
                {
                    break;
                }
                Message::Ping { .. } => {}
                // Version, GetPeers, GetTxProof and any other gossip are ignored
                // by this header-sync-only peer.
                _ => {}
            }
        }
    });
    (addr, handle)
}

fn main() {
    let blocks: u64 = std::env::var("SPV_BENCH_HEADERS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(DEFAULT_HEADERS);
    println!(
        "SPV sync benchmark: {} headers (blocks 1..={blocks})",
        blocks
    );
    let t_build = Instant::now();
    let (genesis, headers) = build_chain(blocks);
    let build = t_build.elapsed();
    let chain_id = genesis.hash();
    let headers = Arc::new(headers);
    let peer = spawn_peer(headers.clone(), chain_id);
    let engine: Arc<dyn ConsensusEngine> = Arc::new(Sha256Pow);
    let t_sync = Instant::now();
    let mut client = SPVClient::connect(&peer.0, &genesis, engine).expect("connect SPV");
    let report = client.sync_headers().expect("sync headers");
    let sync = t_sync.elapsed();
    assert_eq!(report.accepted, blocks);
    assert_eq!(report.to_height, blocks);
    assert_eq!(client.height(), blocks);
    println!(
        "chain_prepare_ms={:.1} accept_connect_sync_ms={:.1} headers_per_sec={:.0} rounds={} accepted={}",
        build.as_secs_f64() * 1000.0,
        sync.as_secs_f64() * 1000.0,
        blocks as f64 / sync.as_secs_f64(),
        report.rounds,
        report.accepted
    );
    drop(client);
    let _ = peer.1.join();
}
