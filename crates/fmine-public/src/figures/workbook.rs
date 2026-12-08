//! Original annual company assertions compared at printed precision, with source-label evidence.
//! A company attributable perimeter is not a scalar ownership share. Source Claim keys stay unchanged.

use std::collections::{BTreeMap, BTreeSet};

use fmine_core::hash::Digest32;
use fmine_evidence::Refusal;
use fmine_io::xlsx::{CellValue, Sheet, col_index_to_letters, parse_a1_ref};
use fmine_numerics::exact_feas::Rat;
use fmine_registry::transcriptions::{Decimal, Token, parse_token};

use super::{CompanyFigure, decimal, invalid};
use crate::key::{self, KeyedCell, OwnershipBasis, PeriodKind, PublicValue, Scope};
use crate::mine_stats::{self, MineStatsRead, MineStatsValue, View};
use crate::sources::{IssuerProfile, SourceKind};
use crate::{LoadedSource, js};

const SOLD: &str = "au_sold_attr_koz";
pub const RULE: &str = "original_fy_company_printed_comparison/1";
pub const LIMITATION: &str = "Compares the quotation's printed point with the original full-year Mine Stats company assertion in the unchanged source unit. Closed half-displayed-step overlap is only a possible rounding explanation; touching endpoints establish no rounding convention. Source ownership keys stay unchanged; attributable company coverage comes from the cited sold header, not a single ownership fraction. Later comparative vintages are never substituted. No check establishes issuer truth, completeness or human sign-off.";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CompanyWorkbookState {
    Equal,
    RoundingOverlap,
    Different,
}

impl CompanyWorkbookState {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Equal => "equal",
            Self::RoundingOverlap => "rounding_overlap",
            Self::Different => "different",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompanyWorkbookLabel {
    pub role: &'static str,
    pub at: String,
    pub sha256: String,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct CompanyWorkbookCheck {
    pub state: CompanyWorkbookState,
    pub claim: KeyedCell,
    pub displayed: String,
    pub labels: Vec<CompanyWorkbookLabel>,
    /// For AISC, the same company row's sold assertion supplies the attributable denominator label.
    /// Its numeric amount is not an input to a recomputation of the issuer's rate.
    pub denominator_claim: Option<KeyedCell>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompanyWorkbookExclusion {
    pub claim_id: String,
    pub at: String,
    pub sha256: String,
    pub period: String,
    pub release: String,
    pub reason: &'static str,
}

#[derive(Debug, Clone)]
pub(super) struct CompanyWorkbookSource {
    pub file: String,
    sha256: String,
    release: String,
    url: String,
    url_basis: String,
    bytes: u64,
}

impl CompanyWorkbookSource {
    pub(super) fn to_json(&self) -> String {
        format!(
            "{{\"file\":{},\"sha256\":{},\"kind\":\"mine_stats\",\"release\":{},\"url\":{},\"url_basis\":{},\"bytes\":{}}}",
            js(&self.file),
            js(&self.sha256),
            js(&self.release),
            js(&self.url),
            js(&self.url_basis),
            js(&self.bytes.to_string())
        )
    }
}

fn source(
    profile: &IssuerProfile,
    source: &LoadedSource,
) -> Result<CompanyWorkbookSource, Refusal> {
    let registered: Vec<_> = profile
        .sources
        .iter()
        .filter(|r| r.file_name == source.file_name)
        .collect();
    let [registered] = registered.as_slice() else {
        return Err(invalid(format!(
            "{} needs one registered company workbook",
            source.file_name
        )));
    };
    let hash = Digest32(source.workbook.sha256).to_hex();
    if registered.kind != SourceKind::MineStats
        || source.kind != registered.kind
        || source.quarter != registered.quarter
        || source.bytes != registered.bytes
        || hash != registered.sha256_hex
        || source.url != registered.url
        || source.url_basis != registered.url_basis
        || std::path::Path::new(&source.workbook.artifact_path)
            .file_name()
            .and_then(|s| s.to_str())
            != Some(source.file_name.as_str())
    {
        return Err(invalid(format!(
            "{} differs from its registered company workbook",
            source.file_name
        )));
    }
    Ok(CompanyWorkbookSource {
        file: source.file_name.clone(),
        sha256: hash,
        release: source.quarter.clone(),
        url: source.url.clone(),
        url_basis: source.url_basis.clone(),
        bytes: source.bytes,
    })
}

/// Verify the existing registered workbook identity without changing its source representation.
pub(crate) fn validate_source(
    profile: &IssuerProfile,
    source: &LoadedSource,
) -> Result<(), Refusal> {
    self::source(profile, source).map(|_| ())
}

fn raw_text(sheet: &Sheet, row: u32, column: u32) -> Option<String> {
    let cell = sheet.cell(row, column)?;
    match &cell.value {
        CellValue::Text(text) | CellValue::Placeholder(text) => Some(text.clone()),
        CellValue::Number(_) => cell.number_text.clone(),
        CellValue::FormulaError(_) => None,
    }
}

fn collapse(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn label(
    source: &LoadedSource,
    sheet: &Sheet,
    row: u32,
    column: u32,
    role: &'static str,
) -> Result<CompanyWorkbookLabel, Refusal> {
    let at = format!(
        "{}:{}!{}{row}",
        source.file_name,
        sheet.name,
        col_index_to_letters(column)
    );
    let text = raw_text(sheet, row, column)
        .ok_or_else(|| invalid(format!("{at} lacks its company {role} label")))?;
    Ok(CompanyWorkbookLabel {
        role,
        at,
        sha256: Digest32(source.workbook.sha256).to_hex(),
        text,
    })
}

fn sold_header(text: &str) -> bool {
    let (text, _) = mine_stats::strip_footnote(&collapse(text));
    matches!(
        text.to_lowercase().as_str(),
        "gold sold (000s ozs attributable share)" | "gold sold (000s oz attributable share)"
    )
}

fn note(text: &str) -> &str {
    let text = text.trim_start();
    if let Some(rest) = text.strip_prefix('(')
        && let Some((digits, rest)) = rest.split_once(')')
        && !digits.is_empty()
        && digits.bytes().all(|b| b.is_ascii_digit())
    {
        return rest.trim_start();
    }
    text.trim_start_matches(|c: char| c.is_ascii_digit())
        .trim_start()
}

fn aisc_header(text: &str) -> bool {
    let text = collapse(text).to_lowercase();
    let Some(rest) = text.strip_prefix("all-in sustaining costs") else {
        return false;
    };
    let Some(rest) = note(rest).strip_prefix("($/oz)") else {
        return false;
    };
    matches!(note(rest), "" | "per ounce sold" | "per sold ounce")
}

fn copper_header(text: &str, metric: &str) -> bool {
    let (text, _) = mine_stats::strip_footnote(&collapse(text));
    let text = text.to_lowercase();
    let (name, rate) = match metric {
        "aisc_usd_per_lb" => ("all-in sustaining costs", true),
        "c1_usd_per_lb" => ("c1 cash costs", true),
        "cu_prod_100_kt" | "cu_prod_attr_kt" => ("copper produced", false),
        "cu_sold_attr_kt" => ("copper sold", false),
        _ => return false,
    };
    let Some(rest) = text.strip_prefix(name) else {
        return false;
    };
    if rate {
        let Some(rest) = note(rest).strip_prefix("($/lb)") else {
            return false;
        };
        let rest = note(rest);
        return rest.is_empty()
            || ["per pound sold", "per sold pound"].iter().any(|suffix| {
                rest.strip_prefix(suffix)
                    .is_some_and(|tail| note(tail).is_empty())
            });
    }
    let Some(basis) = note(rest)
        .strip_prefix('(')
        .and_then(|s| s.strip_suffix(')'))
        .and_then(|s| {
            s.strip_prefix("kt ")
                .or_else(|| s.strip_prefix("thousands of tonnes "))
        })
    else {
        return false;
    };
    if metric == "cu_prod_100_kt" {
        matches!(basis, "100%" | "100% basis")
    } else {
        matches!(basis, "attributable" | "attributable share")
    }
}

/// Locate the actual ancestor block and the year governing this contiguous group of metric columns.
pub(crate) fn summary_labels(
    source: &LoadedSource,
    raw: &MineStatsValue,
    metric: &str,
) -> Result<(u32, Vec<CompanyWorkbookLabel>), Refusal> {
    let (block, period, labels) = summary_cell_labels(source, &raw.sheet, &raw.cell, metric)?;
    if raw.view != View::Summary
        || period.code() != raw.period
        || labels[0].text.trim() != raw.site_raw
        || mine_stats::site_name(&labels[0].text) != raw.site
        || labels[1].text != raw.label_as_printed
        || collapse(&labels[2].text) != raw.period_label
    {
        return Err(invalid(format!(
            "{} differs from its extracted summary labels or period",
            raw.locator
        )));
    }
    Ok((block, labels))
}

/// Resolve printed context even when a data cell's value was refused by the raw reader.
/// This never supplies a substitute numeric observation or a Claim.
pub(crate) fn summary_cell_labels(
    source: &LoadedSource,
    sheet_name: &str,
    cell: &str,
    metric: &str,
) -> Result<(u32, key::Period, Vec<CompanyWorkbookLabel>), Refusal> {
    let (row, column) = parse_a1_ref(cell).ok_or_else(|| invalid("invalid company value cell"))?;
    let sheet = source
        .workbook
        .sheet(sheet_name)
        .ok_or_else(|| invalid("company summary sheet absent"))?;
    if !matches!(sheet_name, "QTD" | "YTD") {
        return Err(invalid(format!(
            "{sheet_name}!{cell} is not a visible Mine Stats summary"
        )));
    }
    let block = sheet
        .cells_by_coord
        .range(..(row, 0))
        .rev()
        .filter(|((_, c), _)| *c == 1)
        .find_map(|((r, _), _)| {
            raw_text(sheet, *r, 1)
                .filter(|t| t.trim().starts_with("For the"))
                .map(|_| *r)
        })
        .ok_or_else(|| {
            invalid(format!(
                "{sheet_name}!{cell} lacks an explicit ancestor block"
            ))
        })?;
    if row <= block + 1 || column < 2 {
        return Err(invalid("summary context requires a data cell"));
    }
    let period = label(source, sheet, block, 1, "period")?;
    let subject = label(source, sheet, row, 1, "subject")?;
    let metric_label = label(source, sheet, block + 1, column, "metric")?;
    let supported = match metric {
        SOLD => sold_header(&metric_label.text),
        "aisc_usd_per_oz" => aisc_header(&metric_label.text),
        _ => copper_header(&metric_label.text, metric),
    };
    if !supported {
        return Err(invalid(format!(
            "{} does not establish the quoted metric and attributable sold denominator",
            metric_label.at
        )));
    }
    let mut year_column = None;
    let mut previous = 0_u32;
    for (&(_, c), _) in sheet
        .cells_by_coord
        .range((block + 1, 2)..=(block + 1, column))
    {
        if previous.checked_add(1) != Some(c)
            || raw_text(sheet, block, c).is_some_and(|t| !t.trim().is_empty())
        {
            year_column = sheet
                .cell(block, c)
                .filter(|cell| matches!(cell.value, CellValue::Number(_)))
                .and_then(|cell| cell.number_text.as_deref())
                .filter(|year| year.len() == 4 && year.bytes().all(|b| b.is_ascii_digit()))
                .map(|_| c);
        }
        previous = c;
        if raw_text(sheet, block + 1, c).is_none_or(|t| t.trim().is_empty()) {
            year_column = None;
        }
    }
    let year = label(
        source,
        sheet,
        block,
        year_column.ok_or_else(|| invalid("company column has no controlling year"))?,
        "year",
    )?;
    let parsed = key::parse_period_header(&collapse(&period.text), &year.text)
        .ok_or_else(|| invalid(format!("{} does not establish the summary period", year.at)))?;
    Ok((block, parsed, vec![subject, metric_label, period, year]))
}

fn labels(
    source: &LoadedSource,
    raw: &MineStatsValue,
    metric: &str,
) -> Result<(u32, Vec<CompanyWorkbookLabel>), Refusal> {
    if raw.sheet != "YTD"
        || raw.months != 12
        || raw.site != "Total Gold"
        || key::parse_ownership(&raw.site_raw).map_err(|e| invalid(e.to_string()))?
            != OwnershipBasis::Unprinted
        || raw.period_label.trim_end_matches(',').to_lowercase()
            != "for the twelve months ended december 31"
    {
        return Err(invalid(format!(
            "{} is not an unscaled full-year Total Gold summary",
            raw.locator
        )));
    }
    summary_labels(source, raw, metric)
}

fn point(text: &str) -> Result<Decimal, Refusal> {
    match parse_token(text).map_err(invalid)? {
        Token::Point(point) => Ok(point),
        _ => Err(invalid("company workbook comparison needs a printed point")),
    }
}

fn printed(point: Decimal) -> Result<(Rat, Rat), Refusal> {
    let denominator = 10_i128
        .checked_pow(point.scale)
        .ok_or_else(|| invalid("company printed precision overflows"))?;
    let half = denominator
        .checked_mul(2)
        .ok_or_else(|| invalid("company printed precision overflows"))?;
    Ok((
        Rat::new(point.mantissa, denominator).map_err(|e| invalid(e.to_string()))?,
        Rat::new(1, half).map_err(|e| invalid(e.to_string()))?,
    ))
}

pub(crate) fn compare(quote: Decimal, workbook: Decimal) -> Result<CompanyWorkbookState, Refusal> {
    let (quote, qhalf) = printed(quote)?;
    let (workbook, whalf) = printed(workbook)?;
    let delta = quote
        .checked_sub(workbook)
        .map_err(|e| invalid(e.to_string()))?;
    if delta.signum() == 0 {
        return Ok(CompanyWorkbookState::Equal);
    }
    let width = qhalf
        .checked_add(whalf)
        .map_err(|e| invalid(e.to_string()))?;
    let lower = delta
        .checked_sub(width)
        .map_err(|e| invalid(e.to_string()))?;
    let upper = delta
        .checked_add(width)
        .map_err(|e| invalid(e.to_string()))?;
    Ok(if lower.signum() <= 0 && upper.signum() >= 0 {
        CompanyWorkbookState::RoundingOverlap
    } else {
        CompanyWorkbookState::Different
    })
}

fn displayed(claim: &KeyedCell) -> Result<&str, Refusal> {
    match &claim.claim.value {
        PublicValue::Number {
            displayed: Ok(text),
            under_status: None,
            ..
        } => Ok(text),
        _ => Err(invalid(format!(
            "{} is not an unqualified displayed company number",
            claim.locator
        ))),
    }
}

fn claim(
    profile: &IssuerProfile,
    source: &LoadedSource,
    raw: &MineStatsValue,
    supplied: &[KeyedCell],
) -> Result<KeyedCell, Refusal> {
    let expected = key::from_mine_stats(profile, &source.workbook, &source.quarter, raw)
        .map_err(|e| invalid(e.to_string()))?;
    let matches: Vec<_> = supplied
        .iter()
        .filter(|cell| cell.locator == expected.locator)
        .collect();
    let [found] = matches.as_slice() else {
        return Err(invalid(format!(
            "{} needs one canonical company Claim",
            expected.locator
        )));
    };
    if **found != expected
        || found.claim.check_id().is_err()
        || found.claim.value_tag() != key::canonical_value_tag(&found.key, &found.claim.value)
        || found.key.scope != Scope::Company
        || found.key.subject != "Total Gold"
        || found.key.ownership_basis != OwnershipBasis::Unprinted
    {
        return Err(invalid(format!(
            "{} differs from its canonical company Claim",
            expected.locator
        )));
    }
    Ok(expected)
}

pub(super) fn attach(
    profile: &IssuerProfile,
    sources: &[LoadedSource],
    reads: &[(String, MineStatsRead)],
    claims: &[KeyedCell],
    figures: &mut [CompanyFigure],
) -> Result<Vec<CompanyWorkbookSource>, Refusal> {
    let vocabulary: BTreeSet<_> = profile.mine_stats_labels.iter().cloned().collect();
    let mut checked = Vec::new();
    let mut names = BTreeSet::new();
    for source in sources
        .iter()
        .filter(|source| source.kind == SourceKind::MineStats)
    {
        if !names.insert(&source.file_name) {
            return Err(invalid("duplicate company source workbook"));
        }
        let read = mine_stats::read_mine_stats(
            &source.workbook,
            &source.quarter,
            (!vocabulary.is_empty()).then_some(&vocabulary),
        )?;
        let supplied: Vec<_> = reads
            .iter()
            .filter(|(file, _)| *file == source.file_name)
            .collect();
        if supplied.len() != 1 || supplied[0].1 != read {
            return Err(invalid(format!(
                "{} company read differs from its source extraction",
                source.file_name
            )));
        }
        checked.push((source, read));
    }
    let mut manifests = BTreeMap::new();
    for figure in figures {
        let metric = match figure.id.as_str() {
            "company_gold_aisc_usd_per_oz" => "aisc_usd_per_oz",
            "company_gold_sold_koz" => SOLD,
            _ => continue,
        };
        let Some(period) =
            key::parse_period_code(&figure.label.period).filter(|p| p.kind == PeriodKind::FullYear)
        else {
            continue;
        };
        let original = format!("{}Q4", period.year);
        let mut population = Vec::new();
        for (loaded, read) in &checked {
            for raw in read.values.iter().filter(|raw| {
                raw.view == View::Summary
                    && raw.site == "Total Gold"
                    && raw.period == figure.label.period
            }) {
                if loaded.quarter == original {
                    population.push((*loaded, raw));
                } else if raw.label == metric {
                    let canonical = claim(profile, loaded, raw, claims)?;
                    manifests.insert(loaded.file_name.clone(), source(profile, loaded)?);
                    figure.workbook_exclusions.push(CompanyWorkbookExclusion {
                        claim_id: canonical.claim.claim_id.to_string(),
                        at: canonical.locator,
                        sha256: canonical.key.reporting_vintage.file_sha256,
                        period: canonical.key.valid_period.code(),
                        release: canonical.key.reporting_vintage.release,
                        reason: "not_original_fy_release",
                    });
                }
            }
        }
        figure.workbook_exclusions.sort_by(|a, b| {
            (&a.release, &a.at, &a.claim_id).cmp(&(&b.release, &b.at, &b.claim_id))
        });
        if population.is_empty() {
            continue;
        }
        let selected: Vec<_> = population
            .iter()
            .filter(|(_, raw)| raw.label == metric)
            .collect();
        let [(loaded, raw)] = selected.as_slice() else {
            return Err(invalid(format!(
                "{} / {} needs one original company {metric} counterpart; found {}",
                figure.id,
                figure.label.period,
                selected.len()
            )));
        };
        let canonical = claim(profile, loaded, raw, claims)?;
        let unit = if metric == SOLD { "koz" } else { "usd_per_oz" };
        if canonical.key.unit != unit {
            return Err(invalid(format!(
                "{} has the wrong company unit",
                canonical.locator
            )));
        }
        let (block, mut evidence) = labels(loaded, raw, metric)?;
        let denominator_claim = if metric == SOLD {
            None
        } else {
            let denominator: Vec<_> = population
                .iter()
                .filter(|(source, value)| {
                    source.file_name == loaded.file_name
                        && value.sheet == raw.sheet
                        && value.label == SOLD
                })
                .collect();
            let [(den_source, den_raw)] = denominator.as_slice() else {
                return Err(invalid(format!(
                    "{} needs one same-block attributable sold denominator",
                    canonical.locator
                )));
            };
            let denominator = claim(profile, den_source, den_raw, claims)?;
            let (den_block, den_labels) = labels(den_source, den_raw, SOLD)?;
            if den_block != block
                || parse_a1_ref(&den_raw.cell).map(|x| x.0) != parse_a1_ref(&raw.cell).map(|x| x.0)
                || denominator.key.unit != "koz"
            {
                return Err(invalid(format!(
                    "{} uses a different company sold block",
                    canonical.locator
                )));
            }
            let mut sold_label = den_labels
                .into_iter()
                .find(|l| l.role == "metric")
                .ok_or_else(|| invalid("company sold header absent"))?;
            sold_label.role = "sold_metric";
            evidence.push(sold_label);
            Some(denominator)
        };
        let text = displayed(&canonical)?.to_string();
        let workbook_point = point(&text)?;
        if metric == SOLD && workbook_point.mantissa < 0 {
            return Err(invalid("company workbook sold amount is negative"));
        }
        let state = compare(figure.value, workbook_point)?;
        evidence.sort_by(|a, b| (&a.role, &a.at).cmp(&(&b.role, &b.at)));
        manifests.insert(loaded.file_name.clone(), source(profile, loaded)?);
        figure.workbook_check = Some(CompanyWorkbookCheck {
            state,
            claim: canonical,
            displayed: text,
            labels: evidence,
            denominator_claim,
        });
    }
    Ok(manifests.into_values().collect())
}

fn claim_json(claim: &KeyedCell) -> String {
    let value = match &claim.claim.value {
        PublicValue::Number {
            stored,
            displayed: Ok(text),
            ..
        } => point(text).map_or_else(
            |_| {
                format!(
                    "{{\"token\":{},\"at\":{},\"sha256\":{}}}",
                    js(stored),
                    js(&claim.locator),
                    js(&claim.key.reporting_vintage.file_sha256)
                )
            },
            |value| {
                format!(
                    "{{\"v\":{},\"at\":{},\"sha256\":{}}}",
                    decimal(value),
                    js(&claim.locator),
                    js(&claim.key.reporting_vintage.file_sha256)
                )
            },
        ),
        _ => format!(
            "{{\"token\":{},\"at\":{},\"sha256\":{}}}",
            js(key::raw_token(&claim.claim.value)),
            js(&claim.locator),
            js(&claim.key.reporting_vintage.file_sha256)
        ),
    };
    format!(
        "{{\"claim_id\":{},\"at\":{},\"sha256\":{},\"issuer\":{},\"subject\":{},\"period\":{},\"release\":{},\"metric\":{},\"unit\":{},\"scope\":\"company\",\"ownership_key\":\"unprinted\",\"label_as_printed\":{},\"stored\":{},\"value\":{value}}}",
        js(&claim.claim.claim_id.to_string()),
        js(&claim.locator),
        js(&claim.key.reporting_vintage.file_sha256),
        js(&claim.key.issuer),
        js(&claim.key.subject),
        js(&claim.key.valid_period.code()),
        js(&claim.key.reporting_vintage.release),
        js(&claim.key.line.label),
        js(&claim.key.unit),
        claim
            .label_as_printed
            .as_deref()
            .map_or_else(|| "null".into(), js),
        js(key::raw_token(&claim.claim.value))
    )
}

impl CompanyWorkbookCheck {
    #[must_use]
    pub fn to_json(&self) -> String {
        let labels = self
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
        format!(
            "{{\"state\":{},\"rule\":{},\"limitations\":{},\"displayed\":{},\"claim\":{},\"labels\":[{labels}],\"denominator_claim\":{}}}",
            js(self.state.as_str()),
            js(RULE),
            js(LIMITATION),
            js(&self.displayed),
            claim_json(&self.claim),
            self.denominator_claim
                .as_ref()
                .map_or_else(|| "null".into(), claim_json)
        )
    }
}

impl CompanyWorkbookExclusion {
    #[must_use]
    pub fn to_json(&self) -> String {
        format!(
            "{{\"claim_id\":{},\"at\":{},\"sha256\":{},\"period\":{},\"release\":{},\"reason\":{}}}",
            js(&self.claim_id),
            js(&self.at),
            js(&self.sha256),
            js(&self.period),
            js(&self.release),
            js(self.reason)
        )
    }
}
