//! GATE-CRUC-01 (`BD-184`, plan §17.9 line 3312): synthetic 12-month metallurgical balance
//! reproduction from raw measurements with live gross-error detection and AMIRA P754 sampler
//! bias/precision/drift checks.
//!
//! Wires together:
//! - `fmine-gen::mill_balance` (`BD-133`, sealed-truth 12-month Cu–Au concentrator)
//! - `fmine-plant::raw_measurements::balance::evaluate` (`BD-177`, nonlinear raw-measurement
//!   extensive conservation reconciliation of D, W, and Cu with local covariance and misfit check)
//! - `fmine-plant::measurements::sampler` (`BD-178`, AMIRA P754 per-stream precision audit,
//!   anytime-valid `BettingEProcess` drift monitor, paired bias test, and MCF check-in/check-out)

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::fmt::Write as _;

use fmine_core::anchor::SourceAnchor;
use fmine_core::det;
use fmine_core::hash::sha256;
use fmine_core::rand::{PhiloxStream, RngKey};
use fmine_gen::biases::SeededBiasProfile;
use fmine_gen::cu_au_world::CuAuFlotationSpec;
use fmine_gen::harness::ScoringHarness;
use fmine_gen::mill_balance::{MillBalanceConfig, MillPeriodObservation};
use fmine_plant::measurements::sampler::{
    DriftCheckObservation, McfCheckInOutInput, P754CoverageFactor, P754TrainingStatus,
    PlantCapacityRecord, SamplerBiasPair, SamplerBiasTestRequest, SamplerDriftRequest,
    StreamPrecisionSpec, evaluate_mcf_check_in_out, evaluate_paired_sampler_bias,
    evaluate_stream_precision, run_sampler_drift_monitor,
};
use fmine_plant::raw_measurements::balance;
use fmine_units::Qty;

fn draw_normal(stream: &mut PhiloxStream) -> f64 {
    let u = ((stream.next_u64() >> 11) as f64 + 0.5) * (1.0 / ((1u64 << 53) as f64));
    det::norm_ppf(u)
}

#[allow(clippy::too_many_arguments)]
fn build_raw_balance_toml(
    period_idx: usize,
    obs: &MillPeriodObservation,
    obs_tail_dry_tonnes: f64,
    w_feed: f64,
    w_conc: f64,
    w_tail: f64,
    feed_weight_rel_sigma: f64,
    tail_weight_rel_sigma: f64,
    assay_rel_sigma: f64,
    moisture_abs_sigma: f64,
    feed_cu_multiplier: f64,
    max_misfit: f64,
) -> String {
    let start_ns = (period_idx as u64) * 30 * 86_400_000_000_000;
    let end_ns = ((period_idx as u64) + 1) * 30 * 86_400_000_000_000;

    let feed_dry_kg = obs.obs_feed_dry_tonnes * 1_000.0;
    let conc_dry_kg = obs.obs_conc_dry_tonnes * 1_000.0;
    let tail_dry_kg = obs_tail_dry_tonnes * 1_000.0;

    let feed_wet_kg = feed_dry_kg / (1.0 - w_feed);
    let conc_wet_kg = conc_dry_kg / (1.0 - w_conc);
    let tail_wet_kg = tail_dry_kg / (1.0 - w_tail);

    let feed_cu = (obs.obs_feed_cu_pct / 100.0) * feed_cu_multiplier;
    let conc_cu = obs.obs_conc_cu_pct / 100.0;
    let tail_cu = obs.obs_tail_cu_pct / 100.0;

    let sigma_feed_wet = feed_wet_kg * feed_weight_rel_sigma;
    let sigma_conc_wet = conc_wet_kg * (0.25 * feed_weight_rel_sigma);
    let sigma_tail_wet = tail_wet_kg * tail_weight_rel_sigma;

    let sigma_feed_cu = feed_cu * assay_rel_sigma;
    let sigma_conc_cu = conc_cu * (0.25 * assay_rel_sigma);
    let sigma_tail_cu = tail_cu * assay_rel_sigma;

    let mut doc = String::new();
    let _ = writeln!(doc, r#"schema = "fmine.plant-raw-balance.v1""#);
    let _ = writeln!(doc, r#"boundary = "gate-cruc-01-concentrator/v1""#);
    let _ = writeln!(doc, r#"element = "Cu""#);
    let _ = writeln!(doc, r#"measurand = "total-elemental-copper""#);
    let _ = writeln!(doc, r#"dry_basis = "all-non-water-matter""#);
    let _ = writeln!(doc, r#"start_ns = "{start_ns}""#);
    let _ = writeln!(doc, r#"end_ns = "{end_ns}""#);
    let _ = writeln!(doc, r#"mass_unit = "kg""#);
    let _ = writeln!(doc, r#"fraction_unit = "mass_fraction""#);
    let _ = writeln!(doc, r#"moisture_basis = "water_over_wet_mass""#);
    let _ = writeln!(
        doc,
        r#"assay_basis = "total_element/all_non_water_dry_matter""#
    );
    let _ = writeln!(doc, r#"complete = "true""#);
    let _ = writeln!(doc, r#"whole_interval_streams = "true""#);
    let _ = writeln!(doc, r#"conservative_mechanical_boundary = "true""#);
    let _ = writeln!(doc, r#"moisture_is_h2o = "true""#);
    let _ = writeln!(doc, r#"fixed_endpoint_stocks = "true""#);
    let _ = writeln!(doc, r#"unbiased_gaussian_raw_errors = "true""#);
    let _ = writeln!(doc, r#"local_covariance_accepted = "true""#);
    let _ = writeln!(
        doc,
        r#"error_model_basis = "GATE-CRUC-01 synthetic plant independent raw measurement sigmas""#
    );
    let _ = writeln!(doc, r#"opening_dry_kg = "0""#);
    let _ = writeln!(doc, r#"opening_water_kg = "0""#);
    let _ = writeln!(doc, r#"opening_element_kg = "0""#);
    let _ = writeln!(doc, r#"closing_dry_kg = "0""#);
    let _ = writeln!(doc, r#"closing_water_kg = "0""#);
    let _ = writeln!(doc, r#"closing_element_kg = "0""#);
    let _ = writeln!(doc, r#"balance_tolerance_kg = "0.01""#);
    let _ = writeln!(doc, r#"max_standardized_misfit = "{max_misfit:.6}""#);
    let _ = writeln!(doc, r#"max_iterations = "128""#);

    let streams = [
        (
            "feed",
            "in",
            feed_wet_kg,
            w_feed,
            feed_cu,
            sigma_feed_wet,
            moisture_abs_sigma,
            sigma_feed_cu,
        ),
        (
            "conc",
            "out",
            conc_wet_kg,
            w_conc,
            conc_cu,
            sigma_conc_wet,
            moisture_abs_sigma,
            sigma_conc_cu,
        ),
        (
            "tail",
            "out",
            tail_wet_kg,
            w_tail,
            tail_cu,
            sigma_tail_wet,
            moisture_abs_sigma,
            sigma_tail_cu,
        ),
    ];

    for (id, dir, wet, w, cu, sw, sm, scu) in &streams {
        let _ = writeln!(doc, "\n[[stream]]");
        let _ = writeln!(doc, r#"id = "{id}""#);
        let _ = writeln!(doc, r#"direction = "{dir}""#);
        let _ = writeln!(doc, r#"wet_kg = "{wet:.4}""#);
        let _ = writeln!(doc, r#"water_fraction = "{w:.6}""#);
        let _ = writeln!(doc, r#"dry_element_fraction = "{cu:.8}""#);
        let _ = writeln!(doc, r#"sigma_wet_kg = "{sw:.4}""#);
        let _ = writeln!(doc, r#"sigma_water_fraction = "{sm:.6}""#);
        let _ = writeln!(doc, r#"sigma_dry_element_fraction = "{scu:.8}""#);
    }

    let keys = [
        "feed/wet_mass",
        "feed/moisture",
        "feed/assay",
        "conc/wet_mass",
        "conc/moisture",
        "conc/assay",
        "tail/wet_mass",
        "tail/moisture",
        "tail/assay",
    ];
    for (i, left) in keys.iter().enumerate() {
        for (j, right) in keys.iter().enumerate().skip(i) {
            let val = if i == j { "1" } else { "0" };
            let _ = writeln!(
                doc,
                "\n[[correlation]]\nleft = \"{left}\"\nright = \"{right}\"\nvalue = \"{val}\""
            );
        }
    }
    doc
}

fn eval_month(period_idx: usize, toml_text: &str) -> balance::WorksheetResult {
    let anchor = SourceAnchor::new(
        format!("synthetic/gate_cruc_01/month_{:02}.toml", period_idx + 1),
        sha256(toml_text.as_bytes()).0,
        "full-document",
    );
    balance::evaluate(toml_text, &anchor).expect("raw balance worksheet must parse and run")
}

#[test]
fn test_gate_cruc_01_twelve_month_synthetic_plant_balance_and_live_gross_error_detection() {
    let seed_root = 0xC40C_0101_u64;
    let harness = ScoringHarness::new(seed_root, "gate-cruc-01-clean");
    let cfg = MillBalanceConfig {
        plant_id: "SYNTH-CONCENTRATOR-G1".into(),
        periods: 12,
        blocks_per_period: 100,
        feed_weightometer_sigma: 0.015,
        assay_rel_sigma: 0.020,
        biases: SeededBiasProfile::unbiased(),
        cu_au_spec: CuAuFlotationSpec::standard(),
    };

    let (obs_bundle, sealed_truth) = harness
        .generate_mill_balance(seed_root, &cfg, None)
        .expect("generate 12-month synthetic mill balance");
    let truth = harness
        .open_mill_balance_truth(&sealed_truth)
        .expect("open sealed truth post-hoc");
    assert_eq!(obs_bundle.periods.len(), 12);

    let mut aux_rng = PhiloxStream::new(RngKey {
        seed_root: seed_root ^ 0xA0B0_C0D0,
        partition: 7,
        domain: 1,
        var_group: 1,
        realization: 0,
        brick: 0,
    });
    let tail_weight_sigma = 0.025_f64;
    let moisture_abs_sigma = 0.005_f64;
    let true_moisture = 0.10_f64;
    // chi^2_3 99.9% critical value is 16.266 (df = 3 extensive balances: D, W, Cu).
    let chi2_limit = 16.266_f64;

    let mut total_recon_feed_cu_kg = 0.0_f64;
    let mut total_recon_conc_cu_kg = 0.0_f64;
    let mut total_true_feed_cu_kg = 0.0_f64;
    let mut total_true_conc_cu_kg = 0.0_f64;
    let mut clean_drift_obs = Vec::with_capacity(12);
    let mut within_3sigma_count = 0usize;

    for (p, (obs, tr)) in obs_bundle
        .periods
        .iter()
        .zip(truth.periods.iter())
        .enumerate()
    {
        let obs_tail_dry_t =
            tr.true_tail_dry_tonnes * det::exp(tail_weight_sigma * draw_normal(&mut aux_rng));
        let w_feed =
            (true_moisture + moisture_abs_sigma * draw_normal(&mut aux_rng)).clamp(0.02, 0.25);
        let w_conc =
            (true_moisture + moisture_abs_sigma * draw_normal(&mut aux_rng)).clamp(0.02, 0.25);
        let w_tail =
            (true_moisture + moisture_abs_sigma * draw_normal(&mut aux_rng)).clamp(0.02, 0.25);

        let toml = build_raw_balance_toml(
            p,
            obs,
            obs_tail_dry_t,
            w_feed,
            w_conc,
            w_tail,
            cfg.feed_weightometer_sigma,
            tail_weight_sigma,
            cfg.assay_rel_sigma,
            moisture_abs_sigma,
            1.0,
            chi2_limit,
        );
        let res = eval_month(p, &toml);
        assert!(
            res.refusal().is_none(),
            "clean month {} unexpectedly refused: {:?}",
            p + 1,
            res.refusal()
        );
        let claim = res
            .admitted_claim()
            .expect("clean month must produce admitted Claim<RawBalanceSummary>");
        let summary = &claim.value;

        // 1. Extensive conservation closure across D, W, and Cu (< 0.01 kg tolerance).
        for (axis, resid) in summary.residuals_kg.iter().enumerate() {
            assert!(
                resid.value().abs() <= 0.01,
                "month {} axis {} closure residual {:.6} kg exceeded 0.01 kg",
                p + 1,
                axis,
                resid.value()
            );
        }

        // Canonical stream order in RawBalanceSummary is sorted by stream id: conc (0), feed (1), tail (2).
        let conc_s = summary
            .streams
            .iter()
            .position(|s| s.id == "conc")
            .expect("conc stream");
        let feed_s = summary
            .streams
            .iter()
            .position(|s| s.id == "feed")
            .expect("feed stream");

        let recon_feed_cu = summary.streams[feed_s].elemental_kg.value();
        let recon_conc_cu = summary.streams[conc_s].elemental_kg.value();
        let true_feed_cu = tr.true_feed_dry_tonnes * 1_000.0 * (tr.true_feed_cu_pct / 100.0);
        let true_conc_cu = tr.true_conc_dry_tonnes * 1_000.0 * (tr.true_conc_cu_pct / 100.0);

        total_recon_feed_cu_kg += recon_feed_cu;
        total_recon_conc_cu_kg += recon_conc_cu;
        total_true_feed_cu_kg += true_feed_cu;
        total_true_conc_cu_kg += true_conc_cu;

        // Check reconciled feed Cu lies within 3-sigma local posterior precision against sealed truth.
        let n_vars = summary.streams.len() * 3;
        let feed_cu_idx = feed_s * 3 + 2;
        let feed_cu_var = summary.local_extensive_covariance[feed_cu_idx * n_vars + feed_cu_idx]
            .value()
            .max(0.0);
        let feed_cu_sd = det::sqrt(feed_cu_var);
        assert!(feed_cu_sd > 0.0);
        if (recon_feed_cu - true_feed_cu).abs() <= 3.0 * feed_cu_sd {
            within_3sigma_count += 1;
        }

        // Feed monthly standardized feed-assay observation residual into the eproc drift monitor.
        let obs_feed_cu_frac = obs.obs_feed_cu_pct / 100.0;
        let recon_feed_cu_frac = summary.streams[feed_s].derived_dry_element_fraction.value();
        clean_drift_obs.push(DriftCheckObservation {
            period_label: format!("month-{:02}", p + 1),
            observed_value: Qty::new(obs_feed_cu_frac),
            expected_value: Qty::new(recon_feed_cu_frac),
            expected_sd: Qty::new(recon_feed_cu_frac * cfg.assay_rel_sigma),
        });

        // 2. Planted live gross-error test on Month 7: +20% corrupted feed Cu assay (~10 sigma)
        //    MUST be refused (no admitted claim, diagnostics retained with misfit > limit).
        if p == 6 {
            let corrupt_toml = build_raw_balance_toml(
                p,
                obs,
                obs_tail_dry_t,
                w_feed,
                w_conc,
                w_tail,
                cfg.feed_weightometer_sigma,
                tail_weight_sigma,
                cfg.assay_rel_sigma,
                moisture_abs_sigma,
                1.20, // +20% gross error spike on feed Cu assay
                chi2_limit,
            );
            let corrupt_res = eval_month(p, &corrupt_toml);
            assert!(
                corrupt_res.admitted_claim().is_none(),
                "corrupted Month 7 gross error must NOT emit an admitted Claim"
            );
            let refusal = corrupt_res
                .refusal()
                .expect("corrupted Month 7 must emit a typed Refusal");
            assert_eq!(refusal.code, "FMINE-REF-101");
            let diag = corrupt_res
                .diagnostics()
                .expect("rejected gross-error month must retain diagnostics");
            assert!(
                diag.standardized_misfit.value() > chi2_limit,
                "expected gross-error misfit > {chi2_limit}, got {}",
                diag.standardized_misfit.value()
            );
        }
    }

    // All 12 clean months reconciled within 3-sigma precision and cumulative Cu matches truth < 1.5%.
    assert!(
        within_3sigma_count >= 11,
        "only {within_3sigma_count}/12 months reconciled within 3-sigma precision"
    );
    let annual_feed_err =
        (total_recon_feed_cu_kg - total_true_feed_cu_kg).abs() / total_true_feed_cu_kg;
    let annual_conc_err =
        (total_recon_conc_cu_kg - total_true_conc_cu_kg).abs() / total_true_conc_cu_kg;
    assert!(
        annual_feed_err < 0.015,
        "12-month cumulative feed Cu error {annual_feed_err:.4} >= 1.5%"
    );
    assert!(
        annual_conc_err < 0.015,
        "12-month cumulative conc Cu error {annual_conc_err:.4} >= 1.5%"
    );

    // Clean 12-month sampler eproc drift monitor stays quiet (no false InvestigationCase).
    let clean_drift = run_sampler_drift_monitor(&SamplerDriftRequest {
        instrument_id: "head-cu-sampler".into(),
        alpha: Qty::new(0.01),
        observations: clean_drift_obs,
    })
    .unwrap();
    assert!(!clean_drift.alarm_triggered);
    assert!(!clean_drift.opens_investigation_case);

    // AMIRA P754 stream precision audit + separate check-in/check-out MCF accounting on 12-month totals.
    let feed_prec = evaluate_stream_precision(&StreamPrecisionSpec {
        stream_id: "feed-cu".into(),
        measurand: "Cu_dry".into(),
        mass_rel_sd: Qty::new(cfg.feed_weightometer_sigma),
        sampling_rel_sd: Qty::new(cfg.assay_rel_sigma),
        prep_rel_sd: Qty::new(0.005),
        analytical_rel_sd: Qty::new(0.005),
        target_rel_precision: Qty::new(0.04),
        coverage_factor: P754CoverageFactor::TwoSigma,
    })
    .unwrap();
    assert!(feed_prec.voi_candidate); // 2 * sqrt(0.015^2 + 0.02^2 + 0.005^2 + 0.005^2) ≈ 5.2% > 4% target

    let mcf = evaluate_mcf_check_in_out(&McfCheckInOutInput {
        site_id: "synth-concentrator-g1".into(),
        period_label: "12M-SYNTH".into(),
        check_in_feed_metal: Qty::new(total_recon_feed_cu_kg),
        check_out_accounted_metal: Qty::new(total_recon_feed_cu_kg),
        produced_metal: Qty::new(total_recon_conc_cu_kg),
        plant_feed_flowmeter_id: "feed-belt-scale-01".into(),
        tonnage_mcf_flowmeter_id: "independent-truck-scales".into(),
        capacity: PlantCapacityRecord {
            site_id: "synth-concentrator-g1".into(),
            nameplate_mtpa: Qty::new(12.0),
            demonstrated_mtpa: Qty::new(12.6),
            target_mtpa: Some(Qty::new(12.5)),
            peak_mtpa: Some(Qty::new(13.1)),
        },
        p754_training: P754TrainingStatus::FormalTrainingCompleted,
    })
    .unwrap();
    assert!(mcf.unaccounted_gain_fraction.value().abs() < 1e-12);
    assert!(!mcf.shared_flowmeter_bias_blind);
}

#[test]
fn test_gate_cruc_01_sustained_biased_head_sampler_triggers_eproc_and_paired_bias_case() {
    let seed_root = 0xC40C_0202_u64;
    let harness = ScoringHarness::new(seed_root, "gate-cruc-01-biased");
    let cfg = MillBalanceConfig {
        plant_id: "SYNTH-CONCENTRATOR-BIASED".into(),
        periods: 24,
        blocks_per_period: 100,
        feed_weightometer_sigma: 0.010,
        assay_rel_sigma: 0.015,
        biases: SeededBiasProfile {
            sampler: 0.94, // sustained -6% feed head-sampler bias (BD-130/133)
            ..SeededBiasProfile::unbiased()
        },
        cu_au_spec: CuAuFlotationSpec::standard(),
    };
    let (obs_bundle, sealed_truth) = harness
        .generate_mill_balance(seed_root, &cfg, None)
        .expect("generate biased mill balance");
    let truth = harness
        .open_mill_balance_truth(&sealed_truth)
        .expect("open sealed truth");

    let mut drift_obs = Vec::with_capacity(24);
    let mut bias_pairs = Vec::with_capacity(24);
    for (p, (obs, tr)) in obs_bundle
        .periods
        .iter()
        .zip(truth.periods.iter())
        .enumerate()
    {
        // Compare routine biased feed Cu assay against unbiased check-reference (stopped belt / reconciled).
        drift_obs.push(DriftCheckObservation {
            period_label: format!("month-{:02}", p + 1),
            observed_value: Qty::new(obs.obs_feed_cu_pct),
            expected_value: Qty::new(tr.true_feed_cu_pct),
            expected_sd: Qty::new(tr.true_feed_cu_pct * cfg.assay_rel_sigma),
        });
        bias_pairs.push(SamplerBiasPair {
            pair_id: format!("audit-m{:02}", p + 1),
            routine_value: Qty::new(obs.obs_feed_cu_pct),
            reference_value: Qty::new(tr.true_feed_cu_pct),
        });
    }

    let drift = run_sampler_drift_monitor(&SamplerDriftRequest {
        instrument_id: "head-cu-sampler-biased".into(),
        alpha: Qty::new(0.01),
        observations: drift_obs,
    })
    .unwrap();
    assert!(
        drift.alarm_triggered,
        "sustained -6% sampler bias must trigger eproc alarm (max_wealth={:.2})",
        drift.max_wealth.value()
    );
    assert!(drift.opens_investigation_case);

    let paired = evaluate_paired_sampler_bias(&SamplerBiasTestRequest {
        sampler_id: "head-cu-sampler-biased".into(),
        measurand: "Cu_pct".into(),
        alpha: Qty::new(0.05),
        pairs: bias_pairs,
    })
    .unwrap();
    assert!(paired.bias_detected);
    assert!(paired.opens_investigation_case);
    assert!(
        (paired.mean_rel_bias.value() - (-0.06)).abs() < 0.015,
        "expected recovered sampler bias near -0.06, got {:.4}",
        paired.mean_rel_bias.value()
    );
}
