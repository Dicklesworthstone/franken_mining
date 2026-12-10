//! Cross-crate integration and parity tests wiring `CELL-DRILL` (`fmine-drill`) into
//! `FMT-COL-1` (`fmine-array::col::ColumnarIntervalChunk`, `BD-310`, plan §29.4).
//!
//! Verifies:
//! 1. Multi-hole desurveyed campaign export to `FMT-COL-1`, canonical `FMNE` + `COL1` + CRC32C
//!    binary round-trip, and `ChunkZoneMap` 3D bbox + depth pruning;
//! 2. `G-CENS` enforcement (`<DL` / `>UL` assay bounds preserve qualifier bits in `FMT-COL-1` and
//!    are refused by point `composite_chunk_into` with `ArrayError::CensoredCompositeInput`);
//! 3. Numerical parity (`< 1e-12` relative error) between `fmine-drill::composite::composite`
//!    (length-weighted `Residual::Keep`) and `ColumnarIntervalChunk::composite_chunk_into`
//!    (64-byte SIMD-aligned zero-allocation sweep-line) across multiple holes with gaps;
//! 4. Typed refusals on duplicate holes, trace/hole mismatches, inverted spans, and `i32::MAX`
//!    depth overflow.

#![cfg(test)]
#![allow(clippy::expect_used)]

use fmine_array::ArrayError;
use fmine_array::col::{
    ColumnarIntervalChunk, HoleComposite, QualifierBits, unpack_measurand_qualifier,
};
use fmine_claim::{AdditivityClass, SpatialSupport};
use fmine_drill::composite::{
    Bounds, ColumnarHoleInput, Domain, Input, Residual, Rule, Weighting, composite,
    to_columnar_chunk,
};
use fmine_drill::desurvey::{Trace, desurvey};
use fmine_drill::join::Span;
use fmine_drill::records::{
    AssayValue, Collar, DrillError, HoleType, Orientation, Position, PositionMethod, RunDirection,
    Survey, SurveyInstrument,
};
use fmine_units::Qty;

fn make_trace(hole_id: &str, easting: f64, northing: f64, elev: f64, az: f64, dip: f64) -> Trace {
    let collar = Collar {
        hole_id: hole_id.to_string(),
        hole_type: HoleType::Diamond,
        program: "NGM-2026-INF".to_string(),
        planned: None,
        actual: Some(Position {
            crs: "EPSG:26911".to_string(),
            easting_m: Qty::new(easting),
            northing_m: Qty::new(northing),
            elevation_m: Qty::new(elev),
            method: PositionMethod::DifferentialGnss,
            sigma_horizontal_m: Qty::new(0.05),
            sigma_vertical_m: Qty::new(0.08),
        }),
    };
    let surveys = vec![
        Survey {
            survey_id: format!("{hole_id}-S0"),
            hole_id: hole_id.to_string(),
            depth_mm: 0,
            instrument: SurveyInstrument::Gyro,
            orientation: Some(Orientation {
                azimuth_deg: Qty::new(az),
                dip_deg: Qty::new(dip),
                sigma_azimuth_deg: Qty::new(0.25),
                sigma_dip_deg: Qty::new(0.15),
            }),
            magnetic_interference: false,
            run: RunDirection::In,
        },
        Survey {
            survey_id: format!("{hole_id}-S1"),
            hole_id: hole_id.to_string(),
            depth_mm: 50_000,
            instrument: SurveyInstrument::Gyro,
            orientation: Some(Orientation {
                azimuth_deg: Qty::new((az + 3.0) % 360.0),
                dip_deg: Qty::new((dip + 2.0).min(-10.0)),
                sigma_azimuth_deg: Qty::new(0.25),
                sigma_dip_deg: Qty::new(0.15),
            }),
            magnetic_interference: false,
            run: RunDirection::In,
        },
    ];
    desurvey(&collar, &surveys).expect("desurvey hole")
}

fn measured_input(from_mm: u64, to_mm: u64, grade: f64) -> Input {
    Input {
        span: Span { from_mm, to_mm },
        value: Bounds::of(&AssayValue::Measured {
            mass_fraction: Qty::new(grade),
        }),
        mass_kg: None,
    }
}

#[test]
fn test_cell_drill_to_fmt_col_1_roundtrip_zone_map_and_compositing_parity() {
    let t1 = make_trace("DDH-001", 550_000.0, 4_530_000.0, 1_800.0, 90.0, -60.0);
    let t2 = make_trace("DDH-002", 550_040.0, 4_530_020.0, 1_805.0, 95.0, -70.0);
    let t3 = make_trace("DDH-003", 550_080.0, 4_530_050.0, 1_810.0, 88.0, -85.0);

    // Varying interval lengths + internal unsampled gaps to stress sweep-line alignment.
    let h1 = vec![
        measured_input(0, 1_500, 1.2e-6),
        measured_input(1_500, 3_500, 3.8e-6),
        // 500 mm unsampled gap [3500, 4000)
        measured_input(4_000, 6_000, 2.4e-6),
        measured_input(6_000, 7_500, 5.1e-6),
    ];
    let h2 = vec![
        measured_input(1_000, 2_200, 0.9e-6),
        measured_input(2_200, 5_000, 4.3e-6),
        measured_input(5_000, 8_000, 2.1e-6),
    ];
    let h3 = vec![
        measured_input(0, 2_000, 6.0e-6),
        // Full 2 m unsampled gap [2000, 4000)
        measured_input(4_000, 6_500, 1.7e-6),
    ];

    let holes = [
        ColumnarHoleInput {
            hole_id: "DDH-001",
            inputs: &h1,
            dry_density: Qty::new(2.72),
            trace: Some(&t1),
            committed_flagged: false,
        },
        ColumnarHoleInput {
            hole_id: "DDH-002",
            inputs: &h2,
            dry_density: Qty::new(2.68),
            trace: Some(&t2),
            committed_flagged: false,
        },
        ColumnarHoleInput {
            hole_id: "DDH-003",
            inputs: &h3,
            dry_density: Qty::new(2.81),
            trace: Some(&t3),
            committed_flagged: true,
        },
    ];

    let chunk = to_columnar_chunk(&holes, 79).expect("export CELL-DRILL to FMT-COL-1");
    assert_eq!(chunk.len(), h1.len() + h2.len() + h3.len());
    assert_eq!(chunk.hole_dict(), &["DDH-001", "DDH-002", "DDH-003"]);

    // Verify canonical FMNE + COL1 + CRC32C binary round-trip.
    let bytes = chunk.to_bytes();
    let decoded = ColumnarIntervalChunk::from_bytes(&bytes).expect("decode FMT-COL-1");
    assert_eq!(decoded, chunk);

    // Verify ChunkZoneMap depth + 3D spatial pruning populated from desurveyed traces.
    let zm = decoded.zone_map();
    assert_eq!(zm.min_depth_mm, 0);
    assert_eq!(zm.max_depth_mm, 8_000);
    assert!(zm.overlaps_depth_mm(2_000, 4_000));
    assert!(!zm.overlaps_depth_mm(9_000, 12_000));
    assert!(zm.overlaps_bbox(
        [550_000.0, 4_530_000.0, 1_780.0],
        [550_100.0, 4_530_100.0, 1_820.0]
    ));
    assert!(!zm.overlaps_bbox(
        [600_000.0, 4_600_000.0, 1_780.0],
        [600_100.0, 4_600_100.0, 1_820.0]
    ));

    // Verify CommittedFlagged bit preserved on DDH-003 rows.
    let last_packed = decoded.packed_measurand_qualifiers()[decoded.len() - 1];
    let (mid, quals) = unpack_measurand_qualifier(last_packed).expect("unpack");
    assert_eq!(mid, 79);
    assert!(quals.contains(QualifierBits::COMMITTED_FLAGGED));

    // Parity against fmine-drill::composite::composite at 2,000 mm target length.
    let target_mm = 2_000i32;
    let mut out = vec![HoleComposite::default(); 32];
    let written = decoded
        .composite_chunk_into(target_mm, &mut out)
        .expect("FMT-COL-1 sweep-line composite");
    let col_composites = &out[..written];

    let rule = Rule {
        length_mm: target_mm as u64,
        weighting: Weighting::Length,
        residual: Residual::Keep,
        additivity: AdditivityClass::IntensiveWeighted,
        input_support: SpatialSupport::PointCore,
    };

    let mut cursor = 0usize;
    for (hole_idx, hole) in holes.iter().enumerate() {
        let start_mm = hole.inputs[0].span.from_mm;
        let end_mm = hole.inputs[hole.inputs.len() - 1].span.to_mm;
        let domain = Domain {
            code: "ORE".to_string(),
            span: Span {
                from_mm: start_mm,
                to_mm: end_mm,
            },
        };
        let set = composite(&[domain], hole.inputs, &rule).expect("fmine-drill composite");
        for comp in &set.composites {
            let hc = col_composites[cursor];
            cursor += 1;
            assert_eq!(hc.hole_idx, hole_idx as u32);
            assert_eq!(hc.from_mm, comp.span.from_mm as i32);
            assert_eq!(hc.to_mm, comp.span.to_mm as i32);
            let expected_len_m = (comp.sampled_mm as f64) * 0.001;
            assert!(
                (hc.length_m - expected_len_m).abs() < 1e-12,
                "hole {} [{}, {}): length_m {} vs {}",
                hole.hole_id,
                hc.from_mm,
                hc.to_mm,
                hc.length_m,
                expected_len_m
            );
            match comp.value {
                None => {
                    assert_eq!(hc.length_m, 0.0);
                    assert_eq!(hc.mass_weighted_value, 0.0);
                }
                Some(bounds) => {
                    let expected = bounds.lo.value();
                    assert_eq!(expected, bounds.hi.value());
                    let rel = (hc.mass_weighted_value - expected).abs() / expected.abs().max(1e-15);
                    assert!(
                        rel < 1e-12,
                        "hole {} [{}, {}): FMT-COL-1 value {:e} vs fmine-drill {:e} (rel {:e})",
                        hole.hole_id,
                        hc.from_mm,
                        hc.to_mm,
                        hc.mass_weighted_value,
                        expected,
                        rel
                    );
                }
            }
        }
    }
    assert_eq!(cursor, written);
}

#[test]
fn test_cell_drill_to_fmt_col_1_preserves_g_cens_and_refuses_invalid_inputs() {
    let censored_inputs = vec![
        measured_input(0, 1_000, 1.5e-6),
        Input {
            span: Span {
                from_mm: 1_000,
                to_mm: 2_000,
            },
            value: Bounds::of(&AssayValue::BelowDetection {
                limit: Qty::new(5e-9),
            }),
            mass_kg: None,
        },
        Input {
            span: Span {
                from_mm: 2_000,
                to_mm: 3_000,
            },
            value: Bounds::of(&AssayValue::AboveUpper {
                limit: Qty::new(1e-2),
            }),
            mass_kg: None,
        },
    ];
    let chunk = to_columnar_chunk(
        &[ColumnarHoleInput {
            hole_id: "DDH-CENS",
            inputs: &censored_inputs,
            dry_density: Qty::new(2.70),
            trace: None,
            committed_flagged: false,
        }],
        79,
    )
    .expect("censored rows are stored with qualifier bits");

    let (_, q1) = unpack_measurand_qualifier(chunk.packed_measurand_qualifiers()[1]).expect("q1");
    let (_, q2) = unpack_measurand_qualifier(chunk.packed_measurand_qualifiers()[2]).expect("q2");
    assert!(q1.contains(QualifierBits::BELOW_DL));
    assert!(q2.contains(QualifierBits::ABOVE_UL));

    // Point compositing MUST refuse censored input (G-CENS) before mutating output.
    let mut out = vec![HoleComposite::default(); 8];
    assert_eq!(
        chunk.composite_chunk_into(1_000, &mut out),
        Err(ArrayError::CensoredCompositeInput { row: 1 })
    );

    // Refusals: duplicate hole, trace/hole mismatch, inverted span, i32::MAX overflow.
    let valid = vec![measured_input(0, 1_000, 1.0e-6)];
    let dup = to_columnar_chunk(
        &[
            ColumnarHoleInput {
                hole_id: "DDH-DUP",
                inputs: &valid,
                dry_density: Qty::new(2.7),
                trace: None,
                committed_flagged: false,
            },
            ColumnarHoleInput {
                hole_id: "DDH-DUP",
                inputs: &valid,
                dry_density: Qty::new(2.7),
                trace: None,
                committed_flagged: false,
            },
        ],
        79,
    );
    assert!(matches!(dup, Err(DrillError::Invalid { .. })));

    let wrong_trace = make_trace("DDH-OTHER", 500_000.0, 4_500_000.0, 1_500.0, 0.0, -90.0);
    let mismatch = to_columnar_chunk(
        &[ColumnarHoleInput {
            hole_id: "DDH-1",
            inputs: &valid,
            dry_density: Qty::new(2.7),
            trace: Some(&wrong_trace),
            committed_flagged: false,
        }],
        79,
    );
    assert!(matches!(mismatch, Err(DrillError::Invalid { .. })));

    let inverted = vec![measured_input(2_000, 1_000, 1.0e-6)];
    let inv_err = to_columnar_chunk(
        &[ColumnarHoleInput {
            hole_id: "DDH-INV",
            inputs: &inverted,
            dry_density: Qty::new(2.7),
            trace: Some(&make_trace(
                "DDH-INV",
                500_000.0,
                4_500_000.0,
                1_500.0,
                0.0,
                -90.0,
            )),
            committed_flagged: false,
        }],
        79,
    );
    assert!(matches!(inv_err, Err(DrillError::Invalid { .. })));

    let huge = vec![measured_input(0, u64::from(u32::MAX), 1.0e-6)];
    let overflow = to_columnar_chunk(
        &[ColumnarHoleInput {
            hole_id: "DDH-HUGE",
            inputs: &huge,
            dry_density: Qty::new(2.7),
            trace: None,
            committed_flagged: false,
        }],
        79,
    );
    assert!(matches!(overflow, Err(DrillError::Invalid { .. })));
}
