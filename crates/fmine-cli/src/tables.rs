//! Cited table inspection: workbook identities and declared PDF sums, roll-forwards and replacement ratios.
//! Determinism: DeterministicPerIsa (exact table algebra; cut-off fixed-point cross-check uses floats).

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::path::Path;

use fmine_core::hash::sha256;
use fmine_evidence::{Refusal, RefusalCode};
use fmine_metrics::cutoff::source::CutoffClaims;
use fmine_metrics::roll_forward::{self, ComponentCheck, TableReport};
use fmine_numerics::exact_feas::{BlameOutcome, CorrectionLabel, Interval, Outcome};
use fmine_public::sources::{IssuerProfile, load_issuer_profile, transcriptions_path};
use fmine_public::transcribe::{
    CutoffAppendix, check_docs, load_cutoff_appendix,
    load_transcription_quantities_for_period_as_of,
};
use fmine_public::{PublicAssuranceReport, run_public_assurance, synthetic};
use fmine_registry::metrics::MetricRegistry;
use fmine_registry::sources::is_date;
use fmine_registry::table_identities::parse_table_identities;
use fmine_registry::transcriptions::{Agreement, TranscriptionRegistry, agree};

use crate::guidance::{number, text};
use crate::{Envelope, NextAction, json_string as js};

const NO_CLAIM: &str = "Checks arithmetic under explicitly declared identities, membership and rounding rules. \
    Source values remain issuer assertions. A conflict does not select a corrected value or establish physical \
    truth, a reserve classification, regulatory compliance or issuer affiliation. An evidence cut uses registered \
    publication dates, not independently authenticated publication timestamps or historical transcription records.";

fn actions() -> Vec<NextAction> {
    vec![NextAction::new(
        "fmine doctor",
        "inspect registered source availability",
    )]
}

/// The retrospective appendix uses the same verified bytes and reader agreement as its parent report.
pub(super) fn assurance_cutoffs(
    root: &Path,
    profile: &IssuerProfile,
    report: &PublicAssuranceReport,
) -> Result<Option<CutoffAppendix>, Refusal> {
    load_cutoff_appendix(root, profile, report.transcriptions.as_ref())
}

pub(super) fn execute(
    root: &Path,
    issuer: Option<&str>,
    through: Option<&str>,
    definitions: Option<&Path>,
    as_of: Option<&str>,
    cost_bridge: Option<(&str, &str)>,
) -> Envelope {
    if cost_bridge.is_some() && (definitions.is_none() || issuer.is_none()) {
        return Envelope::usage_error(
            "check tables",
            "--cost-bridge requires --issuer and --definitions",
        );
    }
    if as_of.is_some() && (definitions.is_none() || issuer.is_none()) {
        return Envelope::usage_error(
            "check tables",
            "--as-of requires --issuer and --definitions",
        );
    }
    if as_of.is_some_and(|cut| !is_date(cut)) {
        return Envelope::refused(
            "check tables",
            Refusal::new(
                RefusalCode::UndeclaredUnitBasisOrTz107,
                "table evidence cut needs a valid YYYY-MM-DD date",
            ),
            actions(),
        );
    }
    let result = match issuer {
        Some(issuer) => load_issuer_profile(root, issuer).and_then(|profile| {
            if let Some(path) = definitions {
                if through.is_some() {
                    return Err(Refusal::new(
                        RefusalCode::NotObservable202,
                        "PDF definitions and workbook --through cannot be combined",
                    ));
                }
                document_tables(root, &profile, path, as_of, cost_bridge)
            } else {
                let profile = match through {
                    Some(bound) => profile.through(bound)?,
                    None => profile,
                };
                run_public_assurance(&profile, root).map(|r| workbook_envelope(&r))
            }
        }),
        None if through.is_none() && definitions.is_none() => fmine_public::refuse_if_salted(root)
            .and_then(|()| synthetic::demo_assurance())
            .map(|r| workbook_envelope(&r)),
        None => {
            return Envelope::usage_error("check tables", "source selectors require --issuer");
        }
    };
    result.unwrap_or_else(|r| Envelope::refused("check tables", r, actions()))
}

pub(super) fn document_tables(
    root: &Path,
    profile: &IssuerProfile,
    path: &Path,
    as_of: Option<&str>,
    cost_bridge: Option<(&str, &str)>,
) -> Result<Envelope, Refusal> {
    let path = if path.is_absolute() {
        path.to_path_buf()
    } else {
        root.join(path)
    };
    let bytes = std::fs::read(&path).map_err(|e| {
        Refusal::new(
            RefusalCode::InputMissingOrUnreadable506,
            format!("table definitions {}: {e}", path.display()),
        )
    })?;
    let source = std::str::from_utf8(&bytes).map_err(|e| {
        Refusal::new(
            RefusalCode::NotObservable202,
            format!("table definitions {}: {e}", path.display()),
        )
    })?;
    evaluate_definitions(root, profile, &path, source, as_of, cost_bridge)
}

pub(super) fn evaluate_definitions(
    root: &Path,
    profile: &IssuerProfile,
    path: &Path,
    source: &str,
    as_of: Option<&str>,
    cost_bridge: Option<(&str, &str)>,
) -> Result<Envelope, Refusal> {
    evaluate_captured(root, profile, path, source, as_of, cost_bridge, None)
        .map(|assessment| assessment.envelope)
}

/// Issuance supplies the registries parsed from its captured, manifest-bound bytes.
pub(super) struct CapturedInputs {
    pub transcriptions: TranscriptionRegistry,
    pub metrics: MetricRegistry,
}

/// The rendered assessment and every typed cutoff Claim that its output contains.
pub(super) struct CapturedAssessment {
    pub envelope: Envelope,
    pub cutoff_claims: Vec<CutoffClaims>,
}

impl CapturedInputs {
    fn agreement(&self, document: &str, period: &str, quantities: &[String]) -> Agreement {
        let mut registry = self.transcriptions.clone();
        let locators: BTreeSet<_> = registry
            .entries
            .iter()
            .filter(|entry| {
                entry.locator.doc == document
                    && entry.period == period
                    && quantities.contains(&entry.quantity)
            })
            .map(|entry| entry.locator.clone())
            .collect();
        // Retain every reader at each selected locator, including differing quantity or period labels.
        registry
            .entries
            .retain(|entry| locators.contains(&entry.locator));
        agree(&registry)
    }
}

pub(super) fn evaluate_captured(
    root: &Path,
    profile: &IssuerProfile,
    path: &Path,
    source: &str,
    as_of: Option<&str>,
    cost_bridge: Option<(&str, &str)>,
    captured: Option<&CapturedInputs>,
) -> Result<CapturedAssessment, Refusal> {
    let definitions =
        parse_table_identities(source, &profile.issuer, &profile.documents).map_err(|e| {
            Refusal::new(
                RefusalCode::NotObservable202,
                format!("table definitions {}: {e}", path.display()),
            )
        })?;

    // Verify even a declared document with no transcribed rows: an absent member must not hide absent bytes.
    let quantities = definitions.quantities_by_document_period();
    let declared_docs: BTreeSet<_> = quantities.keys().map(|(doc, _)| doc.as_str()).collect();
    let mut documents: Vec<_> = profile
        .documents
        .iter()
        .filter(|d| declared_docs.contains(d.file.as_str()))
        .collect();
    documents.sort_by(|a, b| a.file.cmp(&b.file));
    if let Some(cut) = as_of {
        let future: Vec<_> = documents
            .iter()
            .filter(|d| d.published_at.as_str() > cut)
            .map(|d| format!("{} (published {})", d.file, d.published_at))
            .collect();
        if !future.is_empty() {
            return Err(Refusal::new(
                RefusalCode::NotObservable202,
                format!(
                    "declared documents unavailable at {cut}: {}",
                    future.join(", ")
                ),
            ));
        }
    }
    let checked = check_docs(&documents, root)?;
    let mut accepted = Vec::new();
    let mut pending = Vec::new();
    for ((doc, period), keys) in &quantities {
        // With no explicit cut, inspect the currently registered named documents retrospectively.
        let agreement = match captured {
            Some(captured) => captured.agreement(doc, period, keys),
            None => {
                let Some(report) = load_transcription_quantities_for_period_as_of(
                    profile,
                    root,
                    as_of.unwrap_or("9999-12-31"),
                    keys,
                    Some(doc),
                    period,
                )?
                else {
                    return Err(Refusal::new(
                        RefusalCode::InputMissingOrUnreadable506,
                        format!(
                            "declared table values require {}",
                            transcriptions_path(root, &profile.issuer).display()
                        ),
                    ));
                };
                report.agreement
            }
        };
        if !agreement.is_consistent() {
            return Err(Refusal::new(
                RefusalCode::NotObservable202,
                format!("declared table readers disagree in {doc} at {period}"),
            ));
        }
        let clashes = agreement.accepted_pending_clashes();
        if !clashes.is_empty() {
            return Err(Refusal::new(
                RefusalCode::NotObservable202,
                clashes.join("; "),
            ));
        }
        accepted.extend(agreement.accepted);
        pending.extend(agreement.single_reader);
    }
    accepted.sort_by(|a, b| a.locator.cmp(&b.locator));
    pending.sort();
    let loaded_metrics = if captured.is_some() {
        MetricRegistry::default()
    } else if definitions
        .identities
        .iter()
        .any(|d| d.replacement.is_some())
    {
        MetricRegistry::load_from_root(root).map_err(|e| {
            Refusal::new(
                RefusalCode::InputMissingOrUnreadable506,
                format!("reserve replacement requires registries/metrics.toml: {e}"),
            )
        })?
    } else {
        MetricRegistry::default()
    };
    let metrics = captured.map_or(&loaded_metrics, |captured| &captured.metrics);
    let report =
        roll_forward::assess_with_metrics(&definitions, &accepted, &profile.documents, metrics);
    let bridge = cost_bridge
        .map(|(before, after)| roll_forward::cost_bridge::assess(&report, before, after))
        .transpose()?;
    let reserves = fmine_metrics::reserves::assess(&definitions, &accepted, &profile.documents);
    let checked_json = checked
        .iter()
        .map(|d| {
            format!(
                "{{\"file\":{},\"kind\":{},\"published_at\":{},\"published_at_basis\":{},\"sha256\":{}}}",
                js(&d.file), js(&d.kind), js(&d.published_at), js(&d.published_at_basis), js(&d.sha256),
            )
        })
        .collect::<Vec<_>>()
        .join(",");
    let pending_json = pending
        .iter()
        .map(|(at, reader)| {
            format!(
                "{{\"locator\":{},\"reader\":{}}}",
                js(&at.to_string()),
                js(reader),
            )
        })
        .collect::<Vec<_>>()
        .join(",");
    let mut body = format!(
        "{{\"schema\":\"fmine.table-check.v1\",\"mode\":\"declared_pdf\",\"lane\":\"public\",\"gate_eligible\":false,\
        \"issuer\":{},\"as_of\":{},\"source_bytes_verified\":true,\"checked_documents\":[{}],\
        \"definitions_sha256\":{},\"checks\":{},\"issuer_reserves\":{},\"pending_readings\":[{}],\"no_claim\":{}}}",
        js(&profile.issuer),
        as_of.map_or_else(|| "null".into(), js),
        checked_json,
        js(&sha256(source.as_bytes()).to_hex()),
        report.to_json(),
        reserves.to_json(),
        pending_json,
        js(NO_CLAIM),
    );
    if !report.definitions.is_empty() {
        body.pop();
        body.push_str(",\"pdf_tables\":[");
        let mut rows = Vec::new();
        for check in &report.components {
            let (state, label, reason) = pdf_state(check);
            let ids = &check.component.identities;
            let scope = if ids.len() == 1 { "identity" } else { "joint" };
            let names = ids.iter().map(|id| js(id)).collect::<Vec<_>>().join(",");
            rows.push(format!(
                r#"{{"scope":"{scope}","identities":[{names}],"state":"{state}","label":"{label}","reason":{}}}"#,
                reason.map_or_else(|| "null".into(), js)
            ));
        }
        for refusal in &report.refused {
            rows.push(format!(
                r#"{{"scope":"identity","identities":[{}],"state":"v","label":"refused","reason":{}}}"#,
                js(&refusal.identity), js(&refusal.reason)
            ));
        }
        body.push_str(&rows.join(","));
        body.push_str("]}");
    }
    if let Some(bridge) = &bridge {
        body.pop();
        body.push_str(",\"cost_bridge\":");
        body.push_str(&bridge.to_json());
        body.push('}');
    }
    let digest = sha256(format!("fmine.table-check/1\n{body}").as_bytes()).to_hex();
    let payload = format!("{{\"digest\":{},{}", js(&digest), &body[1..]);
    let mut envelope = Envelope::ok("check tables", payload, actions());
    envelope.no_claim = Some(NO_CLAIM);
    let mut markdown = document_markdown(&profile.issuer, &report, &pending, &digest, as_of)
        + &reserves.to_markdown();
    if let Some(bridge) = &bridge {
        markdown.push('\n');
        markdown.push_str(&bridge.to_markdown());
    }
    envelope.rendered_markdown = Some(markdown);
    let cutoff_claims = report
        .cutoffs
        .rows
        .iter()
        .filter_map(|row| row.claims().ok())
        .collect();
    Ok(CapturedAssessment {
        envelope,
        cutoff_claims,
    })
}

/// DESIGN (BD-340.S5). The witness or certificate belongs to the connected system.
/// Separate equations can each be feasible while their shared cell has no possible value.
fn pdf_state(check: &ComponentCheck) -> (&'static str, &'static str, Option<&str>) {
    let reason = match &check.component.outcome {
        Outcome::Feasible { .. } => return ("i", "consistent", None),
        Outcome::Infeasible { .. } => match &check.blame {
            Some(BlameOutcome::Blamed(b))
                if check.certificate_digest.is_some()
                    && !b.conflicts.is_empty()
                    && !b.corrections.is_empty() =>
            {
                return ("iii", "issuer_discrepancy", None);
            }
            Some(BlameOutcome::Indeterminate { reason }) => reason.as_str(),
            _ => "missing checked certificate or minimal conflict",
        },
        Outcome::NotRefuted => "relaxation only, no exact witness",
        Outcome::Indeterminate { reason } => reason.as_str(),
    };
    ("v", "refused", Some(reason))
}

fn outcome(value: &Outcome) -> &'static str {
    match value {
        Outcome::Feasible { .. } => "feasible",
        Outcome::Infeasible { .. } => "infeasible",
        Outcome::NotRefuted => "not_refuted",
        Outcome::Indeterminate { .. } => "indeterminate",
    }
}

fn exact_interval(value: Interval) -> String {
    format!(
        "{}{}, {}{}",
        if value.lo_strict { '(' } else { '[' },
        number(value.lo),
        number(value.hi),
        if value.hi_strict { ')' } else { ']' }
    )
}

fn document_markdown(
    issuer: &str,
    report: &TableReport,
    pending: &[(fmine_registry::transcriptions::Locator, String)],
    digest: &str,
    as_of: Option<&str>,
) -> String {
    let mut out = format!(
        "# Table checks: {}\n\n{}\n\nReport digest: `{digest}`\n\n",
        text(issuer),
        NO_CLAIM
    );
    let cut = as_of.map_or_else(
        || "Retrospective inspection; no historical evidence cut asserted.".to_string(),
        |date| {
            format!(
                "Evidence cut: {} (registered publication dates, inclusive).",
                text(date)
            )
        },
    );
    let _ = writeln!(
        out,
        "{cut} All declared source documents matched their registered byte lengths and SHA-256 hashes.\n"
    );
    out.push_str("## Declared identities\n\n| Identity / document | Family / kind | Total (period) | Signed members (period, role) | Unit / basis | Construction / convention |\n|---|---|---|---|---|---|\n");
    for d in &report.definitions {
        let mut terms = d
            .terms
            .iter()
            .map(|t| {
                let role = t.role.as_str();
                format!("{} × {} ({}, {role})", t.sign, t.quantity, t.period)
            })
            .collect::<Vec<_>>()
            .join("; ");
        if let Some(id) = &d.opening_from {
            let _ = write!(terms, ". Opening equals the close of {id}");
        }
        let _ = writeln!(
            out,
            "| {} / {} | {} / {} | {} ({}) | {} | {} / {} | {} / {} |",
            text(&d.id),
            text(&d.doc),
            text(&d.family),
            d.kind.as_str(),
            text(&d.total),
            text(&d.total_period),
            text(&terms),
            text(&d.unit),
            text(&d.basis),
            text(&d.construction),
            text(&d.convention)
        );
    }
    if report.definitions.iter().any(|d| d.replacement.is_some()) {
        out.push_str("\n## Reserve replacement definitions\n\n| Identity | Definition / window | Numerator / denominator units | Factor / price deck |\n|---|---|---|---|\n");
        for d in &report.definitions {
            if let Some(r) = &d.replacement {
                let _ = writeln!(
                    out,
                    "| {} | {} / {} | {} / {} | {} / {} |",
                    text(&d.id),
                    text(&r.definition),
                    text(&d.total_period),
                    text(&r.numerator_unit),
                    text(&r.denominator_unit),
                    r.factor,
                    text(&r.price_deck),
                );
            }
        }
        for definition in &report.metric_definitions {
            let _ = writeln!(
                out,
                "\n**{}**: {}. Source: {} ({}).\n",
                text(&definition.id),
                text(&definition.formula),
                text(&definition.source),
                text(&definition.evidence),
            );
        }
    }
    out.push_str(
        "\n## Joint results\n\nEach state applies to the listed identities together.\n\n| Identities | Result | State | Checked certificate |\n|---|---|---|---|\n",
    );
    for check in &report.components {
        let (state, label, reason) = pdf_state(check);
        let _ = writeln!(
            out,
            "| {} | {} | ({state}) {} | {} |",
            text(&check.component.identities.join(", ")),
            outcome(&check.component.outcome),
            label.replace('_', " "),
            check
                .certificate_digest
                .as_deref()
                .map_or_else(|| "—".to_string(), |d| format!("`{d}`")),
        );
        if let Some(reason) = reason {
            let _ = writeln!(out, "\n{}\n", text(reason));
        }
    }
    for check in &report.components {
        let Some(blame) = &check.blame else {
            continue;
        };
        let _ = writeln!(
            out,
            "\n### Conflict detail: {}\n",
            text(&check.component.identities.join(", "))
        );
        for flip in &check.movement_sign_flips {
            let _ = writeln!(
                out,
                "Reversing the movement at {} to {} admits a checked witness for every listed identity. The filing retains its printed value.\n",
                text(&flip.locator),
                number(flip.hypothetical_printed)
            );
        }
        for trial in &check.movement_sign_conflicts {
            let _ = writeln!(
                out,
                "Reversing the movement at {} to {} still fails the joint check. Signed gaps below equal the sum of signed members minus the total in each identity's unit. The source remains unchanged.\n",
                text(&trial.locator),
                number(trial.hypothetical_printed)
            );
            for (id, (before, after)) in &trial.gaps {
                let _ = writeln!(
                    out,
                    "- {} · printed gap {} · hypothetical gap {}",
                    text(id),
                    number(*before),
                    number(*after)
                );
            }
            out.push('\n');
        }
        match blame {
            BlameOutcome::Blamed(blame) => {
                let label = match blame.label {
                    CorrectionLabel::Minimum => "All minimum correction sets",
                    CorrectionLabel::InclusionMinimalOnly => {
                        "Inclusion-minimal correction set; minimum size not proved"
                    }
                };
                let _ = writeln!(
                    out,
                    "{label}. These identify printed cells whose bounds can be relaxed together; they do not prescribe corrected values.\n"
                );
                for (n, correction) in blame.corrections.iter().enumerate() {
                    let _ = writeln!(
                        out,
                        "Set {}: {}.\n",
                        n + 1,
                        text(&correction.cells.join(", "))
                    );
                    for (cell, implied) in &correction.implied {
                        let range = match implied {
                            Ok(interval) => exact_interval(*interval),
                            Err(reason) => format!("indeterminate: {reason:?}"),
                        };
                        let _ = writeln!(out, "- {}: {}", text(cell), text(&range));
                    }
                    out.push('\n');
                }
            }
            BlameOutcome::Indeterminate { reason } => {
                let _ = writeln!(out, "Correction search indeterminate: {}\n", text(reason));
            }
        }
    }
    if !report.refused.is_empty() {
        out.push_str(
            "\n## Unresolved identities\n\nState (v) refused\n\n| Identity | Document | Reason |\n|---|---|---|\n",
        );
        for refused in &report.refused {
            let _ = writeln!(
                out,
                "| {} | {} | {} |",
                text(&refused.identity),
                text(&refused.doc),
                text(&refused.reason)
            );
        }
    }
    out.push_str("\n## Source readings\n\n| Quantity | Printed token | Period | Unit / basis | Locator | Published / kind | Readers | SHA-256 |\n|---|---|---|---|---|---|---|---|\n");
    for cell in &report.cells {
        let a = &cell.source;
        let _ = writeln!(
            out,
            "| {} | {} | {} | {} / {} | {} | {} / {} | {} | `{}` |",
            text(&a.quantity),
            text(&a.token),
            text(&a.period),
            text(&a.unit),
            text(&a.basis),
            text(&a.locator.to_string()),
            text(&cell.document.published_at),
            text(&cell.document.kind),
            text(&a.readers.join(", ")),
            a.doc_sha256,
        );
    }
    let mut rejected = BTreeMap::new();
    for refusal in &report.refused {
        for reading in &refusal.evidence {
            if !report.cells.iter().any(|c| c.source == *reading) {
                rejected.insert(reading.locator.clone(), reading);
            }
        }
    }
    if !rejected.is_empty() {
        out.push_str("\n## Evidence retained for unresolved identities\n\n| Quantity | Printed token | Period | Unit / basis | Locator | Readers | SHA-256 |\n|---|---|---|---|---|---|---|\n");
        for reading in rejected.values() {
            let _ = writeln!(
                out,
                "| {} | {} | {} | {} / {} | {} | {} | `{}` |",
                text(&reading.quantity),
                text(&reading.token),
                text(&reading.period),
                text(&reading.unit),
                text(&reading.basis),
                text(&reading.locator.to_string()),
                text(&reading.readers.join(", ")),
                reading.doc_sha256
            );
        }
    }
    if !pending.is_empty() {
        out.push_str("\n## Pending independent readings\n\n");
        for (locator, reader) in pending {
            let _ = writeln!(
                out,
                "- {}: one reading by {}",
                text(&locator.to_string()),
                text(reader)
            );
        }
    }
    out + &report.cutoffs.to_markdown()
}

fn volume_json(iv: Interval) -> String {
    format!(
        r#"{{"lower":"{}/{}","upper":"{}/{}","lower_inclusive":{},"upper_inclusive":{}}}"#,
        iv.lo.num(),
        iv.lo.den(),
        iv.hi.num(),
        iv.hi.den(),
        !iv.lo_strict,
        !iv.hi_strict
    )
}

// DESIGN (bd-4wvl.9). Project a question about sold ounces from this run's
// visible identities. Keep the ledger, certificate and hidden scope unchanged.
fn shared_ounce_report(report: &PublicAssuranceReport) -> (String, String) {
    let basis = "Each site reports attributable ounces sold in thousands (koz). The check holds cost of sales, total cash costs and AISC within their own rounding limits and asks which volumes fit all three rates. Only cost of sales may need an ownership multiplier. Each result is conditional on the printed totals. The cause of a difference remains unknown.";
    let mut findings = String::new();
    let mut other = String::new();
    let mut sources = BTreeMap::new();
    let mut rows = Vec::new();
    for c in &report.one_cell {
        let hash = report
            .sources
            .iter()
            .find(|s| s.file_name == c.file)
            .map(|s| fmine_core::Digest32(s.workbook.sha256).to_hex());
        let source = format!(
            r#""file":{},"sheet":{},"column":{},"subject":{},"sha256":{}"#,
            js(&c.file),
            js(&c.sheet),
            js(&c.column),
            js(&c.subject),
            hash.as_deref().map_or_else(|| "null".into(), js)
        );
        if let Some(digest) = &hash {
            sources.insert(&c.file, digest.clone());
        }
        let location = format!("{}:{}!{}", c.file, c.sheet, c.column);
        let check = hash
            .as_ref()
            .ok_or("missing workbook source")
            .and_then(|_| c.shared_ounces(&report.instances));
        let group = match check {
            Ok(group) => group,
            Err(reason) => {
                rows.push(format!(
                    r#"{{{source},"status":"not_assessed","reason":{}}}"#,
                    js(reason)
                ));
                let _ = writeln!(
                    other,
                    "| {} / {} | — | — | Not assessed. {} |",
                    text(&location),
                    text(&c.subject),
                    text(reason)
                );
                continue;
            }
        };
        let inputs = group.inputs.iter().map(|i| {
            let (a,b) = i.multiplier;
            format!(r#"{{"family":{},"rate_cell":{},"usd_per_oz":{},"numerator_cell":{},"usd_millions":{},"numeric_lines":{},"multiplier":"{a}/{b}","fits_individually":{}}}"#,
                js(i.family.as_str()), js(i.rate_cell), i.values.r, js(i.numerator_cell), i.values.n, i.values.k, i.fits_individually)
        }).collect::<Vec<_>>().join(",");
        let (status, finding) = match group.implied_koz {
            None => ("no_common_volume", "No volume fits all three rates"),
            Some(_) if group.fits_printed => ("fits_printed", "Fits printed range"),
            Some(_) => ("outside_printed", "Outside printed range"),
        };
        let implied = group
            .implied_koz
            .map_or_else(|| "null".to_string(), volume_json);
        let joint_only = !group.fits_printed && group.inputs.iter().all(|r| r.fits_individually);
        rows.push(format!(r#"{{{source},"status":"{status}","joint_only":{joint_only},"ounces_cell":{},"printed_koz":{},"printed_range_koz":{},"implied_range_koz":{implied},"rates":[{inputs}]}}"#,
            js(group.ounces_cell), group.printed_koz, volume_json(group.printed_box)));
        let display = group.implied_koz.map_or_else(
            || "∅".into(),
            |iv| fmine_public::aisc::outward_interval(iv).unwrap_or_else(|| exact_interval(iv)),
        );
        let cells = group
            .inputs
            .iter()
            .map(|i| format!("{}/{}", i.numerator_cell, i.rate_cell))
            .collect::<Vec<_>>()
            .join(", ");
        let note = if joint_only {
            ". Each rate fits separately"
        } else {
            ""
        };
        let _ = writeln!(
            if group.fits_printed {
                &mut other
            } else {
                &mut findings
            },
            "| {}:{}!{} / {} ({}) | {} | {} | {finding}{note} |",
            text(&c.file),
            text(&c.sheet),
            text(group.ounces_cell),
            text(&c.subject),
            text(&cells),
            group.printed_koz,
            display
        );
    }
    let mut md = format!(
        "## Can one sales volume explain all three rates?\n\n{basis}\n\nDifferences appear first. Parentheses pair each numerator cell with its rate cell. Display bounds round outward to three decimals. JSON retains exact bounds.\n\n| Source and subject | Printed (koz) | Common range (koz) | Finding |\n|---|---:|---:|---|\n{findings}{other}\n"
    );
    for (file, sha) in sources {
        let _ = writeln!(md, "- {} SHA-256 `{sha}`", text(file));
    }
    md.push('\n');
    (
        format!(
            r#"{{"scope":"visible","basis":{},"columns":[{}]}}"#,
            js(basis),
            rows.join(",")
        ),
        md,
    )
}

fn workbook_envelope(report: &PublicAssuranceReport) -> Envelope {
    // Reuse the authoritative workbook ledger and its exact certificate; never reconstruct a second verdict.
    let (shared, shared_markdown) = shared_ounce_report(report);
    let payload = format!(
        "{{\"schema\":\"fmine.table-check.v1\",\"mode\":\"workbooks\",\"lane\":{},\
         \"assurance\":{},\"shared_ounces\":{shared},\"no_claim\":{}}}",
        js(report.lane.as_str()),
        report.to_json(),
        js(NO_CLAIM),
    );
    let mut envelope = Envelope::report(
        "check tables",
        report.ledger_anchor.anchor_id().to_string(),
        report.ledger_anchor.state_root.to_hex(),
        payload,
        actions(),
    );
    envelope.no_claim = Some(NO_CLAIM);
    let mut out = format!(
        "# Table checks: {}\n\nLane: **{}**.\n\n{}\n\n",
        text(&report.issuer),
        report.lane.as_str(),
        NO_CLAIM
    );
    out.push_str(&shared_markdown);
    out.push_str("## Workbook identity states\n\n| Source / subject | Family | State | Detail |\n|---|---|---|---|\n");
    for i in &report.instances {
        let _ = writeln!(
            out,
            "| {} / {} | {} | {} | {} |",
            text(&format!("{}:{}!{}", i.file, i.sheet, i.cell)),
            text(&i.subject),
            text(i.family.as_str()),
            text(i.state.label()),
            text(&i.state.detail())
        );
    }
    out.push_str("\n## Mine Stats identity states\n\n| Source / subject | Field | State | Component |\n|---|---|---|---|\n");
    for i in &report.mine_ledger.instances {
        let _ = writeln!(
            out,
            "| {} / {} | {} | {} | {} |",
            text(&i.anchor),
            text(&i.subject),
            text(&i.field),
            i.state.code(),
            text(i.component.as_deref().unwrap_or("—"))
        );
    }
    for c in &report.mine_ledger.infeasible {
        let _ = writeln!(
            out,
            "\n### Shared-cell conflict: {}\n\nJoint-only: {}. Exhaustive minimum search: {}.\n",
            text(&c.id),
            c.joint_only,
            c.minimum
        );
        for correction in &c.corrections {
            let _ = writeln!(
                out,
                "\nCells whose printed bounds must be relaxed together: {}.\n",
                text(&correction.cells.join(", "))
            );
            for (cell, range) in &correction.implied {
                let range = match range {
                    Ok(v) => exact_interval(*v),
                    Err(reason) => reason.clone(),
                };
                let _ = writeln!(out, "- {}: {}", text(cell), text(&range));
            }
        }
    }
    crate::assure_report::subtotal_members(&mut out, report);
    crate::assure_report::cross_vintage(&mut out, report);
    out.push_str(&report.mine_ledger.cost_layers.to_markdown());
    out.push_str("\n## Verified workbook bytes\n\n| File | SHA-256 |\n|---|---|\n");
    for source in &report.sources {
        let _ = writeln!(
            out,
            "| {} | `{}` |",
            text(&source.file_name),
            fmine_core::hash::Digest32(source.workbook.sha256).to_hex()
        );
    }
    envelope.rendered_markdown = Some(out);
    envelope
}
