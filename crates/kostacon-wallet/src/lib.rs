//! Deterministic embedded wallet: keys, scanning, balance and private tx building.
//!
//! Key derivation (v0.1.0):
//! ```text
//! a_i = Hs("KoStacon/wallet/view/v1"  || seed || i || counter)
//! b_i = Hs("KoStacon/wallet/spend/v1" || seed || i || counter)
//! address_i = (a_i G, b_i G)
//! ```
//! Every `getnewaddress` allocates the next index. The wallet rescans the active
//! chain with its view keys, decrypts owned outputs, derives one-time spend keys
//! and marks spent outputs by comparing derived key images with chain history.
//!
//! SECURITY WARNING: `wallet.json` stores the 32-byte seed in plaintext. It must
//! be protected by filesystem permissions / disk encryption; password-based
//! encryption is planned for a later version. Never use a dev/test seed with
//! real value.

use kostacon_core::builder::build_coinbase;
use kostacon_core::error::CoreError;
use kostacon_core::params::{
    block_subsidy, COINBASE_MATURITY, MAX_TX_OUTPUTS, MIN_FEE, TX_VERSION,
};
use kostacon_core::types::{Block, ChainState, OutPoint, Transaction, TxInput, TxOutput};
use kostacon_crypto::commitment::Commitment;
use kostacon_crypto::hash::{
    compress_point, generator_g, generator_h, hash_to_scalar, random_bytes, random_scalar,
};
use kostacon_crypto::ring::{compute_key_image, sign as ring_sign};
use kostacon_crypto::stealth::{derive_output, recover_output_with_spend};
use kostacon_crypto::{Address, BitDecompositionRangeProof, RangeProofScheme, RingSignature, Scalar};
use rand::rngs::OsRng;
use rand::Rng;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::path::Path;

pub const WALLET_FILE_VERSION: u32 = 1;
pub const WALLET_PLAINTEXT_WARNING: &str =
    "WARNING: wallet file contains an unencrypted private seed; protect it with filesystem permissions or full-disk encryption";

#[derive(Clone, Debug, Serialize, Deserialize)]
struct WalletFile {
    version: u32,
    seed: [u8; 32],
    next_index: u32,
    warning: String,
}

#[derive(Clone, Debug)]
pub struct OwnedOutput {
    pub outpoint: OutPoint,
    pub address_index: u32,
    pub amount: u64,
    pub blinding: Scalar,
    pub spend_key: Scalar,
    pub stealth_pub: [u8; 32],
    pub commitment: Commitment,
    pub height: u64,
    pub coinbase: bool,
    pub unlock_height: u64,
    pub spent: bool,
}

impl OwnedOutput {
    pub fn key_image(&self) -> Result<[u8; 32], CoreError> {
        Ok(compute_key_image(&self.spend_key, &self.stealth_pub)?)
    }

    pub fn spendable_at(&self, next_height: u64) -> bool {
        !self.spent && self.unlock_height <= next_height
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct Balance {
    /// Sum of unspent owned outputs, including immature coinbase outputs.
    pub total: u64,
    /// Sum of unspent owned outputs spendable in the next block.
    pub available: u64,
    /// Sum of unspent coinbase outputs still locked by maturity.
    pub immature: u64,
    /// Sum of owned outputs already spent on chain.
    pub spent: u64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct OwnedOutputView {
    pub txid: String,
    pub output_index: u32,
    pub address_index: u32,
    pub amount: u64,
    pub height: u64,
    pub coinbase: bool,
    pub unlock_height: u64,
    pub spent: bool,
    pub key_image: Option<String>,
}

pub struct Wallet {
    seed: [u8; 32],
    next_index: u32,
}

impl Wallet {
    pub fn new_random() -> Self {
        Self {
            seed: random_bytes::<32>(),
            next_index: 0,
        }
    }

    pub fn from_seed(seed: [u8; 32]) -> Self {
        Self { seed, next_index: 0 }
    }

    pub fn from_seed_hex(hex_seed: &str) -> Result<Self, CoreError> {
        let seed = kostacon_crypto::hash::hex_decode_32(hex_seed)
            .map_err(|e| CoreError::Wallet(format!("invalid seed hex: {e}")))?;
        Ok(Self::from_seed(seed))
    }

    pub fn seed_hex(&self) -> String {
        kostacon_crypto::hash::hex_encode(&self.seed)
    }

    pub fn next_index(&self) -> u32 {
        self.next_index
    }

    pub fn address_count(&self) -> usize {
        self.next_index as usize
    }

    pub fn load(path: impl AsRef<Path>) -> Result<Self, CoreError> {
        let data = std::fs::read(path).map_err(|e| CoreError::Wallet(format!("read wallet: {e}")))?;
        let file: WalletFile =
            serde_json::from_slice(&data).map_err(|e| CoreError::Wallet(format!("parse wallet: {e}")))?;
        if file.version != WALLET_FILE_VERSION {
            return Err(CoreError::Wallet(format!(
                "unsupported wallet version {}",
                file.version
            )));
        }
        Ok(Self {
            seed: file.seed,
            next_index: file.next_index,
        })
    }

    pub fn save(&self, path: impl AsRef<Path>) -> Result<(), CoreError> {
        let path = path.as_ref();
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                std::fs::create_dir_all(parent)
                    .map_err(|e| CoreError::Wallet(format!("create wallet dir: {e}")))?;
            }
        }
        let file = WalletFile {
            version: WALLET_FILE_VERSION,
            seed: self.seed,
            next_index: self.next_index,
            warning: WALLET_PLAINTEXT_WARNING.to_string(),
        };
        let data = serde_json::to_vec_pretty(&file).map_err(|e| CoreError::Wallet(e.to_string()))?;
        std::fs::write(path, data).map_err(|e| CoreError::Wallet(format!("write wallet: {e}")))?;
        Ok(())
    }

    fn derive_secret(&self, label: &str, index: u32) -> Scalar {
        let idx = index.to_le_bytes();
        let mut counter = 0u32;
        loop {
            let c = counter.to_le_bytes();
            let s = hash_to_scalar("KoStacon/wallet/v1", &[label.as_bytes(), &self.seed, &idx, &c]);
            if s != Scalar::ZERO {
                return s;
            }
            counter = counter.wrapping_add(1);
        }
    }

    /// `(view_secret a_i, spend_secret b_i)` for an allocated or future index.
    pub fn secrets_at(&self, index: u32) -> (Scalar, Scalar) {
        (
            self.derive_secret("KoStacon/wallet/view/v1", index),
            self.derive_secret("KoStacon/wallet/spend/v1", index),
        )
    }

    pub fn address_at(&self, index: u32) -> Address {
        let (a, b) = self.secrets_at(index);
        Address::from_secret(&a, &b)
    }

    /// Allocate the next address index (does not persist by itself).
    pub fn allocate_address(&mut self) -> (u32, Address) {
        let index = self.next_index;
        self.next_index = self.next_index.checked_add(1).expect("address index overflow");
        let address = self.address_at(index);
        (index, address)
    }

    pub fn latest_address(&self) -> Option<(u32, Address)> {
        if self.next_index == 0 {
            None
        } else {
            let idx = self.next_index - 1;
            Some((idx, self.address_at(idx)))
        }
    }

    /// Scan one active-chain block for owned outputs. `spent_key_images` is the
    /// chain's spent-key-image set.
    pub fn scan_block(
        &self,
        block: &Block,
        spent_key_images: &HashSet<[u8; 32]>,
        out: &mut Vec<OwnedOutput>,
    ) {
        let height = block.header.height;
        for tx in &block.transactions {
            let txid = tx.txid();
            let coinbase = tx.is_coinbase();
            for (i, output) in tx.outputs.iter().enumerate() {
                for addr_idx in 0..self.next_index {
                    let (a, b) = self.secrets_at(addr_idx);
                    let addr = Address::from_secret(&a, &b);
                    let Ok(Some(rec)) = recover_output_with_spend(
                        &a,
                        &b,
                        &addr,
                        &tx.tx_pub_key,
                        i as u32,
                        &output.stealth_pub,
                        &output.enc_amount,
                        &output.commitment,
                    ) else {
                        continue;
                    };
                    let Some(spend_key) = rec.spend_key else {
                        continue;
                    };
                    let Ok(key_image) = compute_key_image(&spend_key, &output.stealth_pub) else {
                        continue;
                    };
                    let unlock_height = if coinbase {
                        height.saturating_add(COINBASE_MATURITY)
                    } else {
                        height
                    };
                    out.push(OwnedOutput {
                        outpoint: OutPoint {
                            txid,
                            index: i as u32,
                        },
                        address_index: addr_idx,
                        amount: rec.amount,
                        blinding: rec.blinding,
                        spend_key,
                        stealth_pub: output.stealth_pub,
                        commitment: output.commitment,
                        height,
                        coinbase,
                        unlock_height,
                        spent: spent_key_images.contains(&key_image),
                    });
                    break;
                }
            }
        }
    }

    pub fn scan_blocks(&self, blocks: &[Block], spent_key_images: &HashSet<[u8; 32]>) -> Vec<OwnedOutput> {
        let mut out = Vec::new();
        for block in blocks {
            self.scan_block(block, spent_key_images, &mut out);
        }
        out
    }

    pub fn balance_from_owned(&self, owned: &[OwnedOutput], next_height: u64) -> Balance {
        let mut bal = Balance::default();
        for o in owned {
            if o.spent {
                bal.spent = bal.spent.saturating_add(o.amount);
            } else {
                bal.total = bal.total.saturating_add(o.amount);
                if o.unlock_height <= next_height {
                    bal.available = bal.available.saturating_add(o.amount);
                } else {
                    bal.immature = bal.immature.saturating_add(o.amount);
                }
            }
        }
        bal
    }

    pub fn balance(&self, blocks: &[Block], spent_key_images: &HashSet<[u8; 32]>, next_height: u64) -> Balance {
        let owned = self.scan_blocks(blocks, spent_key_images);
        self.balance_from_owned(&owned, next_height)
    }

    /// Build a confidential transaction spending available wallet outputs.
    ///
    /// * Outputs are stealth keys with Pedersen commitments and range proofs.
    /// * The fee is hidden in `C_fee`; `fee_range_proof` proves
    ///   `C_fee - MIN_FEE*G` is in range, so `fee >= MIN_FEE` without revealing it.
    /// * Inputs are re-randomized commitments with `RING_SIZE` ring signatures.
    /// * Change (if non-zero) is sent to address index 0 and both outputs are
    ///   randomly ordered so the change position is not leaked.
    pub fn build_transaction(
        &self,
        blocks: &[Block],
        state: &ChainState,
        to: &Address,
        amount: u64,
        fee: Option<u64>,
        next_height: u64,
    ) -> Result<Transaction, CoreError> {
        to.validate()?;
        if amount == 0 {
            return Err(CoreError::Wallet("amount must be greater than zero".into()));
        }
        if self.next_index == 0 {
            return Err(CoreError::Wallet("wallet has no address; call getnewaddress first".into()));
        }
        let fee = fee.unwrap_or(MIN_FEE);
        if fee < MIN_FEE {
            return Err(CoreError::Wallet(format!(
                "fee {fee} is below minimum {MIN_FEE}"
            )));
        }
        let needed = amount
            .checked_add(fee)
            .ok_or_else(|| CoreError::Wallet("amount + fee overflow".into()))?;

        // Scan and select spendable owned outputs (largest first).
        let owned = self.scan_blocks(blocks, &state.key_images);
        let mut spendable: Vec<&OwnedOutput> = owned
            .iter()
            .filter(|o| o.spendable_at(next_height))
            .collect();
        spendable.sort_by(|a, b| b.amount.cmp(&a.amount));
        let mut selected: Vec<&OwnedOutput> = Vec::new();
        let mut total_in: u64 = 0;
        for o in spendable {
            selected.push(o);
            total_in = total_in
                .checked_add(o.amount)
                .ok_or_else(|| CoreError::Wallet("input sum overflow".into()))?;
            if total_in >= needed {
                break;
            }
            if selected.len() >= 16 {
                break;
            }
        }
        if total_in < needed {
            return Err(CoreError::Wallet(format!(
                "insufficient spendable balance at height {next_height}: have {} atomic, need {needed}",
                total_in
            )));
        }
        let change = total_in - needed;
        if change > 0 && (1 + 1) > MAX_TX_OUTPUTS {
            return Err(CoreError::Wallet("too many outputs".into()));
        }

        // Ephemeral transaction key R = rG.
        let r = random_scalar();
        let tx_pub_key = compress_point(&(r * generator_g()));

        // Logical outputs: recipient + optional change, randomly ordered so the
        // change output's index is not predictable from ordering.
        let change_addr = self.address_at(0);
        let mut specs: Vec<(Address, u64, bool)> = Vec::new();
        specs.push((to.clone(), amount, false));
        if change > 0 {
            specs.push((change_addr, change, true));
        }
        let mut rng = OsRng;
        if specs.len() == 2 && rng.gen_bool(0.5) {
            specs.swap(0, 1);
        }

        let mut outputs: Vec<TxOutput> = Vec::with_capacity(specs.len());
        let mut sum_out_blinds = Scalar::ZERO;
        let mut sum_out_points = curve25519_dalek::ristretto::RistrettoPoint::identity();
        for (i, (addr, value, _is_change)) in specs.iter().enumerate() {
            let derived = derive_output(addr, &r, i as u32, *value)?;
            let range_proof =
                BitDecompositionRangeProof::prove(*value, &derived.blinding, &derived.commitment)
                    .map_err(|e| CoreError::Wallet(format!("output range proof: {e}")))?;
            sum_out_blinds += derived.blinding;
            sum_out_points += derived.commitment.point()?;
            outputs.push(TxOutput {
                stealth_pub: derived.stealth_pub,
                commitment: derived.commitment,
                enc_amount: derived.enc_amount,
                range_proof,
            });
        }

        // Ring member candidates: every output on chain that is unlocked at the
        // inclusion height. Spent outputs remain valid decoys.
        let eligible: Vec<OutPoint> = state
            .outputs
            .values()
            .filter(|m| m.unlock_height <= next_height)
            .map(|m| m.outpoint.clone())
            .collect();
        if eligible.len() < kostacon_crypto::RING_SIZE {
            return Err(CoreError::Wallet(format!(
                "not enough unlocked outputs for a ring of {}: have {} (mine more blocks)",
                kostacon_crypto::RING_SIZE,
                eligible.len()
            )));
        }

        struct PendingInput<'a> {
            owned: &'a OwnedOutput,
            ring: Vec<OutPoint>,
            real_index: usize,
            key_image: [u8; 32],
            commitment: Commitment,
            blind_delta: Scalar,
        }

        let mut pending: Vec<PendingInput> = Vec::with_capacity(selected.len());
        let mut sum_in_points = curve25519_dalek::ristretto::RistrettoPoint::identity();
        let mut sum_in_blinds = Scalar::ZERO;
        let mut rng2 = OsRng;
        for owned_out in &selected {
            let y_prime = random_scalar();
            let delta = y_prime - owned_out.blinding;
            let c_in = Commitment::from_point(&(owned_out.commitment.point()? + delta * generator_h()));
            let key_image = compute_key_image(&owned_out.spend_key, &owned_out.stealth_pub)?;

            let mut ring: Vec<OutPoint> = Vec::with_capacity(kostacon_crypto::RING_SIZE);
            while ring.len() < kostacon_crypto::RING_SIZE - 1 {
                let pick = &eligible[rng2.gen_range(0..eligible.len())];
                if pick == &owned_out.outpoint || ring.contains(pick) {
                    continue;
                }
                ring.push(pick.clone());
            }
            let real_pos = rng2.gen_range(0..kostacon_crypto::RING_SIZE);
            ring.insert(real_pos, owned_out.outpoint.clone());
            debug_assert_eq!(ring.len(), kostacon_crypto::RING_SIZE);

            sum_in_points += c_in.point()?;
            sum_in_blinds += y_prime;
            pending.push(PendingInput {
                owned: owned_out,
                ring,
                real_index: real_pos,
                key_image,
                commitment: c_in,
                blind_delta: delta,
            });
        }

        // Residual blinding goes into the fee commitment. The group equation
        // sum(C_in) = sum(C_out) + C_fee holds by construction; verify here.
        let fee_blind = sum_in_blinds - sum_out_blinds;
        let fee_commitment = Commitment::commit(fee, &fee_blind)?;
        if sum_in_points != sum_out_points + fee_commitment.point()? {
            return Err(CoreError::Wallet(
                "internal balance construction error".into(),
            ));
        }

        // Skeleton transaction for sighash (signatures/proofs are excluded from it).
        let inputs: Vec<TxInput> = pending
            .iter()
            .map(|p| TxInput {
                ring: p.ring.clone(),
                key_image: p.key_image,
                commitment: p.commitment,
                signature: RingSignature {
                    c0: [0u8; 32],
                    s: Vec::new(),
                    t: Vec::new(),
                },
            })
            .collect();
        let mut tx = Transaction {
            version: TX_VERSION,
            coinbase_height: None,
            inputs: Vec::new(),
            outputs,
            fee_commitment: Some(fee_commitment),
            fee_range_proof: None,
            tx_pub_key,
            coinbase_proof: None,
        };
        tx.inputs = inputs;
        let sighash = tx.sighash();

        // Sign every input over the same transaction digest.
        for (j, p) in pending.iter().enumerate() {
            let mut pubs = Vec::with_capacity(kostacon_crypto::RING_SIZE);
            let mut comms = Vec::with_capacity(kostacon_crypto::RING_SIZE);
            for op in &p.ring {
                let meta = state.outputs.get(op).ok_or_else(|| {
                    CoreError::Wallet("ring member disappeared during signing".into())
                })?;
                pubs.push(meta.stealth_pub);
                comms.push(meta.commitment.to_bytes());
            }
            let sig = ring_sign(
                &sighash,
                &pubs,
                &comms,
                p.real_index,
                &p.owned.spend_key,
                &p.commitment,
                &p.blind_delta,
            )?;
            tx.inputs[j].signature = sig;
        }

        // Fee range proof over C_fee - MIN_FEE*G, proving fee >= MIN_FEE.
        let fee_offset = fee_commitment.sub_value(MIN_FEE)?;
        let fee_proof = BitDecompositionRangeProof::prove(fee - MIN_FEE, &fee_blind, &fee_offset)
            .map_err(|e| CoreError::Wallet(format!("fee range proof: {e}")))?;
        tx.fee_range_proof = Some(fee_proof);
        Ok(tx)
    }

    /// Build a coinbase paying the block subsidy to the wallet's latest address.
    pub fn build_coinbase_for_latest(&self, height: u64) -> Result<Transaction, CoreError> {
        let (_, addr) = self
            .latest_address()
            .ok_or_else(|| CoreError::Wallet("wallet has no address; call getnewaddress first".into()))?;
        build_coinbase(height, &addr, block_subsidy(height))
    }

    /// Return owned outputs with public metadata and derived key images.
    pub fn owned_views(&self, owned: &[OwnedOutput]) -> Vec<OwnedOutputView> {
        owned
            .iter()
            .map(|o| OwnedOutputView {
                txid: kostacon_crypto::hash::hex_encode(&o.outpoint.txid),
                output_index: o.outpoint.index,
                address_index: o.address_index,
                amount: o.amount,
                height: o.height,
                coinbase: o.coinbase,
                unlock_height: o.unlock_height,
                spent: o.spent,
                key_image: o.key_image().ok().map(|k| kostacon_crypto::hash::hex_encode(&k)),
            })
            .collect()
    }
}

use curve25519_dalek::traits::Identity;

#[cfg(test)]
mod tests {
    use super::*;
    use kostacon_core::mempool::Mempool;
    use kostacon_core::params::RING_SIZE;
    use kostacon_core::types::BlockHeader;
    use kostacon_core::validation::validate_regular_transaction;

    fn make_chain(wallet: &Wallet, blocks: u64) -> (Vec<Block>, ChainState) {
        let addr = wallet.address_at(0);
        let mut blocks_vec = Vec::new();
        let mut prev = [0u8; 32];
        for h in 0..blocks {
            let tx = build_coinbase(h, &addr, block_subsidy(h)).unwrap();
            let header = Block::header_with_root(h, prev, 1_767_225_600 + h * 2, 4, vec![tx.clone()]);
            let block = Block {
                header,
                transactions: vec![tx],
            };
            prev = block.hash();
            blocks_vec.push(block);
        }
        let state = ChainState::from_blocks(&blocks_vec);
        (blocks_vec, state)
    }

    #[test]
    fn deterministic_addresses_and_wallet_file_roundtrip() {
        let seed = [7u8; 32];
        let mut w = Wallet::from_seed(seed);
        let a0 = w.allocate_address();
        let a1 = w.allocate_address();
        assert_eq!(a0.0, 0);
        assert_eq!(a1.0, 1);
        assert_eq!(a0.1, Wallet::from_seed(seed).address_at(0));
        assert_ne!(a0.1, a1.1);

        let mut path = std::env::temp_dir();
        path.push(format!("kostacon_wallet_test_{}.json", std::process::id()));
        w.save(&path).unwrap();
        let loaded = Wallet::load(&path).unwrap();
        let _ = std::fs::remove_file(&path);
        assert_eq!(loaded.next_index(), 2);
        assert_eq!(loaded.address_at(1), a1.1);
    }

    #[test]
    fn scan_balance_and_private_transaction_validate() {
        let mut alice = Wallet::from_seed([1u8; 32]);
        let mut bob = Wallet::from_seed([2u8; 32]);
        alice.allocate_address();
        let (bob_idx, bob_addr) = bob.allocate_address();
        assert_eq!(bob_idx, 0);

        // Heights 0..=8: 9 coinbases. At next_height=9, coinbases 0..=4 are
        // unlocked (unlock heights 5..=9), giving 5 unlocked ring candidates.
        let (blocks, state) = make_chain(&alice, 9);
        let next_height = 9;
        let owned = alice.scan_blocks(&blocks, &state.key_images);
        assert_eq!(owned.len(), 9);
        let bal = alice.balance_from_owned(&owned, next_height);
        assert_eq!(bal.available, 5 * block_subsidy(0));
        assert_eq!(bal.immature, 4 * block_subsidy(0));

        let tx = alice
            .build_transaction(&blocks, &state, &bob_addr, 10_0000_0000, None, next_height)
            .unwrap();
        assert!(tx.inputs.len() >= 1);
        assert_eq!(tx.inputs[0].ring.len(), RING_SIZE);
        assert!(tx.outputs.len() >= 1 && tx.outputs.len() <= 2);
        validate_regular_transaction(
            &tx,
            &state,
            &HashSet::new(),
            &HashSet::new(),
            next_height,
        )
        .unwrap();

        // Bob recognizes exactly one output and decrypts the amount.
        let bob_owned = bob.scan_blocks(
            &[Block {
                header: BlockHeader {
                    version: 1,
                    height: next_height,
                    prev_hash: blocks.last().unwrap().hash(),
                    merkle_root: [0u8; 32],
                    timestamp: 1_767_225_600 + next_height * 2,
                    difficulty_bits: 4,
                    nonce: 0,
                },
                transactions: vec![tx.clone()],
            }],
            &HashSet::new(),
        );
        assert_eq!(bob_owned.len(), 1);
        assert_eq!(bob_owned[0].amount, 10_0000_0000);
        assert_eq!(bob_owned[0].address_index, 0);
    }

    #[test]
    fn double_spend_in_mempool_and_tampered_amount_are_rejected() {
        let mut alice = Wallet::from_seed([3u8; 32]);
        alice.allocate_address();
        let bob = Wallet::from_seed([4u8; 32]);
        let bob_addr = bob.address_at(0);
        let (blocks, state) = make_chain(&alice, 9);
        let next_height = 9;

        let tx1 = alice
            .build_transaction(&blocks, &state, &bob_addr, 20_0000_0000, None, next_height)
            .unwrap();
        let tx2 = alice
            .build_transaction(&blocks, &state, &bob_addr, 15_0000_0000, None, next_height)
            .unwrap();

        // Tampering with an encrypted amount invalidates the signature.
        let mut bad = tx1.clone();
        bad.outputs[0].enc_amount[0] ^= 1;
        assert!(validate_regular_transaction(&bad, &state, &HashSet::new(), &HashSet::new(), next_height).is_err());

        // Both transactions individually valid, but they conflict on key image.
        let mut pool = Mempool::new();
        pool.add(tx1.clone(), &state, next_height).unwrap();
        let err = pool.add(tx2.clone(), &state, next_height).unwrap_err();
        assert!(err.to_string().contains("double spend"));
    }
}
