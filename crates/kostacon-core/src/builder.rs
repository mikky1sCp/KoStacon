//! Transaction builders shared by the miner and wallet.
//!
//! Coinbase construction lives in core because every node (miner or verifier)
//! must be able to build and validate the subsidy commitment. Regular private
//! transactions are built by the wallet crate.

use crate::error::CoreError;
use crate::params::TX_VERSION;
use crate::types::{Transaction, TxOutput};
use kostacon_crypto::coinbase as coinbase_proof;
use kostacon_crypto::hash::{compress_point, generator_g, random_scalar};
use kostacon_crypto::stealth::derive_output;
use kostacon_crypto::{Address, BulletproofRangeProof, RangeProofScheme, Scalar};

/// Build a fully confidential coinbase transaction paying `subsidy` to
/// `recipient` as a stealth output.
pub fn build_coinbase_with_ephemeral(
    height: u64,
    recipient: &Address,
    subsidy: u64,
    ephemeral_r: &Scalar,
) -> Result<Transaction, CoreError> {
    recipient.validate()?;
    let derived = derive_output(recipient, ephemeral_r, 0, subsidy)?;
    let range_proof = BulletproofRangeProof::prove(subsidy, &derived.blinding, &derived.commitment)
        .map_err(|e| CoreError::Wallet(format!("coinbase range proof: {e}")))?;
    let tx_pub_key = compress_point(&(ephemeral_r * generator_g()));
    let cb_proof = coinbase_proof::prove(
        height,
        &derived.commitment,
        &derived.blinding,
        subsidy,
        &tx_pub_key,
    )?;
    let output = TxOutput {
        stealth_pub: derived.stealth_pub,
        commitment: derived.commitment,
        enc_amount: derived.enc_amount,
        range_proof,
    };
    Ok(Transaction {
        version: TX_VERSION,
        coinbase_height: Some(height),
        fee_tier: 0,
        inputs: Vec::new(),
        outputs: vec![output],
        fee_commitment: None,
        fee_range_proof: None,
        tx_pub_key,
        coinbase_proof: Some(cb_proof),
    })
}

pub fn build_coinbase(
    height: u64,
    recipient: &Address,
    subsidy: u64,
) -> Result<Transaction, CoreError> {
    let r = random_scalar();
    build_coinbase_with_ephemeral(height, recipient, subsidy, &r)
}
