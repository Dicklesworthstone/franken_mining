//! SYNTHETIC source-to-command checks of the SMU coverage decision adapter.

#![allow(clippy::expect_used)]

use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};

use fmine_cli::{Envelope, invoke, run};
use fmine_core::hash::sha256;
use fmine_io::omf::json::{self, Json};

const COVERAGE: &str = include_str!("../../../tests/plant/geomet_coverage.toml");
const POLICY: &str = include_str!("../../../tests/decisions/geomet_coverage_bounds.toml");
static NEXT: AtomicUsize = AtomicUsize::new(0);

fn checked(root: &Path, args: &[&str]) -> Envelope {
    invoke(
        &args
            .iter()
            .map(|word| (*word).to_owned())
            .collect::<Vec<_>>(),
        root,
    )
    .0
}

fn execute(coverage: &str, policy: &str) -> Envelope {
    let root = std::env::temp_dir().join(format!(
        "fmine-coverage-bounds-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::create_dir_all(&root).expect("fixture workspace");
    std::fs::write(root.join("coverage.toml"), coverage).expect("coverage worksheet");
    std::fs::write(root.join("policy.toml"), policy).expect("policy worksheet");
    let envelope = checked(
        &root,
        &[
            "decide",
            "coverage-bounds",
            "--coverage",
            "coverage.toml",
            "--input",
            "policy.toml",
        ],
    );
    let reordered = checked(
        &root,
        &[
            "decide",
            "coverage-bounds",
            "--input",
            "policy.toml",
            "--coverage",
            "coverage.toml",
        ],
    );
    assert_eq!(reordered, envelope);
    envelope
}

fn get<'a>(value: &'a Json, path: &[&str]) -> &'a Json {
    path.iter()
        .fold(value, |value, key| value.get(key).expect(key))
}

fn report(envelope: &Envelope) -> Json {
    assert_eq!(envelope.exit_code, 0, "{}", envelope.to_json());
    json::parse(envelope.payload_json.as_bytes()).expect("valid payload JSON")
}

fn card_result(value: &Json) -> &Json {
    get(value, &["card", "result", "value"])
}

const BAND_TESTS: &str = r#"
[[band_tests]]
basis = "Synthetic bounds hold per band. Each proposed composite bounds its entire band."
"#;

fn two_uncovered() -> String {
    // Equal 20 t bands but 20 g and 60 g in the uncovered portion.
    COVERAGE
        .replace("gold_grade", "silver_grade")
        .replace("smu-d\"\nprimary = \"1\"", "smu-d\"\nprimary = \"2\"")
}

fn singles(value: &Json) -> &[Json] {
    get(value, &["band_tests", "value", "single_bands"])
        .as_array()
        .expect("individual bands")
}

#[test]
fn one_high_grade_band_can_decide_either_way_while_equal_tonnage_cannot() {
    let coverage = two_uncovered();
    let policy = POLICY
        .replace("0.85", "0.8")
        .replace("85 percent", "80 percent");
    let aggregate = execute(&coverage, &policy);
    let plain = report(&aggregate);
    assert!(
        !aggregate
            .rendered_markdown
            .expect("aggregate brief")
            .contains("# Geometallurgical coverage")
    );
    assert!(plain.get("band_tests").is_none());
    let env = execute(&coverage, &format!("{policy}{BAND_TESTS}"));
    let result = report(&env);
    assert_eq!(card_result(&result), card_result(&plain));
    let claim = get(&result, &["band_tests"]);
    let parent = get(&result, &["card", "result"]);
    assert_eq!(
        get(claim, &["parents"]).as_array().expect("lineage"),
        std::slice::from_ref(get(parent, &["id"]))
    );
    for field in ["anchors", "uu_terms", "confidentiality", "evidence"] {
        assert_eq!(get(claim, &[field]), get(parent, &[field]));
    }
    assert_eq!(
        get(claim, &["value", "card_digest"]),
        get(&result, &["card", "digest"])
    );
    let rows = singles(&result);
    assert_eq!(rows.len(), 2);
    let by_mass = |grams| {
        rows.iter()
            .find(|row| get(row, &["contained_grams"]).as_str() == Some(grams))
            .expect("band mass")
    };
    let small = by_mass("20/1");
    for side in ["proceed_condition", "stop_condition"] {
        assert_eq!(get(small, &[side, "kind"]).as_str(), Some("impossible"));
    }
    // 112 g required. Tested metal contributes 54 g. The other band can
    // yield 8..18 g, so the 60 g band needs at least 50 g or strictly under 40 g.
    let large = by_mass("60/1");
    assert_eq!(
        get(large, &["share_of_untested_metal"]).as_str(),
        Some("3/4")
    );
    for (key, comparison, value) in [
        ("proceed_condition", ">=", "5/6"),
        ("stop_condition", "<", "2/3"),
    ] {
        assert_eq!(get(large, &[key, "comparison"]).as_str(), Some(comparison));
        assert_eq!(get(large, &[key, "value"]).as_str(), Some(value));
    }
    let md = env.rendered_markdown.expect("testwork report");
    assert!(
        md.contains(
            "| P80-P100 | P80–P100 | `(2/1, 3/1]` | 20/1 | 60/1 | Uncovered (OutsideValidity)"
        ),
        "{md}"
    );
    for input in [&coverage, &format!("{policy}{BAND_TESTS}")] {
        assert!(md.contains(&sha256(input.as_bytes()).to_hex()), "{md}");
    }
    assert!(
        md.contains("P80-P100 | 60/1 | 3/4 | lower ≥ 5/6 | upper < 2/3"),
        "{md}"
    );
}

#[test]
fn band_tests_respect_corrections_zero_metal_and_existing_refusals() {
    let policy = format!("{POLICY}{BAND_TESTS}");
    let original = report(&execute(COVERAGE, &policy));
    for side in ["proceed_condition", "stop_condition"] {
        assert_eq!(
            get(&singles(&original)[0], &[side]),
            get(card_result(&original), &[side])
        );
    }
    let zero = COVERAGE
        .replace("gold_grade", "silver_grade")
        .replace("grade_g_per_t = \"3\"", "grade_g_per_t = \"0\"");
    let no_test = report(&execute(&zero, &policy));
    assert!(singles(&no_test).is_empty());
    let plan = get(&no_test, &["band_tests", "value"]);
    assert_eq!(get(plan, &["minimum_to_meet", "count"]).u64(), Some(0));
    assert_eq!(
        get(plan, &["minimum_to_miss", "status"]).as_str(),
        Some("impossible")
    );
    let correction = r#"
[[correction]]
origin_id = "revision"
supersedes = "core-01"
vintage_rank = 1
reviewer_role = "metallurgist"
lower = "0.5"
upper = "0.5"
available_ns = 200
"#;
    let corrected = report(&execute(COVERAGE, &format!("{policy}{correction}")));
    assert_ne!(
        get(&original, &["band_tests", "id"]),
        get(&corrected, &["band_tests", "id"])
    );
    assert_eq!(
        get(&singles(&corrected)[0], &["stop_condition", "kind"]).as_str(),
        Some("already_stable")
    );
    let interaction = format!("{COVERAGE}\n[[interaction]]\nkind = \"blend\"\n");
    for (source, input, code) in [
        (interaction.as_str(), policy.clone(), "FMINE-REF-103"),
        (COVERAGE, format!("{policy}{BAND_TESTS}"), "FMINE-REF-105"),
        (
            COVERAGE,
            format!("{POLICY}\n[[band_tests]]\nbasis = \" \"\n"),
            "FMINE-REF-107",
        ),
        (
            COVERAGE,
            format!("{policy}{}", correction.replace("= 200", "= 201")),
            "FMINE-REF-502",
        ),
    ] {
        let env = execute(source, &input);
        assert_eq!(env.refusal.expect("invalid scenario").code, code);
        assert!(!env.payload_json.contains("single_bands"));
    }
}

fn four_uncovered(grades: [u32; 4], reverse: bool) -> String {
    let header = COVERAGE.split_once("[[smu]]").expect("SMU rows").0;
    let mut input = header.replace("gold_grade", "silver_grade");
    let mut blocks = [1, grades[0], grades[1], grades[2], grades[3]]
        .into_iter()
        .enumerate()
        .collect::<Vec<_>>();
    if reverse {
        blocks.reverse();
    }
    for (index, grade) in blocks {
        input.push_str(&format!(
            "[[smu]]\nid = \"block-{index}\"\nprimary = \"{}\"\ndry_tonnes = \"20\"\ngrade_g_per_t = \"{grade}\"\n\n",
            index + 1
        ));
    }
    input.push_str(
        "[[test]]\nid = \"bench\"\norigin_id = \"core-01\"\nprimary = \"1\"\navailable_ns = 150\n",
    );
    input
}

#[test]
fn minimum_campaigns_match_all_subsets_even_at_a_strict_boundary() {
    // Independent arithmetic in hundredths of a gram. Tested metal is
    // 20 g at 90%. For every choice of bands, try both extreme outcomes.
    for grades in [[2, 3, 4, 5], [1, 1, 1, 1], [0, 2, 5, 1]] {
        let masses = grades.map(|g| 20 * g);
        let total = masses.iter().sum::<u32>();
        let input = four_uncovered(grades, false);
        for target in [40, 50, 60, 65, 66, 70, 71, 80, 89, 90, 91] {
            let policy = format!(
                "{}{BAND_TESTS}",
                POLICY
                    .replace("0.85", &format!("{target}/100"))
                    .replace("85 percent", &format!("{target} percent"))
            );
            let env = execute(&input, &policy);
            let payload = report(&env);
            let plan = get(&payload, &["band_tests", "value"]);
            for (side, meet) in [("minimum_to_meet", true), ("minimum_to_miss", false)] {
                let required = (20 + total) * target;
                let minimum = (0..16u32)
                    .filter(|mask| {
                        let chosen = masses
                            .iter()
                            .enumerate()
                            .filter(|(i, _)| mask & (1 << i) != 0)
                            .map(|(_, m)| m)
                            .sum::<u32>();
                        let rest = total - chosen;
                        if meet {
                            1800 + 90 * chosen + 40 * rest >= required
                        } else {
                            1800 + 40 * chosen + 90 * rest < required
                        }
                    })
                    .map(u32::count_ones)
                    .min();
                let row = get(plan, &[side]);
                assert_eq!(
                    get(row, &["count"]).u64(),
                    minimum.map(u64::from),
                    "{grades:?} at {target}, {side}"
                );
                let status = match minimum {
                    None => "impossible",
                    Some(0) => "already_stable",
                    _ => "attainable",
                };
                assert_eq!(get(row, &["status"]).as_str(), Some(status));
            }
            if grades == [1, 1, 1, 1] && target == 70 {
                // At exactly 70 g, two bands can establish a hit, but a miss needs three.
                let md = env.rendered_markdown.expect("brief");
                assert!(
                    md.contains(
                        "2 bands (P20-P40, P40-P60, 40 contained grams), with lower ≥ 9/10"
                    ),
                    "{md}"
                );
                assert!(
                    md.contains("3 bands (P20-P40, P40-P60, P60-P80, 60 contained grams), with upper < 17/30"),
                    "{md}"
                );
            }
            if grades == [2, 3, 4, 5] && target == 66 {
                let reversed = report(&execute(&four_uncovered(grades, true), &policy));
                for (side, cut) in [("minimum_to_meet", "7/9"), ("minimum_to_miss", "1/2")] {
                    let row = get(plan, &[side]);
                    assert_eq!(row, get(&reversed, &["band_tests", "value", side]));
                    assert_eq!(get(row, &["condition", "value"]).as_str(), Some(cut));
                    assert_eq!(get(row, &["contained_grams"]).as_str(), Some("180/1"));
                }
            }
        }
    }
}

#[test]
fn coverage_reproduces_the_tonne_trap_and_retains_both_sources() {
    let envelope = execute(COVERAGE, POLICY);
    let payload = report(&envelope);
    let result = card_result(&payload);
    assert_eq!(
        get(result, &["untested_metal_fraction", "lower"]).as_str(),
        Some("3/7")
    );
    assert_eq!(
        get(result, &["untested_metal_fraction", "upper"]).as_str(),
        Some("3/7")
    );
    assert_eq!(get(result, &["recovery", "lower"]).as_str(), Some("24/35"));
    assert_eq!(get(result, &["recovery", "upper"]).as_str(), Some("9/10"));
    assert_eq!(get(result, &["stability"]).as_str(), Some("unstable"));
    assert_eq!(
        get(result, &["proceed_condition", "value"]).as_str(),
        Some("47/60")
    );
    assert_eq!(
        get(result, &["stop_condition", "comparison"]).as_str(),
        Some("<")
    );
    assert_eq!(
        get(result, &["stop_condition", "value"]).as_str(),
        Some("47/60")
    );
    assert_eq!(
        get(&payload, &["coverage", "submitted_worksheet"]).as_str(),
        Some(COVERAGE)
    );
    assert_eq!(get(&payload, &["submitted_policy"]).as_str(), Some(POLICY));
    for (path, text) in [
        (vec!["coverage", "source", "sha256"], COVERAGE),
        (vec!["policy_source", "sha256"], POLICY),
    ] {
        let digest = sha256(text.as_bytes()).to_hex();
        assert_eq!(get(&payload, &path).as_str(), Some(digest.as_str()));
        assert!(
            get(&payload, &["card", "inputs", "anchors"])
                .as_array()
                .expect("input anchors")
                .iter()
                .any(|anchor| get(anchor, &["sha256"]).as_str() == Some(digest.as_str()))
        );
    }
    assert_eq!(
        get(&payload, &["card", "disclosure_eligible"]).as_bool(),
        Some(false)
    );
    assert!(
        envelope
            .rendered_markdown
            .as_ref()
            .expect("decision brief")
            .contains("47/60")
    );

    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let direct = report(&checked(
        &root,
        &[
            "decide",
            "recovery-bounds",
            "tests/decisions/untested_ore_tonnes.toml",
        ],
    ));
    assert_eq!(result, get(&direct, &["card", "result", "value"]));
}

#[test]
fn same_origin_and_uncovered_testwork_do_not_tighten_the_card() {
    let original = report(&execute(COVERAGE, POLICY));
    let policy = format!(
        "{POLICY}\n[[testwork]]\norigin_id = \"core-01\"\nlower = \"9/10\"\nupper = \"9/10\"\navailable_ns = 200\n\n[[testwork]]\norigin_id = \"core-02\"\nlower = \"0\"\nupper = \"0.1\"\navailable_ns = 180\n"
    );
    let duplicated = report(&execute(COVERAGE, &policy));
    assert_eq!(get(&duplicated, &["canonical_test_origins"]).u64(), Some(1));
    assert_eq!(card_result(&original), card_result(&duplicated));
    assert_ne!(
        get(&original, &["policy_source"]),
        get(&duplicated, &["policy_source"])
    );
}

#[test]
fn a_reviewed_correction_changes_the_choice_without_changing_coverage() {
    let correction = r#"
[[correction]]
origin_id = "report-b"
supersedes = "core-01"
vintage_rank = 2
reviewer_role = "metallurgist"
lower = "1/2"
upper = "1/2"
available_ns = 200
"#;
    let policy = format!("{POLICY}{correction}");
    let original = report(&execute(COVERAGE, POLICY));
    let current = report(&execute(COVERAGE, &policy));
    let result = card_result(&current);
    for path in [
        &["coverage", "source", "sha256"][..],
        &["tested_bands"],
        &["untested_bands"],
    ] {
        assert_eq!(get(&current, path), get(&original, path));
    }
    assert_eq!(get(&current, &["canonical_test_origins"]).u64(), Some(1));
    let claim = get(&current, &["card", "result"]);
    assert_eq!(get(claim, &["evidence"]).as_str(), Some("assumed"));
    assert_eq!(get(claim, &["confidentiality"]).as_str(), Some("Internal"));
    assert_eq!(
        get(&current, &["card", "disclosure_eligible"]).as_bool(),
        Some(false)
    );
    assert_eq!(
        get(result, &["untested_metal_fraction", "lower"]).as_str(),
        Some("3/7")
    );
    assert_eq!(get(result, &["recovery", "lower"]).as_str(), Some("16/35"));
    assert_eq!(get(result, &["recovery", "upper"]).as_str(), Some("47/70"));
    assert_eq!(get(result, &["stability"]).as_str(), Some("stable_stop"));
    let anchors = get(&current, &["card", "inputs", "anchors"])
        .as_array()
        .expect("anchors");
    for id in ["core-01", "report-b"] {
        assert!(anchors.iter().any(|a| {
            get(a, &["locator"])
                .as_str()
                .is_some_and(|s| s.contains(id))
        }));
    }
    let other = correction
        .replace("report-b", "report-a")
        .replace("1/2", "9/10");
    let tied = report(&execute(COVERAGE, &format!("{policy}{other}")));
    assert_eq!(
        get(card_result(&tied), &["stability"]).as_str(),
        Some("unstable")
    );
    assert_eq!(get(&tied, &["canonical_test_origins"]).u64(), Some(1));
    let older = other.replace("rank = 2", "rank = 1");
    let reversed = POLICY.replace("[[testwork]]", &format!("{older}{correction}[[testwork]]"));
    for text in [format!("{policy}{older}"), reversed] {
        assert_eq!(card_result(&report(&execute(COVERAGE, &text))), result);
    }
    for (from, to, code) in [
        ("report-b", "core-02", "FMINE-REF-105"),
        ("core-01", "core-02", "FMINE-REF-105"),
        ("metallurgist", " ", "FMINE-REF-304"),
        ("reviewer_role = \"metallurgist\"", "", "FMINE-REF-304"),
        ("rank = 2", "rank = 0", "FMINE-REF-107"),
        ("ns = 200", "ns = 199", "FMINE-REF-502"),
        ("ns = 200", "ns = 201", "FMINE-REF-502"),
    ] {
        let bad = format!("{POLICY}{}", correction.replace(from, to));
        assert_eq!(
            execute(COVERAGE, &bad).refusal.expect("refuse").code,
            code,
            "{from}"
        );
    }
    let absent = policy.replacen("core-01", "core-02", 1);
    assert_eq!(
        execute(COVERAGE, &absent).refusal.expect("base").code,
        "FMINE-REF-202"
    );
    let repeated = format!("{policy}{correction}");
    assert_eq!(
        execute(COVERAGE, &repeated)
            .refusal
            .expect("duplicate")
            .code,
        "FMINE-REF-105"
    );
}

#[test]
fn chained_corrections_revise_one_covered_origin_and_keep_all_citations() {
    let coverage = COVERAGE.replace("as_of_ns = 200", "as_of_ns = 300");
    let first = r#"
[[correction]]
origin_id = "report-b"
supersedes = "core-01"
vintage_rank = 2
reviewer_role = "metallurgist"
lower = "1/2"
upper = "1/2"
available_ns = 250
"#;
    let last = r#"
[[correction]]
origin_id = "report-c"
supersedes = "report-b"
vintage_rank = 3
reviewer_role = "metallurgist"
lower = "9/10"
upper = "1"
available_ns = 300
"#;
    let reversed = POLICY.replace("[[testwork]]", &format!("{last}{first}[[testwork]]"));
    for policy in [format!("{POLICY}{first}{last}"), reversed] {
        let current = report(&execute(&coverage, &policy));
        assert_eq!(get(&current, &["canonical_test_origins"]).u64(), Some(1));
        let result = card_result(&current);
        assert_eq!(
            get(result, &["untested_metal_fraction", "lower"]).as_str(),
            Some("3/7")
        );
        // SYNTHETIC. 4/7 * [9/10, 1] + 3/7 * [2/5, 9/10].
        assert_eq!(get(result, &["recovery", "lower"]).as_str(), Some("24/35"));
        assert_eq!(get(result, &["recovery", "upper"]).as_str(), Some("67/70"));
        assert_eq!(get(result, &["stability"]).as_str(), Some("unstable"));
        assert_eq!(
            get(&current, &["card", "result", "evidence"]).as_str(),
            Some("assumed")
        );
        let anchors = get(&current, &["card", "inputs", "anchors"])
            .as_array()
            .unwrap();
        for id in ["core-01", "report-b", "report-c"] {
            assert!(anchors.iter().any(|a| {
                get(a, &["locator"])
                    .as_str()
                    .is_some_and(|s| s.contains(id))
            }));
        }
    }
    let sibling = first
        .replace("report-b", "report-d")
        .replace("rank = 2", "rank = 3");
    let tied = report(&execute(
        &coverage,
        &format!("{POLICY}{first}{last}{sibling}"),
    ));
    assert_eq!(
        get(card_result(&tied), &["recovery", "lower"]).as_str(),
        Some("16/35")
    );
    assert_eq!(
        get(card_result(&tied), &["recovery", "upper"]).as_str(),
        Some("67/70")
    );

    for (edits, code) in [
        (last.to_owned(), "FMINE-REF-105"),
        (
            format!("{}{last}", first.replace("core-01", "report-c")),
            "FMINE-REF-105",
        ),
        (
            format!("{}{last}", first.replace("core-01", "core-02")),
            "FMINE-REF-105",
        ),
        (
            format!("{first}{}", last.replace("report-b", "report-c")),
            "FMINE-REF-105",
        ),
        (
            format!("{first}{}", last.replace("rank = 3", "rank = 2")),
            "FMINE-REF-502",
        ),
        (
            format!("{first}{}", last.replace("300", "249")),
            "FMINE-REF-502",
        ),
        (
            format!("{first}{}", last.replace("300", "301")),
            "FMINE-REF-502",
        ),
    ] {
        let bad = execute(&coverage, &format!("{POLICY}{edits}"));
        assert_eq!(bad.refusal.expect("invalid chain").code, code, "{edits}");
    }
}

#[test]
fn wholly_untested_feed_uses_the_declared_interval_and_target() {
    let (coverage, _) = COVERAGE.split_once("[[test]]").expect("test rows");
    let (header, testwork) = POLICY.split_once("[[testwork]]").expect("test policy");
    let (_, uu) = testwork.split_once("[[uu]]").expect("UU");
    let policy = format!("{header}[[uu]]{uu}");
    let envelope = execute(coverage, &policy);
    let payload = report(&envelope);
    let result = card_result(&payload);
    let weight = get(result, &["untested_metal_fraction"]);
    assert_eq!(get(weight, &["lower"]).as_str(), Some("1/1"));
    assert_eq!(get(weight, &["upper"]).as_str(), Some("1/1"));
    assert_eq!(get(result, &["recovery", "lower"]).as_str(), Some("2/5"));
    assert_eq!(get(result, &["recovery", "upper"]).as_str(), Some("9/10"));
    assert_eq!(get(result, &["stability"]).as_str(), Some("unstable"));
    assert_eq!(
        get(result, &["proceed_condition", "value"]).as_str(),
        Some("17/20")
    );
    assert_eq!(
        get(result, &["stop_condition", "value"]).as_str(),
        Some("17/20")
    );
    assert_eq!(
        get(result, &["stop_condition", "comparison"]).as_str(),
        Some("<")
    );
    assert_eq!(get(&payload, &["canonical_test_origins"]).u64(), Some(0));
    assert_eq!(
        get(&payload, &["tested_bands"])
            .as_array()
            .expect("bands")
            .len(),
        0
    );
    assert!(
        envelope
            .rendered_markdown
            .expect("decision brief")
            .contains("inactive")
    );

    let with_outside_origin = format!(
        "{coverage}[[test]]\nid = \"bench-outside\"\norigin_id = \"core-outside\"\nprimary = \"4\"\navailable_ns = 100\n"
    );
    assert_eq!(
        card_result(&report(&execute(&with_outside_origin, &policy))),
        result
    );

    let empty_metal = coverage
        .replace("grade_g_per_t = \"1\"", "grade_g_per_t = \"0\"")
        .replace("grade_g_per_t = \"3\"", "grade_g_per_t = \"0\"");
    let refusal = execute(&empty_metal, &policy).refusal.expect("zero metal");
    assert_eq!(refusal.code, "FMINE-REF-109");
}

#[test]
fn decisive_threshold_distinguishes_equality_from_a_strict_miss() {
    for (from, to, expected) in [
        (
            "untested_lower = \"0.4\"",
            "untested_lower = \"47/60\"",
            "stable_proceed",
        ),
        (
            "untested_upper = \"0.9\"",
            "untested_upper = \"47/60\"",
            "unstable",
        ),
        (
            "untested_upper = \"0.9\"",
            "untested_upper = \"0.78\"",
            "stable_stop",
        ),
    ] {
        let policy = POLICY.replace(from, to);
        assert_ne!(policy, POLICY);
        let payload = report(&execute(COVERAGE, &policy));
        assert_eq!(
            get(card_result(&payload), &["stability"]).as_str(),
            Some(expected)
        );
    }
}

#[test]
fn mismatched_scope_missing_testwork_and_interactions_refuse() {
    for (from, to, code) in [
        (
            "coverage_revision = \"v1\"",
            "coverage_revision = \"v2\"",
            "FMINE-REF-105",
        ),
        (
            "domain = \"oxidized-ore\"",
            "domain = \"fresh-ore\"",
            "FMINE-REF-105",
        ),
        (
            "route = \"synthetic-leach\"",
            "route = \"other\"",
            "FMINE-REF-105",
        ),
        ("metal = \"Au\"", "metal = \"Cu\"", "FMINE-REF-105"),
        (
            "origin_id = \"core-01\"",
            "origin_id = \"unknown\"",
            "FMINE-REF-105",
        ),
        (
            "origin_id = \"core-01\"",
            "origin_id = \"core-02\"",
            "FMINE-REF-202",
        ),
        ("available_ns = 200", "available_ns = 201", "FMINE-REF-502"),
        (
            "threshold = \"0.85\"",
            "threshold = \"0.85\"\nweight = \"0.2\"",
            "FMINE-REF-107",
        ),
    ] {
        let modified = POLICY.replace(from, to);
        assert_ne!(modified, POLICY);
        let refusal = execute(COVERAGE, &modified).refusal.expect("typed refusal");
        assert_eq!(refusal.code, code, "{}", refusal.what);
    }
    let interactions = format!("{COVERAGE}\n[[interaction]]\nkind = \"blend-cyanide-demand\"\n");
    let refusal = execute(&interactions, POLICY)
        .refusal
        .expect("additivity refusal");
    assert_eq!(refusal.code, "FMINE-REF-103");
    assert!(refusal.what.contains("blend-cyanide-demand"));
}

#[test]
fn command_rejects_duplicate_paths_and_registers_a_read_only_verb() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let args = [
        "decide",
        "coverage-bounds",
        "--coverage",
        "first",
        "--coverage",
        "other",
    ]
    .map(str::to_owned);
    let (payload, code) = run(&args, &root);
    assert_eq!(code, 2, "{payload}");
    assert!(payload.contains(r#""verb":"decide coverage-bounds""#));
    let docs = report(&checked(&root, &["robot-docs"]));
    assert_eq!(
        get(&docs, &["coverage_bounds", "schema"]).as_str(),
        Some("fmine.coverage-bounds.v1")
    );
    let spec = fmine_cli::verb_catalog::VERB_CATALOG
        .iter()
        .find(|spec| spec.path == "decide coverage-bounds")
        .expect("registered verb");
    assert!(!spec.mutates_authority);
}
