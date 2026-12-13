//! Muster workforce shift-roster feasibility and MUE critical-control verification (`BD-9VSU` / `NB-12`).
//! Determinism: BitwisePortable
//!
//! Privacy & no-claim boundary (`G-MUST-1`, `G-MUST-5`, `INV-002`): seat assignments carry strictly
//! pseudonymous `seat_token`s (zero personal names). Emits no compliance assertion or dispatch order.

use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use fmine_evidence::Refusal;
use fmine_registry::toml_subset::TomlDoc;
use fmine_units::Qty;
use fmine_workforce::ccv::{
    CcvControlState, CcvSuppressionAlarm, MueCcvPortfolioInput, MueCcvStream, MueFreshnessPolicy,
    evaluate_mue_ccv_portfolio,
};
use fmine_workforce::eb_shrinkage::{
    CrewProductivityInput, CrewShiftObservation, evaluate_crew_eb_productivity,
};
use fmine_workforce::productivity::{
    ControlGroup, PanelObservation, StaggeredDidInput, estimate_callaway_santanna_did,
};
use fmine_workforce::roster::{
    CompetencyStatus, FatigueEnvelopePolicy, RosterFeasibilityState, ShiftRosterFeasibilityInput,
    ShiftSeatAssignment, StatutoryRoleRequirement, evaluate_shift_roster_feasibility,
};

use crate::geotech::{
    SliceInput, default_next_actions, fmt_f64, fmt_opt_f64, fmt_str_array, invalid_input,
    load_worksheet, parse_u64_csv, row_opt_u64, row_req_bool, row_req_f64, row_req_str,
    row_req_u64, top_req_f64, top_req_str, top_req_u64,
};
use crate::{Envelope, json_string as js};

pub(super) const VERB: &str = "workforce roster";
pub(super) const USAGE: &str =
    "workforce roster (--synthetic [--productivity] | --input <worksheet.toml>)";
pub(super) const SCHEMA: &str = "fmine.workforce-roster.v1";

const NO_CLAIM: &str = "Evaluates pseudonymous shift-roster feasibility, MUE critical-control verification streams, and optional Callaway-Sant'Anna DiD / Empirical-Bayes crew productivity only. Contains zero personal data and supplies no regulatory compliance claim or execution authorization (INV-002).";

/// Parsed options for `fmine workforce roster` (`BD-9VSU`, `NB-23.3`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkforceOptions {
    pub input: SliceInput,
    pub include_productivity: bool,
}

pub(super) fn parse(words: &[String]) -> Result<WorkforceOptions, String> {
    let err = || format!("expected 'fmine {USAGE}'");
    if words.first().map(String::as_str) != Some("workforce")
        || words.get(1).map(String::as_str) != Some("roster")
    {
        return Err(err());
    }
    let mut input: Option<SliceInput> = None;
    let mut include_productivity = false;
    let mut i = 2usize;
    while i < words.len() {
        match words[i].as_str() {
            "--synthetic" => {
                if input.is_some() {
                    return Err(err());
                }
                input = Some(SliceInput::Synthetic);
                i += 1;
            }
            "--input" => {
                if input.is_some() {
                    return Err(err());
                }
                let path = words.get(i + 1).ok_or_else(err)?;
                if path.trim().is_empty() || path.starts_with("--") {
                    return Err(err());
                }
                input = Some(SliceInput::Worksheet(PathBuf::from(path)));
                i += 2;
            }
            "--productivity" => {
                if include_productivity {
                    return Err(err());
                }
                include_productivity = true;
                i += 1;
            }
            _ => return Err(err()),
        }
    }
    let input = input.ok_or_else(err)?;
    Ok(WorkforceOptions {
        input,
        include_productivity,
    })
}

fn synthetic_productivity_inputs(site_id: &str) -> (StaggeredDidInput, CrewProductivityInput) {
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

pub(super) fn execute(opts: &WorkforceOptions, root: &Path) -> Envelope {
    if matches!(opts.input, SliceInput::Worksheet(_)) && opts.include_productivity {
        let mut env = Envelope::refused(
            VERB,
            invalid_input(
                "workforce roster --productivity requires --synthetic (never silently substitute synthetic DiD/EB panels into a worksheet run)",
            ),
            default_next_actions(),
        );
        env.no_claim = Some(NO_CLAIM);
        return env;
    }
    let (mode, source_json, roster_in, ccv_in) = match &opts.input {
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
    let prod_rep = if opts.include_productivity {
        let (did_in, eb_in) = synthetic_productivity_inputs(&roster_rep.site_id);
        let did = match estimate_callaway_santanna_did(&did_in) {
            Ok(r) => r,
            Err(r) => return Envelope::refused(VERB, r, default_next_actions()),
        };
        let eb = match evaluate_crew_eb_productivity(&eb_in) {
            Ok(r) => r,
            Err(r) => return Envelope::refused(VERB, r, default_next_actions()),
        };
        Some((did, eb))
    } else {
        None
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
    let prod_json = match &prod_rep {
        Some((did, eb)) => format!(
            "{{\"synthetic_fixture\":true,\"evidence_class\":\"modelled_uncalibrated\",\"staggered_did\":{{\"study_id\":{},\"unit_count\":{},\"period_count\":{},\"overall_post_att\":{},\"naive_twfe_estimate\":{},\"uniform_critical_value\":{},\"regulatory_compliance_claim\":{},\"execution_authorized\":{},\"digest_hex\":{}}},\"eb_shrinkage\":{{\"site_id\":{},\"crew_count\":{},\"grand_mean\":{},\"within_crew_variance\":{},\"between_crew_tau_sq\":{},\"regulatory_compliance_claim\":{},\"execution_authorized\":{},\"digest_hex\":{}}}}}",
            js(&did.study_id),
            did.unit_count,
            did.period_count,
            fmt_f64(did.overall_post_att.value()),
            fmt_f64(did.naive_twfe_estimate.value()),
            fmt_f64(did.uniform_critical_value.value()),
            did.regulatory_compliance_claim,
            did.execution_authorized,
            js(&did.digest_hex),
            js(&eb.site_id),
            eb.crew_count,
            fmt_f64(eb.grand_mean.value()),
            fmt_f64(eb.within_crew_variance.value()),
            fmt_f64(eb.between_crew_tau_sq.value()),
            eb.regulatory_compliance_claim,
            eb.execution_authorized,
            js(&eb.digest_hex),
        ),
        None => "null".to_string(),
    };

    let payload = format!(
        "{{\"schema\":{},\"mode\":{},\"source\":{source_json},\"roster\":{{\"site_id\":{},\"shift_id\":{},\"state\":{},\"violations\":{},\"digest_hex\":{}}},\"ccv\":{ccv_json},\"productivity\":{prod_json}}}",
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
    if let Some((did, eb)) = &prod_rep {
        let _ = writeln!(
            md,
            "- Callaway-Sant'Anna overall post ATT: `{}` (naive TWFE: `{}`; digest `{}`)\n- Empirical-Bayes crew grand mean: `{}` (`{}` pseudonymous crews; digest `{}`)",
            fmt_f64(did.overall_post_att.value()),
            fmt_f64(did.naive_twfe_estimate.value()),
            did.digest_hex,
            fmt_f64(eb.grand_mean.value()),
            eb.crew_count,
            eb.digest_hex,
        );
    }
    let _ = writeln!(md, "\n{NO_CLAIM}");

    let mut env = Envelope::ok(VERB, payload, default_next_actions());
    env.certificate = Some(roster_rep.digest_hex);
    env.no_claim = Some(NO_CLAIM);
    env.rendered_markdown = Some(md);
    env
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn workforce_roster_productivity_flag_parses_and_replays_zero_pii() {
        let words: Vec<String> = ["workforce", "roster", "--synthetic", "--productivity"]
            .into_iter()
            .map(str::to_string)
            .collect();
        let opts = parse(&words).expect("parse workforce productivity flag");
        assert!(opts.include_productivity);
        let e1 = execute(&opts, Path::new("."));
        let e2 = execute(&opts, Path::new("."));
        assert_eq!(e1.status, "ok");
        assert_eq!(e1.exit_code, 0);
        assert_eq!(e1.payload_json, e2.payload_json);
        assert!(e1.payload_json.contains("\"staggered_did\""));
        assert!(e1.payload_json.contains("\"eb_shrinkage\""));
        assert!(e1.payload_json.contains("\"execution_authorized\":false"));
        assert!(
            e1.payload_json
                .contains("\"regulatory_compliance_claim\":false")
        );
        assert!(e1.payload_json.contains("\"synthetic_fixture\":true"));

        // Worksheet + --productivity must refuse fail-closed rather than silently emitting synthetic panels.
        let ws_words: Vec<String> = [
            "workforce",
            "roster",
            "--input",
            "site_roster.toml",
            "--productivity",
        ]
        .into_iter()
        .map(str::to_string)
        .collect();
        let ws_opts = parse(&ws_words).expect("parse worksheet + productivity");
        let ws_env = execute(&ws_opts, Path::new("."));
        assert_eq!(ws_env.status, "refused");
        assert_eq!(
            ws_env.refusal.as_ref().map(|r| r.code),
            Some("FMINE-REF-105")
        );
    }
}
