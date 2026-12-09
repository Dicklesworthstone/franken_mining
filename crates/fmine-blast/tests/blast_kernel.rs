#![allow(clippy::expect_used, clippy::unwrap_used)]
//! Layer-K2 verification of Headframe `fmine-blast` (plan §16.3, §16.11 `GB-18`, Appendix G row 6).

use fmine_blast::fragmentation::{
    ImageFinesBiasInput, KUZ_RAM_RWS_EXPONENT, KuzRamInput, SwebrecInput,
    evaluate_image_fines_bias, evaluate_kuz_ram, evaluate_swebrec,
};
use fmine_blast::movement::{
    BlastMovementValueInput, DigPolygonShiftInput, Vertex2D, evaluate_gb18_blast_movement_value,
    shift_dig_polygon,
};
use fmine_blast::mwd::{
    DevelopmentRoundInput, MwdHardnessInput, evaluate_development_round,
    evaluate_mwd_hardness_proxy,
};
use fmine_blast::vibration::{
    ChargeLimitInput, FlyrockExclusionInput, PpvObservation, PpvSiteLawInput,
    evaluate_charge_delay_limit, evaluate_flyrock_exclusion, fit_ppv_site_law,
};
use fmine_evidence::{EvidenceClass, RefusalCode};
use fmine_units::Qty;

#[test]
fn test_kuz_ram_19_30_exponent_and_swebrec_fines_tail_roundtrip() {
    assert!((KUZ_RAM_RWS_EXPONENT - (19.0 / 30.0)).abs() < 1e-15);

    let kr = evaluate_kuz_ram(&KuzRamInput {
        domain_id: "DOM-HARD-SULFIDE".to_string(),
        rock_factor_a: Qty::new(10.0),
        powder_factor_kg_per_m3: Qty::new(0.75),
        charge_mass_kg: Qty::new(400.0),
        rws_anfo_100: Qty::new(100.0), // ANFO -> (115/100)^(19/30) = 1.092578... (vs wrong 19/20 = 1.141927...)
        burden_m: Qty::new(4.5),
        spacing_m: Qty::new(5.2),
        hole_diameter_mm: Qty::new(200.0),
        drilling_accuracy_sd_m: Qty::new(0.15),
        charge_length_m: Qty::new(7.5),
        bench_height_m: Qty::new(10.0),
        staggered_pattern: true,
        domain_calibrated: false,
    })
    .expect("Kuz-Ram valid");

    let expected_x50_cm =
        10.0 * 0.75_f64.powf(-0.8) * 400.0_f64.powf(1.0 / 6.0) * 1.15_f64.powf(19.0 / 30.0);
    let wrong_19_20_x50_cm =
        10.0 * 0.75_f64.powf(-0.8) * 400.0_f64.powf(1.0 / 6.0) * 1.15_f64.powf(19.0 / 20.0);
    assert!((kr.x50_cm.value() - expected_x50_cm).abs() < 1e-10);
    assert!((kr.x50_cm.value() - wrong_19_20_x50_cm).abs() > 1.5);
    assert_eq!(kr.evidence_class, EvidenceClass::ModelledUncalibrated);
    assert!(!kr.execution_authorized);
    assert!(!kr.regulatory_compliance_claim);

    // Swebrec exact P(x50) = 0.5 and quantile round-trip P(P20) = 0.20, P(P80) = 0.80.
    let sw = evaluate_swebrec(&SwebrecInput {
        domain_id: "DOM-HARD-SULFIDE".to_string(),
        x50_mm: kr.x50_mm,
        x_max_mm: Qty::new(1_200.0),
        undulation_b: Qty::new(2.3),
        eval_sizes_mm: vec![Qty::new(10.0), Qty::new(50.0), kr.x50_mm, Qty::new(600.0)],
        domain_calibrated: true,
    })
    .expect("Swebrec valid");
    assert_eq!(sw.evidence_class, EvidenceClass::ModelledCalibrated);
    assert!((sw.passing_curve[2].1.value() - 0.5).abs() < 1e-12);
    assert!(
        sw.p20_mm.value() < sw.p50_mm.value()
            && sw.p50_mm.value() < sw.p80_mm.value()
            && sw.p80_mm.value() < 1_200.0
    );
    // Re-evaluate at p20 and p80 to prove exact inverse!
    let rt = evaluate_swebrec(&SwebrecInput {
        domain_id: "DOM-HARD-SULFIDE".to_string(),
        x50_mm: kr.x50_mm,
        x_max_mm: Qty::new(1_200.0),
        undulation_b: Qty::new(2.3),
        eval_sizes_mm: vec![sw.p20_mm, sw.p80_mm],
        domain_calibrated: true,
    })
    .expect("Swebrec roundtrip");
    assert!((rt.passing_curve[0].1.value() - 0.20).abs() < 1e-12);
    assert!((rt.passing_curve[1].1.value() - 0.80).abs() < 1e-12);

    // Optical image fines under-counting card.
    let img = evaluate_image_fines_bias(&ImageFinesBiasInput {
        sensor_id: "SHOVEL-CAM-03".to_string(),
        camera_fines_cutoff_mm: Qty::new(25.0),
        optical_p50_mm: Qty::new(215.0),
        sieve_reference_p50_mm: Some(Qty::new(168.0)),
        optical_fines_fraction_below_cutoff: Qty::new(0.04),
        swebrec_expected_fines_below_cutoff: Qty::new(0.17),
    })
    .expect("image bias valid");
    assert!((img.fines_under_count_fraction.value() - 0.13).abs() < 1e-12);
    assert_eq!(img.p50_coarsening_bias_mm.map(Qty::value), Some(47.0));
}

#[test]
fn test_gb18_blast_movement_value_flip_and_mixing_separation() {
    // Canonical GB-18 fixture (plan §16.11):
    // 40m wide x 100m long x 10m bench @ 2.7 t/m^3 = 108,000 t; 3m movement = 8,100 t/side.
    let gb18 = evaluate_gb18_blast_movement_value(&BlastMovementValueInput {
        blast_id: "GB18-ORE-BLAST-01".to_string(),
        ore_width_m: Qty::new(40.0),
        strike_length_m: Qty::new(100.0),
        bench_height_m: Qty::new(10.0),
        dry_density_t_per_m3: Qty::new(2.7),
        horizontal_movement_m: Qty::new(3.0),
        ore_grade_gpt: Qty::new(1.5),
        waste_grade_gpt: Qty::new(0.1),
        metallurgical_recovery: Qty::new(0.90),
        metal_price_usd_per_oz: Qty::new(3_000.0),
        processing_cost_usd_per_t: Qty::new(22.0),
        shift_recoverable_fraction: Qty::new(0.60),
        monitoring_cost_usd: Qty::new(15_000.0),
    })
    .expect("GB-18 valid");

    assert!((gb18.ore_zone_tonnes.value() - 108_000.0).abs() < 1e-6);
    assert!((gb18.misallocated_tonnes_per_side.value() - 8_100.0).abs() < 1e-6);
    assert!((gb18.lost_ore_contained_oz.value() - 390.631_575_965).abs() < 0.05);
    assert!((gb18.ore_loss_net_usd.value() - 876_505.0).abs() < 1_000.0);
    assert!((gb18.waste_dilution_net_usd.value() - 107_886.0).abs() < 1_000.0);
    assert!((gb18.total_unshifted_leak_usd.value() - 984_391.0).abs() < 1_500.0);
    assert!((gb18.shift_recoverable_value_usd.value() - 590_635.0).abs() < 1_500.0);
    assert!(gb18.net_bmm_value_usd.value() > 570_000.0);
    assert!(gb18.bmm_roi_multiple.value() > 35.0);

    // Flip condition: tiny movement (0.07 m -> marginal vs $15k monitoring cost).
    let flip = evaluate_gb18_blast_movement_value(&BlastMovementValueInput {
        blast_id: "GB18-FLIP-LOW-MOVE".to_string(),
        ore_width_m: Qty::new(40.0),
        strike_length_m: Qty::new(100.0),
        bench_height_m: Qty::new(10.0),
        dry_density_t_per_m3: Qty::new(2.7),
        horizontal_movement_m: Qty::new(0.05),
        ore_grade_gpt: Qty::new(1.5),
        waste_grade_gpt: Qty::new(0.1),
        metallurgical_recovery: Qty::new(0.90),
        metal_price_usd_per_oz: Qty::new(3_000.0),
        processing_cost_usd_per_t: Qty::new(22.0),
        shift_recoverable_fraction: Qty::new(0.60),
        monitoring_cost_usd: Qty::new(15_000.0),
    })
    .expect("flip valid");
    assert!(flip.net_bmm_value_usd.value() < 0.0);

    // Polygon shift explicitly separates translation from irrecoverable edge mixing.
    let shifted = shift_dig_polygon(&DigPolygonShiftInput {
        polygon_id: "ORE-DIG-402".to_string(),
        pre_blast_vertices: vec![
            Vertex2D {
                easting_m: Qty::new(100.0),
                northing_m: Qty::new(200.0),
            },
            Vertex2D {
                easting_m: Qty::new(140.0),
                northing_m: Qty::new(200.0),
            },
            Vertex2D {
                easting_m: Qty::new(140.0),
                northing_m: Qty::new(300.0),
            },
            Vertex2D {
                easting_m: Qty::new(100.0),
                northing_m: Qty::new(300.0),
            },
        ],
        bmm_shift_easting_m: Qty::new(2.4),
        bmm_shift_northing_m: Qty::new(1.8),
        mixing_kernel_half_width_m: Qty::new(1.2),
        characteristic_width_m: Qty::new(40.0),
    })
    .expect("polygon shift valid");
    assert!((shifted.translation_magnitude_m.value() - 3.0).abs() < 1e-12);
    assert!((shifted.post_blast_vertices[0].easting_m.value() - 102.4).abs() < 1e-12);
    assert!((shifted.residual_mixing_dilution_fraction.value() - 0.03).abs() < 1e-12);
    assert!(!shifted.translation_recovers_mixing);
}

#[test]
fn test_ppv_site_law_charge_limit_flyrock_non_clearance_and_mwd_ucs() {
    // Exact noiseless oracle: k = 1140, beta = 1.6 -> exact recovery!
    let k_true = 1_140.0_f64;
    let beta_true = 1.6_f64;
    let pairs = [
        (150.0, 200.0),
        (250.0, 300.0),
        (400.0, 180.0),
        (600.0, 450.0),
    ];
    let observations: Vec<PpvObservation> = pairs
        .iter()
        .enumerate()
        .map(|(i, &(d, w))| PpvObservation {
            blast_id: format!("B-{i}"),
            distance_m: Qty::new(d),
            charge_per_delay_kg: Qty::new(w),
            ppv_mm_per_s: Qty::new(k_true * (d / w.sqrt()).powf(-beta_true)),
        })
        .collect();
    let law = fit_ppv_site_law(&PpvSiteLawInput {
        monitor_id: "GEO-VILLAGE-N".to_string(),
        observations,
    })
    .expect("fit valid");
    assert!((law.site_constant_k.value() - k_true).abs() < 1e-8);
    assert!((law.attenuation_beta.value() - beta_true).abs() < 1e-10);
    assert!(law.log_residual_sd.value() < 1e-12);

    let lim = evaluate_charge_delay_limit(&ChargeLimitInput {
        receptor_id: "RECEPTOR-N".to_string(),
        policy_standard_label: "AS-2187.2-10MMS".to_string(),
        distance_m: Qty::new(350.0),
        ppv_limit_mm_per_s: Qty::new(10.0),
        site_law: law,
        upper_quantile_z: Qty::new(1.644_85),
    })
    .expect("limit valid");
    assert!((lim.predicted_upper_ppv_at_max_charge_mm_per_s.value() - 10.0).abs() < 1e-9);
    assert!(!lim.execution_authorized);
    assert!(!lim.regulatory_compliance_claim);

    // Flyrock exclusion computes radii but NEVER clears a zone!
    let fly = evaluate_flyrock_exclusion(&FlyrockExclusionInput {
        blast_id: "B-101".to_string(),
        policy_pack_id: "SITE-FLYROCK-V2".to_string(),
        site_throw_constant: Qty::new(20.0),
        hole_diameter_mm: Qty::new(200.0),
        minimum_burden_or_stemming_m: Qty::new(3.5),
        personnel_factor_of_margin: Qty::new(2.0),
        equipment_factor_of_margin: Qty::new(1.3),
    })
    .expect("flyrock valid");
    assert!(!fly.zone_cleared);
    assert!(!fly.execution_authorized);
    assert!(fly.personnel_exclusion_radius_m.value() > fly.equipment_exclusion_radius_m.value());

    // MWD SED -> UCS proxy with rig bias, plus UG round tracking.
    let mwd = evaluate_mwd_hardness_proxy(&MwdHardnessInput {
        blasthole_id: "BH-4401".to_string(),
        rig_id: "PV271-04".to_string(),
        bit_type: "TRICONE-200MM".to_string(),
        bit_diameter_mm: Qty::new(200.0),
        pulldown_force_kn: Qty::new(180.0),
        rotary_rpm: Qty::new(90.0),
        rotary_torque_knm: Qty::new(12.0),
        penetration_rate_m_per_min: Qty::new(0.75),
        sed_to_ucs_slope: Qty::new(0.35),
        rig_bit_bias_mpa: Qty::new(-4.0),
        card_calibrated: true,
    })
    .expect("MWD valid");
    assert!(mwd.total_sed_mpa.value() > 250.0 && mwd.total_sed_mpa.value() < 350.0);
    assert!(mwd.ucs_proxy_mpa.value() > 80.0 && mwd.ucs_proxy_mpa.value() < 120.0);
    assert_eq!(mwd.evidence_class, EvidenceClass::ModelledCalibrated);

    let round = evaluate_development_round(&DevelopmentRoundInput {
        heading_id: "HDG-510-DEC".to_string(),
        round_id: "R-088".to_string(),
        drilled_hole_depth_m: Qty::new(4.3),
        surveyed_advance_m: Qty::new(3.95),
        design_profile_area_m2: Qty::new(25.0),
        scanned_profile_area_m2: Qty::new(29.0), // 16% overbreak > 12% policy!
        max_allowed_overbreak_fraction: Qty::new(0.12),
    })
    .expect("round valid");
    assert!((round.pull_fraction.value() - (3.95 / 4.3)).abs() < 1e-12);
    assert!(round.overbreak_exceeds_policy);

    // Zero spread in scaled distance refused with OutsidePhysicalDomain109.
    let err = fit_ppv_site_law(&PpvSiteLawInput {
        monitor_id: "BAD".to_string(),
        observations: vec![
            PpvObservation {
                blast_id: "1".to_string(),
                distance_m: Qty::new(100.0),
                charge_per_delay_kg: Qty::new(100.0),
                ppv_mm_per_s: Qty::new(12.0),
            },
            PpvObservation {
                blast_id: "2".to_string(),
                distance_m: Qty::new(100.0),
                charge_per_delay_kg: Qty::new(100.0),
                ppv_mm_per_s: Qty::new(13.0),
            },
            PpvObservation {
                blast_id: "3".to_string(),
                distance_m: Qty::new(100.0),
                charge_per_delay_kg: Qty::new(100.0),
                ppv_mm_per_s: Qty::new(11.0),
            },
        ],
    })
    .expect_err("degenerate scaled distance must refuse");
    assert_eq!(err.code, RefusalCode::OutsidePhysicalDomain109.as_str());
}
