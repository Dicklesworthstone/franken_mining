//! Integration tests for heteroscedastic multi-support block-covariance kriging (`BD-316`, plan §13.7):
//! product Gauss–Legendre segment/block covariances, synthetic sub-block mass conservation,
//! heteroscedastic DD vs. BH error-variance weighting, and exact blasthole bias filtering.

use fmine_geostat::krige::Search;
use fmine_geostat::model::{Model, Ranges, Rotation, Shape, Structure};
use fmine_geostat::multisupport::{
    BiasMode, MultiSupportKriged, MultiSupportObservation, MultiSupportParams, ObservationSource,
    ObservationSupport, QuadratureOrder, multisupport_krige, support_covariance,
};
use fmine_geostat::{GeostatError, Length, Qty};

fn pt(p: [f64; 3]) -> [Qty<Length>; 3] {
    [Qty::new(p[0]), Qty::new(p[1]), Qty::new(p[2])]
}

fn iso_ranges(r: f64) -> Ranges {
    Ranges {
        major_m: Qty::new(r),
        semi_m: Qty::new(r),
        minor_m: Qty::new(r),
    }
}

fn wide_search(radius: f64) -> Search {
    Search {
        radii: iso_ranges(radius),
        rotation: Rotation::NONE,
        min_samples: 2,
        max_samples: 32,
    }
}

#[test]
fn test_gauss_legendre_segment_covariance_matches_analytical_exponential_integral() {
    // Analytical closed form for 1D exponential covariance C(h) = exp(-3|h|/a) over segment [0, L]:
    // C_bar(L, L) = (2 / (k L)^2) * (k L - 1 + exp(-k L)), where k = 3 / a.
    let a = 30.0;
    let length = 12.0;
    let model = Model::new(
        Qty::new(0.25), // nugget averages to 0 over a non-zero segment!
        vec![Structure {
            shape: Shape::Exponential,
            sill: Qty::new(1.0),
            ranges: iso_ranges(a),
            rotation: Rotation::NONE,
        }],
    )
    .unwrap();
    let seg = ObservationSupport::Segment {
        start_m: pt([0.0, 0.0, 0.0]),
        end_m: pt([0.0, 0.0, length]),
        order: QuadratureOrder::G5,
    };

    let k = 3.0 / a;
    let kl = k * length;
    let exact = 2.0 * (kl - 1.0 + (-kl).exp()) / (kl * kl);
    let quad = support_covariance(&model, &seg, &seg).unwrap().value();
    // Note: |x - x'| has a slope kink at x == x' so product G5 matches within ~0.015 (smooth cross-segment matches < 1e-10).
    assert!(
        (quad - exact).abs() < 0.02,
        "self-segment G5 quad={quad:.6}, analytical={exact:.6}"
    );

    // Disjoint parallel segments [0, L] and [d, d + L] along z: |z1 - z2| = z2 - z1 has NO kink!
    // Exact integral: (1 / L^2) * \int_0^L \int_d^{d+L} exp(-k(z2 - z1)) dz2 dz1
    //               = exp(-k d) * (exp(k L) - 1) * (1 - exp(-k L)) / (k L)^2
    let d = 15.0;
    let seg2 = ObservationSupport::Segment {
        start_m: pt([0.0, 0.0, d]),
        end_m: pt([0.0, 0.0, d + length]),
        order: QuadratureOrder::G5,
    };
    let exact_cross = (-k * d).exp() * (kl.exp() - 1.0) * (1.0 - (-kl).exp()) / (kl * kl);
    let quad_cross = support_covariance(&model, &seg, &seg2).unwrap().value();
    assert!(
        (quad_cross - exact_cross).abs() < 1e-10,
        "disjoint smooth segment G5 quad={quad_cross:.12} vs analytical={exact_cross:.12}"
    );
}

#[test]
fn test_joint_dd_bh_kriging_passes_exact_synthetic_mass_conservation() {
    // BD-316 acceptance criterion: joint DD + BH block-covariance kriging passes synthetic mass-conservation:
    // the volume-weighted mean of the 8 octant sub-blocks (5x5x5 m) MUST equal the kriged parent SMU (10x10x10 m)
    // to machine precision under BOTH UnbiasedCommonMean and FilterBlastholeBias!
    let model = Model::new(
        Qty::new(0.15),
        vec![Structure {
            shape: Shape::Spherical,
            sill: Qty::new(0.85),
            ranges: Ranges {
                major_m: Qty::new(60.0),
                semi_m: Qty::new(40.0),
                minor_m: Qty::new(25.0),
            },
            rotation: Rotation {
                azimuth_deg: Qty::new(25.0),
                dip_deg: Qty::new(-10.0),
                rake_deg: Qty::new(0.0),
            },
        }],
    )
    .unwrap();

    // Mix of diamond-core segments (2 m composites, low error_variance) and blasthole segments (10 m bench,
    // higher error_variance).
    let observations = vec![
        MultiSupportObservation {
            support: ObservationSupport::Segment {
                start_m: pt([-8.0, -6.0, -5.0]),
                end_m: pt([-8.0, -6.0, -3.0]),
                order: QuadratureOrder::G4,
            },
            value: Qty::new(2.40),
            error_variance: Qty::new(0.02),
            source: ObservationSource::DiamondCore,
        },
        MultiSupportObservation {
            support: ObservationSupport::Segment {
                start_m: pt([9.0, 7.0, 2.0]),
                end_m: pt([9.0, 7.0, 4.0]),
                order: QuadratureOrder::G4,
            },
            value: Qty::new(1.10),
            error_variance: Qty::new(0.02),
            source: ObservationSource::DiamondCore,
        },
        MultiSupportObservation {
            support: ObservationSupport::Segment {
                start_m: pt([0.0, -10.0, -4.0]),
                end_m: pt([0.0, -10.0, -2.0]),
                order: QuadratureOrder::G4,
            },
            value: Qty::new(1.85),
            error_variance: Qty::new(0.03),
            source: ObservationSource::DiamondCore,
        },
        MultiSupportObservation {
            support: ObservationSupport::Segment {
                start_m: pt([-3.0, 4.0, -5.0]),
                end_m: pt([-3.0, 4.0, 5.0]),
                order: QuadratureOrder::G4,
            },
            value: Qty::new(3.10),
            error_variance: Qty::new(0.18),
            source: ObservationSource::Blasthole,
        },
        MultiSupportObservation {
            support: ObservationSupport::Segment {
                start_m: pt([4.0, -3.0, -5.0]),
                end_m: pt([4.0, -3.0, 5.0]),
                order: QuadratureOrder::G4,
            },
            value: Qty::new(1.55),
            error_variance: Qty::new(0.22),
            source: ObservationSource::Blasthole,
        },
        MultiSupportObservation {
            support: ObservationSupport::Segment {
                start_m: pt([2.0, 6.0, -5.0]),
                end_m: pt([2.0, 6.0, 5.0]),
                order: QuadratureOrder::G4,
            },
            value: Qty::new(2.20),
            error_variance: Qty::new(0.20),
            source: ObservationSource::Blasthole,
        },
    ];

    // Parent SMU block: 10x10x10 m centred at [0,0,0], discretised 4x4x4 = 64 points.
    // Its 8 octant sub-blocks are 5x5x5 m centred at [±2.5, ±2.5, ±2.5], each discretised 2x2x2 = 8 points,
    // whose union is the EXACT same 64 quadrature points!
    let parent_block = ObservationSupport::Block {
        center_m: pt([0.0, 0.0, 0.0]),
        size_m: pt([10.0, 10.0, 10.0]),
        points: [4, 4, 4],
    };

    for bias_mode in [BiasMode::UnbiasedCommonMean, BiasMode::FilterBlastholeBias] {
        let params = MultiSupportParams::new(model.clone(), wide_search(100.0), bias_mode).unwrap();
        let MultiSupportKriged::Estimate {
            value: parent_grade,
            weights: parent_weights,
            ..
        } = multisupport_krige(&params, &observations, &parent_block).unwrap()
        else {
            panic!("parent block must be estimated");
        };

        // Unbiasedness constraint: sum(weights) == 1.
        let w_sum: f64 = parent_weights.iter().map(|w| w.weight.value()).sum();
        assert!((w_sum - 1.0).abs() < 1e-12, "sum(lambda) = {w_sum}");
        if bias_mode == BiasMode::FilterBlastholeBias {
            let bh_w_sum: f64 = parent_weights
                .iter()
                .filter(|w| observations[w.observation].source == ObservationSource::Blasthole)
                .map(|w| w.weight.value())
                .sum();
            assert!(
                bh_w_sum.abs() < 1e-12,
                "FilterBlastholeBias must enforce sum(lambda_BH) == 0, got {bh_w_sum}"
            );
        }

        // Krige all 8 equal-volume octant sub-blocks and check exact metal/mass conservation!
        let mut sub_metal_sum = 0.0;
        let sub_mass = 5.0 * 5.0 * 5.0 * 2.7; // constant density 2.7 t/m^3 -> 337.5 t per octant
        let parent_mass = 8.0 * sub_mass;
        for &sx in &[-2.5, 2.5] {
            for &sy in &[-2.5, 2.5] {
                for &sz in &[-2.5, 2.5] {
                    let sub = ObservationSupport::Block {
                        center_m: pt([sx, sy, sz]),
                        size_m: pt([5.0, 5.0, 5.0]),
                        points: [2, 2, 2],
                    };
                    let MultiSupportKriged::Estimate {
                        value: sub_grade, ..
                    } = multisupport_krige(&params, &observations, &sub).unwrap()
                    else {
                        panic!("sub-block must be estimated");
                    };
                    sub_metal_sum += sub_mass * sub_grade.value();
                }
            }
        }
        let parent_metal = parent_mass * parent_grade.value();
        assert!(
            (sub_metal_sum - parent_metal).abs() < 1e-9,
            "{bias_mode:?}: sub-block metal sum {sub_metal_sum:.12} != parent metal {parent_metal:.12}"
        );
    }
}

#[test]
fn test_heteroscedastic_error_downweights_noisy_blasthole_and_filter_eliminates_bh_bias() {
    let model = Model::new(
        Qty::new(0.10),
        vec![Structure {
            shape: Shape::Spherical,
            sill: Qty::new(0.90),
            ranges: iso_ranges(40.0),
            rotation: Rotation::NONE,
        }],
    )
    .unwrap();

    // Two symmetric observations at ±10 m from target: DD core (low noise 0.01) vs BH (high noise 0.50).
    let sym_obs = vec![
        MultiSupportObservation {
            support: ObservationSupport::Point(pt([-10.0, 0.0, 0.0])),
            value: Qty::new(2.0),
            error_variance: Qty::new(0.01),
            source: ObservationSource::DiamondCore,
        },
        MultiSupportObservation {
            support: ObservationSupport::Point(pt([10.0, 0.0, 0.0])),
            value: Qty::new(4.0),
            error_variance: Qty::new(0.50),
            source: ObservationSource::Blasthole,
        },
    ];
    let p_common = MultiSupportParams::new(
        model.clone(),
        wide_search(50.0),
        BiasMode::UnbiasedCommonMean,
    )
    .unwrap();
    let MultiSupportKriged::Estimate { weights, value, .. } = multisupport_krige(
        &p_common,
        &sym_obs,
        &ObservationSupport::Point(pt([0.0, 0.0, 0.0])),
    )
    .unwrap() else {
        panic!("must estimate");
    };
    let w_dd = weights
        .iter()
        .find(|w| w.observation == 0)
        .unwrap()
        .weight
        .value();
    let w_bh = weights
        .iter()
        .find(|w| w.observation == 1)
        .unwrap()
        .weight
        .value();
    assert!(
        w_dd > w_bh + 0.15,
        "low-noise DD core (w={w_dd:.4}) must strictly outweigh noisy BH (w={w_bh:.4})"
    );
    assert!(
        value.value() < 2.85,
        "estimate {:.4} must lean toward low-noise DD core (2.0)",
        value.value()
    );

    // Exact invariance to arbitrary unknown constant blasthole bias under FilterBlastholeBias!
    let base_obs = vec![
        MultiSupportObservation {
            support: ObservationSupport::Point(pt([-12.0, 0.0, 0.0])),
            value: Qty::new(1.4),
            error_variance: Qty::new(0.02),
            source: ObservationSource::DiamondCore,
        },
        MultiSupportObservation {
            support: ObservationSupport::Point(pt([12.0, 0.0, 0.0])),
            value: Qty::new(2.6),
            error_variance: Qty::new(0.02),
            source: ObservationSource::DiamondCore,
        },
        MultiSupportObservation {
            support: ObservationSupport::Point(pt([-4.0, 3.0, 0.0])),
            value: Qty::new(1.7),
            error_variance: Qty::new(0.15),
            source: ObservationSource::Blasthole,
        },
        MultiSupportObservation {
            support: ObservationSupport::Point(pt([4.0, -3.0, 0.0])),
            value: Qty::new(2.3),
            error_variance: Qty::new(0.15),
            source: ObservationSource::Blasthole,
        },
    ];
    let mut biased_obs = base_obs.clone();
    for o in &mut biased_obs {
        if o.source == ObservationSource::Blasthole {
            o.value = Qty::new(o.value.value() + 0.75); // Inject +0.75 g/t systematic blasthole bias!
        }
    }
    let p_bias =
        MultiSupportParams::new(model, wide_search(50.0), BiasMode::FilterBlastholeBias).unwrap();
    let target = ObservationSupport::Point(pt([0.0, 0.0, 0.0]));
    let MultiSupportKriged::Estimate { value: v_clean, .. } =
        multisupport_krige(&p_bias, &base_obs, &target).unwrap()
    else {
        panic!("clean must estimate");
    };
    let MultiSupportKriged::Estimate {
        value: v_biased, ..
    } = multisupport_krige(&p_bias, &biased_obs, &target).unwrap()
    else {
        panic!("biased must estimate");
    };
    assert!(
        (v_clean.value() - v_biased.value()).abs() < 1e-12,
        "FilterBlastholeBias must be exactly invariant to constant BH bias (+0.75 g/t): clean={}, biased={}",
        v_clean.value(),
        v_biased.value()
    );
}

#[test]
fn test_multisupport_refuses_non_identifiable_bh_only_bias_and_invalid_inputs() {
    let model = Model::new(
        Qty::new(0.1),
        vec![Structure {
            shape: Shape::Spherical,
            sill: Qty::new(0.9),
            ranges: iso_ranges(30.0),
            rotation: Rotation::NONE,
        }],
    )
    .unwrap();
    let p_bias = MultiSupportParams::new(
        model.clone(),
        wide_search(50.0),
        BiasMode::FilterBlastholeBias,
    )
    .unwrap();

    // Only blastholes in neighbourhood -> blasthole bias is non-identifiable (FMINE-REF-202).
    let bh_only = [
        MultiSupportObservation {
            support: ObservationSupport::Point(pt([-5.0, 0.0, 0.0])),
            value: Qty::new(1.0),
            error_variance: Qty::new(0.1),
            source: ObservationSource::Blasthole,
        },
        MultiSupportObservation {
            support: ObservationSupport::Point(pt([5.0, 0.0, 0.0])),
            value: Qty::new(2.0),
            error_variance: Qty::new(0.1),
            source: ObservationSource::Blasthole,
        },
    ];
    let err = multisupport_krige(
        &p_bias,
        &bh_only,
        &ObservationSupport::Point(pt([0.0, 0.0, 0.0])),
    )
    .unwrap_err();
    assert!(matches!(err, GeostatError::NotObservable { .. }));
    assert_eq!(err.to_refusal().code, "FMINE-REF-202");

    // Negative error variance is refused (FMINE-REF-109).
    let neg_err = [
        MultiSupportObservation {
            support: ObservationSupport::Point(pt([-5.0, 0.0, 0.0])),
            value: Qty::new(1.0),
            error_variance: Qty::new(-0.01),
            source: ObservationSource::DiamondCore,
        },
        MultiSupportObservation {
            support: ObservationSupport::Point(pt([5.0, 0.0, 0.0])),
            value: Qty::new(2.0),
            error_variance: Qty::new(0.01),
            source: ObservationSource::DiamondCore,
        },
    ];
    let p_common =
        MultiSupportParams::new(model, wide_search(50.0), BiasMode::UnbiasedCommonMean).unwrap();
    assert_eq!(
        multisupport_krige(
            &p_common,
            &neg_err,
            &ObservationSupport::Point(pt([0.0, 0.0, 0.0]))
        )
        .unwrap_err()
        .to_refusal()
        .code,
        "FMINE-REF-109"
    );

    // Zero-length segment is refused (FMINE-REF-109).
    let zero_seg = ObservationSupport::Segment {
        start_m: pt([1.0, 2.0, 3.0]),
        end_m: pt([1.0, 2.0, 3.0]),
        order: QuadratureOrder::G3,
    };
    assert_eq!(
        multisupport_krige(&p_common, &bh_only, &zero_seg)
            .unwrap_err()
            .to_refusal()
            .code,
        "FMINE-REF-109"
    );

    // Overflowing covariance scale (sill + error_variance > f64::MAX) is refused cleanly (FMINE-REF-207).
    let huge_model = Model::new(Qty::new(1.0e308), vec![]).unwrap();
    let p_huge =
        MultiSupportParams::new(huge_model, wide_search(50.0), BiasMode::UnbiasedCommonMean)
            .unwrap();
    let huge_err = [
        MultiSupportObservation {
            support: ObservationSupport::Point(pt([-5.0, 0.0, 0.0])),
            value: Qty::new(1.0),
            error_variance: Qty::new(1.0e308),
            source: ObservationSource::DiamondCore,
        },
        MultiSupportObservation {
            support: ObservationSupport::Point(pt([5.0, 0.0, 0.0])),
            value: Qty::new(2.0),
            error_variance: Qty::new(1.0e308),
            source: ObservationSource::DiamondCore,
        },
    ];
    assert_eq!(
        multisupport_krige(
            &p_huge,
            &huge_err,
            &ObservationSupport::Point(pt([0.0, 0.0, 0.0]))
        )
        .unwrap_err()
        .to_refusal()
        .code,
        "FMINE-REF-207"
    );
}
