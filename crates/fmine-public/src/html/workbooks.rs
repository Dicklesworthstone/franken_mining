//! Same-release, same-period comparisons over canonical HTML and Mine Stats assertions.
//! Every selected HTML Claim remains visible, including unsupported or missing counterparts.

use std::collections::{BTreeMap, BTreeSet};

use fmine_core::hash::{Digest32, blake3_hash};
use fmine_evidence::Refusal;
use fmine_registry::transcriptions::{Decimal, Token, parse_token};

use super::{HtmlClaim, HtmlClaimsReport, company_ownership, invalid};
use crate::figures::workbook::{compare, summary_cell_labels, summary_labels, validate_source};
use crate::figures::{CompanyWorkbookLabel, CompanyWorkbookState};
use crate::key::{self, KeyedCell, OwnershipBasis, PublicValue, Scope, SeriesOwnershipBasis};
use crate::mine_stats::{self, MineStatsRead, MineStatsValue};
use crate::sources::{IssuerProfile, SourceKind};
use crate::{LoadedSource, js};

pub const SCHEMA: &str = "fmine.html-workbook-comparisons.v1";
pub const RULES_VERSION: &str = "html-mine-stats-same-release/1";
pub const LIMITATION: &str = "Gold AISC per ounce sold and gold sold are compared only at the same issuer, subject, scope, reporting release, physical period and unit. Source labels and ownership interpretations are retained without conversion. Equal printed points do not establish identical accounting policies or issuer truth. Closed half-displayed-step overlap is only a possible rounding explanation, including touching endpoints. Missing, ambiguous and unsupported counterparts remain explicit. This separately digested projection is outside the workbook identity certificate and makes no filed-page quotation or human sign-off claim.";
const NATIVE_METALS_LIMITATION: &str = "Gold AISC per ounce sold and gold sold, copper AISC and C1 per pound sold, and native copper production and sales in kilotonnes are compared only at the same issuer, subject, scope, reporting release, physical period and unit. Source labels and ownership interpretations are retained without conversion. Copper production keeps its printed attributable or full-project basis; copper cost rates cite same-row attributable sales as denominator context without calculating a pound conversion. Equal printed points do not establish identical accounting policies or issuer truth. Closed half-displayed-step overlap is only a possible rounding explanation, including touching endpoints. Missing, ambiguous and unsupported counterparts remain explicit. This separately digested projection is outside the workbook identity certificate and makes no filed-page quotation or human sign-off claim.";
const SOLD: &str = "au_sold_attr_koz";
const COPPER_SOLD: &str = "cu_sold_attr_kt";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HtmlWorkbookState {
    Equal,
    RoundingOverlap,
    Different,
    NotPublished,
    Unavailable,
}

impl HtmlWorkbookState {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Equal => "equal",
            Self::RoundingOverlap => "rounding_overlap",
            Self::Different => "different",
            Self::NotPublished => "not_published",
            Self::Unavailable => "unavailable",
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct HtmlWorkbookComparison {
    pub html: HtmlClaim,
    pub workbooks: Vec<KeyedCell>,
    pub state: HtmlWorkbookState,
    pub reason: Option<&'static str>,
    pub labels: Vec<CompanyWorkbookLabel>,
    pub denominator_claim: Option<KeyedCell>,
    pub unavailable_workbooks: Vec<HtmlWorkbookUnavailable>,
}

/// A relevant source observation that did not become a usable canonical Claim.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HtmlWorkbookUnavailable {
    pub at: String,
    pub sha256: String,
    pub reason: String,
}

#[derive(Debug, Clone)]
pub struct HtmlWorkbookComparisons {
    issuer: String,
    html_claims_digest: Digest32,
    rows: Vec<HtmlWorkbookComparison>,
}

#[derive(Clone, Copy)]
struct Metric {
    field: &'static str,
    unit: &'static str,
    company: &'static str,
    sold: Option<(&'static str, &'static str)>,
}

fn metric(claim: &KeyedCell) -> Option<Metric> {
    let (field, unit, company, sold) = match claim.key.line.label.as_str() {
        "html:aisc_usd_per_oz_sold" => (
            "aisc_usd_per_oz",
            "usd_per_oz",
            "Total Gold",
            Some((SOLD, "koz")),
        ),
        "html:gold_sales_koz" => (SOLD, "koz", "Total Gold", None),
        "html:aisc_usd_per_lb_sold" => (
            "aisc_usd_per_lb",
            "usd_per_lb",
            "Total Copper",
            Some((COPPER_SOLD, "kt")),
        ),
        "html:c1_usd_per_lb_sold" => (
            "c1_usd_per_lb",
            "usd_per_lb",
            "Total Copper",
            Some((COPPER_SOLD, "kt")),
        ),
        "html:copper_production_kt" => (
            if claim.key.ownership_basis == OwnershipBasis::Consolidated100 {
                "cu_prod_100_kt"
            } else {
                "cu_prod_attr_kt"
            },
            "kt",
            "Total Copper",
            None,
        ),
        "html:copper_sales_kt" => (COPPER_SOLD, "kt", "Total Copper", None),
        _ => return None,
    };
    Some(Metric {
        field,
        unit,
        company,
        sold,
    })
}

fn subject<'a>(profile: &'a IssuerProfile, printed: &'a str) -> &'a str {
    profile
        .shares
        .iter()
        .find(|s| s.label == printed)
        .map_or(printed, |s| s.subject.as_str())
}

/// Keep refused competing observations before counting surviving canonical Claims.
/// Reader refusals use the source cell's own labels, never a neighboring value's context.
fn unavailable_workbooks(
    profile: &IssuerProfile,
    sources: &crate::citation::Sources<'_>,
    reads: &[(String, MineStatsRead)],
    refusals: &[mine_stats::CellRefusal],
    html: &KeyedCell,
    metric: Metric,
) -> Vec<HtmlWorkbookUnavailable> {
    let key = &html.key;
    let mut unavailable = Vec::new();
    for (file, read) in reads {
        let loaded = sources[file.as_str()];
        if loaded.quarter != key.reporting_vintage.release {
            continue;
        }
        let sha256 = Digest32(loaded.workbook.sha256).to_hex();
        for raw in &read.values {
            let label = profile
                .mine_stats_label_aliases
                .iter()
                .find(|a| a.label == raw.label && a.holds_for(&loaded.quarter))
                .map_or(raw.label.as_str(), |a| a.reads_as.as_str())
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ")
                .to_lowercase();
            let subject = subject(profile, &raw.site);
            if raw.view != mine_stats::View::Summary
                || (label != metric.field && metric.sold.is_none_or(|(field, _)| label != field))
                || key::parse_period_code(&raw.period) != Some(key.valid_period)
                || subject != key.subject
                || key::scope_for(profile, subject, &loaded.quarter) != key.scope
            {
                continue;
            }
            let at = format!("{file}:{}!{}", raw.sheet, raw.cell);
            for refusal in refusals.iter().filter(|r| r.locator == at) {
                unavailable.push(HtmlWorkbookUnavailable {
                    at: at.clone(),
                    sha256: sha256.clone(),
                    reason: refusal.reason.clone(),
                });
            }
        }
        for refusal in &read.refusals {
            let Some((sheet, cell)) = refusal
                .locator
                .strip_prefix(&format!("{}:", loaded.quarter))
                .and_then(|s| s.rsplit_once('!'))
            else {
                continue;
            };
            for wanted in std::iter::once(metric.field).chain(metric.sold.map(|(field, _)| field)) {
                let Ok((_, period, labels)) = summary_cell_labels(loaded, sheet, cell, wanted)
                else {
                    continue;
                };
                let printed = mine_stats::site_name(&labels[0].text);
                let subject = subject(profile, &printed);
                if period == key.valid_period
                    && subject == key.subject
                    && key::scope_for(profile, subject, &loaded.quarter) == key.scope
                {
                    unavailable.push(HtmlWorkbookUnavailable {
                        at: format!("{file}:{sheet}!{cell}"),
                        sha256: sha256.clone(),
                        reason: refusal.reason.clone(),
                    });
                }
            }
        }
    }
    unavailable.sort_by(|a, b| (&a.at, &a.reason).cmp(&(&b.at, &b.reason)));
    unavailable.dedup();
    unavailable
}

fn number(claim: &KeyedCell) -> Result<Decimal, &'static str> {
    let PublicValue::Number {
        displayed: Ok(text),
        under_status: None,
        ..
    } = &claim.claim.value
    else {
        return Err("unusable_numeric_assertion");
    };
    match parse_token(text).map_err(|_| "display_not_decimal")? {
        Token::Point(point) => Ok(point),
        _ => Err("display_not_decimal"),
    }
}

fn not_published(a: &PublicValue, b: &PublicValue) -> bool {
    matches!(
        (a, b),
        (PublicValue::Nil { .. }, PublicValue::Nil { .. })
            | (
                PublicValue::NotApplicable { .. },
                PublicValue::NotApplicable { .. }
            )
    )
}

fn source_claim(
    html: &HtmlClaimsReport,
    observation: &HtmlClaim,
    profile: &IssuerProfile,
) -> Result<(), Refusal> {
    let cell = &observation.cell;
    let sources: Vec<_> = html
        .sources
        .iter()
        .filter(|s| {
            s.sha256 == cell.key.reporting_vintage.file_sha256
                && cell.locator == format!("{}:{}", s.file, observation.value_source.anchor.locator)
        })
        .collect();
    let [source] = sources.as_slice() else {
        return Err(invalid("comparison HTML Claim needs one selected source"));
    };
    if html.issuer != profile.issuer
        || cell.key.issuer != profile.issuer
        || !profile.html_sources.contains(source)
        || source.release != cell.key.reporting_vintage.release
        || cell.claim.check_id().is_err()
        || cell.claim.value_tag() != key::canonical_value_tag(&cell.key, &cell.claim.value)
        || cell.claim.metric_key != cell.key.line.label
        || !cell
            .claim
            .anchors
            .contains(&observation.value_source.anchor)
        || Digest32(observation.value_source.anchor.artifact_sha256).to_hex() != source.sha256
        || Digest32(observation.mapping_source.artifact_sha256).to_hex() != html.definitions_sha256
        || observation.mapping_source.artifact_path != html.definitions_path
        || !cell.claim.anchors.contains(&observation.mapping_source)
        || observation.interpretations.iter().any(|i| {
            !cell.claim.anchors.contains(&i.source.anchor)
                || Digest32(i.source.anchor.artifact_sha256).to_hex() != source.sha256
        })
    {
        return Err(invalid(format!(
            "{} differs from its canonical HTML source Claim",
            cell.locator
        )));
    }
    Ok(())
}

fn raw<'a>(
    loaded: &LoadedSource,
    read: &'a MineStatsRead,
    cell: &KeyedCell,
) -> Result<&'a MineStatsValue, &'static str> {
    let rows: Vec<_> = read
        .values
        .iter()
        .filter(|r| format!("{}:{}!{}", loaded.file_name, r.sheet, r.cell) == cell.locator)
        .collect();
    match rows.as_slice() {
        [raw] => Ok(raw),
        _ => Err("ambiguous_source_observation"),
    }
}

fn evidence(
    row: &mut HtmlWorkbookComparison,
    metric: Metric,
    sources: &crate::citation::Sources<'_>,
    reads: &BTreeMap<&str, &MineStatsRead>,
    canonical: &[KeyedCell],
) -> Result<(), &'static str> {
    let [cell] = row.workbooks.as_slice() else {
        return Err("ambiguous_workbook_counterpart");
    };
    let (loaded, _, _, _) = crate::citation::resolve(sources, &cell.locator, false)
        .map_err(|_| "invalid_workbook_locator")?;
    let read = reads
        .get(loaded.file_name.as_str())
        .ok_or("missing_workbook_read")?;
    let value = raw(loaded, read, cell)?;
    let (block, labels) =
        summary_labels(loaded, value, metric.field).map_err(|_| "incompatible_workbook_labels")?;
    row.labels = labels;
    if let Some((sold, sold_unit)) = metric.sold {
        let denominator: Vec<_> = canonical
            .iter()
            .filter(|c| {
                c.key.issuer == cell.key.issuer
                    && c.key.subject == cell.key.subject
                    && c.key.scope == cell.key.scope
                    && c.key.valid_period == cell.key.valid_period
                    && c.key.reporting_vintage == cell.key.reporting_vintage
                    && c.key.line.label == format!("summary:{sold}")
            })
            .collect();
        let [denominator] = denominator.as_slice() else {
            return Err("missing_or_ambiguous_sold_context");
        };
        let den_raw = raw(loaded, read, denominator)?;
        let (den_block, den_labels) =
            summary_labels(loaded, den_raw, sold).map_err(|_| "incompatible_sold_context")?;
        if den_raw.sheet != value.sheet
            || den_block != block
            || fmine_io::xlsx::parse_a1_ref(&den_raw.cell).map(|x| x.0)
                != fmine_io::xlsx::parse_a1_ref(&value.cell).map(|x| x.0)
            || denominator.key.unit != sold_unit
            || SeriesOwnershipBasis::from(denominator.key.ownership_basis)
                != SeriesOwnershipBasis::from(cell.key.ownership_basis)
        {
            return Err("incompatible_sold_context");
        }
        if let Some(mut label) = den_labels.into_iter().find(|l| l.role == "metric") {
            label.role = "sold_metric";
            row.labels.push(label);
        }
        row.denominator_claim = Some((*denominator).clone());
    }
    row.labels
        .sort_by(|a, b| (&a.role, &a.at).cmp(&(&b.role, &b.at)));
    Ok(())
}

fn classify(
    row: &HtmlWorkbookComparison,
    metric: Metric,
) -> Result<HtmlWorkbookState, &'static str> {
    let [workbook] = row.workbooks.as_slice() else {
        return Err(if row.workbooks.is_empty() {
            "missing_workbook_counterpart"
        } else {
            "ambiguous_workbook_counterpart"
        });
    };
    let html = &row.html.cell;
    if html.key.unit != metric.unit || workbook.key.unit != metric.unit {
        return Err("unit_mismatch");
    }
    if html.key.scope == Scope::Company {
        let owner: Vec<_> = row
            .html
            .interpretations
            .iter()
            .filter(|i| i.role == "ownership")
            .collect();
        if html.key.subject != metric.company
            || owner.len() != 1
            || !company_ownership(&owner[0].source.text)
            || html.key.ownership_basis != OwnershipBasis::Unprinted
            || workbook.key.ownership_basis != OwnershipBasis::Unprinted
        {
            return Err("company_ownership_mismatch");
        }
    } else if !matches!(html.key.scope, Scope::Site | Scope::JointVenture)
        || html.key.ownership_basis == OwnershipBasis::Unprinted
        || SeriesOwnershipBasis::from(html.key.ownership_basis)
            != SeriesOwnershipBasis::from(workbook.key.ownership_basis)
    {
        return Err("ownership_mismatch");
    }
    if not_published(&html.claim.value, &workbook.claim.value) {
        return Ok(HtmlWorkbookState::NotPublished);
    }
    let state = compare(number(html)?, number(workbook)?).map_err(|_| "rounding_overflow")?;
    Ok(match state {
        CompanyWorkbookState::Equal => HtmlWorkbookState::Equal,
        CompanyWorkbookState::RoundingOverlap => HtmlWorkbookState::RoundingOverlap,
        CompanyWorkbookState::Different => HtmlWorkbookState::Different,
    })
}

/// Compare byte-checked HTML observations with the canonical workbook population.
/// The HTML report normally comes from html::run; mappings and HTML bytes are not reread here.
pub fn compare_workbooks(
    profile: &IssuerProfile,
    sources: &[LoadedSource],
    reads: &[(String, MineStatsRead)],
    claims: &[KeyedCell],
    html: &HtmlClaimsReport,
) -> Result<HtmlWorkbookComparisons, Refusal> {
    if html.issuer != profile.issuer
        || html.claims_digest != key::claims_digest(html.claims.iter().map(|c| &c.cell))
    {
        return Err(invalid(
            "comparison HTML receipt differs from its issuer or Claim projection",
        ));
    }
    let vocabulary: BTreeSet<_> = profile.mine_stats_labels.iter().cloned().collect();
    let mut source_index = BTreeMap::new();
    let mut checked_reads = Vec::new();
    for loaded in sources.iter().filter(|s| s.kind == SourceKind::MineStats) {
        if source_index
            .insert(loaded.file_name.as_str(), loaded)
            .is_some()
        {
            return Err(invalid("duplicate comparison workbook source"));
        }
        validate_source(profile, loaded)?;
        let fresh = mine_stats::read_mine_stats(
            &loaded.workbook,
            &loaded.quarter,
            (!vocabulary.is_empty()).then_some(&vocabulary),
        )?;
        let supplied: Vec<_> = reads
            .iter()
            .filter(|(file, _)| file == &loaded.file_name)
            .collect();
        if supplied.len() != 1 || supplied[0].1 != fresh {
            return Err(invalid(format!(
                "{} differs from its comparison source extraction",
                loaded.file_name
            )));
        }
        checked_reads.push((loaded.file_name.clone(), fresh));
    }
    let canonical = key::mine_stats::build_claims(profile, sources, &checked_reads);
    let read_index: BTreeMap<_, _> = checked_reads
        .iter()
        .map(|(file, read)| (file.as_str(), read))
        .collect();
    let mut rows = Vec::new();
    for observation in &html.claims {
        source_claim(html, observation, profile)?;
        let mut row = HtmlWorkbookComparison {
            html: observation.clone(),
            workbooks: Vec::new(),
            state: HtmlWorkbookState::Unavailable,
            reason: Some("unsupported_metric"),
            labels: Vec::new(),
            denominator_claim: None,
            unavailable_workbooks: Vec::new(),
        };
        if let Some(metric) = metric(&observation.cell) {
            let key = &observation.cell.key;
            row.workbooks = canonical
                .claims
                .iter()
                .filter(|c| {
                    c.key.issuer == key.issuer
                        && c.key.subject == key.subject
                        && c.key.scope == key.scope
                        && c.key.valid_period == key.valid_period
                        && c.key.reporting_vintage.release == key.reporting_vintage.release
                        && c.key.line.label == format!("summary:{}", metric.field)
                })
                .cloned()
                .collect();
            for candidate in &row.workbooks {
                let supplied: Vec<_> = claims
                    .iter()
                    .filter(|c| c.locator == candidate.locator)
                    .collect();
                if supplied.len() != 1 || supplied[0] != candidate {
                    return Err(invalid(format!(
                        "{} differs from its existing canonical comparison Claim",
                        candidate.locator
                    )));
                }
            }
            row.unavailable_workbooks = unavailable_workbooks(
                profile,
                &source_index,
                &checked_reads,
                &canonical.refusals,
                &observation.cell,
                metric,
            );
            let outcome = if !row.unavailable_workbooks.is_empty() {
                Err("unusable_workbook_candidate")
            } else if row.workbooks.len() == 1 {
                evidence(
                    &mut row,
                    metric,
                    &source_index,
                    &read_index,
                    &canonical.claims,
                )
                .and_then(|()| classify(&row, metric))
            } else {
                Err(if row.workbooks.is_empty() {
                    "missing_workbook_counterpart"
                } else {
                    "ambiguous_workbook_counterpart"
                })
            };
            if let Some(denominator) = &row.denominator_claim {
                let supplied: Vec<_> = claims
                    .iter()
                    .filter(|c| c.locator == denominator.locator)
                    .collect();
                if supplied.len() != 1 || supplied[0] != denominator {
                    return Err(invalid(format!(
                        "{} differs from its existing denominator Claim",
                        denominator.locator
                    )));
                }
            }
            match outcome {
                Ok(state) => {
                    row.state = state;
                    row.reason = None;
                }
                Err(reason) => row.reason = Some(reason),
            }
        }
        rows.push(row);
    }
    rows.sort_by(|a, b| {
        (&a.html.cell.key, &a.html.definition_id).cmp(&(&b.html.cell.key, &b.html.definition_id))
    });
    Ok(HtmlWorkbookComparisons {
        issuer: profile.issuer.clone(),
        html_claims_digest: html.claims_digest,
        rows,
    })
}

impl HtmlWorkbookComparisons {
    #[must_use]
    pub fn rows(&self) -> &[HtmlWorkbookComparison] {
        &self.rows
    }

    fn body_json(&self) -> String {
        let limitation = if self.rows.iter().any(|row| {
            metric(&row.html.cell).is_some_and(|metric| metric.company == "Total Copper")
        }) {
            NATIVE_METALS_LIMITATION
        } else {
            LIMITATION
        };
        let rows = self
            .rows
            .iter()
            .map(|row| {
                let cell = &row.html.cell;
                let workbooks = row
                    .workbooks
                    .iter()
                    .map(KeyedCell::to_json)
                    .collect::<Vec<_>>()
                    .join(",");
                let labels = row
                    .labels
                    .iter()
                    .map(|l| {
                        format!(
                            "{{\"role\":{},\"at\":{},\"sha256\":{},\"text\":{}}}",
                            js(l.role),
                            js(&l.at),
                            js(&l.sha256),
                            js(&l.text)
                        )
                    })
                    .collect::<Vec<_>>()
                    .join(",");
                let unavailable = row
                    .unavailable_workbooks
                    .iter()
                    .map(|r| {
                        format!(
                            "{{\"at\":{},\"sha256\":{},\"reason\":{}}}",
                            js(&r.at),
                            js(&r.sha256),
                            js(&r.reason)
                        )
                    })
                    .collect::<Vec<_>>()
                    .join(",");
                format!(
                    "{{\"html_claim_id\":{},\"html_at\":{},\"html_sha256\":{},\"subject\":{},\"period\":{},\"release\":{},\"metric\":{},\"state\":{},\"reason\":{},\"html_value\":{},\"workbook_claims\":[{workbooks}],\"labels\":[{labels}],\"unavailable_workbooks\":[{unavailable}],\"denominator_claim\":{}}}",
                    js(&cell.claim.claim_id.to_string()),
                    js(&cell.locator),
                    js(&cell.key.reporting_vintage.file_sha256),
                    js(&cell.key.subject),
                    js(&cell.key.valid_period.code()),
                    js(&cell.key.reporting_vintage.release),
                    js(&cell.key.line.label),
                    js(row.state.as_str()),
                    row.reason.map_or_else(|| "null".into(), js),
                    js(key::raw_token(&cell.claim.value)),
                    row.denominator_claim
                        .as_ref()
                        .map_or_else(|| "null".into(), KeyedCell::to_json)
                )
            })
            .collect::<Vec<_>>()
            .join(",");
        format!(
            "{{\"schema\":{},\"rules_version\":{},\"issuer\":{},\"limitations\":{},\"html_claims_digest\":{},\"rows\":[{rows}]}}",
            js(SCHEMA),
            js(RULES_VERSION),
            js(&self.issuer),
            js(limitation),
            js(&self.html_claims_digest.to_hex())
        )
    }

    #[must_use]
    pub fn digest(&self) -> Digest32 {
        blake3_hash(self.body_json().as_bytes())
    }

    #[must_use]
    pub fn to_json(&self) -> String {
        let mut body = self.body_json();
        let digest = blake3_hash(body.as_bytes()).to_hex();
        body.pop();
        format!("{body},\"digest\":{}}}", js(&digest))
    }
}
