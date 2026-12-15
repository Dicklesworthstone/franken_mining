//! End-to-end CLI integration tests for `fmine plant met-import` (`BD-336` / `bd-chwo`).
//!
//! Exercises the real `fmine_cli::run` pipeline against committed workspace registries
//! (`registries/io_dialects.toml`, `units.toml`, `crs.toml`) and a real root-last `FMT-CAS-1`
//! directory store on disk.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use fmine_cli::{run, verb_catalog};

static COUNTER: AtomicU64 = AtomicU64::new(0);

struct TempDir(PathBuf);

impl TempDir {
    fn new(tag: &str) -> Self {
        let n = COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "fmine-cli-plant-met-import-{tag}-{}-{n}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("create temp dir");
        Self(dir)
    }

    fn path(&self) -> &Path {
        &self.0
    }

    fn write(&self, name: &str, body: &str) -> PathBuf {
        let p = self.0.join(name);
        fs::write(&p, body).expect("write fixture csv");
        p
    }
}

impl Drop for TempDir {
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

fn run_cli(args: &[&str]) -> (u8, String) {
    let owned: Vec<String> = args.iter().map(|s| (*s).to_string()).collect();
    let (stdout, code) = run(&owned, &workspace_root());
    (code, stdout)
}

fn extract_json_str<'a>(haystack: &'a str, key: &str) -> &'a str {
    let needle = format!("\"{key}\":\"");
    let start = haystack.find(&needle).expect("json key present") + needle.len();
    let end = haystack[start..]
        .find('"')
        .expect("closing quote for json string");
    &haystack[start..start + end]
}

const NO_CLAIM_PREFIX: &str =
    "Parity checks arithmetic reproduction against the site's own printed metallurgical balance";

const BALANCE_CSV: &str = "\
PERIOD,STREAM,DRY_TONNES,SPECIES,GRADE_PCT,CONTAINED_T,METHOD,STATED_RECOVERY_PCT,STATED_METHOD,PHYSICAL_START_NS,PHYSICAL_END_NS,COLLECTION_NS,AVAILABILITY_NS
2026-01,Feed,2000000,CuT,0.60,12000,Measured,91.9,Unstated,1000,2000,2000,3000
2026-01,Concentrate,50000,CuT,22,11000,Measured,91.9,Unstated,1000,2000,2000,3000
2026-01,Tail,1950000,CuT,0.05,975,Measured,91.9,Unstated,1000,2000,2000,3000
2026-02,Feed,2000000,CuT,0.60,12000,Measured,91.7,Mass_Measured,4000,5000,5000,6000
2026-02,Concentrate,50000,CuT,22,11000,Measured,91.7,Mass_Measured,4000,5000,5000,6000
2026-02,Tail,1950000,CuT,0.05,975,Measured,91.7,Mass_Measured,4000,5000,5000,6000
2026-03,Feed,2000000,CuT,0.60,12000,Measured,92,Unstated,7000,8000,8000,9000
2026-03,Concentrate,50000,CuT,22,11000,Measured,92,Unstated,7000,8000,8000,9000
2026-03,Tail,1950000,CuT,0.05,975,Measured,92,Unstated,7000,8000,8000,9000
";

const BALANCE_RELABELLED_PERMUTED_CSV: &str = "\
PERIOD,STREAM,DRY_KT,SPECIES,GRADE_GPT,CONTAINED_T,METHOD,STATED_RECOVERY_PCT,STATED_METHOD,PHYSICAL_START_NS,PHYSICAL_END_NS,COLLECTION_NS,AVAILABILITY_NS
2026-03,Tail,1950,CuT,500,975,Measured,92,Unstated,7000,8000,8000,9000
2026-01,Concentrate,50,CuT,220000,11000,Measured,91.9,Unstated,1000,2000,2000,3000
2026-02,Feed,2000,CuT,6000,12000,Measured,91.7,Mass_Measured,4000,5000,5000,6000
2026-03,Feed,2000,CuT,6000,12000,Measured,92,Unstated,7000,8000,8000,9000
2026-01,Tail,1950,CuT,500,975,Measured,91.9,Unstated,1000,2000,2000,3000
2026-02,Concentrate,50,CuT,220000,11000,Measured,91.7,Mass_Measured,4000,5000,5000,6000
2026-03,Concentrate,50,CuT,220000,11000,Measured,92,Unstated,7000,8000,8000,9000
2026-01,Feed,2000,CuT,6000,12000,Measured,91.9,Unstated,1000,2000,2000,3000
2026-02,Tail,1950,CuT,500,975,Measured,91.7,Mass_Measured,4000,5000,5000,6000
";

const SAMPLER_CSV: &str = "\
SAMPLER_ID,STREAM,LOT_ID,INCREMENTS,CUT_INTERVAL_S,PHYSICAL_START_NS,PHYSICAL_END_NS,COLLECTION_NS,AVAILABILITY_NS
SMP-HEAD-01,Feed,LOT-2026-01,48,1800,1000,2000,2000,3000
SMP-TAIL-01,Tail,LOT-2026-01,48,1800,1000,2000,2000,3000
";

const ASSAY_CSV: &str = "\
SAMPLE_ID,LAB,METHOD,BATCH,CERTIFICATE,CRM_RESULTS,SPECIES,ASSAY_PCT,DETECTION_LIMIT_PCT,PHYSICAL_START_NS,PHYSICAL_END_NS,COLLECTION_NS,AVAILABILITY_NS
S-001,SiteLab,4Acid-ICP,B-2026-01,CERT-101,OREAS-905:ok,CuT,0.60,0.005,1000,2000,2000,3000
S-002,SiteLab,4Acid-ICP,B-2026-01,CERT-101,OREAS-905:ok,CuT,22.0,0.005,1000,2000,2000,3000
";

const SHIPMENT_CSV: &str = "\
LOT_ID,WET_TONNES,MOISTURE_PCT,DRY_TONNES,SELLER_CU_PCT,BUYER_CU_PCT,UMPIRE_CU_PCT,SETTLEMENT_CU_PCT,PHYSICAL_START_NS,PHYSICAL_END_NS,COLLECTION_NS,AVAILABILITY_NS
SHIP-01,10000,10,9000,22.00,21.80,21.92,21.92,1000,2000,2000,3000
";

const FEED_TAG_CSV: &str = "\
PERIOD_OR_LOT,FRESH_FRACTION,TRANSITIONAL_FRACTION,PHYSICAL_START_NS,PHYSICAL_END_NS,COLLECTION_NS,AVAILABILITY_NS
2026-01,0.85,0.15,1000,2000,2000,3000
2026-02,0.70,0.25,4000,5000,5000,6000
";

mod composites {
    use super::{TempDir, run_cli};
    use fmine_io::omf::json::{Json, parse};

    const BAL: &str = include_str!("../../../tests/plant/composite_balance.csv");
    const SMP: &str = include_str!("../../../tests/plant/composite_sampler.csv");
    const LAB: &str = include_str!("../../../tests/plant/composite_assay.csv");

    fn run(balance: &str, sampler: &str, assay: &str, markdown: bool) -> String {
        let tmp = TempDir::new("composites");
        let bal = tmp.write("balance.csv", balance);
        let smp = tmp.write("sampler.csv", sampler);
        let lab = tmp.write("assay.csv", assay);
        let cas = tmp.path().join("cas");
        let mut args = vec![
            "plant",
            "met-import",
            "--cas",
            cas.to_str().unwrap(),
            "--balance",
            bal.to_str().unwrap(),
            "--sampler",
            smp.to_str().unwrap(),
            "--assay",
            lab.to_str().unwrap(),
        ];
        if markdown {
            args.extend(["--format", "markdown"]);
        } else {
            args.push("--json");
        }
        let (exit, out) = run_cli(&args);
        assert_eq!(exit, 0, "{out}");
        out
    }

    fn check(balance: &str, sampler: &str, assay: &str) -> Json {
        let result = parse(run(balance, sampler, assay, false).as_bytes()).unwrap();
        result
            .get("payload")
            .unwrap()
            .get("composite_review")
            .unwrap()
            .clone()
    }

    fn months(review: &Json) -> &[Json] {
        review.get("months").unwrap().as_array().unwrap()
    }

    #[test]
    fn statement_parity_survives_a_different_assay_and_a_late_result() {
        let out = run(BAL, SMP, LAB, false);
        assert_eq!(out, run(BAL, SMP, LAB, false));
        let parsed = parse(out.as_bytes()).unwrap();
        let payload = parsed.get("payload").unwrap();
        assert_eq!(months(payload).len(), 3);
        for statement in months(payload) {
            assert_eq!(
                statement.get("state").unwrap().as_str(),
                Some("state_i_reproduced")
            );
        }
        let review = payload.get("composite_review").unwrap();
        assert_eq!(review.get("review").unwrap().u64(), Some(1));
        assert_eq!(review.get("held").unwrap().u64(), Some(1));
        let rows = months(review);
        assert_eq!(rows[0].get("status").unwrap().as_str(), Some("consistent"));
        assert_eq!(rows[1].get("status").unwrap().as_str(), Some("review"));
        let feb = rows[1].get("comparison").unwrap();
        // 10,000 dry tonnes at 1.04% yield 104 t, versus 91 + 9 t out.
        // 100 * 91 / 104 = 87.5%. The assay became available exactly at the cut.
        assert_eq!(feb.get("recovery_pct").unwrap().as_str(), Some("175/2"));
        assert_eq!(feb.get("matches_printed"), Some(&Json::Bool(false)));
        assert_eq!(feb.get("unaccounted_t").unwrap().as_str(), Some("4"));
        let feed = &feb.get("streams").unwrap().as_array().unwrap()[0];
        assert_eq!(
            feed.get("assay_minus_balance_t").unwrap().as_str(),
            Some("4")
        );
        assert_eq!(feed.get("certificate").unwrap().as_str(), Some("Check-201"));
        for key in ["balance_row", "sampler_row", "assay_row"] {
            assert_eq!(feed.get(key).unwrap().u64(), Some(5));
        }
        assert_eq!(rows[2].get("comparison"), Some(&Json::Null));
        assert!(!out.contains("Check-301"));
        let md = run(BAL, SMP, LAB, true);
        assert!(md.contains("2025-03 · CuT · close 2025-04-02T00:00:00Z"));
        assert!(md.contains("87.5% (outside printed interval)"));
        assert!(md.contains("| Feed | Feb-F | Check-201 | 5 / 5 / 5 | 100 | 104 | 4 |"));
        assert!(md.contains("FMINE-REF-201") && md.contains("Mar-F"));
    }

    #[test]
    fn compare_sampler_cuts_to_the_calendar_without_assuming_uptime() {
        let sampler = |n| SMP.replace("Jan-head,1488,", &format!("Jan-head,{n},"));
        for n in [1, 1489, u64::MAX] {
            let report = check(BAL, &sampler(n), LAB);
            let jan = &months(&report)[0];
            assert_eq!(jan.get("comparison"), Some(&Json::Null));
            assert_eq!(
                jan.get("refusal").unwrap().get("code").unwrap().as_str(),
                Some("FMINE-REF-102")
            );
        }
        let report = check(BAL, &sampler(1400), LAB);
        let jan = &months(&report)[0];
        assert_eq!(jan.get("status").unwrap().as_str(), Some("review"));
        assert!(
            jan.get("next_check")
                .unwrap()
                .as_str()
                .unwrap()
                .contains("operating hours")
        );
        let c = jan.get("comparison").unwrap();
        assert_eq!(c.get("recovery_pct").unwrap().as_str(), Some("91"));
        let feed = &c.get("streams").unwrap().as_array().unwrap()[0];
        assert_eq!(feed.get("increments").unwrap().u64(), Some(1400));
        assert_eq!(feed.get("calendar_cuts").unwrap().u64(), Some(1488));
    }

    #[test]
    fn missing_ambiguous_or_incompatible_sources_never_impute_a_grade() {
        let duplicate = format!("{LAB}{}\n", LAB.lines().nth(1).unwrap());
        for (balance, sampler, assay, code) in [
            (
                BAL.to_owned(),
                SMP.replace(",Jan-F", ",other"),
                LAB.to_owned(),
                "201",
            ),
            (
                BAL.to_owned(),
                SMP.replace("Feed,Jan-head", "Tail,Jan-head"),
                LAB.to_owned(),
                "102",
            ),
            (
                BAL.to_owned(),
                SMP.to_owned(),
                LAB.replace("101,CuT", "101,Au"),
                "201",
            ),
            (BAL.to_owned(), SMP.to_owned(), duplicate, "507"),
            (
                BAL.to_owned(),
                SMP.to_owned(),
                LAB.replacen("1735689600000000000", "1735689600000000001", 1),
                "102",
            ),
            (
                BAL.to_owned(),
                SMP.to_owned(),
                LAB.replace("101,CuT,1.00", "101,CuT,0.001"),
                "202",
            ),
            (
                BAL.replace("Mass_Measured", "Unstated"),
                SMP.to_owned(),
                LAB.to_owned(),
                "202",
            ),
            (
                BAL.replace(",Jan-F", ","),
                SMP.to_owned(),
                LAB.to_owned(),
                "201",
            ),
        ] {
            let report = check(&balance, &sampler, &assay);
            let jan = &months(&report)[0];
            assert_eq!(jan.get("comparison"), Some(&Json::Null), "{jan:?}");
            assert_eq!(
                jan.get("refusal")
                    .unwrap()
                    .get("code")
                    .unwrap()
                    .as_str()
                    .unwrap(),
                format!("FMINE-REF-{code}")
            );
        }
    }

    #[test]
    fn eight_quarters_replay_each_close_before_later_assays_and_corrections() {
        use fmine_time::CivilDate;
        use std::fmt::Write;
        let start = |i: i32| {
            CivilDate::new(2024 + i / 12, (i % 12 + 1) as u8, 1)
                .unwrap()
                .to_epoch_days()
                * 86_400_000_000_000
        };
        let header = |s: &str| format!("{}\n", s.lines().next().unwrap());
        let mut balance = header(BAL);
        let mut samples = header(SMP);
        let mut assays = header(LAB);
        let mut later = String::new();
        for i in 0..24 {
            let (lo, hi) = (start(i), start(i + 1));
            let cut = hi + 86_400_000_000_000;
            let increments = (hi - lo) / 1_800_000_000_000;
            let month = format!("{}-{:02}", 2024 + i / 12, i % 12 + 1);
            for (role, dry, grade, metal) in [
                ("Feed", 10000, "1", 100),
                ("Concentrate", 1000, "9.1", 91),
                ("Tail", 9000, "0.1", 9),
            ] {
                let id = format!("{month}-{role}");
                writeln!(balance,"{month},{role},{dry},CuT,{grade},{metal},Measured,91.0,Mass_Measured,{lo},{hi},{hi},{cut},{id}").unwrap();
                writeln!(
                    samples,
                    "S-{role},{role},L-{id},{increments},1800,{lo},{hi},{hi},{hi},{id}"
                )
                .unwrap();
                let biased = role == "Feed" && i % 3 == 1;
                let assay = if biased { "1.04" } else { grade };
                if role != "Feed" || i % 3 != 2 {
                    writeln!(
                        assays,
                        "{id},Lab,ICP,B,C-{id},CuT,{assay},0.005,{lo},{hi},{hi},{cut}"
                    )
                    .unwrap();
                }
                if role == "Feed" {
                    writeln!(
                        later,
                        "{id},Lab,ICP,B,LATE-{id},CuT,1.2,0.005,{lo},{hi},{hi},{}",
                        cut + 1
                    )
                    .unwrap();
                }
            }
        }
        let original = check(&balance, &samples, &assays);
        let replay = check(&balance, &samples, &(assays + &later));
        assert_eq!(original, replay);
        assert_eq!(months(&replay).len(), 24);
        assert_eq!(replay.get("held").unwrap().u64(), Some(8));
        assert_eq!(replay.get("review").unwrap().u64(), Some(8));
        for (i, row) in months(&replay).iter().enumerate() {
            assert_eq!(
                row.get("status").unwrap().as_str().unwrap(),
                ["consistent", "review", "held"][i % 3]
            );
        }
    }

    #[test]
    fn two_product_uses_its_own_formula_and_common_bias_can_hide_in_the_rate() {
        let balance = BAL.replace("Mass_Measured", "Two_Product");
        let review = check(&balance, SMP, LAB);
        let feb = months(&review)[1].get("comparison").unwrap();
        // 100 × 9.1 × (1.04 - .1) / (1.04 × (9.1 - .1)).
        assert_eq!(feb.get("recovery_pct").unwrap().as_str(), Some("1645/18"));
        let common = LAB
            .replace("101,CuT,1.00", "101,CuT,1.05")
            .replace("102,CuT,9.10", "102,CuT,9.555")
            .replace("103,CuT,0.10", "103,CuT,0.105");
        let report = check(BAL, SMP, &common);
        let jan = &months(&report)[0];
        let c = jan.get("comparison").unwrap();
        assert_eq!(c.get("recovery_pct").unwrap().as_str(), Some("91"));
        assert_eq!(c.get("unaccounted_t").unwrap().as_str(), Some("0"));
        assert_eq!(jan.get("status").unwrap().as_str(), Some("review"));
    }
}

#[test]
fn shipment_settlements_reconcile_each_source_row_on_exact_dry_copper() {
    use fmine_core::hash::sha256;
    use fmine_io::omf::json::{Json, parse};

    let tmp = TempDir::new("shipment-settlements");
    let balance = tmp.write("balance.csv", BALANCE_CSV);
    let mut source = SHIPMENT_CSV.replace("SHIP-01", "Lot|01");
    source.push_str("Lot|01,10000,10,9000,22,21.8,,22,1000,2000,2000,3500\n");
    let shipment = tmp.write("settlements.csv", &source);
    let cas = tmp.path().join("cas");
    let mut args = vec![
        "plant",
        "met-import",
        "--cas",
        cas.to_str().unwrap(),
        "--balance",
        balance.to_str().unwrap(),
        "--shipment",
        shipment.to_str().unwrap(),
        "--json",
    ];
    let (code, output) = run_cli(&args);
    assert_eq!(code, 0, "{output}");
    let envelope = parse(output.as_bytes()).unwrap();
    let payload = envelope.get("payload").unwrap();
    let rows = payload
        .get("shipment_settlements")
        .unwrap()
        .as_array()
        .unwrap();
    let files = payload.get("files").unwrap().as_array().unwrap();
    let receipt = files
        .iter()
        .find(|f| f.get("family").and_then(Json::as_str) == Some("shipment"))
        .unwrap();
    assert_eq!(rows.len(), 2);
    for (i, row) in rows.iter().enumerate() {
        assert_eq!(row.get("lot_id").and_then(Json::as_str), Some("Lot|01"));
        assert_eq!(
            row.get("source_row_index").and_then(Json::u64),
            Some(i as u64 + 2)
        );
        assert_eq!(row.get("source_cas_root"), receipt.get("cas_root"));
        assert_eq!(
            row.get("source_sha256").unwrap().as_str().unwrap(),
            sha256(source.as_bytes()).to_hex()
        );
    }
    let first = &rows[0];
    assert_eq!(first.get("dry_t").and_then(Json::as_str), Some("9000"));
    assert_eq!(
        first.get("settled_cu_t").and_then(Json::as_str),
        Some("9864/5")
    );
    let assays = first.get("assays").unwrap().as_array().unwrap();
    assert_eq!(assays.len(), 3);
    for (assay, (basis, grade, mass, delta)) in assays.iter().zip([
        ("seller", "11/50", "1980", "-36/5"),
        ("buyer", "109/500", "1962", "54/5"),
        ("umpire", "137/625", "9864/5", "0"),
    ]) {
        assert_eq!(assay.get("basis").and_then(Json::as_str), Some(basis));
        assert_eq!(assay.get("cu_fraction").and_then(Json::as_str), Some(grade));
        assert_eq!(
            assay.get("contained_cu_t").and_then(Json::as_str),
            Some(mass)
        );
        assert_eq!(
            assay
                .get("settlement_minus_assay_cu_t")
                .and_then(Json::as_str),
            Some(delta)
        );
    }
    let later = &rows[1];
    assert_eq!(later.get("availability_ns").and_then(Json::i64), Some(3500));
    assert_eq!(later.get("assays").unwrap().as_array().unwrap().len(), 2);
    assert_eq!(
        later.get("settled_cu_t").and_then(Json::as_str),
        Some("1980")
    );
    args.pop();
    args.extend(["--format", "markdown"]);
    let (code, markdown) = run_cli(&args);
    assert_eq!(code, 0);
    assert!(markdown.contains(r"Lot Lot\|01 (source row index 3"));
    assert!(markdown.contains("| seller | 11/50 | 1980 | -36/5 |"));
}

#[test]
fn plant_met_import_five_family_e2e_determinism_permutation_and_unit_relabelling() {
    let tmp = TempDir::new("five-family-e2e");
    let cas = tmp.path().join("cas");
    let bal = tmp.write("balance.csv", BALANCE_CSV);
    let smp = tmp.write("sampler.csv", SAMPLER_CSV);
    let asy = tmp.write("assay.csv", ASSAY_CSV);
    let shp = tmp.write("shipment.csv", SHIPMENT_CSV);
    let tag = tmp.write("feed_tag.csv", FEED_TAG_CSV);

    let cas_s = cas.to_str().unwrap();
    let bal_s = bal.to_str().unwrap();
    let smp_s = smp.to_str().unwrap();
    let asy_s = asy.to_str().unwrap();
    let shp_s = shp.to_str().unwrap();
    let tag_s = tag.to_str().unwrap();

    let (code1, out1) = run_cli(&[
        "plant",
        "met-import",
        "--cas",
        cas_s,
        "--balance",
        bal_s,
        "--sampler",
        smp_s,
        "--assay",
        asy_s,
        "--shipment",
        shp_s,
        "--feed-tag",
        tag_s,
        "--json",
    ]);
    assert_eq!(code1, 0, "expected exit 0, got: {out1}");
    assert!(out1.contains("\"verb\":\"plant met-import\""));
    assert!(out1.contains("\"status\":\"ok\""));
    assert!(out1.contains("\"reserve_disclosure_claim\":false"));
    assert!(out1.contains("\"execution_authorized\":false"));
    assert!(out1.contains("\"geotechnical_signoff\":false"));
    assert!(out1.contains("\"regulatory_compliance_claim\":false"));
    assert!(out1.contains("\"schema\":\"fmine.plant-met-import.v1\""));
    assert!(
        out1.contains(
            "\"record_counts\":{\"months\":3,\"samplers\":2,\"assays\":2,\"shipments\":1,\"feed_tags\":2}"
        ),
        "unexpected record counts in: {out1}"
    );
    assert!(out1.contains("\"event\":\"met_import_file\",\"family\":\"met_balance_month\""));
    assert!(out1.contains("\"event\":\"met_import_file\",\"family\":\"sampler_record\""));
    assert!(out1.contains("\"event\":\"met_import_file\",\"family\":\"assay_record\""));
    assert!(out1.contains("\"event\":\"met_import_file\",\"family\":\"shipment\""));
    assert!(out1.contains("\"event\":\"met_import_file\",\"family\":\"feed_tag\""));
    assert!(out1.contains(
        "\"period\":\"2026-01\",\"species\":\"CuT\",\"state\":\"state_ii_reconstructed\",\"formula\":\"two_product\""
    ));
    assert!(out1.contains(
        "\"period\":\"2026-02\",\"species\":\"CuT\",\"state\":\"state_i_reproduced\",\"formula\":\"mass_measured\""
    ));
    assert!(out1.contains(
        "\"period\":\"2026-03\",\"species\":\"CuT\",\"state\":\"state_iv_unresolved\",\"formula\":\"ambiguous\""
    ));
    assert!(out1.contains(NO_CLAIM_PREFIX));

    // Byte-identical rerun on the same snapshot.
    let (code2, out2) = run_cli(&[
        "plant",
        "met-import",
        "--cas",
        cas_s,
        "--balance",
        bal_s,
        "--sampler",
        smp_s,
        "--assay",
        asy_s,
        "--shipment",
        shp_s,
        "--feed-tag",
        tag_s,
        "--json",
    ]);
    assert_eq!(code2, 0);
    assert_eq!(out1, out2, "reruns must be byte-identical");

    // Verify root-last FMT-CAS-1 manifest persistence on disk and clean staging dir.
    let cas_root_hex = extract_json_str(&out1, "cas_root");
    assert_eq!(cas_root_hex.len(), 64);
    assert!(
        cas_root_hex
            .bytes()
            .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
    );
    let manifest_path = cas
        .join("manifests")
        .join(&cas_root_hex[..2])
        .join(format!("{cas_root_hex}.casm"));
    assert!(
        manifest_path.is_file(),
        "expected published CAS manifest at {}",
        manifest_path.display()
    );
    assert_eq!(
        fs::read_dir(cas.join("staging")).unwrap().count(),
        0,
        "staging directory must have zero leftover markers after root-last publish"
    );

    // Markdown presentation includes table digest and no-claim boundary.
    let digest1 = extract_json_str(&out1, "table_digest").to_string();
    let (md_code, md_out) = run_cli(&[
        "plant",
        "met-import",
        "--cas",
        cas_s,
        "--balance",
        bal_s,
        "--format",
        "markdown",
    ]);
    assert_eq!(md_code, 0);
    assert!(md_out.contains("# Plant metallurgical balance import and parity"));
    assert!(md_out.contains(&digest1));
    assert!(md_out.contains(NO_CLAIM_PREFIX));

    // Row/period permutation + t<->kt + wt_pct<->g_per_t unit relabelling preserves table_digest!
    let cas_alt = tmp.path().join("cas_alt");
    let bal_alt = tmp.write("balance_alt.csv", BALANCE_RELABELLED_PERMUTED_CSV);
    let (alt_code, alt_out) = run_cli(&[
        "plant",
        "met-import",
        "--cas",
        cas_alt.to_str().unwrap(),
        "--balance",
        bal_alt.to_str().unwrap(),
        "--json",
    ]);
    assert_eq!(alt_code, 0, "relabelled permuted run failed: {alt_out}");
    let digest_alt = extract_json_str(&alt_out, "table_digest");
    assert_eq!(
        digest1, digest_alt,
        "table_digest must be invariant to row/period permutation and t<->kt / wt_pct<->g_per_t relabelling"
    );
}

#[test]
fn plant_met_import_negative_controls_discrepancy_pii_unregistered_conservation_and_usage() {
    let tmp = TempDir::new("neg-controls");
    let cas = tmp.path().join("cas");
    let cas_s = cas.to_str().unwrap();

    // 1. Personal column (OPERATOR_NAME) refused by default (FMINE-REF-303), stripped with --strip-personal.
    let pii_csv = "\
PERIOD,STREAM,DRY_TONNES,SPECIES,GRADE_PCT,METHOD,STATED_RECOVERY_PCT,STATED_METHOD,PHYSICAL_START_NS,PHYSICAL_END_NS,COLLECTION_NS,AVAILABILITY_NS,OPERATOR_NAME
2026-01,Feed,2000000,CuT,0.60,Measured,91.9,Unstated,1000,2000,2000,3000,Alice Private
2026-01,Concentrate,50000,CuT,22,Measured,91.9,Unstated,1000,2000,2000,3000,Bob Private
2026-01,Tail,1950000,CuT,0.05,Measured,91.9,Unstated,1000,2000,2000,3000,Carol Private
";
    let pii_path = tmp.write("pii.csv", pii_csv);
    let (pii_code, pii_out) = run_cli(&[
        "plant",
        "met-import",
        "--cas",
        cas_s,
        "--balance",
        pii_path.to_str().unwrap(),
        "--json",
    ]);
    assert_ne!(pii_code, 0);
    assert!(pii_out.contains("FMINE-REF-303"), "got: {pii_out}");

    let (strip_code, strip_out) = run_cli(&[
        "plant",
        "met-import",
        "--cas",
        cas_s,
        "--balance",
        pii_path.to_str().unwrap(),
        "--strip-personal",
        "--json",
    ]);
    assert_eq!(strip_code, 0, "strip failed: {strip_out}");
    assert!(strip_out.contains("\"personal_excluded\":1"));
    assert!(!strip_out.contains("Alice Private"));
    assert!(!strip_out.contains("Bob Private"));
    assert!(!strip_out.contains("Carol Private"));

    // 2. Unregistered column -> FMINE-REF-107.
    let unreg_path = tmp.write(
        "unreg.csv",
        "PERIOD,STREAM,DRY_TONNES,UNDECLARED_COL\n2026-01,Feed,2000000,99\n",
    );
    let (unreg_code, unreg_out) = run_cli(&[
        "plant",
        "met-import",
        "--cas",
        cas_s,
        "--balance",
        unreg_path.to_str().unwrap(),
        "--json",
    ]);
    assert_ne!(unreg_code, 0);
    assert!(unreg_out.contains("FMINE-REF-107"), "got: {unreg_out}");

    // 3. Swapped concentrate and tailings grades -> State iii discrepancy finding (exit 0 + CERT-MET-GRADE-ORDER).
    let swapped_csv = "\
PERIOD,STREAM,DRY_TONNES,SPECIES,GRADE_PCT,METHOD,STATED_RECOVERY_PCT,STATED_METHOD,PHYSICAL_START_NS,PHYSICAL_END_NS,COLLECTION_NS,AVAILABILITY_NS
2026-01,Feed,2000000,CuT,0.60,Measured,91.9,Unstated,1000,2000,2000,3000
2026-01,Concentrate,50000,CuT,0.05,Measured,91.9,Unstated,1000,2000,2000,3000
2026-01,Tail,1950000,CuT,22,Measured,91.9,Unstated,1000,2000,2000,3000
";
    let swapped_path = tmp.write("swapped.csv", swapped_csv);
    let (swap_code, swap_out) = run_cli(&[
        "plant",
        "met-import",
        "--cas",
        cas_s,
        "--balance",
        swapped_path.to_str().unwrap(),
        "--json",
    ]);
    assert_eq!(swap_code, 0, "discrepancy is a finding, got: {swap_out}");
    assert!(swap_out.contains("\"state\":\"state_iii_discrepancy\""));
    assert!(swap_out.contains("CERT-MET-GRADE-ORDER"));

    // 4. Broken shipment wet-to-dry conservation -> FMINE-REF-101.
    let bal_path = tmp.write("bal.csv", BALANCE_CSV);
    let bad_ship = tmp.write(
        "bad_ship.csv",
        "LOT_ID,WET_TONNES,MOISTURE_PCT,DRY_TONNES,SELLER_CU_PCT,BUYER_CU_PCT,SETTLEMENT_CU_PCT,PHYSICAL_START_NS,PHYSICAL_END_NS,COLLECTION_NS,AVAILABILITY_NS\n\
         SHIP-BAD,10000,10,9100,22,21.8,21.9,1000,2000,2000,3000\n",
    );
    let (ship_code, ship_out) = run_cli(&[
        "plant",
        "met-import",
        "--cas",
        cas_s,
        "--balance",
        bal_path.to_str().unwrap(),
        "--shipment",
        bad_ship.to_str().unwrap(),
        "--json",
    ]);
    assert_ne!(ship_code, 0);
    assert!(ship_out.contains("FMINE-REF-101"), "got: {ship_out}");

    // 5. Broken feed-tag conservation (fresh + transitional > 1) -> FMINE-REF-101.
    let bad_tag = tmp.write(
        "bad_tag.csv",
        "PERIOD_OR_LOT,FRESH_FRACTION,TRANSITIONAL_FRACTION,PHYSICAL_START_NS,PHYSICAL_END_NS,COLLECTION_NS,AVAILABILITY_NS\n\
         2026-01,0.70,0.40,1000,2000,2000,3000\n",
    );
    let (tag_code, tag_out) = run_cli(&[
        "plant",
        "met-import",
        "--cas",
        cas_s,
        "--balance",
        bal_path.to_str().unwrap(),
        "--feed-tag",
        bad_tag.to_str().unwrap(),
        "--json",
    ]);
    assert_ne!(tag_code, 0);
    assert!(tag_out.contains("FMINE-REF-101"), "got: {tag_out}");

    // 6. Conflicting STATED_RECOVERY_PCT across stream rows of same month -> FMINE-REF-507.
    let conflict_csv = "\
PERIOD,STREAM,DRY_TONNES,SPECIES,GRADE_PCT,METHOD,STATED_RECOVERY_PCT,STATED_METHOD,PHYSICAL_START_NS,PHYSICAL_END_NS,COLLECTION_NS,AVAILABILITY_NS
2026-01,Feed,2000000,CuT,0.60,Measured,91.9,Unstated,1000,2000,2000,3000
2026-01,Concentrate,50000,CuT,22,Measured,91.7,Unstated,1000,2000,2000,3000
2026-01,Tail,1950000,CuT,0.05,Measured,91.9,Unstated,1000,2000,2000,3000
";
    let conflict_path = tmp.write("conflict.csv", conflict_csv);
    let (conf_code, conf_out) = run_cli(&[
        "plant",
        "met-import",
        "--cas",
        cas_s,
        "--balance",
        conflict_path.to_str().unwrap(),
        "--json",
    ]);
    assert_ne!(conf_code, 0);
    assert!(conf_out.contains("FMINE-REF-507"), "got: {conf_out}");

    // 7. Strict CLI usage errors produce exit 2 usage_error envelopes.
    for bad_args in [
        vec!["plant", "met-import", "--cas", cas_s],
        vec![
            "plant",
            "met-import",
            "--balance",
            bal_path.to_str().unwrap(),
        ],
        vec![
            "plant",
            "met-import",
            "--cas",
            cas_s,
            "--balance",
            bal_path.to_str().unwrap(),
            "--sampler",
            "",
        ],
        vec![
            "plant",
            "met-import",
            "--cas",
            cas_s,
            "--balance",
            bal_path.to_str().unwrap(),
            "--unknown-flag",
            "x",
        ],
    ] {
        let (code, out) = run_cli(&bad_args);
        assert_eq!(code, 2, "expected exit 2 for {bad_args:?}, got: {out}");
        assert!(out.contains("\"status\":\"usage_error\""), "got: {out}");
    }
}

#[test]
fn robot_docs_and_verb_catalog_advertise_plant_met_import() {
    let spec = verb_catalog::lookup_verb("plant met-import").expect("verb registered in catalog");
    assert_eq!(spec.subsystem, "Crucible");
    assert!(!spec.mutates_authority);

    let (code, out) = run_cli(&["robot-docs", "--json"]);
    assert_eq!(code, 0);
    assert!(out.contains("plant met-import --cas <dir> --balance <csv>"));
    assert!(out.contains("\"plant_met_import\":{"));
    assert!(out.contains("NET_INVOICE_USD"));
    assert!(out.contains("--concentrate-stock"));
    assert!(out.contains("--next-stock <toml> <settled-csv>"));
    assert!(out.contains("--quarterly-review-usd"));
}

#[test]
fn reconciled_statement_lists_candidate_results_without_identifying_the_adjustment() {
    let tmp = TempDir::new("reconciled-evidence");
    let cas = tmp.path().join("cas");
    // All four statements use the same submitted masses and grades. Varying the
    // printed precision/rate changes which candidate formula hits the interval.
    let single_month = BALANCE_CSV.lines().take(4).collect::<Vec<_>>().join("\n");
    for (rate, matches) in [
        ("91.7", r#"["mass_measured"]"#),
        ("91.9", r#"["two_product"]"#),
        ("92", r#"["mass_measured","two_product"]"#),
        ("85", "[]"),
    ] {
        let csv = single_month.replace("91.9,Unstated", &format!("{rate},Reconciled"));
        let balance = tmp.write("balance.csv", &csv);
        let (code, out) = run_cli(&[
            "plant",
            "met-import",
            "--cas",
            cas.to_str().unwrap(),
            "--balance",
            balance.to_str().unwrap(),
            "--json",
        ]);
        assert_eq!(code, 0, "{out}");
        assert!(out.contains(r#""state":"state_iv_unresolved""#), "{out}");
        assert!(
            out.contains(&format!(r#""matched_formulas":{matches}"#)),
            "{out}"
        );
        assert!(out.contains("raw-to-reconciled adjustment log"), "{out}");
        assert!(out.contains(r#""mass_recovery_pct":"275/3""#), "{out}");
        assert!(
            out.contains(
                r#""two_product":{"status":"solved","recovery_pct":"121000/1317","mass_pull":"11/439"}"#
            ),
            "{out}"
        );
    }
}

#[test]
fn monthly_parity_requires_common_physical_support_but_allows_later_assays() {
    let tmp = TempDir::new("physical-support");
    let cas = tmp.path().join("cas");
    for (timestamp, same_support) in [
        ("1000,2000,2100,4000", true),
        ("1001,2000,2100,4000", false),
        ("1000,1999,2100,4000", false),
    ] {
        let csv = BALANCE_CSV.replacen("1000,2000,2000,3000", timestamp, 1);
        let balance = tmp.write("balance.csv", &csv);
        let (code, out) = run_cli(&[
            "plant",
            "met-import",
            "--cas",
            cas.to_str().unwrap(),
            "--balance",
            balance.to_str().unwrap(),
            "--json",
        ]);
        if same_support {
            assert_eq!(code, 0, "{out}");
            assert!(out.contains(r#""state":"state_ii_reconstructed""#));
        } else {
            assert_ne!(code, 0);
            assert!(out.contains("FMINE-REF-102"), "{out}");
            assert!(out.contains("Concentrate physical interval"), "{out}");
        }
    }
}

#[test]
fn parity_keeps_zero_placeholders_and_refuses_unassigned_material() {
    let tmp = TempDir::new("extra-stream");
    let cas = tmp.path().join("cas");
    for (dry, contained, admitted) in [("0", "0", true), ("10", "0", false), ("0", "1", false)] {
        let csv = format!(
            "{BALANCE_CSV}2026-01,Other,{dry},CuT,0,{contained},Measured,91.9,Unstated,1000,2000,2000,3000\n"
        );
        let balance = tmp.write("balance.csv", &csv);
        let (code, out) = run_cli(&[
            "plant",
            "met-import",
            "--cas",
            cas.to_str().unwrap(),
            "--balance",
            balance.to_str().unwrap(),
            "--json",
        ]);
        if admitted {
            assert_eq!(code, 0, "{out}");
            assert!(out.contains(r#""state":"state_ii_reconstructed""#));
        } else {
            assert_ne!(code, 0);
            assert!(out.contains("FMINE-REF-202"), "{out}");
            assert!(out.contains("nonzero Other stream"), "{out}");
        }
    }
}

#[test]
fn provisional_to_settled_copper_uses_the_two_declared_statements() {
    use fmine_io::omf::json::{Json, parse};

    let tmp = TempDir::new("provisional-settlement");
    let balance = tmp.write("balance.csv", BALANCE_CSV);
    let settled = tmp.write("settled.csv", SHIPMENT_CSV);
    // A provisional settlement statement can omit seller, buyer, and umpire results.
    let header = "LOT_ID,DRY_TONNES,SETTLEMENT_CU_PCT,PHYSICAL_START_NS,PHYSICAL_END_NS,COLLECTION_NS,AVAILABILITY_NS\n";
    let rows = "UNMATCHED,50,10,1000,2000,2000,2500\nSHIP-01,9100,22,1000,2000,2000,2500\n";
    let prior = tmp.write("prior.csv", &format!("{header}{rows}"));
    let cas = tmp.path().join("cas");
    let args = [
        "plant",
        "met-import",
        "--cas",
        cas.to_str().unwrap(),
        "--balance",
        balance.to_str().unwrap(),
        "--shipment",
        settled.to_str().unwrap(),
        "--provisional-shipment",
        prior.to_str().unwrap(),
        "--json",
    ];
    let (code, out) = run_cli(&args);
    assert_eq!(code, 0, "{out}");
    let json = parse(out.as_bytes()).unwrap();
    let result = json
        .get("payload")
        .unwrap()
        .get("shipment_restatement")
        .unwrap();
    let lots = result.get("lots").and_then(Json::as_array).unwrap();
    assert_eq!(lots.len(), 2);
    assert_eq!(
        lots[0]
            .get("provisional")
            .unwrap()
            .get("row")
            .and_then(Json::u64),
        Some(3)
    );
    assert_eq!(
        lots[0]
            .get("settled")
            .unwrap()
            .get("row")
            .and_then(Json::u64),
        Some(2)
    );
    assert_eq!(
        lots[1].get("status").and_then(Json::as_str),
        Some("provisional_only")
    );
    assert_eq!(lots[1].get("adjustment"), Some(&Json::Null));
    let delta = lots[0].get("adjustment").unwrap();
    assert_eq!(lots[0].get("invoice"), Some(&Json::Null));
    for (key, expected) in [
        ("provisional_cu_t", "2002"),
        ("settled_cu_t", "9864/5"),
        ("dry_weight_effect_t", "-22"),
        ("assay_effect_t", "-36/5"),
        ("total_change_t", "-146/5"),
    ] {
        assert_eq!(
            delta.get(key).and_then(Json::as_str),
            Some(expected),
            "{key}"
        );
    }
    let digest = |bytes: &[u8]| fmine_core::hash::sha256(bytes).to_hex();
    assert_eq!(
        result
            .get("settled_source")
            .unwrap()
            .get("digest")
            .unwrap()
            .as_str()
            .unwrap(),
        digest(SHIPMENT_CSV.as_bytes())
    );
    assert_eq!(
        result
            .get("provisional_source")
            .unwrap()
            .get("digest")
            .unwrap()
            .as_str()
            .unwrap(),
        digest(&fs::read(&prior).unwrap())
    );
    fs::write(
        &prior,
        format!("{header}{rows}").replace("SETTLEMENT_CU_PCT", "SELLER_CU_PCT"),
    )
    .unwrap();
    let (code, wrong_basis) = run_cli(&args);
    assert_ne!(code, 0);
    assert!(wrong_basis.contains("SETTLEMENT_CU_PCT"), "{wrong_basis}");
    fs::write(&prior, format!("{header}{rows}").replace("2500", "3500")).unwrap();
    let (code, reversed) = run_cli(&args);
    assert_ne!(code, 0);
    assert!(reversed.contains("FMINE-REF-110"), "{reversed}");
}

mod invoices {
    use super::{TempDir, run_cli};
    use fmine_io::omf::json::{Json, parse};

    const PRIOR: &str = include_str!("../../../tests/plant/shipment_provisional.csv");
    const FINAL: &str = include_str!("../../../tests/plant/shipment_settled.csv");

    fn run(prior: Option<&str>, settled: &str, markdown: bool) -> (u8, String) {
        let tmp = TempDir::new("invoice");
        let cas = tmp.path().join("cas");
        let s = tmp.write("final.csv", settled);
        let p = prior.map(|body| tmp.write("prior.csv", body));
        let mut args = vec![
            "plant",
            "met-import",
            "--cas",
            cas.to_str().unwrap(),
            "--balance",
            "tests/plant/composite_balance.csv",
            "--shipment",
            s.to_str().unwrap(),
        ];
        if let Some(path) = &p {
            args.extend(["--provisional-shipment", path.to_str().unwrap()]);
        }
        if markdown {
            args.extend(["--format", "markdown"]);
        } else {
            args.push("--json");
        }
        run_cli(&args)
    }

    fn lots(prior: Option<&str>, settled: &str) -> Vec<Json> {
        let (exit, out) = run(prior, settled, false);
        assert_eq!(exit, 0, "{out}");
        parse(out.as_bytes())
            .unwrap()
            .get("payload")
            .unwrap()
            .get("shipment_restatement")
            .unwrap()
            .get("lots")
            .unwrap()
            .as_array()
            .unwrap()
            .to_vec()
    }

    fn field<'a>(row: &'a Json, key: &str) -> &'a str {
        row.get(key).unwrap().as_str().unwrap()
    }

    #[test]
    fn trace_invoice_change_to_seven_drivers_and_a_separate_residual() {
        let rows = lots(Some(PRIOR), FINAL);
        assert_eq!(rows, lots(Some(PRIOR), FINAL));
        assert_eq!(rows.len(), 2);
        assert_eq!(field(&rows[0], "lot_id"), "Lot-A");
        assert_eq!(
            rows[0]
                .get("provisional")
                .unwrap()
                .get("row")
                .unwrap()
                .u64(),
            Some(3)
        );
        let invoice = rows[0].get("invoice").unwrap();
        assert_eq!(field(invoice, "status"), "review");
        let p = invoice.get("provisional").unwrap();
        let s = invoice.get("settled").unwrap();
        assert_eq!(field(p, "calculated_net_usd"), "1925000");
        // 980 dry t × 25% × 96% = 235.2 payable t. Different TC and RC bases.
        for (key, value) in [
            ("payable_cu_t", "1176/5"),
            ("gross_usd", "2175600"),
            ("treatment_usd", "83300"),
            ("refining_usd", "49392"),
            ("calculated_net_usd", "2041000"),
            ("stated_net_usd", "2038500"),
            ("stated_minus_calculated_usd", "-2500"),
        ] {
            assert_eq!(field(s, key), value, "{key}");
        }
        let change = invoice.get("change").unwrap();
        assert_eq!(field(change, "calculated_usd"), "116000");
        assert_eq!(field(change, "stated_usd"), "113500");
        assert_eq!(field(change, "unexplained_usd"), "-2500");
        let effects = change.get("effects_usd").unwrap();
        for (key, value) in [
            ("dry_weight", "-41040"),
            ("settlement_assay", "83790"),
            ("payability", "22050"),
            ("price", "58800"),
            ("treatment", "-3300"),
            ("refining", "-3792"),
            ("other_deductions", "-508"),
        ] {
            assert_eq!(field(effects, key), value, "{key}");
        }
        let b = rows[1].get("invoice").unwrap();
        assert_eq!(field(b, "status"), "unpaired");
        assert_eq!(b.get("change"), Some(&Json::Null));
        assert_eq!(
            field(b.get("provisional").unwrap(), "calculated_net_usd"),
            "804800"
        );
        let (exit, md) = run(Some(PRIOR), FINAL, true);
        assert_eq!(exit, 0, "{md}");
        assert!(md.contains("### Lot-A · provisional row 3 · settled row 2"));
        assert!(md.contains("Unexplained change **-2,500 USD**"));
        assert!(md.contains("| settlement assay | 83,790 |"));
        assert!(md.contains("| Settled | 235.2 | 2,175,600 | 83,300 | 49,392 |"));
    }

    #[test]
    fn equal_errors_do_not_cancel_and_single_invoices_do_not_create_payments() {
        let p = PRIOR.replace("1925000", "1922500");
        let rows = lots(Some(&p), FINAL);
        let invoice = rows[0].get("invoice").unwrap();
        assert_eq!(
            field(invoice.get("change").unwrap(), "unexplained_usd"),
            "0"
        );
        assert_eq!(field(invoice, "status"), "review");
        let exact = FINAL.replace("2038500", "2041000");
        assert_eq!(
            field(
                lots(Some(PRIOR), &exact)[0].get("invoice").unwrap(),
                "status"
            ),
            "consistent"
        );
        let rows = lots(None, &exact);
        let invoice = rows[0].get("invoice").unwrap();
        assert_eq!(field(invoice, "status"), "unpaired");
        assert_eq!(invoice.get("provisional"), Some(&Json::Null));
        assert_eq!(invoice.get("change"), Some(&Json::Null));
        let cents = FINAL.replace("2038500", "2040999.99");
        let rows = lots(None, &cents);
        let s = rows[0].get("invoice").unwrap().get("settled").unwrap();
        assert_eq!(field(s, "stated_minus_calculated_usd"), "-1/100");
        assert!(run(None, &cents, true).1.contains(" | -0.01 |"));
        let zero = FINAL.replace("0.96,9250,85,210,1908,2038500", "0,9250,85,210,0,-83300");
        let rows = lots(Some(PRIOR), &zero);
        let s = rows[0].get("invoice").unwrap().get("settled").unwrap();
        assert_eq!(field(s, "payable_cu_t"), "0");
        assert_eq!(field(s, "calculated_net_usd"), "-83300");
    }

    #[test]
    fn partial_terms_hold_only_the_affected_lot_and_duplicates_refuse() {
        for (bad, code) in [
            (FINAL.replace(",1908,", ",,"), "202"),
            (FINAL.replace("0.96", "96"), "109"),
            (FINAL.replace("0.96", "N/A"), "208"),
            (FINAL.replace(",210,", ",-210,"), "109"),
            (
                FINAL.replace("9250", "100000000000000000000000000000000000000"),
                "207",
            ),
        ] {
            let rows = lots(Some(PRIOR), &bad);
            let a = rows[0].get("invoice").unwrap();
            assert_eq!(field(a, "status"), "held");
            let errors = a.get("refusals").unwrap().as_array().unwrap();
            assert_eq!(errors.len(), 1);
            assert_eq!(field(&errors[0], "source"), "settled");
            assert_eq!(field(&errors[0], "code"), format!("FMINE-REF-{code}"));
            assert_eq!(
                field(a.get("provisional").unwrap(), "calculated_net_usd"),
                "1925000"
            );
            assert_eq!(a.get("settled"), Some(&Json::Null));
            assert_eq!(a.get("change"), Some(&Json::Null));
            assert_eq!(
                field(rows[0].get("adjustment").unwrap(), "total_change_t"),
                "5"
            );
            assert_eq!(field(rows[1].get("invoice").unwrap(), "status"), "unpaired");
        }
        let missing_prior = PRIOR.replace("0.95,9000", ",9000");
        let rows = lots(Some(&missing_prior), FINAL);
        let held = rows[0].get("invoice").unwrap();
        assert_eq!(field(held, "status"), "held");
        assert_eq!(held.get("provisional"), Some(&Json::Null));
        assert_eq!(
            field(held.get("settled").unwrap(), "stated_minus_calculated_usd"),
            "-2500"
        );
        assert_eq!(held.get("change"), Some(&Json::Null));

        // A malformed numeric token is rejected by CSV quarantine, before
        // any lot is eligible for an invoice comparison.
        let (code, text) = run(Some(PRIOR), &FINAL.replace("0.96", "96%"), false);
        assert_eq!(code, 3);
        let refused = parse(text.as_bytes()).unwrap();
        assert_eq!(refused.get("payload"), Some(&Json::Null));
        let refusal = refused.get("refusal").unwrap();
        assert_eq!(field(refusal, "code"), "FMINE-REF-208");
        assert!(field(refusal, "what").contains("CU_PAYABLE_FRACTION"));
        let duplicate = format!("{FINAL}{}\n", FINAL.lines().nth(1).unwrap());
        let (code, text) = run(None, &duplicate, false);
        assert_ne!(code, 0);
        assert!(text.contains("FMINE-REF-507"));
        let shifted = FINAL.replace("1739491200000000000", "1739491200000000001");
        let rows = lots(Some(PRIOR), &shifted);
        assert_eq!(rows.len(), 3);
        assert!(
            rows.iter()
                .all(|row| row.get("invoice").unwrap().get("change") == Some(&Json::Null))
        );
    }
}

mod custody {
    use super::{TempDir, run_cli};
    use fmine_core::hash::sha256;
    use fmine_io::omf::json::{Json, parse};

    const BOOK: &str = include_str!("../../../tests/plant/concentrate_close.toml");
    const SETTLED: &str = include_str!("../../../tests/plant/shipment_settled.csv");
    const MARCH: &str = include_str!("../../../tests/plant/concentrate_march.toml");
    const LOT: &str = include_str!("../../../tests/plant/shipment_march.csv");

    // DESIGN. December 2023 seeds eight subsequent quarters. Each stock book holds
    // 2,000 dry t at $1,000/t. Only the final weights change, all at 9.1% Cu.
    fn history(changes: &[i32], delay_at: Option<usize>, markdown: bool) -> String {
        use fmine_time::{CivilDate, NS_PER_DAY, days_in_month};
        use std::fmt::Write as _;
        let tmp = TempDir::new("quarterly");
        let mut balance = String::from(
            "PERIOD,STREAM,DRY_TONNES,SPECIES,GRADE_PCT,CONTAINED_T,METHOD,STATED_RECOVERY_PCT,STATED_METHOD,PHYSICAL_START_NS,PHYSICAL_END_NS,COLLECTION_NS,AVAILABILITY_NS\n",
        );
        let mut periods = Vec::new();
        let mut count = 2000;
        for i in 0..=3 * (changes.len() - 1) {
            let year = 2023 + (i + 11) as i32 / 12;
            let month = 1 + ((i + 11) % 12) as u8;
            let period = format!("{year}-{month:02}");
            let start = CivilDate::new(year, month, 1).unwrap().to_epoch_days() * NS_PER_DAY;
            let end = start + i64::from(days_in_month(year, month)) * NS_PER_DAY;
            for stream in [
                "Feed,10000,CuT,1.00,100",
                "Concentrate,1000,CuT,9.10,91",
                "Tail,9000,CuT,0.10,9",
            ] {
                writeln!(
                    balance,
                    "{period},{stream},Measured,91.0,Mass_Measured,{start},{end},{end},{end}"
                )
                .unwrap();
            }
            let change = if i % 3 == 0 { changes[i / 3] } else { 0 };
            count -= change;
            let dry = 1000 + change;
            let wet = dry * 5 / 4;
            let review = end + i64::from(delay_at == Some(i));
            let csv = format!(
                "{}\nL-{period},{wet},20,{dry},9.1,9.1,,9.1,{start},{end},{end},{review}\n",
                LOT.lines().next().unwrap()
            );
            periods.push((period, start, end, review, count, csv));
        }
        let cas = tmp.path().join("cas");
        let bal = tmp.write("balance.csv", &balance);
        let digest = sha256(balance.as_bytes()).to_hex();
        let mut args = vec![
            "plant".to_string(),
            "met-import".into(),
            "--cas".into(),
            cas.display().to_string(),
            "--balance".into(),
            bal.display().to_string(),
            "--quarterly-review-usd".into(),
            "20000".into(),
        ];
        for (i, (period, start, end, review, count, csv)) in periods.into_iter().enumerate() {
            let book = format!(
                r#"schema = "fmine.stock-value.v1"
site = "Synthetic Copper"
element = "Cu"
currency = "USD"
ownership = "project_total"
start_ns = {start}
end_ns = {end}
[[opening]]
id = "Store"
class = "concentrate"
dry_t = "2000"
water_t = "500"
contained_kg = "182000"
opening_usd = "2000000"
[[movement]]
id = "L-{period}"
route = "issue"
from = "Store"
to = "Smelter"
at_ns = {start}
dry_t = "1000"
water_t = "250"
contained_kg = "91000"
[[movement]]
id = "R-{period}"
route = "receipt"
from = "plant:{period}"
to = "Store"
at_ns = {}
dry_t = "1000"
water_t = "250"
contained_kg = "91000"
receipt_usd = "1000000"
[[custody]]
period = "{period}"
balance_sha256 = "{digest}"
shipment_sha256 = "{}"
count_id = "C-{period}"
count_at_ns = {end}
count_dry_t = "{count}"
count_cu_kg = "{}"
review_ns = {review}
"#,
                end - NS_PER_DAY,
                sha256(csv.as_bytes()).to_hex(),
                count * 91
            );
            let store = tmp
                .write(&format!("{period}.toml"), &book)
                .display()
                .to_string();
            let shipment = tmp
                .write(&format!("{period}.csv"), &csv)
                .display()
                .to_string();
            if i == 0 {
                args.extend([
                    "--concentrate-stock".into(),
                    store,
                    "--shipment".into(),
                    shipment,
                ]);
            } else {
                args.extend(["--next-stock".into(), store, shipment]);
            }
        }
        args.extend([
            "--format".into(),
            if markdown { "markdown" } else { "json" }.into(),
        ]);
        let (out, exit) = super::run(&args, &super::workspace_root());
        assert_eq!(exit, 0, "{out}");
        out
    }

    fn quarters(out: &str) -> Json {
        parse(out.as_bytes())
            .unwrap()
            .get("payload")
            .unwrap()
            .get("quarterly_review")
            .unwrap()
            .clone()
    }

    #[test]
    fn eight_quarters_distinguish_misses_false_alarms_and_incomplete_history() {
        let changes = [-20, 0, 20, 0, 20, 0, -20, -20, 20];
        let review = quarters(&history(&changes, None, false));
        for (key, n) in [
            ("scored", 8),
            ("confirmed", 2),
            ("missed", 2),
            ("false_alarms", 3),
            ("below", 1),
        ] {
            assert_eq!(review.get(key).unwrap().u64(), Some(n), "{key}");
        }
        let rows = review.get("quarters").unwrap().as_array().unwrap();
        assert_eq!(rows.len(), 10);
        assert_eq!(rows[0].get("decision"), Some(&Json::Null));
        assert_eq!(
            rows[0].get("outcome").unwrap().get("reached_threshold"),
            Some(&Json::Null)
        );
        assert_eq!(rows[9].get("outcome"), Some(&Json::Null));
        for (q, expected) in rows.iter().zip([
            "partial",
            "confirmed",
            "false_alarm",
            "below",
            "missed",
            "confirmed",
            "false_alarm",
            "missed",
            "false_alarm",
            "pending",
        ]) {
            assert_eq!(field(q, "result"), expected);
        }
        let first = rows[1].get("decision").unwrap();
        assert_eq!(field(first, "check_lot"), "L-2023-12");
        assert_eq!(first.get("review_ns"), rows[1].get("start_ns"));
        assert_eq!(
            field(rows[5].get("decision").unwrap(), "known_delta_usd"),
            "-20000"
        );
        let second = rows[2].get("outcome").unwrap();
        assert_eq!(field(second, "opening_delta_usd"), "20000");
        assert_eq!(field(second, "issued_delta_usd"), "20000");
        assert_eq!(field(second, "closing_delta_usd"), "0");
        mass(second, "count_minus_replay", "0", "0");
        let md = history(&changes, None, true);
        let table = md
            .split_once("## Quarterly settlement review")
            .unwrap()
            .1
            .split_once("## Shipment")
            .unwrap()
            .0;
        assert!(table.contains("8 quarters scored"));
        assert!(table.contains("| 2025Q1 | 2024-12 | -20,000 | Check L-2024-12 |"));
        assert!(
            table.contains("| 2026Q1 | 2025-12 | 0 | Routine review | 0 | — | — | — | Pending |")
        );
        println!("## Quarterly settlement review{table}");
    }

    #[test]
    fn stock_screen_keeps_the_actual_cut_and_refuses_unsupported_quarters() {
        const BAL: &str = include_str!("../../../tests/plant/composite_balance.csv");
        let run = |amount: &str, balance: &str, book: &str, extra: &[&str]| {
            let tmp = TempDir::new("quarter-cut");
            let cas = tmp.path().join("cas");
            let bal = tmp.write("balance.csv", balance);
            let bound = book.replace(
                &sha256(BAL.as_bytes()).to_hex(),
                &sha256(balance.as_bytes()).to_hex(),
            );
            let stock = tmp.write("stock.toml", &bound);
            let mut args = vec![
                "plant",
                "met-import",
                "--cas",
                cas.to_str().unwrap(),
                "--balance",
                bal.to_str().unwrap(),
                "--shipment",
                "tests/plant/shipment_settled.csv",
                "--concentrate-stock",
                stock.to_str().unwrap(),
                "--quarterly-review-usd",
                amount,
            ];
            args.extend_from_slice(extra);
            run_cli(&args)
        };
        let pair = [
            "--next-stock",
            "tests/plant/concentrate_march.toml",
            "tests/plant/shipment_march.csv",
        ];
        let (exit, out) = run(
            "25000",
            BAL,
            BOOK,
            &[&pair[..], &["--format", "markdown"]].concat(),
        );
        assert_eq!(exit, 0, "{out}");
        assert!(out.contains("| 2025Q2 | 2025-02 | 26,000 | Check Lot-A |"));
        assert!(out.contains("2025-04-01T00:00:00Z"));
        assert!(out.contains("2025-04-05T00:00:00Z"));
        assert!(out.contains("2025-03-19T00:00:00Z"));
        let (exit, out) = run("26000.0001", BAL, BOOK, &[&pair[..], &["--json"]].concat());
        assert_eq!(exit, 0, "{out}");
        let review = quarters(&out);
        let rows = review.get("quarters").unwrap().as_array().unwrap();
        assert_eq!(review.get("scored").unwrap().u64(), Some(0));
        assert_eq!(
            rows[1]
                .get("decision")
                .unwrap()
                .get("flag")
                .unwrap()
                .as_bool(),
            Some(false)
        );
        for (amount, code) in [("0", "109"), ("-100", "109"), ("USD", "208")] {
            check_refusal(run(amount, BAL, BOOK, &["--json"]), code);
        }
        for (from, to) in [
            ("2025-02", "2025-04"),
            ("1738368000000000000", "1738368000000000001"),
        ] {
            check_refusal(
                run(
                    "100",
                    &BAL.replace(from, to),
                    &BOOK.replace(from, to),
                    &["--json"],
                ),
                "102",
            );
        }
        assert_eq!(
            run_cli(&[
                "plant",
                "met-import",
                "--cas",
                "cas",
                "--balance",
                "b.csv",
                "--quarterly-review-usd",
                "1"
            ])
            .0,
            2
        );
    }

    #[test]
    fn quarterly_action_uses_only_complete_reviews_available_at_the_cut() {
        let run = |changes: &[i32], delay| {
            quarters(&history(changes, delay, false))
                .get("quarters")
                .unwrap()
                .as_array()
                .unwrap()
                .to_vec()
        };
        let just_seed = run(&[-20], None);
        let settled = run(&[-20, 20, 0], None);
        let changed = run(&[-20, 0, 0], None);
        assert_eq!(just_seed[1].get("decision"), settled[1].get("decision"));
        assert_eq!(settled[1].get("decision"), changed[1].get("decision"));
        assert_eq!(field(&settled[1], "result"), "false_alarm");
        assert_eq!(field(&changed[1], "result"), "confirmed");
        // March clears the entire exposure one nanosecond after Q2 opens.
        let delayed = run(&[-20, 20, 0], Some(3));
        assert_eq!(
            field(delayed[2].get("decision").unwrap(), "source_period"),
            "2024-02"
        );
        assert_eq!(field(&delayed[2], "result"), "false_alarm");
        assert_eq!(field(&settled[2], "result"), "below");
        let missing = run(&[-20, 0], Some(0));
        assert_eq!(missing[1].get("decision"), Some(&Json::Null));
        assert_eq!(field(&missing[1], "result"), "no_history");
    }

    fn run(book: &str, settled: &str, markdown: bool) -> (u8, String) {
        series(book, settled, &[], markdown)
    }

    fn series(
        book: &str,
        settled: &str,
        following: &[(&str, &str)],
        markdown: bool,
    ) -> (u8, String) {
        let tmp = TempDir::new("custody");
        let cas = tmp.path().join("cas");
        let input = tmp.write("store.toml", book);
        let shipment = tmp.write("settled.csv", settled);
        let mut args = vec![
            "plant",
            "met-import",
            "--cas",
            cas.to_str().unwrap(),
            "--balance",
            "tests/plant/composite_balance.csv",
            "--shipment",
            shipment.to_str().unwrap(),
            "--provisional-shipment",
            "tests/plant/shipment_provisional.csv",
            "--concentrate-stock",
            input.to_str().unwrap(),
        ];
        let later = following
            .iter()
            .enumerate()
            .map(|(i, (book, csv))| {
                (
                    tmp.write(&format!("stock-{i}.toml"), book),
                    tmp.write(&format!("settled-{i}.csv"), csv),
                )
            })
            .collect::<Vec<_>>();
        for (path, csv) in &later {
            args.extend([
                "--next-stock",
                path.to_str().unwrap(),
                csv.to_str().unwrap(),
            ]);
        }
        if markdown {
            args.extend(["--format", "markdown"]);
        } else {
            args.push("--json");
        }
        run_cli(&args)
    }

    fn payload(book: &str, settled: &str) -> Json {
        let (exit, out) = run(book, settled, false);
        assert_eq!(exit, 0, "{out}");
        parse(out.as_bytes())
            .unwrap()
            .get("payload")
            .unwrap()
            .clone()
    }

    fn field<'a>(obj: &'a Json, key: &str) -> &'a str {
        obj.get(key).unwrap().as_str().unwrap()
    }

    fn mass(obj: &Json, key: &str, dry: &str, cu: &str) {
        let value = obj.get(key).unwrap();
        assert_eq!(field(value, "dry_t"), dry, "{key}");
        assert_eq!(field(value, "cu_t"), cu, "{key}");
    }

    #[test]
    fn settled_lot_explains_the_count_without_rewriting_stock_or_pricing_the_gap() {
        let data = payload(BOOK, SETTLED);
        let c = data.get("concentrate_stock").unwrap();
        assert_eq!(Some(c), payload(BOOK, SETTLED).get("concentrate_stock"));
        assert_eq!(field(c, "status"), "review");
        assert_eq!(
            field(c, "worksheet_sha256"),
            sha256(BOOK.as_bytes()).to_hex()
        );
        assert_eq!(
            field(c, "shipment_sha256"),
            sha256(SETTLED.as_bytes()).to_hex()
        );
        assert_eq!(field(c, "opening_cost_usd"), "1680000");
        mass(c, "opening", "1200", "300");
        let receipts = c.get("receipts").unwrap();
        mass(receipts, "book", "1000", "91");
        mass(receipts, "external_minus_book", "0", "0");
        assert_eq!(field(receipts, "book_cost_usd"), "1000000");
        let issues = c.get("issues").unwrap().as_array().unwrap();
        assert_eq!(issues.len(), 1);
        assert_eq!(field(&issues[0], "lot_id"), "Lot-A");
        assert_eq!(issues[0].get("settled_row").unwrap().u64(), Some(2));
        let dispatch = issues[0].get("check").unwrap();
        mass(dispatch, "book", "1000", "240");
        mass(dispatch, "external", "980", "245");
        mass(dispatch, "external_minus_book", "-20", "5");
        // (1,680,000 + 400,000) / 1,600 dry t at dispatch. The second receipt comes later.
        assert_eq!(field(dispatch, "book_cost_usd"), "1300000");
        assert_eq!(field(c, "issued_cost_usd"), "1300000");
        let close = c.get("closing").unwrap();
        mass(close, "book", "1200", "151");
        mass(close, "external_minus_book", "20", "-5");
        assert_eq!(field(close, "book_cost_usd"), "1380000");
        mass(c, "count_minus_expected", "0", "0");
        let lots = data
            .get("shipment_restatement")
            .unwrap()
            .get("lots")
            .unwrap()
            .as_array()
            .unwrap();
        assert_eq!(
            field(
                lots[0].get("invoice").unwrap().get("change").unwrap(),
                "unexplained_usd"
            ),
            "-2500"
        );
        assert_eq!(field(&lots[1], "status"), "provisional_only");
        let (exit, md) = run(BOOK, SETTLED, true);
        assert_eq!(exit, 0, "{md}");
        assert!(
            md.contains("Lot-A vs settled row 2 | 1,000 | 980 | -20 | 240 | 245 | 5 | 1,300,000 |")
        );
        assert!(md.contains("**0 dry t and 0 t Cu**"));
        assert!(md.contains("Reviewed at 2025-03-19T00:00:00Z."));
    }

    #[test]
    fn count_and_receipt_differences_are_independent_of_invoice_and_cost() {
        let updated = BOOK.replace("146000", "145750");
        let data = payload(&updated, SETTLED);
        let c = data.get("concentrate_stock").unwrap();
        mass(c, "count_minus_expected", "0", "-1/4");
        assert_eq!(field(c, "issued_cost_usd"), "1300000");
        let matching = BOOK
            .replace("dry_t = \"1000\"", "dry_t = \"980\"")
            .replace("240000\"", "245000\"");
        let data = payload(&matching, SETTLED);
        let c = data.get("concentrate_stock").unwrap();
        assert_eq!(field(c, "status"), "consistent");
        assert_eq!(field(c, "issued_cost_usd"), "1274000");
        let data = payload(&matching.replace("\"54600\"", "\"53600\""), SETTLED);
        let c = data.get("concentrate_stock").unwrap();
        assert_eq!(field(c, "status"), "review");
        mass(c.get("receipts").unwrap(), "external_minus_book", "0", "1");
        mass(c.get("closing").unwrap(), "external_minus_book", "0", "1");
        mass(c, "count_minus_expected", "0", "0");
    }

    #[test]
    fn offsetting_lot_differences_stay_visible_and_each_issue_uses_its_own_cost() {
        // Settlement file order is deliberately different from posting order.
        let (header, first) = SETTLED.split_once('\n').unwrap();
        let second = "Lot-C,125,4,120,5,5,,5,1740700800000000000,1740787200000000000,1740787200000000000,1742256000000000000,0.96,9000,80,200,0,41088";
        let settled = format!("{header}\n{second}\n{first}");
        let book = BOOK
            .replace(
                "[[custody]]",
                r#"[[movement]]
id = "Lot-C"
route = "issue"
from = "Filter shed"
to = "Smelter"
at_ns = 1740700800000000000
dry_t = "100"
water_t = "5"
contained_kg = "11000"

[[custody]]"#,
            )
            .replace("\"1220\"", "\"1100\"")
            .replace("\"146000\"", "\"140000\"")
            .replace(
                &sha256(SETTLED.as_bytes()).to_hex(),
                &sha256(settled.as_bytes()).to_hex(),
            );
        let data = payload(&book, &settled);
        let c = data.get("concentrate_stock").unwrap();
        assert_eq!(field(c, "status"), "review");
        mass(c.get("closing").unwrap(), "external_minus_book", "0", "0");
        mass(c, "count_minus_expected", "0", "0");
        let issues = c.get("issues").unwrap().as_array().unwrap();
        assert_eq!(issues.len(), 2);
        for (i, lot, line, dry, cu, cost) in [
            (0, "Lot-A", 3, "-20", "5", "1300000"),
            (1, "Lot-C", 2, "20", "-5", "115000"),
        ] {
            assert_eq!(field(&issues[i], "lot_id"), lot);
            assert_eq!(issues[i].get("settled_row").unwrap().u64(), Some(line));
            let check = issues[i].get("check").unwrap();
            assert_eq!(field(check, "status"), "review");
            mass(check, "external_minus_book", dry, cu);
            assert_eq!(field(check, "book_cost_usd"), cost);
        }
        assert_eq!(field(c, "issued_cost_usd"), "1415000");
        assert_eq!(field(c.get("closing").unwrap(), "book_cost_usd"), "1265000");
    }

    fn refused(book: &str, settled: &str, code: &str) {
        check_refusal(run(book, settled, false), code);
    }

    fn check_refusal((exit, out): (u8, String), code: &str) {
        assert_ne!(exit, 0, "expected {code}");
        let json = parse(out.as_bytes()).unwrap();
        assert_eq!(json.get("payload"), Some(&Json::Null));
        assert_eq!(
            field(json.get("refusal").unwrap(), "code"),
            format!("FMINE-REF-{code}"),
            "{out}"
        );
    }

    #[test]
    fn late_settlement_changes_next_issue_and_carry_without_rewriting_either_close() {
        let later = [(MARCH, LOT)];
        let (exit, out) = series(BOOK, SETTLED, &later, false);
        assert_eq!(exit, 0, "{out}");
        let json = parse(out.as_bytes()).unwrap();
        let data = json.get("payload").unwrap();
        let feb = data.get("concentrate_stock").unwrap();
        let alone = payload(BOOK, SETTLED);
        let single = alone.get("concentrate_stock").unwrap();
        assert!(alone.get("quarterly_review").is_none());
        assert!(single.get("settlement_sensitivity").is_none());
        for key in [
            "physical_claim",
            "cost_claim",
            "closing",
            "issues",
            "count_minus_expected",
        ] {
            assert_eq!(feb.get(key), single.get(key), "{key}");
        }
        assert_eq!(
            data.get("shipment_restatement"),
            alone.get("shipment_restatement")
        );
        assert_eq!(
            data.get("shipment_settlements")
                .unwrap()
                .as_array()
                .unwrap()
                .len(),
            2
        );
        let replay = feb.get("settlement_sensitivity").unwrap();
        // 980 dry t consumed at $1300/t before the second receipt.
        assert_eq!(field(replay, "issued_cost_usd"), "1274000");
        assert_eq!(field(replay, "issued_delta_usd"), "-26000");
        mass(replay, "closing", "1220", "146");
        assert_eq!(field(replay, "closing_cost_usd"), "1406000");
        assert_eq!(field(replay, "closing_delta_usd"), "26000");
        let periods = data.get("following_periods").unwrap().as_array().unwrap();
        assert_eq!(periods.len(), 1);
        let mar = periods[0].get("concentrate_stock").unwrap();
        assert_eq!(
            field(mar, "shipment_sha256"),
            sha256(LOT.as_bytes()).to_hex()
        );
        assert_eq!(
            field(mar, "worksheet_sha256"),
            sha256(MARCH.as_bytes()).to_hex()
        );
        assert_eq!(field(mar, "status"), "review");
        assert!(field(mar, "next_check").contains("prior dispatch"));
        mass(mar, "opening", "1200", "151");
        assert_eq!(field(mar, "opening_cost_usd"), "1380000");
        assert_eq!(field(mar, "issued_cost_usd"), "701500");
        let close = mar.get("closing").unwrap();
        mass(close, "book", "1590", "181");
        assert_eq!(field(close, "book_cost_usd"), "1678500");
        mass(mar, "count_minus_expected", "20", "-5");
        let replay = mar.get("settlement_sensitivity").unwrap();
        mass(replay, "opening", "1220", "146");
        assert_eq!(field(replay, "opening_cost_usd"), "1406000");
        assert_eq!(field(replay, "opening_delta_usd"), "26000");
        mass(replay, "issued", "610", "61");
        // March issued half the replayed opening dry tonnes before the receipt.
        assert_eq!(field(replay, "issued_cost_usd"), "703000");
        assert_eq!(field(replay, "issued_delta_usd"), "1500");
        mass(replay, "closing", "1610", "176");
        assert_eq!(field(replay, "closing_cost_usd"), "1703000");
        assert_eq!(field(replay, "closing_delta_usd"), "24500");
        mass(replay, "count_minus_replay", "0", "0");
        let before = replay
            .get("before_prior_settlement")
            .unwrap()
            .as_array()
            .unwrap();
        assert_eq!(before.len(), 1);
        assert_eq!(field(&before[0], "issue"), "Lot-M");
        assert_eq!(field(&before[0], "prior_lot"), "Lot-A");
        assert_eq!(
            before[0].get("available_ns").unwrap().u64(),
            Some(1742256000000000000)
        );
        let result = series(BOOK, SETTLED, &later, true);
        assert_eq!(result.0, 0, "{}", result.1);
        assert_eq!(result, series(BOOK, SETTLED, &later, true));
        assert!(result.1.contains("1,703,000 | 24,500"));
        assert!(
            result
                .1
                .contains("before the changed settlement for **Lot-A**")
        );
        assert!(result.1.contains("2025-03-18"));
    }

    #[test]
    fn matching_the_book_does_not_erase_a_contrary_replay() {
        let counted = MARCH
            .replace("1610\"", "1590\"")
            .replace("176000\"", "181000\"");
        let (exit, out) = series(BOOK, SETTLED, &[(&counted, LOT)], false);
        assert_eq!(exit, 0, "{out}");
        let json = parse(out.as_bytes()).unwrap();
        let mar = json
            .get("payload")
            .unwrap()
            .get("following_periods")
            .unwrap()
            .as_array()
            .unwrap()[0]
            .get("concentrate_stock")
            .unwrap();
        assert_eq!(field(mar, "status"), "review");
        assert!(field(mar, "next_check").contains("count agrees with the book"));
        mass(mar, "count_minus_expected", "0", "0");
        let replay = mar.get("settlement_sensitivity").unwrap();
        mass(replay, "count_minus_replay", "-20", "5");
        assert_eq!(field(replay, "closing_cost_usd"), "1703000");
    }

    #[test]
    fn three_closes_keep_the_fractional_pool_and_respect_availability_at_dispatch() {
        // DESIGN. January books the same movements as February at $1,800/t.
        // Its settlement arrives exactly at February dispatch.
        let jan_lot = SETTLED
            .replace("Lot-A", "Lot-J")
            .replace("1739491200", "1736812800")
            .replace("1739577600", "1736899200")
            .replace("1742256000", "1739491200");
        let jan = BOOK
            .replace("2025-02", "2025-01")
            .replace("Count-0228", "Count-0131")
            .replace("Lot-A", "Lot-J")
            .replace("1738368000", "1735689600")
            .replace("1740787200", "1738368000")
            .replace("1739145600", "1736467200")
            .replace("1739491200", "1736812800")
            .replace("1740700800", "1738022400")
            .replace("1742342400", "1739664000")
            .replace("150\"", "165\"")
            .replace("300000\"", "449000\"")
            .replace("1680000\"", "2480000\"")
            .replace("146000\"", "295000\"")
            .replace(
                &sha256(SETTLED.as_bytes()).to_hex(),
                &sha256(jan_lot.as_bytes()).to_hex(),
            );
        let (exit, out) = series(&jan, &jan_lot, &[(BOOK, SETTLED), (MARCH, LOT)], false);
        assert_eq!(exit, 0, "{out}");
        let json = parse(out.as_bytes()).unwrap();
        let later = json
            .get("payload")
            .unwrap()
            .get("following_periods")
            .unwrap()
            .as_array()
            .unwrap();
        assert_eq!(later.len(), 2);
        let replay = |i: usize| {
            later[i]
                .get("concentrate_stock")
                .unwrap()
                .get("settlement_sensitivity")
                .unwrap()
        };
        assert!(
            replay(0)
                .get("before_prior_settlement")
                .unwrap()
                .as_array()
                .unwrap()
                .is_empty()
        );
        // (1,716,000 + 400,000) × 640/1620 + 600,000. March consumes 610/1240.
        assert_eq!(field(replay(0), "closing_cost_usd"), "116312000/81");
        assert_eq!(field(replay(1), "opening_cost_usd"), "116312000/81");
        assert_eq!(field(replay(1), "issued_cost_usd"), "57218000/81");
        mass(replay(1), "closing", "1630", "171");
    }

    #[test]
    fn roll_forward_refuses_broken_links_and_unsupported_intermediate_balances() {
        for tail in [
            &["--next-stock", "m.toml", "m.csv"][..],
            &["--concentrate-stock", "f.toml", "--next-stock", "m.toml"],
            &[
                "--concentrate-stock",
                "f.toml",
                "--next-stock",
                "m.toml",
                "--strip-personal",
            ],
        ] {
            let mut args = vec![
                "plant",
                "met-import",
                "--cas",
                "cas",
                "--balance",
                "b.csv",
                "--shipment",
                "s.csv",
            ];
            args.extend(tail);
            assert_eq!(run_cli(&args).0, 2);
        }
        let run_next = |march: &str, csv: &str| series(BOOK, SETTLED, &[(march, csv)], false);
        for (from, to, code) in [
            ("North Basin", "South Basin", "102"),
            ("Filter shed", "Another shed", "102"),
            ("Count-0331", "Count-0228", "102"),
            ("1200\"", "1220\"", "101"),
            ("135\"", "136\"", "101"),
            ("151000\"", "146000\"", "101"),
            ("1380000\"", "1380000.0001\"", "101"),
            ("64480692", "74480692", "505"),
            ("1743811200000000000", "1743551999999999999", "110"),
        ] {
            assert!(MARCH.contains(from));
            check_refusal(run_next(&MARCH.replace(from, to), LOT), code);
        }
        check_refusal(run_next(BOOK, SETTLED), "102");
        check_refusal(
            series(BOOK, SETTLED, &[(MARCH, LOT), (MARCH, LOT)], false),
            "102",
        );
        let late = BOOK.replace("1742342400000000000", "1743811200000000001");
        check_refusal(series(&late, SETTLED, &[(MARCH, LOT)], false), "110");
        for (from, to, code) in [
            ("Lot-M", "Lot-A", "102"),
            ("625,2.4,610", "625,2.4,609", "101"),
            ("625,2.4,610", "1300,0,1300", "109"),
            ("10,10,,10", "25,25,,25", "109"),
        ] {
            let lot = LOT.replace(from, to);
            let worksheet = MARCH.replace(from, to).replace(
                &sha256(LOT.as_bytes()).to_hex(),
                &sha256(lot.as_bytes()).to_hex(),
            );
            check_refusal(run_next(&worksheet, &lot), code);
        }
    }

    #[test]
    fn custody_needs_complete_bound_evidence_on_the_same_basis_at_review() {
        for (from, to, code) in [
            ("8c77d4a9", "7c77d4a9", "505"),
            ("plant:2025-02", "plant:2025-01", "102"),
            (
                "project_total\"",
                "attributable\"\ninterest = \"0.5\"",
                "105",
            ),
            ("element = \"Cu\"", "element = \"Au\"", "102"),
            ("class = \"concentrate\"", "class = \"heap\"", "102"),
            ("1738368000000000000", "1738368000000000001", "102"),
            (
                "count_at_ns = 1740787200000000000",
                "count_at_ns = 1740787199999999999",
                "102",
            ),
            ("1739491200000000000", "1739577600000000000", "102"),
            ("Lot-A", "Another-lot", "102"),
            ("1742342400000000000", "1742255999999999999", "110"),
            ("146000", "1220001", "109"),
            ("dry_t = \"1000\"", "dry_t = \"1700\"", "101"),
            // The stock recovers at the next receipt, but briefly contains 96.4 t Cu in 50 dry t.
            ("dry_t = \"1000\"", "dry_t = \"1550\"", "109"),
            ("count_cu_kg", "count_cu_t", "107"),
            ("receipt_usd = \"600000\"", "", "107"),
        ] {
            assert!(BOOK.contains(from));
            refused(&BOOK.replace(from, to), SETTLED, code);
        }
        let another = format!(
            "{SETTLED}{}\n",
            SETTLED.lines().nth(1).unwrap().replace("Lot-A", "Lot-C")
        );
        refused(BOOK, &another, "505");
        let rebound = BOOK.replace(
            &sha256(SETTLED.as_bytes()).to_hex(),
            &sha256(another.as_bytes()).to_hex(),
        );
        refused(&rebound, &another, "102");
    }
}
