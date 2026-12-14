//! DESIGN (BD-347): bind an issued assurance artifact to the typed run that produced it. Registries are
//! read once, then parsed from those same bytes. Workbook and PDF hashes come from the bytes actually
//! checked. The manifest includes optional-file absence and the selected scope; compiled rules and the
//! built-in synthetic profile are separately identified by the issuing binary's digest.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use fmine_claim::{Claim, ClaimId, Confidentiality};
use fmine_core::anchor::LedgerAnchor;
use fmine_core::{Digest32, Encoder, blake3_hash, sha256};
use fmine_evidence::{Refusal, RefusalCode};
use fmine_metrics::cutoff;
use fmine_metrics::cutoff::source::SourceReport;
use fmine_public::sources::{IssuerProfile, is_issuer_name, is_through_bound};
use fmine_public::{Lane, PublicAssuranceReport};
use fmine_registry::sources::{
    apply_sources_enrichment, parse_sources_registry, read_enrichment_bytes,
};

pub(super) mod supplements;

/// A generated report and its issuance bindings. The caller serializes `envelope` once and hashes exactly
/// the bytes it writes; this type does not accept a caller-supplied report or claim inventory.
#[derive(Debug)]
pub(super) struct Prepared {
    pub envelope: crate::Envelope,
    pub claim_ids: Vec<ClaimId>,
    pub input_manifest_root: Digest32,
    pub anchor: LedgerAnchor,
    pub lane: Lane,
    pub taint: Confidentiality,
}

type Inputs = BTreeMap<String, Option<Digest32>>;

/// One captured source population shared by the issued report and any explicitly selected appendices.
struct Snapshot {
    profile: Option<IssuerProfile>,
    report: PublicAssuranceReport,
    inputs: Inputs,
    cutoffs: Option<String>,
    source_cutoffs: Option<SourceReport>,
    replacement: Option<crate::reserve::Loaded>,
}

fn input(what: impl Into<String>) -> Refusal {
    Refusal::new(RefusalCode::InputMissingOrUnreadable506, what)
}

fn text<'a>(bytes: &'a [u8], name: &str) -> Result<&'a str, Refusal> {
    std::str::from_utf8(bytes).map_err(|e| input(format!("{name}: {e}")))
}

fn bind(inputs: &mut Inputs, name: String, digest: Option<Digest32>) -> Result<(), Refusal> {
    if inputs.get(&name).is_some_and(|prior| *prior != digest) {
        return Err(input(format!(
            "{name}: input changed between uses in one issuance"
        )));
    }
    inputs.insert(name, digest);
    Ok(())
}

/// `None` is recorded only for an optional file genuinely absent from the selected run.
fn read(
    root: &Path,
    name: &str,
    optional: bool,
    inputs: &mut Inputs,
) -> Result<Option<Vec<u8>>, Refusal> {
    match std::fs::read(root.join(name)) {
        Ok(bytes) => {
            bind(inputs, name.to_string(), Some(sha256(&bytes)))?;
            Ok(Some(bytes))
        }
        Err(e) if optional && e.kind() == std::io::ErrorKind::NotFound => {
            bind(inputs, name.to_string(), None)?;
            Ok(None)
        }
        Err(e) => Err(input(format!("{name}: {e}"))),
    }
}

fn add<T>(
    claim: &Claim<T>,
    ids: &mut BTreeSet<ClaimId>,
    taint: &mut Confidentiality,
) -> Result<(), Refusal> {
    claim.verify_export_clearance(&Confidentiality::public())?;
    if claim.stale {
        return Err(Refusal::new(
            RefusalCode::NotObservable202,
            format!(
                "issued assurance contains explicitly stale Claim {}",
                claim.claim_id
            ),
        ));
    }
    claim.check_id()?;
    *taint = taint.join(claim.confidentiality());
    ids.insert(claim.claim_id);
    ids.extend(claim.parents.iter().copied());
    Ok(())
}

/// All emitted Claim populations, including source references and optional model outputs. No epistemic
/// upgrade is performed: uncalibrated recovery models remain descriptive in the unchanged report.
fn claims(
    report: &PublicAssuranceReport,
    source_cutoffs: Option<&SourceReport>,
    replacement: Option<&crate::reserve::Loaded>,
) -> Result<(Vec<ClaimId>, Confidentiality), Refusal> {
    let (mut ids, mut taint) = (BTreeSet::new(), Confidentiality::public());
    let cells = report
        .public_claims
        .cells
        .values()
        .chain(report.mine_stats_claims.claims.iter())
        .chain(report.waterfall.pairs.iter().flat_map(|p| &p.inputs))
        .chain(
            [&report.aisc_vintages, &report.mine_stats_vintages]
                .into_iter()
                .flat_map(|v| &v.items)
                .flat_map(|i| i.first.iter().chain(&i.previous).chain(&i.current)),
        );
    for cell in cells {
        add(&cell.claim, &mut ids, &mut taint)?;
    }
    for claim in crate::assure_report::consolidation_claims(report) {
        add(&claim, &mut ids, &mut taint)?;
    }
    if let Some(r) = &report.recovery {
        add(&r.ownership, &mut ids, &mut taint)?;
        add(&r.fit, &mut ids, &mut taint)?;
        for row in &r.training {
            add(&row.head, &mut ids, &mut taint)?;
            add(&row.recovery, &mut ids, &mut taint)?;
        }
        for q in &r.quarters {
            for cell in &q.inputs {
                add(&cell.claim, &mut ids, &mut taint)?;
            }
            if let Some(row) = &q.operating {
                for claim in [&row.head, &row.recovery, &row.processed, &row.produced] {
                    add(claim, &mut ids, &mut taint)?;
                }
            }
            if let Ok(p) = &q.outcome {
                add(&p.constant_tails, &mut ids, &mut taint)?;
                add(&p.grade_dependent_tails, &mut ids, &mut taint)?;
            }
        }
    }
    for row in source_cutoffs.into_iter().flat_map(|r| &r.rows) {
        if let Ok(claims) = row.claims() {
            for claim in &claims.inputs {
                add(claim, &mut ids, &mut taint)?;
            }
            add(&claims.derived, &mut ids, &mut taint)?;
        }
    }
    for series in replacement.into_iter().flat_map(|r| &r.claims) {
        for claim in series.inputs() {
            add(claim, &mut ids, &mut taint)?;
        }
        add(series.derived(), &mut ids, &mut taint)?;
    }
    Ok((ids.into_iter().collect(), taint))
}

fn finish(
    mut report: PublicAssuranceReport,
    inputs: Inputs,
    cutoffs: Option<&str>,
    source_cutoffs: Option<&SourceReport>,
    replacement: Option<&crate::reserve::Loaded>,
) -> Result<Prepared, Refusal> {
    let (claim_ids, taint) = claims(&report, source_cutoffs, replacement)?;
    let envelope = crate::report_envelope(&mut report, cutoffs, source_cutoffs, replacement);
    if let Some(refusal) = &envelope.refusal {
        return Err(refusal.clone());
    }
    let mut manifest = Encoder::new_frame(*b"RINP", 1);
    manifest.put_str(report.lane.as_str());
    manifest.put_str(&report.issuer);
    manifest.put_str(report.through.as_deref().unwrap_or(""));
    manifest.put_u64(inputs.len() as u64);
    for (path, digest) in inputs {
        manifest.put_str(&path);
        manifest.put_u8(u8::from(digest.is_some()));
        if let Some(digest) = digest {
            manifest.put_fixed(&digest.0);
        }
    }
    Ok(Prepared {
        envelope,
        claim_ids,
        input_manifest_root: blake3_hash(&manifest.finish()),
        anchor: report.ledger_anchor,
        lane: report.lane,
        taint,
    })
}

/// Generates the same assurance envelope from one captured set of registry bytes. `None` selects only the
/// built-in synthetic lane; a registered issuer named `synthetic` retains that lane too.
pub(super) fn prepare(
    root: &Path,
    issuer: Option<&str>,
    through: Option<&str>,
) -> Result<Prepared, Refusal> {
    let Snapshot {
        profile: _profile,
        report,
        inputs,
        cutoffs,
        source_cutoffs,
        replacement,
    } = snapshot(root, issuer, through)?;
    finish(
        report,
        inputs,
        cutoffs.as_deref(),
        source_cutoffs.as_ref(),
        replacement.as_ref(),
    )
}

fn snapshot(root: &Path, issuer: Option<&str>, through: Option<&str>) -> Result<Snapshot, Refusal> {
    if through.is_some_and(|q| !is_through_bound(q)) || issuer.is_none() && through.is_some() {
        return Err(Refusal::new(
            RefusalCode::UndeclaredUnitBasisOrTz107,
            "issuance requires a valid issuer-scoped through quarter",
        ));
    }
    let mut inputs = Inputs::new();
    let Some(issuer) = issuer else {
        let report = fmine_public::run_synthetic_assurance(&[])?;
        for s in &report.sources {
            bind(
                &mut inputs,
                format!("synthetic/{}", s.file_name),
                Some(Digest32(s.workbook.sha256)),
            )?;
        }
        return Ok(Snapshot {
            profile: None,
            report,
            inputs,
            cutoffs: None,
            source_cutoffs: None,
            replacement: None,
        });
    };
    if !is_issuer_name(issuer) {
        return Err(input("invalid issuer registry name"));
    }
    let name = format!("registries/sources/{issuer}.toml");
    let bytes = read(root, &name, false, &mut inputs)?
        .ok_or_else(|| input(format!("{name}: missing registry")))?;
    let mut registry =
        parse_sources_registry(text(&bytes, &name)?).map_err(|e| input(format!("{name}: {e}")))?;
    if registry.issuer != issuer {
        return Err(input(format!(
            "{name}: issuer does not match registry name"
        )));
    }
    let enrich_name = format!("registries/sources/{issuer}.enrich.toml");
    let enrich_bytes =
        read_enrichment_bytes(&root.join(&enrich_name)).map_err(|e| input(e.to_string()))?;
    bind(
        &mut inputs,
        enrich_name.clone(),
        enrich_bytes.as_deref().map(sha256),
    )?;
    if let Some(enrich_bytes) = enrich_bytes {
        apply_sources_enrichment(&mut registry, text(&enrich_bytes, &enrich_name)?)
            .map_err(|e| input(format!("{enrich_name}: {e}")))?;
    }
    let mut profile = IssuerProfile::from_registry(registry).map_err(input)?;
    if let Some(bound) = through {
        profile = profile.through(bound)?;
    }
    let cutoffs = read(root, cutoff::CUTOFFS_REGISTRY, true, &mut inputs)?
        .map(|bytes| cutoff::section(&bytes).map_err(|e| input(e.to_string())))
        .transpose()?
        .filter(|s| s.issuer == issuer);
    let fmine_public::AssuranceSnapshot { report, pdf_inputs } =
        fmine_public::run_public_assurance_snapshot(&profile, root)?;
    for s in &report.sources {
        bind(
            &mut inputs,
            format!("{}/{}", profile.corpus_dir, s.file_name),
            Some(Digest32(s.workbook.sha256)),
        )?;
    }
    for (name, digest) in pdf_inputs {
        bind(&mut inputs, name, digest)?;
    }
    let appendix = crate::tables::assurance_cutoffs(root, &profile, &report)?;
    if let Some(a) = &appendix {
        bind(&mut inputs, a.registry.clone(), Some(a.sha256))?;
    }
    let replacement = crate::reserve::in_assurance(root, &profile, &report)?;
    if let Some(r) = &replacement {
        bind(
            &mut inputs,
            crate::reserve::BARRICK_BINDINGS.into(),
            Some(r.bindings_sha256),
        )?;
        bind(
            &mut inputs,
            crate::reserve::METRICS_PATH.into(),
            Some(r.rules_sha256),
        )?;
    }
    Ok(Snapshot {
        profile: Some(profile),
        report,
        inputs,
        cutoffs: cutoffs.map(|section| section.json),
        source_cutoffs: appendix.map(|a| a.report),
        replacement,
    })
}

#[cfg(test)]
fn pdf_workspace(rows: &[(&str, &str, &str)]) -> (std::path::PathBuf, String) {
    let root = tests::workspace();
    let path = root.join("registries/sources/synthetic.toml");
    let mut sources = std::fs::read_to_string(&path).expect("registry");
    let mut entries = "schema = \"fmine.transcriptions.v1\"\nissuer = \"synthetic\"\n".to_string();
    for name in ["one.pdf", "two.pdf"] {
        let bytes = format!("Invented document {name}");
        let digest = sha256(bytes.as_bytes()).to_hex();
        std::fs::write(root.join("corpus").join(name), &bytes).expect("document");
        sources.push_str(&format!("\n[[document]]\nfile = \"{name}\"\nkind = \"mda\"\nurl = \"https://example.invalid/{name}\"\nurl_basis = \"W1 table\"\npublished_at = \"2030-01-01\"\npublished_at_basis = \"FACT: invented fixture date\"\npages = 1\nbytes = {}\nsha256 = \"{digest}\"\n", bytes.len()));
        for &(_, quantity, token) in rows.iter().filter(|row| row.0 == name) {
            for reader in ["reader-a", "reader-b"] {
                entries.push_str(&format!("\n[[entry]]\ndoc = \"{name}\"\ndoc_sha256 = \"{digest}\"\npage = 1\ntable = \"Invented\"\nrow = \"{quantity}\"\ncol = \"amount\"\ntoken = \"{token}\"\nquantity = \"{quantity}\"\nunit = \"usd_m\"\nbasis = \"100%\"\nperiod = \"2030FY\"\nreader = \"{reader}\"\n"));
            }
        }
    }
    std::fs::write(&path, sources).expect("document registry");
    std::fs::create_dir_all(root.join("registries/transcriptions")).expect("transcription dir");
    (root, entries)
}

#[test]
fn issued_pdf_identities_match_preview_and_bind_every_declared_document() {
    let (root, entries) = pdf_workspace(&[
        ("one.pdf", "synthetic_total", "10"),
        ("one.pdf", "first", "4"),
        ("one.pdf", "second", "6"),
    ]);
    let definitions = root.join("registries/pdf_tables/synthetic.toml");
    std::fs::create_dir_all(definitions.parent().unwrap()).unwrap();
    let readings = root.join("registries/transcriptions/synthetic.toml");
    let recipe = r#"schema = "fmine.table-identities.v1"
issuer = "synthetic"
[[identity]]
id = "total"
doc = "one.pdf"
family = "total"
kind = "sum"
total = "synthetic_total"
total_period = "2030FY"
unit = "usd_m"
basis = "100%"
construction = "rounded_once"
convention = "closed"
[[term]]
identity = "total"
quantity = "first"
period = "2030FY"
sign = 1
role = "member"
[[term]]
identity = "total"
quantity = "second"
period = "2030FY"
sign = 1
role = "member"
"#;
    let issue = || prepare(&root, Some("synthetic"), None);
    let bounded = || prepare(&root, Some("synthetic"), Some("2030Q1")).unwrap();
    let historical = bounded();
    std::fs::write(&definitions, recipe).unwrap();
    assert_eq!(issue().unwrap_err().code, "FMINE-REF-506");

    std::fs::write(&readings, entries).unwrap();
    let profile = fmine_public::load_issuer_profile(&root, "synthetic").unwrap();
    let mut preview = fmine_public::run_public_assurance(&profile, &root).unwrap();
    assert_eq!(
        preview.pdf_tables.as_ref().unwrap().ledger().counts(),
        [1, 0, 0, 0, 0]
    );
    let issued = issue().unwrap();
    assert_eq!(issued.anchor, preview.ledger_anchor);
    assert_eq!(
        issued.envelope,
        crate::report_envelope(&mut preview, None, None, None)
    );
    assert!(fmine_public::citation::uncited(&issued.envelope.to_json()).is_empty());
    let changed = recipe.replace("one.pdf", "two.pdf");
    std::fs::write(&definitions, &changed).unwrap();
    let revised = issue().unwrap();
    assert_ne!(revised.anchor, issued.anchor);
    assert_ne!(revised.input_manifest_root, issued.input_manifest_root);
    let snapshot = snapshot(&root, Some("synthetic"), None).unwrap();
    assert_eq!(
        snapshot
            .report
            .pdf_tables
            .as_ref()
            .unwrap()
            .ledger()
            .counts(),
        [0, 0, 0, 0, 1]
    );
    assert_eq!(
        snapshot.inputs["registries/pdf_tables/synthetic.toml"],
        Some(sha256(changed.as_bytes()))
    );
    assert_eq!(
        snapshot.inputs["corpus/two.pdf"],
        Some(sha256(b"Invented document two.pdf"))
    );
    std::fs::write(root.join("corpus/two.pdf"), b"altered").unwrap();
    assert_eq!(issue().unwrap_err().code, "FMINE-REF-505");
    std::fs::write(&definitions, "invalid").unwrap();
    assert_eq!(issue().unwrap_err().code, "FMINE-REF-202");
    let rerun = bounded();
    assert_eq!(rerun.input_manifest_root, historical.input_manifest_root);
    assert_eq!(rerun.envelope, historical.envelope);
}

#[cfg(test)]
#[path = "../../xtask/testdata/reliance_binding_controls.rs"]
mod tests;
