//! Integration & known-answer tests for `NB-21.2` (`bd-049v.2`):
//! - Exact Hermite Discrete Gaussian Model (DGM), Cartier's relation, Uniform Conditioning (UC),
//!   and Localized UC (LUC) with mandatory `E029` conditional-bias certificates (`cos`).
//! - Compositional Aitchison ILR (Helmert + SBP + censored policy), Switzer–Green MAF,
//!   Barnett–Deutsch PPMT, and mandatory `G-STRATA-11` multi-element physical-space regularization
//!   with `INV-005` mass/metal conservation and `INV-010` permutation invariance (`multivar`).

#![allow(clippy::expect_used, clippy::unwrap_used)]

use fmine_core::det;
use fmine_core::rand::{PhiloxStream, RngKey};
use fmine_geostat::cos::{
    DgmChangeOfSupport, HermiteAnamorphosis, LucDiagnosticInput, LucSmuRankInput, UcPanelInput,
    localize_uc, uniform_conditioning,
};
use fmine_geostat::model::{Model, Ranges, Rotation, Shape, Structure};
use fmine_geostat::multisupport::QuadratureOrder;
use fmine_geostat::multivar::{
    CensoredDetectionPolicy, IlrTransform, MafTransform, MultiElementSubCell, PpmtConfig,
    PpmtTransform, SbpSign, back_transform_ilr_and_regularize, back_transform_maf_and_regularize,
    back_transform_ppmt_and_regularize, gauss_legendre_subcell_volumes,
    regularize_multielement_subcells,
};
use fmine_geostat::sim::{OriginalValue, ValueSpace};
use fmine_geostat::validate::{GradeCutoff, RegressionSlopeThreshold};
use fmine_geostat::{GeostatError, Qty};

const INV_SQRT_2PI: f64 = 0.398_942_280_401_432_7;

fn log_jsonl(
    method: &str,
    hermite_order: u64,
    r_factor: f64,
    kriging_efficiency: f64,
    slope_of_regression: f64,
    mass_err: f64,
    verdict: &str,
) {
    println!(
        "{{\"method\":\"{method}\",\"hermite_order\":{hermite_order},\"r_factor\":{r_factor:.8},\"kriging_efficiency\":{kriging_efficiency:.6},\"slope_of_regression\":{slope_of_regression:.6},\"mass_err\":{mass_err:.6e},\"verdict\":\"{verdict}\"}}"
    );
}

#[test]
fn test_hermite_dgm_gaussian_and_lognormal_cartier_and_refusals() {
    // 1. Exact Gaussian anamorphosis Z = 2.5 + 1.2 * Y.
    let mu = 2.5_f64;
    let sigma = 1.2_f64;
    let gauss = HermiteAnamorphosis::fit_quadrature(8, 24, |y| {
        Ok(OriginalValue(Qty::new(mu + sigma * y.0.value())))
    })
    .expect("gaussian anamorphosis");
    assert!((gauss.mean().value() - mu).abs() < 1e-13);
    assert!((gauss.variance().value() - sigma * sigma).abs() < 1e-13);
    assert!(gauss.tail_l2_residual().value() < 1e-12);

    let target_var = 0.64 * sigma * sigma; // exact r = 0.8
    let dgm_g = DgmChangeOfSupport::solve(&gauss, Qty::new(target_var)).expect("gaussian DGM");
    assert!((dgm_g.r_factor.value() - 0.8).abs() < 1e-13);
    assert!(dgm_g.variance_residual.value() < 1e-13);
    assert!(dgm_g.cartier_max_abs_err.value() < 1e-12);
    assert!(!dgm_g.reserve_disclosure_claim());
    assert!(!dgm_g.execution_authorized());
    assert!(!dgm_g.geotechnical_signoff());
    assert!(!dgm_g.regulatory_compliance_claim());

    // 2. Exact Lognormal anamorphosis Z = exp(0.4 + 0.65 * Y), P = 24, 48 quadrature nodes.
    let ln_mu = 0.4_f64;
    let ln_sig = 0.65_f64;
    let ln_anam = HermiteAnamorphosis::fit_quadrature(24, 48, |y| {
        Ok(OriginalValue(Qty::new(det::exp(
            ln_mu + ln_sig * y.0.value(),
        ))))
    })
    .expect("lognormal anamorphosis");

    let exact_mean = det::exp(ln_mu + 0.5 * ln_sig * ln_sig);
    let exact_var = det::exp(2.0 * ln_mu + ln_sig * ln_sig) * (det::exp(ln_sig * ln_sig) - 1.0);
    assert!(
        (ln_anam.mean().value() - exact_mean).abs() / exact_mean < 1e-12,
        "mean mismatch"
    );
    assert!(
        (ln_anam.variance().value() - exact_var).abs() / exact_var < 1e-11,
        "var mismatch"
    );
    assert!(
        ln_anam.tail_l2_residual().value() / exact_mean < 1e-10,
        "L2 truncation residual too large: {}",
        ln_anam.tail_l2_residual().value()
    );

    // Known analytical lognormal support factor r_true = 0.72:
    let r_true = 0.72_f64;
    let block_var = det::exp(2.0 * ln_mu + ln_sig * ln_sig)
        * (det::exp((r_true * ln_sig) * (r_true * ln_sig)) - 1.0);
    let dgm_ln = DgmChangeOfSupport::solve(&ln_anam, Qty::new(block_var)).expect("lognormal DGM");
    assert!(
        (dgm_ln.r_factor.value() - r_true).abs() < 1e-10,
        "r={} vs r_true={r_true}",
        dgm_ln.r_factor.value()
    );
    assert!(
        dgm_ln.cartier_max_abs_err.value() < 1e-8,
        "Cartier max err={}",
        dgm_ln.cartier_max_abs_err.value()
    );
    assert!(dgm_ln.cartier_l2_err.value() < 1e-9);

    // Model-driven block dispersion covariance integration.
    let model = Model::new(
        Qty::new(0.15 * exact_var),
        vec![Structure {
            shape: Shape::Spherical,
            sill: Qty::new(0.85 * exact_var),
            ranges: Ranges {
                major_m: Qty::new(80.0),
                semi_m: Qty::new(60.0),
                minor_m: Qty::new(25.0),
            },
            rotation: Rotation::NONE,
        }],
    )
    .expect("variogram model");
    let dgm_mod = DgmChangeOfSupport::solve_from_model(
        &ln_anam,
        &model,
        [Qty::new(10.0), Qty::new(10.0), Qty::new(5.0)],
        [3, 3, 2],
    )
    .expect("model DGM");
    assert!(dgm_mod.r_factor.value() > 0.0 && dgm_mod.r_factor.value() < 1.0);

    // Negative controls: impossible dispersion variance (> point var) -> FMINE-REF-207; <= 0 -> FMINE-REF-109.
    let err_hi = DgmChangeOfSupport::solve(&ln_anam, Qty::new(exact_var * 1.25))
        .expect_err("impossible dispersion variance must refuse");
    assert_eq!(err_hi.to_refusal().code, "FMINE-REF-207");

    let err_zero = DgmChangeOfSupport::solve(&ln_anam, Qty::new(0.0))
        .expect_err("zero dispersion variance must refuse");
    assert_eq!(err_zero.to_refusal().code, "FMINE-REF-109");

    log_jsonl(
        "dgm",
        24,
        dgm_ln.r_factor.value(),
        1.0,
        1.0,
        dgm_ln.cartier_max_abs_err.value(),
        "PASS",
    );
}

#[test]
fn test_uc_exact_analytic_gaussian_and_lognormal_recovery_le_1e6() {
    // 1. Analytic Gaussian UC: Z ~ N(3.0, 1.5^2), SMU r = 0.80, Panel S = 0.48 => rho = 0.60.
    let mu = 3.0_f64;
    let sig = 1.5_f64;
    let gauss = HermiteAnamorphosis::fit_quadrature(8, 24, |y| {
        Ok(OriginalValue(Qty::new(mu + sig * y.0.value())))
    })
    .unwrap();
    let r_smu = 0.80_f64;
    let s_panel = 0.48_f64;
    let rho = s_panel / r_smu;
    let sig_v = r_smu * sig;
    let sig_p = s_panel * sig;
    let dgm_g = DgmChangeOfSupport::solve(&gauss, Qty::new(sig_v * sig_v)).unwrap();

    let z_panel = 3.72_f64; // y* = (3.72 - 3.0) / 0.72 = 1.0
    let panel_tonnes = 50_000.0_f64;
    let cutoffs = [1.5, 2.5, 3.5, 4.5, 5.5]
        .into_iter()
        .map(|c| GradeCutoff(Qty::new(c)))
        .collect::<Vec<_>>();
    let uc_g = uniform_conditioning(
        &dgm_g,
        &UcPanelInput {
            panel_estimator_variance: Qty::new(sig_p * sig_p),
            panel_estimate: Qty::new(z_panel),
            panel_tonnes: Qty::new(panel_tonnes),
            cutoffs: cutoffs.clone(),
        },
    )
    .expect("gaussian UC");
    assert!(uc_g.unconditional_mean_residual.value() < 1e-12);
    assert!(!uc_g.reserve_disclosure_claim());

    let sig_cond = sig_v * det::sqrt(1.0 - rho * rho);
    for row in &uc_g.rows {
        let zc = row.cutoff.0.value();
        let u_exact = (zc - z_panel) / sig_cond;
        let p_exact = 1.0 - det::norm_cdf(u_exact);
        let t_exact = panel_tonnes * p_exact;
        let g_u = INV_SQRT_2PI * det::exp(-0.5 * u_exact * u_exact);
        let q_exact = panel_tonnes * (z_panel * p_exact + sig_cond * g_u);
        let t_err = (row.recoverable_tonnes.value() - t_exact).abs() / t_exact.max(1.0);
        let q_err = (row.recoverable_metal.value() - q_exact).abs() / q_exact.max(1.0);
        assert!(t_err <= 1e-10, "Gauss UC tonnage err={t_err:.3e} at c={zc}");
        assert!(q_err <= 1e-10, "Gauss UC metal err={q_err:.3e} at c={zc}");
    }

    // 2. Analytic Lognormal UC: Z = exp(0.5 + 0.60 * Y), SMU r = 0.80, Panel S = 0.52 => rho = 0.65.
    let ln_mu = 0.5_f64;
    let ln_sig = 0.60_f64;
    let ln_anam = HermiteAnamorphosis::fit_quadrature(28, 56, |y| {
        Ok(OriginalValue(Qty::new(det::exp(
            ln_mu + ln_sig * y.0.value(),
        ))))
    })
    .unwrap();
    let r_ln = 0.80_f64;
    let s_ln = 0.52_f64;
    let rho_ln = s_ln / r_ln;
    let sig_v_ln = r_ln * ln_sig;
    let sig_p_ln = s_ln * ln_sig;
    let mean_z = det::exp(ln_mu + 0.5 * ln_sig * ln_sig);
    let var_v_ln = mean_z * mean_z * (det::exp(sig_v_ln * sig_v_ln) - 1.0);
    let var_p_ln = mean_z * mean_z * (det::exp(sig_p_ln * sig_p_ln) - 1.0);

    let dgm_ln = DgmChangeOfSupport::solve(&ln_anam, Qty::new(var_v_ln)).unwrap();
    let y_star_true = 0.45_f64;
    let mu_p_ln = ln_mu + 0.5 * (1.0 - s_ln * s_ln) * ln_sig * ln_sig;
    let z_panel_ln = det::exp(mu_p_ln + sig_p_ln * y_star_true);

    let ln_cutoffs = [0.6, 1.2, 2.0, 3.2, 4.5]
        .into_iter()
        .map(|c| GradeCutoff(Qty::new(c)))
        .collect::<Vec<_>>();
    let uc_ln = uniform_conditioning(
        &dgm_ln,
        &UcPanelInput {
            panel_estimator_variance: Qty::new(var_p_ln),
            panel_estimate: Qty::new(z_panel_ln),
            panel_tonnes: Qty::new(panel_tonnes),
            cutoffs: ln_cutoffs,
        },
    )
    .expect("lognormal UC");
    assert!(uc_ln.unconditional_mean_residual.value() < 1e-10);

    let mu_v_ln = ln_mu + 0.5 * (1.0 - r_ln * r_ln) * ln_sig * ln_sig;
    let mu_cond = mu_v_ln + sig_v_ln * rho_ln * y_star_true;
    let sig_cond_ln = sig_v_ln * det::sqrt(1.0 - rho_ln * rho_ln);

    let mut max_rel_err = 0.0_f64;
    for row in &uc_ln.rows {
        let zc = row.cutoff.0.value();
        let u_exact = (det::ln(zc) - mu_cond) / sig_cond_ln;
        let p_exact = 1.0 - det::norm_cdf(u_exact);
        let t_exact = panel_tonnes * p_exact;
        let q_exact = panel_tonnes
            * det::exp(mu_cond + 0.5 * sig_cond_ln * sig_cond_ln)
            * (1.0 - det::norm_cdf(u_exact - sig_cond_ln));
        let t_err = (row.recoverable_tonnes.value() - t_exact).abs() / t_exact.max(1.0);
        let q_err = (row.recoverable_metal.value() - q_exact).abs() / q_exact.max(1.0);
        max_rel_err = max_rel_err.max(t_err).max(q_err);
        assert!(
            t_err <= 1e-6,
            "Lognormal UC tonnage err={t_err:.3e} > 1e-6 at c={zc}"
        );
        assert!(
            q_err <= 1e-6,
            "Lognormal UC metal err={q_err:.3e} > 1e-6 at c={zc}"
        );
    }

    // Negative control: panel estimator variance exceeding SMU dispersion variance -> FMINE-REF-207.
    let err = uniform_conditioning(
        &dgm_ln,
        &UcPanelInput {
            panel_estimator_variance: Qty::new(var_v_ln * 1.15),
            panel_estimate: Qty::new(z_panel_ln),
            panel_tonnes: Qty::new(panel_tonnes),
            cutoffs: vec![GradeCutoff(Qty::new(1.0))],
        },
    )
    .expect_err("panel var > SMU var must refuse");
    assert_eq!(err.to_refusal().code, "FMINE-REF-207");

    log_jsonl(
        "uc",
        28,
        dgm_ln.r_factor.value(),
        1.0,
        1.0,
        max_rel_err,
        "PASS",
    );
}

#[test]
fn test_luc_mass_metal_conservation_and_e029_conditional_bias_certificate() {
    let ln_anam = HermiteAnamorphosis::fit_quadrature(20, 44, |y| {
        Ok(OriginalValue(Qty::new(det::exp(0.3 + 0.55 * y.0.value()))))
    })
    .unwrap();
    let smu_var = 0.65 * ln_anam.variance().value();
    let panel_true_var = 0.42 * ln_anam.variance().value();
    let panel_est_var = 0.30 * ln_anam.variance().value();
    let dgm = DgmChangeOfSupport::solve(&ln_anam, Qty::new(smu_var)).unwrap();

    let panel_tonnes = 16_000.0_f64;
    let uc = uniform_conditioning(
        &dgm,
        &UcPanelInput {
            panel_estimator_variance: Qty::new(panel_est_var),
            panel_estimate: Qty::new(1.95),
            panel_tonnes: Qty::new(panel_tonnes),
            cutoffs: vec![GradeCutoff(Qty::new(1.0)), GradeCutoff(Qty::new(2.0))],
        },
    )
    .unwrap();

    let smus: Vec<LucSmuRankInput> = (0..16u32)
        .map(|i| LucSmuRankInput {
            smu_id: 100 + i,
            mass_t: Qty::new(1_000.0),
            rank_score: Qty::new(0.8 + 0.15 * f64::from(i)),
        })
        .collect();

    // Case A: Wide-spaced drilling (Plan §1.1 E029 failure mode: low KE ≈ 0.02, rho ≈ 0.14).
    let wide_diag = LucDiagnosticInput {
        smu_kriging_variance: Qty::new(0.98 * smu_var),
        panel_true_variance: Qty::new(panel_true_var),
        local_correlation_override: None,
        min_regression_slope: RegressionSlopeThreshold::GB11_DEFAULT,
        min_kriging_efficiency: Qty::new(0.50),
    };
    let luc_wide = localize_uc(&dgm, &uc, &smus, &wide_diag).expect("LUC wide-spaced");
    assert!(luc_wide.mass_conservation_rel_err.value() < 1e-12);
    assert!(luc_wide.metal_conservation_rel_err.value() < 1e-9);
    assert!(!luc_wide.reserve_disclosure_claim());
    assert!(!luc_wide.conditional_bias.reserve_disclosure_claim());
    assert!(
        luc_wide.conditional_bias.e029_conditional_bias_warning,
        "E029 warning MUST fire under wide-spaced drilling"
    );
    assert!(luc_wide.conditional_bias.e029_diagnostic.contains("E029"));
    assert!(
        luc_wide
            .conditional_bias
            .slope_of_regression
            .value()
            .value()
            < 0.25,
        "expected collapsed regression slope, got {}",
        luc_wide
            .conditional_bias
            .slope_of_regression
            .value()
            .value()
    );
    assert!(
        (luc_wide.conditional_bias.rma_slope.value().value() - 1.0).abs() < 0.15,
        "RMA stays near 1.0 even while regression slope collapses (E354/E355/E029)"
    );

    // Case B: Tight-spaced drilling (high KE = 0.96, rho = 0.98) -> passes without E029 alert.
    let tight_diag = LucDiagnosticInput {
        smu_kriging_variance: Qty::new(0.04 * smu_var),
        panel_true_variance: Qty::new(panel_true_var),
        local_correlation_override: Some(Qty::new(0.98)),
        min_regression_slope: RegressionSlopeThreshold::GB11_DEFAULT,
        min_kriging_efficiency: Qty::new(0.50),
    };
    let luc_tight = localize_uc(&dgm, &uc, &smus, &tight_diag).expect("LUC tight-spaced");
    assert!(!luc_tight.conditional_bias.e029_conditional_bias_warning);
    assert!(
        luc_tight
            .conditional_bias
            .slope_of_regression
            .value()
            .value()
            >= 0.95
    );

    // Negative control: SMU masses failing panel conservation -> FMINE-REF-101.
    let mut bad_smus = smus.clone();
    bad_smus[0].mass_t = Qty::new(1_500.0);
    let err = localize_uc(&dgm, &uc, &bad_smus, &wide_diag)
        .expect_err("SMU mass mismatch must refuse with FMINE-REF-101");
    assert!(matches!(err, GeostatError::ConservationFailure { .. }));
    assert_eq!(err.to_refusal().code, "FMINE-REF-101");

    log_jsonl(
        "luc",
        20,
        dgm.r_factor.value(),
        luc_wide.conditional_bias.kriging_efficiency.value(),
        luc_wide
            .conditional_bias
            .slope_of_regression
            .value()
            .value(),
        luc_wide.metal_conservation_rel_err.value(),
        "PASS",
    );
}

#[test]
fn test_aitchison_ilr_helmert_sbp_and_censored_negative_controls() {
    // 5-element synthetic porphyry deposit: [Cu, Au, S, Fe, gangue] summing to 1.0.
    let comp = [0.0085, 0.0000012, 0.032, 0.048, 0.9114988].map(Qty::new);

    let helmert = IlrTransform::helmert(5, Qty::new(1.0), CensoredDetectionPolicy::Refuse)
        .expect("5D Helmert ILR");
    let z = helmert.forward(&comp).expect("forward ILR");
    assert_eq!(z.len(), 4);
    let back = helmert.inverse(&z).expect("inverse ILR");
    let mut max_err = 0.0_f64;
    for (a, b) in comp.iter().zip(back.iter()) {
        max_err = max_err.max((a.value() - b.value()).abs());
    }
    let sum_back: f64 = back.iter().map(|v| v.value()).sum();
    assert!(max_err <= 1e-13, "ILR round-trip err={max_err:.3e}");
    assert!((sum_back - 1.0).abs() <= 1e-14, "closure sum={sum_back}");
    assert!(!helmert.reserve_disclosure_claim());

    // Custom geological Sequential Binary Partition (SBP):
    // B1: (Cu, Au, S, Fe) vs gangue
    // B2: (Cu, Au) vs (S, Fe)
    // B3: Cu vs Au
    // B4: S vs Fe
    let sbp = vec![
        vec![
            SbpSign::Plus,
            SbpSign::Plus,
            SbpSign::Plus,
            SbpSign::Plus,
            SbpSign::Minus,
        ],
        vec![
            SbpSign::Plus,
            SbpSign::Plus,
            SbpSign::Minus,
            SbpSign::Minus,
            SbpSign::Zero,
        ],
        vec![
            SbpSign::Plus,
            SbpSign::Minus,
            SbpSign::Zero,
            SbpSign::Zero,
            SbpSign::Zero,
        ],
        vec![
            SbpSign::Zero,
            SbpSign::Zero,
            SbpSign::Plus,
            SbpSign::Minus,
            SbpSign::Zero,
        ],
    ];
    let sbp_ilr =
        IlrTransform::from_sbp(&sbp, Qty::new(1.0), CensoredDetectionPolicy::Refuse).expect("SBP");
    let z_sbp = sbp_ilr.forward(&comp).unwrap();
    let back_sbp = sbp_ilr.inverse(&z_sbp).unwrap();
    for (a, b) in comp.iter().zip(back_sbp.iter()) {
        assert!((a.value() - b.value()).abs() <= 1e-13);
    }

    // Negative controls: zero & negative components refused under CensoredDetectionPolicy::Refuse.
    let zero_comp = [0.0, 0.000001, 0.03, 0.05, 0.919999].map(Qty::new);
    let err_zero = helmert
        .forward(&zero_comp)
        .expect_err("zero composition must refuse");
    assert_eq!(err_zero.to_refusal().code, "FMINE-REF-109");

    let neg_comp = [-0.01, 0.01, 0.03, 0.05, 0.92].map(Qty::new);
    let err_neg = helmert
        .forward(&neg_comp)
        .expect_err("negative composition must refuse");
    assert_eq!(err_neg.to_refusal().code, "FMINE-REF-109");

    // Explicit Martín-Fernández multiplicative replacement handles zero while still refusing negative.
    let policy = CensoredDetectionPolicy::MultiplicativeReplacement {
        detection_limits: vec![
            Qty::new(1e-4),
            Qty::new(1e-7),
            Qty::new(1e-4),
            Qty::new(1e-4),
            Qty::new(1e-4),
        ],
        replacement_fraction: Qty::new(0.65),
    };
    let ilr_cens = IlrTransform::helmert(5, Qty::new(1.0), policy).expect("censored ILR");
    let z_c = ilr_cens.forward(&zero_comp).expect("replaces zero cleanly");
    let back_c = ilr_cens.inverse(&z_c).unwrap();
    let sum_c: f64 = back_c.iter().map(|v| v.value()).sum();
    assert!((sum_c - 1.0).abs() <= 1e-13);
    assert!((back_c[0].value() - 0.65e-4).abs() <= 1e-12);
    // Detected ratios (Fe / S) preserved exactly!
    let ratio_orig = zero_comp[3].value() / zero_comp[2].value();
    let ratio_after = back_c[3].value() / back_c[2].value();
    assert!((ratio_orig - ratio_after).abs() <= 1e-12);
    assert_eq!(
        ilr_cens.forward(&neg_comp).unwrap_err().to_refusal().code,
        "FMINE-REF-109"
    );

    log_jsonl("ilr", 0, 1.0, 1.0, 1.0, max_err, "PASS");
}

#[test]
fn test_switzer_green_maf_simultaneous_diagonalization_and_permutation_invariance() {
    // Construct known 4-factor linear model X = M F where F has Cov(0) = I and
    // Cov(h0) = diag(0.92, 0.74, 0.45, 0.12).
    let m = [
        [1.2, 0.4, -0.3, 0.2],
        [0.5, 1.1, 0.6, -0.1],
        [-0.2, 0.3, 1.0, 0.5],
        [0.1, -0.4, 0.2, 0.9],
    ];
    let true_rhos = [0.92_f64, 0.74, 0.45, 0.12];
    let mut c0 = [0.0_f64; 16];
    let mut ch = [0.0_f64; 16];
    for i in 0..4 {
        for j in 0..4 {
            let mut s0 = 0.0;
            let mut sh = 0.0;
            for k in 0..4 {
                s0 += m[i][k] * m[j][k];
                sh += m[i][k] * true_rhos[k] * m[j][k];
            }
            c0[i * 4 + j] = s0;
            ch[i * 4 + j] = sh;
        }
    }
    let mean = [1.0, 2.0, 3.0, 4.0].map(Qty::new);
    let c0_q: Vec<Qty<_>> = c0.iter().copied().map(Qty::new).collect();
    let ch_q: Vec<Qty<_>> = ch.iter().copied().map(Qty::new).collect();

    let maf = MafTransform::fit_from_covariances(&mean, &c0_q, &ch_q).expect("MAF fit");
    assert!(maf.lag0_diag_err().value() <= 1e-11);
    assert!(maf.lagh_offdiag_err().value() <= 1e-11);
    let ac = maf.autocorrelations();
    for (got, &want) in ac.iter().zip(true_rhos.iter()) {
        assert!(
            (got.value() - want).abs() <= 1e-11,
            "autocorr got={} vs want={want}",
            got.value()
        );
    }

    // Exact round-trip.
    let probe = [1.8, 0.9, 3.4, 2.7].map(Qty::new);
    let f = maf.forward(&probe).unwrap();
    let back = maf.inverse(&f).unwrap();
    for (a, b) in probe.iter().zip(back.iter()) {
        assert!((a.value() - b.value()).abs() <= 1e-12);
    }

    // Permutation invariance via fit_from_pairs (`INV-010`): shuffled pairs give BIT-IDENTICAL MAF.
    let mut rng = PhiloxStream::new(RngKey {
        seed_root: 0x2102_0001,
        partition: 1,
        domain: 0,
        var_group: 0,
        realization: 0,
        brick: 0,
    });
    let mut pairs = Vec::with_capacity(80);
    for _ in 0..80 {
        let fh: Vec<f64> = (0..4).map(|_| rng.next_normal()).collect();
        let ft: Vec<f64> = (0..4)
            .map(|k| {
                true_rhos[k] * fh[k]
                    + det::sqrt(1.0 - true_rhos[k] * true_rhos[k]) * rng.next_normal()
            })
            .collect();
        let mut xh = vec![Qty::new(0.0); 4];
        let mut xt = vec![Qty::new(0.0); 4];
        for i in 0..4 {
            let mut sh = mean[i].value();
            let mut st = mean[i].value();
            for k in 0..4 {
                sh += m[i][k] * fh[k];
                st += m[i][k] * ft[k];
            }
            xh[i] = Qty::new(sh);
            xt[i] = Qty::new(st);
        }
        pairs.push((xh, xt));
    }
    let maf_a = MafTransform::fit_from_pairs(&pairs).expect("MAF pairs A");
    let mut pairs_rev = pairs.clone();
    pairs_rev.reverse();
    let maf_b = MafTransform::fit_from_pairs(&pairs_rev).expect("MAF pairs B");
    assert_eq!(
        maf_a, maf_b,
        "MAF must be bit-identical under pair permutation"
    );

    // Negative control: non-SPD C(0) refuses with FMINE-REF-207.
    let bad_c0 = [1.0, 2.0, 2.0, 1.0].map(Qty::new);
    let ok_ch = [0.5, 0.1, 0.1, 0.5].map(Qty::new);
    let err = MafTransform::fit_from_covariances(&[Qty::new(0.0), Qty::new(0.0)], &bad_c0, &ok_ch)
        .expect_err("non-SPD C(0) must refuse");
    assert_eq!(err.to_refusal().code, "FMINE-REF-207");

    log_jsonl(
        "maf",
        0,
        1.0,
        1.0,
        1.0,
        maf.lagh_offdiag_err().value(),
        "PASS",
    );
}

#[test]
fn test_ppmt_gaussianity_improvement_invertibility_and_permutation_invariance() {
    let mut rng = PhiloxStream::new(RngKey {
        seed_root: 0x2102_0002,
        partition: 2,
        domain: 0,
        var_group: 0,
        realization: 0,
        brick: 0,
    });
    // Non-Gaussian 3D skewed + quadratic-banana synthetic geochemistry (N = 140).
    let mut samples = Vec::with_capacity(140);
    for _ in 0..140 {
        let u1 = rng.next_normal();
        let u2 = rng.next_normal();
        let u3 = rng.next_normal();
        let x1 = det::exp(0.6 * u1);
        let x2 = 0.5 * u1 * u1 + 0.35 * u2;
        let x3 = det::exp(0.4 * u1 + 0.5 * u3);
        samples.push(vec![Qty::new(x1), Qty::new(x2), Qty::new(x3)]);
    }

    let cfg = PpmtConfig {
        max_iterations: 28,
        target_index_tol: Qty::new(2e-3),
        candidate_directions: 64,
        rng_key: RngKey {
            seed_root: 0x2102_AAAA,
            partition: 3,
            domain: 1,
            var_group: 0,
            realization: 0,
            brick: 0,
        },
    };
    let ppmt = PpmtTransform::fit(&samples, cfg).expect("PPMT fit");
    assert!(
        ppmt.final_max_index().value() < ppmt.initial_max_index().value() * 0.25,
        "PPMT failed to reduce non-Gaussianity: init={} final={}",
        ppmt.initial_max_index().value(),
        ppmt.final_max_index().value()
    );
    assert!(!ppmt.steps().is_empty());
    assert!(!ppmt.reserve_disclosure_claim());

    // Exact forward -> inverse round-trip on every training sample.
    let mut max_rt_err = 0.0_f64;
    for row in &samples {
        let z = ppmt.forward(row).expect("forward PPMT");
        let back = ppmt.inverse(&z).expect("inverse PPMT");
        for (a, b) in row.iter().zip(back.iter()) {
            max_rt_err = max_rt_err.max((a.value() - b.value()).abs());
        }
    }
    assert!(max_rt_err <= 1e-9, "PPMT round-trip err={max_rt_err:.3e}");

    // Bit-identical permutation invariance (`INV-010`).
    let mut shuffled = samples.clone();
    shuffled.reverse();
    let ppmt_shuf = PpmtTransform::fit(&shuffled, cfg).expect("PPMT shuffled");
    assert_eq!(
        ppmt, ppmt_shuf,
        "PPMT must be bit-identical under sample row permutation"
    );

    log_jsonl(
        "ppmt",
        ppmt.steps().len() as u64,
        1.0,
        1.0,
        1.0,
        max_rt_err,
        "PASS",
    );
}

#[test]
fn test_g_strata_11_multielement_regularization_and_refusals() {
    let ilr = IlrTransform::helmert(5, Qty::new(1.0), CensoredDetectionPolicy::Refuse).unwrap();
    let gl_nodes = gauss_legendre_subcell_volumes(
        [Qty::new(10.0), Qty::new(10.0), Qty::new(5.0)],
        QuadratureOrder::G3,
    )
    .expect("3x3x3 Gauss-Legendre sub-cells");
    assert_eq!(gl_nodes.len(), 27);

    let mut volumes = Vec::with_capacity(27);
    let mut densities = Vec::with_capacity(27);
    let mut ilr_coords = Vec::with_capacity(27);
    let mut physical_subcells = Vec::with_capacity(27);

    for (idx, &(_, vol)) in gl_nodes.iter().enumerate() {
        let f = (idx as f64) / 26.0;
        let cu = 0.004 + 0.036 * f;
        let au = 0.000001 + 0.000008 * f;
        let s = 0.015 + 0.060 * f;
        let fe = 0.030 + 0.080 * f;
        let gangue = 1.0 - (cu + au + s + fe);
        let comp = vec![
            Qty::new(cu),
            Qty::new(au),
            Qty::new(s),
            Qty::new(fe),
            Qty::new(gangue),
        ];
        let rho = Qty::new(2.65 + 1.15 * f); // heavier sulfide ore in high-grade nodes
        let z = ilr.forward(&comp).unwrap();
        volumes.push(vol);
        densities.push(rho);
        ilr_coords.push(z);
        physical_subcells.push(MultiElementSubCell {
            volume_m3: vol,
            dry_density_t_per_m3: rho,
            concentrations: comp,
        });
    }

    // 1. G-STRATA-11 physical-space ILR back-transform + regularization conserves dry mass & element mass.
    let reg =
        back_transform_ilr_and_regularize(&ilr, &volumes, &densities, &ilr_coords, Qty::new(1e-11))
            .expect("ILR physical-space regularization");
    assert!((reg.total_volume_m3.value() - 500.0).abs() < 1e-11);
    assert!(
        reg.element_mass_closure_rel_err.unwrap().value() <= 1e-12,
        "element mass closure drifted"
    );
    assert!(!reg.reserve_disclosure_claim());

    // Prove naive ILR-space averaging before back-transform produces a real Cu bias (Jensen gap).
    let mut mean_ilr = vec![0.0_f64; 4];
    for c in &ilr_coords {
        for (slot, v) in mean_ilr.iter_mut().zip(c.iter()) {
            *slot += v.value() / (ilr_coords.len() as f64);
        }
    }
    let naive_comp = ilr
        .inverse(&mean_ilr.into_iter().map(Qty::new).collect::<Vec<_>>())
        .unwrap();
    let true_cu = reg.mean_concentrations[0].value();
    let naive_cu = naive_comp[0].value();
    assert!(
        (true_cu - naive_cu).abs() / true_cu > 0.15,
        "expected significant Jensen/density-weighting gap: true_cu={true_cu} vs naive_cu={naive_cu}"
    );

    // 2. Direct transformed-space averaging MUST refuse with FMINE-REF-103 (`INV-014`).
    for bad_space in [
        ValueSpace::NormalScore,
        ValueSpace::Ilr,
        ValueSpace::Maf,
        ValueSpace::Ppmt,
    ] {
        let err = regularize_multielement_subcells(
            bad_space,
            &physical_subcells,
            Some(Qty::new(1.0)),
            Qty::new(1e-11),
        )
        .expect_err("transformed-space averaging must refuse");
        assert!(matches!(err, GeostatError::NonAdditiveAverage { .. }));
        assert_eq!(err.to_refusal().code, "FMINE-REF-103");
    }

    // 3. Planted conservation failure (subcell sums to 1.08 != 1.0) MUST refuse with FMINE-REF-101 (`INV-005`).
    let mut bad_cells = physical_subcells.clone();
    bad_cells[0].concentrations[0] = Qty::new(0.084);
    let err_cons = regularize_multielement_subcells(
        ValueSpace::Physical,
        &bad_cells,
        Some(Qty::new(1.0)),
        Qty::new(1e-9),
    )
    .expect_err("closure violation must refuse with FMINE-REF-101");
    assert!(matches!(err_cons, GeostatError::ConservationFailure { .. }));
    assert_eq!(err_cons.to_refusal().code, "FMINE-REF-101");

    // 4. Verify MAF & PPMT physical-space regularization helpers also conserve closure.
    let maf = MafTransform::fit_from_covariances(
        &[Qty::new(0.5), Qty::new(0.5)],
        &[Qty::new(1.0), Qty::new(0.2), Qty::new(0.2), Qty::new(1.0)],
        &[Qty::new(0.7), Qty::new(0.1), Qty::new(0.1), Qty::new(0.4)],
    )
    .unwrap();
    let maf_nodes: Vec<Vec<_>> = (0..8)
        .map(|i| {
            let a = 0.2 + 0.08 * (i as f64);
            maf.forward(&[Qty::new(a), Qty::new(1.0 - a)]).unwrap()
        })
        .collect();
    let reg_maf = back_transform_maf_and_regularize(
        &maf,
        &[Qty::new(10.0); 8],
        &[Qty::new(2.7); 8],
        &maf_nodes,
        Some(Qty::new(1.0)),
        Qty::new(1e-10),
    )
    .expect("MAF physical-space regularization");
    assert!(reg_maf.element_mass_closure_rel_err.unwrap().value() <= 1e-12);

    let mut rng = PhiloxStream::new(RngKey {
        seed_root: 0x2102_5555,
        partition: 4,
        domain: 0,
        var_group: 0,
        realization: 0,
        brick: 0,
    });
    let train_2d: Vec<Vec<Qty<_>>> = (0..32)
        .map(|_| {
            let a = 0.25 + 0.5 * rng.next_f64_open01();
            let b = 1.0 - a + 0.05 * rng.next_normal();
            vec![Qty::new(a), Qty::new(b)]
        })
        .collect();
    let ppmt = PpmtTransform::fit(
        &train_2d,
        PpmtConfig::standard(RngKey {
            seed_root: 0x2102_6666,
            partition: 5,
            domain: 0,
            var_group: 0,
            realization: 0,
            brick: 0,
        }),
    )
    .unwrap();
    let ppmt_nodes: Vec<Vec<_>> = train_2d
        .iter()
        .take(4)
        .map(|r| ppmt.forward(r).unwrap())
        .collect();
    let reg_ppmt = back_transform_ppmt_and_regularize(
        &ppmt,
        &[Qty::new(10.0); 4],
        &[Qty::new(2.7); 4],
        &ppmt_nodes,
        None,
        Qty::new(1e-10),
    )
    .expect("PPMT physical-space regularization");
    assert!((reg_ppmt.dry_mass_t.value() - 108.0).abs() <= 1e-12);
}
