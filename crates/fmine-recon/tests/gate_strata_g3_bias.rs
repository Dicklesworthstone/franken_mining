//! GATE-STRATA-G3 Clauses 2 & 3 (`BD-268`, plan §13.8 line 2020):
//! - Clause 2: injected `+5%` F2 mine-to-mill bias recovered within `±2%` (both single synthetic
//!   mine and `>= 90%` across 50 independent seeded mines, with calibrated 90% CI coverage and
//!   unconditional `G-TOUCH-5` refusal of direct factor multipliers).
//! - Clause 3: injected `+8%` Strata resource-model bias reduced strictly below `2%` residual
//!   after 12 consecutive monthly reconciliation periods across 3 partially pooled geological
//!   domains, via logged `BiasUpdateEvent`s (and §20.5 `requires_investigation_case = true`
//!   whenever a surprise alarm is active).

#![allow(clippy::unwrap_used, clippy::expect_used)]

use fmine_core::det;
use fmine_core::rand::{PhiloxStream, RngKey};
use fmine_recon::bias::{
    BiasObservation, BiasTargetKind, FactorMultiplierAttempt, HierarchicalBiasRequest,
    HierarchicalGroupPrior, MiningSourceKind, NodeBiasSpec, StandaloneNodePrior,
    fit_hierarchical_bias_posteriors, refuse_factor_multiplier_application,
};
use fmine_recon::error::ReconError;
use fmine_units::Qty;

fn std_normal(stream: &mut PhiloxStream) -> f64 {
    // Open-interval uniform in (0, 1) via canonical Philox draw -> BitwisePortable inverse CDF.
    let u = ((stream.next_u64() >> 11) as f64 + 0.5) * (1.0 / ((1u64 << 53) as f64));
    det::norm_ppf(u)
}

fn key(partition: u32, realization: u32) -> RngKey {
    RngKey {
        seed_root: 0x6A7E_57B3,
        partition,
        domain: 1,
        var_group: 1,
        realization,
        brick: 0,
    }
}

#[test]
fn test_gate_strata_g3_clause2_injected_5pct_f2_bias_recovered_within_2pct() {
    // Guard G-TOUCH-5: applying an F2 factor directly as a future multiplier must refuse.
    let mult_err = refuse_factor_multiplier_application(&FactorMultiplierAttempt {
        factor_name: "F2".into(),
        multiplier: Qty::new(1.05),
        target_context: "next-quarter open-pit ore forecast".into(),
    })
    .unwrap_err();
    assert!(matches!(
        mult_err,
        ReconError::FactorMultiplierRefused { .. }
    ));
    assert_eq!(mult_err.to_refusal().code, "FMINE-REF-109");

    let true_f2_bias = 0.05_f64; // +5.0% injected F2 bias
    let obs_sd = 0.025_f64; // 2.5% monthly measurement + reconciliation noise
    let n_periods = 12u32;

    // 1. Single synthetic mine check + zero-bias paired control on identical noise draws.
    let mut stream = PhiloxStream::new(key(1, 0));
    let mut biased_obs = Vec::with_capacity(n_periods as usize);
    let mut zero_obs = Vec::with_capacity(n_periods as usize);
    for period in 0..n_periods {
        let eps = obs_sd * std_normal(&mut stream);
        biased_obs.push(BiasObservation {
            label: format!("period_{period:02}_f2"),
            period_index: period,
            terms: vec![("open_pit_f2".into(), Qty::new(1.0))],
            observed: Qty::new(true_f2_bias + eps),
            obs_sd: Qty::new(obs_sd),
        });
        zero_obs.push(BiasObservation {
            label: format!("period_{period:02}_f2_ctrl"),
            period_index: period,
            terms: vec![("open_pit_f2".into(), Qty::new(1.0))],
            observed: Qty::new(eps),
            obs_sd: Qty::new(obs_sd),
        });
    }

    let make_req = |cut: &str, observations: Vec<BiasObservation>| HierarchicalBiasRequest {
        evidence_cut_id: cut.into(),
        surprise_alarm_active: false,
        confidence_level: Qty::new(0.90),
        groups: vec![],
        nodes: vec![NodeBiasSpec {
            node_id: "open_pit_f2".into(),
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
    };

    let res = fit_hierarchical_bias_posteriors(&make_req("cut-g3-f2-p12", biased_obs))
        .expect("fit F2 bias posterior");
    let f2_post = res.node_posterior("open_pit_f2").expect("open_pit_f2 node");
    let err_abs = (f2_post.posterior_mean.value() - true_f2_bias).abs();
    assert!(
        err_abs <= 0.02,
        "GATE-STRATA-G3 Clause 2 failed: recovered F2 bias {:.4} vs true {:.4} (|err|={:.4} > 0.02)",
        f2_post.posterior_mean.value(),
        true_f2_bias,
        err_abs
    );
    assert!(
        f2_post.excludes_zero,
        "90% CI [{:.4}, {:.4}] should exclude zero for +5% bias over 12 periods",
        f2_post.ci_lower.value(),
        f2_post.ci_upper.value()
    );
    let z_single =
        (f2_post.posterior_mean.value() - true_f2_bias).abs() / f2_post.posterior_sd.value();
    assert!(
        z_single <= 2.6,
        "single-mine F2 posterior z-score {:.2} exceeded 2.6 sigma (mean={:.4}, sd={:.4})",
        z_single,
        f2_post.posterior_mean.value(),
        f2_post.posterior_sd.value()
    );

    let ctrl_res = fit_hierarchical_bias_posteriors(&make_req("cut-g3-f2-ctrl", zero_obs))
        .expect("fit zero-bias control");
    let ctrl_post = ctrl_res
        .node_posterior("open_pit_f2")
        .expect("open_pit_f2 ctrl");
    assert!(
        ctrl_post.posterior_mean.value().abs() <= 0.02,
        "zero-bias control drifted: {:.4}",
        ctrl_post.posterior_mean.value()
    );
    let z_ctrl = ctrl_post.posterior_mean.value().abs() / ctrl_post.posterior_sd.value();
    assert!(
        z_ctrl <= 2.6,
        "single-mine zero-bias control z-score {:.2} exceeded 2.6 sigma",
        z_ctrl
    );

    // 2. Multi-replicate synthetic-truth check over 50 independent seeded mines (+5% bias and 0% control).
    let n_replicates = 50u32;
    let mut recovered_within_2pct = 0usize;
    let mut ci90_covered = 0usize;
    let mut ctrl_ci90_covered = 0usize;
    let mut mean_bias_sum = 0.0_f64;
    let mut ctrl_mean_sum = 0.0_f64;
    for r in 0..n_replicates {
        let mut s = PhiloxStream::new(key(2, r));
        let mut obs = Vec::with_capacity(n_periods as usize);
        let mut ctrl_obs_rep = Vec::with_capacity(n_periods as usize);
        for period in 0..n_periods {
            let eps = obs_sd * std_normal(&mut s);
            obs.push(BiasObservation {
                label: format!("rep{r}_p{period}"),
                period_index: period,
                terms: vec![("open_pit_f2".into(), Qty::new(1.0))],
                observed: Qty::new(true_f2_bias + eps),
                obs_sd: Qty::new(obs_sd),
            });
            ctrl_obs_rep.push(BiasObservation {
                label: format!("ctrl{r}_p{period}"),
                period_index: period,
                terms: vec![("open_pit_f2".into(), Qty::new(1.0))],
                observed: Qty::new(eps),
                obs_sd: Qty::new(obs_sd),
            });
        }
        let fit = fit_hierarchical_bias_posteriors(&make_req(&format!("cut-rep-{r}"), obs))
            .expect("replicate fit");
        let p = fit.node_posterior("open_pit_f2").expect("node");
        mean_bias_sum += p.posterior_mean.value();
        if (p.posterior_mean.value() - true_f2_bias).abs() <= 0.02 {
            recovered_within_2pct += 1;
        }
        if p.ci_lower.value() <= true_f2_bias && true_f2_bias <= p.ci_upper.value() {
            ci90_covered += 1;
        }

        let ctrl_fit =
            fit_hierarchical_bias_posteriors(&make_req(&format!("cut-ctrl-rep-{r}"), ctrl_obs_rep))
                .expect("control replicate fit");
        let cp = ctrl_fit.node_posterior("open_pit_f2").expect("ctrl node");
        ctrl_mean_sum += cp.posterior_mean.value();
        if cp.ci_lower.value() <= 0.0 && 0.0 <= cp.ci_upper.value() {
            ctrl_ci90_covered += 1;
        }
    }
    let recovery_rate = recovered_within_2pct as f64 / f64::from(n_replicates);
    let cov90 = ci90_covered as f64 / f64::from(n_replicates);
    let ctrl_cov90 = ctrl_ci90_covered as f64 / f64::from(n_replicates);
    let ensemble_bias_mean = mean_bias_sum / f64::from(n_replicates);
    let ensemble_ctrl_mean = ctrl_mean_sum / f64::from(n_replicates);
    assert!(
        (ensemble_bias_mean - true_f2_bias).abs() <= 0.005,
        "ensemble F2 mean {ensemble_bias_mean:.4} drifted from true {true_f2_bias:.4}"
    );
    assert!(
        ensemble_ctrl_mean.abs() <= 0.005,
        "ensemble zero-bias control mean {ensemble_ctrl_mean:.4} drifted from 0"
    );
    assert!(
        recovery_rate >= 0.90,
        "F2 recovery rate within +/-2% across {n_replicates} mines = {recovery_rate:.3} < 0.90"
    );
    assert!(
        (0.78..=0.98).contains(&cov90),
        "90% CI coverage across {n_replicates} mines = {cov90:.3} outside [0.78, 0.98]"
    );
    assert!(
        (0.78..=0.98).contains(&ctrl_cov90),
        "zero-bias control 90% CI coverage across {n_replicates} mines = {ctrl_cov90:.3} outside [0.78, 0.98]"
    );
}

#[test]
fn test_gate_strata_g3_clause3_injected_8pct_resource_bias_reduced_below_2pct_after_12_periods() {
    let true_resource_bias = 0.08_f64; // +8.0% systematic Strata resource overestimation bias
    let domain_offsets = [
        ("domain_oxide", 0.075_f64),
        ("domain_transition", 0.080_f64),
        ("domain_fresh", 0.085_f64),
    ];
    let obs_sd = 0.030_f64; // 3.0% period-level reconciled panel-metal residual SD

    let make_request =
        |cut: &str, alarm: bool, observations: Vec<BiasObservation>| HierarchicalBiasRequest {
            evidence_cut_id: cut.into(),
            surprise_alarm_active: alarm,
            confidence_level: Qty::new(0.90),
            groups: vec![HierarchicalGroupPrior {
                group_id: "open_pit_resource".into(),
                source: MiningSourceKind::OpenPit,
                target: BiasTargetKind::InSituMetal,
                hyper_mean: Qty::new(0.0),
                hyper_sd: Qty::new(0.15),
                between_node_sd: Qty::new(0.02),
                refclass_id: None,
            }],
            nodes: domain_offsets
                .iter()
                .map(|(id, _)| NodeBiasSpec {
                    node_id: (*id).into(),
                    source: MiningSourceKind::OpenPit,
                    target: BiasTargetKind::InSituMetal,
                    group_id: Some("open_pit_resource".into()),
                    standalone_prior: None,
                    refclass_id: None,
                })
                .collect(),
            observations,
        };

    // Period 0 (prior before any reconciliation): residual bias is the full +8.0%.
    let prior_fit =
        fit_hierarchical_bias_posteriors(&make_request("cut-p00", false, vec![])).expect("prior");
    let group_p0 = prior_fit
        .group_posterior("open_pit_resource")
        .expect("group prior");
    assert_eq!(group_p0.posterior_mean.value(), 0.0);
    assert!((true_resource_bias - group_p0.posterior_mean.value() - 0.08).abs() < 1e-12);

    // Run 12 consecutive monthly reconciliation periods with cumulative logged evidence cuts.
    let mut stream = PhiloxStream::new(key(10, 0));
    let mut cumulative_obs = Vec::new();
    let mut group_sd_by_period = Vec::new();
    for period in 1..=12u32 {
        for &(dom_id, dom_true_bias) in &domain_offsets {
            cumulative_obs.push(BiasObservation {
                label: format!("p{period:02}_{dom_id}"),
                period_index: period,
                terms: vec![(dom_id.into(), Qty::new(1.0))],
                observed: Qty::new(dom_true_bias + obs_sd * std_normal(&mut stream)),
                obs_sd: Qty::new(obs_sd),
            });
        }
        let fit = fit_hierarchical_bias_posteriors(&make_request(
            &format!("cut-p{period:02}"),
            false,
            cumulative_obs.clone(),
        ))
        .expect("period fit");
        let grp = fit
            .group_posterior("open_pit_resource")
            .expect("group posterior");
        group_sd_by_period.push(grp.posterior_sd.value());
    }

    // Posterior SD shrinks monotonically across periods 1 -> 12.
    for pair in group_sd_by_period.windows(2) {
        assert!(
            pair[1] < pair[0],
            "posterior SD failed to shrink monotonically: {} -> {}",
            pair[0],
            pair[1]
        );
    }

    // Final period 12 fit: residual resource bias strictly < 2% for group AND every domain!
    let final_fit =
        fit_hierarchical_bias_posteriors(&make_request("cut-p12", false, cumulative_obs.clone()))
            .expect("final period-12 fit");
    let final_group = final_fit
        .group_posterior("open_pit_resource")
        .expect("final group");
    let group_residual = (true_resource_bias - final_group.posterior_mean.value()).abs();
    assert!(
        group_residual < 0.02,
        "GATE-STRATA-G3 Clause 3 failed: period-12 group residual bias {:.4} >= 0.02 (est={:.4})",
        group_residual,
        final_group.posterior_mean.value()
    );
    assert!(final_group.variance_reduction_fraction.value() > 0.90);
    assert_eq!(
        final_fit.update_event.updated_targets,
        vec![BiasTargetKind::InSituMetal]
    );
    assert_eq!(final_fit.update_event.digest_hex.len(), 64);
    assert!(!final_fit.update_event.requires_investigation_case);

    for &(dom_id, dom_true_bias) in &domain_offsets {
        let node = final_fit.node_posterior(dom_id).expect("domain node");
        let residual = (dom_true_bias - node.posterior_mean.value()).abs();
        assert!(
            residual < 0.02,
            "domain {dom_id} period-12 residual bias {:.4} >= 0.02 (est={:.4}, true={:.4})",
            residual,
            node.posterior_mean.value(),
            dom_true_bias
        );
    }

    // §20.5 surprise-alarm safeguard: active alarm forces InvestigationCase routing.
    let alarmed_fit =
        fit_hierarchical_bias_posteriors(&make_request("cut-p12-alarm", true, cumulative_obs))
            .expect("alarmed fit");
    assert!(alarmed_fit.update_event.surprise_alarm_active);
    assert!(alarmed_fit.update_event.requires_investigation_case);

    // Multi-replicate check over 50 independent 12-period mines: >= 90% reduce +8% bias below 2%.
    let n_mines = 50u32;
    let mut reduced_below_2pct = 0usize;
    for m in 0..n_mines {
        let mut s = PhiloxStream::new(key(11, m));
        let mut obs = Vec::with_capacity(36);
        for period in 1..=12u32 {
            for &(dom_id, dom_true_bias) in &domain_offsets {
                obs.push(BiasObservation {
                    label: format!("m{m}_p{period:02}_{dom_id}"),
                    period_index: period,
                    terms: vec![(dom_id.into(), Qty::new(1.0))],
                    observed: Qty::new(dom_true_bias + obs_sd * std_normal(&mut s)),
                    obs_sd: Qty::new(obs_sd),
                });
            }
        }
        let fit =
            fit_hierarchical_bias_posteriors(&make_request(&format!("cut-m{m}-p12"), false, obs))
                .expect("mine fit");
        let grp = fit.group_posterior("open_pit_resource").expect("grp");
        if (true_resource_bias - grp.posterior_mean.value()).abs() < 0.02 {
            reduced_below_2pct += 1;
        }
    }
    let pass_rate = reduced_below_2pct as f64 / f64::from(n_mines);
    assert!(
        pass_rate >= 0.90,
        "12-period resource-bias reduction (<2% residual) across {n_mines} mines = {pass_rate:.3} < 0.90"
    );
}
