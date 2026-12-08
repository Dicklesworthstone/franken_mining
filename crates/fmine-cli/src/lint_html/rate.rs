//! Conditional quarterly and cumulative gold/copper cost rates from matched rates and sales.
//! One-filing and quarter-matched release policies retain the evidence behind every candidate.

use super::*;
use fmine_metrics::public_derivation::CostRateUnit;
use fmine_metrics::public_derivation::quarter_rate::{self, PeriodSources, PrintedPeriod};
use fmine_public::key::SeriesOwnershipBasis;

fn family(cell: &KeyedCell) -> Option<&'static str> {
    match (cell.key.line.label.as_str(), cell.key.unit.as_str()) {
        ("html:aisc_usd_per_oz_sold", "usd_per_oz") => Some("aisc_per_oz"),
        ("html:tcc_by_product_usd_per_oz_sold", "usd_per_oz") => Some("tcc_by_product_per_oz"),
        ("html:tcc_co_product_usd_per_oz_sold", "usd_per_oz") => Some("tcc_co_product_per_oz"),
        ("html:cos_usd_per_oz_sold", "usd_per_oz") => Some("cos_per_oz"),
        ("html:aisc_usd_per_lb_sold", "usd_per_lb") => Some("aisc_per_lb"),
        ("html:c1_usd_per_lb_sold", "usd_per_lb") => Some("c1_per_lb"),
        ("html:cos_usd_per_lb_sold", "usd_per_lb") => Some("cos_per_lb"),
        _ => None,
    }
}

fn printed(source: &HtmlClaim, rate: bool) -> Result<Printed, Refusal> {
    let cell = &source.cell;
    let company = source.attributable_company()?.is_some();
    let invalid = || {
        Refusal::new(
            RefusalCode::SourceCellUnusable208,
            format!(
                "cost-rate arithmetic requires an unflagged exact source at {}",
                cell.locator
            ),
        )
    };
    cell.claim.check_id()?;
    let PublicValue::Number {
        stored,
        displayed: Ok(displayed),
        under_status: None,
    } = &cell.claim.value
    else {
        return Err(invalid());
    };
    let number = source.exact_number.as_ref().ok_or_else(invalid)?;
    let additivity = if rate {
        AdditivityClass::IntensiveWeighted
    } else {
        AdditivityClass::ExtensiveAdditive
    };
    if stored != &number.raw
        || displayed != &number.raw
        || number.percent
        || cell.claim.metric_key != cell.key.line.label
        || cell.claim.value_tag() != canonical_value_tag(&cell.key, &cell.claim.value)
        || !(cell.key.scope == Scope::Site || company)
        || cell.printed_basis != cell.key.ownership_basis
        || (cell.key.ownership_basis == OwnershipBasis::Unprinted && !company)
        || cell.claim.additivity != additivity
        || cell.claim.support != SpatialSupport::PeriodAggregate
        || cell.claim.representation != Representation::Deterministic
        || cell.claim.stale
        || cell.claim.calibration_failed
        || !matches!(
            cell.claim.state,
            KnowledgeState::Known | KnowledgeState::Estimated
        )
        || !cell.claim.confidentiality().is_public()
    {
        return Err(invalid());
    }
    Ok(Printed {
        value: decimal(number.value)?,
        step: decimal(number.step)?,
    })
}

fn release_status(source: &HtmlClaim, snapshot: &HtmlClaimsReport) -> &'static str {
    let key = &source.cell.key;
    let end = match key.valid_period.kind {
        PeriodKind::Quarter(1) => "03-31",
        PeriodKind::Quarter(2) => "06-30",
        PeriodKind::Quarter(3) => "09-30",
        PeriodKind::Quarter(4) => "12-31",
        _ => return "direct_period",
    };
    let vintage = &key.reporting_vintage;
    if vintage.release != key.valid_period.code() {
        return "different_release";
    }
    let close = format!("{:04}-{end}", key.valid_period.year);
    match snapshot
        .sources
        .iter()
        .find(|doc| doc.sha256 == vintage.file_sha256 && doc.release == vintage.release)
    {
        Some(doc) if doc.published_at >= close => "eligible",
        Some(_) => "published_before_quarter_end",
        None => "unbound_release",
    }
}

pub(super) fn finding(
    targets: &mut EqualityTargets<'_>,
    finding: &LintFinding,
    snapshot: &HtmlClaimsReport,
    quarterly_releases: bool,
) -> Result<Option<(String, String)>, Refusal> {
    if finding.claim_id.is_some() || finding.source.is_some() || !finding.candidates.is_empty() {
        return Ok(None);
    }
    let Some((prototype, target, family)) = snapshot.claims.iter().find_map(|source| {
        Some((
            source,
            targets.get_html(finding.span, source)?,
            family(&source.cell)?,
        ))
    }) else {
        return Ok(None);
    };
    let Some(unit) = quarter_rate::family_unit(family) else {
        return Ok(None);
    };
    let company = prototype.attributable_company()?.is_some();
    let sales_metric = match unit {
        CostRateUnit::GoldKoz => "html:gold_sales_koz",
        CostRateUnit::CopperMillionPounds => "html:copper_sales_mlb",
    };
    let periods = match target.period.kind {
        PeriodKind::Quarter(2) => vec![PeriodKind::Quarter(1), PeriodKind::H1],
        PeriodKind::Quarter(3) => vec![PeriodKind::H1, PeriodKind::NineMonths],
        PeriodKind::Quarter(4) => vec![PeriodKind::NineMonths, PeriodKind::FullYear],
        PeriodKind::H1 => (1..=2).map(PeriodKind::Quarter).collect(),
        PeriodKind::NineMonths => (1..=3).map(PeriodKind::Quarter).collect(),
        PeriodKind::FullYear => (1..=4).map(PeriodKind::Quarter).collect(),
        _ => return Ok(None),
    };
    let quarterly = matches!(target.period.kind, PeriodKind::Quarter(_));
    let match_releases = quarterly_releases && !quarterly;
    let policy = if match_releases {
        PeriodSources::QuarterMatchedReleases
    } else {
        PeriodSources::OneFiling
    };
    let (rule, assumption, formula, category, support, rate_role, sales_role) = if quarterly {
        (
            quarter_rate::rule(unit),
            quarter_rate::assumption(unit),
            "(current_rate*current_sales-prior_rate*prior_sales)/(current_sales-prior_sales)",
            "html_sales_weighted_quarter_rate",
            "quarterly",
            "cumulative_rate",
            "cumulative_sales",
        )
    } else {
        (
            policy.rule(),
            policy.assumption(),
            "sum(quarter_rate*quarter_sales)/sum(quarter_sales)",
            "html_sales_weighted_period_rate",
            "cumulative",
            "quarter_rate",
            "quarter_sales",
        )
    };
    let assumption = if company {
        format!(
            "{assumption} The source identifies an attributable company perimeter; no single ownership fraction or inter-filing perimeter continuity is inferred."
        )
    } else {
        assumption.into()
    };
    let is_rate = |source: &HtmlClaim| {
        source.cell.key.line.label == prototype.cell.key.line.label
            && source.cell.key.unit == unit.rate_unit()
    };
    let mut sources: Vec<_> = snapshot
        .claims
        .iter()
        .filter(|source| {
            let cell = &source.cell;
            cell.key.issuer == prototype.cell.key.issuer
                && cell.key.subject == prototype.cell.key.subject
                && cell.key.valid_period.year == target.period.year
                && ((is_rate(source)
                    && (periods.contains(&cell.key.valid_period.kind)
                        || cell.key.valid_period == target.period))
                    || (cell.key.line.label == sales_metric
                        && cell.key.unit == unit.denominator_unit()
                        && periods.contains(&cell.key.valid_period.kind)))
        })
        .collect();
    sources.sort_by_key(|source| {
        (
            source.cell.key.valid_period,
            !is_rate(source),
            source.cell.claim.claim_id,
        )
    });
    let mut status = "not_available";
    let mut reason = if quarterly {
        "both cumulative periods require their own rate and matching sold-metal quantity"
    } else if match_releases {
        "each quarter needs a rate and sales from the same quarter-matched registered release published on or after quarter end"
    } else {
        "each constituent quarter requires its own rate and matching sold-metal quantity"
    }
    .to_string();
    let mut derived = None;
    let mut draft_interval = None;
    let mut refusal = None;
    let evaluate = (|| -> Result<(), Refusal> {
        let draft = Printed {
            value: decimal(target.value)?,
            step: decimal(target.step)?,
        }
        .interval()
        .map_err(|why| Refusal::new(RefusalCode::NumericalCertificateFailed207, why))?;
        draft_interval = Some(draft);
        if sources
            .iter()
            .any(|source| source.cell.key.valid_period == target.period)
        {
            status = "direct_assertion_available";
            reason =
                "inspect or cite the directly reported rate; arithmetic does not replace it".into();
            return Ok(());
        }
        if company && match_releases {
            return Err(Refusal::new(
                RefusalCode::BasisMismatch105,
                "company cost-rate arithmetic requires one filing; quarter-matched releases do not establish company perimeter continuity",
            ));
        }
        let mut slots = Vec::new();
        for period in periods {
            for rate in [true, false] {
                slots.push(
                    sources
                        .iter()
                        .copied()
                        .filter(|source| {
                            source.cell.key.valid_period.kind == period
                                && is_rate(source) == rate
                                && (!match_releases
                                    || release_status(source, snapshot) == "eligible")
                        })
                        .collect::<Vec<_>>(),
                );
            }
        }
        if slots.iter().any(|slot| slot.len() > 1) {
            status = "ambiguous";
            reason = "competing admitted rate or sales assertions remain visible; no vintage is selected by amount".into();
            return Ok(());
        }
        if slots.iter().any(Vec::is_empty) {
            return Ok(());
        }
        let key = &slots[0][0].cell.key;
        for source in slots.iter().map(|slot| slot[0]) {
            let basis_matches = if match_releases {
                SeriesOwnershipBasis::from(source.cell.key.ownership_basis)
                    == SeriesOwnershipBasis::from(prototype.cell.key.ownership_basis)
            } else {
                source.cell.key.ownership_basis == prototype.cell.key.ownership_basis
            };
            if !basis_matches
                || source.cell.key.scope != prototype.cell.key.scope
                || (!match_releases && source.cell.key.reporting_vintage != key.reporting_vintage)
                || source.cell.key.line.occurrence != key.line.occurrence
            {
                return Err(Refusal::new(
                    RefusalCode::BasisMismatch105,
                    "cost-rate operands must share the selected filing basis, subject perimeter and printed ownership basis",
                ));
            }
        }
        let inputs = slots
            .as_chunks::<2>()
            .0
            .iter()
            .map(|pair| {
                let (rate, sales) = (pair[0][0], pair[1][0]);
                if rate.cell.key.reporting_vintage != sales.cell.key.reporting_vintage {
                    return Err(Refusal::new(
                        RefusalCode::BasisMismatch105,
                        "each quarter's rate and sales must share the same registered filing",
                    ));
                }
                Ok(quarter_rate::SourcePeriod {
                    period: calendar(rate.cell.key.valid_period),
                    rate: &rate.cell.claim,
                    sales: &sales.cell.claim,
                    printed: PrintedPeriod {
                        rate: printed(rate, true)?,
                        sales: printed(sales, false)?,
                    },
                })
            })
            .collect::<Result<Vec<_>, Refusal>>()?;
        let target = calendar(target.period);
        let output = if quarterly {
            let (prior, current) = (&inputs[0], &inputs[1]);
            quarter_rate::derive(
                family,
                target,
                [prior.rate, prior.sales, current.rate, current.sales],
                prior.printed,
                current.printed,
            )?
        } else {
            quarter_rate::derive_period_from(family, target, &inputs, policy)?
        };
        status = compare(draft, output.value)?;
        reason = match status {
            "derived" => "under the stated sales-weighted identity, the exact source enclosure fits the draft precision",
            "contradicted" => "under the stated sales-weighted identity, the exact source enclosure is disjoint from the draft",
            _ => "source rounding uncertainty exceeds the draft precision under the stated sales-weighted identity",
        }.into();
        derived = Some(output);
        Ok(())
    })();
    if let Err(error) = evaluate {
        status = "refused";
        reason = error.what.clone();
        refusal = Some(error);
    }
    let evidence = sources
        .iter()
        .map(|source| {
            let selection = if match_releases {
                format!(
                    ",\"quarter_release_status\":{}",
                    js(release_status(source, snapshot))
                )
            } else {
                String::new()
            };
            Ok(format!(
                "{{\"role\":{}{selection},\"claim\":{},\"publication\":{}}}",
                js(if is_rate(source) {
                    rate_role
                } else {
                    sales_role
                }),
                canonical_claim_json(&source.cell.claim, "html_source", source.cell.to_json())?,
                source_date(&source.cell, snapshot)?,
            ))
        })
        .collect::<Result<Vec<_>, Refusal>>()?
        .join(",");
    let ownership = if company {
        "attributable_company".into()
    } else {
        match prototype.cell.key.ownership_basis {
            OwnershipBasis::Consolidated100 => "100%".into(),
            OwnershipBasis::Attributable { num, den, .. } => format!("attributable:{num}/{den}"),
            OwnershipBasis::Unprinted => "unprinted".into(),
        }
    };
    let company_scope = if company {
        ",\"scope\":\"company\",\"ownership_fraction\":null"
    } else {
        ""
    };
    let credit_basis = match family {
        "tcc_by_product_per_oz" => ",\"credit_basis\":\"by_product\"",
        "tcc_co_product_per_oz" => ",\"credit_basis\":\"co_product\"",
        _ => "",
    };
    let value_json = |interval| {
        format!(
            "{{\"issuer\":{},\"subject\":{},\"metric\":{}{credit_basis},\"unit\":{},\"ownership\":{}{company_scope},\"period\":{},\"interval\":{}}}",
            js(&prototype.cell.key.issuer),
            js(&prototype.cell.key.subject),
            js(family),
            js(unit.rate_unit()),
            js(&ownership),
            js(&target.period.code()),
            interval_json(interval),
        )
    };
    let derived_json = derived
        .as_ref()
        .map(|claim| canonical_claim_json(claim, category, value_json(claim.value)))
        .transpose()?
        .unwrap_or_else(|| "null".into());
    let refusal_json = refusal.as_ref().map_or_else(
        || "null".into(),
        |r| {
            format!(
                "{{\"code\":{},\"what\":{},\"fix\":{}}}",
                js(r.code),
                js(&r.what),
                js(r.fix),
            )
        },
    );
    let json = format!(
        "{{\"span\":{{\"start_byte\":{},\"end_byte\":{}}},\"status\":{},\"reason\":{},\"rule\":{},\"formula\":{},\"assumption\":{},\"target_period\":{},\"unit\":{},\"draft_interval\":{},\"source_evidence\":[{evidence}],\"derived_claim\":{derived_json},\"refusal\":{refusal_json}}}",
        finding.span.0,
        finding.span.1,
        js(status),
        js(&reason),
        js(rule),
        js(formula),
        js(&assumption),
        js(&target.period.code()),
        js(unit.rate_unit()),
        draft_interval.map_or_else(|| "null".into(), interval_json),
    );
    let mut markdown = format!(
        "- Bytes {}–{}: **{status}**, sales-weighted {support} {family}, {}. {}\n  - Assumption: {}\n",
        finding.span.0,
        finding.span.1,
        target.period.code(),
        crate::guidance::text(&reason),
        assumption,
    );
    if let Some(claim) = derived {
        let _ = writeln!(
            markdown,
            "  - Derived Claim `{}`: [{}/{}, {}/{}] {}.",
            claim.claim_id,
            claim.value.lo.num(),
            claim.value.lo.den(),
            claim.value.hi.num(),
            claim.value.hi.den(),
            unit.display_unit()
        );
    }
    for source in sources {
        let selection = if match_releases {
            format!(
                "; registered release {}; {}",
                source.cell.key.reporting_vintage.release,
                release_status(source, snapshot)
            )
        } else {
            String::new()
        };
        let _ = writeln!(
            markdown,
            "  - Source Claim `{}`: {}; SHA-256 `{}`{selection}.",
            source.cell.claim.claim_id,
            crate::guidance::text(&source.cell.locator),
            source.cell.key.reporting_vintage.file_sha256
        );
    }
    Ok(Some((json, markdown)))
}
