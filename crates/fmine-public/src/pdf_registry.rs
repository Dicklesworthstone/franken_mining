//! Registered PDF identity population for the public assurance run (BD-331.S7).
//! Determinism: Exact composition over verified source bytes and the declared table assessment.
//!
//! DESIGN: a workspace opts in with `registries/pdf_tables/<issuer>.toml`. Its definitions and
//! transcription snapshot become inputs to the assurance root; missing declared evidence never
//! silently removes an identity. Workbook-only historical roots remain unchanged when absent.

use std::collections::{BTreeMap, BTreeSet};
use std::io::Read;
use std::path::Path;

use fmine_core::codec::Encoder;
use fmine_core::hash::{Digest32, blake3_hash, sha256};
use fmine_evidence::{Refusal, RefusalCode};
use fmine_registry::metrics::MetricRegistry;
use fmine_registry::table_identities::parse_table_identities;
use fmine_registry::transcriptions::{agree_all_periods, parse_transcriptions_all_periods};

use crate::pdf_tables::PdfTables;
use crate::sources::{IssuerProfile, transcriptions_path};
use crate::transcribe::{TranscriptionReport, check_docs};
use crate::{PublicAssuranceReport, js};

pub const SCHEMA: &str = "fmine.registered-pdf-ledger.v1";
const MAX_REGISTRY_BYTES: u64 = 16 * 1024 * 1024;

/// One verified and root-bound PDF population, kept separate from the workbook cell census.
#[derive(Debug, Clone)]
pub struct RegisteredPdfTables {
    registry: String,
    definitions_sha256: Digest32,
    transcriptions_sha256: Digest32,
    workbook_state_root: Digest32,
    ledger: PdfTables,
    pending_readings: Vec<(String, String)>,
}

impl RegisteredPdfTables {
    #[must_use]
    pub fn ledger(&self) -> &PdfTables {
        &self.ledger
    }

    /// The original workbook-only state root is retained for historical comparison.
    #[must_use]
    pub const fn workbook_state_root(&self) -> Digest32 {
        self.workbook_state_root
    }

    fn body(&self) -> String {
        let pending = self
            .pending_readings
            .iter()
            .map(|(locator, reader)| {
                format!("{{\"locator\":{},\"reader\":{}}}", js(locator), js(reader))
            })
            .collect::<Vec<_>>()
            .join(",");
        format!(
            "\"schema\":{},\"registry\":{},\"definitions_sha256\":{},\"transcriptions_sha256\":{},\"workbook_state_root\":{},\"ledger\":{},\"pending_readings\":[{pending}]",
            js(SCHEMA),
            js(&self.registry),
            js(&self.definitions_sha256.to_hex()),
            js(&self.transcriptions_sha256.to_hex()),
            js(&self.workbook_state_root.to_hex()),
            self.ledger.to_json(),
        )
    }

    #[must_use]
    pub fn digest(&self) -> Digest32 {
        sha256(format!("fmine.registered-pdf-ledger/1\n{}", self.body()).as_bytes())
    }

    /// Domain-separated extension of the existing workbook root, without changing its encoding.
    #[must_use]
    pub fn state_root(&self) -> Digest32 {
        let mut encoded = Encoder::new_frame(*b"MPDF", 1);
        encoded.put_fixed(&self.workbook_state_root.0);
        encoded.put_fixed(&self.digest().0);
        blake3_hash(&encoded.finish())
    }

    #[must_use]
    pub fn to_json(&self) -> String {
        format!(
            "{{\"digest\":{},{}}}",
            js(&self.digest().to_hex()),
            self.body()
        )
    }

    #[must_use]
    pub fn to_markdown(&self) -> String {
        format!(
            "\n## Registered PDF identity population\n\nThe assurance state root binds this separate PDF population and its input snapshots. Workbook extraction counts exclude these identities.\n\nDefinitions SHA-256: `{}`. Transcriptions SHA-256: `{}`. Workbook-only root: `{}`. PDF population digest: `{}`.\n\n{}",
            self.definitions_sha256.to_hex(),
            self.transcriptions_sha256.to_hex(),
            self.workbook_state_root.to_hex(),
            self.digest().to_hex(),
            self.ledger.to_markdown(),
        )
    }
}

fn read_registry(path: &Path) -> Result<String, Refusal> {
    let fail = |why: String| {
        Refusal::new(
            RefusalCode::InputMissingOrUnreadable506,
            format!("PDF assurance registry {}: {why}", path.display()),
        )
    };
    let file = std::fs::File::open(path).map_err(|e| fail(e.to_string()))?;
    let metadata = file.metadata().map_err(|e| fail(e.to_string()))?;
    if !metadata.is_file() || metadata.len() > MAX_REGISTRY_BYTES {
        return Err(fail(
            "expected a regular file within the registry size limit".into(),
        ));
    }
    let mut text = String::new();
    file.take(MAX_REGISTRY_BYTES + 1)
        .read_to_string(&mut text)
        .map_err(|e| fail(e.to_string()))?;
    if text.len() as u64 > MAX_REGISTRY_BYTES {
        return Err(fail("registry exceeded the read limit".into()));
    }
    Ok(text)
}

/// Adds the explicitly registered PDF population after the workbook/transcription snapshot is checked.
pub(crate) fn attach(
    profile: &IssuerProfile,
    root: &Path,
    report: &mut PublicAssuranceReport,
) -> Result<(), Refusal> {
    if profile.through.is_some() {
        return Ok(());
    }
    let registry = format!("registries/pdf_tables/{}.toml", profile.issuer);
    let path = root.join(&registry);
    if std::fs::symlink_metadata(&path).is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound) {
        return Ok(());
    }
    let source = read_registry(&path)?;
    let invalid = |detail: String| {
        Refusal::new(
            RefusalCode::NotObservable202,
            format!("{registry}: {detail}"),
        )
    };
    let definitions = parse_table_identities(&source, &profile.issuer, &profile.documents)
        .map_err(|e| invalid(e.to_string()))?;
    if !definitions.cutoffs.is_empty() {
        return Err(invalid(
            "cutoffs belong in the separate cutoff definitions registry".into(),
        ));
    }
    let scope = definitions.quantities_by_document_period();
    let names: BTreeSet<_> = scope.keys().map(|(doc, _)| doc.as_str()).collect();
    let documents: Vec<_> = profile
        .documents
        .iter()
        .filter(|d| names.contains(d.file.as_str()))
        .cloned()
        .collect();
    check_docs(&documents.iter().collect::<Vec<_>>(), root)?;

    // Capture pending tokens too: changing an unaccepted reading changes this input digest. Recheck
    // accepted agreement and pending membership against the snapshot used by the rest of assurance.
    // Pending token edits do not change Agreement; the final registry bytes still bind those inputs.
    let transcription_source = read_registry(&transcriptions_path(root, &profile.issuer))?;
    let mut transcriptions = parse_transcriptions_all_periods(
        &transcription_source,
        &profile.issuer,
        &profile.documents,
    )
    .map_err(|e| invalid(e.to_string()))?;
    let all_agreement = agree_all_periods(&transcriptions);
    let Some(TranscriptionReport { agreement, .. }) = report.transcriptions.as_ref() else {
        return Err(Refusal::new(
            RefusalCode::InputMissingOrUnreadable506,
            format!("{registry}: no checked transcription snapshot is available"),
        ));
    };
    if &all_agreement != agreement {
        return Err(Refusal::new(
            RefusalCode::FrozenRecordMutation507,
            format!("{registry}: transcription registry changed during assurance"),
        ));
    }
    let locators: BTreeSet<_> = transcriptions
        .entries
        .iter()
        .filter(|entry| {
            scope
                .get(&(entry.locator.doc.clone(), entry.period.clone()))
                .is_some_and(|keys| keys.contains(&entry.quantity))
        })
        .map(|entry| entry.locator.clone())
        .collect();
    transcriptions
        .entries
        .retain(|entry| locators.contains(&entry.locator));
    let selected = agree_all_periods(&transcriptions);
    if !selected.is_consistent() {
        return Err(invalid("selected document readers disagree".into()));
    }
    // A pending comparative year is not a competing current-period reading. Retain its identity
    // as state (v), while still rejecting a second location for an already accepted exact key.
    let accepted: BTreeMap<_, _> = selected
        .accepted
        .iter()
        .map(|row| ((&row.locator.doc, &row.quantity, &row.period), &row.locator))
        .collect();
    let pending: BTreeSet<_> = selected.single_reader.iter().map(|(at, _)| at).collect();
    let clashes: Vec<_> = transcriptions
        .entries
        .iter()
        .filter(|row| pending.contains(&row.locator))
        .filter_map(|row| {
            accepted
                .get(&(&row.locator.doc, &row.quantity, &row.period))
                .map(|agreed| format!("{agreed}: competing pending reading at {}", row.locator))
        })
        .collect();
    if !clashes.is_empty() {
        return Err(invalid(clashes.join("; ")));
    }
    let metrics = if definitions
        .identities
        .iter()
        .any(|d| d.replacement.is_some())
    {
        MetricRegistry::load_from_root(root).map_err(|e| {
            Refusal::new(
                RefusalCode::InputMissingOrUnreadable506,
                format!("{registry}: reserve replacement metric definitions: {e}"),
            )
        })?
    } else {
        MetricRegistry::default()
    };
    let pdf = RegisteredPdfTables {
        registry,
        definitions_sha256: sha256(source.as_bytes()),
        transcriptions_sha256: sha256(transcription_source.as_bytes()),
        workbook_state_root: report.ledger_anchor.state_root,
        ledger: PdfTables::assess(&definitions, &selected.accepted, &documents, &metrics),
        pending_readings: selected
            .single_reader
            .iter()
            .map(|(at, reader)| (at.to_string(), reader.clone()))
            .collect(),
    };
    report.ledger_anchor.state_root = pdf.state_root();
    report.pdf_tables = Some(pdf);
    Ok(())
}
