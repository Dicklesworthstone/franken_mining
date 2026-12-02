#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_preg_rob_card_40_and_60_caps_carbon_type_and_validity_render() {
        let cap40 = PregRobCard::ngm_40_pct_cap("ngm_source_a_sage_feed").unwrap();
        let cap60 = PregRobCard::ngm_60_pct_cap("ngm_source_b_cil_blend").unwrap();

        // Validity table explicitly renders both 40% and 60% spike-test feed caps and carbon_type.
        let rendered = render_preg_rob_validity_table(&[cap40.clone(), cap60.clone()]);
        assert!(
            rendered.contains("< 40%"),
            "must render 40% cap: {rendered}"
        );
        assert!(
            rendered.contains("< 60%"),
            "must render 60% cap: {rendered}"
        );
        assert!(rendered.contains("raman_low_activity"));
        assert!(rendered.contains("E173, E175"));
        assert!(rendered.contains("< 120000 t/y"));

        // Inside 40% cap (35%): 0.90 - 35 * 0.003 = 0.795, headroom = 5%.
        let ok40 = evaluate_preg_rob_card(
            &cap40,
            &PregRobInput {
                unit: InputUnit::SpikeTestPercent,
                spike_test_pct: ExactQty::from_integer(35),
                carbon_type: Some(CarbonType::RamanLowActivity),
                annual_feed_tonnes: Some(ExactQty::from_integer(100_000)),
            },
        )
        .unwrap();
        assert_eq!(ok40.recovery_fraction, ExactQty::new(795, 1000).unwrap());
        assert_eq!(ok40.headroom_pct, ExactQty::from_integer(5));

        // Exact boundary 40% refuses with FMINE-REF-203 (strict `< 40%`).
        assert_eq!(
            evaluate_preg_rob_card(
                &cap40,
                &PregRobInput {
                    unit: InputUnit::SpikeTestPercent,
                    spike_test_pct: ExactQty::from_integer(40),
                    carbon_type: Some(CarbonType::RamanLowActivity),
                    annual_feed_tonnes: Some(ExactQty::from_integer(100_000)),
                },
            )
            .unwrap_err()
            .code,
            RefusalCode::OutsideAoa203.spec().code
        );

        // Inside 60% cap (55%) passes; exact boundary 60% refuses with FMINE-REF-203.
        let ok60 = evaluate_preg_rob_card(
            &cap60,
            &PregRobInput {
                unit: InputUnit::SpikeTestPercent,
                spike_test_pct: ExactQty::from_integer(55),
                carbon_type: Some(CarbonType::RamanLowActivity),
                annual_feed_tonnes: None,
            },
        )
        .unwrap();
        // 0.88 - 55 * 0.004 = 0.88 - 0.22 = 0.66.
        assert_eq!(ok60.recovery_fraction, ExactQty::new(66, 100).unwrap());
        assert_eq!(
            evaluate_preg_rob_card(
                &cap60,
                &PregRobInput {
                    unit: InputUnit::SpikeTestPercent,
                    spike_test_pct: ExactQty::from_integer(60),
                    carbon_type: Some(CarbonType::RamanLowActivity),
                    annual_feed_tonnes: None,
                },
            )
            .unwrap_err()
            .code,
            RefusalCode::OutsideAoa203.spec().code
        );

        // High-activity Raman carbon refuses on low-activity card (E175) with FMINE-REF-203.
        assert_eq!(
            evaluate_preg_rob_card(
                &cap40,
                &PregRobInput {
                    unit: InputUnit::SpikeTestPercent,
                    spike_test_pct: ExactQty::from_integer(20),
                    carbon_type: Some(CarbonType::RamanHighActivity),
                    annual_feed_tonnes: Some(ExactQty::from_integer(100_000)),
                },
            )
            .unwrap_err()
            .code,
            RefusalCode::OutsideAoa203.spec().code
        );

        // Fresh-eyes regression: omitting annual_feed_tonnes cannot bypass an active annual cap!
        assert_eq!(
            evaluate_preg_rob_card(
                &cap40,
                &PregRobInput {
                    unit: InputUnit::SpikeTestPercent,
                    spike_test_pct: ExactQty::from_integer(20),
                    carbon_type: Some(CarbonType::RamanLowActivity),
                    annual_feed_tonnes: None,
                },
            )
            .unwrap_err()
            .code,
            RefusalCode::OutsideAoa203.spec().code
        );

        // Fresh-eyes regression: Markdown table escapes pipes and newlines in untrusted labels.
        let mut tricky = cap60;
        tricky.source_name = "bad|source\ninjected".to_string();
        let md = render_preg_rob_validity_table(&[tricky]);
        assert!(md.contains("bad\\|source injected"));
        assert_eq!(md.lines().count(), 3);

        // Dry-mass percent unit substitution refused with FMINE-REF-107.
        assert_eq!(
            evaluate_preg_rob_card(
                &cap40,
                &PregRobInput {
                    unit: InputUnit::DryMassPercent,
                    spike_test_pct: ExactQty::from_integer(20),
                    carbon_type: Some(CarbonType::RamanLowActivity),
                    annual_feed_tonnes: Some(ExactQty::from_integer(100_000)),
                },
            )
            .unwrap_err()
            .code,
            RefusalCode::UndeclaredUnitBasisOrTz107.spec().code
        );
    }
}
