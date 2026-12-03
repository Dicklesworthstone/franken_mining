//! End-to-end tests for `xtask junior-campaign` (`BD-350.S5`, `bd-gqu3.4`) wired into
//! `fmine screen target --docs <dir>`.
//!
//! Verifies deterministic sealed-truth generation across all 6 selective-reporting classes,
//! exact 90% Clopper–Pearson detection bounds, zero clean false alarms, `HoleSequenceGap`
//! hypothesis recovery, blind `fmine.drill-release-check.v1` export with zero seed leakage,
//! and live cross-CLI round-tripping through `fmine_cli::run(["screen", "target", ...])`.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use fmine_evidence::RefusalCode;
use fmine_gen::junior::{JuniorSeedClass, SYNTHETIC_JUNIOR_LABEL};
use xtask::junior::{parse_junior_campaign_args, run_junior_campaign};

static SEQ: AtomicU64 = AtomicU64::new(0);

struct TempDir(PathBuf);

impl TempDir {
    fn new(tag: &str) -> Self {
        let n = SEQ.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "fmine-xtask-junior-{tag}-{}-{n}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("mkdir");
        Self(dir)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn argv(items: &[&str]) -> Vec<String> {
    items.iter().map(|s| (*s).to_string()).collect()
}

fn workspace_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(|p| p.parent())
        .expect("workspace root")
        .to_path_buf()
}

#[test]
fn junior_campaign_exports_blind_worksheets_and_round_trips_through_fmine_screen_target() {
    let tmp = TempDir::new("e2e");
    let export_dir = tmp.0.join("blind_junior_docs");

    // 1. Run deterministic campaign (2 replicates x 6 classes = 12 releases) and export blind TOML pack.
    let args = parse_junior_campaign_args(&argv(&[
        "--seed",
        "2026350",
        "--replicates",
        "2",
        "--holes",
        "6",
        "--export-docs",
        export_dir.to_str().unwrap(),
        "--json",
    ]))
    .expect("parse args");
    let out = run_junior_campaign(&tmp.0, &args).expect("junior campaign succeeds");
    assert_eq!(out.scorecard.releases, 12);
    assert_eq!(out.scorecard.clean_releases, 2);
    assert_eq!(
        out.scorecard.clean_flags, 0,
        "clean control must raise zero flags"
    );
    assert_eq!(out.exported_files.len(), 12);

    // All 5 seeded classes detected 2/2 and Clean passed 2/2 with exact 90% Clopper-Pearson bounds.
    for class in JuniorSeedClass::ALL {
        let st = out
            .scorecard
            .by_class
            .get(&class)
            .expect("every class present");
        assert_eq!(st.seeded_count, 2, "class={class:?}");
        assert_eq!(st.detected_count, 2, "class={class:?}");
        assert!(
            st.cp90_lo > 0.22 && (st.cp90_hi - 1.0).abs() < 1e-12,
            "class={class:?}: unexpected CP90 [{}, {}]",
            st.cp90_lo,
            st.cp90_hi
        );
    }
    let hg = &out.scorecard.hole_gap_hypothesis;
    assert_eq!(hg.releases_with_omitted_holes, 2);
    assert_eq!(hg.true_positives, 2);
    assert_eq!(hg.false_positives, 0);
    assert_eq!(hg.false_negatives, 0);

    // NDJSON contains 12 per-release flag events + 1 campaign summary line.
    let ndjson_lines: Vec<&str> = out.rendered.lines().collect();
    assert_eq!(ndjson_lines.len(), 13);
    assert!(ndjson_lines[12].contains("\"releases\":12"));
    assert!(ndjson_lines[12].contains("\"clean_flags\":0"));

    // Byte-identical deterministic rerun without export produces identical scorecard & rendered NDJSON.
    let rerun_args = parse_junior_campaign_args(&argv(&[
        "--seed",
        "2026350",
        "--replicates",
        "2",
        "--holes",
        "6",
        "--json",
    ]))
    .expect("parse rerun args");
    let rerun = run_junior_campaign(&tmp.0, &rerun_args).expect("rerun succeeds");
    assert_eq!(out.rendered, rerun.rendered);
    assert_eq!(out.scorecard, rerun.scorecard);

    // Human mode renders PASS summary + all 6 class rows.
    let human_args = parse_junior_campaign_args(&argv(&[
        "--seed",
        "2026350",
        "--replicates",
        "2",
        "--holes",
        "6",
    ]))
    .expect("parse human args");
    let human = run_junior_campaign(&tmp.0, &human_args).expect("human run");
    assert!(human.rendered.contains("junior-campaign: PASS releases=12"));
    assert!(human.rendered.contains("hole_gap_hypothesis"));
    assert!(human.rendered.contains(SYNTHETIC_JUNIOR_LABEL));

    // Exported worksheets carry synthetic label and zero sealed seed-class leakage.
    for path in &out.exported_files {
        let text = fs::read_to_string(path).expect("read exported worksheet");
        assert!(text.contains("schema = \"fmine.drill-release-check.v1\""));
        assert!(text.contains("evidence = \"synthetic\""));
        assert!(text.contains(SYNTHETIC_JUNIOR_LABEL));
        for forbidden in [
            "HeadlineCarriedByInclusion",
            "OmittedHoles",
            "NoTrueWidth",
            "MetalEquivalentUnstatedTerms",
            "UnstatedCutoffOrDilution",
            "JuniorSeedClass",
        ] {
            assert!(
                !text.contains(forbidden),
                "worksheet {} leaked sealed token {forbidden}",
                path.display()
            );
        }
    }

    // 2. Real Cross-CLI E2E: run `fmine screen target --docs <export_dir> --json` directly on the
    // exported blind worksheets and assert every worksheet parses, passes with 0 refusals, and
    // surfaces all 5 selective-reporting flag families.
    let cli_args = argv(&[
        "screen",
        "target",
        "--docs",
        export_dir.to_str().unwrap(),
        "--json",
    ]);
    let (cli_stdout, exit_code) = fmine_cli::run(&cli_args, &workspace_root());
    assert_eq!(
        exit_code, 0,
        "fmine screen target must inspect all 12 exported blind junior worksheets cleanly: {cli_stdout}"
    );
    assert!(cli_stdout.contains("\"verb\":\"screen target\""));
    assert!(cli_stdout.contains("\"refused\":0"), "stdout: {cli_stdout}");
    for expected_flag in [
        "remainder_below_cutoff",
        "hole_sequence_gap",
        "no_true_width",
        "metal_equivalent_unstated_terms",
        "unstated_cutoff_or_dilution",
    ] {
        assert!(
            cli_stdout.contains(expected_flag),
            "fmine screen target missed expected flag {expected_flag}: {cli_stdout}"
        );
    }
}

#[test]
fn junior_campaign_refuses_invalid_bounds_protected_dirs_and_overwrites() {
    let tmp = TempDir::new("neg");

    // 1. Out-of-domain bounds refuse with FMINE-REF-109.
    for bad in [
        vec!["--replicates", "0"],
        vec!["--replicates", "51"],
        vec!["--holes", "3"],
        vec!["--holes", "65"],
    ] {
        let args = parse_junior_campaign_args(&argv(&bad)).expect("args parse");
        let err = run_junior_campaign(&tmp.0, &args).expect_err("must refuse");
        assert_eq!(
            err.code,
            RefusalCode::OutsidePhysicalDomain109.as_str(),
            "bad={bad:?}"
        );
    }

    // 2. Protected workspace directories refuse export with FMINE-REF-301.
    for protected in [
        ".beads/junior_pack",
        "corpus_of_input_docs/junior_pack",
        ".git/junior_pack",
    ] {
        let args = parse_junior_campaign_args(&argv(&[
            "--replicates",
            "1",
            "--export-docs",
            tmp.0.join(protected).to_str().unwrap(),
        ]))
        .expect("parse protected");
        let err = run_junior_campaign(&tmp.0, &args).expect_err("protected dir must refuse");
        assert_eq!(
            err.code,
            RefusalCode::MnpiWall301.as_str(),
            "protected={protected}"
        );
    }

    // 3. Overwriting an existing exported worksheet refuses with FMINE-REF-507.
    let dir = tmp.0.join("pack_once");
    let once = parse_junior_campaign_args(&argv(&[
        "--replicates",
        "1",
        "--export-docs",
        dir.to_str().unwrap(),
    ]))
    .expect("parse once");
    run_junior_campaign(&tmp.0, &once).expect("first export succeeds");
    let second_err = run_junior_campaign(&tmp.0, &once).expect_err("overwrite must refuse");
    assert_eq!(
        second_err.code,
        RefusalCode::FrozenRecordMutation507.as_str()
    );

    // 4. Usage errors fail closed.
    assert!(parse_junior_campaign_args(&argv(&["--bogus"])).is_err());
    assert!(parse_junior_campaign_args(&argv(&["--seed", "abc"])).is_err());
    assert!(
        parse_junior_campaign_args(&argv(&["--replicates", "1", "--replicates", "2"])).is_err()
    );
}
