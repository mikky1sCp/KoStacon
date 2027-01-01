use kostacon_core::types::{
    Block, BlockHeader, Commitment, OutPoint, RangeProof, RingSignature, Transaction, TxInput,
    TxOutput,
};
use kostacon_net::protocol::{encode_frame, Message};

fn max_tx() -> Transaction {
    let sig = RingSignature {
        c1: [255u8; 32],
        d: [255u8; 32],
        s: vec![[255u8; 32]; 32],
    };
    let rp = || RangeProof {
        a: [255u8; 32],
        s: [255u8; 32],
        t1: [255u8; 32],
        t2: [255u8; 32],
        taux: [255u8; 32],
        mu: [255u8; 32],
        t_hat: [255u8; 32],
        ip_a: [255u8; 32],
        ip_b: [255u8; 32],
        l: vec![[255u8; 32]; 6],
        r: vec![[255u8; 32]; 6],
    };
    let input = TxInput {
        ring: vec![
            OutPoint {
                txid: [255u8; 32],
                index: u32::MAX
            };
            32
        ],
        key_image: [255u8; 32],
        commitment: Commitment([255u8; 32]),
        signature: sig,
    };
    let output = TxOutput {
        stealth_pub: [255u8; 32],
        commitment: Commitment([255u8; 32]),
        enc_amount: [255u8; 8],
        range_proof: rp(),
    };
    Transaction {
        version: 255,
        coinbase_height: None,
        fee_tier: 255,
        inputs: vec![input.clone(); 16],
        outputs: vec![output.clone(); 16],
        fee_commitment: Some(Commitment([255u8; 32])),
        fee_range_proof: Some(rp()),
        tx_pub_key: [255u8; 32],
        coinbase_proof: None,
    }
}

#[test]
fn probe_sizes() {
    let tx = max_tx();
    let tx_json = serde_json::to_vec(&tx).unwrap().len();
    let header = BlockHeader {
        version: u32::MAX,
        height: u64::MAX,
        prev_hash: [255u8; 32],
        merkle_root: [255u8; 32],
        timestamp: u64::MAX,
        difficulty_bits: u32::MAX,
        nonce: u64::MAX,
        pouw_root: [255u8; 32],
    };
    let block = Block {
        header,
        transactions: vec![tx.clone(); 256],
    };
    let block_json = serde_json::to_vec(&block).unwrap().len();
    let frame = encode_frame(&Message::Blocks {
        blocks: vec![block.clone()],
    })
    .unwrap()
    .len();
    let frame1 = encode_frame(&Message::Block {
        block: block.clone(),
    })
    .unwrap()
    .len();
    println!("tx_json={tx_json} block_json={block_json} frame_blocks={frame} frame_block={frame1}");
}
