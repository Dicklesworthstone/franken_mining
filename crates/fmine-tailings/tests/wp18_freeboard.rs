#![allow(clippy::expect_used, clippy::unwrap_used)]
//! Layer-K2 verification of Freeboard `fmine-tailings` (`BD-247`, `BD-304`, `BD-318`,
//! `GATE-FREE-01`, `G-FREE-1`, `G-FREE-2`, `G-FREE-11`, `RISK-29`, `E188`, `E271`, `E285`, `E667`).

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
use fmine_tailings::gistm::{
    ConsequenceClass, DocApproval, FacilityProfile, GISTM_REQUIREMENT_COUNT, GistmCellEvidence,
    GistmMatrixInput, evaluate_gistm_matrix,
};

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
            undiscounted_usd_m: 1_080.0,
            discounted_usd_m: None,
            ownership_basis: "100% project basis (NGM 61.5% Barrick / 38.5% Newmont)".to_string(),
            source_citation: "Carlin_TR_2025:E188".to_string(),
        }),
        ifrs_provision: None,
        stochastic_lom_estimate: Some(ClosureMeasurandAmount {
            kind: ClosureMeasurandKind::StochasticClosureEstimate,
            undiscounted_usd_m: 400.0,
            discounted_usd_m: None,
            ownership_basis: "100% project basis".to_string(),
            source_citation: "Carlin_TR_2025:E188".to_string(),
        }),
        inventory_items: vec![],
        aro_lines: vec![],
    })
    .expect("Carlin closure");
    assert!((carlin.bond_to_operator_ratio.unwrap() - 2.7).abs() < 1e-12);
    assert!(!carlin.regulatory_compliance_claim);

    // 2. Pueblo Viejo fixture (E271): $569M LOM, $273M undiscounted / $126M discounted IAS 37, $250M bond.
    let pv = evaluate_closure_audit(&ClosureAuditInput {
        site_id: "PUEBLO-VIEJO-SYNTH".to_string(),
        regulator_bond: Some(ClosureMeasurandAmount {
            kind: ClosureMeasurandKind::RegulatorBond,
            undiscounted_usd_m: 250.0,
            discounted_usd_m: None,
            ownership_basis: "100% project basis (60% Barrick / 40% Newmont)".to_string(),
            source_citation: "PuebloViejo_TR:E271".to_string(),
        }),
        ifrs_provision: Some(ClosureMeasurandAmount {
            kind: ClosureMeasurandKind::IfrsProvisionIas37,
            undiscounted_usd_m: 273.0,
            discounted_usd_m: Some(126.0),
            ownership_basis: "100% project basis".to_string(),
            source_citation: "PuebloViejo_TR:E271".to_string(),
        }),
        stochastic_lom_estimate: Some(ClosureMeasurandAmount {
            kind: ClosureMeasurandKind::StochasticClosureEstimate,
            undiscounted_usd_m: 569.0,
            discounted_usd_m: None,
            ownership_basis: "100% project basis".to_string(),
            source_citation: "PuebloViejo_TR:E271".to_string(),
        }),
        inventory_items: vec![],
        aro_lines: vec![],
    })
    .expect("Pueblo Viejo closure");
    assert_eq!(
        pv.regulator_bond.as_ref().unwrap().undiscounted_usd_m,
        250.0
    );
    assert_eq!(
        pv.ifrs_provision.as_ref().unwrap().discounted_usd_m,
        Some(126.0)
    );
    assert_eq!(
        pv.stochastic_lom_estimate
            .as_ref()
            .unwrap()
            .undiscounted_usd_m,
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
        permitted_capacity_mm3: 140.0,
        deposited_to_date_mm3: 100.0,
        annual_dry_tonnes_mt: 10.5,
        settled_dry_density_t_m3: 1.40, // 7.5 Mm3/yr
        reserved_water_and_freeboard_mm3: 10.0,
    })
    .expect("runway");
    assert!((rwy.remaining_tailings_volume_mm3 - 30.0).abs() < 1e-12);
    assert!((rwy.runway_years - 4.0).abs() < 1e-12);
    assert!((rwy.exhaustion_year_estimate - 2030.0).abs() < 1e-12);
    assert!(!rwy.capacity_exhausted);
    assert!(!rwy.geotechnical_signoff);
}

#[test]
fn test_bd318_bbar_tarp_and_naranjo_subaqueous_pag_codisposal() {
    // 1. B_bar rate-of-rise TARP linked to J_u (triggered vs not triggered vs stale FMINE-REF-404).
    let bbar_trig = evaluate_bbar_rate_of_rise_tarp(&BbarTarpInput {
        facility_id: "TSF-CONTR-01".to_string(),
        raise_height_m: 5.0,
        fill_unit_weight_kn_m3: 18.0, // dSigma_v = 90 kPa
        piezometers: vec![
            PiezometerBbarReading {
                piezometer_id: "VWP-SLIMES-1".to_string(),
                delta_u_kpa: Some(64.8), // B_bar = 0.72 >= 0.40
                age_seconds: 600,
                max_staleness_seconds: 3_600,
                b_bar_crit: 0.40,
                linked_fos_jacobian_per_kpa: Some(-0.0045),
            },
            PiezometerBbarReading {
                piezometer_id: "VWP-FOUND-2".to_string(),
                delta_u_kpa: Some(18.0), // B_bar = 0.20 < 0.40
                age_seconds: 600,
                max_staleness_seconds: 3_600,
                b_bar_crit: 0.40,
                linked_fos_jacobian_per_kpa: Some(-0.0010),
            },
        ],
    })
    .expect("B_bar triggered");
    assert!((bbar_trig.max_b_bar - 0.72).abs() < 1e-12);
    assert_eq!(bbar_trig.state, BbarTarpState::Triggered);
    assert!(bbar_trig.escalates_notification);
    assert!(!bbar_trig.is_liquefaction_criterion);
    assert!(!bbar_trig.geotechnical_signoff);
    assert!(bbar_trig.total_linearized_delta_fos.unwrap() < -0.30);

    let stale_err = evaluate_bbar_rate_of_rise_tarp(&BbarTarpInput {
        facility_id: "TSF-CONTR-01".to_string(),
        raise_height_m: 5.0,
        fill_unit_weight_kn_m3: 18.0,
        piezometers: vec![PiezometerBbarReading {
            piezometer_id: "VWP-SLIMES-1".to_string(),
            delta_u_kpa: Some(10.0),
            age_seconds: 9_000,
            max_staleness_seconds: 3_600,
            b_bar_crit: 0.40,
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
        pag_submergence_footprint_mm2: 2.5,
        final_submergence_tailings_cap_mm3: 30.0, // 30 / 2.5 = 12.0 m >= 10 m
        marginal_storage_cost_usd_per_m3: 3.40,
        pag_rehandle_cost_usd_per_m3: 2.80,
        years: vec![
            CoDisposalYearPlan {
                year: 2028,
                tailings_added_mm3: 0.0,
                pag_direct_added_mm3: 0.0,
                pag_temp_dump_added_mm3: 6.0,
                pag_rehandled_in_mm3: 0.0,
                min_water_volume_mm3: 0.0,
                permitted_volume_mm3: 0.0,
            },
            CoDisposalYearPlan {
                year: 2029,
                tailings_added_mm3: 0.0,
                pag_direct_added_mm3: 0.0,
                pag_temp_dump_added_mm3: 6.0,
                pag_rehandled_in_mm3: 0.0,
                min_water_volume_mm3: 0.0,
                permitted_volume_mm3: 0.0,
            },
            CoDisposalYearPlan {
                year: 2030,
                tailings_added_mm3: 10.0,
                pag_direct_added_mm3: 8.0,
                pag_temp_dump_added_mm3: 0.0,
                pag_rehandled_in_mm3: 6.0,
                min_water_volume_mm3: 8.0,
                permitted_volume_mm3: 60.0,
            },
            CoDisposalYearPlan {
                year: 2035,
                tailings_added_mm3: 50.0,
                pag_direct_added_mm3: 35.0,
                pag_temp_dump_added_mm3: 0.0,
                pag_rehandled_in_mm3: 6.0,
                min_water_volume_mm3: 10.0,
                permitted_volume_mm3: 150.0,
            },
            CoDisposalYearPlan {
                year: 2045,
                tailings_added_mm3: 80.0,
                pag_direct_added_mm3: 45.0,
                pag_temp_dump_added_mm3: 0.0,
                pag_rehandled_in_mm3: 0.0,
                min_water_volume_mm3: 12.0,
                permitted_volume_mm3: 270.0,
            },
        ],
    };
    let nr = evaluate_naranjo_pag_codisposal(&naranjo).expect("Naranjo valid");
    assert!((nr.final_cum_tailings_mm3 - 140.0).abs() < 1e-12);
    assert!((nr.final_cum_pag_in_tsf_mm3 - 100.0).abs() < 1e-12);
    assert!(nr.un_rehandled_temp_pag_mm3.abs() < 1e-12);
    assert!((nr.final_tailings_cover_thickness_m - 12.0).abs() < 1e-12);
    assert!(nr.meets_10m_submergence_cover);
    assert!((nr.total_rehandle_cost_usd_m - 12.0 * 2.80).abs() < 1e-9);
    assert!(!nr.geotechnical_signoff);
    assert!(!nr.regulatory_compliance_claim);

    // Insufficient cover (< 10 m) refuses with INV-005 Conservation101.
    let mut thin_cover = naranjo.clone();
    thin_cover.final_submergence_tailings_cap_mm3 = 20.0; // 20 / 2.5 = 8 m < 10 m
    assert_eq!(
        evaluate_naranjo_pag_codisposal(&thin_cover)
            .unwrap_err()
            .code,
        RefusalCode::Conservation101.as_str()
    );

    // Exceeding permitted storage volume refuses with INV-005 Conservation101.
    let mut overfull = naranjo;
    overfull.years[4].permitted_volume_mm3 = 245.0; // occupied = 252 > 245
    assert_eq!(
        evaluate_naranjo_pag_codisposal(&overfull).unwrap_err().code,
        RefusalCode::Conservation101.as_str()
    );
}
