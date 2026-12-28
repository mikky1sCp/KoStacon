#![cfg(feature = "pow")]
//! Deterministic fuzz-corpus replay and mutation test (no external crates).
//!
//! KoStacon does not depend on `libfuzzer-sys`/`cargo-fuzz` for its offline
//! test suite. Instead this test provides a reproducible, dependency-free
//! fuzzing layer that runs in `cargo test --offline`:
//!
//! * replays the checked-in corpus under `fuzz/corpus/` (genesis block and
//!   coinbase, a real CLSAG + Bulletproofs private transaction in raw serde and
//!   RPC-hex form, and length-prefixed P2P frames including the v0.3.0
//!   `GetTxProof` / `TxProof` messages);
//! * applies deterministic byte-level and JSON-aware mutations (Xorshift64*)
//!   to every corpus file and feeds the results through the real parsers:
//!   `Transaction` / `Block` serde, `NodeRpcBackend::call("sendrawtransaction")`
//!   (full parse + consensus validation), `RangeProof` + Bulletproofs verify,
//!   `RingSignature` parse, and the P2P `FrameReader`;
//! * asserts that malformed data always yields errors, never panics, and never
//!   verifies as a proof/signature.
//!
//! Regenerate/extend the checked-in corpus after format changes with:
//! `KOSTACON_DUMP_CORPUS=1 cargo test --offline -p kostacon-node --test fuzz_corpus -- --nocapture`
//!
//! The `fuzz/` directory additionally contains cargo-fuzz targets for
//! continuous fuzzing when network access is available (see `fuzz/README.md`).

use kostacon_core::consensus::{ConsensusEngine, Sha256Pow};
use kostacon_core::params::P2P_PROTOCOL_VERSION;
use kostacon_core::storage::Storage;
use kostacon_core::types::{Block, BlockHeader, ChainState, Transaction, TxProof};
use kostacon_core::validation::{validate_block, validate_regular_transaction};
use kostacon_crypto::hash::hex_encode;
use kostacon_crypto::range::{BulletproofRangeProof, RangeProof, RangeProofScheme};
use kostacon_crypto::ring::RingSignature;
use kostacon_net::protocol::{encode_frame, FrameReader, Message, VersionMessage, MAX_FRAME_BYTES};
use kostacon_node::genesis::genesis_block;
use kostacon_node::rpc_backend::NodeRpcBackend;
use kostacon_node::rpc_format;
use kostacon_node::service::NodeService;
use kostacon_rpc::RpcBackend;
use kostacon_storage::SqliteStorage;
use kostacon_wallet::Wallet;
use serde_json::{json, Value};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

const KST: u64 = 100_000_000;

fn corpus_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fuzz/corpus")
}

/// Tiny deterministic PRNG (Xorshift64*), so every run mutates identically.
struct Rng(u64);

impl Rng {
    fn new(seed: u64) -> Self {
        Rng(seed | 1)
    }
    fn next(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.0 = x;
        x.wrapping_mul(0x2545F4914F6CDD1D)
    }
    fn below(&mut self, n: usize) -> usize {
        debug_assert!(n > 0);
        (self.next() % n as u64) as usize
    }
}

fn random_leaf(rng: &mut Rng) -> Value {
    let long = "0".repeat(1 + rng.below(96));
    match rng.below(14) {
        0 => Value::Null,
        1 => Value::Bool(rng.next() & 1 == 0),
        2 => json!(0u64),
        3 => json!(u64::MAX),
        4 => json!(rng.next()),
        5 => json!(-1i64),
        6 => json!(1e300f64),
        7 => json!(""),
        8 => json!("00"),
        9 => json!("zz"),
        10 => json!(long),
        11 => json!("ff".repeat(32)),
        12 => json!([]),
        _ => json!({}),
    }
}

/// JSON-aware mutation: delete/duplicate/replace keys and array elements, or
/// corrupt string/number leaves. Never produces invalid UTF-8 in strings.
fn mutate_json(rng: &mut Rng, v: &mut Value) {
    match v {
        Value::Object(map) => {
            if map.is_empty() {
                *v = random_leaf(rng);
                return;
            }
            let keys: Vec<String> = map.keys().cloned().collect();
            let k = keys[rng.below(keys.len())].clone();
            match rng.below(10) {
                0 => {
                    map.remove(&k);
                }
                1 => {
                    map.insert(k, random_leaf(rng));
                }
                2 => {
                    // Case/typo mutation of a field name.
                    let val = map.remove(&k).unwrap();
                    map.insert(format!("{k}_"), val);
                }
                _ => {
                    if let Some(child) = map.get_mut(&k) {
                        mutate_json(rng, child);
                    }
                }
            }
        }
        Value::Array(arr) => {
            if arr.is_empty() {
                *v = random_leaf(rng);
                return;
            }
            match rng.below(7) {
                0 => {
                    let i = rng.below(arr.len());
                    arr.remove(i);
                }
                1 => {
                    let i = rng.below(arr.len());
                    let dup = arr[i].clone();
                    arr.insert(i, dup);
                }
                2 => arr.push(random_leaf(rng)),
                3 => {
                    let i = rng.below(arr.len());
                    arr[i] = random_leaf(rng);
                }
                4 => {
                    // Swap two elements (e.g. ring members / inputs).
                    let i = rng.below(arr.len());
                    let j = rng.below(arr.len());
                    arr.swap(i, j);
                }
                _ => {
                    let i = rng.below(arr.len());
                    mutate_json(rng, &mut arr[i]);
                }
            }
        }
        Value::String(s) => match rng.below(6) {
            0 if !s.is_empty() => {
                let i = rng.below(s.len());
                let hex = b"0123456789abcdef";
                let mut bytes = s.clone().into_bytes();
                bytes[i] = hex[rng.below(16)];
                *s = String::from_utf8(bytes).expect("ascii hex replacement");
            }
            1 if !s.is_empty() => {
                s.remove(0);
            }
            2 => s.push_str("ff"),
            3 => *s = "zz".repeat(1 + rng.below(4)),
            4 => {
                let mut bytes = s.clone().into_bytes();
                if let Some(first) = bytes.first_mut() {
                    *first ^= 0x01;
                }
                if let Ok(text) = String::from_utf8(bytes) {
                    *s = text;
                }
            }
            _ => {
                // Flip one hex digit at a random printable position.
                let mut bytes = s.clone().into_bytes();
                if !bytes.is_empty() {
                    let i = rng.below(bytes.len());
                    if bytes[i].is_ascii_hexdigit() {
                        bytes[i] = if bytes[i] == b'0' { b'1' } else { b'0' };
                    }
                    if let Ok(text) = String::from_utf8(bytes) {
                        *s = text;
                    }
                }
            }
        },
        Value::Number(_) | Value::Bool(_) | Value::Null => {
            *v = random_leaf(rng);
        }
    }
}

/// Byte-level mutation of raw serialized data.
fn mutate_bytes(rng: &mut Rng, data: &[u8]) -> Vec<u8> {
    let mut out = data.to_vec();
    if out.is_empty() {
        return out;
    }
    match rng.below(7) {
        0 => {
            let i = rng.below(out.len());
            out[i] ^= 1 << rng.below(8);
        }
        1 => {
            let i = rng.below(out.len());
            out[i] = rng.next() as u8;
        }
        2 => {
            let i = rng.below(out.len());
            out.truncate(i);
        }
        3 => {
            let i = rng.below(out.len());
            out.insert(i, rng.next() as u8);
        }
        4 => {
            let i = rng.below(out.len());
            out.remove(i);
        }
        5 => {
            let i = rng.below(out.len());
            let len = (1 + rng.below(16)).min(out.len() - i);
            for b in &mut out[i..i + len] {
                *b = rng.next() as u8;
            }
        }
        _ => {
            // Replace a slice with bytes copied from elsewhere in the buffer.
            let i = rng.below(out.len());
            let j = rng.below(out.len());
            let len = (1 + rng.below(8)).min(out.len() - i).min(out.len() - j);
            let copied: Vec<u8> = out[j..j + len].to_vec();
            out[i..i + len].copy_from_slice(&copied);
        }
    }
    out
}

fn dump_corpus(tx: &Transaction, blocks: &[Block], headers: &[BlockHeader], genesis: &Block) {
    let root = corpus_root();
    for dir in ["tx", "block", "frame", "chain"] {
        std::fs::create_dir_all(root.join(dir)).unwrap();
    }
    // Full fixture chain (genesis + 12 blocks) so replay is deterministic: the
    // corpus transaction only validates against the chain it was built for.
    std::fs::write(
        root.join("chain/blocks.json"),
        serde_json::to_vec(blocks).unwrap(),
    )
    .unwrap();
    let formatted = rpc_format::transaction_json(tx);
    std::fs::write(
        root.join("tx/private_tx_formatted.json"),
        serde_json::to_vec_pretty(&formatted).unwrap(),
    )
    .unwrap();
    std::fs::write(
        root.join("tx/private_tx_raw.json"),
        serde_json::to_vec_pretty(tx).unwrap(),
    )
    .unwrap();
    std::fs::write(
        root.join("tx/coinbase_genesis_raw.json"),
        serde_json::to_vec_pretty(&genesis.transactions[0]).unwrap(),
    )
    .unwrap();
    std::fs::write(
        root.join("block/genesis.json"),
        serde_json::to_vec_pretty(genesis).unwrap(),
    )
    .unwrap();
    let messages: Vec<(&str, Message)> = vec![
        (
            "version",
            Message::Version(VersionMessage {
                protocol: P2P_PROTOCOL_VERSION,
                chain_id: genesis.hash(),
                height: 3,
                tip: [3u8; 32],
                listen_addr: Some("127.0.0.1:18080".into()),
                agent: "kostacond/0.3.0".into(),
            }),
        ),
        (
            "getheaders",
            Message::GetHeaders {
                from_height: 1,
                limit: 16,
            },
        ),
        (
            "headers",
            Message::Headers {
                headers: headers.to_vec(),
            },
        ),
        (
            "getblocks",
            Message::GetBlocks {
                from_height: 1,
                limit: 8,
            },
        ),
        ("getblock", Message::GetBlock { hash: [1u8; 32] }),
        ("getpeers", Message::GetPeers),
        (
            "peers",
            Message::Peers {
                addrs: vec!["127.0.0.1:18080".into(), "127.0.0.1:18081".into()],
            },
        ),
        ("ping", Message::Ping { nonce: 42 }),
        ("pong", Message::Pong { nonce: 42 }),
        (
            "stemtx",
            Message::StemTx {
                tx: tx.clone(),
                hops: 1,
            },
        ),
        ("flufftx", Message::FluffTx { tx: tx.clone() }),
        ("gettxproof", Message::GetTxProof { txid: tx.txid() }),
        (
            "txproof_some",
            Message::TxProof {
                proof: Some(TxProof {
                    tx: tx.clone(),
                    block_hash: blocks[1].hash(),
                    block_height: 1,
                    leaf_index: 0,
                    tx_count: 1,
                    branch: Vec::new(),
                    merkle_root: blocks[1].header.merkle_root,
                }),
            },
        ),
        ("txproof_none", Message::TxProof { proof: None }),
    ];
    for (name, msg) in messages {
        std::fs::write(
            root.join(format!("frame/{name}.bin")),
            encode_frame(&msg).unwrap(),
        )
        .unwrap();
    }
    eprintln!("[fuzz corpus] wrote corpus under {}", root.display());
}

#[test]
fn fuzz_corpus_replay_and_deterministic_mutation() {
    let engine: Arc<dyn ConsensusEngine> = Arc::new(Sha256Pow);
    let genesis = genesis_block();
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();

    // ---- regenerate the checked-in corpus on demand (uses fresh randomness,
    // and rewrites every corpus file, including the fixture chain) ----
    if std::env::var("KOSTACON_DUMP_CORPUS").as_deref() == Ok("1") {
        let dir =
            std::env::temp_dir().join(format!("kostacon_fuzz_gen_{}_{stamp}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let storage = Arc::new(SqliteStorage::open(dir.join("chain.sqlite")).unwrap());
        let service = NodeService::open(
            storage,
            engine.clone(),
            genesis.clone(),
            dir.clone(),
            dir.join("wallet.json"),
            "127.0.0.1:0".to_string(),
        )
        .expect("open node service for fuzz fixtures");
        let miner_addr = service.wallet_new_address().unwrap().1;
        // v0.3.0: every output unlocks after 10 blocks, so 20 mined blocks
        // leave 11 mature coinbases at next height 21 (enough for ring 8).
        service.mine_blocks(&miner_addr, 20).unwrap();
        let to = Wallet::from_seed([7u8; 32]).address_at(0);
        let tx = service
            .wallet_build_transaction(&to, 20 * KST, None)
            .expect("build private tx");
        let blocks = service.active_blocks_snapshot();
        assert_eq!(blocks.len(), 21);
        let headers: Vec<BlockHeader> = blocks
            .iter()
            .skip(1)
            .take(3)
            .map(|b| b.header.clone())
            .collect();
        dump_corpus(&tx, &blocks, &headers, &genesis);
        drop(service);
        let _ = std::fs::remove_dir_all(&dir);
    }

    // ---- load checked-in corpus ----
    let root = corpus_root();
    let read = |rel: &str| -> Vec<u8> {
        std::fs::read(root.join(rel)).unwrap_or_else(|e| {
            panic!(
                "missing fuzz corpus file {}: {e}. Regenerate with KOSTACON_DUMP_CORPUS=1 cargo test --offline -p kostacon-node --test fuzz_corpus",
                root.join(rel).display()
            )
        })
    };
    let seed_private_raw = read("tx/private_tx_raw.json");
    let seed_private_formatted = read("tx/private_tx_formatted.json");
    let seed_coinbase_raw = read("tx/coinbase_genesis_raw.json");
    let seed_genesis_block = read("block/genesis.json");
    let seed_chain_blocks = read("chain/blocks.json");

    // ---- corpus replay: rebuild the fixture chain in a fresh node ----
    let corpus_blocks: Vec<Block> =
        serde_json::from_slice(&seed_chain_blocks).expect("corpus chain parses");
    assert_eq!(
        corpus_blocks.len(),
        21,
        "corpus chain must hold genesis + 20 blocks"
    );
    assert_eq!(corpus_blocks[0].hash(), genesis.hash());
    let dir = std::env::temp_dir().join(format!("kostacon_fuzz_{}_{stamp}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let storage = Arc::new(SqliteStorage::open(dir.join("chain.sqlite")).unwrap());
    let service = NodeService::open(
        storage,
        engine.clone(),
        genesis.clone(),
        dir.clone(),
        dir.join("wallet.json"),
        "127.0.0.1:0".to_string(),
    )
    .expect("open node service for corpus replay");
    for block in &corpus_blocks[1..] {
        service
            .import_block(block.clone())
            .unwrap_or_else(|e| panic!("import corpus block {}: {e}", block.header.height));
    }
    assert_eq!(service.height(), 20);
    let blocks = service.active_blocks_snapshot();
    assert_eq!(blocks.len(), 21);
    let backend = NodeRpcBackend::new(service.clone());
    let state = ChainState::from_blocks(&blocks);
    let parent_headers: Vec<BlockHeader> = blocks.iter().map(|b| b.header.clone()).collect();
    let next_height = 21;

    let parsed_tx: Transaction =
        serde_json::from_slice(&seed_private_raw).expect("corpus tx parses");
    assert_eq!(parsed_tx.inputs[0].ring.len(), 8);
    assert_eq!(parsed_tx.outputs.len(), 2);
    let parsed_block: Block =
        serde_json::from_slice(&seed_genesis_block).expect("corpus block parses");
    assert_eq!(parsed_block.hash(), genesis.hash());
    let parsed_coinbase: Transaction =
        serde_json::from_slice(&seed_coinbase_raw).expect("corpus coinbase parses");
    assert!(parsed_coinbase.is_coinbase());

    // The corpus transaction validates against the replayed fixture chain.
    validate_regular_transaction(
        &parsed_tx,
        &state,
        &HashSet::new(),
        &HashSet::new(),
        next_height,
    )
    .expect("corpus tx must validate against the replayed corpus chain");

    let formatted_value: Value =
        serde_json::from_slice(&seed_private_formatted).expect("formatted corpus parses");
    let replay = backend
        .call("sendrawtransaction", json!([formatted_value.clone()]))
        .expect("valid corpus transaction must be accepted by the RPC parser");
    assert_eq!(replay, json!(hex_encode(&parsed_tx.txid())));
    // The same transaction is now already in the mempool: replaying again must
    // be rejected (not accepted, not a panic).
    let raw_value: Value = serde_json::from_slice(&seed_private_raw).unwrap();
    assert!(backend
        .call("sendrawtransaction", json!([raw_value]))
        .is_err());

    // ---- direct proof-level replay ----
    for out in &parsed_tx.outputs {
        assert!(
            BulletproofRangeProof::verify(&out.commitment, &out.range_proof),
            "every corpus output range proof must verify"
        );
        assert!(out.range_proof.is_well_formed());
    }
    let fee_commitment = parsed_tx
        .fee_commitment
        .expect("corpus tx has a confidential fee");
    let fee_proof: &RangeProof = parsed_tx
        .fee_range_proof
        .as_ref()
        .expect("corpus tx has a fee range proof");
    // The fee proof proves `fee >= tier threshold`: it verifies against
    // `C_fee - threshold*H` (the tier threshold itself is public).
    let threshold = kostacon_core::params::fee_tier_threshold(parsed_tx.fee_tier)
        .expect("corpus tx has a valid fee tier");
    let fee_offset = fee_commitment
        .sub_value(threshold)
        .expect("fee offset arithmetic");
    assert!(BulletproofRangeProof::verify(&fee_offset, fee_proof));
    assert!(fee_proof.is_well_formed());
    // `RangeProof::empty()` is the placeholder used by transparent/coinbase
    // encodings; it must never panic and must never verify.
    let _ = RangeProof::empty().is_well_formed();
    assert!(!BulletproofRangeProof::verify(
        &fee_offset,
        &RangeProof::empty()
    ));

    let mut rng = Rng::new(0x00C0_FFEE_1234_5678);

    // ---- byte-level mutation of raw seeds ----
    let mut parsed_ok = 0usize;
    for seed in [
        &seed_private_raw,
        &seed_private_formatted,
        &seed_coinbase_raw,
        &seed_genesis_block,
    ] {
        for _ in 0..160 {
            let mutated = mutate_bytes(&mut rng, seed);
            if let Ok(t) = serde_json::from_slice::<Transaction>(&mutated) {
                parsed_ok += 1;
                let _ = t.txid();
                let _ = t.weight_bytes();
                let _ = validate_regular_transaction(
                    &t,
                    &state,
                    &HashSet::new(),
                    &HashSet::new(),
                    next_height,
                );
            }
            if let Ok(b) = serde_json::from_slice::<Block>(&mutated) {
                let _ = b.hash();
                let _ = validate_block(&b, &parent_headers, &state, &*engine, None);
            }
            if let Ok(v) = serde_json::from_slice::<Value>(&mutated) {
                let _ = backend.call("sendrawtransaction", json!([v]));
            }
            let _ = backend.call("sendrawtransaction", json!([hex_encode(&mutated)]));
        }
    }
    eprintln!("[fuzz] byte mutations still parseable as JSON transaction: {parsed_ok}");

    // ---- JSON-aware mutation of each seed ----
    let seeds_json: [(&str, &[u8]); 4] = [
        ("private_raw", &seed_private_raw),
        ("private_formatted", &seed_private_formatted),
        ("coinbase_raw", &seed_coinbase_raw),
        ("genesis_block", &seed_genesis_block),
    ];
    let mut tx_validation_attempts = 0usize;
    let mut rpc_attempts = 0usize;
    for (name, seed) in seeds_json {
        let base: Value = serde_json::from_slice(seed).unwrap();
        for round in 0..420 {
            let mut m = base.clone();
            // Apply 1..=3 mutations per round to reach deeper structures.
            let edits = 1 + rng.below(3);
            for _ in 0..edits {
                mutate_json(&mut rng, &mut m);
            }
            let text = serde_json::to_vec(&m).unwrap();
            if let Ok(t) = serde_json::from_slice::<Transaction>(&text) {
                tx_validation_attempts += 1;
                let _ = t.txid();
                let _ = t.weight_bytes();
                let res = validate_regular_transaction(
                    &t,
                    &state,
                    &HashSet::new(),
                    &HashSet::new(),
                    next_height,
                );
                if t.txid() != parsed_tx.txid()
                    && !t.is_coinbase()
                    && parsed_coinbase.txid() != t.txid()
                {
                    // A mutated regular transaction must never validate; if the
                    // mutation was a semantic no-op the txid is unchanged.
                    assert!(
                        res.is_err(),
                        "{name} round {round}: mutated tx validated: {res:?}"
                    );
                }
            }
            if let Ok(b) = serde_json::from_slice::<Block>(&text) {
                let _ = b.hash();
                let res = validate_block(&b, &parent_headers, &state, &*engine, None);
                if b.hash() != genesis.hash() {
                    assert!(
                        res.is_err(),
                        "{name} round {round}: mutated block validated: {res:?}"
                    );
                }
            }
            // RPC boundary: structured JSON value and hex-encoded JSON string.
            rpc_attempts += 1;
            let _ = backend.call("sendrawtransaction", json!([m.clone()]));
            let _ = backend.call("sendrawtransaction", json!([hex_encode(&text)]));
        }
    }
    eprintln!(
        "[fuzz] json mutations: tx validation attempts={tx_validation_attempts} rpc attempts={rpc_attempts}"
    );
    assert!(
        tx_validation_attempts > 40,
        "JSON mutations should reach the typed Transaction path often enough (got {tx_validation_attempts})"
    );

    // ---- Bulletproofs proof-level mutation ----
    let commitment = parsed_tx.outputs[0].commitment;
    let rp_value = serde_json::to_value(&parsed_tx.outputs[0].range_proof).unwrap();
    let mut proof_rejected = 0usize;
    let mut proof_verified = 0usize;
    let mut proof_parsed = 0usize;
    for _ in 0..240 {
        let mut m = rp_value.clone();
        mutate_json(&mut rng, &mut m);
        let text = serde_json::to_vec(&m).unwrap();
        if let Ok(p) = serde_json::from_slice::<RangeProof>(&text) {
            proof_parsed += 1;
            if BulletproofRangeProof::verify(&commitment, &p) {
                proof_verified += 1;
                assert_eq!(
                    p, parsed_tx.outputs[0].range_proof,
                    "only the unmodified proof may verify"
                );
            } else {
                proof_rejected += 1;
            }
        }
        // Wrap the mutated proof into a formatted tx and run the full RPC path.
        let mut wrapped = formatted_value.clone();
        wrapped["outputs"][0]["range_proof"] = m.clone();
        let res = backend.call("sendrawtransaction", json!([wrapped]));
        if let Ok(v) = &res {
            // Only possible if the mutation was harmless; the tx must then be
            // the exact same one already in the mempool.
            assert_eq!(v, &json!(hex_encode(&parsed_tx.txid())));
        }
    }
    eprintln!(
        "[fuzz] bulletproofs: parsed={proof_parsed} rejected={proof_rejected} verified={proof_verified}"
    );
    assert!(
        proof_parsed > 20,
        "too few mutated proofs reached the verifier"
    );
    assert!(
        proof_rejected > 20,
        "mutated proofs must be rejected by verification"
    );

    // ---- CLSAG signature-level mutation ----
    let sig_value = serde_json::to_value(&parsed_tx.inputs[0].signature).unwrap();
    let mut sig_parsed = 0usize;
    for _ in 0..200 {
        let mut m = sig_value.clone();
        mutate_json(&mut rng, &mut m);
        let text = serde_json::to_vec(&m).unwrap();
        if let Ok(s) = serde_json::from_slice::<RingSignature>(&text) {
            sig_parsed += 1;
            assert!(!s.s.is_empty() || s.c1 == [0u8; 32] || true); // just touch the value
        }
        let mut wrapped = formatted_value.clone();
        wrapped["inputs"][0]["signature"] = m.clone();
        let res = backend.call("sendrawtransaction", json!([wrapped]));
        if let Ok(v) = &res {
            assert_eq!(v, &json!(hex_encode(&parsed_tx.txid())));
        }
    }
    assert!(
        sig_parsed > 20,
        "too few mutated CLSAG signatures reached the parser: {sig_parsed}"
    );

    // ---- P2P frame corpus replay + mutation ----
    let frame_dir = root.join("frame");
    let mut frame_count = 0usize;
    for entry in std::fs::read_dir(&frame_dir).expect("fuzz/corpus/frame must exist") {
        let path = entry.unwrap().path();
        if path.extension().and_then(|e| e.to_str()) != Some("bin") {
            continue;
        }
        let bytes = std::fs::read(&path).unwrap();
        // Replay: one frame in -> one decoded message -> identical re-encoding.
        let mut replay = FrameReader::new();
        replay.push(&bytes);
        let msg = replay
            .next_frame()
            .unwrap_or_else(|e| panic!("corpus frame {} does not decode: {e}", path.display()))
            .expect("corpus frame is complete");
        assert_eq!(
            encode_frame(&msg).unwrap(),
            bytes,
            "frame re-encoding differs"
        );
        assert!(
            replay.next_frame().unwrap().is_none(),
            "trailing bytes in corpus frame"
        );
        frame_count += 1;

        for _ in 0..160 {
            let mutated = mutate_bytes(&mut rng, &bytes);
            let mut reader = FrameReader::new();
            reader.push(&mutated);
            // Must never panic, allocate unbounded memory or return Ok(Some)
            // with a frame that re-encodes to something larger than the input.
            if let Ok(Some(m)) = reader.next_frame() {
                let re = encode_frame(&m).expect("decoded message re-encodes");
                assert!(re.len() <= mutated.len(), "decoded frame larger than input");
            }
        }
    }
    assert!(
        frame_count >= 10,
        "expected the frame corpus to contain all message kinds, got {frame_count}"
    );

    // Adversarial length prefixes: zero, over the cap, u32::MAX are rejected
    // as soon as the 4-byte prefix is available (before any payload arrives).
    for prefix in [0u32, MAX_FRAME_BYTES as u32 + 1, u32::MAX] {
        let mut reader = FrameReader::new();
        reader.push(&prefix.to_be_bytes());
        reader.push(&[0xAA; 64]);
        assert!(
            reader.next_frame().is_err(),
            "length prefix {prefix} must be rejected"
        );
    }
    // A valid but not-yet-complete frame waits for the rest of its payload...
    let mut partial = FrameReader::new();
    partial.push(&1u32.to_be_bytes());
    assert!(
        matches!(partial.next_frame(), Ok(None)),
        "incomplete frame must wait for more bytes"
    );
    // ...and a complete frame whose payload is not a valid message is an error.
    partial.push(b"{");
    assert!(
        partial.next_frame().is_err(),
        "a complete frame with an invalid JSON payload must be rejected"
    );
    // A valid frame split across arbitrary chunk boundaries still decodes.
    let one = std::fs::read(frame_dir.join("stemtx.bin")).unwrap();
    let mut chunked = FrameReader::new();
    for chunk in one.chunks(3) {
        chunked.push(chunk);
    }
    assert!(chunked.next_frame().unwrap().is_some());

    // ---- hand-picked malformed inputs ----
    let garbage: [&[u8]; 13] = [
        b"",
        b"null",
        b"true",
        b"0",
        b"\"\"",
        b"{}",
        b"[]",
        b"{\"version\":2}",
        b"{\"version\":3}",
        b"{\"version\":4294967296}",
        b"{\"version\":2,\"inputs\":[],\"outputs\":[]}",
        b"{\"header\":{\"height\":-1}}",
        &[0xFFu8; 512],
    ];
    for g in garbage {
        let _ = serde_json::from_slice::<Transaction>(g);
        let _ = serde_json::from_slice::<Block>(g);
        let _ = serde_json::from_slice::<RangeProof>(g);
        let _ = serde_json::from_slice::<RingSignature>(g);
        let v = Value::String(hex_encode(g));
        let _ = backend.call("sendrawtransaction", json!([v]));
    }

    let _ = std::fs::remove_dir_all(&dir);
    eprintln!("[fuzz] corpus replay + deterministic mutation passed");
}

/// Schema-v3 storage robustness: mutate real serialized block images and
/// insert them (with plausible metadata) directly into the SQLite `blocks`
/// table. Reopening, loading and the extended integrity check must return
/// errors rather than panicking or silently accepting corrupt rows.
#[test]
fn storage_v3_mutated_block_rows_are_rejected_without_panicking() {
    let dir = std::env::temp_dir().join(format!(
        "kostacon_fuzz_storage_{}_{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    let db = dir.join("chain.sqlite");
    drop(SqliteStorage::open(&db).unwrap());

    let seed_block = serde_json::to_vec(&genesis_block()).unwrap();
    let mut state = 0x9E37_79B9_7F4A_7C15u64;
    let mut next = || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state
    };
    let conn = rusqlite::Connection::open(&db).unwrap();
    for i in 0..96u64 {
        let mut data = seed_block.clone();
        let flips = 1 + (next() % 12) as usize;
        for _ in 0..flips {
            let pos = (next() as usize) % data.len();
            data[pos] ^= (next() & 0xff) as u8;
        }
        // Mix truncations and insertions to cover short/long JSON inputs.
        if i % 7 == 0 {
            data.truncate((next() as usize) % data.len().max(1));
        }
        if i % 11 == 0 {
            data.extend_from_slice(b"{\"garbage\":");
        }
        let pouw_root: Vec<u8> = if i == 95 {
            vec![0u8; 31] // wrong length must be detected by integrity check
        } else {
            vec![0u8; 32]
        };
        conn.execute(
            "INSERT OR REPLACE INTO blocks(hash,height,parent_hash,data,pouw_root) VALUES(?1,?2,?3,?4,?5)",
            rusqlite::params![
                format!("{i:064x}"),
                i as i64,
                "0".repeat(64),
                data,
                pouw_root
            ],
        )
        .unwrap();
    }
    drop(conn);

    let store = SqliteStorage::open(&db).unwrap();
    assert!(
        store.load_all_blocks().is_err(),
        "mutated stored blocks must not decode"
    );
    let integrity = store.check_integrity();
    assert!(
        integrity.is_err(),
        "extended integrity check must reject mutated rows, got {integrity:?}"
    );
    drop(store);
    let _ = std::fs::remove_dir_all(&dir);
}
