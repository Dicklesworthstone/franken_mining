//! Canonical source-complete capital reports. No render-time arithmetic changes a selection.
//! Determinism: Exact (colour and UU metadata use their stored IEEE bits).

use std::{collections::BTreeMap, fmt::Write as _};

use fmine_evidence::{AoaStatus, AssertionSource, Color};

use super::*;

mod brief;

pub(super) fn js(value: &str) -> String {
    let mut out = String::from("\"");
    for c in value.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c.is_control() => {
                let _ = write!(out, "\\u{:04x}", c as u32);
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}
pub(super) fn ratio(value: Rat) -> String {
    format!("{}/{}", value.num(), value.den())
}
pub(super) fn rq(value: Rat) -> String {
    js(&ratio(value))
}
pub(super) fn mq(value: Money) -> String {
    js(&money_ratio(value))
}
pub(super) fn money_ratio(value: Money) -> String {
    let (mut a, mut b) = (value.minor.unsigned_abs(), Money::SCALE as u128);
    while b != 0 {
        (a, b) = (b, a % b);
    }
    // gcd divides the fixed 10,000-unit scale, so this cast always fits signed i128.
    let divisor = a as i128;
    format!("{}/{}", value.minor / divisor, Money::SCALE / divisor)
}
pub(super) fn ids(values: &[String]) -> String {
    format!(
        "[{}]",
        values.iter().map(|s| js(s)).collect::<Vec<_>>().join(",")
    )
}
pub(super) fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}
pub(super) fn currency(value: Currency) -> String {
    js(&format!("{value:?}"))
}

pub(super) fn value_tag(kind: &str, value: &str) -> String {
    let mut enc = Encoder::new_frame(*b"CAPI", 1);
    enc.put_str(kind);
    enc.put_str(value);
    format!("{kind}:{}", sha256(&enc.finish()))
}

pub(super) fn policy_json(p: &ProgramPolicy) -> String {
    format!(
        "{{\"model_key\":{},\"currency\":{},\"valuation_basis\":{},\"budget\":{},\"budget_currency\":{},\"tail_mass\":{},\"max_tail_loss\":{},\"max_tail_loss_currency\":{},\"payoff_convention\":{},\"reference_class_basis\":{}}}",
        js(&p.model_key),
        currency(p.currency),
        js(&p.valuation_basis),
        mq(p.budget),
        currency(p.budget.ccy),
        rq(p.tail_mass),
        p.max_tail_loss.map_or_else(|| "null".into(), mq),
        p.max_tail_loss
            .map_or_else(|| "null".into(), |v| currency(v.ccy)),
        js(&p.payoff_convention),
        js(&p.reference_class_basis)
    )
}

pub(super) fn candidate_json(c: &CapitalCandidate) -> String {
    let mut payoffs = c.payoffs.clone();
    payoffs.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.minor.cmp(&b.1.minor)));
    let payoffs = payoffs
        .iter()
        .map(|(id, v)| {
            format!(
                "{{\"state_id\":{},\"value\":{},\"currency\":{}}}",
                js(id),
                mq(*v),
                currency(v.ccy)
            )
        })
        .collect::<Vec<_>>()
        .join(",");
    let mut requires = c.requires.clone();
    requires.sort();
    format!(
        "{{\"model_key\":{},\"candidate_id\":{},\"label\":{},\"currency\":{},\"valuation_basis\":{},\"cost\":{},\"cost_currency\":{},\"requires\":{},\"exclusion_group\":{},\"reference_class_basis\":{},\"payoffs\":[{payoffs}]}}",
        js(&c.model_key),
        js(&c.candidate_id),
        js(&c.label),
        currency(c.currency),
        js(&c.valuation_basis),
        mq(c.cost),
        currency(c.cost.ccy),
        ids(&requires),
        c.exclusion_group
            .as_deref()
            .map_or_else(|| "null".into(), js),
        js(&c.reference_class_basis)
    )
}

pub(super) fn equity_json(equity: &EquityBasis) -> String {
    let mut baseline: Vec<_> = equity.baseline_nav.iter().collect();
    baseline.sort_by(|a, b| a.0.cmp(&b.0));
    let baseline = baseline
        .iter()
        .map(|(id, value)| {
            format!(
                "{{\"state_id\":{},\"value\":{},\"currency\":{}}}",
                js(id),
                mq(*value),
                currency(value.ccy)
            )
        })
        .collect::<Vec<_>>()
        .join(",");
    let mut changes: Vec<_> = equity.share_changes.iter().collect();
    changes.sort_by(|a, b| (&a.candidate_id, &a.state_id).cmp(&(&b.candidate_id, &b.state_id)));
    let changes = changes
        .iter()
        .map(|change| {
            format!(
                "{{\"candidate_id\":{},\"state_id\":{},\"units\":{}}}",
                js(&change.candidate_id),
                js(&change.state_id),
                rq(change.units)
            )
        })
        .collect::<Vec<_>>()
        .join(",");
    format!(
        "{{\"model_key\":{},\"currency\":{},\"valuation_basis\":{},\"entity\":{},\"share_class\":{},\"shares_per_unit\":{},\"initial_share_units\":{},\"baseline_nav\":[{baseline}],\"share_changes\":[{changes}],\"max_tail_loss_per_share\":{}}}",
        js(&equity.model_key),
        currency(equity.currency),
        js(&equity.valuation_basis),
        js(&equity.entity),
        js(&equity.share_class),
        rq(equity.shares_per_unit),
        rq(equity.initial_share_units),
        equity
            .max_tail_loss_per_share
            .map_or_else(|| "null".into(), rq)
    )
}

pub(super) fn funding_json(funding: &ProgramFunding) -> String {
    let mut available = funding.available_cash.clone();
    available.sort_by(|a, b| a.0.cmp(&b.0));
    let available = available
        .iter()
        .map(|(id, value)| {
            format!(
                "{{\"state_id\":{},\"value\":{},\"currency\":{}}}",
                js(id),
                mq(*value),
                currency(value.ccy)
            )
        })
        .collect::<Vec<_>>()
        .join(",");
    let mut requirements = funding.requirements.clone();
    requirements
        .sort_by(|a, b| (&a.candidate_id, &a.state_id).cmp(&(&b.candidate_id, &b.state_id)));
    let requirements = requirements
        .iter()
        .map(|r| {
            format!(
                "{{\"candidate_id\":{},\"state_id\":{},\"value\":{},\"currency\":{}}}",
                js(&r.candidate_id),
                js(&r.state_id),
                mq(r.value),
                currency(r.value.ccy)
            )
        })
        .collect::<Vec<_>>()
        .join(",");
    format!(
        "{{\"model_key\":{},\"currency\":{},\"cash_period\":{},\"cash_basis\":{},\"minimum_cash\":{},\"minimum_cash_currency\":{},\"available_cash\":[{available}],\"requirements\":[{requirements}]}}",
        js(&funding.model_key),
        currency(funding.currency),
        js(&funding.cash_period),
        js(&funding.cash_basis),
        mq(funding.minimum_cash),
        currency(funding.minimum_cash.ccy)
    )
}

pub(super) fn funding_schedule_json(funding: &FundingSchedule) -> String {
    let mut periods: Vec<_> = funding.periods.iter().collect();
    periods.sort_by(|a, b| (&a.cash_period, &a.id).cmp(&(&b.cash_period, &b.id)));
    let period_order: BTreeMap<_, _> = periods
        .iter()
        .enumerate()
        .map(|(index, period)| (period.id.as_str(), index))
        .collect();
    let position = |id: &str| period_order.get(id).copied().unwrap_or(usize::MAX);
    let periods = periods
        .iter()
        .map(|p| {
            format!(
                "{{\"id\":{},\"cash_period\":{},\"minimum_cash\":{},\"minimum_cash_currency\":{}}}",
                js(&p.id),
                js(&p.cash_period),
                mq(p.minimum_cash),
                currency(p.minimum_cash.ccy)
            )
        })
        .collect::<Vec<_>>()
        .join(",");
    let mut opening: Vec<_> = funding.opening_cash.iter().collect();
    opening.sort_by(|a, b| a.0.cmp(&b.0));
    let opening = opening
        .iter()
        .map(|(id, value)| {
            format!(
                "{{\"state_id\":{},\"value\":{},\"currency\":{}}}",
                js(id),
                mq(*value),
                currency(value.ccy)
            )
        })
        .collect::<Vec<_>>()
        .join(",");
    let mut baseline: Vec<_> = funding.baseline_flows.iter().collect();
    baseline.sort_by(|a, b| {
        (position(&a.period_id), &a.period_id, &a.state_id).cmp(&(
            position(&b.period_id),
            &b.period_id,
            &b.state_id,
        ))
    });
    let baseline = baseline
        .iter()
        .map(|f| {
            format!(
                "{{\"period_id\":{},\"state_id\":{},\"value\":{},\"currency\":{}}}",
                js(&f.period_id),
                js(&f.state_id),
                mq(f.value),
                currency(f.value.ccy)
            )
        })
        .collect::<Vec<_>>()
        .join(",");
    let mut candidates: Vec<_> = funding.candidate_flows.iter().collect();
    candidates.sort_by(|a, b| {
        (
            position(&a.period_id),
            &a.period_id,
            &a.candidate_id,
            &a.state_id,
        )
            .cmp(&(
                position(&b.period_id),
                &b.period_id,
                &b.candidate_id,
                &b.state_id,
            ))
    });
    let candidates = candidates
        .iter()
        .map(|f| {
            format!(
                "{{\"period_id\":{},\"candidate_id\":{},\"state_id\":{},\"value\":{},\"currency\":{}}}",
                js(&f.period_id),
                js(&f.candidate_id),
                js(&f.state_id),
                mq(f.value),
                currency(f.value.ccy)
            )
        })
        .collect::<Vec<_>>()
        .join(",");
    format!(
        "{{\"model_key\":{},\"currency\":{},\"cash_basis\":{},\"opening_date\":{},\"opening_cash\":[{opening}],\"periods\":[{periods}],\"baseline_flows\":[{baseline}],\"candidate_flows\":[{candidates}]}}",
        js(&funding.model_key),
        currency(funding.currency),
        js(&funding.cash_basis),
        js(&funding.opening_date)
    )
}

fn weights_json(w: &WeightSet) -> String {
    let mut states = w.states.clone();
    states.sort_by(|a, b| a.0.cmp(&b.0));
    let states = states
        .iter()
        .map(|(id, weight)| format!("{{\"state_id\":{},\"weight\":{}}}", js(id), rq(*weight)))
        .collect::<Vec<_>>()
        .join(",");
    format!(
        "{{\"model_key\":{},\"question\":{},\"states\":[{states}]}}",
        js(&w.model_key),
        js(&w.question)
    )
}

pub(super) fn evidence(value: EvidenceClass) -> &'static str {
    match value {
        EvidenceClass::Measured => "measured",
        EvidenceClass::Derived => "derived",
        EvidenceClass::ModelledCalibrated => "modelled_calibrated",
        EvidenceClass::ModelledUncalibrated => "modelled_uncalibrated",
        EvidenceClass::Assumed => "assumed",
        EvidenceClass::Elicited => "elicited",
        EvidenceClass::Transferred {
            aoa: AoaStatus::Inside,
        } => "transferred_inside",
        EvidenceClass::Transferred {
            aoa: AoaStatus::Outside,
        } => "transferred_outside",
        EvidenceClass::Transferred {
            aoa: AoaStatus::NotAssessed,
        } => "transferred_not_assessed",
        EvidenceClass::Assertion {
            source: AssertionSource::Issuer,
        } => "assertion_issuer",
        EvidenceClass::Assertion {
            source: AssertionSource::Agent,
        } => "assertion_agent",
        EvidenceClass::Assertion {
            source: AssertionSource::Extraction,
        } => "assertion_extraction",
        EvidenceClass::Assertion {
            source: AssertionSource::Secondary,
        } => "assertion_secondary",
    }
}
fn color_json(value: Color) -> String {
    match value {
        Color::Verified { lo, hi } => format!(
            "{{\"name\":\"verified\",\"lo_bits\":\"{:016x}\",\"hi_bits\":\"{:016x}\"}}",
            lo.to_bits(),
            hi.to_bits()
        ),
        Color::Estimated {
            estimator,
            dispersion,
        } => format!(
            "{{\"name\":\"estimated\",\"estimator\":{},\"dispersion_bits\":\"{:016x}\"}}",
            js(&estimator),
            dispersion.to_bits()
        ),
        Color::Validated { regime, dataset } => {
            let bounds = regime
                .bounds()
                .iter()
                .map(|(axis, (lo, hi))| {
                    format!(
                        "{{\"axis\":{},\"lo_bits\":\"{:016x}\",\"hi_bits\":\"{:016x}\"}}",
                        js(axis),
                        lo.to_bits(),
                        hi.to_bits()
                    )
                })
                .collect::<Vec<_>>()
                .join(",");
            format!(
                "{{\"name\":\"validated\",\"dataset\":{},\"regime\":[{bounds}]}}",
                js(&dataset)
            )
        }
    }
}

/// Bind/display metadata omitted by generic Claim identity, including the computed colour and exact UU bits.
pub(super) fn claim_json<T>(claim: &Claim<T>, value: &str) -> String {
    let anchors = claim
        .anchors
        .iter()
        .map(|a| {
            format!(
                "{{\"artifact_path\":{},\"sha256\":{},\"locator\":{}}}",
                js(&a.artifact_path),
                js(&hex(&a.artifact_sha256)),
                js(&a.locator)
            )
        })
        .collect::<Vec<_>>()
        .join(",");
    let uu = claim.uu_terms.iter().map(|u| format!("{{\"scenario_id\":{},\"description\":{},\"downside_exposure_usd_m\":{},\"downside_bits\":\"{:016x}\",\"trigger_indicator\":{}}}", js(&u.scenario_id), js(&u.description), u.downside_exposure_usd_m, u.downside_exposure_usd_m.to_bits(), js(&u.trigger_indicator))).collect::<Vec<_>>().join(",");
    let color = claim
        .color()
        .map_or_else(|e| format!("{{\"refusal\":{}}}", js(&e.what)), color_json);
    let additivity = match claim.additivity {
        AdditivityClass::ExtensiveAdditive => "extensive_additive",
        AdditivityClass::IntensiveWeighted => "intensive_weighted",
        AdditivityClass::NonAdditive => "non_additive",
    };
    format!(
        "{{\"id\":{},\"metric_key\":{},\"value_tag\":{},\"value\":{value},\"canonical_body_hex\":{},\"representation\":\"deterministic\",\"support\":\"period_aggregate\",\"additivity\":{},\"evidence\":{},\"evidence_tag\":{},\"epistemic_tag\":{},\"state\":{},\"state_tag\":{},\"confidentiality\":{},\"uu_terms\":[{uu}],\"parents\":{},\"anchors\":[{anchors}],\"supersedes\":{},\"stale\":{},\"calibration_failed\":{},\"color\":{color}}}",
        js(&claim.claim_id.to_string()),
        js(&claim.metric_key),
        js(claim.value_tag()),
        js(&hex(&claim.canonical_body())),
        js(additivity),
        js(evidence(claim.evidence)),
        js(&hex(&claim.evidence.tag())),
        js(&hex(&claim.epistemic.tag())),
        js(if claim.state == KnowledgeState::Known {
            "known"
        } else {
            "estimated"
        }),
        claim.state.tag(),
        js(&claim.confidentiality().to_string()),
        ids(&claim
            .parents
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()),
        claim
            .supersedes
            .map_or_else(|| "null".into(), |id| js(&id.to_string())),
        claim.stale,
        claim.calibration_failed
    )
}

pub(super) fn inputs_json(inputs: &ProgramInputs) -> String {
    let candidates = inputs
        .candidates
        .iter()
        .map(|c| claim_json(c, &candidate_json(&c.value)))
        .collect::<Vec<_>>()
        .join(",");
    let schedule = inputs
        .funding_schedule
        .as_ref()
        .map_or_else(String::new, |claim| {
            format!(
                ",\"funding_schedule\":{}",
                claim_json(claim, &funding_schedule_json(&claim.value))
            )
        });
    let equity = inputs.equity.as_ref().map_or_else(String::new, |claim| {
        format!(
            ",\"equity\":{}",
            claim_json(claim, &equity_json(&claim.value))
        )
    });
    let entity = inputs
        .entity_funding
        .as_ref()
        .map_or_else(String::new, |claim| {
            format!(
                ",\"entity_funding\":{}",
                claim_json(claim, &crate::entity::render::funding_json(&claim.value))
            )
        });
    let valuations = if inputs.entity_valuations.is_empty() {
        String::new()
    } else {
        format!(
            ",\"entity_valuations\":[{}]",
            inputs
                .entity_valuations
                .iter()
                .map(|claim| claim_json(
                    claim,
                    &crate::entity::valuation::render::input_json(&claim.value)
                ))
                .collect::<Vec<_>>()
                .join(",")
        )
    };
    let stability = inputs
        .selection_stability
        .as_ref()
        .map_or_else(String::new, |claim| {
            format!(
                ",\"selection_stability\":{}",
                claim_json(claim, &claim.value.to_json())
            )
        });
    let robustness = inputs
        .robustness
        .as_ref()
        .map_or_else(String::new, |claim| {
            format!(
                ",\"robustness\":{}",
                claim_json(claim, &claim.value.to_json())
            )
        });
    let permits = inputs.permits.as_ref().map_or_else(String::new, |claim| {
        format!(",\"permits\":{}", claim_json(claim, &claim.value.to_json()))
    });
    format!(
        "{{\"policy\":{},\"weights\":{},\"candidates\":[{candidates}],\"funding\":{}{schedule}{equity}{entity}{valuations}{stability}{robustness}{permits}}}",
        claim_json(&inputs.policy, &policy_json(&inputs.policy.value)),
        claim_json(&inputs.weights, &weights_json(&inputs.weights.value)),
        inputs.funding.as_ref().map_or_else(
            || "null".into(),
            |claim| claim_json(claim, &funding_json(&claim.value))
        )
    )
}

pub(super) fn statistics_json(s: &AlternativeStats) -> String {
    let states = s.states.iter().map(|r| format!("{{\"state_id\":{},\"weight\":{},\"payoff\":{},\"best_in_hindsight\":{},\"regret\":{}}}", js(&r.state_id), rq(r.weight), rq(r.payoff.major), rq(r.best_in_hindsight.major), rq(r.regret.major))).collect::<Vec<_>>().join(",");
    format!(
        "{{\"mean\":{},\"p10\":{},\"p50\":{},\"p90\":{},\"cvar95_loss\":{},\"mean_regret\":{},\"max_regret\":{},\"states\":[{states}]}}",
        rq(s.mean.major),
        rq(s.p10_p50_p90[0].major),
        rq(s.p10_p50_p90[1].major),
        rq(s.p10_p50_p90[2].major),
        rq(s.cvar95_loss.major),
        rq(s.mean_regret.major),
        rq(s.max_regret.major)
    )
}

pub(super) fn per_share_statistics_json(s: &PerShareStats) -> String {
    let states = s.states.iter().map(|r| format!("{{\"state_id\":{},\"weight\":{},\"payoff\":{},\"best_in_hindsight\":{},\"regret\":{}}}", js(&r.state_id), rq(r.weight), rq(r.payoff.major), rq(r.best_in_hindsight.major), rq(r.regret.major))).collect::<Vec<_>>().join(",");
    format!(
        "{{\"mean\":{},\"p10\":{},\"p50\":{},\"p90\":{},\"cvar95_loss\":{},\"mean_regret\":{},\"max_regret\":{},\"states\":[{states}]}}",
        rq(s.mean.major),
        rq(s.p10_p50_p90[0].major),
        rq(s.p10_p50_p90[1].major),
        rq(s.p10_p50_p90[2].major),
        rq(s.cvar95_loss.major),
        rq(s.mean_regret.major),
        rq(s.max_regret.major)
    )
}

pub(super) fn equity_assessment_json(equity: &EquityAssessment) -> String {
    let states = equity.states.iter().map(|s| format!(
        "{{\"state_id\":{},\"baseline_nav\":{},\"nav_change\":{},\"ending_nav\":{},\"baseline_shares\":{},\"share_change\":{},\"ending_shares\":{},\"baseline_nav_per_share\":{},\"ending_nav_per_share\":{},\"delta_nav_per_share\":{}}}",
        js(&s.state_id), rq(s.baseline_nav.major), rq(s.nav_change.major), rq(s.ending_nav.major),
        rq(s.baseline_shares), rq(s.share_change), rq(s.ending_shares),
        rq(s.baseline_nav_per_share.major),
        s.ending_nav_per_share.map_or_else(|| "null".into(), |v| rq(v.major)),
        s.delta_nav_per_share.map_or_else(|| "null".into(), |v| rq(v.major))
    )).collect::<Vec<_>>().join(",");
    format!("{{\"states\":[{states}]}}")
}

pub(super) fn rejection_json(r: &StructuralRejection) -> String {
    match r {
        StructuralRejection::PermitUnavailable {
            candidate,
            application,
            state_id,
            review,
        } => format!(
            "{{\"kind\":\"permit_unavailable\",\"candidate\":{},\"application\":{},\"state_id\":{},\"review\":{}}}",
            js(candidate),
            js(application),
            js(state_id),
            review.to_json(),
        ),
        StructuralRejection::BudgetExceeded => "{\"kind\":\"budget_exceeded\"}".into(),
        StructuralRejection::MissingPrerequisite {
            candidate,
            prerequisite,
        } => format!(
            "{{\"kind\":\"missing_prerequisite\",\"candidate\":{},\"prerequisite\":{}}}",
            js(candidate),
            js(prerequisite)
        ),
        StructuralRejection::MutualExclusion { group, candidates } => format!(
            "{{\"kind\":\"mutual_exclusion\",\"group\":{},\"candidates\":{}}}",
            js(group),
            ids(candidates)
        ),
        StructuralRejection::LiquidityShortfall {
            state_id,
            shortfall,
        } => format!(
            "{{\"kind\":\"liquidity_shortfall\",\"state_id\":{},\"shortfall\":{}}}",
            js(state_id),
            rq(shortfall.major)
        ),
        StructuralRejection::CashScheduleShortfall {
            period_id,
            checkpoint_date,
            state_id,
            shortfall,
        } => format!(
            "{{\"kind\":\"cash_schedule_shortfall\",\"period_id\":{},\"checkpoint_date\":{},\"state_id\":{},\"shortfall\":{}}}",
            period_id.as_deref().map_or_else(|| "null".into(), js),
            js(checkpoint_date),
            js(state_id),
            rq(shortfall.major)
        ),
        StructuralRejection::NonpositiveShareCount { state_id, shares } => format!(
            "{{\"kind\":\"nonpositive_share_count\",\"state_id\":{},\"shares\":{}}}",
            js(state_id),
            rq(*shares)
        ),
        StructuralRejection::EntityNonpositiveShareCount {
            entity,
            share_class,
            state_id,
            shares,
        } => format!(
            "{{\"kind\":\"entity_nonpositive_share_count\",\"entity\":{},\"share_class\":{},\"state_id\":{},\"shares\":{}}}",
            js(entity),
            js(share_class),
            js(state_id),
            rq(*shares)
        ),
        StructuralRejection::EntityCashShortfall {
            entity_id,
            state_id,
            period_id,
            checkpoint_date,
            phase,
            shortfall,
        } => format!(
            "{{\"kind\":\"entity_cash_shortfall\",\"entity_id\":{},\"state_id\":{},\"period_id\":{},\"checkpoint_date\":{},\"phase\":{},\"shortfall\":{}}}",
            js(entity_id),
            js(state_id),
            period_id.as_deref().map_or_else(|| "null".into(), js),
            js(checkpoint_date),
            js(crate::entity::render::phase_name(phase)),
            rq(shortfall.major)
        ),
        StructuralRejection::EntityCapitalCallShortfall {
            entity_id,
            call_id,
            state_id,
            period_id,
            checkpoint_date,
            shortfall,
        } => format!(
            "{{\"kind\":\"entity_capital_call_shortfall\",\"entity_id\":{},\"call_id\":{},\"state_id\":{},\"period_id\":{},\"checkpoint_date\":{},\"shortfall\":{}}}",
            js(entity_id),
            js(call_id),
            js(state_id),
            js(period_id),
            js(checkpoint_date),
            rq(shortfall.major)
        ),
    }
}

fn funding_assessment_json(funding: &FundingAssessment) -> String {
    let states = funding.states.iter().map(|s| format!(
        "{{\"state_id\":{},\"available_cash\":{},\"cash_required\":{},\"remaining_cash\":{},\"minimum_cash\":{},\"slack\":{}}}",
        js(&s.state_id), rq(s.available_cash.major), rq(s.cash_required.major), rq(s.remaining_cash.major), rq(s.minimum_cash.major), rq(s.slack.major)
    )).collect::<Vec<_>>().join(",");
    format!(
        "{{\"states\":[{states}],\"minimum_slack\":{}}}",
        rq(funding.minimum_slack.major)
    )
}

pub(super) fn funding_schedule_assessment_json(funding: &FundingScheduleAssessment) -> String {
    let checkpoints = funding.checkpoints.iter().map(|c| format!(
        "{{\"period_id\":{},\"checkpoint_date\":{},\"state_id\":{},\"opening_cash\":{},\"baseline_cash_flow\":{},\"candidate_cash_flow\":{},\"closing_cash\":{},\"minimum_cash\":{},\"slack\":{}}}",
        c.period_id.as_deref().map_or_else(|| "null".into(), js),
        js(&c.checkpoint_date), js(&c.state_id), rq(c.opening_cash.major),
        rq(c.baseline_cash_flow.major), rq(c.candidate_cash_flow.major),
        rq(c.closing_cash.major), rq(c.minimum_cash.major), rq(c.slack.major)
    )).collect::<Vec<_>>().join(",");
    format!(
        "{{\"checkpoints\":[{checkpoints}],\"minimum_slack\":{}}}",
        rq(funding.minimum_slack.major)
    )
}

pub(super) fn summary_json(s: &ProgramSummary) -> String {
    let choices = s.choices.iter().map(|r| {
        let schedule = r.funding_schedule.as_ref().map_or_else(String::new, |funding| {
            format!(",\"funding_schedule\":{}", funding_schedule_assessment_json(funding))
        });
        let equity = r.equity.as_ref().map_or_else(String::new, |equity| {
            format!(
                ",\"equity\":{},\"per_share_statistics\":{},\"per_share_tail_loss\":{}",
                equity_assessment_json(equity),
                r.per_share_statistics.as_ref().map_or_else(|| "null".into(), per_share_statistics_json),
                r.per_share_tail_loss.map_or_else(|| "null".into(), |v| rq(v.major))
            )
        });
        let entity = r.entity_funding.as_ref().map_or_else(String::new, |funding| {
            format!(",\"entity_funding\":{}", crate::entity::render::assessment_json(funding))
        });
        let valuations = if r.entity_valuations.is_empty() {
            String::new()
        } else {
            format!(
                ",\"entity_valuations\":[{}]",
                r.entity_valuations.iter().map(crate::entity::valuation::render::assessment_json).collect::<Vec<_>>().join(",")
            )
        };
        format!("{{\"bundle_id\":{},\"selected\":{},\"spend\":{},\"budget_slack\":{},\"funding\":{}{schedule}{equity}{entity}{valuations},\"structural_rejections\":[{}],\"risk_rejected\":{},\"tail_loss\":{},\"statistics\":{}}}", js(&r.bundle_id), ids(&r.selected), rq(r.spend.major), rq(r.budget_slack.major), r.funding.as_ref().map_or_else(|| "null".into(), funding_assessment_json), r.structural_rejections.iter().map(rejection_json).collect::<Vec<_>>().join(","), r.risk_rejected, r.tail_loss.map_or_else(|| "null".into(), |v| rq(v.major)), r.statistics.as_ref().map_or_else(|| "null".into(), statistics_json))
    }).collect::<Vec<_>>().join(",");
    let schedule = s
        .funding_schedule
        .as_ref()
        .map_or_else(String::new, |funding| {
            format!(",\"funding_schedule\":{}", funding_schedule_json(funding))
        });
    let equity = s.equity.as_ref().map_or_else(String::new, |equity| {
        format!(
            ",\"equity\":{},\"objective\":\"expected_change_in_equity_nav_per_share\",\"objective_unit\":\"USD/share\",\"statistics_unit\":\"USD\",\"per_share_statistics_unit\":\"USD/share\",\"tail_loss_unit\":\"USD\",\"per_share_tail_loss_unit\":\"USD/share\",\"expected_per_share_cost_of_risk_limit\":{}",
            equity_json(equity),
            s.expected_per_share_cost_of_risk_limit.map_or_else(|| "null".into(), |v| rq(v.major))
        )
    });
    let entity = s
        .entity_funding
        .as_ref()
        .map_or_else(String::new, |funding| {
            format!(
                ",\"entity_funding\":{}",
                crate::entity::render::funding_json(funding)
            )
        });
    let valuations = if s.entity_valuations.is_empty() {
        String::new()
    } else {
        format!(
            ",\"entity_valuations\":[{}]",
            s.entity_valuations
                .iter()
                .map(crate::entity::valuation::render::input_json)
                .collect::<Vec<_>>()
                .join(",")
        )
    };
    let stability = s.selection_stability.as_ref().map_or_else(
        || "null".into(),
        stability::SelectionStabilitySummary::to_json,
    );
    let robustness = s.robustness.as_ref().map_or_else(String::new, |summary| {
        format!(",\"robustness\":{}", summary.to_json())
    });
    let stability_status = if s.selection_stability.is_some() {
        "conditional_weighted_bootstrap"
    } else {
        "unavailable_static_declared_model"
    };
    let cash_objective = if s.policy.payoff_convention == CASH_PAYOFF_CONVENTION {
        ",\"objective\":\"expected_discounted_incremental_cash\",\"objective_unit\":\"USD\""
    } else {
        ""
    };
    let permit_reviews = if s.permit_reviews.is_empty() {
        String::new()
    } else {
        let rows = s
            .permit_reviews
            .iter()
            .map(|((application, state), review)| {
                format!(
                    "{{\"application\":{},\"state_id\":{},\"review\":{}}}",
                    js(application),
                    js(state),
                    review.to_json(),
                )
            })
            .collect::<Vec<_>>()
            .join(",");
        format!(",\"permit_reviews\":[{rows}]")
    };
    format!(
        "{{\"model_key\":{},\"question\":{},\"currency\":{},\"monetary_scale\":\"major_currency_units\",\"status\":{},\"policy\":{},\"funding\":{}{schedule}{equity}{entity}{valuations},\"choices\":[{choices}],\"unconstrained_winners\":{},\"feasible_winners\":{},\"expected_value_cost_of_risk_limit\":{},\"selection_frequency\":{stability},\"selection_frequency_status\":\"{stability_status}\",\"regret_reference\":\"all_structurally_feasible_subsets_before_risk_limit\"{robustness}{cash_objective}{permit_reviews}}}",
        js(&s.model_key),
        js(&s.question),
        currency(s.policy.currency),
        js(if s.unconstrained_winners.is_empty() {
            "no_structurally_feasible_program"
        } else if s.feasible_winners.is_empty() {
            "no_risk_feasible_program"
        } else {
            "ok"
        }),
        policy_json(&s.policy),
        s.funding
            .as_ref()
            .map_or_else(|| "null".into(), funding_json),
        ids(&s.unconstrained_winners),
        ids(&s.feasible_winners),
        s.expected_value_cost_of_risk_limit
            .map_or_else(|| "null".into(), |v| rq(v.major))
    )
}

pub(super) fn md(value: &str) -> String {
    value
        .replace('\\', "\\\\")
        .replace('|', "\\|")
        .replace('`', "\\`")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace(['\n', '\r'], " ")
}
pub(super) fn shown(value: Option<ExactMoney>) -> String {
    value.map_or_else(|| "unavailable".into(), |v| ratio(v.major))
}

pub(super) fn per_share_shown(value: Option<ExactPerShare>) -> String {
    value.map_or_else(|| "unavailable".into(), |v| ratio(v.major))
}

pub(super) fn selection_review(review: Result<&stability::SelectionStabilitySummary>) -> String {
    match review {
        Ok(s) => format!(
            "{{\"qualified\":true,\"scope\":\"nominal_selection_only\",\"problem_tag\":{}}}",
            js(&s.problem_tag)
        ),
        Err(r) => format!(
            "{{\"qualified\":false,\"scope\":\"descriptive_only\",\"code\":{},\"reason\":{}}}",
            js(r.code),
            js(&r.what)
        ),
    }
}

pub(super) fn selection_note(review: Result<&stability::SelectionStabilitySummary>) -> String {
    match review {
        Ok(_) => "Conditional selection stability applies only to the nominal comparison.".into(),
        Err(r) => format!("**Descriptive only.** {} ({}).", md(&r.what), r.code),
    }
}

impl EvaluatedProgram {
    /// The exact evaluated comparison, with all bundles, state results and rejections.
    #[must_use]
    pub fn summary_json(&self) -> String {
        summary_json(self.summary())
    }

    #[must_use]
    pub fn to_json(&self) -> String {
        self.report_json(&format!(
            ",\"selection_review\":{}",
            selection_review(self.decision_stability())
        ))
    }

    // DESIGN (bd-cp01). CAPR v1 binds the original static comparison.
    // A presentation-only review must not move the recorded nominal digest.
    pub(super) fn comparison_binding_json(&self) -> String {
        self.report_json("")
    }

    fn report_json(&self, review: &str) -> String {
        let summary = self.summary_json();
        format!(
            "{{\"schema\":\"fmine.capital-program.v1\",\"digest\":{},\"summary\":{summary}{review},\"claim\":{},\"inputs\":{},\"no_claim\":{},\"reserve_disclosure_claim\":false,\"execution_authorized\":false,\"geotechnical_signoff\":false,\"regulatory_compliance_claim\":false}}",
            js(&self.digest),
            claim_json(&self.claim, &summary),
            inputs_json(&self.inputs),
            js(self.no_claim())
        )
    }

    #[must_use]
    pub fn to_markdown(&self) -> String {
        let s = self.summary();
        let cash = s.policy.payoff_convention == CASH_PAYOFF_CONVENTION;
        let payoff_name = if cash {
            "discounted incremental cash"
        } else {
            "net delta-NAV"
        };
        let selection_note = selection_note(self.decision_stability());
        let (tail_limit, risk_unit, risk_cost, measurement_note, comparison_table) = if let Some(
            equity,
        ) =
            &s.equity
        {
            (
                equity
                    .max_tail_loss_per_share
                    .map_or_else(|| "unbounded".into(), ratio),
                "USD/share",
                per_share_shown(s.expected_per_share_cost_of_risk_limit),
                "Spending, budget, cash and total NAV figures are exact rational USD. The selection objective, risk limit, per-share statistics and cost of the risk limit are exact rational USD/share. Total-USD statistics remain separate reporting values.",
                "## Every declared subset: total equity NAV in USD\n\nSelection and the risk-limit status use the per-share results below. This table retains total-USD economics.\n\n| Bundle | Candidates | Spend | Budget slack | Mean net delta-NAV | Tail loss | CVaR95 loss | Mean regret | Max regret | Status |\n|---|---|---:|---:|---:|---:|---:|---:|---:|---|\n",
            )
        } else {
            (
                s.policy.max_tail_loss.map_or_else(
                    || "unbounded".into(),
                    |v| mq(v).trim_matches('"').to_string(),
                ),
                "USD",
                shown(s.expected_value_cost_of_risk_limit),
                "All monetary values below are exact rational major USD.",
                if cash {
                    "## Every declared subset\n\n| Bundle | Candidates | Spend | Budget slack | Mean discounted incremental cash | Tail loss | CVaR95 loss | Mean regret | Max regret | Status |\n|---|---|---:|---:|---:|---:|---:|---:|---:|---|\n"
                } else {
                    "## Every declared subset\n\n| Bundle | Candidates | Spend | Budget slack | Mean net delta-NAV | Tail loss | CVaR95 loss | Mean regret | Max regret | Status |\n|---|---|---:|---:|---:|---:|---:|---:|---:|---|\n"
                },
            )
        };
        let mut out = format!(
            "# Static capital program comparison\n\n{}\n\n**Declared model:** `{}`. **Evidence:** {}. **Confidentiality:** {}. **Digest:** `{}`.\n\n{}\n\n**Valuation basis:** {}. **Reference-class basis:** {}.\n\nBudget: {} USD. Upper loss tail mass: {}. Maximum tail loss: {tail_limit} {risk_unit}. Candidate {payoff_name} already includes spending; the cost column constrains the budget only.\n\n**Expected-value co-winners before risk limit:** {}. **Risk-feasible co-winners:** {}. **Expected-value cost of the risk limit:** {risk_cost} {risk_unit}.\n\n{selection_note} Regret compares every structurally feasible subset before the tail-loss limit. {measurement_note}\n\n{comparison_table}",
            md(&s.question),
            md(&s.model_key),
            evidence(self.claim.evidence),
            md(&self.claim.confidentiality().to_string()),
            self.digest,
            self.no_claim(),
            md(&s.policy.valuation_basis),
            md(&s.policy.reference_class_basis),
            mq(s.policy.budget).trim_matches('"'),
            ratio(s.policy.tail_mass),
            if s.unconstrained_winners.is_empty() {
                "none: no structurally feasible program".into()
            } else {
                md(&s.unconstrained_winners.join(", "))
            },
            if s.unconstrained_winners.is_empty() {
                "none: no structurally feasible program".into()
            } else if s.feasible_winners.is_empty() {
                "none: no risk-feasible program".into()
            } else {
                md(&s.feasible_winners.join(", "))
            }
        );
        for row in &s.choices {
            let status = if !row.structural_rejections.is_empty() {
                row.structural_rejections
                    .iter()
                    .map(|r| match r {
                        StructuralRejection::PermitUnavailable { candidate, application, state_id, review } =>
                            format!("{candidate} requires permit {application} in {state_id} ({})", review.state.label()),
                        StructuralRejection::BudgetExceeded => "budget exceeded".into(),
                        StructuralRejection::MissingPrerequisite {
                            candidate,
                            prerequisite,
                        } => format!("{candidate} requires {prerequisite}"),
                        StructuralRejection::MutualExclusion { group, candidates } => {
                            format!("group {group}: {} are exclusive", candidates.join(", "))
                        }
                        StructuralRejection::LiquidityShortfall {
                            state_id,
                            shortfall,
                        } => {
                            format!(
                                "cash-floor shortfall in {state_id}: {} USD",
                                ratio(shortfall.major)
                            )
                        }
                        StructuralRejection::CashScheduleShortfall {
                            period_id,
                            checkpoint_date,
                            state_id,
                            shortfall,
                        } => format!(
                            "cash-floor shortfall in {state_id} at {} ({checkpoint_date}): {} USD",
                            period_id.as_deref().unwrap_or("opening"),
                            ratio(shortfall.major)
                        ),
                        StructuralRejection::NonpositiveShareCount { state_id, shares } => {
                            format!(
                                "nonpositive ending shares in {state_id}: {} shares",
                                ratio(*shares)
                            )
                        }
                        StructuralRejection::EntityNonpositiveShareCount {
                            entity,
                            share_class,
                            state_id,
                            shares,
                        } => format!(
                            "nonpositive ending shares for {entity}/{share_class} in {state_id}: {} shares",
                            ratio(*shares)
                        ),
                        StructuralRejection::EntityCashShortfall {
                            entity_id,
                            state_id,
                            period_id,
                            checkpoint_date,
                            phase,
                            shortfall,
                        } => format!(
                            "entity cash-floor shortfall for {entity_id} in {state_id} at {} ({checkpoint_date}, {}): {} USD",
                            period_id.as_deref().unwrap_or("opening"),
                            crate::entity::render::phase_label(phase),
                            ratio(shortfall.major)
                        ),
                        StructuralRejection::EntityCapitalCallShortfall {
                            entity_id,
                            call_id,
                            state_id,
                            period_id,
                            checkpoint_date,
                            shortfall,
                        } => format!(
                            "capital-call shortfall for {entity_id}/{call_id} in {state_id} at {period_id} ({checkpoint_date}): {} USD",
                            ratio(shortfall.major)
                        ),
                    })
                    .collect::<Vec<String>>()
                    .join("; ")
            } else if row.risk_rejected {
                "risk limit exceeded".into()
            } else {
                "feasible".into()
            };
            let stats = &row.statistics;
            let _ = writeln!(
                out,
                "| `{}` | {} | {} | {} | {} | {} | {} | {} | {} | {} |",
                row.bundle_id,
                if row.selected.is_empty() {
                    "Do nothing".into()
                } else {
                    md(&row.selected.join(" + "))
                },
                ratio(row.spend.major),
                ratio(row.budget_slack.major),
                shown(stats.as_ref().map(|v| v.mean)),
                shown(row.tail_loss),
                shown(stats.as_ref().map(|v| v.cvar95_loss)),
                shown(stats.as_ref().map(|v| v.mean_regret)),
                shown(stats.as_ref().map(|v| v.max_regret)),
                md(&status)
            );
        }
        if let Some(equity) = &self.inputs.equity {
            equity_markdown(&mut out, equity, &s.choices);
        }
        crate::entity::valuation::render::static_markdown(
            &mut out,
            &self.inputs.entity_valuations,
            &s.choices,
        );
        if let Some(funding) = &self.inputs.funding {
            let f = &funding.value;
            let _ = writeln!(
                out,
                "\n## Funding over the declared cash window\n\n**Cash period:** {}. **Cash basis:** {}. **Minimum cash:** {} USD.\n\nEvery shared state must retain the declared floor after the program's cash requirements. This covers aggregate cash over the declared window; it does not establish every intra-period balance or a staged funding schedule. Cash requirements do not alter the supplied net delta-NAV payoffs.\n",
                md(&f.cash_period),
                md(&f.cash_basis),
                mq(f.minimum_cash).trim_matches('"')
            );
            claim_markdown(&mut out, funding);
            out.push_str("\n| Bundle | State | Available before program | Cash required | Cash remaining | Minimum cash | Slack |\n|---|---|---:|---:|---:|---:|---:|\n");
            for choice in &s.choices {
                if let Some(result) = &choice.funding {
                    for state in &result.states {
                        let _ = writeln!(
                            out,
                            "| `{}` | {} | {} | {} | {} | {} | {} |",
                            choice.bundle_id,
                            md(&state.state_id),
                            ratio(state.available_cash.major),
                            ratio(state.cash_required.major),
                            ratio(state.remaining_cash.major),
                            ratio(state.minimum_cash.major),
                            ratio(state.slack.major)
                        );
                    }
                }
            }
        } else if self.inputs.funding_schedule.is_none() && self.inputs.entity_funding.is_none() {
            out.push_str("\nScenario funding: not declared.\n");
        }
        if let Some(funding) = &self.inputs.funding_schedule {
            funding_schedule_markdown(
                &mut out,
                funding,
                &s.choices,
                s.policy.payoff_convention == CASH_PAYOFF_CONVENTION,
            );
        }
        if let Some(funding) = &self.inputs.entity_funding {
            crate::entity::render::inputs_markdown(&mut out, funding);
            for choice in &s.choices {
                if let Some(assessment) = &choice.entity_funding {
                    crate::entity::render::assessment_markdown(
                        &mut out,
                        &format!("Bundle {}", choice.bundle_id),
                        assessment,
                    );
                }
            }
        }
        out.push_str("\n## Candidate assumptions and source Claims\n\nEvery candidate remains an input, including candidates absent from all winning subsets.\n\n");
        for candidate in &self.inputs.candidates {
            let c = &candidate.value;
            let _ = writeln!(
                out,
                "### {} — {}\n\nSpending: {} USD. Reference-class basis: {}. Prerequisites: {}. Exclusion group: {}.\n",
                md(&c.candidate_id),
                md(&c.label),
                mq(c.cost).trim_matches('"'),
                md(&c.reference_class_basis),
                if c.requires.is_empty() {
                    "none".into()
                } else {
                    md(&c.requires.join(", "))
                },
                c.exclusion_group
                    .as_deref()
                    .map_or_else(|| "none".into(), md)
            );
            claim_markdown(&mut out, candidate);
            let _ = writeln!(
                out,
                "\n| State | Declared {payoff_name} (USD) |\n|---|---:|"
            );
            for (state, value) in &c.payoffs {
                let _ = writeln!(out, "| {} | {} |", md(state), mq(*value).trim_matches('"'));
            }
        }
        out.push_str(
            "\n## Shared scenario weights and policy\n\n| State | Exact weight |\n|---|---:|\n",
        );
        for (id, weight) in &self.inputs.weights.value.states {
            let _ = writeln!(out, "| {} | {} |", md(id), ratio(*weight));
        }
        claim_markdown(&mut out, &self.inputs.weights);
        claim_markdown(&mut out, &self.inputs.policy);
        if let Some(stability) = &s.selection_stability {
            out.push_str(&stability.to_markdown());
        }
        if let Some(claim) = &self.inputs.selection_stability {
            claim_markdown(&mut out, claim);
        }
        if let Some(robustness) = &s.robustness {
            out.push_str(&robustness.to_markdown());
        }
        if let Some(claim) = &self.inputs.robustness {
            claim_markdown(&mut out, claim);
        }
        out.push_str("\n## Declared unknown unknowns\n\n");
        for u in &self.claim.uu_terms {
            let _ = writeln!(
                out,
                "- {}: {}. Downside exposure: {} USD millions. Trigger: {}.",
                md(&u.scenario_id),
                md(&u.description),
                u.downside_exposure_usd_m,
                md(&u.trigger_indicator)
            );
        }
        out.push_str("\nAll four authority flags are false: reserve disclosure, execution authorization, geotechnical sign-off and regulatory compliance.\n");
        out
    }
}

fn equity_markdown(out: &mut String, equity: &Claim<EquityBasis>, choices: &[ProgramChoice]) {
    let e = &equity.value;
    let _ = writeln!(
        out,
        "\n## Per-share objective and ownership\n\n**Entity:** {}. **Share class:** {}. **Valuation basis:** {}. **Shares per declared unit:** {}. **Initial declared share units:** {}.\n\nFor each shared state, the program adds its candidates' total equity NAV changes and share-unit changes to the declared baseline. Actual shares equal declared share units times shares per unit. The objective is ending equity NAV / ending actual shares minus baseline equity NAV / baseline actual shares, evaluated before averaging across states. Positive share changes issue shares; negative changes retire shares. Candidate NAV assumptions already include financing and buyback economics.\n\nA nonpositive ending share count rejects that bundle in the affected state. Undefined ending and delta NAV/share values remain unavailable; no finite replacement is inserted. Existing total-USD risk limits are not used for the per-share objective.\n\n**Maximum upper-tail loss:** {} USD/share. All statistics in the following table are exact rational USD/share.\n\n| Bundle | Mean delta NAV/share | P10 | P50 | P90 | Tail loss | CVaR95 loss | Mean regret | Max regret | Status |\n|---|---:|---:|---:|---:|---:|---:|---:|---:|---|",
        md(&e.entity),
        md(&e.share_class),
        md(&e.valuation_basis),
        ratio(e.shares_per_unit),
        ratio(e.initial_share_units),
        e.max_tail_loss_per_share
            .map_or_else(|| "unbounded".into(), ratio)
    );
    for choice in choices {
        let stats = choice.per_share_statistics.as_ref();
        let _ = writeln!(
            out,
            "| `{}` | {} | {} | {} | {} | {} | {} | {} | {} | {} |",
            md(&choice.bundle_id),
            per_share_shown(stats.map(|s| s.mean)),
            per_share_shown(stats.map(|s| s.p10_p50_p90[0])),
            per_share_shown(stats.map(|s| s.p10_p50_p90[1])),
            per_share_shown(stats.map(|s| s.p10_p50_p90[2])),
            per_share_shown(choice.per_share_tail_loss),
            per_share_shown(stats.map(|s| s.cvar95_loss)),
            per_share_shown(stats.map(|s| s.mean_regret)),
            per_share_shown(stats.map(|s| s.max_regret)),
            if !choice.structural_rejections.is_empty() {
                "structurally rejected; reasons above"
            } else if choice.risk_rejected {
                "per-share risk limit exceeded"
            } else {
                "feasible"
            }
        );
    }
    claim_markdown(out, equity);
    let mut baseline: Vec<_> = e.baseline_nav.iter().collect();
    baseline.sort_by(|a, b| a.0.cmp(&b.0));
    out.push_str(
        "\n### Declared baseline equity NAV\n\n| State | Equity NAV (USD) |\n|---|---:|\n",
    );
    for (state, value) in baseline {
        let _ = writeln!(out, "| {} | {} |", md(state), mq(*value).trim_matches('"'));
    }
    let mut changes: Vec<_> = e.share_changes.iter().collect();
    changes.sort_by(|a, b| (&a.candidate_id, &a.state_id).cmp(&(&b.candidate_id, &b.state_id)));
    out.push_str("\n### Declared candidate share changes\n\nEvery candidate remains visible, including losing candidates and explicit zero changes. Values in this input table are declared share units. The bundle ledgers below normalize them to actual shares.\n\n| Candidate | State | Share-unit change |\n|---|---|---:|\n");
    for change in changes {
        let _ = writeln!(
            out,
            "| {} | {} | {} |",
            md(&change.candidate_id),
            md(&change.state_id),
            ratio(change.units)
        );
    }
    for choice in choices {
        if let Some(result) = &choice.equity {
            let _ = writeln!(
                out,
                "\n### Equity and shares for `{}`\n\nShare-count columns are actual shares. NAV/share columns are exact rational USD/share.\n\n| State | Baseline NAV (USD) | NAV change (USD) | Ending NAV (USD) | Baseline shares | Share change | Ending shares | Baseline NAV/share | Ending NAV/share | Delta NAV/share |\n|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|",
                md(&choice.bundle_id)
            );
            for state in &result.states {
                let _ = writeln!(
                    out,
                    "| {} | {} | {} | {} | {} | {} | {} | {} | {} | {} |",
                    md(&state.state_id),
                    ratio(state.baseline_nav.major),
                    ratio(state.nav_change.major),
                    ratio(state.ending_nav.major),
                    ratio(state.baseline_shares),
                    ratio(state.share_change),
                    ratio(state.ending_shares),
                    ratio(state.baseline_nav_per_share.major),
                    per_share_shown(state.ending_nav_per_share),
                    per_share_shown(state.delta_nav_per_share)
                );
            }
        }
    }
}

fn funding_schedule_markdown(
    out: &mut String,
    funding: &Claim<FundingSchedule>,
    choices: &[ProgramChoice],
    pays_initial_capital: bool,
) {
    let f = &funding.value;
    let cash_treatment = if pays_initial_capital {
        "Positive cash flows are receipts; negative cash flows are expenditures. Each shared state starts with its declared opening cash before initial capital. The selected candidates' initial capital is paid once at opening, before any period receipts; that closing opening-checkpoint balance must meet the first period's floor. Complete baseline and incremental candidate flows then change nominal cash period by period, excluding initial capital and discounting. Every period-end balance must meet its declared floor. An earlier breach remains a rejection even when later receipts restore cash.\n\nThese checks cover the post-capital opening and period-end dates, without establishing every intra-period balance or a contingent funding strategy. Cash flows do not change the already-net discounted incremental-cash payoffs or their joint risk. All monetary values are exact rational major USD."
    } else {
        "Positive cash flows are receipts; negative cash flows are expenditures. Each shared state starts with its declared opening cash. Baseline flows and the selected candidates' flows then change that balance period by period. The opening balance must meet the first period's floor, and every period-end balance must meet that period's floor. An earlier breach remains a rejection even when later receipts restore cash.\n\nThese checks cover the declared opening and period-end dates. They do not establish every intra-period balance or a contingent funding strategy. Cash flows do not alter the supplied net delta-NAV payoffs. All monetary values are exact rational major USD."
    };
    let _ = writeln!(
        out,
        "\n## Funding at declared cash checkpoints\n\n**Opening date:** {}. **Cash basis:** {}.\n\n{cash_treatment}\n",
        md(&f.opening_date),
        md(&f.cash_basis)
    );
    claim_markdown(out, funding);
    let mut periods: Vec<_> = f.periods.iter().collect();
    periods.sort_by(|a, b| (&a.cash_period, &a.id).cmp(&(&b.cash_period, &b.id)));
    let period_order: BTreeMap<_, _> = periods
        .iter()
        .enumerate()
        .map(|(index, period)| (period.id.as_str(), index))
        .collect();
    let position = |id: &str| period_order.get(id).copied().unwrap_or(usize::MAX);
    out.push_str("\n### Declared cash periods and floors\n\n| Period | Inclusive cash period | Minimum cash (USD) |\n|---|---|---:|\n");
    for p in &periods {
        let _ = writeln!(
            out,
            "| {} | {} | {} |",
            md(&p.id),
            md(&p.cash_period),
            mq(p.minimum_cash).trim_matches('"')
        );
    }
    let mut opening: Vec<_> = f.opening_cash.iter().collect();
    opening.sort_by(|a, b| a.0.cmp(&b.0));
    out.push_str("\n### Declared opening cash\n\n| State | Opening cash (USD) |\n|---|---:|\n");
    for (state, value) in opening {
        let _ = writeln!(out, "| {} | {} |", md(state), mq(*value).trim_matches('"'));
    }
    let mut baseline: Vec<_> = f.baseline_flows.iter().collect();
    baseline.sort_by(|a, b| {
        (position(&a.period_id), &a.period_id, &a.state_id).cmp(&(
            position(&b.period_id),
            &b.period_id,
            &b.state_id,
        ))
    });
    out.push_str("\n### Declared baseline cash flows\n\n| Period | State | Net cash flow (USD) |\n|---|---|---:|\n");
    for flow in baseline {
        let _ = writeln!(
            out,
            "| {} | {} | {} |",
            md(&flow.period_id),
            md(&flow.state_id),
            mq(flow.value).trim_matches('"')
        );
    }
    let mut candidates: Vec<_> = f.candidate_flows.iter().collect();
    candidates.sort_by(|a, b| {
        (
            position(&a.period_id),
            &a.period_id,
            &a.candidate_id,
            &a.state_id,
        )
            .cmp(&(
                position(&b.period_id),
                &b.period_id,
                &b.candidate_id,
                &b.state_id,
            ))
    });
    out.push_str("\n### Declared candidate cash flows\n\nEvery candidate's signed flows remain visible, including candidates absent from all winning subsets. Explicit zero rows are retained.\n\n| Period | Candidate | State | Net cash flow (USD) |\n|---|---|---|---:|\n");
    for flow in candidates {
        let _ = writeln!(
            out,
            "| {} | {} | {} | {} |",
            md(&flow.period_id),
            md(&flow.candidate_id),
            md(&flow.state_id),
            mq(flow.value).trim_matches('"')
        );
    }
    for choice in choices {
        if let Some(result) = &choice.funding_schedule {
            let _ = writeln!(
                out,
                "\n### Cash timeline for `{}`\n\nMinimum cash-floor slack across every state and checkpoint: {} USD.\n\n| State | Period | Checkpoint date | Opening cash | Baseline net | Program net | Closing cash | Floor | Slack | Checkpoint result |\n|---|---|---|---:|---:|---:|---:|---:|---:|---|",
                md(&choice.bundle_id),
                ratio(result.minimum_slack.major)
            );
            let mut checkpoints: Vec<_> = result.checkpoints.iter().collect();
            checkpoints.sort_by(|a, b| {
                (&a.state_id, &a.checkpoint_date, &a.period_id).cmp(&(
                    &b.state_id,
                    &b.checkpoint_date,
                    &b.period_id,
                ))
            });
            for c in checkpoints {
                let _ = writeln!(
                    out,
                    "| {} | {} | {} | {} | {} | {} | {} | {} | {} | {} |",
                    md(&c.state_id),
                    c.period_id.as_deref().map_or_else(|| "Opening".into(), md),
                    md(&c.checkpoint_date),
                    ratio(c.opening_cash.major),
                    ratio(c.baseline_cash_flow.major),
                    ratio(c.candidate_cash_flow.major),
                    ratio(c.closing_cash.major),
                    ratio(c.minimum_cash.major),
                    ratio(c.slack.major),
                    if c.slack.major.num() < 0 {
                        "floor breach"
                    } else {
                        "floor met"
                    }
                );
            }
        }
    }
}

pub(super) fn claim_markdown<T>(out: &mut String, claim: &Claim<T>) {
    let _ = writeln!(
        out,
        "\nClaim `{}` — {}; evidence {}; confidentiality {}.",
        claim.claim_id,
        md(&claim.metric_key),
        evidence(claim.evidence),
        md(&claim.confidentiality().to_string())
    );
    for a in &claim.anchors {
        let _ = writeln!(
            out,
            "- {} — {}; SHA-256 `{}`.",
            md(&a.artifact_path),
            md(&a.locator),
            hex(&a.artifact_sha256)
        );
    }
}
