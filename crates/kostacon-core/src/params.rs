//! Consensus and economic parameters for KoStacon v0.2.0.
//!
//! Amounts are atomic units with 8 decimals: 1 KST = 100_000_000 atomic units.

/// Version of the transaction format (v0.2.0: CLSAG, Bulletproofs, fee tiers).
pub const TX_VERSION: u8 = 2;
/// Version of the block header format (v0.2.0 binds header hashing domain /v2).
pub const BLOCK_VERSION: u32 = 2;
/// Human-readable protocol version reported by RPC/diagnostics.
pub const PROTOCOL_VERSION: &str = "0.2.0";

/// Number of confirmations before a coinbase output can be spent.
pub const COINBASE_MATURITY: u64 = 5;

/// Default ring size (8: one real output + seven decoys). Consensus accepts
/// any size in `MIN_RING_SIZE..=MAX_RING_SIZE`, so wallets/nodes can configure
/// larger rings without a hard fork.
pub use kostacon_crypto::{DEFAULT_RING_SIZE as RING_SIZE, MAX_RING_SIZE, MIN_RING_SIZE};

pub const MAX_TX_INPUTS: usize = 16;
pub const MAX_TX_OUTPUTS: usize = 16;
pub const MAX_BLOCK_TXS: usize = 256;

/// 50 KST block reward at launch.
pub const INITIAL_SUBSIDY: u64 = 50 * 100_000_000;
/// Reward halves every 100_000 blocks, eventually reaching zero.
pub const HALVING_INTERVAL: u64 = 100_000;

/// Minimum (and default) hidden fee. Fees are burned.
pub const MIN_FEE: u64 = 1_000_000;

/// Fee tiers for mempool prioritization. Tier `t` carries a Bulletproof range
/// proof on `C_fee - MIN_FEE*multiplier[t]*H`, proving `fee >= threshold`
/// without revealing the exact fee. Tier 0 (the default) is the base fee.
pub const FEE_TIER_MULTIPLIERS: [u64; 5] = [1, 2, 5, 10, 100];
pub const MAX_FEE_TIER: u8 = (FEE_TIER_MULTIPLIERS.len() - 1) as u8;

/// Initial PoW difficulty in leading zero bits of SHA-256(header).
pub const INITIAL_DIFFICULTY_BITS: u32 = 12;
pub const MIN_DIFFICULTY_BITS: u32 = 4;
pub const MAX_DIFFICULTY_BITS: u32 = 32;
pub const TARGET_BLOCK_TIME_SECS: u64 = 2;
/// Number of recent blocks in the LWMA difficulty window.
pub const LWMA_WINDOW: usize = 20;
/// Solvetimes are clamped to [1, 6 * target] seconds in LWMA.
pub const LWMA_MAX_SOLVETIME_FACTOR: u64 = 6;
/// Kept for source compatibility with v0.1.0 tooling; LWMA adjusts every block.
pub const DIFFICULTY_ADJUSTMENT_INTERVAL: u64 = 1;

/// Maximum timestamp ahead of local wall clock accepted for a new tip.
pub const MAX_FUTURE_DRIFT_SECS: u64 = 120;

/// A reorg that would replace more than this many blocks from the old active
/// tip halts the node instead of switching automatically.
pub const FINALITY_DEPTH: u64 = 12;

/// P2P wire protocol version (v0.2.0: headers-first + Dandelion++).
pub const P2P_PROTOCOL_VERSION: u32 = 2;

/// Timestamp of the embedded genesis block (2026-01-01T00:00:00Z).
pub const GENESIS_TIMESTAMP: u64 = 1_767_225_600;

/// Block subsidy at `height`. With the parameters above total supply is bounded
/// by `INITIAL_SUBSIDY * HALVING_INTERVAL * 2 = 10_000_000 KST`.
pub fn block_subsidy(height: u64) -> u64 {
    let halvings = height / HALVING_INTERVAL;
    if halvings >= 64 {
        0
    } else {
        INITIAL_SUBSIDY >> halvings
    }
}

/// Minimum fee threshold for a fee tier, or `None` for an invalid tier.
pub fn fee_tier_threshold(tier: u8) -> Option<u64> {
    if tier > MAX_FEE_TIER {
        return None;
    }
    MIN_FEE.checked_mul(FEE_TIER_MULTIPLIERS[tier as usize])
}

/// Highest tier whose threshold is covered by `fee`.
pub fn fee_tier_for_fee(fee: u64) -> u8 {
    let mut best = 0u8;
    for (i, mult) in FEE_TIER_MULTIPLIERS.iter().enumerate() {
        match MIN_FEE.checked_mul(*mult) {
            Some(th) if fee >= th => best = i as u8,
            _ => break,
        }
    }
    best
}
