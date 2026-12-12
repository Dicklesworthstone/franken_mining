//! Complete annual reserve-replacement reports (BD-063). Issuance and citation replay share
//! the authenticated reader in fmine-public.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use fmine_evidence::{Refusal, RefusalCode};
use fmine_metrics::reserve_replacement::{
    Bounds, ReplacementClaims, ReplacementReport, SeriesAssessment, Totals,
};
use fmine_public::PublicAssuranceReport;
use fmine_public::sources::{IssuerProfile, is_issuer_name, load_issuer_profile, registry_path};
use fmine_public::transcribe::reserve::NO_CLAIM;
pub(super) use fmine_public::transcribe::reserve::{BARRICK_BINDINGS, Loaded, METRICS_PATH, load};
use fmine_registry::sources::{DocumentRow, is_date};
use fmine_registry::transcriptions::{Accepted, Locator};

use crate::guidance::{number, text};
use crate::{Envelope, NextAction, OutputFormat};

const VERB: &str = "reserve replacement";

pub(crate) const VERB_USAGE: &str = "reserve replacement --issuer <issuer> --bindings <path> [--as-of YYYY-MM-DD] [--format json|markdown]";
pub(crate) const ROBOT_DOCS_JSON: &str = r#"{"inputs":"explicit complete annual selectors, optional aggregate totals and separately qualified headline, agreed PDF readings and registered metric rules","arithmetic":"ratio of cumulative net changes to explicitly signed depletion; exact rationals and joint rounding constraints","basis":"metal, ownership, excluded acquisitions/divestments, annual window and GEO price decks remain explicit","availability":"--as-of rejects declared documents after the cut; this retrospective report does not certify a complete hindcast information set","refusal":"missing or invalid series remains in the report and yields a nonzero exit; incompatible rounded headlines remain reported findings","authority":"issuer assertions only; no reserve classification or disclosure authority"}"#;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Command {
    issuer: String,
    bindings: PathBuf,
    as_of: Option<String>,
}

pub(crate) fn parse(
    args: &[String],
    default_root: &Path,
) -> Result<(Command, OutputFormat, PathBuf), String> {
    let mut fields = BTreeMap::new();
    let mut words = Vec::new();
    let mut i = 0;
    while i < args.len() {
        let arg = args[i].as_str();
        let (name, value) = match arg {
            "--json" => ("--format", "json".to_string()),
            "--issuer" | "--bindings" | "--as-of" | "--format" | "--workspace" => {
                i += 1;
                let value = args.get(i).ok_or_else(|| format!("missing {arg} value"))?;
                if value.trim().is_empty() || value.starts_with("--") {
                    return Err(format!("missing {arg} value"));
                }
                (arg, value.clone())
            }
            other if other.starts_with('-') => return Err(format!("unsupported option {other}")),
            word => {
                words.push(word);
                i += 1;
                continue;
            }
        };
        if fields.insert(name, value).is_some() {
            return Err(format!("{name} may be supplied only once"));
        }
        i += 1;
    }
    if words != ["reserve", "replacement"] {
        return Err("expected reserve replacement".into());
    }
    let workspace = fields
        .remove("--workspace")
        .map_or_else(|| default_root.to_path_buf(), PathBuf::from);
    let issuer = fields.remove("--issuer").ok_or("missing --issuer")?;
    if !is_issuer_name(&issuer) || !registry_path(&workspace, &issuer).is_file() {
        return Err(format!("unknown issuer {issuer:?}"));
    }
    let bindings = PathBuf::from(fields.remove("--bindings").ok_or("missing --bindings")?);
    let as_of = fields.remove("--as-of");
    if as_of.as_deref().is_some_and(|date| !is_date(date)) {
        return Err("--as-of requires YYYY-MM-DD".into());
    }
    let format = match fields.remove("--format").as_deref().unwrap_or("json") {
        "json" => OutputFormat::Json,
        "markdown" | "md" => OutputFormat::Markdown,
        _ => return Err("--format requires json or markdown".into()),
    };
    Ok((
        Command {
            issuer,
            bindings,
            as_of,
        },
        format,
        workspace,
    ))
}

fn actions() -> Vec<NextAction> {
    vec![NextAction::new(
        "fmine doctor",
        "inspect registered source availability",
    )]
}

pub(crate) fn execute(command: &Command, root: &Path) -> Envelope {
    execute_inner(command, root).unwrap_or_else(|r| Envelope::refused(VERB, r, actions()))
}

fn execute_inner(command: &Command, root: &Path) -> Result<Envelope, Refusal> {
    let profile = load_issuer_profile(root, &command.issuer)?;
    let loaded = load(
        &profile,
        &command.issuer,
        &command.bindings,
        command.as_of.as_deref(),
        root,
    )?;
    let payload = loaded.to_json();
    let mut envelope = if loaded.report.registry_refusal.is_some()
        || loaded
            .report
            .series
            .iter()
            .any(|s| matches!(s, SeriesAssessment::Refused(_)))
    {
        Envelope::refused(
            VERB,
            Refusal::new(
                RefusalCode::NotObservable202,
                "one or more declared reserve-replacement series cannot be computed; see retained checks",
            ),
            actions(),
        )
    } else {
        Envelope::ok(VERB, payload.clone(), actions())
    };
    envelope.payload_json = payload;
    envelope.no_claim = Some(NO_CLAIM);
    envelope.rendered_markdown = Some(to_markdown(&loaded, command.as_of.as_deref()));
    Ok(envelope)
}

pub(super) fn to_markdown(loaded: &Loaded, as_of: Option<&str>) -> String {
    markdown(
        &loaded.report,
        &loaded.claims,
        &loaded.pending,
        as_of,
        &loaded.digest,
    )
}

pub(super) fn in_assurance(
    root: &Path,
    profile: &IssuerProfile,
    report: &PublicAssuranceReport,
) -> Result<Option<Loaded>, Refusal> {
    fmine_public::transcribe::reserve::in_assurance(root, profile, report.transcriptions.as_ref())
}

fn bounds(value: Bounds) -> String {
    format!("{} to {}", number(value.lo), number(value.hi))
}

fn total_row(out: &mut String, name: &str, totals: &Totals) {
    let _ = writeln!(
        out,
        "| {name} | {} | {} | {} | {} |",
        number(totals.net_change.printed),
        number(totals.depletion.printed),
        number(totals.percent.printed),
        bounds(totals.percent.bounds)
    );
}

fn evidence_row(out: &mut String, role: &str, reading: &Accepted, doc: Option<&DocumentRow>) {
    let _ = writeln!(
        out,
        "| {} | {} | {} | {} | {} | {} | `{}` | {} |",
        text(role),
        text(&reading.token),
        text(&reading.unit),
        text(&reading.basis),
        text(&reading.period),
        text(&reading.locator.to_string()),
        text(&reading.doc_sha256),
        text(&reading.readers.join(", "))
    );
    if let Some(doc) = doc {
        let _ = writeln!(
            out,
            "\nSource availability: {} — {}.\n",
            text(&doc.published_at),
            text(&doc.published_at_basis)
        );
    }
}

fn evidence_header(out: &mut String) {
    out.push_str(
        "\n| Role | Printed token | Unit | Basis | Period | Locator | SHA-256 | Reader roles |\n\
                  |---|---|---|---|---|---|---|---|\n",
    );
}

fn markdown(
    report: &ReplacementReport,
    claims: &[ReplacementClaims],
    pending: &[(Locator, String)],
    as_of: Option<&str>,
    digest: &str,
) -> String {
    let mut out = format!(
        "# Reserve replacement — {}\n\nReport digest: `{digest}`.\n\n{}\n",
        text(&report.issuer),
        NO_CLAIM
    );
    if let Some(cut) = as_of {
        let _ = writeln!(
            out,
            "\nDeclared-document availability cut: {}. Current registered rules apply; this is not a complete hindcast information set.",
            text(cut)
        );
    }
    if let Some(reason) = &report.registry_refusal {
        let _ = writeln!(out, "\nRegistry refusal: {}", text(reason));
    }
    if !pending.is_empty() {
        out.push_str("\n## Pending readings\n\nThese locations lack an agreeing second reading.\n\n| Locator | Reader role |\n|---|---|\n");
        for (locator, reader) in pending {
            let _ = writeln!(out, "| {} | {} |", text(&locator.to_string()), text(reader));
        }
    }
    for result in &report.series {
        match result {
            SeriesAssessment::Refused(refused) => {
                let _ = writeln!(
                    out,
                    "\n## {}\n\nRefused: {}\n",
                    text(&refused.selection.id),
                    text(&refused.reason)
                );
                evidence_header(&mut out);
                for reading in &refused.evidence {
                    evidence_row(&mut out, &reading.quantity, reading, None);
                }
                for doc in &refused.documents {
                    let _ = writeln!(
                        out,
                        "\nSource {}: `{}`, available {} — {}.",
                        text(&doc.file),
                        text(&doc.sha256),
                        text(&doc.published_at),
                        text(&doc.published_at_basis)
                    );
                }
            }
            SeriesAssessment::Computed(value) => {
                let s = &value.selection;
                let _ = writeln!(
                    out,
                    "\n## {}\n\nDefinition: `{}`. Years: {}–{}. Amounts: {}; basis: {}. Depletion source convention: {}.\n\nDefinition source: {} ({}) — {}.\n",
                    text(&s.id),
                    text(&value.definition.id),
                    s.start_year,
                    s.end_year,
                    text(&s.unit),
                    text(&s.basis),
                    s.depletion_sign.as_str(),
                    text(&value.definition.source),
                    text(&value.definition.evidence),
                    text(&value.definition.formula)
                );
                if let Some(claims) = claims.iter().find(|c| c.derived().value.series_id == s.id) {
                    let _ = writeln!(
                        out,
                        "Calculation Claim: `{}`. Evidence remains issuer assertion; rounding bounds do not establish calibration.\n",
                        claims.derived().claim_id
                    );
                    out.push_str("| Input role | Period | Source Claim |\n|---|---|---|\n");
                    for input in claims.inputs() {
                        let _ = writeln!(
                            out,
                            "| {} | {} | `{}` |",
                            input.value.role.as_str(),
                            text(&input.value.reading.source.period),
                            input.claim_id
                        );
                    }
                    out.push('\n');
                }
                let _ = writeln!(
                    out,
                    "| View | Net change ({}) | Positive depletion ({}) | Replacement (%) | Closed rounding enclosure (%) |\n|---|---|---|---|---|",
                    text(&s.unit),
                    text(&s.unit)
                );
                total_row(&mut out, "Annual printed sums", &value.annual);
                if let Some(aggregate) = &value.aggregate {
                    total_row(&mut out, "Separate printed aggregate", &aggregate.totals);
                }
                let _ = writeln!(
                    out,
                    "\nJoint annual/aggregate rounding enclosure: **{}%**. No distinguished point is inferred from that intersection.\n",
                    bounds(value.joint.percent)
                );
                if let Some(headline) = &value.headline {
                    let _ = writeln!(
                        out,
                        "Headline: {}%; qualification: {}; assessment: `{}`.\n",
                        text(&headline.reading.source.token),
                        headline.kind.as_str(),
                        headline.state.as_str()
                    );
                    if headline.kind
                        == fmine_registry::reserve_replacement::HeadlineKind::Approximate
                    {
                        out.push_str("Approximate language supplies no numerical tolerance; comparison interval is absent.\n");
                    }
                }
                evidence_header(&mut out);
                for year in &value.years {
                    evidence_row(
                        &mut out,
                        &format!("{} net change", year.year),
                        &year.net_change.source,
                        None,
                    );
                    evidence_row(
                        &mut out,
                        &format!("{} signed depletion", year.year),
                        &year.depletion.source,
                        None,
                    );
                }
                if let Some(aggregate) = &value.aggregate {
                    evidence_row(
                        &mut out,
                        "aggregate net change",
                        &aggregate.net_change.source,
                        None,
                    );
                    evidence_row(
                        &mut out,
                        "aggregate signed depletion",
                        &aggregate.depletion.source,
                        None,
                    );
                }
                if let Some(headline) = &value.headline {
                    evidence_row(&mut out, "headline", &headline.reading.source, None);
                }
                let mut documents = BTreeMap::new();
                for year in &value.years {
                    documents.insert(&year.net_change.document.file, &year.net_change.document);
                    documents.insert(&year.depletion.document.file, &year.depletion.document);
                }
                if let Some(aggregate) = &value.aggregate {
                    documents.insert(
                        &aggregate.net_change.document.file,
                        &aggregate.net_change.document,
                    );
                    documents.insert(
                        &aggregate.depletion.document.file,
                        &aggregate.depletion.document,
                    );
                }
                if let Some(headline) = &value.headline {
                    documents.insert(&headline.reading.document.file, &headline.reading.document);
                }
                for doc in documents.values() {
                    let _ = writeln!(
                        out,
                        "\nSource {}: `{}`, available {} — {}.",
                        text(&doc.file),
                        text(&doc.sha256),
                        text(&doc.published_at),
                        text(&doc.published_at_basis)
                    );
                }
                if let Some(definition) = &value.geo_definition {
                    let _ = writeln!(
                        out,
                        "\nGEO definition: `{}` — {} ({}). Reported GEO is already converted; the retained decks are not applied again.\n\n| Year | Gold USD/oz | Copper USD/lb |\n|---|---|---|",
                        text(&definition.id),
                        text(&definition.source),
                        text(&definition.evidence)
                    );
                    for year in &value.years {
                        if let Some(deck) = &year.geo_deck {
                            let _ = writeln!(
                                out,
                                "| {} | {} | {} |",
                                year.year,
                                text(&deck.gold_usd_per_oz),
                                text(&deck.copper_usd_per_lb)
                            );
                        }
                    }
                }
            }
        }
    }
    out
}
