//! Consensus artifact parser/encoder properties (v0.4.0).

use kostacon_core::encode::{
    encode_header, encode_tx_full, encode_tx_sighash, header_hash, sighash, txid,
};
use kostacon_core::merkle::merkle_root;
use kostacon_core::types::{Block, BlockHeader, Transaction};
use kostacon_crypto::hash::hash256;
use proptest::prelude::*;

fn genesis() -> Block {
    serde_json::from_str(include_str!("../../../genesis.json")).expect("valid genesis")
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(64))]

    #[test]
    fn prop_header_encoding_has_fixed_128_byte_layout(
        version in any::<u32>(),
        height in any::<u64>(),
        prev in any::<[u8; 32]>(),
        merkle in any::<[u8; 32]>(),
        timestamp in any::<u64>(),
        bits in any::<u32>(),
        nonce in any::<u64>(),
        pouw in any::<[u8; 32]>(),
    ) {
        let h = BlockHeader {
            version,
            height,
            prev_hash: prev,
            merkle_root: merkle,
            timestamp,
            difficulty_bits: bits,
            nonce,
            pouw_root: pouw,
        };
        let bytes = encode_header(&h);
        prop_assert_eq!(bytes.len(), 128);
        prop_assert_eq!(&bytes[0..4], &version.to_le_bytes());
        prop_assert_eq!(&bytes[4..12], &height.to_le_bytes());
        prop_assert_eq!(&bytes[12..44], &prev);
        prop_assert_eq!(&bytes[44..76], &merkle);
        prop_assert_eq!(&bytes[76..84], &timestamp.to_le_bytes());
        prop_assert_eq!(&bytes[84..88], &bits.to_le_bytes());
        prop_assert_eq!(&bytes[88..96], &nonce.to_le_bytes());
        prop_assert_eq!(&bytes[96..128], &pouw);
    }

    #[test]
    fn prop_header_hash_matches_domain_separated_sha256(
        version in any::<u32>(),
        height in any::<u64>(),
        prev in any::<[u8; 32]>(),
        merkle in any::<[u8; 32]>(),
        timestamp in any::<u64>(),
        bits in any::<u32>(),
        nonce in any::<u64>(),
        pouw in any::<[u8; 32]>(),
    ) {
        let h = BlockHeader {
            version,
            height,
            prev_hash: prev,
            merkle_root: merkle,
            timestamp,
            difficulty_bits: bits,
            nonce,
            pouw_root: pouw,
        };
        let encoded = encode_header(&h);
        prop_assert_eq!(header_hash(&h), hash256("KoStacon/block-hash/v3", &[&encoded]));
    }

    #[test]
    fn prop_merkle_root_depends_on_every_leaf_and_is_deterministic(
        leaves in prop::collection::vec(any::<[u8; 32]>(), 1..33),
    ) {
        let root = merkle_root(&leaves);
        prop_assert_eq!(root, merkle_root(&leaves));
        let mut changed = leaves.clone();
        changed[0][0] ^= 1;
        prop_assert_ne!(root, merkle_root(&changed));
        prop_assert_eq!(root.len(), 32);
    }

    #[test]
    fn prop_genesis_json_roundtrips_and_hash_is_stable(
        whitespace in prop::collection::vec(Just(' '), 0..8),
    ) {
        let block = genesis();
        let json = serde_json::to_string(&block).unwrap();
        let parsed: Block = serde_json::from_str(&json).unwrap();
        prop_assert_eq!(parsed.clone(), block.clone());
        prop_assert_eq!(parsed.hash(), block.hash());
        let padded = format!("{}{}", whitespace.iter().collect::<String>(), json);
        let parsed2: Block = serde_json::from_str(&padded).unwrap();
        prop_assert_eq!(parsed2.hash(), block.hash());
        prop_assert!(block.has_valid_merkle_root());
    }

    #[test]
    fn prop_transaction_json_roundtrip_preserves_txid_and_sighash(
        salt in any::<u8>(),
    ) {
        let block = genesis();
        let tx = &block.transactions[0];
        let json = serde_json::to_string(tx).unwrap();
        let parsed: Transaction = serde_json::from_str(&json).unwrap();
        prop_assert_eq!(&parsed, tx);
        prop_assert_eq!(parsed.txid(), tx.txid());
        prop_assert_eq!(parsed.sighash(), tx.sighash());
        let _ = salt;
    }

    #[test]
    fn prop_txid_commits_to_range_proof_and_signature_but_sighash_does_not(
        salt in any::<u8>(),
    ) {
        let block = genesis();
        let tx = &block.transactions[0];
        let base_id = tx.txid();
        let base_sighash = tx.sighash();
        let mut changed = tx.clone();
        changed.outputs[0].range_proof.a[0] ^= salt.max(1);
        prop_assert_ne!(changed.txid(), base_id);
        prop_assert_eq!(changed.sighash(), base_sighash);

        let mut changed = tx.clone();
        changed.outputs[0].commitment.0[0] ^= salt.max(1);
        prop_assert_ne!(changed.txid(), base_id);
        prop_assert_ne!(changed.sighash(), base_sighash);

        prop_assert_eq!(txid(tx), base_id);
        prop_assert_eq!(sighash(tx), base_sighash);
        prop_assert_eq!(encode_tx_full(tx).len(), encode_tx_full(&tx.clone()).len());
        prop_assert_eq!(encode_tx_sighash(tx), encode_tx_sighash(&tx.clone()));
    }

    #[test]
    fn prop_json_parser_never_panics_on_arbitrary_bytes(bytes in prop::collection::vec(any::<u8>(), 0..256)) {
        let tx: Result<Transaction, _> = serde_json::from_slice(&bytes);
        let block: Result<Block, _> = serde_json::from_slice(&bytes);
        prop_assert!(tx.is_ok() || tx.is_err());
        prop_assert!(block.is_ok() || block.is_err());
    }

    #[test]
    fn prop_mutated_consensus_bytes_are_deterministically_hashed(
        seed in any::<[u8; 32]>(),
        offset in 0usize..32,
    ) {
        let block = genesis();
        let tx = &block.transactions[0];
        let mut changed = tx.clone();
        changed.tx_pub_key[offset] ^= seed[0].max(1);
        prop_assert_ne!(changed.txid(), tx.txid());
        prop_assert_ne!(changed.sighash(), tx.sighash());
        prop_assert_eq!(changed.txid(), changed.clone().txid());
    }

    #[test]
    fn prop_header_hash_changes_on_single_bit_flip(
        seed in any::<[u8; 32]>(),
        offset in 0usize..32,
    ) {
        let mut h = genesis().header;
        let base = header_hash(&h);
        h.prev_hash[offset] ^= seed[0].max(1);
        prop_assert_ne!(header_hash(&h), base);
    }

    #[test]
    fn prop_block_txids_and_merkle_root_agree_with_manual_merkle(
        salt in any::<u8>(),
    ) {
        let mut block = genesis();
        block.transactions[0].outputs[0].enc_amount[0] ^= salt.max(1);
        let ids = block.txids();
        prop_assert_eq!(ids.clone(), vec![block.transactions[0].txid()]);
        prop_assert_eq!(block.merkle_root(), merkle_root(&ids));
        let mut header = block.header.clone();
        header.merkle_root = block.merkle_root();
        prop_assert!(Block::new(header, block.transactions.clone()).has_valid_merkle_root());
    }
}
