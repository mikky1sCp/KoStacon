//! Consensus and economic parameters for KoStacon v0.1.0.
//!
//! Amounts are atomic units with 8 decimals: 1 KST = 100_000_000 atomic units.

/// Version of the transaction format.
pub const TX_VERSION: u8 = 1;
/// Version of the block header format.
pub const BLOCK_VERSION: u32 = 1;

/// Number of confirmations before a coinbase output can be spent.
pub const COINBASE_MATURITY: u64 = 5;

/// Fixed ring size in v0.1.0: one real output + three decoys.
pub use kostacon_crypto::RING_SIZE;

pub const MAX_TX_INPUTS: usize = 16;
pub const MAX_TX_OUTPUTS: usize = 16;
pub const MAX_BLOCK_TXS: usize = 256;

/// 50 KST block reward at launch.
pub const INITIAL_SUBSIDY: u64 = 50 * 100_000_000;
/// Reward halves every 100_000 blocks, eventually reaching zero.
pub const HALVING_INTERVAL: u64 = 100_000;

/// Minimum (and default) hidden fee. Fees are burned in v0.1.0 (see README).
pub const MIN_FEE: u64 = 1_000_000;

/// Initial PoW difficulty in leading zero bits of SHA-256(header).
pub const INITIAL_DIFFICULTY_BITS: u32 = 12;
pub const MIN_DIFFICULTY_BITS: u32 = 4;
pub const MAX_DIFFICULTY_BITS: u32 = 32;
pub const TARGET_BLOCK_TIME_SECS: u64 = 2;
/// Difficulty is retargeted every 10 blocks (clamped to +/-1 bit).
pub const DIFFICULTY_ADJUSTMENT_INTERVAL: u64 = 10;

/// Maximum timestamp ahead of local wall clock accepted for a new tip.
pub const MAX_FUTURE_DRIFT_SECS: u64 = 120;

/// P2P wire protocol version.
pub const P2P_PROTOCOL_VERSION: u32 = 1;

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
