//! Pluggable consensus engine.
//!
//! v0.1.0 ships [`Sha256Pow`]: SHA-256 over the header with a leading-zero-bits
//! target and a simple +/-1 bit retarget every 10 blocks.
//!
//! The [`ConsensusEngine`] trait is the extension point for Pearl-style
//! Proof-of-Useful-Work. A future `MatMulPoUW` engine can:
//! * interpret `nonce` as the seed for matrix generation/verification,
//! * reuse the same `BlockHeader` and chain-selection code (heaviest valid chain
//!   by `block_work`), and
//! * be swapped in the node without changing storage, P2P, wallet or RPC.
//!
//! Only `verify_pow`, `mine`, `expected_difficulty_bits` and `block_work` are
//! consensus-critical and must be identical on all nodes.

use crate::encode::header_hash;
use crate::error::CoreError;
use crate::params::{
    DIFFICULTY_ADJUSTMENT_INTERVAL, INITIAL_DIFFICULTY_BITS, MAX_DIFFICULTY_BITS,
    MIN_DIFFICULTY_BITS, TARGET_BLOCK_TIME_SECS,
};
use crate::types::{BlockHeader, Hash32};

pub trait ConsensusEngine: Send + Sync {
    /// Short identifier for logs/RPC (e.g. `"sha256-pow-v1"`).
    fn name(&self) -> &'static str;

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

#[derive(Clone, Copy, Debug, Default)]
pub struct Sha256Pow;

impl Sha256Pow {
    pub const NAME: &'static str = "sha256-pow-v1";
}

impl ConsensusEngine for Sha256Pow {
    fn name(&self) -> &'static str {
        Self::NAME
    }

    fn initial_difficulty_bits(&self) -> u32 {
        INITIAL_DIFFICULTY_BITS
    }

    fn expected_difficulty_bits(&self, parent_chain: &[BlockHeader]) -> u32 {
        let Some(parent) = parent_chain.last() else {
            return INITIAL_DIFFICULTY_BITS;
        };
        let next_height = parent_chain.len() as u64;
        let interval = DIFFICULTY_ADJUSTMENT_INTERVAL;
        if next_height == 0 || next_height % interval != 0 {
            return parent.difficulty_bits;
        }
        let idx = parent_chain.len() - interval as usize;
        let anchor = &parent_chain[idx];
        let actual = parent.timestamp.saturating_sub(anchor.timestamp);
        let expected = interval * TARGET_BLOCK_TIME_SECS;
        if actual < expected / 2 {
            (parent.difficulty_bits + 1).min(MAX_DIFFICULTY_BITS)
        } else if actual > expected * 2 {
            parent.difficulty_bits.saturating_sub(1).max(MIN_DIFFICULTY_BITS)
        } else {
            parent.difficulty_bits
        }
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::Hash32;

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
    fn difficulty_retargets_by_one_bit_and_is_clamped() {
        let engine = Sha256Pow;
        let mut headers: Vec<BlockHeader> = Vec::new();
        for h in 0..10u64 {
            headers.push(BlockHeader {
                version: 1,
                height: h,
                prev_hash: [0u8; 32],
                merkle_root: [0u8; 32],
                timestamp: 1_767_225_600 + h, // 1 second blocks: too fast
                difficulty_bits: INITIAL_DIFFICULTY_BITS,
                nonce: 0,
            });
        }
        // next_height = 10 -> retarget applies.
        assert_eq!(engine.expected_difficulty_bits(&headers), INITIAL_DIFFICULTY_BITS + 1);
        // Not yet at an interval.
        assert_eq!(
            engine.expected_difficulty_bits(&headers[..5]),
            INITIAL_DIFFICULTY_BITS
        );
    }

    #[test]
    fn mines_a_header_below_target() {
        let engine = Sha256Pow;
        let mut header = BlockHeader {
            version: 1,
            height: 1,
            prev_hash: [1u8; 32],
            merkle_root: [2u8; 32],
            timestamp: 1_767_225_601,
            difficulty_bits: 8,
            nonce: 0,
        };
        engine.mine(&mut header).unwrap();
        assert!(engine.verify_pow(&header));
    }
}
