//! Source-to-command known answers for the complete saved-assurance replay (BD-329).

#![cfg(test)]
#![allow(clippy::panic, clippy::unwrap_used)]

use std::path::Path;

use fmine_cli::{CliCommand, Envelope, execute_command};
use fmine_core::hash::sha256;
use fmine_io::omf::json::{self, Json};

fn workspace(name: &str) -> std::path::PathBuf {
    let root = std::env::temp_dir().join(format!(
        "fmine-assurance-replay-{name}-{}",
        std::process::id()
    ));
    fmine_public::synthetic::write_issuer_workspace(&root).unwrap();
    root
}

fn saved(root: &Path, through: Option<&str>) -> Envelope {
    let envelope = execute_command(
        &CliCommand::AssurePublic {
            issuer: "synthetic".into(),
            through: through.map(str::to_owned),
        },
        root,
    );
    assert_eq!(envelope.status, "ok", "{}", envelope.to_json());
    envelope
}

fn check(root: &Path, text: &str) -> Envelope {
    std::fs::write(root.join("assurance.json"), text).unwrap();
    execute_command(
        &CliCommand::CheckWorkbookCitations {
            input: "assurance.json".into(),
            issuer: "synthetic".into(),
        },
        root,
    )
}

fn field<'a>(value: &'a mut Json, name: &str) -> &'a mut Json {
    let Json::Object(fields) = value else {
        panic!("object");
    };
    &mut fields.iter_mut().find(|(key, _)| key == name).unwrap().1
}

fn js(value: &str) -> String {
    let mut quoted = String::from("\"");
    for ch in value.chars() {
        match ch {
            '"' => quoted.push_str("\\\""),
            '\\' => quoted.push_str("\\\\"),
            ch if ch < '\u{20}' => quoted.push_str(&format!("\\u{:04x}", u32::from(ch))),
            ch => quoted.push(ch),
        }
    }
    quoted.push('"');
    quoted
}

fn serialize(value: &Json) -> String {
    match value {
        Json::Null => "null".into(),
        Json::Bool(value) => value.to_string(),
        Json::Number(value) => value.clone(),
        Json::String(value) => js(value),
        Json::Array(values) => format!(
            "[{}]",
            values.iter().map(serialize).collect::<Vec<_>>().join(",")
        ),
        Json::Object(fields) => format!(
            "{{{}}}",
            fields
                .iter()
                .map(|(key, value)| format!("{}:{}", js(key), serialize(value)))
                .collect::<Vec<_>>()
                .join(",")
        ),
    }
}

#[test]
fn complete_assurance_round_trip_verifies_hidden_evidence_counts_and_certificate() {
    let root = workspace("round-trip");
    let original = saved(&root, None).to_json();
    assert!(
        !fmine_public::citation::uncited(&original).is_empty(),
        "legacy report needs full replay, not waived numeric fields"
    );
    let valid = check(&root, &original);
    assert_eq!(
        (valid.status, valid.exit_code),
        ("ok", 0),
        "{}",
        valid.to_json()
    );
    assert!(valid.payload_json.contains("\"performed\":true"));
    assert!(
        valid
            .payload_json
            .contains("\"source_mode\":\"registered\"")
    );
    assert_eq!(valid.to_json(), check(&root, &original).to_json());
    let parsed = json::parse(valid.payload_json.as_bytes()).unwrap();
    assert!(
        parsed
            .get("assurance_replay")
            .unwrap()
            .get("matching_numbers")
            .and_then(Json::u64)
            .unwrap()
            > 0
    );

    for (from, to, path, markdown_path) in [
        (
            "\"execution_authorized\":false",
            "\"execution_authorized\":true",
            "$.flags.execution_authorized",
            r"$.flags.execution\_authorized",
        ),
        (
            "\"aisc_tables\":1",
            "\"aisc_tables\":2",
            "$.payload.identity_ledger.aisc_tables",
            r"$.payload.identity\_ledger.aisc\_tables",
        ),
        (
            "\"counted\":false",
            "\"counted\":true",
            "$.payload.hidden_scope.counted",
            r"$.payload.hidden\_scope.counted",
        ),
    ] {
        let changed = original.replace(from, to);
        assert_ne!(changed, original, "mutation reached the original field");
        let refused = check(&root, &changed);
        assert_eq!((refused.status, refused.exit_code), ("refused", 8));
        assert!(
            refused.payload_json.contains(path),
            "{}",
            refused.payload_json
        );
        assert!(refused.payload_json.contains("replayed_value_mismatch"));
        assert!(
            refused
                .payload_json
                .contains(&sha256(changed.as_bytes()).to_hex())
        );
        assert!(
            refused
                .rendered_markdown
                .as_ref()
                .unwrap()
                .contains(markdown_path)
        );
    }
    let envelope = saved(&root, None);
    let changed = original.replace(envelope.certificate.as_deref().unwrap(), &"0".repeat(64));
    assert!(
        check(&root, &changed)
            .payload_json
            .contains("$.certificate")
    );

    // Independently specified Site C lower endpoint: floor(1000 * 197.5 / 100.5 * 1000) / 1000.
    let mut forged = json::parse(original.as_bytes()).unwrap();
    let Json::Array(instances) = field(field(&mut forged, "payload"), "instances") else {
        panic!("instances");
    };
    let (i, instance) = instances
        .iter_mut()
        .enumerate()
        .find(|(_, row)| {
            row.get("at")
                .and_then(Json::as_str)
                .is_some_and(|at| at.ends_with("!D16"))
        })
        .unwrap();
    let Json::Array(derived) = field(field(instance, "cited"), "derived") else {
        panic!("derived");
    };
    let (j, lower) = derived
        .iter_mut()
        .enumerate()
        .find(|(_, row)| row.get("name").and_then(Json::as_str) == Some("range_lo"))
        .unwrap();
    assert_eq!(lower.get("v"), Some(&Json::Number("1965.174".into())));
    *field(lower, "v") = Json::Number("1965.175".into());
    let refused = check(&root, &serialize(&forged));
    assert_eq!(refused.exit_code, 8);
    assert!(
        refused
            .payload_json
            .contains(&format!("$.payload.instances[{i}].cited.derived[{j}].v"))
    );

    for name in ["sources", "instances"] {
        let mut reduced = json::parse(original.as_bytes()).unwrap();
        let Json::Array(rows) = field(field(&mut reduced, "payload"), name) else {
            panic!("array");
        };
        let count = rows.len();
        assert!(rows.pop().is_some());
        let refused = check(&root, &serialize(&reduced));
        assert_eq!(refused.exit_code, 8);
        assert!(
            refused
                .payload_json
                .contains(&format!("$.payload.{name}[{}]", count - 1))
        );
        assert!(refused.payload_json.contains("missing_assurance_field"));
    }

    let mut reordered = json::parse(original.as_bytes()).unwrap();
    let Json::Object(fields) = &mut reordered else {
        panic!("envelope");
    };
    fields.reverse();
    assert_eq!(
        check(&root, &format!("\n {} \n", serialize(&reordered))).exit_code,
        0
    );
}

#[test]
fn selected_period_replays_without_unselected_future_bytes_and_never_shrinks_sources() {
    let root = workspace("through");
    let original = saved(&root, Some("2030Q1")).to_json();
    let profile = fmine_public::load_issuer_profile(&root, "synthetic").unwrap();
    let later = profile
        .sources
        .iter()
        .find(|s| s.quarter == "2030Q2")
        .unwrap();
    std::fs::write(
        root.join(&profile.corpus_dir).join(&later.file_name),
        b"altered later source",
    )
    .unwrap();
    assert_eq!(check(&root, &original).exit_code, 0);
    let invalid = original.replace("\"through\":\"2030Q1\"", "\"through\":\"2030Q0\"");
    let refused = check(&root, &invalid);
    assert_eq!(refused.exit_code, 8);
    assert!(refused.payload_json.contains("invalid_assurance_selector"));

    let original_source = profile
        .sources
        .iter()
        .find(|s| s.quarter == "2030Q1")
        .unwrap();
    std::fs::write(
        root.join(&profile.corpus_dir)
            .join(&original_source.file_name),
        b"altered selected source",
    )
    .unwrap();
    assert_eq!(
        check(&root, &original).refusal.unwrap().code,
        "FMINE-REF-505"
    );
}

#[test]
fn builtin_synthetic_replay_stays_synthetic_and_unknown_fields_are_not_exempt() {
    let root = workspace("builtin");
    let original = execute_command(&CliCommand::AssureSynthetic, &root).to_json();
    assert_eq!(check(&root, &original).exit_code, 0);
    let forged = original.replace("\"gate_eligible\":false", "\"gate_eligible\":true");
    assert!(
        check(&root, &forged)
            .payload_json
            .contains("$.payload.gate_eligible")
    );
    let added = original.replacen("\"payload\":{", "\"payload\":{\"rogue\":1637,", 1);
    let refused = check(&root, &added);
    assert_eq!(refused.exit_code, 8);
    assert!(refused.payload_json.contains("$.payload.rogue"));
    assert!(refused.payload_json.contains("unexpected_assurance_field"));
    std::fs::write(root.join("assurance.json"), original).unwrap();
    let wrong_issuer = execute_command(
        &CliCommand::CheckWorkbookCitations {
            input: "assurance.json".into(),
            issuer: "other".into(),
        },
        &root,
    );
    assert_eq!(wrong_issuer.exit_code, 8);
    assert!(
        wrong_issuer
            .payload_json
            .contains("assurance_issuer_mismatch")
    );
}

#[test]
fn forged_empty_retrieval_does_not_bypass_registered_source_verification() {
    let root = workspace("empty-retrieval");
    let original = saved(&root, None).to_json();
    let accepted = check(&root, &original);
    assert_eq!(accepted.exit_code, 0, "{}", accepted.to_json());
    assert!(
        accepted
            .payload_json
            .contains("\"source_mode\":\"registered\"")
    );

    // Registered profiles require nonempty retrieval text. Forge the saved metadata instead:
    // it must still resolve the registered sources rather than selecting the built-in fixture.
    let mut forged = json::parse(original.as_bytes()).unwrap();
    *field(field(&mut forged, "payload"), "retrieved_utc") = Json::String(String::new());
    let forged = serialize(&forged);
    let refused = check(&root, &forged);
    assert_eq!(refused.exit_code, 8, "{}", refused.to_json());
    assert!(refused.payload_json.contains("$.payload.retrieved_utc"));
    assert!(
        refused
            .payload_json
            .contains("\"source_mode\":\"registered\"")
    );

    std::fs::write(
        root.join("corpus")
            .join(fmine_public::synthetic::SYNTHETIC_AISC_FILE),
        b"changed registered input",
    )
    .unwrap();
    assert_eq!(check(&root, &forged).refusal.unwrap().code, "FMINE-REF-505");
}
