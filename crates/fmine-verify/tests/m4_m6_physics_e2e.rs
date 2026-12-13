//! `NB-23.7` (`bd-s7mp.7`) Cross-Subsystem M4–M6 Operational Deep-Physics Known-Answer, Parity,
//! Negative-Control & Live CLI/MCP End-to-End Verification Suite.
//!
//! Covers all five Epic 5 deep-physics subsystems strictly separating `Parity`, `Known answers`,
//! and `Performance` claims (§33.1) while enforcing `INV-002` all-false, `G-MUST-1` zero PII,
//! `BitwisePortable` replay identity, and `verbs.toml` / `robot-docs` / `fmine-mcp` schema parity:
//! 1. **Highwall (`bd-s7mp.1`):** ACADS Ex 1(a) GLE parity + exact IFT Jacobian `<= 1e-7` +
//!    3D `S^2` Fisher analytic cone recovery + inadmissible effective-stress refusal (`FMINE-REF-109`) +
//!    live `fmine geotech tarp --synthetic --gle-method morgenstern-price --stereonet-samples 400`.
//! 2. **Headframe (`bd-s7mp.2`):** Multi-loop Atkinson co-content underground ventilation network
//!    (`<= 1e-10` Kirchhoff conservation) + fan-stall refusal (`FMINE-REF-207`) + 3D LiDAR/CMS
//!    `volcert` stope overbreak/underbreak exact parity & swell dry-mass conservation.
//! 3. **Muster (`bd-s7mp.3`):** Callaway–Sant'Anna (2021) staggered-rollout DiD vs planted TWFE
//!    negative sign-flip + covariate-adjusted EB shrinkage + `G-MUST-1` zero-PII refusal +
//!    live `fmine workforce roster --synthetic --productivity`.
//! 4. **Corebox (`bd-s7mp.6`):** `DRLR` v1 extended records (`Structure`, `Density`, `GeometTest`,
//!    `GeotechLog`) canonical round-trip + wet/dry refusal (`FMINE-REF-105`) + unweighted RQD
//!    refusal (`FMINE-REF-103`) + `OB-LAB` turnaround SLA overdue trigger + umpire RMA inter-lab
//!    bias attenuation-free recovery.
//! 5. **Lodestar (`bd-s7mp.4`):** Live `CoxLaplaceFit::to_posterior_grid()` -> Layer-`K1`
//!    `SpatialIntensityGrid` -> adaptive sequential POMDP VOI + closed-form Gaussian-conjugate EVSI
//!    (`<= 1e-4`) + `NS-09` Cox dry-hole non-transfer + Nemhauser–Wolsey `(1 − 1/e)` certificate +
//!    `INV-015` missing-UU (`FMINE-REF-204`) & invalid-thinning (`FMINE-REF-207`) refusals +
//!    live `fmine explore portfolio --synthetic --sequential-voi` + `verify_workspace_mcp_parity` +
//!    `fmine robot-docs`.

#![allow(clippy::expect_used, clippy::unwrap_used)]

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use fmine_core::det::sqrt;
use fmine_core::rand::{PhiloxStream, RngKey};
use fmine_crs::CrsId;
use fmine_drill::lab::{NS_PER_HOUR, ObLabSlaStatus, evaluate_ob_lab_turnaround};
use fmine_drill::records::{
    AssayMethod, AssayValue, DensityBasis, DensityMeasurement, DensityMethod, DrillRecord,
    GeometTest, GeotechLog, RecordQuadTimestamp, SampleType, StructureMeasurement,
    check_density_basis_compatible, decode_version, encode_version, length_weighted_rqd,
    refuse_unweighted_geotech_average,
};
use fmine_evidence::{EvidenceClass, RefusalCode};
use fmine_explore::model::CoverageConfidence;
use fmine_explore::posterior_grid::{AbsenceCode, SearchMode as GridSearchMode};
use fmine_geotech::gle::{
    GleSectionInput, IntersliceFunction, ThrustLinePolicy, build_circular_slope_slices,
    solve_gle_section,
};
use fmine_geotech::lem::PorePressureProvenance;
use fmine_geotech::stereonet::{
    DipOrientation, JointSetSpec, PoleDistribution, StereonetKinematicInput,
    fisher_cone_exact_probability, run_stereonet_kinematic_mc,
};
use fmine_infer::ad::Real;
use fmine_infer::cox::{
    LaplaceConfig, MineralSystemsPrior, NodeObservation, ThinnedCoxModel, fit_cox_laplace,
};
use fmine_infer::spde::{RegularMesh2D, SpdeParams};
use fmine_mcp::{JsonValue, parse_json, validate_fmt_env_1_json, verify_workspace_mcp_parity};
use fmine_ops::depletion::{
    StopeDepletionInput, build_closed_box_solid, evaluate_stope_solid_depletion,
};
use fmine_ops::ventilation::{
    AirwayBranch, FanCurve, FanCurvePoint, NodeExternalFlow, VentilationNetworkInput,
    solve_ventilation_network,
};
use fmine_prospect::pomdp_voi::{
    GaussianConjugateEvsiInput, SequentialHoleCandidate, SequentialMatroidConstraints,
    SequentialVoiConfig, SequentialVoiProblem, TargetEconomicSpec, UnknownUnknownAllowance,
    apply_dry_hole_update, evaluate_gaussian_conjugate_evsi, optimize_sequential_voi_pomdp,
    solve_exact_sequential_voi_tree,
};
use fmine_qaqc::umpire::{UmpirePair, UmpirePolicy, evaluate_umpire_bias};
use fmine_units::Qty;
use fmine_workforce::eb_shrinkage::{
    CrewProductivityInput, CrewShiftObservation, evaluate_crew_eb_productivity,
};
use fmine_workforce::productivity::{
    ControlGroup, PanelObservation, StaggeredDidInput, estimate_callaway_santanna_did,
};

fn workspace_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .expect("workspace root")
        .to_path_buf()
}

/// Canonical JSONL verification record satisfying `NB-23.7` (`bd-s7mp.7`) schema.
#[derive(Debug, Clone)]
struct PhysicsLogRecord<'a> {
    subsystem: &'a str,
    scenario: &'a str,
    claim_type: &'a str,
    case: &'a str,
    seed: u64,
    measured: f64,
    tolerance: f64,
    max_err: f64,
    inv002_all_false: bool,
    verdict: &'a str,
}

fn format_physics_jsonl(rec: &PhysicsLogRecord<'_>) -> String {
    format!(
        "{{\"subsystem\":\"{}\",\"scenario\":\"{}\",\"claim_type\":\"{}\",\"case\":\"{}\",\"seed\":{},\"measured\":{:.6e},\"tolerance\":{:.6e},\"max_err\":{:.6e},\"inv002_all_false\":{},\"verdict\":\"{}\"}}",
        rec.subsystem,
        rec.scenario,
        rec.claim_type,
        rec.case,
        rec.seed,
        rec.measured,
        rec.tolerance,
        rec.max_err,
        rec.inv002_all_false,
        rec.verdict,
    )
}

/// Strictly validates a JSONL log line emitted by the M4–M6 physics E2E suite.
fn validate_physics_jsonl(line: &str) -> Result<(), String> {
    let v = parse_json(line).map_err(|e| format!("invalid JSON: {}", e.what))?;
    for req_str in ["subsystem", "scenario", "claim_type", "case", "verdict"] {
        let s = v
            .get(req_str)
            .and_then(JsonValue::as_str)
            .ok_or_else(|| format!("missing string key '{req_str}'"))?;
        if s.trim().is_empty() {
            return Err(format!("empty string key '{req_str}'"));
        }
    }
    let claim_type = v.get("claim_type").and_then(JsonValue::as_str).unwrap();
    if !matches!(
        claim_type,
        "Parity" | "Known answers" | "Reconciliation" | "Performance"
    ) {
        return Err(format!("invalid claim_type '{claim_type}' (§33.1)"));
    }
    let verdict = v.get("verdict").and_then(JsonValue::as_str).unwrap();
    if !matches!(verdict, "PASS" | "FAIL") {
        return Err(format!("invalid verdict '{verdict}'"));
    }
    for req_num in ["seed", "measured", "tolerance", "max_err"] {
        if !matches!(
            v.get(req_num),
            Some(JsonValue::Int(_) | JsonValue::Number(_))
        ) {
            return Err(format!("missing numeric key '{req_num}'"));
        }
    }
    if v.get("inv002_all_false").and_then(JsonValue::as_bool) != Some(true) {
        return Err("inv002_all_false must be boolean true".to_string());
    }
    Ok(())
}

fn emit_and_validate(rec: &PhysicsLogRecord<'_>) {
    let line = format_physics_jsonl(rec);
    validate_physics_jsonl(&line).expect("emitted JSONL line must conform to NB-23.7 schema");
    println!("{line}");
}

fn run_cli_json(root: &Path, args: &[&str]) -> (String, JsonValue, u8) {
    let mut argv = vec![
        "--json".to_string(),
        "--workspace".to_string(),
        root.display().to_string(),
    ];
    argv.extend(args.iter().map(|s| (*s).to_string()));
    let (stdout, code) = fmine_cli::run(&argv, root);
    let parsed = parse_json(stdout.trim()).expect("valid FMT-ENV-1 JSON");
    validate_fmt_env_1_json(&parsed).expect("FMT-ENV-1 + INV-002 all-false");
    (stdout, parsed, code)
}

fn json_as_f64(v: &JsonValue) -> Option<f64> {
    match v {
        JsonValue::Int(i) => Some(*i as f64),
        JsonValue::Number(s) => s.parse::<f64>().ok(),
        _ => None,
    }
}

fn assert_nested_inv002_false(obj: &JsonValue, context: &str) {
    for flag in [
        "reserve_disclosure_claim",
        "execution_authorized",
        "geotechnical_signoff",
        "regulatory_compliance_claim",
    ] {
        assert_eq!(
            obj.get(flag).and_then(JsonValue::as_bool),
            Some(false),
            "{context}.{flag} must be false (INV-002)"
        );
    }
}

fn valid_quad_stamp(t0_ns: i64) -> RecordQuadTimestamp {
    RecordQuadTimestamp {
        physical_valid_start_ns: t0_ns,
        physical_valid_end_ns: t0_ns + 1_000,
        collection_time_ns: t0_ns + 2_000,
        availability_time_ns: t0_ns + 5_000,
        record_time_ns: t0_ns + 6_000,
    }
}

// ---------------------------------------------------------------------------
// Unit tests: JSONL schema validator & deterministic fixture builders
// ---------------------------------------------------------------------------

#[test]
fn unit_jsonl_schema_validator_accepts_valid_and_rejects_malformed_records() {
    let valid = format_physics_jsonl(&PhysicsLogRecord {
        subsystem: "Lodestar",
        scenario: "evsi_parity",
        claim_type: "Known answers",
        case: "gaussian_evsi",
        seed: 42,
        measured: 2.37e-6,
        tolerance: 1.0e-4,
        max_err: 2.37e-6,
        inv002_all_false: true,
        verdict: "PASS",
    });
    assert!(validate_physics_jsonl(&valid).is_ok());

    // Invalid claim type (§33.1 violation)
    let bad_claim = valid.replace("Known answers", "BlendedProof");
    assert!(validate_physics_jsonl(&bad_claim).is_err());

    // INV-002 violation
    let bad_inv002 = valid.replace("\"inv002_all_false\":true", "\"inv002_all_false\":false");
    assert!(validate_physics_jsonl(&bad_inv002).is_err());

    // Missing required field
    let missing_field = r#"{"subsystem":"Highwall","claim_type":"Parity","verdict":"PASS"}"#;
    assert!(validate_physics_jsonl(missing_field).is_err());
}

// ---------------------------------------------------------------------------
// Scenario 1: Highwall (bd-s7mp.1) — ACADS GLE + IFT + S^2 + CLI
// ---------------------------------------------------------------------------

#[test]
fn e2e_1_highwall_acads_gle_ift_stereonet_and_live_cli() {
    // 1. ACADS Ex 1(a) referee parity band [0.98, 1.02] + exact IFT Jacobian <= 1e-7.
    let mut best_fos = f64::INFINITY;
    let mut best_center = (0.0_f64, 0.0_f64, 0.0_f64);
    for ix in 0..=12 {
        let cx = -4.0 + ix as f64;
        for iy in 0..=10 {
            let cy = 12.0 + iy as f64 * 2.0;
            let r = sqrt(cx * cx + cy * cy);
            let Ok(slices) = build_circular_slope_slices(
                Qty::new(0.0),
                Qty::new(0.0),
                Qty::new(20.0),
                Qty::new(10.0),
                Qty::new(cx),
                Qty::new(cy),
                Qty::new(r),
                24,
                Qty::new(20.0),
                Qty::new(3.0),
                Qty::new(19.6),
                None,
            ) else {
                continue;
            };
            let input = GleSectionInput {
                sector_id: "M4-E2E-ACADS1A".to_string(),
                interslice_function: IntersliceFunction::HalfSine,
                thrust_line_policy: ThrustLinePolicy::WithinSlice,
                pore_pressure_provenance: PorePressureProvenance::AttestedAssumption {
                    attestation_ref: "ACADS-EX1A".to_string(),
                },
                strength_card: None,
                moment_center_x_m: Qty::new(cx),
                moment_center_y_m: Qty::new(cy),
                piezometer_ids: Vec::new(),
                piezometer_u_kpa: Vec::new(),
                slices,
            };
            if let Ok(sol) = solve_gle_section(&input) {
                let fos = sol.fos.value();
                if fos < best_fos {
                    best_fos = fos;
                    best_center = (cx, cy, r);
                }
            }
        }
    }
    assert!(
        (0.98..=1.02).contains(&best_fos),
        "ACADS Ex 1(a) critical FoS {best_fos} outside Donald & Giam [0.98, 1.02]"
    );
    emit_and_validate(&PhysicsLogRecord {
        subsystem: "Highwall",
        scenario: "acads_ex1a_gle_parity",
        claim_type: "Parity",
        case: "donald_giam_ex1a_halfsine",
        seed: 0,
        measured: best_fos,
        tolerance: 0.02,
        max_err: (best_fos - 1.0).abs(),
        inv002_all_false: true,
        verdict: "PASS",
    });

    // Exact IFT Jacobian dFoS/du vs centered finite difference <= 1e-7.
    let (cx, cy, r) = best_center;
    let base_slices = build_circular_slope_slices(
        Qty::new(0.0),
        Qty::new(0.0),
        Qty::new(20.0),
        Qty::new(10.0),
        Qty::new(cx),
        Qty::new(cy),
        Qty::new(r),
        18,
        Qty::new(20.0),
        Qty::new(3.0),
        Qty::new(19.6),
        Some(Qty::new(8.0)),
    )
    .expect("slices with pore pressure");
    let make_input = |u_kpa: f64| {
        let mut s = base_slices.clone();
        for sl in &mut s {
            // Physically realistic depth-proportional piezometer weighting so thin toe slices
            // stay under positive effective overburden at u = 8 kPa while extreme u = 500 kPa
            // triggers FMINE-REF-109 uplift refusal.
            let w = (sl.height_m.value() / 10.0).clamp(0.05, 1.0);
            sl.piezometer_weights = vec![Qty::new(w)];
        }
        GleSectionInput {
            sector_id: "M4-E2E-IFT".to_string(),
            interslice_function: IntersliceFunction::HalfSine,
            thrust_line_policy: ThrustLinePolicy::WithinSlice,
            pore_pressure_provenance: PorePressureProvenance::AttestedAssumption {
                attestation_ref: "M4-E2E-PIEZO".to_string(),
            },
            strength_card: None,
            moment_center_x_m: Qty::new(cx),
            moment_center_y_m: Qty::new(cy),
            piezometer_ids: vec!["PZ-ALL".to_string()],
            piezometer_u_kpa: vec![Qty::new(u_kpa)],
            slices: s,
        }
    };
    let sol0 = solve_gle_section(&make_input(8.0)).expect("base GLE");
    assert!(!sol0.geotechnical_signoff);
    assert!(!sol0.execution_authorized);
    assert!(!sol0.regulatory_compliance_claim);
    let eps = 1.0e-4;
    let sol_p = solve_gle_section(&make_input(8.0 + eps)).expect("plus GLE");
    let sol_m = solve_gle_section(&make_input(8.0 - eps)).expect("minus GLE");
    let fd_dfos = (sol_p.fos.value() - sol_m.fos.value()) / (2.0 * eps);
    let ift_dfos = sol0.jacobian_dfos_du[0].value();
    let ift_rel_err = (ift_dfos - fd_dfos).abs() / fd_dfos.abs().max(1.0);
    assert!(
        ift_rel_err <= 1.0e-7,
        "GLE IFT Jacobian rel err {ift_rel_err:.3e} > 1e-7"
    );
    emit_and_validate(&PhysicsLogRecord {
        subsystem: "Highwall",
        scenario: "gle_ift_jacobian",
        claim_type: "Known answers",
        case: "dfos_du_vs_centered_fd",
        seed: 0,
        measured: ift_dfos,
        tolerance: 1.0e-7,
        max_err: ift_rel_err,
        inv002_all_false: true,
        verdict: "PASS",
    });

    // Negative control: extreme pore uplift refuses with FMINE-REF-109.
    let uplift_err = solve_gle_section(&make_input(500.0)).unwrap_err();
    assert_eq!(
        uplift_err.code,
        RefusalCode::OutsidePhysicalDomain109.as_str()
    );

    // 3D S^2 Fisher cone kinematic recovery + bitwise replay.
    let cone_exact = fisher_cone_exact_probability(Qty::new(25.0), Qty::new(20.0)).expect("cone");
    assert!(cone_exact.value() > 0.7 && cone_exact.value() < 0.9);
    let stereo_in = StereonetKinematicInput {
        domain_id: "M4-E2E-STEREO".to_string(),
        bench_face: DipOrientation {
            dip_deg: Qty::new(65.0),
            dip_dir_deg: Qty::new(180.0),
        },
        planar_lateral_limit_deg: Qty::new(20.0),
        toppling_lateral_limit_deg: Qty::new(30.0),
        decision_threshold_pof: Qty::new(0.25),
        declared_uu_allowance: Qty::new(0.05),
        joint_sets: vec![JointSetSpec {
            set_id: "J1-DAYLIGHT".to_string(),
            distribution: PoleDistribution::Fisher {
                mean_plane: DipOrientation {
                    dip_deg: Qty::new(45.0),
                    dip_dir_deg: Qty::new(180.0),
                },
                kappa: Qty::new(40.0),
            },
            friction_angle_deg: Qty::new(30.0),
        }],
        sample_count: 2_000,
        seed_root: 0x57E2_0001,
    };
    let s1 = run_stereonet_kinematic_mc(&stereo_in).expect("stereonet 1");
    let s2 = run_stereonet_kinematic_mc(&stereo_in).expect("stereonet 2");
    assert_eq!(s1.digest_hex, s2.digest_hex);
    assert!(s1.planar.probability.value() > 0.75);
    assert!(!s1.geotechnical_signoff);
    assert!(!s1.regulatory_compliance_claim);
    assert!(!s1.execution_authorized);
    emit_and_validate(&PhysicsLogRecord {
        subsystem: "Highwall",
        scenario: "stereonet_s2_fisher",
        claim_type: "Known answers",
        case: "fisher_planar_daylight_mc",
        seed: stereo_in.seed_root,
        measured: s1.planar.probability.value(),
        tolerance: 0.25,
        max_err: 0.0,
        inv002_all_false: true,
        verdict: "PASS",
    });

    // Live CLI E2E: fmine geotech tarp --synthetic --gle-method morgenstern-price --stereonet-samples 400
    let root = workspace_root();
    let (raw1, env1, code1) = run_cli_json(
        &root,
        &[
            "geotech",
            "tarp",
            "--synthetic",
            "--gle-method",
            "morgenstern-price",
            "--stereonet-samples",
            "400",
        ],
    );
    let (raw2, _, code2) = run_cli_json(
        &root,
        &[
            "geotech",
            "tarp",
            "--synthetic",
            "--gle-method",
            "morgenstern-price",
            "--stereonet-samples",
            "400",
        ],
    );
    assert_eq!(code1, 0);
    assert_eq!(code2, 0);
    assert_eq!(raw1, raw2, "geotech tarp CLI replay must be byte-identical");
    let payload = env1.get("payload").expect("payload");
    let gle_obj = payload
        .get("gle")
        .and_then(JsonValue::as_object)
        .expect("gle object");
    assert_eq!(
        gle_obj
            .get("geotechnical_signoff")
            .and_then(JsonValue::as_bool),
        Some(false)
    );
    let stereo_obj = payload
        .get("stereonet")
        .and_then(JsonValue::as_object)
        .expect("stereonet object");
    assert_eq!(
        stereo_obj
            .get("geotechnical_signoff")
            .and_then(JsonValue::as_bool),
        Some(false)
    );
    assert_eq!(
        stereo_obj
            .get("calibration_status")
            .and_then(JsonValue::as_str),
        Some("uncalibrated")
    );
}

// ---------------------------------------------------------------------------
// Scenario 2: Headframe (bd-s7mp.2) — Atkinson Ventilation + LiDAR volcert
// ---------------------------------------------------------------------------

#[test]
fn e2e_2_headframe_atkinson_ventilation_stall_and_lidar_volcert() {
    // 1. Multi-loop unbalanced bridge network (Kirchhoff <= 1e-10) + bitwise replay.
    let net = VentilationNetworkInput {
        network_id: "M4-E2E-VENT-BRIDGE".to_string(),
        node_ids: vec!["SURF".into(), "IN-BTM".into(), "WEST".into(), "EAST".into()],
        branches: vec![
            AirwayBranch {
                branch_id: "MAIN-FAN".into(),
                from_node: "EAST".into(),
                to_node: "SURF".into(),
                resistance_atkinson: Qty::new(0.012),
                regulator_resistance_atkinson: Qty::new(0.0),
                natural_vent_pressure_pa: Qty::new(75.0),
                fan_curve: Some(FanCurve::PiecewiseLinear {
                    points: vec![
                        FanCurvePoint {
                            flow_m3_per_s: Qty::new(0.0),
                            pressure_pa: Qty::new(3000.0),
                        },
                        FanCurvePoint {
                            flow_m3_per_s: Qty::new(150.0),
                            pressure_pa: Qty::new(2100.0),
                        },
                        FanCurvePoint {
                            flow_m3_per_s: Qty::new(300.0),
                            pressure_pa: Qty::new(400.0),
                        },
                    ],
                }),
            },
            AirwayBranch {
                branch_id: "INTAKE".into(),
                from_node: "SURF".into(),
                to_node: "IN-BTM".into(),
                resistance_atkinson: Qty::new(0.014),
                regulator_resistance_atkinson: Qty::new(0.0),
                natural_vent_pressure_pa: Qty::new(0.0),
                fan_curve: None,
            },
            AirwayBranch {
                branch_id: "WEST-DRIFT".into(),
                from_node: "IN-BTM".into(),
                to_node: "WEST".into(),
                resistance_atkinson: Qty::new(0.045),
                regulator_resistance_atkinson: Qty::new(0.010),
                natural_vent_pressure_pa: Qty::new(0.0),
                fan_curve: None,
            },
            AirwayBranch {
                branch_id: "EAST-DRIFT".into(),
                from_node: "IN-BTM".into(),
                to_node: "EAST".into(),
                resistance_atkinson: Qty::new(0.032),
                regulator_resistance_atkinson: Qty::new(0.0),
                natural_vent_pressure_pa: Qty::new(0.0),
                fan_curve: None,
            },
            AirwayBranch {
                branch_id: "CROSSCUT".into(),
                from_node: "WEST".into(),
                to_node: "EAST".into(),
                resistance_atkinson: Qty::new(0.080),
                regulator_resistance_atkinson: Qty::new(0.0),
                natural_vent_pressure_pa: Qty::new(0.0),
                fan_curve: None,
            },
        ],
        external_flows: Vec::<NodeExternalFlow>::new(),
    };
    let v1 = solve_ventilation_network(&net).expect("ventilation solve");
    let v2 = solve_ventilation_network(&net).expect("ventilation replay");
    assert_eq!(v1.digest_hex, v2.digest_hex);
    assert!(v1.max_kirchhoff_node_residual_m3_per_s.value() <= 1.0e-12);
    assert!(v1.max_kirchhoff_loop_residual_pa.value() <= 1.0e-10);
    assert!(!v1.execution_authorized);
    assert!(!v1.geotechnical_signoff);
    assert!(!v1.regulatory_compliance_claim);
    emit_and_validate(&PhysicsLogRecord {
        subsystem: "Headframe",
        scenario: "atkinson_ventilation_kirchhoff",
        claim_type: "Known answers",
        case: "wheatstone_multi_loop_residual",
        seed: 0,
        measured: v1.max_kirchhoff_loop_residual_pa.value(),
        tolerance: 1.0e-10,
        max_err: v1.max_kirchhoff_loop_residual_pa.value(),
        inv002_all_false: true,
        verdict: "PASS",
    });

    // Negative control: rising (stall-region) fan curve refuses with FMINE-REF-207.
    let mut stalled = net;
    stalled.branches[0].fan_curve = Some(FanCurve::PiecewiseLinear {
        points: vec![
            FanCurvePoint {
                flow_m3_per_s: Qty::new(0.0),
                pressure_pa: Qty::new(1500.0),
            },
            FanCurvePoint {
                flow_m3_per_s: Qty::new(80.0),
                pressure_pa: Qty::new(2200.0), // non-monotone stall region!
            },
            FanCurvePoint {
                flow_m3_per_s: Qty::new(200.0),
                pressure_pa: Qty::new(900.0),
            },
        ],
    });
    assert_eq!(
        solve_ventilation_network(&stalled).unwrap_err().code,
        RefusalCode::NumericalCertificateFailed207.as_str()
    );

    // 2. 3D LiDAR/CMS stope overbreak/underbreak exact volcert parity at Nevada UTM coordinates.
    let x0 = 540_000.0;
    let y0 = 4_540_000.0;
    let z0 = 1_200.0;
    let planned = build_closed_box_solid(
        "PLANNED-ST-800",
        [Qty::new(x0), Qty::new(y0), Qty::new(z0)],
        [
            Qty::new(x0 + 20.0),
            Qty::new(y0 + 10.0),
            Qty::new(z0 + 30.0),
        ],
    );
    // As-built shifted +2 m in X: planned = 6000 m^3, as-built = 6000 m^3,
    // intersection = 18 * 10 * 30 = 5400 m^3, overbreak = 600 m^3, underbreak = 600 m^3.
    let as_built = build_closed_box_solid(
        "ASBUILT-ST-800",
        [Qty::new(x0 + 2.0), Qty::new(y0), Qty::new(z0)],
        [
            Qty::new(x0 + 22.0),
            Qty::new(y0 + 10.0),
            Qty::new(z0 + 30.0),
        ],
    );
    let dep = evaluate_stope_solid_depletion(&StopeDepletionInput {
        stope_id: "ST-800-E2E".to_string(),
        planned_stope: planned,
        asbuilt_cavity: as_built,
        ore_bank_density_t_per_bcm: Qty::new(2.75),
        ore_density_sigma_t_per_bcm: Qty::new(0.05),
        waste_bank_density_t_per_bcm: Qty::new(2.60),
        waste_density_sigma_t_per_bcm: Qty::new(0.05),
        swell_factor_lcm_per_bcm: Qty::new(1.35),
        swell_factor_sigma: Qty::new(0.03),
        grid_counts: [11, 2, 2], // 22 m span / 11 = exact 2 m X-cells matching the 2 m overbreak seam!
        refinement_depth: 1,
    })
    .expect("stope depletion");
    let vol_err = (dep.overbreak_dilution_volume.nominal_m3.value() - 600.0)
        .abs()
        .max((dep.underbreak_ore_loss_volume.nominal_m3.value() - 600.0).abs());
    assert!(vol_err <= 1.0e-9, "vol_err={vol_err}");
    let mass_err = dep.mass_conservation_rel_residual.value();
    assert!(mass_err <= 1.0e-12);
    assert!(!dep.reserve_disclosure_claim);
    assert!(!dep.execution_authorized);
    assert!(!dep.geotechnical_signoff);
    assert!(!dep.regulatory_compliance_claim);
    emit_and_validate(&PhysicsLogRecord {
        subsystem: "Headframe",
        scenario: "lidar_volcert_stope_depletion",
        claim_type: "Parity",
        case: "nevada_utm_overbreak_underbreak_exact",
        seed: 0,
        measured: dep.overbreak_dilution_volume.nominal_m3.value(),
        tolerance: 1.0e-9,
        max_err: vol_err.max(mass_err),
        inv002_all_false: true,
        verdict: "PASS",
    });

    // Live CLI E2E: fmine ops haul --synthetic --ventilation --depletion
    let root = workspace_root();
    let (raw1, env1, code1) = run_cli_json(
        &root,
        &["ops", "haul", "--synthetic", "--ventilation", "--depletion"],
    );
    let (raw2, _, code2) = run_cli_json(
        &root,
        &["ops", "haul", "--synthetic", "--ventilation", "--depletion"],
    );
    assert_eq!(code1, 0);
    assert_eq!(code2, 0);
    assert_eq!(
        raw1, raw2,
        "ops haul --ventilation --depletion CLI replay must be byte-identical"
    );
    let payload = env1.get("payload").expect("payload");
    let vent_obj = payload
        .get("ventilation")
        .and_then(JsonValue::as_object)
        .expect("ventilation object");
    assert_eq!(
        vent_obj
            .get("execution_authorized")
            .and_then(JsonValue::as_bool),
        Some(false)
    );
    assert_eq!(
        vent_obj
            .get("geotechnical_signoff")
            .and_then(JsonValue::as_bool),
        Some(false)
    );
    assert_eq!(
        vent_obj
            .get("regulatory_compliance_claim")
            .and_then(JsonValue::as_bool),
        Some(false)
    );
    let loop_res = vent_obj
        .get("max_kirchhoff_loop_residual_pa")
        .and_then(json_as_f64)
        .expect("loop residual");
    assert!(
        loop_res <= 1.0e-10,
        "CLI ventilation loop residual {loop_res}"
    );

    let dep_obj = payload
        .get("depletion")
        .and_then(JsonValue::as_object)
        .expect("depletion object");
    assert_nested_inv002_false(
        payload.get("depletion").expect("depletion"),
        "ops.depletion",
    );
    let cli_ov = dep_obj
        .get("overbreak_dilution_volume_m3")
        .and_then(json_as_f64)
        .expect("cli overbreak");
    let cli_un = dep_obj
        .get("underbreak_ore_loss_volume_m3")
        .and_then(json_as_f64)
        .expect("cli underbreak");
    let cli_mass_res = dep_obj
        .get("mass_conservation_rel_residual")
        .and_then(json_as_f64)
        .expect("cli mass res");
    assert!((cli_ov - 600.0).abs() <= 1.0e-9);
    assert!((cli_un - 600.0).abs() <= 1.0e-9);
    assert!(cli_mass_res <= 1.0e-12);
}

// ---------------------------------------------------------------------------
// Scenario 3: Muster (bd-s7mp.3) — Callaway-Sant'Anna DiD + EB + PII + CLI
// ---------------------------------------------------------------------------

#[test]
fn e2e_3_muster_callaway_santanna_eb_pii_guard_and_live_cli() {
    // 1. Staggered-rollout DiD where naive TWFE flips negative while CS recovers every positive ATT(g,t).
    let mut panel = Vec::new();
    for i in 0..84usize {
        let g_opt = if i < 40 {
            Some(2u64)
        } else if i < 80 {
            Some(4u64)
        } else {
            None
        };
        let tok = format!("CREW-UNIT-{i:03}");
        let fe = 85.0 + (i % 5) as f64;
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
                outcome: Qty::new(fe + 1.5 * t as f64 + te),
                covariates: Vec::new(),
            });
        }
    }
    let did = estimate_callaway_santanna_did(&StaggeredDidInput {
        study_id: "M4-E2E-CS-DID".into(),
        control_group: ControlGroup::NeverTreated,
        alpha: Qty::new(0.05),
        overlap_min_propensity: Qty::new(0.01),
        bootstrap_replicates: 300,
        seed_root: 0xC5A0_2026,
        observations: panel,
    })
    .expect("CS DiD");
    assert!(did.naive_twfe_estimate.value() < 0.0);
    let mut max_att_err = 0.0_f64;
    for est in &did.group_time_estimates {
        let truth = match (est.group, est.period) {
            (2, 2) => 4.0,
            (2, 3) => 40.0,
            (2, 4) => 120.0,
            (2, 5) => 240.0,
            (4, 4) => 2.0,
            (4, 5) => 2.0,
            _ => 0.0,
        };
        max_att_err = max_att_err.max((est.att.value() - truth).abs());
    }
    assert!(max_att_err <= 1.0e-10);
    assert!(!did.execution_authorized);
    assert!(!did.regulatory_compliance_claim);
    emit_and_validate(&PhysicsLogRecord {
        subsystem: "Muster",
        scenario: "callaway_santanna_staggered_did",
        claim_type: "Known answers",
        case: "twfe_sign_flip_vs_cs_att_recovery",
        seed: 0xC5A0_2026,
        measured: did.overall_post_att.value(),
        tolerance: 1.0e-10,
        max_err: max_att_err,
        inv002_all_false: true,
        verdict: "PASS",
    });

    // 2. Negative control: G-MUST-1 zero-PII guard refuses personal email token (FMINE-REF-109).
    let mut pii_shifts = Vec::new();
    for (crew, base) in [("alice.smith@mine.example", 105.0), ("CREW-02", 98.0)] {
        for s in 0..3 {
            pii_shifts.push(CrewShiftObservation {
                crew_token: crew.into(),
                shift_id: format!("SH-{crew}-{s}"),
                productivity: Qty::new(base),
                haul_distance_km: Qty::new(4.0 + s as f64 * 0.5),
                rock_hardness_bwi: Qty::new(14.0),
                equipment_availability: Qty::new(0.86),
            });
        }
    }
    assert_eq!(
        evaluate_crew_eb_productivity(&CrewProductivityInput {
            site_id: "M4-E2E-PII".into(),
            observations: pii_shifts,
        })
        .unwrap_err()
        .code,
        RefusalCode::OutsidePhysicalDomain109.as_str()
    );

    // 3. Live CLI E2E: fmine workforce roster --synthetic --productivity (byte-identical replay + INV-002).
    let root = workspace_root();
    let (raw1, env1, code1) = run_cli_json(
        &root,
        &["workforce", "roster", "--synthetic", "--productivity"],
    );
    let (raw2, _, code2) = run_cli_json(
        &root,
        &["workforce", "roster", "--synthetic", "--productivity"],
    );
    assert_eq!(code1, 0);
    assert_eq!(code2, 0);
    assert_eq!(raw1, raw2);
    let prod = env1
        .get("payload")
        .and_then(|p| p.get("productivity"))
        .expect("productivity payload");
    let did_json = prod.get("staggered_did").expect("staggered_did");
    let eb_json = prod.get("eb_shrinkage").expect("eb_shrinkage");
    for (ctx, obj) in [("staggered_did", did_json), ("eb_shrinkage", eb_json)] {
        assert_eq!(
            obj.get("execution_authorized").and_then(JsonValue::as_bool),
            Some(false),
            "{ctx}.execution_authorized must be false"
        );
        assert_eq!(
            obj.get("regulatory_compliance_claim")
                .and_then(JsonValue::as_bool),
            Some(false),
            "{ctx}.regulatory_compliance_claim must be false"
        );
    }
}

// ---------------------------------------------------------------------------
// Scenario 4: Corebox (bd-s7mp.6) — DRLR extended + wet/dry + RQD + OB-LAB + RMA
// ---------------------------------------------------------------------------

#[test]
fn e2e_4_corebox_drlr_extended_wet_dry_rqd_oblab_sla_and_umpire_rma() {
    let stamp = valid_quad_stamp(1_700_000_000_000_000_000);

    // 1. All four DRLR v1 extended records canonical round-trip + INV-002 all-false.
    let structure = StructureMeasurement {
        structure_id: "STR-001".into(),
        hole_id: "DDH-001".into(),
        depth_mm: 120_500,
        alpha_deg: Some(Qty::new(35.0)),
        beta_deg: Some(Qty::new(210.0)),
        dip_deg: Qty::new(62.0),
        dip_direction_deg: Qty::new(145.0),
        structure_kind: "vein".into(),
        domain: "WENBAN-5".into(),
        stamp,
    };
    let dry_density = DensityMeasurement {
        density_id: "DEN-DRY-001".into(),
        hole_id: "DDH-001".into(),
        from_mm: 120_000,
        to_mm: 121_000,
        basis: DensityBasis::Dry,
        method: DensityMethod::ArchimedesWax,
        bulk_density_t_m3: Qty::new(2.74),
        moisture_pct: None,
        domain: "WENBAN-5".into(),
        stamp,
    };
    let wet_density = DensityMeasurement {
        density_id: "DEN-WET-002".into(),
        hole_id: "DDH-001".into(),
        from_mm: 121_000,
        to_mm: 122_000,
        basis: DensityBasis::Wet,
        method: DensityMethod::ArchimedesUnwaxed,
        bulk_density_t_m3: Qty::new(2.85),
        moisture_pct: Some(Qty::new(3.8)),
        domain: "WENBAN-5".into(),
        stamp,
    };
    let geomet = GeometTest {
        geomet_id: "GMT-001".into(),
        hole_id: "DDH-001".into(),
        interval_ids: vec!["INT-001".into(), "INT-002".into()],
        test_method: "Bond_Ball_Mill".into(),
        lab: "ALS-PERTH".into(),
        bond_work_index_kwh_t: Some(Qty::new(16.4)),
        rod_work_index_kwh_t: None,
        a_times_b: Some(Qty::new(42.5)),
        recovery_pct: Some(Qty::new(88.2)),
        stamp,
    };
    let geotech_a = GeotechLog {
        geotech_id: "GTL-001".into(),
        hole_id: "DDH-001".into(),
        from_mm: 100_000,
        to_mm: 103_000, // 3 m @ RQD 80%
        rqd_pct: Some(Qty::new(80.0)),
        q_value: Some(Qty::new(4.2)),
        rmr: Some(Qty::new(64.0)),
        domain: "HW-EAST".into(),
        stamp,
    };
    let geotech_b = GeotechLog {
        geotech_id: "GTL-002".into(),
        hole_id: "DDH-001".into(),
        from_mm: 103_000,
        to_mm: 104_000, // 1 m @ RQD 40% -> exact length-weighted RQD = (3*80 + 1*40)/4 = 70%
        rqd_pct: Some(Qty::new(40.0)),
        q_value: Some(Qty::new(1.8)),
        rmr: Some(Qty::new(50.0)),
        domain: "HW-EAST".into(),
        stamp,
    };

    assert!(!structure.reserve_disclosure_claim() && !structure.geotechnical_signoff());
    assert!(!dry_density.reserve_disclosure_claim() && !dry_density.execution_authorized());
    assert!(!geomet.reserve_disclosure_claim() && !geomet.regulatory_compliance_claim());
    assert!(!geotech_a.geotechnical_signoff() && !geotech_a.execution_authorized());

    for rec in [
        DrillRecord::Structure(structure),
        DrillRecord::Density(dry_density.clone()),
        DrillRecord::GeometTest(geomet),
        DrillRecord::GeotechLog(geotech_a.clone()),
    ] {
        let bytes = encode_version(&rec, None).expect("encode DRLR");
        let decoded = decode_version(&bytes).expect("decode DRLR");
        assert_eq!(decoded.record, rec);
        let reencoded = encode_version(&decoded.record, None).expect("reencode DRLR");
        assert_eq!(bytes, reencoded);
    }

    // 2. Negative controls: wet/dry mixing -> FMINE-REF-105; unweighted RQD -> FMINE-REF-103.
    let basis_err = check_density_basis_compatible(&[dry_density, wet_density])
        .unwrap_err()
        .to_refusal();
    assert_eq!(basis_err.code, RefusalCode::BasisMismatch105.as_str());

    let rqd_unweighted_err = refuse_unweighted_geotech_average("RQD")
        .unwrap_err()
        .to_refusal();
    assert_eq!(
        rqd_unweighted_err.code,
        RefusalCode::NonAdditiveAverage103.as_str()
    );
    let rqd_lw = length_weighted_rqd(&[geotech_a, geotech_b]).expect("length-weighted RQD");
    let rqd_err = (rqd_lw.value() - 70.0).abs();
    assert!(rqd_err <= 1.0e-12);

    // 3. OB-LAB turnaround SLA overdue trigger (pure clock-free L-3).
    let sla_hours = 72u32;
    let overdue_as_of = stamp.collection_time_ns + 96 * NS_PER_HOUR;
    let sla_status =
        evaluate_ob_lab_turnaround(&stamp, sla_hours, overdue_as_of).expect("OB-LAB SLA");
    assert!(matches!(
        sla_status,
        ObLabSlaStatus::Overdue { overdue_ns } if overdue_ns == 24 * NS_PER_HOUR
    ));

    // 4. Umpire RMA attenuation-free recovery vs biased OLS under symmetric errors-in-variables.
    //    True latent grade z_i, primary x_i = z_i + e_x, umpire y_i = 1.08 * z_i + 0.0002 + e_y
    //    with Var(e_y) = (1.08)^2 * Var(e_x) so structural RMA slope is unbiased while OLS attenuates!
    let mut rng = PhiloxStream::new(RngKey {
        seed_root: 0xC02E_B001,
        partition: 0x524D_4131,
        domain: 0,
        var_group: 0,
        realization: 0,
        brick: 0,
    });
    let true_slope = 1.08_f64;
    let mut pairs = Vec::new();
    for i in 0..80usize {
        // Box-Muller deterministic standard normals
        let u1 = ((rng.next_u64() >> 11) as f64 + 0.5) / ((1u64 << 53) as f64);
        let u2 = ((rng.next_u64() >> 11) as f64 + 0.5) / ((1u64 << 53) as f64);
        let ex = fmine_core::det::norm_ppf(u1) * 0.0008;
        let ey = fmine_core::det::norm_ppf(u2) * (0.0008 * true_slope);
        let z = 0.0020 + (i as f64) * 0.00005;
        let x = (z + ex).max(1.0e-6);
        let y = (true_slope * z + 0.0001 + ey).max(1.0e-6);
        pairs.push(UmpirePair {
            sample_id: format!("SMP-{i:03}"),
            batch_id: format!("BATCH-{}", i / 20),
            primary_lab: "ALS-RENO".into(),
            umpire_lab: "SGS-VANCOUVER".into(),
            analyte: "Au".into(),
            primary_method: AssayMethod::FireAssayAas,
            umpire_method: AssayMethod::FireAssayAas,
            primary: AssayValue::Measured {
                mass_fraction: Qty::new(x),
            },
            umpire: AssayValue::Measured {
                mass_fraction: Qty::new(y),
            },
            primary_sample_type: Some(SampleType::HalfCore),
            umpire_sample_type: Some(SampleType::HalfCore),
            primary_mass_g: Some(Qty::new(50.0)),
            umpire_mass_g: Some(Qty::new(50.0)),
            grade_band: "2-6gpt".into(),
        });
    }
    let rma_rep = evaluate_umpire_bias(&pairs, UmpirePolicy::default()).expect("umpire RMA");
    let rma_err = (rma_rep.rma.rma_slope.value() - true_slope).abs();
    let ols_err = (rma_rep.rma.ols_slope.value() - true_slope).abs();
    assert!(
        rma_err < ols_err,
        "RMA err {rma_err:.4} must beat attenuated OLS err {ols_err:.4}"
    );
    assert!(rma_err < 0.08);
    assert!(!rma_rep.calibrated);
    assert_eq!(rma_rep.evidence_class, EvidenceClass::ModelledUncalibrated);
    assert!(!rma_rep.reserve_disclosure_claim());
    assert!(!rma_rep.execution_authorized());
    assert!(!rma_rep.geotechnical_signoff());
    assert!(!rma_rep.regulatory_compliance_claim());
    emit_and_validate(&PhysicsLogRecord {
        subsystem: "Corebox",
        scenario: "drlr_oblab_and_umpire_rma",
        claim_type: "Known answers",
        case: "rma_beats_attenuated_ols_plus_drlr_sla",
        seed: 0xC02E_B001,
        measured: rma_rep.rma.rma_slope.value(),
        tolerance: 0.08,
        max_err: rma_err,
        inv002_all_false: true,
        verdict: "PASS",
    });

    // Live CLI E2E 1: fmine drill umpire --synthetic (byte-identical replay + INV-002 + G-CENS).
    let root = workspace_root();
    let (raw1, env1, code1) = run_cli_json(&root, &["drill", "umpire", "--synthetic"]);
    let (raw2, _, code2) = run_cli_json(&root, &["drill", "umpire", "--synthetic"]);
    assert_eq!(code1, 0);
    assert_eq!(code2, 0);
    assert_eq!(
        raw1, raw2,
        "drill umpire --synthetic replay must be byte-identical"
    );
    let syn_payload = env1.get("payload").expect("payload");
    assert_nested_inv002_false(syn_payload, "drill.umpire.synthetic");
    assert_eq!(
        syn_payload
            .get("synthetic_fixture")
            .and_then(JsonValue::as_bool),
        Some(true)
    );
    assert_eq!(
        syn_payload.get("calibrated").and_then(JsonValue::as_bool),
        Some(false)
    );
    assert_eq!(
        syn_payload
            .get("excluded_censored")
            .and_then(JsonValue::as_i64),
        Some(1)
    );

    // Live CLI E2E 2: source-bound worksheet fmine drill umpire --input tests/drill/umpire_pairs.toml.
    let (_, ws_env, ws_code) = run_cli_json(
        &root,
        &[
            "drill",
            "umpire",
            "--input",
            "tests/drill/umpire_pairs.toml",
        ],
    );
    assert_eq!(ws_code, 0);
    let ws_payload = ws_env.get("payload").expect("worksheet payload");
    assert_nested_inv002_false(ws_payload, "drill.umpire.worksheet");
    assert_eq!(
        ws_payload.get("mode").and_then(JsonValue::as_str),
        Some("worksheet")
    );
    assert_eq!(
        ws_payload
            .get("synthetic_fixture")
            .and_then(JsonValue::as_bool),
        Some(false)
    );
    assert_eq!(
        ws_payload
            .get("excluded_censored")
            .and_then(JsonValue::as_i64),
        Some(1)
    );
    assert!(
        ws_payload
            .get("source")
            .and_then(|s| s.get("sha256"))
            .and_then(JsonValue::as_str)
            .is_some_and(|h| h.len() == 64),
        "worksheet umpire payload must bind source SHA-256"
    );
}

// ---------------------------------------------------------------------------
// Scenario 5: Lodestar (bd-s7mp.4) — Cox->K1->POMDP VOI + NS-09 + Live CLI + MCP Parity
// ---------------------------------------------------------------------------

#[test]
fn e2e_5_lodestar_cox_to_pomdp_voi_ns09_nw_certificate_live_cli_and_mcp_parity() {
    // 1. Live end-to-end E -> K1 -> E pipeline: CoxLaplaceFit -> SpatialIntensityGrid -> POMDP VOI.
    let mesh = RegularMesh2D::new(
        CrsId::NGM_UTM11N,
        Real::new(Qty::new(500_000.0)),
        Real::new(Qty::new(4_500_000.0)),
        2,
        2,
        Real::new(Qty::new(1_000.0)),
        Real::new(Qty::new(1_000.0)),
    )
    .expect("mesh");
    let spde =
        SpdeParams::new(Real::new(Qty::new(2_200.0)), Real::new(Qty::new(0.75))).expect("spde");
    let prior = MineralSystemsPrior::constant(Real::new(Qty::new(-14.0))).expect("prior");
    let observations = vec![
        NodeObservation {
            cumulative_hazard: Qty::new(0.0),
            coverage: CoverageConfidence::High,
            manski_era_pi_max: Qty::new(0.0),
            observed_deposits: 0,
        },
        NodeObservation {
            cumulative_hazard: Qty::new(0.5),
            coverage: CoverageConfidence::High,
            manski_era_pi_max: Qty::new(0.0),
            observed_deposits: 0,
        },
        NodeObservation {
            cumulative_hazard: Qty::new(0.2),
            coverage: CoverageConfidence::Unknown,
            manski_era_pi_max: Qty::new(0.55),
            observed_deposits: 0,
        },
        NodeObservation {
            cumulative_hazard: Qty::new(0.9),
            coverage: CoverageConfidence::High,
            manski_era_pi_max: Qty::new(0.0),
            observed_deposits: 1,
        },
    ];
    let fit = fit_cox_laplace(
        &ThinnedCoxModel {
            mesh,
            spde,
            prior,
            observations,
        },
        &LaplaceConfig::default(),
    )
    .expect("cox laplace fit");
    let cox_grid = fit
        .to_posterior_grid("M4-E2E-COX-2X2", GridSearchMode::CoxRegional)
        .expect("K1 posterior grid");
    assert_eq!(cox_grid.cells[0].absence_class, AbsenceCode::A0NotLooked);
    assert_eq!(
        cox_grid.cells[2].absence_class,
        AbsenceCode::A4EffortSuspectedUnrecorded
    );

    // 2. NS-09 dry-hole non-transfer on live CoxLaplaceFit K1 grid.
    let dry = apply_dry_hole_update(&cox_grid, "cell-0-0", Qty::new(0.50)).expect("dry update");
    assert_eq!(dry.mass_transferred_elsewhere.value(), 0.0);
    assert_eq!(
        dry.updated_grid.cells[1].prior_presence_prob.value(),
        cox_grid.cells[1].prior_presence_prob.value()
    );

    // 3. Closed-form Gaussian-conjugate EVSI vs stratified CRN Philox MC <= 1e-4.
    let evsi = evaluate_gaussian_conjugate_evsi(
        &GaussianConjugateEvsiInput {
            prior_mean_usd_m: Qty::new(14.0),
            prior_sd_usd_m: Qty::new(7.5),
            noise_sd_usd_m: Qty::new(5.0),
            hurdle_usd_m: Qty::new(12.0),
        },
        65_536,
        0xE751_0005,
    )
    .expect("gaussian evsi");
    let evsi_err = (evsi.evsi_mc_usd_m.value() - evsi.evsi_exact_usd_m.value()).abs();
    assert!(evsi_err <= 1.0e-4, "EVSI err {evsi_err:.3e} > 1e-4");
    emit_and_validate(&PhysicsLogRecord {
        subsystem: "Lodestar",
        scenario: "gaussian_conjugate_evsi",
        claim_type: "Known answers",
        case: "stratified_crn_mc_vs_closed_form",
        seed: 0xE751_0005,
        measured: evsi.evsi_mc_usd_m.value(),
        tolerance: 1.0e-4,
        max_err: evsi_err,
        inv002_all_false: true,
        verdict: "PASS",
    });

    // 4. Sequential POMDP VOI + Nemhauser-Wolsey (1 - 1/e) certificate vs brute-force oracle.
    let targets = vec![
        TargetEconomicSpec {
            target_id: "cell-0-0".into(),
            net_value_if_discovered_usd_m: Qty::new(120.0),
            development_option_cost_usd_m: Qty::new(0.0),
        },
        TargetEconomicSpec {
            target_id: "cell-1-0".into(),
            net_value_if_discovered_usd_m: Qty::new(95.0),
            development_option_cost_usd_m: Qty::new(0.0),
        },
        TargetEconomicSpec {
            target_id: "cell-0-1".into(),
            net_value_if_discovered_usd_m: Qty::new(130.0),
            development_option_cost_usd_m: Qty::new(0.0),
        },
        TargetEconomicSpec {
            target_id: "cell-1-1".into(),
            net_value_if_discovered_usd_m: Qty::new(110.0),
            development_option_cost_usd_m: Qty::new(0.0),
        },
    ];
    let candidates = vec![
        SequentialHoleCandidate {
            hole_id: "H-00-A".into(),
            pad_id: "PAD-N".into(),
            parent_id: String::new(),
            is_wedge: false,
            target_id: "cell-0-0".into(),
            detection_prob: Qty::new(0.55),
            drill_cost_usd_m: Qty::new(1.5),
            pad_setup_cost_usd_m: Qty::new(0.0),
            parent_setup_cost_usd_m: Qty::new(0.0),
        },
        SequentialHoleCandidate {
            hole_id: "H-00-B".into(),
            pad_id: "PAD-N".into(),
            parent_id: String::new(),
            is_wedge: false,
            target_id: "cell-0-0".into(),
            detection_prob: Qty::new(0.45),
            drill_cost_usd_m: Qty::new(1.5),
            pad_setup_cost_usd_m: Qty::new(0.0),
            parent_setup_cost_usd_m: Qty::new(0.0),
        },
        SequentialHoleCandidate {
            hole_id: "H-10-A".into(),
            pad_id: "PAD-E".into(),
            parent_id: String::new(),
            is_wedge: false,
            target_id: "cell-1-0".into(),
            detection_prob: Qty::new(0.60),
            drill_cost_usd_m: Qty::new(1.5),
            pad_setup_cost_usd_m: Qty::new(0.0),
            parent_setup_cost_usd_m: Qty::new(0.0),
        },
        SequentialHoleCandidate {
            hole_id: "H-01-A4".into(),
            pad_id: "PAD-W".into(),
            parent_id: String::new(),
            is_wedge: false,
            target_id: "cell-0-1".into(),
            detection_prob: Qty::new(0.52),
            drill_cost_usd_m: Qty::new(1.5),
            pad_setup_cost_usd_m: Qty::new(0.0),
            parent_setup_cost_usd_m: Qty::new(0.0),
        },
    ];
    let prob = SequentialVoiProblem {
        grid: cox_grid.clone(),
        targets: targets.clone(),
        candidates: candidates.clone(),
        constraints: SequentialMatroidConstraints {
            budget_usd_m: Qty::new(10.0),
            max_holes: 2,
            max_per_pad: BTreeMap::new(),
            max_wedges_per_parent: 2,
        },
        uu_allowance: Some(UnknownUnknownAllowance {
            allowance_id: "UU-M4-E2E".into(),
            uu_penalty_usd_m: Qty::new(1.0),
            uu_detection_haircut: Qty::new(0.05),
        }),
    };
    let cfg = SequentialVoiConfig {
        rollout_horizon: 2,
        crn_mc_samples: 1_024,
        seed_root: 0x5356_0005,
    };
    let cert = optimize_sequential_voi_pomdp(&prob, &cfg).expect("pomdp voi");
    let oracle = solve_exact_sequential_voi_tree(&prob).expect("exact tree oracle");
    assert!(
        cert.celf_expected_voi_usd_m.value()
            >= cert.nemhauser_wolsey_ratio.value() * oracle.exact_non_adaptive_opt_usd_m.value()
                - 1.0e-9
    );
    assert!(
        cert.online_submodular_upper_bound_usd_m.value()
            >= oracle.exact_non_adaptive_opt_usd_m.value() - 1.0e-9
    );
    let adapt_err = (cert.adaptive_pomdp_voi_usd_m.value()
        - oracle.exact_adaptive_pomdp_opt_usd_m.value())
    .abs();
    assert!(adapt_err <= 1.0e-11);
    assert!(!cert.reserve_disclosure_claim);
    assert!(!cert.execution_authorized);
    assert!(!cert.geotechnical_signoff);
    assert!(!cert.regulatory_compliance_claim);
    emit_and_validate(&PhysicsLogRecord {
        subsystem: "Lodestar",
        scenario: "cox_laplace_to_pomdp_voi",
        claim_type: "Known answers",
        case: "nw_1_minus_1_over_e_and_exact_bellman",
        seed: cfg.seed_root,
        measured: cert.adaptive_pomdp_voi_usd_m.value(),
        tolerance: 1.0e-11,
        max_err: adapt_err,
        inv002_all_false: true,
        verdict: "PASS",
    });

    // Negative controls: missing UU -> FMINE-REF-204; detection_prob = 1.0 -> FMINE-REF-207.
    let mut no_uu = prob.clone();
    no_uu.uu_allowance = None;
    assert_eq!(
        optimize_sequential_voi_pomdp(&no_uu, &cfg)
            .unwrap_err()
            .code,
        RefusalCode::UnbudgetedUnknowns204.as_str()
    );
    let mut bad_d = prob;
    bad_d.candidates[0].detection_prob = Qty::new(1.0);
    assert_eq!(
        optimize_sequential_voi_pomdp(&bad_d, &cfg)
            .unwrap_err()
            .code,
        RefusalCode::NumericalCertificateFailed207.as_str()
    );

    // 5. Live CLI E2E + verbs.toml / robot-docs / fmine-mcp schema parity for --sequential-voi!
    let root = workspace_root();
    let parity = verify_workspace_mcp_parity(&root).expect("verify workspace mcp parity");
    assert!(
        parity.violations.is_empty(),
        "MCP/verbs parity violations: {:?}",
        parity.violations
    );
    let (docs_raw, _, docs_code) = run_cli_json(&root, &["robot-docs"]);
    assert_eq!(docs_code, 0);
    assert!(
        docs_raw.contains("--sequential-voi"),
        "robot-docs must advertise --sequential-voi"
    );
    assert!(
        docs_raw.contains("--productivity"),
        "robot-docs must advertise --productivity"
    );
    assert!(
        docs_raw.contains("--gle-method"),
        "robot-docs must advertise --gle-method"
    );
    for flag in [
        "--movement",
        "--mwd",
        "--water",
        "--closure",
        "--three-part",
    ] {
        assert!(docs_raw.contains(flag), "robot-docs must advertise {flag}");
    }

    // Live CLI negative-control refusal: worksheet + synthetic-only flag refuses FMINE-REF-105.
    let (_, ref_env, ref_code) = run_cli_json(
        &root,
        &["ops", "haul", "--input", "site.toml", "--ventilation"],
    );
    assert_ne!(ref_code, 0);
    assert_eq!(
        ref_env
            .get("refusal")
            .and_then(|r| r.get("code"))
            .and_then(JsonValue::as_str),
        Some("FMINE-REF-105")
    );

    // Live CLI E2E: ops blast --synthetic --movement --mwd (100% fmine-blast wired + INV-002).
    let (br1, b_env, b_code1) = run_cli_json(
        &root,
        &["ops", "blast", "--synthetic", "--movement", "--mwd"],
    );
    let (br2, _, b_code2) = run_cli_json(
        &root,
        &["ops", "blast", "--synthetic", "--movement", "--mwd"],
    );
    assert_eq!(b_code1, 0);
    assert_eq!(b_code2, 0);
    assert_eq!(
        br1, br2,
        "ops blast --movement --mwd replay must be byte-identical"
    );
    let b_payload = b_env.get("payload").expect("ops blast payload");
    assert_nested_inv002_false(b_payload, "ops.blast.movement_mwd");
    assert!(
        json_as_f64(
            b_payload
                .get("movement")
                .and_then(|m| m.get("net_bmm_value_usd"))
                .expect("net_bmm_value_usd")
        )
        .is_some_and(|v| v > 0.0)
    );
    assert!(
        json_as_f64(
            b_payload
                .get("mwd")
                .and_then(|m| m.get("hardness_proxy"))
                .and_then(|h| h.get("ucs_proxy_mpa"))
                .expect("ucs_proxy_mpa")
        )
        .is_some_and(|v| v > 0.0)
    );

    // Live CLI E2E: tailings gistm --synthetic --water --closure (Freeboard water/closure/runway + INV-002).
    let (tr1, t_env, t_code1) = run_cli_json(
        &root,
        &["tailings", "gistm", "--synthetic", "--water", "--closure"],
    );
    let (tr2, _, t_code2) = run_cli_json(
        &root,
        &["tailings", "gistm", "--synthetic", "--water", "--closure"],
    );
    assert_eq!(t_code1, 0);
    assert_eq!(t_code2, 0);
    assert_eq!(
        tr1, tr2,
        "tailings gistm --water --closure replay must be byte-identical"
    );
    let t_payload = t_env.get("payload").expect("tailings gistm payload");
    assert_nested_inv002_false(t_payload, "tailings.gistm.water_closure");
    assert!(
        json_as_f64(
            t_payload
                .get("closure")
                .and_then(|c| c.get("runway"))
                .and_then(|r| r.get("runway_years"))
                .expect("runway_years")
        )
        .is_some_and(|v| v > 0.0)
    );

    let (raw1, env1, code1) = run_cli_json(
        &root,
        &[
            "explore",
            "portfolio",
            "--synthetic",
            "--sequential-voi",
            "--three-part",
        ],
    );
    let (raw2, _, code2) = run_cli_json(
        &root,
        &[
            "explore",
            "portfolio",
            "--synthetic",
            "--sequential-voi",
            "--three-part",
        ],
    );
    assert_eq!(code1, 0);
    assert_eq!(code2, 0);
    assert_eq!(
        raw1, raw2,
        "explore portfolio --sequential-voi --three-part replay must be byte-identical"
    );
    let seq = env1
        .get("payload")
        .and_then(|p| p.get("sequential_voi"))
        .expect("sequential_voi payload");
    assert_nested_inv002_false(seq, "explore.sequential_voi");
    assert_eq!(
        seq.get("search_mode").and_then(JsonValue::as_str),
        Some("cox_regional")
    );
    assert_eq!(
        seq.get("calibration_status").and_then(JsonValue::as_str),
        Some("uncalibrated")
    );
    let tp = env1
        .get("payload")
        .and_then(|p| p.get("three_part"))
        .expect("three_part payload");
    assert_nested_inv002_false(tp, "explore.three_part");
    assert!(
        json_as_f64(
            tp.get("replicate_ks_distance")
                .expect("replicate_ks_distance")
        )
        .is_some_and(|ks| ks < 0.05),
        "three-part independent Philox replicates must stay stable"
    );
}
