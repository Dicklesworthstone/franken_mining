//! Complete annual reserve-replacement reports (BD-063). The CLI authenticates selected documents;
//! the pure metric engine retains source assertions and computes exact cumulative ratios.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use fmine_core::hash::{Digest32, sha256};
use fmine_evidence::{Refusal, RefusalCode};
use fmine_metrics::reserve_replacement::{
    self, Bounds, ClaimBasis, ReplacementClaims, ReplacementReport, SeriesAssessment, Totals,
};
use fmine_public::PublicAssuranceReport;
use fmine_public::sources::{
    IssuerProfile, is_issuer_name, load_issuer_profile, registry_path, transcriptions_path,
};
use fmine_public::transcribe::{check_docs, load_transcription_quantities_for_period_as_of};
use fmine_registry::metrics::MetricRegistry;
use fmine_registry::reserve_replacement::{ReplacementRegistry, parse_replacement_registry};
use fmine_registry::sources::{DocumentRow, is_date};
use fmine_registry::transcriptions::{Accepted, Agreement, Locator};

use crate::guidance::{number, text};
use crate::{Envelope, NextAction, OutputFormat, json_string as js};

const VERB: &str = "reserve replacement";
pub(super) const METRICS_PATH: &str = "registries/metrics.toml";
pub(super) const BARRICK_BINDINGS: &str = "registries/reserve_replacement/barrick.toml";
const NO_CLAIM: &str = "Recomputes the declared reserve-replacement definitions from registered issuer assertions. \
    Closed half-last-digit rounding intervals are arithmetic assumptions, not a statistical confidence interval. \
    Approximate headlines supply no numerical tolerance. These checks do not verify physical reserves, classify \
    resources, certify disclosure, establish a complete historical information set or imply issuer affiliation.";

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

fn read(path: &Path, what: &str) -> Result<String, Refusal> {
    std::fs::read_to_string(path).map_err(|e| {
        Refusal::new(
            RefusalCode::InputMissingOrUnreadable506,
            format!("{what} {}: {e}", path.display()),
        )
    })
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
    envelope.rendered_markdown = Some(loaded.to_markdown(command.as_of.as_deref()));
    Ok(envelope)
}

/// One authenticated source snapshot shared by the reserve report, disclosure lint and assurance.
pub(super) struct Loaded {
    pub(super) report: ReplacementReport,
    pub(super) claims: Vec<ReplacementClaims>,
    pending: Vec<(Locator, String)>,
    pub(super) digest: String,
    pub(super) bindings_sha256: Digest32,
    pub(super) rules_sha256: Digest32,
    body: String,
}

impl Loaded {
    pub(super) fn to_json(&self) -> String {
        format!("{{\"digest\":{},{}", js(&self.digest), &self.body[1..])
    }

    pub(super) fn to_markdown(&self, as_of: Option<&str>) -> String {
        markdown(
            &self.report,
            &self.claims,
            &self.pending,
            as_of,
            &self.digest,
        )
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
pub(super) fn in_assurance(
    root: &Path,
    profile: &IssuerProfile,
    report: &PublicAssuranceReport,
) -> Result<Option<Loaded>, Refusal> {
    let Some(t) = report
        .transcriptions
        .as_ref()
        .filter(|_| profile.issuer == "barrick" && profile.through.is_none())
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

pub(super) fn load(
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
