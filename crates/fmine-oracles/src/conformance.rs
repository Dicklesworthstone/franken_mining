//! Determinism: BitwisePortable
//! Cross-subsystem `INV-002` / `INV-006` / `INV-011` / `INV-016` non-claim & refusal conformance
//! audit spanning `fmine-geotech`, `fmine-tailings`, `fmine-workforce`, `fmine-blast`,
//! `fmine-ops`, `fmine-plan`, `fmine-belief`, and `fmine-estimate`.

use fmine_belief::spec::{
    AttributeSpec, BeliefAdditivity, CensoredHandling, check_additivity_aggregation,
    check_censored_handling,
};
use fmine_blast::vibration::{FlyrockExclusionInput, evaluate_flyrock_exclusion};
use fmine_core::codec::Encoder;
use fmine_core::hash::blake3_hash;
use fmine_estimate::calibration::{
    GateStrataG3Input, GateStrataG3Verdict, PanelIntervalCheck, evaluate_gate_strata_g3,
};
use fmine_evidence::{EvidenceClass, Refusal, RefusalCode};
use fmine_geotech::cards::{StrengthCardInput, WaterBasis, lint_water_basis_for_lem};
use fmine_ops::backfill::{
    BackfillQaState, FillAgeStrengthPoint, FillStrengthCurve, SecondaryStopeBlastInput,
    evaluate_secondary_stope_blast_clearance,
};
use fmine_plan::routes::{PuebloViejoCostInput, SulfurBasis, evaluate_pueblo_viejo_float_pox_cost};
use fmine_tailings::closure::{
    ClosureAuditInput, ClosureInventoryItem, ClosureMeasurandAmount, ClosureMeasurandKind,
    HazardousInventoryKind, evaluate_closure_audit,
};
use fmine_units::Qty;
use fmine_workforce::roster::{
    CompetencyStatus, FatigueEnvelopePolicy, RosterFeasibilityState, ShiftRosterFeasibilityInput,
    ShiftSeatAssignment, StatutoryRoleRequirement, evaluate_shift_roster_feasibility,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConformanceCheckRow {
    pub check_id: String,
    pub subsystem: String,
    pub passed: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConformanceSuiteReport {
    pub rows: Vec<ConformanceCheckRow>,
    pub all_passed: bool,
    pub digest_hex: String,
}

/// Run workspace-wide non-claim (`INV-002`, `INV-011`), anti-laundering (`INV-006`), and hard
/// refusal conformance checks across all 8 newly added domain crates.
pub fn run_non_claim_conformance_suite() -> Result<ConformanceSuiteReport, Refusal> {
    let mut rows = Vec::new();

    // 1. Highwall (`fmine-geotech`): WaterBasis double-count refuses FMINE-REF-105.
    let geo_err = lint_water_basis_for_lem(&StrengthCardInput {
        card_id: "CONF-HW-CARD".to_string(),
        water_basis: WaterBasis::AsLogged,
        q_jw: Some(Qty::new(0.66)),
        lem_has_explicit_pore_pressure: true,
    });
    rows.push(ConformanceCheckRow {
        check_id: "CONF-INV-GEOTECH-WATER-REF105".to_string(),
        subsystem: "Highwall".to_string(),
        passed: geo_err
            .err()
            .is_some_and(|e| e.code == RefusalCode::BasisMismatch105.as_str()),
    });

    // 2. Freeboard (`fmine-tailings`): G-FREE-11 unmapped hazardous Hg inventory refuses FMINE-REF-201.
    let free_err = evaluate_closure_audit(&ClosureAuditInput {
        site_id: "VELADERO-CONF".to_string(),
        regulator_bond: None,
        ifrs_provision: Some(ClosureMeasurandAmount {
            kind: ClosureMeasurandKind::IfrsProvisionIas37,
            undiscounted_usd_m: Qty::new(150.0),
            discounted_usd_m: Some(Qty::new(120.0)),
            ownership_basis: "100%".to_string(),
            source_citation: "E285".to_string(),
        }),
        stochastic_lom_estimate: None,
        inventory_items: vec![ClosureInventoryItem {
            item_id: "HG-FLASK-01".to_string(),
            kind: HazardousInventoryKind::HazardousByproduct,
            description: "Flasked mercury".to_string(),
            source_citation: "E285".to_string(),
        }],
        aro_lines: vec![],
    });
    rows.push(ConformanceCheckRow {
        check_id: "CONF-FREE-G11-REF201".to_string(),
        subsystem: "Freeboard".to_string(),
        passed: free_err
            .err()
            .is_some_and(|e| e.code == RefusalCode::NoClaimInDomain201.as_str()),
    });

    // 3. Muster (`fmine-workforce`): Missing statutory appointment forces InfeasibleLabour & INV-002 false.
    let muster = evaluate_shift_roster_feasibility(&ShiftRosterFeasibilityInput {
        site_id: "SITE-CONF".to_string(),
        shift_id: "CONF-SHIFT".to_string(),
        fatigue_policy: FatigueEnvelopePolicy {
            max_shift_hours: Qty::new(12.0),
            max_consecutive_night_shifts: 4,
            min_rest_between_shifts_hours: Qty::new(10.0),
        },
        required_statutory_roles: vec![StatutoryRoleRequirement {
            role_code: "STAT-MINE-MGR".to_string(),
            required_count: 1,
        }],
        assignments: vec![ShiftSeatAssignment {
            seat_token: "SEAT-01".to_string(),
            role_code: "HAUL-TRUCK".to_string(),
            competency_status: CompetencyStatus::Current,
            statutory_appointment_active: false,
            scheduled_shift_hours: Qty::new(10.0),
            consecutive_night_shifts: 1,
            rest_since_prior_shift_hours: Qty::new(12.0),
        }],
    })?;
    rows.push(ConformanceCheckRow {
        check_id: "CONF-MUST-PO1-INV002".to_string(),
        subsystem: "Muster".to_string(),
        passed: muster.state == RosterFeasibilityState::InfeasibleLabour
            && !muster.execution_authorized
            && !muster.regulatory_compliance_claim,
    });

    // 4. Headframe (`fmine-blast`): Flyrock exclusion never clears zone & INV-002/011 false.
    let fly = evaluate_flyrock_exclusion(&FlyrockExclusionInput {
        blast_id: "CONF-B1".to_string(),
        policy_pack_id: "POL-1".to_string(),
        site_throw_constant: Qty::new(20.0),
        hole_diameter_mm: Qty::new(200.0),
        minimum_burden_or_stemming_m: Qty::new(3.5),
        personnel_factor_of_margin: Qty::new(2.0),
        equipment_factor_of_margin: Qty::new(1.3),
    })?;
    rows.push(ConformanceCheckRow {
        check_id: "CONF-BLAST-FLYROCK-NO-CLEAR".to_string(),
        subsystem: "Headframe".to_string(),
        passed: !fly.zone_cleared && !fly.execution_authorized && !fly.regulatory_compliance_claim,
    });

    // 5. Headframe (`fmine-ops`): G-HEAD-7 late-age degraded paste refuses FMINE-REF-504.
    let ops_err = evaluate_secondary_stope_blast_clearance(&SecondaryStopeBlastInput {
        stope_id: "CONF-SEC".to_string(),
        adjacent_primary_stope_id: "CONF-PRI".to_string(),
        fill_curve: FillStrengthCurve {
            mix_id: "LOULO-E233".to_string(),
            binder_percent: Qty::new(3.5),
            checkpoints: vec![
                FillAgeStrengthPoint {
                    age_days: Qty::new(56.0),
                    ucs_mpa: Qty::new(2.65),
                },
                FillAgeStrengthPoint {
                    age_days: Qty::new(112.0),
                    ucs_mpa: Qty::new(1.10),
                },
            ],
        },
        qa_state: BackfillQaState::Validated,
        blast_age_days: Qty::new(112.0),
        exposed_wall_height_m: Qty::new(30.0),
        exposed_span_m: Qty::new(15.0),
        exposed_face_count: 1,
        ucs_design_mpa: Qty::new(1.50),
    });
    rows.push(ConformanceCheckRow {
        check_id: "CONF-OPS-GHEAD7-REF504".to_string(),
        subsystem: "Headframe".to_string(),
        passed: ops_err
            .err()
            .is_some_and(|e| e.code == RefusalCode::UncuredBackfill504.as_str()),
    });

    // 6. Pushback (`fmine-plan`): G-UNIT-4 percent sulfur refused with FMINE-REF-105.
    let plan_err = evaluate_pueblo_viejo_float_pox_cost(&PuebloViejoCostInput {
        parcel_id: "CONF-PV".to_string(),
        total_sulfur_value: Qty::new(9.04),
        sulfur_basis: SulfurBasis::WeightPercent,
        power_price_usd_per_kwh: Qty::new(0.07912),
        ore_mining_cost_usd_per_t: Qty::new(3.20),
        waste_mining_cost_usd_per_t: Qty::new(3.68),
        ore_tsf_sustaining_usd_per_t: Qty::new(5.96),
        waste_tsf_sustaining_usd_per_t: Qty::new(2.25),
    });
    rows.push(ConformanceCheckRow {
        check_id: "CONF-PLAN-GUNIT4-REF105".to_string(),
        subsystem: "Pushback".to_string(),
        passed: plan_err
            .err()
            .is_some_and(|e| e.code == RefusalCode::BasisMismatch105.as_str()),
    });

    // 7. Strata (`fmine-belief`): G-STRATA-1 & G-STRATA-10 refuse unblended non-additive & constant censored.
    let bad_attr = AttributeSpec {
        attr_id: "BWi".to_string(),
        unit_id: "kWh/t".to_string(),
        measurand_id: "bwi".to_string(),
        additivity: BeliefAdditivity::NonAdditive {
            blend_rule_id: None,
        },
        censored_handling: CensoredHandling::ConstantSubstitution,
    };
    let g1_ok = check_additivity_aggregation(&bad_attr)
        .err()
        .is_some_and(|e| e.code == RefusalCode::NonAdditiveAverage103.as_str());
    let g10_ok = check_censored_handling(&bad_attr)
        .err()
        .is_some_and(|e| e.code == RefusalCode::NotObservable202.as_str());
    rows.push(ConformanceCheckRow {
        check_id: "CONF-STRATA-G1-G10".to_string(),
        subsystem: "Strata".to_string(),
        passed: g1_ok && g10_ok,
    });

    // 8. Strata (`fmine-estimate`): GATE-STRATA-G3 failed calibration downgrades to ModelledUncalibrated.
    let bad_panels: Vec<PanelIntervalCheck> = (0..50)
        .map(|i| PanelIntervalCheck {
            panel_id: format!("P-{i:02}"),
            true_metal_oz: Qty::new(if i < 20 { 100.0 } else { 200.0 }),
            interval_p10_oz: Qty::new(90.0),
            interval_p90_oz: Qty::new(110.0),
        })
        .collect();
    let g3 = evaluate_gate_strata_g3(&GateStrataG3Input {
        benchmark_id: "CONF-G3-FAIL".to_string(),
        panels: bad_panels,
        injected_f2_bias: Qty::new(0.05),
        recovered_f2_bias: Qty::new(0.05),
        post_12_period_residual_resource_bias: Qty::new(0.005),
    })?;
    rows.push(ConformanceCheckRow {
        check_id: "CONF-ESTIMATE-G3-ANTI-LAUNDER".to_string(),
        subsystem: "Strata".to_string(),
        passed: g3.verdict == GateStrataG3Verdict::FallbackUncalibratedDeclaredOkOnly
            && g3.resulting_evidence_class == EvidenceClass::ModelledUncalibrated
            && !g3.probabilistic_management_claims_allowed
            && !g3.reserve_disclosure_claim,
    });

    let all_passed = rows.iter().all(|r| r.passed);
    let mut enc = Encoder::new_frame(*b"CONF", 1);
    enc.put_u64(rows.len() as u64);
    for r in &rows {
        enc.put_str(&r.check_id);
        enc.put_u8(u8::from(r.passed));
    }
    let digest_hex = blake3_hash(&enc.finish()).to_hex();

    Ok(ConformanceSuiteReport {
        rows,
        all_passed,
        digest_hex,
    })
}
