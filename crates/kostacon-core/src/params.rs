//! Consensus and economic parameters for KoStacon v0.3.0.
//!
//! Amounts are atomic units with 8 decimals: 1 KST = 100_000_000 atomic units.
//!
//! v0.3.0 bumps every chain-visible version so v0.2.0 artifacts are
//! rejected explicitly instead of being reinterpreted:
//! * transaction format v3 (hash domains `/v3`),
//! * block header v3 (adds `pouw_root`, hash domain `/v3`),
//! * protocol 0.3.0, P2P wire protocol 3,
//! * coinbase maturity raised from 5 to 10 blocks (also the minimum decoy age),
//! * new embedded genesis (the v0.2.0 genesis is intentionally incompatible).

/// Version of the transaction format (v0.3.0).
pub const TX_VERSION: u8 = 3;
/// Version of the block header format (v0.3.0 binds header hashing domain /v3
/// and carries the PoUW result commitment `pouw_root`).
pub const BLOCK_VERSION: u32 = 3;
/// Human-readable protocol version reported by RPC/diagnostics.
/// v0.7.0 is an audit-and-stabilization release: wire, transaction and block
/// encodings stay at their v0.3.0 values (`TX_VERSION = 3`, `BLOCK_VERSION = 3`,
/// `P2P_PROTOCOL_VERSION = 3`), storage remains schema 4 and RPC API remains v4
/// (accepting v3). Only the human-readable protocol identity advances.
pub const PROTOCOL_VERSION: &str = "0.7.0";

/// Number of confirmations before a coinbase output can be spent.
/// v0.3.0 raises this from 5 to 10 and reuses the value as the minimum age of
/// any decoy used in a ring signature.
pub const COINBASE_MATURITY: u64 = 10;

/// Default ring size (16: one real output + fifteen decoys). Consensus accepts
/// any size in `MIN_RING_SIZE..=MAX_RING_SIZE` (8..=32), so wallets can
/// configure 8, 16 or 32 without a hard fork.
pub use kostacon_crypto::{
    DEFAULT_RING_SIZE as RING_SIZE, MAX_RING_SIZE, MIN_RING_SIZE, SUPPORTED_RING_SIZES,
};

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

// ---------------------------------------------------------------------------
// Decoy selection (gamma distribution, Monero-style)
// ---------------------------------------------------------------------------

/// Shape `k` of the gamma distribution used for decoy selection.
/// `k = 19.28` with mean gap `theta = 1.0` block gives a distribution whose
/// mode is at about 18 blocks; combined with [`DECOY_MIN_AGE_BLOCKS`] it
/// strongly favours recent, already-unlocked outputs while keeping a long tail
/// of older outputs.
pub const DECOY_GAMMA_K: f64 = 19.28;
/// Scale `theta` (mean gap in blocks) of the decoy gamma distribution.
pub const DECOY_GAMMA_THETA: f64 = 1.0;
/// Minimum age (in blocks) of an output before it may be selected as a decoy.
/// Equal to [`COINBASE_MATURITY`]; consensus validation enforces the same
/// bound through `OutputMeta::unlock_height` for coinbase outputs.
pub const DECOY_MIN_AGE_BLOCKS: u64 = COINBASE_MATURITY;
/// Deterministic cap on the gamma sampler (in gaps) so a pathological RNG draw
/// can never push a decoy past the tip.
pub const DECOY_GAMMA_MAX_GAP: u64 = 1_000_000;

// ---------------------------------------------------------------------------
// Temporal decoy window (v0.6.0, wallet policy; consensus only requires that
// ring members exist and are unlocked)
// ---------------------------------------------------------------------------

/// Maximum decoy age as a fraction of the chain height: `numerator/denominator`
/// of `next_height`. At height 1_000_000 this is 100_000 blocks. The wallet
/// never picks a decoy older than `max(DECOY_MIN_AGE_BLOCKS, height * 1/10)`.
pub const DECOY_MAX_AGE_FRACTION_NUM: u64 = 1;
pub const DECOY_MAX_AGE_FRACTION_DEN: u64 = 10;
/// Minimum half-width (blocks) of the randomized temporal window around the
/// calibrated mode; the actual window is jittered uniformly in
/// `[1, 1 + DECOY_WINDOW_JITTER_BLOCKS]` per transaction so an observer cannot
/// assume a fixed cutoff.
pub const DECOY_WINDOW_JITTER_BLOCKS: u64 = 32;
/// Minimum number of outputs required to calibrate the decoy gamma parameters
/// from the on-chain age histogram. Below this the static defaults are used.
pub const DECOY_CALIBRATION_MIN_OUTPUTS: usize = 256;
/// Gamma shape bounds accepted from calibration (guards against a degenerate
/// chain distribution producing k < 1 or an unbounded shape).
pub const DECOY_GAMMA_K_MIN: f64 = 1.5;
pub const DECOY_GAMMA_K_MAX: f64 = 64.0;

// ---------------------------------------------------------------------------
// Proof of Work (SHA-256)
// ---------------------------------------------------------------------------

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

// ---------------------------------------------------------------------------
// Proof of Useful Work (matmul PoUW, Pearl-like)
// ---------------------------------------------------------------------------

/// Side length of the square matrices multiplied per PoUW evaluation.
/// Testnet/dev parameter: 32x32 over GF(2^31-1) = 32^3 = 32,768 modular
/// multiply-adds per attempt. Production parameters and a comparison with
/// Pearl's NTT-based matmul are documented in `docs/SPEC.md`.
pub const POUW_MATRIX_DIM: usize = 32;
/// Field modulus: the Mersenne prime 2^31 - 1.
pub const POUW_MODULUS: u32 = 0x7FFF_FFFF;
/// Initial PoUW difficulty (leading zero bits of the Blake3 target hash).
pub const POUW_INITIAL_DIFFICULTY_BITS: u32 = 8;
pub const POUW_MIN_DIFFICULTY_BITS: u32 = 4;
pub const POUW_MAX_DIFFICULTY_BITS: u32 = 24;
/// Target block time for the PoUW chain (matmul work is expensive compared to
/// a single SHA-256 hash, so blocks are spaced further apart).
pub const POUW_TARGET_BLOCK_TIME_SECS: u64 = 10;
/// Number of recent blocks in the cost-aware PoUW LWMA window.
pub const POUW_LWMA_WINDOW: usize = 10;

/// Maximum timestamp ahead of local wall clock accepted for a new tip.
pub const MAX_FUTURE_DRIFT_SECS: u64 = 120;

/// A reorg that would replace more than this many blocks from the old active
/// tip halts the node instead of switching automatically.
pub const FINALITY_DEPTH: u64 = 12;

/// P2P wire protocol version (v0.3.0: TxProof/SPV messages, epoch Dandelion++).
pub const P2P_PROTOCOL_VERSION: u32 = 3;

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
