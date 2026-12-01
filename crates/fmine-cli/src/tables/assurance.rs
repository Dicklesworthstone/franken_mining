//! Replay a complete saved assurance envelope through the source-verified production path (BD-329).
//! Determinism: DeterministicPerIsa (assurance replay; exact JSON scalar text and array order).
//! Object order and whitespace are immaterial.
//! A replay is consistency with the selected local registry and current implementation, not an
//! independent oracle, an authenticated historical registry or a new assurance gate.

use std::collections::BTreeMap;
use std::path::Path;

use fmine_core::hash::sha256;
use fmine_evidence::{Refusal, RefusalCode};
use fmine_io::omf::json::{self, Json};
use fmine_public::citation::CitationFinding;

use crate::{CliCommand, execute_command, json_string as js};

pub(super) const NO_CLAIM: &str = "Replays the complete saved assurance envelope from the selected local issuer registry and current implementation. Every field, source population, hidden exception, rendered calculation, authority flag, anchor and certificate must match. JSON object order and whitespace may differ; scalar text and array order must agree. This is a reproducibility check, not an independent numerical oracle, proof of historical registry contents, issuer truth, publication time or completion of an assurance gate. Registered reference-input appendices retain their original source-verification limits.";

#[derive(Default)]
pub(super) struct ReplayAudit {
    pub findings: Vec<CitationFinding>,
    pub receipt: String,
    matching_values: usize,
    matching_numbers: usize,
}

/// Only a complete envelope explicitly naming the assurance verb selects this path. Arbitrary
/// numeric payloads continue through the standalone citation rules; none of their fields is waived.
pub(super) fn audit(text: &str, issuer: &str, root: &Path) -> Option<Result<ReplayAudit, Refusal>> {
    let saved = json::parse(text.as_bytes()).ok()?;
    if saved.get("schema_version").and_then(Json::as_str) != Some("fmine.env.v1")
        || saved.get("verb").and_then(Json::as_str) != Some("assure public")
    {
        return None;
    }
    Some(replay(&saved, issuer, root))
}

fn replay(saved: &Json, issuer: &str, root: &Path) -> Result<ReplayAudit, Refusal> {
    let mut audit = ReplayAudit::default();
    let payload = saved.get("payload");
    if payload
        .and_then(|value| value.get("issuer"))
        .and_then(Json::as_str)
        != Some(issuer)
    {
        audit.flag("$.payload.issuer", "assurance_issuer_mismatch", "");
    }
    let through = match payload.and_then(|value| value.get("through")) {
        Some(Json::Null) => None,
        Some(Json::String(bound)) if fmine_registry::sources::is_quarter(bound) => {
            Some(bound.clone())
        }
        _ => {
            audit.flag("$.payload.through", "invalid_assurance_selector", "");
            None
        }
    };
    if !audit.findings.is_empty() {
        audit.receipt = ",\"assurance_replay\":{\"performed\":false}".into();
        return Ok(audit);
    }

    // The built-in fixture has no source URLs, unlike registered sources whose HTTPS prefix is required.
    // Empty retrieval text alone is legal in a registry and cannot select the built-in fixture.
    // Replaying still compares the complete envelope, so the selector cannot promote a synthetic report.
    let builtin = issuer == fmine_public::synthetic::SYNTHETIC_ISSUER
        && through.is_none()
        && payload
            .and_then(|value| value.get("retrieved_utc"))
            .and_then(Json::as_str)
            == Some("")
        && payload
            .and_then(|value| value.get("sources"))
            .and_then(Json::as_array)
            .is_some_and(|sources| {
                !sources.is_empty()
                    && sources.iter().all(|source| {
                        source.get("url").and_then(Json::as_str) == Some("")
                            && source.get("url_basis").and_then(Json::as_str) == Some("synthetic")
                    })
            });
    let command = if builtin {
        CliCommand::AssureSynthetic
    } else {
        CliCommand::AssurePublic {
            issuer: issuer.into(),
            through,
        }
    };
    let current = execute_command(&command, root);
    if current.status != "ok" {
        return Err(current.refusal.unwrap_or_else(|| {
            Refusal::new(
                RefusalCode::NotObservable202,
                "the selected assurance run could not be replayed; inspect the issuer registry and source files",
            )
        }));
    }
    let current_bytes = current.to_json();
    let expected = json::parse(current_bytes.as_bytes()).map_err(|error| {
        Refusal::new(
            RefusalCode::UncitedOutput508,
            format!("replayed assurance output is not valid JSON: {error}"),
        )
    })?;
    audit.compare(&expected, saved, "$", "");
    audit.findings.sort();
    let optional = |value: Option<&str>| value.map_or_else(|| "null".into(), js);
    let workbooks = expected
        .get("payload")
        .and_then(|value| value.get("sources"))
        .and_then(Json::as_array)
        .unwrap_or(&[])
        .iter()
        .map(|source| {
            format!(
                "{{\"file\":{},\"sha256\":{}}}",
                optional(source.get("file").and_then(Json::as_str)),
                optional(source.get("sha256").and_then(Json::as_str))
            )
        })
        .collect::<Vec<_>>()
        .join(",");
    audit.receipt = format!(
        ",\"assurance_replay\":{{\"performed\":true,\"source_mode\":{},\"issuer\":{},\"matching_values\":{},\"matching_numbers\":{},\"replayed_envelope_sha256\":{},\"anchor_id\":{},\"certificate\":{},\"workbooks\":[{workbooks}]}}",
        js(if builtin {
            "builtin_synthetic"
        } else {
            "registered"
        }),
        js(issuer),
        audit.matching_values,
        audit.matching_numbers,
        js(&sha256(current_bytes.as_bytes()).to_hex()),
        optional(current.anchor_id.as_deref()),
        optional(current.certificate.as_deref()),
    );
    Ok(audit)
}

impl ReplayAudit {
    fn flag(&mut self, path: &str, kind: &'static str, at: &str) {
        self.findings.push(CitationFinding {
            path: path.into(),
            kind,
            at: at.into(),
        });
    }

    fn compare(&mut self, expected: &Json, saved: &Json, path: &str, at: &str) {
        match (expected, saved) {
            (Json::Object(wanted), Json::Object(supplied)) => {
                let at = expected
                    .get("at")
                    .or_else(|| expected.get("locator"))
                    .and_then(Json::as_str)
                    .unwrap_or(at);
                let wanted: BTreeMap<_, _> =
                    wanted.iter().map(|(key, value)| (key, value)).collect();
                let supplied: BTreeMap<_, _> =
                    supplied.iter().map(|(key, value)| (key, value)).collect();
                for (key, expected) in &wanted {
                    let path = child_path(path, key);
                    match supplied.get(key) {
                        Some(saved) => self.compare(expected, saved, &path, at),
                        None => self.flag(&path, "missing_assurance_field", at),
                    }
                }
                for key in supplied.keys().filter(|key| !wanted.contains_key(*key)) {
                    self.flag(&child_path(path, key), "unexpected_assurance_field", at);
                }
            }
            (Json::Array(wanted), Json::Array(supplied)) => {
                for i in 0..wanted.len().max(supplied.len()) {
                    let path = format!("{path}[{i}]");
                    match (wanted.get(i), supplied.get(i)) {
                        (Some(expected), Some(saved)) => self.compare(expected, saved, &path, at),
                        (Some(_), None) => self.flag(&path, "missing_assurance_field", at),
                        (None, Some(_)) => self.flag(&path, "unexpected_assurance_field", at),
                        (None, None) => {}
                    }
                }
            }
            _ if expected == saved => {
                self.matching_values += 1;
                self.matching_numbers += usize::from(matches!(expected, Json::Number(_)));
            }
            _ => self.flag(path, "replayed_value_mismatch", at),
        }
    }
}

fn child_path(path: &str, key: &str) -> String {
    if !key.is_empty()
        && key
            .bytes()
            .enumerate()
            .all(|(i, b)| b == b'_' || b.is_ascii_alphabetic() || (i > 0 && b.is_ascii_digit()))
    {
        format!("{path}.{key}")
    } else {
        format!("{path}[{}]", js(key))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn comparison_is_order_independent_for_objects_but_requires_all_array_members() {
        let expected = json::parse(br#"{"a.b":{"at":"f:Sheet!A1","v":2},"rows":[1,2]}"#).unwrap();
        let reordered =
            json::parse(br#"{ "rows": [1,2], "a.b": {"v":2,"at":"f:Sheet!A1"} }"#).unwrap();
        let mut audit = ReplayAudit::default();
        audit.compare(&expected, &reordered, "$", "");
        assert!(audit.findings.is_empty());
        let edited = json::parse(br#"{"a.b":{"at":"f:Sheet!A1","v":3},"rows":[1]}"#).unwrap();
        audit.compare(&expected, &edited, "$", "");
        assert_eq!(audit.findings[0].path, "$[\"a.b\"].v");
        assert_eq!(audit.findings[0].at, "f:Sheet!A1");
        assert_eq!(audit.findings[1].path, "$.rows[1]");
        assert_eq!(audit.findings[1].kind, "missing_assurance_field");
    }
}
