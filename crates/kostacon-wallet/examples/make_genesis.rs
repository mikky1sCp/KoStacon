//! One-off genesis generator for the KoStacon v0.2.0 dev network.
//!
//! Usage:
//! ```text
//! cargo run --offline -p kostacon-wallet --example make_genesis -- genesis.json
//! ```
//!
//! The genesis coinbase is fully confidential (Bulletproofs range proof,
//! stealth one-time key, Pedersen commitment, coinbase equality proof) and pays
//! the initial 50 KST subsidy to the main `kst1` address derived from the
//! well-known DEV founder seed `[0x42; 32]`. This seed is public test material
//! and must never be used on a network with real value. Genesis is mined to the
//! initial difficulty and is committed into the repository so every node starts
//! from the same chain id. v0.2.0 changed the commitment convention, proof
//! systems, header hash domain and tx format, so the v0.1.0 genesis file is
//! intentionally incompatible and must be regenerated (not migrated).

use kostacon_core::builder::build_coinbase;
use kostacon_core::consensus::{ConsensusEngine, Sha256Pow};
use kostacon_core::params::{
    block_subsidy, BLOCK_VERSION, GENESIS_TIMESTAMP, INITIAL_DIFFICULTY_BITS,
};
use kostacon_core::types::Block;
use kostacon_core::validation::validate_genesis;
use kostacon_crypto::hash::hex_encode;
use kostacon_wallet::Wallet;

pub const DEV_FOUNDER_SEED: [u8; 32] = [0x42; 32];

fn main() {
    let out_path = std::env::args()
        .nth(1)
        .unwrap_or_else(|| "genesis.json".to_string());
    let wallet = Wallet::from_seed(DEV_FOUNDER_SEED);
    let founder = wallet.address_at(0);
    let engine = Sha256Pow;
    let tx = build_coinbase(0, &founder, block_subsidy(0)).expect("coinbase");
    let mut header = Block::header_with_root(
        0,
        [0u8; 32],
        GENESIS_TIMESTAMP,
        INITIAL_DIFFICULTY_BITS,
        vec![tx.clone()],
    );
    header.version = BLOCK_VERSION;
    engine.mine(&mut header).expect("mine genesis");
    let block = Block {
        header,
        transactions: vec![tx],
    };
    validate_genesis(&block, &engine).expect("valid genesis");
    let json = serde_json::to_vec(&block).expect("serialize genesis");
    std::fs::write(&out_path, &json).expect("write genesis");
    println!("genesis written to {out_path} ({} bytes)", json.len());
    println!("hash:            {}", hex_encode(&block.hash()));
    println!("founder address: {}", founder.encode());
    println!(
        "dev founder seed (PUBLIC TEST KEY): {}",
        hex_encode(&DEV_FOUNDER_SEED)
    );
    println!("merkle root:     {}", hex_encode(&block.header.merkle_root));
    println!("nonce:           {}", block.header.nonce);
}
