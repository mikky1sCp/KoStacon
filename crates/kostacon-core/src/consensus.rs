//! Pluggable consensus engine.
//!
//! v0.2.0 ships [`Sha256Pow`] (feature `pow`, default): SHA-256 over the
//! header domain `/v2` with a leading-zero-bits target and a Zawy-style LWMA
//! difficulty adjustment over the last [`LWMA_WINDOW`] blocks (every block).
//!
//! The [`ConsensusEngine`] trait is the extension point for Pearl-style
//! Proof-of-Useful-Work. `MatMulPoUW` can be swapped in through
//! `NodeService::open` without touching storage, P2P, wallet or RPC code: it
//! only has to implement `name`, `initial_difficulty_bits`,
//! `expected_difficulty_bits`, `block_work`, `verify_pow` and `mine`.
//!
//! Cargo feature `pouw` (not default) compiles the PoUW engine placeholder
//! [`PouwEngine`]. It deliberately refuses to mine or verify with an explicit
//! "not implemented in v0.2.0" consensus error: no matmul PoUW is implemented.

use crate::encode::header_hash;
use crate::error::CoreError;
use crate::params::{
    INITIAL_DIFFICULTY_BITS, LWMA_MAX_SOLVETIME_FACTOR, LWMA_WINDOW, MAX_DIFFICULTY_BITS,
    MIN_DIFFICULTY_BITS, TARGET_BLOCK_TIME_SECS,
};
use crate::types::{BlockHeader, Hash32};

pub trait ConsensusEngine: Send + Sync {
    /// Short identifier for logs/RPC (e.g. `"sha256-pow-v2-lwma"`).
    fn name(&self) -> &'static str;

    /// Optional capability check. Engines that are only placeholders (such as
    /// the feature-gated `pouw` engine in v0.2.0) return an explicit error here
    /// instead of failing later with a generic "proof of work invalid".
    fn check_supported(&self) -> Result<(), CoreError> {
        Ok(())
    }

    fn initial_difficulty_bits(&self) -> u32;

    /// Expected difficulty for the child of `parent_chain` (genesis..=parent).
    fn expected_difficulty_bits(&self, parent_chain: &[BlockHeader]) -> u32;

    /// Relative work contributed by a block with `difficulty_bits`.
    fn block_work(&self, difficulty_bits: u32) -> u128;

    /// Check only the proof-of-work predicate for a header.
    fn verify_pow(&self, header: &BlockHeader) -> bool;

    /// Find a nonce satisfying `verify_pow`; updates `header.nonce`.
    fn mine(&self, header: &mut BlockHeader) -> Result<(), CoreError>;
}

/// Check that the first `bits` bits of `hash` (big-endian) are zero.
pub fn hash_meets_bits(hash: &Hash32, bits: u32) -> bool {
    if bits > 256 {
        return false;
    }
    let full_bytes = (bits / 8) as usize;
    if hash[..full_bytes].iter().any(|b| *b != 0) {
        return false;
    }
    let rem = bits % 8;
    if rem != 0 {
        let mask = 0xFFu8 << (8 - rem);
        if hash[full_bytes] & mask != 0 {
            return false;
        }
    }
    true
}

/// Zawy LWMA retarget: `next_D = T * (Σ w_i * D_i / st_i) / Σ w_i` with
/// `w_i = i` and solve times clamped to `[1, 6*T]` seconds. `D_i = 2^bits` is
/// the expected number of hashes per block at that difficulty, so
/// `D_i / st_i` estimates the hashrate and `T * hashrate` is the next target.
/// With steady solve times `st_i = T` the difficulty is unchanged.
pub fn lwma_next_bits(parent_chain: &[BlockHeader]) -> u32 {
    let n = parent_chain.len();
    if n < 2 {
        return INITIAL_DIFFICULTY_BITS;
    }
    let l = (n - 1).min(LWMA_WINDOW);
    let target = TARGET_BLOCK_TIME_SECS as f64;
    let max_st = (TARGET_BLOCK_TIME_SECS * LWMA_MAX_SOLVETIME_FACTOR) as f64;
    let mut weighted_hashrate = 0.0f64;
    let mut weight_sum = 0.0f64;
    for i in 1..=l {
        let cur = &parent_chain[n - i];
        let prev = &parent_chain[n - i - 1];
        let st = cur.timestamp.saturating_sub(prev.timestamp) as f64;
        let st = st.clamp(1.0, max_st);
        // D = 2^bits, computed via powi to avoid huge integers.
        let d = 2.0f64.powi(cur.difficulty_bits.min(127) as i32);
        let w = i as f64;
        weighted_hashrate += w * d / st;
        weight_sum += w;
    }
    if !weighted_hashrate.is_finite() || weight_sum <= 0.0 {
        return parent_chain
            .last()
            .map(|h| h.difficulty_bits)
            .unwrap_or(INITIAL_DIFFICULTY_BITS);
    }
    let next_d = target * weighted_hashrate / weight_sum;
    if next_d <= 0.0 || !next_d.is_finite() {
        return MIN_DIFFICULTY_BITS;
    }
    let bits = next_d.log2().ceil();
    if bits <= MIN_DIFFICULTY_BITS as f64 {
        MIN_DIFFICULTY_BITS
    } else if bits >= MAX_DIFFICULTY_BITS as f64 {
        MAX_DIFFICULTY_BITS
    } else {
        bits as u32
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Sha256Pow;

impl Sha256Pow {
    pub const NAME: &'static str = "sha256-pow-v2-lwma";
}

impl ConsensusEngine for Sha256Pow {
    fn name(&self) -> &'static str {
        Self::NAME
    }

    fn initial_difficulty_bits(&self) -> u32 {
        INITIAL_DIFFICULTY_BITS
    }

    fn expected_difficulty_bits(&self, parent_chain: &[BlockHeader]) -> u32 {
        lwma_next_bits(parent_chain)
    }

    fn block_work(&self, difficulty_bits: u32) -> u128 {
        1u128 << difficulty_bits.min(127)
    }

    fn verify_pow(&self, header: &BlockHeader) -> bool {
        hash_meets_bits(&header_hash(header), header.difficulty_bits)
    }

    fn mine(&self, header: &mut BlockHeader) -> Result<(), CoreError> {
        let mut nonce = 0u64;
        loop {
            header.nonce = nonce;
            if self.verify_pow(header) {
                return Ok(());
            }
            nonce = nonce
                .checked_add(1)
                .ok_or_else(|| CoreError::Consensus("nonce space exhausted".into()))?;
        }
    }
}

/// Explicit error returned by the feature-gated PoUW placeholder.
pub const POUW_NOT_IMPLEMENTED: &str =
    "proof-of-useful-work (matmul PoUW) is not implemented in v0.2.0; use the default `pow` feature";

/// Feature `pouw` placeholder engine. The consensus interface is fully wired
/// (so a future MatMulPoUW can drop in), but every consensus operation returns
/// an explicit "not implemented in v0.2.0" error instead of pretending to work.
#[cfg(feature = "pouw")]
#[derive(Clone, Copy, Debug, Default)]
pub struct PouwEngine;

#[cfg(feature = "pouw")]
impl PouwEngine {
    pub const NAME: &'static str = "pouw-matmul-placeholder-v0.2.0";
}

#[cfg(feature = "pouw")]
impl ConsensusEngine for PouwEngine {
    fn name(&self) -> &'static str {
        Self::NAME
    }

    fn check_supported(&self) -> Result<(), CoreError> {
        Err(CoreError::Consensus(POUW_NOT_IMPLEMENTED.into()))
    }

    fn initial_difficulty_bits(&self) -> u32 {
        INITIAL_DIFFICULTY_BITS
    }

    fn expected_difficulty_bits(&self, _parent_chain: &[BlockHeader]) -> u32 {
        INITIAL_DIFFICULTY_BITS
    }

    fn block_work(&self, difficulty_bits: u32) -> u128 {
        1u128 << difficulty_bits.min(127)
    }

    fn verify_pow(&self, _header: &BlockHeader) -> bool {
        false
    }

    fn mine(&self, _header: &mut BlockHeader) -> Result<(), CoreError> {
        Err(CoreError::Consensus(POUW_NOT_IMPLEMENTED.into()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::Hash32;

    fn header(height: u64, ts: u64, bits: u32) -> BlockHeader {
        BlockHeader {
            version: crate::params::BLOCK_VERSION,
            height,
            prev_hash: [0u8; 32],
            merkle_root: [0u8; 32],
            timestamp: ts,
            difficulty_bits: bits,
            nonce: 0,
        }
    }

    #[test]
    fn leading_zero_predicate() {
        let mut h = [0u8; 32];
        h[31] = 1;
        assert!(hash_meets_bits(&h, 255));
        assert!(!hash_meets_bits(&h, 256));
        let mut h2 = [0u8; 32];
        h2[0] = 0x0f;
        h2[1] = 0xff;
        assert!(hash_meets_bits(&h2, 4));
        assert!(!hash_meets_bits(&h2, 5));
        assert!(!hash_meets_bits(&[0xffu8; 32], 1));
        assert!(hash_meets_bits(&[0u8; 32], 256));
        let _: Hash32 = h;
    }

    #[test]
    fn lwma_rises_on_fast_blocks_and_falls_on_slow_blocks() {
        let engine = Sha256Pow;
        // Fast blocks: 1 second each versus 2 second target, stable difficulty.
        let mut fast: Vec<BlockHeader> = Vec::new();
        for h in 0..12u64 {
            fast.push(header(h, 1_767_225_600 + h, 12));
        }
        let next_fast = engine.expected_difficulty_bits(&fast);
        assert!(
            next_fast > 12,
            "fast blocks should raise difficulty, got {next_fast}"
        );

        // Slow blocks: 20 seconds each. Use a low difficulty to show a drop.
        let mut slow: Vec<BlockHeader> = Vec::new();
        for h in 0..12u64 {
            slow.push(header(h, 1_767_225_600 + h * 20, 16));
        }
        let next_slow = engine.expected_difficulty_bits(&slow);
        assert!(
            next_slow < 16,
            "slow blocks should lower difficulty, got {next_slow}"
        );
        assert!(next_slow >= MIN_DIFFICULTY_BITS);
        assert!(next_fast <= MAX_DIFFICULTY_BITS);

        // Clamped at the floor.
        let mut very_slow: Vec<BlockHeader> = Vec::new();
        for h in 0..12u64 {
            very_slow.push(header(h, 1_767_225_600 + h * 120, MIN_DIFFICULTY_BITS));
        }
        assert_eq!(
            engine.expected_difficulty_bits(&very_slow),
            MIN_DIFFICULTY_BITS
        );

        // Genesis-only chain returns the initial difficulty.
        assert_eq!(
            engine.expected_difficulty_bits(&fast[..1]),
            INITIAL_DIFFICULTY_BITS
        );
    }

    #[test]
    fn mines_a_header_below_target() {
        let engine = Sha256Pow;
        let mut h = header(1, 1_767_225_601, 8);
        h.prev_hash = [1u8; 32];
        h.merkle_root = [2u8; 32];
        engine.mine(&mut h).unwrap();
        assert!(engine.verify_pow(&h));
    }

    #[test]
    fn nonce_search_equal_across_work_units() {
        let engine = Sha256Pow;
        assert_eq!(engine.block_work(0), 1);
        assert_eq!(engine.block_work(12), 4096);
        assert_eq!(engine.block_work(200), 1u128 << 127);
    }
}
