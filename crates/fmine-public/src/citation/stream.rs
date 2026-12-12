//! Bounded line-by-line NDJSON citation auditing (`NB-4`, `bd-8vsj`).
//! Removes the whole-file 128 MiB allocation cliff while keeping peak memory O(max_line_bytes).
//! Determinism: Exact

use std::collections::{BTreeMap, BTreeSet};
use std::io::{BufRead, ErrorKind};
use std::path::Path;

use fmine_core::Digest32;
use fmine_core::hash::Blake3;
use fmine_evidence::{Refusal, RefusalCode};
use fmine_io::omf::json::{self, Json};

use super::CitationFinding;
use super::output::{finding, findings, payload};
use super::validation::Sources;
use super::workbooks::{RegisteredCatalog, WorkbookCitationAudit, audit_value_with_loaded};
use crate::sources::IssuerProfile;
use crate::{LoadedSource, load_registered_sources};

/// Hard memory bound for one NDJSON record line (16 MiB); total stream size is unbounded.
pub const MAX_CITATION_NDJSON_LINE_BYTES: usize = 16 * 1024 * 1024;

/// Aggregate verdict across a streamed NDJSON citation file.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct StreamCitationAudit {
    pub records: usize,
    pub bytes: u64,
    pub blake3: String,
    pub workbooks: BTreeMap<String, String>,
    pub matching_cell_values: usize,
    pub matching_derivations: usize,
    pub findings: Vec<CitationFinding>,
}

enum LineRead {
    Eof,
    Ok,
    TooLarge,
}

fn read_bounded_line<R: BufRead>(
    reader: &mut R,
    buf: &mut Vec<u8>,
    hasher: &mut Blake3,
    total_bytes: &mut u64,
    limit: usize,
) -> Result<LineRead, Refusal> {
    buf.clear();
    let mut saw_any = false;
    let mut too_large = false;
    loop {
        let chunk = match reader.fill_buf() {
            Ok(c) => c,
            Err(e) if e.kind() == ErrorKind::Interrupted => continue,
            Err(e) => {
                return Err(Refusal::new(
                    RefusalCode::InputMissingOrUnreadable506,
                    format!("citation stream read failed: {e}"),
                ));
            }
        };
        if chunk.is_empty() {
            return Ok(if !saw_any {
                LineRead::Eof
            } else if too_large || buf.len() > limit {
                buf.clear();
                LineRead::TooLarge
            } else {
                LineRead::Ok
            });
        }
        saw_any = true;
        let (take, done) = match chunk.iter().position(|&b| b == b'\n') {
            Some(pos) => (pos + 1, true),
            None => (chunk.len(), false),
        };
        let slice = &chunk[..take];
        hasher.update(slice);
        *total_bytes = total_bytes.saturating_add(take as u64);
        if !too_large {
            if done {
                let mut content = slice.strip_suffix(b"\n").unwrap_or(slice);
                if let Some(stripped) = content.strip_suffix(b"\r") {
                    content = stripped;
                } else if content.is_empty() && buf.last() == Some(&b'\r') {
                    buf.pop();
                }
                if buf.len().saturating_add(content.len()) > limit {
                    too_large = true;
                    buf.clear();
                } else {
                    buf.extend_from_slice(content);
                }
            } else {
                let next_len = buf.len().checked_add(slice.len());
                let cr_limit = limit.checked_add(1);
                if next_len.is_some_and(|n| n <= limit)
                    || (next_len.is_some() && next_len == cr_limit && slice.last() == Some(&b'\r'))
                {
                    buf.extend_from_slice(slice);
                } else {
                    too_large = true;
                    buf.clear();
                }
            }
        }
        reader.consume(take);
        if done {
            return Ok(if too_large {
                LineRead::TooLarge
            } else {
                LineRead::Ok
            });
        }
    }
}

/// Audits an NDJSON stream of citation objects or `fmine.env.v1` envelopes with bounded per-line memory.
/// When `verify` is supplied, each referenced registered workbook is loaded and hashed once.
pub fn audit_citations_ndjson_reader<R: BufRead>(
    mut reader: R,
    verify: Option<(&IssuerProfile, &Path)>,
) -> Result<StreamCitationAudit, Refusal> {
    if let Some((_, ws)) = verify {
        crate::refuse_if_salted(ws)?;
    }
    let mut out = StreamCitationAudit::default();
    let mut hasher = Blake3::new();
    let mut buf = Vec::new();
    let mut catalog = verify
        .map(|(prof, _)| RegisteredCatalog {
            workbooks: prof.sources.iter().map(|s| s.file_name.as_str()).collect(),
            documents: prof
                .documents
                .iter()
                .map(|doc| {
                    (
                        doc.file.as_str(),
                        (doc.sha256.as_str(), doc.pages, doc.bytes),
                    )
                })
                .collect(),
            ..Default::default()
        })
        .unwrap_or_default();
    let mut cache: BTreeMap<String, LoadedSource> = BTreeMap::new();
    let mut line_no = 0usize;
    loop {
        match read_bounded_line(
            &mut reader,
            &mut buf,
            &mut hasher,
            &mut out.bytes,
            MAX_CITATION_NDJSON_LINE_BYTES,
        )? {
            LineRead::Eof => break,
            LineRead::TooLarge => {
                line_no = line_no.saturating_add(1);
                out.records = out.records.saturating_add(1);
                out.findings
                    .push(finding(&format!("line[{line_no}]:$"), "line_too_large", ""));
                continue;
            }
            LineRead::Ok => line_no = line_no.saturating_add(1),
        }
        if buf.iter().all(u8::is_ascii_whitespace) {
            continue;
        }
        out.records = out.records.saturating_add(1);
        let prefix = |p: &str| format!("line[{line_no}]:{p}");
        let Ok(text) = std::str::from_utf8(&buf) else {
            out.findings.push(finding(&prefix("$"), "invalid_utf8", ""));
            continue;
        };
        let parsed = json::parse(text.as_bytes()).map_err(|d| finding("$", "malformed_json", &d));
        let (value, path) = match parsed.as_ref().map_err(Clone::clone).and_then(payload) {
            Ok(parts) => parts,
            Err(err) => {
                out.findings
                    .push(finding(&prefix(&err.path), err.kind, &err.at));
                continue;
            }
        };
        let mut line_findings = findings(value, path);
        if let Some((prof, ws)) = verify {
            let rows = value.get("sources").and_then(Json::as_array).unwrap_or(&[]);
            let need: BTreeSet<&str> = rows
                .iter()
                .filter_map(|r| r.get("file")?.as_str())
                .filter(|name| !cache.contains_key(*name))
                .collect();
            if !need.is_empty() {
                let mut sub = prof.clone();
                sub.sources.retain(|s| need.contains(s.file_name.as_str()));
                if !sub.sources.is_empty() {
                    for src in load_registered_sources(&sub, ws)? {
                        out.workbooks.insert(
                            src.file_name.clone(),
                            Digest32(src.workbook.sha256).to_hex(),
                        );
                        cache.insert(src.file_name.clone(), src);
                    }
                }
            }
            let registered: Sources<'_> = cache.iter().map(|(k, v)| (k.as_str(), v)).collect();
            let mut wb = WorkbookCitationAudit {
                findings: line_findings,
                ..WorkbookCitationAudit::default()
            };
            wb.check_sections(value, path, prof, ws, &mut catalog)?;
            audit_value_with_loaded(value, path, rows, &registered, &catalog, &mut wb);
            out.matching_cell_values = out
                .matching_cell_values
                .saturating_add(wb.matching_cell_values);
            out.matching_derivations = out
                .matching_derivations
                .saturating_add(wb.matching_derivations);
            line_findings = wb.findings;
        }
        // `line_findings` is already sorted & deduped within this line; emitting in ascending
        // `line_no` order preserves exact numeric line order (`line[2]` before `line[10]`).
        for f in line_findings {
            out.findings.push(finding(&prefix(&f.path), f.kind, &f.at));
        }
    }
    if out.records == 0 {
        out.findings.push(finding("$", "empty_stream", ""));
    }
    out.blake3 = hasher.finalize().to_hex();
    Ok(out)
}
