//! Synthetic registered-workbook checks through the normal citation command.

#![allow(clippy::expect_used)]

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use fmine_cli::{Envelope, invoke};
use fmine_core::hash::sha256;
use fmine_io::omf::json::{self, Json};
use fmine_public::synthetic::{
    SYNTHETIC_AISC_FILE as BOOK, SYNTHETIC_LATER_STATS_FILE as LATER, write_issuer_workspace,
};

static WORKSPACE: AtomicUsize = AtomicUsize::new(0);

fn fixture() -> (PathBuf, String) {
    let root = std::env::temp_dir().join(format!(
        "fmine-saved-citations-{}-{}",
        std::process::id(),
        WORKSPACE.fetch_add(1, Ordering::Relaxed),
    ));
    write_issuer_workspace(&root).expect("registered synthetic workbooks");
    let bytes = std::fs::read(root.join("corpus").join(BOOK)).expect("original bytes");
    (root, sha256(&bytes).to_hex())
}

fn get<'a>(value: &'a Json, key: &str) -> &'a Json {
    value.get(key).expect(key)
}

fn run(root: &Path, input: &str, options: &[&str]) -> Envelope {
    std::fs::write(root.join("saved.json"), input).expect("write audit payload");
    invoke(
        &options.iter().map(|&word| word.into()).collect::<Vec<_>>(),
        root,
    )
    .0
}

fn document(digest: &str) -> String {
    format!(
        r#"{{
          "sources":[{{"file":"{BOOK}","sha256":"{digest}"}}],
          "printed":{{"v":350,"at":"{BOOK}:Q1 2030!C8","sha256":"{digest}"}},
          "sum":{{"v":250,"rule":"aisc.footing.component_sum","rules_version":"m0-ledger/1",
            "in":["{BOOK}:Q1 2030!C5","{BOOK}:Q1 2030!C6","{BOOK}:Q1 2030!C7"]}},
          "residual":{{"v":100,"rule":"aisc.footing.residual","rules_version":"m0-ledger/1",
            "in":["{BOOK}:Q1 2030!C8","{BOOK}:Q1 2030!C5","{BOOK}:Q1 2030!C6","{BOOK}:Q1 2030!C7"]}}
        }}"#,
    )
}

fn payload(envelope: &Envelope) -> Json {
    json::parse(envelope.payload_json.as_bytes()).expect("JSON receipt")
}

const ISSUER: &[&str] = &["check", "citations", "saved.json", "--issuer", "synthetic"];
const STRUCTURE: &[&str] = &["check", "citations", "saved.json"];

#[test]
fn issuer_statistics_replay_their_cited_populations_and_sequence_positions() {
    let (root, _) = fixture();
    let report = invoke(
        &["assure", "public", "--issuer", "synthetic"].map(str::to_owned),
        &root,
    )
    .0;
    assert_eq!(report.exit_code, 0, "{}", report.to_json());
    let data = payload(&report);
    let fragment = |start: &str, end: &str| {
        report
            .payload_json
            .split_once(start)
            .expect(start)
            .1
            .split_once(end)
            .expect(end)
            .0
    };
    let sources = fragment(r#","sources":"#, r#","extraction":"#);
    let aisc = fragment(r#","issuer_consistency":"#, r#","mine_stats_vintages":"#);
    let mine = fragment(r#","mine_stats_identities":"#, r#","mine_stats_claims":"#);
    let records = fragment(
        r#""mine_stats_ledger":{"construction":"rounded_once","records":"#,
        "],",
    );
    let instances = fragment(r#"]},"instances":"#, r#","one_cell_cos":"#);
    let excerpt = format!(
        r#"{{"sources":{sources},"issuer_consistency":{aisc},"mine_stats_identities":{mine},"instances":{instances},"mine_stats_ledger":{{"records":{records}]}}}}"#
    );
    let aisc_all = get(
        get(get(&data, "issuer_consistency"), "within_vintage"),
        "all_files",
    );
    let footing = |family| get(get(get(aisc_all, family), "n"), "v").u64();
    assert_eq!(footing("tcc_footing"), footing("aisc_footing"));
    assert!(footing("tcc_footing").is_some_and(|n| n > 0));
    let state = get(get(get(aisc_all, "tcc_footing"), "states"), "i");
    let lower = &get(state, "cp95").as_array().expect("interval")[0];
    let Json::Number(decimal) = get(lower, "v") else {
        panic!("expected numeric lower endpoint");
    };
    let fraction = decimal.strip_prefix("0.").expect("interior lower endpoint");
    let digits = fraction.trim_start_matches('0');
    assert!(!digits.is_empty());
    let interval = |v: &str| {
        let family = "/issuer_consistency/within_vintage/all_files/tcc_footing";
        format!(
            r#"{{"v":{v},"rule":"consistency.cp95_lower","rules_version":"m0-ledger/1","in":["{family}/states/i/n","{family}/n"]}}"#
        )
    };
    let original_endpoint = interval(decimal);
    let exponent = interval(&format!("{digits}e-{}", fraction.len()));
    let altered = interval(&format!("{digits}1e-{}", fraction.len() + 1));
    let respelled = excerpt.replacen(&original_endpoint, &exponent, 1);
    assert_ne!(respelled, excerpt);

    for mode in [STRUCTURE, ISSUER] {
        let good = run(&root, &excerpt, mode);
        assert_eq!(good.exit_code, 0, "{}", good.to_json());
        let equivalent = run(&root, &respelled, mode);
        assert_eq!(equivalent.exit_code, 0, "{}", equivalent.to_json());
        for (from, to, path, kind) in [
            (
                original_endpoint.as_str(),
                altered.as_str(),
                "$.issuer_consistency.within_vintage.all_files.tcc_footing.states.i.cp95[0].v",
                "consistency_projection_mismatch",
            ),
            (
                r#""of":"instances[family=tcc_footing]""#,
                r#""of":"instances[family=aisc_footing]""#,
                "$.issuer_consistency.within_vintage.all_files.tcc_footing.n.of",
                "consistency_projection_mismatch",
            ),
            (
                r#""in":["/issuer_consistency/within_vintage/all_files/tcc_footing/states/i/n""#,
                r#""in":["/issuer_consistency/within_vintage/all_files/tcc_footing/states/ii/n""#,
                "$.issuer_consistency.within_vintage.all_files.tcc_footing.states.i.rate.in[0]",
                "consistency_projection_mismatch",
            ),
            (
                r#""from":"/sequence/0""#,
                r#""from":"/sequence/1""#,
                "$.issuer_consistency.transitions[0].steps[0].from",
                "invalid_consistency_reference",
            ),
            (
                r#""of":"mine_stats_ledger.records[family=ownership]""#,
                r#""of":"mine_stats_ledger.records[family=ownership,state=i]""#,
                "$.issuer_consistency.mine_stats_identities.within_vintage.all_files.ownership.n.of",
                "consistency_projection_mismatch",
            ),
        ] {
            let edited = excerpt.replacen(from, to, 1);
            assert_ne!(edited, excerpt, "{from}");
            let refusal = run(&root, &edited, mode);
            assert_eq!(refusal.exit_code, 8, "{}", refusal.to_json());
            assert_eq!(
                refusal.refusal.as_ref().expect("refusal").code,
                "FMINE-REF-508"
            );
            assert!(
                get(&payload(&refusal), "findings")
                    .as_array()
                    .expect("findings")
                    .iter()
                    .any(|item| get(item, "path").as_str() == Some(path)
                        && get(item, "kind").as_str() == Some(kind)),
                "{}",
                refusal.to_json()
            );
        }
    }
}

#[test]
fn emitted_scoped_counts_reconcile_source_records_and_failures() {
    let (root, _) = fixture();
    let envelope = invoke(
        &[
            "assure".into(),
            "public".into(),
            "--issuer".into(),
            "synthetic".into(),
        ],
        &root,
    )
    .0;
    assert_eq!(envelope.exit_code, 0, "{}", envelope.to_json());
    let data = payload(&envelope);
    let one_cell = get(&data, "one_cell_cos");
    let hidden = get(&data, "hidden_scope");
    let records = get(one_cell, "records")
        .as_array()
        .expect("checked columns");
    assert_eq!(records.len(), 11);
    assert_eq!(
        get(hidden, "records")
            .as_array()
            .expect("hidden identities")
            .len(),
        5
    );
    for (scope, field, expected) in [
        (one_cell, "columns", 11),
        (one_cell, "pass", 7),
        (one_cell, "fail", 1),
        (one_cell, "refused", 3),
        (hidden, "aisc_tables", 1),
        (hidden, "instances", 5),
        (hidden, "unregistered_headers", 0),
        (hidden, "table_refusals", 0),
        (get(hidden, "by_state"), "iii", 1),
        (get(hidden, "by_state"), "v", 0),
    ] {
        let cited = get(scope, field);
        assert_eq!(get(cited, "v").u64(), Some(expected), "{field}");
        assert_eq!(get(cited, "rule").as_str(), Some("report.record_count"));
    }
    let (_, sources) = envelope
        .payload_json
        .split_once(r#","sources":"#)
        .expect("sources");
    let (sources, _) = sources
        .split_once(r#","extraction":"#)
        .expect("end of sources");
    let (_, scopes) = envelope
        .payload_json
        .split_once(r#","one_cell_cos":"#)
        .expect("diagnostics");
    let (scopes, _) = scopes
        .split_once(r#","construction_discovery":"#)
        .expect("end of diagnostics");
    let (before_exceptions, exceptions) = scopes
        .split_once(r#","exceptions":"#)
        .expect("hidden exceptions");
    let (_, remaining_counts) = exceptions
        .split_once(r#","unregistered_headers":"#)
        .expect("remaining hidden counts");
    let excerpt = format!(
        r#"{{"sources":{sources},"one_cell_cos":{before_exceptions},"unregistered_headers":{remaining_counts}}}"#
    );
    let first_column = get(&records[0], "column").as_str().expect("first column");
    let second_column = get(&records[1], "column").as_str().expect("second column");
    let subject = get(&records[1], "subject").as_str().expect("subject");
    let state = get(&records[1], "state").as_str().expect("state");
    let duplicate_from =
        format!(r#""column":"{second_column}","subject":"{subject}","state":"{state}""#);
    let duplicate_to =
        format!(r#""column":"{first_column}","subject":"{subject}","state":"{state}""#);
    let moved_to_hidden = excerpt.replacen(
        &format!(r#""sheet":"Q1 2030","column":"{first_column}""#),
        &format!(r#""sheet":"Q4 2029","column":"{first_column}""#),
        1,
    );
    assert_ne!(moved_to_hidden, excerpt);
    assert_eq!(run(&root, &moved_to_hidden, STRUCTURE).exit_code, 0);
    let refused = run(&root, &moved_to_hidden, ISSUER);
    assert_eq!(refused.exit_code, 8, "{}", refused.to_json());
    assert_eq!(
        refused.refusal.as_ref().expect("refusal").code,
        "FMINE-REF-508"
    );
    assert!(
        get(&payload(&refused), "findings")
            .as_array()
            .expect("findings")
            .iter()
            .any(|item| {
                get(item, "path").as_str() == Some("$.one_cell_cos.records[0].sheet")
                    && get(item, "kind").as_str() == Some("diagnostic_sheet_scope_mismatch")
            })
    );
    for mode in [STRUCTURE, ISSUER] {
        let good = run(&root, &excerpt, mode);
        assert_eq!(good.exit_code, 0, "{}", good.to_json());
        for (from, to, path, kind) in [
            (
                r#""fail":{"v":1"#,
                r#""fail":{"v":2"#,
                "$.one_cell_cos.fail.v",
                "count_mismatch",
            ),
            (
                r#""of":"hidden_scope.table_refusal_records""#,
                r#""of":"hidden_scope.unregistered_header_records""#,
                "$.hidden_scope.table_refusals",
                "invalid_count_scope",
            ),
            (
                r#""column":"L","subject":"Site I","basis":"3/4""#,
                r#""column":"C","subject":"Site I","basis":"3/4""#,
                "$.one_cell_cos.failing",
                "invalid_one_cell_failures",
            ),
            (
                &duplicate_from,
                &duplicate_to,
                "$.one_cell_cos.columns.of",
                "invalid_count_selector",
            ),
            (
                r#""sheet":"Q4 2029","cell":"B8","family":"tcc_footing","state":"iii""#,
                r#""sheet":"Q1 2030","cell":"B8","family":"tcc_footing","state":"iii""#,
                "$.hidden_scope.instances.of",
                "invalid_count_selector",
            ),
            (
                r#""scope":"sheet not displayed to readers","counted":false"#,
                r#""scope":"sheet not displayed to readers","counted":true"#,
                "$.hidden_scope",
                "invalid_hidden_scope",
            ),
        ] {
            let edited = excerpt.replacen(from, to, 1);
            assert_ne!(edited, excerpt, "{from}");
            let refused = run(&root, &edited, mode);
            assert_eq!(refused.exit_code, 8, "{}", refused.to_json());
            assert_eq!(
                refused.refusal.as_ref().expect("refusal").code,
                "FMINE-REF-508"
            );
            assert!(
                get(&payload(&refused), "findings")
                    .as_array()
                    .expect("findings")
                    .iter()
                    .any(|item| {
                        get(item, "path").as_str() == Some(path)
                            && get(item, "kind").as_str() == Some(kind)
                    }),
                "{}",
                refused.to_json()
            );
        }
    }
}

#[test]
fn cited_rounding_counts_reconcile_their_own_instance_populations() {
    let (root, digest) = fixture();
    let document = format!(
        r#"{{
        "sources":[{{"file":"{BOOK}","sha256":"{digest}"}}],
        "instances":[
            {{"at":"{BOOK}:Q1 2030!A1","family":"tcc_footing","state":"i","alternate_consistent":true,"relaxation_only":false}},
            {{"at":"{BOOK}:Q1 2030!B2","family":"aisc_footing","state":"iii","alternate_consistent":true,"relaxation_only":false}},
            {{"at":"{BOOK}:Q1 2030!C3","family":"cos_per_oz","state":"i","alternate_consistent":true,"relaxation_only":true}},
            {{"at":"{BOOK}:Q1 2030!D4","family":"tcc_per_oz","state":"i","alternate_consistent":true,"relaxation_only":false}},
            {{"at":"{BOOK}:Q1 2030!E5","family":"aisc_per_oz","state":"ii","alternate_consistent":null,"relaxation_only":false}},
            {{"at":"{BOOK}:Q1 2030!F6","family":"aisc_per_oz","state":"iv","alternate_consistent":null,"relaxation_only":false}}
        ],
        "identity_ledger":{{
            "alternate_construction":{{"scored":false,"construction":"rounded_once",
                "footing_consistent":{{"v":2,"rule":"ledger.instance_count","rules_version":"m0-ledger/1",
                    "of":"instances[alternate_consistent=true,kind=footing]"}},
                "rate_consistent_of_declared_consistent":{{"v":2,"rule":"ledger.instance_count","rules_version":"m0-ledger/1",
                    "of":"instances[alternate_consistent=true,kind=rate,state=i]"}}
            }},
            "relaxation_only":{{"v":1,"rule":"ledger.instance_count","rules_version":"m0-ledger/1","of":"instances[relaxation_only=true]"}}
        }}
    }}"#
    );
    for mode in [STRUCTURE, ISSUER] {
        let valid = run(&root, &document, mode);
        assert_eq!(valid.exit_code, 0, "{}", valid.to_json());
        for (from, to, path, kind) in [
            (
                r#""v":2"#,
                r#""v":3"#,
                "$.identity_ledger.alternate_construction.footing_consistent.v",
                "count_mismatch",
            ),
            (
                "instances[alternate_consistent=true,kind=footing]",
                "instances[alternate_consistent=true,kind=rate,state=i]",
                "$.identity_ledger.alternate_construction.footing_consistent",
                "invalid_count_scope",
            ),
            (
                r#""state":"iv","alternate_consistent":null"#,
                r#""state":"iv","alternate_consistent":true"#,
                "$.identity_ledger.alternate_construction.rate_consistent_of_declared_consistent.of",
                "invalid_count_selector",
            ),
            (
                r#""state":"iii","alternate_consistent":true,"relaxation_only":false"#,
                r#""state":"iii","alternate_consistent":true,"relaxation_only":true"#,
                "$.identity_ledger.relaxation_only.of",
                "invalid_count_selector",
            ),
            (
                r#""scored":false"#,
                r#""scored":true"#,
                "$.identity_ledger.alternate_construction",
                "invalid_rounding_construction",
            ),
        ] {
            let edited = document.replacen(from, to, 1);
            assert_ne!(edited, document);
            let refused = run(&root, &edited, mode);
            assert_eq!(refused.exit_code, 8, "{}", refused.to_json());
            assert_eq!(
                refused.refusal.as_ref().expect("refusal").code,
                "FMINE-REF-508"
            );
            let explanation = payload(&refused);
            assert!(
                get(&explanation, "findings")
                    .as_array()
                    .expect("findings")
                    .iter()
                    .any(|item| {
                        get(item, "path").as_str() == Some(path)
                            && get(item, "kind").as_str() == Some(kind)
                    }),
                "{}",
                refused.to_json()
            );
        }
    }
}

#[test]
fn saved_group_counts_bind_their_own_visible_identity_members() {
    let (root, digest) = fixture();
    let document = format!(
        r#"{{
        "sources":[{{"file":"{BOOK}","sha256":"{digest}"}}],
        "instances":[
            {{"at":"{BOOK}:Q1 2030!C8","family":"tcc_footing","state":"v"}},
            {{"at":"{BOOK}:Q1 2030!D16","family":"aisc_per_oz","state":"np"}}
        ],
        "identity_ledger":{{
            "refused":[{{"count":{{"v":1,"rule":"ledger.instance_count","rules_version":"m0-ledger/1",
                "of":"identity_ledger.refused[0].instances"}},"instances":["{BOOK}:Q1 2030!C8:tcc_footing"]}}],
            "not_published":[{{"count":{{"v":1,"rule":"ledger.instance_count","rules_version":"m0-ledger/1",
                "of":"identity_ledger.not_published[0].instances"}},"instances":["{BOOK}:Q1 2030!D16:aisc_per_oz"]}}]
        }}
    }}"#
    );
    for mode in [STRUCTURE, ISSUER] {
        let valid = run(&root, &document, mode);
        assert_eq!(valid.exit_code, 0, "{}", valid.to_json());
        for (from, to, path, kind) in [
            (
                r#""v":1"#,
                r#""v":2"#,
                "$.identity_ledger.refused[0].count.v",
                "count_mismatch",
            ),
            (
                "identity_ledger.not_published[0].instances",
                "identity_ledger.refused[0].instances",
                "$.identity_ledger.not_published[0].count",
                "invalid_count_scope",
            ),
            (
                "!D16:aisc_per_oz",
                "!C8:tcc_footing",
                "$.identity_ledger.not_published",
                "identity_group_membership_mismatch",
            ),
        ] {
            let edited = document.replacen(from, to, 1);
            assert_ne!(edited, document);
            let refused = run(&root, &edited, mode);
            assert_eq!(refused.exit_code, 8, "{}", refused.to_json());
            assert_eq!(
                refused.refusal.as_ref().expect("refusal").code,
                "FMINE-REF-508"
            );
            let explanation = payload(&refused);
            assert!(
                get(&explanation, "findings")
                    .as_array()
                    .expect("findings")
                    .iter()
                    .any(|item| {
                        get(item, "path").as_str() == Some(path)
                            && get(item, "kind").as_str() == Some(kind)
                    }),
                "{}",
                refused.to_json()
            );
        }
    }
}

#[test]
fn emitted_census_counts_replay_against_registered_workbooks() {
    let (root, digest) = fixture();
    let envelope = invoke(
        &[
            "assure".into(),
            "public".into(),
            "--issuer".into(),
            "synthetic".into(),
        ],
        &root,
    )
    .0;
    assert_eq!(envelope.exit_code, 0, "{}", envelope.to_json());
    let (_, census) = envelope
        .payload_json
        .split_once(r#","sources":"#)
        .expect("source section");
    let (census, _) = census
        .split_once(r#","mine_stats":"#)
        .expect("end of extraction");
    let excerpt = format!(r#"{{"sources":{census}}}"#);
    let data = json::parse(excerpt.as_bytes()).expect("census JSON");
    let sources = get(&data, "sources").as_array().expect("source rows");
    assert_eq!(sources.len(), 3);
    let book_index = sources
        .iter()
        .position(|row| get(row, "file").as_str() == Some(BOOK))
        .expect("AISC source");
    let book = &sources[book_index];
    assert_eq!(get(book, "sha256").as_str(), Some(digest.as_str()));
    let counts = get(&data, "extraction");
    let bytes = std::fs::metadata(root.join("corpus").join(BOOK))
        .expect("workbook bytes")
        .len();
    for (count, expected) in [
        (get(book, "bytes"), bytes),
        (get(book, "hidden_sheets"), 2),
        (get(book, "visible_sheets"), 1),
        (get(counts, "workbooks"), 3),
        (get(counts, "visible_sheets"), 4),
    ] {
        assert_eq!(get(count, "v").u64(), Some(expected));
    }
    let verified = run(&root, &excerpt, ISSUER);
    assert_eq!(verified.exit_code, 0, "{}", verified.to_json());
    let receipt = payload(&verified);
    assert_eq!(
        get(
            get(&receipt, "workbook_verification"),
            "matching_derivations"
        )
        .u64(),
        Some(27)
    );

    let file_selector = format!("file:{BOOK}@{digest}");
    let visible = |v, of: &str| {
        format!(
            r#"{{"v":{v},"rule":"io.census.visible_sheets","rules_version":"m0-ledger/1","of":"{of}"}}"#
        )
    };
    let forged = excerpt
        .replacen(&visible(1, &file_selector), &visible(2, &file_selector), 1)
        .replacen(&visible(4, "sources"), &visible(5, "sources"), 1);
    assert_ne!(forged, excerpt);
    assert_eq!(run(&root, &forged, STRUCTURE).exit_code, 0);
    let refused = run(&root, &forged, ISSUER);
    assert_eq!(refused.exit_code, 8, "{}", refused.to_json());
    assert_eq!(
        refused.refusal.as_ref().expect("refusal").code,
        "FMINE-REF-508"
    );
    let rejected_path = format!("$.sources[{book_index}].visible_sheets.v");
    let findings = payload(&refused);
    assert!(
        get(&findings, "findings")
            .as_array()
            .expect("findings")
            .iter()
            .any(|finding| {
                get(finding, "path").as_str() == Some(rejected_path.as_str())
                    && get(finding, "kind").as_str() == Some("count_mismatch")
            })
    );

    let later = sources
        .iter()
        .find(|row| get(row, "file").as_str() == Some(LATER))
        .expect("later source");
    let same_count_from_another_book = get(get(later, "visible_sheets"), "of")
        .as_str()
        .expect("later selector");
    assert_eq!(get(get(later, "visible_sheets"), "v").u64(), Some(1));
    let swapped = excerpt.replacen(
        &visible(1, &file_selector),
        &visible(1, same_count_from_another_book),
        1,
    );
    assert_ne!(swapped, excerpt);
    let refused = run(&root, &swapped, STRUCTURE);
    assert_eq!(refused.exit_code, 8, "{}", refused.to_json());
    let findings = payload(&refused);
    let rejected_path = format!("$.sources[{book_index}].visible_sheets");
    assert!(
        get(&findings, "findings")
            .as_array()
            .expect("findings")
            .iter()
            .any(|finding| {
                get(finding, "path").as_str() == Some(rejected_path.as_str())
                    && get(finding, "kind").as_str() == Some("invalid_count_scope")
            })
    );
}

#[test]
fn exact_workbook_citations_and_equations_replay() {
    let (root, digest) = fixture();
    let text = document(&digest);
    let original = run(&root, &text, ISSUER);
    assert_eq!(original.exit_code, 0, "{}", original.to_json());
    let receipt = payload(&original);
    let verification = get(&receipt, "workbook_verification");
    assert_eq!(get(verification, "matching_cell_values").u64(), Some(1));
    assert_eq!(get(verification, "matching_derivations").u64(), Some(2));
    assert_eq!(
        get(verification, "workbooks")
            .as_array()
            .expect("files")
            .len(),
        1
    );
    assert_eq!(
        get(get(&receipt, "input"), "sha256").as_str(),
        Some(sha256(text.as_bytes()).to_hex().as_str()),
    );
    assert_eq!(
        run(
            &root,
            &text,
            &["check", "citations", "--issuer", "synthetic", "saved.json"]
        ),
        original
    );
    let structure = run(&root, &text, STRUCTURE);
    assert_eq!(structure.exit_code, 0, "{}", structure.to_json());
    assert_eq!(
        get(&payload(&structure), "workbook_verification"),
        &Json::Null
    );
}

#[test]
fn report_sized_envelopes_are_audited_and_oversized_files_refused() {
    let (root, digest) = fixture();
    let mut envelope = " ".repeat(32 * 1024 * 1024);
    envelope.push_str(r#"{"schema_version":"fmine.env.v1","payload":"#);
    envelope.push_str(&document(&digest));
    envelope.push('}');
    let checked = run(&root, &envelope, ISSUER);
    assert_eq!(checked.exit_code, 0, "{}", checked.to_json());
    let receipt = payload(&checked);
    let verification = get(&receipt, "workbook_verification");
    assert_eq!(get(verification, "matching_cell_values").u64(), Some(1));
    assert_eq!(get(verification, "matching_derivations").u64(), Some(2));

    let original = r#""v":100"#;
    let start = envelope.rfind(original).expect("residual value");
    envelope.replace_range(start..start + original.len(), r#""v":101"#);
    let checked = run(&root, &envelope, ISSUER);
    assert_eq!(checked.exit_code, 8, "{}", checked.to_json());
    let receipt = payload(&checked);
    let findings = get(&receipt, "findings").as_array().expect("findings");
    assert_eq!(findings.len(), 1);
    assert_eq!(
        get(&findings[0], "path").as_str(),
        Some("$.payload.residual.v")
    );
    assert_eq!(
        get(&findings[0], "kind").as_str(),
        Some("derived_value_mismatch")
    );

    std::fs::File::create(root.join("saved.json"))
        .expect("create oversized input")
        .set_len(128 * 1024 * 1024 + 1)
        .expect("set oversized file length");
    let checked = invoke(
        &ISSUER
            .iter()
            .map(|&word| word.to_owned())
            .collect::<Vec<_>>(),
        &root,
    )
    .0;
    assert_eq!(checked.exit_code, 5, "{}", checked.to_json());
    let refusal = checked.refusal.expect("oversized input refusal");
    assert_eq!(refusal.code, "FMINE-REF-506");
    assert!(refusal.what.contains("128 MiB"));
}

#[test]
fn altered_numbers_and_arithmetic_retain_exact_paths() {
    let (root, digest) = fixture();
    let original = document(&digest);
    for (from, to, path, kind) in [
        (
            "\"v\":350",
            "\"v\":351",
            "$.printed.v",
            "source_value_mismatch",
        ),
        (
            "\"v\":250",
            "\"v\":251",
            "$.sum.v",
            "derived_value_mismatch",
        ),
        (
            "\"v\":100",
            "\"v\":99",
            "$.residual.v",
            "derived_value_mismatch",
        ),
        (
            "Q1 2030!C8\",\"sha256",
            "Q1 2030!ZZ999\",\"sha256",
            "$.printed.at",
            "missing_source_cell",
        ),
    ] {
        let edited = original.replacen(from, to, 1);
        assert_ne!(edited, original);
        assert_eq!(run(&root, &edited, STRUCTURE).exit_code, 0);
        let refused = run(&root, &edited, ISSUER);
        assert_eq!(refused.exit_code, 8, "{}", refused.to_json());
        assert_eq!(
            refused.refusal.as_ref().expect("refusal").code,
            "FMINE-REF-508"
        );
        let findings = payload(&refused);
        let finding = &get(&findings, "findings").as_array().expect("findings")[0];
        assert_eq!(get(finding, "path").as_str(), Some(path));
        assert_eq!(get(finding, "kind").as_str(), Some(kind));
    }
}

#[test]
fn mismatched_claimed_digest_disqualifies_the_submitted_sources() {
    let (root, digest) = fixture();
    let original = document(&digest);
    let false_digest = "b".repeat(64);
    let forged = original.replace(&digest, &false_digest);
    assert_eq!(run(&root, &forged, STRUCTURE).exit_code, 0);
    let refused = run(&root, &forged, ISSUER);
    assert_eq!(refused.exit_code, 8);
    assert!(
        refused
            .payload_json
            .contains(r#""path":"$.sources[0].sha256","kind":"registered_digest_mismatch""#)
    );
    let receipt = payload(&refused);
    let verification = get(&receipt, "workbook_verification");
    assert_eq!(get(verification, "matching_cell_values").u64(), Some(0));
    assert_eq!(get(verification, "matching_derivations").u64(), Some(0));

    let workbook = root.join("corpus").join(BOOK);
    let mut changed = std::fs::read(&workbook).expect("fixture bytes");
    changed[0] ^= 1;
    std::fs::write(workbook, changed).expect("alter only synthetic workbook bytes");
    let refusal = run(&root, &original, ISSUER)
        .refusal
        .expect("source mismatch");
    assert_eq!(refusal.code, "FMINE-REF-505");
    assert!(refusal.what.contains(BOOK));
}

#[test]
fn selection_and_invalid_payloads_have_clear_refusals() {
    let (root, _) = fixture();
    for text in ["null", "{", "{\"v\":1,\"v\":2}"] {
        let refused = run(&root, text, STRUCTURE);
        assert_eq!(refused.exit_code, 8);
        assert_eq!(refused.refusal.expect("refusal").code, "FMINE-REF-508");
    }
    for args in [
        vec!["check", "citations", "--issuer", "synthetic"],
        vec![
            "check",
            "citations",
            "saved.json",
            "--issuer",
            "../synthetic",
        ],
        vec![
            "check",
            "citations",
            "saved.json",
            "--issuer",
            "synthetic",
            "--issuer",
            "synthetic",
        ],
    ] {
        let refused = run(&root, "{}", &args);
        assert_eq!(refused.verb, "check citations");
        assert_eq!(refused.exit_code, 2, "{}", refused.to_json());
    }
    let docs = invoke(&["robot-docs".into()], &root).0;
    let doc = payload(&docs);
    assert!(get(&doc, "citation_check").get("command").is_some());
    let spec = fmine_cli::verb_catalog::VERB_CATALOG
        .iter()
        .find(|spec| spec.path == "check citations")
        .expect("registered verb");
    assert!(!spec.mutates_authority);
    assert!(docs.payload_json.contains(r#""check citations""#));
}

#[test]
fn streaming_ndjson_verifies_records_and_catches_planted_faults() {
    let (root, digest) = fixture();
    let one_line = document(&digest).replace('\n', " ");
    let valid_stream = format!("{one_line}\n\n{one_line}\r\n");
    let valid_path = root.join("stream_ok.ndjson");
    std::fs::write(&valid_path, &valid_stream).expect("write valid ndjson");

    let ok_env = invoke(
        &[
            "check".into(),
            "citations".into(),
            "stream_ok.ndjson".into(),
            "--issuer".into(),
            "synthetic".into(),
            "--ndjson".into(),
        ],
        &root,
    )
    .0;
    assert_eq!(ok_env.exit_code, 0, "{}", ok_env.to_json());
    let body = payload(&ok_env);
    assert_eq!(
        get(&body, "schema").as_str(),
        Some("fmine.citation-check.ndjson.v1")
    );
    assert_eq!(get(get(&body, "stream"), "records").u64(), Some(2));
    assert_eq!(
        get(get(&body, "stream"), "bytes").u64(),
        Some(valid_stream.len() as u64)
    );
    assert_eq!(get(&body, "valid").as_bool(), Some(true));
    assert!(
        get(get(&body, "workbook_verification"), "matching_cell_values")
            .u64()
            .unwrap_or(0)
            >= 2
    );

    // Planted uncited numeric leaf on line 2 and malformed JSON on line 3.
    let bad_stream = format!("{one_line}\n{{\"sources\":[],\"rogue\":42}}\n{{broken\n");
    std::fs::write(root.join("stream_bad.ndjson"), &bad_stream).expect("write bad ndjson");
    let bad_env = invoke(
        &[
            "check".into(),
            "citations".into(),
            "stream_bad.ndjson".into(),
            "--ndjson".into(),
        ],
        &root,
    )
    .0;
    assert_eq!(bad_env.exit_code, 8);
    assert_eq!(
        bad_env.refusal.as_ref().expect("refusal").code,
        "FMINE-REF-508"
    );
    assert!(
        bad_env
            .payload_json
            .contains(r#""path":"line[2]:$.rogue","kind":"uncited_number""#),
        "{}",
        bad_env.payload_json
    );
    assert!(
        bad_env
            .payload_json
            .contains(r#""path":"line[3]:$","kind":"malformed_json""#),
        "{}",
        bad_env.payload_json
    );

    // Empty stream refuses FMINE-REF-508; duplicate --ndjson is usage error exit 2.
    std::fs::write(root.join("empty.ndjson"), "  \n\n").expect("write empty");
    let empty_env = invoke(
        &[
            "check".into(),
            "citations".into(),
            "empty.ndjson".into(),
            "--ndjson".into(),
        ],
        &root,
    )
    .0;
    assert_eq!(empty_env.exit_code, 8);
    assert!(empty_env.payload_json.contains("empty_stream"));
    let dup_env = invoke(
        &[
            "check".into(),
            "citations".into(),
            "stream_ok.ndjson".into(),
            "--ndjson".into(),
            "--ndjson".into(),
        ],
        &root,
    )
    .0;
    assert_eq!(dup_env.exit_code, 2);

    // Salted workspace marker refuses before missing-file FMINE-REF-506 when --issuer is set.
    let salted_root = root.join("salted-ws");
    std::fs::create_dir_all(&salted_root).expect("mkdir salted");
    std::fs::write(
        salted_root.join("review-packet.toml"),
        "packet = \"salted\"\n",
    )
    .expect("write salted marker");
    let salted_env = invoke(
        &[
            "check".into(),
            "citations".into(),
            "does-not-exist.ndjson".into(),
            "--issuer".into(),
            "synthetic".into(),
            "--ndjson".into(),
        ],
        &salted_root,
    )
    .0;
    let salted_ref = salted_env.refusal.as_ref().expect("salted refusal");
    assert_eq!(salted_ref.code, "FMINE-REF-301", "{salted_ref:?}");
}

#[test]
fn streaming_ndjson_handles_over_128mib_stream_and_rejects_oversized_line() {
    use std::io::{self, BufReader, Read};

    struct RepeatLines {
        line: Vec<u8>,
        pos: usize,
        remaining: usize,
    }
    impl Read for RepeatLines {
        fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
            if self.remaining == 0 {
                return Ok(0);
            }
            let avail = &self.line[self.pos..];
            let n = avail.len().min(out.len());
            out[..n].copy_from_slice(&avail[..n]);
            self.pos += n;
            if self.pos == self.line.len() {
                self.pos = 0;
                self.remaining -= 1;
            }
            Ok(n)
        }
    }

    // Stream > 130 MiB (past MAX_CITATION_JSON_BYTES = 128 MiB) using a tiny 1 KiB repeated JSON line.
    let pad = "a".repeat(1000);
    let line = format!("{{\"sources\":[],\"note\":\"{pad}\"}}\n").into_bytes();
    let count = (fmine_public::citation::MAX_CITATION_JSON_BYTES / line.len()) + 3_000;
    let total_expected = (line.len() * count) as u64;
    assert!(total_expected > fmine_public::citation::MAX_CITATION_JSON_BYTES as u64);

    let audit = fmine_public::citation::audit_citations_ndjson_reader(
        BufReader::new(RepeatLines {
            line,
            pos: 0,
            remaining: count,
        }),
        None,
    )
    .expect("over-128 MiB stream must succeed in bounded memory");
    assert_eq!(audit.records, count);
    assert_eq!(audit.bytes, total_expected);
    assert!(audit.findings.is_empty(), "{:?}", audit.findings);

    // Oversized single line (> MAX_CITATION_NDJSON_LINE_BYTES) is rejected without allocating the line.
    let over = fmine_public::citation::MAX_CITATION_NDJSON_LINE_BYTES + 128;
    struct OversizedLine {
        left: usize,
        done_nl: bool,
    }
    impl Read for OversizedLine {
        fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
            if self.left > 0 {
                let n = self.left.min(out.len());
                out[..n].fill(b' ');
                self.left -= n;
                return Ok(n);
            }
            if !self.done_nl && !out.is_empty() {
                out[0] = b'\n';
                self.done_nl = true;
                return Ok(1);
            }
            Ok(0)
        }
    }
    let bad = fmine_public::citation::audit_citations_ndjson_reader(
        BufReader::new(OversizedLine {
            left: over,
            done_nl: false,
        }),
        None,
    )
    .expect("oversized line returns finding");
    assert_eq!(bad.findings.len(), 1);
    assert_eq!(bad.findings[0].path, "line[1]:$");
    assert_eq!(bad.findings[0].kind, "line_too_large");

    // Exact MAX_CITATION_NDJSON_LINE_BYTES JSON payload + CRLF (including split `\r` | `\n` across
    // fill_buf boundaries) must succeed, while + `\r\r\n` and + `\r<EOF>` must refuse as line_too_large.
    let limit = fmine_public::citation::MAX_CITATION_NDJSON_LINE_BYTES;
    let prefix = b"{\"sources\":[],\"note\":\"";
    let suffix = b"\"}";
    let pad_len = limit - prefix.len() - suffix.len();
    let mut exact_json = Vec::with_capacity(limit + 3);
    exact_json.extend_from_slice(prefix);
    exact_json.resize(prefix.len() + pad_len, b'x');
    exact_json.extend_from_slice(suffix);
    assert_eq!(exact_json.len(), limit);

    struct SplitReader {
        chunks: Vec<Vec<u8>>,
        idx: usize,
        offset: usize,
        interrupt_once: bool,
    }
    impl Read for SplitReader {
        fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
            if self.interrupt_once {
                self.interrupt_once = false;
                return Err(io::Error::new(io::ErrorKind::Interrupted, "EINTR"));
            }
            while self.idx < self.chunks.len() && self.offset >= self.chunks[self.idx].len() {
                self.idx += 1;
                self.offset = 0;
            }
            if self.idx >= self.chunks.len() {
                return Ok(0);
            }
            let c = &self.chunks[self.idx][self.offset..];
            let n = c.len().min(out.len());
            out[..n].copy_from_slice(&c[..n]);
            self.offset += n;
            Ok(n)
        }
    }
    let mut with_cr = exact_json.clone();
    with_cr.push(b'\r');
    let ok_split = fmine_public::citation::audit_citations_ndjson_reader(
        BufReader::with_capacity(
            64 * 1024,
            SplitReader {
                chunks: vec![with_cr.clone(), b"\n".to_vec()],
                idx: 0,
                offset: 0,
                interrupt_once: true,
            },
        ),
        None,
    )
    .expect("exact-limit split CRLF with EINTR retries cleanly");
    assert!(ok_split.findings.is_empty(), "{:?}", ok_split.findings);
    assert_eq!(ok_split.records, 1);

    // Double CR before LF (`[limit]\r\r\n`) and lone CR at EOF (`[limit]\r`) exceed limit by 1 byte.
    for tail in [b"\r\n".as_slice(), b"".as_slice()] {
        let rej = fmine_public::citation::audit_citations_ndjson_reader(
            BufReader::with_capacity(
                64 * 1024,
                SplitReader {
                    chunks: vec![with_cr.clone(), tail.to_vec()],
                    idx: 0,
                    offset: 0,
                    interrupt_once: false,
                },
            ),
            None,
        )
        .expect("oversized CR tail returns finding");
        assert_eq!(rej.findings.len(), 1, "{:?}", rej.findings);
        assert_eq!(rej.findings[0].kind, "line_too_large");
    }

    // Numeric line ordering: line[2] must precede line[10] (not lexicographic line[10] < line[2]).
    let mut lines = String::new();
    for n in 1..=10 {
        if n == 2 || n == 10 {
            lines.push_str("{\"sources\":[],\"rogue\":1}\n");
        } else {
            lines.push_str("{\"sources\":[]}\n");
        }
    }
    let ordered = fmine_public::citation::audit_citations_ndjson_reader(
        io::Cursor::new(lines.as_bytes()),
        None,
    )
    .expect("ordered findings");
    let paths: Vec<&str> = ordered.findings.iter().map(|f| f.path.as_str()).collect();
    assert_eq!(paths, vec!["line[2]:$.rogue", "line[10]:$.rogue"]);
}

#[test]
fn nested_company_figures_pdf_and_canonical_bytes_rules() {
    let (root, digest) = fixture();
    let pdf_sha = "c".repeat(64);
    let reg_path = root.join("registries/sources/synthetic.toml");
    let mut reg_text = std::fs::read_to_string(&reg_path).expect("read synthetic registry");
    reg_text.push_str(&format!(
        "\n[[document]]\nfile = \"Stmt:v2.pdf\"\nkind = \"mda\"\nurl = \"https://example.invalid/Stmt%3Av2.pdf\"\nurl_basis = \"W1 table\"\npublished_at = \"2030-05-01\"\npublished_at_basis = \"FACT: invented test date\"\npages = 4\nbytes = 53\nsha256 = \"{pdf_sha}\"\n"
    ));
    std::fs::write(&reg_path, reg_text).expect("register Stmt:v2.pdf");
    let make_doc = |bytes_field: &str, extra_fig: &str| {
        format!(
            r#"{{"sources":[{{"file":"{BOOK}","sha256":"{digest}"}}],"printed":{{"v":350,"at":"{BOOK}:Q1 2030!C8","sha256":"{digest}"}},"company_figures":{{"schema":"fmine.company-figures.v1","sources":[{{"file":"Stmt:v2.pdf","sha256":"{pdf_sha}","pages":"4","bytes":"{bytes_field}"}},{{"file":"{BOOK}","sha256":"{digest}","bytes":"128"}}],"figures":[{{"value":{{"v":1637,"at":"Stmt%3Av2.pdf:p4:Summary:AISC/FY","sha256":"{pdf_sha}"}}}}{extra_fig}]}}}}"#,
        )
    };
    // Valid nested PDF quotation with escaped colon passes both monolithic and --ndjson issuer audits.
    let valid = make_doc("53", "");
    let mono = run(&root, &valid, ISSUER);
    assert_eq!(mono.exit_code, 0, "{}", mono.to_json());
    assert_eq!(
        get(
            get(&payload(&mono), "workbook_verification"),
            "matching_cell_values"
        )
        .u64(),
        Some(1)
    );
    let ndjson_args = &[
        "check",
        "citations",
        "saved.json",
        "--issuer",
        "synthetic",
        "--ndjson",
    ];
    let streamed = run(&root, &format!("{valid}\n"), ndjson_args);
    assert_eq!(streamed.exit_code, 0, "{}", streamed.to_json());

    // Non-canonical bytes strings ("+53", "053", "0") are refused as invalid_source_bytes.
    for bad_bytes in ["+53", "053", "0"] {
        let env = run(&root, &make_doc(bad_bytes, ""), STRUCTURE);
        assert_eq!(env.exit_code, 8, "{bad_bytes}: {}", env.to_json());
        assert!(
            env.payload_json.contains("invalid_source_bytes"),
            "{bad_bytes}: {}",
            env.payload_json
        );
    }

    // Non-canonical pages strings ("+4", "04", "0") are refused and never enter pdf_docs.
    for bad_pages in ["+4", "04", "0"] {
        let doc = valid.replace(r#""pages":"4""#, &format!(r#""pages":"{bad_pages}""#));
        let structural = run(&root, &doc, STRUCTURE);
        assert_eq!(
            structural.exit_code,
            8,
            "{bad_pages}: {}",
            structural.to_json()
        );
        assert!(
            structural.payload_json.contains("invalid_document_pages"),
            "{bad_pages}: {}",
            structural.payload_json
        );
        let verified = run(&root, &doc, ISSUER);
        assert_eq!(verified.exit_code, 8, "{bad_pages}: {}", verified.to_json());
        assert!(
            verified.payload_json.contains("invalid_document_pages"),
            "{bad_pages}: {}",
            verified.payload_json
        );
    }

    // Empty file name with valid pages must never insert ":" into documents or pdf_docs.
    let empty_file = format!(
        r#"{{"sources":[{{"file":"{BOOK}","sha256":"{digest}"}}],"printed":{{"v":350,"at":"{BOOK}:Q1 2030!C8","sha256":"{digest}"}},"company_figures":{{"schema":"fmine.company-figures.v1","sources":[{{"file":"","sha256":"{pdf_sha}","pages":"4","bytes":"53"}}],"figures":[{{"value":{{"v":1637,"at":":p1:Summary:AISC/FY","sha256":"{pdf_sha}"}}}}]}}}}"#,
    );
    let empty_structural = run(&root, &empty_file, STRUCTURE);
    assert_eq!(
        empty_structural.exit_code,
        8,
        "{}",
        empty_structural.to_json()
    );
    assert!(
        empty_structural
            .payload_json
            .contains("invalid_source_locator"),
        "{}",
        empty_structural.payload_json
    );
    let empty_env = run(&root, &empty_file, ISSUER);
    assert_eq!(empty_env.exit_code, 8, "{}", empty_env.to_json());
    assert!(
        empty_env.payload_json.contains("invalid_source"),
        "{}",
        empty_env.payload_json
    );
    assert!(
        empty_env.payload_json.contains("invalid_locator"),
        "{}",
        empty_env.payload_json
    );

    // A registered workbook cannot masquerade as a PDF document by adding "pages" inside company_figures
    // (whether or not the workbook also appears in top-level sources, monolithic or streamed NDJSON).
    for top_sources in [
        format!(r#"[{{"file":"{BOOK}","sha256":"{digest}"}}]"#),
        "[]".to_string(),
    ] {
        let masquerade = format!(
            r#"{{"sources":{top_sources},"company_figures":{{"schema":"fmine.company-figures.v1","sources":[{{"file":"{BOOK}","sha256":"{digest}","pages":"4","bytes":"128"}}],"figures":[{{"value":{{"v":999999,"at":"{BOOK}:p1:Summary:AISC/FY","sha256":"{digest}"}}}}]}}}}"#,
        );
        let mono_masq = run(&root, &masquerade, ISSUER);
        assert_eq!(mono_masq.exit_code, 8, "{}", mono_masq.to_json());
        assert!(
            mono_masq.payload_json.contains("invalid_document_pages")
                && mono_masq.payload_json.contains("invalid_locator"),
            "{}",
            mono_masq.payload_json
        );
        let stream_masq = run(&root, &format!("{masquerade}\n"), ndjson_args);
        assert_eq!(stream_masq.exit_code, 8, "{}", stream_masq.to_json());
        assert!(
            stream_masq.payload_json.contains("invalid_document_pages")
                && stream_masq.payload_json.contains("invalid_locator"),
            "{}",
            stream_masq.payload_json
        );
    }

    // Non-company-figures payloads reject sources[].pages even in structural mode.
    let top_level_pages = format!(
        r#"{{"sources":[{{"file":"{BOOK}","sha256":"{digest}","pages":"4"}}],"forged":{{"v":999999,"at":"{BOOK}:p1:Summary:AISC/FY","sha256":"{digest}"}}}}"#,
    );
    let top_struct = run(&root, &top_level_pages, STRUCTURE);
    assert_eq!(top_struct.exit_code, 8, "{}", top_struct.to_json());
    assert!(
        top_struct.payload_json.contains("invalid_document_pages")
            && top_struct.payload_json.contains("invalid_source_locator"),
        "{}",
        top_struct.payload_json
    );

    // Issuer mode rejects unregistered PDFs and tampered sha256/pages/bytes on registered PDFs.
    let wrong_sha = "d".repeat(64);
    for (label, tampered, expected_kind) in [
        (
            "unregistered pdf",
            valid
                .replace("Stmt:v2.pdf", "Ghost.pdf")
                .replace("Stmt%3Av2.pdf", "Ghost.pdf"),
            "unregistered_source",
        ),
        (
            "tampered pdf sha256",
            valid.replace(&pdf_sha, &wrong_sha),
            "registered_digest_mismatch",
        ),
        (
            "inflated pdf pages",
            valid.replace(r#""pages":"4""#, r#""pages":"9""#),
            "invalid_document_pages",
        ),
        (
            "tampered pdf bytes",
            make_doc("54", ""),
            "invalid_source_bytes",
        ),
    ] {
        for (mode, args, input) in [
            ("monolithic", ISSUER, tampered.clone()),
            ("ndjson", ndjson_args, format!("{tampered}\n")),
        ] {
            let env = run(&root, &input, args);
            assert_eq!(env.exit_code, 8, "{label} ({mode}): {}", env.to_json());
            assert!(
                env.payload_json.contains(expected_kind)
                    && env.payload_json.contains("invalid_locator"),
                "{label} ({mode}): {}",
                env.payload_json
            );
        }
    }

    // A forged workbook cell inside company_figures is still verified and refused.
    let smuggled =
        format!(r#",{{"value":{{"v":999999,"at":"{BOOK}:Q1 2030!C8","sha256":"{digest}"}}}}"#,);
    let forged = run(&root, &make_doc("53", &smuggled), ISSUER);
    assert_eq!(forged.exit_code, 8, "{}", forged.to_json());
    assert!(
        forged.payload_json.contains("source_value_mismatch"),
        "{}",
        forged.payload_json
    );
}

#[test]
fn hidden_exceptions_waterfall_rules_and_keyed_ordinals_authenticate_and_reject_forgeries() {
    let (root, digest) = fixture();
    let pdf_sha = "c".repeat(64);
    let source = format!(
        r#"{{"file":"{BOOK}","sha256":"{digest}","filed_reconciliation":{{"pdf_url":"https://example.test/mda.pdf","pdf_sha256":"{pdf_sha}","page":12,"accession":"0001-24-000001"}}}}"#
    );
    let keyed_cell = format!(
        r#"{{"claim_id":"clm_1","at":"{BOOK}:Q1 2030!C8","sha256":"{digest}","issuer":"synthetic","subject":"MineA","period":"2030Q1","vintage":"2030Q1","line":"aisc:total","unit":"usd_m","occurrence":0}}"#
    );
    let disclosure_scope = r#"{"scope":{"line":"aisc:total","occurrence":1,"period_from":"2029Q4","period_to":"2030Q1","subject":"MineA","unit":"usd_m"}}"#;
    let bar = format!(
        r#"{{"id":"cost","v":12.5,"rule":"waterfall.lmdi.cost","rules_version":"m0-waterfall/1","in":["{BOOK}:Q1 2030!C5","{BOOK}:Q1 2030!C8"],"interval":[10.0,15.25]}}"#
    );
    let tcc_closure = format!(
        r#"{{"v":0,"rule":"waterfall.closure","rules_version":"m0-tcc-waterfall/1","in":["{BOOK}:Q1 2030!C8"]}}"#
    );
    let valid = format!(
        r#"{{"sources":[{source}],"cells":[{keyed_cell}],"disclosures":[{disclosure_scope}],"waterfall":{{"pairs":[{{"kind":"lmdi","scope":"gold_site","bars":[{bar}]}}],"counts":{{"pairs":1,"lmdi":1,"additive_fallback":0,"refused":0,"gold_site_pairs":1,"copper_site_pairs":0,"region_pairs":0,"company_pairs":0,"bars":1,"sign_not_determined":0}}}},"published_cutoffs":{{"cases":2,"reproduced":1,"within_input_rounding":1,"conflict":0,"rows":[{{"state":"reproduced"}},{{"state":"within_input_rounding"}}]}},"cross_vintage_ledger":{{"aisc":{{"comparisons":3,"instances":2,"excluded":1,"ii_stated":1,"ii_reconstructed":0,"by_state":{{"i":1,"ii":1,"iii":0,"iv":0,"v":0}},"entries":[{{"state":"i"}},{{"state":"ii","explanation":"stated"}},{{"state":null}}]}}}},"closure":{tcc_closure}}}"#
    );
    assert_eq!(run(&root, &valid, STRUCTURE).exit_code, 0, "{valid}");
    assert_eq!(run(&root, &valid, ISSUER).exit_code, 0, "{valid}");

    // Negative controls: every admission rule remains fail-closed.
    for (label, args, doc, expected_kind) in [
        (
            "tampered cross_vintage excluded count",
            STRUCTURE,
            valid.replace(r#""excluded":1"#, r#""excluded":2"#),
            "count_mismatch",
        ),
        (
            "tampered cross_vintage by_state count",
            STRUCTURE,
            valid.replace(r#""by_state":{"i":1,"#, r#""by_state":{"i":0,"#),
            "count_mismatch",
        ),
        (
            "tampered cross_vintage ii_stated count",
            STRUCTURE,
            valid.replace(r#""ii_stated":1"#, r#""ii_stated":0"#),
            "count_mismatch",
        ),
        (
            "waterfall point outside interval",
            STRUCTURE,
            valid.replace(r#""v":12.5"#, r#""v":20.0"#),
            "invalid_citation_interval",
        ),
        (
            "tampered waterfall bar count",
            STRUCTURE,
            valid.replace(r#""bars":1"#, r#""bars":2"#),
            "count_mismatch",
        ),
        (
            "extra field in waterfall counts",
            STRUCTURE,
            valid.replace(
                r#""sign_not_determined":0"#,
                r#""sign_not_determined":0,"rogue":9"#,
            ),
            "uncited_number",
        ),
        (
            "tampered published_cutoffs count",
            STRUCTURE,
            valid.replace(r#""reproduced":1"#, r#""reproduced":2"#),
            "count_mismatch",
        ),
        (
            "waterfall rule with ledger version",
            STRUCTURE,
            valid.replace("m0-waterfall/1", "m0-ledger/1"),
            "unknown_rules_version",
        ),
        (
            "unknown rule with waterfall version",
            STRUCTURE,
            valid.replace("waterfall.lmdi.cost", "waterfall.bogus"),
            "unknown_rule",
        ),
        (
            "reversed waterfall interval",
            STRUCTURE,
            valid.replace("[10.0,15.25]", "[15.25,10.0]"),
            "invalid_citation_interval",
        ),
        (
            "three-element waterfall interval",
            STRUCTURE,
            valid.replace("[10.0,15.25]", "[10.0,12.5,15.25]"),
            "invalid_citation_interval",
        ),
        (
            "standalone bare interval",
            STRUCTURE,
            format!(r#"{{"sources":[{source}],"interval":[1,2]}}"#),
            "uncited_number",
        ),
        (
            "missing workbook cell in waterfall input",
            ISSUER,
            valid.replace("Q1 2030!C5", "Q1 2030!ZZ999"),
            "missing_source_cell",
        ),
        (
            "bare top-level occurrence",
            STRUCTURE,
            r#"{"occurrence":0}"#.to_string(),
            "uncited_number",
        ),
        (
            "negative keyed occurrence",
            STRUCTURE,
            valid.replace(r#""occurrence":0"#, r#""occurrence":-1"#),
            "uncited_number",
        ),
        (
            "fractional keyed occurrence",
            STRUCTURE,
            valid.replace(r#""occurrence":0"#, r#""occurrence":0.5"#),
            "uncited_number",
        ),
        (
            "top-level forged disclosure scope",
            STRUCTURE,
            r#"{"scope":{"line":"a","occurrence":0,"period_from":"2029Q4","period_to":"2030Q1","subject":"s","unit":"u"}}"#.to_string(),
            "uncited_number",
        ),
        (
            "rogue number inside keyed cell",
            STRUCTURE,
            valid.replace(r#""occurrence":0"#, r#""occurrence":0,"rogue":1637"#),
            "uncited_number",
        ),
        (
            "zero filed_reconciliation page",
            STRUCTURE,
            valid.replace(r#""page":12"#, r#""page":0"#),
            "uncited_number",
        ),
        (
            "extra field in filed_reconciliation",
            STRUCTURE,
            valid.replace(r#""page":12"#, r#""page":12,"extra":"x""#),
            "uncited_number",
        ),
    ] {
        let env = run(&root, &doc, args);
        assert_eq!(env.exit_code, 8, "{label}: {}", env.to_json());
        assert!(
            env.payload_json.contains(expected_kind),
            "{label}: expected {expected_kind}, got {}",
            env.payload_json
        );
    }

    // Hidden-sheet citations verify inside hidden_scope.exceptions, catch value tampering,
    // and stay refused inside visible scope.
    let assured = invoke(
        &[
            "assure".into(),
            "public".into(),
            "--issuer".into(),
            "synthetic".into(),
        ],
        &root,
    )
    .0;
    assert_eq!(assured.exit_code, 0, "{}", assured.to_json());
    let (_, after_hidden) = assured
        .payload_json
        .split_once(r#""hidden_scope":"#)
        .expect("synthetic hidden_scope");
    let (hidden_obj, _) = after_hidden
        .split_once(r#","construction_discovery":"#)
        .expect("end of hidden_scope");
    assert!(
        hidden_obj.contains("Q4 2029!"),
        "expected hidden Q4 2029 locator in {hidden_obj}"
    );
    let hidden_doc = format!(
        r#"{{"sources":[{{"file":"{BOOK}","sha256":"{digest}"}}],"hidden_scope":{hidden_obj}}}"#
    );
    let hidden_ok = run(&root, &hidden_doc, ISSUER);
    assert_eq!(hidden_ok.exit_code, 0, "{}", hidden_ok.to_json());
    let hidden_payload = payload(&hidden_ok);
    let hidden_verif = get(&hidden_payload, "workbook_verification");
    let hidden_matches = get(hidden_verif, "matching_cell_values")
        .u64()
        .expect("hidden cell count");
    assert!(hidden_matches >= 5, "{}", hidden_ok.payload_json);
    let hidden_derivs = get(hidden_verif, "matching_derivations")
        .u64()
        .expect("hidden derivation count");
    assert!(hidden_derivs >= 4, "{}", hidden_ok.payload_json);

    let assured_payload = payload(&assured);
    let parsed = get(&assured_payload, "hidden_scope");
    let first_op = &get(
        get(
            &get(parsed, "exceptions").as_array().expect("exc")[0],
            "cited",
        ),
        "operands",
    )
    .as_array()
    .expect("ops")[0];
    let v_str = match get(first_op, "v") {
        Json::Number(s) => s.clone(),
        other => panic!("expected numeric operand v, got {other:?}"),
    };
    let bad_doc = hidden_doc.replacen(&format!(r#""v":{v_str}"#), r#""v":999999"#, 1);
    assert_ne!(bad_doc, hidden_doc);
    let hidden_bad = run(&root, &bad_doc, ISSUER);
    assert_eq!(hidden_bad.exit_code, 8, "{}", hidden_bad.to_json());
    assert!(
        hidden_bad.payload_json.contains("source_value_mismatch"),
        "{}",
        hidden_bad.payload_json
    );

    let (_, after_exc) = hidden_obj
        .split_once(r#""exceptions":"#)
        .expect("exceptions array");
    let (exc_array, _) = after_exc
        .split_once(r#","unregistered_headers":"#)
        .expect("end of exceptions");
    let smuggled_visible = format!(
        r#"{{"sources":[{{"file":"{BOOK}","sha256":"{digest}"}}],"identity_ledger":{{"exceptions":{exc_array}}}}}"#
    );
    let visible_bad = run(&root, &smuggled_visible, ISSUER);
    assert_eq!(visible_bad.exit_code, 8, "{}", visible_bad.to_json());
    assert!(
        visible_bad.payload_json.contains("unavailable_sheet"),
        "{}",
        visible_bad.payload_json
    );
}

#[test]
fn summary_and_reason_tamper_controls() {
    const STRUCTURE: &[&str] = &["check", "citations", "saved.json"];
    let (root, digest) = fixture();

    // Full synthetic assurance envelope must pass `check citations` with zero findings.
    let assured = invoke(
        &[
            "assure".into(),
            "public".into(),
            "--issuer".into(),
            "synthetic".into(),
        ],
        &root,
    )
    .0;
    assert_eq!(assured.exit_code, 0, "{}", assured.to_json());
    let full = assured.to_json();
    let clean = run(&root, &full, STRUCTURE);
    assert_eq!(
        clean.exit_code,
        0,
        "expected 0 findings: {}",
        clean.to_json()
    );
    assert_eq!(get(&payload(&clean), "valid").as_bool(), Some(true));

    // Single-integer tamper controls against the real synthetic envelope.
    let must_replace = |hay: &str, from: &str, to: &str| -> String {
        let out = hay.replacen(from, to, 1);
        assert_ne!(out, hay, "pattern not found: {from}");
        out
    };
    for (label, mutated, expected_kind) in [
        (
            "identity_ledger.aisc_tables +1",
            must_replace(&full, r#""aisc_tables":1,"#, r#""aisc_tables":2,"#),
            "count_mismatch",
        ),
        (
            "mine_stats_ledger.infeasible_components +1",
            must_replace(
                &full,
                r#""infeasible_components":0,"#,
                r#""infeasible_components":1,"#,
            ),
            "count_mismatch",
        ),
        (
            "mine_stats_ledger.families[0].n +1",
            must_replace(
                &full,
                r#""family":"ownership","n":0,"#,
                r#""family":"ownership","n":1,"#,
            ),
            "count_mismatch",
        ),
        (
            "mine_stats_claims.claims +1",
            must_replace(
                &full,
                r#""rules_version":"mine-stats-claims/1","claims":0,"#,
                r#""rules_version":"mine-stats-claims/1","claims":1,"#,
            ),
            "count_mismatch",
        ),
        (
            "mine_stats[0].cells +1",
            must_replace(
                &full,
                r#""blocks":2,"cells":0,"#,
                r#""blocks":2,"cells":1,"#,
            ),
            "count_mismatch",
        ),
        (
            "rogue key in mine_stats[0]",
            must_replace(
                &full,
                r#""blocks":2,"cells":0,"#,
                r#""blocks":2,"rogue":42,"cells":0,"#,
            ),
            "uncited_number",
        ),
        (
            "disclosures.verified_notes +1",
            must_replace(&full, r#""verified_notes":0,"#, r#""verified_notes":1,"#),
            "count_mismatch",
        ),
        (
            "aisc_vintages.series +1",
            must_replace(&full, r#""series":121,"#, r#""series":122,"#),
            "count_mismatch",
        ),
        (
            "aisc_vintages.totals.appearances +1",
            must_replace(
                &full,
                r#""totals":{"appearances":121,"#,
                r#""totals":{"appearances":122,"#,
            ),
            "count_mismatch",
        ),
        (
            "construction_discovery.alpha tamper",
            must_replace(&full, r#""alpha":1e-6,"#, r#""alpha":1e-5,"#),
            "count_mismatch",
        ),
        (
            "unit_discovery.fits.kt exceeds pairs",
            must_replace(
                &full,
                r#""pairs":0,"fits":{"kt":0,"Mlb":0}"#,
                r#""pairs":0,"fits":{"kt":1,"Mlb":0}"#,
            ),
            "count_mismatch",
        ),
        (
            "unit_discovery.finding contradicts fits",
            must_replace(
                &full,
                r#""pairs":0,"fits":{"kt":0,"Mlb":0},"finding":"no_fit""#,
                r#""pairs":1,"fits":{"kt":1,"Mlb":0},"finding":"no_fit""#,
            ),
            "count_mismatch",
        ),
    ] {
        let env = run(&root, &mutated, STRUCTURE);
        assert_eq!(env.exit_code, 8, "{label}: {}", env.to_json());
        assert!(
            env.payload_json.contains(expected_kind),
            "{label}: expected {expected_kind}, got {}",
            env.payload_json
        );
    }

    // Minimal valid transcriptions + reserve_replacement + waterfall reason fixture, plus tampers.
    let doc_sha = "a".repeat(64);
    let tr_rr_ok = format!(
        r#"{{
          "sources":[{{"file":"{BOOK}","kind":"mine_stats","quarter":"2030Q1","sha256":"{digest}"}}],
          "transcriptions":{{
            "report_only":"two-reader PDF transcriptions",
            "registry":"registries/transcriptions/demo.toml",
            "documents":[{{"file":"Demo_2025.pdf","sha256":"{doc_sha}"}}],
            "entries":5,
            "accepted":2,
            "accepted_digest":"{doc_sha}",
            "single_reader":["x"],
            "tie":{{"discovery":{{"documents":["Demo_2025.pdf"],"assignments":4,"fits":{{"proper":1,"points":1,"empty":2}}}}}}
          }},
          "reserve_replacement":{{
            "checks":{{
              "geo_decks":[{{"definition":"d","year":2025,"gold_usd_per_oz":"1500","copper_usd_per_lb":"3.25"}}],
              "rules":[{{"definition":"r","window_years":2}}],
              "series":[{{
                "documents":[{{"file":"Demo_2025.pdf","sha256":"{doc_sha}","pages":20,"bytes":1024}}],
                "selection":{{"definition":"r","start_year":2024,"end_year":2025,"years":[{{"year":2024,"net_change":"q_2024","depletion":"d_2024"}},{{"year":2025,"net_change":"q_2025","depletion":"d_2025"}}]}},
                "evidence":[{{"locator":"Demo_2025.pdf:p12:T1:r/c","doc":"Demo_2025.pdf","page":12,"sha256":"{doc_sha}","token":"(12.9)","admitted_value":{{"kind":"point","value":{{"mantissa":"-129","scale":1}}}}}}],
                "reason":"no agreed reading for Demo_2025.pdf/q_2024"
              }}]
            }}
          }},
          "waterfall":{{
            "pairs":[
              {{"from":"2030Q1","to":"2030Q1","kind":"refused","reason":"Basis mismatch: wet vs dry mass, metal stage, chemical species or currency: QTD!A15 prints 47.5%, registered 49/200","refusal":{{"code":"FMINE-REF-105"}}}},
              {{"from":"2030Q1","to":"2030Q1","kind":"additive_fallback","reason":"period 0 recovery not published: `n/a` ({BOOK}:Minestats2!D23)"}}
            ]
          }}
        }}"#
    );
    let ok = run(&root, &tr_rr_ok, STRUCTURE);
    assert_eq!(ok.exit_code, 0, "fixture should pass: {}", ok.to_json());

    for (label, mutated, expected_kind) in [
        (
            "transcriptions.entries too small",
            must_replace(&tr_rr_ok, r#""entries":5,"#, r#""entries":4,"#),
            "count_mismatch",
        ),
        (
            "transcriptions.tie.discovery.fits sum mismatch",
            must_replace(&tr_rr_ok, r#""proper":1,"#, r#""proper":2,"#),
            "count_mismatch",
        ),
        (
            "transcriptions.tie.discovery.assignments wrong power of 4",
            must_replace(&tr_rr_ok, r#""assignments":4,"#, r#""assignments":5,"#),
            "count_mismatch",
        ),
        (
            "reserve_replacement evidence scale mismatch",
            must_replace(&tr_rr_ok, r#""scale":1"#, r#""scale":2"#),
            "invalid_cited_value",
        ),
        (
            "reserve_replacement evidence page beyond document pages",
            must_replace(&tr_rr_ok, r#""page":12,"#, r#""page":21,"#),
            "invalid_source_locator",
        ),
        (
            "reserve_replacement selection end_year mismatch",
            must_replace(&tr_rr_ok, r#""end_year":2025,"#, r#""end_year":2026,"#),
            "count_mismatch",
        ),
        (
            "reserve_replacement rule window_years mismatch",
            must_replace(&tr_rr_ok, r#""window_years":2"#, r#""window_years":3"#),
            "count_mismatch",
        ),
        (
            "reserve_replacement rogue digit in reason",
            must_replace(
                &tr_rr_ok,
                "no agreed reading for Demo_2025.pdf/q_2024",
                "missing 99 values in Demo_2025.pdf",
            ),
            "number_in_prose",
        ),
        (
            "waterfall share mismatch equal fraction rejected",
            must_replace(
                &tr_rr_ok,
                "prints 47.5%, registered 49/200",
                "prints 50%, registered 1/2",
            ),
            "number_in_prose",
        ),
        (
            "waterfall unregistered workbook in reason rejected",
            must_replace(
                &tr_rr_ok,
                &format!("{BOOK}:Minestats2!D23"),
                "Forged.xlsx:Q1!A1",
            ),
            "number_in_prose",
        ),
        (
            "waterfall arbitrary digit in reason rejected",
            must_replace(
                &tr_rr_ok,
                "recovery not published:",
                "recovery 99 not published:",
            ),
            "number_in_prose",
        ),
    ] {
        let env = run(&root, &mutated, STRUCTURE);
        assert_eq!(env.exit_code, 8, "{label}: {}", env.to_json());
        assert!(
            env.payload_json.contains(expected_kind),
            "{label}: expected {expected_kind}, got {}",
            env.payload_json
        );
    }

    let _ = std::fs::remove_dir_all(&root);
}
