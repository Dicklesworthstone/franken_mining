#![allow(
    clippy::expect_used,
    clippy::unwrap_used,
    clippy::panic,
    reason = "integration test assertions permit unwrap/expect/panic per AGENTS.md"
)]
include!("../../xtask/testdata/recon_contract.rs");

use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

static NEXT: AtomicU64 = AtomicU64::new(0);

fn run_with_registry(model: &str, format: &str, registry: Option<&str>) -> (i32, String) {
    let root = std::env::temp_dir().join(format!(
        "fmine-power-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::create_dir(&root).unwrap();
    std::fs::write(root.join("balance.toml"), model).unwrap();
    if let Some(text) = registry {
        std::fs::create_dir(root.join("registries")).unwrap();
        std::fs::write(root.join("registries/ffactors.toml"), text).unwrap();
    }
    let output = Command::new(env!("CARGO_BIN_EXE_fmine"))
        .args(["recon", "run", "--input", "balance.toml", "--workspace"])
        .arg(&root)
        .args(["--format", format])
        .output()
        .unwrap();
    let _ = std::fs::remove_dir_all(root);
    (
        output.status.code().unwrap_or(-1),
        String::from_utf8(output.stdout).unwrap(),
    )
}

mod gold_pack {
    use super::*;
    use fmine_io::omf::json::{Json, parse};
    const GOLD: &str = include_str!("../../../tests/recon/gold_pack.toml");
    const DEFINITIONS: &str = include_str!("../../../registries/ffactors.toml");

    #[test]
    fn gold_pack_replays_stock_build_draw_and_hidden_deviations() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let run_pack = || {
            Command::new(env!("CARGO_BIN_EXE_fmine"))
                .current_dir(&root)
                .args([
                    "recon",
                    "run",
                    "--input",
                    "tests/recon/gold_pack.toml",
                    "--json",
                ])
                .output()
                .unwrap()
        };
        let output = run_pack();
        let doc = parse(&output.stdout).unwrap();
        assert!(output.status.success(), "{doc:?}");
        assert_eq!(run_pack().stdout, output.stdout);
        let p = doc.get("payload").unwrap();
        for (key, text) in [("source", GOLD), ("registry", DEFINITIONS)] {
            let digest = sha256(text.as_bytes()).to_string();
            assert_eq!(
                p.get(key).unwrap().get("sha256").and_then(Json::as_str),
                Some(digest.as_str())
            );
        }
        for (key, expected) in [
            ("comparisons", 24),
            ("reproduced", 23),
            ("review_count", 4),
            ("compensation_count", 2),
        ] {
            assert_eq!(p.get(key).and_then(Json::u64), Some(expected), "{key}");
        }
        assert_eq!(p.get("all_reproduced").and_then(Json::as_bool), Some(false));
        let rows = p.get("quarters").and_then(Json::as_array).unwrap();
        assert_eq!(rows.len(), 8);
        // DESIGN. Independent ratios in source order, including the reverse-direction control.
        for (i, (delivered, residual, ratios)) in [
            ("1080/1", "-180/1", ["6/5", "5/6", "1/1"]),
            ("1120/1", "0/1", ["1/1", "1/1", "1/1"]),
            ("1050/1", "0/1", ["21/20", "1/1", "21/20"]),
            ("1000/1", "0/1", ["1/1", "1/1", "1/1"]),
            ("1000/1", "0/1", ["1/1", "1/1", "1/1"]),
            ("900/1", "100/1", ["9/10", "10/9", "1/1"]),
            ("950/1", "-95/1", ["1/1", "9/10", "9/10"]),
            ("1050/1", "0/1", ["1/1", "1/1", "1/1"]),
        ]
        .into_iter()
        .enumerate()
        {
            let row = &rows[i];
            assert_eq!(
                row.get("delivered_au_kg").and_then(Json::as_str),
                Some(delivered)
            );
            assert_eq!(
                row.get("mill_minus_delivery_au_kg").and_then(Json::as_str),
                Some(residual)
            );
            assert_eq!(
                row.get("mutual_compensation").and_then(Json::as_bool),
                Some(matches!(i, 0 | 5))
            );
            assert_eq!(
                row.get("review").and_then(Json::as_bool),
                Some(matches!(i, 0 | 4..=6))
            );
            let factors = row.get("factors").and_then(Json::as_array).unwrap();
            assert_eq!(factors.len(), 3);
            for (j, f) in factors.iter().enumerate() {
                let key = format!("F{}_metal_au@v1", j + 1);
                assert_eq!(f.get("key").and_then(Json::as_str), Some(key.as_str()));
                assert_eq!(f.get("ratio").and_then(Json::as_str), Some(ratios[j]));
                assert_eq!(
                    f.get("reproduced").and_then(Json::as_bool),
                    Some((i, j) != (4, 1))
                );
            }
        }
        let (code, md) = run_with_registry(GOLD, "markdown", Some(DEFINITIONS));
        assert_eq!(code, 0, "{md}");
        assert!(md.contains("23 of 24 pack ratios reproduced"));
        assert!(
            md.contains("1000 | 1200 | 100 | 220 | 1080 | 900 | -180 | **offsetting deviations**")
        );
        assert!(md.contains("100.0000% | 98.0000% | **mismatch**"));
        assert!(md.contains("No site attestation"));
    }

    #[test]
    fn pack_precision_and_registered_review_threshold_are_independent() {
        let exact = GOLD.replace("pack_tolerance_bps = 1", "pack_tolerance_bps = 0");
        let wider = DEFINITIONS.replace("mutual_comp_tol_bps = 500", "mutual_comp_tol_bps = 2000");
        for (pack, registry, matches, masked) in [
            (exact.as_str(), DEFINITIONS, 20, 2),
            (GOLD, wider.as_str(), 23, 0),
            (&GOLD.replace("\"0.98\"", "1"), DEFINITIONS, 24, 2),
        ] {
            let (code, output) = run_with_registry(pack, "json", Some(registry));
            assert_eq!(code, 0, "{output}");
            let doc = parse(output.as_bytes()).unwrap();
            let p = doc.get("payload").unwrap();
            assert_eq!(p.get("reproduced").and_then(Json::u64), Some(matches));
            assert_eq!(
                p.get("compensation_count").and_then(Json::u64),
                Some(masked)
            );
            assert_eq!(
                p.get("all_reproduced").and_then(Json::as_bool),
                Some(matches == 24)
            );
        }
    }

    #[test]
    fn gold_pack_rejects_unmatched_or_unusable_inputs_without_partial_output() {
        for (from, to, why) in [
            ("F2_metal_au@v1", "F2_metal_au@v2", "FMINE-REF-107"),
            ("F1_metal_au@v1", "F1_tonnes@v1", "FMINE-REF-107"),
            ("open_pit_standard", "other", "FMINE-REF-107"),
            ("project_100_pct", "attributable", "FMINE-REF-107"),
            (
                "mill_stream = \"North",
                "mill_stream = \"South",
                "FMINE-REF-102",
            ),
            (
                "closing_au_kg = 220",
                "",
                "missing required field closing_au_kg",
            ),
            (
                "opening_au_kg = 220",
                "opening_au_kg = 221",
                "FMINE-REF-102",
            ),
            ("2025Q4", "2025Q3", "FMINE-REF-102"),
            ("2024Q2", "2024Q3", "FMINE-REF-102"),
            (
                "resource_au_kg = 1000",
                "resource_au_kg = 0",
                "FMINE-REF-109",
            ),
            (
                "closing_au_kg = 220",
                "closing_au_kg = 1300",
                "FMINE-REF-109",
            ),
            (
                "mill_feed_au_kg = 900",
                "mill_feed_au_kg = -1",
                "FMINE-REF-109",
            ),
            ("pack_f3_ratio = 1", "pack_f3_ratio = -1", "FMINE-REF-109"),
        ] {
            let edited = GOLD.replacen(from, to, 1);
            let (code, msg) = run_with_registry(&edited, "json", Some(DEFINITIONS));
            assert_ne!(code, 0, "{from}");
            assert!(msg.contains(why), "{from}: {msg}");
            assert!(!msg.contains("fmine.gold-pack-result.v1"));
        }
        let bad = DEFINITIONS.replace("plant_period", "mined_polygon_period");
        let (code, msg) = run_with_registry(GOLD, "json", Some(&bad));
        assert_ne!(code, 0);
        assert!(msg.contains("FMINE-REF-107"), "{msg}");
    }
}
