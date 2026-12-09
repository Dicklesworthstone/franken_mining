#![allow(clippy::expect_used, clippy::unwrap_used)]
//! Layer-K2 verification of Muster `fmine-workforce` (`BD-249`, `GATE-MUST-02`, `PO-MUST-1`,
//! `G-MUST-1`..`G-MUST-6`, `GB-43`, `INV-002`).

use fmine_evidence::RefusalCode;
use fmine_units::Qty;
use fmine_workforce::ccv::{
    CcvControlState, CcvSuppressionAlarm, MueCcvPortfolioInput, MueCcvStream, MueFreshnessPolicy,
    evaluate_mue_ccv_portfolio,
};
use fmine_workforce::roster::{
    CompetencyStatus, FatigueEnvelopePolicy, RosterFeasibilityState, ShiftRosterFeasibilityInput,
    ShiftSeatAssignment, StatutoryRoleRequirement, evaluate_shift_roster_feasibility,
};

#[test]
fn test_bd249_gate_must_02_ccv_three_mues_and_g_must_6_suppression() {
    let policy = MueFreshnessPolicy {
        max_verification_age_hours: 24,
        safety_function_attestation_ref: "SITE-SAFETY-ATTEST-2026-01".to_string(),
        min_answer_entropy_bits: Qty::new(0.5),
        audit_alpha: Qty::new(0.05),
    };

    // 4 distinct MUEs (>= 3 for GATE-MUST-02):
    // 1. MUE-FALL-OF-GROUND: GB-43 suppressed (n=300, X=0 vs audit m=30, k=3) -> Conflicted!
    // 2. MUE-VEHICLE-INTERACTION: corroborated flip (n=300, X=0 vs audit m=50, k=0) -> VerifiedCurrent!
    // 3. MUE-CYANIDE-RELEASE: stale (age 48h > 24h) -> Stale!
    // 4. MUE-INUNDATION: entropy collapsed (all identical answers) -> Conflicted!
    let rpt = evaluate_mue_ccv_portfolio(&MueCcvPortfolioInput {
        site_id: "SYNTH-PILOT-SITE".to_string(),
        streams: vec![
            MueCcvStream {
                mue_id: "MUE-FALL-OF-GROUND".to_string(),
                critical_control_id: "CC-SCALING-BOLTING".to_string(),
                policy: policy.clone(),
                routine_checks_n: 300,
                routine_defects_x: 0,
                hours_since_last_verification: Some(4),
                random_audit_m_k: Some((30, 3)),
                answer_signature_counts: vec![120, 80, 60, 40],
                photo_timestamps_valid: true,
            },
            MueCcvStream {
                mue_id: "MUE-VEHICLE-INTERACTION".to_string(),
                critical_control_id: "CC-PROXIMITY-GEOFENCE".to_string(),
                policy: policy.clone(),
                routine_checks_n: 300,
                routine_defects_x: 0,
                hours_since_last_verification: Some(6),
                random_audit_m_k: Some((50, 0)),
                answer_signature_counts: vec![110, 90, 60, 40],
                photo_timestamps_valid: true,
            },
            MueCcvStream {
                mue_id: "MUE-CYANIDE-RELEASE".to_string(),
                critical_control_id: "CC-PH-SENSOR-INTERLOCK".to_string(),
                policy: policy.clone(),
                routine_checks_n: 45,
                routine_defects_x: 2,
                hours_since_last_verification: Some(48),
                random_audit_m_k: None,
                answer_signature_counts: vec![20, 15, 10],
                photo_timestamps_valid: true,
            },
            MueCcvStream {
                mue_id: "MUE-INUNDATION".to_string(),
                critical_control_id: "CC-SUMP-PUMP-BARRIER".to_string(),
                policy: policy.clone(),
                routine_checks_n: 80,
                routine_defects_x: 0,
                hours_since_last_verification: Some(2),
                random_audit_m_k: Some((50, 0)),
                answer_signature_counts: vec![80], // zero entropy!
                photo_timestamps_valid: true,
            },
        ],
    })
    .expect("CCV portfolio");

    assert_eq!(rpt.distinct_mue_count, 4);
    assert!(rpt.meets_gate_must_02_min_mues);
    assert_eq!(rpt.verified_current_count, 1);
    assert_eq!(rpt.stale_or_unverified_count, 1);
    assert_eq!(rpt.conflicted_count, 2);
    assert!(!rpt.regulatory_compliance_claim);
    assert!(!rpt.execution_authorized);

    assert_eq!(
        rpt.evaluations[0].state,
        CcvControlState::Conflicted(CcvSuppressionAlarm::TickAndFlickSuppressionAlarm)
    );
    assert!(rpt.evaluations[0].investigation_case_id.is_some());
    assert!(rpt.evaluations[0].e_value_conservative.unwrap().value() > 2.4e4);
    assert_eq!(rpt.evaluations[1].state, CcvControlState::VerifiedCurrent);
    assert_eq!(rpt.evaluations[2].state, CcvControlState::Stale);
    assert_eq!(
        rpt.evaluations[3].state,
        CcvControlState::Conflicted(CcvSuppressionAlarm::TickAndFlickSuppressionAlarm)
    );

    // Unattested freshness policy refuses with FMINE-REF-201.
    let mut bad_pol = policy;
    bad_pol.safety_function_attestation_ref.clear();
    let err = evaluate_mue_ccv_portfolio(&MueCcvPortfolioInput {
        site_id: "SYNTH-PILOT-SITE".to_string(),
        streams: vec![MueCcvStream {
            mue_id: "MUE-1".to_string(),
            critical_control_id: "CC-1".to_string(),
            policy: bad_pol,
            routine_checks_n: 10,
            routine_defects_x: 0,
            hours_since_last_verification: Some(2),
            random_audit_m_k: None,
            answer_signature_counts: vec![5, 5],
            photo_timestamps_valid: true,
        }],
    })
    .expect_err("unattested freshness must refuse");
    assert_eq!(err.code, RefusalCode::NoClaimInDomain201.as_str());
}

#[test]
fn test_po_must_1_hard_competency_statutory_and_fatigue_feasibility() {
    let base_policy = FatigueEnvelopePolicy {
        max_shift_hours: Qty::new(12.0),
        max_consecutive_night_shifts: 4,
        min_rest_between_shifts_hours: Qty::new(10.0),
    };
    let reqs = vec![StatutoryRoleRequirement {
        role_code: "STAT-MINE-MANAGER-DEPUTY".to_string(),
        required_count: 1,
    }];
    let good_seat = ShiftSeatAssignment {
        seat_token: "SEAT-UG-001".to_string(),
        role_code: "STAT-MINE-MANAGER-DEPUTY".to_string(),
        competency_status: CompetencyStatus::Current,
        statutory_appointment_active: true,
        scheduled_shift_hours: Qty::new(12.0),
        consecutive_night_shifts: 3,
        rest_since_prior_shift_hours: Qty::new(12.0),
    };

    let ok = evaluate_shift_roster_feasibility(&ShiftRosterFeasibilityInput {
        site_id: "SYNTH-UG".to_string(),
        shift_id: "2026-11-30-NIGHT".to_string(),
        fatigue_policy: base_policy.clone(),
        required_statutory_roles: reqs.clone(),
        assignments: vec![good_seat.clone()],
    })
    .expect("feasible shift");
    assert_eq!(ok.state, RosterFeasibilityState::Feasible);
    assert!(ok.violations.is_empty());
    assert!(!ok.regulatory_compliance_claim);
    assert!(!ok.execution_authorized);

    // Violating consecutive nights (5 > 4) OR expired competency -> InfeasibleLabour (G-MUST-3/4).
    let mut fatigued = good_seat;
    fatigued.consecutive_night_shifts = 5;
    fatigued.competency_status = CompetencyStatus::Expired;
    let bad = evaluate_shift_roster_feasibility(&ShiftRosterFeasibilityInput {
        site_id: "SYNTH-UG".to_string(),
        shift_id: "2026-11-30-NIGHT".to_string(),
        fatigue_policy: base_policy,
        required_statutory_roles: reqs,
        assignments: vec![fatigued],
    })
    .expect("infeasible shift");
    assert_eq!(bad.state, RosterFeasibilityState::InfeasibleLabour);
    assert_eq!(bad.violations.len(), 3); // expired competency + >4 nights + missing valid statutory seat!
}
