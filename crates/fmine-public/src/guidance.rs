//! Public guidance completion (BD-342): source selection for the exact metric kernel.
//!
//! DESIGN: accepted two-reader quantities pair `guidance_<site>_production_koz` with
//! `guidance_<site>_aisc_usd_per_oz` or `tcc_usd_per_oz` for gold, or `production_kt` with the explicitly selected
//! `aisc_usd_per_lb` or `c1_usd_per_lb` for copper. Each selected cost metric requires its own assertion and actuals.
//! Hyphens in the site key become underscores; period is `YYYYFY`. Basis is `100%` or `attributable:n/d`;
//! AISC additionally declares `;aisc=issuer-reported-per-sold-oz` or `-lb`; gold TCC declares
//! `;tcc=issuer-reported-per-sold-oz`. Copper sales use an explicit
//! million-pound row or a source-bound exact conversion of a declared kt sales row; production is never
//! substituted for sales. The assertion compares
//! the issuer's reported metric, never
//! an adjusted metric or an inferred WGC definition. Guidance limits are exact; actual cells use closed
//! half-last-place rounding intervals. Source publication dates are not guessed from workbook quarters.
//!
//! The sales scenario repeats the preceding year's FY-minus-YTD sales, with both cited vintages retained.
//! It is an assumption, not a forecast. T1 jointly replays complete original-vintage rolling windows,
//! preserving each source quarter and its sales/rate dependence. No usable history is T3. Neither tier
//! supplies a probability or a physical-capacity verdict. A separate optional T2 production comparison
//! binds same-period technical-report limits or declared plan/nameplate scenarios. Its absence or failure
//! remains T3/indeterminate and never substitutes for a joint production-cost witness.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use fmine_claim::{
    AdditivityClass, Claim, Confidentiality, Representation, SpatialSupport, UuTerm,
};
use fmine_core::anchor::SourceAnchor;
use fmine_core::hash::{Digest32, blake3_hash, sha256};
use fmine_evidence::{
    EpistemicStatus, EvidenceClass, KnowledgeState, KuKind, Refusal, RefusalCode,
};
use fmine_metrics::guidance::{
    self as kernel, CompletionInputs, CompletionReport, CostMetric, GuidanceFamily, Ownership,
    Period, Quantity, QuantityKind,
};
use fmine_numerics::exact_feas::{Convention, Interval, Rat};
use fmine_registry::sources::{is_date, is_quarter};
use fmine_registry::transcriptions::{Accepted, Agreement, Decimal, Locator, Token, parse_token};
use fmine_units::UnitsError;

use crate::js;
use crate::key::{KeyedCell, OwnershipBasis, PublicValue, Scope, Vintage};
use crate::sources::{IssuerProfile, RegisteredSource, SourceKind, load_issuer_profile};
use crate::transcribe::{
    CheckedDocument, TranscriptionReport, load_transcription_quantities_as_of,
};

pub mod capacity;
pub mod history;
pub mod track_record;

const COST_BASIS: &str = "issuer-reported-per-sold-oz";
const COPPER_SALES: [&str; 2] = [
    "site::sales (millions of pounds)",
    "site::sales (thousands of tonnes)",
];
const COPPER_SALES_RULE: &str = "guidance.copper-sales.kt-to-million-lb/1";
const COPPER_SALES_DEFINITION: &str =
    "Exact mass conversion: kt * 100000000/45359237 = million lb (international avoirdupois pound)";
pub const COPPER_PRODUCTION_MLB: &str = "site::production (millions of pounds)";
const COPPER_PRODUCTION_RULE: &str = "guidance.copper-production.million-lb-to-kt/1";
const COPPER_PRODUCTION_DEFINITION: &str =
    "Exact mass conversion: million lb * 45359237/100000000 = kt (international avoirdupois pound)";
pub const NO_CLAIM: &str = "Arithmetic and finite historical-window comparisons under a declared sales assumption; no forecast, probability of meeting guidance, mine-wide physical-capacity conclusion or regulatory claim.";

type Result<T> = std::result::Result<T, Refusal>;

#[derive(Debug, Clone)]
pub struct GuidanceCompletionReport {
    pub inputs: CompletionInputs,
    pub completion: CompletionReport,
    pub history: kernel::quarters::QuarterlyHistoryReport,
    pub history_exclusions: Vec<history::HistoryExclusion>,
    pub history_sources: Vec<history::HistorySourceWindow>,
    pub technical: capacity::TechnicalAssessment,
    /// Digest of the deterministic report body, including the requested cut and every selected source.
    pub digest: Digest32,
    body: String,
}

impl GuidanceCompletionReport {
    #[must_use]
    pub fn to_json(&self) -> String {
        format!("{{\"digest\":{},{}}}", js(&self.digest.to_hex()), self.body)
    }
}

fn refuse(code: RefusalCode, why: impl Into<String>) -> Refusal {
    Refusal::new(code, format!("guidance completion: {}", why.into()))
}

fn exact<T>(r: std::result::Result<T, UnitsError>) -> Result<T> {
    r.map_err(|e| refuse(RefusalCode::NumericalCertificateFailed207, e.to_string()))
}

fn bounds(lo: Rat, hi: Rat) -> Interval {
    Interval {
        lo,
        hi,
        lo_strict: false,
        hi_strict: false,
    }
}

fn decimal(d: Decimal) -> Result<Rat> {
    let den = 10_i128.checked_pow(d.scale).ok_or_else(|| {
        refuse(
            RefusalCode::NumericalCertificateFailed207,
            "decimal scale overflow",
        )
    })?;
    exact(Rat::new(d.mantissa, den))
}

fn token_interval(token: Token, rounded: bool) -> Result<Interval> {
    match token {
        Token::Range(lo, hi) if !rounded => Ok(bounds(decimal(lo)?, decimal(hi)?)),
        Token::Point(d) if !rounded => Ok(bounds(decimal(d)?, decimal(d)?)),
        Token::Point(d) => {
            let step = decimal(Decimal { mantissa: 1, ..d })?;
            let half = exact(step.checked_div(Rat::from_integer(2)))?;
            Convention::Closed.interval(decimal(d)?, half).map_err(|e| {
                refuse(
                    RefusalCode::NumericalCertificateFailed207,
                    format!("rounding interval: {e:?}"),
                )
            })
        }
        Token::Range(..) => Err(refuse(
            RefusalCode::SourceCellUnusable208,
            "an actual cell must print one number",
        )),
        Token::AtMost(_) | Token::AtLeast(_) => Err(refuse(
            RefusalCode::SourceCellUnusable208,
            "a one-sided assertion cannot supply a finite interval",
        )),
    }
}

fn ownership(text: &str) -> Result<Ownership> {
    if text == "100%" {
        return Ok(Ownership::Full);
    }
    if let Some(share) = text.strip_prefix("attributable:")
        && let Some((n, d)) = share.split_once('/')
        && let (Ok(n), Ok(d)) = (n.parse::<i128>(), d.parse::<i128>())
        && n > 0
        && n <= d
    {
        return Ok(Ownership::Attributable {
            share: exact(Rat::new(n, d))?,
        });
    }
    Err(refuse(
        RefusalCode::UndeclaredUnitBasisOrTz107,
        format!("basis {text:?} must state 100% or attributable:n/d"),
    ))
}

fn cell_ownership(basis: OwnershipBasis) -> Result<Ownership> {
    match basis {
        OwnershipBasis::Consolidated100 => Ok(Ownership::Full),
        OwnershipBasis::Attributable { num, den, .. } => Ok(Ownership::Attributable {
            share: exact(Rat::new(i128::from(num), i128::from(den)))?,
        }),
        OwnershipBasis::Unprinted => Err(refuse(
            RefusalCode::UndeclaredUnitBasisOrTz107,
            "source ownership basis is unprinted; it cannot be treated as 100%",
        )),
    }
}

fn request(through: &str, as_of: &str) -> Result<(u16, u8)> {
    if !is_quarter(through) || !is_date(as_of) {
        return Err(refuse(
            RefusalCode::UndeclaredUnitBasisOrTz107,
            "expected through YYYYQn and as-of YYYY-MM-DD",
        ));
    }
    let year = through[..4]
        .parse::<u16>()
        .map_err(|_| refuse(RefusalCode::SupportMismatch102, "invalid year"))?;
    let quarter = through.as_bytes()[5] - b'0';
    if year <= 1 || quarter == 4 {
        return Err(refuse(
            RefusalCode::SupportMismatch102,
            "completion needs Q1, Q2 or Q3 and a preceding year",
        ));
    }
    let day = if quarter == 1 { 31 } else { 30 };
    let end = format!("{year:04}-{:02}-{day}", quarter * 3);
    if as_of < end.as_str() {
        return Err(refuse(
            RefusalCode::AssayLookahead108,
            "as-of precedes the end of the requested YTD actuals",
        ));
    }
    Ok((year, quarter * 3))
}

/// Canonical site spelling shared by guidance quantities and report selectors.
pub fn site_key(subject: &str) -> String {
    subject
        // The registered Mine Stats header prints Zaldívar; its transcription key is ASCII "zaldivar".
        .replace(['í', 'Í'], "i")
        .to_ascii_lowercase()
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join("-")
}

fn cost_key(metric: CostMetric) -> &'static str {
    metric.as_str()
}

fn families(metric: CostMetric) -> &'static [GuidanceFamily] {
    match metric {
        CostMetric::Aisc => &[GuidanceFamily::Gold, GuidanceFamily::Copper],
        CostMetric::C1 => &[GuidanceFamily::Copper],
        CostMetric::Tcc => &[GuidanceFamily::Gold],
    }
}

fn family_quantities(site: &str, family: GuidanceFamily, metric: CostMetric) -> [String; 2] {
    let stem = format!("guidance_{}", site.replace('-', "_"));
    // The caller enumerates only `families(metric)`; admission also checks `metric.rate_kind(family)`.
    let (volume, rate) = match family {
        GuidanceFamily::Gold => ("koz", "oz"),
        GuidanceFamily::Copper => ("kt", "lb"),
    };
    let cost = cost_key(metric);
    [
        format!("{stem}_production_{volume}"),
        format!("{stem}_{cost}_usd_per_{rate}"),
    ]
}

fn guidance_quantities(site: &str, metric: CostMetric) -> Vec<String> {
    families(metric)
        .iter()
        .flat_map(|family| family_quantities(site, *family, metric))
        .collect()
}

fn rate_definition(kind: QuantityKind) -> Option<&'static str> {
    match kind {
        QuantityKind::AiscUsdPerSoldOz | QuantityKind::TccUsdPerSoldOz => Some(COST_BASIS),
        QuantityKind::AiscUsdPerSoldLb | QuantityKind::C1UsdPerSoldLb => {
            Some("issuer-reported-per-sold-lb")
        }
        _ => None,
    }
}

fn quantity_unit(kind: QuantityKind) -> &'static str {
    match kind {
        QuantityKind::ProductionKoz | QuantityKind::SoldKoz => "koz",
        QuantityKind::ProductionKt => "kt",
        QuantityKind::SoldMillionLb => "Mlb",
        QuantityKind::AiscUsdPerSoldOz | QuantityKind::TccUsdPerSoldOz => "usd_per_oz",
        QuantityKind::AiscUsdPerSoldLb | QuantityKind::C1UsdPerSoldLb => "usd_per_lb",
        QuantityKind::AiscSpendUsdMillion
        | QuantityKind::C1SpendUsdMillion
        | QuantityKind::TccSpendUsdMillion => "usd_m",
    }
}

fn production_line(family: GuidanceFamily, ownership: Ownership) -> &'static str {
    match (family, ownership) {
        (GuidanceFamily::Gold, Ownership::Full) => "summary:au_prod_100_koz",
        (GuidanceFamily::Gold, _) => "summary:au_prod_attr_koz",
        (GuidanceFamily::Copper, Ownership::Full) => "summary:cu_prod_100_kt",
        (GuidanceFamily::Copper, _) => "summary:cu_prod_attr_kt",
    }
}

fn source_lines(
    family: GuidanceFamily,
    ownership: Ownership,
    metric: CostMetric,
) -> Result<[&'static str; 2]> {
    metric.rate_kind(family)?;
    let rate = match metric {
        CostMetric::Tcc => "summary:tcc_usd_per_oz",
        CostMetric::C1 => "summary:c1_usd_per_lb",
        CostMetric::Aisc if family == GuidanceFamily::Gold => "summary:aisc_usd_per_oz",
        CostMetric::Aisc => "summary:aisc_usd_per_lb",
    };
    Ok([production_line(family, ownership), rate])
}

fn sales_lines(family: GuidanceFamily) -> &'static [&'static str] {
    match family {
        GuidanceFamily::Gold => &["summary:au_sold_attr_koz"],
        GuidanceFamily::Copper => &COPPER_SALES,
    }
}

fn guidance_rows<'a>(
    report: &'a TranscriptionReport,
    site: &str,
    year: u16,
    as_of: &str,
    metric: CostMetric,
) -> Result<([&'a Accepted; 2], &'a CheckedDocument, GuidanceFamily)> {
    use RefusalCode::{NoClaimInDomain201, NonIdentifiableAttribution104, NotObservable202};
    let keys = guidance_quantities(site, metric);
    let period = format!("{year}FY");
    let agreement = &report.agreement;
    if !agreement.is_consistent() {
        return Err(refuse(NotObservable202, "guidance readers disagree"));
    }
    let rows = agreement.accepted.iter().filter(|a| a.period == period);
    let eligible = report
        .documents
        .iter()
        .filter(|d| is_date(&d.published_at) && d.published_at.as_str() <= as_of);
    let candidates = eligible.clone().filter(|d| {
        rows.clone()
            .any(|a| a.locator.doc == d.file && keys.contains(&a.quantity))
    });
    let Some(doc) = candidates.clone().max_by_key(|d| &d.published_at) else {
        let why = format!("no two-reader {period} guidance for {site} published by {as_of}");
        return Err(refuse(NoClaimInDomain201, why));
    };
    if agreement.single_reader.iter().any(|(at, _)| {
        eligible
            .clone()
            .any(|d| d.file == at.doc && d.published_at >= doc.published_at)
    }) {
        return Err(refuse(
            NotObservable202,
            "a document at or after the selected guidance vintage has pending single-reader rows; complete agreement before selecting older guidance",
        ));
    }
    if candidates
        .filter(|d| d.published_at == doc.published_at)
        .count()
        != 1
    {
        return Err(refuse(
            NonIdentifiableAttribution104,
            "more than one guidance document has the latest publication date",
        ));
    }
    let rows = rows.filter(|a| a.locator.doc == doc.file);
    let mut matches = families(metric).iter().copied().filter(|family| {
        let keys = family_quantities(site, *family, metric);
        rows.clone().any(|a| keys.contains(&a.quantity))
    });
    let (Some(family), None) = (matches.next(), matches.next()) else {
        return Err(refuse(
            NonIdentifiableAttribution104,
            "latest guidance must identify one production family for the selected cost metric",
        ));
    };
    let [production, cost] = family_quantities(site, family, metric);
    let row = |key: &str| {
        let mut found = rows.clone().filter(|a| a.quantity == key);
        let (Some(a), None) = (found.next(), found.next()) else {
            let why = format!("{} needs exactly one agreed {key} row", doc.file);
            return Err(refuse(NotObservable202, why));
        };
        if a.doc_sha256 != doc.sha256 || a.readers.iter().collect::<BTreeSet<_>>().len() < 2 {
            let why = format!(
                "{} lacks two distinct readers of the checked bytes",
                a.locator
            );
            return Err(refuse(NotObservable202, why));
        }
        Ok(a)
    };
    Ok(([row(&production)?, row(&cost)?], doc, family))
}

fn sha_bytes(hex: &str) -> Result<[u8; 32]> {
    fmine_calib::record::parse_hex32(&hex.to_ascii_lowercase())
        .ok_or_else(|| refuse(RefusalCode::DigestMismatch505, "invalid document sha256"))
}

#[allow(
    clippy::too_many_arguments,
    reason = "source quantity plus its explicit Claim metadata"
)]
fn quantity_claim(
    metric: &str,
    value: Quantity,
    evidence: EvidenceClass,
    epistemic: EpistemicStatus,
    state: KnowledgeState,
    uu_terms: Vec<UuTerm>,
    parents: Vec<fmine_claim::ClaimId>,
    anchors: Vec<SourceAnchor>,
) -> Claim<Quantity> {
    let additivity = if rate_definition(value.kind).is_some() {
        AdditivityClass::IntensiveWeighted
    } else {
        AdditivityClass::ExtensiveAdditive
    };
    let tag = value.canonical_tag();
    Claim::new(
        metric,
        value,
        &tag,
        Representation::Deterministic,
        SpatialSupport::PeriodAggregate,
        additivity,
        evidence,
        epistemic,
        state,
        Confidentiality::public(),
        uu_terms,
        parents,
        anchors,
    )
}

fn guidance_claim(
    a: &Accepted,
    subject: &str,
    year: u16,
    kind: QuantityKind,
    synthetic: bool,
) -> Result<Claim<Quantity>> {
    if a.reparse().ok() != Some(a.value) {
        return Err(refuse(
            RefusalCode::FrozenRecordMutation507,
            format!(
                "{}: guidance interpretation differs from its agreed token",
                a.locator
            ),
        ));
    }
    let (basis, definition) = if let Some(definition) = rate_definition(kind) {
        let metric = cost_key(CostMetric::from_rate_kind(kind)?);
        let basis = a
            .basis
            .strip_suffix(&format!(";{metric}={definition}"))
            .ok_or_else(|| {
                refuse(
                    RefusalCode::UndeclaredUnitBasisOrTz107,
                    format!("{} must explicitly match {metric}={definition}", a.locator),
                )
            })?;
        (basis, definition)
    } else {
        (a.basis.as_str(), "")
    };
    let expected_unit = quantity_unit(kind);
    if a.unit != expected_unit {
        return Err(refuse(
            RefusalCode::BasisMismatch105,
            format!("{}: unit {:?} is not {expected_unit}", a.locator, a.unit),
        ));
    }
    Ok(quantity_claim(
        &a.quantity,
        Quantity {
            subject: subject.into(),
            period: Period {
                year,
                first_month: 1,
                last_month: 12,
            },
            ownership: ownership(basis)?,
            kind,
            definition: definition.into(),
            interval: token_interval(a.value, false)?,
        },
        if synthetic {
            EvidenceClass::Assumed
        } else {
            EvidenceClass::ISSUER
        },
        EpistemicStatus::KnownKnown,
        KnowledgeState::Known,
        vec![],
        vec![],
        vec![SourceAnchor::new(
            &a.locator.doc,
            sha_bytes(&a.doc_sha256)?,
            a.locator.to_string(),
        )],
    ))
}

fn select_lines<'a>(
    cells: &'a [KeyedCell],
    subject: &str,
    release: &str,
    period: &str,
    lines: &[&str],
) -> Result<&'a KeyedCell> {
    let mut matches = cells.iter().filter(|c| {
        c.key.subject == subject
            && c.key.reporting_vintage.release == release
            && c.key.scope == Scope::Site
            && lines.contains(&c.key.line.label.as_str())
            && c.key.valid_period.code() == period
    });
    let line = || lines.join(" or ");
    match (matches.next(), matches.next()) {
        (Some(one), None) => Ok(one),
        (None, _) => Err(refuse(
            RefusalCode::NoClaimInDomain201,
            format!("no {subject} {} for {period} in release {release}", line()),
        )),
        _ => Err(refuse(
            RefusalCode::NonIdentifiableAttribution104,
            format!(
                "multiple {subject} {} cells for {period} in release {release}",
                line()
            ),
        )),
    }
}

// DESIGN (bd-230t.1). Only operating evidence linked to the original workbook can
// complete a missing copper basis. The raw Claim and its value tag stay untouched.
type OperatingShares = BTreeMap<Vintage, BTreeMap<String, SourceAnchor>>;

fn workbook<'a>(profile: &'a IssuerProfile, v: &Vintage) -> Option<&'a RegisteredSource> {
    profile.sources.iter().find(|s| {
        s.kind == SourceKind::MineStats && s.quarter == v.release && s.sha256_hex == v.file_sha256
    })
}

fn operating_share<'a>(c: &KeyedCell, shares: &'a OperatingShares) -> Option<&'a SourceAnchor> {
    if !needs_operating_share(c) {
        return None;
    }
    shares.get(&c.key.reporting_vintage)?.get(&c.key.subject)
}

fn needs_operating_share(c: &KeyedCell) -> bool {
    const GOLD: [&str; 4] = [
        "summary:au_sold_attr_koz",
        "summary:cos_usd_per_oz",
        "summary:aisc_usd_per_oz",
        "summary:tcc_usd_per_oz",
    ];
    let key = &c.key;
    let line = key.line.label.as_str();
    key.ownership_basis == OwnershipBasis::Unprinted
        && key.scope == Scope::Site
        && (COPPER_SALES.contains(&line)
            || (key.issuer == "barrick" && key.subject == "Hemlo" && GOLD.contains(&line))
            || matches!(
                line,
                COPPER_PRODUCTION_MLB
                    | "summary:cos_usd_per_lb"
                    | "summary:aisc_usd_per_lb"
                    | "summary:c1_usd_per_lb"
            ))
}

fn operating_shares(
    root: &Path,
    profile: &IssuerProfile,
    as_of: &str,
    cells: &[KeyedCell],
    selected: impl Fn(&KeyedCell, &str) -> bool,
) -> Result<OperatingShares> {
    let mut needed = BTreeMap::new();
    for c in cells.iter().filter(|c| needs_operating_share(c)) {
        let site = site_key(&c.key.subject);
        let vintage = &c.key.reporting_vintage;
        if selected(c, &site)
            && let Some(book) = workbook(profile, vintage)
            && let Some(link) = profile.workbook_filings.get(&book.file_name)
        {
            let stem = site.replace('-', "_");
            let release = vintage.release.to_ascii_lowercase();
            let id = format!("workbook_ownership_{stem}_{release}");
            needed.insert(id, (vintage, &c.key.subject, link));
        }
    }
    let mut shares = OperatingShares::new();
    if needed.is_empty() {
        return Ok(shares);
    }
    let keys: Vec<_> = needed.keys().cloned().collect();
    let Some(report) = load_transcription_quantities_as_of(profile, root, as_of, &keys, None)?
    else {
        return Ok(shares);
    };
    let agreed = &report.agreement;
    for (key, (vintage, subject, link)) in needed {
        let mut rows = agreed.accepted.iter().filter(|a| a.quantity == key);
        let Some(a) = rows.next() else { continue };
        let Some(doc) = profile.documents.iter().find(|d| d.file == a.locator.doc) else {
            continue;
        };
        let (page, table) = (a.locator.page, a.locator.table.as_str());
        let gold = "Production and Cost Summary - Gold (continued)";
        let source = (profile.issuer.as_str(), subject.as_str(), a.period.as_str());
        let header = match source {
            ("barrick", "Lumwana" | "Hemlo", "2023Q1") => (68, "Endnote 2: Attributable basis"),
            ("barrick", "Hemlo", "2023Q4") => (24, gold),
            ("barrick", "Hemlo", "2024Q4") => (12, gold),
            ("barrick", "Hemlo", "2025Q4") => (12, "Operating Division Guidance – Divested Sites"),
            ("barrick", "Hemlo", "2023Q2" | "2023Q3" | "2024Q2") => (36, "Operating Performance"),
            ("barrick", "Hemlo", "2024Q1") => (35, "Operating Performance"),
            ("barrick", "Hemlo", "2024Q3" | "2025Q3") => (28, "Operating Performance"),
            ("barrick", "Hemlo", "2025Q1") => (22, "Operating Performance"),
            ("barrick", "Hemlo", "2025Q2") => (27, "Operating Performance"),
            ("barrick", "Hemlo", _) => continue,
            _ => (page, "Summary of Operating and Financial Data"),
        };
        // FACT (bd-bi9f.17). The FY2024 gold summary is in the same filing's results release.
        let linked = if source == ("barrick", "Hemlo", "2024Q4") {
            doc.kind == "results_release"
                && profile.workbook_filings.values().any(|s| {
                    s.pdf_sha256 == link.pdf_sha256
                        && s.accession.is_some()
                        && s.accession == link.accession
                        && s.operating_ownership_pdf_sha256.as_ref() == Some(&doc.sha256)
                })
        } else {
            doc.kind == "mda" && doc.url == link.pdf_url && doc.sha256 == link.pdf_sha256
        };
        if rows.next().is_none()
            && agreed.is_complete_for_prefix(&key)
            && a.period == vintage.release
            && a.locator.row == *subject
            && a.token == "100%"
            && a.unit == "percent"
            && a.basis == "operating_site_ownership"
            && a.locator.col == "Ownership"
            && doc.sha256 == a.doc_sha256
            && linked
            && (page, table) == header
        {
            let at = format!("{} = {}", a.locator, a.token);
            let anchor = SourceAnchor::new(&a.locator.doc, sha_bytes(&a.doc_sha256)?, at);
            shares
                .entry(vintage.clone())
                .or_default()
                .insert(a.locator.row.clone(), anchor);
        }
    }
    Ok(shares)
}

fn actual_claim(
    c: &KeyedCell,
    kind: QuantityKind,
    shares: &OperatingShares,
) -> Result<Claim<Quantity>> {
    use RefusalCode::{
        BasisMismatch105, CalibrationRequired205, DigestMismatch505, FrozenRecordMutation507,
        MnpiWall301, NonAdditiveAverage103, NotObservable202, SourceCellUnusable208,
        StaleAnchor502, SupportMismatch102,
    };
    let reject = |code, detail: &str| Err(refuse(code, format!("{}: {detail}", c.locator)));
    if matches!(c.claim.representation, Representation::Placeholder { .. }) {
        return reject(SourceCellUnusable208, "placeholder actual");
    }
    if !c.claim.confidentiality().is_public() {
        return reject(MnpiWall301, "non-public actual");
    }
    if c.claim.stale || c.claim.calibration_failed {
        let code = if c.claim.stale {
            StaleAnchor502
        } else {
            CalibrationRequired205
        };
        return reject(code, "stale or failed-calibration source Claim");
    }
    if !matches!(
        c.claim.state,
        KnowledgeState::Known | KnowledgeState::Estimated
    ) {
        return reject(NotObservable202, "source Claim is not usable");
    }
    if c.claim.support != SpatialSupport::PeriodAggregate {
        return reject(SupportMismatch102, "expected period aggregate");
    }
    let additivity = if rate_definition(kind).is_some() {
        AdditivityClass::IntensiveWeighted
    } else {
        AdditivityClass::ExtensiveAdditive
    };
    if c.claim.additivity != additivity {
        return reject(NonAdditiveAverage103, "wrong additivity");
    }
    // DESIGN (BD-342): conversion must not mint fresh provenance for an edited public assertion.
    c.claim.check_id()?;
    if c.claim.metric_key != c.key.line.label
        || c.claim.value_tag() != crate::key::canonical_value_tag(&c.key, &c.claim.value)
    {
        return reject(FrozenRecordMutation507, "source key or value changed");
    }
    if !c.claim.anchors.iter().any(|anchor| {
        Digest32(anchor.artifact_sha256).to_hex() == c.key.reporting_vintage.file_sha256
    }) {
        return reject(DigestMismatch505, "missing source vintage anchor");
    }
    let PublicValue::Number {
        displayed: Ok(text),
        under_status: None,
        ..
    } = &c.claim.value
    else {
        return reject(SourceCellUnusable208, "missing, unreadable or restricted");
    };
    let unit = quantity_unit(kind);
    let line = c.key.line.label.as_str();
    // DESIGN (bd-230t.4). One kt contains 10^9 g and one Mlb contains 10^6 lb.
    // Select by the registered interpretation, never a workbook's stale printed label.
    let grams = fmine_units::AVDP_LB_TO_GRAMS_NUM;
    let scale = 1000 * fmine_units::AVDP_LB_TO_GRAMS_DEN;
    let input = c.key.unit.as_str();
    let native = match kind {
        QuantityKind::SoldMillionLb => line == COPPER_SALES[0],
        _ => line != COPPER_PRODUCTION_MLB,
    };
    let token = match parse_token(text) {
        Ok(token) => token,
        Err(e) => return reject(SourceCellUnusable208, &e),
    };
    let mut interval = token_interval(token, true)?;
    let mut evidence = c.claim.evidence;
    let mut convert = |num, den| -> Result<()> {
        let factor = exact(Rat::new(num, den))?;
        interval.lo = exact(interval.lo.checked_mul(factor))?;
        interval.hi = exact(interval.hi.checked_mul(factor))?;
        evidence = evidence.meet(EvidenceClass::Derived);
        Ok(())
    };
    let (metric, definition) = match (kind, line, input) {
        (QuantityKind::ProductionKt, COPPER_PRODUCTION_MLB, "Mlb") => {
            convert(grams, scale)?;
            (COPPER_PRODUCTION_RULE, COPPER_PRODUCTION_DEFINITION)
        }
        (QuantityKind::SoldMillionLb, sales, "kt") if sales == COPPER_SALES[1] => {
            convert(scale, grams)?;
            (COPPER_SALES_RULE, COPPER_SALES_DEFINITION)
        }
        _ if native && input == unit => (line, rate_definition(kind).unwrap_or("")),
        _ => return reject(BasisMismatch105, &format!("expected {unit}, found {input}")),
    };
    let ((year, first_month), (_, last_month)) = c.key.valid_period.months();
    let mut anchors = c.claim.anchors.clone();
    let ownership = if let Some(anchor) = operating_share(c, shares) {
        anchors.push(anchor.clone());
        evidence = evidence
            .meet(EvidenceClass::ISSUER)
            .meet(EvidenceClass::Derived);
        Ownership::Full
    } else {
        cell_ownership(c.key.ownership_basis)?
    };
    Ok(quantity_claim(
        metric,
        Quantity {
            subject: c.key.subject.clone(),
            period: Period {
                year,
                first_month,
                last_month,
            },
            ownership,
            kind,
            definition: definition.into(),
            interval,
        },
        evidence,
        c.claim.epistemic,
        c.claim.state,
        c.claim.uu_terms.clone(),
        vec![c.claim.claim_id],
        anchors,
    ))
}

fn period_code(year: u16, months: u8) -> String {
    let suffix = match months {
        3 => "Q1",
        6 => "H1",
        9 => "9M",
        _ => "FY",
    };
    format!("{year}{suffix}")
}

#[allow(
    clippy::too_many_arguments,
    reason = "requested evidence cut, required sources and independently scoped optional technical evidence"
)]
fn assemble(
    issuer: &str,
    site: &str,
    through: &str,
    as_of: &str,
    availability: &crate::sources::PublicationCut,
    transcripts: &TranscriptionReport,
    cells: &[KeyedCell],
    shares: &OperatingShares,
    technical_source: Result<Option<&TranscriptionReport>>,
    synthetic: bool,
    metric: CostMetric,
) -> Result<GuidanceCompletionReport> {
    let (year, months) = request(through, as_of)?;
    let subjects: BTreeSet<_> = cells
        .iter()
        .filter(|c| site_key(&c.key.subject) == site)
        .map(|c| c.key.subject.as_str())
        .collect();
    let mut subjects = subjects.into_iter();
    let (Some(subject), None) = (subjects.next(), subjects.next()) else {
        let why = format!("site key {site:?} does not identify one source subject");
        return Err(refuse(RefusalCode::NoClaimInDomain201, why));
    };
    let (guidance, doc, family) = guidance_rows(transcripts, site, year, as_of, metric)?;
    let rate_kind = metric.rate_kind(family)?;
    let annual = |row, kind| guidance_claim(row, subject, year, kind, synthetic);
    let production_guidance = annual(guidance[0], family.production_kind())?;
    let aisc_guidance = annual(guidance[1], rate_kind)?;
    let [prod_line, rate_line] = source_lines(family, production_guidance.value.ownership, metric)?;
    let sold_lines = sales_lines(family);
    let ytd = period_code(year, months);
    let current = |lines: &[&str]| select_lines(cells, subject, through, &ytd, lines);
    let production = current(&[prod_line])?;
    let sold = current(sold_lines)?;
    let aisc = current(&[rate_line])?;
    let prior = year - 1;
    let sales = |months| {
        let release = format!("{prior}Q{}", months / 3);
        let period = period_code(prior, months);
        select_lines(cells, subject, &release, &period, sold_lines)
    };
    let historic_ytd = sales(months)?;
    let historic_fy = sales(12)?;
    let (fy, hytd) = (
        actual_claim(historic_fy, family.sold_kind(), shares)?,
        actual_claim(historic_ytd, family.sold_kind(), shares)?,
    );
    if fy.value.ownership != hytd.value.ownership
        || fy.value.ownership != production_guidance.value.ownership
    {
        return Err(refuse(
            RefusalCode::BasisMismatch105,
            "historical sales and current guidance have different ownership bases; a divestment or share change needs an explicit bridge",
        ));
    }
    let mut anchors = fy.anchors.clone();
    anchors.extend(hytd.anchors.iter().cloned());
    let mut uu_terms = fy.uu_terms.clone();
    for term in &hytd.uu_terms {
        if !uu_terms.iter().any(|u| u.scenario_id == term.scenario_id) {
            uu_terms.push(term.clone());
        }
    }
    let remaining_sold = quantity_claim(
        "guidance.remaining_sold.historical_persistence/1",
        Quantity {
            subject: subject.into(),
            period: Period {
                year,
                first_month: months + 1,
                last_month: 12,
            },
            ownership: fy.value.ownership,
            kind: family.sold_kind(),
            definition: String::new(),
            interval: bounds(
                exact(fy.value.interval.lo.checked_sub(hytd.value.interval.hi))?,
                exact(fy.value.interval.hi.checked_sub(hytd.value.interval.lo))?,
            ),
        },
        EvidenceClass::Assumed.meet(fy.evidence).meet(hytd.evidence),
        EpistemicStatus::KnownUnknown(KuKind::Parametric)
            .and(fy.epistemic)
            .and(hytd.epistemic),
        KnowledgeState::Estimated,
        uu_terms,
        vec![fy.claim_id, hytd.claim_id],
        anchors,
    );
    let inputs = CompletionInputs {
        production_guidance,
        aisc_guidance,
        ytd_production: actual_claim(production, family.production_kind(), shares)?,
        ytd_sold: actual_claim(sold, family.sold_kind(), shares)?,
        ytd_aisc: actual_claim(aisc, rate_kind, shares)?,
        remaining_sold,
    };
    let completion = kernel::complete(&inputs)?;
    let historical = history::compare_with_shares(&inputs, cells, shares)?;
    let technical = capacity::assess(
        &completion.remaining_production,
        technical_source,
        site,
        as_of,
        synthetic,
    );
    let selected = [production, sold, aisc, historic_fy, historic_ytd];
    let sources = selected
        .iter()
        .map(|c| c.to_json())
        .collect::<Vec<_>>()
        .join(",");
    let rows = guidance.iter().map(|a| format!("{{\"locator\":{},\"sha256\":{},\"token\":{},\"quantity\":{},\"unit\":{},\"basis\":{},\"period\":{},\"reader_count\":{}}}", js(&a.locator.to_string()), js(&a.doc_sha256), js(&a.token), js(&a.quantity), js(&a.unit), js(&a.basis), js(&a.period), a.readers.len())).collect::<Vec<_>>().join(",");
    let cost = cost_key(metric);
    let frontier = completion
        .frontier
        .iter()
        .map(|p| {
            format!(
                "{{\"annual_{cost}\":{},\"remaining_{cost}_spend\":{},\"remaining_{cost}_rate\":{}}}",
                quantity_json(&p.annual_aisc),
                quantity_json(&p.remaining_aisc_spend),
                quantity_json(&p.remaining_aisc_rate)
            )
        })
        .collect::<Vec<_>>()
        .join(",");
    let sales_scenario = match family {
        GuidanceFamily::Gold => {
            "ASSUMPTION: repeat preceding-year FY-minus-YTD sold ounces, using that year's corresponding registered releases; not a forecast"
        }
        GuidanceFamily::Copper => {
            "ASSUMPTION: repeat preceding-year FY-minus-YTD copper sales in millions of pounds, using that year's corresponding registered releases; not a forecast"
        }
    };
    let (version, metric_field) = match metric {
        CostMetric::Aisc => (1, ""),
        CostMetric::C1 => (2, ",\"cost_metric\":\"c1\""),
        CostMetric::Tcc => (3, ",\"cost_metric\":\"tcc\""),
    };
    let cost_label = cost.to_ascii_uppercase();
    let body = format!(
        "\"schema\":\"fmine.guidance.completion.v{version}\"{metric_field},\"lane\":{},\"gate_eligible\":false,\"issuer\":{},\"site\":{},\"through\":{},\"as_of\":{},\"workbooks_available_by\":{},\"source_availability\":{},\"availability_basis\":\"declared publication where cited; retrieval upper bound otherwise; no proof of historical registry existence\",\"guidance_published_at\":{},\"guidance_published_at_basis\":{},\"envelope_tier\":{},\"verdict\":{},\"sales_scenario\":{},\"seasonality\":\"Same-season rolling windows are marked as calendar context only; all equal-duration windows enter the historical comparison.\",\"inputs\":{{\"production_guidance\":{},\"{cost}_guidance\":{},\"ytd_production\":{},\"ytd_sold\":{},\"ytd_{cost}\":{},\"remaining_sold\":{}}},\"requirements\":{{\"remaining_production\":{},\"ytd_{cost}_spend\":{},\"remaining_{cost}_rate\":{},\"remaining_{cost}_spend\":{}}},\"frontier\":[{}],\"spending_requirement\":{},\"guidance_sources\":[{}],\"source_claims\":[{}],\"historical_sales\":[{},{}],\"history\":{},\"technical\":{},\"warnings\":[\"Historical remaining sales subtract two published vintages; restatements and future inventory changes are not predicted.\",\"{cost_label} comparisons require the two-reader assertion of the same issuer-reported definition; adjusted guidance is not supported.\",\"Historical joint tests and technical production comparisons retain separate tiers and assumptions; no technical input supplies a joint production-cost witness.\"],\"no_claim\":{}",
        js(if synthetic { "synthetic" } else { "public" }),
        js(issuer),
        js(site),
        js(through),
        js(as_of),
        availability
            .available_by
            .as_deref()
            .map_or_else(|| "null".into(), js),
        crate::sources::availability_json(&availability.sources),
        js(&doc.published_at),
        js(&doc.published_at_basis),
        js(history::tier(&historical.comparison)),
        js(history::verdict(&historical.comparison)),
        js(sales_scenario),
        quantity_json(&inputs.production_guidance),
        quantity_json(&inputs.aisc_guidance),
        quantity_json(&inputs.ytd_production),
        quantity_json(&inputs.ytd_sold),
        quantity_json(&inputs.ytd_aisc),
        quantity_json(&inputs.remaining_sold),
        quantity_json(&completion.remaining_production),
        quantity_json(&completion.ytd_aisc_spend),
        quantity_json(&completion.remaining_aisc_rate),
        quantity_json(&completion.remaining_aisc_spend),
        frontier,
        js(match completion.spending_requirement {
            kernel::SpendingRequirement::Nonnegative => "nonnegative",
            kernel::SpendingRequirement::IncludesNegative => "includes_negative",
            kernel::SpendingRequirement::EntirelyNegative => "entirely_negative",
        }),
        rows,
        sources,
        quantity_json(&fy),
        quantity_json(&hytd),
        history::to_json(&historical, metric),
        capacity::to_json(&technical),
        js(NO_CLAIM)
    );
    Ok(GuidanceCompletionReport {
        inputs,
        completion,
        history: historical.comparison,
        history_exclusions: historical.exclusions,
        history_sources: historical.sources,
        technical,
        digest: blake3_hash(body.as_bytes()),
        body,
    })
}

fn anchor_json(a: &SourceAnchor) -> String {
    format!(
        "{{\"file\":{},\"sha256\":{},\"locator\":{}}}",
        js(&a.artifact_path),
        js(&Digest32(a.artifact_sha256).to_hex()),
        js(&a.locator)
    )
}

fn claim_fields<T>(c: &Claim<T>) -> String {
    let anchors = c
        .anchors
        .iter()
        .map(anchor_json)
        .collect::<Vec<_>>()
        .join(",");
    let parents = c
        .parents
        .iter()
        .map(|p| js(&p.to_string()))
        .collect::<Vec<_>>()
        .join(",");
    let uu_terms = c.uu_terms.iter().map(|u| format!("{{\"scenario_id\":{},\"description\":{},\"downside_exposure_usd_m\":{},\"trigger_indicator\":{}}}", js(&u.scenario_id), js(&u.description), if u.downside_exposure_usd_m.is_finite() { u.downside_exposure_usd_m.to_string() } else { "null".into() }, js(&u.trigger_indicator))).collect::<Vec<_>>().join(",");
    format!(
        "\"claim_id\":{},\"metric\":{},\"representation\":\"deterministic_exact_set\",\"support\":\"period_aggregate\",\"additivity\":{},\"evidence\":{},\"epistemic\":{},\"knowledge\":{},\"confidentiality\":\"public\",\"calibration\":\"not_a_probability\",\"uu_terms\":[{}],\"parents\":[{}],\"anchors\":[{}]",
        js(&c.claim_id.to_string()),
        js(&c.metric_key),
        js(&format!("{:?}", c.additivity)),
        js(&format!("{:?}", c.evidence)),
        js(&format!("{:?}", c.epistemic)),
        js(&format!("{:?}", c.state)),
        uu_terms,
        parents,
        anchors
    )
}

fn quantity_json(c: &Claim<Quantity>) -> String {
    let q = &c.value;
    let rat = |r: Rat| js(&format!("{}/{}", r.num(), r.den()));
    let basis = match q.ownership {
        Ownership::Full => "{\"kind\":\"100_percent\"}".into(),
        Ownership::Attributable { share } => {
            format!("{{\"kind\":\"attributable\",\"share\":{}}}", rat(share))
        }
    };
    let converted = |from: &str, to: &str, factor: &str| {
        format!(
            ",\"conversion\":{{\"rule\":{},\"source_unit\":\"{from}\",\"target_unit\":\"{to}\",\"factor\":\"{factor}\"}}",
            js(&c.metric_key)
        )
    };
    let conversion = match c.metric_key.as_str() {
        COPPER_SALES_RULE => converted("kt", "Mlb", "100000000/45359237"),
        COPPER_PRODUCTION_RULE => converted("Mlb", "kt", "45359237/100000000"),
        _ => String::new(),
    };
    format!(
        "{{{},\"subject\":{},\"year\":{},\"first_month\":{},\"last_month\":{},\"ownership_basis\":{},\"kind\":{},\"definition\":{}{conversion},\"interval\":{{\"lo\":{},\"hi\":{},\"closed\":true}}}}",
        claim_fields(c),
        js(&q.subject),
        q.period.year,
        q.period.first_month,
        q.period.last_month,
        basis,
        js(match q.kind {
            QuantityKind::ProductionKoz => "production_koz",
            QuantityKind::SoldKoz => "sold_koz",
            QuantityKind::AiscUsdPerSoldOz => "aisc_usd_per_sold_oz",
            QuantityKind::AiscSpendUsdMillion => "aisc_spend_usd_m",
            QuantityKind::ProductionKt => "production_kt",
            QuantityKind::SoldMillionLb => "sold_million_lb",
            QuantityKind::AiscUsdPerSoldLb => "aisc_usd_per_sold_lb",
            QuantityKind::C1UsdPerSoldLb => "c1_usd_per_sold_lb",
            QuantityKind::C1SpendUsdMillion => "c1_spend_usd_m",
            QuantityKind::TccUsdPerSoldOz => "tcc_usd_per_sold_oz",
            QuantityKind::TccSpendUsdMillion => "tcc_spend_usd_m",
        }),
        js(&q.definition),
        rat(q.interval.lo),
        rat(q.interval.hi)
    )
}

/// Reads registered bytes only. Missing guidance transcriptions refuse; no fixture replaces an issuer input.
pub fn run_public(
    root: &Path,
    issuer: &str,
    site: &str,
    through: &str,
    as_of: &str,
) -> Result<GuidanceCompletionReport> {
    run_public_with_metric(root, issuer, site, through, as_of, CostMetric::Aisc)
}

/// DESIGN (BD-342): selects the issuer's TCC, C1 or AISC definition before reading guidance or history.
/// TCC requires gold and C1 requires copper; AISC never fills a missing assertion or actual of either.
pub fn run_public_with_metric(
    root: &Path,
    issuer: &str,
    site: &str,
    through: &str,
    as_of: &str,
    metric: CostMetric,
) -> Result<GuidanceCompletionReport> {
    request(through, as_of)?;
    if issuer == crate::synthetic::SYNTHETIC_ISSUER {
        return Err(refuse(
            RefusalCode::NoClaimInDomain201,
            "use the explicitly synthetic guidance run for invented inputs",
        ));
    }
    let profile = load_issuer_profile(root, issuer)?.through(through)?;
    let (claims, availability) = crate::key::mine_stats::load_claims_as_of(&profile, root, as_of)?;
    let transcripts = load_transcription_quantities_as_of(&profile, root, as_of, &guidance_quantities(site, metric), None)?.ok_or_else(|| refuse(RefusalCode::NoClaimInDomain201, format!("registries/transcriptions/{issuer}.toml is absent; two readers must transcribe the guidance with registered document hashes and publication dates")))?;
    let technical = load_transcription_quantities_as_of(
        &profile,
        root,
        as_of,
        &capacity::quantities(site),
        None,
    );
    assemble(
        issuer,
        site,
        through,
        as_of,
        &availability,
        &transcripts,
        &claims.claims,
        &operating_shares(root, &profile, as_of, &claims.claims, |_, name| {
            name == site
        })?,
        technical.as_ref().map(Option::as_ref).map_err(Clone::clone),
        false,
        metric,
    )
}

/// A deterministic invented example through the same source-selection and completion path, never gate evidence.
pub fn run_synthetic() -> Result<GuidanceCompletionReport> {
    let (transcripts, cells) = synthetic_evidence()?;
    let technical = capacity::synthetic_report()?;
    assemble(
        "synthetic",
        "example-mine",
        "2030Q2",
        "2030-07-31",
        &crate::sources::PublicationCut {
            available_by: Some("2030-07-31".into()),
            sources: Vec::new(),
        },
        &transcripts,
        &cells,
        &OperatingShares::new(),
        Ok(Some(&technical)),
        true,
        CostMetric::Aisc,
    )
}

fn synthetic_evidence() -> Result<(TranscriptionReport, Vec<KeyedCell>)> {
    use crate::key::{LineKey, PublicKey, ShareSource, Vintage};
    let digest = sha256(b"synthetic guidance 2030: production 200-230 koz; AISC 1520-1680 USD per sold ounce; attributable 4/5");
    let mut accepted = Vec::new();
    for (suffix, token, unit, basis) in [
        ("production_koz", "200 - 230", "koz", "attributable:4/5"),
        (
            "aisc_usd_per_oz",
            "1520 - 1680",
            "usd_per_oz",
            "attributable:4/5;aisc=issuer-reported-per-sold-oz",
        ),
    ] {
        accepted.push(Accepted {
            locator: Locator {
                doc: "synthetic-guidance.txt".into(),
                page: 1,
                table: "Invented annual guidance".into(),
                row: "Example Mine".into(),
                col: suffix.into(),
            },
            doc_sha256: digest.to_hex(),
            token: token.into(),
            value: parse_token(token).map_err(crate::input_refusal)?,
            quantity: format!("guidance_example_mine_{suffix}"),
            unit: unit.into(),
            basis: basis.into(),
            period: "2030FY".into(),
            readers: vec!["synthetic-reader-a".into(), "synthetic-reader-b".into()],
        });
    }
    let report = TranscriptionReport {
        registry: "synthetic:invented-two-reader-agreement".into(),
        documents: vec![CheckedDocument {
            file: "synthetic-guidance.txt".into(),
            kind: "synthetic".into(),
            published_at: "2030-01-15".into(),
            published_at_basis: "DESIGN: invented publication date".into(),
            sha256: digest.to_hex(),
        }],
        entries: 4,
        agreement: Agreement {
            accepted,
            ..Agreement::default()
        },
        tie: None,
    };
    let mut cells = Vec::new();
    for (release, period, field, token) in [
        ("2030Q2", "2030H1", "au_prod_attr_koz", "68"),
        ("2030Q2", "2030H1", "au_sold_attr_koz", "60"),
        ("2030Q2", "2030H1", "aisc_usd_per_oz", "2283"),
        ("2029Q4", "2029FY", "au_sold_attr_koz", "210"),
        ("2029Q2", "2029H1", "au_sold_attr_koz", "70"),
        ("2029Q3", "2029Q3", "au_prod_attr_koz", "70"),
        ("2029Q3", "2029Q3", "au_sold_attr_koz", "70"),
        ("2029Q3", "2029Q3", "aisc_usd_per_oz", "1300"),
        ("2029Q4", "2029Q4", "au_prod_attr_koz", "70"),
        ("2029Q4", "2029Q4", "au_sold_attr_koz", "70"),
        ("2029Q4", "2029Q4", "aisc_usd_per_oz", "1350"),
    ] {
        let bytes = format!("synthetic|{release}|{period}|{field}|{token}|attributable:4/5");
        let digest = sha256(bytes.as_bytes());
        let key = PublicKey {
            issuer: "synthetic".into(),
            subject: "Example Mine".into(),
            valid_period: crate::key::parse_period_code(period)
                .ok_or_else(|| crate::input_refusal("synthetic period"))?,
            reporting_vintage: Vintage {
                release: release.into(),
                file_sha256: digest.to_hex(),
            },
            ownership_basis: OwnershipBasis::Attributable {
                num: 4,
                den: 5,
                source: ShareSource::Printed,
            },
            scope: Scope::Site,
            unit: if field == "aisc_usd_per_oz" {
                "usd_per_oz".into()
            } else {
                "koz".into()
            },
            line: LineKey {
                label: format!("summary:{field}"),
                occurrence: 0,
            },
        };
        let path = format!("synthetic/{release}/{field}.txt");
        let value = PublicValue::Number {
            stored: token.into(),
            displayed: Ok(token.into()),
            under_status: None,
        };
        let tag = crate::key::canonical_value_tag(&key, &value);
        let claim = Claim::new(
            &key.line.label,
            value,
            &tag,
            Representation::Deterministic,
            SpatialSupport::PeriodAggregate,
            if field == "aisc_usd_per_oz" {
                AdditivityClass::IntensiveWeighted
            } else {
                AdditivityClass::ExtensiveAdditive
            },
            EvidenceClass::Assumed,
            EpistemicStatus::KnownUnknown(KuKind::Parametric),
            KnowledgeState::Estimated,
            Confidentiality::public(),
            vec![],
            vec![],
            vec![SourceAnchor::new(&path, digest.0, "invented value")],
        );
        cells.push(KeyedCell {
            locator: path,
            printed_basis: key.ownership_basis,
            key,
            claim,
            basis_evidence: None,
            status_evidence: None,
            label_as_printed: None,
            unit_evidence: None,
        });
    }
    Ok((report, cells))
}

include!("../../xtask/testdata/public_guidance_admission_contract.rs");
