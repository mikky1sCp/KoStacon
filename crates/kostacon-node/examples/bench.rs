//! Reproducible single-process v0.3.0 benchmark for PoW and PoUW.
//!
//! This is a release-candidate engineering measurement, not a network-wide
//! capacity guarantee. It measures, on one CPU thread:
//! * raw `ConsensusEngine::mine` / `verify_pow` latency at the initial
//!   difficulty (SHA-256, 12 bits; matmul PoUW, 8 bits);
//! * full `NodeService::mine_one_at` latency (block construction, wallet
//!   coinbase, validation, SQLite commit, chain-state maintenance) for blocks
//!   mined exactly one target interval apart, so difficulty stays at its
//!   initial value;
//! * consensus validation throughput (tx/s) of a real confidential transaction
//!   with one input, two outputs, a ring of eight and Bulletproofs range
//!   proofs, repeatedly validated against the same chain state;
//! * workload wall time and transaction/proof sizes.
//!
//! Memory is sampled externally while `--hold-ms` keeps the process alive
//! after the report is written (see `docs/PERFORMANCE.md`). `#![forbid(unsafe_code)]`
//! is inherited from the node library; this example uses only safe std APIs.

#![forbid(unsafe_code)]

use kostacon_core::params::{
    BLOCK_VERSION, GENESIS_TIMESTAMP, POUW_MATRIX_DIM, POUW_TARGET_BLOCK_TIME_SECS,
    TARGET_BLOCK_TIME_SECS,
};
use kostacon_core::types::{BlockHeader, ChainState};
use kostacon_core::validation::validate_regular_transaction;
use kostacon_node::genesis::genesis_block;
use kostacon_node::service::{select_engine, NodeService};
use kostacon_storage::SqliteStorage;
use kostacon_wallet::Wallet;
use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

struct Args {
    engine: String,
    blocks: u64,
    validations: u64,
    report: Option<PathBuf>,
    hold_ms: u64,
}

fn parse_args() -> Result<Args, String> {
    let mut args = Args {
        engine: "pow".into(),
        blocks: 18,
        validations: 100,
        report: None,
        hold_ms: 0,
    };
    let mut it = std::env::args().skip(1);
    while let Some(flag) = it.next() {
        let mut value = || {
            it.next()
                .ok_or_else(|| format!("missing value after {flag}"))
        };
        match flag.as_str() {
            "--engine" => args.engine = value()?,
            "--blocks" => {
                args.blocks = value()?
                    .parse()
                    .map_err(|_| "invalid --blocks".to_string())?
            }
            "--validations" => {
                args.validations = value()?
                    .parse()
                    .map_err(|_| "invalid --validations".to_string())?
            }
            "--report" => args.report = Some(PathBuf::from(value()?)),
            "--hold-ms" => {
                args.hold_ms = value()?
                    .parse()
                    .map_err(|_| "invalid --hold-ms".to_string())?
            }
            "--help" | "-h" => {
                println!(
                    "kostacon-bench [--engine pow|pouw] [--blocks N] [--validations N] \
                     [--report FILE] [--hold-ms N]\n\
                     Build with --features pouw to make the pouw engine available."
                );
                std::process::exit(0);
            }
            other => return Err(format!("unknown argument {other} (try --help)")),
        }
    }
    if args.blocks < 18 {
        return Err("--blocks must be at least 18 so the wallet has a mature ring of eight".into());
    }
    if args.validations == 0 {
        return Err("--validations must be greater than zero".into());
    }
    Ok(args)
}

fn temp_dir() -> Result<PathBuf, String> {
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|e| e.to_string())?
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("kostacon_bench_{}_{}", std::process::id(), stamp));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    Ok(dir)
}

fn run() -> Result<(), String> {
    let args = parse_args()?;
    let engine = select_engine(Some(&args.engine)).map_err(|e| e.to_string())?;
    let target_secs = if engine.is_pouw() {
        POUW_TARGET_BLOCK_TIME_SECS
    } else {
        TARGET_BLOCK_TIME_SECS
    };
    let workload_start = Instant::now();

    // --- Raw engine latency on a fixed header --------------------------------
    let mut raw_header = BlockHeader {
        version: BLOCK_VERSION,
        height: 1,
        prev_hash: [0x11; 32],
        merkle_root: [0x22; 32],
        timestamp: GENESIS_TIMESTAMP + target_secs,
        difficulty_bits: engine.initial_difficulty_bits(),
        nonce: 0,
        pouw_root: [0u8; 32],
    };
    let raw_reps = 5u32;
    let mut raw_mine_total_ms = 0.0f64;
    let mut raw_verify_total_ms = 0.0f64;
    for i in 0..raw_reps {
        raw_header.nonce = 0;
        raw_header.height = 1 + i as u64;
        let t = Instant::now();
        engine.mine(&mut raw_header).map_err(|e| e.to_string())?;
        raw_mine_total_ms += t.elapsed().as_secs_f64() * 1000.0;
        let t = Instant::now();
        if !engine.verify_pow(&raw_header) {
            return Err("freshly mined header failed verification".into());
        }
        raw_verify_total_ms += t.elapsed().as_secs_f64() * 1000.0;
    }

    // --- NodeService end-to-end block production -----------------------------
    let dir = temp_dir()?;
    let storage =
        Arc::new(SqliteStorage::open(dir.join("chain.sqlite")).map_err(|e| e.to_string())?);
    let service = NodeService::open(
        storage,
        engine.clone(),
        genesis_block(),
        dir.clone(),
        dir.join("wallet.json"),
        "127.0.0.1:0".to_string(),
    )
    .map_err(|e| e.to_string())?;
    let (_, miner_address) = service.wallet_new_address().map_err(|e| e.to_string())?;
    let mine_start = Instant::now();
    for height in 1..=args.blocks {
        let timestamp = GENESIS_TIMESTAMP + height * target_secs;
        service
            .mine_one_at(&miner_address, Some(timestamp))
            .map_err(|e| e.to_string())?;
    }
    let node_mining_ms = mine_start.elapsed().as_secs_f64() * 1000.0;
    if service.height() != args.blocks {
        return Err("node did not reach the requested height".into());
    }

    // --- Real confidential transaction validation throughput -----------------
    let wallet = Wallet::load(dir.join("wallet.json")).map_err(|e| e.to_string())?;
    let blocks = service.active_blocks_snapshot();
    let state = ChainState::from_blocks(&blocks);
    let next_height = state.height + 1;
    let recipient = Wallet::from_seed([0x5Au8; 32]).address_at(0);
    let tx = wallet
        .build_transaction(
            &blocks,
            &state,
            &recipient,
            5 * 100_000_000,
            None,
            next_height,
        )
        .map_err(|e| format!("benchmark transaction construction: {e}"))?;
    let empty_images = HashSet::new();
    let empty_txids = HashSet::new();
    validate_regular_transaction(&tx, &state, &empty_images, &empty_txids, next_height)
        .map_err(|e| format!("benchmark transaction failed validation: {e}"))?;
    let validate_start = Instant::now();
    for _ in 0..args.validations {
        validate_regular_transaction(&tx, &state, &empty_images, &empty_txids, next_height)
            .map_err(|e| format!("benchmark transaction validation: {e}"))?;
    }
    let validate_ms = validate_start.elapsed().as_secs_f64() * 1000.0;
    let validation_tps = args.validations as f64 / (validate_ms / 1000.0);
    let workload_ms = workload_start.elapsed().as_secs_f64() * 1000.0;

    let report = format!(
        "version={}\nengine={}\nis_pouw={}\nmatrix_dim={}\ndifficulty_bits={}\ntarget_block_secs={}\nraw_reps={}\nraw_mine_avg_ms={:.3}\nraw_verify_avg_ms={:.3}\nnode_blocks={}\nnode_mining_total_ms={:.3}\nnode_block_avg_ms={:.3}\nnode_block_tps={:.3}\ntx_bytes={}\ntx_inputs={}\ntx_outputs={}\ntx_ring_size={}\ntx_proof_bytes={}\nvalidations={}\nvalidation_total_ms={:.3}\nvalidation_tps={:.2}\nworkload_wall_ms={:.3}\n",
        env!("CARGO_PKG_VERSION"),
        engine.name(),
        engine.is_pouw(),
        POUW_MATRIX_DIM,
        engine.initial_difficulty_bits(),
        target_secs,
        raw_reps,
        raw_mine_total_ms / raw_reps as f64,
        raw_verify_total_ms / raw_reps as f64,
        args.blocks,
        node_mining_ms,
        node_mining_ms / args.blocks as f64,
        args.blocks as f64 / (node_mining_ms / 1000.0),
        tx.weight_bytes(),
        tx.inputs.len(),
        tx.outputs.len(),
        tx.inputs[0].ring.len(),
        tx.total_proof_bytes(),
        args.validations,
        validate_ms,
        validation_tps,
        workload_ms,
    );
    print!("{report}");
    if let Some(path) = &args.report {
        std::fs::write(path, &report).map_err(|e| format!("write report: {e}"))?;
    }
    use std::io::Write;
    let _ = std::io::stdout().flush();
    if args.hold_ms > 0 {
        eprintln!(
            "[bench] workload complete; holding process for {} ms for external memory sampling",
            args.hold_ms
        );
        std::thread::sleep(std::time::Duration::from_millis(args.hold_ms));
    }
    drop(service);
    let _ = std::fs::remove_dir_all(&dir);
    Ok(())
}

fn main() {
    if let Err(e) = run() {
        eprintln!("benchmark error: {e}");
        std::process::exit(1);
    }
}
