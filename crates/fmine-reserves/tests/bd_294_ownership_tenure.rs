//! `BD-294` (`G-HALL-6`, `INV-002`): Bitemporal [`OwnershipRef`] (holder kinds, funded vs
//! free-carried, control separate from economic interest, marketing agent) and [`TenureClaim`]
//! fixtures matching the five canonical real-world public cases of plan §24.3 & §39:
//! 1. **Veladero 2017** (100% -> 50/50 Barrick/Shandong on `2017-06-30`; Barrick marketing agent; E273).
//! 2. **Porgera** (2011 95/5 -> `2023-12-22` 51% PNG / 49% Porgera Jersey, Barrick 24.5% equity vs
//!    23.5% economic benefits; Q2/Q3 2024 `47.5%` label vs `24.5%` value conflict; SML 2019 expiry
//!    & 2020 refusal; E293, E296, E425, E426, E428–E432, E468–E469).
//! 3. **Reko Diq** (50% Barrick, 25% Federal SOEs, 15% Balochistan funded + 10% Balochistan
//!    free-carried; exact capex funding conservation `5/9 + 5/18 + 1/6 + 0 == 1`; E302–E303).
//! 4. **Pueblo Viejo tenure** (Naranjo starter-dam permit not yet granted, LOM to 2048, ~680
//!    households resettlement -> `G-HALL-6` `PermitNotGranted`; E269–E270).
//! 5. **Kibali tenure** (Exploitation Permits expiring `2029-05-11` and `2030-06-03` vs LOM to
//!    `2043-12-31`, DRC Art. 80 +5% State equity renewal condition -> `G-HALL-6` `ScheduleExceedsExpiry`;
//!    E245, E444).

#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

use fmine_reserves::ownership::{
    ControlBasis, HolderKind, InterestBasis, OfftakeArrangement, OwnershipConflictState,
    OwnershipInterest, OwnershipRef, OwnershipTimeline, RenewalState, TenureClaim, TenureFlagKind,
    check_document_ownership_conflict, evaluate_tenure_g_hall_6,
};
use fmine_reserves::register::{DateYmd, ExactRatio};

fn r(n: i128, d: i128) -> ExactRatio {
    ExactRatio::new(n, d).expect("ratio")
}

fn ymd(y: u16, m: u8, d: u8) -> DateYmd {
    DateYmd::new(y, m, d).expect("date")
}

/// Fixture 1: Veladero 2017 bitemporal ownership change (100% Barrick -> 50/50 MAGSRL Barrick /
/// Shandong Gold on 30 Jun 2017) with Barrick marketing doré as agent for Shandong (FACT, E273).
#[test]
fn test_bd294_veladero_2017_bitemporal_split_and_marketing_agent() {
    let pre_jv = OwnershipRef {
        deposit_id: "veladero".to_string(),
        valid_from: ymd(2005, 1, 1),
        valid_to: Some(ymd(2017, 6, 30)),
        interests: vec![OwnershipInterest {
            holder_id: "barrick".to_string(),
            holder_kind: HolderKind::ListedCorp,
            basis: InterestBasis::Funded,
            equity_share: ExactRatio::one(),
            economic_share: ExactRatio::one(),
            capex_funding_share: ExactRatio::one(),
        }],
        control_basis: ControlBasis {
            operator_id: "barrick".to_string(),
            controlling_party_id: Some("barrick".to_string()),
            separate_from_equity: false,
            governance_note: "100% Barrick ownership prior to Shandong Gold 50% JV close"
                .to_string(),
        },
        arrangement: OfftakeArrangement::Entity,
        evidence_ref: "Veladero TR 2018 p.9, C4 §2.2".to_string(),
    };

    let post_jv = OwnershipRef {
        deposit_id: "veladero".to_string(),
        valid_from: ymd(2017, 6, 30),
        valid_to: None,
        interests: vec![
            OwnershipInterest {
                holder_id: "barrick".to_string(),
                holder_kind: HolderKind::ListedCorp,
                basis: InterestBasis::Funded,
                equity_share: r(1, 2),
                economic_share: r(1, 2),
                capex_funding_share: r(1, 2),
            },
            OwnershipInterest {
                holder_id: "shandong_gold".to_string(),
                holder_kind: HolderKind::ListedCorp,
                basis: InterestBasis::Funded,
                equity_share: r(1, 2),
                economic_share: r(1, 2),
                capex_funding_share: r(1, 2),
            },
        ],
        control_basis: ControlBasis {
            operator_id: "magsrl".to_string(),
            controlling_party_id: None,
            separate_from_equity: false,
            governance_note: "MAGSRL 50/50 joint operation effective 30 Jun 2017".to_string(),
        },
        arrangement: OfftakeArrangement::MarketingAgent {
            agent_id: "barrick".to_string(),
            principal_ids: vec!["barrick".to_string(), "shandong_gold".to_string()],
        },
        evidence_ref: "Veladero TR 2018 p.152, E273".to_string(),
    };

    let timeline = OwnershipTimeline::new("veladero", vec![post_jv.clone(), pre_jv.clone()])
        .expect("timeline");

    // FY2017 series crosses 2017-06-30 and MUST split into exactly two segments!
    let segments = timeline
        .segment_series(ymd(2017, 1, 1), ymd(2018, 1, 1))
        .expect("segment FY2017");
    assert_eq!(segments.len(), 2);
    assert_eq!(
        (segments[0].segment_from, segments[0].segment_to),
        (ymd(2017, 1, 1), ymd(2017, 6, 30))
    );
    assert_eq!(
        segments[0].ownership.holder_totals("barrick").expect("h").0,
        ExactRatio::one()
    );

    assert_eq!(
        (segments[1].segment_from, segments[1].segment_to),
        (ymd(2017, 6, 30), ymd(2018, 1, 1))
    );
    assert_eq!(
        segments[1].ownership.holder_totals("barrick").expect("h").0,
        r(1, 2)
    );
    assert_eq!(
        segments[1].ownership.arrangement,
        OfftakeArrangement::MarketingAgent {
            agent_id: "barrick".to_string(),
            principal_ids: vec!["barrick".to_string(), "shandong_gold".to_string()],
        }
    );
    assert_ne!(
        pre_jv.content_digest().expect("d1"),
        post_jv.content_digest().expect("d2")
    );

    // Order-independence of OwnershipRef::content_digest when interests & principals are reversed!
    let mut post_rev = post_jv.clone();
    post_rev.interests.reverse();
    if let OfftakeArrangement::MarketingAgent {
        ref mut principal_ids,
        ..
    } = post_rev.arrangement
    {
        principal_ids.reverse();
    }
    assert_eq!(
        post_jv.content_digest().expect("d2"),
        post_rev.content_digest().expect("d2 rev")
    );

    // Duplicate principal_id in MarketingAgent is refused; unregistered holder flagged Conflicted!
    let mut dup_agent = post_jv.clone();
    dup_agent.arrangement = OfftakeArrangement::MarketingAgent {
        agent_id: "barrick".to_string(),
        principal_ids: vec!["barrick".to_string(), "barrick".to_string()],
    };
    assert!(dup_agent.validate().is_err());
    assert!(matches!(
        check_document_ownership_conflict(
            &post_jv,
            "ghost_holder",
            ExactRatio::zero(),
            ExactRatio::zero()
        )
        .expect("check unknown holder"),
        OwnershipConflictState::Conflicted { .. }
    ));
}

/// Fixture 2: Porgera bitemporal reset (95/5 -> New Porgera 51% PNG / 49% Porgera Jersey with
/// Barrick 24.5% equity vs 23.5% economic benefits), Q2/Q3 2024 `47.5%` label vs `24.5%` value
/// conflict detection, and SML expiry / refusal tenure flags (FACT E293, E296, E425–E432, E468–E469).
#[test]
fn test_bd294_porgera_ownership_reset_document_conflict_and_sml_tenure() {
    let porgera_2011 = OwnershipRef {
        deposit_id: "porgera".to_string(),
        valid_from: ymd(2007, 1, 1),
        valid_to: Some(ymd(2023, 12, 22)),
        interests: vec![
            OwnershipInterest {
                holder_id: "barrick_niugini".to_string(),
                holder_kind: HolderKind::JointVentureVehicle,
                basis: InterestBasis::Funded,
                equity_share: r(95, 100),
                economic_share: r(95, 100),
                capex_funding_share: r(95, 100),
            },
            OwnershipInterest {
                holder_id: "mre_png".to_string(),
                holder_kind: HolderKind::LocalStakeholder,
                basis: InterestBasis::Funded,
                equity_share: r(5, 100),
                economic_share: r(5, 100),
                capex_funding_share: r(5, 100),
            },
        ],
        control_basis: ControlBasis {
            operator_id: "barrick_niugini".to_string(),
            controlling_party_id: Some("barrick_niugini".to_string()),
            separate_from_equity: false,
            governance_note: "Unincorporated JV: BNL 95% / MRE 5% (Porgera TR 2012 p.33, p.138)"
                .to_string(),
        },
        arrangement: OfftakeArrangement::InKind,
        evidence_ref: "Porgera TR 2012 p.138, E293".to_string(),
    };

    // New Porgera Ltd (effective 22 Dec 2023): 51% PNG stakeholders (KMHL 36%, MRE 5%, Other 10%)
    // + 49% Porgera (Jersey) Ltd (50/50 Barrick/Zijin => 24.5% each equity), while economic benefits
    // split 53% PNG / 47% Porgera Jersey => Barrick 23.5% / Zijin 23.5% (FACT E428-E432).
    let new_porgera = OwnershipRef {
        deposit_id: "porgera".to_string(),
        valid_from: ymd(2023, 12, 22),
        valid_to: None,
        interests: vec![
            OwnershipInterest {
                holder_id: "kmhl_png".to_string(),
                holder_kind: HolderKind::FederalSoe,
                basis: InterestBasis::EconomicBenefitSplit,
                equity_share: r(360, 1000),
                economic_share: r(380, 1000),
                capex_funding_share: r(360, 1000),
            },
            OwnershipInterest {
                holder_id: "mre_png".to_string(),
                holder_kind: HolderKind::LocalStakeholder,
                basis: InterestBasis::EconomicBenefitSplit,
                equity_share: r(50, 1000),
                economic_share: r(50, 1000),
                capex_funding_share: r(50, 1000),
            },
            OwnershipInterest {
                holder_id: "png_other_stakeholders".to_string(),
                holder_kind: HolderKind::ProvincialGovt,
                basis: InterestBasis::EconomicBenefitSplit,
                equity_share: r(100, 1000),
                economic_share: r(100, 1000),
                capex_funding_share: r(100, 1000),
            },
            OwnershipInterest {
                holder_id: "barrick".to_string(),
                holder_kind: HolderKind::ListedCorp,
                basis: InterestBasis::EconomicBenefitSplit,
                equity_share: r(245, 1000),
                economic_share: r(235, 1000),
                capex_funding_share: r(245, 1000),
            },
            OwnershipInterest {
                holder_id: "zijin".to_string(),
                holder_kind: HolderKind::ListedCorp,
                basis: InterestBasis::EconomicBenefitSplit,
                equity_share: r(245, 1000),
                economic_share: r(235, 1000),
                capex_funding_share: r(245, 1000),
            },
        ],
        control_basis: ControlBasis {
            operator_id: "barrick_niugini".to_string(),
            controlling_party_id: None,
            separate_from_equity: true,
            governance_note:
                "BNL operates under Porgera PCA (completed 22 Dec 2023) despite 49% PJL equity"
                    .to_string(),
        },
        arrangement: OfftakeArrangement::Entity,
        evidence_ref: "Porgera PCA 22 Dec 2023, SML 13, E428-E432".to_string(),
    };

    let timeline = OwnershipTimeline::new("porgera", vec![porgera_2011, new_porgera.clone()])
        .expect("timeline");
    let at_2024 = timeline.ownership_at(ymd(2024, 6, 30)).expect("2024");
    let (eq, econ, _) = at_2024.holder_totals("barrick").expect("totals");
    assert_eq!(eq, r(245, 1000));
    assert_eq!(econ, r(235, 1000));
    assert!(at_2024.control_basis.separate_from_equity);

    // Q2/Q3 2024 summary sheet prints label "47.5%" while values are at "24.5%" -> Conflicted!
    let conflict =
        check_document_ownership_conflict(at_2024, "barrick", r(475, 1000), r(245, 1000))
            .expect("check conflict");
    assert!(matches!(
        conflict,
        OwnershipConflictState::Conflicted { .. }
    ));

    // Q1 2026 stats labelling "24.5%" with "24.5%" values -> Consistent!
    assert_eq!(
        check_document_ownership_conflict(at_2024, "barrick", r(245, 1000), r(245, 1000))
            .expect("consistent"),
        OwnershipConflictState::Consistent
    );

    // Porgera 2012 SML expiry (16 Aug 2019, NotApplied as of March 2012 vs LOM 2025) & 2020 Refusal (E296, E425-E426):
    let sml_2012 = TenureClaim {
        instrument_id: "PNG-SML-1989".to_string(),
        deposit_id: "porgera".to_string(),
        jurisdiction: "Papua New Guinea".to_string(),
        expiry: Some(ymd(2019, 8, 16)),
        renewal_state: RenewalState::NotApplied,
        depended_on_from: ymd(2012, 1, 1),
        depended_on_to: ymd(2025, 12, 31),
        condition_note: Some("No formal application to extend SML as of March 2012".to_string()),
        evidence_ref: "Porgera TR 2012 p.33-34, E296".to_string(),
    };
    let assess_2012 = evaluate_tenure_g_hall_6(&[sml_2012], ymd(2012, 3, 16)).expect("2012");
    assert!(!assess_2012.decides_classification());
    assert!(!assess_2012.reserve_disclosure_claim());
    assert!(assess_2012.flags.iter().any(|f| matches!(
        f.kind,
        TenureFlagKind::ScheduleExceedsExpiry {
            expiry,
            scheduled_end
        } if expiry == ymd(2019, 8, 16) && scheduled_end == ymd(2025, 12, 31)
    )));
    assert!(assess_2012.flags.iter().any(|f| matches!(
        f.kind,
        TenureFlagKind::PermitNotGranted {
            state: RenewalState::NotApplied
        }
    )));

    let sml_refused = TenureClaim {
        instrument_id: "PNG-SML-1989".to_string(),
        deposit_id: "porgera".to_string(),
        jurisdiction: "Papua New Guinea".to_string(),
        expiry: Some(ymd(2019, 8, 16)),
        renewal_state: RenewalState::Refused {
            refused_on: ymd(2020, 4, 24),
        },
        depended_on_from: ymd(2020, 1, 1),
        depended_on_to: ymd(2025, 12, 31),
        condition_note: Some("State declined SML extension on 24 Apr 2020".to_string()),
        evidence_ref: "E425, E426".to_string(),
    };
    let assess_2020 = evaluate_tenure_g_hall_6(&[sml_refused], ymd(2020, 4, 25)).expect("2020");
    assert!(
        assess_2020
            .flags
            .iter()
            .any(|f| matches!(f.kind, TenureFlagKind::ExpiredAsOf { .. }))
    );
    assert!(assess_2020.flags.iter().any(|f| matches!(
        f.kind,
        TenureFlagKind::PermitNotGranted {
            state: RenewalState::Refused { .. }
        }
    )));
}

/// Fixture 3: Reko Diq state-equity structure (50% Barrick, 25% Federal SOEs, Balochistan 15% funded
/// + 10% free-carried; exact capex funding conservation 5/9 + 5/18 + 1/6 + 0 = 1; FACT E302–E303).
#[test]
fn test_bd294_reko_diq_funded_and_free_carried_exact_conservation() {
    let reko_diq = OwnershipRef {
        deposit_id: "reko_diq".to_string(),
        valid_from: ymd(2022, 12, 15),
        valid_to: None,
        interests: vec![
            OwnershipInterest {
                holder_id: "barrick".to_string(),
                holder_kind: HolderKind::ListedCorp,
                basis: InterestBasis::Funded,
                equity_share: r(50, 100),
                economic_share: r(50, 100),
                // Funded partners carry Balochistan's 10% pro-rata across 90% funded base: 50/90 = 5/9
                capex_funding_share: r(5, 9),
            },
            OwnershipInterest {
                holder_id: "pakistan_federal_soes".to_string(),
                holder_kind: HolderKind::FederalSoe,
                basis: InterestBasis::Funded,
                equity_share: r(25, 100),
                economic_share: r(25, 100),
                // 25/90 = 5/18
                capex_funding_share: r(5, 18),
            },
            OwnershipInterest {
                holder_id: "balochistan_govt".to_string(),
                holder_kind: HolderKind::ProvincialGovt,
                basis: InterestBasis::Funded,
                equity_share: r(15, 100),
                economic_share: r(15, 100),
                // 15/90 = 1/6
                capex_funding_share: r(1, 6),
            },
            OwnershipInterest {
                holder_id: "balochistan_govt".to_string(),
                holder_kind: HolderKind::ProvincialGovt,
                basis: InterestBasis::FreeCarried,
                equity_share: r(10, 100),
                economic_share: r(10, 100),
                // Free-carried tranche funds ZERO capex!
                capex_funding_share: ExactRatio::zero(),
            },
        ],
        control_basis: ControlBasis {
            operator_id: "barrick".to_string(),
            controlling_party_id: Some("barrick".to_string()),
            separate_from_equity: true,
            governance_note: "Barrick operates with 50% equity; Pakistan federal SOEs 25%, Balochistan 25% (15% funded + 10% free-carried)"
                .to_string(),
        },
        arrangement: OfftakeArrangement::Entity,
        evidence_ref: "Reko Diq Reconstitution Agreement, E302, E303".to_string(),
    };
    reko_diq.validate().expect("reko diq exact conservation");

    // Balochistan combined total across funded + free-carried tranches = 25% equity, 25% economic, 1/6 capex!
    let (bal_eq, bal_econ, bal_capex) = reko_diq.holder_totals("balochistan_govt").expect("bal");
    assert_eq!(bal_eq, r(1, 4));
    assert_eq!(bal_econ, r(1, 4));
    assert_eq!(bal_capex, r(1, 6));

    // Refusal 1: FreeCarried with non-zero capex share is refused (FMINE-REF-109).
    let mut bad_fc = reko_diq.clone();
    bad_fc.interests[3].capex_funding_share = r(1, 10);
    assert_eq!(
        bad_fc
            .validate()
            .expect_err("free carried non-zero capex refused")
            .to_refusal()
            .code,
        "FMINE-REF-109"
    );

    // Refusal 2: Capex shares failing to sum to 1 (e.g. forgetting to re-allocate carried 10%) refuses FMINE-REF-101!
    let mut bad_sum = reko_diq;
    bad_sum.interests[0].capex_funding_share = r(50, 100);
    bad_sum.interests[1].capex_funding_share = r(25, 100);
    bad_sum.interests[2].capex_funding_share = r(15, 100);
    assert_eq!(
        bad_sum
            .validate()
            .expect_err("unallocated free-carried capex refused")
            .to_refusal()
            .code,
        "FMINE-REF-101"
    );
}

/// Fixtures 4 & 5: Pueblo Viejo Naranjo permit (ungranted, LOM to 2048, ~680 households resettlement;
/// FACT E269–E270) and Kibali Exploitation Permits (expiring 2029-05-11 and 2030-06-03 vs LOM 2043,
/// DRC Art. 80 +5% State equity; FACT E245, E444) under guard G-HALL-6.
#[test]
fn test_bd294_pueblo_viejo_and_kibali_tenure_g_hall_6_flags() {
    let pv_naranjo = TenureClaim {
        instrument_id: "PV-NARANJO-STARTER-DAM".to_string(),
        deposit_id: "pueblo_viejo".to_string(),
        jurisdiction: "Dominican Republic".to_string(),
        expiry: None,
        renewal_state: RenewalState::Pending {
            expected: ymd(2027, 3, 31),
        },
        depended_on_from: ymd(2030, 1, 1),
        depended_on_to: ymd(2048, 12, 31),
        condition_note: Some(
            "Starter-dam permit application Q1 2026 (~12 mo review); ~680 households resettlement"
                .to_string(),
        ),
        evidence_ref: "PV TR 2026 p.20, p.264, E269, E270".to_string(),
    };

    let kibali_pe_2029 = TenureClaim {
        instrument_id: "KIBALI-PE-2029".to_string(),
        deposit_id: "kibali".to_string(),
        jurisdiction: "Democratic Republic of the Congo".to_string(),
        expiry: Some(ymd(2029, 5, 11)),
        renewal_state: RenewalState::Granted,
        depended_on_from: ymd(2026, 1, 1),
        depended_on_to: ymd(2043, 12, 31),
        condition_note: Some(
            "Renewal for 15 yrs under DRC Art. 80 requires +5% State equity".to_string(),
        ),
        evidence_ref: "Kibali TR p.44, E245, E444".to_string(),
    };

    let kibali_pe_2030 = TenureClaim {
        instrument_id: "KIBALI-PE-2030".to_string(),
        deposit_id: "kibali".to_string(),
        jurisdiction: "Democratic Republic of the Congo".to_string(),
        expiry: Some(ymd(2030, 6, 3)),
        renewal_state: RenewalState::Granted,
        depended_on_from: ymd(2026, 1, 1),
        depended_on_to: ymd(2043, 12, 31),
        condition_note: Some(
            "Renewal for 15 yrs under DRC Art. 80 requires +5% State equity".to_string(),
        ),
        evidence_ref: "Kibali TR p.44, E245, E444".to_string(),
    };

    // Permutation-invariant evaluation across both sites!
    let a = evaluate_tenure_g_hall_6(
        &[
            pv_naranjo.clone(),
            kibali_pe_2029.clone(),
            kibali_pe_2030.clone(),
        ],
        ymd(2026, 2, 27),
    )
    .expect("assess a");
    let b = evaluate_tenure_g_hall_6(
        &[
            kibali_pe_2030.clone(),
            pv_naranjo.clone(),
            kibali_pe_2029.clone(),
        ],
        ymd(2026, 2, 27),
    )
    .expect("assess b");

    assert_eq!(a, b);
    assert_eq!(a.digest, b.digest);
    // G-HALL-6 highlights for QP pack & §35 register; NEVER decides classification!
    assert!(!a.decides_classification());
    assert!(!a.reserve_disclosure_claim());

    // Fresh-eyes regression 1: changing Pending expected date changes TNRG digest!
    let mut pv_delayed = pv_naranjo;
    pv_delayed.renewal_state = RenewalState::Pending {
        expected: ymd(2028, 6, 30),
    };
    let c = evaluate_tenure_g_hall_6(
        &[pv_delayed, kibali_pe_2029.clone(), kibali_pe_2030],
        ymd(2026, 2, 27),
    )
    .expect("assess c");
    assert_ne!(a.digest, c.digest);

    // Fresh-eyes regression 2: stale Granted permit past expiry (e.g. Kibali PE-2029 evaluated in
    // June 2029 without renewed expiry) MUST still emit ExpiredAsOf!
    let past_expiry =
        evaluate_tenure_g_hall_6(&[kibali_pe_2029], ymd(2029, 6, 1)).expect("past expiry");
    assert!(past_expiry.flags.iter().any(|f| matches!(
        f.kind,
        TenureFlagKind::ExpiredAsOf { expiry, as_of }
            if expiry == ymd(2029, 5, 11) && as_of == ymd(2029, 6, 1)
    )));

    // Exactly 3 flags: Kibali PE-2029 expiry < 2043, Kibali PE-2030 expiry < 2043, PV Naranjo PermitNotGranted!
    assert_eq!(a.flags.len(), 3);
    assert!(a.flags.iter().any(|f| {
        f.deposit_id == "pueblo_viejo"
            && f.instrument_id == "PV-NARANJO-STARTER-DAM"
            && matches!(
                f.kind,
                TenureFlagKind::PermitNotGranted {
                    state: RenewalState::Pending { expected }
                } if expected == ymd(2027, 3, 31)
            )
            && f.detail.contains("680 households")
    }));
    assert!(a.flags.iter().any(|f| {
        f.deposit_id == "kibali"
            && f.instrument_id == "KIBALI-PE-2029"
            && matches!(
                f.kind,
                TenureFlagKind::ScheduleExceedsExpiry {
                    expiry,
                    scheduled_end
                } if expiry == ymd(2029, 5, 11) && scheduled_end == ymd(2043, 12, 31)
            )
    }));
    assert!(a.flags.iter().any(|f| {
        f.deposit_id == "kibali"
            && f.instrument_id == "KIBALI-PE-2030"
            && matches!(
                f.kind,
                TenureFlagKind::ScheduleExceedsExpiry {
                    expiry,
                    scheduled_end
                } if expiry == ymd(2030, 6, 3) && scheduled_end == ymd(2043, 12, 31)
            )
    }));
}
