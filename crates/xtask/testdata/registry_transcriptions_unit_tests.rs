#[cfg(test)]
mod tests {
    use super::*;

    const SHA_D: &str = "dddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddd";
    const SHA_E: &str = "eeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeee";

    fn docs() -> Vec<DocumentRow> {
        let doc = |file: &str, sha: &str, pages| DocumentRow {
            file: file.to_string(),
            dir: "corpus".to_string(),
            kind: "mda".to_string(),
            url: format!("https://example.invalid/{file}"),
            url_basis: "W1 table".to_string(),
            published_at: "2030-02-01".to_string(),
            published_at_basis: "FACT: synthetic".to_string(),
            pages,
            bytes: 10,
            sha256: sha.to_string(),
        };
        vec![doc("Deck.pdf", SHA_D, 15), doc("Mda.pdf", SHA_E, 80)]
    }

    fn d(mantissa: i128, scale: u32) -> Decimal {
        Decimal { mantissa, scale }
    }

    /// One `[[entry]]` row; `token` is printed as given.
    fn entry(reader: &str, doc: &str, page: u64, row: &str, token: &str, quantity: &str) -> String {
        let sha = if doc == "Deck.pdf" { SHA_D } else { SHA_E };
        format!(
            "\n[[entry]]\ndoc = \"{doc}\"\ndoc_sha256 = \"{sha}\"\npage = {page}\ntable = \"Reserves roll-forward\"\n\
             row = \"{row}\"\ncol = \"2030\"\ntoken = \"{token}\"\nquantity = \"{quantity}\"\nunit = \"Moz\"\n\
             basis = \"attributable\"\nperiod = \"2030\"\nreader = \"{reader}\"\n"
        )
    }

    fn registry(rows: &[String]) -> String {
        format!(
            "schema = \"fmine.transcriptions.v1\"\nissuer = \"demo\"\n{}",
            rows.concat()
        )
    }

    /// The synthetic golden list: two documents, two quantities each, both read by two readers.
    fn golden() -> Vec<String> {
        let mut rows = Vec::new();
        for reader in ["reader_a", "reader_b"] {
            rows.push(entry(
                reader,
                "Deck.pdf",
                14,
                "Depletion",
                "(3.6)",
                "depletion",
            ));
            rows.push(entry(
                reader,
                "Deck.pdf",
                14,
                "Net change",
                "1.7",
                "net_change",
            ));
            rows.push(entry(
                reader,
                "Mda.pdf",
                71,
                "Depletion",
                "(3.7)",
                "depletion",
            ));
            rows.push(entry(
                reader,
                "Mda.pdf",
                71,
                "Net change",
                "1.8",
                "net_change",
            ));
        }
        rows
    }

    fn refusal(text: &str) -> SourcesError {
        match parse_transcriptions(text, "demo", &docs()) {
            Ok(r) => panic!("accepted: {r:?}"),
            Err(e) => e,
        }
    }

    #[test]
    fn test_parse_token_cases() {
        for (token, want) in [
            ("(708)", Token::Point(d(-708, 0))),
            ("6.7", Token::Point(d(67, 1))),
            ("200 - 230", Token::Range(d(200, 0), d(230, 0))),
            ("200\u{2013}230", Token::Range(d(200, 0), d(230, 0))),
            ("1.5 \u{2013} 2", Token::Range(d(15, 1), d(2, 0))),
            ("1,423", Token::Point(d(1423, 0))),
            ("12,345,678.90", Token::Point(d(1_234_567_890, 2))),
            ("-3.6", Token::Point(d(-36, 1))),
            ("\u{2212}3.6", Token::Point(d(-36, 1))),
            ("(0.05)", Token::Point(d(-5, 2))),
            ("0", Token::Point(d(0, 0))),
            ("85", Token::Point(d(85, 0))),
        ] {
            assert_eq!(parse_token(token), Ok(want), "{token}");
        }
        for (token, why) in [
            ("", "not a number"),
            ("n/a", "not a number"),
            ("\u{2014}", "not a number"),
            ("1,23", "not a number"),
            ("1234,567", "not a number"),
            ("1 234", "not a number"),
            ("012", "leading zero"),
            ("1.", "no digits after"),
            (".5", "not a number"),
            ("1.2.3", "no digits after"),
            ("((1))", "not a number"),
            ("-(1)", "not a number"),
            ("--1", "not a number"),
            ("230 - 200", "low end exceeds"),
            ("0.1234567890123456789", "decimal places"),
            ("170141183460469231731687303715884105728", "too many digits"),
        ] {
            match parse_token(token) {
                Ok(t) => panic!("{token:?} parsed as {t:?}"),
                Err(e) => assert!(e.contains(why), "{token:?}: {e}"),
            }
        }
    }

    #[test]
    fn filed_geo_prices_keep_the_printed_dollar_and_require_a_usd_price_unit() {
        for (unit, quoted, numeric, decimal) in [
            ("usd_per_oz", "$1,250", "1,250", d(1250, 0)),
            ("usd_per_lb", "$2.70", "2.70", d(270, 2)),
        ] {
            let rows = |second| {
                registry(&[
                    entry("reader_a", "Deck.pdf", 14, "Price", quoted, "price"),
                    entry("reader_b", "Deck.pdf", 14, "Price", second, "price"),
                ])
                .replace("unit = \"Moz\"", &format!("unit = \"{unit}\""))
            };
            let accepted = agree(&parse_transcriptions(&rows(quoted), "demo", &docs()).unwrap());
            assert_eq!(accepted.accepted.len(), 1);
            assert_eq!(accepted.accepted[0].token, quoted);
            assert_eq!(accepted.accepted[0].value, Token::Point(decimal));

            let disagree = agree(&parse_transcriptions(&rows(numeric), "demo", &docs()).unwrap());
            assert!(disagree.accepted.is_empty());
            assert_eq!(disagree.disagreements.len(), 1);
            assert!(refusal(&rows(quoted).replace(unit, "moz")).reason.contains("token:"));
        }
    }

    #[test]
    fn inclusive_bounds_remain_directional_assertions() {
        for (token, expected) in [
            ("<= 120", Token::AtMost(d(120, 0))),
            ("≤1,200.50", Token::AtMost(d(120050, 2))),
            ("at most (0.05)", Token::AtMost(d(-5, 2))),
            (">= 125", Token::AtLeast(d(125, 0))),
            ("≥-3.6", Token::AtLeast(d(-36, 1))),
            (" at least 0 ", Token::AtLeast(d(0, 0))),
        ] {
            assert_eq!(parse_token(token), Ok(expected), "{token}");
        }
        for token in [
            "< 120",
            "> 120",
            "approximately 120",
            "at most",
            "<=",
            "≤≤120",
            "at least 100 - 120",
            "<= 100 - 120",
            "at most ≥120",
            "at least 1,23",
        ] {
            assert!(parse_token(token).is_err(), "{token}");
        }
    }

    #[test]
    fn bound_readers_must_agree_on_the_original_direction_and_token() {
        let rows = |second: &str| {
            registry(&[
                entry(
                    "reader_a",
                    "Deck.pdf",
                    1,
                    "Guidance",
                    "≤ 120",
                    "guidance_demo",
                ),
                entry(
                    "reader_b",
                    "Deck.pdf",
                    1,
                    "Guidance",
                    second,
                    "guidance_demo",
                ),
            ])
        };
        let accepted = agree(&parse_transcriptions(&rows("≤ 120"), "demo", &docs()).unwrap());
        assert_eq!(accepted.accepted.len(), 1);
        assert_eq!(accepted.accepted[0].value, Token::AtMost(d(120, 0)));
        assert_eq!(accepted.accepted[0].token, "≤ 120");
        for second in ["≥ 120", "120", "<= 120"] {
            let disagreement =
                agree(&parse_transcriptions(&rows(second), "demo", &docs()).unwrap());
            assert!(disagreement.accepted.is_empty());
            assert_eq!(disagreement.disagreements.len(), 1);
            assert!(!disagreement.is_complete_for_prefix("guidance_"));
        }
    }

    #[test]
    fn test_two_reader_agreement_and_golden_digest() {
        let reg = parse_transcriptions(&registry(&golden()), "demo", &docs()).expect("valid");
        assert_eq!(reg.entries.len(), 8);
        let a = agree(&reg);
        assert!(a.is_consistent() && a.single_reader.is_empty());
        let cited: Vec<String> = a.accepted.iter().map(|v| v.locator.to_string()).collect();
        assert_eq!(
            cited,
            [
                "Deck.pdf:p14:Reserves roll-forward:Depletion/2030",
                "Deck.pdf:p14:Reserves roll-forward:Net change/2030",
                "Mda.pdf:p71:Reserves roll-forward:Depletion/2030",
                "Mda.pdf:p71:Reserves roll-forward:Net change/2030",
            ]
        );
        assert_eq!(a.accepted[0].value, Token::Point(d(-36, 1)));
        assert_eq!(a.accepted[0].readers, ["reader_a", "reader_b"]);
        // Golden: the digest of the synthetic list above, recomputed outside Rust from the same four lines.
        assert_eq!(
            a.digest(),
            "64cb8b46f1188b6dbdfee984255b2170406e1168acd2dd232542961ad470cada"
        );
        // Entry order does not move the digest; readers do not enter it.
        let mut shuffled = golden();
        shuffled.reverse();
        let b = agree(&parse_transcriptions(&registry(&shuffled), "demo", &docs()).expect("valid"));
        assert_eq!(b.digest(), a.digest());
    }

    #[test]
    fn agreement_digest_keeps_tab_delimited_metadata_in_its_own_field() {
        let agreement = |unit, basis| {
            let rows = ["reader_a", "reader_b"].map(|reader| {
                entry(reader, "Deck.pdf", 14, "Opening", "42", "opening")
                    .replace("unit = \"Moz\"", &format!("unit = \"{unit}\""))
                    .replace("basis = \"attributable\"", &format!("basis = \"{basis}\""))
            });
            agree(&parse_transcriptions(&registry(&rows), "demo", &docs()).unwrap())
        };
        let left = agreement("Moz\tattributable", "reported");
        let right = agreement("Moz", "attributable\treported");
        let literal_escape = agreement("Moz%09attributable", "reported");
        assert_eq!(left.accepted[0].unit, "Moz\tattributable");
        assert_eq!(right.accepted[0].basis, "attributable\treported");
        assert_ne!(left.digest(), right.digest());
        assert_ne!(left.digest(), literal_escape.digest());
    }

    #[test]
    fn pending_quantity_competitors_retain_both_locations_even_for_equal_values() {
        let mut rows = golden();
        rows.push(entry(
            "reader_c",
            "Deck.pdf",
            13,
            "Depletion",
            "(3.6)",
            "depletion",
        ));
        let agreement = agree(&parse_transcriptions(&registry(&rows), "demo", &docs()).unwrap());
        let clashes = agreement.accepted_pending_clashes();
        assert_eq!(clashes.len(), 1);
        assert!(clashes[0].contains("quantity depletion"));
        assert!(clashes[0].contains("accepted at Deck.pdf:p14:"));
        assert!(clashes[0].contains("pending at Deck.pdf:p13:"));
        assert!(clashes[0].contains("reader_c"));
        // Ordinary consistency permits pending reads; consumers requiring a unique quantity opt in.
        assert!(agreement.is_consistent());
        rows.reverse();
        let reordered = agree(&parse_transcriptions(&registry(&rows), "demo", &docs()).unwrap());
        assert_eq!(clashes, reordered.accepted_pending_clashes());

        let mut unknown = agreement.clone();
        unknown.rejected_quantities.clear();
        assert_eq!(unknown.accepted_pending_clashes().len(), 2);
        assert!(
            unknown
                .accepted_pending_clashes()
                .iter()
                .all(|s| s.contains("identity unknown"))
        );
        let at = unknown.single_reader[0].0.clone();
        unknown.rejected_quantities.insert(at, BTreeSet::new());
        assert_eq!(unknown.accepted_pending_clashes().len(), 2);
    }

    #[test]
    fn unrelated_pending_quantities_and_other_documents_do_not_compete() {
        let mut rows = golden();
        rows.push(entry(
            "reader_c", "Deck.pdf", 13, "Opening", "10.0", "opening",
        ));
        let mut agreement =
            agree(&parse_transcriptions(&registry(&rows), "demo", &docs()).unwrap());
        assert!(agreement.accepted_pending_clashes().is_empty());
        let pending = agreement.single_reader[0].0.clone();
        agreement
            .rejected_quantities
            .insert(pending, ["depletion".into()].into());
        agreement.accepted.retain(|a| a.locator.doc == "Mda.pdf");
        assert!(agreement.accepted_pending_clashes().is_empty());
    }

    #[test]
    fn test_disagreement_is_listed_never_resolved() {
        // Planted negative: reader_b reads the deck's depletion as (3.5).
        let mut rows = golden();
        rows[4] = entry(
            "reader_b",
            "Deck.pdf",
            14,
            "Depletion",
            "(3.5)",
            "depletion",
        );
        let a = agree(&parse_transcriptions(&registry(&rows), "demo", &docs()).expect("valid"));
        assert!(!a.is_consistent());
        assert_eq!(a.accepted.len(), 3);
        assert_eq!(
            a.disagreements,
            [Disagreement {
                locator: Locator {
                    doc: "Deck.pdf".to_string(),
                    page: 14,
                    table: "Reserves roll-forward".to_string(),
                    row: "Depletion".to_string(),
                    col: "2030".to_string(),
                },
                readers: vec!["reader_a".to_string(), "reader_b".to_string()],
                fields: vec!["token"],
            }]
        );
        // A third reader who agrees with reader_a does not outvote reader_b.
        rows.push(entry(
            "reader_c",
            "Deck.pdf",
            14,
            "Depletion",
            "(3.6)",
            "depletion",
        ));
        let a = agree(&parse_transcriptions(&registry(&rows), "demo", &docs()).expect("valid"));
        assert_eq!(a.disagreements.len(), 1);
        assert_eq!(a.disagreements[0].readers.len(), 3);
        // A misread row label is a different locator: two single-reader entries, nothing accepted there.
        let mut rows = golden();
        rows[5] = entry(
            "reader_b",
            "Deck.pdf",
            14,
            "Net changes",
            "1.7",
            "net_change",
        );
        let a = agree(&parse_transcriptions(&registry(&rows), "demo", &docs()).expect("valid"));
        assert!(a.is_consistent());
        assert_eq!(a.accepted.len(), 3);
        assert_eq!(a.single_reader.len(), 2);
        // One quantity agreed at two locators of one document: neither is accepted.
        let mut rows = golden();
        for reader in ["reader_c", "reader_d"] {
            rows.push(entry(
                reader,
                "Deck.pdf",
                13,
                "Depletion",
                "(3.6)",
                "depletion",
            ));
        }
        let a = agree(&parse_transcriptions(&registry(&rows), "demo", &docs()).expect("valid"));
        assert_eq!(a.quantity_clashes.len(), 1);
        assert_eq!(a.quantity_clashes[0].2.len(), 2);
        assert_eq!(a.accepted.len(), 3);
        assert!(!a.is_consistent());
    }

    #[test]
    fn test_transcription_registry_refusals() {
        let one = |row: String| registry(&[row]);
        let base = entry(
            "reader_a",
            "Deck.pdf",
            14,
            "Depletion",
            "(3.6)",
            "depletion",
        );
        for (text, why) in [
            (
                one(base.replace("Deck.pdf", "Other.pdf")),
                "is not a registered [[document]]",
            ),
            (one(base.replace(SHA_D, SHA_E)), "read from other bytes"),
            (
                one(base.replace("page = 14", "page = 16")),
                "past \"Deck.pdf\"'s 15 pages",
            ),
            (one(base.replace("(3.6)", "n/a")), "token: not a number"),
            (
                one(base.replace("reader_a", "Jane Doe")),
                "must be a role id",
            ),
            (
                one(base.replace("\"depletion\"", "\"Depletion\"")),
                "quantity \"Depletion\"",
            ),
            (
                one(base.replace("period = ", "vintage = ")),
                "unknown key \"vintage\"",
            ),
            (
                registry(&[base.clone(), base.clone()]),
                "enters Deck.pdf:p14",
            ),
            (
                registry(&[
                    base.clone(),
                    entry(
                        "reader_a",
                        "Deck.pdf",
                        14,
                        "Depletions",
                        "(3.6)",
                        "depletion",
                    ),
                ]),
                "enters quantity \"depletion\" twice",
            ),
            (
                one(base.replace("[[entry]]", "[[row]]")),
                "unknown table [[row]]",
            ),
        ] {
            let e = refusal(&text);
            assert!(e.reason.contains(why) && e.line > 0, "{why}: {e}");
        }
        let e = refusal(&registry(&[]).replace("\"demo\"", "\"other\""));
        assert!(e.reason.contains("not the sources registry's"), "{e}");
        let e = refusal(&registry(&[]).replace("v1", "v0"));
        assert!(
            e.reason.contains("is not \"fmine.transcriptions.v1\""),
            "{e}"
        );
    }

    fn comparative_registry() -> String {
        let current = golden();
        let comparative: Vec<String> = current
            .iter()
            .map(|row| row.replace("2030", "2029"))
            .collect();
        registry(&[current, comparative].concat())
    }

    #[test]
    fn full_period_admission_retains_every_comparative_value_and_original_agreement() {
        let text = comparative_registry();
        let parsed = parse_transcriptions_all_periods(&text, "demo", &docs()).unwrap();
        assert_eq!(parsed.entries.len(), 16);
        let full = agree_all_periods(&parsed);
        assert!(full.is_consistent());
        assert!(full.single_reader.is_empty());
        assert_eq!(full.accepted.len(), 8);
        for period in ["2029", "2030"] {
            let selected = parse_transcriptions_for_period(&text, "demo", &docs(), period).unwrap();
            let expected = agree(&selected).accepted;
            let actual: Vec<_> = full
                .accepted
                .iter()
                .filter(|a| a.period == period)
                .cloned()
                .collect();
            assert_eq!(actual, expected);
        }
        let mut reversed = parsed.clone();
        reversed.entries.reverse();
        assert_eq!(full, agree_all_periods(&reversed));
        assert_eq!(full.digest(), agree_all_periods(&reversed).digest());
        assert!(
            !agree(&parsed).is_consistent(),
            "legacy document-wide admission stays explicit"
        );
    }

    #[test]
    fn full_period_admission_keeps_reader_period_disagreements_and_pending_identities() {
        let original = golden();
        let wrong_period = registry(&original).replacen(
            "period = \"2030\"\nreader = \"reader_b\"",
            "period = \"2029\"\nreader = \"reader_b\"",
            1,
        );
        let parsed = parse_transcriptions_all_periods(&wrong_period, "demo", &docs()).unwrap();
        let agreement = agree_all_periods(&parsed);
        assert!(!agreement.is_consistent());
        assert_eq!(agreement.disagreements.len(), 1);
        assert_eq!(agreement.disagreements[0].fields, ["period"]);
        assert_eq!(agreement.disagreements[0].readers, ["reader_a", "reader_b"]);
        assert_eq!(agreement.accepted.len(), 3);
        assert!(!agreement.is_complete_for_prefix("depletion"));

        let pending = entry(
            "reader_a",
            "Deck.pdf",
            14,
            "Depletion",
            "(4.1)",
            "depletion",
        )
        .replace("2030", "2029");
        let parsed = parse_transcriptions_all_periods(
            &registry(&[original, vec![pending]].concat()),
            "demo",
            &docs(),
        )
        .unwrap();
        let agreement = agree_all_periods(&parsed);
        assert!(agreement.is_consistent());
        assert_eq!(agreement.accepted.len(), 4);
        assert_eq!(agreement.single_reader.len(), 1);
        assert!(!agreement.is_complete_for_prefix("depletion"));
        assert!(agreement.is_complete_for_prefix("company_"));
    }

    #[test]
    fn full_period_admission_never_accepts_two_locations_for_the_same_period() {
        let text = comparative_registry();
        let duplicate = entry(
            "reader_a",
            "Deck.pdf",
            14,
            "Duplicate",
            "(3.6)",
            "depletion",
        );
        assert!(
            parse_transcriptions_all_periods(&format!("{text}{duplicate}"), "demo", &docs())
                .is_err()
        );
        let mut distinct_readers = vec![];
        for reader in ["reader_c", "reader_d"] {
            distinct_readers.push(entry(
                reader,
                "Deck.pdf",
                14,
                "Duplicate",
                "(3.6)",
                "depletion",
            ));
        }
        let parsed = parse_transcriptions_all_periods(
            &format!("{text}{}", distinct_readers.concat()),
            "demo",
            &docs(),
        )
        .unwrap();
        let agreement = agree_all_periods(&parsed);
        assert!(!agreement.is_consistent());
        assert_eq!(agreement.quantity_clashes.len(), 1);
        assert_eq!(agreement.quantity_clashes[0].2.len(), 2);
        assert_eq!(
            agreement.accepted.len(),
            7,
            "other periods survive the clash"
        );
        assert!(
            agreement
                .accepted
                .iter()
                .any(|a| a.locator.doc == "Deck.pdf"
                    && a.quantity == "depletion"
                    && a.period == "2029")
        );
        assert!(
            !agreement
                .accepted
                .iter()
                .any(|a| a.locator.doc == "Deck.pdf"
                    && a.quantity == "depletion"
                    && a.period == "2030")
        );
        let invalid = duplicate.replace("2030", "2028").replace(SHA_D, SHA_E);
        assert!(
            parse_transcriptions_all_periods(&format!("{text}{invalid}"), "demo", &docs()).is_err()
        );
    }

    #[test]
    fn test_period_selection_accepts_comparative_columns_without_changing_unscoped_admission() {
        let text = comparative_registry();
        assert!(parse_transcriptions(&text, "demo", &docs()).is_err());
        for period in ["2029", "2030"] {
            let selected = parse_transcriptions_for_period(&text, "demo", &docs(), period).unwrap();
            assert_eq!(selected.entries.len(), 8);
            let agreement = agree(&selected);
            assert!(agreement.is_consistent());
            assert!(agreement.single_reader.is_empty());
            assert_eq!(agreement.accepted.len(), 4);
            assert!(
                agreement
                    .accepted
                    .iter()
                    .all(|entry| entry.period == period)
            );
        }
        let absent = parse_transcriptions_for_period(&text, "demo", &docs(), "2031").unwrap();
        assert!(absent.entries.is_empty());
        assert!(parse_transcriptions_for_period(&text, "demo", &docs(), " ").is_err());
    }

    #[test]
    fn test_period_selection_retains_conflicting_reader_at_selected_locator() {
        let text = comparative_registry().replacen(
            "period = \"2030\"\nreader = \"reader_b\"",
            "period = \"2029\"\nreader = \"reader_b\"",
            1,
        );
        let selected = parse_transcriptions_for_period(&text, "demo", &docs(), "2030").unwrap();
        assert_eq!(selected.entries.len(), 8);
        let agreement = agree(&selected);
        assert!(!agreement.is_consistent());
        assert_eq!(agreement.disagreements.len(), 1);
        assert_eq!(agreement.disagreements[0].fields, ["period"]);
        assert_eq!(agreement.disagreements[0].readers, ["reader_a", "reader_b"]);
        assert_eq!(agreement.accepted.len(), 3);
    }

    #[test]
    fn test_period_selection_keeps_global_validation_and_selected_quantity_uniqueness() {
        let text = comparative_registry();
        let duplicate = entry(
            "reader_a",
            "Deck.pdf",
            14,
            "Depletion duplicate",
            "(3.6)",
            "depletion",
        );
        let error =
            parse_transcriptions_for_period(&format!("{text}{duplicate}"), "demo", &docs(), "2030")
                .unwrap_err();
        assert!(error.reason.contains("enters quantity \"depletion\" twice"));
        let off_period = duplicate.replace("2030", "2028");
        // Even an unselected period must contain valid, source-bound entries and unique reader locators.
        for bad in [
            off_period.replace("(3.6)", "n/a"),
            off_period.replace(SHA_D, SHA_E),
            off_period.replace("Deck.pdf", "Other.pdf"),
            off_period.replace("page = 14", "page = 16"),
            format!("{off_period}{off_period}"),
        ] {
            assert!(
                parse_transcriptions_for_period(&format!("{text}{bad}"), "demo", &docs(), "2030")
                    .is_err()
            );
        }
    }

    fn scoped(rows: &[String]) -> Agreement {
        agree(&parse_transcriptions(&registry(rows), "demo", &docs()).expect("valid readings"))
    }

    #[test]
    fn test_scoped_agreement_keeps_optional_pending_rows_outside_guidance() {
        let mut rows = vec![
            entry(
                "reader_a",
                "Deck.pdf",
                1,
                "Guidance",
                "100",
                "guidance_site_a_production",
            ),
            entry(
                "reader_b",
                "Deck.pdf",
                1,
                "Guidance",
                "100",
                "guidance_site_a_production",
            ),
        ];
        let original = scoped(&rows);
        rows.push(entry(
            "reader_a",
            "Deck.pdf",
            2,
            "Price",
            "2000",
            "price_site_a_gold",
        ));
        let result = scoped(&rows);
        assert!(result.is_complete_for_prefix("guidance_"));
        assert!(!result.is_complete_for_prefix("price_"));
        assert!(!result.is_complete_for_prefix(""));
        assert_eq!(result.single_reader.len(), 1);
        assert_eq!(result.accepted, original.accepted);
        assert_eq!(result.digest(), original.digest());
        assert_eq!(
            result.rejected_quantities[&result.single_reader[0].0],
            BTreeSet::from(["price_site_a_gold".to_string()])
        );
    }

    #[test]
    fn test_scoped_agreement_keeps_all_disagreeing_quantity_identities() {
        let rows = vec![
            entry(
                "reader_a",
                "Deck.pdf",
                1,
                "Same locator",
                "100",
                "guidance_site_a_production",
            ),
            entry(
                "reader_b",
                "Deck.pdf",
                1,
                "Same locator",
                "100",
                "price_site_a_gold",
            ),
            entry(
                "reader_c",
                "Deck.pdf",
                1,
                "Same locator",
                "100",
                "price_site_a_gold",
            ),
        ];
        let result = scoped(&rows);
        assert!(!result.is_consistent());
        assert!(!result.is_complete_for_prefix("guidance_"));
        assert!(!result.is_complete_for_prefix("price_"));
        assert!(result.accepted.is_empty());
        assert_eq!(
            result.rejected_quantities[&result.disagreements[0].locator],
            BTreeSet::from([
                "guidance_site_a_production".to_string(),
                "price_site_a_gold".to_string()
            ])
        );
        let mut reversed = rows;
        reversed.reverse();
        assert_eq!(
            scoped(&reversed).rejected_quantities,
            result.rejected_quantities
        );
    }

    #[test]
    fn test_scoped_agreement_allows_optional_conflicts_without_resolving_them() {
        let result = scoped(&[
            entry(
                "reader_a",
                "Deck.pdf",
                1,
                "Price",
                "2000",
                "price_site_a_gold",
            ),
            entry(
                "reader_b",
                "Deck.pdf",
                1,
                "Price",
                "2100",
                "price_site_a_gold",
            ),
        ]);
        assert!(!result.is_consistent());
        assert!(result.is_complete_for_prefix("guidance_"));
        assert!(!result.is_complete_for_prefix("price_"));
        assert_eq!(result.disagreements.len(), 1);
        assert!(result.accepted.is_empty());
    }

    #[test]
    fn test_scoped_agreement_retains_every_quantity_clash_locator() {
        let mut result = scoped(&[
            entry(
                "reader_a",
                "Deck.pdf",
                1,
                "Price A",
                "2000",
                "price_site_a_gold",
            ),
            entry(
                "reader_b",
                "Deck.pdf",
                1,
                "Price A",
                "2000",
                "price_site_a_gold",
            ),
            entry(
                "reader_c",
                "Deck.pdf",
                2,
                "Price B",
                "2100",
                "price_site_a_gold",
            ),
            entry(
                "reader_d",
                "Deck.pdf",
                2,
                "Price B",
                "2100",
                "price_site_a_gold",
            ),
        ]);
        assert_eq!(result.quantity_clashes.len(), 1);
        assert_eq!(result.rejected_quantities.len(), 2);
        assert!(result.accepted.is_empty());
        assert!(result.is_complete_for_prefix("guidance_"));
        assert!(!result.is_complete_for_prefix("price_"));
        let missing = result.quantity_clashes[0].2[0].clone();
        result.rejected_quantities.remove(&missing);
        assert!(!result.is_complete_for_prefix("guidance_"));
        result
            .rejected_quantities
            .insert(missing, BTreeSet::from(["other_quantity".into()]));
        assert!(!result.is_complete_for_prefix("guidance_"));
    }

    #[test]
    fn test_scoped_agreement_unknown_empty_and_orphan_metadata_fail_closed() {
        let result = scoped(&[entry(
            "reader_a",
            "Deck.pdf",
            1,
            "Price",
            "2000",
            "price_site_a_gold",
        )]);
        let at = result.single_reader[0].0.clone();
        assert!(result.is_complete_for_prefix("guidance_"));
        let mut unknown = result.clone();
        unknown.rejected_quantities.clear();
        assert!(!unknown.is_complete_for_prefix("guidance_"));
        let mut empty = result.clone();
        empty
            .rejected_quantities
            .insert(at.clone(), BTreeSet::new());
        assert!(!empty.is_complete_for_prefix("guidance_"));
        let mut invalid = result.clone();
        invalid
            .rejected_quantities
            .insert(at.clone(), BTreeSet::from([String::new()]));
        assert!(!invalid.is_complete_for_prefix("guidance_"));
        let mut orphan = Agreement::default();
        orphan
            .rejected_quantities
            .insert(at, BTreeSet::from(["price_site_a_gold".into()]));
        assert!(!orphan.is_complete_for_prefix("guidance_"));
        let mut empty_clash = Agreement::default();
        empty_clash
            .quantity_clashes
            .push(("Deck.pdf".into(), "price_site_a_gold".into(), vec![]));
        assert!(!empty_clash.is_complete_for_prefix("guidance_"));
    }

    #[test]
    fn test_reader_kind_v2_enforcement_and_no_agent_promotion() {
        let dlist = docs();
        let loc = |row: &str| Locator {
            doc: "Deck.pdf".into(),
            page: 1,
            table: "Reserves roll-forward".into(),
            row: row.into(),
            col: "2030".into(),
        };
        let row_with_kind = |reader: &str, kind: &str, row: &str, qty: &str| {
            format!(
                "{}reader_kind = \"{kind}\"\n",
                entry(reader, "Deck.pdf", 1, row, "12.5", qty)
            )
        };

        // v2 requires reader_kind on every entry.
        let missing_v2 = format!(
            "schema = \"fmine.transcriptions.v2\"\nissuer = \"syn\"\n{}",
            entry("analyst_a", "Deck.pdf", 1, "Opening", "12.5", "opening_moz")
        );
        let err = parse_transcriptions(&missing_v2, "syn", &dlist).unwrap_err();
        assert!(err.reason.contains("reader_kind"), "{err:?}");

        // Invalid reader_kind string or non-string is refused in both v1 and v2.
        for schema in [TRANSCRIPTIONS_SCHEMA, TRANSCRIPTIONS_SCHEMA_V2] {
            let bad_str = format!(
                "schema = \"{schema}\"\nissuer = \"syn\"\n{}",
                row_with_kind("bot_a", "llm", "Opening", "opening_moz")
            );
            let err = parse_transcriptions(&bad_str, "syn", &dlist).unwrap_err();
            assert!(err.reason.contains("must be \"human\" or \"agent\""), "{err:?}");

            let bad_int = format!(
                "schema = \"{schema}\"\nissuer = \"syn\"\n{}reader_kind = 1\n",
                entry("bot_a", "Deck.pdf", 1, "Opening", "12.5", "opening_moz")
            );
            let err = parse_transcriptions(&bad_int, "syn", &dlist).unwrap_err();
            assert!(err.reason.contains("must be a string"), "{err:?}");
        }

        // Same reader switching between agent and human within one registry is refused (INV-006).
        let flipped = format!(
            "schema = \"fmine.transcriptions.v2\"\nissuer = \"syn\"\n{}{}",
            row_with_kind("reader_x", "agent", "Opening", "opening_moz"),
            row_with_kind("reader_x", "human", "Closing", "closing_moz"),
        );
        let err = parse_transcriptions(&flipped, "syn", &dlist).unwrap_err();
        assert!(err.reason.contains("conflicting reader_kind"), "{err:?}");

        // Provenance classification never promotes agent-only or mixed rows to TwoOrMoreHumans.
        let v2_ok = format!(
            "schema = \"fmine.transcriptions.v2\"\nissuer = \"syn\"\n{}{}{}{}{}{}",
            row_with_kind("agent_1", "agent", "AgentRow", "q_agent"),
            row_with_kind("agent_2", "agent", "AgentRow", "q_agent"),
            row_with_kind("human_1", "human", "MixedRow", "q_mixed"),
            row_with_kind("agent_1", "agent", "MixedRow", "q_mixed"),
            row_with_kind("human_1", "human", "HumanRow", "q_human"),
            row_with_kind("human_2", "human", "HumanRow", "q_human"),
        );
        let reg = parse_transcriptions(&v2_ok, "syn", &dlist).expect("valid v2 registry");
        assert_eq!(reg.provenance_for_locator(&loc("AgentRow")), ReaderProvenance::AgentOnly);
        assert!(!reg.has_two_independent_humans(&loc("AgentRow")));
        assert_eq!(
            reg.provenance_for_locator(&loc("MixedRow")),
            ReaderProvenance::MixedOrSingleHuman
        );
        assert!(!reg.has_two_independent_humans(&loc("MixedRow")));
        assert_eq!(
            reg.provenance_for_locator(&loc("HumanRow")),
            ReaderProvenance::TwoOrMoreHumans
        );
        assert!(reg.has_two_independent_humans(&loc("HumanRow")));

        // Legacy v1 untagged rows stay UnclassifiedLegacy (never promoted to human).
        let v1_legacy = format!(
            "schema = \"fmine.transcriptions.v1\"\nissuer = \"syn\"\n{}{}",
            entry("r1", "Deck.pdf", 1, "LegacyRow", "10.0", "q_legacy"),
            entry("r2", "Deck.pdf", 1, "LegacyRow", "10.0", "q_legacy"),
        );
        let reg_v1 = parse_transcriptions(&v1_legacy, "syn", &dlist).expect("valid legacy v1");
        assert_eq!(
            reg_v1.provenance_for_locator(&loc("LegacyRow")),
            ReaderProvenance::UnclassifiedLegacy
        );
        assert!(!reg_v1.has_two_independent_humans(&loc("LegacyRow")));
    }
}
