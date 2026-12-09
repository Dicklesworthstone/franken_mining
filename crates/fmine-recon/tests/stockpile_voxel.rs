#![allow(clippy::unwrap_used, clippy::expect_used)]

//! Known-answer, conservation, Cortez `E194`, Pueblo Viejo `E666`, and 3D heap-leach percolation
//! convolution tests for `BD-312` (`StockpileVoxelTwin`, plan §20.8).

use fmine_recon::stockpile::SulfurDegradationCard;
use fmine_recon::stockpile::voxel::{
    DumpParcel, HeapLiftCellSpec, HeapPercolationRequest, OxidationAdvanceRequest,
    OxidationKineticsSpec, PlantConeMonthInput, PlantConeScheduleRequest, ReclaimCutSpec,
    SonicDrillIntercept, StockpileVoxelTwin, VolumetricSurveyUpdate, VoxelGridSpec,
    convolve_heap_percolation, simulate_plant_cone_balance,
};
use fmine_units::Qty;

fn demo_grid() -> VoxelGridSpec {
    VoxelGridSpec {
        stockpile_id: "pv_stockpile_3d".to_string(),
        voxel_size_m: Qty::new(4.0),
        bulk_density_t_per_m3: Qty::new(2.0), // 4^3 * 2.0 = 128 t/voxel
        angle_of_repose_deg: Qty::new(37.0),
    }
}

fn demo_kinetics() -> OxidationKineticsSpec {
    OxidationKineticsSpec {
        base_rate_per_day: Qty::new(0.004),
        temperature_factor: Qty::new(1.0),
        oxygen_availability_factor: Qty::new(1.0),
        surface_depth_decay_m: Qty::new(6.0),
    }
}

#[test]
fn test_bd312_voxel_twin_conservation_repose_depth_oxidation_and_reclaim_card() {
    let mut twin = StockpileVoxelTwin::new(demo_grid()).unwrap();

    // Dump 12 x 128 = 1,536 t of high-grade polygon A at day 0 so angle-of-repose builds a multi-layer cone.
    let p1 = DumpParcel {
        parcel_id: "truck_001".to_string(),
        source_polygon_id: "POLY_A_HG".to_string(),
        dump_coord_m: [Qty::new(2.0), Qty::new(2.0), Qty::new(0.0)],
        dry_tonnes: Qty::new(1_536.0),
        grade_mean: Qty::new(3.40),
        grade_sd: Qty::new(0.30),
        sulfide_s_pct: Qty::new(6.5),
        stot_pct: Qty::new(7.4),
        dumped_at_days: Qty::new(0.0),
    };
    let touched_1 = twin.dump_parcel(&p1).unwrap();
    assert!(
        touched_1 >= 12,
        "1,536 t at 128 t/voxel must occupy >= 12 voxels"
    );

    // Dump 640 t of lower-grade polygon B at day 30 onto the same dump crest.
    let p2 = DumpParcel {
        parcel_id: "truck_002".to_string(),
        source_polygon_id: "POLY_B_LG".to_string(),
        dump_coord_m: [Qty::new(2.0), Qty::new(2.0), Qty::new(0.0)],
        dry_tonnes: Qty::new(640.0),
        grade_mean: Qty::new(1.90),
        grade_sd: Qty::new(0.20),
        sulfide_s_pct: Qty::new(5.0),
        stot_pct: Qty::new(6.2),
        dumped_at_days: Qty::new(30.0),
    };
    twin.dump_parcel(&p2).unwrap();

    let snap = twin.summary();
    let expected_t = p1.dry_tonnes.value() + p2.dry_tonnes.value();
    let expected_metal = p1.dry_tonnes.value() * p1.grade_mean.value()
        + p2.dry_tonnes.value() * p2.grade_mean.value();
    assert!(
        (snap.total_tonnes.value() - expected_t).abs() < 1e-9,
        "exact mass conservation failed: {} vs {}",
        snap.total_tonnes.value(),
        expected_t
    );
    assert!(
        (snap.total_metal_t_gt.value() - expected_metal).abs() < 1e-9,
        "exact metal conservation failed: {} vs {}",
        snap.total_metal_t_gt.value(),
        expected_metal
    );
    assert!(
        snap.max_height_m.value() >= 8.0,
        "cone must stack at least 2 layers (8 m)"
    );
    assert!(snap.vdb_stats.active == snap.active_voxels && snap.vdb_stats.leaves >= 1);

    // Advance sulfide oxidation 180 days: surface voxels must oxidize strictly faster than buried core voxels.
    twin.advance_oxidation(&OxidationAdvanceRequest {
        target_days: Qty::new(210.0),
        kinetics: demo_kinetics(),
    })
    .unwrap();

    let core = twin
        .voxel_at([0, 0, 0])
        .expect("center base voxel must exist");
    let mut top_z = 0;
    while twin.voxel_at([0, 0, top_z + 1]).is_some() {
        top_z += 1;
    }
    assert!(top_z >= 1, "center column must have buried core + surface");
    let surface = twin.voxel_at([0, 0, top_z]).expect("surface voxel");
    assert!(
        surface.oxidation_exposure_theta.value() > core.oxidation_exposure_theta.value(),
        "surface oxidation ({}) must exceed buried core ({})",
        surface.oxidation_exposure_theta.value(),
        core.oxidation_exposure_theta.value()
    );

    // Invalid reclaim card must fail atomically without deactivating any voxel or advancing clock.
    let before_err = twin.summary();
    let mut bad_card = SulfurDegradationCard::pueblo_viejo_e255_bsd();
    bad_card.oxidation_penalty_per_unit = Qty::new(-1.0);
    let err = twin
        .reclaim_cut(&ReclaimCutSpec {
            cut_id: "bad_cut".to_string(),
            min_m: [Qty::new(-50.0), Qty::new(-50.0), Qty::new(0.0)],
            max_m: [Qty::new(50.0), Qty::new(50.0), Qty::new(50.0)],
            reclaim_at_days: Qty::new(240.0),
            kinetics: Some(demo_kinetics()),
            recovery_card: Some(bad_card),
            stot_pct_sd: Qty::new(0.4),
            corg_pct_mean: Qty::new(0.2),
        })
        .unwrap_err();
    assert_eq!(err.to_refusal().code, "FMINE-REF-109");
    assert_eq!(
        twin.summary().digest_hex,
        before_err.digest_hex,
        "reclaim_cut must be strictly atomic on card refusal"
    );

    // Valid reclaim cut removing the top surface layers with an oxidation penalty card.
    let mut pv_card = SulfurDegradationCard::pueblo_viejo_e255_bsd();
    pv_card.oxidation_penalty_per_unit = Qty::new(1.5);
    let cut = twin
        .reclaim_cut(&ReclaimCutSpec {
            cut_id: "cut_top_bench".to_string(),
            min_m: [Qty::new(-50.0), Qty::new(-50.0), Qty::new(4.0)],
            max_m: [Qty::new(50.0), Qty::new(50.0), Qty::new(50.0)],
            reclaim_at_days: Qty::new(240.0),
            kinetics: Some(demo_kinetics()),
            recovery_card: Some(pv_card),
            stot_pct_sd: Qty::new(0.5),
            corg_pct_mean: Qty::new(0.25),
        })
        .unwrap();

    assert!(!cut.reserve_disclosure_claim(), "INV-002 must stay false");
    assert!(cut.reclaimed_voxels >= 1);
    assert!(
        (cut.reclaimed_tonnes.value() + cut.remaining_tonnes.value() - expected_t).abs() < 1e-9,
        "reclaimed + remaining must equal dumped total"
    );
    let share_sum: f64 = cut.source_polygon_shares.values().map(|v| v.value()).sum();
    assert!((share_sum - 1.0).abs() < 1e-12);
    let met = cut
        .degraded_recovery
        .as_ref()
        .expect("SulfurDegradationCard evaluation must be attached");
    assert!(!met.reserve_disclosure_claim());
    assert!(
        (met.oxidation_exposure_theta.value() - cut.mean_oxidation_exposure_theta.value()).abs()
            < 1e-10,
        "degraded recovery theta ({}) must match reclaimed voxel mean theta ({})",
        met.oxidation_exposure_theta.value(),
        cut.mean_oxidation_exposure_theta.value()
    );
    assert!(
        met.expected_recovery.value() < 0.87,
        "oxidation penalty + Stot uncertainty must degrade recovery below L1 nominal 0.87"
    );
}

#[test]
fn test_bd312_cortez_e194_sonic_drill_conditioning_and_survey_grade_variance_preservation() {
    let mut twin = StockpileVoxelTwin::new(VoxelGridSpec {
        stockpile_id: "cortez_sp_e194".to_string(),
        voxel_size_m: Qty::new(5.0),
        bulk_density_t_per_m3: Qty::new(2.0), // 250 t/voxel
        angle_of_repose_deg: Qty::new(37.0),
    })
    .unwrap();

    // Two separated columns so sonic drill intersects column (0,0) and leaves column (4,0) untouched.
    twin.dump_parcel(&DumpParcel {
        parcel_id: "cz_p1".to_string(),
        source_polygon_id: "CZ_BENCH_4200".to_string(),
        dump_coord_m: [Qty::new(1.0), Qty::new(1.0), Qty::new(0.0)],
        dry_tonnes: Qty::new(500.0),
        grade_mean: Qty::new(2.20),
        grade_sd: Qty::new(0.60),
        sulfide_s_pct: Qty::new(2.4),
        stot_pct: Qty::new(2.8),
        dumped_at_days: Qty::new(0.0),
    })
    .unwrap();
    twin.dump_parcel(&DumpParcel {
        parcel_id: "cz_p2".to_string(),
        source_polygon_id: "CZ_BENCH_4210".to_string(),
        dump_coord_m: [Qty::new(21.0), Qty::new(1.0), Qty::new(0.0)],
        dry_tonnes: Qty::new(500.0),
        grade_mean: Qty::new(2.20),
        grade_sd: Qty::new(0.60),
        sulfide_s_pct: Qty::new(2.4),
        stot_pct: Qty::new(2.8),
        dumped_at_days: Qty::new(1.0),
    })
    .unwrap();

    let prior_var_hit = twin.voxel_at([0, 0, 0]).unwrap().grade_var.value();
    let prior_var_miss = twin.voxel_at([4, 0, 0]).unwrap().grade_var.value();

    // Partial theta_ox option must refuse cleanly.
    let bad_sonic = twin
        .apply_sonic_drill_intercept(&SonicDrillIntercept {
            hole_id: "SC-BAD".to_string(),
            collar_xy_m: [Qty::new(1.0), Qty::new(1.0)],
            z_from_m: Qty::new(0.0),
            z_to_m: Qty::new(10.0),
            measured_grade: Qty::new(2.80),
            assay_sd: Qty::new(0.15),
            measured_theta_ox: Some(Qty::new(0.02)),
            theta_ox_sd: None,
        })
        .unwrap_err();
    assert_eq!(bad_sonic.to_refusal().code, "FMINE-REF-109");

    // Condition column (0,0) with Cortez sonic-drill intercept.
    let res = twin
        .apply_sonic_drill_intercept(&SonicDrillIntercept {
            hole_id: "SC-2026-01".to_string(),
            collar_xy_m: [Qty::new(1.0), Qty::new(1.0)],
            z_from_m: Qty::new(0.0),
            z_to_m: Qty::new(10.0),
            measured_grade: Qty::new(2.80),
            assay_sd: Qty::new(0.15),
            measured_theta_ox: Some(Qty::new(0.015)),
            theta_ox_sd: Some(Qty::new(0.005)),
        })
        .unwrap();
    assert_eq!(res.conditioned_voxels, 2);
    assert!(res.mean_grade_variance_reduction.value() > 0.90);

    let post_hit = twin.voxel_at([0, 0, 0]).unwrap();
    let post_miss = twin.voxel_at([4, 0, 0]).unwrap();
    assert!(post_hit.sonic_conditioned);
    assert!(!post_miss.sonic_conditioned);
    assert!(post_hit.grade_var.value() < prior_var_hit * 0.10);
    assert!((post_miss.grade_var.value() - prior_var_miss).abs() < 1e-12);

    // Volumetric survey rescales total tonnage to 950 t while strictly preserving every voxel's grade_mean & grade_var.
    let hit_mean_before = post_hit.grade_mean.value();
    let hit_var_before = post_hit.grade_var.value();
    let miss_var_before = post_miss.grade_var.value();

    let srv = twin
        .apply_volumetric_survey_tonnes(&VolumetricSurveyUpdate {
            survey_id: "UAV_2026Q2".to_string(),
            surveyed_dry_tonnes: Qty::new(950.0),
        })
        .unwrap();
    assert!((srv.prior_tonnes.value() - 1_000.0).abs() < 1e-9);
    assert!((srv.scale_factor.value() - 0.95).abs() < 1e-12);
    assert!((twin.summary().total_tonnes.value() - 950.0).abs() < 1e-9);
    assert!((twin.voxel_at([0, 0, 0]).unwrap().grade_mean.value() - hit_mean_before).abs() < 1e-12);
    assert!((twin.voxel_at([0, 0, 0]).unwrap().grade_var.value() - hit_var_before).abs() < 1e-12);
    assert!((twin.voxel_at([4, 0, 0]).unwrap().grade_var.value() - miss_var_before).abs() < 1e-12);
}

#[test]
fn test_bd312_pueblo_viejo_e666_plant_coarse_ore_cone_balance_and_refusal() {
    // FACT E666 (PV TR Table 15-10): plant cone opening 281.7 kt @ 2.41 g/t, closing 352.1 kt @ 2.44 g/t (+70.4 kt).
    let open_kt = 281.7;
    let open_g = 2.41;
    let close_kt = 352.1;
    let close_g = 2.44;
    let mill_out_kt = 11_400.0;
    let mill_out_g = 2.38;
    let crusher_in_kt = mill_out_kt + (close_kt - open_kt);
    let target_in_t_gt = close_kt * close_g - open_kt * open_g + mill_out_kt * mill_out_g;
    let crusher_in_g = target_in_t_gt / crusher_in_kt;

    let res = simulate_plant_cone_balance(&PlantConeScheduleRequest {
        site_id: "pueblo_viejo_e666".to_string(),
        opening_cone_kt: Qty::new(open_kt),
        opening_cone_grade_g_per_t: Qty::new(open_g),
        months: vec![PlantConeMonthInput {
            period_id: "2025FY".to_string(),
            crusher_in_kt: Qty::new(crusher_in_kt),
            crusher_in_grade_g_per_t: Qty::new(crusher_in_g),
            mill_out_kt: Qty::new(mill_out_kt),
            mill_out_grade_g_per_t: Qty::new(mill_out_g),
        }],
    })
    .unwrap();

    assert!((res.final_cone_kt.value() - 352.1).abs() < 1e-9);
    assert!((res.final_cone_grade_g_per_t.value() - 2.44).abs() < 1e-9);
    assert!((res.total_delta_kt.value() - 70.4).abs() < 1e-9);

    // Negative cone draw must be refused (zero silent plugs).
    let neg_err = simulate_plant_cone_balance(&PlantConeScheduleRequest {
        site_id: "pueblo_viejo_neg".to_string(),
        opening_cone_kt: Qty::new(100.0),
        opening_cone_grade_g_per_t: Qty::new(2.0),
        months: vec![PlantConeMonthInput {
            period_id: "2025M01".to_string(),
            crusher_in_kt: Qty::new(500.0),
            crusher_in_grade_g_per_t: Qty::new(2.0),
            mill_out_kt: Qty::new(650.0),
            mill_out_grade_g_per_t: Qty::new(2.0),
        }],
    })
    .unwrap_err();
    assert_eq!(neg_err.to_refusal().code, "FMINE-REF-109");
}

#[test]
fn test_bd312_heap_leach_3d_percolation_conservation_variable_flow_and_replay() {
    let cells = vec![
        HeapLiftCellSpec {
            cell_id: "L1_C01".to_string(),
            lift_index: 1,
            cell_xy: [0, 0],
            placed_metal_oz: Qty::new(20_000.0),
            ultimate_recovery: Qty::new(0.72),
            irrigation_start_day: Qty::new(0.0),
            bypass_fraction: Qty::new(0.10),
            dead_volume_fraction: Qty::new(0.15),
            n_tanks: 3,
            nominal_residence_days: Qty::new(30.0),
        },
        HeapLiftCellSpec {
            cell_id: "L2_C01".to_string(),
            lift_index: 2,
            cell_xy: [0, 0],
            placed_metal_oz: Qty::new(15_000.0),
            ultimate_recovery: Qty::new(0.68),
            irrigation_start_day: Qty::new(20.0),
            bypass_fraction: Qty::new(0.08),
            dead_volume_fraction: Qty::new(0.10),
            n_tanks: 5,
            nominal_residence_days: Qty::new(45.0),
        },
    ];

    // Variable irrigation flow with a 15-day freeze/pause covering L2_C01's nominal start day 20!
    // Bypass for L2_C01 must NOT be lost during the pause; it must release cleanly when flow resumes on day 30.
    let mut flows = vec![Qty::new(1.0); 400];
    for q in &mut flows[15..30] {
        *q = Qty::new(0.0);
    }
    let req = HeapPercolationRequest {
        pad_id: "cortez_heap_pad_north".to_string(),
        cells,
        time_step_days: Qty::new(1.0),
        horizon_days: Qty::new(400.0),
        irrigation_flow_schedule: Some(flows),
    };

    let run1 = convolve_heap_percolation(&req).unwrap();
    let run2 = convolve_heap_percolation(&req).unwrap();
    assert_eq!(
        run1.digest_hex, run2.digest_hex,
        "heap percolation must replay bitwise-identically"
    );

    let expected_rec = 20_000.0 * 0.72 + 15_000.0 * 0.68;
    assert!((run1.total_recoverable_oz.value() - expected_rec).abs() < 1e-9);
    assert!(
        run1.conservation_residual_oz.value() < 1e-9,
        "exact Erlang-N conservation residual must be < 1e-9, got {}",
        run1.conservation_residual_oz.value()
    );

    // During zero-flow freeze days [15..30], PLS metal rate must be identically zero.
    for (day, &rate) in run1
        .pls_metal_rate_oz_per_day
        .iter()
        .enumerate()
        .take(30)
        .skip(15)
    {
        assert_eq!(
            rate.value(),
            0.0,
            "zero irrigation flow on day {day} must halt leaching"
        );
    }

    // On resume day 30, L2_C01's delayed bypass spike (0.08 * 15_000 * 0.68 = 816 oz) must appear!
    assert!(
        run1.pls_metal_rate_oz_per_day[30].value() > 816.0,
        "L2_C01 bypass spike (816 oz) must release when flow resumes on day 30, got {}",
        run1.pls_metal_rate_oz_per_day[30].value()
    );

    // Over a 400-day horizon (~10+ residence times), > 99.9% of total recoverable metal is leached,
    // proving the bypass fraction was NEVER lost during the zero-flow pause!
    assert!(
        run1.final_leached_oz.value() > 0.999 * expected_rec,
        "final leached ({}) must approach total recoverable ({}) with zero lost bypass",
        run1.final_leached_oz.value(),
        expected_rec
    );
}
