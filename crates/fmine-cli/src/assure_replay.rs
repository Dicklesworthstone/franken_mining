//! DESIGN (BD-329): replay a saved envelope using the normal, explicitly selected assurance run.
//! Determinism: Exact JSON comparison, ignoring whitespace and object member order.

use std::collections::BTreeMap;
use std::io::Read;
use std::path::Path;

use fmine_core::hash::sha256;
use fmine_evidence::{Refusal, RefusalCode};
use fmine_io::omf::json::{self, Json};
use fmine_public::AssuranceCountFormat;

use crate::{
    CliCommand, Envelope, OutputFormat, execute_command_with_counts, json_string as js, packet,
    to_doctor,
};

pub(super) const VERB: &str = "assure replay";
pub(super) const USAGE: &str = "assure replay <saved.json> (--issuer <issuer> [--through YYYYQn | --definitions <path> [--table-as-of YYYY-MM-DD] | --html-definitions <path> [--html-as-of YYYY-MM-DD] [--definitions <path> [--table-as-of YYYY-MM-DD]]] | --synthetic) or assure replay <saved.json> --challenges (--issuer <issuer> [--through YYYYQn] | --synthetic) [--packets md|json]";
pub(super) const ROBOT_DOCS_JSON: &str = r#"{"command":"assure replay <saved.json> with explicit --issuer or --synthetic and the same optional --through, --definitions/--table-as-of, --html-definitions/--html-as-of selections","schema":"fmine.assurance-replay.v1","input":"Complete successful assure public JSON envelope, at most 256 MiB","challenges":"Use --challenges for a complete assure challenges JSON envelope with --synthetic or --issuer and optional --through. No table or HTML appendices. A match returns the packet set digest and grants no review or external use.","packet_files":"With --challenges add --packets md|json to compare every filename and byte in target/packets after the envelope matches. Only a successful directory check returns verified_packet_files with the selected format. Replay never writes drafts.","selection":"The caller selects the current registry, through quarter or explicit table/HTML definitions and their separate evidence cuts, or the built-in synthetic fixture. Saved metadata cannot select the inputs.","comparison":"Every field must match. JSON whitespace and object order are immaterial, array order and number tokens must match exactly","result":"Both SHA-256 digests, matched anchor and certificate on success. The first differing path accompanies FMINE-REF-505. Missing or altered sources retain their assurance refusal.","scope":"Read-only reproducibility against the current assurance implementation and selected local inputs. No historical registry authentication, independent oracle, or authorization to reuse an issued report."}"#;

const NO_CLAIM: &str = "Reproduces the saved public assurance report against the selected local inputs and current implementation. It establishes neither issuer truth, independent numerical agreement, original publication time, historical registry authenticity, nor permission to reuse an issued report. Reference appendices keep their existing evidence limits.";
// FACT (2026Q3 registered workbook replay): the current complete JSON envelope is 87,646,882 bytes.
// DESIGN: allow room for further releases while bounding the memory used by submitted text.
const MAX_REPORT_MIB: u64 = 256;
const MAX_REPORT_BYTES: u64 = MAX_REPORT_MIB * 1024 * 1024;

fn read_report(path: &Path) -> Result<Vec<u8>, Refusal> {
    let refused = |detail| {
        Refusal::new(
            RefusalCode::InputMissingOrUnreadable506,
            format!("saved assurance report {}: {detail}", path.display()),
        )
    };
    let metadata = std::fs::metadata(path).map_err(|e| refused(e.to_string()))?;
    if !metadata.is_file() || metadata.len() > MAX_REPORT_BYTES {
        return Err(refused(format!(
            "expected a regular file of at most {MAX_REPORT_MIB} MiB"
        )));
    }
    let mut bytes = Vec::new();
    std::fs::File::open(path)
        .map_err(|e| refused(e.to_string()))?
        .take(MAX_REPORT_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| refused(e.to_string()))?;
    if bytes.len() as u64 > MAX_REPORT_BYTES {
        return Err(refused(format!(
            "file exceeded the {MAX_REPORT_MIB} MiB read limit"
        )));
    }
    Ok(bytes)
}

pub(super) fn execute(
    input: &Path,
    issuer: Option<&str>,
    through: Option<&str>,
    challenges: bool,
    verify_packets: Option<OutputFormat>,
    root: &Path,
) -> Envelope {
    if issuer.is_none() && through.is_some() {
        return Envelope::usage_error(VERB, "--through requires --issuer");
    }
    if challenges {
        return execute_selected(
            input,
            &CliCommand::AssureChallenges {
                issuer: issuer.map(str::to_owned),
                through: through.map(str::to_owned),
            },
            root,
            verify_packets,
        );
    }
    if verify_packets.is_some() {
        return Envelope::usage_error(VERB, "--packets requires --challenges on replay");
    }
    let command = match issuer {
        Some(issuer) => CliCommand::AssurePublic {
            issuer: issuer.into(),
            through: through.map(str::to_owned),
        },
        None => CliCommand::AssureSynthetic,
    };
    execute_selected(input, &command, root, None)
}

pub(super) fn execute_tables(
    input: &Path,
    issuer: &str,
    definitions: &Path,
    table_as_of: Option<&str>,
    root: &Path,
) -> Envelope {
    execute_selected(
        input,
        &CliCommand::AssurePublicTables {
            issuer: issuer.to_owned(),
            definitions: definitions.to_path_buf(),
            table_as_of: table_as_of.map(str::to_owned),
        },
        root,
        None,
    )
}

pub(super) fn execute_html(
    input: &Path,
    selection: &crate::assure_html::Command,
    root: &Path,
) -> Envelope {
    execute_selected(
        input,
        &CliCommand::AssurePublicHtml(selection.clone()),
        root,
        None,
    )
}

fn execute_selected(
    input: &Path,
    command: &CliCommand,
    root: &Path,
    verify_packets: Option<OutputFormat>,
) -> Envelope {
    let challenges = matches!(command, CliCommand::AssureChallenges { .. });
    let expected_verb = if challenges {
        "assure challenges"
    } else {
        "assure public"
    };
    let (issuer, through, tables, html) = match command {
        CliCommand::AssureChallenges { issuer, through } => {
            (issuer.as_deref(), through.as_deref(), None, None)
        }
        CliCommand::AssurePublic { issuer, through } => {
            (Some(issuer.as_str()), through.as_deref(), None, None)
        }
        CliCommand::AssureSynthetic => (None, None, None, None),
        CliCommand::AssurePublicTables {
            issuer,
            definitions,
            table_as_of,
        } => (
            Some(issuer.as_str()),
            None,
            Some((definitions.as_path(), table_as_of.as_deref())),
            None,
        ),
        CliCommand::AssurePublicHtml(selection) => (
            Some(selection.issuer.as_str()),
            None,
            selection
                .table_definitions
                .as_deref()
                .map(|definitions| (definitions, selection.table_as_of.as_deref())),
            Some((
                selection.html_definitions.as_path(),
                selection.html_as_of.as_deref(),
            )),
        ),
        _ => return Envelope::usage_error(VERB, "unsupported assurance replay selection"),
    };
    if let Err(refusal) = fmine_public::refuse_if_salted(root) {
        return Envelope::refused(VERB, refusal, to_doctor());
    }
    let saved_bytes = match read_report(&root.join(input)) {
        Ok(bytes) => bytes,
        Err(refusal) => return Envelope::refused(VERB, refusal, to_doctor()),
    };
    let saved = match json::parse(&saved_bytes) {
        Ok(saved)
            if saved.get("schema_version").and_then(Json::as_str) == Some("fmine.env.v1")
                && saved.get("verb").and_then(Json::as_str) == Some(expected_verb)
                && saved.get("status").and_then(Json::as_str) == Some("ok") =>
        {
            saved
        }
        Ok(_) => {
            return invalid(&format!(
                "expected a successful fmine.env.v1 {expected_verb} envelope"
            ));
        }
        Err(error) => return invalid(&format!("saved JSON: {error}")),
    };

    // DESIGN (BD-329.S1): select one historical representation and recompute every field.
    let section = |name| saved.get("payload").and_then(|p| p.get(name));
    let has_raw_count = |name, field| {
        matches!(
            section(name).and_then(|p| p.get(field)),
            Some(Json::Number(_))
        )
    };
    let cited_populations = [("one_cell_cos", "columns"), ("hidden_scope", "instances")]
        .iter()
        .any(|(name, field)| {
            section(name).is_some_and(|p| {
                p.get("records").is_some() || matches!(p.get(field), Some(Json::Object(_)))
            })
        });
    let cited_consistency =
        section("mine_stats_ledger").is_some_and(|ledger| ledger.get("records").is_some());
    let ledger = section("identity_ledger");
    let cited_diagnostics = ledger.is_some_and(|ledger| {
        matches!(ledger.get("relaxation_only"), Some(Json::Object(_)))
            || ledger
                .get("alternate_construction")
                .is_some_and(|alternate| alternate.get("construction").is_some())
    });
    let cited_groups = ["refused", "not_published"].iter().any(|section| {
        ledger
            .and_then(|ledger| ledger.get(section))
            .and_then(Json::as_array)
            .is_some_and(|groups| {
                groups
                    .iter()
                    .any(|group| matches!(group.get("count"), Some(Json::Object(_))))
            })
    });
    let count_format = match (
        has_raw_count("extraction", "workbooks"),
        has_raw_count("identity_ledger", "instances"),
        cited_diagnostics,
        cited_groups,
    ) {
        (true, true, _, _) => AssuranceCountFormat::LegacyAll,
        (true, false, _, _) => AssuranceCountFormat::LegacyCensus,
        (false, _, true, _) if cited_populations && cited_consistency => {
            AssuranceCountFormat::Cited
        }
        (false, _, true, _) if cited_populations => AssuranceCountFormat::LegacyConsistency,
        (false, _, true, _) => AssuranceCountFormat::LegacyPopulations,
        (false, _, false, true) => AssuranceCountFormat::LegacyDiagnostics,
        (false, _, false, false) => AssuranceCountFormat::LegacyGroups,
    };
    // The v1 anchor only selects a built-in revision. Rebuild its inputs and compare the
    // entire receipt below, including the certificate, even for reordered JSON.
    let baseline = issuer.is_none()
        && saved.get("anchor_id").and_then(Json::as_str)
            == Some("anc_47273a1403976978879c1757896d225d");
    let (mut current, drafts) = if challenges {
        let report = if baseline {
            fmine_public::run_synthetic_assurance(&[])
        } else {
            crate::load_public_summary(issuer, through, root).map(|(report, _)| report)
        };
        match report.and_then(|report| crate::challenge_with_packets(&report)) {
            Ok((env, packets)) => (env, verify_packets.map(|format| (format, packets))),
            Err(refusal) => return Envelope::refused(VERB, refusal, to_doctor()),
        }
    } else if baseline {
        (
            crate::synthetic_baseline_with_counts(root, count_format),
            None,
        )
    } else {
        (
            execute_command_with_counts(command, root, count_format),
            None,
        )
    };
    if current.status != "ok" {
        current.verb = VERB.into();
        return current;
    }
    let current_bytes = current.to_json();
    // A standard CLI save has one final LF. Exact equality to the already parsed input needs
    // no second JSON allocation. Formatting differences use the complete structured comparison.
    let difference = if saved_bytes == current_bytes.as_bytes()
        || saved_bytes.strip_suffix(b"\n") == Some(current_bytes.as_bytes())
    {
        None
    } else {
        let expected = match json::parse(current_bytes.as_bytes()) {
            Ok(expected) => expected,
            Err(error) => return invalid(&format!("current assurance JSON: {error}")),
        };
        first_difference(&expected, &saved, "$")
    };
    let supplied_sha = sha256(&saved_bytes).to_hex();
    let current_sha = sha256(current_bytes.as_bytes()).to_hex();
    let optional = |value: Option<&str>| value.map_or_else(|| "null".into(), js);
    let mismatch = difference.as_ref().map_or_else(
        || "null".into(),
        |(path, kind)| format!("{{\"path\":{},\"kind\":{}}}", js(path), js(kind)),
    );
    let matched = difference.is_none();
    let mut payload = format!(
        "{{\"schema\":\"fmine.assurance-replay.v1\",\"matches\":{matched},\"source_mode\":{},\"issuer\":{},\"through\":{},\"submitted_sha256\":{},\"replayed_envelope_sha256\":{},\"replayed_anchor_id\":{},\"replayed_certificate\":{},\"first_difference\":{mismatch}}}",
        js(if issuer.is_some() {
            "registered"
        } else {
            "builtin_synthetic"
        }),
        optional(issuer),
        optional(through),
        js(&supplied_sha),
        js(&current_sha),
        optional(current.anchor_id.as_deref()),
        optional(current.certificate.as_deref()),
    );
    if let Some((definitions, table_as_of)) = tables {
        payload.pop();
        payload.push_str(&format!(
            ",\"definitions\":{},\"table_as_of\":{}}}",
            js(&definitions.to_string_lossy()),
            optional(table_as_of),
        ));
    }
    if let Some((definitions, html_as_of)) = html {
        payload.pop();
        payload.push_str(&format!(
            ",\"html_definitions\":{},\"html_as_of\":{}}}",
            js(&definitions.to_string_lossy()),
            optional(html_as_of),
        ));
    }
    // DESIGN (bd-3sbi). Derive scope only after the complete comparison. Neither
    // a saved verdict field nor an equal ledger root can authorize an appendix.
    if challenges {
        payload.pop();
        payload.push_str(r#","replayed_verb":"assure challenges","external_use_allowed":false"#);
        if matched {
            let digest = saved
                .get("payload")
                .and_then(|p| p.get("packet_set_sha256"))
                .and_then(Json::as_str);
            let Some(digest) = digest else {
                return invalid("missing packet set digest");
            };
            payload.push_str(&format!(r#","packet_set_sha256":{}"#, js(digest)));
            if let Some((format, packets)) = drafts {
                if let Err(refusal) = packet::verify_drafts(root, &packets, format) {
                    return Envelope::refused(VERB, refusal, to_doctor());
                }
                payload.push_str(&format!(
                    r#","verified_packet_files":{}"#,
                    js(packet::extension(format))
                ));
            }
        }
        payload.push('}');
    } else if matched && let Some(report) = saved.get("payload") {
        payload.pop();
        payload.push_str(",\"section_support\":");
        payload.push_str(&section_support(report));
        payload.push('}');
    }
    let mut envelope = if let Some((path, kind)) = difference {
        let mut refusal = Envelope::refused(
            VERB,
            Refusal::new(RefusalCode::DigestMismatch505, format!("{kind} at {path}")),
            to_doctor(),
        );
        refusal.payload_json = payload;
        refusal
    } else {
        Envelope::ok(VERB, payload, to_doctor())
    };
    envelope.no_claim = Some(if challenges {
        "Replays internal challenge packets against caller-selected inputs. A match does not establish issuer truth, independent review or permission for external use."
    } else {
        NO_CLAIM
    });
    envelope
}

/// Selectors refer to the exact submitted envelope identified by submitted_sha256.
/// Refer to the original cited counts instead of minting a second numeric ledger.
fn section_support(report: &Json) -> String {
    let public = report.get("lane").and_then(Json::as_str) == Some("public");
    let rows = |key| report.get(key).and_then(Json::as_array).unwrap_or_default();
    let id = |row: &Json| row.get("id").and_then(Json::as_str).map(js);
    let evidence = |present: bool| {
        if !present {
            "absent"
        } else if public {
            "source_supported"
        } else {
            "synthetic"
        }
    };
    let identities = |records: Option<&[Json]>, path: &str| {
        let Some(records) = records else {
            // DESIGN. A historical summary without member rows is not a census of zero.
            return r#"{"status":"unavailable","population":null,"first_needing_review":null}"#
                .into();
        };
        let first = records.iter().enumerate().find(|(_, row)| {
            !matches!(row.get("state").and_then(Json::as_str), Some("i" | "ii"))
                || row.get("relaxation_only") == Some(&Json::Bool(true))
        });
        let status = if public && first.is_some() {
            "conditional"
        } else {
            evidence(!records.is_empty())
        };
        let key = first.map_or_else(
            || "null".to_owned(),
            |(i, row)| {
                format!(
                    r#"{{"record":"{path}[{i}]","at":{},"state":{}}}"#,
                    row.get("at")
                        .and_then(Json::as_str)
                        .map_or_else(|| "null".into(), js),
                    row.get("state")
                        .and_then(Json::as_str)
                        .map_or_else(|| "null".into(), js)
                )
            },
        );
        format!(r#"{{"status":"{status}","population":"{path}","first_needing_review":{key}}}"#)
    };
    let aisc = identities(
        report.get("instances").and_then(Json::as_array),
        "$.payload.instances",
    );
    let mine = identities(
        report
            .get("mine_stats_ledger")
            .and_then(|v| v.get("records"))
            .and_then(Json::as_array),
        "$.payload.mine_stats_ledger.records",
    );
    let figures = report.get("company_figures");
    let mut company = Vec::new();
    let mut citations = Vec::new();
    for (path, quotes) in [
        ("company_figures", rows("company_figures")),
        (
            "company_figures.figures",
            figures
                .and_then(|v| v.get("figures")?.as_array())
                .unwrap_or_default(),
        ),
        ("filed_company_figures", rows("filed_company_figures")),
    ] {
        for (i, quote) in quotes.iter().enumerate() {
            if let Some(key) = id(quote) {
                citations.push(format!(
                    r#"{{"key":{key},"evidence":"$.payload.{path}[{i}]"}}"#
                ));
                company.push(key);
            }
        }
    }
    // The four Barrick filing selectors in assure_report/figures.rs are opt-in.
    // Other registered quotations do not fill a missing member of that set.
    let mut missing = Vec::new();
    if report.get("issuer").and_then(Json::as_str) == Some("barrick")
        && report.get("through") == Some(&Json::Null)
    {
        for key in [
            "fy2025_company_gold_aisc",
            "fy2025_company_gold_sold",
            "rr_gold_headline",
            "rr_geo_headline",
        ] {
            let key = js(key);
            if !company.contains(&key) {
                missing.push(key);
            }
        }
    }
    let company_status = if public && !missing.is_empty() && !company.is_empty() {
        "conditional"
    } else {
        evidence(!company.is_empty())
    };
    let workbooks = evidence(!rows("sources").is_empty());
    let reserve = report
        .get("reserve_replacement")
        .and_then(|v| v.get("checks"))
        .and_then(|v| v.get("series"))
        .and_then(Json::as_array)
        .unwrap_or_default();
    let mut series = Vec::new();
    for (i, row) in reserve.iter().enumerate() {
        let status = match row.get("state").and_then(Json::as_str) {
            Some("computed") if public => "conditional",
            Some("computed") => "synthetic",
            _ => "refused",
        };
        let key = row
            .get("selection")
            .and_then(id)
            .unwrap_or_else(|| "null".into());
        series.push(format!(r#"{{"key":{key},"status":"{status}","evidence":"$.payload.reserve_replacement.checks.series[{i}]"}}"#));
    }
    let mut cutoffs = Vec::new();
    let declared = report
        .get("declared_tables")
        .and_then(|v| v.get("assessment"))
        .and_then(|v| v.get("checks"))
        .and_then(|v| v.get("cutoffs"));
    for (name, section) in [
        ("published_cutoffs", report.get("published_cutoffs")),
        ("source_cutoffs", report.get("source_cutoffs")),
        ("declared_tables.assessment.checks.cutoffs", declared),
    ] {
        let Some(cases) = section.and_then(|v| v.get("rows")).and_then(Json::as_array) else {
            continue;
        };
        for (i, row) in cases.iter().enumerate() {
            let status = if name == "published_cutoffs" {
                "reference_only"
            } else {
                match row.get("status").and_then(Json::as_str) {
                    Some("reproduced" | "within_input_rounding") => evidence(true),
                    Some("conflict") => "conflict",
                    _ => "refused",
                }
            };
            let key = id(row).unwrap_or_else(|| "null".into());
            cutoffs.push(format!(
                r#"{{"key":{key},"status":"{status}","evidence":"$.payload.{name}.rows[{i}]"}}"#
            ));
        }
    }
    format!(
        r#"{{"scope":"gate_eligible names only the input lane. Paths address the submitted JSON. Source support describes extraction or quotation only. A reserve computation depends on its declared basis and rounding. Empty lists have no selected rows.","gate_verdict":null,"workbooks":{{"status":"{workbooks}","evidence":"$.payload.sources","counts":"$.payload.extraction"}},"aisc":{aisc},"visible_aisc":"$.payload.identity_ledger.instances","mine_stats":{mine},"excluded_hidden_aisc":"$.payload.hidden_scope.instances","company":{{"status":"{company_status}","quoted_keys":[{}],"citations":[{}],"missing_filed_keys":[{}]}},"reserve_series":[{}],"cutoffs":[{}]}}"#,
        company.join(","),
        citations.join(","),
        missing.join(","),
        series.join(","),
        cutoffs.join(",")
    )
}

fn invalid(detail: &str) -> Envelope {
    Envelope::refused(
        VERB,
        Refusal::new(RefusalCode::NotObservable202, detail),
        to_doctor(),
    )
}

pub(super) fn first_difference(
    expected: &Json,
    saved: &Json,
    path: &str,
) -> Option<(String, &'static str)> {
    match (expected, saved) {
        (Json::Object(expected), Json::Object(saved)) => {
            let expected: BTreeMap<_, _> = expected.iter().map(|(k, v)| (k.as_str(), v)).collect();
            let saved: BTreeMap<_, _> = saved.iter().map(|(k, v)| (k.as_str(), v)).collect();
            for (key, value) in &expected {
                let child = child_path(path, key);
                let Some(other) = saved.get(key) else {
                    return Some((child, "missing_assurance_field"));
                };
                if let Some(difference) = first_difference(value, other, &child) {
                    return Some(difference);
                }
            }
            saved
                .keys()
                .find(|key| !expected.contains_key(*key))
                .map(|key| (child_path(path, key), "unexpected_assurance_field"))
        }
        (Json::Array(expected), Json::Array(saved)) => {
            for (index, (value, other)) in expected.iter().zip(saved).enumerate() {
                if let Some(difference) =
                    first_difference(value, other, &format!("{path}[{index}]"))
                {
                    return Some(difference);
                }
            }
            (expected.len() != saved.len()).then(|| {
                let index = expected.len().min(saved.len());
                let kind = if expected.len() > saved.len() {
                    "missing_assurance_field"
                } else {
                    "unexpected_assurance_field"
                };
                (format!("{path}[{index}]"), kind)
            })
        }
        _ if expected == saved => None,
        _ => Some((path.into(), "replayed_value_mismatch")),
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
    fn scope_links_each_quotation_to_its_own_section() {
        let report = json::parse(
            br#"{"lane":"public","issuer":"barrick","through":null,
            "company_figures":{"figures":[{"id":"company_example"}]},
            "filed_company_figures":[{"id":"fy2025_company_gold_sold"}]}"#,
        )
        .unwrap();
        let scope = section_support(&report);
        let parsed = json::parse(scope.as_bytes()).unwrap();
        let quoted = parsed.get("company").unwrap();
        assert_eq!(
            quoted.get("status").and_then(Json::as_str),
            Some("conditional")
        );
        let cited = quoted.get("citations").and_then(Json::as_array).unwrap();
        assert_eq!(cited.len(), 2);
        for (row, key, path) in [
            (
                &cited[0],
                "company_example",
                "$.payload.company_figures.figures[0]",
            ),
            (
                &cited[1],
                "fy2025_company_gold_sold",
                "$.payload.filed_company_figures[0]",
            ),
        ] {
            assert_eq!(row.get("key").and_then(Json::as_str), Some(key));
            assert_eq!(row.get("evidence").and_then(Json::as_str), Some(path));
        }
        assert_eq!(
            quoted
                .get("missing_filed_keys")
                .and_then(Json::as_array)
                .unwrap()
                .len(),
            3
        );
    }

    #[test]
    fn comparison_preserves_scalar_tokens_and_ordered_population() {
        let expected = json::parse(br#"{"sources":["Q1","Q2"],"q2":{"net":25.00}}"#).unwrap();
        for (text, path, kind) in [
            (
                br#"{"q2":{"net":25.00},"sources":["Q2","Q1"]}"#.as_slice(),
                "$.sources[0]",
                "replayed_value_mismatch",
            ),
            (
                br#"{"q2":{"net":25.00},"sources":["Q1"]}"#,
                "$.sources[1]",
                "missing_assurance_field",
            ),
            (
                br#"{"sources":["Q1","Q2"],"q2":{"net":25}}"#,
                "$.q2.net",
                "replayed_value_mismatch",
            ),
        ] {
            let supplied = json::parse(text).unwrap();
            assert_eq!(
                first_difference(&expected, &supplied, "$"),
                Some((path.into(), kind))
            );
        }
    }
}
