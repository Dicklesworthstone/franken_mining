//! Determinism: BitwisePortable
//! Deterministic shift competency, statutory-appointment, and fatigue/hours-of-work hard
//! feasibility checker (`PO-MUST-1`, `G-MUST-1`, `G-MUST-3`, `G-MUST-4`, `G-MUST-5`, plan §19).
//! All entities are strictly pseudonymous seat/role tokens; zero personal names or operator rankings.

use std::collections::BTreeSet;

use fmine_core::codec::Encoder;
use fmine_core::hash::blake3_hash;
use fmine_evidence::{Refusal, RefusalCode};

fn domain_err(msg: impl Into<String>) -> Refusal {
    Refusal::new(RefusalCode::OutsidePhysicalDomain109, msg.into())
}

/// Ticket/competency validity status for one pseudonymous seat assignment.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CompetencyStatus {
    Current,
    Expired,
    Missing,
}

/// One statutory appointment role required on shift (including deputy coverage, §19.1).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StatutoryRoleRequirement {
    pub role_code: String,
    pub required_count: usize,
}

/// One pseudonymous scheduled seat assignment checked against hard statutory/agreement limits.
#[derive(Debug, Clone, PartialEq)]
pub struct ShiftSeatAssignment {
    /// Pseudonymous seat identifier (NEVER a personal name; `G-MUST-1`/`G-MUST-5`).
    pub seat_token: String,
    pub role_code: String,
    pub competency_status: CompetencyStatus,
    pub statutory_appointment_active: bool,
    pub scheduled_shift_hours: f64,
    pub consecutive_night_shifts: u32,
    pub rest_since_prior_shift_hours: f64,
}

/// Hard statutory and enterprise-agreement fatigue envelope (`G-MUST-4`, `GB-23`: hard bounds,
/// NEVER soft penalty terms traded against mill-hour dollars).
#[derive(Debug, Clone, PartialEq)]
pub struct FatigueEnvelopePolicy {
    pub max_shift_hours: f64,
    pub max_consecutive_night_shifts: u32,
    pub min_rest_between_shifts_hours: f64,
}

/// Input for deterministic shift feasibility checking (`PO-MUST-1`).
#[derive(Debug, Clone, PartialEq)]
pub struct ShiftRosterFeasibilityInput {
    pub site_id: String,
    pub shift_id: String,
    pub fatigue_policy: FatigueEnvelopePolicy,
    pub required_statutory_roles: Vec<StatutoryRoleRequirement>,
    pub assignments: Vec<ShiftSeatAssignment>,
}

/// Hard shift feasibility outcome (`G-MUST-3`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RosterFeasibilityState {
    Feasible,
    InfeasibleLabour,
}

/// Deterministic shift feasibility report (`PO-MUST-1`, `INV-002`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShiftRosterFeasibilityReport {
    pub site_id: String,
    pub shift_id: String,
    pub state: RosterFeasibilityState,
    pub violations: Vec<String>,
    pub regulatory_compliance_claim: bool,
    pub execution_authorized: bool,
    pub digest_hex: String,
}

/// Deterministically verify seat competency, statutory appointments, and hard hours/rest limits
/// (`PO-MUST-1`, `G-MUST-3`, `G-MUST-4`). Any deficit marks the shift `InfeasibleLabour`.
pub fn evaluate_shift_roster_feasibility(
    input: &ShiftRosterFeasibilityInput,
) -> Result<ShiftRosterFeasibilityReport, Refusal> {
    if input.site_id.trim().is_empty() || input.shift_id.trim().is_empty() {
        return Err(domain_err("roster: site_id and shift_id must be non-empty"));
    }
    if !input.fatigue_policy.max_shift_hours.is_finite()
        || input.fatigue_policy.max_shift_hours <= 0.0
    {
        return Err(domain_err("roster: max_shift_hours must be finite and > 0"));
    }
    if !input
        .fatigue_policy
        .min_rest_between_shifts_hours
        .is_finite()
        || input.fatigue_policy.min_rest_between_shifts_hours < 0.0
    {
        return Err(domain_err(
            "roster: min_rest_between_shifts_hours must be finite and >= 0",
        ));
    }

    let mut seen_seats = BTreeSet::new();
    let mut violations = Vec::new();

    for seat in &input.assignments {
        if seat.seat_token.trim().is_empty() || seat.role_code.trim().is_empty() {
            return Err(domain_err(
                "roster: seat_token and role_code must be non-empty",
            ));
        }
        if !seen_seats.insert(seat.seat_token.clone()) {
            return Err(domain_err(format!(
                "roster: duplicate seat_token '{}'",
                seat.seat_token
            )));
        }
        if !seat.scheduled_shift_hours.is_finite() || seat.scheduled_shift_hours <= 0.0 {
            return Err(domain_err("roster: scheduled_shift_hours must be > 0"));
        }
        if !seat.rest_since_prior_shift_hours.is_finite() || seat.rest_since_prior_shift_hours < 0.0
        {
            return Err(domain_err(
                "roster: rest_since_prior_shift_hours must be >= 0",
            ));
        }
        if seat.competency_status != CompetencyStatus::Current {
            violations.push(format!(
                "seat '{}' ({}) competency is {:?} (G-MUST-3)",
                seat.seat_token, seat.role_code, seat.competency_status
            ));
        }
        if seat.scheduled_shift_hours > input.fatigue_policy.max_shift_hours {
            violations.push(format!(
                "seat '{}' shift {:.2}h exceeds hard cap {:.2}h (G-MUST-4)",
                seat.seat_token, seat.scheduled_shift_hours, input.fatigue_policy.max_shift_hours
            ));
        }
        if seat.consecutive_night_shifts > input.fatigue_policy.max_consecutive_night_shifts {
            violations.push(format!(
                "seat '{}' {} consecutive nights exceeds hard cap {} (G-MUST-4)",
                seat.seat_token,
                seat.consecutive_night_shifts,
                input.fatigue_policy.max_consecutive_night_shifts
            ));
        }
        if seat.rest_since_prior_shift_hours < input.fatigue_policy.min_rest_between_shifts_hours {
            violations.push(format!(
                "seat '{}' rest {:.2}h below hard minimum {:.2}h (G-MUST-4)",
                seat.seat_token,
                seat.rest_since_prior_shift_hours,
                input.fatigue_policy.min_rest_between_shifts_hours
            ));
        }
    }

    for req in &input.required_statutory_roles {
        if req.role_code.trim().is_empty() {
            return Err(domain_err("roster: statutory role_code must be non-empty"));
        }
        let active_valid = input
            .assignments
            .iter()
            .filter(|a| {
                a.role_code == req.role_code
                    && a.statutory_appointment_active
                    && a.competency_status == CompetencyStatus::Current
            })
            .count();
        if active_valid < req.required_count {
            violations.push(format!(
                "statutory role '{}' has {active_valid}/{} valid appointed seats (G-MUST-3)",
                req.role_code, req.required_count
            ));
        }
    }

    let state = if violations.is_empty() {
        RosterFeasibilityState::Feasible
    } else {
        RosterFeasibilityState::InfeasibleLabour
    };

    let mut enc = Encoder::new_frame(*b"MRST", 1);
    enc.put_str(&input.site_id);
    enc.put_str(&input.shift_id);
    enc.put_u8(u8::from(state == RosterFeasibilityState::Feasible));
    enc.put_u64(violations.len() as u64);
    for v in &violations {
        enc.put_str(v);
    }
    let digest_hex = blake3_hash(&enc.finish()).to_hex();

    Ok(ShiftRosterFeasibilityReport {
        site_id: input.site_id.clone(),
        shift_id: input.shift_id.clone(),
        state,
        violations,
        regulatory_compliance_claim: false,
        execution_authorized: false,
        digest_hex,
    })
}
