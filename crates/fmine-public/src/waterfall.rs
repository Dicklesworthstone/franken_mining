//! DESIGN (BD-064, BD-333.S2): cited, descriptive gold-site AISC or TCC bridges between selected periods,
//! or between the same quarter in adjacent years for the automatic assurance population.
//! A release supplies only periods ending in its own quarter. Later comparatives and aggregate scope never
//! supply a missing site input. Explicit selections also support declared aggregate accounting bridges.
//! Arithmetic closure does not identify a cause.

use std::collections::{BTreeMap, BTreeSet};

use fmine_claim::{AdditivityClass, Representation, SpatialSupport};
use fmine_core::{Encoder, blake3_hash, hash::Digest32};
use fmine_evidence::{EvidenceClass, KnowledgeState, Refusal, RefusalCode};
use fmine_io::xlsx::{CellValue, Sheet, col_index_to_letters, parse_a1_ref};
use fmine_metrics::lmdi::{
    Bar, BasisTag, Factor, PrintedQty, WATERFALL_NO_CLAIM, WATERFALL_RULES_VERSION,
    WaterfallPeriod, decompose_aisc_waterfall,
};
pub use fmine_metrics::lmdi::{BarPoint, Bridge};
use fmine_numerics::exact_feas::Rat;

use crate::aisc::{self, AiscClaimIndex, AiscTable, IdentityInstance};
use crate::key::{self, KeyedCell, OwnershipBasis, Period, PeriodKind, PublicValue, Scope};
use crate::mine_ledger::{MineLedger, rat_text};
use crate::mine_stats::{MineStatsRead, MineStatsValue, View};
use crate::sources::{IssuerProfile, SourceKind};
use crate::{LoadedSource, js};

/// DESIGN: the selected numerator keeps its own printed total, rate and component population.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum WaterfallMetric {
    #[default]
    Aisc,
    TotalCashCost,
}

impl WaterfallMetric {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Aisc => "aisc",
            Self::TotalCashCost => "tcc",
        }
    }

    #[must_use]
    pub const fn display_name(self) -> &'static str {
        match self {
            Self::Aisc => "AISC",
            Self::TotalCashCost => "TCC",
        }
    }

    #[must_use]
    pub const fn rules_version(self) -> &'static str {
        match self {
            Self::Aisc => WATERFALL_RULES_VERSION,
            Self::TotalCashCost => "m0-tcc-waterfall/1",
        }
    }
}

/// One declared member of an aggregate's reporting perimeter.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AggregateMember {
    pub region: String,
    pub subject: String,
    /// The member's own stated share, never a fabricated aggregate percentage.
    pub share: Rat,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AggregatePerimeter {
    pub period: Period,
    pub members: Vec<AggregateMember>,
}

/// A classified candidate, including inputs retained when a later validation refuses the bridge.
#[derive(Debug, Clone)]
pub struct PairOutcome {
    pub subject: String,
    pub from: Period,
    pub to: Period,
    pub scope: &'static str,
    pub inputs: Vec<KeyedCell>,
    /// Live title, denominator and ownership-label citations, including their source digests.
    pub context: Vec<(String, String)>,
    /// Empty for the unchanged site and automatic-assurance paths.
    pub aggregate_perimeters: Vec<AggregatePerimeter>,
    pub outcome: Result<Bridge, Refusal>,
}

impl PairOutcome {
    #[must_use]
    pub fn kind(&self) -> &'static str {
        match self.outcome {
            Ok(Bridge::Lmdi { .. }) => "lmdi",
            Ok(Bridge::AdditiveFallback { .. }) => "additive_fallback",
            Err(_) => "refused",
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct WaterfallReport {
    pub metric: WaterfallMetric,
    pub pairs: Vec<PairOutcome>,
}

impl WaterfallReport {
    /// The frame binds exact reconciliations, all citations/refusals, and the IEEE bits of approximate bars.
    #[must_use]
    pub fn digest(&self) -> Digest32 {
        let aggregate = self
            .pairs
            .iter()
            .any(|p| !p.aggregate_perimeters.is_empty());
        let mut enc = Encoder::new_frame(
            *b"WFLW",
            if aggregate {
                3
            } else if self.metric == WaterfallMetric::Aisc {
                1
            } else {
                2
            },
        );
        enc.put_str(self.metric.rules_version());
        if aggregate || self.metric != WaterfallMetric::Aisc {
            enc.put_str(self.metric.as_str());
        }
        enc.put_u64(self.pairs.len() as u64);
        for p in &self.pairs {
            for s in [&p.subject, &p.from.code(), &p.to.code(), p.scope] {
                enc.put_str(s);
            }
            enc.put_fixed(&key::claims_digest(&p.inputs).0);
            enc.put_u64(p.context.len() as u64);
            for (at, sha) in &p.context {
                enc.put_str(at);
                enc.put_str(sha);
            }
            if aggregate {
                enc.put_u64(p.aggregate_perimeters.len() as u64);
                for perimeter in &p.aggregate_perimeters {
                    enc.put_str(&perimeter.period.code());
                    encode_members(&mut enc, &perimeter.members);
                }
            }
            enc.put_str(p.kind());
            let bridge = match &p.outcome {
                Err(r) => {
                    enc.put_str(r.code);
                    continue;
                }
                Ok(b) => b,
            };
            let g = bridge.gap();
            for r in [
                g.aisc_0,
                g.aisc_1,
                g.printed_aisc_0,
                g.printed_aisc_1,
                g.total_delta,
                g.printed_rate_gap_0,
                g.printed_rate_gap_1,
                g.printed_rate_gap,
            ] {
                enc.put_str(&rat_text(r));
            }
            encode_strings(&mut enc, &g.inputs);
            enc.put_u64(bridge.bars().len() as u64);
            for b in bridge.bars() {
                enc.put_str(&b.id);
                enc.put_str(b.rule);
                match b.point {
                    BarPoint::Exact(r) => {
                        enc.put_u8(0);
                        enc.put_str(&rat_text(r));
                    }
                    BarPoint::Approx(v) => {
                        enc.put_u8(1);
                        enc.put_u64(v.value().to_bits());
                    }
                }
                for bound in b.enclosure {
                    enc.put_u64(bound.value().to_bits());
                }
                enc.put_u8(u8::from(b.sign_not_determined));
                encode_strings(&mut enc, &b.inputs);
            }
            if let Bridge::Lmdi {
                closure_residual, ..
            } = bridge
            {
                enc.put_u64(closure_residual.value().to_bits());
            }
        }
        blake3_hash(&enc.finish())
    }

    #[must_use]
    pub fn to_json(&self) -> String {
        let mut counts = BTreeMap::<String, usize>::new();
        let mut bars = 0;
        let mut sign_nd = 0;
        for p in &self.pairs {
            *counts.entry(p.kind().to_string()).or_default() += 1;
            *counts.entry(format!("{}_pairs", p.scope)).or_default() += 1;
            if let Ok(b) = &p.outcome {
                bars += b.bars().len();
                sign_nd += b.bars().iter().filter(|b| b.sign_not_determined).count();
            }
        }
        for name in [
            "lmdi",
            "additive_fallback",
            "refused",
            "gold_site_pairs",
            "copper_site_pairs",
            "region_pairs",
            "company_pairs",
        ] {
            counts.entry(name.to_string()).or_default();
        }
        let counts = counts
            .iter()
            .map(|(k, n)| format!("{}:{n}", js(k)))
            .collect::<Vec<_>>()
            .join(",");
        let pairs = self
            .pairs
            .iter()
            .map(|pair| pair_json(pair, self.metric))
            .collect::<Vec<_>>()
            .join(",");
        let (schema, metric, frontier) = match self.metric {
            WaterfallMetric::Aisc => (
                "fmine.waterfall.v1",
                String::new(),
                "reported total cash costs (aggregate) plus signed block-2 AISC adjustments",
            ),
            WaterfallMetric::TotalCashCost => (
                "fmine.waterfall.v2",
                format!("\"metric\":{},", js(self.metric.as_str())),
                "signed block-1 total cash cost components with reported ownership adjustments",
            ),
        };
        format!(
            "{{\"schema\":{},{metric}\"rules_version\":{},\"descriptive_only\":true,\
             \"identifying\":false,\"interpretation\":\"non_identifying\",\"interpretation_note\":{},\
             \"vintage_policy\":\"registered release equals the observed quarter; no later comparative substitution\",\
             \"intervals\":\"conservative displayed-rounding enclosures; not confidence intervals\",\
             \"additive_frontier\":{},\
             \"counts\":{{\"pairs\":{},\"bars\":{bars},\"sign_not_determined\":{sign_nd},{counts}}},\"pairs\":[{pairs}]}}",
            js(schema),
            js(self.metric.rules_version()),
            js(WATERFALL_NO_CLAIM),
            js(frontier),
            self.pairs.len()
        )
    }
}

fn encode_strings(enc: &mut Encoder, values: &[String]) {
    enc.put_u64(values.len() as u64);
    for value in values {
        enc.put_str(value);
    }
}

fn encode_members(enc: &mut Encoder, members: &[AggregateMember]) {
    enc.put_u64(members.len() as u64);
    for member in members {
        enc.put_str(&member.region);
        enc.put_str(&member.subject);
        enc.put_str(&rat_text(member.share));
    }
}

fn strings(values: &[String]) -> String {
    values.iter().map(|s| js(s)).collect::<Vec<_>>().join(",")
}

fn derived(v: Rat, rule: &str, inputs: &[String], metric: WaterfallMetric) -> String {
    format!(
        "{{\"v\":{},\"exact\":{},\"rule\":{},\"rules_version\":{},\"in\":[{}]}}",
        v.to_f64(),
        js(&rat_text(v)),
        js(rule),
        js(metric.rules_version()),
        strings(inputs)
    )
}

fn bar_json(b: &Bar, metric: WaterfallMetric) -> String {
    let exact = match b.point {
        BarPoint::Exact(r) => js(&rat_text(r)),
        BarPoint::Approx(_) => "null".to_string(),
    };
    format!(
        "{{\"id\":{},\"v\":{},\"point_kind\":\"midpoint\",\"exact\":{exact},\"rule\":{},\
         \"rules_version\":{},\"in\":[{}],\"interval\":[{},{}],\"sign_not_determined\":{}}}",
        js(&b.id),
        b.point.as_qty().value(),
        js(b.rule),
        js(metric.rules_version()),
        strings(&b.inputs),
        b.enclosure[0].value(),
        b.enclosure[1].value(),
        b.sign_not_determined
    )
}

fn pair_json(p: &PairOutcome, metric: WaterfallMetric) -> String {
    let perimeters = if p.aggregate_perimeters.is_empty() {
        String::new()
    } else {
        let values = p
            .aggregate_perimeters
            .iter()
            .map(|perimeter| {
                let members = perimeter
                    .members
                    .iter()
                    .map(|member| {
                        format!(
                            "{{\"region\":{},\"subject\":{},\"share\":{}}}",
                            js(&member.region),
                            js(&member.subject),
                            js(&rat_text(member.share))
                        )
                    })
                    .collect::<Vec<_>>()
                    .join(",");
                format!(
                    "{{\"period\":{},\"members\":[{members}]}}",
                    js(&perimeter.period.code())
                )
            })
            .collect::<Vec<_>>()
            .join(",");
        format!("\"aggregate_perimeters\":[{values}],")
    };
    let inputs = p
        .inputs
        .iter()
        .map(KeyedCell::to_json)
        .collect::<Vec<_>>()
        .join(",");
    let context = p
        .context
        .iter()
        .map(|(at, sha)| format!("{{\"at\":{},\"sha256\":{}}}", js(at), js(sha)))
        .collect::<Vec<_>>()
        .join(",");
    let (reason, refusal, detail) = match &p.outcome {
        Err(r) => (
            js(&r.what),
            format!(
                "{{\"code\":{},\"what\":{},\"fix\":{}}}",
                js(r.code),
                js(&r.what),
                js(r.fix)
            ),
            "\"bars\":[],\"printed_rate_gap\":null".to_string(),
        ),
        Ok(bridge) => {
            let reason = match bridge {
                Bridge::AdditiveFallback { reason, .. } => js(reason),
                Bridge::Lmdi { .. } => "null".to_string(),
            };
            let g = bridge.gap();
            let rate_names = match metric {
                WaterfallMetric::Aisc => ["aisc_0", "aisc_1", "printed_aisc_0", "printed_aisc_1"],
                WaterfallMetric::TotalCashCost => {
                    ["tcc_0", "tcc_1", "printed_tcc_0", "printed_tcc_1"]
                }
            };
            let endpoints = [
                (rate_names[0], g.aisc_0),
                (rate_names[1], g.aisc_1),
                (rate_names[2], g.printed_aisc_0),
                (rate_names[3], g.printed_aisc_1),
                ("total_delta", g.total_delta),
                ("printed_rate_gap_0", g.printed_rate_gap_0),
                ("printed_rate_gap_1", g.printed_rate_gap_1),
                ("printed_rate_gap", g.printed_rate_gap),
            ]
            .into_iter()
            .map(|(name, value)| {
                format!(
                    "{}:{}",
                    js(name),
                    derived(value, "waterfall.rate_reconciliation", &g.inputs, metric)
                )
            })
            .collect::<Vec<_>>()
            .join(",");
            let residual = match bridge {
                Bridge::Lmdi {
                    closure_residual, ..
                } => closure_residual.value(),
                Bridge::AdditiveFallback { .. } => 0.0,
            };
            let closure_inputs = bridge
                .bars()
                .iter()
                .flat_map(|b| &b.inputs)
                .chain(&g.inputs)
                .cloned()
                .collect::<BTreeSet<_>>()
                .into_iter()
                .collect::<Vec<_>>();
            let bars = bridge
                .bars()
                .iter()
                .map(|bar| bar_json(bar, metric))
                .collect::<Vec<_>>()
                .join(",");
            (
                reason,
                "null".to_string(),
                format!(
                    "\"bars\":[{bars}],{endpoints},\"closure_residual\":{{\"v\":{residual},\
                 \"rule\":\"waterfall.closure\",\"rules_version\":{},\"in\":[{}]}}",
                    js(metric.rules_version()),
                    strings(&closure_inputs)
                ),
            )
        }
    };
    format!(
        "{{\"subject\":{},\"from\":{},\"to\":{},\"scope\":{},\"kind\":{},\"reason\":{reason},\
        \"refusal\":{refusal},\"inputs\":[{inputs}],\"context\":[{context}],{perimeters}{detail}}}",
        js(&p.subject),
        js(&p.from.code()),
        js(&p.to.code()),
        js(p.scope),
        js(p.kind())
    )
}

struct TableColumn<'a> {
    source: &'a LoadedSource,
    sheet: &'a Sheet,
    period: Period,
    table: AiscTable,
    col: u32,
}

#[derive(Default)]
struct Endpoint<'a> {
    aisc: Vec<TableColumn<'a>>,
    physical: Vec<(&'a LoadedSource, &'a MineStatsValue)>,
}

struct Context<'a> {
    profile: &'a IssuerProfile,
    sources: &'a [LoadedSource],
    claims: &'a AiscClaimIndex,
    reads: &'a [(String, MineStatsRead)],
    aisc_instances: &'a [IdentityInstance],
    mine_ledger: &'a MineLedger,
    metric: WaterfallMetric,
    aggregate_bridges: bool,
}

#[derive(Default)]
struct Inputs {
    cells: BTreeMap<String, KeyedCell>,
    context: BTreeMap<String, String>,
}

fn refuse(reason: impl Into<String>) -> Refusal {
    Refusal::new(RefusalCode::NonIdentifiableAttribution104, reason)
}

fn basis_refusal(reason: impl Into<String>) -> Refusal {
    Refusal::new(RefusalCode::BasisMismatch105, reason)
}

fn sha(source: &LoadedSource) -> String {
    Digest32(source.workbook.sha256).to_hex()
}

fn cited_at(source: &LoadedSource, sheet: &str, cell: &str) -> String {
    format!("{}:{sheet}!{cell}", source.file_name)
}

fn normalized(s: &str) -> String {
    s.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

fn original_release(period: Period) -> String {
    format!("{}Q{}", period.year, period.months().1.1 / 3)
}

/// All candidate site pairs remain visible, including missing first-release reconciliations. Copper and
/// aggregate candidates have separate scope counts; they never inflate the gold-site bridge denominator.
#[must_use]
pub fn pair_sites(
    profile: &IssuerProfile,
    sources: &[LoadedSource],
    reads: &[(String, MineStatsRead)],
    claims: &AiscClaimIndex,
    aisc_instances: &[IdentityInstance],
    mine_ledger: &MineLedger,
) -> WaterfallReport {
    let cx = Context {
        profile,
        sources,
        claims,
        reads,
        aisc_instances,
        mine_ledger,
        metric: WaterfallMetric::Aisc,
        aggregate_bridges: false,
    };
    let endpoints = endpoints(profile, sources, reads, false);
    let mut pairs = Vec::new();
    for ((subject, to), later) in &endpoints {
        let Some(year) = to.year.checked_sub(1) else {
            continue;
        };
        let from = Period {
            year,
            kind: to.kind,
        };
        let Some(earlier) = endpoints.get(&(subject.clone(), from)) else {
            continue;
        };
        pairs.push(pair(&cx, subject, from, *to, earlier, later));
    }
    WaterfallReport {
        metric: WaterfallMetric::Aisc,
        pairs,
    }
}

/// Compare two explicit, nonoverlapping calendar periods of equal length. Every subject appearing at either
/// endpoint stays in the population, including a subject with no original release at the other endpoint.
/// The caller supplies the same verified sources, keyed Claims and identity ledgers as an assurance run,
/// including earlier original releases required by the selected endpoints' cumulative identity checks.
/// This selection does not change the automatic year-on-year assurance population or its certificate.
pub fn pair_sites_between(
    profile: &IssuerProfile,
    sources: &[LoadedSource],
    reads: &[(String, MineStatsRead)],
    claims: &AiscClaimIndex,
    aisc_instances: &[IdentityInstance],
    mine_ledger: &MineLedger,
    periods: (Period, Period),
) -> Result<WaterfallReport, Refusal> {
    pair_sites_between_for_metric(
        profile,
        sources,
        reads,
        claims,
        aisc_instances,
        mine_ledger,
        periods,
        WaterfallMetric::Aisc,
    )
}

/// DESIGN: explicitly select gold AISC or TCC on authenticated original-period sources.
/// TCC uses its own signed numerator components, total and printed per-sold-ounce rate.
/// It retains physical and ownership checks without borrowing unrelated AISC adjustments.
#[allow(
    clippy::too_many_arguments,
    reason = "same authenticated source context plus the explicitly selected metric"
)]
pub fn pair_sites_between_for_metric(
    profile: &IssuerProfile,
    sources: &[LoadedSource],
    reads: &[(String, MineStatsRead)],
    claims: &AiscClaimIndex,
    aisc_instances: &[IdentityInstance],
    mine_ledger: &MineLedger,
    periods: (Period, Period),
    metric: WaterfallMetric,
) -> Result<WaterfallReport, Refusal> {
    let (from, to) = periods;
    if [from, to]
        .iter()
        .any(|p| p.year == 0 || key::parse_period_code(&p.code()) != Some(*p))
    {
        return Err(basis_refusal(
            "explicit waterfall periods must be YYYYQ1..YYYYQ4, YYYYH1, YYYY9M or YYYYFY",
        ));
    }
    let (start0, end0) = from.months();
    let (start1, end1) = to.months();
    if end0 >= start1 || end0.1 - start0.1 != end1.1 - start1.1 {
        return Err(basis_refusal(
            "explicit waterfall periods must be increasing, nonoverlapping and equal in length",
        ));
    }
    let cx = Context {
        profile,
        sources,
        claims,
        reads,
        aisc_instances,
        mine_ledger,
        metric,
        aggregate_bridges: true,
    };
    let endpoints = endpoints(profile, sources, reads, true);
    let subjects: BTreeSet<_> = endpoints
        .keys()
        .filter(|(_, period)| *period == from || *period == to)
        .map(|(subject, _)| subject.as_str())
        .collect();
    if subjects.is_empty() {
        return Err(refuse(format!(
            "no first-published site inputs for the requested periods {} and {}",
            from.code(),
            to.code()
        )));
    }
    let absent = Endpoint::default();
    let pairs = subjects
        .into_iter()
        .map(|subject| {
            let at = |period| {
                endpoints
                    .get(&(subject.to_string(), period))
                    .unwrap_or(&absent)
            };
            pair(&cx, subject, from, to, at(from), at(to))
        })
        .collect();
    Ok(WaterfallReport { metric, pairs })
}

fn endpoints<'a>(
    profile: &IssuerProfile,
    sources: &'a [LoadedSource],
    reads: &'a [(String, MineStatsRead)],
    aggregate_bridges: bool,
) -> BTreeMap<(String, Period), Endpoint<'a>> {
    let mut endpoints: BTreeMap<(String, Period), Endpoint<'_>> = BTreeMap::new();
    let mut subjects = profile.subjects.clone();
    if aggregate_bridges {
        for subject in profile
            .regions
            .iter()
            .map(String::as_str)
            .chain(["Total", "Total Gold"])
        {
            if !subjects.iter().any(|existing| existing == subject) {
                subjects.push(subject.to_string());
            }
        }
    }
    for source in sources
        .iter()
        .filter(|s| s.kind == SourceKind::AiscReconciliation)
    {
        for sheet in &source.workbook.sheets {
            let Ok(period) = key::parse_sheet_period(&sheet.name) else {
                continue;
            };
            if original_release(period) != source.quarter
                || (!aggregate_bridges && !matches!(period.kind, PeriodKind::Quarter(_)))
            {
                continue;
            }
            // Preserve the established site header before trying newly supported aggregate names.
            let table = aisc::locate_table(sheet, &profile.subjects).or_else(|error| {
                if aggregate_bridges {
                    aisc::locate_table(sheet, &subjects)
                } else {
                    Err(error)
                }
            });
            let Ok(Some(table)) = table else {
                continue;
            };
            for cell in sheet.row_cells(table.header_row) {
                let CellValue::Text(header) = &cell.value else {
                    continue;
                };
                let header = header.split_whitespace().collect::<Vec<_>>().join(" ");
                let Some(subject) = aisc::match_subject(&header, &subjects) else {
                    continue;
                };
                let subject = if aggregate_bridges && subject == "Total" {
                    "Total Gold"
                } else {
                    subject
                };
                endpoints
                    .entry((subject.to_string(), period))
                    .or_default()
                    .aisc
                    .push(TableColumn {
                        source,
                        sheet,
                        period,
                        table: table.clone(),
                        col: cell.col,
                    });
            }
        }
    }
    for (file, read) in reads {
        let Some(source) = sources
            .iter()
            .find(|s| s.file_name == *file && s.kind == SourceKind::MineStats)
        else {
            continue;
        };
        for v in read.values.iter().filter(|v| {
            key::parse_period_code(&v.period).is_some_and(|period| {
                let (first, last) = period.months();
                original_release(period) == source.quarter
                    && v.months == last.1 - first.1 + 1
                    && (aggregate_bridges || v.months == 3)
            }) && (v.view == View::Minestats
                || profile.regions.contains(&v.site)
                || matches!(v.site.as_str(), "Total Gold" | "Total Copper"))
        }) {
            if source.workbook.sheet(&v.sheet).is_none() {
                continue;
            }
            let Some(period) = key::parse_period_code(&v.period) else {
                continue;
            };
            let subject = profile
                .shares
                .iter()
                .find(|s| s.label == v.site)
                .map_or(v.site.as_str(), |s| s.subject.as_str());
            endpoints
                .entry((subject.to_string(), period))
                .or_default()
                .physical
                .push((source, v));
        }
    }
    endpoints
}

fn pair(
    cx: &Context<'_>,
    subject: &str,
    from: Period,
    to: Period,
    a: &Endpoint<'_>,
    b: &Endpoint<'_>,
) -> PairOutcome {
    let mut inputs = Inputs::default();
    let mut aggregate_perimeters = Vec::new();
    for e in [a, b] {
        for t in &e.aisc {
            inputs
                .context
                .insert(cited_at(t.source, &t.sheet.name, "A1"), sha(t.source));
        }
        for (s, v) in &e.physical {
            inputs.context.insert(cited_at(s, &v.sheet, "A1"), sha(s));
        }
    }
    let scopes = [
        key::scope_for(cx.profile, subject, &original_release(from)),
        key::scope_for(cx.profile, subject, &original_release(to)),
    ];
    let copper = [a, b].into_iter().flat_map(|e| &e.physical).any(|(s, v)| {
        s.workbook
            .sheet(&v.sheet)
            .and_then(|s| aisc::cell_text(s, 1, 1))
            .is_some_and(|s| s.contains("(Copper)"))
    });
    let scope = match &scopes[0] {
        Scope::Region { .. } => "region",
        Scope::Company => "company",
        _ if copper => "copper_site",
        _ => "gold_site",
    };
    let outcome = if scopes[0] != scopes[1] {
        Err(basis_refusal(format!(
            "cross_map_region: {subject} changes registered scope between {} and {}",
            from.code(),
            to.code()
        )))
    } else if cx.aggregate_bridges && matches!(scopes[0], Scope::Region { .. } | Scope::Company) {
        aggregate_period(cx, subject, a, &mut inputs).and_then(|(p0, perimeter0)| {
            aggregate_perimeters.push(perimeter0);
            aggregate_period(cx, subject, b, &mut inputs).and_then(|(p1, perimeter1)| {
                aggregate_perimeters.push(perimeter1);
                decompose_periods(&p0, &p1, &inputs)
            })
        })
    } else if !matches!(scopes[0], Scope::Site) {
        Err(basis_refusal(format!(
            "unsupported_aggregate_scope: {subject}; only site bridges are supported"
        )))
    } else if copper {
        Err(basis_refusal(
            "copper_site: public gold waterfall does not convert pounds or copper tonnes to gold ounces",
        ))
    } else {
        prepare(cx, subject, a, &mut inputs).and_then(|p0| {
            prepare(cx, subject, b, &mut inputs).and_then(|p1| decompose_periods(&p0, &p1, &inputs))
        })
    };
    PairOutcome {
        subject: subject.to_string(),
        from,
        to,
        scope,
        inputs: inputs.cells.into_values().collect(),
        context: inputs.context.into_iter().collect(),
        aggregate_perimeters,
        outcome,
    }
}

fn decompose_periods(
    p0: &WaterfallPeriod,
    p1: &WaterfallPeriod,
    inputs: &Inputs,
) -> Result<Bridge, Refusal> {
    let mut bridge = decompose_aisc_waterfall(p0, p1)?;
    let bars = match &mut bridge {
        Bridge::Lmdi { bars, .. } | Bridge::AdditiveFallback { bars, .. } => bars,
    };
    for bar in bars {
        // C's component-sum half-width depends on its signed lines, even for an LMDI bar.
        for period in [p0, p1] {
            if bar.inputs.contains(&period.cost.at) {
                bar.inputs.extend(
                    inputs
                        .cells
                        .values()
                        .filter(|c| c.key.unit == "usd_m")
                        .map(|c| c.locator.clone()),
                );
            }
        }
        bar.inputs.extend(inputs.context.keys().cloned());
        bar.inputs.sort();
        bar.inputs.dedup();
    }
    Ok(bridge)
}

/// Only declared gold aggregate populations qualify. The map and each member's source-printed share
/// are retained, not inferred from amounts or replaced by a blended percentage.
fn summary_for_period<'a>(
    cx: &Context<'_>,
    source: &'a LoadedSource,
    period: Period,
) -> Result<&'a Sheet, Refusal> {
    if matches!(period.kind, PeriodKind::Quarter(_)) {
        return aisc::find_qtd_sheet(&source.workbook.sheets, &source.quarter)
            .map_err(basis_refusal);
    }
    let sheets: BTreeSet<_> = cx
        .reads
        .iter()
        .filter(|(file, _)| *file == source.file_name)
        .flat_map(|(_, read)| &read.values)
        .filter(|value| value.view == View::Summary && value.period == period.code())
        .map(|value| value.sheet.as_str())
        .collect();
    if sheets.len() != 1 {
        return Err(basis_refusal(
            "aggregate requires exactly one original-period summary sheet",
        ));
    }
    sheets
        .first()
        .and_then(|name| source.workbook.sheet(name))
        .ok_or_else(|| basis_refusal("aggregate original-period summary sheet missing"))
}

/// Cumulative quantities cannot inherit only the final quarter's ownership or operating status.
/// Every earlier original share label is retained as part of the selected period's evidence.
fn confirm_period_share(
    cx: &Context<'_>,
    subject: &str,
    period: Period,
    basis: OwnershipBasis,
    inputs: &mut Inputs,
) -> Result<(), Refusal> {
    if matches!(period.kind, PeriodKind::Quarter(_)) {
        return Ok(());
    }
    let (first, last) = period.months();
    if cx.profile.subject_statuses.iter().any(|status| {
        status.subject == subject
            && status.first <= last
            && status.last.is_none_or(|end| first <= end)
    }) {
        return Err(basis_refusal(format!(
            "selected cumulative period has a status-qualified member: {subject}"
        )));
    }
    let (num, den) = match basis {
        OwnershipBasis::Attributable { num, den, .. } => (num, den),
        OwnershipBasis::Consolidated100 => (1, 1),
        OwnershipBasis::Unprinted => {
            return Err(basis_refusal("selected cumulative share is unprinted"));
        }
    };
    let label = cx
        .profile
        .shares
        .iter()
        .find(|share| share.subject == subject)
        .map_or(subject, |share| share.label.as_str());
    for quarter in first.1.div_ceil(3)..=last.1.div_ceil(3) {
        let release = format!("{}Q{quarter}", period.year);
        let sources: Vec<_> = cx
            .sources
            .iter()
            .filter(|source| source.kind == SourceKind::MineStats && source.quarter == release)
            .collect();
        let [source] = sources.as_slice() else {
            return Err(basis_refusal(format!(
                "cumulative ownership requires one original Mine Stats source for {release}: {subject}"
            )));
        };
        let summary =
            aisc::find_qtd_sheet(&source.workbook.sheets, &release).map_err(basis_refusal)?;
        let cell = aisc::confirm_share_label(summary, label, num, den).map_err(basis_refusal)?;
        inputs
            .context
            .insert(cited_at(source, &summary.name, &cell), sha(source));
    }
    Ok(())
}

fn aggregate_period(
    cx: &Context<'_>,
    subject: &str,
    endpoint: &Endpoint<'_>,
    inputs: &mut Inputs,
) -> Result<(WaterfallPeriod, AggregatePerimeter), Refusal> {
    let [t] = endpoint.aisc.as_slice() else {
        return Err(refuse(format!(
            "aggregate_original_missing_or_ambiguous: {subject}"
        )));
    };
    let period = t.period;
    let scope = key::scope_for(cx.profile, subject, &t.source.quarter);
    let title = normalized(&aisc::cell_text(t.sheet, 1, 1).unwrap_or_default());
    let units = normalized(&aisc::cell_text(t.sheet, 3, 1).unwrap_or_default());
    let sold = normalized(&aisc::cell_text(t.sheet, t.table.ounces_row, 1).unwrap_or_default());
    if subject == "Total Copper"
        || !title.contains("reconciliation of gold cost of sales")
        || !title.contains("all-in sustaining costs")
        || !aisc::is_usd_millions_label(&units)
        || !sold.starts_with("ounces sold")
        || !sold.contains("attributable basis")
        || !(sold.contains("000s ounces") || sold.contains("thousands of ounces"))
    {
        return Err(basis_refusal(
            "aggregate requires stated gold reconciliation, USD millions and attributable thousand ounces sold",
        ));
    }
    let stats: Vec<_> = cx
        .sources
        .iter()
        .filter(|s| s.kind == SourceKind::MineStats && s.quarter == t.source.quarter)
        .collect();
    let [stats] = stats.as_slice() else {
        return Err(basis_refusal(
            "aggregate requires exactly one same-release Mine Stats source",
        ));
    };
    let summary = summary_for_period(cx, stats, period)?;
    let ((year, first), (_, last)) = period.months();
    let first_quarter = format!("{year}Q{}", first.div_ceil(3));
    let last_quarter = format!("{year}Q{}", last.div_ceil(3));
    let rows: Vec<_> = cx
        .profile
        .region_members
        .iter()
        .filter(|row| {
            row.holds_for(&t.source.quarter) && (subject == "Total Gold" || row.region == subject)
        })
        .collect();
    if rows.is_empty()
        || rows
            .iter()
            .any(|row| !cx.profile.regions.contains(&row.region))
    {
        return Err(basis_refusal(
            "aggregate has no complete registered region population",
        ));
    }
    let mut members = Vec::new();
    let mut seen = BTreeSet::new();
    for row in rows {
        if !seen.insert(row.member.as_str()) {
            return Err(basis_refusal(
                "aggregate region populations overlap or repeat a member",
            ));
        }
        members.push(AggregateMember {
            region: row.region.clone(),
            subject: row.member.clone(),
            share: aggregate_member_share(cx, stats, summary, period, &row.member, inputs)?,
        });
        // A region member may be a declared flat subtotal (for example NGM). Its constituent
        // membership is part of the perimeter too, so a changed mine cannot hide behind its name.
        for child in cx.profile.subtotal_members.iter().filter(|child| {
            child.subtotal == row.member && child.overlaps_period(&first_quarter, &last_quarter)
        }) {
            if !child.covers_period(&first_quarter, &last_quarter) {
                return Err(basis_refusal(
                    "aggregate subtotal membership changes within the selected physical period",
                ));
            }
            if !seen.insert(child.member.as_str()) {
                return Err(basis_refusal(
                    "aggregate subtotal populations overlap or repeat a member",
                ));
            }
            members.push(AggregateMember {
                region: format!("{}/{}", row.region, row.member),
                subject: child.member.clone(),
                share: aggregate_member_share(cx, stats, summary, period, &child.member, inputs)?,
            });
        }
    }
    members.sort_by(|a, b| (&a.region, &a.subject).cmp(&(&b.region, &b.subject)));
    if subject == "Total Gold" {
        let read = cx
            .reads
            .iter()
            .find(|(file, _)| *file == stats.file_name)
            .ok_or_else(|| basis_refusal("company population has no original summary read"))?;
        let summary_prefix = format!("{}:{}!", t.source.quarter, summary.name);
        if read.1.refusals.iter().any(|r| {
            let Some(cell) = r.locator.strip_prefix(&summary_prefix) else {
                return false;
            };
            matches!(period.kind, PeriodKind::Quarter(_))
                || crate::figures::workbook::summary_cell_labels(
                    stats,
                    &summary.name,
                    cell,
                    "au_sold_attr_koz",
                )
                .is_ok_and(|(_, found, _)| found == period)
        }) {
            return Err(basis_refusal(
                "company population has unreadable original summary cells",
            ));
        }
        let printed: BTreeSet<_> = read
            .1
            .values
            .iter()
            .filter(|v| {
                v.view == View::Summary
                    && v.sheet == summary.name
                    && v.period == period.code()
                    && v.label == "au_sold_attr_koz"
            })
            .map(|v| {
                cx.profile
                    .shares
                    .iter()
                    .find(|s| s.label == v.site)
                    .map_or(v.site.as_str(), |s| s.subject.as_str())
            })
            .filter(|name| *name != "Total Gold" && !cx.profile.regions.iter().any(|r| r == name))
            .collect();
        if printed.is_empty() || printed != seen {
            return Err(basis_refusal(format!(
                "company declared population differs from original gold summary: omitted {:?}; unprinted {:?}",
                printed.difference(&seen).collect::<Vec<_>>(),
                seen.difference(&printed).collect::<Vec<_>>()
            )));
        }
        let mapped: BTreeSet<_> = members.iter().map(|m| m.region.as_str()).collect();
        for cell in t.sheet.row_cells(t.table.header_row) {
            if let CellValue::Text(header) = &cell.value
                && let Some(region) = aisc::match_subject(header, &cx.profile.regions)
                && !mapped.contains(region)
            {
                return Err(basis_refusal(format!(
                    "printed region has no declared company membership: {region}"
                )));
            }
        }
    }
    let mut enc = Encoder::new_frame(*b"WPER", 1);
    enc.put_str(&cx.profile.issuer);
    enc.put_str(subject);
    encode_members(&mut enc, &members);
    let basis = BasisTag::AttributableAggregate {
        perimeter: blake3_hash(&enc.finish()).to_hex(),
    };
    for row in [1, 3, t.table.ounces_row] {
        inputs.context.insert(
            cited_at(t.source, &t.sheet.name, &format!("A{row}")),
            sha(t.source),
        );
    }
    let value = monetary_period(cx, t, inputs, basis)?;
    let last = if cx.metric == WaterfallMetric::Aisc {
        t.table.aisc_row
    } else {
        t.table.tcc_row
    };
    for row in t.table.cos_row..last {
        if row != t.table.tcc_row
            && !t.table.block1.contains(&row)
            && !t.table.block2.contains(&row)
            && t.sheet
                .cell(row, t.col)
                .is_some_and(|cell| matches!(cell.value, CellValue::Number(_)))
        {
            return Err(refuse(
                "aggregate has an unlabelled numeric cost line; no omitted-line netting",
            ));
        }
    }
    for cell in inputs
        .cells
        .values()
        .filter(|cell| cell.key.reporting_vintage.release == t.source.quarter)
    {
        cell.claim.check_id()?;
        let prefix = format!("{}:{}!", t.source.file_name, t.sheet.name);
        let cell_ref = cell.locator.strip_prefix(&prefix).ok_or_else(|| {
            basis_refusal("aggregate Claim points outside the selected source table")
        })?;
        let (row, col) = parse_a1_ref(cell_ref)
            .ok_or_else(|| basis_refusal("aggregate Claim has an invalid source coordinate"))?;
        let actual = key::classify(t.sheet.cell(row, col), None)
            .map_err(|e| basis_refusal(e.to_string()))?;
        let numeric = matches!(cell.claim.value, PublicValue::Number { .. });
        let additivity = if cell.key.unit == "usd_per_oz" {
            AdditivityClass::IntensiveWeighted
        } else {
            AdditivityClass::ExtensiveAdditive
        };
        let numeric_state = !matches!(cell.claim.value, PublicValue::Number { .. })
            || matches!(
                cell.claim.state,
                KnowledgeState::Known | KnowledgeState::Estimated
            )
            || (cx.profile.issuer == crate::synthetic::SYNTHETIC_ISSUER
                && cell.claim.evidence == EvidenceClass::Assumed
                && cell.claim.state == KnowledgeState::Unknown);
        if cell.key.issuer != cx.profile.issuer
            || cell.key.subject != subject
            || cell.key.scope != scope
            || cell.claim.value_tag() != key::canonical_value_tag(&cell.key, &cell.claim.value)
            || cell.claim.metric_key != cell.key.line.label
            || !cell.claim.parents.is_empty()
            || cell.claim.stale
            || cell.claim.calibration_failed
            || !numeric_state
            || cell.claim.value != actual
            || col != t.col
            || !cell
                .claim
                .anchors
                .contains(&t.source.workbook.make_anchor(&t.sheet.name, cell_ref))
            || cell.claim.support != SpatialSupport::PeriodAggregate
            || cell.claim.additivity != additivity
            || (numeric && cell.claim.representation != Representation::Deterministic)
            || !cell.claim.confidentiality().is_public()
            || matches!(
                cell.claim.value,
                PublicValue::Number {
                    under_status: Some(_),
                    ..
                }
            )
        {
            return Err(basis_refusal(
                "aggregate selected Claim has an incompatible issuer, subject or perimeter",
            ));
        }
    }
    guard_states(cx, subject, t.period, &t.source.quarter, inputs)?;
    Ok((value, AggregatePerimeter { period, members }))
}

fn aggregate_member_share(
    cx: &Context<'_>,
    source: &LoadedSource,
    summary: &Sheet,
    period: Period,
    member: &str,
    inputs: &mut Inputs,
) -> Result<Rat, Refusal> {
    let registered = cx
        .profile
        .shares
        .iter()
        .find(|share| share.subject == member);
    if cx.profile.subject_statuses.iter().any(|status| {
        let (first, last) = period.months();
        status.subject == member
            && status.first <= last
            && status.last.is_none_or(|end| first <= end)
    }) {
        return Err(basis_refusal(format!(
            "aggregate member has a status-qualified reporting period: {member}"
        )));
    }
    let name = registered.map_or(member, |share| share.label.as_str());
    let candidates: Vec<_> = if matches!(period.kind, PeriodKind::Quarter(_)) {
        summary
            .cells_by_coord
            .keys()
            .filter(|(_, col)| *col == 1)
            .filter_map(|&(row, col)| aisc::cell_text(summary, row, col).map(|text| (row, text)))
            .filter(|(_, text)| {
                text.strip_prefix(name)
                    .is_some_and(|rest| rest.trim_start().starts_with('('))
            })
            .collect()
    } else {
        let mut candidates = Vec::new();
        for (_, read) in cx
            .reads
            .iter()
            .filter(|(file, _)| *file == source.file_name)
        {
            for value in read.values.iter().filter(|value| {
                value.view == View::Summary
                    && value.sheet == summary.name
                    && value.period == period.code()
                    && value.site == name
                    && value.label == "au_sold_attr_koz"
            }) {
                let (_, found, labels) = crate::figures::workbook::summary_cell_labels(
                    source,
                    &summary.name,
                    &value.cell,
                    "au_sold_attr_koz",
                )?;
                if found != period || labels[0].text.trim() != value.site_raw {
                    return Err(basis_refusal("aggregate member's summary period differs"));
                }
                let (row, _) = parse_a1_ref(&value.cell)
                    .ok_or_else(|| basis_refusal("invalid aggregate summary coordinate"))?;
                candidates.push((row, labels[0].text.clone()));
            }
        }
        candidates
    };
    let [(row, text)] = candidates.as_slice() else {
        return Err(basis_refusal(format!(
            "aggregate member ownership missing or ambiguous: {member}"
        )));
    };
    let share = match key::parse_ownership(text).map_err(|e| basis_refusal(e.to_string()))? {
        OwnershipBasis::Attributable { num, den, .. } => Rat::new(i128::from(num), i128::from(den)),
        OwnershipBasis::Consolidated100 => Ok(Rat::from_integer(1)),
        OwnershipBasis::Unprinted => {
            return Err(basis_refusal(format!(
                "aggregate member share unprinted: {member}"
            )));
        }
    }
    .map_err(|_| basis_refusal("aggregate member ownership overflow"))?;
    if let Some(registered) = registered
        && Rat::new(i128::from(registered.num), i128::from(registered.den)).ok() != Some(share)
    {
        return Err(basis_refusal(format!(
            "aggregate member printed share disagrees with registration: {member}"
        )));
    }
    inputs.context.insert(
        cited_at(source, &summary.name, &format!("A{row}")),
        sha(source),
    );
    confirm_period_share(
        cx,
        member,
        period,
        key::parse_ownership(text).map_err(|e| basis_refusal(e.to_string()))?,
        inputs,
    )?;
    Ok(share)
}

fn prepare(
    cx: &Context<'_>,
    subject: &str,
    endpoint: &Endpoint<'_>,
    inputs: &mut Inputs,
) -> Result<WaterfallPeriod, Refusal> {
    let [t] = endpoint.aisc.as_slice() else {
        return Err(refuse(format!(
            "first_published_aisc_{}: {subject}",
            if endpoint.aisc.is_empty() {
                "missing"
            } else {
                "ambiguous"
            }
        )));
    };
    if endpoint.physical.is_empty() {
        return Err(refuse(format!(
            "same_release_site_sheet_missing: {subject}"
        )));
    }
    if endpoint
        .physical
        .iter()
        .map(|(s, v)| (&s.file_name, &v.sheet))
        .collect::<BTreeSet<_>>()
        .len()
        != 1
    {
        return Err(refuse(format!("ambiguous_site_sheet: {subject}")));
    }
    let mut bases = BTreeSet::<key::SeriesOwnershipBasis>::new();
    for (source, v) in &endpoint.physical {
        if let Some(c) = cx.claims.cells.get(&cited_at(source, &v.sheet, &v.cell)) {
            bases.insert(c.key.ownership_basis.into());
        }
    }
    if bases.len() != 1 {
        return Err(basis_refusal(format!(
            "ambiguous_physical_basis: {subject}"
        )));
    }
    let physical_key = endpoint
        .physical
        .iter()
        .find_map(|(s, v)| cx.claims.cells.get(&cited_at(s, &v.sheet, &v.cell)))
        .ok_or_else(|| refuse(format!("physical_claim_missing: {subject}")))?;
    let confirmed = aisc::bridge_basis(
        cx.profile,
        cx.sources,
        t.source,
        t.sheet,
        &t.table,
        subject,
        physical_key.key.ownership_basis,
    )
    .map_err(basis_refusal)?;
    for at in confirmed.evidence {
        if let Some(source) = cx
            .sources
            .iter()
            .find(|s| at.starts_with(&format!("{}:", s.file_name)))
        {
            inputs.context.insert(at, sha(source));
        }
    }
    let basis = match confirmed.basis {
        OwnershipBasis::Consolidated100 => BasisTag::Consolidated100,
        OwnershipBasis::Attributable { num, den, .. } => BasisTag::Attributable {
            share: Rat::new(i128::from(num), i128::from(den))
                .map_err(|_| basis_refusal("invalid attributable share"))?,
        },
        OwnershipBasis::Unprinted => BasisTag::Unprinted,
    };
    confirm_period_share(cx, subject, t.period, confirmed.basis, inputs)?;
    let mut period = monetary_period(cx, t, inputs, basis)?;
    let mut physical = |name, label, section, unit| {
        physical_factor(cx, endpoint, name, label, section, unit, inputs)
    };
    period.tonnes = physical("tonnes", "tonnes processed (thousands)", None, "kt")?;
    period.grade = physical(
        "grade",
        "processed",
        Some("average grade (grams per tonne)"),
        "g_per_t",
    )?;
    period.recovery = physical("recovery", "recovery rate (percent)", None, "recovery")?;
    period.produced = physical("produced", "production (thousands of ounces)", None, "koz")?;
    guard_states(cx, subject, t.period, &t.source.quarter, inputs)?;
    Ok(period)
}

/// Read the identical signed accounting frontier for sites and declared aggregates.
fn monetary_period(
    cx: &Context<'_>,
    t: &TableColumn<'_>,
    inputs: &mut Inputs,
    basis: BasisTag,
) -> Result<WaterfallPeriod, Refusal> {
    let quantity = |row, zero, inputs: &mut Inputs| {
        let cell = format!("{}{row}", col_index_to_letters(t.col));
        read_quantity(
            cx,
            (t.source, t.period),
            t.sheet,
            &cell,
            "usd_m",
            zero,
            inputs,
        )
    };
    let mut lines = Vec::new();
    let mut component_half_step = Rat::from_integer(0);
    let mut block1_half_step = Rat::from_integer(0);
    for row in t.table.block1.iter().chain(
        t.table
            .block2
            .iter()
            .filter(|_| cx.metric == WaterfallMetric::Aisc),
    ) {
        let q = quantity(*row, true, inputs)?;
        // Signed amounts add their rounding radii; different displayed precisions never become k/2.
        component_half_step = component_half_step
            .checked_add(q.half_step)
            .map_err(|_| refuse("component half-width overflow"))?;
        if t.table.block1.contains(row) {
            block1_half_step = block1_half_step
                .checked_add(q.half_step)
                .map_err(|_| refuse("TCC half-width overflow"))?;
        }
        if cx.metric == WaterfallMetric::TotalCashCost || t.table.block2.contains(row) {
            let c = inputs
                .cells
                .get(&q.at)
                .ok_or_else(|| refuse("component Claim absent"))?;
            lines.push((format!("{}#{}", c.key.line.label, c.key.line.occurrence), q));
        }
    }
    let mut tcc = quantity(t.table.tcc_row, false, inputs)?;
    tcc.half_step = block1_half_step;
    if cx.metric == WaterfallMetric::Aisc {
        lines.push(("total_cash_costs_aggregate".to_string(), tcc.clone()));
    }
    lines.sort_by(|a, b| a.0.cmp(&b.0));
    let mut cost = match cx.metric {
        WaterfallMetric::Aisc => quantity(t.table.aisc_row, false, inputs)?,
        WaterfallMetric::TotalCashCost => tcc,
    };
    cost.half_step = component_half_step;
    let mut at_row = |row, unit| {
        read_quantity(
            cx,
            (t.source, t.period),
            t.sheet,
            &format!("{}{row}", col_index_to_letters(t.col)),
            unit,
            false,
            inputs,
        )
    };
    let oz_sold = at_row(t.table.ounces_row, "koz")?;
    let rate_row = match cx.metric {
        WaterfallMetric::Aisc => t.table.aisc_rate_row,
        WaterfallMetric::TotalCashCost => t.table.tcc_rate_row,
    };
    let printed_rate = at_row(rate_row, "usd_per_oz")?;
    let not_aggregated = Factor::NotPublished {
        token: "physical factors not aggregated across member sites".into(),
        at: cited_at(t.source, &t.sheet.name, "A1"),
    };
    Ok(WaterfallPeriod {
        cost,
        lines,
        oz_sold,
        printed_rate,
        tonnes: not_aggregated.clone(),
        grade: not_aggregated.clone(),
        recovery: not_aggregated.clone(),
        produced: not_aggregated,
        basis,
    })
}

fn physical_factor(
    cx: &Context<'_>,
    endpoint: &Endpoint<'_>,
    name: &str,
    label: &str,
    section: Option<&str>,
    unit: &str,
    inputs: &mut Inputs,
) -> Result<Factor, Refusal> {
    let selected: Vec<_> = endpoint
        .physical
        .iter()
        .filter(|(_, v)| {
            normalized(&v.label) == label
                && v.section.as_deref().map(normalized).as_deref() == section
        })
        .collect();
    let [selected] = selected.as_slice() else {
        if !selected.is_empty() {
            return Err(refuse(format!("ambiguous_physical_row: {name}")));
        }
        let Some((source, v)) = endpoint.physical.first() else {
            return Err(refuse("site sheet missing"));
        };
        return Ok(Factor::NotPublished {
            token: format!("{name} row absent"),
            at: cited_at(source, &v.sheet, "A1"),
        });
    };
    let (source, v) = **selected;
    let sheet = source
        .workbook
        .sheet(&v.sheet)
        .ok_or_else(|| refuse("site sheet missing"))?;
    let at = cited_at(source, &v.sheet, &v.cell);
    let (row, col) =
        parse_a1_ref(&v.cell).ok_or_else(|| refuse(format!("invalid_locator: {at}")))?;
    if cx.reads.iter().any(|(file, read)| {
        file == &source.file_name
            && read
                .repeated
                .contains(&format!("{}:{}!A{row}", source.quarter, v.sheet))
    }) {
        return Err(refuse(format!("repeated_physical_label: {at}")));
    }
    let period = key::parse_period_code(&v.period)
        .ok_or_else(|| refuse(format!("invalid_physical_period: {at}")))?;
    let c = claim_at(cx, (source, period), &at, inputs)?;
    if let Some(Ok(d)) = sheet.cell(row, col).and_then(|c| c.displayed())
        && let Some(token) = d.token
    {
        return Ok(Factor::NotPublished { token, at });
    }
    if let PublicValue::Number {
        displayed: Ok(_), ..
    } = &c.claim.value
    {
        return read_quantity(cx, (source, period), sheet, &v.cell, unit, false, inputs)
            .map(Factor::Value);
    }
    let token = match &c.claim.value {
        PublicValue::Number {
            displayed: Err(code),
            ..
        } => format!(
            "display refused ({code}): {}",
            key::raw_token(&c.claim.value)
        ),
        _ => key::raw_token(&c.claim.value).to_string(),
    };
    Ok(Factor::NotPublished { token, at })
}

fn claim_at<'a>(
    cx: &'a Context<'_>,
    binding: (&LoadedSource, Period),
    at: &str,
    inputs: &mut Inputs,
) -> Result<&'a KeyedCell, Refusal> {
    let (source, period) = binding;
    let c = cx
        .claims
        .cells
        .get(at)
        .ok_or_else(|| refuse(format!("unkeyed_input: {at}")))?;
    if c.locator != at
        || c.key.valid_period != period
        || original_release(period) != source.quarter
        || c.key.reporting_vintage.release != source.quarter
        || c.key.reporting_vintage.file_sha256 != sha(source)
    {
        return Err(refuse(format!("source_binding_mismatch: {at}")));
    }
    inputs.cells.insert(at.to_string(), c.clone());
    Ok(c)
}

fn read_quantity(
    cx: &Context<'_>,
    binding: (&LoadedSource, Period),
    sheet: &Sheet,
    cell: &str,
    unit: &str,
    zero_token: bool,
    inputs: &mut Inputs,
) -> Result<PrintedQty, Refusal> {
    let (source, _) = binding;
    let at = cited_at(source, &sheet.name, cell);
    let c = claim_at(cx, binding, &at, inputs)?;
    let actual = c.key.unit.as_str();
    if (unit == "recovery" && !matches!(actual, "mass_fraction" | "percent"))
        || (unit != "recovery" && actual != unit)
    {
        return Err(basis_refusal(format!(
            "unit_mismatch: {at}, expected {unit}, found {actual}"
        )));
    }
    let (row, col) = parse_a1_ref(cell).ok_or_else(|| refuse(format!("invalid_locator: {at}")))?;
    let extracted = sheet
        .cell(row, col)
        .ok_or_else(|| refuse(format!("missing_input: {at}")))?;
    let shown = extracted.displayed();
    let dash = matches!(&extracted.value, CellValue::Placeholder(t) if matches!(t.trim(), "—" | "–" | "-"));
    if zero_token && dash {
        return Ok(PrintedQty {
            value: Rat::from_integer(0),
            half_step: Rat::from_integer(0),
            at,
        });
    }
    if source.kind == SourceKind::AiscReconciliation
        && matches!(extracted.value, CellValue::Number(_))
        && shown
            .as_ref()
            .is_some_and(|d| d.as_ref().is_ok_and(|d| d.token.is_some()))
    {
        return Ok(PrintedQty {
            value: Rat::from_integer(0),
            half_step: Rat::new(1, 2).map_err(|_| refuse("half-step overflow"))?,
            at,
        });
    }
    let PublicValue::Number {
        displayed: Ok(text),
        ..
    } = &c.claim.value
    else {
        return Err(refuse(format!("not_numeric: {at}")));
    };
    let displayed = shown
        .and_then(Result::ok)
        .filter(|d| d.token.is_none() && d.text() == *text)
        .ok_or_else(|| refuse(format!("display_unavailable: {at}")))?;
    if displayed.percent && unit != "recovery" {
        return Err(basis_refusal(format!("unexpected_percent: {at}")));
    }
    let mut scale = 10_i128
        .checked_pow(u32::from(displayed.d))
        .ok_or_else(|| refuse("display scale overflow"))?;
    if unit == "recovery" && (displayed.percent || actual == "percent") {
        scale = scale
            .checked_mul(100)
            .ok_or_else(|| refuse("percent scale overflow"))?;
    }
    let value =
        Rat::new(displayed.scaled, scale).map_err(|_| refuse("display rational overflow"))?;
    let half_step = Rat::new(
        1,
        scale
            .checked_mul(2)
            .ok_or_else(|| refuse("half-step overflow"))?,
    )
    .map_err(|_| refuse("half-step overflow"))?;
    Ok(PrintedQty {
        value,
        half_step,
        at,
    })
}

fn guard_states(
    cx: &Context<'_>,
    subject: &str,
    period: Period,
    release: &str,
    inputs: &Inputs,
) -> Result<(), Refusal> {
    for i in cx.aisc_instances.iter().filter(|i| {
        i.subject == subject
            && matches!(i.state.code(), "iii" | "v")
            && (cx.metric == WaterfallMetric::Aisc
                || matches!(
                    i.family,
                    aisc::IdentityFamily::TccFooting | aisc::IdentityFamily::TccPerOunce
                ))
    }) {
        if !cx
            .sources
            .iter()
            .any(|s| s.file_name == i.file && s.quarter == release)
            || key::parse_sheet_period(&i.sheet).is_ok_and(|p| p != period)
        {
            continue;
        }
        if let Some(o) = i
            .operands
            .iter()
            .find(|o| inputs.cells.contains_key(&crate::citation::locator(o)))
        {
            return Err(refuse(format!(
                "operand_state_{}: {} in {}",
                i.state.code(),
                crate::citation::locator(o),
                i.family.as_str()
            )));
        }
    }
    for i in cx.mine_ledger.instances.iter().filter(|i| {
        i.subject == subject
            && i.anchor.starts_with(&format!("{release}:"))
            && matches!(i.state.code(), "iii" | "v")
    }) {
        for at in i.cells.iter().flatten() {
            if let Some((_, suffix)) = at.split_once(':')
                && let Some(c) = inputs.cells.values().find(|c| {
                    c.key.reporting_vintage.release == release
                        && c.locator.ends_with(&format!(":{suffix}"))
                })
            {
                return Err(refuse(format!(
                    "operand_state_{}: {} in {} anchored {}",
                    i.state.code(),
                    c.locator,
                    i.family.as_str(),
                    i.anchor
                )));
            }
        }
    }
    Ok(())
}
