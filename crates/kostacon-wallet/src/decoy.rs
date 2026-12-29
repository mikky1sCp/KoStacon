//! Gamma-distributed decoy selection for ring signatures (v0.3.0).
//!
//! ## Distribution
//! Every eligible decoy at chain age `age = next_height - output.height`
//! (blocks) receives the weight
//!
//! ```text
//! w(age) = Gamma-PDF(age; k = 19.28, theta = 1.0) = age^(k-1) e^(-age) / (Gamma(k) theta^k)
//! ```
//!
//! and outputs are drawn without replacement with probability proportional to
//! `w(age)`. Outputs younger than [`DECOY_MIN_AGE_BLOCKS`] (10 blocks; every
//! output is created with `unlock_height = height + 10` in v0.3.0) have weight
//! zero and are never eligible. The gamma kernel with `k = 19.28`, `theta = 1`
//! puts the mode at `k - 1 = 18.28` blocks and has mean `k*theta = 19.28`,
//! matching the empirical age distribution of spent outputs assumed by the
//! Monero decoy model (Miller et al., "Empirical Analysis of Linkability in
//! Monero", 2017). Selecting by exact gamma weight over all mature outputs is
//! equivalent to rejection-sampling a gamma-distributed age from the tip and
//! redrawing when no mature output exists at that height, without the
//! "dead height" bias of naive height sampling.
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
use rand::Rng;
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
