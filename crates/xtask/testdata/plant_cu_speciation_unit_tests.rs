#[cfg(test)]
mod tests {
    use super::*;

    fn q(n: i128, d: i128) -> ExactQty {
        ExactQty::new(n, d).unwrap()
    }

    fn zaldivar_card() -> CuSpeciationCard {
        CuSpeciationCard::zaldivar_reference(
            ExactValidityRange::new(q(180, 1), q(540, 1)).unwrap(),
            ExactValidityRange::new(q(25, 100), q(120, 100)).unwrap(),
            ExactValidityRange::new(q(10, 100), q(80, 100)).unwrap(),
        )
        .unwrap()
    }

    #[test]
    fn test_zaldivar_cu_speciation_transfer_card_known_answers_and_insoluble_cap() {
        let card = zaldivar_card();

        // Blend: 50% ASCu + 30% CNCu + 20% SCu -> 0.5*0.96 + 0.3*0.78 + 0.2*0.40 = 0.48 + 0.234 + 0.08 = 0.794.
        let verdict = evaluate_cu_speciation_card(
            &card,
            &CuSpeciationInput {
                support: SpatialSupport::PeriodAggregate,
                as_cu_ratio: q(50, 100),
                cn_cu_ratio: q(30, 100),
                s_cu_ratio: q(20, 100),
                total_cu_pct: q(55, 100),
                residence_time_days: q(360, 1),
            },
        )
        .unwrap();
        assert_eq!(verdict.tcu_recovery_fraction, q(794, 1000));
        assert!(!verdict.insoluble_cap_applied);
        assert!(!verdict.extrapolated_outside_validity);
        assert_eq!(verdict.knowledge_state, KnowledgeState::Estimated);

        // E290 insoluble-Cu 55% cap: if raw testwork predicts F3 = 64% on 100% SCu-heavy blend (10% AS, 0% CN, 90% S),
        // cap trims F3 from 64% -> 55%, reducing recovery by 0.90 * 9% = 8.1 percentage points!
        let mut capped_card = card;
        capped_card.f3_sulphide = q(64, 100);
        let capped_v = evaluate_cu_speciation_card(
            &capped_card,
            &CuSpeciationInput {
                support: SpatialSupport::PeriodAggregate,
                as_cu_ratio: q(10, 100),
                cn_cu_ratio: q(0, 100),
                s_cu_ratio: q(90, 100),
                total_cu_pct: q(50, 100),
                residence_time_days: q(400, 1),
            },
        )
        .unwrap();
        assert!(capped_v.insoluble_cap_applied);
        assert_eq!(capped_v.effective_f3_sulphide, q(55, 100));
        // 0.10 * 0.96 + 0.90 * 0.55 = 0.096 + 0.495 = 0.591 (vs uncapped 0.672, delta = -8.1%).
        assert_eq!(capped_v.tcu_recovery_fraction, q(591, 1000));
    }

    #[test]
    fn test_cu_speciation_card_validity_box_and_support_refusals() {
        let card = zaldivar_card();
        let valid_in = CuSpeciationInput {
            support: SpatialSupport::PeriodAggregate,
            as_cu_ratio: q(50, 100),
            cn_cu_ratio: q(30, 100),
            s_cu_ratio: q(20, 100),
            total_cu_pct: q(55, 100),
            residence_time_days: q(360, 1),
        };

        // 1. Block support refused under G-CRUC-2 (FMINE-REF-102).
        let mut block_in = valid_in.clone();
        block_in.support = SpatialSupport::SmuBlock {
            dx_cm: 1000,
            dy_cm: 1000,
            dz_cm: 1000,
        };
        assert_eq!(
            evaluate_cu_speciation_card(&card, &block_in)
                .unwrap_err()
                .code,
            RefusalCode::SupportMismatch102.spec().code
        );

        // 2. Residence time outside [180, 540] days refused under G-CRUC-1 (FMINE-REF-203).
        let mut short_res = valid_in.clone();
        short_res.residence_time_days = q(120, 1);
        assert_eq!(
            evaluate_cu_speciation_card(&card, &short_res)
                .unwrap_err()
                .code,
            RefusalCode::OutsideAoa203.spec().code
        );

        // 3. Explicit G-CRUC-1 extrapolation succeeds ONLY with priced UU and marks Estimated + extrapolated.
        let extrap = evaluate_cu_speciation_with_extrapolation(
            &card,
            &short_res,
            UuTerm {
                scenario_id: "uu-heap-short-residence".to_string(),
                description: "residence time < 180 d cuts heap recovery below break-even"
                    .to_string(),
                downside_exposure_usd_m: 12.5,
                trigger_indicator: "leach column recovery < 70% at 120 d".to_string(),
            },
        )
        .unwrap();
        assert!(extrap.extrapolated_outside_validity);
        assert_eq!(extrap.knowledge_state, KnowledgeState::Estimated);
        assert!(extrap.extrapolation_uu.is_some());

        // Invalid/unpriced UU refused with FMINE-REF-204.
        assert_eq!(
            evaluate_cu_speciation_with_extrapolation(
                &card,
                &short_res,
                UuTerm {
                    scenario_id: "".to_string(),
                    description: "bad".to_string(),
                    downside_exposure_usd_m: -1.0,
                    trigger_indicator: "none".to_string(),
                },
            )
            .unwrap_err()
            .code,
            RefusalCode::UnbudgetedUnknowns204.spec().code
        );

        // 4. Speciation shares not summing to 1 refused with FMINE-REF-109.
        let mut bad_sum = valid_in;
        bad_sum.s_cu_ratio = q(30, 100); // sum = 1.10
        assert_eq!(
            evaluate_cu_speciation_card(&card, &bad_sum)
                .unwrap_err()
                .code,
            RefusalCode::OutsidePhysicalDomain109.spec().code
        );

        // 5. Fresh-eyes regression: card with non-positive residence-time box or > 1 ASCu box refuses.
        let bad_res_card = CuSpeciationCard::zaldivar_reference(
            ExactValidityRange::new(q(-10, 1), q(540, 1)).unwrap(),
            ExactValidityRange::new(q(25, 100), q(120, 100)).unwrap(),
            ExactValidityRange::new(q(10, 100), q(85, 100)).unwrap(),
        );
        assert_eq!(
            bad_res_card.unwrap_err().code,
            RefusalCode::OutsidePhysicalDomain109.spec().code
        );
        let bad_ratio_card = CuSpeciationCard::zaldivar_reference(
            ExactValidityRange::new(q(180, 1), q(540, 1)).unwrap(),
            ExactValidityRange::new(q(25, 100), q(120, 100)).unwrap(),
            ExactValidityRange::new(q(10, 100), q(110, 100)).unwrap(),
        );
        assert_eq!(
            bad_ratio_card.unwrap_err().code,
            RefusalCode::OutsidePhysicalDomain109.spec().code
        );
    }
}
