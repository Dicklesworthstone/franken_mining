//! Known-answer errors-in-variables (200 replicates) and hierarchical mixed-effects batch bias
//! tests for `fmine_qaqc::umpire` (`NB-23.6`, plan §12.3–§12.4, `INV-002`, `INV-006`, `G-CENS`).

#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

use fmine_core::det;
use fmine_core::rand::{PhiloxStream, RngKey};
use fmine_drill::records::{AssayMethod, AssayValue, SampleType};
use fmine_evidence::{EvidenceClass, RefusalCode};
use fmine_qaqc::umpire::{UmpirePair, UmpirePolicy, evaluate_umpire_bias};
use fmine_qaqc::{MassFraction, Qty};

fn standard_normal(rng: &mut PhiloxStream) -> f64 {
    let u1 = rng.next_f64_open01();
    let u2 = rng.next_f64_open01();
    det::sqrt(-2.0 * det::ln(u1)) * det::cos(2.0 * std::f64::consts::PI * u2)
}

fn make_pair(
    sample_id: String,
    batch_id: String,
    primary: f64,
    umpire: f64,
    grade_band: &str,
) -> UmpirePair {
    UmpirePair {
        sample_id,
        batch_id,
        primary_lab: "LAB-PRIMARY".to_string(),
        umpire_lab: "LAB-UMPIRE".to_string(),
        analyte: "Au".to_string(),
        primary_method: AssayMethod::FireAssayAas,
        umpire_method: AssayMethod::FireAssayAas,
        primary: AssayValue::Measured {
            mass_fraction: Qty::new(primary),
        },
        umpire: AssayValue::Measured {
            mass_fraction: Qty::new(umpire),
        },
        primary_sample_type: Some(SampleType::HalfCore),
        umpire_sample_type: Some(SampleType::HalfCore),
        primary_mass_g: Some(Qty::new(150.0)),
        umpire_mass_g: Some(Qty::new(148.0)),
        grade_band: grade_band.to_string(),
    }
}

#[test]
fn umpire_rma_200_replicates_recovers_eiv_slope_and_intercept_where_ols_attenuates() {
    // True structural relation: Y_true = alpha_true + beta_true * T
    // Symmetric errors-in-variables: X = T + eps_x, Y = Y_true + eps_y, sd(eps_y) = beta_true * sd(eps_x).
    // With T ~ Uniform(0.002, 0.010) (sd_T ≈ 0.002309) and sd(eps_x) = 0.0012,
    // reliability ratio λ = Var(T) / (Var(T) + Var(eps_x)) ≈ 0.787 -> OLS attenuates by >21%,
    // whereas RMA has ZERO asymptotic attenuation bias!
    const REPLICATES: usize = 200;
    const N_PAIRS: usize = 80;
    const TRUE_SLOPE: f64 = 1.15;
    const TRUE_INTERCEPT: f64 = 0.0004;
    const SIGMA_X: f64 = 0.0012;
    const SIGMA_Y: f64 = TRUE_SLOPE * SIGMA_X;

    let mut rma_slope_sum = 0.0_f64;
    let mut rma_intercept_sum = 0.0_f64;
    let mut ols_slope_sum = 0.0_f64;
    let mut attenuation_sum = 0.0_f64;
    let mut slope_ci_hits = 0_usize;
    let mut intercept_ci_hits = 0_usize;

    for rep in 0..REPLICATES {
        let mut rng = PhiloxStream::new(RngKey {
            seed_root: 0x554D_5049_5245_0200,
            partition: rep as u32,
            domain: 1,
            var_group: 0,
            realization: 0,
            brick: 0,
        });
        let mut pairs = Vec::with_capacity(N_PAIRS);
        for i in 0..N_PAIRS {
            let t = 0.002 + 0.008 * rng.next_f64_open01();
            let ex = SIGMA_X * standard_normal(&mut rng);
            let ey = SIGMA_Y * standard_normal(&mut rng);
            let x = (t + ex).clamp(1e-6, 0.99);
            let y = (TRUE_INTERCEPT + TRUE_SLOPE * t + ey).clamp(1e-6, 0.99);
            pairs.push(make_pair(
                format!("S-{rep:03}-{i:03}"),
                format!("B-{:02}", i % 8),
                x,
                y,
                "HIGH_GRADE",
            ));
        }

        let report = evaluate_umpire_bias(&pairs, UmpirePolicy::default())
            .expect("seeded EIV replicate evaluates cleanly");
        assert_eq!(report.evidence_class, EvidenceClass::ModelledUncalibrated);
        assert!(!report.calibrated);
        assert!(!report.reserve_disclosure_claim());
        assert!(!report.execution_authorized());
        assert!(!report.geotechnical_signoff());
        assert!(!report.regulatory_compliance_claim());

        rma_slope_sum += report.rma.rma_slope.value();
        rma_intercept_sum += report.rma.rma_intercept.value();
        ols_slope_sum += report.rma.ols_slope.value();
        attenuation_sum += report.rma.attenuation_ratio.value();

        if report.rma.rma_slope_ci_low.value() <= TRUE_SLOPE
            && TRUE_SLOPE <= report.rma.rma_slope_ci_high.value()
        {
            slope_ci_hits += 1;
        }
        if report.rma.rma_intercept_ci_low.value() <= TRUE_INTERCEPT
            && TRUE_INTERCEPT <= report.rma.rma_intercept_ci_high.value()
        {
            intercept_ci_hits += 1;
        }
    }

    let mean_rma_slope = rma_slope_sum / (REPLICATES as f64);
    let mean_rma_intercept = rma_intercept_sum / (REPLICATES as f64);
    let mean_ols_slope = ols_slope_sum / (REPLICATES as f64);
    let mean_attenuation = attenuation_sum / (REPLICATES as f64);
    let slope_coverage = (slope_ci_hits as f64) / (REPLICATES as f64);
    let intercept_coverage = (intercept_ci_hits as f64) / (REPLICATES as f64);

    eprintln!(
        "{{\"suite\":\"umpire_rma_eiv_200\",\"replicates\":{REPLICATES},\"n_pairs\":{N_PAIRS},\"true_slope\":{TRUE_SLOPE},\"mean_rma_slope\":{mean_rma_slope:.6},\"mean_ols_slope\":{mean_ols_slope:.6},\"mean_attenuation\":{mean_attenuation:.4},\"true_intercept\":{TRUE_INTERCEPT},\"mean_rma_intercept\":{mean_rma_intercept:.6},\"slope_95ci_coverage\":{slope_coverage:.3},\"intercept_95ci_coverage\":{intercept_coverage:.3}}}"
    );

    // RMA recovers exact true slope & intercept with negligible bias across 200 replicates.
    assert!(
        (mean_rma_slope - TRUE_SLOPE).abs() < 0.015,
        "RMA slope drifted: mean={mean_rma_slope}, true={TRUE_SLOPE}"
    );
    assert!(
        (mean_rma_intercept - TRUE_INTERCEPT).abs() < 0.00015,
        "RMA intercept drifted: mean={mean_rma_intercept}, true={TRUE_INTERCEPT}"
    );
    assert!(
        (0.88..=0.99).contains(&slope_coverage),
        "RMA 95% slope CI coverage out of calibrated range: {slope_coverage}"
    );
    assert!(
        (0.88..=0.99).contains(&intercept_coverage),
        "RMA 95% intercept CI coverage out of calibrated range: {intercept_coverage}"
    );

    // Planted OLS negative control: OLS suffers massive EIV attenuation bias (>15% downward)!
    assert!(
        mean_ols_slope < 0.96,
        "expected OLS attenuation bias < 0.96 vs true 1.15, got {mean_ols_slope}"
    );
    assert!(
        mean_attenuation < 0.85,
        "expected strong attenuation factor < 0.85, got {mean_attenuation}"
    );
}

#[test]
fn hierarchical_batch_mixed_effects_detects_heterogeneity_and_shrinks_small_noisy_batches() {
    // 8 batches with global bias +0.0020 and true between-batch random shifts ranging from -0.0012 to +0.0014.
    // Batch B-SMALL has only 2 samples with a noisy raw deviation (+0.0065) so empirical Bayes must shrink it
    // substantially more toward pooled μ_RE than large batch B-LARGE (20 samples).
    let mut rng = PhiloxStream::new(RngKey {
        seed_root: 0x4241_5443_4842_0001,
        partition: 7,
        domain: 2,
        var_group: 0,
        realization: 0,
        brick: 0,
    });
    let batch_specs: &[(&str, usize, f64, f64)] = &[
        ("B-01", 12, 0.0012, 0.0003),
        ("B-02", 12, 0.0018, 0.0003),
        ("B-03", 12, 0.0025, 0.0003),
        ("B-04", 12, 0.0021, 0.0003),
        ("B-05", 12, 0.0010, 0.0003),
        ("B-06", 12, 0.0030, 0.0003),
        ("B-LARGE", 24, 0.0036, 0.00025),
        ("B-SMALL", 2, 0.0065, 0.0018),
    ];

    let mut pairs = Vec::new();
    let mut seq = 0_usize;
    for &(batch_id, count, true_bias, within_sd) in batch_specs {
        for j in 0..count {
            seq += 1;
            let primary = 0.010 + 0.020 * ((j as f64 + 0.5) / (count as f64));
            let noise = if batch_id == "B-SMALL" {
                if j == 0 { within_sd } else { -within_sd }
            } else {
                within_sd * standard_normal(&mut rng)
            };
            let umpire = (primary + true_bias + noise).clamp(1e-6, 0.99);
            pairs.push(make_pair(
                format!("H-{seq:04}"),
                batch_id.to_string(),
                primary,
                umpire,
                "MED_GRADE",
            ));
        }
    }

    let report = evaluate_umpire_bias(&pairs, UmpirePolicy::default()).expect("hierarchical eval");
    let h = &report.hierarchical;
    assert_eq!(h.batch_count, 8);
    assert!(h.bias_excludes_zero, "positive +0.002 bias must exclude 0");
    assert!(
        h.pooled_bias_re.value() > 0.0015 && h.pooled_bias_re.value() < 0.0032,
        "pooled RE bias out of range: {}",
        h.pooled_bias_re.value()
    );
    assert!(
        h.between_batch_tau_sq.value() > 0.0 && h.between_batch_tau.value() > 0.0004,
        "between-batch tau must be positive under heterogeneous batches: {}",
        h.between_batch_tau.value()
    );
    assert!(
        h.heterogeneity_i_squared_pct.value() > 60.0,
        "expected substantial I² > 60%, got {}%",
        h.heterogeneity_i_squared_pct.value()
    );
    assert!(
        h.prediction_ci_high.value() - h.prediction_ci_low.value()
            > h.bias_ci_high.value() - h.bias_ci_low.value(),
        "new-batch prediction interval must strictly exceed pooled mean CI when tau > 0"
    );

    let small = h
        .batches
        .iter()
        .find(|b| b.batch_id == "B-SMALL")
        .expect("B-SMALL");
    let large = h
        .batches
        .iter()
        .find(|b| b.batch_id == "B-LARGE")
        .expect("B-LARGE");
    assert!(
        small.shrinkage_weight.value() < large.shrinkage_weight.value(),
        "small noisy batch must shrink more toward pooled mean than large precise batch: small λ={}, large λ={}",
        small.shrinkage_weight.value(),
        large.shrinkage_weight.value()
    );
    assert!(
        small.posterior_mean_diff.value() < small.raw_mean_diff.value(),
        "B-SMALL extreme raw bias {} must be pulled down toward pooled mean {}, got {}",
        small.raw_mean_diff.value(),
        h.pooled_bias_re.value(),
        small.posterior_mean_diff.value()
    );
}

#[test]
fn umpire_refusals_enforce_support_method_censored_and_sample_size_guards() {
    let base = vec![
        make_pair("S1".into(), "B1".into(), 0.002, 0.0022, "LOW"),
        make_pair("S2".into(), "B1".into(), 0.004, 0.0045, "LOW"),
        make_pair("S3".into(), "B1".into(), 0.006, 0.0067, "LOW"),
    ];

    // Mismatched grade band -> FMINE-REF-102 (SupportMismatch102).
    let mut bad_band = base.clone();
    bad_band[2].grade_band = "HIGH".to_string();
    assert_eq!(
        evaluate_umpire_bias(&bad_band, UmpirePolicy::default())
            .expect_err("grade band mismatch")
            .to_refusal()
            .code,
        RefusalCode::SupportMismatch102.as_str()
    );

    // Mismatched sample type -> FMINE-REF-102.
    let mut bad_type = base.clone();
    bad_type[1].umpire_sample_type = Some(SampleType::QuarterCore);
    assert_eq!(
        evaluate_umpire_bias(&bad_type, UmpirePolicy::default())
            .expect_err("sample type mismatch")
            .to_refusal()
            .code,
        RefusalCode::SupportMismatch102.as_str()
    );

    // Relative mass diff > 25% -> FMINE-REF-102.
    let mut bad_mass = base.clone();
    bad_mass[0].umpire_mass_g = Some(Qty::new(80.0));
    assert_eq!(
        evaluate_umpire_bias(&bad_mass, UmpirePolicy::default())
            .expect_err("mass mismatch")
            .to_refusal()
            .code,
        RefusalCode::SupportMismatch102.as_str()
    );

    // Mixed assay method -> FMINE-REF-105 (PO-CORE-3).
    let mut bad_method = base.clone();
    bad_method[0].umpire_method = AssayMethod::FourAcidIcpMs;
    assert_eq!(
        evaluate_umpire_bias(&bad_method, UmpirePolicy::default())
            .expect_err("method mismatch")
            .to_refusal()
            .code,
        RefusalCode::BasisMismatch105.as_str()
    );

    // Censored pair is excluded transparently (G-CENS: never DL/2 substituted), preserving denominator.
    let mut with_censored = base.clone();
    with_censored.push(UmpirePair {
        sample_id: "S4-BDL".to_string(),
        primary: AssayValue::BelowDetection {
            limit: Qty::<MassFraction>::new(0.0001),
        },
        ..base[0].clone()
    });
    let report =
        evaluate_umpire_bias(&with_censored, UmpirePolicy::default()).expect("with censored");
    assert_eq!(report.input_pairs, 4);
    assert_eq!(report.valid_pairs, 3);
    assert_eq!(report.excluded_censored, 1);

    // Fewer than 3 uncensored pairs -> FMINE-REF-201.
    assert_eq!(
        evaluate_umpire_bias(&base[..2], UmpirePolicy::default())
            .expect_err("< 3 pairs")
            .to_refusal()
            .code,
        RefusalCode::NoClaimInDomain201.as_str()
    );
}
