//! Synthetic registered-workbook checks through the normal citation command.

#![allow(clippy::expect_used)]

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use fmine_cli::{Envelope, invoke};
use fmine_core::hash::sha256;
use fmine_io::omf::json::{self, Json};
use fmine_public::synthetic::{SYNTHETIC_AISC_FILE as BOOK, write_issuer_workspace};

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
