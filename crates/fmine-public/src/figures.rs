//! DESIGN (BD-330.S1): company quotations retain reader-agreed labels and filed-page evidence.
//! Determinism: Exact
//! This projection neither recomputes an issuer's figure nor supplies the independent human sign-off.

use std::collections::{BTreeMap, BTreeSet};

use fmine_core::hash::{Digest32, blake3_hash};
use fmine_evidence::{Refusal, RefusalCode};
use fmine_registry::sources::is_date;
use fmine_registry::transcriptions::{Accepted, Decimal, Token, parse_token};

use crate::js;
use crate::sources::{DocumentRow, IssuerProfile};
use crate::transcribe::TranscriptionReport;

pub(crate) mod workbook;
pub use workbook::{
    CompanyWorkbookCheck, CompanyWorkbookExclusion, CompanyWorkbookLabel, CompanyWorkbookState,
    LIMITATION as WORKBOOK_LIMITATION,
};

pub const SCHEMA: &str = "fmine.company-figures.v1";
pub const LIMITATION: &str = "Quoted issuer assertions from agreeing reader entries and hash-checked documents. Reader agreement does not establish the issuer's correctness, the completeness of the figure population, or independent human sign-off. No recomputed figure is presented as an issuer quotation. This separately digested projection is outside the identity-ledger certificate.";
const PREFIX: &str = "company_";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompanyLabel {
    pub period: String,
    pub window: String,
    pub basis: String,
    pub metal_coverage: String,
    pub denominator: String,
    pub ownership_basis: String,
    pub currency: String,
    pub price_deck: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompanyCitation {
    pub reading: Accepted,
    pub document: DocumentRow,
}

#[derive(Debug, Clone, PartialEq)]
pub struct CompanyFigure {
    pub id: String,
    pub token: String,
    pub value: Decimal,
    pub unit: String,
    pub qualifier: Option<String>,
    pub label: CompanyLabel,
    pub primary: CompanyCitation,
    pub cross_cites: Vec<CompanyCitation>,
    pub workbook_check: Option<CompanyWorkbookCheck>,
    pub workbook_exclusions: Vec<CompanyWorkbookExclusion>,
}

/// Immutable, source-bound quotation set. Source and input order cannot select a preferred value.
#[derive(Debug, Clone)]
pub struct CompanyFigures {
    issuer: String,
    figures: Vec<CompanyFigure>,
    documents: Vec<DocumentRow>,
    workbooks: Vec<workbook::CompanyWorkbookSource>,
}

fn invalid(detail: impl Into<String>) -> Refusal {
    Refusal::new(
        RefusalCode::SourceCellUnusable208,
        format!("company figures: {}", detail.into()),
    )
}

fn bounded(text: &str) -> bool {
    !text.trim().is_empty() && text.len() <= 4096 && !text.chars().any(char::is_control)
}

fn labels(a: &Accepted) -> Result<(CompanyLabel, Option<String>), Refusal> {
    let required = [
        "window",
        "basis",
        "metal_coverage",
        "denominator",
        "ownership_basis",
        "currency",
    ];
    let mut fields = BTreeMap::new();
    for field in a.basis.split(';') {
        let (key, value) = field
            .split_once('=')
            .ok_or_else(|| invalid(format!("{}: expected key=value label fields", a.locator)))?;
        let (key, value) = (key.trim(), value.trim());
        if (!required.contains(&key) && !["qualifier", "price_deck"].contains(&key))
            || !bounded(value)
            || fields.insert(key, value).is_some()
        {
            return Err(invalid(format!(
                "{}: invalid or duplicate label {key}",
                a.locator
            )));
        }
    }
    if required.iter().any(|key| !fields.contains_key(key)) || !bounded(&a.period) {
        return Err(invalid(format!("{}: incomplete company label", a.locator)));
    }
    let get = |key: &str| fields.get(key).copied().unwrap_or_default().to_string();
    let label = CompanyLabel {
        period: a.period.clone(),
        window: get("window"),
        basis: get("basis"),
        metal_coverage: get("metal_coverage"),
        denominator: get("denominator"),
        ownership_basis: get("ownership_basis"),
        currency: get("currency"),
        price_deck: fields.get("price_deck").map(|s| (*s).to_string()),
    };
    let (start, end) = label
        .window
        .split_once('/')
        .ok_or_else(|| invalid("window needs two dates"))?;
    if !is_date(start) || !is_date(end) || start > end {
        return Err(invalid(format!("{}: invalid company window", a.locator)));
    }
    let period = if start[..4] == end[..4] {
        format!("{}FY", &start[..4])
    } else {
        format!("{}-{}", &start[..4], &end[..4])
    };
    if !start.ends_with("-01-01") || !end.ends_with("-12-31") || label.period != period {
        return Err(invalid(format!(
            "{}: period and annual window differ",
            a.locator
        )));
    }
    let row = a.locator.row.to_lowercase();
    let (unit, basis, metal, denominator, currency, row_matches) = match a.quantity.as_str() {
        "company_gold_aisc_usd_per_oz" => (
            "USD_per_oz",
            "reported_non_gaap",
            "gold",
            "attributable_ounces_sold",
            "USD",
            (row.contains("aisc") || row.contains("all-in sustaining"))
                && !row.contains("produced"),
        ),
        "company_gold_sold_koz" => (
            "koz",
            "reported",
            "gold",
            "none",
            "none",
            (row.contains("sold") || row.contains("sales")) && !row.contains("produced"),
        ),
        "company_gold_reserve_replacement_pct" => (
            "percent",
            "excluding_acquisitions_and_divestments",
            "gold",
            "depletion",
            "none",
            row.contains("replacement"),
        ),
        "company_geo_reserve_replacement_pct" => (
            "percent",
            "excluding_acquisitions_and_divestments",
            "gold_equivalent",
            "depletion",
            "none",
            row.contains("replacement"),
        ),
        _ => {
            return Err(invalid(format!(
                "unsupported company quantity {}",
                a.quantity
            )));
        }
    };
    if a.unit != unit
        || label.basis != basis
        || label.metal_coverage != metal
        || label.denominator != denominator
        || label.currency != currency
        || label.ownership_basis != "attributable"
        || !row_matches
        || (label.price_deck.is_some() != (metal == "gold_equivalent"))
    {
        return Err(invalid(format!(
            "{}: label does not match {}",
            a.locator, a.quantity
        )));
    }
    let qualifier = fields.get("qualifier").map(|s| (*s).to_string());
    if qualifier
        .as_ref()
        .is_some_and(|s| s.chars().any(char::is_numeric))
    {
        return Err(invalid(format!(
            "{}: qualifier must contain no digits",
            a.locator
        )));
    }
    Ok((label, qualifier))
}

fn citation(
    profile: &IssuerProfile,
    report: &TranscriptionReport,
    a: &Accepted,
) -> Result<CompanyCitation, Refusal> {
    let documents: Vec<_> = profile
        .documents
        .iter()
        .filter(|d| d.file == a.locator.doc)
        .collect();
    let checked: Vec<_> = report
        .documents
        .iter()
        .filter(|d| d.file == a.locator.doc)
        .collect();
    let ([document], [checked]) = (documents.as_slice(), checked.as_slice()) else {
        return Err(invalid(format!(
            "{}: needs one registered, checked document",
            a.locator
        )));
    };
    if a.doc_sha256 != document.sha256
        || a.doc_sha256 != checked.sha256
        || document.kind != checked.kind
        || document.published_at != checked.published_at
        || document.published_at_basis != checked.published_at_basis
        || a.doc_sha256.len() != 64
        || !a
            .doc_sha256
            .bytes()
            .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
    {
        return Err(Refusal::new(
            RefusalCode::DigestMismatch505,
            format!("company figure {} differs from checked document", a.locator),
        ));
    }
    if a.locator.page == 0
        || a.locator.page > document.pages
        || [&a.locator.table, &a.locator.row, &a.locator.col]
            .into_iter()
            .any(|s| !bounded(s))
        || a.readers.iter().any(|r| !bounded(r))
        || a.readers.iter().collect::<BTreeSet<_>>().len() < 2
        || parse_token(&a.token).map_err(invalid)? != a.value
    {
        return Err(invalid(format!(
            "{}: incomplete or inconsistent agreed reading",
            a.locator
        )));
    }
    let mut reading = a.clone();
    reading.readers.sort();
    reading.readers.dedup();
    Ok(CompanyCitation {
        reading,
        document: (**document).clone(),
    })
}

/// Reads only the declared company namespace; values and all label fields came through reader agreement.
/// The caller owns document-byte verification, normally `run_public_assurance`'s transcription loader.
pub fn assess(
    profile: &IssuerProfile,
    report: Option<&TranscriptionReport>,
) -> Result<Option<CompanyFigures>, Refusal> {
    let Some(report) = report else {
        return Ok(None);
    };
    if !report.agreement.is_complete_for_prefix(PREFIX) {
        return Err(Refusal::new(
            RefusalCode::NotObservable202,
            "company figures need complete agreeing reader entries",
        ));
    }
    let mut groups: BTreeMap<(String, String), CompanyFigure> = BTreeMap::new();
    let mut documents = BTreeMap::new();
    let mut locators = BTreeSet::new();
    let mut document_quantities = BTreeSet::new();
    for a in report
        .agreement
        .accepted
        .iter()
        .filter(|a| a.quantity.starts_with(PREFIX))
    {
        if locators.len() >= 128
            || !locators.insert(a.locator.clone())
            || !document_quantities.insert((
                a.locator.doc.clone(),
                a.quantity.clone(),
                a.period.clone(),
            ))
        {
            return Err(invalid(
                "duplicate company locator or more than one hundred twenty-eight readings",
            ));
        }
        let cited = citation(profile, report, a)?;
        let (label, qualifier) = labels(a)?;
        let Token::Point(value) = a.value else {
            return Err(invalid(format!(
                "{}: a company quotation needs a printed point",
                a.locator
            )));
        };
        if a.quantity == "company_gold_sold_koz" && value.mantissa < 0 {
            return Err(invalid(format!(
                "{}: sold quantity cannot be negative",
                a.locator
            )));
        }
        documents.insert(cited.document.file.clone(), cited.document.clone());
        let key = (a.quantity.clone(), a.period.clone());
        if let Some(figure) = groups.get_mut(&key) {
            if figure.token != a.token
                || figure.value != value
                || figure.unit != a.unit
                || figure.qualifier != qualifier
                || figure.label != label
            {
                return Err(invalid(format!(
                    "conflicting company quotations at {} and {}",
                    figure.primary.reading.locator, a.locator
                )));
            }
            figure.cross_cites.push(cited);
        } else {
            groups.insert(
                key,
                CompanyFigure {
                    id: a.quantity.clone(),
                    token: a.token.clone(),
                    value,
                    unit: a.unit.clone(),
                    qualifier,
                    label,
                    primary: cited,
                    cross_cites: Vec::new(),
                    workbook_check: None,
                    workbook_exclusions: Vec::new(),
                },
            );
        }
    }
    if groups.is_empty() {
        return Ok(None);
    }
    let mut figures: Vec<_> = groups.into_values().collect();
    for figure in &mut figures {
        figure
            .cross_cites
            .sort_by(|a, b| a.reading.locator.cmp(&b.reading.locator));
        if let Some(first) = figure.cross_cites.first_mut()
            && first.reading.locator < figure.primary.reading.locator
        {
            std::mem::swap(&mut figure.primary, first);
            figure
                .cross_cites
                .sort_by(|a, b| a.reading.locator.cmp(&b.reading.locator));
        }
    }
    Ok(Some(CompanyFigures {
        issuer: profile.issuer.clone(),
        figures,
        documents: documents.into_values().collect(),
        workbooks: Vec::new(),
    }))
}

/// Adds source-bound comparisons with original full-year company Mine Stats observations.
/// Later comparative values remain exclusions; an absent original company population stays optional.
pub fn assess_with_workbooks(
    profile: &IssuerProfile,
    report: Option<&TranscriptionReport>,
    sources: &[crate::LoadedSource],
    reads: &[(String, crate::mine_stats::MineStatsRead)],
    claims: &[crate::key::KeyedCell],
) -> Result<Option<CompanyFigures>, Refusal> {
    let Some(mut receipt) = assess(profile, report)? else {
        return Ok(None);
    };
    receipt.workbooks = workbook::attach(profile, sources, reads, claims, &mut receipt.figures)?;
    if receipt
        .workbooks
        .iter()
        .any(|w| receipt.documents.iter().any(|d| d.file == w.file))
    {
        return Err(invalid(
            "a company document and workbook share one source name",
        ));
    }
    Ok(Some(receipt))
}

fn decimal(value: Decimal) -> String {
    let mut digits = value.mantissa.unsigned_abs().to_string();
    let scale = value.scale as usize;
    if scale > 0 {
        if digits.len() <= scale {
            digits = format!("{}{digits}", "0".repeat(scale + 1 - digits.len()));
        }
        digits.insert(digits.len() - scale, '.');
    }
    if value.mantissa < 0 {
        digits.insert(0, '-');
    }
    digits
}

fn citation_json(c: &CompanyCitation) -> String {
    let a = &c.reading;
    let d = &c.document;
    let readers = a
        .readers
        .iter()
        .map(|r| js(r))
        .collect::<Vec<_>>()
        .join(",");
    format!(
        "{{\"doc_id\":{},\"url\":{},\"page_or_section\":{},\"at\":{},\"sha256\":{},\"published_at\":{},\"published_at_basis\":{},\"table\":{},\"row\":{},\"column\":{},\"agreed_basis\":{},\"readers\":[{readers}]}}",
        js(&d.file),
        js(&d.url),
        js(&format!("p{}", a.locator.page)),
        js(&a.locator.to_string()),
        js(&a.doc_sha256),
        js(&d.published_at),
        js(&d.published_at_basis),
        js(&a.locator.table),
        js(&a.locator.row),
        js(&a.locator.col),
        js(&a.basis)
    )
}

impl CompanyFigures {
    pub(crate) fn matches_issuer(&self, issuer: &str) -> bool {
        self.issuer == issuer
    }

    #[must_use]
    pub fn figures(&self) -> &[CompanyFigure] {
        &self.figures
    }

    fn body_json(&self) -> String {
        let mut sources = self.documents.iter().map(|d| format!("{{\"file\":{},\"sha256\":{},\"kind\":{},\"url\":{},\"url_basis\":{},\"published_at\":{},\"published_at_basis\":{},\"pages\":{},\"bytes\":{}}}",
            js(&d.file), js(&d.sha256), js(&d.kind), js(&d.url), js(&d.url_basis), js(&d.published_at), js(&d.published_at_basis),
            js(&d.pages.to_string()), js(&d.bytes.to_string()))).collect::<Vec<_>>().join(",");
        for workbook in &self.workbooks {
            if !sources.is_empty() {
                sources.push(',');
            }
            sources.push_str(&workbook.to_json());
        }
        let figures = self.figures.iter().map(|f| {
            let label = &f.label;
            let cross = f.cross_cites.iter().map(citation_json).collect::<Vec<_>>().join(",");
            let workbook = f.workbook_check.as_ref().map_or_else(|| "null".into(), CompanyWorkbookCheck::to_json);
            let exclusions = f.workbook_exclusions.iter().map(CompanyWorkbookExclusion::to_json).collect::<Vec<_>>().join(",");
            format!("{{\"id\":{},\"evidence\":\"quoted\",\"value\":{{\"v\":{},\"at\":{},\"sha256\":{}}},\"token\":{},\"unit\":{},\"qualifier\":{},\"label\":{{\"period\":{},\"window\":{},\"basis\":{},\"metal_coverage\":{},\"denominator\":{},\"ownership_basis\":{},\"currency\":{}}},\"price_deck\":{},\"filed_page\":{},\"cross_cites\":[{cross}],\"workbook_check\":{workbook},\"workbook_exclusions\":[{exclusions}]}}",
                js(&f.id), decimal(f.value), js(&f.primary.reading.locator.to_string()), js(&f.primary.reading.doc_sha256),
                js(&f.token), js(&f.unit), f.qualifier.as_ref().map_or_else(|| "null".into(), |s| js(s)),
                js(&label.period), js(&label.window), js(&label.basis), js(&label.metal_coverage), js(&label.denominator),
                js(&label.ownership_basis), js(&label.currency), label.price_deck.as_ref().map_or_else(|| "null".into(), |s| js(s)), citation_json(&f.primary))
        }).collect::<Vec<_>>().join(",");
        format!(
            "{{\"schema\":{},\"issuer\":{},\"synthetic\":{},\"limitations\":{},\"sources\":[{sources}],\"figures\":[{figures}]}}",
            js(SCHEMA),
            js(&self.issuer),
            self.issuer == crate::synthetic::SYNTHETIC_ISSUER,
            js(LIMITATION)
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
