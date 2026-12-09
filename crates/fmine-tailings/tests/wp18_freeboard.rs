#![allow(clippy::expect_used, clippy::unwrap_used)]
//! Layer-K2 verification of Freeboard `fmine-tailings` (`BD-247`, `BD-304`, `BD-318`,
//! `GATE-FREE-01`, `G-FREE-1`, `G-FREE-2`, `G-FREE-11`, `RISK-29`, `E188`, `E271`, `E285`, `E667`).

use std::collections::BTreeMap;

use fmine_evidence::{KnowledgeState, RefusalCode};
use fmine_tailings::closure::{
    AroActivityLine, ClosureAuditInput, ClosureInventoryItem, ClosureMeasurandAmount,
    ClosureMeasurandKind, HazardousInventoryKind, TailingsRunwayInput, evaluate_closure_audit,
    evaluate_tailings_runway,
};
use fmine_tailings::codisposal::{
    BbarTarpInput, BbarTarpState, CoDisposalYearPlan, NaranjoCoDisposalInput,
    PiezometerBbarReading, evaluate_bbar_rate_of_rise_tarp, evaluate_naranjo_pag_codisposal,
};
use fmine_tailings::commitments::{
    CommitmentFirmness, CommitmentsRegisterInput, DocLocator, EsCommitment, ImpactSignificanceRow,
    ProjectPhase, RatingLevel, RequirementSetKind, StakeholderConcern,
    evaluate_commitments_register,
};
use fmine_tailings::facility::{
    FacilityEvidenceInput, FacilityEvidenceState, FacilityTriggerLimit, GateValveObservation,
    GateValvePosition, TailingsDisposalMethod, evaluate_facility_evidence,
};
use fmine_tailings::gistm::{
    ConsequenceClass, DocApproval, FacilityProfile, GISTM_REQUIREMENT_COUNT, GistmCellEvidence,
    GistmMatrixInput, evaluate_gistm_matrix,
};
use fmine_tailings::water::{
    AbstractionWaterNodeInput, AveragingWindow, CertificateDiscrepancyKind,
    CertificateReconciliationInput, ChemicalLimitCheckInput, LabCertificateSample,
    NO3_N_TO_NO3_FACTOR, ReportedTableRow, WaterChemBasis, check_chemical_basis_limit,
    evaluate_abstraction_water_node, reconcile_lab_certificate_to_table,
};
use fmine_units::Qty;

#[test]
fn test_bd247_gate_free_01_gistm_77_requirement_matrix_and_draft_cap() {
    let facilities = vec![
        FacilityProfile {
            facility_id: "TSF-ACTIVE-01".to_string(),
            site_id: "SITE-A".to_string(),
            consequence_class: Some(ConsequenceClass::Extreme),
            not_constructed_design_stage: false,
        },
        FacilityProfile {
            facility_id: "TSF-GREENFIELD-02".to_string(),
            site_id: "SITE-B".to_string(),
            consequence_class: None, // BD-302 nullable consequence class
            not_constructed_design_stage: true,
        },
    ];
    let mut cells = Vec::new();
    for req in 1..=(GISTM_REQUIREMENT_COUNT as u16) {
        // Leave 2 cells missing on TSF-ACTIVE-01 -> 152/154 = 98.7% >= 95% (GATE-FREE-01).
        if req <= 75 {
            cells.push(GistmCellEvidence {
                facility_id: "TSF-ACTIVE-01".to_string(),
                requirement_number: req,
                document_ref: Some(format!("EOR-2026-R{req:02}")),
                approval: if req == 75 {
                    DocApproval::Draft // RISK-29: capped at Stale!
                } else {
                    DocApproval::Approved
                },
                has_source_conflict: false,
                is_stale: false,
                attested_not_applicable: false,
            });
        }
        cells.push(GistmCellEvidence {
            facility_id: "TSF-GREENFIELD-02".to_string(),
            requirement_number: req,
            document_ref: None,
            approval: DocApproval::Approved,
            has_source_conflict: false,
            is_stale: false,
            attested_not_applicable: true,
        });
    }

    let rpt = evaluate_gistm_matrix(&GistmMatrixInput {
        company_id: "SYNTH-MINER".to_string(),
        requirement_count: GISTM_REQUIREMENT_COUNT as u16,
        facilities,
        cells,
    })
    .expect("GISTM matrix");
    assert_eq!(rpt.total_cells, 154);
    assert_eq!(rpt.resolved_cells, 152);
    assert_eq!(rpt.unresolved_cells, 2);
    assert_eq!(rpt.draft_capped_cells, 1);
    assert!(rpt.meets_gate_free_01_resolution_bar);
    assert!(!rpt.regulatory_compliance_claim);
    assert!(!rpt.geotechnical_signoff);

    let r75 = rpt
        .cells
        .iter()
        .find(|c| c.facility_id == "TSF-ACTIVE-01" && c.requirement_number == 75)
        .expect("R75");
    assert!(r75.draft_capped);
    assert_eq!(r75.knowledge_state, KnowledgeState::Stale);
}

#[test]
fn test_bd304_carlin_pueblo_viejo_veladero_closure_fixtures_and_tailings_runway() {
    // 1. Carlin fixture (E188): bond / operator estimate = 2.7x held side by side.
    let carlin = evaluate_closure_audit(&ClosureAuditInput {
        site_id: "CARLIN-SYNTH".to_string(),
        regulator_bond: Some(ClosureMeasurandAmount {
            kind: ClosureMeasurandKind::RegulatorBond,
            undiscounted_usd_m: Qty::new(1_080.0),
            discounted_usd_m: None,
            ownership_basis: "100% project basis (NGM 61.5% Barrick / 38.5% Newmont)".to_string(),
            source_citation: "Carlin_TR_2025:E188".to_string(),
        }),
        ifrs_provision: None,
        stochastic_lom_estimate: Some(ClosureMeasurandAmount {
            kind: ClosureMeasurandKind::StochasticClosureEstimate,
            undiscounted_usd_m: Qty::new(400.0),
            discounted_usd_m: None,
            ownership_basis: "100% project basis".to_string(),
            source_citation: "Carlin_TR_2025:E188".to_string(),
        }),
        inventory_items: vec![],
        aro_lines: vec![],
    })
    .expect("Carlin closure");
    assert!((carlin.bond_to_operator_ratio.unwrap().value() - 2.7).abs() < 1e-12);
    assert!(!carlin.regulatory_compliance_claim);

    // 2. Pueblo Viejo fixture (E271): $569M LOM, $273M undiscounted / $126M discounted IAS 37, $250M bond.
    let pv = evaluate_closure_audit(&ClosureAuditInput {
        site_id: "PUEBLO-VIEJO-SYNTH".to_string(),
        regulator_bond: Some(ClosureMeasurandAmount {
            kind: ClosureMeasurandKind::RegulatorBond,
            undiscounted_usd_m: Qty::new(250.0),
            discounted_usd_m: None,
            ownership_basis: "100% project basis (60% Barrick / 40% Newmont)".to_string(),
            source_citation: "PuebloViejo_TR:E271".to_string(),
        }),
        ifrs_provision: Some(ClosureMeasurandAmount {
            kind: ClosureMeasurandKind::IfrsProvisionIas37,
            undiscounted_usd_m: Qty::new(273.0),
            discounted_usd_m: Some(Qty::new(126.0)),
            ownership_basis: "100% project basis".to_string(),
            source_citation: "PuebloViejo_TR:E271".to_string(),
        }),
        stochastic_lom_estimate: Some(ClosureMeasurandAmount {
            kind: ClosureMeasurandKind::StochasticClosureEstimate,
            undiscounted_usd_m: Qty::new(569.0),
            discounted_usd_m: None,
            ownership_basis: "100% project basis".to_string(),
            source_citation: "PuebloViejo_TR:E271".to_string(),
        }),
        inventory_items: vec![],
        aro_lines: vec![],
    })
    .expect("Pueblo Viejo closure");
    assert_eq!(
        pv.regulator_bond
            .as_ref()
            .unwrap()
            .undiscounted_usd_m
            .value(),
        250.0
    );
    assert_eq!(
        pv.ifrs_provision
            .as_ref()
            .unwrap()
            .discounted_usd_m
            .map(Qty::value),
        Some(126.0)
    );
    assert_eq!(
        pv.stochastic_lom_estimate
            .as_ref()
            .unwrap()
            .undiscounted_usd_m
            .value(),
        569.0
    );

    // 3. Veladero fixture (E285): unmapped flasked Hg refuses G-FREE-11 with FMINE-REF-201.
    let vel_items = vec![
        ClosureInventoryItem {
            item_id: "VEL-VLF".to_string(),
            kind: HazardousInventoryKind::EngineeredStructure,
            description: "Valley-leach facility".to_string(),
            source_citation: "Veladero_TR:E280".to_string(),
        },
        ClosureInventoryItem {
            item_id: "VEL-HG-FLASKED".to_string(),
            kind: HazardousInventoryKind::HazardousByproduct,
            description: "Stored flasked elemental mercury".to_string(),
            source_citation: "Veladero_TR:E285".to_string(),
        },
    ];
    let err = evaluate_closure_audit(&ClosureAuditInput {
        site_id: "VELADERO-SYNTH".to_string(),
        regulator_bond: None,
        ifrs_provision: None,
        stochastic_lom_estimate: None,
        inventory_items: vel_items.clone(),
        aro_lines: vec![AroActivityLine {
            line_id: "ARO-1".to_string(),
            covered_item_id: "VEL-VLF".to_string(),
            activity: "VLF cover".to_string(),
        }],
    })
    .expect_err("unmapped Hg must refuse G-FREE-11");
    assert_eq!(err.code, RefusalCode::NoClaimInDomain201.as_str());
    assert!(err.what.contains("VEL-HG-FLASKED"));

    let ok_vel = evaluate_closure_audit(&ClosureAuditInput {
        site_id: "VELADERO-SYNTH".to_string(),
        regulator_bond: None,
        ifrs_provision: None,
        stochastic_lom_estimate: None,
        inventory_items: vel_items,
        aro_lines: vec![
            AroActivityLine {
                line_id: "ARO-1".to_string(),
                covered_item_id: "VEL-VLF".to_string(),
                activity: "VLF cover".to_string(),
            },
            AroActivityLine {
                line_id: "ARO-2".to_string(),
                covered_item_id: "VEL-HG-FLASKED".to_string(),
                activity: "Authorized stabilization & disposal of flasked Hg".to_string(),
            },
        ],
    })
    .expect("mapped Veladero passes");
    assert_eq!(ok_vel.mapped_inventory_count, 2);

    // 4. Tailings capacity runway.
    let rwy = evaluate_tailings_runway(&TailingsRunwayInput {
        facility_id: "EL-LLAGAL-SYNTH".to_string(),
        as_of_year: 2026,
        permitted_capacity_mm3: Qty::new(140.0),
        deposited_to_date_mm3: Qty::new(100.0),
        annual_dry_tonnes_mt: Qty::new(10.5),
        settled_dry_density_t_m3: Qty::new(1.40), // 7.5 Mm3/yr
        reserved_water_and_freeboard_mm3: Qty::new(10.0),
    })
    .expect("runway");
    assert!((rwy.remaining_tailings_volume_mm3.value() - 30.0).abs() < 1e-12);
    assert!((rwy.runway_years.value() - 4.0).abs() < 1e-12);
    assert!((rwy.exhaustion_year_estimate.value() - 2030.0).abs() < 1e-12);
    assert!(!rwy.capacity_exhausted);
    assert!(!rwy.geotechnical_signoff);
}

#[test]
fn test_bd318_bbar_tarp_and_naranjo_subaqueous_pag_codisposal() {
    // 1. B_bar rate-of-rise TARP linked to J_u (triggered vs not triggered vs stale FMINE-REF-404).
    let bbar_trig = evaluate_bbar_rate_of_rise_tarp(&BbarTarpInput {
        facility_id: "TSF-CONTR-01".to_string(),
        raise_height_m: Qty::new(5.0),
        fill_unit_weight_kn_m3: Qty::new(18.0), // dSigma_v = 90 kPa
        piezometers: vec![
            PiezometerBbarReading {
                piezometer_id: "VWP-SLIMES-1".to_string(),
                delta_u_kpa: Some(Qty::new(64.8)), // B_bar = 0.72 >= 0.40
                age_seconds: 600,
                max_staleness_seconds: 3_600,
                b_bar_crit: Qty::new(0.40),
                linked_fos_jacobian_per_kpa: Some(Qty::new(-0.0045)),
            },
            PiezometerBbarReading {
                piezometer_id: "VWP-FOUND-2".to_string(),
                delta_u_kpa: Some(Qty::new(18.0)), // B_bar = 0.20 < 0.40
                age_seconds: 600,
                max_staleness_seconds: 3_600,
                b_bar_crit: Qty::new(0.40),
                linked_fos_jacobian_per_kpa: Some(Qty::new(-0.0010)),
            },
        ],
    })
    .expect("B_bar triggered");
    assert!((bbar_trig.max_b_bar.value() - 0.72).abs() < 1e-12);
    assert_eq!(bbar_trig.state, BbarTarpState::Triggered);
    assert!(bbar_trig.escalates_notification);
    assert!(!bbar_trig.is_liquefaction_criterion);
    assert!(!bbar_trig.geotechnical_signoff);
    assert!(bbar_trig.total_linearized_delta_fos.unwrap().value() < -0.30);

    let stale_err = evaluate_bbar_rate_of_rise_tarp(&BbarTarpInput {
        facility_id: "TSF-CONTR-01".to_string(),
        raise_height_m: Qty::new(5.0),
        fill_unit_weight_kn_m3: Qty::new(18.0),
        piezometers: vec![PiezometerBbarReading {
            piezometer_id: "VWP-SLIMES-1".to_string(),
            delta_u_kpa: Some(Qty::new(10.0)),
            age_seconds: 9_000,
            max_staleness_seconds: 3_600,
            b_bar_crit: Qty::new(0.40),
            linked_fos_jacobian_per_kpa: None,
        }],
    })
    .expect_err("stale VWP must refuse FMINE-REF-404");
    assert_eq!(
        stale_err.code,
        RefusalCode::StaleTsfInstrumentation404.as_str()
    );

    // 2. Pueblo Viejo Naranjo sub-aqueous PAG waste co-disposal (E667: 2028-2045 PAG placement,
    //    temp-dump rehandle before Naranjo ready in 2030, >= 10 m final tailings cover).
    let naranjo = NaranjoCoDisposalInput {
        facility_id: "NARANJO-TSF-E667-SYNTH".to_string(),
        pag_submergence_footprint_mm2: Qty::new(2.5),
        final_submergence_tailings_cap_mm3: Qty::new(30.0), // 30 / 2.5 = 12.0 m >= 10 m
        marginal_storage_cost_usd_per_m3: Qty::new(3.40),
        pag_rehandle_cost_usd_per_m3: Qty::new(2.80),
        years: vec![
            CoDisposalYearPlan {
                year: 2028,
                tailings_added_mm3: Qty::new(0.0),
                pag_direct_added_mm3: Qty::new(0.0),
                pag_temp_dump_added_mm3: Qty::new(6.0),
                pag_rehandled_in_mm3: Qty::new(0.0),
                min_water_volume_mm3: Qty::new(0.0),
                permitted_volume_mm3: Qty::new(0.0),
            },
            CoDisposalYearPlan {
                year: 2029,
                tailings_added_mm3: Qty::new(0.0),
                pag_direct_added_mm3: Qty::new(0.0),
                pag_temp_dump_added_mm3: Qty::new(6.0),
                pag_rehandled_in_mm3: Qty::new(0.0),
                min_water_volume_mm3: Qty::new(0.0),
                permitted_volume_mm3: Qty::new(0.0),
            },
            CoDisposalYearPlan {
                year: 2030,
                tailings_added_mm3: Qty::new(10.0),
                pag_direct_added_mm3: Qty::new(8.0),
                pag_temp_dump_added_mm3: Qty::new(0.0),
                pag_rehandled_in_mm3: Qty::new(6.0),
                min_water_volume_mm3: Qty::new(8.0),
                permitted_volume_mm3: Qty::new(60.0),
            },
            CoDisposalYearPlan {
                year: 2035,
                tailings_added_mm3: Qty::new(50.0),
                pag_direct_added_mm3: Qty::new(35.0),
                pag_temp_dump_added_mm3: Qty::new(0.0),
                pag_rehandled_in_mm3: Qty::new(6.0),
                min_water_volume_mm3: Qty::new(10.0),
                permitted_volume_mm3: Qty::new(150.0),
            },
            CoDisposalYearPlan {
                year: 2045,
                tailings_added_mm3: Qty::new(80.0),
                pag_direct_added_mm3: Qty::new(45.0),
                pag_temp_dump_added_mm3: Qty::new(0.0),
                pag_rehandled_in_mm3: Qty::new(0.0),
                min_water_volume_mm3: Qty::new(12.0),
                permitted_volume_mm3: Qty::new(270.0),
            },
        ],
    };
    let nr = evaluate_naranjo_pag_codisposal(&naranjo).expect("Naranjo valid");
    assert!((nr.final_cum_tailings_mm3.value() - 140.0).abs() < 1e-12);
    assert!((nr.final_cum_pag_in_tsf_mm3.value() - 100.0).abs() < 1e-12);
    assert!(nr.un_rehandled_temp_pag_mm3.value().abs() < 1e-12);
    assert!((nr.final_tailings_cover_thickness_m.value() - 12.0).abs() < 1e-12);
    assert!(nr.meets_10m_submergence_cover);
    assert!((nr.total_rehandle_cost_usd_m.value() - 12.0 * 2.80).abs() < 1e-9);
    assert!(!nr.geotechnical_signoff);
    assert!(!nr.regulatory_compliance_claim);

    // Insufficient cover (< 10 m) refuses with INV-005 Conservation101.
    let mut thin_cover = naranjo.clone();
    thin_cover.final_submergence_tailings_cap_mm3 = Qty::new(20.0); // 20 / 2.5 = 8 m < 10 m
    assert_eq!(
        evaluate_naranjo_pag_codisposal(&thin_cover)
            .unwrap_err()
            .code,
        RefusalCode::Conservation101.as_str()
    );

    // Exceeding permitted storage volume refuses with INV-005 Conservation101.
    let mut overfull = naranjo;
    overfull.years[4].permitted_volume_mm3 = Qty::new(245.0); // occupied = 252 > 245
    assert_eq!(
        evaluate_naranjo_pag_codisposal(&overfull).unwrap_err().code,
        RefusalCode::Conservation101.as_str()
    );
}

#[test]
fn test_bd301_esia_commitments_register_and_g_free_7_to_10() {
    let loc = DocLocator {
        doc_no: "ESIA-SYNTH-2026".to_string(),
        revision: "Rev2".to_string(),
        page: "p.142".to_string(),
        table_or_row: "Table 12-4 Row 7".to_string(),
    };
    let mut matrix = BTreeMap::new();
    matrix.insert(
        (RatingLevel::High, RatingLevel::High),
        RatingLevel::Critical,
    );
    matrix.insert(
        (RatingLevel::Low, RatingLevel::Low),
        RatingLevel::Negligible,
    );

    let rpt = evaluate_commitments_register(&CommitmentsRegisterInput {
        site_id: "GREENFIELD-SYNTH".to_string(),
        current_phase: ProjectPhase::Operations,
        commitments: vec![
            EsCommitment {
                commitment_id: "ESMP-001".to_string(),
                set_kind: RequirementSetKind::Esmp,
                locator: loc.clone(),
                approval: DocApproval::Approved,
                verbatim_text: "Monitor borefield drawdown monthly against permit limits"
                    .to_string(),
                firmness: CommitmentFirmness::Will,
                mitigated_impacts: vec!["IMP-GW-01".to_string()],
                responds_to_concerns: vec!["CONC-01".to_string()],
                owner_role: "ROLE-ENV-SUPERINTENDENT".to_string(),
                start_phase: ProjectPhase::Construction,
                has_monitored_limit_or_receptor: true,
                registered_trigger: None, // G-FREE-9 fires!
                cadence_days: Some(30),
            },
            EsCommitment {
                commitment_id: "ESMP-002".to_string(),
                set_kind: RequirementSetKind::LocalContentAgreement,
                locator: loc.clone(),
                approval: DocApproval::Draft, // RISK-29 fires!
                verbatim_text: "Details to be defined before operations".to_string(),
                firmness: CommitmentFirmness::ToBeDefined, // G-FREE-10 fires (phase=Operations >= Operations)!
                mitigated_impacts: vec![],
                responds_to_concerns: vec![],
                owner_role: "ROLE-COMMUNITY".to_string(),
                start_phase: ProjectPhase::Operations,
                has_monitored_limit_or_receptor: false,
                registered_trigger: None,
                cadence_days: None,
            },
        ],
        stakeholder_concerns: vec![
            StakeholderConcern {
                concern_id: "CONC-01".to_string(),
                topic: "Community well drawdown".to_string(),
                source_locator: loc.clone(),
                attested_not_addressed_reason: None,
            },
            StakeholderConcern {
                concern_id: "CONC-02-UNMAPPED".to_string(),
                topic: "Dust near grazing pasture".to_string(),
                source_locator: loc,
                attested_not_addressed_reason: None, // G-FREE-7 fires!
            },
        ],
        impact_rows: vec![ImpactSignificanceRow {
            impact_id: "IMP-GW-01".to_string(),
            likelihood: RatingLevel::High,
            consequence: RatingLevel::High,
            reported_significance: RatingLevel::Moderate, // G-FREE-8 conflict (matrix says Critical)!
            is_adverse: true,
        }],
        rating_matrix: matrix,
    })
    .expect("commitments register");

    assert_eq!(rpt.obligations.len(), 1);
    assert!(rpt.obligations[0].obligation_id.starts_with("OB-COMMIT-"));
    assert_eq!(rpt.g_free_7_unmapped_concerns, 1);
    assert_eq!(rpt.g_free_8_matrix_conflicts, 1);
    assert_eq!(rpt.g_free_9_missing_triggers, 1);
    assert_eq!(rpt.g_free_10_overdue_tbd, 1);
    assert!(rpt.findings.iter().any(|f| f.guard == "RISK-29"));
    assert!(!rpt.regulatory_compliance_claim);
    assert!(!rpt.execution_authorized);
}

#[test]
fn test_bd302_veladero_vlf_trigger_limits_stale_gate_and_riverine_framing() {
    // 1. Riverine disposal (Porgera E297): GISTM dam framing does NOT apply, NULL consequence class.
    let river = evaluate_facility_evidence(&FacilityEvidenceInput {
        facility_id: "PORGERA-RIVERINE-SYNTH".to_string(),
        disposal_method: TailingsDisposalMethod::Riverine,
        consequence_class: None,
        gates_and_valves: vec![],
        trigger_limits: vec![],
    })
    .expect("riverine");
    assert!(!river.gistm_dam_framing_applies);
    assert_eq!(river.consequence_class, None);

    // 2. Veladero VLF (E280-E282): PSSA <= 3927 MASL, LCRS <= 3914.7 MASL, pump <= 270 m3/d,
    //    AND stale manual diversion-channel gate renders PositionUnknown + FMINE-REF-404!
    let vel_stale_gate = evaluate_facility_evidence(&FacilityEvidenceInput {
        facility_id: "VELADERO-VLF-SYNTH".to_string(),
        disposal_method: TailingsDisposalMethod::SolutionHoldingHeapOrVlf,
        consequence_class: None,
        gates_and_valves: vec![GateValveObservation {
            device_id: "GATE-DIVERSION-01".to_string(),
            circuit_role: "Diversion channel isolation gate (E282)".to_string(),
            required_containment_position: GateValvePosition::Closed,
            observed_position: Some(GateValvePosition::Closed),
            age_seconds: 86_400, // stale past 12h bound!
            max_staleness_seconds: 43_200,
        }],
        trigger_limits: vec![
            FacilityTriggerLimit {
                parameter_id: "PSSA_LEVEL".to_string(),
                unit: "MASL".to_string(),
                max_permitted_value: Qty::new(3_927.0),
                observed_value: Some(Qty::new(3_924.5)),
                age_seconds: 600,
                max_staleness_seconds: 3_600,
                required_response_on_breach: "Restrict water make-up and cyanide addition"
                    .to_string(),
            },
            FacilityTriggerLimit {
                parameter_id: "LCRS_PUMP".to_string(),
                unit: "m3/day".to_string(),
                max_permitted_value: Qty::new(270.0),
                observed_value: Some(Qty::new(180.0)),
                age_seconds: 600,
                max_staleness_seconds: 3_600,
                required_response_on_breach: "Restrict water make-up and cyanide addition"
                    .to_string(),
            },
        ],
    })
    .expect("Veladero stale gate");
    assert!(!vel_stale_gate.gistm_dam_framing_applies);
    assert_eq!(
        vel_stale_gate.gates[0].effective_position,
        GateValvePosition::PositionUnknown
    );
    assert_eq!(
        vel_stale_gate.state,
        FacilityEvidenceState::IndeterminateStaleOrUnknown
    );
    assert!(vel_stale_gate.escalates_notification);
    assert_eq!(
        vel_stale_gate.refusal_code,
        Some(RefusalCode::StaleTsfInstrumentation404.as_str())
    );

    // 3. Veladero PSSA exceedance > 3927 MASL + open gate -> LimitOrContainmentBreach.
    let vel_breach = evaluate_facility_evidence(&FacilityEvidenceInput {
        facility_id: "VELADERO-VLF-SYNTH".to_string(),
        disposal_method: TailingsDisposalMethod::SolutionHoldingHeapOrVlf,
        consequence_class: None,
        gates_and_valves: vec![GateValveObservation {
            device_id: "GATE-DIVERSION-01".to_string(),
            circuit_role: "Diversion channel isolation gate (E282)".to_string(),
            required_containment_position: GateValvePosition::Closed,
            observed_position: Some(GateValvePosition::Open),
            age_seconds: 300,
            max_staleness_seconds: 43_200,
        }],
        trigger_limits: vec![FacilityTriggerLimit {
            parameter_id: "PSSA_LEVEL".to_string(),
            unit: "MASL".to_string(),
            max_permitted_value: Qty::new(3_927.0),
            observed_value: Some(Qty::new(3_928.2)),
            age_seconds: 300,
            max_staleness_seconds: 3_600,
            required_response_on_breach: "Restrict water make-up and cyanide addition".to_string(),
        }],
    })
    .expect("Veladero breach");
    assert_eq!(
        vel_breach.state,
        FacilityEvidenceState::LimitOrContainmentBreach
    );
    assert_eq!(vel_breach.breached_limits.len(), 2);
}

#[test]
fn test_bd303_chemical_basis_lab_certificate_reconciliation_and_abstraction_node() {
    // 1. E322-E324: NO3-N = 12 mg/L vs limit 50 mg/L as NO3:
    //    Unconverted comparison refuses (FMINE-REF-105); explicit conversion gives 53.12 mg/L > 50!
    let raw_err = check_chemical_basis_limit(&ChemicalLimitCheckInput {
        sample_id: "GW-BH04".to_string(),
        sample_basis: WaterChemBasis::NitrateAsN,
        sample_value_mg_l: Qty::new(12.0),
        sample_window: AveragingWindow::GrabSample,
        limit_basis: WaterChemBasis::NitrateAsNo3,
        limit_value_mg_l: Qty::new(50.0),
        limit_window: AveragingWindow::GrabSample,
        allow_explicit_stoichiometric_conversion: false,
    })
    .expect_err("unconverted NO3-N vs NO3 must refuse");
    assert_eq!(raw_err.code, RefusalCode::BasisMismatch105.as_str());

    let conv = check_chemical_basis_limit(&ChemicalLimitCheckInput {
        sample_id: "GW-BH04".to_string(),
        sample_basis: WaterChemBasis::NitrateAsN,
        sample_value_mg_l: Qty::new(12.0),
        sample_window: AveragingWindow::GrabSample,
        limit_basis: WaterChemBasis::NitrateAsNo3,
        limit_value_mg_l: Qty::new(50.0),
        limit_window: AveragingWindow::GrabSample,
        allow_explicit_stoichiometric_conversion: true,
    })
    .expect("explicit stoichiometric conversion");
    assert!((conv.converted_value_mg_l.value() - 12.0 * NO3_N_TO_NO3_FACTOR).abs() < 1e-9);
    assert!(conv.exceeds_limit); // 53.12 > 50.0 (would have looked "below" if unconverted!)

    // Averaging-window mismatch (2-week vs annual) refuses with FMINE-REF-105.
    let win_err = check_chemical_basis_limit(&ChemicalLimitCheckInput {
        sample_id: "GW-BH04".to_string(),
        sample_basis: WaterChemBasis::NitrateAsNo3,
        sample_value_mg_l: Qty::new(30.0),
        sample_window: AveragingWindow::TwoWeekComposite,
        limit_basis: WaterChemBasis::NitrateAsNo3,
        limit_value_mg_l: Qty::new(50.0),
        limit_window: AveragingWindow::AnnualMean,
        allow_explicit_stoichiometric_conversion: false,
    })
    .expect_err("window mismatch must refuse");
    assert_eq!(win_err.code, RefusalCode::BasisMismatch105.as_str());

    // 2. E325-E328: Certificate has more samples than summary table + one value mismatch + out-of-window.
    let cert_rpt = reconcile_lab_certificate_to_table(&CertificateReconciliationInput {
        certificate_id: "LAB-CERT-2026-04".to_string(),
        campaign_start_day: 100,
        campaign_end_day: 130,
        tolerance_mg_l: Qty::new(0.05),
        certificate_samples: vec![
            LabCertificateSample {
                certificate_sample_id: "CERT-S1".to_string(),
                sample_day_ordinal: 110,
                value_mg_l: Qty::new(14.2),
                qualifier: None,
            },
            LabCertificateSample {
                certificate_sample_id: "CERT-S2-OMITTED".to_string(),
                sample_day_ordinal: 112,
                value_mg_l: Qty::new(58.4),
                qualifier: None,
            },
            LabCertificateSample {
                certificate_sample_id: "CERT-S3-MISMATCH".to_string(),
                sample_day_ordinal: 140, // out of window AND mismatched value!
                value_mg_l: Qty::new(45.0),
                qualifier: Some("<DL".to_string()),
            },
        ],
        reported_rows: vec![
            ReportedTableRow {
                table_sample_id: "TBL-S1".to_string(),
                reported_value_mg_l: Qty::new(14.2),
            },
            ReportedTableRow {
                table_sample_id: "CERT-S3-MISMATCH".to_string(),
                reported_value_mg_l: Qty::new(12.0),
            },
        ],
        sample_aliases: BTreeMap::from([("CERT-S1".to_string(), "TBL-S1".to_string())]),
    })
    .expect("cert recon");
    assert_eq!(cert_rpt.matched_samples, 1);
    assert!(
        cert_rpt
            .discrepancies
            .iter()
            .any(|d| d.kind == CertificateDiscrepancyKind::OmittedFromReportTable)
    );
    assert!(
        cert_rpt
            .discrepancies
            .iter()
            .any(|d| d.kind == CertificateDiscrepancyKind::OutsideCampaignWindow)
    );
    assert!(
        cert_rpt
            .discrepancies
            .iter()
            .any(|d| d.kind == CertificateDiscrepancyKind::ValueMismatch)
    );

    // 3. E312-E318 / E330-E333: Abstraction RO balance conservation + groundwater TARP data gate.
    let no_baseline = evaluate_abstraction_water_node(&AbstractionWaterNodeInput {
        borefield_id: "BOREFIELD-NORTH".to_string(),
        permit_limit_m3_per_day: Qty::new(25_000.0),
        installed_capacity_m3_per_day: Qty::new(30_000.0),
        raw_abstraction_m3_per_day: Qty::new(20_000.0),
        ro_product_m3_per_day: Qty::new(14_000.0),
        ro_reject_m3_per_day: Qty::new(6_000.0),
        balance_tolerance_m3_per_day: Qty::new(1.0),
        active_piezometer_streams: 4,
        community_well_baselines_recorded: 0, // E333 missing baseline -> Indeterminate!
    })
    .expect("RO balances, data gate missing");
    assert!(!no_baseline.groundwater_tarp_data_gate_ready);
    assert!(no_baseline.escalates_indeterminate_tarp);

    let bad_balance = evaluate_abstraction_water_node(&AbstractionWaterNodeInput {
        borefield_id: "BOREFIELD-NORTH".to_string(),
        permit_limit_m3_per_day: Qty::new(25_000.0),
        installed_capacity_m3_per_day: Qty::new(30_000.0),
        raw_abstraction_m3_per_day: Qty::new(20_000.0),
        ro_product_m3_per_day: Qty::new(14_000.0),
        ro_reject_m3_per_day: Qty::new(4_000.0), // 2,000 m3/d missing -> INV-005 refusal!
        balance_tolerance_m3_per_day: Qty::new(1.0),
        active_piezometer_streams: 4,
        community_well_baselines_recorded: 3,
    })
    .expect_err("non-conserving RO balance must refuse FMINE-REF-101");
    assert_eq!(bad_balance.code, RefusalCode::Conservation101.as_str());
}
