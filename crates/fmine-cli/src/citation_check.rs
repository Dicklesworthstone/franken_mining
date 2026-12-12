//! DESIGN (BD-329.S2): check a saved set of citations against explicit declarations or registered source bytes.

use std::fmt::Write as _;
use std::fs::File;
use std::io::BufReader;
use std::path::{Path, PathBuf};

use fmine_evidence::{Refusal, RefusalCode};
use fmine_public::citation::{self, CitationFinding};
use fmine_public::sources::{is_issuer_name, load_issuer_profile};

use crate::{CliCommand, Envelope, json_string as js, to_doctor, worksheet_input};

pub(crate) const VERB: &str = "check citations";
pub(crate) const USAGE: &str = "check citations <citations.json> [--issuer <issuer>] [--ndjson | --definitions <path> [--table-as-of YYYY-MM-DD]]";
pub(crate) const ROBOT_DOCS_JSON: &str = r#"{"command":"check citations <citations.json> [--issuer <issuer>] [--ndjson | --definitions <path> [--table-as-of YYYY-MM-DD]]","tables":"For a single complete assurance envelope with PDF tables, repeat its --issuer, --definitions and optional --table-as-of. The full envelope must reproduce before workbook values are credited.","schema":"fmine.citation-check.v1","ndjson_schema":"fmine.citation-check.ndjson.v1","input":"A complete assurance envelope or a JSON object of selected numeric citations with a sources array (128 MiB limit, reported with input.sha256), or with --ndjson a newline-delimited stream of JSON records (16 MiB per line, unbounded stream length, reported with stream.blake3).","extracted":"Use v, at (file:sheet!A1) and sha256. With an issuer, visible workbook numbers use the displayed magnitude by default, or value_basis=stored for the exact stored decimal.","derived":"Equation rules use v, rule, rules_version and in. Residuals start with the total. Rates start with ounces and numerator, then counted lines, with name range_lo or range_hi. Workbook census rules use of with file:<name>@<sha256> or sources (the declared source rows).","result":"Counts verified cell values and derivations separately. Findings retain JSON paths and source locators. Invalid citations return FMINE-REF-508. Without an issuer the audit checks only submitted declarations."}"#;

const STRUCTURE_ONLY: &str = "Checks the submitted citation declarations. Source bytes and workbook calculations are unchecked.";
const WORKBOOKS: &str = "Uses the selected issuer registry to verify source bytes and replay submitted workbook equations and census counts. Completeness of the selected source and operand populations, accounting roles, and issuer truth are outside this check.";

pub(crate) fn parse(words: &[String]) -> Result<CliCommand, String> {
    let args = match words {
        [check, mode, args @ ..] if check == "check" && mode == "citations" => args,
        _ => return Err(USAGE.into()),
    };
    let mut path: Option<&String> = None;
    let mut issuer: Option<&String> = None;
    let mut ndjson = false;
    let mut definitions = None;
    let mut cut = None;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--definitions"
                if definitions.is_none()
                    && args
                        .get(i + 1)
                        .is_some_and(|v| !v.starts_with("--") && !v.trim().is_empty()) =>
            {
                definitions = Some(PathBuf::from(&args[i + 1]));
                i += 2;
            }
            "--table-as-of"
                if cut.is_none()
                    && args
                        .get(i + 1)
                        .is_some_and(|v| fmine_registry::sources::is_date(v)) =>
            {
                cut = Some(args[i + 1].clone());
                i += 2;
            }
            "--ndjson" if !ndjson => {
                ndjson = true;
                i += 1;
            }
            "--issuer" if issuer.is_none() && i + 1 < args.len() => {
                issuer = Some(&args[i + 1]);
                i += 2;
            }
            flag if flag.starts_with("--") => return Err(USAGE.into()),
            _ if path.is_none() => {
                path = Some(&args[i]);
                i += 1;
            }
            _ => return Err(USAGE.into()),
        }
    }
    let path = path.ok_or_else(|| USAGE.to_string())?;
    if path.trim().is_empty()
        || issuer.is_some_and(|name| !is_issuer_name(name))
        || definitions.is_some() && (ndjson || issuer.is_none())
        || cut.is_some() && definitions.is_none()
    {
        return Err(USAGE.into());
    }
    Ok(CliCommand::CheckCitations {
        input: path.into(),
        issuer: issuer.cloned(),
        ndjson,
        tables: definitions.map(|path| (path, cut)),
    })
}

pub(crate) fn execute(
    input: &Path,
    issuer: Option<&str>,
    ndjson: bool,
    tables: Option<&(PathBuf, Option<String>)>,
    root: &Path,
) -> Envelope {
    if ndjson {
        return execute_ndjson(input, issuer, root);
    }
    let run = || -> Result<Envelope, Refusal> {
        if issuer.is_some() {
            fmine_public::refuse_if_salted(root)?;
        }
        let (text, source) = worksheet_input::read(
            &root.join(input),
            "citation audit",
            citation::MAX_CITATION_JSON_BYTES as u64,
        )?;
        let (findings, verification, no_claim) = match issuer {
            Some(issuer) => {
                let profile = load_issuer_profile(root, issuer)?;
                let baseline;
                let mut selected = None;
                let audited = if let Some((definitions, cut)) = tables {
                    let date = cut.as_deref();
                    let (mut current, assessment) = match crate::assure_tables::prepare(
                        root,
                        issuer,
                        definitions,
                        date,
                        fmine_public::AssuranceCountFormat::Cited,
                    ) {
                        Ok(parts) => parts,
                        Err(mut failure) => {
                            failure.verb = VERB.into();
                            return Ok(*failure);
                        }
                    };
                    // DESIGN (bd-lw9d). Authenticate every submitted field before auditing the
                    // original workbook payload. The saved report cannot select a file or a date.
                    baseline = current.payload_json.clone();
                    crate::assure_tables::attach(&mut current, issuer, date, &assessment)?;
                    let expected = current.to_json();
                    if text.strip_suffix('\n').unwrap_or(&text) != expected {
                        let parse = |s: &str| {
                            fmine_io::omf::json::parse(s.as_bytes())
                                .map_err(|e| Refusal::new(RefusalCode::UncitedOutput508, e))
                        };
                        if let Some((path, kind)) = crate::assure_replay::first_difference(
                            &parse(&expected)?,
                            &parse(&text)?,
                            "$",
                        ) {
                            return Ok(render(
                                &source,
                                text.len(),
                                &[CitationFinding {
                                    path,
                                    kind,
                                    at: String::new(),
                                }],
                                "null",
                                WORKBOOKS,
                            ));
                        }
                    }
                    selected = Some(format!(
                        r#"{{"definitions":{},"table_as_of":{},"matches":true}}"#,
                        js(&definitions.to_string_lossy()),
                        date.map_or_else(|| "null".into(), js)
                    ));
                    &baseline
                } else {
                    &text
                };
                let audit = citation::audit_workbook_citations(audited, profile, root)?;
                let mut verification = format_workbook_verification(
                    issuer,
                    &audit.workbooks,
                    audit.matching_cell_values,
                    audit.matching_derivations,
                );
                if let Some(checked) = selected {
                    verification.pop();
                    verification.push_str(&format!(",\"declared_tables\":{checked}}}"));
                }
                (audit.findings, verification, WORKBOOKS)
            }
            None => (citation::uncited(&text), "null".into(), STRUCTURE_ONLY),
        };
        Ok(render(
            &source,
            text.len(),
            &findings,
            &verification,
            no_claim,
        ))
    };
    run().unwrap_or_else(|refusal| Envelope::refused(VERB, refusal, to_doctor()))
}

fn execute_ndjson(input: &Path, issuer: Option<&str>, root: &Path) -> Envelope {
    let run = || -> Result<Envelope, Refusal> {
        if issuer.is_some() {
            fmine_public::refuse_if_salted(root)?;
        }
        let full = root.join(input);
        let io_err = |msg: String| Refusal::new(RefusalCode::InputMissingOrUnreadable506, msg);
        let path_str = full.to_str().ok_or_else(|| {
            io_err(format!(
                "citation audit {}: path must be UTF-8",
                full.display()
            ))
        })?;
        let meta = std::fs::metadata(&full)
            .map_err(|e| io_err(format!("citation audit {}: {e}", full.display())))?;
        if !meta.is_file() {
            return Err(io_err(format!(
                "citation audit {} is not a regular file",
                full.display()
            )));
        }
        let profile = issuer
            .map(|name| load_issuer_profile(root, name))
            .transpose()?;
        let file = File::open(&full)
            .map_err(|e| io_err(format!("citation audit {}: {e}", full.display())))?;
        if !file
            .metadata()
            .map_err(|e| io_err(format!("citation audit {}: {e}", full.display())))?
            .is_file()
        {
            return Err(io_err(format!(
                "citation audit {} is not a regular file",
                full.display()
            )));
        }
        let audit = citation::audit_citations_ndjson_reader(
            BufReader::new(file),
            profile.as_ref().map(|p| (p, root)),
        )?;
        let (verification, no_claim) = match issuer {
            Some(name) => (
                format_workbook_verification(
                    name,
                    &audit.workbooks,
                    audit.matching_cell_values,
                    audit.matching_derivations,
                ),
                WORKBOOKS,
            ),
            None => ("null".into(), STRUCTURE_ONLY),
        };
        let rows = format_finding_rows(&audit.findings);
        let stream_json = format!(
            r#"{{"path":{},"blake3":{},"bytes":{},"records":{},"max_line_bytes":{}}}"#,
            js(path_str),
            js(&audit.blake3),
            audit.bytes,
            audit.records,
            citation::MAX_CITATION_NDJSON_LINE_BYTES,
        );
        let payload = format!(
            r#"{{"schema":"fmine.citation-check.ndjson.v1","rules_version":{},"stream":{stream_json},"valid":{},"findings":[{rows}],"workbook_verification":{verification}}}"#,
            js(citation::RULES_VERSION),
            audit.findings.is_empty(),
        );
        let mut envelope = verdict_envelope(payload, audit.findings.is_empty());
        envelope.no_claim = Some(no_claim);
        let mut md = format!(
            "# Numeric citation stream audit\n\nResult **{}**. Records `{}`. Input BLAKE3 `{}`.\n\n{no_claim}\n",
            envelope.status, audit.records, audit.blake3,
        );
        append_findings_markdown(&mut md, &audit.findings);
        envelope.rendered_markdown = Some(md);
        Ok(envelope)
    };
    run().unwrap_or_else(|refusal| Envelope::refused(VERB, refusal, to_doctor()))
}

fn format_workbook_verification(
    issuer: &str,
    workbooks: &std::collections::BTreeMap<String, String>,
    matching_cell_values: usize,
    matching_derivations: usize,
) -> String {
    let files = workbooks
        .iter()
        .map(|(name, digest)| format!(r#"{{"file":{},"sha256":{}}}"#, js(name), js(digest)))
        .collect::<Vec<_>>()
        .join(",");
    format!(
        r#"{{"issuer":{},"workbooks":[{files}],"matching_cell_values":{matching_cell_values},"matching_derivations":{matching_derivations}}}"#,
        js(issuer),
    )
}

fn format_finding_rows(findings: &[CitationFinding]) -> String {
    findings
        .iter()
        .map(|f| {
            format!(
                r#"{{"path":{},"kind":{},"at":{}}}"#,
                js(&f.path),
                js(f.kind),
                js(&f.at)
            )
        })
        .collect::<Vec<_>>()
        .join(",")
}

fn verdict_envelope(payload: String, valid: bool) -> Envelope {
    if valid {
        Envelope::ok(VERB, payload, Vec::new())
    } else {
        let mut refused = Envelope::refused(
            VERB,
            Refusal::new(
                RefusalCode::UncitedOutput508,
                "check payload.findings for the invalid citation paths",
            ),
            Vec::new(),
        );
        refused.payload_json = payload;
        refused
    }
}

fn append_findings_markdown(markdown: &mut String, findings: &[CitationFinding]) {
    if !findings.is_empty() {
        markdown.push_str("\n| JSON path | Finding | Source locator |\n| --- | --- | --- |\n");
        for finding in findings {
            let _ = writeln!(
                markdown,
                "| {} | {} | {} |",
                worksheet_input::markdown_cell(&finding.path),
                worksheet_input::markdown_cell(finding.kind),
                worksheet_input::markdown_cell(&finding.at),
            );
        }
    }
}

fn render(
    source: &fmine_core::anchor::SourceAnchor,
    bytes: usize,
    findings: &[CitationFinding],
    verification: &str,
    no_claim: &'static str,
) -> Envelope {
    let rows = format_finding_rows(findings);
    let payload = format!(
        r#"{{"schema":"fmine.citation-check.v1","rules_version":{},"input":{},"valid":{},"findings":[{rows}],"workbook_verification":{verification}}}"#,
        js(citation::RULES_VERSION),
        worksheet_input::source_json(source, bytes),
        findings.is_empty(),
    );
    let mut envelope = verdict_envelope(payload, findings.is_empty());
    envelope.no_claim = Some(no_claim);
    let digest = fmine_core::Digest32(source.artifact_sha256);
    let mut markdown = format!(
        "# Numeric citation audit\n\nResult **{}**. Input SHA-256 `{digest}`.\n\n{no_claim}\n",
        envelope.status,
    );
    append_findings_markdown(&mut markdown, findings);
    envelope.rendered_markdown = Some(markdown);
    envelope
}
