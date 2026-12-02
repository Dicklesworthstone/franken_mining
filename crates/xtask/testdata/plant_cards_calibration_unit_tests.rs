#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn dec(s: &str) -> ExactQty {
        ExactQty::from_decimal_str(s).expect("valid decimal")
    }

    #[test]
    fn test_recovery_calibration_card_known_answers_and_strict_causal_online_coverage() {
        // Synthetic 16-lot sequence: 14 paired lots with exact +3.0 pt mean bias and alternating
        // ±1.0 pt oscillation (exact sample variance = 14 / 13), plus 2 missing-lab lots.
        let mut lots = Vec::new();
        for i in 0..14_usize {
            let offset = if i % 2 == 0 { "4.0" } else { "2.0" };
            let lab = dec("85.0");
            let plant = lab.checked_add(dec(offset)).unwrap();
            lots.push(LabVsPlantLot {
                period_label: format!("2025-{:02}", (i % 12) + 1),
                lot_id: format!("SYNTH-LOT-{:02}", i + 1),
                status: LotPairStatus::Paired {
                    lab_recovery_pct: lab,
                    plant_recovery_pct: plant,
                    printed_diff_pct_pts: Some(dec(offset)),
                },
            });
            if i == 4 || i == 9 {
                lots.push(LabVsPlantLot {
                    period_label: "2025-NA".to_string(),
                    lot_id: format!("SYNTH-MISSING-{i}"),
                    status: LotPairStatus::MissingLabResult {
                        plant_recovery_pct: Some(dec("88.0")),
                        reason: "No Results Available".to_string(),
                    },
                });
            }
        }

        let mut policy = CalibrationCardPolicy::standard_80pct().unwrap();
        policy.warmup_lots = 6;
        policy.naive_half_width_pct_pts = dec("2.5");

        let sha = "a".repeat(64);
        let card = build_recovery_calibration_card(
            "synth-trug-like-v1",
            "SyntheticAutoclave",
            "BTAC-vs-Plant",
            "synthetic:table-1",
            sha.clone(),
            &lots,
            &policy,
        )
        .expect("build synthetic card");

        assert_eq!(card.total_lots, 16);
        assert_eq!(card.paired_count, 14);
        assert_eq!(card.missing_lab_count, 2);
        // Exact mean bias = +3.0 pts; exact unbiased variance = 14 / 13.
        assert_eq!(card.mean_bias_pct_pts, ExactQty::from_integer(3));
        assert_eq!(
            card.sample_variance_pct_pts_sq,
            ExactQty::new(14, 13).unwrap()
        );
        // sqrt(14/13) = 1.03774904... -> exact micro-root 1.037749.
        assert_eq!(
            card.sample_sd_pct_pts,
            ExactQty::new(1_037_749, 1_000_000).unwrap()
        );
        assert_eq!(card.scored_online_count, 8);
        // Raw lab covers only the +2.0 lots (4/8 = 50% < 70% floor) and is heavily biased (+3/1.038 > 0.25).
        assert_eq!(card.raw_lab_covered_count, 4);
        assert_eq!(card.raw_lab_coverage, ExactQty::new(1, 2).unwrap());
        assert_eq!(
            card.raw_lab_flag,
            RecoveryCalibrationFlag::BiasedAndOverconfident
        );
        // Bias-corrected causal intervals cover all 8/8 out-of-sample lots and eliminate bias.
        assert_eq!(card.bias_corrected_covered_count, 8);
        assert_eq!(card.bias_corrected_coverage, ExactQty::from_integer(1));
        assert_eq!(
            card.bias_corrected_flag,
            RecoveryCalibrationFlag::Calibrated
        );

        // Deterministic card digest on identical rerun.
        let card2 = build_recovery_calibration_card(
            "synth-trug-like-v1",
            "SyntheticAutoclave",
            "BTAC-vs-Plant",
            "synthetic:table-1",
            sha,
            &lots,
            &policy,
        )
        .expect("rerun");
        assert_eq!(card.card_digest, card2.card_digest);
    }

    #[test]
    fn test_recovery_calibration_card_refuses_malformed_bounds_duplicates_and_diff_tamper() {
        let policy = CalibrationCardPolicy::standard_80pct().unwrap();
        let sha = "b".repeat(64);
        let mk = |id: &str, lab: &str, plant: &str, diff: Option<&str>| LabVsPlantLot {
            period_label: "Jan 2025".to_string(),
            lot_id: id.to_string(),
            status: LotPairStatus::Paired {
                lab_recovery_pct: dec(lab),
                plant_recovery_pct: dec(plant),
                printed_diff_pct_pts: diff.map(dec),
            },
        };

        // 1. Out-of-range recovery (> 100%) refuses with FMINE-REF-109.
        let oob = vec![
            mk("L1", "101.0", "92.0", None),
            mk("L2", "90.0", "91.0", None),
        ];
        assert_eq!(
            build_recovery_calibration_card("c", "s", "k", "loc", sha.clone(), &oob, &policy)
                .unwrap_err()
                .code,
            "FMINE-REF-109"
        );

        // 2. Duplicate lot_id refuses with FMINE-REF-507.
        let dup = vec![
            mk("L1", "90.0", "91.0", Some("1.0")),
            mk("L1", "89.0", "90.0", Some("1.0")),
        ];
        assert_eq!(
            build_recovery_calibration_card("c", "s", "k", "loc", sha.clone(), &dup, &policy)
                .unwrap_err()
                .code,
            "FMINE-REF-507"
        );

        // 3. Printed diff contradicting plant - lab beyond 0.1 tolerance refuses with FMINE-REF-507.
        let tamper = vec![
            mk("L1", "90.0", "92.0", Some("2.5")),
            mk("L2", "89.0", "90.0", Some("1.0")),
        ];
        assert_eq!(
            build_recovery_calibration_card("c", "s", "k", "loc", sha.clone(), &tamper, &policy)
                .unwrap_err()
                .code,
            "FMINE-REF-507"
        );

        // 4. Printed diff within exact 0.1 rounding tolerance is accepted and counted.
        let rounded = vec![
            mk("L1", "90.0", "92.0", Some("2.1")),
            mk("L2", "89.0", "90.0", Some("1.0")),
        ];
        let ok_card =
            build_recovery_calibration_card("c", "s", "k", "loc", sha.clone(), &rounded, &policy)
                .expect("0.1 rounding gap accepted");
        assert_eq!(ok_card.printed_diff_rounding_discrepancies, 1);
        assert_eq!(ok_card.raw_lab_flag, RecoveryCalibrationFlag::Unscored);

        // 5. Fewer than 2 paired lots refuses with FMINE-REF-201; bad SHA refuses with FMINE-REF-107.
        let too_few = vec![mk("L1", "90.0", "92.0", Some("2.0"))];
        assert_eq!(
            build_recovery_calibration_card("c", "s", "k", "loc", sha, &too_few, &policy)
                .unwrap_err()
                .code,
            "FMINE-REF-201"
        );
        assert_eq!(
            build_recovery_calibration_card("c", "s", "k", "loc", "bad-sha", &rounded, &policy)
                .unwrap_err()
                .code,
            "FMINE-REF-107"
        );
    }

    #[test]
    fn test_parse_markdown_lab_vs_plant_table_multipage_synthetic() {
        let md = "\
**Table X Synthetic Lab vs Plant**

|**Date**|**Lot Name**|**BTAC**|**Plant**|**Diff**|
|---|---|---|---|---|
|Jan 2024|Lot #1|88.0|90.5|2.5|
|Feb 2024|Lot #2||89.1|N/A|

March 15, 2024
Page 1
<!-- p.2 -->
Synthetic NI 43-101 Technical Report

|Mar 2024|Lot #3|No Results Available|91.0|N/A|
|---|---|---|---|---|
|Apr 2024|Lot #4|86.4|92.0|5.6|

Narrative paragraph terminates the table.
";
        let lots = parse_markdown_lab_vs_plant_table(md, "**Table X Synthetic Lab vs Plant**")
            .expect("parse multipage synthetic table");
        assert_eq!(lots.len(), 4);
        assert!(matches!(lots[0].status, LotPairStatus::Paired { .. }));
        assert!(matches!(
            lots[1].status,
            LotPairStatus::MissingLabResult { .. }
        ));
        assert!(matches!(
            lots[2].status,
            LotPairStatus::MissingLabResult { .. }
        ));
        assert!(matches!(lots[3].status, LotPairStatus::Paired { .. }));
    }

    #[test]
    fn test_71_lot_expanding_window_no_lcm_overflow_and_policy_digest() {
        // Synthetic 83-lot stress test (71 paired + 12 missing) verifying zero i128 LCM overflow
        // across expanding-window steps t = 10..71 and verifying card_digest sensitivity to policy.
        let mut lots = Vec::new();
        for i in 0..71_usize {
            let offset_tenths = match i % 7 {
                0 => 62,  // +6.2 (> +5)
                1 => -54, // -5.4 (< -5)
                2 => 13,
                3 => 37,
                4 => -8,
                5 => 41,
                _ => 29,
            };
            let lab = dec("88.0");
            let diff = ExactQty::new(offset_tenths, 10).unwrap();
            let plant = lab.checked_add(diff).unwrap();
            let printed = if i % 10 == 0 {
                diff.checked_add(ExactQty::new(1, 10).unwrap()).unwrap()
            } else {
                diff
            };
            lots.push(LabVsPlantLot {
                period_label: format!("2020-{:02}", (i % 12) + 1),
                lot_id: format!("STRESS-71-LOT-{:03}", i + 1),
                status: LotPairStatus::Paired {
                    lab_recovery_pct: lab,
                    plant_recovery_pct: plant,
                    printed_diff_pct_pts: Some(printed),
                },
            });
            if i < 12 {
                lots.push(LabVsPlantLot {
                    period_label: format!("2020-NA-{i}"),
                    lot_id: format!("STRESS-71-MISSING-{:02}", i + 1),
                    status: LotPairStatus::MissingLabResult {
                        plant_recovery_pct: Some(dec("90.0")),
                        reason: "No Results Available".to_string(),
                    },
                });
            }
        }

        let policy_a = CalibrationCardPolicy::standard_80pct().unwrap();
        let mut policy_b = policy_a.clone();
        policy_b.warmup_lots = 12;

        let sha = "c".repeat(64);
        let card_a = build_recovery_calibration_card(
            "stress-71-v1",
            "SyntheticStressSite",
            "BTAC-vs-Plant",
            "synthetic:stress-71",
            sha.clone(),
            &lots,
            &policy_a,
        )
        .expect("71-lot expanding window must not overflow");
        let card_b = build_recovery_calibration_card(
            "stress-71-v1",
            "SyntheticStressSite",
            "BTAC-vs-Plant",
            "synthetic:stress-71",
            sha,
            &lots,
            &policy_b,
        )
        .expect("policy_b card");

        assert_eq!(card_a.total_lots, 83);
        assert_eq!(card_a.paired_count, 71);
        assert_eq!(card_a.missing_lab_count, 12);
        assert_eq!(card_a.scored_online_count, 61);
        assert_eq!(card_a.printed_diff_rounding_discrepancies, 8);
        assert_ne!(card_a.card_digest, card_b.card_digest);

        // Fresh-eyes regressions (C-1..C-5):
        // (1) 256-bit overflow-free cmp_qty across huge i128 denominators (~10^25 product).
        let big_a = ExactQty::new(
            1_000_000_000_000_000_000_000_001,
            3_000_000_000_000_000_000_000_000,
        )
        .unwrap();
        let big_b = ExactQty::new(
            1_000_000_000_000_000_000_000_000,
            3_000_000_000_000_000_000_000_001,
        )
        .unwrap();
        assert_eq!(cmp_qty(big_a, big_b).unwrap(), Ordering::Greater);
        assert_eq!(
            cmp_qty(big_a.checked_neg().unwrap(), big_b.checked_neg().unwrap()).unwrap(),
            Ordering::Less
        );

        // (2) coverage_lower_tolerance >= nominal_coverage_target refuses (FMINE-REF-109).
        let mut bad_pol = policy_a.clone();
        bad_pol.coverage_lower_tolerance = bad_pol.nominal_coverage_target;
        assert_eq!(
            build_recovery_calibration_card("c", "s", "k", "loc", "d".repeat(64), &lots, &bad_pol)
                .unwrap_err()
                .code,
            "FMINE-REF-109"
        );

        // (3) Truncated pipe row refuses (FMINE-REF-107) instead of silently dropping; non-March date breaks work.
        let truncated_md = "**T**\n|Jan 2026|Lot 1|90.0|91.0|1.0|\n|Feb 2026|Lot 2|89.0|\n";
        assert_eq!(
            parse_markdown_lab_vs_plant_table(truncated_md, "**T**")
                .unwrap_err()
                .code,
            "FMINE-REF-107"
        );
        let feb_break_md = "**T**\n|Jan 2026|Lot 1|90.0|91.0|1.0|\n\nFebruary 27, 2026\nPage 4\n\n|Feb 2026|Lot 2|89.0|90.0|1.0|\n";
        assert_eq!(
            parse_markdown_lab_vs_plant_table(feb_break_md, "**T**")
                .expect("February page break supported")
                .len(),
            2
        );

        // (4) Untrimmed lot_id refuses (FMINE-REF-107); scored_online_count == 1 stays Unscored.
        let mut untrimmed = lots[..3].to_vec();
        untrimmed[0].lot_id = " padded ".to_string();
        assert_eq!(
            build_recovery_calibration_card(
                "c",
                "s",
                "k",
                "loc",
                "d".repeat(64),
                &untrimmed,
                &policy_a
            )
            .unwrap_err()
            .code,
            "FMINE-REF-107"
        );
        let mut one_online_pol = policy_a.clone();
        one_online_pol.warmup_lots = 2;
        let three_paired: Vec<LabVsPlantLot> = lots
            .iter()
            .filter(|l| matches!(l.status, LotPairStatus::Paired { .. }))
            .take(3)
            .cloned()
            .collect();
        let one_online_card = build_recovery_calibration_card(
            "c",
            "s",
            "k",
            "loc",
            "d".repeat(64),
            &three_paired,
            &one_online_pol,
        )
        .expect("single online lot builds");
        assert_eq!(one_online_card.scored_online_count, 1);
        assert_eq!(
            one_online_card.raw_lab_flag,
            RecoveryCalibrationFlag::Unscored
        );
        assert_eq!(
            one_online_card.bias_corrected_flag,
            RecoveryCalibrationFlag::Unscored
        );

        // (5) Reordering lots with identical aggregate stats produces a distinct card_digest.
        let mut reordered = three_paired.clone();
        reordered.reverse();
        let reordered_card = build_recovery_calibration_card(
            "c",
            "s",
            "k",
            "loc",
            "d".repeat(64),
            &reordered,
            &one_online_pol,
        )
        .expect("reordered builds");
        assert_ne!(one_online_card.card_digest, reordered_card.card_digest);
    }

    #[test]
    fn micro_sd_floors_below_a_perfect_square_at_large_denominator() {
        let variance = ExactQty::new(i128::MAX - 1, i128::MAX).unwrap();
        assert_eq!(
            exact_sqrt_micro(variance).unwrap(),
            ExactQty::new(999_999, 1_000_000).unwrap()
        );
    }

    /// Real-file lane test (`BD-289`, `FACT E177`): reproduces Turquoise Ridge's 71 monthly
    /// BTAC-vs-plant pairs from the local gitignored NI 43-101 extraction (Table 13-2, pp. 136-138).
    #[test]
    #[ignore = "requires local gitignored corpus_of_input_docs/markdown_extractions/Turquoise-Ridge-Technical-Report-March2024.md"]
    fn test_e177_turquoise_ridge_71_pairs_real_corpus_card() {
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .and_then(|p| p.parent())
            .expect("workspace root")
            .to_path_buf();
        let path = root.join(
            "corpus_of_input_docs/markdown_extractions/Turquoise-Ridge-Technical-Report-March2024.md",
        );
        let bytes = std::fs::read(&path).expect("read local Turquoise Ridge markdown extraction");
        let sha_hex = sha256(&bytes).to_hex();
        assert_eq!(
            sha_hex,
            "9f55b4e0ea8300d26a6893f80db62fe034a95d92764145986009567370a85029"
        );
        let text = String::from_utf8(bytes).expect("utf-8");
        let lots = parse_markdown_lab_vs_plant_table(
            &text,
            "**Table 13-2 TRUG Monthly Composite BTAC vs Plant Results**",
        )
        .expect("parse Table 13-2");

        let policy = CalibrationCardPolicy::standard_80pct().expect("standard policy");
        let card = build_recovery_calibration_card(
            "trug-btac-vs-plant-2008-2014-v1",
            "Turquoise Ridge Underground (NGM 61.5% Barrick / 38.5% Newmont)",
            "Autoclave BTAC vs Commercial Plant",
            "Turquoise-Ridge-Technical-Report-March2024.md:Table-13-2:p136-138",
            sha_hex,
            &lots,
            &policy,
        )
        .expect("build Turquoise Ridge E177 calibration card");

        // Exact reproduction of FACT E177 (71 paired lots + 12 missing BTAC lots = 83 total).
        assert_eq!(card.total_lots, 83);
        assert_eq!(card.paired_count, 71);
        assert_eq!(card.missing_lab_count, 12);
        // Mean plant - BTAC = +1667 / 710 = +2.347887... -> +2.35 percentage points.
        assert_eq!(card.mean_bias_pct_pts, ExactQty::new(1_667, 710).unwrap());
        // FACT (E177, Table 13-2): the exact variance independently follows from the printed
        // lab and plant pairs. The published card reports the floor on its six-decimal grid.
        assert_eq!(
            card.sample_variance_pct_pts_sq,
            ExactQty::new(1_001_027, 49_700).unwrap()
        );
        assert_eq!(
            card.sample_sd_pct_pts,
            ExactQty::new(4_487_915, 1_000_000).unwrap()
        );
        // Outlier counts: 17 lots > +5 pts, 1 lot < -5 pts (Lot #83: -5.4).
        assert_eq!(card.lots_strictly_above_threshold, 17);
        assert_eq!(card.lots_strictly_below_neg_threshold, 1);
        // 10 lots have exact ±0.1 pt pre-rounding differences in the printed Difference column.
        assert_eq!(card.printed_diff_rounding_discrepancies, 10);
        // Strictly causal expanding-window scoring on lots 11..=71 (61 out-of-sample lots):
        // Raw BTAC (±5 pts): 45/61 (73.77%), standardized bias +0.5232 -> Biased.
        // Bias-corrected causal 80% interval: 51/61 (83.61%), standardized bias +0.1223 -> Calibrated.
        assert_eq!(card.scored_online_count, 61);
        assert_eq!(card.raw_lab_covered_count, 45);
        assert_eq!(card.bias_corrected_covered_count, 51);
        assert_eq!(card.raw_lab_flag, RecoveryCalibrationFlag::Biased);
        assert_eq!(
            card.bias_corrected_flag,
            RecoveryCalibrationFlag::Calibrated
        );
    }
}
