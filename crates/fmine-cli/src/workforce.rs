//! Muster workforce shift-roster feasibility and MUE critical-control verification (`BD-9VSU` / `NB-12`).
//! Determinism: BitwisePortable
//!
//! Privacy & no-claim boundary (`G-MUST-1`, `G-MUST-5`, `INV-002`): seat assignments carry strictly
//! pseudonymous `seat_token`s (zero personal names). Emits no compliance assertion or dispatch order.

use std::fmt::Write as _;
use std::path::Path;

use fmine_evidence::Refusal;
use fmine_registry::toml_subset::TomlDoc;
use fmine_units::Qty;
use fmine_workforce::ccv::{
    CcvControlState, CcvSuppressionAlarm, MueCcvPortfolioInput, MueCcvStream, MueFreshnessPolicy,
    evaluate_mue_ccv_portfolio,
};
use fmine_workforce::roster::{
    CompetencyStatus, FatigueEnvelopePolicy, RosterFeasibilityState, ShiftRosterFeasibilityInput,
    ShiftSeatAssignment, StatutoryRoleRequirement, evaluate_shift_roster_feasibility,
};

use crate::geotech::{
    SliceInput, default_next_actions, fmt_f64, fmt_opt_f64, fmt_str_array, invalid_input,
    load_worksheet, parse_slice_args, parse_u64_csv, row_opt_u64, row_req_bool, row_req_f64,
    row_req_str, row_req_u64, top_req_f64, top_req_str, top_req_u64,
};
use crate::{Envelope, json_string as js};

pub(super) const VERB: &str = "workforce roster";
pub(super) const USAGE: &str = "workforce roster (--synthetic | --input <worksheet.toml>)";
pub(super) const SCHEMA: &str = "fmine.workforce-roster.v1";

const NO_CLAIM: &str = "Evaluates pseudonymous shift-roster feasibility and MUE critical-control verification streams only. Contains zero personal data and supplies no regulatory compliance claim or execution authorization (INV-002).";

pub(super) fn parse(words: &[String]) -> Result<SliceInput, String> {
    parse_slice_args(words, "workforce", "roster", USAGE)
}

fn roster_state_str(s: RosterFeasibilityState) -> &'static str {
    match s {
        RosterFeasibilityState::Feasible => "feasible",
        RosterFeasibilityState::InfeasibleLabour => "infeasible_labour",
    }
}

fn ccv_state_str(s: &CcvControlState) -> &'static str {
    match s {
        CcvControlState::VerifiedCurrent => "verified_current",
        CcvControlState::Stale => "stale",
        CcvControlState::Unverified => "unverified",
        CcvControlState::Conflicted(CcvSuppressionAlarm::TickAndFlickSuppressionAlarm) => {
            "conflicted_tick_and_flick"
        }
    }
}

fn synthetic_inputs() -> (ShiftRosterFeasibilityInput, MueCcvPortfolioInput) {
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

fn parse_worksheet(
    doc: &TomlDoc,
) -> Result<(ShiftRosterFeasibilityInput, Option<MueCcvPortfolioInput>), Refusal> {
    let site_id = top_req_str(doc, "site_id")?.to_string();
    let shift_id = top_req_str(doc, "shift_id")?.to_string();
    let fatigue_policy = FatigueEnvelopePolicy {
        max_shift_hours: Qty::new(top_req_f64(doc, "max_shift_hours")?),
        max_consecutive_night_shifts: u32::try_from(top_req_u64(
            doc,
            "max_consecutive_night_shifts",
        )?)
        .map_err(|_| invalid_input("max_consecutive_night_shifts overflows u32"))?,
        min_rest_between_shifts_hours: Qty::new(top_req_f64(doc, "min_rest_between_shifts_hours")?),
    };
    let mut required_statutory_roles = Vec::new();
    for row in doc.rows_of("role") {
        let count = usize::try_from(row_req_u64(row, "required_count")?)
            .map_err(|_| invalid_input("required_count overflows usize"))?;
        required_statutory_roles.push(StatutoryRoleRequirement {
            role_code: row_req_str(row, "role_code")?.to_string(),
            required_count: count,
        });
    }
    let mut assignments = Vec::new();
    for row in doc.rows_of("seat") {
        let competency_status = match row_req_str(row, "competency_status")? {
            "current" => CompetencyStatus::Current,
            "expired" => CompetencyStatus::Expired,
            "missing" => CompetencyStatus::Missing,
            other => {
                return Err(invalid_input(format!(
                    "unknown [[seat]].competency_status '{other}' (expected current|expired|missing)"
                )));
            }
        };
        assignments.push(ShiftSeatAssignment {
            seat_token: row_req_str(row, "seat_token")?.to_string(),
            role_code: row_req_str(row, "role_code")?.to_string(),
            competency_status,
            statutory_appointment_active: row_req_bool(row, "statutory_appointment_active")?,
            scheduled_shift_hours: Qty::new(row_req_f64(row, "scheduled_shift_hours")?),
            consecutive_night_shifts: u32::try_from(row_req_u64(row, "consecutive_night_shifts")?)
                .map_err(|_| invalid_input("consecutive_night_shifts overflows u32"))?,
            rest_since_prior_shift_hours: Qty::new(row_req_f64(
                row,
                "rest_since_prior_shift_hours",
            )?),
        });
    }
    let roster = ShiftRosterFeasibilityInput {
        site_id: site_id.clone(),
        shift_id,
        fatigue_policy,
        required_statutory_roles,
        assignments,
    };

    let mut streams = Vec::new();
    for row in doc.rows_of("ccv") {
        let audit = match (row_opt_u64(row, "audit_m")?, row_opt_u64(row, "audit_k")?) {
            (Some(m), Some(k)) => Some((m, k)),
            (None, None) => None,
            _ => {
                return Err(invalid_input(
                    "[[ccv]] must specify both audit_m and audit_k or neither",
                ));
            }
        };
        streams.push(MueCcvStream {
            mue_id: row_req_str(row, "mue_id")?.to_string(),
            critical_control_id: row_req_str(row, "critical_control_id")?.to_string(),
            policy: MueFreshnessPolicy {
                max_verification_age_hours: row_req_u64(row, "max_verification_age_hours")?,
                safety_function_attestation_ref: row_req_str(
                    row,
                    "safety_function_attestation_ref",
                )?
                .to_string(),
                min_answer_entropy_bits: Qty::new(row_req_f64(row, "min_answer_entropy_bits")?),
                audit_alpha: Qty::new(row_req_f64(row, "audit_alpha")?),
            },
            routine_checks_n: row_req_u64(row, "routine_checks_n")?,
            routine_defects_x: row_req_u64(row, "routine_defects_x")?,
            hours_since_last_verification: row_opt_u64(row, "hours_since_last_verification")?,
            random_audit_m_k: audit,
            answer_signature_counts: parse_u64_csv(
                row_req_str(row, "answer_signature_counts_csv")?,
                "answer_signature_counts_csv",
            )?,
            photo_timestamps_valid: row_req_bool(row, "photo_timestamps_valid")?,
        });
    }
    let ccv = if streams.is_empty() {
        None
    } else {
        Some(MueCcvPortfolioInput { site_id, streams })
    };
    Ok((roster, ccv))
}

pub(super) fn execute(input: &SliceInput, root: &Path) -> Envelope {
    let (mode, source_json, roster_in, ccv_in) = match input {
        SliceInput::Synthetic => {
            let (r, c) = synthetic_inputs();
            ("synthetic", "null".to_string(), r, Some(c))
        }
        SliceInput::Worksheet(path) => {
            match load_worksheet(root, path, "workforce worksheet", SCHEMA)
                .and_then(|(doc, src)| parse_worksheet(&doc).map(|(r, c)| (src, r, c)))
            {
                Ok((src, r, c)) => ("worksheet", src, r, c),
                Err(r) => return Envelope::refused(VERB, r, default_next_actions()),
            }
        }
    };

    let roster_rep = match evaluate_shift_roster_feasibility(&roster_in) {
        Ok(r) => r,
        Err(r) => return Envelope::refused(VERB, r, default_next_actions()),
    };
    let ccv_rep = match ccv_in {
        Some(ref c) => match evaluate_mue_ccv_portfolio(c) {
            Ok(r) => Some(r),
            Err(r) => return Envelope::refused(VERB, r, default_next_actions()),
        },
        None => None,
    };

    let ccv_json = match &ccv_rep {
        Some(c) => {
            let evals = c
                .evaluations
                .iter()
                .map(|e| {
                    format!(
                        "{{\"mue_id\":{},\"critical_control_id\":{},\"state\":{},\"routine_checks_n\":{},\"qp_upper_95\":{},\"e_value_conservative\":{},\"answer_entropy_bits\":{},\"reasons\":{}}}",
                        js(&e.mue_id),
                        js(&e.critical_control_id),
                        js(ccv_state_str(&e.state)),
                        e.routine_checks_n,
                        fmt_opt_f64(e.qp_upper_95.map(fmine_units::MassFraction::value)),
                        fmt_opt_f64(e.e_value_conservative.map(Qty::value)),
                        fmt_f64(e.answer_entropy_bits.value()),
                        fmt_str_array(&e.reasons),
                    )
                })
                .collect::<Vec<_>>()
                .join(",");
            format!(
                "{{\"site_id\":{},\"distinct_mue_count\":{},\"meets_gate_must_02_min_mues\":{},\"verified_current_count\":{},\"stale_or_unverified_count\":{},\"conflicted_count\":{},\"evaluations\":[{evals}],\"digest_hex\":{}}}",
                js(&c.site_id),
                c.distinct_mue_count,
                c.meets_gate_must_02_min_mues,
                c.verified_current_count,
                c.stale_or_unverified_count,
                c.conflicted_count,
                js(&c.digest_hex),
            )
        }
        None => "null".to_string(),
    };

    let payload = format!(
        "{{\"schema\":{},\"mode\":{},\"source\":{source_json},\"roster\":{{\"site_id\":{},\"shift_id\":{},\"state\":{},\"violations\":{},\"digest_hex\":{}}},\"ccv\":{ccv_json}}}",
        js(SCHEMA),
        js(mode),
        js(&roster_rep.site_id),
        js(&roster_rep.shift_id),
        js(roster_state_str(roster_rep.state)),
        fmt_str_array(&roster_rep.violations),
        js(&roster_rep.digest_hex),
    );
    let mut md = format!(
        "# Workforce Roster & MUE CCV (`{}` / `{}`)\n\n- Mode: `{mode}`\n- Roster state: `{}` ({} violations)\n- Roster digest: `{}`\n",
        roster_rep.site_id,
        roster_rep.shift_id,
        roster_state_str(roster_rep.state),
        roster_rep.violations.len(),
        roster_rep.digest_hex,
    );
    if let Some(c) = &ccv_rep {
        let _ = writeln!(
            md,
            "- CCV streams: `{}` verified, `{}` stale/unverified, `{}` conflicted (digest `{}`)",
            c.verified_current_count, c.stale_or_unverified_count, c.conflicted_count, c.digest_hex,
        );
    }
    let _ = writeln!(md, "\n{NO_CLAIM}");

    let mut env = Envelope::ok(VERB, payload, default_next_actions());
    env.certificate = Some(roster_rep.digest_hex);
    env.no_claim = Some(NO_CLAIM);
    env.rendered_markdown = Some(md);
    env
}
