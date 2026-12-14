//! DESIGN (BD-346.S1): registered single-site HTML assertions enter the existing exact mirror.
//! Original HTML Claims remain parents. A machine extraction never invents PDF pages or readers.

use super::*;
use fmine_claim::{AdditivityClass, Representation, SpatialSupport};
use fmine_evidence::KnowledgeState;
use fmine_io::numtok::Dec;
use fmine_metrics::mirror::{MirrorQuantity, READING_METRIC};
use fmine_metrics::roll_forward::quarter::Printed;
use fmine_public::html::HtmlClaim;
use fmine_public::key::{OwnershipBasis, PublicValue, Scope, canonical_value_tag};
use fmine_public::mirror::PAIR_REGISTRY_GOLDEN_SHA256;
use std::fmt::Write as _;

#[derive(Debug, Clone)]
pub(super) struct Evidence {
    pub(super) json: String,
    pub(super) markdown_rows: String,
}

fn decimal(value: Dec) -> Result<Rat> {
    10_i128
        .checked_pow(value.scale)
        .and_then(|den| Rat::new(value.mantissa, den).ok())
        .ok_or_else(|| {
            fail(
                RefusalCode::NumericalCertificateFailed207,
                "HTML decimal cannot be represented exactly",
            )
        })
}

fn projected<T>(
    source: &HtmlClaim,
    metric: &str,
    value: T,
    tag: &str,
    additivity: AdditivityClass,
    ownership: Option<&Claim<Rat>>,
) -> Claim<T> {
    let parent = &source.cell.claim;
    let mut parents = vec![parent.claim_id];
    let mut anchors = parent.anchors.clone();
    if let Some(ownership) = ownership {
        parents.push(ownership.claim_id);
        anchors.extend(ownership.anchors.clone());
    }
    anchors.sort();
    anchors.dedup();
    Claim::new(
        metric,
        value,
        tag,
        Representation::Deterministic,
        SpatialSupport::PeriodAggregate,
        additivity,
        parent.evidence.meet(EvidenceClass::Derived),
        parent.epistemic,
        parent.state,
        parent.confidentiality().clone(),
        parent.uu_terms.clone(),
        parents,
        anchors,
    )
}

fn reading(
    source: &HtmlClaim,
    selected: &Selection,
    reporter: &ReporterSelection,
    kind: MirrorMetric,
    perimeter: &Perimeter,
) -> Result<(Claim<MirrorReading>, Option<Claim<Rat>>)> {
    let invalid = || {
        fail(
            RefusalCode::SourceCellUnusable208,
            format!(
                "{} requires an unflagged native amount and explicit printed ownership",
                source.value_source.requested_locator
            ),
        )
    };
    let cell = &source.cell;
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
    if stored != &number.raw
        || displayed != &number.raw
        || number.percent
        || cell.claim.metric_key != cell.key.line.label
        || cell.claim.value_tag() != canonical_value_tag(&cell.key, &cell.claim.value)
        || cell.key.scope != Scope::Site
        || cell.key.issuer != reporter.issuer
        || cell.key.unit != kind.unit()
        || cell.printed_basis != cell.key.ownership_basis
        || cell.claim.additivity != AdditivityClass::ExtensiveAdditive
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
    let printed = Printed {
        value: decimal(number.value)?,
        step: decimal(number.step)?,
    };
    if printed.value.signum() < 0 {
        return Err(invalid());
    }
    let ownership = match cell.key.ownership_basis {
        OwnershipBasis::Consolidated100 => None,
        OwnershipBasis::Attributable { num, den, .. } => {
            let share = Rat::new(i128::from(num), i128::from(den)).map_err(|_| invalid())?;
            let tag = format!(
                "html-ownership:{}/{};single-site:{};pair-registry:{PAIR_REGISTRY_GOLDEN_SHA256}",
                share.num(),
                share.den(),
                selected.asset
            );
            Some(projected(
                source,
                "mirror.ownership_fraction",
                share,
                &tag,
                AdditivityClass::NonAdditive,
                None,
            ))
        }
        OwnershipBasis::Unprinted => return Err(invalid()),
    };
    let value = MirrorReading {
        reporter: reporter.issuer.clone(),
        source: source.value_source.anchor.clone(),
        basis_source: None,
        perimeter: perimeter.clone(),
        quantity: MirrorQuantity {
            subject: selected.asset.clone(),
            period: selected.period,
            ownership: ownership.as_ref().map_or(Ownership::Full, |share| {
                Ownership::Attributable { share: share.value }
            }),
            kind,
            capex_basis: None,
            interval: printed.interval().map_err(|error| {
                fail(
                    RefusalCode::NumericalCertificateFailed207,
                    error.to_string(),
                )
            })?,
        },
    };
    let tag = value.canonical_tag();
    let claim = projected(
        source,
        READING_METRIC,
        value,
        &tag,
        AdditivityClass::ExtensiveAdditive,
        ownership.as_ref(),
    );
    Ok((claim, ownership))
}

pub(super) fn load(
    root: &Path,
    selected: &Selection,
    reporter: &ReporterSelection,
    definitions: &Path,
) -> Result<(Source, Vec<Claim<MirrorReading>>)> {
    let pair = check_registered_pair_boundary(selected)?.ok_or_else(|| {
        fail(
            RefusalCode::NonIdentifiableAttribution104,
            "HTML mirror needs a registered, dated single-site JV perimeter",
        )
    })?;
    let [subject] = pair.operations else {
        return Err(fail(
            RefusalCode::NonIdentifiableAttribution104,
            "HTML group mirrors need source-backed complete operation membership; a group name is insufficient",
        ));
    };
    let (kind, metric) = match selected.metric {
        MetricSelection::Single(MirrorMetric::ProductionKoz) => {
            (MirrorMetric::ProductionKoz, "html:gold_production_koz")
        }
        MetricSelection::Single(MirrorMetric::SoldKoz) => {
            (MirrorMetric::SoldKoz, "html:gold_sales_koz")
        }
        MetricSelection::Single(MirrorMetric::CopperProductionKt) => (
            MirrorMetric::CopperProductionKt,
            "html:copper_production_kt",
        ),
        MetricSelection::Single(MirrorMetric::CopperSoldKt) => {
            (MirrorMetric::CopperSoldKt, "html:copper_sales_kt")
        }
        _ => {
            return Err(fail(
                RefusalCode::NonIdentifiableAttribution104,
                "HTML mirror admits native production or sold quantities; capital/cost definitions need their own source bindings",
            ));
        }
    };
    let profile = load_issuer_profile(root, &reporter.issuer)?;
    let document = profile
        .html_sources
        .iter()
        .find(|document| document.file == reporter.document)
        .ok_or_else(|| {
            fail(
                RefusalCode::NoClaimInDomain201,
                format!(
                    "{}/{} is not registered HTML",
                    reporter.issuer, reporter.document
                ),
            )
        })?;
    if !document.published_at_basis.starts_with("FACT: ") {
        return Err(fail(
            RefusalCode::NonIdentifiableAttribution104,
            "HTML actuals need an explicitly evidenced publication date",
        ));
    }
    if document.published_at > selected.as_of {
        return Err(fail(
            RefusalCode::AssayLookahead108,
            "HTML filing is later than the as-of cut",
        ));
    }
    if document.published_at < date_text(pair.period_end) {
        return Err(fail(
            RefusalCode::SupportMismatch102,
            "HTML complete-period actual cannot be published before its period ends",
        ));
    }
    let report =
        fmine_public::html::run(root, &reporter.issuer, definitions, Some(&selected.as_of))?;
    if report.sources.len() != 1
        || report.sources[0] != *document
        || !report.excluded_sources.is_empty()
        || report.claims.is_empty()
        || report.claims.len() > 2
        || report.claims.iter().any(|claim| {
            claim.cell.key.subject != *subject
                || claim.cell.key.valid_period.code() != period(selected.period)
                || claim.cell.key.line.label != metric
        })
    {
        return Err(fail(
            RefusalCode::SupportMismatch102,
            "HTML mapping must select only the requested document, single site, period and metric on at most one full and one attributable basis",
        ));
    }
    let perimeter = Perimeter {
        id: selected.asset.clone(),
        operations: vec![subject.to_ascii_lowercase().replace(' ', "-")],
        valid_from: pair.period_start,
        valid_through: pair.period_end,
    };
    let mut inputs = Vec::new();
    let mut ownership = None;
    let mut bases = std::collections::BTreeSet::new();
    let mut markdown_rows = String::new();
    for source in &report.claims {
        let (claim, share) = reading(source, selected, reporter, kind, &perimeter)?;
        if !bases.insert(share.is_some()) {
            return Err(fail(
                RefusalCode::NotObservable202,
                "HTML mirror cannot select between repeated ownership-basis assertions",
            ));
        }
        ownership = ownership.or(share);
        let basis = source
            .interpretations
            .iter()
            .find(|i| i.role == "ownership")
            .ok_or_else(|| {
                fail(
                    RefusalCode::SourceCellUnusable208,
                    "missing original HTML ownership label",
                )
            })?;
        let _ = writeln!(
            markdown_rows,
            "| {} | {}:{} | {} {} | {}; HTML extraction, independent review not recorded |",
            clean(&reporter.issuer),
            clean(&document.file),
            clean(&source.value_source.anchor.locator),
            clean(&source.value_source.text),
            kind.unit(),
            clean(&basis.source.text)
        );
        inputs.push(claim);
    }
    let evidence = Evidence {
        json: format!(
            "{{\"mode\":\"source_checked_html_mapping\",\"independent_reader_review\":\"not_recorded\",\"perimeter_policy\":\"registered_single_site_for_requested_period\",\"pair_registry_sha256\":{},\"perimeter_evidence\":{},\"perimeter\":{},\"source_claims\":{}}}",
            j(PAIR_REGISTRY_GOLDEN_SHA256),
            j(pair.perimeter_evidence),
            super::perimeter(&perimeter),
            crate::html::report_json(&report)?
        ),
        markdown_rows,
    };
    Ok((
        Source {
            issuer: reporter.issuer.clone(),
            document: SourceDocument {
                file: document.file.clone(),
                kind: "html".into(),
                url: document.url.clone(),
                bytes: document.bytes,
                sha256: document.sha256.clone(),
                published_at: document.published_at.clone(),
                published_at_basis: document.published_at_basis.clone(),
            },
            rows: Vec::new(),
            ownership,
            html: Some(evidence),
        },
        inputs,
    ))
}
