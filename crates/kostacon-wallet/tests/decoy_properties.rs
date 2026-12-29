//! Decoy-selection property and statistical hardening tests (v0.4.0).

use kostacon_core::params::{
    DECOY_GAMMA_K, DECOY_GAMMA_MAX_GAP, DECOY_GAMMA_THETA, DECOY_MIN_AGE_BLOCKS,
};
use kostacon_core::types::OutPoint;
use kostacon_wallet::decoy::{
    decoy_weight, gamma_pdf, ln_gamma, sample_decoy_age, sample_gamma, select_decoys,
    DecoyCandidate,
};
use proptest::prelude::*;
use rand::rngs::StdRng;
use rand::SeedableRng;
use std::collections::HashSet;

fn candidate(i: u64, age: u64, next_height: u64) -> DecoyCandidate {
    let mut txid = [0u8; 32];
    txid[..8].copy_from_slice(&i.to_le_bytes());
    txid[8..16].copy_from_slice(&age.to_le_bytes());
    DecoyCandidate {
        outpoint: OutPoint {
            txid,
            index: (i % 4) as u32,
        },
        height: next_height.saturating_sub(age),
    }
}

fn candidates(ages: &[u64], next_height: u64) -> Vec<DecoyCandidate> {
    ages.iter()
        .enumerate()
        .map(|(i, age)| candidate(i as u64, *age, next_height))
        .collect()
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(64))]

    #[test]
    fn prop_immature_and_future_outputs_have_zero_weight(
        next_height in 20u64..100_000,
        age in 0u64..DECOY_MIN_AGE_BLOCKS,
    ) {
        prop_assert_eq!(decoy_weight(next_height - age, next_height), 0.0);
        prop_assert_eq!(decoy_weight(next_height + age, next_height), 0.0);
        prop_assert_eq!(decoy_weight(next_height, next_height), 0.0);
    }

    #[test]
    fn prop_mature_weights_are_positive_finite_and_bounded(
        age in DECOY_MIN_AGE_BLOCKS..=DECOY_GAMMA_MAX_GAP,
    ) {
        let w = decoy_weight(1_000_000, 1_000_000 + age);
        prop_assert!(w.is_finite());
        prop_assert!(w > 0.0);
        prop_assert!(w <= 1.0, "density must not exceed one for theta=1");
        prop_assert_eq!(
            w,
            gamma_pdf(age as f64, DECOY_GAMMA_K, DECOY_GAMMA_THETA)
        );
    }

    #[test]
    fn prop_selection_returns_requested_count_without_replacement(
        ages in prop::collection::vec(DECOY_MIN_AGE_BLOCKS..=300u64, 8..48),
        count in 1usize..=7,
        seed in any::<u64>(),
    ) {
        let next_height = 10_000u64;
        let pool = candidates(&ages, next_height);
        let unique: HashSet<OutPoint> = pool.iter().map(|c| c.outpoint.clone()).collect();
        prop_assume!(unique.len() == pool.len() && pool.len() >= count);
        let mut rng = StdRng::seed_from_u64(seed);
        let picks = select_decoys(&pool, &HashSet::new(), count, next_height, &mut rng).unwrap();
        prop_assert_eq!(picks.len(), count);
        let picked: HashSet<OutPoint> = picks.iter().cloned().collect();
        prop_assert_eq!(picked.len(), count);
        for pick in &picks {
            prop_assert!(pool.iter().any(|c| &c.outpoint == pick));
        }
    }

    #[test]
    fn prop_selection_never_returns_real_inputs(
        ages in prop::collection::vec(DECOY_MIN_AGE_BLOCKS..=500u64, 12..40),
        n_real in 1usize..=6,
        seed in any::<u64>(),
    ) {
        let next_height = 20_000u64;
        let pool = candidates(&ages, next_height);
        let exclude: HashSet<OutPoint> = pool
            .iter()
            .take(n_real.min(pool.len()))
            .map(|c| c.outpoint.clone())
            .collect();
        let mature = pool.iter().filter(|c| !exclude.contains(&c.outpoint)).count();
        let count = mature.min(5);
        prop_assume!(count > 0);
        let mut rng = StdRng::seed_from_u64(seed);
        let picks = select_decoys(&pool, &exclude, count, next_height, &mut rng).unwrap();
        for pick in picks {
            prop_assert!(!exclude.contains(&pick));
        }
    }

    #[test]
    fn prop_selection_fails_when_pool_is_too_small(
        n in 0usize..8,
        count in 1usize..=8,
        seed in any::<u64>(),
    ) {
        prop_assume!(n < count);
        let ages: Vec<u64> = (0..n as u64)
            .map(|i| DECOY_MIN_AGE_BLOCKS + i)
            .collect();
        let pool = candidates(&ages, 10_000);
        let mut rng = StdRng::seed_from_u64(seed);
        prop_assert!(select_decoys(&pool, &HashSet::new(), count, 10_000, &mut rng).is_err());
    }

    #[test]
    fn prop_selection_is_reproducible_for_a_fixed_seed(
        ages in prop::collection::vec(DECOY_MIN_AGE_BLOCKS..=400u64, 8..30),
        count in 1usize..=5,
        seed in any::<u64>(),
    ) {
        let pool = candidates(&ages, 10_000);
        let mature = pool.len();
        prop_assume!(mature >= count);
        let mut rng1 = StdRng::seed_from_u64(seed);
        let mut rng2 = StdRng::seed_from_u64(seed);
        let a = select_decoys(&pool, &HashSet::new(), count, 10_000, &mut rng1);
        let b = select_decoys(&pool, &HashSet::new(), count, 10_000, &mut rng2);
        prop_assert_eq!(a, b);
    }

    #[test]
    fn prop_zero_count_returns_empty_without_consuming_requirements(
        ages in prop::collection::vec(0u64..30, 0..10),
        seed in any::<u64>(),
    ) {
        let pool = candidates(&ages, 100);
        let mut rng = StdRng::seed_from_u64(seed);
        let picks = select_decoys(&pool, &HashSet::new(), 0, 100, &mut rng).unwrap();
        prop_assert!(picks.is_empty());
    }

    #[test]
    fn prop_selected_outputs_are_always_mature_and_not_in_the_future(
        ages in prop::collection::vec(1u64..=1000u64, 10..40),
        seed in any::<u64>(),
    ) {
        let next_height = 5_000u64;
        let pool = candidates(&ages, next_height);
        let mature = pool
            .iter()
            .filter(|c| decoy_weight(c.height, next_height) > 0.0)
            .count();
        prop_assume!(mature >= 3);
        let mut rng = StdRng::seed_from_u64(seed);
        for pick in select_decoys(&pool, &HashSet::new(), 3, next_height, &mut rng).unwrap() {
            let c = pool.iter().find(|c| c.outpoint == pick).unwrap();
            prop_assert!(c.height < next_height);
            prop_assert!(next_height - c.height >= DECOY_MIN_AGE_BLOCKS);
        }
    }

    #[test]
    fn prop_gamma_sampler_is_finite_and_respects_support(
        seed in any::<u64>(),
        theta in 0.25f64..4.0,
    ) {
        let mut rng = StdRng::seed_from_u64(seed);
        for _ in 0..8 {
            let value = sample_gamma(DECOY_GAMMA_K, theta, &mut rng);
            prop_assert!(value.is_finite());
            prop_assert!(value >= 0.0);
        }
    }

    #[test]
    fn prop_sampled_age_is_within_policy_bounds(
        seed in any::<u64>(),
        draws in 1usize..=20,
    ) {
        let mut rng = StdRng::seed_from_u64(seed);
        for _ in 0..draws {
            let age = sample_decoy_age(&mut rng);
            prop_assert!((DECOY_MIN_AGE_BLOCKS..=DECOY_GAMMA_MAX_GAP).contains(&age));
        }
    }

    #[test]
    fn prop_gamma_density_peaks_near_the_documented_mode(
        delta in 0.5f64..10.0,
    ) {
        let mode = (DECOY_GAMMA_K - 1.0) * DECOY_GAMMA_THETA;
        let peak = gamma_pdf(mode, DECOY_GAMMA_K, DECOY_GAMMA_THETA);
        prop_assert!(gamma_pdf(mode + delta, DECOY_GAMMA_K, DECOY_GAMMA_THETA) < peak);
        if mode - delta > 0.0 {
            prop_assert!(gamma_pdf(mode - delta, DECOY_GAMMA_K, DECOY_GAMMA_THETA) < peak);
        }
    }
}

/// Regularized lower incomplete gamma P(a, x), used as an independent CDF
/// reference for the KS test (series for x < a+1, continued fraction otherwise).
fn gamma_cdf(x: f64, shape: f64) -> f64 {
    if x <= 0.0 {
        return 0.0;
    }
    let a = shape;
    let ln_prefactor = a.ln() * 0.0 + (-x + a * x.ln() - ln_gamma(a));
    if x < a + 1.0 {
        let mut term = 1.0 / a;
        let mut sum = term;
        let mut n = a;
        for _ in 0..10_000 {
            n += 1.0;
            term *= x / n;
            sum += term;
            if term.abs() < sum.abs() * 1e-15 {
                break;
            }
        }
        (sum * ln_prefactor.exp()).clamp(0.0, 1.0)
    } else {
        let tiny = 1e-300;
        let mut b = x + 1.0 - a;
        let mut c = 1.0 / tiny;
        let mut d = 1.0 / b;
        let mut h = d;
        for i in 1..=10_000 {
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
            let delta = d * c;
            h *= delta;
            if (delta - 1.0).abs() < 1e-15 {
                break;
            }
        }
        (1.0 - ln_prefactor.exp() * h).clamp(0.0, 1.0)
    }
}

/// Truncated, rounded-to-nearest-block CDF of `sample_decoy_age`.
fn age_cdf(age: u64) -> f64 {
    let lower = 9.5f64;
    let upper = age as f64 + 0.5;
    let denominator = 1.0 - gamma_cdf(lower, DECOY_GAMMA_K);
    ((gamma_cdf(upper, DECOY_GAMMA_K) - gamma_cdf(lower, DECOY_GAMMA_K)) / denominator)
        .clamp(0.0, 1.0)
}

#[test]
fn gamma_sampler_ks_test_against_gamma_cdf_with_twenty_thousand_samples() {
    let n = 20_000usize;
    let mut rng = StdRng::seed_from_u64(0xD3C0_0005);
    let mut values: Vec<f64> = (0..n)
        .map(|_| sample_gamma(DECOY_GAMMA_K, DECOY_GAMMA_THETA, &mut rng))
        .collect();
    values.sort_by(|a, b| a.total_cmp(b));
    let mut d_plus = 0.0f64;
    let mut d_minus = 0.0f64;
    for (i, value) in values.iter().enumerate() {
        let f = gamma_cdf(*value, DECOY_GAMMA_K);
        let empirical_hi = (i + 1) as f64 / n as f64;
        let empirical_lo = i as f64 / n as f64;
        d_plus = d_plus.max(empirical_hi - f);
        d_minus = d_minus.max(f - empirical_lo);
    }
    let d = d_plus.max(d_minus);
    // Asymptotic alpha=0.001 critical value: 1.949 / sqrt(n).
    let critical = 1.949 / (n as f64).sqrt();
    assert!(
        d < critical,
        "KS statistic {d} exceeds critical {critical} (D+={d_plus}, D-={d_minus})"
    );
}

#[test]
fn sampled_decoy_age_chi_square_against_truncated_gamma_cdf() {
    let n = 20_000usize;
    let mut rng = StdRng::seed_from_u64(0xD3C0_0007);
    let mut observed = [0usize; 5];
    for _ in 0..n {
        let age = sample_decoy_age(&mut rng);
        let bin = if age < 15 {
            0
        } else if age < 20 {
            1
        } else if age < 25 {
            2
        } else if age < 30 {
            3
        } else {
            4
        };
        observed[bin] += 1;
    }
    let edges = [14u64, 19, 24, 29];
    let mut previous = 0.0f64;
    let mut chi2 = 0.0f64;
    for (i, edge) in edges.iter().enumerate() {
        let cumulative = age_cdf(*edge);
        let expected = (cumulative - previous) * n as f64;
        let diff = observed[i] as f64 - expected;
        chi2 += diff * diff / expected;
        previous = cumulative;
    }
    let expected = (1.0 - previous) * n as f64;
    let diff = observed[4] as f64 - expected;
    chi2 += diff * diff / expected;
    // 4 degrees of freedom; alpha=0.001 critical value 18.47.
    assert!(chi2 < 18.47, "chi-square {chi2}; observed={observed:?}");
}

#[test]
fn gamma_cdf_matches_closed_forms_for_integer_shapes() {
    // For shape 1: F(x) = 1 - e^-x. For shape 2: F(x) = 1 - e^-x(1+x).
    for x in [0.1f64, 0.5, 1.0, 2.0, 5.0] {
        let f1 = gamma_cdf(x, 1.0);
        let expected1 = 1.0 - (-x).exp();
        assert!((f1 - expected1).abs() < 1e-12, "shape 1 at {x}: {f1}");
        let f2 = gamma_cdf(x, 2.0);
        let expected2 = 1.0 - (-x).exp() * (1.0 + x);
        assert!((f2 - expected2).abs() < 1e-12, "shape 2 at {x}: {f2}");
    }
    assert_eq!(gamma_cdf(-1.0, 2.0), 0.0);
}

#[test]
fn decoy_selection_has_no_age_bias_between_identical_weight_candidates() {
    // Ages 18 and 19 straddle the mode and have nearly identical weights; the
    // sampler must pick both, not collapse to the first candidate.
    let next_height = 1_000u64;
    let pool = candidates(&[18, 19], next_height);
    let mut rng = StdRng::seed_from_u64(0xD3C0_0006);
    let mut seen = HashSet::new();
    for _ in 0..2_000 {
        let pick = select_decoys(&pool, &HashSet::new(), 1, next_height, &mut rng).unwrap();
        seen.insert(pick[0].clone());
    }
    assert_eq!(seen.len(), 2, "both near-mode candidates must be selected");
}

#[test]
fn old_mature_decoy_weights_do_not_underflow_to_zero() {
    // Regression for the v0.4.0 finding: exp(log_density) underflowed to 0.0
    // at age ~830, silently removing old mature outputs from the weighted pool.
    for age in [800u64, 830, 1_000, 10_000, DECOY_GAMMA_MAX_GAP] {
        let w = decoy_weight(1_000_000, 1_000_000 + age);
        assert!(w > 0.0 && w.is_finite(), "age {age}: weight {w}");
        assert!(w <= gamma_pdf(age as f64, DECOY_GAMMA_K, DECOY_GAMMA_THETA));
    }
    // The old candidate is now eligible, though its weight is negligible
    // compared with a near-mode candidate.
    let next_height = 2_000_000u64;
    let pool = candidates(&[19, 1_000], next_height);
    let mut rng = StdRng::seed_from_u64(0xD3C0_0008);
    let picks = select_decoys(&pool, &HashSet::new(), 2, next_height, &mut rng).unwrap();
    assert_eq!(picks.len(), 2);
    assert!(
        picks.contains(&pool[1].outpoint),
        "old mature output must remain eligible"
    );
}
