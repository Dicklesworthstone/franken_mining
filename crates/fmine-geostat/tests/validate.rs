//! Integration tests for typed slope validation (`BD-298`, `GB-11`, `E354`, `E355`, `E358`) and
//! `Estimator::Luc` validity domain (`E353`).

use fmine_core::det;
use fmine_core::rand::{PhiloxStream, RngKey};
use fmine_geostat::model::{Model, Ranges, Rotation, Shape, Structure};
use fmine_geostat::validate::{
    DistanceM, GradeCutoff, LucDomainMetrics, LucValidityDomain, LucViolation, RegressionSlope,
    RegressionSlopeThreshold, RmaSlope, SlopeScalar, TypedSlope, ValidationFailureReason,
    ValidationPair, ValidationPolicy, ValidationStats, ValidationVerdict, ValidityVerdict,
    check_slope_against_regression_threshold,
};
use fmine_geostat::{GeostatError, Qty};

/// Build a deterministic dataset with exact mean `m`, truth std `sigma_z`, estimate std `sigma_zhat`,
/// and exact Pearson correlation `rho` (so regression slope `b = rho * sigma_z / sigma_zhat` and
/// variance ratio `sigma_zhat / sigma_z` are hit to `< 1e-12`).
fn synthetic_exact_moments(
    n: usize,
    mean: f64,
    sigma_z: f64,
    sigma_zhat: f64,
    rho: f64,
) -> Vec<ValidationPair> {
    let mut rng = PhiloxStream::new(RngKey {
        seed_root: 0xBD29_8001,
        partition: 1,
        domain: 1,
        var_group: 1,
        realization: 0,
        brick: 0,
    });
    let mut x: Vec<f64> = (0..n).map(|_| rng.next_normal()).collect();
    let mut y: Vec<f64> = (0..n).map(|_| rng.next_normal()).collect();

    // Exact Gram–Schmidt orthogonalization and standardization so (x, y) have mean 0, std 1, corr 0.
    let nf = n as f64;
    let mx = x.iter().sum::<f64>() / nf;
    for v in &mut x {
        *v -= mx;
    }
    let sx = det::sqrt(x.iter().map(|v| v * v).sum::<f64>() / nf);
    for v in &mut x {
        *v /= sx;
    }

    let my = y.iter().sum::<f64>() / nf;
    for v in &mut y {
        *v -= my;
    }
    let xy = x.iter().zip(&y).map(|(a, b)| a * b).sum::<f64>() / nf;
    for (yi, &xi) in y.iter_mut().zip(&x) {
        *yi -= xy * xi;
    }
    let sy = det::sqrt(y.iter().map(|v| v * v).sum::<f64>() / nf);
    for v in &mut y {
        *v /= sy;
    }

    let ortho_w = det::sqrt(1.0 - rho * rho);
    x.into_iter()
        .zip(y)
        .map(|(u_est, u_err)| {
            let z_est = mean + sigma_zhat * u_est;
            let z_true = mean + sigma_z * (rho * u_est + ortho_w * u_err);
            ValidationPair {
                truth: Qty::new(z_true),
                estimate: Qty::new(z_est),
                mass_t: Qty::new(2.7), // 1x1x1 m synthetic block at 2.7 t/m^3
            }
        })
        .collect()
}

#[test]
fn test_rma_vs_regression_comparison_is_refused() {
    let threshold = RegressionSlopeThreshold::GB11_DEFAULT;
    let reg = RegressionSlope::new(SlopeScalar(Qty::new(0.96))).unwrap();
    let rma = RmaSlope::new(SlopeScalar(Qty::new(1.00))).unwrap();

    // Regression slope compares cleanly against a regression-slope threshold.
    assert!(
        check_slope_against_regression_threshold(
            TypedSlope::RegressionTrueOnEstimate(reg),
            threshold
        )
        .unwrap()
    );

    // RMA slope compared against a regression-slope threshold is refused (E354, E355).
    let err =
        check_slope_against_regression_threshold(TypedSlope::Rma(rma), threshold).unwrap_err();
    assert_eq!(err.to_refusal().code, "FMINE-REF-109");
    assert!(err.to_string().contains("RMA"));
}

#[test]
fn test_gb11_conditional_bias_and_abzalov_rma_identity() {
    // Plan §13.1 GB-11 / E354 / E355: an estimator that restores SMU variance (sigma_Z* = sigma_Z)
    // has RMA slope = 1.0 even when correlation r = 0.85, which implies true regression slope b = 0.85.
    let pairs = synthetic_exact_moments(2_000, 1.0, 1.0, 1.0, 0.85);
    let stats = ValidationStats::compute(&pairs, &[GradeCutoff(Qty::new(1.5))]).unwrap();
    assert!((stats.slope_rma.value().value() - 1.0).abs() < 1e-12);
    assert!((stats.rho.value() - 0.85).abs() < 1e-12);
    assert!((stats.slope_regression.value().value() - 0.85).abs() < 1e-12);
    assert!((stats.variance_ratio.value() - 1.0).abs() < 1e-12);

    // Plan §13.1 GB-11 extreme stress case: variance-restored estimator with poor local correlation (rho = 0.1)
    // still shows RMA slope = 1.0, while regression slope collapses to b = 0.1 and delivered grade above
    // cut-off collapses toward the domain mean m = 1.0!
    let stress = synthetic_exact_moments(4_000, 1.0, 1.0, 1.0, 0.10);
    let stress_stats = ValidationStats::compute(&stress, &[GradeCutoff(Qty::new(2.0))]).unwrap();
    assert!((stress_stats.slope_rma.value().value() - 1.0).abs() < 1e-12);
    assert!((stress_stats.slope_regression.value().value() - 0.10).abs() < 1e-12);
    let dev = &stress_stats.cutoff_deviations[0];
    let est_grade = dev.estimated_mean_grade_above.unwrap().value();
    let delivered_grade = dev.selected_true_grade.unwrap().value();
    // E[Z | Z* >= 2.0] = 1.0 + 0.10 * (E[Z* | Z* >= 2.0] - 1.0) ≈ 1.15 vs estimated grade ≈ 2.5!
    assert!(
        est_grade > 2.2 && delivered_grade < 1.35,
        "estimated grade {est_grade:.3} should suffer severe conditional bias (delivered {delivered_grade:.3})"
    );
}

#[test]
fn test_e358_1x1m_synthetic_case_is_flagged_inadequate_despite_high_slope() {
    // Plan §13.3 line 1737–1738 (BD-298 acceptance criterion, E358):
    // 1x1 m synthetic blocks with variance ratio sigma_Z*/sigma_Z = 0.45 and rho = 0.414 -> b = 0.92.
    let pairs_e358 = synthetic_exact_moments(4_000, 1.5, 1.2, 1.2 * 0.45, 0.414);
    let stats_e358 = ValidationStats::compute(
        &pairs_e358,
        &[GradeCutoff(Qty::new(1.0)), GradeCutoff(Qty::new(2.5))],
    )
    .unwrap();
    assert!((stats_e358.variance_ratio.value() - 0.45).abs() < 1e-12);
    assert!((stats_e358.rho.value() - 0.414).abs() < 1e-12);
    assert!((stats_e358.slope_regression.value().value() - 0.92).abs() < 1e-12);

    // Even under a relaxed slope threshold (0.90) that b = 0.92 passes, the 1x1 m case MUST STILL be flagged
    // inadequate because correlation (0.414), variance ratio (0.45) and cut-off grade-tonnage fail!
    let policy_relaxed_slope = ValidationPolicy {
        min_regression_slope: RegressionSlopeThreshold::new(SlopeScalar(Qty::new(0.90))).unwrap(),
        ..ValidationPolicy::GB11_STANDARD
    };
    let verdict = stats_e358.evaluate(&policy_relaxed_slope).unwrap();
    let ValidationVerdict::Inadequate { reasons } = verdict else {
        panic!("1x1 m E358 synthetic case must be flagged Inadequate even when slope >= 0.90");
    };
    assert!(
        reasons
            .iter()
            .any(|r| matches!(r, ValidationFailureReason::CorrelationBelowThreshold { .. }))
    );
    assert!(
        reasons
            .iter()
            .any(|r| matches!(r, ValidationFailureReason::VarianceRatioOutOfRange { .. }))
    );
    assert!(reasons.iter().any(|r| matches!(
        r,
        ValidationFailureReason::CutoffTonnageDeviationExceeded { .. }
    )));
    assert!(
        !reasons.iter().any(|r| matches!(
            r,
            ValidationFailureReason::RegressionSlopeBelowThreshold { .. }
        )),
        "slope 0.92 cleared 0.90, proving slope alone was NOT enough"
    );

    // Also test the exact GB-11 default policy (b >= 0.95) on a smoothed case where b = 0.96 > 0.95!
    // sigma_Z*/sigma_Z = 0.45, rho = 0.432 => b = 0.432 / 0.45 = 0.96 > 0.95!
    let pairs_b96 = synthetic_exact_moments(4_000, 1.5, 1.2, 1.2 * 0.45, 0.432);
    let stats_b96 = ValidationStats::compute(&pairs_b96, &[GradeCutoff(Qty::new(2.5))]).unwrap();
    assert!((stats_b96.slope_regression.value().value() - 0.96).abs() < 1e-12);
    let verdict_b96 = stats_b96
        .evaluate(&ValidationPolicy::GB11_STANDARD)
        .unwrap();
    assert!(
        matches!(verdict_b96, ValidationVerdict::Inadequate { .. }),
        "smoothed blocks with b = 0.96, rho = 0.432, variance_ratio = 0.45 must be flagged Inadequate"
    );
}

#[test]
fn test_gb11_flip_passes_when_all_criteria_hold() {
    // Well-informed domain: sigma_Z*/sigma_Z = 0.96, rho = 0.97 => b = 0.97 / 0.96 = 1.0104 >= 0.95.
    let pairs = synthetic_exact_moments(4_000, 2.0, 1.0, 0.96, 0.97);
    let stats = ValidationStats::compute(
        &pairs,
        &[GradeCutoff(Qty::new(1.5)), GradeCutoff(Qty::new(2.5))],
    )
    .unwrap();
    let verdict = stats.evaluate(&ValidationPolicy::GB11_STANDARD).unwrap();
    assert_eq!(verdict, ValidationVerdict::Adequate);
    assert!(stats.kriging_efficiency.value() > 0.90);
}

#[test]
fn test_luc_validity_domain_enforces_all_four_e353_guards() {
    let domain = LucValidityDomain::ABZALOV_DEFAULT;

    // Valid low-nugget, tightly drilled interior panel.
    let good_model = Model::new(
        Qty::new(0.20),
        vec![Structure {
            shape: Shape::Spherical,
            sill: Qty::new(0.80),
            ranges: Ranges {
                major_m: Qty::new(80.0),
                semi_m: Qty::new(60.0),
                minor_m: Qty::new(40.0),
            },
            rotation: Rotation::NONE,
        }],
    )
    .unwrap();
    let good_metrics = LucDomainMetrics::from_model(
        &good_model,
        DistanceM(Qty::new(25.0)),
        DistanceM(Qty::new(20.0)),
        false,
    )
    .unwrap();
    assert_eq!(
        domain.evaluate(&good_metrics).unwrap(),
        ValidityVerdict::InsideValidity
    );
    domain.require_valid(&good_metrics).unwrap();

    // 1. High nugget-to-sill ratio (0.60 > 0.35).
    let high_nugget = LucDomainMetrics {
        nugget_sill_ratio: Qty::new(0.60),
        ..good_metrics
    };
    let v = domain.evaluate(&high_nugget).unwrap();
    assert!(matches!(
        v,
        ValidityVerdict::OutsideValidity { ref violations }
            if violations.iter().any(|x| matches!(x, LucViolation::HighNuggetRatio { .. }))
    ));
    let err = domain.require_valid(&high_nugget).unwrap_err();
    assert!(matches!(err, GeostatError::OutsideValidity { .. }));
    assert_eq!(err.to_refusal().code, "FMINE-REF-203");

    // 2. Sparse drill spacing relative to variogram range.
    let sparse = LucDomainMetrics {
        spacing_to_range_ratio: Qty::new(1.10),
        ..good_metrics
    };
    assert!(matches!(
        domain.evaluate(&sparse).unwrap(),
        ValidityVerdict::OutsideValidity { ref violations }
            if violations.iter().any(|x| matches!(x, LucViolation::SparseDataRelativeToRange { .. }))
    ));

    // 3. Remote data-to-panel distance.
    let remote = LucDomainMetrics {
        panel_distance_ratio: Qty::new(1.40),
        ..good_metrics
    };
    assert!(matches!(
        domain.evaluate(&remote).unwrap(),
        ValidityVerdict::OutsideValidity { ref violations }
            if violations.iter().any(|x| matches!(x, LucViolation::RemoteDataFromPanel { .. }))
    ));

    // 4. Panel border effect present.
    let border = LucDomainMetrics {
        border_effect: true,
        ..good_metrics
    };
    assert!(matches!(
        domain.evaluate(&border).unwrap(),
        ValidityVerdict::OutsideValidity { ref violations }
            if violations.contains(&LucViolation::BorderEffectPresent)
    ));

    // Pure-nugget model has no structured range -> refused with FMINE-REF-202.
    let pure_nugget = Model::new(Qty::new(1.0), vec![]).unwrap();
    let err = LucDomainMetrics::from_model(
        &pure_nugget,
        DistanceM(Qty::new(10.0)),
        DistanceM(Qty::new(10.0)),
        false,
    )
    .unwrap_err();
    assert_eq!(err.to_refusal().code, "FMINE-REF-202");
}

#[test]
fn test_validation_refuses_degenerate_and_invalid_inputs() {
    // Too few pairs -> FMINE-REF-109.
    let one = [ValidationPair {
        truth: Qty::new(1.0),
        estimate: Qty::new(1.0),
        mass_t: Qty::new(1.0),
    }];
    assert_eq!(
        ValidationStats::compute(&one, &[])
            .unwrap_err()
            .to_refusal()
            .code,
        "FMINE-REF-109"
    );

    // Zero variance in estimate -> FMINE-REF-202.
    let flat_est = [
        ValidationPair {
            truth: Qty::new(1.0),
            estimate: Qty::new(2.0),
            mass_t: Qty::new(1.0),
        },
        ValidationPair {
            truth: Qty::new(3.0),
            estimate: Qty::new(2.0),
            mass_t: Qty::new(1.0),
        },
    ];
    assert_eq!(
        ValidationStats::compute(&flat_est, &[])
            .unwrap_err()
            .to_refusal()
            .code,
        "FMINE-REF-202"
    );

    // Non-positive mass -> FMINE-REF-109.
    let bad_mass = [
        ValidationPair {
            truth: Qty::new(1.0),
            estimate: Qty::new(1.1),
            mass_t: Qty::new(0.0),
        },
        ValidationPair {
            truth: Qty::new(2.0),
            estimate: Qty::new(1.9),
            mass_t: Qty::new(1.0),
        },
    ];
    assert_eq!(
        ValidationStats::compute(&bad_mass, &[])
            .unwrap_err()
            .to_refusal()
            .code,
        "FMINE-REF-109"
    );

    // Overflowing moments -> FMINE-REF-207 (never silently NaN).
    let huge = [
        ValidationPair {
            truth: Qty::new(-1.0e200),
            estimate: Qty::new(-1.0e200),
            mass_t: Qty::new(1.0),
        },
        ValidationPair {
            truth: Qty::new(1.0e200),
            estimate: Qty::new(1.0e200),
            mass_t: Qty::new(1.0),
        },
    ];
    assert_eq!(
        ValidationStats::compute(&huge, &[])
            .unwrap_err()
            .to_refusal()
            .code,
        "FMINE-REF-207"
    );
}
