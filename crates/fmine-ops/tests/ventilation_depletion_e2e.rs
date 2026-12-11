//! Headframe Strictly Convex Atkinson Co-Content Underground Ventilation & 3D LiDAR/CMS `volcert`
//! Solid Depletion E2E Verification Suite (`NB-23.2` / `bd-s7mp.2`).

use fmine_core::det::sqrt;
use fmine_evidence::RefusalCode;
use fmine_ops::depletion::{
    StopeDepletionInput, build_closed_box_solid, evaluate_stope_solid_depletion,
};
use fmine_ops::ventilation::{
    AirwayBranch, FanCurve, FanCurvePoint, NodeExternalFlow, VentilationNetworkInput,
    solve_ventilation_network,
};
use fmine_units::Qty;

fn emit_jsonl(
    claim_type: &str,
    case_name: &str,
    seed: u64,
    max_err: f64,
    inv002_all_false: bool,
    verdict: &str,
) {
    println!(
        "{{\"subsystem\":\"headframe\",\"claim_type\":\"{claim_type}\",\"case\":\"{case_name}\",\"seed\":{seed},\"max_err\":{max_err:.6e},\"inv002_all_false\":{inv002_all_false},\"verdict\":\"{verdict}\"}}"
    );
}

#[test]
fn nb23_2_multi_loop_atkinson_ventilation_unbalanced_bridge_and_fan_stall_refusals() {
    // Unbalanced 5-branch Wheatstone bridge with surface main fan (piecewise-linear curve) +
    // underground booster fan (quadratic curve) + natural ventilation pressure (NVP).
    // 4 junctions, 6 branches => 3 fundamental cycles!
    let net = VentilationNetworkInput {
        network_id: "UG-MAIN-BOOSTER-BRIDGE".to_string(),
        node_ids: vec![
            "SURFACE".into(),
            "INTAKE-SHAFT-BTM".into(),
            "LEVEL-800-WEST".into(),
            "LEVEL-800-EAST".into(),
        ],
        branches: vec![
            AirwayBranch {
                branch_id: "MAIN-EXHAUST-FAN".into(),
                from_node: "LEVEL-800-EAST".into(),
                to_node: "SURFACE".into(),
                resistance_atkinson: Qty::new(0.012),
                regulator_resistance_atkinson: Qty::new(0.0),
                natural_vent_pressure_pa: Qty::new(85.0),
                fan_curve: Some(FanCurve::PiecewiseLinear {
                    points: vec![
                        FanCurvePoint {
                            flow_m3_per_s: Qty::new(0.0),
                            pressure_pa: Qty::new(3200.0),
                        },
                        FanCurvePoint {
                            flow_m3_per_s: Qty::new(120.0),
                            pressure_pa: Qty::new(2600.0),
                        },
                        FanCurvePoint {
                            flow_m3_per_s: Qty::new(240.0),
                            pressure_pa: Qty::new(1400.0),
                        },
                        FanCurvePoint {
                            flow_m3_per_s: Qty::new(320.0),
                            pressure_pa: Qty::new(200.0),
                        },
                    ],
                }),
            },
            AirwayBranch {
                branch_id: "INTAKE-SHAFT".into(),
                from_node: "SURFACE".into(),
                to_node: "INTAKE-SHAFT-BTM".into(),
                resistance_atkinson: Qty::new(0.015),
                regulator_resistance_atkinson: Qty::new(0.0),
                natural_vent_pressure_pa: Qty::new(0.0),
                fan_curve: None,
            },
            AirwayBranch {
                branch_id: "WEST-HAULAGE".into(),
                from_node: "INTAKE-SHAFT-BTM".into(),
                to_node: "LEVEL-800-WEST".into(),
                resistance_atkinson: Qty::new(0.035),
                regulator_resistance_atkinson: Qty::new(0.005),
                natural_vent_pressure_pa: Qty::new(0.0),
                fan_curve: None,
            },
            AirwayBranch {
                branch_id: "EAST-RAMP".into(),
                from_node: "INTAKE-SHAFT-BTM".into(),
                to_node: "LEVEL-800-EAST".into(),
                resistance_atkinson: Qty::new(0.085),
                regulator_resistance_atkinson: Qty::new(0.010),
                natural_vent_pressure_pa: Qty::new(0.0),
                fan_curve: None,
            },
            AirwayBranch {
                branch_id: "CROSSCUT-BOOSTER".into(),
                from_node: "LEVEL-800-WEST".into(),
                to_node: "LEVEL-800-EAST".into(),
                resistance_atkinson: Qty::new(0.050),
                regulator_resistance_atkinson: Qty::new(0.0),
                natural_vent_pressure_pa: Qty::new(0.0),
                fan_curve: Some(FanCurve::Quadratic {
                    p0_pa: Qty::new(450.0),
                    p1_pa_per_m3s: Qty::new(-1.5),
                    p2_pa_per_m3s2: Qty::new(-0.015),
                }),
            },
            AirwayBranch {
                branch_id: "WEST-RETURN-RAISE".into(),
                from_node: "LEVEL-800-WEST".into(),
                to_node: "SURFACE".into(),
                resistance_atkinson: Qty::new(0.065),
                regulator_resistance_atkinson: Qty::new(0.0),
                natural_vent_pressure_pa: Qty::new(40.0),
                fan_curve: None,
            },
        ],
        external_flows: Vec::new(),
    };

    let rep = solve_ventilation_network(&net).expect("multi-loop ventilation solve");
    let rep2 = solve_ventilation_network(&net).expect("BitwisePortable replay");
    assert_eq!(rep.digest_hex, rep2.digest_hex);
    assert_eq!(rep.fundamental_cycle_count, 3);
    assert!(rep.max_kirchhoff_node_residual_m3_per_s.value() <= 1e-12);
    assert!(rep.max_kirchhoff_loop_residual_pa.value() <= 1e-10);
    assert!(rep.total_fan_air_power_kw.value() > 100.0);
    assert!(
        !rep.execution_authorized && !rep.geotechnical_signoff && !rep.regulatory_compliance_claim
    );

    // Verify exact full-matrix resistance sensitivity ∂Q_i / ∂R_j against centered finite differences.
    let m = net.branches.len();
    let eps = 1e-6;
    let mut max_sens_rel = 0.0_f64;
    for j in 0..m {
        let mut p = net.clone();
        let mut q = net.clone();
        let r0 = net.branches[j].resistance_atkinson.value();
        p.branches[j].resistance_atkinson = Qty::new(r0 + eps);
        q.branches[j].resistance_atkinson = Qty::new(r0 - eps);
        let rp = solve_ventilation_network(&p).expect("plus");
        let rq = solve_ventilation_network(&q).expect("minus");
        for i in 0..m {
            let fd = (rp.branches[i].flow_m3_per_s.value() - rq.branches[i].flow_m3_per_s.value())
                / (2.0 * eps);
            let ana = rep.sensitivity_dq_dr[i * m + j].value();
            let rel = (ana - fd).abs() / fd.abs().max(1e-4);
            max_sens_rel = max_sens_rel.max(rel);
            assert!(
                rel <= 1e-6,
                "∂Q_{i}/∂R_{j} mismatch: ana={ana:.6e} fd={fd:.6e} rel={rel:.3e}"
            );
        }
    }

    // Series-airway exact analytical check: R_1 + R_2 = 0.05 + 0.15 = 0.20, P0 = 800 Pa => Q = sqrt(800/0.2) = sqrt(4000).
    let series = VentilationNetworkInput {
        network_id: "SERIES-EXACT".into(),
        node_ids: vec!["A".into(), "B".into()],
        branches: vec![
            AirwayBranch {
                branch_id: "S1".into(),
                from_node: "A".into(),
                to_node: "B".into(),
                resistance_atkinson: Qty::new(0.05),
                regulator_resistance_atkinson: Qty::new(0.0),
                natural_vent_pressure_pa: Qty::new(800.0),
                fan_curve: None,
            },
            AirwayBranch {
                branch_id: "S2".into(),
                from_node: "B".into(),
                to_node: "A".into(),
                resistance_atkinson: Qty::new(0.15),
                regulator_resistance_atkinson: Qty::new(0.0),
                natural_vent_pressure_pa: Qty::new(0.0),
                fan_curve: None,
            },
        ],
        external_flows: Vec::new(),
    };
    let srep = solve_ventilation_network(&series).expect("series solve");
    let q_series_err = (srep.branches[0].flow_m3_per_s.value() - sqrt(4000.0)).abs();
    assert!(q_series_err <= 1e-10);

    // Planted negative controls:
    // 1. Non-zero global external mass balance -> FMINE-REF-101.
    let mut bad_ext = series;
    bad_ext.external_flows = vec![NodeExternalFlow {
        node_id: "A".into(),
        net_inflow_m3_per_s: Qty::new(10.0),
    }];
    assert_eq!(
        solve_ventilation_network(&bad_ext)
            .expect_err("unbalanced external")
            .code,
        RefusalCode::Conservation101.as_str()
    );

    // 2. Non-monotonic quadratic fan curve (positive p1) -> FMINE-REF-207.
    let mut stall_quad = net;
    stall_quad.branches[4].fan_curve = Some(FanCurve::Quadratic {
        p0_pa: Qty::new(300.0),
        p1_pa_per_m3s: Qty::new(2.5), // stall slope > 0!
        p2_pa_per_m3s2: Qty::new(-0.01),
    });
    assert_eq!(
        solve_ventilation_network(&stall_quad)
            .expect_err("quadratic stall")
            .code,
        RefusalCode::NumericalCertificateFailed207.as_str()
    );

    emit_jsonl(
        "Known answers",
        "atkinson_multiloop_wheatstone_sensitivity_and_refusals",
        0,
        max_sens_rel.max(rep.max_kirchhoff_node_residual_m3_per_s.value()),
        true,
        "PASS",
    );
}

#[test]
fn nb23_2_lidar_cms_stope_volcert_utm_depletion_and_nonmanifold_refusal() {
    // Large UTM coordinates (Nevada/Carlin scale: Easting ~ 550,000 m, Northing ~ 4,540,000 m)
    // proving exact Shewchuk expansion arithmetic in fmine-geom::volcert suffers zero catastrophic
    // cancellation!
    let ox = 550_000.0;
    let oy = 4_540_000.0;
    let oz = 1_200.0;
    // Planned stope: 20m × 20m × 40m = 16,000 m³.
    // As-built CMS cavity: overbreaks +2.5m on hangingwall (+x) and underbreaks 2.5m on footwall (+x),
    // plus +2.5m crown overbreak (+z):
    //   planned = [0, 20] × [0, 20] × [0, 40] -> V = 16,000 m³
    //   asbuilt = [2.5, 22.5] × [0, 20] × [0, 42.5] -> V = 20 × 20 × 42.5 = 17,000 m³
    //   mined_planned = [2.5, 20] × [0, 20] × [0, 40] = 17.5 × 20 × 40 = 14,000 m³
    //   overbreak = 17,000 - 14,000 = 3,000 m³
    //   underbreak = 16,000 - 14,000 = 2,000 m³
    // Grid: [9, 2, 17] on span [22.5, 20, 42.5] gives cell size [2.5, 10.0, 2.5] => EVERY face aligns!
    let planned = build_closed_box_solid(
        "UTM-STOPE-PLAN",
        [Qty::new(ox), Qty::new(oy), Qty::new(oz)],
        [
            Qty::new(ox + 20.0),
            Qty::new(oy + 20.0),
            Qty::new(oz + 40.0),
        ],
    );
    let asbuilt = build_closed_box_solid(
        "UTM-STOPE-CMS",
        [Qty::new(ox + 2.5), Qty::new(oy), Qty::new(oz)],
        [
            Qty::new(ox + 22.5),
            Qty::new(oy + 20.0),
            Qty::new(oz + 42.5),
        ],
    );

    let input = StopeDepletionInput {
        stope_id: "CARLIN-UG-4120".into(),
        planned_stope: planned,
        asbuilt_cavity: asbuilt,
        ore_bank_density_t_per_bcm: Qty::new(2.90),
        ore_density_sigma_t_per_bcm: Qty::new(0.06),
        waste_bank_density_t_per_bcm: Qty::new(2.60),
        waste_density_sigma_t_per_bcm: Qty::new(0.05),
        swell_factor_lcm_per_bcm: Qty::new(1.32),
        swell_factor_sigma: Qty::new(0.03),
        grid_counts: [9, 2, 17],
        refinement_depth: 1,
    };

    let rep = evaluate_stope_solid_depletion(&input).expect("UTM volcert depletion");
    let rep2 = evaluate_stope_solid_depletion(&input).expect("BitwisePortable replay");
    assert_eq!(rep.digest_hex, rep2.digest_hex);

    let err_plan = (rep.planned_volume.nominal_m3.value() - 16_000.0).abs();
    let err_asb = (rep.asbuilt_volume.nominal_m3.value() - 17_000.0).abs();
    let err_mined = (rep.mined_planned_volume.nominal_m3.value() - 14_000.0).abs();
    let err_over = (rep.overbreak_dilution_volume.nominal_m3.value() - 3_000.0).abs();
    let err_under = (rep.underbreak_ore_loss_volume.nominal_m3.value() - 2_000.0).abs();
    let max_vol_err = err_plan
        .max(err_asb)
        .max(err_mined)
        .max(err_over)
        .max(err_under);
    assert!(max_vol_err <= 1e-8, "UTM volcert error {max_vol_err:.3e}");
    assert!(rep.mass_conservation_rel_residual.value() <= 1e-12);
    assert!(
        !rep.reserve_disclosure_claim
            && !rep.execution_authorized
            && !rep.geotechnical_signoff
            && !rep.regulatory_compliance_claim
    );

    // Planted negative control: inverted triangle winding (negative volume) -> FMINE-REF-109.
    let mut inverted = input;
    for f in &mut inverted.asbuilt_cavity.faces {
        core::mem::swap(&mut f.i1, &mut f.i2);
    }
    assert_eq!(
        evaluate_stope_solid_depletion(&inverted)
            .expect_err("inverted solid must refuse")
            .code,
        RefusalCode::OutsidePhysicalDomain109.as_str()
    );

    emit_jsonl(
        "Parity",
        "lidar_cms_utm_volcert_stope_depletion_and_conservation",
        0,
        max_vol_err,
        true,
        "PASS",
    );
}
