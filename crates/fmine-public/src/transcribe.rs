//! Transcribed values from registered PDF documents (bd-plx1), and the rounding-convention discovery they feed
//! (bd-4wvl.4 part 2).
//!
//! When `<workspace>/registries/transcriptions/<issuer>.toml` exists, a run checks the bytes of every document
//! it cites against the sources registry and refuses naming each missing (`FMINE-REF-506`, exit 5) or altered
//! (`FMINE-REF-505`, exit 8) file. It then applies the two-reader check and refuses (`FMINE-REF-202`, not
//! observable; exit 3), naming the locators, if any readers disagree; a locator only
//! one reader has entered is pending and reported. Accepted values that two or more documents print under one
//! quantity key with the same unit, basis and period form a tie. [`discover_tie_conventions`] then finds
//! which rounding convention each document uses. A quantity no convention reconciles is reported as a conflict with its locators, and the discovery is
//! re-run without it. Everything here is report-only: never a state, not in the state root. The file is absent
//! in CI and in a fresh clone (git-ignored pending OPEN-R7-1), and then the section is `null`.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::Path;

use fmine_core::hash::{Digest32, sha256};
use fmine_evidence::{Refusal, RefusalCode};
use fmine_metrics::cutoff::source::{self, SourceReport};
use fmine_numerics::exact_feas::discover::{
    Fit, Printed, TieDiscovery, TieFinding, TieRefusal, discover_tie_conventions,
};
use fmine_numerics::exact_feas::{Convention, Rat};
use fmine_registry::sources::is_date;
use fmine_registry::table_identities::parse_table_identities;
use fmine_registry::transcriptions::{
    Accepted, Agreement, Decimal, Locator, Token, TranscriptionRegistry, agree, agree_all_periods,
    load_optional_transcriptions, load_optional_transcriptions_all_periods,
};

use crate::js;
use crate::sources::{DocumentRow, IssuerProfile, transcriptions_path};

pub mod reserve;

/// One cited document whose bytes matched the registry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CheckedDocument {
    pub file: String,
    pub kind: String,
    pub published_at: String,
    pub published_at_basis: String,
    pub sha256: String,
}

/// The tie discovery over accepted values, with the irreconcilable quantities taken out.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TieOutcome {
    /// Quantities no convention reconciles, each with the locators that print it.
    pub conflicts: Vec<(String, Vec<Locator>)>,
    /// The discovery without the conflicts, if two or more documents still share a quantity.
    pub discovery: Option<TieDiscovery>,
}

/// What a run read from its transcription registry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TranscriptionReport {
    /// The registry file, relative to the workspace root.
    pub registry: String,
    /// Cited documents, in registry order.
    pub documents: Vec<CheckedDocument>,
    pub entries: usize,
    pub agreement: Agreement,
    /// `None` when no quantity is printed by two documents; `Err` names why the discovery was refused.
    pub tie: Option<Result<TieOutcome, String>>,
}

/// The registry and its digest also bind issuance to the recipe used for the calculation.
pub struct CutoffAppendix {
    pub registry: String,
    pub sha256: Digest32,
    pub report: SourceReport,
}

/// DESIGN (bd-oqh9). Assurance and saved citations use the same local definitions and
/// authenticated all-period readings. A submitted document never selects a recipe.
pub fn load_cutoff_appendix(
    root: &Path,
    profile: &IssuerProfile,
    transcriptions: Option<&TranscriptionReport>,
) -> Result<Option<CutoffAppendix>, Refusal> {
    if profile.through.is_some() {
        return Ok(None);
    }
    let registry = format!("registries/cutoff_definitions/{}.toml", profile.issuer);
    let path = root.join(&registry);
    if std::fs::symlink_metadata(&path).is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound) {
        return Ok(None);
    }
    let (text, anchor) = fmine_io::source::read(&path, "cutoff definitions", 4 * 1024 * 1024)?;
    let refuse = |reason| {
        Refusal::new(
            RefusalCode::NotObservable202,
            format!("{registry}: {reason}"),
        )
    };
    let definitions = parse_table_identities(&text, &profile.issuer, &profile.documents)
        .map_err(|e| refuse(e.to_string()))?;
    if definitions.cutoffs.is_empty()
        || !definitions.identities.is_empty()
        || !definitions.reserve_rows.is_empty()
        || !definitions.geo_checks.is_empty()
    {
        return Err(refuse(
            "expected only cutoff and cutoff_input declarations".into(),
        ));
    }
    let mut documents = Vec::new();
    let mut readings = Vec::new();
    if let Some(t) = transcriptions {
        for d in &profile.documents {
            if t.documents
                .iter()
                .any(|verified| verified.file == d.file && verified.sha256 == d.sha256)
            {
                documents.push(d.clone());
            }
        }
        let agreement = &t.agreement;
        // DESIGN. A pending competing locator cannot be ignored when choosing the source operand.
        for r in &agreement.accepted {
            if !agreement.single_reader.iter().any(|(loc, _)| {
                loc.doc == r.locator.doc
                    && agreement
                        .rejected_quantities
                        .get(loc)
                        .is_none_or(|keys| keys.is_empty() || keys.contains(&r.quantity))
            }) {
                readings.push(r.clone());
            }
        }
    }
    Ok(Some(CutoffAppendix {
        registry,
        sha256: Digest32(anchor.artifact_sha256),
        report: source::assess(&definitions.cutoffs, &readings, &documents),
    }))
}

/// Checks the cited documents' bytes, refusing with every missing or altered file named.
pub fn check_docs(cited: &[&DocumentRow], root: &Path) -> Result<Vec<CheckedDocument>, Refusal> {
    let (mut missing, mut altered, mut checked) = (Vec::new(), Vec::new(), Vec::new());
    for d in cited {
        let bytes = match std::fs::read(root.join(&d.dir).join(&d.file)) {
            Ok(b) => b,
            Err(e) => {
                missing.push(format!("{} ({e})", d.file));
                continue;
            }
        };
        let digest = sha256(&bytes).to_hex();
        if bytes.len() as u64 != d.bytes || digest != d.sha256 {
            altered.push(format!(
                "{} (registered {} bytes sha256 {}, found {} bytes sha256 {digest})",
                d.file,
                d.bytes,
                d.sha256,
                bytes.len()
            ));
            continue;
        }
        checked.push(CheckedDocument {
            file: d.file.clone(),
            kind: d.kind.clone(),
            published_at: d.published_at.clone(),
            published_at_basis: d.published_at_basis.clone(),
            sha256: d.sha256.clone(),
        });
    }
    if missing.is_empty() && altered.is_empty() {
        return Ok(checked);
    }
    let mut detail = format!(
        "{} of {} cited documents unusable",
        missing.len() + altered.len(),
        cited.len()
    );
    for (label, list) in [("missing", &missing), ("digest mismatch", &altered)] {
        if !list.is_empty() {
            let _ = write!(detail, "; {label}: {}", list.join(", "));
        }
    }
    Err(crate::files_refusal(&missing, &[], detail))
}

/// An exact rational and its rounding step from a printed decimal.
fn printed_value(d: Decimal) -> Result<(Rat, Rat), String> {
    let den = 10_i128
        .checked_pow(d.scale)
        .ok_or_else(|| "a scale too large".to_string())?;
    let value = Rat::new(d.mantissa, den).map_err(|e| format!("{e:?}"))?;
    let step = Rat::new(1, den).map_err(|e| format!("{e:?}"))?;
    Ok((value, step))
}

fn tie_refusal(e: &TieRefusal) -> String {
    match e {
        TieRefusal::NonPositiveStep(d, q) => format!("non-positive step at {d}/{q}"),
        TieRefusal::Duplicate(d, q) => format!("{d} prints {q} twice"),
        TieRefusal::DocumentCount(n) => format!("{n} documents share quantities (2 to 4 allowed)"),
        TieRefusal::Interval(d, q, e) => format!("interval at {d}/{q}: {e:?}"),
    }
}

fn by_quantity(accepted: &[Accepted]) -> BTreeMap<&str, Vec<&Accepted>> {
    let mut groups = BTreeMap::new();
    for reading in accepted {
        groups
            .entry(reading.quantity.as_str())
            .or_insert_with(Vec::new)
            .push(reading);
    }
    groups
}

/// Whether the cited readings declare one unit, ownership/metric basis and physical period.
/// Every accepted reading participates, including a range or bound that cannot enter a point comparison.
pub fn matching_context<'a>(mut readings: impl Iterator<Item = &'a Accepted>) -> bool {
    let Some(first) = readings.next() else {
        return true;
    };
    readings.all(|a| a.unit == first.unit && a.basis == first.basis && a.period == first.period)
}

/// Compare only shared, like-for-like point values. A context mismatch disqualifies its entire key
/// so selecting a subset of a mixed group cannot manufacture a convention or conflict.
pub fn tie_outcome(accepted: &[Accepted]) -> Option<Result<TieOutcome, String>> {
    let mut tied = Vec::new();
    for group in by_quantity(accepted).into_values() {
        if !matching_context(group.iter().copied()) {
            continue;
        }
        let points: Vec<_> = group
            .into_iter()
            .filter_map(|a| match a.value {
                Token::Point(d) => Some((a, d)),
                _ => None,
            })
            .collect();
        if let Some((first, _)) = points.first()
            && points
                .iter()
                .any(|(other, _)| other.locator.doc != first.locator.doc)
        {
            tied.extend(points);
        }
    }
    if tied.is_empty() {
        return None;
    }
    let mut printed = Vec::with_capacity(tied.len());
    for (a, d) in &tied {
        let (value, step) = match printed_value(*d) {
            Ok(v) => v,
            Err(e) => return Some(Err(format!("{}: {e}", a.locator))),
        };
        printed.push(Printed {
            document: a.locator.doc.clone(),
            quantity: a.quantity.clone(),
            printed: value,
            step,
        });
    }
    let first = match discover_tie_conventions(&printed) {
        Ok(t) => t,
        Err(e) => return Some(Err(tie_refusal(&e))),
    };
    let conflicts: Vec<(String, Vec<Locator>)> = first
        .conflicts
        .iter()
        .map(|q| {
            let at = tied
                .iter()
                .filter(|(a, _)| &a.quantity == q)
                .map(|(a, _)| a.locator.clone())
                .collect();
            (q.clone(), at)
        })
        .collect();
    if conflicts.is_empty() {
        return Some(Ok(TieOutcome {
            conflicts,
            discovery: Some(first),
        }));
    }
    let rest: Vec<Printed> = printed
        .into_iter()
        .filter(|p| !first.conflicts.contains(&p.quantity))
        .collect();
    let mut docs: Vec<&str> = rest.iter().map(|p| p.document.as_str()).collect();
    docs.sort_unstable();
    docs.dedup();
    let discovery = if docs.len() > 1 {
        match discover_tie_conventions(&rest) {
            Ok(t) => Some(t),
            Err(e) => return Some(Err(tie_refusal(&e))),
        }
    } else {
        None
    };
    Some(Ok(TieOutcome {
        conflicts,
        discovery,
    }))
}

/// Reads `<root>/registries/transcriptions/<issuer>.toml`, with `Ok(None)` for an absent entry.
/// An unusable entry refuses before checking the cited documents and reader agreement.
pub fn load_transcription_report(
    profile: &IssuerProfile,
    root: &Path,
) -> Result<Option<TranscriptionReport>, Refusal> {
    load_report(profile, root, None, None, false)
}

/// Full assurance admission retains comparative columns under their explicitly named periods.
/// All documents and locator readers remain checked; same-period duplicates and any reader
/// disagreement still refuse. Mixed-period quantities do not enter a cross-document rounding tie.
pub fn load_transcription_report_all_periods(
    profile: &IssuerProfile,
    root: &Path,
) -> Result<Option<TranscriptionReport>, Refusal> {
    load_report(
        profile,
        root,
        None,
        Some(QuantitySelection::AllPeriods),
        false,
    )
}

/// Loads only rows whose registered document was public by `as_of`. Future documents' bytes and
/// reader agreements cannot block an earlier evidence cut. Registry syntax and document identities
/// remain checked; the general assurance loader above still checks every cited document.
pub fn load_transcription_report_as_of(
    profile: &IssuerProfile,
    root: &Path,
    as_of: &str,
) -> Result<Option<TranscriptionReport>, Refusal> {
    load_report(profile, root, Some(as_of), None, false)
}

/// Loads selected quantities at an evidence cut. Every reader at a selected locator is retained, even
/// one who entered a different quantity key: scoping must not erase a disagreement. Optional analyses
/// can retain their own typed byte/agreement failure. `document` optionally limits the selected locators.
pub fn load_transcription_quantities_as_of(
    profile: &IssuerProfile,
    root: &Path,
    as_of: &str,
    quantities: &[String],
    document: Option<&str>,
) -> Result<Option<TranscriptionReport>, Refusal> {
    load_report(
        profile,
        root,
        Some(as_of),
        Some(QuantitySelection::Keys(quantities, document, None)),
        false,
    )
}

/// Select exact quantity keys in one reporting period and optional filing before reader agreement.
/// Every reader at a selected locator remains, including one who disagrees about period or quantity;
/// comparative columns cannot become duplicate current-period quantities or substitute for missing rows.
pub fn load_transcription_quantities_for_period_as_of(
    profile: &IssuerProfile,
    root: &Path,
    as_of: &str,
    quantities: &[String],
    document: Option<&str>,
    period: &str,
) -> Result<Option<TranscriptionReport>, Refusal> {
    load_report(
        profile,
        root,
        Some(as_of),
        Some(QuantitySelection::Keys(quantities, document, Some(period))),
        false,
    )
}

/// Selects all quantity keys with any `prefixes`, including unsupported metrics, before document checks and
/// agreement. All readers at selected locators remain; registry syntax and identities are checked globally.
pub fn load_transcription_prefixes(
    profile: &IssuerProfile,
    root: &Path,
    prefixes: &[&str],
    as_of: Option<&str>,
) -> Result<Option<TranscriptionReport>, Refusal> {
    load_report(
        profile,
        root,
        as_of,
        Some(QuantitySelection::Prefixes(prefixes, None)),
        false,
    )
}

/// Selects prefix-matching quantities at one exact period before agreement. Every reader at a
/// selected locator remains, including a reader who disagrees about its period or quantity.
/// Registry syntax and document identities are checked globally before this selection.
pub fn load_transcription_prefixes_for_period(
    profile: &IssuerProfile,
    root: &Path,
    prefixes: &[&str],
    period: &str,
    as_of: Option<&str>,
) -> Result<Option<TranscriptionReport>, Refusal> {
    load_report(
        profile,
        root,
        as_of,
        Some(QuantitySelection::Prefixes(prefixes, Some(period))),
        false,
    )
}

enum QuantitySelection<'a> {
    AllPeriods,
    Keys(&'a [String], Option<&'a str>, Option<&'a str>),
    Prefixes(&'a [&'a str], Option<&'a str>),
}

/// Loads guidance and its optional price inputs, retaining incomplete prices as unaccepted evidence.
/// All readers at selected locators and their document bytes remain checked. Guidance disagreement or
/// ambiguous rejected quantity identities still refuse; unrelated technical inputs are outside this scope.
pub fn load_guidance_transcription_report(
    profile: &IssuerProfile,
    root: &Path,
    as_of: Option<&str>,
) -> Result<Option<TranscriptionReport>, Refusal> {
    load_report(
        profile,
        root,
        as_of,
        Some(QuantitySelection::Prefixes(
            &["guidance_", "aisc_price_assumption_", "realized_price_"],
            None,
        )),
        true,
    )
}

fn load_report(
    profile: &IssuerProfile,
    root: &Path,
    as_of: Option<&str>,
    quantities: Option<QuantitySelection<'_>>,
    guidance_only: bool,
) -> Result<Option<TranscriptionReport>, Refusal> {
    if as_of.is_some_and(|cut| !is_date(cut)) {
        return Err(Refusal::new(
            RefusalCode::UndeclaredUnitBasisOrTz107,
            "transcription as-of needs a valid YYYY-MM-DD date",
        ));
    }
    let path = transcriptions_path(root, &profile.issuer);
    let registry = format!("registries/transcriptions/{}.toml", profile.issuer);
    let period = match &quantities {
        Some(QuantitySelection::Keys(_, _, period) | QuantitySelection::Prefixes(_, period)) => {
            *period
        }
        Some(QuantitySelection::AllPeriods) | None => None,
    };
    let all_periods = matches!(quantities, Some(QuantitySelection::AllPeriods));
    let loaded = if all_periods {
        load_optional_transcriptions_all_periods(&path, &profile.issuer, &profile.documents)
    } else {
        load_optional_transcriptions(&path, &profile.issuer, &profile.documents, period)
    };
    let Some(mut reg) = loaded
        .map_err(|e| crate::input_refusal(format!("transcription registry {registry}: {e}")))?
    else {
        return Ok(None);
    };
    if let Some(cut) = as_of {
        reg.entries.retain(|e| {
            profile
                .documents
                .iter()
                .any(|d| d.file == e.locator.doc && d.published_at.as_str() <= cut)
        });
    }
    if let Some(selection) = quantities {
        let selected: std::collections::BTreeSet<_> = reg
            .entries
            .iter()
            .filter(|e| match &selection {
                QuantitySelection::AllPeriods => true,
                QuantitySelection::Keys(keys, document, period) => {
                    keys.contains(&e.quantity)
                        && document.is_none_or(|doc| e.locator.doc == doc)
                        && period.is_none_or(|period| e.period == period)
                }
                QuantitySelection::Prefixes(prefixes, period) => {
                    period.is_none_or(|period| e.period == period)
                        && prefixes
                            .iter()
                            .any(|prefix| e.quantity.starts_with(*prefix))
                }
            })
            .map(|e| e.locator.clone())
            .collect();
        reg.entries.retain(|e| selected.contains(&e.locator));
    }
    checked_report(profile, root, &reg, all_periods, guidance_only).map(Some)
}

/// Verify only the selected rows, retaining all readers at every selected locator.
pub(crate) fn checked_report(
    profile: &IssuerProfile,
    root: &Path,
    reg: &TranscriptionRegistry,
    all_periods: bool,
    guidance_only: bool,
) -> Result<TranscriptionReport, Refusal> {
    let registry = format!("registries/transcriptions/{}.toml", profile.issuer);
    let cited: Vec<&DocumentRow> = profile
        .documents
        .iter()
        .filter(|d| reg.entries.iter().any(|e| e.locator.doc == d.file))
        .collect();
    let documents = check_docs(&cited, root)?;
    let agreement = if all_periods {
        agree_all_periods(reg)
    } else {
        agree(reg)
    };
    if !agreement.is_consistent()
        && !(guidance_only && agreement.is_complete_for_prefix("guidance_"))
    {
        let mut detail = format!("transcription registry {registry}: readers disagree");
        for d in &agreement.disagreements {
            let _ = write!(
                detail,
                "; at {} ({}: {})",
                d.locator,
                d.readers.join(", "),
                d.fields.join(", ")
            );
        }
        for (doc, quantity, at) in &agreement.quantity_clashes {
            let at: Vec<String> = at.iter().map(ToString::to_string).collect();
            let _ = write!(
                detail,
                "; {doc} quantity {quantity} at two locators ({})",
                at.join(", ")
            );
        }
        // Conflicted evidence is a 2xx refusal (§30.1): until the readers agree, the printed value is not
        // observable from the transcription.
        return Err(Refusal::new(RefusalCode::NotObservable202, detail));
    }
    let tie = tie_outcome(&agreement.accepted);
    Ok(TranscriptionReport {
        registry,
        documents,
        entries: reg.entries.len(),
        agreement,
        tie,
    })
}

const fn convention_name(c: Convention) -> &'static str {
    match c {
        Convention::Closed => "closed",
        Convention::HalfUp => "half_up",
        Convention::HalfDown => "half_down",
        Convention::HalfEven => "half_even",
        Convention::Truncate => "truncate",
    }
}

const fn fit_name(f: Fit) -> &'static str {
    match f {
        Fit::Empty => "empty",
        Fit::Points => "points",
        Fit::Proper => "proper",
    }
}

fn strings(items: impl IntoIterator<Item = String>) -> String {
    items
        .into_iter()
        .map(|s| js(&s))
        .collect::<Vec<_>>()
        .join(",")
}

fn discovery_json(t: &TieDiscovery) -> String {
    let count = |f: Fit| t.assignments.iter().filter(|a| a.fit == f).count();
    let findings: Vec<String> = t
        .findings
        .iter()
        .map(|(doc, finding)| {
            let (name, conventions) = match finding {
                TieFinding::Identified(c) => ("identified", vec![*c]),
                TieFinding::Ambiguous(cs) => ("ambiguous", cs.clone()),
                TieFinding::NoProperFit => ("no_proper_fit", Vec::new()),
            };
            format!(
                "{{\"document\":{},\"finding\":{},\"conventions\":[{}],\"reason_code\":{}}}",
                js(doc),
                js(name),
                strings(
                    conventions
                        .into_iter()
                        .map(|c| convention_name(c).to_string())
                ),
                finding.reason_code().map_or_else(|| "null".to_string(), js)
            )
        })
        .collect();
    format!(
        "{{\"documents\":[{}],\"quantities\":[{}],\"assignments\":{},\"fits\":{{\"proper\":{},\"points\":{},\
         \"empty\":{}}},\"closed_fit\":{},\"findings\":[{}]}}",
        strings(t.closed.conventions.iter().map(|(d, _)| d.clone())),
        strings(t.closed.ranges.iter().map(|(q, _)| q.clone())),
        t.assignments.len(),
        count(Fit::Proper),
        count(Fit::Points),
        count(Fit::Empty),
        js(fit_name(t.closed.fit)),
        findings.join(",")
    )
}

/// The `transcriptions` section: citations, counts, digests and conventions; never a transcribed value.
#[must_use]
pub fn transcription_json(report: Option<&TranscriptionReport>) -> String {
    let Some(r) = report else {
        return "\"transcriptions\":null,".to_string();
    };
    let documents: Vec<String> = r
        .documents
        .iter()
        .map(|d| {
            format!(
                "{{\"file\":{},\"kind\":{},\"published_at\":{},\"published_at_basis\":{},\"sha256\":{}}}",
                js(&d.file),
                js(&d.kind),
                js(&d.published_at),
                js(&d.published_at_basis),
                js(&d.sha256)
            )
        })
        .collect();
    let mut mismatches = Vec::new();
    for (quantity, mut group) in by_quantity(&r.agreement.accepted) {
        if matching_context(group.iter().copied()) {
            continue;
        }
        group.sort_unstable_by(|a, b| a.locator.cmp(&b.locator));
        let citations = group
            .iter()
            .map(|a| {
                format!(
                    "{{\"at\":{},\"unit\":{},\"basis\":{},\"period\":{}}}",
                    js(&a.locator.to_string()),
                    js(&a.unit),
                    js(&a.basis),
                    js(&a.period)
                )
            })
            .collect::<Vec<_>>();
        mismatches.push(format!(
            "{{\"quantity\":{},\"assertions\":[{}]}}",
            js(quantity),
            citations.join(",")
        ));
    }
    // Keep the canonical rendering of reports whose inputs have always been comparable.
    let context_json = if mismatches.is_empty() {
        String::new()
    } else {
        format!(
            "\"quantity_context_mismatches\":[{}],",
            mismatches.join(",")
        )
    };
    let tie = match &r.tie {
        None => "null".to_string(),
        Some(Err(e)) => format!("{{\"refused\":{}}}", js(e)),
        Some(Ok(t)) => {
            let conflicts: Vec<String> = t
                .conflicts
                .iter()
                .map(|(q, at)| {
                    format!(
                        "{{\"quantity\":{},\"at\":[{}]}}",
                        js(q),
                        strings(at.iter().map(ToString::to_string))
                    )
                })
                .collect();
            format!(
                "{{\"conflicts\":[{}],\"discovery\":{}}}",
                conflicts.join(","),
                t.discovery
                    .as_ref()
                    .map_or_else(|| "null".to_string(), discovery_json)
            )
        }
    };
    format!(
        "\"transcriptions\":{{\"report_only\":\"values transcribed from registered PDF documents by two readers; \
         never a state, not in the state root\",\"registry\":{},\"documents\":[{}],\"entries\":{},\"accepted\":{},\
         \"accepted_digest\":{},\"single_reader\":[{}],{context_json}\"tie\":{}}},",
        js(&r.registry),
        documents.join(","),
        r.entries,
        r.agreement.accepted.len(),
        js(&r.agreement.digest()),
        strings(r.agreement.single_reader.iter().map(|(l, _)| l.to_string())),
        tie
    )
}

// Cross-crate transcription checks live in xtask/tests/public_transcriptions.rs.
