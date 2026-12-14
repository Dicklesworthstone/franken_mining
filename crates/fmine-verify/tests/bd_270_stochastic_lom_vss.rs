//! Cross-subsystem acceptance test for `BD-270` (`WP-19`, plan §15.2 & §15.9):
//! Strata conditional SGS realizations (disjoint `opt_set` n=40 & `eval_set` n=250) calibrated by
//! M2–M5 Touchstone hierarchical reconciliation (-8% seeded bias over 12 months) -> Pushback
//! deterministic mean-grade pit vs SAA pit under asymmetric mill-shortfall penalty ->
//! `evaluate_stochastic_lom_vss` (`G-PUSH-4`, `G-PUSH-5`) -> `FMT-PCERT-1` -> offline `fmine-verify`.

#![allow(clippy::expect_used, clippy::unwrap_used)]

use std::fs;
use std::path::{Path, PathBuf};

use ed25519_dalek::{Signer, SigningKey};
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
    Draw, PairedVss, PlanPayoffs, ReconciliationCalibrationRecord, StochasticPlanPolicy,
    StochasticVssRequest, VssDesign, evaluate_stochastic_lom_vss,
};
use fmine_recon::bias::{
    BiasObservation, BiasTargetKind, HierarchicalBiasRequest, MiningSourceKind, NodeBiasSpec,
    StandaloneNodePrior, fit_hierarchical_bias_posteriors,
};
use fmine_units::Qty;
use fmine_verify::checks::{VerifyError, verify_plan_cert_file};

struct TempDir(PathBuf);
impl TempDir {
    fn new(tag: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("fmine-bd270-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("mkdir");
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

/// 8-block 2D cross-section: Bench 0 overburden (0..4) + Bench 1 ore (4..8) with 45° slope precedence.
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

fn strata_key(partition: u32, realization: u32) -> RngKey {
    RngKey {
        seed_root: 0xBD27_0001,
        partition,
        domain: 1,
        var_group: 1,
        realization,
        brick: 0,
    }
}

fn simulate_strata_ore_grades(partition: u32, n: u32, cal_factor: f64) -> Vec<[f64; 4]> {
    let model = Model::new(
        Qty::new(0.05),
        vec![Structure {
            shape: Shape::Spherical,
            sill: Qty::new(0.95),
            ranges: Ranges {
                major_m: Qty::new(35.0),
                semi_m: Qty::new(35.0),
                minor_m: Qty::new(20.0),
            },
            rotation: Rotation::NONE,
        }],
    )
    .expect("model");
    let search = Search {
        radii: Ranges {
            major_m: Qty::new(80.0),
            semi_m: Qty::new(80.0),
            minor_m: Qty::new(40.0),
        },
        rotation: Rotation::NONE,
        min_samples: 0,
        max_samples: 16,
    };
    let sk = SkParams::new(model, search, GaussianMean(Qty::new(0.0))).expect("sk");
    let conditioning = vec![
        ConditioningPoint {
            pos_m: [0.5, 0.0, 0.0].map(Qty::new),
            value: Qty::new(0.55),
        },
        ConditioningPoint {
            pos_m: [9.5, 0.0, 0.0].map(Qty::new),
            value: Qty::new(0.50),
        },
        ConditioningPoint {
            pos_m: [58.0, 0.0, 0.0].map(Qty::new),
            value: Qty::new(0.65),
        },
    ];
    let targets = [
        [0.0, 0.0, 0.0].map(Qty::new),
        [10.0, 0.0, 0.0].map(Qty::new),
        [20.0, 0.0, 0.0].map(Qty::new),
        [30.0, 0.0, 0.0].map(Qty::new),
    ];
    (0..n)
        .map(|r| {
            let cfg = SgsConfig {
                sk: sk.clone(),
                rng_key: strata_key(partition, r),
            };
            let sim = sgs_simulate(&cfg, &conditioning, &targets).expect("sgs");
            let mut grades = [0.0_f64; 4];
            for (i, &y) in sim.values.iter().enumerate() {
                grades[i] = 1.65 * det::exp(0.62 * y.value()) * cal_factor;
            }
            grades
        })
        .collect()
}

fn asymmetric_block_values_cents(grades_gt: &[f64; 4]) -> [i64; 8] {
    let mut vals = [-4_500_i64; 8];
    for i in 0..4 {
        let g = grades_gt[i];
        let v_usd = if g >= 1.45 {
            110.0 * (g - 0.85).min(2.6)
        } else {
            -280.0
        };
        vals[4 + i] = (v_usd * 100.0).round() as i64;
    }
    vals
}

fn linear_block_values_cents(grades_gt: &[f64; 4]) -> [i64; 8] {
    let mut vals = [-4_500_i64; 8];
    for i in 0..4 {
        vals[4 + i] = ((70.0 * grades_gt[i] - 55.0) * 100.0).round() as i64;
    }
    vals
}

fn eval_pit(in_pit: &[bool], reals: &[[f64; 4]], payoff: fn(&[f64; 4]) -> [i64; 8]) -> Vec<i128> {
    reals
        .iter()
        .map(|g| {
            in_pit
                .iter()
                .zip(payoff(g))
                .filter(|&(&taken, _)| taken)
                .map(|(_, v)| i128::from(v))
                .sum()
        })
        .collect()
}

fn mean_grades(reals: &[[f64; 4]]) -> [f64; 4] {
    let mut m = [0.0_f64; 4];
    for r in reals {
        for i in 0..4 {
            m[i] += r[i];
        }
    }
    for v in &mut m {
        *v /= reals.len() as f64;
    }
    m
}

fn mean_block_values(reals: &[[f64; 4]], payoff: fn(&[f64; 4]) -> [i64; 8]) -> Vec<i64> {
    let mut sums = [0_i128; 8];
    for g in reals {
        for (s, v) in sums.iter_mut().zip(payoff(g)) {
            *s += i128::from(v);
        }
    }
    sums.iter()
        .map(|&s| (s / reals.len() as i128) as i64)
        .collect()
}

#[test]
fn test_bd270_calibrated_strata_stochastic_lom_vss_and_plancert_verify() {
    compare_pits("calibrated");
}

#[test]
fn biased_and_underdispersed_ensembles_trip_before_recommendation() {
    for arm in ["narrow", "biased"] {
        compare_pits(arm);
    }
}

fn compare_pits(arm: &str) {
    let start = std::time::Instant::now();
    // 1. M2–M5 Touchstone reconciliation recovering seeded -8% Strata resource bias.
    let (true_bias, obs_sd) = (-0.08_f64, 0.015_f64);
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
            terms: vec![("strata_dom_1".into(), Qty::new(1.0))],
            observed: Qty::new(true_bias + obs_sd * std_normal(&mut rng)),
            obs_sd: Qty::new(obs_sd),
        })
        .collect();
    let bias_res = fit_hierarchical_bias_posteriors(&HierarchicalBiasRequest {
        evidence_cut_id: "cut-m5-p12".into(),
        surprise_alarm_active: false,
        confidence_level: Qty::new(0.90),
        groups: vec![],
        nodes: vec![NodeBiasSpec {
            node_id: "strata_dom_1".into(),
            source: MiningSourceKind::OpenPit,
            target: BiasTargetKind::InSituMetal,
            group_id: None,
            standalone_prior: Some(StandaloneNodePrior {
                mean: Qty::new(0.0),
                std_dev: Qty::new(0.15),
            }),
            refclass_id: None,
        }],
        observations,
    })
    .expect("fit bias");
    let dom1 = bias_res.node_posterior("strata_dom_1").expect("dom1");
    assert!((dom1.posterior_mean.value() - true_bias).abs() <= 0.015);
    let cal_factor = 1.0 + dom1.posterior_mean.value();
    let applied_factor_bps = (cal_factor * 10_000.0).round() as u32;
    assert!((9_000..=9_400).contains(&applied_factor_bps));

    // 2. Disjoint Strata SGS realization sets + deterministic vs SAA pits.
    let mut opt = simulate_strata_ore_grades(101, 40, cal_factor);
    let mut eval_set = simulate_strata_ore_grades(202, 250, cal_factor);
    // DESIGN (bd-n9k9). Freeze the forecast error before solving either pit.
    // All arms face identical independent worlds at the seeded factor.
    let center = mean_grades(&opt);
    for grades in opt.iter_mut().chain(&mut eval_set) {
        for (g, mu) in grades.iter_mut().zip(center) {
            *g = match arm {
                "narrow" => mu + 0.6 * (*g - mu),
                "biased" => *g + 1.0,
                _ => *g,
            };
        }
    }
    let prec = pit_precedence();
    let det_prob = ClosureProblem::from_requirements(
        asymmetric_block_values_cents(&mean_grades(&opt)).to_vec(),
        &prec,
    )
    .expect("det prob");
    let det_pit = solve(&det_prob).expect("det pit");
    let sto_prob = ClosureProblem::from_requirements(
        mean_block_values(&opt, asymmetric_block_values_cents),
        &prec,
    )
    .expect("sto prob");
    let sto_pit = solve(&sto_prob).expect("sto pit");
    if arm == "calibrated" {
        assert_ne!(det_pit.in_pit(), sto_pit.in_pit());
        assert!(sto_pit.pit_size() < det_pit.pit_size());
    }
    // Exhaust the 256 candidate closures independently of the solver.
    let oracle = |values: &[i64]| {
        (0..256u32)
            .filter(|mask| {
                prec.iter().enumerate().all(|(i, deps)| {
                    mask & (1 << i) == 0 || deps.iter().all(|d| mask & (1 << d) != 0)
                })
            })
            .map(|mask| {
                values
                    .iter()
                    .enumerate()
                    .filter(|(i, _)| mask & (1 << i) != 0)
                    .map(|(_, v)| v)
                    .sum::<i64>()
            })
            .max()
            .unwrap()
    };
    assert_eq!(
        det_pit.value(),
        oracle(&asymmetric_block_values_cents(&mean_grades(&opt)))
    );
    assert_eq!(
        sto_pit.value(),
        oracle(&mean_block_values(&opt, asymmetric_block_values_cents))
    );
    let truth = simulate_strata_ore_grades(303, 400, 1.0 + true_bias);

    // 3. Out-of-sample VSS evaluation + bitwise replay identity.
    let req = StochasticVssRequest {
        det_plan_id: "plan-det-mean-v1".into(),
        sto_plan_id: "plan-sto-saa-v1".into(),
        opt_set_id: "strata-sgs-opt-40".into(),
        eval_set_id: "strata-sgs-eval-250".into(),
        conf_bps: 9_500,
        calibration_record: Some(ReconciliationCalibrationRecord {
            evidence_cut_id: "cut-m5-p12".into(),
            reconciled_periods: 12,
            applied_factor_bps,
        }),
        det_opt_values_scaled: eval_pit(det_pit.in_pit(), &opt, asymmetric_block_values_cents),
        sto_opt_values_scaled: eval_pit(sto_pit.in_pit(), &opt, asymmetric_block_values_cents),
        det_eval_values_scaled: eval_pit(
            det_pit.in_pit(),
            &eval_set,
            asymmetric_block_values_cents,
        ),
        sto_eval_values_scaled: eval_pit(
            sto_pit.in_pit(),
            &eval_set,
            asymmetric_block_values_cents,
        ),
    };
    let eval = evaluate_stochastic_lom_vss(&req).expect("vss");
    if arm == "calibrated" {
        assert!(eval.vss_certificate.vss_oos_lo_scaled > 0);
        assert!(eval.positive_interval());
    }
    assert!(!eval.execution_authorized());
    assert_eq!(
        eval.digest_hex,
        evaluate_stochastic_lom_vss(&req)
            .expect("replay")
            .digest_hex
    );

    // 4. Seal FMT-PCERT-1 PlanCertificate and verify offline via fmine-verify (+ 1-bit tamper exit 8).
    let worlds = |partition, samples: &[[f64; 4]]| {
        samples
            .iter()
            .enumerate()
            .map(|(i, grades)| Draw {
                stream: strata_key(partition, i as u32),
                world_sha256: sha256(&grades.map(f64::to_le_bytes).concat()),
                scenario_sha256: sha256(b"asymmetric mill shortfall in cents"),
                support_value_scaled: (grades.iter().sum::<f64>() * 250_000.0).round() as i128,
            })
            .collect()
    };
    let calibration = bias_res.update_event.digest_hex.as_bytes();
    let design = VssDesign {
        origin: "fmine-geostat/sgs".into(),
        inputs_sha256: sha256(include_bytes!("bd_270_stochastic_lom_vss.rs")),
        support_sha256: sha256(b"one period, four equal ore blocks, mean grade in millionths g/t"),
        discounts_sha256: sha256(b"single undiscounted pit"),
        horizon: PlanHorizon::Strategic,
        calibration: req.calibration_record.clone().unwrap(),
        calibration_sha256: sha256(calibration),
        conf_bps: req.conf_bps,
        opt_set_id: req.opt_set_id.clone(),
        eval_set_id: req.eval_set_id.clone(),
        optimization: worlds(101, &opt),
        evaluation: worlds(202, &eval_set),
        truth: worlds(303, &truth),
    };
    let mut copied = design.clone();
    copied.eval_set_id.push_str("-renamed");
    copied.evaluation[10].world_sha256 = copied.optimization[2].world_sha256;
    let overlap = copied.bytes().unwrap_err();
    assert_eq!(overlap.code, "FMINE-REF-205");
    let design_bytes = design.bytes().unwrap();
    let mut meta = PlanCertMetadata {
        plan_id: "plan-sto-saa-v1".into(),
        horizon: PlanHorizon::Strategic,
        code_revision: "bd-270-test".into(),
        opt_set_id: "strata-sgs-opt-40".into(),
        currency_code: "USD".into(),
        value_scale_denominator: 100,
        saa: None,
        vss: None,
        calibration: PlanCalibrationStatus::Calibrated {
            ledger_ref: bias_res.update_event.evidence_cut_id.clone(),
            n_resolved: 12,
            cov80_bps: 8_333,
            bias_bps: (dom1.posterior_mean.value() * 10_000.0).round() as i32,
        },
        inputs: vec![
            InputDigest::new("vss_design", "design.bin", sha256(&design_bytes)),
            InputDigest::new("reconciliation", "posterior.txt", sha256(calibration)),
        ],
        extra_refusal_codes: vec![],
    };
    let sto = certify_ultimate_pit(&meta, &sto_prob, &sto_pit).unwrap();
    meta.plan_id.clone_from(&req.det_plan_id);
    let det = certify_ultimate_pit(&meta, &det_prob, &det_pit).unwrap();
    let keyed = |plan_digest, training: &[i128], held_out: &[i128], pit: &[bool]| PlanPayoffs {
        plan_digest,
        optimization: design
            .optimization
            .iter()
            .copied()
            .zip(training.iter().copied())
            .collect(),
        evaluation: design
            .evaluation
            .iter()
            .copied()
            .zip(held_out.iter().copied())
            .collect(),
        truth: design
            .truth
            .iter()
            .copied()
            .zip(eval_pit(pit, &truth, asymmetric_block_values_cents))
            .collect(),
    };
    let paired = PairedVss::evaluate(
        &design,
        calibration,
        &det,
        &keyed(
            det.certificate_digest,
            &req.det_opt_values_scaled,
            &req.det_eval_values_scaled,
            det_pit.in_pit(),
        ),
        &sto,
        &keyed(
            sto.certificate_digest,
            &req.sto_opt_values_scaled,
            &req.sto_eval_values_scaled,
            sto_pit.in_pit(),
        ),
    )
    .expect("keyed opt and held-out draws");
    assert_eq!(paired.result(), &eval);
    let signer = SigningKey::from_bytes(&[27; 32]);
    let signature = signer.sign(paired.evidence()).to_bytes();
    let signed = paired
        .verify_signature(signer.verifying_key().to_bytes(), signature)
        .unwrap();
    let check = signed.ensemble_check().unwrap();
    let monitor_us = start.elapsed().as_micros();
    let policy = signed.policy();
    assert_eq!(check.worlds, 400);
    assert_eq!(check.monitor_passed, arm == "calibrated", "{arm} {check:?}");
    if arm == "calibrated" {
        assert!(check.truth_lo_scaled > 0);
        assert_eq!(policy, StochasticPlanPolicy::StochasticRecommended);
    } else {
        assert_eq!(
            policy,
            StochasticPlanPolicy::DeterministicDefaultStochasticAdvisory
        );
    }
    // Independent tally from block membership changes, one whole-world
    // residual per row. A paired bootstrap resamples these complete shocks.
    let deltas = |rows: &[[f64; 4]]| {
        rows.iter()
            .map(|grades| {
                asymmetric_block_values_cents(grades)
                    .iter()
                    .enumerate()
                    .map(|(i, v)| {
                        (i128::from(sto_pit.in_pit()[i]) - i128::from(det_pit.in_pit()[i]))
                            * i128::from(*v)
                    })
                    .sum::<i128>()
            })
            .collect::<Vec<_>>()
    };
    let mean = |d: &[i128]| (d.iter().sum::<i128>() as f64 / d.len() as f64).round() as i128;
    let held_out = deltas(&eval_set);
    let observed = deltas(&truth);
    let sample_residual = mean(&held_out) - eval.vss_oos_mean_scaled;
    let truth_residual = mean(&observed) - check.truth_mean_scaled;
    assert_eq!((sample_residual, truth_residual), (0, 0));
    assert_eq!(eval.optimism_scaled, mean(&deltas(&opt)) - mean(&held_out));
    let mut resample = PhiloxStream::new(strata_key(404, 0));
    let mut totals: Vec<i128> = (0..512)
        .map(|_| {
            (0..observed.len())
                .map(|_| {
                    let i = (u128::from(resample.next_u64()) * observed.len() as u128) >> 64;
                    observed[i as usize]
                })
                .sum()
        })
        .collect();
    totals.sort_unstable();
    if arm == "calibrated" {
        assert!(totals[12] > 0);
    }
    let tmp = TempDir::new(arm);
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let series = |values: &[i128]| {
        values
            .iter()
            .map(|v| format!("{:.2}", *v as f64 / 100.0))
            .collect::<Vec<_>>()
            .join(";")
    };
    let worksheet = tmp.path().join("plans.toml");
    fs::write(
        &worksheet,
        format!(
            r#"schema = "fmine.plan-refractory.v1"
block_id = "block"
grade_opt = "0.145"
arsenic_ppm = 420
parcel_id = "parcel"
sulfur_basis = "mass_fraction"
total_sulfur_value = "0.09"
power_price_usd_per_kwh = "0.08"
ore_mining_cost_usd_per_t = 3
waste_mining_cost_usd_per_t = 2
ore_tsf_sustaining_usd_per_t = 1
waste_tsf_sustaining_usd_per_t = 0
study_id = "{arm}"
discount_rate = 0
reconciliation_calibrated = "false"
[[candidate_plan]]
plan_id = "base"
is_deterministic_mean_plan = "true"
realizations_semicolon_csv = "{}"
[[candidate_plan]]
plan_id = "candidate"
is_deterministic_mean_plan = "false"
realizations_semicolon_csv = "{}"
"#,
            series(&req.det_eval_values_scaled),
            series(&req.sto_eval_values_scaled)
        ),
    )
    .unwrap();
    let args = [
        "--json",
        "plan",
        "refractory",
        "--input",
        worksheet.to_str().unwrap(),
    ]
    .map(String::from);
    let (output, cli_exit) = fmine_cli::run(&args, &root);
    assert_eq!(cli_exit, 0, "{output}");
    assert!(
        output.contains("\"comparison_scope\":\"in_sample_descriptive\"")
            && output.contains("\"realization_count\":250")
    );
    assert!(!output.contains("stochastic_recommended"));
    eprintln!(
        "synthetic arm={arm} seed=0xBD270001 splits=101/202/303 bootstrap=404 opt=40 eval=250 truth=400 design={} first_overlap={overlap:?} det={} sto={} opt_gaps={:?}/{:?} evaluation={:?} optimism={} truth={check:?} bootstrap95_totals={}/{} residuals={sample_residual}/{truth_residual} monitor_us={monitor_us} policy={} cli={cli_exit}",
        sha256(&design_bytes).to_hex(),
        det.certificate_digest.to_hex(),
        sto.certificate_digest.to_hex(),
        det.opt_gap_numerator,
        sto.opt_gap_numerator,
        eval.vss_certificate,
        eval.optimism_scaled,
        totals[12],
        totals[499],
        policy.as_str()
    );
    fs::write(tmp.path().join("design.bin"), &design_bytes).unwrap();
    fs::write(tmp.path().join("posterior.txt"), calibration).unwrap();
    let pairs_path = tmp.path().join("vss-pairs.bin");
    fs::write(&pairs_path, signed.evidence()).unwrap();
    meta.plan_id.clone_from(&req.sto_plan_id);
    let meta = meta.with_stochastic_vss(signed);
    if arm != "calibrated" {
        let refused = certify_ultimate_pit(&meta, &sto_prob, &sto_pit).unwrap_err();
        assert_eq!(refused.code, "FMINE-REF-205");
        eprintln!(
            "synthetic arm={arm} publication={refused:?} elapsed_us={}",
            start.elapsed().as_micros()
        );
        return;
    }
    let plan_cert = certify_ultimate_pit(&meta, &sto_prob, &sto_pit).expect("seal plancert");
    assert_eq!(plan_cert.color, PlanColor::Validated);
    assert_eq!(plan_cert.saa, Some(eval.sto_saa_gap.clone()));
    assert_eq!(plan_cert.vss, Some(eval.vss_certificate.clone()));
    assert!(
        !plan_cert.reserve_disclosure_claim
            && !plan_cert.execution_authorized
            && !plan_cert.geotechnical_signoff
            && !plan_cert.regulatory_compliance_claim
    );

    let cert_path = tmp.path().join("sto_lom.pcert");
    let cert_bytes = plan_cert.to_bytes().expect("encode");
    fs::write(&cert_path, &cert_bytes).expect("write");
    let verify = || {
        std::process::Command::new(env!("CARGO_BIN_EXE_fmine-verify"))
            .arg("plancert")
            .arg(&cert_path)
            .arg("--inputs-dir")
            .arg(tmp.path())
            .output()
            .unwrap()
            .status
            .code()
            .unwrap()
    };
    assert_eq!(verify(), 0);
    let mut changed = design.clone();
    changed.truth.swap(0, 1);
    fs::write(tmp.path().join("design.bin"), changed.bytes().unwrap()).unwrap();
    assert_eq!(verify(), 8);
    fs::write(tmp.path().join("design.bin"), &design_bytes).unwrap();
    eprintln!(
        "synthetic arm={arm} cert={} offline=0 membership_mutation=8 elapsed_us={}",
        plan_cert.certificate_digest.to_hex(),
        start.elapsed().as_micros()
    );
    let verified = verify_plan_cert_file(&cert_path, None).expect("offline verify");
    assert_eq!(verified.certificate_digest, plan_cert.certificate_digest);
    assert_eq!(verified.vss, Some(eval.vss_certificate));
    assert_eq!(
        verify_plan_cert_file(&cert_path, Some(tmp.path())).unwrap(),
        verified
    );
    fs::write(pairs_path, b"substituted pairs").unwrap();
    assert_eq!(
        verify_plan_cert_file(&cert_path, Some(tmp.path()))
            .unwrap_err()
            .exit_code(),
        8
    );

    let mut tampered = cert_bytes;
    let mid = tampered.len() / 2;
    tampered[mid] ^= 0x01;
    let tamper_path = tmp.path().join("sto_lom_tampered.pcert");
    fs::write(&tamper_path, &tampered).expect("write tampered");
    let err = verify_plan_cert_file(&tamper_path, None).unwrap_err();
    assert!(matches!(err, VerifyError::Tamper { .. }) && err.exit_code() == 8);
}

#[test]
fn test_bd270_guard_push4_refusals_and_push5_linear_payoff_advisory_control() {
    let opt = simulate_strata_ore_grades(301, 40, 0.92);
    let eval_set = simulate_strata_ore_grades(402, 250, 0.92);
    let det_prob = ClosureProblem::from_requirements(
        linear_block_values_cents(&mean_grades(&opt)).to_vec(),
        &pit_precedence(),
    )
    .expect("det linear");
    let det_pit = solve(&det_prob).expect("solve linear");
    let mut alt = det_pit.in_pit().to_vec();
    if let Some(last_ore) = (4..8).rfind(|&b| alt[b]) {
        alt[last_ore] = false;
    }

    let req = StochasticVssRequest {
        det_plan_id: "plan-det-linear".into(),
        sto_plan_id: "plan-alt-linear".into(),
        opt_set_id: "lin-opt-40".into(),
        eval_set_id: "lin-eval-250".into(),
        conf_bps: 9_500,
        calibration_record: None,
        det_opt_values_scaled: eval_pit(det_pit.in_pit(), &opt, linear_block_values_cents),
        sto_opt_values_scaled: eval_pit(&alt, &opt, linear_block_values_cents),
        det_eval_values_scaled: eval_pit(det_pit.in_pit(), &eval_set, linear_block_values_cents),
        sto_eval_values_scaled: eval_pit(&alt, &eval_set, linear_block_values_cents),
    };
    let eval = evaluate_stochastic_lom_vss(&req).expect("linear control");
    assert!(eval.vss_certificate.vss_oos_lo_scaled <= 0);
    assert!(!eval.positive_interval());

    let mut same_set = req.clone();
    same_set.eval_set_id = same_set.opt_set_id.clone();
    assert_eq!(
        evaluate_stochastic_lom_vss(&same_set).unwrap_err().code,
        "FMINE-REF-205"
    );

    let mut under_200 = req.clone();
    under_200.det_eval_values_scaled.truncate(199);
    under_200.sto_eval_values_scaled.truncate(199);
    assert_eq!(
        evaluate_stochastic_lom_vss(&under_200).unwrap_err().code,
        "FMINE-REF-205"
    );

    let mut unpaired = req;
    unpaired.sto_eval_values_scaled.pop();
    assert_eq!(
        evaluate_stochastic_lom_vss(&unpaired).unwrap_err().code,
        "FMINE-REF-205"
    );
}
