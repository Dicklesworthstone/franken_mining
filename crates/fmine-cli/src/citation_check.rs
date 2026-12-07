//! DESIGN (BD-329.S2): check a saved set of citations against explicit declarations or registered source bytes.

use std::fmt::Write as _;
use std::path::Path;

use fmine_evidence::{Refusal, RefusalCode};
use fmine_public::citation::{self, CitationFinding};
use fmine_public::sources::{is_issuer_name, load_issuer_profile};

use crate::{CliCommand, Envelope, json_string as js, to_doctor, worksheet_input};

pub(crate) const VERB: &str = "check citations";
pub(crate) const USAGE: &str = "check citations <citations.json> [--issuer <issuer>]";
pub(crate) const ROBOT_DOCS_JSON: &str = r#"{"command":"check citations <citations.json> [--issuer <issuer>]","schema":"fmine.citation-check.v1","input":"A JSON object of selected numeric citations with a sources array. An fmine.env.v1 wrapper may carry that object as payload. The file limit is 32 MiB. Use assure replay for complete assurance reports.","extracted":"Use v, at (file:sheet!A1) and sha256. With an issuer, visible workbook numbers use the displayed magnitude by default, or value_basis=stored for the exact stored decimal.","derived":"Equation rules use v, rule, rules_version and in. Residuals start with the total. Rates start with ounces and numerator, then counted lines, with name range_lo or range_hi. Workbook census rules use of with file:<name>@<sha256> or sources (the declared source rows).","result":"Counts verified cell values and derivations separately. Findings retain JSON paths and source locators. Invalid citations return FMINE-REF-508. Without an issuer the audit checks only submitted declarations."}"#;

const STRUCTURE_ONLY: &str = "Checks the submitted citation declarations. Source bytes and workbook calculations are unchecked.";
const WORKBOOKS: &str = "Uses the selected issuer registry to verify source bytes and replay submitted workbook equations and census counts. Completeness of the selected source and operand populations, accounting roles, and issuer truth are outside this check.";

pub(crate) fn parse(words: &[String]) -> Result<CliCommand, String> {
    let args = match words {
        [check, mode, args @ ..] if check == "check" && mode == "citations" => args,
        _ => return Err(USAGE.into()),
    };
    let (path, issuer) = match args {
        [path] => (path, None),
        [path, flag, issuer] if flag == "--issuer" => (path, Some(issuer)),
        [flag, issuer, path] if flag == "--issuer" => (path, Some(issuer)),
        _ => return Err(USAGE.into()),
    };
    if path.trim().is_empty()
        || path.starts_with("--")
        || issuer.is_some_and(|name| !is_issuer_name(name))
    {
        return Err(USAGE.into());
    }
    Ok(CliCommand::CheckCitations {
        input: path.into(),
        issuer: issuer.cloned(),
    })
}

pub(crate) fn execute(input: &Path, issuer: Option<&str>, root: &Path) -> Envelope {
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
                let audit = citation::audit_workbook_citations(&text, profile, root)?;
                let files = audit
                    .workbooks
                    .iter()
                    .map(|(name, digest)| {
                        format!(r#"{{"file":{},"sha256":{}}}"#, js(name), js(digest))
                    })
                    .collect::<Vec<_>>()
                    .join(",");
                let verification = format!(
                    r#"{{"issuer":{},"workbooks":[{files}],"matching_cell_values":{},"matching_derivations":{}}}"#,
                    js(issuer),
                    audit.matching_cell_values,
                    audit.matching_derivations,
                );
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

fn render(
    source: &fmine_core::anchor::SourceAnchor,
    bytes: usize,
    findings: &[CitationFinding],
    verification: &str,
    no_claim: &'static str,
) -> Envelope {
    let rows = findings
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
        .join(",");
    let payload = format!(
        r#"{{"schema":"fmine.citation-check.v1","rules_version":{},"input":{},"valid":{},"findings":[{rows}],"workbook_verification":{verification}}}"#,
        js(citation::RULES_VERSION),
        worksheet_input::source_json(source, bytes),
        findings.is_empty(),
    );
    let mut envelope = if findings.is_empty() {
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
    };
    envelope.no_claim = Some(no_claim);
    let digest = fmine_core::Digest32(source.artifact_sha256);
    let mut markdown = format!(
        "# Numeric citation audit\n\nResult **{}**. Input SHA-256 `{digest}`.\n\n{no_claim}\n",
        envelope.status,
    );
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
    envelope.rendered_markdown = Some(markdown);
    envelope
}
