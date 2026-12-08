//! Optional `<issuer>.enrich.toml` sidecar (`NB-2`, `bd-4w06`).
//! Keeps core `fmine.sources.v1` `[[source]]` intake fail-closed for blind pre-release binaries.
//! Determinism: Exact

use std::collections::{BTreeMap, BTreeSet};
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use fmine_core::hash::sha256;

use super::{Fields, SourcesError, SourcesRegistry, fail, is_lower_hex64};
use crate::toml_subset::{TomlValue, parse_subset};

pub const SOURCES_ENRICH_SCHEMA: &str = "fmine.sources.enrich.v1";
const MAX_ENRICH_BYTES: u64 = 4 * 1024 * 1024;
const ROW_KEYS: [&str; 3] = ["file", "sha256", "operating_ownership_pdf_sha256"];
const OP_KEY: &str = "operating_ownership_pdf_sha256";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourcesEnrichment {
    pub sha256: String,
    pub source_extensions: BTreeMap<String, BTreeMap<String, String>>,
    pub extension_tables: Vec<String>,
}

#[must_use]
pub fn enrichment_path(sources_path: &Path) -> PathBuf {
    let s = sources_path.file_stem().and_then(|s| s.to_str());
    sources_path.with_file_name(format!("{}.enrich.toml", s.unwrap_or("")))
}

fn check_key(k: &str, allowed: &[&str]) -> bool {
    allowed.contains(&k) || k.starts_with("ext_")
}

pub fn apply_sources_enrichment(reg: &mut SourcesRegistry, text: &str) -> Result<(), SourcesError> {
    let doc = parse_subset(text)?;
    for f in &doc.top {
        if !check_key(&f.key, &["schema", "issuer"]) {
            return fail(f.line, format!("unknown key {:?} in top level", f.key));
        }
    }
    let top = Fields {
        fields: &doc.top,
        line: 0,
        what: "enrichment".into(),
    };
    let ((schema, sl), (issuer, il)) = (top.string("schema")?, top.string("issuer")?);
    if schema != SOURCES_ENRICH_SCHEMA {
        return fail(
            sl,
            format!("schema {schema:?} != {SOURCES_ENRICH_SCHEMA:?}"),
        );
    }
    if issuer != reg.issuer {
        return fail(
            il,
            format!("issuer {issuer:?} does not match {:?}", reg.issuer),
        );
    }
    let (mut extension_tables, mut seen_t) = (Vec::new(), BTreeSet::new());
    for r in &doc.rows {
        if r.table == "source_enrichment" {
            continue;
        }
        if !r.table.starts_with("ext_") {
            return fail(r.line, format!("unknown enrichment table [[{}]]", r.table));
        }
        if seen_t.insert(r.table.clone()) {
            extension_tables.push(r.table.clone());
        }
    }
    let (mut seen_f, mut source_extensions) = (BTreeSet::new(), BTreeMap::new());
    for row in doc.rows_of("source_enrichment") {
        for k in &row.fields {
            if !check_key(&k.key, &ROW_KEYS) {
                return fail(k.line, format!("unknown key {:?} in enrichment row", k.key));
            }
        }
        let f = Fields::of_row(row);
        let ((file, fl), (digest, dl)) = (f.string("file")?, f.string("sha256")?);
        if !seen_f.insert(file.clone()) {
            return fail(fl, format!("duplicate enrichment for {file:?}"));
        }
        let Some(src) = reg.sources.iter_mut().find(|s| s.file == file) else {
            return fail(fl, format!("unregistered source {file:?}"));
        };
        if src.sha256 != digest {
            return fail(
                dl,
                format!("sha256 for {file:?} does not match core source"),
            );
        }
        if let Some(op) = f.optional_string(OP_KEY)? {
            let Some(fil) = src.filed_reconciliation.as_mut() else {
                return fail(row.line, format!("{OP_KEY} for {file:?} needs filing"));
            };
            if !is_lower_hex64(&op) || op == fil.pdf_sha256 {
                return fail(row.line, format!("{OP_KEY} must be distinct 64-char hex"));
            }
            if fil
                .operating_ownership_pdf_sha256
                .as_deref()
                .is_some_and(|c| c != op)
            {
                return fail(row.line, format!("{OP_KEY} conflicts with core source"));
            }
            if !reg
                .documents
                .iter()
                .any(|d| d.sha256 == op && d.kind == "results_release")
            {
                return fail(row.line, format!("{OP_KEY} needs results_release PDF"));
            }
            fil.operating_ownership_pdf_sha256 = Some(op);
        }
        let mut exts = BTreeMap::new();
        for k in row.fields.iter().filter(|k| k.key.starts_with("ext_")) {
            let v = match &k.value {
                TomlValue::Str(s) => s.clone(),
                TomlValue::Int(n) => n.to_string(),
            };
            exts.insert(k.key.clone(), v);
        }
        if !exts.is_empty() {
            source_extensions.insert(file, exts);
        }
    }
    let digest = sha256(text.as_bytes()).to_hex();
    reg.enrichment = Some(SourcesEnrichment {
        sha256: digest,
        source_extensions,
        extension_tables,
    });
    Ok(())
}

pub(super) fn load_optional_enrichment(
    path: &Path,
    reg: &mut SourcesRegistry,
) -> Result<(), SourcesError> {
    let sidecar = enrichment_path(path);
    let err = |line, msg| SourcesError {
        line,
        reason: format!("sidecar {}: {msg}", sidecar.display()),
    };
    match std::fs::symlink_metadata(&sidecar) {
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(err(0, e.to_string())),
        Ok(_) => {}
    }
    let meta = std::fs::metadata(&sidecar).map_err(|e| err(0, e.to_string()))?;
    if !meta.is_file() || meta.len() > MAX_ENRICH_BYTES {
        return Err(err(
            0,
            format!("must be regular file <= {MAX_ENRICH_BYTES} B"),
        ));
    }
    let text = std::fs::read_to_string(&sidecar).map_err(|e| err(0, e.to_string()))?;
    apply_sources_enrichment(reg, &text).map_err(|e| err(e.line, e.reason))
}
