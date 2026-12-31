//! View-key-only (watch-only) wallet (v0.6.0).
//!
//! A watch-only wallet holds the account **view secret** `a` and one or more
//! public addresses `(A, B)` / subaddresses `(A, D)`. It can recognise outputs,
//! decrypt amounts with ECDH and verify that the recovered `(amount, blinding)`
//! opens the on-chain Pedersen commitment and Bulletproof range proof, but it
//! has no spend secret: it cannot compute key images, sign CLSAG or build a
//! transaction. The `try_spend` path is therefore a hard error, not a stub.

use kostacon_core::error::CoreError;
use kostacon_core::params::COINBASE_MATURITY;
use kostacon_core::types::{Block, OutPoint};
use kostacon_crypto::hash::{compress_point, hex_encode, scalar_to_bytes};
use kostacon_crypto::keys::decode_secret;
use kostacon_crypto::stealth::{recover_output_view, validate_stealth_pub};
use kostacon_crypto::{Address, BulletproofRangeProof, RangeProofScheme, Scalar};
use rand::rngs::OsRng;
use rand::RngCore;
use serde::{Deserialize, Serialize};

use crate::{wallet_err, Balance};

/// One output recognised by a watch-only wallet.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WatchOnlyOutput {
    pub outpoint: OutPoint,
    pub address_index: u32,
    pub amount: u64,
    pub blinding: [u8; 32],
    pub stealth_pub: [u8; 32],
    pub commitment: [u8; 32],
    pub height: u64,
    pub coinbase: bool,
    pub unlock_height: u64,
    /// Spend status is unknown without key images (always `None`).
    pub spent: Option<bool>,
}

/// Watch-only wallet: view secret plus public addresses, never a spend key.
#[derive(Clone, Debug)]
pub struct WatchOnlyWallet {
    /// `(view secret, address)` pairs. The built-in wallet derives an
    /// independent view secret per address index (v2 key derivation), so a
    /// watch-only wallet may need to hold one view key per watched address;
    /// [`WatchOnlyWallet::new`] accepts the common case of one key shared by
    /// all supplied addresses.
    entries: Vec<(Scalar, Address)>,
    scan_calls: u64,
}

impl WatchOnlyWallet {
    /// Build a watch-only wallet from a hex view secret and one or more
    /// addresses. Every address must correspond to the supplied view key
    /// (`addr.ecdh_view_pub() == a*G`); this prevents silently watching an
    /// unrelated address with the wrong key.
    pub fn new(view_key_hex: &str, addresses: Vec<Address>) -> Result<Self, CoreError> {
        if addresses.is_empty() {
            return Err(wallet_err(
                "watch-only wallet requires at least one address",
            ));
        }
        let view_secret = decode_secret(view_key_hex)
            .map_err(|e| wallet_err(format!("invalid view key: {e}")))?;
        if view_secret == Scalar::ZERO {
            return Err(wallet_err("view key must be non-zero"));
        }
        let view_pub = compress_point(&(view_secret * kostacon_crypto::hash::generator_g()));
        let mut entries = Vec::with_capacity(addresses.len());
        for addr in addresses {
            addr.validate()
                .map_err(|e| wallet_err(format!("invalid address: {e}")))?;
            if *addr.ecdh_view_pub() != view_pub {
                return Err(wallet_err(
                    "view key does not correspond to one of the supplied addresses",
                ));
            }
            entries.push((view_secret, addr));
        }
        Ok(Self {
            entries,
            scan_calls: 0,
        })
    }

    /// Convenience constructor for one main or subaddress.
    pub fn from_address(view_key_hex: &str, address: Address) -> Result<Self, CoreError> {
        Self::new(view_key_hex, vec![address])
    }

    /// Always `false`: a watch-only wallet holds no spend key.
    pub const fn can_spend(&self) -> bool {
        false
    }

    pub fn address_count(&self) -> usize {
        self.entries.len()
    }

    pub fn addresses(&self) -> Vec<Address> {
        self.entries.iter().map(|(_, a)| a.clone()).collect()
    }

    /// Append another address that shares this wallet's original view key.
    pub fn add_address(&mut self, address: Address) -> Result<(), CoreError> {
        let view_secret = self
            .entries
            .first()
            .map(|(s, _)| *s)
            .ok_or_else(|| wallet_err("watch-only wallet has no addresses"))?;
        let view_pub = compress_point(&(view_secret * kostacon_crypto::hash::generator_g()));
        address
            .validate()
            .map_err(|e| wallet_err(format!("invalid address: {e}")))?;
        if *address.ecdh_view_pub() != view_pub {
            return Err(wallet_err(
                "address does not correspond to this wallet's view key",
            ));
        }
        self.entries.push((view_secret, address));
        Ok(())
    }

    /// Append another address together with the view key that controls it.
    /// This supports the built-in wallet's per-index key derivation, where
    /// each address/subaddress has its own view secret.
    pub fn add_address_with_view_key(
        &mut self,
        view_key_hex: &str,
        address: Address,
    ) -> Result<(), CoreError> {
        let view_secret = decode_secret(view_key_hex)
            .map_err(|e| wallet_err(format!("invalid view key: {e}")))?;
        if view_secret == Scalar::ZERO {
            return Err(wallet_err("view key must be non-zero"));
        }
        address
            .validate()
            .map_err(|e| wallet_err(format!("invalid address: {e}")))?;
        let view_pub = compress_point(&(view_secret * kostacon_crypto::hash::generator_g()));
        if *address.ecdh_view_pub() != view_pub {
            return Err(wallet_err(
                "view key does not correspond to the supplied address",
            ));
        }
        self.entries.push((view_secret, address));
        Ok(())
    }

    pub fn scan_calls(&self) -> u64 {
        self.scan_calls
    }

    /// Scan one block, appending recognised outputs. Ownership is accepted only
    /// when the recovered `(amount, blinding)` opens the commitment and the
    /// output's Bulletproof range proof verifies.
    pub fn scan_block(&mut self, block: &Block, out: &mut Vec<WatchOnlyOutput>) {
        self.scan_calls = self.scan_calls.saturating_add(1);
        let height = block.header.height;
        for tx in &block.transactions {
            let txid = tx.txid();
            let coinbase = tx.is_coinbase();
            for (i, output) in tx.outputs.iter().enumerate() {
                if validate_stealth_pub(&output.stealth_pub).is_err() {
                    continue;
                }
                for (addr_idx, (view_secret, addr)) in self.entries.iter().enumerate() {
                    let Ok(Some(rec)) = recover_output_view(
                        view_secret,
                        addr,
                        &tx.tx_pub_key,
                        i as u32,
                        &output.stealth_pub,
                        &output.enc_amount,
                        &output.commitment,
                    ) else {
                        continue;
                    };
                    if !BulletproofRangeProof::verify(&output.commitment, &output.range_proof) {
                        continue;
                    }
                    out.push(WatchOnlyOutput {
                        outpoint: OutPoint {
                            txid,
                            index: i as u32,
                        },
                        address_index: addr_idx as u32,
                        amount: rec.amount,
                        blinding: scalar_to_bytes(&rec.blinding),
                        stealth_pub: output.stealth_pub,
                        commitment: output.commitment.to_bytes(),
                        height,
                        coinbase,
                        unlock_height: height.saturating_add(COINBASE_MATURITY),
                        spent: None,
                    });
                    break;
                }
            }
        }
    }

    pub fn scan_blocks(&mut self, blocks: &[Block]) -> Vec<WatchOnlyOutput> {
        let mut out = Vec::new();
        for block in blocks {
            self.scan_block(block, &mut out);
        }
        out
    }

    /// Balance from watch-only outputs. Spend status is unknown, so every
    /// recognised output counts as unspent (`spent` is always 0); amounts that
    /// are still within the maturity window are reported as `immature`.
    pub fn balance_from_owned(&self, owned: &[WatchOnlyOutput], next_height: u64) -> Balance {
        let mut bal = Balance::default();
        for o in owned {
            bal.total = bal.total.saturating_add(o.amount);
            if o.unlock_height <= next_height {
                bal.available = bal.available.saturating_add(o.amount);
            } else {
                bal.immature = bal.immature.saturating_add(o.amount);
            }
        }
        bal
    }

    /// Attempting to spend from a watch-only wallet is always an error: there
    /// is no spend key to produce a CLSAG signature or a key image.
    pub fn try_spend(
        &self,
        _to: &Address,
        _amount: u64,
    ) -> Result<kostacon_core::types::Transaction, CoreError> {
        Err(wallet_err(
            "watch-only wallet has no spend key and cannot create transactions; \
             use the spending wallet or a hardware signer",
        ))
    }

    /// Scan output metadata as reported by `scanoutputs`-style tooling.
    pub fn describe_output(&self, o: &WatchOnlyOutput) -> String {
        format!(
            "{}:{} amount={} height={} commitment={}",
            hex_encode(&o.outpoint.txid),
            o.outpoint.index,
            o.amount,
            o.height,
            hex_encode(&o.commitment)
        )
    }
}

/// Generate a random 32-byte view-key style secret (used by tests/tools to
/// create a watch-only wallet from a spending wallet's `secrets_at` view key).
pub fn random_view_secret() -> Scalar {
    let mut bytes = [0u8; 64];
    OsRng.fill_bytes(&mut bytes);
    Scalar::from_bytes_mod_order_wide(&bytes)
}
