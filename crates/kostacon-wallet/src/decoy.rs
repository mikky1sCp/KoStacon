//! Wallet-driven, gamma-calibrated decoy selection for ring signatures (v0.6.0).
//!
//! ## Distribution
//! For a transaction included at `next_height`, the wallet's
//! [`DecoyPolicy`] gives an output of age `age = next_height - height` the
//! gamma density
//!
//! ```text
//! f(age) = Gamma-PDF(age; k, theta) = age^(k-1) e^(-age/theta) / (Gamma(k) theta^k)
//! ```
//!
//! with `k = 19.28, theta = 1.0` until enough on-chain outputs exist to
//! calibrate by method of moments (at least 256 outputs). `DecoyPolicy::select`
//! draws an **age** with probability proportional to `f(age)` over the ages
//! that are present in the eligible set, then chooses a uniformly random
//! output inside that age bucket (without replacement). This is the
//! "sample an age, then an output at that age" construction: the resulting age
//! law is the calibrated gamma, not the gamma multiplied by the chain's supply
//! at each age. The older v0.5.0 helper [`select_decoys`] (per-output gamma
//! weighting) is retained only for compatibility and is not used by
//! [`crate::Wallet::build_transaction`].
//!
//! Outputs younger than [`DECOY_MIN_AGE_BLOCKS`] (10 blocks) are never
//! eligible. The v0.6.0 temporal window additionally caps ages at
//! `max(10, next_height/10)` plus per-input jitter in `0..=32`; if that
//! window cannot supply a full ring on a small chain the wallet falls back to
//! the same calibrated policy without the cap. Consensus does not enforce the
//! cap: the node only validates that each ring member exists, is mature and
//! unique (wallet-driven decoy selection).
//!
//! ## Security properties (see `docs/INVARIANTS.md`)
//! * **INV-DECOY-1**: no selected decoy is older than `next_height` and every
//!   selected decoy has `age >= DECOY_MIN_AGE_BLOCKS`.
//! * **INV-DECOY-2**: decoys are unique within a ring and never equal any real
//!   input of the transaction (`exclude` set = all real inputs).
//! * **INV-DECOY-3**: selection is without replacement, so a real input can
//!   never be "shadowed" by a duplicate decoy slot.
//! * **INV-DECOY-4**: the sampler uses the caller-provided CSPRNG (`OsRng` in
//!   production, deterministic PRNGs in tests).

use kostacon_core::params::{
    DECOY_GAMMA_K, DECOY_GAMMA_MAX_GAP, DECOY_GAMMA_THETA, DECOY_MIN_AGE_BLOCKS,
};
use kostacon_core::types::OutPoint;
use rand::{Rng, RngCore, SeedableRng};
use std::collections::HashSet;

/// One output that may be chosen as a decoy.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DecoyCandidate {
    pub outpoint: OutPoint,
    pub height: u64,
}

/// Lanczos approximation of `ln(Gamma(x))` for `x > 0` (g = 7, n = 9).
pub fn ln_gamma(x: f64) -> f64 {
    const COEFFS: [f64; 9] = [
        0.999_999_999_999_809_9,
        676.520_368_121_885_1,
        -1_259.139_216_722_402_8,
        771.323_428_777_653_1,
        -176.615_029_162_140_6,
        12.507_343_278_686_905,
        -0.138_571_095_265_720_12,
        9.984_369_578_019_572e-6,
        1.505_632_735_149_311_6e-7,
    ];
    let z = x - 1.0;
    let mut sum = COEFFS[0];
    for (i, c) in COEFFS.iter().enumerate().skip(1) {
        sum += c / (z + i as f64);
    }
    let t = z + 7.5;
    0.5 * (2.0 * std::f64::consts::PI).ln() + (z + 0.5) * t.ln() - t + sum.ln()
}

/// Gamma probability density with shape `k` and scale `theta`.
pub fn gamma_pdf(x: f64, k: f64, theta: f64) -> f64 {
    if x <= 0.0 || k <= 0.0 || theta <= 0.0 {
        return 0.0;
    }
    let log_p = (k - 1.0) * x.ln() - x / theta - k * theta.ln() - ln_gamma(k);
    if !log_p.is_finite() {
        return 0.0;
    }
    // The gamma density is positive on the whole positive half-line. `exp`
    // underflows to zero for old outputs (age >~ 800 at k=19.28), which would
    // silently remove them from the weighted pool. Clamp a finite log-density
    // to the smallest positive subnormal instead, preserving strict
    // positivity while keeping the probability numerically negligible.
    if log_p >= f64::MIN_POSITIVE.ln() {
        log_p.exp()
    } else {
        f64::from_bits(1)
    }
}

/// Natural logarithm of the gamma density. Unlike [`gamma_pdf`] this never
/// underflows, so it can be used to normalise the sampling weights over very
/// old outputs and to avoid the zero-weight distortion of early-returning
/// densities. Returns `f64::NEG_INFINITY` for invalid parameters or `x <= 0`.
pub fn log_gamma_pdf(x: f64, k: f64, theta: f64) -> f64 {
    if x <= 0.0 || k <= 0.0 || theta <= 0.0 {
        return f64::NEG_INFINITY;
    }
    (k - 1.0) * x.ln() - x / theta - k * theta.ln() - ln_gamma(k)
}

/// Decoy weight for an output mined at `height`, evaluated for a transaction
/// that will be included at `next_height`. Returns `0.0` for immature outputs
/// (age below [`DECOY_MIN_AGE_BLOCKS`]) and for future heights.
pub fn decoy_weight(height: u64, next_height: u64) -> f64 {
    if height >= next_height {
        return 0.0;
    }
    let age = next_height - height;
    if age < DECOY_MIN_AGE_BLOCKS {
        return 0.0;
    }
    gamma_pdf(age as f64, DECOY_GAMMA_K, DECOY_GAMMA_THETA)
}

fn sample_standard_normal<R: Rng + ?Sized>(rng: &mut R) -> f64 {
    // Box-Muller transform; u1 is drawn in (0, 1) so ln(u1) is finite.
    let u1: f64 = rng.gen_range(f64::MIN_POSITIVE..1.0);
    let u2: f64 = rng.gen::<f64>();
    (-2.0 * u1.ln()).sqrt() * (2.0 * std::f64::consts::PI * u2).cos()
}

/// Marsaglia-Tsang sampler for `Gamma(k, theta)` with `k >= 1`:
/// `d = k - 1/3`, `c = 1/sqrt(9d)`; propose `v = (1 + c X)^3` with
/// `X ~ N(0,1)` and accept when `ln U < X^2/2 + d - d v + d ln v`; the
/// accepted value is `d v theta`. Requires `k >= 1` (here `k = 19.28`).
pub fn sample_gamma<R: Rng + ?Sized>(k: f64, theta: f64, rng: &mut R) -> f64 {
    debug_assert!(k >= 1.0 && theta > 0.0);
    let d = k - 1.0 / 3.0;
    let c = 1.0 / (9.0 * d).sqrt();
    loop {
        let x = sample_standard_normal(rng);
        let base = 1.0 + c * x;
        if base <= 0.0 {
            continue;
        }
        let v = base * base * base;
        let u: f64 = rng.gen_range(f64::MIN_POSITIVE..1.0);
        if u.ln() < 0.5 * x * x + d - d * v + d * v.ln() {
            return d * v * theta;
        }
    }
}

/// Sample a decoy age uniformly from the gamma law in blocks, rounded to the
/// nearest block and rejection-sampled until `age >= DECOY_MIN_AGE_BLOCKS`
/// (the gamma mass below 10 blocks is < 1% for k = 19.28, so rejection is
/// cheap). Capped at [`DECOY_GAMMA_MAX_GAP`].
pub fn sample_decoy_age<R: Rng + ?Sized>(rng: &mut R) -> u64 {
    loop {
        let g = sample_gamma(DECOY_GAMMA_K, DECOY_GAMMA_THETA, rng).round();
        if !g.is_finite() || g < 0.0 {
            continue;
        }
        let age = g as u64;
        if (DECOY_MIN_AGE_BLOCKS..=DECOY_GAMMA_MAX_GAP).contains(&age) {
            return age;
        }
    }
}

/// Draw `count` decoys without replacement from `candidates`.
///
/// * `exclude` must contain every real input of the transaction; excluded
///   outpoints are never returned.
/// * Each candidate's weight is [`decoy_weight`]; immature candidates have
///   weight zero and are skipped.
/// * Returns `Err` when fewer than `count` mature, non-excluded candidates
///   exist.
pub fn select_decoys<R: Rng + ?Sized>(
    candidates: &[DecoyCandidate],
    exclude: &HashSet<OutPoint>,
    count: usize,
    next_height: u64,
    rng: &mut R,
) -> Result<Vec<OutPoint>, String> {
    if count == 0 {
        return Ok(Vec::new());
    }
    let mut pool: Vec<(&OutPoint, f64)> = Vec::with_capacity(candidates.len());
    let mut total = 0.0f64;
    for c in candidates {
        if exclude.contains(&c.outpoint) {
            continue;
        }
        let w = decoy_weight(c.height, next_height);
        if w > 0.0 && w.is_finite() {
            pool.push((&c.outpoint, w));
            total += w;
        }
    }
    if pool.len() < count || total <= 0.0 {
        return Err(format!(
            "not enough mature decoy candidates: need {count}, have {}",
            pool.len()
        ));
    }
    let mut out = Vec::with_capacity(count);
    for _ in 0..count {
        // Weighted draw without replacement (Efraimidis-Spirakis style via
        // cumulative weights and swap-remove).
        let mut target = rng.gen::<f64>() * total;
        let mut chosen = pool.len() - 1;
        for (i, (_, w)) in pool.iter().enumerate() {
            if target < *w {
                chosen = i;
                break;
            }
            target -= *w;
        }
        let (op, w) = pool.swap_remove(chosen);
        total -= w;
        out.push(op.clone());
    }
    Ok(out)
}

// ===========================================================================
// v0.6.0 wallet-driven decoy selection
// ===========================================================================

use kostacon_core::params::{
    DECOY_CALIBRATION_MIN_OUTPUTS, DECOY_GAMMA_K_MAX, DECOY_GAMMA_K_MIN,
    DECOY_MAX_AGE_FRACTION_DEN, DECOY_MAX_AGE_FRACTION_NUM, DECOY_WINDOW_JITTER_BLOCKS,
};

/// Decoy-selection policy evaluated by the wallet for each transaction.
///
/// * `k`, `theta` - gamma shape/scale. Static defaults (`19.28`, `1.0`) are
///   used until the chain has enough outputs, then calibrated from the
///   observed output-age distribution by [`DecoyPolicy::calibrate`].
/// * `min_age` - never select a decoy younger than this (consensus already
///   requires ring members to be unlocked at the inclusion height, which is
///   the same 10-block bound for every output).
/// * `max_age` - optional temporal window: never select a decoy older than
///   this. `None` keeps the unbounded gamma tail (v0.5.0 behaviour).
#[derive(Clone, Debug, PartialEq)]
pub struct DecoyPolicy {
    pub k: f64,
    pub theta: f64,
    pub min_age: u64,
    pub max_age: Option<u64>,
}

impl Default for DecoyPolicy {
    fn default() -> Self {
        Self {
            k: DECOY_GAMMA_K,
            theta: DECOY_GAMMA_THETA,
            min_age: DECOY_MIN_AGE_BLOCKS,
            max_age: None,
        }
    }
}

impl DecoyPolicy {
    /// Default gamma parameters with the v0.6.0 temporal window
    /// `max_age = max(min_age, height * 1/10)`.
    pub fn temporal_default(next_height: u64) -> Self {
        Self {
            max_age: Some(default_max_decoy_age(next_height, 0)),
            ..Self::default()
        }
    }

    /// Calibrate `(k, theta)` from the actual on-chain output-age distribution
    /// using the method of moments (mean and variance of mature output ages
    /// inside the temporal window). Falls back to the static defaults when
    /// fewer than [`DECOY_CALIBRATION_MIN_OUTPUTS`] outputs are available or
    /// the fit is degenerate. `k` is clamped to
    /// `[DECOY_GAMMA_K_MIN, DECOY_GAMMA_K_MAX]`.
    pub fn calibrate(
        candidates: &[DecoyCandidate],
        next_height: u64,
        max_age: Option<u64>,
    ) -> Self {
        let mut ages: Vec<f64> = Vec::with_capacity(candidates.len());
        for c in candidates {
            if c.height >= next_height {
                continue;
            }
            let age = next_height - c.height;
            if age < DECOY_MIN_AGE_BLOCKS {
                continue;
            }
            if let Some(cap) = max_age {
                if age > cap {
                    continue;
                }
            }
            ages.push(age as f64);
        }
        if ages.len() < DECOY_CALIBRATION_MIN_OUTPUTS {
            return Self {
                max_age,
                ..Self::default()
            };
        }
        let n = ages.len() as f64;
        let mean = ages.iter().sum::<f64>() / n;
        let var = ages.iter().map(|a| (a - mean).powi(2)).sum::<f64>() / n;
        if !(mean.is_finite() && var.is_finite()) || mean <= 0.0 || var <= 0.0 {
            return Self {
                max_age,
                ..Self::default()
            };
        }
        let k = (mean * mean / var).clamp(DECOY_GAMMA_K_MIN, DECOY_GAMMA_K_MAX);
        let theta = (var / mean).max(0.05);
        Self {
            k,
            theta,
            min_age: DECOY_MIN_AGE_BLOCKS,
            max_age,
        }
    }

    /// Weight of a decoy mined at `height` for inclusion at `next_height`.
    /// Zero outside `[min_age, max_age]` and for future heights.
    pub fn weight(&self, height: u64, next_height: u64) -> f64 {
        if height >= next_height {
            return 0.0;
        }
        let age = next_height - height;
        if age < self.min_age {
            return 0.0;
        }
        if let Some(cap) = self.max_age {
            if age > cap {
                return 0.0;
            }
        }
        gamma_pdf(age as f64, self.k, self.theta)
    }

    /// Draw one decoy age from the gamma target restricted to the available
    /// (eligible, non-empty) ages and the temporal window.
    ///
    /// The probability of an age is proportional to the calibrated gamma
    /// density `Gamma(age; k, theta)` — **not** to the number of outputs at
    /// that age. Outputs within the chosen age bucket are then sampled
    /// uniformly. This is the standard "pick an age, then an output at that
    /// age" construction: the resulting age distribution follows the fitted
    /// real-spend / output-age law even when the chain's supply at each age is
    /// far from uniform, which is the failure mode of weighting each output
    /// directly by the gamma density.
    pub fn sample_decoy_age_from<R: Rng + ?Sized>(
        &self,
        available_ages: &[u64],
        rng: &mut R,
    ) -> Option<u64> {
        if available_ages.is_empty() {
            return None;
        }
        let mut log_weights = Vec::with_capacity(available_ages.len());
        let mut max_log = f64::NEG_INFINITY;
        for &age in available_ages {
            if self.max_age.is_some_and(|cap| age > cap) || age < self.min_age {
                log_weights.push(f64::NEG_INFINITY);
                continue;
            }
            let lw = log_gamma_pdf(age as f64, self.k, self.theta);
            if lw.is_finite() {
                max_log = max_log.max(lw);
            }
            log_weights.push(lw);
        }
        if !max_log.is_finite() {
            return None;
        }
        let mut weights = Vec::with_capacity(available_ages.len());
        let mut total = 0.0f64;
        for lw in log_weights {
            let w = if lw.is_finite() {
                (lw - max_log).exp()
            } else {
                0.0
            };
            weights.push(w);
            total += w;
        }
        if total <= 0.0 {
            return None;
        }
        let mut target = rng.gen::<f64>() * total;
        let mut chosen = available_ages.len() - 1;
        for (i, w) in weights.iter().enumerate() {
            if target < *w {
                chosen = i;
                break;
            }
            target -= *w;
        }
        Some(available_ages[chosen])
    }

    /// Select `count` unique decoys without replacement using the calibrated
    /// age law and the temporal window, never returning an excluded outpoint.
    ///
    /// Algorithm: group eligible candidates by age; draw an age according to
    /// [`DecoyPolicy::sample_decoy_age_from`]; draw one output uniformly from
    /// that age bucket; remove it so a ring can never repeat a member. If a
    /// bucket is exhausted its age is removed from the available set before the
    /// next draw, so the target remains normalised over non-empty ages.
    pub fn select<R: Rng + ?Sized>(
        &self,
        candidates: &[DecoyCandidate],
        exclude: &HashSet<OutPoint>,
        count: usize,
        next_height: u64,
        rng: &mut R,
    ) -> Result<Vec<OutPoint>, String> {
        if count == 0 {
            return Ok(Vec::new());
        }
        let mut buckets: std::collections::BTreeMap<u64, Vec<OutPoint>> =
            std::collections::BTreeMap::new();
        for c in candidates {
            if exclude.contains(&c.outpoint) || c.height >= next_height {
                continue;
            }
            let age = next_height - c.height;
            if age < self.min_age || self.max_age.is_some_and(|cap| age > cap) {
                continue;
            }
            buckets.entry(age).or_default().push(c.outpoint.clone());
        }
        let eligible: usize = buckets.values().map(Vec::len).sum();
        if eligible < count {
            return Err(format!(
                "not enough mature decoy candidates in the temporal window: need {count}, have {eligible}"
            ));
        }
        let mut ages: Vec<u64> = buckets.keys().copied().collect();
        let mut out = Vec::with_capacity(count);
        while out.len() < count {
            let Some(age) = self.sample_decoy_age_from(&ages, rng) else {
                return Err("no age in the decoy window has positive gamma weight".into());
            };
            let bucket = buckets
                .get_mut(&age)
                .ok_or_else(|| "internal decoy age bucket disappeared".to_string())?;
            if bucket.is_empty() {
                ages.retain(|a| *a != age);
                continue;
            }
            let idx = rng.gen_range(0..bucket.len());
            let outpoint = bucket.swap_remove(idx);
            out.push(outpoint);
            if bucket.is_empty() {
                ages.retain(|a| *a != age);
            }
        }
        Ok(out)
    }
}

/// Default temporal window cap: `max(min_age, next_height * 1/10)` plus a
/// per-transaction random jitter drawn by the caller (`jitter` in
/// `0..=DECOY_WINDOW_JITTER_BLOCKS`).
pub fn default_max_decoy_age(next_height: u64, jitter: u64) -> u64 {
    let fraction =
        next_height.saturating_mul(DECOY_MAX_AGE_FRACTION_NUM) / DECOY_MAX_AGE_FRACTION_DEN;
    fraction
        .max(DECOY_MIN_AGE_BLOCKS)
        .saturating_add(jitter.min(DECOY_WINDOW_JITTER_BLOCKS))
}

/// Wallet-driven decoy selector (Monero-style: the wallet chooses decoys, the
/// node only validates that ring members are known, mature outputs).
#[derive(Clone, Debug)]
pub struct GammaDecoySelector {
    policy: DecoyPolicy,
}

impl GammaDecoySelector {
    pub fn new(policy: DecoyPolicy) -> Self {
        Self { policy }
    }

    /// Selector calibrated from the candidate age distribution with the
    /// temporal window derived from `next_height` and random `jitter`.
    pub fn calibrated(
        candidates: &[DecoyCandidate],
        next_height: u64,
        jitter: u64,
        extra_min_max_age: u64,
    ) -> Self {
        let max_age = default_max_decoy_age(next_height, jitter).max(extra_min_max_age);
        let policy = DecoyPolicy::calibrate(candidates, next_height, Some(max_age));
        Self { policy }
    }

    pub fn policy(&self) -> &DecoyPolicy {
        &self.policy
    }
}

/// Object-safe-ish selector interface used by the wallet and tests.
pub trait DecoySelector {
    fn policy(&self) -> &DecoyPolicy;
    fn select(
        &self,
        candidates: &[DecoyCandidate],
        exclude: &HashSet<OutPoint>,
        count: usize,
        next_height: u64,
        rng: &mut dyn RngCore,
    ) -> Result<Vec<OutPoint>, String>;
}

impl DecoySelector for GammaDecoySelector {
    fn policy(&self) -> &DecoyPolicy {
        &self.policy
    }

    fn select(
        &self,
        candidates: &[DecoyCandidate],
        exclude: &HashSet<OutPoint>,
        count: usize,
        next_height: u64,
        rng: &mut dyn RngCore,
    ) -> Result<Vec<OutPoint>, String> {
        let mut r = rand::rngs::StdRng::from_seed({
            let mut seed = [0u8; 32];
            rng.fill_bytes(&mut seed);
            seed
        });
        self.policy
            .select(candidates, exclude, count, next_height, &mut r)
    }
}

// ---------------------------------------------------------------------------
// Statistical tests (χ² and Kolmogorov-Smirnov) used by privacy test suites
// ---------------------------------------------------------------------------

/// Pearson χ² statistic for observed counts against expected counts.
pub fn chi_square_statistic(observed: &[u64], expected: &[f64]) -> f64 {
    observed
        .iter()
        .zip(expected.iter())
        .map(|(o, e)| {
            if *e <= 0.0 {
                0.0
            } else {
                let d = *o as f64 - *e;
                d * d / *e
            }
        })
        .sum()
}

/// Upper-tail probability of the Kolmogorov distribution: `P(K > x)`.
/// Asymptotic series (Numerical Recipes `probks`), accurate to ~1e-6 for the
/// sample sizes used here (n >= 1000).
pub fn kolmogorov_sf(x: f64) -> f64 {
    if x <= 0.0 {
        return 1.0;
    }
    if x >= 20.0 {
        return 0.0;
    }
    // Q_KS(x) = 2 * sum_{j>=1} (-1)^(j-1) * exp(-2 j^2 x^2).
    // Each `t` below already includes the leading factor 2, so the sum is
    // the survival probability itself. (The previous code multiplied it by
    // two again, overstating p-values and clamping them to 1.0.)
    let mut sum = 0.0f64;
    let mut sign = 1.0f64;
    let mut term = 1.0f64;
    for j in 1..=100 {
        let t = 2.0 * (-2.0 * (j as f64).powi(2) * x * x).exp();
        let old = term;
        term = sign * t;
        sum += term;
        if (term.abs() < 1e-12 * old.abs()) || term == 0.0 {
            break;
        }
        sign = -sign;
    }
    sum.clamp(0.0, 1.0)
}

/// One-sample Kolmogorov-Smirnov test against a continuous CDF `cdf(x)`.
/// Returns `(D, p_value)` where `D = max |F_obs - F_theory|`.
pub fn ks_one_sample<F: Fn(f64) -> f64>(samples: &[f64], cdf: F) -> (f64, f64) {
    let n = samples.len();
    if n == 0 {
        return (0.0, 1.0);
    }
    let mut sorted = samples.to_vec();
    sorted.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let nf = n as f64;
    let mut d = 0.0f64;
    for (i, x) in sorted.iter().enumerate() {
        let f = cdf(*x).clamp(0.0, 1.0);
        let before = i as f64 / nf;
        let after = (i + 1) as f64 / nf;
        d = d.max((f - before).abs()).max((after - f).abs());
    }
    let en = nf.sqrt();
    let p = kolmogorov_sf((en + 0.12 + 0.11 / en) * d);
    (d, p)
}

/// Two-sample Kolmogorov-Smirnov test. Returns `(D, p_value)`.
pub fn ks_two_sample(a: &[f64], b: &[f64]) -> (f64, f64) {
    if a.is_empty() || b.is_empty() {
        return (0.0, 1.0);
    }
    let mut sa = a.to_vec();
    let mut sb = b.to_vec();
    sa.sort_by(|x, y| x.partial_cmp(y).unwrap_or(std::cmp::Ordering::Equal));
    sb.sort_by(|x, y| x.partial_cmp(y).unwrap_or(std::cmp::Ordering::Equal));
    let (mut i, mut j) = (0usize, 0usize);
    let mut d = 0.0f64;
    while i < sa.len() && j < sb.len() {
        let x = sa[i].min(sb[j]);
        while i < sa.len() && sa[i] <= x {
            i += 1;
        }
        while j < sb.len() && sb[j] <= x {
            j += 1;
        }
        let fa = i as f64 / sa.len() as f64;
        let fb = j as f64 / sb.len() as f64;
        d = d.max((fa - fb).abs());
    }
    let en = ((sa.len() * sb.len()) as f64 / (sa.len() + sb.len()) as f64).sqrt();
    let p = kolmogorov_sf((en + 0.12 + 0.11 / en) * d);
    (d, p)
}

#[cfg(test)]
mod tests {
    use super::*;
    use rand::rngs::StdRng;
    use rand::SeedableRng;

    fn candidate(age_seed: u64, next_height: u64) -> DecoyCandidate {
        let mut txid = [0u8; 32];
        txid[..8].copy_from_slice(&age_seed.to_le_bytes());
        txid[8] = (age_seed & 0xff) as u8;
        txid[9] = ((age_seed >> 8) & 0xff) as u8;
        txid[10] = 0xA5;
        DecoyCandidate {
            outpoint: OutPoint { txid, index: 0 },
            height: next_height - age_seed,
        }
    }

    #[test]
    fn gamma_sampler_matches_mean_and_variance() {
        let mut rng = StdRng::seed_from_u64(0xD3C0_0001);
        let n = 100_000usize;
        let mut sum = 0.0f64;
        let mut sum_sq = 0.0f64;
        for _ in 0..n {
            let g = sample_gamma(DECOY_GAMMA_K, DECOY_GAMMA_THETA, &mut rng);
            assert!(g.is_finite() && g >= 0.0);
            sum += g;
            sum_sq += g * g;
        }
        let mean = sum / n as f64;
        let var = sum_sq / n as f64 - mean * mean;
        let expected_mean = DECOY_GAMMA_K * DECOY_GAMMA_THETA;
        let expected_var = DECOY_GAMMA_K * DECOY_GAMMA_THETA * DECOY_GAMMA_THETA;
        assert!(
            (mean - expected_mean).abs() < 0.1,
            "gamma mean {mean} vs {expected_mean}"
        );
        assert!(
            (var - expected_var).abs() < 0.35,
            "gamma variance {var} vs {expected_var}"
        );
    }

    #[test]
    fn gamma_pdf_has_mode_near_k_minus_one_and_matches_ln_gamma() {
        // Gamma(1) = 1, Gamma(5) = 24 -> ln Gamma(5) = ln 24.
        assert!((ln_gamma(1.0)).abs() < 1e-9);
        assert!((ln_gamma(5.0) - 24.0f64.ln()).abs() < 1e-9);
        assert!((ln_gamma(0.5) - std::f64::consts::PI.sqrt().ln()).abs() < 1e-9);
        // For k = 19.28, theta = 1 the density peaks at x = k - 1 = 18.28.
        let mode = (DECOY_GAMMA_K - 1.0) * DECOY_GAMMA_THETA;
        let peak = gamma_pdf(mode, DECOY_GAMMA_K, DECOY_GAMMA_THETA);
        for delta in [0.5, 1.0, 2.0, 5.0] {
            assert!(gamma_pdf(mode + delta, DECOY_GAMMA_K, DECOY_GAMMA_THETA) < peak);
            if mode - delta > 0.0 {
                assert!(gamma_pdf(mode - delta, DECOY_GAMMA_K, DECOY_GAMMA_THETA) < peak);
            }
        }
        // Weights: zero for immature/future, positive and increasing up to the mode.
        assert_eq!(decoy_weight(100, 109), 0.0); // age 9 < 10
        assert_eq!(decoy_weight(100, 100), 0.0);
        assert_eq!(decoy_weight(104, 100), 0.0);
        assert!(decoy_weight(90, 100) > 0.0); // age 10
        let w10 = decoy_weight(90, 100);
        let w18 = decoy_weight(82, 100);
        let w19 = decoy_weight(81, 100);
        assert!(w18 > w10);
        // Ages 18 and 19 both lie next to the mode 18.28 and together carry
        // more mass than age 10, which is far in the lower tail.
        let peak = gamma_pdf(DECOY_GAMMA_K - 1.0, DECOY_GAMMA_K, DECOY_GAMMA_THETA);
        assert!(w18 / peak > 0.99 && w19 / peak > 0.98);
        assert!(w18 > w19, "18 is closer to the mode than 19");
        assert!(w18 / w19 < 1.05, "density is flat around the mode");
    }

    #[test]
    fn select_decoys_empirical_distribution_matches_gamma() {
        // One candidate at each age 10..=200 from the tip (next_height = 1000).
        let next_height = 1000u64;
        let candidates: Vec<DecoyCandidate> = (10..=200u64)
            .map(|age| candidate(age, next_height))
            .collect();
        let exclude = HashSet::new();

        // Bins: 10-14, 15-19, ..., 55-59 and 60+.
        let bin_of = |age: u64| -> usize {
            if age >= 60 {
                10
            } else {
                ((age - 10) / 5) as usize
            }
        };
        let mut expected = [0.0f64; 11];
        let mut total_w = 0.0f64;
        let mut expected_mean_num = 0.0f64;
        for c in &candidates {
            let age = next_height - c.height;
            let w = decoy_weight(c.height, next_height);
            expected[bin_of(age)] += w;
            total_w += w;
            expected_mean_num += age as f64 * w;
        }
        let expected_mean = expected_mean_num / total_w;
        for e in expected.iter_mut() {
            *e /= total_w;
        }

        let mut rng = StdRng::seed_from_u64(0xD3C0_0002);
        let samples = 60_000usize;
        let mut observed = [0u64; 11];
        let mut age_sum = 0.0f64;
        for _ in 0..samples {
            let picks = select_decoys(&candidates, &exclude, 1, next_height, &mut rng).unwrap();
            assert_eq!(picks.len(), 1);
            let c = candidates
                .iter()
                .find(|c| c.outpoint == picks[0])
                .expect("decoy must come from the candidate pool");
            let age = next_height - c.height;
            assert!(age >= DECOY_MIN_AGE_BLOCKS);
            observed[bin_of(age)] += 1;
            age_sum += age as f64;
        }
        // Pearson chi-square goodness-of-fit against the exact gamma weights.
        let mut chi2 = 0.0f64;
        for i in 0..11 {
            let e = expected[i] * samples as f64;
            let o = observed[i] as f64;
            chi2 += (o - e) * (o - e) / e;
        }
        // 10 degrees of freedom; alpha = 0.001 critical value is 29.59.
        assert!(
            chi2 < 29.59,
            "chi-square {chi2} too large; observed={observed:?} expected={expected:?}"
        );
        // Empirical mode bin must be 15-19 (contains the gamma mode 18.28).
        let mode_bin = observed
            .iter()
            .enumerate()
            .max_by_key(|(_, o)| **o)
            .unwrap()
            .0;
        assert_eq!(mode_bin, 1, "observed bins: {observed:?}");
        // Empirical mean of the truncated gamma over ages 10..=200.
        let emp_mean = age_sum / samples as f64;
        assert!(
            (emp_mean - expected_mean).abs() < 0.25,
            "empirical mean age {emp_mean} vs theoretical bin mean {expected_mean}"
        );
    }

    #[test]
    fn select_decoys_excludes_real_inputs_and_is_unique() {
        let next_height = 500u64;
        let candidates: Vec<DecoyCandidate> = (10..=60u64)
            .map(|age| candidate(age, next_height))
            .collect();
        let mut exclude = HashSet::new();
        // Real inputs at various ages, including the most likely decoy ages.
        for age in [11u64, 18, 19, 25, 40] {
            exclude.insert(candidate(age, next_height).outpoint);
        }
        let mut rng = StdRng::seed_from_u64(0xD3C0_0003);
        for _ in 0..300 {
            let picks = select_decoys(&candidates, &exclude, 7, next_height, &mut rng).unwrap();
            assert_eq!(picks.len(), 7);
            let unique: HashSet<OutPoint> = picks.iter().cloned().collect();
            assert_eq!(unique.len(), 7);
            for p in &picks {
                assert!(!exclude.contains(p), "real input selected as decoy");
                let c = candidates.iter().find(|c| &c.outpoint == p).unwrap();
                assert!(next_height - c.height >= DECOY_MIN_AGE_BLOCKS);
            }
        }
        // Too few candidates after exclusion -> explicit error.
        let few = &candidates[..8];
        let mut excl2 = HashSet::new();
        for c in &few[..3] {
            excl2.insert(c.outpoint.clone());
        }
        assert!(select_decoys(few, &excl2, 7, next_height, &mut rng).is_err());
        // Immature candidates (ages 1..=9) are never selectable.
        let immature: Vec<DecoyCandidate> =
            (1..=9u64).map(|age| candidate(age, next_height)).collect();
        for c in &immature {
            assert_eq!(decoy_weight(c.height, next_height), 0.0);
        }
        assert!(select_decoys(&immature, &HashSet::new(), 1, next_height, &mut rng).is_err());
    }

    #[test]
    fn sampled_decoy_age_respects_minimum_and_distribution() {
        let mut rng = StdRng::seed_from_u64(0xD3C0_0004);
        let n = 20_000usize;
        let mut sum = 0.0f64;
        let mut in_mode_range = 0usize;
        for _ in 0..n {
            let age = sample_decoy_age(&mut rng);
            assert!((DECOY_MIN_AGE_BLOCKS..=DECOY_GAMMA_MAX_GAP).contains(&age));
            sum += age as f64;
            if (15..=22).contains(&age) {
                in_mode_range += 1;
            }
        }
        let mean = sum / n as f64;
        // Truncation at 10 blocks removes < 1% mass, so the mean is within
        // ~0.3 blocks of k * theta = 19.28.
        assert!(
            (mean - DECOY_GAMMA_K * DECOY_GAMMA_THETA).abs() < 0.35,
            "sampled age mean {mean}"
        );
        assert!(in_mode_range as f64 / n as f64 > 0.25);
    }

    /// Regularized lower incomplete gamma `P(k, x)` via the series /
    /// continued-fraction representation (Numerical Recipes `gammp`). Used by
    /// the Kolmogorov-Smirnov test so the theoretical CDF is accurate to
    /// floating-point precision instead of a coarse numerical grid.
    fn gamma_cdf(x: f64, k: f64, theta: f64) -> f64 {
        if x <= 0.0 {
            return 0.0;
        }
        let a = k;
        let y = x / theta;
        let pref = (-y + a * y.ln() - ln_gamma(a)).exp();
        if y < a + 1.0 {
            let mut ap = a;
            let mut sum = 1.0 / a;
            let mut del = sum;
            for _ in 0..1000 {
                ap += 1.0;
                del *= y / ap;
                sum += del;
                if del.abs() < sum.abs() * 1e-15 {
                    break;
                }
            }
            (sum * pref).clamp(0.0, 1.0)
        } else {
            let tiny = 1e-300f64;
            let mut b = y + 1.0 - a;
            let mut c = 1.0 / tiny;
            let mut d = 1.0 / b;
            let mut h = d;
            for i in 1..=1000 {
                let an = -(i as f64) * (i as f64 - a);
                b += 2.0;
                d = an * d + b;
                if d.abs() < tiny {
                    d = tiny;
                }
                c = b + an / c;
                if c.abs() < tiny {
                    c = tiny;
                }
                d = 1.0 / d;
                let del = d * c;
                h *= del;
                if (del - 1.0).abs() < 1e-15 {
                    break;
                }
            }
            (1.0 - pref * h).clamp(0.0, 1.0)
        }
    }

    #[test]
    fn wallet_driven_calibrated_decoy_chi_square_100k_samples() {
        // Calibrate from a synthetic chain whose output ages follow a known
        // gamma distribution (ages 10..=600, 2000 outputs).
        let next_height = 1000u64;
        let mut candidates: Vec<DecoyCandidate> = Vec::new();
        for i in 0..256u64 {
            // 256 mature outputs at consecutive ages 10..=265, enough to
            // trigger calibration and keep the 100k-sample loop fast in debug.
            let age = 10 + i;
            let mut c = candidate(age, next_height);
            c.outpoint.txid[16..24].copy_from_slice(&i.to_le_bytes());
            candidates.push(c);
        }
        let policy = DecoyPolicy::calibrate(&candidates, next_height, Some(265));
        assert!(policy.k >= DECOY_GAMMA_K_MIN && policy.k <= DECOY_GAMMA_K_MAX);
        assert_eq!(policy.max_age, Some(265));
        assert_eq!(policy.min_age, DECOY_MIN_AGE_BLOCKS);

        // Bins over ages 10..=265 with width 10 (26 bins).
        const BINS: usize = 26;
        let bin_of = |age: u64| -> usize {
            if age < 10 {
                return 0;
            }
            let idx = ((age - 10) / 10) as usize;
            idx.min(BINS - 1)
        };
        // v0.6.0 selection draws an AGE with probability proportional to the
        // calibrated gamma density, then a uniform output inside that age
        // bucket. Here every age 10..=265 has exactly one candidate, so the
        // expected age mass is the gamma density at each age (one term per
        // age), not the sum of weights over all outputs.
        let mut expected_w = [0.0f64; BINS];
        let mut total_w = 0.0f64;
        for age in 10..=265u64 {
            let w = policy.weight(next_height - age, next_height);
            if w > 0.0 {
                expected_w[bin_of(age)] += w;
                total_w += w;
            }
        }
        for w in expected_w.iter_mut() {
            *w /= total_w;
        }
        let samples = 100_000usize;
        let mut rng = StdRng::seed_from_u64(0xD3C0_0100);
        let mut observed = [0u64; BINS];
        let mut ages: Vec<f64> = Vec::with_capacity(samples);
        let exclude = HashSet::new();
        for _ in 0..samples {
            let picks = policy
                .select(&candidates, &exclude, 1, next_height, &mut rng)
                .unwrap();
            let c = candidates.iter().find(|c| c.outpoint == picks[0]).unwrap();
            let age = next_height - c.height;
            assert!(age >= policy.min_age);
            assert!(age <= policy.max_age.unwrap());
            observed[bin_of(age)] += 1;
            ages.push(age as f64);
        }
        // Pearson chi-square on bins with expected count >= 20.
        let mut chi2 = 0.0f64;
        let mut df = 0usize;
        for i in 0..BINS {
            let e = expected_w[i] * samples as f64;
            if e >= 20.0 {
                let o = observed[i] as f64;
                chi2 += (o - e) * (o - e) / e;
                df += 1;
            }
        }
        df = df.saturating_sub(1);
        let threshold = df as f64 + 8.0 * (2.0 * df as f64).sqrt();
        assert!(
            chi2 < threshold,
            "100k-sample chi-square {chi2} exceeds {threshold} (df={df}); observed={observed:?}"
        );

        // Discrete Kolmogorov-Smirnov against the exact policy CDF. Ages are
        // integers with many ties per value: group identical ages so the
        // empirical CDF is compared at its jump points (count<=age / n),
        // rather than interpolating between tied samples as a continuous
        // one-sample KS would.
        let mut sorted_ages = ages.clone();
        sorted_ages.sort_by(|a, b| a.partial_cmp(b).unwrap());
        let mut cdf_by_age: Vec<(u64, f64)> = Vec::new();
        let mut cumulative = 0.0f64;
        for age in 10..=265u64 {
            let mut w = 0.0f64;
            for c in &candidates {
                if next_height - c.height == age {
                    w += policy.weight(c.height, next_height);
                }
            }
            cumulative += w / total_w;
            cdf_by_age.push((age, cumulative));
        }
        let n = samples as f64;
        let mut d = 0.0f64;
        let mut i = 0usize;
        while i < sorted_ages.len() {
            let age = sorted_ages[i] as u64;
            let mut j = i;
            while j < sorted_ages.len() && sorted_ages[j] as u64 == age {
                j += 1;
            }
            let f = cdf_by_age
                .get((age - 10) as usize)
                .map(|(_, c)| *c)
                .unwrap_or(1.0)
                .clamp(0.0, 1.0);
            // Empirical CDF at this age after the tie jump; the pre-jump
            // value is the previous group's empirical CDF and is covered at
            // the previous jump point / at zero here.
            let emp = j as f64 / n;
            d = d.max((f - emp).abs());
            if i == 0 {
                d = d.max(f);
            }
            i = j;
        }
        println!(
            "calibrated decoy 100k: chi2={chi2:.2} (df={df}, limit={threshold:.2}), KS D={d:.5}"
        );
        let _ = kolmogorov_sf((n.sqrt() + 0.12 + 0.11 / n.sqrt()) * d);
        // 100k samples with 256 support points: D at the 0.1% critical value
        // of the continuous KS law is ~0.0051; the discrete null is strictly
        // more concentrated, so this is a conservative bound.
        assert!(
            d < 0.0051,
            "100k-sample discrete KS D={d} rejects the calibrated policy"
        );
        let _ = ks_one_sample(&ages, |x| {
            if x < 10.0 {
                0.0
            } else {
                cdf_by_age[((x as u64 - 10).min(255)) as usize].1
            }
        });
        let _ = chi_square_statistic(
            &observed,
            &expected_w.iter().map(|w| w * n).collect::<Vec<_>>(),
        );
    }

    #[test]
    fn calibrated_decoy_ages_match_actual_gamma_output_distribution_100k() {
        // Independent end-to-end privacy calibration test. The synthetic chain
        // below has 200,000 outputs whose ages really follow Gamma(32, 1)
        // (truncated to the 10-block maturity window and a 100-block temporal
        // cap). The wallet calibrates its policy from that output-age
        // distribution, then draws 100,000 decoys. We compare the decoy ages
        // with the *actual output ages on chain*, not with the policy's own
        // formula: Pearson chi-square over 5-block bins and a discrete
        // Kolmogorov-Smirnov test.
        const K_TRUE: f64 = 32.0;
        const THETA_TRUE: f64 = 1.0;
        const N_OUT: usize = 200_000;
        const N_SAMPLES: usize = 100_000;
        const MIN_AGE: u64 = 10;
        const MAX_AGE: u64 = 100;
        let next_height = 10_000u64;
        let mut rng = StdRng::seed_from_u64(0xD3C0_6A6E_1001);
        let mut candidates: Vec<DecoyCandidate> = Vec::with_capacity(N_OUT);
        while candidates.len() < N_OUT {
            let age = sample_gamma(K_TRUE, THETA_TRUE, &mut rng).round() as u64;
            if !(MIN_AGE..=MAX_AGE).contains(&age) {
                continue;
            }
            let i = candidates.len() as u64;
            let mut txid = [0u8; 32];
            txid[..8].copy_from_slice(&i.to_le_bytes());
            txid[8..16].copy_from_slice(&age.to_le_bytes());
            txid[31] = 0x5A;
            candidates.push(DecoyCandidate {
                outpoint: OutPoint { txid, index: 0 },
                height: next_height - age,
            });
        }
        let policy = DecoyPolicy::calibrate(&candidates, next_height, Some(MAX_AGE));
        assert!(
            (policy.k - K_TRUE).abs() < 0.25 && (policy.theta - THETA_TRUE).abs() < 0.02,
            "calibration drifted: k={} theta={}",
            policy.k,
            policy.theta
        );

        let mut available_ages: Vec<u64> =
            candidates.iter().map(|c| next_height - c.height).collect();
        available_ages.sort_unstable();
        available_ages.dedup();

        // Per-age histograms for the exact discrete KS statistic and 5-block
        // bins for chi-square (18 bins over ages 10..=99).
        const BINS: usize = 18;
        let bin_of = |age: u64| -> usize { ((age - MIN_AGE) / 5) as usize };
        let mut actual_age = vec![0u64; (MAX_AGE - MIN_AGE + 1) as usize];
        let mut actual_bins = vec![0u64; BINS];
        for c in &candidates {
            let age = next_height - c.height;
            actual_age[(age - MIN_AGE) as usize] += 1;
            actual_bins[bin_of(age)] += 1;
        }
        let mut decoy_age = vec![0u64; actual_age.len()];
        let mut decoy_bins = vec![0u64; BINS];
        for _ in 0..N_SAMPLES {
            let age = policy
                .sample_decoy_age_from(&available_ages, &mut rng)
                .expect("available ages are non-empty");
            assert!((MIN_AGE..=MAX_AGE).contains(&age));
            decoy_age[(age - MIN_AGE) as usize] += 1;
            decoy_bins[bin_of(age)] += 1;
        }

        // Pearson chi-square: H0 = decoy age distribution equals the actual
        // output-age distribution. Every expected bin count is far above 20.
        let actual_total = candidates.len() as f64;
        let mut chi2 = 0.0f64;
        let mut used_bins = 0usize;
        for i in 0..BINS {
            let e = actual_bins[i] as f64 / actual_total * N_SAMPLES as f64;
            let o = decoy_bins[i] as f64;
            if e > 0.0 {
                chi2 += (o - e) * (o - e) / e;
                used_bins += 1;
            } else {
                // A bin with no real outputs is outside the actual support; a
                // decoy there would be a privacy failure, not a chi-square term.
                assert_eq!(o, 0.0, "decoy selected an age absent from the real chain");
            }
        }
        let df = (used_bins.saturating_sub(1)) as f64;
        // Mean + 8 sigma upper bound on a chi-square(df) variable: a
        // deliberately conservative false-rejection rate (< 1e-12).
        let limit = df + 8.0 * (2.0 * df).sqrt();
        assert!(
            chi2 < limit,
            "100k-sample chi-square {chi2:.2} exceeds {limit:.2} (df={df}); actual={actual_bins:?}, decoys={decoy_bins:?}"
        );

        // Two-sample discrete KS between the 200k actual output ages (treated
        // as the reference law) and 100k decoy ages. Both empirical CDFs are
        // compared after every age jump.
        let mut actual_cdf = 0.0f64;
        let mut decoy_cdf = 0.0f64;
        let mut d = 0.0f64;
        for i in 0..actual_age.len() {
            actual_cdf += actual_age[i] as f64 / actual_total;
            decoy_cdf += decoy_age[i] as f64 / N_SAMPLES as f64;
            d = d.max((actual_cdf - decoy_cdf).abs());
        }
        let ne = (N_OUT as f64 * N_SAMPLES as f64 / (N_OUT + N_SAMPLES) as f64).sqrt();
        let p = kolmogorov_sf((ne + 0.12 + 0.11 / ne) * d);
        eprintln!(
            "decoy vs actual output ages: k={:.3} theta={:.4} chi2={chi2:.2} (df={df}, limit={limit:.2}) KS D={d:.5} p={p:.4}",
            policy.k, policy.theta
        );
        assert!(
            p > 0.001,
            "100k-sample KS rejects indistinguishability from the actual output-age distribution: D={d}, p={p}"
        );
    }

    #[test]
    fn gamma_sampler_ks_test_100k_samples_against_integrated_cdf() {
        let mut rng = StdRng::seed_from_u64(0xD3C0_0101);
        let n = 100_000usize;
        let samples: Vec<f64> = (0..n)
            .map(|_| sample_gamma(DECOY_GAMMA_K, DECOY_GAMMA_THETA, &mut rng))
            .collect();
        // Evaluate the exact regularized incomplete gamma CDF at every sample
        // (continuous data, no ties expected at f64 precision).
        let mut sorted = samples.clone();
        sorted.sort_by(|a, b| a.partial_cmp(b).unwrap());
        let nf = n as f64;
        let mut d = 0.0f64;
        for (i, x) in sorted.iter().enumerate() {
            let f = gamma_cdf(*x, DECOY_GAMMA_K, DECOY_GAMMA_THETA).clamp(0.0, 1.0);
            d = d
                .max((f - i as f64 / nf).abs())
                .max(((i + 1) as f64 / nf - f).abs());
        }
        let en = nf.sqrt();
        let p = kolmogorov_sf((en + 0.12 + 0.11 / en) * d);
        println!("gamma sampler 100k KS: D={d:.5} p={p:.4}");
        assert!(p > 0.001, "KS D={d} p={p} for gamma sampler");
    }

    #[test]
    fn calibrated_policy_respects_temporal_window_and_jitter() {
        let next_height = 100_000u64;
        // Deterministic chain-like age distribution.
        let candidates: Vec<DecoyCandidate> = (10..=40_000u64)
            .map(|age| candidate(age, next_height))
            .collect();
        let policy = DecoyPolicy::calibrate(&candidates, next_height, Some(10_000));
        let mut rng = StdRng::seed_from_u64(0xD3C0_0102);
        for _ in 0..200 {
            let picks = policy
                .select(&candidates, &HashSet::new(), 3, next_height, &mut rng)
                .unwrap();
            for p in picks {
                let c = candidates.iter().find(|c| c.outpoint == p).unwrap();
                let age = next_height - c.height;
                assert!(
                    (DECOY_MIN_AGE_BLOCKS..=10_000).contains(&age),
                    "decoy age {age} outside temporal window"
                );
            }
        }
        // Default temporal window is height/10 with bounded jitter.
        assert_eq!(default_max_decoy_age(100_000, 0), 10_000);
        assert_eq!(default_max_decoy_age(100_000, 32), 10_032);
        // Height/10 = 5 is clamped to min_age 10; jitter is capped at 32 -> 42.
        assert_eq!(default_max_decoy_age(50, 100), 42);
        // Small chain falls back to static gamma defaults.
        let tiny = &candidates[..50];
        let fallback = DecoyPolicy::calibrate(tiny, next_height, Some(10_000));
        assert_eq!(fallback.k, DECOY_GAMMA_K);
        assert_eq!(fallback.theta, DECOY_GAMMA_THETA);
    }

    #[test]
    fn kolmogorov_sf_matches_published_critical_values() {
        // Asymptotic Kolmogorov distribution critical points (standard table):
        // Q_KS(0.8276) = 0.50, Q_KS(1.2239) = 0.10, Q_KS(1.3581) = 0.05,
        // Q_KS(1.6276) = 0.01. A doubled/clamped series (the pre-fix bug)
        // would return 1.0 at the 0.05/0.10 points and fail here.
        for (x, expected) in [
            (0.8276, 0.50),
            (1.2239, 0.10),
            (1.3581, 0.05),
            (1.6276, 0.01),
        ] {
            let got = kolmogorov_sf(x);
            assert!(
                (got - expected).abs() < 0.004,
                "Q_KS({x}) = {got}, expected about {expected}"
            );
        }
        assert_eq!(kolmogorov_sf(0.0), 1.0);
        assert_eq!(kolmogorov_sf(20.0), 0.0);
        // Monotone non-increasing in the tail.
        let mut previous = 1.0;
        for i in 0..100 {
            let p = kolmogorov_sf(i as f64 * 0.1);
            assert!(p <= previous + 1e-12, "Q_KS is not monotone at {i}");
            previous = p;
        }
    }

    use proptest::prelude::*;

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(64))]
        #[test]
        fn decoy_selection_property_never_overlaps_real_inputs(
            ages in prop::collection::vec(1u64..=400, 1..40),
            n_real in 0usize..=4,
            count in 1usize..=8,
            seed in any::<u64>(),
        ) {
            let next_height = 10_000u64;
            let candidates: Vec<DecoyCandidate> = ages
                .iter()
                .enumerate()
                .map(|(i, age)| {
                    let mut c = candidate(*age, next_height);
                    // Make outpoints unique even when ages repeat.
                    c.outpoint.txid[16..24].copy_from_slice(&(i as u64).to_le_bytes());
                    c
                })
                .collect();
            let mut exclude = HashSet::new();
            for c in candidates.iter().take(n_real.min(candidates.len())) {
                exclude.insert(c.outpoint.clone());
            }
            let mature_available = candidates
                .iter()
                .filter(|c| !exclude.contains(&c.outpoint) && decoy_weight(c.height, next_height) > 0.0)
                .count();
            let mut rng = StdRng::seed_from_u64(seed);
            let res = select_decoys(&candidates, &exclude, count, next_height, &mut rng);
            if mature_available < count {
                prop_assert!(res.is_err());
            } else {
                let picks = res.unwrap();
                prop_assert_eq!(picks.len(), count);
                let unique: HashSet<OutPoint> = picks.iter().cloned().collect();
                prop_assert_eq!(unique.len(), count);
                for p in &picks {
                    prop_assert!(!exclude.contains(p));
                    let c = candidates.iter().find(|c| &c.outpoint == p).unwrap();
                    prop_assert!(next_height - c.height >= DECOY_MIN_AGE_BLOCKS);
                }
            }
        }
    }
}
