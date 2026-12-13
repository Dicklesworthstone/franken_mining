//! Original-vintage rolling historical windows for the joint guidance test (BD-342).

use fmine_metrics::guidance::{HistoricalContinuation, HistoryVerdict, quarters};
use fmine_numerics::exact_feas::Certificate;

use super::*;

#[derive(Debug, Clone)]
pub struct HistoryExclusion {
    pub id: String,
    pub code: String,
    pub reason: String,
}

#[derive(Debug, Clone)]
pub struct HistorySourceWindow {
    pub id: String,
    pub source_claims: Vec<KeyedCell>,
    pub quarters: Vec<HistoricalContinuation>,
}

#[derive(Debug, Clone)]
pub struct HistoricalEnvelope {
    pub comparison: quarters::QuarterlyHistoryReport,
    pub sources: Vec<HistorySourceWindow>,
    pub exclusions: Vec<HistoryExclusion>,
}

fn quarter(serial: u32) -> Result<String> {
    let year = serial / 4;
    if !(1..=9999).contains(&year) {
        return Err(refuse(
            RefusalCode::SupportMismatch102,
            "historical quarter outside the calendar",
        ));
    }
    Ok(format!("{year}Q{}", serial % 4 + 1))
}

fn window(
    inputs: &CompletionInputs,
    cells: &[KeyedCell],
    shares: &OperatingShares,
    start: u32,
    count: u32,
) -> Result<HistorySourceWindow> {
    let subject = &inputs.production_guidance.value.subject;
    let family = GuidanceFamily::from_production_kind(inputs.production_guidance.value.kind)?;
    let metric = inputs.cost_metric()?;
    let [prod, rate] = source_lines(family, inputs.production_guidance.value.ownership, metric)?;
    // DESIGN (bd-230t.4). Only one original source may supply production, even if two would agree.
    let production: &[&str] = match family {
        GuidanceFamily::Gold => &[prod],
        GuidanceFamily::Copper => &[prod, COPPER_PRODUCTION_MLB],
    };
    let sold = sales_lines(family);
    let mut source_claims = Vec::new();
    let mut history = Vec::new();
    for serial in start..start + count {
        let release = quarter(serial)?;
        let read = |lines: &[&str]| select_lines(cells, subject, &release, &release, lines);
        let (p, s, r) = (read(production)?, read(sold)?, read(&[rate])?);
        history.push(HistoricalContinuation {
            id: release,
            production: actual_claim(p, family.production_kind(), shares)?,
            sold: actual_claim(s, family.sold_kind(), shares)?,
            aisc: actual_claim(r, metric.rate_kind(family)?, shares)?,
        });
        source_claims.extend([p.clone(), s.clone(), r.clone()]);
    }
    Ok(HistorySourceWindow {
        id: format!("{}..{}", quarter(start)?, quarter(start + count - 1)?),
        source_claims,
        quarters: history,
    })
}

/// Forms all contiguous prior-year windows of the required duration from verified source Claims.
/// A later comparative cannot fill a missing original release. Every omitted window names its reason.
pub fn compare(inputs: &CompletionInputs, cells: &[KeyedCell]) -> Result<HistoricalEnvelope> {
    compare_with_shares(inputs, cells, &OperatingShares::new())
}

pub(super) fn compare_with_shares(
    inputs: &CompletionInputs,
    cells: &[KeyedCell],
    shares: &OperatingShares,
) -> Result<HistoricalEnvelope> {
    // Validate the current assumptions even when the inventory contains no historical quarter.
    let empty = quarters::compare_quarters(inputs, &[])?;
    let subject = &inputs.production_guidance.value.subject;
    let year = inputs.production_guidance.value.period.year;
    let count = u32::from(13 - inputs.remaining_sold.value.period.first_month) / 3;
    let periods: BTreeSet<_> = cells
        .iter()
        .filter_map(|c| {
            let period = &c.key.valid_period;
            let crate::key::PeriodKind::Quarter(q @ 1..=4) = period.kind else {
                return None;
            };
            (c.key.subject == *subject && period.year < year && c.key.scope == Scope::Site)
                .then_some(u32::from(period.year) * 4 + u32::from(q - 1))
        })
        .collect();
    let mut out = HistoricalEnvelope {
        comparison: empty,
        sources: Vec::new(),
        exclusions: Vec::new(),
    };
    let (Some(first), Some(last)) = (periods.first().copied(), periods.last().copied()) else {
        out.exclusions.push(HistoryExclusion { id: "historical-quarter-inventory".into(), code: "FMINE-REF-201".into(), reason: "No prior-year site quarters are available for an original-vintage historical window".into() });
        return Ok(out);
    };
    if count == 0 || last + 1 < first + count {
        out.exclusions.push(HistoryExclusion {
            id: "historical-quarter-inventory".into(),
            code: "FMINE-REF-201".into(),
            reason:
                "Available prior-year site quarters do not span the required remaining duration"
                    .into(),
        });
        return Ok(out);
    }
    let mut histories = Vec::new();
    for start in first..=last + 1 - count {
        let id = format!("{}..{}", quarter(start)?, quarter(start + count - 1)?);
        let candidate = window(inputs, cells, shares, start, count).and_then(|source| {
            let history = quarters::QuarterlyHistory {
                id: id.clone(),
                quarters: source.quarters.clone(),
            };
            quarters::aggregate_quarters(inputs, &history)?;
            Ok((source, history))
        });
        match candidate {
            Ok((source, history)) => {
                out.sources.push(source);
                histories.push(history);
            }
            Err(e) => out.exclusions.push(HistoryExclusion {
                id,
                code: e.code.into(),
                reason: e.what,
            }),
        }
    }
    out.comparison = quarters::compare_quarters(inputs, &histories)?;
    if out.comparison.verdict != HistoryVerdict::WithinEnvelope
        && out.exclusions.iter().any(|e| e.code == "FMINE-REF-207")
    {
        out.comparison.verdict = HistoryVerdict::Indeterminate;
    }
    Ok(out)
}

pub(super) fn tier(report: &quarters::QuarterlyHistoryReport) -> &'static str {
    match report.tier {
        kernel::EnvelopeTier::T1 => "T1",
        kernel::EnvelopeTier::T3 => "T3",
    }
}

pub(super) fn verdict(report: &quarters::QuarterlyHistoryReport) -> &'static str {
    match (report.tier, report.verdict) {
        (kernel::EnvelopeTier::T3, _) => "necessary_arithmetic_condition_only",
        (_, HistoryVerdict::WithinEnvelope) => "within_supplied_history_under_sales_scenario",
        (_, HistoryVerdict::ExceedsEnvelope) => "outside_supplied_history_under_sales_scenario",
        (_, HistoryVerdict::Indeterminate) => "indeterminate",
    }
}

fn rational(value: Rat) -> String {
    js(&format!("{}/{}", value.num(), value.den()))
}

fn interval(value: Interval) -> String {
    format!(
        "{{\"lo\":{},\"hi\":{},\"closed\":true}}",
        rational(value.lo),
        rational(value.hi)
    )
}

fn period(p: Period) -> String {
    format!(
        "{{\"year\":{},\"first_month\":{},\"last_month\":{}}}",
        p.year, p.first_month, p.last_month
    )
}

fn units(family: GuidanceFamily) -> (&'static str, &'static str, &'static str) {
    match family {
        GuidanceFamily::Gold => ("koz", "koz", "usd_per_oz"),
        GuidanceFamily::Copper => ("kt", "million_lb", "usd_per_lb"),
    }
}

fn witness(c: &Claim<quarters::QuarterlyWitness>, metric: CostMetric) -> String {
    let p = &c.value.completion;
    let cost = cost_key(metric);
    let (production, sold, rate) = units(p.family);
    let qs = c.value.quarters.iter().map(|q| format!("{{\"source_period\":{},\"replay_period\":{},\"production_{production}\":{},\"sold_{sold}\":{},\"{cost}_{rate}\":{},\"spend_usd_m\":{}}}", period(q.source_period), period(q.replay_period), rational(q.production), rational(q.sold), rational(q.aisc), rational(q.spend_usd_m))).collect::<Vec<_>>().join(",");
    format!(
        "{{{},\"independently_checked\":true,\"completion\":{{\"ytd_production_{production}\":{},\"remaining_production_{production}\":{},\"ytd_sold_{sold}\":{},\"remaining_sold_{sold}\":{},\"ytd_{cost}_{rate}\":{},\"remaining_{cost}_{rate}\":{},\"annual_production_{production}\":{},\"annual_{cost}_{rate}\":{},\"remaining_spend_usd_m\":{}}},\"quarters\":[{}]}}",
        claim_fields(c),
        rational(p.ytd_production),
        rational(p.remaining_production),
        rational(p.ytd_sold),
        rational(p.remaining_sold),
        rational(p.ytd_aisc),
        rational(p.remaining_aisc),
        rational(p.annual_production),
        rational(p.annual_aisc),
        rational(p.remaining_spend_usd_m),
        qs
    )
}

fn certificate(c: &quarters::CheckedCertificate) -> String {
    let proof = match &c.certificate {
        Certificate::Farkas { multipliers } => format!(
            "\"kind\":\"farkas\",\"multipliers\":[{}]",
            multipliers
                .iter()
                .map(|(id, n)| format!(
                    "{{\"identity\":{},\"multiplier\":{}}}",
                    js(id),
                    rational(*n)
                ))
                .collect::<Vec<_>>()
                .join(",")
        ),
        Certificate::Residual { identity, residual } => format!(
            "\"kind\":\"residual\",\"identity\":{},\"residual\":{}",
            js(identity),
            rational(*residual)
        ),
    };
    format!(
        "{{\"component\":{},\"digest\":{},\"independently_checked\":true,{proof}}}",
        js(&c.component),
        js(&c.digest)
    )
}

pub(super) fn to_json(e: &HistoricalEnvelope, metric: CostMetric) -> String {
    let cost = cost_key(metric);
    let checks = e.comparison.checks.iter().map(|c| {
        let t = &c.totals.value;
        let (production, sold, rate) = units(t.family);
        format!("{{\"id\":{},\"same_season\":{},\"totals\":{{{},\"marginal_projections_only\":true,\"first_period\":{},\"last_period\":{},\"production_{production}\":{},\"sold_{sold}\":{},\"{cost}_{rate}\":{},\"{cost}_spend_usd_m\":{}}},\"production_possible\":{},\"cost_possible\":{},\"witness\":{},\"certificates\":[{}],\"indeterminate\":[{}]}}", js(&c.id), c.same_season, claim_fields(&c.totals), period(t.first_period), period(t.last_period), interval(t.production), interval(t.sold), interval(t.aisc), interval(t.aisc_spend_usd_m), c.production_possible.map_or("null".into(), |v| v.to_string()), c.cost_possible.map_or("null".into(), |v| v.to_string()), c.witness.as_ref().map_or("null".into(), |w| witness(w, metric)), c.certificates.iter().map(certificate).collect::<Vec<_>>().join(","), c.indeterminate.iter().map(|s| js(s)).collect::<Vec<_>>().join(","))
    }).collect::<Vec<_>>().join(",");
    let sources = e
        .sources
        .iter()
        .map(|s| {
            format!(
                "{{\"id\":{},\"source_claims\":[{}],\"quarters\":[{}]}}",
                js(&s.id),
                s.source_claims
                    .iter()
                    .map(KeyedCell::to_json)
                    .collect::<Vec<_>>()
                    .join(","),
                s.quarters
                    .iter()
                    .map(|q| format!(
                        "{{\"id\":{},\"production\":{},\"sold\":{},\"{cost}\":{}}}",
                        js(&q.id),
                        quantity_json(&q.production),
                        quantity_json(&q.sold),
                        quantity_json(&q.aisc)
                    ))
                    .collect::<Vec<_>>()
                    .join(",")
            )
        })
        .collect::<Vec<_>>()
        .join(",");
    let exclusions = e
        .exclusions
        .iter()
        .map(|x| {
            format!(
                "{{\"id\":{},\"code\":{},\"reason\":{}}}",
                js(&x.id),
                js(&x.code),
                js(&x.reason)
            )
        })
        .collect::<Vec<_>>()
        .join(",");
    format!(
        "{{\"population\":\"All complete, usable contiguous original-vintage quarter windows preceding the guidance year, with the same duration as the remaining period; cross-year windows included.\",\"condition\":\"Replay each window jointly under the separately declared remaining-sales interval. Any exclusion applies only to these supplied windows under that assumption, never to mine capacity.\",\"seasonality\":\"same_season is calendar context only; it does not select or predict a continuation\",\"tier\":{},\"verdict\":{},\"checks\":[{checks}],\"sources\":[{sources}],\"exclusions\":[{exclusions}]}}",
        js(tier(&e.comparison)),
        js(verdict(&e.comparison))
    )
}
