//! DESIGN (BD-070/BD-071): one assurance view retains the existing workbook ledger and an explicitly
//! selected, source-checked document-table assessment. Their certificate scopes remain separate.
//! Determinism: Exact composition over the existing assessment bytes.

use std::path::Path;

use fmine_core::hash::sha256;
use fmine_evidence::{Refusal, RefusalCode};
use fmine_public::AssuranceCountFormat;
use fmine_registry::sources::is_date;

use crate::{
    Envelope, json_string as js, load_public_assurance, render_loaded_public, tables, to_doctor,
};

const SCHEMA: &str = "fmine.assurance-tables.v1";
pub(super) const ROBOT_DOCS_JSON: &str = r#"{"command":"assure public --issuer <issuer> --definitions <path> [--table-as-of YYYY-MM-DD]","schema":"fmine.assurance-tables.v1","input":"Explicit fmine.table-identities.v1 definitions and registered workbook/PDF source bytes with reader-agreed transcriptions","output":"The unchanged workbook assurance plus declared_tables.assessment with full source-checked reserve, roll-forward and cutoff findings","binding":"Separate appendix digest binds the complete table assessment, baseline assurance payload, identity anchor and certificate","certificate_scope":"The workbook identity certificate does not cover the appendix","table_as_of":"Applies only to declared document tables; every declared document must be published by the cut, and workbook assurance remains retrospective","replay":"assure replay <saved.json> --issuer <issuer> --definitions <path> [--table-as-of YYYY-MM-DD]","exclusions":"Cannot combine with --through or --synthetic; source failures refuse the whole combined command, while evaluated infeasibility and unavailable individual operands remain findings"}"#;
const NO_CLAIM: &str = "The document-table assessment retains its own checked sources, declared bases, rounding rules and digest. The workbook identity certificate does not cover this appendix. Its findings do not establish issuer truth, classify reserves, authenticate publication times or complete a real-source acceptance gate. A table evidence cut limits this appendix only; it is not an as-of cut on the workbook assurance report.";

pub(super) fn execute(
    root: &Path,
    issuer: &str,
    definitions: &Path,
    table_as_of: Option<&str>,
    count_format: AssuranceCountFormat,
) -> Envelope {
    let (mut assurance, assessment) =
        match prepare(root, issuer, definitions, table_as_of, count_format) {
            Ok(parts) => parts,
            Err(envelope) => return *envelope,
        };
    match attach(&mut assurance, issuer, table_as_of, &assessment) {
        Ok(()) => assurance,
        Err(refusal) => refused(refusal),
    }
}

/// Keep the baseline available for the independent workbook audit before binding the appendix.
pub(super) fn prepare(
    root: &Path,
    issuer: &str,
    definitions: &Path,
    table_as_of: Option<&str>,
    count_format: AssuranceCountFormat,
) -> Result<(Envelope, Envelope), Box<Envelope>> {
    if table_as_of.is_some_and(|cut| !is_date(cut)) {
        return Err(Box::new(refused(Refusal::new(
            RefusalCode::UndeclaredUnitBasisOrTz107,
            "--table-as-of needs a valid YYYY-MM-DD date and limits only declared document tables",
        ))));
    }
    let mut loaded = load_public_assurance(issuer, None, root)?;
    let assurance = render_loaded_public(&mut loaded, root, count_format);
    if assurance.status != "ok" {
        return Err(Box::new(assurance));
    }
    let assessment = tables::document_tables(root, &loaded.profile, definitions, table_as_of, None)
        .map_err(|r| Box::new(refused(r)))?;
    Ok((assurance, assessment))
}

fn refused(refusal: Refusal) -> Envelope {
    Envelope::refused("assure public", refusal, to_doctor())
}

pub(super) fn attach(
    assurance: &mut Envelope,
    issuer: &str,
    table_as_of: Option<&str>,
    assessment: &Envelope,
) -> Result<(), Refusal> {
    let invalid = || {
        Refusal::new(
            RefusalCode::FrozenRecordMutation507,
            "declared-table composition requires complete successful assurance and table assessments",
        )
    };
    let (Some(anchor), Some(certificate), Some(markdown), Some(table_markdown)) = (
        assurance.anchor_id.as_deref(),
        assurance.certificate.as_deref(),
        assurance.rendered_markdown.as_mut(),
        assessment.rendered_markdown.as_deref(),
    ) else {
        return Err(invalid());
    };
    if assurance.status != "ok"
        || assurance.refusal.is_some()
        || assessment.status != "ok"
        || assessment.refusal.is_some()
        || !assurance.payload_json.starts_with('{')
        || !assurance.payload_json.ends_with('}')
        || !assessment.payload_json.starts_with('{')
        || !assessment.payload_json.ends_with('}')
    {
        return Err(invalid());
    }
    // The full baseline hash also binds report-only sections outside the workbook state root.
    let baseline = sha256(assurance.payload_json.as_bytes()).to_hex();
    let body = format!(
        "{{\"schema\":{},\"issuer\":{},\"identity_anchor_id\":{},\"identity_certificate\":{},\"identity_certificate_covers_appendix\":false,\"assurance_payload_sha256\":{},\"table_as_of\":{},\"assessment\":{},\"no_claim\":{}}}",
        js(SCHEMA),
        js(issuer),
        js(anchor),
        js(certificate),
        js(&baseline),
        table_as_of.map_or_else(|| "null".into(), js),
        assessment.payload_json,
        js(NO_CLAIM),
    );
    let digest = sha256(format!("fmine.assurance-tables/1\n{body}").as_bytes()).to_hex();
    let appendix = format!("{{\"digest\":{},{}", js(&digest), &body[1..]);
    assurance.payload_json.pop();
    assurance.payload_json.push_str(",\"declared_tables\":");
    assurance.payload_json.push_str(&appendix);
    assurance.payload_json.push('}');
    markdown.push_str(&format!(
        "\n## Declared document tables\n\nAppendix digest: `{digest}`. {NO_CLAIM}\n\n"
    ));
    markdown.push_str(table_markdown);
    Ok(())
}
