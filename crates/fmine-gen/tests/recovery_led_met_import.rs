//! End-to-end integration, property, known-answer, and negative/mutation tests for `bd-chwo`
//! (`BD-336` [WP-10]: Recovery-led GATE-DATA-03 metallurgical-balance and sampler-record import
//! and monthly parity recomputation).

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::collections::BTreeMap;
use std::path::PathBuf;

use fmine_evidence::RefusalCode;
use fmine_gen::biases::parse_bias_registry;
use fmine_gen::harness::ScoringHarness;
use fmine_gen::mill_balance::MillBalanceConfig;
use fmine_io::met_balance::{
    PersonalColumnPolicy, RecoveryLedFamily, RecoveryLedImportFile,
    import_recovery_led_csv_from_workspace, printed_decimal_precision,
};
use fmine_plant::import::{
    AssayRecord, FeedTag, GradeReading, GradeUnit, MetBalanceMonth, ParityState, PrintedRecovery,
    RecoveryFormula, RecoveryMethodLabel, RowMethod, SamplerRecord, Shipment, ShipmentAssays,
    Species, StreamRole, StreamRow, TonneUnit, TwoProductResult, dry_tonnes_from_wet_and_moisture,
    evaluate_month_parity, evaluate_parity_table, validate_feed_tag, validate_shipment,
};
use fmine_time::{QuadTemporalStamp, RecordTime, TimeEvidence, ValidTime};
use fmine_units::ExactQty;

fn workspace_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(|p| p.parent())
        .expect("workspace root")
        .to_path_buf()
}

fn temp_cas_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("fmine-bd336-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("mkdir cas");
    dir
}

fn dec(s: &str) -> ExactQty {
    ExactQty::from_decimal_str(s).expect("valid decimal")
}

fn stamp_from_row(cells: &BTreeMap<String, String>, seq: u64) -> QuadTemporalStamp {
    let start: i64 = cells["PHYSICAL_START_NS"].parse().expect("start");
    let end: i64 = cells["PHYSICAL_END_NS"].parse().expect("end");
    let coll: i64 = cells["COLLECTION_NS"].parse().expect("coll");
    let avail: i64 = cells["AVAILABILITY_NS"].parse().expect("avail");
    let vt = ValidTime::new(start, end).expect("valid time");
    let rt = RecordTime::new(
        "CELL-SITE(synth_recovery)",
        seq,
        avail,
        TimeEvidence::HostSynced,
    );
    QuadTemporalStamp::new(vt, coll, avail, rt).expect("valid quad stamp")
}

/// Converts a quarantine-verified `met_balance_month_v1` import file into typed `MetBalanceMonth`
/// records using ONLY registered column units from `io_dialects.toml` (no implicit conversions!).
fn build_months_from_import(imported: &RecoveryLedImportFile) -> Vec<MetBalanceMonth> {
    let mut grouped: BTreeMap<(String, Species), (PrintedRecovery, Vec<StreamRow>)> =
        BTreeMap::new();
    for (idx, row) in imported.admitted_rows.iter().enumerate() {
        let c = &row.raw_cells;
        let period = c["PERIOD"].trim().to_string();
        let species = Species::parse(&c["SPECIES"]).expect("species");
        let stream = StreamRole::parse(&c["STREAM"]).expect("stream");
        let method = RowMethod::parse(&c["METHOD"]).expect("method");

        // Resolve mass explicitly from whichever registered dry-tonnage column is present.
        let (dry_tonnes, raw_dry_token) = if let Some(raw_t) = c.get("DRY_TONNES")
            && !raw_t.trim().is_empty()
        {
            let unit = TonneUnit::parse(&imported.column_units["DRY_TONNES"]).expect("t unit");
            (unit.to_tonnes(dec(raw_t)).expect("t"), raw_t.clone())
        } else if let Some(raw_kt) = c.get("DRY_KT")
            && !raw_kt.trim().is_empty()
        {
            let unit = TonneUnit::parse(&imported.column_units["DRY_KT"]).expect("kt unit");
            (unit.to_tonnes(dec(raw_kt)).expect("kt"), raw_kt.clone())
        } else {
            let wet = dec(&c["WET_TONNES"]);
            let moist_pct = dec(&c["MOISTURE_PCT"]);
            let moist_frac = moist_pct
                .checked_div(ExactQty::from_integer(100))
                .expect("moist frac");
            (
                dry_tonnes_from_wet_and_moisture(wet, moist_frac).expect("wet->dry"),
                c["WET_TONNES"].clone(),
            )
        };

        // Resolve grade explicitly from registered wt_pct or g_per_t column.
        let grade_reading = if let Some(raw_pct) = c.get("GRADE_PCT")
            && !raw_pct.trim().is_empty()
        {
            let unit = GradeUnit::parse(&imported.column_units["GRADE_PCT"]).expect("pct unit");
            GradeReading {
                species: species.clone(),
                value: dec(raw_pct),
                unit,
                raw_token: raw_pct.clone(),
            }
        } else {
            let raw_gpt = &c["GRADE_GPT"];
            let unit = GradeUnit::parse(&imported.column_units["GRADE_GPT"]).expect("gpt unit");
            GradeReading {
                species: species.clone(),
                value: dec(raw_gpt),
                unit,
                raw_token: raw_gpt.clone(),
            }
        };

        let stated_raw = c["STATED_RECOVERY_PCT"].clone();
        let stated_prec = printed_decimal_precision(&stated_raw).expect("printed precision");
        let stated_method = RecoveryMethodLabel::parse(&c["STATED_METHOD"]).expect("stated method");
        let stated = PrintedRecovery {
            raw_token: stated_raw.clone(),
            value_pct: dec(&stated_raw),
            printed_precision: stated_prec,
            method_label: stated_method,
        };

        let stream_row = StreamRow {
            stream,
            dry_tonnes,
            wet_tonnes: c
                .get("WET_TONNES")
                .filter(|s| !s.trim().is_empty())
                .map(|s| dec(s)),
            moisture_fraction: c
                .get("MOISTURE_PCT")
                .filter(|s| !s.trim().is_empty())
                .map(|s| {
                    dec(s)
                        .checked_div(ExactQty::from_integer(100))
                        .expect("frac")
                }),
            grades: vec![grade_reading],
            stated_contained_t: c
                .get("CONTAINED_T")
                .filter(|s| !s.trim().is_empty())
                .map(|s| dec(s)),
            method,
            raw_dry_token,
            stamp: stamp_from_row(c, idx as u64 + 1),
        };

        let entry = grouped
            .entry((period, species))
            .or_insert_with(|| (stated.clone(), Vec::new()));
        assert_eq!(
            entry.0, stated,
            "conflicting stated recovery across stream rows of same month"
        );
        entry.1.push(stream_row);
    }

    grouped
        .into_iter()
        .map(
            |((period, species), (stated_recovery, streams))| MetBalanceMonth {
                period,
                species,
                streams,
                stated_recovery,
                source_sha256: imported.source_sha256.clone(),
                source_cas_root: imported.source_cas_root,
            },
        )
        .collect()
}

#[test]
fn bd336_worked_example_exact_mass_vs_two_product_and_unstated_rounding_classification() {
    let root = workspace_root();
    let cas = temp_cas_dir("worked-example");

    // Synthetic worked example from `bd-chwo` Design:
    // Feed 2,000,000 t @ 0.60% Cu (12,000 t), Conc 50,000 t @ 22% Cu (11,000 t),
    // Tail 1,950,000 t @ 0.05% Cu (975 t).
    // Mass-measured recovery = 11,000 / 12,000 = 11/12 = 91.6666...% (91.67%).
    // Two-product recovery = 22 * 0.55 / (0.60 * 21.95) = 1210/1317 = 91.87547...% (91.88%).
    // Unaccounted metal = 25 t exact.
    let mk_csv = |stated: &str, method: &str| {
        format!(
            "PERIOD,STREAM,DRY_TONNES,SPECIES,GRADE_PCT,CONTAINED_T,METHOD,STATED_RECOVERY_PCT,STATED_METHOD,PHYSICAL_START_NS,PHYSICAL_END_NS,COLLECTION_NS,AVAILABILITY_NS\n\
             2026-01,Feed,2000000,CuT,0.60,12000,Measured,{stated},{method},1000,2000,2000,3000\n\
             2026-01,Concentrate,50000,CuT,22,11000,Measured,{stated},{method},1000,2000,2000,3000\n\
             2026-01,Tail,1950000,CuT,0.05,975,Measured,{stated},{method},1000,2000,2000,3000\n"
        )
    };

    // Case 1: Statement printing 91.9% with Unstated method matches ONLY two-product -> State ii.
    let imp_919 = import_recovery_led_csv_from_workspace(
        &cas,
        &root,
        RecoveryLedFamily::MetBalanceMonth,
        mk_csv("91.9", "Unstated").as_bytes(),
        PersonalColumnPolicy::Refuse,
    )
    .expect("import 91.9");
    let months_919 = build_months_from_import(&imp_919);
    let v919 = evaluate_month_parity(&months_919[0]).expect("parity 91.9");
    assert_eq!(v919.mcf.feed_metal_t, ExactQty::from_integer(12_000));
    assert_eq!(v919.mcf.conc_metal_t, ExactQty::from_integer(11_000));
    assert_eq!(v919.mcf.tail_metal_t, ExactQty::from_integer(975));
    assert_eq!(v919.mcf.unaccounted_t, ExactQty::from_integer(25));
    assert_eq!(
        v919.mcf.mcf_check_in,
        Some(ExactQty::new(480, 479).unwrap())
    );
    assert_eq!(
        v919.mcf.mcf_check_out,
        Some(ExactQty::new(479, 480).unwrap())
    );
    assert_eq!(
        v919.mass_measured_recovery_pct,
        ExactQty::new(1100, 12).unwrap()
    );
    assert_eq!(
        v919.two_product,
        TwoProductResult::Solved {
            recovery_pct: ExactQty::new(121_000, 1_317).unwrap(),
            mass_pull: ExactQty::new(11, 439).unwrap(),
        }
    );
    assert_eq!(
        v919.state,
        ParityState::StateIiReconstructed {
            formula: RecoveryFormula::TwoProduct
        }
    );
    let log_919 = v919.to_log_json();
    assert!(log_919.contains("\"event\":\"met_parity_month\""));
    assert!(log_919.contains("\"state\":\"state_ii_reconstructed\""));
    assert!(log_919.contains("\"formula\":\"two_product\""));

    // Case 2: Statement printing 91.7% with Unstated method matches ONLY mass-measured -> State ii.
    let imp_917 = import_recovery_led_csv_from_workspace(
        &cas,
        &root,
        RecoveryLedFamily::MetBalanceMonth,
        mk_csv("91.7", "Unstated").as_bytes(),
        PersonalColumnPolicy::Refuse,
    )
    .expect("import 91.7");
    let v917 = evaluate_month_parity(&build_months_from_import(&imp_917)[0]).expect("parity 91.7");
    assert_eq!(
        v917.state,
        ParityState::StateIiReconstructed {
            formula: RecoveryFormula::MassMeasured
        }
    );

    // Case 3: Statement printing 92% (interval [91.5, 92.5]) with Unstated method matches BOTH ->
    // State iv (no silent choice!).
    let imp_92 = import_recovery_led_csv_from_workspace(
        &cas,
        &root,
        RecoveryLedFamily::MetBalanceMonth,
        mk_csv("92", "Unstated").as_bytes(),
        PersonalColumnPolicy::Refuse,
    )
    .expect("import 92");
    let v92 = evaluate_month_parity(&build_months_from_import(&imp_92)[0]).expect("parity 92");
    assert!(matches!(v92.state, ParityState::StateIvUnresolved { .. }));

    // Case 4: Declared two_product with 91.9% -> State i reproduced.
    let imp_decl = import_recovery_led_csv_from_workspace(
        &cas,
        &root,
        RecoveryLedFamily::MetBalanceMonth,
        mk_csv("91.9", "two_product").as_bytes(),
        PersonalColumnPolicy::Refuse,
    )
    .expect("import declared");
    let v_decl =
        evaluate_month_parity(&build_months_from_import(&imp_decl)[0]).expect("parity declared");
    assert_eq!(
        v_decl.state,
        ParityState::StateIReproduced {
            formula: RecoveryFormula::TwoProduct
        }
    );

    let _ = std::fs::remove_dir_all(&cas);
}

#[test]
fn bd336_all_five_file_families_and_bd133_biased_sampler_pack_reproduce_biased_site_statement() {
    let root = workspace_root();
    let cas = temp_cas_dir("five-families-and-bd133");

    // 1. All 5 recovery-led file families import through FMT-CAS-1 with zero UNREGISTERED columns
    //    and validated QuadTemporalStamps + shipment wet-to-dry conservation + feed tags.
    let sampler_csv = concat!(
        "SAMPLER_ID,STREAM,LOT_ID,INCREMENTS,CUT_INTERVAL_S,PHYSICAL_START_NS,PHYSICAL_END_NS,COLLECTION_NS,AVAILABILITY_NS\n",
        "SMP-HEAD-01,Feed,2026-01,720,3600,1000,2000,2000,3000\n",
    );
    let imp_smp = import_recovery_led_csv_from_workspace(
        &cas,
        &root,
        RecoveryLedFamily::SamplerRecord,
        sampler_csv.as_bytes(),
        PersonalColumnPolicy::Refuse,
    )
    .expect("sampler import");
    let smp_row = &imp_smp.admitted_rows[0].raw_cells;
    let sampler = SamplerRecord {
        sampler_id: smp_row["SAMPLER_ID"].clone(),
        stream: StreamRole::parse(&smp_row["STREAM"]).unwrap(),
        lot: smp_row["LOT_ID"].clone(),
        increments: smp_row["INCREMENTS"].parse().unwrap(),
        cut_interval_s: smp_row["CUT_INTERVAL_S"].parse().unwrap(),
        stamp: stamp_from_row(smp_row, 1),
    };
    assert_eq!(sampler.increments, 720);

    let assay_csv = concat!(
        "SAMPLE_ID,LAB,METHOD,BATCH,CERTIFICATE,CRM_RESULTS,SPECIES,ASSAY_PCT,DETECTION_LIMIT_PCT,PHYSICAL_START_NS,PHYSICAL_END_NS,COLLECTION_NS,AVAILABILITY_NS\n",
        "ASSAY-001,ALS-ZM,ME-ICP61,B26-01,CERT-991,PASS_0.99,CuT,0.60,0.005,1000,2000,2000,5000\n",
    );
    let imp_assay = import_recovery_led_csv_from_workspace(
        &cas,
        &root,
        RecoveryLedFamily::AssayRecord,
        assay_csv.as_bytes(),
        PersonalColumnPolicy::Refuse,
    )
    .expect("assay import");
    let arow = &imp_assay.admitted_rows[0].raw_cells;
    let assay = AssayRecord {
        sample_id: arow["SAMPLE_ID"].clone(),
        lab: arow["LAB"].clone(),
        method: arow["METHOD"].clone(),
        batch: arow["BATCH"].clone(),
        certificate: arow["CERTIFICATE"].clone(),
        crm_results: arow["CRM_RESULTS"].clone(),
        species: Species::parse(&arow["SPECIES"]).unwrap(),
        value_mass_fraction: GradeUnit::WtPct
            .to_mass_fraction(dec(&arow["ASSAY_PCT"]))
            .unwrap(),
        detection_limit_fraction: GradeUnit::WtPct
            .to_mass_fraction(dec(&arow["DETECTION_LIMIT_PCT"]))
            .unwrap(),
        raw_token: arow["ASSAY_PCT"].clone(),
        stamp: stamp_from_row(arow, 2),
    };
    assert_eq!(assay.value_mass_fraction, ExactQty::new(6, 1000).unwrap());

    let ship_csv = concat!(
        "LOT_ID,WET_TONNES,MOISTURE_PCT,DRY_TONNES,SELLER_CU_PCT,BUYER_CU_PCT,UMPIRE_CU_PCT,SETTLEMENT_CU_PCT,PHYSICAL_START_NS,PHYSICAL_END_NS,COLLECTION_NS,AVAILABILITY_NS\n",
        "SHIP-2601,10000,8.5,9150,24.10,23.90,24.00,24.00,1000,2000,2000,6000\n",
    );
    let imp_ship = import_recovery_led_csv_from_workspace(
        &cas,
        &root,
        RecoveryLedFamily::Shipment,
        ship_csv.as_bytes(),
        PersonalColumnPolicy::Refuse,
    )
    .expect("shipment import");
    let srow = &imp_ship.admitted_rows[0].raw_cells;
    let shipment = Shipment {
        lot: srow["LOT_ID"].clone(),
        wet_tonnes: dec(&srow["WET_TONNES"]),
        moisture_fraction: GradeUnit::WtPct
            .to_mass_fraction(dec(&srow["MOISTURE_PCT"]))
            .unwrap(),
        dry_tonnes: dec(&srow["DRY_TONNES"]),
        assays: ShipmentAssays {
            seller_fraction: GradeUnit::WtPct
                .to_mass_fraction(dec(&srow["SELLER_CU_PCT"]))
                .unwrap(),
            buyer_fraction: GradeUnit::WtPct
                .to_mass_fraction(dec(&srow["BUYER_CU_PCT"]))
                .unwrap(),
            umpire_fraction: Some(
                GradeUnit::WtPct
                    .to_mass_fraction(dec(&srow["UMPIRE_CU_PCT"]))
                    .unwrap(),
            ),
        },
        settlement_fraction: GradeUnit::WtPct
            .to_mass_fraction(dec(&srow["SETTLEMENT_CU_PCT"]))
            .unwrap(),
        stamp: stamp_from_row(srow, 3),
    };
    validate_shipment(&shipment).expect("exact wet-to-dry shipment conservation holds");

    // Mutating dry_tonnes violates conservation -> FMINE-REF-101.
    let mut bad_ship = shipment;
    bad_ship.dry_tonnes = ExactQty::from_integer(9_200);
    assert_eq!(
        validate_shipment(&bad_ship).unwrap_err().code,
        RefusalCode::Conservation101.as_str()
    );

    let feed_tag_csv = concat!(
        "PERIOD_OR_LOT,FRESH_FRACTION,TRANSITIONAL_FRACTION,PHYSICAL_START_NS,PHYSICAL_END_NS,COLLECTION_NS,AVAILABILITY_NS\n",
        "2026-01,0.72,0.28,1000,2000,2000,3000\n",
    );
    let imp_tag = import_recovery_led_csv_from_workspace(
        &cas,
        &root,
        RecoveryLedFamily::FeedTag,
        feed_tag_csv.as_bytes(),
        PersonalColumnPolicy::Refuse,
    )
    .expect("feed tag import");
    let trow = &imp_tag.admitted_rows[0].raw_cells;
    let tag = FeedTag {
        period_or_lot: trow["PERIOD_OR_LOT"].clone(),
        fresh_fraction: dec(&trow["FRESH_FRACTION"]),
        transitional_fraction: dec(&trow["TRANSITIONAL_FRACTION"]),
        stamp: stamp_from_row(trow, 4),
    };
    validate_feed_tag(&tag).expect("feed tag conservation holds");

    // 2. BD-133 synthetic site pack with seeded head-sampler bias (`sampler = 0.96`):
    //    Parity MUST still reproduce the site's (biased) two-product recovery statement
    //    because parity is arithmetic reproduction, NOT physical truth!
    let biases_text =
        std::fs::read_to_string(root.join("registries/biases.toml")).expect("biases.toml");
    let bias_reg = parse_bias_registry(&biases_text).expect("parse biases");
    let mut cfg = MillBalanceConfig::standard();
    cfg.periods = 4;
    assert!((cfg.biases.sampler - 0.96).abs() < 1e-12);
    let harness = ScoringHarness::new(2_026, "bd-chwo-parity");
    let (obs, sealed_truth) = harness
        .generate_mill_balance(336_001, &cfg, Some(&bias_reg))
        .expect("generate BD-133 biased mill balance");
    let truth = harness
        .open_mill_balance_truth(&sealed_truth)
        .expect("truth");

    let mut csv = String::from(
        "PERIOD,STREAM,DRY_TONNES,SPECIES,GRADE_PCT,METHOD,STATED_RECOVERY_PCT,STATED_METHOD,PHYSICAL_START_NS,PHYSICAL_END_NS,COLLECTION_NS,AVAILABILITY_NS\n",
    );
    for (idx, p) in obs.periods.iter().enumerate() {
        let period = format!("2026-{:02}", idx + 1);
        let tail_t = (p.obs_feed_dry_tonnes - p.obs_conc_dry_tonnes).max(1.0);
        // Site prints its biased observed two-product recovery to 1 decimal place.
        let stated_biased_pct = format!("{:.1}", p.obs_two_product_cu_recovery * 100.0);
        let start = (idx as i64 + 1) * 10_000;
        let end = start + 5_000;
        csv.push_str(&format!(
            "{period},Feed,{:.3},CuT,{:.6},Measured,{stated_biased_pct},two_product,{start},{end},{end},{}\n",
            p.obs_feed_dry_tonnes,
            p.obs_feed_cu_pct,
            end + 1_000
        ));
        csv.push_str(&format!(
            "{period},Concentrate,{:.3},CuT,{:.6},Measured,{stated_biased_pct},two_product,{start},{end},{end},{}\n",
            p.obs_conc_dry_tonnes,
            p.obs_conc_cu_pct,
            end + 1_000
        ));
        csv.push_str(&format!(
            "{period},Tail,{tail_t:.3},CuT,{:.6},Measured,{stated_biased_pct},two_product,{start},{end},{end},{}\n",
            p.obs_tail_cu_pct,
            end + 1_000
        ));
        // Confirm the site's observed head grade truly carries the seeded negative sampler bias.
        assert!(p.obs_feed_cu_pct != truth.periods[idx].true_feed_cu_pct);
    }

    let imp_bd133 = import_recovery_led_csv_from_workspace(
        &cas,
        &root,
        RecoveryLedFamily::MetBalanceMonth,
        csv.as_bytes(),
        PersonalColumnPolicy::Refuse,
    )
    .expect("import BD-133 pack");
    let months = build_months_from_import(&imp_bd133);
    let table = evaluate_parity_table(&months).expect("evaluate BD-133 parity table");
    assert_eq!(table.verdicts.len(), 4);
    for v in &table.verdicts {
        assert_eq!(
            v.state,
            ParityState::StateIReproduced {
                formula: RecoveryFormula::TwoProduct
            },
            "biased site statement must reproduce under parity: {v:?}"
        );
    }

    let _ = std::fs::remove_dir_all(&cas);
}

#[test]
fn bd336_property_permutation_invariance_unit_relabelling_and_swapped_grades_certificate() {
    let root = workspace_root();
    let cas = temp_cas_dir("properties-and-negatives");

    // Property 1: Permuting the order of rows and periods produces byte-identical parity tables.
    let csv_order_a = concat!(
        "PERIOD,STREAM,DRY_TONNES,SPECIES,GRADE_PCT,METHOD,STATED_RECOVERY_PCT,STATED_METHOD,PHYSICAL_START_NS,PHYSICAL_END_NS,COLLECTION_NS,AVAILABILITY_NS\n",
        "2026-01,Feed,2000000,CuT,0.60,Measured,91.9,Unstated,1000,2000,2000,3000\n",
        "2026-01,Concentrate,50000,CuT,22,Measured,91.9,Unstated,1000,2000,2000,3000\n",
        "2026-01,Tail,1950000,CuT,0.05,Measured,91.9,Unstated,1000,2000,2000,3000\n",
        "2026-02,Feed,2000000,CuT,0.60,Measured,91.7,Unstated,2000,3000,3000,4000\n",
        "2026-02,Concentrate,50000,CuT,22,Measured,91.7,Unstated,2000,3000,3000,4000\n",
        "2026-02,Tail,1950000,CuT,0.05,Measured,91.7,Unstated,2000,3000,3000,4000\n",
    );
    let csv_order_b = concat!(
        "PERIOD,STREAM,DRY_TONNES,SPECIES,GRADE_PCT,METHOD,STATED_RECOVERY_PCT,STATED_METHOD,PHYSICAL_START_NS,PHYSICAL_END_NS,COLLECTION_NS,AVAILABILITY_NS\n",
        "2026-02,Tail,1950000,CuT,0.05,Measured,91.7,Unstated,2000,3000,3000,4000\n",
        "2026-01,Concentrate,50000,CuT,22,Measured,91.9,Unstated,1000,2000,2000,3000\n",
        "2026-02,Feed,2000000,CuT,0.60,Measured,91.7,Unstated,2000,3000,3000,4000\n",
        "2026-01,Tail,1950000,CuT,0.05,Measured,91.9,Unstated,1000,2000,2000,3000\n",
        "2026-02,Concentrate,50000,CuT,22,Measured,91.7,Unstated,2000,3000,3000,4000\n",
        "2026-01,Feed,2000000,CuT,0.60,Measured,91.9,Unstated,1000,2000,2000,3000\n",
    );
    let table_a = evaluate_parity_table(&build_months_from_import(
        &import_recovery_led_csv_from_workspace(
            &cas,
            &root,
            RecoveryLedFamily::MetBalanceMonth,
            csv_order_a.as_bytes(),
            PersonalColumnPolicy::Refuse,
        )
        .unwrap(),
    ))
    .unwrap();
    let table_b = evaluate_parity_table(&build_months_from_import(
        &import_recovery_led_csv_from_workspace(
            &cas,
            &root,
            RecoveryLedFamily::MetBalanceMonth,
            csv_order_b.as_bytes(),
            PersonalColumnPolicy::Refuse,
        )
        .unwrap(),
    ))
    .unwrap();
    assert_eq!(table_a.table_digest, table_b.table_digest);

    // Property 2: Unit relabelling (`t` -> `kt` and `wt_pct` -> `g_per_t`, 1% = 10,000 g/t)
    // leaves parity states, exact recoveries, unaccounted metal, and digest IDENTICAL!
    let csv_relabeled = concat!(
        "PERIOD,STREAM,DRY_KT,SPECIES,GRADE_GPT,METHOD,STATED_RECOVERY_PCT,STATED_METHOD,PHYSICAL_START_NS,PHYSICAL_END_NS,COLLECTION_NS,AVAILABILITY_NS\n",
        "2026-01,Feed,2000,CuT,6000,Measured,91.9,Unstated,1000,2000,2000,3000\n",
        "2026-01,Concentrate,50,CuT,220000,Measured,91.9,Unstated,1000,2000,2000,3000\n",
        "2026-01,Tail,1950,CuT,500,Measured,91.9,Unstated,1000,2000,2000,3000\n",
        "2026-02,Feed,2000,CuT,6000,Measured,91.7,Unstated,2000,3000,3000,4000\n",
        "2026-02,Concentrate,50,CuT,220000,Measured,91.7,Unstated,2000,3000,3000,4000\n",
        "2026-02,Tail,1950,CuT,500,Measured,91.7,Unstated,2000,3000,3000,4000\n",
    );
    let table_relabeled = evaluate_parity_table(&build_months_from_import(
        &import_recovery_led_csv_from_workspace(
            &cas,
            &root,
            RecoveryLedFamily::MetBalanceMonth,
            csv_relabeled.as_bytes(),
            PersonalColumnPolicy::Refuse,
        )
        .unwrap(),
    ))
    .unwrap();
    assert_eq!(table_a.table_digest, table_relabeled.table_digest);
    assert_eq!(table_a.verdicts[0].state, table_relabeled.verdicts[0].state);
    assert_eq!(table_a.verdicts[1].state, table_relabeled.verdicts[1].state);

    // Negative/mutation: swapping concentrate (22%) and tailings (0.05%) grades MUST emit a
    // State iii certificate!
    let csv_swapped = concat!(
        "PERIOD,STREAM,DRY_TONNES,SPECIES,GRADE_PCT,METHOD,STATED_RECOVERY_PCT,STATED_METHOD,PHYSICAL_START_NS,PHYSICAL_END_NS,COLLECTION_NS,AVAILABILITY_NS\n",
        "2026-01,Feed,2000000,CuT,0.60,Measured,91.9,two_product,1000,2000,2000,3000\n",
        "2026-01,Concentrate,50000,CuT,0.05,Measured,91.9,two_product,1000,2000,2000,3000\n",
        "2026-01,Tail,1950000,CuT,22,Measured,91.9,two_product,1000,2000,2000,3000\n",
    );
    let v_swapped = evaluate_month_parity(
        &build_months_from_import(
            &import_recovery_led_csv_from_workspace(
                &cas,
                &root,
                RecoveryLedFamily::MetBalanceMonth,
                csv_swapped.as_bytes(),
                PersonalColumnPolicy::Refuse,
            )
            .unwrap(),
        )[0],
    )
    .unwrap();
    match &v_swapped.state {
        ParityState::StateIiiDiscrepancy {
            certificate,
            closing_document,
        } => {
            assert!(certificate.contains("CERT-MET-GRADE-ORDER"));
            assert!(!closing_document.is_empty());
        }
        other => panic!("expected StateIiiDiscrepancy on swapped conc/tail grades, got {other:?}"),
    }

    // Negative/mutation: operator-name column refused at import (`FMINE-REF-303`).
    let csv_operator = concat!(
        "PERIOD,STREAM,DRY_TONNES,SPECIES,GRADE_PCT,METHOD,STATED_RECOVERY_PCT,STATED_METHOD,PHYSICAL_START_NS,PHYSICAL_END_NS,COLLECTION_NS,AVAILABILITY_NS,OPERATOR_NAME\n",
        "2026-01,Feed,2000000,CuT,0.60,Measured,91.9,two_product,1000,2000,2000,3000,Chanda Mulenga\n",
    );
    let err_op = import_recovery_led_csv_from_workspace(
        &cas,
        &root,
        RecoveryLedFamily::MetBalanceMonth,
        csv_operator.as_bytes(),
        PersonalColumnPolicy::Refuse,
    )
    .expect_err("operator-name column must be refused");
    assert_eq!(err_op.code, RefusalCode::Residency303.as_str());

    // Fresh-eyes regression 1: Reconciled statement with 92% (both formulas match [91.5, 92.5])
    // must emit StateIvUnresolved with reconciled_assertion_only=true (never silently pick Mass).
    let csv_rec_ambig = concat!(
        "PERIOD,STREAM,DRY_TONNES,SPECIES,GRADE_PCT,METHOD,STATED_RECOVERY_PCT,STATED_METHOD,PHYSICAL_START_NS,PHYSICAL_END_NS,COLLECTION_NS,AVAILABILITY_NS\n",
        "2026-01,Feed,2000000,CuT,0.60,Reconciled,92,Reconciled,1000,2000,2000,3000\n",
        "2026-01,Concentrate,50000,CuT,22,Reconciled,92,Reconciled,1000,2000,2000,3000\n",
        "2026-01,Tail,1950000,CuT,0.05,Reconciled,92,Reconciled,1000,2000,2000,3000\n",
    );
    let m_rec = build_months_from_import(
        &import_recovery_led_csv_from_workspace(
            &cas,
            &root,
            RecoveryLedFamily::MetBalanceMonth,
            csv_rec_ambig.as_bytes(),
            PersonalColumnPolicy::Refuse,
        )
        .unwrap(),
    );
    let v_rec = evaluate_month_parity(&m_rec[0]).unwrap();
    assert!(v_rec.reconciled_assertion_only);
    assert!(matches!(v_rec.state, ParityState::StateIvUnresolved { .. }));

    // Fresh-eyes regression 2: Single-sided negative wet_tonnes or moisture >= 1 refuses FMINE-REF-109.
    let mut bad_wet = m_rec[0].clone();
    bad_wet.streams[0].wet_tonnes = Some(ExactQty::from_integer(-10));
    bad_wet.streams[0].moisture_fraction = None;
    assert_eq!(
        evaluate_month_parity(&bad_wet).unwrap_err().code,
        RefusalCode::OutsidePhysicalDomain109.as_str()
    );
    let mut bad_moist = m_rec[0].clone();
    bad_moist.streams[0].wet_tonnes = None;
    bad_moist.streams[0].moisture_fraction = Some(ExactQty::from_integer(1));
    assert_eq!(
        evaluate_month_parity(&bad_moist).unwrap_err().code,
        RefusalCode::OutsidePhysicalDomain109.as_str()
    );

    // Fresh-eyes regression 3: table_digest distinguishes different discrepancy certificates and
    // different feed/conc/tail metal totals even when unaccounted_t and state code match.
    let mut m_scaled = build_months_from_import(
        &import_recovery_led_csv_from_workspace(
            &cas,
            &root,
            RecoveryLedFamily::MetBalanceMonth,
            csv_swapped.as_bytes(),
            PersonalColumnPolicy::Refuse,
        )
        .unwrap(),
    );
    let t_swap_1 = evaluate_parity_table(&m_scaled).unwrap();
    m_scaled[0].streams[0].dry_tonnes = ExactQty::from_integer(4_000_000);
    m_scaled[0].streams[1].dry_tonnes = ExactQty::from_integer(100_000);
    m_scaled[0].streams[2].dry_tonnes = ExactQty::from_integer(3_900_000);
    let t_swap_2 = evaluate_parity_table(&m_scaled).unwrap();
    assert_ne!(t_swap_1.table_digest, t_swap_2.table_digest);

    let _ = std::fs::remove_dir_all(&cas);
}
