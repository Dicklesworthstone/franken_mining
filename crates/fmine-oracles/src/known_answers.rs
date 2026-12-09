//! Determinism: BitwisePortable
//! Pinned known-answer analytical and public-filing oracles spanning `fmine-blast`, `fmine-ops`,
//! `fmine-plan`, `fmine-belief`, `fmine-estimate`, `fmine-geotech`, and `fmine-tailings` (plan §33).

use fmine_belief::implicit::{
    ImplicitQueryPoint, ImplicitRbfInput, RbfControlPoint, evaluate_implicit_rbf, fit_implicit_rbf,
};
use fmine_belief::realization::{
    RegularizeBlockInput, SubCellSample, TransformSpace, regularize_physical_block,
};
use fmine_blast::fragmentation::{KuzRamInput, evaluate_kuz_ram};
use fmine_blast::movement::{BlastMovementValueInput, evaluate_gb18_blast_movement_value};
use fmine_core::codec::Encoder;
use fmine_core::det::exp;
use fmine_core::hash::blake3_hash;
use fmine_evidence::Refusal;
use fmine_ops::ahs::{AhsTokenHaulConfig, evaluate_ahs_analytic};
use fmine_ops::haul::{LoadHaulFleetConfig, evaluate_fleet_queue_bounds};
use fmine_ops::hoist::{ShaftHoistCapacityInput, evaluate_shaft_hoist_capacity};
use fmine_plan::refractory::{
    CurvatureCorrectionInput, FourCornersInput, GradeMomentsOpt, evaluate_four_corners_roaster,
    evaluate_roaster_curvature_correction,
};
use fmine_plan::routes::{PuebloViejoCostInput, SulfurBasis, evaluate_pueblo_viejo_float_pox_cost};
use fmine_units::{Grade, Qty};

/// Plan §33.1 four-claim taxonomy (never conflated!).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OracleClaimKind {
    Parity,
    KnownAnswers,
}

#[derive(Debug, Clone, PartialEq)]
pub struct OracleCheckRow {
    pub oracle_id: String,
    pub claim_kind: OracleClaimKind,
    pub citation: String,
    pub expected: f64,
    pub actual: f64,
    pub tolerance: f64,
    pub passed: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct OracleSuiteReport {
    pub rows: Vec<OracleCheckRow>,
    pub all_passed: bool,
    pub digest_hex: String,
}

fn push_check(
    rows: &mut Vec<OracleCheckRow>,
    id: &str,
    kind: OracleClaimKind,
    citation: &str,
    expected: f64,
    actual: f64,
    tol: f64,
) {
    rows.push(OracleCheckRow {
        oracle_id: id.to_string(),
        claim_kind: kind,
        citation: citation.to_string(),
        expected,
        actual,
        tolerance: tol,
        passed: (actual - expected).abs() <= tol,
    });
}

/// Run the pinned cross-crate known-answer and public-filing parity oracle suite.
pub fn run_known_answer_suite() -> Result<OracleSuiteReport, Refusal> {
    let mut rows = Vec::new();

    // 1. Kuz-Ram exact 19/30 exponent (plan §16.3, Appendix G row 6).
    let kr = evaluate_kuz_ram(&KuzRamInput {
        domain_id: "ORACLE-KR".to_string(),
        rock_factor_a: Qty::new(10.0),
        powder_factor_kg_per_m3: Qty::new(1.0),
        charge_mass_kg: Qty::new(64.0), // 64^(1/6) = 2.0 exactly!
        rws_anfo_100: Qty::new(100.0),  // (115/100)^(19/30)
        burden_m: Qty::new(4.0),
        spacing_m: Qty::new(4.0),
        hole_diameter_mm: Qty::new(200.0),
        drilling_accuracy_sd_m: Qty::new(0.0),
        charge_length_m: Qty::new(10.0),
        bench_height_m: Qty::new(10.0),
        staggered_pattern: false,
        domain_calibrated: false,
    })?;
    let expected_kr = 20.0 * exp((19.0 / 30.0) * fmine_core::det::ln(1.15));
    push_check(
        &mut rows,
        "ORAC-BLAST-KUZRAM-19-30",
        OracleClaimKind::KnownAnswers,
        "Plan §16.3, Appendix G row 6",
        expected_kr,
        kr.x50_cm.value(),
        1e-10,
    );

    // 2. GB-18 Blast-movement monitoring value (plan §16.11).
    let gb18 = evaluate_gb18_blast_movement_value(&BlastMovementValueInput {
        blast_id: "ORACLE-GB18".to_string(),
        ore_width_m: Qty::new(40.0),
        strike_length_m: Qty::new(100.0),
        bench_height_m: Qty::new(10.0),
        dry_density_t_per_m3: Qty::new(2.7),
        horizontal_movement_m: Qty::new(3.0),
        ore_grade_gpt: Qty::new(1.5),
        waste_grade_gpt: Qty::new(0.1),
        metallurgical_recovery: Qty::new(0.90),
        metal_price_usd_per_oz: Qty::new(3_000.0),
        processing_cost_usd_per_t: Qty::new(22.0),
        shift_recoverable_fraction: Qty::new(0.60),
        monitoring_cost_usd: Qty::new(15_000.0),
    })?;
    push_check(
        &mut rows,
        "ORAC-BLAST-GB18-TONNES",
        OracleClaimKind::KnownAnswers,
        "Plan §16.11 GB-18",
        8_100.0,
        gb18.misallocated_tonnes_per_side.value(),
        1e-9,
    );

    // 3. GB-17 Finite-source shovel queue (N=10, t_load=2.5, t_travel=22.5 -> 20.0 loads/h).
    let gb17 = evaluate_fleet_queue_bounds(&LoadHaulFleetConfig::gb17_single_shovel(10, 1))?;
    push_check(
        &mut rows,
        "ORAC-OPS-GB17-UTIL",
        OracleClaimKind::KnownAnswers,
        "Plan §16.11 GB-17",
        0.832,
        gb17.finite_source_loader_utilization.value(),
        0.005,
    );

    // 4. GB-40 Carlin AHS single-lane analytic cycle (24.0 -> 25.77 min).
    let gb40 = evaluate_ahs_analytic(&AhsTokenHaulConfig::carlin_single_lane(1))?;
    push_check(
        &mut rows,
        "ORAC-OPS-GB40-CYCLE",
        OracleClaimKind::KnownAnswers,
        "Plan §16.11 GB-40, E619",
        25.77,
        gb40.effective_cycle_min.value(),
        0.02,
    );

    // 5. E231 Kibali shaft hoist exact arithmetic (34 * 14.8 * 8760 * 0.90 / 1e6 = 3.9672288 Mtpa).
    let hoist = evaluate_shaft_hoist_capacity(&ShaftHoistCapacityInput {
        site_id: "KIBALI-ORAC".to_string(),
        shaft_id: "SHAFT-1".to_string(),
        skip_payload_tonnes: Qty::new(14.8),
        skip_cycle_time_seconds: Qty::new(3_600.0 / 34.0),
        availability_fraction: Qty::new(0.90),
        utilisation_fraction: Qty::new(1.0),
        fill_factor: Qty::new(1.0),
        calendar_hours_per_year: Qty::new(8_760.0),
        stated_annual_capacity_mtpa: Some(Qty::new(3.2)),
        scheduled_annual_demand_mtpa: Qty::new(3.5),
        registered_upgrade_project_id: None,
    })?;
    push_check(
        &mut rows,
        "ORAC-OPS-KIBALI-HOIST-E231",
        OracleClaimKind::Parity,
        "Plan §16.5, E231-E232",
        3.967_228_8,
        hoist.effective_annual_mtpa.value(),
        1e-6,
    );

    // 6. Pueblo Viejo Table 15-4 / Table 15-8 quartic sulfur cost ($14.76/t at S = 0.0904, E664).
    let pv = evaluate_pueblo_viejo_float_pox_cost(&PuebloViejoCostInput {
        parcel_id: "PV-T15-8".to_string(),
        total_sulfur_value: Qty::new(0.0904),
        sulfur_basis: SulfurBasis::MassFraction,
        power_price_usd_per_kwh: Qty::new(0.07912),
        ore_mining_cost_usd_per_t: Qty::new(3.20),
        waste_mining_cost_usd_per_t: Qty::new(3.68),
        ore_tsf_sustaining_usd_per_t: Qty::new(5.96),
        waste_tsf_sustaining_usd_per_t: Qty::new(2.25),
    })?;
    push_check(
        &mut rows,
        "ORAC-PLAN-PV-TABLE15-8-E664",
        OracleClaimKind::Parity,
        "Plan §15.6, Pueblo Viejo Table 15-4/15-8, E664",
        14.76,
        pv.total_float_pox_variable_cost_usd_per_t.value(),
        0.01,
    );

    // 7. Goldstrike Roaster curvature inflection (Table 13-12, E660: 2/12.94 opt ≈ 5.299 g/t).
    let curv =
        evaluate_roaster_curvature_correction(&CurvatureCorrectionInput::goldstrike_roaster(
            "GS-ORAC",
            GradeMomentsOpt {
                mean_grade_opt: Qty::new(0.10),
                grade_std_opt: Qty::new(0.02),
            },
        ))?;
    push_check(
        &mut rows,
        "ORAC-PLAN-GS-INFLECTION-E660",
        OracleClaimKind::KnownAnswers,
        "Plan §15.6, Carlin Table 13-12, E660",
        5.299_183_042_614_264,
        curv.inflection_grade_gpt.value(),
        1e-9,
    );

    // 8. Four Corners roaster affine recovery (Table 13-16, E661).
    let fc = evaluate_four_corners_roaster(&FourCornersInput {
        block_id: "FC-ORAC".to_string(),
        grade_opt: Qty::new(0.20),
        arsenic_ppm: Qty::new(500.0),
    })?;
    push_check(
        &mut rows,
        "ORAC-PLAN-FOURCORNERS-E661",
        OracleClaimKind::Parity,
        "Plan §15.6, Carlin Table 13-16, E661",
        0.165_984,
        fc.recovered_grade_opt.value(),
        1e-9,
    );

    // 9. Strata G-STRATA-11 density-weighted regularization exact mass-weighted grade (7.0 g/t).
    let reg = regularize_physical_block(&RegularizeBlockInput {
        block_id: "ORAC-SMU".to_string(),
        space: TransformSpace::PhysicalSpace,
        sub_cells: vec![
            SubCellSample {
                volume_m3: Qty::new(100.0),
                dry_density_t_per_m3: Qty::new(4.2),
                grade_gpt: Grade::from_g_per_t(10.0),
            },
            SubCellSample {
                volume_m3: Qty::new(100.0),
                dry_density_t_per_m3: Qty::new(2.1),
                grade_gpt: Grade::from_g_per_t(1.0),
            },
        ],
    })?;
    push_check(
        &mut rows,
        "ORAC-STRATA-G11-DENSITY-GRADE",
        OracleClaimKind::KnownAnswers,
        "Plan §13.4, G-STRATA-11",
        7.0,
        reg.density_weighted_grade_gpt.g_per_t(),
        1e-12,
    );

    // 10. Strata local cubic RBF exact linear plane contact f(x, y, z) = z - 50.0.
    let rbf = fit_implicit_rbf(&ImplicitRbfInput {
        surface_id: "ORAC-PLANE".to_string(),
        control_points: vec![
            RbfControlPoint {
                x_m: Qty::new(0.0),
                y_m: Qty::new(0.0),
                z_m: Qty::new(50.0),
                signed_value: Qty::new(0.0),
            },
            RbfControlPoint {
                x_m: Qty::new(10.0),
                y_m: Qty::new(0.0),
                z_m: Qty::new(50.0),
                signed_value: Qty::new(0.0),
            },
            RbfControlPoint {
                x_m: Qty::new(0.0),
                y_m: Qty::new(10.0),
                z_m: Qty::new(50.0),
                signed_value: Qty::new(0.0),
            },
            RbfControlPoint {
                x_m: Qty::new(5.0),
                y_m: Qty::new(5.0),
                z_m: Qty::new(60.0),
                signed_value: Qty::new(10.0),
            },
            RbfControlPoint {
                x_m: Qty::new(5.0),
                y_m: Qty::new(5.0),
                z_m: Qty::new(40.0),
                signed_value: Qty::new(-10.0),
            },
        ],
        smoothing_lambda: Qty::new(0.0),
    })?;
    let rbf_q = evaluate_implicit_rbf(
        &rbf,
        &ImplicitQueryPoint {
            x_m: Qty::new(3.0),
            y_m: Qty::new(7.0),
            z_m: Qty::new(58.0),
            soft_contact_bandwidth_m: Qty::new(2.0),
        },
    )?;
    push_check(
        &mut rows,
        "ORAC-STRATA-RBF-PLANE",
        OracleClaimKind::KnownAnswers,
        "Plan §13.3, §13.9 fm-implicit",
        8.0,
        rbf_q.signed_distance_m.value(),
        1e-9,
    );

    let all_passed = rows.iter().all(|r| r.passed);
    let mut enc = Encoder::new_frame(*b"ORAC", 1);
    enc.put_u64(rows.len() as u64);
    for r in &rows {
        enc.put_str(&r.oracle_id);
        enc.put_u8(u8::from(r.passed));
        enc.put_u64(r.actual.to_bits());
    }
    let digest_hex = blake3_hash(&enc.finish()).to_hex();

    Ok(OracleSuiteReport {
        rows,
        all_passed,
        digest_hex,
    })
}
