#[cfg(test)]
#[allow(clippy::expect_used)]
mod tests {
    use super::*;
    use fmine_registry::toml_subset::parse_subset;
    const PURCHASE: &str = include_str!("../../../../tests/capital/executive_purchase.toml");
    const LAND: &str = include_str!("../../../../tests/capital/executive_tenure.toml");
    const CLOSURE: &str = include_str!("../../../../tests/capital/executive_rehabilitation.toml");
    const GROUP: &str = include_str!("../../../../tests/capital/executive_group.toml");
    const GROUP_WINDOW: &str =
        include_str!("../../../../tests/capital/executive_group_window.toml");
    const ESTIMATES: &str = include_str!("../../../../tests/capital/executive_estimates.toml");
    const HEDGE: &str = include_str!("../../../../tests/capital/executive_hedge.toml");
    fn evaluate(text: &str) -> Result<Envelope> {
        let doc = parse_subset(text).expect("control uses valid TOML");
        let source = SourceAnchor::new(
            "synthetic.toml",
            fmine_core::hash::sha256(text.as_bytes()).0,
            "worksheet",
        );
        worksheet(&doc, text, &source, std::path::Path::new("."), false)
    }
    fn report(s: &str) -> String {
        evaluate(s)
            .expect("admitted")
            .rendered_markdown
            .expect("markdown")
    }

    #[test]
    fn shipment_deadline_moves_only_with_usable_cash_and_the_actual_collection_cutoff() {
        let data = |s: &str| evaluate(s).expect("valid cash window").payload_json;
        let early = HEDGE.replace("after_calls", "before_calls");
        assert!(data(&early).contains("\"latest_collection_date\":\"2030-03-06\""));
        let at_limit = HEDGE.replace(
            "committed_undrawn_usd = \"3000000\"",
            "committed_undrawn_usd = \"7000000\"",
        );
        assert!(
            data(&at_limit)
                .contains("\"latest_collection_status\":\"receipt_not_needed_within_window\"")
        );
        assert!(
            data(&at_limit.replace("7000000", "6999999")).contains("\"additional_line_usd\":\"1\"")
        );
        assert!(
            data(&HEDGE.replace("11000000", "0"))
                .contains("\"latest_collection_status\":\"no_feasible_date_in_window\"")
        );
        let outside = HEDGE.replace(
            "delayed_collection = \"2030-03-08\"",
            "delayed_collection = \"2030-03-19\"",
        );
        assert!(data(&outside).contains("\"closing_cash_before_financing_usd\":\"4000000\""));
        let expires = at_limit.replace("2030-03-31", "2030-03-06");
        assert!(data(&expires).contains("\"first_shortfall\":{\"date\":\"2030-03-07\",\"phase\":\"open\",\"additional_usd\":\"4000000\"}"));
        let opening = HEDGE.replace("12000000", "4000000");
        assert!(
            data(&opening)
                .contains("\"first_shortfall\":{\"date\":\"2030-03-04\",\"phase\":\"opening\"")
        );
        assert!(
            data(&opening).contains("\"latest_collection_status\":\"no_feasible_date_in_window\"")
        );
    }

    #[test]
    fn hedge_cash_windows_refuse_missing_days_unavailable_sources_and_mixed_entities() {
        for invalid in [
            HEDGE.replace("date = \"2030-03-06\"", "date = \"2030-03-05\""),
            HEDGE.replace("through = \"2030-03-08\"", "through = \"2030-03-09\""),
            HEDGE.replacen("entity = \"Parent\"", "entity = \"JV\"", 1),
            HEDGE.replace("known_on = \"2030-03-04\"", "known_on = \"2030-03-09\""),
            HEDGE.replace("after_calls", "unknown"),
            HEDGE.replace(
                "line_through = \"2030-03-31\"",
                "line_through = \"2030-02-28\"",
            ),
            HEDGE.replace(
                "delayed_collection = \"2030-03-08\"",
                "delayed_collection = \"2030-03-04\"",
            ),
            HEDGE.replace(
                "broker_call_usd = \"5000000\"",
                "broker_call_usd = \"-5000000\"",
            ),
        ] {
            assert!(evaluate(&invalid).is_err());
        }
    }

    #[test]
    fn advancing_part_of_the_delayed_invoice_is_sufficient_and_a_dollar_less_fails() {
        let split = |early: u32| {
            let text = HEDGE
                .replace("11000000", &(11_000_000 - early).to_string())
                .replacen(
                    "other_receipt_usd = \"0\"",
                    &format!("other_receipt_usd = \"{early}\""),
                    1,
                );
            let json = evaluate(&text).expect("valid split").payload_json;
            let parsed = fmine_io::omf::json::parse(json.as_bytes()).expect("JSON");
            parsed
                .get("liquidity")
                .expect("summary")
                .get("delayed")
                .expect("late case")
                .clone()
        };
        let covered = split(4_000_000);
        let short = split(3_999_999);
        for case in [&covered, &short] {
            assert_eq!(
                case.get("closing_cash_before_financing_usd")
                    .and_then(|v| v.as_str()),
                Some("15000000")
            );
        }
        assert_eq!(
            covered.get("additional_line_usd").and_then(|v| v.as_str()),
            Some("0")
        );
        assert_eq!(
            short.get("additional_line_usd").and_then(|v| v.as_str()),
            Some("1")
        );
        let large_line = HEDGE.replace(
            "committed_undrawn_usd = \"3000000\"",
            "committed_undrawn_usd = \"7000000\"",
        );
        assert!(
            evaluate(&large_line)
                .expect("covered")
                .payload_json
                .contains("\"status\":\"not_needed\",\"amount_usd\":\"0\"")
        );
        assert!(
            evaluate(&HEDGE.replace("11000000", "3999999"))
                .expect("undersized invoice")
                .payload_json
                .contains("\"status\":\"insufficient_even_in_full\"")
        );
    }

    #[test]
    fn purchase_requires_firm_terms_available_by_the_meeting() {
        let expired = PURCHASE.replace(
            "valid_through = \"2030-03-22\"",
            "valid_through = \"2030-03-20\"",
        );
        let shown = report(&expired);
        assert!(shown.contains("Hold unavailable") && shown.contains("Lapse / proceed unpriced"));
        assert!(!shown.contains("| Hold / proceed") && !shown.contains("probability 1/20"));
        let future = PURCHASE.replace("known_on = \"2030-03-07\"", "known_on = \"2030-03-10\"");
        assert!(evaluate(&future).is_err());
        let other = PURCHASE.replacen("entity = \"Parent\"", "entity = \"Ring-fenced JV\"", 1);
        assert!(evaluate(&other).is_err());
        for key in [
            "credit_on_purchase_usd = \"300000\"",
            "credit_on_purchase_usd = \"-1\"",
            "credit_on_purchase_usd = \"0.5\"",
        ] {
            assert!(evaluate(&PURCHASE.replace("credit_on_purchase_usd = \"0\"", key)).is_err());
        }
    }

    #[test]
    fn guaranteed_slot_through_review_can_avoid_both_deposit_and_hold_fee() {
        let expiry = r#"expires = "2030-03-22""#;
        let price_only = PURCHASE.replace(r#"expires = "2030-03-08""#, expiry);
        let firm = price_only.replace(
            expiry,
            &format!("{expiry}\npreserves_slot_through_expiry = \"yes\""),
        );
        let md = report(&firm);
        assert!(md.contains("Defer order (0 USD)"));
        assert!(md.contains(
            "Smallest total loss if cancelled among the same eligible choices: Defer order (0 USD)."
        ));
        assert!(md.contains("| Defer order / proceed | 0 | 20000000 | 20000000 | 0 | 0 | 1500000 | 7000000 | 500000 |"));
        assert!(md.contains("| Defer order / cancel | 0 | 0 | 0 | not applicable | not applicable | 1500000 | 27000000 | 20500000 |"));
        assert!(md.contains("| Lapse / proceed | 0 | 21500000 | 21500000 | 18 |"));

        for unguaranteed in [
            price_only,
            firm.replace("expiry = \"yes\"", "expiry = \"no\""),
            firm.replace(expiry, r#"expires = "2030-03-21""#),
        ] {
            let md = report(&unguaranteed);
            assert!(!md.contains("| Defer order /"));
            assert!(md.contains("Hold (250000 USD)"));
        }
        assert!(evaluate(&firm.replace("expiry = \"yes\"", "expiry = \"maybe\"")).is_err());

        let exactly_funded = firm.replace("45000000", "44500000");
        assert!(report(&exactly_funded).contains("Defer order (0 USD)"));
        let short = report(&exactly_funded.replace("44500000", "44499999"));
        assert!(short.contains("No fully priced on-time alternative"));
        assert!(short.contains(
            "Defer order / proceed displaces North Ridge substation at review by 1 USD."
        ));
        let below_opening_floor = report(&firm.replace("19500000", "17999999"));
        assert!(below_opening_floor.contains("No fully priced on-time alternative"));
    }

    #[test]
    fn purchase_accepts_absent_hold_and_only_charges_elapsed_critical_days() {
        let (start, rest) = PURCHASE.split_once("[[hold]]").expect("hold");
        let (_, next) = rest.split_once("[[wait]]").expect("wait");
        let shown = report(&format!("{start}[[wait]]{next}"));
        assert!(
            shown.contains("no documented supplier option") && !shown.contains("| Hold / proceed")
        );
        let credited = report(&PURCHASE.replace(
            "credit_on_purchase_usd = \"0\"",
            "credit_on_purchase_usd = \"250000\"",
        ));
        assert!(credited.contains("Holding costs no more in either outcome"));
        let refunded = report(&PURCHASE.replace(
            "total_cancel_usd = \"5000000\"",
            "total_cancel_usd = \"1000000\"",
        ));
        assert!(refunded.contains("| Order / cancel | 3000000 | -2000000 | 1000000 |"));
        let floored = report(&PURCHASE.replace("float_days = \"12\"", "float_days = \"40\""));
        assert!(floored.contains("| Lapse / proceed | 0 | 21500000 | 21500000 | 0 | 0 |"));
        assert!(evaluate(&PURCHASE.replace("2030-11-15", "2030-02-30")).is_err());
    }

    #[test]
    fn procurement_limits_match_the_forward_decision_at_and_across_each_boundary() {
        let at_review_cap = PURCHASE.replace("fee_usd = \"250000\"", "fee_usd = \"500000\"");
        assert!(report(&at_review_cap).contains("Hold (500000 USD)"));
        assert!(
            report(&at_review_cap.replace("fee_usd = \"500000\"", "fee_usd = \"500001\""))
                .contains("No fully priced on-time alternative")
        );

        let at_upfront_cap = at_review_cap.replace("19500000", "18500000");
        assert!(report(&at_upfront_cap).contains("Hold (500000 USD)"));
        assert!(
            report(&at_upfront_cap.replace("18500000", "18499999"))
                .contains("Maximum affordable hold fee: 499999 USD")
        );
        assert!(
            report(&at_upfront_cap.replace("18500000", "18499999"))
                .contains("No fully priced on-time alternative")
        );

        let wait = PURCHASE
            .replace("21500000", "20500000")
            .replace("2030-12-15", "2030-11-27");
        assert!(report(&wait).contains("Lapse (0 USD)"));
        for (change, needed) in [
            (
                wait.replace("20500000", "20500001"),
                "reduce the price by at least 1 USD.",
            ),
            (
                wait.replace("2030-11-27", "2030-11-28"),
                "bring delivery forward by at least 1 day.",
            ),
        ] {
            let md = report(&change);
            assert!(
                md.contains("Hold (250000 USD)") && md.contains(needed),
                "{md}"
            );
        }
    }

    #[test]
    fn separately_quoted_hold_price_controls_the_review_payment_and_funding_limit() {
        let at_limit = PURCHASE.replace(
            "credit_on_purchase_usd = \"0\"",
            "credit_on_purchase_usd = \"0\"\nexercise_price_usd = \"20250000\"",
        );
        let admitted = evaluate(&at_limit).expect("firm slot and exercise quote");
        assert!(
            admitted.payload_json.contains(
                "\"max_hold_fee_usd\":\"250000\",\"fixed_exercise_price_usd\":\"20250000\""
            )
        );
        let shown = admitted.rendered_markdown.expect("committee comparison");
        assert!(shown.contains("Hold (250000 USD)"));
        assert!(shown.contains(
            "| Hold / proceed | 250000 | 20250000 | 20500000 | 0 | 0 | 1250000 | 6500000 | 0 |"
        ));
        assert!(shown.contains("probability 2/21"));

        let above_limit = at_limit.replace("20250000", "20250001");
        let shown = report(&above_limit);
        assert!(shown.contains("No fully priced on-time alternative"));
        assert!(shown.contains("Maximum affordable hold fee: 249999 USD"));
        assert!(
            shown.contains("Hold / proceed displaces North Ridge substation at review by 1 USD.")
        );

        let expired =
            above_limit.replace("accept_by = \"2030-03-08\"", "accept_by = \"2030-03-07\"");
        let evaluated = evaluate(&expired).expect("expired terms remain visible");
        assert!(
            !evaluated
                .payload_json
                .contains("\"fixed_exercise_price_usd\"")
        );
        assert!(evaluated.payload_json.contains("Hold unavailable"));
        assert!(!evaluated.payload_json.contains("\"hold-slot\""));
    }

    #[test]
    fn cheaper_exercise_terms_can_reverse_the_break_even_or_dominate() {
        let discounted = PURCHASE.replace(
            "credit_on_purchase_usd = \"0\"",
            "credit_on_purchase_usd = \"0\"\nexercise_price_usd = \"19000000\"",
        );
        assert!(report(&discounted).contains("Holding costs no more in either outcome"));
        let full_refund =
            discounted.replace("total_cancel_usd = \"5000000\"", "total_cancel_usd = \"0\"");
        assert!(
            report(&full_refund).contains("probability 3/4; holding costs no more at or below")
        );

        let admissible_credit = discounted.replace(
            "credit_on_purchase_usd = \"0\"",
            "credit_on_purchase_usd = \"1\"",
        );
        assert!(evaluate(&admissible_credit).is_ok());
        assert!(evaluate(&admissible_credit.replace("19000000", "0")).is_err());
        for malformed in ["-1", "20250000.5", "9223372036854775808"] {
            assert!(evaluate(&discounted.replace("19000000", malformed)).is_err());
        }
    }

    #[test]
    fn procurement_limits_distinguish_impossible_free_and_unquoted_terms() {
        let payload = |s: &str| evaluate(s).expect("valid comparison").payload_json;
        let no_money = PURCHASE.replace("45000000", "24499999");
        assert!(payload(&no_money).contains("\"max_replacement_price_usd\":null"));
        assert!(
            payload(&no_money)
                .contains("\"fixed_exercise_credit_usd\":\"0\",\"max_hold_fee_usd\":null")
        );
        assert!(
            payload(&PURCHASE.replace("19500000", "17999999"))
                .contains("\"max_replacement_price_usd\":null")
        );
        assert!(
            payload(&PURCHASE.replace("45000000", "24500000"))
                .contains("\"max_replacement_price_usd\":\"0\"")
        );
        let credit_too_large = PURCHASE.replace("19500000", "18100000").replace(
            "credit_on_purchase_usd = \"0\"",
            "credit_on_purchase_usd = \"200000\"",
        );
        assert!(
            payload(&credit_too_large)
                .contains("\"fixed_exercise_credit_usd\":\"200000\",\"max_hold_fee_usd\":null")
        );
        let expired = PURCHASE.replace("accept_by = \"2030-03-08\"", "accept_by = \"2030-03-07\"");
        assert!(
            payload(&expired)
                .contains("\"fixed_exercise_credit_usd\":null,\"max_hold_fee_usd\":null")
        );
        let huge = PURCHASE.replace(
            "float_days = \"12\"",
            "float_days = \"9223372036854775807\"",
        );
        assert!(payload(&huge).contains("\"latest_on_time_delivery\":null"));
        let leap = PURCHASE.replace("2030-11-15", "2032-02-17");
        assert!(payload(&leap).contains("\"latest_on_time_delivery\":\"2032-02-29\""));
    }

    #[test]
    fn release_timing_and_eligibility_control_collateral_comparison() {
        let late = report(&CLOSURE.replace("2030-10-31", "2031-01-01"));
        assert!(late.contains("2031-01-01 | -900000 | 0 | 0"));
        let unknown = report(&CLOSURE.replace("2030-10-31", "pending"));
        assert!(unknown.contains("pending | unresolved") && !unknown.contains("(1510000 USD)"));
        let closed = report(&CLOSURE.replacen("eligible = \"yes\"", "eligible = \"no\"", 1));
        assert!(closed.contains("North waste-rock cover | ineligible"));
    }

    #[test]
    fn closure_ranks_fundable_packages_by_cash_without_spending_credit_or_surety() {
        let screened = CLOSURE.replace(
            r#"through = "2030-12-31""#,
            "through = \"2030-12-31\"\ncash_headroom_usd = \"750000\"",
        );
        let md = report(&screened);
        assert!(md.contains("North waste-rock cover | eligible | 900000 | 2030-10-31 | 1510000 | 0 | 0 | 900000 | short by 150000 USD"));
        assert!(md.contains("East stockpile rehabilitation | eligible | 600000 | 2030-11-30 | -575000 | 4200000 | 1000000 | 600000 | funded"));
        assert!(md.contains(
            "among funded packages through 2030-12-31: East stockpile rehabilitation (-575000 USD)"
        ));
        let at_east_floor = report(&screened.replace("750000", "600000"));
        assert!(at_east_floor.contains("East stockpile rehabilitation (-575000 USD)"));
        let short = report(&screened.replace("750000", "599999"));
        assert!(short.contains("| 4200000 | 1000000 | 600000 | short by 1 USD"));
        assert!(short.contains("No eligible package with resolved cash timing fits"));
    }

    #[test]
    fn closure_reserves_separately_dated_cash_reposts_before_release() {
        let screened = CLOSURE
            .replace(
                r#"through = "2030-12-31""#,
                "through = \"2030-12-31\"\ncash_headroom_usd = \"1300000\"",
            )
            .replace(
                r#"reposted_cash_usd = "400000""#,
                "reposted_cash_usd = \"400000\"\ncash_repost_date = \"2030-07-01\"",
            );
        let covered = report(&screened);
        assert!(covered.contains("| 1510000 | 0 | 0 | 1300000 | funded"));
        assert!(covered.contains("North waste-rock cover (1510000 USD)"));
        let short = report(&screened.replace(
            "cash_headroom_usd = \"1300000\"",
            "cash_headroom_usd = \"1299999\"",
        ));
        assert!(short.contains("| 1510000 | 0 | 0 | 1300000 | short by 1 USD"));
        assert!(short.contains("East stockpile rehabilitation (-575000 USD)"));
        let same_day = report(&screened.replace("2030-07-01", "2030-10-31"));
        assert!(same_day.contains("| 1510000 | 0 | 0 | 1300000 | funded"));
        let later_post = report(&screened.replace("2030-07-01", "2031-01-01"));
        assert!(later_post.contains("| 1910000 | 0 | 0 | 900000 | funded"));
        let late_release = report(&screened.replace("2030-10-31", "2031-01-01"));
        assert!(late_release.contains("| -1300000 | 0 | 0 | 1300000 | funded"));
        let pending = report(&screened.replace("2030-10-31", "pending"));
        assert!(pending.contains(
            "| pending | unresolved | unresolved | unresolved | 1300000 | pending release"
        ));
        assert!(pending.contains("East stockpile rehabilitation (-575000 USD)"));
        let ineligible = report(&screened.replacen("eligible = \"yes\"", "eligible = \"no\"", 1));
        assert!(
            ineligible.contains("| unresolved | unresolved | unresolved | unresolved | ineligible")
        );
        for invalid in [
            screened.replace("2030-07-01", "2030-03-07"),
            screened.replace("2030-07-01", "2030-06-31"),
            screened.replace("\ncash_headroom_usd = \"1300000\"", ""),
        ] {
            assert!(evaluate(&invalid).is_err());
        }
    }

    #[test]
    fn tenure_options_require_available_rights_and_admissible_detection() {
        let only = LAND
            .replace("available = \"yes\"", "available = \"no\"")
            .replacen("available = \"no\"", "available = \"yes\"", 1);
        assert!(report(&only).contains("across declared ranges: renew"));
        assert!(
            report(&LAND.replace("cover_metres = \"60\"", "cover_metres = \"0\""))
                .contains("Sensitive negative")
        );
        assert!(
            report(&LAND.replace("2030-03-15", "2030-03-07")).contains("farm\\_out | unavailable")
        );
        assert!(evaluate(&LAND.replace("retained_pct = \"0\"", "retained_pct = \"1\"")).is_err());
        assert!(
            evaluate(&LAND.replace(
                "baseline_detection_pct = \"80\"",
                "baseline_detection_pct = \"101\""
            ))
            .is_err()
        );
    }

    #[test]
    fn group_excludes_expired_interventions_and_rejects_incompatible_scopes() {
        assert!(
            report(&GROUP.replace("2030-10-04", "2030-09-28")).contains("group shortfall of 700")
        );
        for changed in [
            GROUP.replacen("commodity = \"copper\"", "commodity = \"nickel\"", 1),
            GROUP.replace("interest_bp = \"6000\"", "interest_bp = \"12000\""),
            GROUP.replace("100_percent_project", "attributable"),
            GROUP.replace("id = \"Mesa\"", "id = \"Valley\""),
            GROUP.replacen("target = \"13000\"", "target = \"13001\"", 1),
        ] {
            assert!(evaluate(&changed).is_err());
        }
    }

    fn group_with_shared_limit(limit: &str) -> String {
        GROUP
            .replace(
                "Separate processing and haul routes; simultaneous limits affirmed in Q4C",
                "One remaining shared copper capacity allowance above current site plans",
            )
            .replace(
                r#"target = "13000""#,
                &format!("target = \"13000\"\nshared_incremental_project_capacity = \"{limit}\""),
            )
    }

    #[test]
    fn shared_group_capacity_limits_physical_output_before_ownership() {
        let scarce = report(&group_with_shared_limit("900"));
        assert!(scarce.contains("current plan 12000"));
        assert!(scarce.contains("maximum additional output before deadlines 900."));
        assert!(scarce.contains("group shortfall of 100."));

        let fractional = report(&group_with_shared_limit("1101"));
        // Mesa takes 1,000 units. Valley's remaining 101 units on a 60% share yield 60.6.
        assert!(fractional.contains("maximum additional output before deadlines 5303/5."));
        assert!(fractional.contains("Site maximum attributable before shared limit"));
        assert!(fractional.contains("Valley | 6000 | 6000 | 4800 | 5100"));

        let equal = report(&group_with_shared_limit("1000"));
        assert!(equal.contains("allow enough aggregate output"));
        assert!(equal.contains("Mesa is required. Without its uplift, the attributable maximum is 12300 and the group is short by 700. Decision deadline 2030-10-04."));
        assert!(!equal.contains("Valley is required"));
        assert!(report(&group_with_shared_limit("999")).contains("group shortfall of 1."));
        assert!(report(&group_with_shared_limit("0")).contains("group shortfall of 1000."));
    }

    #[test]
    fn shared_group_capacity_reassigns_headroom_when_an_intervention_is_unavailable() {
        let shared =
            group_with_shared_limit("1100").replace(r#"maximum = "8200""#, r#"maximum = "8100""#);
        let both_needed = report(&shared);
        assert!(both_needed.contains("maximum additional output before deadlines 1020."));
        assert!(both_needed.contains("Valley is required. Without its uplift, the attributable maximum is 12900 and the group is short by 100."));
        assert!(both_needed.contains("Mesa is required. Without its uplift, the attributable maximum is 12300 and the group is short by 700."));
        let at_deadline = report(&shared.replace("2030-10-04", "2030-09-30"));
        assert!(at_deadline.contains("maximum additional output before deadlines 1020."));
        let expired = report(&shared.replace("2030-10-04", "2030-09-29"));
        assert!(expired.contains("maximum additional output before deadlines 300."));
        assert!(expired.contains("group shortfall of 700."));
        for limit in ["-1", "900.5", "9223372036854775808"] {
            assert!(evaluate(&group_with_shared_limit(limit)).is_err());
        }
    }

    #[test]
    fn shared_target_plan_distinguishes_allowance_local_ceilings_and_covered_baseline() {
        let exact = report(&group_with_shared_limit("1000"));
        assert!(exact.contains("Minimum shared capacity to reach the target is 1000"));
        assert!(exact.contains("Mesa needs 1000 project units"));
        assert!(!exact.contains("Valley needs") && !exact.contains("submitted allowance needs"));

        let revised = |limit| {
            group_with_shared_limit(limit).replace("maximum = \"8200\"", "maximum = \"8100\"")
        };
        let below = report(&revised("1066"));
        assert!(
            below.contains("needs 2/3 more") && below.contains("allowance that covers it is 1067")
        );
        let above = report(&revised("1067"));
        assert!(above.contains("Minimum shared capacity to reach the target is 3200/3"));
        assert!(!above.contains("submitted allowance needs"));

        let expired = report(&group_with_shared_limit("5000").replace("2030-10-04", "2030-09-29"));
        assert!(expired.contains("dated site ceilings leave 700"));
        assert!(!expired.contains("in this allocation"));

        let covered =
            report(&group_with_shared_limit("0").replace("plan = \"7200\"", "plan = \"8200\""));
        assert!(covered.contains("No additional shared capacity or intervention is required"));
        assert!(!covered.contains("in this allocation"));
    }

    #[test]
    fn equal_interest_prefers_the_later_action_deadline_then_site_id() {
        let tied = group_with_shared_limit("400")
            .replace("interest_bp = \"6000\"", "interest_bp = \"10000\"")
            .replace("target = \"10000\"", "target = \"8600\"")
            .replace("target = \"13000\"", "target = \"15600\"");
        let later = report(&tied);
        assert!(later.contains("Valley needs 400 project units"));
        assert!(later.contains("due by 2030-10-15"));
        assert!(!later.contains("Mesa needs") && !later.contains("Valley is required"));
        let same_date = report(&tied.replace("2030-10-04", "2030-10-15"));
        assert!(same_date.contains("Mesa needs 400 project units"));
        assert!(!same_date.contains("Valley needs"));
    }

    #[test]
    fn shared_wait_window_respects_the_allowance_and_the_inclusive_deadline() {
        let evaluate_window = |worksheet: &str| {
            let envelope = evaluate(worksheet).expect("recovery worksheet");
            fmine_io::omf::json::parse(envelope.payload_json.as_bytes())
                .expect("payload")
                .get("shared_capacity_plan")
                .and_then(|plan| plan.get("wait_window"))
                .expect("wait window field")
                .clone()
        };
        let tight = GROUP_WINDOW.replace("1667", "1666");
        let window = evaluate_window(&tight);
        let field = |key| window.get(key).and_then(fmine_io::omf::json::Json::as_str);
        assert_eq!(field("act_by"), Some("2030-10-04"));
        assert_eq!(field("minimum_project_capacity"), Some("1000"));
        assert_eq!(field("shortfall_after_attributable"), Some("2/5"));

        let same_day = GROUP_WINDOW.replacen("2030-09-30", "2030-10-15", 1);
        assert_eq!(
            evaluate_window(&same_day)
                .get("act_by")
                .and_then(fmine_io::omf::json::Json::as_str),
            Some("2030-10-15")
        );
        let too_late = same_day.replacen("2030-10-15", "2030-10-16", 1);
        let covered = GROUP_WINDOW.replace("plan = \"7200\"", "plan = \"8200\"");
        for worksheet in [too_late, covered, GROUP_WINDOW.replace("1667", "999")] {
            assert_eq!(evaluate_window(&worksheet), fmine_io::omf::json::Json::Null);
        }

        let interchangeable = GROUP_WINDOW.replace("2030-10-04", "2030-10-15");
        let window = evaluate_window(&interchangeable);
        assert_eq!(
            window
                .get("shortfall_after_attributable")
                .and_then(fmine_io::omf::json::Json::as_str),
            Some("1000")
        );
        let paper = report(&interchangeable);
        assert!(!paper.contains("Mesa is required") && !paper.contains("Valley is required"));
    }

    #[test]
    fn shared_wait_window_matches_enumerated_allocations_at_each_deadline() {
        // Quarter project units exactly cover the grid on which the chosen
        // ownership fractions can meet each whole-unit attributable target.
        let dates = ["2030-10-04", "2030-10-10", "2030-10-15"];
        for deadlines in [[0, 2, 1], [1, 1, 2], [0, 0, 0]] {
            let sites = [("a", 10000, 2), ("b", 5000, 2), ("c", 2500, 1)]
                .into_iter()
                .zip(deadlines)
                .map(|((id, interest_bp, project_units), index)| SiteUplift {
                    id,
                    project_units,
                    interest_bp,
                    act_by: dates[index],
                })
                .collect::<Vec<_>>();
            for target in 1..=4 {
                for allowance in 0..=6 {
                    let required = target * 10000;
                    let mut oracle = None;
                    for a in 0..=8 {
                        for b in 0..=8 {
                            for c in 0..=4 {
                                let draw = a + b + c;
                                if draw > allowance * 4
                                    || 10000 * a + 5000 * b + 2500 * c < required * 4
                                {
                                    continue;
                                }
                                let date = [a, b, c]
                                    .into_iter()
                                    .zip(deadlines)
                                    .filter_map(|(units, index)| {
                                        (units > 0).then_some(dates[index])
                                    })
                                    .min()
                                    .expect("positive output uses at least one site");
                                oracle = oracle.max(Some((date, Reverse(draw))));
                            }
                        }
                    }
                    match (oracle, latest_shared_plan(&sites, required, allowance)) {
                        (Some((date, Reverse(draw))), Some((latest, plan))) => {
                            let (num, den) = plan.project_units;
                            assert_eq!(latest, date);
                            assert_eq!(num * 4, draw * den);
                        }
                        (None, None) => {}
                        _ => panic!(
                            "unexpected decision window for {deadlines:?}, {target}, {allowance}"
                        ),
                    }
                }
            }
        }
    }

    #[test]
    fn fixed_recovery_review_uses_inclusive_dates_and_requires_a_valid_scope() {
        use fmine_io::omf::json::{Json, parse};

        let group = |date: &str, limit: &str| {
            GROUP_WINDOW.replace(
                "shared_incremental_project_capacity = \"1667\"",
                &format!(
                    "shared_incremental_project_capacity = \"{limit}\"\nreview_date = \"{date}\""
                ),
            )
        };
        let result = |text: &str| {
            let payload = evaluate(text)
                .expect("valid date and allowance")
                .payload_json;
            parse(payload.as_bytes())
                .expect("JSON payload")
                .get("shared_capacity_plan")
                .expect("shared plan")
                .get("review_check")
                .expect("review check")
                .clone()
        };
        for (date, min, status) in [
            ("2030-09-30", Some("1000"), "within_allowance"),
            ("2030-10-04", Some("1000"), "within_allowance"),
            ("2030-10-05", Some("5000/3"), "within_allowance"),
            ("2030-10-15", Some("5000/3"), "within_allowance"),
            ("2030-10-16", None, "site_ceilings_insufficient"),
            ("2030-12-31", None, "site_ceilings_insufficient"),
        ] {
            let review = result(&group(date, "1667"));
            let field = |key| review.get(key).and_then(Json::as_str);
            assert_eq!(field("minimum_project_capacity"), min);
            assert_eq!(field("status"), Some(status));
            assert_eq!(
                field("local_ceiling_gap_attributable"),
                Some(if min.is_some() { "0" } else { "1000" })
            );
        }
        let smaller =
            group("2030-10-15", "400").replace("maximum = \"9700\"", "maximum = \"8500\"");
        let review = result(&smaller);
        assert_eq!(
            review
                .get("local_ceiling_gap_attributable")
                .and_then(Json::as_str),
            Some("700")
        );
        assert_eq!(
            review
                .get("gap_at_submitted_capacity_attributable")
                .and_then(Json::as_str),
            Some("760")
        );
        let baseline = group("2030-10-16", "0").replace("plan = \"7200\"", "plan = \"8200\"");
        assert_eq!(
            result(&baseline).get("status").and_then(Json::as_str),
            Some("baseline_covers_target")
        );
        for date in ["2030-09-29", "2031-01-01", "2030-09-31"] {
            assert!(evaluate(&group(date, "1667")).is_err());
        }
        let missing_allowance = group("2030-10-04", "1667")
            .replace("shared_incremental_project_capacity = \"1667\"\n", "");
        assert!(evaluate(&missing_allowance).is_err());
        let later_source = group("2030-10-10", "1667")
            .replace("known_on = \"2030-09-30\"", "known_on = \"2030-10-05\"");
        assert!(evaluate(&later_source).is_err());
    }

    #[test]
    fn minimum_target_allocation_matches_exhaustive_quarter_unit_controls() {
        // For whole attributable targets and these three ownership fractions, every
        // saturated allocation and its final partial increment lie on this quarter-unit grid.
        for high in 0..=2 {
            for middle in 0..=2 {
                for low in 0..=2 {
                    let sites = [("a", 10000, high), ("b", 5000, middle), ("c", 2500, low)].map(
                        |(id, interest_bp, project_units)| SiteUplift {
                            id,
                            act_by: "2030-10-01",
                            interest_bp,
                            project_units,
                        },
                    );
                    for target in 0..=5 {
                        let required = target * 10000;
                        let mut oracle = None;
                        for a in 0..=high * 4 {
                            for b in 0..=middle * 4 {
                                for c in 0..=low * 4 {
                                    if 10000 * a + 5000 * b + 2500 * c >= required * 4 {
                                        let total = a + b + c;
                                        oracle = Some(
                                            oracle.map_or(total, |best: i128| best.min(total)),
                                        );
                                    }
                                }
                            }
                        }
                        match (oracle, minimum_target_allocation(&sites, required)) {
                            (Some(total), Ok(plan)) => {
                                let (num, den) = plan.project_units;
                                assert_eq!(num * 4, total * den);
                                assert_eq!(
                                    plan.sites.iter().map(|(_, value)| value).sum::<i128>(),
                                    required
                                );
                                assert!(plan.sites.iter().all(|(site, value)| 0 < *value
                                    && *value <= site.project_units * site.interest_bp));
                            }
                            (None, Err(gap)) => assert_eq!(
                                gap,
                                required - 10000 * high - 5000 * middle - 2500 * low
                            ),
                            _ => panic!(
                                "wrong feasibility for limits {high}/{middle}/{low} and target {target}"
                            ),
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn estimate_replay_refuses_retrospectively_selected_cohorts_and_keeps_nulls() {
        assert!(evaluate(&ESTIMATES.replace("2025-01-03", "2028-07-02")).is_err());
        assert!(
            evaluate(&ESTIMATES.replace(
                "holdout = \"South circuit\"",
                "holdout = \"Western transformer\""
            ))
            .is_err()
        );
        assert!(
            evaluate(&ESTIMATES.replace(
                "comparable_actual_usd = \"unknown\"",
                "comparable_actual_usd = \"0\""
            ))
            .is_err()
        );
        assert!(
            report(&ESTIMATES.replace("2027-07-31", "2028-07-01"))
                .contains("Comparable adjustment unavailable")
        );
    }
}
