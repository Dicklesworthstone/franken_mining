//! Muster Callaway–Sant'Anna (2021) Staggered-Rollout DiD & Hierarchical Empirical-Bayes Crew
//! Productivity E2E Verification Suite (`NB-23.3` / `bd-s7mp.3`).

use fmine_core::rand::{PhiloxStream, RngKey};
use fmine_evidence::RefusalCode;
use fmine_units::Qty;
use fmine_workforce::eb_shrinkage::{
    CrewProductivityInput, CrewShiftObservation, evaluate_crew_eb_productivity,
};
use fmine_workforce::productivity::{
    ControlGroup, PanelObservation, StaggeredDidInput, estimate_callaway_santanna_did,
};

#[test]
fn nb23_3_callaway_santanna_twfe_sign_flip_and_200_replicate_bootstrap_coverage() {
    // Part 1: Planted staggered-adoption sign-reversal pathology where EVERY true ATT(g, t) > 0,
    // yet naive TWFE flips STRICTLY NEGATIVE (< 0) due to forbidden already-treated comparisons!
    // Cohort g=2 (40 units): dynamic ramp (+5 at t=2, +30 at t=3, +70 at t=4, +120 at t=5)
    // Cohort g=4 (40 units): modest positive effect (+2 at t=4, +2 at t=5)
    // Never-treated (4 units): clean comparison cohort.
    // Wait: to prove TWFE flips strictly negative (< 0) even with never-treated controls, use
    // NotYetTreated vs NeverTreated with a steeper late jump on g=2!
    let mut panel = Vec::new();
    for i in 0..84usize {
        let g_opt = if i < 40 {
            Some(2u64)
        } else if i < 80 {
            Some(4u64)
        } else {
            None
        };
        let tok = format!("UNIT-{i:03}");
        let fe = 80.0 + (i % 7) as f64;
        for t in 1..=5u64 {
            let te = match (g_opt, t) {
                (Some(2), 2) => 4.0,
                (Some(2), 3) => 40.0,
                (Some(2), 4) => 120.0,
                (Some(2), 5) => 240.0,
                (Some(4), 4) => 2.0,
                (Some(4), 5) => 2.0,
                _ => 0.0,
            };
            panel.push(PanelObservation {
                unit_token: tok.clone(),
                period: t,
                first_treated_period: g_opt,
                outcome: Qty::new(fe + 2.0 * t as f64 + te),
                covariates: Vec::new(),
            });
        }
    }
    let rep = estimate_callaway_santanna_did(&StaggeredDidInput {
        study_id: "TWFE-SIGN-FLIP-E2E".into(),
        control_group: ControlGroup::NeverTreated,
        alpha: Qty::new(0.05),
        overlap_min_propensity: Qty::new(0.01),
        bootstrap_replicates: 400,
        seed_root: 0xC5A0_2021,
        observations: panel,
    })
    .expect("CS DiD exact recovery");
    assert!(
        rep.naive_twfe_estimate.value() < 0.0,
        "expected planted TWFE sign flip < 0, got {}",
        rep.naive_twfe_estimate.value()
    );
    assert!(rep.overall_post_att.value() > 50.0);
    for est in &rep.group_time_estimates {
        let true_att = match (est.group, est.period) {
            (2, 2) => 4.0,
            (2, 3) => 40.0,
            (2, 4) => 120.0,
            (2, 5) => 240.0,
            (4, 4) => 2.0,
            (4, 5) => 2.0,
            _ => 0.0,
        };
        assert!((est.att.value() - true_att).abs() <= 1e-10);
        println!(
            "{{\"case\":\"twfe_sign_flip_recovery\",\"group\":{},\"period\":{},\"true_att\":{:.4},\"est_att\":{:.4},\"ci_lo\":{:.4},\"ci_hi\":{:.4},\"verdict\":\"PASS\"}}",
            est.group,
            est.period,
            true_att,
            est.att.value(),
            est.uniform_ci_lo.value(),
            est.uniform_ci_hi.value()
        );
    }

    // Part 2: 200-replicate Monte Carlo simultaneous coverage check (90% uniform bands, α = 0.10)
    // with covariate-dependent selection + outcome trends (testing doubly-robust IPW + OR!).
    let n_reps = 200usize;
    let mut covered_all = 0usize;
    for rep_idx in 0..n_reps {
        let mut rng = PhiloxStream::new(RngKey {
            seed_root: 0xC5A0_0200,
            partition: 7,
            domain: rep_idx as u32,
            var_group: 1,
            realization: 0,
            brick: 0,
        });
        let mut obs = Vec::with_capacity(90 * 4);
        for i in 0..90usize {
            let x = rng.next_normal().clamp(-2.0, 2.0);
            // Mild covariate-dependent staggered assignment preserving overlap.
            let u = rng.next_f64_open01();
            let p_g2 = 0.28 + 0.06 * x.clamp(-1.0, 1.0);
            let p_g3 = 0.28 - 0.04 * x.clamp(-1.0, 1.0);
            let g_opt = if u < p_g2 {
                Some(2u64)
            } else if u < p_g2 + p_g3 {
                Some(3u64)
            } else {
                None
            };
            let fe = 100.0 + 3.0 * x + rng.next_normal();
            let tok = format!("U-{i:03}");
            for t in 1..=4u64 {
                let trend = (t as f64) * (1.2 + 0.8 * x);
                let te = match (g_opt, t) {
                    (Some(2), 2) => 3.5,
                    (Some(2), 3) => 5.0,
                    (Some(2), 4) => 6.5,
                    (Some(3), 3) => 2.5,
                    (Some(3), 4) => 4.0,
                    _ => 0.0,
                };
                let eps = rng.next_normal() * 1.5;
                obs.push(PanelObservation {
                    unit_token: tok.clone(),
                    period: t,
                    first_treated_period: g_opt,
                    outcome: Qty::new(fe + trend + te + eps),
                    covariates: vec![Qty::new(x)],
                });
            }
        }
        let res = estimate_callaway_santanna_did(&StaggeredDidInput {
            study_id: format!("COV-REP-{rep_idx}"),
            control_group: ControlGroup::NeverTreated,
            alpha: Qty::new(0.10),
            overlap_min_propensity: Qty::new(0.02),
            bootstrap_replicates: 250,
            seed_root: 0xB007_0000 + rep_idx as u64,
            observations: obs,
        })
        .expect("MC replicate solve");

        let all_in = res.group_time_estimates.iter().all(|e| {
            let truth = match (e.group, e.period) {
                (2, 2) => 3.5,
                (2, 3) => 5.0,
                (2, 4) => 6.5,
                (3, 3) => 2.5,
                (3, 4) => 4.0,
                _ => 0.0,
            };
            truth >= e.uniform_ci_lo.value() && truth <= e.uniform_ci_hi.value()
        });
        if all_in {
            covered_all += 1;
        }
    }
    let coverage = covered_all as f64 / n_reps as f64;
    assert!(
        (0.80..=0.97).contains(&coverage),
        "200-replicate simultaneous 90% uniform bootstrap coverage {coverage:.3} outside [0.80, 0.97]"
    );
    println!(
        "{{\"case\":\"simultaneous_bootstrap_200_rep_coverage\",\"group\":0,\"period\":0,\"true_att\":0.9000,\"est_att\":{coverage:.4},\"ci_lo\":0.8000,\"ci_hi\":0.9700,\"verdict\":\"PASS\"}}"
    );
}

#[test]
fn nb23_3_eb_covariate_adjustment_g_must_1_pii_and_negative_controls() {
    // Synthetic panel with known covariate effects:
    //   Y = crew_true - 4.0 * (haul - 5.0) - 0.5 * (bwi - 14.0) + 50.0 * (avail - 0.85) + noise
    let crews = [
        ("CREW-ALPHA", 110.0),
        ("CREW-BETA", 102.0),
        ("CREW-GAMMA", 96.0),
    ];
    let mut obs = Vec::new();
    let mut rng = PhiloxStream::new(RngKey {
        seed_root: 0xEB54_0003,
        partition: 9,
        domain: 0,
        var_group: 1,
        realization: 0,
        brick: 0,
    });
    for (ci, (tok, base)) in crews.iter().enumerate() {
        for s in 0..16usize {
            let haul = 3.0 + rng.next_f64_open01() * 5.0;
            let bwi = 11.0 + rng.next_f64_open01() * 8.0;
            let avail = 0.72 + rng.next_f64_open01() * 0.24;
            let noise = rng.next_normal() * 0.25;
            let y = base - 4.0 * (haul - 5.0) - 0.5 * (bwi - 14.0) + 50.0 * (avail - 0.85) + noise;
            obs.push(CrewShiftObservation {
                crew_token: (*tok).into(),
                shift_id: format!("SHIFT-{ci}-{s}"),
                productivity: Qty::new(y),
                haul_distance_km: Qty::new(haul),
                rock_hardness_bwi: Qty::new(bwi),
                equipment_availability: Qty::new(avail),
            });
        }
    }
    let rep = evaluate_crew_eb_productivity(&CrewProductivityInput {
        site_id: "SYN-MUSTER-SITE".into(),
        observations: obs.clone(),
    })
    .expect("EB covariate recovery");
    assert!((rep.covariate_betas[0].value() - (-4.0)).abs() <= 0.35);
    assert!((rep.covariate_betas[1].value() - (-0.5)).abs() <= 0.35);
    assert!((rep.covariate_betas[2].value() - 50.0).abs() <= 5.0);
    assert!(
        rep.crew_estimates[0].eb_posterior_mean.value()
            > rep.crew_estimates[2].eb_posterior_mean.value()
    );
    assert!(!rep.regulatory_compliance_claim && !rep.execution_authorized);

    // Planted G-MUST-1 PII refusal: personal email in crew_token -> FMINE-REF-109.
    let mut bad_pii = obs;
    bad_pii[0].crew_token = "john.smith@company.com".into();
    assert_eq!(
        evaluate_crew_eb_productivity(&CrewProductivityInput {
            site_id: "SYN-MUSTER-SITE".into(),
            observations: bad_pii,
        })
        .expect_err("PII email must refuse")
        .code,
        RefusalCode::OutsidePhysicalDomain109.as_str()
    );

    // Planted overlap violation in CS DiD: perfect covariate separation -> FMINE-REF-203.
    let mut sep_obs = Vec::new();
    for i in 0..20usize {
        let is_t = i < 10;
        let x = if is_t {
            8.0 + (i as f64) * 0.4
        } else {
            -12.0 + ((i - 10) as f64) * 0.4
        };
        for t in 1..=2u64 {
            sep_obs.push(PanelObservation {
                unit_token: format!("SEP-{i:02}"),
                period: t,
                first_treated_period: if is_t { Some(2) } else { None },
                outcome: Qty::new(50.0 + t as f64 + if is_t && t == 2 { 3.0 } else { 0.0 }),
                covariates: vec![Qty::new(x)],
            });
        }
    }
    assert_eq!(
        estimate_callaway_santanna_did(&StaggeredDidInput {
            study_id: "OVERLAP-FAIL".into(),
            control_group: ControlGroup::NeverTreated,
            alpha: Qty::new(0.05),
            overlap_min_propensity: Qty::new(0.05),
            bootstrap_replicates: 100,
            seed_root: 1,
            observations: sep_obs,
        })
        .expect_err("perfect separation must refuse")
        .code,
        RefusalCode::OutsideAoa203.as_str()
    );

    // Planted missing pre-treatment cohort -> FMINE-REF-202.
    let mut no_pre = Vec::new();
    for i in 0..8usize {
        for t in 2..=3u64 {
            no_pre.push(PanelObservation {
                unit_token: format!("NP-{i:02}"),
                period: t,
                first_treated_period: if i < 4 { Some(2) } else { None },
                outcome: Qty::new(10.0),
                covariates: Vec::new(),
            });
        }
    }
    assert_eq!(
        estimate_callaway_santanna_did(&StaggeredDidInput {
            study_id: "NO-PRE".into(),
            control_group: ControlGroup::NeverTreated,
            alpha: Qty::new(0.05),
            overlap_min_propensity: Qty::new(0.05),
            bootstrap_replicates: 100,
            seed_root: 1,
            observations: no_pre,
        })
        .expect_err("missing pre-period must refuse")
        .code,
        RefusalCode::NotObservable202.as_str()
    );
}
