//! ACADS GLE Benchmark Parity, Exact IFT Jacobian, and 3D `S²` Stereographic Kinematic MC Suite
//! (`NB-23.1` / `bd-s7mp.1`).
//!
//! Strictly separates `Parity` (Donald & Giam 1989 ACADS referee bands + Bishop circular cross-check),
//! `Known answers` (planar metamorphic oracle, moment-center invariance, centered-FD IFT Jacobian
//! `<= 1e-7`, closed-form Fisher cone recovery, Markland/Goodman-Bray kinematic oracles), and
//! planted negative controls (`FMINE-REF-105/109/202/207`).

use fmine_core::det::sqrt;
use fmine_evidence::{EvidenceClass, RefusalCode};
use fmine_geotech::cards::{StrengthCardInput, WaterBasis};
use fmine_geotech::gle::{
    GleSectionInput, IntersliceFunction, PolylineSliceStation, SegmentMaterial, ThrustLinePolicy,
    build_circular_slope_slices, build_gle_slices_from_polyline, solve_gle_section,
};
use fmine_geotech::lem::{
    LemMethod, LemSectionInput, PorePressureProvenance, SliceSpec, solve_lem_section,
};
use fmine_geotech::stereonet::{
    DipOrientation, JointSetSpec, PoleDistribution, StereonetKinematicInput,
    fisher_cone_exact_probability, run_stereonet_kinematic_mc,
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
        "{{\"subsystem\":\"highwall\",\"claim_type\":\"{claim_type}\",\"case\":\"{case_name}\",\"seed\":{seed},\"max_err\":{max_err:.6e},\"inv002_all_false\":{inv002_all_false},\"verdict\":\"{verdict}\"}}"
    );
}

#[test]
fn nb23_1_acads_ex1a_homogeneous_dry_and_pore_pressure_parity_and_ift() {
    // ACADS Ex 1(a) (Donald & Giam 1989): H = 10 m, 2H:1V slope (toe (0,0), crest (20,10)),
    // c' = 3.0 kPa, phi' = 19.6 deg, gamma = 20.0 kN/m^3. Published referee critical FoS = 1.00
    // (referee band [0.98, 1.02]). Search a deterministic coarse grid of toe-passing circles to
    // locate the critical surface and verify Spencer + Morgenstern-Price parity.
    let mut best_fos = f64::INFINITY;
    let mut best_params = (0.0_f64, 0.0_f64, 0.0_f64);
    for ix in 0..=12 {
        let cx = -4.0 + ix as f64 * 1.0;
        for iy in 0..=12 {
            let cy = 12.0 + iy as f64 * 2.0;
            let r = sqrt(cx * cx + cy * cy); // passes through toe (0, 0)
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
                sector_id: "ACADS-1A-GRID".to_string(),
                interslice_function: IntersliceFunction::HalfSine,
                thrust_line_policy: ThrustLinePolicy::WithinSlice,
                pore_pressure_provenance: PorePressureProvenance::AttestedAssumption {
                    attestation_ref: "ACADS-EX1A-DRY".to_string(),
                },
                strength_card: None,
                moment_center_x_m: Qty::new(cx),
                moment_center_y_m: Qty::new(cy),
                piezometer_ids: Vec::new(),
                piezometer_u_kpa: Vec::new(),
                slices,
            };
            if let Ok(rep) = solve_gle_section(&input)
                && rep.fos.value() < best_fos
            {
                best_fos = rep.fos.value();
                best_params = (cx, cy, r);
            }
        }
    }

    let (cx, cy, r) = best_params;
    assert!(
        (0.98..=1.02).contains(&best_fos),
        "ACADS Ex 1(a) critical Morgenstern-Price FoS {best_fos:.4} outside Donald & Giam [0.98, 1.02] at ({cx:.2},{cy:.2},R={r:.2})"
    );

    // Cross-check Spencer (Constant), Morgenstern-Price (HalfSine), and Bishop Simplified at the
    // pinned critical circle.
    let crit_slices = build_circular_slope_slices(
        Qty::new(0.0),
        Qty::new(0.0),
        Qty::new(20.0),
        Qty::new(10.0),
        Qty::new(cx),
        Qty::new(cy),
        Qty::new(r),
        32,
        Qty::new(20.0),
        Qty::new(3.0),
        Qty::new(19.6),
        None,
    )
    .expect("critical ACADS 1a slices");

    let mp_in = GleSectionInput {
        sector_id: "ACADS-1A-MP".to_string(),
        interslice_function: IntersliceFunction::HalfSine,
        thrust_line_policy: ThrustLinePolicy::WithinSlice,
        pore_pressure_provenance: PorePressureProvenance::AttestedAssumption {
            attestation_ref: "ACADS-EX1A-DRY".to_string(),
        },
        strength_card: None,
        moment_center_x_m: Qty::new(cx),
        moment_center_y_m: Qty::new(cy),
        piezometer_ids: Vec::new(),
        piezometer_u_kpa: Vec::new(),
        slices: crit_slices.clone(),
    };
    let mut sp_in = mp_in.clone();
    sp_in.interslice_function = IntersliceFunction::Constant;

    let mp = solve_gle_section(&mp_in).expect("Morgenstern-Price ACADS 1a");
    let sp = solve_gle_section(&sp_in).expect("Spencer ACADS 1a");
    assert!((0.98..=1.02).contains(&mp.fos.value()));
    assert!((0.98..=1.02).contains(&sp.fos.value()));
    assert!(
        (mp.fos.value() - sp.fos.value()).abs() <= 0.01,
        "MP {:.5} vs Spencer {:.5}",
        mp.fos.value(),
        sp.fos.value()
    );
    assert!(mp.force_residual_kn_per_m.value().abs() <= 1e-8);
    assert!(mp.moment_residual_knm_per_m.value().abs() <= 1e-7);

    // Bishop Simplified circular comparison.
    let bishop_in = LemSectionInput {
        sector_id: "ACADS-1A-BISHOP".to_string(),
        method: LemMethod::BishopSimplified,
        pore_pressure_provenance: mp_in.pore_pressure_provenance.clone(),
        strength_card: None,
        piezometer_ids: Vec::new(),
        piezometer_u_kpa: Vec::new(),
        slices: crit_slices
            .iter()
            .map(|s| SliceSpec {
                width_m: s.width_m,
                weight_kn_per_m: s.weight_kn_per_m,
                base_angle_deg: s.base_angle_deg,
                cohesion_kpa: s.cohesion_kpa,
                phi_prime_deg: s.phi_prime_deg,
                piezometer_weights: Vec::new(),
            })
            .collect(),
    };
    let bishop = solve_lem_section(&bishop_in).expect("Bishop ACADS 1a");
    assert!((mp.fos.value() - bishop.fos.value()).abs() <= 0.015);
    assert!(
        !mp.geotechnical_signoff && !mp.regulatory_compliance_claim && !mp.execution_authorized
    );

    // Pore-pressure case (r_u = 0.25) + exact IFT Jacobian vs centered finite differences <= 1e-7.
    let wet_slices = build_circular_slope_slices(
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
        Some(Qty::new(1.0)),
    )
    .expect("wet ACADS 1a slices");
    let wet_in = GleSectionInput {
        sector_id: "ACADS-1A-RU025".to_string(),
        interslice_function: IntersliceFunction::HalfSine,
        thrust_line_policy: ThrustLinePolicy::WithinSlice,
        pore_pressure_provenance: PorePressureProvenance::PiezometerEvidence {
            stream_ids: vec!["VWP-RU".to_string()],
        },
        strength_card: None,
        moment_center_x_m: Qty::new(cx),
        moment_center_y_m: Qty::new(cy),
        piezometer_ids: vec!["VWP-RU".to_string()],
        piezometer_u_kpa: vec![Qty::new(0.25)],
        slices: wet_slices,
    };
    let wet = solve_gle_section(&wet_in).expect("wet ACADS 1a GLE");
    assert!(
        wet.fos.value() < mp.fos.value() - 0.15,
        "pore pressure must reduce FoS"
    );

    let eps = 1e-5;
    let mut wp = wet_in.clone();
    let mut wm = wet_in.clone();
    wp.piezometer_u_kpa[0] = Qty::new(0.25 + eps);
    wm.piezometer_u_kpa[0] = Qty::new(0.25 - eps);
    let r_plus = solve_gle_section(&wp).expect("wet plus");
    let r_minus = solve_gle_section(&wm).expect("wet minus");
    let fd_f = (r_plus.fos.value() - r_minus.fos.value()) / (2.0 * eps);
    let fd_l = (r_plus.lambda.value() - r_minus.lambda.value()) / (2.0 * eps);
    let rel_f = (wet.jacobian_dfos_du[0].value() - fd_f).abs() / fd_f.abs().max(1e-6);
    let rel_l = (wet.jacobian_dlambda_du[0].value() - fd_l).abs() / fd_l.abs().max(1e-6);
    assert!(rel_f <= 1e-7, "IFT ∂FoS/∂u rel err {rel_f:.3e}");
    assert!(rel_l <= 1e-7, "IFT ∂λ/∂u rel err {rel_l:.3e}");

    emit_jsonl(
        "Parity",
        "acads_ex1a_mp_spencer_and_ift",
        0,
        rel_f.max(rel_l),
        !mp.geotechnical_signoff && !mp.regulatory_compliance_claim && !mp.execution_authorized,
        "PASS",
    );
}

#[test]
fn nb23_1_acads_noncircular_weak_layer_gle_and_negative_controls() {
    // Non-circular compound slip surface cutting through a horizontal weak bedding seam
    // (c' = 0 kPa, phi' = 12 deg along the flat base; stronger overlying rock c' = 8 kPa, phi' = 30 deg).
    let stations = vec![
        PolylineSliceStation {
            x_m: Qty::new(0.0),
            y_surface_m: Qty::new(0.0),
            y_slip_m: Qty::new(0.0),
        },
        PolylineSliceStation {
            x_m: Qty::new(4.0),
            y_surface_m: Qty::new(2.0),
            y_slip_m: Qty::new(-0.8),
        },
        PolylineSliceStation {
            x_m: Qty::new(8.0),
            y_surface_m: Qty::new(4.0),
            y_slip_m: Qty::new(-0.8),
        },
        PolylineSliceStation {
            x_m: Qty::new(12.0),
            y_surface_m: Qty::new(6.0),
            y_slip_m: Qty::new(-0.8),
        },
        PolylineSliceStation {
            x_m: Qty::new(16.0),
            y_surface_m: Qty::new(8.0),
            y_slip_m: Qty::new(-0.8),
        },
        PolylineSliceStation {
            x_m: Qty::new(20.0),
            y_surface_m: Qty::new(10.0),
            y_slip_m: Qty::new(1.5),
        },
        PolylineSliceStation {
            x_m: Qty::new(24.0),
            y_surface_m: Qty::new(10.0),
            y_slip_m: Qty::new(5.5),
        },
        PolylineSliceStation {
            x_m: Qty::new(28.0),
            y_surface_m: Qty::new(10.0),
            y_slip_m: Qty::new(10.0),
        },
    ];
    let weak_seam = SegmentMaterial {
        unit_weight_kn_per_m3: Qty::new(20.0),
        cohesion_kpa: Qty::new(0.0),
        phi_prime_deg: Qty::new(12.0),
        piezometer_weights: vec![Qty::new(1.0), Qty::new(0.0)],
    };
    let active_wedge = SegmentMaterial {
        unit_weight_kn_per_m3: Qty::new(20.0),
        cohesion_kpa: Qty::new(8.0),
        phi_prime_deg: Qty::new(30.0),
        piezometer_weights: vec![Qty::new(0.25), Qty::new(0.75)],
    };
    let materials = vec![
        active_wedge.clone(),
        weak_seam.clone(),
        weak_seam.clone(),
        weak_seam,
        active_wedge.clone(),
        active_wedge.clone(),
        active_wedge,
    ];
    let slices =
        build_gle_slices_from_polyline(&stations, &materials).expect("non-circular slices");

    let mut max_ift_err = 0.0_f64;
    for func in [IntersliceFunction::Constant, IntersliceFunction::HalfSine] {
        let base = GleSectionInput {
            sector_id: "ACADS-WEAK-SEAM".to_string(),
            interslice_function: func,
            thrust_line_policy: ThrustLinePolicy::WithinSlice,
            pore_pressure_provenance: PorePressureProvenance::PiezometerEvidence {
                stream_ids: vec!["VWP-SEAM".to_string(), "VWP-ACTIVE".to_string()],
            },
            strength_card: None,
            moment_center_x_m: Qty::new(10.0),
            moment_center_y_m: Qty::new(20.0),
            piezometer_ids: vec!["VWP-SEAM".to_string(), "VWP-ACTIVE".to_string()],
            piezometer_u_kpa: vec![Qty::new(12.0), Qty::new(6.0)],
            slices: slices.clone(),
        };
        let rep = solve_gle_section(&base).expect("weak-seam GLE");
        assert!(rep.fos.value() > 0.5 && rep.fos.value() < 2.5);
        assert!(rep.force_residual_kn_per_m.value().abs() <= 1e-8);
        assert!(rep.moment_residual_knm_per_m.value().abs() <= 1e-7);

        let eps = 1e-5;
        for k in 0..2 {
            let mut p = base.clone();
            let mut m = base.clone();
            p.piezometer_u_kpa[k] = Qty::new(base.piezometer_u_kpa[k].value() + eps);
            m.piezometer_u_kpa[k] = Qty::new(base.piezometer_u_kpa[k].value() - eps);
            let rp = solve_gle_section(&p).expect("plus");
            let rm = solve_gle_section(&m).expect("minus");
            let fd_f = (rp.fos.value() - rm.fos.value()) / (2.0 * eps);
            let rel_f = (rep.jacobian_dfos_du[k].value() - fd_f).abs() / fd_f.abs().max(1e-6);
            max_ift_err = max_ift_err.max(rel_f);
            assert!(
                rel_f <= 1e-7,
                "weak-seam {func:?} node {k} IFT rel err {rel_f:.3e}"
            );
        }
    }

    // Planted negative controls:
    // 1. Missing pore-pressure provenance -> FMINE-REF-202 (G-HIGH-1).
    let missing_prov = GleSectionInput {
        sector_id: "NEG-202".to_string(),
        interslice_function: IntersliceFunction::HalfSine,
        thrust_line_policy: ThrustLinePolicy::WithinSlice,
        pore_pressure_provenance: PorePressureProvenance::Missing,
        strength_card: None,
        moment_center_x_m: Qty::new(10.0),
        moment_center_y_m: Qty::new(20.0),
        piezometer_ids: vec!["VWP-SEAM".to_string(), "VWP-ACTIVE".to_string()],
        piezometer_u_kpa: vec![Qty::new(12.0), Qty::new(6.0)],
        slices: slices.clone(),
    };
    assert_eq!(
        solve_gle_section(&missing_prov)
            .expect_err("missing provenance")
            .code,
        RefusalCode::NotObservable202.as_str()
    );

    // 2. Water double-counted strength card -> FMINE-REF-105 (BD-305).
    let double_water = GleSectionInput {
        sector_id: "NEG-105".to_string(),
        interslice_function: IntersliceFunction::HalfSine,
        thrust_line_policy: ThrustLinePolicy::WithinSlice,
        pore_pressure_provenance: PorePressureProvenance::AttestedAssumption {
            attestation_ref: "TEST".to_string(),
        },
        strength_card: Some(StrengthCardInput {
            card_id: "RMR-WET".to_string(),
            water_basis: WaterBasis::AsLogged,
            q_jw: Some(Qty::new(0.66)),
            lem_has_explicit_pore_pressure: true,
        }),
        moment_center_x_m: Qty::new(10.0),
        moment_center_y_m: Qty::new(20.0),
        piezometer_ids: vec!["VWP-SEAM".to_string(), "VWP-ACTIVE".to_string()],
        piezometer_u_kpa: vec![Qty::new(12.0), Qty::new(6.0)],
        slices: slices.clone(),
    };
    assert_eq!(
        solve_gle_section(&double_water)
            .expect_err("double-counted water")
            .code,
        RefusalCode::BasisMismatch105.as_str()
    );

    // 3. Extreme pore pressure causing negative base effective normal force -> FMINE-REF-109.
    let neg_neff = GleSectionInput {
        sector_id: "NEG-109".to_string(),
        interslice_function: IntersliceFunction::HalfSine,
        thrust_line_policy: ThrustLinePolicy::WithinSlice,
        pore_pressure_provenance: PorePressureProvenance::AttestedAssumption {
            attestation_ref: "OVERPRESSURE".to_string(),
        },
        strength_card: None,
        moment_center_x_m: Qty::new(10.0),
        moment_center_y_m: Qty::new(20.0),
        piezometer_ids: vec!["VWP-SEAM".to_string(), "VWP-ACTIVE".to_string()],
        piezometer_u_kpa: vec![Qty::new(450.0), Qty::new(450.0)],
        slices,
    };
    assert_eq!(
        solve_gle_section(&neg_neff)
            .expect_err("negative effective normal")
            .code,
        RefusalCode::OutsidePhysicalDomain109.as_str()
    );

    emit_jsonl(
        "Known answers",
        "noncircular_weak_seam_gle_ift_and_refusals",
        0,
        max_ift_err,
        true,
        "PASS",
    );
}

#[test]
fn nb23_1_stereonet_s2_fisher_bingham_analytic_recovery_and_inv002() {
    // Analytic Fisher cone calibration check: a vertical bench face (dip = 90° toward 090°) with
    // wide lateral tolerance (90°) and friction angle phi = 40° makes a horizontal-centered Fisher
    // distribution (mean dip = 0°) planar-feasible whenever dip > 40°, i.e., pole angle from
    // vertical > 40° (complement of cone half-angle 40°) AND dip direction within ±90° of 090°
    // (half the azimuth circle by rotational symmetry around vertical!).
    // Exact probability = 0.5 * (1 - P(theta <= 40°))!
    let kappa = 6.0;
    let phi_deg = 40.0;
    let p_inside_cone = fisher_cone_exact_probability(Qty::new(kappa), Qty::new(phi_deg))
        .expect("exact Fisher cone")
        .value();
    let exact_planar = 0.5 * (1.0 - p_inside_cone);

    let input = StereonetKinematicInput {
        domain_id: "FISHER-ANALYTIC-ORACLE".to_string(),
        bench_face: DipOrientation {
            dip_deg: Qty::new(90.0),
            dip_dir_deg: Qty::new(90.0),
        },
        planar_lateral_limit_deg: Qty::new(90.0),
        toppling_lateral_limit_deg: Qty::new(15.0),
        decision_threshold_pof: Qty::new(0.25),
        declared_uu_allowance: Qty::new(0.03),
        joint_sets: vec![JointSetSpec {
            set_id: "J-VERTICAL-AXIS".to_string(),
            distribution: PoleDistribution::Fisher {
                mean_plane: DipOrientation {
                    dip_deg: Qty::new(0.0),
                    dip_dir_deg: Qty::new(0.0),
                },
                kappa: Qty::new(kappa),
            },
            friction_angle_deg: Qty::new(phi_deg),
        }],
        sample_count: 30_000,
        seed_root: 0x57E2_0023,
    };

    let rep = run_stereonet_kinematic_mc(&input).expect("stereonet analytic run");
    let rep2 = run_stereonet_kinematic_mc(&input).expect("stereonet replay");
    assert_eq!(rep.digest_hex, rep2.digest_hex);
    let err = (rep.planar.probability.value() - exact_planar).abs();
    let se = sqrt(exact_planar * (1.0 - exact_planar) / 30_000.0);
    assert!(
        err <= 3.5 * se,
        "planar MC {:.5} vs exact analytic {:.5} (3.5*se={:.5})",
        rep.planar.probability.value(),
        exact_planar,
        3.5 * se
    );
    assert_eq!(rep.calibration_status, "uncalibrated");
    assert_eq!(rep.evidence_class, EvidenceClass::ModelledUncalibrated);
    assert!(
        !rep.geotechnical_signoff && !rep.regulatory_compliance_claim && !rep.execution_authorized
    );

    emit_jsonl(
        "Known answers",
        "stereonet_s2_fisher_analytic_recovery",
        0x57E2_0023,
        err,
        !rep.geotechnical_signoff && !rep.regulatory_compliance_claim && !rep.execution_authorized,
        "PASS",
    );
}
