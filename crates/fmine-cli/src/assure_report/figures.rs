//! Filed company quotations with exact workbook cross-checks (BD-330.S1).

use fmine_claim::{Claim, Confidentiality, render::ClaimRenderInput};
use fmine_core::{Encoder, blake3_hash};
use fmine_evidence::{Refusal, RefusalCode};
use fmine_metrics::reserve_replacement::{InputRole, SeriesAssessment};
use fmine_public::PublicAssuranceReport;
use fmine_public::aisc::OperandValue;
use fmine_public::citation::Cited;
use fmine_public::key::{PublicValue, Scope};
use fmine_registry::reserve_replacement::HeadlineKind;
use fmine_registry::transcriptions::{Token, parse_token};
use fmine_report::{ReportAnchorRef, ReportClaimEntry};

use crate::json_string as js;
use crate::reserve;

// FACT: the registered FY2025 MD&A p. 60 and the Mine Stats YTD summary print the same pair.
const WORKBOOK: &str = "Barrick_Q4_2025_Mine_Stats.xlsx";
const FILING: &str = "Barrick_Q4_2025_MD-A.pdf";
const TABLE: &str = "Reconciliation of Gold Cost of Sales to Total cash costs and All-in sustaining costs, including on a per ounce basis";
const COLUMN: &str = "For the years ended 12/31/25";
const PERIOD: &str = "2025FY";
const PREFIX: &str = "fy2025_company_gold_";

struct Figure {
    quantity: &'static str,
    cell: &'static str,
    line: &'static str,
    workbook_label: &'static str,
    filed_label: &'static str,
    unit: &'static str,
    report_unit: &'static str,
    basis: &'static str,
    denominator: Option<&'static str>,
    currency: Option<&'static str>,
}

const FIGURES: [Figure; 2] = [
    Figure {
        quantity: "fy2025_company_gold_aisc",
        cell: "G22",
        line: "summary:aisc_usd_per_oz",
        workbook_label: "All-In sustaining costs ($/oz)1",
        filed_label: "AISC/oz",
        unit: "usd_per_oz",
        report_unit: "USD per attributable gold ounce sold (FY2025 non-GAAP AISC)",
        basis: "reported non-GAAP AISC",
        denominator: Some("attributable gold ounce sold"),
        currency: Some("USD"),
    },
    Figure {
        quantity: "fy2025_company_gold_sold",
        cell: "D22",
        line: "summary:au_sold_attr_koz",
        workbook_label: "Gold sold (000s ozs attributable share)",
        filed_label: "Ounces sold - attributable basis (koz)",
        unit: "koz",
        report_unit: "koz of attributable gold sold (FY2025)",
        basis: "reported gold ounces sold",
        denominator: None,
        currency: None,
    },
];

struct Quote {
    json: String,
    entry: ReportClaimEntry,
    anchors: Vec<ReportAnchorRef>,
}

pub(crate) struct BoundFigures {
    pub(crate) json: String,
    pub(crate) entries: Vec<ReportClaimEntry>,
    pub(crate) anchors: Vec<ReportAnchorRef>,
}

fn claim_entry<T>(
    claim: &Claim<T>,
    display: &str,
    unit: &str,
) -> Result<ReportClaimEntry, Refusal> {
    ReportClaimEntry::from_claim(
        &ClaimRenderInput {
            claim,
            value_range_text: display,
            unit,
            calibration_summary: None,
            flip_margin: None,
        },
        &Confidentiality::public(),
    )
}

/// A historical bounded run supplies no document report. An unbounded run opts in to this pair by
/// registering its readings. Once entered, both quotations must be source- and label-compatible.
fn workbook_quotes(report: &PublicAssuranceReport) -> Result<Vec<Quote>, Refusal> {
    let Some(transcriptions) = report
        .transcriptions
        .as_ref()
        .filter(|_| report.issuer == "barrick")
    else {
        return Ok(Vec::new());
    };
    let agreement = &transcriptions.agreement;
    let configured = agreement
        .accepted
        .iter()
        .any(|r| r.quantity.starts_with(PREFIX))
        || agreement
            .rejected_quantities
            .values()
            .flatten()
            .any(|q| q.starts_with(PREFIX));
    if !configured {
        return Ok(Vec::new());
    }
    let refused = |detail: String| Refusal::new(RefusalCode::NotObservable202, detail);
    if !agreement.is_complete_for_prefix(PREFIX) {
        return Err(refused(
            "FY2025 company gold figures have pending or conflicting readings".into(),
        ));
    }
    let doc = transcriptions
        .documents
        .iter()
        .find(|doc| doc.file == FILING && doc.kind == "mda")
        .ok_or_else(|| {
            refused(format!(
                "FY2025 company gold figures require checked {FILING}"
            ))
        })?;
    let filing = report
        .workbook_filings
        .get(WORKBOOK)
        .filter(|f| f.pdf_sha256 == doc.sha256)
        .ok_or_else(|| {
            refused(format!(
                "{WORKBOOK} does not cite the checked {FILING} digest"
            ))
        })?;

    let mut results = Vec::new();
    for figure in FIGURES {
        let at = format!("{WORKBOOK}:YTD!{}", figure.cell);
        let label_checked = |detail| refused(format!("{}: {detail} ({at})", figure.quantity));
        let mut readings = agreement
            .accepted
            .iter()
            .filter(|r| r.quantity == figure.quantity);
        let reading = readings
            .next()
            .filter(|r| {
                r.locator.doc == FILING
                    && r.doc_sha256 == doc.sha256
                    && r.locator.page == 60
                    && r.locator.table == TABLE
                    && r.locator.row == figure.filed_label
                    && r.locator.col == COLUMN
                    && r.period == PERIOD
                    && r.unit == figure.unit
                    && r.basis == "attributable"
                    && readings.next().is_none()
            })
            .ok_or_else(|| label_checked("missing, ambiguous or mismatched filed p. 60 reading"))?;
        let cell = report
            .public_claims
            .cells
            .get(&at)
            .filter(|c| {
                c.key.issuer == report.issuer
                    && c.key.subject == "Total Gold"
                    && c.key.scope == Scope::Company
                    && c.key.valid_period.code() == PERIOD
                    && c.key.reporting_vintage.release == "2025Q4"
                    && c.key.unit == figure.unit
                    && c.key.line.label == figure.line
                    && c.label_as_printed.as_deref() == Some(figure.workbook_label)
            })
            .ok_or_else(|| label_checked("missing or mismatched workbook label"))?;
        let Token::Point(point) = reading.value else {
            return Err(label_checked("the filed reading must be a point value"));
        };
        let amount = i64::try_from(point.mantissa)
            .ok()
            .filter(|_| point.scale == 0)
            .ok_or_else(|| {
                label_checked("the filed reading must be a representable whole figure")
            })?;
        let PublicValue::Number {
            displayed: Ok(displayed),
            under_status: None,
            ..
        } = &cell.claim.value
        else {
            return Err(label_checked(
                "the workbook figure must have a readable display value",
            ));
        };
        if parse_token(displayed).ok() != Some(reading.value) {
            return Err(label_checked("the filed and workbook figures differ"));
        }

        let workbook_sha256 = &cell.key.reporting_vintage.file_sha256;
        let value = Cited::Extracted {
            v: OperandValue::Int(amount),
            at: at.clone(),
            sha256: workbook_sha256.clone(),
        };
        let optional = |text: Option<&str>| text.map_or_else(|| "null".to_string(), js);
        let json = format!(
            "{{\"id\":{},\"evidence\":\"quoted\",\"value\":{},\
              \"label\":{{\"period\":{},\"window\":\"twelve months ended December 31, 2025\",\
              \"basis\":{},\"metal_coverage\":\"gold\",\"denominator\":{},\
              \"ownership_basis\":\"attributable\",\"currency\":{},\"unit\":{}}},\
              \"filed_page\":{{\"doc_id\":{},\"url\":{},\"page_or_section\":\"p. 60\",\
              \"sha256\":{},\"at\":{},\"published_at\":{}}},\
              \"cross_cites\":[{{\"at\":{},\"sha256\":{},\"claim_id\":{}}}]}}",
            js(figure.quantity),
            value.to_json(),
            js(PERIOD),
            js(figure.basis),
            optional(figure.denominator),
            optional(figure.currency),
            js(figure.unit),
            js(&doc.file),
            js(&filing.pdf_url),
            js(&doc.sha256),
            js(&reading.locator.to_string()),
            js(&doc.published_at),
            js(&at),
            js(workbook_sha256),
            js(&cell.claim.claim_id.to_string()),
        );
        let entry = claim_entry(&cell.claim, &reading.token, figure.report_unit)?;
        let anchors = vec![
            ReportAnchorRef {
                label: doc.file.clone(),
                anchor_id: format!("{}-filed", entry.row.claim_id),
                sha256_hex: doc.sha256.clone(),
                locator: reading.locator.to_string(),
            },
            ReportAnchorRef {
                label: WORKBOOK.to_owned(),
                anchor_id: format!("{}-workbook", entry.row.claim_id),
                sha256_hex: workbook_sha256.clone(),
                locator: at,
            },
        ];
        results.push(Quote {
            json,
            entry,
            anchors,
        });
    }
    Ok(results)
}

fn reserve_quotes(loaded: &reserve::Loaded) -> Result<Vec<Quote>, Refusal> {
    let mut figures = Vec::new();
    for series in &loaded.report.series {
        let SeriesAssessment::Computed(series) = series else {
            continue;
        };
        let (quantity, basis, metal, definition, page, label, kind) =
            match series.selection.id.as_str() {
                "gold_2023_2025" => (
                    "rr_gold_headline",
                    "attributable_gold_ex_ad",
                    "gold",
                    "reserve_replacement.gold_oz@barrick-fy2025",
                    47,
                    "three-year rolling average, close to (%)",
                    HeadlineKind::Approximate,
                ),
                "geo_2023_2025" => (
                    "rr_geo_headline",
                    "attributable_geo_ex_ad",
                    "gold_equivalent_at_reserve_prices",
                    "reserve_replacement.geo@barrick-2026-circular",
                    48,
                    "past three years, attributable GEO (%)",
                    HeadlineKind::Rounded,
                ),
                _ => continue,
            };
        let refusal = || {
            Refusal::new(
                RefusalCode::NotObservable202,
                format!(
                    "{quantity}: missing or mismatched Circular p. {page} PDF headline or attribution"
                ),
            )
        };
        let headline = series.headline.as_ref().ok_or_else(refusal)?;
        let reading = &headline.reading.source;
        let at = &reading.locator;
        if series.selection.start_year != 2023
            || series.selection.end_year != 2025
            || series.definition.id != definition
            || headline.kind != kind
            || reading.quantity != quantity
            || reading.basis != basis
            || at.doc != "Barrick_InformationCircular_2026.pdf"
            || headline.reading.document.kind != "information_circular"
            || at.page != page
            || at.table != "Non-Financial Performance Measures"
            || at.row != "Reserve Replacement (net of depletion)"
            || at.col != label
        {
            return Err(refusal());
        }
        let Token::Point(point) = reading.value else {
            return Err(refusal());
        };
        let amount = i64::try_from(point.mantissa)
            .ok()
            .filter(|_| point.scale == 0)
            .ok_or_else(refusal)?;
        let claims = loaded
            .claims
            .iter()
            .find(|c| c.derived().value.series_id == series.selection.id)
            .ok_or_else(refusal)?;
        let cross_cites = claims
            .inputs()
            .iter()
            .filter(|c| c.value.role != InputRole::Headline)
            .map(|c| {
                let input = &c.value.reading.source;
                format!(
                    "{{\"at\":{},\"sha256\":{},\"claim_id\":{}}}",
                    js(&input.locator.to_string()),
                    js(&input.doc_sha256),
                    js(&c.claim_id.to_string())
                )
            })
            .collect::<Vec<_>>()
            .join(",");
        let source = &headline.reading.document;
        let value = Cited::Extracted {
            v: OperandValue::Int(amount),
            at: at.to_string(),
            sha256: reading.doc_sha256.clone(),
        };
        let as_printed = if kind == HeadlineKind::Approximate {
            format!("close to {}%", reading.token)
        } else {
            format!("{}%", reading.token)
        };
        let page_label = format!("p. {} (PDF p. {page})", page - 6);
        let json = format!(
            "{{\"id\":{},\"evidence\":\"quoted\",\"value\":{},\"qualification\":{},\"as_printed\":{},\
             \"label\":{{\"period\":\"2023-2025\",\"window\":\"three years ended December 31, 2025\",\
             \"basis\":\"reserve replacement excluding acquisitions and divestments\",\"metal_coverage\":{},\
             \"denominator\":\"depletion\",\"ownership_basis\":\"attributable\",\"currency\":null,\"unit\":\"percent\"}},\
             \"filed_page\":{{\"doc_id\":{},\"url\":{},\"page_or_section\":{},\"sha256\":{},\"at\":{},\"published_at\":{}}},\
             \"cross_cites\":[{cross_cites}],\"recomputation_claim_id\":{}}}",
            js(quantity),
            value.to_json(),
            js(kind.as_str()),
            js(&as_printed),
            js(metal),
            js(&source.file),
            js(&source.url),
            js(&page_label),
            js(&source.sha256),
            js(&at.to_string()),
            js(&source.published_at),
            js(&claims.derived().claim_id.to_string())
        );
        let claim = claims
            .inputs()
            .iter()
            .find(|c| c.value.role == InputRole::Headline)
            .ok_or_else(refusal)?;
        let metal_label = if metal == "gold" {
            "gold"
        } else {
            "gold equivalent at reserve prices"
        };
        let unit = format!(
            "of depletion (2023–2025 attributable {metal_label} reserve replacement excluding acquisitions and divestments, {})",
            kind.as_str()
        );
        let entry = claim_entry(claim, &as_printed, &unit)?;
        let anchors = vec![ReportAnchorRef {
            label: source.file.clone(),
            anchor_id: format!("{}-filed", entry.row.claim_id),
            sha256_hex: source.sha256.clone(),
            locator: format!("{page_label}, {at}"),
        }];
        figures.push(Quote {
            json,
            entry,
            anchors,
        });
    }
    Ok(figures)
}

pub(crate) fn bind(
    report: &mut PublicAssuranceReport,
    replacement: Option<&reserve::Loaded>,
) -> Result<Option<BoundFigures>, Refusal> {
    let mut results = workbook_quotes(report)?;
    if let Some(r) = replacement {
        results.extend(reserve_quotes(r)?);
    } else if results.is_empty() {
        return Ok(None);
    }
    let rows: Vec<_> = results.iter().map(|quote| quote.json.as_str()).collect();
    let figures = format!("[{}]", rows.join(","));
    let mut evidence = Encoder::new_frame(*b"M0FQ", 1);
    evidence.put_fixed(report.ledger_anchor.state_root.as_bytes());
    evidence.put_str(&figures);
    if let Some(r) = replacement {
        evidence.put_str(&r.digest);
    }
    report.ledger_anchor.state_root = blake3_hash(&evidence.finish());
    if results.is_empty() {
        return Ok(None);
    }
    let mut entries = Vec::with_capacity(results.len());
    let mut anchors = Vec::new();
    for quote in results {
        entries.push(quote.entry);
        anchors.extend(quote.anchors);
    }
    Ok(Some(BoundFigures {
        json: figures,
        entries,
        anchors,
    }))
}
