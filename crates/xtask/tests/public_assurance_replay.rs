//! SYNTHETIC checks of the saved assurance command against hash-verified workbook fixtures.

#![allow(clippy::expect_used)]

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use fmine_cli::{Envelope, invoke};
use fmine_core::hash::sha256;
use fmine_io::omf::json::{self, Json};
use fmine_public::synthetic::write_issuer_workspace;

static NEXT_WORKSPACE: AtomicUsize = AtomicUsize::new(0);

fn workspace() -> PathBuf {
    let root = std::env::temp_dir().join(format!(
        "fmine-assurance-replay-{}-{}",
        std::process::id(),
        NEXT_WORKSPACE.fetch_add(1, Ordering::Relaxed)
    ));
    write_issuer_workspace(&root).expect("registered synthetic workbooks");
    root
}

fn command(root: &Path, args: &[&str]) -> Envelope {
    invoke(&args.iter().map(|a| (*a).into()).collect::<Vec<_>>(), root).0
}

fn original(root: &Path, selection: &[&str]) -> Envelope {
    let mut args = vec!["assure", "public"];
    args.extend(selection);
    let envelope = command(root, &args);
    assert_eq!(envelope.exit_code, 0, "{}", envelope.to_json());
    envelope
}

fn replay(root: &Path, saved: &str, selection: &[&str]) -> Envelope {
    std::fs::write(root.join("saved.json"), saved).expect("save envelope");
    let mut args = vec!["assure", "replay", "saved.json"];
    args.extend(selection);
    command(root, &args)
}

fn payload(envelope: &Envelope) -> Json {
    json::parse(envelope.payload_json.as_bytes()).expect("valid payload JSON")
}

fn expect_mismatch(envelope: Envelope, path: &str, kind: &str) {
    assert_eq!(envelope.verb, "assure replay");
    assert_eq!(envelope.exit_code, 8, "{}", envelope.to_json());
    let receipt = payload(&envelope);
    assert_eq!(receipt.get("matches").and_then(Json::as_bool), Some(false));
    assert!(receipt.get("section_support").is_none());
    let mismatch = receipt.get("first_difference").expect("mismatch");
    assert_eq!(mismatch.get("path").and_then(Json::as_str), Some(path));
    assert_eq!(mismatch.get("kind").and_then(Json::as_str), Some(kind));
    assert_eq!(envelope.refusal.expect("refusal").code, "FMINE-REF-505");
}

fn raw_census_counts(current: &str, data: &Json) -> String {
    let mut old = current.to_owned();
    let sources = data
        .get("sources")
        .and_then(Json::as_array)
        .expect("sources");
    let extraction = data.get("extraction").expect("extraction");
    for row in sources.iter().chain([extraction]) {
        for (_, count) in row.as_object().expect("count container") {
            let Some(rule) = count.get("rule").and_then(Json::as_str) else {
                continue;
            };
            let selector = count.get("of").and_then(Json::as_str).expect("selector");
            let value = count.get("v").and_then(Json::u64).expect("count value");
            let cited = format!(
                r#"{{"v":{value},"rule":"{rule}","rules_version":"m0-ledger/1","of":"{selector}"}}"#
            );
            assert_eq!(old.matches(&cited).count(), 1, "{rule} {selector}");
            old = old.replacen(&cited, &value.to_string(), 1);
        }
    }
    old
}

fn raw_rounding_counts(current: &str, data: &Json) -> String {
    let ledger = data.get("identity_ledger").expect("identity ledger");
    let alternate = ledger
        .get("alternate_construction")
        .expect("alternate construction");
    assert_eq!(alternate.get("scored").and_then(Json::as_bool), Some(false));
    assert_eq!(
        alternate.get("construction").and_then(Json::as_str),
        Some("rounded_once")
    );
    let population = data
        .get("instances")
        .and_then(Json::as_array)
        .expect("instances");
    let mut footings = 0;
    let mut rates = 0;
    let mut relaxed = 0;
    for row in population {
        let state = row.get("state").and_then(Json::as_str).expect("state");
        let footing = matches!(
            row.get("family").and_then(Json::as_str),
            Some("tcc_footing" | "aisc_footing")
        );
        let alternate = row.get("alternate_consistent").expect("alternate verdict");
        if matches!(state, "i" | "iii") {
            assert!(alternate.as_bool().is_some());
        } else {
            assert!(matches!(alternate, Json::Null));
        }
        if alternate.as_bool() == Some(true) {
            if footing {
                footings += 1;
            } else {
                assert_eq!(state, "i");
                rates += 1;
            }
        }
        relaxed += usize::from(
            row.get("relaxation_only")
                .and_then(Json::as_bool)
                .expect("relaxation qualifier"),
        );
    }
    assert!(footings > 0 && rates > 0);
    let mut legacy = current.replace(
        r#","construction":"rounded_once","footing_consistent":"#,
        r#","footing_consistent":"#,
    );
    for (parent, field, selector, count) in [
        (
            alternate,
            "footing_consistent",
            "instances[alternate_consistent=true,kind=footing]",
            footings,
        ),
        (
            alternate,
            "rate_consistent_of_declared_consistent",
            "instances[alternate_consistent=true,kind=rate,state=i]",
            rates,
        ),
        (
            ledger,
            "relaxation_only",
            "instances[relaxation_only=true]",
            relaxed,
        ),
    ] {
        let object = parent.get(field).expect(field);
        assert_eq!(
            object.get("v").and_then(Json::u64),
            Some(count as u64),
            "{field}"
        );
        assert_eq!(object.get("of").and_then(Json::as_str), Some(selector));
        let cited = format!(
            r#"{{"v":{count},"rule":"ledger.instance_count","rules_version":"m0-ledger/1","of":"{selector}"}}"#
        );
        assert_eq!(legacy.matches(&cited).count(), 1, "{selector}");
        legacy = legacy.replacen(&cited, &count.to_string(), 1);
    }
    for verdict in ["true", "false", "null"] {
        for relaxed in [true, false] {
            let added = format!(
                r#","alternate_consistent":{verdict},"relaxation_only":{relaxed},"evidence":"#
            );
            legacy = legacy.replace(&added, r#","evidence":"#);
        }
    }
    legacy
}

fn raw_diagnostic_populations(current: &str, data: &Json) -> String {
    let (prefix, one_cell) = current
        .split_once(r#","one_cell_cos":"#)
        .expect("one-cell diagnostic");
    let (one_cell, hidden) = one_cell
        .split_once(r#","hidden_scope":"#)
        .expect("hidden scope");
    let (hidden, suffix) = hidden
        .split_once(r#","construction_discovery":"#)
        .expect("end of diagnostic scopes");
    let bare = |section: &str, contents: &str, added: &str| {
        let mut old = contents
            .split_once(added)
            .expect("added diagnostic records")
            .0
            .to_owned();
        let section = data.get(section).expect("diagnostic section");
        for (_, value) in section
            .as_object()
            .expect("diagnostic fields")
            .iter()
            .chain(
                section
                    .get("by_state")
                    .and_then(Json::as_object)
                    .unwrap_or(&[]),
            )
        {
            let Some(selector) = value.get("of").and_then(Json::as_str) else {
                continue;
            };
            let v = value
                .get("v")
                .and_then(Json::u64)
                .expect("diagnostic count");
            let cited = format!(
                r#"{{"v":{v},"rule":"report.record_count","rules_version":"m0-ledger/1","of":"{selector}"}}"#
            );
            assert_eq!(old.matches(&cited).count(), 1, "{selector}");
            old = old.replacen(&cited, &v.to_string(), 1);
        }
        old.push('}');
        old
    };
    let one_cell = bare("one_cell_cos", one_cell, r#","records":"#);
    let hidden = bare("hidden_scope", hidden, r#","tables":"#);
    format!(
        r#"{prefix},"one_cell_cos":{one_cell},"hidden_scope":{hidden},"construction_discovery":{suffix}"#
    )
}

#[test]
fn visible_counts_cite_their_records_and_legacy_reports_still_replay() {
    use fmine_public::aisc::IdentityFamily;

    let root = workspace();
    let selection = ["--synthetic"];
    let baseline = || fmine_cli::synthetic_baseline(&root);
    let envelope = baseline();
    assert_eq!(
        envelope.anchor_id.as_deref(),
        Some("anc_47273a1403976978879c1757896d225d")
    );
    let current = envelope.to_json();
    let data = payload(&envelope);
    let ledger = data.get("identity_ledger").expect("identity ledger");
    let rows = data
        .get("instances")
        .and_then(Json::as_array)
        .expect("identity records");
    let mut old_envelope = baseline();
    let old_report = fmine_public::run_synthetic_assurance(&[]).expect("synthetic sources");
    let current_projection = old_report.to_json();
    let cli_appendices = envelope
        .payload_json
        .strip_prefix(current_projection.strip_suffix('}').expect("report object"))
        .expect("CLI appends evidence to the current report");
    let legacy_projection =
        old_report.to_json_with_counts(fmine_public::AssuranceCountFormat::LegacyConsistency);
    old_envelope.payload_json = format!(
        "{}{cli_appendices}",
        legacy_projection.strip_suffix('}').expect("report object")
    );
    let old_payload = payload(&old_envelope);
    let legacy_consistency = old_envelope.to_json();
    let legacy_populations = raw_diagnostic_populations(&legacy_consistency, &old_payload);
    let legacy_diagnostics = raw_rounding_counts(&legacy_populations, &data);
    let mut legacy_groups = legacy_diagnostics.clone();
    for (key, state) in [("refused", "v"), ("not_published", "np")] {
        let groups = ledger.get(key).and_then(Json::as_array).expect(key);
        assert!(!groups.is_empty(), "{key}");
        let mut listed = Vec::new();
        for (index, group) in groups.iter().enumerate() {
            let members = group
                .get("instances")
                .and_then(Json::as_array)
                .expect("members");
            let count = group.get("count").expect("count");
            let n = members.len();
            let selector = format!("identity_ledger.{key}[{index}].instances");
            assert_eq!(count.get("v").and_then(Json::u64), Some(n as u64));
            assert_eq!(
                count.get("of").and_then(Json::as_str),
                Some(selector.as_str())
            );
            listed.extend(
                members
                    .iter()
                    .map(|member| member.as_str().expect("locator").to_owned()),
            );
            let cited = format!(
                r#"{{"v":{n},"rule":"ledger.instance_count","rules_version":"m0-ledger/1","of":"{selector}"}}"#
            );
            assert_eq!(legacy_groups.matches(&cited).count(), 1, "{selector}");
            legacy_groups = legacy_groups.replacen(&cited, &n.to_string(), 1);
        }
        let mut expected = rows
            .iter()
            .filter(|row| row.get("state").and_then(Json::as_str) == Some(state))
            .map(|row| {
                format!(
                    "{}:{}",
                    row.get("at").and_then(Json::as_str).expect("locator"),
                    row.get("family").and_then(Json::as_str).expect("family")
                )
            })
            .collect::<Vec<_>>();
        listed.sort_unstable();
        expected.sort_unstable();
        assert_eq!(listed, expected);
    }
    let legacy_census = raw_census_counts(&legacy_groups, &data);
    let mut legacy = legacy_census.clone();
    let mut check = |value: &Json, selector: &str, count: usize| {
        assert_eq!(
            value.get("v").and_then(Json::u64),
            Some(count as u64),
            "{selector}"
        );
        assert_eq!(value.get("of").and_then(Json::as_str), Some(selector));
        let cited = format!(
            r#"{{"v":{count},"rule":"ledger.instance_count","rules_version":"m0-ledger/1","of":"{selector}"}}"#
        );
        assert_eq!(legacy.matches(&cited).count(), 1, "{selector}");
        legacy = legacy.replacen(&cited, &count.to_string(), 1);
    };
    assert_eq!(rows.len(), 55);
    check(
        ledger.get("instances").expect("count"),
        "instances",
        rows.len(),
    );
    let totals = ledger.get("totals").expect("totals");
    let families = ledger.get("by_family").expect("families");
    for (state, count) in [
        ("i", 40),
        ("ii", 2),
        ("iii", 1),
        ("iv", 2),
        ("v", 5),
        ("np", 5),
    ] {
        let is_state = |row: &Json| row.get("state").and_then(Json::as_str) == Some(state);
        assert_eq!(rows.iter().filter(|row| is_state(row)).count(), count);
        check(
            totals.get(state).expect("state count"),
            &format!("instances[state={state}]"),
            count,
        );
        for family in IdentityFamily::ALL.map(|family| family.as_str()) {
            let count = rows
                .iter()
                .filter(|row| {
                    is_state(row) && row.get("family").and_then(Json::as_str) == Some(family)
                })
                .count();
            check(
                families
                    .get(family)
                    .and_then(|value| value.get(state))
                    .expect("family state"),
                &format!("instances[family={family},state={state}]"),
                count,
            );
        }
    }
    for saved in [
        &legacy,
        &legacy_census,
        &legacy_groups,
        &legacy_diagnostics,
        &legacy_populations,
        &legacy_consistency,
        &current,
    ] {
        let result = replay(&root, saved, &selection);
        assert_eq!(result.exit_code, 0, "{}", result.to_json());
        let receipt = payload(&result);
        let scope = receipt.get("section_support").unwrap();
        let mine = scope.get("mine_stats").unwrap();
        if saved == &current {
            assert_eq!(mine.get("status").and_then(Json::as_str), Some("absent"));
            assert_eq!(
                mine.get("population").and_then(Json::as_str),
                Some("$.payload.mine_stats_ledger.records")
            );
        } else {
            assert_eq!(
                mine.get("status").and_then(Json::as_str),
                Some("unavailable")
            );
            assert_eq!(mine.get("population"), Some(&Json::Null));
        }
        for (name, path) in [
            ("visible_aisc", "$.payload.identity_ledger.instances"),
            ("excluded_hidden_aisc", "$.payload.hidden_scope.instances"),
        ] {
            assert_eq!(scope.get(name).and_then(Json::as_str), Some(path));
        }
        assert_eq!(
            payload(&result)
                .get("replayed_envelope_sha256")
                .and_then(Json::as_str),
            Some(sha256(saved.as_bytes()).to_hex().as_str())
        );
    }
    for (saved, from, to, path) in [
        (
            &current,
            r#""from":"/sequence/0""#,
            r#""from":0"#,
            "$.payload.issuer_consistency.transitions[0].steps[0].from",
        ),
        (
            &current,
            r#""columns":{"v":11,"rule":"report.record_count","rules_version":"m0-ledger/1","of":"one_cell_cos.records"}"#,
            r#""columns":11"#,
            "$.payload.one_cell_cos.columns",
        ),
        (
            &legacy,
            r#""aisc_tables":1,"instances":55"#,
            r#""aisc_tables":1,"instances":54"#,
            "$.payload.identity_ledger.instances",
        ),
        (
            &legacy,
            r#""totals":{"i":40"#,
            r#""totals":{"i":{"v":40}"#,
            "$.payload.identity_ledger.totals.i",
        ),
        (
            &current,
            r#""of":"instances""#,
            r#""of":"instances[state=i]""#,
            "$.payload.identity_ledger.instances.of",
        ),
        (
            &legacy_census,
            r#""extraction":{"workbooks":2"#,
            r#""extraction":{"workbooks":3"#,
            "$.payload.extraction.workbooks",
        ),
        (
            &current,
            r#""extraction":{"workbooks":{"v":2"#,
            r#""extraction":{"workbooks":{"v":3"#,
            "$.payload.extraction.workbooks.v",
        ),
        (
            &current,
            r#""of":"identity_ledger.not_published[0].instances""#,
            r#""of":"identity_ledger.refused[0].instances""#,
            "$.payload.identity_ledger.not_published[0].count.of",
        ),
        (
            &current,
            r#""of":"instances[alternate_consistent=true,kind=footing]""#,
            r#""of":"instances[alternate_consistent=true,kind=rate,state=i]""#,
            "$.payload.identity_ledger.alternate_construction.footing_consistent.of",
        ),
    ] {
        let edited = saved.replacen(from, to, 1);
        assert_ne!(edited, *saved, "mutation input exists");
        expect_mismatch(
            replay(&root, &edited, &selection),
            path,
            "replayed_value_mismatch",
        );
    }
    let mixed = current.replacen(
        r#""workbooks":{"v":2,"rule":"registry.workbook_count","rules_version":"m0-ledger/1","of":"sources"}"#,
        r#""workbooks":2"#,
        1,
    );
    assert_ne!(mixed, current);
    expect_mismatch(
        replay(&root, &mixed, &selection),
        "$.payload.extraction.formula_error_cells",
        "replayed_value_mismatch",
    );
}

#[test]
fn registered_report_replays_with_digests_and_exact_mismatch_paths() {
    let root = workspace();
    let selection = ["--issuer", "synthetic"];
    let envelope = original(&root, &selection);
    let saved = envelope.to_json();
    let valid = replay(&root, &saved, &selection);
    assert_eq!(valid.exit_code, 0, "{}", valid.to_json());
    assert_eq!(valid, replay(&root, &saved, &selection));
    let receipt = payload(&valid);
    assert_eq!(receipt.get("matches").and_then(Json::as_bool), Some(true));
    assert_eq!(
        receipt.get("source_mode").and_then(Json::as_str),
        Some("registered")
    );
    assert_eq!(
        receipt.get("replayed_certificate").and_then(Json::as_str),
        envelope.certificate.as_deref()
    );
    assert_eq!(
        receipt.get("replayed_anchor_id").and_then(Json::as_str),
        envelope.anchor_id.as_deref()
    );
    let digest = sha256(saved.as_bytes()).to_hex();
    for field in ["submitted_sha256", "replayed_envelope_sha256"] {
        assert_eq!(
            receipt.get(field).and_then(Json::as_str),
            Some(digest.as_str())
        );
    }
    let newline = replay(&root, &format!("{saved}\n"), &selection);
    assert_eq!(newline.exit_code, 0, "{}", newline.to_json());
    assert_eq!(
        newline,
        command(
            &root,
            &[
                "assure",
                "--json",
                "replay",
                "saved.json",
                "--issuer",
                "synthetic"
            ]
        )
    );
    for (from, to, path) in [
        (
            r#""execution_authorized":false"#,
            r#""execution_authorized":true"#,
            "$.flags.execution_authorized",
        ),
        (
            r#""counted":false"#,
            r#""counted":true"#,
            "$.payload.hidden_scope.counted",
        ),
        (r#""exit_code":0"#, r#""exit_code":0.0"#, "$.exit_code"),
    ] {
        let edited = saved.replacen(from, to, 1);
        assert_ne!(edited, saved, "mutation input exists");
        expect_mismatch(
            replay(&root, &edited, &selection),
            path,
            "replayed_value_mismatch",
        );
    }
    let reordered = saved.replacen(
        r#"{"schema_version":"fmine.env.v1","verb":"assure public","#,
        " { \"verb\": \"assure public\", \n \"schema_version\": \"fmine.env.v1\", ",
        1,
    );
    assert_ne!(reordered, saved);
    let reordered = replay(&root, &reordered, &selection);
    assert_eq!(reordered.exit_code, 0, "{}", reordered.to_json());
    assert_ne!(
        payload(&reordered).get("submitted_sha256"),
        receipt.get("submitted_sha256")
    );
    assert_eq!(
        payload(&reordered).get("replayed_envelope_sha256"),
        receipt.get("replayed_envelope_sha256")
    );
}

#[test]
fn public_packet_files_match_the_checked_drafts_and_preserve_existing_files() {
    for (format, selection) in [
        ("json", &["--synthetic"][..]),
        ("md", &["--issuer", "synthetic", "--through", "2030Q2"]),
    ] {
        let root = workspace();
        let out = root.join("target/packets");
        let ordinary = original(&root, selection);
        assert!(!out.exists());
        let checked = command(&root, &[&["assure", "challenges"][..], selection].concat());
        assert_eq!(checked.exit_code, 0);
        let verify = |ext| {
            replay(
                &root,
                &checked.to_json(),
                &[&["--challenges", "--packets", ext][..], selection].concat(),
            )
        };
        assert_eq!(verify(format).refusal.unwrap().code, "FMINE-REF-506");
        assert!(!root.join("target").exists());
        let args = [&["assure", "public"][..], selection, &["--packets", format]].concat();
        let export = command(&root, &args);
        assert_eq!(export.exit_code, 0, "{}", export.to_json());
        assert_eq!(export.to_json(), ordinary.to_json());
        let data = payload(&checked);
        let receipt = verify(format);
        assert_eq!(receipt.exit_code, 0, "{}", receipt.to_json());
        let proof = payload(&receipt);
        assert_eq!(
            proof.get("verified_packet_files").and_then(Json::as_str),
            Some(format)
        );
        assert_eq!(
            proof.get("packet_set_sha256"),
            data.get("packet_set_sha256")
        );
        assert_eq!(
            proof.get("external_use_allowed").and_then(Json::as_bool),
            Some(false)
        );
        let other = if format == "md" { "json" } else { "md" };
        assert_eq!(verify(other).refusal.unwrap().code, "FMINE-REF-505");
        let packets = data.get("packets").unwrap().as_array().unwrap();
        assert!(!packets.is_empty());
        assert_eq!(std::fs::read_dir(&out).unwrap().count(), packets.len());
        for packet in packets {
            let id = packet.get("id").unwrap().as_str().unwrap();
            let file = std::fs::read_to_string(out.join(format!("{id}.{format}"))).unwrap();
            if format == "json" {
                assert_eq!(&json::parse(file.as_bytes()).unwrap(), packet);
            } else {
                assert!(file.contains(id));
                assert!(file.contains("external use is not authorized"));
                assert!(checked.rendered_markdown.as_ref().unwrap().contains(&file));
            }
            assert!(!file.contains("Q4 2029!B8"));
        }
        assert_eq!(command(&root, &args).exit_code, 0);
        let first = packets[0].get("id").unwrap().as_str().unwrap();
        let path = out.join(format!("{first}.{format}"));
        let mut edited = std::fs::read(&path).unwrap();
        edited[0] ^= 1;
        std::fs::write(&path, &edited).unwrap();
        let failure = verify(format).refusal.unwrap();
        assert_eq!(failure.code, "FMINE-REF-505");
        assert!(failure.what.contains(first));
        assert_eq!(command(&root, &args).refusal.unwrap().code, "FMINE-REF-507");
        assert_eq!(std::fs::read(&path).unwrap(), edited);
        std::fs::write(out.join("review-note"), "keep").unwrap();
        assert!(
            verify(format)
                .refusal
                .unwrap()
                .what
                .contains("unexpected files")
        );
        assert_eq!(command(&root, &args).refusal.unwrap().code, "FMINE-REF-507");
        assert_eq!(
            std::fs::read_to_string(out.join("review-note")).unwrap(),
            "keep"
        );
    }
}

#[test]
fn draft_replay_requires_exact_filenames_and_regular_files() {
    let source = workspace();
    let exported = command(
        &source,
        &["assure", "public", "--synthetic", "--packets", "md"],
    );
    assert_eq!(exported.exit_code, 0);
    let saved = command(&source, &["assure", "challenges", "--synthetic"]).to_json();
    let inputs = source.join("target/packets");
    let mut entries: Vec<_> = std::fs::read_dir(&inputs)
        .unwrap()
        .map(Result::unwrap)
        .collect();
    entries.sort_by_key(|e| e.file_name());
    let first = entries.first().unwrap();
    let verify = |root: &Path| {
        replay(
            root,
            &saved,
            &["--synthetic", "--challenges", "--packets", "md"],
        )
    };
    let root = workspace();
    let out = root.join("target/packets");
    std::fs::create_dir_all(&out).unwrap();
    for file in entries.iter().skip(1) {
        std::fs::copy(file.path(), out.join(file.file_name())).unwrap();
    }
    assert_eq!(verify(&root).refusal.unwrap().code, "FMINE-REF-505");
    assert!(!out.join(first.file_name()).exists());
    let wrong_case = first.file_name().to_string_lossy().to_uppercase();
    std::fs::copy(first.path(), out.join(wrong_case)).unwrap();
    assert_eq!(verify(&root).refusal.unwrap().code, "FMINE-REF-505");
    #[cfg(unix)]
    {
        let root = workspace();
        let out = root.join("target/packets");
        std::fs::create_dir_all(&out).unwrap();
        for file in &entries {
            std::os::unix::fs::symlink(file.path(), out.join(file.file_name())).unwrap();
        }
        assert_eq!(verify(&root).refusal.unwrap().code, "FMINE-REF-505");
        let linked = workspace();
        std::os::unix::fs::symlink(source.join("target"), linked.join("target")).unwrap();
        assert_eq!(verify(&linked).refusal.unwrap().code, "FMINE-REF-505");
    }
}

#[test]
fn review_manifest_must_be_complete_before_a_draft_is_written() {
    let args = ["assure", "public", "--synthetic", "--packets", "json"];
    for marker in [
        "notes = \"\"\"\npacket = \"unsalted\"\n\"\"\"",
        "round_id = '''\npacket = 'unsalted'\n'''",
        "packet = \"unsalted\"\nitem_ids = [",
        "packet = 'unsalted'\nitem_ids = ['a' 'b']",
        "packet = 'unsalted'\nround_id = \"bad\\q\"",
        "packet = 'unsalted'\n[bad",
        "packet = 'unsalted'\n\"packet\" = 'salted'",
        "packet = 'unsalted'\nsha256 = 'short'",
        "packet = 'unsalted'\n#\0",
        &format!("packet = 'unsalted'\n#{}", "x".repeat(1_048_576)),
    ] {
        let root = workspace();
        std::fs::write(root.join("review-packet.toml"), marker).unwrap();
        let result = command(&root, &args);
        assert_eq!(result.exit_code, 7);
        assert_eq!(result.refusal.unwrap().code, "FMINE-REF-301");
        assert_eq!(result.payload_json, "null");
        assert!(!root.join("target").exists());
    }
    let root = workspace();
    std::fs::write(
        root.join("review-packet.toml"),
        format!("\u{FEFF}# test\r\n'packet' = 'unsalted' # root\r\nround_id = \"r#1\\\"quoted\"\nsha256 = \"{}\"\nitem_ids = [\"one,two\", 'three#four'] # list\n", "a".repeat(64)),
    ).unwrap();
    assert_eq!(command(&root, &args).exit_code, 0);
    assert!(root.join("target/packets").is_dir());
}

#[test]
fn salted_workspace_blocks_previews_replay_and_outbound_copies_before_io() {
    let head = "a".repeat(64);
    let time = "--now 2030-01-01T00:00:00Z --uncertainty-ns 1";
    let paths = "--journal ledger --output copy";
    let auth = format!(
        "--head {head} --release-key key --trust-host-clock --recipient-role sponsor --purpose review"
    );
    for marker in ["salted", "invalid"] {
        let root = workspace();
        std::fs::write(
            root.join("review-packet.toml"),
            format!("packet = \"{marker}\"\n"),
        )
        .unwrap();
        for line in [
            "assure public --synthetic".into(),
            "assure public --synthetic --packets json".into(),
            "assure public --issuer synthetic --packets md".into(),
            "report public --synthetic".into(),
            "check tables --synthetic".into(),
            "assure challenges --synthetic".into(),
            "assure replay missing.json --synthetic --challenges --packets json".into(),
            format!(
                "assure issue --synthetic {paths} {time} --expected-head {head} --key key --role sponsor --purpose review"
            ),
            format!(
                "assure public --synthetic {paths} {auth} --code-revision {}",
                "a".repeat(40)
            ),
            format!("reliance export source {paths} {time} --head {head}"),
            format!("reliance reuse --artifact source {paths} --head {head} --trust-host-clock"),
            format!("reliance reissue --artifact source {paths} {auth} --source-issuance {head}"),
        ] {
            let result = command(&root, &line.split_whitespace().collect::<Vec<_>>());
            assert_eq!(result.exit_code, 7, "{line}: {}", result.to_json());
            assert_eq!(result.refusal.unwrap().code, "FMINE-REF-301");
            assert_eq!(result.payload_json, "null");
            assert!(result.anchor_id.is_none() && result.certificate.is_none());
        }
        for name in ["target", "copy", "ledger"] {
            assert!(!root.join(name).exists());
        }
    }
    let root = workspace();
    std::fs::write(root.join("review-packet.toml"), "packet = \"unsalted\"\n").unwrap();
    let tables = command(&root, &["check", "tables", "--synthetic"]);
    assert_eq!(tables.exit_code, 0);
    assert!(tables.payload_json.contains("\"assurance\":{"));
    let ok = command(
        &root,
        &["assure", "public", "--synthetic", "--packets", "md"],
    );
    assert_eq!(ok.exit_code, 0);
    assert!(root.join("target/packets").is_dir());
}

#[test]
fn packet_files_require_an_explicit_compatible_public_run() {
    let root = workspace();
    for line in [
        "assure public --synthetic --packets bad",
        "assure public --synthetic --packets md --packets json",
        "assure replay saved.json --synthetic --packets md",
        "assure replay saved.json --issuer synthetic --challenges --packets md --definitions bad",
        "assure challenges --synthetic --packets json",
        "assure public --issuer synthetic --definitions bad --packets md",
        "assure public --synthetic --output copy --packets md",
    ] {
        let args: Vec<_> = line.split_whitespace().collect();
        assert_eq!(command(&root, &args).exit_code, 2, "{args:?}");
    }
    let refused = command(
        &root,
        &[
            "assure",
            "public",
            "--issuer",
            "synthetic",
            "--through",
            "1990Q1",
            "--packets",
            "md",
        ],
    );
    assert_eq!(refused.refusal.unwrap().code, "FMINE-REF-201");
    assert!(!root.join("target/packets").exists());
    #[cfg(unix)]
    {
        let elsewhere = workspace();
        std::os::unix::fs::symlink(&elsewhere, root.join("target")).unwrap();
        let args = ["assure", "public", "--synthetic", "--packets", "md"];
        assert_eq!(command(&root, &args).refusal.unwrap().code, "FMINE-REF-507");
        assert!(!elsewhere.join("packets").exists());
    }
}

#[test]
fn hidden_sheet_item_is_listed_as_excluded_and_never_becomes_a_packet() {
    let root = workspace();
    let report = payload(&original(&root, &["--synthetic"]));
    let hidden = report.get("hidden_scope").expect("hidden scope");
    assert_eq!(hidden.get("counted").and_then(Json::as_bool), Some(false));
    let [exception] = hidden
        .get("exceptions")
        .and_then(Json::as_array)
        .expect("excluded exceptions")
    else {
        panic!("expected the one synthetic hidden footing");
    };
    let sha = exception.get("sha256").and_then(Json::as_str).unwrap();
    assert_eq!(sha.len(), 64);
    let export = command(&root, &["assure", "challenges", "--synthetic"]);
    assert_eq!(export.exit_code, 0, "{}", export.to_json());
    assert!(!export.payload_json.contains("Q4 2029!B8"));
    let brief = export.rendered_markdown.as_deref().expect("packet brief");
    let (packets, excluded) = brief
        .split_once("## Hidden worksheet exclusions")
        .expect("explicit reason for exclusions");
    assert!(!packets.contains("Q4 2029!B8"));
    assert!(excluded.contains("sheet not displayed to readers"));
    assert_eq!(excluded.matches("Q4 2029!B8").count(), 1);
    assert!(excluded.contains(&format!(
        r"| Synthetic\_AISC.xlsx:Q4 2029!B8 | Site A | tcc\_footing | iii | {sha} |"
    )));
}

#[test]
fn challenge_replay_recomputes_decisions_and_never_supplies_review() {
    let root = workspace();
    let export = command(&root, &["assure", "challenges", "--synthetic"]);
    assert_eq!(export.exit_code, 0, "{}", export.to_json());
    let data = payload(&export);
    let packets = data.get("packets").unwrap().as_array().unwrap();
    let index = packets
        .iter()
        .position(|p| p.get("other_printed_evidence").is_some())
        .expect("synthetic rate dispute");
    let saved = export.to_json();
    let selection = ["--challenges", "--synthetic"];
    let ok = replay(&root, &format!("{saved}\n"), &selection);
    assert_eq!(ok.exit_code, 0, "{}", ok.to_json());
    let receipt = payload(&ok);
    assert_eq!(receipt.get("matches"), Some(&Json::Bool(true)));
    assert!(receipt.get("section_support").is_none());
    assert_eq!(
        receipt.get("external_use_allowed"),
        Some(&Json::Bool(false))
    );
    assert_eq!(
        receipt.get("packet_set_sha256").and_then(Json::as_str),
        Some(data.get("packet_set_sha256").unwrap().as_str().unwrap())
    );
    for (from, to, path) in [
        (
            r#""rounded_once":{"admits_printed":true"#,
            r#""rounded_once":{"admits_printed":false"#,
            format!(
                "$.payload.packets[{index}].other_printed_evidence.rate_comparisons[0].rounded_once.admits_printed"
            ),
        ),
        (
            r#""external_use_allowed":false"#,
            r#""external_use_allowed":true"#,
            "$.payload.packets[0].external_use_allowed".into(),
        ),
        (
            r#""human_check":null"#,
            r#""human_check":"confirmed""#,
            "$.payload.packets[0].human_check".into(),
        ),
    ] {
        let edited = saved.replacen(from, to, 1);
        assert_ne!(edited, saved);
        let result = replay(&root, &edited, &selection);
        assert!(payload(&result).get("packet_set_sha256").is_none());
        expect_mismatch(result, &path, "replayed_value_mismatch");
    }
    let public = original(&root, &["--synthetic"]).to_json();
    for (text, flags) in [
        (&public, selection.as_slice()),
        (&saved, &["--synthetic"][..]),
    ] {
        let error = replay(&root, text, flags);
        assert_eq!(error.refusal.unwrap().code, "FMINE-REF-202");
    }
}

#[test]
fn registered_replay_keeps_the_callers_scope_and_checks_selected_workbooks() {
    let root = workspace();
    let selection = ["--issuer", "synthetic", "--through", "2030Q1"];
    let saved = original(&root, &selection).to_json();
    let mut args = vec!["assure", "challenges"];
    args.extend(selection);
    let packets = command(&root, &args);
    assert_eq!(packets.exit_code, 0, "{}", packets.to_json());
    let packets = packets.to_json();
    let mut bounded = vec!["--challenges"];
    bounded.extend(selection);
    assert_eq!(replay(&root, &packets, &bounded).exit_code, 0);
    assert_eq!(
        replay(&root, &packets, &["--challenges", "--issuer", "synthetic"]).exit_code,
        8
    );
    let profile = fmine_public::load_issuer_profile(&root, "synthetic").expect("profile");
    let change = |quarter| {
        let source = profile
            .sources
            .iter()
            .find(|s| s.quarter == quarter)
            .expect("source");
        std::fs::write(
            root.join(&profile.corpus_dir).join(&source.file_name),
            b"altered",
        )
        .expect("change workbook bytes");
    };
    assert_eq!(replay(&root, &saved, &selection).exit_code, 0);
    let latest = replay(&root, &saved, &["--issuer", "synthetic"]);
    assert_eq!(latest.exit_code, 8, "{}", latest.to_json());
    assert_eq!(
        payload(&latest).get("matches").and_then(Json::as_bool),
        Some(false)
    );
    assert_eq!(payload(&latest).get("through"), Some(&Json::Null));
    change("2030Q2");
    assert_eq!(replay(&root, &packets, &bounded).exit_code, 0);
    assert_eq!(replay(&root, &saved, &selection).exit_code, 0);
    let full_scope = replay(&root, &saved, &["--issuer", "synthetic"]);
    assert_eq!(
        full_scope
            .refusal
            .expect("unselected bound must not be inferred")
            .code,
        "FMINE-REF-505"
    );

    change("2030Q1");
    let refused = replay(&root, &packets, &bounded);
    assert_eq!(refused.refusal.unwrap().code, "FMINE-REF-505");
    assert_eq!(refused.payload_json, "null");
    let forged = saved.replacen(r#""through":"2030Q1""#, r#""through":null"#, 1);
    assert_ne!(forged, saved);
    let refused = replay(&root, &forged, &selection);
    assert_eq!(
        refused.refusal.expect("changed selected bytes").code,
        "FMINE-REF-505"
    );
    assert_eq!(refused.payload_json, "null");
}

#[test]
fn builtin_replay_and_saved_fields_cannot_replace_the_selected_source() {
    let root = workspace();
    let old = fmine_cli::synthetic_baseline(&root);
    let historical = replay(&root, &old.to_json(), &["--synthetic"]);
    assert_eq!(historical.exit_code, 0);
    assert_eq!(
        payload(&historical)
            .get("section_support")
            .unwrap()
            .get("mine_stats")
            .unwrap()
            .get("status")
            .and_then(Json::as_str),
        Some("absent")
    );
    let synthetic = original(&root, &["--synthetic"]);
    let submitted = payload(&synthetic);
    let records = submitted
        .get("mine_stats_ledger")
        .and_then(|s| s.get("records"))
        .and_then(Json::as_array)
        .expect("record census");
    assert_eq!(records.len(), 48);
    let saved = synthetic.to_json();
    let swapped = saved.replacen(
        synthetic.anchor_id.as_deref().expect("demo anchor"),
        "anc_47273a1403976978879c1757896d225d",
        1,
    );
    let mismatch = replay(&root, &swapped, &["--synthetic"]);
    assert_eq!(
        mismatch.refusal.expect("cross-version mismatch").code,
        "FMINE-REF-505"
    );
    let builtin = replay(&root, &saved, &["--synthetic"]);
    assert_eq!(builtin.exit_code, 0, "{}", builtin.to_json());
    let data = payload(&builtin);
    let scope = data.get("section_support").expect("replayed scope");
    assert_eq!(scope.get("gate_verdict"), Some(&Json::Null));
    for key in ["workbooks", "aisc", "mine_stats"] {
        assert_eq!(
            scope
                .get(key)
                .and_then(|s| s.get("status"))
                .and_then(Json::as_str),
            Some("synthetic"),
            "{key}: {scope:?}"
        );
    }
    assert_eq!(
        scope
            .get("company")
            .and_then(|s| s.get("status"))
            .and_then(Json::as_str),
        Some("absent")
    );
    assert!(!builtin.payload_json.contains("source_supported"));
    let forged = saved.replacen(r#""payload":{"#, r#""payload":{"gate_verdict":"PASS","#, 1);
    expect_mismatch(
        replay(&root, &forged, &["--synthetic"]),
        "$.payload.gate_verdict",
        "unexpected_assurance_field",
    );
    assert_eq!(
        payload(&builtin).get("source_mode").and_then(Json::as_str),
        Some("builtin_synthetic")
    );
    let other = replay(&root, &saved, &["--issuer", "synthetic"]);
    assert_eq!(other.exit_code, 8, "{}", other.to_json());
    assert_eq!(
        payload(&other).get("source_mode").and_then(Json::as_str),
        Some("registered")
    );
    let added = saved.replacen(r#""payload":{"#, r#""payload":{"added.field":42,"#, 1);
    assert_ne!(added, saved);
    expect_mismatch(
        replay(&root, &added, &["--synthetic"]),
        r#"$.payload["added.field"]"#,
        "unexpected_assurance_field",
    );
}

#[test]
fn source_selectors_cannot_silently_replace_an_earlier_choice() {
    let root = workspace();
    for verb in [
        &["assure", "public"][..],
        &["assure", "challenges"],
        &["report", "public"],
        &["assure", "replay", "saved.json", "--challenges"],
    ] {
        for selection in [
            &["--issuer", "absent", "--issuer", "synthetic"][..],
            &[
                "--issuer",
                "synthetic",
                "--through",
                "2030Q2",
                "--through",
                "2030Q1",
            ],
            &["--synthetic", "--synthetic"],
            &["--workspace", ".", "--workspace", ".", "--synthetic"],
            &["--synthetic", "--workspace", "--challenges"],
            &["--synthetic", "--workspace", " "],
        ] {
            let args = [verb, selection].concat();
            let error = command(&root, &args);
            assert_eq!(error.exit_code, 2, "{args:?}");
        }
    }
}

#[test]
fn challenge_replay_distinguishes_cuts_even_when_the_same_workbooks_qualify() {
    let root = workspace();
    let packets = |quarter| {
        let export = command(
            &root,
            &[
                "assure",
                "challenges",
                "--issuer",
                "synthetic",
                "--through",
                quarter,
            ],
        );
        assert_eq!(export.exit_code, 0, "{}", export.to_json());
        export
    };
    let original = packets("2030Q2");
    let later = packets("2030Q3");
    assert!(
        original
            .rendered_markdown
            .as_deref()
            .expect("packet brief")
            .contains("Through quarter `2030Q2`")
    );
    let data = payload(&original);
    let other = payload(&later);
    assert_eq!(data.get("sources"), other.get("sources"));
    assert_eq!(
        data.get("packet_set_sha256"),
        other.get("packet_set_sha256")
    );
    let saved = original.to_json();
    let replay_at = |cut| {
        replay(
            &root,
            &saved,
            &["--challenges", "--issuer", "synthetic", "--through", cut],
        )
    };
    assert_eq!(replay_at("2030Q2").exit_code, 0);
    expect_mismatch(
        replay(
            &root,
            &saved,
            &[
                "--challenges",
                "--issuer",
                "synthetic",
                "--through",
                "2030Q3",
                "--packets",
                "md",
            ],
        ),
        "$.payload.through",
        "replayed_value_mismatch",
    );
    expect_mismatch(
        replay_at("2030Q3"),
        "$.payload.through",
        "replayed_value_mismatch",
    );
    assert_eq!(data.get("through").and_then(Json::as_str), Some("2030Q2"));
    assert_eq!(
        replay(&root, &saved, &["--challenges", "--issuer", "synthetic"]).exit_code,
        8
    );
    let unbounded = command(&root, &["assure", "challenges", "--issuer", "synthetic"]);
    assert_eq!(unbounded.exit_code, 0);
    assert!(payload(&unbounded).get("through").is_none());
    expect_mismatch(
        replay(
            &root,
            &unbounded.to_json(),
            &[
                "--challenges",
                "--issuer",
                "synthetic",
                "--through",
                "2030Q2",
            ],
        ),
        "$.payload.through",
        "missing_assurance_field",
    );
}

#[test]
fn rejects_malformed_inputs_and_ambiguous_source_selectors() {
    let root = workspace();
    for flags in [
        vec!["--challenges"],
        vec!["--challenges", "--synthetic", "--challenges"],
        vec!["--challenges", "--issuer", "absent"],
        vec![
            "--challenges",
            "--issuer",
            "synthetic",
            "--definitions",
            "t",
        ],
        vec![
            "--challenges",
            "--issuer",
            "synthetic",
            "--html-definitions",
            "h",
        ],
    ] {
        let mut words = vec!["assure", "replay", "saved.json"];
        words.extend(flags);
        assert_eq!(command(&root, &words).exit_code, 2, "{words:?}");
    }
    for words in [
        vec!["assure", "replay", "saved.json"],
        vec!["assure", "replay", "--synthetic"],
        vec![
            "assure",
            "replay",
            "saved.json",
            "--synthetic",
            "--issuer",
            "synthetic",
        ],
        vec![
            "assure",
            "replay",
            "saved.json",
            "--synthetic",
            "--through",
            "2030Q1",
        ],
        vec![
            "assure",
            "replay",
            "saved.json",
            "--synthetic",
            "--synthetic",
        ],
        vec![
            "assure",
            "replay",
            "saved.json",
            "--synthetic",
            "--output",
            "new.json",
        ],
    ] {
        let error = command(&root, &words);
        assert_eq!(error.verb, "assure replay");
        assert_eq!(error.exit_code, 2, "{}", error.to_json());
    }
    let malformed = replay(&root, r#"{"x":1,"x":2}"#, &["--synthetic"]);
    assert_eq!(
        malformed.refusal.expect("duplicate JSON member").code,
        "FMINE-REF-202"
    );
    let directory = command(&root, &["assure", "replay", ".", "--synthetic"]);
    assert_eq!(directory.refusal.expect("directory").code, "FMINE-REF-506");
    std::fs::File::create_new(root.join("oversize.json"))
        .expect("sparse report")
        .set_len(256 * 1024 * 1024 + 1)
        .expect("length beyond the read budget");
    let oversized = command(&root, &["assure", "replay", "oversize.json", "--synthetic"]);
    assert_eq!(oversized.refusal.expect("size limit").code, "FMINE-REF-506");
    let docs = payload(&command(&root, &["robot-docs"]));
    assert_eq!(
        docs.get("assurance_replay")
            .and_then(|value| value.get("schema"))
            .and_then(Json::as_str),
        Some("fmine.assurance-replay.v1")
    );
}
