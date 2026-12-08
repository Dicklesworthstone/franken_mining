//! DESIGN (BD-347): issue the complete selected assurance, including source-bound table and HTML appendices.
//! The RINP v2 root binds the captured input root and explicit appendix selections; workbook authority is unchanged.

use std::path::PathBuf;

use fmine_public::html::{HtmlClaimsReport, HtmlWorkbookComparisons};
use fmine_registry::metrics::MetricRegistry;
use fmine_registry::sources::is_date;
use fmine_registry::table_identities::parse_table_identities;
use fmine_registry::transcriptions::parse_transcriptions_all_periods;

use super::*;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Selection {
    pub table_definitions: Option<PathBuf>,
    pub table_as_of: Option<String>,
    pub html_definitions: Option<PathBuf>,
    pub html_as_of: Option<String>,
}

impl Selection {
    pub(crate) fn selected(&self) -> bool {
        self.table_definitions.is_some() || self.html_definitions.is_some()
    }

    pub(crate) fn validate(
        &self,
        issuer: Option<&str>,
        through: Option<&str>,
    ) -> Result<(), String> {
        for (path, cut, flag) in [
            (&self.table_definitions, &self.table_as_of, "--table-as-of"),
            (&self.html_definitions, &self.html_as_of, "--html-as-of"),
        ] {
            if path
                .as_ref()
                .is_some_and(|path| path.as_os_str().is_empty())
            {
                return Err("appendix definitions need a nonempty path".into());
            }
            if cut.is_some() && path.is_none() {
                return Err(format!("{flag} requires its appendix definitions"));
            }
            if cut.as_deref().is_some_and(|cut| !is_date(cut)) {
                return Err(format!("{flag} must be a valid YYYY-MM-DD date"));
            }
        }
        if self.selected() && (issuer.is_none() || through.is_some()) {
            return Err("assurance appendices require --issuer and cannot combine with --synthetic or --through".into());
        }
        if self.html_definitions.is_some() && issuer == Some("synthetic") {
            return Err("HTML assurance requires a registered issuer other than synthetic".into());
        }
        Ok(())
    }
}

fn digest(value: &str) -> Result<Digest32, Refusal> {
    fmine_calib::record::parse_hex32(value)
        .map(Digest32)
        .ok_or_else(|| input("assurance input has an invalid SHA-256 digest"))
}

fn capture_path(
    root: &Path,
    path: &Path,
    inputs: &mut Inputs,
) -> Result<(String, Vec<u8>), Refusal> {
    let root = root
        .canonicalize()
        .map_err(|error| input(error.to_string()))?;
    let path = root
        .join(path)
        .canonicalize()
        .map_err(|error| input(error.to_string()))?;
    let name = path
        .strip_prefix(&root)
        .unwrap_or(&path)
        .to_string_lossy()
        .into_owned();
    let bytes =
        read(&root, &name, false, inputs)?.ok_or_else(|| input("missing appendix definitions"))?;
    Ok((name, bytes))
}

fn table_assessment(
    root: &Path,
    profile: &IssuerProfile,
    path: &Path,
    as_of: Option<&str>,
    inputs: &mut Inputs,
) -> Result<(String, crate::tables::CapturedAssessment), Refusal> {
    let (name, bytes) = capture_path(root, path, inputs)?;
    let source = text(&bytes, &name)?;
    let definitions = parse_table_identities(source, &profile.issuer, &profile.documents)
        .map_err(|error| input(error.to_string()))?;
    let transcription_name = format!("registries/transcriptions/{}.toml", profile.issuer);
    let transcription_bytes = read(root, &transcription_name, false, inputs)?
        .ok_or_else(|| input("declared tables require a transcription registry"))?;
    let transcriptions = parse_transcriptions_all_periods(
        text(&transcription_bytes, &transcription_name)?,
        &profile.issuer,
        &profile.documents,
    )
    .map_err(|error| input(error.to_string()))?;
    let metrics = if definitions
        .identities
        .iter()
        .any(|definition| definition.replacement.is_some())
    {
        let name = "registries/metrics.toml";
        let bytes = read(root, name, false, inputs)?
            .ok_or_else(|| input("reserve replacement requires metrics"))?;
        MetricRegistry::parse(text(&bytes, name)?).map_err(|error| input(error.to_string()))?
    } else {
        MetricRegistry::default()
    };
    let captured = crate::tables::CapturedInputs {
        transcriptions,
        metrics,
    };
    let assessment = crate::tables::evaluate_captured(
        root,
        profile,
        Path::new(&name),
        source,
        as_of,
        None,
        Some(&captured),
    )?;
    // The evaluator checked every declared document, including a document with no entered readings.
    let quantities = definitions.quantities_by_document_period();
    for document in &profile.documents {
        if quantities.keys().any(|(name, _)| name == &document.file) {
            bind(
                inputs,
                format!("{}/{}", document.dir, document.file),
                Some(digest(&document.sha256)?),
            )?;
        }
    }
    Ok((name, assessment))
}

fn bind_html(report: &HtmlClaimsReport, inputs: &mut Inputs) -> Result<(), Refusal> {
    bind(
        inputs,
        format!("registries/sources/{}.toml", report.issuer),
        Some(digest(&report.registry_sha256)?),
    )?;
    bind(
        inputs,
        report.definitions_path.clone(),
        Some(digest(&report.definitions_sha256)?),
    )?;
    for source in &report.sources {
        bind(
            inputs,
            format!("{}/{}", source.dir, source.file),
            Some(digest(&source.sha256)?),
        )?;
    }
    // Excluded future HTML files were not read. Their metadata is bound by the captured source registry.
    Ok(())
}

fn include_html_claims(
    prepared: &mut Prepared,
    report: &HtmlClaimsReport,
    comparisons: &HtmlWorkbookComparisons,
) -> Result<(), Refusal> {
    let mut ids: BTreeSet<_> = prepared.claim_ids.iter().copied().collect();
    for row in &report.claims {
        add(&row.cell.claim, &mut ids, &mut prepared.taint)?;
    }
    for row in comparisons.rows() {
        for cell in row.workbooks.iter().chain(row.denominator_claim.iter()) {
            add(&cell.claim, &mut ids, &mut prepared.taint)?;
        }
    }
    prepared.claim_ids = ids.into_iter().collect();
    Ok(())
}

pub(crate) fn prepare(
    root: &Path,
    issuer: Option<&str>,
    through: Option<&str>,
    selection: &Selection,
) -> Result<Prepared, Refusal> {
    selection
        .validate(issuer, through)
        .map_err(|detail| Refusal::new(RefusalCode::UndeclaredUnitBasisOrTz107, detail))?;
    if !selection.selected() {
        return super::prepare(root, issuer, through);
    }
    let Snapshot {
        profile,
        report,
        mut inputs,
        cutoffs,
        source_cutoffs,
        replacement,
    } = snapshot(root, issuer, through)?;
    let profile = profile.ok_or_else(|| input("appendices require a registered issuer profile"))?;
    let tables = selection
        .table_definitions
        .as_deref()
        .map(|path| {
            table_assessment(
                root,
                &profile,
                path,
                selection.table_as_of.as_deref(),
                &mut inputs,
            )
        })
        .transpose()?;
    let html = selection
        .html_definitions
        .as_deref()
        .map(|path| {
            let html = fmine_public::html::run(
                root,
                &profile.issuer,
                path,
                selection.html_as_of.as_deref(),
            )?;
            bind_html(&html, &mut inputs)?;
            let comparisons = fmine_public::html::compare_workbooks(
                &profile,
                &report.sources,
                &report.mine_stats,
                &report.mine_stats_claims.claims,
                &html,
            )?;
            Ok::<_, Refusal>((html, comparisons))
        })
        .transpose()?;
    let mut prepared = finish(
        report,
        inputs,
        cutoffs.as_deref(),
        source_cutoffs.as_ref(),
        replacement.as_ref(),
    )?;
    let mut manifest = Encoder::new_frame(*b"RINP", 2);
    manifest.put_fixed(&prepared.input_manifest_root.0);
    manifest.put_str(tables.as_ref().map_or("", |(path, _)| path.as_str()));
    manifest.put_str(selection.table_as_of.as_deref().unwrap_or(""));
    manifest.put_str(
        html.as_ref()
            .map_or("", |(report, _)| report.definitions_path.as_str()),
    );
    manifest.put_str(selection.html_as_of.as_deref().unwrap_or(""));
    prepared.input_manifest_root = blake3_hash(&manifest.finish());
    if let Some((_, assessment)) = tables {
        let mut ids: BTreeSet<_> = prepared.claim_ids.iter().copied().collect();
        for claims in &assessment.cutoff_claims {
            for claim in &claims.inputs {
                add(claim, &mut ids, &mut prepared.taint)?;
            }
            add(&claims.derived, &mut ids, &mut prepared.taint)?;
        }
        prepared.claim_ids = ids.into_iter().collect();
        crate::assure_tables::attach(
            &mut prepared.envelope,
            &profile.issuer,
            selection.table_as_of.as_deref(),
            &assessment.envelope,
        )?;
    }
    if let Some((report, comparisons)) = html {
        include_html_claims(&mut prepared, &report, &comparisons)?;
        crate::assure_html::attach(&mut prepared.envelope, &report, &comparisons)?;
    }
    Ok(prepared)
}
