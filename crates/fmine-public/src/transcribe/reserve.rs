//! Source-bound reserve replacement shared by assurance, standalone readers and citation replay.
//! Determinism: Exact (registered inputs, canonical series order and rational arithmetic).

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use fmine_core::hash::{Digest32, sha256};
use fmine_evidence::{Refusal, RefusalCode};
use fmine_metrics::reserve_replacement::{self, ClaimBasis, ReplacementClaims, ReplacementReport};
use fmine_registry::metrics::MetricRegistry;
use fmine_registry::reserve_replacement::{ReplacementRegistry, parse_replacement_registry};
use fmine_registry::transcriptions::{Accepted, Agreement, Locator};

use super::{TranscriptionReport, check_docs, load_transcription_quantities_for_period_as_of};
use crate::js;
use crate::sources::{IssuerProfile, transcriptions_path};

pub const METRICS_PATH: &str = "registries/metrics.toml";
pub const BARRICK_BINDINGS: &str = "registries/reserve_replacement/barrick.toml";
pub const NO_CLAIM: &str = "Recomputes the declared reserve-replacement definitions from registered issuer assertions. \
    Closed half-last-digit rounding intervals are arithmetic assumptions, not a statistical confidence interval. \
    Approximate headlines supply no numerical tolerance. These checks do not verify physical reserves, classify \
    resources, certify disclosure, establish a complete historical information set or imply issuer affiliation.";

/// One authenticated source snapshot shared by the reserve report, disclosure lint and assurance.
pub struct Loaded {
    pub report: ReplacementReport,
    pub claims: Vec<ReplacementClaims>,
    pub pending: Vec<(Locator, String)>,
    pub digest: String,
    pub bindings_sha256: Digest32,
    pub rules_sha256: Digest32,
    body: String,
}

impl Loaded {
    pub fn to_json(&self) -> String {
        format!("{{\"digest\":{},{}", js(&self.digest), &self.body[1..])
    }
}

fn selected_quantities(
    bindings: &ReplacementRegistry,
) -> BTreeMap<(String, String), BTreeSet<String>> {
    let mut quantities: BTreeMap<(String, String), BTreeSet<String>> = BTreeMap::new();
    for series in &bindings.series {
        for year in &series.years {
            let keys = quantities
                .entry((year.doc.clone(), year.year.to_string()))
                .or_default();
            keys.extend([year.net_change.clone(), year.depletion.clone()]);
        }
        if let Some(aggregate) = &series.aggregate {
            quantities
                .entry((aggregate.doc.clone(), aggregate.period.clone()))
                .or_default()
                .extend([aggregate.net_change.clone(), aggregate.depletion.clone()]);
        }
        if let Some(headline) = &series.headline {
            quantities
                .entry((headline.doc.clone(), headline.period.clone()))
                .or_default()
                .insert(headline.quantity.clone());
        }
    }
    quantities
}

struct Rules {
    bindings: ReplacementRegistry,
    metrics: MetricRegistry,
    bindings_sha256: Digest32,
    rules_sha256: Digest32,
}

fn read_rules(root: &Path, path: &Path, issuer: &str) -> Result<Rules, Refusal> {
    let read = |path: &Path, what: &str| {
        std::fs::read_to_string(path).map_err(|e| {
            Refusal::new(
                RefusalCode::InputMissingOrUnreadable506,
                format!("{what} {}: {e}", path.display()),
            )
        })
    };
    let invalid = |what| Refusal::new(RefusalCode::NotObservable202, what);
    let bindings_text = read(&root.join(path), "reserve bindings")?;
    let bindings = parse_replacement_registry(&bindings_text, issuer)
        .map_err(|e| invalid(format!("reserve bindings: {e}")))?;
    let metrics_text = read(&root.join(METRICS_PATH), "metric definitions")?;
    Ok(Rules {
        bindings,
        metrics: MetricRegistry::parse(&metrics_text)
            .map_err(|e| invalid(format!("metric definitions: {e}")))?,
        bindings_sha256: sha256(bindings_text.as_bytes()),
        rules_sha256: sha256(metrics_text.as_bytes()),
    })
}

fn check_pending(agreement: &Agreement) -> Result<(), Refusal> {
    let clashes = agreement.accepted_pending_clashes();
    if clashes.is_empty() {
        return Ok(());
    }
    Err(Refusal::new(
        RefusalCode::NotObservable202,
        format!(
            "reserve quantity has competing pending readings: {}",
            clashes.join("; ")
        ),
    ))
}

/// DESIGN. Reserve headlines opt into the retrospective public report. Use only the bytes and
/// readings checked on the same report, including pending candidates for the selected quantities.
pub fn in_assurance(
    root: &Path,
    profile: &IssuerProfile,
    readings: Option<&TranscriptionReport>,
) -> Result<Option<Loaded>, Refusal> {
    let Some(t) = readings.filter(|_| profile.issuer == "barrick" && profile.through.is_none())
    else {
        return Ok(None);
    };
    let headline = |q: &str| matches!(q, "rr_gold_headline" | "rr_geo_headline");
    if !t.agreement.accepted.iter().any(|r| headline(&r.quantity))
        && !t
            .agreement
            .rejected_quantities
            .values()
            .flatten()
            .any(|q| headline(q))
    {
        return Ok(None);
    }
    let rules = read_rules(root, Path::new(BARRICK_BINDINGS), &profile.issuer)?;
    let selected = selected_quantities(&rules.bindings);
    let mut agreement = t.agreement.clone();
    agreement.accepted.retain(|r| {
        selected
            .get(&(r.locator.doc.clone(), r.period.clone()))
            .is_some_and(|k| k.contains(&r.quantity))
            && t.documents
                .iter()
                .any(|d| d.file == r.locator.doc && d.sha256 == r.doc_sha256)
    });
    agreement.single_reader.retain(|(loc, _)| {
        selected.iter().any(|((doc, _), keys)| {
            doc == &loc.doc
                && agreement
                    .rejected_quantities
                    .get(loc)
                    .is_none_or(|q| q.is_empty() || !q.is_disjoint(keys))
        })
    });
    check_pending(&agreement)?;
    assess(
        &rules,
        profile,
        &agreement.accepted,
        agreement.single_reader,
        None,
    )
    .map(Some)
}

/// Standalone and disclosure-lint readers may select a narrower, dated population.
pub fn load(
    profile: &IssuerProfile,
    issuer: &str,
    bindings_path: &Path,
    as_of: Option<&str>,
    root: &Path,
) -> Result<Loaded, Refusal> {
    if profile.issuer != issuer {
        return Err(Refusal::new(
            RefusalCode::NotObservable202,
            format!(
                "source registry issuer {} does not match requested issuer {}",
                profile.issuer, issuer
            ),
        ));
    }
    let rules = read_rules(root, bindings_path, issuer)?;
    let quantities = selected_quantities(&rules.bindings);
    // Check the entire declared source population before opening any PDF. A missing reading cannot
    // hide a post-cut document or shrink the denominator to the remaining usable years.
    let selected_docs: BTreeSet<_> = quantities.keys().map(|(doc, _)| doc.as_str()).collect();
    for doc in &selected_docs {
        let selected: Vec<_> = profile
            .documents
            .iter()
            .filter(|d| d.file == *doc)
            .collect();
        let [document] = selected.as_slice() else {
            return Err(Refusal::new(
                RefusalCode::NotObservable202,
                format!("reserve selector {doc} must name exactly one registered document"),
            ));
        };
        if as_of.is_some_and(|cut| document.published_at.as_str() > cut) {
            return Err(Refusal::new(
                RefusalCode::TemporalConeViolation110,
                format!(
                    "reserve document {doc} is public from {}, after the requested evidence cut",
                    document.published_at
                ),
            ));
        }
    }
    let mut accepted = Vec::new();
    let mut pending = Vec::new();
    let mut checked = BTreeSet::new();
    for ((doc, period), keys) in &quantities {
        let keys: Vec<_> = keys.iter().cloned().collect();
        let Some(report) = load_transcription_quantities_for_period_as_of(
            profile,
            root,
            as_of.unwrap_or("9999-12-31"),
            &keys,
            Some(doc),
            period,
        )?
        else {
            return Err(Refusal::new(
                RefusalCode::InputMissingOrUnreadable506,
                format!(
                    "reserve operands require {}",
                    transcriptions_path(root, issuer).display()
                ),
            ));
        };
        check_pending(&report.agreement)?;
        checked.extend(report.documents.into_iter().map(|d| d.file));
        accepted.extend(report.agreement.accepted);
        pending.extend(report.agreement.single_reader);
    }
    let unchecked: Vec<_> = profile
        .documents
        .iter()
        .filter(|d| selected_docs.contains(d.file.as_str()) && !checked.contains(&d.file))
        .collect();
    check_docs(&unchecked, root)?;
    accepted.sort_by(|a, b| a.locator.cmp(&b.locator));
    assess(&rules, profile, &accepted, pending, as_of)
}

fn assess(
    rules: &Rules,
    profile: &IssuerProfile,
    accepted: &[Accepted],
    mut pending: Vec<(Locator, String)>,
    as_of: Option<&str>,
) -> Result<Loaded, Refusal> {
    pending.sort();
    let report = reserve_replacement::assess(
        &rules.bindings,
        &rules.metrics,
        accepted,
        &profile.documents,
    );
    let claims = report
        .claims(ClaimBasis::IssuerAssertions)
        .map_err(|reason| Refusal::new(RefusalCode::NotObservable202, reason))?;
    let claims_json = claims
        .iter()
        .map(ReplacementClaims::to_json)
        .collect::<Vec<_>>()
        .join(",");
    let pending_json = pending
        .iter()
        .map(|(at, reader)| {
            format!(
                "{{\"locator\":{},\"reader\":{}}}",
                js(&at.to_string()),
                js(reader)
            )
        })
        .collect::<Vec<_>>()
        .join(",");
    let as_of = as_of.map_or_else(|| "null".into(), js);
    let body = format!(
        "{{\"schema\":\"fmine.reserve-replacement.report.v1\",\"lane\":\"public\",\"gate_eligible\":false,\
         \"issuer\":{},\"bindings_sha256\":{},\"rules_sha256\":{},\"as_of\":{as_of},\
         \"checks\":{},\"claims\":[{claims_json}],\"pending_readings\":[{pending_json}],\"no_claim\":{}}}",
        js(&profile.issuer),
        js(&rules.bindings_sha256.to_hex()),
        js(&rules.rules_sha256.to_hex()),
        report.to_json(),
        js(NO_CLAIM),
    );
    let digest = sha256(format!("fmine.reserve-replacement.report.v1\0{body}").as_bytes()).to_hex();
    Ok(Loaded {
        report,
        claims,
        pending,
        digest,
        bindings_sha256: rules.bindings_sha256,
        rules_sha256: rules.rules_sha256,
        body,
    })
}
