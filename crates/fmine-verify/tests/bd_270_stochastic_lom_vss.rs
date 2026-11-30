//! Cross-subsystem acceptance test for `BD-270` (`WP-19`, plan §15.2 & §15.9):
//! Stochastic LOM evaluation on Strata SGS realizations calibrated by M2–M5 Touchstone
//! reconciliation posteriors, producing certified out-of-sample `VSS` with confidence intervals,
//! `SaaGap`, `VssCertificate`, `FMT-PCERT-1` sealing, and offline `fmine-verify` verification.
//!
//! Covers:
//! - End-to-end pipeline: `fmine-geostat::sim::sgs_simulate` (disjoint `opt_set` n=40 & `eval_set`
//!   n=250) -> `fmine-recon::bias::fit_hierarchical_bias_posteriors` (recovering seeded -8% Strata
//!   bias over 12 reconciled months) -> `fmine-optimize::pitflow::solve` (deterministic mean-grade
//!   pit vs SAA expected-value pit under asymmetric mill-shortfall penalty) ->
//!   `fmine-optimize::toposort::stochastic::evaluate_stochastic_lom_vss` -> `FMT-PCERT-1`
//!   `PlanCertificate` -> offline `fmine-verify::checks::verify_plan_cert_file`.
//! - Guard `G-PUSH-4`: refuses in-sample evaluation (`eval_set_id == opt_set_id`) and
//!   `n_eval < 200` with `FMINE-REF-205`.
//! - Guard `G-PUSH-5`: linear-payoff control yields OOS VSS CI including zero ->
//!   `StochasticPlanPolicy::DeterministicDefaultStochasticAdvisory`; asymmetric downside penalty
//!   yields `vss_oos_lo > 0` -> `StochasticPlanPolicy::StochasticRecommended`.
//! - Bitwise-portable replay identity (`digest_hex` & `PlanCertificate::certificate_digest`).

#![allow(clippy::expect_used, clippy::unwrap_used)]

use std::fs;
use std::path::{Path, PathBuf};

use fmine_core::cert::InputDigest;
use fmine_core::det;
use fmine_core::hash::sha256;
use fmine_core::plan_cert::{PlanCalibrationStatus, PlanColor, PlanHorizon};
use fmine_core::rand::{PhiloxStream, RngKey};
use fmine_geostat::krige::Search;
use fmine_geostat::model::{Model, Ranges, Rotation, Shape, Structure};
use fmine_geostat::sim::{ConditioningPoint, GaussianMean, SgsConfig, SkParams, sgs_simulate};
use fmine_optimize::pitflow::{ClosureProblem, solve};
use fmine_optimize::plan_cert::{PlanCertMetadata, certify_ultimate_pit};
use fmine_optimize::toposort::stochastic::{
    ReconciliationCalibrationRecord, StochasticPlanPolicy, StochasticVssRequest,
    evaluate_stochastic_lom_vss,
};
use fmine_recon::bias::{
    BiasObservation, BiasTargetKind, HierarchicalBiasRequest, MiningSourceKind, NodeBiasSpec,
    StandaloneNodePrior, fit_hierarchical_bias_posteriors,
};
use fmine_verify::checks::{VerifyError, verify_plan_cert_file};

struct TempDir(PathBuf);

impl TempDir {
    fn new(tag: &str) -> Self {
        let dir =
            std::env::temp_dir().join(format!("fmine-verify-bd270-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("create temp dir");
        Self(dir)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn std_normal(stream: &mut PhiloxStream) -> f64 {
    let u = ((stream.next_u64() >> 11) as f64 + 0.5) * (1.0 / ((1u64 << 53) as f64));
    det::norm_ppf(u)
}

/// 8-block 2D cross-section:
/// - Blocks 0..4: Bench 0 surface overburden at `(0,0,10), (10,0,10), (20,0,10), (30,0,10)`
/// - Blocks 4..8: Bench 1 ore horizon at `(0,0,0), (10,0,0), (20,0,0), (30,0,0)`
///
/// Precedence (45° wall slope): ore block `4 + ix` requires surface blocks `(ix-1..=ix+1)` in `0..4`.
fn pit_precedence() -> Vec<Vec<u32>> {
    vec![
        vec![],
        vec![],
        vec![],
        vec![],
        vec![0, 1],
        vec![0, 1, 2],
        vec![1, 2, 3],
        vec![2, 3],
    ]
}

fn ore_targets() -> [[f64; 3]; 4] {
    [
        [0.0, 0.0, 0.0],
        [10.0, 0.0, 0.0],
        [20.0, 0.0, 0.0],
        [30.0, 0.0, 0.0],
    ]
}

/// Generate `n` conditional 3D SGS ore-grade realizations (g/t Au) on keyed Philox streams.
///
/// Left lobe `(0,0,0)` & `(10,0,0)` is tightly conditioned by infill drillholes (`low variance`,
/// safe ore). Right lobe `(20,0,0)` & `(30,0,0)` is sparsely drilled (far from conditioning data,
/// `high variance` with slightly elevated mean), creating genuine geological risk contrast.
fn simulate_strata_ore_grades(
    partition: u32,
    n_realizations: u32,
    cal_factor: f64,
) -> Vec<[f64; 4]> {
    let model = Model::new(
        0.05,
        vec![Structure {
            shape: Shape::Spherical,
            sill: 0.95,
            ranges: Ranges {
                major_m: 35.0,
                semi_m: 35.0,
                minor_m: 20.0,
            },
            rotation: Rotation::NONE,
        }],
    )
    .expect("valid variogram model");
    let search = Search {
        radii: Ranges {
            major_m: 80.0,
            semi_m: 80.0,
            minor_m: 40.0,
        },
        rotation: Rotation::NONE,
        min_samples: 0,
        max_samples: 16,
    };
    let sk = SkParams::new(model, search, GaussianMean(0.0)).expect("valid SK params");

    // Infill holes right next to left lobe (x=0, x=10) keep its conditional variance tiny;
    // right lobe (x=20, x=30) sits in a sparse exploration zone with high variance.
    let conditioning = vec![
        ConditioningPoint {
            pos_m: [0.5, 0.0, 0.0],
            value: 0.55,
        },
        ConditioningPoint {
            pos_m: [9.5, 0.0, 0.0],
            value: 0.50,
        },
        ConditioningPoint {
            pos_m: [58.0, 0.0, 0.0],
            value: 0.65,
        },
    ];
    let targets = ore_targets();

    let mut out = Vec::with_capacity(n_realizations as usize);
    for r in 0..n_realizations {
        let cfg = SgsConfig {
            sk: sk.clone(),
            rng_key: RngKey {
                seed_root: 0xBD27_0001,
                partition,
                domain: 1,
                var_group: 1,
                realization: r,
                brick: 0,
            },
        };
        let sim = sgs_simulate(&cfg, &conditioning, &targets).expect("SGS realization");
        // Lognormal back-transform calibrated by Touchstone reconciliation factor.
        let mut grades = [0.0_f64; 4];
        for (i, &y) in sim.values.iter().enumerate() {
            // Base mean ~ 1.85 g/t at y=0, high dispersion in sparsely drilled right lobe.
            let raw_gt = 1.65 * det::exp(0.62 * y);
            grades[i] = raw_gt * cal_factor;
        }
        out.push(grades);
    }
    out
}

/// Asymmetric block economic payoff in scaled cents (`100 = $1.00`) capturing mill-shortfall
/// / unplanned-waste dilution penalty when an ore-scheduled block falls below cut-off.
fn asymmetric_block_values_cents(grades_gt: &[f64; 4]) -> [i64; 8] {
    let cutoff_gt = 1.45_f64;
    let mut vals = [-4_500_i64; 8]; // Overburden strip cost = -$45.00/block
    for i in 0..4 {
        let g = grades_gt[i];
        let v_usd = if g >= cutoff_gt {
            // Net ore margin above cutoff (concave saturation at plant throughput limit)
            110.0 * (g - 0.85).min(2.6)
        } else {
            // Unplanned waste rehandle + mill-starvation fixed-cost penalty
            -280.0
        };
        vals[4 + i] = (v_usd * 100.0).round() as i64;
    }
    vals
}

/// Linear block economic payoff in scaled cents (no cut-off kink, no downside asymmetry).
fn linear_block_values_cents(grades_gt: &[f64; 4]) -> [i64; 8] {
    let mut vals = [-4_500_i64; 8];
    for i in 0..4 {
        let v_usd = 70.0 * grades_gt[i] - 55.0;
        vals[4 + i] = (v_usd * 100.0).round() as i64;
    }
    vals
}

fn evaluate_pit_on_realizations(
    in_pit: &[bool],
    realizations: &[[f64; 4]],
    payoff: fn(&[f64; 4]) -> [i64; 8],
) -> Vec<i128> {
    realizations
        .iter()
        .map(|g| {
            let vals = payoff(g);
            in_pit
                .iter()
                .zip(vals)
                .filter(|&(&taken, _)| taken)
                .map(|(_, v)| i128::from(v))
                .sum::<i128>()
        })
        .collect()
}

fn mean_grades(realizations: &[[f64; 4]]) -> [f64; 4] {
    let n = realizations.len() as f64;
    let mut m = [0.0_f64; 4];
    for r in realizations {
        for i in 0..4 {
            m[i] += r[i];
        }
    }
    for v in &mut m {
        *v /= n;
    }
    m
}

fn mean_block_values(realizations: &[[f64; 4]], payoff: fn(&[f64; 4]) -> [i64; 8]) -> Vec<i64> {
    let n = realizations.len() as i128;
    let mut sums = [0_i128; 8];
    for g in realizations {
        let vals = payoff(g);
        for i in 0..8 {
            sums[i] += i128::from(vals[i]);
        }
    }
    sums.iter().map(|&s| (s / n) as i64).collect()
}

#[test]
fn test_bd270_calibrated_strata_stochastic_lom_vss_and_plancert_verify() {
    // 1. M2–M5 Touchstone hierarchical reconciliation recovering a seeded -8% Strata resource bias.
    let true_bias = -0.08_f64;
    let obs_sd = 0.015_f64;
    let mut rng = PhiloxStream::new(RngKey {
        seed_root: 0xBD27_00AA,
        partition: 1,
        domain: 1,
        var_group: 1,
        realization: 0,
        brick: 0,
    });
    let observations: Vec<BiasObservation> = (0..12u32)
        .map(|p| BiasObservation {
            label: format!("m5_period_{p:02}"),
            period_index: p,
            terms: vec![("strata_dom_1".into(), 1.0)],
            observed: true_bias + obs_sd * std_normal(&mut rng),
            obs_sd,
        })
        .collect();
    let bias_res = fit_hierarchical_bias_posteriors(&HierarchicalBiasRequest {
        evidence_cut_id: "cut-m5-p12".into(),
        surprise_alarm_active: false,
        confidence_level: 0.90,
        groups: vec![],
        nodes: vec![NodeBiasSpec {
            node_id: "strata_dom_1".into(),
            source: MiningSourceKind::OpenPit,
            target: BiasTargetKind::InSituMetal,
            group_id: None,
            standalone_prior: Some(StandaloneNodePrior {
                mean: 0.0,
                std_dev: 0.15,
            }),
            refclass_id: None,
        }],
        observations,
    })
    .expect("fit Touchstone M5 bias posterior");
    let dom1_post = bias_res.node_posterior("strata_dom_1").expect("dom1 node");
    assert!(
        (dom1_post.posterior_mean - true_bias).abs() <= 0.015,
        "recovered bias {:.4} should match seeded {:.4}",
        dom1_post.posterior_mean,
        true_bias
    );
    let cal_factor = 1.0 + dom1_post.posterior_mean;
    let applied_factor_bps = (cal_factor * 10_000.0).round() as u32;
    assert!(
        (9_000..=9_400).contains(&applied_factor_bps),
        "calibrated factor {applied_factor_bps} bps expected near 9200 bps"
    );

    // 2. Disjoint Strata conditional SGS realization sets: opt_set (n=40) vs eval_set (n=250 >= 200).
    let opt_realizations = simulate_strata_ore_grades(101, 40, cal_factor);
    let eval_realizations = simulate_strata_ore_grades(202, 250, cal_factor);
    let prec = pit_precedence();

    // 3. Deterministic baseline pit solved on mean grades (ignores downside cut-off asymmetry).
    let mean_g = mean_grades(&opt_realizations);
    let det_weights = asymmetric_block_values_cents(&mean_g).to_vec();
    let det_prob = ClosureProblem::from_requirements(det_weights, &prec).expect("det pit problem");
    let det_pit = solve(&det_prob).expect("solve deterministic pit");

    // 4. SAA stochastic pit solved on expected realization payoffs over opt_set (accounts for risk!).
    let sto_weights = mean_block_values(&opt_realizations, asymmetric_block_values_cents);
    let sto_prob = ClosureProblem::from_requirements(sto_weights, &prec).expect("sto pit problem");
    let sto_pit = solve(&sto_prob).expect("solve stochastic pit");

    assert_ne!(
        det_pit.in_pit(),
        sto_pit.in_pit(),
        "asymmetric downside risk should cause SAA pit to differ from deterministic mean-grade pit"
    );
    assert!(
        sto_pit.pit_size() < det_pit.pit_size(),
        "stochastic pit (size {}) should avoid high-variance right-lobe pushback taken by deterministic pit (size {})",
        sto_pit.pit_size(),
        det_pit.pit_size()
    );

    // 5. Evaluate paired out-of-sample VSS on n_eval = 250 disjoint realizations.
    let cal_rec = ReconciliationCalibrationRecord {
        evidence_cut_id: "cut-m5-p12".into(),
        reconciled_periods: 12,
        applied_factor_bps,
    };
    let req = StochasticVssRequest {
        det_plan_id: "plan-det-mean-v1".into(),
        sto_plan_id: "plan-sto-saa-v1".into(),
        opt_set_id: "strata-sgs-opt-40".into(),
        eval_set_id: "strata-sgs-eval-250".into(),
        conf_bps: 9_500,
        calibration_record: Some(cal_rec),
        det_opt_values_scaled: evaluate_pit_on_realizations(
            det_pit.in_pit(),
            &opt_realizations,
            asymmetric_block_values_cents,
        ),
        sto_opt_values_scaled: evaluate_pit_on_realizations(
            sto_pit.in_pit(),
            &opt_realizations,
            asymmetric_block_values_cents,
        ),
        det_eval_values_scaled: evaluate_pit_on_realizations(
            det_pit.in_pit(),
            &eval_realizations,
            asymmetric_block_values_cents,
        ),
        sto_eval_values_scaled: evaluate_pit_on_realizations(
            sto_pit.in_pit(),
            &eval_realizations,
            asymmetric_block_values_cents,
        ),
    };
    let eval = evaluate_stochastic_lom_vss(&req).expect("evaluate out-of-sample VSS");
    assert!(
        eval.vss_certificate.vss_oos_lo_scaled > 0,
        "expected strictly positive OOS VSS 95% CI lower bound, got [{}, {}] (mean={})",
        eval.vss_certificate.vss_oos_lo_scaled,
        eval.vss_certificate.vss_oos_hi_scaled,
        eval.vss_oos_mean_scaled
    );
    assert_eq!(eval.policy, StochasticPlanPolicy::StochasticRecommended);
    assert!(!eval.execution_authorized());

    // Replay determinism check: exact same digest_hex on second call.
    let eval_replay = evaluate_stochastic_lom_vss(&req).expect("replay VSS");
    assert_eq!(eval.digest_hex, eval_replay.digest_hex);

    // 6. Seal FMT-PCERT-1 PlanCertificate carrying SaaGap + VssCertificate + Calibrated status
    //    and verify offline via fmine-verify!
    let bias_bps = (dom1_post.posterior_mean * 10_000.0).round() as i32;
    let meta = PlanCertMetadata {
        plan_id: "plan-sto-saa-v1".into(),
        horizon: PlanHorizon::Strategic,
        code_revision: "bd-270-test".into(),
        opt_set_id: "strata-sgs-opt-40".into(),
        currency_code: "USD".into(),
        value_scale_denominator: 100,
        saa: None,
        vss: None,
        calibration: PlanCalibrationStatus::Calibrated {
            ledger_ref: "touchstone-cut-m5-p12".into(),
            n_resolved: 12,
            cov80_bps: 8_333,
            bias_bps,
        },
        inputs: vec![InputDigest::new(
            "strata_sgs_eval_set",
            "strata_eval_250.bin",
            sha256(b"strata-sgs-eval-250-calibrated"),
        )],
        extra_refusal_codes: vec![],
    }
    .with_stochastic_vss(&eval);

    let plan_cert = certify_ultimate_pit(&meta, &sto_prob, &sto_pit)
        .expect("seal FMT-PCERT-1 with SaaGap and VssCertificate");
    assert_eq!(plan_cert.color, PlanColor::Validated);
    assert_eq!(plan_cert.saa, Some(eval.sto_saa_gap.clone()));
    assert_eq!(plan_cert.vss, Some(eval.vss_certificate.clone()));
    assert!(!plan_cert.reserve_disclosure_claim);
    assert!(!plan_cert.execution_authorized);
    assert!(!plan_cert.geotechnical_signoff);
    assert!(!plan_cert.regulatory_compliance_claim);

    let tmp = TempDir::new("plancert");
    let cert_path = tmp.path().join("sto_lom.pcert");
    let cert_bytes = plan_cert.to_bytes().expect("encode FMT-PCERT-1");
    fs::write(&cert_path, &cert_bytes).expect("write FMT-PCERT-1");

    let verified = verify_plan_cert_file(&cert_path, None).expect("offline verify_plan_cert_file");
    assert_eq!(verified.certificate_digest, plan_cert.certificate_digest);
    assert_eq!(verified.vss, Some(eval.vss_certificate));

    // Tamper check: flip 1 bit inside payload -> VerifyError::Tamper (exit 8).
    let mut tampered = cert_bytes;
    let mid = tampered.len() / 2;
    tampered[mid] ^= 0x01;
    let tamper_path = tmp.path().join("sto_lom_tampered.pcert");
    fs::write(&tamper_path, &tampered).expect("write tampered FMT-PCERT-1");
    let err = verify_plan_cert_file(&tamper_path, None).unwrap_err();
    assert!(matches!(err, VerifyError::Tamper { .. }));
    assert_eq!(err.exit_code(), 8);
}

#[test]
fn test_bd270_guard_push4_refusals_and_push5_linear_payoff_advisory_control() {
    let cal_factor = 0.92_f64;
    let opt_realizations = simulate_strata_ore_grades(301, 40, cal_factor);
    let eval_realizations = simulate_strata_ore_grades(402, 250, cal_factor);
    let prec = pit_precedence();

    // Linear payoff control: by linearity of expectation, E[v(g)] == v(E[g]), so deterministic
    // mean-grade pit is optimal (or differs at zero true VSS -> CI includes 0 -> G-PUSH-5 advisory).
    let mean_g = mean_grades(&opt_realizations);
    let det_prob =
        ClosureProblem::from_requirements(linear_block_values_cents(&mean_g).to_vec(), &prec)
            .expect("det linear pit");
    let det_pit = solve(&det_prob).expect("solve det linear pit");

    // Perturb a candidate alternative pit (drop one boundary block if taken) so we compare two
    // distinct plans under linear payoff where stochastic plan does not beat deterministic OOS.
    let mut alt_in_pit = det_pit.in_pit().to_vec();
    if let Some(last_ore) = (4..8).rfind(|&b| alt_in_pit[b]) {
        alt_in_pit[last_ore] = false;
    }

    let req = StochasticVssRequest {
        det_plan_id: "plan-det-linear".into(),
        sto_plan_id: "plan-alt-linear".into(),
        opt_set_id: "lin-opt-40".into(),
        eval_set_id: "lin-eval-250".into(),
        conf_bps: 9_500,
        calibration_record: None,
        det_opt_values_scaled: evaluate_pit_on_realizations(
            det_pit.in_pit(),
            &opt_realizations,
            linear_block_values_cents,
        ),
        sto_opt_values_scaled: evaluate_pit_on_realizations(
            &alt_in_pit,
            &opt_realizations,
            linear_block_values_cents,
        ),
        det_eval_values_scaled: evaluate_pit_on_realizations(
            det_pit.in_pit(),
            &eval_realizations,
            linear_block_values_cents,
        ),
        sto_eval_values_scaled: evaluate_pit_on_realizations(
            &alt_in_pit,
            &eval_realizations,
            linear_block_values_cents,
        ),
    };
    let eval = evaluate_stochastic_lom_vss(&req).expect("evaluate linear control");
    assert!(
        eval.vss_certificate.vss_oos_lo_scaled <= 0,
        "linear control should not yield strictly positive OOS VSS CI (got lo={})",
        eval.vss_certificate.vss_oos_lo_scaled
    );
    assert_eq!(
        eval.policy,
        StochasticPlanPolicy::DeterministicDefaultStochasticAdvisory,
        "G-PUSH-5 must default to deterministic plan when OOS VSS CI includes or falls below 0"
    );

    // G-PUSH-4 violation #1: eval_set_id == opt_set_id refused with FMINE-REF-205.
    let mut same_set = req.clone();
    same_set.eval_set_id = same_set.opt_set_id.clone();
    assert_eq!(
        evaluate_stochastic_lom_vss(&same_set).unwrap_err().code,
        "FMINE-REF-205"
    );

    // G-PUSH-4 violation #2: n_eval == 199 < 200 refused with FMINE-REF-205.
    let mut under_200 = req.clone();
    under_200.det_eval_values_scaled.truncate(199);
    under_200.sto_eval_values_scaled.truncate(199);
    assert_eq!(
        evaluate_stochastic_lom_vss(&under_200).unwrap_err().code,
        "FMINE-REF-205"
    );

    // G-PUSH-4 violation #3: unpaired eval-set arrays refused with FMINE-REF-205.
    let mut unpaired = req;
    unpaired.sto_eval_values_scaled.pop();
    assert_eq!(
        evaluate_stochastic_lom_vss(&unpaired).unwrap_err().code,
        "FMINE-REF-205"
    );
}
