//! DESIGN (BD-064, BD-333): selected, source-bound public AISC and TCC bridges over equal-length periods.

use std::fmt::Write as _;
use std::path::Path;

use fmine_evidence::{Refusal, RefusalCode};
use fmine_metrics::lmdi::WATERFALL_NO_CLAIM;
use fmine_public::key::{Period, PeriodKind, parse_period_code};
use fmine_public::sources::{SourceKind, is_issuer_name, load_issuer_profile};
use fmine_public::waterfall::{
    BarPoint, WaterfallMetric, WaterfallReport, pair_sites_between_for_metric,
};
use fmine_public::{Lane, assess, load_registered_sources};

use crate::guidance::{number, text};
use crate::{Envelope, NextAction, json_string as js};

/// Source-bound copper cost changes over two complete declared worksheets.
pub mod worksheets;

pub const USAGE: &str = "metrics waterfall --issuer <issuer> --from <period> --to <period> [--site <subject>] [--metric aisc|tcc]; periods: YYYYQn, YYYYH1, YYYY9M, YYYYFY";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Command {
    pub issuer: String,
    pub from: Period,
    pub to: Period,
    pub site: Option<String>,
    pub metric: WaterfallMetric,
}

fn period(value: &str) -> Result<Period, String> {
    parse_period_code(value)
        .filter(|p| p.year > 0)
        .filter(|p| p.code() == value)
        .ok_or_else(|| {
            format!("metrics waterfall requires YYYYQ1..YYYYQ4, YYYYH1, YYYY9M or YYYYFY: {value}")
        })
}

/// Common workspace and output options have already been removed by the main router.
pub fn parse(args: &[String]) -> Result<Command, String> {
    if args.first().map(String::as_str) != Some("metrics")
        || args.get(1).map(String::as_str) != Some("waterfall")
    {
        return Err(USAGE.into());
    }
    let (mut issuer, mut from, mut to, mut site, mut metric) = (None, None, None, None, None);
    let mut i = 2;
    while i < args.len() {
        let flag = args[i].as_str();
        let slot = match flag {
            "--issuer" => &mut issuer,
            "--from" => &mut from,
            "--to" => &mut to,
            "--site" => &mut site,
            "--metric" => &mut metric,
            _ => return Err(format!("metrics waterfall: unknown option {flag}; {USAGE}")),
        };
        let value = args
            .get(i + 1)
            .filter(|s| !s.trim().is_empty() && !s.starts_with("--"))
            .ok_or_else(|| format!("metrics waterfall: missing value for {flag}"))?;
        if value.trim() != value || value.chars().any(char::is_control) {
            return Err(format!("metrics waterfall: invalid value for {flag}"));
        }
        if slot.replace(value.clone()).is_some() {
            return Err(format!("metrics waterfall: duplicate {flag}"));
        }
        i += 2;
    }
    let issuer = issuer.ok_or("metrics waterfall requires --issuer")?;
    if !is_issuer_name(&issuer) {
        return Err("metrics waterfall requires a registered issuer name".into());
    }
    let from = period(&from.ok_or("metrics waterfall requires --from")?)?;
    let to = period(&to.ok_or("metrics waterfall requires --to")?)?;
    let (start0, end0) = from.months();
    let (start1, end1) = to.months();
    if end0 >= start1 || end0.1 - start0.1 != end1.1 - start1.1 {
        return Err(
            "metrics waterfall requires increasing, nonoverlapping periods of equal length".into(),
        );
    }
    let metric = match metric.as_deref() {
        None | Some("aisc") => WaterfallMetric::Aisc,
        Some("tcc") => WaterfallMetric::TotalCashCost,
        Some(_) => return Err("metrics waterfall --metric must be aisc or tcc".into()),
    };
    Ok(Command {
        issuer,
        from,
        to,
        site,
        metric,
    })
}

fn markdown(command: &Command, report: &WaterfallReport) -> String {
    let quarterly = matches!(command.from.kind, PeriodKind::Quarter(_));
    let heading = if quarterly { "Quarterly" } else { "Period" };
    let scope = if quarterly {
        "Only each selected quarter's original registered release supplies its bridge inputs. Earlier original Mine Stats releases from each selected year support the existing cumulative identity checks. Later comparative columns never fill a missing original."
    } else {
        "Only each selected period's original registered release supplies its bridge inputs: H1 in Q2, 9M in Q3, and FY in Q4. Earlier original Mine Stats releases support cumulative identities and confirm ownership throughout the physical period. Later comparative columns never fill a missing original."
    };
    let mut out = format!(
        "# {heading} {} cost bridge\n\n{}: {} to {}.\n\n{scope} Amounts below are USD per sold gold ounce. Rounding enclosures are not confidence intervals.\n\nDigest: {}.\n\n",
        command.metric.display_name(),
        text(&command.issuer),
        command.from.code(),
        command.to.code(),
        report.digest()
    );
    for pair in &report.pairs {
        let _ = writeln!(out, "## {}\n", text(&pair.subject));
        if !pair.aggregate_perimeters.is_empty() {
            out.push_str("Declared aggregate accounting bridge. Each member keeps its own printed ownership share; no aggregate grade, recovery or single ownership percentage is inferred. Membership does not establish complete issuer consolidation.\n\n| Period | Region or subtotal | Member | Stated share |\n|---|---|---|---|\n");
            for perimeter in &pair.aggregate_perimeters {
                for member in &perimeter.members {
                    let _ = writeln!(
                        out,
                        "| {} | {} | {} | {} |",
                        perimeter.period.code(),
                        text(&member.region),
                        text(&member.subject),
                        number(member.share)
                    );
                }
            }
            out.push('\n');
        }
        match &pair.outcome {
            Err(refusal) => {
                let _ = writeln!(
                    out,
                    "Refused — {}: {}\n\nRequired evidence: {}\n",
                    refusal.code,
                    text(&refusal.what),
                    text(refusal.fix)
                );
            }
            Ok(bridge) => {
                let gap = bridge.gap();
                let _ = writeln!(
                    out,
                    "Method: {}. Recomputed rate: {} to {}; change {}. Printed rate: {} to {}. The change in the printed-rate gap is {} and is kept separate from the bars.\n\n| Component | Change USD/oz | Rounding enclosure USD/oz | Sign |\n|---|---:|---|---|",
                    pair.kind(),
                    number(gap.aisc_0),
                    number(gap.aisc_1),
                    number(gap.total_delta),
                    number(gap.printed_aisc_0),
                    number(gap.printed_aisc_1),
                    number(gap.printed_rate_gap)
                );
                for bar in bridge.bars() {
                    let point = match bar.point {
                        BarPoint::Exact(value) => number(value),
                        BarPoint::Approx(value) => format!("approximately {}", value.value()),
                    };
                    let _ = writeln!(
                        out,
                        "| {} | {} | {} to {} | {} |",
                        text(&bar.id),
                        point,
                        bar.enclosure[0].value(),
                        bar.enclosure[1].value(),
                        if bar.sign_not_determined {
                            "not determined"
                        } else {
                            "determined"
                        }
                    );
                }
                out.push('\n');
            }
        }
        for cell in &pair.inputs {
            let _ = writeln!(
                out,
                "- Source Claim {}: {}; SHA-256 {}.",
                cell.claim.claim_id,
                text(&cell.locator),
                cell.key.reporting_vintage.file_sha256
            );
        }
        for (locator, digest) in &pair.context {
            let _ = writeln!(
                out,
                "- Source context: {}; SHA-256 {}.",
                text(locator),
                digest
            );
        }
        out.push('\n');
    }
    let _ = writeln!(out, "{WATERFALL_NO_CLAIM}");
    out
}

pub fn execute(command: &Command, root: &Path) -> Envelope {
    let run = || -> Result<Envelope, Refusal> {
        if [command.from, command.to]
            .iter()
            .any(|selected| period(&selected.code()).ok() != Some(*selected))
        {
            return Err(Refusal::new(
                RefusalCode::BasisMismatch105,
                "waterfall command contains an invalid calendar period",
            ));
        }
        let mut profile = load_issuer_profile(root, &command.issuer)?;
        let from = command.from.code();
        let to = command.to.code();
        let release = |period: Period| Period {
            year: period.year,
            kind: PeriodKind::Quarter(period.months().1.1 / 3),
        };
        let releases = [release(command.from), release(command.to)];
        // Retain preceding originals needed to check each selected release's cumulative identities.
        // Later comparative columns cannot supply those originals or either bridge endpoint.
        profile.sources.retain(|source| {
            source.quarter == releases[0].code()
                || source.quarter == releases[1].code()
                || (source.kind == SourceKind::MineStats
                    && parse_period_code(&source.quarter).is_some_and(|period| {
                        releases
                            .into_iter()
                            .any(|endpoint| period.year == endpoint.year && period <= endpoint)
                    }))
        });
        let sources = load_registered_sources(&profile, root)?;
        let lane = if profile.issuer == fmine_public::synthetic::SYNTHETIC_ISSUER {
            Lane::Synthetic
        } else {
            Lane::Public
        };
        let snapshot = assess(&profile, lane, sources);
        let mut report = pair_sites_between_for_metric(
            &profile,
            &snapshot.sources,
            &snapshot.mine_stats,
            &snapshot.public_claims,
            &snapshot.instances,
            &snapshot.mine_ledger,
            (command.from, command.to),
            command.metric,
        )?;
        if let Some(site) = &command.site {
            report.pairs.retain(|pair| &pair.subject == site);
            if report.pairs.is_empty() {
                return Err(Refusal::new(
                    RefusalCode::NoClaimInDomain201,
                    format!("no original source assertions for {site} at {from} or {to}"),
                ));
            }
        }
        let (schema, metric_field) = match command.metric {
            WaterfallMetric::Aisc => ("fmine.selected-waterfall.v1", String::new()),
            WaterfallMetric::TotalCashCost => (
                "fmine.selected-waterfall.v2",
                format!("\"metric\":{},", js(command.metric.as_str())),
            ),
        };
        let payload = format!(
            "{{\"schema\":{},{metric_field}\"issuer\":{},\"lane\":{},\"from\":{},\"to\":{},\"site\":{},\"waterfall_digest\":{},\"waterfall\":{}}}",
            js(schema),
            js(&command.issuer),
            js(if lane == Lane::Synthetic {
                "synthetic"
            } else {
                "public"
            }),
            js(&from),
            js(&to),
            command.site.as_deref().map_or_else(|| "null".into(), js),
            js(&report.digest().to_string()),
            report.to_json()
        );
        let mut envelope = Envelope::ok("metrics waterfall", payload, vec![]);
        envelope.no_claim = Some(WATERFALL_NO_CLAIM);
        envelope.rendered_markdown = Some(markdown(command, &report));
        Ok(envelope)
    };
    run().unwrap_or_else(|refusal| {
        Envelope::refused(
            "metrics waterfall",
            refusal,
            vec![NextAction::new(
                "fmine doctor",
                "inspect the registered original workbook sources",
            )],
        )
    })
}

include!("../../xtask/testdata/cli_waterfall_unit_tests.rs");
