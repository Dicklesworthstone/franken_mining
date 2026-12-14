//! DESIGN (bd-2u9x.3). Keep supplied obligations in file order, including choices
//! absent from both histories. A digest binds the input, without attesting its date.
//! Determinism: Exact (ordered identifiers, segment labels and integer deadlines).

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use fmine_core::{ObjectId, hash::sha256, id::PrefixKind};
use fmine_io::forecast::{Journal, prefix, timestamp::verify_rfc3161_with_intermediates};
use fmine_registry::toml_subset::{TomlValue, parse_subset};

use super::{
    Digest32, History, Refusal, clean, integrity, invalid, js, valid_revision, worksheet_input,
};
use crate::forecast::live::decisions::{Registration, Target};
use crate::forecast::live::{TimestampProof, strictly_before};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ObligationList {
    pub path: PathBuf,
    pub pin: Digest32,
    /// DESIGN (bd-2u9x.4). The prefix is in the decision journal. Each retained
    /// link already commits to the exact forecast history it was admitted against.
    pub timestamp: Option<TimestampProof>,
}

const SCHEMA: &str = "fmine.decision-obligations.v1";

pub(super) fn compare(
    list: &ObligationList,
    root: &Path,
    journal: &Journal,
    history: &History,
    registrations: &[Registration],
    markdown: &mut String,
) -> Result<String, Refusal> {
    let pin = list.pin;
    let (text, source) = worksheet_input::read(
        &root.join(&list.path),
        "decision obligations",
        4 * 1024 * 1024,
    )?;
    if source.artifact_sha256 != pin.0 {
        return Err(integrity(
            "decision obligations differ from the supplied SHA-256",
        ));
    }
    let doc = parse_subset(&text).map_err(|e| invalid(e.to_string()))?;
    if !doc.top.is_empty() || doc.rows.is_empty() {
        return Err(invalid("expected one or more [[obligation]] rows only"));
    }

    let head = list
        .timestamp
        .as_ref()
        .map_or(journal.head(), |p| p.prefix_head);
    let sequence = prefix::commitment(journal, head)?.sequence;
    let count =
        usize::try_from(sequence).map_err(|_| integrity("decision prefix exceeds capacity"))?;
    let imprint = sha256(
        format!("{SCHEMA}\ndecision_head={head}\nsequence={sequence}\nobligations_sha256={pin}\n")
            .as_bytes(),
    );
    // DESIGN. Index only the original links verified at each decision prefix.
    // Overlapping cohorts can repeat an ID, distinct forecasts for one target cannot collapse.
    let by_id: BTreeMap<_, _> = registrations.iter().map(|r| (r.id, r)).collect();
    let mut linked = BTreeMap::<_, BTreeSet<ObjectId>>::new();
    for (i, snapshot) in history.snapshots.iter().take(count).enumerate() {
        if let Some(links) = &snapshot.forecasts {
            for id in links.commitments.cohorts.iter().flat_map(|c| &c.members) {
                if let Some(target) = by_id.get(id).and_then(|r| r.target.as_ref()) {
                    linked.entry((i, target)).or_default().insert(*id);
                }
            }
        }
    }
    let mut seen = BTreeSet::new();
    let mut listed = BTreeSet::new();
    let mut rows = Vec::new();
    let mut matched = 0;
    let mut unresolved = 0;
    let mut first_gap = None;
    let mut earliest_cutoff = i64::MAX;
    let mut earliest_publication: Option<i64> = None;
    let _ = writeln!(
        markdown,
        "\n## Supplied obligations\n\nSHA-256 `{pin}`\n\nDecision prefix `{head}` at sequence {sequence}. Timestamp imprint SHA-256 `{imprint}`.\n\n| Source line | Link | Latest event | Retained report SHA-256 |\n|---|---|---|---|"
    );
    for row in &doc.rows {
        let line = row.line;
        let label = |key| match row.get(key).map(|field| &field.value) {
            Some(TomlValue::Str(value)) if clean(value, 256) => Ok(value.as_str()),
            _ => Err(invalid(format!(
                "invalid {key} on obligation at line {line}"
            ))),
        };
        let decision = label("decision_id")?;
        let revision = label("code_revision")?;
        let claim = label("claim_id")?;
        if row.table != "obligation"
            || !valid_revision(revision)
            || !claim
                .parse::<ObjectId>()
                .is_ok_and(|id| id.kind == PrefixKind::Claim)
        {
            return Err(invalid(format!(
                "invalid obligation identity at line {line}"
            )));
        }
        let (target, expected_source) = Target::expected(row)
            .map_err(|_| invalid(format!("invalid forecast target at line {line}")))?;
        // DESIGN. An omitted choice still has a deadline. Later appends cannot
        // repair an omission in a time-proved prefix.
        earliest_cutoff = earliest_cutoff.min(target.cutoff_ns);
        let index = history.ids.get(decision).copied().filter(|&i| i < count);
        let mut candidates = None;
        let mut status = match index.map(|i| (i, &history.snapshots[i])) {
            None => "missing_decision",
            Some((_, s)) if s.code_revision != revision => "revision_mismatch",
            Some((_, s)) if s.claim_id != claim => "claim_mismatch",
            Some((_, s)) if s.forecasts.is_none() => "unlinked",
            Some((i, _)) => {
                candidates = linked.get(&(i, &target));
                match candidates.map(BTreeSet::len) {
                    None => "missing_forecast",
                    Some(1) => "matched",
                    Some(_) => "duplicate_forecast",
                }
            }
        };
        if let Some(i) = index {
            listed.insert(i);
        }
        let registration = candidates
            .filter(|ids| ids.len() == 1)
            .and_then(BTreeSet::first)
            .and_then(|id| by_id.get(id));
        let report = registration.and_then(|r| r.report.as_ref());
        if status == "matched"
            && expected_source.is_some_and(|expected| report.is_none_or(|p| p.source != expected))
        {
            status = "assumption_source_mismatch";
        }
        let event = if status == "matched" {
            let r = registration.ok_or_else(|| integrity("matched forecast is unavailable"))?;
            matched += 1;
            unresolved += usize::from(r.first_published.is_none());
            if let Some(p) = &r.first_published {
                earliest_publication =
                    Some(earliest_publication.map_or(p.available_ns, |t| t.min(p.available_ns)));
            }
            Some(r.status)
        } else {
            first_gap.get_or_insert(line);
            None
        };
        let _ = writeln!(
            markdown,
            "| {line} | {status} | {} | {} |",
            event.unwrap_or("—"),
            report.map_or_else(|| "—".into(), |p| format!("`{}` ({})", p.source, p.lane))
        );
        let evidence = report.map_or_else(String::new, |p| format!(
            r#","report_assumption":{{"source_claim_id":"{}","lane":{},"source_sha256":"{}","input_sha256":"{}","sources_sha256":"{}","transcriptions_sha256":"{}","source_bytes_reverified":false}}"#,
            p.claim, js(&p.lane), p.source, p.input, p.sources, p.transcriptions
        ));
        let ids = candidates
            .into_iter()
            .flatten()
            .map(|id| js(&id.to_string()))
            .collect::<Vec<_>>()
            .join(",");
        if !seen.insert((decision, revision, claim, target)) {
            return Err(invalid(format!("duplicate obligation at line {line}")));
        }
        rows.push(format!(
            r#"{{"source_line":{line},"decision_sequence":{},"status":"{status}","forecast_ids":[{ids}],"latest_event":{}{evidence}}}"#,
            index.map_or_else(|| "null".into(), |i| (i+1).to_string()),
            event.map_or_else(|| "null".into(), js)
        ));
    }
    let total = rows.len();
    let unlisted = count - listed.len();
    let _ = writeln!(
        markdown,
        "\nMatched {matched} of {total} supplied obligations. Unresolved matches {unresolved}. Unlisted decisions {unlisted}."
    );
    let verification = if let Some(request) = &list.timestamp {
        let intermediates = request.intermediates.as_ref().map(|p| root.join(p));
        let proof = verify_rfc3161_with_intermediates(
            &root.join(&request.receipt),
            &root.join(&request.trust_roots),
            imprint,
            intermediates.as_deref(),
        )?;
        let lower = proof.times.lower_utc;
        let upper = proof.times.upper_utc;
        strictly_before(upper, earliest_cutoff, "every declared obligation cutoff")?;
        if let Some(t) = earliest_publication {
            strictly_before(upper, t, "every matched publication")?;
        }
        let roots = proof.trust_roots_sha256;
        let receipt = proof.receipt_sha256;
        let _ = writeln!(
            markdown,
            "\nRFC 3161 verified under caller-selected roots `{roots}`. Receipt SHA-256 `{receipt}`. The signed interval [{lower}, {upper}] in Unix seconds ends before every supplied cutoff and matched publication."
        );
        format!(
            r#"{{"status":"verified","trust_basis":"caller_selected_roots","receipt_sha256":"{receipt}","trust_roots_sha256":"{roots}","lower_seconds":{lower},"upper_seconds":{upper},"earliest_cutoff_ns":"{earliest_cutoff}","earliest_matched_publication_ns":{}}}"#,
            earliest_publication.map_or_else(|| "null".into(), |t| js(&t.to_string()))
        )
    } else {
        "null".to_owned()
    };
    Ok(format!(
        r#","obligations":{{"sha256":"{pin}","timestamp_commitment":{{"schema":"{SCHEMA}","decision_head":"{head}","sequence":{sequence},"imprint_sha256":"{imprint}"}},"timestamp_verification":{verification},"n_obligations":{total},"n_matched":{matched},"n_unresolved_matched":{unresolved},"n_unlisted_decisions":{unlisted},"first_gap_line":{},"rows":[{}]}}"#,
        first_gap.map_or_else(|| "null".into(), |line| line.to_string()),
        rows.join(",")
    ))
}
