//! Optional `<issuer>.enrich.toml` sidecar (`NB-2`, `bd-4w06`).
//! Keeps core `fmine.sources.v1` `[[source]]` intake fail-closed for blind pre-release binaries.
//! Determinism: Exact

use std::collections::{BTreeMap, BTreeSet};
use std::fs::{File, metadata, symlink_metadata};
use std::io::{ErrorKind, Read as _};
use std::path::{Path, PathBuf};

use fmine_core::hash::sha256;

use super::{Fields, SourcesError, SourcesRegistry, fail, is_lower_hex64};
use crate::toml_subset::{TomlField, TomlValue, parse_subset};

pub const SOURCES_ENRICH_SCHEMA: &str = "fmine.sources.enrich.v1";
const MAX_ENRICH_BYTES: u64 = 4 * 1024 * 1024;
const ROW_KEYS: [&str; 3] = ["file", "sha256", "operating_ownership_pdf_sha256"];
const OP_KEY: &str = "operating_ownership_pdf_sha256";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourcesEnrichment {
    pub sha256: String,
    pub top_extensions: BTreeMap<String, String>,
    pub source_extensions: BTreeMap<String, BTreeMap<String, String>>,
    pub extension_tables: Vec<String>,
}

#[must_use]
pub fn enrichment_path(sources_path: &Path) -> PathBuf {
    let mut name = sources_path.file_stem().unwrap_or_default().to_os_string();
    name.push(".enrich.toml");
    sources_path.with_file_name(name)
}

fn is_ext(s: &str) -> bool {
    s.starts_with("ext_") && s.len() > 4
}

fn collect_exts(fields: &[TomlField]) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    for k in fields.iter().filter(|k| is_ext(&k.key)) {
        let v = match &k.value {
            TomlValue::Str(s) => s.clone(),
            TomlValue::Int(n) => n.to_string(),
        };
        out.insert(k.key.clone(), v);
    }
    out
}

fn check_fields(fields: &[TomlField], allowed: &[&str], where_: &str) -> Result<(), SourcesError> {
    for f in fields {
        if !allowed.contains(&f.key.as_str()) && !is_ext(&f.key) {
            return fail(f.line, format!("unknown key {:?} in {where_}", f.key));
        }
    }
    Ok(())
}

pub fn apply_sources_enrichment(reg: &mut SourcesRegistry, text: &str) -> Result<(), SourcesError> {
    if reg.enrichment.is_some() {
        return fail(0, "enrichment already applied");
    }
    let doc = parse_subset(text)?;
    check_fields(&doc.top, &["schema", "issuer"], "top level")?;
    let top = Fields {
        fields: &doc.top,
        line: 0,
        what: "enrichment".into(),
    };
    let ((schema, sl), (issuer, il)) = (top.string("schema")?, top.string("issuer")?);
    if schema != SOURCES_ENRICH_SCHEMA {
        return fail(sl, format!("unexpected schema {schema:?}"));
    }
    if issuer != reg.issuer {
        return fail(il, format!("issuer {issuer:?} does not match"));
    }
    let (mut extension_tables, mut seen_t) = (Vec::new(), BTreeSet::new());
    for r in &doc.rows {
        if r.table == "source_enrichment" {
            continue;
        }
        if !is_ext(&r.table) {
            return fail(r.line, format!("unknown enrichment table [[{}]]", r.table));
        }
        if seen_t.insert(r.table.clone()) {
            extension_tables.push(r.table.clone());
        }
    }
    let (mut seen_f, mut source_extensions, mut ops) =
        (BTreeSet::new(), BTreeMap::new(), Vec::new());
    for row in doc.rows_of("source_enrichment") {
        check_fields(&row.fields, &ROW_KEYS, "enrichment row")?;
        let f = Fields::of_row(row);
        let ((file, fl), (digest, dl)) = (f.string("file")?, f.string("sha256")?);
        if !seen_f.insert(file.clone()) {
            return fail(fl, format!("duplicate enrichment for {file:?}"));
        }
        let Some(idx) = reg.sources.iter().position(|s| s.file == file) else {
            return fail(fl, format!("unregistered source {file:?}"));
        };
        let src = &reg.sources[idx];
        if src.sha256 != digest {
            return fail(dl, "sha256 does not match core source");
        }
        if let Some(op) = f.optional_string(OP_KEY)? {
            let ln = row.get(OP_KEY).map_or(row.line, |k| k.line);
            let Some(fil) = src.filed_reconciliation.as_ref() else {
                return fail(ln, format!("{OP_KEY} for {file:?} needs filing"));
            };
            if !is_lower_hex64(&op) || op == fil.pdf_sha256 {
                return fail(ln, format!("{OP_KEY} must be distinct 64-char hex"));
            }
            let cur = fil.operating_ownership_pdf_sha256.as_deref();
            if cur.is_some_and(|c| c != op) {
                return fail(ln, format!("{OP_KEY} conflicts with core source"));
            }
            let ok_pdf = |d: &super::DocumentRow| d.sha256 == op && d.kind == "results_release";
            if !reg.documents.iter().any(ok_pdf) {
                return fail(ln, format!("{OP_KEY} needs results_release PDF"));
            }
            ops.push((idx, op));
        }
        let exts = collect_exts(&row.fields);
        if !exts.is_empty() {
            source_extensions.insert(file, exts);
        }
    }
    for (idx, op) in ops {
        if let Some(fil) = reg.sources[idx].filed_reconciliation.as_mut() {
            fil.operating_ownership_pdf_sha256 = Some(op);
        }
    }
    reg.enrichment = Some(SourcesEnrichment {
        sha256: sha256(text.as_bytes()).to_hex(),
        top_extensions: collect_exts(&doc.top),
        source_extensions,
        extension_tables,
    });
    Ok(())
}

/// Reads an optional `.enrich.toml` sidecar once, enforcing regular-file and 4 MiB bounds.
pub fn read_enrichment_bytes(sidecar: &Path) -> Result<Option<Vec<u8>>, SourcesError> {
    let err = |line, reason| SourcesError {
        line,
        reason: format!("sidecar {}: {reason}", sidecar.display()),
    };
    let io = |e: std::io::Error| err(0, e.to_string());
    let bad = || err(0, format!("must be regular file <= {MAX_ENRICH_BYTES} B"));
    if let Err(e) = symlink_metadata(sidecar) {
        return if e.kind() == ErrorKind::NotFound {
            Ok(None)
        } else {
            Err(io(e))
        };
    }
    let meta = metadata(sidecar).map_err(io)?;
    if !meta.is_file() || meta.len() > MAX_ENRICH_BYTES {
        return Err(bad());
    }
    let file = File::open(sidecar).map_err(io)?;
    if !file.metadata().map_err(io)?.is_file() {
        return Err(bad());
    }
    let mut bytes = Vec::new();
    let mut lim = file.take(MAX_ENRICH_BYTES + 1);
    lim.read_to_end(&mut bytes).map_err(io)?;
    if bytes.len() as u64 > MAX_ENRICH_BYTES {
        return Err(bad());
    }
    Ok(Some(bytes))
}

pub(super) fn load_optional_enrichment(
    path: &Path,
    reg: &mut SourcesRegistry,
) -> Result<(), SourcesError> {
    let sidecar = enrichment_path(path);
    let Some(bytes) = read_enrichment_bytes(&sidecar)? else {
        return Ok(());
    };
    let err = |line, reason| SourcesError {
        line,
        reason: format!("sidecar {}: {reason}", sidecar.display()),
    };
    let text = String::from_utf8(bytes).map_err(|e| err(0, e.to_string()))?;
    apply_sources_enrichment(reg, &text).map_err(|e| err(e.line, e.reason))
}
