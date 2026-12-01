//! Cited table inspection: workbook identities and declared PDF sums, roll-forwards and replacement ratios.
//! Determinism: DeterministicPerIsa (exact table algebra; cut-off fixed-point cross-check uses floats).

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::path::Path;

use fmine_core::hash::sha256;
use fmine_evidence::{Refusal, RefusalCode};
use fmine_metrics::roll_forward::{self, TableReport};
use fmine_numerics::exact_feas::{BlameOutcome, CorrectionLabel, Interval, Outcome};
use fmine_public::sources::{IssuerProfile, load_issuer_profile, transcriptions_path};
use fmine_public::transcribe::{check_docs, load_transcription_quantities_for_period_as_of};
use fmine_public::{PublicAssuranceReport, run_public_assurance, run_synthetic_assurance};
use fmine_registry::metrics::MetricRegistry;
use fmine_registry::sources::is_date;
use fmine_registry::table_identities::parse_table_identities;

use crate::guidance::{number, text};
use crate::{Envelope, NextAction, json_string as js};

mod assurance;

const NO_CLAIM: &str = "Checks arithmetic under explicitly declared identities, membership and rounding rules. \
    Source values remain issuer assertions. A conflict does not select a corrected value or establish physical \
    truth, a reserve classification, regulatory compliance or issuer affiliation. An evidence cut uses registered \
    publication dates, not independently authenticated publication timestamps or historical transcription records.";

pub(super) const CITATIONS_VERB: &str = "check citations";
pub(super) const CITATIONS_DOCS_JSON: &str = r#"{"command":"check citations <payload.json> [--issuer <name>]","schema":"fmine.citation-check.v1","input":"One regular UTF-8 JSON file, at most 32 MiB; exact submitted bytes are SHA-256 bound. Accepts a raw payload or the object payload of an fmine.env.v1 envelope","checks":"Numeric leaves require a source locator and matching source digest, or a registered derivation version and inputs. Instance-count selectors are recomputed against the payload. Prose fields cannot hide numeric literals","findings":"Deterministic JSON paths, kind and source locator; every finding remains in the payload on refusal","exit":"Zero for no findings; FMINE-REF-508 and exit 8 for invalid citations, replay differences or malformed JSON; unreadable inputs retain FMINE-REF-506","assurance_replay":"With --issuer, a complete fmine.env.v1 assure public envelope is regenerated from the same issuer and through selection. All fields, ordered populations, hidden evidence, appendices, flags, anchor and certificate must match; arbitrary fields are not exempt. JSON object order and whitespace are immaterial; scalar text and array order remain exact. Missing or changed selected source files refuse. The receipt distinguishes registered sources from the built-in synthetic fixture. This checks reproducibility under the current code and local registry, not an independent oracle or historical registry authenticity","scope":"Without an issuer, checks the submitted declarations only. Other payloads with --issuer verify the named registered workbook files, check extracted numbers against visible cells and replay component sums, signed residuals, numeric-cell counts and outward-rounded rate bounds under m0-ledger/1. Extracted numbers default to displayed magnitude (percentages in percentage points); value_basis=stored requests the exact stored decimal. Workbook derivations require whole displayed inputs: residuals list the total first; rates list ounces, numerator, then counted lines and name range_lo or range_hi. The registry is the trust root; completeness of the declared inputs, their accounting roles and issuer truth are outside this audit"}"#;
const CITATIONS_NO_CLAIM: &str = "Checks serialized citation structure and declared source references. \
    Source bytes, publisher authenticity and derived arithmetic are not independently verified. \
    A clean audit establishes neither correctness nor completion of the all-verb assurance gate.";

const WORKBOOK_NO_CLAIM: &str = "Checks cited numbers and registered derived arithmetic against visible cells in the named registered workbooks. The local registry supplies the expected hashes. A matching calculation verifies the supplied equation and locators; it does not establish complete input membership, accounting roles or issuer truth.";

pub(super) fn parse_citations(words: &[String]) -> Result<crate::CliCommand, String> {
    const USAGE: &str = "expected 'fmine check citations <payload.json> [--issuer <name>]'";
    let [check, citations, args @ ..] = words else {
        return Err(USAGE.into());
    };
    if check != "check" || citations != "citations" {
        return Err(USAGE.into());
    }
    let (path, issuer) = match args {
        [path] => (path, None),
        [path, flag, name] if flag == "--issuer" => (path, Some(name)),
        [flag, name, path] if flag == "--issuer" => (path, Some(name)),
        _ => return Err(USAGE.into()),
    };
    if path.trim().is_empty() || path.starts_with("--") {
        return Err(USAGE.into());
    }
    match issuer {
        None => Ok(crate::CliCommand::CheckCitations(path.into())),
        Some(name) if fmine_public::sources::is_issuer_name(name) => {
            Ok(crate::CliCommand::CheckWorkbookCitations {
                input: path.into(),
                issuer: name.clone(),
            })
        }
        _ => Err(USAGE.into()),
    }
}

/// DESIGN (BD-329.S2): make the strict emitted-number check usable on saved output before all legacy
/// payloads have migrated. Findings survive the refusal rather than becoming an empty result.
pub(super) fn check_citations(input: &Path, root: &Path, issuer: Option<&str>) -> Envelope {
    if issuer.is_some()
        && let Err(refusal) = fmine_public::refuse_if_salted(root)
    {
        return Envelope::refused(CITATIONS_VERB, refusal, Vec::new());
    }
    let (text, source) = match fmine_io::source::read(
        &root.join(input),
        "citation audit",
        fmine_public::citation::MAX_CITATION_JSON_BYTES as u64,
    ) {
        Ok(source) => source,
        Err(refusal) => return Envelope::refused(CITATIONS_VERB, refusal, Vec::new()),
    };
    let replay = issuer.and_then(|issuer| assurance::audit(&text, issuer, root));
    let (findings, verification, no_claim) = if let Some(replay) = replay {
        let replay = match replay {
            Ok(replay) => replay,
            Err(refusal) => return Envelope::refused(CITATIONS_VERB, refusal, actions()),
        };
        (replay.findings, replay.receipt, assurance::NO_CLAIM)
    } else if let Some(issuer) = issuer {
        let audit = match load_issuer_profile(root, issuer).and_then(|profile| {
            fmine_public::citation::audit_workbook_citations(&text, profile, root)
        }) {
            Ok(audit) => audit,
            Err(refusal) => return Envelope::refused(CITATIONS_VERB, refusal, actions()),
        };
        let files = audit
            .workbooks
            .iter()
            .map(|(file, hash)| format!(r#"{{"file":{},"sha256":{}}}"#, js(file), js(hash)))
            .collect::<Vec<_>>()
            .join(",");
        let receipt = format!(
            r#","workbook_verification":{{"issuer":{},"matching_cell_values":{},"matching_derivations":{},"workbooks":[{files}]}}"#,
            js(issuer),
            audit.matching_cell_values,
            audit.matching_derivations
        );
        (audit.findings, receipt, WORKBOOK_NO_CLAIM)
    } else {
        (
            fmine_public::citation::uncited(&text),
            String::new(),
            CITATIONS_NO_CLAIM,
        )
    };
    let rows = findings
        .iter()
        .map(|finding| {
            format!(
                "{{\"path\":{},\"kind\":{},\"at\":{}}}",
                js(&finding.path),
                js(finding.kind),
                js(&finding.at)
            )
        })
        .collect::<Vec<_>>()
        .join(",");
    let digest = fmine_core::Digest32(source.artifact_sha256).to_hex();
    let payload = format!(
        "{{\"schema\":\"fmine.citation-check.v1\",\"rules_version\":{},\"input\":{{\"path\":{},\"sha256\":{}}},\"valid\":{},\"findings\":[{rows}]{verification}}}",
        js(fmine_public::citation::RULES_VERSION),
        js(&source.artifact_path),
        js(&digest),
        findings.is_empty(),
    );
    let mut envelope = if findings.is_empty() {
        Envelope::ok(CITATIONS_VERB, payload, Vec::new())
    } else {
        let mut refused = Envelope::refused(
            CITATIONS_VERB,
            Refusal::new(
                RefusalCode::UncitedOutput508,
                "Serialized citation audit failed; payload.findings retains every offending JSON path",
            ),
            Vec::new(),
        );
        refused.payload_json = payload;
        refused
    };
    envelope.no_claim = Some(no_claim);
    let mut markdown = format!(
        "# Numeric citation audit\n\nResult: **{}**.\n\nInput SHA-256: `{digest}`.\n\n{no_claim}\n",
        envelope.status,
    );
    if let Some(issuer) = issuer {
        let _ = writeln!(
            markdown,
            "\nWorkbook registry: `{issuer}`. The JSON receipt lists each verified file and digest."
        );
    }
    if !findings.is_empty() {
        markdown.push_str("\n| JSON path | Finding | Source locator |\n|---|---|---|\n");
        for finding in &findings {
            let _ = writeln!(
                markdown,
                "| {} | {} | {} |",
                crate::worksheet_input::markdown_cell(&finding.path),
                crate::worksheet_input::markdown_cell(finding.kind),
                crate::worksheet_input::markdown_cell(&finding.at),
            );
        }
    }
    envelope.rendered_markdown = Some(markdown);
    envelope
}

fn actions() -> Vec<NextAction> {
    vec![NextAction::new(
        "fmine doctor",
        "inspect registered source availability",
    )]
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
        None if through.is_none() && definitions.is_none() => {
            run_synthetic_assurance(&[]).map(|r| workbook_envelope(&r))
        }
        None => {
            return Envelope::usage_error("check tables", "source selectors require --issuer");
        }
    };
    result.unwrap_or_else(|r| Envelope::refused("check tables", r, actions()))
}

fn document_tables(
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
        let clashes = report.agreement.accepted_pending_clashes();
        if !clashes.is_empty() {
            return Err(Refusal::new(
                RefusalCode::NotObservable202,
                clashes.join("; "),
            ));
        }
        accepted.extend(report.agreement.accepted);
        pending.extend(report.agreement.single_reader);
    }
    accepted.sort_by(|a, b| a.locator.cmp(&b.locator));
    pending.sort();
    let metrics = if definitions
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
    let report =
        roll_forward::assess_with_metrics(&definitions, &accepted, &profile.documents, &metrics);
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
    Ok(envelope)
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
        let terms = d
            .terms
            .iter()
            .map(|t| {
                format!(
                    "{} × {} ({}, {})",
                    t.sign,
                    t.quantity,
                    t.period,
                    t.role.as_str()
                )
            })
            .collect::<Vec<_>>()
            .join("; ");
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
        "\n## Joint results\n\n| Identities | Result | Checked certificate |\n|---|---|---|\n",
    );
    for check in &report.components {
        let _ = writeln!(
            out,
            "| {} | {} | {} |",
            text(&check.component.identities.join(", ")),
            outcome(&check.component.outcome),
            check
                .certificate_digest
                .as_deref()
                .map_or_else(|| "—".to_string(), |d| format!("`{d}`")),
        );
        if let Outcome::Indeterminate { reason } = &check.component.outcome {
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
            "\n## Unresolved identities\n\n| Identity | Document | Reason |\n|---|---|---|\n",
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

fn workbook_envelope(report: &PublicAssuranceReport) -> Envelope {
    if let Err(refusal) = fmine_public::citation::validate_report(report) {
        return Envelope::refused("check tables", refusal, actions());
    }
    // Reuse the authoritative workbook ledger and its exact certificate; never reconstruct a second verdict.
    let payload = format!(
        "{{\"schema\":\"fmine.table-check.v1\",\"mode\":\"workbooks\",\"lane\":{},\
         \"assurance\":{},\"no_claim\":{}}}",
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn citation_audit_retains_exact_paths_digest_and_refusal() {
        use fmine_io::omf::json;

        let root =
            std::env::temp_dir().join(format!("fmine-citation-audit-{}", std::process::id()));
        std::fs::create_dir_all(&root).expect("temporary directory");
        let source_sha = "a".repeat(64);
        let valid = format!(
            "{{\"sources\":[{{\"file\":\"Example.xlsx\",\"sha256\":\"{source_sha}\"}}],\"amount\":{{\"v\":-2.5e-3,\"at\":\"Example.xlsx:Sheet!A1\",\"sha256\":\"{source_sha}\"}}}}"
        );
        std::fs::write(root.join("valid.json"), &valid).expect("valid payload");
        let ok = check_citations(Path::new("valid.json"), &root, None);
        assert_eq!((ok.status, ok.exit_code), ("ok", 0));
        assert!(ok.payload_json.contains(&sha256(valid.as_bytes()).to_hex()));
        assert_eq!(
            ok.to_json(),
            check_citations(Path::new("valid.json"), &root, None).to_json()
        );

        let bad = r#"{"schema_version":"fmine.env.v1","exit_code":0,"payload":{"rogue":1637}}"#;
        std::fs::write(root.join("bad.json"), bad).expect("invalid payload");
        let refused = check_citations(Path::new("bad.json"), &root, None);
        assert_eq!((refused.status, refused.exit_code), ("refused", 8));
        assert_eq!(
            refused.refusal.as_ref().expect("refusal").code,
            "FMINE-REF-508"
        );
        let parsed = json::parse(refused.payload_json.as_bytes()).expect("audit JSON");
        assert_eq!(
            parsed.get("valid").and_then(json::Json::as_bool),
            Some(false)
        );
        let findings = parsed
            .get("findings")
            .and_then(json::Json::as_array)
            .expect("findings");
        assert_eq!(findings.len(), 1);
        assert_eq!(
            findings[0].get("path").and_then(json::Json::as_str),
            Some("$.payload.rogue")
        );
        assert!(
            refused
                .rendered_markdown
                .as_ref()
                .expect("Markdown")
                .contains("$.payload.rogue")
        );
        assert!(
            refused
                .payload_json
                .contains(&sha256(bad.as_bytes()).to_hex())
        );

        std::fs::write(root.join("malformed.json"), "{\"amount\":").expect("malformed");
        assert_eq!(
            check_citations(Path::new("malformed.json"), &root, None).exit_code,
            8
        );
        assert_eq!(
            check_citations(Path::new("absent.json"), &root, None).exit_code,
            5
        );
    }

    #[test]
    fn citation_command_replays_displayed_and_stored_values_from_registered_bytes() {
        use fmine_public::synthetic::{SYNTHETIC_AISC_FILE as FILE, write_issuer_workspace};

        let root =
            std::env::temp_dir().join(format!("fmine-workbook-citation-{}", std::process::id()));
        write_issuer_workspace(&root).expect("source workbooks");
        let profile = load_issuer_profile(&root, "synthetic").expect("profile");
        let source = profile
            .sources
            .iter()
            .find(|row| row.file_name == FILE)
            .unwrap();
        let digest = &source.sha256_hex;
        let at = format!("{FILE}:Q1 2030!G5");
        let original = format!(
            r#"{{"sources":[{{"file":"{FILE}","sha256":"{digest}"}}],"printed":{{"v":100,"at":"{at}","sha256":"{digest}"}},"stored":{{"v":1.004e2,"value_basis":"stored","at":"{at}","sha256":"{digest}"}}}}"#
        );
        let args =
            ["check", "citations", "amount.json", "--issuer", "synthetic"].map(str::to_owned);
        let (cmd, _, _) = crate::parse_args(&args, &root).expect("issuer audit");
        let run = |input: &str| {
            std::fs::write(root.join("amount.json"), input).unwrap();
            crate::execute_command(&cmd, &root)
        };
        let valid = run(&original);
        assert_eq!(
            (valid.status, valid.exit_code),
            ("ok", 0),
            "{}",
            valid.to_json()
        );
        assert!(valid.payload_json.contains(r#""matching_cell_values":2"#));

        for (forged, path, kind) in [
            (
                original.replace("1.004e2", "100.400000000000001"),
                "$.stored.v",
                "source_value_mismatch",
            ),
            (
                original.replace(digest, &"f".repeat(64)),
                "$.sources[0].sha256",
                "registered_digest_mismatch",
            ),
            (
                original.replace("!G5", "!B2"),
                "$.printed.at",
                "non_numeric_source_cell",
            ),
            (
                original.replace("!G5", "!Z999"),
                "$.printed.at",
                "missing_source_cell",
            ),
            (
                original.replace(FILE, "Other.xlsx"),
                "$.sources[0].file",
                "unregistered_workbook",
            ),
        ] {
            let rejected = run(&forged);
            assert_eq!((rejected.status, rejected.exit_code), ("refused", 8));
            assert!(
                rejected.payload_json.contains(path) && rejected.payload_json.contains(kind),
                "{}",
                rejected.payload_json
            );
        }

        let derivation = format!(
            r#"{{"sources":[{{"file":"{FILE}","sha256":"{digest}"}}],"sum":{{"v":100,"rule":"aisc.footing.component_sum","rules_version":"m0-ledger/1","in":["{at}"]}}}}"#
        );
        assert_eq!(run(&derivation).exit_code, 0);
        let missing_input = run(&derivation.replace("!G5", "!Z999"));
        assert_eq!(missing_input.exit_code, 8);
        assert!(missing_input.payload_json.contains("$.sum.in[0]"));

        std::fs::write(root.join(&profile.corpus_dir).join(FILE), b"changed source").unwrap();
        let refused = run(&original);
        assert_eq!(refused.refusal.unwrap().code, "FMINE-REF-505");
    }

    #[test]
    fn workbook_citation_command_replays_calculations_and_preserves_rejections() {
        use fmine_public::synthetic::{SYNTHETIC_AISC_FILE as FILE, write_issuer_workspace};

        let root =
            std::env::temp_dir().join(format!("fmine-derived-citation-{}", std::process::id()));
        write_issuer_workspace(&root).expect("source workbooks");
        let profile = load_issuer_profile(&root, "synthetic").expect("profile");
        let digest = &profile
            .sources
            .iter()
            .find(|row| row.file_name == FILE)
            .unwrap()
            .sha256_hex;
        let equations: [(&str, &str, &str, &[&str]); 5] = [
            (
                "sum",
                "aisc.footing.component_sum",
                "250",
                &["C5", "C6", "C7"],
            ),
            (
                "residual",
                "aisc.footing.residual",
                "100",
                &["C8", "C5", "C6", "C7"],
            ),
            (
                "count",
                "ledger.count",
                "5",
                &["D5", "D6", "D7", "D9", "D10"],
            ),
            (
                "range_lo",
                "aisc.rate_interval",
                "1965.174",
                &["D13", "D11", "D5", "D6", "D7", "D9", "D10"],
            ),
            (
                "range_hi",
                "aisc.rate_interval",
                "2035.176",
                &["D13", "D11", "D5", "D6", "D7", "D9", "D10"],
            ),
        ];
        let fields = equations
            .iter()
            .map(|(name, rule, value, cells)| {
                let inputs = cells
                    .iter()
                    .map(|cell| js(&format!("{FILE}:Q1 2030!{cell}")))
                    .collect::<Vec<_>>()
                    .join(",");
                format!(
                    r#""{name}":{{"v":{value},"name":"{name}","rule":"{rule}","rules_version":"m0-ledger/1","in":[{inputs}]}}"#
                )
            })
            .collect::<Vec<_>>()
            .join(",");
        let original =
            format!(r#"{{"sources":[{{"file":"{FILE}","sha256":"{digest}"}}],{fields}}}"#);
        let args = [
            "check",
            "citations",
            "calculations.json",
            "--issuer",
            "synthetic",
        ]
        .map(str::to_owned);
        let (command, _, _) = crate::parse_args(&args, &root).expect("issuer audit");
        let run = |input: &str| {
            std::fs::write(root.join("calculations.json"), input).unwrap();
            crate::execute_command(&command, &root)
        };
        let valid = run(&original);
        assert_eq!(
            (valid.status, valid.exit_code),
            ("ok", 0),
            "{}",
            valid.to_json()
        );
        assert!(valid.payload_json.contains(r#""matching_derivations":5"#));
        assert_eq!(valid.to_json(), run(&original).to_json());

        for (before, after, path) in [
            (r#""v":250"#, r#""v":251"#, "$.sum.v"),
            (r#""v":100"#, r#""v":99"#, "$.residual.v"),
            (r#""v":5"#, r#""v":6"#, "$.count.v"),
            (r#""v":1965.174"#, r#""v":1965.175"#, "$.range_lo.v"),
            (r#""v":2035.176"#, r#""v":2035.175"#, "$.range_hi.v"),
        ] {
            let forged = original.replace(before, after);
            assert_ne!(forged, original);
            let rejected = run(&forged);
            assert_eq!((rejected.status, rejected.exit_code), ("refused", 8));
            assert_eq!(rejected.refusal.as_ref().unwrap().code, "FMINE-REF-508");
            assert!(
                rejected.payload_json.contains(path),
                "{}",
                rejected.payload_json
            );
            assert!(rejected.payload_json.contains("derived_value_mismatch"));
            assert!(
                rejected
                    .payload_json
                    .contains(r#""matching_derivations":4"#)
            );
            assert!(
                rejected
                    .payload_json
                    .contains(&sha256(forged.as_bytes()).to_hex())
            );
            assert!(rejected.rendered_markdown.as_ref().unwrap().contains(path));
        }
    }

    #[test]
    fn citation_command_parses_only_one_input_and_is_discoverable() {
        use crate::{CliCommand, OutputFormat, execute_command, parse_args};

        let root = Path::new(".");
        let args = ["check", "--json", "citations", "payload.json"].map(str::to_owned);
        let (command, format, _) = parse_args(&args, root).expect("command");
        assert_eq!(command, CliCommand::CheckCitations("payload.json".into()));
        assert_eq!(format, OutputFormat::Json);
        for words in [
            vec!["check", "citations"],
            vec!["check", "citations", "a.json", "b.json"],
            vec!["check", "citations", "--synthetic"],
        ] {
            assert!(
                parse_args(
                    &words.into_iter().map(str::to_owned).collect::<Vec<_>>(),
                    root
                )
                .is_err()
            );
        }
        let docs = execute_command(&CliCommand::RobotDocs, root);
        assert!(docs.payload_json.contains("fmine.citation-check.v1"));
        assert!(docs.payload_json.contains("check citations"));
    }

    #[test]
    fn workbook_envelope_refuses_a_changed_assessment() {
        let mut report = run_synthetic_assurance(&[]).expect("synthetic");
        report.mine_ledger.components += 1;
        let envelope = workbook_envelope(&report);
        assert_eq!((envelope.status, envelope.exit_code), ("refused", 3));
        assert_eq!(envelope.payload_json, "null");
        assert!(envelope.anchor_id.is_none());
        assert!(envelope.certificate.is_none());
        assert!(envelope.rendered_markdown.is_none());
        let refusal = envelope.refusal.as_ref().expect("refusal");
        assert_eq!(refusal.code, "FMINE-REF-208");
        assert!(refusal.what.contains("$.mine_stats_ledger"));
    }
}
