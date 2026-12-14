//! Registered HTML cells projected into canonical public Claims (BD-057/BD-059).
//! Mappings name exact labels, not amounts or semantic overrides. Every interpretation keeps
//! its source cell and the mapping bytes that selected it; figures remain issuer assertions.

use std::collections::BTreeSet;
use std::io::Read;
use std::path::{Path, PathBuf};

use fmine_core::anchor::SourceAnchor;
use fmine_core::hash::{Digest32, sha256};
use fmine_evidence::{Refusal, RefusalCode};
use fmine_io::numtok::NumberToken;
use fmine_io::xlsx::parse_a1_ref;
use fmine_io::{HTML_MAX_BYTES, HtmlDocument, HtmlSourceCell};
use fmine_registry::sources::{HtmlSourceRow, is_date, parse_sources_registry};
use fmine_registry::toml_subset::{TomlField, TomlValue, parse_subset};

use crate::key::{
    KeyedCell, LineKey, NilReason, OwnershipBasis, PublicKey, PublicValue, Scope, ShareSource,
    StatusKind, Vintage, claims_digest, parse_period_code, parse_period_header, parse_sheet_period,
    public_claim_anchored, scope_for,
};
use crate::sources::IssuerProfile;

mod workbooks;
pub use workbooks::{
    HtmlWorkbookComparison, HtmlWorkbookComparisons, HtmlWorkbookState, HtmlWorkbookUnavailable,
    compare_workbooks,
};

pub const SCHEMA: &str = "fmine.html-claims.v1";
const MAX_DEFINITIONS_BYTES: usize = 1_048_576;
const MAX_CLAIMS: usize = 4096;
const ROLES: [&str; 5] = ["subject", "period", "metric", "unit", "ownership"];

/// An original cell and the requested slot, which may be covered by a merged origin.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HtmlCellCitation {
    pub anchor: SourceAnchor,
    pub requested_locator: String,
    pub byte_range: (usize, usize),
    pub text: String,
    pub row_span: usize,
    pub column_span: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HtmlInterpretation {
    pub role: &'static str,
    pub value: String,
    pub source: HtmlCellCitation,
}

#[derive(Debug, Clone, PartialEq)]
pub struct HtmlClaim {
    pub definition_id: String,
    pub cell: KeyedCell,
    pub value_source: HtmlCellCitation,
    pub interpretations: Vec<HtmlInterpretation>,
    pub mapping_source: SourceAnchor,
    /// Exact printed decimal and step, retained even if a registered status makes zero Nil.
    pub exact_number: Option<NumberToken>,
}

impl HtmlClaim {
    /// DESIGN: the printed company perimeter is attributable, but has no single scalar interest.
    /// A verified HTML projection supplies the labels; their anchors must remain in the original Claim.
    /// Bare `OwnershipBasis::Unprinted` cells never establish this interpretation.
    pub fn attributable_company(&self) -> Result<Option<&HtmlInterpretation>, Refusal> {
        let cell = &self.cell;
        if cell.key.scope != Scope::Company {
            return Ok(None);
        }
        cell.claim.check_id()?;
        let failure =
            || invalid("company ownership requires its original attributable HTML labels");
        let interpretation = |role| {
            let mut found = self.interpretations.iter().filter(|item| item.role == role);
            let first = found.next().ok_or_else(failure)?;
            if found.next().is_some() {
                return Err(failure());
            }
            Ok(first)
        };
        let owner = interpretation("ownership")?;
        let subject = interpretation("subject")?;
        let scope = interpretation("scope")?;
        let metric = interpretation("metric")?;
        let unit = interpretation("unit")?;
        if cell.key.ownership_basis != OwnershipBasis::Unprinted
            || cell.printed_basis != OwnershipBasis::Unprinted
            || !company_metric(&cell.key.subject, &cell.key.line.label)
            || !company_ownership(&owner.source.text)
            || owner.value != "attributable company perimeter; no single ownership fraction"
            || subject.source.text != cell.key.subject
            || subject.value != cell.key.subject
            || scope.source != subject.source
            || scope.value != format!("company (registered {})", cell.key.subject)
            || metric_unit(&metric.source.text, &unit.source.text)?
                != (cell.key.line.label.as_str(), cell.key.unit.as_str())
            || metric.value != cell.key.line.label
            || unit.value != cell.key.unit
            || cell.claim.metric_key != cell.key.line.label
            || cell.claim.value_tag()
                != crate::key::canonical_value_tag(&cell.key, &cell.claim.value)
            || !cell.claim.anchors.contains(&self.value_source.anchor)
            || !cell.claim.anchors.contains(&self.mapping_source)
            || [owner, subject, scope, metric, unit].iter().any(|item| {
                !cell.claim.anchors.contains(&item.source.anchor)
                    || item.source.anchor.artifact_sha256
                        != self.value_source.anchor.artifact_sha256
                    || item.source.anchor.artifact_path != self.value_source.anchor.artifact_path
            })
        {
            return Err(failure());
        }
        Ok(Some(owner))
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct HtmlClaimsReport {
    pub issuer: String,
    pub definitions_path: String,
    pub definitions_sha256: String,
    pub registry_sha256: String,
    pub as_of: Option<String>,
    /// Only mapped, eligible sources; all were opened and their bytes verified.
    pub sources: Vec<HtmlSourceRow>,
    /// Mapped sources dated after the cut. Their files were not opened or inspected.
    pub excluded_sources: Vec<HtmlSourceRow>,
    pub claims: Vec<HtmlClaim>,
    pub claims_digest: Digest32,
}

struct Mapping {
    id: String,
    file: String,
    table: usize,
    cell: String,
    accounting_close_cell: Option<String>,
    period_year: Option<(String, String)>,
    period_ending: Option<(String, String)>,
    period_month: Option<(String, String)>,
    labels: Vec<(String, String)>,
    line: usize,
}

fn invalid(detail: impl Into<String>) -> Refusal {
    Refusal::new(
        RefusalCode::SourceCellUnusable208,
        format!("HTML Claims: {}", detail.into()),
    )
}

fn only(fields: &[TomlField], allowed: impl Fn(&str) -> bool) -> Result<(), Refusal> {
    for field in fields {
        if !allowed(&field.key) {
            return Err(invalid(format!(
                "line {}: unknown field {}",
                field.line, field.key
            )));
        }
    }
    Ok(())
}

fn string(fields: &[TomlField], key: &str) -> Result<String, Refusal> {
    match fields.iter().find(|field| field.key == key) {
        Some(TomlField {
            value: TomlValue::Str(value),
            ..
        }) if !value.trim().is_empty()
            && value.len() <= 4096
            && !value.chars().any(char::is_control) =>
        {
            Ok(value.clone())
        }
        _ => Err(invalid(format!(
            "{key} must be a nonblank bounded string without controls"
        ))),
    }
}

fn coordinates(cell: &str) -> Result<(usize, usize), Refusal> {
    let Some((row, column)) = parse_a1_ref(cell) else {
        return Err(invalid(format!("{cell:?} must be one canonical A1 cell")));
    };
    if row == 0
        || row > 16_384
        || column == 0
        || column > 4096
        || format!("{}{row}", fmine_io::xlsx::col_index_to_letters(column)) != cell
    {
        return Err(invalid(format!(
            "{cell:?} is outside the bounded HTML grid"
        )));
    }
    Ok((row as usize, column as usize))
}

fn mappings(text: &str, issuer: &str, profile: &IssuerProfile) -> Result<Vec<Mapping>, Refusal> {
    let doc = parse_subset(text).map_err(|error| invalid(error.to_string()))?;
    only(&doc.top, |key| ["schema", "issuer"].contains(&key))?;
    if string(&doc.top, "schema")? != SCHEMA || string(&doc.top, "issuer")? != issuer {
        return Err(invalid(
            "mapping schema or issuer does not match the requested HTML Claims",
        ));
    }
    if doc.rows.is_empty() || doc.rows.len() > MAX_CLAIMS {
        return Err(invalid("mappings require 1..4096 [[claim]] rows"));
    }
    let mut ids = BTreeSet::new();
    let mut out = Vec::new();
    for row in &doc.rows {
        if row.table != "claim" {
            return Err(invalid(format!("line {}: expected [[claim]]", row.line)));
        }
        only(&row.fields, |key| {
            ["id", "file", "table", "cell", "accounting_close_cell"].contains(&key)
                || key.rsplit_once('_').is_some_and(|(role, suffix)| {
                    (["period_year", "period_ending", "period_month"].contains(&role)
                        || ROLES.contains(&role))
                        && matches!(suffix, "cell" | "label")
                })
        })?;
        let id = string(&row.fields, "id")?;
        if id.len() > 128
            || !id
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || b"_-".contains(&c))
            || !ids.insert(id.clone())
        {
            return Err(invalid(format!(
                "line {}: duplicate or invalid claim id {id:?}",
                row.line
            )));
        }
        let file = string(&row.fields, "file")?;
        if !profile
            .html_sources
            .iter()
            .any(|source| source.file == file)
        {
            return Err(invalid(format!(
                "{file:?} is not a registered [[html]] source"
            )));
        }
        let table = match row.get("table").map(|field| &field.value) {
            Some(TomlValue::Int(index @ 1..=1024)) => *index as usize,
            _ => return Err(invalid("table must be a 1-based integer in 1..1024")),
        };
        let cell_field = |key: &str| {
            let at = string(&row.fields, key)?;
            coordinates(&at)?;
            Ok::<_, Refusal>(at)
        };
        let label_pair = |role: &str| {
            Ok::<_, Refusal>((
                cell_field(&format!("{role}_cell"))?,
                string(&row.fields, &format!("{role}_label"))?,
            ))
        };
        let cell = cell_field("cell")?;
        let accounting_close_cell = row
            .get("accounting_close_cell")
            .map(|_| cell_field("accounting_close_cell"))
            .transpose()?;
        let optional_label = |role: &str| {
            (row.get(&format!("{role}_cell")).is_some()
                || row.get(&format!("{role}_label")).is_some())
            .then(|| label_pair(role))
            .transpose()
        };
        let period_year = optional_label("period_year")?;
        let period_ending = optional_label("period_ending")?;
        let period_month = optional_label("period_month")?;
        if (period_ending.is_some() || period_month.is_some())
            && !(period_year.is_some() && period_ending.is_some() && period_month.is_some())
        {
            return Err(invalid(
                "a stacked reporting period requires year, ending and month label pairs",
            ));
        }
        let labels = ROLES
            .into_iter()
            .map(label_pair)
            .collect::<Result<_, _>>()?;
        out.push(Mapping {
            id,
            file,
            table,
            cell,
            accounting_close_cell,
            period_year,
            period_ending,
            period_month,
            labels,
            line: row.line,
        });
    }
    Ok(out)
}

fn citation<'a>(
    document: &'a HtmlDocument,
    table: usize,
    at: &str,
) -> Result<(HtmlCellCitation, &'a HtmlSourceCell), Refusal> {
    let (row, column) = coordinates(at)?;
    let cell = document
        .tables()
        .get(table - 1)
        .and_then(|grid| grid.cell(row, column))
        .ok_or_else(|| {
            invalid(format!(
                "{}:Table{table}!{at} has no source cell",
                document.artifact_path()
            ))
        })?;
    let anchor = document
        .make_anchor(table - 1, row, column)
        .ok_or_else(|| invalid("source cell cannot produce an original-cell anchor"))?;
    Ok((
        HtmlCellCitation {
            anchor,
            requested_locator: format!("Table{table}!{at}"),
            byte_range: cell.byte_range(),
            text: cell.text().to_string(),
            row_span: cell.row_span(),
            column_span: cell.column_span(),
        },
        cell,
    ))
}

fn ownership(label: &str) -> Result<OwnershipBasis, Refusal> {
    let lower = label.to_ascii_lowercase();
    if matches!(lower.as_str(), "100%" | "100% basis") {
        return Ok(OwnershipBasis::Consolidated100);
    }
    let percent = lower
        .strip_prefix("attributable (")
        .and_then(|text| text.strip_suffix("%)"))
        .ok_or_else(|| invalid(format!("unsupported explicit ownership label {label:?}")))?;
    let (whole, fraction) = percent.split_once('.').unwrap_or((percent, ""));
    if whole.is_empty()
        || whole.len() > 3
        || fraction.len() > 3
        || !whole
            .bytes()
            .chain(fraction.bytes())
            .all(|c| c.is_ascii_digit())
        || (percent.contains('.') && fraction.is_empty())
    {
        return Err(invalid(
            "attributable ownership requires an exact percentage with at most three decimals",
        ));
    }
    let numerator = format!("{whole}{fraction}")
        .parse::<i64>()
        .map_err(|_| invalid("ownership percentage is outside its exact range"))?;
    let denominator = 100 * 10_i64.pow(fraction.len() as u32);
    if numerator <= 0 || numerator > denominator {
        return Err(invalid("attributable ownership must be in (0,100]%"));
    }
    let (mut a, mut b) = (numerator, denominator);
    while b != 0 {
        (a, b) = (b, a % b);
    }
    Ok(OwnershipBasis::Attributable {
        num: numerator / a,
        den: denominator / a,
        source: ShareSource::Printed,
    })
}

/// A single-site row may print the name and its attributable share together. A numerical
/// footnote marker stays in the cited label; it supplies neither another share nor a definition.
fn combined_site_label(label: &str) -> Result<Option<(&str, OwnershipBasis)>, Refusal> {
    let Some((subject, suffix)) = label.rsplit_once(" - ") else {
        return Ok(None);
    };
    let lower = suffix.to_ascii_lowercase();
    let Some(attributable) = lower.strip_prefix("attributable ") else {
        return Ok(None);
    };
    let (percent, footnote) = attributable
        .split_once('%')
        .ok_or_else(|| invalid("combined site attribution requires a printed percentage"))?;
    let footnote = footnote.trim();
    if !footnote.is_empty()
        && !footnote
            .strip_prefix('(')
            .and_then(|text| text.strip_suffix(')'))
            .is_some_and(|number| {
                !number.is_empty()
                    && number.len() <= 3
                    && number.bytes().all(|digit| digit.is_ascii_digit())
            })
    {
        return Err(invalid(
            "combined site attribution permits only one numerical footnote marker after the share",
        ));
    }
    let basis = ownership(&format!("Attributable ({percent}%)"))?;
    Ok(Some((subject, basis)))
}

fn company_ownership(label: &str) -> bool {
    matches!(
        label.to_ascii_lowercase().as_str(),
        "attributable" | "attributable basis" | "attributable share"
    )
}

fn company_metric(subject: &str, metric: &str) -> bool {
    match subject {
        "Total Gold" => matches!(metric, "html:aisc_usd_per_oz_sold" | "html:gold_sales_koz"),
        "Total Copper" => matches!(
            metric,
            "html:aisc_usd_per_lb_sold"
                | "html:c1_usd_per_lb_sold"
                | "html:copper_production_kt"
                | "html:copper_sales_kt"
        ),
        _ => false,
    }
}

fn metric_unit(metric: &str, unit: &str) -> Result<(&'static str, &'static str), Refusal> {
    let metric = metric.to_ascii_lowercase();
    let unit = unit.to_ascii_lowercase();
    let unsupported = || {
        invalid(format!(
            "unsupported metric/unit labels {metric:?} / {unit:?}"
        ))
    };
    if metric == unit {
        match metric.as_str() {
            "gold production (000 ounces)" => return Ok(("html:gold_production_koz", "koz")),
            "gold sold (000 ounces)" => return Ok(("html:gold_sales_koz", "koz")),
            _ => {}
        }
    }
    if matches!(unit.as_str(), "us$/oz sold" | "usd/oz sold") {
        let rate = match metric.strip_prefix("gold ").unwrap_or(&metric) {
            "aisc" | "all-in sustaining costs" => "html:aisc_usd_per_oz_sold",
            "tcc" | "total cash costs" => "html:tcc_usd_per_oz_sold",
            "total cash costs per ounce (on a by-product basis)" => {
                "html:tcc_by_product_usd_per_oz_sold"
            }
            "total cash costs per ounce (on a co-product basis)" => {
                "html:tcc_co_product_usd_per_oz_sold"
            }
            "cost of sales" => "html:cos_usd_per_oz_sold",
            _ => return Err(unsupported()),
        };
        return Ok((rate, "usd_per_oz"));
    }
    if matches!(unit.as_str(), "us$/lb sold" | "usd/lb sold") {
        let rate = match metric.strip_prefix("copper ").unwrap_or(&metric) {
            "aisc" | "all-in sustaining costs" => "html:aisc_usd_per_lb_sold",
            "c1" | "c1 cash costs" => "html:c1_usd_per_lb_sold",
            "cost of sales" => "html:cos_usd_per_lb_sold",
            _ => return Err(unsupported()),
        };
        return Ok((rate, "usd_per_lb"));
    }
    let gold_quantity = matches!(
        unit.as_str(),
        "koz" | "thousand gold ounces" | "thousand ounces"
    );
    let copper_pounds = matches!(
        unit.as_str(),
        "mlb" | "million pounds" | "million copper pounds"
    );
    let copper_tonnes = matches!(
        unit.as_str(),
        "kt" | "thousand tonnes" | "thousands of tonnes" | "thousand copper tonnes"
    );
    let percent = matches!(unit.as_str(), "%" | "percent");
    Ok(match metric.as_str() {
        "gold production" | "gold produced" if gold_quantity => ("html:gold_production_koz", "koz"),
        "gold sales" | "gold sold" if gold_quantity => ("html:gold_sales_koz", "koz"),
        "copper sales" | "copper sold" if copper_pounds => ("html:copper_sales_mlb", "Mlb"),
        "copper sales" | "copper sold" if copper_tonnes => ("html:copper_sales_kt", "kt"),
        "copper production" | "copper produced" if copper_tonnes => {
            ("html:copper_production_kt", "kt")
        }
        "gold-equivalent production" | "gold equivalent production"
            if matches!(unit.as_str(), "koz" | "thousand gold-equivalent ounces") =>
        {
            ("html:gold_equivalent_production_koz", "koz")
        }
        "processed grade" | "head grade" if matches!(unit.as_str(), "g/t" | "grams per tonne") => {
            ("html:processed_grade_g_per_t", "g_per_t")
        }
        "processed grade" | "head grade" if percent => ("html:processed_grade_percent", "percent"),
        "recovery" | "gold recovery" if percent => ("html:recovery_percent", "percent"),
        _ => return Err(unsupported()),
    })
}

fn typed_value(
    token: &str,
    number: Option<&NumberToken>,
    status: Option<StatusKind>,
) -> Result<PublicValue, Refusal> {
    if let Some(number) = number {
        let reason = match status {
            Some(StatusKind::Disposed) => Some(NilReason::Disposed),
            Some(StatusKind::Withheld) => Some(NilReason::Withheld),
            _ => None,
        };
        return Ok(match reason {
            Some(reason) if number.value.mantissa == 0 => PublicValue::Nil {
                token: number.raw.clone(),
                reason,
            },
            _ => PublicValue::Number {
                stored: number.raw.clone(),
                displayed: Ok(number.raw.clone()),
                under_status: reason.and(status),
            },
        });
    }
    Ok(match token.trim() {
        "" => PublicValue::Missing,
        "-" | "–" | "—" => PublicValue::Nil {
            token: token.into(),
            reason: NilReason::Unknown,
        },
        "n/a" | "N/A" => PublicValue::NotApplicable {
            token: token.into(),
        },
        _ => {
            return Err(invalid(format!(
                "data cell contains neither one exact bare number nor a placeholder: {token:?}"
            )));
        }
    })
}

fn header_above(header: &HtmlSourceCell, amount: &HtmlSourceCell) -> bool {
    header.row() + header.row_span() <= amount.row()
        && header.column() <= amount.column()
        && amount.column() + amount.column_span() <= header.column() + header.column_span()
}

fn row_header_for(header: &HtmlSourceCell, amount: &HtmlSourceCell) -> bool {
    header.row() <= amount.row()
        && amount.row() + amount.row_span() <= header.row() + header.row_span()
        && header.column() + header.column_span() <= amount.column()
}

fn stacked_period(
    duration: &str,
    ending: &str,
    month: &str,
    year: &str,
) -> Option<crate::key::Period> {
    if !ending.eq_ignore_ascii_case("ended") {
        return None;
    }
    let quarter = match month.to_ascii_lowercase().as_str() {
        "mar" | "march" => 1,
        "jun" | "june" => 2,
        "sep" | "september" => 3,
        "dec" | "december" => 4,
        _ => return None,
    };
    let suffix = match duration.to_ascii_lowercase().as_str() {
        "quarter" | "three months" => format!("Q{quarter}"),
        "six months" if quarter == 2 => "H1".into(),
        "nine months" if quarter == 3 => "9M".into(),
        "year" | "twelve months" if quarter == 4 => "FY".into(),
        _ => return None,
    };
    parse_period_code(&format!("{year}{suffix}"))
}

fn project(
    profile: &IssuerProfile,
    source: &HtmlSourceRow,
    document: &HtmlDocument,
    mapping: &Mapping,
    definitions_anchor: &SourceAnchor,
    registry_anchor: &SourceAnchor,
) -> Result<HtmlClaim, Refusal> {
    let mut labels = Vec::new();
    for (role, (at, expected)) in ROLES.into_iter().zip(&mapping.labels) {
        let (found, _) = citation(document, mapping.table, at)?;
        if found.text != *expected {
            return Err(invalid(format!(
                "{} {role} label at {}: expected {expected:?}, found {:?}",
                mapping.id, found.anchor.locator, found.text
            )));
        }
        labels.push(found);
    }
    let combined_subject = combined_site_label(&labels[0].text)?;
    let subject = combined_subject
        .map_or(labels[0].text.as_str(), |(subject, _)| subject)
        .to_owned();
    let scope = scope_for(profile, &subject, &source.release);
    if !profile.subjects.contains(&subject)
        || !(scope == Scope::Site
            || (scope == Scope::Company
                && matches!(subject.as_str(), "Total Gold" | "Total Copper")))
    {
        return Err(invalid(format!(
            "{subject:?} must exactly name a registered site or supported gold or copper company scope"
        )));
    }
    let (value_source, source_cell) = citation(document, mapping.table, &mapping.cell)?;
    if combined_subject.is_some() {
        let (_, subject_cell) = citation(document, mapping.table, &mapping.labels[0].0)?;
        if scope != Scope::Site || !row_header_for(subject_cell, source_cell) {
            return Err(invalid(
                "combined site attribution must label the selected amount's own row",
            ));
        }
    }
    let period_label = &labels[1].text;
    let mut period_sources = Vec::new();
    let period = if let Some((at, expected)) = &mapping.period_year {
        let (year, year_cell) = citation(document, mapping.table, at)?;
        let (_, period_cell) = citation(document, mapping.table, &mapping.labels[1].0)?;
        if year.text != *expected
            || !header_above(year_cell, source_cell)
            || !header_above(period_cell, source_cell)
        {
            return Err(invalid(format!(
                "{} requires the printed year {expected:?} and period heading above the selected amount at {}",
                mapping.id, value_source.requested_locator
            )));
        }
        let period = if let (Some((ending_at, ending_label)), Some((month_at, month_label))) =
            (&mapping.period_ending, &mapping.period_month)
        {
            let (ending, ending_cell) = citation(document, mapping.table, ending_at)?;
            let (month, month_cell) = citation(document, mapping.table, month_at)?;
            if ending.text != *ending_label
                || month.text != *month_label
                || !header_above(ending_cell, source_cell)
                || !header_above(month_cell, source_cell)
                || period_cell.row() + period_cell.row_span() > ending_cell.row()
                || ending_cell.row() + ending_cell.row_span() > month_cell.row()
                || month_cell.row() + month_cell.row_span() > year_cell.row()
            {
                return Err(invalid(
                    "stacked period labels must match duration, ended, month and year in order above the selected amount",
                ));
            }
            let period = stacked_period(period_label, &ending.text, &month.text, &year.text)
                .ok_or_else(|| invalid("unsupported explicit stacked calendar period"))?;
            period_sources.push(("period_ending", ending));
            period_sources.push(("period_month", month));
            period
        } else {
            parse_period_header(period_label, &year.text).ok_or_else(|| {
                invalid(format!(
                    "unsupported split reporting period {period_label:?} / {:?}",
                    year.text
                ))
            })?
        };
        period_sources.push(("period_year", year));
        period
    } else {
        let period = parse_period_code(period_label)
            .or_else(|| parse_sheet_period(period_label).ok())
            .ok_or_else(|| {
                invalid(format!(
                    "unsupported explicit period label {period_label:?}"
                ))
            })?;
        period
    };
    let (metric, unit) = metric_unit(&labels[2].text, &labels[3].text)?;
    let company = scope == Scope::Company;
    let basis = if company {
        if !company_metric(&subject, metric) || !company_ownership(&labels[4].text) {
            return Err(invalid(format!(
                "company {subject} requires an explicit attributable perimeter and a supported metric in its own metal and native unit; no scalar ownership fraction is inferred"
            )));
        }
        OwnershipBasis::Unprinted
    } else {
        let basis = match combined_site_label(&labels[4].text)? {
            Some((owner_subject, basis)) => {
                let (_, owner_cell) = citation(document, mapping.table, &mapping.labels[4].0)?;
                if owner_subject != subject || !row_header_for(owner_cell, source_cell) {
                    return Err(invalid(
                        "combined ownership must name the same site on the selected amount's row",
                    ));
                }
                basis
            }
            None => ownership(&labels[4].text)?,
        };
        if combined_subject.is_some_and(|(_, printed)| printed != basis) {
            return Err(invalid(
                "the combined site label and selected ownership label disagree",
            ));
        }
        basis
    };
    let status = crate::key::subject_status_for(&profile.subject_statuses, &subject, &period);
    let (exact_number, accounting_close) = if let Some(at) = &mapping.accounting_close_cell {
        let value_at = coordinates(&mapping.cell)?;
        let close_at = coordinates(at)?;
        let (close, _) = citation(document, mapping.table, at)?;
        let number = document.tables()[mapping.table - 1]
            .split_accounting_number(value_at, close_at)
            .ok_or_else(|| {
                invalid(format!(
                    "{} requires an opening accounting amount at {} and its adjacent closing parenthesis at {}",
                    mapping.id, value_source.requested_locator, close.requested_locator
                ))
            })?;
        (Some(number), Some(close))
    } else {
        (source_cell.number().cloned(), None)
    };
    let value = typed_value(
        source_cell.text(),
        exact_number.as_ref(),
        status.map(|status| status.kind),
    )?;
    let mut mapping_source = definitions_anchor.clone();
    mapping_source.locator = format!("claim:{}:line:{}", mapping.id, mapping.line);
    let mut context: Vec<_> = labels.iter().map(|label| label.anchor.clone()).collect();
    context.extend(
        period_sources
            .iter()
            .map(|(_, source)| source.anchor.clone()),
    );
    context.extend(accounting_close.as_ref().map(|close| close.anchor.clone()));
    context.push(mapping_source.clone());
    context.push(registry_anchor.clone());
    let mut cell = public_claim_anchored(
        value_source.anchor.clone(),
        context,
        PublicKey {
            issuer: profile.issuer.clone(),
            subject: subject.clone(),
            valid_period: period,
            reporting_vintage: Vintage {
                release: source.release.clone(),
                file_sha256: source.sha256.clone(),
            },
            ownership_basis: basis,
            scope,
            unit: unit.into(),
            line: LineKey {
                label: metric.into(),
                occurrence: 0,
            },
        },
        value,
    );
    cell.label_as_printed = Some(labels[2].text.clone());
    cell.basis_evidence = Some(format!(
        "{}:{}; mapping {}#{}",
        source.file, labels[4].anchor.locator, mapping_source.artifact_path, mapping_source.locator
    ));
    cell.unit_evidence = Some(format!(
        "{}:{}; mapping {}#{}",
        source.file, labels[3].anchor.locator, mapping_source.artifact_path, mapping_source.locator
    ));
    cell.status_evidence = status.map(|status| status.evidence.clone());
    let values = [
        subject.clone(),
        period.code(),
        metric.to_string(),
        unit.to_string(),
        if company {
            "attributable company perimeter; no single ownership fraction".into()
        } else {
            format!("{basis:?}")
        },
    ];
    let mut interpretations: Vec<_> = ROLES
        .into_iter()
        .zip(values)
        .zip(&labels)
        .map(|((role, value), source)| HtmlInterpretation {
            role,
            value,
            source: source.clone(),
        })
        .collect();
    interpretations.push(HtmlInterpretation {
        role: "scope",
        value: if company {
            format!("company (registered {subject})")
        } else {
            "site (registered subject)".into()
        },
        source: labels[0].clone(),
    });
    for (role, source) in period_sources
        .into_iter()
        .chain(accounting_close.map(|source| ("accounting_close", source)))
    {
        interpretations.push(HtmlInterpretation {
            role,
            value: source.text.clone(),
            source,
        });
    }
    Ok(HtmlClaim {
        definition_id: mapping.id.clone(),
        cell,
        value_source,
        interpretations,
        mapping_source,
        exact_number,
    })
}

fn bounded_read(path: &Path, limit: usize) -> Result<Vec<u8>, Refusal> {
    let error = |error| crate::input_refusal(format!("cannot read {}: {error}", path.display()));
    let file = std::fs::File::open(path).map_err(error)?;
    let mut bytes = Vec::new();
    file.take(limit as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(error)?;
    if bytes.len() > limit {
        return Err(invalid(format!(
            "{} exceeds its {limit}-byte input bound",
            path.display()
        )));
    }
    Ok(bytes)
}

fn within(root: &Path, path: &Path) -> Result<(PathBuf, String), Refusal> {
    let joined = root.join(path);
    let resolved = joined
        .canonicalize()
        .map_err(|error| crate::input_refusal(format!("{}: {error}", joined.display())))?;
    let relative = resolved
        .strip_prefix(root)
        .map_err(|_| invalid("source and mapping files must reside in the workspace"))?;
    let name = relative
        .to_str()
        .ok_or_else(|| invalid("source paths must be UTF-8"))?
        .to_string();
    if name.is_empty() || name.chars().any(char::is_control) {
        return Err(invalid(
            "source paths must be nonempty and contain no controls",
        ));
    }
    Ok((resolved, name))
}

/// Replays declared HTML mappings from registered, hash-verified sources without fetching anything.
/// Publication cuts apply before opening HTML files; a later excluded source never replaces an earlier one.
pub fn run(
    root: &Path,
    issuer: &str,
    definitions: &Path,
    as_of: Option<&str>,
) -> Result<HtmlClaimsReport, Refusal> {
    if !crate::sources::is_issuer_name(issuer) || as_of.is_some_and(|date| !is_date(date)) {
        return Err(invalid(
            "issuer must be a registry name and as_of, when supplied, a calendar date",
        ));
    }
    let root = root
        .canonicalize()
        .map_err(|error| crate::input_refusal(format!("workspace: {error}")))?;
    let registry_path = format!("registries/sources/{issuer}.toml");
    let (registry_file, registry_name) = within(&root, Path::new(&registry_path))?;
    let registry_bytes = bounded_read(&registry_file, MAX_DEFINITIONS_BYTES)?;
    let registry_text = std::str::from_utf8(&registry_bytes)
        .map_err(|_| invalid("source registry must be UTF-8"))?;
    let registry = parse_sources_registry(registry_text)
        .map_err(|error| crate::input_refusal(error.to_string()))?;
    if registry.issuer != issuer {
        return Err(invalid(
            "source registry issuer does not match its selector",
        ));
    }
    let profile = IssuerProfile::from_registry(registry).map_err(invalid)?;
    let (definitions_file, definitions_path) = within(&root, definitions)?;
    let definitions_bytes = bounded_read(&definitions_file, MAX_DEFINITIONS_BYTES)?;
    let definitions_text =
        std::str::from_utf8(&definitions_bytes).map_err(|_| invalid("mappings must be UTF-8"))?;
    let mappings = mappings(definitions_text, issuer, &profile)?;
    let definitions_hash = sha256(&definitions_bytes);
    let registry_hash = sha256(&registry_bytes);
    let definitions_anchor = SourceAnchor::new(&definitions_path, definitions_hash.0, "");
    let registry_anchor = SourceAnchor::new(
        registry_name,
        registry_hash.0,
        format!("issuer:{issuer}:html"),
    );
    let (sources, excluded_sources): (Vec<_>, Vec<_>) = profile
        .html_sources
        .iter()
        .filter(|source| mappings.iter().any(|mapping| mapping.file == source.file))
        .cloned()
        .partition(|source| as_of.is_none_or(|cut| source.published_at.as_str() <= cut));
    let mut claims = Vec::new();
    let (mut origins, mut keys) = (BTreeSet::new(), BTreeSet::new());
    for source in &sources {
        if source.bytes > HTML_MAX_BYTES as u64 {
            return Err(invalid("registered HTML exceeds the reader byte bound"));
        }
        let (file, relative) = within(&root, &Path::new(&source.dir).join(&source.file))?;
        let bytes = bounded_read(&file, HTML_MAX_BYTES)?;
        if bytes.len() as u64 != source.bytes || sha256(&bytes).to_hex() != source.sha256 {
            return Err(Refusal::new(
                RefusalCode::DigestMismatch505,
                format!(
                    "HTML source {} differs from its registered bytes or SHA-256",
                    source.file
                ),
            ));
        }
        let document = HtmlDocument::from_bytes(relative, &bytes)?;
        for mapping in mappings
            .iter()
            .filter(|mapping| mapping.file == source.file)
        {
            let claim = project(
                &profile,
                source,
                &document,
                mapping,
                &definitions_anchor,
                &registry_anchor,
            )?;
            if !origins.insert((
                source.file.clone(),
                claim.value_source.anchor.locator.clone(),
            )) {
                return Err(invalid(format!(
                    "{} maps one source-cell origin more than once",
                    mapping.id
                )));
            }
            if !keys.insert(claim.cell.key.clone()) {
                return Err(invalid(format!(
                    "{} repeats a semantic key in the same reporting vintage",
                    mapping.id
                )));
            }
            claims.push(claim);
        }
    }
    let claims_digest = claims_digest(claims.iter().map(|claim| &claim.cell));
    Ok(HtmlClaimsReport {
        issuer: issuer.into(),
        definitions_path,
        definitions_sha256: definitions_hash.to_hex(),
        registry_sha256: registry_hash.to_hex(),
        as_of: as_of.map(str::to_string),
        sources,
        excluded_sources,
        claims,
        claims_digest,
    })
}
