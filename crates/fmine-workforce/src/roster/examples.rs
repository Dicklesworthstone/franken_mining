//! Determinism: BitwisePortable
//! Shared synthetic Muster inputs for the roster command and kernel callers.
use super::{
    CompetencyStatus, FatigueEnvelopePolicy, ShiftRosterFeasibilityInput, ShiftSeatAssignment,
    StatutoryRoleRequirement,
};
use crate::ccv::{MueCcvPortfolioInput, MueCcvStream, MueFreshnessPolicy};
use crate::eb_shrinkage::{CrewProductivityInput, CrewShiftObservation};
use crate::productivity::{ControlGroup, PanelObservation, StaggeredDidInput};
use fmine_units::Qty;

#[must_use]
pub fn synthetic_productivity_inputs(site_id: &str) -> (StaggeredDidInput, CrewProductivityInput) {
    let mut panel = Vec::new();
    for i in 0..18usize {
        let g_opt = if i < 6 {
            Some(2u64)
        } else if i < 12 {
            Some(3u64)
        } else {
            None
        };
        let tok = format!("CREW-{i:02}");
        for t in 1..=4u64 {
            let te = match (g_opt, t) {
                (Some(2), 2) => 3.0,
                (Some(2), 3) => 6.0,
                (Some(2), 4) => 9.0,
                (Some(3), 3) => 2.0,
                (Some(3), 4) => 4.0,
                _ => 0.0,
            };
            panel.push(PanelObservation {
                unit_token: tok.clone(),
                period: t,
                first_treated_period: g_opt,
                outcome: Qty::new(95.0 + (i % 3) as f64 + 1.2 * t as f64 + te),
                covariates: Vec::new(),
            });
        }
    }
    let did = StaggeredDidInput {
        study_id: format!("{site_id}-DID"),
        control_group: ControlGroup::NeverTreated,
        alpha: Qty::new(0.05),
        overlap_min_propensity: Qty::new(0.02),
        bootstrap_replicates: 200,
        seed_root: 0xC5A0_2021,
        observations: panel,
    };
    let mut shifts = Vec::new();
    for (ci, (tok, base)) in [("CREW-A1", 108.0), ("CREW-B1", 100.0), ("CREW-C1", 94.0)]
        .iter()
        .enumerate()
    {
        for s in 0..4usize {
            let haul = 3.5 + (s % 2) as f64 * 1.0;
            let bwi = 13.0 + ((s + ci) % 3) as f64;
            let avail = 0.84 + (s % 2) as f64 * 0.04;
            shifts.push(CrewShiftObservation {
                crew_token: (*tok).into(),
                shift_id: format!("SH-{ci}-{s}"),
                productivity: Qty::new(
                    base - 3.0 * (haul - 4.0) - 0.5 * (bwi - 14.0) + 40.0 * (avail - 0.86),
                ),
                haul_distance_km: Qty::new(haul),
                rock_hardness_bwi: Qty::new(bwi),
                equipment_availability: Qty::new(avail),
            });
        }
    }
    let eb = CrewProductivityInput {
        site_id: site_id.to_string(),
        observations: shifts,
    };
    (did, eb)
}

#[must_use]
pub fn synthetic_inputs() -> (ShiftRosterFeasibilityInput, MueCcvPortfolioInput) {
    let roster = ShiftRosterFeasibilityInput {
        site_id: "SYN-SITE-01".to_string(),
        shift_id: "2026-12-08-D".to_string(),
        fatigue_policy: FatigueEnvelopePolicy {
            max_shift_hours: Qty::new(12.0),
            max_consecutive_night_shifts: 4,
            min_rest_between_shifts_hours: Qty::new(11.0),
        },
        required_statutory_roles: vec![
            StatutoryRoleRequirement {
                role_code: "SHIFT-BOSS".to_string(),
                required_count: 1,
            },
            StatutoryRoleRequirement {
                role_code: "SHOTFIRER".to_string(),
                required_count: 1,
            },
        ],
        assignments: vec![
            ShiftSeatAssignment {
                seat_token: "SEAT-0001".to_string(),
                role_code: "SHIFT-BOSS".to_string(),
                competency_status: CompetencyStatus::Current,
                statutory_appointment_active: true,
                scheduled_shift_hours: Qty::new(12.0),
                consecutive_night_shifts: 0,
                rest_since_prior_shift_hours: Qty::new(12.0),
            },
            ShiftSeatAssignment {
                seat_token: "SEAT-0002".to_string(),
                role_code: "SHOTFIRER".to_string(),
                competency_status: CompetencyStatus::Current,
                statutory_appointment_active: true,
                scheduled_shift_hours: Qty::new(11.5),
                consecutive_night_shifts: 0,
                rest_since_prior_shift_hours: Qty::new(12.5),
            },
        ],
    };
    let policy = MueFreshnessPolicy {
        max_verification_age_hours: 24,
        safety_function_attestation_ref: "SYN-SAFE-ATT-2026-01".to_string(),
        min_answer_entropy_bits: Qty::new(0.8),
        audit_alpha: Qty::new(0.05),
    };
    let ccv = MueCcvPortfolioInput {
        site_id: "SYN-SITE-01".to_string(),
        streams: vec![
            MueCcvStream {
                mue_id: "MUE-FOG".to_string(),
                critical_control_id: "CC-SCALING-01".to_string(),
                policy: policy.clone(),
                routine_checks_n: 40,
                routine_defects_x: 3,
                hours_since_last_verification: Some(6),
                random_audit_m_k: Some((15, 1)),
                answer_signature_counts: vec![12, 10, 10, 8],
                photo_timestamps_valid: true,
            },
            MueCcvStream {
                mue_id: "MUE-VCI".to_string(),
                critical_control_id: "CC-SEPARATION-01".to_string(),
                policy,
                routine_checks_n: 36,
                routine_defects_x: 2,
                hours_since_last_verification: Some(10),
                random_audit_m_k: Some((12, 1)),
                answer_signature_counts: vec![10, 9, 9, 8],
                photo_timestamps_valid: true,
            },
        ],
    };
    (roster, ccv)
}
