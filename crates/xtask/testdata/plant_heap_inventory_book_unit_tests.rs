#[cfg(test)]
mod tests {
    use super::*;
    use crate::cards::heap_inventory::tests::qty;
    use fmine_claim::Confidentiality;
    use fmine_core::{anchor::SourceAnchor, hash::sha256};
    use fmine_evidence::{EpistemicStatus, EvidenceClass, KnowledgeState};

    fn integer<Stage>(oz_t: i128) -> TroyOunces<Stage> {
        TroyOunces::new(ExactQty::from_integer(oz_t))
    }

    fn source(
        value: HeapBookInput,
        evidence: EvidenceClass,
        anchor: SourceAnchor,
    ) -> Claim<HeapBookInput> {
        let tag = value.canonical_tag();
        Claim::new(
            INPUT_METRIC,
            value,
            &tag,
            Representation::Deterministic,
            SpatialSupport::PeriodAggregate,
            AdditivityClass::NonAdditive,
            evidence,
            EpistemicStatus::KnownKnown,
            KnowledgeState::Known,
            Confidentiality::public(),
            vec![],
            vec![],
            vec![anchor],
        )
    }

    fn synthetic(value: HeapBookInput) -> Claim<HeapBookInput> {
        let digest = sha256(value.canonical_tag().as_bytes()).0;
        source(
            value,
            EvidenceClass::Assumed,
            SourceAnchor::new("synthetic-book", digest, "book ledger"),
        )
    }

    fn fixture() -> HeapBookInput {
        HeapBookInput {
            pad: "north-heap".into(),
            element: "Au".into(),
            ownership: BookOwnership::ProjectTotal,
            opening_at_ns: 0,
            opening: integer(100),
            comparison_tolerance_oz_t: qty("1"),
            periods: vec![
                BookPeriod {
                    end_ns: 1,
                    placements: BTreeMap::from([
                        (
                            "crushed".into(),
                            BookPlacement::BookCard {
                                contained: integer(80),
                                card: CardVersion {
                                    id: "crushed-book".into(),
                                    revision: "v3".into(),
                                },
                                r_card: qty("0.75"),
                            },
                        ),
                        (
                            "reported ROM".into(),
                            BookPlacement::ReportedRecoverable(integer(10)),
                        ),
                    ]),
                    produced: integer(30),
                    reported_close: Some(integer(139)),
                },
                BookPeriod {
                    end_ns: 2,
                    placements: BTreeMap::new(),
                    produced: integer(20),
                    reported_close: Some(integer(116)),
                },
            ],
        }
    }

    #[test]
    fn test_heap_book_carries_the_card_balance_without_plugging_disclosed_residuals() {
        let input = synthetic(fixture());
        let output = roll_forward_heap_book(&input).unwrap();
        let periods = &output.value.periods;
        // 100 + (80 × .75 + 10) − 30 = 140, then 140 − 20 = 120.
        assert_eq!(periods[0].credited, integer(70));
        assert_eq!(periods[0].closing, integer(140));
        assert_eq!(
            periods[0].comparison,
            Some(BookComparison {
                reported: integer(139),
                residual_oz_t: qty("-1"),
                within_tolerance: true
            })
        );
        assert_eq!(periods[1].opening, integer(140));
        assert_eq!(periods[1].closing, integer(120));
        assert_eq!(
            periods[1].comparison,
            Some(BookComparison {
                reported: integer(116),
                residual_oz_t: qty("-4"),
                within_tolerance: false
            })
        );
        assert_eq!(output.anchors, input.anchors);
        assert_eq!(output.parents, [input.claim_id]);
        assert_eq!(output.evidence, input.evidence);
        assert_eq!(output.value.ownership, BookOwnership::ProjectTotal);
        assert_eq!(output, roll_forward_heap_book(&input).unwrap());
    }

    #[test]
    fn test_heap_book_refuses_negative_inventory_and_mutated_inputs() {
        let mut row = fixture();
        row.periods[0].produced = integer(171);
        assert_eq!(
            roll_forward_heap_book(&synthetic(row)).unwrap_err().code,
            "FMINE-REF-101"
        );
        let mut row = fixture();
        row.periods[1].end_ns = row.periods[0].end_ns;
        assert_eq!(
            roll_forward_heap_book(&synthetic(row)).unwrap_err().code,
            "FMINE-REF-109"
        );
        let mut bound = synthetic(fixture());
        bound.value.periods[0].produced = integer(29);
        assert_eq!(
            roll_forward_heap_book(&bound).unwrap_err().code,
            "FMINE-REF-507"
        );
        let mut row = fixture();
        row.ownership = BookOwnership::Attributable { interest: qty("0") };
        assert_eq!(
            roll_forward_heap_book(&synthetic(row)).unwrap_err().code,
            "FMINE-REF-105"
        );
    }

    #[test]
    #[ignore = "requires local Veladero PDF and pdftotext"]
    fn test_veladero_table_13_3_replays_from_2013_year_end_within_one_ounce() {
        const PDF: &str = "corpus_of_input_docs/veladero-03232018.pdf";
        const SHA256: &str = "2a6827091a7613241234a9af39ea224bed8f422961bf4b0ef6850022045474c9";
        const NS: i64 = 1_000_000_000;
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let pdf = root.join(PDF);
        let digest = sha256(&std::fs::read(&pdf).expect("local public report"));
        assert_eq!(digest.to_hex(), SHA256);
        let page = std::process::Command::new("pdftotext")
            .args(["-layout", "-f", "78", "-l", "78"])
            .arg(&pdf)
            .arg("-")
            .output()
            .expect("independently read public PDF");
        assert!(
            page.status.success(),
            "{}",
            String::from_utf8_lossy(&page.stderr)
        );
        let page = String::from_utf8(page.stdout).unwrap();
        assert!(page.contains("TABLE 13-3 EVALUATION OF PRODUCTION"));
        let columns: Vec<_> = page
            .lines()
            .find(|line| line.trim_start().starts_with("2017"))
            .unwrap()
            .split_whitespace()
            .collect();
        assert_eq!(columns, ["2017", "2016", "2015", "2014", "2013"]);
        let amounts = |text: &str, label: &str| -> [i128; 5] {
            text.lines()
                .find_map(|line| line.trim_start().strip_prefix(label))
                .unwrap()
                .split_whitespace()
                .map(|token| token.replace(',', "").parse().unwrap())
                .collect::<Vec<_>>()
                .try_into()
                .unwrap()
        };
        let placed = amounts(&page, "Placed recoverable Au (oz)");
        let produced = amounts(&page, "Total Production Au (oz)");
        let reported = amounts(page.split_once("Leach Pad Inventory").unwrap().1, "Au (oz)");
        let opening_at_ns = 1_388_534_400 * NS; // 2014-01-01T00:00:00Z
        let periods = [1_420_070_400, 1_451_606_400, 1_483_228_800, 1_514_764_800]
            .into_iter()
            .zip((0..4).rev())
            .map(|(end, i)| BookPeriod {
                end_ns: end * NS,
                placements: BTreeMap::from([(
                    "Table 13-3".into(),
                    BookPlacement::ReportedRecoverable(integer(placed[i])),
                )]),
                produced: integer(produced[i]),
                reported_close: Some(integer(reported[i])),
            })
            .collect();
        let input = source(
            HeapBookInput {
                pad: "Veladero".into(),
                element: "Au".into(),
                ownership: BookOwnership::ProjectTotal,
                opening_at_ns,
                opening: integer(reported[4]),
                periods,
                comparison_tolerance_oz_t: qty("1"),
            },
            EvidenceClass::ISSUER,
            SourceAnchor::new(PDF, digest.0, "p.78 Table 13-3, Au oz rows"),
        );
        let result = roll_forward_heap_book(&input).unwrap();
        let checks: Vec<_> = result
            .value
            .periods
            .iter()
            .map(|row| row.comparison.as_ref().unwrap())
            .collect();
        assert!(checks.iter().all(|row| row.within_tolerance));
        assert_eq!(
            checks
                .iter()
                .map(|row| row.residual_oz_t.num())
                .collect::<Vec<_>>(),
            [-1, -1, 0, 0]
        );
    }
}
