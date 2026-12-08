//! DESIGN (BD-330.S1): compose registered HTML evidence and exact workbook comparisons with assurance.
//! Determinism: Exact composition; explicit source cuts apply only to their respective appendices.

use std::io::Read;
use std::path::{Path, PathBuf};

use fmine_core::hash::sha256;
use fmine_evidence::{Refusal, RefusalCode};
use fmine_public::AssuranceCountFormat;
use fmine_public::html::{HtmlClaimsReport, HtmlWorkbookComparisons};
use fmine_public::key::{KeyedCell, PublicValue};
use fmine_public::sources::{is_issuer_name, load_issuer_profile, registry_path};
use fmine_registry::sources::is_date;

use crate::guidance::text;
use crate::{
    Envelope, assure_tables, html, json_string as js, load_public_assurance, render_loaded_public,
    tables, to_doctor,
};

pub const USAGE: &str = "assure public --issuer <issuer> --html-definitions <path> [--html-as-of YYYY-MM-DD] [--definitions <path> [--table-as-of YYYY-MM-DD]]";
pub const ROBOT_DOCS_JSON: &str = r#"{"command":"assure public --issuer <issuer> --html-definitions <path> [--html-as-of YYYY-MM-DD] [--definitions <path> [--table-as-of YYYY-MM-DD]]","schema":"fmine.assurance-html.v1","input":"Explicit fmine.html-claims.v1 mappings, registered source bytes and the same workbook assurance snapshot","output":"Unchanged identity certificate, complete declared_html.assessment and source-bound same-release workbook comparisons","comparison":"Gold AISC/sales and native copper AISC/C1/production/sales match issuer, subject, scope, physical period, reporting release, unit and printed basis; company totals require attributable labels and costs require same-block attributable sold evidence; no tonne/pound conversion is implicit","states":"equal, rounding_overlap, different, not_published or unavailable; no matching-value selection among competing counterparts","binding":"Separate appendix digest binds HTML assessment, comparison receipt and complete preceding assurance payload, including declared_tables when selected","cuts":"--html-as-of limits only HTML evidence; --table-as-of limits only declared PDF tables; workbook assurance remains retrospective","replay":"assure replay <saved.json> with the same explicit HTML and optional table selections","export":"--output with the existing reliance authority options saves and registers the same complete selected report","exclusions":"Cannot combine with --through or --synthetic. HTML cells remain source assertions; the identity certificate does not cover either appendix."}"#;
const NO_CLAIM: &str = "The HTML assessment retains its checked source bytes, mapping labels, exact tokens and Claims. Workbook comparisons retain the same reporting release and physical period, displayed rounding and explicit evidence of basis. The workbook identity certificate does not cover this appendix. Agreement does not establish issuer truth, authenticate publication times, certify a company non-GAAP definition or complete a real-source acceptance gate. An HTML evidence cut limits this appendix only; workbook assurance remains retrospective.";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Command {
    pub issuer: String,
    pub html_definitions: PathBuf,
    pub html_as_of: Option<String>,
    pub table_definitions: Option<PathBuf>,
    pub table_as_of: Option<String>,
}

fn refused(refusal: Refusal) -> Envelope {
    Envelope::refused("assure public", refusal, to_doctor())
}

fn registry_digest(root: &Path, issuer: &str) -> Result<String, Refusal> {
    const MAX_BYTES: u64 = 4 * 1024 * 1024;
    let path = registry_path(root, issuer);
    let failed = |detail| {
        Refusal::new(
            RefusalCode::InputMissingOrUnreadable506,
            format!(
                "HTML assurance source registry {}: {detail}",
                path.display()
            ),
        )
    };
    let mut bytes = Vec::new();
    std::fs::File::open(&path)
        .map_err(|error| failed(error.to_string()))?
        .take(MAX_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| failed(error.to_string()))?;
    if bytes.len() as u64 > MAX_BYTES {
        return Err(failed("registry exceeds the 4 MiB read bound".into()));
    }
    Ok(sha256(&bytes).to_hex())
}

/// Compose the explicit source selections without issuing a new workbook certificate.
pub fn execute(command: &Command, root: &Path) -> Envelope {
    execute_with_counts(command, root, AssuranceCountFormat::Cited)
}

pub(super) fn execute_with_counts(
    command: &Command,
    root: &Path,
    count_format: AssuranceCountFormat,
) -> Envelope {
    if !is_issuer_name(&command.issuer)
        || command.issuer == "synthetic"
        || command.html_definitions.as_os_str().is_empty()
        || command
            .table_definitions
            .as_ref()
            .is_some_and(|path| path.as_os_str().is_empty())
        || command
            .html_as_of
            .as_deref()
            .is_some_and(|cut| !is_date(cut))
        || command
            .table_as_of
            .as_deref()
            .is_some_and(|cut| !is_date(cut))
        || (command.table_as_of.is_some() && command.table_definitions.is_none())
    {
        return refused(Refusal::new(
            RefusalCode::UndeclaredUnitBasisOrTz107,
            "HTML assurance requires a registered issuer, explicit mappings and valid appendix-specific cuts",
        ));
    }
    if let Err(refusal) = fmine_public::refuse_if_salted(root) {
        return refused(refusal);
    }
    let registry_before = match registry_digest(root, &command.issuer) {
        Ok(digest) => digest,
        Err(refusal) => return refused(refusal),
    };
    let mut loaded = match load_public_assurance(&command.issuer, None, root) {
        Ok(loaded) => loaded,
        Err(envelope) => return *envelope,
    };
    let mut assurance = render_loaded_public(&mut loaded, root, count_format);
    if assurance.status != "ok" {
        return assurance;
    }
    let result = (|| {
        let report = fmine_public::html::run(
            root,
            &command.issuer,
            &command.html_definitions,
            command.html_as_of.as_deref(),
        )?;
        if report.registry_sha256 != registry_before
            || registry_digest(root, &command.issuer)? != registry_before
            || load_issuer_profile(root, &command.issuer)? != loaded.profile
        {
            return Err(Refusal::new(
                RefusalCode::DigestMismatch505,
                "source registry changed between workbook and HTML assurance snapshots",
            ));
        }
        let comparisons = fmine_public::html::compare_workbooks(
            &loaded.profile,
            &loaded.report.sources,
            &loaded.report.mine_stats,
            &loaded.report.mine_stats_claims.claims,
            &report,
        )?;
        if let Some(definitions) = command.table_definitions.as_deref() {
            let assessment = tables::document_tables(
                root,
                &loaded.profile,
                definitions,
                command.table_as_of.as_deref(),
                None,
            )?;
            assure_tables::attach(
                &mut assurance,
                &command.issuer,
                command.table_as_of.as_deref(),
                &assessment,
            )?;
        }
        attach(&mut assurance, &report, &comparisons)
    })();
    match result {
        Ok(()) => assurance,
        Err(refusal) => refused(refusal),
    }
}

fn display(cell: &KeyedCell) -> &str {
    match &cell.claim.value {
        PublicValue::Number {
            displayed: Ok(value),
            ..
        } => value,
        PublicValue::Number { stored, .. } => stored,
        PublicValue::Nil { token, .. } | PublicValue::NotApplicable { token } => token,
        PublicValue::Missing => "missing",
    }
}

fn comparisons_markdown(comparisons: &HtmlWorkbookComparisons) -> String {
    let mut out = format!(
        "\n### HTML / workbook comparisons\n\nComparison digest: `{}`.\n\n\
         Comparisons use the same reporting release, physical period and explicit basis. \
         Every requested HTML Claim remains present, including unavailable counterparts.\n\n\
         | HTML Claim and token | Workbook Claim and displayed token | State | Reason |\n\
         |---|---|---|---|\n",
        comparisons.digest().to_hex(),
    );
    for row in comparisons.rows() {
        let workbooks = row
            .workbooks
            .iter()
            .map(|cell| {
                format!(
                    "`{}` {} at {}",
                    cell.claim.claim_id,
                    text(display(cell)),
                    text(&cell.locator),
                )
            })
            .collect::<Vec<_>>()
            .join("; ");
        out.push_str(&format!(
            "| `{}` {} at {} | {} | {} | {} |\n",
            row.html.cell.claim.claim_id,
            text(display(&row.html.cell)),
            text(&row.html.cell.locator),
            if workbooks.is_empty() {
                "none"
            } else {
                &workbooks
            },
            row.state.as_str(),
            row.reason.map_or_else(|| "—".into(), text),
        ));
    }
    for row in comparisons.rows() {
        if row.labels.is_empty()
            && row.denominator_claim.is_none()
            && row.unavailable_workbooks.is_empty()
        {
            continue;
        }
        out.push_str(&format!(
            "\nWorkbook evidence for `{}`:\n\n",
            row.html.cell.claim.claim_id,
        ));
        for label in &row.labels {
            out.push_str(&format!(
                "- {}: {} at {} (SHA-256 `{}`).\n",
                text(label.role),
                text(&label.text),
                text(&label.at),
                text(&label.sha256),
            ));
        }
        for unavailable in &row.unavailable_workbooks {
            out.push_str(&format!(
                "- Unavailable competing observation at {} (SHA-256 `{}`): {}.\n",
                text(&unavailable.at),
                text(&unavailable.sha256),
                text(&unavailable.reason),
            ));
        }
        if let Some(denominator) = &row.denominator_claim {
            out.push_str(&format!(
                "- Same-block sold denominator: `{}` {} at {}.\n",
                denominator.claim.claim_id,
                text(display(denominator)),
                text(&denominator.locator),
            ));
        }
    }
    out
}

pub(super) fn attach(
    assurance: &mut Envelope,
    report: &HtmlClaimsReport,
    comparisons: &HtmlWorkbookComparisons,
) -> Result<(), Refusal> {
    let invalid = || {
        Refusal::new(
            RefusalCode::FrozenRecordMutation507,
            "HTML composition requires complete successful assurance and source assessments",
        )
    };
    let (Some(anchor), Some(certificate), Some(markdown)) = (
        assurance.anchor_id.as_deref(),
        assurance.certificate.as_deref(),
        assurance.rendered_markdown.as_mut(),
    ) else {
        return Err(invalid());
    };
    if assurance.status != "ok"
        || assurance.refusal.is_some()
        || !assurance.payload_json.starts_with('{')
        || !assurance.payload_json.ends_with('}')
    {
        return Err(invalid());
    }
    let baseline = sha256(assurance.payload_json.as_bytes()).to_hex();
    let body = format!(
        "{{\"schema\":\"fmine.assurance-html.v1\",\"issuer\":{},\"identity_anchor_id\":{},\"identity_certificate\":{},\"identity_certificate_covers_appendix\":false,\"assurance_payload_sha256\":{},\"html_as_of\":{},\"assessment\":{},\"comparisons\":{},\"no_claim\":{}}}",
        js(&report.issuer),
        js(anchor),
        js(certificate),
        js(&baseline),
        report.as_of.as_deref().map_or_else(|| "null".into(), js),
        html::report_json(report)?,
        comparisons.to_json(),
        js(NO_CLAIM),
    );
    let digest = sha256(format!("fmine.assurance-html/1\n{body}").as_bytes()).to_hex();
    let appendix = format!("{{\"digest\":{},{}", js(&digest), &body[1..]);
    assurance.payload_json.pop();
    assurance.payload_json.push_str(",\"declared_html\":");
    assurance.payload_json.push_str(&appendix);
    assurance.payload_json.push('}');
    markdown.push_str(&format!(
        "\n## Declared HTML evidence\n\nAppendix digest: `{digest}`. {NO_CLAIM}\n\n"
    ));
    markdown.push_str(&html::markdown(report));
    markdown.push_str(&comparisons_markdown(comparisons));
    Ok(())
}
