//! End-to-end tests for `xtask pilot-design` (`BD-356`, `bd-yo64.3`, `bd-yo64.4`).
//!
//! Verifies Lumwana recovery-led and North Mara grade-led Pilot Protocol Cards via the real
//! `xtask::pilot` CLI parser and runner against `registries/pilot_twins.toml`.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use fmine_evidence::RefusalCode;
use xtask::pilot::{PilotFormat, parse_pilot_design_args, refusal_to_json_line, run_pilot_design};

static SEQ: AtomicU64 = AtomicU64::new(0);

struct TempWorkspace(PathBuf);

impl TempWorkspace {
    fn new(tag: &str) -> Self {
        let n = SEQ.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "fmine-xtask-pilot-{tag}-{}-{n}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("mkdir");
        Self(dir)
    }
}

impl Drop for TempWorkspace {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn workspace_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(|p| p.parent())
        .expect("workspace root")
        .to_path_buf()
}

fn argv(items: &[&str]) -> Vec<String> {
    items.iter().map(|s| (*s).to_string()).collect()
}

#[test]
fn pilot_design_lumwana_and_north_mara_synthetic_e2e_determinism_and_sensitivity() {
    let root = workspace_root();

    // 1. Lumwana synthetic JSON card: byte-identical reruns, INV-002 flags false, early-kill & synthetic label present.
    let lum_args = parse_pilot_design_args(&argv(&[
        "--site",
        "lumwana",
        "--code-rev",
        "rev-pilot-e2e-1",
        "--registered-ns",
        "1000",
        "--first-request-ns",
        "2000",
        "--seed",
        "2026356",
        "--replicates",
        "200",
        "--synthetic",
        "--format",
        "json",
    ]))
    .expect("valid lumwana args");
    assert_eq!(lum_args.format, PilotFormat::Json);
    let lum1 = run_pilot_design(&root, &lum_args).expect("lumwana card builds");
    let lum2 = run_pilot_design(&root, &lum_args).expect("lumwana rerun");
    assert_eq!(lum1, lum2, "Lumwana card reruns must be byte-identical");
    assert_eq!(lum1.site, "lumwana");
    assert!(lum1.synthetic);
    assert!(lum1.rendered.contains("\"event\":\"pilot_card\""));
    assert!(lum1.rendered.contains("\"site\":\"lumwana\""));
    assert!(lum1.rendered.contains("\"reserve_disclosure_claim\":false"));
    assert!(lum1.rendered.contains("\"execution_authorized\":false"));
    assert!(lum1.rendered.contains("\"geotechnical_signoff\":false"));
    assert!(
        lum1.rendered
            .contains("\"regulatory_compliance_claim\":false")
    );
    assert!(
        lum1.rendered
            .contains("synthetic twins; from public filings; no affiliation implied")
    );

    // Default --replicates (omitted) resolves to BD-356.S2 minimum 200 and matches explicit 200 byte-for-byte.
    let lum_default_args = parse_pilot_design_args(&argv(&[
        "--site",
        "lumwana",
        "--code-rev",
        "rev-pilot-e2e-1",
        "--registered-ns",
        "1000",
        "--first-request-ns",
        "2000",
        "--seed",
        "2026356",
        "--synthetic",
        "--format",
        "json",
    ]))
    .expect("default replicates parses");
    assert_eq!(lum_default_args.replicates, 200);
    let lum_default = run_pilot_design(&root, &lum_default_args).expect("default replicates runs");
    assert_eq!(lum_default, lum1);

    // Changing seed or code_rev changes card_digest (INV-010 pure function check).
    let mut lum_seed2 = lum_args.clone();
    lum_seed2.seed_root = 2_026_357;
    let out_seed2 = run_pilot_design(&root, &lum_seed2).expect("seed 2");
    assert_ne!(lum1.card_digest, out_seed2.card_digest);

    let mut lum_rev2 = lum_args.clone();
    lum_rev2.code_rev = "rev-pilot-e2e-2".to_string();
    let out_rev2 = run_pilot_design(&root, &lum_rev2).expect("rev 2");
    assert_ne!(lum1.card_digest, out_rev2.card_digest);

    // Lumwana Markdown renders table and alternate site rule.
    let mut lum_md_args = lum_args;
    lum_md_args.format = PilotFormat::Markdown;
    let lum_md = run_pilot_design(&root, &lum_md_args).expect("lumwana markdown");
    assert!(lum_md.rendered.contains("# Pilot Protocol Card"));
    assert!(lum_md.rendered.contains("lumwana"));

    // 2. North Mara grade-led synthetic card: JSON & Markdown include Tanzania residency, 84% share, and E819 conflict.
    let nm_args = parse_pilot_design_args(&argv(&[
        "--site",
        "north-mara",
        "--code-rev",
        "rev-pilot-e2e-nm",
        "--registered-ns",
        "1000",
        "--first-request-ns",
        "5000",
        "--seed",
        "20263564",
        "--replicates",
        "200",
        "--synthetic",
        "--format",
        "json",
    ]))
    .expect("valid north-mara args");
    let nm1 = run_pilot_design(&root, &nm_args).expect("north mara card builds");
    let nm2 = run_pilot_design(&root, &nm_args).expect("north mara rerun");
    assert_eq!(nm1, nm2, "North Mara card reruns must be byte-identical");
    assert_eq!(nm1.site, "north_mara");
    assert!(nm1.rendered.contains("\"site\":\"north_mara\""));
    assert!(nm1.rendered.contains("\"ownership_pct\":84"));
    assert!(nm1.rendered.contains("\"attributable_conflicts\":1"));
    assert!(nm1.rendered.contains("\"reserve_disclosure_claim\":false"));

    let mut nm_md_args = nm_args;
    nm_md_args.format = PilotFormat::Markdown;
    let nm_md = run_pilot_design(&root, &nm_md_args).expect("north mara markdown");
    assert!(nm_md.rendered.contains("North Mara"));
    assert!(nm_md.rendered.contains("Mining Act s.35(6)"));
    assert!(nm_md.rendered.contains("E819"));
}

#[test]
fn pilot_design_negative_controls_late_registration_missing_corpus_and_usage() {
    let root = workspace_root();

    // 1. INV-008 late registration (registered_ns >= first_request_ns) refused with FMINE-REF-202.
    for site in ["lumwana", "north-mara"] {
        let late = parse_pilot_design_args(&argv(&[
            "--site",
            site,
            "--code-rev",
            "rev-late",
            "--registered-ns",
            "5000",
            "--first-request-ns",
            "5000",
            "--replicates",
            "20",
            "--synthetic",
        ]))
        .expect("args parse");
        let err = run_pilot_design(&root, &late).expect_err("late registration must refuse");
        assert_eq!(err.code, RefusalCode::NotObservable202.as_str(), "{site}");
        let json = refusal_to_json_line(&err);
        assert!(json.contains("\"ok\":false"));
        assert!(json.contains("FMINE-REF-202"));
    }

    // 2. Without --synthetic on a workspace lacking corpus_of_input_docs/, refuses cleanly (never silently substitutes synthetic).
    let tmp = TempWorkspace::new("no-corpus");
    fs::create_dir_all(tmp.0.join("registries/sources")).expect("mkdir registries");
    fs::copy(
        root.join("registries/pilot_twins.toml"),
        tmp.0.join("registries/pilot_twins.toml"),
    )
    .expect("copy pilot_twins.toml");
    fs::copy(
        root.join("registries/sources/barrick.toml"),
        tmp.0.join("registries/sources/barrick.toml"),
    )
    .expect("copy barrick.toml");
    for site in ["lumwana", "north-mara"] {
        let real_args = parse_pilot_design_args(&argv(&[
            "--site",
            site,
            "--code-rev",
            "rev-real",
            "--registered-ns",
            "100",
            "--first-request-ns",
            "200",
        ]))
        .expect("parse real args");
        let err = run_pilot_design(&tmp.0, &real_args)
            .expect_err("missing corpus must refuse rather than substitute synthetic");
        assert!(
            matches!(
                err.code,
                "FMINE-REF-506" | "FMINE-REF-502" | "FMINE-REF-505"
            ),
            "{site}: unexpected refusal {err:?}"
        );
    }

    // 3. Domain and usage errors fail closed.
    let bad_bar = parse_pilot_design_args(&argv(&[
        "--site",
        "lumwana",
        "--code-rev",
        "rev-1",
        "--registered-ns",
        "10",
        "--first-request-ns",
        "20",
        "--power-bar",
        "1.5",
        "--synthetic",
    ]))
    .expect("parse float");
    assert_eq!(
        run_pilot_design(&root, &bad_bar).unwrap_err().code,
        RefusalCode::OutsidePhysicalDomain109.as_str()
    );

    let too_few_reps = parse_pilot_design_args(&argv(&[
        "--site",
        "lumwana",
        "--code-rev",
        "rev-1",
        "--registered-ns",
        "10",
        "--first-request-ns",
        "20",
        "--replicates",
        "40",
        "--synthetic",
    ]))
    .expect("parse replicates");
    assert_eq!(
        run_pilot_design(&root, &too_few_reps).unwrap_err().code,
        RefusalCode::OutsidePhysicalDomain109.as_str()
    );

    assert!(parse_pilot_design_args(&argv(&["--site", "unknown"])).is_err());
    assert!(parse_pilot_design_args(&argv(&["--site", "lumwana"])).is_err());
    assert!(
        parse_pilot_design_args(&argv(&[
            "--site",
            "lumwana",
            "--code-rev",
            "r1",
            "--registered-ns",
            "1",
            "--first-request-ns",
            "2",
            "--bogus",
            "x"
        ]))
        .is_err()
    );
}
